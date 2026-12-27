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
) {
    if h.is_null() {
        return;
    }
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
        signal(SYNC|DISCOVER);return 0;
    }
    match msg {
        WM_DISPLAYCHANGE | WM_SETTINGCHANGE | WM_DPICHANGED => {
            signal(SYNC | DISCOVER);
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
    fn stop_input(&mut self) {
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
                for prop in ["Hoek.FocusedWindow","Hoek.FocusedPid","Hoek.ManagedCount","Hoek.WorkspaceCount"] {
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
fn publish(h: HWND, msg: u32, last: &mut u8, n: u8) {
    if *last == n {
        return;
    }
    unsafe {
        if SetPropW(
            h,
            os::wide("Hoek.ActiveWorkspace").as_ptr(),
            n as usize as HANDLE,
        ) != 0
        {
            if msg != 0 {
                PostMessageW(HWND_BROADCAST, msg, n as usize, 0);
            }
            *last = n;
        }
    }
}
fn publish_status(h:HWND,ws:u32,status:u32,previous_ws:&mut u8,previous:&mut (usize,u32,usize,u8),mgr:&Manager){
    publish(h,ws,previous_ws,mgr.workspace());
    let (focused,pid,count)=mgr.status();let workspaces=mgr.workspace_count();
    let next=(focused,pid,count,workspaces);if *previous==next{return}
    unsafe{
        let focus_key=os::wide("Hoek.FocusedWindow");
        let pid_key=os::wide("Hoek.FocusedPid");
        let ok=if focused==0{
            RemovePropW(h,focus_key.as_ptr());RemovePropW(h,pid_key.as_ptr());true
        }else{
            // The PID is the claimed identity, not a fresh lookup of an
            // HWND that could have been reused between calls.
            SetPropW(h,pid_key.as_ptr(),pid as usize as HANDLE)!=0
                && SetPropW(h,focus_key.as_ptr(),focused as HANDLE)!=0
        };
        let count_ok=SetPropW(h,os::wide("Hoek.ManagedCount").as_ptr(),(count+1) as HANDLE)!=0;
        let ws_ok=SetPropW(h,os::wide("Hoek.WorkspaceCount").as_ptr(),workspaces as usize as HANDLE)!=0;
        if ok && count_ok && ws_ok{
            *previous=next;if status!=0{PostMessageW(HWND_BROADCAST,status,0,0);}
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
        let right=|r:hoek_core::Rect|i64::from(r.x)+i64::from(r.width);
        let bottom=|r:hoek_core::Rect|i64::from(r.y)+i64::from(r.height);
        bar.width>0 && bar.height>0 && work.width>0 && work.height>0 &&
            i64::from(bar.x)>=i64::from(screen.x)-1 && right(bar)<=right(screen)+1 &&
            i64::from(bar.y)>=i64::from(screen.y) && bottom(bar)<=bottom(screen)+1 &&
            i64::from(bar.y)+1>=bottom(work)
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
    unsafe{
        let lock=CreateMutexW(null(),0,os::wide("Local\\Hoek.WindowManager.v1").as_ptr());
        let err=GetLastError();
        if lock.is_null(){return Err("Cannot verify inactive Hoek session for taskbar recovery".into())}
        if err==ERROR_ALREADY_EXISTS{CloseHandle(lock);return Ok(())}
        let panel=FindWindowW(os::wide("HoekPanelWindow").as_ptr(),null());
        let result=if !panel.is_null(){
            Err("A Hoek panel is still active; automatic taskbar recovery postponed. Run --deactivate or --recover explicitly.".into())
        }else{crate::taskbar::recover_owned_pending()};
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
struct Registration {
    action:String,
    id:i32,
    requested:Chord,
    effective:Option<Chord>,
    primary_error:Option<u32>,
    failure:Option<u32>,
}
fn try_register(hwnd:HWND,id:i32,chord:Chord)->Result<(),u32>{
    if protected(chord.mods,chord.vk){return Err(0)}
    unsafe{
        if RegisterHotKey(hwnd,id,chord.mods|MOD_NOREPEAT,chord.vk)!=0{Ok(())}
        else {Err(GetLastError())}
    }
}
/// Register all requested shortcuts before attempting any fallbacks. A
/// fallback never steals another configured chord, or overrides a native key
/// through keyboard hooks. Only explicit allowlisted defaults and error 1409.
fn register_plan(hwnd:HWND,cfg:&hoek_config::Config,bindings:&[hoek_config::Binding])->Vec<Registration>{
    let primary=bindings.iter().map(|b|Chord{mods:b.modifiers,vk:b.vk}).collect::<Vec<_>>();
    let mut occupied=primary.clone();
    let mut result=bindings.iter().enumerate().map(|(i,b)|{
        let id=i as i32+1;let requested=primary[i];
        match try_register(hwnd,id,requested){
            Ok(())=>Registration{action:b.action.clone(),id,requested,effective:Some(requested),primary_error:None,failure:None},
            Err(e)=>Registration{action:b.action.clone(),id,requested,effective:None,primary_error:Some(e),failure:Some(e)},
        }
    }).collect::<Vec<_>>();
    // All exact registrations are now resolved; don't let retries compete with
    // configured primaries, including an alternate action that didn't register.
    for (reg,binding) in result.iter_mut().zip(bindings) {
        let Some(error)=reg.primary_error else{continue};
        let Some(fb)=cfg.fallback_binding(binding) else{continue};
        let fallback=Chord{mods:fb.modifiers,vk:fb.vk};
        if !can_fallback(reg.requested,fallback,error,&occupied){continue}
        match try_register(hwnd,reg.id,fallback){
            Ok(())=>{reg.effective=Some(fallback);reg.failure=None;occupied.push(fallback);}
            Err(e)=>reg.failure=Some(e),
        }
    }
    result
}
fn describe(reg:&Registration)->String {
    let desired=reg.requested.label();
    match reg.effective{
        Some(chord) if chord==reg.requested=>format!("{}: {desired}",reg.action),
        Some(chord)=>format!("{}: {desired} unavailable (Win32 {}), using {}",reg.action,reg.primary_error.unwrap_or(0),chord.label()),
        None if reg.failure==Some(0)=>format!("{}: {desired} protected Windows security shortcut",reg.action),
        None=>format!("{}: {desired} unavailable (Win32 {}; fallback error {:?})",reg.action,reg.primary_error.unwrap_or(0),reg.failure),
    }
}
fn check_hotkeys(cfg:&hoek_config::Config,bindings:&[hoek_config::Binding])->Result<(),String>{
    println!("Probe OS-global registrations while Hoek is inactive; app-local shortcuts and actual Windows routing require live testing. No hooks or window changes.");
    let regs=register_plan(null_mut(),cfg,bindings);
    let mut unavailable=0;let mut fallback=0;
    for r in &regs{
        if let Some(chord)=r.effective{
            unsafe{UnregisterHotKey(null_mut(),r.id);}
            if chord!=r.requested{fallback+=1;}
        }else{unavailable+=1;}
        println!("{}",describe(r));
    }
    println!("{fallback} using fallback; {unavailable} unavailable.");
    if unavailable==0{Ok(())}else{Err(format!("{unavailable} global hotkeys unavailable"))}
}
impl Controller {
    fn hotkey_property(&mut self,name:&str,value:usize){
        let wide=os::wide(name);
        unsafe{
            if value!=0 && SetPropW(self.handle,wide.as_ptr(),value as HANDLE)!=0 {
                self.hotkey_props.push(wide);
            }
        }
    }
    fn publish_hotkeys(&mut self,regs:&[Registration]){
        let mut fallback_mask=0usize;let mut unavailable_mask=0usize;
        for r in regs{
            self.hotkey_property(&format!("Hoek.HotkeyRequested.{}",r.action),r.requested.pack());
            if let Some(chord)=r.effective{
                self.hotkey_property(&format!("Hoek.Hotkey.{}",r.action),chord.pack());
                if chord!=r.requested{fallback_mask|=diagnostic_bit(&r.action);}
            }else{unavailable_mask|=diagnostic_bit(&r.action);}
        }
        self.hotkey_property("Hoek.HotkeyFallbackMask",fallback_mask);
        self.hotkey_property("Hoek.HotkeyUnavailableMask",unavailable_mask);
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
    let mut keys=HashMap::new();
    let registrations=register_plan(control.handle,&cfg,&bindings);
    for reg in &registrations{
        if reg.effective.is_some(){
            control.keys.push(reg.id);keys.insert(reg.id,reg.action.clone());
        }
        if reg.effective!=Some(reg.requested){eprintln!("hoek-wm: {}",describe(reg));}
    }
    control.publish_hotkeys(&registrations);
    if !keys.values().any(|action|action=="quit") {
        return Err("The required quit hotkey could not be registered; no windows were touched".into());
    }
    let journal=crate::recovery::NativeJournal::open()?;
    if journal.has_pending(){return Err("Hoek found pending window recovery. Run hoek-wm.exe --recover before starting another session. No windows were changed.".into())}
    // The session singleton is already held and there are no unresolved window
    // claims. Restore any stale taskbar transaction before claiming geometry.
    // Close only a possible Hoek orphan when that transaction exists.
    if crate::taskbar::has_pending()? {
        close_component("HoekPanelWindow",&["hoek-panel.exe"],WM_CLOSE,2000)?;
        crate::taskbar::recover_pending()?;
    }
    control.listen()?;
    let panel_enabled=with_panel && cfg.panel.enabled;
    let replace_taskbar=panel_enabled && cfg.desktop.replace_taskbar;
    let taskbar_mode=cfg.desktop.taskbar_mode;
    let full_hide=replace_taskbar && taskbar_mode==hoek_config::TaskbarMode::Hide;
    if full_hide && unsafe{GetSystemMetrics(SM_CMONITORS)}!=1{
        return Err("Full taskbar replacement requires one monitor. Choose AutoHide for multi-monitor systems; nothing was hidden.".into())
    }
    EXPLORER_RESTART.store(unsafe{RegisterWindowMessageW(os::wide("TaskbarCreated").as_ptr())},Ordering::Release);
    let mut wallpaper=crate::wallpaper::SessionWallpaper::start(if with_panel{cfg.desktop.wallpaper.asset_name()}else{None})?;
    let mut mgr=Manager::new(cfg,path.clone(),journal);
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
    let mut previous_status=(usize::MAX,0,usize::MAX,0);
    let mut timer=false;let mut ack_armed=false;
    let mut safety_reason:Option<String>=None;
    control.hotkey_property("Hoek.TaskbarMode",if taskbar.full_hidden(){3}else if replace_taskbar{2}else{1});
    mgr.reconcile(true,true,None);
    publish_status(control.handle,ws,status,&mut published,&mut previous_status,&mgr);
    unsafe {
        let mut msg: MSG = zeroed();
        loop {
            // Bounded 140ms acknowledgements only while OS commands remain unconfirmed.
            // Steady state blocks in GetMessage: no persistent sampling timer.
            if !ack_armed && mgr.needs_ack() && DRAGGING.load(Ordering::Acquire) == 0 {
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
                if msg.message == QUIT {
                    break;
                }
                if msg.message == WM_HOTKEY {
                    if let Some(action) = keys.get(&(msg.wParam as i32)) {
                        if action == "quit" {
                            break;
                        }
                        mgr.action(action);
                        publish_status(control.handle,ws,status,&mut published,&mut previous_status,&mgr);
                    }
                    continue;
                }
                if msg.message == WM_TIMER && msg.wParam == 2 {
                    KillTimer(control.handle, 2);
                    ack_armed = false;
                    if DRAGGING.load(Ordering::Acquire) == 0 {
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
                    let drag = DRAG_END.swap(0, Ordering::AcqRel);
                    if flags != 0 && DRAGGING.load(Ordering::Acquire) == 0 {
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
