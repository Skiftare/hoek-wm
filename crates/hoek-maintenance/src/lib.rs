//! First maintenance-aware generation: **read-only legacy preflight**, not
//! a runtime lease or installer transaction. No file/journal creation, state
//! clearing, launch, installer or recovery mutations are present in this crate.
//! A future coordinated generation must hold a unified account-wide reservation
//! and establish install identity, process/session and transaction evidence.
//!
//! Today only a positively validated absence of maintenance artifacts allows
//! the legacy activation/recovery path. Even a structurally valid Idle record
//! is not accepted: its actual registered install key is not independently
//! resolved yet. Corrupt, busy, foreign or incomplete state is blocking.
//! This is an observation at preflight, not a TOCTOU-proof lifetime lease.

#[allow(dead_code)]
mod maintenance_policy;
#[allow(dead_code, unused_imports)]
mod record;
#[cfg(windows)]
mod native;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Observed {
    CleanAbsent,
    OwnerBusy,
    StateBusy,
    Incomplete,
    Unrecognized,
    Initialized(&'static str),
}

fn permit(observed: Observed)->Result<(), &'static str>{
    match observed {
        Observed::CleanAbsent=>Ok(()),
        Observed::OwnerBusy=>Err("a maintenance owner holds the per-user sentinel"),
        Observed::StateBusy=>Err("the per-user maintenance state lock is busy"),
        Observed::Incomplete=>Err("maintenance artifacts are incomplete or changed during inspection"),
        Observed::Unrecognized=>Err("unknown maintenance artifacts are present"),
        Observed::Initialized(_)=>Err("an initialized maintenance record exists; exact installed identity and full coordinator are not integrated"),
    }
}

fn describe(observed: Observed, action: &str)->Result<(),String>{
    permit(observed).map_err(|why|{
        let state=match observed{Observed::Initialized(state)=>format!(" Recorded phase: {state}."),_=>String::new()};
        format!("Hoek {action} blocked: {why}.{state} No new Hoek native mutation was authorized. Preserve the maintenance files; retry only after the owner has exited and a reviewed recovery path proves the state. Do not remove the marker to bypass this check.")
    })
}

#[cfg(windows)]
fn check(action:&str)->Result<(),String>{
    let state=native::observe().map_err(|e|format!(
        "Hoek {action} blocked: maintenance state/profile could not be independently validated ({e:?}). No new Hoek native mutation was authorized. Preserve the maintenance files; retry using a normal unelevated interactive Windows account and a reviewed recovery path. Do not remove the marker to bypass this check."
    ))?;
    describe(state,action)
}
#[cfg(not(windows))]
fn check(_: &str)->Result<(),String>{Err("Hoek maintenance preflight requires Windows 10 or 11.".into())}

/// Must precede creation/registration of controller, hook, AppBar, wallpaper,
/// taskbar or managed windows. This first source-only phase merely denies
/// startup on any observed maintenance state; never claim an acquired lease.
pub fn check_activation()->Result<(),String>{check("activation")}

/// Explicit emergency recovery may mutate previously owned window/shell state;
/// deny it while an owner is live or any maintenance record is unverified.
/// Normal deactivation of an already running verified instance is a separate
/// path: do not prevent it from unwinding its own previously owned state.
pub fn check_recovery()->Result<(),String>{check("emergency recovery")}

#[cfg(test)]
mod tests{
    use super::*;
    #[test] fn only_positive_clean_absence_is_allowed(){
        assert_eq!(permit(Observed::CleanAbsent),Ok(()));
        for state in [Observed::OwnerBusy,Observed::StateBusy,Observed::Incomplete,
            Observed::Unrecognized,Observed::Initialized("Idle"),
            Observed::Initialized("Runtime"),Observed::Initialized("Preparing"),
            Observed::Initialized("RecoveryPending"),Observed::Initialized("Executing")] {
            assert!(permit(state).is_err());
        }
    }
    #[test] fn phase_and_no_bypass_diagnostic(){
        let text=describe(Observed::Initialized("Idle"),"activation").unwrap_err();
        assert!(text.contains("Idle")&&text.contains("exact installed identity")&&text.contains("Do not remove"));
        let text=describe(Observed::OwnerBusy,"emergency recovery").unwrap_err();
        assert!(text.contains("owner")&&text.contains("recovery"));
    }
}
