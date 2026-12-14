//! Hides the Windows taskbar (TaskbarHider.cs): switch it to auto-hide (so maximized windows use the full height),
//! then hide its windows, and keep them hidden because Explorer shows them again now and then (every 800 ms, as
//! the C#'s timer). The original auto-hide setting is written to a file first, so it can be restored even after
//! a crash (`restore`, or BarDock's `--restore-taskbar`).

use std::cell::Cell;

use windows::Win32::Foundation::*;
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use crate::win::{FindWindowExW, IsWindowVisible, KillTimer, RegisterWindowMessageW, SHAppBarMessage, SetTimer, ShowWindowAsync};
use windows::core::h;

pub(super) const TIMER: usize = 0xC1;

thread_local! {
    static ACTIVE: Cell<bool> = const { Cell::new(false) };
    static TRAY: Cell<HWND> = Cell::new(HWND::default());
}

fn state_file() -> String { format!("{}\\taskbar-state.txt", crate::settings::Settings::folder()) }

/// Explorer's taskbar window. BarDock hosts a tray window with the same class name, so skip our own, and any
/// other app's that isn't the shell's (another shell replacement, or a copy of BarDock that hasn't gone yet:
/// messages forwarded to one of those went nowhere, or waited on it for ever).
pub fn explorer_tray() -> HWND {
    // SAFETY: handles and plain values only (Windows checks a handle; a stale one fails); the process id out
    // parameters are locals that outlive each call, and the class name is a static wide string.
    unsafe {
        let me = GetCurrentProcessId();
        let mut shell = 0;
        let desktop = GetShellWindow();
        if !desktop.is_invalid() { GetWindowThreadProcessId(desktop, Some(&mut shell)); }
        let mut h = HWND::default();
        loop {
            h = FindWindowExW(None, h, Some(h!("Shell_TrayWnd")), None).unwrap_or_default();
            if h.is_invalid() { return HWND::default(); }
            let mut pid = 0;
            GetWindowThreadProcessId(h, Some(&mut pid));
            if pid != me && (shell == 0 || pid == shell) { return h; }
        }
    }
}

/// The taskbar this hider is hiding (a new one means Explorer restarted).
pub fn tray() -> HWND { TRAY.with(|t| t.get()) }

pub fn is_active() -> bool { ACTIVE.with(|a| a.get()) }

/// Hide the taskbar (TaskbarHider.Start).
/// Asks Explorer about the taskbar's auto-hide, one question after another: Explorer just restarted, or busy, can
/// take seconds to answer, and the UI thread shouldn't wait for that.
static EXPLORER: crate::sys::work::Lane = crate::sys::work::Lane::new("BarDock taskbar", false);

pub fn start() {
    let tray = explorer_tray();
    TRAY.with(|t| t.set(tray));
    if tray.is_invalid() { crate::log("taskbar: Shell_TrayWnd not found"); return; }
    let t = tray.0 as isize;
    crate::sys::work::run_on(&EXPLORER, move || {
        let tray = HWND(t as _);
        let state = get_state(tray);
        let file = state_file();
        if !std::path::Path::new(&file).exists() {
            let _ = std::fs::create_dir_all(crate::settings::Settings::folder());
            let _ = std::fs::write(&file, state.to_string());
        }
        set_state(tray, state | ABS_AUTOHIDE);
    }, |_| {});
    ACTIVE.with(|a| a.set(true));
    hide_all();
    SetTimer(super::window(), TIMER, 800, None);
}

/// True when an earlier run hid the taskbar and never put it back.
pub fn has_saved_state() -> bool { std::path::Path::new(&state_file()).exists() }

/// Give the taskbar back (TaskbarHider.Stop).
/// Waits up to 2 s for Explorer (this runs when quitting, where the taskbar must be back before the app goes).
pub fn stop() {
    if !ACTIVE.with(|a| a.replace(false)) { return; }
    let _ = KillTimer(super::window(), TIMER);
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    // After whatever start() still has queued, so the auto-hide it sets can't land after this puts it back.
    crate::sys::work::run_on(&EXPLORER, move || { restore(); let _ = tx.send(()); }, |_| {});
    if rx.recv_timeout(std::time::Duration::from_secs(2)).is_err() { crate::log("taskbar: Explorer didn't answer in 2 s"); }
}

/// An earlier run left the taskbar hidden: give it back, without waiting for Explorer.
pub fn restore_soon() { crate::sys::work::run_on(&EXPLORER, restore, |_| {}); }

/// The app is ending without a Quit (a crash, a hang): the taskbar back, and if BarDock was hosting the tray, the
/// apps asked for their icons again once this process is gone (asked now, they'd give them to its tray window).
pub fn restore_dying() {
    restore();
    if super::trayhost::window_up() {
        let pid = std::process::id().to_string();
        let started = std::env::current_exe().and_then(|exe| std::process::Command::new(exe).args(["--tray-back", &pid]).spawn());
        if let Err(e) = started { crate::log(&format!("taskbar: couldn't ask for the tray icons back: {e}")); }
    }
}

/// `--tray-back <pid>`: once that process has ended (or after 30 s), ask every app to give its tray icon to
/// Explorer again.
pub fn tray_back_after(pid: u32) {
    use windows::Win32::System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE};
    // SAFETY: plain values only; the handle is ours and closed after the wait. The broadcast carries no pointers and
    // the message name is a static wide string.
    unsafe {
        if let Ok(p) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
            WaitForSingleObject(p, 30_000);
            let _ = CloseHandle(p);
        }
        let msg = RegisterWindowMessageW(h!("TaskbarCreated"));
        let _ = SendNotifyMessageW(HWND_BROADCAST, msg, WPARAM(0), LPARAM(0));
    }
}

/// Show the taskbar again and put back the auto-hide setting it had before.
pub fn restore() {
    // SAFETY: handles and plain values only (Windows checks a handle; a stale one fails); the message name is a
    // static wide string.
    unsafe {
        // If BarDock was hosting the tray icons, ask every app to give its icon back to Explorer. Not while our tray
        // window is still up: they'd find that one and give the icons to it again.
        if !super::trayhost::window_up() {
            let msg = RegisterWindowMessageW(h!("TaskbarCreated"));
            let _ = SendNotifyMessageW(HWND_BROADCAST, msg, WPARAM(0), LPARAM(0));
        }
        let tray = explorer_tray();
        if tray.is_invalid() { return; }
        let file = state_file();
        let original = std::fs::read_to_string(&file).ok().and_then(|s| s.trim().parse::<u32>().ok());
        set_state(tray, original.unwrap_or_else(|| get_state(tray) & !(ABS_AUTOHIDE as u32)));
        for h in taskbar_windows() { let _ = ShowWindowAsync(h, SW_SHOWNOACTIVATE); }
        let _ = std::fs::remove_file(&file);
    }
}

/// The 800 ms timer.
pub(super) fn tick() { hide_all(); }

fn hide_all() {
    for h in taskbar_windows() {
        if IsWindowVisible(h).as_bool() { let _ = ShowWindowAsync(h, SW_HIDE); }
    }
}

fn taskbar_windows() -> Vec<HWND> {
    let mut v = Vec::new();
    let tray = explorer_tray();
    if !tray.is_invalid() { v.push(tray); }
    let mut after = HWND::default();
    loop {
        after = FindWindowExW(None, after, Some(h!("Shell_SecondaryTrayWnd")), None).unwrap_or_default();
        if after.is_invalid() { break; }
        v.push(after);
    }
    v
}

fn get_state(tray: HWND) -> u32 {
    let mut abd = APPBARDATA { cbSize: std::mem::size_of::<APPBARDATA>() as u32, hWnd: tray, ..Default::default() };
    SHAppBarMessage(ABM_GETSTATE, &mut abd) as u32
}

fn set_state(tray: HWND, state: u32) {
    let mut abd = APPBARDATA { cbSize: std::mem::size_of::<APPBARDATA>() as u32, hWnd: tray, lParam: LPARAM(state as isize), ..Default::default() };
    SHAppBarMessage(ABM_SETSTATE, &mut abd);
}
