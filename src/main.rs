#![windows_subsystem = "windows"]
//! BarDock: a top bar and a dock for Windows 11. Since 0.17 it's this Rust program; up to 0.16 it was C# and WPF,
//! and the comments still name the C# classes a piece came from (TopBar.cs and so on). It reads and writes the
//! same settings.json.

mod audio;
mod bar;
mod compdock;
mod dock;
mod gfx;
mod icons;
mod path;
mod settings;
mod accent;
mod theme;
mod sys;
mod cc;
mod search;
mod prefs;
mod tray;
mod shell;
mod hub;
mod ui;
mod watchdog;
mod win;


use windows::Win32::System::Com::*;
use windows::Win32::System::WinRT::*;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use gfx::Gfx;
use crate::win::{CoInitializeEx, GetLocalTime, IsWindowVisible, ShowWindow};

fn main() {
    // SAFETY: this is the UI thread's one entry point: the DPI awareness and the dispatcher queue are set once, before any window exists, from locals (the options struct carries its own size); `_queue` keeps the controller alive for the whole loop, and `msg` is a local MSG that Get/PeekMessageW fill before it is dispatched.
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        // Keep the process's multithreaded apartment up for good: watchers (Bluetooth, sound) are made on short-lived
        // work threads, and when the last such thread ends Windows would take the apartment, and them, down.
        let _ = windows::Win32::System::Com::CoIncrementMTAUsage();
        let _ = log_path();
        // App.cs: `--restore-taskbar` only gives the taskbar back (after a crash left it hidden).
        if std::env::args().any(|a| a.eq_ignore_ascii_case("--restore-taskbar")) { shell::taskbar::restore(); return; }
        // `--tray-back <pid>`: a copy that crashed or hung was hosting the tray; see taskbar::restore_dying.
        let args: Vec<String> = std::env::args().collect();
        if let Some(pid) = args.iter().position(|a| a == "--tray-back").and_then(|i| args.get(i + 1)).and_then(|p| p.parse().ok()) {
            shell::taskbar::tray_back_after(pid);
            return;
        }
        // One BarDock at a time (App.cs): a second start just leaves.
        if !prefs::app::single_instance() { return; }
        // A crash gives the taskbar back first, as App.cs's UnhandledException does (release builds abort on a
        // panic, so nothing else runs after it). This is the only hook: it logs where the panic was.
        let prev = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |i| { log(&format!("panic: {i}")); shell::taskbar::restore_dying(); prev(i); }));
        // Composition needs a dispatcher queue on this thread.
        let _queue = CreateDispatcherQueueController(DispatcherQueueOptions {
            dwSize: std::mem::size_of::<DispatcherQueueOptions>() as u32,
            threadType: DQTYPE_THREAD_CURRENT,
            apartmentType: DQTAT_COM_STA,
        })
        .expect("dispatcher queue");

        let gfx = std::rc::Rc::new(Gfx::new().expect("graphics"));
        ui::set_gfx(gfx.clone());
        bar::rt::init();
        let ui_settings = std::rc::Rc::new(settings::Settings::load());
        let first_theme = theme::Theme::new(&ui_settings);
        prefs::remember_look(&ui_settings, &first_theme);
        ui::set_theme(std::rc::Rc::new(first_theme));
        ui::set_settings(ui_settings);
        shell::start();
        log(&format!("started: BarDock (Rust) {}.{}.{} build {}{}", prefs::app::VERSION.0, prefs::app::VERSION.1, prefs::app::VERSION.2,
            env!("BDRS_COMMIT"), if std::env::args().any(|a| a == "--restarted") { ", after Restart" } else { "" }));
        // Windows draws the glass solid while transparency effects are off (Energy saver turns them off too).
        {
            let tr = settings::reg_dword_hkcu(windows::core::h!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"), windows::core::h!("EnableTransparency"));
            log(&format!("glass: transparency effects {}, energy saver {}, blur setting {}",
                match tr { Some(0) => "off", Some(_) => "on", None => "unknown" }, if sys::ctl::energy_saver() { "on" } else { "off" }, if ui::settings().blur { "on" } else { "off" }));
        }
        watchdog::start(shell::window());
        search::init();
        // The Windows taskbar makes way, as with BarDock's "Hide the Windows taskbar".
        shell::hide_taskbar();
        bar::start();
        dock::start();
        if std::env::var("BDRS_DEMO").map(|v| !v.is_empty()).unwrap_or(false) { ui::demo::open(); }
        prefs::start();
        test_faults();

        // The message loop: sleeps until something happens, and runs frames in step with the screen only while the
        // dock animates.
        let mut msg = MSG::default();
        let mut flood = Flood::default();
        'outer: loop {
            watchdog::beat();
            let dock_anim = dock::animating();
            let bar_anim = bar::busy();
            if dock_anim || bar_anim || ui::busy() {
                // At most this many messages between two frames: a flood of posted messages must not keep the
                // frame from being drawn (nor hold back WM_QUIT, which only comes once the queue is empty).
                let mut n = 0;
                while n < 500 && PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    if msg.message == WM_QUIT { break 'outer; }
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                    ui::run_later();
                    n += 1;
                }
                flood.count(n, &msg);
                if QUIT_ASKED.load(std::sync::atomic::Ordering::Relaxed) { break 'outer; }
                if dock_anim { dock::frame(); }
                if bar_anim { bar::frame(); }
                ui::frame();
                ui::run_later();
                watchdog::frame_wait();
            } else {
                watchdog::idle(true);
                let more = GetMessageW(&mut msg, None, 0, 0).as_bool();
                watchdog::idle(false);
                if !more { break; }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
                ui::run_later();
                flood.count(1, &msg);
                if QUIT_ASKED.load(std::sync::atomic::Ordering::Relaxed) { break; }
            }
        }
        // Quitting, in the order App.Quit does it: everything off the screen first (a bar left drawn while the rest
        // shuts down looks frozen), then the strip, the tray icons and the taskbar handed back.
        watchdog::quitting();
        log("quitting: the message loop ended");
        hide_own_windows();
        if std::env::var("BDRS_TEST").as_deref() == Ok("quithang") { std::thread::sleep(std::time::Duration::from_secs(60)); }
        bar::stop();
        bar::notes::quit();
        dock::stop();
        shell::stop();
        prefs::app::finish();
        log("quit");
        watchdog::exit_now();
    }
}

/// A line icon for the UI demo.
pub fn theme_icon(i: usize) -> &'static str {
    ["M2 8.82A15 15 0 0 1 22 8.82M5 12.859A10 10 0 0 1 19 12.859M8.5 16.429A5 5 0 0 1 15.5 16.429", "M7 7L17 17L12 22L12 2L17 7L7 17", "M12 3a9 9 0 1 0 9 9a7 7 0 0 1-9-9z"][i % 3]
}

/// Set when Quit or Restart was chosen: the loop ends on it (WM_QUIT alone only comes once the queue is empty).
pub static QUIT_ASKED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Quit or Restart was asked: end the loop, and start the watchdog's 5 s for being gone.
pub fn ask_quit() {
    QUIT_ASKED.store(true, std::sync::atomic::Ordering::Relaxed);
    watchdog::quitting();
}

/// Notices a message flood (something posting to itself without end: it runs ahead of clicks, timers and frames,
/// and burns a core) and says in the log which message it is. At most one line a minute.
#[derive(Default)]
struct Flood { since: Option<std::time::Instant>, n: u32, said: Option<std::time::Instant> }

impl Flood {
    fn count(&mut self, n: u32, last: &MSG) {
        let now = std::time::Instant::now();
        let since = *self.since.get_or_insert(now);
        self.n += n;
        if now.duration_since(since).as_millis() < 1000 { return; }
        if self.n > 20_000 && self.said.map_or(true, |t| now.duration_since(t).as_secs() >= 60) {
            self.said = Some(now);
            log(&format!("loop: {} messages in a second; the last was {:#06x} for window {:?} ({})", self.n, last.message, last.hwnd.0, bar::win::class_of(last.hwnd)));
        }
        self.since = Some(now);
        self.n = 0;
    }
}

/// For testing the safety nets on the VM: BDRS_TEST=hang, crash or panic makes that happen 15 s after the start
/// (quithang: the shutdown hangs). The watchdog and the crash handlers must then do their part.
fn test_faults() {
    match std::env::var("BDRS_TEST").as_deref() {
        Ok("hang") => { ui::after(15_000, || std::thread::sleep(std::time::Duration::from_secs(12))); }
        // SAFETY: (deliberately unsound) a write through a null pointer, only with BDRS_TEST=crash, to make a real access violation for the crash handlers to catch; never reached otherwise.
        Ok("crash") => { ui::after(15_000, || unsafe { std::ptr::null_mut::<u32>().write_volatile(1) }); }
        Ok("panic") => { ui::after(15_000, || panic!("the test panic")); }
        _ => {}
    }
}

/// Hide every window of this thread (bars, docks, cards, menus, Settings) without waiting on anyone.
fn hide_own_windows() {
    unsafe extern "system" fn each(h: windows::Win32::Foundation::HWND, _: windows::Win32::Foundation::LPARAM) -> windows::Win32::Foundation::BOOL {
        if IsWindowVisible(h).as_bool() { let _ = ShowWindow(h, SW_HIDE); }
        true.into()
    }
    // SAFETY: `each` matches WNDENUMPROC and only reads the HWND Windows hands it; the enumeration runs synchronously on this thread, so nothing outlives the call.
    unsafe { let _ = EnumThreadWindows(windows::Win32::System::Threading::GetCurrentThreadId(), Some(each), windows::Win32::Foundation::LPARAM(0)); }
}

/// Where log.txt is: %APPDATA%\BarDock, next to settings.json, as the C# BarDock's Log.Write has it (both builds
/// write the same file). Worked out once, at start (`log_path()` in main), so a crash or the watchdog never has to
/// ask Windows for a folder.
static LOG: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();

fn log_path() -> &'static std::path::Path {
    LOG.get_or_init(|| {
        let dir = std::path::PathBuf::from(settings::Settings::folder());
        let _ = std::fs::create_dir_all(&dir);
        dir.join("log.txt")
    })
}

/// A line in log.txt, for problems worth knowing about, with the date and time. One write per line and no lock,
/// so it is safe from any thread, and from the crash handler and the watchdog.
pub fn log(s: &str) {
    use std::io::Write;
    let t = GetLocalTime();
    let line = format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03} {s}\r\n", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond, t.wMilliseconds);
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(log_path()) {
        let _ = f.write_all(line.as_bytes());
    }
}
