//! Future Hoek-owned maintenance journal, isolated prototype.
//!
//! The policy is in maintenance_policy. No runtime, installer, registry,
//! process termination or auto-recovery is connected to this module.
//! Trusted adapters MUST independently establish effective user, exact installation/
//! package identity, canonical installation path, complete process/session
//! inventory and recovery evidence. A caller-supplied key or MSI property is
//! not proof. Only this helper's current-user/local-profile ownership and
//! durable record identity are established here.
//!
//! A permanent, empty per-user lock file is opened with share_mode(0). It is
//! never deleted on unlock (deleting lock paths creates a split-lock race).
//! Hold the lock while collecting fresh evidence, deciding and persisting the
//! transition; release the OS handle on drop. Runtime/maintenance reservations
//! survive process death in the journal. No lifetime/clock-based clearing.
//! The CRC detects accidental corruption, NOT adversarial same-user tampering.
//! Directory handles prevent ordinary path rename/deletion while open;
//! reparse points, non-fixed drives, hard-linked files and foreign owners are
//! refused. Deployment must additionally review effective profile ACLs and
//! native package/transaction evidence before using this as an interlock.

use crate::maintenance_policy::{
    Block, Consent, CoordinatorProof, Evidence, Gate, Id, InstallKey, InstallProof,
    JournalProof, Lease, MsiStep, Outcome, Phase, Plan, ProcessIdentity, Release,
    RuntimeProof, TransactionProof, Version,
};

const MAGIC: [u8; 8] = *b"HKMNT001";
const MAX_RECORD: usize = 256;
const LOCK_NAME: &str = "maintenance-v1.lock";
const RECORD_NAME: &str = "maintenance-v1.bin";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Policy(Block),
    Corrupt,
    IdentityMismatch,
    GenerationExhausted,
    Missing,
    IncompleteInitialization,
    InitializationUnverified,
    UnsafeProfile,
    UnsafeFile,
    UserContextUnverified,
    Busy,
    Io(&'static str, Option<i32>),
    Changed,
    Poisoned,
}
impl From<Block> for Error {
    fn from(value: Block) -> Self { Error::Policy(value) }
}
type Result<T> = std::result::Result<T, Error>;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Record {
    pub key: InstallKey,
    pub generation: u64,
    pub gate: Gate,
}

/// Every mutating public operation applies the existing reviewed pure policy;
/// callers cannot serialize an arbitrary replacement gate via Journal.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Change {
    ReserveRuntime { release: Release, lease: Lease },
    RetireRuntime,
    CompleteRecovery { approved: Consent },
    BeginMaintenance { plan: Plan, lease: Lease, approved: Consent },
    Prepare,
    BeginTransaction,
    Finish { outcome: Outcome },
    RecoverAbandoned { outcome: Outcome, approved: Consent },
}

fn key_valid(k: InstallKey) -> bool {
    k.user.0 != [0;16] && k.directory != [0;32] && k.family.0 != [0;16]
}
fn gate_key(gate: Gate) -> Option<InstallKey> {
    match gate {
        Gate::Runtime{key,..}|Gate::RecoveryPending{key,..}=>Some(key),
        Gate::Maintenance{plan,..}=>Some(plan.key),
        _=>None,
    }
}
impl Record {
    fn validate(self) -> Result<()> {
        if self.generation == 0 || !key_valid(self.key) { return Err(Error::Corrupt); }
        self.gate.validate().map_err(|_|Error::Corrupt)?;
        if gate_key(self.gate).is_some_and(|k|k!=self.key) {
            return Err(Error::IdentityMismatch);
        }
        Ok(())
    }
    fn initial(key: InstallKey, ev: Evidence) -> Result<Self> {
        // Creation is explicit, never the default after a failed read.
        // All existing Hoek recovery families must have been checked.
        if !key_valid(key) || ev.key!=key { return Err(Error::IdentityMismatch); }
        if ev.journals!=JournalProof::Clear || ev.transaction!=TransactionProof::Clear {
            return Err(Error::InitializationUnverified);
        }
        let starter = match ev.runtime {
            RuntimeProof::Clear=>true,
            RuntimeProof::StarterOnly(lease)=> {
                lease.id.0 != [0;16] && lease.owner.pid!=0 && lease.owner.session!=0 &&
                lease.owner.creation_100ns!=0 && ev.coordinator==CoordinatorProof::Live(lease)
            },
            _=>false,
        };
        let install = match ev.installed {
            InstallProof::Absent=>ev.runtime==RuntimeProof::Clear,
            InstallProof::Exact(release)=>Plan{key,old:None,new:Some(release)}.operation().is_ok(),
            _=>false,
        };
        if !starter || !install { return Err(Error::InitializationUnverified); }
        Ok(Self{key,generation:1,gate:Gate::Idle})
    }
    fn next(self, change: Change, ev: Evidence) -> Result<Self> {
        self.validate()?;
        if ev.key!=self.key { return Err(Error::IdentityMismatch); }
        let gate=match change {
            Change::ReserveRuntime{release,lease}=>self.gate.reserve_runtime(self.key,release,lease,ev)?,
            Change::RetireRuntime=>self.gate.retire_runtime(ev)?,
            Change::CompleteRecovery{approved}=>self.gate.complete_recovery(approved,ev)?,
            Change::BeginMaintenance{plan,lease,approved}=>{
                if plan.key!=self.key{return Err(Error::IdentityMismatch);}
                self.gate.begin_maintenance(plan,lease,approved,ev)?
            },
            Change::Prepare=>self.gate.prepare(ev)?,
            Change::BeginTransaction=>self.gate.begin_transaction(ev)?,
            Change::Finish{outcome}=>self.gate.finish(outcome,ev)?,
            Change::RecoverAbandoned{outcome,approved}=>self.gate.recover_abandoned(outcome,approved,ev)?,
        };
        let next=Self{key:self.key,generation:self.generation.checked_add(1)
            .ok_or(Error::GenerationExhausted)?,gate};
        next.validate()?;
        Ok(next)
    }
}

/// Strict little-endian v1 format: fixed magic, generation, bound install key,
/// exact tagged record, CRC32. Unknown fields/versions/trailing bytes fail
/// closed, and no decode error becomes Idle. No strings or paths to interpret.
fn crc32(bytes:&[u8])->u32 {
    let mut crc=!0u32;
    for &byte in bytes {
        crc^=u32::from(byte);
        for _ in 0..8 {
            crc=(crc>>1)^(0xedb88320u32 & (0u32.wrapping_sub(crc&1)));
        }
    }
    !crc
}
fn put_release(b:&mut Vec<u8>,r:Release) {
    b.extend_from_slice(&r.product.0);
    b.push(r.version.major);b.push(r.version.minor);
    b.extend_from_slice(&r.version.build.to_le_bytes());
    b.extend_from_slice(&r.payload_sha256);
}
fn put_opt_release(b:&mut Vec<u8>,r:Option<Release>) {
    match r{None=>b.push(0),Some(r)=>{b.push(1);put_release(b,r);}}
}
fn put_lease(b:&mut Vec<u8>,l:Lease) {
    b.extend_from_slice(&l.id.0);
    b.extend_from_slice(&l.owner.pid.to_le_bytes());
    b.extend_from_slice(&l.owner.session.to_le_bytes());
    b.extend_from_slice(&l.owner.creation_100ns.to_le_bytes());
}
fn encode(record: Record) -> Result<Vec<u8>> {
    record.validate()?;
    let mut bytes=Vec::with_capacity(MAX_RECORD);
    bytes.extend_from_slice(&MAGIC);
    bytes.extend_from_slice(&record.generation.to_le_bytes());
    bytes.extend_from_slice(&record.key.user.0);
    bytes.extend_from_slice(&record.key.directory);
    bytes.extend_from_slice(&record.key.family.0);
    match record.gate {
        Gate::Idle=>bytes.push(0),
        Gate::Runtime{release,lease,..}=>{bytes.push(1);put_release(&mut bytes,release);put_lease(&mut bytes,lease);}
        Gate::RecoveryPending{release,..}=>{bytes.push(2);put_release(&mut bytes,release);}
        Gate::Maintenance{plan,lease,phase}=>{
            bytes.push(3);
            bytes.push(match phase {Phase::Preparing=>1,Phase::Prepared=>2,Phase::Executing=>3});
            put_opt_release(&mut bytes,plan.old);put_opt_release(&mut bytes,plan.new);
            put_lease(&mut bytes,lease);
        }
        Gate::Invalid=>return Err(Error::Corrupt),
    }
    let crc=crc32(&bytes);
    bytes.extend_from_slice(&crc.to_le_bytes());
    if bytes.len()>MAX_RECORD { return Err(Error::Corrupt); }
    Ok(bytes)
}
struct Reader<'a>(&'a [u8]);
impl Reader<'_> {
    fn take<const N:usize>(&mut self)->Result<[u8;N]> {
        if self.0.len()<N{return Err(Error::Corrupt);}
        let (part,rest)=self.0.split_at(N);self.0=rest;
        part.try_into().map_err(|_|Error::Corrupt)
    }
    fn byte(&mut self)->Result<u8>{Ok(self.take::<1>()?[0])}
    fn u16(&mut self)->Result<u16>{Ok(u16::from_le_bytes(self.take()?))}
    fn u32(&mut self)->Result<u32>{Ok(u32::from_le_bytes(self.take()?))}
    fn u64(&mut self)->Result<u64>{Ok(u64::from_le_bytes(self.take()?))}
    fn id(&mut self)->Result<Id>{Ok(Id(self.take()?))}
    fn release(&mut self)->Result<Release>{
        Ok(Release{product:self.id()?,version:Version{major:self.byte()?,minor:self.byte()?,build:self.u16()?},payload_sha256:self.take()?})
    }
    fn opt_release(&mut self)->Result<Option<Release>>{
        match self.byte()?{0=>Ok(None),1=>Ok(Some(self.release()?)),_=>Err(Error::Corrupt)}
    }
    fn lease(&mut self)->Result<Lease>{
        Ok(Lease{id:self.id()?,owner:ProcessIdentity{pid:self.u32()?,session:self.u32()?,creation_100ns:self.u64()?}})
    }
}
fn decode(bytes:&[u8],expected:InstallKey)->Result<Record>{
    if bytes.len()<4 || bytes.len()>MAX_RECORD || !key_valid(expected) {return Err(Error::Corrupt);}
    let (body,checksum)=bytes.split_at(bytes.len()-4);
    if checksum!=crc32(body).to_le_bytes(){return Err(Error::Corrupt);}
    let mut r=Reader(body);
    if r.take::<8>()?!=MAGIC{return Err(Error::Corrupt);}
    let generation=r.u64()?;
    let key=InstallKey{user:r.id()?,directory:r.take()?,family:r.id()?};
    if key!=expected{return Err(Error::IdentityMismatch);}
    let gate=match r.byte()? {
        0=>Gate::Idle,
        1=>Gate::Runtime{key,release:r.release()?,lease:r.lease()?},
        2=>Gate::RecoveryPending{key,release:r.release()?},
        3=>{
            let phase=match r.byte()?{1=>Phase::Preparing,2=>Phase::Prepared,3=>Phase::Executing,_=>return Err(Error::Corrupt)};
            let plan=Plan{key,old:r.opt_release()?,new:r.opt_release()?};
            Gate::Maintenance{plan,lease:r.lease()?,phase}
        },
        _=>return Err(Error::Corrupt),
    };
    if !r.0.is_empty(){return Err(Error::Corrupt);}
    let record=Record{key,generation,gate};record.validate()?;Ok(record)
}

/// Pure commit contract shared by native persistence and tests. A competing or
/// stale file must not be overwritten merely because a transition was legal
/// in memory. Compare exact prior record, including generation.
fn check_prior(actual:Option<Record>,prior:Option<Record>)->Result<()> {
    if actual==prior{Ok(())}else{Err(Error::Changed)}
}

#[cfg(windows)]
mod native {
    use super::*;
    use std::{
        ffi::{c_void,OsString},fs::{self,File,OpenOptions},
        io::{self,Read,Write},mem::{size_of,zeroed},os::windows::{
            ffi::{OsStrExt,OsStringExt},fs::{MetadataExt,OpenOptionsExt},io::AsRawHandle,
        },path::{Component,Path,PathBuf,Prefix},ptr::{null,null_mut},
    };
    type Handle=*mut c_void;
    type Bool=i32;
    #[repr(C)]
    struct Guid{a:u32,b:u16,c:u16,d:[u8;8]}
    const LOCAL_APP_DATA:Guid=Guid{a:0xf1b32785,b:0x6fba,c:0x4fcf,d:[0x9d,0x55,0x7b,0x8e,0x7f,0x15,0x70,0x91]};
    const REPARSE:u32=0x400;
    const OPEN_REPARSE_POINT:u32=0x00200000;
    const BACKUP_SEMANTICS:u32=0x02000000;
    const SHARE_READ:u32=1;
    const SHARE_WRITE:u32=2;
    const REPLACE_EXISTING:u32=1;
    const WRITE_THROUGH:u32=8;
    const DRIVE_FIXED:u32=3;
    const FILE_TYPE_DISK:u32=1;
    const TOKEN_QUERY:u32=8;
    const ERROR_NO_TOKEN:i32=1008;
    const ERROR_INSUFFICIENT_BUFFER:i32=122;
    const TOKEN_USER:u32=1;
    const TOKEN_SESSION_ID:u32=12;
    const TOKEN_ELEVATION:u32=20;
    const OWNER_INFORMATION:u32=0x1;
    const DACL_INFORMATION:u32=0x4;
    const SE_FILE_OBJECT:u32=1;
    #[repr(C)]
    struct FileTime{lo:u32,hi:u32}
    #[repr(C)]
    struct ByHandleFileInformation{
        attrs:u32,created:FileTime,access:FileTime,write:FileTime,
        volume:u32,size_hi:u32,size_lo:u32,links:u32,index_hi:u32,index_lo:u32,
    }
    #[link(name="kernel32")]
    extern "system"{
        fn GetCurrentProcess()->Handle;
        fn GetCurrentThread()->Handle;
        fn CloseHandle(handle:Handle)->Bool;
        fn GetDriveTypeW(root:*const u16)->u32;
        fn GetFileType(handle:Handle)->u32;
        fn GetFileInformationByHandle(handle:Handle,info:*mut ByHandleFileInformation)->Bool;
        fn MoveFileExW(from:*const u16,to:*const u16,flags:u32)->Bool;
        fn LocalFree(handle:Handle)->Handle;
    }
    #[link(name="advapi32")]
    extern "system"{
        fn OpenProcessToken(process:Handle,access:u32,token:*mut Handle)->Bool;
        fn OpenThreadToken(thread:Handle,access:u32,open_as_self:Bool,token:*mut Handle)->Bool;
        fn GetTokenInformation(token:Handle,class:u32,buffer:Handle,len:u32,returned:*mut u32)->Bool;
        fn IsValidSid(sid:Handle)->Bool;
        fn EqualSid(left:Handle,right:Handle)->Bool;
        fn GetSecurityInfo(handle:Handle,kind:u32,information:u32,owner:*mut Handle,group:*mut Handle,
            dacl:*mut Handle,sacl:*mut Handle,descriptor:*mut Handle)->u32;
    }
    #[link(name="shell32")]
    extern "system" {fn SHGetKnownFolderPath(id:*const Guid,flags:u32,token:Handle,path:*mut *mut u16)->i32;}
    #[link(name="ole32")]
    extern "system" {fn CoTaskMemFree(memory:Handle);}
    #[link(name="bcrypt")]
    extern "system" {
        fn BCryptOpenAlgorithmProvider(handle:*mut Handle,alg:*const u16,implementation:*const u16,flags:u32)->i32;
        fn BCryptHash(alg:Handle,secret:*mut u8,secret_len:u32,input:*mut u8,input_len:u32,output:*mut u8,output_len:u32)->i32;
        fn BCryptCloseAlgorithmProvider(handle:Handle,flags:u32)->i32;
        fn BCryptGenRandom(alg:Handle,buf:*mut u8,len:u32,flags:u32)->i32;
    }
    struct Token(Handle);
    impl Drop for Token{fn drop(&mut self){unsafe{CloseHandle(self.0);}}}
    struct Descriptor(Handle);
    impl Drop for Descriptor{fn drop(&mut self){if !self.0.is_null(){unsafe{LocalFree(self.0);}}}}
    struct FolderMemory(*mut u16);
    impl Drop for FolderMemory{fn drop(&mut self){if !self.0.is_null(){unsafe{CoTaskMemFree(self.0 as Handle);}}}}
    struct Algorithm(Handle);
    impl Drop for Algorithm{fn drop(&mut self){unsafe{BCryptCloseAlgorithmProvider(self.0,0);}}}

    fn io_error(op:&'static str,e:io::Error)->Error {Error::Io(op,e.raw_os_error())}
    fn last(op:&'static str)->Error{io_error(op,io::Error::last_os_error())}
    fn wide(p:&Path)->Vec<u16>{p.as_os_str().encode_wide().chain(Some(0)).collect()}
    fn raw(f:&File)->Handle{f.as_raw_handle() as Handle}

    fn sha256(bytes:&[u8])->Result<[u8;32]> {
        let name:[u16;7]=[83,72,65,50,53,54,0]; // SHA256
        let mut h=null_mut();
        if unsafe{BCryptOpenAlgorithmProvider(&mut h,name.as_ptr(),null(),0)}<0 || h.is_null(){
            return Err(Error::UserContextUnverified);
        }
        let alg=Algorithm(h);
        let mut input=bytes.to_vec();let mut out=[0u8;32];
        let count=u32::try_from(input.len()).map_err(|_|Error::UserContextUnverified)?;
        if unsafe{BCryptHash(alg.0,null_mut(),0,input.as_mut_ptr(),count,out.as_mut_ptr(),32)}<0{
            return Err(Error::UserContextUnverified);
        }
        Ok(out)
    }
    fn random_name()->Result<String>{
        let mut bytes=[0u8;16];
        if unsafe{BCryptGenRandom(null_mut(),bytes.as_mut_ptr(),16,2)}<0 || bytes==[0;16]{
            return Err(Error::Io("maintenance random staging name",None));
        }
        Ok(format!("maintenance-v1-{}.tmp",u128::from_le_bytes(bytes).to_be_bytes()
            .iter().map(|x|format!("{x:02x}")).collect::<String>()))
    }

    /// Keep the aligned token information buffer for its SID pointer lifetime.
    struct User { storage:Vec<usize>,sid_offset:usize,scope:Id }
    impl User {
        fn sid(&self)->Handle{unsafe{(self.storage.as_ptr() as *const u8).add(self.sid_offset) as Handle}}
        fn current()->Result<Self>{
            // The first native version deliberately refuses impersonation and
            // elevated/session-0 contexts. A future MSI adapter must establish
            // its actual unelevated user context rather than bypass this.
            let mut thread_token=null_mut();
            if unsafe{OpenThreadToken(GetCurrentThread(),TOKEN_QUERY,1,&mut thread_token)}!=0{
                drop(Token(thread_token));return Err(Error::UserContextUnverified);
            }
            if io::Error::last_os_error().raw_os_error()!=Some(ERROR_NO_TOKEN){
                return Err(Error::UserContextUnverified);
            }
            let mut token=null_mut();
            if unsafe{OpenProcessToken(GetCurrentProcess(),TOKEN_QUERY,&mut token)}==0 || token.is_null(){
                return Err(Error::UserContextUnverified);
            }
            let token=Token(token);
            let mut elevated=0u32;let mut session=0u32;let mut returned=0;
            if unsafe{GetTokenInformation(token.0,TOKEN_ELEVATION,&mut elevated as *mut u32 as Handle,4,&mut returned)}==0
                || returned!=4 || elevated!=0 {return Err(Error::UserContextUnverified);}
            if unsafe{GetTokenInformation(token.0,TOKEN_SESSION_ID,&mut session as *mut u32 as Handle,4,&mut returned)}==0
                || returned!=4 || session==0{return Err(Error::UserContextUnverified);}
            let mut needed=0;
            if unsafe{GetTokenInformation(token.0,TOKEN_USER,null_mut(),0,&mut needed)}!=0
                || io::Error::last_os_error().raw_os_error()!=Some(ERROR_INSUFFICIENT_BUFFER)
                || needed < size_of::<usize>() as u32 || needed>8192{
                return Err(Error::UserContextUnverified);
            }
            let words=(needed as usize).div_ceil(size_of::<usize>());
            let mut storage=vec![0usize;words];let cap=words*size_of::<usize>();
            let mut written=0;
            if unsafe{GetTokenInformation(token.0,TOKEN_USER,storage.as_mut_ptr() as Handle,cap as u32,&mut written)}==0
                || written as usize>cap || written<size_of::<usize>() as u32{return Err(Error::UserContextUnverified);}
            let start=storage.as_ptr() as usize;
            // SID_AND_ATTRIBUTES starts with PSID; bound pointer and the
            // complete variable-length SID inside the returned buffer.
            let pointer=storage[0];let offset=pointer.checked_sub(start).ok_or(Error::UserContextUnverified)?;
            let bound=written as usize;
            if offset>bound || bound-offset<8{return Err(Error::UserContextUnverified);}
            let count=unsafe{*((start+offset+1) as *const u8)} as usize;
            let len=8+4*count;
            if count>15 || len>bound-offset || unsafe{IsValidSid(pointer as Handle)}==0{
                return Err(Error::UserContextUnverified);
            }
            let digest=sha256(unsafe{std::slice::from_raw_parts(pointer as *const u8,len)})?;
            let scope=Id(digest[..16].try_into().map_err(|_|Error::UserContextUnverified)?);
            if scope.0==[0;16]{return Err(Error::UserContextUnverified);}
            Ok(Self{storage,sid_offset:offset,scope})
        }
        fn check_owner(&self,file:&File)->Result<()>{
            let mut owner=null_mut();let mut acl=null_mut();let mut sd=null_mut();
            let result=unsafe{GetSecurityInfo(raw(file),SE_FILE_OBJECT,OWNER_INFORMATION|DACL_INFORMATION,
                &mut owner,null_mut(),&mut acl,null_mut(),&mut sd)};
            let _guard=Descriptor(sd);
            if result!=0||owner.is_null()||acl.is_null()||unsafe{EqualSid(owner,self.sid())}==0{
                return Err(Error::UnsafeFile);
            }
            // Owner and non-null DACL are necessary, not a complete ACL proof.
            // Effective permissions review remains an adapter deployment gate.
            Ok(())
        }
    }

    fn local_app_data()->Result<PathBuf>{
        let mut p=null_mut();
        let hr=unsafe{SHGetKnownFolderPath(&LOCAL_APP_DATA,0,null_mut(),&mut p)};
        let memory=FolderMemory(p);
        if hr<0||memory.0.is_null(){return Err(Error::UnsafeProfile);}
        let mut len=0usize;
        while len<32768 && unsafe{*memory.0.add(len)}!=0 {len+=1;}
        if len==0||len==32768{return Err(Error::UnsafeProfile);}
        Ok(PathBuf::from(OsString::from_wide(unsafe{std::slice::from_raw_parts(memory.0,len)})))
    }

    /// Open every directory component without following reparse points;
    /// never accept UNC/device/relative paths or a non-fixed drive. Hold
    /// directory handles with no delete sharing while the journal is open.
    fn directory_chain(path:&Path)->Result<Vec<File>>{
        let mut parts=path.components();
        let prefix=match parts.next(){Some(Component::Prefix(p)) if matches!(p.kind(),Prefix::Disk(_))=>p,
            _=>return Err(Error::UnsafeProfile)};
        if !matches!(parts.next(),Some(Component::RootDir)){return Err(Error::UnsafeProfile);}
        let mut walked=PathBuf::from(prefix.as_os_str());walked.push(Path::new("\\"));
        if unsafe{GetDriveTypeW(wide(&walked).as_ptr())}!=DRIVE_FIXED{return Err(Error::UnsafeProfile);}
        let mut handles=vec![open_directory(&walked)?];
        for component in parts{
            let Component::Normal(name)=component else{return Err(Error::UnsafeProfile);};
            walked.push(name);
            handles.push(open_directory(&walked)?);
        }
        if handles.len()<2{return Err(Error::UnsafeProfile);}
        Ok(handles)
    }
    fn open_directory(path:&Path)->Result<File>{
        let f=OpenOptions::new().read(true).share_mode(SHARE_READ|SHARE_WRITE)
            .custom_flags(OPEN_REPARSE_POINT|BACKUP_SEMANTICS).open(path)
            .map_err(|e|if e.kind()==io::ErrorKind::NotFound{Error::Missing}else{io_error("open profile directory",e)})?;
        let m=f.metadata().map_err(|e|io_error("inspect profile directory",e))?;
        if !m.is_dir()||m.file_attributes()&REPARSE!=0||unsafe{GetFileType(raw(&f))}!=FILE_TYPE_DISK{
            return Err(Error::UnsafeProfile);
        }
        Ok(f)
    }
    fn check_file(f:&File,user:&User)->Result<u64>{
        let m=f.metadata().map_err(|e|io_error("inspect maintenance file",e))?;
        let mut info:ByHandleFileInformation=unsafe{zeroed()};
        if !m.is_file() || m.file_attributes()&REPARSE!=0 ||
            unsafe{GetFileType(raw(f))}!=FILE_TYPE_DISK ||
            unsafe{GetFileInformationByHandle(raw(f),&mut info)}==0 || info.links!=1 ||
            info.attrs&REPARSE!=0 {
            return Err(Error::UnsafeFile);
        }
        user.check_owner(f)?;
        Ok(m.len())
    }
    fn acquire(path:&Path,user:&User,allow_create:bool)->Result<(File,bool)>{
        let open=|new:bool|{
            let mut o=OpenOptions::new();
            o.read(true).write(true).share_mode(0).custom_flags(OPEN_REPARSE_POINT);
            if new{o.create_new(true);}
            o.open(path)
        };
        let (file,created)=if allow_create {
            match open(true){
                Ok(f)=>(f,true),
                Err(e) if e.kind()==io::ErrorKind::AlreadyExists=>(open(false).map_err(lock_error)?,false),
                Err(e)=>return Err(lock_error(e)),
            }
        }else{(open(false).map_err(lock_error)?,false)};
        if check_file(&file,user)?!=0{return Err(Error::UnsafeFile);}
        // Empty lock is authority only through exclusive OS sharing, not
        // persisted data. Its file survives all successes and crashes.
        if created {file.sync_all().map_err(|e|io_error("sync lock",e))?;}
        Ok((file,created))
    }
    fn lock_error(e:io::Error)->Error{
        match e.raw_os_error(){Some(32)|Some(33)=>Error::Busy,_ if e.kind()==io::ErrorKind::NotFound=>Error::Missing,
            _=>io_error("acquire maintenance lock",e)}
    }
    fn read(path:&Path,user:&User,key:InstallKey)->Result<Option<Record>>{
        let f=match OpenOptions::new().read(true).share_mode(0).custom_flags(OPEN_REPARSE_POINT).open(path){
            Ok(f)=>f,Err(e) if e.kind()==io::ErrorKind::NotFound=>return Ok(None),
            Err(e)=>return Err(io_error("open maintenance record",e)),
        };
        let len=check_file(&f,user)?;
        if len==0||len>MAX_RECORD as u64{return Err(Error::Corrupt);}
        let mut bytes=Vec::with_capacity(len as usize);
        f.take(MAX_RECORD as u64+1).read_to_end(&mut bytes).map_err(|e|io_error("read maintenance record",e))?;
        if bytes.len() as u64!=len{return Err(Error::Corrupt);}
        Ok(Some(decode(&bytes,key)?))
    }

    /// First durable record uses no-clobber atomic rename. Later replacement
    /// compares exact previous generation/content while account lock is held.
    /// Staged file is flushed before rename; WRITE_THROUGH plus readback.
    /// On any uncertain I/O error, do not report success or permit mutation;
    /// keep the durable old/new record and any owned staging temp for diagnosis.
    fn save(root:&Path,user:&User,key:InstallKey,prior:Option<Record>,next:Record)->Result<()>{
        if next.key!=key{return Err(Error::IdentityMismatch);}
        let path=root.join(RECORD_NAME);
        check_prior(read(&path,user,key)?,prior)?;
        let bytes=encode(next)?;
        let temp=root.join(random_name()?);
        let mut f=OpenOptions::new().write(true).read(true).create_new(true).share_mode(0)
            .custom_flags(OPEN_REPARSE_POINT).open(&temp).map_err(|e|io_error("stage maintenance record",e))?;
        if check_file(&f,user)?!=0{return Err(Error::UnsafeFile);}
        f.write_all(&bytes).and_then(|_|f.sync_all()).map_err(|e|io_error("sync staged maintenance record",e))?;
        drop(f);
        check_prior(read(&path,user,key)?,prior)?;
        let flags=WRITE_THROUGH|if prior.is_some(){REPLACE_EXISTING}else{0};
        if unsafe{MoveFileExW(wide(&temp).as_ptr(),wide(&path).as_ptr(),flags)}==0{
            return Err(last("atomic maintenance record rename"));
        }
        check_prior(read(&path,user,key)?,Some(next))
    }

    /// Holds the account-wide lock and validated profile path for lifetime.
    /// The caller must take fresh OS evidence *while holding* this guard.
    /// Dropping releases only handles, never clears the durable reservation.
    pub struct Journal{
        root:PathBuf,user:User,record:Record,poisoned:bool,
        _lock:File,_dirs:Vec<File>,
    }
    impl Journal{
        /// Derive the policy scope for the actual unelevated interactive
        /// process user, using the first 16 bytes of SHA-256(binary SID).
        /// No username, environment path, or caller string is accepted.
        pub fn current_scope()->Result<Id>{Ok(User::current()?.scope)}

        /// Fixed Known Folder LocalAppData/Hoek only. This opens existing
        /// state and never creates profile/lock/journal files.
        /// Initial creation is explicit and requires trusted clean evidence;
        /// existing lock with missing record is ambiguous and never reset.
        pub fn open_existing(expected:InstallKey)->Result<Self>{
            Self::open_inner(expected,None::<fn()->Result<Evidence>>)
        }
        /// Explicit first-use route. Perform a non-mutating preflight before
        /// calling; the supplied trusted proof callback is executed again
        /// only after the account lock is acquired. If initialization fails
        /// after creating the sentinel, the missing journal stays ambiguous
        /// (explicit future repair, never reset automatically).
        pub fn open_or_initialize<F:FnOnce()->Result<Evidence>>(expected:InstallKey,prove:F)->Result<Self>{
            Self::open_inner(expected,Some(prove))
        }
        fn open_inner<F:FnOnce()->Result<Evidence>>(expected:InstallKey,init:Option<F>)->Result<Self>{
            let user=User::current()?;
            if !key_valid(expected)||expected.user!=user.scope{return Err(Error::IdentityMismatch);}
            let base=local_app_data()?;
            let dirs=directory_chain(&base)?;
            // LocalAppData itself must be owned by the current user.
            user.check_owner(dirs.last().ok_or(Error::UnsafeProfile)?)?;
            let root=base.join("Hoek");
            Self::open_at(root,dirs,user,expected,init)
        }
        fn open_at<F:FnOnce()->Result<Evidence>>(root:PathBuf,mut dirs:Vec<File>,user:User,expected:InstallKey,init:Option<F>)->Result<Self>{
            if !key_valid(expected)||expected.user!=user.scope{return Err(Error::IdentityMismatch);}
            if init.is_some(){
                match fs::create_dir(&root){
                    Ok(())=>{},
                    Err(e) if e.kind()==io::ErrorKind::AlreadyExists=>{},
                    Err(e)=>return Err(io_error("create Hoek profile directory",e)),
                }
            }
            let dir=open_directory(&root)?;
            user.check_owner(&dir)?;
            dirs.push(dir);
            let (lock,created)=acquire(&root.join(LOCK_NAME),&user,init.is_some())?;
            let record=match read(&root.join(RECORD_NAME),&user,expected)?{
                Some(record)=>record,
                None if !created=>return Err(Error::IncompleteInitialization),
                None=>{
                    let prove=init.ok_or(Error::IncompleteInitialization)?;
                    // Fresh evidence is gathered UNDER the exclusive lock.
                    let first=Record::initial(expected,prove()?)?;
                    save(&root,&user,expected,None,first)?;
                    first
                }
            };
            Ok(Self{root,user,record,poisoned:false,_lock:lock,_dirs:dirs})
        }
        fn verify_current(&mut self)->Result<()>{
            if self.poisoned{return Err(Error::Poisoned);}
            let checked=read(&self.root.join(RECORD_NAME),&self.user,self.record.key)
                .and_then(|r|check_prior(r,Some(self.record)));
            if checked.is_err(){self.poisoned=true;}
            checked
        }
        pub fn snapshot(&mut self)->Result<Record>{self.verify_current()?;Ok(self.record)}
        /// Persist before any permitted OS mutation. If sync/rename/readback
        /// fails this guard is poisoned; reacquire and explicitly reconcile.
        pub fn apply(&mut self,change:Change,ev:Evidence)->Result<Record>{
            self.verify_current()?;
            let next=self.record.next(change,ev)?;
            if let Err(e)=save(&self.root,&self.user,self.record.key,Some(self.record),next){
                self.poisoned=true;return Err(e);
            }
            self.record=next;Ok(next)
        }
        pub fn authorize_msi(&mut self,step:MsiStep,ev:Evidence)->Result<()>{
            self.verify_current()?;
            if ev.key!=self.record.key{return Err(Error::IdentityMismatch);}
            self.record.gate.authorize_msi(step,ev)?;Ok(())
        }
        pub fn admit_runtime_component(&mut self,lease:Lease,ev:Evidence)->Result<()>{
            self.verify_current()?;
            if ev.key!=self.record.key{return Err(Error::IdentityMismatch);}
            self.record.gate.admit_runtime_component(self.record.key,lease,ev)?;Ok(())
        }
    }

    #[cfg(test)]
    mod windows_tests{
        use super::*;
        use crate::maintenance_lock::tests::{evidence,lease,plan,release};
        // Private synthetic root, not the real Hoek profile. No runtime,
        // installer or system settings are touched. Run only on a disposable
        // Windows CI/VM test account with ordinary unelevated user rights.
        struct Lab{root:PathBuf,key:InstallKey}
        impl Lab{
            fn make()->Result<Self>{
                let user=User::current()?;
                let parent=local_app_data()?;
                let root=parent.join(format!("Hoek-test-{}",random_name()?));
                // CREATE_NEW semantics for the directory; never reuse an
                // unexpected preexisting path, even in the lab.
                fs::create_dir(&root).map_err(|e|io_error("create test profile",e))?;
                let key=InstallKey{user:user.scope,directory:[2;32],family:Id([3;16])};
                Ok(Self{root,key})
            }
            fn open(&self,init:Option<Evidence>)->Result<Journal>{
                let user=User::current()?;
                let parent=self.root.parent().ok_or(Error::UnsafeProfile)?;
                let dirs=directory_chain(parent)?;
                Journal::open_at(self.root.clone(),dirs,user,self.key,
                    init.map(|ev|move ||Ok(ev)))
            }
            fn ev(&self)->Evidence{Evidence{key:self.key,..evidence()}}
        }
        impl Drop for Lab{
            fn drop(&mut self){
                // Only known fixture files, never recursive deletion.
                let _=fs::remove_file(self.root.join(RECORD_NAME));
                let _=fs::remove_file(self.root.join(LOCK_NAME));
                let _=fs::remove_dir(&self.root);
            }
        }
        #[test]
        #[ignore = "requires disposable ordinary non-elevated Windows GUI VM account"]
        fn actual_exclusive_handle_and_retained_runtime() {
            let lab=Lab::make().unwrap();
            let mut j=lab.open(Some(lab.ev())).unwrap();
            assert!(matches!(lab.open(None),Err(Error::Busy)));
            let ev=Evidence{runtime:RuntimeProof::StarterOnly(lease(9)),..lab.ev()};
            j.apply(Change::ReserveRuntime{release:release(1),lease:lease(9)},ev).unwrap();
            drop(j); // simulated abrupt owner/handle disappearance: no auto-clear
            let mut next=lab.open(None).unwrap();
            assert!(matches!(next.snapshot().unwrap().gate,Gate::Runtime{..}));
            assert_eq!(next.apply(Change::RetireRuntime,lab.ev()),Err(Error::Policy(Block::OwnerUnverified)));
            let ev=Evidence{coordinator:CoordinatorProof::Exited(lease(9)),..lab.ev()};
            assert_eq!(next.apply(Change::RetireRuntime,ev).unwrap().gate,Gate::Idle);
        }
        #[test]
        #[ignore = "requires disposable ordinary non-elevated Windows GUI VM account"]
        fn actual_corruption_and_missing_record_do_not_reset() {
            let lab=Lab::make().unwrap();drop(lab.open(Some(lab.ev())).unwrap());
            let path=lab.root.join(RECORD_NAME);
            let original=fs::read(&path).unwrap();
            let mut corrupt=original;corrupt[9]^=1;fs::write(&path,&corrupt).unwrap();
            assert!(matches!(lab.open(Some(lab.ev())),Err(Error::Corrupt)));
            assert_eq!(fs::read(&path).unwrap(),corrupt);
            fs::remove_file(&path).unwrap();
            assert!(matches!(lab.open(Some(lab.ev())),Err(Error::IncompleteInitialization)));
            assert!(!path.exists());
        }
        #[test]
        #[ignore = "requires disposable ordinary non-elevated Windows GUI VM account"]
        fn actual_abandoned_maintenance_retained_until_verified_recovery() {
            let lab=Lab::make().unwrap();let mut j=lab.open(Some(lab.ev())).unwrap();
            let p=Plan{key:lab.key,..plan()};
            j.apply(Change::BeginMaintenance{plan:p,lease:lease(9),approved:Consent::Explicit},lab.ev()).unwrap();
            j.apply(Change::Prepare,lab.ev()).unwrap();j.apply(Change::BeginTransaction,lab.ev()).unwrap();
            drop(j);
            let mut j=lab.open(None).unwrap();
            let ev=Evidence{coordinator:CoordinatorProof::Exited(lease(9)),journals:JournalProof::Pending,..lab.ev()};
            assert_eq!(j.apply(Change::RecoverAbandoned{outcome:Outcome::RolledBack,approved:Consent::Explicit},ev),
                Err(Error::Policy(Block::RecoveryPending)));
            assert!(matches!(j.snapshot().unwrap().gate,Gate::Maintenance{phase:Phase::Executing,..}));
            let ev=Evidence{journals:JournalProof::Clear,..ev};
            assert_eq!(j.apply(Change::RecoverAbandoned{outcome:Outcome::RolledBack,approved:Consent::Explicit},ev)
                .unwrap().gate,Gate::Idle);
        }
    }
}
#[cfg(windows)]
pub use native::Journal;

#[cfg(test)]
mod tests{
    use super::*;
    use crate::maintenance_policy::{PreservationProof,RuntimeProof};
    pub(super) fn key()->InstallKey{InstallKey{user:Id([1;16]),directory:[2;32],family:Id([3;16])}}
    pub(super) fn release(n:u8)->Release{
        Release{product:Id([n+10;16]),version:Version{major:0,minor:3,build:n.into()},payload_sha256:[n;32]}
    }
    pub(super) fn lease(n:u8)->Lease{
        Lease{id:Id([n;16]),owner:ProcessIdentity{pid:n.into(),session:1,creation_100ns:n.into()}}
    }
    pub(super) fn plan()->Plan{Plan{key:key(),old:Some(release(1)),new:Some(release(2))}}
    pub(super) fn evidence()->Evidence{
        Evidence{key:key(),runtime:RuntimeProof::Clear,journals:JournalProof::Clear,
            transaction:TransactionProof::Clear,installed:InstallProof::Exact(release(1)),
            coordinator:CoordinatorProof::Live(lease(9)),preservation:PreservationProof::Verified}
    }
    fn idle()->Record{Record::initial(key(),evidence()).unwrap()}
    fn prepared()->Record{
        idle().next(Change::BeginMaintenance{plan:plan(),lease:lease(9),approved:Consent::Explicit},evidence())
            .unwrap().next(Change::Prepare,evidence()).unwrap()
    }
    #[test] fn crc_known_vector(){assert_eq!(crc32(b"123456789"),0xcbf43926);}
    #[test] fn roundtrip_all_record_states(){
        let records=[
            idle(),
            Record{key:key(),generation:2,gate:Gate::Runtime{key:key(),release:release(1),lease:lease(9)}},
            Record{key:key(),generation:3,gate:Gate::RecoveryPending{key:key(),release:release(1)}},
            prepared(),prepared().next(Change::BeginTransaction,evidence()).unwrap(),
        ];
        for r in records{let bytes=encode(r).unwrap();assert_eq!(decode(&bytes,key()),Ok(r));}
    }
    #[test] fn corruption_and_truncation_are_not_idle(){
        let bytes=encode(prepared()).unwrap();
        for n in 0..bytes.len(){
            let mut copy=bytes.clone();copy[n]^=1;
            assert_eq!(decode(&copy,key()),Err(Error::Corrupt));
            assert_eq!(decode(&bytes[..n],key()),Err(Error::Corrupt));
        }
        let mut trailing=bytes;trailing.push(0);assert_eq!(decode(&trailing,key()),Err(Error::Corrupt));
    }
    #[test] fn checksum_valid_unknown_tag_rejected(){
        let mut bytes=encode(idle()).unwrap();
        let n=bytes.len();bytes[n-5]=255;let crc=crc32(&bytes[..n-4]);bytes[n-4..].copy_from_slice(&crc.to_le_bytes());
        assert_eq!(decode(&bytes,key()),Err(Error::Corrupt));
    }
    #[test] fn exact_identity_and_generation_required(){
        assert_eq!(decode(&encode(idle()).unwrap(),InstallKey{directory:[4;32],..key()}),Err(Error::IdentityMismatch));
        assert_eq!(encode(Record{generation:0,..idle()}),Err(Error::Corrupt));
        let bad=Record{gate:Gate::Runtime{key:InstallKey{family:Id([4;16]),..key()},release:release(1),lease:lease(9)},..idle()};
        assert_eq!(encode(bad),Err(Error::IdentityMismatch));
        let exhausted=Record{generation:u64::MAX,..idle()};
        assert_eq!(exhausted.next(Change::BeginMaintenance{plan:plan(),lease:lease(9),approved:Consent::Explicit},evidence()),
            Err(Error::GenerationExhausted));
    }
    #[test] fn no_initialization_on_unknown_runtime_journal_or_transaction(){
        for ev in [
            Evidence{runtime:RuntimeProof::SameInstallPresent,..evidence()},
            Evidence{journals:JournalProof::Pending,..evidence()},
            Evidence{transaction:TransactionProof::Unverified,..evidence()},
            Evidence{installed:InstallProof::Unverified,..evidence()},
            Evidence{runtime:RuntimeProof::StarterOnly(lease(8)),..evidence()},
        ]{assert_eq!(Record::initial(key(),ev),Err(Error::InitializationUnverified));}
        assert!(Record::initial(key(),Evidence{runtime:RuntimeProof::StarterOnly(lease(9)),..evidence()}).is_ok());
    }
    #[test] fn no_clobber_compare_prior_and_stale_generation(){
        let prior=idle();let next=prepared();
        assert_eq!(check_prior(Some(prior),None),Err(Error::Changed));
        assert_eq!(check_prior(Some(next),Some(prior)),Err(Error::Changed));
        assert_eq!(check_prior(None,Some(prior)),Err(Error::Changed));
        assert_eq!(check_prior(Some(prior),Some(prior)),Ok(()));
    }
    #[test] fn retained_marker_blocks_start_until_explicit_verified_recovery(){
        let executing=prepared().next(Change::BeginTransaction,evidence()).unwrap();
        let restored=decode(&encode(executing).unwrap(),key()).unwrap();
        assert_eq!(restored.next(Change::ReserveRuntime{release:release(1),lease:lease(9)},evidence()),
            Err(Error::Policy(Block::MaintenanceHeld)));
        let gone=Evidence{coordinator:CoordinatorProof::Exited(lease(9)),..evidence()};
        assert_eq!(restored.next(Change::RecoverAbandoned{outcome:Outcome::RolledBack,approved:Consent::Missing},gone),
            Err(Error::Policy(Block::ApprovalRequired)));
        let result=restored.next(Change::RecoverAbandoned{outcome:Outcome::RolledBack,approved:Consent::Explicit},gone).unwrap();
        assert_eq!(result.gate,Gate::Idle);
        assert_eq!(result.generation,restored.generation+1);
    }
}
