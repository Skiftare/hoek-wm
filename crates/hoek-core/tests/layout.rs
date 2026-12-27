use hoek_core::{Direction::*, Layout, Placement, Rect, WindowId};
use std::collections::BTreeSet;
const A:WindowId=WindowId(1);const B:WindowId=WindowId(2);const C:WindowId=WindowId(3);const D:WindowId=WindowId(4);
const SCREEN:Rect=Rect::new(-1000,-30,1000,900);
fn tiles(l:&mut Layout)->Vec<WindowId>{l.placements(SCREEN).iter().map(|p|p.id).collect()}
#[test]fn empty_and_idempotent_lifecycle(){
    let mut l=Layout::default();
    assert!(l.is_empty());assert!(l.placements(SCREEN).is_empty());assert_eq!(l.focused(),None);
    assert_eq!(l.focus_direction(Right),None);assert!(!l.resize_focused(5,SCREEN));
    assert!(!l.move_focused(Left));assert!(!l.stack_focused(Right));assert!(!l.unstack_focused());
    assert!(!l.remove(C));assert!(!l.focus(C));
    assert!(l.add(A));assert!(l.add(B));assert!(!l.add(A));assert!(l.contains(A));
    assert_eq!(l.len(),2);assert_eq!(l.focused(),Some(B));assert!(l.remove(A));assert_eq!(l.focused(),Some(B));
    assert!(l.remove(B));assert_eq!(l.scroll_x(),0);assert!(l.is_empty());assert!(l.add(C));assert_eq!(l.focused(),Some(C));
}
#[test]fn monitor_origin_outer_gap_and_full_height(){
    let mut l=Layout::new(10,50);l.add(A);assert_eq!(l.placements(SCREEN),vec![Placement{id:A,rect:Rect::new(-990,-20,490,880),visible:true}]);
}
#[test]fn scrolling_keeps_full_geometry_and_preserves_a_stable_view(){
    let mut l=Layout::new(10,50);for id in [A,B,C]{l.add(id);}
    let p=l.placements(SCREEN);assert_eq!(l.scroll_x(),510);assert!(!p[0].visible);assert!(p[1].visible&&p[2].visible);
    assert_eq!(p[1].rect,Rect::new(-1000,-20,490,880));assert_eq!(p[2].rect,Rect::new(-500,-20,490,880));
    assert_eq!(l.placements(SCREEN),p);assert_eq!(l.focus_direction(Left),Some(B));l.placements(SCREEN);assert_eq!(l.scroll_x(),500);
    assert_eq!(l.focus_direction(Left),Some(A));l.placements(SCREEN);assert_eq!(l.scroll_x(),0);assert_eq!(l.focus_direction(Left),None);
}
#[test]fn stacked_rows_remainder_and_focus_history(){
    let mut l=Layout::new(10,50);let r=Rect::new(0,0,500,103);
    l.add(A);l.add(B);assert!(l.stack_focused(Left));let p=l.placements(r);
    assert_eq!(p[0].rect,Rect::new(10,10,240,37));assert_eq!(p[1].rect,Rect::new(10,57,240,36));
    assert_eq!(l.focused(),Some(B));assert_eq!(l.focus_direction(Up),Some(A));assert_eq!(l.focus_direction(Up),None);
    l.add(C);assert_eq!(l.focus_direction(Left),Some(A));assert_eq!(l.focus_direction(Down),Some(B));
    assert_eq!(l.focus_direction(Right),Some(C));assert_eq!(l.focus_direction(Left),Some(B));assert!(l.move_focused(Up));
    assert_eq!(tiles(&mut l),vec![B,A,C]);assert!(l.move_focused(Right));assert_eq!(tiles(&mut l),vec![C,B,A]);
    assert!(l.unstack_focused());assert_eq!(tiles(&mut l),vec![C,A,B]);assert_eq!(l.focused(),Some(B));
}
#[test]fn stack_from_middle_into_right_with_and_without_removing_source(){
    let mut l=Layout::default();l.add(A);l.add(B);l.add(C);l.focus(B);
    assert!(l.stack_focused(Right));assert_eq!(tiles(&mut l),vec![A,C,B]);
    assert_eq!(l.focused(),Some(B));assert!(l.stack_focused(Left));assert_eq!(tiles(&mut l),vec![A,B,C]);assert_eq!(l.focused(),Some(B));
    l.add(D);assert_eq!(tiles(&mut l),vec![A,B,D,C]);assert!(!l.stack_focused(Up));
}
#[test]fn removing_rows_and_columns_selects_nearest_remaining_tile(){
    let mut l=Layout::default();l.add(A);l.add(B);l.stack_focused(Left);l.add(C);l.stack_focused(Left);l.add(D);l.focus(B);
    l.remove(A);assert_eq!(l.focused(),Some(B));l.remove(B);assert_eq!(l.focused(),Some(C));
    l.remove(C);assert_eq!(l.focused(),Some(D));l.remove(D);assert_eq!(l.focused(),None);
}
#[test]fn fixed_width_survives_temporary_work_area_change_and_clamps(){
    let mut l=Layout::new(10,50);l.add(A);assert!(l.resize_focused(110,SCREEN));let small=Rect::new(0,0,300,300);
    assert_eq!(l.placements(small)[0].rect.width,280);assert_eq!(l.placements(SCREEN)[0].rect.width,600);
    assert!(l.resize_focused(i32::MAX,SCREEN));assert_eq!(l.placements(SCREEN)[0].rect.width,980);assert!(!l.resize_focused(1,SCREEN));
    assert!(l.resize_focused(i32::MIN,SCREEN));assert_eq!(l.placements(SCREEN)[0].rect.width,1);assert!(!l.resize_focused(-1,SCREEN));
}
#[test]fn pathological_geometry_is_deterministic_never_negative(){
    let mut l=Layout::new(i32::MAX,255);l.add(A);l.add(B);l.stack_focused(Left);l.add(C);
    for(w,h)in[(0,0),(-8,100),(3,1),(i32::MAX,i32::MAX)]{
        let area=Rect::new(i32::MAX,i32::MIN,w,h);let p=l.placements(area);
        assert!(p.iter().all(|p|p.rect.width>=0&&p.rect.height>=0));
        if w<=0||h<=0{assert!(p.iter().all(|p|!p.visible));}assert_eq!(l.placements(area),p);
    }
    l.set_gap(-100);l.set_default_width_percent(0);let tiny=Rect::new(0,0,2,1);
    assert_eq!(l.placements(tiny).iter().map(|p|p.rect.height).collect::<Vec<_>>(),vec![0,1,1]);
}
#[test]fn math_wider_than_i32_and_independent_workspaces(){
    let mut w1=Layout::new(0,100);let mut w2=Layout::new(0,100);
    w1.add(A);for id in[B,C,D]{w1.add(id);}w2.add(C);let huge=Rect::new(i32::MIN,0,i32::MAX,1);
    let p=w1.placements(huge);assert_eq!(w1.scroll_x(),3*i64::from(i32::MAX));assert_eq!(p[0].rect.x,i32::MIN);
    assert_eq!(p.iter().filter(|x|x.visible).map(|x|x.id).collect::<Vec<_>>(),vec![D]);
    assert_eq!(w2.placements(huge)[0],Placement{id:C,rect:huge,visible:true});assert_eq!(w2.scroll_x(),0);
}
#[test]fn mixed_edit_sequence_preserves_membership_and_selected_visibility(){
    let mut l=Layout::new(11,57);let mut expected=BTreeSet::new();let mut seed=42u32;
    for _ in 0..2500{
        seed=seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let id=WindowId(((seed>>10)%25)as u64);let dir=[Left,Right,Up,Down][(seed>>30)as usize];
        match(seed>>5)%9{
            0|1=>{assert_eq!(l.add(id),expected.insert(id));}
            2=>{assert_eq!(l.remove(id),expected.remove(&id));}
            3=>{l.focus_direction(dir);}
            4=>{l.move_focused(dir);}
            5=>{l.stack_focused(dir);}
            6=>{l.unstack_focused();}
            7=>{l.resize_focused((seed%121)as i32-60,SCREEN);}
            _=>{assert_eq!(l.focus(id),expected.contains(&id));}
        }
        let p=l.placements(SCREEN);
        assert_eq!(p.iter().map(|p|p.id).collect::<BTreeSet<_>>(),expected);assert_eq!(expected.len(),p.len());
        if let Some(selected)=l.focused(){
            let item=p.iter().find(|x|x.id==selected).unwrap();assert!(item.visible);
            assert!(item.rect.x>=SCREEN.x+11);assert!(item.rect.x+item.rect.width<=SCREEN.x+SCREEN.width-11);
        }else{assert!(expected.is_empty());}
    }
}

#[test]fn removing_preceding_column_preserves_focused_visual_anchor(){
    let mut l=Layout::new(0,20);
    let r=Rect::new(-1000,0,1000,700);
    for id in 1..=10{l.add(WindowId(id));}
    l.placements(r);
    assert!(l.focus(WindowId(4)));l.placements(r);
    assert!(l.focus(WindowId(6)));
    let before=l.placements(r).into_iter().find(|p|p.id==WindowId(6)).unwrap();
    assert_eq!(before.rect.x,-600);
    assert!(l.remove(WindowId(1)));
    let after=l.placements(r).into_iter().find(|p|p.id==WindowId(6)).unwrap();
    assert_eq!(before,after);
    assert_eq!(l.focus_direction(Right),Some(WindowId(7)));
    assert_eq!(l.focus_direction(Left),Some(WindowId(6)));
}
#[test]fn viewport_does_not_change_requested_column_width_or_clip_rect(){
    let mut l=Layout::new(10,48);
    for id in [A,B,C,D]{l.add(id);}
    let area=Rect::new(-1000,-100,1000,800);
    let p=l.placements(area);
    assert_eq!(p.len(),4);
    assert!(p.iter().all(|tile|tile.rect.width==470));
    let selected=p.iter().find(|tile|tile.id==D).unwrap();
    assert!(selected.rect.x>=area.x+10&&selected.rect.x+selected.rect.width<=area.x+area.width-10);
    assert_eq!(p,l.placements(area));
}
