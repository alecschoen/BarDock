//! The battery card (BatteryCard.cs): drops from the battery in the bar's right pill. The charge and time left,
//! Windows' power mode to pick from, whether Energy saver is on, and a way into Windows' power settings.
//! Also the battery drawing itself (Theme.cs's Icons.Battery), which the bar and the Control Center reuse.

use std::cell::{Cell, RefCell};
use std::time::{Duration, Instant};

use windows::Foundation::Numerics::Matrix3x2;

use crate::gfx::{Canvas, Rgba};
use crate::sys::{self, ctl, work};
use crate::theme::icons_data as ic;
use crate::ui::menu::{At, Menu, MenuHandle};

const WIDTH: f32 = 260.0;

/// The leaf: Energy saver, and the header's tile on a PC without a battery (BatteryCard.LeafIcon).
pub const LEAF_ICON: &str = "M11 20A10 10 0 0 0 21 10A25.9 25.9 0 0 0 19.96 2.719A1 1 0 0 0 18.205 2.394C15.833 5.5 13 5.5 9.8 6.1A7 7 0 0 0 11 20M2 21A5 5 0 0 1 4.911 16.456C7.613 15.212 8.351 15.24 11 13";

thread_local! {
    /// BatteryCard.Open_: the card while it's open.
    static OPEN: RefCell<Option<MenuHandle>> = const { RefCell::new(None) };
    /// BatteryCard.ClosedAt.
    static CLOSED_AT: Cell<Option<Instant>> = const { Cell::new(None) };
}

/// The card is open (and not on its way out).
#[allow(dead_code)]
pub fn is_open() -> bool { OPEN.with(|o| o.borrow().as_ref().map(|h| h.is_open()).unwrap_or(false)) }

/// Open the card with its right edge at `right_px` and its top at `top_px` (screen pixels), or close it if it's
/// open (TopBar's ToggleCard). A click that has just closed it (within 300 ms) doesn't open it again.
#[allow(dead_code)]
pub fn toggle(right_px: i32, top_px: i32, scale: f32) {
    let open = OPEN.with(|o| o.borrow().clone());
    if let Some(h) = open { if h.is_open() { h.close(); return; } }
    if CLOSED_AT.get().map(|t| t.elapsed() < Duration::from_millis(300)).unwrap_or(false) { return; }
    show(right_px, top_px, scale);
}

/// What the battery is doing, in a few words: charging, charged, or the time left (BatteryCard.Note).
pub fn note(pct: u8, plugged: bool) -> String {
    if plugged { return if pct >= 100 { "Charged".into() } else { "Charging".into() }; }
    match ctl::battery_left() {
        Some(secs) => {
            let (h, m) = (secs / 3600, secs / 60 % 60);
            if h >= 1 { format!("{h} h {m} min left") } else { format!("{} min left", m.max(1)) }
        }
        None => "On battery".into(),
    }
}

/// BatteryCard.Show.
fn show(right_px: i32, top_px: i32, scale: f32) {
    let t = crate::ui::theme();
    let mut m = Menu::with_width(WIDTH);
    m.scale(scale);

    if let Some(b) = sys::battery() {
        let (fg, accent) = (t.fg, t.accent);
        let (pct, charging) = (b.percent, b.charging && b.percent < 100);
        // A 30 × 30 box with the 25 × 13 battery in its middle (on whole pixels, as WPF's layout rounding puts it).
        m.header_pic(30.0, 30.0, move |c, x, y| {
            let k = canvas_scale(c);
            draw_battery(c, x + snap(2.5, k), y + snap(8.5, k), pct, charging, fg, accent);
        }, &format!("{}%", b.percent), &note(b.percent, b.charging));
    } else {
        m.header_tile(None, Some(LEAF_ICON), "Power", "Plugged in", None);
    }

    if let Some(now) = ctl::power_mode() {
        m.separator();
        m.heading("Power mode");
        for mode in [ctl::PowerMode::Efficiency, ctl::PowerMode::Balanced, ctl::PowerMode::Performance] {
            m.choice(mode.name(), mode == now, move || {
                work::run(move || ctl::set_power_mode(mode), |ok| if !ok { ctl::open_uri("ms-settings:powersleep") });
            });
        }
    }

    m.separator();
    m.item("Energy saver", Some(LEAF_ICON), || ctl::open_uri("ms-settings:batterysaver"))
        .note(if ctl::energy_saver() { "On" } else { "Off" });
    m.item("Power & battery settings…", None, || ctl::open_uri("ms-settings:powersleep"));

    let h = m.handle();
    let me = h.clone();
    h.on_closed(move || {
        OPEN.with(|o| { let mut o = o.borrow_mut(); if o.as_ref() == Some(&me) { *o = None; } });
        CLOSED_AT.set(Some(Instant::now()));
    });
    OPEN.with(|o| *o.borrow_mut() = Some(h));
    m.open(right_px, top_px, At::BelowRight);
}

// ───────────────────────── Icons.Battery ─────────────────────────

/// Device pixels per DIP of what `c` draws now (its transform's scale).
fn canvas_scale(c: &Canvas) -> f32 {
    let mut m = Matrix3x2::default();
    // SAFETY: `c`'s render target is live while we draw, and `m` is a local for it to fill.
    unsafe { c.target().GetTransform(&mut m); }
    let k = (m.M11 * m.M11 + m.M12 * m.M12).sqrt();
    if k > 0.01 { k } else { 1.0 }
}

/// WPF's layout rounding: to whole device pixels at scale k (Math.Round, to even).
fn snap(v: f32, k: f32) -> f32 { ((v * k) as f64).round_ties_even() as f32 / k }

/// Icons.Battery: a battery outline filled to `pct`, 25 × 13 DIPs with its top-left at (x, y). Red when low (20% or
/// less, not charging), green while `charging`, else `fg`. Laid out on whole pixels as WPF's layout rounding does.
/// (`accent` is unused, as in the C#.)
pub fn draw_battery(c: &Canvas, x: f32, y: f32, pct: u8, charging: bool, fg: Rgba, accent: Rgba) {
    let _ = accent;
    let k = canvas_scale(c);
    let s = |v: f64| snap(v as f32, k);
    let gh = s(ic::BATTERY_H);
    let gw = s(ic::BATTERY_W);

    // The body: a 22 × 12 outline, left, centred vertically. WPF's Border strokes its (rounded) thickness half
    // inside its edge with the corner radius unchanged.
    let (bw, bh) = (s(ic::BATTERY_BODY.0), s(ic::BATTERY_BODY.1));
    let by = snap((gh - bh) / 2.0, k);
    let bt = s(ic::BATTERY_BODY_STROKE);
    let r = ic::BATTERY_BODY_RADIUS as f32;
    c.stroke_round(x, y + by, bw, bh, r + bt / 2.0, bt, fg.alpha(ic::BATTERY_BODY_OPACITY as f32));

    // The nub: 2 × 4 at the right, 0.5 in, its right corners rounded 1.
    let (nw, nh) = (s(ic::BATTERY_NUB.0), s(ic::BATTERY_NUB.1));
    let nx = x + gw - s(ic::BATTERY_NUB_RIGHT_MARGIN) - nw;
    let ny = y + snap((gh - nh) / 2.0, k);
    let d = format!(
        "M{nx} {ny}H{a}A1 1 0 0 1 {b} {c1}V{c2}A1 1 0 0 1 {a} {e}H{nx}Z",
        a = nx + nw - 1.0, b = nx + nw, c1 = ny + 1.0, c2 = ny + nh - 1.0, e = ny + nh,
    );
    c.fill_path(&d, [1.0, 0.0, 0.0, 1.0, 0.0, 0.0], fg.alpha(ic::BATTERY_NUB_OPACITY as f32));

    // The charge: 7.5 high, 2.5 in from the left.
    let (w, col) = ic::battery_fill(pct as i32, charging);
    let (fw, fh) = (s(w), s(ic::BATTERY_FILL_H));
    let fy = snap((gh - fh) / 2.0, k);
    c.fill_round(x + s(ic::BATTERY_FILL_LEFT), y + fy, fw, fh, ic::BATTERY_FILL_RADIUS as f32, col.unwrap_or(fg));
}
