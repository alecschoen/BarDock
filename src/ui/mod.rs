//! BarDock's UI layer: glass panels (menus, cards, the Control Center, Settings) drawn on the GPU through
//! composition, with an immediate-mode API for what's in them. See panel.rs and ctx.rs.

pub mod anim;
pub mod ctx;
pub mod edit;
pub mod gpu;
pub mod menu;
pub mod panel;
pub mod tip;

use std::cell::RefCell;
use std::rc::Rc;

pub use anim::{Ease, Smooth, Tween};
pub use ctx::{id, Hit, Ui};
pub use panel::{after, busy, cancel_after, frame, later, run_later, scale_at, test_scale, BlurShape, Opts, Panel, View, Visual};

use crate::gfx::Gfx;
use crate::settings::Settings;
use crate::theme::Theme;

thread_local! {
    static GFX: RefCell<Option<Rc<Gfx>>> = const { RefCell::new(None) };
    static THEME: RefCell<Option<Rc<Theme>>> = const { RefCell::new(None) };
    static SETTINGS: RefCell<Option<Rc<Settings>>> = const { RefCell::new(None) };
}

/// The theme panels are drawn in (Theme.cs). Set at start and again when the settings change.
pub fn theme() -> Rc<Theme> {
    if let Some(t) = THEME.with(|x| x.borrow().clone()) { return t; }
    let t = Rc::new(Theme::new(&settings()));
    THEME.with(|x| *x.borrow_mut() = Some(t.clone()));
    t
}

pub fn set_theme(t: Rc<Theme>) { THEME.with(|x| *x.borrow_mut() = Some(t)); }

/// The settings in use (settings.json), as the UI layer reads them (Motion, blur, the look).
pub fn settings() -> Rc<Settings> {
    if let Some(s) = SETTINGS.with(|x| x.borrow().clone()) { return s; }
    let s = Rc::new(Settings::default());
    SETTINGS.with(|x| *x.borrow_mut() = Some(s.clone()));
    s
}

pub fn set_settings(s: Rc<Settings>) { SETTINGS.with(|x| *x.borrow_mut() = Some(s)); }

/// How much things move as they open and close (Motion.cs; Settings › Appearance › Motion).
/// Full: menus and cards grow out of the button you clicked and shrink back into it; their rows ripple in.
/// Reduced: they only fade. Off: they appear and go at once. Unset, it follows Windows: Off when "Animation
/// effects" is off there, Full otherwise.
pub mod motion {
    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    pub enum Level { Full, Reduced, Off }

    /// The level the settings ask for now.
    pub fn current() -> Level { parse(&super::settings().motion) }

    pub fn from_windows() -> Level {
        use windows::Win32::Foundation::BOOL;
        use windows::Win32::UI::WindowsAndMessaging::*;
        let mut on = BOOL(1);
        // SAFETY: SPI_GETCLIENTAREAANIMATION writes one BOOL, and `on` is a local BOOL.
        let ok = unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, Some(&mut on as *mut BOOL as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) };
        if ok.is_err() || on.as_bool() { Level::Full } else { Level::Off }
    }

    pub fn parse(s: &str) -> Level {
        match s { "full" => Level::Full, "reduced" => Level::Reduced, "off" => Level::Off, _ => from_windows() }
    }

    pub fn key(l: Level) -> &'static str { match l { Level::Reduced => "reduced", Level::Off => "off", Level::Full => "full" } }

    // ── timing (from the canvas's style E, "From the button") ──

    /// The card grows from a quarter of its size, overshooting a touch.
    pub const GROW_FROM: f32 = 0.25;
    pub const GROW_MS: f32 = 400.0;
    pub const FADE_IN_MS: f32 = 160.0;
    /// Closing: it shrinks back towards the button and fades a moment later.
    pub const SHRINK_MS: f32 = 220.0;
    pub const FADE_OUT_MS: f32 = 180.0;
    pub const FADE_OUT_DELAY_MS: f32 = 40.0;
    /// Rows come in one after another, a few pixels from where the card opens.
    pub const ROW_DELAY_MS: f32 = 110.0;
    pub const ROW_STEP_MS: f32 = 20.0;
    pub const ROW_FADE_MS: f32 = 200.0;
    pub const ROW_MOVE_MS: f32 = 240.0;
    pub const ROW_DISTANCE: f32 = 4.0;
    /// Reduced motion: a plain fade.
    pub const REDUCED_IN_MS: f32 = 150.0;
    pub const REDUCED_OUT_MS: f32 = 120.0;

    pub fn ease(x: f32) -> f32 { bezier(0.2, 0.8, 0.2, 1.0, x) }
    pub fn grow(x: f32) -> f32 { bezier(0.2, 1.15, 0.3, 1.0, x) }
    pub fn shrink(x: f32) -> f32 { bezier(0.6, 0.0, 0.9, 0.6, x) }
    pub fn out(x: f32) -> f32 { bezier(0.4, 0.0, 1.0, 1.0, x) }

    /// How far along an animation of `ms` is after `elapsed` ms (0 to 1).
    pub fn progress(elapsed: f32, ms: f32, delay: f32) -> f32 { if ms <= 0.0 { 1.0 } else { ((elapsed - delay) / ms).clamp(0.0, 1.0) } }

    /// A CSS-style cubic-bezier(x1, y1, x2, y2) easing curve at x.
    pub fn bezier(x1: f32, y1: f32, x2: f32, y2: f32, x: f32) -> f32 {
        let (x1, y1, x2, y2, x) = (x1 as f64, y1 as f64, x2 as f64, y2 as f64, x as f64);
        let coord = |t: f64, a: f64, b: f64| 3.0 * a * t * (1.0 - t) * (1.0 - t) + 3.0 * b * t * t * (1.0 - t) + t * t * t;
        let slope = |t: f64, a: f64, b: f64| 3.0 * a * (1.0 - t) * (1.0 - t) + 6.0 * (b - a) * t * (1.0 - t) + 3.0 * (1.0 - b) * t * t;
        if x <= 0.0 { return 0.0; }
        if x >= 1.0 { return 1.0; }
        // Find t for this x (Newton's method, then bisection if that stalls), then y at t.
        let mut t = x;
        for _ in 0..8 {
            let err = coord(t, x1, x2) - x;
            if err.abs() < 1e-5 { return coord(t, y1, y2) as f32; }
            let d = slope(t, x1, x2);
            if d.abs() < 1e-6 { break; }
            t -= err / d;
        }
        let (mut lo, mut hi) = (0.0, 1.0);
        t = x;
        for _ in 0..30 {
            let v = coord(t, x1, x2);
            if (v - x).abs() < 1e-5 { break; }
            if v < x { lo = t; } else { hi = t; }
            t = (lo + hi) / 2.0;
        }
        coord(t, y1, y2) as f32
    }
}

/// Set the graphics everything is drawn with (once, at start).
pub fn set_gfx(g: Rc<Gfx>) { GFX.with(|x| *x.borrow_mut() = Some(g)); }

/// The graphics (Direct2D, DirectWrite, the compositor).
pub fn gfx() -> Rc<Gfx> { GFX.with(|x| x.borrow().clone()).expect("ui::set_gfx not called") }

pub mod demo;
