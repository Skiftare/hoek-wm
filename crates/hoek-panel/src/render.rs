// Direct2D owns one HWND render target on the UI thread; DirectWrite handles text.
// The DEFAULT target permits OS-selected acceleration and software fallback under RDP.
use crate::layout::{deactivate_button, menu, Box2};
use hoek_config::Config;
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
pub struct Renderer {
    target: Option<Target>,
    format: Com<IDWriteTextFormat>,
    factory: Com<ID2D1Factory>,
}
impl Renderer {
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
            Ok(Self {
                target: None,
                format,
                factory,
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
        workspace: Option<u8>,
        clock: &str,
        date: &str,
        battery: Option<&str>,
    ) -> Result<(), i32> {
        unsafe {
            let (w, h) = size;
            if w == 0 || h == 0 {
                return Ok(());
            }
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
            let label = |s: &str, x1: f32, x2: f32, c: &D2D1_COLOR_F| {
                if x2 <= x1 {
                    return;
                }
                let chars: Vec<u16> = s.encode_utf16().collect();
                ink.SetColor(c);
                target.DrawText(
                    chars.as_ptr(),
                    chars.len() as u32,
                    self.format.0,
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
            target.BeginDraw();
            target.Clear(&bg);
            let button = menu(width, height);
            ink.SetColor(&accent);
            let r = f32::from(b.radius_px).min(((button.bottom - button.top) / 2.).max(0.));
            if r == 0. {
                target.FillRectangle(&rect(button), brush);
            } else {
                target.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: rect(button),
                        radiusX: r,
                        radiusY: r,
                    },
                    brush,
                );
            }
            // Contrast against the accent, rather than assuming it is always light.
            let button_ink = if 0.2126 * accent.r + 0.7152 * accent.g + 0.0722 * accent.b > 0.55 {
                color(15, 18, 22)
            } else {
                color(255, 255, 255)
            };
            label("Apps", button.left, button.right, &button_ink);
            if width >= 225. {
                if let Some((deactivate, title)) = deactivate_button(width, height) {
                    ink.SetColor(&muted);
                    let r = f32::from(b.radius_px)
                        .min(((deactivate.bottom - deactivate.top) / 2.).max(0.));
                    if r == 0. {
                        target.DrawRectangle(&rect(deactivate), brush, 1., null_mut());
                    } else {
                        target.DrawRoundedRectangle(
                            &D2D1_ROUNDED_RECT {
                                rect: rect(deactivate),
                                radiusX: r,
                                radiusY: r,
                            },
                            brush,
                            1.,
                            null_mut(),
                        );
                    }
                    label(title, deactivate.left, deactivate.right, &fg);
                    if let Some(n) = workspace {
                        let ws_left = deactivate.right + 8.;
                        if button.left >= ws_left + 64. {
                            label(&format!("WS  {:02}", n), ws_left, ws_left + 60., &accent);
                        }
                    }
                }
                label(clock, button.right.max(width - 76.), width - 8., &fg);
                if width >= 480. {
                    label(date, width - 165., width - 78., &muted);
                }
                if width >= 640. {
                    if let Some(bat) = battery {
                        label(bat, width - 251., width - 169., &muted);
                    }
                }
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
