//! The top bar's window: what's drawn and the glass under it, as composition visuals in one window, so the two
//! change in the same frame. The glass is the host backdrop brush (the blur) seen through a mask that's drawn with
//! Direct2D, so its edges are smoothed as the shapes drawn over it are (a clip's edge isn't: it steps).
//!
//! Before, the drawing went to a layered window and the glass to a window below it, and Windows showed the glass
//! a frame after the drawing; its shape was cut from whole-pixel rows. Clicks went through wherever the layered
//! window was see-through; here the window's region says where the bar takes them.

use std::cell::RefCell;

use windows::core::{h, implement, Error, Interface, Result, GUID, HSTRING, PCWSTR};
use windows::Foundation::IPropertyValue;
use windows::Graphics::Effects::{IGraphicsEffect, IGraphicsEffect_Impl, IGraphicsEffectSource, IGraphicsEffectSource_Impl};
use windows::Win32::Graphics::Direct2D::CLSID_D2D1AlphaMask;
use windows::Win32::System::WinRT::Graphics::Direct2D::{IGraphicsEffectD2D1Interop, IGraphicsEffectD2D1Interop_Impl, GRAPHICS_EFFECT_PROPERTY_MAPPING};
use windows::Foundation::Numerics::Vector2;
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::ID2D1Geometry;
use windows::Win32::Graphics::Gdi::{CombineRgn, CreateRectRgn, DeleteObject, SetWindowRgn, HRGN, RGN_OR};
use windows::Win32::System::WinRT::Composition::ICompositorDesktopInterop;

use crate::gfx::{BlurPx, Canvas, Gfx, Rgba};
use crate::ui::gpu;

/// A piece of glass: a rounded rectangle in the surface's pixels, or path data in DIPs; each with its opacity.
pub enum Glass {
    Px(BlurPx),
    Path(String, f32),
}

pub struct BarSurface {
    pub hwnd: HWND,
    _target: DesktopWindowTarget,
    glass: SpriteVisual,
    sprite: SpriteVisual,
    content: CompositionDrawingSurface,
    mask: CompositionDrawingSurface,
    /// The window, in screen pixels (the surfaces are as wide, and as tall as the bar ever gets).
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    sw: i32,
    sh: i32,
    /// The window's region as last set (None: all of the window).
    rgn: Option<Option<Vec<[i32; 4]>>>,
    /// The content's and the mask's surfaces are new (made or resized): their first draw has to cover all of them.
    fresh: [bool; 2],
}

const WHITE: Rgba = Rgba(255, 255, 255, 255);

impl BarSurface {
    /// `hwnd` is a no-redirection-bitmap window with the host backdrop brush allowed; `sh` the surfaces' height.
    pub fn new(g: &Gfx, hwnd: HWND, x: i32, y: i32, w: i32, h: i32, sh: i32) -> Result<BarSurface> {
        // SAFETY: `hwnd` is the bar's own window, made for this surface; a window takes one desktop target, made
        // here once and kept for the surface's life. The visuals and brushes are new objects of the Gfx's compositor.
        unsafe {
            let interop: ICompositorDesktopInterop = g.compositor.cast()?;
            let target = interop.CreateDesktopWindowTarget(hwnd, false)?;
            let root = g.compositor.CreateContainerVisual()?;
            target.SetRoot(&root)?;
            let content = gpu::surface(g, w, sh)?;
            let mask = gpu::surface(g, w, sh)?;
            // (A mask brush won't take the backdrop brush as its source; an effect brush will.)
            let effect: IGraphicsEffect = AlphaMask {
                name: RefCell::new(HSTRING::from("glass")),
                sources: [CompositionEffectSourceParameter::Create(h!("backdrop"))?.cast()?, CompositionEffectSourceParameter::Create(h!("mask"))?.cast()?],
            }.into();
            let eb = g.compositor.CreateEffectFactory(&effect)?.CreateBrush()?;
            eb.SetSourceParameter(h!("backdrop"), &g.backdrop_brush())?;
            eb.SetSourceParameter(h!("mask"), &gpu::brush(g, &mask)?)?;
            let glass = g.compositor.CreateSpriteVisual()?;
            glass.SetBrush(&eb)?;
            let sprite = g.compositor.CreateSpriteVisual()?;
            sprite.SetBrush(&gpu::brush(g, &content)?)?;
            for v in [&glass, &sprite] { v.SetSize(Vector2 { X: w as f32, Y: sh as f32 })?; }
            root.Children()?.InsertAtTop(&glass)?;
            root.Children()?.InsertAtTop(&sprite)?;
            Ok(BarSurface { hwnd, _target: target, glass, sprite, content, mask, x, y, w, h, sw: w, sh, rgn: None, fresh: [true; 2] })
        }
    }

    /// New surface sizes (the screen or its scale changed); their pixels are drawn again on the next frame.
    pub fn resize(&mut self, w: i32, sh: i32) {
        if (w, sh) == (self.sw, self.sh) { return; }
        let _ = gpu::resize(&self.content, w, sh);
        let _ = gpu::resize(&self.mask, w, sh);
        for v in [&self.glass, &self.sprite] { let _ = v.SetSize(Vector2 { X: w as f32, Y: sh as f32 }); }
        self.sw = w;
        self.sh = sh;
        self.fresh = [true; 2];
    }

    /// Draw a frame: the content (`f`, in the surface's pixels, which hands back the glass under it and anything else
    /// that takes clicks, in DIPs), then the glass; both show together. `show` false hides the glass (blur off).
    /// The window takes clicks inside the glass and those rectangles, or anywhere in it with `whole` (while things
    /// move, so a region a frame behind never cuts into them).
    pub fn draw(&mut self, g: &Gfx, scale: f32, f: impl FnOnce(&Canvas) -> (Vec<Glass>, Vec<[f32; 4]>), show: bool, whole: bool) -> Result<()> {
        // Only the rows the window shows (more while the island is open), but all of a new surface.
        let rows = |fresh: bool| if fresh { self.sh } else { self.h.clamp(1, self.sh) };
        let part = RECT { left: 0, top: 0, right: self.sw, bottom: rows(self.fresh[0]) };
        let mut out = None;
        gpu::draw_part(g, &self.content, 1.0, part, |c| out = Some(f(c))).inspect_err(|e| crate::log(&format!("top bar: content {part:?} of {}x{}: {e}", self.sw, self.sh)))?;
        self.fresh[0] = false;
        let (glass, extra) = out.unwrap_or_default();
        if show {
            let part = RECT { bottom: rows(self.fresh[1]), ..part };
            gpu::draw_part(g, &self.mask, 1.0, part, |c| {
                for p in &glass {
                    match p {
                        Glass::Px(b) => {
                            if b.w <= 0.0 || b.h <= 0.0 || b.opacity <= 0.0 { continue; }
                            let lim = (b.w.min(b.h) / 2.0).max(0.0);
                            c.fill_round2(b.x, b.y, b.w, b.h, b.r_top.min(lim), b.r_bottom.min(lim), WHITE.alpha(b.opacity));
                        }
                        Glass::Path(d, o) => if *o > 0.0 { c.offset(0.0, 0.0, scale, || c.path_once(d, Some(WHITE.alpha(*o)), None)) },
                    }
                }
            }).inspect_err(|e| crate::log(&format!("top bar: glass {part:?}: {e}")))?;
            self.fresh[1] = false;
        }
        let _ = self.glass.SetIsVisible(show);
        self.set_region(g, scale, &glass, &extra, whole);
        Ok(())
    }

    /// Draw only part of the content again (`part`, in its pixels): the equalizer's ticks. False when it can't
    /// (a new surface has to be drawn whole first).
    pub fn draw_part(&self, g: &Gfx, part: RECT, f: impl FnOnce(&Canvas)) -> Result<bool> {
        if self.fresh[0] { return Ok(false); }
        let r = RECT { left: part.left.max(0), top: part.top.max(0), right: part.right.min(self.sw), bottom: part.bottom.min(self.h.min(self.sh)) };
        gpu::draw_part(g, &self.content, 1.0, r, f).map(|_| true)
    }

    fn set_region(&mut self, g: &Gfx, scale: f32, shapes: &[Glass], extra: &[[f32; 4]], whole: bool) {
        let want = if whole { None } else {
            let m = 1.0;
            let mut rects: Vec<[i32; 4]> = Vec::new();
            let mut add = |l: f32, t: f32, r: f32, b: f32| if r > l && b > t {
                rects.push([(l - m).floor() as i32, (t - m).floor().max(0.0) as i32, (r + m).ceil() as i32, (b + m).ceil() as i32]);
            };
            for p in shapes {
                match p {
                    Glass::Px(b) => if b.opacity > 0.005 { add(b.x, b.y, b.x + b.w, b.y + b.h) },
                    Glass::Path(d, o) => if *o > 0.005 {
                        if let Some(r) = bounds(g, d) { add(r[0] * scale, r[1] * scale, r[2] * scale, r[3] * scale); }
                    },
                }
            }
            for e in extra { add(e[0] * scale, e[1] * scale, (e[0] + e[2]) * scale, (e[1] + e[3]) * scale); }
            Some(rects)
        };
        if self.rgn.as_ref() == Some(&want) { return; }
        // SAFETY: the regions are made and combined here and `part` deleted once used; `rgn` goes to our own
        // window, which owns it from then on (a null region gives the window back all of itself).
        unsafe {
            match &want {
                None => { SetWindowRgn(self.hwnd, HRGN::default(), false); }
                Some(rects) => {
                    let rgn = CreateRectRgn(0, 0, 0, 0);
                    for r in rects {
                        let part = CreateRectRgn(r[0], r[1], r[2], r[3]);
                        CombineRgn(rgn, rgn, part, RGN_OR);
                        let _ = DeleteObject(part);
                    }
                    SetWindowRgn(self.hwnd, rgn, false);
                }
            }
        }
        self.rgn = Some(want);
    }
}

/// A path's bounds, in DIPs: left, top, right, bottom.
fn bounds(g: &Gfx, d: &str) -> Option<[f32; 4]> {
    let geo: ID2D1Geometry = crate::path::geometry(&g.factory, d, 1.0).ok()?;
    // SAFETY: `geo` was just made by the Gfx's factory; no transform is passed.
    let r = unsafe { geo.GetBounds(None) }.ok()?;
    Some([r.left, r.top, r.right, r.bottom])
}

/// Direct2D's alpha mask effect, as the compositor takes effects (Win2D's AlphaMaskEffect): its first source
/// shown where its second is opaque, as much as it is.
#[implement(IGraphicsEffect, IGraphicsEffectSource, IGraphicsEffectD2D1Interop)]
struct AlphaMask {
    name: RefCell<HSTRING>,
    sources: [IGraphicsEffectSource; 2],
}

impl IGraphicsEffect_Impl for AlphaMask_Impl {
    fn Name(&self) -> Result<HSTRING> { Ok(self.name.borrow().clone()) }
    fn SetName(&self, name: &HSTRING) -> Result<()> { *self.name.borrow_mut() = name.clone(); Ok(()) }
}

impl IGraphicsEffectSource_Impl for AlphaMask_Impl {}

impl IGraphicsEffectD2D1Interop_Impl for AlphaMask_Impl {
    fn GetEffectId(&self) -> Result<GUID> { Ok(CLSID_D2D1AlphaMask) }
    fn GetNamedPropertyMapping(&self, _name: &PCWSTR, _index: *mut u32, _mapping: *mut GRAPHICS_EFFECT_PROPERTY_MAPPING) -> Result<()> { Err(Error::from(E_INVALIDARG)) }
    fn GetPropertyCount(&self) -> Result<u32> { Ok(0) }
    fn GetProperty(&self, _index: u32) -> Result<IPropertyValue> { Err(Error::from(E_BOUNDS)) }
    fn GetSource(&self, index: u32) -> Result<IGraphicsEffectSource> { self.sources.get(index as usize).cloned().ok_or_else(|| Error::from(E_BOUNDS)) }
    fn GetSourceCount(&self) -> Result<u32> { Ok(self.sources.len() as u32) }
}
