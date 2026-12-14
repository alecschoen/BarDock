//! The Control Center's Edit mode (ControlCenterGrid.cs): drag tiles to move them, click one to pick it and change
//! its size (its S/M/L/XL and height buttons, or dragging its corner), hide tiles with their − or by dropping them
//! on the Hidden tray, and bring them back from it. Every change is saved at once.
//!
//! Not in the C#: a tile can start a new row instead of going into room left on the row before. Dragging it onto a
//! row under the tiles that come before it does that (under the last row too: a row to drop on shows there while a
//! tile is held), dragging it back up or next to another tile undoes it, and the picked tile has a switch for it.

use std::cell::RefCell;
use std::collections::HashMap;

use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Direct2D::{
    ID2D1Factory, ID2D1StrokeStyle, D2D1_CAP_STYLE_FLAT, D2D1_DASH_STYLE_CUSTOM, D2D1_LINE_JOIN_MITER, D2D1_ROUNDED_RECT, D2D1_STROKE_STYLE_PROPERTIES,
};

use crate::gfx::{Canvas, Rgba, Weight};
use crate::theme::Theme;
use crate::ui::menu::icons as mi;
use crate::ui::{self, Ease, Ui};

use super::modules::{self as m, Size};
use super::tiles::{comp, inside, line_h, measure, snap, st, st_w, st_wrap, text, Layout, Pal, Place, GAP, ROW_H, WHITE};
use super::{edit_settings, Cc};

pub const PENCIL_ICON: &str = "M13 21L21 21M15 5L19 9M21.174 6.812A1 1 0 0 0 17.188 2.825L3.842 16.174A2 2 0 0 0 3.342 17.004L2.021 21.356A0.5 0.5 0 0 0 2.644 21.978L6.997 20.658A2 2 0 0 0 7.827 20.161Z";
pub const MINUS_ICON: &str = "M5 12L19 12";
const HINT: &str = "Drag tiles to move them. Click one to change its size or start a new row.";
const TRAY_EMPTY: &str = "Drag a tile here, or click its −, to hide it.";

/// A press on a tile: where (the grid's DIPs) and where on the tile.
struct Press { id: String, at: (f32, f32), grab: (f32, f32) }

#[derive(Default)]
pub struct State {
    /// The grid's order while a tile is dragged around it.
    pub order: Option<Vec<String>>,
    /// The dragged tile, and whether it starts a new row where it has been dragged to.
    pub row: Option<(String, bool)>,
    /// Sizes while the picked tile's corner is dragged.
    pub spans: HashMap<String, Size>,
    press: Option<Press>,
    dragging: bool,
    resize: Option<(String, Size)>,
    /// Tiles jump to their places on the next pass instead of gliding (after the grid is made again).
    pub snap: bool,
    over_tray: bool,
    /// The Hidden tray, in the card's DIPs.
    tray: (f32, f32, f32, f32),
}

impl State {
    /// The tile being dragged.
    pub fn held(&self) -> Option<&str> { self.press.as_ref().filter(|_| self.dragging).map(|p| p.id.as_str()) }
}

thread_local! {
    static DASH: RefCell<Option<ID2D1StrokeStyle>> = const { RefCell::new(None) };
}

/// A rounded rectangle's dashed outline (4 on, 3 off, 1 DIP), centred on the rectangle's edge.
fn dashed_round(c: &Canvas, x: f32, y: f32, w: f32, h: f32, r: f32, col: Rgba) {
    let style = DASH.with(|d| {
        if d.borrow().is_none() {
            let props = D2D1_STROKE_STYLE_PROPERTIES {
                startCap: D2D1_CAP_STYLE_FLAT, endCap: D2D1_CAP_STYLE_FLAT, dashCap: D2D1_CAP_STYLE_FLAT,
                lineJoin: D2D1_LINE_JOIN_MITER, miterLimit: 10.0, dashStyle: D2D1_DASH_STYLE_CUSTOM, dashOffset: 0.0,
            };
            let f: &ID2D1Factory = &c.gfx().factory;
            // SAFETY: `f` is the live factory `c` draws with, and `props` and the dash array outlive the call.
            *d.borrow_mut() = unsafe { f.CreateStrokeStyle(&props, Some(&[4.0, 3.0])).ok() };
        }
        d.borrow().clone()
    });
    // SAFETY: `c`'s render target is live while we draw; `rr`, `brush` and `style` outlive the calls.
    unsafe {
        let Ok(brush) = c.target().CreateSolidColorBrush(&col.d2d(), None) else { return };
        let rr = D2D1_ROUNDED_RECT { rect: D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + h }, radiusX: r, radiusY: r };
        c.target().DrawRoundedRectangle(&rr, &brush, 1.0, style.as_ref());
    }
}

/// The pointer is on a placed tile.
fn is_on(pl: &Place, p: (f32, f32)) -> bool { p.0 >= pl.x && p.1 >= pl.y && p.0 <= pl.x + pl.wd && p.1 <= pl.y + pl.ht }

impl Cc {
    /// Make the grid again after Edit mode changed something (ControlCenterGrid.Rebuild).
    pub fn rebuild(&mut self) {
        if self.closed { return; }
        self.update_shown();
        self.edit.order = None;
        self.edit.row = None;
        self.edit.spans.clear();
        self.edit.snap = true;
        let w = self.lay.w;
        if w > 0.0 { self.layout(w); }
        self.invalidate();
        if !self.editing { self.refresh(); }
    }

    pub fn enter_edit(&mut self, select: Option<String>) {
        if self.closed { return; }
        self.leave_page();
        self.page = None;
        self.editing = true;
        self.selected = select;
        self.rebuild();
    }

    fn leave_edit(&mut self) {
        self.editing = false;
        self.selected = None;
        self.rebuild();
    }

    pub fn hide(&mut self, id: &str) {
        edit_settings(|s| {
            if !s.control_center_hidden.iter().any(|x| x == id) { s.control_center_hidden.push(id.to_string()); }
            m::set_new_row(s, id, false);
        });
        if self.selected.as_deref() == Some(id) { self.selected = None; }
        self.rebuild();
    }

    fn resize_to(&mut self, id: &str, z: Size) {
        edit_settings(|s| m::set_size(s, id, z));
        self.rebuild();
    }

    /// The grid's order into the saved order; hidden tiles (and the battery on a desktop) keep their places. The
    /// dragged tile's new row with it.
    fn save_order(&mut self) {
        let in_grid = self.grid_ids();
        let row = self.edit.row.take();
        edit_settings(|s| {
            if let Some((id, on)) = &row { m::set_new_row(s, id, *on); }
            let mut k = 0;
            let order: Vec<String> = m::order(s).into_iter().map(|id| if in_grid.contains(&id) { k += 1; in_grid[k - 1].clone() } else { id }).collect();
            let default: Vec<String> = m::ALL.iter().map(|x| x.id.to_string()).collect();
            s.control_center_order = if order == default { None } else { Some(order) };
        });
        self.edit.order = None;
        self.update_shown();
    }

    // ───────────────────────── the header and the size strip ─────────────────────────

    fn picked(&self) -> Option<String> { self.selected.clone().filter(|id| self.is_shown(id)) }

    fn seg_h(&self) -> f32 { 2.0 + 2.0 + 3.0 + line_h(self.scale, 11.5, Weight::Normal) + 2.0 }

    fn head_row_h(&self) -> f32 {
        let k = self.scale;
        let pill = 3.0 + line_h(k, 12.0, Weight::Semibold) + 4.0;
        line_h(k, 13.5, Weight::Semibold).max(pill)
    }

    fn strip_h(&self, w: f32) -> f32 {
        let k = self.scale;
        let h = match self.picked() {
            None => measure(k, HINT, &st_wrap(11.5, Weight::Normal, w)).1,
            Some(id) => {
                let mut h = line_h(k, 12.0, Weight::Semibold).max(self.seg_h());
                let row = 6.0 + line_h(k, 11.5, Weight::Normal).max(self.seg_h());
                if m::widths(&id).iter().map(|&c| m::max_rows(&id, c)).max().unwrap_or(1) > 1 { h += row; }
                // New row.
                h + row
            }
        };
        h.max(24.0)
    }

    pub fn edit_header_height(&self, w: f32) -> f32 { self.head_row_h() + 8.0 + self.strip_h(w - 2.0) + 12.0 }

    pub fn edit_header_ui(&mut self, ui: &mut Ui, p: &Pal, x: f32, y: f32, w: f32) {
        let k = ui.scale;
        let c = ui.c;
        let (hx, hw) = (x + 2.0, w - 2.0);
        let hh = self.head_row_h();
        // Done, and Reset beside it.
        let dt = ui.text("Done", &st(12.0, Weight::Semibold));
        let (dw, dh) = (24.0 + dt.width, 7.0 + snap(dt.height, k));
        let (dx, dy) = (hx + hw - dw, y + snap((hh - dh) / 2.0, k));
        let done = ui.hit("cc-done", dx, dy, dw, dh);
        let dbg = if inside(ui, dx, dy, dw, dh) { p.on_hover } else { p.accent };
        c.fill_round(dx, dy, dw, dh, 11.0, dbg);
        c.text(&dt, dx + 12.0, dy + 3.0, WHITE);
        let rt = ui.text("Reset", &st(12.0, Weight::Normal));
        let (rw, rh) = (20.0 + rt.width, 7.0 + snap(rt.height, k));
        let (rx, ry) = (dx - 4.0 - rw, y + snap((hh - rh) / 2.0, k));
        let reset = ui.hit("cc-reset", rx, ry, rw, rh);
        ui.tip(&reset, "Back to the default tiles, sizes and order");
        let rhov = inside(ui, rx, ry, rw, rh);
        if rhov { c.fill_round(rx, ry, rw, rh, 11.0, p.faint); }
        c.text_on(&rt, rx + 10.0, ry + 3.0, p.sub, if rhov { comp(p.card, p.faint) } else { p.card });
        let th = line_h(k, 13.5, Weight::Semibold);
        text(ui, "Edit Control Center", &st_w(13.5, Weight::Semibold, rx - hx), hx, y + snap((hh - th) / 2.0, k), p.fg, p.card);
        if done.clicked { self.leave_edit(); ui.redraw(); return; }
        if reset.clicked {
            edit_settings(|s| {
                s.control_center_order = None;
                s.control_center_hidden.clear();
                s.control_center_sizes.clear();
                s.control_center_new_row.clear();
            });
            self.selected = None;
            self.rebuild();
            ui.redraw();
            return;
        }
        // The size strip.
        let sy = y + hh + 8.0;
        let Some(id) = self.picked() else {
            text(ui, HINT, &st_wrap(11.5, Weight::Normal, hw), hx, sy, p.sub, p.card);
            return;
        };
        let z = self.size(&id);
        let widths = m::widths(&id);
        let row_h = line_h(k, 12.0, Weight::Semibold).max(self.seg_h());
        let mut pick = None;
        let sw = self.segments(ui, p, hx + hw, sy, row_h, &[1, 2, 3, 4], &|c| m::width_name(c).to_string(), &|c| c == z.cols, &|c| widths.contains(&c), "w", &mut |c| {
            pick = Some(Size { cols: c, rows: z.rows.min(m::max_rows(&id, c)) });
        });
        let nh = line_h(k, 12.0, Weight::Semibold);
        text(ui, m::name(&id), &st_w(12.0, Weight::Semibold, hw - sw), hx, sy + snap((row_h - nh) / 2.0, k), p.fg, p.card);
        let tallest = widths.iter().map(|&c| m::max_rows(&id, c)).max().unwrap_or(1);
        let hrow = line_h(k, 11.5, Weight::Normal).max(self.seg_h());
        let lh = line_h(k, 11.5, Weight::Normal);
        let mut hy = sy + row_h + 6.0;
        if tallest > 1 {
            let max = m::max_rows(&id, z.cols);
            let vals: Vec<i32> = (1..=tallest).collect();
            self.segments(ui, p, hx + hw, hy, hrow, &vals, &|r| r.to_string(), &|r| r == z.rows, &|r| r <= max, "h", &mut |r| {
                pick = Some(Size { cols: z.cols, rows: r });
            });
            text(ui, "Height", &st(11.5, Weight::Normal), hx, hy + snap((hrow - lh) / 2.0, k), p.sub, p.card);
            hy += hrow + 6.0;
        }
        // New row: under the tile before it, also where that one's row has room left (nothing for the first to leave).
        let on = self.starts_row(&id);
        let first = self.grid_ids().first() == Some(&id);
        let mut row = None;
        self.segments(ui, p, hx + hw, hy, hrow, &[0, 1], &|v| if v == 1 { "On" } else { "Off" }.to_string(), &|v| (v == 1) == on, &|v| v == 0 || !first, "row", &mut |v| {
            row = Some(v == 1);
        });
        text(ui, "New row", &st(11.5, Weight::Normal), hx, hy + snap((hrow - lh) / 2.0, k), p.sub, p.card);
        if let Some(nz) = pick { self.resize_to(&id, nz); ui.redraw(); }
        else if let Some(on) = row {
            edit_settings(|s| m::set_new_row(s, &id, on));
            self.rebuild();
            ui.redraw();
        }
    }

    /// A pill of choices, its right edge at `right`: the current one in the accent colour, ones this tile doesn't
    /// come in struck through. Returns its width.
    #[allow(clippy::too_many_arguments)]
    fn segments(&self, ui: &mut Ui, p: &Pal, right: f32, y: f32, row_h: f32, values: &[i32], label: &dyn Fn(i32) -> String,
                current: &dyn Fn(i32) -> bool, offered: &dyn Fn(i32) -> bool, what: &str, pick: &mut dyn FnMut(i32)) -> f32 {
        let k = ui.scale;
        let c = ui.c;
        let texts: Vec<_> = values.iter().map(|&v| {
            let cur = current(v);
            ui.text(&label(v), &st(11.5, if cur { Weight::Semibold } else { Weight::Normal }))
        }).collect();
        let seg_w: Vec<f32> = texts.iter().map(|t| (14.0 + t.width).max(30.0)).collect();
        let total = 4.0 + seg_w.iter().map(|w| w + 2.0).sum::<f32>();
        let wh = self.seg_h();
        let (wx, wy) = (right - total, y + snap((row_h - wh) / 2.0, k));
        c.fill_round(wx, wy, total, wh, 11.0, p.module_bg);
        let over = p.over(p.module_bg);
        let mut sx = wx + 2.0 + 1.0;
        for (i, &v) in values.iter().enumerate() {
            let (cur, ok) = (current(v), offered(v));
            let (bw, bh) = (seg_w[i], wh - 4.0);
            let by = wy + 2.0;
            let mut bg = None;
            if cur { bg = Some(p.accent); }
            else if ok {
                let hit = ui.hit(("cc-seg", what, v), sx, by, bw, bh);
                if inside(ui, sx, by, bw, bh) { bg = Some(p.hover_bg); }
                if hit.clicked { pick(v); }
            }
            if let Some(b) = bg { c.fill_round(sx, by, bw, bh, 9.0, b); }
            let t = &texts[i];
            let (tx, ty) = (sx + snap((bw - t.width) / 2.0, k), by + 2.0);
            let col = if cur { WHITE } else if ok { p.fg } else { p.sub };
            let ground = match bg { Some(b) => comp(over, b), None => over };
            if ok || cur { c.text_on(t, tx, ty, col, ground); }
            else {
                c.layer(None, 0.55, || {
                    c.text_on(t, tx, ty, col, ground);
                    let ly = ty + snap(t.height * 0.56, k);
                    c.line(tx, ly, tx + t.width, ly, 1.0, col);
                });
            }
            sx += bw + 2.0;
        }
        total
    }

    // ───────────────────────── the grid in Edit mode ─────────────────────────

    /// The grid with the held tile at `to` among the others, starting a new row there or not.
    fn grid_with(&self, ids: &[String], held: &str, to: usize, new_row: bool) -> Layout {
        let mut tiles = self.tiles(ids);
        let mut l = Layout { col_w: self.lay.col_w, ..Default::default() };
        if let Some(cur) = tiles.iter().position(|t| t.0 == held) {
            let mut t = tiles.remove(cur);
            t.2 = new_row;
            tiles.insert(to.min(tiles.len()), t);
        }
        self.grid(&mut l, &tiles);
        l
    }

    /// The grid if the held tile came last and started a new row.
    pub fn held_last(&self, ids: &[String], held: &str) -> Layout { self.grid_with(ids, held, ids.len(), true) }

    /// Whether the held tile, put at `to`, starts a new row for the pointer at `p`, and whether it's under the pointer
    /// then. Read off the two places it could have there, not off where the tiles are now: what the answer moves
    /// can't change the answer, so a still pointer can't flip it back and forth.
    fn new_row_at(&self, ids: &[String], held: &str, to: usize, p: (f32, f32)) -> Option<(bool, bool)> {
        let (plain, under) = (self.grid_with(ids, held, to, false), self.grid_with(ids, held, to, true));
        let (a, b) = (plain.place(held)?, under.place(held)?);
        let new_row = if (a.r, a.c) == (b.r, b.c) {
            // The same place either way: the tile keeps what it had.
            m::new_row(&ui::settings(), held)
        } else if p.1 < b.y - GAP / 2.0 { false }
        else if p.1 >= a.y + a.ht + GAP / 2.0 { true }
        // A tall tile's two places share a row: there it stays as it is.
        else { self.starts_row(held) };
        Some((new_row, is_on(if new_row { b } else { a }, p)))
    }

    /// Where a held tile should go for the pointer at `p` (the grid's DIPs): its new index and whether it starts a
    /// new row there, or None to stay.
    fn drop_target(&self, p: (f32, f32), held: &str) -> Option<(usize, bool)> {
        let ids = self.grid_ids();
        let cur = ids.iter().position(|x| x == held)?;
        let l = &self.lay;
        // The tile's index once the held one is out of the list.
        let less = |i: usize| if cur < i { i - 1 } else { i };
        let (to, new_row) = if l.place(held).is_some_and(|pl| is_on(pl, p)) {
            // Over the gap kept for it: it's where it should be.
            (cur, self.new_row_at(&ids, held, cur, p)?.0)
        } else if let Some(o) = l.places.iter().find(|pl| pl.id != held && is_on(pl, p)) {
            let after = p.0 > o.x + o.wd / 2.0;
            let to = less(ids.iter().position(|x| *x == o.id)? + after as usize);
            (to, self.new_row_at(&ids, held, to, p)?.0)
        } else {
            // Over an empty cell or past the end: after the last tile that comes before the pointer.
            let (mut last, mut last_tall) = (0, 0);
            for (i, id) in ids.iter().enumerate() {
                if id == held { continue; }
                let Some(pl) = l.place(id) else { continue };
                if pl.y + pl.ht <= p.1 || (pl.y <= p.1 && pl.x < p.0) { last = i + 1; }
                // A tall tile's first row is over the pointer: it may come before it, whichever side it's on.
                if pl.y + l.row_h[pl.r] <= p.1 || (pl.y <= p.1 && pl.x < p.0) { last_tall = i + 1; }
            }
            let (to, tall) = (less(last), less(last_tall));
            let new_row = self.new_row_at(&ids, held, to, p)?.0;
            // After the tall one if that puts it right under the pointer (the cell beside the tall tile's lower
            // half, which coming before the tall tile would push away).
            match self.new_row_at(&ids, held, tall, p) { Some((row, true)) if tall != to => (tall, row), _ => (to, new_row) }
        };
        (to != cur || new_row != self.starts_row(held)).then_some((to, new_row))
    }

    /// Send the held tile where the pointer at `p` wants it; true if the grid changed. Followed through at once:
    /// moving the tile moves the others, and beside a tall tile that can put another one under the pointer, which
    /// sends it on again, or straight back. Where that goes round in a circle it stops at the first arrangement
    /// to come up twice, so the grid never flips back and forth under a pointer at rest.
    fn drag_to(&mut self, p: (f32, f32), held: &str) -> bool {
        let state = |c: &Cc| (c.grid_ids(), c.starts_row(held));
        let mut seen = vec![state(self)];
        while seen.len() < 16 {
            let Some((to, new_row)) = self.drop_target(p, held) else { break };
            let mut ids = self.grid_ids();
            let Some(cur) = ids.iter().position(|x| x == held) else { break };
            let id = ids.remove(cur);
            ids.insert(to.min(ids.len()), id);
            self.edit.order = Some(ids);
            self.edit.row = Some((held.to_string(), new_row));
            self.layout(self.lay.w);
            let now = state(self);
            if seen.contains(&now) { break; }
            seen.push(now);
        }
        state(self) != seen[0]
    }

    pub fn edit_grid_ui(&mut self, ui: &mut Ui, p: &Pal, gx: f32, gy: f32) {
        let k = ui.scale;
        let c = ui.c;
        let mouse = ui.st.mouse.map(|(x, y)| (x - gx, y - gy));
        // What the pointer did since the last pass: a held tile moves, a corner resizes, a release lands.
        if let Some((id, from)) = self.edit.resize.clone() {
            match ui.dragging(("cc-handle", id.as_str())) {
                Some((mx, my)) => {
                    if let Some(pl) = self.lay.place(&id).cloned() {
                        let step = self.lay.col_w + GAP;
                        let want = ((mx - gx - pl.x + GAP) / step).round() as i32;
                        let cols = *m::widths(&id).iter().min_by_key(|&&c| ((c - want).abs(), -c)).unwrap();
                        let rows = (((my - gy - pl.y + GAP) / (ROW_H + GAP)).round() as i32).clamp(1, m::max_rows(&id, cols));
                        let z = Size { cols, rows };
                        if self.size(&id) != z { self.edit.spans.insert(id.clone(), z); self.layout(self.lay.w); self.invalidate(); }
                    }
                }
                None => {
                    self.edit.resize = None;
                    let z = self.size(&id);
                    if z != from { self.selected = Some(id.clone()); self.resize_to(&id, z); }
                    else { self.edit.spans.clear(); self.layout(self.lay.w); }
                    ui.redraw();
                }
            }
        }
        if let Some(pr) = self.edit.press.as_ref().map(|p| (p.id.clone(), p.at)) {
            let (id, at) = pr;
            match ui.dragging(("cc-ed", id.as_str())) {
                Some((mx, my)) => {
                    let q = (mx - gx, my - gy);
                    if !self.edit.dragging && ((q.0 - at.0).powi(2) + (q.1 - at.1).powi(2)).sqrt() >= 4.0 {
                        self.edit.dragging = true;
                        // The row to drop it on under the last one.
                        self.layout(self.lay.w);
                        self.invalidate();
                    }
                    if self.edit.dragging {
                        let (tx, ty, tw, th) = self.edit.tray;
                        self.edit.over_tray = mx >= tx && my >= ty && mx <= tx + tw && my <= ty + th;
                        if !self.edit.over_tray && self.drag_to(q, &id) { self.invalidate(); }
                    }
                }
                None => {
                    let dragged = self.edit.dragging;
                    let over_tray = dragged && self.edit.over_tray;
                    self.edit.press = None;
                    self.edit.dragging = false;
                    self.edit.over_tray = false;
                    if !dragged {
                        self.selected = if self.selected.as_deref() == Some(id.as_str()) { None } else { Some(id.clone()) };
                        self.rebuild();
                    } else if over_tray {
                        self.hide(&id);
                    } else {
                        self.save_order();
                        self.layout(self.lay.w);
                        // The row to drop it on is gone again.
                        self.invalidate();
                    }
                    ui.redraw();
                }
            }
        }

        // The empty cells, as places to move tiles to.
        let empty = Theme::with_alpha(p.fg, 0.24);
        for (r, row) in self.lay.used.iter().enumerate() {
            if r >= self.lay.row_y.len() { break; }
            for (col, used) in row.iter().enumerate() {
                if !used { dashed_round(c, gx + self.lay.x_of(col) + 0.5, gy + self.lay.row_y[r] + 0.5, self.lay.col_w - 1.0, self.lay.row_h[r] - 1.0, p.radius, empty); }
            }
        }
        let held = self.edit.press.as_ref().filter(|_| self.edit.dragging).map(|pr| pr.id.clone());
        let ms = if self.edit.snap { 0 } else { 200 };
        let mut places = self.lay.places.clone();
        // The held tile (and one settling back with its lift) on top.
        places.sort_by_key(|pl| held.as_deref() == Some(pl.id.as_str()));
        let mut new_press = None;
        let mut new_resize = None;
        let mut hide = None;
        for pl in &places {
            let id = pl.id.as_str();
            let (kx, ky) = (("cc-tx", id), ("cc-ty", id));
            let (x, y) = if held.as_deref() == Some(id) {
                let grab = self.edit.press.as_ref().map(|p| p.grab).unwrap_or((0.0, 0.0));
                let (mx, my) = mouse.unwrap_or((pl.x, pl.y));
                let (hx, hy) = (mx - grab.0, my - grab.1);
                ui.snap_anim(kx, hx);
                ui.snap_anim(ky, hy);
                (hx, hy)
            } else {
                (ui.tween(kx, pl.x, pl.x, ms, Ease::CubicOut), ui.tween(ky, pl.y, pl.y, ms, Ease::CubicOut))
            };
            let (x, y) = (gx + x, gy + y);
            let (w, h) = (pl.wd, pl.ht);
            let lift = ui.tween(("cc-lift", id), 1.0, if held.as_deref() == Some(id) { 1.04 } else { 1.0 }, 140, Ease::CubicOut);
            let hit = ui.hit(("cc-ed", id), x, y, w, h);
            let (cx, cy) = (x + w / 2.0, y + h / 2.0);
            c.offset(cx - lift * cx, cy - lift * cy, lift, || {
                c.layer(None, 0.88, || self.tile_ui(ui, p, id, x, y, w, h, false));
            });
            let sel = self.selected.as_deref() == Some(id);
            if sel { c.stroke_round(x - 3.0, y - 3.0, w + 6.0, h + 6.0, p.radius + 3.0, 2.0, p.accent); }
            else { dashed_round(c, x + 0.5, y + 0.5, w - 1.0, h - 1.0, p.radius, Theme::with_alpha(p.fg, 0.30)); }
            // − hides it.
            let minus = ui.hit(("cc-minus", id), x - 7.0, y - 7.0, 20.0, 20.0);
            if minus.hovered { ui.tip(&minus, format!("Hide {}", m::name(id))); }
            c.fill_ellipse(x + 3.0, y + 3.0, 10.0, 10.0, Rgba(0x5A, 0x5A, 0x63, 255));
            c.line_icon(MINUS_ICON, x + 3.0 - 6.0, y + 3.0 - 6.0, 12.0, 3.0, WHITE);
            if minus.clicked { hide = Some(id.to_string()); }
            if sel {
                let handle = ui.hit(("cc-handle", id), x + w - 7.0, y + h - 7.0, 14.0, 14.0);
                ui.tip(&handle, "Drag to resize");
                c.fill_ellipse(x + w, y + h, 7.0, 7.0, WHITE);
                c.stroke_ellipse(x + w, y + h, 5.5, 5.5, 3.0, p.accent);
                if handle.pressed && self.edit.resize.is_none() { new_resize = Some((id.to_string(), self.size(id))); }
            }
            if hit.pressed && self.edit.press.is_none() && self.edit.resize.is_none() {
                if let Some((mx, my)) = mouse { new_press = Some(Press { id: id.to_string(), at: (mx, my), grab: (mx - (x - gx), my - (y - gy)) }); }
            }
        }
        self.edit.snap = false;
        if let Some(id) = hide { self.hide(&id); ui.redraw(); return; }
        if new_resize.is_some() { self.edit.resize = new_resize; }
        else if new_press.is_some() { self.edit.press = new_press; }
        let _ = k;
    }

    // ───────────────────────── the Hidden tray ─────────────────────────

    fn hidden(&self) -> Vec<String> {
        let s = ui::settings();
        m::order(&s).into_iter().filter(|id| !m::shown(&s, id) && (id != "battery" || self.has_battery)).collect()
    }

    /// The chips' places in the tray (from its inner top-left) and the box's height.
    fn chips(&self, w: f32) -> (Vec<(String, f32, f32, f32, f32)>, f32) {
        let k = self.scale;
        let avail = w - 10.0;
        let ids = self.hidden();
        if ids.is_empty() {
            let h = measure(k, TRAY_EMPTY, &st_wrap(11.5, Weight::Normal, avail - 4.0)).1;
            return (Vec::new(), 8.0 + 2.0 + h + 8.0 + 2.0);
        }
        let ch = 9.0 + line_h(k, 11.5, Weight::Normal).max(13.0);
        let (mut x, mut y) = (0.0, 0.0);
        let mut out = Vec::new();
        for id in ids {
            let tw = measure(k, m::name(&id), &st(11.5, Weight::Normal)).0;
            let cw = 8.0 + 11.0 + 6.0 + 13.0 + 5.0 + tw + 10.0;
            if x > 0.0 && x + cw + 6.0 > avail + 0.01 { x = 0.0; y += ch + 6.0; }
            out.push((id, x, y, cw, ch));
            x += cw + 6.0;
        }
        (out, 8.0 + y + ch + 6.0 + 2.0)
    }

    pub fn tray_height(&self, w: f32) -> f32 { 12.0 + line_h(self.scale, 11.5, Weight::Semibold) + 6.0 + self.chips(w).1 }

    pub fn tray_ui(&mut self, ui: &mut Ui, p: &Pal, x: f32, y: f32, w: f32) {
        let k = ui.scale;
        let c = ui.c;
        let cap_h = line_h(k, 11.5, Weight::Semibold);
        text(ui, "Hidden", &st(11.5, Weight::Semibold), x + 2.0, y + 12.0, p.sub, p.card);
        let by = y + 12.0 + cap_h + 6.0;
        let (chips, bh) = self.chips(w);
        self.edit.tray = (x, by, w, bh);
        let bg = if self.edit.dragging && self.edit.over_tray { Theme::with_alpha(p.accent, 0.18) } else { p.module_bg };
        c.fill_round(x, by, w, bh, p.radius, bg);
        let over = p.over(bg);
        if chips.is_empty() {
            text(ui, TRAY_EMPTY, &st_wrap(11.5, Weight::Normal, w - 14.0), x + 10.0, by + 10.0, p.sub, over);
            return;
        }
        let mut show = None;
        for (id, cx, cy, cw, ch) in &chips {
            let (cx, cy) = (x + 8.0 + cx, by + 8.0 + cy);
            let hit = ui.hit(("cc-chip-h", id.as_str()), cx, cy, *cw, *ch);
            let hov = inside(ui, cx, cy, *cw, *ch);
            let chip_bg = if hov { p.circle_off_hover } else { p.circle_off };
            c.fill_round(cx, cy, *cw, *ch, 12.0, chip_bg);
            let rh = ch - 9.0;
            let ry = cy + 4.0;
            c.line_icon(mi::PLUS, cx + 8.0, ry + (rh - 11.0) / 2.0, 11.0, 2.4, p.fg);
            if let Some(md) = m::find(id) { c.line_icon(md.icon, cx + 25.0, ry + (rh - 13.0) / 2.0, 13.0, 1.8, p.fg); }
            let th = line_h(k, 11.5, Weight::Normal);
            text(ui, m::name(id), &st(11.5, Weight::Normal), cx + 43.0, ry + snap((rh - th) / 2.0, k), p.fg, comp(over, chip_bg));
            if hit.clicked { show = Some(id.clone()); }
        }
        if let Some(id) = show {
            edit_settings(|s| s.control_center_hidden.retain(|x| *x != id));
            self.selected = Some(id);
            self.rebuild();
            ui.redraw();
        }
    }
}
