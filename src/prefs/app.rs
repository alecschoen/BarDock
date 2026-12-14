//! App.cs's lifecycle: one copy at a time, start with Windows (the "BarDock" value under HKCU's Run key), restart
//! and quit.

use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::System::Registry::*;
use windows::Win32::System::Threading::*;
use crate::win::{PostQuitMessage, ShellExecuteW};
use windows::core::h;

/// The version this port matches (BarDock.csproj's <Version>): major, minor, build.
/// This build's version (Cargo.toml's, or BDRS_VERSION at build time: see build.rs).
pub const VERSION: (u32, u32, u32) = parse_version(env!("BDRS_VERSION"));

const fn parse_version(s: &str) -> (u32, u32, u32) {
    let b = s.as_bytes();
    let mut n = [0u32; 3];
    let (mut i, mut k) = (0, 0);
    while i < b.len() {
        if b[i] == b'.' { k += 1; } else { n[k] = n[k] * 10 + (b[i] - b'0') as u32; }
        i += 1;
    }
    (n[0], n[1], n[2])
}

const RUN_KEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const RUN_VALUE: PCWSTR = w!("BarDock");

thread_local! {
    static MUTEX: std::cell::Cell<HANDLE> = const { std::cell::Cell::new(HANDLE(std::ptr::null_mut())) };
}

/// Program.Main's single instance: true if this is the only copy running (keep going), false if another is (quit).
/// After a restart (`--restarted`) it waits up to 10 s for the old copy to finish quitting.
/// The mutex is the C# BarDock's own, so the two never run at once: both hide the taskbar and share its saved
/// state, settings.json and the Run key. A second start says why it leaves, since the one running may be the other
/// build.
pub fn single_instance() -> bool {
    let restarted = std::env::args().any(|a| a == "--restarted");
    // SAFETY: the mutex name is a w!() literal and `m` is the handle just made, kept in MUTEX until release_instance closes it; the message box has only literal strings and no owner.
    unsafe {
        let Ok(m) = CreateMutexW(None, false, w!("BarDock.SingleInstance")) else { return true };
        MUTEX.with(|c| c.set(m));
        match WaitForSingleObject(m, if restarted { 10_000 } else { 0 }) {
            WAIT_OBJECT_0 => true,
            // The previous copy crashed holding it: it's ours now.
            WAIT_ABANDONED => true,
            _ => {
                if !restarted {
                    use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONINFORMATION, MB_OK};
                    MessageBoxW(None,
                        w!("BarDock is already running.\n\nTo switch, quit the running one first: right-click the bar and choose Quit BarDock. Then start this one again."),
                        w!("BarDock"), MB_OK | MB_ICONINFORMATION);
                }
                false
            }
        }
    }
}

/// Let the next copy start (at quit).
#[allow(dead_code)] // for the bar menu's Quit and Restart
pub fn release_instance() {
    let m = MUTEX.with(|c| c.replace(HANDLE(std::ptr::null_mut())));
    // SAFETY: `m` is the mutex single_instance made and stored; taking it out of MUTEX first means it's released and closed only once.
    if !m.is_invalid() && !m.0.is_null() { unsafe { let _ = ReleaseMutex(m); let _ = CloseHandle(m); } }
}

/// App.StartsWithWindows: whether the Run key has BarDock's value.
pub fn starts_with_windows() -> bool {
    // SAFETY: `k` is a local the open fills in and it's closed once, on the only path where it was opened; the key and value names are w!() constants.
    unsafe {
        let mut k = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, RUN_KEY, 0, KEY_READ, &mut k).is_err() { return false; }
        let ok = RegQueryValueExW(k, RUN_VALUE, None, None, None, None).is_ok();
        let _ = RegCloseKey(k);
        ok
    }
}

/// Set or clear BarDock's value under the Run key: the exe's path in quotes.
pub fn set_starts_with_windows(on: bool) -> Result<(), String> {
    // SAFETY: `k` is a local the create fills in and it's closed once after; `bytes` views `v`, a live Vec of u16, as exactly its v.len() * 2 bytes (u8 has no alignment needs), and REG_SZ data is that string with its 0.
    unsafe {
        let mut k = HKEY::default();
        RegCreateKeyExW(HKEY_CURRENT_USER, RUN_KEY, 0, None, REG_OPTION_NON_VOLATILE, KEY_WRITE, None, &mut k, None).ok().map_err(|e| e.message())?;
        let r = if on {
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            let v: Vec<u16> = format!("\"{}\"", exe.display()).encode_utf16().chain([0]).collect();
            let bytes = std::slice::from_raw_parts(v.as_ptr() as *const u8, v.len() * 2);
            RegSetValueExW(k, RUN_VALUE, 0, REG_SZ, Some(bytes)).ok().map_err(|e| e.message())
        } else {
            match RegDeleteValueW(k, RUN_VALUE) { e if e == ERROR_FILE_NOT_FOUND => Ok(()), e => e.ok().map_err(|e| e.message()) }
        };
        let _ = RegCloseKey(k);
        r
    }
}

/// App.Quit: end the message loop (main then gives the taskbar back and everything closes).
#[allow(dead_code)] // the bar menu's Quit
pub fn quit() {
    crate::log("quitting: Quit BarDock was chosen");
    crate::ask_quit();
    crate::ui::later(|| PostQuitMessage(0));
}

/// App.Restart: quit, and start this exe again with --restarted (it waits for this copy to let go first).
#[allow(dead_code)] // the bar menu's Restart
pub fn restart() { restart_exe(None) }

/// The exe to start once this copy has shut down (Restart).
static RESTART_INTO: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// Restart into `exe` (after an update the running one has been renamed): quit as Quit does, and start the new
/// copy once everything here is torn down (`finish`), as App.Restart does. Starting it earlier had the new copy
/// find its shortcuts still taken by this one.
#[allow(dead_code)] // restart(), and an installed update
pub fn restart_exe(exe: Option<String>) {
    let exe = exe.or_else(|| std::env::current_exe().ok().map(|p| p.display().to_string()));
    crate::log("quitting: Restart BarDock was chosen");
    if let Ok(mut r) = RESTART_INTO.lock() { *r = exe; }
    crate::ask_quit();
    crate::ui::later(|| PostQuitMessage(0));
}

/// The last thing main does: start the next copy if Restart was chosen. It waits (`--restarted`, up to 10 s) for
/// this process to be gone, which is when Windows lets go of the single-instance mutex and the shortcuts.
pub fn finish() {
    let exe = RESTART_INTO.lock().ok().and_then(|mut r| r.take());
    if let Some(exe) = exe {
        if let Err(e) = std::process::Command::new(&exe).arg("--restarted").spawn() { crate::log(&format!("restart: {e}")); }
    }
}

/// Open a web address or a file with what Windows opens it with.
pub fn shell_open(target: &str) {
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let target = HSTRING::from(target);
    crate::sys::work::on_shell_thread(move || { ShellExecuteW(None, Some(h!("open")), &target, None, None, SW_SHOWNORMAL); });
}

/// Run a program with arguments (notepad on the settings file).
pub fn run(exe: &str, args: &str) {
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let (exe, args) = (HSTRING::from(exe), HSTRING::from(args));
    crate::sys::work::on_shell_thread(move || { ShellExecuteW(None, Some(h!("open")), &exe, Some(&args), None, SW_SHOWNORMAL); });
}
