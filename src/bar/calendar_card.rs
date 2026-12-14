//! The calendar card: drops from the clock (CalendarCard.cs). A month to page through, today in the accent colour,
//! a dot under days with events, and the chosen day's events below (from the calendar links in Settings, see
//! calendar.rs). It's a GlassMenu card 330 wide (the menu's glass, shadow, opening and closing), holding the month
//! as custom content.
//!
//! Keys: Left / Page Up the month before, Right / Page Down the month after, Home back to today, Esc closes.
#![allow(dead_code)] // the API is for the bar, Settings and the island; not all of it is called yet

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use windows::core::{HSTRING, PCSTR};
use windows::Win32::Foundation::SYSTEMTIME;
use windows::Win32::Globalization::*;

use crate::gfx::{ink, Rgba, Text, TextStyle, Weight};
use crate::theme::Theme;
use crate::ui::menu::{At, Content, Menu, MenuHandle};
use crate::ui::Ui;

use super::calendar::{self, civil, day, weekday, CalEvent};
use crate::win::{GetDateFormatEx, GetLocaleInfoEx, GetTimeFormatEx, GetUserDefaultLocaleName};

const WIDTH: f32 = 330.0;
const MAX_ROWS: usize = 8;
const WHITE: Rgba = Rgba(255, 255, 255, 255);

/// One colour per calendar link, in order.
pub const PALETTE: [Rgba; 5] = [
    Rgba(0x60, 0xA5, 0xFA, 255), Rgba(0xF5, 0x9E, 0x0B, 255), Rgba(0x34, 0xD3, 0x99, 255),
    Rgba(0xF4, 0x72, 0xB6, 255), Rgba(0xA7, 0x8B, 0xFA, 255),
];

pub fn feed_color(index: usize) -> Rgba { PALETTE[index % PALETTE.len()] }

struct CardState {
    open: Option<MenuHandle>,
    closed_at: Option<Instant>,
    closed: Vec<Rc<dyn Fn()>>,
    hooked: bool,
}

thread_local! {
    static CARD: RefCell<CardState> = const { RefCell::new(CardState { open: None, closed_at: None, closed: Vec::new(), hooked: false }) };
}

/// Whether the card is open (and not on its way out).
pub fn card_open() -> bool { CARD.with(|c| c.borrow().open.as_ref().map(|h| h.is_open()).unwrap_or(false)) }

/// Run `f` each time the card starts to close (the bar's island goes back to how it was).
pub fn on_card_closed(f: impl Fn() + 'static) { CARD.with(|c| c.borrow_mut().closed.push(Rc::new(f))); }

/// C#'s Math.Round (to even).
fn round_even(v: f32) -> i32 { (v as f64).round_ties_even() as i32 }

/// Open the card under the bar, centred on `center_x_px` (the screen's middle), its top at `top_px` (screen pixels),
/// or close it if it's open. A click that just closed it (the clock island's own click, closing it from outside)
/// doesn't open it again.
pub fn toggle_card(center_x_px: i32, top_px: i32, scale: f32, use_24h: bool) {
    let open = CARD.with(|c| c.borrow().open.clone());
    if let Some(h) = open { if h.is_open() { h.close(); return; } }
    if CARD.with(|c| c.borrow().closed_at.map(|t| t.elapsed() < Duration::from_millis(300)).unwrap_or(false)) { return; }
    hook_feed();
    let mut m = Menu::with_width(WIDTH);
    m.scale(scale);
    m.custom(MonthView::new(scale, use_24h));
    // GlassMenu lines a right-aligned card's right edge up with the anchor: put that half a card right of centre.
    let half = round_even(round_even(WIDTH * scale) as f32 / 2.0);
    let h = m.open(center_x_px + half, top_px, At::BelowRight);
    let me = h.clone();
    h.on_closed(move || {
        let fs = CARD.with(|c| {
            let mut c = c.borrow_mut();
            if c.open.as_ref() == Some(&me) { c.open = None; }
            c.closed_at = Some(Instant::now());
            c.closed.clone()
        });
        for f in fs { f(); }
    });
    CARD.with(|c| c.borrow_mut().open = Some(h));
}

/// New events: redraw the open card (and fit it to them).
fn hook_feed() {
    if CARD.with(|c| std::mem::replace(&mut c.borrow_mut().hooked, true)) { return; }
    calendar::on_change(|| {
        if let Some(h) = CARD.with(|c| c.borrow().open.clone()) { h.relayout(); }
    });
}

// ───────────────────────── this PC's culture ─────────────────────────

fn locale_info(lctype: u32) -> String {
    let mut buf = [0u16; 128];
    let n = GetLocaleInfoEx(None, lctype, Some(&mut buf));
    if n <= 1 { return String::new(); }
    String::from_utf16_lossy(&buf[..n as usize - 1])
}

fn system_time(wall: i64) -> SYSTEMTIME {
    let d = wall.div_euclid(86400);
    let s = wall.rem_euclid(86400);
    let (y, m, dd) = civil(d);
    SYSTEMTIME { wYear: y as u16, wMonth: m as u16, wDayOfWeek: ((weekday(d) + 1) % 7) as u16, wDay: dd as u16, wHour: (s / 3600) as u16, wMinute: (s / 60 % 60) as u16, wSecond: (s % 60) as u16, wMilliseconds: 0 }
}

/// The weekdays' narrowest names ("M", "T"…), Monday first, as .NET's GetShortestDayName gives them (from ICU).
fn narrow_day_names() -> Option<[String; 7]> {
    let mut buf = [0u16; 85];
    let n = GetUserDefaultLocaleName(&mut buf);
    if n <= 1 { return None; }
    let name = String::from_utf16_lossy(&buf[..n as usize - 1]).replace('-', "_");
    let name = std::ffi::CString::new(name).ok()?;
    // SAFETY: `name` (a CString) outlives udat_open; each udat_getSymbols writes at most b.len() units into the local `b`;
    // `fmt` is non-null, ours, and closed once at the end.
    unsafe {
        let mut status = U_ZERO_ERROR;
        let fmt = udat_open(UDAT_NONE, UDAT_DEFAULT, PCSTR(name.as_ptr() as *const u8), std::ptr::null(), 0, std::ptr::null(), 0, &mut status);
        if status.0 > 0 || fmt.is_null() { return None; }
        let mut out: [String; 7] = Default::default();
        let mut ok = true;
        for (i, o) in out.iter_mut().enumerate() {
            // ICU counts Sunday = 1 … Saturday = 7.
            let mut b = [0u16; 32];
            let mut st = U_ZERO_ERROR;
            let len = udat_getSymbols(fmt as *const *const core::ffi::c_void, UDAT_STANDALONE_NARROW_WEEKDAYS, ((i + 1) % 7 + 1) as i32, b.as_mut_ptr(), b.len() as i32, &mut st);
            if st.0 > 0 || len <= 0 || len as usize > b.len() { ok = false; break; }
            *o = String::from_utf16_lossy(&b[..len as usize]);
        }
        udat_close(fmt);
        ok.then_some(out)
    }
}

/// "December 9", in the culture's month-day pattern (.NET's "M" format).
fn month_day(d: i64) -> String {
    let mut pattern = locale_info(LOCALE_SMONTHDAY);
    if pattern.is_empty() { pattern = "MMMM d".into(); }
    let st = system_time(d * 86400);
    let fmt = HSTRING::from(pattern);
    let mut buf = [0u16; 128];
    let n = GetDateFormatEx(None, ENUM_DATE_FORMATS_FLAGS(0), Some(&st), Some(&fmt), Some(&mut buf));
    if n <= 1 { return date_format(d, DATE_MONTHDAY); }
    String::from_utf16_lossy(&buf[..n as usize - 1])
}

/// A day in one of the culture's own formats (DATE_YEARMONTH: "December 2026").
fn date_format(d: i64, flags: ENUM_DATE_FORMATS_FLAGS) -> String {
    let st = system_time(d * 86400);
    let mut buf = [0u16; 128];
    let n = GetDateFormatEx(None, flags, Some(&st), None, Some(&mut buf));
    if n <= 1 { let (y, m, dd) = civil(d); return format!("{y}-{m:02}-{dd:02}"); }
    String::from_utf16_lossy(&buf[..n as usize - 1])
}

/// "12:30", or "12:30 PM" with the 12-hour clock (CalendarCard.Time).
pub fn time(t: i64, use24: bool) -> String {
    let st = system_time(t);
    let fmt = HSTRING::from(if use24 { "HH:mm" } else { "h:mm tt" });
    let mut buf = [0u16; 64];
    let n = GetTimeFormatEx(None, TIME_FORMAT_FLAGS(0), Some(&st), Some(&fmt), Some(&mut buf));
    if n <= 1 { return String::new(); }
    String::from_utf16_lossy(&buf[..n as usize - 1]).trim().to_string()
}

// ───────────────────────── the month ─────────────────────────

struct MonthView {
    scale: f32,
    use24: bool,
    /// The first of the month on show, and the chosen day (day numbers).
    month: i64,
    selected: i64,
    title: String,
    /// The culture's first day of the week (0 = Monday) and the weekdays' shortest names.
    first_dow: u32,
    names: [String; 7],
    texts: HashMap<(String, u32, u8, u32, bool), Text>,
}

fn month_start(d: i64) -> i64 { let (y, m, _) = civil(d); day(y, m, 1) }

fn add_months(first: i64, n: i64) -> i64 {
    let (y, m, _) = civil(first);
    let mi = y as i64 * 12 + m as i64 - 1 + n;
    day(mi.div_euclid(12) as i32, mi.rem_euclid(12) as u32 + 1, 1)
}

enum Item { Hint(String), Event(CalEvent) }

impl MonthView {
    fn new(scale: f32, use24: bool) -> MonthView {
        let today = calendar::today();
        let first_dow = locale_info(LOCALE_IFIRSTDAYOFWEEK).trim().parse::<u32>().unwrap_or(0) % 7;
        let narrow = narrow_day_names();
        let names = std::array::from_fn(|i| {
            let d = (first_dow as usize + i) % 7;
            narrow.as_ref().map(|n| n[d].clone()).unwrap_or_else(|| locale_info(LOCALE_SSHORTESTDAYNAME1 + d as u32))
        });
        let mut v = MonthView { scale, use24, month: month_start(today), selected: today, title: String::new(), first_dow, names, texts: HashMap::new() };
        v.fill();
        v
    }

    fn fill(&mut self) { self.title = date_format(self.month, DATE_YEARMONTH); }

    fn move_by(&mut self, months: i64) {
        self.month = add_months(self.month, months);
        // Keep a day of the shown month selected, so its events are what's listed.
        let today = calendar::today();
        self.selected = if month_start(today) == self.month { today } else { self.month };
        self.fill();
    }

    fn go_today(&mut self) {
        let today = calendar::today();
        self.month = month_start(today);
        self.selected = today;
        self.fill();
    }

    /// A text layout at the card's scale (kept while the card is open).
    fn text(&mut self, s: &str, size: f32, weight: Weight, wrap_w: Option<f32>) -> Text { self.text_in(s, size, weight, wrap_w, true) }

    /// Text in at most `max_w`: wrapped, or cut short with an ellipsis.
    fn text_in(&mut self, s: &str, size: f32, weight: Weight, max_w: Option<f32>, wrap: bool) -> Text {
        let key = (s.to_string(), (size * 10.0) as u32, weight as u8, max_w.map(|m| m.to_bits()).unwrap_or(0), wrap);
        if let Some(t) = self.texts.get(&key) { return t.clone(); }
        if self.texts.len() > 300 { self.texts.clear(); }
        let wrap = wrap && max_w.is_some();
        let st = TextStyle { size, weight, ppd: self.scale, max_w, wrap, ellipsis: !wrap, ..Default::default() };
        let t = crate::ui::gfx().text_with(s, &st);
        self.texts.insert(key, t.clone());
        t
    }

    fn snap(&self, v: f32) -> f32 { (v * self.scale).round() / self.scale }
    fn snap_even(&self, v: f32) -> f32 { ((v * self.scale) as f64).round_ties_even() as f32 / self.scale }

    fn rows(&self) -> i64 {
        let offset = (weekday(self.month) + 7 - self.first_dow) as i64 % 7;
        let (y, m, _) = civil(self.month);
        (offset + super::calendar::ics::days_in_month(y, m) as i64 + 6) / 7
    }

    fn caption(&self) -> String {
        let today = calendar::today();
        let s = self.selected;
        if s == today { "Today".into() }
        else if s == today + 1 { "Tomorrow".into() }
        else if s == today - 1 { "Yesterday".into() }
        else { format!("{}, {}", locale_info(LOCALE_SDAYNAME1 + weekday(s)), month_day(s)) }
    }

    /// What's listed under the month.
    fn items(&self) -> Vec<Item> {
        let today = calendar::today();
        if !calendar::running() || calendar::feed_count() == 0 {
            return vec![Item::Hint("Add calendar links in Settings › Top bar to see your events here.".into())];
        }
        if calendar::updated().is_none() { return vec![Item::Hint("Loading your calendars…".into())]; }
        if self.selected < today - calendar::DAYS_BACK || self.selected > today + calendar::DAYS_AHEAD {
            return vec![Item::Hint("Events are shown from a week ago to six weeks ahead.".into())];
        }
        let events = calendar::events_on(self.selected);
        if events.is_empty() { return vec![Item::Hint("No events".into())]; }
        let shown = if events.len() > MAX_ROWS { MAX_ROWS - 1 } else { events.len() };
        let more = events.len() - shown;
        let mut v: Vec<Item> = events.into_iter().take(shown).map(Item::Event).collect();
        if more > 0 { v.push(Item::Hint(format!("and {more} more"))); }
        v
    }

    /// "All day", the start time, or for something that began on an earlier day, when it ends.
    fn when(&self, e: &CalEvent) -> String {
        if e.all_day { return "All day".into(); }
        let d = self.selected * 86400;
        if e.start < d { return if e.end >= d + 86400 { "All day".into() } else { format!("until {}", time(e.end, self.use24)) }; }
        time(e.start, self.use24)
    }

    fn list_height(&mut self, items: &[Item]) -> f32 {
        let mut h = 0.0;
        for it in items {
            h += match it {
                Item::Hint(s) => { let t = self.text(s, 12.0, Weight::Normal, Some(WIDTH - 12.0 - 20.0)); 2.0 + self.snap(t.height) + 6.0 }
                Item::Event(_) => 26.0,
            };
        }
        h
    }

    /// A column of the 7-wide grids (6 in from the sides): its left and width, on whole pixels as WPF lays it out.
    fn cell(&self, x: f32, i: i64) -> (f32, f32) {
        let cw = (WIDTH - 12.0 - 12.0) / 7.0;
        let a = self.snap(x + 6.0 + i as f32 * cw);
        let b = self.snap(x + 6.0 + (i + 1) as f32 * cw);
        (a, b - a)
    }
}

impl Content for MonthView {
    fn height(&mut self, _w: f32) -> f32 {
        let cap = self.caption();
        let ch = self.text(&cap, 11.0, Weight::Semibold, None).height;
        let cap_h = self.snap(ch);
        let items = self.items();
        34.0 + 20.0 + self.rows() as f32 * 28.0 + 4.0 + 9.0 + 2.0 + cap_h + 4.0 + self.list_height(&items)
    }

    fn ui(&mut self, ui: &mut Ui, x: f32, y: f32, w: f32, _h: f32, _menu: &MenuHandle) {
        let t = crate::ui::theme();
        let (fg, accent) = (t.fg, t.accent);
        let sub = ink(t.sub, t.card_bg);
        let dim = ink(t.dim, t.card_bg);
        let hover_btn = Theme::with_alpha(t.fg, 0.13);
        let hover_day = Theme::with_alpha(t.fg, 0.10);
        let today = calendar::today();
        let mut changed = false;

        // Paging with the keys.
        for &vk in ui.keys().to_vec().iter() {
            match vk {
                0x25 | 0x21 => { self.move_by(-1); changed = true; } // Left, Page Up
                0x27 | 0x22 => { self.move_by(1); changed = true; }  // Right, Page Down
                0x24 => { self.go_today(); changed = true; }         // Home
                _ => {}
            }
        }

        // Header: the month (click it to come back to today) and the arrows.
        let hy = y + 2.0;
        let title = self.title.clone();
        let tt = self.text(&title, 14.0, Weight::Semibold, None);
        let bw = (6.0 + self.snap(tt.width) + 8.0).max(26.0);
        let hit = ui.hit("cal-title", x + 4.0, hy, bw, 26.0);
        ui.tip(&hit, "Back to today");
        if hit.hovered { ui.c.fill_round(x + 4.0, hy, bw, 26.0, 13.0, hover_btn); }
        ui.c.text(&tt, x + 4.0 + 6.0, hy + self.snap_even((26.0 - self.snap(tt.height)) / 2.0), fg);
        if hit.clicked { self.go_today(); changed = true; }
        let ax = x + w - 4.0 - 54.0;
        for (i, (d, dir)) in [("M15 18L9 12L15 6", -1i64), ("M9 18L15 12L9 6", 1)].into_iter().enumerate() {
            let bx = ax + i as f32 * 28.0;
            let hit = ui.hit(("cal-arrow", i), bx, hy, 26.0, 26.0);
            ui.tip(&hit, if dir < 0 { "Previous month" } else { "Next month" });
            if hit.hovered { ui.c.fill_round(bx, hy, 26.0, 26.0, 13.0, hover_btn); }
            ui.icon(d, bx + 6.0, hy + 6.0, 14.0, 2.0, fg);
            if hit.clicked { self.move_by(dir); changed = true; }
        }

        // Weekday initials, starting on this culture's first day of the week.
        let ny = y + 34.0;
        for i in 0..7 {
            let (cx, cw) = self.cell(x, i);
            let name = self.names[i as usize].clone();
            let nt = self.text(&name, 11.0, Weight::Semibold, None);
            ui.c.text(&nt, cx + self.snap_even((cw - self.snap_even(nt.width)) / 2.0), ny, sub);
        }

        // The days.
        let dy = y + 54.0;
        let offset = (weekday(self.month) + 7 - self.first_dow) as i64 % 7;
        let rows = self.rows();
        let start = self.month - offset;
        let (_, month_m, _) = civil(self.month);
        let num_y = self.snap_even(4.5);
        let mut clicked_day = None;
        for i in 0..rows * 7 {
            let d = start + i;
            let (_, m, dd) = civil(d);
            let (in_month, is_today, selected) = (m == month_m, d == today, d == self.selected);
            let (cx, cw) = self.cell(x, i % 7);
            let ry = dy + (i / 7) as f32 * 28.0;
            let hit = ui.hit(("cal-day", d), cx, ry, cw, 28.0);
            let (ex, ey) = (cx + self.snap((cw - 24.0) / 2.0) + 12.0, ry + 1.0 + 12.0);
            if is_today { ui.c.fill_ellipse(ex, ey, 12.0, 12.0, accent); }
            else if selected { ui.c.stroke_ellipse(ex, ey, 11.25, 11.25, 1.5, accent); }
            else if hit.hovered { ui.c.fill_ellipse(ex, ey, 12.0, 12.0, hover_day); }
            let nt = self.text(&dd.to_string(), 12.0, if is_today { Weight::Bold } else { Weight::Normal }, None);
            let col = if is_today { WHITE } else if in_month { fg } else { dim };
            ui.c.text(&nt, cx + self.snap_even((cw - self.snap_even(nt.width)) / 2.0), ry + num_y, col);
            if calendar::has_events(d) {
                // Inside today's filled circle (in white), just under the number elsewhere.
                let c = if is_today { WHITE } else if in_month { t.sub } else { t.dim };
                ui.c.fill_ellipse(cx + self.snap((cw - 4.0) / 2.0) + 2.0, ry + if is_today { 20.0 } else { 22.0 } + 2.0, 2.0, 2.0, c);
            }
            if hit.clicked { clicked_day = Some((d, in_month)); }
        }
        if let Some((d, in_month)) = clicked_day {
            self.selected = d;
            if !in_month { self.month = month_start(d); self.fill(); }
            changed = true;
        }

        // A line, the chosen day, its events.
        let sy = dy + rows as f32 * 28.0 + 4.0;
        ui.c.fill_rect(x + 8.0, sy + 4.0, w - 16.0, 1.0, t.line);
        let cy = sy + 9.0 + 2.0;
        let cap = self.caption();
        let ct = self.text(&cap, 11.0, Weight::Semibold, None);
        ui.c.text(&ct, x + 10.0, cy, sub);
        let mut ly = cy + self.snap(ct.height) + 4.0;
        let iw = w - 20.0;
        for (n, it) in self.items().into_iter().enumerate() {
            match it {
                Item::Hint(s) => {
                    let ht = self.text(&s, 12.0, Weight::Normal, Some(iw));
                    ui.c.text(&ht, x + 10.0, ly + 2.0, sub);
                    ly += 2.0 + self.snap(ht.height) + 6.0;
                }
                Item::Event(e) => {
                    // A hit of its own, for the tooltip only: the whole title, which may be cut short here (CalendarCard.cs).
                    let hit = ui.hit(("cal-event", n), x + 10.0, ly, iw, 26.0);
                    if hit.hovered { ui.tip(&hit, e.title.as_str()); }
                    ui.c.fill_round(x + 10.0, ly + 5.0, 3.0, 16.0, 1.5, feed_color(e.feed_index));
                    let wt = self.text(&self.when(&e), 12.0, Weight::Normal, None);
                    let ww = self.snap(wt.width);
                    ui.c.text(&wt, x + 10.0 + iw - ww, ly + self.snap_even((26.0 - self.snap(wt.height)) / 2.0), sub);
                    let max = (iw - 3.0 - ww - 19.0).max(0.0);
                    let tt = self.text_in(&e.title, 12.5, Weight::Normal, Some(max), false);
                    ui.c.text(&tt, x + 10.0 + 3.0 + 9.0, ly + self.snap_even((26.0 - self.snap(tt.height)) / 2.0), fg);
                    ly += 26.0;
                }
            }
        }

        // Redraw (the month changed): the next round fits the card to it.
        if changed { ui.redraw(); }
    }
}
