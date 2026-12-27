// Direct2D owns one HWND render target on the UI thread; DirectWrite handles text.
// The DEFAULT target permits OS-selected acceleration and software fallback under RDP.
use crate::layout::{self,deactivate_button,fit_title,menu,status_slots,window_slot,workspace_slot,Box2,Hot,WorkspaceView};
use crate::{widget_panel_bridge::{Facts,PanelWidgetLayout,WidgetBridge},widget_renderer::{Tone,WidgetOrder}};
use hoek_config::{Config,PanelWidget};
use hoek_core::module_manifest::WidgetRenderer;
use std::{
    mem::zeroed,
    ptr::{null, null_mut},
};
use winapi::{
    shared::windef::HWND,
    um::{d2d1::*, dcommon::DWRITE_MEASURING_MODE_NATURAL, dwrite::*, unknwnbase::IUnknown},
    Interface,
};

// One owned COM reference, obtained from a successful factory call; never Send.
struct Com<T>(*mut T);
impl<T> Clone for Com<T> {
    fn clone(&self)->Self {
        unsafe {(*(self.0 as *mut IUnknown)).AddRef();}
        Self(self.0)
    }
}
impl<T> Drop for Com<T> {
    fn drop(&mut self) {
        unsafe {
            (*(self.0 as *mut IUnknown)).Release();
        }
    }
}
unsafe fn create<T>(f: impl FnOnce(*mut *mut T) -> i32) -> Result<Com<T>, i32> {
    let mut p = null_mut();
    let hr = f(&mut p);
    if hr < 0 {
        Err(hr)
    } else if p.is_null() {
        Err(0x80004003u32 as i32)
    } else {
        Ok(Com(p))
    }
}
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}
fn color(r: u8, g: u8, b: u8) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: r as f32 / 255.,
        g: g as f32 / 255.,
        b: b as f32 / 255.,
        a: 1.,
    }
}
fn mix(a: &D2D1_COLOR_F, b: &D2D1_COLOR_F, t: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: a.r + (b.r - a.r) * t,
        g: a.g + (b.g - a.g) * t,
        b: a.b + (b.b - a.b) * t,
        a: 1.,
    }
}
fn rect(b: Box2) -> D2D1_RECT_F {
    D2D1_RECT_F {
        left: b.left,
        top: b.top,
        right: b.right,
        bottom: b.bottom,
    }
}
struct Target {
    brush: Com<ID2D1SolidColorBrush>,
    target: Com<ID2D1HwndRenderTarget>,
    w: u32,
    h: u32,
}
/// Config chooses only presentation of the audited compiled widget set.
/// Validate again at the rendering boundary; if a future caller constructs
/// invalid public fields, suppress that optional strip rather than silently
/// enable omitted widgets, run anything, or alter the native controls.
fn configured_widget_order(cfg:&Config)->WidgetOrder{
    if cfg.panel.validate_widgets().is_err(){return WidgetOrder::empty();}
    let renderers:Vec<_>=cfg.panel.widgets.iter().map(|w|match w{
        PanelWidget::Workspaces=>WidgetRenderer::Workspaces,
        PanelWidget::ManagedCount=>WidgetRenderer::ManagedCount,
        PanelWidget::Controller=>WidgetRenderer::Health,
        PanelWidget::Battery=>WidgetRenderer::Battery,
        PanelWidget::Clock=>WidgetRenderer::Clock,
    }).collect();
    WidgetOrder::new(&renderers).unwrap_or_else(|_|WidgetOrder::empty())
}
pub struct Renderer {
    target: Option<Target>,
    format: Com<IDWriteTextFormat>,
    regular: Com<IDWriteTextFormat>,
    factory: Com<ID2D1Factory>,
    widgets: WidgetBridge,
}
impl Renderer {
    /// Each AppBar owns a target/brush, but shares the same STA factory and
    /// immutable DirectWrite text formats. No per-monitor GPU process.
    pub fn fork(&self)->Self {
        Self{target:None,format:self.format.clone(),regular:self.regular.clone(),factory:self.factory.clone(),widgets:WidgetBridge::new()}
    }
    pub fn new() -> Result<Self, i32> {
        unsafe {
            let factory = create::<ID2D1Factory>(|p| {
                D2D1CreateFactory(
                    D2D1_FACTORY_TYPE_SINGLE_THREADED,
                    &ID2D1Factory::uuidof(),
                    null(),
                    p.cast(),
                )
            })?;
            let write = create::<IDWriteFactory>(|p| {
                DWriteCreateFactory(
                    DWRITE_FACTORY_TYPE_SHARED,
                    &IDWriteFactory::uuidof(),
                    p.cast(),
                )
            })?;
            let format: Com<IDWriteTextFormat> = create(|p| {
                (*write.0).CreateTextFormat(
                    wide("Segoe UI").as_ptr(),
                    null_mut(),
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    13.,
                    wide("en-US").as_ptr(),
                    p,
                )
            })?;
            (*format.0).SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            (*format.0).SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
            (*format.0).SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
            let regular: Com<IDWriteTextFormat> = create(|p| {
                (*write.0).CreateTextFormat(
                    wide("Segoe UI").as_ptr(),
                    null_mut(),
                    DWRITE_FONT_WEIGHT_NORMAL,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    13.,
                    wide("en-US").as_ptr(),
                    p,
                )
            })?;
            (*regular.0).SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            (*regular.0).SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
            (*regular.0).SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
            Ok(Self {
                target: None,
                format,
                regular,
                factory,
                widgets:WidgetBridge::new(),
            })
        }
    }
    fn create_target(&self, hwnd: HWND, w: u32, h: u32, dpi: u32) -> Result<Target, i32> {
        unsafe {
            let mut props: D2D1_RENDER_TARGET_PROPERTIES = zeroed();
            props.dpiX = dpi as f32;
            props.dpiY = dpi as f32;
            let hwnd_props = D2D1_HWND_RENDER_TARGET_PROPERTIES {
                hwnd,
                pixelSize: D2D1_SIZE_U {
                    width: w,
                    height: h,
                },
                presentOptions: D2D1_PRESENT_OPTIONS_NONE,
            };
            let target: Com<ID2D1HwndRenderTarget> =
                create(|p| (*self.factory.0).CreateHwndRenderTarget(&props, &hwnd_props, p))?;
            let brush: Com<ID2D1SolidColorBrush> =
                create(|p| (*target.0).CreateSolidColorBrush(&color(255, 255, 255), null(), p))?;
            Ok(Target {
                brush,
                target,
                w,
                h,
            })
        }
    }
    pub fn forget_target(&mut self) {
        self.target = None;
    }
    pub fn paint(
        &mut self,
        hwnd: HWND,
        size: (u32, u32),
        dpi: u32,
        cfg: &Config,
        workspace: WorkspaceView,
        managed_count: Option<usize>,
        focused_title:Option<&str>,
        clock: &str,
        date: &str,
        battery: Option<&str>,
        widget_facts: Facts,
        hot: Hot,
    ) -> Result<(), i32> {
        unsafe {
            let (w, h) = size;
            if w == 0 || h == 0 {
                return Ok(());
            }
            // The future widget schema defines bottom placements only.
            // Top-edge panels keep their existing native rendering. For a
            // bottom panel use only disjoint free strips derived from the
            // same native Apps/Deactivate geometry. No external packs.
            let bottom_widgets=cfg.panel.edge==hoek_config::Edge::Bottom;
            let widget_order=bottom_widgets.then(||configured_widget_order(cfg));
            let widget_layout=widget_order.as_ref().and_then(|order|
                PanelWidgetLayout::new_with_order(w,h,dpi,workspace,focused_title.is_some(),order));
            let widget_frame=widget_layout.as_ref().zip(widget_order.as_ref())
                .and_then(|(layout,order)|self.widgets.plan_with_order(layout.areas,dpi,widget_facts,order));
            if self.target.is_none() {
                self.target = Some(self.create_target(hwnd, w, h, dpi)?);
            }
            let t = self.target.as_mut().expect("target initialized");
            let target = &*t.target.0;
            if (w, h) != (t.w, t.h) {
                let hr = target.Resize(&D2D1_SIZE_U {
                    width: w,
                    height: h,
                });
                if hr < 0 {
                    self.target = None;
                    return Err(hr);
                }
                t.w = w;
                t.h = h;
            }
            target.SetDpi(dpi as f32, dpi as f32);
            let width = w as f32 * 96. / dpi as f32;
            let height = h as f32 * 96. / dpi as f32;
            let b = &cfg.appearance;
            let bg = color(b.background.r, b.background.g, b.background.b);
            let fg = color(b.foreground.r, b.foreground.g, b.foreground.b);
            let accent = color(b.accent.r, b.accent.g, b.accent.b);
            let muted = color(b.muted.r, b.muted.g, b.muted.b);
            let ink = &*t.brush.0;
            let brush = t.brush.0 as *mut ID2D1Brush;
            let label = |s: &str, x1: f32, x2: f32, c: &D2D1_COLOR_F, strong: bool| {
                if x2 <= x1 {
                    return;
                }
                let chars: Vec<u16> = s.encode_utf16().collect();
                ink.SetColor(c);
                target.DrawText(
                    chars.as_ptr(),
                    chars.len() as u32,
                    if strong {
                        self.format.0
                    } else {
                        self.regular.0
                    },
                    &D2D1_RECT_F {
                        left: x1,
                        top: 0.,
                        right: x2,
                        bottom: height,
                    },
                    brush,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            };
            let surface = mix(&bg, &fg, 0.07);
            let hover_surface = mix(&bg, &fg, 0.12);
            let rule = mix(&bg, &fg, 0.18);
            let soft_rule = mix(&bg, &fg, 0.105);
            let fill = |box2: Box2, c: &D2D1_COLOR_F| {
                ink.SetColor(c);
                target.FillRectangle(&rect(box2), brush);
            };
            let tile = |box2: Box2, background: &D2D1_COLOR_F, border: &D2D1_COLOR_F| {
                let r = f32::from(b.radius_px).min(((box2.bottom - box2.top) / 2.).max(0.));
                ink.SetColor(background);
                if r == 0. {
                    target.FillRectangle(&rect(box2), brush);
                } else {
                    target.FillRoundedRectangle(
                        &D2D1_ROUNDED_RECT {
                            rect: rect(box2),
                            radiusX: r,
                            radiusY: r,
                        },
                        brush,
                    );
                }
                ink.SetColor(border);
                if r == 0. {
                    target.DrawRectangle(&rect(box2), brush, 1., null_mut());
                } else {
                    target.DrawRoundedRectangle(
                        &D2D1_ROUNDED_RECT {
                            rect: rect(box2),
                            radiusX: r,
                            radiusY: r,
                        },
                        brush,
                        1.,
                        null_mut(),
                    );
                }
            };
            let divider = |x: f32| {
                fill(
                    Box2 {
                        left: x,
                        right: x + 1.,
                        top: height * 0.25,
                        bottom: height * 0.75,
                    },
                    &soft_rule,
                );
            };
            target.BeginDraw();
            target.Clear(&bg);
            // Shell boundary is deliberately quiet; a single hairline separates bar and desktop.
            let line_y = if matches!(cfg.panel.edge, hoek_config::Edge::Top) {
                height - 1.
            } else {
                0.
            };
            fill(
                Box2 {
                    left: 0.,
                    top: line_y,
                    right: width,
                    bottom: line_y + 1.,
                },
                &rule,
            );
            let button = menu(width, height);
            let workspace_count=workspace.geometry_count();
            let ws_slot = workspace_slot(width, height,workspace_count);
            let mid = height / 2.;
            // Original Hoek mark: two angular strokes, drawn as native geometry.
            if button.left >= 36. {
                fill(
                    Box2 {
                        left: 12.,
                        top: mid - 7.,
                        right: 15.,
                        bottom: mid + 7.,
                    },
                    &accent,
                );
                fill(
                    Box2 {
                        left: 15.,
                        top: mid + 4.,
                        right: 25.,
                        bottom: mid + 7.,
                    },
                    &accent,
                );
                fill(
                    Box2 {
                        left: 22.,
                        top: mid - 7.,
                        right: 25.,
                        bottom: mid - 2.,
                    },
                    &accent,
                );
                if button.left >= 91. && ws_slot.map_or(true, |b| b.left >= 95.) {
                    label("HOEK", 30., 86., &fg, true);
                }
            }
            if let Some(slot)=ws_slot {
                divider(slot.left-5.);
                if let Some((active,count))=workspace.pills()
                    .filter(|(_,count)|slot.right-slot.left>=(*count as f32)*25.) {
                    // Natively enumerated Windows desktop order. No occupancy claim.
                    for i in 1..=count {
                        let left=slot.left+(i-1) as f32*25.;
                        let chip=Box2 {left:left+1.,right:left+23.,top:slot.top,bottom:slot.bottom};
                        if i==active {
                            tile(chip,&surface,&rule);
                            fill(Box2 {left:chip.left+1.,right:chip.right-1.,top:chip.bottom-2.,bottom:chip.bottom},&accent);
                        }
                        label(&format!("D{i}"),chip.left,chip.right,if i==active {&fg}else{&muted},i==active);
                    }
                } else if let Some(text)=workspace.compact() {
                    let available=matches!(workspace,WorkspaceView::Native{..});
                    tile(slot,&surface,&rule);
                    if available {
                        fill(Box2 {left:slot.left,top:slot.top+2.,right:slot.left+2.,bottom:slot.bottom-2.},&accent);
                    }
                    // Pending or unsupported is a neutral status, never a fake control.
                    label(&text,slot.left+3.,slot.right,if available{&fg}else{&muted},available);
                }
            }
            // Left launcher: neutral graphite rather than a saturated colored rectangle.
            tile(
                button,
                if hot == Hot::Apps {
                    &hover_surface
                } else {
                    &surface
                },
                if hot == Hot::Apps { &accent } else { &rule },
            );
            if button.right - button.left >= 72. {
                let gx = button.left + 18.;
                for dx in [0., 6.] {
                    for dy in [0., 6.] {
                        fill(
                            Box2 {
                                left: gx + dx,
                                top: mid - 5. + dy,
                                right: gx + dx + 4.,
                                bottom: mid - 1. + dy,
                            },
                            &accent,
                        );
                    }
                }
                label("Apps", button.left + 30., button.right - 5., &fg, true);
            } else {
                label("Apps", button.left, button.right, &fg, true);
            }
            if let Some(layout)=widget_layout.as_ref(){
                // Keep the existing host-only caption and date in their
                // reserved rectangles. Widget context contains neither
                // app title nor arbitrary manifest text.
                if let (Some(slot),Some(title))=(layout.caption,focused_title){
                    fill(Box2 {left:slot.left+3.,right:slot.left+6.,top:slot.top+5.,bottom:slot.bottom-5.},&accent);
                    let left=slot.left+12.;
                    label(&fit_title(title,slot.right-left),left,slot.right,&fg,true);
                }
                if let Some(slot)=layout.date{label(date,slot.left,slot.right,&muted,false);}
                if let Some(frame)=widget_frame.as_ref(){
                    // The plan uses physical pixels, D2D target uses the
                    // actual per-HWND DPI. Convert its text rectangle once.
                    // Preserve the user's already-resolved appearance:
                    // map trusted semantic tones to existing panel colors;
                    // never overwrite panel background or user palette.
                    let inv=96./dpi as f32;
                    for item in &frame.items{
                        let b=item.text_bounds;
                        let box_dip=D2D1_RECT_F{left:b.x as f32*inv,top:b.y as f32*inv,
                            right:(b.x+b.width) as f32*inv,bottom:(b.y+b.height) as f32*inv};
                        let c=match item.tone{Tone::Normal=>&fg,Tone::Muted=>&muted,Tone::Warning=>&accent};
                        ink.SetColor(c);
                        let chars:Vec<u16>=item.text.encode_utf16().collect();
                        target.DrawText(chars.as_ptr(),chars.len() as u32,self.regular.0,&box_dip,
                            brush,D2D1_DRAW_TEXT_OPTIONS_CLIP,DWRITE_MEASURING_MODE_NATURAL);
                    }
                }
                // Failed/too-small geometry or unavailable registry never
                // widens a slot or draws over the two native controls.
            }else if bottom_widgets{
                // Invalid optional module geometry: keep only separately
                // owned date/caption where the old safe layout allows them.
                // Do not re-enable disabled configurable status widgets.
                if let (Some(slot),Some(title))=(layout::window_slot_selected(width,height,None,false,false),focused_title){
                    let left=slot.left+12.;
                    fill(Box2{left:slot.left+3.,right:slot.left+6.,top:slot.top+5.,bottom:slot.bottom-5.},&accent);
                    label(&fit_title(title,slot.right-left),left,slot.right,&fg,true);
                }
                if let Some(slot)=layout::status_slots_selected(width,height,None,false,false)[1]{
                    label(date,slot.left,slot.right,&muted,false);
                }
            }else{
                // The center is read-only status: count and title are from the
                // Hoek-managed active workspace, never from an invented task list.
                if let Some(slot)=window_slot(width,height,workspace_count) {
                    if focused_title.is_some() || managed_count.is_some() {
                        let mut text_left=slot.left;
                        let mut text_right=slot.right;
                        if let Some(count)=managed_count {
                            if focused_title.is_none() {
                                label(&format!("{} managed",count),slot.left,slot.right,&muted,false);
                            } else if slot.right-slot.left>=235. {
                                let count_left=slot.right-98.;
                                label(&format!("{} managed",count),count_left,slot.right,&muted,false);
                                text_right=count_left-8.;
                            }
                        }
                        if let Some(title)=focused_title {
                            let marker=3.;
                            fill(Box2 {left:text_left+3.,right:text_left+3.+marker,top:slot.top+5.,bottom:slot.bottom-5.},&accent);
                            // Label's clipped rectangle cannot obscure adjacent hit targets.
                            text_left+=12.;
                            label(&fit_title(title,text_right-text_left),text_left,text_right,&fg,true);
                        }
                    }
                }
                let slots = status_slots(width, height,workspace_count);
                if let Some(slot) = slots[0] {
                    label(clock, slot.left, slot.right, &fg, true);
                }
                if let Some(slot) = slots[1] {
                    label(date, slot.left, slot.right, &muted, false);
                }
                if let (Some(slot), Some(bat)) = (slots[2], battery) {
                    label(bat, slot.left, slot.right, &muted, false);
                }

            }
            // Visible, but visually subordinate: no bright fill or warning icon.
            if let Some((deactivate, title)) = deactivate_button(width, height) {
                divider(deactivate.left - 5.);
                if hot == Hot::Deactivate {
                    tile(deactivate, &hover_surface, &rule);
                }
                label(
                    title,
                    deactivate.left,
                    deactivate.right,
                    if hot == Hot::Deactivate { &fg } else { &muted },
                    false,
                );
            }
            let hr = target.EndDraw(null_mut(), null_mut());
            if hr < 0 {
                self.target = None;
                return Err(hr);
            }
            Ok(())
        }
    }
}
