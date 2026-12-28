use crate::{
    ack::{Ack, Step},
    desktops::{DesktopBackend,DesktopId,DesktopSnapshot},
    desktop_policy::{self,InactiveRestore},
    platform::{self as os, Id, Monitor},
    viewport::fits,
};
use hoek_config::{Config, WindowPolicy};
use hoek_core::{Direction, Layout, Rect, WindowId};
use std::{
    collections::{BTreeMap, HashMap},
    path::PathBuf,
    process::Command,
    time::{Duration, Instant},
};
use windows_sys::Win32::UI::WindowsAndMessaging::WINDOWPLACEMENT;
#[path="layout_monitors.rs"]
mod layout_monitors;
#[path="geometry_snapshot.rs"]
pub(crate) mod geometry_snapshot;
use layout_monitors::{LayoutPolicies, valid_work_area};
type Desk = (Monitor,DesktopId);
fn membership_matches(backend:&DesktopBackend,current:Option<DesktopId>,id:Id)->bool {
    desktop_policy::current_membership(current.map(|d|d.0),
        backend.window(id).ok().map(|w|(w.id.0,w.on_current)))
}
fn on_current(backend:&DesktopBackend,current:Option<DesktopId>,id:Id)->bool {
    // Match both documented membership and a fresh actual active GUID.
    // The latter handles pinned/ambiguous windows during a desktop change.
    current.is_some() && membership_matches(backend,current,id) && backend.current_id().ok()==current
}
fn key(id: Id) -> WindowId {
    WindowId(id as u64)
}
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
enum Target {
    Park,
    Tile(Rect),
}
enum GeometryRestore {
    Current{placement:WINDOWPLACEMENT,desktop:DesktopId},
    Inactive{outer:Rect,desktop:DesktopId},
}
struct PendingFocus {
    id: Id,
    from: Id,
    created: Instant,
    delivery: Ack<Id>,
}
struct Managed {
    pid: u32,
    claimed: bool,
    release_blocked: bool,
    unpark_wait: Option<Instant>,
    desk: Desk,
    original: WINDOWPLACEMENT,
    original_outer:Option<Rect>,
    desktop_current:bool,
    pending_move:Option<(DesktopId,Instant)>,
    recover_minimize:bool,
    original_corner: Option<u32>,
    // parked is a minimize initiated by us, never a user minimize.
    parked: bool,
    park_observed: bool,
    park_crossed_desktop:bool,
    floating: bool,
    in_layout: bool,
    suspended: bool,
    moved: bool,
    last_rect: Option<Rect>,
    issued_rect:Option<Rect>,
    uncertain_geometry:bool,
    delivery: Ack<Target>,
}
pub struct Manager {
    cfg: Config,
    journal: crate::recovery::NativeJournal,
    config_path: Option<PathBuf>,
    managed: HashMap<Id, Managed>,
    layouts: BTreeMap<Desk, Layout>,
    layout_policies:LayoutPolicies,
    desktops:DesktopBackend,
    current:Option<DesktopId>,
    ordered:Vec<DesktopId>,
    pending_switch:Option<(DesktopId,Instant)>,
    snapshot_retry:Option<Instant>,
    terminal: crate::terminal::TerminalLauncher,
    focus: Option<PendingFocus>,
    stopped: bool,
    last_fg: Id,
    monitor: Monitor,
}
impl Manager {
    pub fn new(cfg: Config, config_path: Option<PathBuf>, journal:crate::recovery::NativeJournal) -> Result<Self,String> {
        let desktops=DesktopBackend::open().map_err(|e|format!("Native virtual desktop backend unavailable: {e}. Use Windows Win+Tab; Hoek did not activate."))?;
        let initial=desktops.snapshot()?;
        if !initial.ordered.contains(&initial.active){return Err("Current native desktop unknown; Hoek did not activate".into());}
        // Resolve logical global defaults and, only if configured, read a
        // verified display inventory. No window mutation during observation.
        let layout_policies=LayoutPolicies::observe(&cfg.layout)?;
        eprintln!("hoek-wm: {}",layout_policies.diagnostic());
        Ok(Self {
            cfg,
            journal,
            config_path,
            managed: HashMap::new(),
            layouts: BTreeMap::new(),
            layout_policies,
            desktops,current:Some(initial.active),ordered:initial.ordered,pending_switch:None,snapshot_retry:None,
            terminal: Default::default(),
            focus: None,
            stopped: false,
            last_fg: 0,
            monitor: os::mon(os::fg()),
        })
    }
    fn layout(&mut self, desk: Desk) -> &mut Layout {
        let effective=self.layout_policies.for_monitor(desk.0);
        let width=effective.default_width_percent;
        // Core placements use physical pixels; scale the logical preference
        // exactly once for this monitor, not for the active/primary display.
        let gap=os::scaled_gap(desk.0,effective.gap_px);
        let layout=self.layouts.entry(desk).or_insert_with(||Layout::new(gap,width));
        // Existing user-resized fixed widths remain in the core; only the
        // default for ordinary columns is changed. No OS placement here.
        layout.set_gap(gap);
        layout.set_default_width_percent(width);
        layout
    }

    /// Future native display-dirty signal calls this BEFORE reconcile on
    /// topology/work-area/DPI/session changes. No polling and no window
    /// movement: only logical policy metadata is refreshed here.
    pub fn refresh_layout_topology(&mut self){
        if self.stopped{return;}
        let previous=self.layout_policies.diagnostic();
        match LayoutPolicies::observe(&self.cfg.layout){
            Ok(next)=>self.layout_policies=next,
            Err(e)=>self.layout_policies.invalidate(&e),
        }
        let status=self.layout_policies.diagnostic();
        if previous!=status{eprintln!("hoek-wm: {status}");}
    }

    pub fn layout_status(&self)->String{self.layout_policies.diagnostic()}
    // A native GUID transition may be observed in an action before the
    // debounced membership reconcile. Invalidate CURRENT observations now
    // (including a rapid return or lost backend); claims/layout order stay
    // intact, no window operation is issued. A new membership pass must
    // prove the window again before recovery/minimize/position/focus.
    fn invalidate_desktop_observations(&mut self,before:Option<DesktopId>,after:Option<DesktopId>){
        let before=before.map(|d|d.0);let after=after.map(|d|d.0);
        if !desktop_policy::observation_boundary(before,after){return;}
        self.focus=None;
        self.last_fg=0;
        for w in self.managed.values_mut(){
            let change=desktop_policy::transition_observation(before,after,
                desktop_policy::DesktopObservation{
                    current:w.desktop_current,
                    recover_minimize:w.recover_minimize,
                    park_crossed_desktop:w.park_crossed_desktop,
                    uncertain_geometry:w.uncertain_geometry,
                },w.parked,w.delivery.pending());
            w.desktop_current=change.next.current;
            w.recover_minimize=change.next.recover_minimize;
            w.park_crossed_desktop=change.next.park_crossed_desktop;
            w.uncertain_geometry=change.next.uncertain_geometry;
            // Keep issued/last-frame proof and durable ownership journal.
            // A queued cross-process request cannot be cancelled; resetting
            // the local delivery never certifies it completed.
            if change.reset_delivery{w.delivery.reset();}
        }
    }

    fn apply_snapshot(&mut self,snapshot:DesktopSnapshot){
        self.snapshot_retry=None;
        let before=self.current;
        self.current=snapshot.ordered.contains(&snapshot.active).then_some(snapshot.active);
        self.ordered=snapshot.ordered;
        self.invalidate_desktop_observations(before,self.current);
        if let Some((target,deadline))=self.pending_switch{
            if self.current==Some(target) || (before.is_some() && self.current!=before)
                || Instant::now()>=deadline {self.pending_switch=None;}
        }
        // Keep per-GUID layout/camera state across native desktop switches.
        // Deleted desktops can be removed only once all windows migrated away.
        let ordered=&self.ordered;
        self.layouts.retain(|desk,layout|ordered.contains(&desk.1)||!layout.is_empty());
    }
    fn refresh_snapshot(&mut self){
        match self.desktops.snapshot(){
            Ok(s)=>self.apply_snapshot(s),
            Err(e)=>{
                if self.current.is_some(){
                    eprintln!("hoek-wm: native desktop snapshot unavailable; layout paused: {e}");
                    self.snapshot_retry=Some(Instant::now()+Duration::from_secs(2));
                }
                if self.snapshot_retry.is_some_and(|deadline|Instant::now()>=deadline){self.snapshot_retry=None;}
                let before=self.current;
                self.current=None;self.ordered.clear();
                self.invalidate_desktop_observations(before,None);
                if self.pending_switch.is_some_and(|(_,deadline)|Instant::now()>=deadline){self.pending_switch=None;}
            }
        }
    }
    fn current_desk(&self,m:Monitor)->Option<Desk>{self.current.filter(|_|m!=0).map(|d|(m,d))}
    pub fn workspace(&self) -> usize {
        self.current.and_then(|id|self.ordered.iter().position(|&d|d==id)).map_or(0,|i|i+1)
    }
    pub fn workspace_count(&self)->usize {
        if self.current.is_some(){self.ordered.len()}else{0}
    }
    pub fn desktop_status(&self)->u8{if self.current.is_some(){2}else{3}}
    /// Low-rate safety net for external Win+Tab changes (including switching
    /// into an empty desktop when no application WinEvent fires). Only read
    /// the actual native catalog/current GUID; unchanged state performs no
    /// window discovery, geometry or title reads.
    pub fn poll_desktop_changed(&mut self)->bool {
        if self.stopped{return false;}
        match self.desktops.snapshot(){
            Ok(s)=>self.current!=Some(s.active)||self.ordered!=s.ordered,
            Err(_)=>self.current.is_some(),
        }
    }
    pub fn status(&self)->(Id,u32,usize){
        let Some(desk)=self.current_desk(self.monitor) else{return (0,0,0)};
        let fg=os::fg();
        let focused=self.managed.get(&fg).filter(|w|w.desktop_current && w.claimed && w.in_layout && !w.floating && !w.parked && w.desk==desk && self.journal.owns(fg)==Some(true) && on_current(&self.desktops,self.current,fg)).map_or((0,0),|w|(fg,w.pid));
        let count=if self.desktops.current_id().ok()==self.current{
            self.managed.iter().filter(|(id,w)|w.desktop_current && w.claimed && w.in_layout && !w.floating && w.desk==desk && membership_matches(&self.desktops,self.current,**id)).count()
        }else{0};
        (focused.0,focused.1,count)
    }
    fn detach(&mut self, id: Id) {
        if let Some(w) = self.managed.get_mut(&id) {
            if w.in_layout {
                if let Some(l) = self.layouts.get_mut(&w.desk) {
                    l.remove(key(id));
                }
                w.in_layout = false;
            }
        }
    }
    fn include(&mut self, id: Id) {
        let Some(w) = self.managed.get_mut(&id) else {
            return;
        };
        if w.suspended || w.floating || w.in_layout || !w.claimed {
            return;
        }
        w.in_layout = true;
        let desk = w.desk;
        let l = self.layout(desk);
        let before = l.focused();
        l.add(key(id));
        if id != os::fg() {
            if let Some(prev) = before {
                l.focus(prev);
            }
        }
    }
    fn adopt(&mut self, id: Id) {
        if self.managed.contains_key(&id) || !os::eligible(id) || !on_current(&self.desktops,self.current,id) {
            return;
        }
        let pid = os::pid(id);
        let policy = self.cfg.window_policy(&os::exe_name(pid), &os::class(id));
        if matches!(policy, WindowPolicy::Ignore) {
            return;
        }
        let Some(original) = os::snapshot(id) else {
            return;
        };
        let mon = os::mon(id);
        if mon == 0 {
            return;
        }
        let Some(desk)=self.current_desk(mon) else{return};
        let original_outer=os::bounds(id);
        let mut floating = matches!(policy, WindowPolicy::Float);
        let claimed = if floating {false} else {
            match self.journal.claim(id,pid,original) {
                Ok(())=>true,
                Err(e)=>{eprintln!("hoek-wm: cannot safely claim window: {e}; left floating");floating=true;false}
            }
        };
        self.managed.insert(
            id,
            Managed {
                pid,
                claimed,
                release_blocked:false,
                unpark_wait:None,
                desk,
                original,original_outer,desktop_current:true,pending_move:None,recover_minimize:false,
                original_corner: None,
                parked: false,
                park_observed: false,park_crossed_desktop:false,
                floating,
                in_layout: false,
                suspended: false,
                moved: false,
                last_rect: None,issued_rect:None,uncertain_geometry:false,
                delivery: Ack::default(),
            },
        );
        if !floating {
            if !on_current(&self.desktops,self.current,id) {
                // Desktop changed during journal claim; no visual mutation.
                if self.journal.forget(id).is_ok(){self.managed.remove(&id);}else{self.managed.get_mut(&id).unwrap().release_blocked=true;}
                return;
            }
            if self.set_corner(id) {self.include(id);}
            else {self.managed.get_mut(&id).unwrap().floating=true;self.release_many(&[id]);}
        }
    }
    fn set_corner(&mut self, id: Id)->bool {
        if let Some(w) = self.managed.get_mut(&id) {
            if !w.claimed || !on_current(&self.desktops,self.current,id)||!os::visible(id)||os::cloaked(id)!=Some(false){return false}
            if w.original_corner.is_some(){return true}
            let want=os::corner(self.cfg.appearance.radius_px);
            if let Some(prev)=os::get_attr(id,os::CORNER) {
                if prev!=want {
                    if let Err(e)=self.journal.record_corner(id,prev,want){
                        eprintln!("hoek-wm: corner journal failed: {e}");return false
                    }
                    if self.journal.owns(id)!=Some(true)||!on_current(&self.desktops,self.current,id)||os::cloaked(id)!=Some(false){return false}
                    w.original_corner=Some(prev);
                    os::set_attr(id,os::CORNER,want);
                }
            }
        }
        true
    }
    fn restore_target(id: Id, w: &Managed, cloaked:Option<bool>) -> Result<Option<WINDOWPLACEMENT>,()> {
        use crate::restore::{policy, Policy};
        let external_full = !os::iconic(id)
            && !os::zoomed(id)
            && os::fullscreen(id, w.desk.0)
            && !w.last_rect.is_some_and(|r|os::matches_frame(id,r))
            && !w.issued_rect.is_some_and(|r|os::matches_frame(id,r))
            && !matches!(w.delivery.wanted,Some(Target::Tile(r)) if os::matches_frame(id,r));
        let live_owned=w.last_rect.is_some_and(|r|os::matches_frame(id,r))
            || w.issued_rect.is_some_and(|r|os::matches_frame(id,r))
            || matches!(w.delivery.wanted,Some(Target::Tile(r)) if os::matches_frame(id,r));
        let changed_after_ack=w.moved && !w.parked && !w.delivery.pending() && !w.uncertain_geometry
            && !os::iconic(id) && !os::zoomed(id) && !live_owned;
        if changed_after_ack{return if cloaked.is_none(){Err(())}else{Ok(None)};}
        match policy(
            w.moved,
            w.parked,
            os::visible(id),
            cloaked,
            external_full,
            os::zoomed(id),
        ) {
            Policy::Leave => Ok(None),
            Policy::Defer => Err(()),
            Policy::OriginalNormal => Ok(Some(os::restoration(id, &w.original, false))),
            Policy::PreserveCurrent => Ok(Some(os::restoration(id, &w.original, true))),
        }
    }
    fn clear_restoration(w: &mut Managed) {
        w.moved = false;
        w.parked = false;
        w.park_observed = false;w.park_crossed_desktop=false;
        w.unpark_wait=None;
        w.last_rect = None;
        w.issued_rect=None;w.uncertain_geometry=false;
        w.delivery.reset();
    }
    /// Release only claims still matching the HWND marker and process identity.
    /// All restore requests are sent in parallel bounded rounds. Never forget a
    /// claim on timeout, and never retry a new tiling operation on unresolved float.
    fn release_many(&mut self,ids:&[Id])->usize {
        let mut jobs: Vec<(Id,Option<GeometryRestore>,Option<u32>)>=Vec::new();
        let mut complete=Vec::new();
        let mut unresolved=0usize;
        for &id in ids {
            let Some(w)=self.managed.get(&id)else{continue};
            if !w.claimed {continue}
            if w.release_blocked {unresolved+=1;continue}
            match self.journal.owns(id) {
                Some(false)=>{complete.push(id);continue},
                None=>{unresolved+=1;continue},
                Some(true)=>{}
            }
            let membership=self.desktops.window(id).ok();
            let attempted=w.moved||w.issued_rect.is_some()||w.delivery.pending()||w.uncertain_geometry;
            let cloaked=os::cloaked(id);
            if (attempted||w.parked||w.original_corner.is_some()) && cloaked.is_none(){
                unresolved+=1;continue;
            }
            let currently_owned=membership.as_ref().is_some_and(|d|d.on_current&&self.current==Some(d.id))&&on_current(&self.desktops,self.current,id);
            let target=if currently_owned {
                // User-minimized/maximized windows must not be shown/restored
                // merely because Hoek is exiting. Keep owned geometry pending.
                if (attempted||w.parked) && (os::zoomed(id)||(!w.parked&&os::iconic(id))){
                    unresolved+=1;continue;
                }
                if w.uncertain_geometry || (w.parked&&(w.park_crossed_desktop||!w.park_observed)){
                    unresolved+=1;continue;
                }
                // Do not infer visual ownership from fallback raw HWND rects.
                if attempted&&!w.parked&&os::exact_frame_bounds(id).is_none(){
                    unresolved+=1;continue;
                }
                let Ok(p)=Self::restore_target(id,w,cloaked) else{unresolved+=1;continue;};
                if p.is_none()&&(w.parked||w.delivery.pending()){
                    unresolved+=1;continue;
                }
                p.map(|placement|GeometryRestore::Current{placement,desktop:membership.as_ref().unwrap().id})
            }else{
                let inactive=membership.as_ref().filter(|d|!d.on_current&&self.current.is_some()&&self.ordered.contains(&d.id));
                // No inactive ShowWindow, unpark, desktop switch or movement of
                // unrelated windows. Only exact previously-owned normal geometry
                // can be restored via nonactivating screen-coordinate SetWindowPos.
                let owned_frame=if w.last_rect.is_some()||w.issued_rect.is_some(){
                    os::exact_frame_bounds(id).map(|frame|w.last_rect.is_some_and(|r|crate::frame::matches(r,frame))
                        || w.issued_rect.is_some_and(|r|crate::frame::matches(r,frame)))
                }else{None};
                match desktop_policy::inactive_restore(
                    attempted,w.parked,inactive.is_some(),os::visible(id)&&cloaked==Some(true)&&!os::iconic(id)&&!os::zoomed(id),
                    owned_frame,w.delivery.pending()||w.uncertain_geometry,w.original_outer.is_some()
                ){
                    InactiveRestore::Leave=>None,
                    InactiveRestore::RestoreGeometry=>Some(GeometryRestore::Inactive{
                        outer:w.original_outer.unwrap(),desktop:inactive.unwrap().id,
                    }),
                    InactiveRestore::Defer=>{unresolved+=1;continue;}
                }
            };
            let expected=os::corner(self.cfg.appearance.radius_px);
            let corner=match w.original_corner {
                Some(previous)=>match os::get_attr(id,os::CORNER){
                    Some(actual) if actual==expected=>Some(previous),
                    Some(_)=>None,
                    None=>{unresolved+=1;continue;}
                },
                None=>None,
            };
            if target.is_none() && corner.is_none(){complete.push(id);}
            else{jobs.push((id,target,corner));}
        }
        let expected_corner=os::corner(self.cfg.appearance.radius_px);
        // Recheck identity AND desktop immediately before each compensation.
        // Another native desktop switch during teardown cannot expose a window.
        for (id,placement,corner) in &mut jobs{
            if self.journal.owns(*id)!=Some(true)||os::cloaked(*id).is_none(){continue}
            if let Some(value)=corner{
                if os::get_attr(*id,os::CORNER)==Some(expected_corner){os::set_attr(*id,os::CORNER,*value);}
            }
            if self.journal.owns(*id)!=Some(true){continue}
            if let Some(restore)=placement {
                let membership=self.desktops.window(*id).ok();
                match restore{
                    GeometryRestore::Current{placement,desktop} if membership.as_ref().is_some_and(|d|d.on_current&&d.id==*desktop)&&on_current(&self.desktops,Some(*desktop),*id)=>{
                        // The live show state may have changed since collecting.
                        // Only Hoek-owned parked requests may unminimize.
                        let Some(w)=self.managed.get(id)else{continue};
                        if w.uncertain_geometry||os::zoomed(*id)||!os::visible(*id)||os::cloaked(*id)!=Some(false){continue;}
                        let live_ok=if w.parked&&os::iconic(*id){
                            w.park_observed&&!w.park_crossed_desktop
                        }else if !os::iconic(*id){
                            os::exact_frame_bounds(*id).is_some_and(|frame|
                                w.last_rect.is_some_and(|r|crate::frame::matches(r,frame))
                                || w.issued_rect.is_some_and(|r|crate::frame::matches(r,frame)))
                        }else{false};
                        if live_ok{
                            // A user could have resized/moved the same HWND
                            // while earlier jobs ran. Recompute target from
                            // current show state and recheck actual desktop.
                            if let Ok(Some(fresh))=Self::restore_target(*id,w,os::cloaked(*id)){
                                if self.journal.owns(*id)==Some(true)&&on_current(&self.desktops,Some(*desktop),*id){
                                    *placement=fresh;
                                    os::restore(*id,placement);
                                }
                            }
                        }
                    }
                    GeometryRestore::Inactive{outer,desktop} if membership.as_ref().is_some_and(|d|!d.on_current&&d.id==*desktop)
                        && self.desktops.current_id().is_ok_and(|d|d!=*desktop)
                        && os::visible(*id)&&os::cloaked(*id)==Some(true)&&!os::iconic(*id)&&!os::zoomed(*id)=>{
                        // Recheck exact owned frame after all previous jobs.
                        if self.managed.get(id).is_some_and(|w|os::exact_frame_bounds(*id).is_some_and(|frame|
                            w.last_rect.is_some_and(|r|crate::frame::matches(r,frame))
                            ||w.issued_rect.is_some_and(|r|crate::frame::matches(r,frame)))){
                            os::position_raw(*id,*outer);
                        }
                    }
                    _=>{}
                }
            }
        }
        for _ in 0..3 {
            if jobs.is_empty(){break}
            std::thread::sleep(Duration::from_millis(150));
            let backend=&self.desktops;
            jobs.retain(|(id,p,c)|match self.journal.owns(*id){
                Some(false)=>{complete.push(*id);false},
                None=>true,
                Some(true)=>{
                    let cloaked=os::cloaked(*id);
                    let geometry=p.as_ref().is_none_or(|p|{
                        let membership=backend.window(*id).ok();
                        match p{
                            GeometryRestore::Current{placement,desktop}=>membership.as_ref().is_some_and(|d|d.id==*desktop
                                && cloaked==Some(!d.on_current))
                                && os::visible(*id)&&os::restored(*id,placement),
                            GeometryRestore::Inactive{outer,desktop}=>membership.as_ref().is_some_and(|d|d.id==*desktop
                                && cloaked==Some(!d.on_current))
                                && !os::iconic(*id)&&!os::zoomed(*id)&&os::visible(*id)&&os::bounds(*id)==Some(*outer),
                        }
                    });
                    let done=geometry && cloaked.is_some() && c.is_none_or(|original|os::get_attr(*id,os::CORNER).is_some_and(|actual|actual==original || actual!=expected_corner));
                    if done{complete.push(*id);}!done
                }
            });
        }
        unresolved+=jobs.len();
        // Keep unresolved ownership in the durable journal, including native
        // inactive windows whose state/geometry could not be safely verified.
        for &id in ids {if !complete.contains(&id){if let Some(w)=self.managed.get_mut(&id){if w.claimed{w.release_blocked=true;}}}}
        for id in complete{
            match self.journal.forget(id){
                Ok(())=>if let Some(w)=self.managed.get_mut(&id){w.claimed=false;w.release_blocked=false;w.original_corner=None;Self::clear_restoration(w);},
                Err(e)=>{eprintln!("hoek-wm: cannot complete recovery journal: {e}");if let Some(w)=self.managed.get_mut(&id){w.release_blocked=true;}unresolved+=1;}
            }
        }
        unresolved
    }
    /// Stop issuing placement requests; restore before clearing durable ownership.
    pub fn shutdown(&mut self)->usize {
        if self.stopped{return 0}
        self.refresh_snapshot();self.stopped=true;self.focus=None;
        let ids=self.managed.keys().copied().collect::<Vec<_>>();
        let mut n=self.release_many(&ids);
        if n==0 && self.journal.has_pending(){n=1;}
        n
    }
    /// Capture pre-session geometry before a panel reserves work area or changes
    /// taskbar auto-hide. No positioning or parking occurs in this phase.
    pub fn capture_initial(&mut self){
        self.refresh_snapshot();
        for id in os::windows(){self.adopt(id);}
    }
    /// When a shell work-area restore failed, leave the durable journal intact
    /// rather than setting normal rectangles against the wrong desktop geometry.
    pub fn defer_recovery(&mut self)->usize{
        self.stopped=true; self.focus=None;
        usize::from(self.journal.has_pending())
    }
    pub fn reconcile(&mut self, discover: bool, foreground_event: bool, drag_done: Option<Id>) {
        if self.stopped{return;}
        let before_desktop=self.current;
        self.refresh_snapshot();
        let Some(current)=self.current else{
            for w in self.managed.values_mut(){
                if w.delivery.pending(){w.uncertain_geometry=true;w.delivery.reset();}
                w.desktop_current=false;w.recover_minimize=false;
                if w.parked{w.park_crossed_desktop=true;}
                if w.pending_move.is_some_and(|(_,deadline)|Instant::now()>=deadline){w.pending_move=None;}
            }
            return;
        };
        // A native switch request may return before Explorer publishes the
        // new active desktop. Don't reflow the old desktop during that gap.
        if self.pending_switch.is_some(){return;}
        let mut ids:Vec<Id>=self.managed.keys().copied().collect();
        ids.sort_unstable();
        for id in ids {
            let w=&self.managed[&id];
            let ownership=if w.claimed{self.journal.owns(id)}else{Some(os::exists(id,w.pid))};
            if ownership==Some(false){
                if w.claimed{if let Err(e)=self.journal.forget(id){eprintln!("hoek-wm: stale claim cleanup: {e}");}}
                self.detach(id);self.managed.remove(&id);continue;
            }
            if ownership.is_none(){
                self.detach(id);
                let w=self.managed.get_mut(&id).unwrap();w.floating=true;w.release_blocked=true;w.desktop_current=false;
                continue;
            }

            // Query real desktop GUID even for a cloaked window. Inactivity
            // changes neither a layout's camera nor its window order.
            let membership=self.desktops.window(id).ok().filter(|d|self.ordered.contains(&d.id));
            let w=self.managed.get_mut(&id).unwrap();
            let was_current=w.desktop_current;
            if w.pending_move.is_some_and(|(target,deadline)|membership.as_ref().is_some_and(|d|d.id==target)||Instant::now()>=deadline){
                w.pending_move=None;
            }
            let active=membership.as_ref().is_some_and(|d|d.on_current&&d.id==current)&&w.pending_move.is_none();
            let desktop=membership.as_ref().map(|d|d.id);
            let changed_desktop=desktop.is_some_and(|d|d!=w.desk.1);
            if changed_desktop{
                self.detach(id);
                let w=self.managed.get_mut(&id).unwrap();
                // Windows Task View or an explicit Hoek move can change the
                // actual desktop GUID. Update metadata only, never relocate it
                // back to the old logical workspace.
                w.desk.1=desktop.unwrap();
                if w.parked{w.park_crossed_desktop=true;}
                if w.delivery.pending(){w.uncertain_geometry=true;}
                w.delivery.reset();
            }
            let w=self.managed.get_mut(&id).unwrap();
            w.desktop_current=active;
            if !active{
                w.recover_minimize=false;
                if w.parked{w.park_crossed_desktop=true;}
                // Stale queued operations cannot be cancelled across processes.
                // Keep proof of the last issued frame for recovery, and never
                // issue another minimize/restore/position on this desktop.
                if w.delivery.pending(){w.uncertain_geometry=true;w.delivery.reset();}
                if self.focus.as_ref().is_some_and(|f|f.id==id){self.focus=None;}
                continue;
            }

            // Native monitor migrations are reflected only on the current,
            // normal desktop. Do not infer them from minimized placeholders.
            let migration=!w.parked&&!w.floating&&!w.delivery.pending()&&!os::iconic(id)&&!os::zoomed(id)&&os::visible(id)&&os::mon(id)!=w.desk.0;
            if os::work(w.desk.0).is_none()||drag_done==Some(id)||migration{
                let m=os::mon(id);
                if m!=0&&m!=w.desk.0{
                    self.detach(id);
                    let w=self.managed.get_mut(&id).unwrap();
                    w.desk=(m,current);
                    if w.delivery.pending(){w.uncertain_geometry=true;}
                    w.delivery.reset();
                }
            }
            let w=self.managed.get_mut(&id).unwrap();
            let iconic=os::iconic(id);
            if w.parked&&iconic{w.park_observed=true;}
            let ours=w.last_rect.is_some_and(|r|os::matches_frame(id,r))
                ||w.issued_rect.is_some_and(|r|os::matches_frame(id,r))
                ||matches!(w.delivery.wanted,Some(Target::Tile(r)) if os::matches_frame(id,r));
            // Preserve ordinary user minima; the explicitly configured
            // prevent_minimize behavior applies only to a previously current,
            // still-visible managed nonfloating tile on the SAME native GUID.
            // A minimized window found when returning to another native
            // desktop is never treated as a fresh user minimize to recover.
            let cloaked=os::cloaked(id);
            w.recover_minimize=self.cfg.layout.prevent_minimize&&before_desktop==Some(current)&&was_current
                &&!changed_desktop&&w.in_layout&&!w.floating&&!w.parked&&iconic&&os::visible(id)&&cloaked==Some(false);
            let suspended=!os::visible(id)||cloaked!=Some(false)||os::zoomed(id)
                ||(!w.parked&&iconic&&!w.recover_minimize)||(!iconic&&os::fullscreen(id,w.desk.0)&&!ours);
            w.suspended=suspended;
            if suspended{
                if w.delivery.pending(){w.uncertain_geometry=true;}
                w.delivery.reset();
                self.detach(id);
            }else{
                self.include(id);
            }
        }
        // Discovery/adoption always checks documented membership again.
        if discover{for id in os::windows(){self.adopt(id);}}
        let fg=os::fg();
        if fg!=0&&!self.managed.contains_key(&fg){self.adopt(fg);}
        if let Some(intent)=&self.focus{
            if crate::ack::end_focus_intent(
                intent.id,intent.from,fg,foreground_event,self.managed.get(&fg).is_some_and(|w|w.parked)
            ){self.focus=None;}
        }
        if self.focus.is_none()&&(self.last_fg!=fg||foreground_event){
            self.last_fg=fg;
            if let Some(w)=self.managed.get(&fg).filter(|w|w.desktop_current&&w.desk.1==current){
                let desk=w.desk;
                if w.floating{self.monitor=os::mon(fg);}
                else if !w.suspended&&!os::iconic(fg)&&os::visible(fg)&&os::cloaked(fg)==Some(false)
                    &&(!w.parked||(w.park_observed&&foreground_event)){
                    self.monitor=desk.0;
                    self.managed.get_mut(&fg).unwrap().park_observed=false;
                    self.include(fg);
                    if let Some(l)=self.layouts.get_mut(&desk){l.focus(key(fg));}
                }
            }else if fg!=0&&os::visible(fg){
                let m=os::mon(fg);if m!=0{self.monitor=m;}
            }
        }
        self.reflow();
    }
    fn reflow(&mut self) {
        let Some(current)=self.current else{return};
        if self.stopped||self.pending_switch.is_some(){return;}
        let now=Instant::now();
        let mut failed=Vec::new();
        // Native desktops supply visibility. Off-camera parking is confined
        // to the current native desktop; inactive layouts receive zero Win32
        // placement/minimize/unpark/foreground requests.
        let desks:Vec<Desk>=self.layouts.keys().copied().filter(|d|d.1==current).collect();
        for desk in desks{
            let Some((area,bounds))=os::work(desk.0)else{continue};
            if !valid_work_area(area,bounds){continue;}
            let effective=self.layout_policies.for_monitor(desk.0);
            let gap=os::scaled_gap(desk.0,effective.gap_px);
            let width=effective.default_width_percent;
            let l=self.layouts.get_mut(&desk).unwrap();
            l.set_gap(gap);
            l.set_default_width_percent(width);
            for p in l.placements(area){
                let id=p.id.0 as Id;
                let Some(w)=self.managed.get_mut(&id)else{continue};
                if !w.claimed||!w.desktop_current||w.pending_move.is_some()||w.desk!=desk||
                    self.journal.owns(id)!=Some(true)||!on_current(&self.desktops,self.current,id)||
                    !os::visible(id)||os::cloaked(id)!=Some(false)||os::zoomed(id){continue;}
                let r=p.rect;let iconic=os::iconic(id);
                let target=if p.visible&&fits(r,area){Target::Tile(r)}else{Target::Park};
                match target{
                    Target::Park=>{
                        if !w.parked&&iconic{w.recover_minimize=false;w.delivery.reset();continue;}
                        w.unpark_wait=None;
                        if iconic&&w.parked{w.park_observed=true;}
                        match w.delivery.advance(target,iconic,now){
                            Step::Done=>{w.uncertain_geometry=false;}
                            Step::Send=>{
                                let first=!w.parked;
                                if first{
                                    if let Err(e)=self.journal.record_park(id,true){eprintln!("hoek-wm: park journal failed: {e}");failed.push(id);continue;}
                                }
                                // Journal sync can take time; recheck documented
                                // current membership and ownership immediately
                                // before posting the minimize.
                                if self.journal.owns(id)!=Some(true)||!on_current(&self.desktops,self.current,id)||!os::visible(id)||os::cloaked(id)!=Some(false)||os::zoomed(id)||(!w.parked&&os::iconic(id)){
                                    if first&&self.journal.record_park(id,false).is_err(){failed.push(id);}
                                    w.delivery.reset();w.desktop_current=false;
                                    continue;
                                }
                                w.parked=true;w.park_crossed_desktop=false;
                                os::park(id);
                            }
                            Step::GiveUp=>{w.uncertain_geometry=true;failed.push(id);},
                            Step::Wait=>{}
                        }
                    }
                    Target::Tile(rect)=>{
                        if !w.parked&&iconic&&!w.recover_minimize{w.delivery.reset();continue;}
                        // A parked window crossing a native desktop may have
                        // been manually restored/re-minimized. Don't unpark
                        // it on return unless user explicitly requests focus.
                        if w.parked&&w.park_crossed_desktop&&iconic&&!self.focus.as_ref().is_some_and(|f|f.id==id){
                            w.delivery.reset();continue;
                        }
                        let reversing=w.parked&&w.delivery.wanted==Some(Target::Park);
                        let settled=!w.parked||w.park_observed||w.unpark_wait.is_some_and(|t|now>=t);
                        let actual=!reversing&&settled&&!iconic&&os::matches_frame(id,rect);
                        match w.delivery.advance(target,actual,now){
                            Step::Done=>{
                                if w.parked{
                                    if let Err(e)=self.journal.record_park(id,false){eprintln!("hoek-wm: unpark journal failed: {e}");failed.push(id);continue;}
                                }
                                w.unpark_wait=None;w.parked=false;w.park_observed=false;w.park_crossed_desktop=false;
                                w.last_rect=Some(rect);w.uncertain_geometry=false;w.recover_minimize=false;
                            }
                            Step::Send=>{
                                if let Err(e)=self.journal.record_tile(id,rect){eprintln!("hoek-wm: tile journal failed: {e}");failed.push(id);continue;}
                                if self.journal.owns(id)!=Some(true)||!on_current(&self.desktops,self.current,id)||!os::visible(id)||os::cloaked(id)!=Some(false){
                                    w.uncertain_geometry=true;w.delivery.reset();w.desktop_current=false;continue;
                                }
                                if w.parked { w.unpark_wait=Some(now+Duration::from_millis(125)); }
                                if ((w.parked&&(os::iconic(id)||reversing))||(w.recover_minimize&&os::iconic(id)))
                                    &&!os::zoomed(id)&&os::cloaked(id)==Some(false)&&on_current(&self.desktops,self.current,id){
                                    // Own off-camera minimize, or a fresh
                                    // active-owned tile minimize explicitly
                                    // opted out by prevent_minimize.
                                    os::unpark(id);
                                }
                                if !os::iconic(id)&&!os::zoomed(id)&&os::visible(id)&&os::cloaked(id)==Some(false)
                                    &&self.journal.owns(id)==Some(true)&&on_current(&self.desktops,self.current,id){
                                    w.issued_rect=Some(rect);
                                    if os::position(id,rect){w.moved=true;}
                                }
                            }
                            Step::GiveUp=>{w.uncertain_geometry=true;failed.push(id);},
                            Step::Wait=>{}
                        }
                    }
                }
            }
        }
        if !failed.is_empty(){
            for &id in &failed{
                self.detach(id);
                if let Some(w)=self.managed.get_mut(&id){w.floating=true;}
                if self.focus.as_ref().is_some_and(|f|f.id==id){self.focus=None;}
                eprintln!("hoek-wm: cannot safely tile/minimize; leaving window floating");
            }
            self.release_many(&failed);
            super::native::wake_reflow();
        }
        self.deliver_focus();
    }
    pub fn needs_ack(&self)->bool{
        self.pending_switch.is_some()||self.snapshot_retry.is_some_and(|deadline|Instant::now()<deadline)||self.focus.is_some()||
            self.managed.values().any(|w|w.pending_move.is_some()||(w.desktop_current&&w.in_layout&&w.delivery.pending()&&os::work(w.desk.0).is_some()))
    }
    fn deliver_focus(&mut self) {
        let Some(f) = &mut self.focus else { return };
        let now = Instant::now();
        if os::fg() == f.id
            || now.duration_since(f.created) > Duration::from_millis(800)
            || !self
                .managed
                .get(&f.id)
                .is_some_and(|w| w.desktop_current && Some(w.desk.1)==self.current && w.in_layout && !w.suspended && !w.floating)
            || !on_current(&self.desktops,self.current,f.id)
        {
            self.focus = None;
            return;
        }
        if os::iconic(f.id) {
            return;
        }
        match f.delivery.advance(f.id, false, now) {
            Step::Send => if self.journal.owns(f.id)==Some(true)&&on_current(&self.desktops,self.current,f.id)&&os::visible(f.id)&&os::cloaked(f.id)==Some(false){os::activate(f.id);}else{self.focus=None;},
            Step::GiveUp => self.focus = None,
            _ => {}
        }
    }
    fn request_focus(&mut self, desk: Desk, from: Id) {
        self.focus = self
            .layouts
            .get(&desk)
            .and_then(|l| l.focused())
            .map(|id| PendingFocus {
                id: id.0 as Id,
                from,
                created: Instant::now(),
                delivery: Ack::default(),
            });
        self.deliver_focus();
    }
    pub fn action(&mut self, action: &str) {
        if action=="terminal"{self.terminal.open(&self.cfg);return;}
        if action=="launcher"{
            if let Ok(exe)=std::env::current_exe(){
                let mut cmd=Command::new(exe.with_file_name("hoek-launcher.exe"));
                if let Some(p)=&self.config_path{cmd.arg("--config").arg(p);}
                if let Err(e)=cmd.spawn(){eprintln!("hoek-wm: cannot launch hoek-launcher.exe: {e}");}
            }
            return;
        }
        self.refresh_snapshot();
        let Some(current)=self.current else{
            eprintln!("hoek-wm: native desktop unavailable; use Windows Win+Tab");
            return;
        };
        let num=|s:&str|s.parse::<u8>().ok().filter(|n|(1..=9).contains(n));
        if let Some(n)=action.strip_prefix("workspace-").and_then(num){
            // A real native switch, including actual creation requested by
            // this explicit workspace action. No fake visibility transition.
            self.focus=None;
            match self.desktops.switch_slot(n){
                Ok(snapshot)=>{
                    let target=snapshot.ordered.get(n as usize-1).copied();
                    self.apply_snapshot(snapshot);
                    if let Some(target)=target.filter(|&target|Some(target)!=self.current){
                        self.pending_switch=Some((target,Instant::now()+Duration::from_secs(2)));
                    }else{self.pending_switch=None;}
                    self.reconcile(true,true,None);
                }
                Err(e)=>{
                    // A timed-out confirmation is not proof Explorer did not
                    // receive the switch. Pause until re-observed, never emulate.
                    eprintln!("hoek-wm: native desktop switch failed ({e}); use Windows Win+Tab");
                    self.refresh_snapshot();
                    if let Some(target)=self.ordered.get(n as usize-1).copied().filter(|&t|Some(t)!=self.current){
                        self.pending_switch=Some((target,Instant::now()+Duration::from_secs(2)));
                    }
                    super::native::wake_reflow();
                }
            }
            return;
        }
        if self.pending_switch.is_some(){return;}
        let fg=os::fg();
        let Some(mut desk)=self.current_desk(self.monitor) else{return};
        if let Some(w)=self.managed.get(&fg){
            if w.desktop_current&&!w.parked&&w.desk.1==current&&on_current(&self.desktops,self.current,fg){
                self.monitor=w.desk.0;desk=w.desk;
            }
        }
        if let Some(n)=action.strip_prefix("send-to-workspace-").and_then(num){
            if !self.managed.get(&fg).is_some_and(|w|w.desktop_current&&w.in_layout&&!w.parked&&!w.suspended&&w.pending_move.is_none())
                ||self.journal.owns(fg)!=Some(true)||!on_current(&self.desktops,self.current,fg){
                return;
            }
            let target=match self.desktops.ensure_slot(n){
                Ok(id)=>id,
                Err(e)=>{eprintln!("hoek-wm: cannot access native desktop {n}: {e}");return;}
            };
            // Creating a missing real desktop did not switch it. Revalidate
            // selected HWND and exact durable owner immediately before COM.
            if target==current||!on_current(&self.desktops,self.current,fg)||os::fg()!=fg{return;}
            let journal=&self.journal;
            let result=self.desktops.move_to_checked(fg,n,target,||journal.owns(fg)==Some(true)&&os::fg()==fg);
            match result{
                Ok(())=>{
                    if let Some(w)=self.managed.get_mut(&fg){
                        if w.delivery.pending(){w.uncertain_geometry=true;}
                        w.delivery.reset();w.desktop_current=false;
                        w.pending_move=Some((target,Instant::now()+Duration::from_secs(2)));
                    }
                    self.focus=None;
                    // Don't focus the destination or activate a different
                    // desktop. Explorer determines foreground on this one.
                    self.reconcile(true,true,None);
                }
                Err(e)=>{
                    eprintln!("hoek-wm: native move failed: {e}; no artificial workspace move");
                    // Failure may mean an uncertain native acknowledgement;
                    // avoid fighting Explorer until membership is observed.
                    if let Some(w)=self.managed.get_mut(&fg){
                        if w.delivery.pending(){w.uncertain_geometry=true;}
                        w.delivery.reset();w.desktop_current=false;
                        w.pending_move=Some((target,Instant::now()+Duration::from_secs(2)));
                    }
                    self.focus=None;
                    super::native::wake_reflow();
                }
            }
            return;
        }
        if action=="toggle-float"{
            let Some(w)=self.managed.get(&fg)else{return};
            if !w.desktop_current||w.desk.1!=current||!on_current(&self.desktops,self.current,fg){return;}
            if !w.floating{
                self.detach(fg);
                self.managed.get_mut(&fg).unwrap().floating=true;
                self.release_many(&[fg]);
            }else if !w.claimed&&os::eligible(fg)&&on_current(&self.desktops,self.current,fg){
                let Some(p)=os::snapshot(fg)else{return};
                let m=os::mon(fg);let Some(d)=self.current_desk(m)else{return};let pid=os::pid(fg);
                let outer=os::bounds(fg);
                if let Err(e)=self.journal.claim(fg,pid,p){eprintln!("hoek-wm: cannot reclaim float: {e}");return;}
                let w=self.managed.get_mut(&fg).unwrap();
                w.pid=pid;w.original=p;w.original_outer=outer;w.desk=d;w.claimed=true;w.release_blocked=false;w.floating=false;
                w.desktop_current=on_current(&self.desktops,self.current,fg);
                if !w.desktop_current{
                    if self.journal.forget(fg).is_ok(){w.claimed=false;w.floating=true;}else{w.release_blocked=true;}
                    return;
                }
                if self.set_corner(fg){self.include(fg);}
                else{self.managed.get_mut(&fg).unwrap().floating=true;self.release_many(&[fg]);}
            }
            self.reflow();return;
        }
        let dir=|s:&str|match s{
            "left"=>Some(Direction::Left),"right"=>Some(Direction::Right),"up"=>Some(Direction::Up),"down"=>Some(Direction::Down),_=>None,
        };
        let Some((area,bounds))=os::work(desk.0)else{return};
        if !valid_work_area(area,bounds){return;}
        let l=self.layout(desk);
        let mut focus=false;
        if let Some(d)=action.strip_prefix("focus-").and_then(dir){focus=l.focus_direction(d).is_some();}
        else if let Some(d)=action.strip_prefix("move-").and_then(dir){focus=l.move_focused(d);}
        else if let Some(d)=action.strip_prefix("stack-").and_then(dir){focus=l.stack_focused(d);}
        else if action=="unstack"{focus=l.unstack_focused();}
        else if action=="grow"||action=="shrink"{
            let step=(area.width/12).max(1);
            l.resize_focused(if action=="grow"{step}else{-step},area);
        }
        self.reflow();
        if focus{self.request_focus(desk,fg);}
    }

}
impl Drop for Manager {
    fn drop(&mut self) {
        let n = self.shutdown();
        if n > 0 {
            eprintln!("hoek-wm: {n} windows did not acknowledge restoration");
        }
    }
}
