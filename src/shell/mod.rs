//! BarDock's place in the Windows shell.
//!
//! - `trayhost`: the notification area, hosted natively the way ManagedShell does it (TrayHost.cs); the bar uses
//!   it through `crate::tray`.
//! - `traymenu`, `traycard`: an app's own tray menu shown in glass (TrayMenu.cs), and the Background apps card
//!   (TrayCard.cs).
//! - `taskbar`: hiding the Windows taskbar (TaskbarHider.cs).
//! - `hotkeys`, `hotcorners`, `mousehook`, `vdesk` (VirtualDesktop.cs and VirtualDesktops), `screens`.
//!
//! main.rs calls `start()` before it makes the bar (the tray goes first: it asks every app to send its icon
//! again), `hide_taskbar()` once the bar is up, and `stop()` when the app ends.
#![allow(dead_code)]

pub mod demo;
pub mod hotcorners;
pub mod hotkeys;
pub mod mousehook;
pub mod screens;
pub mod taskbar;
pub mod traycard;
pub mod trayhost;
pub mod traymenu;
pub mod vdesk;

use std::cell::Cell;

use windows::core::w;
use windows::Win32::Foundation::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use crate::win::{PostMessageW, PostQuitMessage, RegisterWindowMessageW, SendInput};
use windows::core::h;

/// Wakes the message loop so `ui::later` work runs (see `later`).
const WM_WAKE: u32 = WM_APP + 0x5E1;
/// The tray's icons changed: tell the bar (TrayHost.Queue's BeginInvoke).
pub(crate) const WM_TRAY_CHANGED: u32 = WM_APP + 0x5E2;

thread_local! {
    static WINDOW: Cell<HWND> = Cell::new(HWND::default());
    static TASKBAR_CREATED: Cell<u32> = const { Cell::new(0) };
    static EXPLORER: Cell<HWND> = Cell::new(HWND::default());
    static RESTARTED: std::cell::RefCell<Vec<std::rc::Rc<dyn Fn()>>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Explorer restarted (its taskbar is new): the shell has hidden the new taskbar again; the bar should reserve its
/// strip again (TopBar.ResetAppBar), as App.OnExplorerRestarted does.
pub fn on_explorer_restarted(f: impl Fn() + 'static) { RESTARTED.with(|r| r.borrow_mut().push(std::rc::Rc::new(f))); }

/// Someone announced a new taskbar (Explorer, or BarDock's own tray). Act only when Explorer's taskbar is new.
fn taskbar_created() {
    let now = taskbar::explorer_tray();
    if now.is_invalid() || EXPLORER.with(|e| e.replace(now)) == now { return; }
    crate::log("shell: Explorer restarted");
    // From the settings, not from whether it's hidden now: when Explorer wasn't running at start, nothing was.
    if crate::ui::settings().hide_taskbar { taskbar::start(); }
    for f in RESTARTED.with(|r| r.borrow().clone()) { f(); }
}

/// The shell's own message window (shortcuts, timers, waking the loop). Made on first use.
pub fn window() -> HWND {
    let h = WINDOW.with(|w| w.get());
    if !h.is_invalid() { return h; }
    // SAFETY: `proc` has the window-procedure signature and lives for the whole program; the class and window names
    // are static wide strings, and the module handle is our own exe's.
    unsafe {
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32, lpfnWndProc: Some(proc), hInstance: hinst.into(),
            lpszClassName: w!("BarDockRsShell"), ..Default::default()
        };
        RegisterClassExW(&wc);
        // A hidden top-level window rather than a message-only one: broadcasts (TaskbarCreated) reach it.
        let h = CreateWindowExW(WS_EX_TOOLWINDOW, w!("BarDockRsShell"), w!("BarDock-rs shell"), WS_POPUP, 0, 0, 0, 0, None, None, hinst, None)
            .unwrap_or_else(|e| { crate::log(&format!("shell: no window: {e}")); HWND::default() });
        TASKBAR_CREATED.with(|t| t.set(RegisterWindowMessageW(h!("TaskbarCreated"))));
        WINDOW.with(|w| w.set(h));
        h
    }
}

/// Run `f` from the message loop, soon. Callbacks from Windows (hooks, messages sent by other apps) arrive while
/// the loop waits inside GetMessage, which doesn't return for them; this posts a message so it does, and
/// `ui::run_later` runs `f` straight after.
pub fn later(f: impl FnOnce() + 'static) {
    crate::ui::later(f);
    let _ = PostMessageW(window(), WM_WAKE, WPARAM(0), LPARAM(0));
}

const MODAL_TIMER: usize = 0xC3;

/// Run `f`, which has a message loop of its own until it returns (dragging a file, a folder picker): meanwhile
/// what `ui::later` queues still runs (the volume keys, work that finished) and the watchdog knows the app is
/// fine, from a timer that loop dispatches.
pub fn modal<T>(f: impl FnOnce() -> T) -> T {
    let h = window();
    let _ = crate::win::SetTimer(h, MODAL_TIMER, 100, None);
    let r = f();
    let _ = crate::win::KillTimer(h, MODAL_TIMER);
    crate::watchdog::beat();
    r
}

/// Press and release keys together, as Native.SendKeys (e.g. Win+D).
pub fn send_keys(keys: &[u16]) {
    let key = |vk: u16, up: bool| {
        let mut flags = if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) };
        if vk == VK_LEFT.0 || vk == VK_RIGHT.0 || vk == VK_LWIN.0 { flags |= KEYEVENTF_EXTENDEDKEY; }
        INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VIRTUAL_KEY(vk), dwFlags: flags, ..Default::default() } } }
    };
    let mut inputs: Vec<INPUT> = keys.iter().map(|&k| key(k, false)).collect();
    inputs.extend(keys.iter().rev().map(|&k| key(k, true)));
    SendInput(&inputs);
}

/// At start, before the bar is made: host the tray (if the settings want it) and watch the hot corners.
pub fn start() {
    window();
    EXPLORER.with(|e| e.set(taskbar::explorer_tray()));
    let s = crate::ui::settings();
    if s.tray { trayhost::start(); }
    hotcorners::apply();
    if std::env::var("BDRS_DEMO").as_deref() == Ok("tray") { crate::log("shell: tray demo"); }
}

/// Once the bar is up: hide the Windows taskbar if the settings say so, or put back one an earlier run that was
/// killed left hidden (App.OnStartup).
pub fn hide_taskbar() {
    if crate::ui::settings().hide_taskbar { taskbar::start(); }
    else if taskbar::has_saved_state() { taskbar::restore_soon(); }
}

/// The settings changed (App.ApplyLive's part for the shell): the tray, the taskbar, the corners.
pub fn apply() {
    let s = crate::ui::settings();
    if s.hide_taskbar && !taskbar::is_active() { taskbar::start(); }
    else if !s.hide_taskbar && taskbar::is_active() { taskbar::stop(); }
    if s.tray != trayhost::running() { if s.tray { trayhost::start() } else { trayhost::stop() } }
    hotcorners::apply();
}

/// When the app ends: hand the tray icons back and give the taskbar back.
pub fn stop() {
    traycard::close();
    hotcorners::stop();
    trayhost::stop();
    taskbar::stop();
    crate::log("shell: stopped, taskbar back");
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_WAKE => LRESULT(0),
        WM_TRAY_CHANGED => { trayhost::flush(); LRESULT(0) }
        WM_TIMER => {
            match wp.0 {
                hotcorners::TIMER => hotcorners::tick(),
                taskbar::TIMER => taskbar::tick(),
                trayhost::MONITOR_TIMER => trayhost::monitor_tick(),
                MODAL_TIMER => { crate::watchdog::beat(); crate::ui::run_later(); }
                _ => {}
            }
            LRESULT(0)
        }
        hotkeys::WM_HOTKEY => { hotkeys::pressed(wp.0 as i32); LRESULT(0) }
        // Logging off or shutting down: give the taskbar back now, as the process ends without a Quit
        // (App's SessionEnding).
        // An installer or an update closing apps (Restart Manager, ENDSESSION_CLOSEAPP) is a quit like any other.
        WM_ENDSESSION => {
            if wp.0 != 0 {
                trayhost::stop();
                taskbar::stop();
                if lp.0 as u32 & 0x1 != 0 { // ENDSESSION_CLOSEAPP
                    crate::log("quitting: Windows is closing apps (an installer or an update)");
                    crate::ask_quit();
                    PostQuitMessage(0);
                } else {
                    crate::log("session ending: tray icons and taskbar back");
                }
            }
            LRESULT(0)
        }
        // Asked to quit (an installer, an update, a test): end the way Quit does, giving the taskbar and the tray
        // icons back.
        WM_CLOSE => {
            crate::log("quitting: asked to close from outside (Windows' \"not responding\" box, Task Manager, an installer)");
            crate::ask_quit();
            PostQuitMessage(0);
            LRESULT(0)
        }
        // Windows' colours, mode, accent or wallpaper changed: BarDock follows them (App's UserPreferenceChanged).
        WM_SETTINGCHANGE | WM_SYSCOLORCHANGE | WM_THEMECHANGED | WM_DWMCOLORIZATIONCOLORCHANGED => {
            crate::prefs::windows_look_changed();
            // SAFETY: passes on exactly the message and parameters Windows gave this window procedure, unchanged.
            unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
        }
        _ if msg != 0 && msg == TASKBAR_CREATED.with(|t| t.get()) => { later(taskbar_created); LRESULT(0) }
        // SAFETY: passes on exactly the message and parameters Windows gave this window procedure, unchanged.
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}
