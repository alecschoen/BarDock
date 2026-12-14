//! The notification-area icons, hosted the way BarDock's TrayHost does (ManagedShell's tray, done natively in
//! `shell::trayhost`), plus Screens, the taskbar hider, the AppBar, hotkeys, hot corners and virtual desktops in
//! `src/shell/*`.
//! The bar draws the icons from `icons()` and passes clicks to `click`, the pointer to `hover`/`mouse_move`,
//! and the chevron to `toggle_card`.
#![allow(dead_code)]

use std::rc::Rc;

use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Gdi::{MONITORINFO, MONITOR_DEFAULTTONEAREST};
use windows::Win32::Foundation::POINT;

use crate::shell::trayhost::{self, Button, Shown};
use crate::win::{GetMonitorInfoW, MonitorFromPoint};

#[derive(Clone)]
pub struct TrayIcon {
    /// Stays the same across restarts (the icon's GUID, or the exe's path and the icon's id).
    pub key: String,
    /// The app's tooltip (may have several lines).
    pub tip: String,
    pub icon: Option<Rc<crate::gfx::Icon>>,
    pub pinned: bool,
    /// What to call it: the tooltip's first line, else the exe's description (TrayHost.Name).
    pub name: String,
}

fn icon(s: Shown) -> TrayIcon { TrayIcon { key: s.key, tip: s.title, icon: s.icon, pinned: s.pinned, name: s.name } }

/// The icons that sit in the bar, in your order (TrayHost.Pinned).
pub fn icons() -> Vec<TrayIcon> { trayhost::pinned().into_iter().map(icon).collect() }

/// The rest, shown only in the Background apps card (TrayHost.Others).
pub fn others() -> Vec<TrayIcon> { trayhost::others().into_iter().map(icon).collect() }

/// How many background apps there are (the bar shows the chevron when there are any).
pub fn count() -> usize { trayhost::pinned().len() + trayhost::others().len() }

/// The bottom of the bar on the screen at `rect`, if the bar keeps a strip there (the work area starts below it).
fn bar_bottom_at(rect: RECT) -> i32 {
    let m = MonitorFromPoint(POINT { x: (rect.left + rect.right) / 2, y: (rect.top + rect.bottom) / 2 }, MONITOR_DEFAULTTONEAREST);
    let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    if GetMonitorInfoW(m, &mut mi).as_bool() { mi.rcWork.top.max(rect.bottom) } else { rect.bottom }
}

/// button: 0 left, 1 right, 2 middle; rect: the icon on screen (pixels). The app's menu opens below the bar.
pub fn click(key: &str, button: u8, rect: RECT) { click_below(key, button, rect, bar_bottom_at(rect)); }

/// `click`, with the bar's bottom edge given (pixels).
pub fn click_below(key: &str, button: u8, rect: RECT, bar_bottom: i32) {
    let b = match button { 1 => Button::Right, 2 => Button::Middle, _ => Button::Left };
    let scale = crate::ui::scale_at((rect.left + rect.right) / 2, (rect.top + rect.bottom) / 2);
    trayhost::click(key, b, rect, bar_bottom, scale);
}

/// The pointer came onto (`enter`) or left an icon in the bar (some apps show their own tooltip or panel).
pub fn hover(key: &str, enter: bool, rect: RECT) { trayhost::hover(key, enter, rect); }

/// The pointer moved over an icon in the bar.
pub fn mouse_move(key: &str) { trayhost::mouse_move(key); }

/// Called when the icons change (the bar redraws).
pub fn on_change(f: impl Fn() + 'static) { trayhost::on_change(f); }

/// The chevron: open the Background apps card with its top-right corner at (right_px, top_px), or close it.
/// Runs after the current pass: a panel can't be made while another one is drawing (composition allows one
/// drawing at a time), so this is safe to call from a panel's `ui`.
pub fn toggle_card(right_px: i32, top_px: i32) {
    crate::ui::later(move || {
        let scale = crate::ui::scale_at(right_px - 1, top_px);
        crate::shell::traycard::toggle(right_px, top_px, scale);
    });
}

pub fn card_open() -> bool { crate::shell::traycard::is_open() }
