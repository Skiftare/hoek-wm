//! Pure, local-only Hoek protocol model proposal (2.x).
//!
//! No transport, deserialization, OS calls, remote endpoints, execution, or
//! native window access. A future authenticated transport assigns Roles;
//! a future manager owns snapshots and native mutations. The typed boundary
//! here validates already decoded data. A wire decoder must cap bytes and
//! allocations *before* constructing these values.
//!
//! Authorization is an admission decision, not a native ownership proof or
//! user consent. The manager must still check live peer/session, secure input
//! desktop, maintenance state, HWND ownership and actual native membership at
//! execution. No IPC operation can supply arbitrary HWND, path, argv or code.
//! Source-only; not wired into the current release.
#![forbid(unsafe_code)]

use std::collections::{BTreeSet, VecDeque};
use std::sync::Arc;

pub const PROTOCOL_MAJOR: u16 = 2;
pub const PROTOCOL_MINOR: u16 = 0;
pub const MAX_DESKTOPS: usize = 256;
pub const MAX_MONITORS: usize = 16;
pub const MAX_THEMES: usize = 32;
pub const MAX_THEME_ID_BYTES: usize = 64;
pub const MAX_EVENT_BUFFER: usize = 8;
pub const MAX_SLOT: u8 = 9;
pub const MAX_RESIZE_DELTA: i16 = 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProtocolError {
    UnsupportedVersion,
    InvalidVersionRange,
    UnknownCapability,
    NoCapability,
    InvalidId,
    InvalidThemeId,
    TooManyDesktops,
    TooManyMonitors,
    TooManyThemes,
    DuplicateId,
    InvalidCatalog,
    InvalidFocus,
    InvalidHealth,
    InvalidSettings,
    StaleSettings,
    InvalidRequestId,
    DuplicateOrOldRequest,
    MissingContext,
    StaleContext,
    InvalidCommand,
    UnknownTarget,
    Inactive,
    UnsafeState,
    NoSelectedWindow,
    CounterExhausted,
    InvalidCapacity,
    StaleSnapshot,
}

macro_rules! opaque_id {
    ($name:ident) => {
        #[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Ord, PartialOrd)]
        pub struct $name(u128);
        impl $name {
            pub fn new(value: u128) -> Result<Self, ProtocolError> {
                if value == 0 { Err(ProtocolError::InvalidId) } else { Ok(Self(value)) }
            }
            pub fn get(self) -> u128 { self.0 }
        }
    };
}
// Session-lifetime opaque IDs assigned by the manager. These are deliberately
// distinct from HWNDs, PIDs and Windows virtual desktop GUIDs.
opaque_id!(InstanceId);
opaque_id!(DesktopKey);
opaque_id!(MonitorKey);
opaque_id!(WindowKey);

#[derive(Clone, Debug, Eq, PartialEq, Hash, Ord, PartialOrd)]
pub struct ThemeId(String);
impl ThemeId {
    /// An inert identifier, never a path, URL, shell expression or filename.
    /// No whitespace, slashes, escapes, empty dot components or traversal.
    pub fn new(value: &str) -> Result<Self, ProtocolError> {
        if value.is_empty() || value.len() > MAX_THEME_ID_BYTES ||
            value.split('.').any(|part| part.is_empty() ||
                !part.as_bytes()[0].is_ascii_lowercase() ||
                !part.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_'))
        {
            return Err(ProtocolError::InvalidThemeId);
        }
        Ok(Self(value.to_owned()))
    }
    pub fn as_str(&self) -> &str { &self.0 }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Phase { Inactive, Starting, Active, Deactivating, RecoveryRequired }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Availability { Verified, Unknown, Unsupported }

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DesktopCatalog {
    pub availability: Availability,
    /// Real current order; no synthetic vacant slots.
    pub ordered: Vec<DesktopKey>,
    pub active: Option<DesktopKey>,
}
impl DesktopCatalog {
    pub fn index(&self, id: DesktopKey) -> Option<usize> {
        self.ordered.iter().position(|&x| x == id).map(|i| i + 1)
    }
    fn validate(&self) -> Result<(), ProtocolError> {
        if self.ordered.len() > MAX_DESKTOPS { return Err(ProtocolError::TooManyDesktops); }
        if self.ordered.iter().copied().collect::<BTreeSet<_>>().len() != self.ordered.len() {
            return Err(ProtocolError::DuplicateId);
        }
        match self.availability {
            Availability::Verified if !self.ordered.is_empty() &&
                self.active.is_some_and(|id| self.index(id).is_some()) => Ok(()),
            Availability::Unknown | Availability::Unsupported if self.ordered.is_empty() && self.active.is_none() => Ok(()),
            _ => Err(ProtocolError::InvalidCatalog),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MonitorSummary {
    pub id: MonitorKey,
    pub managed_count: u16,
    /// The actual user-focused, owned tile, not a raw HWND or stale layout selection.
    pub focused: Option<WindowKey>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SettingsMetadata {
    /// Manager-owned config/catalog generation, nonzero and monotonically
    /// increasing within this instance when any metadata changes.
    pub revision: u64,
    pub current_theme: ThemeId,
    pub available_themes: Vec<ThemeId>,
}
impl SettingsMetadata {
    fn validate(&self) -> Result<(), ProtocolError> {
        if self.available_themes.len() > MAX_THEMES { return Err(ProtocolError::TooManyThemes); }
        if self.revision == 0 || !self.available_themes.contains(&self.current_theme) {
            return Err(ProtocolError::InvalidSettings);
        }
        if self.available_themes.iter().collect::<BTreeSet<_>>().len() != self.available_themes.len() {
            return Err(ProtocolError::DuplicateId);
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SnapshotData {
    pub phase: Phase,
    pub desktops: DesktopCatalog,
    pub monitors: Vec<MonitorSummary>,
    pub active_monitor: Option<MonitorKey>,
    /// Normal input desktop/safe input session known, not a claim that the
    /// current low-level keyboard hook delivered every event.
    pub input_available: bool,
    pub maintenance: bool,
    /// Unresolved recovery, not routine active geometry ownership records.
    pub recovery_pending: bool,
    pub settings: SettingsMetadata,
}
impl SnapshotData {
    pub fn validate(&self) -> Result<(), ProtocolError> {
        self.desktops.validate()?;
        self.settings.validate()?;
        if self.monitors.len() > MAX_MONITORS { return Err(ProtocolError::TooManyMonitors); }
        if self.monitors.iter().map(|m| m.id).collect::<BTreeSet<_>>().len() != self.monitors.len() {
            return Err(ProtocolError::DuplicateId);
        }
        if self.active_monitor.is_some_and(|id| !self.monitors.iter().any(|m| m.id == id)) {
            return Err(ProtocolError::InvalidFocus);
        }
        // Exactly one actual user focus is possible across all monitors.
        // Unknown/unsupported desktop state cannot advertise an owned focus.
        if self.monitors.iter().any(|m| m.focused.is_some() &&
            (Some(m.id) != self.active_monitor || m.managed_count == 0 ||
             self.desktops.availability != Availability::Verified || self.phase != Phase::Active)) {
            return Err(ProtocolError::InvalidFocus);
        }
        if self.input_available &&
            (self.phase != Phase::Active || self.maintenance || self.recovery_pending ||
             self.desktops.availability != Availability::Verified) {
            return Err(ProtocolError::InvalidHealth);
        }
        Ok(())
    }
    pub fn focused(&self) -> Option<WindowKey> {
        self.active_monitor.and_then(|id| self.monitors.iter().find(|m| m.id == id)?.focused)
    }
    fn same_context(&self, other: &Self) -> bool {
        self.phase == other.phase && self.desktops == other.desktops &&
        self.monitors == other.monitors && self.active_monitor == other.active_monitor &&
        self.input_available == other.input_available && self.maintenance == other.maintenance &&
        self.recovery_pending == other.recovery_pending
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ContextStamp {
    instance: InstanceId,
    epoch: u64,
}
impl ContextStamp {
    pub fn new(instance: InstanceId, epoch: u64) -> Result<Self, ProtocolError> {
        if epoch == 0 { Err(ProtocolError::InvalidId) } else { Ok(Self { instance, epoch }) }
    }
    pub fn instance(self) -> InstanceId { self.instance }
    pub fn epoch(self) -> u64 { self.epoch }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Snapshot {
    revision: u64,
    context: ContextStamp,
    data: SnapshotData,
}
impl Snapshot {
    pub fn revision(&self) -> u64 { self.revision }
    pub fn context(&self) -> ContextStamp { self.context }
    pub fn instance(&self) -> InstanceId { self.context.instance }
    pub fn data(&self) -> &SnapshotData { &self.data }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ContextChange {
    Detect,
    /// Manager changed layout topology, camera or selected identity not
    /// fully represented in the redacted snapshot. Invalidate queued commands
    /// even if the public fields are otherwise identical.
    Invalidate,
}

pub struct Publisher { current: Arc<Snapshot> }
impl Publisher {
    pub fn new(instance: InstanceId, data: SnapshotData) -> Result<Self, ProtocolError> {
        data.validate()?;
        Ok(Self { current: Arc::new(Snapshot {
            revision: 1, context: ContextStamp { instance, epoch: 1 }, data,
        }) })
    }
    pub fn current(&self) -> Arc<Snapshot> { Arc::clone(&self.current) }
    /// Called only by the authoritative manager. No event for unchanged data;
    /// revision and context never wrap. State replacement is atomic from the
    /// perspective of a single owner; share the returned immutable snapshot.
    pub fn publish(&mut self, data: SnapshotData, change: ContextChange)
        -> Result<Option<Arc<Snapshot>>, ProtocolError>
    {
        data.validate()?;
        let old = &self.current;
        if data.settings.revision < old.data.settings.revision ||
            (data.settings != old.data.settings && data.settings.revision == old.data.settings.revision) {
            return Err(ProtocolError::StaleSettings);
        }
        let context_changed = change == ContextChange::Invalidate || !old.data.same_context(&data);
        if !context_changed && old.data == data { return Ok(None); }
        let revision = old.revision.checked_add(1).ok_or(ProtocolError::CounterExhausted)?;
        let epoch = if context_changed {
            old.context.epoch.checked_add(1).ok_or(ProtocolError::CounterExhausted)?
        } else { old.context.epoch };
        let next = Arc::new(Snapshot {
            revision, context: ContextStamp { instance: old.context.instance, epoch }, data,
        });
        self.current = Arc::clone(&next);
        Ok(Some(next))
    }
}

/// Granted by the future authenticated local transport, never trusted from
/// the client's hello payload. Unverified clients do not get a Session.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GrantedRole { Reader, BuiltInPanel, BuiltInHub, BuiltInCli }

pub const CAP_STATUS: u16 = 1 << 0;
pub const CAP_SUBSCRIBE: u16 = 1 << 1;
pub const CAP_SELECT_DESKTOP: u16 = 1 << 2;
pub const CAP_LAYOUT: u16 = 1 << 3;
pub const CAP_JUMP_SLOT: u16 = 1 << 4;
pub const CAP_SEND_FOCUSED: u16 = 1 << 5;
pub const CAP_THEME_METADATA: u16 = 1 << 6;
pub const CAP_DEACTIVATE: u16 = 1 << 7;
pub const KNOWN_CAPABILITIES: u16 = CAP_STATUS | CAP_SUBSCRIBE | CAP_SELECT_DESKTOP |
    CAP_LAYOUT | CAP_JUMP_SLOT | CAP_SEND_FOCUSED | CAP_THEME_METADATA | CAP_DEACTIVATE;

impl GrantedRole {
    fn capabilities(self) -> u16 {
        match self {
            Self::Reader => CAP_STATUS | CAP_SUBSCRIBE,
            Self::BuiltInPanel => CAP_STATUS | CAP_SUBSCRIBE | CAP_SELECT_DESKTOP,
            Self::BuiltInCli => KNOWN_CAPABILITIES & !CAP_THEME_METADATA,
            Self::BuiltInHub => KNOWN_CAPABILITIES,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Hello {
    pub major: u16,
    pub min_minor: u16,
    pub max_minor: u16,
    pub requested_capabilities: u16,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Negotiated {
    pub major: u16,
    pub minor: u16,
    pub capabilities: u16,
}

pub struct Session {
    instance: InstanceId,
    negotiated: Negotiated,
    last_request_id: u64,
}
impl Session {
    pub fn negotiate(hello: Hello, role: GrantedRole, instance: InstanceId) -> Result<Self, ProtocolError> {
        if hello.min_minor > hello.max_minor { return Err(ProtocolError::InvalidVersionRange); }
        if hello.major != PROTOCOL_MAJOR || hello.min_minor > PROTOCOL_MINOR {
            return Err(ProtocolError::UnsupportedVersion);
        }
        if hello.requested_capabilities & !KNOWN_CAPABILITIES != 0 { return Err(ProtocolError::UnknownCapability); }
        let granted = hello.requested_capabilities & role.capabilities();
        if granted == 0 { return Err(ProtocolError::NoCapability); }
        Ok(Self {
            instance,
            negotiated: Negotiated {
                major: PROTOCOL_MAJOR,
                minor: hello.max_minor.min(PROTOCOL_MINOR),
                capabilities: granted,
            },
            last_request_id: 0,
        })
    }
    pub fn negotiated(&self) -> Negotiated { self.negotiated }
    pub fn permits_status(&self) -> bool { self.negotiated.capabilities & CAP_STATUS != 0 }
    pub fn permits_subscription(&self) -> bool { self.negotiated.capabilities & CAP_SUBSCRIBE != 0 }

    /// Request IDs are strictly increasing on this connection, including
    /// rejected requests. No automatic replay/dedup after reconnection.
    /// Status/subscription framing, pending queue caps and rate limits belong
    /// to the transport/coordinator; this model handles command admission.
    pub fn authorize(&mut self, request: Request, current: &Snapshot) -> Result<AuthorizedCommand, ProtocolError> {
        if request.id == 0 { return Err(ProtocolError::InvalidRequestId); }
        if request.id <= self.last_request_id { return Err(ProtocolError::DuplicateOrOldRequest); }
        self.last_request_id = request.id;
        validate_command(self.instance, self.negotiated.capabilities, &request, current)?;
        Ok(AuthorizedCommand { instance: self.instance, capabilities: self.negotiated.capabilities, request })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Direction { Left, Right, Up, Down }

/// Closed, finite allowlist. No arbitrary native handles, shell requests,
/// file paths, URLs, application launches, input capture, delete-desktop,
/// raw arguments, or theme code.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Command {
    Focus(Direction),
    MoveFocused(Direction),
    StackFocused(Direction),
    UnstackFocused,
    ResizeFocused { delta_px: i16 },
    ToggleFloatFocused,
    SelectDesktop { target: DesktopKey },
    /// Explicit owner jump can ask the OS adapter to create actual slots.
    JumpToSlot { slot: u8 },
    SendFocusedToDesktop { target: DesktopKey },
    /// Selection metadata only, restricted to configured trusted catalog.
    /// Actual settings update is a separately validated owner-approved hub action.
    ChooseTheme { id: ThemeId, expected_settings_revision: u64 },
    Deactivate,
}
impl Command {
    fn capability(&self) -> u16 {
        match self {
            Self::Focus(_) | Self::MoveFocused(_) | Self::StackFocused(_) | Self::UnstackFocused |
                Self::ResizeFocused { .. } | Self::ToggleFloatFocused => CAP_LAYOUT,
            Self::SelectDesktop { .. } => CAP_SELECT_DESKTOP,
            Self::JumpToSlot { .. } => CAP_JUMP_SLOT,
            Self::SendFocusedToDesktop { .. } => CAP_SEND_FOCUSED,
            Self::ChooseTheme { .. } => CAP_THEME_METADATA,
            Self::Deactivate => CAP_DEACTIVATE,
        }
    }
    fn needs_context(&self) -> bool {
        !matches!(self, Self::ChooseTheme { .. } | Self::Deactivate)
    }
    fn needs_focus(&self) -> bool {
        matches!(self, Self::Focus(_) | Self::MoveFocused(_) | Self::StackFocused(_) |
            Self::UnstackFocused | Self::ResizeFocused { .. } | Self::ToggleFloatFocused |
            Self::SendFocusedToDesktop { .. })
    }
    fn validate_shape(&self) -> Result<(), ProtocolError> {
        match self {
            Self::StackFocused(Direction::Up | Direction::Down) => Err(ProtocolError::InvalidCommand),
            Self::ResizeFocused { delta_px } if *delta_px == 0 || delta_px.unsigned_abs() > MAX_RESIZE_DELTA as u16 =>
                Err(ProtocolError::InvalidCommand),
            Self::JumpToSlot { slot } if !(1..=MAX_SLOT).contains(slot) => Err(ProtocolError::InvalidCommand),
            Self::ChooseTheme { expected_settings_revision: 0, .. } => Err(ProtocolError::InvalidCommand),
            _ => Ok(()),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Request {
    pub id: u64,
    pub expected_context: Option<ContextStamp>,
    pub command: Command,
}

fn validate_command(instance: InstanceId, capabilities: u16, request: &Request, current: &Snapshot)
    -> Result<(), ProtocolError>
{
    if instance != current.instance() { return Err(ProtocolError::StaleContext); }
    let command = &request.command;
    if capabilities & command.capability() == 0 { return Err(ProtocolError::NoCapability); }
    command.validate_shape()?;
    match request.expected_context {
        Some(stamp) if stamp != current.context => return Err(ProtocolError::StaleContext),
        None if command.needs_context() => return Err(ProtocolError::MissingContext),
        _ => {}
    }
    let data = &current.data;
    match command {
        Command::Deactivate => {
            // Graceful shutdown request only, not a forced close or recovery
            // bypass. Real supervisor retains independent Deactivate/Recover.
            return if matches!(data.phase, Phase::Active | Phase::Starting) {
                Ok(())
            } else { Err(ProtocolError::Inactive) };
        }
        Command::ChooseTheme { id, expected_settings_revision } => {
            if !matches!(data.phase, Phase::Active | Phase::Inactive) {
                return Err(ProtocolError::Inactive);
            }
            if data.maintenance || data.recovery_pending { return Err(ProtocolError::UnsafeState); }
            if *expected_settings_revision != data.settings.revision { return Err(ProtocolError::StaleSettings); }
            return if data.settings.available_themes.contains(id) { Ok(()) }
                else { Err(ProtocolError::UnknownTarget) };
        }
        _ => {}
    }
    if data.phase != Phase::Active { return Err(ProtocolError::Inactive); }
    if !data.input_available || data.maintenance || data.recovery_pending ||
        data.desktops.availability != Availability::Verified {
        return Err(ProtocolError::UnsafeState);
    }
    if command.needs_focus() && data.focused().is_none() {
        return Err(ProtocolError::NoSelectedWindow);
    }
    if let Command::SelectDesktop { target } | Command::SendFocusedToDesktop { target } = command {
        if data.desktops.index(*target).is_none() { return Err(ProtocolError::UnknownTarget); }
    }
    Ok(())
}

/// Non-Clone, single-use *admission ticket*. A queue owns it and consumes
/// it at dispatch, checking the most recent manager snapshot. The transport
/// must separately drop tickets from disconnected/revoked peers, and native
/// action methods independently check actual ownership/session/current GUID.
#[derive(Debug)]
pub struct AuthorizedCommand {
    instance: InstanceId,
    capabilities: u16,
    request: Request,
}
impl AuthorizedCommand {
    pub fn request_id(&self) -> u64 { self.request.id }
    pub fn resolve(self, current: &Snapshot) -> Result<Command, ProtocolError> {
        validate_command(self.instance, self.capabilities, &self.request, current)?;
        Ok(self.request.command)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RevisionRef { pub instance: InstanceId, pub revision: u64 }
impl From<&Snapshot> for RevisionRef {
    fn from(s: &Snapshot) -> Self { Self { instance: s.instance(), revision: s.revision } }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Event {
    Snapshot(Arc<Snapshot>),
    /// Lost continuity: client must fetch/subscribe to fresh authority.
    /// This is not a partial snapshot or a native mutation outcome.
    ResyncRequired(RevisionRef),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PushOutcome { Queued, IgnoredOld, ResyncRequired }

/// Bounded per-subscription state events. Initial subscribe and registration
/// must happen in one manager-thread step. Never put command outcomes in this
/// coalescible queue. After a gap or overflow, drop queued snapshots, emit
/// exactly one resync marker and wait for an explicit fresh snapshot.
pub struct EventBuffer {
    capacity: usize,
    events: VecDeque<Event>,
    last_seen: RevisionRef,
    desynced: bool,
}
impl EventBuffer {
    pub fn subscribe(initial: Arc<Snapshot>, capacity: usize) -> Result<Self, ProtocolError> {
        if capacity == 0 || capacity > MAX_EVENT_BUFFER { return Err(ProtocolError::InvalidCapacity); }
        let last_seen = initial.as_ref().into();
        let mut events = VecDeque::with_capacity(capacity);
        events.push_back(Event::Snapshot(initial));
        Ok(Self { capacity, events, last_seen, desynced: false })
    }
    pub fn len(&self) -> usize { self.events.len() }
    pub fn is_empty(&self) -> bool { self.events.is_empty() }
    pub fn needs_resync(&self) -> bool { self.desynced }
    pub fn pop(&mut self) -> Option<Event> { self.events.pop_front() }

    pub fn push(&mut self, next: Arc<Snapshot>) -> PushOutcome {
        let marker = RevisionRef::from(next.as_ref());
        if marker.instance == self.last_seen.instance && marker.revision <= self.last_seen.revision {
            return PushOutcome::IgnoredOld;
        }
        let contiguous = marker.instance == self.last_seen.instance &&
            self.last_seen.revision.checked_add(1) == Some(marker.revision);
        self.last_seen = marker;
        if self.desynced {
            // If not yet sent, update the single marker to the latest revision.
            // If already sent, don't emit repeated warnings or grow memory.
            if let Some(Event::ResyncRequired(existing)) = self.events.front_mut() { *existing = marker; }
            return PushOutcome::ResyncRequired;
        }
        if !contiguous || self.events.len() >= self.capacity {
            self.events.clear();
            self.events.push_back(Event::ResyncRequired(marker));
            self.desynced = true;
            return PushOutcome::ResyncRequired;
        }
        self.events.push_back(Event::Snapshot(next));
        PushOutcome::Queued
    }

    /// Called only with the current authoritative snapshot, not data from a
    /// client. Same-instance older revisions cannot reset the stream. A new
    /// instance necessarily starts a fresh stream.
    pub fn resync(&mut self, latest: Arc<Snapshot>) -> Result<(), ProtocolError> {
        let marker = RevisionRef::from(latest.as_ref());
        if marker.instance == self.last_seen.instance && marker.revision < self.last_seen.revision {
            return Err(ProtocolError::StaleSnapshot);
        }
        self.events.clear();
        self.events.push_back(Event::Snapshot(latest));
        self.last_seen = marker;
        self.desynced = false;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn instance(n: u128) -> InstanceId { InstanceId::new(n).unwrap() }
    fn desk(n: u128) -> DesktopKey { DesktopKey::new(n).unwrap() }
    fn mon(n: u128) -> MonitorKey { MonitorKey::new(n).unwrap() }
    fn win(n: u128) -> WindowKey { WindowKey::new(n).unwrap() }
    fn theme(s: &str) -> ThemeId { ThemeId::new(s).unwrap() }
    fn data() -> SnapshotData {
        SnapshotData {
            phase: Phase::Active,
            desktops: DesktopCatalog {
                availability: Availability::Verified, ordered: vec![desk(1), desk(2)], active: Some(desk(1)),
            },
            monitors: vec![MonitorSummary { id: mon(1), managed_count: 2, focused: Some(win(1)) }],
            active_monitor: Some(mon(1)), input_available: true, maintenance: false, recovery_pending: false,
            settings: SettingsMetadata { revision: 1, current_theme: theme("hoek.square"),
                available_themes: vec![theme("hoek.square"), theme("owner.dark")] },
        }
    }
    fn hello() -> Hello {
        Hello { major: PROTOCOL_MAJOR, min_minor: 0, max_minor: 10, requested_capabilities: KNOWN_CAPABILITIES }
    }
    fn session(role: GrantedRole) -> Session { Session::negotiate(hello(), role, instance(1)).unwrap() }
    fn command(id: u64, current: &Snapshot, command: Command) -> Request {
        Request { id, expected_context: Some(current.context()), command }
    }
    fn unstamped(id: u64, command: Command) -> Request { Request { id, expected_context: None, command } }

    #[test]
    fn bounded_opaque_and_theme_identifiers() {
        assert_eq!(InstanceId::new(0), Err(ProtocolError::InvalidId));
        assert_eq!(DesktopKey::new(0), Err(ProtocolError::InvalidId));
        assert_eq!(MonitorKey::new(0), Err(ProtocolError::InvalidId));
        assert_eq!(WindowKey::new(0), Err(ProtocolError::InvalidId));
        assert_eq!(ContextStamp::new(instance(1), 0), Err(ProtocolError::InvalidId));
        for s in ["", ".", "..", "a..b", "A", "a/b", "a\\b", "a b", "a:b", "a\0b", "a.cfg.exe", "file://x"] {
            // Several dots or an extension-like identifier is still inert;
            // it never becomes a filesystem path. Others are invalid.
            if s == "a.cfg.exe" { assert!(ThemeId::new(s).is_ok()); }
            else { assert_eq!(ThemeId::new(s), Err(ProtocolError::InvalidThemeId)); }
        }
        assert!(ThemeId::new(&"a".repeat(MAX_THEME_ID_BYTES)).is_ok());
        assert_eq!(ThemeId::new(&"a".repeat(MAX_THEME_ID_BYTES + 1)), Err(ProtocolError::InvalidThemeId));
    }

    #[test]
    fn catalog_exact_order_and_bounds() {
        let mut d = data();
        assert_eq!(d.validate(), Ok(()));
        d.desktops.ordered = (1..=MAX_DESKTOPS as u128).map(desk).collect();
        d.desktops.active = Some(desk(MAX_DESKTOPS as u128));
        assert_eq!(d.desktops.index(desk(MAX_DESKTOPS as u128)), Some(MAX_DESKTOPS));
        assert_eq!(d.validate(), Ok(()));
        d.desktops.ordered.push(desk(MAX_DESKTOPS as u128 + 1));
        assert_eq!(d.validate(), Err(ProtocolError::TooManyDesktops));
        d.desktops.ordered = vec![desk(1), desk(1)];
        assert_eq!(d.validate(), Err(ProtocolError::DuplicateId));
        d.desktops.ordered = vec![desk(1), desk(2)];
        assert_eq!(d.validate(), Err(ProtocolError::InvalidCatalog));
        d.desktops.active = Some(desk(1));
        d.desktops.availability = Availability::Unknown;
        assert_eq!(d.validate(), Err(ProtocolError::InvalidCatalog));
        d.desktops.ordered.clear();
        d.desktops.active = None;
        assert_eq!(d.validate(), Err(ProtocolError::InvalidFocus));
        d.monitors[0].focused = None;
        assert_eq!(d.validate(), Err(ProtocolError::InvalidHealth));
        d.input_available = false;
        assert_eq!(d.validate(), Ok(()));
    }

    #[test]
    fn malformed_monitor_and_settings_shapes() {
        let mut d = data();
        d.monitors = (1..=MAX_MONITORS as u128 + 1).map(|i| MonitorSummary {
            id: mon(i), managed_count: 0, focused: None }).collect();
        assert_eq!(d.validate(), Err(ProtocolError::TooManyMonitors));
        d = data(); d.monitors.push(d.monitors[0].clone());
        assert_eq!(d.validate(), Err(ProtocolError::DuplicateId));
        d = data(); d.monitors[0].managed_count = 0;
        assert_eq!(d.validate(), Err(ProtocolError::InvalidFocus));
        d = data(); d.active_monitor = Some(mon(2));
        assert_eq!(d.validate(), Err(ProtocolError::InvalidFocus));
        d = data(); d.monitors.push(MonitorSummary { id: mon(2), managed_count: 1, focused: Some(win(2)) });
        assert_eq!(d.validate(), Err(ProtocolError::InvalidFocus));
        d = data(); d.settings.available_themes = (0..=MAX_THEMES).map(|i| theme(&format!("owner.t{i}"))).collect();
        assert_eq!(d.validate(), Err(ProtocolError::TooManyThemes));
        d = data(); d.settings.available_themes.push(d.settings.current_theme.clone());
        assert_eq!(d.validate(), Err(ProtocolError::DuplicateId));
        d = data(); d.settings.available_themes.clear();
        assert_eq!(d.validate(), Err(ProtocolError::InvalidSettings));
        d = data(); d.settings.revision = 0;
        assert_eq!(d.validate(), Err(ProtocolError::InvalidSettings));
    }

    #[test]
    fn negotiation_role_grants_and_versions() {
        let reader = session(GrantedRole::Reader);
        assert!(reader.permits_status() && reader.permits_subscription());
        assert_eq!(reader.negotiated().capabilities, CAP_STATUS | CAP_SUBSCRIBE);
        assert_eq!(reader.negotiated().minor, PROTOCOL_MINOR);
        let mut h = hello(); h.major = 3;
        assert!(matches!(Session::negotiate(h, GrantedRole::BuiltInHub, instance(1)), Err(ProtocolError::UnsupportedVersion)));
        h = hello(); h.min_minor = 1;
        assert!(matches!(Session::negotiate(h, GrantedRole::BuiltInHub, instance(1)), Err(ProtocolError::UnsupportedVersion)));
        h.max_minor = 0;
        assert!(matches!(Session::negotiate(h, GrantedRole::BuiltInHub, instance(1)), Err(ProtocolError::InvalidVersionRange)));
        h = hello(); h.requested_capabilities = 1 << 15;
        assert!(matches!(Session::negotiate(h, GrantedRole::BuiltInHub, instance(1)), Err(ProtocolError::UnknownCapability)));
        h.requested_capabilities = CAP_LAYOUT;
        assert!(matches!(Session::negotiate(h, GrantedRole::Reader, instance(1)), Err(ProtocolError::NoCapability)));
    }

    #[test]
    fn publisher_context_and_settings_revision() {
        let mut p = Publisher::new(instance(1), data()).unwrap();
        let a = p.current();
        assert_eq!(a.revision(), 1);
        assert!(p.publish(data(), ContextChange::Detect).unwrap().is_none());
        let mut d = data(); d.settings.current_theme = theme("owner.dark");
        assert_eq!(p.publish(d.clone(), ContextChange::Detect), Err(ProtocolError::StaleSettings));
        d.settings.revision = 2;
        let b = p.publish(d.clone(), ContextChange::Detect).unwrap().unwrap();
        assert_eq!(b.revision(), 2);
        assert_eq!(b.context(), a.context());
        assert_eq!(a.data().settings.current_theme, theme("hoek.square"));
        let c = p.publish(d.clone(), ContextChange::Invalidate).unwrap().unwrap();
        assert_eq!(c.revision(), 3); assert_ne!(c.context(), b.context());
        d.desktops.ordered.reverse();
        let d = p.publish(d, ContextChange::Detect).unwrap().unwrap();
        assert_eq!(d.data().desktops.active, a.data().desktops.active);
        assert_ne!(d.context(), c.context());
        assert_eq!(d.data().desktops.index(desk(1)), Some(2));
        assert_eq!(p.publish(data(), ContextChange::Detect), Err(ProtocolError::StaleSettings));
        assert_eq!(p.current(), d);
    }

    #[test]
    fn revisions_do_not_wrap() {
        let mut p = Publisher::new(instance(1), data()).unwrap();
        Arc::get_mut(&mut p.current).unwrap().revision = u64::MAX;
        assert_eq!(p.publish(data(), ContextChange::Invalidate), Err(ProtocolError::CounterExhausted));
        assert_eq!(p.current().revision(), u64::MAX);
        Arc::get_mut(&mut p.current).unwrap().revision = 5;
        Arc::get_mut(&mut p.current).unwrap().context.epoch = u64::MAX;
        assert_eq!(p.publish(data(), ContextChange::Invalidate), Err(ProtocolError::CounterExhausted));
        assert_eq!(p.current().revision(), 5);
    }

    #[test]
    fn reader_and_panel_permissions_and_request_replay() {
        let p = Publisher::new(instance(1), data()).unwrap();
        let s = p.current();
        let mut reader = session(GrantedRole::Reader);
        assert!(matches!(reader.authorize(command(1, &s, Command::Focus(Direction::Left)), &s), Err(ProtocolError::NoCapability)));
        let mut panel = session(GrantedRole::BuiltInPanel);
        assert!(matches!(panel.authorize(command(0, &s, Command::SelectDesktop { target: desk(2) }), &s), Err(ProtocolError::InvalidRequestId)));
        let r = command(2, &s, Command::SelectDesktop { target: desk(2) });
        let ticket = panel.authorize(r.clone(), &s).unwrap();
        assert_eq!(ticket.request_id(), 2);
        assert_eq!(ticket.resolve(&s), Ok(r.command.clone()));
        assert!(matches!(panel.authorize(r, &s), Err(ProtocolError::DuplicateOrOldRequest)));
        assert!(matches!(panel.authorize(command(1, &s, Command::SelectDesktop { target: desk(1) }), &s), Err(ProtocolError::DuplicateOrOldRequest)));
        assert!(matches!(panel.authorize(command(3, &s, Command::JumpToSlot { slot: 9 }), &s), Err(ProtocolError::NoCapability)));
        assert!(matches!(panel.authorize(command(4, &s, Command::SelectDesktop { target: desk(3) }), &s), Err(ProtocolError::UnknownTarget)));
    }

    #[test]
    fn invalid_command_shape_and_stale_context_rejected() {
        let mut p = Publisher::new(instance(1), data()).unwrap();
        let s = p.current();
        let mut cli = session(GrantedRole::BuiltInCli);
        for (i, c) in [Command::JumpToSlot { slot: 0 }, Command::JumpToSlot { slot: 10 },
            Command::ResizeFocused { delta_px: 0 }, Command::ResizeFocused { delta_px: i16::MIN },
            Command::ResizeFocused { delta_px: MAX_RESIZE_DELTA + 1 }, Command::StackFocused(Direction::Down)]
            .into_iter().enumerate() {
            assert!(matches!(cli.authorize(command(i as u64 + 1, &s, c), &s), Err(ProtocolError::InvalidCommand)));
        }
        assert!(matches!(cli.authorize(unstamped(7, Command::Focus(Direction::Left)), &s), Err(ProtocolError::MissingContext)));
        let t = cli.authorize(command(8, &s, Command::JumpToSlot { slot: 9 }), &s).unwrap();
        let new = p.publish(data(), ContextChange::Invalidate).unwrap().unwrap();
        assert_eq!(t.resolve(&new), Err(ProtocolError::StaleContext));
        assert!(matches!(cli.authorize(command(9, &s, Command::MoveFocused(Direction::Right)), &new), Err(ProtocolError::StaleContext)));
        let other = Publisher::new(instance(2), data()).unwrap().current();
        assert!(matches!(cli.authorize(command(10, &other, Command::JumpToSlot { slot: 9 }), &other), Err(ProtocolError::StaleContext)));
    }

    #[test]
    fn only_known_context_and_fresh_theme_metadata() {
        let mut p = Publisher::new(instance(1), data()).unwrap();
        let s = p.current();
        let mut hub = session(GrantedRole::BuiltInHub);
        let choose = |id, rev| Command::ChooseTheme { id: theme(id), expected_settings_revision: rev };
        assert!(matches!(hub.authorize(unstamped(1, choose("owner.missing", 1)), &s), Err(ProtocolError::UnknownTarget)));
        assert!(matches!(hub.authorize(unstamped(2, choose("owner.dark", 0)), &s), Err(ProtocolError::InvalidCommand)));
        assert!(matches!(hub.authorize(unstamped(3, choose("owner.dark", 2)), &s), Err(ProtocolError::StaleSettings)));
        let ticket = hub.authorize(unstamped(4, choose("owner.dark", 1)), &s).unwrap();
        let mut d = data(); d.settings.revision = 2;
        let newer = p.publish(d, ContextChange::Detect).unwrap().unwrap();
        assert_eq!(ticket.resolve(&newer), Err(ProtocolError::StaleSettings));
        let mut cli = session(GrantedRole::BuiltInCli);
        assert!(matches!(cli.authorize(unstamped(1, choose("owner.dark", 2)), &newer), Err(ProtocolError::NoCapability)));
    }

    #[test]
    fn unsafe_native_context_fail_closed_and_deactivate_remains_available() {
        let mut d = data(); d.input_available = false; d.maintenance = true;
        let p = Publisher::new(instance(1), d).unwrap(); let s = p.current();
        let mut hub = session(GrantedRole::BuiltInHub);
        assert!(matches!(hub.authorize(command(1, &s, Command::JumpToSlot { slot: 9 }), &s), Err(ProtocolError::UnsafeState)));
        assert!(matches!(hub.authorize(unstamped(2, Command::ChooseTheme { id: theme("owner.dark"),
            expected_settings_revision: 1 }), &s), Err(ProtocolError::UnsafeState)));
        assert_eq!(hub.authorize(unstamped(3, Command::Deactivate), &s).unwrap().resolve(&s), Ok(Command::Deactivate));
        let mut d = data(); d.monitors[0].focused = None;
        let empty = Publisher::new(instance(1), d).unwrap().current();
        assert!(matches!(hub.authorize(command(4, &empty, Command::MoveFocused(Direction::Left)), &empty), Err(ProtocolError::NoSelectedWindow)));
        assert!(hub.authorize(command(5, &empty, Command::JumpToSlot { slot: 9 }), &empty).is_ok());
    }

    #[test]
    fn subscriptions_bounded_resync_on_overflow_and_gaps() {
        let mut p = Publisher::new(instance(1), data()).unwrap();
        let first = p.current();
        assert!(matches!(EventBuffer::subscribe(Arc::clone(&first), 0), Err(ProtocolError::InvalidCapacity)));
        assert!(matches!(EventBuffer::subscribe(Arc::clone(&first), MAX_EVENT_BUFFER + 1), Err(ProtocolError::InvalidCapacity)));
        let mut q = EventBuffer::subscribe(Arc::clone(&first), 2).unwrap();
        assert_eq!(q.pop(), Some(Event::Snapshot(Arc::clone(&first))));
        let second = p.publish(data(), ContextChange::Invalidate).unwrap().unwrap();
        assert_eq!(q.push(Arc::clone(&second)), PushOutcome::Queued);
        assert_eq!(q.push(Arc::clone(&second)), PushOutcome::IgnoredOld);
        let third = p.publish(data(), ContextChange::Invalidate).unwrap().unwrap();
        assert_eq!(q.push(Arc::clone(&third)), PushOutcome::Queued);
        let fourth = p.publish(data(), ContextChange::Invalidate).unwrap().unwrap();
        assert_eq!(q.push(Arc::clone(&fourth)), PushOutcome::ResyncRequired);
        assert_eq!(q.len(), 1); assert!(q.needs_resync());
        assert_eq!(q.pop(), Some(Event::ResyncRequired(RevisionRef::from(fourth.as_ref()))));
        for _ in 0..100 {
            let next = p.publish(data(), ContextChange::Invalidate).unwrap().unwrap();
            assert_eq!(q.push(next), PushOutcome::ResyncRequired);
            assert!(q.is_empty());
        }
        assert_eq!(q.resync(fourth), Err(ProtocolError::StaleSnapshot));
        q.resync(p.current()).unwrap();
        assert!(!q.needs_resync()); assert_eq!(q.len(), 1);
        assert_eq!(q.pop(), Some(Event::Snapshot(p.current())));
        p.publish(data(), ContextChange::Invalidate).unwrap();
        let skipped = p.publish(data(), ContextChange::Invalidate).unwrap().unwrap();
        assert_eq!(q.push(skipped), PushOutcome::ResyncRequired);
        assert_eq!(q.len(), 1);
    }

    #[test]
    fn restart_forces_new_instance_snapshot() {
        let first = Publisher::new(instance(1), data()).unwrap().current();
        let new = Publisher::new(instance(2), data()).unwrap().current();
        let mut q = EventBuffer::subscribe(first, MAX_EVENT_BUFFER).unwrap();
        assert_eq!(q.push(Arc::clone(&new)), PushOutcome::ResyncRequired);
        assert_eq!(q.pop(), Some(Event::ResyncRequired(RevisionRef::from(new.as_ref()))));
        q.resync(Arc::clone(&new)).unwrap();
        assert_eq!(q.pop(), Some(Event::Snapshot(new)));
    }
}
