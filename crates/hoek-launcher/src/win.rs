use crate::search::{distinguish_duplicates, filter, Entry};
use crate::grid_model::{MenuDirectory, MenuRoot};
#[path = "grid_ui.rs"]
mod grid_ui;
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
    UI::{Controls::{DRAWITEMSTRUCT, MEASUREITEMSTRUCT, ODS_FOCUS, ODS_SELECTED}, HiDpi::*, Input::KeyboardAndMouse::*, Shell::*, WindowsAndMessaging::*},
};

const EDIT: i32 = 101;
const LIST: i32 = 102;
const LABEL: i32 = 103;
const FOOTER: i32 = 104;
const CLOSE: i32 = 105;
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

fn ordinary_ancestors(path: &Path) -> bool {
    path.ancestors().filter(|p| !p.as_os_str().is_empty()).all(|p|
        std::fs::symlink_metadata(p).is_ok_and(|m| m.file_attributes() & REPARSE == 0))
}

struct Catalog {
    roots: Vec<MenuDirectory>,
    entries: Vec<Entry>,
}
fn scan() -> Result<Catalog, String> {
    let _apt = Apartment::enter()?;
    let mut entries = Vec::new();
    let mut roots = Vec::new();
    let mut budget = 32_768usize;
    let mut read_roots = 0usize;
    for (scope,id) in [(MenuRoot::User,FOLDERID_Programs),(MenuRoot::Common,FOLDERID_CommonPrograms)] {
        let Some(root) = (unsafe { folder(&id) }) else { continue };
        if !local_path(&root) || !ordinary_ancestors(&root) { continue; }
        roots.push(MenuDirectory{root:scope,directory:root.clone()});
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
    Ok(Catalog { roots, entries })
}

fn color(v: Rgb) -> u32 { v.r as u32 | (v.g as u32) << 8 | (v.b as u32) << 16 }

fn blend(a: u32, b: u32) -> u32 {
    let channel = |shift: u32| (((a >> shift) & 255u32) * 3 + ((b >> shift) & 255u32)) / 4;
    channel(0) | (channel(8) << 8) | (channel(16) << 16)
}

struct Theme {
    bg: u32, fg: u32, accent: u32, muted: u32,
    text_scale: u16,
    brush: HBRUSH, accent_brush: HBRUSH, selection_brush: HBRUSH,
}
impl Drop for Theme {
    fn drop(&mut self) {
        unsafe {
            for brush in [self.brush, self.accent_brush, self.selection_brush] {
                if !brush.is_null() { DeleteObject(brush); }
            }
        }
    }
}

// SPI_GETHIGHCONTRAST/HCF_HIGHCONTRASTON (documented Win32 ABI). Read on
// demand so an accessibility setting change while the launcher is open is honored.
#[repr(C)]
struct HighContrast { size: u32, flags: u32, scheme: *mut u16 }
unsafe fn high_contrast() -> bool {
    let mut hc = HighContrast { size: std::mem::size_of::<HighContrast>() as u32, flags: 0, scheme: null_mut() };
    SystemParametersInfoW(0x0042, hc.size, (&mut hc as *mut HighContrast).cast(), 0) != 0
        && hc.flags & 1 != 0
}

/// Owner-draw only the presentation. LBS_HASSTRINGS leaves native list items,
/// text names, focus, selection, and keyboard navigation exposed to MSAA/UIA.
unsafe fn draw_item(d: &DRAWITEMSTRUCT, c: &Theme) {
    let dc = d.hDC;
    let saved = SaveDC(dc);
    if saved == 0 { return; }
    let selected = d.itemState & ODS_SELECTED != 0;
    let hc = high_contrast();
    let bg = if hc {
        GetSysColorBrush(if selected { COLOR_HIGHLIGHT } else { COLOR_WINDOW })
    } else if selected { c.selection_brush } else { c.brush };
    let fg = if hc {
        GetSysColor(if selected { COLOR_HIGHLIGHTTEXT } else { COLOR_WINDOWTEXT })
    } else { c.fg };
    FillRect(dc, &d.rcItem, bg);
    if d.itemID != u32::MAX {
        let dpi = GetDpiForWindow(d.hwndItem).max(96);
        let mut r = d.rcItem;
        if selected && !hc {
            let stripe = RECT { right: (r.left + dip(3, dpi)).min(r.right), ..r };
            FillRect(dc, &stripe, c.accent_brush);
        }
        let len = SendMessageW(d.hwndItem, LB_GETTEXTLEN, d.itemID as usize, 0);
        if (0..=65535).contains(&len) {
            let mut buf = vec![0u16; len as usize + 1];
            let got = SendMessageW(d.hwndItem, LB_GETTEXT, d.itemID as usize, buf.as_mut_ptr() as isize);
            if got >= 0 {
                let font = SendMessageW(d.hwndItem, WM_GETFONT, 0, 0) as HFONT;
                if !font.is_null() { SelectObject(dc, font); }
                SetBkMode(dc, TRANSPARENT as i32);
                SetTextColor(dc, fg);
                r.left += dip(12, dpi);
                r.right -= dip(8, dpi);
                if r.left < r.right {
                    DrawTextW(dc, buf.as_mut_ptr(), got as i32, &mut r,
                        DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX);
                }
            }
        }
    }
    if d.itemState & ODS_FOCUS != 0 {
        DrawFocusRect(dc, &d.rcItem);
    }
    RestoreDC(dc, saved);
}

fn dip(n: i32, dpi: u32) -> i32 { ((n as i64 * dpi as i64 + 48) / 96) as i32 }
/// Content metrics (not window coordinates/system DPI) follow the configured
/// launcher text scale. Margins/gaps still use measured monitor DPI only.
fn text_dip(n:i32,dpi:u32,percent:u16)->i32 {
    ((n as i64*dpi as i64*percent as i64+4800)/9600).clamp(1,i32::MAX as i64) as i32
}
unsafe fn text_scale(hwnd:HWND)->u16 {
    let theme=GetWindowLongPtrW(hwnd,GWLP_USERDATA) as *const Theme;
    if theme.is_null(){100}else{(*theme).text_scale}
}

unsafe fn layout(hwnd: HWND) {
    let mut r: RECT = std::mem::zeroed();
    GetClientRect(hwnd, &mut r);
    let dpi = GetDpiForWindow(hwnd).max(96);
    let percent=text_scale(hwnd);
    let gap = dip(16, dpi);
    let width = (r.right - gap * 2).max(1);
    let line = text_dip(24,dpi,percent);
    let edit_h = text_dip(32,dpi,percent);
    let y = gap + line + edit_h + dip(10,dpi);
    let footer_h = text_dip(44,dpi,percent);
    let footer_y = (r.bottom - footer_h - gap).max(y);
    let slots = [
        (LABEL, gap, line), (EDIT, gap + line, edit_h),
        (LIST, y, (footer_y - y - dip(8,dpi)).max(1)), (FOOTER, footer_y,footer_h),
    ];
    for (id, y, h) in slots {
        let control = GetDlgItem(hwnd,id);
        if !control.is_null() { MoveWindow(control,gap,y,if id == LABEL { (width-text_dip(72,dpi,percent)).max(1) } else { width },h,1); }
    }
    let close = GetDlgItem(hwnd,CLOSE);
    if !close.is_null() {
        let w = text_dip(66,dpi,percent).min(width);
        MoveWindow(close,gap+width-w,gap,w,line,1);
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
            if id == LIST && event == LBN_DBLCLK as u16 {
                let child=l as HWND;
                let row=SendMessageW(child,LB_GETCURSEL,0,0);
                if row>=0 {
                    let entry=SendMessageW(child,LB_GETITEMDATA,row as usize,0);
                    if entry>=0 { PostMessageW(hwnd,OPEN,row as usize,entry); }
                }
            }
            if id == CLOSE && event == BN_CLICKED as u16 { PostMessageW(hwnd,WM_CLOSE,0,0); }
            if id == grid_ui::MANAGE_ID && event == BN_CLICKED as u16 && l as HWND==GetDlgItem(hwnd,grid_ui::MANAGE_ID) {
                PostMessageW(hwnd,grid_ui::MANAGE,0,l);
            }
            if id == grid_ui::PIN_ID && event == BN_CLICKED as u16 && l as HWND==GetDlgItem(hwnd,grid_ui::PIN_ID) {
                let token=GetWindowLongPtrW(l as HWND,GWLP_USERDATA);
                if token>0 {PostMessageW(hwnd,grid_ui::PIN,token as WPARAM,l);}
            }
            return 0;
        }
        WM_MEASUREITEM if w as i32 == LIST => {
            let measure = &mut *(l as *mut MEASUREITEMSTRUCT);
            measure.itemHeight = text_dip(32,GetDpiForWindow(hwnd).max(96),text_scale(hwnd)) as u32;
            return 1;
        }
        WM_DRAWITEM if w as i32 == LIST && !theme.is_null() => {
            draw_item(&*(l as *const DRAWITEMSTRUCT), &*theme);
            return 1;
        }
        WM_SETTINGCHANGE | WM_SYSCOLORCHANGE => {
            InvalidateRect(hwnd,null(),1);
            PostMessageW(hwnd,grid_ui::RESTYLE,0,0);
            for id in [LABEL,EDIT,LIST,FOOTER,CLOSE] {
                let child = GetDlgItem(hwnd,id);
                if !child.is_null() { InvalidateRect(child,null(),1); }
            }
        }
        WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX if !theme.is_null() => {
            let hdc = w as HDC;
            let c = &*theme;
            let id = GetDlgCtrlID(l as HWND);
            if high_contrast() {
                SetTextColor(hdc, GetSysColor(COLOR_WINDOWTEXT));
                SetBkColor(hdc, GetSysColor(COLOR_WINDOW));
                return GetSysColorBrush(COLOR_WINDOW) as LRESULT;
            }
            SetTextColor(hdc, if id == LABEL { c.accent } else if id == FOOTER { c.muted } else { c.fg });
            SetBkColor(hdc, c.bg);
            return c.brush as LRESULT;
        }
        WM_ERASEBKGND if !theme.is_null() => {
            let mut r: RECT = std::mem::zeroed(); GetClientRect(hwnd,&mut r);
            FillRect(w as HDC,&r,if high_contrast() { GetSysColorBrush(COLOR_WINDOW) } else { (*theme).brush }); return 1;
        }
        WM_SIZE => { layout(hwnd); PostMessageW(hwnd,grid_ui::RESIZE,0,0); return 0; }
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

unsafe fn refresh(list: HWND, items: &[Entry], results: Vec<usize>) -> Vec<usize> {
    SendMessageW(list,WM_SETREDRAW,0,0);
    SendMessageW(list,LB_RESETCONTENT,0,0);
    let mut displayed = Vec::new();
    for i in results {
        let name = wide(&items[i].label);
        let row = SendMessageW(list,LB_ADDSTRING,0,name.as_ptr() as isize);
        if row != displayed.len() as isize || SendMessageW(list,LB_SETITEMDATA,row as usize,i as isize)<0 {
            // LB_ERR/LB_ERRSPACE or any unexpected order must never leave the
            // displayed row mapped to a different launch target.
            SendMessageW(list,LB_RESETCONTENT,0,0);
            displayed.clear();
            break;
        }
        displayed.push(i);
    }
    if !displayed.is_empty() { SendMessageW(list,LB_SETCURSEL,0,0); }
    SendMessageW(list,WM_SETREDRAW,1,0);
    InvalidateRect(list,null(),1);
    displayed
}

unsafe fn update_results(list: HWND, footer: HWND, entries: &[Entry], query: &str, limit: usize) -> Vec<usize> {
    let results=filter(entries,query,limit);
    let count=results.len();
    let displayed=refresh(list,entries,results);
    let status=if count!=0 && displayed.is_empty() {
        "Could not render shortcuts. Escape to close.".to_owned()
    } else if displayed.is_empty() {
        "No matches. Try an app name or initials (e.g. vsc).".to_owned()
    } else {
        format!("{} results   ·   ↑ ↓ select   ·   Enter open   ·   Esc close",displayed.len())
    };
    SetWindowTextW(footer,wide(status).as_ptr());
    displayed
}

unsafe fn launch_entry(h: HWND, footer: HWND, entry: &Entry) {
    // Shared grid/list launch boundary. Do not follow a moved/replaced
    // directory tree, accept commands or arguments, or launch on mere focus.
    if !local_path(&entry.path) || !ordinary_ancestors(&entry.path)
        || !entry.path.is_file() || !entry.path.extension().is_some_and(|s|s.eq_ignore_ascii_case("lnk")) {
        SetWindowTextW(footer,wide("Shortcut has changed. Reopen Hoek to rescan.").as_ptr());
        return;
    }
    let target=wide(&entry.path);
    let rc=ShellExecuteW(h,wide("open").as_ptr(),target.as_ptr(),null(),null(),SW_SHOWNORMAL) as isize;
    if rc>32 {DestroyWindow(h);} else {
        SetWindowTextW(footer,wide(format!("Could not open {} (shell code {rc}).",entry.label)).as_ptr());
    }
}

unsafe fn fallback_grid(grid:&mut Option<grid_ui::GridView>,h:HWND,list:HWND,edit:HWND) {
    // Dropping the grid destroys only our own native child controls. Never
    // continue the triggering launch action after a grid render failure.
    drop(grid.take());
    layout(h);
    ShowWindow(list,SW_SHOW);
    SetFocus(edit);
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
unsafe fn scale_font(hwnd:HWND,controls:&[HWND],cfg:&hoek_config::LauncherConfig)->Result<Font,String> {
    let mut metrics:NONCLIENTMETRICSW=std::mem::zeroed();
    metrics.cbSize=std::mem::size_of::<NONCLIENTMETRICSW>() as u32;
    let dpi=GetDpiForWindow(hwnd).max(96);
    let mut logical=if SystemParametersInfoForDpi(SPI_GETNONCLIENTMETRICS,metrics.cbSize,
            (&mut metrics as *mut NONCLIENTMETRICSW).cast(),0,dpi)!=0 {
        metrics.lfMessageFont
    }else if SystemParametersInfoW(SPI_GETNONCLIENTMETRICS,metrics.cbSize,
            (&mut metrics as *mut NONCLIENTMETRICSW).cast(),0)!=0 {
        // This older API reports system-DPI metrics; map once to target DPI.
        let mut logical=metrics.lfMessageFont;
        let base=GetDpiForSystem().max(96) as i64;
        let px=logical.lfHeight as i64;
        let magnitude=(px.abs()*dpi as i64+base/2)/base;
        logical.lfHeight=(if px<0{-magnitude}else{magnitude}) as i32;
        logical
    }else{
        let mut logical:LOGFONTW=std::mem::zeroed();
        logical.lfHeight=-dip(12,dpi);
        logical.lfWeight=FW_NORMAL as i32;
        let face=wide("Segoe UI");
        logical.lfFaceName[..face.len()].copy_from_slice(&face);
        logical
    };
    if logical.lfHeight==0{logical.lfHeight=-dip(12,dpi);}
    // The configuration helper applies user percent exactly once to the
    // already monitor-DPI-resolved signed LOGFONT height.
    logical.lfHeight=cfg.scale_font_height(logical.lfHeight).map_err(|e|e.to_string())?;
    let font=CreateFontIndirectW(&logical);
    if font.is_null(){return Err("Cannot allocate the configured launcher font.".into());}
    for &child in controls{SendMessageW(child,WM_SETFONT,font as WPARAM,1);}
    let list=GetDlgItem(hwnd,LIST);
    if !list.is_null(){
        SendMessageW(list,LB_SETITEMHEIGHT,0,text_dip(32,dpi,cfg.text_scale_percent) as isize);
    }
    Ok(Font(font))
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
        // Startup can race first window creation. Focus only the matching
        // executable of this installation, not a class-name lookalike or
        // another Hoek install. The shared mutex still excludes duplicates.
        let exe=std::env::current_exe().map_err(|e|format!("Cannot verify launcher executable: {e}"))?;
        for _ in 0..50 {
            if let Ok(Some(existing))=crate::hub::verified_instance(&exe,class){
                if IsWindowVisible(existing)!=0 {
                    ShowWindowAsync(existing,SW_SHOWNORMAL);
                    SetForegroundWindow(existing);
                    return Ok(None);
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        return Err("A Hoek launcher is already starting or belongs to another installation. No second launcher was opened.".into());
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
            muted: color(a.muted), accent: color(a.accent), text_scale:cfg.launcher.text_scale_percent,
            brush: CreateSolidBrush(color(a.background)),
            accent_brush: CreateSolidBrush(color(a.accent)),
            selection_brush: CreateSolidBrush(blend(color(a.background),color(a.accent))) };
        if theme.brush.is_null() || theme.accent_brush.is_null() || theme.selection_brush.is_null() { return Err("Cannot allocate the window background".into()); }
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
        let extra=(cfg.launcher.text_scale_percent.saturating_sub(100) as i32)*2;
        let width=dip(744+extra,dpi).min(r.right-r.left);
        let height=dip(560+extra,dpi).min(r.bottom-r.top);
        if width<text_dip(220,dpi,cfg.launcher.text_scale_percent)
            || height<text_dip(180,dpi,cfg.launcher.text_scale_percent) {
            return Err("Work area is too small at the selected launcher text scale. Choose a lower scale in Hoek Settings.".into());
        }
        if SetWindowPos(h, null_mut(), r.left + (r.right-r.left-width)/2,
            r.top+(r.bottom-r.top-height)/2, width, height,
            SWP_NOZORDER | SWP_NOACTIVATE) == 0 {
            return Err(format!("Cannot size launcher: {}", std::io::Error::last_os_error()));
        }
        // DWMWA_WINDOW_CORNER_PREFERENCE: on Windows 10 the unsupported attribute is ignored.
        let corner: i32 = if a.radius_px == 0 { 1 } else if a.radius_px <= 4 { 3 } else { 2 };
        DwmSetWindowAttribute(h,33,(&corner as *const i32).cast(),4);
        let label = control(h,"STATIC","Search applications",LABEL,0)?;
        let edit = control(h,"EDIT","",EDIT,WS_TABSTOP | WS_BORDER | ES_AUTOHSCROLL as u32)?;
        let list = control(h,"LISTBOX","Applications",LIST,WS_TABSTOP | WS_VSCROLL | LBS_NOTIFY as u32 | LBS_NOINTEGRALHEIGHT as u32 | LBS_OWNERDRAWFIXED as u32 | LBS_HASSTRINGS as u32)?;
        let footer = control(h,"STATIC","Reading Start Menu…",FOOTER,0)?;
        let close = control(h,"BUTTON","Close",CLOSE,WS_TABSTOP | BS_PUSHBUTTON as u32)?;
        let controls = [label,edit,list,footer,close];
        _font = scale_font(h,&controls,&cfg.launcher)?;
        SendMessageW(edit,0x00c5,256,0); // EM_SETLIMITTEXT; guaranteed NUL-terminated buffer on read.
        SendMessageW(edit,0x1501,0,wide("Search applications").as_ptr() as isize); // EM_SETCUEBANNER
        layout(h);
        let mut grid = grid_ui::GridView::create(h,list,footer,edit,&theme,&cfg.launcher).ok();
        if grid.is_none() {fallback_grid(&mut grid,h,list,edit);}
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
        let mut roots = Vec::new();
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
                let new_font=scale_font(h,&controls,&cfg.launcher)?;
                layout(h);
                if let Some(view)=grid.as_mut() {view.set_font();}
                _font=new_font;
                if grid.as_mut().is_some_and(|view|view.resize().is_err()) {
                    fallback_grid(&mut grid,h,list,edit);
                    if index_ready {shown=update_results(list,footer,&entries,&displayed_query,cfg.launcher.max_results);}
                }
                continue;
            }
            if key == VK_ESCAPE { DestroyWindow(h); continue; }

            if msg.hwnd == h && (msg.message == READY || msg.message == UPDATED) {
                let ready=msg.message==READY;
                if ready {
                    match rx.try_recv() {
                        Ok(Ok(new)) => { entries=new.entries; roots=new.roots; index_ready=true; }
                        Ok(Err(err)) => { fallback_grid(&mut grid,h,list,edit); SetWindowTextW(footer,wide(err).as_ptr()); continue; }
                        Err(_) => continue,
                    }
                }
                if index_ready {
                    let query=text(edit);
                    if ready || displayed_query!=query {
                        displayed_query=query;
                        if let Some(view)=grid.as_mut() {
                            let result=if ready {view.load(&roots,entries.clone(),&displayed_query)}
                                else {view.query(&displayed_query)};
                            if result.is_err() {fallback_grid(&mut grid,h,list,edit);}
                        }
                        if grid.is_none() {shown=update_results(list,footer,&entries,&displayed_query,cfg.launcher.max_results);}
                    }
                }
                continue;
            }

            if grid.is_some() {
                // EN_CHANGE posts a notification. Before explicit actions,
                // reconcile the current query rather than acting on a stale
                // rendering. Swallow the old action if it arrived before the
                // new results were actually presented.
                let pending=grid.as_ref().is_some_and(|view|view.handles_stale_action(&msg,key));
                if pending && index_ready {
                    let query=text(edit);
                    if displayed_query!=query {
                        displayed_query=query;
                        if grid.as_mut().is_some_and(|view|view.query(&displayed_query).is_err()) {
                            fallback_grid(&mut grid,h,list,edit);
                            shown=update_results(list,footer,&entries,&displayed_query,cfg.launcher.max_results);
                        }
                        continue;
                    }
                }
                let action=grid.as_mut().unwrap().event(&msg,key,close);
                match action {
                    Ok(grid_ui::Action::Handled)=>{},
                    Ok(grid_ui::Action::Open(entry))=>{launch_entry(h,footer,&entry);},
                    Ok(grid_ui::Action::Close)=>{DestroyWindow(h);},
                    Ok(grid_ui::Action::Pass)=>{TranslateMessage(&msg);DispatchMessageW(&msg);},
                    Err(_)=>{
                        fallback_grid(&mut grid,h,list,edit);
                        if index_ready {shown=update_results(list,footer,&entries,&displayed_query,cfg.launcher.max_results);}
                    }
                }
                continue;
            }
            if msg.hwnd == edit && (key == VK_UP || key == VK_DOWN) {
                let query=text(edit);
                if index_ready && displayed_query!=query {
                    displayed_query=query;
                    shown=update_results(list,footer,&entries,&displayed_query,cfg.launcher.max_results);
                }
                if !shown.is_empty() {
                    let current = SendMessageW(list,LB_GETCURSEL,0,0);
                    let dir = if key == VK_UP { -1 } else { 1 };
                    let next = (current+dir).clamp(0,shown.len() as isize-1);
                    SendMessageW(list,LB_SETCURSEL,next as usize,0);
                }
                continue;
            }
            if key == VK_TAB {
                let order=[edit,list,close];
                let idx=order.iter().position(|&ctrl|ctrl==GetFocus()).unwrap_or(0);
                let backwards=GetKeyState(VK_SHIFT as i32)<0;
                SetFocus(order[if backwards {(idx+2)%3} else {(idx+1)%3}]); continue;
            }
            if key == VK_RETURN && GetFocus()==close { DestroyWindow(h); continue; }
            if (msg.hwnd == h && msg.message == OPEN) || (key == VK_RETURN && (msg.hwnd == edit || msg.hwnd == list)) {
                let query = text(edit);
                if index_ready && displayed_query != query {
                    displayed_query = query;
                    shown = update_results(list,footer,&entries,&displayed_query,cfg.launcher.max_results);
                    if msg.message == OPEN || msg.hwnd == list { continue; }
                }
                let sel = if msg.message == OPEN { msg.wParam as isize } else { SendMessageW(list,LB_GETCURSEL,0,0) };
                if let Some(&i) = shown.get(sel as usize) {
                    if msg.message == OPEN && msg.lParam != i as isize { continue; }
                    launch_entry(h,footer,&entries[i]);
                }
                continue;
            }
            TranslateMessage(&msg); DispatchMessageW(&msg);
        }
    }
}
