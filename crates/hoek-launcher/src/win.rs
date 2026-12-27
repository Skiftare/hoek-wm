use crate::search::{distinguish_duplicates, filter, Entry};
use hoek_config::Rgb;
use std::ffi::{OsStr, OsString};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::fs::MetadataExt;
use std::path::{Component, Path, PathBuf, Prefix};
use std::ptr::{null, null_mut};
use std::sync::mpsc;
use windows_sys::Win32::{
    Foundation::*, Graphics::{Dwm::DwmSetWindowAttribute, Gdi::*},
    System::{Com::*, LibraryLoader::GetModuleHandleW, Threading::CreateMutexW},
    UI::{HiDpi::*, Input::KeyboardAndMouse::*, Shell::*, WindowsAndMessaging::*},
};

const EDIT: i32 = 101;
const LIST: i32 = 102;
const LABEL: i32 = 103;
const FOOTER: i32 = 104;
const READY: u32 = WM_APP + 1;
const UPDATED: u32 = WM_APP + 2;
const OPEN: u32 = WM_APP + 3;
const DPI: u32 = WM_APP + 4;
const REPARSE: u32 = 0x400;
const CLASS: &str = "HoekLauncherWindow";
const INSTANCE_MUTEX: &str = "Local\\HoekLauncherWindow-348799e9-51af-4b13-9dad-941d2bab54b1";

fn wide(s: impl AsRef<OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain(Some(0)).collect()
}

pub fn report(text: &str) {
    unsafe { MessageBoxW(null_mut(), wide(text).as_ptr(), wide("Hoek Launcher").as_ptr(), MB_OK | MB_ICONERROR); }
}

struct Apartment;
impl Apartment {
    fn enter() -> Result<Self,String> {
        let hr = unsafe { CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32 | COINIT_DISABLE_OLE1DDE as u32) };
        if hr < 0 { Err(format!("COM initialization failed: {hr:#x}")) } else { Ok(Self) }
    }
}
impl Drop for Apartment { fn drop(&mut self) { unsafe { CoUninitialize() } } }

unsafe fn folder(id: &windows_sys::core::GUID) -> Option<PathBuf> {
    // Don't implicitly create a known folder or verify it over a network.
    let mut p: *mut u16 = null_mut();
    let hr = SHGetKnownFolderPath(id, KF_FLAG_DONT_VERIFY as u32, null_mut(), &mut p);
    let result = if hr >= 0 && !p.is_null() {
        let mut len = 0;
        while *p.add(len) != 0 { len += 1; }
        Some(PathBuf::from(OsString::from_wide(std::slice::from_raw_parts(p, len))))
    } else { None };
    CoTaskMemFree(p.cast());
    result
}

fn local_path(path: &Path) -> bool {
    use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
    let Some(Component::Prefix(prefix)) = path.components().next() else { return false; };
    let letter = match prefix.kind() {
        Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) => letter, _ => return false,
    };
    // Only inspect fixed local drives. Excludes remote, removable and redirected UNC folders.
    path.is_absolute() && unsafe { GetDriveTypeW([letter as u16, 58, 92, 0].as_ptr()) == 3 }
}

fn scan() -> Result<Vec<Entry>, String> {
    let _apt = Apartment::enter()?;
    let mut entries = Vec::new();
    let mut budget = 32_768usize;
    let mut read_roots = 0usize;
    for id in [FOLDERID_Programs, FOLDERID_CommonPrograms] {
        let Some(root) = (unsafe { folder(&id) }) else { continue };
        if !local_path(&root) { continue; }
        let mut stack = vec![(root.clone(), 0)];
        while let Some((dir, depth)) = stack.pop() {
            if budget == 0 { break; }
            if std::fs::symlink_metadata(&dir).map_or(true, |m| !m.is_dir() || m.file_attributes() & REPARSE != 0) { continue; }
            let Ok(children) = dir.read_dir() else { continue };
            if depth == 0 { read_roots += 1; }
            for child in children.flatten() {
                if budget == 0 { break; }
                budget -= 1;
                let path = child.path();
                let Ok(meta) = std::fs::symlink_metadata(&path) else { continue };
                if meta.file_attributes() & REPARSE != 0 { continue; }
                if meta.is_dir() {
                    if depth < 16 { stack.push((path, depth + 1)); }
                } else if meta.is_file() && path.extension().is_some_and(|s| s.eq_ignore_ascii_case("lnk")) {
                    let Some(stem) = path.file_stem() else { continue };
                    let label = stem.to_string_lossy().into_owned();
                    let group = dir.strip_prefix(&root).unwrap_or(Path::new("")).to_string_lossy().into_owned();
                    entries.push(Entry::new(label, group, path));
                }
            }
        }
    }
    if read_roots == 0 { return Err("No accessible local Start Menu folders.".into()); }
    distinguish_duplicates(&mut entries);
    Ok(entries)
}

fn color(v: Rgb) -> u32 { v.r as u32 | (v.g as u32) << 8 | (v.b as u32) << 16 }

struct Theme {
    bg: u32, fg: u32, accent: u32, muted: u32, brush: HBRUSH,
}
impl Drop for Theme { fn drop(&mut self) { unsafe { DeleteObject(self.brush); } } }

fn dip(n: i32, dpi: u32) -> i32 { ((n as i64 * dpi as i64 + 48) / 96) as i32 }

unsafe fn layout(hwnd: HWND) {
    let mut r: RECT = std::mem::zeroed();
    GetClientRect(hwnd, &mut r);
    let dpi = GetDpiForWindow(hwnd).max(96);
    let gap = dip(16, dpi);
    let width = (r.right - gap * 2).max(1);
    let line = dip(24, dpi);
    let edit_h = dip(32, dpi);
    let y = gap + line + edit_h + dip(10,dpi);
    let footer_y = (r.bottom - line - gap).max(y);
    let slots = [
        (LABEL, gap, line), (EDIT, gap + line, edit_h),
        (LIST, y, (footer_y - y - dip(8,dpi)).max(1)), (FOOTER, footer_y,line),
    ];
    for (id, y, h) in slots {
        let control = GetDlgItem(hwnd,id);
        if !control.is_null() { MoveWindow(control,gap,y,width,h,1); }
    }
}

unsafe extern "system" fn wnd(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let theme = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Theme;
    match msg {
        WM_NCCREATE => {
            let new = &*(l as *const CREATESTRUCTW);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, new.lpCreateParams as isize);
        }
        WM_NCDESTROY => { SetWindowLongPtrW(hwnd,GWLP_USERDATA,0); }
        WM_COMMAND => {
            let id = (w & 0xffff) as i32;
            let event = (w >> 16) as u16;
            if id == EDIT && event == EN_CHANGE as u16 { PostMessageW(hwnd,UPDATED,0,0); }
            if id == LIST && event == LBN_DBLCLK as u16 { PostMessageW(hwnd,OPEN,0,0); }
            return 0;
        }
        WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX if !theme.is_null() => {
            let hdc = w as HDC;
            let c = &*theme;
            let id = GetDlgCtrlID(l as HWND);
            SetTextColor(hdc, if id == LABEL { c.accent } else if id == FOOTER { c.muted } else { c.fg });
            SetBkColor(hdc, c.bg);
            return c.brush as LRESULT;
        }
        WM_ERASEBKGND if !theme.is_null() => {
            let mut r: RECT = std::mem::zeroed(); GetClientRect(hwnd,&mut r);
            FillRect(w as HDC,&r,(*theme).brush); return 1;
        }
        WM_SIZE => { layout(hwnd); return 0; }
        WM_DPICHANGED => {
            PostMessageW(hwnd,DPI,0,0);
            let r = &*(l as *const RECT);
            SetWindowPos(hwnd,null_mut(),r.left,r.top,r.right-r.left,r.bottom-r.top,SWP_NOZORDER|SWP_NOACTIVATE);
            return 0;
        }
        WM_CLOSE => { DestroyWindow(hwnd); return 0; }
        WM_DESTROY => { PostQuitMessage(0); return 0; }
        _ => {}
    }
    DefWindowProcW(hwnd,msg,w,l)
}

unsafe fn control(h: HWND, cls: &str, title: &str, id: i32, style: u32) -> Result<HWND,String> {
    let child = CreateWindowExW(0,wide(cls).as_ptr(),wide(title).as_ptr(),
        WS_CHILD | WS_VISIBLE | style, 0,0,1,1,h,id as usize as HMENU,GetModuleHandleW(null()),null());
    if child.is_null() { Err(format!("Cannot create {cls}: {}",std::io::Error::last_os_error())) } else { Ok(child) }
}

unsafe fn text(h: HWND) -> String {
    let mut v = vec![0u16; GetWindowTextLengthW(h).max(0) as usize + 1];
    let len = GetWindowTextW(h,v.as_mut_ptr(),v.len() as i32);
    String::from_utf16_lossy(&v[..len.max(0) as usize])
}

unsafe fn refresh(list: HWND, items: &[Entry], shown: &[usize]) {
    SendMessageW(list,WM_SETREDRAW,0,0);
    SendMessageW(list,LB_RESETCONTENT,0,0);
    for &i in shown {
        let name = wide(&items[i].label);
        SendMessageW(list,LB_ADDSTRING,0,name.as_ptr() as isize);
    }
    if !shown.is_empty() { SendMessageW(list,LB_SETCURSEL,0,0); }
    SendMessageW(list,WM_SETREDRAW,1,0);
    InvalidateRect(list,null(),1);
}

fn config_arg() -> Result<Option<PathBuf>,String> {
    let mut args = std::env::args_os().skip(1);
    match args.next() {
        None => Ok(None),
        Some(key) if key == "--config" => {
            let path = args.next().ok_or("Usage: hoek-launcher.exe [--config PATH]")?;
            if args.next().is_some() { return Err("Unexpected arguments after --config PATH".into()); }
            Ok(Some(PathBuf::from(path)))
        }
        _ => Err("Usage: hoek-launcher.exe [--config PATH]".into())
    }
}

struct Font(HFONT);
impl Drop for Font {
    fn drop(&mut self) { if !self.0.is_null() { unsafe { DeleteObject(self.0); } } }
}
unsafe fn scale_font(hwnd: HWND, controls: &[HWND]) -> Font {
    let mut metrics: NONCLIENTMETRICSW = std::mem::zeroed();
    metrics.cbSize = std::mem::size_of::<NONCLIENTMETRICSW>() as u32;
    let font = if SystemParametersInfoForDpi(SPI_GETNONCLIENTMETRICS, metrics.cbSize,
            (&mut metrics as *mut NONCLIENTMETRICSW).cast(), 0, GetDpiForWindow(hwnd).max(96)) != 0 {
        CreateFontIndirectW(&metrics.lfMessageFont)
    } else { null_mut() };
    let borrowed = if font.is_null() { GetStockObject(DEFAULT_GUI_FONT) } else { font };
    for &child in controls { SendMessageW(child,WM_SETFONT,borrowed as WPARAM,1); }
    Font(font)
}

struct Window(HWND);
impl Drop for Window {
    fn drop(&mut self) { unsafe { if IsWindow(self.0) != 0 { DestroyWindow(self.0); } } }
}

struct Instance(HANDLE);
impl Drop for Instance {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0); }
    }
}

unsafe fn acquire_instance(class: &[u16]) -> Result<Option<Instance>, String> {
    // The Local namespace is per Windows session. Hold one handle for the
    // process lifetime; do not retain/open another instance's handle.
    let mutex = CreateMutexW(null(), 0, wide(INSTANCE_MUTEX).as_ptr());
    let err = GetLastError();
    if mutex.is_null() {
        return Err(format!("Cannot obtain launcher instance guard (Win32 {err})"));
    }
    let guard = Instance(mutex);
    if err == ERROR_ALREADY_EXISTS {
        drop(guard);
        // Startup can race the first window creation. Wait briefly for a fully
        // visible instance; do not accidentally show an unfinished window.
        for _ in 0..50 {
            let existing = FindWindowW(class.as_ptr(), null());
            if !existing.is_null() && IsWindowVisible(existing) != 0 {
                ShowWindowAsync(existing, SW_SHOWNORMAL);
                SetForegroundWindow(existing);
                return Ok(None);
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        // A first instance may be starting slowly. Never run two launchers.
        return Ok(None);
    }
    Ok(Some(guard))
}

pub fn run() -> Result<(),String> {
    let path = config_arg()?;
    let cfg = hoek_config::load(path.as_deref()).map_err(|e|e.to_string())?;
    let _apt = Apartment::enter()?;
    unsafe {
        // Per-monitor-v2 requires Windows 10 1703+. Gracefully fall back on older builds.
        if SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) == 0 {
            SetProcessDPIAware();
        }
        let class = wide(CLASS);
        let Some(_singleton) = acquire_instance(&class)? else {
            return Ok(());
        };
        let a = cfg.appearance;
        let theme = Theme { bg: color(a.background), fg: color(a.foreground),
            muted: color(a.muted), accent: color(a.accent), brush: CreateSolidBrush(color(a.background)) };
        if theme.brush.is_null() { return Err("Cannot allocate the window background".into()); }
        let instance = GetModuleHandleW(null());
        let wc = WNDCLASSW { lpfnWndProc: Some(wnd), hInstance: instance,
            lpszClassName: class.as_ptr(), hCursor: LoadCursorW(null_mut(),IDC_ARROW), ..std::mem::zeroed() };
        if RegisterClassW(&wc) == 0 { return Err(format!("Cannot register launcher: {}",std::io::Error::last_os_error())); }
        let fg = GetForegroundWindow();
        let monitor = MonitorFromWindow(fg,MONITOR_DEFAULTTOPRIMARY);
        let mut mi: MONITORINFO = std::mem::zeroed();
        mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(monitor,&mut mi) == 0 { return Err("No monitor work area".into()); }
        let r = mi.rcWork;
        // Create hidden on the target monitor first: the foreground HWND can
        // belong to a DPI-unaware application reporting 96 on a high-DPI screen.
        let width = 32.min(r.right - r.left);
        let height = 32.min(r.bottom - r.top);
        let h = CreateWindowExW(WS_EX_TOOLWINDOW, class.as_ptr(),wide("Hoek Launcher").as_ptr(),
            WS_POPUP | WS_BORDER | WS_CLIPCHILDREN, r.left+(r.right-r.left-width)/2, r.top+(r.bottom-r.top-height)/2,
            width,height,null_mut(),null_mut(),instance,(&theme as *const Theme).cast());
        if h.is_null() { return Err(format!("Cannot create launcher: {}",std::io::Error::last_os_error())); }
        let mut _font; // Dropped after HWND and its child controls.
        let _window = Window(h);
        let dpi = GetDpiForWindow(h).max(96);
        let width = dip(560, dpi).min(r.right-r.left);
        let height = dip(448, dpi).min(r.bottom-r.top);
        if SetWindowPos(h, null_mut(), r.left + (r.right-r.left-width)/2,
            r.top+(r.bottom-r.top-height)/2, width, height,
            SWP_NOZORDER | SWP_NOACTIVATE) == 0 {
            return Err(format!("Cannot size launcher: {}", std::io::Error::last_os_error()));
        }
        // DWMWA_WINDOW_CORNER_PREFERENCE: on Windows 10 the unsupported attribute is ignored.
        let corner: i32 = if a.radius_px == 0 { 1 } else if a.radius_px <= 4 { 3 } else { 2 };
        DwmSetWindowAttribute(h,33,(&corner as *const i32).cast(),4);
        let label = control(h,"STATIC","Hoek   /   Applications",LABEL,0)?;
        let edit = control(h,"EDIT","",EDIT,WS_TABSTOP | WS_BORDER | ES_AUTOHSCROLL as u32)?;
        let list = control(h,"LISTBOX","Applications",LIST,WS_TABSTOP | WS_VSCROLL | LBS_NOTIFY as u32 | LBS_NOINTEGRALHEIGHT as u32)?;
        let footer = control(h,"STATIC","Reading Start Menu…",FOOTER,0)?;
        let controls = [label,edit,list,footer];
        _font = scale_font(h,&controls);
        SendMessageW(edit,0x00c5,256,0); // EM_SETLIMITTEXT; guaranteed NUL-terminated buffer on read.
        SendMessageW(edit,0x1501,0,wide("Search applications").as_ptr() as isize); // EM_SETCUEBANNER
        layout(h);
        ShowWindow(h,SW_SHOW);
        // Windows grants foreground rights to the launching process (e.g. the
        // global hotkey handler). Panel grants them via AllowSetForegroundWindow
        // where permitted. Do not circumvent focus policy if the call fails.
        SetForegroundWindow(h);
        SetFocus(edit);
        let (tx,rx) = mpsc::channel();
        let token = h as usize;
        std::thread::Builder::new().name("start-menu".into()).spawn(move || {
            let result = scan();
            if tx.send(result).is_ok() { PostMessageW(token as HWND,READY,0,0); }
        }).map_err(|e|format!("Cannot start indexer: {e}"))?;
        let mut entries = Vec::new();
        let mut shown = Vec::new();
        let mut index_ready = false;
        let mut displayed_query = String::new();
        let mut msg: MSG = std::mem::zeroed();
        loop {
            let result = GetMessageW(&mut msg,null_mut(),0,0);
            if result == -1 { return Err(format!("Message loop: {}",std::io::Error::last_os_error())); }
            if result == 0 { return Ok(()); }
            let key = if msg.message == WM_KEYDOWN { msg.wParam as u16 } else { 0 };
            if msg.hwnd == h && msg.message == DPI {
                _font = scale_font(h,&controls);
                layout(h);
                continue;
            }
            if key == VK_ESCAPE { DestroyWindow(h); continue; }
            if msg.hwnd == edit && (key == VK_UP || key == VK_DOWN) {
                if !shown.is_empty() {
                    let current = SendMessageW(list,LB_GETCURSEL,0,0);
                    let dir = if key == VK_UP { -1 } else { 1 };
                    let next = (current+dir).clamp(0,shown.len() as isize-1);
                    SendMessageW(list,LB_SETCURSEL,next as usize,0);
                }
                continue;
            }
            if key == VK_TAB {
                SetFocus(if GetFocus() == edit { list } else { edit }); continue;
            }
            if (msg.hwnd == h && msg.message == OPEN) || key == VK_RETURN {
                let query = text(edit);
                if index_ready && displayed_query != query {
                    displayed_query = query;
                    shown = filter(&entries,&displayed_query,cfg.launcher.max_results);
                    refresh(list,&entries,&shown);
                }
                let sel = SendMessageW(list,LB_GETCURSEL,0,0);
                if let Some(&i) = shown.get(sel as usize) {
                    let entry: &Entry = &entries[i];
                    let target = wide(&entry.path);
                    // No command, user argument, shell interpolation or automatic launch.
                    let rc = ShellExecuteW(h,wide("open").as_ptr(),target.as_ptr(),null(),null(),SW_SHOWNORMAL) as isize;
                    if rc > 32 { DestroyWindow(h); } else {
                        SetWindowTextW(footer,wide(format!("Could not open {} (shell code {rc}).",entry.label)).as_ptr());
                    }
                }
                continue;
            }
            if msg.hwnd == h && (msg.message == READY || msg.message == UPDATED) {
                if msg.message == READY {
                    match rx.try_recv() {
                        Ok(Ok(new)) => { entries = new; index_ready = true; }
                        Ok(Err(err)) => { SetWindowTextW(footer,wide(err).as_ptr()); continue; }
                        Err(_) => continue,
                    }
                }
                if index_ready {
                    displayed_query = text(edit);
                    shown = filter(&entries,&displayed_query,cfg.launcher.max_results);
                    refresh(list,&entries,&shown);
                    let status = if shown.is_empty() { "No matching shortcuts.   Esc to close".to_string() }
                        else { format!("{} shown   ·   ↑ ↓ select   ·   Enter open   ·   Esc close",shown.len()) };
                    SetWindowTextW(footer,wide(status).as_ptr());
                }
                continue;
            }
            TranslateMessage(&msg); DispatchMessageW(&msg);
        }
    }
}
