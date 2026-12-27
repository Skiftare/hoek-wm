//! Future 2.x read-only manager projection. Raw runtime identity is private
//! and never serialized. No window mutation, screen capture, title reads,
//! foreground changes, synthetic layout geometry or polling in this module.
//! The caller uses a fresh authoritative manager revision on the owner thread,
//! then publishes immutable status + optional geometry together.

use hoek_core::{overview_model as om, protocol_model as pm, Rect};
use std::collections::{BTreeMap,BTreeSet};

// Future owner-thread publisher is compiled only in tests until native
// ACL/GUI/endpoint qualification. No production transport is started.
#[cfg(test)]
#[path="snapshot_publisher.rs"]
pub(crate) mod publisher;

#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub(crate) enum Unavailable {
    BackendUnknown,
    TopologyUnknown,
    PendingLayout,
    OwnershipUnknown,
    LayoutMismatch,
    ChangedDuringRead,
    Limit,
    CounterExhausted,
    StaleRevision,
    FrameUnverified,
    InvalidProjection,
}

#[derive(Clone,Copy,Eq,PartialEq,Ord,PartialOrd)]
struct WindowIdentity {
    raw:usize,
    claim:u64, // internal verified journal cookie, never a protocol value
}
#[derive(Clone,Copy,Eq,PartialEq)]
struct NativeMonitor {
    raw:usize, // HMONITOR internal, never a protocol value
    bounds:Rect,
    work:Rect,
    primary:bool,
    dpi:u32,
}
#[derive(Clone,Copy,Eq,PartialEq)]
struct TileObservation {
    owner:WindowIdentity,
    desktop:u128, // native GUID internal, never a protocol value
    monitor:usize,
    frame:Option<Rect>, // exact independently observed owned DWM frame only
    focus_eligible:bool,
}
#[derive(Clone)]
struct Observation {
    ordered:Vec<u128>,
    active:u128,
    monitors:Vec<NativeMonitor>,
    tiles:Vec<TileObservation>,
    active_monitor:Option<usize>,
    focused:Option<WindowIdentity>,
    pending_geometry:bool,
}

#[derive(Clone,Copy,Eq,PartialEq)]
struct MonitorIdentityEpoch {
    raw:usize,
    bounds:Rect,
    primary:bool,
    dpi:u32,
}
impl From<NativeMonitor> for MonitorIdentityEpoch {
    fn from(m:NativeMonitor)->Self { Self{raw:m.raw,bounds:m.bounds,primary:m.primary,dpi:m.dpi} }
}

/// Session-instance-scoped assigned opaque IDs. A single never-wrapping
/// counter across all logical types; no ID is derived from a HWND, PID, GUID,
/// monitor handle or recovery cookie. Removal retires mappings permanently.
/// A monitor topology generation invalidates monitor IDs to prevent recycled
/// HMONITOR aliases; work-area-only changes are not a physical output identity.
#[derive(Clone)]
pub(crate) struct SnapshotIds {
    instance:pm::InstanceId,
    next:u128,
    last_revision:u64,
    desktops:BTreeMap<u128,u128>,
    monitors:BTreeMap<usize,u128>,
    windows:BTreeMap<WindowIdentity,u128>,
    topology:Vec<MonitorIdentityEpoch>,
}
impl SnapshotIds {
    pub(crate) fn new(instance:pm::InstanceId)->Self{
        Self{instance,next:0,last_revision:0,desktops:BTreeMap::new(),
            monitors:BTreeMap::new(),windows:BTreeMap::new(),topology:Vec::new()}
    }
    /// Native owner must call on actual display/topology invalidation, even
    /// if subsequent GDI enumeration has identical coordinates/handles.
    pub(crate) fn invalidate_topology(&mut self){
        self.monitors.clear();self.topology.clear();
    }
    fn allocate(next:&mut u128)->Result<u128,Unavailable>{
        *next=next.checked_add(1).ok_or(Unavailable::CounterExhausted)?;
        Ok(*next)
    }
    fn reconcile<K:Ord+Copy>(map:&mut BTreeMap<K,u128>,live:&BTreeSet<K>,next:&mut u128)
        ->Result<(),Unavailable>{
        map.retain(|key,_|live.contains(key));
        for &key in live{
            if let std::collections::btree_map::Entry::Vacant(slot)=map.entry(key){
                slot.insert(Self::allocate(next)?);
            }
        }
        Ok(())
    }
    fn project(&mut self,revision:u64,observation:Observation)->Result<ManagerReadout,Unavailable>{
        if revision==0||revision<=self.last_revision{return Err(Unavailable::StaleRevision);}
        let live=validate_observation(&observation)?;
        // Stage mappings. A rejected observation cannot retire or publish IDs.
        let mut next=self.clone();
        let mut topology:Vec<_>=observation.monitors.iter().copied().map(MonitorIdentityEpoch::from).collect();
        topology.sort_by_key(|m|m.raw);
        if topology!=next.topology{
            next.monitors.clear();next.topology=topology;
        }
        Self::reconcile(&mut next.desktops,&live.desktops,&mut next.next)?;
        Self::reconcile(&mut next.monitors,&live.monitors,&mut next.next)?;
        Self::reconcile(&mut next.windows,&live.windows,&mut next.next)?;
        let result=project_owned(&next,revision,&observation)?;
        next.last_revision=revision;
        *self=next;
        Ok(result)
    }
}

struct LiveKeys {
    desktops:BTreeSet<u128>,
    monitors:BTreeSet<usize>,
    windows:BTreeSet<WindowIdentity>,
}

fn valid_rect(r:Rect)->bool{
    r.width>0&&r.height>0&&
        i64::from(r.x)+i64::from(r.width)<=i64::from(i32::MAX)&&
        i64::from(r.y)+i64::from(r.height)<=i64::from(i32::MAX)
}
fn contains(outer:Rect,inner:Rect)->bool{
    valid_rect(outer)&&valid_rect(inner)&&inner.x>=outer.x&&inner.y>=outer.y&&
        i64::from(inner.x)+i64::from(inner.width)<=i64::from(outer.x)+i64::from(outer.width)&&
        i64::from(inner.y)+i64::from(inner.height)<=i64::from(outer.y)+i64::from(outer.height)
}
fn validate_observation(o:&Observation)->Result<LiveKeys,Unavailable>{
    if o.ordered.is_empty()||o.monitors.is_empty()||o.active==0{
        return Err(Unavailable::BackendUnknown);
    }
    if o.ordered.len()>om::MAX_DESKTOPS||o.monitors.len()>om::MAX_MONITORS||
        o.tiles.len()>om::MAX_TOTAL_TILES{return Err(Unavailable::Limit);}
    let desktops:BTreeSet<_>=o.ordered.iter().copied().collect();
    if desktops.len()!=o.ordered.len()||desktops.contains(&0)||!desktops.contains(&o.active){
        return Err(Unavailable::BackendUnknown);
    }
    let monitors:BTreeSet<_>=o.monitors.iter().map(|m|m.raw).collect();
    if monitors.len()!=o.monitors.len()||monitors.contains(&0)||
        o.monitors.iter().any(|m|m.dpi==0||!contains(m.bounds,m.work))||
        o.monitors.iter().filter(|m|m.primary).count()!=1||
        o.active_monitor.is_some_and(|id|!monitors.contains(&id)){
        return Err(Unavailable::TopologyUnknown);
    }
    let mut windows=BTreeSet::new();let mut handles=BTreeSet::new();
    let mut counts=BTreeMap::<u128,usize>::new();
    for tile in &o.tiles{
        if tile.owner.raw==0||tile.owner.claim==0||!handles.insert(tile.owner.raw)||
            !windows.insert(tile.owner)||!desktops.contains(&tile.desktop)||!monitors.contains(&tile.monitor){
            return Err(Unavailable::LayoutMismatch);
        }
        let count=counts.entry(tile.desktop).or_default();*count+=1;
        if *count>om::MAX_TILES_PER_DESKTOP{return Err(Unavailable::Limit);}
    }
    if let Some(focus)=o.focused{
        let tile=o.tiles.iter().find(|t|t.owner==focus).ok_or(Unavailable::LayoutMismatch)?;
        if tile.desktop!=o.active||!tile.focus_eligible||Some(tile.monitor)!=o.active_monitor{
            return Err(Unavailable::LayoutMismatch);
        }
    }
    Ok(LiveKeys{desktops,monitors,windows})
}

fn pm_desktop(id:u128)->Result<pm::DesktopKey,Unavailable>{
    pm::DesktopKey::new(id).map_err(|_|Unavailable::InvalidProjection)
}
fn pm_monitor(id:u128)->Result<pm::MonitorKey,Unavailable>{
    pm::MonitorKey::new(id).map_err(|_|Unavailable::InvalidProjection)
}
fn pm_window(id:u128)->Result<pm::WindowKey,Unavailable>{
    pm::WindowKey::new(id).map_err(|_|Unavailable::InvalidProjection)
}
fn om_desktop(id:u128)->Result<om::DesktopKey,Unavailable>{
    om::DesktopKey::new(id).map_err(|_|Unavailable::InvalidProjection)
}
fn om_monitor(id:u128)->Result<om::MonitorKey,Unavailable>{
    om::MonitorKey::new(id).map_err(|_|Unavailable::InvalidProjection)
}
fn om_window(id:u128)->Result<om::WindowKey,Unavailable>{
    om::WindowKey::new(id).map_err(|_|Unavailable::InvalidProjection)
}
fn rect(r:Rect)->om::Rect{om::Rect::new(r.x,r.y,r.width,r.height)}
fn map_id<K:Ord>(map:&BTreeMap<K,u128>,key:&K)->Result<u128,Unavailable>{
    map.get(key).copied().ok_or(Unavailable::InvalidProjection)
}

/// Geometry and its authoritative redacted status summaries come from one
/// bounded observation. No raw fields are retained here. The caller must
/// publish these exact fields under the reserved instance/revision, using
/// ContextChange::Invalidate when geometry changed but status otherwise did
/// not. Never attach a snapshot to a different revision just because counts
/// happen to agree.
#[derive(Clone,Debug)]
pub(crate) struct ManagerReadout {
    instance:pm::InstanceId,
    revision:u64,
    pub(crate) catalog:pm::DesktopCatalog,
    pub(crate) monitors:Vec<pm::MonitorSummary>,
    pub(crate) active_monitor:Option<pm::MonitorKey>,
    pub(crate) overview_issue:Option<Unavailable>,
    overview:Option<om::Snapshot>,
}
impl ManagerReadout {
    /// Consume-by-value is not needed to keep status immutable, but exact
    /// instance/revision/fields must match. Unknown/unsafe phase never gets
    /// geometry. Core's ReadOnlyState supplies a final independent check.
    pub(crate) fn overview_for(&self,status:&pm::Snapshot)->Option<om::Snapshot>{
        let d=status.data();
        if self.instance!=status.instance()||self.revision!=status.revision()||
            d.phase!=pm::Phase::Active||d.maintenance||d.recovery_pending||
            d.desktops!=self.catalog||d.monitors!=self.monitors||
            d.active_monitor!=self.active_monitor{return None;}
        self.overview.clone()
    }
}

fn project_owned(ids:&SnapshotIds,revision:u64,o:&Observation)->Result<ManagerReadout,Unavailable>{
    let active=map_id(&ids.desktops,&o.active)?;
    let catalog=pm::DesktopCatalog{
        availability:pm::Availability::Verified,
        ordered:o.ordered.iter().map(|d|map_id(&ids.desktops,d).and_then(pm_desktop)).collect::<Result<_,_>>()?,
        active:Some(pm_desktop(active)?),
    };
    let active_monitor=o.active_monitor.map(|m|map_id(&ids.monitors,&m).and_then(pm_monitor)).transpose()?;
    let mut monitors=Vec::with_capacity(o.monitors.len());
    for m in &o.monitors{
        let count=o.tiles.iter().filter(|t|t.desktop==o.active&&t.monitor==m.raw).count();
        let focused=o.focused.and_then(|id|o.tiles.iter().find(|t|t.owner==id&&t.monitor==m.raw))
            .map(|t|map_id(&ids.windows,&t.owner).and_then(pm_window)).transpose()?;
        monitors.push(pm::MonitorSummary{id:pm_monitor(map_id(&ids.monitors,&m.raw)?)?,
            managed_count:u16::try_from(count).map_err(|_|Unavailable::Limit)?,focused});
    }
    let mut readout=ManagerReadout{instance:ids.instance,revision,catalog,monitors,active_monitor,
        overview_issue:None,overview:None};

    // Never represent off-camera parking or inferred intended cells as native
    // rectangles. Status still counts verified owned parked tiles; geometry
    // as a whole is explicitly unavailable rather than an incomplete page.
    if o.pending_geometry||o.tiles.iter().any(|t|t.frame.is_none_or(|r|!valid_rect(r))){
        readout.overview_issue=Some(if o.pending_geometry{Unavailable::PendingLayout}else{Unavailable::FrameUnverified});
        return Ok(readout);
    }
    let mut geometry=om::Snapshot{
        instance:om::InstanceKey::new(ids.instance.get()).map_err(|_|Unavailable::InvalidProjection)?,
        revision,
        monitors:o.monitors.iter().map(|m|Ok(om::MonitorGeometry{
            id:om_monitor(map_id(&ids.monitors,&m.raw)?)?,bounds:rect(m.bounds),
        })).collect::<Result<_,Unavailable>>()?,
        desktops:Vec::with_capacity(o.ordered.len()),
        active:Some(om_desktop(active)?),
        focus:None,
    };
    for &d in &o.ordered{
        let mut tiles=Vec::new();
        // Observation is in manager layout order, not HashMap iteration.
        for t in o.tiles.iter().filter(|t|t.desktop==d){
            let bounds=t.frame.ok_or(Unavailable::FrameUnverified)?;
            let id=om_window(map_id(&ids.windows,&t.owner)?)?;
            let monitor=om_monitor(map_id(&ids.monitors,&t.monitor)?)?;
            tiles.push(om::OwnedTileGeometry{id,monitor,bounds:rect(bounds)});
            if Some(t.owner)==o.focused{
                geometry.focus=Some(om::FocusGeometry{desktop:om_desktop(active)?,monitor,window:id});
            }
        }
        geometry.desktops.push(om::DesktopGeometry{id:om_desktop(map_id(&ids.desktops,&d)?)?,tiles});
    }
    if geometry.validate().is_err(){
        readout.overview_issue=Some(Unavailable::InvalidProjection);
        return Ok(readout);
    }
    readout.overview=Some(geometry);
    Ok(readout)
}

#[cfg(windows)]
mod native {
    use super::*;
    use super::super::{Manager,Managed,Desk,Id,os};
    use super::super::layout_monitors::{geometry_monitors,GeometryMonitor};
    use std::time::{Duration,Instant};
    use crate::desktops::DesktopId;

    // Soft owner-thread work budget plus hard model cardinality caps. No
    // retry/sleep/poll, no low-level hook thread work. This does not claim
    // a hard timeout for an individual documented COM/GDI query.
    const BUDGET:Duration=Duration::from_millis(250);
    fn budget(start:Instant)->Result<(),Unavailable>{
        if start.elapsed()>BUDGET{Err(Unavailable::PendingLayout)}else{Ok(())}
    }
    fn monitor(m:&GeometryMonitor)->NativeMonitor{
        NativeMonitor{raw:m.runtime_id,bounds:m.bounds,work:m.work,primary:m.primary,dpi:m.dpi}
    }
    fn identity(m:&Manager,id:Id,desk:Desk,current:DesktopId)->Result<WindowIdentity,Unavailable>{
        let w=m.managed.get(&id).ok_or(Unavailable::LayoutMismatch)?;
        if !w.claimed||!w.in_layout||w.floating||w.suspended||w.release_blocked||
            w.pending_move.is_some()||w.desk!=desk||w.desktop_current!=(desk.1==current){
            return Err(Unavailable::LayoutMismatch);
        }
        let claim=m.journal.ownership_token(id).ok_or(Unavailable::OwnershipUnknown)?;
        if claim==0{return Err(Unavailable::OwnershipUnknown);}
        let membership=m.desktops.window(id).map_err(|_|Unavailable::BackendUnknown)?;
        if membership.id!=desk.1||membership.on_current!=(desk.1==current){
            return Err(Unavailable::LayoutMismatch);
        }
        if m.journal.ownership_token(id)!=Some(claim){return Err(Unavailable::OwnershipUnknown);}
        Ok(WindowIdentity{raw:id,claim})
    }
    fn focus_eligible(w:&Managed,id:Id,desk:Desk,current:DesktopId)->bool{
        desk.1==current&&!w.parked&&!w.uncertain_geometry&&os::visible(id)&&
            !os::iconic(id)&&!os::zoomed(id)&&os::get_attr(id,14)==Some(0)&&os::mon(id)==desk.0
    }
    fn frame(w:&Managed,id:Id,desk:Desk,current:DesktopId)->Option<Rect>{
        if w.parked||w.uncertain_geometry||w.delivery.pending()||
            !os::visible(id)||os::iconic(id)||os::zoomed(id)||os::mon(id)!=desk.0{return None;}
        let cloak=os::get_attr(id,14)?;
        // Active: known un-cloaked. Inactive: known shell-cloaked with
        // actual GUID membership proof (not arbitrary hidden/minimized).
        if (desk.1==current&&cloak!=0)||(desk.1!=current&&(cloak&2==0||cloak&!7!=0)){
            return None;
        }
        let expected=w.last_rect?;
        let actual=os::exact_frame_bounds(id)?;
        (valid_rect(actual)&&crate::frame::matches(expected,actual)).then_some(actual)
    }

    impl Manager {
        /// On-demand owner-thread observation, no placements are applied and
        /// even the layout camera remains unchanged. The clone is used only
        /// to enumerate existing layout membership/order, never its computed
        /// intended rectangles. Actual DWM frames + confirmed ownership and
        /// native desktop membership are the only geometry source.
        pub(crate) fn read_only_geometry(&self,ids:&mut SnapshotIds,revision:u64)
            ->Result<ManagerReadout,Unavailable>{
            let start=Instant::now();
            if self.stopped||self.pending_switch.is_some()||self.snapshot_retry.is_some()||
                !crate::input::same_input_desktop(){
                return Err(Unavailable::PendingLayout);
            }
            let current=self.current.ok_or(Unavailable::BackendUnknown)?;
            let first=self.desktops.snapshot().map_err(|_|Unavailable::BackendUnknown)?;
            if first.active!=current||first.ordered!=self.ordered||
                first.ordered.is_empty()||first.ordered.len()>om::MAX_DESKTOPS{
                return Err(Unavailable::ChangedDuringRead);
            }
            budget(start)?;
            let mut first_monitors=geometry_monitors().map_err(|_|Unavailable::TopologyUnknown)?;
            first_monitors.sort_by_key(|m|m.runtime_id);
            if first_monitors.is_empty()||first_monitors.len()>om::MAX_MONITORS{
                return Err(Unavailable::TopologyUnknown);
            }
            let lookup:BTreeMap<_,_>=first_monitors.iter().map(|m|(m.runtime_id,m)).collect();
            if lookup.len()!=first_monitors.len(){return Err(Unavailable::TopologyUnknown);}
            let real_desktops:BTreeSet<_>=first.ordered.iter().copied().collect();
            let fg=os::fg();
            let mut tiles=Vec::new();
            let mut seen=BTreeSet::new();
            let mut total=0usize;
            let mut counts=BTreeMap::<u128,usize>::new();
            for (&desk,layout) in &self.layouts{
                if layout.is_empty(){continue;}
                let monitor=*lookup.get(&desk.0).ok_or(Unavailable::TopologyUnknown)?;
                if !real_desktops.contains(&desk.1){return Err(Unavailable::LayoutMismatch);}
                total=total.checked_add(layout.len()).ok_or(Unavailable::Limit)?;
                let count=counts.entry(desk.1.0).or_default();
                *count=count.checked_add(layout.len()).ok_or(Unavailable::Limit)?;
                if total>om::MAX_TOTAL_TILES||*count>om::MAX_TILES_PER_DESKTOP{
                    return Err(Unavailable::Limit);
                }
                budget(start)?;
                let mut copy=(*layout).clone();
                let placed=copy.placements(monitor.work);
                if placed.len()!=layout.len(){return Err(Unavailable::LayoutMismatch);}
                for p in placed{
                    budget(start)?;
                    let id=usize::try_from(p.id.0).map_err(|_|Unavailable::LayoutMismatch)?;
                    if id==0||!seen.insert(id){return Err(Unavailable::LayoutMismatch);}
                    let owner=identity(self,id,desk,current)?;
                    let w=self.managed.get(&id).ok_or(Unavailable::LayoutMismatch)?;
                    let observed=frame(w,id,desk,current);
                    // Re-read the same private token after native frame read.
                    if self.journal.ownership_token(id)!=Some(owner.claim){
                        return Err(Unavailable::OwnershipUnknown);
                    }
                    tiles.push(TileObservation{owner,desktop:desk.1.0,monitor:desk.0,
                        frame:observed,focus_eligible:focus_eligible(w,id,desk,current)});
                }
            }
            // No silently omitted tile or invented tile from managed map.
            if self.managed.values().filter(|w|w.in_layout).count()!=seen.len()||
                self.managed.iter().any(|(id,w)|w.in_layout&&!seen.contains(id)){
                return Err(Unavailable::LayoutMismatch);
            }
            let focused=tiles.iter().find(|t|t.owner.raw==fg&&t.focus_eligible).map(|t|t.owner);
            let active_monitor=focused.and_then(|f|tiles.iter().find(|t|t.owner==f).map(|t|t.monitor))
                .or_else(||lookup.contains_key(&self.monitor).then_some(self.monitor));
            // Verify every identity again; if only frame observation changed,
            // keep coherent status but suppress overview entirely.
            for tile in &mut tiles{
                budget(start)?;
                let desk=(tile.monitor,DesktopId(tile.desktop));
                let id=tile.owner.raw;
                if identity(self,id,desk,current)?!=tile.owner{
                    return Err(Unavailable::OwnershipUnknown);
                }
                let w=self.managed.get(&id).ok_or(Unavailable::LayoutMismatch)?;
                if focus_eligible(w,id,desk,current)!=tile.focus_eligible{
                    return Err(Unavailable::ChangedDuringRead);
                }
                if let Some(previous)=tile.frame{
                    if frame(w,id,desk,current)!=Some(previous){tile.frame=None;}
                }
                if self.journal.ownership_token(id)!=Some(tile.owner.claim){
                    return Err(Unavailable::OwnershipUnknown);
                }
            }
            budget(start)?;
            let mut final_monitors=geometry_monitors().map_err(|_|Unavailable::TopologyUnknown)?;
            final_monitors.sort_by_key(|m|m.runtime_id);
            let final_desktops=self.desktops.snapshot().map_err(|_|Unavailable::BackendUnknown)?;
            if first_monitors!=final_monitors||first.active!=final_desktops.active||
                first.ordered!=final_desktops.ordered||os::fg()!=fg||
                !crate::input::same_input_desktop(){
                return Err(Unavailable::ChangedDuringRead);
            }
            budget(start)?;
            ids.project(revision,Observation{
                ordered:first.ordered.iter().map(|d|d.0).collect(),active:current.0,
                monitors:first_monitors.iter().map(monitor).collect(),tiles,
                active_monitor,focused,pending_geometry:self.focus.is_some(),
            })
        }
    }
}


#[cfg(test)]
mod tests{
    use super::*;
    fn instance()->pm::InstanceId{pm::InstanceId::new(0xabc).unwrap()}
    fn owner(n:usize,c:u64)->WindowIdentity{WindowIdentity{raw:10000+n,claim:29000+c}}
    fn bounds(x:i32,y:i32,width:i32,height:i32)->Rect{Rect{x,y,width,height}}
    fn observation()->Observation{
        Observation{
            ordered:vec![0x100000,0x200000],active:0x100000,
            monitors:vec![
                NativeMonitor{raw:9001,bounds:bounds(-1920,0,1920,1080),work:bounds(-1920,0,1920,1040),primary:false,dpi:96},
                NativeMonitor{raw:9002,bounds:bounds(0,0,2560,1440),work:bounds(0,0,2560,1380),primary:true,dpi:144},
            ],
            tiles:vec![
                TileObservation{owner:owner(1,1),desktop:0x100000,monitor:9001,frame:Some(bounds(-1910,10,940,1020)),focus_eligible:true},
                TileObservation{owner:owner(2,2),desktop:0x200000,monitor:9002,frame:Some(bounds(10,10,1200,1360)),focus_eligible:false},
            ],
            active_monitor:Some(9001),focused:Some(owner(1,1)),pending_geometry:false,
        }
    }
    fn status(readout:&ManagerReadout)->pm::SnapshotData{
        let theme=pm::ThemeId::new("hoek.default").unwrap();
        pm::SnapshotData{
            phase:pm::Phase::Active,desktops:readout.catalog.clone(),monitors:readout.monitors.clone(),
            active_monitor:readout.active_monitor,input_available:true,maintenance:false,recovery_pending:false,
            settings:pm::SettingsMetadata{revision:1,current_theme:theme.clone(),available_themes:vec![theme]},
        }
    }
    #[test] fn exact_order_negative_origin_actual_status_and_geometry(){
        let mut ids=SnapshotIds::new(instance());
        let r=ids.project(1,observation()).unwrap();
        assert_eq!(r.catalog.ordered.len(),2);
        assert_eq!(r.monitors[0].managed_count,1);
        assert_eq!(r.monitors[1].managed_count,0);
        let publisher=pm::Publisher::new(instance(),status(&r)).unwrap();
        let geometry=r.overview_for(&publisher.current()).unwrap();
        assert_eq!(geometry.monitors[0].bounds.x,-1920);
        assert_eq!(geometry.desktops[0].tiles[0].bounds.x,-1910);
        assert_eq!(geometry.desktops[1].tiles[0].bounds.width,1200);
        assert_eq!(geometry.active.map(|x|x.get()),r.catalog.active.map(|x|x.get()));
        assert_eq!(geometry.focus.unwrap().window.get(),r.monitors[0].focused.unwrap().get());
        assert_ne!(geometry.focus.unwrap().window.get(),owner(1,1).raw as u128);
        assert_ne!(geometry.focus.unwrap().window.get(),owner(1,1).claim as u128);
        assert_ne!(geometry.desktops[0].id.get(),0x100000);
        assert_ne!(geometry.monitors[0].id.get(),9001);
    }
    #[test] fn no_partial_overview_when_parked_but_count_remains_truthful(){
        let mut ids=SnapshotIds::new(instance());
        let mut o=observation();o.tiles[0].frame=None;o.tiles[0].focus_eligible=false;o.focused=None;
        let r=ids.project(1,o).unwrap();
        assert_eq!(r.monitors[0].managed_count,1);
        assert_eq!(r.monitors[0].focused,None);
        assert_eq!(r.overview_issue,Some(Unavailable::FrameUnverified));
        let p=pm::Publisher::new(instance(),status(&r)).unwrap();
        assert!(r.overview_for(&p.current()).is_none());
    }
    #[test] fn stale_revision_and_mismatched_status_refused(){
        let mut ids=SnapshotIds::new(instance());
        let r=ids.project(1,observation()).unwrap();
        assert!(matches!(ids.project(1,observation()),Err(Unavailable::StaleRevision)));
        let mut p=pm::Publisher::new(instance(),status(&r)).unwrap();
        assert!(r.overview_for(&p.current()).is_some());
        p.publish(status(&r),pm::ContextChange::Invalidate).unwrap();
        assert!(r.overview_for(&p.current()).is_none());
        let mut wrong=status(&r);wrong.monitors[0].managed_count=2;
        let p=pm::Publisher::new(instance(),wrong).unwrap();
        assert!(r.overview_for(&p.current()).is_none());
        let p=pm::Publisher::new(pm::InstanceId::new(0xdef).unwrap(),status(&r)).unwrap();
        assert!(r.overview_for(&p.current()).is_none());
    }
    #[test] fn same_raw_handle_new_claim_never_reuses_id(){
        let mut ids=SnapshotIds::new(instance());
        let a=ids.project(1,observation()).unwrap();
        let old=a.monitors[0].focused.unwrap();
        let b=ids.project(2,observation()).unwrap();
        assert_eq!(b.monitors[0].focused,Some(old));
        let mut o=observation();o.tiles[0].owner=owner(1,99);o.focused=Some(owner(1,99));
        let c=ids.project(3,o).unwrap();
        assert_ne!(c.monitors[0].focused,Some(old));
    }
    #[test] fn monitor_topology_invalidates_without_workarea_only_alias(){
        let mut ids=SnapshotIds::new(instance());
        let a=ids.project(1,observation()).unwrap();
        let mut o=observation();o.monitors[0].work.height=1000;
        let b=ids.project(2,o).unwrap();
        assert_eq!(a.monitors[0].id,b.monitors[0].id);
        ids.invalidate_topology();
        let c=ids.project(3,observation()).unwrap();
        assert_ne!(a.monitors[0].id,c.monitors[0].id);
        assert_eq!(a.catalog,c.catalog);
    }
    #[test] fn reorder_desktops_preserves_assigned_id_but_true_order_changes(){
        let mut ids=SnapshotIds::new(instance());
        let a=ids.project(1,observation()).unwrap();
        let mut o=observation();o.ordered.reverse();
        let b=ids.project(2,o).unwrap();
        assert_eq!(b.catalog.ordered,vec![a.catalog.ordered[1],a.catalog.ordered[0]]);
        assert_eq!(b.catalog.active,a.catalog.active);
    }
    #[test] fn duplicate_or_unknown_tile_refused_without_retiring_ids(){
        let mut ids=SnapshotIds::new(instance());
        let a=ids.project(1,observation()).unwrap();
        let mut duplicate=observation();
        duplicate.tiles[1].owner=duplicate.tiles[0].owner;
        assert!(matches!(ids.project(2,duplicate),Err(Unavailable::LayoutMismatch)));
        let mut unknown=observation();unknown.tiles[1].desktop=0x999;
        assert!(matches!(ids.project(2,unknown),Err(Unavailable::LayoutMismatch)));
        let b=ids.project(2,observation()).unwrap();
        assert_eq!(a.catalog,b.catalog);
        assert_eq!(a.monitors,b.monitors);
    }
    #[test] fn unknown_focus_or_bad_workarea_not_invented(){
        let mut ids=SnapshotIds::new(instance());
        let mut o=observation();o.focused=Some(owner(9,9));
        assert!(matches!(ids.project(1,o),Err(Unavailable::LayoutMismatch)));
        let mut o=observation();o.monitors[0].work.x=-2000;
        assert!(matches!(ids.project(1,o),Err(Unavailable::TopologyUnknown)));
    }
    #[test] fn invalid_frame_or_pending_layout_suppresses_geometry_not_status(){
        let mut ids=SnapshotIds::new(instance());
        let mut o=observation();o.tiles[1].frame=Some(bounds(i32::MAX-2,0,3,100));
        assert_eq!(ids.project(1,o).unwrap().overview_issue,Some(Unavailable::FrameUnverified));
        let mut o=observation();o.pending_geometry=true;
        let r=ids.project(2,o).unwrap();
        assert_eq!(r.overview_issue,Some(Unavailable::PendingLayout));
        assert_eq!(r.monitors[0].managed_count,1);
    }
    #[test] fn bounded_tiles_and_counter_no_wrap(){
        let mut ids=SnapshotIds::new(instance());
        let mut o=observation();let seed=o.tiles[0];
        for i in 0..om::MAX_TILES_PER_DESKTOP{
            o.tiles.push(TileObservation{owner:owner(100+i,100+i as u64),..seed});
        }
        assert!(matches!(ids.project(1,o),Err(Unavailable::Limit)));
        ids.next=u128::MAX;
        assert!(matches!(ids.project(1,observation()),Err(Unavailable::CounterExhausted)));
    }
}
