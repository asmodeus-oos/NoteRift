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
        