//! Hoek Control Hub. A normal, user-facing native window; no global hooks,
//! elevation, resident update process, or network activity until a user clicks.
#[path = "settings_ui.rs"]
mod settings_ui;
#[path = "hotkeys_ui.rs"]
mod hotkeys_ui;
#[path = "overview_entry.rs"]
mod overview_entry;
#[path = "layout_width_ui.rs"]
mod layout_width_ui;
#[path = "panel_widget_ui.rs"]
mod panel_widget_ui;
use std::{
    env, ffi::{OsStr, OsString},
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    os::windows::{ffi::{OsStrExt, OsStringExt}, process::CommandExt},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    ptr::{null, null_mut},
    sync::mpsc,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::*, Graphics::{Dwm::DwmSetWindowAttribute, Gdi::*},
    System::{LibraryLoader::GetModuleHandleW, SystemInformation::GetSystemDirectoryW,
        Threading::{CreateMutexW, GetProcessTimes, OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION}},
    UI::{HiDpi::*, Input::KeyboardAndMouse::*, Shell::ShellExecuteW, WindowsAndMessaging::*},
};
const CLASS:&str="HoekControlHubWindow";
const INSTANCE:&str="Local\\Hoek.ControlHub.v1";
const ACTION:u32=WM_APP+61;
const ID_STATUS:i32=201;
const ID_ACTIVATE:i32=202;
const ID_DEACTIVATE:i32=203;
const ID_RECOVER:i32=204;
const ID_CONFIG:i32=205;
const ID_DOCS:i32=206;
const ID_REFRESH:i32=207;
const ID_UPDATE_STATUS:i32=208;
const ID_CHECK:i32=209;
const ID_INSTALL:i32=210;
const ID_GUIDE:i32=211;
const ID_HINT:i32=212;
const ID_SETTINGS:i32=213;
const ID_HOTKEYS:i32=214;
const ID_OVERVIEW:i32=215;
const ID_WIDTHS:i32=216;
const ID_WIDGETS:i32=217;
const NO_CONSOLE:u32=0x08000000; // CREATE_NO_WINDOW

fn wide(s:impl AsRef<OsStr>)->Vec<u16>{
    s.as_ref().encode_wide().chain(Some(0)).collect()
}
fn color(v:hoek_config::Rgb)->u32{v.r as u32|(v.g as u32)<<8|(v.b as u32)<<16}
fn dip(n:i32,dpi:u32)->i32{((n as i64*dpi as i64+48)/96) as i32}
unsafe fn set_text(h:HWND,id:i32,text:&str){
    let ctrl=GetDlgItem(h,id);
    let next=wide(text);
    let mut before=vec![0u16; GetWindowTextLengthW(ctrl).max(0) as usize+1];
    let len=GetWindowTextW(ctrl,before.as_mut_ptr(),before.len() as i32);
    if before[..len.max(0) as usize]!=next[..next.len()-1]{
        SetWindowTextW(ctrl,next.as_ptr());
    }
}
unsafe fn enable(h:HWND,id:i32,yes:bool){EnableWindow(GetDlgItem(h,id),yes as i32);}
struct Handle(HANDLE);
impl Drop for Handle{fn drop(&mut self){unsafe{CloseHandle(self.0);}}}
struct Window(HWND);
impl Drop for Window{fn drop(&mut self){unsafe{if IsWindow(self.0)!=0{DestroyWindow(self.0);}}}}
struct Theme{bg:u32,fg:u32,accent:u32,muted:u32,brush:HBRUSH}
impl Drop for Theme{fn drop(&mut self){unsafe{if !self.brush.is_null(){DeleteObject(self.brush);}}}}
struct Font(HFONT);
impl Drop for Font{fn drop(&mut self){unsafe{if !self.0.is_null(){DeleteObject(self.0);}}}}
#[repr(C)]
struct HighContrast{size:u32,flags:u32,scheme:*mut u16}
unsafe fn high_contrast()->bool{
    let mut hc=HighContrast{size:std::mem::size_of::<HighContrast>() as u32,flags:0,scheme:null_mut()};
    SystemParametersInfoW(0x0042,hc.size,(&mut hc as *mut HighContrast).cast(),0)!=0 && hc.flags&1!=0
}

#[derive(Clone,Copy,Debug,Eq,PartialEq)]
enum Status{Inactive,Starting,Active{
    workspace:usize,desktop_count:usize,desktop_backend:usize,
    managed:Option<usize>,fallback:u32,unavailable:u32,taskbar:usize,
    keyboard_requested:usize,keyboard_effective:usize,logical_hook:usize
},Other}
fn same_file(a:&Path,b:&Path)->bool{
    let (Ok(a),Ok(b))=(fs::canonicalize(a),fs::canonicalize(b)) else{return false};
    match (a.to_str(),b.to_str()){
        (Some(a),Some(b))=>a.to_lowercase()==b.to_lowercase(),
        _=>a==b,
    }
}
/// Verified HWND identity for the same installation. Creation time comes
/// from the already-open limited query handle; no process enumeration or
/// new background monitor. It distinguishes a restarted controller even
/// when a timer never observes the inactive interval.
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
struct WindowIdentity{hwnd:HWND,pid:u32,creation:u64}

unsafe fn same_window_class(h:HWND,pid:u32,class:&[u16])->bool{
    if h.is_null() || IsWindow(h)==0{return false;}
    let mut current=0u32;
    GetWindowThreadProcessId(h,&mut current);
    if current!=pid{return false;}
    let mut name=[0u16;128];
    let len=GetClassNameW(h,name.as_mut_ptr(),name.len() as i32);
    len>0 && class.last()==Some(&0) && name[..len as usize]==class[..class.len()-1]
}

fn verify_class_window(class:&[u16],expected:impl FnOnce(&Path)->bool)->Result<Option<WindowIdentity>,()>{
    unsafe{
        let h=FindWindowW(class.as_ptr(),null());
        if h.is_null(){return Ok(None);}
        let mut pid=0u32;
        GetWindowThreadProcessId(h,&mut pid);
        if pid==0{return Err(());}
        let proc=OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION,0,pid);
        if proc.is_null(){return Err(());}
        let proc=Handle(proc);
        let mut buf=vec![0u16;32768];
        let mut len=buf.len() as u32;
        if QueryFullProcessImageNameW(proc.0,0,buf.as_mut_ptr(),&mut len)==0
            || len==0 || len as usize>buf.len(){return Err(());}
        let path=PathBuf::from(OsString::from_wide(&buf[..len as usize]));
        if !expected(&path){return Err(());}
        let mut created:FILETIME=std::mem::zeroed();
        let mut exited:FILETIME=std::mem::zeroed();
        let mut kernel:FILETIME=std::mem::zeroed();
        let mut user:FILETIME=std::mem::zeroed();
        if GetProcessTimes(proc.0,&mut created,&mut exited,&mut kernel,&mut user)==0
            || !same_window_class(h,pid,class){return Err(());}
        let creation=((created.dwHighDateTime as u64)<<32)|created.dwLowDateTime as u64;
        Ok(Some(WindowIdentity{hwnd:h,pid,creation}))
    }
}

fn verified_controller_identity(exe:&Path)->Result<Option<WindowIdentity>,()>{
    verify_class_window(&wide("HoekControllerWindow"),|path|{
        ["hoek-wm.exe","hoek-session.exe"].iter().any(|name|same_file(path,&exe.with_file_name(name)))
    })
}
fn verified_controller(exe:&Path)->Result<Option<HWND>,()>{
    verified_controller_identity(exe).map(|id|id.map(|id|id.hwnd))
}

/// Focus only the matching launcher/hub executable of this installation.
/// A named mutex or a window class alone is not proof of ownership.
pub(crate) fn verified_instance(exe:&Path,class:&[u16])->Result<Option<HWND>,()>{
    verify_class_window(class,|path|same_file(path,exe)).map(|id|id.map(|id|id.hwnd))
}

fn session_snapshot(exe:&Path)->(Status,Option<WindowIdentity>){
    let identity=match verified_controller_identity(exe){
        Ok(None)=>return (Status::Inactive,None),
        Ok(Some(id))=>id,
        Err(())=>return (Status::Other,None),
    };
    unsafe{
        let h=identity.hwnd;
        let property=|key:&str|GetPropW(h,wide(key).as_ptr()) as usize;
        let ws=property("Hoek.ActiveWorkspace");
        let desktop_count=property("Hoek.WorkspaceCount");
        let desktop_backend=property("Hoek.DesktopBackend");
        let taskbar=property("Hoek.TaskbarMode");
        let status=if ws==0 && desktop_backend==0 && taskbar==0{Status::Starting}else{
            let windows=property("Hoek.ManagedCount");
            let fallback=diagnostic_count(property("Hoek.HotkeyFallbackTotal"),property("Hoek.HotkeyFallbackMask"));
            let unavailable=diagnostic_count(property("Hoek.HotkeyUnavailableTotal"),property("Hoek.HotkeyUnavailableMask"));
            Status::Active{workspace:ws,desktop_count,desktop_backend,
                managed:windows.checked_sub(1),fallback,unavailable,taskbar,
                keyboard_requested:property("Hoek.KeyboardProfileRequested"),
                keyboard_effective:property("Hoek.KeyboardProfileEffective"),
                logical_hook:property("Hoek.LogicalHookStatus")}
        };
        if !same_window_class(h,identity.pid,&wide("HoekControllerWindow")){return (Status::Other,None);}
        (status,Some(identity))
    }
}
fn session_status(exe:&Path)->Status{session_snapshot(exe).0}
fn diagnostic_count(encoded:usize,mask:usize)->u32 {
    encoded.checked_sub(1).and_then(|n|u32::try_from(n).ok())
        .unwrap_or_else(||(mask&0x7fff).count_ones())
}
fn desktop_label(backend:usize,active:usize,count:usize)->String {
    match backend {
        2 if (1..=256).contains(&count) && (1..=count).contains(&active) =>
            format!("Native desktop {active}/{count}"),
        2=>"Native desktop status pending".into(),
        3=>"Native desktops unavailable".into(),
        _=>"Desktop backend not reported".into(),
    }
}
fn profile_label(profile:usize)->&'static str {
    match profile {
        1=>"Stock",
        2=>"Hoek Mod (LWin)",
        3=>"F24 Mod",
        _=>"not reported",
    }
}
fn keyboard_label(requested:usize,effective:usize,hook:usize)->String {
    let mut text=format!("Keyboard: {}",profile_label(effective));
    if matches!(requested,1..=3) && requested!=effective {
        text.push_str(&format!("; requested {}",profile_label(requested)));
    }
    match hook {
        2=>text.push_str(" · hook installed"),
        3=>text.push_str(" · hook failed"),
        _=>{}
    }
    text
}
/// The controller publishes this only after session startup. A mode report
/// does not observe live Explorer visibility or a later Settings change.
fn taskbar_label(mode:usize)->&'static str {
    match mode {
        1=>"Native taskbar left unchanged at activation",
        2=>"Native auto-hide at activation (hover can reveal)",
        3=>"Native taskbar verified hidden at activation (not live)",
        _=>"Native taskbar state not reported",
    }
}
fn reported_hotkey_bit(action:&str)->Option<usize>{
    Some(match action{
        "terminal"=>0,"focus-left"=>1,"focus-right"=>2,"focus-up"=>3,"focus-down"=>4,"launcher"=>14,
        _=>{
            let n=action.strip_prefix("workspace-")?.parse::<usize>().ok()?;
            if !(1..=9).contains(&n){return None;}
            4+n
        }
    })
}

fn shortcut(mods:u32,key:u32)->String{
    let mut parts=Vec::<String>::new();
    for (flag,name) in [(16,"Hoek"),(8,"Win"),(2,"Ctrl"),(1,"Alt"),(4,"Shift")]{
        if mods&flag!=0{parts.push(name.to_owned());}
    }
    let key=match key{
        0x30..=0x39|0x41..=0x5a=>(key as u8 as char).to_string(),
        0x70..=0x87=>format!("F{}",key-0x70+1),
        0x25=>"Left".into(),0x26=>"Up".into(),0x27=>"Right".into(),0x28=>"Down".into(),
        0x0d=>"Enter".into(),0x20=>"Space".into(),9=>"Tab".into(),0x1b=>"Esc".into(),
        0x24=>"Home".into(),0x23=>"End".into(),0x21=>"Page Up".into(),0x22=>"Page Down".into(),
        0xbc=>",".into(),0xbe=>".".into(),0xbd=>"-".into(),0xbb=>"=".into(),
        _=>format!("VK {key:#x}"),
    };
    parts.push(key);parts.join("+")
}
fn unpack_reported_chord(packed:usize)->Option<String>{
    if packed==0{return None;}
    let modifiers=packed>>16;
    let key=packed&0xffff;
    if modifiers&!31!=0 || key==0 || key>0xff{return None;}
    Some(shortcut(modifiers as u32,key as u32))
}

fn controller_chord(requested:usize,accepted:usize,unavailable:bool)->String{
    let request=unpack_reported_chord(requested);
    let actual=unpack_reported_chord(accepted);
    match (request,actual){
        (Some(_),Some(a)) if requested==accepted=>format!("accepted {a}"),
        (Some(r),Some(a))=>format!("accepted {a} (fallback from {r})"),
        (Some(r),None) if accepted==0=>format!("requested {r}; unavailable"),
        (Some(r),None)=>format!("requested {r}; accepted status invalid"),
        (None,Some(a)) if requested==0=>format!("accepted {a}; request not reported"),
        (None,Some(a))=>format!("accepted {a}; request status invalid"),
        (None,None) if requested!=0 || accepted!=0=>"invalid controller status".into(),
        (None,None) if unavailable=>"unavailable; request not reported".into(),
        (None,None)=>"not reported (or disabled)".into(),
    }
}

fn guide(config:&hoek_config::Config,exe:&Path)->Result<String,String>{
    let bindings=config.bindings().map_err(|e|e.to_string())?;
    let controller=verified_controller_identity(exe).ok().flatten();
    let next_taskbar = if !config.desktop.replace_taskbar {"keep native taskbar"} else {
        match config.desktop.taskbar_mode {
            hoek_config::TaskbarMode::AutoHide => "auto-hide native taskbar",
            hoek_config::TaskbarMode::Hide => "hide native taskbar while Hoek runs",
        }
    };
    let next_keyboard=match config.hotkeys.profile {
        hoek_config::KeyboardProfile::Stock=>profile_label(1),
        hoek_config::KeyboardProfile::HoekMod=>profile_label(2),
        hoek_config::KeyboardProfile::F24Mod=>profile_label(3),
    };
    let mut text=format!("NEXT ACTIVATION\r\nConfigured taskbar: {next_taskbar}.\r\nConfigured keyboard: {next_keyboard}.\r\nWorkspaces: native Windows desktops only (supported OS required).\r\nHoek Mod uses left Win; right Win stays native. F24 requires external mapping.\r\nThe active status above is independent of these preferences.\r\n\r\nSHORTCUTS\r\nNext = saved config. Controller = separately reported requested/accepted chord. Acceptance does not prove interactive delivery.\r\n\r\n");
    // Include actions formerly enabled by the actual session even if
    // disabled in the just-edited next config. Never substitute next config
    // for missing requested/effective controller properties.
    let mut actions=std::collections::BTreeMap::new();
    if controller.is_some(){
        for b in hoek_config::Config::default().bindings().map_err(|e|e.to_string())?{
            actions.insert(b.action,None);
        }
    }
    for b in bindings{
        actions.insert(b.action,Some(shortcut(b.modifiers,b.vk)));
    }
    let mut reports=std::collections::BTreeMap::new();
    let mut desktop_backend=0usize;
    if let Some(identity)=controller{
        let h=identity.hwnd;
        let unavailable=unsafe{GetPropW(h,wide("Hoek.HotkeyUnavailableMask").as_ptr()) as usize};
        desktop_backend=unsafe{GetPropW(h,wide("Hoek.DesktopBackend").as_ptr()) as usize};
        for action in actions.keys(){
            let requested=unsafe{GetPropW(h,wide(format!("Hoek.HotkeyRequested.{action}")).as_ptr()) as usize};
            let accepted=unsafe{GetPropW(h,wide(format!("Hoek.Hotkey.{action}")).as_ptr()) as usize};
            let unavailable=reported_hotkey_bit(action).is_some_and(|bit|unavailable&(1usize<<bit)!=0);
            reports.insert(action.clone(),controller_chord(requested,accepted,unavailable));
        }
    }
    // A guide refresh is explicitly bounded. Verify the exact same process
    // creation identity after reading its properties; discard mixed reports.
    let stable=controller.is_some()&&verified_controller_identity(exe).ok().flatten()==controller;
    if controller.is_some()&&!stable{
        text.push_str("Controller changed during this read. Showing next activation values only; Refresh for current status.\r\n\r\n");
    }
    for (action,configured) in actions{
        let next=configured.as_deref().unwrap_or("disabled");
        text.push_str(&format!("{}  —  Next: {next}",action.replace('-'," ")));
        if stable{
            let report=reports.get(&action).map(String::as_str).unwrap_or("not reported");
            text.push_str(&format!("  |  Controller: {report}"));
            if desktop_backend!=2&&action.contains("workspace"){
                text.push_str(" (native desktop status unavailable)");
            }
        }
        text.push_str("\r\n");
    }
    text.push_str("\r\nEmergency: use the active quit chord if available, or run hoek-session.exe --deactivate. For interrupted sessions, use Recover while inactive.\r\n");
    Ok(text)
}

fn config_arg()->Result<Option<PathBuf>,String>{
    let mut args=env::args_os().skip(1);
    if args.next().as_deref()!=Some(OsStr::new("--hub")){return Err("Expected --hub".into());}
    match args.next(){
        None=>Ok(None),
        Some(arg) if arg=="--config"=>{
            let p=args.next().ok_or("--config requires a path")?;
            if args.next().is_some(){Err("Unexpected hub arguments".into())}else{Ok(Some(PathBuf::from(p)))}
        }
        _=>Err("Usage: hoek-launcher.exe --hub [--config FILE]".into()),
    }
}
fn local_config(explicit:Option<&Path>)->Result<PathBuf,String>{
    explicit.map(Path::to_owned).or_else(hoek_config::default_path).ok_or("LOCALAPPDATA is unavailable".into())
}
fn make_config(exe:&Path,explicit:Option<&Path>)->Result<PathBuf,String>{
    let path=local_config(explicit)?;
    if path.is_file(){return Ok(path);}
    let sample=File::open(exe.with_file_name("hoek.example.toml"))
        .or_else(|_|File::open(exe.with_file_name("config.example.toml")));
    let bytes=if let Ok(f)=sample{
        let mut bytes=Vec::new();
        f.take(65537).read_to_end(&mut bytes).map_err(|e|e.to_string())?;
        if bytes.len()>65536{return Err("Bundled config sample is too large".into());}
        bytes
    }else{
        b"# Hoek preferences. Empty configuration uses the built-in defaults.\n".to_vec()
    };
    if let Some(parent)=path.parent().filter(|p|!p.as_os_str().is_empty()){
        fs::create_dir_all(parent).map_err(|e|e.to_string())?;
    }
    match OpenOptions::new().write(true).create_new(true).open(&path){
        Ok(mut f)=>f.write_all(&bytes).map_err(|e|e.to_string())?,
        Err(e) if e.kind()==std::io::ErrorKind::AlreadyExists && path.is_file()=>{},
        Err(e)=>return Err(e.to_string()),
    }
    Ok(path)
}
fn local_open(parent:HWND,path:&Path)->Result<(),String>{
    let path=path.canonicalize().map_err(|e|e.to_string())?;
    // ShellExecute accepts ordinary absolute file names. If a custom
    // association is missing, use the actual Windows notepad path, not PATH.
    unsafe{
        let target=wide(&path);
        let rc=ShellExecuteW(parent,wide("open").as_ptr(),target.as_ptr(),null(),null(),SW_SHOWNORMAL) as isize;
        if rc>32{return Ok(());}
        let mut buf=[0u16;32768];
        let len=GetSystemDirectoryW(buf.as_mut_ptr(),buf.len() as u32);
        if len==0 || len as usize>=buf.len(){return Err("Cannot locate Windows Notepad".into());}
        let notepad=PathBuf::from(OsString::from_wide(&buf[..len as usize])).join("notepad.exe");
        Command::new(notepad).arg(&path).spawn().map(|_|()).map_err(|e|format!("Cannot open the local file: {e}"))
    }
}
fn launch(exe:&Path,explicit:Option<&Path>,action:SessionAction)->Result<Child,String>{
    let mut cmd=Command::new(exe.with_file_name("hoek-session.exe"));
    match action{
        SessionAction::Activate=>if let Some(path)=explicit{cmd.arg("--config").arg(path);},
        SessionAction::Deactivate=>{cmd.arg("--deactivate");},
        SessionAction::Recover=>{cmd.arg("--recover");},
    }
    cmd.spawn().map_err(|e|format!("Cannot start Hoek command: {e}"))
}
#[derive(Clone,Copy,PartialEq,Eq)]
enum SessionAction{Activate,Deactivate,Recover}
struct Pending{action:SessionAction,child:Child,since:Instant}

/// Read-only updater checks are not a session reservation. Deactivate may
/// explicitly supersede a still-starting Activate once its controller has
/// been verified; never send a second activation or concurrent recovery.
fn session_action_allowed(action:SessionAction,status:Status,pending:Option<SessionAction>,valid:bool)->bool{
    match action{
        SessionAction::Activate=>pending.is_none()&&valid&&status==Status::Inactive,
        SessionAction::Deactivate=>matches!(status,Status::Active{..}|Status::Starting)
            && matches!(pending,None|Some(SessionAction::Activate)),
        SessionAction::Recover=>pending.is_none()&&status==Status::Inactive,
    }
}
fn command_finished(action:SessionAction,success:bool,status:Status)->&'static str{
    if !success{return match action{
        SessionAction::Activate=>"Activation failed; read the error dialog and current verified status.",
        SessionAction::Deactivate=>"Deactivation failed; recovery is not confirmed. Read the error dialog.",
        SessionAction::Recover=>"Recovery failed; unresolved records may remain. Read the error dialog.",
    };}
    match (action,status){
        (SessionAction::Activate,Status::Active{..})=>"Hoek is active (verified controller).",
        (SessionAction::Activate,_)=>"Activation command exited, but no verified active controller was observed. Activation not confirmed.",
        (SessionAction::Deactivate,Status::Inactive)=>"Deactivation command reported success; no active controller observed.",
        (SessionAction::Deactivate,_)=>"Deactivation command exited, but a controller is still present or unverified. Deactivation not confirmed.",
        (SessionAction::Recover,Status::Inactive)=>"Recovery command reported success; no active controller observed.",
        (SessionAction::Recover,_)=>"Recovery command exited, but a controller is present or unverified. Recovery not confirmed.",
    }
}
fn still_waiting(action:SessionAction)->&'static str{
    match action{
        SessionAction::Activate=>"Activation is still pending. A second activation was not sent. Deactivate is available once the controller is verified.",
        SessionAction::Deactivate=>"Deactivation is still pending; no forced stop. Recovery is not yet confirmed.",
        SessionAction::Recover=>"Recovery is still pending; no second recovery was sent.",
    }
}

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
enum UpdateAction{Trust,Check}
struct UpdateResult{action:UpdateAction,success:bool,code:Option<i32>,text:String}
struct UpdateState{
    trusted:bool,busy:bool,description:String,
    sender:mpsc::Sender<UpdateResult>,receiver:mpsc::Receiver<UpdateResult>,
}
impl UpdateState{
    fn new()->Self{
        let(sender,receiver)=mpsc::channel();
        Self{trusted:false,busy:false,description:"Updates: no trusted release configuration; checks disabled. Installation unavailable.".into(),sender,receiver}
    }
    fn start(&mut self,exe:&Path,action:UpdateAction){
        if self.busy{return;}
        if action==UpdateAction::Trust{
            self.trusted=false;
            // The updater owns the fixed-local path guard and exact parser.
            // Do not separately probe a redirected LOCALAPPDATA path here.
        } else if !self.trusted{return;}
        self.busy=true;
        self.description=match action{
            UpdateAction::Trust=>"Validating local update trust (offline)…",
            UpdateAction::Check=>"Checking signed releases… Installation unavailable.",
        }.into();
        let updater=exe.with_file_name("hoek-update.exe");
        let sender=self.sender.clone();
        let task=std::thread::Builder::new().name("hoek-hub-update".into()).spawn(move||{
            let mut command=Command::new(updater);
            command.args(match action{
                UpdateAction::Trust=>vec!["trust-status"],
                UpdateAction::Check=>vec!["check"],
            });
            command.creation_flags(NO_CONSOLE).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
            let (success,code,text)=match command.output(){
                Ok(out)=>{
                    let bytes=if out.status.success(){out.stdout}else{out.stderr};
                    (out.status.success(),out.status.code(),String::from_utf8_lossy(&bytes).trim().chars().take(400).collect::<String>())
                }
                Err(_)=>(false,None,"Updater executable unavailable".into()),
            };
            let _=sender.send(UpdateResult{action,success,code,text});
        });
        if task.is_err(){self.busy=false;self.description="Cannot start updater check".into();}
    }
    fn refresh(&mut self){
        if let Ok(result)=self.receiver.try_recv(){
            self.busy=false;
            match result.action{
                // Exact offline parser lives in updater. Require its explicit
                // success marker; older updater builds fail closed.
                UpdateAction::Trust=>{
                    self.trusted=result.success && result.code==Some(0) && result.text=="configured";
                    self.description=if self.trusted{"Updates: trusted configuration present; check manually. Installation unavailable.".into()}
                        else { match result.code {
                            Some(2)=>"Updates: no trusted release configuration; checks disabled. Installation unavailable.".into(),
                            Some(3)=>"Updates: invalid or unreadable trusted configuration; checks disabled. Installation unavailable.".into(),
                            _=>"Updates: trust status unavailable; checks disabled. Installation unavailable.".into(),
                        }};
                }
                UpdateAction::Check=>{
                    // Check is read-only. Availability/signature status never
                    // enables installation in this maintenance-gated build.
                    self.description=if result.text.is_empty(){
                        "No update status returned. Installation unavailable.".into()
                    }else{format!("{}\r\nInstallation unavailable in this build.",result.text)};
                }
            }
        }
    }
}

unsafe fn control(h:HWND,id:i32,cls:&str,title:&str,style:u32)->Result<HWND,String>{
    let child=CreateWindowExW(0,wide(cls).as_ptr(),wide(title).as_ptr(),WS_CHILD|WS_VISIBLE|style,
        0,0,1,1,h,id as usize as HMENU,GetModuleHandleW(null()),null());
    if child.is_null(){Err(format!("Cannot create hub control {id}"))}else{Ok(child)}
}
unsafe fn layout(h:HWND){
    let dpi=GetDpiForWindow(h).max(96);
    let mut r:RECT=std::mem::zeroed();GetClientRect(h,&mut r);
    let gap=dip(14,dpi);let width=(r.right-gap*2).max(1);
    let mut y=gap;let button=dip(34,dpi);
    let move_row=|ids:&[i32],y:i32,height:i32|{
        let item=((width-gap*(ids.len() as i32-1))/ids.len() as i32).max(1);
        for(i,id)in ids.iter().enumerate(){
            let ch=GetDlgItem(h,*id);if !ch.is_null(){MoveWindow(ch,gap+(item+gap)*i as i32,y,item,height.max(1),1);}
        }
    };
    move_row(&[ID_STATUS],y,dip(80,dpi));y+=dip(84,dpi);
    move_row(&[ID_ACTIVATE,ID_DEACTIVATE,ID_RECOVER],y,button);y+=button+gap;
    move_row(&[ID_SETTINGS,ID_HOTKEYS,ID_WIDTHS,ID_CONFIG],y,button);y+=button+gap;
    move_row(&[ID_WIDGETS,ID_OVERVIEW,ID_DOCS,ID_REFRESH],y,button);y+=button+gap;
    let update_h=dip(48,dpi);
    move_row(&[ID_UPDATE_STATUS],y,update_h);y+=update_h;
    move_row(&[ID_CHECK,ID_INSTALL],y,button);y+=button+gap;
    let hint_h=dip(42,dpi);
    let hint_y=(r.bottom-gap-hint_h).max(y+1);
    move_row(&[ID_GUIDE],y,(hint_y-y-gap).max(1));
    move_row(&[ID_HINT],hint_y,hint_h);
}
unsafe fn font(h:HWND)->Font{
    let mut metrics:NONCLIENTMETRICSW=std::mem::zeroed();
    metrics.cbSize=std::mem::size_of::<NONCLIENTMETRICSW>() as u32;
    let f=if SystemParametersInfoForDpi(SPI_GETNONCLIENTMETRICS,metrics.cbSize,
        (&mut metrics as *mut NONCLIENTMETRICSW).cast(),0,GetDpiForWindow(h).max(96))!=0{
        CreateFontIndirectW(&metrics.lfMessageFont)
    }else{null_mut()};
    let use_font=if f.is_null(){GetStockObject(DEFAULT_GUI_FONT)}else{f};
    for id in ID_STATUS..=ID_WIDGETS{let c=GetDlgItem(h,id);if !c.is_null(){SendMessageW(c,WM_SETFONT,use_font as WPARAM,1);}}
    Font(f)
}
unsafe extern "system" fn wnd(h:HWND,msg:u32,w:WPARAM,l:LPARAM)->LRESULT{
    let theme=GetWindowLongPtrW(h,GWLP_USERDATA) as *const Theme;
    match msg{
        WM_NCCREATE=>{SetWindowLongPtrW(h,GWLP_USERDATA,(*(l as *const CREATESTRUCTW)).lpCreateParams as isize);}
        WM_NCDESTROY=>{SetWindowLongPtrW(h,GWLP_USERDATA,0);}
        WM_COMMAND=>{
            if (w>>16) as u16==BN_CLICKED as u16{PostMessageW(h,ACTION,w&0xffff,0);}
            return 0;
        }
        WM_CTLCOLORSTATIC|WM_CTLCOLOREDIT if !theme.is_null()=>{
            let c=&*theme;let id=GetDlgCtrlID(l as HWND);let dc=w as HDC;
            if high_contrast(){
                SetTextColor(dc,GetSysColor(COLOR_WINDOWTEXT));SetBkColor(dc,GetSysColor(COLOR_WINDOW));
                return GetSysColorBrush(COLOR_WINDOW) as LRESULT;
            }
            SetTextColor(dc,if id==ID_STATUS{c.accent}else if id==ID_HINT{c.muted}else{c.fg});
            SetBkColor(dc,c.bg);return c.brush as LRESULT;
        }
        WM_ERASEBKGND if !theme.is_null()=>{
            let mut r:RECT=std::mem::zeroed();GetClientRect(h,&mut r);
            FillRect(w as HDC,&r,if high_contrast(){GetSysColorBrush(COLOR_WINDOW)}else{(*theme).brush});
            return 1;
        }
        WM_SIZE=>{layout(h);return 0;}
        WM_DPICHANGED=>{
            let r=&*(l as *const RECT);
            SetWindowPos(h,null_mut(),r.left,r.top,r.right-r.left,r.bottom-r.top,SWP_NOZORDER|SWP_NOACTIVATE);
            PostMessageW(h,ACTION,0,0);return 0;
        }
        WM_CLOSE=>{DestroyWindow(h);return 0;}
        WM_DESTROY=>{KillTimer(h,1);PostQuitMessage(0);return 0;}
        _=>{}
    }
    DefWindowProcW(h,msg,w,l)
}
unsafe fn show(h:HWND,status:Status,pending:Option<SessionAction>,valid:bool,update:&UpdateState){
    let summary=match status{
        Status::Inactive=>match pending{
            Some(SessionAction::Activate)=>"Hoek · ACTIVATION PENDING · controller not yet observed".into(),
            Some(SessionAction::Deactivate)=>"Hoek · DEACTIVATION PENDING · waiting for command/recovery".into(),
            Some(SessionAction::Recover)=>"Hoek · RECOVERY PENDING · no active controller".into(),
            None=>format!("Hoek {}   ·   INACTIVE",env!("CARGO_PKG_VERSION")),
        },
        Status::Starting=>"Hoek · STARTING / STOPPING".into(),
        Status::Active{workspace,desktop_count,desktop_backend,managed,fallback,unavailable,taskbar,keyboard_requested,keyboard_effective,logical_hook}=>format!(
            "Hoek {}   ·   ACTIVE   ·   {}{}\r\n{}\r\n{}\r\n{fallback} shortcut fallback(s) · {unavailable} unavailable",env!("CARGO_PKG_VERSION"),
            desktop_label(desktop_backend,workspace,desktop_count),managed.map_or(String::new(),|n|format!("   ·   {n} windows")),
            taskbar_label(taskbar),keyboard_label(keyboard_requested,keyboard_effective,logical_hook)),
        Status::Other=>"Another or unverified Hoek controller is present. No session commands sent.".into(),
    };
    set_text(h,ID_STATUS,&summary);
    // Checks/trust parsing are read-only; never block a native Deactivate or
    // other permitted session command just because a signed check is busy.
    enable(h,ID_ACTIVATE,session_action_allowed(SessionAction::Activate,status,pending,valid));
    enable(h,ID_DEACTIVATE,session_action_allowed(SessionAction::Deactivate,status,pending,valid));
    enable(h,ID_RECOVER,session_action_allowed(SessionAction::Recover,status,pending,valid));
    let free=pending.is_none()&&!update.busy;
    enable(h,ID_REFRESH,!update.busy);
    enable(h,ID_SETTINGS,free);
    enable(h,ID_HOTKEYS,free);
    enable(h,ID_OVERVIEW,free);
    enable(h,ID_WIDTHS,free);
    enable(h,ID_WIDGETS,free);
    enable(h,ID_CHECK,free && update.trusted);
    // Maintenance coordinator is not integrated; no install action exists.
    enable(h,ID_INSTALL,false);
    set_text(h,ID_UPDATE_STATUS,&update.description);
}
fn read_guide(explicit:Option<&Path>,exe:&Path)->(bool,String){
    match hoek_config::load(explicit).map_err(|e|e.to_string()).and_then(|cfg|guide(&cfg,exe)){
        Ok(text)=>(true,text),
        Err(e)=>(false,format!("Invalid configuration: {e}\r\nOpen config, save a fix, then click Refresh.")),
    }
}
pub fn run()->Result<(),String>{
    let explicit=config_arg()?;
    let exe=env::current_exe().map_err(|e|e.to_string())?;
    unsafe{
        if SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)==0{SetProcessDPIAware();}
        let mutex=CreateMutexW(null(),0,wide(INSTANCE).as_ptr());
        let err=GetLastError();
        if mutex.is_null(){return Err(format!("Hub instance guard failed: {err}"));}
        let _instance=Handle(mutex);
        if err==ERROR_ALREADY_EXISTS{
            let name=wide(CLASS);
            // The first instance may own the mutex before creating/showing its
            // HWND. Wait only briefly, and never foreground a different
            // installation or a class-name lookalike.
            for _ in 0..50{
                if let Ok(Some(existing))=verified_instance(&exe,&name){
                    if IsWindowVisible(existing)!=0{
                        ShowWindowAsync(existing,SW_SHOWNORMAL);
                        SetForegroundWindow(existing);
                        return Ok(());
                    }
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            return Err("A Hoek hub is already starting or belongs to another installation. No second hub was opened.".into());
        }
        let colors=hoek_config::load(explicit.as_deref()).unwrap_or_default().appearance;
        let theme=Theme{bg:color(colors.background),fg:color(colors.foreground),accent:color(colors.accent),
            muted:color(colors.muted),brush:CreateSolidBrush(color(colors.background))};
        if theme.brush.is_null(){return Err("Cannot allocate hub theme".into());}
        let class=wide(CLASS);
        let hinst=GetModuleHandleW(null());
        let wc=WNDCLASSW{lpfnWndProc:Some(wnd),hInstance:hinst,lpszClassName:class.as_ptr(),hCursor:LoadCursorW(null_mut(),IDC_ARROW),..std::mem::zeroed()};
        if RegisterClassW(&wc)==0{return Err("Cannot register Hoek hub".into());}
        let monitor=MonitorFromWindow(GetForegroundWindow(),MONITOR_DEFAULTTOPRIMARY);
        let mut mi:MONITORINFO=std::mem::zeroed();mi.cbSize=std::mem::size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(monitor,&mut mi)==0{return Err("No monitor work area".into());}
        let r=mi.rcWork;
        let h=CreateWindowExW(WS_EX_CONTROLPARENT,class.as_ptr(),wide("Hoek").as_ptr(),
            WS_OVERLAPPEDWINDOW|WS_CLIPCHILDREN,r.left+16,r.top+16,32,32,null_mut(),null_mut(),hinst,(&theme as *const Theme).cast());
        if h.is_null(){return Err("Cannot create Hoek control hub".into());}
        let mut current_font;
        let _window=Window(h);
        let dpi=GetDpiForWindow(h).max(96);
        let w=dip(670,dpi).min(r.right-r.left);let height=dip(686,dpi).min(r.bottom-r.top);
        SetWindowPos(h,null_mut(),r.left+(r.right-r.left-w)/2,r.top+(r.bottom-r.top-height)/2,w,height,SWP_NOZORDER|SWP_NOACTIVATE);
        let square=1i32;
        DwmSetWindowAttribute(h,33,(&square as *const i32).cast(),4);
        if !high_contrast(){DwmSetWindowAttribute(h,20,(&square as *const i32).cast(),4);}
        control(h,ID_STATUS,"STATIC","Hoek",0)?;
        for (id,label) in [(ID_ACTIVATE,"Activate"),(ID_DEACTIVATE,"Deactivate"),(ID_RECOVER,"Recover"),
            (ID_SETTINGS,"Settings…"),(ID_HOTKEYS,"Hotkeys…"),(ID_WIDTHS,"Widths…"),(ID_CONFIG,"Open config"),
            (ID_WIDGETS,"Widgets…"),(ID_OVERVIEW,"Overview…"),(ID_DOCS,"Read guide"),(ID_REFRESH,"Refresh")]{
            control(h,id,"BUTTON",label,WS_TABSTOP|BS_PUSHBUTTON as u32)?;
        }
        control(h,ID_UPDATE_STATUS,"STATIC","Updates disabled",0)?;
        control(h,ID_CHECK,"BUTTON","Check signed updates",WS_TABSTOP|BS_PUSHBUTTON as u32)?;
        control(h,ID_INSTALL,"BUTTON","Install unavailable",WS_TABSTOP|WS_DISABLED|BS_PUSHBUTTON as u32)?;
        let hotkeys=control(h,ID_GUIDE,"EDIT","",WS_TABSTOP|WS_BORDER|WS_VSCROLL|ES_MULTILINE as u32|ES_READONLY as u32|ES_AUTOVSCROLL as u32)?;
        control(h,ID_HINT,"STATIC","Settings take effect on the next activation. Deactivate restores the native taskbar; use Recover if a session was interrupted.",0)?;
        current_font=font(h);layout(h);
        let (mut valid,guide)=read_guide(explicit.as_deref(),&exe);
        SetWindowTextW(hotkeys,wide(guide).as_ptr());
        let mut update=UpdateState::new();update.start(&exe,UpdateAction::Trust);
        let mut pending:Option<Pending>=None;
        // Linked renderer is dormant; no geometry source call at startup.
        let mut overview=overview_entry::OverviewController::new();
        show(h,session_status(&exe),None,valid,&update);
        ShowWindow(h,SW_SHOW);SetForegroundWindow(h);
        SetFocus(GetDlgItem(h,if valid && session_status(&exe)==Status::Inactive{ID_ACTIVATE}else{ID_CONFIG}));
        if SetTimer(h,1,700,None)==0{return Err("Cannot monitor Hoek session status".into());}
        let tabs=[ID_ACTIVATE,ID_DEACTIVATE,ID_RECOVER,ID_SETTINGS,ID_HOTKEYS,ID_WIDTHS,ID_CONFIG,ID_WIDGETS,ID_OVERVIEW,ID_DOCS,ID_REFRESH,ID_CHECK,ID_INSTALL,ID_GUIDE];
        let (initial_status,mut last_controller)=session_snapshot(&exe);
        let mut last_active=matches!(initial_status,Status::Active{..});
        let mut msg:MSG=std::mem::zeroed();
        loop{
            let next=GetMessageW(&mut msg,null_mut(),0,0);
            if next<0{return Err("Hub message loop failed".into());}
            if next==0{return Ok(());}
            // Modeless overview handles only its own HWND first; a failed
            // host is dropped. Never treat its Escape/Tab/Return as hub input.
            match overview.handle_message(&msg){
                Ok(true)=>continue,
                Ok(false)=>{},
                Err(e)=>{set_text(h,ID_HINT,&e);continue;}
            }
            let hub_input=msg.hwnd==h || IsChild(h,msg.hwnd)!=0;
            let key=if hub_input && msg.message==WM_KEYDOWN{msg.wParam as u16}else{0};
            if key==VK_ESCAPE{DestroyWindow(h);continue;}
            if key==VK_TAB{
                let focus=GetFocus();let idx=tabs.iter().position(|&id|GetDlgItem(h,id)==focus).unwrap_or(0);
                let backwards=GetKeyState(VK_SHIFT as i32)<0;
                for i in 1..=tabs.len(){
                    let new=if backwards{(idx+tabs.len()-i)%tabs.len()}else{(idx+i)%tabs.len()};
                    let target=GetDlgItem(h,tabs[new]);
                    if IsWindowEnabled(target)!=0{SetFocus(target);break;}
                }
                continue;
            }
            if key==VK_RETURN && (msg.lParam as usize&(1usize<<30))==0
                && msg.hwnd!=hotkeys && IsWindowEnabled(msg.hwnd)!=0{
                let id=GetDlgCtrlID(msg.hwnd);
                if tabs.contains(&id){PostMessageW(h,ACTION,id as usize,0);continue;}
            }
            if msg.hwnd==h && msg.message==WM_TIMER && msg.wParam==1{
                let (mut status,mut identity)=session_snapshot(&exe);
                let mut clear=false;
                if let Some(p)=pending.as_mut(){
                    match p.child.try_wait(){
                        Ok(Some(exit))=>{
                            // The process exit and controller transition can
                            // happen together. Re-observe before reporting.
                            (status,identity)=session_snapshot(&exe);
                            clear=true;
                            set_text(h,ID_HINT,command_finished(p.action,exit.success(),status));
                        }
                        Ok(None) if p.action==SessionAction::Activate && matches!(status,Status::Active{..})=>{
                            clear=true;set_text(h,ID_HINT,"Hoek is active (verified controller). Close the hub any time.");
                        }
                        Ok(None) if p.since.elapsed()>Duration::from_secs(12)=>{
                            // Keep tracking the actual outstanding child.
                            // Timeout wording is not permission to start a
                            // duplicate activation/recovery command.
                            set_text(h,ID_HINT,still_waiting(p.action));
                        }
                        Err(_) if p.action==SessionAction::Activate && matches!(status,Status::Active{..})=>{
                            clear=true;set_text(h,ID_HINT,"Hoek is active (verified controller); activation process status unavailable.");
                        }
                        Err(_)=>{
                            set_text(h,ID_HINT,"Unable to verify command completion. No duplicate command sent; close and reopen the hub to recheck if needed.");
                        }
                        _=>{}
                    }
                }
                if clear{pending=None;}
                // Scalar status only revokes presentation; no geometry query.
                overview.observe_session(status);
                let active=matches!(status,Status::Active{..});
                if active!=last_active || identity!=last_controller{
                    last_active=active;last_controller=identity;
                    let (ok,text)=read_guide(explicit.as_deref(),&exe);valid=ok;
                    SetWindowTextW(hotkeys,wide(text).as_ptr());
                }
                update.refresh();show(h,status,pending.as_ref().map(|p|p.action),valid,&update);
                continue;
            }
            if msg.hwnd==h && msg.message==ACTION{
                let id=msg.wParam as i32;
                if id==0{current_font=font(h);layout(h);continue;}
                let status=session_status(&exe);
                let action=match id{
                    ID_ACTIVATE=>Some(SessionAction::Activate),
                    ID_DEACTIVATE=>Some(SessionAction::Deactivate),
                    ID_RECOVER=>Some(SessionAction::Recover),
                    _=>None,
                };
                if let Some(action)=action{
                    if session_action_allowed(action,status,pending.as_ref().map(|p|p.action),valid){
                        overview.close();
                        match launch(&exe,explicit.as_deref(),action){
                            // Explicit Deactivate may supersede pending
                            // Activation after controller verification.
                            // Dropping the child handle never kills it.
                            Ok(child)=>{pending=Some(Pending{action,child,since:Instant::now()});set_text(h,ID_HINT,"Hoek command in progress…");}
                            Err(e)=>set_text(h,ID_HINT,&e),
                        }
                    }
                }else{match id{
                    ID_SETTINGS if pending.is_none() && !update.busy=>{
                        match settings_ui::run(h,&theme,explicit.as_deref()){
                            Ok(true)=>{
                                let (ok,text)=read_guide(explicit.as_deref(),&exe);valid=ok;
                                SetWindowTextW(hotkeys,wide(text).as_ptr());
                                set_text(h,ID_HINT,"Settings saved. Deactivate and activate to use the new desktop settings.");
                            }
                            Ok(false)=>{},
                            Err(e)=>set_text(h,ID_HINT,&e),
                        }
                    }
                    ID_HOTKEYS if pending.is_none() && !update.busy=>{
                        match hotkeys_ui::run(h,&theme,explicit.as_deref(),&exe){
                            Ok(true)=>{
                                let (ok,text)=read_guide(explicit.as_deref(),&exe);valid=ok;
                                SetWindowTextW(hotkeys,wide(text).as_ptr());
                                set_text(h,ID_HINT,"Hotkeys saved for the next activation. The active session's bindings have not changed.");
                            }
                            Ok(false)=>{},
                            Err(e)=>set_text(h,ID_HINT,&e),
                        }
                    }
                    ID_WIDTHS if pending.is_none() && !update.busy=>{
                        // This future UI is integrated only alongside the
                        // manager's effective layout-preset consumption.
                        // Typed preview/Apply writes next-session preferences;
                        // there is no live reflow, process restart or hidden edit.
                        match layout_width_ui::run(h,&theme,explicit.as_deref()){
                            Ok(true)=>{
                                let (ok,text)=read_guide(explicit.as_deref(),&exe);valid=ok;
                                SetWindowTextW(hotkeys,wide(text).as_ptr());
                                set_text(h,ID_HINT,"Default width saved for the next activation. Current windows and fixed widths are unchanged.");
                            }
                            Ok(false)=>{},
                            Err(e)=>set_text(h,ID_HINT,&e),
                        }
                    }
                    ID_WIDGETS if pending.is_none() && !update.busy=>{
                        // Typed fixed widget selection only. Apply changes the
                        // next activation, not any currently running panel.
                        match panel_widget_ui::run(h,&theme,explicit.as_deref()){
                            Ok(true)=>{
                                let (ok,text)=read_guide(explicit.as_deref(),&exe);valid=ok;
                                SetWindowTextW(hotkeys,wide(text).as_ptr());
                                set_text(h,ID_HINT,"Bottom-panel widget preferences saved for the next activation. Current panel unchanged.");
                            }
                            Ok(false)=>{},
                            Err(e)=>set_text(h,ID_HINT,&e),
                        }
                    }
                    ID_OVERVIEW if pending.is_none() && !update.busy=>{
                        // Explicit entry only. Never infer geometry from the
                        // scalar controller status or open fake cards.
                        if let Err(e)=overview.open_explicit(h,&exe){set_text(h,ID_HINT,&e);}
                    }
                    ID_CONFIG=>if let Err(e)=make_config(&exe,explicit.as_deref()).and_then(|path|local_open(h,&path)){set_text(h,ID_HINT,&e);}else{
                        set_text(h,ID_HINT,"Save config changes, then Refresh. Changes apply on next activation.");
                    },
                    ID_DOCS=>if let Err(e)=local_open(h,&exe.with_file_name("README.md")){set_text(h,ID_HINT,&e);},
                    ID_REFRESH=>{
                        let (ok,text)=read_guide(explicit.as_deref(),&exe);valid=ok;
                        SetWindowTextW(hotkeys,wide(text).as_ptr());
                        update.start(&exe,UpdateAction::Trust);
                    }
                    ID_CHECK if pending.is_none()=>update.start(&exe,UpdateAction::Check),
                    _=>{}
                }}
                show(h,session_status(&exe),pending.as_ref().map(|p|p.action),valid,&update);
                continue;
            }
            TranslateMessage(&msg);DispatchMessageW(&msg);
        }
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn runtime_hotkey_properties(){
        assert_eq!(reported_hotkey_bit("terminal"),Some(0));
        assert_eq!(reported_hotkey_bit("workspace-9"),Some(13));
        assert_eq!(reported_hotkey_bit("launcher"),Some(14));
        assert_eq!(reported_hotkey_bit("workspace-0"),None);
        assert_eq!(reported_hotkey_bit("quit"),None);
    }
    #[test]fn taskbar_report_labels_activation_not_live_visibility(){
        assert_eq!(taskbar_label(0),"Native taskbar state not reported");
        assert_eq!(taskbar_label(1),"Native taskbar left unchanged at activation");
        assert_eq!(taskbar_label(2),"Native auto-hide at activation (hover can reveal)");
        assert_eq!(taskbar_label(3),"Native taskbar verified hidden at activation (not live)");
        assert_eq!(taskbar_label(42),"Native taskbar state not reported");
    }
    #[test]fn native_desktop_and_keyboard_status(){
        assert_eq!(desktop_label(2,12,16),"Native desktop 12/16");
        assert_eq!(desktop_label(2,0,9),"Native desktop status pending");
        assert_eq!(desktop_label(3,1,1),"Native desktops unavailable");
        assert_eq!(desktop_label(1,1,9),"Desktop backend not reported");
        assert_eq!(diagnostic_count(5,0),4);
        assert_eq!(diagnostic_count(0,1<<14),1);
        assert_eq!(diagnostic_count(1,1<<14),0);
        let fallback=keyboard_label(2,1,3);
        assert!(fallback.contains("Stock") && fallback.contains("requested Hoek Mod") && fallback.contains("hook failed"));
        assert!(keyboard_label(3,3,2).contains("hook installed"));
    }
    #[test]fn configured_chord_labels(){
        assert_eq!(shortcut(11,0x51),"Win+Ctrl+Alt+Q");
        assert_eq!(shortcut(8,0x20),"Win+Space");
        assert_eq!(shortcut(16,0x44),"Hoek+D");
        assert_eq!(shortcut(16|2,0x25),"Hoek+Ctrl+Left");
        assert_eq!(shortcut(3,0x25),"Ctrl+Alt+Left");
        assert_eq!(shortcut(4,0x87),"Shift+F24");
    }
    fn active_status_for_test()->Status{
        Status::Active{workspace:1,desktop_count:2,desktop_backend:2,managed:Some(3),
            fallback:0,unavailable:0,taskbar:1,keyboard_requested:1,keyboard_effective:1,logical_hook:0}
    }
    #[test]fn pending_commands_never_allow_duplicate_activation(){
        use SessionAction::*;
        assert!(session_action_allowed(Activate,Status::Inactive,None,true));
        assert!(!session_action_allowed(Activate,Status::Inactive,Some(Activate),true));
        assert!(!session_action_allowed(Recover,Status::Inactive,Some(Activate),true));
        assert!(!session_action_allowed(Deactivate,Status::Inactive,Some(Activate),true));
        assert!(session_action_allowed(Deactivate,Status::Starting,Some(Activate),false));
        assert!(session_action_allowed(Deactivate,active_status_for_test(),None,false));
        assert!(!session_action_allowed(Deactivate,active_status_for_test(),Some(Deactivate),true));
        assert!(!session_action_allowed(Deactivate,Status::Other,None,true));
        assert!(!session_action_allowed(Recover,Status::Other,None,true));
    }
    #[test]fn command_exit_does_not_infer_verified_session_state(){
        use SessionAction::*;
        assert!(command_finished(Activate,true,Status::Inactive).contains("not confirmed"));
        assert!(command_finished(Deactivate,true,active_status_for_test()).contains("not confirmed"));
        assert!(command_finished(Recover,false,Status::Inactive).contains("failed"));
        assert!(command_finished(Deactivate,true,Status::Inactive).contains("reported success"));
        assert!(still_waiting(Activate).contains("second activation was not sent"));
    }
    #[test]fn missing_controller_reports_never_borrow_next_config(){
        let win_d=(8usize<<16)|0x44;
        let fallback=(11usize<<16)|0x20;
        assert_eq!(controller_chord(0,0,false),"not reported (or disabled)");
        assert_eq!(controller_chord(0,0,true),"unavailable; request not reported");
        assert_eq!(controller_chord(win_d,0,false),"requested Win+D; unavailable");
        assert_eq!(controller_chord(win_d,fallback,false),"accepted Win+Ctrl+Alt+Space (fallback from Win+D)");
        assert_eq!(controller_chord(0,fallback,false),"accepted Win+Ctrl+Alt+Space; request not reported");
        assert_eq!(controller_chord(win_d,win_d,false),"accepted Win+D");
        assert_eq!(controller_chord(32usize<<16,0,false),"invalid controller status");
    }

}
