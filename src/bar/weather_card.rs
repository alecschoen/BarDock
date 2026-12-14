//! The weather card (WeatherCard.cs): drops from the temperature in the bar's right pill. The place, the
//! temperature now and today's high and low, the next six hours, and five days with their range drawn against the
//! week's. It's a GlassMenu (menu.rs) 300 wide with the card as its content, so it looks, opens, closes and goes away
//! on a click elsewhere exactly as the other cards do.
#![allow(dead_code)] // on_card_closed is for the bar

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime};

use crate::gfx::{ink, Family, Rgba, Text, TextStyle, Weight};
use crate::theme::Theme;
use crate::ui::menu::{At, Content, Menu, MenuHandle};
use crate::ui::Ui;

use super::weather::{self as svc, deg, describe, icon_for, WeatherNow};
use crate::win::ShellExecuteW;
use windows::core::h;

const WIDTH: f32 = 300.0;
const AMBER: Rgba = Rgba(0xF5, 0x9E, 0x0B, 255);

thread_local! {
    /// WeatherCard.Open_ and ClosedAt.
    static OPEN: RefCell<Option<MenuHandle>> = const { RefCell::new(None) };
    static CLOSED_AT: Cell<Option<Instant>> = const { Cell::new(None) };
    static CLOSED: RefCell<Vec<Rc<dyn Fn()>>> = const { RefCell::new(Vec::new()) };
}

/// The card is open (and not closing).
pub fn card_open() -> bool { OPEN.with(|o| o.borrow().is_some()) }

/// Called each time the card closes (it may still be shrinking away for a moment).
pub fn on_card_closed(f: impl Fn() + 'static) { CLOSED.with(|c| c.borrow_mut().push(Rc::new(f))); }

/// The pill was clicked (TopBar.ToggleCard): close the card if it's open; else open it under the bar, its right
/// edge at `right_px` and its top at `top_px` (screen pixels), laid out at `scale` (the bar's DPI scale). A card that
/// closed less than 300 ms ago isn't opened again: this click is what closed it.
pub fn toggle_card(right_px: i32, top_px: i32, scale: f32) {
    if let Some(h) = OPEN.with(|o| o.borrow().clone()) { h.close(); return; }
    if CLOSED_AT.with(|c| c.get()).map(|t| t.elapsed() < Duration::from_millis(300)).unwrap_or(false) { return; }
    show(right_px, top_px, scale);
}

/// What the card shows, taken when it opens and again on each new forecast (C#'s Fill).
struct Snap {
    has_place: bool,
    place: String,
    use24: bool,
    w: Option<Rc<WeatherNow>>,
    failing: bool,
}

fn fill() -> Snap {
    let s = crate::ui::settings();
    Snap {
        has_place: s.weather_lat.is_some() && s.weather_lon.is_some(),
        place: s.weather_place.clone(),
        use24: s.use_24_hour,
        w: svc::now(),
        failing: svc::failing(),
    }
}

fn show(right_px: i32, top_px: i32, scale: f32) {
    let snap = Rc::new(RefCell::new(fill()));
    let mut m = Menu::with_width(WIDTH);
    m.scale(scale);
    m.custom(Card { snap: snap.clone(), scale, texts: HashMap::new() });
    let h = m.open(right_px, top_px, At::BelowRight);
    // The forecast that came while it's open is shown at once (only this run's: a restarted service is another one).
    let run = svc::run_id();
    let hh = h.clone();
    let sub = svc::subscribe(move || {
        if svc::run_id() != run { return; }
        *snap.borrow_mut() = fill();
        hh.relayout();
    });
    let me = h.clone();
    h.on_closed(move || {
        svc::unsubscribe(sub);
        OPEN.with(|o| { let mut o = o.borrow_mut(); if o.as_ref() == Some(&me) { *o = None; } });
        CLOSED_AT.with(|c| c.set(Some(Instant::now())));
        let fs: Vec<_> = CLOSED.with(|c| c.borrow().clone());
        for f in fs { f(); }
    });
    if h.is_open() { OPEN.with(|o| *o.borrow_mut() = Some(h)); }

    // Coming back after a long sleep: fetch now rather than at the next half hour.
    if let Some(w) = svc::now() {
        if SystemTime::now().duration_since(w.fetched).map(|d| d > Duration::from_secs(45 * 60)).unwrap_or(false) { svc::refresh(); }
    }
}

// ───────────────────────── the card's content ─────────────────────────

struct Card {
    snap: Rc<RefCell<Snap>>,
    scale: f32,
    texts: HashMap<(String, u64), Text>,
}

enum Op {
    Text(Text, f32, f32, Rgba),
    Icon(&'static str, f32, f32, f32, f32, Rgba),
    Round(f32, f32, f32, f32, f32, Rgba),
    Rect(f32, f32, f32, f32, Rgba),
}

/// What `lay` made: the ops to draw, the height, the credit line to click and the parts that have a tooltip.
struct Laid { ops: Vec<Op>, h: f32, link: Option<[f32; 4]>, tips: Vec<([f32; 4], &'static str)> }

fn style(size: f32, weight: Weight, max_w: f32) -> TextStyle {
    TextStyle { size, weight, max_w: Some(max_w.max(0.0)), ..Default::default() }
}

impl Card {
    fn text(&mut self, s: &str, st: &TextStyle) -> Text {
        let mut st = st.clone();
        st.ppd = self.scale;
        let key = (s.to_string(), crate::ui::id(format!("{st:?}")));
        if let Some(t) = self.texts.get(&key) { return t.clone(); }
        let t = crate::ui::gfx().text_with(s, &st);
        if self.texts.len() > 200 { self.texts.clear(); }
        self.texts.insert(key, t.clone());
        t
    }

    /// Lay the card out at (x0, y0), `w` wide (the menu's inner width, 288): what to draw, the height, where the
    /// credit line (a link) is and what has a tooltip. WPF's layout, rounded to whole device pixels as UseLayoutRounding does.
    fn lay(&mut self, x0: f32, y0: f32, w: f32) -> Laid {
        let k = self.scale;
        let r = |v: f32| ((v * k) as f64).round_ties_even() as f32 / k;
        let t = crate::ui::theme();
        let fg = t.fg;
        let sub = ink(t.sub, t.card_bg);
        let snap = self.snap.clone();
        let snap = snap.borrow();
        let mut ops = Vec::new();
        let mut tips = Vec::new();
        let mut y = y0;

        let message = |me: &mut Card, ops: &mut Vec<Op>, text: &str| -> f32 {
            let st = TextStyle { size: 12.0, max_w: Some(w - 20.0), wrap: true, ellipsis: false, ..Default::default() };
            let tt = me.text(text, &st);
            let h = r(tt.height);
            ops.push(Op::Text(tt, x0 + 10.0, y0 + 8.0, sub));
            8.0 + h + 8.0
        };
        if !snap.has_place {
            let h = message(self, &mut ops, "Choose a place in Settings › Top bar");
            return Laid { ops, h, link: None, tips: Vec::new() };
        }
        let Some(wn) = snap.w.clone() else {
            let msg = if snap.failing { "Couldn’t get the forecast. BarDock will try again shortly." } else { "Getting the forecast…" };
            let h = message(self, &mut ops, msg);
            return Laid { ops, h, link: None, tips: Vec::new() };
        };

        // ── now ── (a DockPanel, margin 10,6,10,8: the big icon on the right, 8 from the text and 6 down)
        let inner = w - 20.0;
        let left_w = inner - (8.0 + 46.0);
        let (lx, ty) = (x0 + 10.0, y + 6.0);
        let place = if snap.place.trim().is_empty() { "Weather".to_string() } else { snap.place.clone() };
        let pt = self.text(&place, &style(11.0, Weight::Normal, left_w));
        let ph = r(pt.height);
        ops.push(Op::Text(pt, lx, ty, sub));
        // The temperature: 40 bold Segoe UI Variable Display, margin -1,-2,0,-2.
        let tt = self.text(&deg(wn.temp), &TextStyle { family: Family::Display, ..style(40.0, Weight::Bold, left_w + 1.0) });
        let th = r(tt.height);
        ops.push(Op::Text(tt, lx - 1.0, ty + ph - 2.0, fg));
        let line = format!("{} · H {}  L {}", describe(wn.code), deg(wn.today_hi), deg(wn.today_lo));
        let lt = self.text(&line, &style(12.0, Weight::Normal, left_w));
        let lh = r(lt.height);
        ops.push(Op::Text(lt, lx, ty + ph + (th - 4.0).max(0.0), fg));
        let left_h = ph + (th - 4.0).max(0.0) + lh;
        ops.push(Op::Icon(icon_for(wn.code, wn.is_day), x0 + w - 10.0 - 46.0, ty + 6.0, 46.0, 1.5, fg));
        y += 6.0 + left_h.max(6.0 + 46.0) + 8.0;

        // ── the next hours ── (a UniformGrid, margin 4,0,4,6; each column centred: hour, icon, temperature)
        if !wn.hours.is_empty() {
            let n = wn.hours.len();
            let (gx, gw) = (x0 + 4.0, w - 8.0);
            let cw = gw / n as f32;
            let mut col_h: f32 = 0.0;
            let mut cols = Vec::new();
            for hf in &wn.hours {
                let when = self.text(&hf.time.hour_label(snap.use24), &style(11.0, Weight::Normal, cw));
                let temp = self.text(&deg(hf.temp), &style(12.0, Weight::Semibold, cw));
                let (wh, tth) = (r(when.height), r(temp.height));
                col_h = col_h.max(wh + 4.0 + 16.0 + 4.0 + tth);
                cols.push((when, temp, wh, hf.code, hf.is_day));
            }
            for (i, (when, temp, wh, code, day)) in cols.into_iter().enumerate() {
                // WPF rounds each cell's edges, then the centred column's offset as a whole (ties to even), both
                // relative to the grid: 46, 46, 48, 46, 46 apart for six columns of 46.67, not 47, 46, 47, ...
                let cell_x = r(cw * i as f32);
                let cell_w = r(cw * (i + 1) as f32) - cell_x;
                let (ww, tw) = (r(when.width), r(temp.width));
                let sp_w = ww.max(16.0).max(tw);
                let sp_x = gx + r(cell_x + (cell_w - sp_w) / 2.0);
                ops.push(Op::Text(when, sp_x + r((sp_w - ww) / 2.0), y, sub));
                ops.push(Op::Icon(icon_for(code, day), sp_x + r((sp_w - 16.0) / 2.0), y + wh + 4.0, 16.0, 1.5, fg));
                ops.push(Op::Text(temp, sp_x + r((sp_w - tw) / 2.0), y + wh + 24.0, fg));
                tips.push(([sp_x, y, sp_w, col_h], describe(code)));
            }
            y += col_h + 6.0;
        }

        // ── the next days ── (a line, then rows 28 high: name 58, icon 24, low 38, the range, high 38)
        if !wn.days.is_empty() {
            ops.push(Op::Rect(x0 + 8.0, y + 4.0, w - 16.0, 1.0, t.line));
            y += 9.0;
            let min = wn.days.iter().map(|d| d.lo).fold(f64::INFINITY, f64::min);
            let max = wn.days.iter().map(|d| d.hi).fold(f64::NEG_INFINITY, f64::max);
            let track = Theme::with_alpha(fg, 0.12);
            let today = wn.days[0].date;
            let gx = x0 + 10.0;
            let star = (w - 20.0) - (58.0 + 24.0 + 38.0 + 38.0);
            for d in &wn.days {
                let is_today = d.date == today;
                let name = if is_today { "Today" } else { d.date.short_name() };
                let nt = self.text(name, &style(12.5, if is_today { Weight::Semibold } else { Weight::Normal }, 58.0));
                let nh = r(nt.height);
                ops.push(Op::Text(nt, gx, y + r((28.0 - nh) / 2.0), fg));
                ops.push(Op::Icon(icon_for(d.code, true), gx + 58.0, y + 6.0, 16.0, 1.5, fg));
                let lo = self.text(&deg(d.lo), &style(12.0, Weight::Normal, 30.0));
                let (low, loh) = (r(lo.width), r(lo.height));
                ops.push(Op::Text(lo, gx + 82.0 + 30.0 - low, y + r((28.0 - loh) / 2.0), sub));
                // A 4 px track with the day's low to high filled in, on the scale of the whole week.
                let bx = gx + 120.0;
                let span = max - min;
                let a = if span > 0.01 { ((d.lo - min) / span).clamp(0.0, 1.0) } else { 0.0 };
                let mut b = if span > 0.01 { ((d.hi - min) / span).clamp(0.0, 1.0) } else { 1.0 };
                if b - a < 0.04 { b = (a + 0.04).min(1.0); } // always a visible piece
                ops.push(Op::Round(bx, y + 12.0, star, 4.0, 2.0, track));
                let (x1, x2) = (r(star * a as f32), r(star * b as f32));
                ops.push(Op::Round(bx + x1, y + 12.0, x2 - x1, 4.0, 2.0, AMBER));
                let hi = self.text(&deg(d.hi), &style(12.0, Weight::Semibold, 30.0));
                let hih = r(hi.height);
                ops.push(Op::Text(hi, gx + 230.0 + 8.0 + (star - 110.0), y + r((28.0 - hih) / 2.0), fg));
                tips.push(([gx, y, w - 20.0, 28.0], describe(d.code)));
                y += 28.0;
            }
        }

        // ── credit (the data is CC BY 4.0) ──
        let foot = format!("Weather data by Open-Meteo.com · updated {}", wn.fetched_local.time_label(snap.use24));
        let ft = self.text(&foot, &style(11.0, Weight::Normal, w - 20.0));
        let fh = r(ft.height);
        ops.push(Op::Text(ft, x0 + 10.0, y + 6.0, sub));
        let link = Some([x0 + 10.0, y + 6.0, w - 20.0, fh]);
        y += 6.0 + fh + 4.0;
        Laid { ops, h: y - y0, link, tips }
    }
}

impl Content for Card {
    fn height(&mut self, w: f32) -> f32 { self.lay(0.0, 0.0, w).h }

    fn ui(&mut self, ui: &mut Ui, x: f32, y: f32, w: f32, _h: f32, menu: &MenuHandle) {
        let laid = self.lay(x, y, w);
        // The hours' columns and the days' rows say what the weather is (WeatherCard.cs).
        for (i, (b, text)) in laid.tips.iter().enumerate() {
            let hit = ui.hit(("weather-tip", i), b[0], b[1], b[2], b[3]);
            ui.tip(&hit, *text);
        }
        if let Some(l) = laid.link {
            let hit = ui.hit("weather-credit", l[0], l[1], l[2], l[3]);
            ui.tip(&hit, "open-meteo.com");
            if hit.clicked {
                crate::sys::work::on_shell_thread(|| {
                    ShellExecuteW(None, Some(h!("open")), h!("https://open-meteo.com/"), None, None,
                        windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL);
                });
                menu.close();
            }
        }
        let c = ui.c;
        for op in laid.ops {
            match op {
                Op::Text(t, x, y, col) => c.text(&t, x, y, col),
                Op::Icon(d, x, y, s, th, col) => c.line_icon(d, x, y, s, th, col),
                Op::Round(x, y, w, h, r, col) => if w > 0.0 { c.fill_round(x, y, w, h, r, col) },
                Op::Rect(x, y, w, h, col) => c.fill_rect(x, y, w, h, col),
            }
        }
    }
}
