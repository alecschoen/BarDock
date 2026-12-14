//! Tooltips (the C#'s WPF ToolTips) in BarDock's own look: a small rounded card in the theme's colour, with a
//! soft shadow, just below the pointer.
//!
//! Whatever is under the pointer reports it: `hover(owner, key, text)` whenever that may have changed (the same
//! key again is cheap), `leave(owner)` when nothing with a tip is, and `hide()` on a click, which keeps it away
//! until the pointer goes to something else. Panels do this through `Ui::tip`; the bar calls it itself.
//!
//! Timing is WPF's: it shows after Windows' hover time (400 ms unless changed), at once when another tip was up
//! a moment ago, and stays until the pointer leaves.

use std::cell::RefCell;
use std::time::Instant;

use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::Graphics::Gdi::{MONITORINFO, MONITOR_DEFAULTTONEAREST};
use windows::Win32::UI::WindowsAndMessaging::{SystemParametersInfoW, SPI_GETMOUSEHOVERTIME, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS};

use windows::core::Interface;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;

use crate::gfx::{Canvas, Rgba, TextStyle};

use super::ctx::Ui;
use super::panel::{Opts, Panel, View, Visual};
use crate::win::{GetCursorPos, GetMonitorInfoW, MonitorFromPoint};

/// Room around the card for its shadow (DIPs).
const M: f32 = 12.0;
const PAD_X: f32 = 9.0;
const PAD_Y: f32 = 4.0;
const RADIUS: f32 = 7.0;
const SIZE: f32 = 12.0;
const MAX_W: f32 = 420.0;
/// Below the pointer's tip: about the height of the arrow (WPF puts it under the cursor).
const BELOW: f32 = 20.0;
/// Moving from one tip to another within this, the next shows at once (WPF's BetweenShowDelay).
const BETWEEN_MS: u128 = 100;
const FADE_MS: u32 = 110;

#[derive(Default)]
struct Tip {
    owner: isize,
    key: u64,
    text: String,
    timer: Option<usize>,
    panel: Option<Panel>,
    /// Clicked away: stays hidden until the key changes.
    dismissed: bool,
    /// When the last one went (for BETWEEN_MS).
    gone_at: Option<Instant>,
}

thread_local! { static TIP: RefCell<Tip> = RefCell::new(Tip::default()); }

fn style() -> TextStyle { TextStyle { size: SIZE, wrap: true, ellipsis: false, max_w: Some(MAX_W), ..Default::default() } }

fn hover_ms() -> u32 {
    let mut ms: u32 = 400;
    // SAFETY: SPI_GETMOUSEHOVERTIME writes one UINT to the pointer, which points at `ms`.
    let ok = unsafe { SystemParametersInfoW(SPI_GETMOUSEHOVERTIME, 0, Some(&mut ms as *mut u32 as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) };
    if ok.is_err() || ms == 0 { 400 } else { ms.min(2000) }
}

/// Something with a tip is under the pointer, in `owner`'s window. An empty text counts as none.
pub fn hover(owner: HWND, key: u64, text: &str) {
    if text.is_empty() { return leave(owner); }
    let o = owner.0 as isize;
    let mut show_now = false;
    let mut close: Option<Panel> = None;
    let mut redraw: Option<Panel> = None;
    TIP.with(|t| {
        let mut t = t.borrow_mut();
        if t.owner == o && t.key == key {
            if t.text != text { t.text = text.to_string(); redraw = t.panel; }
            return;
        }
        // Something else: what was up goes, and a tip that was showing lets the next one come at once.
        if let Some(id) = t.timer.take() { super::cancel_after(id); }
        if let Some(p) = t.panel.take() { close = Some(p); t.gone_at = Some(Instant::now()); }
        t.owner = o;
        t.key = key;
        t.text = text.to_string();
        t.dismissed = false;
        if t.gone_at.map(|g| g.elapsed().as_millis() < BETWEEN_MS).unwrap_or(false) { show_now = true; }
        else { t.timer = Some(super::after(hover_ms(), show)); }
    });
    if let Some(p) = close { p.close(); }
    if let Some(p) = redraw { p.invalidate(); }
    if show_now { super::later(show); }
}

/// Whether the tip (or its wait) is `owner`'s.
pub fn owner_is(owner: HWND) -> bool { TIP.with(|t| t.borrow().owner == owner.0 as isize) }

/// Nothing with a tip is under the pointer in `owner`'s window (or the pointer left it).
pub fn leave(owner: HWND) {
    let o = owner.0 as isize;
    let p = TIP.with(|t| {
        let mut t = t.borrow_mut();
        if t.owner != o || (t.key == 0 && t.panel.is_none()) { return None; }
        if let Some(id) = t.timer.take() { super::cancel_after(id); }
        t.owner = 0;
        t.key = 0;
        t.text.clear();
        t.dismissed = false;
        let p = t.panel.take();
        if p.is_some() { t.gone_at = Some(Instant::now()); }
        p
    });
    if let Some(p) = p { p.close(); }
}

/// A click: the tip goes, and stays away while the pointer stays on the same thing.
pub fn hide() {
    let p = TIP.with(|t| {
        let mut t = t.borrow_mut();
        if let Some(id) = t.timer.take() { super::cancel_after(id); }
        t.dismissed = true;
        t.gone_at = None;
        t.panel.take()
    });
    if let Some(p) = p { p.close(); }
}

/// The text to show now (None: nothing).
fn current() -> Option<String> {
    TIP.with(|t| { let t = t.borrow(); (t.key != 0 && !t.dismissed && !t.text.is_empty()).then(|| t.text.clone()) })
}

fn show() {
    TIP.with(|t| t.borrow_mut().timer = None);
    let Some(text) = current() else { return };
    let mut pt = POINT::default();
    if GetCursorPos(&mut pt).is_err() { return; }
    let scale = super::scale_at(pt.x, pt.y);
    let g = super::gfx();
    let mut st = style();
    st.ppd = scale;
    let l = g.text_with(&text, &st);
    let (cw, ch) = (l.width.ceil() + 2.0 * PAD_X, l.height.ceil() + 2.0 * PAD_Y + 1.0);
    let (w, h) = (cw + 2.0 * M, ch + 2.0 * M);
    let px = |v: f32| (v * scale).round() as i32;

    // Below the pointer, left edge at its tip; above it where there's no room, and kept on the screen.
    let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    let _ = GetMonitorInfoW(MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST), &mut mi);
    let r = mi.rcMonitor;
    let mut x = pt.x;
    let mut y = pt.y + px(BELOW);
    if y + px(ch) > r.bottom { y = pt.y - px(ch) - px(4.0); }
    x = x.min(r.right - px(cw) - px(2.0)).max(r.left + px(2.0));
    let o = Opts { x: x - px(M), y: y - px(M), w, h, activate: false, dismiss: false, anchor: None, app_window: false, title: "BarDock tooltip".into(), passive: true };
    let Some(p) = Panel::open(TipView { shadow: None }, o) else { return };
    // Still wanted? (The pointer may have moved on while it opened.)
    let keep = TIP.with(|t| {
        let mut t = t.borrow_mut();
        if t.key != 0 && !t.dismissed && t.panel.is_none() { t.panel = Some(p); true } else { false }
    });
    if !keep { p.close(); }
}

struct TipView { shadow: Option<([f32; 2], ID2D1Bitmap)> }

impl View for TipView {
    fn ui(&mut self, ui: &mut Ui) {
        let Some(text) = current() else { return };
        let t = super::theme();
        let tx = ui.text(&text, &style());
        let (cw, ch) = (tx.width.ceil() + 2.0 * PAD_X, tx.height.ceil() + 2.0 * PAD_Y + 1.0);
        ui.set_size(cw + 2.0 * M, ch + 2.0 * M);
        let a = if super::motion::current() == super::motion::Level::Off { 1.0 } else { ui.tween("fade", 0.0, 1.0, FADE_MS, super::Ease::CubicOut) };
        ui.visual(Visual { opacity: a, ..Default::default() });
        shadow(ui.c, cw, ch, &mut self.shadow);
        ui.c.fill_round(M, M, cw, ch, RADIUS, t.tooltip);
        ui.c.stroke_round(M + 0.5, M + 0.5, cw - 1.0, ch - 1.0, RADIUS - 0.5, 1.0, t.edge);
        ui.c.text(&tx, M + PAD_X, M + PAD_Y, t.fg);
    }
}

/// The soft shadow under the card (a CSS `0 3px 10px rgba(0,0,0,.2)`), made once per size.
fn shadow(c: &Canvas, cw: f32, ch: f32, cache: &mut Option<([f32; 2], ID2D1Bitmap)>) {
    let key = [cw, ch];
    if cache.as_ref().map(|s| s.0 != key).unwrap_or(true) { *cache = shadow_bitmap(c, cw, ch).map(|b| (key, b)); }
    let Some((_, b)) = cache.as_ref() else { return };
    let (ww, wh) = (cw + 2.0 * M, ch + 2.0 * M);
    // SAFETY: plain Direct2D calls on the panel's render target, inside its draw.
    unsafe { c.target().DrawBitmap(b, Some(&D2D_RECT_F { left: 0.0, top: 0.0, right: ww, bottom: wh }), 0.2, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None); }
}

fn shadow_bitmap(c: &Canvas, cw: f32, ch: f32) -> Option<ID2D1Bitmap> {
    let size = D2D_SIZE_F { width: cw + 2.0 * M, height: ch + 2.0 * M };
    let rr = D2D1_ROUNDED_RECT { rect: D2D_RECT_F { left: M + 1.0, top: M + 1.0, right: M + cw - 1.0, bottom: M + ch - 1.0 }, radiusX: RADIUS, radiusY: RADIUS };
    // SAFETY: Direct2D calls on render targets made here; every result is checked.
    unsafe {
        let rt = c.target();
        let shape_rt = rt.CreateCompatibleRenderTarget(Some(&size), None, None, D2D1_COMPATIBLE_RENDER_TARGET_OPTIONS_NONE).ok()?;
        shape_rt.BeginDraw();
        shape_rt.Clear(Some(&D2D1_COLOR_F::default()));
        let black = shape_rt.CreateSolidColorBrush(&Rgba(0, 0, 0, 255).d2d(), None).ok()?;
        shape_rt.FillRoundedRectangle(&rr, &black);
        shape_rt.EndDraw(None, None).ok()?;
        let shape: ID2D1Image = shape_rt.GetBitmap().ok()?.cast().ok()?;
        let out = rt.CreateCompatibleRenderTarget(Some(&size), None, None, D2D1_COMPATIBLE_RENDER_TARGET_OPTIONS_NONE).ok()?;
        let dc: ID2D1DeviceContext = out.cast().ok()?;
        out.BeginDraw();
        out.Clear(Some(&D2D1_COLOR_F::default()));
        let blur = dc.CreateEffect(&CLSID_D2D1GaussianBlur).ok()?;
        blur.SetInput(0, &shape, true);
        let sd: f32 = 3.5;
        let _ = blur.SetValue(D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION.0 as u32, D2D1_PROPERTY_TYPE_FLOAT, &sd.to_le_bytes());
        let img = blur.GetOutput().ok()?;
        dc.DrawImage(&img, Some(&D2D_POINT_2F { x: 0.0, y: 3.0 }), None, D2D1_INTERPOLATION_MODE_LINEAR, D2D1_COMPOSITE_MODE_SOURCE_OVER);
        out.EndDraw(None, None).ok()?;
        out.GetBitmap().ok()
    }
}
