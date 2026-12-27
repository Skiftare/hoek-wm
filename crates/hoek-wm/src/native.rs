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
                for prop in ["Hoek.FocusedWindow","Hoek.ManagedCount","Hoek.WorkspaceCount"] {
                    RemovePropW(self.handle,os::wide(prop).as_ptr());
                }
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
fn publish_status(h:HWND,ws:u32,status:u32,previous_ws:&mut u8,previous:&mut (usize,usize,u8),mgr:&Manager){
    publish(h,ws,previous_ws,mgr.workspace());
    let (focused,count)=mgr.status();let workspaces=mgr.workspace_count();
    let next=(focused,count,workspaces);if *previous==next{return}
    unsafe{
        let focus_key=os::wide("Hoek.FocusedWindow");
        let ok=if focused==0{RemovePropW(h,focus_key.as_ptr());true}else{SetPropW(h,focus_key.as_ptr(),focused as HANDLE)!=0};
        let count_ok=SetPropW(h,os::wide("Hoek.ManagedCount").as_ptr(),(count+1) as HANDLE)!=0;
        let ws_ok=SetPropW(h,os::wide("Hoek.WorkspaceCount").as_ptr(),workspaces as usize as HANDLE)!=0;
        if ok && count_ok && ws_ok{
            *previous=next;if status!=0{PostMessageW(HWND_BROADCAST,status,0,0);}
        }
    }
}
/// A successful spawn is not proof of a functioning panel. Before changing
/// native taskbar settings, wait briefly for a genuine Hoek panel HWND.
fn wait_panel()->Result<(),String>{
    let until=std::time::Instant::now()+std::time::Duration::from_secs(3);
    while std::time::Instant::now()<until {
        let h=unsafe{FindWindowW(os::wide("HoekPanelWindow").as_ptr(),null())};
        if !h.is_null() && os::exe_name(os::pid(h as usize)).eq_ignore_ascii_case("hoek-panel.exe"){return Ok(())}
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    Err("Hoek panel did not start; Windows taskbar was left unchanged".into())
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
                if !h.is_null() && os::pid(h as usize) == self.0.id() {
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
        return Ok(None);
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
        if !expected.iter().any(|e| name.eq_ignore_ascii_case(e)) {
            return Err(format!("Unrecognized executable for {class}; not stopped"));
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
        let sent = os::exists(h as usize, pid) && PostMessageW(h, msg, 0, 0) != 0;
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
        let taskbar_result=crate::taskbar::recover_pending();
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
fn show_hotkey_conflicts(failures:Vec<String>){
    if failures.is_empty(){return}
    let text=format!("Some Hoek shortcuts are unavailable or reserved by Windows:\n{}\n\nNative Windows behavior is preserved for unavailable shortcuts. Edit Hoek config and run hoek-wm.exe --check-hotkeys to test alternatives.",failures.join("\n"));
    let _=std::thread::Builder::new().name("hoek-hotkey-diagnostic".into()).spawn(move||unsafe{
        MessageBoxW(null_mut(),os::wide(&text).as_ptr(),os::wide("Hoek — hotkeys").as_ptr(),MB_OK|MB_ICONWARNING);
    });
}
fn check_hotkeys(bindings: &[hoek_config::Binding]) -> Result<(), String> {
    println!("Probe of OS-global registrations; run while Hoek is inactive. This cannot detect app-local shortcuts such as AltGr/IDE bindings.");
    let mut failures = 0;
    for (i, b) in bindings.iter().enumerate() {
        let id = i as i32 + 1;
        if crate::hotkeys::protected(b.modifiers,b.vk){
            failures+=1;println!("PROTECTED {:<23} modifiers={:#x} vk={:#x}: native Windows security shortcut",b.action,b.modifiers,b.vk);continue;
        }
        unsafe {
            if RegisterHotKey(null_mut(), id, b.modifiers | MOD_NOREPEAT, b.vk) == 0 {
                failures += 1;
                println!(
                    "UNAVAILABLE {:<23} modifiers={:#x} vk={:#x}: {}",
                    b.action,
                    b.modifiers,
                    b.vk,
                    std::io::Error::last_os_error()
                );
            } else {
                UnregisterHotKey(null_mut(), id);
                println!(
                    "available   {:<23} modifiers={:#x} vk={:#x}",
                    b.action, b.modifiers, b.vk
                );
            }
        }
    }
    if failures == 0 {
        Ok(())
    } else {
        Err(format!("{failures} global hotkeys could not be registered"))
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
        return check_hotkeys(&bindings);
    }
    unsafe {
        if SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) == 0 {
            SetProcessDPIAware();
        }
    }
    let Some(mut control) = Controller::new()? else {
        return if with_panel {
            Ok(())
        } else {
            Err("already running (use --quit to stop)".into())
        };
    };
    let mut keys = HashMap::new();
    let mut conflicts=Vec::new();
    for (i, b) in bindings.iter().enumerate() {
        let id = i as i32 + 1;
        if crate::hotkeys::protected(b.modifiers,b.vk){
            if b.action=="quit"{return Err("Quit hotkey must not use a protected Windows shortcut".into())}
            conflicts.push(format!("{}: protected Windows security shortcut",b.action));continue;
        }
        if unsafe { RegisterHotKey(control.handle, id, b.modifiers | MOD_NOREPEAT, b.vk) } == 0 {
            let why = std::io::Error::last_os_error();
            if b.action == "quit" {
                return Err(format!(
                    "quit hotkey unavailable ({why}); no windows were touched"
                ));
            }
            eprintln!("hoek-wm: hotkey '{}' unavailable: {why}", b.action);
            conflicts.push(format!("{} (modifiers={:#x}, key={:#x}): {why}",b.action,b.modifiers,b.vk));
            if !with_panel && b.action=="terminal"{crate::terminal::registration_failed(&why.to_string());}
        } else {
            control.keys.push(id);
            keys.insert(id, b.action.clone());
        }
    }
    if !keys.values().any(|a| a == "quit") {
        return Err("a registered quit hotkey is required".into());
    }
    if with_panel{show_hotkey_conflicts(conflicts);}
    let journal=crate::recovery::NativeJournal::open()?;
    if journal.has_pending(){return Err("Hoek found pending window recovery. Run hoek-wm.exe --recover before starting another session. No windows were changed.".into())}
    control.listen()?;
    let panel_enabled=with_panel && cfg.panel.enabled;
    let replace_taskbar=panel_enabled && cfg.desktop.replace_taskbar;
    let mut wallpaper=crate::wallpaper::SessionWallpaper::start(if with_panel{cfg.desktop.wallpaper.asset_name()}else{None})?;
    let mut mgr=Manager::new(cfg,path.clone(),journal);
    mgr.capture_initial();
    let owned_panel=if panel_enabled{launch_panel(path.as_deref())?}else{None};
    if replace_taskbar{wait_panel()?;}
    let mut taskbar=crate::taskbar::SessionTaskbar::start(replace_taskbar)?;
    let ws=unsafe{RegisterWindowMessageW(os::wide("Hoek.WorkspaceChanged.v1").as_ptr())};
    let status=unsafe{RegisterWindowMessageW(os::wide("Hoek.StatusChanged.v1").as_ptr())};
    let mut published=0;
    let mut previous_status=(usize::MAX,usize::MAX,0);
    let mut timer=false;let mut ack_armed=false;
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
            let res = GetMessageW(&mut msg, null_mut(), 0, 0);
            if res == -1 {
                return Err(format!("GetMessageW: {}", std::io::Error::last_os_error()));
            }
            if res == 0 {
                break;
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
    let stopped_panel =
        close_component("HoekPanelWindow", &["hoek-panel.exe"], WM_CLOSE, 1000).is_ok();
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
        // The requesting --deactivate process reports this code to its caller.
        // Do not block GUI session shutdown with a modal dialog here.
        std::process::exit(3);
    }
    Ok(())
}
