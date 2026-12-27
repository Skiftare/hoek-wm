// HWND callbacks can be re-entered by User32/Shell32. They only translate a
// native notification into a posted action. The message loop exclusively owns
// Panel; no mutable Rust reference is installed in window userdata.
use crate::{layout, render::Renderer};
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
        windef::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, HWND, POINT, RECT},
        winerror::ERROR_ALREADY_EXISTS,
    },
    um::{
        combaseapi::{CoInitializeEx, CoUninitialize},
        errhandlingapi::GetLastError,
        handleapi::CloseHandle,
        libloaderapi::GetModuleHandleW,
        minwinbase::SYSTEMTIME,
        objbase::COINIT_APARTMENTTHREADED,
        shellapi::*,
        synchapi::CreateMutexW,
        sysinfoapi::GetLocalTime,
        winbase::{GetSystemPowerStatus, SYSTEM_POWER_STATUS},
        winuser::*,
    },
};
const CLASS: &str = "HoekPanelWindow";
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
        if !hwnd.is_null() && unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) } == 0 {
            return Err(last());
        }
        return Ok(());
    }
    let cfg = hoek_config::load(path.as_deref()).map_err(|e| e.to_string())?;
    if !cfg.panel.enabled {
        return Ok(());
    }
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
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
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
            last_rect: None,
            fullscreen: false,
            hot: layout::Hot::None,
            pressed: layout::Hot::None,
            tracking: false,
        };
        panel.register()?;
        panel.position()?;
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        panel.clock_timer()?;
        loop {
            let mut msg: MSG = zeroed();
            match GetMessageW(&mut msg, null_mut(), 0, 0) {
                -1 => return Err(last()),
                0 => return Ok(()),
                _ => {}
            }
            // WM_DESTROY posts WM_QUIT, which may sit behind queued actions.
            // Never send a new reservation or render against a dead HWND.
            if IsWindow(hwnd) == 0 {
                return Ok(());
            }
            if msg.hwnd == hwnd && msg.message == ACTION {
                match msg.wParam {
                    PAINT => panel.paint(&mut renderer)?,
                    ARRANGE => {
                        panel.position()?;
                        InvalidateRect(hwnd, null(), 0);
                    }
                    RESHELL => {
                        panel.register()?;
                        panel.position()?;
                        InvalidateRect(hwnd, null(), 0);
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
                        ShowWindow(
                            hwnd,
                            if msg.lParam != 0 {
                                SW_HIDE
                            } else {
                                SW_SHOWNOACTIVATE
                            },
                        );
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
fn launch(path: Option<&Path>) -> Result<(), String> {
    let target = std::env::current_exe()
        .map_err(|e| e.to_string())?
        .with_file_name("hoek-launcher.exe");
    let mut cmd = Command::new(&target);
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
struct Panel {
    hwnd: HWND,
    cfg: Config,
    path: Option<PathBuf>,
    last_rect: Option<(i32, i32, i32, i32)>,
    fullscreen: bool,
    hot: layout::Hot,
    pressed: layout::Hot,
    tracking: bool,
}
impl Panel {
    unsafe fn action_at(&self, param: isize) -> layout::Hot {
        let (w, h, d) = self.dimensions();
        let x = (param as u16 as i16) as f32 * 96. / d as f32;
        let y = ((param as u32 >> 16) as u16 as i16) as f32 * 96. / d as f32;
        layout::action_at(w as f32 * 96. / d as f32, h as f32 * 96. / d as f32, x, y)
    }
    unsafe fn register(&mut self) -> Result<(), String> {
        self.last_rect = None;
        let mut b = bar(self.hwnd);
        b.uCallbackMessage = APPBAR;
        if SHAppBarMessage(ABM_NEW, &mut b) == 0 {
            return Err("Explorer rejected AppBar registration. No work area was reserved.".into());
        }
        Ok(())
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
    unsafe fn position(&mut self) -> Result<(), String> {
        let monitor = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        let mut info: MONITORINFO = zeroed();
        info.cbSize = size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(monitor, &mut info) == 0 {
            return Err(last());
        }
        let mut b = bar(self.hwnd);
        b.rc = info.rcMonitor;
        let height = ((u32::from(self.cfg.panel.height_px) * self.dpi() + 48) / 96).max(1) as i32;
        let bottom = matches!(self.cfg.panel.edge, Edge::Bottom);
        b.uEdge = if bottom { ABE_BOTTOM } else { ABE_TOP };
        if bottom {
            b.rc.top = b.rc.bottom - height;
        } else {
            b.rc.bottom = b.rc.top + height;
        }
        if SHAppBarMessage(ABM_QUERYPOS, &mut b) == 0 {
            return Err("Explorer rejected panel bounds.".into());
        }
        // Explorer is allowed to change every edge. Reapply only our thickness.
        if bottom {
            b.rc.top = b.rc.bottom - height;
        } else {
            b.rc.bottom = b.rc.top + height;
        }
        let r = b.rc;
        let proposed = (r.left, r.top, r.right, r.bottom);
        let m = info.rcMonitor;
        let monitor_bounds = (m.left, m.top, m.right, m.bottom);
        if !layout::inside_monitor(proposed, monitor_bounds) {
            return Err("No room is available for the panel on the chosen monitor.".into());
        }
        if self.last_rect == Some(proposed) {
            return Ok(());
        }
        if SHAppBarMessage(ABM_SETPOS, &mut b) == 0 {
            return Err("Explorer rejected panel reservation.".into());
        }
        let r = b.rc;
        let committed = (r.left, r.top, r.right, r.bottom);
        if !layout::inside_monitor(committed, monitor_bounds) {
            return Err("Explorer returned invalid panel bounds.".into());
        }
        self.last_rect = Some(committed);
        if SetWindowPos(
            self.hwnd,
            if self.fullscreen {
                HWND_BOTTOM
            } else {
                HWND_TOPMOST
            },
            r.left,
            r.top,
            r.right - r.left,
            r.bottom - r.top,
            SWP_NOACTIVATE,
        ) == 0
        {
            return Err(last());
        }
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
    unsafe fn paint(&self, renderer: &mut Renderer) -> Result<(), String> {
        let (w, h, d) = self.dimensions();
        let mut now: SYSTEMTIME = zeroed();
        GetLocalTime(&mut now);
        let clock = format!("{:02}:{:02}", now.wHour, now.wMinute);
        let date = format!("{:04}-{:02}-{:02}", now.wYear, now.wMonth, now.wDay);
        let mut power: SYSTEM_POWER_STATUS = zeroed();
        let battery = if GetSystemPowerStatus(&mut power) != 0
            && power.BatteryFlag != 255
            && power.BatteryFlag & 128 == 0
            && power.BatteryLifePercent <= 100
        {
            Some(format!("BAT  {}%", power.BatteryLifePercent))
        } else {
            None
        };
        let wm = app_window("HoekControllerWindow");
        let ws = if wm.is_null() {
            None
        } else {
            let v = GetPropW(wm, wide("Hoek.ActiveWorkspace").as_ptr()) as usize;
            if (1..=9).contains(&v) {
                Some(v as u8)
            } else {
                None
            }
        };
        let workspace_count=if wm.is_null(){None}else{
            let value=GetPropW(wm,wide("Hoek.WorkspaceCount").as_ptr()) as usize;
            if (1..=9).contains(&value){Some(value as u8)}else{None}
        };
        let managed_count=if wm.is_null(){None}else{
            (GetPropW(wm,wide("Hoek.ManagedCount").as_ptr()) as usize).checked_sub(1)
        };
        let focused_title=if wm.is_null(){None}else{
            let managed=GetPropW(wm,wide("Hoek.FocusedWindow").as_ptr()) as HWND;
            // Accept only the live foreground HWND published by our WM.
            // GetWindowTextW retrieves the top-level caption, not browser DOM or UI content.
            if !managed.is_null() && IsWindow(managed)!=0 && managed==GetForegroundWindow() {
                let mut title=[0u16;257];
                let copied=GetWindowTextW(managed,title.as_mut_ptr(),title.len() as i32);
                if copied>0 {Some(String::from_utf16_lossy(&title[..copied as usize]))} else {None}
            } else {None}
        };
        // One reconstruction on device loss; no busy retry loop if the adapter is gone.
        for _ in 0..2 {
            match renderer.paint(
                self.hwnd,
                (w, h),
                d,
                &self.cfg,
                ws,
                workspace_count,
                managed_count,
                focused_title.as_deref(),
                &clock,
                &date,
                battery.as_deref(),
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
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return;
        }
        AppendMenuW(menu, MF_STRING, 1, wide("Open apps").as_ptr());
        AppendMenuW(menu, MF_SEPARATOR, 0, null());
        AppendMenuW(menu, MF_STRING, 3, wide("Deactivate Hoek").as_ptr());
        AppendMenuW(menu, MF_STRING, 2, wide("Exit panel only").as_ptr());
        let mut p: POINT = zeroed();
        GetCursorPos(&mut p);
        // Temporarily activate only in response to deliberate right-click. This
        // is the Win32 popup-menu dismissal contract, not normal panel behavior.
        let previous = GetForegroundWindow();
        SetForegroundWindow(self.hwnd);
        if GetForegroundWindow() != self.hwnd {
            DestroyMenu(menu);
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
        if IsWindow(self.hwnd) == 0 {
            return;
        }
        match selected {
            1 => {
                if let Err(e) = launch(self.path.as_deref()) {
                    report(&e);
                }
            }
            2 => {
                PostMessageW(self.hwnd, WM_CLOSE, 0, 0);
            }
            3 => {
                if let Err(e) = deactivate() {
                    report(&e);
                }
            }
            _ => {}
        }
    }
}
