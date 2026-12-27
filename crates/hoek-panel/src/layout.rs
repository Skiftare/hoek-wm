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
pub fn menu(w: f32, h: f32) -> Box2 {
    let half = (w / 4.).clamp(0., 46.);
    Box2 {
        left: w / 2. - half,
        top: 3.,
        right: w / 2. + half,
        bottom: h - 3.,
    }
}
/// Keep the emergency return-to-desktop button separate from the Apps target.
pub fn deactivate_button(w: f32, h: f32) -> Option<(Box2, &'static str)> {
    if w < 225. || h < 8. {
        return None;
    }
    let edge = menu(w, h).left - 4.;
    if edge < 48. {
        return None;
    }
    let right = edge.min(140.);
    let label = if right >= 132. {
        "Deactivate Hoek"
    } else if right >= 80. {
        "Deactivate"
    } else {
        "Stop Hoek"
    };
    Some((
        Box2 {
            left: 4.,
            top: 3.,
            right,
            bottom: h - 3.,
        },
        label,
    ))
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
            assert!(button.right < menu(w, 32.).left);
            assert!(button.hit((button.left + button.right) / 2., 16.));
            assert!(!menu(w, 32.).hit((button.left + button.right) / 2., 16.));
        }
        assert_eq!(deactivate_button(640., 32.).unwrap().1, "Deactivate Hoek");
        assert!(deactivate_button(200., 32.).is_none());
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
