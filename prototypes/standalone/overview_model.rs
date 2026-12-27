//! Pure overview model for future Hoek native virtual desktop UI.
//!
//! The input is an authoritative, already redacted snapshot of *opaque*
//! desktop/monitor/owned-window IDs and physical rectangle geometry only.
//! No screenshots, window contents/titles, HWND/PID, capture, OS calls,
//! native desktop switches, user input hooks or rendering. Cards are
//! schematic geometric previews, not live thumbnails. The host must
//! independently verify native ownership/desktop state before an action.
//! Source-only, not wired to the current release.
#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};

pub const MAX_DESKTOPS: usize = 256;
pub const MAX_MONITORS: usize = 16;
pub const MAX_TILES_PER_DESKTOP: usize = 128;
pub const MAX_TOTAL_TILES: usize = 2048;
pub const MAX_COLUMNS: usize = 8;
pub const MAX_ROWS: usize = 6;
pub const MAX_VISIBLE_CARDS: usize = MAX_COLUMNS * MAX_ROWS;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OverviewError {
    InvalidId, InvalidRevision, TooManyDesktops, TooManyMonitors,
    TooManyTiles, DuplicateId, InvalidRect, InvalidDesktopCatalog,
    InvalidMonitor, InvalidFocus, InvalidStyle, StaleSnapshot,
    InstanceMismatch, CounterExhausted, StaleView, UnknownDesktop,
}

macro_rules! opaque_id {
    ($name:ident) => {
        #[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Ord, PartialOrd)]
        pub struct $name(u128);
        impl $name {
            pub fn new(value: u128) -> Result<Self, OverviewError> {
                if value == 0 { Err(OverviewError::InvalidId) } else { Ok(Self(value)) }
            }
            pub fn get(self) -> u128 { self.0 }
        }
    };
}
opaque_id!(InstanceKey);
opaque_id!(DesktopKey);
opaque_id!(MonitorKey);
opaque_id!(WindowKey);

/// Integer physical pixels, signed virtual-screen origin. This model never
/// scales by a second DPI multiplier; the native adapter supplies real
/// physical coordinates. Target UI geometry uses the same signed type.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Rect { pub x: i32, pub y: i32, pub width: i32, pub height: i32 }
impl Rect {
    pub const fn new(x: i32, y: i32, width: i32, height: i32) -> Self {
        Self { x, y, width, height }
    }
    fn left(self) -> i64 { i64::from(self.x) }
    fn top(self) -> i64 { i64::from(self.y) }
    fn right(self) -> i64 { self.left() + i64::from(self.width) }
    fn bottom(self) -> i64 { self.top() + i64::from(self.height) }
    fn validate(self) -> Result<(), OverviewError> {
        if self.width <= 0 || self.height <= 0 ||
            self.right() > i64::from(i32::MAX) || self.bottom() > i64::from(i32::MAX) {
            Err(OverviewError::InvalidRect)
        } else { Ok(()) }
    }
    pub fn contains(self, point: Point) -> bool {
        i64::from(point.x) >= self.left() && i64::from(point.x) < self.right() &&
        i64::from(point.y) >= self.top() && i64::from(point.y) < self.bottom()
    }
    pub fn contains_rect(self, other: Rect) -> bool {
        other.left() >= self.left() && other.right() <= self.right() &&
        other.top() >= self.top() && other.bottom() <= self.bottom()
    }
    fn intersect(self, other: Rect) -> Option<Rect> {
        edge_rect(self.left().max(other.left()), self.top().max(other.top()),
            self.right().min(other.right()), self.bottom().min(other.bottom()))
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Point { pub x: i32, pub y: i32 }

fn edge_rect(l: i64, t: i64, r: i64, b: i64) -> Option<Rect> {
    if r <= l || b <= t { return None; }
    let rect = Rect::new(l.try_into().ok()?, t.try_into().ok()?,
        r.checked_sub(l)?.try_into().ok()?, b.checked_sub(t)?.try_into().ok()?);
    rect.validate().ok()?;
    Some(rect)
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MonitorGeometry { pub id: MonitorKey, pub bounds: Rect }

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OwnedTileGeometry {
    pub id: WindowKey,
    pub monitor: MonitorKey,
    /// Full native physical geometry. May be partly/off camera. Only its
    /// intersection with its own monitor can appear in the schematic.
    pub bounds: Rect,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DesktopGeometry {
    pub id: DesktopKey,
    /// Only known manager-owned tiles assigned to this genuine native
    /// desktop; a missing/unknown tile is not reconstructed.
    pub tiles: Vec<OwnedTileGeometry>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FocusGeometry { pub desktop: DesktopKey, pub monitor: MonitorKey, pub window: WindowKey }

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Snapshot {
    pub instance: InstanceKey,
    pub revision: u64,
    pub monitors: Vec<MonitorGeometry>,
    /// Actual native order, never fake slots.
    pub desktops: Vec<DesktopGeometry>,
    pub active: Option<DesktopKey>,
    /// Actual current owned focus only, not remembered selection on another
    /// desktop and not a guess if backend/window identity is unavailable.
    pub focus: Option<FocusGeometry>,
}
impl Snapshot {
    pub fn validate(&self) -> Result<(), OverviewError> {
        if self.revision == 0 { return Err(OverviewError::InvalidRevision); }
        if self.desktops.len() > MAX_DESKTOPS { return Err(OverviewError::TooManyDesktops); }
        if self.monitors.len() > MAX_MONITORS { return Err(OverviewError::TooManyMonitors); }
        let mut monitors = BTreeSet::new();
        for m in &self.monitors {
            m.bounds.validate()?;
            if !monitors.insert(m.id) { return Err(OverviewError::DuplicateId); }
        }
        let mut desktops = BTreeSet::new();
        let mut tiles = BTreeSet::new();
        let mut count = 0usize;
        for d in &self.desktops {
            if !desktops.insert(d.id) { return Err(OverviewError::DuplicateId); }
            if d.tiles.len() > MAX_TILES_PER_DESKTOP || count + d.tiles.len() > MAX_TOTAL_TILES {
                return Err(OverviewError::TooManyTiles);
            }
            count += d.tiles.len();
            for tile in &d.tiles {
                tile.bounds.validate()?;
                if !monitors.contains(&tile.monitor) { return Err(OverviewError::InvalidMonitor); }
                // Owner-only identity should not appear in several native
                // desktops, eliminating ambiguous pinned/cross-GUID targets.
                if !tiles.insert(tile.id) { return Err(OverviewError::DuplicateId); }
            }
        }
        match self.active {
            Some(id) if desktops.contains(&id) => {}
            None if desktops.is_empty() => {}
            _ => return Err(OverviewError::InvalidDesktopCatalog),
        }
        if let Some(f) = self.focus {
            if self.active != Some(f.desktop) ||
                !self.desktops.iter().any(|d| d.id == f.desktop &&
                    d.tiles.iter().any(|t| t.id == f.window && t.monitor == f.monitor)) {
                return Err(OverviewError::InvalidFocus);
            }
        }
        Ok(())
    }
    fn index(&self, id: DesktopKey) -> Option<usize> { self.desktops.iter().position(|d| d.id == id) }
}

/// Responsive page of cards. All dimensions in already physical pixels;
/// native UI can resolve owner-configured DP to physical pixels first.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct OverviewStyle {
    pub outer_padding: i32,
    pub card_gap: i32,
    pub min_card_width: i32,
    pub min_card_height: i32,
    pub label_height: i32,
    pub preview_padding: i32,
    pub max_columns: usize,
    pub max_rows: usize,
}
impl Default for OverviewStyle {
    fn default() -> Self {
        Self { outer_padding: 16, card_gap: 12, min_card_width: 220, min_card_height: 150,
            label_height: 24, preview_padding: 8, max_columns: 6, max_rows: 4 }
    }
}
impl OverviewStyle {
    fn validate(self) -> Result<(), OverviewError> {
        if !(0..=512).contains(&self.outer_padding) || !(0..=512).contains(&self.card_gap) ||
            !(1..=8192).contains(&self.min_card_width) || !(1..=8192).contains(&self.min_card_height) ||
            !(0..=256).contains(&self.label_height) || !(0..=256).contains(&self.preview_padding) ||
            !(1..=MAX_COLUMNS).contains(&self.max_columns) || !(1..=MAX_ROWS).contains(&self.max_rows) {
            return Err(OverviewError::InvalidStyle);
        }
        Ok(())
    }
}

fn inset(rect: Rect, requested: i32) -> Rect {
    // At least one physical pixel survives on a positive viewport.
    let x = requested.min((rect.width - 1) / 2);
    let y = requested.min((rect.height - 1) / 2);
    Rect::new(rect.x + x, rect.y + y, rect.width - 2 * x, rect.height - 2 * y)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct WideBounds { l: i64, t: i64, r: i64, b: i64 }
impl WideBounds {
    fn union(monitors: &[MonitorGeometry]) -> Option<Self> {
        let first = monitors.first()?.bounds;
        let mut u = Self { l: first.left(), t: first.top(), r: first.right(), b: first.bottom() };
        for m in monitors.iter().skip(1) {
            let r = m.bounds;
            u.l = u.l.min(r.left()); u.t = u.t.min(r.top());
            u.r = u.r.max(r.right()); u.b = u.b.max(r.bottom());
        }
        Some(u)
    }
}

/// Map one virtual-screen topology with a *single* rational aspect fit.
/// Using individual monitor fits would distort topology or negative origins.
/// Integer edge mapping preserves adjacency and gaps (up to one-pixel
/// quantization). Collapsed tiny rectangles are omitted rather than inflated.
struct TopologyFit {
    source: WideBounds,
    origin_x: i64,
    origin_y: i64,
    num: i64,
    den: i64,
}
impl TopologyFit {
    fn new(monitors: &[MonitorGeometry], target: Rect) -> Option<Self> {
        let source = WideBounds::union(monitors)?;
        let w = source.r - source.l;
        let h = source.b - source.t;
        if w <= 0 || h <= 0 { return None; }
        let tw = i64::from(target.width);
        let th = i64::from(target.height);
        let (num, den) = if i128::from(tw) * i128::from(h) <= i128::from(th) * i128::from(w) {
            (tw, w)
        } else { (th, h) };
        let product = |n: i64| ((i128::from(n) * i128::from(num)) / i128::from(den)) as i64;
        let sw = product(w);
        let sh = product(h);
        if sw <= 0 || sh <= 0 { return None; } // no fake one-pixel distortion
        Some(Self { source, origin_x: target.left() + (tw - sw) / 2,
            origin_y: target.top() + (th - sh) / 2, num, den })
    }
    fn scale(&self, n: i64) -> i64 {
        // Inputs are nonnegative offsets within validated i64 union;
        // i128 avoids overflow near extreme signed physical coordinates.
        ((i128::from(n) * i128::from(self.num)) / i128::from(self.den)) as i64
    }
    fn map(&self, source: Rect) -> Option<Rect> {
        if source.left() < self.source.l || source.right() > self.source.r ||
            source.top() < self.source.t || source.bottom() > self.source.b { return None; }
        edge_rect(self.origin_x + self.scale(source.left() - self.source.l),
            self.origin_y + self.scale(source.top() - self.source.t),
            self.origin_x + self.scale(source.right() - self.source.l),
            self.origin_y + self.scale(source.bottom() - self.source.t))
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TilePreview { pub id: WindowKey, pub rect: Rect, pub focused: bool }

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MonitorPreview {
    pub id: MonitorKey,
    pub rect: Rect,
    pub focused: bool,
    pub tiles: Vec<TilePreview>,
    /// Geometry off its own monitor or below pixel resolution is omitted,
    /// not reprojected to another output. The count remains truthful.
    pub omitted_tiles: usize,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DesktopCard {
    pub id: DesktopKey,
    /// One-based current OS order, not identity or a 1..9 restriction.
    pub index: usize,
    pub rect: Rect,
    pub preview_area: Option<Rect>,
    pub active: bool,
    pub selected: bool,
    pub has_owned_focus: bool,
    pub monitors: Vec<MonitorPreview>,
    pub omitted_monitors: usize,
    pub total_tiles: usize,
    pub omitted_tiles: usize,
}

fn preview_card(snapshot: &Snapshot, d: &DesktopGeometry, index: usize,
    selected: Option<DesktopKey>, rect: Rect, style: OverviewStyle) -> DesktopCard
{
    let label = style.label_height.min(rect.height);
    let preview = edge_rect(rect.left(), rect.top() + i64::from(label), rect.right(), rect.bottom())
        .map(|r| inset(r, style.preview_padding));
    let let_focus = snapshot.focus.filter(|f| f.desktop == d.id);
    let mut monitors = Vec::new();
    let mut omitted_monitors = 0;
    let mut omitted_tiles = 0;
    if let Some(fit) = preview.and_then(|r| TopologyFit::new(&snapshot.monitors, r)) {
        // Group once per card, stable monitor order and original tile order.
        let mut by_monitor: BTreeMap<MonitorKey, Vec<&OwnedTileGeometry>> = BTreeMap::new();
        for tile in &d.tiles { by_monitor.entry(tile.monitor).or_default().push(tile); }
        for m in &snapshot.monitors {
            let owned = by_monitor.remove(&m.id).unwrap_or_default();
            if let Some(mapped) = fit.map(m.bounds) {
                let mut tiles = Vec::new();
                let mut hidden = 0;
                for t in owned {
                    // Clip before projection so no window bleeds onto another
                    // monitor or preview card, even when physical coords overlap.
                    if let Some(tile_rect) = t.bounds.intersect(m.bounds).and_then(|r| fit.map(r)) {
                        tiles.push(TilePreview { id: t.id, rect: tile_rect,
                            focused: let_focus.is_some_and(|f| f.window == t.id && f.monitor == m.id) });
                    } else { hidden += 1; }
                }
                omitted_tiles += hidden;
                monitors.push(MonitorPreview { id: m.id, rect: mapped,
                    focused: let_focus.is_some_and(|f| f.monitor == m.id),
                    tiles, omitted_tiles: hidden });
            } else {
                omitted_monitors += 1;
                omitted_tiles += owned.len();
            }
        }
    } else {
        omitted_monitors = snapshot.monitors.len();
        omitted_tiles = d.tiles.len();
    }
    DesktopCard { id: d.id, index, rect, preview_area: preview, active: snapshot.active == Some(d.id),
        selected: selected == Some(d.id), has_owned_focus: let_focus.is_some(), monitors,
        omitted_monitors, total_tiles: d.tiles.len(), omitted_tiles }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SnapshotStamp { instance: InstanceKey, revision: u64 }
impl SnapshotStamp {
    pub fn instance(self) -> InstanceKey { self.instance }
    pub fn revision(self) -> u64 { self.revision }
}
impl From<&Snapshot> for SnapshotStamp {
    fn from(s: &Snapshot) -> Self { Self { instance: s.instance, revision: s.revision } }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ViewStamp { snapshot: SnapshotStamp, generation: u64 }
impl ViewStamp {
    pub fn snapshot(self) -> SnapshotStamp { self.snapshot }
    pub fn generation(self) -> u64 { self.generation }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ActivationTarget { stamp: ViewStamp, desktop: DesktopKey }
impl ActivationTarget {
    pub fn desktop(self) -> DesktopKey { self.desktop }
    pub fn stamp(self) -> ViewStamp { self.stamp }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OverviewLayout {
    stamp: ViewStamp,
    viewport: Rect,
    columns: usize,
    rows: usize,
    first_index: usize, // zero based
    cards: Vec<DesktopCard>,
    hidden_before: usize,
    hidden_after: usize,
}
impl OverviewLayout {
    pub fn stamp(&self) -> ViewStamp { self.stamp }
    pub fn viewport(&self) -> Rect { self.viewport }
    pub fn columns(&self) -> usize { self.columns }
    pub fn rows(&self) -> usize { self.rows }
    pub fn first_index(&self) -> usize { self.first_index }
    pub fn cards(&self) -> &[DesktopCard] { &self.cards }
    pub fn hidden_before(&self) -> usize { self.hidden_before }
    pub fn hidden_after(&self) -> usize { self.hidden_after }
    /// Gaps, outside viewport, and blank page cells do not have a target.
    pub fn hit_test(&self, point: Point) -> Option<ActivationTarget> {
        let card = self.cards.iter().find(|c| c.rect.contains(point))?;
        Some(ActivationTarget { stamp: self.stamp, desktop: card.id })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Navigation { Left, Right, Up, Down, Home, End, PageUp, PageDown }

fn fit_count(length: i32, gap: i32, minimum: i32, cap: usize) -> usize {
    let n = (i64::from(length) + i64::from(gap)) / (i64::from(minimum) + i64::from(gap));
    (n.max(1) as usize).min(cap)
}
fn cell(start: i32, length: i32, n: usize, gap: i32, i: usize) -> (i32, i32) {
    // n fits by minimum-positive width/height, or equals 1 on tiny areas.
    let n = n as i64;
    let i = i as i64;
    let gap = i64::from(gap);
    let avail = i64::from(length) - gap * (n - 1);
    let base = avail / n;
    let rem = avail % n;
    let offset = i * (base + gap) + i.min(rem);
    ( (i64::from(start) + offset) as i32, (base + if i < rem { 1 } else { 0 }) as i32 )
}

/// Owns selection independently from the actual OS active desktop. Snapshot
/// changes preserve a still-present selected ID, never its old slot. A
/// different server instance requires explicit reset by authenticated host.
pub struct OverviewModel {
    snapshot: Snapshot,
    selected: Option<DesktopKey>,
    view_generation: u64,
    last_view: Option<ViewStamp>,
}
impl OverviewModel {
    pub fn new(snapshot: Snapshot) -> Result<Self, OverviewError> {
        snapshot.validate()?;
        let selected = snapshot.active;
        Ok(Self { snapshot, selected, view_generation: 0, last_view: None })
    }
    pub fn selected(&self) -> Option<DesktopKey> { self.selected }
    pub fn snapshot_stamp(&self) -> SnapshotStamp { (&self.snapshot).into() }

    pub fn update(&mut self, snapshot: Snapshot) -> Result<bool, OverviewError> {
        snapshot.validate()?;
        if snapshot.instance != self.snapshot.instance { return Err(OverviewError::InstanceMismatch); }
        if snapshot.revision < self.snapshot.revision { return Err(OverviewError::StaleSnapshot); }
        if snapshot.revision == self.snapshot.revision {
            return if snapshot == self.snapshot { Ok(false) } else { Err(OverviewError::StaleSnapshot) };
        }
        // Selection removed: fall back to actual known active desktop, or None.
        self.selected = self.selected.filter(|id| snapshot.index(*id).is_some()).or(snapshot.active);
        self.snapshot = snapshot;
        self.last_view = None;
        Ok(true)
    }
    /// Only on explicitly verified new authority; receiving an arbitrary
    /// different instance in a late event is not permission to reset.
    pub fn reset_instance(&mut self, snapshot: Snapshot) -> Result<(), OverviewError> {
        snapshot.validate()?;
        if snapshot.instance == self.snapshot.instance { return Err(OverviewError::InstanceMismatch); }
        self.selected = snapshot.active;
        self.snapshot = snapshot;
        self.view_generation = 0;
        self.last_view = None;
        Ok(())
    }

    /// Build a new view token every render/layout. Queued clicks from a
    /// previous placement, viewport or selection cannot target this view.
    /// Draw/re-layout after keyboard selection changes before next input.
    pub fn layout(&mut self, viewport: Rect, style: OverviewStyle) -> Result<OverviewLayout, OverviewError> {
        // A failed redraw invalidates the previously actionable hit map too.
        self.last_view = None;
        viewport.validate()?;
        style.validate()?;
        let generation = self.view_generation.checked_add(1).ok_or(OverviewError::CounterExhausted)?;
        let stamp = ViewStamp { snapshot: self.snapshot_stamp(), generation };
        let count = self.snapshot.desktops.len();
        let area = inset(viewport, style.outer_padding);
        let (columns, rows, first_index, cards) = if count == 0 {
            (0, 0, 0, Vec::new())
        } else {
            let cols = fit_count(area.width, style.card_gap, style.min_card_width, style.max_columns).min(count);
            let row_count = fit_count(area.height, style.card_gap, style.min_card_height, style.max_rows)
                .min(count.div_ceil(cols));
            let per_page = cols * row_count;
            let selected_index = self.selected.and_then(|id| self.snapshot.index(id)).unwrap_or(0);
            let first = selected_index / per_page * per_page;
            let mut cards = Vec::with_capacity(per_page.min(count - first));
            for (i, d) in self.snapshot.desktops.iter().skip(first).take(per_page).enumerate() {
                let (x, w) = cell(area.x, area.width, cols, style.card_gap, i % cols);
                let (y, h) = cell(area.y, area.height, row_count, style.card_gap, i / cols);
                cards.push(preview_card(&self.snapshot, d, first + i + 1, self.selected,
                    Rect::new(x, y, w, h), style));
            }
            (cols, row_count, first, cards)
        };
        let hidden_after = count - first_index - cards.len();
        self.view_generation = generation;
        self.last_view = Some(stamp);
        Ok(OverviewLayout { stamp, viewport, columns, rows, first_index,
            cards, hidden_before: first_index, hidden_after })
    }
    fn check_view(&self, stamp: ViewStamp) -> Result<(), OverviewError> {
        if self.last_view == Some(stamp) && stamp.snapshot == self.snapshot_stamp() {
            Ok(())
        } else { Err(OverviewError::StaleView) }
    }
    pub fn navigate(&mut self, view: &OverviewLayout, direction: Navigation) -> Result<Option<DesktopKey>, OverviewError> {
        self.check_view(view.stamp)?;
        let Some(id) = self.selected else { return Ok(None); };
        let current = self.snapshot.index(id).ok_or(OverviewError::UnknownDesktop)?;
        let count = self.snapshot.desktops.len();
        if view.columns == 0 || view.rows == 0 || count == 0 { return Ok(None); }
        let cols = view.columns;
        let per_page = cols * view.rows;
        let col = current % cols;
        let last = count - 1;
        let next = match direction {
            Navigation::Left if col > 0 => current - 1,
            Navigation::Right if col + 1 < cols && current < last => current + 1,
            Navigation::Up => current.checked_sub(cols).unwrap_or(current),
            Navigation::Down if current / cols < last / cols => (current + cols).min(last),
            Navigation::Home => 0,
            Navigation::End => last,
            Navigation::PageUp => current.saturating_sub(per_page),
            Navigation::PageDown => current.saturating_add(per_page).min(last),
            _ => current,
        };
        if next == current { return Ok(None); }
        let selected = self.snapshot.desktops[next].id;
        self.selected = Some(selected);
        self.last_view = None;
        Ok(Some(selected))
    }
    /// Selection from real hit result; does not activate the OS desktop.
    pub fn select(&mut self, target: ActivationTarget) -> Result<bool, OverviewError> {
        let id = self.resolve_activation(target)?;
        if self.selected == Some(id) { return Ok(false); }
        self.selected = Some(id);
        self.last_view = None;
        Ok(true)
    }
    pub fn activation_for_selection(&self, view: &OverviewLayout) -> Result<Option<ActivationTarget>, OverviewError> {
        self.check_view(view.stamp)?;
        let Some(id) = self.selected else { return Ok(None); };
        if !view.cards.iter().any(|c| c.id == id) { return Err(OverviewError::UnknownDesktop); }
        Ok(Some(ActivationTarget { stamp: view.stamp, desktop: id }))
    }
    /// Resolve only a view's actual typed target. This is not a native
    /// switch authorization; host rechecks genuine current GUID/catalog and
    /// live user action before invoking existing verified native adapter.
    pub fn resolve_activation(&self, target: ActivationTarget) -> Result<DesktopKey, OverviewError> {
        self.check_view(target.stamp)?;
        if self.snapshot.index(target.desktop).is_none() {
            return Err(OverviewError::UnknownDesktop);
        }
        Ok(target.desktop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn instance(n: u128) -> InstanceKey { InstanceKey::new(n).unwrap() }
    fn desk(n: u128) -> DesktopKey { DesktopKey::new(n).unwrap() }
    fn mon(n: u128) -> MonitorKey { MonitorKey::new(n).unwrap() }
    fn win(n: u128) -> WindowKey { WindowKey::new(n).unwrap() }
    fn monitors() -> Vec<MonitorGeometry> {
        vec![
            MonitorGeometry { id: mon(1), bounds: Rect::new(-1920, 0, 1920, 1080) },
            MonitorGeometry { id: mon(2), bounds: Rect::new(0, -360, 2560, 1440) },
        ]
    }
    fn snapshot(n: usize, active: Option<usize>) -> Snapshot {
        Snapshot {
            instance: instance(1), revision: 1, monitors: monitors(),
            desktops: (1..=n).map(|i| DesktopGeometry { id: desk(i as u128), tiles: vec![] }).collect(),
            active: active.map(|n| desk(n as u128)), focus: None,
        }
    }
    fn style() -> OverviewStyle {
        OverviewStyle { outer_padding: 0, card_gap: 10, min_card_width: 200,
            min_card_height: 150, label_height: 20, preview_padding: 4, max_columns: 4, max_rows: 2 }
    }
    const AREA: Rect = Rect::new(-900, -20, 900, 320);

    #[test]
    fn exact_single_scale_for_mixed_negative_monitor_topology() {
        let m = monitors();
        let target = Rect::new(10, -20, 448, 144);
        let fit = TopologyFit::new(&m, target).unwrap();
        assert_eq!(fit.map(m[0].bounds), Some(Rect::new(10, 16, 192, 108)));
        assert_eq!(fit.map(m[1].bounds), Some(Rect::new(202, -20, 256, 144)));
        // Target letterboxes vertically, not individually rescaling monitors.
        let tall = TopologyFit::new(&m, Rect::new(10, -20, 448, 244)).unwrap();
        assert_eq!(tall.map(m[0].bounds), Some(Rect::new(10, 66, 192, 108)));
        assert_eq!(tall.map(m[1].bounds), Some(Rect::new(202, 30, 256, 144)));
        // Same physical topology translated to different virtual-screen origin.
        let mut shifted = m.clone();
        for m in &mut shifted { m.bounds.x += 4000; m.bounds.y -= 2000; }
        let shifted_fit = TopologyFit::new(&shifted, target).unwrap();
        assert_eq!(shifted_fit.map(shifted[0].bounds), fit.map(m[0].bounds));
        assert_eq!(shifted_fit.map(shifted[1].bounds), fit.map(m[1].bounds));
    }

    #[test]
    fn signed_extreme_union_and_adjacent_monitor_gap() {
        let m = vec![
            MonitorGeometry { id: mon(1), bounds: Rect::new(i32::MIN, 0, 1_000_000_000, 1_000_000_000) },
            MonitorGeometry { id: mon(2), bounds: Rect::new(i32::MAX - 1_000_000_000, -100, 1_000_000_000, 1_000_000_000) },
        ];
        let target = Rect::new(-300, -20, 800, 200);
        let fit = TopologyFit::new(&m, target).unwrap();
        let a = fit.map(m[0].bounds).unwrap(); let b = fit.map(m[1].bounds).unwrap();
        assert!(target.contains_rect(a) && target.contains_rect(b));
        assert!(a.right() < b.left());
        assert_eq!(fit.source.r - fit.source.l, u32::MAX as i64);
    }

    #[test]
    fn clips_owned_tiles_to_their_own_monitor_and_marks_focus() {
        let mut s = snapshot(2, Some(2));
        s.desktops[0].tiles.push(OwnedTileGeometry { id: win(1), monitor: mon(1),
            bounds: Rect::new(-1900, 40, 1000, 800) });
        s.desktops[1].tiles = vec![
            OwnedTileGeometry { id: win(2), monitor: mon(1), bounds: Rect::new(-100, 0, 800, 900) },
            OwnedTileGeometry { id: win(3), monitor: mon(1), bounds: Rect::new(20, 0, 200, 300) },
            OwnedTileGeometry { id: win(4), monitor: mon(2), bounds: Rect::new(40, -400, 900, 900) },
        ];
        s.focus = Some(FocusGeometry { desktop: desk(2), monitor: mon(1), window: win(2) });
        let mut model = OverviewModel::new(s).unwrap();
        let view = model.layout(AREA, style()).unwrap();
        let a = &view.cards()[0]; let b = &view.cards()[1];
        assert!(!a.active && !a.has_owned_focus && !a.selected);
        assert!(b.active && b.has_owned_focus && b.selected);
        assert_eq!(b.total_tiles, 3); assert_eq!(b.omitted_tiles, 1);
        assert!(b.monitors[0].focused && !b.monitors[1].focused);
        assert!(b.monitors[0].tiles[0].focused);
        assert_eq!(b.monitors[0].tiles[0].rect.right(), b.monitors[0].rect.right());
        for card in view.cards() {
            for m in &card.monitors {
                assert!(card.preview_area.unwrap().contains_rect(m.rect));
                for tile in &m.tiles { assert!(m.rect.contains_rect(tile.rect)); }
            }
        }
    }

    #[test]
    fn bounded_paging_real_count_and_selection_navigation() {
        let mut model = OverviewModel::new(snapshot(256, Some(17))).unwrap();
        let mut view = model.layout(AREA, style()).unwrap();
        assert_eq!((view.columns(), view.rows()), (4, 2));
        assert_eq!(view.first_index(), 16);
        assert_eq!(view.hidden_before(), 16);
        assert_eq!(view.hidden_after(), 232);
        assert_eq!(view.cards().len(), 8);
        assert_eq!(view.cards()[0].index, 17);
        assert_eq!(model.navigate(&view, Navigation::PageUp), Ok(Some(desk(9))));
        assert_eq!(model.navigate(&view, Navigation::Right), Err(OverviewError::StaleView));
        view = model.layout(AREA, style()).unwrap();
        assert_eq!(view.first_index(), 8);
        assert_eq!(model.navigate(&view, Navigation::End), Ok(Some(desk(256))));
        view = model.layout(AREA, style()).unwrap();
        assert_eq!(view.first_index(), 248);
        assert_eq!(view.hidden_after(), 0);
        assert_eq!(view.cards().last().unwrap().index, 256);
        assert_eq!(model.navigate(&view, Navigation::Right), Ok(None));
        let target = model.activation_for_selection(&view).unwrap().unwrap();
        assert_eq!(model.resolve_activation(target), Ok(desk(256)));
        // Active desktop remains 17, not the keyboard-selected card.
        assert!(!view.cards().iter().any(|c| c.active));
        assert!(view.cards().last().unwrap().selected);
        assert_eq!(model.navigate(&view, Navigation::Home), Ok(Some(desk(1))));
    }

    #[test]
    fn navigation_no_row_wrap_and_incomplete_final_row() {
        let mut model = OverviewModel::new(snapshot(11, Some(4))).unwrap();
        let view = model.layout(AREA, style()).unwrap();
        assert_eq!(model.navigate(&view, Navigation::Right), Ok(None));
        assert_eq!(model.navigate(&view, Navigation::Down), Ok(Some(desk(8))));
        let view = model.layout(AREA, style()).unwrap();
        assert_eq!(model.navigate(&view, Navigation::Down), Ok(Some(desk(11))));
        let view = model.layout(AREA, style()).unwrap();
        assert_eq!(view.first_index(), 8);
        assert_eq!(view.cards().len(), 3);
        assert_eq!(model.navigate(&view, Navigation::Down), Ok(None));
        assert_eq!(model.navigate(&view, Navigation::Left), Ok(Some(desk(10))));
    }

    #[test]
    fn grid_nonoverlap_hit_test_gaps_and_stale_view() {
        let mut model = OverviewModel::new(snapshot(12, Some(1))).unwrap();
        let view = model.layout(AREA, style()).unwrap();
        for (i, a) in view.cards().iter().enumerate() {
            assert!(AREA.contains_rect(a.rect));
            for b in view.cards().iter().skip(i + 1) { assert!(a.rect.intersect(b.rect).is_none()); }
        }
        let first = &view.cards()[0];
        let target = view.hit_test(Point { x: first.rect.x, y: first.rect.y }).unwrap();
        assert_eq!(model.resolve_activation(target), Ok(desk(1)));
        assert!(view.hit_test(Point { x: first.rect.right() as i32, y: first.rect.y }).is_none());
        let next_view = model.layout(Rect::new(0, 0, 700, 500), style()).unwrap();
        assert_eq!(model.resolve_activation(target), Err(OverviewError::StaleView));
        let card = &next_view.cards()[1];
        let hit = next_view.hit_test(Point { x: card.rect.x, y: card.rect.y }).unwrap();
        assert_eq!(model.select(hit), Ok(true));
        assert_eq!(model.selected(), Some(desk(2)));
        assert_eq!(model.resolve_activation(hit), Err(OverviewError::StaleView));
    }

    #[test]
    fn reorder_preserves_id_not_slot_old_snapshot_and_instance_rejected() {
        let mut s = snapshot(4, Some(2));
        let mut model = OverviewModel::new(s.clone()).unwrap();
        let view = model.layout(AREA, style()).unwrap();
        let old = model.activation_for_selection(&view).unwrap().unwrap();
        s.revision = 2;
        s.desktops.reverse();
        assert_eq!(model.update(s.clone()), Ok(true));
        assert_eq!(model.selected(), Some(desk(2)));
        assert_eq!(model.resolve_activation(old), Err(OverviewError::StaleView));
        let view = model.layout(AREA, style()).unwrap();
        assert_eq!(view.cards().iter().find(|c| c.selected).unwrap().index, 3);
        let t = model.activation_for_selection(&view).unwrap().unwrap();
        assert_eq!(model.resolve_activation(t), Ok(desk(2)));
        assert_eq!(model.update(s.clone()), Ok(false));
        let mut bad = s.clone(); bad.active = Some(desk(1));
        assert_eq!(model.update(bad), Err(OverviewError::StaleSnapshot));
        let mut old = s.clone(); old.revision = 1;
        assert_eq!(model.update(old), Err(OverviewError::StaleSnapshot));
        s.revision = 3; s.desktops.retain(|d| d.id != desk(2)); s.active = Some(desk(3));
        assert_eq!(model.update(s.clone()), Ok(true));
        assert_eq!(model.selected(), Some(desk(3)));
        assert_eq!(model.resolve_activation(t), Err(OverviewError::StaleView));
        s.instance = instance(2); s.revision = 1; s.active = Some(desk(1));
        assert_eq!(model.update(s.clone()), Err(OverviewError::InstanceMismatch));
        assert_eq!(model.reset_instance(s), Ok(()));
        assert_eq!(model.selected(), Some(desk(1)));
    }

    #[test]
    fn empty_tiny_and_no_monitor_snapshots_no_fabricated_cards() {
        let mut model = OverviewModel::new(snapshot(0, None)).unwrap();
        let v = model.layout(AREA, style()).unwrap();
        assert!(v.cards().is_empty());
        assert_eq!((v.columns(), v.rows()), (0, 0));
        assert_eq!(model.navigate(&v, Navigation::End), Ok(None));
        assert_eq!(model.activation_for_selection(&v), Ok(None));
        assert!(v.hit_test(Point { x: AREA.x, y: AREA.y }).is_none());

        let mut s = snapshot(3, Some(2)); s.monitors.clear();
        model = OverviewModel::new(s).unwrap();
        let tiny = Rect::new(-3, -4, 1, 1);
        let v = model.layout(tiny, OverviewStyle::default()).unwrap();
        assert_eq!((v.columns(), v.rows()), (1, 1));
        assert_eq!(v.cards().len(), 1);
        assert_eq!(v.cards()[0].rect, tiny);
        assert_eq!(v.cards()[0].id, desk(2));
        assert!(v.cards()[0].preview_area.is_none());
        assert!(v.cards()[0].monitors.is_empty());
    }

    #[test]
    fn malformed_catalog_bounds_focus_and_counts() {
        let mut s = snapshot(1, Some(1));
        s.revision = 0; assert_eq!(s.validate(), Err(OverviewError::InvalidRevision));
        s = snapshot(257, Some(1)); assert_eq!(s.validate(), Err(OverviewError::TooManyDesktops));
        s = snapshot(1, None); assert_eq!(s.validate(), Err(OverviewError::InvalidDesktopCatalog));
        s = snapshot(1, Some(2)); assert_eq!(s.validate(), Err(OverviewError::InvalidDesktopCatalog));
        s = snapshot(1, Some(1)); s.desktops.push(s.desktops[0].clone());
        assert_eq!(s.validate(), Err(OverviewError::DuplicateId));
        s = snapshot(1, Some(1)); s.monitors = vec![s.monitors[0].clone(); MAX_MONITORS + 1];
        assert_eq!(s.validate(), Err(OverviewError::TooManyMonitors));
        s = snapshot(1, Some(1)); s.monitors.push(s.monitors[0].clone());
        assert_eq!(s.validate(), Err(OverviewError::DuplicateId));
        s = snapshot(1, Some(1)); s.monitors[0].bounds = Rect::new(i32::MAX, 0, 1, 1);
        assert_eq!(s.validate(), Err(OverviewError::InvalidRect));
        s = snapshot(1, Some(1)); s.desktops[0].tiles.push(OwnedTileGeometry {
            id: win(1), monitor: mon(3), bounds: Rect::new(0, 0, 1, 1) });
        assert_eq!(s.validate(), Err(OverviewError::InvalidMonitor));
        s.desktops[0].tiles[0].monitor = mon(1);
        s.focus = Some(FocusGeometry { desktop: desk(1), monitor: mon(2), window: win(1) });
        assert_eq!(s.validate(), Err(OverviewError::InvalidFocus));
        s.focus = None;
        s.desktops[0].tiles = vec![s.desktops[0].tiles[0].clone(); MAX_TILES_PER_DESKTOP + 1];
        assert_eq!(s.validate(), Err(OverviewError::TooManyTiles));
        s = snapshot(MAX_TOTAL_TILES / MAX_TILES_PER_DESKTOP + 1, Some(1));
        for (i,d) in s.desktops.iter_mut().enumerate() {
            d.tiles = (0..MAX_TILES_PER_DESKTOP).map(|j| OwnedTileGeometry {
                id: win((i * MAX_TILES_PER_DESKTOP + j + 1) as u128),
                monitor: mon(1), bounds: Rect::new(-100, 0, 100, 100),
            }).collect();
        }
        assert_eq!(s.validate(), Err(OverviewError::TooManyTiles));
        s = snapshot(2, Some(1));
        let tile = OwnedTileGeometry { id: win(1), monitor: mon(1), bounds: Rect::new(-100, 0, 100, 100) };
        s.desktops[0].tiles.push(tile.clone()); s.desktops[1].tiles.push(tile);
        assert_eq!(s.validate(), Err(OverviewError::DuplicateId));
    }

    #[test]
    fn upper_grid_bound_and_invalid_style_or_view_generation() {
        let mut model = OverviewModel::new(snapshot(MAX_DESKTOPS, Some(100))).unwrap();
        let viewport = Rect::new(-2000, -1000, 4000, 2000);
        let style = OverviewStyle { max_columns: MAX_COLUMNS, max_rows: MAX_ROWS,
            min_card_width: 1, min_card_height: 1, ..OverviewStyle::default() };
        let v = model.layout(viewport, style).unwrap();
        assert_eq!((v.columns(), v.rows()), (MAX_COLUMNS, MAX_ROWS));
        assert!(v.cards().len() <= MAX_VISIBLE_CARDS);
        assert!(v.cards().iter().all(|c| viewport.contains_rect(c.rect)));
        let bad = OverviewStyle { max_columns: 0, ..style };
        let previous = model.activation_for_selection(&v).unwrap().unwrap();
        assert_eq!(model.layout(viewport, bad), Err(OverviewError::InvalidStyle));
        assert_eq!(model.resolve_activation(previous), Err(OverviewError::StaleView));
        assert_eq!(model.layout(Rect::new(0, 0, 0, 10), style), Err(OverviewError::InvalidRect));
        model.view_generation = u64::MAX;
        assert_eq!(model.layout(viewport, style), Err(OverviewError::CounterExhausted));
    }
}
