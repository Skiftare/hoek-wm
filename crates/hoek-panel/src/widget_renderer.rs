//! Future 3.x bounded in-process panel widget renderer, first data-only slice.
//! Source-only: no file decoder/registry loader, network, arbitrary commands,
//! DLLs, remote scripting, app titles, resource sampling or interaction.
//! The only registerable pack is compiled into this module and revalidated
//! against the externally trusted BuiltIn policy; no user manifest can set
//! its own origin or grant. Host passes typed read-only facts from its
//! already verified local panel adapter, not raw network/manifest data.
#![forbid(unsafe_code)]

use hoek_core::module_manifest::{
    validate,Capability,ColorBinding,ColorToken,ColorValue,DataSource,Label,ManifestError,
    Module,ModuleId,ModuleKind,Origin,Pack,PackId,Placement,Policy,ResolvedTheme,Rgb,
    SdkRange,Theme,ThemeStyle,Version,Widget,WidgetLayout,WidgetRenderer,
    SCHEMA,SDK_MAJOR,SDK_MINOR,
};

const MAX_WIDGETS:usize=5;
const MAX_DESKTOPS:u16=256;
const MAX_MANAGED:u32=16_384;
const MAX_AREA_PX:i32=32_767;
const PACK_ID:&str="hoek.panel";
const THEME_ID:&str="hoek.panel.graphite";
const VERSION:Version=Version{major:1,minor:0,patch:0};
const BUILTIN_GRANTS:&[Capability]=&[Capability::Render,Capability::DesktopSummary,
    Capability::LayoutSummary,Capability::HealthSummary,Capability::LocalClock,Capability::BatteryStatus];

const BG:Rgb=Rgb::new(27,27,29);
const FG:Rgb=Rgb::new(236,232,225);
const BORDER:Rgb=Rgb::new(71,69,70);
const ACCENT:Rgb=Rgb::new(198,155,100);
const MUTED:Rgb=Rgb::new(160,154,146);
const WARNING:Rgb=Rgb::new(226,181,101);
const ERROR:Rgb=Rgb::new(231,154,152);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WidgetError {
    Manifest(ManifestError),
    UntrustedManifest,
    UnsupportedBuiltin,
    InvalidContext,
    StaleContext,
    InstanceMismatch,
    InvalidGeometry,
    InvalidDpi,
    InvalidWidgetOrder,
}
impl From<ManifestError> for WidgetError{
    fn from(value:ManifestError)->Self{Self::Manifest(value)}
}

fn compiled_widget(suffix:&str,name:&str,renderer:WidgetRenderer,data:DataSource,
    cap:Capability,placement:Placement,order:i16,min:u16,max:u16)->Result<Module,WidgetError>{
    Ok(Module{id:ModuleId::new(&format!("{PACK_ID}.{suffix}"))?,display_name:Label::new(name)?,
        version:VERSION,capabilities:vec![Capability::Render,cap],depends_on:vec![],
        kind:ModuleKind::Widget(Widget{renderer,data,layout:WidgetLayout{placement,order,
            min_width_dp:min,max_width_dp:max,padding_dp:6,gap_dp:8},
            icon:None,style_theme:Some(ModuleId::new(THEME_ID)?),interaction:None})})
}
fn compiled_pack()->Result<Pack,WidgetError>{
    let theme=Module{id:ModuleId::new(THEME_ID)?,display_name:Label::new("Hoek graphite")?,
        version:VERSION,capabilities:vec![Capability::Render],depends_on:vec![],
        kind:ModuleKind::Theme(Theme{base:None,palette:[
            (ColorToken::PanelBackground,BG),(ColorToken::PanelForeground,FG),
            (ColorToken::Border,BORDER),(ColorToken::Accent,ACCENT),(ColorToken::Focus,FG),
            (ColorToken::Disabled,MUTED),(ColorToken::Warning,WARNING),(ColorToken::Error,ERROR),
        ].into_iter().map(|(token,c)|ColorBinding{token,value:ColorValue::Literal(c)}).collect(),
            style:ThemeStyle{radius_dp:0,border_dp:1,spacing_dp:8,opacity_percent:100,font_size_dp:13}})};
    use Capability as C;use DataSource as D;use Placement as P;use WidgetRenderer as W;
    Ok(Pack{schema:SCHEMA,sdk:SdkRange{major:SDK_MAJOR,min_minor:SDK_MINOR,max_minor:SDK_MINOR},
        id:PackId::new(PACK_ID)?,version:VERSION,icons:vec![],modules:vec![
            theme,
            compiled_widget("desktops","Native desktops",W::Workspaces,D::DesktopSummary,C::DesktopSummary,P::BottomLeft,10,72,132)?,
            compiled_widget("managed","Managed windows",W::ManagedCount,D::LayoutSummary,C::LayoutSummary,P::BottomCenter,10,72,128)?,
            compiled_widget("controller","Controller status",W::Health,D::HealthSummary,C::HealthSummary,P::BottomCenter,20,104,176)?,
            compiled_widget("battery","Battery",W::Battery,D::BatteryStatus,C::BatteryStatus,P::BottomRight,10,68,124)?,
            compiled_widget("clock","Local time",W::Clock,D::LocalClock,C::LocalClock,P::BottomRight,20,58,98)?,
        ]})
}

/// This private registry never consumes the output of an untrusted pack
/// decoder. Even a structurally valid owner-data-only manifest or a spoofed
/// BuiltIn name is not allowed in this first-slice implementation.
#[derive(Clone,Debug)]
struct Registered{
    id:ModuleId,
    name:Label,
    renderer:WidgetRenderer,
    layout:WidgetLayout,
    theme:ResolvedTheme,
}
#[derive(Clone,Debug)]
struct Registry{widgets:Vec<Registered>}
fn rank(p:Placement)->u8{match p{Placement::BottomLeft=>0,Placement::BottomCenter=>1,Placement::BottomRight=>2}}
impl Registry{
    fn init()->Result<Self,WidgetError>{Self::register_compiled(compiled_pack()?)}
    fn register_compiled(candidate:Pack)->Result<Self,WidgetError>{
        // Not a public origin flag: the only accepted bytes/values are the
        // exact audited compile-time manifest constructed above. Core schema
        // validation then checks dependency, capability and theme invariants.
        if candidate!=compiled_pack()?{return Err(WidgetError::UntrustedManifest);}
        let policy=Policy::new(Origin::BuiltIn,BUILTIN_GRANTS,vec![])?;
        let verified=validate(&candidate,&policy)?;
        let mut widgets=Vec::new();
        // Honor dependency initialization order, then sort visual placement
        // independently by (placement, order, stable module ID).
        for id in verified.ordered_modules(){
            let module=candidate.modules.iter().find(|m|&m.id==id).ok_or(WidgetError::UnsupportedBuiltin)?;
            match &module.kind{
                ModuleKind::Theme(_)=>{},
                ModuleKind::Widget(w)=>{
                    if w.icon.is_some()||w.interaction.is_some()
                        ||matches!(w.renderer,WidgetRenderer::Cpu|WidgetRenderer::Memory){
                        return Err(WidgetError::UnsupportedBuiltin);
                    }
                    let caps=verified.capabilities(id).ok_or(WidgetError::UnsupportedBuiltin)?;
                    if caps.len()!=2||!caps.contains(&Capability::Render)||
                        caps.iter().any(|c|!BUILTIN_GRANTS.contains(c)){
                        return Err(WidgetError::UnsupportedBuiltin);
                    }
                    let theme=w.style_theme.as_ref().and_then(|id|verified.theme(id))
                        .ok_or(WidgetError::UnsupportedBuiltin)?.clone();
                    widgets.push(Registered{id:id.clone(),name:module.display_name.clone(),
                        renderer:w.renderer,layout:w.layout,theme});
                }
                ModuleKind::Launcher(_)=>return Err(WidgetError::UnsupportedBuiltin),
            }
        }
        if widgets.len()!=MAX_WIDGETS{return Err(WidgetError::UnsupportedBuiltin);}
        widgets.sort_by(|a,b|(rank(a.layout.placement),a.layout.order,&a.id)
            .cmp(&(rank(b.layout.placement),b.layout.order,&b.id)));
        Ok(Self{widgets})
    }
}

/// Validated presentation preference over the existing *compiled* registry.
/// The manifest stays exact and trusted. This list can only hide or reorder
/// the five reviewed renderers inside their fixed placement group; no
/// external renderer, source, permission, interaction or theme can enter.
#[derive(Clone,Debug,Eq,PartialEq)]
pub struct WidgetOrder{renderers:Vec<WidgetRenderer>}
impl Default for WidgetOrder{
    fn default()->Self{Self{renderers:vec![WidgetRenderer::Workspaces,WidgetRenderer::ManagedCount,
        WidgetRenderer::Health,WidgetRenderer::Battery,WidgetRenderer::Clock]}}
}
fn renderer_group(r:WidgetRenderer)->Option<Placement>{
    match r{
        WidgetRenderer::Workspaces=>Some(Placement::BottomLeft),
        WidgetRenderer::ManagedCount|WidgetRenderer::Health=>Some(Placement::BottomCenter),
        WidgetRenderer::Battery|WidgetRenderer::Clock=>Some(Placement::BottomRight),
        WidgetRenderer::Cpu|WidgetRenderer::Memory=>None,
    }
}
impl WidgetOrder{
    pub fn new(renderers:&[WidgetRenderer])->Result<Self,WidgetError>{
        if renderers.len()>MAX_WIDGETS{return Err(WidgetError::InvalidWidgetOrder);}
        let mut order=Vec::with_capacity(renderers.len());
        let mut prev=None;
        for &r in renderers{
            let group=rank(renderer_group(r).ok_or(WidgetError::InvalidWidgetOrder)?);
            if order.contains(&r)||prev.is_some_and(|p|group<p){return Err(WidgetError::InvalidWidgetOrder);}
            order.push(r);prev=Some(group);
        }
        Ok(Self{renderers:order})
    }
    /// Explicitly hide all module widgets. Existing Apps/Deactivate/date and
    /// host-only focused caption are not represented by this preference.
    pub fn empty()->Self{Self{renderers:Vec::new()}}
    pub fn contains(&self,r:WidgetRenderer)->bool{self.renderers.contains(&r)}
    pub fn renderers(&self)->&[WidgetRenderer]{&self.renderers}
    pub fn has_group(&self,p:Placement)->bool{self.renderers.iter().any(|&r|renderer_group(r)==Some(p))}
    pub fn is_empty(&self)->bool{self.renderers.is_empty()}
}

/// The first slice deliberately has no external registry installation API.
/// Reject even a valid data-only pack; never alter an active built-in set or
/// interpret a manifest label as executable/UI markup.
pub fn reject_external_pack(_pack:&Pack)->Result<(),WidgetError>{
    Err(WidgetError::UntrustedManifest)
}

#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub struct DesktopSummary{pub active:u16,pub total:u16}
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub struct LocalTime{
    pub hour:u8,pub minute:u8,pub year:u16,pub month:u8,pub day:u8,
}
impl LocalTime{
    fn valid(self)->bool{
        if self.hour>23||self.minute>59||self.year==0||self.year>9999||!(1..=12).contains(&self.month){return false;}
        let leap=self.year%4==0&&(self.year%100!=0||self.year%400==0);
        let days=match self.month{2=>if leap{29}else{28},4|6|9|11=>30,_=>31};
        (1..=days).contains(&self.day)
    }
}
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub enum BatteryStatus{Absent,Unknown,Present{percent:u8,charging:Option<bool>}}
/// Existing verified controller availability/diagnostic only, not a health
/// claim inferred from a title, guessed process name or a live metric poll.
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub enum ControllerStatus{Connected,Degraded,Unavailable}
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub struct ManagerFacts{
    pub controller:ControllerStatus,
    pub desktops:Option<DesktopSummary>,
    pub managed_count:Option<u32>,
}
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub struct ReadOnlyContext{
    /// Locally generated panel session identity and monotonically increasing
    /// accepted snapshot revision, including disconnect/clock/power changes.
    /// No raw HWND, path, process name, title or arbitrary text field.
    pub host_epoch:u64,
    pub revision:u64,
    pub manager:ManagerFacts,
    pub local_time:Option<LocalTime>,
    pub battery:BatteryStatus,
}
impl ReadOnlyContext{
    fn valid(self)->bool{
        self.host_epoch!=0&&self.revision!=0
        && self.local_time.is_none_or(LocalTime::valid)
        && (match self.battery{BatteryStatus::Present{percent,..}=>percent<=100,_=>true})
        && self.manager.desktops.is_none_or(|d|d.total>0&&d.total<=MAX_DESKTOPS&&d.active>0&&d.active<=d.total)
        && self.manager.managed_count.is_none_or(|n|n<=MAX_MANAGED)
        && (self.manager.controller!=ControllerStatus::Unavailable
            ||self.manager.desktops.is_none()&&self.manager.managed_count.is_none())
    }
}

#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub struct Rect{pub x:i32,pub y:i32,pub width:i32,pub height:i32}
impl Rect{
    pub const fn new(x:i32,y:i32,width:i32,height:i32)->Self{Self{x,y,width,height}}
    fn right(self)->i64{i64::from(self.x)+i64::from(self.width)}
    fn bottom(self)->i64{i64::from(self.y)+i64::from(self.height)}
    fn valid(self)->bool{
        self.width>0&&self.height>0&&self.width<=MAX_AREA_PX&&self.height<=MAX_AREA_PX
        &&self.right()<=i64::from(i32::MAX)&&self.bottom()<=i64::from(i32::MAX)
    }
    pub fn contains(self,r:Rect)->bool{
        self.valid()&&r.valid()&&r.x>=self.x&&r.y>=self.y&&r.right()<=self.right()&&r.bottom()<=self.bottom()
    }
    fn overlaps(self,r:Rect)->bool{
        i64::from(self.x)<r.right()&&i64::from(r.x)<self.right()
        &&i64::from(self.y)<r.bottom()&&i64::from(r.y)<self.bottom()
    }
    fn inset(self,p:i32)->Option<Self>{
        let x=p.min((self.width-1)/2);let y=p.min((self.height-1)/2);
        let inner=Self::new(self.x.checked_add(x)?,self.y.checked_add(y)?,
            self.width.checked_sub(2*x)?,self.height.checked_sub(2*y)?);
        self.contains(inner).then_some(inner)
    }
}

/// Physical screen or local client rectangles from the owning panel.
/// Regions must already exclude reserved native Hoek controls (Apps,
/// Deactivate, any existing workspace/clock widgets), and be disjoint;
/// this renderer never borrows a region or expands an AppBar.
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub struct WidgetAreas{
    pub panel:Rect,
    pub left:Option<Rect>,
    pub center:Option<Rect>,
    pub right:Option<Rect>,
}
impl WidgetAreas{
    fn slots(self)->[Option<Rect>;3]{[self.left,self.center,self.right]}
    fn validate(self)->Result<(),WidgetError>{
        if !self.panel.valid(){return Err(WidgetError::InvalidGeometry);}
        let slots:Vec<_>=self.slots().into_iter().flatten().collect();
        for (i,&r) in slots.iter().enumerate(){
            if !self.panel.contains(r)||slots.iter().skip(i+1).any(|&other|r.overlaps(other)){
                return Err(WidgetError::InvalidGeometry);
            }
        }
        // Visual left-center-right order may omit groups but must not reverse.
        for pair in slots.windows(2){
            if pair[0].right()>i64::from(pair[1].x){return Err(WidgetError::InvalidGeometry);}
        }
        Ok(())
    }
}
fn dip(n:i32,dpi:u32)->i32{((i64::from(n)*i64::from(dpi)+48)/96) as i32}

#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub enum Tone{Normal,Muted,Warning}
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub enum Availability{Ready,NoContext,StaleContext,RegistryUnavailable}
#[derive(Clone,Debug,Eq,PartialEq)]
pub struct WidgetDraw{
    pub module_id:Option<ModuleId>, // None = compiled safe status fallback
    pub placement:Placement,
    pub bounds:Rect,
    pub text_bounds:Rect,
    pub text:String,
    pub accessible_name:String,
    pub tone:Tone,
    pub foreground:Rgb,
    pub background:Rgb,
    /// Physical font em size; native D2D adapter converts to DIP once for a
    /// DPI-aware target, or draws physical units on a 96 DPI render target.
    pub font_px:i32,
}
#[derive(Clone,Debug,Eq,PartialEq)]
pub struct WidgetFrame{
    pub panel:Rect,
    pub dpi:u32,
    pub availability:Availability,
    pub omitted_for_space:usize,
    /// Explicit unavailability/absence is not reported as a hidden process.
    pub absent_sources:usize,
    pub items:Vec<WidgetDraw>,
}
#[derive(Clone,Debug,Eq,PartialEq)]
pub struct PlanUpdate{
    pub changed:bool,
    pub frame:WidgetFrame,
}

struct Text{
    visible:String,
    spoken:String,
    tone:Tone,
}
impl Text{
    fn unavailable(label:&str,short:&str)->Self{Self{visible:short.into(),spoken:format!("{label} unavailable"),tone:Tone::Muted}}
    fn normal(visible:String,spoken:String)->Self{Self{visible,spoken,tone:Tone::Normal}}
}
fn text_for(w:&Registered,c:ReadOnlyContext)->Option<Text>{
    match w.renderer{
        WidgetRenderer::Workspaces=>Some(match c.manager.desktops{
            Some(d)=>Text::normal(format!("D {}/{}",d.active,d.total),format!("Native desktop {} of {}",d.active,d.total)),
            None=>Text::unavailable(w.name.as_str(),"Desktop —"),
        }),
        WidgetRenderer::ManagedCount=>Some(match c.manager.managed_count{
            Some(n)=>Text::normal(format!("Managed {n}"),format!("{n} managed windows on active desktop")),
            None=>Text::unavailable(w.name.as_str(),"Managed —"),
        }),
        WidgetRenderer::Health=>Some(match c.manager.controller{
            ControllerStatus::Connected=>Text::normal("Controller linked".into(),"Hoek controller connection verified".into()),
            ControllerStatus::Degraded=>Text{visible:"Controller degraded".into(),spoken:"Hoek controller reported degraded status".into(),tone:Tone::Warning},
            ControllerStatus::Unavailable=>Text::unavailable(w.name.as_str(),"Controller —"),
        }),
        WidgetRenderer::Clock=>Some(match c.local_time{
            Some(t)=>Text::normal(format!("{:02}:{:02}",t.hour,t.minute),
                format!("Local time {:02}:{:02}, {:04}-{:02}-{:02}",t.hour,t.minute,t.year,t.month,t.day)),
            None=>Text::unavailable(w.name.as_str(),"Time —"),
        }),
        WidgetRenderer::Battery=>match c.battery{
            BatteryStatus::Absent=>None, // desktop without verified battery: omit
            BatteryStatus::Unknown=>Some(Text::unavailable(w.name.as_str(),"BAT —")),
            BatteryStatus::Present{percent,charging}=>{
                let charge=match charging{Some(true)=>", charging",Some(false)=>", not charging",None=>""};
                // No fabricated time-to-empty estimate.
                Some(Text{visible:format!("BAT {percent}%"),spoken:format!("Battery {percent} percent{charge}"),
                    tone:if percent<=15&&charging!=Some(true){Tone::Warning}else{Tone::Normal}})
            }
        },
        WidgetRenderer::Cpu|WidgetRenderer::Memory=>None,
    }
}
fn priority(w:WidgetRenderer)->u8{
    match w{
        WidgetRenderer::Workspaces=>100,WidgetRenderer::Clock=>95,WidgetRenderer::Health=>80,
        WidgetRenderer::Battery=>50,WidgetRenderer::ManagedCount=>40,
        WidgetRenderer::Cpu|WidgetRenderer::Memory=>0,
    }
}
struct Candidate<'a>{
    reg:&'a Registered,text:Text,width:i32,max:i32,gap:i32,pad:i32,font:i32,
}
fn occupied(items:&[Candidate<'_>])->i32{
    let widths:i32=items.iter().map(|w|w.width).sum();
    let gaps:i32=items.windows(2).map(|p|p[0].gap.max(p[1].gap)).sum();
    widths+gaps
}
fn fg(theme:&ResolvedTheme,tone:Tone)->Rgb{
    theme.color(match tone{Tone::Normal=>ColorToken::PanelForeground,
        Tone::Muted=>ColorToken::Disabled,Tone::Warning=>ColorToken::Warning})
}
fn render_slot(area:Rect,placement:Placement,dpi:u32,mut items:Vec<Candidate<'_>>)
    ->(Vec<WidgetDraw>,usize)
{
    let original=items.len();
    items.retain(|c|area.height>=c.font+2*c.pad);
    // Drop lowest-priority items until minimum widths plus gaps fit;
    // ties are resolved by already stable order, not manifest insertion.
    while occupied(&items)>area.width{
        let Some((index,_))=items.iter().enumerate().min_by_key(|(i,c)|(priority(c.reg.renderer),*i))else{break;};
        items.remove(index);
    }
    let mut remaining=area.width-occupied(&items);
    // Give useful extra width to the most important items first, bounded by
    // declared maximums. The actual text renderer still clips/ellipsizes.
    let mut indices:Vec<_>=(0..items.len()).collect();
    indices.sort_by_key(|&i|(std::cmp::Reverse(priority(items[i].reg.renderer)),i));
    for i in indices{
        let extra=remaining.min(items[i].max-items[i].width);
        items[i].width+=extra;remaining-=extra;
    }
    let used=occupied(&items);
    let offset=match placement{Placement::BottomLeft=>0,Placement::BottomCenter=>(area.width-used)/2,
        Placement::BottomRight=>area.width-used};
    let mut x=i64::from(area.x)+i64::from(offset);
    let mut draws=Vec::with_capacity(items.len());
    let mut last_gap=None;
    for item in items{
        if let Some(gap)=last_gap{x+=i64::from(item.gap.max(gap));}
        let rect=Rect::new(x as i32,area.y,item.width,area.height);
        let Some(text_bounds)=rect.inset(item.pad).filter(|r|area.contains(*r))else{continue;};
        if !area.contains(rect){continue;}
        draws.push(WidgetDraw{module_id:Some(item.reg.id.clone()),placement,bounds:rect,text_bounds,
            text:item.text.visible,accessible_name:item.text.spoken,tone:item.text.tone,
            foreground:fg(&item.reg.theme,item.text.tone),
            background:item.reg.theme.color(ColorToken::PanelBackground),font_px:item.font});
        x+=i64::from(item.width);last_gap=Some(item.gap);
    }
    let omitted=original-draws.len();
    (draws,omitted)
}

fn fallback(areas:WidgetAreas,dpi:u32,status:Availability)->Option<WidgetDraw>{
    // Do not occupy outside the host-provided free areas or cover Deactivate.
    // Prefer right strip, then center, then left. On tiny areas omit safely.
    let preferred=[(Placement::BottomRight,areas.right),(Placement::BottomCenter,areas.center),(Placement::BottomLeft,areas.left)];
    let font=dip(13,dpi).max(1);let pad=dip(4,dpi);
    let (placement,area)=preferred.into_iter().find_map(|(p,r)|r.filter(|r|
        r.width>=dip(82,dpi)&&r.height>=font+2*pad).map(|r|(p,r)))?;
    let width=area.width.min(dip(186,dpi));
    let offset=match placement{Placement::BottomRight=>area.width-width,Placement::BottomCenter=>(area.width-width)/2,
        Placement::BottomLeft=>0};
    let bounds=Rect::new(area.x.checked_add(offset)?,area.y,width,area.height);
    let text_bounds=bounds.inset(pad)?;
    let (visible,spoken)=match status{
        Availability::NoContext=>("Status unavailable","Hoek widget status not yet available"),
        Availability::StaleContext=>("Status stale","Hoek widget context stale or rejected; previous facts hidden"),
        Availability::RegistryUnavailable=>("Widgets unavailable","Built-in widget manifest could not be verified"),
        Availability::Ready=>return None,
    };
    Some(WidgetDraw{module_id:None,placement,bounds,text_bounds,text:visible.into(),accessible_name:spoken.into(),
        tone:Tone::Muted,foreground:MUTED,background:BG,font_px:font})
}

pub struct WidgetEngine{
    registry:Option<Registry>,
    host_epoch:u64,
    last_good:Option<ReadOnlyContext>,
    last_revision:u64,
    current:Option<ReadOnlyContext>,
    stale:bool,
    last_frame:Option<WidgetFrame>,
}
impl WidgetEngine{
    pub fn new(host_epoch:u64)->Result<Self,WidgetError>{
        if host_epoch==0{return Err(WidgetError::InvalidContext);}
        // A broken compiled registry is handled as text-only safe fallback,
        // never as permission to run arbitrary/unvalidated modules.
        Ok(Self{registry:Registry::init().ok(),host_epoch,last_good:None,last_revision:0,
            current:None,stale:false,last_frame:None})
    }
    pub fn availability(&self)->Availability{
        if self.registry.is_none(){Availability::RegistryUnavailable}
        else if self.stale{Availability::StaleContext}
        else if self.current.is_none(){Availability::NoContext}
        else{Availability::Ready}
    }
    fn revoke(&mut self){
        self.current=None;self.last_good=None;self.last_frame=None;self.stale=true;
        // Keep only the monotonic revision high-water mark, not stale
        // displayed facts. Host plans/redraws the strip immediately.
    }
    /// Explicit stale/source disconnect when an update cannot be verified.
    /// If only the controller disconnects but local time/battery are valid,
    /// prefer a new trusted context with Unavailable controller and no
    /// manager facts, retaining those independently observed local values.
    pub fn mark_stale(&mut self){self.revoke();}
    pub fn update_context(&mut self,c:ReadOnlyContext)->Result<bool,WidgetError>{
        if c.host_epoch!=self.host_epoch{self.revoke();return Err(WidgetError::InstanceMismatch);}
        if !c.valid(){self.revoke();return Err(WidgetError::InvalidContext);}
        if c.revision<self.last_revision||
            (c.revision==self.last_revision&&(self.stale||self.last_good!=Some(c))){
            self.revoke();return Err(WidgetError::StaleContext);
        }
        if self.last_good==Some(c){return Ok(false);}
        let changed=self.current!=Some(c);
        self.last_revision=c.revision;self.last_good=Some(c);self.current=Some(c);self.stale=false;
        Ok(changed)
    }
    /// One pure layout/draw plan. No timer or collection side effects; host
    /// calls on its existing trusted local status, DPI or geometry changes.
    /// Invalid geometry revokes cached plan; caller must clear the old strip.
    pub fn plan(&mut self,areas:WidgetAreas,dpi:u32)->Result<PlanUpdate,WidgetError>{
        self.plan_with_order(areas,dpi,&WidgetOrder::default())
    }
    /// Order is a validated host preference, never a caller-supplied pack
    /// or entitlement. Only enabled compiled widgets participate in fit or
    /// unavailable counts. Empty order suppresses dynamic and fallback
    /// labels; existing native controls are outside this renderer.
    pub fn plan_with_order(&mut self,areas:WidgetAreas,dpi:u32,order:&WidgetOrder)->Result<PlanUpdate,WidgetError>{
        if !(48..=768).contains(&dpi){self.last_frame=None;return Err(WidgetError::InvalidDpi);}
        if let Err(e)=areas.validate(){self.last_frame=None;return Err(e);}
        let availability=self.availability();
        let mut frame=WidgetFrame{panel:areas.panel,dpi,availability,omitted_for_space:0,
            absent_sources:0,items:vec![]};
        if let (Availability::Ready,Some(registry),Some(c))=(availability,self.registry.as_ref(),self.current){
            for (placement,slot) in [(Placement::BottomLeft,areas.left),
                (Placement::BottomCenter,areas.center),(Placement::BottomRight,areas.right)]{
                let mut candidates=Vec::new();
                for renderer in order.renderers().iter().filter(|&&r|renderer_group(r)==Some(placement)){
                    // Registry was independently validated from exact
                    // compiled pack. Preference can only select a known
                    // renderer; if absent fail closed, not synthesize one.
                    let Some(reg)=registry.widgets.iter().find(|w|w.renderer==*renderer&&w.layout.placement==placement)else{
                        self.last_frame=None;return Err(WidgetError::UnsupportedBuiltin);
                    };
                    let Some(text)=text_for(reg,c) else{frame.absent_sources+=1;continue;};
                    candidates.push(Candidate{reg,text,width:dip(i32::from(reg.layout.min_width_dp),dpi),
                        max:dip(i32::from(reg.layout.max_width_dp),dpi),gap:dip(i32::from(reg.layout.gap_dp),dpi),
                        pad:dip(i32::from(reg.layout.padding_dp),dpi),font:dip(i32::from(reg.theme.style.font_size_dp),dpi).max(1)});
                }
                if let Some(area)=slot{
                    let (items,omitted)=render_slot(area,placement,dpi,candidates);
                    frame.items.extend(items);frame.omitted_for_space+=omitted;
                }else{frame.omitted_for_space+=candidates.len();}
            }
        }else if !order.is_empty(){
            let allowed=WidgetAreas{
                panel:areas.panel,
                left:areas.left.filter(|_|order.has_group(Placement::BottomLeft)),
                center:areas.center.filter(|_|order.has_group(Placement::BottomCenter)),
                right:areas.right.filter(|_|order.has_group(Placement::BottomRight)),
            };
            if let Some(item)=fallback(allowed,dpi,availability){frame.items.push(item);}
        }
        debug_assert!(frame.items.len()<=MAX_WIDGETS);
        let changed=self.last_frame.as_ref()!=Some(&frame);
        self.last_frame=Some(frame.clone());
        Ok(PlanUpdate{changed,frame})
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    fn context(revision:u64)->ReadOnlyContext{
        ReadOnlyContext{host_epoch:7,revision,manager:ManagerFacts{controller:ControllerStatus::Connected,
            desktops:Some(DesktopSummary{active:12,total:19}),managed_count:Some(6)},
            local_time:Some(LocalTime{hour:18,minute:40,year:2028,month:2,day:29}),
            battery:BatteryStatus::Present{percent:14,charging:Some(false)}}
    }
    fn areas()->WidgetAreas{
        WidgetAreas{panel:Rect::new(-1200,100,1200,38),
            left:Some(Rect::new(-1140,100,160,38)),
            center:Some(Rect::new(-920,100,420,38)),
            right:Some(Rect::new(-420,100,340,38))}
    }
    fn item<'a>(frame:&'a WidgetFrame,suffix:&str)->&'a WidgetDraw{
        frame.items.iter().find(|i|i.module_id.as_ref().is_some_and(|id|id.as_str().ends_with(suffix))).unwrap()
    }
    fn assert_frame(frame:&WidgetFrame,areas:WidgetAreas){
        assert!(frame.items.len()<=MAX_WIDGETS);
        for (i,w) in frame.items.iter().enumerate(){
            let slot=areas.slots()[rank(w.placement) as usize].unwrap();
            assert!(slot.contains(w.bounds)&&w.bounds.contains(w.text_bounds));
            assert!(w.font_px>0);
            assert!(!w.accessible_name.is_empty());
            assert!(w.text.len()<=128&&w.accessible_name.len()<=128);
            for b in frame.items.iter().skip(i+1){assert!(!w.bounds.overlaps(b.bounds));}
        }
    }
    #[test]
    fn exact_builtin_schema_registration_and_visual_order(){
        let r=Registry::init().unwrap();
        assert_eq!(r.widgets.len(),MAX_WIDGETS);
        assert_eq!(r.widgets.iter().map(|w|w.id.as_str()).collect::<Vec<_>>(),[
            "hoek.panel.desktops","hoek.panel.managed","hoek.panel.controller","hoek.panel.battery","hoek.panel.clock"]);
        for reg in &r.widgets{
            assert_eq!(reg.theme.style.radius_dp,0);
            assert_eq!(reg.theme.color(ColorToken::PanelForeground),FG);
            assert_eq!(reg.theme.color(ColorToken::Accent),ACCENT);
            assert!(!matches!(reg.renderer,WidgetRenderer::Cpu|WidgetRenderer::Memory));
        }
    }
    #[test]
    fn even_valid_external_and_spoofed_builtins_rejected(){
        let external=Pack{schema:SCHEMA,sdk:SdkRange{major:SDK_MAJOR,min_minor:SDK_MINOR,max_minor:SDK_MINOR},
            id:PackId::new("owner.widgets").unwrap(),version:VERSION,icons:vec![],modules:vec![
                Module{id:ModuleId::new("owner.widgets.clock").unwrap(),display_name:Label::new("Local clock").unwrap(),
                    version:VERSION,capabilities:vec![Capability::Render,Capability::LocalClock],depends_on:vec![],
                    kind:ModuleKind::Widget(Widget{renderer:WidgetRenderer::Clock,data:DataSource::LocalClock,
                        layout:WidgetLayout{placement:Placement::BottomRight,order:1,min_width_dp:60,max_width_dp:120,padding_dp:4,gap_dp:4},
                        icon:None,style_theme:None,interaction:None})},
            ]};
        let policy=Policy::new(Origin::OwnerDataOnly,&[Capability::Render,Capability::LocalClock],vec![]).unwrap();
        assert!(validate(&external,&policy).is_ok());
        assert_eq!(reject_external_pack(&external),Err(WidgetError::UntrustedManifest));
        assert_eq!(Registry::register_compiled(external).unwrap_err(),WidgetError::UntrustedManifest);
        let mut spoof=compiled_pack().unwrap();spoof.modules[1].display_name=Label::new("Different label").unwrap();
        assert_eq!(Registry::register_compiled(spoof).unwrap_err(),WidgetError::UntrustedManifest);
        assert_eq!(reject_external_pack(&compiled_pack().unwrap()),Err(WidgetError::UntrustedManifest));
        assert!(Registry::init().is_ok());
    }
    #[test]
    fn actual_bounded_readonly_labels_no_fabricated_slots_or_status(){
        let mut engine=WidgetEngine::new(7).unwrap();assert_eq!(engine.update_context(context(1)),Ok(true));
        let p=engine.plan(areas(),96).unwrap();
        assert!(p.changed);assert_eq!(p.frame.availability,Availability::Ready);
        assert_eq!(p.frame.items.len(),5);
        assert_eq!(item(&p.frame,"desktops").text,"D 12/19");
        assert_eq!(item(&p.frame,"managed").text,"Managed 6");
        assert_eq!(item(&p.frame,"controller").text,"Controller linked");
        assert_eq!(item(&p.frame,"battery").text,"BAT 14%");
        assert_eq!(item(&p.frame,"battery").tone,Tone::Warning);
        assert_eq!(item(&p.frame,"clock").text,"18:40");
        assert!(item(&p.frame,"clock").accessible_name.contains("2028-02-29"));
        assert_frame(&p.frame,areas());
    }
    #[test]
    fn controller_disconnect_can_keep_independent_local_facts(){
        let mut e=WidgetEngine::new(7).unwrap();e.update_context(context(1)).unwrap();e.plan(areas(),96).unwrap();
        let mut next=context(2);next.manager=ManagerFacts{controller:ControllerStatus::Unavailable,desktops:None,managed_count:None};
        next.battery=BatteryStatus::Absent;
        e.update_context(next).unwrap();
        let p=e.plan(areas(),96).unwrap();
        assert!(p.changed);assert_eq!(p.frame.items.len(),4);assert_eq!(p.frame.absent_sources,1);
        assert_eq!(item(&p.frame,"desktops").text,"Desktop —");
        assert_eq!(item(&p.frame,"managed").text,"Managed —");
        assert_eq!(item(&p.frame,"controller").text,"Controller —");
        assert_eq!(item(&p.frame,"clock").text,"18:40");
        assert!(!p.frame.items.iter().any(|i|i.text=="D 12/19"||i.text=="Managed 6"||i.text=="BAT 14%"));
    }
    #[test]
    fn stale_rejection_discards_old_dynamic_facts_until_new_revision(){
        let mut e=WidgetEngine::new(7).unwrap();e.update_context(context(5)).unwrap();e.plan(areas(),96).unwrap();
        assert_eq!(e.update_context(context(4)),Err(WidgetError::StaleContext));
        assert_eq!(e.availability(),Availability::StaleContext);
        assert!(e.last_good.is_none()&&e.current.is_none()&&e.last_frame.is_none());
        let p=e.plan(areas(),96).unwrap();
        assert!(p.changed);assert_eq!(p.frame.items.len(),1);assert_eq!(p.frame.items[0].text,"Status stale");
        assert!(p.frame.items[0].module_id.is_none());
        assert_eq!(e.update_context(context(5)),Err(WidgetError::StaleContext));
        let mut wrong=context(100);wrong.host_epoch=8;
        assert_eq!(e.update_context(wrong),Err(WidgetError::InstanceMismatch));
        assert_eq!(e.update_context(context(6)),Ok(true));
        assert_eq!(e.plan(areas(),96).unwrap().frame.availability,Availability::Ready);
    }
    #[test]
    fn invalid_typed_values_never_partially_render(){
        let mut e=WidgetEngine::new(7).unwrap();
        let mut bad=context(1);bad.battery=BatteryStatus::Present{percent:101,charging:None};
        assert_eq!(e.update_context(bad),Err(WidgetError::InvalidContext));
        bad=context(1);bad.local_time=Some(LocalTime{year:2027,month:2,day:29,hour:18,minute:40});
        assert_eq!(e.update_context(bad),Err(WidgetError::InvalidContext));
        bad=context(1);bad.manager.controller=ControllerStatus::Unavailable;
        assert_eq!(e.update_context(bad),Err(WidgetError::InvalidContext));
        bad=context(1);bad.manager.desktops=Some(DesktopSummary{active:260,total:260});
        assert_eq!(e.update_context(bad),Err(WidgetError::InvalidContext));
        assert!(e.plan(areas(),96).unwrap().frame.items.iter().all(|i|i.module_id.is_none()));
        e.update_context(context(1)).unwrap();
        let mut same=context(1);same.manager.managed_count=Some(7);
        assert_eq!(e.update_context(same),Err(WidgetError::StaleContext));
    }
    #[test]
    fn identical_content_no_redraw_even_if_local_revision_advances(){
        let mut e=WidgetEngine::new(7).unwrap();
        e.update_context(context(1)).unwrap();assert!(e.plan(areas(),96).unwrap().changed);
        assert_eq!(e.update_context(context(1)),Ok(false));assert!(!e.plan(areas(),96).unwrap().changed);
        assert_eq!(e.update_context(context(2)),Ok(true));assert!(!e.plan(areas(),96).unwrap().changed);
        let mut changed=context(3);changed.local_time.as_mut().unwrap().minute=41;
        e.update_context(changed).unwrap();assert!(e.plan(areas(),96).unwrap().changed);
    }
    #[test]
    fn signed_geometry_dpi_and_non_overlap(){
        let mut e=WidgetEngine::new(7).unwrap();e.update_context(context(1)).unwrap();
        for dpi in [96,144,192]{
            let scale=|n:i32|dip(n,dpi);
            let area=WidgetAreas{panel:Rect::new(-scale(1200),-100,scale(1200),scale(38)),
                left:Some(Rect::new(-scale(1140),-100,scale(160),scale(38))),
                center:Some(Rect::new(-scale(920),-100,scale(420),scale(38))),
                right:Some(Rect::new(-scale(420),-100,scale(340),scale(38)))};
            let p=e.plan(area,dpi).unwrap();assert_eq!(p.frame.items.len(),5);assert_frame(&p.frame,area);
            assert_eq!(item(&p.frame,"clock").font_px,dip(13,dpi));
            assert_eq!(item(&p.frame,"clock").bounds.right(),area.right.unwrap().right());
        }
    }
    #[test]
    fn narrow_slots_drop_lower_priority_not_deactivate_or_other_controls(){
        let mut e=WidgetEngine::new(7).unwrap();e.update_context(context(1)).unwrap();
        let a=WidgetAreas{panel:Rect::new(0,0,500,38),left:Some(Rect::new(60,0,80,38)),
            center:Some(Rect::new(180,0,112,38)),right:Some(Rect::new(320,0,80,38))};
        let p=e.plan(a,96).unwrap();
        assert_eq!(p.frame.omitted_for_space,2);
        assert_eq!(p.frame.items.len(),3);
        assert_eq!(item(&p.frame,"clock").text,"18:40");
        assert_eq!(item(&p.frame,"controller").text,"Controller linked");
        assert!(!p.frame.items.iter().any(|i|i.text.starts_with("BAT")||i.text.starts_with("Managed")));
        assert_frame(&p.frame,a);
    }
    #[test]
    fn no_room_or_invalid_regions_never_expand_beyond_slots(){
        let mut e=WidgetEngine::new(7).unwrap();e.update_context(context(1)).unwrap();
        let a=WidgetAreas{panel:Rect::new(0,0,100,10),left:Some(Rect::new(0,0,30,10)),center:None,
            right:Some(Rect::new(60,0,40,10))};
        assert!(e.plan(a,96).unwrap().frame.items.is_empty());
        let mut bad=areas();bad.center=bad.left;
        assert_eq!(e.plan(bad,96),Err(WidgetError::InvalidGeometry));
        assert!(e.last_frame.is_none());
        assert!(e.plan(areas(),96).unwrap().changed);
        bad=areas();bad.right=Some(Rect::new(i32::MAX-5,0,20,20));
        assert_eq!(e.plan(bad,96),Err(WidgetError::InvalidGeometry));
        assert_eq!(e.plan(areas(),0),Err(WidgetError::InvalidDpi));
    }
    #[test]
    fn safe_static_fallback_and_unknown_data_observable(){
        let mut e=WidgetEngine::new(7).unwrap();
        let p=e.plan(areas(),96).unwrap();assert_eq!(p.frame.availability,Availability::NoContext);
        assert_eq!(p.frame.items[0].text,"Status unavailable");
        e.registry=None;
        e.update_context(context(1)).unwrap();
        let p=e.plan(areas(),96).unwrap();assert_eq!(p.frame.availability,Availability::RegistryUnavailable);
        assert_eq!(p.frame.items.len(),1);assert_eq!(p.frame.items[0].text,"Widgets unavailable");
        assert!(p.frame.items[0].module_id.is_none());
        let tiny=WidgetAreas{panel:Rect::new(0,0,20,10),right:Some(Rect::new(0,0,20,10)),left:None,center:None};
        assert!(e.plan(tiny,96).unwrap().frame.items.is_empty());
    }
    #[test]
    fn bounded_fixed_group_order_rejects_duplicate_unsupported_and_cross_group(){
        use WidgetRenderer::*;
        assert_eq!(WidgetOrder::default().renderers(),&[Workspaces,ManagedCount,Health,Battery,Clock]);
        assert_eq!(WidgetOrder::new(&[Workspaces,Health,ManagedCount,Clock,Battery]).unwrap().renderers(),
            &[Workspaces,Health,ManagedCount,Clock,Battery]);
        for bad in [&[Clock,Workspaces][..],&[Clock,Clock],&[Cpu],&[Memory],
            &[Workspaces,Health,ManagedCount,Battery,Clock,Clock]]{
            assert_eq!(WidgetOrder::new(bad),Err(WidgetError::InvalidWidgetOrder));
        }
        assert!(WidgetOrder::new(&[]).unwrap().is_empty());
    }
    #[test]
    fn explicit_order_filters_and_reorders_only_known_visual_groups(){
        use WidgetRenderer::*;
        let mut e=WidgetEngine::new(7).unwrap();e.update_context(context(1)).unwrap();
        let order=WidgetOrder::new(&[Health,ManagedCount,Clock,Battery]).unwrap();
        let p=e.plan_with_order(areas(),96,&order).unwrap();
        let ids=p.frame.items.iter().map(|w|w.module_id.as_ref().unwrap().as_str()).collect::<Vec<_>>();
        assert_eq!(ids,["hoek.panel.controller","hoek.panel.managed","hoek.panel.clock","hoek.panel.battery"]);
        assert_eq!(p.frame.items.len(),4);assert_eq!(p.frame.omitted_for_space,0);
        assert!(p.frame.items.iter().all(|w|w.placement!=Placement::BottomLeft));
        assert!(item(&p.frame,"controller").bounds.x<item(&p.frame,"managed").bounds.x);
        assert!(item(&p.frame,"clock").bounds.x<item(&p.frame,"battery").bounds.x);
        assert_frame(&p.frame,areas());
        assert!(!e.plan_with_order(areas(),96,&order).unwrap().changed);
        let empty=e.plan_with_order(areas(),96,&WidgetOrder::empty()).unwrap();
        assert!(empty.changed&&empty.frame.items.is_empty()&&empty.frame.omitted_for_space==0);
    }
    #[test]
    fn disabled_groups_never_receive_stale_fallback_or_absent_source_count(){
        use WidgetRenderer::*;
        let mut e=WidgetEngine::new(7).unwrap();
        let order=WidgetOrder::new(&[Workspaces]).unwrap();
        let f=e.plan_with_order(areas(),96,&order).unwrap().frame;
        assert_eq!(f.items.len(),1);assert_eq!(f.items[0].placement,Placement::BottomLeft);
        assert!(f.items[0].module_id.is_none());
        e.mark_stale();
        assert!(e.plan_with_order(areas(),96,&WidgetOrder::empty()).unwrap().frame.items.is_empty());
        let mut c=context(1);c.battery=BatteryStatus::Absent;e.update_context(c).unwrap();
        let f=e.plan_with_order(areas(),96,&order).unwrap().frame;
        assert_eq!(f.absent_sources,0);assert_eq!(f.items.len(),1);
    }

}
