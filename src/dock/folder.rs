//! A stack's folder (Folder.cs's FolderIcon), drawn so it can open: the front tips toward you and the papers inside
//! lift as the fan's files rise out of it. Drawn on a 48×48 grid and scaled to whatever size it's given. Also the
//! "newest file" stack icon: the file on a little pile of pages.

use std::cell::RefCell;
use std::collections::HashMap;

use windows::Foundation::Numerics::Matrix3x2;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;

use crate::gfx::{Canvas, Gfx, Icon, Rgba};

// Symbols printed on the front, on a 24×24 grid (white lines).
pub const DOWNLOAD: &str = "M12 5L12 19M19 12L12 19L5 12";
pub const DOCUMENT: &str = "M21 5L3 5M15 12L3 12M17 19L3 19";
pub const DESKTOP: &str = "M4 3L20 3A2 2 0 0 1 22 5L22 15A2 2 0 0 1 20 17L4 17A2 2 0 0 1 2 15L2 5A2 2 0 0 1 4 3ZM8 21L16 21M12 17L12 21";
pub const PICTURE: &str = "M5 3L19 3A2 2 0 0 1 21 5L21 19A2 2 0 0 1 19 21L5 21A2 2 0 0 1 3 19L3 5A2 2 0 0 1 5 3ZM7 9A2 2 0 1 0 11 9A2 2 0 1 0 7 9ZM21 15L17.914 11.914A2 2 0 0 0 15.086 11.914L6 21";
pub const MUSIC: &str = "M21 16L21 3A1 1 0 0 0 19.72 2.04L9.72 4.957A1 1 0 0 0 9 5.917L9 19M15 16A3 3 0 1 0 21 16A3 3 0 1 0 15 16ZM3 19A3 3 0 1 0 9 19A3 3 0 1 0 3 19Z";
pub const VIDEO: &str = "M5 3L19 3A2 2 0 0 1 21 5L21 19A2 2 0 0 1 19 21L5 21A2 2 0 0 1 3 19L3 5A2 2 0 0 1 5 3ZM9 9.003A1 1 0 0 1 10.517 8.144L15.514 11.141A1 1 0 0 1 15.514 12.859L10.517 15.856A1 1 0 0 1 9 14.996Z";

const MAIN: Rgba = Rgba(0x2C, 0x9C, 0xB0, 255);
const BACK: Rgba = Rgba(0x22, 0x7A, 0x89, 255);
const PAPER_BACK: Rgba = Rgba(0xE3, 0xE8, 0xEE, 255);
const EDGE: Rgba = Rgba(255, 255, 255, 0x59);
const WHITE: Rgba = Rgba(255, 255, 255, 255);
// The front: from x 3 to 45, y 15 to 44; it hinges on its bottom edge.
const L: f32 = 3.0;
const R: f32 = 45.0;
const T: f32 = 15.0;
const B: f32 = 44.0;
const CX: f32 = 24.0;

pub fn seg(x: f32, a: f32, b: f32) -> f32 { ((x - a) / (b - a)).clamp(0.0, 1.0) }
pub fn ease_out(x: f32) -> f32 { 1.0 - (1.0 - x).powi(3) }
/// Eases out with a small overshoot, so things settle into place.
pub fn ease_back(x: f32) -> f32 { let (c1, c3) = (1.3, 2.3); 1.0 + c3 * (x - 1.0).powi(3) + c1 * (x - 1.0).powi(2) }

thread_local! {
    static GLYPHS: RefCell<HashMap<&'static str, ID2D1Geometry>> = RefCell::new(HashMap::new());
    static ROUND: RefCell<Option<ID2D1StrokeStyle>> = const { RefCell::new(None) };
}

fn mul(m: &Matrix3x2, o: &Matrix3x2) -> Matrix3x2 {
    Matrix3x2 {
        M11: m.M11 * o.M11 + m.M12 * o.M21, M12: m.M11 * o.M12 + m.M12 * o.M22,
        M21: m.M21 * o.M11 + m.M22 * o.M21, M22: m.M21 * o.M12 + m.M22 * o.M22,
        M31: m.M31 * o.M11 + m.M32 * o.M21 + o.M31, M32: m.M31 * o.M12 + m.M32 * o.M22 + o.M32,
    }
}

fn pt(x: f32, y: f32) -> D2D_POINT_2F { D2D_POINT_2F { x, y } }

/// Draw `f` in 48-grid units, at (x, y) and `size` pixels square.
fn on_grid(rt: &ID2D1RenderTarget, x: f32, y: f32, size: f32, f: impl FnOnce()) {
    // SAFETY: `rt` is a live render target the caller is drawing on; `old` is a local the transform is read into.
    unsafe {
        let mut old = Matrix3x2::default();
        rt.GetTransform(&mut old);
        let k = size / 48.0;
        rt.SetTransform(&mul(&crate::path::transform(k, 0.0, 0.0, k, x, y), &old));
        f();
        rt.SetTransform(&old);
    }
}

/// The folder at (x, y), `size` square, `open` from 0 (shut) to 1 (open), with `glyph` printed on its front.
pub fn draw(g: &Gfx, c: &Canvas, rt: &ID2D1RenderTarget, x: f32, y: f32, size: f32, glyph: Option<&'static str>, open: f32) {
    // SAFETY: Direct2D calls on the caller's live render target and factory, with brushes and geometries made here
    // and alive until the end of the closure; every pointer argument is a reference to a local.
    on_grid(rt, x, y, size, || unsafe {
        c.fill_round2(3.0, 5.0, 17.0, 8.0, 4.0, 0.0, BACK); // tab
        c.fill_round(3.0, 9.0, 42.0, 34.0, 5.0, BACK); // back
        // The papers inside lift a little as the front tips open.
        let lift = -4.0 * ease_out(seg(open, 0.05, 0.55));
        c.fill_round(7.0, 9.0 + lift, 34.0, 24.0, 3.0, PAPER_BACK);
        c.fill_round(10.0, 12.0 + lift, 28.0, 21.0, 3.0, WHITE);

        // The front tips up to 42° toward you. A point on it, seen in perspective: it drops as the front leans out
        // and its upper part, being nearer, looks a little wider.
        let a = 42f32.to_radians() * ease_out(seg(open, 0.0, 0.5));
        let (cos, sin) = (a.cos(), a.sin());
        let p = |px: f32, py: f32| {
            let h = B - py;
            let k = 1.0 + 0.35 * sin * (h / (B - T));
            pt(CX + (px - CX) * k, B - h * cos)
        };
        let Ok(brush) = rt.CreateSolidColorBrush(&MAIN.d2d(), None) else { return };
        if let Ok(geo) = rounded_quad(g, [p(L, T), p(R, T), p(R, B), p(L, B)], 5.0) { rt.FillGeometry(&geo, &brush, None); }
        brush.SetColor(&EDGE.d2d());
        rt.DrawLine(p(L + 4.0, T + 0.5), p(R - 4.0, T + 0.5), &brush, 1.0, None);

        // The symbol, printed on the front (18 px, centred at 24, 29.5). The front is nearly flat, so the perspective
        // is taken as an affine map through three of its points; the line width stays the same.
        if let Some(d) = glyph {
            let at = |gx: f32, gy: f32| p(24.0 + (gx - 12.0) * 0.75, 29.5 + (gy - 12.0) * 0.75);
            let (o, ex, ey) = (at(0.0, 0.0), at(24.0, 0.0), at(0.0, 24.0));
            let m = crate::path::transform((ex.x - o.x) / 24.0, (ex.y - o.y) / 24.0, (ey.x - o.x) / 24.0, (ey.y - o.y) / 24.0, o.x, o.y);
            let geo = GLYPHS.with(|gl| gl.borrow_mut().entry(d).or_insert_with(|| crate::path::geometry(&g.factory, d, 1.0).unwrap()).clone());
            if let Ok(t) = g.factory.CreateTransformedGeometry(&geo, &m) {
                brush.SetColor(&WHITE.d2d());
                let style = round_style(g);
                rt.DrawGeometry(&t, &brush, if d == DOWNLOAD { 2.0 } else { 1.7 }, style.as_ref());
            }
        }
    });
}

fn round_style(g: &Gfx) -> Option<ID2D1StrokeStyle> {
    ROUND.with(|r| {
        if r.borrow().is_none() {
            let props = D2D1_STROKE_STYLE_PROPERTIES {
                startCap: D2D1_CAP_STYLE_ROUND, endCap: D2D1_CAP_STYLE_ROUND, dashCap: D2D1_CAP_STYLE_ROUND,
                lineJoin: D2D1_LINE_JOIN_ROUND, miterLimit: 10.0, dashStyle: D2D1_DASH_STYLE_SOLID, dashOffset: 0.0,
            };
            // SAFETY: `props` is a local that outlives the call; no dash array is passed.
            *r.borrow_mut() = unsafe { ID2D1Factory::CreateStrokeStyle(&g.factory, &props, None).ok() };
        }
        r.borrow().clone()
    })
}

/// A four-cornered shape with rounded corners (quadratic curves through each corner, as WPF's RoundedQuad).
fn rounded_quad(g: &Gfx, pts: [D2D_POINT_2F; 4], r: f32) -> windows::core::Result<ID2D1Geometry> {
    let toward = |from: D2D_POINT_2F, to: D2D_POINT_2F, d: f32| {
        let (vx, vy) = (to.x - from.x, to.y - from.y);
        let len = (vx * vx + vy * vy).sqrt();
        if len < 0.001 { from } else { let k = d.min(len / 2.0) / len; pt(from.x + vx * k, from.y + vy * k) }
    };
    // SAFETY: the geometry and its sink are made here and ours; the sink is used only between Open and Close.
    unsafe {
        let geo = g.factory.CreatePathGeometry()?;
        let sink = geo.Open()?;
        for i in 0..4 {
            let (prev, c, next) = (pts[(i + 3) % 4], pts[i], pts[(i + 1) % 4]);
            let (s, e) = (toward(c, prev, r), toward(c, next, r));
            if i == 0 { sink.BeginFigure(s, D2D1_FIGURE_BEGIN_FILLED); } else { sink.AddLine(s); }
            sink.AddQuadraticBezier(&D2D1_QUADRATIC_BEZIER_SEGMENT { point1: c, point2: e });
        }
        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
        sink.Close()?;
        Ok(geo.into())
    }
}

/// A stack's "newest file" icon: the file's icon on a little pile of two tilted pages, on a 48 grid.
pub fn newest(c: &Canvas, rt: &ID2D1RenderTarget, x: f32, y: f32, size: f32, icon: Option<&Icon>) {
    // SAFETY: Direct2D calls on the caller's live render target; the transforms are locals read into and set back.
    on_grid(rt, x, y, size, || unsafe {
        for (angle, shade) in [(-9.0f32, 0xC8u8), (7.0, 0xDD)] {
            let mut old = Matrix3x2::default();
            rt.GetTransform(&mut old);
            let (s, co) = angle.to_radians().sin_cos();
            // Rotate about the middle (24, 24).
            let m = crate::path::transform(co, s, -s, co, 24.0 - 24.0 * co + 24.0 * s, 24.0 - 24.0 * s - 24.0 * co);
            rt.SetTransform(&mul(&m, &old));
            c.fill_round(9.0, 5.0, 30.0, 38.0, 3.0, Rgba(shade, shade + 6, shade + 14, 255));
            rt.SetTransform(&old);
        }
        if let Some(i) = icon { c.bitmap_hq(i, 5.0, 5.0, 38.0, 38.0); }
    });
}
