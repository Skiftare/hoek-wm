//! Future native, read-only overview window. NOT wired to any 0.2.x binary.
//! Hub-only integration contract: construct from a deliberate hub button on
//! the hub's own STA UI thread and a verified typed geometry-only snapshot.
//! There is no CLI, global hook, overlay, capture, thumbnail, title scraping,
//! desktop switch, IPC listener, taskbar mutation, or background timer here.
//! A normal resizable, owned top-level HWND draws only the view's primitives.
use crate::overview_view::{Align, Draw, FontRole, Key, Outcome, OverviewView, Rgb, ViewError};
#[path = "overview_render.rs"]
mod overview_render;
use overview_render::OverviewRenderer;
use hoek_core::overview_model::{Point,Rect,Snapshot,SnapshotStamp};
use std::{
    io,mem::{size_of,zeroed},ptr::{null,null_mut},
    sync::atomic::{AtomicBool,Ordering},
};
use winapi::{
    shared::{minwindef::{HINSTANCE,LPARAM,LRESULT,UINT,WPARAM},
        windef::{DPI_AWARENESS_CONTEXT,DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE,
            DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,HWND,RECT},
        winerror::ERROR_CLASS_ALREADY_EXISTS},
    um::{combaseapi::{CoInitializeEx,CoUninitialize},errhandlingapi::GetLastError,
        libloaderapi::GetModuleHandleW,objbase::COINIT_APARTMENTTHREADED,
        processthreadsapi::GetCurrentThreadId,winuser::*},
};

const HUB_CLASS:&str="HoekControlHubWindow";
const CLASS:&str="HoekOverviewWindow.v2";
const TITLE:&str="Hoek overview — read-only schematic";
const ACTION:u32=WM_APP+321;
const PAINT:usize=1;
const LAYOUT:usize=2;
const CLOSE:usize=3;
const CANCEL:usize=4;
static OPEN:AtomicBool=AtomicBool::new(false);

fn wide(s:&str)->Vec<u16>{s.encode_utf16().chain(Some(0)).collect()}
fn last()->String{io::Error::last_os_error().to_string()}
fn dip(n:i32,dpi:u32)->i32{((i64::from(n)*i64::from(dpi)+48)/96) as i32}
unsafe fn own_thread_window(h:HWND,class:&str)->bool{
    if h.is_null()||IsWindow(h)==0{return false;}
    let mut pid=0u32;
    let thread=GetWindowThreadProcessId(h,&mut pid);
    if thread!=GetCurrentThreadId()||pid!=std::process::id(){return false;}
    let mut name=[0u16;96];
    let len=GetClassNameW(h,name.as_mut_ptr(),name.len() as i32);
    len>0&&String::from_utf16_lossy(&name[..len as usize])==class
}
unsafe fn hub_valid(owner:HWND)->bool{
    own_thread_window(owner,HUB_CLASS)&&GetAncestor(owner,GA_ROOT)==owner
}
unsafe fn own_overview(h:HWND,owner:HWND)->bool{
    own_thread_window(h,CLASS)&&GetWindow(h,GW_OWNER)==owner
}
unsafe fn post(h:HWND,kind:usize)->LRESULT{
    // Callbacks must not expose mutable Rust state across User32 reentry.
    // A queued action is local presentation only; none can switch desktops.
    PostMessageW(h,ACTION,kind,0);0
}
unsafe extern "system" fn wnd_proc(h:HWND,msg:UINT,w:WPARAM,l:LPARAM)->LRESULT{
    match msg{
        WM_ERASEBKGND=>1,
        WM_PAINT=>{
            let mut ps:PAINTSTRUCT=zeroed();
            BeginPaint(h,&mut ps);EndPaint(h,&ps);
            post(h,PAINT)
        }
        WM_SIZE|WM_THEMECHANGED=>post(h,LAYOUT),
        WM_DPICHANGED=>{
            // The suggested rectangle belongs to this synchronous User32
            // message. Apply only to our normal window, never other HWNDs.
            if l!=0{
                let r=*(l as *const RECT);
                let width=i64::from(r.right)-i64::from(r.left);
                let height=i64::from(r.bottom)-i64::from(r.top);
                if (1..=32767).contains(&width)&&(1..=32767).contains(&height){
                    SetWindowPos(h,null_mut(),r.left,r.top,width as i32,height as i32,
                        SWP_NOZORDER|SWP_NOACTIVATE);
                }
            }
            post(h,LAYOUT)
        }
        WM_CLOSE=>post(h,CLOSE),
        WM_CANCELMODE|WM_CAPTURECHANGED|WM_KILLFOCUS=>{
            if msg!=WM_CAPTURECHANGED&&GetCapture()==h{ReleaseCapture();}
            post(h,CANCEL)
        }
        WM_DESTROY=>{
            // This is a modeless owned window, NOT the application's main
            // loop. No PostQuitMessage: the control hub remains running.
            0
        }
        _=>DefWindowProcW(h,msg,w,l),
    }
}
unsafe fn register_class(instance:HINSTANCE)->Result<(),String>{
    let class=wide(CLASS);
    let mut wc:WNDCLASSW=zeroed();wc.hInstance=instance;
    wc.lpszClassName=class.as_ptr();wc.lpfnWndProc=Some(wnd_proc);
    wc.hCursor=LoadCursorW(null_mut(),IDC_ARROW);
    if RegisterClassW(&wc)!=0{return Ok(());}
    if GetLastError()!=ERROR_CLASS_ALREADY_EXISTS{return Err(last());}
    let mut existing:WNDCLASSW=zeroed();
    if GetClassInfoW(instance,class.as_ptr(),&mut existing)==0
        ||existing.lpfnWndProc.map(|p|p as usize)!=Some(wnd_proc as usize){
        return Err("Overview window class identity could not be verified.".into());
    }
    Ok(())
}

struct OpenToken;
impl OpenToken{
    fn take()->Result<Self,String>{
        OPEN.compare_exchange(false,true,Ordering::AcqRel,Ordering::Acquire)
            .map(|_|Self).map_err(|_|"Hoek overview is already open.".into())
    }
}
impl Drop for OpenToken{fn drop(&mut self){OPEN.store(false,Ordering::Release);}}
struct Sta;
impl Sta{
    unsafe fn enter()->Result<Self,String>{
        let hr=CoInitializeEx(null_mut(),COINIT_APARTMENTTHREADED);
        if hr<0{Err(format!("Overview requires the hub STA (0x{:08X}).",hr as u32))}else{Ok(Self)}
    }
}
impl Drop for Sta{fn drop(&mut self){unsafe{CoUninitialize();}}}
struct DpiScope(DPI_AWARENESS_CONTEXT);
impl DpiScope{
    unsafe fn enter()->Result<Self,String>{
        let mut previous=SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        if previous.is_null(){previous=SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE);}
        if previous.is_null(){Err("Cannot establish overview per-monitor DPI context.".into())}else{Ok(Self(previous))}
    }
}
impl Drop for DpiScope{
    fn drop(&mut self){unsafe{SetThreadDpiAwarenessContext(self.0);}}
}

struct Window{hwnd:HWND}
impl Drop for Window{
    fn drop(&mut self){unsafe{
        // The per-process token prevents another overview of this class
        // from being created until this guard is dropped. Verify class/PID/
        // thread even if its owner already vanished; do not orphan the HWND.
        if own_thread_window(self.hwnd,CLASS){
            if GetCapture()==self.hwnd{ReleaseCapture();}
            DestroyWindow(self.hwnd);
        }
    }}
}

#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub enum StaleReason {
    /// Hub's verified manager transport disconnected or became unavailable.
    ManagerUnavailable,
    /// Instance/revision/catalog failed validation. Never draw old geometry.
    SnapshotRejected,
}
impl StaleReason{
    fn message(self)->&'static str{
        match self{
            Self::ManagerUnavailable=>"Geometry unavailable: Hoek manager is not connected.",
            Self::SnapshotRejected=>"Stale geometry: the new snapshot could not be verified.",
        }
    }
}

#[derive(Clone,Copy,Debug,Eq,PartialEq)]
struct Surface{width:i32,height:i32,dpi:u32}
impl Surface{
    fn rect(self)->Rect{Rect::new(0,0,self.width,self.height)}
    fn size(self)->(u32,u32){(self.width as u32,self.height as u32)}
}
unsafe fn surface(h:HWND)->Result<Option<Surface>,String>{
    let mut r:RECT=zeroed();
    if GetClientRect(h,&mut r)==0{return Err(last());}
    let width=r.right.checked_sub(r.left).ok_or("Overview width overflow.")?;
    let height=r.bottom.checked_sub(r.top).ok_or("Overview height overflow.")?;
    if width<=0||height<=0||IsIconic(h)!=0{return Ok(None);}
    let dpi=GetDpiForWindow(h);
    if !(48..=768).contains(&dpi){return Err("Overview DPI unavailable.".into());}
    Ok(Some(Surface{width,height,dpi}))
}
unsafe fn initial_bounds(owner:HWND)->Result<(i32,i32,i32,i32),String>{
    let monitor=MonitorFromWindow(owner,MONITOR_DEFAULTTONEAREST);
    if monitor.is_null(){return Err("Hub monitor unavailable.".into());}
    let mut info:MONITORINFO=zeroed();info.cbSize=size_of::<MONITORINFO>() as u32;
    if GetMonitorInfoW(monitor,&mut info)==0{return Err(last());}
    let dpi=GetDpiForWindow(owner);
    if !(48..=768).contains(&dpi){return Err("Hub DPI unavailable.".into());}
    let r=info.rcWork;
    let work_w=i64::from(r.right)-i64::from(r.left);
    let work_h=i64::from(r.bottom)-i64::from(r.top);
    if work_w<100||work_h<100{return Err("Hub work area too small.".into());}
    // Leave surrounding desktop visible when possible; ordinary frame can
    // be moved/resized/minimized by the user. No TOPMOST or covering overlay.
    let margin=i64::from(dip(24,dpi));
    let w=i64::from(dip(1120,dpi)).min((work_w-margin).max(100)).min(32767);
    let h=i64::from(dip(800,dpi)).min((work_h-margin).max(100)).min(32767);
    let x=i64::from(r.left)+(work_w-w)/2;
    let y=i64::from(r.top)+(work_h-h)/2;
    Ok((x.try_into().map_err(|_|"Overview x overflow")?,y.try_into().map_err(|_|"Overview y overflow")?,
        w as i32,h as i32))
}

fn status_draw(s:Surface,message:&str)->Vec<Draw>{
    let whole=s.rect();
    let mut draw=vec![Draw::Fill{rect:whole,color:Rgb(27,27,29)}];
    let p=dip(16,s.dpi).min((s.width-1)/2);
    let mut y=dip(16,s.dpi).min((s.height-1)/2);
    for (line,font,c) in [
        ("Hoek overview — read-only",FontRole::Heading,Rgb(236,232,225)),
        (message,FontRole::Label,Rgb(198,155,100)),
        ("No geometry is being shown. Esc or window Close returns to the hub.",FontRole::Secondary,Rgb(160,154,146)),
    ]{
        let h=dip(34,s.dpi).min(s.height-y);
        if h<=0{break;}
        draw.push(Draw::Text{rect:Rect::new(p,y,s.width-2*p,h),text:line.into(),color:c,font,align:Align::Left});
        y+=h;
    }
    draw
}

fn key_for(w:WPARAM,shift:bool)->Option<Key>{
    match i32::try_from(w).ok()?{
        VK_LEFT=>Some(Key::Left),VK_RIGHT=>Some(Key::Right),VK_UP=>Some(Key::Up),VK_DOWN=>Some(Key::Down),
        VK_HOME=>Some(Key::Home),VK_END=>Some(Key::End),VK_PRIOR=>Some(Key::PageUp),VK_NEXT=>Some(Key::PageDown),
        VK_TAB=>Some(if shift{Key::BackTab}else{Key::Tab}),VK_RETURN=>Some(Key::Enter),
        VK_ESCAPE=>Some(Key::Escape),_=>None,
    }
}
fn point_from(l:LPARAM)->Point {
    Point{x:(l as u16 as i16) as i32,y:((l as u32>>16) as u16 as i16) as i32}
}

/// One future modeless host; only the Hub owns it. A Hub may keep
/// Option<OverviewHost>, call handle_message before regular dispatch, and
/// drop the host when is_open() is false. Do not retain it after Hub exit.
/// This module needs the tested view's explicit read-only constructor.
pub struct OverviewHost {
    owner:HWND,
    window:Option<Window>,
    renderer:Option<OverviewRenderer>,
    view:Option<OverviewView>,
    authority:SnapshotStamp,
    stale:Option<StaleReason>,
    rendered_surface:Option<Surface>,
    layout_dirty:bool,
    // These are dropped after renderer/window; COM ref-count balanced on
    // the same UI thread. Raw HWND/COM fields keep this type non-Send.
    _sta:Sta,
    _token:OpenToken,
}
impl OverviewHost{
    /// Safety: call only from explicit local UI action in the verified
    /// control hub's own thread after authenticated typed snapshot retrieval.
    /// This method verifies the caller window identity and local foreground;
    /// the future transport must independently establish snapshot authority.
    pub unsafe fn open_from_hub(owner:HWND,snapshot:Snapshot)->Result<Self,String>{
        if !hub_valid(owner)||IsWindowVisible(owner)==0||GetForegroundWindow()!=owner{
            return Err("Open Overview from the foreground Hoek Control Hub.".into());
        }
        let authority=SnapshotStamp::from(&snapshot);
        let view=OverviewView::new_read_only(snapshot).map_err(|e|format!("Invalid overview geometry: {e:?}"))?;
        let token=OpenToken::take()?;
        let sta=Sta::enter()?;
        let _dpi=DpiScope::enter()?;
        let instance=GetModuleHandleW(null());
        register_class(instance)?;
        let renderer=OverviewRenderer::new().map_err(|hr|format!("Overview rendering unavailable (0x{:08X}).",hr as u32))?;
        let (x,y,w,h)=initial_bounds(owner)?;
        let hwnd=CreateWindowExW(0,wide(CLASS).as_ptr(),wide(TITLE).as_ptr(),WS_OVERLAPPEDWINDOW,
            x,y,w,h,owner,null_mut(),instance,null_mut());
        if hwnd.is_null(){return Err(last());}
        let mut host=Self{owner,window:Some(Window{hwnd}),renderer:Some(renderer),
            view:Some(view),authority,stale:None,rendered_surface:None,layout_dirty:true,
            _sta:sta,_token:token};
        if !host.is_open(){return Err("Overview owner disappeared.".into());}
        ShowWindow(hwnd,SW_SHOWNORMAL);
        // Best effort, only because the user clicked Open in the foreground
        // hub. The OS is never forced to hand out foreground access.
        if GetForegroundWindow()==owner{SetForegroundWindow(hwnd);}
        if GetForegroundWindow()==hwnd{SetFocus(hwnd);}
        host.paint()?;
        Ok(host)
    }
    fn hwnd(&self)->Option<HWND>{self.window.as_ref().map(|w|w.hwnd)}
    pub fn is_open(&self)->bool{unsafe{self.hwnd().is_some_and(|h|hub_valid(self.owner)&&own_overview(h,self.owner))}}
    /// Future native accessibility adapter may read the validated local
    /// control descriptors. Do not retain them after update/resize/close.
    /// No UI Automation provider is attached in this milestone.
    pub fn frame_for_accessibility(&self)->Option<&crate::overview_view::Frame>{
        let h=self.hwnd()?;
        if !self.is_open()||self.stale.is_some()||self.layout_dirty{return None;}
        let _dpi=unsafe{DpiScope::enter()}.ok()?;
        let current=unsafe{surface(h)}.ok()??;
        if self.rendered_surface!=Some(current)||current.width>32767||current.height>32767{return None;}
        self.view.as_ref().and_then(OverviewView::frame)
    }
    pub fn close(&mut self){
        self.view=None;self.renderer=None;self.rendered_surface=None;
        drop(self.window.take());
    }
    unsafe fn title(&self){
        if let Some(h)=self.hwnd().filter(|h|own_overview(*h,self.owner)){
            let title=if self.stale.is_some(){"Hoek overview — stale / read-only"}else{TITLE};
            SetWindowTextW(h,wide(title).as_ptr());
        }
    }
    fn enter_stale(&mut self,reason:StaleReason){
        // Drop the former geometry, hit map, selection and pending intent.
        self.view=None;self.stale=Some(reason);self.layout_dirty=true;self.rendered_surface=None;
        unsafe{self.title();}
    }
    /// Hub calls on verified transport loss. Old geometry is discarded, not
    /// retained under a dim overlay. The window stays ordinary and closable.
    pub fn mark_stale(&mut self,reason:StaleReason)->Result<(),String>{
        if !self.is_open(){self.close();return Ok(());}
        self.enter_stale(reason);
        self.paint()
    }
    /// Verified same-instance snapshots only. New manager instance requires
    /// closing and explicitly reopening from the Hub after authentication.
    /// While stale, an equal/older revision cannot resurrect old geometry.
    pub fn update_snapshot(&mut self,snapshot:Snapshot)->Result<(),String>{
        if !self.is_open(){self.close();return Err("Overview is no longer open.".into());}
        let stamp=SnapshotStamp::from(&snapshot);
        if stamp.instance()!=self.authority.instance()||stamp.revision()<self.authority.revision()
            ||(self.view.is_none()&&stamp.revision()<=self.authority.revision()){
            self.enter_stale(StaleReason::SnapshotRejected);self.paint()?;
            return Err("Overview snapshot was stale or came from a different manager.".into());
        }
        let update=if let Some(view)=self.view.as_mut(){
            view.update_snapshot(snapshot).map(|changed|(changed,None))
        }else{
            OverviewView::new_read_only(snapshot).map(|view|(true,Some(view)))
        };
        match update{
            Ok((changed,new_view))=>{
                if let Some(view)=new_view{self.view=Some(view);}
                if changed{
                    self.authority=stamp;self.stale=None;self.layout_dirty=true;
                    self.rendered_surface=None;unsafe{self.title();}
                    self.paint()?;
                }
                Ok(())
            }
            Err(e)=>{
                self.enter_stale(StaleReason::SnapshotRejected);self.paint()?;
                Err(format!("Overview snapshot rejected: {e:?}"))
            }
        }
    }
    fn paint(&mut self)->Result<(),String>{
        let result=unsafe{self.paint_inner()};
        if result.is_err(){self.close();}
        result
    }
    unsafe fn paint_inner(&mut self)->Result<(),String>{
        if !self.is_open(){self.close();return Ok(());}
        let _dpi=DpiScope::enter()?;
        let h=self.hwnd().ok_or("Overview window unavailable.")?;
        let Some(s)=surface(h)? else{
            self.rendered_surface=None;self.layout_dirty=true;
            if let Some(view)=self.view.as_mut(){view.cancel_pointer();}
            return Ok(());
        };
        let rebuild=self.layout_dirty||self.rendered_surface!=Some(s);
        let mut local_status=None;
        // Win32 LPARAM pointer positions are signed 16-bit. Do not render
        // actionable hit rectangles at a size that could alias these coords.
        if s.width>32767||s.height>32767{local_status=Some("Window dimensions exceed overview input limits.");}
        else if rebuild{
            if let Some(view)=self.view.as_mut(){
                match view.render(s.rect(),s.dpi){
                    Ok(_)=>{},
                    Err(ViewError::ViewportTooSmall)=>local_status=Some("Enlarge this window to see the schematic."),
                    Err(_)=>{
                        self.enter_stale(StaleReason::SnapshotRejected);
                    }
                }
            }
        }
        self.layout_dirty=false;self.rendered_surface=Some(s);
        let fallback;
        let ops=if let Some(message)=self.stale.map(StaleReason::message).or(local_status){
            fallback=status_draw(s,message);&fallback[..]
        }else if let Some(frame)=self.view.as_ref().and_then(OverviewView::frame){
            &frame.draw[..]
        }else{
            fallback=status_draw(s,"Enlarge this window to see the schematic.");&fallback[..]
        };
        self.renderer.as_mut().ok_or("Overview renderer unavailable.")?
            .paint(h,s.size(),s.dpi,ops).map_err(|hr|format!("Overview rendering failed (0x{:08X}); the preview was closed.",hr as u32))
    }
    /// Input must see the exact current physical frame and own foreground.
    /// A geometry/DPI change discards the queued click and redraws instead.
    unsafe fn input_ready(&mut self)->Result<bool,String>{
        let Some(h)=self.hwnd() else{return Ok(false);};
        if GetForegroundWindow()!=h||GetFocus()!=h{return Ok(false);}
        let _dpi=DpiScope::enter()?;
        let current=surface(h)?;
        if self.layout_dirty||self.rendered_surface!=current{
            if let Some(view)=self.view.as_mut(){view.cancel_pointer();}
            self.layout_dirty=true;self.paint()?;return Ok(false);
        }
        Ok(current.is_some_and(|s|s.width<=32767&&s.height<=32767)
            &&self.stale.is_none()&&self.view.as_ref().and_then(OverviewView::frame).is_some())
    }
    fn handle_outcome(&mut self,result:Result<Outcome,ViewError>)->Result<(),String>{
        match result{
            Ok(Outcome::Unchanged)=>Ok(()),
            Ok(Outcome::Redraw)=>{self.layout_dirty=true;self.paint()},
            Ok(Outcome::Close)=>{self.close();Ok(())}
            // Defense in depth: no manager invocation exists in this
            // prototype even if the pure view regressed or was miswired.
            Ok(Outcome::RequestActivation(_))=>{
                self.enter_stale(StaleReason::SnapshotRejected);self.paint()?;
                Err("Read-only overview refused an unexpected activation request.".into())
            }
            Err(ViewError::StaleFrame)=>{self.layout_dirty=true;self.paint()},
            Err(e)=>{self.enter_stale(StaleReason::SnapshotRejected);self.paint()?;
                Err(format!("Overview input rejected: {e:?}"))}
        }
    }
    /// Hub calls before TranslateMessage/DispatchMessage. Return true when
    /// consumed; never consume input for another HWND or the whole app.
    /// Local input is handled in the owning loop, not a mutable WndProc ref.
    pub unsafe fn handle_message(&mut self,msg:&MSG)->Result<bool,String>{
        if !self.is_open(){self.close();return Ok(false);}
        let hwnd=self.hwnd().ok_or("Overview window unavailable.")?;
        if msg.hwnd!=hwnd{return Ok(false);}
        match msg.message{
            ACTION=>{
                match msg.wParam{
                    PAINT=>self.paint()?,
                    LAYOUT=>{self.layout_dirty=true;self.paint()?;}
                    CLOSE=>self.close(),
                    CANCEL=>if let Some(v)=self.view.as_mut(){v.cancel_pointer();},
                    _=>{}
                }
                Ok(true)
            }
            WM_CLOSE=>{self.close();Ok(true)}
            WM_KEYDOWN=>{
                let Some(key)=key_for(msg.wParam,GetKeyState(VK_SHIFT)<0) else{return Ok(false);};
                // Escape closes even with stale/empty/invalid frame, but
                // only the actual foreground overview window handles it.
                if key==Key::Escape{
                    if GetForegroundWindow()==hwnd{self.close();}
                    return Ok(true);
                }
                if !self.input_ready()?{return Ok(true);}
                let view=self.view.as_mut().ok_or("Missing overview model.")?;
                let stamp=view.frame().ok_or("Missing overview frame.")?.stamp;
                let result=view.key(stamp,key);
                self.handle_outcome(result)?;Ok(true)
            }
            WM_LBUTTONDOWN=>{
                if self.input_ready()?{
                    let view=self.view.as_mut().ok_or("Missing overview model.")?;
                    let stamp=view.frame().ok_or("Missing overview frame.")?.stamp;
                    if view.pointer_down(stamp,point_from(msg.lParam)).is_ok(){SetCapture(hwnd);}
                }
                Ok(true)
            }
            WM_LBUTTONUP=>{
                let ready=self.input_ready()?;
                let result=if ready{
                    let view=self.view.as_mut().ok_or("Missing overview model.")?;
                    let stamp=view.frame().ok_or("Missing overview frame.")?.stamp;
                    Some(view.pointer_up(stamp,point_from(msg.lParam)))
                }else{None};
                if GetCapture()==hwnd{ReleaseCapture();}
                if let Some(result)=result{self.handle_outcome(result)?;}
                else if let Some(view)=self.view.as_mut(){view.cancel_pointer();}
                Ok(true)
            }
            _=>Ok(false),
        }
    }
}
impl Drop for OverviewHost{
    fn drop(&mut self){self.close();}
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn only_overview_keys_and_signed_pointer_coordinates(){
        assert_eq!(key_for(VK_LEFT as usize,false),Some(Key::Left));
        assert_eq!(key_for(VK_TAB as usize,true),Some(Key::BackTab));
        assert_eq!(key_for(VK_RETURN as usize,false),Some(Key::Enter));
        assert_eq!(key_for(VK_ESCAPE as usize,false),Some(Key::Escape));
        assert_eq!(key_for(VK_LWIN as usize,false),None);
        assert_eq!(key_for(VK_F4 as usize,false),None);
        let packed=(((-12i16 as u16 as u32)<<16)|(-4i16 as u16 as u32)) as LPARAM;
        assert_eq!(point_from(packed),Point{x:-4,y:-12});
    }
    #[test]
    fn stale_status_has_no_prior_geometry_and_stays_bounded(){
        for s in [Surface{width:1,height:1,dpi:96},Surface{width:640,height:400,dpi:144}]{
            let draw=status_draw(s,StaleReason::ManagerUnavailable.message());
            assert!(draw.iter().all(|d|match d{
                Draw::Fill{rect,..}|Draw::Text{rect,..}=>rect.width>0&&rect.height>0&&s.rect().contains_rect(*rect),
                Draw::Stroke{..}=>false,
            }));
            assert!(draw.iter().any(|d|matches!(d,Draw::Text{text,..}if text.contains("read-only"))));
        }
    }
}
