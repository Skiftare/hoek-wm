//! OS callbacks enqueue bounded work; only the outer message pump touches layout state.
use crate::{manager::Manager, platform as os};
use std::{
    collections::HashMap,
    env,
    mem::{size_of, zeroed},
    os::windows::io::AsRawHandle,
    path::{Path, PathBuf},
    ptr::{null, null_mut},
    sync::atomic::{AtomicU32, AtomicUsize, Ordering},
};
use windows_sys::Win32::{
    Foundation::*,
    System::{
        Console::*,
        LibraryLoader::GetModuleHandleW,
        RemoteDesktop::{WTSRegisterSessionNotification,WTSUnRegisterSessionNotification,NOTIFY_FOR_THIS_SESSION},
        Threading::{CreateMutexW, OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE},
    },
    UI::{
        Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK},
        HiDpi::*,
        Input::KeyboardAndMouse::{RegisterHotKey, UnregisterHotKey, MOD_NOREPEAT},
        WindowsAndMessaging::*,
    },
};
const WAKE: u32 = WM_APP + 21;
const QUIT: u32 = WM_APP + 22;
const SYNC: u32 = 1;
const DISCOVER: u32 = 2;
const FOCUS: u32 = 4;
const INPUT_DESKTOP:u32=8;
// Future 2.x: refresh monitor-specific logical layout policy only on
// topology/work-area/DPI/session events, not every discovered window.
const LAYOUT_TOPOLOGY:u32=16;
const INPUT_SESSION_LOST:u32=WM_APP+33;
const INPUT_SESSION_READY:u32=WM_APP+34;
const DESKTOP_TIMER:usize=3;
const DESKTOP_POLL_MS:u32=1500;
static CTRL: AtomicUsize = AtomicUsize::new(0);
static DIRTY: AtomicU32 = AtomicU32::new(0);
static DRAG_END: AtomicUsize = AtomicUsize::new(0);
static DRAGGING: AtomicUsize = AtomicUsize::new(0);
static EXPLORER_RESTART:AtomicU32=AtomicU32::new(0);
fn signal(bits: u32) {
    let c = CTRL.load(Ordering::Acquire) as HWND;
    if !c.is_null() && DIRTY.fetch_or(bits, Ordering::AcqRel) == 0 {
        unsafe {
            PostMessageW(c, WAKE, 0, 0);
        }
    }
}
pub(crate) fn wake_reflow() {
    signal(SYNC);
}
unsafe extern "system" fn changed(
    _: HWINEVENTHOOK,
    event: u32,
    h: HWND,
    object: i32,
    child: i32,
    _: u32,
    _: u32,
){
    if event==EVENT_SYSTEM_DESKTOPSWITCH{
        signal(SYNC|DISCOVER|INPUT_DESKTOP);return;
    }
    if h.is_null(){return;}
    if event >= EVENT_OBJECT_CREATE && (object != 0 || child != 0) {
        return;
    }
    if event == EVENT_OBJECT_DESTROY && DRAGGING.load(Ordering::Acquire) == h as usize {
        DRAGGING.store(0, Ordering::Release);
    }
    if event != EVENT_OBJECT_DESTROY && GetAncestor(h, GA_ROOT) != h {
        return;
    }
    match event {
        EVENT_SYSTEM_MOVESIZESTART => {
            DRAGGING.store(h as usize, Ordering::Release);
        }
        EVENT_SYSTEM_MOVESIZEEND => {
            DRAGGING.store(0, Ordering::Release);
            DRAG_END.store(h as usize, Ordering::Release);
            signal(SYNC | DISCOVER);
        }
        EVENT_SYSTEM_FOREGROUND => signal(SYNC | FOCUS),
        EVENT_OBJECT_SHOW | EVENT_OBJECT_UNCLOAKED | EVENT_SYSTEM_MINIMIZEEND => {
            signal(SYNC | DISCOVER)
        }
        EVENT_OBJECT_DESTROY
        | EVENT_OBJECT_HIDE
        | EVENT_OBJECT_CLOAKED
        | EVENT_SYSTEM_MINIMIZESTART => signal(SYNC),
        EVENT_OBJECT_LOCATIONCHANGE
            if GetForegroundWindow() == h && DRAGGING.load(Ordering::Acquire) == 0 =>
        {
            signal(SYNC)
        }
        _ => {}
    }
}
unsafe extern "system" fn ctrl_handler(kind: u32) -> BOOL {
    if kind != CTRL_C_EVENT && kind != CTRL_BREAK_EVENT {
        return 0;
    }
    let c = CTRL.load(Ordering::Acquire) as HWND;
    if c.is_null() {
        return 0;
    }
    PostMessageW(c, QUIT, 0, 0)
}
unsafe extern "system" fn wndproc(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if msg!=0 && msg==EXPLORER_RESTART.load(Ordering::Acquire){
        signal(SYNC|DISCOVER|LAYOUT_TOPOLOGY);return 0;
    }
    match msg {
        WM_WTSSESSION_CHANGE=>{
            match w as u32 {
                WTS_SESSION_LOCK|WTS_SESSION_LOGOFF|WTS_CONSOLE_DISCONNECT|WTS_REMOTE_DISCONNECT=>{
                    PostMessageW(h,INPUT_SESSION_LOST,0,0);
                }
                WTS_SESSION_UNLOCK|WTS_CONSOLE_CONNECT|WTS_REMOTE_CONNECT=>{
                    PostMessageW(h,INPUT_SESSION_READY,0,0);
                }
                _=>signal(SYNC|DISCOVER|INPUT_DESKTOP),
            }
            0
        }
        WM_DISPLAYCHANGE | WM_SETTINGCHANGE | WM_DPICHANGED => {
            signal(SYNC | DISCOVER | LAYOUT_TOPOLOGY);
            0
        }
        WM_CLOSE => {
            PostMessageW(h, QUIT, 0, 0);
            0
        }
        WM_QUERYENDSESSION => 1,
        WM_ENDSESSION if w != 0 => {
            PostMessageW(h, QUIT, 0, 0);
            0
        }
        _ => DefWindowProcW(h, msg, w, l),
    }
}
struct Controller {
    handle: HWND,
    mutex: HANDLE,
    hooks: Vec<HWINEVENTHOOK>,
    keys: Vec<i32>,
    hotkey_props:Vec<Vec<u16>>,
    wts_registered:bool,
}
impl Controller {
    fn new() -> Result<Option<Self>, String> {
        unsafe {
            let mutex = CreateMutexW(null(), 0, os::wide("Local\\Hoek.WindowManager.v1").as_ptr());
            let err = GetLastError();
            if mutex.is_null() {
                return Err(format!("cannot create instance mutex (Win32 {err})"));
            }
            if err == ERROR_ALREADY_EXISTS {
                CloseHandle(mutex);
                return Ok(None);
            }
            let mut c = Self {
                handle: null_mut(),
                mutex,
                hooks: Vec::new(),
                keys: Vec::new(),
                hotkey_props:Vec::new(),
                wts_registered:false,
            };
            let instance = GetModuleHandleW(null());
            let class = os::wide("HoekControllerWindow");
            let mut wc: WNDCLASSEXW = zeroed();
            wc.cbSize = size_of::<WNDCLASSEXW>() as u32;
            wc.lpfnWndProc = Some(wndproc);
            wc.hInstance = instance;
            wc.lpszClassName = class.as_ptr();
            if RegisterClassExW(&wc) == 0 {
                return Err(format!(
                    "cannot register controller: {}",
                    std::io::Error::last_os_error()
                ));
            }
            c.handle = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                class.as_ptr(),
                os::wide("Hoek controller").as_ptr(),
                WS_POPUP,
                0,
                0,
                0,
                0,
                null_mut(),
                null_mut(),
                instance,
                null(),
            );
            if c.handle.is_null() {
                return Err(format!(
                    "cannot create controller: {}",
                    std::io::Error::last_os_error()
                ));
            }
            CTRL.store(c.handle as usize, Ordering::Release);
            SetConsoleCtrlHandler(Some(ctrl_handler), 1);
            Ok(Some(c))
        }
    }
    fn listen(&mut self) -> Result<(), String> {
        unsafe {
            for (lo, hi) in [
                (EVENT_SYSTEM_DESKTOPSWITCH,EVENT_SYSTEM_DESKTOPSWITCH),
                (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
                (EVENT_SYSTEM_MOVESIZESTART, EVENT_SYSTEM_MOVESIZEEND),
                (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND),
                (EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE),
                (EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED),
                (EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_LOCATIONCHANGE),
            ] {
                let h = SetWinEventHook(
                    lo,
                    hi,
                    null_mut(),
                    Some(changed),
                    0,
                    0,
                    WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
                );
                if h.is_null() {
                    return Err(format!(
                        "WinEvent registration {lo:#x}: {}",
                        std::io::Error::last_os_error()
                    ));
                }
                self.hooks.push(h);
            }
            Ok(())
        }
    }
}
impl Controller {
    fn watch_session(&mut self)->Result<(),String>{
        if self.wts_registered{return Ok(())}
        if unsafe{WTSRegisterSessionNotification(self.handle,NOTIFY_FOR_THIS_SESSION)}==0 {
            return Err(format!("Cannot monitor secure session changes: {}",std::io::Error::last_os_error()))
        }
        self.wts_registered=true;Ok(())
    }
    fn unwatch_session(&mut self){
        if self.wts_registered{unsafe{WTSUnRegisterSessionNotification(self.handle);};self.wts_registered=false;}
    }
    fn stop_input(&mut self) {
        self.unwatch_session();
        unsafe {
            CTRL.store(0, Ordering::Release);
            SetConsoleCtrlHandler(Some(ctrl_handler), 0);
            for h in self.hooks.drain(..) {
                UnhookWinEvent(h);
            }
            for i in self.keys.drain(..) {
                UnregisterHotKey(self.handle, i);
            }
            if !self.handle.is_null() {
                KillTimer(self.handle, 1);
                KillTimer(self.handle, 2);
                KillTimer(self.handle,DESKTOP_TIMER);
            }
        }
    }
}
impl Drop for Controller {
    fn drop(&mut self) {
        self.stop_input();
        unsafe {
            if !self.handle.is_null() {
                RemovePropW(self.handle, os::wide("Hoek.ActiveWorkspace").as_ptr());
                for prop in ["Hoek.FocusedWindow","Hoek.FocusedPid","Hoek.ManagedCount","Hoek.WorkspaceCount","Hoek.DesktopBackend"] {
                    RemovePropW(self.handle,os::wide(prop).as_ptr());
                }
                for prop in self.hotkey_props.drain(..){RemovePropW(self.handle,prop.as_ptr());}
                DestroyWindow(self.handle);
            }
            if !self.mutex.is_null() {
                CloseHandle(self.mutex);
            }
        }
    }
}
fn publish_status(h:HWND,ws:u32,status:u32,previous_ws:&mut usize,previous:&mut (usize,u32,usize,usize,u8),mgr:&Manager){
    let active=mgr.workspace();
    let (focused,pid,count)=mgr.status();let workspaces=mgr.workspace_count();let backend=mgr.desktop_status();
    let next=(focused,pid,count,workspaces,backend);
    let workspace_changed=*previous_ws!=active;
    if *previous==next && !workspace_changed{return}
    unsafe{
        let focus_key=os::wide("Hoek.FocusedWindow");let pid_key=os::wide("Hoek.FocusedPid");
        let ok=if focused==0{RemovePropW(h,focus_key.as_ptr());RemovePropW(h,pid_key.as_ptr());true}else{
            SetPropW(h,pid_key.as_ptr(),pid as usize as HANDLE)!=0 && SetPropW(h,focus_key.as_ptr(),focused as HANDLE)!=0
        };
        let count_ok=SetPropW(h,os::wide("Hoek.ManagedCount").as_ptr(),(count+1) as HANDLE)!=0;
        let ws_key=os::wide("Hoek.WorkspaceCount");
        let ws_ok=if workspaces==0{RemovePropW(h,ws_key.as_ptr());true}else{SetPropW(h,ws_key.as_ptr(),workspaces as HANDLE)!=0};
        let backend_key=os::wide("Hoek.DesktopBackend");
        let backend_ok=SetPropW(h,backend_key.as_ptr(),backend as usize as HANDLE)!=0;
        let active_key=os::wide("Hoek.ActiveWorkspace");
        let active_ok=if active==0{RemovePropW(h,active_key.as_ptr());true}else{SetPropW(h,active_key.as_ptr(),active as HANDLE)!=0};
        // Both notifications follow the complete property update; panels never
        // need to fabricate a legacy workspace or clamp a real desktop index.
        if ok && count_ok && ws_ok && backend_ok && active_ok{
            *previous=next;*previous_ws=active;
            if workspace_changed && ws!=0{PostMessageW(HWND_BROADCAST,ws,active,0);}
            if status!=0{PostMessageW(HWND_BROADCAST,status,0,0);}
        }
    }
}
/// A successful spawn is not proof of a functioning panel. Before changing
/// native taskbar settings, wait briefly for a genuine Hoek panel HWND.
/// A validated panel process handle is held throughout a replacement session.
/// Waiting on it together with the Win32 message queue detects a dead panel
/// even while Hoek is idle, without a periodic polling service.
struct PanelWatch {hwnd:HWND,pid:u32,process:HANDLE}
impl Drop for PanelWatch {fn drop(&mut self){unsafe{CloseHandle(self.process);}}}
impl PanelWatch{
    fn open(hwnd:HWND,pid:u32)->Result<Self,String>{
        use windows_sys::Win32::System::Threading::PROCESS_QUERY_LIMITED_INFORMATION;
        let process=unsafe{OpenProcess(PROCESS_SYNCHRONIZE|PROCESS_QUERY_LIMITED_INFORMATION,0,pid)};
        if process.is_null(){return Err("Cannot monitor Hoek panel lifetime".into())}
        let result=Self{hwnd,pid,process};
        if !os::sibling_process(pid,&["hoek-panel.exe"]) || !os::exists(hwnd as usize,pid){
            return Err("Cannot verify panel process after opening lifetime handle".into())
        }
        Ok(result)
    }
    fn alive(&self)->bool {
        (unsafe{WaitForSingleObject(self.process,0)==WAIT_TIMEOUT})
            && os::exists(self.hwnd as usize,self.pid)
    }
    fn ready(&self,single_monitor:bool)->bool{
        if !self.alive() || (single_monitor && unsafe{GetSystemMetrics(SM_CMONITORS)}!=1){return false}
        let id=self.hwnd as usize;
        if !os::visible(id) || os::iconic(id) ||
           unsafe{GetPropW(self.hwnd,os::wide("Hoek.PanelReady").as_ptr())} as usize!=1 ||
           unsafe{GetPropW(self.hwnd,os::wide("Hoek.PanelBottom").as_ptr())} as usize!=1 {return false}
        // Ready must mean a genuine accepted bottom AppBar, not just a
        // visible HWND. Work area must stop at or above the bar's top.
        let Some((work,screen))=os::work(os::mon(id))else{return false};
        let Some(bar)=os::bounds(id)else{return false};
        crate::viewport::replacement_ready(work,screen,bar)
    }
    fn wait_ready(&self,single_monitor:bool)->Result<(),String>{
        let until=std::time::Instant::now()+std::time::Duration::from_secs(5);
        while std::time::Instant::now()<until{
            if !self.alive(){return Err("Hoek panel exited; native taskbar recovery required".into())}
            if self.ready(single_monitor){return Ok(())}
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        Err("Hoek panel did not establish a verified bottom work-area reservation".into())
    }
}
fn wait_panel(owned:&mut Option<OwnedPanel>,single_monitor:bool)->Result<PanelWatch,String>{
    if single_monitor && unsafe{GetSystemMetrics(SM_CMONITORS)}!=1{
        return Err("Full Hide requires a single monitor with Hoek's ready bottom panel. Native taskbar unchanged; choose AutoHide for this topology.".into())
    }
    let until=std::time::Instant::now()+std::time::Duration::from_secs(5);
    while std::time::Instant::now()<until {
        let h=unsafe{FindWindowW(os::wide("HoekPanelWindow").as_ptr(),null())};
        let spawned_pid=if let Some(child)=owned.as_mut(){
            if child.0.try_wait().map_err(|e|e.to_string())?.is_some(){return Err("Hoek panel exited before readiness; native taskbar unchanged".into())}
            Some(child.0.id())
        }else{None};
        let pid=os::pid(h as usize);
        if !h.is_null() && spawned_pid.is_none_or(|expected|expected==pid) && os::sibling_process(pid,&["hoek-panel.exe"]){
            let watch=PanelWatch::open(h,pid)?;
            if watch.ready(single_monitor){return Ok(watch)}
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    Err("Hoek panel did not establish a verified bottom work-area reservation; Windows taskbar was left unchanged".into())
}
struct OwnedPanel(std::process::Child);
impl Drop for OwnedPanel {
    fn drop(&mut self) {
        if self.0.try_wait().ok().flatten().is_some() {
            return;
        }
        unsafe {
            let child = self.0.as_raw_handle() as HANDLE;
            // May be asked to quit during panel startup. Bounded and only during shutdown.
            let until = std::time::Instant::now() + std::time::Duration::from_secs(2);
            while std::time::Instant::now() < until {
                if WaitForSingleObject(child, 25) == WAIT_OBJECT_0 {
                    break;
                }
                let h = FindWindowW(os::wide("HoekPanelWindow").as_ptr(), null());
                if !h.is_null() && os::pid(h as usize) == self.0.id()
                    && os::sibling_process(self.0.id(),&["hoek-panel.exe"]) {
                    PostMessageW(h, WM_CLOSE, 0, 0);
                    WaitForSingleObject(child, 1000);
                    break;
                }
            }
        }
    }
}
fn launch_panel(path: Option<&Path>) -> Result<Option<OwnedPanel>, String> {
    let active = unsafe { FindWindowW(os::wide("HoekPanelWindow").as_ptr(), null()) };
    if !active.is_null() {
        if os::sibling_process(os::pid(active as usize),&["hoek-panel.exe"]){return Ok(None)}
        return Err("A different Hoek installation owns the panel window; close that copy first. Native taskbar unchanged.".into())
    }
    let mut cmd = std::process::Command::new(
        env::current_exe()
            .map_err(|e| e.to_string())?
            .with_file_name("hoek-panel.exe"),
    );
    if let Some(path) = path {
        cmd.arg("--config").arg(path);
    }
    cmd.spawn()
        .map(|c| Some(OwnedPanel(c)))
        .map_err(|e| format!("Cannot launch the session panel: {e}"))
}
/// External deactivation waits for normal WM shutdown, then closes any standalone
/// Hoek panel/launcher. Never terminate unrelated or unresponsive processes forcibly.
fn close_component(class: &str, expected: &[&str], msg: u32, timeout: u32) -> Result<(), String> {
    unsafe {
        use windows_sys::Win32::System::Threading::{
            GetExitCodeProcess, PROCESS_QUERY_LIMITED_INFORMATION,
        };
        let h = FindWindowW(os::wide(class).as_ptr(), null());
        if h.is_null() {
            return Ok(());
        }
        let pid = os::pid(h as usize);
        let name = os::exe_name(pid);
        if !os::sibling_process(pid,expected) {
            return Err(format!("Different or unverifiable Hoek installation owns {class}; not stopped"));
        }
        let proc = OpenProcess(
            PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION,
            0,
            pid,
        );
        if proc.is_null() {
            return Err(format!(
                "cannot wait for {name}: {}",
                std::io::Error::last_os_error()
            ));
        }
        // Recheck the exact sibling after opening the process handle, reducing
        // PID/HWND recycle races before the graceful close message.
        let sent = os::exists(h as usize, pid) && os::sibling_process(pid,expected)
            && PostMessageW(h, msg, 0, 0) != 0;
        let exited = WaitForSingleObject(proc, if sent { timeout } else { 0 }) == WAIT_OBJECT_0;
        let mut code = 0;
        let known = exited && GetExitCodeProcess(proc, &mut code) != 0;
        CloseHandle(proc);
        if !exited {
            return Err(format!(
                "{name} did not finish in time; left running without force"
            ));
        }
        if known && code != 0 {
            return Err(format!("{name} exited with code {code}; some settings or windows may need manual restoration"));
        }
        Ok(())
    }
}
/// Explicit, no-force recovery while no manager owns the session. Journal
/// modules enforce their own file locks too. Each independent recovery is
/// attempted even if another fails.
fn recover_inactive()->Result<(),String>{
    // Normal shutdown may restore its own state; this separate emergency
    // path must not act against a live or unverified maintenance reservation.
    hoek_maintenance::check_recovery()?;
    unsafe{
        let lock=CreateMutexW(null(),0,os::wide("Local\\Hoek.WindowManager.v1").as_ptr());
        let err=GetLastError();
        if lock.is_null(){return Err("Could not verify session lock during recovery".into())}
        if err==ERROR_ALREADY_EXISTS{CloseHandle(lock);return Err("A Hoek session is still active; recovery postponed".into())}
        let mut errors=Vec::new();
        // Recovery geometry uses the same physical per-monitor DPI coordinates.
        if SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)==0{SetProcessDPIAware();}
        // A crash can leave a Hoek AppBar alive. Close only the validated Hoek
        // components; never force termination or recover against a reserved area.
        let panel_result=close_component("HoekPanelWindow",&["hoek-panel.exe"],WM_CLOSE,2000);
        let launcher_result=close_component("HoekLauncherWindow",&["hoek-launcher.exe"],WM_CLOSE,2000);
        let panel_ok=panel_result.is_ok();
        if let Err(e)=panel_result{errors.push(e);}
        if let Err(e)=launcher_result{errors.push(e);}
        let taskbar_result=if panel_ok{crate::taskbar::recover_pending()}else{Err("Native taskbar recovery postponed until the existing Hoek panel has closed".into())};
        let taskbar_ok=taskbar_result.is_ok();
        if let Err(e)=taskbar_result{errors.push(format!("Taskbar recovery: {e}"));}
        if panel_ok && taskbar_ok {
            match crate::recovery::emergency_restore(){
                Ok(report)=>{
                    println!("Window recovery: restored {}, released {}, stale {}, pending {}, ambiguous {}",report.restored,report.released,report.stale,report.pending,report.ambiguous);
                    if report.pending!=0{
                        errors.push(format!("{} window records remain pending",report.pending));
                        if report.ambiguous!=0{
                            let examples=report.ambiguous_examples.iter().map(|(hwnd,pid)|format!("PID {pid}, HWND {hwnd:#x}")).collect::<Vec<_>>().join("; ");
                            errors.push(format!("{} minimized/hidden windows could be user-controlled. Hoek did not restore them automatically. Restore/show them yourself or close them normally, then rerun --recover. {examples}",report.ambiguous));
                        }
                    }
                }
                Err(e)=>errors.push(format!("Window recovery: {e}")),
            }
        } else {
            errors.push("Window recovery postponed until Hoek's panel and native taskbar are restored".into());
        }
        if let Err(e)=crate::wallpaper::recover_pending(){errors.push(format!("Wallpaper recovery: {e}"));}
        CloseHandle(lock);
        if errors.is_empty(){Ok(())}else{Err(errors.join("\n"))}
    }
}
/// Panel guardian: only restore a same-install taskbar journal after the WM
/// process is gone and the panel has removed its AppBar. No window/wallpaper
/// recovery or process shutdown happens from this automatic path.
fn recover_taskbar_if_orphan()->Result<(),String>{
    // The automatic panel guardian is not an installer/recovery authority.
    hoek_maintenance::check_recovery()?;
    unsafe{
        let lock=CreateMutexW(null(),0,os::wide("Local\\Hoek.WindowManager.v1").as_ptr());
        let err=GetLastError();
        if lock.is_null(){return Err("Cannot verify inactive Hoek session for taskbar recovery".into())}
        if err==ERROR_ALREADY_EXISTS{CloseHandle(lock);return Ok(())}
        let result=(||->Result<(),String>{
            if !crate::taskbar::has_owned_pending()?{return Ok(())}
            let panel=FindWindowW(os::wide("HoekPanelWindow").as_ptr(),null());
            if !panel.is_null(){return Err("A Hoek panel is still active; automatic taskbar recovery postponed. Run --deactivate or --recover explicitly.".into())}
            crate::taskbar::recover_owned_pending()
        })();
        CloseHandle(lock);
        result
    }
}
fn quit_existing()->Result<(),String>{
    let mut errors=Vec::new();
    for result in [
        close_component("HoekControllerWindow",&["hoek-wm.exe","hoek-session.exe"],QUIT,7500),
        close_component("HoekPanelWindow",&["hoek-panel.exe"],WM_CLOSE,2000),
        close_component("HoekLauncherWindow",&["hoek-launcher.exe"],WM_CLOSE,2000),
    ] {if let Err(e)=result{errors.push(e);}}
    // Even if window restoration failed, restore taskbar/wallpaper independently
    // after proving the singleton is no longer alive.
    if let Err(e)=recover_inactive(){errors.push(e);}
    if errors.is_empty(){Ok(())}else{Err(format!("Deactivation incomplete:\n{}",errors.join("\n")))}
}
use crate::hotkeys::{Chord,protected,can_fallback,diagnostic_bit};
use crate::input::{HookGuard,LogicalBinding,LOGICAL_WAKE,HOOK_LOST};
use hoek_config::KeyboardProfile;
struct Registration{
    action:String,id:i32,requested:Chord,effective:Option<Chord>,
    primary_error:Option<u32>,failure:Option<u32>,hooked:bool,
}
fn try_register(hwnd:HWND,id:i32,chord:Chord)->Result<(),u32>{
    if chord.mods&hoek_config::MOD_HOEK!=0 || protected(chord.mods,chord.vk){return Err(0)}
    unsafe{if RegisterHotKey(hwnd,id,chord.mods|MOD_NOREPEAT,chord.vk)!=0{Ok(())}else{Err(GetLastError())}}
}
fn register_plan(hwnd:HWND,cfg:&hoek_config::Config,bindings:&[hoek_config::Binding])->Vec<Registration>{
    let primary=bindings.iter().map(|b|Chord{mods:b.modifiers,vk:b.vk}).collect::<Vec<_>>();
    let mut occupied=primary.clone();
    let mut result=bindings.iter().enumerate().map(|(i,b)|{
        let id=i as i32+1;let requested=primary[i];
        let attempt=if b.is_logical(){None}else{Some(try_register(hwnd,id,requested))};
        match attempt{
            Some(Ok(()))=>Registration{action:b.action.clone(),id,requested,effective:Some(requested),primary_error:None,failure:None,hooked:false},
            Some(Err(e))=>Registration{action:b.action.clone(),id,requested,effective:None,primary_error:Some(e),failure:Some(e),hooked:false},
            None=>Registration{action:b.action.clone(),id,requested,effective:None,primary_error:None,failure:None,hooked:false},
        }
    }).collect::<Vec<_>>();
    // Native primaries first; ordinary stock fallback remains 1409-only.
    for (reg,binding) in result.iter_mut().zip(bindings){
        if binding.is_logical(){continue}
        let Some(error)=reg.primary_error else{continue};
        let Some(fb)=cfg.fallback_binding(binding)else{continue};
        let fallback=Chord{mods:fb.modifiers,vk:fb.vk};
        if !can_fallback(reg.requested,fallback,error,&occupied){continue}
        match try_register(hwnd,reg.id,fallback){
            Ok(())=>{reg.effective=Some(fallback);reg.failure=None;occupied.push(fallback);}
            Err(e)=>reg.failure=Some(e),
        }
    }
    result
}
fn logical_fallback(hwnd:HWND,cfg:&hoek_config::Config,bindings:&[hoek_config::Binding],regs:&mut [Registration]){
    let mut occupied=regs.iter().filter(|r|r.requested.mods&hoek_config::MOD_HOEK==0)
        .map(|r|r.requested).chain(regs.iter().filter_map(|r|r.effective)).collect::<Vec<_>>();
    for (r,b) in regs.iter_mut().zip(bindings){
        if !b.is_logical(){continue}
        let Some(fb)=cfg.logical_fallback_binding(b)else{continue};
        let chord=Chord{mods:fb.modifiers,vk:fb.vk};
        if chord.mods&hoek_config::MOD_HOEK!=0 || protected(chord.mods,chord.vk) || occupied.contains(&chord){continue}
        match try_register(hwnd,r.id,chord){
            Ok(())=>{r.effective=Some(chord);r.failure=None;occupied.push(chord);}
            Err(e)=>r.failure=Some(e),
        }
    }
}
fn describe(reg:&Registration)->String{
    let desired=reg.requested.label();
    if reg.requested.mods&hoek_config::MOD_HOEK!=0{
        return match reg.effective{
            Some(_) if reg.hooked=>format!("{}: {desired} (logical hook)",reg.action),
            Some(chord)=>format!("{}: logical modifier unavailable, using {}",reg.action,chord.label()),
            None=>format!("{}: {desired} unavailable (no safe native fallback)",reg.action),
        }
    }
    match reg.effective{
        Some(chord) if chord==reg.requested=>format!("{}: {desired}",reg.action),
        Some(chord)=>format!("{}: {desired} unavailable (Win32 {}), using {}",reg.action,reg.primary_error.unwrap_or(0),chord.label()),
        None if reg.failure==Some(0)=>format!("{}: {desired} protected Windows security shortcut",reg.action),
        None=>format!("{}: {desired} unavailable (Win32 {}; fallback error {:?})",reg.action,reg.primary_error.unwrap_or(0),reg.failure),
    }
}
fn check_hotkeys(cfg:&hoek_config::Config,bindings:&[hoek_config::Binding])->Result<(),String>{
    println!("Probe native registrations while Hoek is inactive. Logical hooks are never installed by this diagnostic; actual routing requires live testing.");
    let regs=register_plan(null_mut(),cfg,bindings);let mut unavailable=0;let mut fallback=0;let mut logical=0;
    for r in &regs{
        if r.requested.mods&hoek_config::MOD_HOEK!=0{
            logical+=1;println!("{}: {} (logical, not probed)",r.action,r.requested.label());continue;
        }
        if let Some(chord)=r.effective{
            unsafe{UnregisterHotKey(null_mut(),r.id);}
            if chord!=r.requested{fallback+=1;}
        }else{unavailable+=1;}
        println!("{}",describe(r));
    }
    println!("{fallback} using fallback; {unavailable} native unavailable; {logical} logical not probed.");
    if unavailable==0{Ok(())}else{Err(format!("{unavailable} global hotkeys unavailable"))}
}
impl Controller{
    fn hotkey_property(&mut self,name:&str,value:usize){
        let wide=os::wide(name);
        unsafe{if value!=0 && SetPropW(self.handle,wide.as_ptr(),value as HANDLE)!=0{self.hotkey_props.push(wide);}}
    }
    fn publish_hotkeys(&mut self,regs:&[Registration],requested:usize,effective:usize,hook_status:usize){
        let mut fallback_mask=0usize;let mut unavailable_mask=0usize;let mut fallback_total=0usize;let mut unavailable_total=0usize;
        for r in regs{
            self.hotkey_property(&format!("Hoek.HotkeyRequested.{}",r.action),r.requested.pack());
            if let Some(chord)=r.effective{
                self.hotkey_property(&format!("Hoek.Hotkey.{}",r.action),chord.pack());
                if chord!=r.requested{fallback_mask|=diagnostic_bit(&r.action);fallback_total+=1;}
            }else{unavailable_mask|=diagnostic_bit(&r.action);unavailable_total+=1;}
        }
        self.hotkey_property("Hoek.HotkeyFallbackMask",fallback_mask);
        self.hotkey_property("Hoek.HotkeyUnavailableMask",unavailable_mask);
        self.hotkey_property("Hoek.HotkeyFallbackTotal",fallback_total+1);
        self.hotkey_property("Hoek.HotkeyUnavailableTotal",unavailable_total+1);
        self.hotkey_property("Hoek.KeyboardProfileRequested",requested);
        self.hotkey_property("Hoek.KeyboardProfileEffective",effective);
        self.hotkey_property("Hoek.LogicalHookStatus",hook_status);
    }
}
// Consume only the dedicated topology bit, preserving discovery/focus
// signals. Pending survives a debounce consumed during drag/secure pause;
// refresh at the next permitted reconciliation/action. No periodic CCD read.
fn refresh_layout_if_needed(mgr:&mut Manager,pending:&mut bool){
    let signaled=DIRTY.fetch_and(!LAYOUT_TOPOLOGY,Ordering::AcqRel)&LAYOUT_TOPOLOGY!=0;
    if *pending||signaled {
        mgr.refresh_layout_topology();
        *pending=false;
    }
}

pub fn run(with_panel: bool) -> Result<(), String> {
    let mut args = env::args_os().skip(1);
    let mut path: Option<PathBuf> = None;
    let mut probing = false;
    while let Some(a) = args.next() {
        if a == "--help" || a == "-h" {
            println!("Hoek [--config FILE] [--check-hotkeys] | --deactivate (alias --quit) | --recover\nRecovery requires no active Hoek session.");
            return Ok(());
        }
        if a == "--quit" || a == "--deactivate" {
            return quit_existing();
        }
        if a=="--recover-taskbar-if-orphan"{return recover_taskbar_if_orphan();}
        if a=="--recover"{return recover_inactive();}
        if a == "--check-hotkeys" {
            probing = true;
            continue;
        }
        if a == "--config" {
            path = Some(PathBuf::from(
                args.next().ok_or("--config requires a file")?,
            ));
        } else {
            return Err(format!("unknown argument: {}", a.to_string_lossy()));
        }
    }
    // Read-only legacy preflight: before even probing/registering hotkeys,
    // creating the controller, or claiming any native window/shell state.
    // It is NOT a lifetime reservation; servicing remains unavailable until
    // the actual account-wide transaction coordinator is integrated.
    hoek_maintenance::check_activation()?;
    let cfg = hoek_config::load(path.as_deref()).map_err(|e| e.to_string())?;
    let bindings = cfg.bindings().map_err(|e| e.to_string())?;
    if probing {
        return check_hotkeys(&cfg,&bindings);
    }
    unsafe {
        if SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) == 0 {
            SetProcessDPIAware();
        }
    }
    let Some(mut control) = Controller::new()? else {
        let active=unsafe{FindWindowW(os::wide("HoekControllerWindow").as_ptr(),null())};
        if active.is_null() || !os::sibling_process(os::pid(active as usize),&["hoek-wm.exe","hoek-session.exe"]){
            return Err("Another Hoek installation is running or starting; no windows or taskbar changes were made".into())
        }
        return if with_panel{Ok(())}else{Err("already running (use --quit to stop)".into())};
    };
    let mut registrations=register_plan(control.handle,&cfg,&bindings);
    for reg in &registrations{if reg.effective.is_some(){control.keys.push(reg.id);}}
    if !registrations.iter().any(|r|r.action=="quit" && r.effective.is_some()){
        return Err("The required native quit hotkey could not be registered; no windows or input changes were made".into());
    }
    let profile=cfg.hotkeys.profile;
    let requested_profile=match profile{KeyboardProfile::Stock=>1,KeyboardProfile::HoekMod=>2,KeyboardProfile::F24Mod=>3};
    let mut effective_profile=1usize;let mut hook_status=1usize;
    let logical=registrations.iter().zip(&bindings).filter(|(_,b)|b.is_logical())
        .map(|(r,b)|LogicalBinding{key:b.vk,mods:b.modifiers,action:r.id}).collect::<Vec<_>>();
    let session_watch=control.watch_session();
    if let Err(e)=&session_watch{eprintln!("hoek-wm: native session monitor unavailable: {e}; desktop poll disabled");}
    let mut hook=None;
    if profile!=KeyboardProfile::Stock && !logical.is_empty(){
        let selected=if profile==KeyboardProfile::HoekMod{crate::input::LWIN}else{crate::input::F24};
        let installed=(||->Result<HookGuard,String>{
            if !crate::input::same_input_desktop(){return Err("Hoek logical modifier requires the regular Windows input desktop".into())}
            session_watch.as_ref().map_err(|e|e.to_owned())?;
            HookGuard::install(control.handle,selected,logical)
        })();
        match installed{
            Ok(guard)=>{
                hook=Some(guard);effective_profile=requested_profile;hook_status=2;
                for (reg,b) in registrations.iter_mut().zip(&bindings){
                    if b.is_logical(){reg.effective=Some(reg.requested);reg.hooked=true;}
                }
            }
            Err(e)=>{
                eprintln!("hoek-wm: logical modifier unavailable: {e}; attempting legacy native fallbacks");
                hook_status=3;
                logical_fallback(control.handle,&cfg,&bindings,&mut registrations);
                for reg in &registrations{if reg.effective.is_some() && !control.keys.contains(&reg.id){control.keys.push(reg.id);}}
            }
        }
    }
    let mut keys=HashMap::new();let mut logical_keys=HashMap::new();
    for reg in &registrations{
        if reg.effective.is_some(){if reg.hooked{logical_keys.insert(reg.id,reg.action.clone());}else{keys.insert(reg.id,reg.action.clone());}}
        if reg.effective!=Some(reg.requested){eprintln!("hoek-wm: {}",describe(reg));}
    }
    control.publish_hotkeys(&registrations,requested_profile,effective_profile,hook_status);
    let journal=crate::recovery::NativeJournal::open()?;
    if journal.has_pending(){return Err("Hoek found pending window recovery. Run hoek-wm.exe --recover before starting another session. No windows were changed.".into())}
    let panel_enabled=with_panel && cfg.panel.enabled;
    let replace_taskbar=panel_enabled && cfg.desktop.replace_taskbar;
    let taskbar_mode=cfg.desktop.taskbar_mode;
    let full_hide=replace_taskbar && taskbar_mode==hoek_config::TaskbarMode::Hide;
    let wallpaper_asset=if with_panel{cfg.desktop.wallpaper.asset_name()}else{None};
    // Native virtual desktop capability and the regular input desktop must be
    // proved before any shell/wallpaper/taskbar/managed-window mutations.
    if !crate::input::same_input_desktop(){
        return Err("Hoek must start on the regular Windows input desktop; no windows were changed.".into())
    }
    let mut mgr=Manager::new(cfg,path.clone(),journal)?;
    if crate::taskbar::has_owned_pending()? {
        close_component("HoekPanelWindow",&["hoek-panel.exe"],WM_CLOSE,2000)?;
        crate::taskbar::recover_owned_pending()?;
    }
    control.listen()?;
    if full_hide && unsafe{GetSystemMetrics(SM_CMONITORS)}!=1{
        return Err("Full taskbar replacement requires one monitor. Choose AutoHide for multi-monitor systems; nothing was hidden.".into())
    }
    EXPLORER_RESTART.store(unsafe{RegisterWindowMessageW(os::wide("TaskbarCreated").as_ptr())},Ordering::Release);
    let mut wallpaper=crate::wallpaper::SessionWallpaper::start(wallpaper_asset)?;
    mgr.capture_initial();
    let mut owned_panel=if panel_enabled{launch_panel(path.as_deref())?}else{None};
    let panel_watch=if replace_taskbar{Some(wait_panel(&mut owned_panel,full_hide)?)}else{None};
    let mut taskbar=crate::taskbar::SessionTaskbar::start_mode(replace_taskbar,taskbar_mode)?;
    if let Some(watch)=&panel_watch{watch.wait_ready(full_hide)?;}
    if full_hide {
        if !taskbar.full_hidden(){return Err("Full taskbar hiding was not confirmed; native taskbar recovery requested".into())}
        taskbar.validate_owned_hidden()?;
    }
    let ws=unsafe{RegisterWindowMessageW(os::wide("Hoek.WorkspaceChanged.v1").as_ptr())};
    let status=unsafe{RegisterWindowMessageW(os::wide("Hoek.StatusChanged.v1").as_ptr())};
    let mut published=0;
    let mut previous_status=(usize::MAX,0,usize::MAX,0,0);
    let mut timer=false;let mut ack_armed=false;
    let mut safety_reason:Option<String>=None;
    control.hotkey_property("Hoek.TaskbarMode",if taskbar.full_hidden(){3}else if replace_taskbar{2}else{1});
    // Move the unarmed guard into the active scope: it drops before system or
    // window recovery on any later error.
    let active_hook=hook.take();
    if let Some(guard)=&active_hook{
        if !crate::input::same_input_desktop(){return Err("Input desktop changed before logical modifier activation".into())}
        guard.arm()?;
    }
    mgr.reconcile(true,true,None);
    publish_status(control.handle,ws,status,&mut published,&mut previous_status,&mgr);
    let mut session_paused=false;
    let mut layout_topology_pending=false;
    // Explorer virtual desktops have no stable public notification ABI. This
    // low-rate active-session fallback checks only current ID/ordered count;
    // no enumeration or reflow happens when unchanged. Never poll input keys.
    let poll_allowed=control.wts_registered;
    if poll_allowed{unsafe{SetTimer(control.handle,DESKTOP_TIMER,DESKTOP_POLL_MS,None);}}
    unsafe {
        let mut msg: MSG = zeroed();
        loop {
            // Bounded 140ms acknowledgements only while OS commands remain unconfirmed.
            // Steady state blocks in GetMessage: no persistent sampling timer.
            if !session_paused && !ack_armed && mgr.needs_ack() && DRAGGING.load(Ordering::Acquire) == 0 {
                ack_armed = SetTimer(control.handle, 2, 140, None) != 0;
            }
            if let Some(watch)=&panel_watch{
                if !watch.ready(full_hide) {
                    safety_reason=Some("The Hoek panel or its validated monitor work area is unavailable. Restoring native taskbar and ending this session.".into());break;
                }
                if full_hide {
                    if let Err(e)=taskbar.validate_owned_hidden(){
                        safety_reason=Some(format!("Native shell/taskbar changed: {e}. Ending replacement rather than re-hiding."));break;
                    }
                }
                let wait=MsgWaitForMultipleObjectsEx(1,&watch.process,u32::MAX,QS_ALLINPUT,MWMO_INPUTAVAILABLE);
                if wait==WAIT_OBJECT_0{
                    safety_reason=Some("The Hoek panel exited. Restoring native taskbar and ending this session.".into());break;
                }
                if wait!=WAIT_OBJECT_0+1{
                    safety_reason=Some(format!("Panel lifetime wait failed: {}",std::io::Error::last_os_error()));break;
                }
                if PeekMessageW(&mut msg,null_mut(),0,0,PM_REMOVE)==0{continue}
                if msg.message==WM_QUIT{break}
            }else{
                let res=GetMessageW(&mut msg,null_mut(),0,0);
                if res==-1{safety_reason=Some(format!("GetMessageW: {}",std::io::Error::last_os_error()));break}
                if res==0{break}
            }
            if msg.hwnd == control.handle {
                if active_hook.is_some() && (msg.message==HOOK_LOST || msg.message==INPUT_SESSION_LOST){
                    safety_reason=Some("The logical Hoek modifier/session changed; releasing its hook and restoring the desktop.".into());break;
                }
                if msg.message==INPUT_SESSION_LOST{
                    session_paused=true;KillTimer(control.handle,DESKTOP_TIMER);continue;
                }
                if msg.message==INPUT_SESSION_READY{
                    if crate::input::same_input_desktop(){
                        if active_hook.as_ref().is_some_and(|guard|!guard.active()){
                            safety_reason=Some("Logical modifier stopped; restoring the desktop.".into());break;
                        }
                        session_paused=false;
                        if poll_allowed{SetTimer(control.handle,DESKTOP_TIMER,DESKTOP_POLL_MS,None);}
                        layout_topology_pending=true;
                        refresh_layout_if_needed(&mut mgr,&mut layout_topology_pending);
                        mgr.reconcile(true,true,None);publish_status(control.handle,ws,status,&mut published,&mut previous_status,&mgr);
                    }
                    continue;
                }
                if msg.message==WM_TIMER && msg.wParam==DESKTOP_TIMER{
                    if !crate::input::same_input_desktop(){
                        if active_hook.is_some(){safety_reason=Some("Windows input desktop changed; releasing logical modifier.".into());break}
                        session_paused=true;KillTimer(control.handle,DESKTOP_TIMER);continue
                    }
                    if active_hook.as_ref().is_some_and(|guard|!guard.active()){
                        safety_reason=Some("Logical modifier stopped; restoring the desktop.".into());break;
                    }
                    if !session_paused && DRAGGING.load(Ordering::Acquire)==0 && mgr.poll_desktop_changed(){
                        refresh_layout_if_needed(&mut mgr,&mut layout_topology_pending);
                        mgr.reconcile(true,false,None);publish_status(control.handle,ws,status,&mut published,&mut previous_status,&mgr);
                    }
                    continue;
                }
                if msg.message==LOGICAL_WAKE{
                    if let Some(guard)=&active_hook{
                        if !guard.active() || !crate::input::same_input_desktop(){safety_reason=Some("Logical modifier/input desktop changed; restoring the desktop.".into());break}
                        for id in guard.drain(){
                            if !guard.active() || !crate::input::same_input_desktop(){safety_reason=Some("Logical modifier/input desktop changed; restoring the desktop.".into());break}
                            if let Some(action)=logical_keys.get(&id){
                                if DRAGGING.load(Ordering::Acquire)==0{
                                    refresh_layout_if_needed(&mut mgr,&mut layout_topology_pending);
                                }
                                mgr.action(action);publish_status(control.handle,ws,status,&mut published,&mut previous_status,&mgr);
                            }
                        }
                        if safety_reason.is_some(){break}
                    }
                    continue;
                }
                if msg.message == QUIT {
                    break;
                }
                if msg.message == WM_HOTKEY {
                    if let Some(action) = keys.get(&(msg.wParam as i32)) {
                        if action == "quit" {
                            break;
                        }
                        if session_paused{continue}
                        if !crate::input::same_input_desktop(){
                            if active_hook.is_some(){safety_reason=Some("Windows input desktop changed; releasing logical modifier.".into());break;}
                            session_paused=true;KillTimer(control.handle,DESKTOP_TIMER);continue;
                        }
                        if active_hook.as_ref().is_some_and(|guard|!guard.active()){
                            safety_reason=Some("Logical modifier stopped; restoring the desktop.".into());break;
                        }
                        if DRAGGING.load(Ordering::Acquire)==0{
                            refresh_layout_if_needed(&mut mgr,&mut layout_topology_pending);
                        }
                        mgr.action(action);
                        publish_status(control.handle,ws,status,&mut published,&mut previous_status,&mgr);
                    }
                    continue;
                }
                if msg.message == WM_TIMER && msg.wParam == 2 {
                    KillTimer(control.handle, 2);
                    ack_armed = false;
                    if active_hook.as_ref().is_some_and(|guard|!guard.active() || !crate::input::same_input_desktop()){
                        safety_reason=Some("Logical modifier/input desktop changed; restoring the desktop.".into());break;
                    }
                    if !session_paused && DRAGGING.load(Ordering::Acquire) == 0 {
                        refresh_layout_if_needed(&mut mgr,&mut layout_topology_pending);
                        mgr.reconcile(false, false, None);
                        publish_status(control.handle,ws,status,&mut published,&mut previous_status,&mgr);
                    }
                    continue;
                }
                if msg.message == WAKE {
                    if !timer {
                        timer = SetTimer(control.handle, 1, 25, None) != 0;
                    }
                    if timer {
                        continue;
                    }
                }
                if msg.message == WAKE || (msg.message == WM_TIMER && msg.wParam == 1) {
                    if timer {
                        KillTimer(control.handle, 1);
                        timer = false;
                    }
                    let flags = DIRTY.swap(0, Ordering::AcqRel);
                    if flags&LAYOUT_TOPOLOGY!=0{layout_topology_pending=true;}
                    let drag = DRAG_END.swap(0, Ordering::AcqRel);
                    // Explorer virtual desktops share the normal Win32 input
                    // desktop. A switch between them is ordinary reconciliation.
                    // Secure/UAC/session desktop changes fail closed instead.
                    if flags&INPUT_DESKTOP!=0{
                        if !crate::input::same_input_desktop(){
                            if active_hook.is_some(){safety_reason=Some("Windows input desktop changed; releasing logical modifier.".into());break;}
                            session_paused=true;KillTimer(control.handle,DESKTOP_TIMER);
                        }else if session_paused{
                            session_paused=false;
                            layout_topology_pending=true;
                            if poll_allowed{SetTimer(control.handle,DESKTOP_TIMER,DESKTOP_POLL_MS,None);}
                        }
                    }
                    if active_hook.as_ref().is_some_and(|guard|!guard.active() || !crate::input::same_input_desktop()){
                        safety_reason=Some("Logical modifier/input desktop changed; restoring the desktop.".into());break;
                    }
                    if !session_paused && (flags != 0 || layout_topology_pending) && DRAGGING.load(Ordering::Acquire) == 0 {
                        refresh_layout_if_needed(&mut mgr,&mut layout_topology_pending);
                        mgr.reconcile(
                            flags & DISCOVER != 0,
                            flags & FOCUS != 0,
                            (drag != 0).then_some(drag),
                        );
                        publish_status(control.handle,ws,status,&mut published,&mut previous_status,&mgr);
                    }
                    continue;
                }
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    drop(active_hook);
    control.stop_input();
    drop(owned_panel);
    let stopped_panel = if safety_reason.is_some() && panel_watch.is_some(){
        let watch=panel_watch.as_ref().unwrap();
        let live=unsafe{FindWindowW(os::wide("HoekPanelWindow").as_ptr(),null())};
        live.is_null() || (live==watch.hwnd && watch.alive()
            && close_component("HoekPanelWindow",&["hoek-panel.exe"],WM_CLOSE,1000).is_ok())
    } else {
        close_component("HoekPanelWindow",&["hoek-panel.exe"],WM_CLOSE,1000).is_ok()
    };
    drop(panel_watch);
    let stopped_launcher =
        close_component("HoekLauncherWindow", &["hoek-launcher.exe"], WM_CLOSE, 1000).is_ok();
    let taskbar_result=taskbar.restore();
    if let Err(e)=&taskbar_result {eprintln!("hoek-wm: taskbar restoration incomplete: {e}");}
    drop(taskbar);
    // AppBar is gone and the original taskbar preference is restored before
    // normal window placements are issued. Keep the journal if that failed.
    let n=if stopped_panel && taskbar_result.is_ok(){mgr.shutdown()}else{mgr.defer_recovery()};
    drop(mgr);
    let wallpaper_result=wallpaper.restore();
    if let Err(e)=&wallpaper_result {eprintln!("hoek-wm: wallpaper restoration incomplete: {e}");}
    drop(wallpaper);
    drop(control);
    if n != 0 || !stopped_panel || !stopped_launcher || wallpaper_result.is_err() || taskbar_result.is_err() {
        eprintln!("hoek-wm: deactivation incomplete; {n} windows did not acknowledge restoration; panel stopped={stopped_panel}, launcher stopped={stopped_launcher}");
        // An automatic safety stop has no requesting process; surface the
        // reason only after releasing the session singleton.
        if let Some(reason)=safety_reason{return Err(format!("{reason} Some recovery records remain. Run Hoek --recover."))}
        // The requesting --deactivate process reports this code to its caller.
        std::process::exit(3);
    }
    if let Some(reason)=safety_reason{return Err(format!("{reason} Native taskbar recovery completed."))}
    Ok(())
}
