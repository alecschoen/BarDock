//! Live previews of an app's windows above its dock icon (WindowPreview.cs): the app's name, then one tile per
//! window, its icon, title and a × in a row above a live picture with rounded corners. The tile under the mouse
//! lights up; click it to switch to that window, the × (or a middle-click) closes it. A minimized window has no
//! live picture: it shows the one taken while it was last on screen (snapshots.rs).
//!
//! How it's drawn: Windows paints live thumbnails only onto ordinary windows, so they go onto the panel's blur
//! window, which sits right under the see-through content. The content draws the glass tint around the
//! thumbnails (rounding their corners off), the text and the hover outline.

use std::cell::RefCell;
use std::rc::Rc;

use windows::core::Interface;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;

use crate::gfx::{Canvas, Icon, Rgba, TextStyle, Weight};
use crate::theme::Theme;
use crate::ui::menu::icons;
use crate::ui::panel::{BlurShape, Opts, Panel, View, Visual};
use crate::ui::{self, Ui};

const M: f32 = 24.0; // room for the shadow
const PAD: f32 = 10.0;
const HEADER_H: f32 = 16.0;
const HEADER_GAP: f32 = 4.0;
const BOX_W: f32 = 168.0;
const BOX_H: f32 = 104.0;
const RADIUS: f32 = 14.0;
const EDGE: f32 = 8.0;
const TILE_P: f32 = 6.0;
const ROW_H: f32 = 24.0;
const ROW_GAP: f32 = 4.0;
const COL_GAP: f32 = 4.0;
const PIC_R: f32 = 8.0;
const TILE_R: f32 = 10.0;
const TILE_W: f32 = BOX_W + 2.0 * TILE_P;
const TILE_H: f32 = TILE_P + ROW_H + ROW_GAP + BOX_H + TILE_P;
pub(super) const MAX_WINDOWS: usize = 5;

#[derive(Clone, Copy, Default)]
struct R { x: f32, y: f32, w: f32, h: f32 }

struct Win { hwnd: HWND, title: String, minimized: bool }


struct State {
    name: String,
    wins: Vec<Win>,
    icon: Option<Rc<Icon>>,
    cw: f32,
    ch: f32,
    boxes: Vec<R>,
    /// Where each live picture is (None: no live picture).
    holes: Vec<Option<R>>,
    tint: Rgba,
    /// Where the panel should be (screen pixels) and its size (DIPs).
    at: (i32, i32),
    size: (f32, f32),
    shadow: Option<([f32; 2], ID2D1Bitmap)>,
    on_pick: Rc<dyn Fn(HWND)>,
    on_close: Rc<dyn Fn(HWND)>,
}

struct PreviewView(Rc<RefCell<State>>);

pub(super) struct Preview {
    panel: Panel,
    st: Rc<RefCell<State>>,
    thumbs: Vec<isize>,
    pub key: String,
    /// The card on screen (pixels).
    pub card_px: RECT,
}

/// What a preview shows; when this is unchanged there is nothing to redraw.
pub(super) fn key_of(windows: &[crate::hub::AppWindow]) -> String {
    windows.iter().take(MAX_WINDOWS).map(|w| format!("{}:{}:{}", w.hwnd.0 as isize, w.title, w.minimized)).collect::<Vec<_>>().join(",")
}

fn tint_of(t: &Theme) -> Rgba {
    let blur = ui::settings().blur;
    let dark = t.fg.0 > 128;
    if t.glass { t.card_bg } else if dark { Rgba(30, 30, 38, if blur { 205 } else { 245 }) } else { Rgba(248, 248, 252, if blur { 220 } else { 248 }) }
}

impl Preview {
    /// Show the windows of an app, centred on `anchor_x`, bottom at `bottom_y` (screen pixels). `prev`: the preview
    /// already open, reused (no fade).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn present(prev: Option<Preview>, name: &str, windows: &[crate::hub::AppWindow], icon: Option<Rc<Icon>>, anchor_x: i32, bottom_y: i32,
        scale: f32, on_pick: Rc<dyn Fn(HWND)>, on_close: Rc<dyn Fn(HWND)>) -> Option<Preview> {
        let wins: Vec<Win> = windows.iter().take(MAX_WINDOWS).map(|w| Win { hwnd: w.hwnd, title: w.title.clone(), minimized: w.minimized }).collect();
        let n = wins.len().max(1) as f32;
        let cw = 2.0 * EDGE + n * TILE_W + (n - 1.0) * COL_GAP;
        let ch = PAD + HEADER_H + HEADER_GAP + TILE_H + EDGE;
        let (ww, wh) = (cw + 2.0 * M, ch + 2.0 * M);
        let p = |v: f32| (v * scale).round() as i32;

        // Where the card goes on screen, kept on the monitor.
        let mon = {
            let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
            let _ = GetMonitorInfoW(MonitorFromPoint(POINT { x: anchor_x, y: bottom_y }, MONITOR_DEFAULTTONEAREST), &mut mi);
            mi.rcMonitor
        };
        let (cwpx, chpx, m, gap) = (p(cw), p(ch), p(M), p(8.0));
        let card_x = (anchor_x - cwpx / 2).clamp(mon.left + gap, (mon.left + gap).max(mon.right - cwpx - gap));
        let card_y = (mon.top + gap).max(bottom_y - chpx);
        let card_px = RECT { left: card_x, top: card_y, right: card_x + cwpx, bottom: card_y + chpx };
        let (x, y) = (card_x - m, card_y - m);

        let boxes: Vec<R> = (0..wins.len()).map(|i| R {
            x: EDGE + i as f32 * (TILE_W + COL_GAP) + TILE_P, y: PAD + HEADER_H + HEADER_GAP + TILE_P + ROW_H + ROW_GAP, w: BOX_W, h: BOX_H,
        }).collect();
        let t = ui::theme();
        let fresh = || Rc::new(RefCell::new(State {
            name: String::new(), wins: Vec::new(), icon: None, cw, ch, boxes: Vec::new(), holes: Vec::new(), tint: tint_of(&t),
            at: (x, y), size: (ww, wh), shadow: None, on_pick: on_pick.clone(), on_close: on_close.clone(),
        }));
        let mut pv = match prev {
            Some(pv) if pv.panel.is_open() && (pv.panel.scale() - scale).abs() < 0.01 => pv,
            other => {
                if let Some(o) = other { o.dismiss(); }
                let st = fresh();
                let o = Opts { x, y, w: ww, h: wh, activate: false, dismiss: false, anchor: None, app_window: false, title: "BarDock preview".into(), passive: false };
                let panel = Panel::open(PreviewView(st.clone()), o)?;
                Preview { panel, st, thumbs: Vec::new(), key: String::new(), card_px }
            }
        };
        pv.key = key_of(windows);
        pv.card_px = card_px;

        // Live thumbnails first: their real shapes decide where the glass has holes.
        pv.clear_thumbs();
        let pane = pv.panel.blur_hwnd();
        let mut holes = Vec::new();
        for (i, w) in wins.iter().enumerate() {
            let bx = boxes[i];
            let mut hole = None;
            if let (false, Some(pane)) = (w.minimized, pane) {
                // SAFETY: `pane` is the preview's own live blur window; a source window that's gone just fails.
                if let Ok(th) = unsafe { DwmRegisterThumbnail(pane, w.hwnd) } {
                    pv.thumbs.push(th);
                    // SAFETY: `th` was just registered and is kept in pv.thumbs until clear_thumbs unregisters it.
                    let src = unsafe { DwmQueryThumbnailSourceSize(th) }.unwrap_or_default();
                    if src.cx > 0 && src.cy > 0 {
                        let k = (BOX_W / src.cx as f32 * scale).min(BOX_H / src.cy as f32 * scale);
                        let (tw, th2) = (src.cx as f32 * k / scale, src.cy as f32 * k / scale);
                        let h = R { x: bx.x + (BOX_W - tw) / 2.0, y: bx.y + (BOX_H - th2) / 2.0, w: tw, h: th2 };
                        let props = DWM_THUMBNAIL_PROPERTIES {
                            dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_VISIBLE | DWM_TNP_OPACITY | DWM_TNP_SOURCECLIENTAREAONLY,
                            rcDestination: RECT { left: p(M + h.x), top: p(M + h.y), right: p(M + h.x + h.w), bottom: p(M + h.y + h.h) },
                            opacity: 255, fVisible: TRUE, fSourceClientAreaOnly: FALSE, ..Default::default()
                        };
                        // SAFETY: `th` is the live thumbnail registered above; `props` is a local.
                        let _ = unsafe { DwmUpdateThumbnailProperties(th, &props) };
                        hole = Some(h);
                    }
                }
            }
            holes.push(hole);
        }
        {
            let mut s = pv.st.borrow_mut();
            s.name = name.into();
            s.wins = wins;
            s.icon = icon;
            s.cw = cw; s.ch = ch;
            s.boxes = boxes;
            s.holes = holes;
            s.tint = tint_of(&t);
            s.at = (x, y);
            s.size = (ww, wh);
            s.on_pick = on_pick;
            s.on_close = on_close;
        }
        pv.panel.invalidate();
        Some(pv)
    }

    fn clear_thumbs(&mut self) {
        // SAFETY: each id came from DwmRegisterThumbnail and is drained out, so it's unregistered exactly once.
        for t in self.thumbs.drain(..) { let _ = unsafe { DwmUnregisterThumbnail(t) }; }
    }

    pub(super) fn contains(&self, p: POINT) -> bool {
        let c = self.card_px;
        self.panel.is_open() && p.x >= c.left && p.x < c.right && p.y >= c.top && p.y < c.bottom
    }

    pub(super) fn dismiss(mut self) {
        self.clear_thumbs();
        self.panel.close();
    }
}

impl View for PreviewView {
    fn ui(&mut self, ui: &mut Ui) {
        let t = ui::theme();
        let mut s = self.0.borrow_mut();
        ui.move_to(s.at.0, s.at.1);
        ui.set_size(s.size.0, s.size.1);
        let (cw, ch, tint) = (s.cw, s.ch, s.tint);
        ui.blur(&[BlurShape::round(M, M, cw, ch, (RADIUS * ui.scale).round() / ui.scale)]);
        ui.region(&[[M, M, cw, ch]]);
        // Fade in (130 ms, easing out).
        let op = if ui::motion::current() == ui::motion::Level::Off { 1.0 } else {
            let u = (ui.time() / 0.13).min(1.0);
            if u < 1.0 { ui.animate(); }
            1.0 - (1.0 - u).powi(3)
        };
        ui.visual(Visual { opacity: op, ..Default::default() });

        let c = ui.c;
        // The shadow, with the card's outline cut out so it never darkens the glass.
        let key = [cw, ch];
        if s.shadow.as_ref().map(|x| x.0 != key).unwrap_or(true) { s.shadow = shadow_bitmap(c, cw, ch).map(|b| (key, b)); }
        if let Some((_, b)) = &s.shadow {
            let dst = D2D_RECT_F { left: 0.0, top: 0.0, right: cw + 2.0 * M, bottom: ch + 2.0 * M };
            // SAFETY: drawing on the canvas's live target, inside this frame's BeginDraw; the bitmap was made from it.
            unsafe { c.target().DrawBitmap(b, Some(&dst), 0.38, D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR, None); }
        }

        // Glass tint everywhere except over the live pictures, whose corners it rounds off.
        let holes: Vec<R> = s.holes.iter().flatten().map(|h| R { x: M + h.x, y: M + h.y, ..*h }).collect();
        // SAFETY: geometries made from the canvas's live factory and filled on its target during this frame's draw.
        unsafe {
            let f = &c.gfx().factory;
            let mut geos: Vec<Option<ID2D1Geometry>> = Vec::new();
            if let Ok(g) = f.CreateRoundedRectangleGeometry(&rrect(M, M, cw, ch, RADIUS)) { geos.push(g.cast().ok()); }
            for h in &holes { if let Ok(g) = f.CreateRoundedRectangleGeometry(&rrect(h.x, h.y, h.w, h.h, PIC_R)) { geos.push(g.cast().ok()); } }
            fill_group(c, &geos, tint);
            // The tint is see-through glass; over a picture's square corners it needs to be thicker to hide them.
            for h in &holes {
                let sq = f.CreateRectangleGeometry(&D2D_RECT_F { left: h.x, top: h.y, right: h.x + h.w, bottom: h.y + h.h }).ok().and_then(|g| g.cast().ok());
                let rd = f.CreateRoundedRectangleGeometry(&rrect(h.x, h.y, h.w, h.h, PIC_R)).ok().and_then(|g| g.cast().ok());
                fill_group(c, &[sq, rd], Rgba(tint.0, tint.1, tint.2, 215));
            }
        }
        c.stroke_round(M, M, cw, ch, RADIUS, 1.0, t.edge);

        let mut ns = TextStyle { size: 12.0, weight: Weight::Semibold, ..Default::default() };
        ns.max_w = Some(cw - 2.0 * PAD);
        let nt = ui.text(&s.name, &ns);
        c.text_on(&nt, M + EDGE + TILE_P + 2.0, M + PAD - 1.0, t.fg, tint);

        let box_bg = Theme::with_alpha(t.fg, 0.08);
        let lit = Theme::with_alpha(t.fg, 0.12);
        let mut act: Option<(bool, HWND)> = None;
        for i in 0..s.wins.len() {
            let bx = s.boxes[i];
            let bx = R { x: M + bx.x, y: M + bx.y, ..bx };
            let tile = R { x: bx.x - TILE_P, y: bx.y - ROW_GAP - ROW_H - TILE_P, w: TILE_W, h: TILE_H };
            let hwnd = s.wins[i].hwnd;
            let cell = ui.hit(("pv", i), tile.x, tile.y, tile.w, tile.h);
            let (xx, xy) = (tile.x + tile.w - (TILE_P - 1.0) - 22.0, tile.y + TILE_P + (ROW_H - 22.0) / 2.0);
            let close = ui.hit(("pvx", i), xx, xy, 22.0, 22.0);
            ui.tip(&close, "Close window");

            // No live picture (minimized): the last one taken while it was on screen, else the app's icon.
            let mut pic = s.holes[i].map(|h| R { x: M + h.x, y: M + h.y, ..h });
            if pic.is_none() {
                let shot = super::snapshots::get(hwnd);
                let (mut iw, mut ih) = (0u32, 0u32);
                // SAFETY: the snapshot's WIC source is alive while `shot` is held; GetSize writes two u32 locals.
                if let Some(sh) = &shot { unsafe { let _ = sh.source().GetSize(&mut iw, &mut ih); } }
                if let (Some(sh), true) = (&shot, iw > 0 && ih > 0) {
                    let k = (BOX_W / iw as f32).min(BOX_H / ih as f32);
                    let (tw, th) = (iw as f32 * k, ih as f32 * k);
                    let r = R { x: bx.x + (BOX_W - tw) / 2.0, y: bx.y + (BOX_H - th) / 2.0, w: tw, h: th };
                    c.layer(Some((r.x, r.y, r.w, r.h, PIC_R)), 1.0, || c.bitmap_hq(sh, r.x, r.y, r.w, r.h));
                    pic = Some(r);
                } else {
                    c.fill_round(bx.x, bx.y, BOX_W, BOX_H, PIC_R, box_bg);
                    if let Some(ic) = &s.icon { c.bitmap_hq(ic, bx.x + (BOX_W - 40.0) / 2.0, bx.y + (BOX_H - 40.0) / 2.0, 40.0, 40.0); }
                    pic = Some(bx);
                }
            }
            let pic = pic.unwrap();

            // The tile counts as under the mouse on its × too (the × is a hit area of its own on top of it).
            let lit_tile = cell.hovered || close.hovered;

            // The light tile behind the window under the mouse, around (not over) its picture.
            if lit_tile {
                // SAFETY: geometries made from the canvas's live factory and filled on its target during this frame's draw.
                unsafe {
                    let f = &c.gfx().factory;
                    let a = f.CreateRoundedRectangleGeometry(&rrect(tile.x, tile.y, tile.w, tile.h, TILE_R)).ok().and_then(|g| g.cast().ok());
                    let b = f.CreateRoundedRectangleGeometry(&rrect(pic.x, pic.y, pic.w, pic.h, PIC_R)).ok().and_then(|g| g.cast().ok());
                    fill_group(c, &[a, b], lit);
                }
            }
            let under = if lit_tile { crate::ui::ctx::lerp(tint, Rgba(lit.0, lit.1, lit.2, 255), lit.3 as f32 / 255.0) } else { tint };

            // The row above the picture: icon, title, ×.
            let row_y = tile.y + TILE_P;
            if let Some(ic) = &s.icon { c.bitmap_hq(ic, bx.x + 2.0, row_y + (ROW_H - 14.0) / 2.0, 14.0, 14.0); }
            let text_x = bx.x + if s.icon.is_some() { 22.0 } else { 4.0 };
            let mut ts = TextStyle { size: 11.0, ..Default::default() };
            ts.max_w = Some((bx.x + BOX_W - 26.0 - text_x).max(0.0));
            let tt = ui.text(&s.wins[i].title, &ts);
            c.text_on(&tt, text_x, row_y + (ROW_H - 15.0) / 2.0, if lit_tile { t.fg } else { t.sub }, under);
            if lit_tile {
                let hot = close.hovered;
                if hot { c.fill_round(xx, xy, 22.0, 22.0, 6.0, Rgba(0xE0, 0x3E, 0x3E, 255)); }
                c.line_icon(icons::CLOSE, xx + 6.0, xy + 6.0, 10.0, 2.2, if hot { Rgba(255, 255, 255, 255) } else { t.sub });
            }
            // The × or a middle-click anywhere on the tile closes the window.
            if close.clicked || cell.middle_clicked || close.middle_clicked { act = Some((true, hwnd)); } else if cell.clicked { act = Some((false, hwnd)); }
        }
        if let Some((closing, h)) = act {
            let f = if closing { s.on_close.clone() } else { s.on_pick.clone() };
            ui::later(move || f(h));
        }
    }
}

fn rrect(x: f32, y: f32, w: f32, h: f32, r: f32) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT { rect: D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + h }, radiusX: r, radiusY: r }
}

/// Fill shapes with the even-odd rule (a shape inside another cuts a hole).
unsafe fn fill_group(c: &Canvas, geos: &[Option<ID2D1Geometry>], col: Rgba) {
    // SAFETY: the canvas's factory and target are alive while `c` is borrowed; the group and brush are made here,
    // and the geometry slice outlives the call that copies it.
    unsafe {
        let Ok(g) = c.gfx().factory.CreateGeometryGroup(D2D1_FILL_MODE_ALTERNATE, geos) else { return };
        let Ok(b) = c.target().CreateSolidColorBrush(&col.d2d(), None) else { return };
        c.target().FillGeometry(&g, &b, None);
    }
}

/// WPF's DropShadowEffect (blur 34, 10 down) of a black rounded card inset a little, with the card cut out.
fn shadow_bitmap(c: &Canvas, cw: f32, ch: f32) -> Option<ID2D1Bitmap> {
    // SAFETY: the layers, brushes and effect are made here from the canvas's live target and alive to the end.
    // Each SetValue gets bytes of its property's exact type (an f32, then a u32 enum).
    unsafe {
        let rt = c.target();
        let size = D2D_SIZE_F { width: cw + 2.0 * M, height: ch + 2.0 * M };
        let shape_rt = rt.CreateCompatibleRenderTarget(Some(&size), None, None, D2D1_COMPATIBLE_RENDER_TARGET_OPTIONS_NONE).ok()?;
        shape_rt.BeginDraw();
        shape_rt.Clear(Some(&D2D1_COLOR_F::default()));
        let black = shape_rt.CreateSolidColorBrush(&Rgba(0, 0, 0, 255).d2d(), None).ok()?;
        shape_rt.FillRoundedRectangle(&rrect(M + 6.0, M + 6.0, cw - 12.0, (ch - 8.0).max(0.0), RADIUS), &black);
        shape_rt.EndDraw(None, None).ok()?;
        let shape: ID2D1Image = shape_rt.GetBitmap().ok()?.cast().ok()?;

        let out = rt.CreateCompatibleRenderTarget(Some(&size), None, None, D2D1_COMPATIBLE_RENDER_TARGET_OPTIONS_NONE).ok()?;
        let dc: ID2D1DeviceContext = out.cast().ok()?;
        out.BeginDraw();
        out.Clear(Some(&D2D1_COLOR_F::default()));
        let blur = dc.CreateEffect(&windows::Win32::Graphics::Direct2D::CLSID_D2D1GaussianBlur).ok()?;
        blur.SetInput(0, &shape, true);
        // WPF's blur radius is three standard deviations.
        let sd: f32 = 34.0 / 3.0;
        let _ = blur.SetValue(D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION.0 as u32, D2D1_PROPERTY_TYPE_FLOAT, &sd.to_le_bytes());
        let q = D2D1_GAUSSIANBLUR_OPTIMIZATION_QUALITY.0 as u32;
        let _ = blur.SetValue(D2D1_GAUSSIANBLUR_PROP_OPTIMIZATION.0 as u32, D2D1_PROPERTY_TYPE_ENUM, &q.to_le_bytes());
        let img = blur.GetOutput().ok()?;
        dc.DrawImage(&img, Some(&D2D_POINT_2F { x: 0.0, y: 10.0 }), None, D2D1_INTERPOLATION_MODE_LINEAR, D2D1_COMPOSITE_MODE_SOURCE_OVER);
        dc.DrawImage(&shape, None, None, D2D1_INTERPOLATION_MODE_LINEAR, D2D1_COMPOSITE_MODE_SOURCE_OVER);
        dc.SetPrimitiveBlend(D2D1_PRIMITIVE_BLEND_COPY);
        let clear = out.CreateSolidColorBrush(&D2D1_COLOR_F::default(), None).ok()?;
        out.FillRoundedRectangle(&rrect(M, M, cw, ch, RADIUS), &clear);
        dc.SetPrimitiveBlend(D2D1_PRIMITIVE_BLEND_SOURCE_OVER);
        out.EndDraw(None, None).ok()?;
        out.GetBitmap().ok()
    }
}

// ───────────────────────── the dock's side ─────────────────────────

use super::{with_dock, Dock, Kind, BOTTOM_MARGIN, MAX_SCALE, PAD as DOCK_PAD};
use std::time::Instant;
use crate::win::{GetCursorPos, GetMonitorInfoW, MonitorFromPoint, PostMessageW};

impl Dock {
    /// The mouse moved onto another icon: a preview follows after a moment, or straight away when one is open.
    pub(super) fn on_hover_changed(&mut self) {
        let st = ui::settings();
        let it = self.hover.as_ref().and_then(|k| self.item(k));
        let ok = st.dock_previews && it.map(|i| i.kind == Kind::App && !i.windows.is_empty()).unwrap_or(false)
            && !self.fan_open && !self.menu_open && self.drag.is_none() && self.press.is_none();
        ui::cancel_after(std::mem::take(&mut self.preview_timer));
        if !ok { return; }
        let key = self.hover.clone().unwrap_or_default();
        if self.preview.is_some() {
            if self.preview_item.as_deref() != Some(key.as_str()) { self.show_preview(&key, false); }
            return;
        }
        let id = self.id;
        self.preview_timer = ui::after(450, move || with_dock(id, |d| { d.preview_timer = 0; d.maybe_show_preview(); }));
    }

    fn maybe_show_preview(&mut self) {
        let Some(key) = self.hover.clone() else { return };
        let Some(it) = self.item(&key) else { return };
        if it.kind != Kind::App || it.windows.is_empty() || self.fan_open || self.menu_open || self.slide.value > 0.5 { return; }
        self.show_preview(&key, false);
    }

    pub(super) fn show_preview(&mut self, key: &str, only_if_changed: bool) {
        let Some(it) = self.item(key) else { return };
        if only_if_changed && self.preview_item.as_deref() == Some(key) && self.preview.as_ref().map(|p| p.key == key_of(&it.windows)).unwrap_or(false) { return; }
        let p = |v: f32| (v * self.scale).round() as i32;
        // Above the icon at full magnification, so the card never covers it.
        let icon_top = self.win_h - BOTTOM_MARGIN - DOCK_PAD - self.s * MAX_SCALE;
        let (ax, by) = (self.win.left + p(it.x + it.size / 2.0), self.win.top + p(icon_top - 8.0));
        let icon = it.icon.as_ref().and_then(|k| self.icons.get(k).cloned());
        let (name, wins) = (it.name.clone(), it.windows.clone());
        let id = self.id;
        let on_pick: Rc<dyn Fn(HWND)> = Rc::new(move |h| with_dock(id, move |d| {
            d.hide_preview();
            super::items::activate(h);
            crate::hub::refresh();
        }));
        let on_close: Rc<dyn Fn(HWND)> = Rc::new(move |h| {
            // Ask the window to close, like its own × (an app can still ask to save first).
            use windows::Win32::UI::WindowsAndMessaging::{SC_CLOSE, WM_SYSCOMMAND};
            let _ = PostMessageW(h, WM_SYSCOMMAND, WPARAM(SC_CLOSE as usize), LPARAM(0));
            let mut at = POINT::default();
            if GetCursorPos(&mut at).is_ok() { with_dock(id, move |d| d.preview_hold = Some(at)); }
            ui::after(300, crate::hub::refresh);
            ui::after(1000, crate::hub::refresh);
        });
        let prev = self.preview.take();
        self.preview = Preview::present(prev, &name, &wins, icon, ax, by, self.scale, on_pick, on_close);
        if self.preview.is_none() { crate::log("preview: could not open"); }
        self.preview_item = self.preview.as_ref().map(|_| key.to_string());
        self.preview_leave = None;
        self.kick();
    }

    pub(super) fn hide_preview(&mut self) {
        ui::cancel_after(std::mem::take(&mut self.preview_timer));
        let Some(p) = self.preview.take() else { return };
        p.dismiss();
        self.preview_item = None;
        self.preview_leave = None;
        self.preview_hold = None;
        self.kick();
    }

    /// The windows changed: the preview follows them, or goes when its app has none left.
    pub(super) fn update_preview(&mut self) {
        let Some(key) = self.preview_item.clone() else { return };
        if self.item(&key).map(|i| i.windows.is_empty()).unwrap_or(true) { self.hide_preview(); } else { self.show_preview(&key, true); }
    }

    /// Keep the preview open while the mouse is on the icon, on the card, or crossing the gap between them.
    pub(super) fn check_preview_hover(&mut self, pt: POINT) {
        let (Some(pv), Some(key)) = (&self.preview, &self.preview_item) else { return };
        let Some(it) = self.item(key) else { return };
        let p = |v: f32| (v * self.scale).round() as i32;
        let card = pv.card_px;
        let (l, r) = (self.win.left + p(it.x) - 4, self.win.left + p(it.x + it.size) + 4);
        let bridge = pt.x >= l && pt.x <= r && pt.y >= card.bottom - 2 && pt.y <= self.win.bottom;
        let mut over = pv.contains(pt) || bridge || self.hover.as_deref() == Some(key.as_str());
        if let Some(h) = self.preview_hold {
            if (pt.x - h.x).abs() <= 4 && (pt.y - h.y).abs() <= 4 { over = true; } else { self.preview_hold = None; }
        }
        if over { self.preview_leave = None; }
        else if let Some(t) = self.preview_leave { if t.elapsed().as_millis() > 250 { self.hide_preview(); } }
        else { self.preview_leave = Some(Instant::now()); }
    }
}
