//! Pure native-desktop ownership decisions. OS visibility is never emulated.
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub enum InactiveRestore { Leave, RestoreGeometry, Defer }

pub fn current_membership(active:Option<u128>, window:Option<(u128,bool)>)->bool {
    matches!((active,window),(Some(active),Some((id,true))) if id==active)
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
