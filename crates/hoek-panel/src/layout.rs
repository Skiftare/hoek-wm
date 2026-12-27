// Geometry in 96-DPI units. Drawing and pointer hit testing share a single rectangle.
#[derive(Clone, Copy, Debug)]
pub struct Box2 {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}
impl Box2 {
    pub fn hit(self, x: f32, y: f32) -> bool {
        x >= self.left && x < self.right && y >= self.top && y < self.bottom
    }
}
fn control(left: f32, right: f32, h: f32) -> Box2 {
    let padding = (h * 0.13).clamp(2., 6.);
    Box2 {
        left,
        top: padding,
        right,
        bottom: h - padding,
    }
}
pub fn menu(w: f32, h: f32) -> Box2 {
    let half = (w / 4.).clamp(0., 49.);
    control(w / 2. - half, w / 2. + half, h)
}
/// The escape control sits at the outer right edge, never occupying the center launch target.
pub fn deactivate_button(w: f32, h: f32) -> Option<(Box2, &'static str)> {
    let right = w - 8.;
    let available = right - menu(w, h).right - 8.;
    if available < 36. || h < 8. {
        return None;
    }
    let width = available.min(138.);
    let label = if width >= 124. {
        "Deactivate Hoek"
    } else if width >= 79. {
        "Deactivate"
    } else if width >= 60. {
        "Stop Hoek"
    } else {
        "Stop"
    };
    Some((control(right - width, right, h), label))
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hot {
    None,
    Apps,
    Deactivate,
}
pub fn action_at(w: f32, h: f32, x: f32, y: f32) -> Hot {
    if deactivate_button(w, h).is_some_and(|(b, _)| b.hit(x, y)) {
        Hot::Deactivate
    } else if menu(w, h).hit(x, y) {
        Hot::Apps
    } else {
        Hot::None
    }
}
pub fn workspace_slot(w: f32, h: f32) -> Option<Box2> {
    let right = menu(w, h).left - 8.;
    if right >= 174. {
        Some(control(95., 167., h))
    } else if right >= 108. {
        Some(control(55., right, h))
    } else {
        None
    }
}
pub fn status_slots(w: f32, h: f32) -> [Option<Box2>; 3] {
    // Pack from right to left; optional clock, then date, then battery.
    // The omission thresholds share bounds with the hit targets.
    let mut right = deactivate_button(w, h).map_or(w - 8., |(b, _)| b.left - 10.);
    let left = menu(w, h).right + 8.;
    [60., 98., 82.].map(|size| {
        if right - size < left {
            None
        } else {
            let item = control(right - size, right, h);
            right -= size + 4.;
            Some(item)
        }
    })
}
pub fn until_minute(sec: u16, ms: u16) -> u32 {
    (60_000_u32.saturating_sub(u32::from(sec) * 1000 + u32::from(ms))).max(10)
}
/// Validate both the queried and committed rectangle against the actual monitor.
pub fn inside_monitor(rect: (i32, i32, i32, i32), monitor: (i32, i32, i32, i32)) -> bool {
    let (left, top, right, bottom) = rect;
    let (ml, mt, mr, mb) = monitor;
    left >= ml && top >= mt && right <= mr && bottom <= mb && right > left && bottom > top
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn deactivate_target_visible_and_separate() {
        for w in [240., 320., 640., 1920.] {
            let (button, _) = deactivate_button(w, 32.).expect("visible deactivate button");
            assert!(button.left > menu(w, 32.).right);
            assert!(button.hit((button.left + button.right) / 2., 16.));
            assert!(!menu(w, 32.).hit((button.left + button.right) / 2., 16.));
            assert_eq!(
                action_at(w, 32., (button.left + button.right) / 2., 16.),
                Hot::Deactivate
            );
        }
        assert_eq!(deactivate_button(640., 32.).unwrap().1, "Deactivate Hoek");
        assert!(deactivate_button(120., 32.).is_none());
        for width in [240., 320., 640., 800., 1024., 1920.] {
            let target = menu(width, 38.);
            for region in status_slots(width, 38.).into_iter().flatten() {
                assert!(region.left > target.right);
                assert!(region.right < deactivate_button(width, 38.).unwrap().0.left);
            }
            if let Some(region) = workspace_slot(width, 38.) {
                assert!(region.right < target.left);
            }
        }
    }
    #[test]
    fn rejects_invalid_appbar_bounds() {
        let monitor = (0, 0, 1920, 1080);
        assert!(inside_monitor((0, 0, 1920, 30), monitor));
        assert!(inside_monitor((0, 990, 1920, 1020), monitor));
        assert!(!inside_monitor((0, -1, 1920, 30), monitor));
        assert!(!inside_monitor((10, 20, 10, 50), monitor));
        assert!(!inside_monitor((0, 1070, 1920, 1100), monitor));
        assert!(inside_monitor((-1920, 0, 0, 30), (-1920, 0, 0, 1080)));
    }
    #[test]
    fn button_contains_its_center_even_on_small_monitors() {
        for w in [120., 320., 1920.] {
            let b = menu(w, 32.);
            assert!(b.hit(w / 2., 16.));
            assert_eq!(action_at(w, 32., w / 2., 16.), Hot::Apps);
            assert_eq!(action_at(w, 32., w / 2., 1.), Hot::None);
            assert!(!b.hit(b.right, 16.) && !b.hit(w / 2., 1.));
        }
    }
    #[test]
    fn timer_realigns_to_wall_clock() {
        assert_eq!(until_minute(25, 250), 34_750);
        assert_eq!(until_minute(59, 999), 10);
        assert_eq!(until_minute(0, 0), 60_000);
    }
}
