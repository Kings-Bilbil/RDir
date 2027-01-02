use std::collections::HashMap;
use std::ffi::c_void;

use windows::core::{w, HSTRING};
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_IGNORE, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED,
    D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_CLOSED, D2D1_FIGURE_END_OPEN, D2D1_PIXEL_FORMAT,
    D2D_SIZE_F, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Bitmap, ID2D1DCRenderTarget, ID2D1Factory, ID2D1PathGeometry,
    ID2D1SolidColorBrush, D2D1_ANTIALIAS_MODE_ALIASED, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
    D2D1_ARC_SEGMENT, D2D1_ARC_SIZE_SMALL, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
    D2D1_BITMAP_PROPERTIES, D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
    D2D1_ELLIPSE, D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_FEATURE_LEVEL_DEFAULT,
    D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_SOFTWARE, D2D1_ROUNDED_RECT,
    D2D1_SWEEP_DIRECTION_CLOCKWISE, D2D1_TEXT_ANTIALIAS_MODE_CLEARTYPE,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFontCollection, IDWriteTextFormat, DWRITE_FACTORY_TYPE_SHARED,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_NORMAL,
    DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_HIT_TEST_METRICS, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_PARAGRAPH_ALIGNMENT_NEAR, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING,
    DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_TEXT_METRICS, DWRITE_TRIMMING,
    DWRITE_TRIMMING_GRANULARITY_CHARACTER, DWRITE_WORD_WRAPPING_EMERGENCY_BREAK,
    DWRITE_WORD_WRAPPING_NO_WRAP,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, SelectObject, BITMAPINFO,
    BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ, SRCCOPY,
};
use windows_numerics::Vector2;

use crate::geom::{Color, Pt, Rect, TextAlign, TextStyle};

#[derive(Clone)]
pub struct D2dBitmap {
    bmp: ID2D1Bitmap,
    pub width: u32,
    pub height: u32,
}

impl D2dBitmap {
    pub fn aspect(&self) -> f32 {
        if self.height == 0 {
            1.0
        } else {
            self.width as f32 / self.height as f32
        }
    }
}

pub struct D2dRenderer {
    factory: ID2D1Factory,
    dwrite: windows::Win32::Graphics::DirectWrite::IDWriteFactory,
    target: ID2D1DCRenderTarget,
    brush: ID2D1SolidColorBrush,
    formats: HashMap<(TextStyle, TextAlign), IDWriteTextFormat>,
    input_formats: HashMap<TextStyle, IDWriteTextFormat>,
    wrapped_formats: HashMap<(TextStyle, TextAlign), IDWriteTextFormat>,
    mem_dc: HDC,
    dib: HBITMAP,
    old_bmp: HGDIOBJ,
    px_w: i32,
    px_h: i32,
    dpi: f32,
}

impl D2dRenderer {
    pub fn new() -> windows::core::Result<Self> {
        let factory: ID2D1Factory =
            unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)? };
        let dwrite: windows::Win32::Graphics::DirectWrite::IDWriteFactory =
            unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)? };

        let props = D2D1_RENDER_TARGET_PROPERTIES {
            r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_IGNORE,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            usage: Default::default(),
            minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
        };
        let target = unsafe { factory.CreateDCRenderTarget(&props)? };
        let brush = unsafe {
            target.CreateSolidColorBrush(
                &D2D1_COLOR_F {
                    r: 1.0,
                    g: 1.0,
                    b: 1.0,
                    a: 1.0,
                },
                None,
            )?
        };

        let ui_family = detect_ui_font_family(&dwrite);
        let mono_family = HSTRING::from("Consolas");
        let locale = w!("");

        let mut formats = HashMap::new();
        let mut input_formats = HashMap::new();
        let mut wrapped_formats = HashMap::new();
        let styles = [
            TextStyle::Body,
            TextStyle::BodyBold,
            TextStyle::Small,
            TextStyle::Tiny,
            TextStyle::Heading,
            TextStyle::Title,
            TextStyle::Mono,
        ];
        let aligns = [TextAlign::Left, TextAlign::Center, TextAlign::Right];

        for style in styles {
            let (family, size, weight) = match style {
                TextStyle::Body => (&ui_family, 12.5, DWRITE_FONT_WEIGHT_NORMAL),
                TextStyle::BodyBold => (&ui_family, 12.5, DWRITE_FONT_WEIGHT_SEMI_BOLD),
                TextStyle::Small => (&ui_family, 11.5, DWRITE_FONT_WEIGHT_NORMAL),
                TextStyle::Tiny => (&ui_family, 10.8, DWRITE_FONT_WEIGHT_NORMAL),
                TextStyle::Heading => (&ui_family, 13.5, DWRITE_FONT_WEIGHT_SEMI_BOLD),
                TextStyle::Title => (&ui_family, 16.0, DWRITE_FONT_WEIGHT_SEMI_BOLD),
                TextStyle::Mono => (&mono_family, 11.5, DWRITE_FONT_WEIGHT_NORMAL),
            };

            for align in aligns {
                let fmt = unsafe {
                    dwrite.CreateTextFormat(
                        family,
                        None,
                        weight,
                        DWRITE_FONT_STYLE_NORMAL,
                        DWRITE_FONT_STRETCH_NORMAL,
                        size,
                        locale,
                    )?
                };
                unsafe {
                    let _ = fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
                    let _ = fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                    let _ = fmt.SetTextAlignment(match align {
                        TextAlign::Left => DWRITE_TEXT_ALIGNMENT_LEADING,
                        TextAlign::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
                        TextAlign::Right => DWRITE_TEXT_ALIGNMENT_TRAILING,
                    });
                    if let Ok(ellipsis) = dwrite.CreateEllipsisTrimmingSign(&fmt) {
                        let trim = DWRITE_TRIMMING {
                            granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                            delimiter: 0,
                            delimiterCount: 0,
                        };
                        let _ = fmt.SetTrimming(&trim, &ellipsis);
                    }
                }
                formats.insert((style, align), fmt);
            }

            for align in aligns {
                let wfmt = unsafe {
                    dwrite.CreateTextFormat(
                        family,
                        None,
                        weight,
                        DWRITE_FONT_STYLE_NORMAL,
                        DWRITE_FONT_STRETCH_NORMAL,
                        size,
                        locale,
                    )?
                };
                unsafe {
                    let _ = wfmt.SetWordWrapping(DWRITE_WORD_WRAPPING_EMERGENCY_BREAK);
                    let _ = wfmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
                    let _ = wfmt.SetTextAlignment(match align {
                        TextAlign::Left => DWRITE_TEXT_ALIGNMENT_LEADING,
                        TextAlign::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
                        TextAlign::Right => DWRITE_TEXT_ALIGNMENT_TRAILING,
                    });
                }
                wrapped_formats.insert((style, align), wfmt);
            }

            let ifmt = unsafe {
                dwrite.CreateTextFormat(
                    family,
                    None,
                    weight,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    size,
                    locale,
                )?
            };
            unsafe {
                let _ = ifmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
                let _ = ifmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                let _ = ifmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
            }
            input_formats.insert(style, ifmt);
        }

        Ok(Self {
            factory,
            dwrite,
            target,
            brush,
            formats,
            input_formats,
            wrapped_formats,
            mem_dc: HDC::default(),
            dib: HBITMAP::default(),
            old_bmp: HGDIOBJ::default(),
            px_w: 0,
            px_h: 0,
            dpi: 96.0,
        })
    }

    pub fn ensure_backbuffer(&mut self, px_w: i32, px_h: i32, dpi: f32) -> bool {
        let w = px_w.max(1);
        let h = px_h.max(1);
        if self.px_w != w || self.px_h != h || self.mem_dc.is_invalid() || self.dib.is_invalid() {
            self.drop_backbuffer();
            unsafe {
                let dc = CreateCompatibleDC(None);
                if dc.is_invalid() {
                    return false;
                }
                let bmi = BITMAPINFO {
                    bmiHeader: BITMAPINFOHEADER {
                        biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                        biWidth: w,
                        biHeight: -h, // top-down
                        biPlanes: 1,
                        biBitCount: 32,
                        biCompression: BI_RGB.0,
                        biSizeImage: 0,
                        biXPelsPerMeter: 0,
                        biYPelsPerMeter: 0,
                        biClrUsed: 0,
                        biClrImportant: 0,
                    },
                    bmiColors: [Default::default()],
                };
                let mut bits: *mut c_void = std::ptr::null_mut();
                let Ok(dib) = CreateDIBSection(Some(dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
                else {
                    let _ = DeleteDC(dc);
                    return false;
                };
                let old = SelectObject(dc, dib.into());
                self.mem_dc = dc;
                self.dib = dib;
                self.old_bmp = old;
                self.px_w = w;
                self.px_h = h;
            }
        }
        if (self.dpi - dpi).abs() > 0.1 {
            self.dpi = dpi;
        }
        unsafe {
            self.target.SetDpi(dpi, dpi);
        }
        true
    }

    pub fn drop_backbuffer(&mut self) {
        unsafe {
            if !self.mem_dc.is_invalid() {
                if !self.old_bmp.is_invalid() {
                    SelectObject(self.mem_dc, self.old_bmp);
                    self.old_bmp = HGDIOBJ::default();
                }
                if !self.dib.is_invalid() {
                    let _ = DeleteObject(self.dib.into());
                    self.dib = HBITMAP::default();
                }
                let _ = DeleteDC(self.mem_dc);
                self.mem_dc = HDC::default();
            }
        }
        self.px_w = 0;
        self.px_h = 0;
    }

    pub fn begin_frame(&mut self, px_w: i32, px_h: i32, dpi: f32, clear: Color) -> bool {
        if !self.ensure_backbuffer(px_w, px_h, dpi) {
            return false;
        }
        let rc = RECT {
            left: 0,
            top: 0,
            right: self.px_w,
            bottom: self.px_h,
        };
        unsafe {
            if self.target.BindDC(self.mem_dc, &rc).is_err() {
                return false;
            }
            self.target.BeginDraw();
            self.target
                .SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_CLEARTYPE);
            self.target
                .SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            self.target.Clear(Some(&clear.to_d2d()));
        }
        true
    }

    pub fn recreate_target(&mut self) -> bool {
        self.drop_backbuffer();
        let props = D2D1_RENDER_TARGET_PROPERTIES {
            r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_IGNORE,
            },
            dpiX: self.dpi.max(96.0),
            dpiY: self.dpi.max(96.0),
            usage: Default::default(),
            minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
        };
        let Ok(target) = (unsafe { self.factory.CreateDCRenderTarget(&props) }) else {
            return false;
        };
        let Ok(brush) = (unsafe {
            target.CreateSolidColorBrush(
                &D2D1_COLOR_F {
                    r: 1.0,
                    g: 1.0,
                    b: 1.0,
                    a: 1.0,
                },
                None,
            )
        }) else {
            return false;
        };
        self.target = target;
        self.brush = brush;
        true
    }

    pub fn end_frame_and_blit(&mut self, paint_hdc: HDC) -> bool {
        const D2DERR_RECREATE_TARGET: windows::core::HRESULT =
            windows::core::HRESULT(0x8899000Cu32 as i32);
        unsafe {
            if let Err(e) = self.target.EndDraw(None, None) {
                if e.code() == D2DERR_RECREATE_TARGET {
                    return true;
                }
            }
            if !self.mem_dc.is_invalid() && self.px_w > 0 && self.px_h > 0 {
                let _ = BitBlt(
                    paint_hdc,
                    0,
                    0,
                    self.px_w,
                    self.px_h,
                    Some(self.mem_dc),
                    0,
                    0,
                    SRCCOPY,
                );
            }
        }
        false
    }

    pub fn upload_rgba_bitmap(
        &self,
        width: usize,
        height: usize,
        rgba: &[u8],
    ) -> Option<D2dBitmap> {
        if width == 0 || height == 0 || width > 4096 || height > 4096 {
            return None;
        }
        let expected = width.checked_mul(height)?.checked_mul(4)?;
        if rgba.len() < expected {
            return None;
        }
        let mut bgra = Vec::with_capacity(expected);
        for px in rgba[..expected].as_chunks::<4>().0 {
            let a = px[3] as u32;
            let b = (px[2] as u32 * a + 127) / 255;
            let g = (px[1] as u32 * a + 127) / 255;
            let r = (px[0] as u32 * a + 127) / 255;
            bgra.push(b as u8);
            bgra.push(g as u8);
            bgra.push(r as u8);
            bgra.push(px[3]);
        }
        let props = D2D1_BITMAP_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
        };
        let pitch = (width * 4) as u32;
        let bmp = unsafe {
            self.target
                .CreateBitmap(
                    D2D_SIZE_U {
                        width: width as u32,
                        height: height as u32,
                    },
                    Some(bgra.as_ptr() as *const c_void),
                    pitch,
                    &props,
                )
                .ok()?
        };
        Some(D2dBitmap {
            bmp,
            width: width as u32,
            height: height as u32,
        })
    }

    #[inline]
    fn set_color(&self, c: Color) {
        unsafe {
            self.brush.SetColor(&c.to_d2d());
        }
    }

    pub fn push_clip(&self, rect: Rect) {
        unsafe {
            self.target
                .PushAxisAlignedClip(&rect.to_d2d(), D2D1_ANTIALIAS_MODE_ALIASED);
        }
    }

    pub fn pop_clip(&self) {
        unsafe {
            self.target.PopAxisAlignedClip();
        }
    }

    pub fn fill_rect(&self, rect: Rect, color: Color) {
        if color.a == 0 || rect.width() <= 0.0 || rect.height() <= 0.0 {
            return;
        }
        self.set_color(color);
        unsafe {
            self.target.FillRectangle(&rect.to_d2d(), &self.brush);
        }
    }

    pub fn stroke_rect(&self, rect: Rect, color: Color, width: f32) {
        if color.a == 0 || rect.width() <= 0.0 || rect.height() <= 0.0 {
            return;
        }
        let half = width * 0.5;
        let inset = Rect::from_min_max(rect.l + half, rect.t + half, rect.r - half, rect.b - half);
        self.set_color(color);
        unsafe {
            self.target
                .DrawRectangle(&inset.to_d2d(), &self.brush, width, None);
        }
    }

    pub fn fill_rounded_rect(&self, rect: Rect, radius: f32, color: Color) {
        if color.a == 0 || rect.width() <= 0.0 || rect.height() <= 0.0 {
            return;
        }
        let r = radius.min(rect.width() * 0.5).min(rect.height() * 0.5);
        let rr = D2D1_ROUNDED_RECT {
            rect: rect.to_d2d(),
            radiusX: r,
            radiusY: r,
        };
        self.set_color(color);
        unsafe {
            self.target.FillRoundedRectangle(&rr, &self.brush);
        }
    }

    pub fn stroke_rounded_rect(&self, rect: Rect, radius: f32, color: Color, width: f32) {
        if color.a == 0 || rect.width() <= 0.0 || rect.height() <= 0.0 {
            return;
        }
        let half = width * 0.5;
        let inset = Rect::from_min_max(rect.l + half, rect.t + half, rect.r - half, rect.b - half);
        let r = radius.min(inset.width() * 0.5).min(inset.height() * 0.5);
        let rr = D2D1_ROUNDED_RECT {
            rect: inset.to_d2d(),
            radiusX: r,
            radiusY: r,
        };
        self.set_color(color);
        unsafe {
            self.target
                .DrawRoundedRectangle(&rr, &self.brush, width, None);
        }
    }

    /// Draws a top-rounded, bottom-square tab body (matching Windows 11 active tab merge).
    pub fn fill_top_rounded_rect(&self, rect: Rect, radius: f32, color: Color) {
        if color.a == 0 || rect.width() <= 0.0 || rect.height() <= 0.0 {
            return;
        }
        let r = radius.min(rect.width() * 0.5).min(rect.height());
        let Ok(geo) = (unsafe { self.factory.CreatePathGeometry() }) else {
            self.fill_rect(rect, color);
            return;
        };
        let Ok(sink) = (unsafe { geo.Open() }) else {
            self.fill_rect(rect, color);
            return;
        };
        unsafe {
            sink.BeginFigure(
                Vector2 {
                    x: rect.l,
                    y: rect.b,
                },
                D2D1_FIGURE_BEGIN_FILLED,
            );
            sink.AddLine(Vector2 {
                x: rect.l,
                y: rect.t + r,
            });
            sink.AddArc(&D2D1_ARC_SEGMENT {
                point: Vector2 {
                    x: rect.l + r,
                    y: rect.t,
                },
                size: D2D_SIZE_F {
                    width: r,
                    height: r,
                },
                rotationAngle: 0.0,
                sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                arcSize: D2D1_ARC_SIZE_SMALL,
            });
            sink.AddLine(Vector2 {
                x: rect.r - r,
                y: rect.t,
            });
            sink.AddArc(&D2D1_ARC_SEGMENT {
                point: Vector2 {
                    x: rect.r,
                    y: rect.t + r,
                },
                size: D2D_SIZE_F {
                    width: r,
                    height: r,
                },
                rotationAngle: 0.0,
                sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                arcSize: D2D1_ARC_SIZE_SMALL,
            });
            sink.AddLine(Vector2 {
                x: rect.r,
                y: rect.b,
            });
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            if sink.Close().is_ok() {
                self.set_color(color);
                self.target.FillGeometry(&geo, &self.brush, None);
            }
        }
    }

    pub fn line(&self, p0: Pt, p1: Pt, color: Color, width: f32) {
        if color.a == 0 {
            return;
        }
        self.set_color(color);
        unsafe {
            self.target
                .DrawLine(p0.to_d2d(), p1.to_d2d(), &self.brush, width, None);
        }
    }

    pub fn polyline(&self, pts: &[Pt], color: Color, width: f32, closed: bool) {
        if color.a == 0 || pts.len() < 2 {
            return;
        }
        let Ok(geo) = (unsafe { self.factory.CreatePathGeometry() }) else {
            return;
        };
        let Ok(sink) = (unsafe { geo.Open() }) else {
            return;
        };
        unsafe {
            sink.BeginFigure(pts[0].to_d2d(), D2D1_FIGURE_BEGIN_HOLLOW);
            for p in &pts[1..] {
                sink.AddLine(p.to_d2d());
            }
            sink.EndFigure(if closed {
                D2D1_FIGURE_END_CLOSED
            } else {
                D2D1_FIGURE_END_OPEN
            });
            if sink.Close().is_ok() {
                self.set_color(color);
                self.target.DrawGeometry(&geo, &self.brush, width, None);
            }
        }
    }

    pub fn fill_polygon(&self, pts: &[Pt], color: Color) {
        if color.a == 0 || pts.len() < 3 {
            return;
        }
        let Ok(geo) = (unsafe { self.factory.CreatePathGeometry() }) else {
            return;
        };
        let Ok(sink) = (unsafe { geo.Open() }) else {
            return;
        };
        unsafe {
            sink.BeginFigure(pts[0].to_d2d(), D2D1_FIGURE_BEGIN_FILLED);
            for p in &pts[1..] {
                sink.AddLine(p.to_d2d());
            }
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            if sink.Close().is_ok() {
                self.set_color(color);
                self.target.FillGeometry(&geo, &self.brush, None);
            }
        }
    }

    pub fn stroke_polygon(&self, pts: &[Pt], color: Color, width: f32) {
        self.polyline(pts, color, width, true);
    }

    pub fn fill_circle(&self, center: Pt, radius: f32, color: Color) {
        if color.a == 0 || radius <= 0.0 {
            return;
        }
        let ellipse = D2D1_ELLIPSE {
            point: center.to_d2d(),
            radiusX: radius,
            radiusY: radius,
        };
        self.set_color(color);
        unsafe {
            self.target.FillEllipse(&ellipse, &self.brush);
        }
    }

    pub fn stroke_circle(&self, center: Pt, radius: f32, color: Color, width: f32) {
        if color.a == 0 || radius <= 0.0 {
            return;
        }
        let ellipse = D2D1_ELLIPSE {
            point: center.to_d2d(),
            radiusX: radius,
            radiusY: radius,
        };
        self.set_color(color);
        unsafe {
            self.target.DrawEllipse(&ellipse, &self.brush, width, None);
        }
    }

    pub fn draw_bitmap(&self, rect: Rect, bmp: &D2dBitmap, opacity: f32) {
        if rect.width() <= 0.0 || rect.height() <= 0.0 {
            return;
        }
        unsafe {
            self.target.DrawBitmap(
                &bmp.bmp,
                Some(&rect.to_d2d()),
                opacity,
                D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                None,
            );
        }
    }

    pub fn draw_text(
        &self,
        rect: Rect,
        text: &str,
        style: TextStyle,
        align: TextAlign,
        color: Color,
    ) {
        if text.is_empty() || color.a == 0 || rect.width() <= 0.0 || rect.height() <= 0.0 {
            return;
        }
        let Some(fmt) = self.formats.get(&(style, align)) else {
            return;
        };
        let wide: Vec<u16> = text.encode_utf16().collect();
        self.set_color(color);
        unsafe {
            self.target.DrawText(
                &wide,
                fmt,
                &rect.to_d2d(),
                &self.brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP | D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
                Default::default(),
            );
        }
    }

    pub fn draw_text_wrapped(
        &self,
        rect: Rect,
        text: &str,
        style: TextStyle,
        align: TextAlign,
        color: Color,
    ) {
        if text.is_empty() || color.a == 0 || rect.width() <= 0.0 || rect.height() <= 0.0 {
            return;
        }
        let Some(fmt) = self.wrapped_formats.get(&(style, align)) else {
            return;
        };
        let wide: Vec<u16> = text.encode_utf16().collect();
        self.set_color(color);
        unsafe {
            self.target.DrawText(
                &wide,
                fmt,
                &rect.to_d2d(),
                &self.brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP | D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
                Default::default(),
            );
        }
    }

    pub fn draw_text_no_trim(
        &self,
        origin: Pt,
        height: f32,
        text: &str,
        style: TextStyle,
        color: Color,
    ) {
        if text.is_empty() || color.a == 0 {
            return;
        }
        let Some(fmt) = self.input_formats.get(&style) else {
            return;
        };
        let wide: Vec<u16> = text.encode_utf16().collect();
        let Ok(layout) = (unsafe {
            self.dwrite
                .CreateTextLayout(&wide, fmt, 1_000_000.0, height.max(1.0))
        }) else {
            return;
        };
        self.set_color(color);
        unsafe {
            self.target.DrawTextLayout(
                Vector2 {
                    x: origin.x.round(),
                    y: origin.y.round(),
                },
                &layout,
                &self.brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP | D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
            );
        }
    }

    pub fn measure_text(&self, text: &str, style: TextStyle, max_w: f32) -> (f32, f32) {
        if text.is_empty() {
            return (0.0, 16.0);
        }
        let fmt = if max_w > 1000.0 {
            self.formats.get(&(style, TextAlign::Left))
        } else {
            self.wrapped_formats.get(&(style, TextAlign::Left))
        };
        let Some(fmt) = fmt else {
            return (text.len() as f32 * 6.8, 16.0);
        };
        let wide: Vec<u16> = text.encode_utf16().collect();
        let Ok(layout) = (unsafe {
            self.dwrite
                .CreateTextLayout(&wide, fmt, max_w.max(1.0), 10000.0)
        }) else {
            return (text.len() as f32 * 6.8, 16.0);
        };
        let mut metrics = DWRITE_TEXT_METRICS::default();
        if unsafe { layout.GetMetrics(&mut metrics) }.is_ok() {
            (metrics.widthIncludingTrailingWhitespace, metrics.height)
        } else {
            (text.len() as f32 * 6.8, 16.0)
        }
    }

    pub fn measure_single_line_width(&self, text: &str, style: TextStyle) -> f32 {
        self.measure_text(text, style, 10000.0).0
    }

    /// Returns X offset in DIPs for the caret at UTF-8 `byte_offset`.
    pub fn measure_caret_x(&self, text: &str, style: TextStyle, byte_offset: usize) -> f32 {
        if text.is_empty() || byte_offset == 0 {
            return 0.0;
        }
        let mut clamped = byte_offset.min(text.len());
        while clamped > 0 && !text.is_char_boundary(clamped) {
            clamped -= 1;
        }
        let prefix = &text[..clamped];
        let u16_pos = prefix.encode_utf16().count() as u32;
        let wide: Vec<u16> = text.encode_utf16().collect();
        let Some(fmt) = self.input_formats.get(&style) else {
            return prefix.chars().count() as f32 * 6.8;
        };
        let Ok(layout) = (unsafe { self.dwrite.CreateTextLayout(&wide, fmt, 1_000_000.0, 20.0) })
        else {
            return prefix.chars().count() as f32 * 6.8;
        };
        let mut px = 0.0f32;
        let mut py = 0.0f32;
        let mut htm = DWRITE_HIT_TEST_METRICS::default();
        if unsafe { layout.HitTestTextPosition(u16_pos, false, &mut px, &mut py, &mut htm) }.is_ok()
        {
            px
        } else {
            prefix.chars().count() as f32 * 6.8
        }
    }

    /// Returns the nearest UTF-8 byte offset for horizontal position `rel_x`.
    pub fn hit_test_text(&self, text: &str, style: TextStyle, rel_x: f32) -> usize {
        if text.is_empty() || rel_x <= 0.0 {
            return 0;
        }
        let wide: Vec<u16> = text.encode_utf16().collect();
        let Some(fmt) = self.input_formats.get(&style) else {
            return text.len();
        };
        let Ok(layout) = (unsafe { self.dwrite.CreateTextLayout(&wide, fmt, 1_000_000.0, 20.0) })
        else {
            return text.len();
        };
        let mut is_trailing = Default::default();
        let mut is_inside = Default::default();
        let mut htm = DWRITE_HIT_TEST_METRICS::default();
        if unsafe { layout.HitTestPoint(rel_x, 10.0, &mut is_trailing, &mut is_inside, &mut htm) }
            .is_err()
        {
            return text.len();
        }
        let u16_idx =
            (htm.textPosition + if is_trailing.as_bool() { htm.length } else { 0 }) as usize;
        // Map UTF-16 code-unit index back to UTF-8 byte index.
        let mut seen_u16 = 0usize;
        for (byte_idx, ch) in text.char_indices() {
            if seen_u16 >= u16_idx {
                return byte_idx;
            }
            seen_u16 += ch.len_utf16();
        }
        text.len()
    }

    #[allow(dead_code)]
    pub fn factory(&self) -> &ID2D1Factory {
        &self.factory
    }

    #[allow(dead_code)]
    pub fn path_geometry(&self) -> Option<ID2D1PathGeometry> {
        unsafe { self.factory.CreatePathGeometry().ok() }
    }
}

impl Drop for D2dRenderer {
    fn drop(&mut self) {
        self.drop_backbuffer();
    }
}

fn detect_ui_font_family(
    dwrite: &windows::Win32::Graphics::DirectWrite::IDWriteFactory,
) -> HSTRING {
    unsafe {
        let mut col: Option<IDWriteFontCollection> = None;
        if dwrite.GetSystemFontCollection(&mut col, false).is_ok() {
            if let Some(collection) = col {
                let mut index = 0u32;
                let mut exists = Default::default();
                let candidate = w!("Segoe UI Variable Text");
                if collection
                    .FindFamilyName(candidate, &mut index, &mut exists)
                    .is_ok()
                    && exists.as_bool()
                {
                    return HSTRING::from("Segoe UI Variable Text");
                }
            }
        }
    }
    HSTRING::from("Segoe UI")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn caret_x_and_hit_test_roundtrip_on_input_layout() {
        let d2d = D2dRenderer::new().expect("d2d factory");
        let text = "Hello search";
        let x5 = d2d.measure_caret_x(text, TextStyle::Body, 5);
        assert!(x5 > 5.0);
        let hit = d2d.hit_test_text(text, TextStyle::Body, x5);
        assert_eq!(hit, 5);
    }
}
