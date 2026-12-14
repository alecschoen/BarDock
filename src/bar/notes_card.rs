//! The notifications panel, from the bell: what apps sent, grouped by app (several from one app stack into one
//! card; a click opens the stack). Click a notification to open its app; the X clears it, "Clear all" all.
//!
//! It's a menu (`ui::menu`, 372 wide) with the list as custom content, as the Background apps card is.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;
use std::time::{Duration, Instant};

use super::notes::{self, look, Note};
use crate::gfx::{ink, TextStyle, Weight};
use crate::ui::menu::{At, Content, Menu, MenuHandle};
use crate::ui::Ui;

const WIDTH: f32 = 372.0;
const PAD: f32 = 6.0;
const MAX_H: f32 = 600.0;
const BELL: &str = "M10.268 21A2 2 0 0 0 13.732 21M3.262 15.326A1 1 0 0 0 4 17L20 17A1 1 0 0 0 20.74 15.327C19.41 13.956 18 12.499 18 8A6 6 0 0 0 6 8C6 12.499 4.589 13.956 3.262 15.326";

thread_local! {
    static OPEN: RefCell<Option<(MenuHandle, Rc<RefCell<Card>>)>> = const { RefCell::new(None) };
    static CLOSED_AT: Cell<Option<Instant>> = const { Cell::new(None) };
}

struct Group { key: String, notes: Vec<Note> }

/// One thing in the list, laid out: where it starts and how tall it is.
enum Item {
    /// A group shown as one card (stacked if there's more than one).
    Shut { g: usize, h: f32, body_h: f32 },
    /// An open group's heading.
    Head { g: usize },
    /// One notification of an open group.
    One { g: usize, i: usize, h: f32, body_h: f32 },
}

struct Card {
    groups: Vec<Group>,
    open: HashSet<String>,
    items: Vec<(f32, Item)>,
    content_h: f32,
    laid_for: f32,
    scale: f32,
}

const HEAD_H: f32 = 34.0;
const EMPTY_H: f32 = 96.0;
/// Empty because BarDock can't read Windows' notifications: why, and a way to Windows' setting for it.
const PROBLEM_H: f32 = 150.0;
const GAP: f32 = 10.0;
const GAP_IN: f32 = 6.0;
const STACK: f32 = 12.0;
const GROUP_HEAD_H: f32 = 26.0;

pub fn is_open() -> bool { OPEN.with(|o| o.borrow().as_ref().is_some_and(|(h, _)| h.is_open())) }

pub fn close() { if let Some((h, _)) = OPEN.with(|o| o.borrow().clone()) { h.close(); } }

/// The bell: open the panel under the bar (its right edge at `right_px`), or close it. Returns the menu when it
/// opened.
pub fn toggle(right_px: i32, top_px: i32, scale: f32) -> Option<MenuHandle> {
    if is_open() { close(); return None; }
    if CLOSED_AT.with(|c| c.get()).is_some_and(|t| t.elapsed() < Duration::from_millis(300)) { return None; }
    let card = Rc::new(RefCell::new(Card { groups: Vec::new(), open: HashSet::new(), items: Vec::new(), content_h: 0.0, laid_for: 0.0, scale }));
    card.borrow_mut().fill();
    let mut m = Menu::with_width(WIDTH);
    m.scale(scale);
    m.custom(Body(card.clone()));
    let h = m.open(right_px, top_px, At::BelowRight);
    let me = h.clone();
    h.on_closed(move || {
        CLOSED_AT.with(|c| c.set(Some(Instant::now())));
        OPEN.with(|o| { let mut o = o.borrow_mut(); if o.as_ref().is_some_and(|(x, _)| *x == me) { *o = None; } });
    });
    OPEN.with(|o| *o.borrow_mut() = Some((h.clone(), card)));
    Some(h)
}

/// The list changed: show it.
pub fn changed() {
    let Some((h, card)) = OPEN.with(|o| o.borrow().clone()) else { return };
    if let Ok(mut c) = card.try_borrow_mut() { c.fill(); } else { return; }
    h.relayout();
}

fn text(s: &str, st: &TextStyle, scale: f32) -> crate::gfx::Text {
    let mut st = st.clone();
    st.ppd = scale;
    crate::ui::gfx().text_with(s, &st)
}

fn body_style(w: f32) -> TextStyle { TextStyle { size: 12.5, max_w: Some(w), wrap: true, ellipsis: true, ..Default::default() } }

/// At most two lines of the body (long ones are cut).
fn short(s: &str) -> String {
    let s = s.trim();
    if s.chars().count() <= 180 { s.to_string() } else { format!("{}…", s.chars().take(178).collect::<String>().trim_end()) }
}

impl Card {
    fn fill(&mut self) {
        let mut groups: Vec<Group> = Vec::new();
        for n in notes::list() {
            let key = if n.aumid.is_empty() { n.app.clone() } else { n.aumid.clone() };
            match groups.iter_mut().find(|g| g.key == key) { Some(g) => g.notes.push(n), None => groups.push(Group { key, notes: vec![n] }) }
        }
        self.open.retain(|k| groups.iter().any(|g| g.key == *k && g.notes.len() > 1));
        self.groups = groups;
        self.laid_for = 0.0;
    }

    fn line_h(&self, size: f32, weight: Weight) -> f32 { text("Ag", &TextStyle { size, weight, ..Default::default() }, self.scale).height }

    fn body_h(&self, s: &str, w: f32) -> f32 {
        if s.is_empty() { return 0.0; }
        let one = self.line_h(12.5, Weight::Normal);
        text(&short(s), &body_style(w), self.scale).height.min(one * 2.0 + 1.0)
    }

    /// Where everything goes, for an inner width `w`.
    fn layout(&mut self, w: f32) {
        if (self.laid_for - w).abs() < 0.01 { return; }
        self.laid_for = w;
        self.items.clear();
        let (l11, l13) = (self.line_h(11.5, Weight::Normal), self.line_h(13.0, Weight::Semibold));
        let mut y = 0.0;
        for (gi, g) in self.groups.iter().enumerate() {
            if gi > 0 { y += GAP; }
            if self.open.contains(&g.key) {
                self.items.push((y, Item::Head { g: gi }));
                y += GROUP_HEAD_H + GAP_IN;
                for (i, n) in g.notes.iter().enumerate() {
                    if i > 0 { y += GAP_IN; }
                    let bh = self.body_h(&n.body, w - 12.0 - 40.0);
                    let h = 10.0 + l13 + if bh > 0.0 { 2.0 + bh } else { 0.0 } + 10.0;
                    self.items.push((y, Item::One { g: gi, i, h, body_h: bh }));
                    y += h;
                }
            } else {
                let n = &g.notes[0];
                let bh = self.body_h(&n.body, w - 24.0 - if g.notes.len() == 1 { 28.0 } else { 0.0 });
                let mut h = 10.0 + 18.0 + 3.0 + l13 + if bh > 0.0 { 3.0 + bh } else { 0.0 } + 10.0;
                if g.notes.len() > 1 { h += 2.0 + l11; }
                self.items.push((y, Item::Shut { g: gi, h, body_h: bh }));
                y += h;
                if g.notes.len() > 1 { y += STACK; }
            }
        }
        self.content_h = y;
    }

    fn height(&mut self, w: f32) -> f32 {
        let w = w - 2.0 * PAD;
        self.layout(w);
        if self.groups.is_empty() { return HEAD_H + if super::notes::problem().is_some() { PROBLEM_H } else { EMPTY_H }; }
        HEAD_H + self.content_h.min(MAX_H) + 6.0
    }
}

enum Act { Open(u32), Clear(Vec<u32>), ClearAll, Expand(String), Collapse(String) }

struct Body(Rc<RefCell<Card>>);

impl Content for Body {
    fn height(&mut self, w: f32) -> f32 { self.0.borrow_mut().height(w) }

    fn ui(&mut self, ui: &mut Ui, x: f32, y: f32, w: f32, h: f32, menu: &MenuHandle) {
        let t = crate::ui::theme();
        let bg = t.card_bg;
        let sub = ink(t.sub, bg);
        let mut acts = Vec::new();
        let (x, w) = (x + PAD, w - 2.0 * PAD);
        let mut card = self.0.borrow_mut();
        card.layout(w);

        // The heading.
        let head = ui.text("Notifications", &TextStyle { size: 15.0, weight: Weight::Bold, ..Default::default() });
        ui.c.text(&head, x + 4.0, ui.snap(y + 6.0 + (24.0 - head.height) / 2.0), t.fg);
        if !card.groups.is_empty() && look::text_button(ui, "clear-all", "Clear all", x + w - 2.0, y + 6.0, bg).0 { acts.push(Act::ClearAll); }

        let top = y + HEAD_H;
        if let (true, Some(why)) = (card.groups.is_empty(), super::notes::problem()) {
            ui.c.line_icon(BELL, x + (w - 26.0) / 2.0, top + 12.0, 26.0, 1.5, sub);
            let e = ui.text(&why, &TextStyle { size: 13.0, max_w: Some(w - 40.0), wrap: true, ellipsis: false, align: 1, ..Default::default() });
            ui.c.text(&e, x + 20.0, top + 46.0, sub);
            let label = "Notification settings";
            let bw = ui.text(label, &TextStyle { size: 12.0, ..Default::default() }).width + 20.0;
            if look::text_button(ui, "settings", label, ui.snap(x + (w + bw) / 2.0), top + 54.0 + e.height, bg).0 {
                crate::sys::ctl::open_uri("ms-settings:privacy-notifications");
            }
        } else if card.groups.is_empty() {
            ui.c.line_icon(BELL, x + (w - 26.0) / 2.0, top + 18.0, 26.0, 1.5, sub);
            let e = ui.text("No new notifications", &TextStyle { size: 13.0, ..Default::default() });
            ui.c.text(&e, ui.snap(x + (w - e.width) / 2.0), top + 52.0, sub);
        } else {
            let view_h = h - HEAD_H - 6.0;
            let off = ui.scroll("list", x - PAD, top, w + 2.0 * PAD, view_h, card.content_h);
            let c = ui.c;
            let l13 = card.line_h(13.0, Weight::Semibold);
            let l11 = card.line_h(11.5, Weight::Normal);
            let tile = t.fg.alpha(0.07);
            c.clip(x - PAD, top, w + 2.0 * PAD, view_h, || {
                for (iy, item) in &card.items {
                    let iy = top + iy - off;
                    match item {
                        Item::Head { g } => {
                            let gr = &card.groups[*g];
                            let n = &gr.notes[0];
                            look::app_icon(ui.c, &n.app, &n.aumid, x + 4.0, iy + 4.0, 18.0, 5.0);
                            let at = ui.text(&n.app, &look::st(13.0, Weight::Semibold, w - 160.0));
                            ui.c.text(&at, x + 30.0, ui.snap(iy + (GROUP_HEAD_H - at.height) / 2.0), t.fg);
                            if look::close_button(ui, ("gx", gr.key.as_str()), x + w - 24.0, iy + 1.0, bg) { acts.push(Act::Clear(gr.notes.iter().map(|n| n.id).collect())); }
                            if look::text_button(ui, ("less", gr.key.as_str()), "Show less", x + w - 30.0, iy + 1.0, bg).0 { acts.push(Act::Collapse(gr.key.clone())); }
                        }
                        Item::One { g, i, h, body_h } => {
                            let n = &card.groups[*g].notes[*i];
                            let hit = ui.hit(("one", n.id), x, iy, w, *h);
                            ui.c.fill_round(x, iy, w, *h, 12.0, if hit.hovered { t.fg.alpha(0.11) } else { tile });
                            let tm = ui.text(&notes::age(n.at), &TextStyle { size: 11.0, ..Default::default() });
                            let tw = w - 12.0 - 40.0 - tm.width - 8.0;
                            let tt = ui.text(&n.title, &look::st(13.0, Weight::Semibold, tw));
                            ui.c.text(&tt, x + 12.0, ui.snap(iy + 10.0), t.fg);
                            ui.c.text(&tm, x + w - 40.0 - tm.width, ui.snap(iy + 10.0 + (l13 - tm.height) / 2.0), sub);
                            if *body_h > 0.0 {
                                let bt = ui.text(&short(&n.body), &body_style(w - 12.0 - 40.0));
                                let by = ui.snap(iy + 10.0 + l13 + 2.0);
                                ui.c.clip(x, by, w, *body_h, || ui.c.text(&bt, x + 12.0, by, sub));
                            }
                            if look::close_button(ui, ("x", n.id), x + w - 32.0, iy + 8.0, bg) { acts.push(Act::Clear(vec![n.id])); }
                            else if hit.clicked { acts.push(Act::Open(n.id)); }
                        }
                        Item::Shut { g, h, body_h } => {
                            let gr = &card.groups[*g];
                            let n = &gr.notes[0];
                            let many = gr.notes.len() > 1;
                            if many {
                                ui.c.fill_round(x + 16.0, iy + h - 8.0, w - 32.0, 20.0, 10.0, t.fg.alpha(0.04));
                                ui.c.fill_round(x + 8.0, iy + h - 14.0, w - 16.0, 20.0, 11.0, t.fg.alpha(0.06));
                            }
                            let hit = ui.hit(("shut", gr.key.as_str()), x, iy, w, *h + if many { STACK } else { 0.0 });
                            ui.c.fill_round(x, iy, w, *h, 12.0, bg);
                            ui.c.fill_round(x, iy, w, *h, 12.0, if hit.hovered { t.fg.alpha(0.11) } else { tile });
                            look::app_icon(ui.c, &n.app, &n.aumid, x + 12.0, iy + 10.0, 18.0, 5.0);
                            let tm = ui.text(&notes::age(n.at), &TextStyle { size: 11.0, ..Default::default() });
                            let right = x + w - 12.0 - if many { 0.0 } else { 28.0 };
                            ui.c.text(&tm, right - tm.width, ui.snap(iy + 10.0 + (18.0 - tm.height) / 2.0), sub);
                            let at = ui.text(&n.app, &look::st(11.5, Weight::Normal, right - tm.width - 8.0 - (x + 38.0)));
                            ui.c.text(&at, x + 38.0, ui.snap(iy + 10.0 + (18.0 - at.height) / 2.0), sub);
                            let mut ty = iy + 10.0 + 18.0 + 3.0;
                            let tt = ui.text(&n.title, &look::st(13.0, Weight::Semibold, right - (x + 12.0)));
                            ui.c.text(&tt, x + 12.0, ui.snap(ty), t.fg);
                            ty += l13;
                            if *body_h > 0.0 {
                                ty += 3.0;
                                let bt = ui.text(&short(&n.body), &body_style(right - (x + 12.0)));
                                let by = ui.snap(ty);
                                ui.c.clip(x, by, w, *body_h, || ui.c.text(&bt, x + 12.0, by, sub));
                                ty += body_h;
                            }
                            if many {
                                let more = format!("{} more from {}", gr.notes.len() - 1, n.app);
                                let mt = ui.text(&more, &look::st(11.5, Weight::Normal, w - 24.0));
                                ui.c.text(&mt, x + 12.0, ui.snap(ty + 2.0), t.accent);
                                let _ = l11;
                                if hit.clicked { acts.push(Act::Expand(gr.key.clone())); }
                            } else if look::close_button(ui, ("x", n.id), x + w - 32.0, iy + 8.0, bg) { acts.push(Act::Clear(vec![n.id])); }
                            else if hit.clicked { acts.push(Act::Open(n.id)); }
                        }
                    }
                }
            });
        }
        drop(card);
        if acts.is_empty() { return; }
        let card = self.0.clone();
        let menu = menu.clone();
        crate::ui::later(move || {
            for a in acts {
                match a {
                    Act::Open(id) => { notes::open(id); menu.close(); }
                    Act::Clear(ids) => notes::remove(&ids),
                    Act::ClearAll => notes::clear_all(),
                    Act::Expand(k) => { if let Ok(mut c) = card.try_borrow_mut() { c.open.insert(k); c.laid_for = 0.0; } menu.relayout(); }
                    Act::Collapse(k) => { if let Ok(mut c) = card.try_borrow_mut() { c.open.remove(&k); c.laid_for = 0.0; } menu.relayout(); }
                }
            }
        });
    }
}
