//! The Settings window (SettingsWindow.cs), also the first-run setup (SetupPages.cs) and What's new
//! (WhatsNewPage.cs): 880 × 680, a sidebar on the left, the section's title, a live preview of the bar and dock,
//! and the section's rows in a rounded group under it.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::hash::Hash;
use std::rc::Rc;
use std::time::Instant;

use windows::core::{w, HSTRING};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::gfx::{Family, Icon, Rgba, TextStyle, Weight};
use crate::settings::{PinnedApp, Settings};
use crate::theme::Theme;
use crate::ui::edit::{self, Edit, EditOut, EditStyle, Frame};
use crate::ui::menu::{self, At, Menu};
use crate::ui::motion::{self, Level};
use crate::ui::{id as hit_id, Hit, Opts, Panel, Ui, View, Visual};

use super::pages::{self, Ctl, Item, Row};
use super::{app, draw, features, updater};
use crate::win::{GetCursorPos, GetKeyState, GetMonitorInfoW, GetUserDefaultLocaleName, GetWindowRect, IsIconic, MonitorFromPoint, PostMessageW, ReleaseCapture, SetForegroundWindow, ShowWindow};

pub(super) const W: f32 = 880.0;
pub(super) const H: f32 = 680.0;
const SIDE: f32 = 214.0;
pub(super) const BX: f32 = 242.0;
pub(super) const BW: f32 = 610.0;
const NAV_STEP: f32 = 38.0;
const FOOTER_H: f32 = 55.0;

// ───────────────────────── opening ─────────────────────────

#[derive(Clone)]
pub(super) enum Mode {
    Settings,
    Setup(usize),
    News { added: Vec<usize>, now_on: Vec<usize>, from: Option<features::Version> },
}

thread_local! {
    static OPEN: Cell<Option<isize>> = const { Cell::new(None) };
    /// A section asked for while the window is open.
    static PENDING: RefCell<Option<usize>> = const { RefCell::new(None) };
}

fn open_hwnd() -> Option<HWND> {
    let h = OPEN.with(|o| o.get())?;
    let p = Panel(HWND(h as _));
    if p.is_open() { Some(p.0) } else { OPEN.with(|o| o.set(None)); None }
}

/// SettingsWindow.Open: the window at a section, or the open one brought forward (at that section).
pub fn open(page: Option<&str>) {
    let section = page.and_then(|p| pages::SECTIONS.iter().position(|s| s.id == p));
    if let Some(h) = open_hwnd() {
        if section.is_some() { PENDING.with(|p| *p.borrow_mut() = section); }
        Panel(h).invalidate();
        to_front(h);
        return;
    }
    show(Mode::Settings, section.unwrap_or(0), "BarDock settings");
}

/// SetupPages.OpenSetup.
pub fn open_setup() { show(Mode::Setup(0), 0, "Set up BarDock"); }

/// WhatsNewPage.OpenWhatsNew from Settings: what this version added, whatever is on.
pub fn open_whats_new() {
    let (added, now_on) = features::in_this_version();
    show(Mode::News { added, now_on, from: None }, 0, "What’s new in BarDock");
}

/// WhatsNewPage.AfterStart: a first run gets the setup; after an update, What's new once.
pub fn after_start() {
    let s = crate::ui::settings();
    let cur = features::current();
    if !s.setup_done {
        let mut n = (*s).clone();
        n.last_version = features::show(cur);
        super::apply(n);
        open_setup();
        return;
    }
    // Before this was kept, the setup (new in 0.11) was the last thing seen.
    let from = features::parse(&s.last_version).unwrap_or((0, 11));
    if from == cur { return; }
    let mut n = (*s).clone();
    n.last_version = features::show(cur);
    let (added, now_on) = features::since(from, &n);
    let offer = from < cur && n.whats_new;
    super::apply(n);
    if !offer { return; }
    crate::log(&format!("updated from {}: {} new, {} now on by default", features::show(from), added.len(), now_on.len()));
    if !added.is_empty() || !now_on.is_empty() { show(Mode::News { added, now_on, from: Some(from) }, 0, "What’s new in BarDock"); }
}

/// The bar's extras' editors (weather place, calendar links, printer test): what they show between frames, and
/// the answers worker threads bring back (wired by the bar).
#[derive(Default)]
struct Extra {
    printer_test: Option<String>,
    places: Vec<crate::bar::weather::Place>,
    place_status: String,
    /// The status ends with "Open location settings".
    place_link: bool,
    search_no: u64,
    locating: bool,
    cal_error: String,
    /// The saved calendar links as stored, and masked for showing (decrypting on every frame would be slow).
    cal: Option<(Vec<String>, Vec<String>)>,
}

thread_local! { static EXTRA: RefCell<Extra> = RefCell::new(Extra::default()); }

fn extra<R>(f: impl FnOnce(&mut Extra) -> R) -> R { EXTRA.with(|e| f(&mut e.borrow_mut())) }

/// The UI language's two letters (CultureInfo.CurrentUICulture.TwoLetterISOLanguageName), for place names.
fn ui_language() -> String {
    let mut buf = [0u16; 85];
    let n = GetUserDefaultLocaleName(&mut buf);
    let name = String::from_utf16_lossy(&buf[..(n.max(1) - 1) as usize]);
    name.split('-').next().filter(|l| l.len() == 2).unwrap_or("en").to_lowercase()
}

/// The saved calendar links, masked.
fn cal_links(s: &Settings) -> Vec<String> {
    extra(|e| {
        if e.cal.as_ref().map(|c| c.0 != s.calendar_feeds_protected).unwrap_or(true) {
            let masked = crate::bar::calendar::load_urls(s).iter().map(|u| crate::bar::calendar::mask(u)).collect();
            e.cal = Some((s.calendar_feeds_protected.clone(), masked));
        }
        e.cal.as_ref().map(|c| c.1.clone()).unwrap_or_default()
    })
}

/// The settings changed (here or anywhere): show them, and the window's own glass and border follow the look.
pub fn settings_changed() {
    if let Some(h) = open_hwnd() {
        style(h);
        Panel(h).invalidate();
    }
}

/// The updater's state changed: General shows it.
pub fn refresh_general() { if let Some(h) = open_hwnd() { Panel(h).invalidate(); } }

fn show(mode: Mode, section: usize, title: &str) {
    if let Some(h) = open_hwnd() { Panel(h).close(); OPEN.with(|o| o.set(None)); }
    // CenterScreen: the middle of the screen the pointer is on.
    let (x, y) = {
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTOPRIMARY);
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(mon, &mut mi);
        let r = mi.rcWork;
        let k = crate::ui::scale_at(r.left + 1, r.top + 1);
        (r.left + ((r.right - r.left) as f32 - W * k).max(0.0) as i32 / 2, r.top + ((r.bottom - r.top) as f32 - H * k).max(0.0) as i32 / 2)
    };
    let view = SettingsView::new(mode, section);
    let o = Opts { x, y, w: W, h: H, activate: true, dismiss: false, anchor: None, app_window: true, title: title.into(), passive: false };
    if let Some(p) = Panel::open(view, o) {
        OPEN.with(|o| o.set(Some(p.0 .0 as isize)));
        style(p.0);
        to_front(p.0);
    }
}

/// Opened at start, BarDock isn't the app in front, so Windows would leave the window behind: bring it forward.
fn to_front(h: HWND) {
    if IsIconic(h).as_bool() { let _ = ShowWindow(h, SW_RESTORE); }
    let _ = SetForegroundWindow(h);
}

/// Windows 11 22H2 or later (DWM's backdrops).
fn backdrops() -> bool {
    use windows::Win32::System::Registry::*;
    let mut buf = [0u16; 16];
    let mut len = (buf.len() * 2) as u32;
    // SAFETY: `buf` is a local and `len` its size in bytes, so RegGetValueW writes within it (a longer value is an error, not an overrun); the key and value names are w!() literals.
    let r = unsafe {
        RegGetValueW(HKEY_LOCAL_MACHINE, w!("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion"), w!("CurrentBuildNumber"), RRF_RT_REG_SZ, None,
            Some(buf.as_mut_ptr() as _), Some(&mut len))
    };
    r.is_ok() && String::from_utf16_lossy(&buf).trim_end_matches('\0').parse::<u32>().is_ok_and(|b| b >= 22621)
}

/// Glass: Windows' acrylic behind a tint the colour of BarDock's cards (as SettingsWindow's SourceInitialized).
fn glass(s: &Settings) -> bool { s.blur && backdrops() }

/// The window's rounded corners, its border in the cards' fine edge, and in glass the acrylic behind it.
fn style(h: HWND) {
    let s = crate::ui::settings();
    let dark = s.dark();
    // SAFETY: `h` is the Settings window being styled; each attribute gets a pointer to a local u32 (or MARGINS) and the size of that, 4 bytes for the DWORD ones.
    unsafe {
        let set = |attr: i32, v: u32| { let _ = DwmSetWindowAttribute(h, DWMWINDOWATTRIBUTE(attr), &v as *const u32 as _, 4); };
        set(DWMWA_WINDOW_CORNER_PREFERENCE.0, 2);
        set(34, if dark { 0x403A3A } else { 0xDCD8D8 });
        if glass(&s) {
            set(20, dark as u32);
            let m = windows::Win32::UI::Controls::MARGINS { cxLeftWidth: -1, cxRightWidth: -1, cyTopHeight: -1, cyBottomHeight: -1 };
            let _ = DwmExtendFrameIntoClientArea(h, &m);
            set(38, 3);
        } else {
            set(38, 1);
        }
    }
}

// ───────────────────────── animation ─────────────────────────

/// A value moving from one number to another over a time, on one of Motion's curves (a WPF DoubleAnimation).
pub(super) struct Anim { from: f32, to: f32, start: Instant, ms: f32, curve: fn(f32) -> f32 }

impl Anim {
    fn value(&self) -> f32 {
        if self.ms <= 0.0 { return self.to; }
        let t = (self.start.elapsed().as_secs_f32() * 1000.0 / self.ms).min(1.0);
        if t >= 1.0 { self.to } else { self.from + (self.to - self.from) * (self.curve)(t) }
    }
    fn running(&self) -> bool { self.ms > 0.0 && self.start.elapsed().as_secs_f32() * 1000.0 < self.ms }
}

pub(super) fn ease(x: f32) -> f32 { motion::ease(x) }
pub(super) fn grow(x: f32) -> f32 { motion::grow(x) }
fn cubic_out(x: f32) -> f32 { 1.0 - (1.0 - x).powi(3) }

// ───────────────────────── colours ─────────────────────────

pub(super) struct Pal {
    pub dark: bool,
    pub fg: Rgba,
    pub sub: Rgba,
    pub line: Rgba,
    pub group: Rgba,
    pub ctrl: Rgba,
    pub ctrl_on: Rgba,
    pub track_off: Rgba,
    pub hover: Rgba,
    pub accent: Rgba,
    pub bg: Rgba,
}

/// The accent as picked here, looked up again at most once a second: the wallpaper's means asking Windows for the
/// wallpaper every frame otherwise.
fn accent_now(s: &Settings, fallback: Rgba) -> Rgba {
    type Last = Option<(String, String, Rgba, std::time::Instant, Rgba)>;
    thread_local! { static LAST: std::cell::RefCell<Last> = const { std::cell::RefCell::new(None) }; }
    LAST.with(|l| {
        let mut l = l.borrow_mut();
        if let Some((src, acc, fb, at, c)) = l.as_ref() {
            if *src == s.accent_source && *acc == s.accent && *fb == fallback && at.elapsed().as_millis() < 1000 { return *c; }
        }
        let c = crate::accent::resolve(s, fallback);
        *l = Some((s.accent_source.clone(), s.accent.clone(), fallback, std::time::Instant::now(), c));
        c
    })
}

impl Pal {
    fn new(s: &Settings, t: &Theme) -> Pal {
        let dark = s.dark();
        let solid = if dark { Rgba(36, 36, 42, 255) } else { Rgba(246, 246, 248, 255) };
        Pal {
            dark,
            fg: t.fg,
            sub: if dark { Rgba(0xA9, 0xA9, 0xB3, 255) } else { Rgba(0x5B, 0x5B, 0x66, 255) },
            line: t.line,
            group: Theme::with_alpha(t.fg, 0.045),
            ctrl: Theme::with_alpha(t.fg, 0.08),
            ctrl_on: if dark { Rgba(255, 255, 255, 0x33) } else { Rgba(255, 255, 255, 255) },
            track_off: Theme::with_alpha(t.fg, 0.22),
            hover: Theme::with_alpha(t.fg, 0.07),
            // The accent as picked here, so the window's own controls show the choice straight away.
            accent: accent_now(s, t.accent),
            bg: if glass(s) { Rgba(solid.0, solid.1, solid.2, if dark { 184 } else { 204 }) } else { solid },
        }
    }
}

/// SetupPages.Lighter: 12% of the way to white.
fn lighter(c: Rgba) -> Rgba {
    let l = |v: u8| (v as f32 + (255.0 - v as f32) * 0.12) as u8;
    Rgba(l(c.0), l(c.1), l(c.2), c.3)
}

pub(super) fn ts(size: f32, weight: Weight) -> TextStyle { TextStyle { size, weight, ..Default::default() } }
fn ts_wrap(size: f32, max_w: f32) -> TextStyle { TextStyle { size, wrap: true, ellipsis: false, max_w: Some(max_w.max(1.0)), ..Default::default() } }
fn ts_cut(size: f32, weight: Weight, max_w: f32) -> TextStyle { TextStyle { size, weight, max_w: Some(max_w.max(1.0)), ..Default::default() } }

// ───────────────────────── the view ─────────────────────────

enum Act {
    Toggle(String, bool),
    Choose(String, String),
    Button(String),
    Nav(usize),
    Step(usize),
    Close,
    Dropdown { key: String, opts: pages::Opts, cur: String, x: f32, y: f32 },
    RemovePin(usize),
    RemoveStack(usize),
    CcFlip(String),
    Size(i32),
    Pins(Vec<usize>),
    Cc(Vec<String>),
}

/// Dragging an item of a list (the dock's apps, Control Center's modules) to a new place.
struct Drag {
    list: u8,
    id: u64,
    press_y: f32,
    grab: f32,
    active: bool,
    /// The items' ids in the order shown now.
    order: Vec<u64>,
}

pub(super) struct SettingsView {
    pub(super) mode: Mode,
    pub(super) section: usize,
    shown: Option<usize>,
    scroll: f32,
    pub(super) anims: HashMap<u64, Anim>,
    first: bool,
    icons: HashMap<String, Option<Rc<Icon>>>,
    drag: Option<Drag>,
    slider: Option<i32>,
    printer_test: Option<String>,
    listen: Option<String>,
    listen_note: Option<&'static str>,
    pub(super) pv_hover: Option<&'static str>,
    pub(super) pv_corner: (bool, bool),
    pub(super) pv_over: i32,
    pub(super) pv_dock_y: f32,
    pub(super) pv_tray: (f32, f32, f32, f32),
    pub(super) pending_nav: Option<usize>,
    /// The text boxes on the page, by their row's key, and whether each had the keyboard last pass.
    edits: HashMap<String, (Edit, bool)>,
    /// The text box being drawn is a password (PasswordBox): drawn as dots.
    masking: bool,
    side_was_down: bool,
    /// Hits outside these y's (the body's viewport while drawing it) don't count.
    clip: (f32, f32),
    acts: Vec<Act>,
    startup: bool,
    hwnd: Option<HWND>,
}

impl SettingsView {
    fn new(mode: Mode, section: usize) -> SettingsView {
        SettingsView {
            mode, section, shown: None, scroll: 0.0, anims: HashMap::new(), first: true, icons: HashMap::new(), drag: None, slider: None,
            printer_test: None, listen: None, listen_note: None, pv_hover: None, pv_corner: (false, false), pv_over: -1, pv_dock_y: 0.0, pv_tray: (0.0, 0.0, 0.0, 0.0), pending_nav: None, edits: HashMap::new(), masking: false, side_was_down: false,
            clip: (0.0, H), acts: Vec::new(), startup: app::starts_with_windows(), hwnd: None,
        }
    }

    /// An animated value (keyed): moves to `target` over `ms` on `curve` from wherever it is; 0 ms jumps.
    pub(super) fn tw(&mut self, ui: &mut Ui, key: impl Hash, target: f32, ms: f32, curve: fn(f32) -> f32) -> f32 {
        let k = crate::ui::id(key);
        let a = self.anims.entry(k).or_insert_with(|| Anim { from: target, to: target, start: Instant::now(), ms: 0.0, curve });
        if a.to != target {
            let now = a.value();
            *a = Anim { from: now, to: target, start: Instant::now(), ms, curve };
        }
        if a.running() { ui.animate(); }
        a.value()
    }

    /// Start an animation from `from` to `to` now.
    pub(super) fn tw_start(&mut self, key: impl Hash, from: f32, to: f32, ms: f32, curve: fn(f32) -> f32) {
        self.anims.insert(crate::ui::id(key), Anim { from, to, start: Instant::now(), ms, curve });
    }

    fn tw_now(&mut self, ui: &mut Ui, key: impl Hash, rest: f32) -> f32 {
        match self.anims.get(&crate::ui::id(key)) {
            Some(a) => { if a.running() { ui.animate(); } a.value() }
            None => rest,
        }
    }

    pub(super) fn hit(&self, ui: &mut Ui, key: impl Hash, x: f32, y: f32, w: f32, h: f32) -> Hit {
        let (y0, y1) = self.clip;
        let (top, bot) = (y.max(y0), (y + h).min(y1));
        if bot <= top { return Hit::default(); }
        ui.hit(key, x, top, w, bot - top)
    }

    /// A stop for the Tab key at a control (WPF's Focusable Border): true on Enter or Space while it has the focus.
    pub(super) fn stop(&self, ui: &mut Ui, id: u64, x: f32, y: f32, w: f32, h: f32) -> bool {
        ui.tab_stop(id, x, y, w, h);
        ui.activated(id)
    }

    /// Its focus ring, drawn over the control, rounded as the control is (corner radius `r`).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn ring(&self, ui: &Ui, id: u64, x: f32, y: f32, w: f32, h: f32, r: f32, p: &Pal) {
        if ui.focus_ring(id) { draw::focus_ring(ui.c, x, y, w, h, r, Theme::with_alpha(p.fg, 0.85)); }
    }

    pub(super) fn icon(&mut self, ui: &Ui, path: &str) -> Option<Rc<Icon>> {
        if let Some(i) = self.icons.get(path) { return i.clone(); }
        let i = crate::icons::get(ui.g, path, 64).map(Rc::new);
        self.icons.insert(path.to_string(), i.clone());
        i
    }

    fn live(&self) -> bool { matches!(self.mode, Mode::Settings) }
}

impl View for SettingsView {
    fn ui(&mut self, ui: &mut Ui) {
        if let Some(sec) = PENDING.with(|p| p.borrow_mut().take()) { self.go(sec); }
        let s = crate::ui::settings();
        let t = crate::ui::theme();
        let p = Pal::new(&s, &t);
        let c = ui.c;
        self.clip = (0.0, H);
        let level = motion::current();

        // OpenMotion: a fade, and at Full a small grow.
        if self.first {
            self.first = false;
            if level != Level::Off {
                self.tw_start("open_fade", 0.0, 1.0, if level == Level::Full { 200.0 } else { 150.0 }, ease);
                if level == Level::Full { self.tw_start("open_grow", 0.97, 1.0, 320.0, grow); }
            }
        }
        let fade = self.tw_now(ui, "open_fade", 1.0);
        let scale = self.tw_now(ui, "open_grow", 1.0);
        ui.visual(Visual { scale, cx: W / 2.0, cy: H / 2.0, opacity: fade, dx: 0.0, dy: 0.0 });

        c.fill_rect(0.0, 0.0, W, H, p.bg);
        self.sidebar(ui, &s, &p);
        self.header(ui, &p);

        let mut top = 56.0;
        if !matches!(self.mode, Mode::News { .. }) {
            self.preview(ui, &s, &p);
            if let Some(sec) = self.pending_nav.take() { self.acts.push(Act::Nav(sec)); }
            top = 256.0;
        }
        if self.live() {
            let hint = ui.text("Click any part of the preview to open its settings. Hover the dock to try it out.", &ts(11.5, Weight::Normal));
            c.text(&hint, BX, 263.0, p.sub);
            top = 263.0 + hint.height.round() + 14.0;
        }
        let mut bottom = H;
        if !self.live() {
            bottom = H - FOOTER_H;
            self.footer(ui, &s, &p);
        }
        self.body(ui, &s, &p, top, bottom, level);

        // Esc closes (or stops a shortcut box listening).
        if ui.key(VK_ESCAPE.0 as u32) {
            if self.listen.is_some() { self.listen = None; } else { self.acts.push(Act::Close); }
        }
        self.listen_keys(ui);
        // While a shortcut box listens, Tab is a key for it, not a move.
        ui.st.tab_off = self.listen.is_some();
        self.apply(ui);
    }

    fn closed(&mut self) {
        OPEN.with(|o| o.set(None));
        // However the setup is left (Done, Skip, Esc, the close button), it doesn't come back by itself.
        if matches!(self.mode, Mode::Setup(_)) && !crate::ui::settings().setup_done {
            crate::ui::later(|| change(|s| s.setup_done = true));
        }
    }
}

/// Change a setting: save it, and everything showing it (this window too) follows.
pub(super) fn change(f: impl FnOnce(&mut Settings)) {
    let mut s = (*crate::ui::settings()).clone();
    f(&mut s);
    super::apply(s);
    settings_changed();
}

impl SettingsView {
    // ───────────────────────── sidebar and header ─────────────────────────

    fn sidebar(&mut self, ui: &mut Ui, s: &Settings, p: &Pal) {
        let c = ui.c;
        c.fill_rect(0.0, 0.0, SIDE - 1.0, H, Theme::with_alpha(p.fg, 0.03));
        c.fill_rect(SIDE - 1.0, 0.0, 1.0, H, p.line);
        // The sidebar and the header move the window.
        let side = ui.hit("side", 0.0, 0.0, SIDE, H);
        self.drag_window(ui, side, "side");

        // Brand: the logo, BarDock and its version.
        let name = ui.text("BarDock", &ts(13.0, Weight::Semibold));
        let ver = ui.text(&format!("Version {}", features::show(features::current())), &ts(11.0, Weight::Normal));
        let bh = (name.height.round() + ver.height.round()).max(30.0);
        menu::draw_logo(c, 18.0, 20.0 + snap(ui, (bh - 30.0) / 2.0), 30.0);
        let ny = 20.0 + snap(ui, (bh - name.height.round() - ver.height.round()) / 2.0);
        c.text(&name, 58.0, ny, p.fg);
        c.text(&ver, 58.0, ny + name.height.round(), p.sub);
        let nav_top = snap(ui, 20.0 + bh + 16.0);

        match self.mode.clone() {
            Mode::Settings => {
                // The pill slides to the section: 300 ms growing at Full, 160 ms at Reduced.
                let level = motion::current();
                let target = nav_top + self.section as f32 * NAV_STEP;
                let (ms, curve): (f32, fn(f32) -> f32) = match level { Level::Full => (300.0, grow), Level::Reduced => (160.0, ease), Level::Off => (0.0, ease) };
                let py = self.tw(ui, "pill", target, ms, curve);
                c.fill_round(10.0, py, SIDE - 21.0, 36.0, 8.0, Theme::with_alpha(p.accent, if p.dark { 0.32 } else { 0.18 }));
                for (i, sec) in pages::SECTIONS.iter().enumerate() {
                    let y = nav_top + i as f32 * NAV_STEP;
                    let h = ui.hit(("nav", i), 10.0, y, SIDE - 21.0, 36.0);
                    if h.hovered && i != self.section { c.fill_round(10.0, y, SIDE - 21.0, 36.0, 8.0, p.hover); }
                    ui.icon(sec.icon, 20.0, y + 10.0, 16.0, 1.7, p.fg);
                    if let Some(f) = sec.fill { c.fill_icon(f, 20.0, y + 10.0, 16.0, p.fg); }
                    // WPF centres the icon-and-name row, then rounds: the name lands a pixel lower than its own middle.
                    ui.label_mid(sec.name, 46.0, y + 1.0, 36.0, &ts(13.0, Weight::Normal), p.fg);
                    let k = crate::ui::id(("nav", i));
                    let go = self.stop(ui, k, 10.0, y, SIDE - 21.0, 36.0);
                    self.ring(ui, k, 10.0, y, SIDE - 21.0, 36.0, 8.0, p);
                    if h.clicked || go { self.acts.push(Act::Nav(i)); }
                }
            }
            Mode::Setup(step) => {
                for (i, (name, _)) in pages::STEPS.iter().enumerate() {
                    let y = nav_top + i as f32 * NAV_STEP;
                    let (cur, done) = (i == step, i < step);
                    if cur { c.fill_round(10.0, y, SIDE - 21.0, 36.0, 8.0, Theme::with_alpha(p.accent, if p.dark { 0.22 } else { 0.14 })); }
                    let h = ui.hit(("step", i), 10.0, y, SIDE - 21.0, 36.0);
                    let (rx, ry) = (20.0, y + 7.0);
                    if done { c.fill_ellipse(rx + 11.0, ry + 11.0, 11.0, 11.0, Theme::with_alpha(p.accent, 0.35)); }
                    c.stroke_ellipse(rx + 11.0, ry + 11.0, 10.25, 10.25, 1.5, if cur { p.accent } else { Theme::with_alpha(p.fg, 0.25) });
                    let num = if done { "✓".to_string() } else { (i + 1).to_string() };
                    let nt = ui.text(&num, &ts(11.0, Weight::Normal));
                    c.text(&nt, rx + snap(ui, (22.0 - nt.width) / 2.0), ry + snap(ui, (22.0 - nt.height.round()) / 2.0), if cur || done { p.fg } else { p.sub });
                    ui.label_mid(name, 52.0, y + 1.0, 36.0, &ts(13.0, if cur { Weight::Semibold } else { Weight::Normal }), if cur || done { p.fg } else { p.sub });
                    if h.clicked { self.acts.push(Act::Step(i)); }
                }
            }
            Mode::News { .. } => {
                let t = ui.text("Nothing here changes until you flip a switch. This window comes once after an update; it’s in Settings › General after that.", &ts_wrap(12.0, SIDE - 1.0 - 20.0 - 20.0));
                c.text(&t, 20.0, nav_top + 4.0, p.sub);
            }
        }
        let _ = s;
    }

    /// Pressing on the sidebar's or the header's background moves the window (WPF's DragMove).
    fn drag_window(&mut self, _ui: &mut Ui, h: Hit, _key: &str) {
        if h.pressed && !self.side_was_down {
            if let Some(hwnd) = self.hwnd_now() {
                let raw = hwnd.0 as isize;
                // SAFETY: a stale HWND is safe to pass (Windows checks it; the Settings window may have closed in between), and the messages carry plain numbers, no pointers.
                crate::ui::later(move || unsafe {
                    let hwnd = HWND(raw as _);
                    let _ = ReleaseCapture();
                    SendMessageW(hwnd, WM_NCLBUTTONDOWN, WPARAM(HTCAPTION as usize), LPARAM(0));
                    // The move loop took the button's release: let the panel know it's up (far outside, so not a click).
                    let _ = PostMessageW(hwnd, WM_LBUTTONUP, WPARAM(0), LPARAM(((-30000i32 as u16 as u32) | ((-30000i32 as u16 as u32) << 16)) as isize));
                });
            }
        }
        self.side_was_down = h.pressed;
    }

    fn hwnd_now(&mut self) -> Option<HWND> {
        if self.hwnd.is_none() { self.hwnd = OPEN.with(|o| o.get()).map(|h| HWND(h as _)); }
        self.hwnd
    }

    fn header(&mut self, ui: &mut Ui, p: &Pal) {
        let c = ui.c;
        let head = ui.hit("head", SIDE, 0.0, W - SIDE, 56.0);
        if !head.pressed { self.side_was_down = self.side_was_down && ui.st.down; }
        self.drag_window_head(ui, head);
        let title = match &self.mode {
            Mode::Settings => pages::SECTIONS[self.section].name.to_string(),
            Mode::Setup(0) => "Welcome to BarDock".to_string(),
            Mode::Setup(i) => pages::STEPS[*i].0.to_string(),
            Mode::News { .. } => format!("New in BarDock {}", features::show(features::current())),
        };
        let t = ui.text(&title, &TextStyle { size: 20.0, weight: Weight::Semibold, family: Family::Display, ..Default::default() });
        c.text(&t, BX, 14.0 + snap(ui, (32.0 - t.height.round()) / 2.0), p.fg);
        if self.icon_button(ui, "close", "Close settings", W - 14.0 - 32.0, 14.0, 32.0, 8.0, menu::icons::CLOSE, 14.0, 1.8, p.fg, Theme::with_alpha(p.fg, 0.13)) {
            self.acts.push(Act::Close);
        }
    }

    fn drag_window_head(&mut self, ui: &mut Ui, h: Hit) {
        // Its own edge detector: the sidebar's is separate.
        let was = ui.st.mem.get(&crate::ui::id("head_down")).copied().unwrap_or(0.0) > 0.0;
        if h.pressed && !was {
            if let Some(hwnd) = self.hwnd_now() {
                let raw = hwnd.0 as isize;
                // SAFETY: a stale HWND is safe to pass (Windows checks it; the Settings window may have closed in between), and the messages carry plain numbers, no pointers.
                crate::ui::later(move || unsafe {
                    let hwnd = HWND(raw as _);
                    let _ = ReleaseCapture();
                    SendMessageW(hwnd, WM_NCLBUTTONDOWN, WPARAM(HTCAPTION as usize), LPARAM(0));
                    let _ = PostMessageW(hwnd, WM_LBUTTONUP, WPARAM(0), LPARAM(((-30000i32 as u16 as u32) | ((-30000i32 as u16 as u32) << 16)) as isize));
                });
            }
        }
        ui.st.mem.insert(crate::ui::id("head_down"), if h.pressed { 1.0 } else { 0.0 });
    }

    // ───────────────────────── footer (setup, What's new) ─────────────────────────

    fn footer(&mut self, ui: &mut Ui, s: &Settings, p: &Pal) {
        let c = ui.c;
        let fy = H - FOOTER_H;
        c.fill_rect(SIDE, fy, W - SIDE, 1.0, p.line);
        let (y, right) = (fy + 11.0, BX + BW);
        match self.mode.clone() {
            Mode::Setup(step) => {
                let last = step == pages::STEPS.len() - 1;
                if !last {
                    let t = ui.text("Skip setup", &ts(12.5, Weight::Normal));
                    let ty = y + snap(ui, (30.0 - t.height.round()) / 2.0);
                    c.text(&t, BX, ty, p.sub);
                    if ui.hit("skip", BX, ty, t.width, t.height.round()).clicked { self.acts.push(Act::Close); }
                }
                let next = if last { "Done".to_string() } else { format!("Next: {}", pages::STEPS[step + 1].0) };
                let nw = self.button_w(ui, &next, Weight::Semibold);
                let mut x = right - nw;
                if self.accent_button(ui, "next", x, y, nw, &next, p) { self.acts.push(if last { Act::Close } else { Act::Step(step + 1) }); }
                if step > 0 {
                    let bw = self.button_w(ui, "Back", Weight::Normal);
                    x -= 8.0 + bw;
                    if self.text_button(ui, "back", x, y, bw, 30.0, "Back", false, p) { self.acts.push(Act::Step(step - 1)); }
                }
                let t = ui.text(&format!("{} on", pages::extras_on(s)), &ts(12.5, Weight::Normal));
                c.text(&t, snap(ui, x - 8.0 - 12.0 - t.width), y + snap(ui, (30.0 - t.height.round()) / 2.0), p.sub);
            }
            Mode::News { added, now_on, .. } => {
                let all: Vec<usize> = added.iter().chain(now_on.iter()).copied().collect();
                let on = all.iter().filter(|&&i| (features::ALL[i].get)(s)).count();
                if on < all.len() {
                    let bw = self.button_w(ui, "Turn all on", Weight::Normal);
                    if self.text_button(ui, "allon", BX, y, bw, 30.0, "Turn all on", false, p) { self.acts.push(Act::Button("turn_all_on".into())); }
                }
                let dw = self.button_w(ui, "Done", Weight::Semibold);
                let x = right - dw;
                if self.accent_button(ui, "done", x, y, dw, "Done", p) { self.acts.push(Act::Close); }
                if !all.is_empty() {
                    let t = ui.text(&format!("{} of {} on", on, all.len()), &ts(12.5, Weight::Normal));
                    c.text(&t, snap(ui, x - 8.0 - 12.0 - t.width), y + snap(ui, (30.0 - t.height.round()) / 2.0), p.sub);
                }
            }
            Mode::Settings => {}
        }
    }

    // ───────────────────────── the body: blurb and rows ─────────────────────────

    fn rows(&self, s: &Settings) -> pages::Rows {
        let news = match &self.mode { Mode::News { added, now_on, from } => Some((added.as_slice(), now_on.as_slice(), from.is_some())), _ => None };
        let cx = pages::Ctx { startup: self.startup, printer_test: self.printer_test.as_deref(), news };
        match &self.mode {
            Mode::Settings => pages::section_rows(pages::SECTIONS[self.section].id, s, &cx),
            Mode::Setup(i) => pages::setup_rows(*i, s, &cx),
            Mode::News { .. } => pages::news_rows(s, &cx),
        }
    }

    fn blurb(&self) -> String {
        match &self.mode {
            Mode::Settings => pages::SECTIONS[self.section].blurb.to_string(),
            Mode::Setup(i) => pages::STEPS[*i].1.to_string(),
            Mode::News { from: Some(from), .. } => format!("Since you last used BarDock ({}). Switch on what you want; everything else stays as you had it. All of it is in Settings too.", features::show(*from)),
            Mode::News { .. } => "What this version added, and what it turns on for new installs. All of it is in Settings too.".to_string(),
        }
    }

    fn body(&mut self, ui: &mut Ui, s: &Settings, p: &Pal, top: f32, bottom: f32, level: Level) {
        let c = ui.c;
        // The section's rows come in as you move to it.
        if self.live() && self.shown != Some(self.section) {
            if self.shown.is_some() && level != Level::Off {
                self.tw_start("body_fade", 0.0, 1.0, if level == Level::Full { 200.0 } else { 150.0 }, ease);
                if level == Level::Full { self.tw_start("body_move", 8.0, 0.0, 260.0, ease); }
            }
            self.shown = Some(self.section);
        }
        let opacity = self.tw_now(ui, "body_fade", 1.0);
        let dy = self.tw_now(ui, "body_move", 0.0);

        if let Some(r) = extra(|e| e.printer_test.take()) { self.printer_test = Some(r); }
        let rows = self.rows(s);
        let blurb = ui.text(&self.blurb(), &ts_wrap(12.5, BW));
        let heights: Vec<f32> = rows.0.iter().map(|it| self.item_h(ui, it, s)).collect();
        let group_h = heights.iter().sum::<f32>() + heights.len().saturating_sub(1) as f32 + 2.0;
        let content_h = blurb.height.round() + 12.0 + group_h + 24.0;
        let view_h = bottom - top;
        let max = (content_h - view_h).max(0.0);
        let notches = ui.wheel_in(SIDE, top, W - SIDE, view_h);
        if notches != 0.0 { self.scroll -= notches * 48.0; }
        self.scroll = self.scroll.clamp(0.0, max);

        let y0 = top - self.scroll + dy;
        self.clip = (top, bottom);
        let first_stop = ui.tab_count();
        let me: *mut SettingsView = self;
        let ui_ptr: *mut Ui = ui;
        c.layer(Some((SIDE, top, W - SIDE, view_h, 0.0)), opacity, || {
            // SAFETY: layer only runs the closure, now; nothing else holds `self` or `ui` meanwhile.
            let (me, ui) = unsafe { (&mut *me, &mut *ui_ptr) };
            c.text(&blurb, BX, y0, p.sub);
            let gy = snap(ui, y0 + blurb.height.round() + 12.0);
            c.fill_round(BX, gy, BW, group_h, 10.0, p.group);
            let mut y = gy + 1.0;
            for (i, it) in rows.0.iter().enumerate() {
                if i > 0 { c.fill_rect(BX + 1.0, y, BW - 2.0, 1.0, p.line); y += 1.0; }
                let h = heights[i];
                // Out of sight it's only there for the Tab key, once the keyboard is moving the focus.
                if (y + h >= top && y <= bottom) || ui.tabbing() { me.item(ui, it, i, BX + 1.0, y, BW - 2.0, h, s, p); }
                y += h;
            }
            c.edge_round(BX, gy, BW, group_h, 10.0, p.line);
        });
        self.clip = (0.0, H);
        // Tab to something out of sight scrolls just enough to show it (WPF's BringIntoView).
        if let Some([_, ry, _, rh]) = ui.tabbed_to(first_stop) {
            let want = if ry < top { self.scroll - (top - ry) } else if ry + rh > bottom { self.scroll + (ry + rh - bottom) } else { self.scroll };
            let want = want.clamp(0.0, max);
            if want != self.scroll { self.scroll = want; ui.redraw(); }
        }
    }

    fn item_h(&mut self, ui: &mut Ui, it: &Item, s: &Settings) -> f32 {
        match it {
            Item::Row(r) => {
                let (cw, ch) = self.ctl_size(ui, &r.ctl);
                let tw = 580.0 - cw - 16.0;
                (46f32).max(self.row_text_h(ui, r, tw).max(ch)) + 12.0
            }
            Item::Caption(t) => 12.0 + ui.text(t, &ts(10.5, Weight::Semibold)).height.round() + 6.0,
            Item::Apps => {
                let head = ui.text("Apps in the dock", &ts(13.0, Weight::Normal)).height.round()
                    + 2.0 + ui.text(APPS_NOTE, &ts_wrap(11.5, 580.0)).height.round() + 8.0;
                10.0 + head + s.pinned.len() as f32 * 42.0 + 12.0
            }
            Item::Stacks => {
                let bw = self.button_w(ui, "Add a folder…", Weight::Normal);
                let titles = ui.text("Stacks", &ts(13.0, Weight::Normal)).height.round() + 2.0 + ui.text(STACKS_NOTE, &ts_wrap(11.5, 580.0 - bw - 12.0)).height.round() + 8.0;
                10.0 + titles.max(30.0) + s.stacks.len() as f32 * 44.0 + 12.0
            }
            Item::Cc => {
                let note = ui.text(CC_NOTE, &ts_wrap(11.5, 566.0)).height.round();
                let reset = if pages::cc_is_default(s) { 0.0 } else { 36.0 };
                4.0 + ui.text("Modules", &ts(13.0, Weight::Normal)).height.round() + 2.0 + note + 8.0 + pages::MODULES.len() as f32 * 46.0 + reset + 10.0
            }
            Item::Calendar => {
                let n = cal_links(s).len();
                let list = if n > 0 { 2.0 + n as f32 * 40.0 + 4.0 } else { 0.0 };
                let err = extra(|e| e.cal_error.clone());
                let err = if err.is_empty() { 0.0 } else { 4.0 + ui.text(&err, &ts_wrap(11.5, 566.0 - 12.0)).height.round() };
                4.0 + ui.text("Calendar links", &ts(13.0, Weight::Normal)).height.round() + 2.0 + ui.text(CAL_NOTE, &ts_wrap(11.5, 566.0 - 12.0)).height.round() + 6.0 + list + 30.0 + err + 10.0
            }
            Item::Weather => {
                let (uw, _) = self.seg_size(ui, pages::UNIT_OPTIONS, &s.weather_unit);
                let titles = ui.text("Place", &ts(13.0, Weight::Normal)).height.round() + 2.0 + ui.text(PLACE_NOTE, &ts_wrap(11.5, 566.0 - uw - 12.0)).height.round() + 6.0;
                let chosen = 2.0 + ui.text("No place chosen yet", &ts(12.5, Weight::Normal)).height.round() + 8.0;
                let (n, status) = extra(|e| (e.places.len(), e.place_status.clone()));
                let results = if n > 0 { 4.0 + n as f32 * 32.0 } else { 0.0 };
                let status = if status.is_empty() { 0.0 } else { 6.0 + ui.text(&status, &ts(11.5, Weight::Normal)).height.round() };
                4.0 + titles.max(32.0) + chosen + 30.0 + results + 8.0 + 30.0 + status + 10.0
            }
        }
    }

    fn row_text_h(&mut self, ui: &mut Ui, r: &Row, tw: f32) -> f32 {
        let l = ui.text(&r.label, &ts_cut(13.0, Weight::Normal, tw)).height.round();
        l + r.note.as_ref().map_or(0.0, |n| 2.0 + ui.text(n, &ts_wrap(11.5, tw)).height.round())
    }

    #[allow(clippy::too_many_arguments)]
    fn item(&mut self, ui: &mut Ui, it: &Item, index: usize, x: f32, y: f32, w: f32, h: f32, s: &Settings, p: &Pal) {
        let c = ui.c;
        match it {
            Item::Row(r) => {
                let (cw, ch) = self.ctl_size(ui, &r.ctl);
                let (cx, cy, cwid, chgt) = (x + 14.0, y + 6.0, w - 28.0, h - 12.0);
                let tw = cwid - cw - 16.0;
                let row_hit = if matches!(r.ctl, Ctl::Toggle(_)) { Some(self.hit(ui, ("row", index, &r.key), x, y, w, h)) } else { None };
                let th = self.row_text_h(ui, r, tw);
                let ty = cy + snap(ui, (chgt - th) / 2.0);
                let lt = ui.text(&r.label, &ts_cut(13.0, Weight::Normal, tw));
                c.text(&lt, cx, ty, p.fg);
                if let Some(n) = &r.note {
                    let nt = ui.text(n, &ts_wrap(11.5, tw));
                    c.text(&nt, cx, ty + lt.height.round() + 2.0, p.sub);
                }
                let (kx, ky) = (snap(ui, cx + cwid - cw), cy + snap(ui, (chgt - ch) / 2.0));
                self.ctl(ui, &r.ctl, &r.key, index, kx, ky, cw, ch, s, p);
                if let (Some(hit), Ctl::Toggle(on)) = (row_hit, &r.ctl) {
                    if hit.clicked { self.acts.push(Act::Toggle(r.key.clone(), !on)); }
                }
            }
            Item::Caption(t) => {
                let tt = ui.text(t, &ts(10.5, Weight::Semibold));
                c.text(&tt, x + 16.0, y + 12.0, p.sub);
            }
            Item::Apps => self.apps(ui, x + 14.0, y + 10.0, w - 28.0, s, p),
            Item::Stacks => self.stacks(ui, x + 14.0, y + 10.0, w - 28.0, s, p),
            Item::Cc => self.cc(ui, x + 28.0, y + 4.0, w - 42.0, s, p),
            Item::Calendar => self.calendar(ui, x + 28.0, y + 4.0, w - 42.0, p),
            Item::Weather => self.weather(ui, x + 28.0, y + 4.0, w - 42.0, s, p),
        }
    }

    // ───────────────────────── controls ─────────────────────────

    fn ctl_size(&mut self, ui: &mut Ui, ctl: &Ctl) -> (f32, f32) {
        match ctl {
            Ctl::Toggle(_) => (40.0, 24.0),
            Ctl::Seg(o, cur) => self.seg_size(ui, o, cur),
            Ctl::Button(t) => (self.button_w(ui, t, Weight::Normal), 30.0),
            Ctl::Swatches => (6.0 * 34.0, 30.0),
            Ctl::Size => (28.0 + 6.0 + 144.0 + 6.0 + 28.0 + 6.0 + 42.0, 28.0),
            Ctl::Dropdown(o, cur) => (self.button_w(ui, &dropdown_label(o, cur), Weight::Normal).max(170.0), 30.0),
            Ctl::Hotkey(k) => {
                let shown = self.hotkey_text(k);
                (ui.text(&shown, &ts(12.0, Weight::Semibold)).width.round().max(100.0) + 20.0, 28.0)
            }
            Ctl::Field { .. } => (220.0, 30.0),
            Ctl::Nothing => (0.0, 0.0),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn ctl(&mut self, ui: &mut Ui, ctl: &Ctl, key: &str, index: usize, x: f32, y: f32, w: f32, h: f32, s: &Settings, p: &Pal) {
        let c = ui.c;
        match ctl {
            Ctl::Toggle(on) => {
                c.fill_round(x, y, 40.0, 24.0, 12.0, if *on { p.accent } else { p.track_off });
                c.fill_ellipse(x + if *on { 19.0 } else { 3.0 } + 9.0, y + 12.0, 9.0, 9.0, Rgba(255, 255, 255, 255));
                // The row takes the clicks; the switch itself is the Tab stop.
                let k = crate::ui::id(("sw", key, index));
                if self.stop(ui, k, x, y, 40.0, 24.0) { self.acts.push(Act::Toggle(key.into(), !on)); }
                self.ring(ui, k, x, y, 40.0, 24.0, 12.0, p);
            }
            Ctl::Seg(o, cur) => {
                if let Some(k) = self.segments(ui, (key, index), x, y, o, cur, p) { self.acts.push(Act::Choose(key.into(), k.into())); }
            }
            Ctl::Button(t) => {
                if self.text_button(ui, ("btn", key, index), x, y, w, h, t, false, p) { self.acts.push(Act::Button(key.into())); }
            }
            Ctl::Swatches => {
                for (i, (hex, name)) in pages::ACCENTS.iter().enumerate() {
                    let col = Theme::parse(hex, p.accent);
                    let on = s.accent.eq_ignore_ascii_case(hex);
                    let (sx, cx, cy) = (x + i as f32 * 34.0 + 2.0, x + i as f32 * 34.0 + 17.0, y + 15.0);
                    if on { c.stroke_ellipse(cx, cy, 14.0, 14.0, 2.0, col); }
                    c.fill_ellipse(cx, cy, 10.0, 10.0, col);
                    let hit = self.hit(ui, ("swatch", i), sx, y, 30.0, 30.0);
                    ui.tip(&hit, *name);
                    let go = self.stop(ui, hit_id(("swatch", i)), sx, y, 30.0, 30.0);
                    self.ring(ui, hit_id(("swatch", i)), sx, y, 30.0, 30.0, 15.0, p);
                    if hit.clicked || go { self.acts.push(Act::Choose("accent".into(), hex.to_string())); }
                }
            }
            Ctl::Size => self.size_slider(ui, x, y, s, p),
            Ctl::Dropdown(o, cur) => {
                if self.text_button(ui, ("dd", key), x, y, w, h, &dropdown_label(o, cur), false, p) {
                    self.acts.push(Act::Dropdown { key: key.into(), opts: o, cur: cur.clone(), x, y: y + h });
                }
            }
            Ctl::Hotkey(k) => {
                let listening = self.listen.as_deref() == Some(key);
                c.fill_round(x, y, w, h, 6.0, Theme::with_alpha(p.fg, if p.dark { 0.08 } else { 0.06 }));
                c.edge_round(x, y, w, h, 6.0, if listening { p.accent } else { p.line });
                let shown = if listening { self.listen_note.unwrap_or("Press keys…").to_string() } else { self.hotkey_text(k) };
                let t = ui.text(&shown, &ts(12.0, Weight::Semibold));
                c.text(&t, x + snap(ui, (w - t.width) / 2.0), y + snap(ui, (h - t.height.round()) / 2.0), p.fg);
                let hit = self.hit(ui, ("hk", key), x, y, w, h);
                ui.tip(&hit, "Click, then press the new shortcut (Esc to keep this one)");
                // A Tab stop, but only a click starts listening (as in WPF, where Enter does nothing here).
                let k = hit_id(("hk", key));
                ui.tab_stop(k, x, y, w, h);
                self.ring(ui, k, x, y, w, h, 6.0, p);
                if hit.clicked { self.listen = Some(key.into()); self.listen_note = None; ui.take_focus(k); }
            }
            Ctl::Field { value, example, secret } => {
                // A secret (access code, API key) is WPF's PasswordBox: the same box, drawn as dots.
                self.masking = *secret;
                self.field(ui, key, value, example, x, y, w, h, p);
                self.masking = false;
            }
            Ctl::Nothing => {}
        }
    }

    fn hotkey_text(&self, k: &str) -> String { k.to_string() }

    fn edit_style(p: &Pal, hint: Option<&str>) -> EditStyle {
        EditStyle {
            size: 12.5, weight: Weight::Normal, family: Family::Text, fg: p.fg, selection: p.accent,
            hint: hint.map(|h| h.to_string()), hint_color: p.sub, hint_dx: 1.0, inset: edit::INSET, mask: None,
        }
    }

    /// A text box in its frame; the text area is (x, y, w, h) inside a 1 px border and 6 px of padding.
    /// Outside the body's visible part it's only drawn (its hits would land on the preview or the footer).
    #[allow(clippy::too_many_arguments)]
    fn text_box(&mut self, ui: &mut Ui, key: &str, initial: &str, x: f32, y: f32, w: f32, h: f32, frame: Frame, hint: Option<&str>, p: &Pal) -> (EditOut, bool) {
        let ek = ("box", key);
        ui.tab_stop(edit::focus_id(ek), x, y, w, h);
        let inside = y >= self.clip.0 && y + h <= self.clip.1;
        let focused = inside && edit::has_focus(ui, ek);
        let hovered = inside && ui.st.mouse.is_some_and(|(mx, my)| mx >= x && mx < x + w && my >= y && my < y + h);
        edit::frame(ui, frame, x, y, w, h, focused, hovered);
        let mut st = Self::edit_style(p, hint);
        if self.masking { st.mask = Some('\u{25CF}'); }
        let (e, was) = self.edits.entry(key.to_string()).or_insert_with(|| (Edit::new(initial), false));
        if !inside {
            let text = if st.mask.is_some() { "\u{25CF}".repeat(e.text().chars().count()) } else { e.text() };
            let (shown, col) = if text.is_empty() { (hint.unwrap_or("").to_string(), p.sub) } else { (text, p.fg) };
            let t = ui.text(&shown, &ts_cut(12.5, Weight::Normal, w - 16.0));
            let dx = if col == p.sub { st.hint_dx } else { 0.0 };
            ui.c.text(&t, x + 1.0 + 6.0 + edit::INSET + dx, y + snap(ui, (h - t.height.round()) / 2.0), col);
            return (EditOut::default(), false);
        }
        let out = e.ui(ui, ek, x + 7.0, y + 1.0, w - 14.0, h - 2.0, &st);
        let lost = *was && !out.focused;
        *was = out.focused;
        (out, lost)
    }

    /// SettingsExtras.Field: WPF's own TextBox, kept when Enter is pressed or the keyboard leaves it. An example
    /// value, if there is one, is its tooltip ("e.g. …").
    #[allow(clippy::too_many_arguments)]
    fn field(&mut self, ui: &mut Ui, key: &str, value: &str, example: &str, x: f32, y: f32, w: f32, h: f32, p: &Pal) {
        let (out, lost) = self.text_box(ui, key, value, x, y, w, h, Frame::Wpf { bg: p.ctrl, border: p.line }, None, p);
        // The box's own hit is inside the edit, so the tooltip goes on a hit made from its hover.
        if out.hovered && !example.is_empty() {
            ui.tip(&Hit { hovered: true, id: crate::ui::id(("field-tip", key)), ..Default::default() }, format!("e.g. {example}"));
        }
        if out.enter || lost {
            let v = self.edits.get(key).map(|e| e.0.text().trim().to_string()).unwrap_or_default();
            if v != value {
                self.printer_test = None;
                let key = key.to_string();
                change(move |s| pages::set_text(s, &key, &v));
            }
        }
    }

    pub(super) fn seg_size(&mut self, ui: &mut Ui, opts: &[(&str, &str)], cur: &str) -> (f32, f32) {
        let mut w = 4.0;
        for (i, (k, l)) in opts.iter().enumerate() {
            let on = k.eq_ignore_ascii_case(cur);
            w += ui.text(l, &ts(12.0, if on { Weight::Semibold } else { Weight::Normal })).width.round() + 22.0 + if i > 0 { 2.0 } else { 0.0 };
        }
        (w, 32.0)
    }

    #[allow(clippy::too_many_arguments)]
    fn segments(&mut self, ui: &mut Ui, key: impl Hash + Copy, x: f32, y: f32, opts: &'static [(&'static str, &'static str)], cur: &str, p: &Pal) -> Option<&'static str> {
        let c = ui.c;
        let (w, _) = self.seg_size(ui, opts, cur);
        c.fill_round(x, y, w, 32.0, 8.0, p.ctrl);
        let mut sx = x + 2.0;
        let mut out = None;
        for (i, (k, l)) in opts.iter().enumerate() {
            let on = k.eq_ignore_ascii_case(cur);
            let t = ui.text(l, &ts(12.0, if on { Weight::Semibold } else { Weight::Normal }));
            let bw = t.width.round() + 22.0;
            if on { c.fill_round(sx, y + 2.0, bw, 28.0, 6.0, p.ctrl_on); }
            c.text(&t, sx + 11.0, snap(ui, y + 2.0 + (28.0 - t.height.round()) / 2.0), if on { p.fg } else { p.sub });
            let hit = self.hit(ui, ("seg", key, i), sx, y + 2.0, bw, 28.0);
            let go = self.stop(ui, hit_id(("seg", key, i)), sx, y + 2.0, bw, 28.0);
            self.ring(ui, hit_id(("seg", key, i)), sx, y + 2.0, bw, 28.0, 6.0, p);
            if hit.clicked || go { out = Some(*k); }
            sx += bw + 2.0;
        }
        out
    }

    pub(super) fn button_w(&mut self, ui: &mut Ui, label: &str, weight: Weight) -> f32 {
        ui.text(label, &ts(12.5, weight)).width.round() + 28.0
    }

    #[allow(clippy::too_many_arguments)]
    fn text_button(&mut self, ui: &mut Ui, key: impl Hash, x: f32, y: f32, w: f32, h: f32, label: &str, centre: bool, p: &Pal) -> bool {
        let k = hit_id(&key);
        let hit = self.hit(ui, key, x, y, w, h);
        ui.c.fill_round(x, y, w, h, 7.0, if hit.hovered { Theme::with_alpha(p.fg, 0.14) } else { p.ctrl });
        let t = ui.text(label, &ts(12.5, Weight::Normal));
        let tx = if centre { x + snap(ui, (w - t.width) / 2.0) } else { x + 14.0 };
        ui.c.text(&t, tx, y + snap(ui, (h - t.height.round()) / 2.0), p.fg);
        let go = self.stop(ui, k, x, y, w, h);
        self.ring(ui, k, x, y, w, h, 7.0, p);
        hit.clicked || go
    }

    fn accent_button(&mut self, ui: &mut Ui, key: &str, x: f32, y: f32, w: f32, label: &str, p: &Pal) -> bool {
        let hit = self.hit(ui, ("accent", key), x, y, w, 30.0);
        ui.c.fill_round(x, y, w, 30.0, 7.0, if hit.hovered { lighter(p.accent) } else { p.accent });
        let t = ui.text(label, &ts(12.5, Weight::Semibold));
        ui.c.text(&t, x + 14.0, y + snap(ui, (30.0 - t.height.round()) / 2.0), Rgba(255, 255, 255, 255));
        let k = hit_id(("accent", key));
        let go = self.stop(ui, k, x, y, w, 30.0);
        self.ring(ui, k, x, y, w, 30.0, 7.0, p);
        hit.clicked || go
    }

    /// Ui.Button: a flat square button with a line icon, a soft highlight under the pointer and its tooltip.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn icon_button(&mut self, ui: &mut Ui, key: impl Hash, tip: &str, x: f32, y: f32, size: f32, r: f32, icon: &str, icon_size: f32, thick: f32, col: Rgba, hover: Rgba) -> bool {
        let hit = self.hit(ui, key, x, y, size, size);
        ui.tip(&hit, tip);
        if hit.hovered { ui.c.fill_round(x, y, size, size, r, hover); }
        ui.icon(icon, x + (size - icon_size) / 2.0, y + (size - icon_size) / 2.0, icon_size, thick, col);
        hit.clicked
    }

    /// − [track] + and the size. Drag along the track or use the buttons; steps of 4 px.
    fn size_slider(&mut self, ui: &mut Ui, x: f32, y: f32, s: &Settings, p: &Pal) {
        let c = ui.c;
        let (min, max, tw) = (32.0f32, 96.0f32, 128.0f32);
        if self.text_button(ui, "smaller", x, y, 28.0, 28.0, "−", true, p) { self.acts.push(Act::Size((s.dock_icon_size - 4).max(32))); }
        let (trx, try_) = (x + 34.0, y + 4.0);
        let at = |mx: f32| ((min + (((mx - trx) - 8.0) / tw * (max - min) / 4.0).round() * 4.0).clamp(min, max)) as i32;
        let hit = self.hit(ui, "track", trx, try_, tw + 16.0, 20.0);
        if let Some((mx, _)) = ui.dragging("track") { self.slider = Some(at(mx)); }
        else if let Some(v) = self.slider.take() { self.acts.push(Act::Size(v)); }
        let _ = hit;
        let size = self.slider.unwrap_or(s.dock_icon_size) as f32;
        let f = (size - min) / (max - min);
        c.fill_round(trx + 8.0, try_ + 8.0, tw, 4.0, 2.0, p.track_off);
        c.fill_round(trx + 8.0, try_ + 8.0, (tw * f).max(0.1), 4.0, 2.0, p.accent);
        draw::knob(c, trx + tw * f + 8.0, try_ + 10.0, 8.0);
        if self.text_button(ui, "bigger", x + 184.0, y, 28.0, 28.0, "+", true, p) { self.acts.push(Act::Size((s.dock_icon_size + 4).min(96))); }
        let t = ui.text(&format!("{} px", size as i32), &ts(12.0, Weight::Normal));
        c.text(&t, x + 218.0 + 42.0 - t.width, y + snap(ui, (28.0 - t.height.round()) / 2.0), p.sub);
    }

    // ───────────────────────── the dock's apps and stacks ─────────────────────────

    fn apps(&mut self, ui: &mut Ui, x: f32, y: f32, w: f32, s: &Settings, p: &Pal) {
        let c = ui.c;
        let t = ui.text("Apps in the dock", &ts(13.0, Weight::Normal));
        c.text(&t, x, y, p.fg);
        let n = ui.text(APPS_NOTE, &ts_wrap(11.5, w));
        c.text(&n, x, y + t.height.round() + 2.0, p.sub);
        let top = y + t.height.round() + 2.0 + n.height.round() + 8.0;
        let ids = ids_of(&s.pinned);
        let accent = p.accent;
        self.drag_list(ui, 0, x, top, w, 42.0, &ids, |me, ui, i, ix, iy| {
            let pin = &s.pinned[i];
            let c = ui.c;
            c.fill_round(ix, iy, w, 38.0, 8.0, Theme::with_alpha(p.fg, 0.04));
            ui.icon("M9 5h.01M9 12h.01M9 19h.01M15 5h.01M15 12h.01M15 19h.01", ix + 8.0, iy + 12.0, 14.0, 2.8, p.sub);
            let (icx, icy) = (ix + 32.0, iy + 7.0);
            let downloads = pin.stack && pin.path == PinnedApp::DOWNLOADS_PATH;
            let name = if !pin.stack { pin.name.clone() } else if downloads { "Downloads".into() } else { folder_name(&pin.path) };
            if pin.stack { draw::folder(c, icx, icy, 24.0, draw::glyph_for(if downloads { PinnedApp::DOWNLOADS_PATH } else { &pin.path })); }
            else if let Some(img) = me.icon(ui, &pin.path) { ui.image(&img, icx, icy, 24.0, 24.0); }
            else {
                c.fill_round(icx, icy, 24.0, 24.0, 6.0, accent);
                let l = pin.name.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_else(|| "?".into());
                let lt = ui.text(&l, &ts(11.0, Weight::Bold));
                c.text(&lt, icx + snap(ui, (24.0 - lt.width) / 2.0), icy + snap(ui, (24.0 - lt.height.round()) / 2.0), Rgba(255, 255, 255, 255));
            }
            let rx = ix + w - 4.0 - 30.0;
            let nt = ui.text(&name, &ts_cut(13.0, Weight::Normal, rx - (ix + 66.0)));
            c.text(&nt, ix + 66.0, iy + snap(ui, (38.0 - nt.height.round()) / 2.0), p.fg);
            if me.icon_button(ui, ("rmpin", i), &format!("Remove {name} from the dock"), rx, iy + 4.0, 30.0, 7.0, menu::icons::CLOSE, 13.0, 1.8, p.sub, Theme::with_alpha(p.fg, 0.13)) {
                me.acts.push(Act::RemovePin(i));
            }
        });
    }

    fn stacks(&mut self, ui: &mut Ui, x: f32, y: f32, w: f32, s: &Settings, p: &Pal) {
        let c = ui.c;
        let bw = self.button_w(ui, "Add a folder…", Weight::Normal);
        if self.text_button(ui, "addstack", x + w - bw, y, bw, 30.0, "Add a folder…", false, p) { self.acts.push(Act::Button("add_stack".into())); }
        let t = ui.text("Stacks", &ts(13.0, Weight::Normal));
        let n = ui.text(STACKS_NOTE, &ts_wrap(11.5, w - bw - 12.0));
        let th = t.height.round() + 2.0 + n.height.round() + 8.0;
        let ty = y + snap(ui, (th.max(30.0) - th) / 2.0);
        c.text(&t, x, ty, p.fg);
        c.text(&n, x, ty + t.height.round() + 2.0, p.sub);
        let mut iy = y + th.max(30.0);
        for (i, st) in s.stacks.iter().enumerate() {
            c.fill_round(x, iy, w, 40.0, 8.0, Theme::with_alpha(p.fg, 0.04));
            draw::folder(c, x + 12.0, iy + 8.0, 24.0, draw::glyph_for(&st.path));
            let rx = x + w - 4.0 - 30.0;
            if self.icon_button(ui, ("rmstack", i), &format!("Remove {} from the dock", folder_name(&st.path)), rx, iy + 5.0, 30.0, 7.0, menu::icons::CLOSE, 13.0, 1.8, p.sub, Theme::with_alpha(p.fg, 0.13)) {
                self.acts.push(Act::RemoveStack(i));
            }
            let (vw, _) = self.seg_size(ui, pages::VIEW_OPTIONS, &st.view);
            let vx = rx - 6.0 - vw;
            if let Some(k) = self.segments(ui, ("sv", i), vx, iy + 4.0, pages::VIEW_OPTIONS, &st.view, p) { self.acts.push(Act::Choose(format!("stack_view:{i}"), k.into())); }
            let (sw, _) = self.seg_size(ui, pages::STACK_ICON_OPTIONS, &st.icon);
            let sx = vx - 10.0 - sw;
            if let Some(k) = self.segments(ui, ("si", i), sx, iy + 4.0, pages::STACK_ICON_OPTIONS, &st.icon, p) { self.acts.push(Act::Choose(format!("stack_icon:{i}"), k.into())); }
            let nw = sx - (x + 46.0);
            let nt = ui.text(&folder_name(&st.path), &ts_cut(13.0, Weight::Normal, nw));
            let pt = ui.text(&st.path, &ts_cut(11.0, Weight::Normal, nw));
            let ny = iy + snap(ui, (40.0 - nt.height.round() - pt.height.round()) / 2.0);
            c.text(&nt, x + 46.0, ny, p.fg);
            c.text(&pt, x + 46.0, ny + nt.height.round(), p.sub);
            iy += 44.0;
        }
    }

    // ───────────────────────── Control Center's modules ─────────────────────────

    fn cc(&mut self, ui: &mut Ui, x: f32, y: f32, w: f32, s: &Settings, p: &Pal) {
        let c = ui.c;
        let t = ui.text("Modules", &ts(13.0, Weight::Normal));
        c.text(&t, x, y, p.fg);
        let n = ui.text(CC_NOTE, &ts_wrap(11.5, w));
        c.text(&n, x, y + t.height.round() + 2.0, p.sub);
        let top = y + t.height.round() + 2.0 + n.height.round() + 8.0;
        let order = pages::cc_order(s);
        let ids: Vec<u64> = order.iter().map(|id| crate::ui::id(("cc", id))).collect();
        self.drag_list(ui, 1, x, top, w, 46.0, &ids, |me, ui, i, ix, iy| {
            let id = &order[i];
            let Some(m) = pages::module(id) else { return };
            let on = pages::cc_shown(s, id);
            let c = ui.c;
            c.fill_round(ix, iy, w, 42.0, 8.0, Theme::with_alpha(p.fg, 0.04));
            ui.icon("M9 5h.01M9 12h.01M9 19h.01M15 5h.01M15 12h.01M15 19h.01", ix + 8.0, iy + 14.0, 14.0, 2.8, p.sub);
            ui.icon(m.icon, ix + 32.0, iy + 13.0, 16.0, 1.8, if on { p.fg } else { p.sub });
            let swx = ix + w - 6.0 - 4.0 - 32.0;
            let tw = swx - 10.0 - (ix + 58.0);
            let nt = ui.text(m.name, &ts_cut(13.0, Weight::Normal, tw));
            let bt = ui.text(m.blurb, &ts_cut(11.0, Weight::Normal, tw));
            let ty = iy + snap(ui, (42.0 - nt.height.round() - bt.height.round()) / 2.0);
            c.text(&nt, ix + 58.0, ty, if on { p.fg } else { p.sub });
            c.text(&bt, ix + 58.0, ty + nt.height.round(), p.sub);
            let swy = iy + 11.0;
            c.fill_round(swx, swy, 32.0, 20.0, 10.0, if on { p.accent } else { p.track_off });
            c.fill_ellipse(swx + if on { 15.0 } else { 3.0 } + 7.0, swy + 10.0, 7.0, 7.0, Rgba(255, 255, 255, 255));
            let hit = me.hit(ui, ("ccsw", id), swx, swy, 32.0, 20.0);
            let k = hit_id(("ccsw", id));
            let go = me.stop(ui, k, swx, swy, 32.0, 20.0);
            me.ring(ui, k, swx, swy, 32.0, 20.0, 10.0, p);
            if hit.clicked || go { me.acts.push(Act::CcFlip(id.clone())); }
        });
        if !pages::cc_is_default(s) {
            let ry = top + order.len() as f32 * 46.0 + 6.0 - 4.0 + 4.0;
            let bw = self.button_w(ui, "Back to the default layout", Weight::Normal);
            if self.text_button(ui, "ccreset", x, ry, bw, 30.0, "Back to the default layout", false, p) { self.acts.push(Act::Button("cc_reset".into())); }
        }
    }

    /// A list whose items can be dragged to a new place: the item follows the pointer, the others slide aside
    /// (Slide: 200 ms CubicOut), and the new order is kept on release.
    #[allow(clippy::too_many_arguments)]
    fn drag_list(&mut self, ui: &mut Ui, list: u8, x: f32, top: f32, w: f32, step: f32, ids: &[u64],
        mut draw_item: impl FnMut(&mut SettingsView, &mut Ui, usize, f32, f32)) {
        // The order shown: the drag's while one goes on in this list.
        let order: Vec<usize> = match &self.drag {
            Some(d) if d.list == list && d.active => d.order.iter().filter_map(|id| ids.iter().position(|x| x == id)).collect(),
            _ => (0..ids.len()).collect(),
        };
        let order = if order.len() == ids.len() { order } else { (0..ids.len()).collect() };
        let mut dragged: Option<(usize, f32)> = None;
        let mut finished = false;
        for (slot, &i) in order.iter().enumerate() {
            let id = ids[i];
            let key = ("item", list, id);
            let rel = slot as f32 * step;
            let held = ui.dragging(key);
            match (&mut self.drag, held) {
                (Some(d), Some((_, my))) if d.id == id && d.list == list => {
                    if !d.active && (my - d.press_y).abs() > 4.0 { d.active = true; d.order = ids.to_vec(); }
                    if d.active {
                        // Its place: after every other item whose middle is above the pointer.
                        let others: Vec<u64> = d.order.iter().copied().filter(|&o| o != id).collect();
                        let mut idx = 0;
                        for (k, _) in others.iter().enumerate() {
                            if top + k as f32 * step + (step - 4.0) / 2.0 < my - (if k >= idx { 0.0 } else { 0.0 }) { idx = k + 1; }
                        }
                        let mut new = others;
                        new.insert(idx.min(new.len()), id);
                        if new != d.order { d.order = new; }
                        let yy = my - d.grab;
                        dragged = Some((i, yy));
                        ui.animate();
                        continue;
                    }
                }
                (Some(d), None) if d.id == id && d.list == list => { finished = true; }
                _ => {}
            }
            let h = self.hit(ui, key, x, top + self.tw_peek(("slide", list, id), rel), w, step - 4.0);
            if h.pressed && self.drag.as_ref().map_or(true, |d| d.id != id) {
                if let Some((_, my)) = ui.st.mouse {
                    let iy = top + self.tw_peek(("slide", list, id), rel);
                    self.drag = Some(Drag { list, id, press_y: my, grab: my - iy, active: false, order: ids.to_vec() });
                }
            }
            let yr = self.tw(ui, ("slide", list, id), rel, 200.0, cubic_out);
            draw_item(self, ui, i, x, top + yr);
        }
        if let Some((i, yy)) = dragged {
            let id = ids[i];
            // Keep the item where the pointer holds it; when let go it glides from there into its place.
            self.anims.insert(crate::ui::id(("slide", list, id)), Anim { from: yy - top, to: yy - top, start: Instant::now(), ms: 0.0, curve: cubic_out });
            let key = ("item", list, id);
            let _ = self.hit(ui, key, x, yy, w, step - 4.0);
            let me: *mut SettingsView = self;
            let up: *mut Ui = ui;
            ui.c.layer(None, 0.92, || {
                // SAFETY: as in body(): the closure runs now, with nothing else using these.
                let (me, ui) = unsafe { (&mut *me, &mut *up) };
                draw_item(me, ui, i, x, yy);
            });
        }
        if finished {
            if let Some(d) = self.drag.take() {
                if d.active {
                    let new: Vec<usize> = d.order.iter().filter_map(|id| ids.iter().position(|x| x == id)).collect();
                    if new.len() == ids.len() && new.iter().enumerate().any(|(a, &b)| a != b) {
                        self.acts.push(if list == 0 { Act::Pins(new) } else { Act::Cc(new.iter().map(|k| k.to_string()).collect()) });
                    }
                    ui.redraw();
                }
            }
        }
    }

    fn tw_peek(&self, key: impl Hash, rest: f32) -> f32 {
        self.anims.get(&crate::ui::id(key)).map_or(rest, |a| a.value())
    }

    // ───────────────────────── the calendar's links and the weather's place ─────────────────────────

    fn calendar(&mut self, ui: &mut Ui, x: f32, y: f32, w: f32, p: &Pal) {
        let c = ui.c;
        let t = ui.text("Calendar links", &ts(13.0, Weight::Normal));
        c.text(&t, x, y, p.fg);
        let n = ui.text(CAL_NOTE, &ts_wrap(11.5, w - 12.0));
        c.text(&n, x, y + t.height.round() + 2.0, p.sub);
        // The saved links (masked: they're secret addresses), each with its colour dot and a remove button.
        let mut ry = y + t.height.round() + 2.0 + n.height.round() + 6.0;
        let links = cal_links(&crate::ui::settings());
        if !links.is_empty() {
            ry += 2.0;
            for (i, m) in links.iter().enumerate() {
                c.fill_round(x, ry, w, 36.0, 8.0, Theme::with_alpha(p.fg, 0.04));
                c.fill_ellipse(x + 8.0 + 4.0 + 5.0, ry + 18.0, 5.0, 5.0, crate::bar::calendar_card::feed_color(i));
                let lt = ui.text(m, &ts_cut(12.5, Weight::Normal, w - 8.0 - 24.0 - 34.0));
                c.text(&lt, x + 8.0 + 24.0, ry + snap(ui, (36.0 - lt.height.round()) / 2.0), p.fg);
                if self.icon_button(ui, ("calrm", i), &format!("Remove the link {m}"), x + w - 4.0 - 30.0, ry + 3.0, 30.0, 7.0, menu::icons::CLOSE, 13.0, 1.8, p.sub, Theme::with_alpha(p.fg, 0.13)) {
                    let mut urls = crate::bar::calendar::load_urls(&crate::ui::settings());
                    if i < urls.len() { urls.remove(i); }
                    change(move |s| s.calendar_feeds_protected = crate::bar::calendar::protect_urls(&urls));
                }
                ry += 40.0;
            }
            ry += 4.0;
        }
        let bw = self.button_w(ui, "Add", Weight::Normal);
        let out = self.input(ui, "cal_link", x, ry, w - 8.0 - bw, "https://… or webcal://…", p);
        if out.changed && extra(|e| !e.cal_error.is_empty()) { extra(|e| e.cal_error.clear()); ui.redraw(); }
        let add = self.text_button(ui, "caladd", x + w - bw, ry, bw, 30.0, "Add", false, p);
        if add || out.enter { self.add_calendar_link(ui); }
        let err = extra(|e| e.cal_error.clone());
        if !err.is_empty() {
            let et = ui.text(&err, &ts_wrap(11.5, w - 12.0));
            c.text(&et, x, ry + 30.0 + 4.0, p.sub);
        }
    }

    /// CalendarFeeds.Add: keep the link typed in the box, unless it isn't one or is there already.
    fn add_calendar_link(&mut self, ui: &mut Ui) {
        use crate::bar::calendar as cal;
        let raw = self.edits.get("cal_link").map(|e| e.0.text().trim().to_string()).unwrap_or_default();
        if raw.is_empty() { return; }
        let err = if !cal::is_valid(&raw) { Some("That isn’t a web address. Paste the whole link, starting with https:// or webcal://.") } else { None };
        let url = cal::normalize(&raw);
        let mut urls = cal::load_urls(&crate::ui::settings());
        let err = err.or_else(|| urls.iter().any(|u| cal::normalize(u) == url).then_some("That link is already in the list."));
        if let Some(e) = err { extra(|x| x.cal_error = e.into()); ui.redraw(); return; }
        urls.push(url);
        if let Some(e) = self.edits.get_mut("cal_link") { e.0.set_text(""); }
        extra(|x| x.cal_error.clear());
        change(move |s| s.calendar_feeds_protected = cal::protect_urls(&urls));
    }

    fn weather(&mut self, ui: &mut Ui, x: f32, y: f32, w: f32, s: &Settings, p: &Pal) {
        let c = ui.c;
        let (uw, _) = self.seg_size(ui, pages::UNIT_OPTIONS, &s.weather_unit);
        if let Some(k) = self.segments(ui, "unit", x + w - uw, y, pages::UNIT_OPTIONS, &s.weather_unit, p) {
            if !k.eq_ignore_ascii_case(&s.weather_unit) { self.acts.push(Act::Choose("weather_unit".into(), k.into())); }
        }
        let t = ui.text("Place", &ts(13.0, Weight::Normal));
        c.text(&t, x, y, p.fg);
        let n = ui.text(PLACE_NOTE, &ts_wrap(11.5, w - uw - 12.0));
        c.text(&n, x, y + t.height.round() + 2.0, p.sub);
        let mut cy = y + (t.height.round() + 2.0 + n.height.round() + 6.0).max(32.0) + 2.0;
        let set = s.weather_lat.is_some() && s.weather_lon.is_some();
        let label = if set { if s.weather_place.trim().is_empty() { "Chosen place".to_string() } else { s.weather_place.clone() } } else { "No place chosen yet".into() };
        let ct = ui.text(&label, &ts(12.5, if set { Weight::Semibold } else { Weight::Normal }));
        c.text(&ct, x, cy, if set { p.fg } else { p.sub });
        cy += ct.height.round() + 8.0;
        let bw = self.button_w(ui, "Search", Weight::Normal);
        let out = self.input(ui, "weather_place", x, cy, w - 8.0 - bw, "Town or city", p);
        let search = self.text_button(ui, "wsearch", x + w - bw, cy, bw, 30.0, "Search", false, p);
        if search || out.enter { self.search_places(ui); }
        cy += 30.0;
        let places = extra(|e| e.places.clone());
        if !places.is_empty() {
            cy += 4.0;
            for (i, pl) in places.iter().enumerate() {
                let label = pl.label();
                let hit = self.hit(ui, ("wplace", i), x, cy, w, 30.0);
                c.fill_round(x, cy, w, 30.0, 7.0, if hit.hovered { Theme::with_alpha(p.fg, 0.14) } else { Theme::with_alpha(p.fg, 0.04) });
                let lt = ui.text(&label, &ts_cut(12.5, Weight::Normal, w - 20.0));
                c.text(&lt, x + 10.0, cy + snap(ui, (30.0 - lt.height.round()) / 2.0), p.fg);
                let k = hit_id(("wplace", i));
                let go = self.stop(ui, k, x, cy, w, 30.0);
                self.ring(ui, k, x, cy, w, 30.0, 7.0, p);
                if hit.clicked || go { self.pick_place(label, pl.lat, pl.lon); }
                cy += 32.0;
            }
        }
        cy += 8.0;
        let lw = self.button_w(ui, "Use my current location", Weight::Normal);
        if self.text_button(ui, "wlocate", x, cy, lw, 30.0, "Use my current location", false, p) { self.locate(ui); }
        cy += 30.0;
        let (status, link) = extra(|e| (e.place_status.clone(), e.place_link));
        if !status.is_empty() {
            let st = ui.text(&status, &ts(11.5, Weight::Normal));
            c.text(&st, x, cy + 6.0, p.sub);
            if link {
                let lt = ui.text("Open location settings", &ts(11.5, Weight::Normal));
                let lx = x + st.width.ceil();
                c.text(&lt, lx, cy + 6.0, p.accent);
                if self.hit(ui, "wlocset", lx, cy + 6.0, lt.width.ceil(), lt.height.round()).clicked { app::shell_open("ms-settings:privacy-location"); }
            }
        }
    }

    /// WeatherCard's Pick: keep this place for the forecast.
    fn pick_place(&mut self, label: String, lat: f64, lon: f64) {
        extra(|e| { e.places.clear(); e.place_status.clear(); e.place_link = false; e.search_no += 1; });
        if let Some(e) = self.edits.get_mut("weather_place") { e.0.set_text(""); }
        change(move |s| { s.weather_place = label; s.weather_lat = Some(lat); s.weather_lon = Some(lon); });
    }

    /// WeatherCard's Search: up to five places with the name typed, on a worker thread.
    fn search_places(&mut self, ui: &mut Ui) {
        let q = self.edits.get("weather_place").map(|e| e.0.text().trim().to_string()).unwrap_or_default();
        extra(|e| { e.places.clear(); e.place_link = false; });
        if q.chars().count() < 2 { extra(|e| e.place_status = "Type at least two letters.".into()); ui.redraw(); return; }
        let no = extra(|e| { e.search_no += 1; e.place_status = "Searching…".into(); e.search_no });
        ui.redraw();
        let lang = ui_language();
        std::thread::spawn(move || {
            let r = crate::bar::weather::search_places(&q, &lang);
            crate::bar::rt::post(move || {
                if extra(|e| e.search_no) != no { return; } // a newer search is on its way
                extra(|e| match r {
                    Err(err) => { crate::log(&format!("weather search: {err}")); e.place_status = "Couldn’t search. Check your internet connection.".into(); }
                    Ok(found) if found.is_empty() => e.place_status = "No places found with that name.".into(),
                    Ok(found) => { e.place_status.clear(); e.places = found; }
                });
                refresh_general();
            });
        });
    }

    /// WeatherCard's Locate: where this PC is, from Windows' location service.
    fn locate(&mut self, ui: &mut Ui) {
        if extra(|e| e.locating) { return; }
        let no = extra(|e| { e.locating = true; e.search_no += 1; e.places.clear(); e.place_link = false; e.place_status = "Finding where this PC is…".into(); e.search_no });
        ui.redraw();
        std::thread::spawn(move || {
            let at = crate::bar::weather::current_location();
            crate::bar::rt::post(move || {
                extra(|e| e.locating = false);
                if extra(|e| e.search_no) != no { return; }
                match at {
                    Some((lat, lon)) => {
                        extra(|e| { e.place_status.clear(); e.place_link = false; e.search_no += 1; });
                        change(move |s| { s.weather_place = "Current location".into(); s.weather_lat = Some(lat); s.weather_lon = Some(lon); });
                    }
                    None => extra(|e| { e.place_status = "Location is off or not allowed. ".into(); e.place_link = true; }),
                }
                refresh_general();
            });
        });
    }

    /// EditorUi.Input: a rounded box with a ghost hint; its edge turns the accent while it has the keyboard.
    #[allow(clippy::too_many_arguments)]
    fn input(&mut self, ui: &mut Ui, key: &str, x: f32, y: f32, w: f32, hint: &str, p: &Pal) -> EditOut {
        let frame = Frame::Round { r: 7.0, bg: p.ctrl, border: p.line, focus: p.accent };
        self.text_box(ui, key, "", x, y, w, 30.0, frame, Some(hint), p).0
    }

    // ───────────────────────── shortcut boxes ─────────────────────────

    /// Hotkeys.Editor: after a click, the next key with a modifier becomes the shortcut (Esc keeps the old one).
    fn listen_keys(&mut self, ui: &mut Ui) {
        let Some(key) = self.listen.clone() else { return };
        if ui.deactivated() || (ui.st.click.is_some() && ui.st.down_id != Some(crate::ui::id(("hk", key.as_str())))) { self.listen = None; return; }
        for &vk in ui.keys().to_vec().iter() {
            if vk == VK_ESCAPE.0 as u32 { self.listen = None; return; }
            let Some(name) = key_name(vk) else { continue };
            let down = |k: VIRTUAL_KEY| GetKeyState(k.0 as i32) < 0;
            let mut parts = Vec::new();
            if down(VK_LWIN) || down(VK_RWIN) { parts.push("Win"); }
            if down(VK_CONTROL) { parts.push("Ctrl"); }
            if down(VK_MENU) { parts.push("Alt"); }
            if down(VK_SHIFT) { parts.push("Shift"); }
            if parts.is_empty() { self.listen_note = Some("Try another"); continue; }
            let combo = format!("{}+{}", parts.join("+"), name);
            self.listen = None;
            self.acts.push(Act::Choose(key.clone(), combo));
            return;
        }
    }

    // ───────────────────────── doing what was asked ─────────────────────────

    fn go(&mut self, section: usize) {
        if self.section == section || !self.live() { return; }
        self.section = section;
        self.scroll = 0.0;
        self.edits.clear();
    }

    fn step(&mut self, step: usize) {
        self.mode = Mode::Setup(step.min(pages::STEPS.len() - 1));
        self.scroll = 0.0;
        self.edits.clear();
    }

    fn apply(&mut self, ui: &mut Ui) {
        let acts = std::mem::take(&mut self.acts);
        if acts.is_empty() { return; }
        for a in acts {
            match a {
                Act::Nav(i) => self.go(i),
                Act::Step(i) => self.step(i),
                Act::Close => ui.close(),
                Act::Toggle(key, on) => {
                    if key == "startup" {
                        if let Err(e) = app::set_starts_with_windows(on) { crate::log(&format!("run key: {e}")); }
                        self.startup = app::starts_with_windows();
                    } else {
                        change(|s| { pages::set_bool(s, &key, on); });
                        if key == "check_for_updates" { updater::setting_changed(); }
                    }
                }
                Act::Choose(key, v) => {
                    if key == "printer.kind" { self.printer_test = None; self.edits.clear(); }
                    change(|s| pages::set_choice(s, &key, &v));
                }
                Act::Size(v) => change(|s| s.dock_icon_size = v),
                Act::CcFlip(id) => change(|s| {
                    if pages::cc_shown(s, &id) { s.control_center_hidden.push(id.clone()); s.control_center_new_row.retain(|x| *x != id); }
                    else { s.control_center_hidden.retain(|x| *x != id); }
                }),
                Act::RemovePin(i) => change(|s| {
                    if i >= s.pinned.len() { return; }
                    let pin = s.pinned.remove(i);
                    // A stack among the apps leaves the dock altogether (Downloads can come back with its switch).
                    if pin.stack && pin.path == PinnedApp::DOWNLOADS_PATH { s.dock_downloads = false; }
                    else if pin.stack { s.stacks.retain(|x| !same_dir(&x.path, &pin.path)); }
                }),
                Act::RemoveStack(i) => change(|s| {
                    if i >= s.stacks.len() { return; }
                    let st = s.stacks.remove(i);
                    s.pinned.retain(|p| !(p.stack && same_dir(&p.path, &st.path)));
                }),
                Act::Pins(order) => change(|s| {
                    if order.len() == s.pinned.len() { s.pinned = order.iter().map(|&i| s.pinned[i].clone()).collect(); }
                }),
                Act::Cc(order) => change(|s| {
                    let cur = pages::cc_order(s);
                    let new: Vec<String> = order.iter().filter_map(|k| k.parse::<usize>().ok()).filter_map(|i| cur.get(i).cloned()).collect();
                    if new.len() == cur.len() {
                        s.control_center_order = if new.iter().map(|x| x.as_str()).eq(pages::MODULES.iter().map(|m| m.id)) { None } else { Some(new) };
                    }
                }),
                Act::Dropdown { key, opts, cur, x, y } => self.dropdown(key, opts, cur, x, y),
                Act::Button(key) => self.button(ui, &key),
            }
        }
        ui.redraw();
    }

    fn button(&mut self, ui: &mut Ui, key: &str) {
        match key {
            "check_now" => updater::check(false),
            "update" => if let Some(r) = updater::available() { updater::install(&r) },
            "whats_new" => { ui.close(); crate::ui::later(open_whats_new); }
            "setup" => { ui.close(); crate::ui::later(open_setup); }
            "open_settings" => { ui.close(); crate::ui::later(|| open(None)); }
            "settings_file" => {
                crate::ui::settings().save();
                app::run("notepad.exe", &format!("\"{}\"", Settings::file_path()));
            }
            "printer_test" => {
                if self.printer_test.as_deref() == Some("Testing…") { return; }
                self.printer_test = Some("Testing…".into());
                crate::bar::printer::test(crate::ui::settings().printer.clone(), |err| {
                    extra(|e| e.printer_test = Some(err.unwrap_or_else(|| "Connected".into())));
                    refresh_general();
                });
            }
            "cc_reset" => change(|s| {
                s.control_center_order = None;
                s.control_center_hidden.clear();
                s.control_center_sizes.clear();
                s.control_center_new_row.clear();
            }),
            "turn_all_on" => {
                if let Mode::News { added, now_on, .. } = &self.mode {
                    let all: Vec<usize> = added.iter().chain(now_on.iter()).copied().collect();
                    change(|s| for i in all { let f = &features::ALL[i]; if !(f.get)(s) { (f.set)(s, true); } });
                }
            }
            "add_stack" => {
                let owner = self.hwnd_now();
                crate::ui::later(move || add_stacks(owner));
            }
            _ => {}
        }
    }

    /// A glass menu of the choices under the button (SettingsExtras.Dropdown).
    fn dropdown(&mut self, key: String, opts: pages::Opts, cur: String, x: f32, y: f32) {
        let Some(h) = self.hwnd_now() else { return };
        let mut r = RECT::default();
        let _ = GetWindowRect(h, &mut r);
        let k = Panel(h).scale();
        let mut m = Menu::with_width(220.0);
        for (v, l) in opts.iter() {
            let key = key.clone();
            m.choice(l, *v == cur, move || change(|s| pages::set_choice(s, &key, v)));
        }
        m.open(r.left + (x * k).round() as i32, r.top + (y * k).round() as i32 + (4.0 * k).round() as i32, At::Below);
    }
}

const APPS_NOTE: &str = "Drag to change the order. Right-click an app in the dock to add it here.";
const STACKS_NOTE: &str = "Folders in the dock, each opening as a Fan, Grid or List. You can also drag a folder onto the dock, right of the divider, and drag a stack in among your apps.";
const CAL_NOTE: &str = "Paste a calendar’s ICS address. Google Calendar: Settings › your calendar › Integrate calendar › Secret address in iCal format. Outlook.com: Settings › Calendar › Shared calendars › Publish a calendar, then copy the ICS link. Anyone with a link can read that calendar, so BarDock keeps them encrypted for your Windows account.";
const PLACE_NOTE: &str = "The forecast is for this place. Search for a town or city, or use where this PC is.";

const CC_NOTE: &str = "Drag to change the order; switch off what you don’t use. Sizes are picked in the card: click Edit at its bottom.";

fn dropdown_label(opts: &[(&str, &str)], cur: &str) -> String {
    let l = opts.iter().find(|o| o.0 == cur).map(|o| o.1).unwrap_or(opts[0].1);
    format!("{l}  ▾")
}

/// Launcher.FolderName
pub(super) fn folder_name(folder: &str) -> String {
    let t = folder.trim_end_matches(['\\', '/']);
    match t.rsplit(['\\', '/']).next() { Some(n) if !n.is_empty() && n != t || t.len() > 3 => n.to_string(), _ => t.to_string() }
}

fn same_dir(a: &str, b: &str) -> bool { a.trim_end_matches('\\').eq_ignore_ascii_case(b.trim_end_matches('\\')) }

/// Stable ids for the dock's apps (the same app twice gets two).
fn ids_of(pins: &[PinnedApp]) -> Vec<u64> {
    let mut seen: HashMap<u64, u32> = HashMap::new();
    pins.iter().map(|p| {
        let base = crate::ui::id((&p.name, &p.path, p.stack));
        let n = seen.entry(base).or_insert(0);
        *n += 1;
        crate::ui::id((base, *n))
    }).collect()
}

/// WPF's Key name for a virtual key (as Hotkeys.Describe writes it), or None for a lone modifier.
fn key_name(vk: u32) -> Option<String> {
    Some(match vk {
        0x41..=0x5A => char::from_u32(vk).unwrap().to_string(),
        0x30..=0x39 => format!("D{}", vk - 0x30),
        0x70..=0x87 => format!("F{}", vk - 0x6F),
        0x20 => "Space".into(),
        0x09 => "Tab".into(),
        0x0D => "Return".into(),
        0x08 => "Back".into(),
        0x2E => "Delete".into(),
        0x2D => "Insert".into(),
        0x24 => "Home".into(),
        0x23 => "End".into(),
        0x21 => "PageUp".into(),
        0x22 => "Next".into(),
        0x25 => "Left".into(),
        0x26 => "Up".into(),
        0x27 => "Right".into(),
        0x28 => "Down".into(),
        0xBC => "OemComma".into(),
        0xBE => "OemPeriod".into(),
        0xBA => "Oem1".into(),
        0xBF => "OemQuestion".into(),
        0xC0 => "Oem3".into(),
        0xDB => "OemOpenBrackets".into(),
        0xDD => "Oem6".into(),
        0xDC => "Oem5".into(),
        0xDE => "OemQuotes".into(),
        0xBD => "OemMinus".into(),
        0xBB => "OemPlus".into(),
        0x60..=0x69 => format!("NumPad{}", vk - 0x60),
        _ => return None,
    })
}

/// "Add a folder…": Windows' folder picker (several at once); each new one becomes a stack.
fn add_stacks(owner: Option<HWND>) {
    use windows::Win32::System::Com::*;
    use windows::Win32::UI::Shell::*;
    // SAFETY: `dlg` and the items are live COM objects owned here; `owner` is our Settings window or none, the title is an HSTRING alive for the call, and each path the shell allocates is read once and freed once with CoTaskMemFree.
    let picked: Vec<String> = unsafe {
        let Ok(dlg) = CoCreateInstance::<_, IFileOpenDialog>(&FileOpenDialog, None, CLSCTX_INPROC_SERVER) else { return };
        let opts = dlg.GetOptions().unwrap_or_default();
        let _ = dlg.SetOptions(opts | FOS_PICKFOLDERS | FOS_ALLOWMULTISELECT | FOS_FORCEFILESYSTEM);
        let _ = dlg.SetTitle(&HSTRING::from("Keep a folder in the dock"));
        if crate::shell::modal(|| dlg.Show(owner.unwrap_or_default())).is_err() { return; }
        let Ok(items) = dlg.GetResults() else { return };
        let n = items.GetCount().unwrap_or(0);
        (0..n).filter_map(|i| {
            let it = items.GetItemAt(i).ok()?;
            let p = it.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
            let s = p.to_string().ok();
            CoTaskMemFree(Some(p.0 as _));
            s
        }).collect()
    };
    if picked.is_empty() { return; }
    let dl = draw::downloads_dir();
    change(|s| {
        for f in picked {
            let path = if f.len() == 2 && f.ends_with(':') { f + "\\" } else { f };
            if same_dir(&path, &dl) || s.stacks.iter().any(|x| same_dir(&x.path, &path)) { continue; }
            s.stacks.push(crate::settings::StackFolder { path, ..Default::default() });
        }
    });
}

/// WPF's layout rounding: to the nearest device pixel, halves to even (Math.Round).
pub(super) fn snap(ui: &Ui, v: f32) -> f32 { (v * ui.scale).round_ties_even() / ui.scale }
