//! The Background apps card (TrayCard.cs, mockup D4): drops from the chevron in the bar's right pill. Two groups,
//! "In the bar" and "Only here". Click an icon for what it does in the Windows tray, right-click for the app's own
//! menu, use the pin (or drag between the groups) to choose what sits in the bar, and drag to change the order.
//!
//! It's a menu (`ui::menu`, 300 wide, hosting the menus opened from it) with the groups as custom content.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{POINT, RECT};
use windows::Win32::Graphics::DirectWrite::DWRITE_LINE_SPACING_METHOD_UNIFORM;

use super::trayhost::{self, Button, Shown};
use crate::gfx::{Canvas, Rgba, Text, TextStyle, Weight};
use crate::ui::menu::{icons, At, Content, Menu, MenuHandle};
use crate::ui::{Ease, Ui};
use crate::win::GetCursorPos;

const WIDTH: f32 = 300.0;
const TILE_W: f32 = 70.0;
const TILE_H: f32 = 66.0;
const PER_ROW: usize = 4;
const GLIDE: Duration = Duration::from_millis(200);
const LIFT: Duration = Duration::from_millis(140);
const FOOT: &str = "Click an icon to do what it does in the Windows tray. Right-click for the app's own menu (the card stays open behind it). Drag to reorder; the pin keeps it in the bar.";

thread_local! {
    static OPEN: RefCell<Option<(MenuHandle, Rc<RefCell<Card>>)>> = const { RefCell::new(None) };
    static CLOSED_AT: Cell<Option<Instant>> = const { Cell::new(None) };
    static WATCHING: Cell<bool> = const { Cell::new(false) };
}

struct Card {
    pinned: Vec<Shown>,
    others: Vec<Shown>,
    bar_bottom: i32,
    scale: f32,
    hovered: Option<String>,
    last_mouse: Option<(f32, f32)>,
    /// The panel's top-left on screen (pixels), for telling apps where their icon is.
    origin: (f32, f32),
    /// Pressed on a tile: its key and where in the tile.
    press: Option<(String, (f32, f32))>,
    drag: Option<String>,
    /// Tiles gliding into their place: from this offset, since.
    glides: HashMap<String, ((f32, f32), Instant)>,
    /// The held tile's lift: (on, since).
    lift: (bool, Instant),
    /// Measured once: the heading's and the captions' text heights.
    head_h: f32,
    cap_h: f32,
}

/// Is the card open?
pub fn is_open() -> bool { OPEN.with(|o| o.borrow().as_ref().is_some_and(|(h, _)| h.is_open())) }

/// Close the card (it shrinks away).
pub fn close() {
    if let Some((h, _)) = OPEN.with(|o| o.borrow().clone()) { h.close(); }
}

/// When the card last closed (a click on the chevron that closed it by taking the focus must not open it again).
pub fn closed_at() -> Option<Instant> { CLOSED_AT.with(|c| c.get()) }

/// The chevron: open the card, or close it if it's open. `right_px`, `top_px`: the card's top-right on screen.
pub fn toggle(right_px: i32, top_px: i32, scale: f32) {
    if is_open() { close(); return; }
    if closed_at().is_some_and(|t| t.elapsed() < Duration::from_millis(300)) { return; }
    show(right_px, top_px, scale);
}

/// Open the card under the bar, its right edge at `right_px` (TrayCard.Show).
pub fn show(right_px: i32, top_px: i32, scale: f32) -> MenuHandle {
    close();
    if !WATCHING.with(|w| w.replace(true)) { trayhost::on_change(changed); }
    let g = crate::ui::gfx();
    let measure = |s: &str, size: f32, weight: Weight| g.text_with(s, &TextStyle { size, weight, ..Default::default() }).height;
    let card = Rc::new(RefCell::new(Card {
        pinned: Vec::new(), others: Vec::new(), bar_bottom: top_px - (6.0 * scale).round() as i32, scale,
        hovered: None, last_mouse: None, origin: (0.0, 0.0), press: None, drag: None, glides: HashMap::new(),
        lift: (false, Instant::now() - LIFT),
        head_h: measure("Background apps", 13.0, Weight::Semibold).max(measure("0 running", 11.0, Weight::Normal)),
        cap_h: measure("In the bar", 11.0, Weight::Semibold),
    }));
    card.borrow_mut().fill();
    let mut m = Menu::with_width(WIDTH);
    m.hosts_menus();
    m.scale(scale);
    m.custom(Body(card.clone()));
    m.separator();
    m.custom(Foot);
    let h = m.open(right_px, top_px, At::BelowRight);
    let me = h.clone();
    h.on_closed(move || {
        CLOSED_AT.with(|c| c.set(Some(Instant::now())));
        OPEN.with(|o| {
            let mut o = o.borrow_mut();
            if o.as_ref().is_some_and(|(x, _)| *x == me) { *o = None; }
        });
    });
    OPEN.with(|o| *o.borrow_mut() = Some((h.clone(), card)));
    h
}

/// The tray changed: show it (after a drag, which catches up when it ends).
fn changed() {
    let Some((h, card)) = OPEN.with(|o| o.borrow().clone()) else { return };
    {
        let Ok(mut c) = card.try_borrow_mut() else { return };
        if c.drag.is_some() { return; }
        c.fill();
    }
    h.relayout();
}

fn rows(n: usize) -> usize { n.div_ceil(PER_ROW).max(1) }

/// A group's height: at least one row tall, so there's always somewhere to drop an icon.
fn group_h(n: usize) -> f32 { TILE_H.max(if n == 0 { 0.0 } else { rows(n) as f32 * TILE_H }) }

struct Layout { cap1: f32, g1: f32, cap2: f32, g2: f32, h: f32 }

impl Card {
    fn fill(&mut self) {
        self.pinned = trayhost::pinned();
        self.others = trayhost::others();
        let keys: Vec<String> = self.pinned.iter().chain(&self.others).map(|s| s.key.clone()).collect();
        self.glides.retain(|k, _| keys.contains(k));
    }

    /// Where things go, from the top of the content.
    fn layout(&self) -> Layout {
        let mut y = 5.0 + self.head_h + 8.0;
        let cap1 = y + 2.0;
        y += 2.0 + self.cap_h + 4.0;
        let g1 = y;
        y += group_h(self.pinned.len()) + 6.0;
        let cap2 = y + 2.0;
        y += 2.0 + self.cap_h + 4.0;
        let g2 = y;
        y += group_h(self.others.len()) + 6.0;
        Layout { cap1, g1, cap2, g2, h: y }
    }

    fn find(&self, key: &str) -> Option<(bool, usize)> {
        if let Some(i) = self.pinned.iter().position(|s| s.key == key) { return Some((true, i)); }
        self.others.iter().position(|s| s.key == key).map(|i| (false, i))
    }

    /// A tile's place (relative to the content's top-left), leaving out any glide.
    fn slot(&self, l: &Layout, pinned: bool, i: usize) -> (f32, f32) {
        let gy = if pinned { l.g1 } else { l.g2 };
        (2.0 + (i % PER_ROW) as f32 * TILE_W, gy + (i / PER_ROW) as f32 * TILE_H)
    }

    fn glide_offset(&self, key: &str) -> ((f32, f32), bool) {
        match self.glides.get(key) {
            Some(&((dx, dy), since)) => {
                let t = since.elapsed().as_secs_f32() / GLIDE.as_secs_f32();
                if t >= 1.0 { ((0.0, 0.0), false) } else { let k = 1.0 - Ease::CubicOut.at(t); ((dx * k, dy * k), true) }
            }
            None => ((0.0, 0.0), false),
        }
    }

    fn all_keys(&self) -> Vec<(String, bool, usize)> {
        self.pinned.iter().enumerate().map(|(i, s)| (s.key.clone(), true, i))
            .chain(self.others.iter().enumerate().map(|(i, s)| (s.key.clone(), false, i))).collect()
    }

    /// Screen pixels of a tile's icon plate, for the app.
    fn plate_px(&self, x: f32, y: f32) -> RECT {
        let (ox, oy, k) = (self.origin.0, self.origin.1, self.scale);
        let (px, py) = (x + (TILE_W - 36.0) / 2.0, y + 5.0);
        RECT { left: (ox + px * k) as i32, top: (oy + py * k) as i32, right: (ox + (px + 36.0) * k) as i32, bottom: (oy + (py + 36.0) * k) as i32 }
    }
}

struct Body(Rc<RefCell<Card>>);

impl Content for Body {
    fn height(&mut self, _w: f32) -> f32 { self.0.borrow().layout().h }

    fn ui(&mut self, ui: &mut Ui, x: f32, y: f32, w: f32, _h: f32, menu: &MenuHandle) {
        let card = self.0.clone();
        let mut c = card.borrow_mut();
        let t = crate::ui::theme();
        let (fg, sub, bg) = (t.fg, t.sub, t.card_bg);
        let l = c.layout();

        // Where the panel is on screen (the pointer in DIPs against the pointer in pixels).
        let mouse = ui.mouse();
        if let Some((mx, my)) = mouse {
            let mut p = POINT::default();
            if GetCursorPos(&mut p).is_ok() { c.origin = (p.x as f32 - mx * ui.scale, p.y as f32 - my * ui.scale); }
        }

        // The heading: "Background apps", and how many on the right.
        let n = c.pinned.len() + c.others.len();
        let title = ui.text("Background apps", &TextStyle { size: 13.0, weight: Weight::Semibold, ..Default::default() });
        let count = ui.text(&if n == 1 { "1 running".to_string() } else { format!("{n} running") }, &TextStyle { size: 11.0, ..Default::default() });
        let line = c.head_h;
        ui.c.text(&title, x + 8.0, ui.snap(y + 5.0 + (line - title.height) / 2.0), fg);
        ui.c.text_on(&count, x + w - 8.0 - count.width, ui.snap(y + 5.0 + (line - count.height) / 2.0), sub, bg);

        // Captions and hints.
        let cap = TextStyle { size: 11.0, weight: Weight::Semibold, max_w: Some(w - 16.0), ..Default::default() };
        for (s, cy) in [("In the bar", l.cap1), ("Only here", l.cap2)] {
            let tt = ui.text(s, &cap);
            ui.c.text_on(&tt, x + 8.0, y + cy, sub, bg);
        }
        let hint = TextStyle { size: 12.0, max_w: Some(w - 4.0 - 20.0), wrap: true, ellipsis: false, ..Default::default() };
        for (empty, s, gy) in [(c.pinned.is_empty(), "Nothing yet. Pin an icon, or drag one up here.", l.g1), (c.others.is_empty(), "Every background app is in the bar.", l.g2)] {
            if !empty { continue; }
            let tt = ui.text(s, &hint);
            ui.c.text_on(&tt, x + 2.0 + 10.0, ui.snap(y + gy + (TILE_H - tt.height) / 2.0), sub, bg);
        }

        // The tiles: hit areas first (a tile, then its pin on top), then drawing.
        let keys = c.all_keys();
        let mut animating = false;
        let mut hovered_now: Option<String> = None;
        let mut actions: Vec<Action> = Vec::new();
        struct Draw { key: String, x: f32, y: f32, hover: bool, pinned: bool, pin_hover: bool, held: bool, lift: f32 }
        let mut draws: Vec<Draw> = Vec::new();
        for (key, pinned_group, i) in &keys {
            let (sx, sy) = c.slot(&l, *pinned_group, i.to_owned());
            let (off, moving) = c.glide_offset(key);
            animating |= moving;
            let held = c.drag.as_deref() == Some(key.as_str());
            let (tx, ty) = if held {
                match mouse.or(c.last_mouse) {
                    Some((mx, my)) => { let g = c.press.as_ref().map(|p| p.1).unwrap_or((0.0, 0.0)); (mx - x - g.0, my - y - g.1) }
                    None => (sx, sy),
                }
            } else { (sx + off.0, sy + off.1) };
            let tile = ui.hit(("tray-tile", key), x + sx, y + sy, TILE_W, TILE_H);
            let shown = if *pinned_group { &c.pinned[*i] } else { &c.others[*i] };
            let is_pinned = shown.pinned;
            let pin = ui.hit(("tray-pin", key), x + sx + TILE_W - 6.0 - 20.0, y + sy + 1.0, 20.0, 20.0);
            let hover = (tile.hovered || pin.hovered) && c.drag.is_none();
            // As TrayCard.cs: the tile says the icon's own tooltip (else its name), the pin what it will do.
            if c.drag.is_none() {
                if tile.hovered { ui.tip(&tile, if shown.title.trim().is_empty() { shown.name.as_str() } else { shown.title.as_str() }); }
                ui.tip(&pin, if is_pinned { "Remove from the bar" } else { "Keep in the bar" });
            }
            if hover { hovered_now = Some(key.clone()); }
            if pin.clicked { actions.push(Action::Pin(key.clone(), !is_pinned)); }
            if tile.pressed && c.press.is_none() {
                if let Some((mx, my)) = mouse { c.press = Some((key.clone(), (mx - x - sx, my - y - sy))); }
            }
            if c.press.as_ref().is_some_and(|p| p.0 == *key) {
                match ui.dragging(("tray-tile", key)) {
                    Some((mx, my)) => {
                        let down = ui.st.down_at.unwrap_or((mx, my));
                        if c.drag.is_none() && ((mx - down.0).abs() > 5.0 || (my - down.1).abs() > 5.0) {
                            c.drag = Some(key.clone());
                            c.lift = (true, Instant::now());
                        }
                        if c.drag.as_deref() == Some(key.as_str()) { actions.push(Action::DragOver(key.clone(), mx - x, my - y)); }
                    }
                    None => {
                        // Let go.
                        if c.drag.as_deref() == Some(key.as_str()) { actions.push(Action::Drop(key.clone(), tx, ty)); }
                        else if tile.clicked { actions.push(Action::Click(key.clone(), Button::Left, c.plate_px(x + sx, y + sy))); }
                        c.press = None;
                    }
                }
            }
            if tile.right_clicked || (pin.right_clicked) { actions.push(Action::Click(key.clone(), Button::Right, c.plate_px(x + sx, y + sy))); }
            let lt = c.lift.1.elapsed().as_secs_f32() / LIFT.as_secs_f32();
            let lift = if held || (!c.lift.0 && lt < 1.0 && c.glides.contains_key(key)) {
                let e = Ease::CubicOut.at(lt.min(1.0));
                if lt < 1.0 { animating = true; }
                if c.lift.0 { 1.0 + 0.08 * e } else { 1.08 - 0.08 * e }
            } else { 1.0 };
            draws.push(Draw { key: key.clone(), x: x + tx, y: y + ty, hover, pinned: is_pinned, pin_hover: pin.hovered, held, lift });
        }

        // Tell the app the pointer came onto (or left, or moved over) its icon.
        if hovered_now != c.hovered {
            if let Some(old) = c.hovered.take() {
                if let Some(d) = draws.iter().find(|d| d.key == old) { trayhost::hover(&old, false, c.plate_px(d.x, d.y)); }
            }
            if let Some(new) = &hovered_now {
                if let Some(d) = draws.iter().find(|d| d.key == *new) { trayhost::hover(new, true, c.plate_px(d.x, d.y)); }
            }
            c.hovered = hovered_now.clone();
        } else if let (Some(k), Some(m)) = (&hovered_now, mouse) {
            if c.last_mouse != Some(m) && c.press.is_none() { trayhost::mouse_move(k); }
        }
        if mouse.is_some() { c.last_mouse = mouse; }

        // Draw: the held tile last, on top.
        draws.sort_by_key(|d| d.held);
        let name_style = TextStyle { size: 11.0, max_w: Some(TILE_W - 8.0), ellipsis: true, ..Default::default() };
        for d in &draws {
            let Some(s) = c.pinned.iter().chain(&c.others).find(|s| s.key == d.key) else { continue };
            let name = ui.text(&s.name, &name_style);
            let pin_visible = d.pinned || d.hover || d.pin_hover;
            draw_tile(ui.c, d.x, d.y, s.icon.as_deref(), &name, d.hover, d.held, d.lift, pin_visible, d.pinned, &t);
        }
        drop(draws);

        if animating { ui.animate(); }
        drop(c);
        for a in actions { self.act(a, ui, menu, x, y); }
    }
}

enum Action { Pin(String, bool), Click(String, Button, RECT), DragOver(String, f32, f32), Drop(String, f32, f32) }

impl Body {
    fn act(&mut self, a: Action, ui: &mut Ui, menu: &MenuHandle, _x: f32, _y: f32) {
        match a {
            // The card refreshes when the tray says it changed.
            Action::Pin(key, pin) => trayhost::place(&key, pin, usize::MAX),
            Action::Click(key, Button::Right, px) => {
                // The app's menu opens on top and the card stays behind it. The app's own menu may take the focus for
                // a moment first (BarDock reads it, then shows it in glass): don't let that close the card.
                menu.hold_open(Duration::from_secs(2));
                let (bb, s) = { let c = self.0.borrow(); (c.bar_bottom, c.scale) };
                trayhost::click(&key, Button::Right, px, bb, s);
            }
            Action::Click(key, b, px) => {
                // Send the click while BarDock still has the focus (so the app may take it), then close, like the
                // Windows overflow: the app's own window or panel takes over.
                let (bb, s) = { let c = self.0.borrow(); (c.bar_bottom, c.scale) };
                trayhost::click(&key, b, px, bb, s);
                menu.close();
            }
            Action::DragOver(key, mx, my) => {
                let rows_before = { let c = self.0.borrow(); rows(c.pinned.len()) + rows(c.others.len()) };
                self.drag_over(&key, mx, my);
                let c = self.0.borrow();
                if rows(c.pinned.len()) + rows(c.others.len()) != rows_before { menu.relayout_smooth(); }
                ui.redraw();
            }
            Action::Drop(key, hx, hy) => {
                let mut c = self.0.borrow_mut();
                c.drag = None;
                c.lift = (false, Instant::now());
                let Some((pinned, i)) = c.find(&key) else { return };
                let l = c.layout();
                let (sx, sy) = c.slot(&l, pinned, i);
                // Let go: the tile glides into its place.
                c.glides.insert(key.clone(), ((hx - sx, hy - sy), Instant::now()));
                drop(c);
                ui.redraw();
                trayhost::place(&key, pinned, i);
            }
        }
    }

    /// The held tile is over (mx, my) (content coordinates): move it in the groups (DragOver).
    fn drag_over(&mut self, key: &str, mx: f32, my: f32) {
        let mut c = self.0.borrow_mut();
        let l = c.layout();
        let Some((from_pinned, cur)) = c.find(key) else { return };
        // Which group: above the top of "Only here" means the bar's group.
        let to_pinned = my - l.g2 < -6.0;
        // Where in it: count the tiles before the mouse, reading order (rows, then left to right).
        let list = if to_pinned { &c.pinned } else { &c.others };
        let mut index = 0;
        let mut n = 0;
        for s in list.iter() {
            if s.key == key { n += 1; continue; }
            let (px, py) = c.slot(&l, to_pinned, n);
            n += 1;
            let (px, py) = (px + TILE_W / 2.0, py + TILE_H / 2.0);
            if py < my - TILE_H / 2.0 || ((py - my).abs() <= TILE_H / 2.0 && px < mx) { index += 1; }
        }
        if from_pinned == to_pinned && cur == index { return; }
        // Everything but the held tile slides from where it's shown to its new place.
        let before: Vec<(String, (f32, f32))> = c.all_keys().into_iter().filter(|(k, ..)| k != key).map(|(k, p, i)| {
            let (sx, sy) = c.slot(&l, p, i);
            let (o, _) = c.glide_offset(&k);
            (k, (sx + o.0, sy + o.1))
        }).collect();
        let item = if from_pinned { c.pinned.remove(cur) } else { c.others.remove(cur) };
        let to = if to_pinned { &mut c.pinned } else { &mut c.others };
        let at = index.min(to.len());
        to.insert(at, item);
        let l = c.layout();
        let now = Instant::now();
        for (k, (bx, by)) in before {
            let Some((p, i)) = c.find(&k) else { continue };
            let (sx, sy) = c.slot(&l, p, i);
            let (dx, dy) = (bx - sx, by - sy);
            if dx.abs() < 0.5 && dy.abs() < 0.5 { continue; }
            c.glides.insert(k, ((dx, dy), now));
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_tile(c: &Canvas, x: f32, y: f32, icon: Option<&crate::gfx::Icon>, name: &Text, hover: bool, held: bool, lift: f32, pin_visible: bool, pinned: bool, t: &crate::theme::Theme) {
    let fg = t.fg;
    let body = || {
        // The box (hover), the plate with the icon, the name under it.
        if hover { c.fill_round(x + 2.0, y + 2.0, TILE_W - 4.0, TILE_H - 4.0, 9.0, fg.alpha(0.12)); }
        let col_h = 36.0 + 5.0 + name.height;
        let top = (y + 2.0 + (TILE_H - 4.0 - col_h) / 2.0).round();
        let px = x + (TILE_W - 36.0) / 2.0;
        c.fill_round(px, top, 36.0, 36.0, 9.0, fg.alpha(0.08));
        if let Some(i) = icon { c.bitmap_hq(i, px + 8.0, top + 8.0, 20.0, 20.0); }
        c.text(name, (x + (TILE_W - name.width) / 2.0).round(), top + 41.0, fg);
    };
    let (cx, cy) = (x + TILE_W / 2.0, y + TILE_H / 2.0);
    let draw = || {
        if (lift - 1.0).abs() > 0.001 { c.offset(cx * (1.0 - lift), cy * (1.0 - lift), lift, body); } else { body(); }
        if pin_visible {
            let (px, py) = (x + TILE_W - 6.0 - 20.0, y + 1.0);
            c.fill_round(px, py, 20.0, 20.0, 10.0, if pinned { t.accent } else { fg.alpha(0.18) });
            c.line_icon(icons::PIN, px + 5.0, py + 5.0, 10.0, 2.4, if pinned { Rgba(255, 255, 255, 255) } else { fg });
        }
    };
    if held { c.layer(None, 0.92, draw); } else { draw(); }
}

/// The note under the separator (11, wrapped, 15 apart).
struct Foot;

const FOOT_LINE: f32 = 15.0;

fn foot_text(t: &Text) -> f32 {
    // SAFETY: `t.layout` is a live DirectWrite layout owned by `t` for the length of this borrow; `m` is a local the
    // metrics are written into.
    unsafe {
        let _ = t.layout.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, FOOT_LINE, FOOT_LINE * 0.8);
        let mut m = Default::default();
        let _ = t.layout.GetMetrics(&mut m);
        m.lineCount as f32 * FOOT_LINE
    }
}

impl Content for Foot {
    fn height(&mut self, w: f32) -> f32 {
        let t = crate::ui::gfx().text_with(FOOT, &TextStyle { size: 11.0, max_w: Some(w - 16.0), wrap: true, ellipsis: false, ..Default::default() });
        2.0 + foot_text(&t) + 4.0
    }

    fn ui(&mut self, ui: &mut Ui, x: f32, y: f32, w: f32, _h: f32, _menu: &MenuHandle) {
        let t = ui.text(FOOT, &TextStyle { size: 11.0, max_w: Some(w - 16.0), wrap: true, ellipsis: false, ..Default::default() });
        foot_text(&t);
        let th = crate::ui::theme();
        ui.c.text_on(&t, x + 8.0, y + 2.0, th.sub, th.card_bg);
    }
}
