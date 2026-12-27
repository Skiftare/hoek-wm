//! Session-scoped, reversible taskbar auto-hide. Windows Explorer and its
//! shortcuts remain available; the native bar can still appear on edge hover.
//! No registry writes, process termination, forced window hiding or hooks.
//! https://learn.microsoft.com/windows/win32/shell/abm-getstate
//! https://learn.microsoft.com/windows/win32/shell/abm-setstate
const MAGIC: &[u8; 8] = b"HOEKTB01";
const AUTOHIDE: u32 = 1;
const ALWAYS_ON_TOP: u32 = 2;
const KNOWN_FLAGS: u32 = AUTOHIDE | ALWAYS_ON_TOP;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Record {
    original: u32,
    applied: u32,
}
impl Record {
    fn new(original: u32) -> Result<Option<Self>, String> {
        if original & !KNOWN_FLAGS != 0 {
            return Err("Unknown taskbar state; not touched".into());
        }
        if original & AUTOHIDE != 0 {
            // Already a user preference. Hoek must not claim ownership of it.
            return Ok(None);
        }
        Ok(Some(Self { original, applied: original | AUTOHIDE }))
    }
    fn encode(self) -> [u8; 16] {
        let mut bytes=[0u8;16];
        bytes[..8].copy_from_slice(MAGIC);
        bytes[8..12].copy_from_slice(&self.original.to_le_bytes());
        bytes[12..].copy_from_slice(&self.applied.to_le_bytes());
        bytes
    }
    fn decode(bytes: &[u8]) -> Result<Self,String> {
        if bytes.len()!=16 || !bytes.starts_with(MAGIC) {
            return Err("Invalid taskbar recovery record; no taskbar change".into());
        }
        let original=u32::from_le_bytes(bytes[8..12].try_into().unwrap());
        let applied=u32::from_le_bytes(bytes[12..].try_into().unwrap());
        match Self::new(original)? {
            Some(record) if record.applied==applied=>Ok(record),
            _=>Err("Invalid taskbar recovery flags; no taskbar change".into()),
        }
    }
    /// Exact match guards against overwriting a user's changes during a session.
    fn should_restore(self,current:u32)->bool {current==self.applied}
}

#[cfg(windows)]
mod native {
    use super::*;
    use std::{env,fs::{self,File,OpenOptions},io::{Read,Write},mem::{size_of,zeroed},
        os::windows::fs::OpenOptionsExt,path::PathBuf,ptr::null};
    use windows_sys::Win32::{Foundation::HWND,UI::{Shell::{
        APPBARDATA,SHAppBarMessage,ABM_GETSTATE,ABM_SETSTATE,ABM_GETTASKBARPOS,
    },WindowsAndMessaging::{FindWindowW,GetShellWindow,GetWindowThreadProcessId,IsWindow}}};

    /// Address only the taskbar owned by the active Windows shell, not arbitrary
    /// windows with matching title/class. If Explorer is restarting, fail closed.
    fn taskbar()->Result<HWND,String>{
        unsafe {
            let class:Vec<u16>="Shell_TrayWnd".encode_utf16().chain(Some(0)).collect();
            let bar=FindWindowW(class.as_ptr(),null());
            let shell=GetShellWindow();
            if bar.is_null() || shell.is_null() || IsWindow(bar)==0 {
                return Err("Windows taskbar unavailable; use Windows Personalization when Explorer is running".into());
            }
            let mut bar_pid=0;
            let mut shell_pid=0;
            GetWindowThreadProcessId(bar,&mut bar_pid);
            GetWindowThreadProcessId(shell,&mut shell_pid);
            if bar_pid==0 || bar_pid!=shell_pid{
                return Err("Cannot verify taskbar belongs to the Windows shell; not touched".into());
            }
            // GETSTATE may return zero for a normal visible taskbar or no shell
            // response, so additionally require a successful documented query.
            let mut data:APPBARDATA=zeroed();
            data.cbSize=size_of::<APPBARDATA>() as u32;
            data.hWnd=bar;
            if SHAppBarMessage(ABM_GETTASKBARPOS,&mut data)==0 {
                return Err("Windows taskbar did not respond; not touched".into());
            }
            Ok(bar)
        }
    }
    fn state()->Result<u32,String>{
        unsafe {
            let bar=taskbar()?;
            let mut data:APPBARDATA=zeroed();
            data.cbSize=size_of::<APPBARDATA>() as u32;
            data.hWnd=bar;
            let flags=SHAppBarMessage(ABM_GETSTATE,&mut data);
            if flags & !(KNOWN_FLAGS as usize) !=0 || IsWindow(bar)==0 || taskbar()?!=bar {
                return Err("Taskbar state unavailable or unsupported; not touched".into());
            }
            Ok(flags as u32)
        }
    }
    fn set_state(expected:u32,desired:u32)->Result<(),String>{
        if desired&!KNOWN_FLAGS!=0 || expected&!KNOWN_FLAGS!=0 {
            return Err("Refusing unknown taskbar flags".into());
        }
        if state()?!=expected {
            return Err("Taskbar setting changed meanwhile; not touched".into());
        }
        unsafe {
            let bar=taskbar()?;
            let mut data:APPBARDATA=zeroed();
            data.cbSize=size_of::<APPBARDATA>() as u32;
            data.hWnd=bar;
            data.lParam=desired as isize;
            // ABM_SETSTATE's return is always TRUE by contract, not evidence that
            // Explorer actually changed the state. Confirm read-back instead.
            SHAppBarMessage(ABM_SETSTATE,&mut data);
        }
        for _ in 0..10 {
            if state()?==desired{return Ok(());}
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        Err("Windows did not acknowledge the taskbar auto-hide setting".into())
    }

    fn path()->Option<PathBuf>{
        env::var_os("LOCALAPPDATA").map(PathBuf::from).filter(|p|p.is_absolute())
            .map(|p|p.join("Hoek").join("taskbar-recovery-v1.bin"))
    }
    struct Journal{file:File,path:PathBuf,record:Record}
    impl Journal{
        fn create(path:PathBuf,record:Record)->Result<Self,String>{
            let parent=path.parent().ok_or("Missing taskbar recovery directory")?;
            fs::create_dir_all(parent).map_err(|e|format!("Cannot create taskbar recovery directory: {e}"))?;
            // Atomically reserve ownership and deny sharing for the full session.
            let mut file=OpenOptions::new().read(true).write(true).create_new(true).share_mode(0)
                .open(&path).map_err(|e|format!("Cannot reserve taskbar recovery file: {e}"))?;
            if let Err(e)=file.write_all(&record.encode()).and_then(|()|file.sync_all()) {
                drop(file); let _=fs::remove_file(&path);
                return Err(format!("Cannot save taskbar recovery file: {e}"));
            }
            Ok(Self{file,path,record})
        }
        fn load(path:PathBuf)->Result<Option<Self>,String>{
            let mut file=match OpenOptions::new().read(true).write(true).share_mode(0).open(&path){
                Ok(f)=>f,
                Err(e) if e.kind()==std::io::ErrorKind::NotFound=>return Ok(None),
                Err(e)=>return Err(format!("Cannot open taskbar recovery (another Hoek desktop may own it): {e}")),
            };
            let mut bytes=Vec::new();
            (&mut file).take(17).read_to_end(&mut bytes).map_err(|e|e.to_string())?;
            let record=Record::decode(&bytes)?;
            Ok(Some(Self{file,path,record}))
        }
        fn finish(self)->Result<(),String>{
            let Self{file,path,..}=self;
            drop(file);
            fs::remove_file(path).map_err(|e|format!("Cannot remove completed taskbar recovery file: {e}"))
        }
        fn restore(self)->Result<(),String>{
            let current=state()?;
            if self.record.should_restore(current) {
                set_state(self.record.applied,self.record.original).map_err(|e|format!(
                    "{e}; recovery record retained. Run Hoek Deactivate again or toggle Automatically hide the taskbar in Windows Settings."))?;
            }
            // Any other known state is either our original or a user override,
            // so leave it intact and retire the completed transaction.
            self.finish()
        }
    }

    /// Safe crash recovery. Called by Deactivate or the supervisor after the
    /// active session exits. The exclusively held journal prevents another
    /// process from recovering a session that is still active.
    /// Read-only presence check; recovery itself validates the record and lock.
    pub fn has_pending()->Result<bool,String>{
        let Some(path)=path() else{return Ok(false)};
        match fs::symlink_metadata(path){
            Ok(_)=>Ok(true),
            Err(e) if e.kind()==std::io::ErrorKind::NotFound=>Ok(false),
            Err(e)=>Err(format!("Cannot inspect taskbar recovery: {e}")),
        }
    }
    pub fn recover_pending()->Result<(),String>{
        let Some(path)=path() else{return Ok(())};
        let Some(journal)=Journal::load(path)? else{return Ok(())};
        journal.restore()
    }

    pub struct SessionTaskbar{journal:Option<Journal>}
    impl SessionTaskbar{
        pub fn start(enabled:bool)->Result<Self,String>{
            recover_pending()?;
            if !enabled{return Ok(Self{journal:None});}
            let Some(record)=Record::new(state()?)? else{return Ok(Self{journal:None})};
            let path=path().ok_or("LOCALAPPDATA unavailable; taskbar not changed")?;
            // Never mutate if the durable original-state checkpoint failed.
            let journal=Journal::create(path,record)?;
            let mut session=Self{journal:Some(journal)};
            if let Err(e)=set_state(record.original,record.applied) {
                return match session.restore() {
                    Ok(())=>Err(format!("Taskbar auto-hide not activated: {e}")),
                    Err(recovery)=>Err(format!("{e}. {recovery}")),
                };
            }
            Ok(session)
        }
        pub fn restore(&mut self)->Result<(),String>{
            let Some(journal)=self.journal.take() else{return Ok(())};
            journal.restore()
        }
    }
    impl Drop for SessionTaskbar{
        fn drop(&mut self){let _=self.restore();}
    }
}

#[cfg(windows)]
pub use native::{has_pending,recover_pending,SessionTaskbar};

#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn already_hidden_is_not_owned(){
        assert_eq!(Record::new(AUTOHIDE).unwrap(),None);
        assert_eq!(Record::new(AUTOHIDE|ALWAYS_ON_TOP).unwrap(),None);
    }
    #[test]fn only_auto_hide_bit_changes(){
        for before in [0,ALWAYS_ON_TOP]{
            let record=Record::new(before).unwrap().unwrap();
            assert_eq!(record.original,before);
            assert_eq!(record.applied,before|AUTOHIDE);
            assert_eq!(Record::decode(&record.encode()).unwrap(),record);
        }
    }
    #[test]fn user_override_is_never_written_back(){
        let record=Record::new(ALWAYS_ON_TOP).unwrap().unwrap();
        assert!(record.should_restore(AUTOHIDE|ALWAYS_ON_TOP));
        assert!(!record.should_restore(0));
        assert!(!record.should_restore(AUTOHIDE));
        assert!(!record.should_restore(ALWAYS_ON_TOP));
    }
    #[test]fn corrupt_unknown_state_is_refused(){
        assert!(Record::new(0x10).is_err());
        let record=Record::new(0).unwrap().unwrap();
        let mut bytes=record.encode();
        bytes[12]=0xff;
        assert!(Record::decode(&bytes).is_err());
        assert!(Record::decode(&bytes[..15]).is_err());
        assert!(Record::decode(&[0;16]).is_err());
    }
}
