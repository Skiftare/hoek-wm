//! Pure 0.2.x monitor/AppBar host model.
//! No Win32 calls, handles opened, persistence, or shell mutations occur here.
//! The Win32 adapter executes Effects after validating their runtime identities.
use std::collections::{BTreeMap, BTreeSet};

pub type MonitorId = u64; // generation-scoped HMONITOR token, never persisted
pub type WindowId = u64;  // generation-scoped HWND token, never dereferenced here

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}
impl Rect {
    pub fn is_valid(self) -> bool {
        self.left < self.right && self.top < self.bottom
    }
    pub fn contains(self, other: Self) -> bool {
        self.is_valid()
            && other.is_valid()
            && self.left <= other.left
            && self.top <= other.top
            && self.right >= other.right
            && self.bottom >= other.bottom
    }
    fn overlaps(self, other: Self) -> bool {
        self.left < other.right && other.left < self.right
            && self.top < other.bottom && other.top < self.bottom
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Edge { Top, Bottom }
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PanelPolicy {
    Disabled,
    Enabled { edge: Edge, height_dip: u16 },
}
impl PanelPolicy {
    fn enabled(self) -> bool {
        matches!(self, Self::Enabled { .. })
    }
    fn bottom(self) -> bool {
        matches!(self, Self::Enabled { edge: Edge::Bottom, .. })
    }
}

/// A rounded physical thickness, not a logical/physical coordinate mix.
/// None means invalid or unrepresentable, never wrap a screen coordinate.
pub fn thickness_px(height_dip: u16, dpi: u32) -> Option<i32> {
    if height_dip == 0 || dpi == 0 { return None; }
    i32::try_from((u64::from(height_dip) * u64::from(dpi) + 48) / 96)
        .ok()
        .filter(|v| *v > 0)
}
pub fn proposed_rect(bounds: Rect, dpi: u32, policy: PanelPolicy) -> Option<Rect> {
    let PanelPolicy::Enabled { edge, height_dip } = policy else { return None; };
    let h = thickness_px(height_dip, dpi)?;
    let rect = match edge {
        Edge::Top => Rect { bottom: bounds.top.checked_add(h)?, ..bounds },
        Edge::Bottom => Rect { top: bounds.bottom.checked_sub(h)?, ..bounds },
    };
    bounds.contains(rect).then_some(rect)
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Monitor {
    pub runtime_id: MonitorId,
    /// Unique, adapter-verified CCD target path; None means no durable identity.
    /// The adapter must not supply DISPLAYn or an ordinal as a durable identity.
    pub stable_path: Option<String>,
    pub bounds: Rect,
    pub dpi: u32,
    pub primary: bool,
    pub policy: PanelPolicy,
}
impl Monitor {
    fn same_physical_output(&self, next: &Self) -> bool {
        // Even a reused HMONITOR is not identity across topology changes.
        self.runtime_id == next.runtime_id
            && self.stable_path.is_some()
            && self.stable_path == next.stable_path
    }
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Topology {
    monitors: BTreeMap<MonitorId, Monitor>,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ModelError {
    EmptyTopology,
    InvalidMonitor,
    DuplicateMonitor,
    InvalidPrimary,
    GenerationExhausted,
    StaleGeneration,
    Closed,
    RestorationPending,
}
impl Topology {
    pub fn new(monitors: impl IntoIterator<Item = Monitor>) -> Result<Self, ModelError> {
        let mut map = BTreeMap::new();
        for mut monitor in monitors {
            if monitor.runtime_id == 0 || !monitor.bounds.is_valid() || monitor.dpi == 0 {
                return Err(ModelError::InvalidMonitor);
            }
            if monitor.policy.enabled()
                && proposed_rect(monitor.bounds, monitor.dpi, monitor.policy).is_none() {
                return Err(ModelError::InvalidMonitor);
            }
            // CCD paths compare case-insensitively. Missing, invalid, or ambiguous
            // paths still permit non-replacement panels using runtime identities.
            monitor.stable_path = monitor.stable_path.take().and_then(|path| {
                (!path.is_empty() && path.len() <= 4096 && !path.contains('\0'))
                    .then(|| path.to_lowercase())
            });
            if map.insert(monitor.runtime_id, monitor).is_some() {
                return Err(ModelError::DuplicateMonitor);
            }
        }
        if map.is_empty() { return Err(ModelError::EmptyTopology); }
        if map.values().filter(|m| m.primary).count() != 1 {
            return Err(ModelError::InvalidPrimary);
        }
        Ok(Self { monitors: map })
    }
    pub fn monitors(&self) -> impl Iterator<Item = &Monitor> {
        self.monitors.values()
    }
    pub fn get(&self, id: MonitorId) -> Option<&Monitor> {
        self.monitors.get(&id)
    }
    pub fn has_verified_extended_identity(&self) -> bool {
        let mut paths = BTreeSet::new();
        if !self.monitors.values().all(|m| {
            m.stable_path.as_ref().is_some_and(|path| paths.insert(path.clone()))
        }) {
            return false;
        }
        // Overlap/clone/ambiguous physical topology cannot authorize full Hide.
        let mut inspected: Vec<Rect> = Vec::new();
        for monitor in self.monitors.values() {
            if inspected.iter().any(|r| r.overlaps(monitor.bounds)) {
                return false;
            }
            inspected.push(monitor.bounds);
        }
        true
    }
}

/// Evidence supplied only after the adapter has attempted a real AppBar
/// reservation, HWND placement and first paint. The approved rect may be
/// shifted by the shell (e.g. stacked above a native taskbar).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BarEvidence {
    pub output: MonitorId,
    pub actual_monitor: MonitorId,
    pub hwnd: WindowId,
    pub generation: u64,
    pub rect: Rect,
    pub dpi: u32,
    pub edge: Edge,
    /// Adapter has verified this HWND belongs to the exact panel host process.
    pub owned: bool,
    pub ready_property: bool,
    pub visible: bool,
    pub registered: bool,
    pub painted: bool,
}
impl BarEvidence {
    fn ready(self, monitor: &Monitor, generation: u64) -> bool {
        let PanelPolicy::Enabled { edge, .. } = monitor.policy else { return false; };
        self.hwnd != 0
            && self.output == monitor.runtime_id
            && self.actual_monitor == monitor.runtime_id
            && self.generation == generation
            && self.dpi == monitor.dpi
            && self.edge == edge
            && monitor.bounds.contains(self.rect)
            && self.owned && self.ready_property && self.visible
            && self.registered && self.painted
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Replacement {
    NativeKept,
    FullHideActive { generation: u64 },
    Suspended { restore_pending: bool },
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Coverage {
    pub generation: u64,
    pub active_outputs: usize,
    pub enabled_outputs: usize,
    pub ready_outputs: usize,
    pub all_enabled_ready: bool,
    pub full_hide_eligible: bool,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Event {
    DisplayChanged,
    DpiChanged(MonitorId),
    ExplorerRestarted,
    PanelPolicyChanged,
    /// A notification may be an echo of ABM_SETPOS. Inspect actual geometry
    /// before deciding whether readiness was lost.
    PositionNotice(MonitorId),
    BarFailed(MonitorId),
    StatusChanged,
    ClockTick,
    HoverChanged(MonitorId),
    PaintRequested(MonitorId),
    ControllerExited,
    Stop,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Effect {
    RevokeCoverage { generation: u64 },
    RestoreOwnedTaskbars,
    CreateBar { output: MonitorId, generation: u64 },
    RefreshBar { output: MonitorId, hwnd: WindowId, generation: u64, reregister: bool },
    ReleaseOwnedBar { output: MonitorId, hwnd: WindowId },
    WakeHost,
    /// Destroy the host HWND and release the panel singleton before recovery.
    DropHost,
    /// Invoke only the guarded same-install taskbar-only Recover after DropHost.
    RecoverTaskbarIfOrphan,
}
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct PendingWork {
    pub generation: u64,
    pub topology_refresh: bool,
    pub reregister: bool,
    pub geometry_checks: BTreeSet<MonitorId>,
    pub repaint: BTreeSet<MonitorId>,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Observation {
    Accepted,
    NotReady,
    Stale,
    UnknownOutput,
    DuplicateHwnd,
    UnverifiedOwner,
    ExistingBarNotReleased,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ObservationOutcome {
    pub status: Observation,
    pub effects: Vec<Effect>,
}

#[derive(Debug)]
pub struct HostModel {
    topology: Topology,
    generation: u64,
    // Observations are retained for ownership-aware cleanup, including stale
    // generations; only current, valid evidence contributes to readiness.
    bars: BTreeMap<MonitorId, BarEvidence>,
    unstable: bool,
    closed: bool,
    pending: PendingWork,
    wake_armed: bool,
    must_reregister: bool,
    geometry_checks_inflight: BTreeSet<MonitorId>,
    replacement: Replacement,
}
impl HostModel {
    pub fn start(topology: Topology) -> (Self, Vec<Effect>) {
        let generation = 1;
        let effects = topology.monitors().filter(|m| m.policy.enabled())
            .map(|m| Effect::CreateBar { output: m.runtime_id, generation })
            .collect();
        (Self {
            topology, generation, bars: BTreeMap::new(), unstable: false,
            closed: false, pending: PendingWork::default(), wake_armed: false,
            must_reregister: false, geometry_checks_inflight: BTreeSet::new(),
            replacement: Replacement::NativeKept,
        }, effects)
    }
    pub fn generation(&self) -> u64 { self.generation }
    pub fn topology(&self) -> &Topology { &self.topology }
    pub fn replacement(&self) -> Replacement { self.replacement }
    pub fn coverage(&self) -> Coverage {
        let enabled = self.topology.monitors().filter(|m| m.policy.enabled()).count();
        let actual = self.topology.monitors.len();
        let ready = if self.unstable || self.closed { 0 } else {
            self.topology.monitors().filter(|m| {
                self.bars.get(&m.runtime_id).is_some_and(|b| b.ready(m, self.generation))
            }).count()
        };
        let all_enabled_ready = enabled > 0 && enabled == ready;
        let full_hide_eligible = all_enabled_ready
            && enabled == actual
            && self.topology.monitors().all(|m| m.policy.bottom())
            && self.topology.has_verified_extended_identity()
            && self.geometry_checks_inflight.is_empty();
        Coverage {
            generation: self.generation, active_outputs: actual,
            enabled_outputs: enabled, ready_outputs: ready,
            all_enabled_ready, full_hide_eligible,
        }
    }
    fn revoke_replacement(&mut self, effects: &mut Vec<Effect>) {
        if matches!(self.replacement, Replacement::FullHideActive { .. }) {
            self.replacement = Replacement::Suspended { restore_pending: true };
            effects.push(Effect::RestoreOwnedTaskbars);
        }
    }
    fn arm_wake(&mut self, effects: &mut Vec<Effect>) {
        if !self.wake_armed {
            self.wake_armed = true;
            effects.push(Effect::WakeHost);
        }
    }
    fn invalidate_topology(&mut self, reregister: bool, effects: &mut Vec<Effect>)
        -> Result<(), ModelError> {
        if !self.pending.topology_refresh {
            self.generation = self.generation.checked_add(1)
                .ok_or(ModelError::GenerationExhausted)?;
            self.unstable = true;
            self.pending.topology_refresh = true;
            self.geometry_checks_inflight.clear();
            effects.push(Effect::RevokeCoverage { generation: self.generation });
            self.revoke_replacement(effects);
        }
        // Explorer's registrations remain untrusted through overlapping
        // topology batches until all enabled bars supply fresh evidence.
        self.must_reregister |= reregister;
        self.pending.reregister |= self.must_reregister;
        self.arm_wake(effects);
        Ok(())
    }
    fn mark_all_dirty(&mut self) {
        self.pending.repaint.extend(self.topology.monitors()
            .filter(|m| m.policy.enabled()).map(|m| m.runtime_id));
    }
    pub fn queue(&mut self, event: Event) -> Result<Vec<Effect>, ModelError> {
        if self.closed { return Err(ModelError::Closed); }
        let mut effects = Vec::new();
        match event {
            Event::DisplayChanged | Event::DpiChanged(_) | Event::PanelPolicyChanged =>
                self.invalidate_topology(false, &mut effects)?,
            Event::ExplorerRestarted => self.invalidate_topology(true, &mut effects)?,
            Event::BarFailed(output) => {
                self.invalidate_topology(false, &mut effects)?;
                if let Some(bar) = self.bars.remove(&output) {
                    if bar.owned {
                        effects.push(Effect::ReleaseOwnedBar { output, hwnd: bar.hwnd });
                    }
                }
            }
            Event::PositionNotice(output) => {
                if self.topology.get(output).is_some_and(|m| m.policy.enabled()) {
                    self.pending.geometry_checks.insert(output);
                    self.geometry_checks_inflight.insert(output);
                    self.arm_wake(&mut effects);
                }
            }
            Event::StatusChanged | Event::ClockTick => {
                self.mark_all_dirty();
                if !self.pending.repaint.is_empty() { self.arm_wake(&mut effects); }
            }
            Event::HoverChanged(output) | Event::PaintRequested(output) => {
                if self.topology.get(output).is_some_and(|m| m.policy.enabled()) {
                    self.pending.repaint.insert(output);
                    self.arm_wake(&mut effects);
                }
            }
            Event::ControllerExited | Event::Stop => {
                let controller_exited = event == Event::ControllerExited;
                effects.push(Effect::RevokeCoverage { generation: self.generation });
                if controller_exited {
                    if matches!(self.replacement, Replacement::FullHideActive { .. }) {
                        self.replacement = Replacement::Suspended { restore_pending: true };
                    }
                } else {
                    self.revoke_replacement(&mut effects);
                }
                for (output, bar) in std::mem::take(&mut self.bars) {
                    if bar.owned {
                        effects.push(Effect::ReleaseOwnedBar { output, hwnd: bar.hwnd });
                    }
                }
                effects.push(Effect::DropHost);
                if controller_exited { effects.push(Effect::RecoverTaskbarIfOrphan); }
                self.closed = true;
                self.unstable = true;
                self.pending = PendingWork::default();
                self.wake_armed = false;
                self.geometry_checks_inflight.clear();
            }
        }
        Ok(effects)
    }
    /// Take one coalesced work batch. If another topology event arrives before
    /// the adapter applies a snapshot, queue() issues a new generation and the
    /// delayed result is rejected.
    pub fn drain_work(&mut self) -> PendingWork {
        let mut work = std::mem::take(&mut self.pending);
        work.generation = self.generation;
        self.wake_armed = false;
        work
    }
    /// Reconcile after a topology/Explorer event. Even surviving HWNDs must
    /// supply new-generation ready evidence; their old evidence cannot hide
    /// native taskbars. Unverified identity means recreate rather than reuse.
    pub fn apply_topology(&mut self, work: &PendingWork, next: Topology)
        -> Result<Vec<Effect>, ModelError> {
        if self.closed { return Err(ModelError::Closed); }
        if work.generation != self.generation || !work.topology_refresh || !self.unstable {
            return Err(ModelError::StaleGeneration);
        }
        let mut effects = Vec::new();
        let mut retained = BTreeMap::new();
        for (id, bar) in std::mem::take(&mut self.bars) {
            let reusable = self.topology.get(id).zip(next.get(id))
                .is_some_and(|(old, new)| old.same_physical_output(new)
                    && old.policy.enabled() && new.policy.enabled()
                    && bar.owned);
            if reusable {
                retained.insert(id, bar);
            } else if bar.owned {
                effects.push(Effect::ReleaseOwnedBar { output: id, hwnd: bar.hwnd });
            }
        }
        for monitor in next.monitors().filter(|m| m.policy.enabled()) {
            let output = monitor.runtime_id;
            if let Some(bar) = retained.get(&output) {
                effects.push(Effect::RefreshBar {
                    output, hwnd: bar.hwnd, generation: self.generation,
                    reregister: work.reregister || self.must_reregister,
                });
            } else {
                effects.push(Effect::CreateBar { output, generation: self.generation });
            }
        }
        self.topology = next;
        self.bars = retained;
        self.unstable = false;
        self.geometry_checks_inflight.clear();
        Ok(effects)
    }
    fn reject_observation(&mut self, output: MonitorId, status: Observation)
        -> ObservationOutcome {
        self.geometry_checks_inflight.remove(&output);
        let old_ready = self.bars.get(&output)
            .is_some_and(|b| self.topology.get(output).is_some_and(|m| b.ready(m, self.generation)));
        if let Some(old) = self.bars.get_mut(&output) { old.ready_property = false; }
        let mut effects = Vec::new();
        if old_ready || matches!(self.replacement, Replacement::FullHideActive { .. }) {
            effects.push(Effect::RevokeCoverage { generation: self.generation });
            self.revoke_replacement(&mut effects);
        }
        ObservationOutcome { status, effects }
    }
    /// Observe actual adapter evidence. Stale or foreign instances never enter
    /// the ownership map. A failed current observation revokes readiness.
    pub fn observe_bar(&mut self, observation: BarEvidence) -> ObservationOutcome {
        let output = observation.output;
        if self.closed || self.unstable || observation.generation != self.generation {
            return ObservationOutcome { status: Observation::Stale, effects: Vec::new() };
        }
        let Some(monitor) = self.topology.get(output) else {
            return ObservationOutcome { status: Observation::UnknownOutput, effects: Vec::new() };
        };
        if !monitor.policy.enabled() {
            return ObservationOutcome { status: Observation::UnknownOutput, effects: Vec::new() };
        }
        if !observation.owned || observation.hwnd == 0 {
            return self.reject_observation(output, Observation::UnverifiedOwner);
        }
        if self.bars.iter().any(|(&other, bar)| other != output && bar.hwnd == observation.hwnd) {
            return self.reject_observation(output, Observation::DuplicateHwnd);
        }
        if self.bars.get(&output).is_some_and(|old| old.hwnd != observation.hwnd) {
            // Adapter must release the old bar through a topology/BarFailed
            // transition before another HWND can take ownership of this output.
            return self.reject_observation(output, Observation::ExistingBarNotReleased);
        }
        let ready = observation.ready(monitor, self.generation);
        if ready {
            self.bars.insert(output, observation);
            self.geometry_checks_inflight.remove(&output);
            if self.coverage().all_enabled_ready { self.must_reregister = false; }
            ObservationOutcome { status: Observation::Accepted, effects: Vec::new() }
        } else {
            let outcome = self.reject_observation(output, Observation::NotReady);
            // Keep the verified owned HWND for cleanup, not its readiness.
            self.bars.insert(output, BarEvidence { ready_property: false, ..observation });
            outcome
        }
    }
    fn coverage_stamp(&self) -> Vec<(MonitorId, WindowId)> {
        self.bars.iter().map(|(&id, b)| (id, b.hwnd)).collect()
    }
    /// Explicit user action only; an invalidation/recovery acknowledgment alone
    /// must never silently re-enable a previous full-Hide request.
    pub fn rearm_after_user_activation(&mut self) -> Result<(), ModelError> {
        if self.closed { return Err(ModelError::Closed); }
        match self.replacement {
            Replacement::Suspended { restore_pending: true } => Err(ModelError::RestorationPending),
            Replacement::Suspended { restore_pending: false } => {
                self.replacement = Replacement::NativeKept;
                Ok(())
            }
            _ => Ok(()),
        }
    }
    pub fn acknowledge_native_restore(&mut self, verified: bool) {
        if verified && matches!(self.replacement, Replacement::Suspended { .. }) {
            self.replacement = Replacement::Suspended { restore_pending: false };
        }
    }
    pub fn plan_full_hide(&self, inventory: &NativeInventory) -> Result<HidePlan, HideBlocked> {
        if !matches!(self.replacement, Replacement::NativeKept) {
            return Err(HideBlocked::ExplicitReactivationRequired);
        }
        if !self.coverage().full_hide_eligible { return Err(HideBlocked::IncompleteCoverage); }
        if !inventory.complete || inventory.generation != self.generation {
            return Err(HideBlocked::UnverifiedShellInventory);
        }
        let mut outputs = BTreeSet::new();
        let mut hwnds = BTreeSet::new();
        let mut saw_primary = false;
        let mut records = Vec::new();
        for bar in &inventory.bars {
            let id = bar.identity;
            let Some(monitor) = self.topology.get(id.output) else {
                return Err(HideBlocked::UnverifiedShellInventory);
            };
            if !bar.verified || id.hwnd == 0 || id.pid == 0 || id.thread == 0
                || id.process_birth == 0 || bar.primary != monitor.primary
                || !outputs.insert(id.output) || !hwnds.insert(id.hwnd) {
                return Err(HideBlocked::UnverifiedShellInventory);
            }
            saw_primary |= bar.primary;
            // Windows can be configured with no secondary native taskbar.
            records.push(*bar);
        }
        if !saw_primary { return Err(HideBlocked::UnverifiedShellInventory); }
        records.sort_by_key(|r| r.identity);
        let to_hide: Vec<_> = records.iter().filter(|r| r.original_visible)
            .map(|r| r.identity).collect();
        // An already-invisible external shell is not ours to claim or restore.
        if to_hide.is_empty() { return Err(HideBlocked::NothingOwnedToHide); }
        Ok(HidePlan {
            generation: self.generation,
            coverage_stamp: self.coverage_stamp(),
            records, to_hide,
        })
    }
    /// Commit only after native has written its journal and verified every
    /// requested mutation. A mismatched proof means fail-open restoration,
    /// never a claim that the native taskbar was hidden successfully.
    pub fn finish_full_hide(&mut self, plan: &HidePlan, proof: &NativeHideProof)
        -> CommitOutcome {
        let mut visible_results = proof.hidden.clone();
        visible_results.sort();
        let accepted = !self.closed
            && matches!(self.replacement, Replacement::NativeKept)
            && self.coverage().full_hide_eligible
            && plan.generation == self.generation && proof.generation == self.generation
            && self.coverage_stamp() == plan.coverage_stamp
            && proof.journal_verified && proof.native_state_verified
            && visible_results == plan.to_hide;
        if accepted {
            self.replacement = Replacement::FullHideActive { generation: self.generation };
            CommitOutcome { accepted: true, effects: Vec::new() }
        } else {
            self.replacement = Replacement::Suspended { restore_pending: true };
            CommitOutcome { accepted: false, effects: vec![Effect::RestoreOwnedTaskbars] }
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct NativeIdentity {
    pub hwnd: WindowId,
    pub pid: u32,
    pub thread: u32,
    /// Adapter-verified process creation token, to reject recycled PIDs.
    pub process_birth: u64,
    pub output: MonitorId,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NativeBar {
    pub identity: NativeIdentity,
    pub primary: bool,
    /// Same live Explorer executable/process/thread/window and monitor verified.
    pub verified: bool,
    pub original_visible: bool,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NativeInventory {
    pub generation: u64,
    /// All native taskbars have been confidently inventoried (not just one).
    pub complete: bool,
    pub bars: Vec<NativeBar>,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct HidePlan {
    generation: u64,
    coverage_stamp: Vec<(MonitorId, WindowId)>,
    records: Vec<NativeBar>,
    to_hide: Vec<NativeIdentity>,
}
impl HidePlan {
    pub fn generation(&self) -> u64 { self.generation }
    pub fn journal_records(&self) -> &[NativeBar] { &self.records }
    pub fn hide_targets(&self) -> &[NativeIdentity] { &self.to_hide }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HideBlocked {
    IncompleteCoverage,
    UnverifiedShellInventory,
    NothingOwnedToHide,
    ExplicitReactivationRequired,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NativeHideProof {
    pub generation: u64,
    pub journal_verified: bool,
    pub native_state_verified: bool,
    pub hidden: Vec<NativeIdentity>,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CommitOutcome {
    pub accepted: bool,
    pub effects: Vec<Effect>,
}

#[cfg(test)]
mod tests {
    use super::*;
    fn rect(left:i32,top:i32,right:i32,bottom:i32)->Rect {
        Rect {left,top,right,bottom}
    }
    fn monitor(id:MonitorId, path:Option<&str>, bounds:Rect, dpi:u32, primary:bool)->Monitor {
        Monitor {
            runtime_id:id,stable_path:path.map(str::to_owned),bounds,dpi,primary,
            policy:PanelPolicy::Enabled {edge:Edge::Bottom,height_dip:38},
        }
    }
    fn fixtures()->Vec<Monitor> {
        vec![
            monitor(1,Some("DISPLAY_TARGET_A"),rect(0,0,1920,1080),96,true),
            monitor(2,Some("DISPLAY_TARGET_B"),rect(-1600,-200,0,1000),144,false),
        ]
    }
    fn start()->HostModel {
        HostModel::start(Topology::new(fixtures()).unwrap()).0
    }
    fn evidence(host:&HostModel,output:MonitorId,hwnd:WindowId)->BarEvidence {
        let m=host.topology.get(output).unwrap();
        let PanelPolicy::Enabled{edge,..}=m.policy else {panic!("disabled fixture");};
        let mut r=proposed_rect(m.bounds,m.dpi,m.policy).unwrap();
        // Simulate an approved rectangle stacked above a native taskbar.
        if edge==Edge::Bottom{r.top-=20;r.bottom-=20;}
        BarEvidence {
            output,actual_monitor:output,hwnd,generation:host.generation(),rect:r,dpi:m.dpi,edge,
            owned:true,ready_property:true,visible:true,registered:true,painted:true,
        }
    }
    fn observe_ready(host:&mut HostModel,output:MonitorId,hwnd:WindowId) {
        let e=evidence(host,output,hwnd);
        assert_eq!(host.observe_bar(e).status,Observation::Accepted);
    }
    fn ready_host()->HostModel {
        let mut host=start();
        observe_ready(&mut host,1,10);
        observe_ready(&mut host,2,20);
        assert!(host.coverage().full_hide_eligible);
        host
    }
    fn native(output:MonitorId,hwnd:WindowId,primary:bool,visible:bool)->NativeBar {
        NativeBar{identity:NativeIdentity {hwnd,pid:42,thread:9,process_birth:1234,output},
            primary,verified:true,original_visible:visible}
    }
    fn inventory(host:&HostModel,bars:Vec<NativeBar>)->NativeInventory {
        NativeInventory { generation:host.generation(),complete:true,bars }
    }
    fn full_hide(host:&mut HostModel)->HidePlan {
        let plan=host.plan_full_hide(&inventory(host,vec![native(1,100,true,true),native(2,200,false,true)])).unwrap();
        let proof=NativeHideProof{generation:plan.generation(),journal_verified:true,native_state_verified:true,
            hidden:plan.hide_targets().to_vec()};
        assert!(host.finish_full_hide(&plan,&proof).accepted);
        plan
    }
    #[test]
    fn signed_geometry_and_checked_dpi_thickness() {
        let f=fixtures();
        assert_eq!(thickness_px(38,96),Some(38));
        assert_eq!(thickness_px(38,144),Some(57));
        assert_eq!(thickness_px(38,192),Some(76));
        assert_eq!(thickness_px(38,0),None);
        assert_eq!(thickness_px(u16::MAX,u32::MAX),None);
        assert_eq!(proposed_rect(f[1].bounds,144,f[1].policy),Some(rect(-1600,943,0,1000)));
        assert_eq!(proposed_rect(rect(0,i32::MAX-5,10,i32::MAX),96,PanelPolicy::Enabled{edge:Edge::Top,height_dip:38}),None);
        assert_eq!(proposed_rect(rect(0,i32::MIN,10,i32::MIN+5),96,PanelPolicy::Enabled{edge:Edge::Bottom,height_dip:38}),None);
    }
    #[test]
    fn topology_validation_and_stable_identity_are_distinct() {
        assert_eq!(Topology::new([]),Err(ModelError::EmptyTopology));
        let mut f=fixtures(); f[1].runtime_id=1;
        assert_eq!(Topology::new(f),Err(ModelError::DuplicateMonitor));
        let mut f=fixtures(); f[1].primary=true;
        assert_eq!(Topology::new(f),Err(ModelError::InvalidPrimary));
        let mut f=fixtures(); f[1].stable_path=Some("display_target_a".into());
        assert!(!Topology::new(f).unwrap().has_verified_extended_identity());
        let mut f=fixtures(); f[1].stable_path=None;
        assert!(!Topology::new(f).unwrap().has_verified_extended_identity());
        let mut f=fixtures(); f[1].bounds=rect(-20,0,1920,1080);
        assert!(!Topology::new(f).unwrap().has_verified_extended_identity());
    }
    #[test]
    fn one_ready_bar_per_monitor_and_no_hwnd_alias() {
        let (mut host,effects)=HostModel::start(Topology::new(fixtures()).unwrap());
        assert_eq!(effects,vec![Effect::CreateBar{output:1,generation:1},Effect::CreateBar{output:2,generation:1}]);
        assert_eq!(host.coverage().ready_outputs,0);
        observe_ready(&mut host,1,10);
        assert!(!host.coverage().all_enabled_ready);
        let duplicate=evidence(&host,2,10);
        assert_eq!(host.observe_bar(duplicate).status,Observation::DuplicateHwnd);
        assert!(!host.coverage().full_hide_eligible);
        observe_ready(&mut host,2,20);
        assert!(host.coverage().full_hide_eligible);
        let another=evidence(&host,2,21);
        assert_eq!(host.observe_bar(another).status,Observation::ExistingBarNotReleased);
        assert!(!host.coverage().full_hide_eligible);
    }
    #[test]
    fn invalid_current_bar_evidence_is_not_ready() {
        for variant in 0..8 {
            let mut host=ready_host();
            let mut bad=evidence(&host,2,20);
            match variant {
                0=>bad.actual_monitor=1,1=>bad.rect.right=100,
                2=>bad.dpi=96,3=>bad.visible=false,
                4=>bad.painted=false,5=>bad.registered=false,
                6=>bad.edge=Edge::Top,_=>bad.ready_property=false,
            }
            assert_eq!(host.observe_bar(bad).status,Observation::NotReady);
            assert!(!host.coverage().full_hide_eligible);
        }
        let mut host=ready_host();
        let mut foreign=evidence(&host,2,20);foreign.owned=false;
        assert_eq!(host.observe_bar(foreign).status,Observation::UnverifiedOwner);
        assert!(!host.coverage().full_hide_eligible);
    }
    #[test]
    fn intent_disabled_top_or_unknown_outputs_block_full_hide() {
        for variant in 0..3 {
            let mut f=fixtures();
            match variant {
                0=>f[1].policy=PanelPolicy::Disabled,
                1=>f[1].policy=PanelPolicy::Enabled{edge:Edge::Top,height_dip:38},
                _=>f[1].stable_path=None,
            }
            let mut host=HostModel::start(Topology::new(f).unwrap()).0;
            observe_ready(&mut host,1,10);
            if variant!=0 {observe_ready(&mut host,2,20);}
            assert!(host.coverage().all_enabled_ready);
            assert!(!host.coverage().full_hide_eligible);
            assert_eq!(host.plan_full_hide(&inventory(&host,vec![native(1,100,true,true)])),Err(HideBlocked::IncompleteCoverage));
        }
    }
    #[test]
    fn coalescing_and_stale_generation_after_concurrent_hotplug() {
        let mut host=ready_host();
        assert_eq!(host.queue(Event::DisplayChanged).unwrap(),vec![Effect::RevokeCoverage{generation:2},Effect::WakeHost]);
        assert_eq!(host.queue(Event::DpiChanged(2)).unwrap(),vec![]);
        assert_eq!(host.queue(Event::ExplorerRestarted).unwrap(),vec![]);
        assert!(!host.coverage().all_enabled_ready);
        let first=host.drain_work();
        assert!(first.topology_refresh&&first.reregister);
        assert_eq!(first.generation,2);
        // A new event after the work was drained invalidates the first snapshot,
        // and must not lose pending Explorer re-registration.
        host.queue(Event::DisplayChanged).unwrap();
        let second=host.drain_work();
        assert!(second.reregister);
        assert_eq!(second.generation,3);
        assert_eq!(host.apply_topology(&first,Topology::new(fixtures()).unwrap()),Err(ModelError::StaleGeneration));
        let old=evidence(&host,1,10);
        assert_eq!(host.observe_bar(BarEvidence{generation:1,..old}).status,Observation::Stale);
        let effects=host.apply_topology(&second,Topology::new(fixtures()).unwrap()).unwrap();
        assert_eq!(effects,vec![
            Effect::RefreshBar{output:1,hwnd:10,generation:3,reregister:true},
            Effect::RefreshBar{output:2,hwnd:20,generation:3,reregister:true}]);
        assert_eq!(host.coverage().ready_outputs,0);
        observe_ready(&mut host,1,10);observe_ready(&mut host,2,20);
        assert!(host.coverage().full_hide_eligible);
    }
    #[test]
    fn topology_reconciliation_releases_before_creation_and_retains_identity() {
        let mut host=ready_host();
        host.queue(Event::DisplayChanged).unwrap();
        let work=host.drain_work();
        let mut next=fixtures();next.pop();
        next.push(monitor(3,Some("TARGET_C"),rect(1920,0,3840,1080),192,false));
        let effects=host.apply_topology(&work,Topology::new(next).unwrap()).unwrap();
        assert_eq!(effects,vec![
            Effect::ReleaseOwnedBar{output:2,hwnd:20},
            Effect::RefreshBar{output:1,hwnd:10,generation:2,reregister:false},
            Effect::CreateBar{output:3,generation:2}]);
        assert!(!host.coverage().full_hide_eligible);
        observe_ready(&mut host,1,10);observe_ready(&mut host,3,30);
        assert!(host.coverage().full_hide_eligible);
    }
    #[test]
    fn recycled_runtime_monitor_id_is_not_stable_identity() {
        let mut host=ready_host();
        host.queue(Event::DisplayChanged).unwrap();
        let work=host.drain_work();
        let mut next=fixtures();next[1].stable_path=Some("DIFFERENT_TARGET".into());
        let effects=host.apply_topology(&work,Topology::new(next).unwrap()).unwrap();
        assert!(effects.contains(&Effect::ReleaseOwnedBar{output:2,hwnd:20}));
        assert!(effects.contains(&Effect::CreateBar{output:2,generation:2}));
        assert!(!effects.contains(&Effect::RefreshBar{output:2,hwnd:20,generation:2,reregister:false}));
    }
    #[test]
    fn paint_events_coalesce_locally_and_position_notice_does_not_loop() {
        let mut host=ready_host();
        assert_eq!(host.queue(Event::HoverChanged(2)).unwrap(),vec![Effect::WakeHost]);
        assert_eq!(host.queue(Event::HoverChanged(2)).unwrap(),vec![]);
        let work=host.drain_work();
        assert_eq!(work.repaint,BTreeSet::from([2]));
        assert!(!work.topology_refresh);
        host.queue(Event::ClockTick).unwrap();
        host.queue(Event::StatusChanged).unwrap();
        let work=host.drain_work();
        assert_eq!(work.repaint,BTreeSet::from([1,2]));
        assert_eq!(host.queue(Event::PositionNotice(2)).unwrap(),vec![Effect::WakeHost]);
        assert!(!host.coverage().full_hide_eligible);
        assert_eq!(host.generation(),1);
        assert_eq!(host.drain_work().geometry_checks,BTreeSet::from([2]));
        observe_ready(&mut host,2,20);
        assert!(host.coverage().full_hide_eligible);
        assert_eq!(host.generation(),1);
    }
    #[test]
    fn shell_inventory_requires_exact_coverage_but_secondary_may_be_absent() {
        let host=ready_host();
        let p=native(1,100,true,true);
        let s=native(2,200,false,true);
        let only_primary=host.plan_full_hide(&inventory(&host,vec![p])).unwrap();
        assert_eq!(only_primary.hide_targets(),&[p.identity]);
        let both=host.plan_full_hide(&inventory(&host,vec![p,s])).unwrap();
        assert_eq!(both.hide_targets(),&[p.identity,s.identity]);
        let hidden=NativeBar{original_visible:false,..s};
        let keep_hidden=host.plan_full_hide(&inventory(&host,vec![p,hidden])).unwrap();
        assert_eq!(keep_hidden.hide_targets(),&[p.identity]);
        assert_eq!(keep_hidden.journal_records().len(),2);
        let wrong=NativeBar{verified:false,..s};
        assert_eq!(host.plan_full_hide(&inventory(&host,vec![p,wrong])),Err(HideBlocked::UnverifiedShellInventory));
        assert_eq!(host.plan_full_hide(&inventory(&host,vec![s])),Err(HideBlocked::UnverifiedShellInventory));
        assert_eq!(host.plan_full_hide(&inventory(&host,vec![p,p])),Err(HideBlocked::UnverifiedShellInventory));
        let incomplete=NativeInventory{complete:false,..inventory(&host,vec![p])};
        assert_eq!(host.plan_full_hide(&incomplete),Err(HideBlocked::UnverifiedShellInventory));
    }
    #[test]
    fn partial_hide_proof_requests_restoration_and_no_silent_rehide() {
        let mut host=ready_host();
        let p=native(1,100,true,true);let s=native(2,200,false,true);
        let plan=host.plan_full_hide(&inventory(&host,vec![p,s])).unwrap();
        let outcome=host.finish_full_hide(&plan,&NativeHideProof{generation:1,journal_verified:true,
            native_state_verified:true,hidden:vec![p.identity]});
        assert_eq!(outcome,CommitOutcome{accepted:false,effects:vec![Effect::RestoreOwnedTaskbars]});
        assert_eq!(host.replacement(),Replacement::Suspended{restore_pending:true});
        assert_eq!(host.rearm_after_user_activation(),Err(ModelError::RestorationPending));
        host.acknowledge_native_restore(true);
        assert_eq!(host.plan_full_hide(&inventory(&host,vec![p,s])),Err(HideBlocked::ExplicitReactivationRequired));
        host.rearm_after_user_activation().unwrap();
        assert!(host.plan_full_hide(&inventory(&host,vec![p,s])).is_ok());
    }
    #[test]
    fn coverage_loss_after_full_hide_restores_once_even_with_event_storm() {
        let mut host=ready_host();
        full_hide(&mut host);
        assert_eq!(host.replacement(),Replacement::FullHideActive{generation:1});
        let first=host.queue(Event::DisplayChanged).unwrap();
        assert_eq!(first,vec![Effect::RevokeCoverage{generation:2},Effect::RestoreOwnedTaskbars,Effect::WakeHost]);
        assert_eq!(host.queue(Event::ExplorerRestarted).unwrap(),vec![]);
        let work=host.drain_work();host.apply_topology(&work,Topology::new(fixtures()).unwrap()).unwrap();
        observe_ready(&mut host,1,10);observe_ready(&mut host,2,20);
        assert!(host.coverage().full_hide_eligible);
        assert_eq!(host.replacement(),Replacement::Suspended{restore_pending:true});
        host.acknowledge_native_restore(true);
        assert_eq!(host.replacement(),Replacement::Suspended{restore_pending:false});
    }
    #[test]
    fn normal_position_echo_does_not_restore_while_native_hide_active() {
        let mut host=ready_host();full_hide(&mut host);
        assert_eq!(host.queue(Event::PositionNotice(2)).unwrap(),vec![Effect::WakeHost]);
        host.drain_work();
        let unchanged=evidence(&host,2,20);
        assert!(host.observe_bar(unchanged).effects.is_empty());
        assert_eq!(host.replacement(),Replacement::FullHideActive{generation:1});
        let bad=BarEvidence{painted:false,..unchanged};
        assert_eq!(host.observe_bar(bad).effects,vec![Effect::RevokeCoverage{generation:1},Effect::RestoreOwnedTaskbars]);
    }
    #[test]
    fn stale_hide_plan_after_topology_change_never_commits() {
        let mut host=ready_host();let p=native(1,100,true,true);
        let plan=host.plan_full_hide(&inventory(&host,vec![p])).unwrap();
        host.queue(Event::DisplayChanged).unwrap();
        let outcome=host.finish_full_hide(&plan,&NativeHideProof{generation:1,journal_verified:true,
            native_state_verified:true,hidden:vec![p.identity]});
        assert!(!outcome.accepted);
        assert_eq!(outcome.effects,vec![Effect::RestoreOwnedTaskbars]);
    }
    #[test]
    fn cleanup_releases_before_orphan_recovery_and_never_forces_apps() {
        let mut host=ready_host();full_hide(&mut host);
        assert_eq!(host.queue(Event::ControllerExited).unwrap(),vec![
            Effect::RevokeCoverage{generation:1},
            Effect::ReleaseOwnedBar{output:1,hwnd:10},Effect::ReleaseOwnedBar{output:2,hwnd:20},
            Effect::DropHost,Effect::RecoverTaskbarIfOrphan]);
        assert_eq!(host.queue(Event::ClockTick),Err(ModelError::Closed));
        assert!(!host.coverage().full_hide_eligible);
        let mut normal=ready_host();full_hide(&mut normal);
        let effects=normal.queue(Event::Stop).unwrap();
        assert!(effects.contains(&Effect::RestoreOwnedTaskbars));
        assert_eq!(effects.last(),Some(&Effect::DropHost));
        assert!(!effects.contains(&Effect::RecoverTaskbarIfOrphan));
    }
}
