//! The system monitor's card and pills (SysMonitor.cs). The "Top apps" card drops from the bar's system pills: the
//! apps using the processor and memory most right now, measured every 2 seconds while it's open (off the UI
//! thread); nothing runs while it's closed. `draw_pills` draws the bar's three pills ([sparkline CPU 12%]
//! [Memory 41%] [↓ 2.4 MB/s]); the sampling behind them is `sys::monitor`.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use windows::Win32::System::SystemInformation::MEMORYSTATUSEX;

use crate::gfx::{Canvas, Gfx, Rgba, Text, TextStyle, Weight};
use crate::sys::monitor::{self, Sample, TopApp};
use crate::sys::{ctl, work};
use crate::theme::Theme;
use crate::ui::menu::{icons, At, Content, Menu, MenuHandle};
use crate::ui::Ui;
use crate::win::GlobalMemoryStatusEx;

const CARD_WIDTH: f32 = 280.0;
const ROWS: usize = 5;
const HISTORY_LENGTH: usize = 30;
const REFRESH_MS: u32 = 2000;
const SPARK: Rgba = Rgba(0x60, 0xA5, 0xFA, 255);

/// WPF's layout rounding: to whole device pixels at scale k (Math.Round, to even).
fn snap(v: f32, k: f32) -> f32 { ((v * k) as f64).round_ties_even() as f32 / k }

/// .NET's "0" and "0.0" formats (half away from zero).
fn fixed(x: f64, decimals: usize) -> String {
    let p = 10f64.powi(decimals as i32);
    format!("{:.*}", decimals, (x * p).round() / p)
}

/// Math.Round (to even) as text.
fn whole(x: f32) -> String { format!("{}", (x as f64).round_ties_even()) }

// ───────────────────────── the bar's pills ─────────────────────────

/// Where the three pills go: the row's size, and each pill's left (from the row's left) and width (DIPs), for
/// hit-testing them.
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, Default)]
pub struct PillsLayout { pub w: f32, pub h: f32, pub pills: [(f32, f32); 3] }

struct PillTexts { texts: Vec<Text>, widths: [f32; 3], text_h: f32 }

fn pill_style(classic: bool, tabular: bool, scale: f32) -> TextStyle {
    TextStyle { size: 12.0, weight: Weight::Normal, tabular, classic, ppd: scale, max_w: None, ellipsis: false, ..Default::default() }
}

/// The pills' texts and their widths: at least as wide as the usual values ("CPU 88%"), so the pills don't twitch
/// as the numbers change (PillText's MinWidth, measured as FormattedText does: ideal spacing).
fn pill_texts(g: &Gfx, scale: f32, s: &Sample) -> PillTexts {
    let strings = [format!("CPU {}%", whole(s.cpu)), format!("Memory {}%", whole(s.memory)), format!("↓ {}", monitor::speed(s.down))];
    let widest = ["CPU 88%", "Memory 88%", "↓ 88.8 MB/s"];
    let mut texts = Vec::with_capacity(3);
    let mut widths = [0.0; 3];
    let mut text_h: f32 = 0.0;
    for i in 0..3 {
        let min = g.text_with(widest[i], &pill_style(false, false, 1.0)).width.ceil() + 1.0;
        let t = g.text_with(&strings[i], &pill_style(true, true, scale));
        widths[i] = snap(t.width.max(min), scale);
        text_h = text_h.max(snap(t.height, scale));
        texts.push(t);
    }
    PillTexts { texts, widths, text_h }
}

fn layout_of(p: &PillTexts) -> PillsLayout {
    // Padding 9,3; the CPU pill has the 34-wide sparkline and a 6 gap before its text; 4 between pills.
    let content = [34.0 + 6.0 + p.widths[0], p.widths[1], p.widths[2]];
    let h = p.text_h.max(12.0) + 6.0;
    let mut x = 0.0;
    let mut pills = [(0.0, 0.0); 3];
    for i in 0..3 {
        if i > 0 { x += 4.0; }
        let w = 9.0 + content[i] + 9.0;
        pills[i] = (x, w);
        x += w;
    }
    PillsLayout { w: x, h, pills }
}

/// The pills' size and places for sample `s` at `scale` (device pixels per DIP).
#[allow(dead_code)]
pub fn pills_layout(g: &Gfx, scale: f32, s: &Sample) -> PillsLayout { layout_of(&pill_texts(g, scale, s)) }

/// SysMonitor.Pills: the three pills with their top-left at (x, y): the CPU sparkline (`history`, oldest first, as
/// `monitor::cpu_history`) and "CPU n%", "Memory n%", "↓ speed", in `fg` on fg at 0.12 (0.2 for the `hover`ed pill,
/// 0..3). The text is Display-mode, as the bar's. Returns the row's width.
#[allow(dead_code, clippy::too_many_arguments)]
pub fn draw_pills(c: &Canvas, x: f32, y: f32, scale: f32, s: &Sample, history: &[f32], fg: Rgba, hover: Option<usize>) -> f32 {
    let p = pill_texts(c.gfx(), scale, s);
    let l = layout_of(&p);
    let ch = l.h - 6.0;
    for i in 0..3 {
        let (px, pw) = l.pills[i];
        let px = x + px;
        let bg = Theme::with_alpha(fg, if hover == Some(i) { 0.2 } else { 0.12 });
        c.fill_round(px, y, pw, l.h, 8.0, bg);
        let mut tx = px + 9.0;
        if i == 0 {
            let cy = y + 3.0 + snap((ch - 12.0) / 2.0, scale);
            draw_spark(c, tx, cy, history);
            tx += 34.0 + 6.0;
        }
        let t = &p.texts[i];
        c.text(t, tx, y + 3.0 + snap((ch - snap(t.height, scale)) / 2.0, scale), fg);
    }
    l.w
}

/// The CPU sparkline, 34 × 12: the newest sample at the right edge.
fn draw_spark(c: &Canvas, x: f32, y: f32, h: &[f32]) {
    if h.is_empty() { return; }
    let step = 34.0 / (HISTORY_LENGTH - 1) as f32;
    let x0 = 34.0 - (h.len() - 1) as f32 * step;
    let mut pts: Vec<(f32, f32)> = h.iter().enumerate().map(|(i, v)| (x + x0 + i as f32 * step, y + 11.3 - v.clamp(0.0, 100.0) / 100.0 * 10.6)).collect();
    if pts.len() == 1 { pts.insert(0, (pts[0].0 - step, pts[0].1)); }
    let mut d = String::with_capacity(pts.len() * 16);
    for (i, (px, py)) in pts.iter().enumerate() { d.push_str(&format!("{}{px} {py}", if i == 0 { 'M' } else { 'L' })); }
    c.clip(x, y, 34.0, 12.0, || c.stroke_path_t(&d, [1.0, 0.0, 0.0, 1.0, 0.0, 0.0], 1.3, SPARK));
}

/// A pill's tooltip (0..3): the memory in use, or the speeds both ways; none for the CPU pill.
#[allow(dead_code)]
pub fn pill_tooltip(i: usize, s: &Sample) -> Option<String> {
    match i {
        1 if s.mem_total > 0 => Some(format!("{} of {} in use", monitor::size_text(s.mem_used), monitor::size_text(s.mem_total))),
        2 => Some(format!("Down {}  ·  Up {}", monitor::speed(s.down), monitor::speed(s.up))),
        _ => None,
    }
}

// ───────────────────────── the Top apps card ─────────────────────────

/// What the open card shows.
struct Data {
    summary: String,
    cpu: Vec<(String, String)>,
    mem: Vec<(String, String)>,
    measured: bool,
    /// Line heights (snapped): 13 semibold, 11, 11 semibold, 12.
    h13: f32,
    h11: f32,
    h11b: f32,
    h12: f32,
}

thread_local! {
    /// SysMonitor.Open_: the card while it's open.
    static OPEN: RefCell<Option<(MenuHandle, Rc<RefCell<Data>>)>> = const { RefCell::new(None) };
    /// SysMonitor.ClosedAt.
    static CLOSED_AT: Cell<Option<Instant>> = const { Cell::new(None) };
    /// The 2-second timer while the card is open.
    static TIMER: Cell<usize> = const { Cell::new(0) };
    /// Bumped as a card opens and closes, so a measurement that comes back late is dropped.
    static GEN: Cell<u64> = const { Cell::new(0) };
}

/// The card is open (and not on its way out).
#[allow(dead_code)]
pub fn is_open() -> bool { OPEN.with(|o| o.borrow().as_ref().map(|(h, _)| h.is_open()).unwrap_or(false)) }

/// Open the card with its right edge at `right_px` and its top at `top_px` (screen pixels), or close it if it's
/// open (TopBar's ToggleCard). A click that has just closed it (within 300 ms) doesn't open it again.
#[allow(dead_code)]
pub fn toggle(right_px: i32, top_px: i32, scale: f32) {
    let open = OPEN.with(|o| o.borrow().as_ref().map(|(h, _)| h.clone()));
    if let Some(h) = open { if h.is_open() { h.close(); return; } }
    if CLOSED_AT.get().map(|t| t.elapsed() < Duration::from_millis(300)).unwrap_or(false) { return; }
    show(right_px, top_px, scale);
}

/// "CPU 12%  ·  Memory 41%": the CPU as the bar's monitor last sampled it, the memory now.
fn summary() -> String {
    let cpu = monitor::cpu_history().last().copied().unwrap_or(0.0);
    let mut ms = MEMORYSTATUSEX { dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    let mem = if GlobalMemoryStatusEx(&mut ms).is_ok() && ms.ullTotalPhys > 0 {
        let used = ms.ullTotalPhys - ms.ullAvailPhys.min(ms.ullTotalPhys);
        (used as f64 * 100.0 / ms.ullTotalPhys as f64) as f32
    } else { 0.0 };
    format!("CPU {}%  ·  Memory {}%", whole(cpu), whole(mem))
}

/// SysMonitor.ShowCard.
fn show(right_px: i32, top_px: i32, scale: f32) {
    let g = crate::ui::gfx();
    let line = |size: f32, weight: Weight| snap(g.text_with("Ag", &TextStyle { size, weight, ppd: scale, ..Default::default() }).height, scale);
    let data = Rc::new(RefCell::new(Data {
        summary: summary(), cpu: Vec::new(), mem: Vec::new(), measured: false,
        h13: line(13.0, Weight::Semibold), h11: line(11.0, Weight::Normal), h11b: line(11.0, Weight::Semibold), h12: line(12.0, Weight::Normal),
    }));

    let mut m = Menu::with_width(CARD_WIDTH);
    m.scale(scale);
    let part = |kind: Part| Piece { data: data.clone(), kind };
    m.custom(part(Part::Head));
    for (sec, caption) in [(0, "Processor"), (1, "Memory")] {
        m.custom(part(Part::Caption(caption)));
        for i in 0..ROWS { m.custom(part(Part::Row(sec, i))); }
        m.custom(part(Part::Space));
    }
    m.custom(part(Part::Wait));
    m.separator();
    m.item("Open Task Manager", Some(icons::OPEN), || ctl::open_uri("taskmgr.exe"));

    let gen = GEN.get() + 1;
    GEN.set(gen);
    let h = m.handle();
    let me = h.clone();
    h.on_closed(move || {
        OPEN.with(|o| {
            let mut o = o.borrow_mut();
            if o.as_ref().map(|(h, _)| *h == me).unwrap_or(false) {
                *o = None;
                GEN.set(GEN.get() + 1);
                crate::ui::cancel_after(TIMER.replace(0));
            }
        });
        CLOSED_AT.set(Some(Instant::now()));
    });
    OPEN.with(|o| *o.borrow_mut() = Some((h, data)));
    m.open(right_px, top_px, At::BelowRight);
    measure(gen);
}

/// Measure on a worker (listing processes takes a few tens of milliseconds; the first time, a second), show it,
/// and again 2 seconds later while the card stays open.
fn measure(gen: u64) {
    work::run(|| monitor::top_usage(ROWS), move |(cpu, mem): (Vec<TopApp>, Vec<TopApp>)| {
        if GEN.get() != gen { return; }
        let Some((h, data)) = OPEN.with(|o| o.borrow().clone()) else { return };
        {
            let mut d = data.borrow_mut();
            d.cpu = cpu.into_iter().map(|u| (u.name, fixed(u.cpu as f64, if u.cpu < 10.0 { 1 } else { 0 }) + "%")).collect();
            d.mem = mem.into_iter().map(|u| (u.name, monitor::mb_text(u.mem))).collect();
            d.measured = true;
            d.summary = summary();
        }
        h.relayout();
        TIMER.set(crate::ui::after(REFRESH_MS, move || { TIMER.set(0); if GEN.get() == gen { measure(gen); } }));
    });
}

/// The card's pieces (each one of GlassMenu's children in the C#).
#[derive(Clone, Copy)]
enum Part {
    /// "Top apps", and the CPU and memory on the right.
    Head,
    Caption(&'static str),
    /// Section (0 processor, 1 memory), row.
    Row(usize, usize),
    /// 6 under each section.
    Space,
    /// "Measuring…" until the first result.
    Wait,
}

struct Piece { data: Rc<RefCell<Data>>, kind: Part }

impl Content for Piece {
    fn height(&mut self, _w: f32) -> f32 {
        let d = self.data.borrow();
        match self.kind {
            Part::Head => 5.0 + d.h13.max(d.h11) + 6.0,
            Part::Caption(_) => 2.0 + d.h11b + 3.0,
            Part::Row(sec, i) => if i < if sec == 0 { d.cpu.len() } else { d.mem.len() } { 2.0 + d.h12 + 2.0 } else { 0.0 },
            Part::Space => 6.0,
            Part::Wait => if d.measured { 0.0 } else { d.h12 + 6.0 },
        }
    }

    fn ui(&mut self, ui: &mut Ui, x: f32, y: f32, w: f32, h: f32, _menu: &MenuHandle) {
        if h <= 0.0 { return; }
        let t = crate::ui::theme();
        let k = ui.scale;
        let st = |size: f32, weight: Weight, tabular: bool, max_w: Option<f32>| TextStyle { size, weight, tabular, max_w: max_w.map(|m| m.max(0.0)), ..Default::default() };
        let d = self.data.borrow();
        match self.kind {
            Part::Head => {
                // A DockPanel, margin 8,5,8,6: the summary docked right, the title filling the rest; both centred.
                let row = d.h13.max(d.h11);
                let s = ui.text(&d.summary, &st(11.0, Weight::Normal, true, None));
                let sw = snap(s.width, k);
                let tt = ui.text("Top apps", &st(13.0, Weight::Semibold, false, Some(w - 16.0 - sw)));
                ui.c.text(&tt, x + 8.0, y + 5.0 + snap((row - snap(tt.height, k)) / 2.0, k), t.fg);
                ui.c.text_on(&s, x + w - 8.0 - sw, y + 5.0 + snap((row - snap(s.height, k)) / 2.0, k), t.sub, t.card_bg);
            }
            Part::Caption(s) => {
                let tt = ui.text(s, &st(11.0, Weight::Semibold, false, Some(w - 16.0)));
                ui.c.text_on(&tt, x + 8.0, y + 2.0, t.sub, t.card_bg);
            }
            Part::Row(sec, i) => {
                let rows = if sec == 0 { &d.cpu } else { &d.mem };
                let Some((name, value)) = rows.get(i) else { return };
                // A DockPanel, margin 10,2,10,2: the value docked right (10 from the name), the name filling the rest.
                let v = ui.text(value, &st(12.0, Weight::Normal, true, None));
                let vw = snap(v.width, k);
                let n = ui.text(name, &st(12.0, Weight::Normal, false, Some(w - 20.0 - vw - 10.0)));
                ui.c.text(&n, x + 10.0, y + 2.0, t.fg);
                ui.c.text_on(&v, x + w - 10.0 - vw, y + 2.0, t.sub, t.card_bg);
            }
            Part::Space => {}
            Part::Wait => {
                let tt = ui.text("Measuring…", &st(12.0, Weight::Normal, false, Some(w - 20.0)));
                ui.c.text_on(&tt, x + 10.0, y, t.sub, t.card_bg);
            }
        }
    }
}
