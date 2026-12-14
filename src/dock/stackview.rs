//! A stack's Grid and List views (StackView.cs), drawn as custom content in the menus' glass card.
//! Grid: a panel of big icons with the whole folder; click a folder to go into it, the arrow brings you back.
//! List: a menu with small icons, names and dates; point at a folder and its contents open beside it.
//! Click a file to open it, drag it out to put it somewhere else, right-click it for its menu.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::{Instant, SystemTime};

use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap;
use windows::Win32::Graphics::Gdi::*;

use super::files::{self, Entry};
use crate::gfx::{Icon, Rgba, TextStyle, Weight};
use crate::theme::Theme;
use crate::ui::menu::{icons, At, Content, Menu, MenuHandle};
use crate::ui::{self, Ui};
use crate::win::{GetMonitorInfoW, MonitorFromPoint};

const MAX_ITEMS: usize = 400;
/// Icons kept loaded after a panel closes: what it shows when it opens again.
const KEEP_ICONS: usize = 40;
const TILE_W: f32 = 86.0;
const TILE_H: f32 = 96.0;
const GRID_COLS: usize = 5;
const ROW_H: f32 = 28.0;
const LIST_W: f32 = 300.0;
const GRID_W: f32 = GRID_COLS as f32 * TILE_W + 24.0;
const CHEVRON: &str = "M9 18L15 12L9 6";
const BACK: &str = "M15 18L9 12L15 6";
/// The menu's room around its card (menu.rs MARGIN): content x is this far right of the card's left in the panel.
const CARD_MARGIN: f32 = 24.0;

struct State {
    grid: bool,
    sort: String,
    folder: String,
    back: Vec<String>,
    items: Vec<Entry>,
    total: usize,
    max_body: f32,
    scale: f32,
    /// The window files are dragged from.
    hwnd: isize,
    /// The card at the bottom of the chain (closing it closes everything).
    root: Option<MenuHandle>,
    /// List: the folder open beside this one (its path and card), and the row the mouse rests on (since when).
    sub: Option<(String, MenuHandle)>,
    resting: Option<(usize, Instant)>,
    icons: HashMap<(String, i32), Option<Rc<Icon>>>,
    /// Icons asked for from the icon thread (each once: it tells the card when one is there), and whether the card
    /// is already due to be drawn again for the ones that arrived.
    asked: HashSet<(String, i32)>,
    redraw_due: Rc<Cell<bool>>,
    /// Icons scaled once to the size they're drawn at, for the device that made them: scrolling copies these
    /// instead of handing every icon in view to the GPU and resampling it again each frame.
    scaled: HashMap<(String, i32), ID2D1Bitmap>,
    scaled_for: Option<windows::core::IUnknown>,
    closed: bool,
    /// Itself (for a folder read that answers late), this card, and how many reads were started (only the last
    /// one's answer counts).
    me: std::rc::Weak<RefCell<State>>,
    card: Option<MenuHandle>,
    reads: u32,
}

#[derive(Clone)]
pub(super) struct StackView(Rc<RefCell<State>>);

impl StackView {
    pub(super) fn new(folder: &str, sort: &str, grid: bool, hwnd: HWND, scale: f32) -> StackView {
        StackView(Rc::new_cyclic(|me| RefCell::new(State {
            grid, sort: sort.into(), folder: folder.into(), back: Vec::new(), items: Vec::new(), total: 0, max_body: 0.0, scale,
            hwnd: hwnd.0 as isize, root: None, sub: None, resting: None, icons: HashMap::new(), asked: HashSet::new(), redraw_due: Rc::new(Cell::new(false)), scaled: HashMap::new(), scaled_for: None, closed: false,
            me: me.clone(), card: None, reads: 0,
        })))
    }

    fn menu(&self, quiet: bool) -> Menu {
        let grid = self.0.borrow().grid;
        let mut m = Menu::with_width(if grid { GRID_W } else { LIST_W });
        m.scale(self.0.borrow().scale);
        m.hosts_menus();
        if quiet { m.quiet(); }
        m.custom(self.clone());
        m
    }

    /// Open above a dock icon: centred on `anchor_x`, bottom at `edge_y` (screen pixels).
    pub(super) fn open_above(&self, anchor_x: i32, edge_y: i32) -> MenuHandle {
        let mon = monitor(anchor_x, edge_y);
        {
            let mut s = self.0.borrow_mut();
            // Room between the top bar and the dock, less the header and footer.
            let room = (edge_y - mon.top) as f32 / s.scale - 44.0 - 96.0;
            s.max_body = TILE_H.max((if s.grid { TILE_H * 3.5 } else { ROW_H * 14.5 }).min(room));
            build(&mut s);
        }
        let m = self.menu(false);
        let h = m.handle();
        { let mut s = self.0.borrow_mut(); s.root = Some(h.clone()); s.card = Some(h.clone()); }
        let me = self.0.clone();
        let h2 = m.open(anchor_x, edge_y, At::Above);
        h2.on_closed(move || {
            let mut s = me.borrow_mut();
            s.closed = true;
            // A big folder scrolled through leaves hundreds of icons behind: keep the ones it opens with.
            let keep: HashSet<&str> = s.items.iter().take(KEEP_ICONS).map(|e| e.path.as_str()).collect();
            for (path, px) in s.icons.keys().filter(|k| !keep.contains(k.0.as_str())) { crate::icons::forget(path, *px); }
            s.icons.clear();
            s.asked.clear();
            s.scaled.clear();
            s.scaled_for = None;
        });
        h
    }

    /// List: a folder's contents beside the row that holds it, over `parent`.
    fn open_beside(&self, parent: &MenuHandle, row_top_px: i32) -> MenuHandle {
        let card = parent.card_px();
        let y = row_top_px - p(6.0, self.0.borrow().scale);
        let mon = monitor(card.right, y);
        let scale = self.0.borrow().scale;
        {
            let mut s = self.0.borrow_mut();
            let room = (mon.bottom - y) as f32 / scale - 70.0;
            s.max_body = (ROW_H * 6.0).max((ROW_H * 14.5).min(room));
            build(&mut s);
        }
        let m = self.menu(true);
        let h = m.handle();
        self.0.borrow_mut().card = Some(h.clone());
        let me = self.0.clone();
        let (gap, w) = (p(3.0, scale), p(LIST_W, scale));
        let opened = if card.right + gap + w <= mon.right - p(8.0, scale) { m.open_over(parent, card.right + gap + p(24.0, scale), y, At::Below) }
            else { m.open_over(parent, card.left - gap, y, At::BelowRight) };
        opened.on_closed(move || me.borrow_mut().closed = true);
        h
    }
}

fn p(v: f32, scale: f32) -> i32 { (v * scale).round() as i32 }

fn monitor(x: i32, y: i32) -> RECT {
    let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    let _ = GetMonitorInfoW(MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST), &mut mi);
    mi.rcMonitor
}

/// Read the folder: at once when it answers quickly, else the card opens empty and fills in when the read is done
/// (a network folder, a disk waking up), so the dock doesn't wait on it.
fn build(s: &mut State) {
    s.reads += 1;
    let (read_no, me, folder, sort) = (s.reads, s.me.clone(), s.folder.clone(), s.sort.clone());
    let read = move || {
        let t = Instant::now();
        let r = files::folder_items(&folder, &sort, MAX_ITEMS);
        if t.elapsed().as_millis() > 300 { crate::log(&format!("stack: reading the folder took {} ms", t.elapsed().as_millis())); }
        r
    };
    let late = move |(items, total): (Vec<Entry>, usize)| {
        let Some(rc) = me.upgrade() else { return };
        let card = {
            let mut s = rc.borrow_mut();
            if s.closed || s.reads != read_no { return; }
            s.items = items;
            s.total = total;
            s.resting = None;
            s.card.clone()
        };
        if let Some(c) = card { c.relayout(); }
    };
    let (items, total) = crate::sys::work::run_brief(150, read, late).unwrap_or_default();
    s.items = items;
    s.total = total;
    s.resting = None;
}

fn style(size: f32, weight: Weight) -> TextStyle { TextStyle { size, weight, ..Default::default() } }

/// "HH:mm" today, "Yesterday", "d MMM" this year, else "d MMM yyyy".
fn when(t: SystemTime) -> String {
    let full = files::short_date(t); // "d MMM, HH:mm"
    let today = files::short_date(SystemTime::now());
    let yesterday = files::short_date(SystemTime::now() - std::time::Duration::from_secs(86_400));
    let day = |s: &str| s.split(',').next().unwrap_or("").to_string();
    if day(&full) == day(&today) { return full.split(", ").nth(1).unwrap_or("").to_string(); }
    if day(&full) == day(&yesterday) { return "Yesterday".into(); }
    let year = |t: SystemTime| files::year(t);
    if year(t) == year(SystemTime::now()) { day(&full) } else { format!("{} {}", day(&full), year(t)) }
}

impl Content for StackView {
    fn height(&mut self, _w: f32) -> f32 {
        let s = self.0.borrow();
        34.0 + 1.0 + body_height(&s).min(s.max_body) + 1.0 + 32.0
    }

    fn ui(&mut self, ui: &mut Ui, x: f32, y: f32, w: f32, _h: f32, menu: &MenuHandle) {
        let t = ui::theme();
        let me = self.clone();
        let mut s = self.0.borrow_mut();
        let (fg, dim, card) = (t.fg, t.sub, t.card_bg);
        let hover_bg = Theme::with_alpha(t.fg, 0.10);
        let open_bg = Theme::with_alpha(t.accent, 0.45);
        let over = |bg: Rgba| crate::ui::ctx::lerp(card, Rgba(bg.0, bg.1, bg.2, 255), bg.3 as f32 / 255.0);
        let mut later: Option<Box<dyn FnOnce()>> = None;

        // Header: (back) name … count
        let (hx, hy, hw) = (x + 6.0, y + 1.0, w - 14.0);
        let mut left = hx + 4.0;
        if s.grid && !s.back.is_empty() {
            let hb = ui.hit("sv-back", hx, hy + 2.0, 26.0, 26.0);
            ui.tip(&hb, "Back");
            if hb.hovered { ui.c.fill_round(hx, hy + 2.0, 26.0, 26.0, 7.0, hover_bg); }
            ui.icon(BACK, hx + 6.0, hy + 9.0, 14.0, 2.0, fg);
            if hb.clicked { if let Some(f) = s.back.pop() { s.folder = f; build(&mut s); later = Some(Box::new({ let m = menu.clone(); move || m.relayout() })); } }
            left = hx + 26.0 + 8.0;
        }
        let count = if s.total == 1 { "1 item".to_string() } else { format!("{} items", s.total) };
        let ct = ui.text(&count, &style(11.5, Weight::Normal));
        ui.c.text_on(&ct, ui.snap(hx + hw - ct.width), ui.snap(hy + (30.0 - ct.height) / 2.0), dim, card);
        let mut ts = style(13.0, Weight::Semibold);
        ts.max_w = Some((hx + hw - ct.width - 10.0 - left).max(0.0));
        let tt = ui.text(&files::folder_name(&s.folder), &ts);
        ui.c.text_on(&tt, left, ui.snap(hy + (30.0 - tt.height) / 2.0), fg, card);
        let line_y = y + 34.0;
        ui.c.fill_rect(x + 4.0, line_y, w - 8.0, 1.0, t.line);

        // The files, scrolled.
        let (by, content_h) = (line_y + 1.0, body_height(&s));
        let bh = content_h.min(s.max_body);
        let off = ui.scroll("sv-body", x, by, w, bh, content_h);
        let scrolls = content_h > bh + 1.0;
        let iw = if scrolls { w - 9.0 } else { w };
        let c = ui.c;
        let mut picked: Option<usize> = None;
        let mut menu_for: Option<(usize, f32, f32)> = None;
        let mut drag: Option<usize> = None;
        let mut rest_on: Option<usize> = None;
        let n = s.items.len();
        let sub_path = s.sub.as_ref().map(|x| x.0.clone());
        let owner = c.owner();
        if s.scaled_for != owner { s.scaled.clear(); s.scaled_for = owner; }
        c.clip(x, by, w, bh, || {
            if n == 0 {
                let et = ui.text("This folder is empty", &style(12.0, Weight::Normal));
                c.text_on(&et, x + 10.0, by + 14.0 - off, dim, card);
                return;
            }
            for i in 0..n {
                let (ix, iy, iw2, ih) = if s.grid {
                    let (col, row) = (i % GRID_COLS, i / GRID_COLS);
                    (x + col as f32 * TILE_W + 2.0, by + row as f32 * TILE_H + 2.0 - off, TILE_W - 4.0, TILE_H - 4.0)
                } else { (x, by + i as f32 * ROW_H - off, iw, ROW_H) };
                if iy + ih < by || iy > by + bh { continue; }
                let e = s.items[i].clone();
                let hit = ui.hit(("sv", i), ix, iy, iw2, ih);
                let visible = |py: f32| py >= by - 1.0 && py <= by + bh + 1.0;
                let is_sub = !s.grid && sub_path.as_deref() == Some(e.path.as_str());
                let bg = if is_sub { Some(open_bg) } else if hit.hovered { Some(hover_bg) } else { None };
                if let Some(b) = bg { c.fill_round(ix, iy, iw2, ih, if s.grid { 8.0 } else { 6.0 }, b); }
                let under = bg.map(over).unwrap_or(card);
                let px = if s.grid { 96 } else { 32 };
                // At once when it's been loaded before, else when the icon thread has it. Each icon is asked for once,
                // and the card is drawn again once for all that arrived in a moment: asking on every pass, with a
                // redraw per answer, doubled the redraws with every icon until a big folder used up all memory.
                let key = (e.path.clone(), px);
                let icon = match s.icons.get(&key) {
                    Some(i) => i.clone(),
                    None if s.asked.contains(&key) && !crate::icons::is_cached(&e.path, px) => None,
                    None => {
                        s.asked.insert(key.clone());
                        let (m, due) = (menu.clone(), s.redraw_due.clone());
                        let i = super::iconload::icon(HWND(s.hwnd as _), &e.path, px, move || {
                            if !due.replace(true) { ui::after(30, move || { due.set(false); m.relayout(); }); }
                        });
                        if i.is_some() || crate::icons::is_cached(&e.path, px) { s.icons.insert(key.clone(), i.clone()); }
                        i
                    }
                };
                let (dx, dy, sz) = if s.grid { ((iw2 - 48.0) / 2.0, 8.0, 48.0) } else { (8.0, 5.0, 18.0) };
                if let Some(ic) = &icon {
                    if !s.scaled.contains_key(&key) { if let Some(b) = c.prescaled(ic, sz, sz) { s.scaled.insert(key.clone(), b); } }
                    match s.scaled.get(&key) { Some(b) => c.blit(b, ix + dx, iy + dy), None => c.bitmap_hq(ic, ix + dx, iy + dy, sz, sz) }
                }
                if s.grid {
                    let mut ns = style(11.5, Weight::Normal);
                    ns.wrap = true; ns.align = 1; ns.max_w = Some(iw2 - 8.0);
                    let nt = ui.text(&e.name, &ns);
                    // Two lines at most (WPF's MaxHeight 28).
                    c.clip(ix, iy + 62.0, iw2, 28.0, || c.text_on(&nt, ix + 4.0, iy + 62.0, fg, under));
                } else {
                    let dt = ui.text(&when(e.modified), &style(11.5, Weight::Normal));
                    let right = ix + iw2 - 6.0 - 16.0;
                    c.text_on(&dt, right - dt.width, ui.snap(iy + (ROW_H - dt.height) / 2.0), dim, under);
                    let mut ns = style(13.0, Weight::Normal);
                    ns.max_w = Some((right - dt.width - 10.0 - (ix + 35.0)).max(0.0));
                    let nt = ui.text(&e.name, &ns);
                    c.text_on(&nt, ix + 35.0, ui.snap(iy + (ROW_H - nt.height) / 2.0), fg, under);
                    if e.is_dir { c.line_icon(CHEVRON, ix + iw2 - 6.0 - 11.0, iy + (ROW_H - 11.0) / 2.0, 11.0, 2.2, dim); }
                    if hit.hovered { rest_on = Some(i); }
                }
                if hit.clicked && visible(iy + ih / 2.0) { picked = Some(i); }
                if hit.right_clicked { menu_for = Some((i, ix + iw2, iy)); }
                if let (Some((mx, my)), Some((dx, dy))) = (ui.dragging(("sv", i)), ui.st.down_at) {
                    if (mx - dx).abs() >= 5.0 || (my - dy).abs() >= 5.0 { drag = Some(i); }
                }
            }
        });
        if scrolls {
            let vp = bh;
            let th = (vp * vp / content_h).max(24.0);
            let ty = by + 2.0 + off / (content_h - vp) * (vp - th - 4.0);
            ui.c.fill_round(x + w - 5.0, ty, 4.0, th, 2.0, Theme::with_alpha(t.fg, 0.35));
        }
        let line2 = by + bh;
        ui.c.fill_rect(x + 4.0, line2, w - 8.0, 1.0, t.line);

        // Footer: open the folder in File Explorer.
        let (fx, fy) = (x + 4.0, line2 + 1.0 + 2.0);
        let ot = ui.text("Open in File Explorer", &style(12.0, Weight::Normal));
        let bw = 8.0 + 13.0 + 6.0 + ot.width + 10.0;
        let fh = ui.hit("sv-open", fx, fy + 2.0, bw, 26.0);
        let fbg = if fh.hovered { c.fill_round(fx, fy + 2.0, bw, 26.0, 7.0, hover_bg); over(hover_bg) } else { card };
        c.line_icon(icons::FOLDER, fx + 8.0, fy + 2.0 + 6.5, 13.0, 1.7, fg);
        c.text_on(&ot, fx + 8.0 + 13.0 + 6.0, ui.snap(fy + 2.0 + (26.0 - ot.height) / 2.0), fg, fbg);
        if s.total > s.items.len() {
            let mt = ui.text(&format!("First {} shown", s.items.len()), &style(11.5, Weight::Normal));
            c.text_on(&mt, x + w - 8.0 - mt.width, ui.snap(fy + (30.0 - mt.height) / 2.0), dim, card);
        }
        let root = s.root.clone().unwrap_or_else(|| menu.clone());
        if fh.clicked {
            let f = s.folder.clone();
            let r = root.clone();
            later = Some(Box::new(move || { files::launch(&f, None); r.close(); }));
        }

        // List: the mouse rested on a row 140 ms. A folder opens beside the list; anything else closes what's open.
        if !s.grid {
            match (rest_on, s.resting) {
                (Some(i), Some((j, _))) if i == j => {}
                (Some(i), _) => s.resting = Some((i, Instant::now())),
                (None, _) => s.resting = None,
            }
            if let Some((i, since)) = s.resting {
                if since.elapsed().as_millis() < 140 { ui.animate(); }
                else {
                    s.resting = Some((i, Instant::now() + std::time::Duration::from_secs(3600 * 24)));
                    let e = &s.items[i];
                    if e.is_dir {
                        if s.sub.as_ref().map(|x| x.0 != e.path).unwrap_or(true) {
                            let row_top = by + i as f32 * ROW_H - off;
                            let card_px = menu.card_px();
                            let top_px = card_px.top + ((row_top - CARD_MARGIN) * s.scale).round() as i32;
                            let (path, sort, hwnd, scale, root2) = (e.path.clone(), s.sort.clone(), s.hwnd, s.scale, root.clone());
                            let (m2, me2) = (menu.clone(), me.clone());
                            later = Some(Box::new(move || me2.open_sub(&m2, &path, &sort, hwnd, scale, top_px, root2)));
                        }
                    } else if let Some((_, h)) = s.sub.take() { h.close(); }
                }
            }
        }

        if let Some(i) = picked {
            let e = s.items[i].clone();
            if e.is_dir && s.grid {
                let old = std::mem::replace(&mut s.folder, e.path.clone());
                s.back.push(old);
                build(&mut s);
                let m = menu.clone();
                later = Some(Box::new(move || m.relayout()));
            } else {
                let r = root.clone();
                later = Some(Box::new(move || { files::launch(&e.path, None); r.close(); }));
            }
        }
        if let Some((i, rx, ry)) = menu_for {
            let e = s.items[i].clone();
            let cp = menu.card_px();
            let ax = cp.left + ((rx - CARD_MARGIN) * s.scale).round() as i32 + p(4.0 + 24.0, s.scale);
            let ay = cp.top + ((ry - CARD_MARGIN) * s.scale).round() as i32;
            let (m, r, me2) = (menu.clone(), root.clone(), me.clone());
            if let Some((_, h)) = s.sub.take() { h.close(); }
            later = Some(Box::new(move || file_menu(&e, &m, &r, &me2, ax, ay)));
        }
        if let Some(i) = drag {
            let path = s.items[i].path.clone();
            let (hwnd, r) = (s.hwnd, root.clone());
            later = Some(Box::new(move || { if files::drag(HWND(hwnd as _), &path) { r.close(); } }));
        }
        drop(s);
        if let Some(f) = later { ui::later(f); }
    }
}

fn body_height(s: &State) -> f32 {
    if s.items.is_empty() { return 14.0 + 16.0 + 14.0; }
    // StackView.cs gives the body a margin, but its scroller replaces it with its own (none, or room for the thumb).
    if s.grid { ((s.items.len() + GRID_COLS - 1) / GRID_COLS) as f32 * TILE_H } else { s.items.len() as f32 * ROW_H }
}

impl StackView {
    fn open_sub(&self, parent: &MenuHandle, path: &str, sort: &str, hwnd: isize, scale: f32, row_top_px: i32, root: MenuHandle) {
        if self.0.borrow().closed { return; }
        if let Some((_, h)) = self.0.borrow_mut().sub.take() { h.close(); }
        let sub = StackView::new(path, sort, false, HWND(hwnd as _), scale);
        sub.0.borrow_mut().root = Some(root);
        let h = sub.open_beside(parent, row_top_px);
        let me = self.0.clone();
        let p2 = path.to_string();
        h.on_closed(move || { let mut s = me.borrow_mut(); if s.sub.as_ref().map(|x| x.0 == p2).unwrap_or(false) { s.sub = None; } });
        self.0.borrow_mut().sub = Some((path.to_string(), h));
    }
}

/// The right-click menu for a file, beside it, on top of the stack.
fn file_menu(e: &Entry, parent: &MenuHandle, root: &MenuHandle, view: &StackView, ax: i32, ay: i32) {
    let path = e.path.clone();
    let is_dir = e.is_dir;
    let scale = view.0.borrow().scale;
    let mut m = Menu::new();
    m.scale(scale);
    let size = if is_dir { "Folder".to_string() } else { files::format_size(e.size as i64) };
    let note = format!("{size} \u{b7} {}", files::short_date(e.modified));
    match crate::icons::cached(&ui::gfx(), &path, 64) { Some(i) => m.header_icon(i, &e.name, &note), None => m.header_tile(None, Some(icons::FOLDER), &e.name, &note, None) }
    m.separator();
    let (p1, r1) = (path.clone(), root.clone());
    m.item("Open", Some(icons::OPEN), move || { files::launch(&p1, None); r1.close(); });
    if !is_dir { let (p1, r1) = (path.clone(), root.clone()); m.item("Open with\u{2026}", Some(icons::OPEN), move || { files::open_with(&p1); r1.close(); }); }
    let (p1, r1) = (path.clone(), root.clone());
    m.item("Show in File Explorer", Some(icons::FOLDER), move || { files::show_in_explorer(&p1); r1.close(); });
    m.separator();
    let p1 = path.clone();
    m.item("Copy", Some(icons::COPY), move || files::copy(&p1)).note("Paste it in a folder or an app");
    let p1 = path.clone();
    m.item("Copy as path", Some(icons::COPY), move || files::copy_path(&p1));
    m.separator();
    let (p1, v, pm) = (path.clone(), view.clone(), parent.clone());
    m.item("Move to Recycle Bin", Some(icons::TRASH), move || {
        files::recycle(vec![p1], move || {
            let mut s = v.0.borrow_mut();
            if !s.closed { build(&mut s); drop(s); pm.relayout(); }
        });
    }).danger();
    m.open_over(parent, ax, ay, At::Below);
}
