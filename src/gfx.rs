//! Drawing: Direct2D and DirectWrite for what's drawn (a `Canvas`), Windows' composition layer for the glass (the
//! same host backdrop brush as BarDock's Backdrop.cs). The bar and the panels draw into composition surfaces (ui/gpu.rs,
//! bar/surface.rs); the dock's blur is a window of its own just below it (`Surface`).

use std::cell::RefCell;
use std::collections::HashMap;

use windows::core::{w, Interface, Result, HSTRING};
use windows::Foundation::Numerics::{Matrix3x2, Vector2, Vector3};
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::WinRT::Composition::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::path;
use crate::win::{CoCreateInstance, SetWindowPos};

#[derive(Clone, Copy, PartialEq)]
pub struct Rgba(pub u8, pub u8, pub u8, pub u8);

impl Rgba {
    pub fn d2d(self) -> D2D1_COLOR_F {
        D2D1_COLOR_F { r: self.0 as f32 / 255.0, g: self.1 as f32 / 255.0, b: self.2 as f32 / 255.0, a: self.3 as f32 / 255.0 }
    }
    pub fn alpha(self, f: f32) -> Rgba { Rgba(self.0, self.1, self.2, (self.3 as f32 * f.clamp(0.0, 1.0)).round() as u8) }
}

pub struct Gfx {
    pub factory: ID2D1Factory1,
    pub dwrite: IDWriteFactory,
    wic: IWICImagingFactory,
    pub compositor: Compositor,
    backdrop: CompositionBackdropBrush,
    round: ID2D1StrokeStyle,
    formats: RefCell<HashMap<(u32, u8), IDWriteTextFormat>>,
    geos: RefCell<HashMap<String, ID2D1Geometry>>,
    typo: IDWriteTypography,
}

/// An icon from the shell, kept as pixels; it becomes a Direct2D bitmap the first time a surface draws it.
pub struct Icon {
    src: IWICBitmapSource,
    bmp: RefCell<Option<ID2D1Bitmap>>,
    /// The icon scaled once per whole-pixel size it's drawn at, so a magnifying dock blits instead of resampling
    /// every frame (high-quality scaling in software is most of a frame's cost).
    scaled: RefCell<HashMap<(u32, u32), ID2D1Bitmap>>,
    /// The Direct2D device (or render target) those bitmaps belong to. Another one can't draw them: a dock rebuilt
    /// for a new icon size draws with a device of its own, so the bitmaps are made again for it.
    owner: RefCell<Option<windows::core::IUnknown>>,
    /// `bitmap_hq`'s bitmap and the device it's for, kept apart from the above so the bar and the dock drawing the
    /// same icon don't keep throwing each other's away.
    hq: RefCell<Option<(windows::core::IUnknown, ID2D1Bitmap)>>,
}

impl Icon {
    pub fn source(&self) -> &IWICBitmapSource { &self.src }
    /// Forget the scaled copies (when the dock comes to rest), keeping memory to what's on screen.
    pub fn trim(&self) { self.scaled.borrow_mut().clear(); }
}

impl Gfx {
    pub fn new() -> Result<Gfx> {
        // SAFETY: each call builds a new factory or object from constant, fully set-up descriptions on the stack; what comes back is an owned COM reference the Gfx keeps. main sets up COM on the UI thread before a Gfx is made.
        unsafe {
            let factory: ID2D1Factory1 = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let dwrite: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
            let compositor = Compositor::new()?;
            let backdrop = compositor.CreateHostBackdropBrush()?;
            let round = ID2D1Factory::CreateStrokeStyle(
                &factory,
                &D2D1_STROKE_STYLE_PROPERTIES {
                    startCap: D2D1_CAP_STYLE_ROUND, endCap: D2D1_CAP_STYLE_ROUND, dashCap: D2D1_CAP_STYLE_ROUND,
                    lineJoin: D2D1_LINE_JOIN_ROUND, miterLimit: 10.0, dashStyle: D2D1_DASH_STYLE_SOLID, dashOffset: 0.0,
                },
                None,
            )?;
            let typo = dwrite.CreateTypography()?;
            typo.AddFontFeature(DWRITE_FONT_FEATURE { nameTag: DWRITE_FONT_FEATURE_TAG_TABULAR_FIGURES, parameter: 1 })?;
            Ok(Gfx {
                factory, dwrite, wic, compositor, backdrop: backdrop.into(), round,
                formats: RefCell::new(HashMap::new()), geos: RefCell::new(HashMap::new()), typo,
            })
        }
    }

    fn format(&self, size: f32, weight: Weight) -> IDWriteTextFormat { self.format_in(size, weight, Family::Text) }

    fn format_in(&self, size: f32, weight: Weight, family: Family) -> IDWriteTextFormat {
        let key = ((size * 100.0) as u32, weight as u8 | ((family as u8) << 4));
        if let Some(f) = self.formats.borrow().get(&key) { return f.clone(); }
        let wt = match weight {
            Weight::Bold => DWRITE_FONT_WEIGHT_BOLD, Weight::Semibold => DWRITE_FONT_WEIGHT_SEMI_BOLD,
            Weight::Medium => DWRITE_FONT_WEIGHT_MEDIUM, Weight::Normal => DWRITE_FONT_WEIGHT_NORMAL, Weight::Light => DWRITE_FONT_WEIGHT_LIGHT,
        };
        let name = match family { Family::Text => w!("Segoe UI Variable Text"), Family::Display => w!("Segoe UI Variable Display"), Family::Small => w!("Segoe UI Variable Small"), Family::Symbol => w!("Segoe Fluent Icons") };
        // SAFETY: `dwrite` is this Gfx's live factory, and the font names and locale are static wide strings.
        let f = unsafe {
            self.dwrite.CreateTextFormat(name, None, wt, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, size, w!("en-gb"))
                .or_else(|_| self.dwrite.CreateTextFormat(w!("Segoe UI"), None, wt, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, size, w!("en-gb")))
                .unwrap()
        };
        // SAFETY: `f` is the text format made just above.
        unsafe { let _ = f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP); }
        self.formats.borrow_mut().insert(key, f.clone());
        f
    }

    /// The host backdrop brush (the blur), shared by every blurred shape.
    pub fn backdrop_brush(&self) -> CompositionBrush { self.backdrop.cast().unwrap() }

    /// A text layout with WPF's default (ideal) spacing, as the dock draws its labels.
    pub fn text_ideal(&self, s: &str, size: f32, weight: Weight) -> Text { self.layout(s, size, weight, false, false) }

    /// A text layout with every option: the UI layer's text (menus, cards, Settings) comes through here.
    /// `ppd` is device pixels per DIP (the window's scale), so Display-mode (classic) text lands on whole pixels
    /// at any DPI as WPF's does.
    pub fn text_with(&self, s: &str, st: &TextStyle) -> Text {
        let f = self.format_in(st.size, st.weight, st.family);
        let wide: Vec<u16> = s.encode_utf16().collect();
        let max_w = st.max_w.unwrap_or(10000.0);
        // SAFETY: `wide` and `f` live through the call, and DirectWrite copies the text into the new layout.
        let layout = unsafe {
            if st.classic { self.dwrite.CreateGdiCompatibleTextLayout(&wide, &f, max_w, 10000.0, st.ppd, None, false) }
            else { self.dwrite.CreateTextLayout(&wide, &f, max_w, 10000.0) }
        }.unwrap();
        let all = DWRITE_TEXT_RANGE { startPosition: 0, length: wide.len() as u32 };
        // SAFETY: `layout`, `self.typo` and the trimming sign are live DirectWrite objects made by this Gfx; the structs passed are locals.
        unsafe {
            if st.tabular { let _ = layout.SetTypography(&self.typo, all); }
            let _ = layout.SetWordWrapping(if st.wrap { DWRITE_WORD_WRAPPING_WRAP } else { DWRITE_WORD_WRAPPING_NO_WRAP });
            if st.ellipsis && st.max_w.is_some() {
                if let Ok(sign) = self.dwrite.CreateEllipsisTrimmingSign(&f) {
                    let _ = layout.SetTrimming(&DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 }, &sign);
                }
            }
            if st.align != 0 {
                let _ = layout.SetTextAlignment(if st.align == 1 { DWRITE_TEXT_ALIGNMENT_CENTER } else { DWRITE_TEXT_ALIGNMENT_TRAILING });
            }
        }
        let mut m = DWRITE_TEXT_METRICS::default();
        // SAFETY: `layout` was just made, and `m` is a local for GetMetrics to fill in.
        unsafe { let _ = layout.GetMetrics(&mut m); }
        let width = if st.max_w.is_some() && (st.ellipsis || st.wrap) { m.widthIncludingTrailingWhitespace.min(max_w) } else { m.widthIncludingTrailingWhitespace };
        Text { layout, width, height: m.height }
    }

    fn layout(&self, s: &str, size: f32, weight: Weight, tabular: bool, classic: bool) -> Text {
        let f = self.format(size, weight);
        let wide: Vec<u16> = s.encode_utf16().collect();
        // SAFETY: `wide` and `f` live through the call, and DirectWrite copies the text into the new layout.
        let layout = unsafe {
            if classic { self.dwrite.CreateGdiCompatibleTextLayout(&wide, &f, 10000.0, 1000.0, 1.0, None, false) }
            else { self.dwrite.CreateTextLayout(&wide, &f, 10000.0, 1000.0) }
        }.unwrap();
        if tabular {
            // SAFETY: `layout` and `self.typo` are live DirectWrite objects made by this Gfx.
            unsafe { let _ = layout.SetTypography(&self.typo, DWRITE_TEXT_RANGE { startPosition: 0, length: wide.len() as u32 }); }
        }
        let mut m = DWRITE_TEXT_METRICS::default();
        // SAFETY: `layout` was just made, and `m` is a local for GetMetrics to fill in.
        unsafe { let _ = layout.GetMetrics(&mut m); }
        Text { layout, width: m.widthIncludingTrailingWhitespace, height: m.height }
    }

    fn geometry(&self, d: &str) -> ID2D1Geometry {
        if let Some(g) = self.geos.borrow().get(d) { return g.clone(); }
        let g = path::geometry(&self.factory, d, 1.0).unwrap();
        let mut geos = self.geos.borrow_mut();
        // Icons are a few hundred shapes; past that something is drawing shapes that change (a safety net).
        if geos.len() >= 1024 { geos.clear(); }
        geos.insert(d.to_string(), g.clone());
        g
    }

    fn icon_from(&self, src: &IWICBitmapSource) -> Option<Icon> {
        // SAFETY: `src` is a live WIC source the caller holds; the converter and bitmap are new objects from this Gfx's WIC factory.
        unsafe {
            let conv = self.wic.CreateFormatConverter().ok()?;
            conv.Initialize(src, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom).ok()?;
            // Keep the converted pixels, not the converter: it would convert again on every use.
            let bmp = self.wic.CreateBitmapFromSource(&conv, WICBitmapCacheOnLoad).ok()?;
            Some(Icon { src: bmp.cast().ok()?, bmp: RefCell::new(None), scaled: RefCell::new(HashMap::new()), owner: RefCell::new(None), hq: RefCell::new(None) })
        }
    }

    /// Pixels, 32-bit BGRA with straight (not premultiplied) alpha, top row first.
    pub fn icon_from_bgra(&self, w: u32, h: u32, bits: &[u8]) -> Option<Icon> {
        // SAFETY: `bits` is a borrowed slice that WIC copies out of before returning, and the binding passes its length, which WIC checks against the stride (w * 4) times h.
        let bmp = unsafe { self.wic.CreateBitmapFromMemory(w, h, &GUID_WICPixelFormat32bppBGRA, w * 4, bits).ok()? };
        self.icon_from(&bmp.cast().ok()?)
    }

    /// An image file (a Store app's PNG logo).
    pub fn icon_from_file(&self, path: &str) -> Option<Icon> {
        // SAFETY: the path becomes an HSTRING that outlives the call; the decoder and frame are new WIC objects owned here.
        unsafe {
            let dec = self.wic.CreateDecoderFromFilename(&HSTRING::from(path), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand).ok()?;
            let frame = dec.GetFrame(0).ok()?;
            self.icon_from(&frame.cast().ok()?)
        }
    }

    pub fn icon_from_hicon(&self, h: HICON) -> Option<Icon> {
        // SAFETY: `h` is an icon the caller owns and keeps alive through the call; WIC copies its pixels into a bitmap of its own.
        let bmp = unsafe { self.wic.CreateBitmapFromHICON(h).ok()? };
        self.icon_from(&bmp.cast().ok()?)
    }

    /// The blur behind a window (`content`, which draws itself): `blur` goes just below it at (x, y), w × h.
    pub fn surface(&self, content: HWND, blur: HWND, x: i32, y: i32, w: i32, h: i32) -> Result<Surface> {
        // SAFETY: `blur` and `content` are windows the caller made for this surface; a window takes one desktop
        // target, made here once and kept in the Surface for its life.
        let (target, root) = unsafe {
            let interop: ICompositorDesktopInterop = self.compositor.cast()?;
            let target: DesktopWindowTarget = interop.CreateDesktopWindowTarget(blur, false)?;
            let root = self.compositor.CreateContainerVisual()?;
            target.SetRoot(&root)?;
            (target, root)
        };
        let _ = SetWindowPos(blur, content, x, y, w, h, SWP_NOACTIVATE);
        Ok(Surface { blur, _target: target, root, sprites: Vec::new(), rgn_key: String::new() })
    }

    /// Set the blurred shapes of a surface (rounded rectangles, in its pixels), and let the blur window take the
    /// mouse only inside them.
    pub fn set_blur(&self, s: &mut Surface, shapes: &[(f32, f32, f32, f32, f32)]) {
        // SAFETY: the compositor, backdrop brush and the surface's visuals belong to this Gfx and Surface; the regions are made and combined here, `part` is deleted once used, and `rgn` is handed to our own blur window, which owns it from then on.
        unsafe {
            while s.sprites.len() < shapes.len() {
                let sprite = self.compositor.CreateSpriteVisual().unwrap();
                sprite.SetBrush(&self.backdrop).unwrap();
                let geo = self.compositor.CreateRoundedRectangleGeometry().unwrap();
                sprite.SetClip(&self.compositor.CreateGeometricClipWithGeometry(&geo).unwrap()).unwrap();
                s.root.Children().unwrap().InsertAtTop(&sprite).unwrap();
                s.sprites.push((sprite, geo));
            }
            for (i, (sp, geo)) in s.sprites.iter().enumerate() {
                if let Some(&(x, y, w, h, r)) = shapes.get(i) {
                    let _ = sp.SetIsVisible(true);
                    let _ = sp.SetOffset(Vector3 { X: x, Y: y, Z: 0.0 });
                    let _ = sp.SetSize(Vector2 { X: w, Y: h });
                    let _ = geo.SetSize(Vector2 { X: w, Y: h });
                    let _ = geo.SetCornerRadius(Vector2 { X: r, Y: r });
                } else {
                    let _ = sp.SetIsVisible(false);
                }
            }
            let key = format!("{:?}", shapes.iter().map(|s| (s.0 as i32, s.1 as i32, s.2 as i32, s.3 as i32)).collect::<Vec<_>>());
            if key != s.rgn_key {
                s.rgn_key = key;
                let rgn = CreateRectRgn(0, 0, 0, 0);
                for &(x, y, w, h, _) in shapes {
                    let part = CreateRectRgn(x.floor() as i32, y.floor() as i32, (x + w).ceil() as i32, (y + h).ceil() as i32);
                    CombineRgn(rgn, rgn, part, RGN_OR);
                    let _ = DeleteObject(part);
                }
                SetWindowRgn(s.blur, rgn, false);
            }
        }
    }
}

#[allow(dead_code)] // the UI layer offers every weight and family
#[derive(PartialEq, Clone, Copy, Debug)]
pub enum Weight { Normal, Semibold, Bold, Medium, Light }

/// Which Segoe UI Variable optical size (WPF's "Segoe UI Variable Text, Segoe UI" and so on), or the icon font.
#[allow(dead_code)]
#[derive(PartialEq, Clone, Copy, Debug)]
pub enum Family { Text = 0, Display = 1, Small = 2, Symbol = 3 }

/// How to lay out a piece of text. `classic`: WPF's Display formatting (GDI-compatible, whole-pixel advances);
/// otherwise WPF's default Ideal. `align`: 0 left, 1 centre, 2 right (within max_w).
#[derive(Clone, Debug)]
pub struct TextStyle {
    pub size: f32, pub weight: Weight, pub family: Family, pub tabular: bool, pub classic: bool, pub ppd: f32,
    pub max_w: Option<f32>, pub wrap: bool, pub ellipsis: bool, pub align: u8,
}

impl Default for TextStyle {
    fn default() -> Self {
        TextStyle { size: 13.0, weight: Weight::Normal, family: Family::Text, tabular: false, classic: false, ppd: 1.0, max_w: None, wrap: false, ellipsis: true, align: 0 }
    }
}

#[derive(Clone)]
pub struct Text { pub layout: IDWriteTextLayout, pub width: f32, pub height: f32 }

/// A blurred shape in a surface's pixels: Backdrop.cs's BlurShape, with its own top and bottom radii.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BlurPx { pub x: f32, pub y: f32, pub w: f32, pub h: f32, pub r_top: f32, pub r_bottom: f32, pub opacity: f32, pub detail: bool }

/// The dock's blur window and the rounded glass shapes in it.
pub struct Surface {
    pub blur: HWND,
    _target: DesktopWindowTarget,
    root: ContainerVisual,
    sprites: Vec<(SpriteVisual, CompositionRoundedRectangleGeometry)>,
    rgn_key: String,
}

pub struct Canvas<'a> {
    g: &'a Gfx,
    rt: &'a ID2D1RenderTarget,
    dc: Option<&'a ID2D1DeviceContext>,
    brush: &'a ID2D1SolidColorBrush,
    /// The colour behind the text being drawn, when the view knows it (see `ground`).
    ground: std::cell::Cell<Option<Rgba>>,
}

fn rr(x: f32, y: f32, w: f32, h: f32, r: f32) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT { rect: D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + h }, radiusX: r, radiusY: r }
}

impl<'a> Canvas<'a> {
    /// A canvas on any Direct2D target (a composition surface being drawn).
    pub fn on(g: &'a Gfx, rt: &'a ID2D1RenderTarget, dc: Option<&'a ID2D1DeviceContext>, brush: &'a ID2D1SolidColorBrush) -> Canvas<'a> {
        Canvas { g, rt, dc, brush, ground: Default::default() }
    }

    fn color(&self, c: Rgba) -> &ID2D1SolidColorBrush {
        // SAFETY: `self.brush` is the canvas's live brush and the colour is a local.
        unsafe { self.brush.SetColor(&c.d2d()); }
        self.brush
    }

    pub fn fill_round(&self, x: f32, y: f32, w: f32, h: f32, r: f32, c: Rgba) {
        // SAFETY: the target and brush belong to this canvas's surface and outlive it; the shape is a local.
        unsafe { self.rt.FillRoundedRectangle(&rr(x, y, w, h, r), self.color(c)); }
    }

    /// A one-pixel edge just inside the shape, as WPF draws a Border's 1px BorderThickness.
    pub fn edge_round(&self, x: f32, y: f32, w: f32, h: f32, r: f32, c: Rgba) {
        // SAFETY: the target and brush belong to this canvas's surface and outlive it; the shape is a local.
        unsafe { self.rt.DrawRoundedRectangle(&rr(x + 0.5, y + 0.5, w - 1.0, h - 1.0, (r - 0.5).max(0.0)), self.color(c), 1.0, None); }
    }

    pub fn fill_rect(&self, x: f32, y: f32, w: f32, h: f32, c: Rgba) {
        // SAFETY: the target and brush belong to this canvas's surface and outlive it; the shape is a local.
        unsafe { self.rt.FillRectangle(&D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + h }, self.color(c)); }
    }

    pub fn fill_ellipse(&self, cx: f32, cy: f32, rx: f32, ry: f32, c: Rgba) {
        // SAFETY: the target and brush belong to this canvas's surface and outlive it; the shape is a local.
        unsafe { self.rt.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: cx, y: cy }, radiusX: rx, radiusY: ry }, self.color(c)); }
    }

    /// Draw text. See-through text is blended the way WPF blends it when the colour behind is known
    /// (`ground`, or `text_on`).
    pub fn text(&self, t: &Text, x: f32, y: f32, c: Rgba) {
        let c = match self.ground.get() { Some(bg) => ink(c, bg), None => c };
        // SAFETY: `t.layout` is a live DirectWrite layout the caller holds; the target and brush belong to this canvas.
        unsafe { self.rt.DrawTextLayout(D2D_POINT_2F { x, y }, &t.layout, self.color(c), D2D1_DRAW_TEXT_OPTIONS_NONE); }
    }

    /// Draw text over a known colour: see-through text comes out as bright as WPF draws it.
    pub fn text_on(&self, t: &Text, x: f32, y: f32, c: Rgba, over: Rgba) {
        // SAFETY: `t.layout` is a live DirectWrite layout the caller holds; the target and brush belong to this canvas.
        unsafe { self.rt.DrawTextLayout(D2D_POINT_2F { x, y }, &t.layout, self.color(ink(c, over)), D2D1_DRAW_TEXT_OPTIONS_NONE); }
    }

    /// The colour behind the text drawn from now on (a card's background), or None.
    pub fn ground(&self, bg: Option<Rgba>) { self.ground.set(bg); }

    fn with_transform(&self, m: Matrix3x2, f: impl FnOnce()) {
        // SAFETY: `self.rt` is the canvas's live target; `old` is a local for GetTransform to fill, and it is put back after `f`.
        unsafe {
            let mut old = Matrix3x2::default();
            self.rt.GetTransform(&mut old);
            // m first, then whatever the target already applies (a composition surface's offset).
            let o = &old;
            let both = Matrix3x2 {
                M11: m.M11 * o.M11 + m.M12 * o.M21, M12: m.M11 * o.M12 + m.M12 * o.M22,
                M21: m.M21 * o.M11 + m.M22 * o.M21, M22: m.M21 * o.M12 + m.M22 * o.M22,
                M31: m.M31 * o.M11 + m.M32 * o.M21 + o.M31, M32: m.M31 * o.M12 + m.M32 * o.M22 + o.M32,
            };
            self.rt.SetTransform(&both);
            f();
            self.rt.SetTransform(&old);
        }
    }

    /// A line icon (24×24 SVG path) drawn at `size`, stroked `thickness` pixels wide.
    pub fn line_icon(&self, d: &str, x: f32, y: f32, size: f32, thickness: f32, c: Rgba) {
        let geo = self.g.geometry(d);
        let k = size / 24.0;
        // SAFETY: the cached geometry, the round stroke style and the brush were made by this Gfx (same factory as the target) and live through the call.
        self.with_transform(path::transform(k, 0.0, 0.0, k, x, y), || unsafe {
            self.rt.DrawGeometry(&geo, self.color(c), thickness / k, &self.g.round);
        });
    }

    /// A path stroked under a transform (in its own units), e.g. the folder's printed arrow.
    pub fn stroke_path_t(&self, d: &str, m: [f32; 6], thickness: f32, c: Rgba) {
        let geo = self.g.geometry(d);
        // SAFETY: the cached geometry, the round stroke style and the brush were made by this Gfx (same factory as the target) and live through the call.
        self.with_transform(path::transform(m[0], m[1], m[2], m[3], m[4], m[5]), || unsafe {
            self.rt.DrawGeometry(&geo, self.color(c), thickness, &self.g.round);
        });
    }

    /// Where a rectangle (in the current units) lands on the target, in whole pixels, rounded outward.
    pub fn device_rect(&self, x: f32, y: f32, w: f32, h: f32) -> RECT {
        let mut m = Matrix3x2::default();
        // SAFETY: `self.rt` is the canvas's live target; `m` is a local for GetTransform to fill.
        unsafe { self.rt.GetTransform(&mut m); }
        let at = |px: f32, py: f32| (px * m.M11 + py * m.M21 + m.M31, px * m.M12 + py * m.M22 + m.M32);
        let (a, b) = (at(x, y), at(x + w, y + h));
        RECT { left: a.0.min(b.0).floor() as i32, top: a.1.min(b.1).floor() as i32, right: a.0.max(b.0).ceil() as i32, bottom: a.1.max(b.1).ceil() as i32 }
    }

    /// Draw `f` moved by (x, y) (and scaled by `s` about that point).
    pub fn offset(&self, x: f32, y: f32, s: f32, f: impl FnOnce()) { self.with_transform(path::transform(s, 0.0, 0.0, s, x, y), f); }

    /// Draw `f` clipped to a rectangle.
    pub fn clip(&self, x: f32, y: f32, w: f32, h: f32, f: impl FnOnce()) {
        // SAFETY: `self.rt` is the canvas's live target; the clip pushed here is popped right after `f`, so pushes and pops pair up.
        unsafe {
            self.rt.PushAxisAlignedClip(&D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + h }, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            f();
            self.rt.PopAxisAlignedClip();
        }
    }

    /// Draw `f` clipped to a rounded rectangle, at `opacity` as a whole (a fading row, a card's content).
    pub fn layer(&self, clip: Option<(f32, f32, f32, f32, f32)>, opacity: f32, f: impl FnOnce()) {
        // SAFETY: `self.g.factory` is this Gfx's live factory and the rectangle is a local; the result is a rounded-rectangle geometry, which is an ID2D1Geometry.
        let mask: Option<ID2D1Geometry> = clip.and_then(|(x, y, w, h, r)| unsafe {
            self.g.factory.CreateRoundedRectangleGeometry(&rr(x, y, w, h, r)).ok().map(|g| g.cast().unwrap())
        });
        self.layer_geo(mask, opacity, f);
    }

    /// As `layer`, clipped to SVG path data instead.
    pub fn layer_path(&self, d: &str, opacity: f32, f: impl FnOnce()) {
        self.layer_geo(path::geometry(&self.g.factory, d, 1.0).ok(), opacity, f);
    }

    /// Draw `f` fading in from the top: nothing above `y0`, all of it below `y1`, evenly in between.
    pub fn layer_ramp(&self, y0: f32, y1: f32, f: impl FnOnce()) {
        self.layer_gradient((0.0, y0), (0.0, y1.max(y0 + 0.01)), &[(0.0, 0.0), (1.0, 1.0)], f);
    }

    /// Draw `f` faded along the line from `p0` to `p1`: `stops` are (where along it, 0 to 1; how much shows).
    pub fn layer_gradient(&self, p0: (f32, f32), p1: (f32, f32), stops: &[(f32, f32)], f: impl FnOnce()) {
        // SAFETY: the stops and the brush's properties are locals that outlive the calls that read them; the
        // brush is made on this canvas's own target and lives until the layer it masks is popped; the params
        // are on the stack and the brush taken out of ManuallyDrop afterwards is released exactly once.
        unsafe {
            let stops: Vec<D2D1_GRADIENT_STOP> = stops.iter()
                .map(|&(at, a)| D2D1_GRADIENT_STOP { position: at, color: D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a } }).collect();
            let Ok(coll) = self.rt.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP) else { return f() };
            let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                startPoint: D2D_POINT_2F { x: p0.0, y: p0.1 }, endPoint: D2D_POINT_2F { x: p1.0, y: p1.1 },
            };
            let Ok(brush) = self.rt.CreateLinearGradientBrush(&props, None, &coll) else { return f() };
            let params = D2D1_LAYER_PARAMETERS {
                contentBounds: D2D_RECT_F { left: -1e6, top: -1e6, right: 1e6, bottom: 1e6 },
                geometricMask: std::mem::ManuallyDrop::new(None),
                maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                maskTransform: path::translate(0.0, 0.0),
                opacity: 1.0,
                opacityBrush: std::mem::ManuallyDrop::new(Some(brush.cast().unwrap())),
                layerOptions: D2D1_LAYER_OPTIONS_NONE,
            };
            self.rt.PushLayer(&params, None);
            f();
            self.rt.PopLayer();
            let _ = std::mem::ManuallyDrop::into_inner(params.opacityBrush);
        }
    }

    fn layer_geo(&self, mask: Option<ID2D1Geometry>, opacity: f32, f: impl FnOnce()) {
        // SAFETY: `params` is fully set up on the stack and outlives PushLayer; the layer is popped after `f`, and the mask taken out of ManuallyDrop then is released exactly once.
        unsafe {
            let params = D2D1_LAYER_PARAMETERS {
                contentBounds: D2D_RECT_F { left: -1e6, top: -1e6, right: 1e6, bottom: 1e6 },
                geometricMask: std::mem::ManuallyDrop::new(mask),
                maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                maskTransform: path::translate(0.0, 0.0),
                opacity: opacity.clamp(0.0, 1.0),
                opacityBrush: std::mem::ManuallyDrop::new(None),
                layerOptions: D2D1_LAYER_OPTIONS_NONE,
            };
            self.rt.PushLayer(&params, None);
            f();
            self.rt.PopLayer();
            let _ = std::mem::ManuallyDrop::into_inner(params.geometricMask);
        }
    }

    /// A rounded rectangle with different radii at the top and the bottom (a square top on a bar segment).
    pub fn fill_round2(&self, x: f32, y: f32, w: f32, h: f32, rt: f32, rb: f32, c: Rgba) {
        if (rt - rb).abs() < 0.01 { return self.fill_round(x, y, w, h, rt, c); }
        let d = format!(
            "M{} {}H{}A{rt} {rt} 0 0 1 {} {}V{}A{rb} {rb} 0 0 1 {} {}H{}A{rb} {rb} 0 0 1 {} {}V{}A{rt} {rt} 0 0 1 {} {}Z",
            x + rt, y, x + w - rt, x + w, y + rt, y + h - rb, x + w - rb, y + h, x + rb, x, y + h - rb, y + rt, x + rt, y,
        );
        // Made each time, not cached: the island's corners change every frame while it opens or closes.
        let Ok(geo) = path::geometry(&self.g.factory, &d, 1.0) else { return };
        // SAFETY: the geometry was just made by this Gfx's factory (the target's), and it and the brush live through the call.
        unsafe { self.rt.FillGeometry(&geo, self.color(c), None) }
    }

    /// A rounded rectangle's outline, `t` thick, inside the rectangle.
    pub fn stroke_round(&self, x: f32, y: f32, w: f32, h: f32, r: f32, t: f32, c: Rgba) {
        // SAFETY: the target and brush belong to this canvas's surface and outlive it; the shape is a local.
        unsafe { self.rt.DrawRoundedRectangle(&rr(x + t / 2.0, y + t / 2.0, w - t, h - t, (r - t / 2.0).max(0.0)), self.color(c), t, None); }
    }

    pub fn stroke_ellipse(&self, cx: f32, cy: f32, rx: f32, ry: f32, t: f32, c: Rgba) {
        // SAFETY: the target and brush belong to this canvas's surface and outlive it; the shape is a local.
        unsafe { self.rt.DrawEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: cx, y: cy }, radiusX: rx, radiusY: ry }, self.color(c), t, None); }
    }

    /// Fill or stroke path data that changes from frame to frame (not kept in the geometry cache).
    pub fn path_once(&self, d: &str, fill: Option<Rgba>, stroke: Option<(f32, Rgba)>) {
        let Ok(geo) = path::geometry(&self.g.factory, d, 1.0) else { return };
        // SAFETY: `geo` was just made by this Gfx's factory (the target's); the target and brush belong to this canvas.
        unsafe {
            if let Some(c) = fill { self.rt.FillGeometry(&geo, self.color(c), None); }
            if let Some((t, c)) = stroke { self.rt.DrawGeometry(&geo, self.color(c), t, None); }
        }
    }

    /// Fill several shapes as one (where they overlap it's drawn once, not twice as dark), with a one-pixel edge
    /// just inside the outline of the whole: shapes that run into each other show one outline, not each their own.
    pub fn fill_union(&self, paths: &[String], fill: Rgba, edge: Option<Rgba>) {
        let geos: Vec<ID2D1Geometry> = paths.iter().filter_map(|d| path::geometry(&self.g.factory, d, 1.0).ok()).collect();
        let Some(mut all) = geos.first().cloned() else { return };
        // SAFETY: the geometries and sink come from this Gfx's factory, the same one as the target's, and live through each call; the layer's mask is a clone that is released once, after PopLayer.
        unsafe {
            for g in &geos[1..] {
                let Ok(out) = self.g.factory.CreatePathGeometry() else { return };
                let Ok(sink) = out.Open() else { return };
                if all.CombineWithGeometry(g, D2D1_COMBINE_MODE_UNION, None, D2D1_DEFAULT_FLATTENING_TOLERANCE, &sink).is_err() { return; }
                if sink.Close().is_err() { return; }
                all = out.cast().unwrap();
            }
            self.rt.FillGeometry(&all, self.color(fill), None);
            let Some(e) = edge else { return };
            // A two-pixel line on the outline, of which only the inner half shows.
            let params = D2D1_LAYER_PARAMETERS {
                contentBounds: D2D_RECT_F { left: -1e6, top: -1e6, right: 1e6, bottom: 1e6 },
                geometricMask: std::mem::ManuallyDrop::new(Some(all.clone())),
                maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                maskTransform: path::translate(0.0, 0.0),
                opacity: 1.0,
                opacityBrush: std::mem::ManuallyDrop::new(None),
                layerOptions: D2D1_LAYER_OPTIONS_NONE,
            };
            self.rt.PushLayer(&params, None);
            self.rt.DrawGeometry(&all, self.color(e), 2.0, None);
            self.rt.PopLayer();
            let _ = std::mem::ManuallyDrop::into_inner(params.geometricMask);
        }
    }

    /// Fill SVG path data, transformed by m (m11 m12 m21 m22 dx dy).
    pub fn fill_path(&self, d: &str, m: [f32; 6], c: Rgba) {
        let geo = self.g.geometry(d);
        // SAFETY: the cached geometry and the brush were made by this Gfx (same factory as the target) and live through the call.
        self.with_transform(path::transform(m[0], m[1], m[2], m[3], m[4], m[5]), || unsafe { self.rt.FillGeometry(&geo, self.color(c), None) });
    }

    /// A 24×24 line icon's filled parts (Icons.Fill in BarDock) at `size`.
    pub fn fill_icon(&self, d: &str, x: f32, y: f32, size: f32, c: Rgba) {
        let s = size / 24.0;
        self.fill_path(d, [s, 0.0, 0.0, s, x, y], c);
    }

    /// The render target, for drawing this layer doesn't offer.
    pub fn target(&self) -> &ID2D1RenderTarget { self.rt }
    pub fn gfx(&self) -> &Gfx { self.g }

    pub fn line(&self, x1: f32, y1: f32, x2: f32, y2: f32, t: f32, c: Rgba) {
        // SAFETY: the target and brush belong to this canvas's surface and outlive it; the points are locals.
        unsafe { self.rt.DrawLine(D2D_POINT_2F { x: x1, y: y1 }, D2D_POINT_2F { x: x2, y: y2 }, self.color(c), t, None); }
    }

    /// `b` drawn once into a w×h bitmap with high-quality scaling.
    fn scale_once(&self, b: &ID2D1Bitmap, w: f32, h: f32) -> Option<ID2D1Bitmap> {
        // SAFETY: `b` belongs to this canvas's device (`bitmap` remakes an icon's bitmaps whenever the device changes), and `brt` is a new target made from `self.rt`, drawn into only between its BeginDraw and EndDraw.
        unsafe {
            let size = D2D_SIZE_F { width: w, height: h };
            let px = D2D_SIZE_U { width: w as u32, height: h as u32 };
            let brt = self.rt.CreateCompatibleRenderTarget(Some(&size), Some(&px), None, D2D1_COMPATIBLE_RENDER_TARGET_OPTIONS_NONE).ok()?;
            brt.BeginDraw();
            brt.Clear(Some(&D2D1_COLOR_F::default()));
            let dst = D2D_RECT_F { left: 0.0, top: 0.0, right: w, bottom: h };
            match brt.cast::<ID2D1DeviceContext>() {
                Ok(dc) => dc.DrawBitmap(b, Some(&dst), 1.0, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None),
                Err(_) => brt.DrawBitmap(b, Some(&dst), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None),
            }
            brt.EndDraw(None, None).ok()?;
            brt.GetBitmap().ok()
        }
    }

    /// `icon` scaled to w × h with high-quality scaling. Its bitmap is made once per device (`owner`) and kept.
    pub fn bitmap_hq(&self, icon: &Icon, x: f32, y: f32, w: f32, h: f32) {
        let Some(owner) = self.owner() else { return };
        let kept = icon.hq.borrow().as_ref().filter(|(o, _)| *o == owner).map(|(_, b)| b.clone());
        let b = match kept {
            Some(b) => b,
            None => {
                // SAFETY: `icon.source()` is a live WIC bitmap, and the bitmap is made for this very target.
                let Ok(b) = (unsafe { self.rt.CreateBitmapFromWicBitmap(icon.source(), None) }) else { return };
                *icon.hq.borrow_mut() = Some((owner, b.clone()));
                b
            }
        };
        // SAFETY: `b` belongs to this target's device (made for it, or kept for that same device), and `self.dc` is
        // the same target seen as a device context.
        unsafe {
            let dst = D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + h };
            match self.dc {
                Some(dc) => dc.DrawBitmap(&b, Some(&dst), 1.0, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None),
                None => self.rt.DrawBitmap(&b, Some(&dst), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None),
            }
        }
    }

    /// The Direct2D device this canvas draws with: bitmaps made by one can't be drawn by another.
    pub fn owner(&self) -> Option<windows::core::IUnknown> {
        // SAFETY: `self.dc` and `self.rt` are the canvas's live target; GetDevice and cast only hand back new references.
        unsafe {
            match self.dc {
                Some(dc) => dc.GetDevice().ok().and_then(|d| d.cast().ok()),
                None => self.rt.cast().ok(),
            }
        }
    }

    /// `icon` scaled once to w × h (at this target's DPI) with the same high-quality scaling as `bitmap_hq`,
    /// to be drawn with `blit`: a list that scrolls copies it each frame instead of handing the icon to the
    /// GPU and resampling it again for every frame. Belongs to this canvas's device (`owner`).
    pub fn prescaled(&self, icon: &Icon, w: f32, h: f32) -> Option<ID2D1Bitmap> {
        // SAFETY: `src` is made for this very target, and `brt` is a new target made from `self.rt`, drawn into only between its BeginDraw and EndDraw; `dx`/`dy` are locals for GetDpi.
        unsafe {
            let (mut dx, mut dy) = (96.0f32, 96.0f32);
            self.rt.GetDpi(&mut dx, &mut dy);
            let src = self.rt.CreateBitmapFromWicBitmap(icon.source(), None).ok()?;
            let size = D2D_SIZE_F { width: w, height: h };
            let px = D2D_SIZE_U { width: (w * dx / 96.0).round().max(1.0) as u32, height: (h * dy / 96.0).round().max(1.0) as u32 };
            let brt = self.rt.CreateCompatibleRenderTarget(Some(&size), Some(&px), None, D2D1_COMPATIBLE_RENDER_TARGET_OPTIONS_NONE).ok()?;
            brt.BeginDraw();
            brt.Clear(Some(&D2D1_COLOR_F::default()));
            let dst = D2D_RECT_F { left: 0.0, top: 0.0, right: w, bottom: h };
            match brt.cast::<ID2D1DeviceContext>() {
                Ok(dc) => dc.DrawBitmap(&src, Some(&dst), 1.0, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None),
                Err(_) => brt.DrawBitmap(&src, Some(&dst), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None),
            }
            brt.EndDraw(None, None).ok()?;
            brt.GetBitmap().ok()
        }
    }

    /// A `prescaled` bitmap copied pixel for pixel, its top-left on the nearest device pixel to (x, y).
    pub fn blit(&self, b: &ID2D1Bitmap, x: f32, y: f32) {
        // SAFETY: `b` comes from `prescaled` on this canvas's device (callers check `owner`), and `dx`/`dy` are locals for GetDpi.
        unsafe {
            let (mut dx, mut dy) = (96.0f32, 96.0f32);
            self.rt.GetDpi(&mut dx, &mut dy);
            let (kx, ky) = (dx / 96.0, dy / 96.0);
            let (x, y) = ((x * kx).round() / kx, (y * ky).round() / ky);
            let s = b.GetSize();
            let dst = D2D_RECT_F { left: x, top: y, right: x + s.width, bottom: y + s.height };
            self.rt.DrawBitmap(b, Some(&dst), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR, None);
        }
    }

    pub fn bitmap(&self, icon: &Icon, x: f32, y: f32, w: f32, h: f32) {
        // SAFETY: an icon's bitmaps are dropped and made again whenever the device differs from the one they were made on, so every bitmap drawn here belongs to `self.rt`'s device; `self.dc` is the same target seen as a device context.
        unsafe {
            let owner: Option<windows::core::IUnknown> = match self.dc {
                Some(dc) => dc.GetDevice().ok().and_then(|d| d.cast().ok()),
                None => self.rt.cast().ok(),
            };
            if *icon.owner.borrow() != owner {
                *icon.bmp.borrow_mut() = None;
                icon.scaled.borrow_mut().clear();
                *icon.owner.borrow_mut() = owner;
            }
            if icon.bmp.borrow().is_none() {
                *icon.bmp.borrow_mut() = self.rt.CreateBitmapFromWicBitmap(&icon.src, None).ok();
            }
            let Some(b) = icon.bmp.borrow().clone() else { return };
            let dst = D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + h };
            let whole = |v: f32| v.fract() == 0.0 && v >= 1.0;
            if whole(x) && whole(y) && whole(w) && whole(h) && w <= 512.0 && h <= 512.0 {
                let key = (w as u32, h as u32);
                let cached = icon.scaled.borrow().get(&key).cloned();
                let scaled = cached.or_else(|| {
                    let s = self.scale_once(&b, w, h)?;
                    icon.scaled.borrow_mut().insert(key, s.clone());
                    Some(s)
                });
                if let Some(s) = scaled {
                    self.rt.DrawBitmap(&s, Some(&dst), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR, None);
                    return;
                }
            }
            match self.dc {
                Some(dc) => dc.DrawBitmap(&b, Some(&dst), 1.0, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None),
                None => self.rt.DrawBitmap(&b, Some(&dst), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None),
            }
        }
    }
}

/// A see-through text colour as WPF draws it. WPF blends text into what's behind it more brightly than Direct2D
/// does: light grey text (Sub, 150/255 white) peaks at 197 on the dark card in the C# menu and at 162 with a plain
/// Direct2D blend, which is close to a blend with gamma 2 (196). So light text on a dark ground gets the alpha that
/// gives that. Dark text on a light ground is left as it is (not measured).
pub fn ink(c: Rgba, over: Rgba) -> Rgba {
    if c.3 == 255 { return c; }
    let lum = |r: u8, g: u8, b: u8| (0.2126 * r as f32 + 0.7152 * g as f32 + 0.0722 * b as f32) / 255.0;
    let (fg, bg) = (lum(c.0, c.1, c.2), lum(over.0, over.1, over.2));
    if fg <= bg + 0.05 { return c; }
    let a = c.3 as f32 / 255.0;
    let want = (a * fg * fg + (1.0 - a) * bg * bg).sqrt();
    let a2 = ((want - bg) / (fg - bg)).clamp(a, 1.0);
    Rgba(c.0, c.1, c.2, (a2 * 255.0).round() as u8)
}
