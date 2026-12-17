//! The top bars (TopBar.cs, one per chosen screen), and what they share: the clock, volume and brightness, the
//! virtual desktops, the music and the 3D print they show. `top.rs` is one bar; this is the set of them and the
//! timers that keep them current (BarDock's clock tick of 500 ms, a fast tick of 150 ms for the volume and the
//! music's progress, and a slow one of 3 s for the status, desktops and sound output).

pub mod appbar;
pub mod calendar;
pub mod calendar_card;
pub mod desktops;
pub mod http;
pub mod media;
pub mod notes;
pub mod notes_card;
mod notes_isl;
mod notes_pop;
mod mqtt;
pub mod printer;
pub mod screens;
pub mod shared;
mod surface;
mod tls;
pub mod top;
pub mod weather;
pub mod weather_card;
pub mod win;
pub mod rt;

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Instant;

use windows::core::GUID;
use windows::Win32::Foundation::*;
use windows::Win32::System::Power::{RegisterPowerSettingNotification, UnregisterPowerSettingNotification, HPOWERNOTIFY};
use windows::Win32::UI::WindowsAndMessaging::*;

use top::TopBar;
use crate::win::{KillTimer, RegisterWindowMessageW, SetTimer};
use windows::core::h;

/// What the island shows when it's not opened up.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mode { Idle, Music, Volume, Printing, Note }

const BRIGHTNESS: GUID = GUID::from_u128(0x8ffee2c6_2d01_46be_adb9_398addc5b4ff);
const PBT_POWERSETTINGCHANGE: usize = 0x8013;
/// How long a finished print stays in the island.
const PRINT_LINGER_S: u64 = 600;

#[derive(Default)]
struct State {
    started: bool,
    bright_note: Option<(HWND, HPOWERNOTIFY)>,
    bright_first: bool,
    printing_seen: bool,
    print_ended: Option<Instant>,
    print_timer: usize,
    taskbar_msg: u32,
    /// The system monitor's 2 s timer while the pills show, and its last sample.
    sysmon_timer: usize,
    sysmon: Option<crate::sys::monitor::Sample>,
}

thread_local! {
    static BARS: RefCell<Vec<Rc<RefCell<TopBar>>>> = const { RefCell::new(Vec::new()) };
    static ST: RefCell<State> = RefCell::new(State::default());
    static FRAMING: Cell<bool> = const { Cell::new(false) };
}

fn bars() -> Vec<Rc<RefCell<TopBar>>> { BARS.with(|b| b.borrow().clone()) }

/// Run `f` on the bar whose window is `hwnd` (None when there's none, or it's busy).
pub fn with_bar<R>(hwnd: HWND, f: impl FnOnce(&mut TopBar) -> R) -> Option<R> {
    let b = BARS.with(|b| b.try_borrow().ok().and_then(|b| b.iter().find(|x| x.try_borrow().map(|x| x.hwnd == hwnd).unwrap_or(false)).cloned()))?;
    let mut b = b.try_borrow_mut().ok()?;
    Some(f(&mut b))
}

/// Run `f` on every bar (later, for any that's busy now).
pub fn each(f: impl Fn(&mut TopBar) + 'static) {
    let f = Rc::new(f);
    for b in bars() {
        let done = match b.try_borrow_mut() { Ok(mut x) => { f(&mut x); true } Err(_) => false };
        if !done { let f = f.clone(); crate::ui::later(move || if let Ok(mut x) = b.try_borrow_mut() { f(&mut x) }); }
    }
}

/// Make the bars the settings ask for and start everything they watch.
pub fn start() {
    let first = ST.with(|s| !std::mem::replace(&mut s.borrow_mut().started, true));
    if first {
        ST.with(|s| s.borrow_mut().taskbar_msg = RegisterWindowMessageW(h!("TaskbarCreated")));
        win::start();
        media::start();
        weather::apply();
        calendar::apply();
        printer::apply();
        shared::update_clock();
        shared::update_status();
        shared::poll_volume();
        shared::read_output();
        refresh_desktops();
        desktops::watch();
        win::on_change(|| each(|b| b.on_windows()));
        win::on_tick(|| { each(|b| b.on_tick()); free_lost_strips(); });
        media::on_change(island_changed);
        printer::on_change(print_changed);
        weather::on_change(|| each(|b| b.kick()));
        crate::tray::on_change(|| each(|b| b.kick()));
        // The network, the battery or the sound output changed (Control Center's backends tell us; nothing polls).
        crate::sys::on_change(|| crate::ui::later(|| {
            shared::update_status();
            if shared::read_output() { island_changed(); } else { each(|b| b.kick()); }
        }));
        // The brightness changed (from Control Center, the island's wheel, or the power-setting watch).
        crate::sys::ctl::on_brightness(|v| {
            if !crate::ui::settings().brightness_island || ST.with(|s| s.borrow().bright_note.is_none()) { return; }
            shared::show_brightness(v as i32);
            crate::ui::later(island_changed);
        });
        crate::shell::on_explorer_restarted(explorer_restarted);
        calendar_card::on_card_closed(|| each(|b| { b.menu_open = false; b.update_island(); }));
        crate::prefs::on_change(|| crate::ui::later(settings_changed));
        notes::on_change(notes_event);
        notes::apply();
        apply_volume_keys();
        apply_sysmon();
        SetTimer(None, 0, 500, Some(clock_tick));
        SetTimer(None, 0, 150, Some(fast_tick));
        SetTimer(None, 0, 3000, Some(slow_tick));
    }
    reconcile();
}

/// At quit: give each bar's strip back and close its windows (the shortcuts go with them).
pub fn stop() {
    for b in bars() { if let Ok(mut b) = b.try_borrow_mut() { b.close(); } }
    BARS.with(|b| if let Ok(mut b) = b.try_borrow_mut() { b.clear(); });
}

/// One bar per chosen screen: make the missing ones, close the ones no longer wanted.
pub fn reconcile() {
    let s = crate::ui::settings();
    let want = screens::wanted(&s.bar_screens, &s.bar_screen_ids);
    let g = crate::ui::gfx();
    let mut list = bars();
    let before = list.len();
    list.retain(|b| {
        let keep = want.contains(&b.borrow().screen_id);
        if !keep { b.borrow_mut().close(); }
        keep
    });
    let mut fresh = Vec::new();
    for id in &want {
        if !list.iter().any(|b| b.borrow().screen_id == *id) { list.push(Rc::new(RefCell::new(TopBar::new(&g, id.clone())))); fresh.push(id.clone()); }
    }
    let changed = before != list.len();
    // The main screen's bar first: it takes the shortcuts, notifications and brightness (App._bar is the IsMain one).
    list.sort_by_key(|b| b.borrow().screen_id.is_some());
    BARS.with(|b| *b.borrow_mut() = list.clone());
    for (i, b) in list.iter().enumerate() {
        let mut b = b.borrow_mut();
        let owns = i == 0;
        if b.owns_shortcuts != owns || changed { b.owns_shortcuts = owns; b.apply_shortcuts(); }
        b.on_windows();
        b.update_island();
        if fresh.contains(&b.screen_id) { b.snap(); }
    }
    watch_brightness();
}

/// Screens came or went, or changed size or scale.
pub fn screens_changed() {
    reconcile();
    each(|b| b.reposition());
}

/// Every 2 s: a screen without a bar whose top is held free with nothing there gets it back. When screens come
/// and go while Explorer is busy, it can keep the gap of a bar that has moved to another screen, and it doesn't
/// take it away again by itself. Only a gap where the desktop shows all the way across is given back (another
/// app's bar there keeps its gap), and only once it has been seen twice.
fn free_lost_strips() {
    use windows::Win32::Foundation::{POINT, RECT};
    thread_local! {
        static LAST: Cell<Option<Instant>> = const { Cell::new(None) };
        static SEEN: RefCell<Vec<RECT>> = const { RefCell::new(Vec::new()) };
    }
    if LAST.with(|l| l.get()).is_some_and(|t| t.elapsed() < std::time::Duration::from_secs(2)) { return; }
    LAST.with(|l| l.set(Some(Instant::now())));
    let mine: Vec<RECT> = bars().iter().filter_map(|b| b.try_borrow().ok().map(|b| b.screen_bounds())).collect();
    let mut seen = Vec::new();
    for sc in screens::all() {
        let (m, w) = (sc.bounds, sc.work);
        let inset = w.top - m.top;
        if inset <= 0 || mine.contains(&m) { continue; }
        let y = m.top + inset / 2;
        let width = m.right - m.left;
        let empty = [m.left + width / 10, m.left + width / 2, m.right - width / 10].iter().all(|&x| {
            // SAFETY: a plain point in, a window handle (or null) out.
            let h = unsafe { windows::Win32::UI::WindowsAndMessaging::WindowFromPoint(POINT { x, y }) };
            let root = crate::win::GetAncestor(h, windows::Win32::UI::WindowsAndMessaging::GA_ROOT);
            matches!(crate::win::class_of(root).as_str(), "Progman" | "WorkerW")
        });
        if !empty { continue; }
        if !SEEN.with(|s| s.borrow().contains(&m)) { seen.push(m); continue; }
        crate::log(&format!("bar: a screen without a bar kept a gap of {inset} px at the top with nothing in it; giving it back"));
        set_work_area(RECT { top: m.top, ..w });
    }
    SEEN.with(|s| *s.borrow_mut() = seen);
}

/// Set a screen's work area (the part maximized windows fill), as Explorer does, off the UI thread: Windows tells
/// every window, and a busy one would hold up the bar.
pub fn set_work_area(r: windows::Win32::Foundation::RECT) {
    use windows::Win32::UI::WindowsAndMessaging::{SystemParametersInfoW, SPI_SETWORKAREA, SPIF_SENDCHANGE};
    crate::sys::work::run(move || {
        let mut r = r;
        // SAFETY: `r` is a local RECT that outlives the call, which is what SPI_SETWORKAREA reads.
        unsafe { SystemParametersInfoW(SPI_SETWORKAREA, 0, Some(&mut r as *mut _ as *mut _), SPIF_SENDCHANGE) }.is_ok()
    }, |ok| if !ok { crate::log("bar: couldn't set a screen's work area"); });
}

/// A taskbar announced itself (TaskbarCreated): place the bars again. When it's Explorer's new taskbar, the shell
/// hides it and calls `explorer_restarted` (App.OnExplorerRestarted).
pub fn taskbar_created() { each(|b| b.reposition()); }

/// Explorer restarted: the reserved strips are gone, so reserve them again (TopBar.ResetAppBar).
pub fn explorer_restarted() { each(|b| b.reset_appbar()); }

pub fn taskbar_created_msg() -> u32 { ST.with(|s| s.borrow().taskbar_msg) }

/// Whether a bar is animating (the message loop then runs frames in step with the screen).
pub fn busy() -> bool { BARS.with(|b| b.try_borrow().map(|b| b.iter().any(|x| x.try_borrow().map(|x| x.animating).unwrap_or(false))).unwrap_or(false)) }

/// One frame for each bar that's animating.
pub fn frame() {
    if FRAMING.with(|f| f.replace(true)) { return; }
    for b in bars() { if let Ok(mut b) = b.try_borrow_mut() { if b.animating { b.frame(); } } }
    FRAMING.with(|f| f.set(false));
}

/// BarDock's notifications changed: show them where Settings says (nothing pops up while Do not disturb is on).
fn notes_event(e: &notes::Event) {
    match e {
        notes::Event::Changed => {
            notes_pop::sync();
            notes_isl::sync();
            notes_card::changed();
            each(|b| b.kick());
        }
        notes::Event::Arrived(ids) => {
            // Do not disturb, or the bell's panel is open (they show up in it): no popups.
            // Do not disturb is asked off the UI thread: Windows can take seconds to say.
            if notes_card::is_open() { return; }
            let ids = ids.clone();
            crate::sys::work::run(|| crate::sys::ctl::dnd().on(), move |dnd| {
                if dnd || notes_card::is_open() { return; }
                if crate::ui::settings().notification_popups == "island" { notes_isl::arrived(&ids); }
                else { notes_pop::arrived(&ids); notes_pop::remember(); }
            });
        }
    }
}

/// Where cards and corner popups hang from the first screen's bar: its right end, the cards' top (pixels), and
/// its scale.
pub fn corner_anchor() -> Option<(i32, i32, f32)> {
    let b = bars().into_iter().next()?;
    let b = b.try_borrow().ok()?;
    Some(b.card_anchor())
}

/// What the islands show may have changed.
pub fn island_changed() { each(|b| b.update_island()); }

pub fn refresh_desktops() {
    let (list, cur) = desktops::read();
    let now = shared::desktops();
    if now.0 != list || now.1 != cur {
        shared::set(|s| { s.desks = list; s.desk = cur; });
        each(|b| b.kick());
    }
}

/// Hide the bars (the shortcut), or bring them back, and remember it.
pub fn set_bars_hidden(hidden: bool) {
    let mut s = (*crate::ui::settings()).clone();
    if s.bar_hidden != hidden {
        s.bar_hidden = hidden;
        s.save();
        crate::ui::set_settings(Rc::new(s));
    }
    each(move |b| b.set_hidden(hidden));
}

fn settings_changed() {
    notes::apply();
    // Popups of the style not chosen (or of a feature switched off) go under the bell.
    let s = crate::ui::settings();
    if !s.notifications || s.notification_popups == "island" { notes_pop::clear_all(); }
    if !s.notifications || s.notification_popups != "island" { notes_isl::finish(); }
    apply_volume_keys();
    apply_sysmon();
    weather::apply();
    calendar::apply();
    printer::apply();
    reconcile();
    let s = crate::ui::settings();
    let hidden = s.bar_hidden && s.bar_hide_key;
    each(move |b| {
        b.apply_shortcuts();
        b.set_hidden(hidden);
        b.apply_hide_mode();
        b.restyle();
        b.on_windows();
        b.update_island();
    });
}

/// The volume keys go through BarDock while the setting is on, and the island shows the change (App.cs).
fn apply_volume_keys() {
    let on = crate::ui::settings().volume_keys;
    crate::sys::audio::volume_keys(on, Some(Box::new(|| crate::ui::later(|| { if shared::poll_volume() { island_changed(); } }))));
}

// ───────────────────────── the system monitor ─────────────────────────

/// Sample every 2 s while the bar shows the system monitor's pills (SysMonitor.Start/Dispose).
fn apply_sysmon() {
    let on = crate::ui::settings().system_monitor;
    let running = ST.with(|s| s.borrow().sysmon_timer != 0);
    if on == running { return; }
    if on {
        let id = SetTimer(None, 0, 2000, Some(sysmon_tick));
        ST.with(|s| { let mut s = s.borrow_mut(); s.sysmon_timer = id; s.sysmon = Some(crate::sys::monitor::sample()); });
    } else {
        let id = ST.with(|s| { let mut s = s.borrow_mut(); s.sysmon = None; std::mem::take(&mut s.sysmon_timer) });
        let _ = KillTimer(None, id);
    }
    each(|b| b.kick());
}

/// The system monitor's last sample, while it runs.
pub fn sysmon() -> Option<crate::sys::monitor::Sample> { ST.with(|s| s.borrow().sysmon.clone()) }

unsafe extern "system" fn sysmon_tick(_: HWND, _: u32, _: usize, _: u32) {
    let s = crate::sys::monitor::sample();
    ST.with(|st| st.borrow_mut().sysmon = Some(s));
    each(|b| b.kick());
}

// ───────────────────────── the 3D print ─────────────────────────

/// The island shows a print while it runs and for a while after it ends.
pub fn print_showing() -> bool {
    let Some(st) = printer::status() else { return false };
    // Not talking to the printer (it's off): nothing to show, not even a print that ended (PrintShowing).
    if !st.connected { return false; }
    if st.printing { return true; }
    (st.finished || st.failed) && ST.with(|s| s.borrow().print_ended.map(|t| t.elapsed().as_secs() < PRINT_LINGER_S).unwrap_or(false))
}

fn print_changed() {
    let st = printer::status();
    let printing = st.as_ref().map(|s| s.printing).unwrap_or(false);
    let ended = st.as_ref().map(|s| s.finished || s.failed).unwrap_or(false);
    let start_linger = ST.with(|s| {
        let mut s = s.borrow_mut();
        let was = std::mem::replace(&mut s.printing_seen, printing);
        if printing { s.print_ended = None; false }
        else if was && ended { s.print_ended = Some(Instant::now()); true }
        else { if st.is_none() { s.print_ended = None; } false }
    });
    if start_linger {
        let old = ST.with(|s| s.borrow().print_timer);
        crate::ui::cancel_after(old);
        let id = crate::ui::after((PRINT_LINGER_S * 1000) as u32 + 50, island_changed);
        ST.with(|s| s.borrow_mut().print_timer = id);
    }
    island_changed();
}

// ───────────────────────── brightness ─────────────────────────

/// Listen for the screen's brightness while the setting is on (WatchBrightness), on the first bar's window.
fn watch_brightness() {
    let on = crate::ui::settings().brightness_island;
    let first = bars().first().and_then(|b| b.try_borrow().ok().map(|b| b.hwnd));
    let now = ST.with(|s| s.borrow().bright_note.map(|n| n.0));
    let want = if on { first } else { None };
    if now == want { return; }
    // SAFETY: `n` is a notification handle this module registered and takes out of ST, so it's unregistered once; `h` is a
    // live bar window and BRIGHTNESS a static GUID.
    unsafe {
        if let Some((_, n)) = ST.with(|s| s.borrow_mut().bright_note.take()) { let _ = UnregisterPowerSettingNotification(n); }
        if let Some(h) = want {
            if let Ok(n) = RegisterPowerSettingNotification(HANDLE(h.0), &BRIGHTNESS, REGISTER_NOTIFICATION_FLAGS(0)) {
                // Windows sends the current value straight away: that isn't a change.
                ST.with(|s| { let mut s = s.borrow_mut(); s.bright_note = Some((h, n)); s.bright_first = true; });
            }
        }
    }
}

/// # Safety
/// `wp` and `lp` are a WM_POWERBROADCAST's own: with PBT_POWERSETTINGCHANGE, `lp` points to a POWERBROADCAST_SETTING.
pub unsafe fn on_power(wp: WPARAM, lp: LPARAM) {
    if wp.0 != PBT_POWERSETTINGCHANGE || lp.0 == 0 || ST.with(|s| s.borrow().bright_note.is_none()) { return; }
    // SAFETY: the caller passes a WM_POWERBROADCAST's own parameters, so with PBT_POWERSETTINGCHANGE and a
    // non-zero lParam it points to a POWERBROADCAST_SETTING: a GUID, a u32 DataLength, then the data, which is only
    // read after DataLength says it holds 4 bytes. The reads are unaligned-safe.
    unsafe {
        let p = lp.0 as *const u8;
        let g = std::ptr::read_unaligned(p as *const GUID);
        if g != BRIGHTNESS || std::ptr::read_unaligned(p.add(16) as *const u32) < 4 { return; }
        let v = std::ptr::read_unaligned(p.add(20) as *const i32);
        if ST.with(|s| std::mem::replace(&mut s.borrow_mut().bright_first, false)) { return; }
        shared::show_brightness(v);
    }
    crate::ui::later(island_changed);
}

// ───────────────────────── ticks ─────────────────────────

unsafe extern "system" fn clock_tick(_: HWND, _: u32, _: usize, _: u32) {
    if shared::update_clock() { island_changed(); }
}

unsafe extern "system" fn fast_tick(_: HWND, _: u32, _: usize, _: u32) {
    if shared::poll_volume() { island_changed(); return; }
    // The level, or the song after it stopped, has been showing long enough: back to the clock.
    each(|b| b.settle_island());
    // The song's progress, while the music card shows.
    each(|b| b.progress_tick());
}

unsafe extern "system" fn slow_tick(_: HWND, _: u32, _: usize, _: u32) {
    crate::ui::panel::recover();
    let status = shared::update_status();
    refresh_desktops();
    if shared::read_output() { island_changed(); } else if status { each(|b| b.kick()); }
}

// ───────────────────────── the bar's menu ─────────────────────────

fn change(f: impl FnOnce(&mut crate::settings::Settings)) {
    let mut s = (*crate::ui::settings()).clone();
    f(&mut s);
    crate::prefs::apply(s);
}

/// Right-clicking the bar (App.BuildMenu).
pub fn build_menu() -> crate::ui::menu::Menu {
    use crate::ui::menu::{draw_logo, icons, Menu};
    let s = crate::ui::settings();
    let mut m = Menu::with_width(288.0);
    m.header_pic(30.0, 30.0, |c, x, y| draw_logo(c, x, y, 30.0), "BarDock", "Top bar and dock · 0.16");
    m.separator();
    m.toggle("Start with Windows", Some(icons::BOOT), crate::prefs::app::starts_with_windows(), |on| {
        if let Err(e) = crate::prefs::app::set_starts_with_windows(on) { crate::log(&format!("run key: {e}")); }
    });
    if s.show_dock {
        m.toggle("Magnify dock icons", Some(icons::MAGNIFY), s.dock_magnify, |on| change(|s| s.dock_magnify = on));
        m.heading("Hide the dock");
        for (key, label) in [("dodge", "When a window covers it"), ("always", "Always (push to the bottom edge)"), ("never", "Never")] {
            m.choice(label, s.dock_hide == key, move || change(|s| s.dock_hide = key.into()));
        }
    }
    m.toggle("Background apps in the bar", Some(icons::TRAY), s.tray, |on| change(|s| s.tray = on));
    m.separator();
    m.item("Settings…", Some(icons::GEAR), || crate::prefs::open(None));
    m.item("Restart BarDock", Some(icons::RESTART), crate::prefs::app::restart);
    m.separator();
    m.item("Quit BarDock", Some(icons::POWER), crate::prefs::app::quit).note("Brings back the Windows taskbar");
    m
}
