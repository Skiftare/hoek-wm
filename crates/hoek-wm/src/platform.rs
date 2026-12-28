//! Narrow Win32 boundary. No window hooks or code execute in other processes.
use hoek_core::Rect;
use std::{
    ffi::c_void,
    mem::{size_of, zeroed},
    ptr::null_mut,
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::{
        Dwm::{DwmGetWindowAttribute, DwmSetWindowAttribute},
        Gdi::*,
    },
    System::Threading::*,
    UI::WindowsAndMessaging::*,
};
pub type Id = usize;
pub type Monitor = usize;
pub fn hwnd(id: Id) -> HWND {
    id as HWND
}
pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}
pub fn fg() -> Id {
    unsafe { GetForegroundWindow() as Id }
}
pub fn mon(id: Id) -> Monitor {
    unsafe { MonitorFromWindow(hwnd(id), MONITOR_DEFAULTTONEAREST) as Monitor }
}
pub fn pid(id: Id) -> u32 {
    let mut p = 0;
    unsafe {
        GetWindowThreadProcessId(hwnd(id), &mut p);
    }
    p
}
pub fn exists(id: Id, p: u32) -> bool {
    p != 0 && unsafe { IsWindow(hwnd(id)) != 0 } && pid(id) == p
}
pub fn iconic(id: Id) -> bool {
    unsafe { IsIconic(hwnd(id)) != 0 }
}
pub fn zoomed(id: Id) -> bool {
    unsafe { IsZoomed(hwnd(id)) != 0 }
}
pub fn visible(id: Id) -> bool {
    unsafe { IsWindowVisible(hwnd(id)) != 0 }
}
pub fn activate(id: Id) {
    unsafe {
        SetForegroundWindow(hwnd(id));
    }
}
pub fn park(id: Id) {
    unsafe {
        ShowWindowAsync(hwnd(id), SW_SHOWMINNOACTIVE);
    }
}
pub fn unpark(id: Id) {
    unsafe {
        ShowWindowAsync(hwnd(id), SW_SHOWNOACTIVATE);
    }
}
fn rect(r: RECT) -> Rect {
    Rect {
        x: r.left,
        y: r.top,
        width: r.right.saturating_sub(r.left),
        height: r.bottom.saturating_sub(r.top),
    }
}
pub fn work(m: Monitor) -> Option<(Rect, Rect)> {
    unsafe {
        let mut i: MONITORINFO = zeroed();
        i.cbSize = size_of::<MONITORINFO>() as u32;
        (GetMonitorInfoW(m as HMONITOR, &mut i) != 0).then(|| (rect(i.rcWork), rect(i.rcMonitor)))
    }
}
pub fn scaled_gap(m: Monitor, dip: i32) -> i32 {
    use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
    let (mut x, mut y) = (96, 96);
    let ok = unsafe { GetDpiForMonitor(m as HMONITOR, MDT_EFFECTIVE_DPI, &mut x, &mut y) >= 0 };
    ((i64::from(dip) * i64::from(if ok && x > 0 { x } else { 96 }) + 48) / 96)
        .clamp(0, i64::from(i32::MAX)) as i32
}
pub fn bounds(id: Id) -> Option<Rect> {
    unsafe {
        let mut r = zeroed();
        (GetWindowRect(hwnd(id), &mut r) != 0).then(|| rect(r))
    }
}
/// Documented DWM attribute 9 is extended visible frame bounds in screen pixels.
pub fn exact_frame_bounds(id:Id)->Option<Rect>{
    if iconic(id){return None}
    unsafe {
        let mut r:RECT=zeroed();
        let ok=DwmGetWindowAttribute(hwnd(id),9,(&mut r as *mut RECT).cast::<c_void>(),size_of::<RECT>() as u32)>=0;
        (ok && r.right>r.left && r.bottom>r.top).then(||rect(r))
    }
}
pub fn frame_bounds(id:Id)->Option<Rect>{
    if iconic(id){None}else{exact_frame_bounds(id).or_else(||bounds(id))}
}
pub fn matches_frame(id:Id,target:Rect)->bool {
    frame_bounds(id).is_some_and(|actual|crate::frame::matches(target,actual))
}
pub fn fullscreen(id: Id, m: Monitor) -> bool {
    let Some((_, s)) = work(m) else { return false };
    let Some(r) = bounds(id) else { return false };
    r.x <= s.x
        && r.y <= s.y
        && i64::from(r.x) + i64::from(r.width) >= i64::from(s.x) + i64::from(s.width)
        && i64::from(r.y) + i64::from(r.height) >= i64::from(s.y) + i64::from(s.height)
}
pub fn class(id: Id) -> String {
    let mut w = [0u16; 256];
    let n = unsafe { GetClassNameW(hwnd(id), w.as_mut_ptr(), w.len() as i32) };
    String::from_utf16_lossy(&w[..n.max(0) as usize])
}
pub fn exe_path(pid:u32)->Option<std::path::PathBuf>{
    use std::{ffi::OsString,os::windows::ffi::OsStringExt};
    unsafe{
        let h=OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION,0,pid);
        if h.is_null(){return None}
        let mut w=vec![0u16;32768];let mut n=w.len() as u32;
        let ok=QueryFullProcessImageNameW(h,0,w.as_mut_ptr(),&mut n)!=0;
        CloseHandle(h);
        if !ok || n==0 || n as usize>w.len(){return None}
        Some(std::path::PathBuf::from(OsString::from_wide(&w[..n as usize])))
    }
}
pub fn exe_name(pid:u32)->String{
    exe_path(pid).and_then(|path|path.file_name().map(|name|name.to_string_lossy().into_owned())).unwrap_or_default()
}
/// Exact canonical sibling path, not just a plausible basename/window class.
/// If either executable identity cannot be resolved, leave it alone.
pub fn sibling_process(pid:u32,names:&[&str])->bool{
    let Some(actual)=exe_path(pid).and_then(|path|std::fs::canonicalize(path).ok())else{return false};
    let Ok(here)=std::env::current_exe()else{return false};
    names.iter().any(|name|std::fs::canonicalize(here.with_file_name(name)).is_ok_and(|candidate|candidate==actual))
}
pub fn eligible(id: Id) -> bool {
    unsafe {
        let h = hwnd(id);
        if h.is_null()
            || GetAncestor(h, GA_ROOT) != h
            || h == GetShellWindow()
            || h == GetDesktopWindow()
            || !GetWindow(h, GW_OWNER).is_null()
            || !visible(id)
            || iconic(id)
            || zoomed(id)
            || pid(id) == GetCurrentProcessId()
        {
            return false;
        }
        let style = GetWindowLongW(h, GWL_STYLE) as u32;
        let ex = GetWindowLongW(h, GWL_EXSTYLE) as u32;
        if style & WS_CHILD != 0
            || (style & WS_THICKFRAME == 0
                && !(ex & WS_EX_APPWINDOW != 0 && style & (WS_MAXIMIZEBOX|WS_MINIMIZEBOX)!=0))
            || ex & (WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST) != 0
        {
            return false;
        }
        let name = class(id);
        if name.starts_with("Hoek")
            || matches!(
                name.as_str(),
                "#32770"
                    | "#32768"
                    | "Progman"
                    | "WorkerW"
                    | "Shell_TrayWnd"
                    | "Shell_SecondaryTrayWnd"
                    | "Windows.UI.Core.CoreWindow"
                    | "Shell_InputSwitchTopLevelWindow"
                    | "MultitaskingViewFrame"
                    | "TaskSwitcherWnd"
                    | "XamlExplorerHostIslandWindow"
                    | "ForegroundStaging"
                    | "tooltips_class32"
            )
        {
            return false;
        }
        cloaked(id)==Some(false)
            && !fullscreen(id, mon(id))
            && bounds(id).is_some_and(|r| r.width > 0 && r.height > 0)
    }
}
pub fn get_attr(id: Id, attr: u32) -> Option<u32> {
    unsafe {
        let mut val = 0u32;
        (DwmGetWindowAttribute(hwnd(id), attr, (&mut val as *mut u32).cast::<c_void>(), 4) >= 0)
            .then_some(val)
    }
}
pub fn set_attr(id: Id, attr: u32, val: u32) -> bool {
    unsafe { DwmSetWindowAttribute(hwnd(id), attr, (&val as *const u32).cast::<c_void>(), 4) >= 0 }
}
/// A failed DWM read is not proof the window is uncloaked.
pub fn cloaked(id: Id) -> Option<bool> {
    get_attr(id, 14).map(|v| v != 0)
}
pub const CORNER: u32 = 33; // Windows 11 corner preference; Win10 returns E_INVALIDARG.
pub fn corner(radius: u8) -> u32 {
    match radius {
        0 => 1,
        1..=4 => 3,
        _ => 2,
    }
}
pub fn snapshot(id: Id) -> Option<WINDOWPLACEMENT> {
    unsafe {
        let mut p: WINDOWPLACEMENT = zeroed();
        p.length = size_of::<WINDOWPLACEMENT>() as u32;
        (GetWindowPlacement(hwnd(id), &mut p) != 0).then_some(p)
    }
}
/// Preserve the user's normal/minimized/maximized show state and its restore-to-maximized flag.
/// For our own parked window request its original normal placement without stealing focus.
pub fn restoration(id: Id, original: &WINDOWPLACEMENT, keep_state: bool) -> WINDOWPLACEMENT {
    let mut p = *original;
    if keep_state {
        if let Some(now) = snapshot(id) {
            p.showCmd = now.showCmd;
            p.flags = now.flags;
            p.ptMinPosition = now.ptMinPosition;
            p.ptMaxPosition = now.ptMaxPosition;
        }
    } else {
        p.flags &= !WPF_RESTORETOMAXIMIZED;
        p.showCmd = SW_SHOWNOACTIVATE as u32;
    }
    if p.showCmd == SW_SHOWNORMAL as u32 {
        p.showCmd = SW_SHOWNOACTIVATE as u32;
    }
    p.flags |= WPF_ASYNCWINDOWPLACEMENT;
    p
}
pub fn restore(id: Id, placement: &WINDOWPLACEMENT) -> bool {
    unsafe { SetWindowPlacement(hwnd(id), placement) != 0 }
}
pub fn restored(id: Id, want: &WINDOWPLACEMENT) -> bool {
    snapshot(id).is_some_and(|p| {
        let have = p.rcNormalPosition;
        let target = want.rcNormalPosition;
        let want_iconic = [SW_SHOWMINIMIZED, SW_SHOWMINNOACTIVE, SW_MINIMIZE]
            .iter()
            .any(|&v| v as u32 == want.showCmd);
        let want_zoomed = SW_SHOWMAXIMIZED as u32 == want.showCmd;
        iconic(id) == want_iconic
            && zoomed(id) == want_zoomed
            && have.left == target.left
            && have.top == target.top
            && have.right == target.right
            && have.bottom == target.bottom
    })
}
pub fn position(id: Id, r: Rect) -> bool {
    let r=match (bounds(id),frame_bounds(id)){
        (Some(raw),Some(frame))=>crate::frame::outer_for(r,raw,frame),
        _=>r,
    };
    position_raw(id,r)
}
/// Screen-coordinate outer rect, without activation, show, hide or z-order
/// changes. Manager uses it for exact-owned inactive-desktop geometry restore
/// only after verifying membership, normal show state and DWM cloaking.
pub fn position_raw(id:Id,r:Rect)->bool {
    if r.width<=0 || r.height<=0 {return false;}
    unsafe {
        SetWindowPos(
            hwnd(id),
            null_mut(),
            r.x,
            r.y,
            r.width,
            r.height,
            SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_ASYNCWINDOWPOS,
        ) != 0
    }
}
pub fn windows() -> Vec<Id> {
    unsafe extern "system" fn collect(h: HWND, p: LPARAM) -> BOOL {
        unsafe {
            (*(p as *mut Vec<Id>)).push(h as Id);
        }
        1
    }
    let mut ws = Vec::new();
    unsafe {
        EnumWindows(Some(collect), (&mut ws as *mut Vec<Id>) as LPARAM);
    }
    ws.reverse();
    ws
}
