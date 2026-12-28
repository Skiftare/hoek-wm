//! Read-only native observation of actual user and maintenance artifacts.
//! No Journal writer, MoveFileEx, installer, process control, random staging,
//! registry, service or shell mutation APIs exist in this module.
use super::Observed;
use crate::maintenance_policy::{Gate,Id,Phase,ProcessIdentity};
use crate::record::{decode_for_status,Error,Result,LOCK_NAME,RECORD_NAME,MAX_RECORD};
use std::{
    ffi::{c_void,OsString},fs::{self,File,OpenOptions},
    io::{self,Read},mem::{size_of,zeroed},os::windows::{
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
    fn GetProcessId(process:Handle)->u32;
    fn ProcessIdToSessionId(pid:u32,session:*mut u32)->Bool;
    fn GetProcessTimes(process:Handle,created:*mut FileTime,exited:*mut FileTime,
        kernel:*mut FileTime,user:*mut FileTime)->Bool;
    fn GetCurrentThread()->Handle;
    fn CloseHandle(handle:Handle)->Bool;
    fn GetDriveTypeW(root:*const u16)->u32;
    fn GetFileType(handle:Handle)->u32;
    fn GetFileInformationByHandle(handle:Handle,info:*mut ByHandleFileInformation)->Bool;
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
}
struct Token(Handle);
impl Token {
    fn session(&self)->Result<u32>{
        let mut session=0u32;let mut returned=0u32;
        if unsafe{GetTokenInformation(self.0,TOKEN_SESSION_ID,&mut session as *mut u32 as Handle,4,&mut returned)}==0
            || returned!=4{return Err(Error::UserContextUnverified);}
        Ok(session)
    }
}
impl Drop for Token{fn drop(&mut self){unsafe{CloseHandle(self.0);}}}
struct Descriptor(Handle);
impl Drop for Descriptor{fn drop(&mut self){if !self.0.is_null(){unsafe{LocalFree(self.0);}}}}
struct FolderMemory(*mut u16);
impl Drop for FolderMemory{fn drop(&mut self){if !self.0.is_null(){unsafe{CoTaskMemFree(self.0 as Handle);}}}}
struct Algorithm(Handle);
impl Drop for Algorithm{fn drop(&mut self){unsafe{BCryptCloseAlgorithmProvider(self.0,0);}}}

fn io_error(op:&'static str,e:io::Error)->Error {Error::Io(op,e.raw_os_error())}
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
/// Read the running process instance from its kernel handle, independently
/// of token session claims. A pseudo-handle is sufficient for our own live
/// process; this deliberately cannot authenticate an arbitrary peer PID.
fn current_process_identity()->Result<ProcessIdentity> {
    let process=unsafe{GetCurrentProcess()};
    let pid=unsafe{GetProcessId(process)};
    let mut session=0u32;
    let (mut created,mut exited,mut kernel,mut user):(FileTime,FileTime,FileTime,FileTime)=
        unsafe{(zeroed(),zeroed(),zeroed(),zeroed())};
    if pid==0 || unsafe{ProcessIdToSessionId(pid,&mut session)}==0
        || unsafe{GetProcessTimes(process,&mut created,&mut exited,&mut kernel,&mut user)}==0 {
        return Err(Error::UserContextUnverified);
    }
    let creation_100ns=(u64::from(created.hi)<<32)|u64::from(created.lo);
    Ok(ProcessIdentity{pid,session,creation_100ns})
}

fn verified_current_process(token_session:u32)->Result<ProcessIdentity>{
    let identity=current_process_identity()?;
    if !identity.matches_token_session(token_session){return Err(Error::UserContextUnverified);}
    Ok(identity)
}

/// Keep the aligned token information buffer for its SID pointer lifetime.
struct User { storage:Vec<usize>,sid_offset:usize,scope:Id }
impl User {
    fn sid(&self)->Handle{unsafe{(self.storage.as_ptr() as *const u8).add(self.sid_offset) as Handle}}
    fn current()->Result<Self>{
        // Refuse impersonation and elevated/session-0 contexts. This
        // preflight does not create or alter any file or token.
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
        let mut elevated=0u32;let mut returned=0;
        if unsafe{GetTokenInformation(token.0,TOKEN_ELEVATION,&mut elevated as *mut u32 as Handle,4,&mut returned)}==0
            || returned!=4 || elevated!=0 {return Err(Error::UserContextUnverified);}
        let session=token.session()?;
        // Never accept a token's session alone. Read the actual process
        // instance before profile/lock inspection; no reservation is made.
        verified_current_process(session)?;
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

const OWNER_NAME:&str="maintenance-owner-v1.lock";
enum Probe {
    Missing,
    Free(File),
    Busy,
}

/// Try an existing sentinel with exclusive sharing and read access only.
/// Never create, truncate, write, delete, rename or "repair" it.
fn probe(path:&Path,user:&User)->Result<Probe>{
    let f=match OpenOptions::new().read(true).share_mode(0)
        .custom_flags(OPEN_REPARSE_POINT).open(path){
        Ok(f)=>f,
        Err(e) if e.kind()==io::ErrorKind::NotFound=>{
            return match fs::symlink_metadata(path){
                Err(e) if e.kind()==io::ErrorKind::NotFound=>Ok(Probe::Missing),
                Ok(_)=>Err(Error::UnsafeFile),
                Err(e)=>Err(io_error("verify missing maintenance sentinel",e)),
            };
        },
        Err(e) if matches!(e.raw_os_error(),Some(32)|Some(33))=>return Ok(Probe::Busy),
        Err(e)=>return Err(io_error("inspect existing maintenance sentinel",e)),
    };
    if check_file(&f,user)?!=0{return Err(Error::UnsafeFile);}
    Ok(Probe::Free(f))
}
fn observed_record(path:&Path,user:&User)->Result<Option<crate::record::Record>>{
    let f=match OpenOptions::new().read(true).share_mode(0)
        .custom_flags(OPEN_REPARSE_POINT).open(path){
        Ok(f)=>f,
        Err(e) if e.kind()==io::ErrorKind::NotFound=>return Ok(None),
        Err(e)=>return Err(io_error("inspect existing maintenance record",e)),
    };
    let len=check_file(&f,user)?;
    if len==0 || len>MAX_RECORD as u64{return Err(Error::Corrupt);}
    let mut bytes=Vec::with_capacity(len as usize);
    f.take(MAX_RECORD as u64+1).read_to_end(&mut bytes)
        .map_err(|e|io_error("read maintenance record",e))?;
    if bytes.len() as u64!=len{return Err(Error::Corrupt);}
    Ok(Some(decode_for_status(&bytes,user.scope)?))
}
fn label(gate:Gate)->Result<&'static str>{
    Ok(match gate{
        Gate::Idle=>"Idle",
        Gate::Runtime{..}=>"Runtime",
        Gate::RecoveryPending{..}=>"RecoveryPending",
        Gate::Maintenance{phase,..}=>match phase{
            Phase::Preparing=>"Preparing",
            Phase::Prepared=>"Prepared",
            Phase::Executing=>"Executing",
        },
        Gate::Invalid=>return Err(Error::Corrupt),
    })
}

/// No path supplied by caller, no creation even on first run. Reading an
/// existing structurally valid record describes it; it does not prove actual
/// installed path/family/release. All initialized records are blocked by the
/// public preflight until a future exact-install adapter is integrated.
pub(crate) fn observe()->Result<Observed>{
    let user=User::current()?;
    let base=local_app_data()?;
    let dirs=directory_chain(&base)?;
    user.check_owner(dirs.last().ok_or(Error::UnsafeProfile)?)?;
    let root=base.join("Hoek");
    let dir=match open_directory(&root){
        Ok(d)=>d,
        Err(Error::Missing)=>{
            return match fs::symlink_metadata(&root){
                Err(e) if e.kind()==io::ErrorKind::NotFound=>Ok(Observed::CleanAbsent),
                Ok(_)=>Err(Error::UnsafeProfile),
                Err(e)=>Err(io_error("verify missing Hoek profile",e)),
            };
        },
        Err(e)=>return Err(e),
    };
    user.check_owner(&dir)?;
    // Inspect only names in Hoek's own fixed local profile. Unknown versions
    // and interrupted staging remnants fail closed, no contents enumerated.
    let mut any=false;
    for (index,entry) in fs::read_dir(&root).map_err(|e|io_error("inspect Hoek maintenance filenames",e))?.enumerate(){
        if index>=4096{return Ok(Observed::Unrecognized);}
        let entry=entry.map_err(|e|io_error("inspect Hoek profile entry",e))?;
        let name=entry.file_name().to_string_lossy().to_ascii_lowercase();
        if name.starts_with("maintenance-"){
            any=true;
            if !matches!(name.as_str(),LOCK_NAME|RECORD_NAME|OWNER_NAME){
                return Ok(Observed::Unrecognized);
            }
        }
    }
    // Probe owner before state lock, never wait. Hold free existing probe
    // handles until readback finishes; this is a momentary observation, not
    // lifetime exclusivity when a future coordinator participates.
    let owner=probe(&root.join(OWNER_NAME),&user)?;
    if matches!(&owner,Probe::Busy){return Ok(Observed::OwnerBusy);}
    let lock=probe(&root.join(LOCK_NAME),&user)?;
    if matches!(&lock,Probe::Busy){return Ok(Observed::StateBusy);}
    if matches!(&lock,Probe::Missing){
        // No state lock means no authority to read an existing record as
        // live state. Even an absent-looking name snapshot can have changed.
        let record_present=match fs::symlink_metadata(root.join(RECORD_NAME)){
            Ok(_)=>true,
            Err(e) if e.kind()==io::ErrorKind::NotFound=>false,
            Err(e)=>return Err(io_error("inspect unbound maintenance record",e)),
        };
        return Ok(if !any && !record_present && matches!(&owner,Probe::Missing){
            Observed::CleanAbsent
        }else{Observed::Incomplete});
    }
    // Existing state lock is held, and owner (if present/free) is held too.
    // The full decoded record, exact user scope and CRC are verified, but a
    // stored install key is never used as independent path authority.
    let state=match observed_record(&root.join(RECORD_NAME),&user)?{
        Some(record)=>Observed::Initialized(label(record.gate)?),
        None=>Observed::Incomplete,
    };
    // Explicit references ensure held File handles outlive readback.
    if let Probe::Free(f)=&owner{let _=f;}
    if let Probe::Free(f)=&lock{let _=f;}
    drop(lock);drop(owner);drop(dir);drop(dirs);
    Ok(state)
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test] fn kernel_process_instance_is_stable_and_wrong_session_is_denied(){
        // Read only the test process. No profile, filesystem, shell or
        // installer operations; safe even on session-0 Windows CI runners.
        let first=current_process_identity().unwrap();
        assert_eq!(first.pid,std::process::id());
        assert_ne!(first.creation_100ns,0);
        assert_eq!(current_process_identity().unwrap(),first);
        let mut raw=null_mut();
        assert_ne!(unsafe{OpenProcessToken(GetCurrentProcess(),TOKEN_QUERY,&mut raw)},0);
        assert!(!raw.is_null());
        let token=Token(raw);
        let token_session=token.session().unwrap();
        assert_eq!(token_session,first.session);
        assert_eq!(verified_current_process(token_session^1),Err(Error::UserContextUnverified));
        if token_session==0 {
            assert_eq!(verified_current_process(0),Err(Error::UserContextUnverified));
        } else {
            assert_eq!(verified_current_process(first.session),Ok(first));
        }
    }
}
