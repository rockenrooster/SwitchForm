//! Drawing: Windows' software Direct3D device (WARP), Direct2D and DirectWrite, shown through DirectComposition
//! so the window's acrylic backdrop shows through the transparent parts. MediaForm's measured choice: WARP
//! draws these small surfaces easily and saves the memory and driver threads of a hardware device.
//!
//! Everything is made when a window is first shown and let go after a while hidden, so the idle app holds no
//! graphics memory. Drawing uses device-independent pixels (the context's DPI is the window's).

use windows::Foundation::Numerics::{Matrix3x2, Vector2};
use windows::Win32::Foundation::{HMODULE, HWND, POINT};
use windows::Win32::Graphics::Direct2D::Common::{D2D_RECT_F, D2D1_COLOR_F};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_ALIASED, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_DRAW_TEXT_OPTIONS_CLIP,
    D2D1_DRAW_TEXT_OPTIONS_NONE, D2D1_ELLIPSE, D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_ROUNDED_RECT,
    D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE, D2D1CreateFactory, ID2D1Device, ID2D1DeviceContext, ID2D1Factory1,
    ID2D1SolidColorBrush,
};
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_CREATE_DEVICE_PREVENT_INTERNAL_THREADING_OPTIMIZATIONS,
    D3D11_SDK_VERSION, D3D11CreateDevice, ID3D11Device,
};
use windows::Win32::Graphics::DirectComposition::{
    DCompositionCreateDevice2, IDCompositionDesktopDevice, IDCompositionSurface, IDCompositionTarget,
    IDCompositionVisual2, IDCompositionVisual3,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT,
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_MEASURING_MODE_NATURAL,
    DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING,
    DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_TEXT_METRICS, DWRITE_TRIMMING, DWRITE_TRIMMING_GRANULARITY_CHARACTER,
    DWRITE_WORD_WRAPPING_NO_WRAP, DWriteCreateFactory, IDWriteFactory, IDWriteFontCollection, IDWriteTextFormat,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM};
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::core::{Interface, PCWSTR, Result, w};

use crate::theme::Color;
use crate::win::wide;

pub type Rect = D2D_RECT_F;

pub fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    }
}

pub fn contains(r: &Rect, x: f32, y: f32) -> bool {
    x >= r.left && x < r.right && y >= r.top && y < r.bottom
}

pub fn intersect(a: &Rect, b: &Rect) -> Option<Rect> {
    let r = Rect {
        left: a.left.max(b.left),
        top: a.top.max(b.top),
        right: a.right.min(b.right),
        bottom: a.bottom.min(b.bottom),
    };
    (r.right > r.left && r.bottom > r.top).then_some(r)
}

fn d2d(c: Color) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: c.r,
        g: c.g,
        b: c.b,
        a: c.a,
    }
}

pub struct Fonts {
    pub body: IDWriteTextFormat,
    pub strong: IDWriteTextFormat,
    pub small: IDWriteTextFormat,
    pub small_strong: IDWriteTextFormat,
    pub title: IDWriteTextFormat,
    pub icon: IDWriteTextFormat,
    pub icon_small: IDWriteTextFormat,
    pub icon_big: IDWriteTextFormat,
}

/// Windows 11's fonts where present, Windows 10's otherwise.
pub fn icon_font_name(dw: Option<&IDWriteFactory>) -> &'static str {
    let fluent = match dw {
        Some(dw) => family_exists(dw, "Segoe Fluent Icons"),
        None => crate::win::build() >= 22000,
    };
    if fluent { "Segoe Fluent Icons" } else { "Segoe MDL2 Assets" }
}

fn family_exists(dw: &IDWriteFactory, name: &str) -> bool {
    let n = wide(name);
    // SAFETY: out-pointers to locals; the name is NUL-terminated.
    unsafe {
        let mut coll: Option<IDWriteFontCollection> = None;
        if dw.GetSystemFontCollection(&mut coll, false).is_err() {
            return false;
        }
        let Some(coll) = coll else { return false };
        let mut index = 0u32;
        let mut exists = Default::default();
        coll.FindFamilyName(PCWSTR(n.as_ptr()), &mut index, &mut exists).is_ok() && exists.as_bool()
    }
}

fn text_format(dw: &IDWriteFactory, family: &str, size: f32, weight: DWRITE_FONT_WEIGHT) -> Result<IDWriteTextFormat> {
    let fam = wide(family);
    // SAFETY: NUL-terminated strings alive for the calls.
    unsafe {
        let f = dw.CreateTextFormat(
            PCWSTR(fam.as_ptr()),
            None,
            weight,
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            size,
            w!("en-us"),
        )?;
        f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
        f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
        let sign = dw.CreateEllipsisTrimmingSign(&f)?;
        let trimming = DWRITE_TRIMMING {
            granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
            delimiter: 0,
            delimiterCount: 0,
        };
        f.SetTrimming(&trimming, &sign)?;
        Ok(f)
    }
}

impl Fonts {
    fn new(dw: &IDWriteFactory) -> Result<Fonts> {
        let text = if family_exists(dw, "Segoe UI Variable Text") { "Segoe UI Variable Text" } else { "Segoe UI" };
        let display = if family_exists(dw, "Segoe UI Variable Display") { "Segoe UI Variable Display" } else { "Segoe UI" };
        let icons = icon_font_name(Some(dw));
        Ok(Fonts {
            body: text_format(dw, text, 14.0, DWRITE_FONT_WEIGHT_NORMAL)?,
            strong: text_format(dw, text, 14.0, DWRITE_FONT_WEIGHT_SEMI_BOLD)?,
            small: text_format(dw, text, 12.0, DWRITE_FONT_WEIGHT_NORMAL)?,
            small_strong: text_format(dw, text, 12.0, DWRITE_FONT_WEIGHT_SEMI_BOLD)?,
            title: text_format(dw, display, 18.0, DWRITE_FONT_WEIGHT_SEMI_BOLD)?,
            icon: text_format(dw, icons, 16.0, DWRITE_FONT_WEIGHT_NORMAL)?,
            icon_small: text_format(dw, icons, 12.0, DWRITE_FONT_WEIGHT_NORMAL)?,
            icon_big: text_format(dw, icons, 20.0, DWRITE_FONT_WEIGHT_NORMAL)?,
        })
    }
}

pub struct Renderer {
    // Drop order: the composition device and fonts first, the Direct3D device last.
    pub dcomp: IDCompositionDesktopDevice,
    pub dwrite: IDWriteFactory,
    pub fonts: Fonts,
    _d2d: ID2D1Device,
    _factory: ID2D1Factory1,
    _d3d: ID3D11Device,
}

impl Renderer {
    pub fn new() -> Result<Renderer> {
        let d3d = create_device()?;
        // SAFETY: COM calls on freshly created objects, on the UI thread.
        unsafe {
            let dxgi: IDXGIDevice = d3d.cast()?;
            let factory: ID2D1Factory1 = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let d2d = factory.CreateDevice(&dxgi)?;
            let dcomp: IDCompositionDesktopDevice = DCompositionCreateDevice2(&d2d)?;
            let dwrite: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let fonts = Fonts::new(&dwrite)?;
            Ok(Renderer {
                dcomp,
                dwrite,
                fonts,
                _d2d: d2d,
                _factory: factory,
                _d3d: d3d,
            })
        }
    }

    /// Width of `s` in `f`, in device-independent pixels.
    pub fn measure(&self, s: &str, f: &IDWriteTextFormat) -> f32 {
        let w: Vec<u16> = s.encode_utf16().collect();
        // SAFETY: the slice lives for the call.
        unsafe {
            match self.dwrite.CreateTextLayout(&w, f, 10_000.0, 100.0) {
                Ok(layout) => {
                    let mut m = DWRITE_TEXT_METRICS::default();
                    if layout.GetMetrics(&mut m).is_ok() { m.widthIncludingTrailingWhitespace } else { 0.0 }
                }
                Err(_) => 0.0,
            }
        }
    }
}

fn create_device() -> Result<ID3D11Device> {
    let mut last = None;
    for driver in [D3D_DRIVER_TYPE_WARP, D3D_DRIVER_TYPE_HARDWARE] {
        let mut device = None;
        // SAFETY: out-pointer to a local.
        let r = unsafe {
            D3D11CreateDevice(
                None,
                driver,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_PREVENT_INTERNAL_THREADING_OPTIMIZATIONS,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                None,
            )
        };
        match (r, device) {
            (Ok(()), Some(d)) => return Ok(d),
            (Err(e), _) => last = Some(e),
            _ => {}
        }
    }
    Err(last.unwrap_or_else(windows::core::Error::empty))
}

/// One window's composition target, root visual and surface.
pub struct Canvas {
    surface: Option<IDCompositionSurface>,
    visual: IDCompositionVisual2,
    _target: IDCompositionTarget,
    w: u32,
    h: u32,
}

impl Canvas {
    pub fn new(r: &Renderer, hwnd: HWND) -> Result<Canvas> {
        // SAFETY: COM calls on the UI thread.
        unsafe {
            let target = r.dcomp.CreateTargetForHwnd(hwnd, true)?;
            let visual = r.dcomp.CreateVisual()?;
            target.SetRoot(&visual)?;
            Ok(Canvas {
                surface: None,
                visual,
                _target: target,
                w: 0,
                h: 0,
            })
        }
    }

    /// Redraws the whole `w`×`h` pixel surface at `dpi` and commits it.
    pub fn draw(&mut self, r: &Renderer, w: u32, h: u32, dpi: u32, f: impl FnOnce(&Painter)) -> Result<()> {
        if w == 0 || h == 0 {
            return Ok(());
        }
        // SAFETY: COM calls on the UI thread; BeginDraw/EndDraw paired.
        unsafe {
            if self.surface.is_none() || self.w != w || self.h != h {
                let s = r.dcomp.CreateSurface(w, h, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_ALPHA_MODE_PREMULTIPLIED)?;
                self.visual.SetContent(&s)?;
                self.surface = Some(s);
                self.w = w;
                self.h = h;
            }
            let surface = self.surface.as_ref().unwrap();
            let mut offset = POINT::default();
            let dc: ID2D1DeviceContext = surface.BeginDraw(None, &mut offset)?;
            let scale = dpi as f32 / 96.0;
            dc.SetDpi(dpi as f32, dpi as f32);
            dc.SetTransform(&Matrix3x2::translation(offset.x as f32 / scale, offset.y as f32 / scale));
            dc.PushAxisAlignedClip(&rect(0.0, 0.0, w as f32 / scale, h as f32 / scale), D2D1_ANTIALIAS_MODE_ALIASED);
            dc.Clear(Some(&d2d(Color::black(0.0))));
            dc.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            dc.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            let brush = dc.CreateSolidColorBrush(&d2d(Color::white(1.0)), None)?;
            let p = Painter { dc: &dc, brush };
            f(&p);
            dc.PopAxisAlignedClip();
            surface.EndDraw()?;
            r.dcomp.Commit()?;
        }
        Ok(())
    }

    /// Animates the whole canvas's opacity from `from` to `to` over `ms` (ease-out), in the compositor.
    pub fn fade(&self, r: &Renderer, from: f32, to: f32, ms: u32) {
        // SAFETY: composition calls on the UI thread.
        unsafe {
            let Ok(v3) = self.visual.cast::<IDCompositionVisual3>() else {
                return;
            };
            let anim = if ms == 0 { None } else { r.dcomp.CreateAnimation().ok() };
            match anim {
                Some(a) => {
                    let d = ms as f32 / 1000.0;
                    let dv = to - from;
                    // value(t) = from + dv·(3u − 3u² + u³), u = t / d
                    let _ = a.AddCubic(0.0, from, 3.0 * dv / d, -3.0 * dv / (d * d), dv / (d * d * d));
                    let _ = a.End(d as f64, to);
                    let _ = v3.SetOpacity(&a);
                }
                None => {
                    let _ = v3.SetOpacity2(to);
                }
            }
            let _ = r.dcomp.Commit();
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Align {
    Left,
    Center,
    Right,
}

pub struct Painter<'a> {
    dc: &'a ID2D1DeviceContext,
    brush: ID2D1SolidColorBrush,
}

impl Painter<'_> {
    fn brush(&self, c: Color) -> &ID2D1SolidColorBrush {
        // SAFETY: COM call on the UI thread.
        unsafe { self.brush.SetColor(&d2d(c)) };
        &self.brush
    }

    pub fn fill(&self, r: Rect, c: Color) {
        // SAFETY: drawing inside BeginDraw/EndDraw.
        unsafe { self.dc.FillRectangle(&r, self.brush(c)) };
    }

    pub fn round(&self, r: Rect, radius: f32, c: Color) {
        let rr = D2D1_ROUNDED_RECT {
            rect: r,
            radiusX: radius,
            radiusY: radius,
        };
        // SAFETY: drawing inside BeginDraw/EndDraw.
        unsafe { self.dc.FillRoundedRectangle(&rr, self.brush(c)) };
    }

    pub fn stroke_round(&self, r: Rect, radius: f32, c: Color, width: f32) {
        // Inset by half the stroke so it stays inside `r`.
        let h = width / 2.0;
        let rr = D2D1_ROUNDED_RECT {
            rect: Rect {
                left: r.left + h,
                top: r.top + h,
                right: r.right - h,
                bottom: r.bottom - h,
            },
            radiusX: radius,
            radiusY: radius,
        };
        // SAFETY: drawing inside BeginDraw/EndDraw.
        unsafe { self.dc.DrawRoundedRectangle(&rr, self.brush(c), width, None) };
    }

    pub fn circle(&self, cx: f32, cy: f32, radius: f32, c: Color) {
        let e = D2D1_ELLIPSE {
            point: Vector2 { x: cx, y: cy },
            radiusX: radius,
            radiusY: radius,
        };
        // SAFETY: drawing inside BeginDraw/EndDraw.
        unsafe { self.dc.FillEllipse(&e, self.brush(c)) };
    }

    pub fn ring(&self, cx: f32, cy: f32, radius: f32, c: Color, width: f32) {
        let e = D2D1_ELLIPSE {
            point: Vector2 { x: cx, y: cy },
            radiusX: radius,
            radiusY: radius,
        };
        // SAFETY: drawing inside BeginDraw/EndDraw.
        unsafe { self.dc.DrawEllipse(&e, self.brush(c), width, None) };
    }

    pub fn line(&self, x0: f32, y0: f32, x1: f32, y1: f32, c: Color, width: f32) {
        // SAFETY: drawing inside BeginDraw/EndDraw.
        unsafe {
            self.dc.DrawLine(Vector2 { x: x0, y: y0 }, Vector2 { x: x1, y: y1 }, self.brush(c), width, None)
        };
    }

    /// Text in `r`, vertically centred, trimmed with an ellipsis.
    pub fn text(&self, s: &str, f: &IDWriteTextFormat, r: Rect, c: Color, align: Align) {
        if s.is_empty() || r.right <= r.left {
            return;
        }
        let w: Vec<u16> = s.encode_utf16().collect();
        let a = match align {
            Align::Left => DWRITE_TEXT_ALIGNMENT_LEADING,
            Align::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
            Align::Right => DWRITE_TEXT_ALIGNMENT_TRAILING,
        };
        // SAFETY: drawing inside BeginDraw/EndDraw; the slice lives for the call.
        unsafe {
            let _ = f.SetTextAlignment(a);
            self.dc.DrawText(&w, f, &r, self.brush(c), D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
        }
    }

    /// One glyph of the icon font, centred in `r`.
    pub fn glyph(&self, g: char, f: &IDWriteTextFormat, r: Rect, c: Color) {
        let mut buf = [0u16; 2];
        let w = g.encode_utf16(&mut buf);
        // SAFETY: drawing inside BeginDraw/EndDraw.
        unsafe {
            let _ = f.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
            self.dc.DrawText(w, f, &r, self.brush(c), D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
        }
    }

    pub fn clip(&self, r: Rect) {
        // SAFETY: drawing inside BeginDraw/EndDraw; paired with `unclip`.
        unsafe { self.dc.PushAxisAlignedClip(&r, D2D1_ANTIALIAS_MODE_ALIASED) };
    }

    pub fn unclip(&self) {
        // SAFETY: paired with `clip`.
        unsafe { self.dc.PopAxisAlignedClip() };
    }
}
