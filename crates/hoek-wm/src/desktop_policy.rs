//! Pure native-desktop ownership decisions. OS visibility is never emulated.
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub enum InactiveRestore { Leave, RestoreGeometry, Defer }

pub fn current_membership(active:Option<u128>, window:Option<(u128,bool)>)->bool {
    matches!((active,window),(Some(active),Some((id,true))) if id==active)
}


#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub struct DesktopObservation {
    pub current:bool,
    pub recover_minimize:bool,
    pub park_crossed_desktop:bool,
    pub uncertain_geometry:bool,
}

#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub struct ObservationTransition {
    pub next:DesktopObservation,
    pub reset_delivery:bool,
}

/// An active native GUID change (including loss of proof) retires the
/// previous current-desktop observation immediately, not only after a
/// reconcile. Rapid D1→D2→D1 can be observed through actions before the
/// debounced reconcile; stale "was_current" must never authorize recovery
/// of a user-minimized window on return. No native mutation or claim release.
pub fn observation_boundary(before:Option<u128>,after:Option<u128>)->bool {
    before!=after||after.is_none()
}
pub fn transition_observation(before:Option<u128>,after:Option<u128>,
    previous:DesktopObservation,parked:bool,delivery_pending:bool)->ObservationTransition {
    if !observation_boundary(before,after){
        return ObservationTransition{next:previous,reset_delivery:false};
    }
    ObservationTransition{
        next:DesktopObservation{
            current:false,recover_minimize:false,
            park_crossed_desktop:previous.park_crossed_desktop||parked,
            uncertain_geometry:previous.uncertain_geometry||delivery_pending,
        },
        reset_delivery:delivery_pending,
    }
}

/// Inactive restore may only issue SetWindowPos(no activate/show/hide) for
/// an already-normal, genuinely OS-cloaked window with verified identity,
/// matching native desktop GUID, and exact last Hoek frame. Unknown or still
/// queued geometry remains in the durable journal for explicit recovery.
pub fn inactive_restore(
    attempted:bool, parked:bool, identity_and_desktop:bool,
    normal_cloaked:bool, owned_frame:Option<bool>, pending:bool, original_outer:bool,
)->InactiveRestore {
    if !attempted && !parked { return InactiveRestore::Leave; }
    if parked || !identity_and_desktop || !normal_cloaked { return InactiveRestore::Defer; }
    match owned_frame {
        Some(true) if original_outer && !pending => InactiveRestore::RestoreGeometry,
        // A mismatch while cloaked may be OS geometry rather than a user
        // drag. Never overwrite it, but retain recovery until verifiable.
        _ => InactiveRestore::Defer,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn only_actual_current_desktop_is_mutated(){
        assert!(current_membership(Some(8),Some((8,true))));
        assert!(!current_membership(Some(8),Some((9,true)))); // pinned/ambiguous
        assert!(!current_membership(Some(8),Some((8,false))));
        assert!(!current_membership(None,Some((8,true))));
        assert!(!current_membership(Some(8),None));
    }
    #[test] fn rapid_return_before_reconcile_retires_stale_current_observation(){
        let previous=DesktopObservation{current:true,recover_minimize:true,
            park_crossed_desktop:false,uncertain_geometry:false};
        // An action can observe D2 and then return to D1 before any window
        // membership pass. The D1 window must no longer be "was_current".
        let away=transition_observation(Some(1),Some(2),previous,false,false);
        let back=transition_observation(Some(2),Some(1),away.next,false,false);
        assert!(!away.next.current&&!away.next.recover_minimize);
        assert!(!back.next.current&&!back.next.recover_minimize);
        assert!(!back.reset_delivery);
    }
    #[test] fn parked_and_pending_claims_are_conservative_across_unknown_or_rapid_transition(){
        let previous=DesktopObservation{current:true,recover_minimize:true,
            park_crossed_desktop:false,uncertain_geometry:false};
        let unknown=transition_observation(Some(1),None,previous,true,true);
        assert!(unknown.reset_delivery);
        assert!(!unknown.next.current&&!unknown.next.recover_minimize);
        assert!(unknown.next.park_crossed_desktop&&unknown.next.uncertain_geometry);
        // Delivery was reset after loss of proof. Retain its uncertainty and
        // park crossing even when the same native GUID becomes known again.
        let back=transition_observation(None,Some(1),unknown.next,true,false);
        assert!(!back.reset_delivery&&!back.next.current&&!back.next.recover_minimize);
        assert!(back.next.park_crossed_desktop&&back.next.uncertain_geometry);
        let unknown_again=transition_observation(None,None,previous,false,true);
        assert!(unknown_again.reset_delivery&&!unknown_again.next.current&&unknown_again.next.uncertain_geometry);
    }
    #[test] fn unchanged_known_guid_preserves_live_observation(){
        let previous=DesktopObservation{current:true,recover_minimize:true,
            park_crossed_desktop:false,uncertain_geometry:false};
        assert_eq!(transition_observation(Some(2),Some(2),previous,true,true),
            ObservationTransition{next:previous,reset_delivery:false});
    }
    #[test] fn restore_only_verified_inactive_normal_geometry(){
        assert_eq!(inactive_restore(true,false,true,true,Some(true),false,true),InactiveRestore::RestoreGeometry);
        assert_eq!(inactive_restore(true,false,true,true,Some(false),false,true),InactiveRestore::Defer);
        assert_eq!(inactive_restore(false,false,false,false,None,false,false),InactiveRestore::Leave);
    }
    #[test] fn do_not_reveal_minimized_or_unverified_windows(){
        assert_eq!(inactive_restore(true,true,true,true,Some(true),false,true),InactiveRestore::Defer);
        assert_eq!(inactive_restore(true,false,true,false,Some(true),false,true),InactiveRestore::Defer);
        assert_eq!(inactive_restore(true,false,false,true,Some(true),false,true),InactiveRestore::Defer);
        assert_eq!(inactive_restore(true,false,true,true,None,false,true),InactiveRestore::Defer);
        assert_eq!(inactive_restore(true,false,true,true,Some(true),true,true),InactiveRestore::Defer);
        assert_eq!(inactive_restore(true,false,true,true,Some(true),false,false),InactiveRestore::Defer);
    }
}
