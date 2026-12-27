//! Pure one-shot read-only IPC dispatcher (future Hoek 2.x).
//!
//! Integrates the separately validated pure protocol_model, wire_frame and
//! overview_model. No pipes, network, OS calls, input or native actions here.
//! The caller supplies authoritative immutable snapshots after authenticated
//! local peer checks. No external claims/paths/titles/PIDs/HWNDs are serialized.
//! A future UI must assemble overview pages only from one exact instance and
//! revision; do not combine stale pages or synthesize missing desktops.
#![forbid(unsafe_code)]

use crate::{overview_model as om, protocol_model as pm, wire_frame as wf};
use std::fmt::{self, Write};
use std::sync::Arc;

pub const MAX_OVERVIEW_PAGE: usize = 16;
pub const MAX_REQUEST_TEXT: usize = 128;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DispatchError {
    BadHandshake, BadRequest, DuplicateRequest, StaleInstance,
    InvalidSnapshot, InconsistentSnapshot, PermissionDenied, WrongDirection,
    Frame, TooLarge,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReadOperation { Status, Overview { first: usize, count: usize } }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ReadRequest { pub id: u64, pub operation: ReadOperation }
impl ReadRequest {
    fn validate(self) -> Result<(), DispatchError> {
        if self.id == 0 { return Err(DispatchError::BadRequest); }
        if let ReadOperation::Overview { first, count } = self.operation {
            if first >= om::MAX_DESKTOPS || !(1..=MAX_OVERVIEW_PAGE).contains(&count) {
                return Err(DispatchError::BadRequest);
            }
        }
        Ok(())
    }
    /// Exact small canonical subset, not a general JSON parser. Reject all
    /// unknown/duplicate/reordered fields, spacing, suffix or escaping.
    pub fn parse(frame: &wf::Frame) -> Result<Self, DispatchError> {
        if frame.tag() != wf::FrameTag::RequestEnvelope { return Err(DispatchError::WrongDirection); }
        let text = frame.text().ok_or(DispatchError::BadRequest)?;
        if text.len() > MAX_REQUEST_TEXT || !text.is_ascii() { return Err(DispatchError::BadRequest); }
        let text = text.strip_prefix("{\"id\":").ok_or(DispatchError::BadRequest)?;
        let (id, rest) = text.split_once(",\"operation\":").ok_or(DispatchError::BadRequest)?;
        let id = decimal(id).ok_or(DispatchError::BadRequest)?;
        let operation = if rest == "\"status\"}" { ReadOperation::Status }
        else {
            let rest = rest.strip_prefix("\"overview\",\"first\":").ok_or(DispatchError::BadRequest)?;
            let (first, count) = rest.split_once(",\"count\":").ok_or(DispatchError::BadRequest)?;
            let count = count.strip_suffix('}').ok_or(DispatchError::BadRequest)?;
            ReadOperation::Overview {
                first: decimal(first).and_then(|n| n.try_into().ok()).ok_or(DispatchError::BadRequest)?,
                count: decimal(count).and_then(|n| n.try_into().ok()).ok_or(DispatchError::BadRequest)?,
            }
        };
        let request = Self { id, operation };
        request.validate()?;
        Ok(request)
    }
    pub fn frame(self) -> Result<wf::Frame, DispatchError> {
        self.validate()?;
        let text = match self.operation {
            ReadOperation::Status => format!("{{\"id\":{},\"operation\":\"status\"}}", self.id),
            ReadOperation::Overview { first, count } => format!(
                "{{\"id\":{},\"operation\":\"overview\",\"first\":{first},\"count\":{count}}}", self.id),
        };
        wf::Frame::new(wf::FrameTag::RequestEnvelope, text.as_bytes()).map_err(|_| DispatchError::Frame)
    }
}

fn decimal(s: &str) -> Option<u64> {
    if s.is_empty() || s.len() > 20 || (s.len() > 1 && s.starts_with('0')) ||
        !s.bytes().all(|b| b.is_ascii_digit()) { return None; }
    s.parse().ok()
}

pub struct ReadOnlyState {
    status: Arc<pm::Snapshot>,
    overview: Option<Arc<om::Snapshot>>,
}
impl ReadOnlyState {
    /// Host must derive both views from one manager-owned revision and use
    /// identical session-lifetime opaque IDs. A native backend failure has
    /// no overview, not fake geometry. The overview includes all known
    /// actual desktop IDs even if no owned tiles are present.
    pub fn new(status: Arc<pm::Snapshot>, overview: Option<Arc<om::Snapshot>>) -> Result<Self, DispatchError> {
        status.data().validate().map_err(|_| DispatchError::InvalidSnapshot)?;
        if let Some(o) = &overview {
            o.validate().map_err(|_| DispatchError::InvalidSnapshot)?;
            let d = status.data();
            if status.instance().get() != o.instance.get() || status.revision() != o.revision ||
                d.phase != pm::Phase::Active || d.desktops.availability != pm::Availability::Verified ||
                d.desktops.active.map(|id| id.get()) != o.active.map(|id| id.get()) ||
                d.desktops.ordered.iter().map(|id| id.get())
                    .ne(o.desktops.iter().map(|x| x.id.get())) ||
                d.monitors.len() != o.monitors.len() ||
                d.monitors.iter().any(|m| !o.monitors.iter().any(|n| n.id.get() == m.id.get())) {
                return Err(DispatchError::InconsistentSnapshot);
            }
            let expected_focus = d.focused().map(|id| id.get());
            if expected_focus != o.focus.map(|f| f.window.get()) ||
                o.focus.is_some_and(|f| d.active_monitor.map(|id| id.get()) != Some(f.monitor.get())) {
                return Err(DispatchError::InconsistentSnapshot);
            }
            // Prevent a page from claiming a different number of current
            // managed tiles than the authoritative status summary.
            let active = o.desktops.iter().find(|x| Some(x.id) == o.active)
                .ok_or(DispatchError::InconsistentSnapshot)?;
            for m in &d.monitors {
                if active.tiles.iter().filter(|t| t.monitor.get() == m.id.get()).count() != usize::from(m.managed_count) {
                    return Err(DispatchError::InconsistentSnapshot);
                }
            }
        }
        Ok(Self { status, overview })
    }
    pub fn instance(&self) -> pm::InstanceId { self.status.instance() }
    pub fn revision(&self) -> u64 { self.status.revision() }
    pub fn overview_available(&self) -> bool { self.overview.is_some() }
}

pub struct ReadOnlySession { session: pm::Session, instance: pm::InstanceId, last_request: u64 }
impl ReadOnlySession {
    pub fn negotiate(hello: &wf::Frame, state: &ReadOnlyState) -> Result<(Self, wf::Frame), DispatchError> {
        let h = hello.hello_fields().ok_or(DispatchError::BadHandshake)?;
        // First slice understands only explicit CAP_STATUS requests. No
        // subscription/control/action capabilities or downgrade/fallback.
        if h.requested_capabilities != pm::CAP_STATUS { return Err(DispatchError::PermissionDenied); }
        let session = pm::Session::negotiate(pm::Hello {
            major: h.protocol_major, min_minor: h.min_minor, max_minor: h.max_minor,
            requested_capabilities: h.requested_capabilities,
        }, pm::GrantedRole::Reader, state.instance()).map_err(|_| DispatchError::BadHandshake)?;
        let negotiated = session.negotiated();
        if negotiated.capabilities != pm::CAP_STATUS || !session.permits_status() {
            return Err(DispatchError::PermissionDenied);
        }
        let welcome = wf::Frame::welcome(wf::WelcomeFields {
            protocol_major: negotiated.major, protocol_minor: negotiated.minor,
            granted_capabilities: negotiated.capabilities, instance: state.instance().get(),
        }).map_err(|_| DispatchError::Frame)?;
        Ok((Self { session, instance: state.instance(), last_request: 0 }, welcome))
    }
    pub fn dispatch(&mut self, frame: &wf::Frame, state: &ReadOnlyState) -> Result<wf::Frame, DispatchError> {
        if self.instance != state.instance() { return Err(DispatchError::StaleInstance); }
        if !self.session.permits_status() { return Err(DispatchError::PermissionDenied); }
        let req = ReadRequest::parse(frame)?;
        if req.id <= self.last_request { return Err(DispatchError::DuplicateRequest); }
        self.last_request = req.id;
        let result = match req.operation {
            ReadOperation::Status => status_response(req.id, state),
            ReadOperation::Overview { first, count } => overview_response(req.id, first, count, state),
        };
        match result {
            Err(DispatchError::TooLarge) => small_response(req.id, state, "too-large"),
            other => other,
        }
    }
}

struct BoundedText { text: String }
impl BoundedText {
    fn new() -> Self { Self { text: String::new() } }
    fn finish(self, tag: wf::FrameTag) -> Result<wf::Frame, DispatchError> {
        wf::Frame::new(tag, self.text.as_bytes()).map_err(|_| DispatchError::Frame)
    }
}
impl Write for BoundedText {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        let n = self.text.len().checked_add(s.len()).ok_or(fmt::Error)?;
        if n > wf::MAX_SNAPSHOT_BYTES { return Err(fmt::Error); }
        self.text.try_reserve(s.len()).map_err(|_| fmt::Error)?;
        self.text.push_str(s);
        Ok(())
    }
}
fn phase(p: pm::Phase) -> &'static str {
    match p {
        pm::Phase::Inactive => "inactive", pm::Phase::Starting => "starting", pm::Phase::Active => "active",
        pm::Phase::Deactivating => "deactivating", pm::Phase::RecoveryRequired => "recovery-required",
    }
}
fn availability(a: pm::Availability) -> &'static str {
    match a { pm::Availability::Verified => "verified", pm::Availability::Unknown => "unknown",
        pm::Availability::Unsupported => "unsupported" }
}
fn opaque(out: &mut BoundedText, id: Option<u128>) -> fmt::Result {
    match id { Some(id) => write!(out, "\"{id:032x}\""), None => out.write_str("null") }
}
fn rect(out: &mut BoundedText, r: om::Rect) -> fmt::Result {
    write!(out, "[{},{},{},{}]", r.x, r.y, r.width, r.height)
}
fn fmt_status(out: &mut BoundedText, id: u64, state: &ReadOnlyState) -> fmt::Result {
    let d = state.status.data();
    write!(out, "{{\"type\":\"status\",\"id\":{id},\"instance\":\"{:032x}\",\"revision\":\"{}\",\"phase\":\"{}\",\"desktop_availability\":\"{}\",\"input_available\":{},\"maintenance\":{},\"recovery_pending\":{},\"overview_available\":{},\"active_desktop\":",
        state.instance().get(), state.revision(), phase(d.phase), availability(d.desktops.availability),
        d.input_available, d.maintenance, d.recovery_pending, state.overview_available())?;
    opaque(out, d.desktops.active.map(|k| k.get()))?;
    out.write_str(",\"ordered_desktops\":[")?;
    for (i, k) in d.desktops.ordered.iter().enumerate() {
        if i > 0 { out.write_char(',')?; }
        opaque(out, Some(k.get()))?;
    }
    out.write_str("],\"active_monitor\":")?;
    opaque(out, d.active_monitor.map(|k| k.get()))?;
    out.write_str(",\"monitors\":[")?;
    for (i, m) in d.monitors.iter().enumerate() {
        if i > 0 { out.write_char(',')?; }
        write!(out, "{{\"id\":\"{:032x}\",\"managed_count\":{},\"focused\":", m.id.get(), m.managed_count)?;
        opaque(out, m.focused.map(|k| k.get()))?;
        out.write_char('}')?;
    }
    out.write_str("]}")
}
fn status_response(id: u64, state: &ReadOnlyState) -> Result<wf::Frame, DispatchError> {
    let mut out = BoundedText::new();
    fmt_status(&mut out, id, state).map_err(|_| DispatchError::TooLarge)?;
    out.finish(wf::FrameTag::SnapshotEnvelope)
}
fn small_response(id: u64, state: &ReadOnlyState, status: &'static str) -> Result<wf::Frame, DispatchError> {
    let text = format!("{{\"type\":\"read-only-response\",\"id\":{id},\"instance\":\"{:032x}\",\"revision\":\"{}\",\"status\":\"{status}\"}}",
        state.instance().get(), state.revision());
    wf::Frame::new(wf::FrameTag::ResponseEnvelope, text.as_bytes()).map_err(|_| DispatchError::Frame)
}
fn fmt_overview(out: &mut BoundedText, id: u64, o: &om::Snapshot, first: usize, count: usize) -> fmt::Result {
    let page = &o.desktops[first..first + count];
    write!(out, "{{\"type\":\"overview\",\"id\":{id},\"instance\":\"{:032x}\",\"revision\":\"{}\",\"total\":{},\"first\":{first},\"count\":{count},\"active_desktop\":",
        o.instance.get(), o.revision, o.desktops.len())?;
    opaque(out, o.active.map(|k| k.get()))?;
    out.write_str(",\"focus\":")?;
    if let Some(f) = o.focus {
        write!(out, "{{\"desktop\":\"{:032x}\",\"monitor\":\"{:032x}\",\"window\":\"{:032x}\"}}",
            f.desktop.get(), f.monitor.get(), f.window.get())?;
    } else { out.write_str("null")?; }
    out.write_str(",\"monitors\":[")?;
    for (i, m) in o.monitors.iter().enumerate() {
        if i > 0 { out.write_char(',')?; }
        write!(out, "{{\"id\":\"{:032x}\",\"bounds\":", m.id.get())?;
        rect(out, m.bounds)?;
        out.write_char('}')?;
    }
    out.write_str("],\"desktops\":[")?;
    for (i, d) in page.iter().enumerate() {
        if i > 0 { out.write_char(',')?; }
        write!(out, "{{\"id\":\"{:032x}\",\"index\":{},\"tiles\":[", d.id.get(), first + i + 1)?;
        for (j, t) in d.tiles.iter().enumerate() {
            if j > 0 { out.write_char(',')?; }
            write!(out, "{{\"id\":\"{:032x}\",\"monitor\":\"{:032x}\",\"bounds\":", t.id.get(), t.monitor.get())?;
            rect(out, t.bounds)?;
            out.write_char('}')?;
        }
        out.write_str("]}")?;
    }
    out.write_str("]}")
}
fn overview_response(id: u64, first: usize, count: usize, state: &ReadOnlyState)
    -> Result<wf::Frame, DispatchError>
{
    let Some(o) = &state.overview else { return small_response(id, state, "unavailable"); };
    if first >= o.desktops.len() && !(first == 0 && o.desktops.is_empty()) {
        return small_response(id, state, "bad-range");
    }
    let count = count.min(o.desktops.len() - first);
    let mut out = BoundedText::new();
    fmt_overview(&mut out, id, o, first, count).map_err(|_| DispatchError::TooLarge)?;
    out.finish(wf::FrameTag::SnapshotEnvelope)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn status(n: usize, active: usize, count: u16) -> Arc<pm::Snapshot> {
        let inst = pm::InstanceId::new(1).unwrap();
        let data = pm::SnapshotData {
            phase: pm::Phase::Active,
            desktops: pm::DesktopCatalog { availability: pm::Availability::Verified,
                ordered: (1..=n).map(|id| pm::DesktopKey::new(id as u128).unwrap()).collect(),
                active: Some(pm::DesktopKey::new(active as u128).unwrap()) },
            monitors: vec![pm::MonitorSummary { id: pm::MonitorKey::new(1).unwrap(),
                managed_count: count, focused: None }],
            active_monitor: Some(pm::MonitorKey::new(1).unwrap()),
            input_available: true, maintenance: false, recovery_pending: false,
            settings: pm::SettingsMetadata { revision: 1, current_theme: pm::ThemeId::new("owner.private-theme").unwrap(),
                available_themes: vec![pm::ThemeId::new("owner.private-theme").unwrap()] },
        };
        pm::Publisher::new(inst, data).unwrap().current()
    }
    fn overview(n: usize, active: usize, count: usize) -> om::Snapshot {
        om::Snapshot {
            instance: om::InstanceKey::new(1).unwrap(), revision: 1,
            monitors: vec![om::MonitorGeometry { id: om::MonitorKey::new(1).unwrap(),
                bounds: om::Rect::new(-1920, -180, 1920, 1080) }],
            desktops: (1..=n).map(|id| om::DesktopGeometry { id: om::DesktopKey::new(id as u128).unwrap(),
                tiles: (0..if id == active { count } else { 0 }).map(|i| om::OwnedTileGeometry {
                    id: om::WindowKey::new((i + 1) as u128).unwrap(), monitor: om::MonitorKey::new(1).unwrap(),
                    bounds: om::Rect::new(-1800, -20, 800, 900),
                }).collect() }).collect(),
            active: Some(om::DesktopKey::new(active as u128).unwrap()), focus: None,
        }
    }
    fn state(n: usize, active: usize, count: u16) -> ReadOnlyState {
        ReadOnlyState::new(status(n, active, count), Some(Arc::new(overview(n, active, usize::from(count))))).unwrap()
    }
    fn hello(caps: u16, major: u16) -> wf::Frame {
        wf::Frame::hello(wf::HelloFields { protocol_major: major, min_minor: 0, max_minor: 3,
            requested_capabilities: caps }).unwrap()
    }
    fn session(s: &ReadOnlyState) -> ReadOnlySession {
        ReadOnlySession::negotiate(&hello(pm::CAP_STATUS, pm::PROTOCOL_MAJOR), s).unwrap().0
    }

    #[test]
    fn exact_closed_request_parser() {
        for req in [ReadRequest { id: 1, operation: ReadOperation::Status },
            ReadRequest { id: u64::MAX, operation: ReadOperation::Overview { first: 255, count: 16 } }] {
            assert_eq!(ReadRequest::parse(&req.frame().unwrap()), Ok(req));
        }
        for bad in ["{\"id\":0,\"operation\":\"status\"}", "{\"id\":01,\"operation\":\"status\"}",
            "{\"id\":1,\"operation\":\"focus\"}", "{\"id\":1,\"operation\":\"status\",\"x\":1}",
            "{\"id\":1,\"operation\":\"status\"} ", "{\"id\":1,\"operation\":\"overview\",\"first\":256,\"count\":1}",
            "{\"id\":1,\"operation\":\"overview\",\"first\":0,\"count\":17}",
            "{\"id\":1,\"operation\":\"overview\",\"first\":0,\"count\":0}",
            "{\"id\":18446744073709551616,\"operation\":\"status\"}"] {
            let f = wf::Frame::new(wf::FrameTag::RequestEnvelope, bad.as_bytes()).unwrap();
            assert_eq!(ReadRequest::parse(&f), Err(DispatchError::BadRequest), "{bad}");
        }
        let long = wf::Frame::new(wf::FrameTag::RequestEnvelope, &vec![b'x'; MAX_REQUEST_TEXT + 1]).unwrap();
        assert_eq!(ReadRequest::parse(&long), Err(DispatchError::BadRequest));
        assert_eq!(ReadRequest::parse(&hello(pm::CAP_STATUS, pm::PROTOCOL_MAJOR)), Err(DispatchError::WrongDirection));
    }

    #[test]
    fn negotiation_only_read_only_capability() {
        let s = state(2, 1, 0);
        let (_, w) = ReadOnlySession::negotiate(&hello(pm::CAP_STATUS, pm::PROTOCOL_MAJOR), &s).unwrap();
        let w = w.welcome_fields().unwrap();
        assert_eq!(w.granted_capabilities, pm::CAP_STATUS);
        assert_eq!(w.instance, 1);
        for caps in [0, pm::CAP_LAYOUT, pm::CAP_SUBSCRIBE | pm::CAP_STATUS, u16::MAX] {
            assert!(matches!(ReadOnlySession::negotiate(&hello(caps, pm::PROTOCOL_MAJOR), &s), Err(DispatchError::PermissionDenied)));
        }
        assert!(matches!(ReadOnlySession::negotiate(&hello(pm::CAP_STATUS, 9), &s), Err(DispatchError::BadHandshake)));
    }

    #[test]
    fn status_and_page_no_sensitive_settings_or_raw_identity() {
        let s = state(20, 13, 1);
        let mut r = session(&s);
        let f = r.dispatch(&ReadRequest { id: 1, operation: ReadOperation::Status }.frame().unwrap(), &s).unwrap();
        let txt = f.text().unwrap();
        assert_eq!(f.tag(), wf::FrameTag::SnapshotEnvelope);
        assert!(txt.contains("\"overview_available\":true"));
        assert!(txt.contains("\"type\":\"status\""));
        assert!(!txt.contains("private-theme") && !txt.contains("title") && !txt.contains("pid") && !txt.contains("hwnd"));
        let f = r.dispatch(&ReadRequest { id: 2, operation: ReadOperation::Overview { first: 12, count: 4 } }.frame().unwrap(), &s).unwrap();
        let txt = f.text().unwrap();
        assert!(txt.contains("\"total\":20,\"first\":12,\"count\":4"));
        assert!(txt.contains("\"index\":13") && txt.contains("\"index\":16"));
        assert!(!txt.contains("\"index\":17"));
        assert!(txt.contains("[-1920,-180,1920,1080]"));
        let again = ReadRequest { id: 2, operation: ReadOperation::Status }.frame().unwrap();
        assert_eq!(r.dispatch(&again, &s), Err(DispatchError::DuplicateRequest));
        let bad = ReadRequest { id: 3, operation: ReadOperation::Overview { first: 21, count: 1 } }.frame().unwrap();
        assert!(r.dispatch(&bad, &s).unwrap().text().unwrap().contains("\"status\":\"bad-range\""));
    }

    #[test]
    fn inconsistent_geometry_is_refused_and_missing_is_explicit() {
        let s = status(2, 1, 1);
        let mut o = overview(2, 1, 1); o.revision = 2;
        assert!(matches!(ReadOnlyState::new(Arc::clone(&s), Some(Arc::new(o))), Err(DispatchError::InconsistentSnapshot)));
        let mut o = overview(2, 1, 1); o.desktops.reverse();
        assert!(matches!(ReadOnlyState::new(Arc::clone(&s), Some(Arc::new(o))), Err(DispatchError::InconsistentSnapshot)));
        assert!(matches!(ReadOnlyState::new(Arc::clone(&s), Some(Arc::new(overview(2, 1, 0)))), Err(DispatchError::InconsistentSnapshot)));
        let s = ReadOnlyState::new(s, None).unwrap(); let mut r = session(&s);
        let f = ReadRequest { id: 1, operation: ReadOperation::Overview { first: 0, count: 1 } }.frame().unwrap();
        assert!(r.dispatch(&f, &s).unwrap().text().unwrap().contains("\"status\":\"unavailable\""));
    }

    #[test]
    fn large_overview_page_fails_closed_not_partial() {
        let mut o = overview(20, 1, 128);
        for (i, d) in o.desktops.iter_mut().enumerate().skip(1).take(15) {
            d.tiles = (0..128).map(|j| om::OwnedTileGeometry {
                id: om::WindowKey::new((i * 128 + j + 1) as u128).unwrap(),
                monitor: om::MonitorKey::new(1).unwrap(), bounds: om::Rect::new(-1800, 0, 800, 900),
            }).collect();
        }
        let s = ReadOnlyState::new(status(20, 1, 128), Some(Arc::new(o))).unwrap();
        let mut r = session(&s);
        let big = ReadRequest { id: 1, operation: ReadOperation::Overview { first: 0, count: 16 } }.frame().unwrap();
        let f = r.dispatch(&big, &s).unwrap();
        assert_eq!(f.tag(), wf::FrameTag::ResponseEnvelope);
        assert!(f.text().unwrap().contains("\"status\":\"too-large\""));
        let small = ReadRequest { id: 2, operation: ReadOperation::Overview { first: 0, count: 1 } }.frame().unwrap();
        assert_eq!(r.dispatch(&small, &s).unwrap().tag(), wf::FrameTag::SnapshotEnvelope);
    }
}
