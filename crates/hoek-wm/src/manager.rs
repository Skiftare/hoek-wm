use crate::{
    ack::{Ack, Step},
    platform::{self as os, Id, Monitor},
    viewport::fits,
};
use hoek_config::{Config, WindowPolicy};
use hoek_core::{Direction, Layout, Rect, WindowId};
use std::{
    collections::{BTreeMap, HashMap},
    path::PathBuf,
    process::Command,
    time::{Duration, Instant},
};
use windows_sys::Win32::UI::WindowsAndMessaging::WINDOWPLACEMENT;
type Desk = (Monitor, u8);
fn key(id: Id) -> WindowId {
    WindowId(id as u64)
}
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
enum Target {
    Park,
    Tile(Rect),
}
struct PendingFocus {
    id: Id,
    from: Id,
    created: Instant,
    delivery: Ack<Id>,
}
struct Managed {
    pid: u32,
    desk: Desk,
    original: WINDOWPLACEMENT,
    original_corner: Option<u32>,
    // parked is a minimize initiated by us, never a user minimize.
    parked: bool,
    park_observed: bool,
    floating: bool,
    in_layout: bool,
    suspended: bool,
    moved: bool,
    last_rect: Option<Rect>,
    delivery: Ack<Target>,
}
pub struct Manager {
    cfg: Config,
    config_path: Option<PathBuf>,
    managed: HashMap<Id, Managed>,
    layouts: BTreeMap<Desk, Layout>,
    active: HashMap<Monitor, u8>,
    terminal: crate::terminal::TerminalLauncher,
    focus: Option<PendingFocus>,
    stopped: bool,
    last_fg: Id,
    monitor: Monitor,
}
impl Manager {
    pub fn new(cfg: Config, config_path: Option<PathBuf>) -> Self {
        Self {
            cfg,
            config_path,
            managed: HashMap::new(),
            layouts: BTreeMap::new(),
            active: HashMap::new(),
            terminal: Default::default(),
            focus: None,
            stopped: false,
            last_fg: 0,
            monitor: os::mon(os::fg()),
        }
    }
    fn layout(&mut self, desk: Desk) -> &mut Layout {
        let gap = self.cfg.layout.gap_px;
        let width = self.cfg.layout.default_width_percent;
        self.layouts
            .entry(desk)
            .or_insert_with(|| Layout::new(gap, width))
    }
    fn active(&self, m: Monitor) -> u8 {
        *self.active.get(&m).unwrap_or(&1)
    }
    pub fn workspace(&self) -> u8 {
        self.active(self.monitor)
    }
    fn detach(&mut self, id: Id) {
        if let Some(w) = self.managed.get_mut(&id) {
            if w.in_layout {
                if let Some(l) = self.layouts.get_mut(&w.desk) {
                    l.remove(key(id));
                }
                w.in_layout = false;
            }
        }
    }
    fn include(&mut self, id: Id) {
        let Some(w) = self.managed.get_mut(&id) else {
            return;
        };
        if w.suspended || w.floating || w.in_layout {
            return;
        }
        w.in_layout = true;
        let desk = w.desk;
        let l = self.layout(desk);
        let before = l.focused();
        l.add(key(id));
        if id != os::fg() {
            if let Some(prev) = before {
                l.focus(prev);
            }
        }
    }
    fn adopt(&mut self, id: Id) {
        if self.managed.contains_key(&id) || !os::eligible(id) {
            return;
        }
        let pid = os::pid(id);
        let policy = self.cfg.window_policy(&os::exe_name(pid), &os::class(id));
        if matches!(policy, WindowPolicy::Ignore) {
            return;
        }
        let Some(original) = os::snapshot(id) else {
            return;
        };
        let mon = os::mon(id);
        if mon == 0 {
            return;
        }
        let desk = (mon, self.active(mon));
        let floating = matches!(policy, WindowPolicy::Float);
        self.managed.insert(
            id,
            Managed {
                pid,
                desk,
                original,
                original_corner: None,
                parked: false,
                park_observed: false,
                floating,
                in_layout: false,
                suspended: false,
                moved: false,
                last_rect: None,
                delivery: Ack::default(),
            },
        );
        if !floating {
            self.set_corner(id);
            self.include(id);
        }
    }
    fn set_corner(&mut self, id: Id) {
        if let Some(w) = self.managed.get_mut(&id) {
            if w.original_corner.is_some() {
                return;
            }
            let want = os::corner(self.cfg.appearance.radius_px);
            if let Some(prev) = os::get_attr(id, os::CORNER) {
                if prev != want && os::set_attr(id, os::CORNER, want) {
                    w.original_corner = Some(prev);
                }
            }
        }
    }
    fn restore_target(id: Id, w: &Managed) -> Option<WINDOWPLACEMENT> {
        use crate::restore::{policy, Policy};
        let external_full = !os::iconic(id)
            && !os::zoomed(id)
            && os::fullscreen(id, w.desk.0)
            && !w.last_rect.is_some_and(|r|os::matches_frame(id,r))
            && !matches!(w.delivery.wanted,Some(Target::Tile(r)) if os::matches_frame(id,r));
        match policy(
            w.moved,
            w.parked,
            os::visible(id),
            external_full,
            os::zoomed(id),
        ) {
            Policy::Leave => None,
            Policy::OriginalNormal => Some(os::restoration(id, &w.original, false)),
            Policy::PreserveCurrent => Some(os::restoration(id, &w.original, true)),
        }
    }
    fn clear_restoration(w: &mut Managed) {
        w.moved = false;
        w.parked = false;
        w.park_observed = false;
        w.last_rect = None;
        w.delivery.reset();
    }
    fn restore_one(id: Id, w: &mut Managed) {
        if !os::exists(id, w.pid) {
            return;
        }
        if let Some(prev) = w.original_corner {
            if os::set_attr(id, os::CORNER, prev) {
                w.original_corner = None;
            }
        }
        let Some(target) = Self::restore_target(id, w) else {
            // Hidden/fullscreen user windows keep native state. A deferred Hoek park
            // remains owned until visible/explicitly restored.
            if !w.parked {
                Self::clear_restoration(w);
            }
            return;
        };
        // Same-thread observations do not imply an out-of-process async request
        // has completed. Keep rollback responsibility until the final state is seen.
        if os::restore(id, &target) {
            if !w.delivery.pending() && os::restored(id, &target) {
                Self::clear_restoration(w);
            } else if !w.parked {
                // In floating mode any subsequent manual geometry belongs to the
                // user. The queued compensation is still sent, but do not claim
                // ownership of a user's later moves during session deactivation.
                w.moved = false;
                w.delivery.reset();
            }
        }
    }
    /// Stop issuing placement requests; restore in bounded parallel rounds rather
    /// than waiting per window. The caller has stopped hooks and will exit regardless.
    pub fn shutdown(&mut self) -> usize {
        if self.stopped {
            return 0;
        }
        self.stopped = true;
        self.focus = None;
        let mut jobs: Vec<(Id, u32, Option<WINDOWPLACEMENT>, Option<u32>)> = Vec::new();
        for (&id, w) in &self.managed {
            if os::exists(id, w.pid) {
                let target = Self::restore_target(id, w);
                if target.is_some() || w.original_corner.is_some() {
                    jobs.push((id, w.pid, target, w.original_corner));
                }
            }
        }
        for pass in 0..3 {
            for (id, pid, placement, corner) in &jobs {
                if !os::exists(*id, *pid) {
                    continue;
                }
                if let Some(value) = corner {
                    os::set_attr(*id, os::CORNER, *value);
                }
                if let Some(p) = placement {
                    // Always issue the first compensation even when already at the
                    // desired state: a queued minimize or tile may not have run yet.
                    if pass == 0 || !os::restored(*id, p) {
                        os::restore(*id, p);
                    }
                }
            }
            if jobs.is_empty() {
                break;
            }
            std::thread::sleep(Duration::from_millis(150));
            jobs.retain(|(id, pid, p, c)| {
                os::exists(*id, *pid)
                    && (p.as_ref().is_some_and(|p| !os::restored(*id, p))
                        || c.is_some_and(|v| os::get_attr(*id, os::CORNER) != Some(v)))
            });
        }
        jobs.len()
    }
    pub fn reconcile(&mut self, discover: bool, foreground_event: bool, drag_done: Option<Id>) {
        let mut ids: Vec<Id> = self.managed.keys().copied().collect();
        ids.sort_unstable();
        for id in ids {
            let w = &self.managed[&id];
            if !os::exists(id, w.pid) {
                self.detach(id);
                self.managed.remove(&id);
                continue;
            }
            // Completed user drags and native Win+Shift+Arrow moves migrate ownership.
            // Never infer monitor ownership from a minimized placeholder/transient placement.
            let migration = !w.parked
                && !w.floating
                && !w.delivery.pending()
                && !os::iconic(id)
                && !os::zoomed(id)
                && os::visible(id)
                && os::mon(id) != w.desk.0;
            if os::work(w.desk.0).is_none() || drag_done == Some(id) || migration {
                let m = os::mon(id);
                let new = (m, self.active(m));
                if m != 0 && m != w.desk.0 {
                    self.detach(id);
                    let w = self.managed.get_mut(&id).unwrap();
                    w.desk = new;
                    w.delivery.reset();
                    w.last_rect = None;
                }
            }
            let w = self.managed.get_mut(&id).unwrap();
            let iconic = os::iconic(id);
            if w.parked && iconic {
                w.park_observed = true;
            }
            if w.floating && (w.moved || w.parked) && !os::cloaked(id) {
                if let Some(target) = Self::restore_target(id, w) {
                    if os::restored(id, &target) {
                        Self::clear_restoration(w);
                    }
                }
            }
            let ours=w.last_rect.is_some_and(|r|os::matches_frame(id,r))
                 || matches!(w.delivery.wanted,Some(Target::Tile(r)) if os::matches_frame(id,r));
            let recover=crate::frame::recover_minimize(self.cfg.layout.prevent_minimize,w.in_layout,w.floating,w.parked,iconic);
            let suspended = !os::visible(id)
                || os::cloaked(id)
                || os::zoomed(id)
                || (!w.parked && iconic && !recover)
                || (!iconic && os::fullscreen(id, w.desk.0) && !ours);
            w.suspended = suspended;
            if suspended {
                w.delivery.reset();
                w.last_rect = None;
                self.detach(id);
            } else {
                self.include(id);
            }
        }
        if discover {
            for id in os::windows() {
                self.adopt(id);
            }
        }
        let fg = os::fg();
        if fg != 0 && !self.managed.contains_key(&fg) {
            self.adopt(fg);
        }
        if let Some(intent) = &self.focus {
            // A genuine new foreground selection wins; stale focus from before the command must not undo the command.
            if crate::ack::end_focus_intent(
                intent.id,
                intent.from,
                fg,
                foreground_event,
                self.managed.get(&fg).is_some_and(|w| w.parked),
            ) {
                self.focus = None;
            }
        }
        if self.focus.is_none() && (self.last_fg != fg || foreground_event) {
            self.last_fg = fg;
            if let Some(w) = self.managed.get(&fg) {
                let desk = w.desk;
                if w.floating {
                    self.monitor = os::mon(fg);
                } else if !w.suspended
                    && !os::iconic(fg)
                    && os::visible(fg)
                    && !os::cloaked(fg)
                    && (!w.parked || (w.park_observed && foreground_event))
                {
                    self.monitor = desk.0;
                    self.active.insert(desk.0, desk.1);
                    let w = self.managed.get_mut(&fg).unwrap();
                    // Leave parked ownership until tile acknowledgement; queued
                    // restore/minimize may still be pending in the app's input queue.
                    w.park_observed = false;
                    self.include(fg);
                    if let Some(l) = self.layouts.get_mut(&desk) {
                        l.focus(key(fg));
                    }
                }
            } else if fg != 0 && os::visible(fg) {
                let m = os::mon(fg);
                if m != 0 {
                    self.monitor = m;
                }
            }
        }
        self.reflow();
    }
    fn reflow(&mut self) {
        let now = Instant::now();
        let mut failed = Vec::new();
        let desks: Vec<Desk> = self.layouts.keys().copied().collect();
        for desk in desks {
            let Some((area, _)) = os::work(desk.0) else {
                continue;
            };
            let active = self.active(desk.0) == desk.1;
            let l = self.layouts.get_mut(&desk).unwrap();
            l.set_gap(os::scaled_gap(desk.0, self.cfg.layout.gap_px));
            for p in l.placements(area) {
                let id = p.id.0 as Id;
                let Some(w) = self.managed.get_mut(&id) else {
                    continue;
                };
                if !os::exists(id, w.pid) || !os::visible(id) || os::cloaked(id) || os::zoomed(id) {
                    continue;
                }
                let r = p.rect;
                let iconic = os::iconic(id);
                let recover=crate::frame::recover_minimize(self.cfg.layout.prevent_minimize,w.in_layout,w.floating,w.parked,iconic);
                let target = if active && p.visible && fits(r, area) {
                    Target::Tile(r)
                } else {
                    Target::Park
                };
                match target {
                    Target::Park => {
                        if !w.parked && iconic && !recover {
                            continue;
                        }
                        w.parked = true;
                        if iconic {
                            w.park_observed = true;
                        }
                        match w.delivery.advance(target, iconic, now) {
                            Step::Send => os::park(id),
                            Step::GiveUp => failed.push(id),
                            _ => {}
                        }
                    }
                    Target::Tile(rect) => {
                        if !w.parked && iconic && !recover {
                            continue;
                        }
                        let reversing = w.parked && w.delivery.wanted == Some(Target::Park);
                        let actual = !reversing && !iconic && os::matches_frame(id,rect);
                        match w.delivery.advance(target, actual, now) {
                            Step::Done => {
                                w.parked = false;
                                w.park_observed = false;
                                w.last_rect = Some(rect);
                            }
                            Step::Send => {
                                if w.parked || recover {
                                    os::unpark(id);
                                }
                                if !iconic && os::position(id, rect) {
                                    w.moved = true;
                                }
                            }
                            Step::GiveUp => failed.push(id),
                            Step::Wait => {}
                        }
                    }
                }
            }
        }
        if !failed.is_empty() {
            for id in failed {
                self.detach(id);
                if let Some(w) = self.managed.get_mut(&id) {
                    Self::restore_one(id, w);
                    w.floating = true;
                }
                if self.focus.as_ref().is_some_and(|f| f.id == id) {
                    self.focus = None;
                }
                eprintln!("hoek-wm: app rejected tile/minimize; leaving it floating");
            }
            super::native::wake_reflow();
        }
        self.deliver_focus();
    }
    pub fn needs_ack(&self) -> bool {
        self.focus.is_some()
            || self
                .managed
                .values()
                .any(|w| w.in_layout && w.delivery.pending() && os::work(w.desk.0).is_some())
    }
    fn deliver_focus(&mut self) {
        let Some(f) = &mut self.focus else { return };
        let now = Instant::now();
        if os::fg() == f.id
            || now.duration_since(f.created) > Duration::from_millis(800)
            || !self
                .managed
                .get(&f.id)
                .is_some_and(|w| w.in_layout && !w.suspended && !w.floating)
        {
            self.focus = None;
            return;
        }
        if os::iconic(f.id) {
            return;
        }
        match f.delivery.advance(f.id, false, now) {
            Step::Send => os::activate(f.id),
            Step::GiveUp => self.focus = None,
            _ => {}
        }
    }
    fn request_focus(&mut self, desk: Desk, from: Id) {
        self.focus = self
            .layouts
            .get(&desk)
            .and_then(|l| l.focused())
            .map(|id| PendingFocus {
                id: id.0 as Id,
                from,
                created: Instant::now(),
                delivery: Ack::default(),
            });
        self.deliver_focus();
    }
    pub fn action(&mut self, action: &str) {
        let mut desk = (self.monitor, self.active(self.monitor));
        if action == "terminal" {
            self.terminal.open(&self.cfg);
            return;
        }
        if action == "launcher" {
            if let Ok(exe) = std::env::current_exe() {
                let mut cmd = Command::new(exe.with_file_name("hoek-launcher.exe"));
                if let Some(p) = &self.config_path {
                    cmd.arg("--config").arg(p);
                }
                if let Err(e) = cmd.spawn() {
                    eprintln!("hoek-wm: cannot launch hoek-launcher.exe: {e}");
                }
            }
            return;
        }
        let fg = os::fg();
        if let Some(w) = self.managed.get(&fg) {
            if !w.parked && self.active(w.desk.0) == w.desk.1 {
                self.monitor = w.desk.0;
                desk = w.desk;
            }
        }
        if action == "toggle-float" {
            let Some(w) = self.managed.get(&fg) else {
                return;
            };
            if !w.floating {
                self.detach(fg);
                let w = self.managed.get_mut(&fg).unwrap();
                Self::restore_one(fg, w);
                w.floating = true;
            } else if os::eligible(fg) {
                let Some(p) = os::snapshot(fg) else { return };
                let m = os::mon(fg);
                let d = (m, self.active(m));
                let w = self.managed.get_mut(&fg).unwrap();
                w.original = p;
                w.desk = d;
                w.floating = false;
                self.set_corner(fg);
                self.include(fg);
            }
            self.reflow();
            return;
        }
        let num = |s: &str| s.parse::<u8>().ok().filter(|n| (1..=9).contains(n));
        if let Some(n) = action.strip_prefix("workspace-").and_then(num) {
            self.last_fg = fg;
            self.active.insert(desk.0, n);
            self.reflow();
            self.request_focus((desk.0, n), fg);
            return;
        }
        if let Some(n) = action.strip_prefix("send-to-workspace-").and_then(num) {
            if n == desk.1 || !self.managed.get(&fg).is_some_and(|w| w.in_layout) {
                return;
            }
            self.detach(fg);
            self.managed.get_mut(&fg).unwrap().desk = (desk.0, n);
            self.include(fg);
            self.last_fg = fg;
            self.reflow();
            self.request_focus(desk, fg);
            return;
        }
        let dir = |s: &str| match s {
            "left" => Some(Direction::Left),
            "right" => Some(Direction::Right),
            "up" => Some(Direction::Up),
            "down" => Some(Direction::Down),
            _ => None,
        };
        let Some((area, _)) = os::work(desk.0) else {
            return;
        };
        let l = self.layout(desk);
        let mut focus = false;
        if let Some(d) = action.strip_prefix("focus-").and_then(dir) {
            focus = l.focus_direction(d).is_some();
        } else if let Some(d) = action.strip_prefix("move-").and_then(dir) {
            focus = l.move_focused(d);
        } else if let Some(d) = action.strip_prefix("stack-").and_then(dir) {
            focus = l.stack_focused(d);
        } else if action == "unstack" {
            focus = l.unstack_focused();
        } else if action == "grow" || action == "shrink" {
            let step = (area.width / 12).max(1);
            l.resize_focused(if action == "grow" { step } else { -step }, area);
        }
        self.reflow();
        if focus {
            self.request_focus(desk, fg);
        }
    }
}
impl Drop for Manager {
    fn drop(&mut self) {
        let n = self.shutdown();
        if n > 0 {
            eprintln!("hoek-wm: {n} windows did not acknowledge restoration");
        }
    }
}
