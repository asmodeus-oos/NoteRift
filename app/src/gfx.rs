//! Direct3D11 + DXGI composition swapchain + Direct2D device context + DirectWrite.
//!
//! The window uses `WS_EX_NOREDIRECTIONBITMAP` and a premultiplied-alpha
//! composition swapchain, so transparent pixels reveal the DWM system backdrop
//! (Mica). Everything the user sees is painted here: there are no child controls.

use std::collections::HashMap;
use std::mem::ManuallyDrop;

use nrcore::color::Rgba;
use windows::core::{Interface, Result as WResult};
use windows::Win32::Foundation::BOOL;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::DirectComposition::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;

use crate::ui::Rect;

fn cf(c: Rgba) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: c.0 as f32 / 255.0,
        g: c.1 as f32 / 255.0,
        b: c.2 as f32 / 255.0,
        a: c.3 as f32 / 255.0,
    }
}

fn rect_f(r: Rect) -> D2D_RECT_F {
    D2D_RECT_F {
        left: r.x,
        top: r.y,
        right: r.right(),
        bottom: r.bottom(),
    }
}

fn rrect(r: Rect, radius: f32) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT {
        rect: rect_f(r),
        radiusX: radius,
        radiusY: radius,
    }
}

/// Wrap a composition swap-chain buffer in a D2D bitmap that can be used as a
/// render target. The correct property block is required: a bitmap created with
/// NULL properties is not target-capable and `SetTarget` silently rejects it.
unsafe fn surface_bitmap(
    ctx: &ID2D1DeviceContext,
    surface: &IDXGISurface,
    dpi: f32,
) -> Option<ID2D1Bitmap1> {
    let dpi = if dpi > 0.0 { dpi } else { 96.0 };
    let formats = [
        D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
        },
        D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_IGNORE,
        },
    ];
    let options = [
        D2D1_BITMAP_OPTIONS(D2D1_BITMAP_OPTIONS_TARGET.0 | D2D1_BITMAP_OPTIONS_CANNOT_DRAW.0),
        D2D1_BITMAP_OPTIONS_TARGET,
    ];
    for pf in formats {
        for opt in options {
            let props = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: pf,
                dpiX: dpi,
                dpiY: dpi,
                bitmapOptions: opt,
                colorContext: ManuallyDrop::new(None),
            };
            match ctx.CreateBitmapFromDxgiSurface(surface, Some(&props)) {
                Ok(b) => return Some(b),
                Err(e) => eprintln!(
                    "gfx: surface bitmap alpha={} options={} failed: {e:?}",
                    pf.alphaMode.0, opt.0
                ),
            }
        }
    }
    None
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct FormatKey {
    family: String,
    size10: i32,
    bold: bool,
    italic: bool,
    wrap: bool,
    align: u8,
}

pub struct Gfx {
    pub factory: ID2D1Factory,
    pub dwrite: IDWriteFactory,
    pub ctx: ID2D1DeviceContext,
    rt: ID2D1RenderTarget,
    swap: IDXGISwapChain1,
    _dcomp: IDCompositionDevice,
    _target: IDCompositionTarget,
    _visual: IDCompositionVisual,
    bitmap: Option<ID2D1Bitmap1>,
    pub dpi: f32,
    pub width: f32,
    pub height: f32,
    pixel: (u32, u32),
    brushes: HashMap<u32, ID2D1SolidColorBrush>,
    /// Round-capped stroke style, made on first use for the close mark.
    round: Option<ID2D1StrokeStyle>,
    formats: HashMap<FormatKey, IDWriteTextFormat>,
    pub epoch: u64,
    dbg: u32,
}

fn step(name: &'static str, e: windows::core::Error) -> windows::core::Error {
    eprintln!("gfx step failed: {name}: {e:?}");
    e
}

impl Gfx {
    pub fn new(hwnd: HWND, dpi: f32, px_w: u32, px_h: u32) -> WResult<Self> {
        unsafe {
            let levels = [
                D3D_FEATURE_LEVEL_11_0,
                D3D_FEATURE_LEVEL_10_1,
                D3D_FEATURE_LEVEL_10_0,
                D3D_FEATURE_LEVEL_9_1,
            ];
            // Hardware first, then the WARP software rasterizer. VMs, RDP
            // sessions and machines with a blacklisted driver fail hardware
            // creation; previously that aborted startup instead of degrading.
            let mut created: Option<(ID3D11Device, ID3D11DeviceContext)> = None;
            let mut last_err = None;
            for driver in [D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP] {
                let mut device: Option<ID3D11Device> = None;
                let mut dc: Option<ID3D11DeviceContext> = None;
                match D3D11CreateDevice(
                    None,
                    driver,
                    None,
                    D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                    Some(&levels),
                    D3D11_SDK_VERSION,
                    Some(&mut device),
                    None,
                    Some(&mut dc),
                ) {
                    Ok(()) => {
                        if let (Some(device), Some(dc)) = (device, dc) {
                            created = Some((device, dc));
                            break;
                        }
                    }
                    Err(e) => {
                        if driver == D3D_DRIVER_TYPE_HARDWARE {
                            eprintln!("hardware device unavailable ({e:?}); using WARP");
                        }
                        last_err = Some(step("D3D11CreateDevice", e));
                    }
                }
            }
            let (device, _dc) = created.ok_or_else(|| {
                last_err.unwrap_or_else(|| {
                    step(
                        "D3D11CreateDevice",
                        windows::core::Error::from(windows::Win32::Foundation::E_FAIL),
                    )
                })
            })?;
            let dxgi_device: IDXGIDevice = device.cast().map_err(|e| step("cast IDXGIDevice", e))?;
            let d2d_device = D2D1CreateDevice(&dxgi_device, None).map_err(|e| step("D2D1CreateDevice", e))?;
            let ctx = d2d_device
                .CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)
                .map_err(|e| step("CreateDeviceContext", e))?;
            let rt: ID2D1RenderTarget = ctx.cast().map_err(|e| step("cast ID2D1RenderTarget", e))?;
            // Resources drawn through `ctx` (path geometries, brushes) must come from
            // the factory that owns the device, otherwise EndDraw fails with
            // D2DERR_WRONG_FACTORY.
            let factory: ID2D1Factory = d2d_device
                .GetFactory()
                .map_err(|e| step("ID2D1Device::GetFactory", e))?;
            let dwrite: IDWriteFactory =
                DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).map_err(|e| step("DWriteCreateFactory", e))?;

            let dxgi_factory: IDXGIFactory2 =
                CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)).map_err(|e| step("CreateDXGIFactory2", e))?;
            let desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: px_w.max(1),
                Height: px_h.max(1),
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                Stereo: BOOL(0),
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                Scaling: DXGI_SCALING_STRETCH,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
                Flags: 0,
            };
            let swap = dxgi_factory
                .CreateSwapChainForComposition(&device, &desc, None)
                .map_err(|e| step("CreateSwapChainForComposition", e))?;
            let dcomp: IDCompositionDevice =
                DCompositionCreateDevice(&dxgi_device).map_err(|e| step("DCompositionCreateDevice", e))?;
            let target = dcomp
                .CreateTargetForHwnd(hwnd, true)
                .map_err(|e| step("CreateTargetForHwnd", e))?;
            let visual = dcomp.CreateVisual().map_err(|e| step("CreateVisual", e))?;
            visual.SetContent(&swap).map_err(|e| step("SetContent", e))?;
            target.SetRoot(&visual).map_err(|e| step("SetRoot", e))?;
            dcomp.Commit().map_err(|e| step("Commit", e))?;

            let mut g = Gfx {
                factory,
                dwrite,
                ctx,
                rt,
                swap,
                _dcomp: dcomp,
                _target: target,
                _visual: visual,
                bitmap: None,
                dpi,
                width: px_w as f32 * 96.0 / dpi,
                height: px_h as f32 * 96.0 / dpi,
                pixel: (px_w.max(1), px_h.max(1)),
                brushes: HashMap::new(),
                round: None,
                formats: HashMap::new(),
                epoch: 1,
                dbg: 0,
            };
            g.ctx.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            g.ctx.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            g.create_target()?;
            Ok(g)
        }
    }

    fn create_target(&mut self) -> WResult<()> {
        unsafe {
            self.ctx.SetTarget(None);
            self.bitmap = None;
            let surface: IDXGISurface = self.swap.GetBuffer(0)?;
            let bmp = if let Some(b) = surface_bitmap(&self.ctx, &surface, self.dpi) {
                b
            } else {
                self.ctx.CreateBitmapFromDxgiSurface(&surface, None)?
            };
            self.ctx.SetTarget(&bmp);
            self.ctx.SetDpi(self.dpi, self.dpi);
            self.bitmap = Some(bmp);
            self.epoch += 1;
            self.brushes.clear();
            Ok(())
        }
    }

    pub fn resize(&mut self, px_w: u32, px_h: u32, dpi: f32) {
        let px_w = px_w.max(1);
        let px_h = px_h.max(1);
        let dpi_changed = (dpi - self.dpi).abs() > 0.5;
        self.dpi = dpi;
        self.width = px_w as f32 * 96.0 / dpi;
        self.height = px_h as f32 * 96.0 / dpi;
        if self.pixel == (px_w, px_h) && !dpi_changed && self.bitmap.is_some() {
            return;
        }
        self.pixel = (px_w, px_h);
        unsafe {
            self.ctx.SetTarget(None);
            self.bitmap = None;
            if dpi_changed {
                let _ = self.swap.ResizeBuffers(0, 0, 0, DXGI_FORMAT_UNKNOWN, DXGI_SWAP_CHAIN_FLAG(0));
            }
            let _ = self
                .swap
                .ResizeBuffers(0, px_w, px_h, DXGI_FORMAT_UNKNOWN, DXGI_SWAP_CHAIN_FLAG(0));
        }
        let _ = self.create_target();
    }

    pub fn begin(&mut self) {
        unsafe {
            self.ctx.BeginDraw();
            let clear = D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.0,
            };
            let _ = self.ctx.Clear(Some(&clear));
        }
    }

    pub fn end(&mut self) {
        unsafe {
            let ok = self.ctx.EndDraw(None, None);
            if let Err(e) = &ok {
                if self.dbg < 12 {
                    self.dbg += 1;
                    eprintln!("gfx: EndDraw failed: {e:?}");
                }
                let _ = self.create_target();
            }
            let present = self.swap.Present(1, DXGI_PRESENT(0));
            if present.is_err() {
                if self.dbg < 12 {
                    self.dbg += 1;
                    eprintln!("gfx: Present failed: {present:?}");
                }
            }
        }
    }

    pub fn brush(&mut self, c: Rgba) -> ID2D1SolidColorBrush {
        let key = ((c.0 as u32) << 24) | ((c.1 as u32) << 16) | ((c.2 as u32) << 8) | c.3 as u32;
        if let Some(b) = self.brushes.get(&key) {
            return b.clone();
        }
        unsafe {
            let b = self
                .rt
                .CreateSolidColorBrush(&cf(c), None)
                .expect("brush");
            self.brushes.insert(key, b.clone());
            b
        }
    }

    pub fn fill_rect(&mut self, r: Rect, c: Rgba) {
        if c.3 == 0 || r.is_empty() {
            return;
        }
        let b = self.brush(c);
        unsafe {
            let _ = self.ctx.FillRectangle(&rect_f(r), &b);
        }
    }

    pub fn fill_rrect(&mut self, r: Rect, radius: f32, c: Rgba) {
        if c.3 == 0 || r.is_empty() {
            return;
        }
        let b = self.brush(c);
        let rr = rrect(r, radius);
        unsafe {
            let _ = self.ctx.FillRoundedRectangle(&rr, &b);
        }
    }

    pub fn stroke_rrect(&mut self, r: Rect, radius: f32, c: Rgba, width: f32) {
        if c.3 == 0 || r.is_empty() {
            return;
        }
        let b = self.brush(c);
        let rr = rrect(r, radius);
        unsafe {
            let _ = self.ctx.DrawRoundedRectangle(&rr, &b, width, None);
        }
    }

    pub fn stroke_rect(&mut self, r: Rect, c: Rgba, width: f32) {
        if c.3 == 0 || r.is_empty() {
            return;
        }
        let b = self.brush(c);
        unsafe {
            let _ = self.ctx.DrawRectangle(&rect_f(r), &b, width, None);
        }
    }

    pub fn line(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, c: Rgba, width: f32) {
        if c.3 == 0 {
            return;
        }
        let b = self.brush(c);
        unsafe {
            let _ = self.ctx.DrawLine(
                D2D_POINT_2F { x: x1, y: y1 },
                D2D_POINT_2F { x: x2, y: y2 },
                &b,
                width,
                None,
            );
        }
    }

    /// Straight stroke with round ends, for marks that must not show a corner:
    /// the close button's cross, drawn as two clean arms.
    pub fn line_round(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, c: Rgba, width: f32) {
        if c.3 == 0 {
            return;
        }
        if self.round.is_none() {
            unsafe {
                self.round = self
                    .factory
                    .CreateStrokeStyle(
                        &D2D1_STROKE_STYLE_PROPERTIES {
                            startCap: D2D1_CAP_STYLE_ROUND,
                            endCap: D2D1_CAP_STYLE_ROUND,
                            dashCap: D2D1_CAP_STYLE_ROUND,
                            lineJoin: D2D1_LINE_JOIN_ROUND,
                            miterLimit: 10.0,
                            dashStyle: D2D1_DASH_STYLE_SOLID,
                            dashOffset: 0.0,
                        },
                        None,
                    )
                    .ok();
            }
        }
        let style = self.round.clone();
        let b = self.brush(c);
        unsafe {
            let _ = self.ctx.DrawLine(
                D2D_POINT_2F { x: x1, y: y1 },
                D2D_POINT_2F { x: x2, y: y2 },
                &b,
                width,
                style.as_ref(),
            );
        }
    }

    pub fn fill_circle(&mut self, cx: f32, cy: f32, radius: f32, c: Rgba) {
        let b = self.brush(c);
        let e = D2D1_ELLIPSE {
            point: D2D_POINT_2F { x: cx, y: cy },
            radiusX: radius,
            radiusY: radius,
        };
        unsafe {
            let _ = self.ctx.FillEllipse(&e, &b);
        }
    }

    /// Stroked circle with the given line width (the share mark's nodes).
    pub fn ring(&mut self, cx: f32, cy: f32, radius: f32, c: Rgba, width: f32) {
        if c.3 == 0 || radius <= 0.0 {
            return;
        }
        let b = self.brush(c);
        let e = D2D1_ELLIPSE {
            point: D2D_POINT_2F { x: cx, y: cy },
            radiusX: radius,
            radiusY: radius,
        };
        unsafe {
            let _ = self.ctx.DrawEllipse(&e, &b, width, None);
        }
    }

    pub fn clip(&mut self, r: Rect) {
        unsafe {
            let _ = self
                .ctx
                .PushAxisAlignedClip(&rect_f(r), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        }
    }

    pub fn unclip(&mut self) {
        unsafe {
            self.ctx.PopAxisAlignedClip();
        }
    }

    pub fn text_format(
        &mut self,
        family: &str,
        size: f32,
        bold: bool,
        italic: bool,
        wrap: bool,
        align: u8,
    ) -> IDWriteTextFormat {
        let key = FormatKey {
            family: family.to_string(),
            size10: (size * 10.0).round() as i32,
            bold,
            italic,
            wrap,
            align,
        };
        if let Some(f) = self.formats.get(&key) {
            return f.clone();
        }
        unsafe {
            let fam = windows::core::HSTRING::from(family);
            let f = self
                .dwrite
                .CreateTextFormat(
                    &fam,
                    None,
                    if bold {
                        DWRITE_FONT_WEIGHT_BOLD
                    } else {
                        DWRITE_FONT_WEIGHT_NORMAL
                    },
                    if italic {
                        DWRITE_FONT_STYLE_ITALIC
                    } else {
                        DWRITE_FONT_STYLE_NORMAL
                    },
                    DWRITE_FONT_STRETCH_NORMAL,
                    size.max(1.0),
                    &windows::core::HSTRING::new(),
                )
                .expect("text format");
            let _ = f.SetWordWrapping(if wrap {
                DWRITE_WORD_WRAPPING_WRAP
            } else {
                DWRITE_WORD_WRAPPING_NO_WRAP
            });
            let _ = f.SetTextAlignment(match align {
                1 => DWRITE_TEXT_ALIGNMENT_CENTER,
                2 => DWRITE_TEXT_ALIGNMENT_TRAILING,
                _ => DWRITE_TEXT_ALIGNMENT_LEADING,
            });
            let _ = f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
            self.formats.insert(key, f.clone());
            f
        }
    }

    pub fn draw_text(
        &mut self,
        text: &str,
        r: Rect,
        family: &str,
        size: f32,
        bold: bool,
        italic: bool,
        color: Rgba,
        align: u8,
    ) {
        if text.is_empty() || color.3 == 0 || r.is_empty() {
            return;
        }
        let fmt = self.text_format(family, size, bold, italic, false, align);
        let brush = self.brush(color);
        let utf16: Vec<u16> = text.encode_utf16().collect();
        unsafe {
            let _ = self.ctx.DrawText(
                &utf16,
                &fmt,
                &rect_f(r),
                &brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }
    }

    pub fn draw_text_wrapped(
        &mut self,
        text: &str,
        r: Rect,
        family: &str,
        size: f32,
        bold: bool,
        italic: bool,
        color: Rgba,
    ) {
        if text.is_empty() || color.3 == 0 || r.is_empty() {
            return;
        }
        let fmt = self.text_format(family, size, bold, italic, true, 0);
        let brush = self.brush(color);
        let utf16: Vec<u16> = text.encode_utf16().collect();
        unsafe {
            let _ = self.ctx.DrawText(
                &utf16,
                &fmt,
                &rect_f(r),
                &brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }
    }

    /// Width/height of a single line of text.
    pub fn measure_text(
        &mut self,
        text: &str,
        family: &str,
        size: f32,
        bold: bool,
        italic: bool,
    ) -> (f32, f32) {
        if text.is_empty() {
            return (0.0, size * 1.3);
        }
        let fmt = self.text_format(family, size, bold, italic, false, 0);
        let utf16: Vec<u16> = text.encode_utf16().collect();
        unsafe {
            match self.dwrite.CreateTextLayout(&utf16, &fmt, 100000.0, 100000.0) {
                Ok(l) => {
                    let mut m = DWRITE_TEXT_METRICS::default();
                    if l.GetMetrics(&mut m).is_ok() {
                        (m.widthIncludingTrailingWhitespace, m.height)
                    } else {
                        (text.len() as f32 * size * 0.5, size * 1.3)
                    }
                }
                Err(_) => (text.len() as f32 * size * 0.5, size * 1.3),
            }
        }
    }

    pub fn system_families(&self) -> Vec<String> {
        unsafe {
            let mut coll: Option<IDWriteFontCollection> = None;
            if self
                .dwrite
                .GetSystemFontCollection(&mut coll, BOOL(0))
                .is_err()
            {
                return default_families();
            }
            let Some(coll) = coll else {
                return default_families();
            };
            let n = coll.GetFontFamilyCount();
            let mut v = Vec::with_capacity(n as usize);
            for i in 0..n {
                let Ok(fam) = coll.GetFontFamily(i) else {
                    continue;
                };
                let Ok(names) = fam.GetFamilyNames() else {
                    continue;
                };
                let Ok(len) = names.GetStringLength(0) else {
                    continue;
                };
                let mut buf = vec![0u16; len as usize + 1];
                if names.GetString(0, &mut buf).is_ok() {
                    let s = String::from_utf16_lossy(&buf[..len as usize]);
                    if !s.is_empty() && !s.starts_with('@') {
                        v.push(s);
                    }
                }
            }
            v.sort_by(|a, b| a.to_lowercase().cmp(&b.to_lowercase()));
            v.dedup();
            if v.is_empty() {
                default_families()
            } else {
                v
            }
        }
    }

    pub fn create_solid(&mut self, c: Rgba) -> Option<ID2D1SolidColorBrush> {
        unsafe { self.rt.CreateSolidColorBrush(&cf(c), None).ok() }
    }
}

pub fn default_families() -> Vec<String> {
    [
        "Segoe UI Variable Text",
        "Segoe UI",
        "Calibri",
        "Cambria",
        "Candara",
        "Consolas",
        "Constantia",
        "Corbel",
        "Courier New",
        "Georgia",
        "Segoe UI Variable Display",
        "Tahoma",
        "Times New Roman",
        "Trebuchet MS",
        "Verdana",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect()
}
