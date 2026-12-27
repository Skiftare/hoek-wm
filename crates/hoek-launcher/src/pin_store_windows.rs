//! Windows local persistence for explicit pin Apply.
//!
//! The only production destination is FOLDERID_LocalAppData/Hoek/launcher-pins.v1.
//! Do not route a configured/custom path, user pin value, or command into this
//! API. Reads do not create folders, files or locks. Writes stage/sync in the
//! same guarded directory and serialize cooperating Hoek writers across
//! processes and Windows sessions with a deny-sharing lock file. An external
//! editor that deliberately ignores the lock can still rename files in the
//! final compare-to-replace interval; we revalidate immediately before replace
//! and verify the resulting revision, but do not claim a kernel transaction.
use super::{ApplyPlan, PinBook, PinError, PinSnapshot, MAX_BYTES};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::windows::{ffi::{OsStrExt,OsStringExt},fs::OpenOptionsExt,io::AsRawHandle};
use std::path::{Component,Path,PathBuf,Prefix};
use std::ptr::{null,null_mut};
use std::sync::atomic::{AtomicU64,Ordering};
use windows_sys::Win32::{
    Foundation::HANDLE,
    Storage::FileSystem::{BY_HANDLE_FILE_INFORMATION,GetDriveTypeW,GetFileInformationByHandle,
        MoveFileExW,ReplaceFileW,FILE_ATTRIBUTE_DIRECTORY,FILE_ATTRIBUTE_READONLY,FILE_ATTRIBUTE_REPARSE_POINT,
        FILE_FLAG_BACKUP_SEMANTICS,FILE_FLAG_OPEN_REPARSE_POINT,FILE_READ_ATTRIBUTES,FILE_LIST_DIRECTORY,
        FILE_SHARE_READ,FILE_SHARE_WRITE,FILE_SHARE_DELETE,MOVEFILE_WRITE_THROUGH},
    System::Com::{CoInitializeEx,CoTaskMemFree,CoUninitialize,COINIT_APARTMENTTHREADED,COINIT_DISABLE_OLE1DDE},
    UI::Shell::{SHGetKnownFolderPath,FOLDERID_LocalAppData,KF_FLAG_DONT_VERIFY},
};

const FILE_NAME:&str="launcher-pins.v1";
const LOCK_NAME:&str=".launcher-pins.lock";
const TEMP_PREFIX:&str=".launcher-pins-stage";
static NEXT_TEMP:AtomicU64=AtomicU64::new(1);

fn storage(msg:impl Into<String>)->PinError{PinError::Storage(msg.into())}
fn io_error(action:&str,e:io::Error)->PinError{storage(format!("Launcher pins: {action}: {e}"))}
fn wide(path:&Path)->Vec<u16>{path.as_os_str().encode_wide().chain(Some(0)).collect()}

struct ComApartment;
impl ComApartment {
    fn open()->Result<Self,PinError>{
        let result=unsafe{CoInitializeEx(null(),COINIT_APARTMENTTHREADED as u32|COINIT_DISABLE_OLE1DDE as u32)};
        if result<0{Err(storage(format!("Launcher pins: cannot initialize local known folder API ({result:#x})")))}else{Ok(Self)}
    }
}
impl Drop for ComApartment{fn drop(&mut self){unsafe{CoUninitialize();}}}

fn local_appdata()->Result<PathBuf,PinError>{
    // Resolve the OS-owned known folder rather than trusting an arbitrary
    // path argument (or a modified LOCALAPPDATA environment variable).
    let _apartment=ComApartment::open()?;
    unsafe{
        let mut path:*mut u16=null_mut();
        let hr=SHGetKnownFolderPath(&FOLDERID_LocalAppData,KF_FLAG_DONT_VERIFY as u32,null_mut(),&mut path);
        if hr<0 || path.is_null(){
            CoTaskMemFree(path.cast());
            return Err(storage("Launcher pins: local application data folder unavailable"));
        }
        let mut len=0;
        while len<=32767 && *path.add(len)!=0{len+=1;}
        let result=if len==0 || len>32767{
            Err(storage("Launcher pins: invalid local application data folder"))
        }else{
            Ok(PathBuf::from(std::ffi::OsString::from_wide(std::slice::from_raw_parts(path,len))))
        };
        CoTaskMemFree(path.cast());
        result
    }
}

fn fixed_local(path:&Path)->bool{
    let Some(Component::Prefix(prefix))=path.components().next() else{return false;};
    let letter=match prefix.kind(){Prefix::Disk(c)|Prefix::VerbatimDisk(c)=>c,_=>return false};
    path.is_absolute()
        && !path.components().any(|c|matches!(c,Component::ParentDir))
        && !path.as_os_str().encode_wide().any(|u|u==0)
        // DRIVE_FIXED = 3. Reject UNC, network-mapped, removable and device paths.
        && unsafe{GetDriveTypeW([letter as u16,58,92,0].as_ptr())==3}
}

fn information(file:&File)->Result<BY_HANDLE_FILE_INFORMATION,PinError>{
    let mut i=unsafe{std::mem::zeroed()};
    if unsafe{GetFileInformationByHandle(file.as_raw_handle() as HANDLE,&mut i)}==0 {
        return Err(io_error("cannot verify opened object",io::Error::last_os_error()));
    }
    Ok(i)
}
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
struct Identity{volume:u32,high:u32,low:u32}
fn identity(i:&BY_HANDLE_FILE_INFORMATION)->Identity{
    Identity{volume:i.dwVolumeSerialNumber,high:i.nFileIndexHigh,low:i.nFileIndexLow}
}
fn ordinary_file(file:&File)->Result<BY_HANDLE_FILE_INFORMATION,PinError>{
    let i=information(file)?;
    if i.dwFileAttributes & (FILE_ATTRIBUTE_DIRECTORY|FILE_ATTRIBUTE_REPARSE_POINT)!=0
        || i.nNumberOfLinks!=1 || !file.metadata().map_err(|e|io_error("cannot inspect file",e))?.is_file(){
        return Err(storage("Launcher pins: expected an ordinary single-link local file; no preference data read or changed"));
    }
    Ok(i)
}

fn open_directory(path:&Path,allow_child_write:bool)->Result<Option<File>,PinError>{
    // Opening the final component without following a junction/symlink, and
    // retaining each already-checked ancestor handle, prevents normal directory
    // moves/deletion during the short operation. Deny write/delete sharing on
    // the directory objects. Request FILE_LIST_DIRECTORY (but never list) so
    // sharing participates in a data-access open, not metadata-only access.
    // The final Hoek directory alone can share writes during the atomic
    // child rename. It still denies delete, so it cannot be renamed/swapped.
    let share=FILE_SHARE_READ|if allow_child_write{FILE_SHARE_WRITE}else{0};
    let f=match OpenOptions::new().access_mode(FILE_READ_ATTRIBUTES|FILE_LIST_DIRECTORY).share_mode(share)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS|FILE_FLAG_OPEN_REPARSE_POINT).open(path){
        Ok(f)=>f,
        Err(e) if e.kind()==io::ErrorKind::NotFound=>return Ok(None),
        Err(e)=>return Err(io_error("cannot guard local preference directory",e)),
    };
    let i=information(&f)?;
    if i.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY==0 || i.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT!=0 {
        return Err(storage("Launcher pins: directory is not an ordinary local directory (reparse points are unsupported)"));
    }
    Ok(Some(f))
}

struct Guard{
    dir:PathBuf,
    handles:Vec<File>,
    has_hoek:bool,
}
impl Guard{
    fn open(base:&Path)->Result<Self,PinError>{
        if !fixed_local(base){return Err(storage("Launcher pins: only a fixed local application data folder is supported"));}
        let mut handles=Vec::new();
        // Inspect/open root first, then each descendant, with all earlier
        // directory handles retained. No recursive traversal or enumerating.
        let ancestors:Vec<_>=base.ancestors().filter(|p|p.is_absolute()).collect();
        for path in ancestors.into_iter().rev(){
            let handle=open_directory(path,false)?.ok_or_else(||storage("Launcher pins: application data directory is missing"))?;
            handles.push(handle);
        }
        Ok(Self{dir:base.join("Hoek"),handles,has_hoek:false})
    }
    fn hoek(&mut self,create:bool)->Result<bool,PinError>{
        if self.has_hoek{return Ok(true);}
        let mut handle=open_directory(&self.dir,false)?;
        if handle.is_none() && create{
            match fs::create_dir(&self.dir){
                Ok(())=>{},
                Err(e) if e.kind()==io::ErrorKind::AlreadyExists=>{},
                Err(e)=>return Err(io_error("cannot create Hoek preferences directory",e)),
            }
            handle=open_directory(&self.dir,false)?;
            if handle.is_none(){return Err(storage("Launcher pins: newly created preference directory disappeared"));}
        }
        if let Some(handle)=handle{
            self.handles.push(handle);
            self.has_hoek=true;
        }
        Ok(self.has_hoek)
    }
    /// Windows same-directory MoveFileEx/ReplaceFile needs write sharing on
    /// the immediate destination directory. While our exclusive lock file
    /// and synced stage occupy Hoek, open a second same-identity handle
    /// sharing read/write but still denying delete; only then drop the strict
    /// handle. This leaves no directory-rename gap. All other ancestors stay
    /// strict; a reparse point cannot be set on a nonempty directory.
    fn permit_child_rename(&mut self)->Result<(),PinError>{
        if !self.has_hoek{return Err(storage("Launcher pins: preference directory unavailable"));}
        let old=self.handles.last().ok_or_else(||storage("Launcher pins: directory guard unavailable"))?;
        let old_info=information(old)?;
        if old_info.dwFileAttributes & (FILE_ATTRIBUTE_DIRECTORY|FILE_ATTRIBUTE_REPARSE_POINT)!=FILE_ATTRIBUTE_DIRECTORY{
            return Err(PinError::Conflict);
        }
        let compatible=open_directory(&self.dir,true)?.ok_or(PinError::Conflict)?;
        if identity(&information(&compatible)?)!=identity(&old_info){return Err(PinError::Conflict);}
        // Never drop both handles simultaneously: both deny FILE_SHARE_DELETE.
        let previous=self.handles.pop().ok_or(PinError::Conflict)?;
        self.handles.push(compatible);
        drop(previous);
        Ok(())
    }
    fn verify_hoek(&self)->Result<(),PinError>{
        let held=self.handles.last().ok_or(PinError::Conflict)?;
        let info=information(held)?;
        if info.dwFileAttributes & (FILE_ATTRIBUTE_DIRECTORY|FILE_ATTRIBUTE_REPARSE_POINT)!=FILE_ATTRIBUTE_DIRECTORY{
            return Err(PinError::Conflict);
        }
        let current=open_directory(&self.dir,true)?.ok_or(PinError::Conflict)?;
        if identity(&information(&current)?)!=identity(&info){return Err(PinError::Conflict);}
        Ok(())
    }
    fn target(&self)->PathBuf{self.dir.join(FILE_NAME)}
    fn lock(&self)->Result<File,PinError>{
        if !self.has_hoek{return Err(storage("Launcher pins: preference directory unavailable"));}
        // This fixed, zero-byte sidecar is created only on an explicit
        // changed Apply. Do not truncate or remove it when unlocking: keeping
        // the name stable avoids split locks if another process is starting.
        let lock=OpenOptions::new().read(true).write(true).create(true).share_mode(0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT).open(self.dir.join(LOCK_NAME))
            .map_err(|e|io_error("another writer may be applying; reopen before retrying",e))?;
        ordinary_file(&lock)?;
        Ok(lock)
    }
}

struct Held {
    _file:File,
    bytes:Vec<u8>,
    identity:Identity,
    readonly:bool,
}
fn read_ordinary(path:&Path)->Result<Option<Held>,PinError>{
    // Deny direct writes while retaining the read snapshot. Release the
    // probe immediately before the guarded atomic rename; external editors
    // are covered by optimistic byte/identity checks, not a kernel CAS.
    let mut file=match OpenOptions::new().read(true).share_mode(FILE_SHARE_READ|FILE_SHARE_DELETE)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT).open(path){
        Ok(f)=>f,
        Err(e) if e.kind()==io::ErrorKind::NotFound=>return Ok(None),
        Err(e)=>return Err(io_error("cannot open preference revision",e)),
    };
    let i=ordinary_file(&file)?;
    let len=((i.nFileSizeHigh as u64)<<32)|i.nFileSizeLow as u64;
    if len>MAX_BYTES as u64{return Err(PinError::TooLarge);}
    let mut bytes=Vec::with_capacity(len as usize);
    (&mut file).take(MAX_BYTES as u64+1).read_to_end(&mut bytes).map_err(|e|io_error("cannot read preference revision",e))?;
    if bytes.len()>MAX_BYTES{return Err(PinError::TooLarge);}
    if bytes.len() as u64!=len{return Err(PinError::Conflict);}
    Ok(Some(Held{_file:file,bytes,identity:identity(&i),readonly:i.dwFileAttributes&FILE_ATTRIBUTE_READONLY!=0}))
}
fn bytes_of(held:&Option<Held>)->Option<&[u8]>{held.as_ref().map(|h|h.bytes.as_slice())}

struct Stage{
    path:PathBuf,
    identity:Identity,
    // Clean pre-commit failures only when the exact original stage still
    // occupies its own generated path. Once replacement has been attempted,
    // outcomes can be ambiguous: do not auto-delete anything.
    cleanup:bool,
}
impl Drop for Stage{
    fn drop(&mut self){
        if !self.cleanup{return;}
        if let Ok(Some(held))=read_ordinary(&self.path){
            if held.identity==self.identity{
                // Read handle shares delete. This removes the exact stage name,
                // never follows a shortcut or directory reparse point.
                let _=fs::remove_file(&self.path);
            }
        }
    }
}
impl Stage{
    fn write(guard:&Guard,bytes:&[u8])->Result<Self,PinError>{
        if !guard.has_hoek || bytes.len()>MAX_BYTES{return Err(PinError::TooLarge);}
        for _ in 0..16{
            let seq=NEXT_TEMP.fetch_add(1,Ordering::Relaxed);
            if seq==u64::MAX{return Err(storage("Launcher pins: stage identifiers exhausted"));}
            let path=guard.dir.join(format!("{TEMP_PREFIX}-{}-{seq}.tmp",std::process::id()));
            let mut file=match OpenOptions::new().read(true).write(true).create_new(true).share_mode(FILE_SHARE_READ|FILE_SHARE_DELETE)
                .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT).open(&path){
                Ok(f)=>f,
                Err(e) if e.kind()==io::ErrorKind::AlreadyExists=>continue,
                Err(e)=>return Err(io_error("cannot stage pins",e)),
            };
            let i=ordinary_file(&file)?;
            let stage=Self{path,identity:identity(&i),cleanup:true};
            // Ensure the file handle is closed before Stage's cleanup can
            // reopen the path (an outstanding writer denies its read guard).
            let result=file.write_all(bytes).and_then(|_|file.sync_all());
            drop(file);
            result.map_err(|e|io_error("cannot sync staged pins",e))?;
            return Ok(stage);
        }
        Err(storage("Launcher pins: no safe unused stage filename"))
    }
}

pub struct PinStore{
    base:PathBuf,
    snapshot:PinSnapshot,
}
impl PinStore{
    pub fn open_default()->Result<Self,PinError>{Self::open_at(local_appdata()?)}
    // Internal only; tests use an owned disposable local directory. There is
    // deliberately no public arbitrary-path or custom config argument.
    fn open_at(base:PathBuf)->Result<Self,PinError>{
        let mut guard=Guard::open(&base)?;
        let bytes=if guard.hoek(false)?{read_ordinary(&guard.target())?.map(|h|h.bytes)}else{None};
        let snapshot=PinSnapshot::from_bytes(bytes)?;
        Ok(Self{base,snapshot})
    }
    pub fn book(&self)->&PinBook{self.snapshot.book()}

    /// Explicit Apply only. Return true only after a complete synced stage,
    /// atomic local replacement/creation, and exact read-back. No automatic
    /// retry, merge, or stale-pin pruning. On uncertain replacement, reopen.
    pub fn apply(&mut self,desired:PinBook)->Result<bool,PinError>{
        let mut guard=Guard::open(&self.base)?;
        let existed=guard.hoek(false)?;
        let initial=if existed{read_ordinary(&guard.target())?}else{None};
        if self.snapshot.plan(&desired,bytes_of(&initial))?==ApplyPlan::NoChange{return Ok(false);}
        drop(initial);
        if !existed{guard.hoek(true)?;}
        let _lock=guard.lock()?; // exclusive across all cooperating writers
        let target=guard.target();
        let current=read_ordinary(&target)?;
        let ApplyPlan::Stage{bytes,existed}=self.snapshot.plan(&desired,bytes_of(&current))? else{return Ok(false);};
        if current.as_ref().is_some_and(|h|h.readonly){
            return Err(storage("Launcher pins: preference file is read-only"));
        }
        let mut stage=Stage::write(&guard,&bytes)?;
        guard.permit_child_rename()?;
        // Reread both exact ordinary files just before commit. The per-user
        // lock excludes cooperating writers, ancestors stay guarded and same
        // parent identity remains pinned. External editors ignoring the lock
        // can still race after these handles close, as documented.
        let latest=read_ordinary(&target)?;
        if self.snapshot.plan(&desired,bytes_of(&latest))? != (ApplyPlan::Stage{bytes:bytes.clone(),existed})
            || latest.as_ref().map(|h|h.identity)!=current.as_ref().map(|h|h.identity)
            || latest.as_ref().is_some_and(|h|h.readonly){
            return Err(PinError::Conflict);
        }
        let staged=read_ordinary(&stage.path)?.ok_or_else(||storage("Launcher pins: staged file disappeared"))?;
        if staged.identity!=stage.identity || staged.bytes!=bytes || staged.readonly{return Err(PinError::Conflict);}
        guard.verify_hoek()?;
        let source_w=wide(&stage.path);
        let target_w=wide(&target);
        // ReplaceFileW/MoveFileExW can fail for open source or target handles
        // despite delete sharing; release only the verified file probes, not
        // the per-user writer lock or the no-delete directory guards.
        drop(staged);drop(latest);drop(current);
        stage.cleanup=false;
        let result=unsafe{
            if existed{
                // Preserve original ACL/attributes; never ignore merge errors.
                ReplaceFileW(target_w.as_ptr(),source_w.as_ptr(),null(),0,null(),null())
            }else{
                // No REPLACE_EXISTING: a concurrent creator is not overwritten.
                MoveFileExW(source_w.as_ptr(),target_w.as_ptr(),MOVEFILE_WRITE_THROUGH)
            }
        };
        if result==0{
            // ReplaceFileW can report partially completed operations. Leave
            // any surviving stage intact, report uncertainty, and never retry
            // or remove a name automatically after this boundary.
            return Err(io_error("replacement failed; reopen pins to inspect the actual revision",io::Error::last_os_error()));
        }
        guard.verify_hoek().map_err(|_|storage("Launcher pins: update may have landed; reopen before retrying"))?;
        let written=read_ordinary(&target).map_err(|_|storage("Launcher pins: update may have landed; reopen before retrying"))?;
        if bytes_of(&written)!=Some(bytes.as_slice()){
            return Err(storage("Launcher pins: update not verified; reopen before retrying"));
        }
        self.snapshot.accept(desired,bytes);
        Ok(true)
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    use crate::grid_model::{MenuRoot,ShortcutId};
    use crate::pin_store::LiveCatalog;

    struct TestDir(PathBuf);
    impl TestDir{
        fn create()->Self{
            let base=std::env::temp_dir();
            assert!(fixed_local(&base));
            for _ in 0..32{
                let p=base.join(format!("hoek-pins-test-{}-{}",std::process::id(),NEXT_TEMP.fetch_add(1,Ordering::Relaxed)));
                match fs::create_dir(&p){
                    Ok(())=>return Self(p),
                    Err(e) if e.kind()==io::ErrorKind::AlreadyExists=>continue,
                    Err(e)=>panic!("Cannot create isolated test directory: {e}"),
                }
            }
            panic!("No test directory")
        }
    }
    impl Drop for TestDir{fn drop(&mut self){let _=fs::remove_dir_all(&self.0);}}
    fn book(name:&str)->PinBook{
        let id=ShortcutId::from_relative(MenuRoot::User,PathBuf::from(name)).unwrap();
        let catalog=LiveCatalog::new([&id]);
        let mut book=PinBook::default();book.pin_live(&id,&catalog).unwrap();book
    }

    #[test]
    fn native_explicit_apply_noop_and_stale_writer(){
        let d=TestDir::create();
        let mut a=PinStore::open_at(d.0.clone()).unwrap();
        let mut b=PinStore::open_at(d.0.clone()).unwrap();
        assert_eq!(a.apply(PinBook::default()),Ok(false));
        assert!(!d.0.join("Hoek").exists());
        let desired=book("A.lnk");
        assert_eq!(a.apply(desired.clone()),Ok(true));
        assert_eq!(PinStore::open_at(d.0.clone()).unwrap().book(),&desired);
        assert_eq!(b.apply(book("B.lnk")),Err(PinError::Conflict));
        let next=book("B.lnk");
        assert_eq!(a.apply(next.clone()),Ok(true));
        assert_eq!(PinStore::open_at(d.0.clone()).unwrap().book(),&next);
        assert_eq!(a.apply(next),Ok(false));
    }

    #[test]
    fn native_malformed_and_hardlinked_file_are_not_overwritten(){
        let d=TestDir::create();
        let dir=d.0.join("Hoek");fs::create_dir(&dir).unwrap();
        let target=dir.join(FILE_NAME);
        fs::write(&target,b"bad pins").unwrap();
        assert!(PinStore::open_at(d.0.clone()).is_err());
        assert_eq!(fs::read(&target).unwrap(),b"bad pins");
        fs::remove_file(&target).unwrap();
        let other=d.0.join("other-owned-test-file");
        fs::write(&other,book("A.lnk").encode().unwrap()).unwrap();
        fs::hard_link(&other,&target).unwrap();
        assert!(PinStore::open_at(d.0.clone()).is_err());
        assert_eq!(fs::read(&other).unwrap(),book("A.lnk").encode().unwrap());
    }

    #[test]
    fn native_lock_prevents_concurrent_apply_without_clobbering(){
        let d=TestDir::create();
        let mut a=PinStore::open_at(d.0.clone()).unwrap();
        let desired=book("A.lnk");assert_eq!(a.apply(desired.clone()),Ok(true));
        let mut guard=Guard::open(&d.0).unwrap();
        assert!(guard.hoek(false).unwrap());
        let lock=guard.lock().unwrap();
        // Same-process opens also respect share mode, exercising the exact
        // cross-process lock primitive without needing to spawn a process.
        assert!(a.apply(book("B.lnk")).is_err());
        drop(lock);drop(guard);
        assert_eq!(PinStore::open_at(d.0.clone()).unwrap().book(),&desired);
    }
}
