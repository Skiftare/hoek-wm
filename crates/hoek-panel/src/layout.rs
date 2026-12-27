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
    // No status publication means no fabricated workspace strip.
    let count=count?;
    let left=menu(w,h).right+8.;
    let max_right=deactivate_button(w,h).map_or(w-8.,|(b,_)|b.left-10.);
    let desired=if w>=850. {f32::from(count)*25.} else {72.};
    let right=(left+desired.max(72.)).min(max_right);
    if right-left>=58. {Some(control(left,right,h))} else {None}
}
fn left_group_end(w:f32,h:f32,count:Option<u8>)->f32 {
    workspace_slot(w,h,count).map_or(menu(w,h).right,|b|b.right)
}
pub fn status_slots(w:f32,h:f32,count:Option<u8>)->[Option<Box2>;3] {
    status_slots_selected(w,h,count,true,true)
}
/// Future bottom-widget preferences may omit the *clock/battery* native
/// reservations. Date is deliberately not configurable by that list.
/// Same packing priority and bounds as the legacy/default layout.
pub fn status_slots_selected(w:f32,h:f32,count:Option<u8>,clock:bool,battery:bool)->[Option<Box2>;3] {
    let mut right=deactivate_button(w,h).map_or(w-8.,|(b,_)|b.left-10.);
    let left=left_group_end(w,h,count)+8.+if w>=560. {130.} else {0.};
    [(60.,clock),(98.,true),(82.,battery)].map(|(size,enabled)| {
        if !enabled||right-size<left {None} else {
            let item=control(right-size,right,h);
            right-=size+4.;
            Some(item)
        }
    })
}
pub fn window_slot(w:f32,h:f32,count:Option<u8>)->Option<Box2> {
    window_slot_selected(w,h,count,true,true)
}
pub fn window_slot_selected(w:f32,h:f32,count:Option<u8>,clock:bool,battery:bool)->Option<Box2> {
    let left=left_group_end(w,h,count)+12.;
    let right=status_slots_selected(w,h,count,clock,battery).into_iter().flatten().map(|b|b.left)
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
/// The native desktop catalog is the only supported source. Never infer
/// a native catalog from older Hoek high-water slots or missing IPC values.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WorkspaceView {
    Unknown,
    NativePending,
    NativeUnavailable,
    Native { active: usize, count: usize },
}
impl WorkspaceView {
    pub fn from_ipc(backend:usize, active:usize, count:usize)->Self {
        match backend {
            2 if (1..=256).contains(&count) && (1..=count).contains(&active) =>
                Self::Native {active,count},
            2=>Self::NativePending,
            3=>Self::NativeUnavailable,
            _=>Self::Unknown,
        }
    }
    pub fn geometry_count(self)->Option<u8> {
        match self {
            Self::Unknown=>None,
            Self::Native {count,..} if count<=9=>Some(count as u8),
            // Compact label for large real catalogues or pending/unavailable
            // native status.
            _=>Some(1),
        }
    }
    pub fn pills(self)->Option<(usize,usize)> {
        match self {
            Self::Native{active,count} if count<=9=>Some((active,count)),
            _=>None,
        }
    }
    pub fn compact(self)->Option<String> {
        match self {
            Self::Unknown=>None,
            Self::NativePending=>Some("VD ...".into()),
            Self::NativeUnavailable=>Some("VD N/A".into()),
            Self::Native{active,count}=>Some(format!("D {active}/{count}")),
        }
    }
}
pub fn managed_count(encoded:usize)->Option<usize>{ encoded.checked_sub(1) }
pub fn matches_focused_pid(published:usize, observed:u32)->bool {
    observed!=0 && usize::try_from(observed).ok()==Some(published)
}
pub fn until_minute(sec: u16, ms: u16) -> u32 {
    (60_000_u32.saturating_sub(u32::from(sec) * 1000 + u32::from(ms))).max(10)
}
/// Verify the primary AppBar's *actual* live HWND and reserved work-area
/// evidence before trusting a cached placement or publishing Ready.
/// All coordinates are signed physical pixels; a successful API result
/// alone does not establish that the real rectangle or work area matches.
pub fn reservation_verified(
    monitor:(i32,i32,i32,i32), work:(i32,i32,i32,i32),
    expected:(i32,i32,i32,i32), actual:(i32,i32,i32,i32),
    bottom:bool, same_monitor:bool, expected_dpi:u32, actual_dpi:u32,
)->bool{
    same_monitor&&expected_dpi!=0&&expected_dpi==actual_dpi&&expected==actual
        &&inside_monitor(expected,monitor)&&inside_monitor(work,monitor)
        &&(if bottom{work.3<=expected.1}else{work.1>=expected.3})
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
        use WorkspaceView::*;
        assert_eq!(WorkspaceView::from_ipc(1,2,9),Unknown);
        assert_eq!(WorkspaceView::from_ipc(1,9,2),Unknown);
        assert_eq!(WorkspaceView::from_ipc(0,2,9),Unknown);
        assert_eq!(WorkspaceView::from_ipc(2,0,9),NativePending);
        assert_eq!(WorkspaceView::from_ipc(2,9,2),NativePending);
        assert_eq!(WorkspaceView::from_ipc(3,1,1),NativeUnavailable);
        assert_eq!(WorkspaceView::from_ipc(2,256,256),Native{active:256,count:256});
        assert_eq!(WorkspaceView::from_ipc(2,257,257),NativePending);
        assert_eq!(managed_count(0),None);
        assert_eq!(managed_count(1),Some(0));
        assert_eq!(managed_count(5),Some(4));
        assert!(matches_focused_pid(42,42));
        assert!(!matches_focused_pid(42,43));
        assert!(!matches_focused_pid(0,0));
    }
    #[test]
    fn workspace_catalogues_do_not_fabricate_indicators() {
        let native=WorkspaceView::from_ipc(2,4,12);
        assert_eq!(native.pills(),None);
        assert_eq!(native.compact().as_deref(),Some("D 4/12"));
        assert_eq!(native.geometry_count(),Some(1));
        assert_eq!(WorkspaceView::from_ipc(2,1,3).pills(),Some((1,3)));
        assert_eq!(WorkspaceView::from_ipc(1,1,3).pills(),None);
        assert_eq!(WorkspaceView::NativeUnavailable.pills(),None);
        assert_eq!(WorkspaceView::Unknown.geometry_count(),None);
        assert!(workspace_slot(1280.,38.,None).is_none());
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
    #[test]
    fn disabled_status_reservations_release_width_but_keep_date_and_native_controls(){
        let w=1280.;let h=38.;
        let normal=status_slots(w,h,Some(3));
        let same=status_slots_selected(w,h,Some(3),true,true);
        for (a,b) in normal.iter().zip(same.iter()){
            assert_eq!(a.map(|r|(r.left,r.right)),b.map(|r|(r.left,r.right)));
        }
        let date_only=status_slots_selected(w,h,Some(3),false,false);
        assert!(date_only[0].is_none()&&date_only[1].is_some()&&date_only[2].is_none());
        let ordinary=window_slot(w,h,Some(3)).unwrap();
        let freed=window_slot_selected(w,h,Some(3),false,false).unwrap();
        assert!(freed.right>ordinary.right);
        assert_eq!(action_at(w,h,menu(w,h).left+1.,h/2.),Hot::Apps);
        let stop=deactivate_button(w,h).unwrap().0;
        assert_eq!(action_at(w,h,stop.left+1.,h/2.),Hot::Deactivate);
    }

    #[test]
    fn primary_readiness_requires_actual_geometry_and_workarea_not_cached_query(){
        let m=(0,0,1920,1080);
        let b=(0,1020,1920,1058); // shell may retain taskbar space below
        let w=(0,0,1920,1020);
        assert!(reservation_verified(m,w,b,b,true,true,96,96));
        assert!(!reservation_verified(m,m,b,b,true,true,96,96)); // no actual reserve
        assert!(!reservation_verified(m,w,b,(0,1000,1920,1038),true,true,96,96)); // moved HWND
        assert!(!reservation_verified(m,w,b,b,true,false,96,96)); // old output
        assert!(!reservation_verified(m,w,b,b,true,true,96,144)); // DPI handoff
        assert!(!reservation_verified(m,w,b,b,true,true,0,0));
        assert!(!reservation_verified(m,(0,0,1920,1021),b,b,true,true,96,96));
        let top=(0,40,1920,80);
        assert!(reservation_verified(m,(0,80,1920,1080),top,top,false,true,144,144));
        assert!(!reservation_verified(m,(0,79,1920,1080),top,top,false,true,144,144));
    }
    #[test]
    fn primary_signed_rectangle_and_invalid_shell_workarea_rejected(){
        let m=(-1920,-200,0,880);
        let b=(-1920,840,0,880);
        let w=(-1920,-200,0,840);
        assert!(reservation_verified(m,w,b,b,true,true,120,120));
        assert!(!reservation_verified(m,(-1921,-200,0,840),b,b,true,true,120,120));
        assert!(!reservation_verified(m,w,(-1920,840,1,880),(-1920,840,1,880),true,true,120,120));
    }

}
