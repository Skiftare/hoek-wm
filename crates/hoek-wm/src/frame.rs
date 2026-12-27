//! Win32 GetWindowRect includes invisible sizing margins. Lay out the visible
//! DWM frame and compensate only when we have sane measured border insets.
use hoek_core::Rect;
pub fn outer_for(visible:Rect,raw:Rect,frame:Rect)->Rect {
    let l=i64::from(frame.x)-i64::from(raw.x);
    let t=i64::from(frame.y)-i64::from(raw.y);
    let r=i64::from(raw.x)+i64::from(raw.width)-i64::from(frame.x)-i64::from(frame.width);
    let b=i64::from(raw.y)+i64::from(raw.height)-i64::from(frame.y)-i64::from(frame.height);
    if raw.width<=0 || raw.height<=0 || frame.width<=0 || frame.height<=0 ||
       [l,t,r,b].iter().any(|&v|!(0..=128).contains(&v)){return visible}
    let sat=|n:i64|n.clamp(i64::from(i32::MIN),i64::from(i32::MAX)) as i32;
    Rect::new(sat(i64::from(visible.x)-l),sat(i64::from(visible.y)-t),
      sat(i64::from(visible.width)+l+r),sat(i64::from(visible.height)+t+b))
}
pub fn matches(target:Rect,observed:Rect)->bool {
    // Allow only a physical pixel in each coordinate/margin for DPI rounding.
    let near=|a:i64,b:i64|(a-b).abs()<=1;
    near(i64::from(target.x),i64::from(observed.x)) &&
    near(i64::from(target.y),i64::from(observed.y)) &&
    near(i64::from(target.x)+i64::from(target.width),i64::from(observed.x)+i64::from(observed.width)) &&
    near(i64::from(target.y)+i64::from(target.height),i64::from(observed.y)+i64::from(observed.height))
}
/// Whether an observed iconic app still belongs in the tiled layout.
pub fn recover_minimize(enabled:bool,in_layout:bool,floating:bool,parked:bool,iconic:bool)->bool{
    enabled && in_layout && !floating && !parked && iconic
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test] fn invisible_resize_margin_is_not_a_visible_gap(){
        let desired=Rect::new(-900,20,900,800);
        assert_eq!(outer_for(desired,Rect::new(0,0,500,700),Rect::new(7,0,486,693)),Rect::new(-907,20,914,807));
    }
    #[test] fn unreasonable_frame_measurement_leaves_geometry_alone(){
        let target=Rect::new(0,0,600,700);
        assert_eq!(outer_for(target,Rect::new(0,0,500,700),Rect::new(0,0,800,700)),target);
    }
    #[test] fn frame_ack_accepts_rounding_not_a_rejected_resize(){
        let r=Rect::new(0,0,600,700);
        assert!(matches(r,Rect::new(1,-1,600,700)));assert!(!matches(r,Rect::new(0,0,500,700)));
    }
    #[test] fn only_tiled_user_minimum_is_recovered(){
        assert!(recover_minimize(true,true,false,false,true));
        assert!(!recover_minimize(true,true,false,true,true));
        assert!(!recover_minimize(true,true,true,false,true));
        assert!(!recover_minimize(false,true,false,false,true));
        assert!(!recover_minimize(true,false,false,false,true));
    }
}
