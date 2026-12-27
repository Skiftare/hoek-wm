//! Optional wallpaper transaction. Only the documented IDesktopWallpaper interface
//! is used. No registry, Explorer restart, background observer, or SPI fallback.
//! A per-user, exclusive, synced recovery file precedes all changes.
use std::{
    env, ffi::{c_void, OsString},
    fs::{self, File, OpenOptions},
    io::{Cursor, Read, Write},
    os::windows::{ffi::{OsStrExt, OsStringExt}, fs::{MetadataExt, OpenOptionsExt}},
    path::{Component, Path, PathBuf, Prefix},
    ptr::{null, null_mut},
};
use windows_sys::{core::GUID, Win32::{Foundation::RECT, System::Com::*}};

const CLSID: GUID = GUID::from_u128(0xc2cf3110_460e_4fc1_b9d0_8a1c0c9cc4bd);
const IID: GUID = GUID::from_u128(0xb92b56a9_8b55_4e14_9a89_0199bbb6f93b);
const MAGIC: &[u8; 8] = b"HOEKWP01";
const MAX_MONITORS: u32 = 32;
const MAX_WIDE: u32 = 32768;
const MAX_RECORD: u64 = 5 * 1024 * 1024;
const REPARSE: u32 = 0x400;
const ASSETS: [&str; 3] = ["graphite.jpg", "amber.jpg", "monolith.jpg"];

// ABI from IDesktopWallpaperVtbl in shobjidl.h, checked against Windows-compatible
// SDK headers. Uncalled function slots retain their pointer-sized ABI.
#[repr(C)]
struct WallpaperObject { vtable: *const Vtable }
type This = *mut WallpaperObject;
#[repr(C)]
struct Vtable {
    query_interface: usize, add_ref: usize,
    release: unsafe extern "system" fn(This) -> u32,
    set_wallpaper: unsafe extern "system" fn(This, *const u16, *const u16) -> i32,
    get_wallpaper: unsafe extern "system" fn(This, *const u16, *mut *mut u16) -> i32,
    monitor_at: unsafe extern "system" fn(This, u32, *mut *mut u16) -> i32,
    monitor_count: unsafe extern "system" fn(This, *mut u32) -> i32,
    monitor_rect: unsafe extern "system" fn(This, *const u16, *mut RECT) -> i32,
    set_color: usize,
    get_color: unsafe extern "system" fn(This, *mut u32) -> i32,
    set_position: usize,
    get_position: unsafe extern "system" fn(This, *mut i32) -> i32,
    set_slideshow: usize, get_slideshow: usize,
    set_slideshow_options: usize, get_slideshow_options: usize, advance_slideshow: usize,
    get_status: unsafe extern "system" fn(This, *mut i32) -> i32,
    enable: usize,
}
fn ok(hr: i32, action: &str) -> Result<(), String> {
    if hr < 0 { Err(format!("{action}: HRESULT {:#010x}", hr as u32)) } else { Ok(()) }
}
fn wide(value: &[u16]) -> Vec<u16> {
    value.iter().copied().chain(Some(0)).collect()
}
fn path_wide(path: &Path) -> Vec<u16> { path.as_os_str().encode_wide().collect() }
fn path_of(value: &[u16]) -> PathBuf { PathBuf::from(OsString::from_wide(value)) }
fn path_eq(a: &[u16], b: &[u16]) -> bool {
    if a == b { true }
    else if let (Ok(a), Ok(b)) = (String::from_utf16(a), String::from_utf16(b)) {
        a.to_lowercase() == b.to_lowercase()
    } else { false }
}
unsafe fn read_com_string(hr: i32, p: *mut u16, name: &str) -> Result<Vec<u16>, String> {
    let result = if hr < 0 {
        Err(format!("{name}: HRESULT {:#010x}", hr as u32))
    } else if p.is_null() {
        Err(format!("{name}: no string"))
    } else {
        let n = (0..MAX_WIDE as usize).find(|i| *p.add(*i) == 0);
        n.map(|n| std::slice::from_raw_parts(p, n).to_vec()).ok_or_else(|| format!("{name}: string too long"))
    };
    CoTaskMemFree(p.cast());
    result
}

struct Desktop(This);
impl Desktop {
    fn open() -> Result<Self,String> {
        unsafe {
            ok(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32 | COINIT_DISABLE_OLE1DDE as u32), "Wallpaper COM apartment")?;
            let mut p: *mut c_void = null_mut();
            let hr = CoCreateInstance(&CLSID, null_mut(), CLSCTX_ALL, &IID, &mut p);
            if hr < 0 || p.is_null() {
                CoUninitialize();
                return Err(format!("IDesktopWallpaper unavailable ({:#010x})", hr as u32));
            }
            Ok(Self(p.cast()))
        }
    }
    unsafe fn v(&self) -> &Vtable { &*(*self.0).vtable }
    fn status(&self) -> Result<i32,String> {
        unsafe { let mut n = 0; ok((self.v().get_status)(self.0, &mut n),"GetStatus")?; Ok(n) }
    }
    fn appearance(&self) -> Result<(i32,u32),String> {
        unsafe {
            let mut pos = 0;
            let mut color = 0;
            ok((self.v().get_position)(self.0,&mut pos),"GetPosition")?;
            ok((self.v().get_color)(self.0,&mut color),"GetBackgroundColor")?;
            Ok((pos,color))
        }
    }
    fn wallpaper(&self,id:&[u16]) -> Result<Vec<u16>,String> {
        unsafe {
            let mut p=null_mut();
            let hr=(self.v().get_wallpaper)(self.0,wide(id).as_ptr(),&mut p);
            read_com_string(hr,p,"GetWallpaper")
        }
    }
    fn set(&self,id:&[u16],path:&[u16]) -> Result<(),String> {
        unsafe { ok((self.v().set_wallpaper)(self.0,wide(id).as_ptr(),wide(path).as_ptr()),"SetWallpaper") }
    }
    fn attached(&self) -> Result<Vec<Vec<u16>>,String> {
        unsafe {
            let mut count=0;
            ok((self.v().monitor_count)(self.0,&mut count),"GetMonitorDevicePathCount")?;
            if count == 0 || count > MAX_MONITORS { return Err("Unsupported monitor count".into()); }
            let mut ids=Vec::new();
            for index in 0..count {
                let mut p=null_mut();
                let hr=(self.v().monitor_at)(self.0,index,&mut p);
                let id=read_com_string(hr,p,"GetMonitorDevicePathAt")?;
                if id.is_empty() { return Err("Empty monitor identity".into()); }
                let mut rect:RECT=std::mem::zeroed();
                let hr=(self.v().monitor_rect)(self.0,wide(&id).as_ptr(),&mut rect);
                if hr == 0 && rect.right>rect.left && rect.bottom>rect.top { ids.push(id); }
            }
            if ids.is_empty() { return Err("No attached monitor".into()); }
            Ok(ids)
        }
    }
}
impl Drop for Desktop {
    fn drop(&mut self) { unsafe { (self.v().release)(self.0); CoUninitialize(); } }
}

#[derive(Debug,PartialEq,Eq)]
struct Monitor { id:Vec<u16>, original:Vec<u16> }
#[derive(Debug,PartialEq,Eq)]
struct Snapshot {
    applied:Vec<u16>, position:i32, color:u32, monitors:Vec<Monitor>,
}

fn append_wide(out:&mut Vec<u8>, value:&[u16]) -> Result<(),String> {
    if value.is_empty() || value.len() >= MAX_WIDE as usize || value.contains(&0) {
        return Err("Invalid recovery string".into());
    }
    out.extend_from_slice(&(value.len() as u32).to_le_bytes());
    for unit in value { out.extend_from_slice(&unit.to_le_bytes()); }
    Ok(())
}
fn number(input:&mut Cursor<&[u8]>) -> Result<u32,String> {
    let mut bytes=[0;4]; input.read_exact(&mut bytes).map_err(|e| e.to_string())?;
    Ok(u32::from_le_bytes(bytes))
}
fn next_wide(input:&mut Cursor<&[u8]>) -> Result<Vec<u16>,String> {
    let len=number(input)?;
    if len==0 || len>=MAX_WIDE { return Err("Invalid recovery string length".into()); }
    let mut bytes=vec![0;len as usize*2];
    input.read_exact(&mut bytes).map_err(|e|e.to_string())?;
    let value:Vec<u16>=bytes.chunks_exact(2).map(|p|u16::from_le_bytes([p[0],p[1]])).collect();
    if value.contains(&0) { return Err("Invalid recovery string".into()); }
    Ok(value)
}
impl Snapshot {
    fn encode(&self) -> Result<Vec<u8>,String> {
        if self.monitors.is_empty() || self.monitors.len()>MAX_MONITORS as usize {
            return Err("Invalid recovery monitor count".into());
        }
        let mut bytes=MAGIC.to_vec();
        bytes.extend_from_slice(&self.position.to_le_bytes());
        bytes.extend_from_slice(&self.color.to_le_bytes());
        append_wide(&mut bytes,&self.applied)?;
        bytes.extend_from_slice(&(self.monitors.len() as u32).to_le_bytes());
        for monitor in &self.monitors {
            append_wide(&mut bytes,&monitor.id)?;
            append_wide(&mut bytes,&monitor.original)?;
        }
        Ok(bytes)
    }
    fn decode(bytes:&[u8]) -> Result<Self,String> {
        if bytes.len() as u64>MAX_RECORD || !bytes.starts_with(MAGIC) { return Err("Invalid recovery record".into()); }
        let mut input=Cursor::new(&bytes[MAGIC.len()..]);
        let position=number(&mut input)? as i32;
        let color=number(&mut input)?;
        if !(0..=4).contains(&position) { return Err("Unsupported wallpaper position in recovery record".into()); }
        let applied=next_wide(&mut input)?;
        let n=number(&mut input)?;
        if n==0 || n>MAX_MONITORS { return Err("Invalid recovery monitor count".into()); }
        let mut monitors:Vec<Monitor>=Vec::new();
        for _ in 0..n {
            let id=next_wide(&mut input)?;
            let original=next_wide(&mut input)?;
            if monitors.iter().any(|m|path_eq(&m.id,&id)) { return Err("Duplicate recovery monitor".into()); }
            monitors.push(Monitor{id,original});
        }
        if input.position()!=input.get_ref().len() as u64 { return Err("Unexpected recovery data".into()); }
        Ok(Self{applied,position,color,monitors})
    }
}
fn recovery_path()->Option<PathBuf> {
    env::var_os("LOCALAPPDATA").map(PathBuf::from).filter(|p|p.is_absolute())
        .map(|p|p.join("Hoek").join("wallpaper-recovery-v1.bin"))
}
/// Reject device/UNC/mapped-drive paths and unknown/volatile generated wallpaper
/// cache locations, because the OS or theme could replace their contents.
fn stable_image(path:&Path)->bool {
    use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
    let Some(Component::Prefix(prefix))=path.components().next() else{return false};
    let letter=match prefix.kind(){Prefix::Disk(c)|Prefix::VerbatimDisk(c)=>c,_=>return false};
    if !path.is_absolute() || unsafe {GetDriveTypeW([letter as u16,58,92,0].as_ptr())}!=3 {return false;}
    let lower=path.to_string_lossy().to_lowercase();
    if lower.contains("\\microsoft\\windows\\themes\\") || lower.contains("\\appdata\\local\\packages\\")
        || lower.contains("\\appdata\\local\\temp\\") || lower.contains("\\spotlight\\") {
        return false;
    }
    // Ensure every path component is ordinary, without directory junctions.
    for parent in path.ancestors() {
        if parent.as_os_str().is_empty(){continue;}
        let Ok(m)=fs::symlink_metadata(parent) else{return false};
        if m.file_attributes()&REPARSE!=0{return false;}
        if parent==path && !m.is_file(){return false;}
    }
    File::open(path).is_ok()
}
fn known_asset(path:&Path)->bool {
    let Some(name)=path.file_name().and_then(|n|n.to_str()) else{return false};
    ASSETS.contains(&name) && path.parent().and_then(Path::file_name).and_then(|n| n.to_str()) == Some("wallpapers")
}
struct Journal { file:File, path:PathBuf, snapshot:Snapshot }
impl Journal {
    fn create(path:PathBuf,snapshot:Snapshot)->Result<Self,String>{
        let bytes=snapshot.encode()?;
        let parent=path.parent().ok_or("Missing recovery directory")?;
        fs::create_dir_all(parent).map_err(|e|format!("Cannot create wallpaper recovery directory: {e}"))?;
        let mut file=OpenOptions::new().read(true).write(true).create_new(true).share_mode(0)
            .open(&path).map_err(|e|format!("Cannot reserve wallpaper recovery file: {e}"))?;
        if let Err(e)=file.write_all(&bytes).and_then(|()|file.sync_all()) {
            drop(file);
            let _=fs::remove_file(&path);
            return Err(format!("Cannot save wallpaper recovery file: {e}"));
        }
        Ok(Self{file,path,snapshot})
    }
    fn load(path:PathBuf)->Result<Option<Self>,String>{
        let mut file=match OpenOptions::new().read(true).write(true).share_mode(0).open(&path) {
            Ok(f)=>f,
            Err(e) if e.kind()==std::io::ErrorKind::NotFound=>return Ok(None),
            Err(e)=>return Err(format!("Cannot open pending wallpaper recovery (another Hoek session may own it): {e}")),
        };
        let mut bytes=Vec::new();
        (&mut file).take(MAX_RECORD+1).read_to_end(&mut bytes).map_err(|e|e.to_string())?;
        let snapshot=Snapshot::decode(&bytes)?;
        if !known_asset(&path_of(&snapshot.applied)) { return Err("Unrecognized recovery wallpaper path; record preserved".into()); }
        Ok(Some(Self{file,path,snapshot}))
    }
    /// Close exclusive journal before removal. On any failure keep the original
    /// record: already-restored or user-changed monitor paths will be skipped.
    fn finish(self)->Result<(),String>{
        let Self{file,path,..}=self;
        drop(file);
        fs::remove_file(path).map_err(|e|format!("Cannot remove completed wallpaper recovery file: {e}"))
    }
}
/// Check that wallpaper is still the image set by Hoek, never override a
/// user-selected replacement. Position and color were not mutated, so no
/// write-back is needed and user edits to those settings are preserved.
fn restore_snapshot(desktop:&Desktop, snapshot:&Snapshot)->Result<(),String> {
    if desktop.status()? != 1 { return Err("Wallpaper recovery deferred: desktop is disabled, remote or slideshow configured".into()); }
    let mut failed=0usize;
    for monitor in &snapshot.monitors {
        let result=(||->Result<(),String>{
            let current=desktop.wallpaper(&monitor.id)?;
            if !path_eq(&current,&snapshot.applied){return Ok(());}
            if !stable_image(&path_of(&monitor.original)) { return Err("Original wallpaper not readable".into()); }
            desktop.set(&monitor.id,&monitor.original)?;
            if !path_eq(&desktop.wallpaper(&monitor.id)?, &monitor.original) {return Err("Restored image not verified".into());}
            Ok(())
        })();
        if result.is_err(){failed+=1;}
    }
    if failed!=0 {Err(format!("Wallpaper recovery incomplete for {failed} monitor(s); record retained. Reattach monitors or use Windows Personalization and Deactivate again."))}
    else {Ok(())}
}

pub fn recover_pending()->Result<(),String>{
    let Some(path)=recovery_path() else{return Ok(())};
    let Some(journal)=Journal::load(path)? else{return Ok(())};
    let desktop=Desktop::open()?;
    restore_snapshot(&desktop,&journal.snapshot)?;
    journal.finish()
}

pub struct SessionWallpaper {
    desktop:Option<Desktop>,
    journal:Option<Journal>,
}
impl SessionWallpaper {
    pub fn start(asset:Option<&str>)->Result<Self,String>{
        // Also resolve an old interrupted session when explicitly starting Hoek.
        recover_pending()?;
        let Some(asset)=asset else{return Ok(Self{desktop:None,journal:None})};
        if !ASSETS.contains(&asset){return Err("Unknown bundled wallpaper".into());}
        let image=env::current_exe().map_err(|e|e.to_string())?.with_file_name("wallpapers").join(asset);
        if !stable_image(&image){return Err("Bundled wallpaper missing or not a stable local file".into());}
        let desktop=Desktop::open()?;
        // Never disable slideshow, enable background, or alter a remote session.
        // SetWallpaper itself can enable disabled desktop backgrounds.
        if desktop.status()?!=1{
            return Err("Hoek did not change your wallpaper: enable a static local wallpaper first, or select Keep.".into());
        }
        let (position,color)=desktop.appearance()?;
        if !(0..=4).contains(&position){
            return Err("Hoek did not change your wallpaper: spanning/unknown position is not supported. Select Keep.".into());
        }
        let applied=path_wide(&image);
        let mut monitors=Vec::new();
        for id in desktop.attached()? {
            let original=desktop.wallpaper(&id)?;
            if !stable_image(&path_of(&original)){
                return Err("Hoek did not change your wallpaper: an original image is absent, nonlocal or volatile. Select Keep.".into());
            }
            if !path_eq(&original,&applied) {monitors.push(Monitor{id,original});}
        }
        if monitors.is_empty(){return Ok(Self{desktop:None,journal:None});}
        let snapshot=Snapshot{applied,position,color,monitors};
        let path=recovery_path().ok_or("LOCALAPPDATA unavailable; cannot safely recover wallpaper")?;
        let journal=Journal::create(path,snapshot)?;
        let mut session=Self{desktop:Some(desktop),journal:Some(journal)};
        let applied=(||->Result<(),String>{
            let desktop=session.desktop.as_ref().unwrap();
            let record=&session.journal.as_ref().unwrap().snapshot;
            for m in &record.monitors{
                if desktop.status()?!=1 || desktop.appearance()? !=(record.position,record.color)
                    || !path_eq(&desktop.wallpaper(&m.id)?, &m.original) {
                    return Err("Wallpaper changed while Hoek was starting".into());
                }
                desktop.set(&m.id,&record.applied)?;
                if !path_eq(&desktop.wallpaper(&m.id)?,&record.applied){return Err("Wallpaper change not verified".into());}
            }
            Ok(())
        })();
        if let Err(e)=applied{
            return match session.restore(){
                Ok(())=>Err(format!("Wallpaper not activated; original recovered: {e}")),
                Err(recovery)=>Err(format!("{e}. {recovery}")),
            };
        }
        Ok(session)
    }
    pub fn restore(&mut self)->Result<(),String>{
        let Some(journal)=self.journal.take() else{return Ok(())};
        let Some(desktop)=self.desktop.as_ref() else{return Err("Wallpaper recovery unavailable; record retained".into())};
        restore_snapshot(desktop,&journal.snapshot)?;
        journal.finish()
    }
}
impl Drop for SessionWallpaper {
    fn drop(&mut self){let _=self.restore();}
}

#[cfg(test)]
mod tests{
    use super::*;
    fn w(s:&str)->Vec<u16>{s.encode_utf16().collect()}
    fn record()->Snapshot{
        Snapshot{applied:w("C:\\Hoek\\wallpapers\\graphite.jpg"),position:4,color:0x123456,
            monitors:vec![Monitor{id:w("display-1"),original:w("C:\\Пользователь\\Pictures\\old.jpg")},Monitor{id:w("display-2"),original:w("C:\\Pictures\\other.jpg")}]}
    }
    #[test]fn journal_roundtrip(){
        let snap=record();
        assert_eq!(Snapshot::decode(&snap.encode().unwrap()).unwrap(),snap);
    }
    #[test]fn bad_journal_refused(){
        let mut bytes=record().encode().unwrap();
        bytes.pop();assert!(Snapshot::decode(&bytes).is_err());
        let mut snap=record();snap.monitors[1].id=snap.monitors[0].id.clone();
        assert!(Snapshot::decode(&snap.encode().unwrap()).is_err());
    }
    #[test]fn matching_only_owned_images(){
        assert!(path_eq(&w("C:\\Hoek\\wallpapers\\graphite.jpg"),&w("c:\\HOEK\\wallpapers\\graphite.jpg")));
        assert!(!path_eq(&w("C:\\Hoek\\wallpapers\\graphite.jpg"),&w("C:\\Pictures\\new.jpg")));
    }
}
