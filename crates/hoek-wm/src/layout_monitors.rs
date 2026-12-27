//! Future 2.x read-only monitor layout inventory and policy cache.
//! CCD IDs are joined to the current GDI source only, never persisted from
//! DISPLAYn/HMONITOR. No monitor, taskbar, window, registry or layout mutation
//! is performed here. The manager consumes logical requests through its
//! existing active-owned-window reflow path.
use crate::platform as os;
use hoek_config::{EffectiveLayout, LayoutConfig};
use hoek_config::monitor_prefs::{MonitorObservation, RuleStatus};
use hoek_core::Rect;
use std::{
    collections::{BTreeMap, BTreeSet},
    mem::{size_of, zeroed},
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Devices::Display::{
        DisplayConfigGetDeviceInfo, GetDisplayConfigBufferSizes, QueryDisplayConfig,
        DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
        DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_PATH_INFO, DISPLAYCONFIG_SOURCE_DEVICE_NAME,
        DISPLAYCONFIG_TARGET_DEVICE_NAME, QDC_ONLY_ACTIVE_PATHS,
    },
    Foundation::{ERROR_INSUFFICIENT_BUFFER, LPARAM, RECT},
    Graphics::Gdi::{EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFOEXW},
    UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI},
};
const MAX_MONITORS:usize=64;
const PATH_ACTIVE:u32=1; // DISPLAYCONFIG_PATH_ACTIVE

#[derive(Debug,Clone,PartialEq,Eq)]
struct RawMonitor {
    id:os::Monitor,
    source:String,
    bounds:Rect,
    work:Rect,
    primary:bool,
    dpi:u32,
}
#[derive(Debug,Clone,PartialEq,Eq)]
struct CcdRow {
    source:String,
    target:Option<String>,
}
#[derive(Debug,Clone,PartialEq,Eq)]
enum Identity {
    Verified(String),
    Unavailable,
    Ambiguous,
}

#[derive(Debug,Clone,PartialEq,Eq)]
struct Entry {
    observation:RawMonitor,
    effective:EffectiveLayout,
}
#[derive(Debug,Clone,PartialEq,Eq)]
enum Report {
    GlobalOnly,
    GlobalFallback(String),
    Observed {
        verified:usize, unavailable:usize, ambiguous:usize,
        disconnected_rules:usize, ambiguous_rules:usize,
    },
}

/// Logical layout cache, replaced on explicit display-related notifications.
/// A failed observation drops all previous verified entries, never retains a
/// stale CCD-device match. No resident topology polling.
pub(super) struct LayoutPolicies {
    global:EffectiveLayout,
    entries:BTreeMap<os::Monitor,Entry>,
    report:Report,
}

impl LayoutPolicies {
    pub(super) fn observe(cfg:&LayoutConfig)->Result<Self,String>{
        let global=cfg.resolve_global().map_err(|e|e.to_string())?;
        // The usual old/global-only profile needs no CCD/GDI inventory.
        if cfg.monitors.is_empty(){
            return Ok(Self{global,entries:BTreeMap::new(),report:Report::GlobalOnly});
        }
        let observed=unsafe{native_snapshot()};
        Ok(match observed{
            Ok((raw,rows))=>Self::from_observation(cfg,global,raw,rows),
            Err(reason)=>Self{global,entries:BTreeMap::new(),report:Report::GlobalFallback(reason)},
        })
    }

    fn from_observation(
        cfg:&LayoutConfig,global:EffectiveLayout,raw:Vec<RawMonitor>,rows:Option<Vec<CcdRow>>,
    )->Self{
        if raw.is_empty() || raw.len()>MAX_MONITORS ||
            raw.iter().any(|m|m.id==0||m.dpi==0||!valid_work_area(m.work,m.bounds))
        {
            return Self{global,entries:BTreeMap::new(),report:Report::GlobalFallback("invalid monitor geometry/topology".into())};
        }
        let identities=correlate(&raw,rows.as_deref());
        let observations=raw.iter().zip(&identities).map(|(m,id)|MonitorObservation{
            runtime_id:m.id as u64,
            stable_path:match id{Identity::Verified(p)=>Some(p.clone()),_=>None},
            primary:m.primary,dpi:m.dpi,
        }).collect::<Vec<_>>();
        let resolved=match cfg.resolve_monitors(&observations){
            Ok(r)=>r,
            Err(e)=>return Self{global,entries:BTreeMap::new(),report:Report::GlobalFallback(e.to_string())},
        };
        let mut verified=0;let mut unavailable=0;let mut ambiguous=0;
        let mut entries=BTreeMap::new();
        for (m,identity) in raw.into_iter().zip(identities){
            match identity{
                Identity::Unavailable=>{unavailable+=1;},
                Identity::Ambiguous=>{ambiguous+=1;},
                Identity::Verified(_)=>{
                    let Some(r)=resolved.monitors.iter().find(|r|r.runtime_id==m.id as u64) else{
                        unavailable+=1;continue;
                    };
                    // Honor a device/primary override only with an actually
                    // verified unique identity and an exact resolved native
                    // observation. Ambiguous/unavailable falls back GLOBAL.
                    if r.stable_path.is_none()||r.primary!=m.primary||r.dpi!=m.dpi{
                        unavailable+=1;continue;
                    }
                    verified+=1;
                    entries.insert(m.id,Entry{observation:m,effective:r.layout.clone()});
                }
            }
        }
        let disconnected_rules=resolved.rule_status.iter().filter(|s|**s==RuleStatus::Disconnected).count();
        let ambiguous_rules=resolved.rule_status.iter().filter(|s|**s==RuleStatus::Ambiguous).count();
        Self{global,entries,report:Report::Observed{verified,unavailable,ambiguous,disconnected_rules,ambiguous_rules}}
    }

    /// The configured global fallback is always available, even if an RDP,
    /// clone, cable swap or failed CCD read prevents device matching.
    pub(super) fn for_monitor(&mut self,m:os::Monitor)->&EffectiveLayout{
        // Cheap current GDI identity/geometry check on use. A dedicated
        // display dirty signal refreshes CCD before the next reflow; if
        // the cached handle/source/bounds/primary changed meanwhile, discard
        // the whole old correlation rather than keep other stale entries.
        // Work-area changes alone are normal.
        let stale=self.entries.get(&m).is_some_and(|entry|{
            let current=unsafe{one_monitor(m as HMONITOR)};
            !current.as_ref().is_some_and(|c|same_monitor(&entry.observation,c))
        });
        if stale{
            self.invalidate("cached monitor identity changed before display refresh");
            eprintln!("hoek-wm: {}",self.diagnostic());
        }
        self.entries.get(&m).map_or(&self.global,|e|&e.effective)
    }

    pub(super) fn diagnostic(&self)->String{
        match &self.report{
            Report::GlobalOnly=>"global layout (no monitor overrides)".into(),
            Report::GlobalFallback(reason)=>format!("global layout fallback: {reason}"),
            Report::Observed{verified,unavailable,ambiguous,disconnected_rules,ambiguous_rules}=>format!(
                "layout topology: {verified} verified, {unavailable} unavailable, {ambiguous} ambiguous (unverified use global); {disconnected_rules} disconnected and {ambiguous_rules} ambiguous rules"
            ),
        }
    }

    pub(super) fn invalidate(&mut self,reason:&str){
        self.entries.clear();
        self.report=Report::GlobalFallback(reason.into());
    }
}

fn same_monitor(a:&RawMonitor,b:&RawMonitor)->bool{
    a.id==b.id && a.source==b.source && a.bounds==b.bounds && a.primary==b.primary
        && b.dpi>0 && valid_work_area(b.work,b.bounds)
}

/// Negative desktop origins are valid. Invalid/overflowed or outside work
/// areas must never enter placement calculation.
pub(super) fn valid_work_area(work:Rect,bounds:Rect)->bool{
    let valid=|r:Rect|r.width>0&&r.height>0;
    let right=|r:Rect|i64::from(r.x)+i64::from(r.width);
    let bottom=|r:Rect|i64::from(r.y)+i64::from(r.height);
    valid(work)&&valid(bounds)&&work.x>=bounds.x&&work.y>=bounds.y
        &&right(work)<=right(bounds)&&bottom(work)<=bottom(bounds)
        &&right(bounds)<=i64::from(i32::MAX)&&bottom(bounds)<=i64::from(i32::MAX)
}

fn rect(r:RECT)->Option<Rect>{
    let width=r.right.checked_sub(r.left)?;
    let height=r.bottom.checked_sub(r.top)?;
    (width>0&&height>0).then_some(Rect{x:r.left,y:r.top,width,height})
}
fn utf16(chars:&[u16])->Option<String>{
    let end=chars.iter().position(|v|*v==0)?;
    if end==0{return None}
    String::from_utf16(&chars[..end]).ok().map(|s|s.to_lowercase())
}

/// Correlate only a unique current GDI source and one active available target.
/// Duplicate/clone source names or target paths are ambiguous, not first-wins.
fn correlate(raw:&[RawMonitor],rows:Option<&[CcdRow]>)->Vec<Identity>{
    let Some(rows)=rows else{return vec![Identity::Unavailable;raw.len()]};
    let mut raw_sources=BTreeMap::<&str,usize>::new();
    let mut source_rows=BTreeMap::<&str,Vec<Option<&str>>>::new();
    let mut target_counts=BTreeMap::<&str,usize>::new();
    for m in raw{*raw_sources.entry(&m.source).or_default()+=1;}
    for row in rows{
        source_rows.entry(&row.source).or_default().push(row.target.as_deref());
        if let Some(target)=row.target.as_deref(){*target_counts.entry(target).or_default()+=1;}
    }
    raw.iter().map(|m|{
        if raw_sources.get(m.source.as_str()).copied()!=Some(1){return Identity::Ambiguous;}
        match source_rows.get(m.source.as_str()).map(Vec::as_slice){
            None=>Identity::Unavailable,
            Some([None])=>Identity::Unavailable,
            Some([Some(target)])=>{
                if target_counts.get(target).copied()==Some(1){Identity::Verified((*target).into())}
                else{Identity::Ambiguous}
            }
            Some(_)=>Identity::Ambiguous,
        }
    }).collect()
}

unsafe fn one_monitor(h:HMONITOR)->Option<RawMonitor>{
    if h.is_null(){return None;}
    let mut info:MONITORINFOEXW=zeroed();
    info.monitorInfo.cbSize=size_of::<MONITORINFOEXW>() as u32;
    if GetMonitorInfoW(h,(&mut info as *mut MONITORINFOEXW).cast())==0{return None;}
    let bounds=rect(info.monitorInfo.rcMonitor)?;
    let work=rect(info.monitorInfo.rcWork)?;
    if !valid_work_area(work,bounds){return None;}
    let source=utf16(&info.szDevice)?;
    let (mut x,mut y)=(0u32,0u32);
    if GetDpiForMonitor(h,MDT_EFFECTIVE_DPI,&mut x,&mut y)<0 || x==0||y==0{return None;}
    Some(RawMonitor{
        id:h as usize,source,bounds,work,primary:info.monitorInfo.dwFlags&1!=0,dpi:x,
    })
}

unsafe extern "system" fn collect(h:HMONITOR,_dc:HDC,_rect:*mut RECT,arg:LPARAM)->i32{
    let out=&mut *(arg as *mut Vec<RawMonitor>);
    if out.len()>=MAX_MONITORS{return 0;}
    let Some(m)=one_monitor(h)else{return 0;};
    out.push(m);1
}
unsafe fn raw_monitors()->Result<Vec<RawMonitor>,String>{
    let mut out:Vec<RawMonitor>=Vec::new();
    if EnumDisplayMonitors(null_mut(),null(),Some(collect),(&mut out as *mut Vec<RawMonitor>) as LPARAM)==0
        || out.is_empty()
    {return Err("Windows monitor inventory is unavailable or invalid".into());}
    out.sort_by_key(|m|m.id);
    let count=out.iter().filter(|m|m.primary).count();
    let ids=out.iter().map(|m|m.id).collect::<BTreeSet<_>>();
    if count!=1||ids.len()!=out.len(){return Err("Windows monitor identity/primary topology is ambiguous".into());}
    Ok(out)
}

/// Internal read-only GDI geometry for an explicit snapshot request. No
/// device paths are exposed here, and no CCD/policy state is changed. The
/// caller must compare a final observation before publishing a snapshot.
#[derive(Debug,Clone,PartialEq,Eq)]
pub(super) struct GeometryMonitor {
    pub runtime_id:os::Monitor,
    pub bounds:Rect,
    pub work:Rect,
    pub primary:bool,
    pub dpi:u32,
}
pub(super) fn geometry_monitors()->Result<Vec<GeometryMonitor>,String>{
    let raw=unsafe{raw_monitors()}?;
    Ok(raw.into_iter().map(|m|GeometryMonitor{
        runtime_id:m.id,bounds:m.bounds,work:m.work,primary:m.primary,dpi:m.dpi,
    }).collect())
}

unsafe fn ccd_rows()->Option<Vec<CcdRow>>{
    for _ in 0..3{
        let (mut paths,mut modes)=(0u32,0u32);
        if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS,&mut paths,&mut modes)!=0
            || paths==0||paths>256||modes==0||modes>4096
        {return None;}
        let mut path_array:Vec<DISPLAYCONFIG_PATH_INFO>=(0..paths).map(|_|zeroed()).collect();
        let mut mode_array:Vec<DISPLAYCONFIG_MODE_INFO>=(0..modes).map(|_|zeroed()).collect();
        let result=QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS,&mut paths,path_array.as_mut_ptr(),
            &mut modes,mode_array.as_mut_ptr(),null_mut());
        if result==ERROR_INSUFFICIENT_BUFFER{continue;}
        if result!=0||paths as usize>path_array.len()||modes as usize>mode_array.len(){return None;}
        let mut rows=Vec::new();
        for path in &path_array[..paths as usize]{
            if path.flags&PATH_ACTIVE==0{return None;}
            let mut source:DISPLAYCONFIG_SOURCE_DEVICE_NAME=zeroed();
            source.header.r#type=DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME;
            source.header.size=size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32;
            source.header.adapterId=path.sourceInfo.adapterId;
            source.header.id=path.sourceInfo.id;
            // Do not skip a failed active source: another successful path
            // could then incorrectly appear to be a unique clone target.
            if DisplayConfigGetDeviceInfo((&mut source as *mut DISPLAYCONFIG_SOURCE_DEVICE_NAME).cast())!=0{return None;}
            let name=utf16(&source.viewGdiDeviceName)?;
            let mut target:DISPLAYCONFIG_TARGET_DEVICE_NAME=zeroed();
            target.header.r#type=DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME;
            target.header.size=size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32;
            target.header.adapterId=path.targetInfo.adapterId;
            target.header.id=path.targetInfo.id;
            let resolved=if path.targetInfo.targetAvailable!=0&&DisplayConfigGetDeviceInfo((&mut target as *mut DISPLAYCONFIG_TARGET_DEVICE_NAME).cast())==0{
                utf16(&target.monitorDevicePath)
            }else{None};
            rows.push(CcdRow{source:name,target:resolved});
        }
        return Some(rows);
    }
    None
}

unsafe fn native_snapshot()->Result<(Vec<RawMonitor>,Option<Vec<CcdRow>>),String>{
    // CCD and GDI are not one atomic API. Verify the GDI observation again
    // around CCD enumeration; never retain an old match across a detected race.
    let before=raw_monitors()?;
    let rows=ccd_rows();
    let after=raw_monitors()?;
    if before!=after{return Err("Display topology changed during layout observation".into());}
    Ok((after,rows))
}

#[cfg(test)]
mod tests{
    use super::*;
    use hoek_config::MonitorLayoutRule;
    fn b(x:i32,w:i32)->Rect{Rect{x,y:0,width:w,height:1000}}
    fn raw(id:usize,source:&str,primary:bool)->RawMonitor{
        RawMonitor{id,source:source.into(),bounds:b((id as i32-1)*1000,1000),
            work:Rect{x:(id as i32-1)*1000,y:0,width:1000,height:960},primary,dpi:if primary{96}else{144}}
    }
    fn row(source:&str,target:Option<&str>)->CcdRow{CcdRow{source:source.into(),target:target.map(str::to_owned)}}
    fn rule(selector:&str,gap:i32,width:u8)->MonitorLayoutRule{
        MonitorLayoutRule{selector:selector.into(),gap_px:Some(gap),default_width_percent:Some(width),default_width_preset:None}
    }

    #[test]
    fn valid_and_invalid_work_areas_including_negative_origin(){
        let bounds=Rect{x:-1920,y:10,width:1920,height:1080};
        assert!(valid_work_area(Rect{x:-1920,y:10,width:1920,height:1040},bounds));
        assert!(!valid_work_area(Rect{x:-1921,y:10,width:1920,height:1040},bounds));
        assert!(!valid_work_area(Rect{x:-1920,y:10,width:0,height:1040},bounds));
        assert!(!valid_work_area(Rect{x:-1920,y:10,width:1920,height:1100},bounds));
        let overflow=Rect{x:i32::MAX-2,y:0,width:100,height:10};
        assert!(!valid_work_area(overflow,overflow));
    }
    #[test]
    fn missing_clone_and_duplicate_target_mapping_never_select_one_device(){
        let raw=[raw(1,"source-a",true),raw(2,"source-b",false)];
        assert_eq!(correlate(&raw,None),vec![Identity::Unavailable,Identity::Unavailable]);
        let rows=[row("source-a",Some("target-a")),row("source-a",Some("clone")),row("source-b",Some("target-b"))];
        assert_eq!(correlate(&raw,Some(&rows)),vec![Identity::Ambiguous,Identity::Verified("target-b".into())]);
        let rows=[row("source-a",Some("same")),row("source-b",Some("same"))];
        assert_eq!(correlate(&raw,Some(&rows)),vec![Identity::Ambiguous,Identity::Ambiguous]);
        let rows=[row("source-a",None),row("source-b",Some("target-b"))];
        assert_eq!(correlate(&raw,Some(&rows)),vec![Identity::Unavailable,Identity::Verified("target-b".into())]);
    }
    #[test]
    fn only_verified_device_receives_effective_per_monitor_config(){
        let cfg=LayoutConfig{monitors:vec![rule("primary",2,60),rule("device:target-b",4,72)],
            ..LayoutConfig::default()};
        let raw=vec![raw(1,"source-a",true),raw(2,"source-b",false)];
        let rows=vec![row("source-a",Some("target-a")),row("source-b",Some("target-b"))];
        let global=cfg.resolve_global().unwrap();
        let p=LayoutPolicies::from_observation(&cfg,global.clone(),raw.clone(),Some(rows));
        assert_eq!((p.entries[&1].effective.gap_px,p.entries[&1].effective.default_width_percent),(2,60));
        assert_eq!((p.entries[&2].effective.gap_px,p.entries[&2].effective.default_width_percent),(4,72));
        let rows=vec![row("source-a",None),row("source-b",Some("target-b"))];
        let p=LayoutPolicies::from_observation(&cfg,global.clone(),raw.clone(),Some(rows));
        assert!(!p.entries.contains_key(&1)); // unavailable primary uses global, not primary rule
        assert_eq!(p.entries[&2].effective.default_width_percent,72);
        assert!(p.diagnostic().contains("1 unavailable"));
        let rows=vec![row("source-a",Some("same")),row("source-b",Some("same"))];
        let mut p=LayoutPolicies::from_observation(&cfg,global.clone(),raw,Some(rows));
        assert!(p.entries.is_empty());
        assert_eq!(p.global,global);
        assert!(p.diagnostic().contains("2 ambiguous"));
        p.invalidate("refresh failed");
        assert!(p.entries.is_empty());
        assert!(p.diagnostic().contains("global layout fallback"));
    }
    #[test]
    fn invalid_observed_geometry_falls_back_without_entries_and_global_needs_no_discovery(){
        let cfg=LayoutConfig{default_width_preset:Some("wide".into()),..LayoutConfig::default()};
        let p=LayoutPolicies::observe(&cfg).unwrap();
        assert_eq!(p.global.default_width_percent,64);
        assert!(p.entries.is_empty());
        assert_eq!(p.report,Report::GlobalOnly);
        let cfg=LayoutConfig{monitors:vec![rule("primary",2,60)],..LayoutConfig::default()};
        let mut bad=raw(1,"source-a",true);
        bad.work.width=0;
        let global=cfg.resolve_global().unwrap();
        let p=LayoutPolicies::from_observation(&cfg,global.clone(),vec![bad],Some(vec![row("source-a",Some("target-a"))]));
        assert!(p.entries.is_empty());
        assert_eq!(p.global,global);
        assert!(p.diagnostic().contains("invalid monitor geometry"));
    }

    #[test]
    fn changing_default_width_preserves_user_resized_fixed_column(){
        use hoek_core::{Layout,WindowId};
        let area=Rect{x:0,y:0,width:1400,height:1000};
        let mut layout=Layout::new(8,48);
        layout.add(WindowId(1));
        layout.resize_focused(80,area);
        let before=layout.placements(area).into_iter().find(|p|p.id==WindowId(1)).unwrap().rect.width;
        layout.set_default_width_percent(64);
        layout.add(WindowId(2));
        let after=layout.placements(area).into_iter().find(|p|p.id==WindowId(1)).unwrap().rect.width;
        assert_eq!(before,after);
    }

    #[test]
    fn changed_monitor_identity_or_invalid_work_area_invalidates_cached_match(){
        let a=raw(1,"source-a",true);
        let mut b=a.clone();b.work.height=940; // AppBar work-area change allowed
        assert!(same_monitor(&a,&b));
        b.source="source-b".into();assert!(!same_monitor(&a,&b));
        b=a.clone();b.primary=false;assert!(!same_monitor(&a,&b));
        b=a.clone();b.bounds.width=900;assert!(!same_monitor(&a,&b));
        b=a.clone();b.work.width=0;assert!(!same_monitor(&a,&b));
    }
}
