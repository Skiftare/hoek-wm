//! Future 3.x bridge from the panel's existing typed local observations to
//! its compiled widget draw plan. No OS calls, new status polling, title
//! forwarding, taskbar mutation, or manifest parsing. Geometry reserves
//! the existing Apps/Deactivate hit targets and preserves real wide-screen
//! workspace pills, date and current local caption as separate host UI.
#![forbid(unsafe_code)]

use crate::{layout::{self,Box2,WorkspaceView},widget_renderer::{
    BatteryStatus,ControllerStatus,DesktopSummary,LocalTime,ManagerFacts,ReadOnlyContext,
    Rect,WidgetAreas,WidgetEngine,WidgetFrame,
}};
use std::sync::atomic::{AtomicU64,Ordering};

static NEXT_EPOCH:AtomicU64=AtomicU64::new(1);

#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub struct Facts{
    manager:ManagerFacts,
    clock:Option<LocalTime>,
    battery:BatteryStatus,
}
/// These inputs are already collected by the existing panel paint event.
/// Peer liveness/identity must be verified by the shell adapter before this
/// call. An unavailable peer cannot leak its last scalar properties.
pub fn local_facts(peer_verified:bool,workspace:WorkspaceView,managed:Option<usize>,
    year:u16,month:u16,day:u16,hour:u16,minute:u16,power_ok:bool,power_flag:u8,percent:u8)->Facts
{
    let manager=if peer_verified{
        let desktops=match workspace{
            WorkspaceView::Native{active,count}=>u16::try_from(active).ok().zip(u16::try_from(count).ok())
                .map(|(active,total)|DesktopSummary{active,total}),
            _=>None,
        };
        ManagerFacts{controller:ControllerStatus::Connected,desktops,
            managed_count:if desktops.is_some(){managed.and_then(|n|u32::try_from(n).ok())}else{None}}
    }else{
        ManagerFacts{controller:ControllerStatus::Unavailable,desktops:None,managed_count:None}
    };
    let clock=(||Some(LocalTime{year,month:month.try_into().ok()?,day:day.try_into().ok()?,
        hour:hour.try_into().ok()?,minute:minute.try_into().ok()?}))();
    // SYSTEM_POWER_STATUS fields already collected by the native panel.
    // 255 => unknown flags; 128 => no battery; 8 => charging.
    let battery=if !power_ok||power_flag==255{BatteryStatus::Unknown}
        else if power_flag&128!=0{BatteryStatus::Absent}
        else if percent<=100{BatteryStatus::Present{percent,charging:Some(power_flag&8!=0)}}
        else{BatteryStatus::Unknown};
    Facts{manager,clock,battery}
}

pub struct WidgetBridge{
    epoch:u64,
    revision:u64,
    last:Option<Facts>,
    engine:Option<WidgetEngine>,
}
impl WidgetBridge{
    pub fn new()->Self{
        // One nonzero local identity per renderer/monitor instance. No
        // arbitrary external epoch or revision accepted by this bridge.
        let epoch=NEXT_EPOCH.fetch_update(Ordering::Relaxed,Ordering::Relaxed,|n|n.checked_add(1)).unwrap_or(0);
        Self{epoch,revision:0,last:None,engine:WidgetEngine::new(epoch).ok()}
    }
    pub fn plan(&mut self,areas:WidgetAreas,dpi:u32,facts:Facts)->Option<WidgetFrame>{
        let engine=self.engine.as_mut()?;
        if self.last!=Some(facts){
            self.last=Some(facts);
            if let Some(revision)=self.revision.checked_add(1){
                self.revision=revision;
                // Any invalid typed values cause WidgetEngine to discard
                // old facts and produce the explicit stale fallback.
                let _=engine.update_context(ReadOnlyContext{host_epoch:self.epoch,revision,
                    manager:facts.manager,local_time:facts.clock,battery:facts.battery});
            }else{engine.mark_stale();}
        }
        // Every call is driven by an existing paint/resize event; no timer.
        // On geometry failure the adapter draws no widgets (or a static
        // fallback in a separately validated free area).
        engine.plan(areas,dpi).ok().map(|plan|plan.frame)
    }
}

#[derive(Clone,Copy,Debug)]
pub struct PanelWidgetLayout{
    pub areas:WidgetAreas,
    /// Preserve real D1…D9 pills if their existing slot can fit them.
    /// No duplicate declarative compact desktop widget in that case.
    pub pills:Option<Box2>,
    /// Existing host-only read-only focused caption remains separate,
    /// never becomes a module input or an imported manifest value.
    pub caption:Option<Box2>,
    /// Existing date remains visible where its allotted native slot fits.
    pub date:Option<Box2>,
}
fn physical_strip(b:Box2,w:i32,h:i32,dpi:u32)->Option<Rect>{
    if !b.left.is_finite()||!b.right.is_finite()||b.right<=b.left{return None;}
    // Existing panel geometry uses logical DIPs. Round *inward* once so
    // pixel draw rectangles cannot overlap adjacent native hit targets.
    let scale=f64::from(dpi)/96.;
    let left=(f64::from(b.left)*scale).ceil();
    let right=(f64::from(b.right)*scale).floor();
    if left<0.||right>f64::from(w)||right<=left{return None;}
    Some(Rect::new(left as i32,0,(right-left) as i32,h))
}
impl PanelWidgetLayout{
    pub fn new(w:u32,h:u32,dpi:u32,workspace:WorkspaceView,has_caption:bool)->Option<Self>{
        if !(48..=768).contains(&dpi)||w==0||h==0||w>32767||h>32767{return None;}
        let width=w as f32*96./dpi as f32;
        let height=h as f32*96./dpi as f32;
        let workspace_count=workspace.geometry_count().or(Some(1)); // reserve compact unknown fallback
        let workspace_box=layout::workspace_slot(width,height,workspace_count);
        let pills=workspace_box.filter(|b|workspace.pills().is_some_and(|(_,count)|
            b.right-b.left>=count as f32*25.));
        let left=if pills.is_some(){None}else{
            workspace_box.and_then(|b|physical_strip(b,w as i32,h as i32,dpi))
        };
        let old_status=layout::status_slots(width,height,workspace_count);
        let mut date=None;let mut right=None;
        if let Some(clock)=old_status[0]{
            let end=clock.right;
            let start=old_status.iter().flatten().map(|b|b.left).fold(end,f32::min);
            // Preserve a date label at the inner edge of the old status
            // group; remaining adjacent strip holds battery + clock. The
            // group stays strictly before Deactivate's unused gutter.
            let module_left=if let Some(date_box)=old_status[1]{
                let date_width=date_box.right-date_box.left;
                date=Some(Box2{left:start,right:start+date_width,top:date_box.top,bottom:date_box.bottom});
                start+date_width+4.
            }else{start};
            right=physical_strip(Box2{left:module_left,right:end,top:0.,bottom:height},
                w as i32,h as i32,dpi);
        }
        let mut caption=None;let mut center=None;
        if let Some(slot)=layout::window_slot(width,height,workspace_count){
            let available=slot.right-slot.left;
            let module_left=if has_caption{
                // Preserve ≥104 DIP for the focus caption. If no useful
                // room remains, omit center modules rather than cover it.
                let group_max=312.; // compiled count + controller max + gap
                let caption_width=(available-group_max-8.).max(104.).min(available);
                caption=Some(Box2{left:slot.left,right:slot.left+caption_width,top:slot.top,bottom:slot.bottom});
                slot.left+caption_width+8.
            }else{slot.left};
            center=physical_strip(Box2{left:module_left,right:slot.right,top:0.,bottom:height},
                w as i32,h as i32,dpi);
        }
        Some(Self{areas:WidgetAreas{panel:Rect::new(0,0,w as i32,h as i32),left,center,right},
            pills,caption,date})
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    use crate::widget_renderer::Availability;
    fn facts(peer:bool,workspace:WorkspaceView,managed:Option<usize>)->Facts{
        local_facts(peer,workspace,managed,2028,2,29,18,40,true,8,72)
    }
    #[test]
    fn typed_existing_observations_no_fake_controller_or_battery(){
        let a=facts(false,WorkspaceView::Native{active:2,count:3},Some(5));
        assert_eq!(a.manager.controller,ControllerStatus::Unavailable);
        assert!(a.manager.desktops.is_none()&&a.manager.managed_count.is_none());
        assert_eq!(a.battery,BatteryStatus::Present{percent:72,charging:Some(true)});
        let b=local_facts(true,WorkspaceView::NativeUnavailable,Some(0),2028,2,29,18,40,true,128,255);
        assert!(b.manager.desktops.is_none());assert_eq!(b.manager.managed_count,None);
        assert_eq!(b.battery,BatteryStatus::Absent);
        let c=local_facts(true,WorkspaceView::Unknown,None,2028,2,29,256,40,false,0,50);
        assert!(c.clock.is_none());assert_eq!(c.battery,BatteryStatus::Unknown);
    }
    #[test]
    fn signed_physical_strips_respect_native_controls_and_each_other(){
        for dpi in [96,120,144,192]{
            for dip_width in [180u32,320,640,800,1024,1280,1920]{
                for workspace in [WorkspaceView::Unknown,WorkspaceView::Native{active:2,count:3},
                    WorkspaceView::Native{active:11,count:21}]{
                    let width=dip_width*dpi/96;let height=38*dpi/96;
                    let geometry=PanelWidgetLayout::new(width,height,dpi,workspace,true).unwrap();
                    let logical_w=width as f32*96./dpi as f32;let logical_h=height as f32*96./dpi as f32;
                    let mut reserved=vec![layout::menu(logical_w,logical_h)];
                    if let Some((b,_))=layout::deactivate_button(logical_w,logical_h){reserved.push(b);}
                    reserved.extend([geometry.pills,geometry.caption,geometry.date].into_iter().flatten());
                    let slots:Vec<_>=[geometry.areas.left,geometry.areas.center,geometry.areas.right].into_iter().flatten().collect();
                    for (i,r) in slots.iter().enumerate(){
                        assert!(geometry.areas.panel.contains(*r));
                        let l=r.x as f64*96./f64::from(dpi);
                        let right=(r.x+r.width) as f64*96./f64::from(dpi);
                        for b in &reserved{
                            assert!(right<=f64::from(b.left)+1e-6||l>=f64::from(b.right)-1e-6,
                                "overlap at {dip_width}, {dpi}, {workspace:?}: {r:?}, {b:?}");
                        }
                        for other in slots.iter().skip(i+1){assert!(r.x+r.width<=other.x);}
                    }
                    let mut bridge=WidgetBridge::new();
                    let frame=bridge.plan(geometry.areas,dpi,facts(true,workspace,Some(4))).expect("valid widget areas");
                    for item in frame.items{assert!(slots.iter().any(|r|r.contains(item.bounds)));}
                }
            }
        }
    }
    #[test]
    fn actual_wide_pills_and_date_caption_preserved_without_duplicate(){
        let geometry=PanelWidgetLayout::new(1280,38,96,WorkspaceView::Native{active:2,count:3},true).unwrap();
        assert!(geometry.pills.is_some()&&geometry.areas.left.is_none());
        assert!(geometry.date.is_some()&&geometry.caption.is_some()&&geometry.areas.right.is_some());
        let mut bridge=WidgetBridge::new();
        let frame=bridge.plan(geometry.areas,96,facts(true,WorkspaceView::Native{active:2,count:3},Some(6))).unwrap();
        assert_eq!(frame.availability,Availability::Ready);
        assert!(!frame.items.iter().any(|i|i.text.starts_with("D ")));
        assert!(frame.items.iter().any(|i|i.text=="18:40"));
        assert!(frame.items.iter().any(|i|i.text=="BAT 72%"));
        let large=PanelWidgetLayout::new(1280,38,96,WorkspaceView::Native{active:11,count:21},false).unwrap();
        assert!(large.pills.is_none()&&large.areas.left.is_some());
        let frame=bridge.plan(large.areas,96,facts(true,WorkspaceView::Native{active:11,count:21},Some(6))).unwrap();
        assert!(frame.items.iter().any(|i|i.text=="D 11/21"));
    }
    #[test]
    fn local_updates_only_increment_on_changed_typed_facts(){
        let g=PanelWidgetLayout::new(1200,38,96,WorkspaceView::Unknown,false).unwrap();
        let mut bridge=WidgetBridge::new();let a=facts(false,WorkspaceView::Unknown,None);
        bridge.plan(g.areas,96,a).unwrap();assert_eq!(bridge.revision,1);
        bridge.plan(g.areas,96,a).unwrap();assert_eq!(bridge.revision,1);
        let b=facts(true,WorkspaceView::Native{active:1,count:2},Some(1));
        bridge.plan(g.areas,96,b).unwrap();assert_eq!(bridge.revision,2);
        let broken=local_facts(true,WorkspaceView::Unknown,None,2027,2,29,18,40,true,0,50);
        let frame=bridge.plan(g.areas,96,broken).unwrap();
        assert_eq!(frame.availability,Availability::StaleContext);
        assert!(frame.items.iter().all(|i|i.module_id.is_none()));
    }
}
