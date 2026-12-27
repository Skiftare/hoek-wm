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
/// Left launcher. Its full text and grid glyph become available on normal-width displays.
pub fn menu(w: f32, h: f32) -> Box2 {
    let (left,width)=if w>=720. {(96.,98.)} else if w>=320. {(38.,74.)}
        else if w>=180. {(38.,58.)} else {(6.,48.)};
    control(left,(left+width).min(w-4.),h)
}
/// The escape control sits at the outer right edge, never occupying the launch target.
pub fn deactivate_button(w: f32, h: f32) -> Option<(Box2, &'static str)> {
    let right=w-8.;
    let available=right-menu(w,h).right-8.;
    if available<36. || h<8. {return None;}
    let width=available.min(138.);
    let label=if width>=124. {"Deactivate Hoek"}
        else if width>=79. {"Deactivate"}
        else if width>=60. {"Stop Hoek"} else {"Stop"};
    Some((control(right-width,right,h),label))
}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum Hot { None, Apps, Deactivate }
pub fn action_at(w:f32,h:f32,x:f32,y:f32)->Hot {
    if deactivate_button(w,h).is_some_and(|(b,_)|b.hit(x,y)) {Hot::Deactivate}
    else if menu(w,h).hit(x,y) {Hot::Apps}
    else {Hot::None}
}
pub fn workspace_slot(w:f32,h:f32, count:Option<u8>)->Option<Box2> {
    let left=menu(w,h).right+8.;
    let max_right=deactivate_button(w,h).map_or(w-8.,|(b,_)|b.left-10.);
    let desired=if w>=850. {f32::from(count.unwrap_or(1))*25.} else {72.};
    let right=(left+desired.max(72.)).min(max_right);
    if right-left>=58. {Some(control(left,right,h))} else {None}
}
fn left_group_end(w:f32,h:f32,count:Option<u8>)->f32 {
    workspace_slot(w,h,count).map_or(menu(w,h).right,|b|b.right)
}
pub fn status_slots(w:f32,h:f32,count:Option<u8>)->[Option<Box2>;3] {
    // Pack from right to left; optional clock, then date, then battery.
    // Leave room for the managed foreground title when the screen allows.
    let mut right=deactivate_button(w,h).map_or(w-8.,|(b,_)|b.left-10.);
    let left=left_group_end(w,h,count)+8.+if w>=560. {130.} else {0.};
    [60.,98.,82.].map(|size| {
        if right-size<left {None} else {
            let item=control(right-size,right,h);
            right-=size+4.;
            Some(item)
        }
    })
}
pub fn window_slot(w:f32,h:f32,count:Option<u8>)->Option<Box2> {
    let left=left_group_end(w,h,count)+12.;
    let right=status_slots(w,h,count).into_iter().flatten().map(|b|b.left)
        .fold(deactivate_button(w,h).map_or(w-8.,|(b,_)|b.left),f32::min)-12.;
    if right-left>=104. {Some(control(left,right,h))} else {None}
}
/// Keep long titles readable in the center while preventing control characters
/// and directional overrides from spoofing panel controls.
pub fn fit_title(title:&str,width:f32)->String {
    let sanitized=title.chars().filter(|c| !c.is_control() && !matches!(*c,
        '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')).collect::<String>();
    let max_count=(width/8.).max(1.) as usize;
    if sanitized.chars().count()<=max_count {sanitized}
    else {sanitized.chars().take(max_count.saturating_sub(1)).chain(Some('…')).collect()}
}
/// Decode published scalar IPC values, rejecting an inconsistent snapshot
/// during the controller's sequential property updates.
pub fn workspace_status(active:usize, count:usize)->(Option<u8>,Option<u8>) {
    let active=(1..=9).contains(&active).then_some(active as u8);
    let count=(1..=9).contains(&count).then_some(count as u8)
        .filter(|n| active.is_some_and(|a| a<=*n));
    (active,count)
}
pub fn managed_count(encoded:usize)->Option<usize>{ encoded.checked_sub(1) }
pub fn matches_focused_pid(published:usize, observed:u32)->bool {
    observed!=0 && usize::try_from(observed).ok()==Some(published)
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
    fn rejects_inconsistent_or_invalid_controller_snapshot() {
        assert_eq!(workspace_status(2,9),(Some(2),Some(9)));
        assert_eq!(workspace_status(9,2),(Some(9),None));
        assert_eq!(workspace_status(0,9),(None,None));
        assert_eq!(workspace_status(10,10),(None,None));
        assert_eq!(managed_count(0),None);
        assert_eq!(managed_count(1),Some(0));
        assert_eq!(managed_count(5),Some(4));
        assert!(matches_focused_pid(42,42));
        assert!(!matches_focused_pid(42,43));
        assert!(!matches_focused_pid(0,0));
    }
    #[test]
    fn nine_created_workspace_indicators_fit_wide_panel() {
        let wide=workspace_slot(1280.,38.,Some(9)).unwrap();
        assert!(wide.right-wide.left>=225.);
        let small=workspace_slot(640.,38.,Some(9)).unwrap();
        assert!(small.right-small.left<225.);
    }
    #[test]
    fn title_is_bounded_and_sanitized() {
        assert_eq!(fit_title("Firefox\n\u{202e}Page",200.),"FirefoxPage");
        assert_eq!(fit_title("123456789",40.),"1234…");
    }
    #[test]
    fn managed_window_group_fits_normal_laptop_widths() {
        for w in [640.,800.,1024.,1280.,1920.] {
            assert!(window_slot(w,38.,Some(9)).is_some());
        }
    }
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
        assert!(deactivate_button(50., 32.).is_none());
        for width in [240., 320., 640., 800., 1024., 1920.] {
            let target = menu(width, 38.);
            for region in status_slots(width, 38.,Some(9)).into_iter().flatten() {
                assert!(region.left > target.right);
                assert!(region.right < deactivate_button(width, 38.).unwrap().0.left);
            }
            if let Some(region) = workspace_slot(width, 38.,Some(9)) {
                assert!(region.left > target.right);
                assert!(region.right < deactivate_button(width,38.).unwrap().0.left);
            }
            if let Some(region)=window_slot(width,38.,Some(9)) {
                assert!(region.left>left_group_end(width,38.,Some(9)));
                assert!(region.right<deactivate_button(width,38.).unwrap().0.left);
                for s in status_slots(width,38.,Some(9)).into_iter().flatten() {
                    assert!(region.right<s.left);
                }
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
            let center=(b.left+b.right)/2.;
            assert!(b.hit(center,16.));
            assert_eq!(action_at(w,32.,center,16.),Hot::Apps);
            assert_eq!(action_at(w,32.,center,1.),Hot::None);
            assert!(!b.hit(b.right,16.) && !b.hit(center,1.));
        }
    }
    #[test]
    fn timer_realigns_to_wall_clock() {
        assert_eq!(until_minute(25, 250), 34_750);
        assert_eq!(until_minute(59, 999), 10);
        assert_eq!(until_minute(0, 0), 60_000);
    }
}
