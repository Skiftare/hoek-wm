//! Pure client-side assembly of the future read-only overview protocol.
//!
//! No transport, native access, screenshots, mock production geometry,
//! UI activation or authentication mechanism. Caller must independently
//! authenticate the local peer and correlate each request to the actual
//! connection. These types validate bytes/identity/revision consistency,
//! not permission or native ownership. Only a complete validated
//! overview_model::Snapshot can leave the assembler. Launcher keeps its
//! VerifiedGeometry authority private to the genuine transport adapter.
#![forbid(unsafe_code)]

use crate::{overview_model as om, read_only_ipc as ro, wire_frame as wf};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AssemblyError {
    Malformed, WrongFrame, InvalidRequest, StaleToken, StaleRevision, InstanceMismatch,
    RequestMismatch, WrongRange, InvalidBounds, DuplicateId, Capacity, Inconsistent,
    Unavailable, TooLarge, Incomplete, Failed, Outstanding,
}

impl From<om::OverviewError> for AssemblyError {
    fn from(e: om::OverviewError) -> Self {
        match e {
            om::OverviewError::InvalidRect => Self::InvalidBounds,
            om::OverviewError::DuplicateId => Self::DuplicateId,
            om::OverviewError::TooManyDesktops | om::OverviewError::TooManyMonitors |
            om::OverviewError::TooManyTiles => Self::Capacity,
            _ => Self::Inconsistent,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PageRange { pub first: usize, pub count: usize }

/// Bounded exact partition for a known catalog. No synthetic empty slots.
pub fn partition(total: usize, max_count: usize) -> Result<Vec<PageRange>, AssemblyError> {
    if total > om::MAX_DESKTOPS || !(1..=ro::MAX_OVERVIEW_PAGE).contains(&max_count) {
        return Err(AssemblyError::WrongRange);
    }
    let mut pages = Vec::with_capacity(total.div_ceil(max_count));
    let mut first = 0;
    while first < total {
        let count = max_count.min(total - first);
        pages.push(PageRange { first, count });
        first += count;
    }
    Ok(pages)
}

/// Trusted caller-owned local assembly generation, not a wire credential.
/// The caller allocates a fresh nonzero generation for each new request
/// sequence, including reopening the same server revision; do not reuse it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ExpectedStatus {
    generation: u64,
    instance: om::InstanceKey,
    request_id: u64,
    minimum_revision: Option<u64>,
}
impl ExpectedStatus {
    pub fn new(generation: u64, instance: om::InstanceKey, request_id: u64,
        minimum_revision: Option<u64>) -> Result<Self, AssemblyError>
    {
        if generation == 0 || request_id == 0 || minimum_revision == Some(0) {
            return Err(AssemblyError::InvalidRequest);
        }
        Ok(Self { generation, instance, request_id, minimum_revision })
    }
}

/// Single-use, non-Clone token tied to the exact local assembly generation,
/// authenticated peer instance, revision, request ID and requested range.
/// Never accepted from wire. A stale token cannot consume a new pending page.
#[derive(Debug)]
pub struct PageToken {
    generation: u64,
    instance: om::InstanceKey,
    revision: u64,
    id: u64,
    range: PageRange,
}
impl PageToken {
    pub fn request_id(&self) -> u64 { self.id }
    pub fn range(&self) -> PageRange { self.range }
}

#[derive(Debug)]
pub struct PageRequest { pub request: ro::ReadRequest, pub token: PageToken }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Progress {
    More { remaining: usize },
    Complete,
    /// Exact same instance/revision/request; smaller retry with a new ID.
    /// No bytes from the failed page are retained.
    RetrySmaller { max_count: usize },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct StatusMonitor {
    id: om::MonitorKey,
    managed_count: u16,
    focused: Option<om::WindowKey>,
}
struct Status {
    instance: om::InstanceKey,
    revision: u64,
    active: om::DesktopKey,
    ordered: Vec<om::DesktopKey>,
    focus: Option<om::FocusGeometry>,
    monitors: Vec<StatusMonitor>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Pending { id: u64, range: PageRange }

pub struct OverviewAssembly {
    generation: u64,
    master: Status,
    last_request_id: u64,
    pending: Option<Pending>,
    desktops: Vec<om::DesktopGeometry>,
    monitors: Option<Vec<om::MonitorGeometry>>,
    windows: BTreeSet<om::WindowKey>,
    max_next_count: usize,
    failed: bool,
}
impl OverviewAssembly {
    /// Caller supplies a response from the actual authenticated status
    /// request, not arbitrary synthetic/unverified data from a UI. A
    /// minimum revision may be retained from previous complete snapshot
    /// of this same known server instance to reject stale status.
    pub fn begin(expected: ExpectedStatus, status: &wf::Frame) -> Result<Self, AssemblyError> {
        let master = parse_status(status, expected)?;
        Ok(Self {
            generation: expected.generation, last_request_id: expected.request_id,
            desktops: Vec::with_capacity(master.ordered.len()), master,
            pending: None, monitors: None, windows: BTreeSet::new(),
            max_next_count: ro::MAX_OVERVIEW_PAGE, failed: false,
        })
    }
    pub fn instance(&self) -> om::InstanceKey { self.master.instance }
    pub fn revision(&self) -> u64 { self.master.revision }
    pub fn total(&self) -> usize { self.master.ordered.len() }
    pub fn received(&self) -> usize { self.desktops.len() }
    pub fn is_failed(&self) -> bool { self.failed }
    pub fn complete(&self) -> bool {
        !self.failed && self.pending.is_none() && self.received() == self.total()
    }
    /// One outstanding page at a time; monotonic request IDs. Read-only
    /// one-shot connection can then be created by an external trusted host.
    pub fn reserve_page(&mut self, request_id: u64, max_count: usize) -> Result<PageRequest, AssemblyError> {
        if self.failed { return Err(AssemblyError::Failed); }
        if self.pending.is_some() { return Err(AssemblyError::Outstanding); }
        if request_id <= self.last_request_id || !(1..=self.max_next_count).contains(&max_count) {
            return Err(AssemblyError::InvalidRequest);
        }
        if self.received() >= self.total() { return Err(AssemblyError::WrongRange); }
        let range = PageRange { first: self.received(), count: max_count.min(self.total() - self.received()) };
        let request = ro::ReadRequest { id: request_id,
            operation: ro::ReadOperation::Overview { first: range.first, count: range.count } };
        self.pending = Some(Pending { id: request_id, range });
        self.last_request_id = request_id;
        Ok(PageRequest { request, token: PageToken {
            generation: self.generation, instance: self.master.instance, revision: self.master.revision,
            id: request_id, range,
        } })
    }

    /// Reject stale token without touching a newer outstanding request.
    /// A matching current token with malformed/mixed response poisons this
    /// entire assembly. Never retain partial geometry for the renderer.
    pub fn accept_page(&mut self, token: PageToken, frame: &wf::Frame) -> Result<Progress, AssemblyError> {
        if self.failed { return Err(AssemblyError::Failed); }
        if token.generation != self.generation || token.instance != self.master.instance ||
            token.revision != self.master.revision ||
            self.pending != Some(Pending { id: token.id, range: token.range }) {
            return Err(AssemblyError::StaleToken);
        }
        self.pending = None;
        let result = self.accept_current(token, frame);
        if result.is_err() { self.poison(); }
        result
    }
    fn poison(&mut self) {
        self.failed = true;
        self.pending = None;
        self.desktops.clear();
        self.monitors = None;
        self.windows.clear();
    }
    fn accept_current(&mut self, token: PageToken, frame: &wf::Frame) -> Result<Progress, AssemblyError> {
        if frame.tag() == wf::FrameTag::ResponseEnvelope {
            return match parse_small_response(frame, &token)? {
                SmallResponse::TooLarge if token.range.count > 1 => {
                    self.max_next_count = (token.range.count / 2).max(1);
                    Ok(Progress::RetrySmaller { max_count: self.max_next_count })
                }
                SmallResponse::TooLarge => Err(AssemblyError::TooLarge),
                SmallResponse::Unavailable => Err(AssemblyError::Unavailable),
                SmallResponse::BadRange => Err(AssemblyError::WrongRange),
            };
        }
        let page = parse_page(frame, &token, &self.master)?;
        if let Some(existing) = &self.monitors {
            if *existing != page.monitors { return Err(AssemblyError::Inconsistent); }
        }
        // Validate all incoming IDs and total budget before appending.
        let mut new_ids = BTreeSet::new();
        for d in &page.desktops {
            for tile in &d.tiles {
                if self.windows.contains(&tile.id) || !new_ids.insert(tile.id) {
                    return Err(AssemblyError::DuplicateId);
                }
                if self.windows.len() + new_ids.len() > om::MAX_TOTAL_TILES {
                    return Err(AssemblyError::Capacity);
                }
            }
        }
        self.windows.extend(new_ids);
        self.monitors.get_or_insert(page.monitors);
        self.desktops.extend(page.desktops);
        self.max_next_count = ro::MAX_OVERVIEW_PAGE;
        if self.received() == self.total() { Ok(Progress::Complete) }
        else { Ok(Progress::More { remaining: self.total() - self.received() }) }
    }
    /// No partial/failed snapshot can leave the assembler. Validate native
    /// identity coherence once more against complete geometry model.
    pub fn finish(self) -> Result<om::Snapshot, AssemblyError> {
        if self.failed { return Err(AssemblyError::Failed); }
        if !self.complete() { return Err(AssemblyError::Incomplete); }
        let monitors = self.monitors.ok_or(AssemblyError::Incomplete)?;
        let active = self.desktops.iter().find(|d| d.id == self.master.active).ok_or(AssemblyError::Inconsistent)?;
        for m in &self.master.monitors {
            let count = active.tiles.iter().filter(|t| t.monitor == m.id).count();
            if count != usize::from(m.managed_count) { return Err(AssemblyError::Inconsistent); }
        }
        let result = om::Snapshot {
            instance: self.master.instance, revision: self.master.revision, monitors,
            desktops: self.desktops, active: Some(self.master.active), focus: self.master.focus,
        };
        result.validate()?;
        Ok(result)
    }
}

/// Narrow canonical response parser matching read_only_ipc serialization.
/// Integer/string scans are bounded, arrays are checked before push, no
/// generic allocation based on declared count, escaping or nested values.
struct Cursor<'a> { remaining: &'a [u8] }
impl<'a> Cursor<'a> {
    fn new(frame: &'a wf::Frame, tag: wf::FrameTag) -> Result<Self, AssemblyError> {
        if frame.tag() != tag { return Err(AssemblyError::WrongFrame); }
        let bytes = frame.payload();
        if bytes.len() > wf::MAX_SNAPSHOT_BYTES || !bytes.is_ascii() { return Err(AssemblyError::Malformed); }
        Ok(Self { remaining: bytes })
    }
    fn literal(&mut self, bytes: &[u8]) -> Result<(), AssemblyError> {
        self.remaining = self.remaining.strip_prefix(bytes).ok_or(AssemblyError::Malformed)?;
        Ok(())
    }
    fn starts(&self, bytes: &[u8]) -> bool { self.remaining.starts_with(bytes) }
    fn finish(self) -> Result<(), AssemblyError> {
        if self.remaining.is_empty() { Ok(()) } else { Err(AssemblyError::Malformed) }
    }
    fn boolean(&mut self) -> Result<bool, AssemblyError> {
        if self.starts(b"true") { self.literal(b"true")?; Ok(true) }
        else { self.literal(b"false")?; Ok(false) }
    }
    fn digits(&mut self, maximum: usize) -> Result<&'a str, AssemblyError> {
        let n = self.remaining.iter().take(maximum + 1).take_while(|&&b| b.is_ascii_digit()).count();
        if n == 0 || n > maximum || (n > 1 && self.remaining.first() == Some(&b'0')) {
            return Err(AssemblyError::Malformed);
        }
        let bytes = self.remaining.get(..n).ok_or(AssemblyError::Malformed)?;
        self.remaining = &self.remaining[n..];
        std::str::from_utf8(bytes).map_err(|_| AssemblyError::Malformed)
    }
    fn u64(&mut self) -> Result<u64, AssemblyError> {
        self.digits(20)?.parse().map_err(|_| AssemblyError::Malformed)
    }
    fn usize(&mut self) -> Result<usize, AssemblyError> {
        self.u64()?.try_into().map_err(|_| AssemblyError::Malformed)
    }
    fn i32(&mut self) -> Result<i32, AssemblyError> {
        let neg = self.starts(b"-");
        if neg { self.literal(b"-")?; }
        let digits = self.digits(10)?;
        let n: i64 = digits.parse().map_err(|_| AssemblyError::Malformed)?;
        if neg && n == 0 { return Err(AssemblyError::Malformed); }
        let n = if neg { -n } else { n };
        n.try_into().map_err(|_| AssemblyError::InvalidBounds)
    }
    fn quoted_revision(&mut self) -> Result<u64, AssemblyError> {
        self.literal(b"\"")?;
        let n = self.u64()?;
        self.literal(b"\"")?;
        if n == 0 { Err(AssemblyError::Malformed) } else { Ok(n) }
    }
    fn opaque(&mut self) -> Result<u128, AssemblyError> {
        self.literal(b"\"")?;
        let digits = self.remaining.get(..32).ok_or(AssemblyError::Malformed)?;
        if !digits.iter().all(|&b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
            return Err(AssemblyError::Malformed);
        }
        let s = std::str::from_utf8(digits).map_err(|_| AssemblyError::Malformed)?;
        let value = u128::from_str_radix(s, 16).map_err(|_| AssemblyError::Malformed)?;
        if value == 0 { return Err(AssemblyError::Malformed); }
        self.remaining = &self.remaining[32..];
        self.literal(b"\"")?;
        Ok(value)
    }
    fn option_id<T>(&mut self, convert: impl FnOnce(u128) -> Result<T, om::OverviewError>) -> Result<Option<T>, AssemblyError> {
        if self.starts(b"null") { self.literal(b"null")?; Ok(None) }
        else { Ok(Some(convert(self.opaque()?)?)) }
    }
    fn word(&mut self) -> Result<&'a str, AssemblyError> {
        self.literal(b"\"")?;
        let n = self.remaining.iter().take(33).take_while(|&&b| b.is_ascii_lowercase() || b == b'-').count();
        if n == 0 || n > 32 { return Err(AssemblyError::Malformed); }
        let s = std::str::from_utf8(&self.remaining[..n]).map_err(|_| AssemblyError::Malformed)?;
        self.remaining = &self.remaining[n..];
        self.literal(b"\"")?;
        Ok(s)
    }
    fn rect(&mut self) -> Result<om::Rect, AssemblyError> {
        self.literal(b"[")?;
        let x = self.i32()?; self.literal(b",")?;
        let y = self.i32()?; self.literal(b",")?;
        let width = self.i32()?; self.literal(b",")?;
        let height = self.i32()?; self.literal(b"]")?;
        if width <= 0 || height <= 0 ||
            i64::from(x) + i64::from(width) > i64::from(i32::MAX) ||
            i64::from(y) + i64::from(height) > i64::from(i32::MAX) {
            return Err(AssemblyError::InvalidBounds);
        }
        Ok(om::Rect::new(x, y, width, height))
    }
    fn array<T>(&mut self, cap: usize, mut item: impl FnMut(&mut Self) -> Result<T, AssemblyError>)
        -> Result<Vec<T>, AssemblyError>
    {
        self.literal(b"[")?;
        let mut values = Vec::new();
        if self.starts(b"]") { self.literal(b"]")?; return Ok(values); }
        loop {
            if values.len() >= cap { return Err(AssemblyError::Capacity); }
            values.push(item(self)?);
            if self.starts(b"]") { self.literal(b"]")?; return Ok(values); }
            self.literal(b",")?;
        }
    }
    fn common(&mut self, id: u64, instance: om::InstanceKey, exact_revision: Option<u64>)
        -> Result<u64, AssemblyError>
    {
        self.literal(b"\"id\":")?;
        if self.u64()? != id { return Err(AssemblyError::RequestMismatch); }
        self.literal(b",\"instance\":")?;
        if self.opaque()? != instance.get() { return Err(AssemblyError::InstanceMismatch); }
        self.literal(b",\"revision\":")?;
        let revision = self.quoted_revision()?;
        if exact_revision.is_some_and(|r| r != revision) { return Err(AssemblyError::StaleRevision); }
        Ok(revision)
    }
}

fn parse_status(frame: &wf::Frame, expected: ExpectedStatus) -> Result<Status, AssemblyError> {
    let mut c = Cursor::new(frame, wf::FrameTag::SnapshotEnvelope)?;
    c.literal(b"{\"type\":\"status\",")?;
    let revision = c.common(expected.request_id, expected.instance, None)?;
    if expected.minimum_revision.is_some_and(|r| revision < r) { return Err(AssemblyError::StaleRevision); }
    c.literal(b",\"phase\":")?;
    let phase = c.word()?;
    if !matches!(phase, "inactive" | "starting" | "active" | "deactivating" | "recovery-required") {
        return Err(AssemblyError::Malformed);
    }
    c.literal(b",\"desktop_availability\":")?;
    let availability = c.word()?;
    if !matches!(availability, "verified" | "unknown" | "unsupported") { return Err(AssemblyError::Malformed); }
    c.literal(b",\"input_available\":")?; let input_available = c.boolean()?;
    c.literal(b",\"maintenance\":")?; let maintenance = c.boolean()?;
    c.literal(b",\"recovery_pending\":")?; let recovery = c.boolean()?;
    c.literal(b",\"overview_available\":")?; let available = c.boolean()?;
    c.literal(b",\"active_desktop\":")?;
    let active = c.option_id(om::DesktopKey::new)?;
    c.literal(b",\"ordered_desktops\":")?;
    let ordered = c.array(om::MAX_DESKTOPS, |c| Ok(om::DesktopKey::new(c.opaque()?)?))?;
    c.literal(b",\"active_monitor\":")?;
    let active_monitor = c.option_id(om::MonitorKey::new)?;
    c.literal(b",\"monitors\":")?;
    let monitors = c.array(om::MAX_MONITORS, |c| {
        c.literal(b"{\"id\":")?; let id = om::MonitorKey::new(c.opaque()?)?;
        c.literal(b",\"managed_count\":")?;
        let managed_count = c.u64()?.try_into().map_err(|_| AssemblyError::Capacity)?;
        c.literal(b",\"focused\":")?;
        let focused = c.option_id(om::WindowKey::new)?;
        c.literal(b"}")?;
        Ok(StatusMonitor { id, managed_count, focused })
    })?;
    c.literal(b"}")?;
    c.finish()?;
    if input_available && (phase != "active" || maintenance || recovery || availability != "verified") {
        return Err(AssemblyError::Inconsistent);
    }
    if !available { return Err(AssemblyError::Unavailable); }
    if phase != "active" || availability != "verified" || maintenance || recovery {
        return Err(AssemblyError::Unavailable);
    }
    let active = active.ok_or(AssemblyError::Inconsistent)?;
    let ids: BTreeSet<_> = ordered.iter().copied().collect();
    if ids.len() != ordered.len() { return Err(AssemblyError::DuplicateId); }
    if ordered.is_empty() || !ids.contains(&active) { return Err(AssemblyError::Inconsistent); }
    let monitor_ids: BTreeSet<_> = monitors.iter().map(|m| m.id).collect();
    if monitor_ids.len() != monitors.len() { return Err(AssemblyError::DuplicateId); }
    if active_monitor.is_some_and(|m| !monitor_ids.contains(&m)) { return Err(AssemblyError::Inconsistent); }
    let mut focus = None;
    for m in &monitors {
        if usize::from(m.managed_count) > om::MAX_TILES_PER_DESKTOP { return Err(AssemblyError::Capacity); }
        if let Some(window) = m.focused {
            if focus.is_some() || active_monitor != Some(m.id) || m.managed_count == 0 {
                return Err(AssemblyError::Inconsistent);
            }
            focus = Some(om::FocusGeometry { desktop: active, monitor: m.id, window });
        }
    }
    if monitors.iter().map(|m| usize::from(m.managed_count)).sum::<usize>() > om::MAX_TILES_PER_DESKTOP {
        return Err(AssemblyError::Capacity);
    }
    Ok(Status { instance: expected.instance, revision, active, ordered, focus, monitors })
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum SmallResponse { TooLarge, Unavailable, BadRange }
fn parse_small_response(frame: &wf::Frame, token: &PageToken) -> Result<SmallResponse, AssemblyError> {
    let mut c = Cursor::new(frame, wf::FrameTag::ResponseEnvelope)?;
    c.literal(b"{\"type\":\"read-only-response\",")?;
    c.common(token.id, token.instance, Some(token.revision))?;
    c.literal(b",\"status\":")?;
    let status = match c.word()? {
        "too-large" => SmallResponse::TooLarge, "unavailable" => SmallResponse::Unavailable,
        "bad-range" => SmallResponse::BadRange, _ => return Err(AssemblyError::Malformed),
    };
    c.literal(b"}")?; c.finish()?;
    Ok(status)
}

struct Page { monitors: Vec<om::MonitorGeometry>, desktops: Vec<om::DesktopGeometry> }
fn parse_page(frame: &wf::Frame, token: &PageToken, master: &Status) -> Result<Page, AssemblyError> {
    let mut c = Cursor::new(frame, wf::FrameTag::SnapshotEnvelope)?;
    c.literal(b"{\"type\":\"overview\",")?;
    c.common(token.id, token.instance, Some(token.revision))?;
    c.literal(b",\"total\":")?; let total = c.usize()?;
    c.literal(b",\"first\":")?; let first = c.usize()?;
    c.literal(b",\"count\":")?; let count = c.usize()?;
    if total != master.ordered.len() || first != token.range.first || count != token.range.count ||
        count == 0 || count > ro::MAX_OVERVIEW_PAGE || first.checked_add(count).is_none_or(|end| end > total) {
        return Err(AssemblyError::WrongRange);
    }
    c.literal(b",\"active_desktop\":")?;
    if c.option_id(om::DesktopKey::new)? != Some(master.active) { return Err(AssemblyError::Inconsistent); }
    c.literal(b",\"focus\":")?;
    let focus = if c.starts(b"null") { c.literal(b"null")?; None }
    else {
        c.literal(b"{\"desktop\":")?; let desktop = om::DesktopKey::new(c.opaque()?)?;
        c.literal(b",\"monitor\":")?; let monitor = om::MonitorKey::new(c.opaque()?)?;
        c.literal(b",\"window\":")?; let window = om::WindowKey::new(c.opaque()?)?;
        c.literal(b"}")?; Some(om::FocusGeometry { desktop, monitor, window })
    };
    if focus != master.focus { return Err(AssemblyError::Inconsistent); }
    c.literal(b",\"monitors\":")?;
    let monitors = c.array(om::MAX_MONITORS, |c| {
        c.literal(b"{\"id\":")?; let id = om::MonitorKey::new(c.opaque()?)?;
        c.literal(b",\"bounds\":")?; let bounds = c.rect()?;
        c.literal(b"}")?; Ok(om::MonitorGeometry { id, bounds })
    })?;
    let monitor_ids: BTreeSet<_> = monitors.iter().map(|m| m.id).collect();
    if monitor_ids.len() != monitors.len() { return Err(AssemblyError::DuplicateId); }
    if monitor_ids != master.monitors.iter().map(|m| m.id).collect::<BTreeSet<_>>() { return Err(AssemblyError::Inconsistent); }

    let mut index = first;
    let mut total_tiles = 0usize;
    c.literal(b",\"desktops\":")?;
    let desktops = c.array(count, |c| {
        c.literal(b"{\"id\":")?; let id = om::DesktopKey::new(c.opaque()?)?;
        c.literal(b",\"index\":")?; let slot = c.usize()?;
        if master.ordered.get(index) != Some(&id) || slot != index + 1 {
            return Err(AssemblyError::WrongRange);
        }
        index += 1;
        c.literal(b",\"tiles\":")?;
        let tiles = c.array(om::MAX_TILES_PER_DESKTOP, |c| {
            if total_tiles >= om::MAX_TOTAL_TILES { return Err(AssemblyError::Capacity); }
            total_tiles += 1;
            c.literal(b"{\"id\":")?; let id = om::WindowKey::new(c.opaque()?)?;
            c.literal(b",\"monitor\":")?; let monitor = om::MonitorKey::new(c.opaque()?)?;
            if !monitor_ids.contains(&monitor) { return Err(AssemblyError::Inconsistent); }
            c.literal(b",\"bounds\":")?; let bounds = c.rect()?;
            c.literal(b"}")?; Ok(om::OwnedTileGeometry { id, monitor, bounds })
        })?;
        c.literal(b"}")?;
        // Cross-check active counts and focused identity as soon as its page
        // arrives, not merely when the caller tries to finish.
        if id == master.active {
            let mut counts = BTreeMap::<om::MonitorKey, usize>::new();
            for tile in &tiles { *counts.entry(tile.monitor).or_default() += 1; }
            for m in &master.monitors {
                if counts.get(&m.id).copied().unwrap_or(0) != usize::from(m.managed_count) {
                    return Err(AssemblyError::Inconsistent);
                }
            }
            if master.focus.is_some_and(|f| !tiles.iter().any(|t| t.id == f.window && t.monitor == f.monitor)) {
                return Err(AssemblyError::Inconsistent);
            }
        }
        Ok(om::DesktopGeometry { id, tiles })
    })?;
    c.literal(b"}")?;
    c.finish()?;
    if desktops.len() != count { return Err(AssemblyError::Incomplete); }
    Ok(Page { monitors, desktops })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol_model as pm;
    use std::sync::Arc;
    fn state(n: usize, active: usize, tiles_per: usize) -> ro::ReadOnlyState {
        let instance = pm::InstanceId::new(1).unwrap();
        let data = pm::SnapshotData {
            phase: pm::Phase::Active,
            desktops: pm::DesktopCatalog { availability: pm::Availability::Verified,
                ordered: (1..=n).map(|i| pm::DesktopKey::new(i as u128).unwrap()).collect(),
                active: Some(pm::DesktopKey::new(active as u128).unwrap()) },
            monitors: vec![pm::MonitorSummary { id: pm::MonitorKey::new(1).unwrap(),
                managed_count: tiles_per as u16,
                focused: (tiles_per > 0).then(|| pm::WindowKey::new(((active - 1) * tiles_per + 1) as u128).unwrap()) },
                pm::MonitorSummary { id: pm::MonitorKey::new(2).unwrap(), managed_count: 0, focused: None }],
            active_monitor: Some(pm::MonitorKey::new(1).unwrap()),
            input_available: true, maintenance: false, recovery_pending: false,
            settings: pm::SettingsMetadata { revision: 1, current_theme: pm::ThemeId::new("owner.square").unwrap(),
                available_themes: vec![pm::ThemeId::new("owner.square").unwrap()] },
        };
        let status = pm::Publisher::new(instance, data).unwrap().current();
        let overview = om::Snapshot {
            instance: om::InstanceKey::new(1).unwrap(), revision: 1,
            monitors: vec![om::MonitorGeometry { id: om::MonitorKey::new(1).unwrap(),
                    bounds: om::Rect::new(-1920, -180, 1920, 1080) },
                om::MonitorGeometry { id: om::MonitorKey::new(2).unwrap(),
                    bounds: om::Rect::new(0, -300, 2560, 1440) }],
            desktops: (1..=n).map(|i| om::DesktopGeometry {
                id: om::DesktopKey::new(i as u128).unwrap(),
                tiles: (0..tiles_per).map(|j| om::OwnedTileGeometry {
                    id: om::WindowKey::new(((i - 1) * tiles_per + j + 1) as u128).unwrap(),
                    monitor: om::MonitorKey::new(1).unwrap(), bounds: om::Rect::new(-1800, -20, 800, 900),
                }).collect()
            }).collect(),
            active: Some(om::DesktopKey::new(active as u128).unwrap()),
            focus: (tiles_per > 0).then(|| om::FocusGeometry { desktop: om::DesktopKey::new(active as u128).unwrap(),
                monitor: om::MonitorKey::new(1).unwrap(), window: om::WindowKey::new(((active - 1) * tiles_per + 1) as u128).unwrap() }),
        };
        ro::ReadOnlyState::new(status, Some(Arc::new(overview))).unwrap()
    }
    fn session(s: &ro::ReadOnlyState) -> ro::ReadOnlySession {
        let h = wf::Frame::hello(wf::HelloFields { protocol_major: pm::PROTOCOL_MAJOR,
            min_minor: 0, max_minor: 0, requested_capabilities: pm::CAP_STATUS }).unwrap();
        ro::ReadOnlySession::negotiate(&h, s).unwrap().0
    }
    fn status_frame(s: &ro::ReadOnlyState, r: &mut ro::ReadOnlySession) -> wf::Frame {
        r.dispatch(&ro::ReadRequest { id: 1, operation: ro::ReadOperation::Status }.frame().unwrap(), s).unwrap()
    }
    fn begin(s: &ro::ReadOnlyState, r: &mut ro::ReadOnlySession) -> OverviewAssembly {
        OverviewAssembly::begin(ExpectedStatus::new(1, om::InstanceKey::new(1).unwrap(), 1, None).unwrap(),
            &status_frame(s, r)).unwrap()
    }
    fn replace(f: &wf::Frame, from: &str, to: &str) -> wf::Frame {
        assert!(f.text().unwrap().contains(from), "test replacement missing: {from}");
        wf::Frame::new(f.tag(), f.text().unwrap().replacen(from, to, 1).as_bytes()).unwrap()
    }

    #[test]
    fn exact_partition_boundaries() {
        assert_eq!(partition(0, 16), Ok(vec![]));
        assert_eq!(partition(17, 16), Ok(vec![PageRange { first: 0, count: 16 }, PageRange { first: 16, count: 1 }]));
        for total in 1..=256 {
            let p = partition(total, 16).unwrap();
            assert!(p.iter().all(|r| (1..=16).contains(&r.count)));
            assert_eq!(p.iter().map(|r| r.count).sum::<usize>(), total);
            for pair in p.windows(2) { assert_eq!(pair[0].first + pair[0].count, pair[1].first); }
        }
        assert_eq!(partition(257, 16), Err(AssemblyError::WrongRange));
        assert_eq!(partition(1, 0), Err(AssemblyError::WrongRange));
        assert_eq!(partition(1, 17), Err(AssemblyError::WrongRange));
    }

    #[test]
    fn real_dispatcher_complete_256_desktop_coherent_pages() {
        let s = state(256, 200, 1);
        let mut r = session(&s);
        let mut a = begin(&s, &mut r);
        assert_eq!(a.total(), 256);
        let mut request_id = 2;
        for range in partition(256, 16).unwrap() {
            let q = a.reserve_page(request_id, 16).unwrap();
            assert_eq!(q.token.range(), range);
            let f = r.dispatch(&q.request.frame().unwrap(), &s).unwrap();
            let progress = a.accept_page(q.token, &f).unwrap();
            request_id += 1;
            assert_eq!(a.received(), range.first + range.count);
            if a.received() == 256 { assert_eq!(progress, Progress::Complete); }
        }
        assert!(a.complete());
        let snapshot = a.finish().unwrap();
        assert_eq!(snapshot.desktops.len(), 256);
        assert_eq!(snapshot.active, Some(om::DesktopKey::new(200).unwrap()));
        assert_eq!(snapshot.monitors.iter().map(|m| m.id.get()).collect::<Vec<_>>(), vec![1, 2]);
        assert_eq!(snapshot.focus.unwrap().window, om::WindowKey::new(200).unwrap());
        assert_eq!(snapshot.monitors[0].bounds, om::Rect::new(-1920, -180, 1920, 1080));
        assert_eq!(snapshot.validate(), Ok(()));
    }

    #[test]
    fn missing_pages_and_multiple_outstanding_refused() {
        let s = state(17, 1, 0);
        let mut r = session(&s);
        let mut a = begin(&s, &mut r);
        let q = a.reserve_page(2, 16).unwrap();
        assert!(matches!(a.reserve_page(3, 16), Err(AssemblyError::Outstanding)));
        let f = r.dispatch(&q.request.frame().unwrap(), &s).unwrap();
        assert_eq!(a.accept_page(q.token, &f), Ok(Progress::More { remaining: 1 }));
        assert!(matches!(a.reserve_page(2, 16), Err(AssemblyError::InvalidRequest)));
        assert_eq!(a.finish(), Err(AssemblyError::Incomplete));
    }

    #[test]
    fn stale_local_token_does_not_consume_new_pending_page() {
        let s = state(2, 1, 0);
        let mut r = session(&s);
        let status = status_frame(&s, &mut r);
        let inst = om::InstanceKey::new(1).unwrap();
        let mut old = OverviewAssembly::begin(ExpectedStatus::new(1, inst, 1, None).unwrap(), &status).unwrap();
        let stale = old.reserve_page(2, 16).unwrap();
        let mut current = OverviewAssembly::begin(ExpectedStatus::new(2, inst, 1, None).unwrap(), &status).unwrap();
        let fresh = current.reserve_page(2, 16).unwrap();
        let f = r.dispatch(&fresh.request.frame().unwrap(), &s).unwrap();
        assert_eq!(current.accept_page(stale.token, &f), Err(AssemblyError::StaleToken));
        assert!(!current.is_failed());
        assert_eq!(current.accept_page(fresh.token, &f), Ok(Progress::Complete));
        assert!(current.finish().is_ok());
    }

    #[test]
    fn stale_status_instance_request_revision_and_noncanonical_fields() {
        let s = state(2, 1, 0);
        let mut r = session(&s);
        let f = status_frame(&s, &mut r);
        let expected = ExpectedStatus::new(1, om::InstanceKey::new(1).unwrap(), 1, Some(2)).unwrap();
        assert!(matches!(OverviewAssembly::begin(expected, &f), Err(AssemblyError::StaleRevision)));
        let expected = ExpectedStatus::new(1, om::InstanceKey::new(2).unwrap(), 1, None).unwrap();
        assert!(matches!(OverviewAssembly::begin(expected, &f), Err(AssemblyError::InstanceMismatch)));
        let expected = ExpectedStatus::new(1, om::InstanceKey::new(1).unwrap(), 2, None).unwrap();
        assert!(matches!(OverviewAssembly::begin(expected, &f), Err(AssemblyError::RequestMismatch)));
        let expected = ExpectedStatus::new(1, om::InstanceKey::new(1).unwrap(), 1, None).unwrap();
        for bad in [
            replace(&f, "\"phase\":\"active\"", "\"phase\":\"active\",\"extra\":1"),
            replace(&f, "\"revision\":\"1\"", "\"revision\":\"01\""),
            replace(&f, "\"id\":1", "\"id\":01"),
            replace(&f, ",\"ordered_desktops\":", ", \"ordered_desktops\":"),
        ] {
            assert!(matches!(OverviewAssembly::begin(expected, &bad), Err(AssemblyError::Malformed)));
        }
        let unavailable = replace(&f, "\"overview_available\":true", "\"overview_available\":false");
        assert!(matches!(OverviewAssembly::begin(expected, &unavailable), Err(AssemblyError::Unavailable)));
    }

    #[test]
    fn mixed_revision_range_and_bounds_poison_entire_assembly() {
        for (from, to, expected) in [
            ("\"revision\":\"1\"", "\"revision\":\"2\"", AssemblyError::StaleRevision),
            ("\"instance\":\"00000000000000000000000000000001\"", "\"instance\":\"00000000000000000000000000000002\"", AssemblyError::InstanceMismatch),
            ("\"id\":2", "\"id\":3", AssemblyError::RequestMismatch),
            ("\"first\":0", "\"first\":1", AssemblyError::WrongRange),
            ("\"count\":16", "\"count\":15", AssemblyError::WrongRange),
            ("[-1920,-180,1920,1080]", "[-1920,-180,0,1080]", AssemblyError::InvalidBounds),
            ("[-1920,-180,1920,1080]", "[2147483647,0,1,1]", AssemblyError::InvalidBounds),
        ] {
            let s = state(17, 1, 1); let mut r = session(&s); let mut a = begin(&s, &mut r);
            let q = a.reserve_page(2, 16).unwrap();
            let f = r.dispatch(&q.request.frame().unwrap(), &s).unwrap();
            assert_eq!(a.accept_page(q.token, &replace(&f, from, to)), Err(expected));
            assert!(a.is_failed()); assert_eq!(a.received(), 0);
            assert_eq!(a.finish(), Err(AssemblyError::Failed));
        }
    }

    #[test]
    fn duplicate_order_and_topology_changes_fail_across_pages() {
        let s = state(17, 1, 1);
        let mut r = session(&s); let mut a = begin(&s, &mut r);
        let first = a.reserve_page(2, 16).unwrap();
        let f = r.dispatch(&first.request.frame().unwrap(), &s).unwrap();
        a.accept_page(first.token, &f).unwrap();
        let second = a.reserve_page(3, 16).unwrap();
        let f = r.dispatch(&second.request.frame().unwrap(), &s).unwrap();
        // Page topology changes despite same instance/rev.
        let f = replace(&f, "[-1920,-180,1920,1080]", "[-1920,-180,1920,1079]");
        assert_eq!(a.accept_page(second.token, &f), Err(AssemblyError::Inconsistent));
        assert!(a.is_failed());

        let mut r = session(&s); let mut a = begin(&s, &mut r);
        let q = a.reserve_page(2, 16).unwrap();
        let f = r.dispatch(&q.request.frame().unwrap(), &s).unwrap();
        a.accept_page(q.token, &f).unwrap();
        let q = a.reserve_page(3, 16).unwrap();
        let f = r.dispatch(&q.request.frame().unwrap(), &s).unwrap();
        // Replace second page's only tile ID, not its desktop ID.
        let tile = "\"tiles\":[{\"id\":\"00000000000000000000000000000011\"";
        let duplicate = "\"tiles\":[{\"id\":\"00000000000000000000000000000001\"";
        assert_eq!(a.accept_page(q.token, &replace(&f, tile, duplicate)), Err(AssemblyError::DuplicateId));
        assert!(a.is_failed());
    }

    #[test]
    fn duplicate_or_missing_page_and_wrong_order_are_refused() {
        let s = state(17, 1, 0);
        let mut r = session(&s); let mut a = begin(&s, &mut r);
        let q = a.reserve_page(2, 16).unwrap();
        let reply = r.dispatch(&q.request.frame().unwrap(), &s).unwrap();
        a.accept_page(q.token, &reply).unwrap();
        let q = a.reserve_page(3, 16).unwrap();
        assert_eq!(a.accept_page(q.token, &reply), Err(AssemblyError::RequestMismatch));
        assert!(a.is_failed());

        let mut r = session(&s); let mut a = begin(&s, &mut r);
        let q = a.reserve_page(2, 16).unwrap();
        let reply = r.dispatch(&q.request.frame().unwrap(), &s).unwrap();
        let wrong = replace(&reply, "\"desktops\":[{\"id\":\"00000000000000000000000000000001\"",
            "\"desktops\":[{\"id\":\"00000000000000000000000000000002\"");
        assert_eq!(a.accept_page(q.token, &wrong), Err(AssemblyError::WrongRange));

        let mut r = session(&s); let mut a = begin(&s, &mut r);
        let q = a.reserve_page(2, 16).unwrap();
        let reply = r.dispatch(&q.request.frame().unwrap(), &s).unwrap();
        let prefix = reply.text().unwrap().split_once(",\"desktops\":").unwrap().0;
        let empty = wf::Frame::new(wf::FrameTag::SnapshotEnvelope,
            format!("{prefix},\"desktops\":[]}}").as_bytes()).unwrap();
        assert_eq!(a.accept_page(q.token, &empty), Err(AssemblyError::Incomplete));
    }

    #[test]
    fn too_large_page_retry_is_bounded_and_same_revision() {
        let s = state(16, 1, 128); // max 2048 tiles, large response exceeds frame
        let mut r = session(&s); let mut a = begin(&s, &mut r);
        let q = a.reserve_page(2, 16).unwrap();
        let f = r.dispatch(&q.request.frame().unwrap(), &s).unwrap();
        assert_eq!(f.tag(), wf::FrameTag::ResponseEnvelope);
        assert_eq!(a.accept_page(q.token, &f), Ok(Progress::RetrySmaller { max_count: 8 }));
        assert_eq!(a.received(), 0);
        assert!(matches!(a.reserve_page(3, 16), Err(AssemblyError::InvalidRequest)));
        let mut id = 3;
        let mut cap = 8;
        while !a.complete() {
            let q = a.reserve_page(id, cap).unwrap(); id += 1;
            let f = r.dispatch(&q.request.frame().unwrap(), &s).unwrap();
            match a.accept_page(q.token, &f).unwrap() {
                Progress::RetrySmaller { max_count } => cap = max_count,
                Progress::More { .. } => cap = ro::MAX_OVERVIEW_PAGE,
                Progress::Complete => break,
            }
        }
        let snap = a.finish().unwrap();
        assert_eq!(snap.desktops.iter().map(|d| d.tiles.len()).sum::<usize>(), 2048);
    }

    #[test]
    fn active_count_or_focus_not_fabricated() {
        let s = state(2, 1, 1); let mut r = session(&s); let mut a = begin(&s, &mut r);
        let q = a.reserve_page(2, 16).unwrap();
        let f = r.dispatch(&q.request.frame().unwrap(), &s).unwrap();
        let wrong = replace(&f, "\"focus\":{", "\"focus\":null,\"extra\":{");
        assert!(a.accept_page(q.token, &wrong).is_err());
        assert!(a.is_failed());
    }
}
