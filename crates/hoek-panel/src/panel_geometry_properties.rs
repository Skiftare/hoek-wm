//! Standalone deterministic property suite against frozen 0.5.3 panel
//! geometry. Source-only test module, no GUI, AppBar, registry, process,
//! native settings or user file operations. Intended to be loaded by the
//! isolated Rust harness with exact existing layout/widget modules.
#![cfg(test)]
#![forbid(unsafe_code)]

use crate::{
    layout::{self,Box2,Hot,WorkspaceView},
    widget_panel_bridge::{local_facts,PanelWidgetLayout,WidgetBridge},
    widget_renderer::{Availability,BatteryStatus,ControllerStatus,DesktopSummary,LocalTime,ManagerFacts,
        ReadOnlyContext,Rect,WidgetAreas,WidgetEngine,WidgetError,WidgetFrame,WidgetOrder},
};
use hoek_core::module_manifest::{Placement,WidgetRenderer};
use WidgetRenderer::{Battery,Clock,Health,ManagedCount,Workspaces};

fn legal_orders()->Vec<WidgetOrder>{
    // Fixed placement groups: 2 left choices × 5 permutations/subsets of
    // center × 5 of right = exactly 50 legal lists, including empty.
    let center=[vec![],vec![ManagedCount],vec![Health],vec![ManagedCount,Health],vec![Health,ManagedCount]];
    let right=[vec![],vec![Battery],vec![Clock],vec![Battery,Clock],vec![Clock,Battery]];
    let mut result=Vec::new();
    for left in [vec![],vec![Workspaces]]{
        for c in &center{
            for r in &right{
                let preferences=left.iter().chain(c).chain(r).copied().collect::<Vec<_>>();
                let order=WidgetOrder::new(&preferences).expect("all fixed group permutations legal");
                assert!(!result.iter().any(|existing:&WidgetOrder|existing==&order));
                result.push(order);
            }
        }
    }
    assert_eq!(result.len(),50);
    result
}
fn physical(dip:u32,dpi:u32)->u32{((u64::from(dip)*u64::from(dpi)+48)/96) as u32}
fn rect_right(r:Rect)->i64{i64::from(r.x)+i64::from(r.width)}
fn rect_bottom(r:Rect)->i64{i64::from(r.y)+i64::from(r.height)}
fn overlap(a:Rect,b:Rect)->bool{
    i64::from(a.x)<rect_right(b)&&i64::from(b.x)<rect_right(a)&&
    i64::from(a.y)<rect_bottom(b)&&i64::from(b.y)<rect_bottom(a)
}
fn rect_valid(r:Rect)->bool{
    r.width>0&&r.height>0&&rect_right(r)<=i64::from(i32::MAX)&&rect_bottom(r)<=i64::from(i32::MAX)
}
fn box_valid(b:Box2,w:f32,h:f32)->bool{
    [b.left,b.right,b.top,b.bottom].into_iter().all(f32::is_finite)
        &&b.left>=0.&&b.right<=w+0.0001&&b.right>b.left
        &&b.top>=0.&&b.bottom<=h+0.0001&&b.bottom>b.top
}
fn box_overlap(a:Box2,b:Box2)->bool{
    a.left<b.right-0.0001&&b.left<a.right-0.0001&&a.top<b.bottom-0.0001&&b.top<a.bottom-0.0001
}
fn horizontal_clear(widget:Rect,reserved:Box2,dpi:u32,origin_x:i32)->bool{
    // Existing control geometry is in DIPs; widget strips are physical
    // pixels inward-rounded. Compare relative coordinates in f64 so a
    // negative signed virtual-screen origin cannot hide an overlap.
    let left=(i64::from(widget.x)-i64::from(origin_x)) as f64*96./f64::from(dpi);
    let right=(rect_right(widget)-i64::from(origin_x)) as f64*96./f64::from(dpi);
    right<=f64::from(reserved.left)+1e-6||left>=f64::from(reserved.right)-1e-6
}
fn slot_for(areas:WidgetAreas,p:Placement)->Option<Rect>{
    match p{Placement::BottomLeft=>areas.left,Placement::BottomCenter=>areas.center,Placement::BottomRight=>areas.right}
}
fn renderer(id:&str)->Option<WidgetRenderer>{
    match id{
        "hoek.panel.desktops"=>Some(Workspaces),
        "hoek.panel.managed"=>Some(ManagedCount),
        "hoek.panel.controller"=>Some(Health),
        "hoek.panel.battery"=>Some(Battery),
        "hoek.panel.clock"=>Some(Clock),
        _=>None,
    }
}
const WORKSPACES:[WorkspaceView;6]=[
    WorkspaceView::Unknown,WorkspaceView::NativePending,WorkspaceView::NativeUnavailable,
    WorkspaceView::Native{active:3,count:9},WorkspaceView::Native{active:12,count:24},
    WorkspaceView::Native{active:256,count:256},
];

fn assert_frame_geometry(frame:&WidgetFrame,areas:WidgetAreas,dpi:u32,
    order:&WidgetOrder,reserved:&[Box2],origin_x:i32)
{
    assert_eq!(frame.panel,areas.panel);
    assert_eq!(frame.dpi,dpi);
    assert_eq!(frame.availability,Availability::Ready,"valid fixture unexpectedly became unavailable");
    assert!(frame.items.len()<=order.renderers().len());
    let mut previous=None;
    for (i,item) in frame.items.iter().enumerate(){
        let id=item.module_id.as_ref().expect("ready context must not produce stale fallback").as_str();
        let kind=renderer(id).expect("unregistered widget draw");
        let index=order.renderers().iter().position(|&r|r==kind).expect("disabled widget drawn");
        assert!(previous.is_none_or(|p|p<index),"visual order differs from configured fixed group order");
        previous=Some(index);
        let slot=slot_for(areas,item.placement).expect("widget painted in missing free strip");
        assert!(rect_valid(item.bounds)&&rect_valid(item.text_bounds));
        assert!(slot.contains(item.bounds)&&item.bounds.contains(item.text_bounds)&&areas.panel.contains(item.bounds));
        assert!(item.font_px>0&&!item.text.is_empty()&&!item.accessible_name.is_empty());
        for native in reserved{
            assert!(horizontal_clear(item.bounds,*native,dpi,origin_x),
                "widget {id} {:?} crosses reserved control {native:?} at dpi {dpi}",item.bounds);
        }
        for other in frame.items.iter().skip(i+1){
            assert!(!overlap(item.bounds,other.bounds),"module rectangles overlap");
        }
    }
    assert!(frame.omitted_for_space+frame.absent_sources+frame.items.len()<=order.renderers().len());
}

fn assert_case(dip_w:u32,dip_h:u32,dpi:u32,workspace:WorkspaceView,caption:bool,
    order:&WidgetOrder,bridge:&mut WidgetBridge)
{
    let w=physical(dip_w,dpi);let h=physical(dip_h,dpi);
    let lw=w as f32*96./dpi as f32;let lh=h as f32*96./dpi as f32;
    let geometry=PanelWidgetLayout::new_with_order(w,h,dpi,workspace,caption,order)
        .unwrap_or_else(||panic!("no geometry for {dip_w}x{dip_h}@{dpi}, {workspace:?}, caption={caption}, {:?}",order.renderers()));
    assert_eq!(geometry.areas.panel,Rect::new(0,0,w as i32,h as i32));
    let native_apps=layout::menu(lw,lh);
    assert!(box_valid(native_apps,lw,lh),"invalid Apps rect: {native_apps:?}");
    assert_eq!(layout::action_at(lw,lh,(native_apps.left+native_apps.right)/2.,(native_apps.top+native_apps.bottom)/2.),Hot::Apps);
    let mut reserved=vec![native_apps];
    if let Some((deactivate,_))=layout::deactivate_button(lw,lh){
        assert!(box_valid(deactivate,lw,lh));
        assert_eq!(layout::action_at(lw,lh,(deactivate.left+deactivate.right)/2.,(deactivate.top+deactivate.bottom)/2.),Hot::Deactivate);
        reserved.push(deactivate);
    }
    let count=if order.contains(Workspaces){workspace.geometry_count().or(Some(1))}else{None};
    let has_clock=order.contains(Clock);let has_battery=order.contains(Battery);
    let expected_date=layout::status_slots_selected(lw,lh,count,has_clock,has_battery)[1].is_some();
    let expected_caption=caption&&layout::window_slot_selected(lw,lh,count,has_clock,has_battery).is_some();
    assert_eq!(geometry.date.is_some(),expected_date,"date lost despite its independent feasible slot");
    assert_eq!(geometry.caption.is_some(),expected_caption,"focus caption lost despite feasible native slot");
    if geometry.pills.is_some(){assert!(order.contains(Workspaces)&&workspace.pills().is_some());}
    if !order.contains(Workspaces){assert!(geometry.pills.is_none()&&geometry.areas.left.is_none());}
    if !has_clock&&!has_battery{assert!(geometry.areas.right.is_none());}
    if !order.contains(Health)&&!order.contains(ManagedCount){assert!(geometry.areas.center.is_none());}
    reserved.extend([geometry.pills,geometry.caption,geometry.date].into_iter().flatten());
    for (i,&native) in reserved.iter().enumerate(){
        assert!(box_valid(native,lw,lh),"invalid reserve {native:?}: {dip_w}x{dip_h}@{dpi}");
        for &other in reserved.iter().skip(i+1){
            assert!(!box_overlap(native,other),"native reserves overlap: {native:?}, {other:?}");
        }
    }
    let slots=[geometry.areas.left,geometry.areas.center,geometry.areas.right].into_iter().flatten().collect::<Vec<_>>();
    for (i,&slot) in slots.iter().enumerate(){
        assert!(rect_valid(slot)&&geometry.areas.panel.contains(slot));
        for &native in &reserved{
            assert!(horizontal_clear(slot,native,dpi,0),"free area overlaps reserved: {slot:?}, {native:?}");
        }
        for &other in slots.iter().skip(i+1){
            assert!(!overlap(slot,other),"free slot rectangles overlap");
        }
    }
    // Existing trusted public scalar facts; absent/pending native catalogue
    // must not synthesize numbers. No endpoint or OS call in this fixture.
    let facts=local_facts(workspace!=WorkspaceView::Unknown,workspace,Some(12),
        2028,2,29,18,40,true,8,72);
    let frame=bridge.plan_with_order(geometry.areas,dpi,facts,order)
        .unwrap_or_else(||panic!("invalid plan for {dip_w}x{dip_h}@{dpi}, {workspace:?}, caption={caption}, {:?}",order.renderers()));
    assert_frame_geometry(&frame,geometry.areas,dpi,order,&reserved,0);
    if order.is_empty(){assert!(frame.items.is_empty()&&geometry.pills.is_none());}
}

#[test]
fn every_allowed_subset_and_order_across_dpi_width_height_and_native_catalog_states(){
    let mut cases=0usize;
    for order in legal_orders(){
        let mut bridge=WidgetBridge::new();
        for dpi in [96,120,144,168,192]{
            for width in [64,180,320,640,1024,1280,1920,3840]{
                for height in [16,38,64]{
                    for workspace in WORKSPACES{
                        for caption in [false,true]{
                            assert_case(width,height,dpi,workspace,caption,&order,&mut bridge);
                            cases+=1;
                        }
                    }
                }
            }
        }
    }
    assert_eq!(cases,72_000);
}

#[test]
fn threshold_and_fractional_dpi_samples_without_random_or_unbounded_work(){
    // Prioritize threshold edges where Apps/workspace/status geometry
    // changes branch, with a selection of sparse/reversed fixed orders.
    let orders=[
        WidgetOrder::default(),WidgetOrder::empty(),
        WidgetOrder::new(&[Workspaces,Health,ManagedCount,Clock,Battery]).unwrap(),
        WidgetOrder::new(&[Workspaces,Clock]).unwrap(),
        WidgetOrder::new(&[Health,Battery]).unwrap(),
        WidgetOrder::new(&[Clock]).unwrap(),WidgetOrder::new(&[Battery]).unwrap(),
    ];
    let widths=[64,96,120,179,180,181,319,320,321,559,560,561,
        719,720,721,849,850,851,1023,1024,1279,1280,1920,2560];
    let mut cases=0usize;
    for order in orders{
        let mut bridge=WidgetBridge::new();
        for dpi in [96,108,120,132,144,156,168,180,192]{
            for width in widths{
                for height in [24,38]{
                    for workspace in [WorkspaceView::Unknown,WorkspaceView::Native{active:3,count:9},
                        WorkspaceView::Native{active:11,count:21}]{
                        for caption in [false,true]{
                            assert_case(width,height,dpi,workspace,caption,&order,&mut bridge);
                            cases+=1;
                        }
                    }
                }
            }
        }
    }
    assert_eq!(cases,18_144);
}

fn shift_rect(r:Rect,x:i32,y:i32)->Rect{
    Rect::new(r.x.checked_add(x).unwrap(),r.y.checked_add(y).unwrap(),r.width,r.height)
}
fn shift_areas(a:WidgetAreas,x:i32,y:i32)->WidgetAreas{
    WidgetAreas{panel:shift_rect(a.panel,x,y),
        left:a.left.map(|r|shift_rect(r,x,y)),center:a.center.map(|r|shift_rect(r,x,y)),
        right:a.right.map(|r|shift_rect(r,x,y))}
}

#[test]
fn signed_virtual_screen_translation_is_exact_and_preserves_every_order(){
    let workspace=WorkspaceView::Native{active:12,count:24};
    let mut engine=WidgetEngine::new(42).unwrap();
    engine.update_context(ReadOnlyContext{host_epoch:42,revision:1,
        manager:ManagerFacts{controller:ControllerStatus::Connected,
            desktops:Some(DesktopSummary{active:12,total:24}),managed_count:Some(12)},
        local_time:Some(LocalTime{hour:18,minute:40,year:2028,month:2,day:29}),
        battery:BatteryStatus::Present{percent:72,charging:Some(true)}}).unwrap();
    let mut cases=0usize;
    for order in legal_orders(){
        for dpi in [96,120,144,168,192]{
            for width in [640,1280,1920]{
                let w=physical(width,dpi);let h=physical(38,dpi);
                let g=PanelWidgetLayout::new_with_order(w,h,dpi,workspace,true,&order).unwrap();
                let base=engine.plan_with_order(g.areas,dpi,&order).unwrap().frame;
                let lw=w as f32*96./dpi as f32;let lh=h as f32*96./dpi as f32;
                let mut reserved=vec![layout::menu(lw,lh)];
                if let Some((r,_))=layout::deactivate_button(lw,lh){reserved.push(r);}
                reserved.extend([g.pills,g.date,g.caption].into_iter().flatten());
                for (x,y) in [(-2048,0),(-4096,-1000),(i32::MIN+100,i32::MIN+100),
                    (i32::MAX-w as i32-10,i32::MAX-h as i32-10)]{
                    let shifted=shift_areas(g.areas,x,y);
                    let actual=engine.plan_with_order(shifted,dpi,&order).unwrap().frame;
                    let mut expected=base.clone();expected.panel=shift_rect(base.panel,x,y);
                    for item in &mut expected.items{
                        item.bounds=shift_rect(item.bounds,x,y);
                        item.text_bounds=shift_rect(item.text_bounds,x,y);
                    }
                    assert_eq!(actual,expected,"translation treated signed origin as width/identity");
                    assert_frame_geometry(&actual,shifted,dpi,&order,&reserved,x);
                    cases+=1;
                }
            }
        }
    }
    assert_eq!(cases,3_000);
}

#[test]
fn invalid_physical_regions_are_rejected_for_all_preferences_even_empty(){
    let mut engine=WidgetEngine::new(42).unwrap();
    let base=WidgetAreas{panel:Rect::new(-2000,-10,1000,38),
        left:Some(Rect::new(-1980,-10,180,38)),center:Some(Rect::new(-1700,-10,300,38)),
        right:Some(Rect::new(-1350,-10,250,38))};
    for order in legal_orders(){
        for invalid in [WidgetAreas{left:base.center,..base},
            WidgetAreas{right:Some(Rect::new(-1020,-10,100,38)),..base},
            WidgetAreas{left:Some(Rect::new(-1980,-10,0,38)),..base},
            WidgetAreas{center:Some(Rect::new(i32::MAX-1,0,10,10)),..base},
            WidgetAreas{left:Some(Rect::new(-1200,-10,100,38)),center:Some(Rect::new(-1700,-10,200,38)),right:None,..base},
            WidgetAreas{panel:Rect::new(-2000,-10,1000,-38),..base}]{
            assert_eq!(engine.plan_with_order(invalid,96,&order),Err(WidgetError::InvalidGeometry));
        }
        for dpi in [0,47,769,u32::MAX]{
            assert_eq!(engine.plan_with_order(base,dpi,&order),Err(WidgetError::InvalidDpi));
        }
    }
}
