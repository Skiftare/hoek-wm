//! Read-only Win32 display inventory for the Phase A panel host.
//! No SetDisplayConfig, work-area, taskbar, registry or display-mode writes.
use super::*;
use crate::monitor_model::{self as model, MonitorId};
use hoek_config::monitor_prefs::{MonitorObservation, MonitorPrefs};
use std::collections::{BTreeMap, BTreeSet};
use winapi::{
    shared::{minwindef::HINSTANCE, windef::{HDC,HMONITOR}, winerror::{ERROR_CLASS_ALREADY_EXISTS,ERROR_INSUFFICIENT_BUFFER}},
    um::wingdi::{
        DISPLAYCONFIG_PATH_INFO, DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_TOPOLOGY_ID,
        DISPLAYCONFIG_DEVICE_INFO_HEADER, DISPLAYCONFIG_SOURCE_DEVICE_NAME, DISPLAYCONFIG_TARGET_DEVICE_NAME,
        DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
        DISPLAYCONFIG_PATH_ACTIVE, QDC_ONLY_ACTIVE_PATHS,
    },
};

// winapi 0.3 provides the CCD structure definitions. Declare the documented
// read-only User32 entry points directly to avoid adding another SDK/runtime.
#[link(name="user32")]
extern "system" {
    #[link_name="GetDisplayConfigBufferSizes"]
    fn ccd_buffer_sizes(flags:u32,paths:*mut u32,modes:*mut u32)->i32;
    #[link_name="QueryDisplayConfig"]
    fn ccd_query(flags:u32,paths:*mut u32,path_array:*mut DISPLAYCONFIG_PATH_INFO,
        modes:*mut u32,mode_array:*mut DISPLAYCONFIG_MODE_INFO,topology:*mut DISPLAYCONFIG_TOPOLOGY_ID)->i32;
    #[link_name="DisplayConfigGetDeviceInfo"]
    fn ccd_device_info(header:*mut DISPLAYCONFIG_DEVICE_INFO_HEADER)->i32;
}
const PROBE:&str="HoekPanelDpiProbeWindow.v2";
const MAX_MONITORS:usize=64;

fn utf16_string(chars:&[u16])->Option<String> {
    let end=chars.iter().position(|v|*v==0).unwrap_or(chars.len());
    if end==0 {return None;}
    String::from_utf16(&chars[..end]).ok()
}
pub(super) fn model_rect(rect:RECT)->model::Rect {
    model::Rect {left:rect.left,top:rect.top,right:rect.right,bottom:rect.bottom}
}
pub(super) fn win_rect(rect:model::Rect)->RECT {
    RECT {left:rect.left,top:rect.top,right:rect.right,bottom:rect.bottom}
}
fn as_id(monitor:HMONITOR)->MonitorId {monitor as usize as MonitorId}
pub(super) fn as_monitor(id:MonitorId)->HMONITOR {id as usize as HMONITOR}
pub(super) unsafe fn monitor_of(hwnd:HWND)->MonitorId {
    as_id(MonitorFromWindow(hwnd,MONITOR_DEFAULTTONULL))
}
pub(super) unsafe fn live_rects(id:MonitorId)->Result<(model::Rect,model::Rect),String> {
    let mut info:MONITORINFO=zeroed();
    info.cbSize=size_of::<MONITORINFO>() as u32;
    if GetMonitorInfoW(as_monitor(id),&mut info)==0 {
        return Err("A display changed during AppBar negotiation.".into());
    }
    let bounds=model_rect(info.rcMonitor);
    let work=model_rect(info.rcWork);
    if !bounds.contains(work) {
        return Err("Windows returned an invalid display work area.".into());
    }
    Ok((bounds,work))
}

#[derive(Clone,Debug)]
struct RawMonitor {
    id:MonitorId,
    bounds:model::Rect,
    primary:bool,
    device:String,
}
unsafe extern "system" fn collect_monitor(h:HMONITOR,_dc:HDC,_rect:*mut RECT,arg:LPARAM)->i32 {
    let list=&mut *(arg as *mut Vec<RawMonitor>);
    if h.is_null() || list.len()>=MAX_MONITORS {return 0;}
    let mut info:MONITORINFOEXW=zeroed();
    info.cbSize=size_of::<MONITORINFOEXW>() as u32;
    if GetMonitorInfoW(h,(&mut info as *mut MONITORINFOEXW).cast())==0 {return 0;}
    let bounds=model_rect(info.rcMonitor);
    if !bounds.contains(model_rect(info.rcWork)) {return 0;}
    list.push(RawMonitor{
        id:as_id(h),bounds,primary:info.dwFlags&MONITORINFOF_PRIMARY!=0,
        device:utf16_string(&info.szDevice).unwrap_or_default().to_lowercase(),
    });
    1
}
unsafe fn raw_monitors()->Result<Vec<RawMonitor>,String> {
    let mut monitors=Vec::new();
    if EnumDisplayMonitors(null_mut(),null(),Some(collect_monitor),(&mut monitors as *mut Vec<RawMonitor>) as LPARAM)==0
        || monitors.is_empty() {
        return Err("Could not enumerate a complete, valid Windows monitor topology.".into());
    }
    Ok(monitors)
}

/// DISPLAYn maps to a CCD target path for this enumeration only. A source
/// with more than one active target (clone/ambiguous) has no durable ID.
/// Duplicate target paths across source names likewise become unknown.
unsafe fn ccd_paths()->BTreeMap<String,String> {
    for _ in 0..3 {
        let mut path_count=0u32;
        let mut mode_count=0u32;
        if ccd_buffer_sizes(QDC_ONLY_ACTIVE_PATHS,&mut path_count,&mut mode_count)!=0
            || path_count==0 || path_count>256 || mode_count==0 || mode_count>4096 {
            return BTreeMap::new();
        }
        let mut paths:Vec<DISPLAYCONFIG_PATH_INFO>=(0..path_count).map(|_|zeroed()).collect();
        let mut modes:Vec<DISPLAYCONFIG_MODE_INFO>=(0..mode_count).map(|_|zeroed()).collect();
        let result=ccd_query(QDC_ONLY_ACTIVE_PATHS,&mut path_count,paths.as_mut_ptr(),
            &mut mode_count,modes.as_mut_ptr(),null_mut());
        if result==ERROR_INSUFFICIENT_BUFFER as i32 {continue;}
        if result!=0||path_count as usize>paths.len()||mode_count as usize>modes.len() {
            return BTreeMap::new();
        }
        let mut candidates:BTreeMap<String,Option<String>>=BTreeMap::new();
        for path in &paths[..path_count as usize] {
            if path.flags&DISPLAYCONFIG_PATH_ACTIVE==0 {continue;}
            let mut source:DISPLAYCONFIG_SOURCE_DEVICE_NAME=zeroed();
            source.header._type=DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME;
            source.header.size=size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32;
            source.header.adapterId=path.sourceInfo.adapterId;
            source.header.id=path.sourceInfo.id;
            if ccd_device_info(&mut source.header)!=0 {continue;}
            let Some(name)=utf16_string(&source.viewGdiDeviceName).map(|s|s.to_lowercase()) else {continue;};
            let mut target:DISPLAYCONFIG_TARGET_DEVICE_NAME=zeroed();
            target.header._type=DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME;
            target.header.size=size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32;
            target.header.adapterId=path.targetInfo.adapterId;
            target.header.id=path.targetInfo.id;
            let resolved=if path.targetInfo.targetAvailable!=0 && ccd_device_info(&mut target.header)==0 {
                utf16_string(&target.monitorDevicePath).map(|s|s.to_lowercase())
            } else {None};
            candidates.entry(name).and_modify(|p|*p=None).or_insert(resolved);
        }
        let mut seen=BTreeSet::new();
        let mut duplicates=BTreeSet::new();
        for path in candidates.values().flatten() {
            if !seen.insert(path.clone()){duplicates.insert(path.clone());}
        }
        return candidates.into_iter().filter_map(|(name,path)|{
            path.filter(|p|!duplicates.contains(p)).map(|p|(name,p))
        }).collect();
    }
    BTreeMap::new()
}

/// The HWND probe is never visible. GetDpiForWindow reports each monitor's
/// actual per-monitor-aware DPI rather than assuming the primary or desktop DPI.
unsafe fn register_probe(instance:HINSTANCE)->Result<(),String> {
    let class=wide(PROBE);
    let mut wc:WNDCLASSW=zeroed();
    wc.hInstance=instance;
    wc.lpszClassName=class.as_ptr();
    wc.lpfnWndProc=Some(DefWindowProcW);
    if RegisterClassW(&wc)==0 && GetLastError()!=ERROR_CLASS_ALREADY_EXISTS {
        return Err("Cannot register Hoek display DPI probe.".into());
    }
    Ok(())
}
unsafe fn probe_dpi(instance:HINSTANCE,raw:&RawMonitor)->Result<u32,String> {
    let class=wide(PROBE);let title=wide("");
    let h=CreateWindowExW(WS_EX_TOOLWINDOW|WS_EX_NOACTIVATE,class.as_ptr(),title.as_ptr(),
        WS_POPUP,raw.bounds.left,raw.bounds.top,1,1,null_mut(),null_mut(),instance,null_mut());
    if h.is_null(){return Err("Cannot create Hoek display DPI probe.".into());}
    let _probe=Window(h);
    let dpi=GetDpiForWindow(h);
    if dpi==0 || monitor_of(h)!=raw.id {
        return Err("Display identity/DPI changed during enumeration.".into());
    }
    Ok(dpi)
}

pub(super) unsafe fn snapshot(cfg:&Config,prefs:&MonitorPrefs,instance:HINSTANCE)->Result<model::Topology,String> {
    let raw=raw_monitors()?;
    register_probe(instance)?;
    let paths=ccd_paths();
    let mut observations=Vec::with_capacity(raw.len());
    for r in &raw {
        observations.push(MonitorObservation{
            runtime_id:r.id,
            stable_path:paths.get(&r.device).cloned(),
            dpi:probe_dpi(instance,r)?,
            primary:r.primary,
        });
    }
    let resolved=prefs.resolve(&cfg.panel,&observations).map_err(|e|e.to_string())?;
    if resolved.panels.len()!=raw.len(){return Err("Monitor configuration returned an incomplete topology.".into());}
    let mut monitors=Vec::with_capacity(raw.len());
    let mut enabled_bounds:Vec<model::Rect>=Vec::new();
    for p in &resolved.panels {
        let r=raw.iter().find(|r|r.id==p.runtime_id).ok_or("Resolved monitor disappeared.")?;
        let source=observations.iter().find(|o|o.runtime_id==p.runtime_id).ok_or("Missing monitor observation.")?;
        if p.primary!=r.primary || p.dpi!=source.dpi {
            return Err("Resolved monitor identity does not match Windows.".into());
        }
        let policy=if p.enabled {
            // Distinct virtual monitors must not result in two overlaid bars.
            // Unknown stable target path is safe in keep-native mode, but
            // overlapping clone geometry is refused rather than duplicated.
            if enabled_bounds.iter().any(|b|r.bounds.left<b.right&&b.left<r.bounds.right
                &&r.bounds.top<b.bottom&&b.top<r.bounds.bottom) {
                return Err("Overlapping or cloned monitor geometry cannot host separate Hoek bars safely. Keep the primary panel or change display topology.".into());
            }
            enabled_bounds.push(r.bounds);
            model::PanelPolicy::Enabled {edge:match p.edge{Edge::Top=>model::Edge::Top,Edge::Bottom=>model::Edge::Bottom},
                height_dip:p.height_dip}
        } else {model::PanelPolicy::Disabled};
        monitors.push(model::Monitor{runtime_id:p.runtime_id,stable_path:p.stable_path.clone(),
            bounds:r.bounds,dpi:p.dpi,primary:p.primary,policy});
    }
    model::Topology::new(monitors).map_err(|e|format!("Invalid display topology: {e:?}"))
}
