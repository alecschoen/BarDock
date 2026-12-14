//! The one Direct3D/Direct2D device every composition surface of the UI layer is drawn with.

use std::cell::RefCell;

use windows::core::{Interface, Result};
use windows::Graphics::DirectX::{DirectXAlphaMode, DirectXPixelFormat};
use windows::Graphics::SizeInt32;
use windows::UI::Composition::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::Common::{D2D1_COLOR_F, D2D_RECT_F};
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::System::WinRT::Composition::*;

use crate::gfx::{Canvas, Gfx};

thread_local! {
    static DEVICE: RefCell<Option<CompositionGraphicsDevice>> = const { RefCell::new(None) };
    /// The Direct3D device under DEVICE, kept to notice when it's lost.
    static D3D: RefCell<Option<ID3D11Device>> = const { RefCell::new(None) };
}

/// The graphics card, or WARP (Direct3D in software) with BDRS_D3D=warp or when there's no card.
pub fn d3d_device() -> Result<ID3D11Device> {
    let warp = std::env::var("BDRS_D3D").map(|v| v.eq_ignore_ascii_case("warp")).unwrap_or(false);
    let kinds = if warp { vec![D3D_DRIVER_TYPE_WARP] } else { vec![D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP] };
    let mut last = Err(windows::core::Error::from(E_FAIL));
    for k in kinds {
        let mut dev = None;
        // SAFETY: `dev` is a local Option for the new device to land in; no adapter, feature-level list or other pointers are passed.
        let r = unsafe { D3D11CreateDevice(None, k, HMODULE::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut dev), None, None) };
        match r { Ok(()) => return Ok(dev.unwrap()), Err(e) => last = Err(e) }
    }
    last
}

/// The shared composition graphics device (made on first use).
pub fn device(g: &Gfx) -> Result<CompositionGraphicsDevice> {
    if let Some(d) = DEVICE.with(|d| d.borrow().clone()) { return Ok(d); }
    // SAFETY: the Direct3D device is new, and the factory and compositor are the Gfx's own, alive for the call; what comes back is an owned device that DEVICE keeps.
    let (d, d3d) = unsafe {
        let d3d = d3d_device()?;
        let d2d = g.factory.CreateDevice(&d3d.cast::<IDXGIDevice>()?)?;
        (g.compositor.cast::<ICompositorInterop>()?.CreateGraphicsDevice(&d2d)?, d3d)
    };
    DEVICE.with(|x| *x.borrow_mut() = Some(d.clone()));
    D3D.with(|x| *x.borrow_mut() = Some(d3d));
    Ok(d)
}

/// Whether a Direct3D device was lost (a driver update, a GPU reset, some wake-ups).
pub fn lost(d3d: &ID3D11Device) -> bool {
    // SAFETY: `d3d` is a live device the caller holds; the call only reads its state.
    unsafe { d3d.GetDeviceRemovedReason() }.is_err()
}

/// Put a graphics device back on a new Direct3D device after the old one was lost. The device's surfaces stay but
/// their pixels are gone: draw them again.
pub fn replace(g: &Gfx, device: &CompositionGraphicsDevice) -> Result<ID3D11Device> {
    // SAFETY: the Direct3D device is new, the factory is the Gfx's own, and `device` is a live graphics device the
    // caller holds; it keeps its own reference to the new Direct2D device.
    unsafe {
        let d3d = d3d_device()?;
        let d2d = g.factory.CreateDevice(&d3d.cast::<IDXGIDevice>()?)?;
        device.cast::<ICompositionGraphicsDeviceInterop>()?.SetRenderingDevice(&d2d)?;
        Ok(d3d)
    }
}

/// If the shared device was lost, replace it; true when it was, and every panel must be drawn again.
pub fn recover(g: &Gfx) -> bool {
    let gone = D3D.with(|d| d.borrow().as_ref().map(lost).unwrap_or(false));
    if !gone { return false; }
    let Some(dev) = DEVICE.with(|d| d.borrow().clone()) else { return false };
    match replace(g, &dev) {
        Ok(d3d) => { D3D.with(|x| *x.borrow_mut() = Some(d3d)); crate::log("graphics device lost; replaced"); true }
        Err(e) => { crate::log(&format!("graphics device lost; replacing failed: {e}")); false }
    }
}

/// A new drawing surface, w × h device pixels.
pub fn surface(g: &Gfx, w: i32, h: i32) -> Result<CompositionDrawingSurface> {
    device(g)?.CreateDrawingSurface2(
        SizeInt32 { Width: w.max(1), Height: h.max(1) },
        DirectXPixelFormat::B8G8R8A8UIntNormalized,
        DirectXAlphaMode::Premultiplied,
    )
}

/// Draw the whole of a surface: `f` gets a canvas cleared to transparent, in DIPs at `scale` device pixels each.
pub fn draw(g: &Gfx, s: &CompositionDrawingSurface, scale: f32, f: impl FnOnce(&Canvas)) -> Result<()> {
    // SAFETY: `s` is a drawing surface of our own graphics device; the context BeginDraw hands back is drawn into only until the EndDraw at the end, and the brush and canvas made from it don't outlive this call.
    unsafe {
        let interop: ICompositionDrawingSurfaceInterop = s.cast()?;
        let mut off = POINT::default();
        let dc: ID2D1DeviceContext = interop.BeginDraw(None, &mut off)?;
        // Whatever fails in between, the draw is ended: a surface left mid-draw refuses the next one.
        let drawn = (|| -> Result<()> {
            dc.SetDpi(96.0 * scale, 96.0 * scale);
            dc.SetTransform(&crate::path::translate(off.x as f32 / scale, off.y as f32 / scale));
            dc.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            dc.Clear(Some(&D2D1_COLOR_F::default()));
            let brush = dc.CreateSolidColorBrush(&D2D1_COLOR_F::default(), None)?;
            let rt: ID2D1RenderTarget = dc.cast()?;
            f(&Canvas::on(g, &rt, Some(&dc), &brush));
            Ok(())
        })();
        let ended = interop.EndDraw();
        drawn?;
        ended
    }
}

/// Draw part of a surface (`part`, in its pixels): what's outside it keeps its pixels. `f` draws in DIPs from the
/// surface's top-left, as `draw`; only what falls inside `part` is cleared and kept.
pub fn draw_part(g: &Gfx, s: &CompositionDrawingSurface, scale: f32, part: RECT, f: impl FnOnce(&Canvas)) -> Result<()> {
    if part.right <= part.left || part.bottom <= part.top { return Ok(()); }
    // SAFETY: as in `draw`; the update rectangle is a local, and the clip pushed here is popped before EndDraw, so
    // nothing outside our own part of the (shared) surface is touched.
    unsafe {
        let interop: ICompositionDrawingSurfaceInterop = s.cast()?;
        let mut off = POINT::default();
        let dc: ID2D1DeviceContext = interop.BeginDraw(Some(&part), &mut off)?;
        let drawn = (|| -> Result<()> {
            dc.SetDpi(96.0 * scale, 96.0 * scale);
            dc.SetTransform(&crate::path::translate(0.0, 0.0));
            let (w, h) = ((part.right - part.left) as f32, (part.bottom - part.top) as f32);
            let clip = D2D_RECT_F { left: off.x as f32 / scale, top: off.y as f32 / scale, right: (off.x as f32 + w) / scale, bottom: (off.y as f32 + h) / scale };
            dc.PushAxisAlignedClip(&clip, D2D1_ANTIALIAS_MODE_ALIASED);
            dc.Clear(Some(&D2D1_COLOR_F::default()));
            dc.SetTransform(&crate::path::translate((off.x - part.left) as f32 / scale, (off.y - part.top) as f32 / scale));
            dc.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let brush = dc.CreateSolidColorBrush(&D2D1_COLOR_F::default(), None)?;
            let rt: ID2D1RenderTarget = dc.cast()?;
            f(&Canvas::on(g, &rt, Some(&dc), &brush));
            dc.SetTransform(&crate::path::translate(0.0, 0.0));
            dc.PopAxisAlignedClip();
            Ok(())
        })();
        let ended = interop.EndDraw();
        drawn?;
        ended
    }
}

/// Make a surface a new size (its content is then undefined: draw it again).
pub fn resize(s: &CompositionDrawingSurface, w: i32, h: i32) -> Result<()> {
    // SAFETY: `s` is a live drawing surface the caller holds, and a resize asks for nothing but the size.
    unsafe { s.cast::<ICompositionDrawingSurfaceInterop>()?.Resize(SIZE { cx: w.max(1), cy: h.max(1) }) }
}

/// A brush showing a surface pixel for pixel.
pub fn brush(g: &Gfx, s: &CompositionDrawingSurface) -> Result<CompositionSurfaceBrush> {
    let b = g.compositor.CreateSurfaceBrushWithSurface(&s.cast::<ICompositionSurface>()?)?;
    b.SetStretch(CompositionStretch::None)?;
    b.SetHorizontalAlignmentRatio(0.0)?;
    b.SetVerticalAlignmentRatio(0.0)?;
    b.SetBitmapInterpolationMode(CompositionBitmapInterpolationMode::NearestNeighbor)?;
    Ok(b)
}
