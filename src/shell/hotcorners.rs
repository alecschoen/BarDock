//! Hot corners (HotCorners.cs): hold the mouse in a corner of the main screen for a moment to show the desktop,
//! open Task view, search, lock or turn the screen off. Nothing runs unless a corner has something to do: then
//! the pointer is looked at every 100 ms, as the C#'s timer does.

use std::cell::RefCell;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::*;
use windows::Win32::System::Shutdown::LockWorkStation;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use crate::win::{GetCursorPos, KillTimer, PostMessageW, SetTimer};

/// The choices for each corner, for the Settings dropdown.
pub const CHOICES: &[(&str, &str)] = &[
    ("none", "Nothing"),
    ("desktop", "Show desktop"),
    ("taskview", "Task view"),
    ("search", "Search"),
    ("lock", "Lock screen"),
    ("screenoff", "Screen off"),
];

/// How close to the corner pixel counts as in it.
const REACH: i32 = 2;
/// How far to move away before the corner works again.
const REARM: i32 = 20;
const HOLD: Duration = Duration::from_millis(250);
pub(super) const TIMER: usize = 0xC0;

struct Corners { actions: [String; 4], armed: [bool; 4], inside: Option<usize>, since: Instant, running: bool }

thread_local! {
    static C: RefCell<Corners> = RefCell::new(Corners {
        actions: std::array::from_fn(|_| "none".to_string()), armed: [true; 4], inside: None, since: Instant::now(), running: false,
    });
}

fn norm(v: &str) -> String {
    let v = v.trim().to_lowercase();
    if CHOICES.iter().any(|(k, _)| *k == v) { v } else { "none".into() }
}

/// Read the corner settings again; the mouse is only watched while a corner is in use (HotCorners.Apply).
pub fn apply() {
    let s = crate::ui::settings();
    let hwnd = super::window();
    C.with(|c| {
        let mut c = c.borrow_mut();
        c.actions = [norm(&s.corner_top_left), norm(&s.corner_top_right), norm(&s.corner_bottom_left), norm(&s.corner_bottom_right)];
        let any = c.actions.iter().any(|a| a != "none");
        if any && !c.running {
            c.inside = None;
            c.armed = [true; 4];
            c.running = true;
            SetTimer(hwnd, TIMER, 100, None);
        } else if !any && c.running {
            c.running = false;
            let _ = KillTimer(hwnd, TIMER);
        }
    });
}

pub fn stop() {
    C.with(|c| c.borrow_mut().running = false);
    let _ = KillTimer(super::window(), TIMER);
}

/// The 100 ms timer.
pub(super) fn tick() {
    let mut pt = POINT::default();
    if GetCursorPos(&mut pt).is_err() { return; } // e.g. the screen is locked
    let r = super::screens::primary().rcMonitor;
    if r.right - r.left <= 0 || r.bottom - r.top <= 0 { return; }
    let corners = [(r.left, r.top), (r.right - 1, r.top), (r.left, r.bottom - 1), (r.right - 1, r.bottom - 1)];
    let run = C.with(|c| {
        let mut c = c.borrow_mut();
        let mut hit = None;
        for (i, &(cx, cy)) in corners.iter().enumerate() {
            let (dx, dy) = ((pt.x - cx).abs(), (pt.y - cy).abs());
            if dx <= REACH && dy <= REACH { hit = Some(i); }
            // Works again once the mouse has moved well away.
            else if !c.armed[i] && dx.max(dy) >= REARM { c.armed[i] = true; }
        }
        let Some(hit) = hit.filter(|&h| c.actions[h] != "none" && c.armed[h]) else { c.inside = None; return None };
        // Dragging something (a window, a file) into a corner isn't asking for it: start counting after.
        if button_down() { c.inside = None; return None; }
        let now = Instant::now();
        if c.inside != Some(hit) { c.inside = Some(hit); c.since = now; return None; }
        if now - c.since < HOLD { return None; }
        c.armed[hit] = false;
        c.inside = None;
        Some(c.actions[hit].clone())
    });
    if let Some(action) = run {
        if full_screen_in_front() { return; }
        super::later(move || run_action(&action));
    }
}

fn button_down() -> bool {
    // SAFETY: GetAsyncKeyState only takes a key code and returns its state; no pointers involved.
    unsafe { [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON].iter().any(|&k| (GetAsyncKeyState(k.0 as i32) as u16 & 0x8000) != 0) }
}

/// A game, video or presentation is full screen (or Focus/busy mode is on): leave it alone.
fn full_screen_in_front() -> bool {
    // SAFETY: no arguments; the windows crate hands the out value back as the Result.
    match unsafe { SHQueryUserNotificationState() } {
        Ok(s) => s == QUNS_BUSY || s == QUNS_RUNNING_D3D_FULL_SCREEN || s == QUNS_PRESENTATION_MODE,
        Err(_) => false,
    }
}

fn run_action(action: &str) {
    match action {
        "desktop" => super::send_keys(&[VK_LWIN.0, 0x44]),
        "taskview" => super::send_keys(&[VK_LWIN.0, VK_TAB.0]),
        "search" => crate::search::toggle(),
        // SAFETY: LockWorkStation takes nothing and only asks Windows to show the lock screen.
        "lock" => unsafe { if let Err(e) = LockWorkStation() { crate::log(&format!("hot corner lock: {e}")); } },
        // Posted, not sent: a hung window mustn't stall the bar.
        "screenoff" => { let _ = PostMessageW(HWND_BROADCAST, WM_SYSCOMMAND, WPARAM(SC_MONITORPOWER as usize), LPARAM(2)); },
        _ => {}
    }
}
