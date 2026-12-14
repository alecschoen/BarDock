//! The Control Center's main page: the grid of tiles (TileGrid.cs) and every tile at every size
//! (ControlCenter.Tile, Slider, SoundModule, MediaTile, the battery and Settings tiles), the Edit button under them.
//! Laid out in `layout` (the card asks for its height first), drawn in `main_ui`.

use std::cell::RefCell;
use std::collections::HashMap;
use std::mem::ManuallyDrop;
use std::rc::Rc;
use std::time::{Duration, Instant};

use windows::core::Interface;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;

use crate::bar::media;
use crate::gfx::{Canvas, Icon, Rgba, Text, TextStyle, Weight};
use crate::sys::ctl::SwitchState;
use crate::sys::Output;
use crate::theme::{icons_data as ic, Theme};
use crate::ui::ctx::Cursor;
use crate::ui::menu::icons as mi;
use crate::ui::{self, Ease, Ui};

use super::modules::{self as m, Size};
use super::{Cc, Slider, Sw};

pub const GAP: f32 = 8.0;
pub const ROW_H: f32 = 64.0;
const COLS: usize = m::COLUMNS as usize;
const CHEVRON: &str = "M9 18L15 12L9 6";
const CHEVRON_DOWN: &str = "M6 9L12 15L18 9";
pub const WHITE: Rgba = Rgba(255, 255, 255, 255);

/// The card's brushes (ControlCenter's constructor).
pub struct Pal {
    pub fg: Rgba, pub sub: Rgba, pub accent: Rgba, pub card: Rgba, pub line: Rgba,
    pub on_hover: Rgba, pub faint: Rgba, pub hover_bg: Rgba, pub module_bg: Rgba, pub module_hover: Rgba,
    pub circle_off: Rgba, pub circle_off_hover: Rgba, pub radius: f32, pub dark: bool,
}

impl Pal {
    pub fn new() -> Pal {
        let t = ui::theme();
        let dark = t.fg.0 > 128;
        let a = |f: f64| Theme::with_alpha(t.fg, f);
        Pal {
            fg: t.fg, sub: t.sub, accent: t.accent, card: t.card_bg, line: t.line,
            on_hover: Theme::lerp(t.accent, WHITE, 0.12), faint: a(0.06), hover_bg: a(0.12),
            module_bg: a(if dark { 0.08 } else { 0.05 }), module_hover: a(if dark { 0.13 } else { 0.09 }),
            circle_off: a(if dark { 0.14 } else { 0.09 }), circle_off_hover: a(if dark { 0.22 } else { 0.15 }),
            radius: (t.card_radius as f32 - 4.0).max(8.0), dark,
        }
    }
    /// The colour behind text over a layer (a module's background over the card), for see-through text.
    pub fn over(&self, layer: Rgba) -> Rgba { comp(self.card, layer) }
}

/// `top` drawn over `base`.
pub fn comp(base: Rgba, top: Rgba) -> Rgba {
    let a = top.3 as f32 / 255.0;
    let m = |b: u8, t: u8| (b as f32 * (1.0 - a) + t as f32 * a).round() as u8;
    let ba = base.3 as f32 / 255.0;
    Rgba(m(base.0, top.0), m(base.1, top.1), m(base.2, top.2), ((ba + a * (1.0 - ba)) * 255.0).round() as u8)
}

pub fn st(size: f32, weight: Weight) -> TextStyle { TextStyle { size, weight, ..Default::default() } }
pub fn st_w(size: f32, weight: Weight, max_w: f32) -> TextStyle { TextStyle { size, weight, max_w: Some(max_w.max(1.0)), ..Default::default() } }
pub fn st_wrap(size: f32, weight: Weight, max_w: f32) -> TextStyle {
    TextStyle { size, weight, max_w: Some(max_w.max(1.0)), wrap: true, ellipsis: false, ..Default::default() }
}

/// Round to whole device pixels (WPF's layout rounding).
pub fn snap(v: f32, k: f32) -> f32 { ((v * k) as f64).round_ties_even() as f32 / k }

thread_local! {
    static MEASURED: RefCell<HashMap<(String, String), (f32, f32)>> = RefCell::new(HashMap::new());
}

/// A text's size outside a pass (the card asks for its height before drawing), at scale `k`.
pub fn measure(k: f32, s: &str, style: &TextStyle) -> (f32, f32) {
    let mut style = style.clone();
    style.ppd = k;
    let key = (s.to_string(), format!("{style:?}"));
    if let Some(v) = MEASURED.with(|m| m.borrow().get(&key).copied()) { return v; }
    let t = ui::gfx().text_with(if s.is_empty() { " " } else { s }, &style);
    let v = (t.width, snap(t.height, k));
    MEASURED.with(|m| m.borrow_mut().insert(key, v));
    v
}

/// One line's height of a font size and weight.
pub fn line_h(k: f32, size: f32, w: Weight) -> f32 { measure(k, "Ag", &st(size, w)).1 }

/// The pointer is over a rectangle (WPF's IsMouseOver: children included).
pub fn inside(ui: &Ui, x: f32, y: f32, w: f32, h: f32) -> bool {
    ui.st.mouse.map(|(mx, my)| mx >= x && my >= y && mx < x + w && my < y + h).unwrap_or(false)
}

/// Text drawn over a known background colour.
pub fn text(ui: &mut Ui, s: &str, style: &TextStyle, x: f32, y: f32, c: Rgba, over: Rgba) -> Text {
    let t = ui.text(s, style);
    ui.c.text_on(&t, x, y, c, over);
    t
}

/// A 24-grid line icon `size` big, centred in a box.
pub fn icon_mid(ui: &Ui, d: &str, x: f32, y: f32, w: f32, h: f32, size: f32, thick: f32, c: Rgba) {
    ui.c.line_icon(d, x + (w - size) / 2.0, y + (h - size) / 2.0, size, thick, c);
}

/// A tile placed in the grid (TileGrid.Place) and its rectangle in the grid.
#[derive(Clone, Debug, Default)]
pub struct Place { pub id: String, pub r: usize, pub c: usize, pub w: usize, pub h: usize, pub x: f32, pub y: f32, pub wd: f32, pub ht: f32 }

#[derive(Default)]
pub struct Layout {
    pub height: f32,
    /// The width the card gave (and the main page's inner width, inside its 5 DIP margin).
    pub w: f32,
    pub mw: f32,
    pub col_w: f32,
    pub places: Vec<Place>,
    pub used: Vec<[bool; COLS]>,
    pub row_y: Vec<f32>,
    pub row_h: Vec<f32>,
    /// Where the grid is (the main page's DIPs) and how tall; whether it's there at all.
    pub grid_y: f32,
    pub grid_h: f32,
    pub grid: bool,
    pub none_y: f32,
    pub edit_y: f32,
    pub head_h: f32,
    pub tray_y: f32,
    pub tray_h: f32,
}

impl Layout {
    pub fn x_of(&self, c: usize) -> f32 { c as f32 * (self.col_w + GAP) }
    pub fn wide(&self, w: usize) -> f32 { w as f32 * self.col_w + (w as f32 - 1.0) * GAP }
    pub fn tall(&self, r: usize, h: usize) -> f32 {
        let mut t = 0.0;
        for i in r..(r + h).min(self.row_h.len()) { t += self.row_h[i] + if i > r { GAP } else { 0.0 }; }
        t
    }
    pub fn place(&self, id: &str) -> Option<&Place> { self.places.iter().find(|p| p.id == id) }

    /// Placing (TileGrid.MeasureOverride): each tile in the first place from the last one on where it fits. One that
    /// starts a new row looks from the start of the row under the one the last tile starts on, so it never goes
    /// back into room left beside that tile (it does go beside a taller tile that reaches down into its row).
    pub fn pack(&mut self, tiles: &[(String, Size, bool)]) {
        let (mut cr, mut ccur) = (0usize, 0usize);
        for (id, z, new_row) in tiles {
            let (tw, th) = ((z.cols as usize).clamp(1, COLS), (z.rows.max(1)) as usize);
            let (mut r, mut c) = (cr, ccur);
            // The first tile starts a row as it is.
            if *new_row && !self.places.is_empty() { r += 1; c = 0; }
            loop {
                if c + tw > COLS { r += 1; c = 0; continue; }
                let mut free = true;
                for rr in r..r + th {
                    while self.used.len() <= rr { self.used.push([false; COLS]); }
                    for cc in c..c + tw { if self.used[rr][cc] { free = false; } }
                }
                if free { break; }
                c += 1;
            }
            for rr in r..r + th { for cc in c..c + tw { self.used[rr][cc] = true; } }
            self.places.push(Place { id: id.clone(), r, c, w: tw, h: th, ..Default::default() });
            cr = r;
            ccur = c + tw;
        }
    }
}

/// The kind of switch tile a size makes.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind { Icon, Wide, Big }

fn kind(z: Size) -> Kind { if z.cols == 1 { Kind::Icon } else if z.rows > 1 { Kind::Big } else { Kind::Wide } }

impl Cc {
    /// The tiles in the grid, in order: the one being dragged where it's been dragged to.
    pub fn grid_ids(&self) -> Vec<String> {
        let ids = self.edit.order.clone().unwrap_or_else(|| self.shown.clone());
        // Display until there's a brightness to set (always while editing).
        ids.into_iter().filter(|id| id != "display" || self.editing || self.has_display()).collect()
    }

    pub fn size(&self, id: &str) -> Size {
        self.edit.spans.get(id).copied().unwrap_or_else(|| m::size_of(&ui::settings(), id))
    }

    /// The tile starts a new row (while it's dragged: where the drag has it).
    pub fn starts_row(&self, id: &str) -> bool {
        match &self.edit.row { Some((held, on)) if held == id => *on, _ => m::new_row(&ui::settings(), id) }
    }

    /// Tiles as the grid places them: id, size, starts a new row.
    pub fn tiles(&self, ids: &[String]) -> Vec<(String, Size, bool)> {
        ids.iter().map(|id| (id.clone(), self.size(id), self.starts_row(id))).collect()
    }

    /// The grid of `tiles` into `l` (its column width set): places, rows and rectangles.
    pub fn grid(&self, l: &mut Layout, tiles: &[(String, Size, bool)]) {
        l.pack(tiles);
        let rows = l.used.len();
        l.row_h = vec![ROW_H; rows];
        // A one-row tile that needs more room makes its row taller.
        for i in 0..l.places.len() {
            let p = l.places[i].clone();
            if p.h != 1 { continue; }
            let want = self.desired_h(&p.id, l.wide(p.w));
            l.row_h[p.r] = l.row_h[p.r].max(want.ceil());
        }
        let mut gy = 0.0;
        for i in 0..rows { l.row_y.push(gy); gy += l.row_h[i] + GAP; }
        for i in 0..l.places.len() {
            let (r, c, tw, th) = (l.places[i].r, l.places[i].c, l.places[i].w, l.places[i].h);
            let (x, py, wd, ht) = (l.x_of(c), l.row_y[r], l.wide(tw), l.tall(r, th));
            let p = &mut l.places[i];
            p.x = x; p.y = py; p.wd = wd; p.ht = ht;
        }
        l.grid_h = if rows == 0 { 0.0 } else { gy - GAP };
    }

    pub fn layout(&mut self, w: f32) {
        let k = self.scale;
        let mw = w - 10.0;
        let mut l = Layout { w, mw, col_w: ((mw - GAP * (COLS as f32 - 1.0)) / COLS as f32).max(20.0), ..Default::default() };
        let mut y = 5.0;
        if self.editing {
            l.head_h = self.edit_header_height(mw);
            y += l.head_h;
        }
        let ids = self.grid_ids();
        self.grid(&mut l, &self.tiles(&ids));
        // While a tile is held, a row under the last one to drop it on, where that would start a new row.
        if self.edit.held().is_some_and(|held| self.held_last(&ids, held).used.len() > l.used.len()) {
            l.used.push([false; COLS]);
            l.row_y.push(l.grid_h + GAP);
            l.row_h.push(ROW_H);
            l.grid_h += GAP + ROW_H;
        }
        l.grid = !ids.is_empty() || self.editing;
        l.grid_y = y;
        if l.grid { y += l.grid_h; }
        if self.editing {
            l.tray_y = y;
            l.tray_h = self.tray_height(mw);
            y += l.tray_h;
        } else if ids.is_empty() {
            l.none_y = y;
            y += 4.0 + measure(k, NONE_TEXT, &st_wrap(12.0, Weight::Normal, mw - 12.0)).1 + 4.0;
        }
        if !self.editing {
            l.edit_y = y + 6.0;
            y += 6.0 + self.edit_button_h() - 1.0;
        }
        l.height = y + 5.0;
        self.lay = l;
    }

    fn edit_button_h(&self) -> f32 { 3.0 + line_h(self.scale, 11.5, Weight::Normal).max(12.0) + 4.0 }

    /// How tall a one-row tile wants to be at a width (only Sound, with its outputs open, outgrows a row).
    fn desired_h(&self, id: &str, wd: f32) -> f32 {
        let k = self.scale;
        if id == "sound" && self.size(id).cols > 2 {
            let mut h = 8.0 + self.sound_head_h(wd - 24.0) + 6.0 + 24.0 + 8.0;
            if self.outputs_open { h += 6.0 + self.outputs.len() as f32 * (10.0 + line_h(k, 12.0, Weight::Normal).max(14.0)); }
            return h;
        }
        0.0
    }

    fn sound_head_h(&self, _w: f32) -> f32 {
        let k = self.scale;
        let chip = 4.0 + line_h(k, 11.0, Weight::Normal).max(12.0).max(11.0);
        line_h(k, 12.5, Weight::Semibold).max(chip)
    }

    // ───────────────────────── drawing ─────────────────────────

    pub fn main_ui(&mut self, ui: &mut Ui, x: f32, y: f32, w: f32) {
        if (self.lay.w - w).abs() > 0.01 { self.layout(w); }
        let p = Pal::new();
        let (mx, my) = (x + 5.0, y);
        if self.editing { self.edit_header_ui(ui, &p, mx, my + 5.0, self.lay.mw); }
        if self.lay.grid {
            let (gx, gy) = (mx, my + self.lay.grid_y);
            if self.editing { self.edit_grid_ui(ui, &p, gx, gy); } else { self.grid_ui(ui, &p, gx, gy); }
        }
        if self.editing {
            let ty = my + self.lay.tray_y;
            self.tray_ui(ui, &p, mx, ty, self.lay.mw);
        } else {
            if self.lay.places.is_empty() {
                let style = st_wrap(12.0, Weight::Normal, self.lay.mw - 12.0);
                text(ui, NONE_TEXT, &style, mx + 6.0, my + self.lay.none_y + 4.0, p.sub, p.card);
            }
            self.edit_button_ui(ui, &p, mx, my + self.lay.edit_y, self.lay.mw);
        }
    }

    fn grid_ui(&mut self, ui: &mut Ui, p: &Pal, gx: f32, gy: f32) {
        let places = self.lay.places.clone();
        for pl in &places {
            let (x, y) = (gx + pl.x, gy + pl.y);
            self.tile_ui(ui, p, &pl.id, x, y, pl.wd, pl.ht, true);
            if let Some((rx, ry)) = ui.st.right {
                if rx >= x && ry >= y && rx < x + pl.wd && ry < y + pl.ht { self.tile_menu(&pl.id); }
            }
        }
    }

    /// One tile, drawn at a place (`live`: it reacts to the pointer; in Edit mode it doesn't).
    pub fn tile_ui(&mut self, ui: &mut Ui, p: &Pal, id: &str, x: f32, y: f32, w: f32, h: f32, live: bool) {
        let z = self.size(id);
        if let Some(sw) = Sw::of(id) { self.switch_ui(ui, p, sw, z, x, y, w, h, live); return; }
        match id {
            "display" => {
                let v = self.display.clone();
                let mut s = v;
                if let Some(nv) = self.slider_tile(ui, p, "cc-display", (z.cols > 2).then_some("Display"), &mut s, m::SUN_ICON, 1.0, x, y, w, h, live) {
                    s.value = nv;
                    self.set_brightness(nv);
                }
                self.display = s;
            }
            "sound" => {
                let mut s = self.sound.clone();
                let icon = self.volume_icon();
                let op = if self.level < 0 { 0.5 } else { 1.0 };
                let changed = if z.cols <= 2 {
                    self.slider_tile(ui, p, "cc-sound", None, &mut s, icon, op, x, y, w, h, live)
                } else {
                    self.sound_module(ui, p, &mut s, icon, op, if z.cols == 3 { 96.0 } else { 170.0 }, x, y, w, h, live)
                };
                if let Some(nv) = changed { s.value = nv; self.sound = s.clone(); self.set_volume(nv); }
                self.sound.dragging = s.dragging;
                if changed.is_none() { self.sound.value = s.value; }
            }
            "media" => self.media_ui(ui, p, z, x, y, w, h, live),
            "battery" => self.battery_tile(ui, p, z, x, y, w, h, live),
            _ => self.settings_tile(ui, p, z, x, y, w, h, live),
        }
    }

    // ── a switch ──

    fn switch_ui(&mut self, ui: &mut Ui, p: &Pal, sw: Sw, z: Size, x: f32, y: f32, w: f32, h: f32, live: bool) {
        let k = ui.scale;
        let t = self.tile(sw).clone();
        let on = t.state == SwitchState::On;
        let (glyph, fill) = sw.icon();
        let lists = ui::settings().control_center_lists && matches!(sw, Sw::Wifi | Sw::Bt);
        let c = ui.c;
        let kind = kind(z);
        let key = ("cc-tile", sw as u8);
        let opacity = if t.state == SwitchState::Unavailable { 0.55 } else { 1.0 };
        let mut clicked = false;
        let mut more_clicked = false;
        let tile_hit = if live { ui.hit(key, x, y, w, h) } else { Default::default() };
        if tile_hit.clicked { clicked = true; }
        // As the C# Tile.Set: an unavailable switch says where to go; an icon-sized one, which has no room for its status, says it.
        let tile_tip = if t.state == SwitchState::Unavailable { format!("{}: open Settings", sw.title()) }
            else if kind == Kind::Icon { format!("{}: {}", sw.title(), t.status) }
            else { String::new() };
        ui.tip(&tile_hit, tile_tip.as_str());
        let more_tip = if sw == Sw::Wifi { "Show Wi-Fi networks" } else { "Show Bluetooth devices" };
        let tile_hover = live && inside(ui, x, y, w, h);
        let icon_c = if on { WHITE } else { p.fg };
        let draw_glyph = |cx: f32, cy: f32, size: f32| {
            c.line_icon(glyph, cx - size / 2.0, cy - size / 2.0, size, 1.8, icon_c);
            if let Some(f) = fill { c.fill_icon(f, cx - size / 2.0, cy - size / 2.0, size, icon_c); }
        };
        let body = |ui: &mut Ui| -> (bool, bool) {
            let mut clicked = false;
            let mut more_clicked = false;
            match kind {
                Kind::Icon => {
                    let bg = if on { if tile_hover { p.on_hover } else { p.accent } } else if tile_hover { p.module_hover } else { p.module_bg };
                    c.fill_round(x, y, w, h, p.radius, bg);
                    let (cx, cy) = (x + w / 2.0, y + h / 2.0);
                    c.fill_ellipse(cx, cy, 17.0, 17.0, if on { Rgba(255, 255, 255, 0x38) } else { p.circle_off });
                    draw_glyph(cx, cy, 17.0);
                }
                Kind::Big => {
                    let tile_bg = if tile_hover { p.module_hover } else { p.module_bg };
                    c.fill_round(x, y, w, h, p.radius, tile_bg);
                    let (ix, iy, iw, ih) = (x + 12.0, y + 12.0, w - 24.0, h - 24.0);
                    let circle = if on { if tile_hover { p.on_hover } else { p.accent } } else if tile_hover { p.circle_off_hover } else { p.circle_off };
                    c.fill_ellipse(ix + 20.0, iy + 20.0, 20.0, 20.0, circle);
                    draw_glyph(ix + 20.0, iy + 20.0, 19.0);
                    let over = p.over(tile_bg);
                    let nh = line_h(k, 13.5, Weight::Semibold);
                    let sh = line_h(k, 11.5, Weight::Normal);
                    let wy = iy + ih - nh - sh;
                    text(ui, sw.title(), &st_w(13.5, Weight::Semibold, iw), ix, wy, p.fg, over);
                    text(ui, &t.status, &st_w(11.5, Weight::Normal, iw), ix, wy + nh, p.sub, over);
                    if lists {
                        let (bx, by) = (ix + iw - 26.0, iy);
                        let hit = if live { ui.hit(("cc-more", sw as u8), bx, by, 26.0, 26.0) } else { Default::default() };
                        ui.tip(&hit, more_tip);
                        let hov = live && inside(ui, bx, by, 26.0, 26.0);
                        c.fill_ellipse(bx + 13.0, by + 13.0, 13.0, 13.0, if hov { p.circle_off_hover } else { p.circle_off });
                        icon_mid(ui, CHEVRON, bx, by, 26.0, 26.0, 11.0, 2.4, p.fg);
                        if hit.clicked { more_clicked = true; }
                    }
                }
                Kind::Wide => {
                    let tile_bg = if tile_hover { p.module_hover } else { p.module_bg };
                    c.fill_round(x, y, w, h, p.radius, tile_bg);
                    let over = p.over(tile_bg);
                    let nh = line_h(k, 12.5, Weight::Semibold);
                    let sh = line_h(k, 11.0, Weight::Normal);
                    if lists {
                        // The circle switches; the name opens the list, with an arrow to say so.
                        let (ix, iy, iw, ih) = (x + 8.0, y + 8.0, w - 14.0, h - 16.0);
                        let gh = 30.0f32.max(2.0 + nh + sh + 2.0);
                        let gy = iy + snap((ih - gh) / 2.0, k);
                        let (sx, sy) = (ix, gy + (gh - 30.0) / 2.0);
                        let shit = if live { ui.hit(("cc-circle", sw as u8), sx, sy, 30.0, 30.0) } else { Default::default() };
                        // The circle and the name sit inside the tile in the C#, so they show its tooltip too.
                        ui.tip(&shit, tile_tip.as_str());
                        let shov = live && inside(ui, sx, sy, 30.0, 30.0);
                        let circle = if on { if shov { p.on_hover } else { p.accent } } else if shov { p.circle_off_hover } else { p.circle_off };
                        c.fill_ellipse(sx + 15.0, sy + 15.0, 15.0, 15.0, circle);
                        draw_glyph(sx + 15.0, sy + 15.0, 15.0);
                        if shit.clicked { clicked = true; }
                        let (bx, bw) = (ix + 33.0, iw - 30.0 + 1.0);
                        let bhit = if live { ui.hit(("cc-more", sw as u8), bx, gy, bw, gh) } else { Default::default() };
                        ui.tip(&bhit, tile_tip.as_str());
                        let bhov = live && inside(ui, bx, gy, bw, gh);
                        if bhov { c.fill_round(bx, gy, bw, gh, 8.0, p.faint); }
                        let over = if bhov { comp(over, p.faint) } else { over };
                        let tw = bw - 6.0 - 4.0 - 10.0 - 4.0;
                        let ty = gy + snap((gh - nh - sh) / 2.0, k);
                        text(ui, sw.title(), &st_w(12.5, Weight::Semibold, tw), bx + 6.0, ty, p.fg, over);
                        text(ui, &t.status, &st_w(11.0, Weight::Normal, tw), bx + 6.0, ty + nh, p.sub, over);
                        icon_mid(ui, CHEVRON, bx + bw - 4.0 - 10.0, gy, 10.0, gh, 10.0, 2.4, p.sub);
                        if bhit.clicked { more_clicked = true; }
                    } else {
                        let (ix, iy, iw, ih) = (x + 10.0, y + 10.0, w - 20.0, h - 20.0);
                        let gh = 30.0f32.max(nh + sh);
                        let gy = iy + snap((ih - gh) / 2.0, k);
                        let circle = if on { if tile_hover { p.on_hover } else { p.accent } } else if tile_hover { p.circle_off_hover } else { p.circle_off };
                        let cy = gy + gh / 2.0;
                        c.fill_ellipse(ix + 15.0, cy, 15.0, 15.0, circle);
                        draw_glyph(ix + 15.0, cy, 15.0);
                        let tw = iw - 30.0 - 9.0;
                        let ty = gy + snap((gh - nh - sh) / 2.0, k);
                        text(ui, sw.title(), &st_w(12.5, Weight::Semibold, tw), ix + 39.0, ty, p.fg, over);
                        text(ui, &t.status, &st_w(11.0, Weight::Normal, tw), ix + 39.0, ty + nh, p.sub, over);
                    }
                }
            }
            (clicked, more_clicked)
        };
        let (a, b) = if opacity < 1.0 {
            let mut r = (false, false);
            c.layer(None, opacity, || r = body(ui));
            r
        } else { body(ui) };
        clicked |= a;
        more_clicked |= b;
        if !live { return; }
        if more_clicked {
            let which = if sw == Sw::Wifi { super::lists::Which::Wifi } else { super::lists::Which::Bluetooth };
            self.open_page(which);
            ui.redraw();
        } else if clicked {
            self.toggle_switch(sw);
            ui.redraw();
        }
    }

    // ── sliders ──

    /// The rounded track filled from the left with its icon in the left end. Returns a new value when it changed.
    pub fn slider(&mut self, ui: &mut Ui, p: &Pal, key: &'static str, s: &mut Slider, icon: &str, opacity: f32, x: f32, y: f32, w: f32, live: bool) -> Option<i32> {
        const H: f32 = 24.0;
        let c = ui.c;
        let mut changed = None;
        if live {
            ui.hit(key, x, y, w, H);
            match ui.dragging(key) {
                Some((mx, _)) if w > H => {
                    s.dragging = true;
                    let v = (((mx - x - H / 2.0) / (w - H) * 100.0).round() as i32).clamp(0, 100);
                    if v != s.value { changed = Some(v); s.value = v; }
                }
                _ => s.dragging = false,
            }
            let n = ui.wheel_in(x, y, w, H);
            if n != 0.0 {
                let steps = if n.abs() < 1.0 { n.signum() as i32 } else { n.round() as i32 };
                let v = (s.value + steps * 5).clamp(0, 100);
                if v != s.value { changed = Some(v); s.value = v; }
            }
        }
        let draw = || {
            let track = Theme::with_alpha(p.fg, if p.dark { 0.14 } else { 0.10 });
            c.fill_round(x, y, w, H, H / 2.0, track);
            let fw = H + (w - H) * s.value as f32 / 100.0;
            if p.dark { c.fill_round(x, y, fw, H, H / 2.0, Theme::with_alpha(p.fg, 0.95)); }
            else { c.fill_round(x, y, fw, H, H / 2.0, WHITE); c.stroke_round(x, y, fw, H, H / 2.0, 0.5, p.line); }
            c.line_icon(icon, x + 5.0, y + 5.0, 14.0, 1.8, Rgba(0x70, 0x70, 0x7A, 255));
        };
        if opacity < 1.0 { c.layer(None, opacity, draw); } else { draw(); }
        changed
    }

    /// Display's (or, 2 wide, Sound's) tile: its name over the slider, or just the slider.
    fn slider_tile(&mut self, ui: &mut Ui, p: &Pal, key: &'static str, title: Option<&str>, s: &mut Slider, icon: &str, op: f32, x: f32, y: f32, w: f32, h: f32, live: bool) -> Option<i32> {
        let k = ui.scale;
        ui.c.fill_round(x, y, w, h, p.radius, p.module_bg);
        match title {
            None => self.slider(ui, p, key, s, icon, op, x + 10.0, y + snap((h - 24.0) / 2.0, k), w - 20.0, live),
            Some(tt) => {
                let th = line_h(k, 12.5, Weight::Semibold);
                let sy = y + 8.0 + snap((h - 16.0 - th - 6.0 - 24.0) / 2.0, k);
                text(ui, tt, &st(12.5, Weight::Semibold), x + 12.0, sy, p.fg, p.over(p.module_bg));
                self.slider(ui, p, key, s, icon, op, x + 12.0, sy + th + 6.0, w - 24.0, live)
            }
        }
    }

    /// Sound: its name, the output it plays to (a chip that opens the list of outputs), and the slider.
    fn sound_module(&mut self, ui: &mut Ui, p: &Pal, s: &mut Slider, icon: &str, op: f32, name_max: f32, x: f32, y: f32, w: f32, h: f32, live: bool) -> Option<i32> {
        let k = ui.scale;
        let c = ui.c;
        c.fill_round(x, y, w, h, p.radius, p.module_bg);
        let over = p.over(p.module_bg);
        let (ix, iw) = (x + 12.0, w - 24.0);
        let head_h = self.sound_head_h(iw);
        let list_h = if self.outputs_open { 6.0 + self.outputs.len() as f32 * (10.0 + line_h(k, 12.0, Weight::Normal).max(14.0)) } else { 0.0 };
        let total = head_h + 6.0 + 24.0 + list_h;
        let iy = y + 8.0 + snap(((h - 16.0) - total).max(0.0) / 2.0, k);
        // The head: "Sound", and the chip on the right.
        let th = line_h(k, 12.5, Weight::Semibold);
        text(ui, "Sound", &st(12.5, Weight::Semibold), ix, iy + snap((head_h - th) / 2.0, k), p.fg, over);
        let current = self.default.as_ref().and_then(|d| self.outputs.iter().find(|o| &o.id == d)).cloned();
        let name = current.as_ref().map(|d| d.name.clone()).unwrap_or_else(|| if self.first_read { "…".into() } else { "None".into() });
        let kind = self.output_kind(None);
        let show_icon = current.is_some() && kind != Output::Speakers;
        let nt = ui.text(&name, &st_w(11.0, Weight::Normal, name_max));
        let nh = snap(nt.height, k);
        // The icon's holder keeps its margin when it's empty (Speakers): the C#'s chip is that much wider.
        let chip_w = 8.0 + if show_icon { 12.0 } else { 0.0 } + 5.0 + nt.width + 5.0 + 10.0 + 7.0;
        let chip_h = 4.0 + nh.max(12.0).max(11.0);
        let (cx0, cy0) = (ix + iw - chip_w, iy + snap((head_h - chip_h) / 2.0, k));
        let hit = if live { ui.hit("cc-chip", cx0, cy0, chip_w, chip_h) } else { Default::default() };
        if let Some(d) = &current { ui.tip(&hit, d.name.as_str()); }
        let hov = live && inside(ui, cx0, cy0, chip_w, chip_h);
        let chip_bg = Theme::with_alpha(p.fg, if hov { 0.17 } else { 0.10 });
        c.fill_round(cx0, cy0, chip_w, chip_h, 10.0, chip_bg);
        let row_h = chip_h - 4.0;
        let mut tx = cx0 + 8.0;
        if show_icon {
            c.line_icon(crate::sys::audio::icon(kind, 100, false), tx, cy0 + 2.0 + (row_h - 12.0) / 2.0, 12.0, 1.6, p.sub);
            tx += 12.0;
        }
        tx += 5.0;
        c.text_on(&nt, tx, cy0 + 2.0 + snap((row_h - nh) / 2.0, k), p.sub, comp(over, chip_bg));
        tx += nt.width + 5.0;
        // The chevron turns over as the list opens.
        let a = ui.tween("cc-chev", 0.0, if self.outputs_open { 180.0 } else { 0.0 }, 160, Ease::CubicOut);
        let (ox, oy) = (tx, cy0 + 2.0 + (row_h - 11.0) / 2.0 + 1.0);
        let sc = 10.0 / 24.0;
        let (sn, cs) = a.to_radians().sin_cos();
        let m = [sc * cs, sc * sn, -sc * sn, sc * cs, ox + 5.0 - (5.0 * cs - 5.0 * sn), oy + 5.0 - (5.0 * sn + 5.0 * cs)];
        c.stroke_path_t(CHEVRON_DOWN, m, 2.4 / sc, p.sub);
        if hit.clicked {
            self.outputs_open = !self.outputs_open;
            self.invalidate();
            ui.redraw();
        }
        let ty = iy + head_h + 6.0;
        let changed = self.slider(ui, p, "cc-sound", s, icon, op, ix, ty, iw, live);
        if self.outputs_open { self.outputs_ui(ui, p, ix - 4.0, ty + 24.0 + 6.0, iw + 8.0, over, live); }
        changed
    }

    fn outputs_ui(&mut self, ui: &mut Ui, p: &Pal, x: f32, y: f32, w: f32, over: Rgba, live: bool) {
        let k = ui.scale;
        let c = ui.c;
        let icons = ui::settings().sound_output_icon;
        let rh = 10.0 + line_h(k, 12.0, Weight::Normal).max(14.0);
        let mut pick = None;
        for (i, d) in self.outputs.clone().iter().enumerate() {
            let ry = y + i as f32 * rh;
            let is_def = self.default.as_deref() == Some(d.id.as_str());
            let hit = if live { ui.hit(("cc-out", i), x, ry, w, rh) } else { Default::default() };
            let hov = live && inside(ui, x, ry, w, rh);
            if hov { c.fill_round(x, ry, w, rh, 7.0, p.hover_bg); }
            let (gx, gy, gw, gh) = (x + 6.0, ry + 5.0, w - 14.0, rh - 10.0);
            let mut trail = 0.0;
            if is_def {
                if icons { trail = 6.0 + 13.0; c.line_icon(mi::CHECK, gx + gw - 13.0, gy + (gh - 13.0) / 2.0, 13.0, 2.2, p.fg); }
                else { c.line_icon(mi::CHECK, gx + 2.5, gy + (gh - 13.0) / 2.0, 13.0, 2.2, p.fg); }
            }
            if icons {
                c.line_icon(crate::sys::audio::icon(d.kind, 100, false), gx + 2.0, gy + (gh - 14.0) / 2.0, 14.0, 1.6, if is_def { p.fg } else { p.sub });
            }
            let nw = gw - 18.0 - 6.0 - trail;
            let nt = ui.text(&d.name, &st_w(12.0, Weight::Normal, nw));
            c.text_on(&nt, gx + 24.0, gy + snap((gh - snap(nt.height, k)) / 2.0, k), p.fg, if hov { comp(over, p.hover_bg) } else { over });
            if hit.clicked && !is_def { pick = Some(d.id.clone()); }
        }
        if let Some(id) = pick { self.pick_output(id); self.invalidate(); ui.redraw(); }
    }

    // ── Now playing, at any size (ControlCenterGrid.MediaTile, ControlCenter.ShowMedia) ──

    fn media_ui(&mut self, ui: &mut Ui, p: &Pal, z: Size, x: f32, y: f32, w: f32, h: f32, live: bool) {
        let now = Playing::read();
        self.media.rest = None;
        self.media_lay(ui, p, &now, z, x, y, w, h, live);
        // A long line at rest: draw again when it's to slide, with no frames until then.
        if let Some(rest) = self.media.rest.take() { self.media_wake(rest); }
    }

    fn media_lay(&mut self, ui: &mut Ui, p: &Pal, now: &Playing, z: Size, x: f32, y: f32, w: f32, h: f32, live: bool) {
        let k = ui.scale;
        let c = ui.c;
        c.fill_round(x, y, w, h, p.radius, p.module_bg);
        let over = p.over(p.module_bg);
        let big = z.cols == 4 && z.rows > 1;
        // The words: the song over who it's by, whose line is gone while there's nobody (Collapsed).
        let wh = line_h(k, if big { 13.5 } else { 12.5 }, Weight::Semibold)
            + if now.artist.is_empty() { 0.0 } else { line_h(k, if big { 12.0 } else { 11.0 }, Weight::Normal) };
        let times_h = 1.0 + line_h(k, 10.0, Weight::Normal);
        if z.rows == 1 {
            if z.cols <= 2 {
                // 2 wide: the art and the three buttons.
                let (ix, iy, iw, ih) = (x + 8.0, y + 8.0, w - 16.0, h - 16.0);
                media_cover(c, p, now, ix, iy + snap((ih - 40.0) / 2.0, k), 40.0, 6.0);
                self.media_row(ui, p, now, 0, ix + iw - 84.0, iy + snap((ih - 28.0) / 2.0, k), 28.0, live);
                return;
            }
            // 3 wide: art, words, pause and next; full width adds previous.
            let (ix, iy, iw, ih) = (x + 12.0, y + 10.0, w - 22.0, h - 20.0);
            media_cover(c, p, now, ix, iy + snap((ih - 40.0) / 2.0, k), 40.0, 6.0);
            let first = if z.cols == 4 { 0 } else { 1 };
            let bw = 28.0 * (3 - first) as f32;
            self.media_row(ui, p, now, first, ix + iw - bw, iy + snap((ih - 28.0) / 2.0, k), 28.0, live);
            self.media_words(ui, p, now, big, ix + 50.0, iy + snap((ih - wh) / 2.0, k), iw - 40.0 - 16.0 - bw, over);
            return;
        }
        if z.cols <= 2 {
            // 2 wide, 2 tall: art and buttons on top, then the words and how far along it is.
            let (ix, iy, iw, ih) = (x + 10.0, y + 8.0, w - 20.0, h - 16.0);
            let total = 44.0 + 7.0 + wh + 7.0 + 10.0;
            let ty = iy + snap((ih - total) / 2.0, k);
            media_cover(c, p, now, ix, ty, 44.0, 6.0);
            self.media_row(ui, p, now, 0, ix + iw - 84.0, ty, 28.0, live);
            self.media_words(ui, p, now, big, ix, ty + 51.0, iw, over);
            self.media_progress(ui, p, now, false, ix, ty + 51.0 + wh + 7.0, iw, over, live);
            return;
        }
        if z.cols == 3 || z.rows == 2 {
            // Big art beside the words, how far along, and the buttons.
            let full = z.cols == 4;
            let (ix, iy, iw, ih) = (x + 12.0, y + 10.0, w - 24.0, h - 20.0);
            let cs = if full { 112.0 } else { 92.0 };
            let colx = ix + cs + if full { 14.0 } else { 12.0 };
            let colw = ix + iw - colx;
            let col_h = wh + 8.0 + 10.0 + if full { times_h } else { 0.0 } + 6.0 + 28.0;
            let dh = cs.max(col_h);
            let dy = iy + snap((ih - dh) / 2.0, k);
            media_cover(c, p, now, ix, dy + snap((dh - cs) / 2.0, k), cs, 9.0);
            let cy = dy + snap((dh - col_h) / 2.0, k);
            self.media_words(ui, p, now, big, colx, cy, colw, over);
            self.media_progress(ui, p, now, full, colx, cy + wh + 8.0, colw, over, live);
            let by = cy + col_h - 28.0;
            if full {
                // In the middle, 10 apart.
                self.media_row(ui, p, now, 0, colx + snap((colw - (28.0 * 3.0 + 20.0)) / 2.0, k), by, 38.0, live);
            } else {
                // Left, middle and right of a row 4 wider at each end.
                let (bx, bw) = (colx - 4.0, colw + 8.0);
                self.media_button(ui, p, now, 0, bx, by, 28.0, 14.0, false, live);
                self.media_button(ui, p, now, 1, bx + snap((bw - 28.0) / 2.0, k), by, 28.0, 16.0, false, live);
                self.media_button(ui, p, now, 2, bx + bw - 28.0, by, 28.0, 14.0, false, live);
            }
            return;
        }
        // Full width, 3 tall: art beside the words and where it's playing, then how far along, then big buttons.
        let (ix, iy, iw, ih) = (x + 12.0, y + 10.0, w - 24.0, h - 20.0);
        let total = 96.0 + 10.0 + 10.0 + times_h + 8.0 + 42.0;
        let ty = iy + snap((ih - total) / 2.0, k);
        media_cover(c, p, now, ix, ty, 96.0, 9.0);
        // The line under the words keeps its room when it has nothing to say (Hidden).
        let sh = line_h(k, 10.5, Weight::Normal).max(11.0);
        let wy = ty + snap((96.0 - (wh + 6.0 + sh)) / 2.0, k);
        self.media_words(ui, p, now, big, ix + 108.0, wy, iw - 108.0, over);
        let src = self.media_source(now);
        if !src.is_empty() {
            let sy = wy + wh + 6.0;
            c.line_icon(ic::VOLUME_LOUD, ix + 108.0, sy + (sh - 11.0) / 2.0, 11.0, 1.8, p.sub);
            let t = ui.text(&src, &st_w(10.5, Weight::Normal, 170.0));
            c.text_on(&t, ix + 124.0, sy + snap((sh - snap(t.height, k)) / 2.0, k), p.sub, over);
        }
        self.media_progress(ui, p, now, true, ix, ty + 106.0, iw, over, live);
        let by = ty + 106.0 + 10.0 + times_h + 8.0;
        let bx = ix + snap((iw - (36.0 + 22.0 + 42.0 + 22.0 + 36.0)) / 2.0, k);
        self.media_button(ui, p, now, 0, bx, by + 3.0, 36.0, 18.0, false, live);
        self.media_button(ui, p, now, 1, bx + 58.0, by, 42.0, 18.0, true, live);
        self.media_button(ui, p, now, 2, bx + 122.0, by + 3.0, 36.0, 18.0, false, live);
    }

    /// "Spotify · Headphones": the app that's playing, and where the sound goes (SourceLine).
    fn media_source(&self, now: &Playing) -> String {
        if !now.has { return String::new(); }
        let app = app_name(&now.source);
        let output = self.default.as_ref().and_then(|d| self.outputs.iter().find(|o| &o.id == d)).map(|o| o.name.as_str()).unwrap_or("");
        [app.as_str(), output].into_iter().filter(|s| !s.trim().is_empty()).collect::<Vec<_>>().join(" · ")
    }

    /// The buttons 28 across, `step` from one to the next: all three (`first` 0), or without Previous (1).
    fn media_row(&self, ui: &mut Ui, p: &Pal, now: &Playing, first: usize, x: f32, y: f32, step: f32, live: bool) {
        for n in first..3 {
            self.media_button(ui, p, now, n, x + (n - first) as f32 * step, y, 28.0, if n == 1 { 16.0 } else { 14.0 }, false, live);
        }
    }

    /// Previous (0), Play or pause (1) or Next (2), a circle `size` across (RoundButton): it lights up under the
    /// pointer; greyed out and dead with nothing to play. `filled`: the big white one, which dims a little instead.
    fn media_button(&self, ui: &mut Ui, p: &Pal, now: &Playing, n: usize, x: f32, y: f32, size: f32, glyph: f32, filled: bool, live: bool) {
        let c = ui.c;
        let on = live && now.has;
        let hit = if on { ui.hit(("cc-media", n), x, y, size, size) } else { Default::default() };
        let hov = on && inside(ui, x, y, size, size);
        let icon = [ic::PREV, if now.playing { ic::PAUSE } else { ic::PLAY }, ic::NEXT][n];
        let draw = || {
            let (cx, cy, r) = (x + size / 2.0, y + size / 2.0, size / 2.0);
            if filled { c.fill_ellipse(cx, cy, r, r, WHITE); } else if hov { c.fill_ellipse(cx, cy, r, r, p.hover_bg); }
            c.fill_icon(icon, x + (size - glyph) / 2.0, y + (size - glyph) / 2.0, glyph, if filled { Rgba(0x1E, 0x1E, 0x24, 255) } else { p.fg });
        };
        let opacity = if !now.has { 0.35 } else if filled && hov { 0.85 } else { 1.0 };
        if opacity < 1.0 { c.layer(None, opacity, draw); } else { draw(); }
        // Asked of the player on another thread; what it does about it comes back as a change.
        if hit.clicked { let act: [fn(); 3] = [media::previous, media::play_pause, media::next]; act[n](); }
    }

    /// The song over who it's by, each a line that slides when it's too long for `w`.
    fn media_words(&mut self, ui: &mut Ui, p: &Pal, now: &Playing, big: bool, x: f32, y: f32, w: f32, over: Rgba) {
        let (ts, ar) = if big { (13.5, 12.0) } else { (12.5, 11.0) };
        self.marquee(ui, 0, &now.title, &st(ts, Weight::Semibold), x, y, w, p.fg, over);
        if now.artist.is_empty() { self.media.runs[1] = None; return; }
        self.marquee(ui, 1, &now.artist, &st(ar, Weight::Normal), x, y + line_h(ui.scale, ts, Weight::Semibold), w, p.sub, over);
    }

    /// One line of words (Marquee.cs): too long for its room, it fades out at the right edge and, every few seconds,
    /// slides right to left until it comes round again, then rests. With less motion asked for it only fades.
    fn marquee(&mut self, ui: &mut Ui, slot: usize, s: &str, style: &TextStyle, x: f32, y: f32, room: f32, col: Rgba, over: Rgba) {
        const SPACE: f32 = 32.0;
        const SPEED: f32 = 28.0;
        const REST: f32 = 2.5;
        const FADE: f32 = 16.0;
        let c = ui.c;
        let t = ui.text(s, style);
        if room <= 0.0 { return; }
        if t.width <= room + 0.5 {
            self.media.runs[slot] = None;
            c.text_on(&t, x, y, col, over);
            return;
        }
        // Since when it's been these words in this room: other words start from rest.
        if !matches!(&self.media.runs[slot], Some((was, r, _)) if was == s && (r - room).abs() < 0.5) {
            self.media.runs[slot] = Some((s.to_string(), room, Instant::now()));
        }
        let dist = t.width + SPACE;
        let mut dx = 0.0;
        if ui::motion::current() == ui::motion::Level::Full {
            let since = self.media.runs[slot].as_ref().map(|r| r.2.elapsed().as_secs_f32()).unwrap_or(0.0);
            let slide = dist / SPEED;
            let at = since % (REST + slide);
            if at < REST {
                // Nothing moves until the rest is over: `media_ui` sets a timer for then instead of drawing frames.
                self.media.rest = Some(self.media.rest.map_or(REST - at, |r| r.min(REST - at)));
            } else {
                dx = -dist * Ease::SineInOut.at((at - REST) / slide);
                ui.animate();
            }
        }
        fade_right(c, x, y, room, snap(t.height, ui.scale), FADE, || {
            c.text_on(&t, x + dx, y, col, over);
            // The same words again behind, so it comes round.
            if dx != 0.0 { c.text_on(&t, x + dx + dist, y, col, over); }
        });
    }

    /// Draw the card again in `secs`, when a resting line slides.
    fn media_wake(&mut self, secs: f32) {
        let due = Instant::now() + Duration::from_secs_f32(secs.max(0.0));
        // One timer, set again only for a moment sooner than it's set for.
        if self.media.slide != 0 && self.media.slide_due.map(|d| d <= due + Duration::from_millis(10)).unwrap_or(false) { return; }
        ui::cancel_after(self.media.slide);
        self.media.slide_due = Some(due);
        let w = self.me.clone();
        self.media.slide = ui::after((secs.max(0.0) * 1000.0) as u32 + 1, move || {
            let Some(c) = w.upgrade() else { return };
            let mut c = c.borrow_mut();
            c.media.slide = 0;
            if !c.closed { c.invalidate(); }
        });
    }

    /// How far along the song is (Progress, ShowProgress): a thin bar, a click on it jumps there where the app
    /// allows it; with `times`, the time so far and the time left under it.
    fn media_progress(&mut self, ui: &mut Ui, p: &Pal, now: &Playing, times: bool, x: f32, y: f32, w: f32, over: Rgba, live: bool) {
        let k = ui.scale;
        let c = ui.c;
        c.fill_round(x, y + 3.0, w, 4.0, 2.0, p.circle_off);
        if now.known {
            let fw = snap(w * (now.at.as_secs_f32() / now.dur.as_secs_f32()).clamp(0.0, 1.0), k);
            if fw > 0.0 { c.fill_round(x, y + 3.0, fw, 4.0, 2.0, p.fg); }
        }
        if live && now.known && now.seek {
            let hit = ui.hit("cc-media-bar", x, y, w, 10.0);
            ui.cursor(&hit, Cursor::Hand);
            if let (true, Some((mx, _))) = (hit.clicked, ui.st.click) {
                let to = now.dur.mul_f32(((mx - x) / w).clamp(0.0, 1.0));
                // Once the pass is over: everything that listens to the media hears of it at once.
                ui::later(move || media::seek(to));
            }
        }
        // The times keep their line while there's nothing to say.
        if times && now.known {
            let style = st(10.0, Weight::Normal);
            text(ui, &clock(now.at), &style, x, y + 11.0, p.sub, over);
            let t = ui.text(&format!("-{}", clock(now.dur.saturating_sub(now.at))), &style);
            c.text_on(&t, x + w - t.width, y + 11.0, p.sub, over);
        }
        // The next second of the song (_mediaTimer): one timer from the pass that drew this one, so nothing ticks
        // while it's paused, the card shows a list or is being edited, or after it closed.
        if live && now.known && now.playing && now.at < now.dur && self.media.tick == 0 {
            let w = self.me.clone();
            self.media.tick = ui::after(1000 - now.at.subsec_millis() + 15, move || {
                let Some(c) = w.upgrade() else { return };
                let mut c = c.borrow_mut();
                c.media.tick = 0;
                if !c.closed { c.invalidate(); }
            });
        }
    }

    // ── the battery and Settings ──

    fn clickable(&mut self, ui: &mut Ui, p: &Pal, key: &'static str, tip: &str, x: f32, y: f32, w: f32, h: f32, live: bool) -> (Rgba, bool) {
        let hit = if live { ui.hit(key, x, y, w, h) } else { Default::default() };
        ui.tip(&hit, tip);
        let bg = if live && inside(ui, x, y, w, h) { p.module_hover } else { p.module_bg };
        ui.c.fill_round(x, y, w, h, p.radius, bg);
        (bg, hit.clicked)
    }

    fn battery_tile(&mut self, ui: &mut Ui, p: &Pal, z: Size, x: f32, y: f32, w: f32, h: f32, live: bool) {
        let k = ui.scale;
        let (bg, clicked) = self.clickable(ui, p, "cc-battery", "Battery", x, y, w, h, live);
        let over = p.over(bg);
        let b = crate::sys::battery();
        let (pct, plugged) = b.as_ref().map(|b| (b.percent, b.plugged)).unwrap_or((0, false));
        let pct_s = if b.is_some() { format!("{pct}%") } else { "…".into() };
        if z.cols == 1 {
            let ph = line_h(k, 11.0, Weight::Semibold);
            let total = 13.0 + 4.0 + ph;
            let ty = y + 6.0 + snap((h - 12.0 - total) / 2.0, k);
            if b.is_some() { super::battery::draw_battery(ui.c, x + snap((w - 25.0) / 2.0, k), ty, pct, plugged && pct < 100, p.fg, p.accent); }
            let t = ui.text(&pct_s, &st(11.0, Weight::Semibold));
            ui.c.text_on(&t, x + snap((w - t.width) / 2.0, k), ty + 17.0, p.fg, over);
        } else {
            let (ix, iy, iw, ih) = (x + 10.0, y + 9.0, w - 20.0, h - 18.0);
            if b.is_some() { super::battery::draw_battery(ui.c, ix, iy + snap((ih - 13.0) / 2.0, k), pct, plugged && pct < 100, p.fg, p.accent); }
            let ph = line_h(k, 11.5, Weight::Semibold);
            let nh = line_h(k, 11.0, Weight::Normal);
            let ty = iy + snap((ih - ph - nh) / 2.0, k);
            let tw = iw - 25.0 - 9.0;
            text(ui, &pct_s, &st_w(11.5, Weight::Semibold, tw), ix + 34.0, ty, p.fg, over);
            if b.is_some() { text(ui, &super::battery::note(pct, plugged), &st_w(11.0, Weight::Normal, tw), ix + 34.0, ty + ph, p.sub, over); }
        }
        if clicked { self.close_and_open("ms-settings:batterysaver"); }
    }

    fn settings_tile(&mut self, ui: &mut Ui, p: &Pal, z: Size, x: f32, y: f32, w: f32, h: f32, live: bool) {
        let k = ui.scale;
        let (bg, clicked) = self.clickable(ui, p, "cc-settings", "Windows Settings", x, y, w, h, live);
        if z.cols == 1 {
            icon_mid(ui, mi::GEAR, x, y, w, h, 18.0, 1.8, p.fg);
        } else {
            let (ix, iy, ih) = (x + 10.0, y + 9.0, h - 18.0);
            ui.c.line_icon(mi::GEAR, ix, iy + snap((ih - 17.0) / 2.0, k), 17.0, 1.8, p.fg);
            let th = line_h(k, 11.5, Weight::Semibold);
            text(ui, "Settings", &st(11.5, Weight::Semibold), ix + 26.0, iy + snap((ih - th) / 2.0, k), p.fg, p.over(bg));
        }
        if clicked { self.close_and_open("ms-settings:"); }
    }

    // ── the Edit button ──

    fn edit_button_ui(&mut self, ui: &mut Ui, p: &Pal, x: f32, y: f32, w: f32) {
        let k = ui.scale;
        let t = ui.text("Edit", &st(11.5, Weight::Normal));
        let bw = 9.0 + 12.0 + 5.0 + t.width + 10.0;
        let bh = self.edit_button_h();
        let bx = x + snap((w - bw) / 2.0, k);
        let hit = ui.hit("cc-edit", bx, y, bw, bh);
        let hov = inside(ui, bx, y, bw, bh);
        if hov { ui.c.fill_round(bx, y, bw, bh, 10.0, p.faint); }
        let rh = bh - 7.0;
        ui.c.line_icon(super::edit::PENCIL_ICON, bx + 9.0, y + 3.0 + (rh - 12.0) / 2.0, 12.0, 2.0, p.sub);
        ui.c.text_on(&t, bx + 26.0, y + 3.0 + snap((rh - snap(t.height, k)) / 2.0, k), p.sub, if hov { comp(p.card, p.faint) } else { p.card });
        if hit.clicked { self.enter_edit(None); ui.redraw(); }
    }
}

const NONE_TEXT: &str = "Nothing to show: click Edit to bring tiles back.";

// ───────────────────────── Now playing's parts ─────────────────────────

/// What Now playing keeps between passes.
#[derive(Default)]
pub struct MediaUi {
    /// The timer for the song's next second, and the one for when a resting line slides (0: not set).
    tick: usize,
    slide: usize,
    slide_due: Option<Instant>,
    /// The soonest a line drawn this pass ends its rest, in seconds.
    rest: Option<f32>,
    /// The song's line and the artist's: the words, their room, and since when (Marquee's animation).
    runs: [Option<(String, f32, Instant)>; 2],
}

impl MediaUi {
    /// The card closed: nothing wakes it any more.
    pub fn stop(&mut self) {
        ui::cancel_after(self.tick);
        ui::cancel_after(self.slide);
        self.tick = 0;
        self.slide = 0;
    }
}

/// What's playing, as the tile shows it (ControlCenter.ShowMedia, ShowProgress).
struct Playing {
    has: bool,
    playing: bool,
    title: String,
    artist: String,
    source: String,
    cover: Option<Rc<Icon>>,
    /// The song's length is known, so how far along it is can be shown; and the app lets it be moved.
    known: bool,
    seek: bool,
    at: Duration,
    dur: Duration,
}

impl Playing {
    fn read() -> Playing {
        let live = media::live_position();
        media::with(|m| {
            let has = m.has_media;
            let known = has && m.duration > Duration::ZERO;
            Playing {
                has, playing: has && m.playing,
                title: if has && !m.title.trim().is_empty() { m.title.clone() } else { "Not playing".into() },
                artist: if has { m.artist.clone() } else { String::new() },
                source: m.source.clone(),
                cover: if has { m.cover.clone() } else { None },
                known, seek: known && m.can_seek,
                at: if known { live.min(m.duration) } else { Duration::ZERO }, dur: m.duration,
            }
        })
    }
}

/// The cover filling its rounded square (Ui.SetImage: UniformToFill), or a music note where there's none.
fn media_cover(c: &Canvas, p: &Pal, now: &Playing, x: f32, y: f32, s: f32, r: f32) {
    let Some(icon) = &now.cover else {
        c.fill_round(x, y, s, s, r, Theme::with_alpha(p.fg, 0.12));
        let n = (s * 0.36).round().max(18.0);
        c.line_icon(ic::MUSIC, x + (s - n) / 2.0, y + (s - n) / 2.0, n, 1.8, p.sub);
        return;
    };
    let (mut iw, mut ih) = (0u32, 0u32);
    // SAFETY: `icon` holds a live D2D bitmap, and `iw`/`ih` are locals for it to fill.
    unsafe { let _ = icon.source().GetSize(&mut iw, &mut ih); }
    // Cover the square, cropping the longer side.
    let (iw, ih) = (iw.max(1) as f32, ih.max(1) as f32);
    let f = (s / iw).max(s / ih);
    let (dw, dh) = (iw * f, ih * f);
    c.layer(Some((x, y, s, s, r)), 1.0, || c.bitmap_hq(icon, x + (s - dw) / 2.0, y + (s - dh) / 2.0, dw, dh));
}

/// A readable name from the app id Windows gives ("Spotify.exe", "SpotifyAB.SpotifyMusic_…!Spotify"): AppName.
fn app_name(id: &str) -> String {
    let mut n = id.trim();
    if let Some(i) = n.rfind('!') { n = &n[i + 1..]; }
    if let Some(i) = n.rfind(['\\', '/']) { n = &n[i + 1..]; }
    if n.len() >= 4 && n.is_char_boundary(n.len() - 4) && n[n.len() - 4..].eq_ignore_ascii_case(".exe") { n = &n[..n.len() - 4]; }
    if let Some(i) = n.rfind('.') { n = &n[i + 1..]; }
    let mut rest = n.chars();
    rest.next().map(|first| first.to_uppercase().chain(rest).collect()).unwrap_or_default()
}

/// 3:07, or 1:02:45 from an hour on (Clock).
fn clock(t: Duration) -> String {
    let s = t.as_secs();
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

/// Draw `f` in a box, fading out over the last `fade` DIPs at its right edge (Marquee's OpacityMask).
fn fade_right(c: &Canvas, x: f32, y: f32, w: f32, h: f32, fade: f32, f: impl FnOnce()) {
    let rt = c.target();
    let stops = [
        D2D1_GRADIENT_STOP { position: 0.0, color: WHITE.d2d() },
        D2D1_GRADIENT_STOP { position: ((w - fade) / w).max(0.0), color: WHITE.d2d() },
        D2D1_GRADIENT_STOP { position: 1.0, color: Rgba(255, 255, 255, 0).d2d() },
    ];
    // SAFETY: `rt` is `c`'s live render target; `stops`, `ends` and `params` outlive the calls, and the brush wrapped in
    // ManuallyDrop is taken back and released once, after PopLayer.
    unsafe {
        let ends = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES { startPoint: D2D_POINT_2F { x, y }, endPoint: D2D_POINT_2F { x: x + w, y } };
        let mask = rt.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP).ok()
            .and_then(|sc| rt.CreateLinearGradientBrush(&ends, None, &sc).ok())
            .and_then(|b| b.cast::<ID2D1Brush>().ok());
        // No mask to be had: cut off at the edge.
        if mask.is_none() { return c.clip(x, y, w, h, f); }
        let params = D2D1_LAYER_PARAMETERS {
            contentBounds: D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + h },
            geometricMask: ManuallyDrop::new(None),
            maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
            maskTransform: crate::path::translate(0.0, 0.0),
            opacity: 1.0,
            opacityBrush: ManuallyDrop::new(mask),
            layerOptions: D2D1_LAYER_OPTIONS_NONE,
        };
        rt.PushLayer(&params, None);
        f();
        rt.PopLayer();
        let _ = ManuallyDrop::into_inner(params.opacityBrush);
    }
}
