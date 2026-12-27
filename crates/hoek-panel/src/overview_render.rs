//! Future overview-specific D2D renderer. All inputs are geometric draw
//! primitives already produced by overview_view. No images, screenshots,
//! HWND thumbnails, private titles, or background processing.
use crate::overview_view::{Align, Draw, FontRole, Rgb};
use hoek_core::overview_model::Rect;
use std::{mem::zeroed, ptr::{null, null_mut}};
use winapi::{
    shared::windef::HWND,
    um::{d2d1::*, dcommon::DWRITE_MEASURING_MODE_NATURAL, dwrite::*, unknwnbase::IUnknown},
    Interface,
};

const RECREATE_TARGET:u32=0x8899_000C;
struct Com<T>(*mut T);
impl<T> Drop for Com<T>{
    fn drop(&mut self){unsafe{(*(self.0 as *mut IUnknown)).Release();}}
}
unsafe fn create<T>(f:impl FnOnce(*mut *mut T)->i32)->Result<Com<T>,i32>{
    let mut p=null_mut();let hr=f(&mut p);
    if hr<0{Err(hr)}else if p.is_null(){Err(0x80004003u32 as i32)}else{Ok(Com(p))}
}
fn wide(s:&str)->Vec<u16>{s.encode_utf16().chain(Some(0)).collect()}
fn check(hr:i32)->Result<(),i32>{if hr<0{Err(hr)}else{Ok(())}}
fn color(c:Rgb)->D2D1_COLOR_F{
    D2D1_COLOR_F{r:f32::from(c.0)/255.,g:f32::from(c.1)/255.,b:f32::from(c.2)/255.,a:1.}
}
fn rect(r:Rect)->D2D1_RECT_F{
    D2D1_RECT_F{left:r.x as f32,top:r.y as f32,
        right:(i64::from(r.x)+i64::from(r.width)) as f32,
        bottom:(i64::from(r.y)+i64::from(r.height)) as f32}
}
struct Target {
    brush:Com<ID2D1SolidColorBrush>,
    target:Com<ID2D1HwndRenderTarget>,
    size:(u32,u32),
}
struct Format {
    role:FontRole,
    align:Align,
    format:Com<IDWriteTextFormat>,
}

/// Owned by the hub's one STA UI thread. DEFAULT target leaves GPU adapter
/// and fallback choice to Windows, not a forced discrete graphics process.
pub(crate) struct OverviewRenderer {
    target:Option<Target>,
    formats:Vec<Format>,
    format_dpi:Option<u32>,
    write:Com<IDWriteFactory>,
    factory:Com<ID2D1Factory>,
}
impl OverviewRenderer{
    pub(crate) unsafe fn new()->Result<Self,i32>{
        let factory=create::<ID2D1Factory>(|p|D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED,
            &ID2D1Factory::uuidof(),null(),p.cast()))?;
        let write=create::<IDWriteFactory>(|p|DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED,
            &IDWriteFactory::uuidof(),p.cast()))?;
        Ok(Self{target:None,formats:Vec::new(),format_dpi:None,write,factory})
    }
    unsafe fn create_target(&self,hwnd:HWND,size:(u32,u32))->Result<Target,i32>{
        let mut props:D2D1_RENDER_TARGET_PROPERTIES=zeroed();
        // overview_view already emits *physical* pixels and font em sizes.
        // Set the D2D target to 96 DPI deliberately: 1 D2D unit = 1 pixel.
        props.dpiX=96.;props.dpiY=96.;
        let hwnd_props=D2D1_HWND_RENDER_TARGET_PROPERTIES{hwnd,
            pixelSize:D2D1_SIZE_U{width:size.0,height:size.1},presentOptions:D2D1_PRESENT_OPTIONS_NONE};
        let target=create::<ID2D1HwndRenderTarget>(|p|
            (*self.factory.0).CreateHwndRenderTarget(&props,&hwnd_props,p))?;
        let brush=create::<ID2D1SolidColorBrush>(|p|
            (*target.0).CreateSolidColorBrush(&color(Rgb(255,255,255)),null(),p))?;
        Ok(Target{brush,target,size})
    }
    unsafe fn prepare_formats(&mut self,dpi:u32)->Result<(),i32>{
        if self.format_dpi==Some(dpi){return Ok(());}
        let mut formats=Vec::with_capacity(8);
        for role in [FontRole::Heading,FontRole::Label,FontRole::Secondary,FontRole::Button]{
            for align in [Align::Left,Align::Center]{
                let family=wide("Segoe UI");let lang=wide("en-US");
                let weight=if matches!(role,FontRole::Heading|FontRole::Button){
                    DWRITE_FONT_WEIGHT_SEMI_BOLD
                }else{DWRITE_FONT_WEIGHT_NORMAL};
                let format=create::<IDWriteTextFormat>(|p|
                    (*self.write.0).CreateTextFormat(family.as_ptr(),null_mut(),weight,
                        DWRITE_FONT_STYLE_NORMAL,DWRITE_FONT_STRETCH_NORMAL,
                        role.size_px(dpi) as f32,lang.as_ptr(),p))?;
                check((*format.0).SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER))?;
                check((*format.0).SetTextAlignment(if align==Align::Left{DWRITE_TEXT_ALIGNMENT_LEADING}
                    else{DWRITE_TEXT_ALIGNMENT_CENTER}))?;
                check((*format.0).SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP))?;
                let ellipsis=create::<IDWriteInlineObject>(|p|
                    (*self.write.0).CreateEllipsisTrimmingSign(format.0,p))?;
                let trim=DWRITE_TRIMMING{granularity:DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                    delimiter:0,delimiterCount:0};
                check((*format.0).SetTrimming(&trim,ellipsis.0))?;
                formats.push(Format{role,align,format});
            }
        }
        self.formats=formats;self.format_dpi=Some(dpi);Ok(())
    }
    unsafe fn paint_once(&mut self,hwnd:HWND,size:(u32,u32),dpi:u32,draw:&[Draw])->Result<(),i32>{
        self.prepare_formats(dpi)?;
        if self.target.is_none(){self.target=Some(self.create_target(hwnd,size)?);}
        let t=self.target.as_mut().expect("target");
        let target=&*t.target.0;
        if t.size!=size{
            check(target.Resize(&D2D1_SIZE_U{width:size.0,height:size.1}))?;
            t.size=size;
        }
        target.SetDpi(96.,96.);
        let ink=&*t.brush.0;
        let brush=t.brush.0 as *mut ID2D1Brush;
        target.BeginDraw();
        target.Clear(&color(Rgb(27,27,29)));
        for operation in draw{
            match operation{
                Draw::Fill{rect:r,color:c}=>{
                    ink.SetColor(&color(*c));target.FillRectangle(&rect(*r),brush);
                }
                Draw::Stroke{rect:r,color:c,width_px}=>{
                    let width=*width_px as f32;let half=width/2.;
                    let mut bounds=rect(*r);
                    bounds.left+=half;bounds.top+=half;bounds.right-=half;bounds.bottom-=half;
                    if bounds.right>bounds.left&&bounds.bottom>bounds.top{
                        ink.SetColor(&color(*c));target.DrawRectangle(&bounds,brush,width,null_mut());
                    }
                }
                Draw::Text{rect:r,text,color:c,font,align}=>{
                    if let Some(format)=self.formats.iter().find(|f|f.role==*font&&f.align==*align){
                        let chars:Vec<u16>=text.encode_utf16().collect();
                        ink.SetColor(&color(*c));
                        target.DrawText(chars.as_ptr(),chars.len() as u32,format.format.0,
                            &rect(*r),brush,D2D1_DRAW_TEXT_OPTIONS_CLIP,DWRITE_MEASURING_MODE_NATURAL);
                    }
                }
            }
        }
        check(target.EndDraw(null_mut(),null_mut()))
    }
    /// One bounded recreation on D2DERR_RECREATE_TARGET; no continuous draw
    /// loop or fallback that hides native errors. Caller closes failed window.
    pub(crate) unsafe fn paint(&mut self,hwnd:HWND,size:(u32,u32),dpi:u32,draw:&[Draw])->Result<(),i32>{
        if size.0==0||size.1==0{return Ok(());}
        for attempt in 0..2{
            match self.paint_once(hwnd,size,dpi,draw){
                Ok(())=>return Ok(()),
                Err(hr) if hr as u32==RECREATE_TARGET&&attempt==0=>self.target=None,
                Err(hr)=>{self.target=None;return Err(hr);}
            }
        }
        Err(RECREATE_TARGET as i32)
    }
}
