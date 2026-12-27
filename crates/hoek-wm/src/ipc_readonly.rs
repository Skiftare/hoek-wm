//! Future, explicit one-shot read-only local named-pipe transport.
//!
//! Not wired to current Hoek. No discovery, service, network socket, remote
//! endpoint, command execution, hooks, elevation or background listener.
//! Construct only for a trusted host-selected live peer process (e.g. known
//! reviewed child). The peer PID is never accepted from a frame or manifest.
//! Both ends verify exact process creation, live process, user SID, logon SID,
//! session, medium integrity and non-elevated token, plus actual protected
//! pipe DACL. No impersonation or credential access. Equal-token malicious
//! processes are not a real sandbox boundary; no private titles/raw HWNDs.
//!
//! First-slice API serves exactly one read-only request and exits. Windows
//! runtime ACL/identity/cancellation behavior must pass disposable Win10/11
//! tests before integration. Any unknown verification fails closed.
#![cfg(windows)]

use hoek_core::{protocol_model as pm, read_only_ipc as ro, wire_frame as wf};
use std::{
    ffi::c_void, mem::{size_of, offset_of, zeroed}, ptr::{null, null_mut},
    sync::atomic::{AtomicBool, Ordering}, time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{
        CloseHandle, GetLastError, LocalFree, FILETIME, HANDLE, INVALID_HANDLE_VALUE,
        ERROR_INSUFFICIENT_BUFFER, ERROR_IO_INCOMPLETE, ERROR_IO_PENDING, ERROR_PIPE_CONNECTED,
        WAIT_OBJECT_0, WAIT_TIMEOUT,
    },
    Security::{
        Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, GetSecurityInfo, SDDL_REVISION_1, SE_KERNEL_OBJECT},
        GetAce, GetSecurityDescriptorControl, GetSecurityDescriptorDacl, GetTokenInformation,
        ACCESS_ALLOWED_ACE, ACL, ACE_HEADER, DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR,
        SE_DACL_PROTECTED, SECURITY_ATTRIBUTES, TOKEN_ELEVATION, TOKEN_GROUPS, TOKEN_INFORMATION_CLASS,
        TOKEN_MANDATORY_LABEL, TOKEN_QUERY, TOKEN_USER, TokenElevation, TokenElevationType,
        TokenIntegrityLevel, TokenIsAppContainer, TokenLogonSid, TokenSessionId, TokenUser,
    },
    Storage::FileSystem::{
        CreateFileW, ReadFile, WriteFile, FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED,
        FILE_READ_ATTRIBUTES, FILE_READ_DATA, FILE_WRITE_DATA, OPEN_EXISTING, PIPE_ACCESS_DUPLEX,
        READ_CONTROL, SECURITY_IDENTIFICATION, SECURITY_SQOS_PRESENT, SYNCHRONIZE,
    },
    System::{
        IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED},
        Pipes::{
            ConnectNamedPipe, CreateNamedPipeW, GetNamedPipeClientProcessId, GetNamedPipeClientSessionId,
            GetNamedPipeServerProcessId, GetNamedPipeServerSessionId, PIPE_REJECT_REMOTE_CLIENTS,
            PIPE_TYPE_BYTE, PIPE_WAIT,
        },
        StationsAndDesktops::{CloseDesktop, GetThreadDesktop, GetUserObjectInformationW, OpenInputDesktop,
            DESKTOP_READOBJECTS, UOI_NAME},
        Threading::{
            CreateEventW, GetCurrentProcess, GetCurrentProcessId, GetCurrentThreadId, GetProcessTimes,
            OpenProcess, OpenProcessToken, WaitForSingleObject, PROCESS_QUERY_LIMITED_INFORMATION,
            PROCESS_SYNCHRONIZE,
        },
    },
};

const MAX_TOKEN_BYTES: usize = 64 * 1024;
const MAX_TIMEOUT_MS: u32 = 3_000;
const CANCEL_GRACE_MS: u32 = 250;
const IO_CHUNK: usize = 4096;
// Individual file/pipe rights only: no GENERIC_WRITE / FILE_APPEND_DATA /
// FILE_CREATE_PIPE_INSTANCE. First-instance + max-instances=1.
const CLIENT_ACCESS: u32 = FILE_READ_DATA | FILE_WRITE_DATA | FILE_READ_ATTRIBUTES | READ_CONTROL | SYNCHRONIZE;
const SE_GROUP_LOGON_ID_BITS: u32 = 0xc0000000;
const ACCESS_ALLOWED_ACE_TYPE_VALUE: u8 = 0;
const MEDIUM_INTEGRITY_RID: u32 = 0x2000;
static IN_FLIGHT: AtomicBool = AtomicBool::new(false);
static TRANSPORT_BROKEN: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TransportError {
    Busy, Disabled, InvalidTimeout, InvalidIdentity, UntrustedPeer, UnsafeSession,
    UnsafeAcl, InvalidFrame, ReadOnlyDispatch, Handshake, StaleInstance,
    Win32(u32), Timeout, UnretiredIo, ConnectionClosed,
}
type Result<T> = std::result::Result<T, TransportError>;
fn os_error() -> TransportError { TransportError::Win32(unsafe { GetLastError() }) }

struct CallGuard;
impl CallGuard {
    fn acquire() -> Result<Self> {
        if TRANSPORT_BROKEN.load(Ordering::Acquire) { return Err(TransportError::Disabled); }
        IN_FLIGHT.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .map_err(|_| TransportError::Busy)?;
        if TRANSPORT_BROKEN.load(Ordering::Acquire) {
            IN_FLIGHT.store(false, Ordering::Release);
            return Err(TransportError::Disabled);
        }
        Ok(Self)
    }
}
impl Drop for CallGuard { fn drop(&mut self) { IN_FLIGHT.store(false, Ordering::Release); } }

struct OwnedHandle(HANDLE);
impl OwnedHandle {
    fn new(h: HANDLE) -> Result<Self> {
        if h.is_null() || h == INVALID_HANDLE_VALUE { Err(os_error()) } else { Ok(Self(h)) }
    }
}
impl Drop for OwnedHandle { fn drop(&mut self) { unsafe { CloseHandle(self.0); } } }

struct LocalDescriptor(PSECURITY_DESCRIPTOR);
impl Drop for LocalDescriptor { fn drop(&mut self) { if !self.0.is_null() { unsafe { LocalFree(self.0); } } } }

#[derive(Clone, Debug, Eq, PartialEq)]
struct SidBytes(Vec<u8>);
impl SidBytes {
    fn parse(bytes: &[u8]) -> Result<Self> {
        // SID: revision, count, 6-byte big-endian authority, little-endian
        // subauthorities. All pointers have already been range-validated.
        if bytes.len() < 8 || bytes[0] != 1 || bytes[1] > 15 { return Err(TransportError::InvalidIdentity); }
        let len = 8 + usize::from(bytes[1]) * 4;
        let sid = bytes.get(..len).ok_or(TransportError::InvalidIdentity)?;
        Ok(Self(sid.to_vec()))
    }
    fn authority(&self) -> u64 {
        self.0[2..8].iter().fold(0u64, |v, &b| (v << 8) | u64::from(b))
    }
    fn sub(&self, n: usize) -> Option<u32> {
        let start = 8usize.checked_add(n.checked_mul(4)?)?;
        Some(u32::from_le_bytes(self.0.get(start..start.checked_add(4)?)?.try_into().ok()?))
    }
    fn is_logon(&self) -> bool { self.authority() == 5 && self.0[1] == 3 && self.sub(0) == Some(5) }
    fn is_medium(&self) -> bool { self.authority() == 16 && self.0[1] == 1 && self.sub(0) == Some(MEDIUM_INTEGRITY_RID) }
    fn logon_sddl(&self) -> Result<String> {
        if !self.is_logon() { return Err(TransportError::InvalidIdentity); }
        // Only numeric trusted logon SID components may enter SDDL.
        Ok(format!("S-1-5-5-{}-{}", self.sub(1).ok_or(TransportError::InvalidIdentity)?,
            self.sub(2).ok_or(TransportError::InvalidIdentity)?))
    }
}

/// Aligned bounded OS output; token structures may contain a pointer to a
/// SID in the returned allocation. Check that range before dereferencing.
struct TokenBuffer { words: Vec<usize>, len: usize }
impl TokenBuffer {
    fn query(token: HANDLE, class: TOKEN_INFORMATION_CLASS) -> Result<Self> {
        let mut needed = 0u32;
        let first = unsafe { GetTokenInformation(token, class, null_mut(), 0, &mut needed) };
        if first != 0 || unsafe { GetLastError() } != ERROR_INSUFFICIENT_BUFFER ||
            needed == 0 || needed as usize > MAX_TOKEN_BYTES {
            return Err(TransportError::InvalidIdentity);
        }
        let words = (needed as usize).div_ceil(size_of::<usize>());
        let mut buffer = vec![0usize; words];
        let mut returned = 0u32;
        if unsafe { GetTokenInformation(token, class, buffer.as_mut_ptr().cast(), needed, &mut returned) } == 0 ||
            returned == 0 || returned > needed { return Err(TransportError::InvalidIdentity); }
        Ok(Self { words: buffer, len: returned as usize })
    }
    fn read<T: Copy>(&self) -> Result<T> {
        if size_of::<T>() > self.len { return Err(TransportError::InvalidIdentity); }
        // Kernel filled the relevant structure into zero-initialized memory.
        Ok(unsafe { self.words.as_ptr().cast::<T>().read_unaligned() })
    }
    fn sid(&self, ptr: *mut c_void) -> Result<SidBytes> {
        let offset = (ptr as usize).checked_sub(self.words.as_ptr() as usize)
            .ok_or(TransportError::InvalidIdentity)?;
        if offset >= self.len { return Err(TransportError::InvalidIdentity); }
        let bytes = unsafe { std::slice::from_raw_parts(self.words.as_ptr().cast::<u8>().add(offset), self.len - offset) };
        SidBytes::parse(bytes)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct Identity {
    user: SidBytes,
    logon: SidBytes,
    integrity: SidBytes,
    session: u32,
    elevation_type: i32,
}
fn process_identity(process: HANDLE) -> Result<Identity> {
    let mut raw = null_mut();
    if unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut raw) } == 0 { return Err(TransportError::InvalidIdentity); }
    let token = OwnedHandle::new(raw)?;
    let user = TokenBuffer::query(token.0, TokenUser)?;
    let user = user.sid(user.read::<TOKEN_USER>()?.User.Sid)?;
    let logon = TokenBuffer::query(token.0, TokenLogonSid)?;
    let groups = logon.read::<TOKEN_GROUPS>()?;
    if groups.GroupCount != 1 || groups.Groups[0].Attributes & SE_GROUP_LOGON_ID_BITS != SE_GROUP_LOGON_ID_BITS {
        return Err(TransportError::InvalidIdentity);
    }
    let logon = logon.sid(groups.Groups[0].Sid)?;
    if !logon.is_logon() { return Err(TransportError::InvalidIdentity); }
    let integrity = TokenBuffer::query(token.0, TokenIntegrityLevel)?;
    let integrity = integrity.sid(integrity.read::<TOKEN_MANDATORY_LABEL>()?.Label.Sid)?;
    let session = TokenBuffer::query(token.0, TokenSessionId)?.read::<u32>()?;
    let elevated = TokenBuffer::query(token.0, TokenElevation)?.read::<TOKEN_ELEVATION>()?.TokenIsElevated;
    let elevation_type = TokenBuffer::query(token.0, TokenElevationType)?.read::<i32>()?;
    let app_container = TokenBuffer::query(token.0, TokenIsAppContainer)?.read::<u32>()?;
    if session == 0 || elevated != 0 || app_container != 0 || !integrity.is_medium() ||
        !matches!(elevation_type, 1 | 3) {
        return Err(TransportError::UnsafeSession);
    }
    Ok(Identity { user, logon, integrity, session, elevation_type })
}
fn current_identity() -> Result<Identity> { process_identity(unsafe { GetCurrentProcess() }) }

fn creation_time(process: HANDLE) -> Result<u64> {
    let (mut created, mut exit, mut kernel, mut user): (FILETIME, FILETIME, FILETIME, FILETIME) =
        unsafe { (zeroed(), zeroed(), zeroed(), zeroed()) };
    if unsafe { GetProcessTimes(process, &mut created, &mut exit, &mut kernel, &mut user) } == 0 {
        return Err(TransportError::InvalidIdentity);
    }
    let value = (u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime);
    if value == 0 { Err(TransportError::InvalidIdentity) } else { Ok(value) }
}
fn live(process: HANDLE) -> bool { unsafe { WaitForSingleObject(process, 0) == WAIT_TIMEOUT } }

/// Trusted host-captured process identity, held for duration of exchange.
/// Create from an already approved exact child/process, never a PID
/// provided by the pipe. Not Send/Sync; construct in the owning worker.
pub struct ExpectedPeer {
    pid: u32,
    created: u64,
    process: OwnedHandle,
    identity: Identity,
}
impl ExpectedPeer {
    pub fn capture(pid: u32) -> Result<Self> {
        if pid == 0 || pid == unsafe { GetCurrentProcessId() } { return Err(TransportError::InvalidIdentity); }
        let ours = current_identity()?;
        let process = OwnedHandle::new(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE, 0, pid) })?;
        if !live(process.0) { return Err(TransportError::UntrustedPeer); }
        let identity = process_identity(process.0)?;
        if identity != ours { return Err(TransportError::UntrustedPeer); }
        let created = creation_time(process.0)?;
        if !live(process.0) { return Err(TransportError::UntrustedPeer); }
        Ok(Self { pid, created, process, identity })
    }
}

fn wide(s: &str) -> Vec<u16> { s.encode_utf16().chain(Some(0)).collect() }
fn desktop_name(h: *mut c_void) -> Option<Vec<u16>> {
    if h.is_null() { return None; }
    let mut name = [0u16; 128];
    let mut returned = 0u32;
    if unsafe { GetUserObjectInformationW(h, UOI_NAME, name.as_mut_ptr().cast(),
        (name.len() * 2) as u32, &mut returned) } == 0 { return None; }
    let end = name.iter().position(|&x| x == 0)?;
    (end > 0).then(|| name[..end].to_vec())
}
fn normal_input_desktop() -> bool {
    unsafe {
        let ours = GetThreadDesktop(GetCurrentThreadId());
        let input = OpenInputDesktop(0, 0, DESKTOP_READOBJECTS);
        if input.is_null() { return false; }
        let same = desktop_name(ours).zip(desktop_name(input))
            .is_some_and(|(a, b)| a == b && a.as_slice() == [68u16,101,102,97,117,108,116]);
        CloseDesktop(input);
        same
    }
}
fn check_normal() -> Result<()> {
    if normal_input_desktop() { Ok(()) } else { Err(TransportError::UnsafeSession) }
}

fn endpoint_name(session: u32, instance: pm::InstanceId) -> Vec<u16> {
    wide(&format!(r"\\.\pipe\Hoek.ReadOnly.v2.{session}.{:032x}", instance.get()))
}
fn security_descriptor(identity: &Identity) -> Result<LocalDescriptor> {
    let sddl = wide(&format!("D:P(A;;0x{CLIENT_ACCESS:08x};;;{})", identity.logon.logon_sddl()?));
    let mut sd = null_mut();
    if unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl.as_ptr(), SDDL_REVISION_1, &mut sd, null_mut()) } == 0 ||
        sd.is_null() { return Err(TransportError::UnsafeAcl); }
    Ok(LocalDescriptor(sd))
}

/// Verify actual handle's protected DACL, not just what we requested at
/// creation. Single explicit allow ACE for exact logon SID and individual
/// rights; reject null/defaulted/inherited or broader ACL. If a Windows build
/// normalizes this differently, fail closed until reviewed/tested.
fn validate_acl(pipe: HANDLE, identity: &Identity) -> Result<()> {
    let mut raw = null_mut();
    let mut acl: *mut ACL = null_mut();
    let result = unsafe { GetSecurityInfo(pipe, SE_KERNEL_OBJECT, DACL_SECURITY_INFORMATION,
        null_mut(), null_mut(), &mut acl, null_mut(), &mut raw) };
    let sd = LocalDescriptor(raw);
    if result != 0 || sd.0.is_null() || acl.is_null() { return Err(TransportError::UnsafeAcl); }
    let (mut control, mut revision) = (0u16, 0u32);
    if unsafe { GetSecurityDescriptorControl(sd.0, &mut control, &mut revision) } == 0 ||
        control & SE_DACL_PROTECTED == 0 { return Err(TransportError::UnsafeAcl); }
    let (mut present, mut defaulted, mut actual) = (0, 0, null_mut());
    if unsafe { GetSecurityDescriptorDacl(sd.0, &mut present, &mut actual, &mut defaulted) } == 0 ||
        present == 0 || defaulted != 0 || actual != acl { return Err(TransportError::UnsafeAcl); }
    let acl_header = unsafe { acl.read_unaligned() };
    if acl_header.AceCount != 1 || usize::from(acl_header.AclSize) < size_of::<ACL>() {
        return Err(TransportError::UnsafeAcl);
    }
    let mut ace: *mut c_void = null_mut();
    if unsafe { GetAce(acl, 0, &mut ace) } == 0 || ace.is_null() { return Err(TransportError::UnsafeAcl); }
    let offset = (ace as usize).checked_sub(acl as usize).ok_or(TransportError::UnsafeAcl)?;
    let available = usize::from(acl_header.AclSize).checked_sub(offset).ok_or(TransportError::UnsafeAcl)?;
    if offset < size_of::<ACL>() || available < size_of::<ACCESS_ALLOWED_ACE>() { return Err(TransportError::UnsafeAcl); }
    let head = unsafe { ace.cast::<ACE_HEADER>().read_unaligned() };
    let sid_offset = offset_of!(ACCESS_ALLOWED_ACE, SidStart);
    let len = usize::from(head.AceSize);
    if head.AceType != ACCESS_ALLOWED_ACE_TYPE_VALUE || head.AceFlags != 0 ||
        len < sid_offset + 8 || len > available { return Err(TransportError::UnsafeAcl); }
    let access = unsafe { ace.cast::<ACCESS_ALLOWED_ACE>().read_unaligned() };
    if access.Mask != CLIENT_ACCESS { return Err(TransportError::UnsafeAcl); }
    let sid = SidBytes::parse(unsafe { std::slice::from_raw_parts(ace.cast::<u8>().add(sid_offset), len - sid_offset) })
        .map_err(|_| TransportError::UnsafeAcl)?;
    if sid != identity.logon { return Err(TransportError::UnsafeAcl); }
    Ok(())
}
#[derive(Clone, Copy)]
enum Side { Server, Client }

fn verify_peer(pipe: HANDLE, side: Side, ours: &Identity, expected: &ExpectedPeer) -> Result<()> {
    check_normal()?;
    if current_identity()? != *ours || expected.identity != *ours || !live(expected.process.0) ||
        creation_time(expected.process.0)? != expected.created || process_identity(expected.process.0)? != *ours {
        return Err(TransportError::UntrustedPeer);
    }
    let (mut pid, mut session) = (0u32, 0u32);
    let (pid_ok, session_ok) = unsafe {
        match side {
            Side::Server => (GetNamedPipeClientProcessId(pipe, &mut pid), GetNamedPipeClientSessionId(pipe, &mut session)),
            Side::Client => (GetNamedPipeServerProcessId(pipe, &mut pid), GetNamedPipeServerSessionId(pipe, &mut session)),
        }
    };
    if pid_ok == 0 || session_ok == 0 || pid != expected.pid || session != ours.session || !live(expected.process.0) {
        return Err(TransportError::UntrustedPeer);
    }
    validate_acl(pipe, ours)?;
    Ok(())
}

struct Deadline(Instant);
impl Deadline {
    fn new(ms: u32) -> Result<Self> {
        if ms == 0 || ms > MAX_TIMEOUT_MS { return Err(TransportError::InvalidTimeout); }
        Instant::now().checked_add(Duration::from_millis(u64::from(ms)))
            .map(Self).ok_or(TransportError::InvalidTimeout)
    }
    fn remaining(&self) -> Result<u32> {
        let now = Instant::now();
        if now >= self.0 { return Err(TransportError::Timeout); }
        let nanos = self.0.duration_since(now).as_nanos();
        Ok(nanos.div_ceil(1_000_000).min(u128::from(MAX_TIMEOUT_MS)) as u32)
    }
}

/// Boxed OVERLAPPED and buffer retain stable addresses through pending I/O.
/// If cancellation cannot be *proved* retired within a bounded grace period,
/// leak this one small allocation/event rather than freeing kernel-owned
/// memory; disable all further transport in this process. No per-request
/// unbounded leak or waiting forever. Process exit reclaims the resources.
struct IoContext { ov: OVERLAPPED, event: OwnedHandle, buffer: Vec<u8> }
impl IoContext {
    fn new(buffer: Vec<u8>) -> Result<Box<Self>> {
        if buffer.len() > IO_CHUNK { return Err(TransportError::InvalidFrame); }
        let event = OwnedHandle::new(unsafe { CreateEventW(null(), 1, 0, null()) })?;
        let mut ov: OVERLAPPED = unsafe { zeroed() };
        ov.hEvent = event.0;
        Ok(Box::new(Self { ov, event, buffer }))
    }
}

/// Wait for a started operation. GetOverlappedResult success/error after
/// signaled event proves completion, except IO_INCOMPLETE which must not
/// free memory. Never reuse OVERLAPPED or buffer while pending.
fn retire_io(pipe: HANDLE, ctx: Box<IoContext>, error: TransportError) -> TransportError {
    unsafe { CancelIoEx(pipe, &ctx.ov); }
    if unsafe { WaitForSingleObject(ctx.event.0, CANCEL_GRACE_MS) } == WAIT_OBJECT_0 {
        let mut bytes = 0u32;
        let ok = unsafe { GetOverlappedResult(pipe, &ctx.ov, &mut bytes, 0) };
        if ok != 0 || unsafe { GetLastError() } != ERROR_IO_INCOMPLETE { return error; }
    }
    TRANSPORT_BROKEN.store(true, Ordering::Release);
    // Keep OVERLAPPED, event and I/O buffer valid even after caller closes
    // pipe. One operation per process; no more after this failure.
    let _ = Box::leak(ctx);
    TransportError::UnretiredIo
}
fn complete(pipe: HANDLE, ctx: Box<IoContext>, immediate: bool, error: u32, deadline: &Deadline)
    -> Result<(Box<IoContext>, usize)>
{
    if !immediate {
        if error != ERROR_IO_PENDING { return Err(TransportError::Win32(error)); }
        let wait_ms = match deadline.remaining() {
            Ok(ms) => ms, Err(e) => return Err(retire_io(pipe, ctx, e)),
        };
        let wait = unsafe { WaitForSingleObject(ctx.event.0, wait_ms) };
        if wait != WAIT_OBJECT_0 {
            let failure = if wait == WAIT_TIMEOUT { TransportError::Timeout } else { os_error() };
            return Err(retire_io(pipe, ctx, failure));
        }
    }
    let mut bytes = 0u32;
    if unsafe { GetOverlappedResult(pipe, &ctx.ov, &mut bytes, 0) } == 0 {
        let err = unsafe { GetLastError() };
        if err == ERROR_IO_INCOMPLETE { return Err(retire_io(pipe, ctx, TransportError::Timeout)); }
        return Err(TransportError::Win32(err));
    }
    Ok((ctx, bytes as usize))
}

fn connect_server(pipe: HANDLE, deadline: &Deadline) -> Result<()> {
    deadline.remaining()?;
    let mut ctx = IoContext::new(Vec::new())?;
    let ok = unsafe { ConnectNamedPipe(pipe, &mut ctx.ov) } != 0;
    let err = if ok { 0 } else { unsafe { GetLastError() } };
    if !ok && err == ERROR_PIPE_CONNECTED { return Ok(()); } // no pending op
    complete(pipe, ctx, ok, err, deadline).map(|_| ())
}
fn read_exact(pipe: HANDLE, mut out: &mut [u8], deadline: &Deadline) -> Result<()> {
    while !out.is_empty() {
        deadline.remaining()?;
        let n = out.len().min(IO_CHUNK);
        let mut ctx = IoContext::new(vec![0; n])?;
        let ok = unsafe { ReadFile(pipe, ctx.buffer.as_mut_ptr(), n as u32, null_mut(), &mut ctx.ov) } != 0;
        let err = if ok { 0 } else { unsafe { GetLastError() } };
        let (ctx, got) = complete(pipe, ctx, ok, err, deadline)?;
        if got == 0 { return Err(TransportError::ConnectionClosed); }
        if got > n { return Err(TransportError::InvalidFrame); }
        let (head, tail) = out.split_at_mut(got);
        head.copy_from_slice(&ctx.buffer[..got]);
        out = tail;
    }
    Ok(())
}
fn write_all(pipe: HANDLE, mut input: &[u8], deadline: &Deadline) -> Result<()> {
    while !input.is_empty() {
        deadline.remaining()?;
        let n = input.len().min(IO_CHUNK);
        let mut ctx = IoContext::new(input[..n].to_vec())?;
        let ok = unsafe { WriteFile(pipe, ctx.buffer.as_ptr(), n as u32, null_mut(), &mut ctx.ov) } != 0;
        let err = if ok { 0 } else { unsafe { GetLastError() } };
        let (_, written) = complete(pipe, ctx, ok, err, deadline)?;
        if written == 0 { return Err(TransportError::ConnectionClosed); }
        if written > n { return Err(TransportError::InvalidFrame); }
        input = &input[written..];
    }
    Ok(())
}
fn read_frame(pipe: HANDLE, deadline: &Deadline) -> Result<wf::Frame> {
    let mut d = wf::StreamDecoder::new();
    let mut prefix = [0u8; wf::LENGTH_BYTES];
    read_exact(pipe, &mut prefix, deadline)?;
    if d.push(&prefix).map_err(|_| TransportError::InvalidFrame)? != prefix.len() { return Err(TransportError::InvalidFrame); }
    // Decoder bounded the global body length before any payload allocation.
    let body = u32::from_le_bytes(prefix) as usize;
    let mut header = [0u8; wf::HEADER_BYTES];
    read_exact(pipe, &mut header, deadline)?;
    if d.push(&header).map_err(|_| TransportError::InvalidFrame)? != header.len() { return Err(TransportError::InvalidFrame); }
    // Decoder checked tag/version/per-tag cap. Read no surplus bytes.
    let mut remaining = body.checked_sub(wf::HEADER_BYTES).ok_or(TransportError::InvalidFrame)?;
    let mut chunk = [0u8; IO_CHUNK];
    while remaining > 0 {
        let n = remaining.min(chunk.len());
        read_exact(pipe, &mut chunk[..n], deadline)?;
        if d.push(&chunk[..n]).map_err(|_| TransportError::InvalidFrame)? != n { return Err(TransportError::InvalidFrame); }
        remaining -= n;
    }
    d.finish().map_err(|_| TransportError::InvalidFrame)?;
    let frame = d.pop().ok_or(TransportError::InvalidFrame)?;
    if d.ready_frames() != 0 || d.pending_bytes() != 0 { return Err(TransportError::InvalidFrame); }
    Ok(frame)
}
fn write_frame(pipe: HANDLE, frame: &wf::Frame, deadline: &Deadline) -> Result<()> {
    let bytes = frame.encode().map_err(|_| TransportError::InvalidFrame)?;
    write_all(pipe, &bytes, deadline)
}

/// Explicit single local endpoint for independently approved peer. A caller
/// can bind on a bounded worker, signal readiness through its own internal
/// coordination, and serve one immutable snapshot request. No background
/// instance loop, automatic activation, or public endpoint discovery.
pub struct OneShotServer {
    pipe: OwnedHandle,
    instance: pm::InstanceId,
    ours: Identity,
    peer: ExpectedPeer,
    // Release process-wide guard only after pipe/peer handles close.
    _guard: CallGuard,
}
impl OneShotServer {
    pub fn bind(instance: pm::InstanceId, peer: ExpectedPeer) -> Result<Self> {
        let guard = CallGuard::acquire()?;
        check_normal()?;
        let ours = current_identity()?;
        if peer.identity != ours || !live(peer.process.0) { return Err(TransportError::UntrustedPeer); }
        let sd = security_descriptor(&ours)?;
        let attr = SECURITY_ATTRIBUTES { nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: sd.0, bInheritHandle: 0 };
        let name = endpoint_name(ours.session, instance);
        let pipe = OwnedHandle::new(unsafe {
            CreateNamedPipeW(name.as_ptr(), PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE |
                FILE_FLAG_OVERLAPPED | READ_CONTROL, PIPE_TYPE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                1, IO_CHUNK as u32, IO_CHUNK as u32, MAX_TIMEOUT_MS, &attr)
        })?;
        validate_acl(pipe.0, &ours)?;
        Ok(Self { _guard: guard, pipe, instance, ours, peer })
    }
    pub fn serve_one(self, state: &ro::ReadOnlyState, timeout_ms: u32) -> Result<()> {
        if self.instance != state.instance() { return Err(TransportError::StaleInstance); }
        let deadline = Deadline::new(timeout_ms)?;
        connect_server(self.pipe.0, &deadline)?;
        verify_peer(self.pipe.0, Side::Server, &self.ours, &self.peer)?;
        let hello = read_frame(self.pipe.0, &deadline)?;
        let mut gate = wf::IncomingGate::new(wf::IncomingSide::Server);
        gate.accept(&hello).map_err(|_| TransportError::Handshake)?;
        let (mut session, welcome) = ro::ReadOnlySession::negotiate(&hello, state)
            .map_err(|_| TransportError::Handshake)?;
        gate.confirm_handshake().map_err(|_| TransportError::Handshake)?;
        verify_peer(self.pipe.0, Side::Server, &self.ours, &self.peer)?;
        write_frame(self.pipe.0, &welcome, &deadline)?;
        let request = read_frame(self.pipe.0, &deadline)?;
        gate.accept(&request).map_err(|_| TransportError::Handshake)?;
        let reply = session.dispatch(&request, state).map_err(|_| TransportError::ReadOnlyDispatch)?;
        verify_peer(self.pipe.0, Side::Server, &self.ours, &self.peer)?;
        write_frame(self.pipe.0, &reply, &deadline)?;
        // Do not block on FlushFileBuffers waiting for a stalled peer. Close
        // after bounded acknowledgement: client sends no more requests, and
        // reads the complete response, then closes its end. Without a verified
        // final acknowledgement, return failure instead of claiming delivery.
        let ack = read_frame(self.pipe.0, &deadline)?;
        verify_peer(self.pipe.0, Side::Server, &self.ours, &self.peer)?;
        if ack.tag() != wf::FrameTag::RequestEnvelope || ack.text() != Some("{\"ack\":\"received\"}") {
            return Err(TransportError::InvalidFrame);
        }
        // No dispatch on the acknowledgement frame.
        Ok(())
    }
}

/// Bounded, authenticated read-only transport result. The frame contains
/// canonical status/overview JSON from the verified peer, not a decoded UI
/// model. Future adapter must fully parse/validate and assemble pages only
/// at the same instance/revision. No native action is inferred from reply.
pub fn request_once(instance: pm::InstanceId, peer: &ExpectedPeer, request: ro::ReadRequest, timeout_ms: u32)
    -> Result<wf::Frame>
{
    let _guard = CallGuard::acquire()?;
    check_normal()?;
    let ours = current_identity()?;
    if peer.identity != ours || !live(peer.process.0) { return Err(TransportError::UntrustedPeer); }
    let deadline = Deadline::new(timeout_ms)?;
    let name = endpoint_name(ours.session, instance);
    // No remote endpoint string or generic write; no wait/retry loop on
    // unavailable/busy pipes. Caller may explicitly retry a fresh exchange.
    let pipe = OwnedHandle::new(unsafe {
        CreateFileW(name.as_ptr(), CLIENT_ACCESS, 0, null(), OPEN_EXISTING,
            FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION, null_mut())
    })?;
    verify_peer(pipe.0, Side::Client, &ours, peer)?;
    let hello = wf::Frame::hello(wf::HelloFields { protocol_major: pm::PROTOCOL_MAJOR,
        min_minor: pm::PROTOCOL_MINOR, max_minor: pm::PROTOCOL_MINOR,
        requested_capabilities: pm::CAP_STATUS }).map_err(|_| TransportError::Handshake)?;
    write_frame(pipe.0, &hello, &deadline)?;
    let welcome = read_frame(pipe.0, &deadline)?;
    let mut gate = wf::IncomingGate::new(wf::IncomingSide::Client);
    gate.accept(&welcome).map_err(|_| TransportError::Handshake)?;
    let fields = welcome.welcome_fields().ok_or(TransportError::Handshake)?;
    if fields.instance != instance.get() || fields.protocol_major != pm::PROTOCOL_MAJOR ||
        fields.protocol_minor != pm::PROTOCOL_MINOR || fields.granted_capabilities != pm::CAP_STATUS {
        return Err(TransportError::Handshake);
    }
    verify_peer(pipe.0, Side::Client, &ours, peer)?;
    gate.confirm_handshake().map_err(|_| TransportError::Handshake)?;
    write_frame(pipe.0, &request.frame().map_err(|_| TransportError::InvalidFrame)?, &deadline)?;
    let response = read_frame(pipe.0, &deadline)?;
    gate.accept(&response).map_err(|_| TransportError::InvalidFrame)?;
    verify_peer(pipe.0, Side::Client, &ours, peer)?;
    // Correlation and type only. Full typed JSON validation remains future.
    let expected_type = match request.operation { ro::ReadOperation::Status => "status", ro::ReadOperation::Overview { .. } => "overview" };
    let kind = match response.tag() {
        wf::FrameTag::SnapshotEnvelope => expected_type,
        wf::FrameTag::ResponseEnvelope => "read-only-response",
        _ => return Err(TransportError::InvalidFrame),
    };
    let prefix = format!("{{\"type\":\"{kind}\",\"id\":{},\"instance\":\"{:032x}\",\"revision\":\"",
        request.id, instance.get());
    let tail = response.text().and_then(|s| s.strip_prefix(&prefix)).ok_or(TransportError::InvalidFrame)?;
    let (revision, rest) = tail.split_once('"').ok_or(TransportError::InvalidFrame)?;
    if revision.is_empty() || revision.len() > 20 || revision.starts_with('0') ||
        !revision.bytes().all(|b| b.is_ascii_digit()) || revision.parse::<u64>().is_err() ||
        !rest.starts_with(',') || !rest.ends_with('}') {
        return Err(TransportError::InvalidFrame);
    }
    // Dedicated fixed transport acknowledgement, not routed through any
    // command parser, enables bounded server close after response read.
    let ack = wf::Frame::new(wf::FrameTag::RequestEnvelope, b"{\"ack\":\"received\"}")
        .map_err(|_| TransportError::InvalidFrame)?;
    write_frame(pipe.0, &ack, &deadline)?;
    Ok(response)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_local_instance_endpoint_and_access_mask() {
        let name = endpoint_name(3, pm::InstanceId::new(1).unwrap());
        assert_eq!(String::from_utf16(&name[..name.len()-1]).unwrap(),
            r"\\.\pipe\Hoek.ReadOnly.v2.3.00000000000000000000000000000001");
        assert_eq!(CLIENT_ACCESS, 0x00120083);
        assert_eq!(CLIENT_ACCESS & 4, 0); // FILE_CREATE_PIPE_INSTANCE
    }
    #[test]
    fn sid_parser_checks_logon_medium_and_bounds() {
        let logon = SidBytes::parse(&[1,3,0,0,0,0,0,5,5,0,0,0,42,0,0,0,99,0,0,0]).unwrap();
        assert_eq!(logon.logon_sddl(), Ok("S-1-5-5-42-99".to_owned()));
        let medium = SidBytes::parse(&[1,1,0,0,0,0,0,16,0,32,0,0]).unwrap();
        assert!(medium.is_medium()); assert!(!logon.is_medium());
        assert!(SidBytes::parse(&[1,16,0,0,0,0,0,5]).is_err());
        assert!(SidBytes::parse(&[1,3,0,0,0,0,0,5]).is_err());
        assert!(medium.logon_sddl().is_err());
    }
    #[test]
    fn deadline_is_bounded_and_no_zero_or_over_limit() {
        assert!(Deadline::new(0).is_err());
        assert!(Deadline::new(MAX_TIMEOUT_MS + 1).is_err());
        assert!(Deadline::new(MAX_TIMEOUT_MS).unwrap().remaining().unwrap() <= MAX_TIMEOUT_MS);
    }
}
