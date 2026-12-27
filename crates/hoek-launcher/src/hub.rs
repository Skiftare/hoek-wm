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
        Threading::{CreateMutexW, OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION}},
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
/// Identify only the documented Hoek controller window and its exact sibling
/// executable, never scan application processes or act on a class name alone.
fn verified_controller(exe:&Path)->Result<Option<HWND>,()> {
    unsafe{
        let h=FindWindowW(wide("HoekControllerWindow").as_ptr(),null());
        if h.is_null(){return Ok(None);}
        let mut pid=0u32;
        GetWindowThreadProcessId(h,&mut pid);
        if pid==0{return Err(());}
        let proc=OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION,0,pid);
        if proc.is_null(){return Err(());}
        let proc=Handle(proc);
        let mut buf=vec![0u16;32768];
        let mut len=buf.len() as u32;
        if QueryFullProcessImageNameW(proc.0,0,buf.as_mut_ptr(),&mut len)==0{
            return Err(());
        }
        let path=PathBuf::from(OsString::from_wide(&buf[..len as usize]));
        if !["hoek-wm.exe","hoek-session.exe"].iter().any(|name|same_file(&path,&exe.with_file_name(name))){
            return Err(());
        }
        let mut after=0u32;
        GetWindowThreadProcessId(h,&mut after);
        if after!=pid || IsWindow(h)==0{return Err(());}
        Ok(Some(h))
    }
}
fn session_status(exe:&Path)->Status{
    let h=match verified_controller(exe){
        Ok(None)=>return Status::Inactive,
        Ok(Some(h))=>h,
        Err(())=>return Status::Other,
    };
    unsafe{
        let property=|key:&str|GetPropW(h,wide(key).as_ptr()) as usize;
        let ws=property("Hoek.ActiveWorkspace");
        let desktop_count=property("Hoek.WorkspaceCount");
        let desktop_backend=property("Hoek.DesktopBackend");
        let taskbar=property("Hoek.TaskbarMode");
        if ws==0 && desktop_backend==0 && taskbar==0{return Status::Starting;}
        let windows=property("Hoek.ManagedCount");
        let fallback=diagnostic_count(property("Hoek.HotkeyFallbackTotal"),property("Hoek.HotkeyFallbackMask"));
        let unavailable=diagnostic_count(property("Hoek.HotkeyUnavailableTotal"),property("Hoek.HotkeyUnavailableMask"));
        Status::Active{workspace:ws,desktop_count,desktop_backend,
            managed:windows.checked_sub(1),fallback,unavailable,taskbar,
            keyboard_requested:property("Hoek.KeyboardProfileRequested"),
            keyboard_effective:property("Hoek.KeyboardProfileEffective"),
            logical_hook:property("Hoek.LogicalHookStatus")}
    }
}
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
/// Controller-reported effective state, not the next session's preference.
fn taskbar_label(mode:usize)->&'static str {
    match mode {
        1=>"Native taskbar unchanged",
        2=>"Native taskbar auto-hidden (hover to reveal)",
        3=>"Native taskbar hidden by Hoek",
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
fn guide(config:&hoek_config::Config,exe:&Path)->Result<String,String>{
    let bindings=config.bindings().map_err(|e|e.to_string())?;
    let controller=verified_controller(exe).ok().flatten();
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
    let mut text=format!("NEXT ACTIVATION\r\nConfigured taskbar: {next_taskbar}.\r\nConfigured keyboard: {next_keyboard}.\r\nWorkspaces: native Windows desktops only (supported OS required).\r\nHoek Mod uses left Win; right Win stays native. F24 requires external mapping.\r\nThe active status above is independent of these preferences.\r\n\r\nSHORTCUTS\r\nAccepted chords are shown when reported; OS registration or hook installation does not prove interactive routing.\r\n\r\n");
    let unavailable=controller.map_or(0,|h|unsafe{GetPropW(h,wide("Hoek.HotkeyUnavailableMask").as_ptr()) as usize});
    let desktop_backend=controller.map_or(0,|h|unsafe{GetPropW(h,wide("Hoek.DesktopBackend").as_ptr()) as usize});
    // Include actions which were enabled in the active session but disabled
    // in the just-edited config. Read properties only from the verified HWND.
    let mut actions=std::collections::BTreeMap::new();
    if controller.is_some(){
        for b in hoek_config::Config::default().bindings().map_err(|e|e.to_string())?{
            actions.insert(b.action,None);
        }
    }
    for b in bindings{
        actions.insert(b.action,Some(shortcut(b.modifiers,b.vk)));
    }
    let unpack=|packed:usize|shortcut((packed>>16) as u32,(packed&0xffff) as u32);
    for (action,configured) in actions{
        let mut chord=configured.clone().unwrap_or_else(||"Disabled in config".into());
        if let Some(h)=controller{
            let requested=unsafe{GetPropW(h,wide(format!("Hoek.HotkeyRequested.{action}")).as_ptr()) as usize};
            let registered=unsafe{GetPropW(h,wide(format!("Hoek.Hotkey.{action}")).as_ptr()) as usize};
            if requested!=0{
                let target=unpack(requested);
                chord=if registered==0 {format!("{target} (unavailable)")}
                    else if requested!=registered {format!("{} (fallback; requested {target})",unpack(registered))}
                    else{target.clone()};
                if configured.as_deref()!=Some(target.as_str()){
                    chord.push_str(&format!(" [next session: {}]",configured.as_deref().unwrap_or("disabled")));
                }
            }else if let Some(bit)=reported_hotkey_bit(&action){
                // Compatibility with controllers that only publish navigation
                // properties and known fallback/unavailable masks.
                if unavailable & (1usize<<bit)!=0 {chord=format!("{chord} (unavailable)");}
                else if registered!=0{
                    let actual=unpack(registered);
                    if actual!=chord{chord=format!("{actual} (accepted; configured {chord})");}
                }else if configured.is_none(){continue;}
            }else if configured.is_none(){continue;}
        }
        if controller.is_some() && desktop_backend!=2 && action.contains("workspace") {
            chord.push_str(" (native desktop status unavailable)");
        }
        text.push_str(&format!("{chord}  —  {}\r\n",action.replace('-'," ")));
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
unsafe fn show(h:HWND,status:Status,pending:bool,valid:bool,update:&UpdateState){
    let summary=match status{
        Status::Inactive=>format!("Hoek {}   ·   INACTIVE",env!("CARGO_PKG_VERSION")),
        Status::Starting=>"Hoek · STARTING / STOPPING".into(),
        Status::Active{workspace,desktop_count,desktop_backend,managed,fallback,unavailable,taskbar,keyboard_requested,keyboard_effective,logical_hook}=>format!(
            "Hoek {}   ·   ACTIVE   ·   {}{}\r\n{}\r\n{}\r\n{fallback} shortcut fallback(s) · {unavailable} unavailable",env!("CARGO_PKG_VERSION"),
            desktop_label(desktop_backend,workspace,desktop_count),managed.map_or(String::new(),|n|format!("   ·   {n} windows")),
            taskbar_label(taskbar),keyboard_label(keyboard_requested,keyboard_effective,logical_hook)),
        Status::Other=>"Another or unverified Hoek controller is present. No session commands sent.".into(),
    };
    set_text(h,ID_STATUS,&summary);
    let free=!pending && !update.busy;
    enable(h,ID_ACTIVATE,free && valid && status==Status::Inactive);
    enable(h,ID_DEACTIVATE,free && matches!(status,Status::Active{..}|Status::Starting));
    enable(h,ID_RECOVER,free && status==Status::Inactive);
    enable(h,ID_REFRESH,!update.busy);
    enable(h,ID_SETTINGS,!update.busy && !pending);
    enable(h,ID_HOTKEYS,!update.busy && !pending);
    enable(h,ID_OVERVIEW,!update.busy && !pending);
    enable(h,ID_WIDTHS,!update.busy && !pending);
    enable(h,ID_WIDGETS,!update.busy && !pending);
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
            let h=FindWindowW(wide(CLASS).as_ptr(),null());
            if !h.is_null(){ShowWindowAsync(h,SW_SHOWNORMAL);SetForegroundWindow(h);}
            return Ok(());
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
        show(h,session_status(&exe),false,valid,&update);
        ShowWindow(h,SW_SHOW);SetForegroundWindow(h);
        SetFocus(GetDlgItem(h,if valid && session_status(&exe)==Status::Inactive{ID_ACTIVATE}else{ID_CONFIG}));
        if SetTimer(h,1,700,None)==0{return Err("Cannot monitor Hoek session status".into());}
        let tabs=[ID_ACTIVATE,ID_DEACTIVATE,ID_RECOVER,ID_SETTINGS,ID_HOTKEYS,ID_WIDTHS,ID_CONFIG,ID_WIDGETS,ID_OVERVIEW,ID_DOCS,ID_REFRESH,ID_CHECK,ID_INSTALL,ID_GUIDE];
        let mut last_active=matches!(session_status(&exe),Status::Active{..});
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
            if key==VK_RETURN && msg.hwnd!=hotkeys && IsWindowEnabled(msg.hwnd)!=0{
                let id=GetDlgCtrlID(msg.hwnd);
                if tabs.contains(&id){PostMessageW(h,ACTION,id as usize,0);continue;}
            }
            if msg.hwnd==h && msg.message==WM_TIMER && msg.wParam==1{
                let status=session_status(&exe);
                // Scalar status only revokes presentation; no geometry query.
                overview.observe_session(status);
                let active=matches!(status,Status::Active{..});
                if active!=last_active{
                    last_active=active;
                    let (ok,text)=read_guide(explicit.as_deref(),&exe);valid=ok;
                    SetWindowTextW(hotkeys,wide(text).as_ptr());
                }
                let mut clear=false;
                if let Some(p)=pending.as_mut(){
                    match p.child.try_wait(){
                        Ok(Some(exit))=>{
                            clear=true;
                            set_text(h,ID_HINT,if exit.success(){"Hoek command finished."}else{"Hoek command failed; read the error dialog. Recovery is not confirmed."});
                        }
                        Ok(None) if p.action==SessionAction::Activate && matches!(status,Status::Active{..})=>{
                            clear=true;set_text(h,ID_HINT,"Hoek is active. Close the hub any time.");
                        }
                        Ok(None) if p.action==SessionAction::Activate && p.since.elapsed()>Duration::from_secs(12)=>{
                            clear=true;set_text(h,ID_HINT,"Activation is taking longer than expected. No process was forcibly stopped.");
                        }
                        Err(_)=>{clear=true;set_text(h,ID_HINT,"Unable to verify command completion.");}
                        _=>{}
                    }
                }
                if clear{pending=None;}
                update.refresh();show(h,status,pending.is_some(),valid,&update);
                continue;
            }
            if msg.hwnd==h && msg.message==ACTION{
                let id=msg.wParam as i32;
                if id==0{current_font=font(h);layout(h);continue;}
                let status=session_status(&exe);
                let action=match id{
                    ID_ACTIVATE if valid && status==Status::Inactive=>Some(SessionAction::Activate),
                    ID_DEACTIVATE if matches!(status,Status::Active{..}|Status::Starting)=>Some(SessionAction::Deactivate),
                    ID_RECOVER if status==Status::Inactive=>Some(SessionAction::Recover),
                    _=>None,
                };
                if let Some(action)=action{
                    if pending.is_none()&&!update.busy{
                        overview.close();
                        match launch(&exe,explicit.as_deref(),action){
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
                show(h,session_status(&exe),pending.is_some(),valid,&update);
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
    #[test]fn effective_taskbar_state_labels(){
        assert_eq!(taskbar_label(0),"Native taskbar state not reported");
        assert_eq!(taskbar_label(1),"Native taskbar unchanged");
        assert_eq!(taskbar_label(2),"Native taskbar auto-hidden (hover to reveal)");
        assert_eq!(taskbar_label(3),"Native taskbar hidden by Hoek");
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
}
