use hoek_core::Rect;
/// Never intentionally spill tiles across a physical monitor or taskbar.
pub fn fits(r: Rect, a: Rect) -> bool {
    r.width > 0
        && r.height > 0
        && r.x >= a.x
        && r.y >= a.y
        && i64::from(r.x) + i64::from(r.width) <= i64::from(a.x) + i64::from(a.width)
        && i64::from(r.y) + i64::from(r.height) <= i64::from(a.y) + i64::from(a.height)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn left_monitor() {
        let a = Rect::new(-1920, -20, 1920, 1000);
        assert!(fits(Rect::new(-900, -20, 900, 1000), a));
        assert!(!fits(Rect::new(-900, -20, 901, 1000), a));
        assert!(!fits(Rect::new(-1921, -20, 901, 1000), a));
    }
    #[test]
    fn taskbar_and_empty() {
        let a = Rect::new(0, 30, 1200, 920);
        assert!(!fits(Rect::new(0, 20, 100, 100), a));
        assert!(!fits(Rect::new(0, 30, 100, 921), a));
        assert!(!fits(Rect::new(0, 30, 0, 2), a));
    }
    #[test]
    fn extreme() {
        let a = Rect::new(i32::MAX - 10, 0, 20, 500);
        assert!(fits(Rect::new(i32::MAX - 4, 0, 14, 500), a));
        assert!(!fits(Rect::new(i32::MAX - 4, 0, 15, 500), a));
    }
}
