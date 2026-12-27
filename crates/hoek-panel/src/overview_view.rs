//! Future native overview UI contract, not wired to 0.2.x.
//!
//! Pure physical-pixel rendering/input plan for a native HWND/D2D host.
//! No screenshots, window titles, hooks, COM, HWNDs, switch calls, capture,
//! persistence or synthetic desktop slots. A real host must paint the plan,
//! surface the accessible names/roles using native controls/UI Automation,
//! bind input only to its own foreground overview window, and authenticate
//! and revalidate the typed activation intent via the manager before any
//! future switch. This module by itself changes no OS state.
#![forbid(unsafe_code)]

use hoek_core::overview_model::{
    ActivationTarget, DesktopCard, DesktopKey, Navigation, OverviewError,
    OverviewLayout, OverviewModel, OverviewStyle, Point, Rect, Snapshot, ViewStamp,
};

const MAX_VIEW_PX: i32 = 65_535;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Rgb(pub u8, pub u8, pub u8);
const BACKGROUND: Rgb = Rgb(27,27,29);
const SURFACE: Rgb = Rgb(37,37,41);
const PREVIEW: Rgb = Rgb(21,21,23);
const TEXT: Rgb = Rgb(236,232,225);
const MUTED: Rgb = Rgb(160,154,146);
const ACCENT: Rgb = Rgb(198,155,100);
const BORDER: Rgb = Rgb(71,69,70);
const TILE: Rgb = Rgb(78,75,72);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FontRole { Heading, Label, Secondary, Button }
impl FontRole {
    /// Physical font em size for the renderer. Convert to D2D DIP once if
    /// that target is DPI aware. Host may choose its accessible system font.
    pub fn size_px(self,dpi:u32)->i32 {
        dip(match self {Self::Heading=>22,Self::Label=>16,Self::Secondary=>13,Self::Button=>14},dpi.clamp(48,768))
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Align { Left, Center }

/// Rectangles and stroke thickness are *physical* pixels in the same client
/// coordinate space as the input. The host converts once for its D2D target;
/// no extra DPI multiplication. Clip text to its rect and ellipsize only
/// visual text; accessible names retain the full string. Stroke lies inside
/// its rectangle and uses square corners. No thumbnail/image operation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Draw {
    Fill { rect: Rect, color: Rgb },
    Stroke { rect: Rect, color: Rgb, width_px: i32 },
    Text { rect: Rect, text: String, color: Rgb, font: FontRole, align: Align },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Role { DesktopCard, Button }
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Target {
    Card(ActivationTarget),
    Previous, Next, Activate, Close,
}

/// An opaque, frame-bound command token. Do not construct one from an
/// external desktop index or accept one from an unrelated window.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ControlToken { stamp: ViewStamp, target: Target }
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Control {
    pub token: ControlToken,
    pub role: Role,
    pub rect: Rect,
    pub name: String,
    pub description: String,
    pub enabled: bool,
    pub active: bool,
    pub selected: bool,
    pub keyboard_focused: bool,
    /// Cards are one tab group: only its selected member is a tab stop.
    /// All actual cards still expose native selectable roles and names.
    pub tab_stop: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Focus { Cards, Previous, Next, Activate, Close }
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Key { Left, Right, Up, Down, Home, End, PageUp, PageDown, Tab, BackTab, Enter, Escape }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Outcome {
    Unchanged,
    Redraw,
    Close,
    /// Future manager request only: does not switch, close the window or
    /// authorize an OS action. A repeated Enter is ignored until completion.
    RequestActivation(ActivationTarget),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ViewError {
    Model(OverviewError),
    InvalidDpi,
    ViewportTooSmall,
    Geometry,
    StaleFrame,
    UnverifiedControl,
}
impl From<OverviewError> for ViewError {
    fn from(value: OverviewError) -> Self { Self::Model(value) }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Frame {
    pub stamp: ViewStamp,
    pub viewport: Rect,
    pub dpi: u32,
    pub draw: Vec<Draw>,
    pub controls: Vec<Control>,
    pub accessible_heading: String,
    pub accessible_status: String,
    pub first_visible_index: Option<usize>,
    pub last_visible_index: Option<usize>,
    pub desktop_count: usize,
}

impl Frame {
    fn control_at(&self, point: Point) -> Option<ControlToken> {
        self.controls.iter().find(|c| c.enabled && c.rect.contains(point)).map(|c| c.token)
    }
    fn contains_token(&self, token: ControlToken) -> bool {
        self.controls.iter().any(|c| c.enabled && c.token == token)
    }
}

fn dip(value: i32, dpi: u32) -> i32 {
    ((i64::from(value) * i64::from(dpi) + 48) / 96) as i32
}
fn checked_rect(x: i64,y:i64,w:i64,h:i64) -> Result<Rect,ViewError> {
    if w <= 0 || h <= 0 || x.checked_add(w).ok_or(ViewError::Geometry)? > i64::from(i32::MAX)
        || y.checked_add(h).ok_or(ViewError::Geometry)? > i64::from(i32::MAX) {
        return Err(ViewError::Geometry);
    }
    Ok(Rect::new(x.try_into().map_err(|_|ViewError::Geometry)?,
        y.try_into().map_err(|_|ViewError::Geometry)?,
        w.try_into().map_err(|_|ViewError::Geometry)?,
        h.try_into().map_err(|_|ViewError::Geometry)?))
}
fn part(parent:Rect,x:i32,y:i32,w:i32,h:i32)->Result<Rect,ViewError>{
    let rect=checked_rect(i64::from(parent.x)+i64::from(x),
        i64::from(parent.y)+i64::from(y),i64::from(w),i64::from(h))?;
    if !parent.contains_rect(rect){return Err(ViewError::Geometry);}
    Ok(rect)
}
fn inset(parent:Rect,amount:i32)->Result<Rect,ViewError>{
    let x=amount.min((parent.width-1)/2);
    let y=amount.min((parent.height-1)/2);
    part(parent,x,y,parent.width-2*x,parent.height-2*y)
}

struct Chrome {
    title:Rect, subtitle:Rect, cards:Rect, footer_status:Rect, footer_hint:Rect,
    buttons:[Rect;4], style:OverviewStyle, dpi:u32,
}
impl Chrome {
    fn layout(viewport:Rect,dpi:u32)->Result<Self,ViewError>{
        if !(48..=768).contains(&dpi){return Err(ViewError::InvalidDpi);}
        checked_rect(viewport.x.into(),viewport.y.into(),viewport.width.into(),viewport.height.into())?;
        // Never paint overlapping or unreadable controls on a tiny surface.
        // Host reports size error and closes/repositions its own overlay.
        if viewport.width < dip(360,dpi)||viewport.height < dip(300,dpi)
            ||viewport.width>MAX_VIEW_PX||viewport.height>MAX_VIEW_PX{
            return Err(ViewError::ViewportTooSmall);
        }
        let p=dip(16,dpi);let gap=dip(8,dpi);
        let header=dip(65,dpi);
        let footer=dip(100,dpi);
        let title=part(viewport,p,dip(10,dpi),viewport.width-2*p,dip(26,dpi))?;
        let subtitle=part(viewport,p,dip(38,dpi),viewport.width-2*p,dip(20,dpi))?;
        let cards=part(viewport,0,header,viewport.width,viewport.height-header-footer)?;
        let footer_y=viewport.height-footer;
        let footer_status=part(viewport,p,footer_y+dip(5,dpi),viewport.width-2*p,dip(20,dpi))?;
        let footer_hint=part(viewport,p,footer_y+dip(77,dpi),viewport.width-2*p,dip(18,dpi))?;
        let button_area=viewport.width-2*p-3*gap;
        let unit=button_area/4;
        let rem=button_area%4;
        let mut buttons=[viewport;4];let mut x=p;
        for (i,b) in buttons.iter_mut().enumerate(){
            let w=unit+if (i as i32)<rem{1}else{0};
            *b=part(viewport,x,footer_y+dip(34,dpi),w,dip(36,dpi))?;
            x+=w+gap;
        }
        let style=OverviewStyle{
            outer_padding:p,card_gap:dip(12,dpi),min_card_width:dip(220,dpi),
            min_card_height:dip(158,dpi),label_height:dip(48,dpi).min(256),
            preview_padding:dip(8,dpi),max_columns:3,max_rows:3,
        };
        Ok(Self{title,subtitle,cards,footer_status,footer_hint,buttons,style,dpi})
    }
}
fn text(draw:&mut Vec<Draw>,rect:Rect,value:impl Into<String>,color:Rgb,font:FontRole,align:Align) {
    draw.push(Draw::Text{rect,text:value.into(),color,font,align});
}
fn stroke(draw:&mut Vec<Draw>,rect:Rect,color:Rgb,w:i32) {
    // At tiny schematic tiles use a visible fill but no stroke beyond bounds.
    let width_px=w.min(rect.width/2).min(rect.height/2);
    if width_px>0 {draw.push(Draw::Stroke{rect,color,width_px});}
}
fn card_label(card:&DesktopCard)->String {
    match (card.active,card.selected){
        (true,true)=>"Active · Selected".into(),
        (true,false)=>"Active".into(),
        (false,true)=>"Selected".into(),
        (false,false)=>"".into(),
    }
}
fn card_description(card:&DesktopCard)->String{
    let mut bits=Vec::new();
    if card.active{bits.push("Current desktop".into());}
    if card.selected{bits.push("Selected".into());}
    bits.push(format!("{} known managed tiles",card.total_tiles));
    if card.omitted_tiles>0{bits.push(format!("{} tiles not shown",card.omitted_tiles));}
    if card.omitted_monitors>0{bits.push(format!("{} monitor shapes not shown",card.omitted_monitors));}
    if card.monitors.is_empty(){bits.push("No monitor geometry visible".into());}
    bits.push("Schematic preview, not a live thumbnail".into());
    bits.join(". ")
}
fn draw_card(draw:&mut Vec<Draw>,card:&DesktopCard,chrome:&Chrome,focused:bool)->Result<(),ViewError>{
    let border=dip(1,chrome.dpi).max(1);
    draw.push(Draw::Fill{rect:card.rect,color:SURFACE});
    stroke(draw,card.rect,if card.selected{ACCENT}else if card.active{TEXT}else{BORDER},
        if card.selected{border*2}else{border});
    if focused{
        let inside=inset(card.rect,dip(3,chrome.dpi))?;
        stroke(draw,inside,TEXT,border);
    }
    // Top label may be short on a tiny screen, but the complete accessible
    // name/status is retained and the native renderer clips text.
    let pad=dip(8,chrome.dpi).min((card.rect.width-1)/2);
    let label_h=chrome.style.label_height.min(card.rect.height);
    let line1=dip(20,chrome.dpi).min(label_h);
    let top=dip(3,chrome.dpi).min((label_h-line1).max(0));
    let label=part(card.rect,pad,top,card.rect.width-2*pad,line1)?;
    text(draw,label,format!("Desktop {}",card.index),TEXT,FontRole::Label,Align::Left);
    let remaining=label_h-top-line1;
    if remaining>0 {
        let detail=part(card.rect,pad,top+line1,card.rect.width-2*pad,remaining)?;
        let status=card_label(card);
        let mut detail_text=if status.is_empty(){String::new()}else{format!("{status} · ")};
        detail_text.push_str(&format!("{} tiles",card.total_tiles));
        if card.omitted_tiles>0{detail_text.push_str(&format!(", {} omitted",card.omitted_tiles));}
        text(draw,detail,detail_text,if card.selected{ACCENT}else{MUTED},FontRole::Secondary,Align::Left);
    }
    if let Some(area)=card.preview_area{
        draw.push(Draw::Fill{rect:area,color:PREVIEW});
        for monitor in &card.monitors{
            draw.push(Draw::Fill{rect:monitor.rect,color:SURFACE});
            stroke(draw,monitor.rect,if monitor.focused{TEXT}else{BORDER},border);
            for tile in &monitor.tiles{
                draw.push(Draw::Fill{rect:tile.rect,color:if tile.focused{ACCENT}else{TILE}});
                stroke(draw,tile.rect,if tile.focused{TEXT}else{MUTED},border);
            }
        }
        if card.monitors.is_empty(){
            text(draw,area,"Geometry unavailable",MUTED,FontRole::Secondary,Align::Center);
        }
    }
    Ok(())
}

pub struct OverviewView {
    model:OverviewModel,
    layout:Option<OverviewLayout>,
    frame:Option<Frame>,
    focus:Focus,
    pressed:Option<ControlToken>,
    pending:Option<ActivationTarget>,
    active_index:Option<usize>,
    closed:bool,
    blocked:bool,
    read_only:bool,
}
impl OverviewView {
    pub fn new(snapshot:Snapshot)->Result<Self,ViewError>{
        let active_index=snapshot.active.and_then(|id|snapshot.desktops.iter().position(|d|d.id==id)).map(|i|i+1);
        Ok(Self{model:OverviewModel::new(snapshot)?,layout:None,frame:None,focus:Focus::Cards,
            pressed:None,pending:None,active_index,closed:false,blocked:false,read_only:false})
    }
    /// Actual native preview uses this constructor until independently
    /// verified typed switching is integrated. No activation intent can be
    /// produced, and the Open control is explicitly disabled.
    pub fn new_read_only(snapshot:Snapshot)->Result<Self,ViewError>{
        let mut view=Self::new(snapshot)?;
        view.read_only=true;
        Ok(view)
    }
    pub fn frame(&self)->Option<&Frame>{self.frame.as_ref()}
    fn invalidate(&mut self){
        self.frame=None;self.layout=None;self.pressed=None;self.pending=None;
    }
    /// Verified same-instance updates only. On rejection clear the view and
    /// any queued click/activation: a native host must not keep old controls
    /// actionable or turn an unauthenticated new instance into a reset. After
    /// rejection, a strictly newer accepted same-instance snapshot is required
    /// before rendering another actionable frame.
    pub fn update_snapshot(&mut self,snapshot:Snapshot)->Result<bool,ViewError>{
        if self.closed{return Err(ViewError::StaleFrame);}
        let active_index=snapshot.active.and_then(|id|snapshot.desktops.iter().position(|d|d.id==id)).map(|i|i+1);
        match self.model.update(snapshot){
            Ok(changed)=>{
                if changed{self.active_index=active_index;self.invalidate();self.focus=Focus::Cards;self.blocked=false;}
                Ok(changed)
            }
            Err(e)=>{self.invalidate();self.blocked=true;Err(e.into())}
        }
    }
    fn tabs(&self)->Vec<Focus>{
        let Some(frame)=&self.frame else{return vec![Focus::Close];};
        let mut tabs=Vec::new();
        if frame.controls.iter().any(|c|c.role==Role::DesktopCard&&c.enabled){tabs.push(Focus::Cards);}
        for (target,focus) in [(Target::Previous,Focus::Previous),(Target::Next,Focus::Next),
            (Target::Activate,Focus::Activate),(Target::Close,Focus::Close)]{
            if frame.controls.iter().any(|c|c.token.target==target&&c.enabled){tabs.push(focus);}
        }
        tabs
    }
    /// Build a new plan for the exact physical client viewport. Always
    /// invalidates previous frame tokens, including failed resize/redraw.
    pub fn render(&mut self,viewport:Rect,dpi:u32)->Result<&Frame,ViewError>{
        self.invalidate();
        if self.closed||self.blocked{return Err(ViewError::StaleFrame);}
        let chrome=Chrome::layout(viewport,dpi)?;
        let layout=self.model.layout(chrome.cards,chrome.style)?;
        let count=layout.hidden_before()+layout.cards().len()+layout.hidden_after();
        let first=layout.cards().first().map(|c|c.index);
        let last=layout.cards().last().map(|c|c.index);
        let active=self.active_index.map(|i|format!("Active desktop: {i}")).unwrap_or_else(||"No active desktop available".into());
        let mut status=match(first,last){
            (Some(a),Some(b))=>format!("Showing {a}–{b} of {count} · {active}"),
            _=>"No native desktop catalog available".into(),
        };
        if self.read_only {status.push_str(" · Read-only");}
        let selectable=layout.cards().iter().any(|c|c.selected);
        let enabled=[layout.hidden_before()>0,layout.hidden_after()>0,selectable&&!self.read_only,true];
        let focus_allowed=match self.focus{
            Focus::Cards=>selectable,Focus::Previous=>enabled[0],Focus::Next=>enabled[1],
            Focus::Activate=>enabled[2],Focus::Close=>true,
        };
        if !focus_allowed{self.focus=if selectable{Focus::Cards}else{Focus::Close};}
        let mut draw=vec![Draw::Fill{rect:viewport,color:BACKGROUND}];
        let mut controls=Vec::new();
        text(&mut draw,chrome.title,"Hoek overview",TEXT,FontRole::Heading,Align::Left);
        text(&mut draw,chrome.subtitle,if self.read_only{
            "Read-only schematic · no screenshots or app titles"
        }else{"Schematic preview · no screenshots or app titles"},MUTED,FontRole::Secondary,Align::Left);
        for card in layout.cards(){
            let hit=layout.hit_test(Point{x:card.rect.x,y:card.rect.y}).ok_or(ViewError::Geometry)?;
            if hit.desktop()!=card.id{return Err(ViewError::Geometry);}
            let focused=card.selected&&self.focus==Focus::Cards;
            draw_card(&mut draw,card,&chrome,focused)?;
            controls.push(Control{token:ControlToken{stamp:layout.stamp(),target:Target::Card(hit)},
                role:Role::DesktopCard,rect:card.rect,name:format!("Desktop {}",card.index),
                description:card_description(card),enabled:true,active:card.active,selected:card.selected,
                keyboard_focused:focused,tab_stop:card.selected});
        }
        if count==0{
            text(&mut draw,chrome.cards,"No verified native desktops. Close and check the manager.",
                MUTED,FontRole::Label,Align::Center);
        }
        text(&mut draw,chrome.footer_status,status.clone(),TEXT,FontRole::Secondary,Align::Left);
        text(&mut draw,chrome.footer_hint,if self.read_only{
            "Arrows · PgUp/PgDn · Read-only · Esc close"
        }else{"Arrows · PgUp/PgDn · Enter request · Esc close"},
            MUTED,FontRole::Secondary,Align::Left);
        for (i,(target,focus,name,description)) in [
            (Target::Previous,Focus::Previous,"Previous","Select a desktop on the previous page"),
            (Target::Next,Focus::Next,"Next","Select a desktop on the next page"),
            (Target::Activate,Focus::Activate,"Open",if self.read_only{
                "Desktop switching unavailable in this read-only preview"
            }else{"Request activation of the selected desktop"}),
            (Target::Close,Focus::Close,"Close","Close overview without requesting activation"),
        ].into_iter().enumerate(){
            let rect=chrome.buttons[i];let on=enabled[i];let focused=self.focus==focus;
            draw.push(Draw::Fill{rect,color:if on&&i==2{ACCENT}else{SURFACE}});
            stroke(&mut draw,rect,if focused{TEXT}else if on{MUTED}else{BORDER},
                dip(if focused{2}else{1},dpi).max(1));
            text(&mut draw,rect,name,if !on{MUTED}else if i==2{BACKGROUND}else{TEXT},
                FontRole::Button,Align::Center);
            controls.push(Control{token:ControlToken{stamp:layout.stamp(),target},role:Role::Button,
                rect,name:name.into(),description:description.into(),enabled:on,active:false,
                selected:false,keyboard_focused:focused,tab_stop:on});
        }
        self.frame=Some(Frame{stamp:layout.stamp(),viewport,dpi,draw,controls,
            accessible_heading:if self.read_only{"Hoek overview, read-only schematic preview".into()}
                else{"Hoek overview, schematic preview".into()},accessible_status:status,
            first_visible_index:first,last_visible_index:last,desktop_count:count});
        self.layout=Some(layout);
        self.frame.as_ref().ok_or(ViewError::StaleFrame)
    }
    fn check(&self,stamp:ViewStamp)->Result<(),ViewError>{
        if self.closed||self.blocked||self.frame.as_ref().is_none_or(|f|f.stamp!=stamp){
            return Err(ViewError::StaleFrame);
        }
        Ok(())
    }
    fn close(&mut self)->Outcome{
        self.closed=true;self.invalidate();Outcome::Close
    }
    fn navigation(&mut self,direction:Navigation)->Result<Outcome,ViewError>{
        let layout=self.layout.as_ref().ok_or(ViewError::StaleFrame)?;
        let changed=self.model.navigate(layout,direction)?.is_some();
        let moved_focus=self.focus!=Focus::Cards;
        self.focus=Focus::Cards;
        if changed||moved_focus{self.invalidate();Ok(Outcome::Redraw)}else{Ok(Outcome::Unchanged)}
    }
    fn request(&mut self)->Result<Outcome,ViewError>{
        if self.read_only||self.pending.is_some(){return Ok(Outcome::Unchanged);}
        let layout=self.layout.as_ref().ok_or(ViewError::StaleFrame)?;
        let Some(intent)=self.model.activation_for_selection(layout)? else{return Ok(Outcome::Unchanged);};
        self.pending=Some(intent);self.pressed=None;
        Ok(Outcome::RequestActivation(intent))
    }
    /// Only resolve the one current local explicit activation intent. The
    /// future manager still independently authenticates instance/revision,
    /// real GUID catalog and selected target. None of that is done here.
    pub fn validate_pending(&self,target:ActivationTarget)->Result<DesktopKey,ViewError>{
        if self.closed||self.pending!=Some(target){return Err(ViewError::StaleFrame);}
        self.check(target.stamp())?;
        Ok(self.model.resolve_activation(target)?)
    }
    /// After an independently handled result (or a refused prototype
    /// request), require a redraw; do not imply any switch succeeded.
    pub fn finish_request(&mut self){self.invalidate();}
    fn invoke(&mut self,token:ControlToken)->Result<Outcome,ViewError>{
        self.check(token.stamp)?;
        if !self.frame.as_ref().is_some_and(|f|f.contains_token(token)){
            return Err(ViewError::UnverifiedControl);
        }
        if self.pending.is_some() && token.target!=Target::Close{return Ok(Outcome::Unchanged);}
        match token.target{
            Target::Card(hit)=>{
                let changed=self.model.select(hit)?;
                let was_elsewhere=self.focus!=Focus::Cards;self.focus=Focus::Cards;
                if changed||was_elsewhere{self.invalidate();Ok(Outcome::Redraw)}else{Ok(Outcome::Unchanged)}
            }
            Target::Previous=>self.navigation(Navigation::PageUp),
            Target::Next=>self.navigation(Navigation::PageDown),
            Target::Activate=>self.request(),
            Target::Close=>Ok(self.close()),
        }
    }
    /// Native accessible-control invocation, never an arbitrary external
    /// command or synthetic desktop number.
    pub fn invoke_control(&mut self,token:ControlToken)->Result<Outcome,ViewError>{
        self.pressed=None;self.invoke(token)
    }
    pub fn pointer_down(&mut self,stamp:ViewStamp,point:Point)->Result<(),ViewError>{
        self.pressed=None;self.check(stamp)?;
        self.pressed=self.frame.as_ref().and_then(|f|f.control_at(point));
        Ok(())
    }
    pub fn pointer_up(&mut self,stamp:ViewStamp,point:Point)->Result<Outcome,ViewError>{
        let pressed=self.pressed.take();self.check(stamp)?;
        let released=self.frame.as_ref().and_then(|f|f.control_at(point));
        match (pressed,released){
            (Some(a),Some(b)) if a==b=>self.invoke(a),
            _=>Ok(Outcome::Unchanged),
        }
    }
    pub fn cancel_pointer(&mut self){self.pressed=None;}
    pub fn key(&mut self,stamp:ViewStamp,key:Key)->Result<Outcome,ViewError>{
        self.pressed=None;
        // Escape is an emergency local close, even during an invalidated
        // frame or a pending activation. It never requests an OS operation.
        if key==Key::Escape{return Ok(self.close());}
        self.check(stamp)?;
        if self.pending.is_some(){return Ok(Outcome::Unchanged);}
        let direction=match key{
            Key::Left=>Some(Navigation::Left),Key::Right=>Some(Navigation::Right),
            Key::Up=>Some(Navigation::Up),Key::Down=>Some(Navigation::Down),
            Key::Home=>Some(Navigation::Home),Key::End=>Some(Navigation::End),
            Key::PageUp=>Some(Navigation::PageUp),Key::PageDown=>Some(Navigation::PageDown),
            _=>None,
        };
        if let Some(direction)=direction{return self.navigation(direction);}
        match key{
            Key::Tab|Key::BackTab=>{
                let tabs=self.tabs();
                if tabs.len()<=1{return Ok(Outcome::Unchanged);}
                let at=tabs.iter().position(|f|*f==self.focus).unwrap_or(0);
                let next=if key==Key::Tab{(at+1)%tabs.len()}else{(at+tabs.len()-1)%tabs.len()};
                self.focus=tabs[next];self.invalidate();Ok(Outcome::Redraw)
            }
            Key::Enter=>match self.focus{
                Focus::Cards|Focus::Activate=>self.request(),
                Focus::Previous=>self.navigation(Navigation::PageUp),
                Focus::Next=>self.navigation(Navigation::PageDown),
                Focus::Close=>Ok(self.close()),
            },
            _=>Ok(Outcome::Unchanged),
        }
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    use hoek_core::overview_model::{DesktopGeometry, FocusGeometry, InstanceKey,
        MonitorGeometry, MonitorKey, OwnedTileGeometry, WindowKey};
    fn desk(n:usize)->DesktopKey{DesktopKey::new(n as u128).unwrap()}
    fn monitor(n:u128)->MonitorKey{MonitorKey::new(n).unwrap()}
    fn window(n:u128)->WindowKey{WindowKey::new(n).unwrap()}
    fn snapshot(n:usize,active:Option<usize>)->Snapshot{
        Snapshot{instance:InstanceKey::new(1).unwrap(),revision:1,
            monitors:vec![MonitorGeometry{id:monitor(1),bounds:Rect::new(-1920,0,1920,1080)},
                MonitorGeometry{id:monitor(2),bounds:Rect::new(0,-360,2560,1440)}],
            desktops:(1..=n).map(|i|DesktopGeometry{id:desk(i),tiles:vec![]}).collect(),
            active:active.map(desk),focus:None}
    }
    const AREA:Rect=Rect::new(0,0,1200,1000);
    fn card(frame:&Frame,n:usize)->&Control{
        frame.controls.iter().find(|c|c.name==format!("Desktop {n}")).unwrap()
    }
    fn button<'a>(frame:&'a Frame,name:&str)->&'a Control{
        frame.controls.iter().find(|c|c.role==Role::Button&&c.name==name).unwrap()
    }
    fn point(c:&Control)->Point{Point{x:c.rect.x+c.rect.width/2,y:c.rect.y+c.rect.height/2}}
    fn stamp(view:&OverviewView)->ViewStamp{view.frame().unwrap().stamp}
    fn hit(view:&mut OverviewView,c:&Control)->Result<Outcome,ViewError>{
        let stamp=stamp(view);let point=point(c);
        view.pointer_down(stamp,point)?;view.pointer_up(stamp,point)
    }
    fn assert_frame_bounds(frame:&Frame){
        for op in &frame.draw{
            let rect=match op{Draw::Fill{rect,..}|Draw::Stroke{rect,..}|Draw::Text{rect,..}=>*rect};
            assert!(rect.width>0&&rect.height>0&&frame.viewport.contains_rect(rect));
        }
        for (i,c) in frame.controls.iter().enumerate(){
            assert!(frame.viewport.contains_rect(c.rect));
            for d in frame.controls.iter().skip(i+1){
                let a=c.rect;let b=d.rect;
                assert!(!(i64::from(a.x)<i64::from(b.x)+i64::from(b.width)
                    &&i64::from(b.x)<i64::from(a.x)+i64::from(a.width)
                    &&i64::from(a.y)<i64::from(b.y)+i64::from(b.height)
                    &&i64::from(b.y)<i64::from(a.y)+i64::from(a.height)));
            }
        }
        assert_eq!(frame.controls.iter().filter(|c|c.keyboard_focused).count(),1);
    }
    #[test]
    fn actual_active_and_selected_roles_not_color_only(){
        let mut s=snapshot(3,Some(2));
        s.desktops[1].tiles.push(OwnedTileGeometry{id:window(1),monitor:monitor(1),bounds:Rect::new(-1900,10,1000,800)});
        s.focus=Some(FocusGeometry{desktop:desk(2),monitor:monitor(1),window:window(1)});
        let mut view=OverviewView::new(s).unwrap();
        let frame=view.render(AREA,96).unwrap();
        assert_eq!(frame.desktop_count,3);
        assert!(card(frame,2).active&&card(frame,2).selected&&card(frame,2).keyboard_focused);
        assert!(card(frame,2).description.contains("Current desktop. Selected"));
        assert!(card(frame,2).description.contains("1 known managed tiles"));
        assert!(frame.draw.iter().any(|d|matches!(d,Draw::Text{text,..}if text.contains("Active · Selected"))));
        let stamp=frame.stamp;
        assert_eq!(view.key(stamp,Key::Right),Ok(Outcome::Redraw));
        let frame=view.render(AREA,96).unwrap();
        assert!(card(frame,2).active&&!card(frame,2).selected);
        assert!(!card(frame,3).active&&card(frame,3).selected);
        assert!(frame.accessible_status.contains("Active desktop: 2"));
        assert_frame_bounds(frame);
    }
    #[test]
    fn real_pages_over_nine_and_typed_activation_without_switch(){
        let mut view=OverviewView::new(snapshot(20,Some(10))).unwrap();
        let frame=view.render(AREA,96).unwrap();
        assert_eq!((frame.first_visible_index,frame.last_visible_index),(Some(10),Some(18)));
        assert!(button(frame,"Previous").enabled&&button(frame,"Next").enabled);
        let token=frame.stamp;
        assert_eq!(view.key(token,Key::PageDown),Ok(Outcome::Redraw));
        assert_eq!(view.key(token,Key::Enter),Err(ViewError::StaleFrame));
        let frame=view.render(AREA,96).unwrap();
        assert_eq!((frame.first_visible_index,frame.last_visible_index),(Some(19),Some(20)));
        assert!(frame.accessible_status.contains("Active desktop: 10"));
        assert!(!button(frame,"Next").enabled);
        let token=frame.stamp;
        let request=match view.key(token,Key::Enter).unwrap(){Outcome::RequestActivation(t)=>t,_=>panic!("expected request")};
        assert_eq!(view.validate_pending(request),Ok(desk(19)));
        assert_eq!(view.key(token,Key::Enter),Ok(Outcome::Unchanged));
        view.finish_request();
        assert_eq!(view.validate_pending(request),Err(ViewError::StaleFrame));
        let frame=view.render(AREA,96).unwrap();
        assert!(card(frame,19).selected&&!card(frame,19).active);
        assert_eq!(frame.desktop_count,20);
    }
    #[test]
    fn pointer_requires_same_control_and_card_click_only_selects(){
        let mut view=OverviewView::new(snapshot(3,Some(1))).unwrap();
        let frame=view.render(AREA,96).unwrap();
        let a=card(frame,1).clone();let b=card(frame,2).clone();let stamp=frame.stamp;
        view.pointer_down(stamp,point(&a)).unwrap();
        assert_eq!(view.pointer_up(stamp,point(&b)),Ok(Outcome::Unchanged));
        assert_eq!(hit(&mut view,&b),Ok(Outcome::Redraw));
        assert!(view.frame().is_none());
        let frame=view.render(AREA,96).unwrap();
        assert!(card(frame,2).selected&&!card(frame,2).active);
        let open=button(frame,"Open").clone();
        let request=match hit(&mut view,&open).unwrap(){Outcome::RequestActivation(t)=>t,_=>panic!()};
        assert_eq!(view.validate_pending(request),Ok(desk(2)));
    }
    #[test]
    fn redraw_resizes_and_invalidates_click_and_automation_tokens(){
        let mut view=OverviewView::new(snapshot(4,Some(1))).unwrap();
        let old=view.render(AREA,96).unwrap().clone();
        view.pointer_down(old.stamp,point(card(&old,2))).unwrap();
        let current=view.render(Rect::new(0,0,960,760),120).unwrap().clone();
        assert_ne!(old.stamp,current.stamp);
        assert_eq!(view.pointer_up(old.stamp,point(card(&old,2))),Err(ViewError::StaleFrame));
        assert_eq!(view.invoke_control(card(&old,2).token),Err(ViewError::StaleFrame));
        assert_eq!(view.pointer_up(current.stamp,point(card(&current,2))),Ok(Outcome::Unchanged));
        assert!(card(&current,1).selected);
    }
    #[test]
    fn same_instance_update_preserves_identity_or_current_active_fallback(){
        let mut view=OverviewView::new(snapshot(4,Some(1))).unwrap();
        let initial=view.render(AREA,96).unwrap().clone();
        assert_eq!(view.invoke_control(card(&initial,3).token),Ok(Outcome::Redraw));
        let old=view.render(AREA,96).unwrap().clone();
        let mut s=snapshot(4,Some(2));s.revision=2;s.desktops.swap(0,2);
        assert_eq!(view.update_snapshot(s),Ok(true));
        assert_eq!(view.invoke_control(card(&old,3).token),Err(ViewError::StaleFrame));
        let frame=view.render(AREA,96).unwrap();
        assert!(card(frame,1).selected&&!card(frame,1).active);
        assert!(card(frame,2).active);
        let mut s=snapshot(2,Some(2));s.revision=3;
        assert_eq!(view.update_snapshot(s),Ok(true));
        let frame=view.render(AREA,96).unwrap();
        assert!(card(frame,2).selected&&card(frame,2).active);
    }
    #[test]
    fn tab_order_skips_disabled_buttons_and_escape_is_local(){
        let mut view=OverviewView::new(snapshot(20,Some(1))).unwrap();
        let frame=view.render(AREA,96).unwrap();
        assert!(!button(frame,"Previous").enabled);
        let token=frame.stamp;
        assert_eq!(view.key(token,Key::Tab),Ok(Outcome::Redraw));
        let frame=view.render(AREA,96).unwrap();
        assert!(button(frame,"Next").keyboard_focused);
        let token=frame.stamp;
        assert_eq!(view.key(token,Key::Enter),Ok(Outcome::Redraw));
        let frame=view.render(AREA,96).unwrap();
        assert!(card(frame,10).keyboard_focused);
        let token=frame.stamp;
        assert_eq!(view.key(token,Key::BackTab),Ok(Outcome::Redraw));
        let frame=view.render(AREA,96).unwrap();
        assert!(button(frame,"Close").keyboard_focused);
        let token=frame.stamp;
        assert_eq!(view.key(token,Key::Escape),Ok(Outcome::Close));
        assert_eq!(view.render(AREA,96),Err(ViewError::StaleFrame));
    }
    #[test]
    fn empty_backend_is_truthful_and_only_close_is_enabled(){
        let mut view=OverviewView::new(snapshot(0,None)).unwrap();
        let frame=view.render(AREA,96).unwrap();
        assert_eq!(frame.desktop_count,0);
        assert_eq!(frame.controls.iter().filter(|c|c.enabled).count(),1);
        assert_eq!(frame.controls.iter().filter(|c|c.role==Role::DesktopCard).count(),0);
        assert!(frame.accessible_status.contains("No native desktop catalog"));
        assert!(button(frame,"Close").keyboard_focused);
        let token=frame.stamp;
        assert_eq!(view.key(token,Key::Enter),Ok(Outcome::Close));
    }
    #[test]
    fn scaled_signed_geometry_and_omissions_are_bounded(){
        let mut s=snapshot(15,Some(1));
        s.desktops[0].tiles.push(OwnedTileGeometry{id:window(9),monitor:monitor(1),bounds:Rect::new(90,20,20,30)});
        let mut view=OverviewView::new(s).unwrap();
        for(dpi,area)in[(96,AREA),(144,Rect::new(-1200,10,1500,1000)),(192,Rect::new(-1000,-100,720,600))]{
            let frame=view.render(area,dpi).unwrap();
            assert!(frame.controls.iter().filter(|c|c.role==Role::DesktopCard).count()<=9);
            assert!(card(frame,1).description.contains("1 tiles not shown"));
            assert_frame_bounds(frame);
        }
        assert_eq!(FontRole::Heading.size_px(192),44);
    }
    #[test]
    fn rejected_snapshot_and_invalid_resize_revoke_all_prior_requests(){
        let mut view=OverviewView::new(snapshot(3,Some(1))).unwrap();
        let old=view.render(AREA,96).unwrap().clone();
        let request=match view.key(old.stamp,Key::Enter).unwrap(){Outcome::RequestActivation(t)=>t,_=>panic!()};
        let mut s=snapshot(3,Some(1));s.instance=InstanceKey::new(2).unwrap();
        assert_eq!(view.update_snapshot(s),Err(ViewError::Model(OverviewError::InstanceMismatch)));
        assert_eq!(view.validate_pending(request),Err(ViewError::StaleFrame));
        assert_eq!(view.invoke_control(card(&old,2).token),Err(ViewError::StaleFrame));
        assert_eq!(view.render(AREA,96),Err(ViewError::StaleFrame));
        assert_eq!(view.update_snapshot(snapshot(3,Some(1))),Ok(false));
        assert_eq!(view.render(AREA,96),Err(ViewError::StaleFrame));
        let mut fresh=snapshot(3,Some(1));fresh.revision=2;
        assert_eq!(view.update_snapshot(fresh),Ok(true));
        let current=view.render(AREA,96).unwrap().stamp;
        assert_eq!(view.render(Rect::new(0,0,50,50),96),Err(ViewError::ViewportTooSmall));
        assert_eq!(view.key(current,Key::Enter),Err(ViewError::StaleFrame));
        assert_eq!(view.render(AREA,0),Err(ViewError::InvalidDpi));
        assert_eq!(view.key(current,Key::Escape),Ok(Outcome::Close));
    }
    #[test]
    fn disabled_and_gap_input_never_produces_action(){
        let mut view=OverviewView::new(snapshot(1,Some(1))).unwrap();
        let frame=view.render(AREA,96).unwrap().clone();
        assert_eq!(view.invoke_control(button(&frame,"Next").token),Err(ViewError::UnverifiedControl));
        let point=Point{x:frame.viewport.x,y:frame.viewport.y};
        view.pointer_down(frame.stamp,point).unwrap();
        assert_eq!(view.pointer_up(frame.stamp,point),Ok(Outcome::Unchanged));
        let request=match view.key(frame.stamp,Key::Enter).unwrap(){Outcome::RequestActivation(t)=>t,_=>panic!()};
        assert_eq!(view.key(frame.stamp,Key::Escape),Ok(Outcome::Close));
        assert_eq!(view.validate_pending(request),Err(ViewError::StaleFrame));
    }
    #[test]
    fn native_read_only_view_explicitly_disables_every_activation_path(){
        let mut view=OverviewView::new_read_only(snapshot(3,Some(1))).unwrap();
        let frame=view.render(AREA,96).unwrap().clone();
        assert!(frame.accessible_heading.contains("read-only"));
        assert!(frame.accessible_status.contains("Read-only"));
        assert!(!button(&frame,"Open").enabled);
        assert!(button(&frame,"Open").description.contains("unavailable"));
        assert_eq!(view.key(frame.stamp,Key::Enter),Ok(Outcome::Unchanged));
        assert_eq!(view.invoke_control(button(&frame,"Open").token),Err(ViewError::UnverifiedControl));
        assert_eq!(view.key(frame.stamp,Key::Right),Ok(Outcome::Redraw));
        let next=view.render(AREA,96).unwrap().clone();
        assert!(card(&next,2).selected&&!card(&next,2).active);
        assert_eq!(view.key(next.stamp,Key::Enter),Ok(Outcome::Unchanged));
        assert_eq!(view.key(next.stamp,Key::Escape),Ok(Outcome::Close));
    }

}
