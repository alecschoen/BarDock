//! The dock as composition visuals: Windows' compositor (DWM) draws it, on the graphics card where there is one.
//! Every piece (an icon at one size, a label, a folder half open) is drawn once with Direct2D into a surface at the
//! exact whole-pixel size it's shown at; a frame only moves visuals and points them at the surface for what they
//! show. Nothing is redrawn while the dock magnifies, so the work per frame is a few dozen numbers.

use std::collections::{HashMap, HashSet};
use std::hash::Hash;

use windows::core::{Interface, Result};
use windows::Foundation::Numerics::{Vector2, Vector3};
use windows::Graphics::DirectX::{DirectXAlphaMode, DirectXPixelFormat};
use windows::Graphics::SizeInt32;
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::WinRT::Composition::*;

use crate::gfx::{Canvas, Gfx, Rgba};

/// What a visual shows: drawn once per distinct value.
pub trait Look: Hash + Eq + Clone {
    /// Shown scaled (a fan's file growing): smooth scaling rather than pixel for pixel.
    fn smooth(&self) -> bool { false }
    /// Only for a moment (a folder half open): dropped as soon as it isn't shown.
    fn transient(&self) -> bool { false }
}

/// One visual this frame, in window pixels. `rot` (degrees) and `scale` turn and size it about `pivot`.
#[derive(Clone, PartialEq)]
pub struct Sprite<L: Look> {
    pub look: L,
    pub x: f32,
    pub y: f32,
    pub w: i32,
    pub h: i32,
    pub opacity: f32,
    pub rot: f32,
    pub scale: f32,
    pub pivot: (f32, f32),
}

impl<L: Look> Sprite<L> {
    pub fn at(look: L, x: f32, y: f32, w: i32, h: i32) -> Sprite<L> { Sprite { look, x, y, w, h, opacity: 1.0, rot: 0.0, scale: 1.0, pivot: (0.0, 0.0) } }
}

pub struct CompDock<L: Look> {
    device: CompositionGraphicsDevice,
    _target: DesktopWindowTarget,
    d3d: ID3D11Device,
    hwnd: HWND,
    root: ContainerVisual,
    panel: SpriteVisual,
    panel_key: (i32, i32, Rgba, Rgba),
    pool: Vec<(SpriteVisual, Option<Sprite<L>>)>,
    brushes: HashMap<L, CompositionBrush>,
    region: Vec<RECT>,
}

impl<L: Look> CompDock<L> {
    pub fn new(g: &Gfx, hwnd: HWND) -> Result<CompDock<L>> {
        // SAFETY: `hwnd` is the dock's own window, which outlives the CompDock made for it; everything else is made here from the Gfx's live factory and compositor and kept in the CompDock.
        unsafe {
            let d3d = crate::ui::gpu::d3d_device()?;
            let d2d = g.factory.CreateDevice(&d3d.cast::<IDXGIDevice>()?)?;
            let device = g.compositor.cast::<ICompositorInterop>()?.CreateGraphicsDevice(&d2d)?;
            let target: DesktopWindowTarget = g.compositor.cast::<ICompositorDesktopInterop>()?.CreateDesktopWindowTarget(hwnd, true)?;
            let root = g.compositor.CreateContainerVisual()?;
            target.SetRoot(&root)?;
            let panel = g.compositor.CreateSpriteVisual()?;
            panel.SetIsVisible(false)?;
            root.Children()?.InsertAtBottom(&panel)?;
            Ok(CompDock { device, d3d, _target: target, hwnd, root, panel, panel_key: (0, 0, Rgba(0, 0, 0, 0), Rgba(0, 0, 0, 0)), pool: Vec::new(), brushes: HashMap::new(), region: Vec::new() })
        }
    }

    /// A w × h surface drawn once by `f`, as a brush showing it.
    fn draw(g: &Gfx, device: &CompositionGraphicsDevice, w: i32, h: i32, smooth: bool, f: impl FnOnce(&Canvas, &ID2D1RenderTarget)) -> Result<CompositionSurfaceBrush> {
        // SAFETY: the surface is new from our own graphics device; the context BeginDraw hands back is drawn into only until the EndDraw below, and the brush and canvas made from it don't outlive this call.
        unsafe {
            let surface = device.CreateDrawingSurface2(
                SizeInt32 { Width: w.max(1), Height: h.max(1) },
                DirectXPixelFormat::B8G8R8A8UIntNormalized,
                DirectXAlphaMode::Premultiplied,
            )?;
            let interop: ICompositionDrawingSurfaceInterop = surface.cast()?;
            let mut off = POINT::default();
            let dc: ID2D1DeviceContext = interop.BeginDraw(None, &mut off)?;
            // Whatever fails in between, the draw is ended: a surface left mid-draw refuses the next one.
            let drawn = (|| -> Result<()> {
                dc.SetDpi(96.0, 96.0);
                dc.SetTransform(&crate::path::translate(off.x as f32, off.y as f32));
                dc.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
                dc.Clear(Some(&D2D1_COLOR_F::default()));
                let brush = dc.CreateSolidColorBrush(&D2D1_COLOR_F::default(), None)?;
                let rt: ID2D1RenderTarget = dc.cast()?;
                f(&Canvas::on(g, &rt, Some(&dc), &brush), &rt);
                Ok(())
            })();
            let ended = interop.EndDraw();
            drawn?;
            ended?;
            let b = g.compositor.CreateSurfaceBrushWithSurface(&surface.cast::<ICompositionSurface>()?)?;
            b.SetStretch(CompositionStretch::Fill)?;
            b.SetBitmapInterpolationMode(if smooth { CompositionBitmapInterpolationMode::Linear } else { CompositionBitmapInterpolationMode::NearestNeighbor })?;
            Ok(b)
        }
    }

    /// The panel behind the icons: its rounded ends drawn once, the middle stretched (a nine-grid), so any width has
    /// the pixels a full redraw would give.
    pub fn panel_look(&mut self, g: &Gfx, h: i32, radius: i32, bg: Rgba, edge: Rgba) -> Result<()> {
        if self.panel_key == (h, radius, bg, edge) { return Ok(()); }
        self.panel_key = (h, radius, bg, edge);
        {
            let inset = radius + 2;
            let pw = 2 * inset + 1;
            let r = radius as f32;
            let pb = Self::draw(g, &self.device, pw, h, false, |c, _| {
                c.fill_round(0.0, 0.0, pw as f32, h as f32, r, bg);
                c.edge_round(0.0, 0.0, pw as f32, h as f32, r, edge);
            })?;
            let nine = g.compositor.CreateNineGridBrush()?;
            nine.SetSource(&pb.cast::<CompositionBrush>()?)?;
            nine.SetInsetsWithValues(inset as f32, 0.0, inset as f32, 0.0)?;
            self.panel.SetBrush(&nine.cast::<CompositionBrush>()?)?;
        }
        Ok(())
    }

    /// Show a frame: the panel (x, y, w, h in pixels, or None), then the sprites bottom to top. Looks not seen before
    /// are drawn by `paint(look, canvas, target, w, h)`.
    pub fn apply(&mut self, g: &Gfx, panel: Option<(f32, f32, f32, f32)>, sprites: &[Sprite<L>], paint: &mut dyn FnMut(&L, &Canvas, &ID2D1RenderTarget, i32, i32)) -> Result<()> {
        {
            match panel {
                Some((x, y, w, h)) => {
                    self.panel.SetOffset(Vector3 { X: x, Y: y, Z: 0.0 })?;
                    self.panel.SetSize(Vector2 { X: w, Y: h })?;
                    self.panel.SetIsVisible(true)?;
                }
                None => self.panel.SetIsVisible(false)?,
            }
            while self.pool.len() < sprites.len() {
                let v = g.compositor.CreateSpriteVisual()?;
                self.root.Children()?.InsertAtTop(&v)?;
                self.pool.push((v, None));
            }
            for (k, s) in sprites.iter().enumerate() {
                if !self.brushes.contains_key(&s.look) {
                    let look = s.look.clone();
                    let b = Self::draw(g, &self.device, s.w, s.h, look.smooth(), |c, rt| paint(&look, c, rt, s.w, s.h))?;
                    self.brushes.insert(look, b.cast()?);
                }
                let (v, shown) = &mut self.pool[k];
                let old = shown.take();
                if old.as_ref().map(|o| o.look != s.look).unwrap_or(true) { v.SetBrush(&self.brushes[&s.look])?; }
                if old.as_ref().map(|o| (o.x, o.y) != (s.x, s.y)).unwrap_or(true) { v.SetOffset(Vector3 { X: s.x, Y: s.y, Z: 0.0 })?; }
                if old.as_ref().map(|o| (o.w, o.h) != (s.w, s.h)).unwrap_or(true) { v.SetSize(Vector2 { X: s.w as f32, Y: s.h as f32 })?; }
                if old.as_ref().map(|o| o.opacity != s.opacity).unwrap_or(true) { v.SetOpacity(s.opacity)?; }
                if old.as_ref().map(|o| (o.rot, o.scale, o.pivot, o.x, o.y) != (s.rot, s.scale, s.pivot, s.x, s.y)).unwrap_or(true) {
                    v.SetCenterPoint(Vector3 { X: s.pivot.0 - s.x, Y: s.pivot.1 - s.y, Z: 0.0 })?;
                    v.SetRotationAngleInDegrees(s.rot)?;
                    v.SetScale(Vector3 { X: s.scale, Y: s.scale, Z: 1.0 })?;
                }
                if old.is_none() { v.SetIsVisible(true)?; }
                *shown = Some(s.clone());
            }
            for (v, shown) in self.pool.iter_mut().skip(sprites.len()) {
                if shown.take().is_some() { v.SetIsVisible(false)?; v.SetBrush(None)?; }
            }
            // Passing looks go as soon as they're not on screen.
            if self.brushes.keys().any(|l| l.transient()) {
                let now: HashSet<&L> = sprites.iter().map(|s| &s.look).collect();
                self.brushes.retain(|l, _| !l.transient() || now.contains(l));
            }
        }
        Ok(())
    }

    /// If the Direct3D device was lost, move to a new one and forget every drawn look; true when it was, and the
    /// dock must show a frame again.
    pub fn recover(&mut self, g: &Gfx) -> bool {
        if !crate::ui::gpu::lost(&self.d3d) { return false; }
        match crate::ui::gpu::replace(g, &self.device) {
            Ok(d3d) => {
                self.d3d = d3d;
                self.forget(|_| true);
                self.panel_key = (0, 0, Rgba(0, 0, 0, 0), Rgba(0, 0, 0, 0));
                crate::log("dock: graphics device lost; replaced");
                true
            }
            Err(e) => { crate::log(&format!("dock: graphics device lost; replacing failed: {e}")); false }
        }
    }

    /// The window takes the mouse only inside these rectangles (clicks elsewhere reach the windows below).
    pub fn set_region(&mut self, rects: &[RECT]) {
        if self.region == rects { return; }
        self.region = rects.to_vec();
        // SAFETY: `self.hwnd` is the dock's own window; `one` is deleted once combined, and `rgn` is handed to the window, which owns it from then on.
        unsafe {
            let rgn = CreateRectRgn(0, 0, 0, 0);
            for r in rects {
                let one = CreateRectRgn(r.left, r.top, r.right, r.bottom);
                CombineRgn(rgn, rgn, one, RGN_OR);
                let _ = DeleteObject(one);
            }
            SetWindowRgn(self.hwnd, rgn, true);
        }
    }

    /// Keep only the looks on screen now (at rest with the pointer gone for a while).
    pub fn trim(&mut self) {
        let now: HashSet<L> = self.pool.iter().filter_map(|(_, s)| s.as_ref().map(|s| s.look.clone())).collect();
        self.brushes.retain(|l, _| now.contains(l));
    }

    /// Something a look shows changed (an icon, the theme): draw those afresh.
    pub fn forget(&mut self, f: impl Fn(&L) -> bool) {
        self.brushes.retain(|l, _| !f(l));
        for (_, s) in self.pool.iter_mut() { if s.as_ref().map(|s| f(&s.look)).unwrap_or(false) { *s = None; } }
    }
}
