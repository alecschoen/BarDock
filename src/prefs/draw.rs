//! Pictures the Settings window draws that the canvas has no call for: gradients, soft circles, the knob's
//! shadow, and BarDock's folder (FolderIcon, closed) with any of its symbols.

use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;

use crate::gfx::{Canvas, Rgba};

fn stops(c: &Canvas, stops: &[(f32, Rgba)]) -> Option<ID2D1GradientStopCollection> {
    let s: Vec<D2D1_GRADIENT_STOP> = stops.iter().map(|&(p, col)| D2D1_GRADIENT_STOP { position: p, color: col.d2d() }).collect();
    // WPF mixes gradient colours in sRGB, as D2D does with gamma 2.2.
    // SAFETY: `s` is a local slice of stops and the target belongs to the canvas being drawn.
    unsafe { c.target().CreateGradientStopCollection(&s, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP).ok() }
}

fn rrect(x: f32, y: f32, w: f32, h: f32, r: f32) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT { rect: D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + h }, radiusX: r, radiusY: r }
}

/// A radial gradient centred at (cx, cy) with radius `r`, filling `rect`.
pub fn radial(c: &Canvas, rect: (f32, f32, f32, f32), cx: f32, cy: f32, r: f32, st: &[(f32, Rgba)]) {
    let Some(sc) = stops(c, st) else { return };
    // SAFETY: the target belongs to the canvas being drawn, and the stop collection was made from that same target; `props` and the rectangle are locals.
    unsafe {
        let props = D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
            center: D2D_POINT_2F { x: cx, y: cy }, gradientOriginOffset: D2D_POINT_2F { x: 0.0, y: 0.0 }, radiusX: r, radiusY: r,
        };
        if let Ok(b) = c.target().CreateRadialGradientBrush(&props, None, &sc) {
            c.target().FillRectangle(&D2D_RECT_F { left: rect.0, top: rect.1, right: rect.0 + rect.2, bottom: rect.1 + rect.3 }, &b);
        }
    }
}

/// A circle, its edge softened by `soft` DIPs (WPF's BlurEffect of that radius on a plain circle).
pub fn soft_circle(c: &Canvas, cx: f32, cy: f32, r: f32, soft: f32, col: Rgba) {
    if soft <= 0.0 { c.fill_ellipse(cx, cy, r, r, col); return; }
    let outer = r + soft;
    let clear = Rgba(col.0, col.1, col.2, 0);
    radial(c, (cx - outer, cy - outer, outer * 2.0, outer * 2.0), cx, cy, outer, &[(0.0, col), ((r - soft) / outer, col), (1.0, clear)]);
}

/// A white knob with WPF's DropShadowEffect (blur 4, depth 1, opacity 0.4) under it.
pub fn knob(c: &Canvas, cx: f32, cy: f32, r: f32) {
    let (sx, sy, sr) = (cx + 0.7, cy + 0.7, r + 2.0);
    radial(c, (sx - sr, sy - sr, sr * 2.0, sr * 2.0), sx, sy, sr, &[(0.0, Rgba(0, 0, 0, 102)), ((r - 2.0) / sr, Rgba(0, 0, 0, 102)), (1.0, Rgba(0, 0, 0, 0))]);
    c.fill_ellipse(cx, cy, r, r, Rgba(255, 255, 255, 255));
}

// The symbols on a folder's front, on a 24 grid (FolderIcon's constants).
pub const DOWNLOAD: &str = "M12 5L12 19M19 12L12 19L5 12";
pub const DOCUMENT: &str = "M21 5L3 5M15 12L3 12M17 19L3 19";
pub const DESKTOP: &str = "M4 3L20 3A2 2 0 0 1 22 5L22 15A2 2 0 0 1 20 17L4 17A2 2 0 0 1 2 15L2 5A2 2 0 0 1 4 3ZM8 21L16 21M12 17L12 21";
pub const PICTURE: &str = "M5 3L19 3A2 2 0 0 1 21 5L21 19A2 2 0 0 1 19 21L5 21A2 2 0 0 1 3 19L3 5A2 2 0 0 1 5 3ZM7 9A2 2 0 1 0 11 9A2 2 0 1 0 7 9ZM21 15L17.914 11.914A2 2 0 0 0 15.086 11.914L6 21";
pub const MUSIC: &str = "M21 16L21 3A1 1 0 0 0 19.72 2.04L9.72 4.957A1 1 0 0 0 9 5.917L9 19M15 16A3 3 0 1 0 21 16A3 3 0 1 0 15 16ZM3 19A3 3 0 1 0 9 19A3 3 0 1 0 3 19Z";
pub const VIDEO: &str = "M5 3L19 3A2 2 0 0 1 21 5L21 19A2 2 0 0 1 19 21L5 21A2 2 0 0 1 3 19L3 5A2 2 0 0 1 5 3ZM9 9.003A1 1 0 0 1 10.517 8.144L15.514 11.141A1 1 0 0 1 15.514 12.859L10.517 15.856A1 1 0 0 1 9 14.996Z";

/// The Downloads folder.
pub fn downloads_dir() -> String {
    crate::settings::known_folder(&windows::Win32::UI::Shell::FOLDERID_Downloads)
}

/// FolderIcon.GlyphFor: the symbol for Downloads, Documents, Desktop, Pictures, Music or Videos; none for others.
pub fn glyph_for(folder: &str) -> Option<&'static str> {
    use windows::Win32::UI::Shell::*;
    if folder == crate::settings::PinnedApp::DOWNLOADS_PATH { return Some(DOWNLOAD); }
    let is = |id: &windows::core::GUID| {
        let p = crate::settings::known_folder(id);
        !p.is_empty() && p.trim_end_matches('\\').eq_ignore_ascii_case(folder.trim_end_matches('\\'))
    };
    if is(&FOLDERID_Downloads) { Some(DOWNLOAD) }
    else if is(&FOLDERID_Documents) { Some(DOCUMENT) }
    else if is(&FOLDERID_Desktop) { Some(DESKTOP) }
    else if is(&FOLDERID_Pictures) { Some(PICTURE) }
    else if is(&FOLDERID_Music) { Some(MUSIC) }
    else if is(&FOLDERID_Videos) { Some(VIDEO) }
    else { None }
}

/// BarDock's folder, closed, on its 48 grid, with a symbol on the front (or none).
pub fn folder(c: &Canvas, x: f32, y: f32, size: f32, glyph: Option<&str>) {
    let k = size / 48.0;
    let main = Rgba(0x2C, 0x9C, 0xB0, 255);
    let back = Rgba(0x22, 0x7A, 0x89, 255);
    let r = |xx: f32, yy: f32, w: f32, h: f32, rad: f32, col: Rgba| c.fill_round(x + xx * k, y + yy * k, w * k, h * k, rad * k, col);
    // The tab (rounded on top: its bottom is under the back).
    r(3.0, 5.0, 17.0, 8.0, 4.0, back);
    r(3.0, 9.0, 42.0, 34.0, 5.0, back);
    r(7.0, 9.0, 34.0, 24.0, 3.0, Rgba(0xE3, 0xE8, 0xEE, 255));
    r(10.0, 12.0, 28.0, 21.0, 3.0, Rgba(255, 255, 255, 255));
    r(3.0, 15.0, 42.0, 29.0, 5.0, main);
    c.line(x + 7.0 * k, y + 15.5 * k, x + 41.0 * k, y + 15.5 * k, k, Rgba(255, 255, 255, 0x59));
    if let Some(g) = glyph {
        // 18 px of the 24 grid, centred at (24, 29.5); 2 units wide for the arrow, 1.7 for the busier ones.
        let m = [0.75 * k, 0.0, 0.0, 0.75 * k, x + (24.0 - 9.0) * k, y + (29.5 - 9.0) * k];
        let t = if g == DOWNLOAD { 2.0 } else { 1.7 };
        c.stroke_path_t(g, m, t / 0.75, Rgba(255, 255, 255, 255));
    }
}

/// A rounded rectangle filled with WPF's relative linear gradient: `from` and `to` are fractions of the box. WPF
/// places the two points in the box and draws the gradient square to the line between them on screen (measured
/// against the C# preview), which is D2D's own linear gradient between those points.
pub fn linear_box(c: &Canvas, rect: (f32, f32, f32, f32), r: f32, from: (f32, f32), to: (f32, f32), st: &[(f32, Rgba)]) {
    let Some(sc) = stops(c, st) else { return };
    let at = |p: (f32, f32)| D2D_POINT_2F { x: rect.0 + p.0 * rect.2, y: rect.1 + p.1 * rect.3 };
    // SAFETY: the target belongs to the canvas being drawn, and the stop collection was made from that same target; `props` and the rectangle are locals.
    unsafe {
        let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES { startPoint: at(from), endPoint: at(to) };
        if let Ok(b) = c.target().CreateLinearGradientBrush(&props, None, &sc) {
            c.target().FillRoundedRectangle(&rrect(rect.0, rect.1, rect.2, rect.3, r), &b);
        }
    }
}

/// The keyboard focus ring: a 2 px line in the text colour just inside the control's edge, rounded as the control is
/// (where WPF draws a square dotted rectangle).
pub fn focus_ring(c: &Canvas, x: f32, y: f32, w: f32, h: f32, r: f32, col: Rgba) {
    c.stroke_round(x, y, w, h, r, 2.0, col);
}
