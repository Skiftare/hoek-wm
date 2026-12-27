//! Test-only future read-only publication facade. Owner-thread only: no
//! socket, pipe, timers, background worker, native mutation or transport.
//! Capture at most once per explicit request. A failed/incomplete read must
//! not recycle a prior geometry as if it were the current desktop.
//! The future authenticated local endpoint must call this on the manager
//! thread, not from its IO thread, and must not cache an old Arc across an
//! explicit invalidation. Already returned immutable snapshots retain their
//! old revision; they are never rewritten.

use super::{ManagerReadout,SnapshotIds,Unavailable};
use hoek_core::{protocol_model as pm, overview_model as om, read_only_ipc as ipc};
use std::sync::Arc;

/// Trusted owner-thread health and settings context, not client requests.
/// Unsupported means independently established lack of native backend.
#[derive(Clone,Debug)]
pub(crate) struct PublicationContext {
    pub phase:pm::Phase,
    pub input_available:bool,
    pub maintenance:bool,
    pub recovery_pending:bool,
    pub backend_unsupported:bool,
    pub settings:pm::SettingsMetadata,
}
impl PublicationContext {
    fn observable(&self)->bool{
        self.phase==pm::Phase::Active&&self.input_available&&!self.maintenance&&
            !self.recovery_pending&&!self.backend_unsupported
    }
    fn unavailable_data(&self)->pm::SnapshotData{
        pm::SnapshotData{
            phase:self.phase,
            desktops:pm::DesktopCatalog{
                availability:if self.backend_unsupported{pm::Availability::Unsupported}else{pm::Availability::Unknown},
                ordered:Vec::new(),active:None,
            },
            monitors:Vec::new(),active_monitor:None,
            input_available:false,maintenance:self.maintenance,
            recovery_pending:self.recovery_pending,settings:self.settings.clone(),
        }
    }
    fn observed_data(&self,readout:&ManagerReadout)->pm::SnapshotData{
        pm::SnapshotData{
            phase:self.phase,desktops:readout.catalog.clone(),monitors:readout.monitors.clone(),
            active_monitor:readout.active_monitor,input_available:self.input_available,
            maintenance:self.maintenance,recovery_pending:self.recovery_pending,
            settings:self.settings.clone(),
        }
    }
}

#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub(crate) enum ReadIssue{
    ContextUnavailable,
    Observation(Unavailable),
    ProjectionRejected,
}
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub(crate) enum PublishError{
    Protocol(pm::ProtocolError),
    Dispatch(ipc::DispatchError),
    CounterExhausted,
    InconsistentPublication,
}
impl From<pm::ProtocolError> for PublishError{
    fn from(e:pm::ProtocolError)->Self{Self::Protocol(e)}
}
impl From<ipc::DispatchError> for PublishError{
    fn from(e:ipc::DispatchError)->Self{Self::Dispatch(e)}
}

/// A single immutable dispatchable view and internal coarse status.
pub(crate) struct PublishedRead{
    pub state:Arc<ipc::ReadOnlyState>,
    pub issue:Option<ReadIssue>,
    pub changed:bool,
}

/// Compare only redacted observation content, not the proposed next stamp.
/// No raw identities or native geometry reads enter the publisher.
fn same_geometry(left:Option<&om::Snapshot>,right:Option<&om::Snapshot>)->bool{
    match(left,right){
        (None,None)=>true,
        (Some(a),Some(b))=>a.instance==b.instance&&a.monitors==b.monitors&&a.desktops==b.desktops&&
            a.active==b.active&&a.focus==b.focus,
        _=>false,
    }
}
fn same_readout(left:Option<&ManagerReadout>,right:Option<&ManagerReadout>)->bool{
    match(left,right){
        (None,None)=>true,
        (Some(a),Some(b))=>a.catalog==b.catalog&&a.monitors==b.monitors&&
            a.active_monitor==b.active_monitor&&a.overview_issue==b.overview_issue&&
            same_geometry(a.overview.as_ref(),b.overview.as_ref()),
        _=>false,
    }
}

pub(crate) struct SnapshotPublisher{
    publisher:pm::Publisher,
    ids:SnapshotIds,
    cached:Arc<ipc::ReadOnlyState>,
    last_readout:Option<ManagerReadout>,
    issue:Option<ReadIssue>,
    context_dirty:bool,
}
impl SnapshotPublisher{
    /// Initial revision reports only known health/settings, no invented
    /// catalog or geometry. First explicit request performs the real capture.
    pub(crate) fn new(instance:pm::InstanceId,context:&PublicationContext)->Result<Self,PublishError>{
        let publisher=pm::Publisher::new(instance,context.unavailable_data())?;
        let cached=Arc::new(ipc::ReadOnlyState::new(publisher.current(),None)?);
        Ok(Self{publisher,ids:SnapshotIds::new(instance),cached,last_readout:None,
            issue:Some(ReadIssue::ContextUnavailable),context_dirty:false})
    }

    /// Owner observed a topology/identity generation change. Retire monitor
    /// IDs, keep monotonic allocator, invalidate queued context on the next
    /// explicit request. Do not query native geometry here.
    pub(crate) fn invalidate_topology(&mut self){
        self.ids.invalidate_topology();
        self.context_dirty=true;
    }
    /// Owner observed a camera/layout/session context change. Relevant
    /// commands issued for an older context cannot carry over.
    pub(crate) fn invalidate_context(&mut self){
        self.context_dirty=true;
    }

    /// A future owner-thread dispatcher calls this once for each explicit
    /// status/overview request requiring fresh state. If already known unsafe,
    /// call the capture callback zero times. Otherwise invoke FnOnce exactly
    /// once. Stage ID assignment; commit only together with a new revision.
    /// Identical freshly *re-observed* content may reuse the immutable prior
    /// revision; a failed/unsafe observation cannot reuse a prior overview.
    pub(crate) fn capture_once<F>(&mut self,context:&PublicationContext,capture:F)
        ->Result<PublishedRead,PublishError>
        where F:FnOnce(&mut SnapshotIds,u64)->Result<ManagerReadout,Unavailable>
    {
        let old=self.publisher.current();
        let wanted=old.revision().checked_add(1).ok_or(PublishError::CounterExhausted)?;
        let mut candidate_ids=self.ids.clone();
        let (mut readout,mut issue)=if !context.observable(){
            (None,Some(ReadIssue::ContextUnavailable))
        }else{
            match capture(&mut candidate_ids,wanted){
                Ok(r) if r.instance==old.instance()&&r.revision==wanted&&
                    candidate_ids.instance==old.instance()&&candidate_ids.last_revision==wanted&&
                    r.catalog.availability==pm::Availability::Verified=>{
                    let issue=r.overview_issue.map(ReadIssue::Observation);
                    if r.overview.is_none()&&issue.is_none(){
                        (Some(r),Some(ReadIssue::ProjectionRejected))
                    }else{(Some(r),issue)}
                }
                Ok(_)=>(None,Some(ReadIssue::ProjectionRejected)),
                Err(e)=>(None,Some(ReadIssue::Observation(e))),
            }
        };
        let data=match &readout{
            Some(r)=>context.observed_data(r),
            None=>context.unavailable_data(),
        };

        // A wrong context/settings generation is an explicit error, never a
        // reply containing the last available geometry.
        data.validate()?;
        let geometry_changed=!same_readout(self.last_readout.as_ref(),readout.as_ref());
        let issue_changed=self.issue!=issue;
        if !self.context_dirty&&!geometry_changed&&!issue_changed&&old.data()==&data{
            // The one callback has just confirmed equivalent content (or
            // confirmed unavailable again). Discard speculative next IDs;
            // current published stamp remains authoritative.
            return Ok(PublishedRead{state:Arc::clone(&self.cached),issue:self.issue,changed:false});
        }
        let change=if self.context_dirty||geometry_changed||issue_changed{
            pm::ContextChange::Invalidate
        }else{pm::ContextChange::Detect};
        let Some(status)=self.publisher.publish(data,change)? else{
            // Only the explicit identical-content path can reuse a stamp.
            return Err(PublishError::InconsistentPublication);
        };
        if status.revision()!=wanted||status.instance()!=old.instance(){
            // Defensive guard; Publisher itself is monotonic. Do not expose
            // a previously cached state if the expected stamp is violated.
            self.context_dirty=true;
            return Err(PublishError::InconsistentPublication);
        }

        // A declared incomplete observation can never attach geometry,
        // even if a buggy source also includes an otherwise valid page.
        let overview=if issue.is_none(){
            readout.as_ref().and_then(|r|r.overview_for(&status)).map(Arc::new)
        }else{None};
        let coherent=ipc::ReadOnlyState::new(Arc::clone(&status),overview);
        let state=match coherent{
            Ok(s)=>s,
            Err(_)=>{
                // Status passed Publisher validation. Core independently
                // rejected the geometry: report unavailable for this exact
                // revision, not a partial/stale page. Force fresh projection
                // on another request rather than memoizing a broken one.
                issue=Some(ReadIssue::ProjectionRejected);
                readout=None;
                ipc::ReadOnlyState::new(Arc::clone(&status),None)?
            }
        };
        if readout.as_ref().is_some_and(|r|r.overview.is_some())&&!state.overview_available(){
            // Conflicting/inconsistent source metadata; do not cache it as
            // a successfully verified overview on a future identical read.
            issue=Some(ReadIssue::ProjectionRejected);
            readout=None;
        }

        // Commit assigned IDs if a valid status readout was published. Even
        // a rejected geometry can have published genuine status IDs; preserve
        // those candidate assignments to avoid accidental reuse on retry.
        // If capture failed before any status readout, candidate may have
        // been incomplete and its IDs were never published.
        if status.data().desktops.availability==pm::Availability::Verified{
            self.ids=candidate_ids;
        }
        self.cached=Arc::new(state);
        self.last_readout=readout;
        self.issue=issue;
        self.context_dirty=false;
        Ok(PublishedRead{state:Arc::clone(&self.cached),issue,changed:true})
    }

    /// Future Windows owner-thread hook; still test-only and no endpoint.
    #[cfg(windows)]
    pub(crate) fn capture_manager(&mut self,context:&PublicationContext,manager:&super::super::Manager)
        ->Result<PublishedRead,PublishError>{
        self.capture_once(context,|ids,revision|manager.read_only_geometry(ids,revision))
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    use super::super::{Observation,NativeMonitor,TileObservation,WindowIdentity};
    use hoek_core::Rect;
    use std::cell::Cell;

    fn instance()->pm::InstanceId{pm::InstanceId::new(41).unwrap()}
    fn theme()->pm::ThemeId{pm::ThemeId::new("hoek.default").unwrap()}
    fn context()->PublicationContext{
        PublicationContext{phase:pm::Phase::Active,input_available:true,maintenance:false,
            recovery_pending:false,backend_unsupported:false,
            settings:pm::SettingsMetadata{revision:1,current_theme:theme(),available_themes:vec![theme()]}}
    }
    fn rect(x:i32,y:i32,width:i32,height:i32)->Rect{Rect{x,y,width,height}}
    fn observation()->Observation{
        let window=WindowIdentity{raw:0x10000,claim:0x20000};
        Observation{ordered:vec![0x30000],active:0x30000,
            monitors:vec![NativeMonitor{raw:0x40000,bounds:rect(-100,0,100,100),
                work:rect(-100,0,100,95),primary:true,dpi:96}],
            tiles:vec![TileObservation{owner:window,desktop:0x30000,monitor:0x40000,
                frame:Some(rect(-90,2,70,80)),focus_eligible:true}],
            active_monitor:Some(0x40000),focused:Some(window),pending_geometry:false}
    }
    #[test] fn one_capture_per_request_and_identical_content_reuses_stamp(){
        let mut p=SnapshotPublisher::new(instance(),&context()).unwrap();
        let calls=Cell::new(0);
        let mut capture=|ids:&mut SnapshotIds,rev|{calls.set(calls.get()+1);ids.project(rev,observation())};
        let a=p.capture_once(&context(),&mut capture).unwrap();
        assert_eq!(calls.get(),1);assert!(a.changed);
        assert!(a.state.overview_available());assert_eq!(a.state.revision(),2);
        let epoch=p.publisher.current().context().epoch();
        let b=p.capture_once(&context(),&mut capture).unwrap();
        assert_eq!(calls.get(),2);assert!(!b.changed);
        assert_eq!(b.state.revision(),2);assert!(Arc::ptr_eq(&a.state,&b.state));
        assert_eq!(p.publisher.current().context().epoch(),epoch);
        assert_eq!(p.ids.last_revision,2);
    }
    #[test] fn geometry_only_change_advances_revision_and_epoch(){
        let mut p=SnapshotPublisher::new(instance(),&context()).unwrap();
        let a=p.capture_once(&context(),|ids,rev|ids.project(rev,observation())).unwrap();
        let epoch=p.publisher.current().context().epoch();
        let b=p.capture_once(&context(),|ids,rev|{
            let mut o=observation();o.tiles[0].frame=Some(rect(-80,2,66,80));ids.project(rev,o)
        }).unwrap();
        assert!(b.changed);assert!(b.state.overview_available());
        assert_eq!(b.state.revision(),a.state.revision()+1);
        assert!(p.publisher.current().context().epoch()>epoch);
    }
    #[test] fn failed_capture_never_serves_cached_geometry(){
        let mut p=SnapshotPublisher::new(instance(),&context()).unwrap();
        let old=p.capture_once(&context(),|ids,rev|ids.project(rev,observation())).unwrap();
        let failed=p.capture_once(&context(),|_,_|Err(Unavailable::ChangedDuringRead)).unwrap();
        assert!(failed.changed);assert!(!failed.state.overview_available());
        assert_eq!(failed.issue,Some(ReadIssue::Observation(Unavailable::ChangedDuringRead)));
        assert_eq!(failed.state.revision(),old.state.revision()+1);
        let status=p.publisher.current();
        assert_eq!(status.data().desktops.availability,pm::Availability::Unknown);
        assert!(status.data().desktops.ordered.is_empty()&&status.data().monitors.is_empty());
        assert!(!status.data().input_available&&status.data().active_monitor.is_none());
        let again=p.capture_once(&context(),|_,_|Err(Unavailable::ChangedDuringRead)).unwrap();
        assert!(!again.changed&&!again.state.overview_available());
        assert_eq!(again.state.revision(),failed.state.revision());
    }
    #[test] fn known_parked_tile_gives_status_only_without_fabrication(){
        let mut p=SnapshotPublisher::new(instance(),&context()).unwrap();
        let read=p.capture_once(&context(),|ids,rev|{
            let mut o=observation();o.tiles[0].frame=None;o.tiles[0].focus_eligible=false;o.focused=None;
            ids.project(rev,o)
        }).unwrap();
        assert!(!read.state.overview_available());
        assert_eq!(read.issue,Some(ReadIssue::Observation(Unavailable::FrameUnverified)));
        let snapshot=p.publisher.current();
        assert_eq!(snapshot.data().desktops.availability,pm::Availability::Verified);
        assert_eq!(snapshot.data().monitors[0].managed_count,1);
        assert_eq!(snapshot.data().focused(),None);
    }
    #[test] fn unsafe_context_skips_capture_for_each_case(){
        let mut p=SnapshotPublisher::new(instance(),&context()).unwrap();
        for unsafe_ctx in [
            PublicationContext{phase:pm::Phase::Inactive,..context()},
            PublicationContext{input_available:false,..context()},
            PublicationContext{maintenance:true,..context()},
            PublicationContext{recovery_pending:true,..context()},
            PublicationContext{backend_unsupported:true,..context()},
        ]{
            let read=p.capture_once(&unsafe_ctx,|_,_|panic!("unsafe context must not capture")).unwrap();
            assert!(!read.state.overview_available());
            assert_eq!(read.issue,Some(ReadIssue::ContextUnavailable));
            let status=p.publisher.current();
            assert!(!status.data().input_available&&status.data().monitors.is_empty());
            assert_eq!(status.data().desktops.availability,
                if unsafe_ctx.backend_unsupported{pm::Availability::Unsupported}else{pm::Availability::Unknown});
        }
    }
    #[test] fn topology_invalidation_retires_monitor_id_and_advances_epoch(){
        let mut p=SnapshotPublisher::new(instance(),&context()).unwrap();
        let a=p.capture_once(&context(),|ids,rev|ids.project(rev,observation())).unwrap();
        let old=p.publisher.current();let monitor=old.data().monitors[0].id;
        let desktop=old.data().desktops.active;let focus=old.data().focused();
        p.invalidate_topology();
        let b=p.capture_once(&context(),|ids,rev|ids.project(rev,observation())).unwrap();
        let new=p.publisher.current();
        assert_eq!(b.state.revision(),a.state.revision()+1);
        assert_ne!(new.data().monitors[0].id,monitor);
        assert_eq!(new.data().desktops.active,desktop);
        assert_eq!(new.data().focused(),focus);
        assert!(new.context().epoch()>old.context().epoch());
    }
    #[test] fn context_invalidation_identical_data_advances_stamp_without_new_ids(){
        let mut p=SnapshotPublisher::new(instance(),&context()).unwrap();
        let a=p.capture_once(&context(),|ids,rev|ids.project(rev,observation())).unwrap();
        let old=p.publisher.current();
        p.invalidate_context();
        let b=p.capture_once(&context(),|ids,rev|ids.project(rev,observation())).unwrap();
        let new=p.publisher.current();
        assert_eq!(b.state.revision(),a.state.revision()+1);
        assert_eq!(new.data(),old.data());
        assert!(new.context().epoch()>old.context().epoch());
    }
    #[test] fn wrong_stamp_does_not_commit_speculative_ids(){
        let mut p=SnapshotPublisher::new(instance(),&context()).unwrap();
        let read=p.capture_once(&context(),|ids,rev|{
            let mut r=ids.project(rev,observation())?;r.revision=rev-1;Ok(r)
        }).unwrap();
        assert_eq!(read.issue,Some(ReadIssue::ProjectionRejected));
        assert!(!read.state.overview_available());
        assert!(p.ids.windows.is_empty());
        assert_eq!(p.publisher.current().data().desktops.availability,pm::Availability::Unknown);
    }
    #[test] fn core_inconsistent_geometry_downgrades_to_status_and_fresh_retry(){
        let mut p=SnapshotPublisher::new(instance(),&context()).unwrap();
        let read=p.capture_once(&context(),|ids,rev|{
            let mut r=ids.project(rev,observation())?;
            // Valid rectangle model but inconsistent actual status count.
            r.overview.as_mut().unwrap().desktops[0].tiles.clear();
            r.overview.as_mut().unwrap().focus=None;
            Ok(r)
        }).unwrap();
        assert_eq!(read.issue,Some(ReadIssue::ProjectionRejected));
        assert!(!read.state.overview_available());
        let focus=p.publisher.current().data().focused();
        assert!(focus.is_some());
        let fixed=p.capture_once(&context(),|ids,rev|ids.project(rev,observation())).unwrap();
        assert!(fixed.state.overview_available()&&fixed.changed);
        assert_eq!(p.publisher.current().data().focused(),focus);
    }
    #[test] fn declared_incomplete_page_never_published_even_if_present(){
        let mut p=SnapshotPublisher::new(instance(),&context()).unwrap();
        let reply=p.capture_once(&context(),|ids,rev|{
            let mut r=ids.project(rev,observation())?;
            r.overview_issue=Some(Unavailable::FrameUnverified);
            Ok(r)
        }).unwrap();
        assert!(!reply.state.overview_available());
        assert_eq!(reply.issue,Some(ReadIssue::ProjectionRejected));
        assert_eq!(p.publisher.current().data().monitors[0].managed_count,1);
    }
    #[test] fn invalid_settings_reply_is_error_and_corrected_request_retries(){
        let mut p=SnapshotPublisher::new(instance(),&context()).unwrap();
        p.capture_once(&context(),|ids,rev|ids.project(rev,observation())).unwrap();
        let revision=p.publisher.current().revision();
        let mut invalid=context();invalid.settings.revision=0;
        assert!(matches!(p.capture_once(&invalid,|ids,rev|ids.project(rev,observation())),
            Err(PublishError::Protocol(pm::ProtocolError::InvalidSettings))));
        assert_eq!(p.publisher.current().revision(),revision);
        let corrected=p.capture_once(&context(),|ids,rev|ids.project(rev,observation())).unwrap();
        assert!(corrected.state.overview_available());
    }
}
