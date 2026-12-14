//! The dock (Dock.cs): pinned apps, then other open apps, then the stacks (Downloads and any folders you add) and
//! the Recycle Bin. Icons magnify under the mouse (or wave, lift or spring), open apps get a dot, launching bounces
//! the icon. It slides away when a window covers it; push the mouse to the bottom edge to bring it back.
//! A stack fans its folder's newest files out above the dock, or opens a grid or a list.
//!
//! Drawn as composition visuals (`compdock`): every piece is drawn once per whole-pixel size, and a frame only moves
//! visuals. There is one dock per screen it's set to show on; each has its own window.

mod fan;
mod files;
mod folder;
mod frame;
mod iconload;
mod items;
mod menus;
mod signals;
mod drop;
mod preview;
mod snapshots;
mod stackview;

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Mutex;
use std::time::Instant;

use windows::core::w;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::compdock::{CompDock, Look};
use crate::gfx::{Icon, Surface, Text};
use crate::hub::AppWindow;
use crate::settings::{PinnedApp, Settings};
use crate::ui;
use crate::ui::anim::Smooth;
use crate::win::{CoCreateInstance, CoInitializeEx, DestroyWindow, GetCapture, GetCursorPos, GetDpiForWindow, KillTimer, PostMessageW, ReleaseCapture, SetCapture, SetTimer, SetWindowPos, ShowWindow};

pub const PAD: f32 = 7.0;
pub const GAP: f32 = 6.0;
pub const BOTTOM_MARGIN: f32 = 6.0;
pub const MAX_SCALE: f32 = 1.55;
/// Room at the panel's ends, so the first and last icons don't hug its rounded edges.
pub const SIDE_PAD: f32 = 13.0;

const TIMER_CURSOR: usize = 1;
const TIMER_BIN: usize = 2;
const WM_MOUSELEAVE: u32 = 0x02A3;
/// A check made off the UI thread has its answer ready (see `DONE`).
pub(super) const WM_DONE: u32 = WM_APP + 0x31;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Kind { App, Separator, Stack, Trash }

/// What a dock visual shows (drawn once per distinct value; see `frame::paint`).
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub(crate) enum Piece {
    /// An icon (by its key in `Dock::icons`) at a pixel size.
    Icon(String, i32),
    /// No icon: an accent tile with the name's first letter.
    Letter(char, i32),
    /// A stack's folder: its symbol, size, and how open it is (in thousandths).
    Folder(Option<&'static str>, i32, u16),
    /// A stack showing its newest file (the file's icon key), on a little pile.
    Newest(String, i32),
    /// A divider, this many pixels tall.
    Sep(i32),
    /// The running dot, in the accent when the app is in front.
    Dot(bool),
    /// The name label.
    Label(String),
    /// Another piece shown scaled (a fan's file growing): smooth scaling rather than pixel for pixel.
    Smooth(Box<Piece>),
    /// A fan file's name, and whether the mouse is on it.
    FanLabel(String, bool),
    /// A progress bar's track (w × h pixels).
    ProgTrack(i32, i32),
    /// A progress bar's filled part, coloured for its kind (w × h pixels).
    ProgFill(signals::Progress, i32, i32),
    /// The dot of an app asking for attention (its diameter in pixels).
    Attn(i32),
    /// An app's badge (its id), at its own pixel size, with a little shadow (w × h of the picture).
    Badge(u32, i32, i32),
}

impl Look for Piece {
    fn smooth(&self) -> bool { matches!(self, Piece::Smooth(_) | Piece::FanLabel(..)) }
    fn transient(&self) -> bool { matches!(self, Piece::Folder(_, _, o) if *o > 0) || matches!(self, Piece::ProgFill(..) | Piece::Badge(..)) }
}

pub(crate) struct Item {
    pub kind: Kind,
    pub key: String,
    pub name: String,
    pub pin: Option<PinnedApp>,
    pub exe: Option<String>,
    /// A stack's folder (Downloads, or one the user added).
    pub folder: Option<String>,
    pub glyph: Option<&'static str>,
    /// The file a "newest file" stack icon shows (None: it shows the folder).
    pub newest: Option<String>,
    pub windows: Vec<AppWindow>,
    /// Its icon's key in `Dock::icons` (None: a letter tile, or a folder).
    pub icon: Option<String>,
    pub running: bool,
    pub front: bool,
    pub scale: Smooth,
    /// How far the icon rises in the wave that follows the mouse when magnify is off (DIPs).
    pub rise: Smooth,
    pub bounce_start: Option<Instant>,
    /// When the app last asked for attention with a bounce (they hop higher, and at most every 30 s).
    pub attn_start: Option<Instant>,
    pub attention: bool,
    pub was_flashing: bool,
    /// What its app sent the taskbar: a badge (its id, the picture is in the dock's icons as "badge:<id>"), progress
    /// and since when it's had that kind of progress (the indeterminate bar slides from then).
    pub badge: Option<u32>,
    pub prog: (signals::Progress, f32),
    pub prog_since: Instant,
    /// The "springy" motion: how big the icon is drawn (1 = its size) and how fast that's changing.
    pub spring: f32,
    pub spring_v: f32,
    pub x: f32,
    pub size: f32,
    pub center: f32,
    /// Where the icon is drawn while things slide around during a drag (x is its slot).
    pub draw_x: Smooth,
    pub placed: bool,
    /// How open its folder is drawn (stacks).
    pub open: f32,
    /// Where the tile was drawn last frame (DIPs: left, top, size), for the mouse.
    pub tile: (f32, f32, f32),
}

impl Item {
    fn new(kind: Kind, key: &str, name: &str) -> Item {
        Item {
            kind, key: key.into(), name: name.into(), pin: None, exe: None, folder: None, glyph: None, newest: None,
            windows: Vec::new(), icon: None, running: false, front: false,
            scale: Smooth::new(1.0, 18.0), rise: Smooth::new(0.0, 16.0), bounce_start: None, attn_start: None,
            attention: false, was_flashing: false, badge: None, prog: (signals::Progress::None, 0.0), prog_since: Instant::now(), spring: 1.0, spring_v: 0.0, x: 0.0, size: 0.0, center: 0.0,
            draw_x: Smooth::new(0.0, 20.0), placed: false, open: 0.0, tile: (0.0, 0.0, 0.0),
        }
    }
}

pub(crate) struct Dock {
    /// A stack's fan: open (or opening), which stack, its files, how far through opening (0..1 on a steady clock),
    /// the file the mouse went down on and where, the file under the mouse, the folder it shows.
    fan_open: bool,
    fan_stack: Option<String>,
    fan: Vec<fan::FanFile>,
    fan_u: f32,
    fan_press: Option<(usize, (f32, f32))>,
    fan_hover: Option<usize>,
    fan_folder: Option<String>,
    /// How the fan's opening went, for the log (see `trace_fan`).
    fan_trace: Option<fan::Trace>,
    /// When the fan was last asked to open, and when each stack's files were last looked up ahead of a click.
    fan_since: Instant,
    fan_warmed: HashMap<String, Instant>,
    /// A stack's Grid or List panel: which stack, its card, when one last closed; and the stack whose folder
    /// opens with it, and how far (0..1).
    view: Option<(String, crate::ui::menu::MenuHandle)>,
    view_closed: Option<(String, Instant)>,
    lid_stack: Option<String>,
    lid_u: f32,
    /// The live previews of an app's windows: the card, whose they are, the timer that opens it, since when the
    /// mouse has been off it, and where a window was just closed from it (it stays while the mouse stays there).
    preview: Option<preview::Preview>,
    preview_item: Option<String>,
    preview_timer: usize,
    preview_leave: Option<Instant>,
    preview_hold: Option<POINT>,
    /// Files being dragged over: the icon they'd go to, where a gap for new stacks opens (an index in `items`, or
    /// -1), what the label calls them, the gap's width and where it was last.
    drop_item: Option<String>,
    drop_stack_at: i32,
    drop_stack_name: String,
    drop_gap: Smooth,
    last_gap_at: usize,
    id: u32,
    /// The screen it's on (None: the main screen).
    screen_id: Option<String>,
    hwnd: HWND,
    surface: Surface,
    comp: CompDock<Piece>,
    /// The icon size (DIPs) and the screen's scale.
    s: f32,
    /// Whether it was made with the blur behind it (that's set on its windows when they're made).
    built_blur: bool,
    scale: f32,
    win_w: f32,
    win_h: f32,
    max_h: f32,
    win: RECT,
    items: Vec<Item>,
    running_order: Vec<String>,
    items_key: String,
    mouse: Option<(f32, f32)>,
    hover: Option<String>,
    // Dragging an icon to a new place.
    press: Option<(String, (f32, f32))>,
    drag: Option<String>,
    drag_x: f32,
    drag_to_pins: bool,
    slide_until: Option<Instant>,
    /// 0 shown, 1 hidden.
    slide: Smooth,
    revealed: bool,
    outside_since: Option<Instant>,
    menu_open: bool,
    menu_item: Option<String>,
    bin_full: bool,
    bin_checking: bool,
    newest_checking: bool,
    /// Where the panel is on screen (for the edge reveal and the overlap test).
    panel_px: RECT,
    panel_top: f32,
    animating: bool,
    last: Instant,
    last_open: Option<HashMap<String, PinnedApp>>,
    icons: HashMap<String, Rc<Icon>>,
    texts: HashMap<String, Text>,
    hovered_at: Instant,
    trimmed: bool,
}

thread_local! {
    static DOCKS: RefCell<Vec<Dock>> = const { RefCell::new(Vec::new()) };
    static NEXT_ID: std::cell::Cell<u32> = const { std::cell::Cell::new(1) };
    static STARTED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Answers from checks made on other threads, picked up on the UI thread at WM_DONE.
enum Done { Bin(u32, i64), Newest(u32, Vec<(String, Option<String>)>), Warm(u32, Vec<String>) }
static DONE: Mutex<Vec<Done>> = Mutex::new(Vec::new());

fn post_done(hwnd: isize, d: Done) {
    DONE.lock().unwrap().push(d);
    let _ = PostMessageW(HWND(hwnd as _), WM_DONE, WPARAM(0), LPARAM(0));
}

/// Do `f` with the dock `id` (later, if the docks are busy now).
fn with_dock(id: u32, f: impl FnOnce(&mut Dock) + 'static) {
    let f = RefCell::new(Some(f));
    let done = DOCKS.with(|d| match d.try_borrow_mut() {
        Ok(mut docks) => {
            if let Some(dk) = docks.iter_mut().find(|d| d.id == id) { (f.borrow_mut().take().unwrap())(dk); }
            true
        }
        Err(_) => false,
    });
    if !done { let f = f.into_inner().unwrap(); ui::later(move || with_dock(id, f)); }
}

fn each_dock(f: impl Fn(&mut Dock) + 'static) {
    let ok = DOCKS.with(|d| match d.try_borrow_mut() { Ok(mut docks) => { for dk in docks.iter_mut() { f(dk); } true } Err(_) => false });
    if !ok { ui::later(move || each_dock(f)); }
}

/// Change the settings and save them (BarDock's `_s.X = …; _s.Save()`).
fn change_settings(f: impl FnOnce(&mut Settings)) {
    let mut s = (*ui::settings()).clone();
    f(&mut s);
    s.save();
    ui::set_settings(Rc::new(s));
}

/// Make the docks the settings ask for (one per chosen screen), and keep them so.
pub fn start() {
    if !STARTED.with(|s| s.replace(true)) {
        // SAFETY: the class names `wndproc`, which has the WNDPROC signature, and a static class name; `wc` is a local.
        unsafe {
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(wndproc),
                hInstance: GetModuleHandleW(None).unwrap().into(),
                lpszClassName: w!("BarDockRsDock"),
                hCursor: LoadCursorW(None, IDC_ARROW).unwrap(),
                ..Default::default()
            };
            RegisterClassExW(&wc);
        }
        crate::hub::start();
        snapshots::start();
        crate::hub::on_change(|| ui::later(|| { signals::announce(); each_dock(|d| d.on_hub_changed()); }));
        crate::prefs::on_change(|| ui::later(settings_changed));
    }
    reconcile();
}

/// Before quitting: Explorer's taskbar gets apps' progress and badges back.
pub fn stop() { signals::stop(); }

/// Whether a dock is animating (the message loop then runs frames).
pub fn animating() -> bool { DOCKS.with(|d| d.try_borrow().map(|d| d.iter().any(|d| d.animating)).unwrap_or(false)) }

/// BDRS_SLOWMO=n runs the dock's and the bar's animations n times slower (to look at them frame by frame).
pub(crate) fn slowmo() -> f32 {
    static S: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *S.get_or_init(|| std::env::var("BDRS_SLOWMO").ok().and_then(|v| v.parse().ok()).filter(|v: &f32| *v >= 1.0).unwrap_or(1.0))
}

/// One frame for each dock that's animating.
pub fn frame() {
    let _ = DOCKS.with(|d| d.try_borrow_mut().map(|mut docks| {
        for dk in docks.iter_mut().filter(|d| d.animating) {
            let now = Instant::now();
            let gap = (now - dk.last).as_secs_f32();
            let dt = gap.min(0.05) / slowmo();
            dk.last = now;
            dk.animating = dk.frame(dt);
            dk.trace_fan(gap, now.elapsed().as_secs_f32());
        }
    }));
}

/// Settings changed in the Settings window: a new icon size or blur rebuilds the docks, anything else updates them.
fn settings_changed() {
    let s = ui::settings();
    let size = s.dock_icon_size.clamp(32, 96) as f32;
    // Like App.LookKey: what's set when a dock is made (its size, the blur) makes it again.
    let rebuild = DOCKS.with(|d| d.borrow().iter().any(|dk| dk.s != size || dk.built_blur != s.blur));
    if rebuild {
        let old: Vec<Dock> = DOCKS.with(|d| d.borrow_mut().drain(..).collect());
        for dk in old { dk.close(); }
    }
    reconcile();
    // The look may have changed (theme, accent): everything is drawn afresh.
    each_dock(|d| { d.comp.forget(|_| true); d.items_key.clear(); d.on_hub_changed(); d.revealed = false; d.update_hidden(); d.reposition(); d.kick(); });
}

/// The screens a dock goes on: None for the main screen, then the other chosen ones (App.Wanted).
fn wanted() -> Vec<Option<String>> {
    let s = ui::settings();
    if !s.show_dock { return Vec::new(); }
    if !matches!(s.dock_screens.as_str(), "all" | "pick") { return vec![None]; }
    let mut res: Vec<Option<String>> = screens().into_iter()
        .filter(|sc| s.dock_screens == "all" || s.dock_screen_ids.contains(&sc.0))
        .map(|sc| if sc.2 { None } else { Some(sc.0) }).collect();
    // None of the picked screens is connected: the main screen keeps it, so it's never lost.
    if res.is_empty() { res.push(None); }
    res
}

/// Make or close docks so they're on exactly the screens chosen.
pub fn reconcile() {
    signals::sync();
    let want = wanted();
    let gone: Vec<Dock> = DOCKS.with(|d| {
        let mut docks = d.borrow_mut();
        let (keep, gone): (Vec<Dock>, Vec<Dock>) = docks.drain(..).partition(|dk| want.contains(&dk.screen_id));
        *docks = keep;
        gone
    });
    for dk in gone { dk.close(); }
    for id in want {
        if DOCKS.with(|d| d.borrow().iter().any(|dk| dk.screen_id == id)) { continue; }
        if let Some(dk) = Dock::new(id) { DOCKS.with(|d| d.borrow_mut().push(dk)); }
    }
    each_dock(|d| if !d.placed_once() { d.first_show(); });
}

/// Connected screens: (id, handle, primary). The id is the one Screens.cs gives (monitor name, maker, port), so
/// settings.json's picked screens match the C#'s.
fn screens() -> Vec<(String, HMONITOR, bool)> {
    crate::shell::screens::all().into_iter().map(|s| (s.id, s.handle, s.primary)).collect()
}

fn monitor(screen: &Option<String>) -> MONITORINFO { crate::shell::screens::info(screen.as_deref()) }

/// Whether a window is on the virtual desktop you're on (VirtualDesktop.IsOnCurrent).
fn on_current_desktop(h: HWND) -> bool {
    use windows::Win32::System::Com::CLSCTX_ALL;
    use windows::Win32::UI::Shell::{IVirtualDesktopManager, VirtualDesktopManager};
    thread_local! { static VDM: Option<IVirtualDesktopManager> = CoCreateInstance(&VirtualDesktopManager, None, CLSCTX_ALL).ok(); }
    // SAFETY: the manager is this thread's own COM object, alive in VDM; only a window handle goes in.
    VDM.with(|m| m.as_ref().map(|m| unsafe { m.IsWindowOnCurrentVirtualDesktop(h).map(|b| b.as_bool()).unwrap_or(true) }).unwrap_or(true))
}

impl Dock {
    fn new(screen_id: Option<String>) -> Option<Dock> {
        let g = ui::gfx();
        let st = ui::settings();
        crate::icons::set_light(ui::theme().fg.0 < 128);
        // SAFETY: both windows are made here, of the class start() registered. Each DwmSetWindowAttribute gets a
        // pointer to a 4-byte local (i32 or u32, the attribute's type) and the size 4.
        unsafe {
            let hinst = GetModuleHandleW(None).ok()?;
            let ex = WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST;
            let hwnd = CreateWindowExW(ex, w!("BarDockRsDock"), w!("BarDock dock"), WS_POPUP, 0, 0, 100, 100, None, None, hinst, None).ok()?;
            let blur = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_TRANSPARENT | WS_EX_NOREDIRECTIONBITMAP,
                w!("BarDockRsDock"), w!("BarDock dock blur"), WS_POPUP, 0, 0, 100, 100, None, None, hinst, None,
            );
            let Ok(blur) = blur else { let _ = DestroyWindow(hwnd); return None };
            // Whatever fails from here, the two windows go too.
            let fail = || { let _ = DestroyWindow(hwnd); let _ = DestroyWindow(blur); };
            let pref: i32 = 1; // don't round
            let _ = DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, &pref as *const _ as _, 4);
            if st.blur {
                let on: i32 = 1;
                let _ = DwmSetWindowAttribute(blur, DWMWINDOWATTRIBUTE(17) /* USE_HOSTBACKDROPBRUSH */, &on as *const _ as _, 4);
            }
            let _ = DwmSetWindowAttribute(blur, DWMWA_WINDOW_CORNER_PREFERENCE, &pref as *const _ as _, 4);
            let none: u32 = 0xFFFFFFFE;
            let _ = DwmSetWindowAttribute(blur, DWMWA_BORDER_COLOR, &none as *const _ as _, 4);
            let surface = match g.surface(hwnd, blur, 0, 0, 100, 100) {
                Ok(s) => s,
                Err(e) => { crate::log(&format!("dock surface failed: {e:?}")); fail(); return None; }
            };
            let comp = match CompDock::new(&g, hwnd) {
                Ok(c) => c,
                Err(e) => { crate::log(&format!("composition dock failed: {e:?}")); drop(surface); fail(); return None; }
            };
            let id = NEXT_ID.with(|n| { let v = n.get(); n.set(v + 1); v });
            let s = st.dock_icon_size.clamp(32, 96) as f32;
            Some(Dock {
                view: None, view_closed: None, lid_stack: None, lid_u: 0.0,
                drop_item: None, drop_stack_at: -1, drop_stack_name: String::new(), drop_gap: Smooth::new(0.0, 18.0), last_gap_at: 0,
                preview: None, preview_item: None, preview_timer: 0, preview_leave: None, preview_hold: None,
                fan_open: false, fan_stack: None, fan: Vec::new(), fan_u: 0.0, fan_press: None, fan_hover: None, fan_folder: None, fan_trace: None, fan_since: Instant::now(), fan_warmed: HashMap::new(),
                id, screen_id, hwnd, surface, comp, s, built_blur: st.blur, scale: 1.0, win_w: 900.0, win_h: 200.0, max_h: 800.0, win: RECT::default(),
                items: Vec::new(), running_order: Vec::new(), items_key: String::new(), mouse: None, hover: None,
                press: None, drag: None, drag_x: 0.0, drag_to_pins: false, slide_until: None,
                slide: Smooth::new(0.0, 11.0), revealed: false, outside_since: None, menu_open: false, menu_item: None,
                bin_full: false, bin_checking: false, newest_checking: false, panel_px: RECT::default(), panel_top: 0.0,
                animating: false, last: Instant::now(), last_open: None, icons: HashMap::new(), texts: HashMap::new(),
                hovered_at: Instant::now(), trimmed: true,
            })
        }
    }

    fn placed_once(&self) -> bool { self.win.right > self.win.left }

    /// Loaded: the items, the timers, the first frame (Dock's Loaded and OnSourceInitialized).
    fn first_show(&mut self) {
        drop::register(self.hwnd, self.id);
        // The Recycle Bin's icon right from the first frame when the drives answer in a moment (later checks run off
        // the UI thread).
        let id = self.id;
        self.bin_full = crate::sys::work::run_brief(200, crate::icons::recycle_bin_full, move |full| with_dock(id, move |d| d.bin_checked(full as i64)))
            .unwrap_or(false);
        self.reposition();
        self.on_hub_changed();
        SetTimer(self.hwnd, TIMER_CURSOR, 60, None);
        SetTimer(self.hwnd, TIMER_BIN, 3000, None);
        self.check_bin();
        self.check_newest();
        self.update_hidden();
        self.slide.snap();
        self.animating = self.frame(0.0);
        let _ = ShowWindow(self.surface.blur, SW_SHOWNOACTIVATE);
        let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
        let _ = SetWindowPos(self.surface.blur, self.hwnd, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    }

    fn close(mut self) {
        // A fan open on it shouldn't keep the click hook for the docks that stay.
        if self.fan_open { self.fan_open = false; ui::later(fan::sync_hook); }
        self.hide_preview();
        self.close_view();
        drop::revoke(self.hwnd);
        let _ = KillTimer(self.hwnd, TIMER_CURSOR);
        let _ = KillTimer(self.hwnd, TIMER_BIN);
        let (h, b) = (self.hwnd, self.surface.blur);
        drop(self);
        let _ = DestroyWindow(h);
        let _ = DestroyWindow(b);
    }

    fn kick(&mut self) {
        if !self.animating { self.animating = true; self.last = Instant::now(); }
    }

    /// Bottom centre of its screen, wide enough for the magnified icons and the fan's labels.
    fn reposition(&mut self) {
        let info = monitor(&self.screen_id);
        let mut mon = info.rcMonitor;
        // With the Windows taskbar showing, sit on top of it rather than over it.
        let st = ui::settings();
        if !st.hide_taskbar && info.rcWork.bottom < mon.bottom && info.rcWork.bottom > mon.top + (mon.bottom - mon.top) / 2 { mon.bottom = info.rcWork.bottom; }
        let _ = SetWindowPos(self.hwnd, HWND_TOPMOST, mon.left + (mon.right - mon.left) / 2 - 50, mon.bottom - 100, 100, 100, SWP_NOACTIVATE);
        let dpi = GetDpiForWindow(self.hwnd);
        self.scale = crate::ui::test_scale().unwrap_or(if dpi == 0 { 1.0 } else { dpi as f32 / 96.0 });
        let (mon_w, mon_h) = ((mon.right - mon.left) as f32, (mon.bottom - mon.top) as f32);
        let s = self.s;
        self.win_w = (mon_w / self.scale).min((self.base_width() * MAX_SCALE + 2.0 * s + 560.0).max(700.0));
        self.max_h = mon_h / self.scale - 44.0; // never reach up into the top bar
        // Always tall enough for the fan; the empty part is see-through, so clicks there go to the windows below.
        self.win_h = self.max_h.min(self.base_height().max(s + 2.0 * PAD + BOTTOM_MARGIN + 14.0 + 11.0 * (s + 10.0) + 36.0));
        let wpx = (self.win_w * self.scale).ceil() as i32;
        let hpx = (self.win_h * self.scale).ceil() as i32;
        let x = mon.left + (mon.right - mon.left - wpx) / 2;
        let y = mon.bottom - hpx;
        self.win = RECT { left: x, top: y, right: x + wpx, bottom: y + hpx };
        let _ = SetWindowPos(self.hwnd, HWND_TOPMOST, x, y, wpx, hpx, SWP_NOACTIVATE);
        let _ = SetWindowPos(self.surface.blur, self.hwnd, x, y, wpx, hpx, SWP_NOACTIVATE);
        self.kick();
    }

    /// Room for the icons at full magnification, a launch bounce and the name label.
    fn base_height(&self) -> f32 { (self.s * MAX_SCALE + self.s * 0.45 + 2.0 * PAD + BOTTOM_MARGIN + 48.0).ceil() }

    fn base_width(&self) -> f32 {
        let mut w = 2.0 * SIDE_PAD;
        for it in &self.items { w += if it.kind == Kind::Separator { 1.0 + 2.0 * GAP } else { self.s } + GAP; }
        (w - GAP).max(self.s + 2.0 * SIDE_PAD)
    }

    fn item(&self, key: &str) -> Option<&Item> { self.items.iter().find(|i| i.key == key) }
    fn item_mut(&mut self, key: &str) -> Option<&mut Item> { self.items.iter_mut().find(|i| i.key == key) }

    /// The tile under a point (DIPs), topmost first.
    fn tile_at(&self, x: f32, y: f32) -> Option<String> {
        let inside = |it: &&Item| { let (l, t, s) = it.tile; it.kind != Kind::Separator && x >= l && x < l + s && y >= t && y < t + s };
        if let Some(d) = self.drag.as_ref().and_then(|k| self.item(k)).filter(inside) { return Some(d.key.clone()); }
        self.items.iter().rev().find(inside).map(|i| i.key.clone())
    }

    // ───────────────────────── mouse ─────────────────────────

    fn mouse_move(&mut self, x: f32, y: f32, left_down: bool) {
        self.mouse = Some((x, y));
        let fh = self.fan_at(x, y);
        if fh != self.fan_hover { self.fan_hover = fh; }
        if let Some((i, (px, py))) = self.fan_press {
            if left_down && ((x - px).abs() >= 5.0 || (y - py).abs() >= 5.0) { self.fan_drag(i); }
        }
        let hover = self.tile_at(x, y);
        if hover != self.hover { self.hover = hover; self.on_hover_changed(); self.fan_warm_up(); }
        if let Some((key, (px, py))) = self.press.clone() {
            if left_down {
                if self.drag.is_none() && ((x - px).abs() > 6.0 || (y - py).abs() > 6.0) { self.start_drag(&key); }
                if self.drag.as_deref() == Some(key.as_str()) { self.drag_x = x; self.drag_to(); }
            }
        }
        self.kick();
    }

    fn left_down(&mut self, x: f32, y: f32) {
        if let Some(i) = self.fan_at(x, y) {
            self.fan_press = Some((i, (x, y)));
            SetCapture(self.hwnd);
            return;
        }
        let Some(key) = self.tile_at(x, y) else { return };
        let Some(it) = self.item(&key) else { return };
        if !matches!(it.kind, Kind::App | Kind::Stack) { return; }
        self.press = Some((key, (x, y)));
        SetCapture(self.hwnd);
    }

    fn left_up(&mut self, x: f32, y: f32) {
        let dragged = self.drag.is_some();
        let pressed = self.press.take().map(|p| p.0);
        let fan_press = self.fan_press.take();
        if GetCapture() == self.hwnd { let _ = ReleaseCapture(); }
        if let Some((i, _)) = fan_press {
            if self.fan_at(x, y) == Some(i) { self.fan_click(i); }
            return;
        }
        if dragged { self.end_drag(); return; }
        let Some(under) = self.tile_at(x, y) else { return };
        let kind = self.item(&under).map(|i| i.kind);
        if pressed.as_deref() == Some(under.as_str()) || matches!(kind, Some(Kind::Trash)) { self.click(&under); }
    }

    fn right_up(&mut self, x: f32, y: f32) {
        if let Some(i) = self.fan_at(x, y) { self.fan_menu(i); return; }
        if let Some(k) = self.tile_at(x, y) { self.show_menu(&k); }
    }

    // ───────────────────────── the Recycle Bin and newest files ─────────────────────────

    /// Look whether the Recycle Bin has anything in it (off the UI thread) and switch its icon if that changed.
    fn check_bin(&mut self) {
        if self.bin_checking { return; }
        self.bin_checking = true;
        let (id, h) = (self.id, self.hwnd.0 as isize);
        std::thread::spawn(move || {
            let _ = CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
            post_done(h, Done::Bin(id, files::recycle_bin_info().0));
        });
    }

    fn bin_checked(&mut self, items: i64) {
        self.bin_checking = false;
        if items < 0 { return; }
        let full = items > 0;
        if full == self.bin_full { return; }
        self.bin_full = full;
        let key = self.bin_icon();
        if let Some(it) = self.items.iter_mut().find(|i| i.kind == Kind::Trash) { it.icon = key; }
        self.kick();
    }

    /// The Recycle Bin's icon (empty or full) into `icons`; its key.
    fn bin_icon(&mut self) -> Option<String> {
        let key = if self.bin_full { "bin:full" } else { "bin:empty" };
        if !self.icons.contains_key(key) {
            let icon = crate::icons::recycle_bin(&ui::gfx(), self.bin_full)?;
            self.icons.insert(key.into(), Rc::new(icon));
        }
        Some(key.into())
    }

    /// An icon by path into `icons` (IconCache.Get); its key.
    fn icon_for(&mut self, path: &str, px: i32) -> Option<String> {
        let key = format!("{}|{px}", path.to_lowercase());
        if !self.icons.contains_key(&key) {
            let icon = crate::icons::cached(&ui::gfx(), path, px)?;
            self.icons.insert(key.clone(), icon);
        }
        Some(key)
    }

    /// Stacks set to show their newest file: look for it (off the UI thread) and swap the icon when it changed.
    fn check_newest(&mut self) {
        if self.newest_checking { return; }
        let st = ui::settings();
        let mut want = Vec::new();
        for it in self.items.iter_mut().filter(|i| i.kind == Kind::Stack && i.folder.is_some()) {
            if items::icon_of(&st, &it.key) == "newest" { want.push((it.key.clone(), it.folder.clone().unwrap())); }
            else { it.newest = None; }
        }
        if want.is_empty() { return; }
        self.newest_checking = true;
        let (id, h) = (self.id, self.hwnd.0 as isize);
        std::thread::spawn(move || {
            let found = want.into_iter().map(|(k, f)| (k, files::recent_files(&f, 1, "date").into_iter().next().map(|e| e.path))).collect();
            post_done(h, Done::Newest(id, found));
        });
    }

    fn newest_checked(&mut self, found: Vec<(String, Option<String>)>) {
        self.newest_checking = false;
        let st = ui::settings();
        let mut changed = false;
        for (key, path) in found {
            if items::icon_of(&st, &key) != "newest" { continue; }
            if self.item(&key).map(|it| it.newest == path).unwrap_or(true) { continue; }
            // The new file's icon comes from the icon thread (a file still being scanned can keep the shell busy);
            // the old icon stays until it's there.
            let icon = match &path {
                None => None,
                Some(p) if crate::icons::is_cached(p, 128) => self.icon_for(p, 128),
                Some(p) => {
                    let (id, k2, p2) = (self.id, key.clone(), p.clone());
                    let _ = iconload::icon(self.hwnd, p, 128, move || with_dock(id, move |d| {
                        if d.item(&k2).map(|it| it.newest.as_deref() != Some(p2.as_str())).unwrap_or(true) { return; }
                        let icon = d.icon_for(&p2, 128);
                        if let Some(it) = d.item_mut(&k2) { it.icon = icon; }
                        d.kick();
                    }));
                    if let Some(it) = self.item_mut(&key) { it.newest = path.clone(); }
                    continue;
                }
            };
            if let Some(it) = self.item_mut(&key) { it.newest = path; it.icon = icon; changed = true; }
        }
        if changed { self.kick(); }
    }

    // ───────────────────────── hiding ─────────────────────────

    /// True when a screen point is on something of the dock's you can see (an icon, the panel).
    fn on_dock(&self, p: POINT) -> bool {
        let w = self.win;
        if p.x < w.left || p.x >= w.right || p.y < w.top || p.y >= w.bottom { return false; }
        let (x, y) = ((p.x - w.left) as f32 / self.scale, (p.y - w.top) as f32 / self.scale);
        // Only what you can see counts: the panel, the icons, the fan's files once they're out.
        let pp = self.panel_px;
        let on_panel = self.slide.value < 0.5 && p.x >= pp.left && p.x < pp.right && p.y >= pp.top && p.y < pp.bottom;
        on_panel || self.tile_at(x, y).is_some() || self.fan_at(x, y).is_some()
    }

    fn check_cursor(&mut self) {
        let mut p = POINT::default();
        let _ = GetCursorPos(&mut p);
        let mon = monitor(&self.screen_id).rcMonitor;
        let pp = self.panel_px;
        self.check_preview_hover(p);
        let at_edge = p.y >= mon.bottom - 2 && p.x >= pp.left - 40 && p.x <= pp.right + 40 && p.x >= mon.left && p.x < mon.right;
        // Still on the dock: over the panel (and the strip below it to the screen edge), or over something the dock
        // draws above it, such as a magnified icon.
        let pad = (6.0 * self.scale) as i32;
        let over = (p.x >= pp.left - pad && p.x <= pp.right + pad && p.y >= pp.top - pad && p.y <= mon.bottom) || self.on_dock(p);
        if at_edge && !self.revealed { self.revealed = true; self.update_hidden(); }
        if self.revealed {
            if over || self.menu_open || self.fan_open || self.preview.is_some() { self.outside_since = None; }
            else if let Some(t) = self.outside_since {
                if t.elapsed().as_millis() > 400 { self.revealed = false; self.outside_since = None; self.update_hidden(); }
            } else { self.outside_since = Some(Instant::now()); }
        }
    }

    fn update_hidden(&mut self) {
        let st = ui::settings();
        let hide = match st.dock_hide.as_str() {
            "never" => false,
            "always" => !self.revealed && !self.fan_open && !self.menu_open,
            _ => self.covered() && !self.revealed && !self.fan_open && !self.menu_open,
        };
        let target = if hide { 1.0 } else { 0.0 };
        if (self.slide.target - target).abs() > 0.001 { self.slide.target = target; self.kick(); }
    }

    /// True when the dock would sit on top of something: any window on the screen (not only the one in front)
    /// reaches into its strip.
    fn covered(&self) -> bool {
        if crate::hub::desktop_in_front() { return false; }
        let mon = monitor(&self.screen_id).rcMonitor;
        let h = ((self.s + 2.0 * PAD + BOTTOM_MARGIN) * self.scale) as i32;
        let zone = RECT { left: self.panel_px.left, top: mon.bottom - h, right: self.panel_px.right, bottom: mon.bottom };
        if zone.right <= zone.left { return false; }
        let meets = |r: &RECT| r.left < zone.right && r.right > zone.left && r.top < zone.bottom && r.bottom > zone.top;
        if let Some(fg) = crate::hub::foreground() { if !fg.minimized && meets(&fg.frame) { return true; } }
        crate::hub::with_windows(|ws| ws.iter().any(|w| !w.minimized && meets(&w.frame)))
    }

    /// At rest with the pointer gone for five minutes: drop the pieces drawn at sizes no longer shown.
    fn maybe_trim(&mut self) {
        if self.mouse.is_some() { self.hovered_at = Instant::now(); self.trimmed = false; return; }
        if !self.trimmed && !self.animating && self.hovered_at.elapsed().as_secs() >= 300 {
            // Icons of files once shown in a stack's fan go (they're loaded again when it opens); the dock's own stay.
            let keep: std::collections::HashSet<String> = self.items.iter().filter_map(|i| i.icon.clone())
                .chain(self.fan.iter().filter_map(|f| f.icon.clone())).collect();
            let gone: Vec<String> = self.icons.keys()
                .filter(|k| !keep.contains(*k) && !k.starts_with("bin:") && !k.starts_with("badge:")).cloned().collect();
            for k in gone {
                self.icons.remove(&k);
                if let Some((path, px)) = k.rsplit_once('|') { if let Ok(px) = px.parse() { crate::icons::forget(path, px); } }
            }
            for i in self.icons.values() { i.trim(); }
            self.comp.trim();
            // Labels are laid out again when next hovered: names of files once shown in a stack's fan add up.
            self.texts.clear();
            self.trimmed = true;
        }
    }
}

fn xy(l: LPARAM) -> (i32, i32) { ((l.0 & 0xFFFF) as i16 as i32, ((l.0 >> 16) & 0xFFFF) as i16 as i32) }

fn dock_of(hwnd: HWND) -> Option<(u32, f32)> {
    DOCKS.with(|d| d.try_borrow().ok().and_then(|d| d.iter().find(|dk| dk.hwnd == hwnd).map(|dk| (dk.id, dk.scale))))
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_DONE => {
            iconload::deliver();
            let done: Vec<Done> = std::mem::take(&mut *DONE.lock().unwrap());
            for d in done {
                match d {
                    Done::Bin(id, n) => with_dock(id, move |dk| dk.bin_checked(n)),
                    Done::Newest(id, f) => with_dock(id, move |dk| dk.newest_checked(f)),
                    Done::Warm(id, files) => with_dock(id, move |dk| dk.fan_warm(files)),
                }
            }
            return LRESULT(0);
        }
        _ => {}
    }
    // SAFETY: passes on exactly the message Windows sent this window.
    let Some((id, scale)) = dock_of(hwnd) else { return unsafe { DefWindowProcW(hwnd, msg, wp, lp) } };
    let at = |l: LPARAM| { let (x, y) = xy(l); (x as f32 / scale, y as f32 / scale) };
    match msg {
        WM_TIMER => {
            let t = wp.0;
            // Every 3 s, also take in whatever finished loading meanwhile (in case its notice went to a dock that's gone).
            if t == TIMER_BIN { let _ = PostMessageW(hwnd, WM_DONE, WPARAM(0), LPARAM(0)); }
            with_dock(id, move |d| match t {
                TIMER_CURSOR => d.check_cursor(),
                TIMER_BIN => {
                    if d.comp.recover(&ui::gfx()) { d.items_key.clear(); d.reposition(); d.kick(); }
                    d.check_bin(); d.check_newest(); d.maybe_trim();
                }
                _ => {}
            });
            return LRESULT(0);
        }
        WM_MOUSEMOVE => {
            let mut t = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
            // SAFETY: `t` is a local, sized in cbSize, naming this window.
            let _ = unsafe { TrackMouseEvent(&mut t) };
            let (x, y) = at(lp);
            let down = wp.0 & 1 != 0;
            with_dock(id, move |d| d.mouse_move(x, y, down));
            return LRESULT(0);
        }
        WM_MOUSELEAVE => {
            with_dock(id, |d| { if d.press.is_none() { d.mouse = None; if d.hover.take().is_some() { d.on_hover_changed(); } d.kick(); } });
            return LRESULT(0);
        }
        WM_LBUTTONDOWN => { let (x, y) = at(lp); with_dock(id, move |d| d.left_down(x, y)); return LRESULT(0); }
        WM_LBUTTONUP => { let (x, y) = at(lp); with_dock(id, move |d| d.left_up(x, y)); return LRESULT(0); }
        WM_RBUTTONDOWN => return LRESULT(0),
        WM_RBUTTONUP => { let (x, y) = at(lp); with_dock(id, move |d| d.right_up(x, y)); return LRESULT(0); }
        WM_CAPTURECHANGED => {
            with_dock(id, |d| { if d.drag.is_some() { d.end_drag(); } d.press = None; d.fan_press = None; });
            return LRESULT(0);
        }
        WM_DPICHANGED => {
            ui::later(move || with_dock(id, |d| { d.reposition(); d.items_key.clear(); d.on_hub_changed(); }));
            return LRESULT(0);
        }
        WM_DISPLAYCHANGE => ui::later(|| { crate::shell::screens::forget(); reconcile(); each_dock(|d| d.reposition()); }),
        _ => {}
    }
    // SAFETY: passes on exactly the message Windows sent this window.
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}
