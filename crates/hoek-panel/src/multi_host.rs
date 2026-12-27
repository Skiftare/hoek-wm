//! Phase A multi-monitor panel host. All taskbar replacement is forbidden
//! on this path. One hidden legacy-stop-compatible host and independent
//! visible per-output AppBars own the same process, thread and D2D factory.
use super::*;
use super::monitor_native as display;
use crate::monitor_model::{self as model, MonitorId, Effect, Event};
use hoek_config::monitor_prefs::MonitorPrefs;
use std::{collections::BTreeMap, sync::atomic::AtomicUsize};
use winapi::shared::minwindef::HINSTANCE;

const BAR_CLASS:&str="HoekPanelBarWindow.v2";
const BAR_READY:&str="Hoek.PanelBarReady.v2";
const BAR_BOTTOM:&str="Hoek.PanelBarBottom.v2";
const BAR_MONITOR:&str="Hoek.PanelBarMonitor.v2";
const BAR_GENERATION:&str="Hoek.PanelBarGeneration.v2";
const HOST_PROTOCOL:&str="Hoek.MultiPanelHost.v2";
const HOST_GENERATION:&str="Hoek.PanelGeneration.v2";
const HOST_EXPECTED:&str="Hoek.PanelExpectedCount.v2";
const HOST_READY_COUNT:&str="Hoek.PanelReadyCount.v2";
const HOST_COVERAGE:&str="Hoek.PanelCoverageReady.v2";
const WORK:u32=WM_APP+201;
const EV_DISPLAY:u32=WM_APP+202;
const EV_EXPLORER:u32=WM_APP+203;
const EV_DPI:u32=WM_APP+204;
const EV_POSITION:u32=WM_APP+205;
const EV_POSITION_ALL:u32=WM_APP+206;
const EV_STATUS:u32=WM_APP+207;
const EV_CLOCK:u32=WM_APP+208;
const EV_PAINT:u32=WM_APP+209;
const EV_HOVER:u32=WM_APP+210;
const EV_LEAVE:u32=WM_APP+211;
const EV_PRESS:u32=WM_APP+212;
const EV_CLICK:u32=WM_APP+213;
const EV_MENU:u32=WM_APP+214;
const EV_WINDOWPOS:u32=WM_APP+215;
const EV_FULLSCREEN:u32=WM_APP+216;
const EV_ARRANGE:u32=WM_APP+217;
const EV_GONE:u32=WM_APP+218;
static HOST:AtomicUsize=AtomicUsize::new(0);

unsafe fn notify(event:u32,bar:HWND,arg:LPARAM)->LRESULT {
    let host=HOST.load(Relaxed) as HWND;
    if !host.is_null()&&PostMessageW(host,event,bar as WPARAM,arg)==0 {
        // Losing a topology/ownership invalidation is unsafe; quit this
        // UI thread and let the owned AppBar destructors release reservations.
        if matches!(event,EV_DISPLAY|EV_EXPLORER|EV_DPI|EV_GONE){PostQuitMessage(0);}
    }
    0
}
unsafe fn clear_bar_props(hwnd:HWND) {
    for key in [BAR_READY,BAR_BOTTOM,BAR_MONITOR,BAR_GENERATION] {
        RemovePropW(hwnd,wide(key).as_ptr());
    }
}
unsafe extern "system" fn host_proc(hwnd:HWND,msg:UINT,w:WPARAM,l:LPARAM)->LRESULT {
    if msg>=0xC000 && msg==EXPLORER_RESTART.load(Relaxed) {
        return notify(EV_EXPLORER,null_mut(),0);
    }
    if msg>=0xC000 && (msg==WS_CHANGE.load(Relaxed)||msg==STATUS_CHANGE.load(Relaxed)) {
        return notify(EV_STATUS,null_mut(),0);
    }
    match msg {
        WM_DISPLAYCHANGE=>notify(EV_DISPLAY,null_mut(),0),
        // Work-area notification is often an echo of our own ABM_SETPOS.
        // Query actual geometry without unconditionally bumping topology.
        WM_SETTINGCHANGE=>notify(EV_POSITION_ALL,null_mut(),0),
        WM_TIMECHANGE|WM_POWERBROADCAST=>{notify(EV_CLOCK,null_mut(),0);1}
        WM_TIMER if w==1=>notify(EV_CLOCK,null_mut(),0),
        // Keep the unique stop HWND discoverable until message_loop has
        // released every AppBar and state destructor has finished. Native
        // close_component waits for the verified host process, not a vanished
        // controller HWND while its work-area reservations are still live.
        WM_CLOSE=>{PostQuitMessage(0);0}
        WM_DESTROY=>{
            KillTimer(hwnd,1);
            for key in [HOST_PROTOCOL,HOST_GENERATION,HOST_EXPECTED,HOST_READY_COUNT,HOST_COVERAGE] {
                RemovePropW(hwnd,wide(key).as_ptr());
            }
            PostQuitMessage(0);0
        }
        _=>DefWindowProcW(hwnd,msg,w,l),
    }
}
unsafe extern "system" fn bar_proc(hwnd:HWND,msg:UINT,w:WPARAM,l:LPARAM)->LRESULT {
    match msg {
        WM_MOUSEACTIVATE=>MA_NOACTIVATE as isize,
        WM_ERASEBKGND=>1,
        WM_PAINT=>{
            let mut ps=zeroed();BeginPaint(hwnd,&mut ps);EndPaint(hwnd,&ps);
            notify(EV_PAINT,hwnd,0)
        }
        WM_MOUSEMOVE=>notify(EV_HOVER,hwnd,l),
        WM_MOUSELEAVE=>notify(EV_LEAVE,hwnd,0),
        WM_LBUTTONDOWN=>notify(EV_PRESS,hwnd,l),
        WM_LBUTTONUP=>notify(EV_CLICK,hwnd,l),
        WM_RBUTTONUP=>notify(EV_MENU,hwnd,0),
        WM_DPICHANGED=>notify(EV_DPI,hwnd,0),
        WM_SIZE|WM_THEMECHANGED=>notify(EV_PAINT,hwnd,0),
        WM_WINDOWPOSCHANGED=>{
            notify(EV_WINDOWPOS,hwnd,0);
            DefWindowProcW(hwnd,msg,w,l)
        }
        WM_ACTIVATE=>{
            // Activation only arises from the deliberate context menu.
            let mut data=bar(hwnd);
            data.lParam=(w&0xffff!=WA_INACTIVE as usize) as isize;
            SHAppBarMessage(ABM_ACTIVATE,&mut data);0
        }
        APPBAR=>match w as u32 {
            ABN_POSCHANGED=>notify(EV_POSITION,hwnd,0),
            ABN_FULLSCREENAPP=>notify(EV_FULLSCREEN,hwnd,l),
            ABN_WINDOWARRANGE=>notify(EV_ARRANGE,hwnd,l),
            _=>0,
        },
        WM_CLOSE=>{
            let host=HOST.load(Relaxed) as HWND;
            if !host.is_null(){PostMessageW(host,WM_CLOSE,0,0);}
            0
        }
        WM_DESTROY=>{
            clear_bar_props(hwnd);
            // Fallback when Windows destroys the HWND unexpectedly. The
            // normal owned-bar drop unregisters before closing the window.
            SHAppBarMessage(ABM_REMOVE,&mut bar(hwnd));
            notify(EV_GONE,hwnd,0)
        }
        _=>DefWindowProcW(hwnd,msg,w,l),
    }
}
unsafe fn register_class(name:&str,proc:WNDPROC,instance:HINSTANCE)->Result<(),String> {
    let name=wide(name);
    let mut wc:WNDCLASSW=zeroed();
    wc.lpfnWndProc=proc;wc.hInstance=instance;wc.hCursor=LoadCursorW(null_mut(),IDC_ARROW);
    wc.lpszClassName=name.as_ptr();
    if RegisterClassW(&wc)==0 {return Err(last());}
    Ok(())
}
unsafe fn owned_bar(hwnd:HWND)->bool {
    if hwnd.is_null() || IsWindow(hwnd)==0 || hwnd_pid(hwnd)!=std::process::id(){return false;}
    let mut name=[0u16;64];
    let len=GetClassNameW(hwnd,name.as_mut_ptr(),name.len() as i32);
    len>0 && String::from_utf16_lossy(&name[..len as usize])==BAR_CLASS
}
fn checked_handle(value:u64)->Result<HANDLE,String> {
    let v=usize::try_from(value).map_err(|_|"Panel metadata outside pointer range")?;
    if v==0 {Err("Panel metadata must be nonzero".into())} else {Ok(v as HANDLE)}
}
unsafe fn set_scalar(hwnd:HWND,key:&str,value:u64)->Result<(),String> {
    if SetPropW(hwnd,wide(key).as_ptr(),checked_handle(value)?)==0 {
        return Err(format!("Could not publish panel state: {key}"));
    }
    Ok(())
}

struct Snapshot {
    workspace:layout::WorkspaceView,
    focused:Option<(MonitorId,String)>,
    clock:String,
    date:String,
    battery:Option<String>,
    widget_facts:crate::widget_panel_bridge::Facts,
}
unsafe fn read_snapshot(controller:&mut Option<Peer>)->Snapshot {
    if controller.is_none(){
        *controller=Peer::open(app_window(CONTROLLER),&["hoek-wm.exe","hoek-session.exe"]);
    }
    let wm=controller.as_ref().filter(|p|p.live_window()).map_or(null_mut(),|p|p.hwnd);
    let mut now:SYSTEMTIME=zeroed();GetLocalTime(&mut now);
    let clock=format!("{:02}:{:02}",now.wHour,now.wMinute);
    let date=format!("{:04}-{:02}-{:02}",now.wYear,now.wMonth,now.wDay);
    let mut power:SYSTEM_POWER_STATUS=zeroed();
    let power_ok=GetSystemPowerStatus(&mut power)!=0;
    let battery=(power_ok && power.BatteryFlag!=255 &&
        power.BatteryFlag&128==0 && power.BatteryLifePercent<=100)
        .then(||format!("BAT  {}%",power.BatteryLifePercent));
    if wm.is_null(){
        let workspace=layout::WorkspaceView::Unknown;
        let widget_facts=crate::widget_panel_bridge::local_facts(false,workspace,None,
            now.wYear,now.wMonth,now.wDay,now.wHour,now.wMinute,power_ok,power.BatteryFlag,power.BatteryLifePercent);
        return Snapshot{workspace,focused:None,clock,date,battery,widget_facts};
    }
    let backend=GetPropW(wm,wide("Hoek.DesktopBackend").as_ptr()) as usize;
    let active=GetPropW(wm,wide("Hoek.ActiveWorkspace").as_ptr()) as usize;
    let count=GetPropW(wm,wide("Hoek.WorkspaceCount").as_ptr()) as usize;
    let workspace=layout::WorkspaceView::from_ipc(backend,active,count);
    let key=wide("Hoek.FocusedWindow");let pid_key=wide("Hoek.FocusedPid");
    let hwnd=GetPropW(wm,key.as_ptr()) as HWND;
    let pid=GetPropW(wm,pid_key.as_ptr()) as usize;
    let focused=if !hwnd.is_null()&&IsWindow(hwnd)!=0&&GetForegroundWindow()==hwnd
        &&layout::matches_focused_pid(pid,hwnd_pid(hwnd)) {
        let monitor=display::monitor_of(hwnd);
        let mut title=[0u16;257];let len=GetWindowTextW(hwnd,title.as_mut_ptr(),title.len() as i32);
        if monitor!=0&&len>0&&GetForegroundWindow()==hwnd&&display::monitor_of(hwnd)==monitor
            &&layout::matches_focused_pid(pid,hwnd_pid(hwnd))
            &&GetPropW(wm,key.as_ptr()) as HWND==hwnd&&GetPropW(wm,pid_key.as_ptr()) as usize==pid {
            Some((monitor,String::from_utf16_lossy(&title[..len as usize])))
        }else{None}
    }else{None};
    // Native desktop is a shared global fact. The current IPC does not
    // report per-monitor managed counts; no local count is invented. Verify
    // the already-held controller peer again after scalar reads.
    let peer_verified=controller.as_ref().is_some_and(|p|p.hwnd==wm&&p.live_window());
    let (workspace,focused)=if peer_verified{(workspace,focused)}else{(layout::WorkspaceView::Unknown,None)};
    let widget_facts=crate::widget_panel_bridge::local_facts(peer_verified,workspace,None,
        now.wYear,now.wMonth,now.wDay,now.wHour,now.wMinute,power_ok,power.BatteryFlag,power.BatteryLifePercent);
    Snapshot{workspace,focused,clock,date,battery,widget_facts}
}

unsafe fn work_excludes(output:MonitorId,bar_rect:model::Rect,edge:model::Edge)->Result<bool,String> {
    let (_,work)=display::live_rects(output)?;
    Ok(match edge {
        model::Edge::Top=>work.top>=bar_rect.bottom,
        model::Edge::Bottom=>work.bottom<=bar_rect.top,
    })
}

struct OwnedBar {
    hwnd:HWND,
    output:MonitorId,
    generation:u64,
    cfg:Config,
    renderer:Renderer,
    registered:bool,
    painted:bool,
    hidden_for_arrange:bool,
    fullscreen:bool,
    last_rect:Option<model::Rect>,
    last_query:Option<model::Rect>,
    hot:layout::Hot,
    pressed:layout::Hot,
    tracking:bool,
}
impl Drop for OwnedBar {
    fn drop(&mut self) {
        unsafe{
            if owned_bar(self.hwnd) {
                clear_bar_props(self.hwnd);
                if self.registered{SHAppBarMessage(ABM_REMOVE,&mut bar(self.hwnd));}
                DestroyWindow(self.hwnd);
            }
        }
    }
}
impl OwnedBar {
    unsafe fn create(monitor:&model::Monitor,generation:u64,cfg:&Config,factory:&Renderer,
        instance:HINSTANCE,status:&Snapshot)->Result<Self,String> {
        let h=CreateWindowExW(WS_EX_TOOLWINDOW|WS_EX_NOACTIVATE,wide(BAR_CLASS).as_ptr(),
            wide("Hoek panel").as_ptr(),WS_POPUP,monitor.bounds.left,monitor.bounds.top,1,1,
            null_mut(),null_mut(),instance,null_mut());
        if h.is_null(){return Err(last());}
        let mut this=Self{hwnd:h,output:monitor.runtime_id,generation,cfg:cfg.clone(),renderer:factory.fork(),
            registered:false,painted:false,hidden_for_arrange:false,fullscreen:false,last_rect:None,last_query:None,
            hot:layout::Hot::None,pressed:layout::Hot::None,tracking:false};
        this.refresh(monitor,generation,false,status)?;
        Ok(this)
    }
    unsafe fn update_config(&mut self,monitor:&model::Monitor)->Result<(),String> {
        let model::PanelPolicy::Enabled{edge,height_dip}=monitor.policy else{return Err("Cannot place a disabled panel.".into());};
        self.cfg.panel.enabled=true;
        self.cfg.panel.edge=match edge{model::Edge::Top=>Edge::Top,model::Edge::Bottom=>Edge::Bottom};
        self.cfg.panel.height_px=height_dip;
        Ok(())
    }
    unsafe fn register(&mut self,reregister:bool)->Result<(),String> {
        if self.registered && !reregister {return Ok(());}
        if self.registered {SHAppBarMessage(ABM_REMOVE,&mut bar(self.hwnd));}
        self.registered=false;self.last_rect=None;self.last_query=None;
        let mut data=bar(self.hwnd);data.uCallbackMessage=APPBAR;
        // Only a bounded initial/restart retry, never a polling loop.
        if SHAppBarMessage(ABM_NEW,&mut data)==0 {
            if SHAppBarMessage(ABM_NEW,&mut data)==0 {return Err("Explorer rejected a Hoek AppBar. Native taskbars remain unchanged.".into());}
        }
        self.registered=true;Ok(())
    }
    unsafe fn refresh(&mut self,monitor:&model::Monitor,generation:u64,reregister:bool,
        status:&Snapshot)->Result<(),String> {
        if !owned_bar(self.hwnd)||self.output!=monitor.runtime_id{return Err("Hoek bar identity changed.".into());}
        clear_bar_props(self.hwnd);self.generation=generation;
        self.update_config(monitor)?;
        self.hot=layout::Hot::None;self.pressed=layout::Hot::None;
        // Retained HWND may occupy the old coordinates after a primary change
        // or hotplug. Hide only our bar, move a small hidden probe to the
        // intended output, and verify DPI before requesting the new edge.
        let moved=display::monitor_of(self.hwnd)!=self.output||GetDpiForWindow(self.hwnd)!=monitor.dpi;
        if moved{
            ShowWindow(self.hwnd,SW_HIDE);
            if self.registered{SHAppBarMessage(ABM_REMOVE,&mut bar(self.hwnd));}
            self.registered=false;self.last_rect=None;self.last_query=None;
            if SetWindowPos(self.hwnd,null_mut(),monitor.bounds.left,monitor.bounds.top,1,1,
                SWP_NOZORDER|SWP_NOACTIVATE)==0 {return Err(last());}
        }
        if display::monitor_of(self.hwnd)!=self.output||GetDpiForWindow(self.hwnd)!=monitor.dpi {
            return Err("Display/DPI changed while preparing a Hoek bar.".into());
        }
        self.register(reregister||moved)?;
        self.position(monitor)?;
        if !self.hidden_for_arrange{ShowWindow(self.hwnd,SW_SHOWNOACTIVATE);self.paint(status)?;}
        Ok(())
    }
    unsafe fn position(&mut self,monitor:&model::Monitor)->Result<bool,String> {
        if !self.registered || !owned_bar(self.hwnd){return Err("Hoek bar is not registered.".into());}
        let (live_bounds,_fresh_work)=display::live_rects(self.output)?;
        if live_bounds!=monitor.bounds || GetDpiForWindow(self.hwnd)!=monitor.dpi {
            return Err("Display geometry changed during AppBar positioning.".into());
        }
        let proposed=model::proposed_rect(live_bounds,monitor.dpi,monitor.policy)
            .ok_or("Invalid panel thickness for this display.")?;
        let model::PanelPolicy::Enabled{edge,height_dip}=monitor.policy else{return Err("Panel disabled.".into());};
        let h=model::thickness_px(height_dip,monitor.dpi).ok_or("Invalid panel DPI.")?;
        let mut data=bar(self.hwnd);
        data.uEdge=if edge==model::Edge::Bottom{ABE_BOTTOM}else{ABE_TOP};
        data.rc=display::win_rect(proposed);
        if SHAppBarMessage(ABM_QUERYPOS,&mut data)==0{return Err("Explorer rejected Hoek bar position.".into());}
        if edge==model::Edge::Bottom {
            data.rc.top=data.rc.bottom.checked_sub(h).ok_or("Panel rectangle overflow.")?;
        }else{
            data.rc.bottom=data.rc.top.checked_add(h).ok_or("Panel rectangle overflow.")?;
        }
        let query=display::model_rect(data.rc);
        if !live_bounds.contains(query){return Err("No room on the intended display for this Hoek bar.".into());}
        let mut actual:RECT=zeroed();
        if self.last_query==Some(query)&&GetWindowRect(self.hwnd,&mut actual)!=0
            &&self.last_rect==Some(display::model_rect(actual))
            &&work_excludes(self.output,display::model_rect(actual),edge)? {
            return Ok(false);
        }
        clear_bar_props(self.hwnd);
        if SHAppBarMessage(ABM_SETPOS,&mut data)==0{return Err("Explorer rejected Hoek AppBar reservation.".into());}
        let committed=display::model_rect(data.rc);
        if !live_bounds.contains(committed){return Err("Explorer returned invalid AppBar bounds.".into());}
        let width=committed.right.checked_sub(committed.left).ok_or("Panel width overflow.")?;
        let height=committed.bottom.checked_sub(committed.top).ok_or("Panel height overflow.")?;
        let z=if self.fullscreen{HWND_BOTTOM}else{HWND_TOPMOST};
        if SetWindowPos(self.hwnd,z,committed.left,committed.top,width,height,SWP_NOACTIVATE)==0{return Err(last());}
        if GetWindowRect(self.hwnd,&mut actual)==0||display::model_rect(actual)!=committed
            ||display::monitor_of(self.hwnd)!=self.output||GetDpiForWindow(self.hwnd)!=monitor.dpi {
            return Err("Hoek bar did not land on the approved display rectangle.".into());
        }
        // Verify the live per-output reservation rather than assuming SETPOS
        // succeeded. Allow a single bounded settling delay on real changes.
        let _=display::live_rects(self.output)?;
        // Some Shell versions settle the reserved area when the bar becomes
        // visible. The ready check below must verify this before publication.
        self.last_query=Some(query);self.last_rect=Some(committed);self.painted=false;
        Ok(true)
    }
    unsafe fn dimensions(&self)->(u32,u32,u32) {
        let mut r:RECT=zeroed();GetClientRect(self.hwnd,&mut r);
        ((r.right-r.left).max(0) as u32,(r.bottom-r.top).max(0) as u32,GetDpiForWindow(self.hwnd).max(1))
    }
    unsafe fn action_at(&self,param:LPARAM)->layout::Hot {
        let(w,h,d)=self.dimensions();
        let x=(param as u16 as i16) as f32*96./d as f32;
        let y=((param as u32>>16) as u16 as i16) as f32*96./d as f32;
        layout::action_at(w as f32*96./d as f32,h as f32*96./d as f32,x,y)
    }
    unsafe fn paint(&mut self,status:&Snapshot)->Result<(),String> {
        if self.hidden_for_arrange {self.painted=false;return Ok(());}
        if !owned_bar(self.hwnd)||IsWindowVisible(self.hwnd)==0{return Err("Hoek bar is not visible.".into());}
        let(w,h,d)=self.dimensions();
        if w==0||h==0{return Err("Hoek bar has no drawable area.".into());}
        if !self.painted||GetPropW(self.hwnd,wide(BAR_READY).as_ptr()) as usize!=1 {
            let approved=self.last_rect.ok_or("Missing approved AppBar rectangle.")?;
            let edge=if self.cfg.panel.edge==Edge::Bottom{model::Edge::Bottom}else{model::Edge::Top};
            if !work_excludes(self.output,approved,edge)? {
                std::thread::sleep(std::time::Duration::from_millis(12));
                if !work_excludes(self.output,approved,edge)? {
                    return Err("Windows did not reserve the Hoek AppBar work area; releasing panel.".into());
                }
            }
        }
        let focused=status.focused.as_ref().filter(|(output,_)|*output==self.output).map(|(_,title)|title.as_str());
        for _ in 0..2 {
            match self.renderer.paint(self.hwnd,(w,h),d,&self.cfg,status.workspace,None,
                focused,&status.clock,&status.date,status.battery.as_deref(),status.widget_facts,self.hot) {
                Ok(())=>{
                    self.painted=true;
                    self.publish_ready()?;
                    return Ok(());
                }
                Err(hr) if hr as u32==0x8899_000C=>self.renderer.forget_target(),
                Err(hr)=>return Err(format!("Hoek display render failed (0x{:08X}). Native taskbars remain unchanged.",hr as u32)),
            }
        }
        Err("Hoek display render target repeatedly lost; releasing AppBars.".into())
    }
    unsafe fn publish_ready(&self)->Result<(),String> {
        if !self.painted||!self.registered||self.hidden_for_arrange||IsWindowVisible(self.hwnd)==0 {
            clear_bar_props(self.hwnd);return Ok(());
        }
        clear_bar_props(self.hwnd);
        set_scalar(self.hwnd,BAR_MONITOR,self.output)?;
        set_scalar(self.hwnd,BAR_GENERATION,self.generation)?;
        if self.cfg.panel.edge==Edge::Bottom{set_scalar(self.hwnd,BAR_BOTTOM,1)?;}
        set_scalar(self.hwnd,BAR_READY,1)
    }
    unsafe fn evidence(&self)->model::BarEvidence {
        let mut r:RECT=zeroed();GetWindowRect(self.hwnd,&mut r);
        model::BarEvidence{output:self.output,actual_monitor:display::monitor_of(self.hwnd),
            hwnd:self.hwnd as usize as u64,generation:self.generation,rect:display::model_rect(r),
            dpi:GetDpiForWindow(self.hwnd),edge:if self.cfg.panel.edge==Edge::Bottom{model::Edge::Bottom}else{model::Edge::Top},
            owned:owned_bar(self.hwnd),ready_property:GetPropW(self.hwnd,wide(BAR_READY).as_ptr()) as usize==1,
            visible:IsWindowVisible(self.hwnd)!=0,registered:self.registered,painted:self.painted}
    }
}

// TrackPopupMenu has a nested modal loop. A temporary one-shot process
// wait cancels only our own menu if the verified daemon exits, so AppBar
// cleanup is not delayed until a user clicks outside.
#[link(name="kernel32")]
extern "system" {
    #[link_name="UnregisterWaitEx"]
    fn unregister_menu_wait(wait:HANDLE,completion:HANDLE)->i32;
}
unsafe extern "system" fn cancel_our_menu(context:*mut winapi::ctypes::c_void,_timed_out:u8) {
    let hwnd=context as HWND;
    if owned_bar(hwnd){PostMessageW(hwnd,WM_CANCELMODE,0,0);}
}
struct MenuWait(HANDLE);
impl Drop for MenuWait{
    fn drop(&mut self){
        unsafe{unregister_menu_wait(self.0,winapi::um::handleapi::INVALID_HANDLE_VALUE);}
    }
}
unsafe fn menu_wait(peer:&Peer,hwnd:HWND)->Option<MenuWait>{
    let mut wait:HANDLE=null_mut();
    let result=winapi::um::winbase::RegisterWaitForSingleObject(&mut wait,peer.process,
        Some(cancel_our_menu),hwnd as *mut winapi::ctypes::c_void,INFINITE,winapi::um::winnt::WT_EXECUTEONLYONCE);
    if result!=0&&!wait.is_null(){Some(MenuWait(wait))}else{None}
}

struct HostState {
    hwnd:HWND,
    instance:HINSTANCE,
    cfg:Config,
    path:Option<PathBuf>,
    prefs:MonitorPrefs,
    model:model::HostModel,
    bars:BTreeMap<MonitorId,OwnedBar>,
    factory:Renderer,
    controller:Option<Peer>,
    last_coverage:Option<model::Coverage>,
    closing:bool,
    recover_orphan:bool,
}
impl HostState {
    unsafe fn publish_coverage(&mut self)->Result<(),String> {
        if self.closing||IsWindow(self.hwnd)==0 {return Ok(());}
        let coverage=self.model.coverage();
        if self.last_coverage==Some(coverage){return Ok(());}
        RemovePropW(self.hwnd,wide(HOST_COVERAGE).as_ptr());
        // New status-only ABI. Never publish Hoek.PanelReady/Bottom on this
        // hidden host or allow it to satisfy 0.1.x taskbar replacement.
        set_scalar(self.hwnd,HOST_PROTOCOL,1)?;
        set_scalar(self.hwnd,HOST_GENERATION,coverage.generation)?;
        set_scalar(self.hwnd,HOST_EXPECTED,coverage.enabled_outputs as u64+1)?;
        set_scalar(self.hwnd,HOST_READY_COUNT,coverage.ready_outputs as u64+1)?;
        if coverage.all_enabled_ready{set_scalar(self.hwnd,HOST_COVERAGE,1)?;}
        self.last_coverage=Some(coverage);Ok(())
    }
    unsafe fn observe(&mut self,output:MonitorId)->Result<(),String> {
        let Some(evidence)=self.bars.get(&output).map(|b|b.evidence()) else{return Ok(());};
        let outcome=self.model.observe_bar(evidence);
        self.apply_effects(outcome.effects)?;
        match outcome.status {
            model::Observation::Accepted|model::Observation::Stale=>Ok(()),
            model::Observation::NotReady=>{
                if self.bars.get(&output).is_some_and(|b|!b.hidden_for_arrange) {
                    self.queue(Event::DisplayChanged)?;
                }
                Ok(())
            }
            other=>Err(format!("Hoek bar readiness verification failed: {other:?}")),
        }
    }
    unsafe fn apply_effects(&mut self,effects:Vec<Effect>)->Result<(),String> {
        let status=effects.iter().any(|e|matches!(e,Effect::CreateBar{..}|Effect::RefreshBar{..}))
            .then(||read_snapshot(&mut self.controller));
        let mut observed=Vec::new();
        for effect in effects {
            match effect {
                Effect::RevokeCoverage{generation}=>{
                    RemovePropW(self.hwnd,wide(HOST_COVERAGE).as_ptr());
                    for b in self.bars.values(){
                        if b.generation!=generation{clear_bar_props(b.hwnd);}
                    }
                    self.last_coverage=None;
                }
                // This host never enables replacement. If a future caller
                // violates that contract, close our bars and leave the
                // controller's explicit Recover/deactivate as authority.
                Effect::RestoreOwnedTaskbars=>return Err("Unexpected taskbar replacement state in keep-native multi-panel host.".into()),
                Effect::CreateBar{output,generation}=>{
                    let monitor=self.model.topology().get(output).cloned().ok_or("Missing display for bar creation.")?;
                    if self.bars.contains_key(&output){return Err("Duplicate Hoek AppBar creation refused.".into());}
                    let new=OwnedBar::create(&monitor,generation,&self.cfg,&self.factory,self.instance,
                        status.as_ref().ok_or("Missing panel status snapshot.")?)?;
                    self.bars.insert(output,new);
                    observed.push(output);
                }
                Effect::RefreshBar{output,hwnd,generation,reregister}=>{
                    let monitor=self.model.topology().get(output).cloned().ok_or("Missing display for bar refresh.")?;
                    let target=self.bars.get_mut(&output).ok_or("Missing owned bar for refresh.")?;
                    if target.hwnd as usize as u64!=hwnd {return Err("Hoek bar refresh identity changed.".into());}
                    target.refresh(&monitor,generation,reregister,status.as_ref().ok_or("Missing panel status snapshot.")?)?;
                    observed.push(output);
                }
                Effect::ReleaseOwnedBar{output,hwnd}=>{
                    if let Some(target)=self.bars.get(&output){
                        if target.hwnd as usize as u64!=hwnd{return Err("Hoek bar release identity changed.".into());}
                    }
                    drop(self.bars.remove(&output));
                }
                Effect::WakeHost=>{
                    if PostMessageW(self.hwnd,WORK,0,0)==0{return Err("Cannot queue Hoek panel reconciliation.".into());}
                }
                Effect::DropHost=>self.closing=true,
                Effect::RecoverTaskbarIfOrphan=>self.recover_orphan=true,
            }
        }
        // Post-commit evidence sees each actual AppBar's final rectangle.
        for output in observed {self.observe(output)?;}
        self.publish_coverage()
    }
    unsafe fn queue(&mut self,event:Event)->Result<(),String> {
        let effects=self.model.queue(event).map_err(|e|format!("Panel host state: {e:?}"))?;
        self.apply_effects(effects)
    }
    fn output_for(&self,hwnd:HWND)->Option<MonitorId> {
        self.bars.iter().find_map(|(&id,b)|(b.hwnd==hwnd).then_some(id))
    }
    unsafe fn input_output(&self,hwnd:HWND)->Option<MonitorId> {
        if owned_bar(hwnd){self.output_for(hwnd)}else{None}
    }
    unsafe fn work(&mut self)->Result<(),String> {
        let work=self.model.drain_work();
        if work.topology_refresh {
            // At most one extra fresh inventory when a display disappears
            // during enumeration. A second failure releases all own bars.
            let topology=display::snapshot(&self.cfg,&self.prefs,self.instance)
                .or_else(|_|display::snapshot(&self.cfg,&self.prefs,self.instance))?;
            let effects=self.model.apply_topology(&work,topology).map_err(|e|format!("Panel topology changed: {e:?}"))?;
            self.apply_effects(effects)?;
        }
        let mut repaint=work.repaint;
        for output in work.geometry_checks {
            let Some(monitor)=self.model.topology().get(output).cloned() else{continue;};
            let Some(target)=self.bars.get_mut(&output) else{continue;};
            let topology_changed=display::live_rects(output).map_or(true,|(bounds,_)|bounds!=monitor.bounds)
                ||display::monitor_of(target.hwnd)!=output||GetDpiForWindow(target.hwnd)!=monitor.dpi;
            if topology_changed {
                self.queue(Event::DisplayChanged)?;
                return Ok(());
            }
            let changed=target.position(&monitor)?;
            if changed {repaint.insert(output);}
            else{
                // Same approved rectangle: no SETPOS/MoveWindow or rehide.
                target.publish_ready()?;
                self.observe(output)?;
            }
        }
        if !repaint.is_empty(){
            let status=read_snapshot(&mut self.controller);
            for output in repaint {
                if let Some(target)=self.bars.get_mut(&output){target.paint(&status)?;}
                self.observe(output)?;
            }
        }
        Ok(())
    }
    unsafe fn context_menu(&mut self,hwnd:HWND) {
        if !owned_bar(hwnd){return;}
        let _wait=if let Some(peer)=self.controller.as_ref(){
            let Some(wait)=menu_wait(peer,hwnd) else {report("Cannot monitor Hoek controller during menu.");return;};
            Some(wait)
        }else{None};
        // Phase A keeps native taskbars; exiting just these bars is safe.
        let menu=match make_context_menu(true,true){
            Ok(menu)=>menu,
            Err(error)=>{report(&error);return;},
        };
        let mut point:POINT=zeroed();
        if GetCursorPos(&mut point)==0{DestroyMenu(menu);return;}
        let previous=GetForegroundWindow();SetForegroundWindow(hwnd);
        if GetForegroundWindow()!=hwnd{DestroyMenu(menu);return;}
        let action=TrackPopupMenu(menu,TPM_RETURNCMD|TPM_RIGHTBUTTON|TPM_NONOTIFY,point.x,point.y,0,hwnd,null());
        DestroyMenu(menu);PostMessageW(hwnd,WM_NULL,0,0);
        if GetForegroundWindow()==hwnd&&previous!=hwnd&&IsWindow(previous)!=0{SetForegroundWindow(previous);}
        if !owned_bar(hwnd)||self.controller.as_ref().is_some_and(|p|WaitForSingleObject(p.process,0)==WAIT_OBJECT_0){return;}
        match quick_actions::resolve(action,true) {
            Some(MenuAction::Apps)=>if let Err(e)=launch(self.path.as_deref()){report(&e);},
            Some(MenuAction::ExitPanelOnly)=>{PostMessageW(self.hwnd,WM_CLOSE,0,0);}
            Some(MenuAction::Deactivate)=>if let Err(e)=deactivate(){report(&e);},
            Some(MenuAction::HoekSettings)=>if let Err(e)=launch_palette(self.path.as_deref(),true){report(&e);},
            Some(MenuAction::WindowsSettings(page))=>if let Err(e)=open_windows_settings(hwnd,page){report(&e);},
            None=>{}
        }
    }
    unsafe fn event(&mut self,msg:&MSG)->Result<bool,String> {
        // true = consumed host work, false = a normal dispatched Win32 message.
        let hwnd=msg.wParam as HWND;
        match msg.message {
            WORK=>self.work()?,
            EV_DISPLAY=>self.queue(Event::DisplayChanged)?,
            EV_EXPLORER=>self.queue(Event::ExplorerRestarted)?,
            EV_DPI=>if let Some(id)=self.output_for(hwnd){self.queue(Event::DpiChanged(id))?;},
            EV_POSITION_ALL=>{
                let outputs:Vec<_>=self.bars.keys().copied().collect();
                for id in outputs{self.queue(Event::PositionNotice(id))?;}
            }
            EV_POSITION=>if let Some(id)=self.output_for(hwnd){self.queue(Event::PositionNotice(id))?;},
            EV_STATUS=>self.queue(Event::StatusChanged)?,
            EV_CLOCK=>{clock_timer(self.hwnd)?;self.queue(Event::ClockTick)?;}
            EV_PAINT=>if let Some(id)=self.output_for(hwnd){self.queue(Event::PaintRequested(id))?;},
            EV_HOVER=>if let Some(id)=self.input_output(hwnd){
                let target=self.bars.get_mut(&id).ok_or("Missing panel input target.")?;
                if !target.tracking{
                    let mut track:TRACKMOUSEEVENT=zeroed();track.cbSize=size_of::<TRACKMOUSEEVENT>() as u32;
                    track.dwFlags=TME_LEAVE;track.hwndTrack=hwnd;target.tracking=TrackMouseEvent(&mut track)!=0;
                }
                let hot=target.action_at(msg.lParam);
                if target.hot!=hot{target.hot=hot;self.queue(Event::HoverChanged(id))?;}
            },
            EV_LEAVE=>if let Some(id)=self.input_output(hwnd){
                let target=self.bars.get_mut(&id).ok_or("Missing panel hover target.")?;
                target.tracking=false;target.pressed=layout::Hot::None;
                if target.hot!=layout::Hot::None{target.hot=layout::Hot::None;self.queue(Event::HoverChanged(id))?;}
            },
            EV_PRESS=>if let Some(id)=self.input_output(hwnd){
                let target=self.bars.get_mut(&id).ok_or("Missing panel press target.")?;
                target.pressed=target.action_at(msg.lParam);
            },
            EV_CLICK=>if let Some(id)=self.input_output(hwnd){
                let target=self.bars.get_mut(&id).ok_or("Missing panel click target.")?;
                let release=target.action_at(msg.lParam);
                let pressed=std::mem::replace(&mut target.pressed,layout::Hot::None);
                if release==pressed{
                    match release{
                        layout::Hot::Apps=>if let Err(e)=launch(self.path.as_deref()){report(&e);},
                        layout::Hot::Deactivate=>if let Err(e)=deactivate(){report(&e);},
                        _=>{}
                    }
                }
            },
            EV_MENU=>if self.output_for(hwnd).is_some(){self.context_menu(hwnd);},
            EV_WINDOWPOS=>if let Some(id)=self.output_for(hwnd){
                if self.bars.get(&id).is_some_and(|target|target.registered&&owned_bar(target.hwnd)){
                    SHAppBarMessage(ABM_WINDOWPOSCHANGED,&mut bar(hwnd));
                }
            },
            EV_FULLSCREEN=>if let Some(id)=self.output_for(hwnd){
                let target=self.bars.get_mut(&id).ok_or("Missing fullscreen panel.")?;
                target.fullscreen=msg.lParam!=0;
                SetWindowPos(hwnd,if target.fullscreen{HWND_BOTTOM}else{HWND_TOPMOST},0,0,0,0,
                    SWP_NOMOVE|SWP_NOSIZE|SWP_NOACTIVATE);
            },
            EV_ARRANGE=>if let Some(id)=self.output_for(hwnd){
                let target=self.bars.get_mut(&id).ok_or("Missing arrange panel.")?;
                target.hidden_for_arrange=msg.lParam!=0;
                if target.hidden_for_arrange{
                    clear_bar_props(hwnd);target.painted=false;ShowWindow(hwnd,SW_HIDE);
                    self.observe(id)?;
                }else{ShowWindow(hwnd,SW_SHOWNOACTIVATE);self.queue(Event::PaintRequested(id))?;}
            },
            EV_GONE=>if let Some(id)=self.output_for(hwnd){self.queue(Event::BarFailed(id))?;},
            _=>return Ok(false),
        }
        Ok(true)
    }
    unsafe fn message_loop(&mut self)->Result<bool,String> {
        loop {
            let (count,handles)=match self.controller.as_ref(){
                Some(peer)=>(1,&peer.process as *const HANDLE),
                None=>(0,null()),
            };
            let ready=MsgWaitForMultipleObjectsEx(count,handles,INFINITE,QS_ALLINPUT,MWMO_INPUTAVAILABLE);
            if ready==WAIT_FAILED{return Err(last());}
            if count!=0&&ready==WAIT_OBJECT_0 {
                self.queue(Event::ControllerExited)?;
                return Ok(self.recover_orphan);
            }
            let mut msg:MSG=zeroed();
            if PeekMessageW(&mut msg,null_mut(),0,0,PM_REMOVE)==0{continue;}
            if msg.message==WM_QUIT||IsWindow(self.hwnd)==0{
                self.queue(Event::Stop)?;return Ok(false);
            }
            if msg.hwnd==self.hwnd&&self.event(&msg)?{continue;}
            TranslateMessage(&msg);DispatchMessageW(&msg);
        }
    }
}
unsafe fn clock_timer(hwnd:HWND)->Result<(),String> {
    let mut now:SYSTEMTIME=zeroed();GetLocalTime(&mut now);
    if SetTimer(hwnd,1,layout::until_minute(now.wSecond,now.wMilliseconds),None)==0{return Err(last());}
    Ok(())
}
struct HostToken;
impl Drop for HostToken {fn drop(&mut self){HOST.store(0,Relaxed);}}

/// Receives the legacy per-session singleton from shell::run. The hidden
/// HoekPanelWindow remains the unique stop/deactivate target even when the
/// primary output changes or all bars are temporarily absent.
pub(super) unsafe fn run(cfg:Config,path:Option<PathBuf>,prefs:MonitorPrefs,
    topology:model::Topology,singleton:Mutex)->Result<(),String> {
    if cfg.desktop.replace_taskbar{return Err("Phase A multi-panel mode cannot replace Windows taskbars.".into());}
    let hr=CoInitializeEx(null_mut(),COINIT_APARTMENTTHREADED);
    if hr<0{return Err(format!("COM startup: 0x{:08X}",hr as u32));}
    let _sta=Sta;
    let factory=Renderer::new().map_err(|hr|format!("Direct2D startup: 0x{:08X}",hr as u32))?;
    let instance=GetModuleHandleW(null());
    register_class(CLASS,Some(host_proc),instance)?;
    register_class(BAR_CLASS,Some(bar_proc),instance)?;
    EXPLORER_RESTART.store(RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()),Relaxed);
    WS_CHANGE.store(RegisterWindowMessageW(wide("Hoek.WorkspaceChanged.v1").as_ptr()),Relaxed);
    STATUS_CHANGE.store(RegisterWindowMessageW(wide("Hoek.StatusChanged.v1").as_ptr()),Relaxed);
    if EXPLORER_RESTART.load(Relaxed)==0||WS_CHANGE.load(Relaxed)==0||STATUS_CHANGE.load(Relaxed)==0 {
        return Err("Cannot register Hoek panel shell notifications.".into());
    }
    let hwnd=CreateWindowExW(WS_EX_TOOLWINDOW|WS_EX_NOACTIVATE,wide(CLASS).as_ptr(),
        wide("Hoek multi-panel host").as_ptr(),WS_POPUP,0,0,1,1,null_mut(),null_mut(),instance,null_mut());
    if hwnd.is_null(){return Err(last());}
    let window=Window(hwnd);
    HOST.store(hwnd as usize,Relaxed);
    let token=HostToken;
    let (model,initial)=model::HostModel::start(topology);
    let controller=Peer::open(app_window(CONTROLLER),&["hoek-wm.exe","hoek-session.exe"]);
    let mut state=HostState{hwnd,instance,cfg,path,prefs,model,bars:BTreeMap::new(),factory,controller,
        last_coverage:None,closing:false,recover_orphan:false};
    state.apply_effects(initial)?;
    clock_timer(hwnd)?;
    let result=state.message_loop();
    // Even on setup/loop errors the owned map's destructors remove every AppBar.
    // On daemon exit, all own AppBars, the host HWND and singleton are already
    // gone before the guarded native recovery command can run.
    drop(state);drop(token);drop(window);drop(singleton);
    if result?{recover_taskbar_if_orphan()?;}
    Ok(())
}
