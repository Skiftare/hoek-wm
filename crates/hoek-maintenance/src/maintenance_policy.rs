//! Future 0.3.x maintenance interlock: pure authorization policy only.
//!
//! NOT a lock, journal format, installer custom action, or security boundary.
//! Every transition must run under an independently validated, atomically
//! acquired per-user durable transaction lock; the caller must commit the new
//! record before releasing that lock or performing any permitted mutation.
//! Evidence below is produced by trusted OS probes, not a CLI flag or MSI
//! public property. In particular, prove *all* same-user sessions, the exact
//! install directory and product context, process creation identity, journal
//! absence, and live MSI/coordinator state. Unknown != clear. This module
//! deliberately never closes processes, deletes journals or starts software.
//! A future serializer must reject corrupt/unknown records as Invalid, not Idle.

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Id(pub [u8; 16]);
impl Id {
    fn valid(self) -> bool { self.0 != [0; 16] }
}

/// Opaque stable key from a verified effective user SID, canonical local
/// directory, and registered product family. Caller must independently reject
/// reparse, network, redirected, unowned and conflicting paths.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct InstallKey {
    pub user: Id,
    pub directory: [u8; 32],
    pub family: Id,
}
impl InstallKey {
    fn valid(self) -> bool {
        self.user.valid() && self.directory != [0; 32] && self.family.valid()
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct Version { pub major: u8, pub minor: u8, pub build: u16 }

/// Product identity plus exact reviewed payload manifest digest. A product
/// with different bytes at the same numeric version is not a repair.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Release {
    pub product: Id,
    pub version: Version,
    pub payload_sha256: [u8; 32],
}
impl Release {
    fn valid(self) -> bool { self.product.valid() && self.payload_sha256 != [0; 32] }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ProcessIdentity {
    pub pid: u32,
    pub session: u32,
    pub creation_100ns: u64,
}
impl ProcessIdentity {
    fn valid(self) -> bool { self.pid != 0 && self.session != 0 && self.creation_100ns != 0 }
    /// Validate independent kernel process/session evidence against the
    /// session of its actual token. Not image authentication or a lease.
    pub(crate) fn matches_token_session(self, token_session:u32) -> bool {
        self.valid() && self.session==token_session
    }
}

/// Nonzero operation identifier is correlation, not an authorization secret.
/// The adapter separately verifies exact owner image, SID/session, process
/// creation identity and live handle. No timestamp-based lease expiration.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Lease { pub id: Id, pub owner: ProcessIdentity }
impl Lease {
    fn valid(self) -> bool { self.id.valid() && self.owner.valid() }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Plan {
    pub key: InstallKey,
    pub old: Option<Release>,
    pub new: Option<Release>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Operation { Install, Upgrade, Repair, Uninstall }
impl Plan {
    pub fn operation(self) -> Result<Operation, Block> {
        if !self.key.valid() || self.old.is_some_and(|r| !r.valid())
            || self.new.is_some_and(|r| !r.valid()) {
            return Err(Block::InvalidRecord);
        }
        match (self.old, self.new) {
            (None, Some(_)) => Ok(Operation::Install),
            (Some(_), None) => Ok(Operation::Uninstall),
            (Some(a), Some(b)) if a == b => Ok(Operation::Repair),
            (Some(a), Some(b)) if b.version > a.version && b.product != a.product =>
                Ok(Operation::Upgrade),
            _ => Err(Block::InvalidPlan),
        }
    }
    fn outer_product(self) -> Option<Id> { self.new.or(self.old).map(|r| r.product) }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Phase { Preparing, Prepared, Executing }

/// Persist this state, per verified SID (NOT per session). Idle is a
/// positively recognized clean record/initial state, not the result of a failed
/// read. A marker surviving a crash is not automatically discarded.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Gate {
    Idle,
    Runtime { key: InstallKey, release: Release, lease: Lease },
    RecoveryPending { key: InstallKey, release: Release },
    Maintenance { plan: Plan, lease: Lease, phase: Phase },
    Invalid,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RuntimeProof {
    /// All relevant same-user sessions inspected, no owned executable remains.
    Clear,
    /// Exactly the prospective runtime owner (already started but has not
    /// acquired its reservation or mutated windows); no other same-user
    /// Hoek executable. A live candidate is NOT evidence of a clear runtime.
    StarterOnly(Lease),
    /// All observed runtime components belong to the exact install.
    /// This is not clearance to service files.
    SameInstallPresent,
    /// Other install, inaccessible session, unknown component or scan failure.
    Unverified,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum JournalProof { Clear, Pending, Unverified }
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TransactionProof {
    Clear,
    /// OS-verified transaction bound to this exact operation and coordinator
    /// process instance. A caller-provided operation ID is not evidence.
    Owned(Lease),
    Unverified,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InstallProof {
    /// Positively verified absence of this registered product/owned payload,
    /// including conflicting package generation, not a failed query.
    Absent,
    /// Independently checked registration, context, path and payload bytes.
    Exact(Release),
    /// Partial payload state independently bound to this coordinator and
    /// transaction. Not sufficient for startup or interlock release.
    InTransaction(Lease),
    Unverified,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CoordinatorProof {
    /// Trusted adapter verifies the requesting outer process is this lease owner.
    Live(Lease),
    /// Trusted adapter positively proves the exact former owner no longer exists.
    Exited(Lease),
    Unverified,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PreservationProof {
    /// Exact profile/recovery data, trust configuration, shortcut ownership
    /// and autostart state validated against captured baseline and outcome.
    Verified,
    Unverified,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Evidence {
    pub key: InstallKey,
    pub runtime: RuntimeProof,
    pub journals: JournalProof,
    pub transaction: TransactionProof,
    pub installed: InstallProof,
    pub coordinator: CoordinatorProof,
    pub preservation: PreservationProof,
}

/// Explicit user approval must be checked by the adapter. A command line,
/// public MSI property or remote manifest cannot construct trusted consent.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Consent { Explicit, Missing }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Outcome { Committed, RolledBack, CancelledBeforeExecution }

/// Entry/asset roles are from independently verified executing MSI identity,
/// not UPGRADINGPRODUCTCODE or a public property used as the sole proof.
/// The old nested uninstall cannot acquire or release a maintenance lease.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MsiStep {
    OuterEntry(Id),
    NestedOldEntry(Id),
    OuterAssets(Id),
    NestedOldAssets(Id),
    OuterRollback(Id),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Block {
    InvalidRecord,
    InvalidPlan,
    IdentityMismatch,
    ApprovalRequired,
    RuntimeAlreadyReserved,
    RuntimeStillPresent,
    RuntimeUnverified,
    RecoveryPending,
    RecoveryUnverified,
    MaintenanceHeld,
    TransactionNotClear,
    TransactionNotOwned,
    InstallUnverified,
    OwnerUnverified,
    IncorrectPhase,
    WrongMsiRole,
    PreservationUnverified,
}

fn consent(value: Consent) -> Result<(), Block> {
    if value == Consent::Explicit { Ok(()) } else { Err(Block::ApprovalRequired) }
}
fn checked_key(key: InstallKey, ev: Evidence) -> Result<(), Block> {
    if !key.valid() || !ev.key.valid() { return Err(Block::InvalidRecord); }
    if ev.key != key { return Err(Block::IdentityMismatch); }
    Ok(())
}
fn expected_install(ev: Evidence, expected: Option<Release>) -> Result<(), Block> {
    match (ev.installed, expected) {
        (InstallProof::Absent, None) => Ok(()),
        (InstallProof::Exact(a), Some(b)) if a == b && a.valid() => Ok(()),
        _ => Err(Block::InstallUnverified),
    }
}
fn runtime_clear(ev: Evidence) -> Result<(), Block> {
    match ev.runtime {
        RuntimeProof::Clear => Ok(()),
        RuntimeProof::StarterOnly(_) | RuntimeProof::SameInstallPresent => Err(Block::RuntimeStillPresent),
        RuntimeProof::Unverified => Err(Block::RuntimeUnverified),
    }
}
fn journal_clear(ev: Evidence) -> Result<(), Block> {
    match ev.journals {
        JournalProof::Clear => Ok(()),
        JournalProof::Pending => Err(Block::RecoveryPending),
        JournalProof::Unverified => Err(Block::RecoveryUnverified),
    }
}
fn transaction_clear(ev: Evidence) -> Result<(), Block> {
    if ev.transaction == TransactionProof::Clear { Ok(()) }
    else { Err(Block::TransactionNotClear) }
}
fn owner_live(lease: Lease, ev: Evidence) -> Result<(), Block> {
    if lease.valid() && ev.coordinator == CoordinatorProof::Live(lease) { Ok(()) }
    else { Err(Block::OwnerUnverified) }
}
fn clean_before_servicing(plan: Plan, ev: Evidence) -> Result<(), Block> {
    checked_key(plan.key, ev)?;
    expected_install(ev, plan.old)?;
    runtime_clear(ev)?;
    journal_clear(ev)?;
    transaction_clear(ev)?;
    // Baseline must already have been captured and independently checked.
    if ev.preservation != PreservationProof::Verified {
        return Err(Block::PreservationUnverified);
    }
    Ok(())
}

impl Gate {
    /// Read-only status/explicit recovery tooling may inspect any record.
    /// A mutation route must instead use a successful transition below.
    pub fn validate(self) -> Result<(), Block> {
        match self {
            Gate::Idle => Ok(()),
            Gate::Invalid => Err(Block::InvalidRecord),
            Gate::Runtime { key, release, lease } if
                key.valid() && release.valid() && lease.valid() => Ok(()),
            Gate::RecoveryPending { key, release } if key.valid() && release.valid() => Ok(()),
            Gate::Maintenance { plan, lease, .. } if lease.valid() =>
                plan.operation().map(|_| ()),
            _ => Err(Block::InvalidRecord),
        }
    }

    /// Called by any activation/start route before its first window/shell/input
    /// mutation. This variant conservatively admits one runtime across the
    /// whole account; sharing a runtime with verified child components uses
    /// admit_runtime_component instead. Persist reservation BEFORE startup.
    pub fn reserve_runtime(self, key: InstallKey, release: Release, lease: Lease,
                           ev: Evidence) -> Result<Self, Block> {
        self.validate()?;
        match self {
            Self::Idle => {},
            Self::Runtime { .. } => return Err(Block::RuntimeAlreadyReserved),
            Self::RecoveryPending { .. } => return Err(Block::RecoveryPending),
            Self::Maintenance { .. } => return Err(Block::MaintenanceHeld),
            Self::Invalid => return Err(Block::InvalidRecord),
        }
        checked_key(key, ev)?;
        if !release.valid() { return Err(Block::InvalidRecord); }
        owner_live(lease, ev)?;
        expected_install(ev, Some(release))?;
        match ev.runtime {
            RuntimeProof::StarterOnly(candidate) if candidate == lease => {},
            RuntimeProof::Unverified | RuntimeProof::Clear => return Err(Block::RuntimeUnverified),
            _ => return Err(Block::RuntimeStillPresent),
        }
        journal_clear(ev)?;
        transaction_clear(ev)?;
        Ok(Self::Runtime { key, release, lease })
    }

    /// Same-install child admission only after adapter has independently
    /// proved parent/child relationship to the live runtime owner under lock.
    /// A normal runtime may own recovery records while it is active.
    pub fn admit_runtime_component(self, key: InstallKey, expected: Lease,
                                  ev: Evidence) -> Result<(), Block> {
        self.validate()?;
        let (actual_key, release, lease)=match self {
            Self::Runtime { key, release, lease } => (key, release, lease),
            Self::Maintenance { .. } => return Err(Block::MaintenanceHeld),
            Self::RecoveryPending { .. } => return Err(Block::RecoveryPending),
            _ => return Err(Block::IncorrectPhase),
        };
        if actual_key != key || expected != lease { return Err(Block::IdentityMismatch); }
        checked_key(key,ev)?;
        owner_live(lease,ev)?;
        expected_install(ev,Some(release))?;
        transaction_clear(ev)?;
        if ev.runtime != RuntimeProof::SameInstallPresent { return Err(Block::RuntimeUnverified); }
        if ev.journals == JournalProof::Unverified { return Err(Block::RecoveryUnverified); }
        Ok(())
    }

    /// Explicit same-install reconciliation after the runtime owner actually
    /// exits (normal or crash). A process cannot self-certify its own exit.
    /// Incomplete/unverifiable recovery stays blocking.
    pub fn retire_runtime(self, ev: Evidence) -> Result<Self, Block> {
        self.validate()?;
        let (key,release,lease)=match self {
            Self::Runtime { key, release, lease } => (key,release,lease),
            Self::Maintenance { .. } => return Err(Block::MaintenanceHeld),
            _ => return Err(Block::IncorrectPhase),
        };
        checked_key(key,ev)?;
        if ev.coordinator != CoordinatorProof::Exited(lease) { return Err(Block::OwnerUnverified); }
        expected_install(ev,Some(release))?;
        runtime_clear(ev)?;
        transaction_clear(ev)?;
        Ok(if ev.journals == JournalProof::Clear { Self::Idle }
           else { Self::RecoveryPending { key, release } })
    }

    /// A trusted explicit recovery flow may retire pending state only after
    /// all records and running components have independently been cleared.
    pub fn complete_recovery(self, approved: Consent, ev: Evidence) -> Result<Self, Block> {
        self.validate()?;
        consent(approved)?;
        let (key,release)=match self {
            Self::RecoveryPending {key,release}=>(key,release),
            Self::Maintenance {..}=>return Err(Block::MaintenanceHeld),
            _=>return Err(Block::IncorrectPhase),
        };
        checked_key(key,ev)?;
        expected_install(ev,Some(release))?;
        runtime_clear(ev)?;
        journal_clear(ev)?;
        transaction_clear(ev)?;
        Ok(Self::Idle)
    }

    /// Reserve maintenance BEFORE graceful deactivation. Existing verified
    /// same-install runtime may remain while Preparing; new starts/children
    /// will be denied. Preparation has no permission to replace any files.
    pub fn begin_maintenance(self, plan: Plan, lease: Lease, approved: Consent,
                             ev: Evidence) -> Result<Self, Block> {
        self.validate()?;
        consent(approved)?;
        plan.operation()?;
        checked_key(plan.key,ev)?;
        owner_live(lease,ev)?;
        expected_install(ev,plan.old)?;
        transaction_clear(ev)?;
        match self {
            Self::Idle=>{},
            Self::Runtime {key,release,lease:runtime} => {
                if key != plan.key || Some(release) != plan.old || runtime.id == lease.id {
                    return Err(Block::IdentityMismatch);
                }
            },
            Self::RecoveryPending {key,release} => {
                if key != plan.key || Some(release) != plan.old {
                    return Err(Block::IdentityMismatch);
                }
            },
            Self::Maintenance{..}=>return Err(Block::MaintenanceHeld),
            Self::Invalid=>return Err(Block::InvalidRecord),
        }
        if ev.runtime == RuntimeProof::Unverified { return Err(Block::RuntimeUnverified); }
        if ev.journals == JournalProof::Unverified { return Err(Block::RecoveryUnverified); }
        if plan.old.is_none() {
            runtime_clear(ev)?;
            journal_clear(ev)?;
        }
        Ok(Self::Maintenance{plan,lease,phase:Phase::Preparing})
    }

    fn maintenance(self) -> Result<(Plan,Lease,Phase), Block> {
        self.validate()?;
        match self {
            Self::Maintenance{plan,lease,phase}=>Ok((plan,lease,phase)),
            _=>Err(Block::IncorrectPhase),
        }
    }

    /// Mark preparation complete only from fresh all-session, journal,
    /// package and transaction readback. A Deactivate return code alone
    /// cannot produce this transition.
    pub fn prepare(self, ev: Evidence) -> Result<Self, Block> {
        let (plan,lease,phase)=self.maintenance()?;
        if phase != Phase::Preparing { return Err(Block::IncorrectPhase); }
        owner_live(lease,ev)?;
        clean_before_servicing(plan,ev)?;
        Ok(Self::Maintenance{plan,lease,phase:Phase::Prepared})
    }

    /// Persist Executing while the outer coordinator still holds the lease,
    /// BEFORE spawning the independently verified MSI. MSI execute-sequence
    /// authority is separately checked by authorize_msi below.
    pub fn begin_transaction(self, ev: Evidence) -> Result<Self, Block> {
        let (plan,lease,phase)=self.maintenance()?;
        if phase != Phase::Prepared { return Err(Block::IncorrectPhase); }
        owner_live(lease,ev)?;
        clean_before_servicing(plan,ev)?;
        Ok(Self::Maintenance{plan,lease,phase:Phase::Executing})
    }

    /// A pure execute-sequence guard applicable to outer servicing and
    /// nested old uninstall. This accepts only verified live transaction
    /// correlation, independently verified package role, live outer owner,
    /// and fresh empty runtime/journals. Standard MSI rollback may continue
    /// after a positively verified outer-owner crash; that exception authorizes
    /// only a separately verified rollback role, never new forward mutations
    /// or lease release. The adapter must prove these conditions immediately
    /// before each relevant mutation under the account lock.
    ///
    /// The entry checks expected ORIGINAL installation; asset/rollback
    /// steps may see a partial state only when the adapter positively proves
    /// it belongs to this transaction, never on a generic query failure.
    pub fn authorize_msi(self, step: MsiStep, ev: Evidence) -> Result<(), Block> {
        let (plan,lease,phase)=self.maintenance()?;
        if phase != Phase::Executing { return Err(Block::IncorrectPhase); }
        checked_key(plan.key,ev)?;
        let verified_post_crash_rollback = matches!(step,MsiStep::OuterRollback(_))
            && ev.coordinator == CoordinatorProof::Exited(lease);
        if !verified_post_crash_rollback { owner_live(lease,ev)?; }
        runtime_clear(ev)?;
        journal_clear(ev)?;
        if ev.transaction != TransactionProof::Owned(lease) {
            return Err(Block::TransactionNotOwned);
        }
        let op=plan.operation()?;
        let entry=match step {
            MsiStep::OuterEntry(id) if Some(id)==plan.outer_product()=>true,
            MsiStep::OuterAssets(id) | MsiStep::OuterRollback(id)
                if Some(id)==plan.outer_product()=>false,
            MsiStep::NestedOldEntry(id) if op==Operation::Upgrade
                && plan.old.is_some_and(|r|r.product==id)=>true,
            MsiStep::NestedOldAssets(id) if op==Operation::Upgrade
                && plan.old.is_some_and(|r|r.product==id)=>false,
            _=>return Err(Block::WrongMsiRole),
        };
        if entry { return expected_install(ev,plan.old); }
        match ev.installed {
            InstallProof::InTransaction(owner) if owner==lease=>Ok(()),
            InstallProof::Exact(r) if Some(r)==plan.old || Some(r)==plan.new=>Ok(()),
            // Absence is an expected boundary only if part of the validated
            // transaction (fresh install/uninstall); upgrade's intermediate
            // absent registration requires the stronger InTransaction proof.
            InstallProof::Absent if plan.old.is_none() || plan.new.is_none()=>Ok(()),
            _=>Err(Block::InstallUnverified),
        }
    }

    fn finish_checked(self, outcome: Outcome, ev: Evidence) -> Result<Self, Block> {
        let (plan,_,phase)=self.maintenance()?;
        let expected=match (phase,outcome) {
            (Phase::Executing,Outcome::Committed)=>plan.new,
            (Phase::Executing,Outcome::RolledBack)=>plan.old,
            (Phase::Preparing | Phase::Prepared,Outcome::CancelledBeforeExecution)=>plan.old,
            _=>return Err(Block::IncorrectPhase),
        };
        checked_key(plan.key,ev)?;
        runtime_clear(ev)?;
        journal_clear(ev)?;
        transaction_clear(ev)?;
        expected_install(ev,expected)?;
        if ev.preservation != PreservationProof::Verified {
            return Err(Block::PreservationUnverified);
        }
        Ok(Self::Idle)
    }

    /// Only the independently verified outer coordinator can finish normal
    /// maintenance, and only after actual MSI completion or confirmed rollback.
    /// This never auto-launches Hoek. An inner old uninstall cannot call this.
    pub fn finish(self, outcome: Outcome, ev: Evidence) -> Result<Self, Block> {
        let (_,lease,_)=self.maintenance()?;
        owner_live(lease,ev)?;
        self.finish_checked(outcome,ev)
    }

    /// Explicit recovery for an abandoned coordinator. Require proof the
    /// exact recorded owner exited, no transaction/owned process survives,
    /// all journals clear, and actual outcome/preservation verified. No
    /// expiration by clock, reset-on-error, or blind release after crash.
    pub fn recover_abandoned(self, outcome: Outcome, approved: Consent,
                             ev: Evidence) -> Result<Self, Block> {
        let (_,lease,_)=self.maintenance()?;
        consent(approved)?;
        if ev.coordinator != CoordinatorProof::Exited(lease) {
            return Err(Block::OwnerUnverified);
        }
        self.finish_checked(outcome,ev)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn id(n:u8)->Id { Id([n;16]) }
    fn key()->InstallKey { InstallKey{user:id(1),directory:[2;32],family:id(3)} }
    fn release(n:u8)->Release {
        Release{product:id(n+10),version:Version{major:0,minor:3,build:n.into()},payload_sha256:[n;32]}
    }
    fn lease(n:u8)->Lease {
        Lease{id:id(n),owner:ProcessIdentity{pid:u32::from(n),session:1,creation_100ns:u64::from(n)}}
    }
    fn plan()->Plan { Plan{key:key(),old:Some(release(1)),new:Some(release(2))} }
    fn evidence()->Evidence {
        Evidence{key:key(),runtime:RuntimeProof::Clear,journals:JournalProof::Clear,
            transaction:TransactionProof::Clear,installed:InstallProof::Exact(release(1)),
            coordinator:CoordinatorProof::Live(lease(9)),preservation:PreservationProof::Verified}
    }
    fn starter_evidence()->Evidence {
        Evidence{runtime:RuntimeProof::StarterOnly(lease(9)),..evidence()}
    }
    fn begin()->Gate {
        Gate::Idle.begin_maintenance(plan(),lease(9),Consent::Explicit,evidence()).unwrap()
    }
    fn executing()->Gate {begin().prepare(evidence()).unwrap().begin_transaction(evidence()).unwrap()}
    fn transaction_evidence()->Evidence {
        Evidence{transaction:TransactionProof::Owned(lease(9)),..evidence()}
    }

    #[test] fn normal_upgrade_and_nested_old_removal() {
        let gate=executing();
        let ev=transaction_evidence();
        assert_eq!(gate.authorize_msi(MsiStep::OuterEntry(release(2).product),ev),Ok(()));
        assert_eq!(gate.authorize_msi(MsiStep::NestedOldEntry(release(1).product),ev),Ok(()));
        let partial=Evidence{installed:InstallProof::InTransaction(lease(9)),..ev};
        assert_eq!(gate.authorize_msi(MsiStep::OuterAssets(release(2).product),partial),Ok(()));
        assert_eq!(gate.finish(Outcome::Committed,ev),Err(Block::TransactionNotClear));
        let done=Evidence{installed:InstallProof::Exact(release(2)),..evidence()};
        assert_eq!(gate.finish(Outcome::Committed,done),Ok(Gate::Idle));
    }
    #[test] fn approval_and_exact_identity_required() {
        assert_eq!(Gate::Idle.begin_maintenance(plan(),lease(9),Consent::Missing,evidence()),
            Err(Block::ApprovalRequired));
        let ev=Evidence{key:InstallKey{user:id(99),..key()},..evidence()};
        assert_eq!(Gate::Idle.begin_maintenance(plan(),lease(9),Consent::Explicit,ev),
            Err(Block::IdentityMismatch));
        let ev=Evidence{key:InstallKey{directory:[99;32],..key()},..evidence()};
        assert_eq!(Gate::Idle.begin_maintenance(plan(),lease(9),Consent::Explicit,ev),
            Err(Block::IdentityMismatch));
    }
    #[test] fn process_instance_requires_matching_nonzero_kernel_and_token_sessions() {
        let owner=ProcessIdentity{pid:42,session:3,creation_100ns:0x1234_5678_9abc_def0};
        assert!(owner.matches_token_session(3));
        assert!(!owner.matches_token_session(4));
        for invalid in [
            ProcessIdentity{pid:0,..owner},
            ProcessIdentity{session:0,..owner},
            ProcessIdentity{creation_100ns:0,..owner},
        ] {
            assert!(!invalid.matches_token_session(invalid.session));
        }
    }
    #[test] fn starting_process_must_be_only_exact_candidate() {
        assert_eq!(Gate::Idle.reserve_runtime(key(),release(1),lease(9),evidence()),
            Err(Block::RuntimeUnverified));
        let ev=Evidence{runtime:RuntimeProof::StarterOnly(lease(8)),..evidence()};
        assert_eq!(Gate::Idle.reserve_runtime(key(),release(1),lease(9),ev),
            Err(Block::RuntimeStillPresent));
        assert!(Gate::Idle.reserve_runtime(key(),release(1),lease(9),starter_evidence()).is_ok());
    }
    #[test] fn starting_or_active_runtime_blocks_new_starts() {
        let runtime=Gate::Idle.reserve_runtime(key(),release(1),lease(9),starter_evidence()).unwrap();
        assert_eq!(runtime.reserve_runtime(key(),release(1),lease(9),evidence()),
            Err(Block::RuntimeAlreadyReserved));
        let ev=Evidence{runtime:RuntimeProof::SameInstallPresent,..evidence()};
        assert_eq!(runtime.admit_runtime_component(key(),lease(9),ev),Ok(()));
        assert_eq!(runtime.admit_runtime_component(key(),lease(8),ev),Err(Block::IdentityMismatch));
    }
    #[test] fn preparing_blocks_runtime_but_allows_graceful_exit_and_retry() {
        let runtime=Gate::Idle.reserve_runtime(key(),release(1),lease(9),starter_evidence()).unwrap();
        let ev=Evidence{coordinator:CoordinatorProof::Live(lease(8)),
            runtime:RuntimeProof::SameInstallPresent,journals:JournalProof::Pending,..evidence()};
        let prep=runtime.begin_maintenance(plan(),lease(8),Consent::Explicit,ev).unwrap();
        assert_eq!(prep.admit_runtime_component(key(),lease(9),ev),Err(Block::MaintenanceHeld));
        assert_eq!(prep.reserve_runtime(key(),release(1),lease(9),ev),Err(Block::MaintenanceHeld));
        assert_eq!(prep.prepare(ev),Err(Block::RuntimeStillPresent));
        let exited=Evidence{runtime:RuntimeProof::Clear,..ev};
        assert_eq!(prep.prepare(exited),Err(Block::RecoveryPending));
        let recovered=Evidence{journals:JournalProof::Clear,..exited};
        assert!(prep.prepare(recovered).is_ok());
    }
    #[test] fn same_user_other_session_or_unknown_component_blocks() {
        let ev=Evidence{runtime:RuntimeProof::Unverified,..evidence()};
        assert_eq!(Gate::Idle.begin_maintenance(plan(),lease(9),Consent::Explicit,ev),
            Err(Block::RuntimeUnverified));
        assert_eq!(Gate::Idle.reserve_runtime(key(),release(1),lease(9),ev),Err(Block::RuntimeUnverified));
        assert_eq!(begin().prepare(ev),Err(Block::RuntimeUnverified));
    }
    #[test] fn unverified_or_pending_journal_never_prepared() {
        let p=Evidence{journals:JournalProof::Pending,..evidence()};
        let u=Evidence{journals:JournalProof::Unverified,..evidence()};
        assert_eq!(begin().prepare(p),Err(Block::RecoveryPending));
        assert_eq!(begin().prepare(u),Err(Block::RecoveryUnverified));
        assert_eq!(Gate::Idle.reserve_runtime(key(),release(1),lease(9),
            Evidence{runtime:RuntimeProof::StarterOnly(lease(9)),..u}),Err(Block::RecoveryUnverified));
    }
    #[test] fn crashed_runtime_needs_positive_exit_and_recovery() {
        let runtime=Gate::Idle.reserve_runtime(key(),release(1),lease(9),starter_evidence()).unwrap();
        assert_eq!(runtime.retire_runtime(evidence()),Err(Block::OwnerUnverified));
        let ev=Evidence{coordinator:CoordinatorProof::Exited(lease(9)),
            journals:JournalProof::Unverified,..evidence()};
        let pending=runtime.retire_runtime(ev).unwrap();
        assert!(matches!(pending,Gate::RecoveryPending{..}));
        assert_eq!(pending.complete_recovery(Consent::Explicit,ev),Err(Block::RecoveryUnverified));
        assert_eq!(pending.complete_recovery(Consent::Explicit,Evidence{journals:JournalProof::Clear,..ev}),Ok(Gate::Idle));
    }
    #[test] fn prepared_is_not_installer_authorization() {
        let prep=begin().prepare(evidence()).unwrap();
        assert_eq!(prep.authorize_msi(MsiStep::OuterEntry(release(2).product),transaction_evidence()),
            Err(Block::IncorrectPhase));
        assert_eq!(executing().authorize_msi(MsiStep::OuterEntry(release(2).product),evidence()),
            Err(Block::TransactionNotOwned));
    }
    #[test] fn recheck_after_prepare_handles_late_start_or_unknown_journal() {
        let prepared=begin().prepare(evidence()).unwrap();
        let ev=Evidence{runtime:RuntimeProof::SameInstallPresent,..evidence()};
        assert_eq!(prepared.begin_transaction(ev),Err(Block::RuntimeStillPresent));
        let ev=Evidence{journals:JournalProof::Unverified,..transaction_evidence()};
        assert_eq!(executing().authorize_msi(MsiStep::OuterEntry(release(2).product),ev),
            Err(Block::RecoveryUnverified));
    }
    #[test] fn untrusted_or_wrong_msi_role_rejected() {
        let gate=executing();
        assert_eq!(gate.authorize_msi(MsiStep::NestedOldEntry(release(2).product),transaction_evidence()),
            Err(Block::WrongMsiRole));
        assert_eq!(gate.authorize_msi(MsiStep::OuterEntry(release(1).product),transaction_evidence()),
            Err(Block::WrongMsiRole));
        let ev=Evidence{transaction:TransactionProof::Owned(lease(8)),..transaction_evidence()};
        assert_eq!(gate.authorize_msi(MsiStep::OuterAssets(release(2).product),ev),
            Err(Block::TransactionNotOwned));
        let ev=Evidence{coordinator:CoordinatorProof::Live(lease(8)),..transaction_evidence()};
        assert_eq!(gate.authorize_msi(MsiStep::NestedOldEntry(release(1).product),ev),
            Err(Block::OwnerUnverified));
    }
    #[test] fn matching_operation_id_never_substitutes_for_transaction_owner_identity() {
        let gate=executing();
        let lease=lease(9);
        let step=MsiStep::OuterAssets(release(2).product);
        let rollback=MsiStep::OuterRollback(release(2).product);
        let ev=transaction_evidence();
        let exited=Evidence{coordinator:CoordinatorProof::Exited(lease),..ev};
        // Change just one field, including PID reuse within the same session.
        for owner in [
            ProcessIdentity{pid:lease.owner.pid+1,..lease.owner},
            ProcessIdentity{session:lease.owner.session+1,..lease.owner},
            ProcessIdentity{creation_100ns:lease.owner.creation_100ns+1,..lease.owner},
        ] {
            let other=Lease{owner,..lease};
            for (step,ev) in [(step,ev),(rollback,exited)] {
                assert_eq!(gate.authorize_msi(step,Evidence{transaction:TransactionProof::Owned(other),..ev}),
                    Err(Block::TransactionNotOwned));
                assert_eq!(gate.authorize_msi(step,Evidence{installed:InstallProof::InTransaction(other),..ev}),
                    Err(Block::InstallUnverified));
            }
        }
    }
    #[test] fn partial_install_needs_transaction_proof_and_not_entry() {
        let gate=executing();
        let ev=Evidence{installed:InstallProof::InTransaction(lease(9)),..transaction_evidence()};
        assert_eq!(gate.authorize_msi(MsiStep::OuterEntry(release(2).product),ev),
            Err(Block::InstallUnverified));
        assert_eq!(gate.authorize_msi(MsiStep::OuterRollback(release(2).product),ev),Ok(()));
        let ev=Evidence{installed:InstallProof::Unverified,..transaction_evidence()};
        assert_eq!(gate.authorize_msi(MsiStep::OuterAssets(release(2).product),ev),
            Err(Block::InstallUnverified));
        let ev=Evidence{installed:InstallProof::Absent,..transaction_evidence()};
        assert_eq!(gate.authorize_msi(MsiStep::OuterAssets(release(2).product),ev),
            Err(Block::InstallUnverified));
    }
    #[test] fn crashed_owner_allows_verified_rollback_but_never_forward_or_release() {
        let gate=executing();
        let ev=Evidence{coordinator:CoordinatorProof::Exited(lease(9)),
            installed:InstallProof::InTransaction(lease(9)),..transaction_evidence()};
        assert_eq!(gate.authorize_msi(MsiStep::OuterRollback(release(2).product),ev),Ok(()));
        assert_eq!(gate.authorize_msi(MsiStep::OuterAssets(release(2).product),ev),Err(Block::OwnerUnverified));
        assert_eq!(gate.finish(Outcome::RolledBack,ev),Err(Block::OwnerUnverified));
        assert_eq!(gate.recover_abandoned(Outcome::RolledBack,Consent::Explicit,ev),Err(Block::TransactionNotClear));
    }
    #[test] fn no_baseline_no_servicing() {
        let ev=Evidence{preservation:PreservationProof::Unverified,..evidence()};
        assert_eq!(begin().prepare(ev),Err(Block::PreservationUnverified));
        let p=begin().prepare(evidence()).unwrap();
        assert_eq!(p.begin_transaction(ev),Err(Block::PreservationUnverified));
    }
    #[test] fn rollback_must_verify_original_payload_and_preservation() {
        let gate=executing();
        assert_eq!(gate.finish(Outcome::RolledBack,evidence()),Ok(Gate::Idle));
        let ev=Evidence{preservation:PreservationProof::Unverified,..evidence()};
        assert_eq!(gate.finish(Outcome::RolledBack,ev),Err(Block::PreservationUnverified));
        let ev=Evidence{installed:InstallProof::Exact(release(2)),..evidence()};
        assert_eq!(gate.finish(Outcome::RolledBack,ev),Err(Block::InstallUnverified));
        assert_eq!(gate.finish(Outcome::Committed,evidence()),Err(Block::InstallUnverified));
    }
    #[test] fn abandoned_marker_never_expires_or_clears_on_ambiguity() {
        let gate=executing();
        assert_eq!(gate.recover_abandoned(Outcome::RolledBack,Consent::Explicit,evidence()),
            Err(Block::OwnerUnverified));
        let gone=Evidence{coordinator:CoordinatorProof::Exited(lease(9)),..evidence()};
        assert_eq!(gate.recover_abandoned(Outcome::RolledBack,Consent::Missing,gone),
            Err(Block::ApprovalRequired));
        let ev=Evidence{transaction:TransactionProof::Unverified,..gone};
        assert_eq!(gate.recover_abandoned(Outcome::RolledBack,Consent::Explicit,ev),
            Err(Block::TransactionNotClear));
        let ev=Evidence{journals:JournalProof::Pending,..gone};
        assert_eq!(gate.recover_abandoned(Outcome::RolledBack,Consent::Explicit,ev),
            Err(Block::RecoveryPending));
        assert_eq!(gate.recover_abandoned(Outcome::RolledBack,Consent::Explicit,gone),Ok(Gate::Idle));
    }
    #[test] fn cancellation_before_exec_only_after_verified_cleanup() {
        let gate=begin();
        assert_eq!(gate.finish(Outcome::CancelledBeforeExecution,evidence()),Ok(Gate::Idle));
        let ev=Evidence{runtime:RuntimeProof::SameInstallPresent,..evidence()};
        assert_eq!(gate.finish(Outcome::CancelledBeforeExecution,ev),Err(Block::RuntimeStillPresent));
        assert_eq!(executing().finish(Outcome::CancelledBeforeExecution,evidence()),Err(Block::IncorrectPhase));
        assert_eq!(gate.finish(Outcome::RolledBack,evidence()),Err(Block::IncorrectPhase));
    }
    #[test] fn no_downgrades_or_same_version_substitution() {
        assert_eq!(Plan{old:Some(release(2)),new:Some(release(1)),..plan()}.operation(),Err(Block::InvalidPlan));
        assert_eq!(Plan{new:Some(Release{payload_sha256:[4;32],..release(1)}),..plan()}.operation(),Err(Block::InvalidPlan));
        assert_eq!(Plan{new:Some(Release{product:release(1).product,..release(2)}),..plan()}.operation(),Err(Block::InvalidPlan));
        assert_eq!(Plan{new:Some(release(1)),..plan()}.operation(),Ok(Operation::Repair));
    }
    #[test] fn fresh_install_and_uninstall_require_actual_absence() {
        let p=Plan{old:None,new:Some(release(1)),..plan()};
        let absent=Evidence{installed:InstallProof::Absent,..evidence()};
        let gate=Gate::Idle.begin_maintenance(p,lease(9),Consent::Explicit,absent).unwrap()
            .prepare(absent).unwrap().begin_transaction(absent).unwrap();
        assert_eq!(gate.finish(Outcome::Committed,absent),Err(Block::InstallUnverified));
        assert_eq!(gate.finish(Outcome::Committed,evidence()),Ok(Gate::Idle));
        let p=Plan{new:None,..plan()};
        let gate=Gate::Idle.begin_maintenance(p,lease(9),Consent::Explicit,evidence()).unwrap()
            .prepare(evidence()).unwrap().begin_transaction(evidence()).unwrap();
        assert_eq!(gate.finish(Outcome::Committed,evidence()),Err(Block::InstallUnverified));
        assert_eq!(gate.finish(Outcome::Committed,absent),Ok(Gate::Idle));
    }
    #[test] fn malformed_records_fail_closed() {
        assert_eq!(Gate::Invalid.reserve_runtime(key(),release(1),lease(9),evidence()),Err(Block::InvalidRecord));
        let invalid=Gate::Maintenance{plan:plan(),lease:Lease{id:id(0),..lease(9)},phase:Phase::Prepared};
        assert_eq!(invalid.begin_transaction(evidence()),Err(Block::InvalidRecord));
        let ev=Evidence{coordinator:CoordinatorProof::Live(Lease{owner:ProcessIdentity{session:0,..lease(9).owner},..lease(9)}),..evidence()};
        assert_eq!(Gate::Idle.begin_maintenance(plan(),lease(9),Consent::Explicit,ev),Err(Block::OwnerUnverified));
    }
}
