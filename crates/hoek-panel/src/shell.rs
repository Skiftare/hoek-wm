// HWND callbacks can be re-entered by User32/Shell32. They only translate a
// native notification into a posted action. The message loop exclusively owns
// Panel; no mutable Rust reference is installed in window userdata.
use crate::{layout, quick_actions::{self, MenuAction, MenuEntry, WindowsPage}, render::Renderer};
#[path="monitor_native.rs"]
mod monitor_native;
#[path="multi_host.rs"]
mod multi_host;
use hoek_config::{Config, Edge};
use std::{
    io,
    mem::{size_of, zeroed},
    path::{Path, PathBuf},
    process::Command,
    ptr::{null, null_mut},
    sync::atomic::{AtomicU32, Ordering::Relaxed},
};
use winapi::{
    shared::{
        minwindef::{LPARAM, LRESULT, UINT, WPARAM},
        windef::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE,DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, HWND, POINT, RECT},
        winerror::ERROR_ALREADY_EXISTS,
    },
    um::{
        combaseapi::{CoInitializeEx, CoUninitialize},
        errhandlingapi::GetLastError,
        handleapi::CloseHandle,
        libloaderapi::GetModuleHandleW,
        minwinbase::SYSTEMTIME,
        objbase::COINIT_APARTMENTTHREADED,
        processthreadsapi::OpenProcess,
        shellapi::*,
        synchapi::{CreateMutexW,WaitForSingleObject},
        sysinfoapi::GetLocalTime,
        winbase::{GetSystemPowerStatus,QueryFullProcessImageNameW,SYSTEM_POWER_STATUS,WAIT_FAILED,WAIT_OBJECT_0,INFINITE},
        winnt::{HANDLE,PROCESS_QUERY_LIMITED_INFORMATION,SYNCHRONIZE},
        winuser::*,
    },
};
const CLASS: &str = "HoekPanelWindow";
const CONTROLLER: &str = "HoekControllerWindow";
const READY: &str = "Hoek.PanelReady";
const BOTTOM: &str = "Hoek.PanelBottom";
unsafe fn clear_readiness(hwnd: HWND) {
    RemovePropW(hwnd, wide(READY).as_ptr());
    RemovePropW(hwnd, wide(BOTTOM).as_ptr());
}
const APPBAR: u32 = WM_APP + 67;
const ACTION: u32 = WM_APP + 68;
const PAINT: usize = 1;
const ARRANGE: usize = 2;
const RESHELL: usize = 3;
const CHANGED: usize = 4;
const MENU: usize = 5;
const CLICK: usize = 6;
const TICK: usize = 7;
const FULL: usize = 8;
const WINDOW_ARRANGE: usize = 9;
const HOVER: usize = 10;
const LEAVE: usize = 11;
const PRESS: usize = 12;
static EXPLORER_RESTART: AtomicU32 = AtomicU32::new(0);
static WS_CHANGE: AtomicU32 = AtomicU32::new(0);
static STATUS_CHANGE: AtomicU32 = AtomicU32::new(0);
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}
pub fn report(s: &str) {
    unsafe {
        MessageBoxW(
            null_mut(),
            wide(s).as_ptr(),
            wide("Hoek panel").as_ptr(),
            MB_OK | MB_ICONERROR,
        );
    }
}
fn last() -> String {
    io::Error::last_os_error().to_string()
}
/// Render the one shared fixed native menu; return no partial menu on error.
unsafe fn make_context_menu(allow_exit: bool, multi: bool) -> Result<winapi::shared::windef::HMENU, String> {
    let menu = CreatePopupMenu();
    if menu.is_null() {
        return Err(format!("Could not open Hoek menu: {}", last()));
    }
    for entry in quick_actions::entries(allow_exit) {
        let added = match entry {
            MenuEntry::Item(action) => AppendMenuW(menu, MF_STRING, action.command() as usize,
                wide(action.label(multi)).as_ptr()),
            MenuEntry::Separator => AppendMenuW(menu, MF_SEPARATOR, 0, null()),
        };
        if added == 0 {
            let error = last();
            DestroyMenu(menu);
            return Err(format!("Could not populate Hoek menu: {error}"));
        }
    }
    Ok(menu)
}

/// Only accepts a typed, fixed Settings page selected in our native popup.
/// ShellExecuteExW uses the documented Windows-owned ms-settings protocol;
/// no shell process, cli arguments, arbitrary URI, registry or policy edit.
/// Existing panel hosts already initialize COM on this STA thread.
unsafe fn open_windows_settings(owner: HWND, page: WindowsPage) -> Result<(), String> {
    if IsWindow(owner) == 0 || hwnd_pid(owner) != std::process::id() {
        return Err("The Hoek panel no longer owns the menu window.".into());
    }
    let uri = wide(page.uri());
    let verb = wide("open");
    let mut launch: SHELLEXECUTEINFOW = zeroed();
    launch.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
    launch.fMask = SEE_MASK_FLAG_NO_UI;
    launch.hwnd = owner;
    launch.lpVerb = verb.as_ptr();
    launch.lpFile = uri.as_ptr();
    launch.nShow = SW_SHOWNORMAL;
    // No lpParameters, lpDirectory, runas, process handle or fallback command.
    if ShellExecuteExW(&mut launch) == 0 {
        let error = last();
        return Err(format!("Windows could not open {} settings: {error}. Open Settings manually.", page.name()));
    }
    // Success means the shell accepted the request, not that a particular
    // Settings page is visible or a policy/device feature is available.
    Ok(())
}

unsafe fn bar(hwnd: HWND) -> APPBARDATA {
    let mut b: APPBARDATA = zeroed();
    b.cbSize = size_of::<APPBARDATA>() as u32;
    b.hWnd = hwnd;
    b
}
unsafe fn post(hwnd: HWND, event: usize, arg: isize) -> LRESULT {
    PostMessageW(hwnd, ACTION, event, arg);
    0
}
unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: UINT, w: WPARAM, l: LPARAM) -> LRESULT {
    if msg >= 0xC000 && msg == EXPLORER_RESTART.load(Relaxed) {
        return post(hwnd, RESHELL, 0);
    }
    if msg >= 0xC000 && (msg == WS_CHANGE.load(Relaxed) || msg == STATUS_CHANGE.load(Relaxed)) {
        return post(hwnd, PAINT, 0);
    }
    match msg {
        WM_MOUSEACTIVATE => MA_NOACTIVATE as isize,
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            let mut ps = zeroed();
            BeginPaint(hwnd, &mut ps);
            EndPaint(hwnd, &ps);
            post(hwnd, PAINT, 0)
        }
        WM_MOUSEMOVE => post(hwnd, HOVER, l),
        WM_MOUSELEAVE => post(hwnd, LEAVE, 0),
        WM_LBUTTONDOWN => post(hwnd, PRESS, l),
        WM_LBUTTONUP => post(hwnd, CLICK, l),
        WM_RBUTTONUP => post(hwnd, MENU, 0),
        WM_DISPLAYCHANGE | WM_DPICHANGED | WM_SETTINGCHANGE => post(hwnd, ARRANGE, 0),
        WM_TIMECHANGE | WM_POWERBROADCAST => {
            post(hwnd, TICK, 0);
            1
        }
        WM_TIMER if w == 1 => post(hwnd, TICK, 0),
        WM_ACTIVATE => {
            let mut b = bar(hwnd);
            b.lParam = (w & 0xFFFF != WA_INACTIVE as usize) as isize;
            SHAppBarMessage(ABM_ACTIVATE, &mut b);
            0
        }
        WM_WINDOWPOSCHANGED => {
            post(hwnd, CHANGED, 0);
            DefWindowProcW(hwnd, msg, w, l)
        }
        WM_SIZE | WM_THEMECHANGED => post(hwnd, PAINT, 0),
        APPBAR => match w as u32 {
            ABN_POSCHANGED => post(hwnd, ARRANGE, 0),
            ABN_FULLSCREENAPP => post(hwnd, FULL, l),
            ABN_WINDOWARRANGE => post(hwnd, WINDOW_ARRANGE, l),
            _ => 0,
        },
        WM_DESTROY => {
            clear_readiness(hwnd);
            KillTimer(hwnd, 1);
            SHAppBarMessage(ABM_REMOVE, &mut bar(hwnd));
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, w, l),
    }
}
struct Sta;
impl Drop for Sta {
    fn drop(&mut self) {
        unsafe { CoUninitialize() }
    }
}
struct Mutex(winapi::um::winnt::HANDLE);
impl Drop for Mutex {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}
struct Window(HWND);
impl Drop for Window {
    fn drop(&mut self) {
        unsafe {
            if IsWindow(self.0) != 0 {
                DestroyWindow(self.0);
            }
        }
    }
}
fn app_window(class: &str) -> HWND {
    unsafe { FindWindowW(wide(class).as_ptr(), null()) }
}
// Keep a real process handle rather than relying on a recycled HWND/PID.
// This handle is waited on together with UI messages; no additional timer.
struct Peer {
    hwnd:HWND,
    pid:u32,
    process:HANDLE,
}
impl Drop for Peer {
    fn drop(&mut self) {unsafe {CloseHandle(self.process);}}
}
unsafe fn hwnd_pid(hwnd:HWND)->u32 {
    let mut pid=0u32;
    GetWindowThreadProcessId(hwnd,&mut pid);
    pid
}
impl Peer {
    unsafe fn open(hwnd:HWND,expected:&[&str])->Option<Self> {
        if hwnd.is_null() || IsWindow(hwnd)==0{return None;}
        let pid=hwnd_pid(hwnd);
        if pid==0{return None;}
        let process=OpenProcess(SYNCHRONIZE|PROCESS_QUERY_LIMITED_INFORMATION,0,pid);
        if process.is_null(){return None;}
        let peer=Self{hwnd,pid,process};
        let mut path=vec![0u16;32768];
        let mut len=path.len() as u32;
        if QueryFullProcessImageNameW(process,0,path.as_mut_ptr(),&mut len)==0{return None;}
        path.truncate(len as usize);
        let path=PathBuf::from(String::from_utf16_lossy(&path));
        let current=std::env::current_exe().ok()?;
        let same_install=path.parent()?.to_string_lossy().eq_ignore_ascii_case(&current.parent()?.to_string_lossy());
        let name=path.file_name()?.to_str()?;
        if same_install && expected.iter().any(|e|name.eq_ignore_ascii_case(e)) && peer.live_window() {
            Some(peer)
        } else {None}
    }
    unsafe fn live_window(&self)->bool {
        IsWindow(self.hwnd)!=0 && hwnd_pid(self.hwnd)==self.pid &&
            WaitForSingleObject(self.process,0)==winapi::shared::winerror::WAIT_TIMEOUT
    }
}
pub fn run() -> Result<(), String> {
    let mut args = std::env::args_os().skip(1);
    let mut path = None;
    let mut stop = false;
    while let Some(a) = args.next() {
        if a == "--config" {
            path = Some(PathBuf::from(args.next().ok_or("--config needs a path")?));
        } else if a == "--stop" {
            stop = true;
        } else if a == "--help" || a == "-h" {
            unsafe {
                MessageBoxW(null_mut(),wide("hoek-panel.exe [--config FILE]\nhoek-panel.exe --stop\nClick Deactivate Hoek to restore the normal desktop. Right-click for Exit panel only.").as_ptr(),wide("Hoek panel").as_ptr(),MB_OK);
            }
            return Ok(());
        } else {
            return Err(format!("Unknown option: {}", a.to_string_lossy()));
        }
    }
    if stop {
        let hwnd = app_window(CLASS);
        if !hwnd.is_null() {
            let peer=unsafe{Peer::open(hwnd,&["hoek-panel.exe"])}
                .ok_or("Cannot verify the running panel executable. Nothing was closed.")?;
            if !unsafe{peer.live_window()} || unsafe{PostMessageW(hwnd,WM_CLOSE,0,0)}==0 {
                return Err("The verified Hoek panel could not be closed.".into());
            }
        }
        return Ok(());
    }
    let mut cfg = hoek_config::load(path.as_deref()).map_err(|e| e.to_string())?;
    if !cfg.panel.enabled {
        return Ok(());
    }
    // Fail closed on initialized/unknown maintenance artifacts until the
    // future session lease adapter is wired. Stop/help/disabled no-op remains
    // available; neither primary nor multi-host AppBars are created first.
    hoek_maintenance::check_activation()?;
    unsafe {
        // Keep a non-owning named mutex handle alive to prevent duplicate reservations.
        let handle = CreateMutexW(
            null_mut(),
            0,
            wide("Local\\Hoek.Panel.Singleton.v1").as_ptr(),
        );
        let err = GetLastError();
        if handle.is_null() {
            return Err(last());
        }
        let _singleton = Mutex(handle);
        if err == ERROR_ALREADY_EXISTS {
            return Ok(());
        }
        if SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2).is_null() &&
            SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE).is_null() {
            SetProcessDPIAware();
        }
        // Phase A: explicit monitor preferences use the event-driven keep-native
        // host, including disconnected rules for future hotplug. Plain primary
        // defaults retain the 0.1.x ABI.
        let prefs=cfg.panel.monitor_prefs();
        if prefs.scope==hoek_config::PanelScope::All || !prefs.monitors.is_empty() {
            let topology=monitor_native::snapshot(&cfg,&prefs,GetModuleHandleW(null()))?;
            let extra=topology.monitors().any(|m|!m.primary &&
                matches!(m.policy,crate::monitor_model::PanelPolicy::Enabled{..}));
            if prefs.scope==hoek_config::PanelScope::All || extra || !cfg.desktop.replace_taskbar {
                if cfg.desktop.replace_taskbar {
                    return Err("Phase A multi-monitor panels require native Windows taskbars to stay unchanged.".into());
                }
                return multi_host::run(cfg,path,prefs,topology,_singleton);
            }
            // Primary-only effective rules preserve the legacy primary panel
            // and its single-panel replacement readiness semantics.
            let primary=topology.monitors().find(|m|m.primary).ok_or("Missing primary display.")?;
            match primary.policy {
                crate::monitor_model::PanelPolicy::Disabled=>{
                    if cfg.desktop.replace_taskbar{return Err("Resolved primary panel is disabled.".into());}
                    return Ok(());
                }
                crate::monitor_model::PanelPolicy::Enabled{edge,height_dip}=>{
                    cfg.panel.edge=match edge{crate::monitor_model::Edge::Top=>Edge::Top,
                        crate::monitor_model::Edge::Bottom=>Edge::Bottom};
                    cfg.panel.height_px=height_dip;
                    if cfg.desktop.replace_taskbar && cfg.panel.edge!=Edge::Bottom {
                        return Err("Resolved primary panel must be enabled at the bottom for replacement.".into());
                    }
                }
            }
        }
        let hr = CoInitializeEx(null_mut(), COINIT_APARTMENTTHREADED);
        if hr < 0 {
            return Err(format!("COM startup: 0x{:08X}", hr as u32));
        }
        let _sta = Sta;
        let mut renderer = Renderer::new()
            .map_err(|hr| format!("Direct2D / DirectWrite startup: 0x{:08X}", hr as u32))?;
        let instance = GetModuleHandleW(null());
        let class = wide(CLASS);
        let mut wc: WNDCLASSW = zeroed();
        wc.hInstance = instance;
        wc.lpszClassName = class.as_ptr();
        wc.lpfnWndProc = Some(wnd_proc);
        wc.hCursor = LoadCursorW(null_mut(), IDC_ARROW);
        if RegisterClassW(&wc) == 0 {
            return Err(last());
        }
        EXPLORER_RESTART.store(
            RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()),
            Relaxed,
        );
        WS_CHANGE.store(
            RegisterWindowMessageW(wide("Hoek.WorkspaceChanged.v1").as_ptr()),
            Relaxed,
        );
        STATUS_CHANGE.store(
            RegisterWindowMessageW(wide("Hoek.StatusChanged.v1").as_ptr()),
            Relaxed,
        );
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class.as_ptr(),
            wide("Hoek panel").as_ptr(),
            WS_POPUP,
            0,
            0,
            2,
            2,
            null_mut(),
            null_mut(),
            instance,
            null_mut(),
        );
        if hwnd.is_null() {
            return Err(last());
        }
        let _window = Window(hwnd);
        let mut panel = Panel {
            hwnd,
            cfg,
            path,
            registered:false,
            last_query:None,
            last_rect: None,
            last_monitor:None,
            last_dpi:None,
            fullscreen: false,
            hot: layout::Hot::None,
            pressed: layout::Hot::None,
            tracking: false,
            controller:None,
            hidden_for_arrange:false,
        };
        panel.register()?;
        panel.position()?;
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        panel.paint_and_ready(&mut renderer)?;
        panel.clock_timer()?;
        loop {
            // Wait for either messages or a real attached daemon process exit.
            // A standalone panel waits only for UI messages and the clock.
            let (count,handles)=match panel.controller.as_ref() {
                Some(peer)=>(1,&peer.process as *const HANDLE),
                None=>(0,null()),
            };
            let ready=MsgWaitForMultipleObjectsEx(count,handles,INFINITE,QS_ALLINPUT,MWMO_INPUTAVAILABLE);
            if ready==WAIT_FAILED{return Err(last());}
            if count!=0 && ready==WAIT_OBJECT_0 {
                // The verified sibling daemon handle is signaled. Release our
                // reservation and singleton before asking native recovery to
                // acquire the old manager's singleton and check its journal.
                // No recovery on ordinary WM_CLOSE, and no UI polling.
                drop(panel);
                drop(_window);
                drop(renderer);
                drop(_singleton);
                return recover_taskbar_if_orphan();
            }
            let mut msg:MSG=zeroed();
            if PeekMessageW(&mut msg,null_mut(),0,0,PM_REMOVE)==0 {continue;}
            if msg.message==WM_QUIT {return Ok(());}

            // WM_DESTROY posts WM_QUIT, which may sit behind queued actions.
            // Never send a new reservation or render against a dead HWND.
            if IsWindow(hwnd) == 0 {
                return Ok(());
            }
            if msg.hwnd == hwnd && msg.message == ACTION {
                match msg.wParam {
                    PAINT => {
                        if !panel.hidden_for_arrange {panel.paint(&mut renderer)?;}
                    }
                    ARRANGE => {
                        clear_readiness(hwnd);
                        panel.position()?;
                        if !panel.hidden_for_arrange {panel.paint_and_ready(&mut renderer)?;}
                    }
                    RESHELL => {
                        clear_readiness(hwnd);
                        panel.register()?;
                        panel.position()?;
                        if !panel.hidden_for_arrange {panel.paint_and_ready(&mut renderer)?;}
                    }
                    CHANGED => {
                        SHAppBarMessage(ABM_WINDOWPOSCHANGED, &mut bar(hwnd));
                    }
                    TICK => {
                        panel.clock_timer()?;
                        InvalidateRect(hwnd, null(), 0);
                    }
                    HOVER => {
                        if !panel.tracking {
                            let mut track: TRACKMOUSEEVENT = zeroed();
                            track.cbSize = size_of::<TRACKMOUSEEVENT>() as u32;
                            track.dwFlags = TME_LEAVE;
                            track.hwndTrack = hwnd;
                            panel.tracking = TrackMouseEvent(&mut track) != 0;
                        }
                        let next = panel.action_at(msg.lParam);
                        if panel.hot != next {
                            panel.hot = next;
                            InvalidateRect(hwnd, null(), 0);
                        }
                    }
                    LEAVE => {
                        panel.tracking = false;
                        panel.pressed = layout::Hot::None;
                        if panel.hot != layout::Hot::None {
                            panel.hot = layout::Hot::None;
                            InvalidateRect(hwnd, null(), 0);
                        }
                    }
                    PRESS => panel.pressed = panel.action_at(msg.lParam),
                    CLICK => {
                        let released = panel.action_at(msg.lParam);
                        let pressed = std::mem::replace(&mut panel.pressed, layout::Hot::None);
                        if pressed == released {
                            match released {
                                layout::Hot::Deactivate => {
                                    if let Err(e) = deactivate() {
                                        report(&e);
                                    }
                                }
                                layout::Hot::Apps => {
                                    if let Err(e) = launch(panel.path.as_deref()) {
                                        report(&e);
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                    FULL => {
                        panel.fullscreen = msg.lParam != 0;
                        SetWindowPos(
                            hwnd,
                            if panel.fullscreen {
                                HWND_BOTTOM
                            } else {
                                HWND_TOPMOST
                            },
                            0,
                            0,
                            0,
                            0,
                            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                        );
                    }
                    WINDOW_ARRANGE => {
                        panel.hidden_for_arrange=msg.lParam!=0;
                        if panel.hidden_for_arrange {
                            clear_readiness(hwnd);
                            ShowWindow(hwnd,SW_HIDE);
                        } else {
                            ShowWindow(hwnd,SW_SHOWNOACTIVATE);
                            panel.paint_and_ready(&mut renderer)?;
                        }
                    }
                    MENU => panel.context_menu(),
                    _ => {}
                }
            } else {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
}
fn launch(path: Option<&Path>) -> Result<(), String> { launch_palette(path,false) }
fn launch_palette(path:Option<&Path>,hub:bool)->Result<(),String> {
    let target = std::env::current_exe()
        .map_err(|e| e.to_string())?
        .with_file_name("hoek-launcher.exe");
    let mut cmd = Command::new(&target);
    if hub { cmd.arg("--hub"); }
    if let Some(p) = path {
        cmd.arg("--config").arg(p);
    }
    let child = cmd
        .spawn()
        .map_err(|e| format!("Cannot open {}: {}", target.display(), e))?;
    // The launcher follows the user's click. Grant only its PID permission, not ASFW_ANY.
    // OS focus rules can still deny this request; the launcher remains usable by clicking.
    unsafe {
        AllowSetForegroundWindow(child.id());
    }
    Ok(())
}
/// Delegate cleanup to the session controller; never close applications or
/// remove AppBar reservation on its behalf. The UI remains responsive.
fn deactivate() -> Result<(), String> {
    let target = std::env::current_exe()
        .map_err(|e| e.to_string())?
        .with_file_name("hoek-session.exe");
    Command::new(&target).arg("--deactivate").spawn().map(|_|())
        .map_err(|e|format!("Cannot deactivate Hoek: {}: {}. If necessary use the Windows Start menu shortcut to deactivate.",target.display(),e))
}
/// One guarded same-install taskbar-only recovery, after the AppBar is gone.
/// The native command owns the singleton/journal check and reports failures.
fn recover_taskbar_if_orphan() -> Result<(), String> {
    let target = std::env::current_exe()
        .map_err(|e| e.to_string())?
        .with_file_name("hoek-session.exe");
    Command::new(&target)
        .arg("--recover-taskbar-if-orphan")
        .spawn()
        .map(|_| ())
        .map_err(|e| format!(
            "Hoek stopped because its controller closed. Could not launch native taskbar recovery: {}: {}. Use Hoek's Recover command if the native taskbar is missing.",
            target.display(), e
        ))
}
fn tuple_rect(r:RECT)->(i32,i32,i32,i32){(r.left,r.top,r.right,r.bottom)}
unsafe fn primary_monitor_info()->Result<(u64,MONITORINFO),String>{
    let monitor=MonitorFromPoint(POINT{x:0,y:0},MONITOR_DEFAULTTOPRIMARY);
    let mut info:MONITORINFO=zeroed();
    info.cbSize=size_of::<MONITORINFO>() as u32;
    if monitor.is_null()||GetMonitorInfoW(monitor,&mut info)==0
        ||info.dwFlags&MONITORINFOF_PRIMARY==0 {
        return Err("The current primary display could not be verified.".into());
    }
    let bounds=tuple_rect(info.rcMonitor);
    if !layout::inside_monitor(tuple_rect(info.rcWork),bounds){
        return Err("Windows returned an invalid primary display work area.".into());
    }
    Ok((monitor as usize as u64,info))
}

// TrackPopupMenu runs its own modal loop, temporarily bypassing the
// primary MsgWaitForMultipleObjectsEx. As in the multi-panel host, cancel
// only our own menu if the verified controller process exits.
#[link(name="kernel32")]
extern "system" {
    #[link_name="UnregisterWaitEx"]
    fn unregister_primary_menu_wait(wait:HANDLE,completion:HANDLE)->i32;
}
unsafe fn owned_primary_menu(hwnd:HWND)->bool{
    if hwnd.is_null()||IsWindow(hwnd)==0||hwnd_pid(hwnd)!=std::process::id(){return false;}
    let mut name=[0u16;64];
    let len=GetClassNameW(hwnd,name.as_mut_ptr(),name.len() as i32);
    len>0&&String::from_utf16_lossy(&name[..len as usize])==CLASS
}
unsafe extern "system" fn cancel_primary_menu(context:*mut winapi::ctypes::c_void,_timed_out:u8){
    let hwnd=context as HWND;
    if owned_primary_menu(hwnd){PostMessageW(hwnd,WM_CANCELMODE,0,0);}
}
struct PrimaryMenuWait(HANDLE);
impl Drop for PrimaryMenuWait{
    fn drop(&mut self){
        unsafe{unregister_primary_menu_wait(self.0,winapi::um::handleapi::INVALID_HANDLE_VALUE);}
    }
}
unsafe fn primary_menu_wait(peer:&Peer,hwnd:HWND)->Option<PrimaryMenuWait>{
    if !owned_primary_menu(hwnd)||WaitForSingleObject(peer.process,0)==WAIT_OBJECT_0{return None;}
    let mut wait:HANDLE=null_mut();
    let result=winapi::um::winbase::RegisterWaitForSingleObject(&mut wait,peer.process,
        Some(cancel_primary_menu),hwnd as *mut winapi::ctypes::c_void,INFINITE,winapi::um::winnt::WT_EXECUTEONLYONCE);
    if result!=0&&!wait.is_null(){Some(PrimaryMenuWait(wait))}else{None}
}

struct Panel {
    hwnd: HWND,
    cfg: Config,
    path: Option<PathBuf>,
    registered:bool,
    last_query:Option<(i32,i32,i32,i32)>,
    last_rect: Option<(i32, i32, i32, i32)>,
    last_monitor:Option<u64>,
    last_dpi:Option<u32>,
    fullscreen: bool,
    hot: layout::Hot,
    pressed: layout::Hot,
    tracking: bool,
    controller:Option<Peer>,
    hidden_for_arrange:bool,
}
impl Drop for Panel{
    fn drop(&mut self){
        unsafe{if IsWindow(self.hwnd)!=0{self.unregister();}}
    }
}
impl Panel {
    unsafe fn action_at(&self, param: isize) -> layout::Hot {
        let (w, h, d) = self.dimensions();
        let x = (param as u16 as i16) as f32 * 96. / d as f32;
        let y = ((param as u32 >> 16) as u16 as i16) as f32 * 96. / d as f32;
        layout::action_at(w as f32 * 96. / d as f32, h as f32 * 96. / d as f32, x, y)
    }
    unsafe fn unregister(&mut self){
        clear_readiness(self.hwnd);
        if self.registered{SHAppBarMessage(ABM_REMOVE,&mut bar(self.hwnd));}
        self.registered=false;
        self.last_query=None;self.last_rect=None;self.last_monitor=None;self.last_dpi=None;
    }
    unsafe fn register(&mut self) -> Result<(), String> {
        // Explorer restart/reanchor may invalidate a previous registration.
        // Remove only our AppBar and reset cached evidence before retrying,
        // never leave a duplicate reservation. Same bounded retry as the
        // multi-host, no timer or repeated attempts.
        self.unregister();
        let mut b=bar(self.hwnd);b.uCallbackMessage=APPBAR;
        if SHAppBarMessage(ABM_NEW,&mut b)==0&&SHAppBarMessage(ABM_NEW,&mut b)==0{
            return Err("Explorer rejected AppBar registration. No work area was reserved.".into());
        }
        self.registered=true;Ok(())
    }
    unsafe fn dimensions(&self) -> (u32, u32, u32) {
        let mut rc: RECT = zeroed();
        GetClientRect(self.hwnd, &mut rc);
        (
            (rc.right - rc.left).max(0) as u32,
            (rc.bottom - rc.top).max(0) as u32,
            self.dpi(),
        )
    }
    unsafe fn dpi(&self) -> u32 {
        let n = GetDpiForWindow(self.hwnd);
        if n == 0 {
            96
        } else {
            n
        }
    }
    unsafe fn primary_reservation_verified(&self)->Result<bool,String>{
        let (Some(expected),Some(expected_output),Some(expected_dpi))=
            (self.last_rect,self.last_monitor,self.last_dpi) else{return Ok(false);};
        if !self.registered||!owned_primary_menu(self.hwnd){return Ok(false);}
        let (current_output,info)=primary_monitor_info()?;
        let mut actual:RECT=zeroed();
        if GetWindowRect(self.hwnd,&mut actual)==0{return Ok(false);}
        let dpi=GetDpiForWindow(self.hwnd);
        let same_monitor=expected_output==current_output&&monitor_native::monitor_of(self.hwnd)==current_output;
        Ok(layout::reservation_verified(tuple_rect(info.rcMonitor),tuple_rect(info.rcWork),
            expected,tuple_rect(actual),self.cfg.panel.edge==Edge::Bottom,same_monitor,expected_dpi,dpi))
    }
    unsafe fn position(&mut self) -> Result<(), String> {
        if !self.registered||!owned_primary_menu(self.hwnd){
            return Err("Primary Hoek AppBar is not registered.".into());
        }
        let (output,mut info)=primary_monitor_info()?;
        let mut show_after_move=false;
        if monitor_native::monitor_of(self.hwnd)!=output{
            // The primary display may change during docking/hotplug. The
            // old HWND's DPI is not evidence of the intended display DPI.
            // Reanchor only our own hidden small HWND before requesting an
            // edge, discard readiness and the previous reservation.
            show_after_move=IsWindowVisible(self.hwnd)!=0&&!self.hidden_for_arrange;
            ShowWindow(self.hwnd,SW_HIDE);
            self.unregister();
            if SetWindowPos(self.hwnd,null_mut(),info.rcMonitor.left,info.rcMonitor.top,1,1,
                SWP_NOZORDER|SWP_NOACTIVATE)==0{
                return Err(last());
            }
            if monitor_native::monitor_of(self.hwnd)!=output{
                return Err("Primary Hoek panel did not reach the intended display.".into());
            }
            self.register()?;
            let (after,fresh)=primary_monitor_info()?;
            if after!=output{return Err("Primary display changed during AppBar reanchor.".into());}
            info=fresh;
        }
        let dpi=GetDpiForWindow(self.hwnd);
        if !(48..=768).contains(&dpi)||monitor_native::monitor_of(self.hwnd)!=output{
            return Err("Could not verify the primary panel display/DPI.".into());
        }
        let mut b=bar(self.hwnd);b.rc=info.rcMonitor;
        let height=((u32::from(self.cfg.panel.height_px)*dpi+48)/96).max(1) as i32;
        let bottom=self.cfg.panel.edge==Edge::Bottom;
        b.uEdge=if bottom{ABE_BOTTOM}else{ABE_TOP};
        if bottom{b.rc.top=b.rc.bottom.checked_sub(height).ok_or("Panel height overflow.")?;}
        else{b.rc.bottom=b.rc.top.checked_add(height).ok_or("Panel height overflow.")?;}
        if SHAppBarMessage(ABM_QUERYPOS,&mut b)==0{return Err("Explorer rejected panel bounds.".into());}
        // Explorer can adjust every edge; reapply only our thickness.
        if bottom{b.rc.top=b.rc.bottom.checked_sub(height).ok_or("Panel height overflow.")?;}
        else{b.rc.bottom=b.rc.top.checked_add(height).ok_or("Panel height overflow.")?;}
        let proposed=tuple_rect(b.rc);
        let monitor_bounds=tuple_rect(info.rcMonitor);
        if !layout::inside_monitor(proposed,monitor_bounds){
            return Err("No room is available for the panel on the chosen monitor.".into());
        }
        // Query equality alone is insufficient: actual HWND, DPI, output
        // and fresh rcWork must agree with the committed reservation.
        if self.last_query==Some(proposed)&&self.primary_reservation_verified()?{
            return Ok(());
        }
        clear_readiness(self.hwnd);
        if SHAppBarMessage(ABM_SETPOS,&mut b)==0{return Err("Explorer rejected panel reservation.".into());}
        let r=b.rc;let committed=tuple_rect(r);
        if !layout::inside_monitor(committed,monitor_bounds){
            return Err("Explorer returned invalid panel bounds.".into());
        }
        let width=r.right.checked_sub(r.left).ok_or("Panel width overflow.")?;
        let height=r.bottom.checked_sub(r.top).ok_or("Panel height overflow.")?;
        if SetWindowPos(self.hwnd,if self.fullscreen{HWND_BOTTOM}else{HWND_TOPMOST},
            r.left,r.top,width,height,SWP_NOACTIVATE)==0{return Err(last());}
        let mut actual:RECT=zeroed();
        if GetWindowRect(self.hwnd,&mut actual)==0||tuple_rect(actual)!=committed
            ||monitor_native::monitor_of(self.hwnd)!=output||GetDpiForWindow(self.hwnd)!=dpi{
            return Err("Primary Hoek panel did not land on the verified display rectangle.".into());
        }
        self.last_query=Some(proposed);self.last_rect=Some(committed);
        self.last_monitor=Some(output);self.last_dpi=Some(dpi);
        if show_after_move{ShowWindow(self.hwnd,SW_SHOWNOACTIVATE);}
        Ok(())
    }
    unsafe fn clock_timer(&self) -> Result<(), String> {
        let mut now: SYSTEMTIME = zeroed();
        GetLocalTime(&mut now);
        let delay = layout::until_minute(now.wSecond, now.wMilliseconds);
        if SetTimer(self.hwnd, 1, delay, None) == 0 {
            return Err(last());
        }
        Ok(())
    }
    unsafe fn paint_and_ready(&mut self,renderer:&mut Renderer)->Result<(),String> {
        if IsWindowVisible(self.hwnd)==0 {return Err("Hoek panel is not visible.".into());}
        let (w,h,_)=self.dimensions();
        if w==0 || h==0 {return Err("Hoek panel has no drawable area.".into());}
        // Shell may settle the work area on visibility; allow one bounded
        // delay, like the multi-host. Never claim Ready when the HWND or
        // actual reservation is absent or displaced.
        if !self.primary_reservation_verified()?{
            std::thread::sleep(std::time::Duration::from_millis(12));
            if !self.primary_reservation_verified()?{
                clear_readiness(self.hwnd);
                return Err("Windows did not verify the primary Hoek AppBar reservation; releasing panel.".into());
            }
        }
        self.paint(renderer)?;
        if !self.primary_reservation_verified()?{
            clear_readiness(self.hwnd);
            return Err("Primary Hoek AppBar changed during its first paint; releasing panel.".into());
        }
        // Publish the edge before Ready; a taskbar replacement must never
        // accept a ready top-edge panel.
        if self.cfg.panel.edge == Edge::Bottom {
            if SetPropW(self.hwnd,wide(BOTTOM).as_ptr(),1usize as HANDLE)==0 {
                clear_readiness(self.hwnd);
                return Err("Could not publish panel edge.".into());
            }
        } else {
            RemovePropW(self.hwnd,wide(BOTTOM).as_ptr());
        }
        if SetPropW(self.hwnd,wide(READY).as_ptr(),1usize as HANDLE)==0 {
            clear_readiness(self.hwnd);
            return Err("Could not register panel readiness.".into());
        }
        Ok(())
    }
    unsafe fn paint(&mut self, renderer: &mut Renderer) -> Result<(), String> {
        let (w, h, d) = self.dimensions();
        let mut now: SYSTEMTIME = zeroed();
        GetLocalTime(&mut now);
        let clock = format!("{:02}:{:02}", now.wHour, now.wMinute);
        let date = format!("{:04}-{:02}-{:02}", now.wYear, now.wMonth, now.wDay);
        let mut power: SYSTEM_POWER_STATUS = zeroed();
        let power_ok=GetSystemPowerStatus(&mut power)!=0;
        let battery = if power_ok
            && power.BatteryFlag != 255
            && power.BatteryFlag & 128 == 0
            && power.BatteryLifePercent <= 100
        {
            Some(format!("BAT  {}%", power.BatteryLifePercent))
        } else {
            None
        };
        if self.controller.is_none() {
            self.controller=Peer::open(app_window(CONTROLLER),&["hoek-wm.exe","hoek-session.exe"]);
        }
        let wm=self.controller.as_ref().filter(|peer|peer.live_window())
            .map_or(null_mut(),|peer|peer.hwnd);
        let (workspace,managed_count)=if wm.is_null(){(layout::WorkspaceView::Unknown,None)}else{
            // Only the native desktop backend publishes a real catalog.
            // A missing backend, older high-water slots or partial native
            // snapshot is never interpreted as a native desktop catalogue.
            let backend=GetPropW(wm,wide("Hoek.DesktopBackend").as_ptr()) as usize;
            let active=GetPropW(wm,wide("Hoek.ActiveWorkspace").as_ptr()) as usize;
            let count=GetPropW(wm,wide("Hoek.WorkspaceCount").as_ptr()) as usize;
            (layout::WorkspaceView::from_ipc(backend,active,count),
                layout::managed_count(GetPropW(wm,wide("Hoek.ManagedCount").as_ptr()) as usize))
        };
        let focused_title=if wm.is_null(){None}else{
            let key=wide("Hoek.FocusedWindow");
            let pid_key=wide("Hoek.FocusedPid");
            let managed=GetPropW(wm,key.as_ptr()) as HWND;
            let pid=GetPropW(wm,pid_key.as_ptr()) as usize;
            // Accept only the live foreground HWND published by our WM, also
            // corroborated by the manager's recorded process ID.
            if !managed.is_null() && IsWindow(managed)!=0 && managed==GetForegroundWindow() &&
                layout::matches_focused_pid(pid,hwnd_pid(managed)) {
                let mut title=[0u16;257];
                let copied=GetWindowTextW(managed,title.as_mut_ptr(),title.len() as i32);
                // Recheck identity after reading caption in case of focus change
                // or an HWND value recycling to another process mid-read.
                if copied>0 && managed==GetForegroundWindow() && layout::matches_focused_pid(pid,hwnd_pid(managed))
                    && GetPropW(wm,key.as_ptr()) as HWND==managed && GetPropW(wm,pid_key.as_ptr()) as usize==pid {
                    Some(String::from_utf16_lossy(&title[..copied as usize]))
                } else {None}
            } else {None}
        };
        // Reconfirm the exact already-held peer after reading scalar
        // properties. Never pass stale manager facts from a recycled or
        // vanished HWND to the renderer. No additional status source.
        let peer_verified=!wm.is_null()&&self.controller.as_ref()
            .is_some_and(|peer|peer.hwnd==wm&&peer.live_window());
        let (workspace,managed_count,focused_title)=if peer_verified{
            (workspace,managed_count,focused_title)
        }else{(layout::WorkspaceView::Unknown,None,None)};
        let widget_facts=crate::widget_panel_bridge::local_facts(peer_verified,workspace,managed_count,
            now.wYear,now.wMonth,now.wDay,now.wHour,now.wMinute,power_ok,power.BatteryFlag,power.BatteryLifePercent);
        // One reconstruction on device loss; no busy retry loop if the adapter is gone.
        for _ in 0..2 {
            match renderer.paint(
                self.hwnd,
                (w, h),
                d,
                &self.cfg,
                workspace,
                managed_count,
                focused_title.as_deref(),
                &clock,
                &date,
                battery.as_deref(),
                widget_facts,
                self.hot,
            ) {
                Ok(()) => return Ok(()),
                Err(hr) if hr as u32 == 0x8899_000C => renderer.forget_target(),
                Err(hr) => {
                    return Err(format!(
                        "Could not render panel (0x{:08X}). The reserved area has been released.",
                        hr as u32
                    ))
                }
            }
        }
        Err(
            "Direct2D repeatedly lost its render target. The reserved area has been released."
                .into(),
        )
    }
    unsafe fn context_menu(&self) {
        // Modal menus must not prevent daemon-death recovery. If we cannot
        // arm the verified process-handle wait, skip the popup rather than
        // entering a modal dialog; Apps/Deactivate remain available.
        let _menu_wait=if let Some(peer)=self.controller.as_ref(){
            let Some(wait)=primary_menu_wait(peer,self.hwnd) else{return;};
            Some(wait)
        }else{None};
        // Avoid leaving a replacement session without its custom panel.
        let allow_exit = self.controller.is_none() || !self.cfg.desktop.replace_taskbar;
        let menu = match make_context_menu(allow_exit, false) {
            Ok(menu) => menu,
            Err(error) => { report(&error); return; }
        };
        let mut p: POINT = zeroed();
        if GetCursorPos(&mut p) == 0 {
            DestroyMenu(menu);
            return;
        }
        // Temporarily activate only in response to deliberate right-click. This
        // is the Win32 popup-menu dismissal contract, not normal panel behavior.
        let previous = GetForegroundWindow();
        SetForegroundWindow(self.hwnd);
        if GetForegroundWindow() != self.hwnd {
            DestroyMenu(menu);
            return;
        }
        if self.controller.as_ref().is_some_and(|p|WaitForSingleObject(p.process,0)==WAIT_OBJECT_0){
            DestroyMenu(menu);
            if GetForegroundWindow()==self.hwnd&&previous!=self.hwnd&&IsWindow(previous)!=0{
                SetForegroundWindow(previous);
            }
            return;
        }
        let selected = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY,
            p.x,
            p.y,
            0,
            self.hwnd,
            null(),
        );
        DestroyMenu(menu);
        PostMessageW(self.hwnd, WM_NULL, 0, 0);
        if GetForegroundWindow() == self.hwnd && previous != self.hwnd && IsWindow(previous) != 0 {
            SetForegroundWindow(previous);
        }
        if IsWindow(self.hwnd) == 0
            || self.controller.as_ref().is_some_and(|p| WaitForSingleObject(p.process, 0) == WAIT_OBJECT_0) {
            return;
        }
        match quick_actions::resolve(selected, allow_exit) {
            Some(MenuAction::Apps) => {
                if let Err(e) = launch(self.path.as_deref()) { report(&e); }
            }
            Some(MenuAction::ExitPanelOnly) => {
                PostMessageW(self.hwnd, WM_CLOSE, 0, 0);
            }
            Some(MenuAction::Deactivate) => {
                if let Err(e) = deactivate() { report(&e); }
            }
            Some(MenuAction::HoekSettings) => {
                if let Err(e) = launch_palette(self.path.as_deref(), true) { report(&e); }
            }
            Some(MenuAction::WindowsSettings(page)) => {
                if let Err(e) = open_windows_settings(self.hwnd, page) { report(&e); }
            }
            None => {}
        }
    }
}
