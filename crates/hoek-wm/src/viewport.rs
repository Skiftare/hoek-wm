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
/// Prove a ready bottom AppBar is actually reflected in rcWork. A painted
/// but unregistered panel must not authorize native taskbar hiding.
pub fn replacement_ready(work:Rect,screen:Rect,bar:Rect)->bool{
    let right=|r:Rect|i64::from(r.x)+i64::from(r.width);
    let bottom=|r:Rect|i64::from(r.y)+i64::from(r.height);
    fits(work,screen) && bar.width>0 && bar.height>0 &&
        i64::from(bar.x)>=i64::from(screen.x)-1 && right(bar)<=right(screen)+1 &&
        i64::from(bar.y)>=i64::from(screen.y) && bottom(bar)<=bottom(screen)+1 &&
        i64::from(bar.y)+1>=bottom(work) &&
        i64::from(bar.x)<=i64::from(work.x)+1 && right(bar)+1>=right(work)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn replacement_requires_real_reservation_and_width(){
        let screen=Rect::new(0,0,1920,1080);
        let bar=Rect::new(0,1032,1920,48);
        assert!(replacement_ready(Rect::new(0,0,1920,1032),screen,bar));
        assert!(!replacement_ready(screen,screen,bar));
        assert!(!replacement_ready(Rect::new(0,0,1920,1032),screen,Rect::new(100,1032,200,48)));
        assert!(!replacement_ready(Rect::new(0,0,1920,1032),screen,Rect::new(0,1032,1920,80)));
    }
    #[test]
    fn replacement_supports_negative_monitor_origin(){
        let screen=Rect::new(-1920,-40,1920,1080);
        assert!(replacement_ready(Rect::new(-1920,-40,1920,1032),screen,Rect::new(-1920,992,1920,48)));
    }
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
