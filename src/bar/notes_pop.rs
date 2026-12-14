//! New notifications in the top-right corner: cards slide in under the bar, newest on top, three at most. Each
//! stays the time Settings gives it (longer while the pointer is on them), then goes back under the bell. Click
//! one to open its app; the X clears it.

use std::cell::RefCell;
use std::time::{Duration, Instant};

use super::notes::{self, look};
use crate::gfx::{ink, Weight};
use crate::ui::menu::{card_shadow, ShadowCache};
use crate::ui::{BlurShape, Ease, Opts, Panel, Ui, View};

const W: f32 = 360.0;
const H: f32 = 92.0;
const STEP: f32 = 100.0;
/// Room around the cards for their shadow.
const M: f32 = 24.0;
const MAX: usize = 3;
const R: f32 = 14.0;
const LEAVE_MS: u64 = 260;

#[derive(PartialEq)]
enum Gone { Expired, Cleared }

struct Pop { id: u32, until: Instant, leaving: Option<(Instant, Gone)> }

#[derive(Default)]
struct St { pops: Vec<Pop>, panel: Option<Panel>, held: bool, timer: usize, shadow: ShadowCache }

thread_local! { static P: RefCell<St> = RefCell::new(St::default()); }

fn seconds() -> u64 { crate::ui::settings().notification_seconds.clamp(2, 120) as u64 }

/// These came in (newest first): show them.
pub fn arrived(ids: &[u32]) {
    let Some((right, top, scale)) = super::corner_anchor() else { return };
    let until = Instant::now() + Duration::from_secs(seconds());
    let mut fresh = Vec::new();
    P.with(|p| {
        let mut p = p.borrow_mut();
        for id in ids.iter().rev() {
            if p.pops.iter().any(|x| x.id == *id) { continue; }
            p.pops.insert(0, Pop { id: *id, until, leaving: None });
            fresh.push(*id);
        }
        // Three at most: the oldest past that goes under the bell.
        let mut live = 0;
        for x in p.pops.iter_mut() {
            if x.leaving.is_some() { continue; }
            live += 1;
            if live > MAX { x.leaving = Some((Instant::now(), Gone::Expired)); }
        }
    });
    for id in fresh { notes::set_popping(id, true); }
    ensure_open(right, top, scale);
    tick();
}

/// The list changed: cards whose notification went away (cleared elsewhere) go too.
pub fn sync() {
    let any = P.with(|p| {
        let mut p = p.borrow_mut();
        let mut any = false;
        for x in p.pops.iter_mut() {
            if x.leaving.is_none() && notes::get(x.id).is_none() { x.leaving = Some((Instant::now(), Gone::Cleared)); any = true; }
        }
        any
    });
    if any { invalidate(); tick(); }
}

/// Hand everything on screen to the bell (the style changed, or the feature went off).
pub fn clear_all() {
    let ids: Vec<u32> = P.with(|p| { let mut p = p.borrow_mut(); let v = p.pops.drain(..).map(|x| x.id).collect(); v });
    let panel = P.with(|p| p.borrow_mut().panel.take());
    if let Some(pn) = panel { pn.close(); }
    for id in ids { notes::set_popping(id, false); }
}

fn ensure_open(right: i32, top: i32, scale: f32) {
    let open = P.with(|p| p.borrow().panel.as_ref().is_some_and(|x| x.is_open()));
    if open { invalidate(); return; }
    let (ww, wh) = (W + 2.0 * M, (MAX as f32 - 1.0) * STEP + H + 2.0 * M);
    let x = right - ((W + M) * scale).round() as i32;
    let y = top - (M * scale).round() as i32;
    let o = Opts { x, y, w: ww, h: wh, activate: false, dismiss: false, anchor: None, app_window: false, title: "BarDock notifications".into(), passive: false };
    let panel = Panel::open(PopView, o);
    P.with(|p| p.borrow_mut().panel = panel);
}

fn invalidate() {
    let panel = P.with(|p| p.borrow().panel.clone());
    if let Some(pn) = panel { pn.invalidate(); }
}

/// Every 200 ms while cards show: send off the ones whose time is up, drop the ones that have left.
fn tick() {
    let now = Instant::now();
    let mut done = Vec::new();
    let (any, changed) = P.with(|p| {
        let mut p = p.borrow_mut();
        let held = p.held;
        let mut changed = false;
        for x in p.pops.iter_mut() {
            if x.leaving.is_none() && now >= x.until {
                if held { x.until = now + Duration::from_millis(800); } else { x.leaving = Some((now, Gone::Expired)); changed = true; }
            }
        }
        p.pops.retain(|x| match &x.leaving {
            Some((t, g)) if now.duration_since(*t) >= Duration::from_millis(LEAVE_MS) => { done.push((x.id, *g == Gone::Expired)); false }
            _ => true,
        });
        crate::ui::cancel_after(p.timer);
        p.timer = 0;
        (!p.pops.is_empty(), changed || !done.is_empty())
    });
    for (id, _) in &done { notes::set_popping(*id, false); }
    if any {
        let t = crate::ui::after(200, tick);
        P.with(|p| p.borrow_mut().timer = t);
        if changed { invalidate(); }
    } else {
        let panel = P.with(|p| { let mut p = p.borrow_mut(); p.held = false; p.panel.take() });
        if let Some(pn) = panel { pn.close(); }
    }
}

enum Act { Open(u32), Clear(u32) }

struct PopView;

impl View for PopView {
    fn ui(&mut self, ui: &mut Ui) {
        let t = crate::ui::theme();
        let now = Instant::now();
        let mut acts = Vec::new();
        let mut blur = Vec::new();
        let mut region = Vec::new();
        let held = ui.mouse().is_some();
        let list: Vec<(u32, Option<(Instant, bool)>)> = P.with(|p| {
            let mut p = p.borrow_mut();
            p.held = held;
            p.pops.iter().map(|x| (x.id, x.leaving.as_ref().map(|(t, g)| (*t, *g == Gone::Expired)))).collect()
        });
        let mut shadow = P.with(|p| p.borrow_mut().shadow.take());
        let mut row = 0;
        for (id, leaving) in list {
            let Some(n) = notes::get(id).or_else(|| if leaving.is_some() { Some(gone_note(id)) } else { None }) else { continue };
            let y_to = M + row as f32 * STEP;
            if leaving.is_none() { row += 1; }
            let y = ui.smooth(("y", id), y_to, 16.0);
            let k_in = ui.tween(("in", id), 0.0, 1.0, 340, Ease::BackOut(1.1));
            let k_out = match leaving { Some((t0, _)) => (now.duration_since(t0).as_secs_f32() * 1000.0 / LEAVE_MS as f32).clamp(0.0, 1.0), None => 0.0 };
            if leaving.is_some() { ui.animate(); }
            let dx = (1.0 - k_in) * 380.0 + Ease::CubicIn.at(k_out) * 380.0;
            let op = k_in.clamp(0.0, 1.0) * (1.0 - k_out);
            let x = ui.snap(M + dx);
            if op <= 0.01 { continue; }
            blur.push(BlurShape { x, y, w: W, h: H, r_top: R, r_bottom: R, opacity: op });
            if leaving.is_none() { region.push([M, y, W, H]); }
            let c = ui.c;
            card_shadow(c, x, y, W, H, R, op, &mut shadow);
            let mut act = None;
            c.layer(None, op, || {
                c.fill_round(x + 1.0, y + 1.0, W - 2.0, H - 2.0, R - 0.5, t.card_bg);
                c.stroke_round(x, y, W, H, R + 0.5, 1.0, t.edge);
                let hit = ui.hit(("card", id), x, y, W, H);
                if hit.hovered { ui.c.fill_round(x + 1.0, y + 1.0, W - 2.0, H - 2.0, R - 0.5, t.fg.alpha(0.04)); }
                look::app_icon(ui.c, &n.app, &n.aumid, x + 12.0, y + 12.0, 36.0, 9.0);
                let tx = x + 60.0;
                let tw = W - 60.0 - 40.0;
                let sub = ink(t.sub, t.card_bg);
                let l1 = ui.text(&format!("{} · {}", n.app, notes::age(n.at)), &look::st(11.5, Weight::Normal, tw));
                let l2 = ui.text(&n.title, &look::st(13.5, Weight::Semibold, tw));
                let l3 = ui.text(&n.body.replace('\n', " "), &look::st(12.5, Weight::Normal, tw));
                let mut ty = y + 12.0;
                ui.c.text(&l1, tx, ui.snap(ty), sub);
                ty += l1.height + 2.0;
                ui.c.text(&l2, tx, ui.snap(ty), t.fg);
                ty += l2.height + 2.0;
                if !n.body.is_empty() { ui.c.text(&l3, tx, ui.snap(ty), sub); }
                if leaving.is_none() {
                    if look::close_button(ui, ("x", id), x + W - 10.0 - 24.0, y + 10.0, t.card_bg) { act = Some(Act::Clear(id)); }
                    else if hit.clicked { act = Some(Act::Open(id)); }
                }
            });
            if let Some(a) = act { acts.push(a); }
        }
        P.with(|p| p.borrow_mut().shadow = shadow);
        ui.blur(&blur);
        ui.region(&region);
        if !acts.is_empty() {
            crate::ui::later(move || {
                for a in acts {
                    let id = match a { Act::Open(id) | Act::Clear(id) => id };
                    P.with(|p| { if let Some(x) = p.borrow_mut().pops.iter_mut().find(|x| x.id == id) { x.leaving = Some((Instant::now(), Gone::Cleared)); } });
                    match a { Act::Open(id) => notes::open(id), Act::Clear(id) => notes::remove(&[id]) }
                }
                tick();
            });
        }
    }

    fn closed(&mut self) {}
}

/// A card that's leaving after its notification went away: drawn from what was last known.
fn gone_note(id: u32) -> notes::Note {
    LAST.with(|l| l.borrow().iter().find(|n| n.id == id).cloned()).unwrap_or(notes::Note { id, app: String::new(), aumid: String::new(), title: String::new(), body: String::new(), at: 0 })
}

thread_local! { static LAST: RefCell<Vec<notes::Note>> = const { RefCell::new(Vec::new()) }; }

/// Remember what the cards show, so one can still slide away after its notification is gone.
pub fn remember() {
    let ids: Vec<u32> = P.with(|p| p.borrow().pops.iter().map(|x| x.id).collect());
    if ids.is_empty() { LAST.with(|l| l.borrow_mut().clear()); return; }
    let mut keep: Vec<notes::Note> = LAST.with(|l| l.borrow().iter().filter(|n| ids.contains(&n.id)).cloned().collect());
    for id in ids { if !keep.iter().any(|n| n.id == id) { if let Some(n) = notes::get(id) { keep.push(n); } } }
    LAST.with(|l| *l.borrow_mut() = keep);
}
