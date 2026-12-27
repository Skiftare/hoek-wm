//! Opt-in taskbar lifecycle with durable ownership. AutoHide only changes the
//! documented AppBar state; Hide additionally hides the one verified Explorer
//! taskbar, and only while a ready Hoek bottom AppBar owns that monitor.
//! No registry writes, process termination, global work-area override, injection,
//! repeated hide enforcement or shortcut/notification interception.
//! Sources: Microsoft ABM_GETSTATE/SETSTATE, ShowWindowAsync, IsWindowVisible,
//! SetPropW/RemovePropW. THide's public architecture informed the comparison;
//! no external implementation is copied.

const MAGIC_V1: &[u8;8]=b"HOEKTB01";
const MAGIC_V2: &[u8;8]=b"HOEKTB02";
const AUTOHIDE:u32=1;
const ALWAYS_ON_TOP:u32=2;
const KNOWN_FLAGS:u32=AUTOHIDE|ALWAYS_ON_TOP;
const MAX_OWNER:usize=32767;
const MAX_JOURNAL:u64=70000;

#[derive(Clone,Copy,Debug,Eq,PartialEq)]
struct Flags{original:u32,applied:u32}
impl Flags{
    fn new(original:u32)->Result<Self,String>{
        if original&!KNOWN_FLAGS!=0{return Err("Unsupported taskbar flags".into());}
        Ok(Self{original,applied:original|AUTOHIDE})
    }
    fn changed(self)->bool{self.original!=self.applied}
    fn should_restore(self,current:u32)->bool{self.changed()&&current==self.applied}
}
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
struct Generation{pid:u32,created:u64}
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
struct Bar{
    hwnd:u64,
    thread:u32,
    secondary:bool,
    visible:bool,
}
impl Bar{
    fn same_window(self,other:Self)->bool{
        self.hwnd==other.hwnd&&self.thread==other.thread&&self.secondary==other.secondary
    }
}
#[derive(Clone,Debug,Eq,PartialEq)]
struct Owned{
    flags:Flags,
    owner:Vec<u16>,
    generation:Generation,
    nonce:u64,
    /// Full Hide is supported only with one monitor and a single primary bar.
    /// Originally hidden bars are not claimed. The visibility snapshot remains
    /// part of the journal to guard restoration and future schema validation.
    bar:Option<Bar>,
}
#[derive(Clone,Debug,Eq,PartialEq)]
enum Record{Legacy(Flags),Owned(Owned)}
fn get32(r:&mut std::io::Cursor<&[u8]>)->Result<u32,String>{
    use std::io::Read;let mut b=[0;4];r.read_exact(&mut b).map_err(|_|"Truncated taskbar journal")?;Ok(u32::from_le_bytes(b))
}
fn get64(r:&mut std::io::Cursor<&[u8]>)->Result<u64,String>{
    use std::io::Read;let mut b=[0;8];r.read_exact(&mut b).map_err(|_|"Truncated taskbar journal")?;Ok(u64::from_le_bytes(b))
}
fn put32(b:&mut Vec<u8>,n:u32){b.extend_from_slice(&n.to_le_bytes());}
fn put64(b:&mut Vec<u8>,n:u64){b.extend_from_slice(&n.to_le_bytes());}
impl Record{
    fn flags(&self)->Flags{match self{Self::Legacy(f)=>*f,Self::Owned(o)=>o.flags}}
    fn encode(&self)->Result<Vec<u8>,String>{
        let mut bytes=match self{Self::Legacy(_)=>MAGIC_V1.to_vec(),Self::Owned(_)=>MAGIC_V2.to_vec()};
        let f=self.flags();put32(&mut bytes,f.original);put32(&mut bytes,f.applied);
        if let Self::Owned(o)=self{
            if o.owner.is_empty()||o.owner.len()>MAX_OWNER||o.owner.contains(&0){return Err("Invalid taskbar journal owner".into());}
            put32(&mut bytes,o.owner.len() as u32);
            for unit in &o.owner{bytes.extend_from_slice(&unit.to_le_bytes());}
            put32(&mut bytes,o.generation.pid);put64(&mut bytes,o.generation.created);put64(&mut bytes,o.nonce);
            put32(&mut bytes,o.bar.is_some() as u32);
            if let Some(b)=o.bar{
                put64(&mut bytes,b.hwnd);put32(&mut bytes,b.thread);put32(&mut bytes,b.secondary as u32);put32(&mut bytes,b.visible as u32);
            }
        }
        // Validate the same representation recovery will consume.
        Self::decode(&bytes)?;
        Ok(bytes)
    }
    fn decode(bytes:&[u8])->Result<Self,String>{
        use std::io::{Cursor,Read};
        if bytes.len()<16||bytes.len() as u64>MAX_JOURNAL{return Err("Invalid taskbar journal size".into());}
        let mut r=Cursor::new(&bytes[8..]);
        let original=get32(&mut r)?;let applied=get32(&mut r)?;let f=Flags::new(original)?;
        if f.applied!=applied{return Err("Invalid taskbar journal flags".into());}
        if bytes.starts_with(MAGIC_V1){
            if bytes.len()!=16||!f.changed(){return Err("Invalid legacy taskbar journal".into());}
            return Ok(Self::Legacy(f));
        }
        if !bytes.starts_with(MAGIC_V2){return Err("Unknown taskbar journal".into());}
        let n=get32(&mut r)? as usize;
        if n==0||n>MAX_OWNER{return Err("Invalid taskbar journal owner length".into());}
        let mut raw=vec![0;n*2];r.read_exact(&mut raw).map_err(|_|"Truncated taskbar journal owner")?;
        let owner:Vec<u16>=raw.chunks_exact(2).map(|p|u16::from_le_bytes([p[0],p[1]])).collect();
        if owner.contains(&0){return Err("Invalid taskbar journal owner".into());}
        let generation=Generation{pid:get32(&mut r)?,created:get64(&mut r)?};let nonce=get64(&mut r)?;
        if generation.pid==0||generation.created==0||nonce==0{return Err("Invalid taskbar generation".into());}
        let bar=match get32(&mut r)?{
            0=>None,
            1=>{
                let hwnd=get64(&mut r)?;let thread=get32(&mut r)?;let secondary=get32(&mut r)?;let visible=get32(&mut r)?;
                if hwnd==0||thread==0||secondary!=0||visible!=1{return Err("Unowned or unsupported taskbar record".into());}
                Some(Bar{hwnd,thread,secondary:false,visible:true})
            }
            _=>return Err("Unsupported taskbar record count".into()),
        };
        if r.position()!=r.get_ref().len() as u64||(!f.changed()&&bar.is_none()){
            return Err("Invalid or empty owned taskbar journal".into());
        }
        Ok(Self::Owned(Owned{flags:f,owner,generation,nonce,bar}))
    }
}
fn wide_eq(a:&[u16],b:&[u16])->bool{
    a==b||matches!((String::from_utf16(a),String::from_utf16(b)),(Ok(a),Ok(b)) if a.to_lowercase()==b.to_lowercase())
}

#[cfg(windows)]
mod native{
    use super::*;
    use hoek_config::TaskbarMode;
    use std::{
        env,ffi::{OsStr,OsString},fs::{self,File,OpenOptions},io::{Read,Write},
        mem::{size_of,zeroed},os::windows::{ffi::{OsStrExt,OsStringExt},fs::{MetadataExt,OpenOptionsExt},io::AsRawHandle},
        path::{Component,Path,PathBuf,Prefix},ptr::{null,null_mut},time::{Duration,SystemTime,UNIX_EPOCH},
    };
    use windows_sys::Win32::{
        Foundation::*,Graphics::Gdi::*,
        Storage::FileSystem::{GetDriveTypeW,SetFileInformationByHandle,FILE_DISPOSITION_INFO,FileDispositionInfo,MoveFileExW,MOVEFILE_WRITE_THROUGH},
        System::{SystemInformation::GetWindowsDirectoryW,Threading::{OpenProcess,GetProcessTimes,QueryFullProcessImageNameW,PROCESS_QUERY_LIMITED_INFORMATION}},
        UI::{HiDpi::GetDpiForWindow,Shell::{APPBARDATA,SHAppBarMessage,ABM_GETSTATE,ABM_SETSTATE,ABM_GETTASKBARPOS},WindowsAndMessaging::*},
    };
    const REPARSE:u32=0x400;
    const OPEN_REPARSE:u32=0x00200000; // FILE_FLAG_OPEN_REPARSE_POINT
    const MARKER_VALUE:usize=1;
    const JOURNAL_ACCESS:u32=0xc0010000; // GENERIC_READ | GENERIC_WRITE | DELETE
    fn retire(file:&File)->Result<(),String>{
        // Mark our exclusively opened, validated journal delete-on-close.
        // This avoids dropping the lock before another process can reopen a
        // completed recovery record (including sessions under the same account).
        unsafe{
            let info=FILE_DISPOSITION_INFO{DeleteFile:1};
            if SetFileInformationByHandle(file.as_raw_handle() as HANDLE,FileDispositionInfo,
                (&info as *const FILE_DISPOSITION_INFO).cast(),size_of::<FILE_DISPOSITION_INFO>() as u32)==0{
                return Err(format!("Cannot retire taskbar journal: {}",std::io::Error::last_os_error()));
            }
        }
        Ok(())
    }
    const SINGLE_MONITOR:&str="Full Hide currently requires one display, one native primary taskbar and a ready Hoek bottom panel. Choose AutoHide for other layouts.";
    fn wide(s:impl AsRef<OsStr>)->Vec<u16>{s.as_ref().encode_wide().chain(Some(0)).collect()}
    fn path_units(path:&Path)->Vec<u16>{path.as_os_str().encode_wide().collect()}
    fn canonical(path:&Path)->Result<PathBuf,String>{path.canonicalize().map_err(|e|format!("Cannot verify local path: {e}"))}
    fn owner_path()->Result<PathBuf,String>{
        let exe=env::current_exe().map_err(|e|e.to_string())?;
        canonical(exe.parent().ok_or("Hoek installation directory unavailable")?)
    }
    struct Handle(HANDLE);
    impl Drop for Handle{fn drop(&mut self){unsafe{CloseHandle(self.0);}}}
    fn process(pid:u32)->Result<(Generation,PathBuf),String>{
        unsafe{
            let h=OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION,0,pid);
            if h.is_null(){return Err("Cannot verify taskbar process identity".into());}
            let h=Handle(h);
            let mut creation:FILETIME=zeroed();let mut exit:FILETIME=zeroed();
            let mut kernel:FILETIME=zeroed();let mut user:FILETIME=zeroed();
            if GetProcessTimes(h.0,&mut creation,&mut exit,&mut kernel,&mut user)==0{return Err("Cannot verify process generation".into());}
            let created=((creation.dwHighDateTime as u64)<<32)|creation.dwLowDateTime as u64;
            let mut buf=vec![0u16;32768];let mut len=buf.len() as u32;
            if QueryFullProcessImageNameW(h.0,0,buf.as_mut_ptr(),&mut len)==0||len==0||len as usize>=buf.len(){
                return Err("Cannot verify executable identity".into());
            }
            Ok((Generation{pid,created},PathBuf::from(OsString::from_wide(&buf[..len as usize]))))
        }
    }
    fn explorer_path()->Result<PathBuf,String>{
        unsafe{
            let mut buf=[0u16;32768];let n=GetWindowsDirectoryW(buf.as_mut_ptr(),buf.len() as u32);
            if n==0||n as usize>=buf.len(){return Err("Cannot resolve Windows Explorer path".into());}
            canonical(&PathBuf::from(OsString::from_wide(&buf[..n as usize])).join("explorer.exe"))
        }
    }
    fn pid_thread(h:HWND)->(u32,u32){
        unsafe{let mut pid=0;let thread=GetWindowThreadProcessId(h,&mut pid);(pid,thread)}
    }
    struct Shell{generation:Generation,bars:Vec<Bar>}
    fn shell()->Result<Shell,String>{
        unsafe{
            let desktop=GetShellWindow();
            if desktop.is_null()||IsWindow(desktop)==0{return Err("Windows Explorer shell unavailable".into());}
            let (pid,_)=pid_thread(desktop);
            if pid==0{return Err("Windows Explorer identity unavailable".into());}
            let (generation,image)=process(pid)?;
            if !wide_eq(&path_units(&canonical(&image)?),&path_units(&explorer_path()?)){
                return Err("The active shell is not the verified Windows Explorer executable".into());
            }
            let mut bars=Vec::new();
            for (class,secondary) in [("Shell_TrayWnd",false),("Shell_SecondaryTrayWnd",true)]{
                let class=wide(class);let mut cursor=null_mut();
                for i in 0..=128{
                    let h=FindWindowExW(null_mut(),cursor,class.as_ptr(),null());
                    if h.is_null(){break;}
                    if i==128{return Err("Unexpected taskbar window count".into());}
                    cursor=h;
                    let (p,thread)=pid_thread(h);
                    if p!=pid||thread==0{continue;}
                    // FindWindowExW matches only this exact top-level window class.
                    bars.push(Bar{hwnd:h as usize as u64,thread,secondary,visible:IsWindowVisible(h)!=0});
                }
            }
            if bars.iter().filter(|b|!b.secondary).count()!=1{return Err("Cannot identify one native primary taskbar".into());}
            if pid_thread(GetShellWindow()).0!=pid||process(pid)?.0!=generation{return Err("Explorer changed while identifying taskbars".into());}
            Ok(Shell{generation,bars})
        }
    }
    fn primary(s:&Shell)->HWND{
        s.bars.iter().find(|b|!b.secondary).unwrap().hwnd as usize as HWND
    }
    fn state(s:&Shell)->Result<u32,String>{
        unsafe{
            let bar=primary(s);
            let (pid,_)=pid_thread(bar);
            if pid!=s.generation.pid||IsWindow(bar)==0{return Err("Native taskbar disappeared".into());}
            let mut data:APPBARDATA=zeroed();data.cbSize=size_of::<APPBARDATA>() as u32;data.hWnd=bar;
            if SHAppBarMessage(ABM_GETTASKBARPOS,&mut data)==0{return Err("Windows taskbar did not respond".into());}
            let flags=SHAppBarMessage(ABM_GETSTATE,&mut data);
            if flags&!(KNOWN_FLAGS as usize)!=0||pid_thread(GetShellWindow()).0!=s.generation.pid||
                process(s.generation.pid)?.0!=s.generation{return Err("Taskbar flags unavailable".into());}
            Ok(flags as u32)
        }
    }
    fn set_state(expected:u32,desired:u32,generation:Generation)->Result<(),String>{
        if expected&!KNOWN_FLAGS!=0||desired&!KNOWN_FLAGS!=0{return Err("Unsupported AppBar flags".into());}
        let s=shell()?;
        if s.generation!=generation||state(&s)?!=expected{return Err("Explorer or taskbar preferences changed; not overwritten".into());}
        if expected==desired{return Ok(());}
        unsafe{
            let mut data:APPBARDATA=zeroed();data.cbSize=size_of::<APPBARDATA>() as u32;
            data.hWnd=primary(&s);data.lParam=desired as isize;
            // Microsoft documents ABM_SETSTATE returns TRUE unconditionally.
            SHAppBarMessage(ABM_SETSTATE,&mut data);
        }
        for _ in 0..12{
            let now=shell()?;
            if now.generation!=generation{return Err("Explorer restarted during AppBar change".into());}
            if state(&now)?==desired{return Ok(());}
            std::thread::sleep(Duration::from_millis(25));
        }
        Err("Windows did not acknowledge the AppBar change".into())
    }
    fn marker(nonce:u64)->Vec<u16>{wide(format!("Hoek.SessionTaskbar.v2.{nonce:016x}"))}
    fn nonce()->Result<u64,String>{
        let n=SystemTime::now().duration_since(UNIX_EPOCH).map_err(|_|"System time unavailable")?.as_nanos() as u64;
        Ok((n^(std::process::id() as u64).rotate_left(32)).max(1))
    }
    fn matching(s:&Shell,o:&Owned,b:Bar)->Option<HWND>{
        if s.generation!=o.generation{return None;}
        s.bars.iter().find(|x|b.same_window(**x)).map(|x|x.hwnd as usize as HWND)
    }
    fn marked(h:HWND,o:&Owned)->bool{unsafe{GetPropW(h,marker(o.nonce).as_ptr()) as usize==MARKER_VALUE}}
    fn mark(o:&Owned,b:Bar)->Result<(),String>{
        let s=shell()?;let h=matching(&s,o,b).ok_or("Native taskbar identity changed")?;
        unsafe{
            if IsWindowVisible(h)!=0&&GetPropW(h,marker(o.nonce).as_ptr()).is_null()&&
                SetPropW(h,marker(o.nonce).as_ptr(),MARKER_VALUE as HANDLE)!=0&&marked(h,o){
                Ok(())
            }else{Err("Cannot own the exact taskbar window (normal Windows permissions); full Hide not safe".into())}
        }
    }
    fn ping(h:HWND)->bool{
        unsafe{
            let mut ignored=0usize;
            SendMessageTimeoutW(h,WM_NULL,0,0,SMTO_ABORTIFHUNG|SMTO_BLOCK,400,&mut ignored)!=0
        }
    }
    fn show(o:&Owned,b:Bar,visible:bool)->Result<(),String>{
        let s=shell()?;let h=matching(&s,o,b).ok_or("Taskbar identity changed")?;
        if !marked(h,o)||!ping(h){return Err("Taskbar window ownership/responsiveness unavailable".into());}
        // Ping may take up to 400 ms. Revalidate exact generation, class,
        // thread, HWND and marker immediately before the visibility request.
        if matching(&shell()?,o,b)!=Some(h)||!marked(h,o){
            return Err("Taskbar identity changed before visibility request".into());
        }
        unsafe{
            // Async avoids waiting indefinitely on Explorer's window thread.
            if ShowWindowAsync(h,if visible{SW_SHOWNA}else{SW_HIDE})==0&&(IsWindowVisible(h)!=0)!=visible{
                return Err("Windows refused taskbar visibility request".into());
            }
        }
        let mut stable=0;
        for _ in 0..20{
            std::thread::sleep(Duration::from_millis(25));
            let now=shell()?;
            if matching(&now,o,b)!=Some(h)||!marked(h,o){return Err("Taskbar was recreated during visibility request".into());}
            if (unsafe{IsWindowVisible(h)!=0})==visible{stable+=1;}else{stable=0;}
            if stable>=3&&ping(h){
                let acknowledged=shell()?;
                if matching(&acknowledged,o,b)==Some(h)&&marked(h,o)&&(unsafe{IsWindowVisible(h)!=0})==visible{
                    return Ok(());
                }
                return Err("Taskbar changed during visibility acknowledgement".into());
            }
        }
        Err("Windows did not acknowledge taskbar visibility; recovery retained".into())
    }
    fn release_visibility(o:&Owned)->Result<(),String>{
        let Some(b)=o.bar else{return Ok(())};
        let s=shell()?;
        // Never show/hide a replacement Explorer window. Window properties
        // distinguish even same-process HWND reuse: a recreated window will
        // not carry our transaction-specific marker.
        let Some(h)=matching(&s,o,b) else{return Ok(())};
        if !marked(h,o){
            if b.visible&&unsafe{IsWindowVisible(h)}==0{
                return Err("A hidden matching taskbar lost its ownership marker; restore manually rather than risk acting on a reused HWND".into());
            }
            return Ok(());
        }
        // Originally visible and still hidden (or potentially queued hide after
        // an interrupted transaction): request Show without activation. A
        // user/Explorer who already showed it is not forced hidden again.
        if b.visible{show(o,b,true)?;}
        unsafe{
            if marked(h,o)&&RemovePropW(h,marker(o.nonce).as_ptr()) as usize!=MARKER_VALUE{
                return Err("Cannot remove taskbar ownership property".into());
            }
        }
        Ok(())
    }
    fn panel_work_area()->Result<bool,String>{
        unsafe{
            if GetSystemMetrics(SM_CMONITORS)!=1{return Ok(false);}
            let h=FindWindowW(wide("HoekPanelWindow").as_ptr(),null());
            if h.is_null()||IsWindowVisible(h)==0||GetPropW(h,wide("Hoek.PanelReady").as_ptr()) as usize!=1||
                GetPropW(h,wide("Hoek.PanelBottom").as_ptr()) as usize!=1{return Ok(false);}
            let(pid,_)=pid_thread(h);let(_,image)=process(pid)?;
            let expected=owner_path()?.join("hoek-panel.exe");
            if !wide_eq(&path_units(&canonical(&image)?),&path_units(&canonical(&expected)?)){return Ok(false);}
            let mon=MonitorFromWindow(h,MONITOR_DEFAULTTONULL);
            if mon.is_null(){return Ok(false);}
            let mut info:MONITORINFO=zeroed();info.cbSize=size_of::<MONITORINFO>() as u32;
            let mut r:RECT=zeroed();
            if GetMonitorInfoW(mon,&mut info)==0||GetWindowRect(h,&mut r)==0{return Ok(false);}
            let m=info.rcMonitor;let w=info.rcWork;
            let tolerance=(GetDpiForWindow(h).max(96) as i32*4/96).max(2);
            let near=|a:i32,b:i32|(a as i64-b as i64).abs()<=tolerance as i64;
            // AppBar itself owns usable bottom work-area boundary. Refuse an
            // occupied gap left by Explorer or appbars of unknown ownership.
            Ok(r.left>=m.left&&r.right<=m.right&&r.right>r.left&&r.top>m.top&&
                r.bottom>r.top&&near(r.left,m.left)&&near(r.right,m.right)&&
                near(r.bottom,m.bottom)&&near(w.bottom,r.top)&&w.bottom>w.top&&
                pid_thread(h).0==pid)
        }
    }
    fn await_panel()->Result<(),String>{
        for _ in 0..24{
            if panel_work_area()?{return Ok(());}
            std::thread::sleep(Duration::from_millis(75));
        }
        Err("Hoek AppBar did not acquire the complete usable bottom work area. No full Hide; select AutoHide.".into())
    }
    fn recovery_path()->Result<Option<PathBuf>,String>{
        let Some(root)=env::var_os("LOCALAPPDATA").map(PathBuf::from) else{return Ok(None)};
        let Some(Component::Prefix(prefix))=root.components().next() else{return Err("LOCALAPPDATA not local".into());};
        let letter=match prefix.kind(){Prefix::Disk(c)|Prefix::VerbatimDisk(c)=>c,_=>return Err("LOCALAPPDATA not local".into())};
        if !root.is_absolute()||unsafe{GetDriveTypeW([letter as u16,58,92,0].as_ptr())}!=3{return Err("LOCALAPPDATA not on a fixed local drive".into());}
        let dir=root.join("Hoek");
        for p in dir.ancestors().filter(|p|!p.as_os_str().is_empty()){
            match fs::symlink_metadata(p){
                Ok(m) if m.is_dir()&&m.file_attributes()&REPARSE==0=>{},
                Err(e) if e.kind()==std::io::ErrorKind::NotFound=>{},
                _=>return Err("Recovery path has a nonordinary directory component".into()),
            }
        }
        // Stable filename allows explicit migration from version 1 records.
        Ok(Some(dir.join("taskbar-recovery-v1.bin")))
    }
    /// One exclusive per-user transaction lock, also covers atomic publishing
    /// of the complete recovery file. No system setting is touched before a
    /// fully synced record is installed. OS closes locks if the process dies.
    struct Lock(File);
    impl Lock{
        fn acquire(path:&Path)->Result<Self,String>{
            let path=path.with_file_name("taskbar-recovery.lock");
            let file=OpenOptions::new().read(true).write(true).create(true).share_mode(0)
                .custom_flags(OPEN_REPARSE).access_mode(JOURNAL_ACCESS)
                .open(path).map_err(|e|format!("Cannot reserve taskbar transaction lock: {e}"))?;
            ordinary_file(&file)?;
            Ok(Self(file))
        }
    }
    impl Drop for Lock{fn drop(&mut self){let _=retire(&self.0);}}
    fn ordinary_file(file:&File)->Result<(),String>{
        let metadata=file.metadata().map_err(|e|e.to_string())?;
        if metadata.is_file()&&metadata.file_attributes()&REPARSE==0{Ok(())}
        else{Err("Refusing nonordinary taskbar recovery file".into())}
    }
    fn open_record(path:&Path)->Result<Option<(File,Record)>,String>{
        let mut file=match OpenOptions::new().read(true).write(true).share_mode(0).custom_flags(OPEN_REPARSE).access_mode(JOURNAL_ACCESS).open(path){
            Ok(f)=>f,
            Err(e) if e.kind()==std::io::ErrorKind::NotFound=>return Ok(None),
            Err(e)=>return Err(format!("Cannot open pending taskbar recovery: {e}")),
        };
        ordinary_file(&file)?;
        let mut bytes=Vec::new();(&mut file).take(MAX_JOURNAL+1).read_to_end(&mut bytes).map_err(|e|e.to_string())?;
        let record=Record::decode(&bytes).map_err(|e|format!("{e}. Corrupt record retained; no taskbar change. Run explicit Recover after checking Windows taskbar settings."))?;
        Ok(Some((file,record)))
    }
    struct Journal{file:File,_lock:Lock,record:Record}
    impl Journal{
        fn create(path:PathBuf,record:Record)->Result<Self,String>{
            let bytes=record.encode()?;
            fs::create_dir_all(path.parent().ok_or("Missing recovery directory")?).map_err(|e|e.to_string())?;
            let lock=Lock::acquire(&path)?;
            let temp=path.with_file_name(format!("taskbar-recovery-{}-{:016x}.tmp",std::process::id(),nonce()?));
            let mut file=OpenOptions::new().read(true).write(true).create_new(true).share_mode(0).custom_flags(OPEN_REPARSE).access_mode(JOURNAL_ACCESS)
                .open(&temp).map_err(|e|format!("Cannot reserve taskbar journal temporary file: {e}"))?;
            if let Err(e)=file.write_all(&bytes).and_then(|()|file.sync_all()){
                let _=retire(&file);drop(file);
                return Err(format!("Cannot sync taskbar journal: {e}"));
            }
            drop(file);
            // Same-directory atomic promotion without replacement. Crashing
            // during the write leaves only an unused temp, never a partial
            // active recovery record. No other recovery may run under Lock.
            unsafe{
                if MoveFileExW(wide(&temp).as_ptr(),wide(&path).as_ptr(),MOVEFILE_WRITE_THROUGH)==0{
                    let err=std::io::Error::last_os_error();
                    return Err(format!("Cannot publish taskbar recovery (existing record not overwritten; unused temp retained): {err}"));
                }
            }
            let (file,verified)=open_record(&path)?.ok_or("Published recovery record disappeared")?;
            if verified!=record{return Err("Published taskbar recovery changed; not touched".into());}
            Ok(Self{file,_lock:lock,record})
        }
        fn load(path:PathBuf)->Result<Option<Self>,String>{
            match fs::symlink_metadata(&path){
                Err(e) if e.kind()==std::io::ErrorKind::NotFound=>return Ok(None),
                Err(e)=>return Err(e.to_string()),
                Ok(_)=>{},
            }
            let lock=Lock::acquire(&path)?;
            let Some((file,record))=open_record(&path)? else{return Ok(None)};
            Ok(Some(Self{file,_lock:lock,record}))
        }
        fn verify_owner(&self,strict:bool)->Result<(),String>{
            match &self.record{
                Record::Legacy(_) if strict=>Err("Legacy taskbar journal needs explicit Hoek Recover".into()),
                Record::Legacy(_)=>Ok(()),
                Record::Owned(o)=>{
                    if wide_eq(&o.owner,&path_units(&owner_path()?)){Ok(())}
                    else{Err("Taskbar journal belongs to another Hoek installation; leave it for that installation's Recover".into())}
                }
            }
        }
        fn finish(self)->Result<(),String>{
            retire(&self.file)?;Ok(())
        }
        fn restore(self,strict:bool)->Result<(),String>{
            self.verify_owner(strict)?;
            let mut errors=Vec::new();
            let visibility=if let Record::Owned(o)=&self.record{release_visibility(o)}else{Ok(())};
            // Restore the global preference separately, even if a former
            // Explorer window was destroyed or visibility recovery failed.
            let flags=self.record.flags();
            let result=(||->Result<(),String>{
                if !flags.changed(){return Ok(());}
                let s=shell()?;
                if flags.should_restore(state(&s)?){set_state(flags.applied,flags.original,s.generation)?;}
                Ok(())
            })();
            if let Err(e)=result{errors.push(e);}
            if visibility.is_err(){
                // Restoring native AppBar flags may itself resolve a previously
                // unavailable/hidden unowned bar; recheck once, never re-hide.
                if let Record::Owned(o)=&self.record{
                    if let Err(e)=release_visibility(o){errors.push(e);}
                }
            }
            if errors.is_empty(){self.finish()}
            else{Err(format!("Taskbar recovery incomplete: {}. Journal retained. Run Hoek Recover again; Windows taskbar settings remain accessible via Win+I.",errors.join("; ")))}
        }
    }

    pub fn has_pending()->Result<bool,String>{
        let Some(path)=recovery_path()? else{return Ok(false)};
        match fs::symlink_metadata(path){Ok(_)=>Ok(true),Err(e) if e.kind()==std::io::ErrorKind::NotFound=>Ok(false),Err(e)=>Err(e.to_string())}
    }
    pub fn has_owned_pending()->Result<bool,String>{
        let Some(path)=recovery_path()? else{return Ok(false)};
        let Some(journal)=Journal::load(path)? else{return Ok(false)};
        journal.verify_owner(true)?;
        Ok(true)
    }
    fn recover(strict:bool)->Result<(),String>{
        let Some(path)=recovery_path()? else{return Ok(())};
        let Some(journal)=Journal::load(path)? else{return Ok(())};journal.restore(strict)
    }
    pub fn recover_pending()->Result<(),String>{recover(false)}
    pub fn recover_owned_pending()->Result<(),String>{recover(true)}

    pub struct SessionTaskbar{journal:Option<Journal>,full_hidden:bool}
    impl SessionTaskbar{
        pub fn start(enabled:bool)->Result<Self,String>{Self::start_mode(enabled,TaskbarMode::AutoHide)}
        pub fn start_mode(enabled:bool,mode:TaskbarMode)->Result<Self,String>{
            recover_owned_pending()?;
            if !enabled{return Ok(Self{journal:None,full_hidden:false});}
            let s=shell()?;let f=Flags::new(state(&s)?)?;
            let bar=if mode==TaskbarMode::Hide{
                if unsafe{GetSystemMetrics(SM_CMONITORS)}!=1||s.bars.len()!=1||s.bars[0].secondary||
                    !s.bars[0].visible{return Err(SINGLE_MONITOR.into());}
                // Win native caller already verified panel process/ready before
                // calling. Work-area proof follows auto-hide, before any SW_HIDE.
                Some(s.bars[0])
            }else{None};
            if bar.is_none()&&!f.changed(){return Ok(Self{journal:None,full_hidden:false});}
            let o=Owned{flags:f,owner:path_units(&owner_path()?),generation:s.generation,nonce:nonce()?,bar};
            let path=recovery_path()?.ok_or("LOCALAPPDATA unavailable; taskbar not changed")?;
            let journal=Journal::create(path,Record::Owned(o.clone()))?;
            let mut session=Self{journal:Some(journal),full_hidden:false};
            let result=(||->Result<(),String>{
                if f.changed(){set_state(f.original,f.applied,o.generation)?;}
                if let Some(b)=bar{
                    await_panel()?;
                    mark(&o,b)?;
                    show(&o,b,false)?;
                    await_panel()?;
                    session.full_hidden=true;
                    session.validate_owned_hidden()?;
                }
                Ok(())
            })();
            if let Err(e)=result{
                let restored=session.restore();
                return match restored{
                    Ok(())=>Err(format!("Taskbar mode not activated; original state restored: {e}")),
                    Err(r)=>Err(format!("{e}. {r}")),
                }
            }
            Ok(session)
        }
        pub fn full_hidden(&self)->bool{self.full_hidden}
        pub fn validate_owned_hidden(&self)->Result<(),String>{
            if !self.full_hidden{return Ok(());}
            let Some(Journal{record:Record::Owned(o),..})=&self.journal else{return Err("Missing taskbar ownership record".into());};
            let b=o.bar.ok_or("Missing native taskbar snapshot")?;
            let s=shell()?;
            let h=matching(&s,o,b).ok_or("Windows Explorer/taskbar was recreated; no new window will be hidden")?;
            if unsafe{GetSystemMetrics(SM_CMONITORS)}!=1||s.bars.len()!=1||
                !marked(h,o)||unsafe{IsWindowVisible(h)}!=0||state(&s)?!=o.flags.applied||
                !panel_work_area()?{
                return Err("Taskbar/monitor/panel state changed; stop full Hide without re-hiding Windows".into());
            }
            Ok(())
        }
        pub fn verify_hidden(&self)->Result<(),String>{self.validate_owned_hidden()}
        pub fn restore(&mut self)->Result<(),String>{
            self.full_hidden=false;
            let Some(journal)=self.journal.take() else{return Ok(())};
            journal.restore(true)
        }
    }
    impl Drop for SessionTaskbar{fn drop(&mut self){let _=self.restore();}}
}
#[cfg(windows)]
pub use native::{has_pending,has_owned_pending,recover_pending,recover_owned_pending,SessionTaskbar};

#[cfg(test)]
mod tests{
    use super::*;
    fn owned(original:u32,bar:Option<Bar>)->Owned{
        Owned{flags:Flags::new(original).unwrap(),owner:"C:\\Users\\Me\\Hoek".encode_utf16().collect(),
            generation:Generation{pid:777,created:123456},nonce:900,bar}
    }
    fn primary()->Bar{Bar{hwnd:55,thread:12,secondary:false,visible:true}}
    #[test]fn legacy_migrates_exact_flags(){
        let r=Record::Legacy(Flags::new(ALWAYS_ON_TOP).unwrap());
        assert_eq!(Record::decode(&r.encode().unwrap()).unwrap(),r);
        assert!(Record::Legacy(Flags::new(AUTOHIDE).unwrap()).encode().is_err());
    }
    #[test]fn auto_hide_mutates_only_one_bit_and_preserves_override(){
        let f=Flags::new(ALWAYS_ON_TOP).unwrap();
        assert_eq!(f.applied,ALWAYS_ON_TOP|AUTOHIDE);
        assert!(f.should_restore(f.applied));
        assert!(!f.should_restore(f.original));
        assert!(!f.should_restore(AUTOHIDE));
        assert!(!Flags::new(AUTOHIDE).unwrap().should_restore(AUTOHIDE));
    }
    #[test]fn owned_hide_keeps_preexisting_auto_hide(){
        let r=Record::Owned(owned(AUTOHIDE,Some(primary())));
        assert_eq!(Record::decode(&r.encode().unwrap()).unwrap(),r);
        assert!(!r.flags().changed()); // only visibility will be restored
    }
    #[test]fn owned_auto_hide_and_identity_round_trip(){
        let r=Record::Owned(owned(0,None));
        assert_eq!(Record::decode(&r.encode().unwrap()).unwrap(),r);
        let b=primary();
        assert!(b.same_window(Bar{visible:false,..b}));
        assert!(!b.same_window(Bar{thread:99,..b}));
        assert!(!b.same_window(Bar{secondary:true,..b}));
    }
    #[test]fn corrupt_foreign_and_unowned_records_refused(){
        let record=Record::Owned(owned(0,Some(primary())));
        let mut data=record.encode().unwrap();data.pop();assert!(Record::decode(&data).is_err());
        assert!(Flags::new(0x10).is_err());
        assert!(Record::Owned(owned(0,Some(Bar{secondary:true,..primary()}))).encode().is_err());
        assert!(Record::Owned(owned(0,Some(Bar{visible:false,..primary()}))).encode().is_err());
        assert!(Record::Owned(owned(AUTOHIDE,None)).encode().is_err());
        assert!(wide_eq(&"C:\\Hoek".encode_utf16().collect::<Vec<_>>(),&"c:\\HOEK".encode_utf16().collect::<Vec<_>>()));
        assert!(!wide_eq(&"C:\\Hoek".encode_utf16().collect::<Vec<_>>(),&"D:\\Hoek".encode_utf16().collect::<Vec<_>>()));
    }
}
