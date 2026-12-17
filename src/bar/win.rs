//! The windows the bar needs to know about (WindowTracker.cs): the app windows, the one in front, and whether the
//! desktop is. They come from the hub, which the dock reads too, so the windows are looked at once for both.

use std::cell::RefCell;
use std::collections::HashMap;

use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use crate::win::version_string;
use crate::win::{GetForegroundWindow, GetWindowRect, IsIconic, SetForegroundWindow, ShowWindowAsync};

pub use crate::hub::AppWindow;

#[derive(Default)]
struct State {
    names: HashMap<String, String>,
}

thread_local! { static ST: RefCell<State> = RefCell::new(State::default()); }

pub fn windows() -> Vec<AppWindow> { crate::hub::windows() }
pub fn foreground() -> Option<AppWindow> { crate::hub::foreground() }
pub fn desktop_in_front() -> bool { crate::hub::desktop_in_front() }
pub fn on_change(f: impl Fn() + 'static) { crate::hub::on_change(f); }
/// Called on every 400 ms look, changed or not (the C#'s Hub raises Changed on each).
pub fn on_tick(f: impl Fn() + 'static) { crate::hub::on_tick(f); }
pub fn start() { crate::hub::start(); }
/// Look again 40 ms from now.
pub fn soon() { crate::hub::soon(); }

pub use crate::win::class_of;

pub fn frame_of(h: HWND) -> RECT {
    let mut r = RECT::default();
    // SAFETY: DWMWA_EXTENDED_FRAME_BOUNDS writes a RECT, and `r` is a local RECT of the size passed.
    unsafe {
        if DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS, &mut r as *mut _ as _, std::mem::size_of::<RECT>() as u32).is_err() {
            let _ = GetWindowRect(h, &mut r);
        }
    }
    r
}

pub fn is_desktop_foreground() -> bool {
    let fg = GetForegroundWindow();
    if fg.is_invalid() { return true; }
    matches!(class_of(fg).as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd")
}

/// The name the bar shows for a window's app (WindowTracker.DisplayName).
pub fn display_name(w: &AppWindow) -> String {
    if w.key.starts_with("uwp:") { return w.title.clone(); }
    let file = std::path::Path::new(&w.exe).file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
    if file.eq_ignore_ascii_case("explorer.exe") { return "File Explorer".into(); }
    if file.eq_ignore_ascii_case("ApplicationFrameHost.exe") { return w.title.clone(); }
    name_of_exe(&w.exe)
}

pub fn name_of_exe(exe: &str) -> String {
    if exe.is_empty() { return "App".into(); }
    if let Some(n) = ST.with(|s| s.borrow().names.get(exe).cloned()) { return n; }
    let stem = std::path::Path::new(exe).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let mut n = version_string(exe, "FileDescription").or_else(|| version_string(exe, "ProductName")).unwrap_or_else(|| stem.clone());
    if n.to_lowercase().ends_with(".exe") { n.truncate(n.len() - 4); }
    if n.chars().count() > 28 { n = stem; }
    ST.with(|s| s.borrow_mut().names.insert(exe.to_string(), n.clone()));
    n
}

/// Any app window on this screen reaches the top of its work area (WindowTracker.AnyTouchesTop).
pub fn any_touches_top(mon: RECT, work: RECT, tol: i32) -> bool {
    windows().iter().any(|w| {
        let f = w.frame;
        !w.minimized && f.right > mon.left && f.left < mon.right && f.bottom > mon.top && f.top < mon.bottom && f.top <= work.top + tol
    })
}

/// Maximized and snapped app windows on the screen `mon` that reach up into the strip above `work`, with the
/// window rectangle each should have to sit below it. Windows fits them itself when Explorer moves the strip,
/// but not always when screens come and go, and then they're left under the bar until moved by hand.
/// Full-screen windows (no sizing frame) are left alone.
pub fn reaching_into_strip(mon: RECT, work: RECT) -> Vec<(HWND, RECT)> {
    windows().into_iter().filter_map(|w| {
        let f = w.frame;
        let cx = f.left + (f.right - f.left) / 2;
        if w.minimized || cx < mon.left || cx >= mon.right || f.top >= work.top || f.bottom <= work.top { return None; }
        let zoomed = crate::win::IsZoomed(w.hwnd).as_bool();
        // SAFETY: a window handle in, a BOOL out (Windows checks the handle).
        if !zoomed && !unsafe { IsWindowArranged(w.hwnd) }.as_bool() { return None; }
        // SAFETY: as above; GWL_STYLE is a plain long.
        let style = WINDOW_STYLE(unsafe { GetWindowLongW(w.hwnd, GWL_STYLE) } as u32);
        if !style.contains(WS_THICKFRAME) { return None; }
        let mut r = RECT::default();
        GetWindowRect(w.hwnd, &mut r).ok()?;
        // Where its visible frame should be: the work area when maximized, else its own sides from the strip down.
        let t = if zoomed { work } else { RECT { top: work.top, bottom: f.bottom.min(work.bottom), ..f } };
        if t.bottom - t.top < 100 { return None; }
        // The window rectangle is wider than the frame by its invisible borders: keep those as they are.
        Some((w.hwnd, RECT { left: t.left - (f.left - r.left), top: t.top - (f.top - r.top), right: t.right + (r.right - f.right), bottom: t.bottom + (r.bottom - f.bottom) }))
    }).collect()
}

/// Bring a window to the front (Native.Activate). Async calls only: a hung app must never freeze the bar.
pub fn activate(h: HWND) {
    // SAFETY: these take only handles and thread ids, which Windows checks, and the input queues borrowed with
    // AttachThreadInput are given back before returning.
    unsafe {
        if IsIconic(h).as_bool() { let _ = ShowWindowAsync(h, SW_RESTORE); }
        if SetForegroundWindow(h).as_bool() && GetForegroundWindow() == h { return; }
        // The "foreground lock": borrowing the active window's input queue for a moment lifts it.
        let fg = GetForegroundWindow();
        let me = GetCurrentThreadId();
        let other = if fg.is_invalid() { 0 } else { GetWindowThreadProcessId(fg, None) };
        let attached = other != 0 && other != me && windows::Win32::System::Threading::AttachThreadInput(me, other, true).as_bool();
        let _ = BringWindowToTop(h);
        let _ = SetForegroundWindow(h);
        if attached { let _ = windows::Win32::System::Threading::AttachThreadInput(me, other, false); }
    }
}
