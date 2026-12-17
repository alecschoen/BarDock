//! One top bar on one screen (TopBar.cs and TopBarExtras.cs): three floating pills (left: Start, desktops, the app
//! in front; centre: the clock island; right: status) that grow into one seamless full-width bar when a window
//! touches the top. The island grows in place to show music, volume or brightness and a 3D print, and opens on
//! hover. Drawn in software into a layered window, with the blur in a window below it (Backdrop.cs).
//!
//! Layout follows WPF's: positions are worked out in whole screen pixels first, then turned back into DIPs, so
//! nothing that should stand still moves by a pixel while something else animates.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use windows::core::w;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use super::surface::{BarSurface, Glass};
use super::{appbar::AppBar, media, printer, screens, shared, win, Mode};
use crate::gfx::{BlurPx, Canvas, Family, Gfx, Icon, Rgba, Text, TextStyle, Weight};
use crate::theme::icons_data as ic;
use crate::ui::{self, Ease, Smooth, Tween};
use crate::win::{DestroyWindow, FindWindowW, GetCursorPos, GetDpiForWindow, GetForegroundWindow, GetMonitorInfoW, GetWindowRect, IsWindowVisible, IsZoomed, KillTimer, MonitorFromRect, PostMessageW, RegisterWindowMessageW, ReleaseCapture, SetCapture, SetTimer, SetWindowPos, ShowWindow, UnregisterHotKey};
use windows::core::h;

pub const BAR_H: f32 = 32.0;
pub const FLOAT_TOP: f32 = 5.0;
pub const FLOAT_H: f32 = 30.0;
pub const SIDE: f32 = 8.0;
pub const TALL_H: f32 = 310.0;
/// The bar's height closed, and its strip's glass (see surface.rs).
const STRIP_H: f32 = BAR_H + 4.0;
const MUSIC_H: f32 = 140.0;
/// With the bar maximized, the island flows out of it with steep sloping walls: where it leaves the bar is at its
/// full width straight away, and the bottom starts this wide and spreads out to it.
const SLOPE_NARROW: f32 = 100.0;
const PLACEHOLDER: Rgba = Rgba(0xBE, 0x18, 0x5D, 255);
const PINK: Rgba = Rgba(0xF4, 0x72, 0xB6, 255);
const GREEN: Rgba = Rgba(0x10, 0xB9, 0x81, 255);
const YELLOW: Rgba = Rgba(0xFA, 0xCC, 0x15, 255);
const RED: Rgba = Rgba(0xEF, 0x44, 0x44, 255);
const STOP_RED: Rgba = Rgba(0xFC, 0xA5, 0xA5, 255);
const TIMER_EQ: usize = 11;
const TIMER_PEEK: usize = 12;
const TIMER_EXPLORER: usize = 13;
const HOTKEY_HIDE: i32 = 1;
const HOTKEY_SEARCH: i32 = 2;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Hit {
    Start, Desk(usize), App, Word(usize), More, Tab(usize), MoreTabs,
    TrayChevron, Tray(usize), SysMon(usize), Weather, Cc, Bell, Net, Vol, Bat, Search,
    Island, MusicTop, Seek, Prev, Play, Next, PrintPause, PrintStop,
    /// The island's list of new notifications: a row, Clear, and "N more" (opens the bell's panel).
    NoteRow(usize), NoteClear, NoteMore,
}

/// What the island shows.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Panel { IdleC, MusicC, VolC, PrintC, IdleE, MusicE, PrintE, NoteE, NoteL }

impl Panel { fn compact(self) -> bool { matches!(self, Panel::IdleC | Panel::MusicC | Panel::VolC | Panel::PrintC) } }

/// One thing in a pill's row: a width (DIPs, on whole pixels) and how to draw it.
enum El {
    Gap(f32),
    Button { hit: Hit, w: f32, h: f32, draw: Draw },
    Text { t: Rc<Text>, color: Rgba, hit: Option<Hit> },
    Img { icon: Rc<Icon> },
    Sep,
    Tab { hit: Hit, t: Rc<Text>, active: bool, w: f32 },
    Weather { w: f32 },
    SysMon { w: f32, h: f32 },
}

#[derive(Clone)]
enum Draw {
    Dots,
    Desk(f32, Rgba),
    Line(&'static str, f32, f32, Rgba),
    Wifi,
    Battery(i32, bool, Rc<Text>, f32),
    Chevron(f32),
    Tray(Option<Rc<Icon>>),
    /// The bell: how many notifications wait, and its bump (0..1) as one more goes in.
    Bell(usize, Option<f32>),
}

pub struct TopBar {
    pub screen_id: Option<String>,
    pub hwnd: HWND,
    /// The window's surface (taken out while a frame draws into it).
    surf: Option<BarSurface>,
    /// What's drawn outside the glass (the stack under the island's notifications), in DIPs: clicks there too.
    extra_rgn: Vec<[f32; 4]>,
    pub scale: f32,
    /// The screen's width in DIPs, and its rectangles in pixels.
    w: f32,
    pub mon: RECT,
    work: RECT,
    appbar: Option<AppBar>,
    tall: bool,
    hidden_full: bool,
    shown_now: bool,
    attach: Smooth,
    isl_w: Smooth,
    isl_h: Smooth,
    isl_h_exp: f32,
    /// With the bar maximized: the island's width where it leaves the bar, and the width of its bottom (narrower
    /// while it flows out, so the walls slope); and when it last started opening or closing, for the delays.
    isl_top: f32,
    isl_wb: Smooth,
    isl_open: bool,
    isl_turn: Instant,
    isl_rest_w: f32,
    mode: Mode,
    expanded: bool,
    hovering: bool,
    /// A leave came while the pointer was still on the hovered part; it's being looked at again shortly.
    leave_pending: bool,
    hover_timer: usize,
    panel: Option<Panel>,
    fade: (Instant, f32),
    /// What the island showed before `panel`, fading out while the new one fades in.
    fade_from: Option<Panel>,
    /// The last song the island showed (title, artist, cover). Between songs players briefly report no song at all;
    /// the island keeps showing this one through that gap (the C#'s _songTitle kept its text the same way).
    last_song: (String, String, Option<std::rc::Rc<Icon>>),
    hover: Option<Hit>,
    press: Option<Hit>,
    hits: Vec<(Hit, [f32; 4])>,
    island_rect: [f32; 4],
    desk_w: Vec<Tween>,
    desk_current: usize,
    tray_turn: Tween,
    pub seeking: Option<f32>,
    stop_asked: Option<Instant>,
    pub menu_open: bool,
    peeking: bool,
    peek_at: Option<Instant>,
    dodged: bool,
    pub owns_shortcuts: bool,
    eq_on: bool,
    eq_start: Instant,
    /// Where the equalizer was last drawn, in the surface's pixels: its ticks redraw only that.
    eq_px: std::cell::Cell<Option<RECT>>,
    last: Instant,
    pub animating: bool,
    dirty: bool,
    texts: RefCell<HashMap<(String, u32, u8, u8, u32), Rc<Text>>>,
    fit_key: String,
    fit_level: usize,
    tab_order: Vec<isize>,
    explorer: Option<(HWND, Option<String>)>,
    copied_at: Option<Instant>,
    left_px: (i32, i32),
    right_px: (i32, i32),
    app_icon: Option<Rc<Icon>>,
    app_icon_key: String,
    /// A tray icon held down: dragged sideways to reorder, or down off the bar to put it back in the card.
    tray_drag: Option<TrayDrag>,
    /// When the bar last checked that its screen and its strip are still as it left them (keep_place), and how many
    /// times it found the strip gone since it last moved screens (logged the first few; it gives up after 8).
    place_check: Instant,
    strip_fixes: u32,
    /// Checks in a row that found the strip not kept free after the bar had asked for it.
    strip_missing: u32,
    /// Windows seen reaching into the strip on the last look (moved if still there on the next), and how often
    /// each was moved since the bar last moved screens (three times at most: one that keeps going back wants to).
    strip_seen: Vec<isize>,
    strip_moved: HashMap<isize, u32>,
}

struct TrayDrag {
    key: String,
    press: (f32, f32),
    /// Where on the icon it was taken (from its left edge).
    grab: f32,
    /// Its slot when taken, and its slot now (in the bar's order).
    from: usize,
    index: usize,
    at: (f32, f32),
    row_top: f32,
    active: bool,
    drop_out: bool,
}

/// Run `f` on the bar with this window, if it's still there.
fn on(h: HWND, f: impl FnOnce(&mut TopBar)) { super::with_bar(h, f); }

fn lerp(a: f32, b: f32, t: f32) -> f32 { a + (b - a) * t }

/// How far the pills have merged into the full bar, for attach `a`: they stretch out solid and round-ended first,
/// and only in the last third flatten their ends and give way to the full bar (the other way round when detaching).
fn smooth01(t: f32) -> f32 { let t = t.clamp(0.0, 1.0); t * t * (3.0 - 2.0 * t) }
fn mix(a: Rgba, b: Rgba, t: f32) -> Rgba {
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t.clamp(0.0, 1.0)).round() as u8;
    Rgba(l(a.0, b.0), l(a.1, b.1), l(a.2, b.2), l(a.3, b.3))
}
fn round_path(x: f32, y: f32, w: f32, h: f32, r: f32) -> String {
    let r = r.min(w / 2.0).min(h / 2.0).max(0.0);
    format!("M{} {y}H{}A{r} {r} 0 0 1 {} {}V{}A{r} {r} 0 0 1 {} {}H{}A{r} {r} 0 0 1 {x} {}V{}A{r} {r} 0 0 1 {} {y}Z",
        x + r, x + w - r, x + w, y + r, y + h - r, x + w - r, y + h, x + r, y + h - r, y + r, x + r)
}

/// The corners of the maximized bar with the island flowing out of it, left to right along the bar's bottom:
/// the walls run from cx ± top at the bar's bottom (y0) to cx ± bottom at the island's (y1); each corner's radius.
fn slope_corners(cx: f32, top: f32, bottom: f32, y0: f32, y1: f32, f: f32, r: f32) -> [(f32, f32, f32); 4] {
    [(cx - top, y0, f), (cx - bottom, y1, r), (cx + bottom, y1, r), (cx + top, y0, f)]
}

/// One rounded corner between straight sides: where it starts and ends, and its curve's two control points.
fn corner(p: (f32, f32), v: (f32, f32), n: (f32, f32), rad: f32) -> [(f32, f32); 4] {
    let (lp, ln) = (((p.0 - v.0).powi(2) + (p.1 - v.1).powi(2)).sqrt().max(1e-3), ((n.0 - v.0).powi(2) + (n.1 - v.1).powi(2)).sqrt().max(1e-3));
    let t = rad.min(lp / 2.0).min(ln / 2.0);
    let i = (v.0 + (p.0 - v.0) / lp * t, v.1 + (p.1 - v.1) / lp * t);
    let o = (v.0 + (n.0 - v.0) / ln * t, v.1 + (n.1 - v.1) / ln * t);
    let k = 0.5523;
    [i, (i.0 + (v.0 - i.0) * k, i.1 + (v.1 - i.1) * k), (o.0 + (v.0 - o.0) * k, o.1 + (v.1 - o.1) * k), o]
}

/// The bar's bottom with the island flowing out of it, as path data: closed along the bar's bottom (to fill), or
/// as the line along it (the outline, `inset` in from the edge).
#[allow(clippy::too_many_arguments)]
fn slope_path(w: f32, cx: f32, top: f32, bottom: f32, y0: f32, y1: f32, f: f32, r: f32, inset: f32, closed: bool) -> String {
    let (top, bottom, y0, y1) = (top - inset, bottom - inset, y0 - inset, y1 - inset);
    let mut pts = vec![(0.0, y0)];
    pts.extend(slope_corners(cx, top, bottom, y0, y1, f, r).iter().map(|&(x, y, _)| (x, y)));
    pts.push((w, y0));
    let rads = slope_corners(cx, top, bottom, y0, y1, f, r).map(|c| c.2);
    let mut d = format!("M0 {y0}");
    for i in 1..5 {
        let [a, b, c2, e] = corner(pts[i - 1], pts[i], pts[i + 1], rads[i - 1]);
        d += &format!("L{} {}C{} {} {} {} {} {}", a.0, a.1, b.0, b.1, c2.0, c2.1, e.0, e.1);
    }
    d += &format!("L{w} {y0}");
    if closed { d += "Z"; }
    d
}

fn merged(a: f32) -> f32 { let t = ((a - 0.65) / 0.35).clamp(0.0, 1.0); t * t * (3.0 - 2.0 * t) }
fn inside(r: &[f32; 4], x: f32, y: f32) -> bool { x >= r[0] && x < r[0] + r[2] && y >= r[1] && y < r[1] + r[3] }

/// Make the bar's window: composition visuals only (the drawing and the glass under it, see surface.rs).
fn make_window(x: i32, y: i32, w: i32, h: i32) -> HWND {
    // SAFETY: `wc` outlives RegisterClassExW, the w! names are static, and wndproc has the WNDPROC signature;
    // each DwmSetWindowAttribute gets a pointer to a local 4-byte value and says 4.
    unsafe {
        let hinst = windows::Win32::System::LibraryLoader::GetModuleHandleW(None).unwrap();
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32, lpfnWndProc: Some(wndproc), hInstance: hinst.into(),
            lpszClassName: w!("BarDockRsTopBar"), hCursor: LoadCursorW(None, IDC_ARROW).unwrap(), ..Default::default()
        };
        RegisterClassExW(&wc);
        let hwnd = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_NOREDIRECTIONBITMAP, w!("BarDockRsTopBar"),
            w!("BarDock top bar"), WS_POPUP, x, y, w, h, None, None, hinst, None).unwrap();
        let on: i32 = 1;
        let _ = DwmSetWindowAttribute(hwnd, DWMWINDOWATTRIBUTE(17) /* USE_HOSTBACKDROPBRUSH */, &on as *const _ as _, 4);
        let pref: i32 = 1;
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, &pref as *const _ as _, 4);
        let none: u32 = 0xFFFFFFFE;
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_BORDER_COLOR, &none as *const _ as _, 4);
        hwnd
    }
}

impl TopBar {
    pub fn new(g: &Gfx, screen_id: Option<String>) -> TopBar {
        let sc = screens::of(screen_id.as_deref());
        let mon = sc.bounds;
        let hwnd = make_window(mon.left, mon.top, mon.right - mon.left, 40);
        let scale = GetDpiForWindow(hwnd) as f32 / 96.0;
        let scale = ui::test_scale().unwrap_or(if scale <= 0.0 { 1.0 } else { scale });
        let wpx = mon.right - mon.left;
        let surf = BarSurface::new(g, hwnd, mon.left, mon.top, wpx, (TALL_H * scale).ceil() as i32, (STRIP_H * scale).ceil() as i32).unwrap();
        let mut b = TopBar {
            screen_id, hwnd, surf: Some(surf), extra_rgn: Vec::new(), scale, w: wpx as f32 / scale, mon, work: sc.work, appbar: None, tall: false,
            hidden_full: false, shown_now: false,
            attach: Smooth::new(0.0, 12.0), isl_w: Smooth::new(160.0, 16.0), isl_h: Smooth::new(FLOAT_H, 16.0), isl_h_exp: 0.0,
            isl_top: 160.0, isl_wb: Smooth::new(SLOPE_NARROW, 12.0), isl_open: false, isl_turn: Instant::now(), isl_rest_w: 160.0,
            mode: Mode::Idle, expanded: false, hovering: false, leave_pending: false, hover_timer: 0, panel: None, fade: (Instant::now(), 0.0), fade_from: None, last_song: Default::default(),
            hover: None, press: None, hits: Vec::new(), island_rect: [0.0; 4], desk_w: Vec::new(), desk_current: usize::MAX,
            tray_turn: Tween::new(0.0), seeking: None, stop_asked: None, menu_open: false,
            peeking: false, peek_at: None, dodged: false, owns_shortcuts: false, eq_on: false, eq_start: Instant::now(), eq_px: Default::default(),
            last: Instant::now(), animating: false, dirty: true, texts: RefCell::new(HashMap::new()), fit_key: String::new(), fit_level: 0,
            tab_order: Vec::new(), explorer: None, copied_at: None, left_px: (0, 0), right_px: (0, 0), app_icon: None, app_icon_key: String::new(), tray_drag: None,
            place_check: Instant::now(), strip_fixes: 0, strip_missing: 0, strip_seen: Vec::new(), strip_moved: HashMap::new(),
        };
        let h = (b.height_dip() * scale).ceil() as i32;
        b.sf().h = h;
        if !b.user_hidden() { b.appbar = Some(AppBar::new(hwnd)); }
        else { SetTimer(hwnd, TIMER_PEEK, 80, None); }
        b.reposition();
        b
    }

    fn sf(&mut self) -> &mut BarSurface { self.surf.as_mut().expect("bar surface") }
    fn height_dip(&self) -> f32 { if self.tall { TALL_H } else { STRIP_H } }
    /// To pixels as the C#'s Px (Math.Round: halves go to the even number).
    fn px(&self, v: f32) -> i32 { (v * self.scale).round_ties_even() as i32 }
    fn d(&self, px: i32) -> f32 { px as f32 / self.scale }
    /// A width as WPF's layout rounding leaves it: up to whole pixels.
    fn cw(&self, v: f32) -> f32 { (v * self.scale - 0.001).ceil() / self.scale }

    pub fn close(&mut self) {
        self.appbar = None;
        let _ = UnregisterHotKey(self.hwnd, HOTKEY_HIDE);
        let _ = UnregisterHotKey(self.hwnd, HOTKEY_SEARCH);
        if let Some(sf) = &self.surf { sf.place(false); }
        let _ = DestroyWindow(self.hwnd);
    }

    fn text(&self, s: &str, size: f32, weight: Weight, family: Family, tabular: bool, max_w: Option<f32>) -> Rc<Text> {
        let key = (s.to_string(), (size * 10.0) as u32, weight as u8, family as u8 | (tabular as u8) << 4, max_w.map(|m| (m * 10.0) as u32).unwrap_or(0));
        if let Some(t) = self.texts.borrow().get(&key) { return t.clone(); }
        let st = TextStyle { size, weight, family, tabular, classic: true, ppd: self.scale, max_w, ellipsis: max_w.is_some(), ..Default::default() };
        let t = Rc::new(ui::gfx().text_with(s, &st));
        let mut m = self.texts.borrow_mut();
        if m.len() > 400 { m.clear(); }
        m.insert(key, t.clone());
        t
    }
    fn t13(&self, s: &str, weight: Weight) -> Rc<Text> { self.text(s, 13.0, weight, Family::Text, false, None) }

    // ───────────────────────── window and screen ─────────────────────────

    /// Put the bar across the top of its screen and reserve its strip.
    pub fn reposition(&mut self) {
        let sc = screens::of(self.screen_id.as_deref());
        if sc.bounds != self.mon { self.strip_fixes = 0; self.strip_missing = 0; self.strip_moved.clear(); }
        self.mon = sc.bounds;
        self.work = sc.work;
        let s = GetDpiForWindow(self.hwnd) as f32 / 96.0;
        let s = ui::test_scale().unwrap_or(if s <= 0.0 { 1.0 } else { s });
        let wpx = self.mon.right - self.mon.left;
        if (s - self.scale).abs() > 0.001 || wpx != self.sf().w {
            self.scale = s;
            let hpx = (TALL_H * s).ceil() as i32;
            if let Some(sf) = self.surf.as_mut() { sf.resize(wpx, hpx, (STRIP_H * s).ceil() as i32); }
            self.texts.borrow_mut().clear();
            self.fit_key.clear();
        }
        self.w = wpx as f32 / s;
        let (x, y, h) = (self.mon.left, self.mon.top, (self.height_dip() * s).ceil() as i32);
        let sf = self.sf();
        sf.x = x;
        sf.y = y;
        sf.w = wpx;
        sf.h = h;
        let show = !self.hidden_full && !self.hidden_now();
        let _ = SetWindowPos(self.hwnd, HWND_TOPMOST, self.mon.left, self.mon.top, wpx, h, SWP_NOACTIVATE);
        let (mon, h) = (self.mon, (BAR_H * s).round() as i32);
        if let Some(a) = self.appbar.as_mut() { a.reserve(mon, h); }
        self.check_attach();
        self.apply_visibility_to(show);
        self.kick();
    }

    fn set_tall(&mut self, tall: bool) {
        if tall == self.tall { return; }
        self.tall = tall;
        let h = (self.height_dip() * self.scale).ceil() as i32;
        self.sf().h = h;
        let w = self.sf().w;
        let _ = SetWindowPos(self.hwnd, HWND_TOPMOST, self.mon.left, self.mon.top, w, h, SWP_NOACTIVATE);
        self.follow();
    }

    /// Keep the strip's glass window just under the bar's (see surface.rs).
    fn follow(&self) {
        let shown = IsWindowVisible(self.hwnd).as_bool();
        if let Some(sf) = &self.surf { sf.place(shown); }
    }

    pub fn kick(&mut self) {
        self.dirty = true;
        if !self.animating { self.animating = true; self.last = Instant::now(); }
    }

    // ───────────────────────── hiding ─────────────────────────

    fn user_hidden(&self) -> bool { let s = ui::settings(); s.bar_hidden && s.bar_hide_key }
    fn dodge_mode(&self) -> bool { ui::settings().bar_hide_mode != "always" }
    fn hidden_now(&self) -> bool { self.user_hidden() && !self.peeking && (!self.dodge_mode() || self.dodged) }

    fn apply_visibility(&mut self) { let show = !self.hidden_full && !self.hidden_now(); self.apply_visibility_to(show); }

    fn apply_visibility_to(&mut self, show: bool) {
        let _ = ShowWindow(self.hwnd, if show { SW_SHOWNOACTIVATE } else { SW_HIDE });
        if show { let _ = SetWindowPos(self.hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE); }
        if let Some(sf) = &self.surf { sf.place(show); }
        if show && !self.shown_now { self.kick(); }
        self.shown_now = show;
    }

    /// Hide the bar and give its strip back to windows, or bring it back (SetHidden).
    pub fn set_hidden(&mut self, hidden: bool) {
        self.peeking = false;
        self.dodged = hidden && self.dodge_mode() && self.covered();
        if hidden {
            self.appbar = None;
            SetTimer(self.hwnd, TIMER_PEEK, 80, None);
        } else {
            let _ = KillTimer(self.hwnd, TIMER_PEEK);
            if self.appbar.is_none() { self.appbar = Some(AppBar::new(self.hwnd)); self.reposition(); }
        }
        self.apply_visibility();
    }

    pub fn apply_hide_mode(&mut self) {
        if !self.user_hidden() { return; }
        self.peeking = false;
        self.dodged = self.dodge_mode() && self.covered();
        self.apply_visibility();
    }

    fn update_dodge(&mut self) {
        if !self.user_hidden() || !self.dodge_mode() { self.dodged = false; return; }
        let covered = self.covered();
        if covered == self.dodged { return; }
        if covered && !self.peeking && (self.menu_open || ui::menu::current().is_some() || self.mouse_on_bar()) { self.peeking = true; }
        self.dodged = covered;
        self.apply_visibility();
    }

    fn covered(&self) -> bool {
        if win::desktop_in_front() { return false; }
        let m = self.mon;
        let zone = RECT { left: m.left, top: m.top, right: m.right, bottom: m.top + (BAR_H * self.scale).round() as i32 };
        let hit = |f: &RECT| f.left < zone.right && f.right > zone.left && f.top < zone.bottom && f.bottom > zone.top;
        if let Some(fg) = win::foreground() { if !fg.minimized && hit(&fg.frame) { return true; } }
        win::windows().iter().any(|w| {
            if w.minimized || !hit(&w.frame) { return false; }
            let full = w.frame.left <= m.left && w.frame.right >= m.right && w.frame.top <= m.top;
            full || IsZoomed(w.hwnd).as_bool()
        })
    }

    fn mouse_on_bar(&self) -> bool {
        let mut p = POINT::default();
        let _ = GetCursorPos(&mut p);
        let reach = BAR_H.max(self.isl_h.value) + 24.0;
        p.x >= self.mon.left && p.x < self.mon.right && p.y >= self.mon.top && (p.y as f32) < self.mon.top as f32 + reach * self.scale
    }

    fn peek_tick(&mut self) {
        if !self.user_hidden() { let _ = KillTimer(self.hwnd, TIMER_PEEK); return; }
        let mut p = POINT::default();
        let _ = GetCursorPos(&mut p);
        let on_screen = p.x >= self.mon.left && p.x < self.mon.right;
        if !self.peeking {
            if self.dodge_mode() && !self.dodged { self.peek_at = None; return; }
            if on_screen && p.y <= self.mon.top + 1 {
                match self.peek_at {
                    None => self.peek_at = Some(Instant::now()),
                    Some(t) if t.elapsed().as_millis() > 150 => { self.peeking = true; self.peek_at = None; self.apply_visibility(); }
                    _ => {}
                }
            } else { self.peek_at = None; }
            return;
        }
        if !self.mouse_on_bar() && !self.menu_open && ui::menu::current().is_none() { self.peeking = false; self.apply_visibility(); }
    }

    fn set_fullscreen_hidden(&mut self, hide: bool) {
        if hide == self.hidden_full { return; }
        self.hidden_full = hide;
        self.apply_visibility();
    }

    pub fn reset_appbar(&mut self) {
        self.appbar = None;
        if !self.user_hidden() { self.appbar = Some(AppBar::new(self.hwnd)); }
        self.set_fullscreen_hidden(false);
        self.reposition();
    }

    /// Register the shortcuts that are on (one bar does, so they fire once).
    pub fn apply_shortcuts(&mut self) {
        let s = ui::settings();
        // SAFETY: `self.hwnd` is this bar's live window, on this (the UI) thread, which is what register_hotkey needs.
        unsafe {
            let _ = UnregisterHotKey(self.hwnd, HOTKEY_HIDE);
            let _ = UnregisterHotKey(self.hwnd, HOTKEY_SEARCH);
            if !self.owns_shortcuts { return; }
            if s.bar_hide_key { register_hotkey(self.hwnd, HOTKEY_HIDE, &s.bar_hide_shortcut); }
            if s.search { register_hotkey(self.hwnd, HOTKEY_SEARCH, &s.search_shortcut); }
        }
        if !s.bar_hide_key && s.bar_hidden { ui::later(|| super::set_bars_hidden(false)); }
    }

    // ───────────────────────── state ─────────────────────────

    /// The windows changed: attach to them or not, the app in front, the left side's extras.
    pub fn on_windows(&mut self) {
        self.check_attach();
        self.update_dodge();
        let (icon_key, path) = match win::foreground() {
            None => ("desktop".to_string(), format!("{}\\explorer.exe", std::env::var("windir").unwrap_or("C:\\Windows".into()))),
            Some(f) => (f.exe.clone(), f.exe.clone()),
        };
        if icon_key != self.app_icon_key {
            self.app_icon_key = icon_key;
            self.app_icon = if path.is_empty() { None } else { shared::app_icon(&path) };
        }
        self.update_explorer_hwnd();
        self.stay_on_top();
        self.kick();
    }

    /// The window tracker's 400 ms look (the C#'s Hub raises Changed on every one, and OnHubChanged runs). The
    /// windows may be the same, but the work area may not be: it moves down once the strip is reserved, and when a
    /// taskbar comes or goes. So attach is decided again, and the bar goes back above other always-on-top windows.
    pub fn on_tick(&mut self) {
        if self.check_attach() { self.kick(); }
        self.update_dodge();
        self.stay_on_top();
        self.keep_place();
        self.fit_windows();
    }

    /// The work area of the bar's screen as it is now (`work` is only read now and then).
    fn live_work(&self) -> Option<RECT> {
        use windows::Win32::Graphics::Gdi::{MONITORINFO, MONITOR_DEFAULTTONEAREST};
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        GetMonitorInfoW(MonitorFromRect(&self.mon, MONITOR_DEFAULTTONEAREST), &mut mi).as_bool().then_some(mi.rcWork)
    }

    /// Every look (400 ms): maximized and snapped windows left reaching up under the bar once its strip is kept
    /// free are moved down to fit, as Windows does when the strip moves. Only windows seen there twice in a row,
    /// so one Windows is still placing isn't fought over.
    fn fit_windows(&mut self) {
        let h = (BAR_H * self.scale).round() as i32;
        let work = match self.live_work() {
            Some(w) if self.appbar.is_some() && w.top >= self.mon.top + h => w,
            _ => { self.strip_seen.clear(); return; }
        };
        let found = win::reaching_into_strip(self.mon, work);
        let seen = std::mem::replace(&mut self.strip_seen, found.iter().map(|(w, _)| w.0 as isize).collect());
        for (hwnd, r) in found {
            let key = hwnd.0 as isize;
            if !seen.contains(&key) { continue; }
            let n = self.strip_moved.entry(key).or_insert(0);
            if *n >= 3 { continue; }
            *n += 1;
            if *n == 1 { crate::log(&format!("bar: a window reached up under the bar ({}); moving it down", win::class_of(hwnd))); }
            // Async: a hung app must never hold up the bar.
            let _ = SetWindowPos(hwnd, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_ASYNCWINDOWPOS);
        }
    }

    /// Every 2 s: the bar's screen may have moved or gone without a message reaching it, and Explorer may have
    /// dropped the strip (screens coming and going keep it busy, and it rebuilds the work areas then). Either way
    /// the bar is placed again, so windows don't end up under it and no other screen keeps a gap at the top.
    fn keep_place(&mut self) {
        if self.place_check.elapsed() < Duration::from_secs(2) { return; }
        self.place_check = Instant::now();
        let sc = screens::of(self.screen_id.as_deref());
        if sc.bounds != self.mon {
            crate::log("bar: its screen changed without a message reaching it; placing the bars again");
            crate::shell::screens::forget();
            ui::later(super::screens_changed);
            return;
        }
        if self.appbar.is_none() { return; }
        let Some(work) = self.live_work() else { return };
        let h = (BAR_H * self.scale).round() as i32;
        if work.top >= self.mon.top + h { self.strip_missing = 0; return; }
        // Fixed often enough since the bar was last placed: something keeps taking the strip back, and fighting
        // it would only make maximized windows jump.
        if self.strip_fixes >= 8 { return; }
        let Some(a) = self.appbar.as_mut() else { return };
        if a.since_reserve() < Duration::from_secs(3) { return; }
        self.strip_missing += 1;
        self.strip_fixes += 1;
        let log = self.strip_fixes <= 3;
        if self.strip_missing == 1 {
            if log { crate::log(&format!("bar: its strip isn't kept free (work area top {} on a screen from {}); asking again", work.top, self.mon.top)); }
            let mon = self.mon;
            a.reserve(mon, h);
        } else {
            // Explorer took the ask but didn't move the work area (it can lose track of it while screens change):
            // set it as Explorer would have.
            if log { crate::log("bar: Explorer still doesn't keep the strip free; setting the work area"); }
            super::set_work_area(RECT { top: self.mon.top + h, ..work });
            self.strip_missing = 0;
        }
    }

    /// The screen this bar is across, in pixels.
    pub fn screen_bounds(&self) -> RECT { self.mon }

    /// One full bar when a window reaches the top of the work area, as the monitor has it now (OnHubChanged asks
    /// with Mon() each time: `work` as read when the bar was placed is from before the strip was reserved, and a
    /// maximized window, which starts below the strip, never reached it). True when attach changed.
    fn check_attach(&mut self) -> bool {
        use windows::Win32::Graphics::Gdi::{MONITORINFO, MONITOR_DEFAULTTONEAREST};
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let m = MonitorFromRect(&self.mon, MONITOR_DEFAULTTONEAREST);
        if GetMonitorInfoW(m, &mut mi).as_bool() { self.work = mi.rcWork; }
        let tol = (14.0 * self.scale).round_ties_even() as i32;
        let target = if win::any_touches_top(self.mon, self.work, tol) { 1.0 } else { 0.0 };
        if (self.attach.target - target).abs() > 0.001 { self.attach.target = target; true } else { false }
    }

    /// Stay on top of other always-on-top windows now and then.
    fn stay_on_top(&self) {
        if !self.hidden_full && !self.hidden_now() && !self.menu_open && ui::menu::current().is_none() && !foreign_popup_open() {
            let _ = SetWindowPos(self.hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            self.follow();
        }
    }

    /// A new bar starts where it belongs, not animating in from floating (Loaded snaps the three).
    pub fn snap(&mut self) {
        self.attach.snap();
        self.isl_w.snap();
        let a = self.attach.value;
        self.isl_h.target = if self.isl_h_exp > 0.0 { self.isl_h_exp } else { lerp(FLOAT_H, BAR_H, a) };
        self.isl_h.snap();
        self.isl_open = self.isl_h_exp > 0.0;
        self.isl_top = self.isl_w.value;
        self.isl_wb.target = if self.isl_open || a <= 0.99 { self.isl_w.value } else { SLOPE_NARROW };
        self.isl_wb.snap();
    }

    /// The fast tick: the level has shown for 1.8 s, or the gap after a song has lasted 3 s with nothing playing:
    /// back to what the island shows otherwise (the C#'s PollVolume and _fast.Tick check the state on every tick).
    pub fn settle_island(&mut self) {
        let sh = shared::get();
        let level_over = self.mode == Mode::Volume && sh.volume_shown_at.map(|t| t.elapsed().as_secs_f32() > 1.8).unwrap_or(true);
        let linger_over = self.mode == Mode::Music && !media::with(|m| m.has_media && m.playing)
            && sh.music_seen_at.map(|t| t.elapsed().as_secs_f32() >= 3.0).unwrap_or(true);
        if level_over || linger_over { self.update_island(); }
    }

    fn update_explorer_hwnd(&mut self) {
        let fg = win::foreground();
        let on = ui::settings().explorer_actions && fg.as_ref().map(|f| crate::search::explorer::is_explorer(f.hwnd)).unwrap_or(false);
        if on {
            let h = fg.unwrap().hwnd;
            if self.explorer.as_ref().map(|e| e.0) != Some(h) {
                self.explorer = Some((h, None));
                self.update_explorer();
            }
            SetTimer(self.hwnd, TIMER_EXPLORER, 700, None);
        } else if self.explorer.is_some() {
            self.explorer = None;
            let _ = KillTimer(self.hwnd, TIMER_EXPLORER);
        }
    }

    fn update_explorer(&mut self) {
        let Some((h, _)) = self.explorer.clone() else { return };
        let me = self.hwnd;
        crate::search::explorer::folder_soon(h, move |folder| on(me, |b| {
            // Only for the window still in front (the answer may come after another was brought forward).
            if let Some((now, old)) = b.explorer.clone() {
                if now == h && folder != old { b.explorer = Some((h, folder)); b.kick(); }
            }
        }));
    }

    /// Decide what the island shows and how big it is, then animate there (UpdateIsland).
    pub fn update_island(&mut self) {
        let now = Instant::now();
        let sh = shared::get();
        let volume_recent = sh.volume_shown_at.map(|t| t.elapsed().as_secs_f32() < 1.8).unwrap_or(false);
        let (has_media, playing) = media::with(|m| (m.has_media, m.has_media && m.playing));
        if let Some(song) = media::with(|m| (!m.title.is_empty()).then(|| (m.title.clone(), m.artist.clone(), m.cover.clone()))) { self.last_song = song; }
        let title_known = !self.last_song.0.is_empty();
        if playing { shared::set(|s| s.music_seen_at = Some(now)); }
        let seen = shared::get().music_seen_at;
        let lingering = !playing && title_known && seen.map(|t| t.elapsed().as_secs_f32() < 3.0).unwrap_or(false);
        let printing = super::print_showing();
        let cal_open = super::calendar_card::card_open();
        // New notifications show on the first screen's bar only.
        let notes = if self.owns_shortcuts && !cal_open { super::notes_isl::showing() } else { Vec::new() };
        self.mode = if volume_recent { Mode::Volume } else if !notes.is_empty() { Mode::Note } else if playing || lingering { Mode::Music } else if printing { Mode::Printing } else { Mode::Idle };
        let big = self.expanded && self.mode != Mode::Volume && !cal_open;
        let (panel, w, h) = if self.mode == Mode::Note {
                if super::notes_isl::list_open() { (Panel::NoteL, 440.0, note_list_h(notes.len())) } else { (Panel::NoteE, 440.0, 84.0) }
            }
            else if big && self.mode == Mode::Printing { (Panel::PrintE, 340.0, 150.0) }
            else if big && (has_media || lingering) { (Panel::MusicE, 380.0, MUSIC_H) }
            else if big { (Panel::IdleE, 340.0, 96.0) }
            else {
                let p = match self.mode { Mode::Music => Panel::MusicC, Mode::Volume => Panel::VolC, Mode::Printing => Panel::PrintC, Mode::Idle | Mode::Note => Panel::IdleC };
                let cw = self.compact_width(p);
                let w = (if self.mode == Mode::Idle { 150.0f32 } else { 170.0 }).max(cw + 32.0);
                self.isl_rest_w = w;
                (p, w, 0.0)
            };
        let eq = (panel == Panel::MusicC) || (panel == Panel::MusicE && media::with(|m| m.playing));
        if eq != self.eq_on {
            self.eq_on = eq;
            if eq { self.eq_start = Instant::now(); SetTimer(self.hwnd, TIMER_EQ, 42, None); } else { let _ = KillTimer(self.hwnd, TIMER_EQ); }
        }
        let grown = big || self.mode == Mode::Note;
        if self.panel != Some(panel) {
            self.fade_from = self.panel;
            self.panel = Some(panel);
            self.fade = (Instant::now(), if grown { 220.0 } else { 160.0 });
        }
        self.isl_w.target = w;
        self.isl_h_exp = h;
        if grown { self.set_tall(true); }
        self.kick();
    }

    // ───────────────────────── frames ─────────────────────────

    /// One frame: step the animations, lay out, draw. Returns whether it should keep going.
    pub fn frame(&mut self) -> bool {
        let now = Instant::now();
        let dt = (now - self.last).as_secs_f32().min(0.05) / crate::dock::slowmo();
        self.last = now;
        let mut moving = self.attach.step(dt);
        let a = self.attach.value;
        let compact_h = lerp(FLOAT_H, BAR_H, a);
        // Maximized, the island flows out: the bottom waits a moment, then spreads; going back, it narrows first
        // and the island is drawn up into the bar a moment later.
        let open = self.isl_h_exp > 0.0;
        if open != self.isl_open { self.isl_open = open; self.isl_turn = now; }
        let since = (now - self.isl_turn).as_secs_f32() / crate::dock::slowmo();
        let attached = a > 0.99;
        let closed = self.isl_h.value <= compact_h + 0.5;
        let hold = attached && !open && !closed && since < 0.05;
        self.isl_h.target = if open { self.isl_h_exp } else if hold { self.isl_h.value } else { compact_h };
        moving |= self.isl_w.step(dt);
        moving |= self.isl_h.step(dt);
        if attached {
            if open { self.isl_top = self.isl_w.target.max(self.isl_w.value); } else if closed { self.isl_top = self.isl_w.value; }
            self.isl_wb.target = if !open { SLOPE_NARROW } else if since < 0.07 { self.isl_wb.value } else { self.isl_w.target };
            self.isl_wb.speed = if open { 12.0 } else { 14.0 };
            if !open && closed { self.isl_wb.snap(); }
            moving |= self.isl_wb.step(dt);
            moving |= (open && since < 0.07) || hold;
        } else {
            self.isl_top = self.isl_w.value;
            self.isl_wb.target = self.isl_w.value;
            self.isl_wb.snap();
        }
        if self.isl_h_exp <= 0.0 && !moving && self.tall { self.set_tall(false); }
        moving |= self.desk_w.iter().any(|t| t.moving()) || self.tray_turn.moving();
        moving |= self.fade.0.elapsed().as_secs_f32() * 1000.0 / crate::dock::slowmo() < self.fade.1;
        moving |= ui::settings().notifications && super::notes::bump().is_some();
        self.animating = moving;
        if self.shown_now || self.dirty { self.draw(); }
        self.dirty = false;
        // Laying out can start an animation (the desktop dots' widths): keep the frames coming for it.
        if !moving && self.desk_w.iter().any(|t| t.moving()) { moving = true; self.animating = true; }
        moving
    }

    /// The fast tick: the song's progress moves while the music card shows.
    pub fn progress_tick(&mut self) {
        if self.panel == Some(Panel::MusicE) && self.shown_now && self.seeking.is_none() && media::with(|m| m.playing) { self.kick(); }
    }

    /// The theme or the settings changed: measure the words again.
    pub fn restyle(&mut self) {
        self.texts.borrow_mut().clear();
        self.fit_key.clear();
        self.kick();
    }

    /// The equalizer's next step: only its own pixels are drawn again (WPF animates just the three bars), unless
    /// something else is moving anyway.
    pub fn eq_tick(&mut self) {
        if !self.eq_on || !self.shown_now { return; }
        let Some(r) = self.eq_px.get().filter(|_| !self.animating) else { self.draw(); return };
        if ui::panel::drawing() { return; }
        let Some(surf) = self.surf.take() else { return };
        let (mut hits, mut blur): (_, Vec<Glass>) = (Vec::new(), Vec::new());
        ui::panel::set_drawing(true);
        let r = surf.draw_part(&ui::gfx(), r, |c| c.offset(0.0, 0.0, self.scale, || self.paint(c, &mut hits, &mut blur)));
        ui::panel::set_drawing(false);
        self.surf = Some(surf);
        match r { Ok(true) => {} Ok(false) => self.draw(), Err(e) => self.lost(&e) }
    }

    fn draw(&mut self) {
        // Direct2D draws one composition surface at a time: while a panel draws, this frame comes a moment later.
        if ui::panel::drawing() { self.dirty = true; let h = self.hwnd; ui::later(move || { on(h, |b| b.kick()); }); return; }
        let g = ui::gfx();
        let mut hits = Vec::new();
        let mut blur: Vec<Glass> = Vec::new();
        let Some(mut surf) = self.surf.take() else { return };
        self.eq_px.set(None);
        self.extra_rgn.clear();
        let scale = self.scale;
        let show = ui::settings().blur && !self.hidden_full;
        let whole = self.animating || self.tray_drag.is_some();
        ui::panel::set_drawing(true);
        let r = surf.draw(&g, scale, |c| {
            c.offset(0.0, 0.0, scale, || self.paint(c, &mut hits, &mut blur));
            (std::mem::take(&mut blur), std::mem::take(&mut self.extra_rgn))
        }, show, whole);
        ui::panel::set_drawing(false);
        self.surf = Some(surf);
        self.hits = hits;
        if let Err(e) = r { self.lost(&e); }
    }

    /// Drawing failed: the graphics device is likely gone. Put it back and draw everything again.
    fn lost(&mut self, e: &windows::core::Error) {
        crate::log(&format!("top bar: draw failed: {e}"));
        self.dirty = true;
        ui::later(ui::panel::recover);
    }

    fn paint(&mut self, c: &Canvas, hits: &mut Vec<(Hit, [f32; 4])>, blur: &mut Vec<Glass>) {
        let t = ui::theme();
        let a = self.attach.value;
        let k = merged(a);
        let s = self.scale;
        let w = self.w;
        let wpx = self.px(w);
        let top = lerp(FLOAT_TOP, 0.0, a);
        let seg_h = lerp(FLOAT_H, BAR_H, a);
        let r = lerp(FLOAT_H / 2.0, 0.0, k);
        let odd = wpx & 1;
        let w_isl = if a > 0.99 { self.isl_top.max(self.isl_w.value) } else { self.isl_w.value };
        let iw_px = odd.max((((w_isl * s - odd as f32) / 2.0).round() as i32) * 2 + odd);
        let ix_px = (wpx - iw_px) / 2;
        let (ih_px, top_px, seg_h_px, bar_px) = (self.px(self.isl_h.value), self.px(top), self.px(seg_h), self.px(BAR_H));
        let (ix, iw, ih) = (self.d(ix_px), self.d(iw_px), self.d(ih_px));
        let bar_y = self.d(bar_px);

        // Maximizing with the island at rest, the pills don't flatten: they keep their round ends, their inner
        // ends run in under the island and their outer ends out past the screen's edges, all of it rising until
        // the round tops are off the screen too, and what's left is one plain full bar.
        let fuse = a > 0.001 && a <= 0.99 && self.isl_h.value <= seg_h + 0.5;
        let fuse_bg = mix(t.pill_bg, t.bar_bg, a);

        // Base bar
        if k > 0.001 && !fuse { c.fill_rect(0.0, 0.0, w, bar_y, t.bar_bg.alpha(k)); }
        // See-through words are drawn as WPF blends them over what's behind: the pills, or the bar once attached.
        c.ground(Some(if fuse { fuse_bg } else if k < 0.5 { t.pill_bg } else { t.bar_bg }));

        // Side pills: shrink-wrapped while floating, stretched to the island when attached.
        let room = ((w - self.isl_rest_w) / 2.0 - lerp(SIDE, 0.0, a) - 10.0).max(0.0);
        self.fit_left(room);
        let left = self.left_row(self.fit_level);
        let right = self.right_row();
        let lcw = row_width(&left, s) + 5.0 + 12.0;
        let rcw = row_width(&right, s) + 6.0 + 6.0;
        let (lw_float, rw_float) = (lcw + 2.0, rcw + 2.0);
        let l_left_px = self.px(lerp(SIDE, 0.0, a));
        let r_right_px = wpx - self.px(lerp(SIDE, 0.0, a));
        let lw_px = self.px(lerp(lw_float, lw_float.max(ix), a));
        let rw_px = self.px(lerp(rw_float, rw_float.max(w - (ix + iw)), a));
        let seg_bg = t.pill_bg.alpha(1.0 - k);
        let seg_line = t.edge.alpha(1.0 - k);
        for (x_px, w_px) in [(l_left_px, lw_px), (r_right_px - rw_px, rw_px)] {
            let (x, y, sw, sh) = (self.d(x_px), self.d(top_px), self.d(w_px), self.d(seg_h_px));
            if k < 0.999 && !fuse {
                c.fill_round(x, y, sw, sh, r, seg_bg);
                c.edge_round(x, y, sw, sh, r, seg_line);
            }
        }
        self.left_px = (l_left_px, lw_px);
        self.right_px = (r_right_px - rw_px, rw_px);

        // Island
        let e = ((ih - lerp(FLOAT_H, BAR_H, a)) / 30.0).clamp(0.0, 1.0);
        let r_float = lerp(FLOAT_H / 2.0, 22.0, e);
        let hang = (ih - bar_y).max(0.0);
        let fillet = (hang / 3.0).min(10.0);
        let r_hang = (hang - fillet).min(22.0).max(0.0);
        let r_top = (1.0 - k) * r_float;
        let r_bottom = (1.0 - k) * r_float + k * r_hang;
        let iy = self.d(top_px);
        // Several new notifications: the older ones peek out under the island.
        if self.panel == Some(Panel::NoteE) {
            let n = super::notes_isl::showing().len();
            let ground = if k < 0.5 { t.pill_bg } else { t.bar_bg };
            if n > 2 { c.fill_round2(ix + 30.0, iy + ih + 2.0, (iw - 60.0).max(0.0), 14.0, 0.0, 7.0, ground.alpha(0.55)); }
            if n > 1 { c.fill_round2(ix + 14.0, iy + ih - 6.0, (iw - 28.0).max(0.0), 14.0, 0.0, 7.0, ground.alpha(0.8)); }
            if n > 1 { self.extra_rgn.push([ix, iy + ih - 6.0, iw, 24.0]); }
        }
        if k < 0.999 && !fuse { c.fill_round2(ix, iy, iw, ih, r_top, r_bottom, t.pill_bg.alpha(1.0 - k)); }
        // Maximized and flowing out: sloping walls (see SLOPE_NARROW).
        // (How much narrower the bottom is, in the island's own width: its drawn width is rounded to whole pixels,
        // which mustn't leave a fully open island a hair short and sloping for good.)
        let narrower = (w_isl - self.isl_wb.value).max(0.0);
        let wb = (iw - narrower).max(0.0);
        let slope = a > 0.99 && hang > 0.0 && narrower > 0.5;
        let sw = ((wb - SLOPE_NARROW) / (iw - SLOPE_NARROW).max(1.0)).clamp(0.0, 1.0);
        let (f_slope, r_slope) = (lerp(26.0, 10.0, sw).max(6.0), 22.0_f32.min(wb / 2.0));
        let cx = ix + iw / 2.0;
        if slope {
            c.path_once(&slope_path(w, cx, iw / 2.0, wb / 2.0, bar_y, ih, f_slope, r_slope, 0.0, true), Some(t.bar_bg.alpha(k)), None);
        } else if k > 0.005 && hang > 0.0 {
            let rb = r_bottom.min(hang).min(iw / 2.0).max(0.0);
            let mut d = format!("M{ix} {bar_y}L{} {bar_y}L{} {}", ix + iw, ix + iw, ih - rb);
            if rb > 0.1 { d += &format!("A{rb} {rb} 0 0 1 {} {ih}", ix + iw - rb); }
            d += &format!("L{} {ih}", ix + rb);
            if rb > 0.1 { d += &format!("A{rb} {rb} 0 0 1 {ix} {}", ih - rb); }
            d += "Z";
            c.path_once(&d, Some(t.bar_bg.alpha(k)), None);
        }
        self.island_rect = [ix, iy, iw, ih];
        hits.push((Hit::Island, self.island_rect));

        // Fillets and the outline (full-bar mode)
        let f = if slope {
            let lt = self.scale.round().max(1.0) / self.scale;
            c.path_once(&slope_path(w, cx, iw / 2.0, wb / 2.0, bar_y, ih, f_slope, r_slope, lt / 2.0, false), None, Some((lt, t.edge.alpha(k))));
            0.0
        } else if fuse { 0.0 } else { self.outline(c, k, fillet, bar_y, ix, iw, ih, r_bottom) };

        // The island's edge, on top so its fill covers it edge to edge.
        if k <= 0.995 && !fuse { draw_edge2(c, ix, iy, iw, ih, r_top, r_bottom, t.edge.alpha(1.0 - k)); }

        let ss = smooth01(a / 0.97);
        let q = smooth01((a - 0.8) / 0.2);
        let (fy, fh) = (top - 30.0 * q, top + seg_h - (top - 30.0 * q));
        let tuck = (iw / 3.0).min(50.0);
        let fuse_parts = [
            (lerp(SIDE, -40.0, a), lerp(SIDE + lw_float, ix + tuck, ss)),
            (ix, ix + iw),
            (lerp(w - SIDE - rw_float, ix + iw - tuck, ss), lerp(w - SIDE, w + 40.0, a)),
        ];
        if fuse {
            let paths: Vec<String> = fuse_parts.iter().map(|&(x0, x1)| round_path(x0, fy, x1 - x0, fh, FLOAT_H / 2.0)).collect();
            c.fill_union(&paths, fuse_bg, Some(t.edge));
        }

        // The pills' contents: the left one from the left edge, the right one from the right edge.
        let border = self.px(1.0);
        let row_h = 24.0;
        let lc_y = self.d(top_px + (seg_h_px - self.px(row_h)) / 2);
        self.draw_row(c, &left, self.d(l_left_px + border) + 5.0, lc_y, row_h, hits);
        let rc_x = self.d(r_right_px - border - self.px(rcw));
        self.draw_row(c, &right, rc_x + 6.0, lc_y, row_h, hits);

        // The island's content, centred on the screen (not on the growing island), so it doesn't wobble.
        // What it showed before fades out in the first half of the change, so the island is never empty in between.
        let at = |p: Panel| {
            let compact = p.compact();
            let cw = if compact { self.compact_width(p) } else { match p { Panel::MusicE => 378.0, Panel::NoteE | Panel::NoteL => 438.0, _ => 338.0 } };
            let left_px = (wpx - self.px(cw)) / 2;
            let top_in = if compact { 0.max((self.px(lerp(FLOAT_H, BAR_H, a)) - self.px(20.0)) / 2) } else { border };
            (self.d(left_px), self.d(top_px + top_in))
        };
        let el = self.fade.0.elapsed().as_secs_f32() * 1000.0 / crate::dock::slowmo();
        let k_fade = if self.fade.1 > 0.0 { (el / self.fade.1).clamp(0.0, 1.0) } else { 1.0 };
        let clip = (ix, iy, iw, ih, r_top.max(r_bottom).max(0.0));
        // Flowing out, what's in it shows inside the sloping walls: the island's part of the bar and what hangs below.
        let slope_clip = slope.then(|| format!("M{ix} {iy}H{}V{bar_y}H{ix}Z{}", ix + iw, slope_path(w, cx, iw / 2.0, wb / 2.0, bar_y, ih, f_slope, r_slope, 0.0, true)));
        let layer = |op: f32, f: &mut dyn FnMut()| match &slope_clip { Some(d) => c.layer_path(d, op, f), None => c.layer(Some(clip), op, f) };
        if let (Some(p), true) = (self.fade_from, k_fade < 0.5) {
            let (cx, cy) = at(p);
            let k = 1.0 - k_fade * 2.0;
            layer(k * k, &mut || self.paint_panel(c, p, cx, cy, &mut Vec::new()));
        }
        if let Some(p) = self.panel {
            let (cx, cy) = at(p);
            let op = 1.0 - (1.0 - k_fade) * (1.0 - k_fade);
            layer(op, &mut || self.paint_panel(c, p, cx, cy, hits));
        }

        // The glass: the same shapes as what's drawn over it (surface.rs smooths its edges as theirs are).
        let lx = l_left_px as f32; let rx = (r_right_px - rw_px) as f32;
        let (r_px, rt_px, rb_px) = ((r * s).round_ties_even(), (r_top * s).round_ties_even(), (r_bottom * s).round_ties_even());
        let bp = |x: f32, y: f32, w: f32, h: f32, rt: f32, rb: f32, o: f32| Glass::Px(BlurPx { x, y, w, h, r_top: rt, r_bottom: rb, opacity: o, detail: false });
        if fuse {
            let fr = (FLOAT_H / 2.0 * s).round_ties_even();
            for &(x0, x1) in &fuse_parts {
                blur.push(bp((x0 * s).round(), (fy * s).round(), ((x1 - x0) * s).round(), (fh * s).round(), fr, fr, 1.0));
            }
            let _ = (rcw, lcw, lx, rx, r_px, rt_px, rb_px);
            return;
        }
        blur.push(bp(lx, top_px as f32, lw_px as f32, seg_h_px as f32, r_px, r_px, 1.0));
        blur.push(bp(rx, top_px as f32, rw_px as f32, seg_h_px as f32, r_px, r_px, 1.0));
        if slope {
            // The bar, and the island flowing out of it with its sloping walls and round bottom corners.
            blur.push(bp(0.0, 0.0, wpx as f32, bar_px as f32, 0.0, 0.0, k));
            blur.push(Glass::Path(slope_path(w, cx, iw / 2.0, wb / 2.0, bar_y, ih, f_slope, r_slope, 0.0, true), k));
            // (Where the sloping walls leave the bar: their corners' curves start up to `f_slope` further out.)
            blur.push(Glass::Joint { x0: (cx - iw / 2.0 - f_slope) * s, x1: (cx + iw / 2.0 + f_slope) * s, y: bar_px as f32, opacity: k });
            let _ = (rcw, lcw, rt_px, rb_px, f);
            return;
        }
        blur.push(bp(ix_px as f32, top_px as f32, iw_px as f32, ih_px as f32, rt_px, rb_px, 1.0));
        if k > 0.005 {
            blur.push(bp(0.0, 0.0, wpx as f32, bar_px as f32, 0.0, 0.0, k));
            let fo = if f > 0.1 && ih > bar_y { f * s } else { 0.0 };
            blur.push(Glass::Joint { x0: ix_px as f32 - fo, x1: (ix_px + iw_px) as f32 + fo, y: bar_px as f32, opacity: k });
            // The small inward curves where the island leaves the bar (as `outline` fills them).
            if f > 0.1 && ih > bar_y {
                let (l, r) = (ix, ix + iw);
                blur.push(Glass::Path(format!("M{} {bar_y}A{f} {f} 0 0 1 {l} {}L{l} {bar_y}Z M{} {bar_y}A{f} {f} 0 0 0 {r} {}L{r} {bar_y}Z",
                    l - f, bar_y + f, r + f, bar_y + f), k));
            }
        }
        let _ = (rcw, lcw);
    }

    /// Full-bar mode: one line along the bottom of the bar that curves down around the open island, and the
    /// small inward curves where the island flows out of the bar (UpdateOutline).
    #[allow(clippy::too_many_arguments)]
    fn outline(&self, c: &Canvas, a: f32, f: f32, bar_y: f32, ix: f32, iw: f32, ih: f32, r_bottom: f32) -> f32 {
        if a < 0.01 { return 0.0; }
        let t = ui::theme();
        let lt = self.scale.round().max(1.0) / self.scale;
        let y = bar_y - lt / 2.0;
        let hang = (ih - bar_y).max(0.0);
        let rb = r_bottom.min(hang - f).max(0.0);
        if f > 0.1 {
            let (l, r) = (ix, ix + iw);
            let d = format!("M{} {bar_y}A{f} {f} 0 0 1 {l} {}L{l} {bar_y}Z M{} {bar_y}A{f} {f} 0 0 0 {r} {}L{r} {bar_y}Z",
                l - f, bar_y + f, r + f, bar_y + f);
            c.path_once(&d, Some(t.bar_bg.alpha(a)), None);
        }
        let (l, r, b) = (ix + lt / 2.0, ix + iw - lt / 2.0, ih - lt / 2.0);
        let mut d = format!("M0 {y}");
        if hang < 0.5 { d += &format!("L{} {y}", self.w); } else {
            d += &format!("L{} {y}", l - f);
            if f > 0.1 { d += &format!("A{f} {f} 0 0 1 {l} {}", y + f); }
            d += &format!("L{l} {}", b - rb);
            if rb > 0.1 { d += &format!("A{rb} {rb} 0 0 0 {} {b}", l + rb); }
            d += &format!("L{} {b}", r - rb);
            if rb > 0.1 { d += &format!("A{rb} {rb} 0 0 0 {r} {}", b - rb); }
            d += &format!("L{r} {}", y + f);
            if f > 0.1 { d += &format!("A{f} {f} 0 0 1 {} {y}", r + f); }
            d += &format!("L{} {y}", self.w);
        }
        c.path_once(&d, None, Some((lt, t.edge.alpha(a))));
        f
    }

    // ───────────────────────── the left side ─────────────────────────

    fn app_name_title(&self) -> (String, String) {
        match win::foreground() { None => ("Desktop".into(), String::new()), Some(f) => (win::display_name(&f), f.title.clone()) }
    }

    /// The front app's windows on this desktop as tabs, when it has more than one (in the order first seen).
    fn tabs(&mut self) -> Vec<win::AppWindow> {
        let s = ui::settings();
        let Some(fg) = win::foreground() else { return Vec::new() };
        if !s.window_tabs || self.explorer.as_ref().map(|e| e.1.is_some()).unwrap_or(false) { return Vec::new(); }
        let all = win::windows();
        let mut wins: Vec<win::AppWindow> = all.iter().filter(|w| w.key == fg.key).cloned().collect();
        for w in &wins { let h = w.hwnd.0 as isize; if !self.tab_order.contains(&h) { self.tab_order.push(h); } }
        if self.tab_order.len() > 64 { self.tab_order.retain(|h| all.iter().any(|w| w.hwnd.0 as isize == *h)); }
        wins.sort_by_key(|w| self.tab_order.iter().position(|h| *h == w.hwnd.0 as isize));
        if wins.len() < 2 { Vec::new() } else { wins }
    }

    fn explorer_words(&self) -> Vec<String> {
        let copied = self.copied_at.map(|t| t.elapsed().as_millis() < 1200).unwrap_or(false);
        vec!["New folder".into(), if copied { "Copied".into() } else { "Copy path".into() }, "Terminal here".into(), crate::search::explorer::hidden_label().into()]
    }

    /// The left pill's row at squeeze `level` (Squeeze in TopBarExtras.cs).
    fn left_row(&mut self, level: usize) -> Vec<El> {
        let t = ui::theme();
        let s = ui::settings();
        let mut v = Vec::new();
        v.push(El::Button { hit: Hit::Start, w: 26.0, h: 24.0, draw: Draw::Dots });
        let (desks, cur) = shared::desktops();
        if self.desk_w.len() != desks.len() { self.desk_w = (0..desks.len()).map(|_| Tween::new(7.0)).collect(); self.desk_current = usize::MAX; }
        if self.desk_current != cur {
            for (i, tw) in self.desk_w.iter_mut().enumerate() {
                let to = if i == cur { 18.0 } else { 7.0 };
                if self.desk_current == usize::MAX { tw.set(to); } else if (tw.target - to).abs() > 0.1 { tw.to(to, 220, Ease::CubicOut); }
            }
            self.desk_current = cur;
        }
        for (i, tw) in self.desk_w.iter().enumerate() {
            let dw = tw.value();
            v.push(El::Button { hit: Hit::Desk(i), w: (dw + 8.0).max(22.0), h: 22.0, draw: Draw::Desk(dw, if i == cur { t.accent } else { t.dim }) });
        }
        v.push(El::Gap(6.0)); v.push(El::Sep); v.push(El::Gap(8.0));
        let (name, title) = self.app_name_title();
        if let Some(icon) = &self.app_icon { v.push(El::Img { icon: icon.clone() }); v.push(El::Gap(7.0)); }
        v.push(El::Text { t: self.text(&name, 13.0, Weight::Semibold, Family::Text, false, Some(if level <= 3 { 220.0 } else { 120.0 })), color: t.fg, hit: Some(Hit::App) });
        let tabs = self.tabs();
        let explorer_on = self.explorer.as_ref().map(|e| e.1.is_some()).unwrap_or(false);
        if s.show_window_title && !title.is_empty() && tabs.is_empty() && !explorer_on {
            let max = match level { 0 => 340.0, 1 => 200.0, 2 => 120.0, _ => 70.0 };
            v.push(El::Gap(7.0));
            v.push(El::Text { t: self.t13("›", Weight::Normal), color: t.sub, hit: None });
            v.push(El::Gap(7.0));
            v.push(El::Text { t: self.text(&title, 13.0, Weight::Normal, Family::Text, false, Some(max)), color: t.sub, hit: None });
        }
        let fold = level.saturating_sub(3);
        if explorer_on {
            let folder = self.explorer.as_ref().and_then(|e| e.1.clone()).unwrap_or_default();
            let words = self.explorer_words();
            let last = 3 + words.len().max(1) + 1;
            if level < last {
                let max = match level { 0 | 1 => 260.0, 2 => 160.0, _ => 110.0 };
                v.push(El::Gap(8.0));
                v.push(El::Text { t: self.text(&crate::search::explorer::crumb(&folder), 13.0, Weight::Normal, Family::Text, false, Some(max)), color: t.sub, hit: None });
                v.push(El::Gap(8.0));
            }
            let shown = words.len().saturating_sub(fold);
            let fgc = t.fg.alpha(0.78);
            for (i, wd) in words.iter().enumerate().take(shown) {
                if i > 0 { v.push(El::Gap(12.0)); }
                v.push(El::Gap(3.0));
                v.push(El::Text { t: self.text(wd, 12.5, Weight::Normal, Family::Text, false, None), color: fgc, hit: Some(Hit::Word(i)) });
                v.push(El::Gap(3.0));
            }
            if shown < words.len() {
                if shown > 0 { v.push(El::Gap(12.0)); }
                v.push(El::Gap(3.0));
                v.push(El::Text { t: self.text("•••", 12.5, Weight::Normal, Family::Text, false, None), color: fgc, hit: Some(Hit::More) });
                v.push(El::Gap(3.0));
            }
        }
        if !tabs.is_empty() {
            let fg_h = win::foreground().map(|f| f.hwnd);
            let n = tabs.len().min(8);
            let shown = n.saturating_sub(fold).max(1);
            let max = match level { 0 | 1 => 150.0, 2 => 110.0, _ => 80.0 };
            for (i, w) in tabs.iter().take(shown).enumerate() {
                let active = Some(w.hwnd) == fg_h;
                let label = if w.title.is_empty() { win::display_name(w) } else { w.title.clone() };
                let tt = self.text(&label, 12.0, if active { Weight::Semibold } else { Weight::Normal }, Family::Text, false, Some(max));
                let tw = self.cw(tt.width) + 18.0;
                v.push(El::Gap(2.0));
                v.push(El::Tab { hit: Hit::Tab(i), t: tt, active, w: tw });
            }
            if shown < n {
                v.push(El::Gap(6.0 + 3.0));
                v.push(El::Text { t: self.text(&format!("+{}", n - shown), 12.5, Weight::Normal, Family::Text, false, None), color: t.sub, hit: Some(Hit::MoreTabs) });
                v.push(El::Gap(3.0));
            }
        }
        v
    }

    /// Give way a step at a time until the left side fits `room` (FitLeft), worked out again only when it changes.
    fn fit_left(&mut self, room: f32) {
        let bucket = (room / 8.0).max(0.0) as i32;
        let (name, title) = self.app_name_title();
        let key = format!("{bucket}|{name}|{title}|{:?}|{}|{}|{}", self.explorer.as_ref().map(|e| e.1.clone()), self.tab_order.len(),
            win::foreground().map(|f| f.hwnd.0 as isize).unwrap_or(0), self.desk_w.len());
        if key == self.fit_key && !self.desk_w.iter().any(|t| t.moving()) { return; }
        self.fit_key = key;
        let room = bucket as f32 * 8.0;
        let tabs = self.tabs().len().min(8);
        let words = if self.explorer.as_ref().map(|e| e.1.is_some()).unwrap_or(false) { 4 } else { 0 };
        let last = 3 + words.max(tabs.saturating_sub(1)) + 1;
        let mut level = 0;
        loop {
            let wd = row_width(&self.left_row(level), self.scale) + 5.0 + 12.0;
            if level >= last || wd <= room { break; }
            level += 1;
        }
        self.fit_level = level;
    }

    // ───────────────────────── the right side ─────────────────────────

    fn right_row(&mut self) -> Vec<El> {
        let t = ui::theme();
        let s = ui::settings();
        let mut v = Vec::new();
        if s.tray {
            v.push(El::Button { hit: Hit::TrayChevron, w: 26.0, h: 24.0, draw: Draw::Chevron(self.tray_turn.value()) });
            let mut icons: Vec<_> = crate::tray::icons().into_iter().filter(|i| i.pinned).collect();
            if let Some(d) = self.tray_drag.as_ref().filter(|d| d.active && d.from < icons.len()) {
                let held = icons.remove(d.from);
                icons.insert(d.index.min(icons.len()), held);
            }
            for (i, icon) in icons.iter().enumerate() { v.push(El::Button { hit: Hit::Tray(i), w: 24.0, h: 24.0, draw: Draw::Tray(icon.icon.clone()) }); }
            if !icons.is_empty() { v.push(El::Gap(5.0)); v.push(El::Sep); v.push(El::Gap(5.0)); }
        }
        // Extras: the system monitor's pills, the weather, Control Center.
        if let Some(sample) = super::sysmon() {
            let l = crate::cc::sysmon::pills_layout(&ui::gfx(), self.scale, &sample);
            v.push(El::SysMon { w: l.w, h: l.h });
            v.push(El::Gap(6.0));
        }
        if s.weather {
            let ww = super::weather::pill_width(&ui::gfx(), self.scale);
            if ww > 0.0 { v.push(El::Weather { w: ww }); v.push(El::Gap(super::weather::PILL_MARGIN_RIGHT)); }
        }
        if s.control_center { v.push(El::Button { hit: Hit::Cc, w: 28.0, h: 24.0, draw: Draw::Line(crate::theme::SLIDERS, 16.0, 1.9, t.fg) }); }
        let bell = if s.notifications { Draw::Bell(super::notes::waiting(), super::notes::bump()) } else { Draw::Line(ic::BELL, 16.0, 1.6, t.fg) };
        v.push(El::Button { hit: Hit::Bell, w: 28.0, h: 24.0, draw: bell });
        let net = crate::sys::net().kind;
        let nd = match net { crate::sys::Net::Wifi => Draw::Wifi, crate::sys::Net::Wired => Draw::Line(ic::ETHERNET, 16.0, 1.6, t.fg), crate::sys::Net::Offline => Draw::Line(ic::OFFLINE, 16.0, 1.8, t.sub) };
        v.push(El::Button { hit: Hit::Net, w: 28.0, h: 24.0, draw: nd });
        v.push(El::Button { hit: Hit::Vol, w: 28.0, h: 24.0, draw: Draw::Line(shared::volume_icon(), 16.0, 1.7, t.fg) });
        if let Some(b) = crate::sys::battery() {
            let bt = self.text(&format!("{}%", b.percent), 12.0, Weight::Normal, Family::Text, false, None);
            let tw = self.cw(bt.width);
            v.push(El::Button { hit: Hit::Bat, w: (25.0 + 5.0 + tw + 12.0).max(24.0), h: 24.0, draw: Draw::Battery(b.percent as i32, b.charging, bt, tw) });
        }
        v.push(El::Button { hit: Hit::Search, w: 27.0, h: 24.0, draw: Draw::Line(ic::SEARCH, 15.0, 1.9, t.fg) });
        v
    }

    fn draw_row(&self, c: &Canvas, row: &[El], x0: f32, y: f32, h: f32, hits: &mut Vec<(Hit, [f32; 4])>) {
        let t = ui::theme();
        let s = self.scale;
        let snap = |v: f32| (v * s).round() / s;
        let vc = |eh: f32| snap(y + ((h - eh) / 2.0 * s).ceil() / s);
        let mut x = x0;
        let mut app_start = None;
        let mut held: Option<(f32, f32, f32, f32, Draw, f32)> = None;
        for el in row {
            match el {
                El::Gap(g) => x += g,
                El::Sep => { c.fill_rect(x, vc(16.0), 1.0, 16.0, t.line); x += 1.0; }
                El::Img { icon } => {
                    if app_start.is_none() { app_start = Some(x); }
                    c.bitmap_hq(icon, x, vc(16.0), 16.0, 16.0);
                    x += 16.0;
                }
                El::Text { t: tx, color, hit } => {
                    let tw = self.cw(tx.width);
                    let ty = (y + (h - tx.height) / 2.0).ceil_px(s);
                    let hovered = hit.is_some() && self.hover == *hit && !matches!(hit, Some(Hit::App));
                    let col = if hovered && matches!(hit, Some(Hit::Word(_)) | Some(Hit::More)) { t.fg } else if hovered { t.fg } else { *color };
                    c.text(tx, x, ty, col);
                    match hit {
                        Some(Hit::App) => { let x0 = app_start.unwrap_or(x); hits.push((Hit::App, [x0, y, x + tw - x0, h])); }
                        Some(hh) => hits.push((*hh, [x - 3.0, ty - 4.0, tw + 6.0, tx.height + 8.0])),
                        None => {}
                    }
                    x += tw;
                }
                El::Tab { hit, t: tx, active, w } => {
                    let ty = vc(22.0);
                    let bg = if *active { Some(t.fg.alpha(0.16)) } else if self.hover == Some(*hit) { Some(t.fg.alpha(0.10)) } else { None };
                    if let Some(bg) = bg { c.fill_round(x, ty, *w, 22.0, 8.0, bg); }
                    c.text(tx, x + 9.0, (ty + (22.0 - tx.height) / 2.0).ceil_px(s), if *active { t.fg } else { t.sub });
                    hits.push((*hit, [x, ty, *w, 22.0]));
                    x += w;
                }
                El::SysMon { w, h: ph } => {
                    let py = vc(*ph);
                    if let Some(sample) = super::sysmon() {
                        let hover = match self.hover { Some(Hit::SysMon(i)) => Some(i), _ => None };
                        let history = crate::sys::monitor::cpu_history();
                        crate::cc::sysmon::draw_pills(c, x, py, s, &sample, &history, t.fg, hover);
                        let l = crate::cc::sysmon::pills_layout(&ui::gfx(), s, &sample);
                        for (i, (px, pw)) in l.pills.iter().enumerate() { hits.push((Hit::SysMon(i), [x + px, py, *pw, *ph])); }
                    }
                    x += w;
                }
                El::Weather { w } => {
                    let wy = vc(super::weather::pill_height());
                    super::weather::draw_pill(c, &ui::gfx(), s, x, wy, self.hover == Some(Hit::Weather));
                    hits.push((Hit::Weather, [x, wy, *w, super::weather::pill_height()]));
                    x += w;
                }
                El::Button { hit, w, h: bh, draw } => {
                    let by = vc(*bh);
                    if let Some(d) = self.tray_drag.as_ref().filter(|d| d.active && *hit == Hit::Tray(d.index)) {
                        // The held icon follows the pointer along the bar, lifted, and dips a little when pulled down.
                        let hx = d.at.0 - d.grab;
                        let hy = by + (d.at.1 - d.press.1).clamp(-3.0, 8.0);
                        held = Some((hx, hy, *w, *bh, draw.clone(), if d.drop_out { 0.35 } else { 0.95 }));
                        hits.push((*hit, [x, by, *w, *bh]));
                        x += w;
                        continue;
                    }
                    if self.hover == Some(*hit) { c.fill_round(x, by, *w, *bh, bh / 2.0, t.fg.alpha(0.13)); }
                    self.draw_content(c, draw, x, by, *w, *bh);
                    hits.push((*hit, [x, by, *w, *bh]));
                    x += w;
                }
            }
        }
        if let Some((hx, hy, w, bh, draw, opacity)) = held {
            c.layer(None, opacity, || {
                c.fill_round(hx, hy, w, bh, bh / 2.0, t.fg.alpha(0.13));
                if let Draw::Tray(Some(i)) = &draw {
                    let sz = 16.0 * 1.18;
                    c.bitmap_hq(i, hx + (w - sz) / 2.0, hy + (bh - sz) / 2.0, sz, sz);
                }
            });
        }
    }

    fn draw_content(&self, c: &Canvas, d: &Draw, x: f32, y: f32, w: f32, h: f32) {
        let t = ui::theme();
        let s = self.scale;
        let snap = |v: f32| (v * s).round() / s;
        let cen = |size: f32| (snap(x + (w - size) / 2.0), snap(y + (h - size) / 2.0));
        match d {
            Draw::Dots => {
                let (ix, iy) = cen(14.0);
                let (rr, pts) = ic::start_dots(14.0);
                let dd = snap(rr as f32 * 2.0);
                for (dx, dy) in pts {
                    let (ex, ey) = (ix + snap(dx as f32 - rr as f32), iy + snap(dy as f32 - rr as f32));
                    c.fill_ellipse(ex + dd / 2.0, ey + dd / 2.0, dd / 2.0, dd / 2.0, t.fg);
                }
            }
            Draw::Desk(dw, col) => { let dx = snap(x + (w - dw) / 2.0); c.fill_round(dx, snap(y + (h - 7.0) / 2.0), *dw, 7.0, 3.5, *col); }
            Draw::Line(p, size, th, col) => { let (ix, iy) = cen(*size); c.line_icon(p, ix, iy, *size, *th, *col); }
            Draw::Wifi => {
                let (ix, iy) = cen(16.0);
                c.line_icon(ic::WIFI, ix, iy, 16.0, 1.8, t.fg);
                c.fill_icon(ic::WIFI_DOT, ix, iy, 16.0, t.fg);
            }
            Draw::Chevron(angle) => {
                let (ix, iy) = cen(14.0);
                let k = 14.0 / 24.0;
                let (sn, cs) = (angle.to_radians().sin(), angle.to_radians().cos());
                let (cx, cy) = (ix + 7.0, iy + 7.0);
                // Scale to 14, rotate about the icon's centre.
                let m = [k * cs, k * sn, -k * sn, k * cs, cx - 7.0 * cs + 7.0 * sn, cy - 7.0 * sn - 7.0 * cs];
                c.stroke_path_t(crate::theme::CHEVRON_UP, m, 2.0 / k, t.fg);
            }
            Draw::Tray(icon) => { if let Some(i) = icon { let (ix, iy) = cen(16.0); c.bitmap_hq(i, ix, iy, 16.0, 16.0); } }
            Draw::Bell(count, bump) => {
                let (ix, iy) = cen(16.0);
                let k = bump.map(|b| 1.0 + 0.25 * (b * std::f32::consts::PI).sin()).unwrap_or(1.0);
                let (cx, cy) = (ix + 8.0, iy + 8.0);
                c.offset(cx - cx * k, cy - cy * k, k, || {
                    c.line_icon(ic::BELL, ix, iy, 16.0, 1.6, t.fg);
                    if *count > 0 {
                        let nt = self.text(&if *count > 99 { "99+".to_string() } else { count.to_string() }, 9.0, Weight::Bold, Family::Text, false, None);
                        let bw = (self.cw(nt.width) + 8.0).max(14.0);
                        let (bx, by) = (snap(x + w - 3.0 - bw), snap(y + 1.0));
                        c.fill_round(bx, by, bw, 14.0, 7.0, t.accent);
                        c.text(&nt, snap(bx + (bw - nt.width) / 2.0), snap(by + (14.0 - nt.height) / 2.0), Rgba(255, 255, 255, 255));
                    }
                });
            }
            Draw::Battery(pct, charging, tx, tw) => {
                let total = 25.0 + 5.0 + tw;
                let bx = snap(x + (w - total) / 2.0);
                let by = snap(y + (h - 13.0) / 2.0);
                crate::cc::battery::draw_battery(c, bx, by, (*pct).clamp(0, 100) as u8, *charging, t.fg, t.accent);
                c.text(tx, bx + 30.0, (y + (h - tx.height) / 2.0).ceil_px(s), t.fg);
            }
        }
    }

    // ───────────────────────── the island's panels ─────────────────────────

    fn compact_width(&self, p: Panel) -> f32 {
        let sh = shared::get();
        match p {
            Panel::IdleC => self.cw(self.t13(&sh.time, Weight::Bold).width) + 8.0 + self.cw(self.t13(&sh.date, Weight::Normal).width),
            Panel::MusicC => 18.0 + 12.0 + self.cw(self.t13(&sh.time, Weight::Bold).width) + 12.0 + 13.0,
            Panel::VolC => 16.0 + 10.0 + 150.0 + 10.0 + 26.0,
            Panel::PrintC => 16.0 + 8.0 + self.cw(self.text(&print_line(), 13.0, Weight::Semibold, Family::Text, true, None).width),
            _ => 0.0,
        }
    }

    fn paint_panel(&self, c: &Canvas, p: Panel, x: f32, y: f32, hits: &mut Vec<(Hit, [f32; 4])>) {
        let t = ui::theme();
        let s = self.scale;
        let snap = |v: f32| (v * s).round() / s;
        let sh = shared::get();
        let mid = |eh: f32| snap(y + (20.0 - eh) / 2.0);
        let text_mid = |tx: &Text| (y + (20.0 - tx.height) / 2.0).ceil_px(s);
        match p {
            Panel::IdleC => {
                let tt = self.t13(&sh.time, Weight::Bold);
                let dt = self.t13(&sh.date, Weight::Normal);
                c.text(&tt, x, text_mid(&tt), t.fg);
                c.text(&dt, x + self.cw(tt.width) + 8.0, text_mid(&dt), t.sub);
            }
            Panel::MusicC => {
                self.cover(c, x, mid(18.0), 18.0, 5.0);
                let tt = self.t13(&sh.time, Weight::Bold);
                let tx = x + 18.0 + 12.0;
                c.text(&tt, tx, text_mid(&tt), t.fg);
                self.equalizer(c, tx + self.cw(tt.width) + 12.0, mid(12.0), 12.0);
            }
            Panel::VolC => {
                let (icon, frac, num) = shared::level_display();
                c.line_icon(icon, x, mid(16.0), 16.0, 1.7, t.fg);
                let tx = x + 26.0;
                let ty = mid(6.0);
                c.fill_round(tx, ty, 150.0, 6.0, 3.0, t.fg.alpha(0.2));
                if frac > 0.0 { c.fill_round(tx, ty, 150.0 * frac, 6.0, 3.0, t.fg); }
                let nt = self.t13(&num, Weight::Bold);
                c.text(&nt, tx + 160.0 + 26.0 - self.cw(nt.width), text_mid(&nt), t.fg);
            }
            Panel::PrintC => {
                let st = printer::status().unwrap_or_default();
                let col = print_color(&st);
                let (rx, ry) = (x, mid(16.0));
                c.stroke_ellipse(rx + 8.0, ry + 8.0, 6.5, 6.5, 3.0, t.fg.alpha(0.25));
                arc(c, rx + 8.0, ry + 8.0, 6.5, if st.finished { 1.0 } else { (st.percent / 100.0).clamp(0.0, 1.0) as f32 }, col);
                let tt = self.text(&print_line(), 13.0, Weight::Semibold, Family::Text, true, None);
                c.text(&tt, x + 24.0, text_mid(&tt), t.fg);
            }
            Panel::IdleE => {
                let (ix, iy) = (x + 18.0, y + 14.0);
                let big = self.text(&sh.time, 32.0, Weight::Bold, Family::Display, false, None);
                c.text(&big, ix, iy, t.fg);
                let ld = self.t13(&sh.long_date, Weight::Normal);
                c.text(&ld, ix, iy + snap(big.height) + 4.0, t.sub);
                let i1 = self.t13(&sh.info1, Weight::Semibold);
                let i2 = self.t13(&sh.info2, Weight::Normal);
                let colh = snap(i1.height) + 6.0 + snap(i2.height);
                let right = x + 338.0 - 18.0;
                let cy = snap(iy + (94.0 - 28.0 - colh) / 2.0);
                c.text(&i1, right - self.cw(i1.width), cy, t.fg);
                c.text(&i2, right - self.cw(i2.width), cy + snap(i1.height) + 6.0, t.sub);
            }
            Panel::MusicE => self.paint_music(c, x, y, hits),
            Panel::PrintE => self.paint_print(c, x, y, hits),
            Panel::NoteE => self.paint_note(c, x, y),
            Panel::NoteL => self.paint_note_list(c, x, y, hits),
        }
    }

    /// The newest notification, grown out of the clock (with a count when more came).
    fn paint_note(&self, c: &Canvas, x: f32, y: f32) {
        let t = ui::theme();
        let s = self.scale;
        let snap = |v: f32| (v * s).round() / s;
        let ids = super::notes_isl::showing();
        let Some(n) = ids.first().and_then(|id| super::notes::get(*id)) else { return };
        let several = ids.len() > 1;
        super::notes::look::app_icon(c, &n.app, &n.aumid, x + 14.0, y + 12.0, 36.0, 9.0);
        let tx = x + 62.0;
        let right = x + 438.0 - 14.0;
        let meta = format!("{} · {}", n.app, super::notes::age(n.at));
        let mut room = right - tx;
        let ty = y + 11.0;
        if several {
            let pt = self.text(&format!("+{}", ids.len() - 1), 11.0, Weight::Bold, Family::Text, false, None);
            let pw = self.cw(pt.width) + 16.0;
            room -= pw + 8.0;
            let tt = self.text(&n.title, 13.5, Weight::Semibold, Family::Text, false, Some(room));
            c.text(&tt, tx, snap(ty), t.fg);
            let px = tx + self.cw(tt.width) + 8.0;
            let ph = (pt.height + 2.0).max(18.0);
            let py = snap(ty + (tt.height - ph) / 2.0);
            c.fill_round(px, py, pw, ph, ph / 2.0, t.accent);
            c.text(&pt, px + 8.0, snap(py + (ph - pt.height) / 2.0), Rgba(255, 255, 255, 255));
            let mut ly = ty + tt.height + 2.0;
            if !n.body.is_empty() {
                let bt = self.text(&n.body.replace('\n', " "), 12.5, Weight::Normal, Family::Text, false, Some(right - tx));
                c.text(&bt, tx, snap(ly), t.sub);
                ly += bt.height + 2.0;
            }
            let mt = self.text(&format!("{meta} · click to see all"), 11.0, Weight::Normal, Family::Text, false, Some(right - tx));
            c.text(&mt, tx, snap(ly), t.accent);
        } else {
            let mt = self.text(&meta, 11.0, Weight::Normal, Family::Text, false, Some(140.0));
            room -= self.cw(mt.width) + 8.0;
            let tt = self.text(&n.title, 13.5, Weight::Semibold, Family::Text, false, Some(room));
            c.text(&tt, tx, snap(ty), t.fg);
            c.text(&mt, right - self.cw(mt.width), snap(ty + (tt.height - mt.height) / 2.0), t.sub);
            if !n.body.is_empty() {
                let st = TextStyle { size: 12.5, classic: true, ppd: s, max_w: Some(right - tx), wrap: true, ellipsis: true, ..Default::default() };
                let bt = ui::gfx().text_with(&n.body, &st);
                let by = snap(ty + tt.height + 2.0);
                let lh = self.text("Ag", 12.5, Weight::Normal, Family::Text, false, None).height;
                c.clip(tx, by, right - tx, (lh * 2.0 + 1.0).min(bt.height), || c.text(&bt, tx, by, t.sub));
            }
        }
    }

    /// The island's list of new notifications.
    fn paint_note_list(&self, c: &Canvas, x: f32, y: f32, hits: &mut Vec<(Hit, [f32; 4])>) {
        let t = ui::theme();
        let s = self.scale;
        let snap = |v: f32| (v * s).round() / s;
        let ids = super::notes_isl::showing();
        let shown = ids.len().min(NOTE_ROWS);
        let head = self.text(&format!("{} new notifications", ids.len()), 13.0, Weight::Bold, Family::Text, false, None);
        c.text(&head, x + 16.0, snap(y + 10.0 + (24.0 - head.height) / 2.0), t.fg);
        let ct = self.text("Clear", 12.0, Weight::Normal, Family::Text, false, None);
        let cw = self.cw(ct.width) + 20.0;
        let cr = [x + 438.0 - 10.0 - cw, y + 10.0, cw, 24.0];
        c.fill_round(cr[0], cr[1], cr[2], cr[3], 8.0, t.fg.alpha(if self.hover == Some(Hit::NoteClear) { 0.14 } else { 0.08 }));
        c.text(&ct, cr[0] + 10.0, snap(cr[1] + (24.0 - ct.height) / 2.0), t.fg);
        hits.push((Hit::NoteClear, cr));
        for (i, id) in ids.iter().take(shown).enumerate() {
            let Some(n) = super::notes::get(*id) else { continue };
            let r = [x + 10.0, y + 44.0 + i as f32 * 56.0, 418.0, 50.0];
            c.fill_round(r[0], r[1], r[2], r[3], 12.0, t.fg.alpha(if self.hover == Some(Hit::NoteRow(i)) { 0.11 } else { 0.06 }));
            hits.push((Hit::NoteRow(i), r));
            super::notes::look::app_icon(c, &n.app, &n.aumid, r[0] + 10.0, r[1] + 10.0, 30.0, 8.0);
            let tx = r[0] + 50.0;
            let right = r[0] + r[2] - 10.0;
            let at = self.text(&n.app, 11.0, Weight::Normal, Family::Text, false, Some(120.0));
            let tt = self.text(&n.title, 13.0, Weight::Semibold, Family::Text, false, Some(right - tx - self.cw(at.width) - 8.0));
            let ty = r[1] + 7.0;
            c.text(&tt, tx, snap(ty), t.fg);
            c.text(&at, right - self.cw(at.width), snap(ty + (tt.height - at.height) / 2.0), t.sub);
            if !n.body.is_empty() {
                let bt = self.text(&n.body.replace('\n', " "), 12.0, Weight::Normal, Family::Text, false, Some(right - tx));
                c.text(&bt, tx, snap(ty + tt.height + 1.0), t.sub);
            }
        }
        if ids.len() > shown {
            let mt = self.text(&format!("{} more in the notifications panel", ids.len() - shown), 11.5, Weight::Normal, Family::Text, false, None);
            let my = y + 44.0 + shown as f32 * 56.0;
            c.text(&mt, x + 16.0, snap(my + 1.0), t.accent);
            hits.push((Hit::NoteMore, [x + 10.0, my - 2.0, self.cw(mt.width) + 12.0, mt.height + 4.0]));
        }
    }

    fn cover(&self, c: &Canvas, x: f32, y: f32, size: f32, r: f32) {
        match media::with(|m| if m.title.is_empty() { self.last_song.2.clone() } else { m.cover.clone() }) {
            None => c.fill_round(x, y, size, size, r, PLACEHOLDER),
            Some(icon) => {
                // UniformToFill: cover the square, cropping the longer side.
                let (iw, ih) = icon_size(&icon);
                let k = (size / iw).max(size / ih);
                let (dw, dh) = (iw * k, ih * k);
                c.layer(Some((x, y, size, size, r)), 1.0, || c.bitmap_hq(&icon, x + (size - dw) / 2.0, y + (size - dh) / 2.0, dw, dh));
            }
        }
    }

    /// Three little bars bouncing (Ui.Equalizer): 3 wide, 2 apart, scaled from the bottom, at 24 frames a second.
    fn equalizer(&self, c: &Canvas, x: f32, y: f32, h: f32) {
        let el = if self.eq_on { self.eq_start.elapsed().as_secs_f32() } else { 0.0 };
        for (i, d) in [0.45f32, 0.6, 0.38].iter().enumerate() {
            let tt = el - i as f32 * 0.12;
            let k = if !self.eq_on || tt < 0.0 { 0.4 } else {
                let ph = tt % (2.0 * d);
                let p = if ph < *d { ph / d } else { 2.0 - ph / d };
                0.25 + 0.75 * (p * std::f32::consts::FRAC_PI_2).sin()
            };
            let bh = h * k;
            c.fill_round(x + i as f32 * 5.0, y + h - bh, 3.0, bh, 1.5f32.min(bh / 2.0), PINK);
        }
        self.eq_px.set(Some(c.device_rect(x - 1.0, y - 1.0, 15.0, h + 2.0)));
    }

    fn paint_music(&self, c: &Canvas, x: f32, y: f32, hits: &mut Vec<(Hit, [f32; 4])>) {
        let t = ui::theme();
        let s = self.scale;
        let snap = |v: f32| (v * s).round() / s;
        let (title, artist, playing, dur) = media::with(|m| {
            let (title, artist) = if m.title.is_empty() { (self.last_song.0.clone(), self.last_song.1.clone()) } else { (m.title.clone(), m.artist.clone()) };
            (title, artist, m.playing, m.duration)
        });
        let known = dur > Duration::ZERO;
        let cx = x + 14.0;
        let cw = 378.0 - 28.0;
        let tt = self.text(&times_label(Duration::ZERO), 10.5, Weight::Normal, Family::Text, true, None);
        let times_h = if known { 1.0 + snap(tt.height) + 2.0 } else { 0.0 };
        let col_h = 52.0 + 6.0 + 16.0 + times_h + 30.0 - 6.0;
        let cy = snap(y + (138.0 - col_h) / 2.0);
        // Top: cover, names, equaliser
        self.cover(c, cx, cy, 52.0, 12.0);
        if playing { self.equalizer(c, cx + cw - 13.0, snap(cy + (52.0 - 14.0) / 2.0), 14.0); }
        let nw = cw - 52.0 - 13.0 - 24.0;
        let nt = self.text(&title, 14.0, Weight::Bold, Family::Text, false, Some(nw));
        let at = self.text(&artist, 13.0, Weight::Normal, Family::Text, false, Some(nw));
        let nh = snap(nt.height) + 2.0 + snap(at.height);
        let ny = snap(cy + (52.0 - nh) / 2.0);
        c.text(&nt, cx + 64.0, ny, t.fg);
        c.text(&at, cx + 64.0, ny + snap(nt.height) + 2.0, t.sub);
        hits.push((Hit::MusicTop, [cx, cy, cw, 52.0]));
        // Seek strip
        let sy = cy + 52.0 + 6.0;
        let frac = self.seeking.unwrap_or_else(|| if known { (media::live_position().as_secs_f32() / dur.as_secs_f32()).clamp(0.0, 1.0) } else { 0.0 });
        c.fill_round(cx, sy + 6.0, cw, 4.0, 2.0, t.fg.alpha(0.2));
        if frac > 0.0 { c.fill_round(cx, sy + 6.0, cw * frac, 4.0, 2.0, t.fg); }
        // Where it can't be moved, the strip is still there for its tooltip saying so.
        if known { hits.push((Hit::Seek, [cx, sy, cw, 16.0])); }
        let mut by = sy + 16.0;
        if known {
            let at_t = Duration::from_secs_f32(dur.as_secs_f32() * frac);
            let e = self.text(&times_label(at_t), 10.5, Weight::Normal, Family::Text, true, None);
            let r = self.text(&format!("−{}", times_label(dur.saturating_sub(at_t))), 10.5, Weight::Normal, Family::Text, true, None);
            c.text(&e, cx, by + 1.0, t.sub);
            c.text(&r, cx + cw - self.cw(r.width), by + 1.0, t.sub);
            by += times_h;
        }
        // Buttons
        let bx = snap(cx + (cw - 130.0) / 2.0);
        for (i, (hit, icon, size)) in [(Hit::Prev, ic::PREV, 16.0), (Hit::Play, if playing { ic::PAUSE } else { ic::PLAY }, 18.0), (Hit::Next, ic::NEXT, 16.0)].iter().enumerate() {
            let x0 = bx + i as f32 * 50.0;
            if self.hover == Some(*hit) { c.fill_round(x0, by, 30.0, 30.0, 15.0, t.fg.alpha(0.13)); }
            c.fill_icon(icon, snap(x0 + (30.0 - size) / 2.0), snap(by + (30.0 - size) / 2.0), *size, t.fg);
            hits.push((*hit, [x0, by, 30.0, 30.0]));
        }
        self.seek_rect_set([cx, sy, cw, 16.0]);
    }

    fn seek_rect_set(&self, r: [f32; 4]) { SEEK.with(|s| s.set(r)); }

    fn paint_print(&self, c: &Canvas, x: f32, y: f32, hits: &mut Vec<(Hit, [f32; 4])>) {
        let t = ui::theme();
        let s = self.scale;
        let snap = |v: f32| (v * s).round() / s;
        let st = printer::status().unwrap_or_default();
        let set = ui::settings();
        let col = print_color(&st);
        let (cx, cw) = (x + 16.0, 338.0 - 32.0);
        let mut cy = y + 14.0;
        let state = if st.failed { "Failed" } else if st.finished { "Done" } else if st.paused { "Paused" } else { "Printing" };
        let stt = self.t13(state, Weight::Normal);
        let name = set.printer.display_name() + &if st.job_name.is_empty() { String::new() } else { format!(" · {}", st.job_name) };
        let nt = self.text(&name, 13.0, Weight::Bold, Family::Text, false, Some(cw - self.cw(stt.width)));
        c.text(&nt, cx, cy, t.fg);
        c.text(&stt, cx + cw - self.cw(stt.width), cy, col);
        cy += snap(nt.height.max(stt.height)) + 10.0;
        let frac = if st.finished { 1.0 } else { (st.percent / 100.0).clamp(0.0, 1.0) as f32 };
        c.fill_round(cx, cy, cw, 6.0, 3.0, t.fg.alpha(0.12));
        if frac > 0.0 { c.fill_round(cx, cy, cw * frac, 6.0, 3.0, col); }
        cy += 6.0 + 10.0;
        let facts = [
            st.layer.map(|l| format!("Layer {l}") + &st.total_layers.map(|t| format!("/{t}")).unwrap_or_default()).unwrap_or_default(),
            st.nozzle.map(|n| format!("Nozzle {}°", n.round())).unwrap_or_default(),
            st.bed.map(|b| format!("Bed {}°", b.round())).unwrap_or_default(),
        ];
        let mut fh: f32 = 0.0;
        for (i, f) in facts.iter().enumerate() {
            let ft = self.t13(f, Weight::Normal);
            c.text(&ft, cx + snap(cw / 3.0 * i as f32), cy, t.sub);
            fh = fh.max(snap(ft.height));
        }
        cy += fh + 12.0;
        let asked = self.stop_asked.map(|t| t.elapsed().as_secs_f32() <= 4.0).unwrap_or(false);
        let bw = (cw - 8.0) / 2.0;
        for (i, (hit, label, color)) in [(Hit::PrintPause, if st.paused { "Resume" } else { "Pause" }, t.fg), (Hit::PrintStop, if asked { "Stop print?" } else { "Stop" }, STOP_RED)].iter().enumerate() {
            let bx = cx + i as f32 * (bw + 8.0);
            c.fill_round(bx, cy, bw, 32.0, 8.0, t.fg.alpha(if self.hover == Some(*hit) { 0.22 } else { 0.14 }));
            let lt = self.t13(label, Weight::Normal);
            c.text(&lt, snap(bx + (bw - lt.width) / 2.0), (cy + (32.0 - lt.height) / 2.0).ceil_px(s), *color);
            hits.push((*hit, [bx, cy, bw, 32.0]));
        }
    }

    // ───────────────────────── input ─────────────────────────

    fn hit_at(&self, x: f32, y: f32) -> Option<Hit> {
        // Buttons inside the island first, then the island, then the rest.
        self.hits.iter().rev().find(|(h, r)| *h != Hit::Island && inside(r, x, y)).map(|h| h.0)
            .or_else(|| self.hits.iter().find(|(h, r)| *h == Hit::Island && inside(r, x, y)).map(|h| h.0))
    }

    fn mouse_move(&mut self, x: f32, y: f32) {
        // A real move: Windows tracks the pointer in the bar again (the wndproc asks it to), so the look-again
        // after a doubtful leave isn't needed.
        self.leave_pending = false;
        if let Some(d) = &mut self.tray_drag {
            d.at = (x, y);
            if !d.active && ((x - d.press.0).abs() > 5.0 || (y - d.press.1).abs() > 5.0) { d.active = true; }
            if d.active {
                d.drop_out = y > d.row_top + 24.0 + 26.0;
                let held = d.index;
                d.index = self.hits.iter().filter(|(h, r)| matches!(h, Hit::Tray(k) if *k != held) && r[0] + r[2] / 2.0 < x).count();
                self.kick();
            }
            return;
        }
        if let Some(_) = self.seeking { self.seeking = Some(self.seek_frac(x)); self.kick(); return; }
        let h = self.hit_at(x, y);
        let in_island = inside(&self.island_rect, x, y);
        if in_island != self.hovering {
            self.hovering = in_island;
            self.restart_hover_timer();
            if self.owns_shortcuts { super::notes_isl::set_held(in_island); }
        }
        if h != self.hover {
            if let Some(Hit::Tray(i)) = self.hover { self.tray_hover(i, false); }
            if let Some(Hit::Tray(i)) = h { self.tray_hover(i, true); }
            self.hover = h;
            self.sync_tip();
            self.kick();
        } else if let Some(Hit::Tray(i)) = h {
            if let Some(ic) = self.tray_icon(i) { crate::tray::mouse_move(&ic.key); }
        }
    }

    /// The tooltip of what's under the pointer (the C#'s ToolTips on the bar's buttons; see ui/tip.rs).
    fn tip_text(&mut self, h: Hit) -> Option<String> {
        let s = ui::settings();
        Some(match h {
            Hit::Desk(i) => shared::desktops().0.get(i)?.clone(),
            Hit::Tab(i) => format!("{}\nMiddle-click to close", self.tabs().get(i)?.title),
            Hit::MoreTabs => "More windows".into(),
            Hit::Word(i) => ["Make a new folder here", "Copy the path of the selected items, or of this folder", "Open a terminal in this folder",
                "Show or hide hidden files in File Explorer"].get(i)?.to_string(),
            Hit::More => "More".into(),
            Hit::TrayChevron => "Background apps".into(),
            Hit::Tray(i) => { let ic = self.tray_icon(i)?; if ic.tip.trim().is_empty() { ic.name } else { ic.tip } }
            Hit::SysMon(i) => crate::cc::sysmon::pill_tooltip(i, &super::sysmon()?)?,
            Hit::Weather => { let w = super::weather::now()?; format!("{}, {}", super::weather::describe(w.code), super::weather::deg(w.temp)) }
            Hit::Cc => "Control Center".into(),
            Hit::Bell => "Notifications (Win+N)".into(),
            Hit::Net => "Network".into(),
            Hit::Vol => {
                let v = shared::get();
                if v.vol < 0 { "Volume: scroll to change".into() }
                else if v.muted { "Muted · scroll to change".into() }
                else { format!("Volume {}% · scroll to change", v.vol) }
            }
            Hit::Bat => { let b = crate::sys::battery()?; format!("Battery {}%{}", b.percent, if b.charging { ", charging" } else { "" }) }
            Hit::Search => if s.search { format!("Search ({})", s.search_shortcut) } else { "Search (Win+S)".into() },
            Hit::MusicTop => "Go to the app that’s playing".into(),
            Hit::Seek => if media::with(|m| m.can_seek) { return None } else { "This app doesn’t let others move through the song".into() },
            Hit::Prev => "Previous".into(),
            Hit::Play => "Play/Pause".into(),
            Hit::Next => "Next".into(),
            _ => return None,
        })
    }

    fn sync_tip(&mut self) {
        match self.hover.and_then(|h| self.tip_text(h).map(|t| (h, t))) {
            Some((h, t)) => ui::tip::hover(self.hwnd, ui::id(format!("{h:?}")), &t),
            None => ui::tip::leave(self.hwnd),
        }
    }

    fn mouse_leave(&mut self) {
        ui::tip::leave(self.hwnd);
        // A menu opening from the bar takes the mouse, and Windows reports a leave though the pointer hasn't
        // moved. WPF keeps the hover then; so do we, until the menu closes or the pointer really goes.
        //
        // Look again in 150 ms, and never ask Windows to track the leave from here: until the bar has had a mouse
        // move of its own (none comes while the pointer rests where a card or menu just closed), TrackMouseEvent
        // answers with another leave at once, and that one with the next. That flood ran ahead of every click,
        // timer, frame and Quit: the bar stood frozen with a core at 100% until the pointer left the button.
        if self.hover.is_some() && self.pointer_over_window() {
            if !self.leave_pending {
                self.leave_pending = true;
                let h = self.hwnd;
                crate::ui::after(150, move || on(h, |b| { if std::mem::take(&mut b.leave_pending) { b.mouse_leave(); } }));
            }
            return;
        }
        self.leave_pending = false;
        if self.hovering {
            self.hovering = false;
            self.restart_hover_timer();
            if self.owns_shortcuts { super::notes_isl::set_held(false); }
        }
        if let Some(Hit::Tray(i)) = self.hover { self.tray_hover(i, false); }
        if self.hover.take().is_some() { self.kick(); }
    }

    /// The pointer is still where the bar's hovered part is, though another window (a menu's click catcher) may
    /// now be on top.
    fn pointer_over_window(&self) -> bool {
        let (mut p, mut r) = (POINT::default(), RECT::default());
        if GetCursorPos(&mut p).is_err() || GetWindowRect(self.hwnd, &mut r).is_err() { return false; }
        let (x, y) = ((p.x - r.left) as f32 / self.scale, (p.y - r.top) as f32 / self.scale);
        p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom && self.hit_at(x, y) == self.hover
    }

    // ───────────────────────── background apps ─────────────────────────

    fn tray_icon(&self, i: usize) -> Option<crate::tray::TrayIcon> { crate::tray::icons().into_iter().filter(|i| i.pinned).nth(i) }

    /// The pointer came onto or left a tray icon (some apps show their own tooltip or panel).
    fn tray_hover(&self, i: usize, enter: bool) {
        if let Some(ic) = self.tray_icon(i) { crate::tray::hover(&ic.key, enter, self.rect_of(Hit::Tray(i))); }
    }

    /// A click on a tray icon goes to its app, as from the Windows tray; its menu opens below the bar.
    fn tray_click(&self, i: usize, button: u8) {
        if let Some(ic) = self.tray_icon(i) { crate::tray::click_below(&ic.key, button, self.rect_of(Hit::Tray(i)), self.bar_bottom_px()); }
    }

    /// Where the bar ends on screen, in pixels (BarBottomPx).
    fn bar_bottom_px(&self) -> i32 {
        let bottom = if self.attach.target > 0.5 { BAR_H } else { FLOAT_TOP + FLOAT_H };
        self.mon.top + (bottom * self.scale).round() as i32
    }

    /// The chevron: the Background apps card under the bar's right end; the chevron turns over while it's open
    /// (ToggleTrayCard).
    fn toggle_tray_card(&mut self) {
        use crate::shell::traycard;
        if !ui::settings().tray { return; }
        if traycard::is_open() { traycard::close(); return; }
        if traycard::closed_at().is_some_and(|t| t.elapsed() < Duration::from_millis(300)) { return; } // this click closed it
        let (r, t, sc, me) = (self.right_edge_px(), self.card_top_px(), self.scale, self.hwnd);
        ui::later(move || {
            let card = traycard::show(r, t, sc);
            on(me, |b| { b.menu_open = true; b.turn_chevron(180.0); });
            card.on_closed(move || on(me, |b| { b.menu_open = false; b.turn_chevron(0.0); }));
        });
    }

    /// The bell, with BarDock's notifications on: their panel under the bar's right end.
    fn toggle_notes_card(&mut self) {
        use super::notes_card;
        if notes_card::is_open() { notes_card::close(); return; }
        let (r, t, sc, me) = (self.right_edge_px(), self.card_top_px(), self.scale, self.hwnd);
        ui::later(move || {
            let Some(card) = notes_card::toggle(r, t, sc) else { return };
            on(me, |b| b.menu_open = true);
            card.on_closed(move || on(me, |b| b.menu_open = false));
        });
    }

    /// Where cards hang from the bar: its right end and the cards' top (screen pixels), and its scale.
    pub fn card_anchor(&self) -> (i32, i32, f32) { (self.right_edge_px(), self.card_top_px(), self.scale) }

    /// Let go of a dragged icon: it stays in the bar where it was dropped, or goes back to the card (EndTrayDrag).
    fn end_tray_drag(&mut self, d: TrayDrag) {
        if d.drop_out { crate::shell::trayhost::place(&d.key, false, usize::MAX); }
        else { crate::shell::trayhost::place(&d.key, true, d.index); }
        self.kick();
    }

    fn turn_chevron(&mut self, to: f32) { self.tray_turn.to(to, 200, Ease::CubicOut); self.kick(); }

    fn restart_hover_timer(&mut self) {
        ui::cancel_after(self.hover_timer);
        let me = self.hwnd;
        self.hover_timer = ui::after(140, move || on(me, |b| {
            b.hover_timer = 0;
            if super::calendar_card::card_open() { return; }
            if b.expanded != b.hovering { b.expanded = b.hovering; b.update_island(); }
        }));
    }

    fn seek_frac(&self, x: f32) -> f32 { let r = SEEK.with(|s| s.get()); ((x - r[0]) / r[2].max(1.0)).clamp(0.0, 1.0) }

    fn screen_rect(&self, r: [f32; 4]) -> RECT {
        let s = self.scale;
        RECT { left: self.mon.left + (r[0] * s).round() as i32, top: self.mon.top + (r[1] * s).round() as i32,
               right: self.mon.left + ((r[0] + r[2]) * s).round() as i32, bottom: self.mon.top + ((r[1] + r[3]) * s).round() as i32 }
    }

    fn rect_of(&self, h: Hit) -> RECT { self.screen_rect(self.hits.iter().find(|x| x.0 == h).map(|x| x.1).unwrap_or_default()) }

    /// Just under the bar (screen pixels).
    pub fn card_top_px(&self) -> i32 {
        let bottom = if self.attach.target > 0.5 { BAR_H } else { FLOAT_TOP + FLOAT_H };
        self.mon.top + ((bottom + 6.0) * self.scale).round() as i32
    }

    /// Where Control Center hangs from: its right edge at the bar's right end, `bottom` the bar's bottom edge (it adds 6).
    fn cc_anchor(&self) -> RECT {
        let right = self.right_edge_px();
        RECT { left: right - 1, top: self.mon.top, right, bottom: self.bar_bottom_px() }
    }

    /// The right end of the bar, where cards line up (screen pixels).
    fn right_edge_px(&self) -> i32 {
        let mut r = self.mon.left + self.right_px.0 + self.right_px.1;
        if self.attach.target > 0.5 { r -= (8.0 * self.scale).round() as i32; }
        r
    }


    fn lbutton_down(&mut self, x: f32, y: f32) {
        ui::tip::hide();
        self.press = self.hit_at(x, y);
        if let Some(Hit::Tray(i)) = self.press {
            let r = self.hits.iter().find(|h| h.0 == Hit::Tray(i)).map(|h| h.1).unwrap_or_default();
            if let Some(ic) = self.tray_icon(i) {
                self.tray_drag = Some(TrayDrag { key: ic.key, press: (x, y), grab: x - r[0], from: i, index: i, at: (x, y), row_top: r[1], active: false, drop_out: false });
                SetCapture(self.hwnd);
            }
        }
        if self.press == Some(Hit::Seek) && media::with(|m| m.can_seek && m.duration > Duration::ZERO) {
            self.seeking = Some(self.seek_frac(x));
            SetCapture(self.hwnd);
            self.kick();
        }
    }

    fn lbutton_up(&mut self, x: f32, y: f32) {
        if let Some(d) = self.tray_drag.take() {
            let _ = ReleaseCapture();
            if d.active { self.press = None; self.end_tray_drag(d); return; }
        }
        if let Some(f) = self.seeking.take() {
            let _ = ReleaseCapture();
            let d = media::with(|m| m.duration);
            media::seek(Duration::from_secs_f32(d.as_secs_f32() * f));
            self.kick();
            return;
        }
        let h = self.hit_at(x, y);
        if h.is_none() || h != self.press { self.press = None; return; }
        self.press = None;
        let Some(h) = h else { return };
        self.click(h);
    }

    fn click(&mut self, h: Hit) {
        let s = ui::settings();
        let me = self.hwnd;
        match h {
            Hit::Start => { let r = self.rect_of(h); ui::later(move || crate::search::start_menu(r)); }
            Hit::Desk(i) => {
                let (_, cur) = shared::desktops();
                super::desktops::switch_to(cur, i);
                // Show it at once, on every screen's bar; the registry watch confirms it when Windows gets there.
                shared::set_desktop(i);
                self.kick();
                ui::later(|| super::each(|b| b.kick()));
            }
            Hit::App => if s.app_menu { ui::later(move || on(me, |b| b.show_app_menu())); },
            Hit::MoreTabs => ui::later(move || on(me, |b| b.show_app_menu())),
            Hit::Tab(i) => { if let Some(w) = self.tabs().get(i) { win::activate(w.hwnd); } }
            Hit::Word(i) => self.explorer_action(i),
            Hit::More => {
                let r = self.rect_of(h);
                let words = self.explorer_words();
                let shown = words.len().saturating_sub(self.fit_level.saturating_sub(3));
                let top = self.card_top_px();
                ui::later(move || {
                    let mut m = ui::menu::Menu::with_width(200.0);
                    for (i, w) in words.iter().enumerate().skip(shown) { m.item(w, None, move || on(me, |b| b.explorer_action(i))); }
                    super::with_bar(me, |b| b.menu_open = true);
                    let hd = m.open(r.left, top, ui::menu::At::Below);
                    hd.on_closed(move || on(me, |b| b.menu_open = false));
                });
            }
            Hit::TrayChevron => self.toggle_tray_card(),
            Hit::Tray(i) => self.tray_click(i, 0),
            Hit::SysMon(_) => {
                let (r, t, sc) = (self.right_edge_px(), self.card_top_px(), self.scale);
                ui::later(move || crate::cc::sysmon::toggle(r, t, sc));
            }
            Hit::Weather => {
                let (r, t, sc) = (self.right_edge_px(), self.card_top_px(), self.scale);
                ui::later(move || super::weather_card::toggle_card(r, t, sc));
            }
            Hit::Cc => { let r = self.cc_anchor(); ui::later(move || crate::cc::toggle(r)); }
            Hit::Bell | Hit::NoteMore => {
                if s.notifications { self.toggle_notes_card(); } else { super::desktops::send_keys(&[VK_LWIN, VIRTUAL_KEY(0x4E)]); }
            }
            Hit::NoteRow(i) => { if let Some(id) = super::notes_isl::showing().get(i).copied() { super::notes_isl::open(id); } }
            Hit::NoteClear => super::notes_isl::clear(),
            Hit::Net | Hit::Vol => {
                if s.control_center {
                    let r = self.cc_anchor();
                    if h == Hit::Net { ui::later(move || crate::cc::toggle_wifi(r)); } else { ui::later(move || crate::cc::toggle(r)); }
                }
                else { super::desktops::send_keys(&[VK_LWIN, VIRTUAL_KEY(0x41)]); }
            }
            Hit::Bat => {
                if s.battery_card {
                    let (r, t, sc) = (self.right_edge_px(), self.card_top_px(), self.scale);
                    ui::later(move || crate::cc::battery::toggle(r, t, sc));
                } else { open_uri("ms-settings:batterysaver"); }
            }
            Hit::Search => if s.search { ui::later(crate::search::toggle); } else { super::desktops::send_keys(&[VK_LWIN, VIRTUAL_KEY(0x53)]); },
            Hit::Island => {
                if self.mode == Mode::Note {
                    let ids = super::notes_isl::showing();
                    if ids.len() == 1 { super::notes_isl::open(ids[0]); } else if !super::notes_isl::list_open() { super::notes_isl::open_list(); }
                    return;
                }
                if s.calendar && self.mode == Mode::Idle { self.toggle_calendar(); return; }
                if self.mode == Mode::Music { go_to_media_app(); return; }
                if !self.expanded { self.expanded = true; self.update_island(); }
            }
            Hit::MusicTop => go_to_media_app(),
            Hit::Seek => {}
            Hit::Prev => media::previous(),
            Hit::Play => media::play_pause(),
            Hit::Next => media::next(),
            Hit::PrintPause => { if printer::status().map(|s| s.paused).unwrap_or(false) { printer::resume() } else { printer::pause() } }
            Hit::PrintStop => {
                // Stopping can't be undone: the first click asks, a second one within a few seconds stops it.
                if self.stop_asked.map(|t| t.elapsed().as_secs_f32() > 4.0).unwrap_or(true) { self.stop_asked = Some(Instant::now()); self.kick(); return; }
                self.stop_asked = None;
                printer::stop();
                self.kick();
            }
        }
    }

    fn explorer_action(&mut self, i: usize) {
        use crate::search::explorer as ex;
        let Some((h, folder)) = self.explorer.clone() else { return };
        match i {
            0 => if let Some(f) = &folder { ex::new_folder(h, f); },
            1 => {
                let me = self.hwnd;
                ex::copy_path(h, folder.as_deref(), move |ok| if ok {
                    on(me, |b| { b.copied_at = Some(Instant::now()); b.kick(); });
                    ui::after(1200, move || on(me, |b| b.kick()));
                });
            }
            2 => if let Some(f) = &folder { ex::terminal_here(f); },
            _ => ex::toggle_hidden(),
        }
        self.kick();
    }

    fn toggle_calendar(&mut self) {
        self.expanded = false;
        let cx = self.mon.left + (self.mon.right - self.mon.left) / 2;
        let (t, sc, h24) = (self.card_top_px(), self.scale, ui::settings().use_24_hour);
        let me = self.hwnd;
        ui::later(move || {
            super::calendar_card::toggle_card(cx, t, sc, h24);
            super::with_bar(me, |b| { b.menu_open = super::calendar_card::card_open(); b.update_island(); });
        });
        self.update_island();
    }

    fn wheel(&mut self, x: f32, y: f32, delta: i32) {
        let h = self.hit_at(x, y);
        let step = if delta > 0 { 2 } else { -2 };
        if h == Some(Hit::Vol) { shared::nudge_volume(step); self.sync_tip(); return; }
        if h == Some(Hit::Island) || inside(&self.island_rect, x, y) {
            if self.mode != Mode::Volume { return; }
            if shared::get().level_bright {
                use crate::sys::ctl::BrightSource;
                let found = matches!(crate::sys::ctl::brightness_source(), BrightSource::Laptop | BrightSource::Monitor);
                if let (Some(b), true) = (crate::sys::ctl::brightness_last(), found) {
                    crate::sys::ctl::set_brightness((b as i32 + if delta > 0 { 5 } else { -5 }).clamp(0, 100) as u8);
                }
            }
            else { shared::nudge_volume(step); }
        }
    }

    fn middle_up(&mut self, x: f32, y: f32) {
        ui::tip::hide();
        if let Some(Hit::Tab(i)) = self.hit_at(x, y) {
            if let Some(w) = self.tabs().get(i) { let _ = PostMessageW(w.hwnd, WM_CLOSE, WPARAM(0), LPARAM(0)); }
        }
    }

    fn right_up(&mut self, x: f32, y: f32) {
        ui::tip::hide();
        if let Some(Hit::Tray(i)) = self.hit_at(x, y) {
            self.tray_click(i, 1);
            return;
        }
        let mut p = POINT::default();
        let _ = GetCursorPos(&mut p);
        let (top, me) = (self.card_top_px(), self.hwnd);
        self.menu_open = true;
        ui::later(move || {
            let h = super::build_menu().open(p.x, top, ui::menu::At::Below);
            h.on_closed(move || on(me, |b| b.menu_open = false));
        });
    }

    /// Clicking the app's name: its windows, and minimise, zoom, close and quit, for any app.
    fn show_app_menu(&mut self) {
        use ui::menu::{icons, At, Menu};
        let Some(fg) = win::foreground() else { return };
        let name = win::display_name(&fg);
        let mut wins: Vec<win::AppWindow> = win::windows().into_iter().filter(|w| w.key == fg.key).collect();
        if wins.is_empty() { wins.push(fg.clone()); }
        let mut m = Menu::with_width(280.0);
        let file = std::path::Path::new(&fg.exe).file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
        match shared::app_icon(&fg.exe) {
            Some(i) if !fg.exe.is_empty() => m.header_icon(i, &name, &file),
            _ => m.header_tile(None, None, &name, &file, None),
        }
        m.separator();
        m.heading("Windows");
        for w in wins.iter().take(12) {
            let h = w.hwnd;
            m.choice(if w.title.is_empty() { &name } else { &w.title }, w.hwnd == fg.hwnd, move || win::activate(h));
        }
        m.separator();
        let h = fg.hwnd;
        m.item("Minimise", None, move || { let _ = ShowWindow(h, SW_MINIMIZE); });
        let zoomed = IsZoomed(h).as_bool();
        m.item(if zoomed { "Restore size" } else { "Zoom" }, None, move || { let _ = ShowWindow(h, if IsZoomed(h).as_bool() { SW_RESTORE } else { SW_MAXIMIZE }); });
        m.item("Close window", Some(icons::CLOSE), move || { let _ = PostMessageW(h, WM_CLOSE, WPARAM(0), LPARAM(0)); });
        if !fg.exe.is_empty() {
            let exe = fg.exe.clone();
            m.item("Show in File Explorer", Some(icons::FOLDER), move || crate::search::launch("explorer.exe", Some(&format!("/select,\"{exe}\"")), false));
        }
        m.separator();
        let all: Vec<isize> = wins.iter().map(|w| w.hwnd.0 as isize).collect();
        m.item(&format!("Quit {name}"), Some(icons::POWER), move || for w in &all { let _ = PostMessageW(HWND(*w as _), WM_CLOSE, WPARAM(0), LPARAM(0)); });
        let pid = fg.pid;
        // SAFETY: OpenProcess takes only values, and a handle it gives is used for TerminateProcess, then closed once.
        m.item("Force quit", None, move || unsafe {
            use windows::Win32::System::Threading::*;
            if let Ok(p) = OpenProcess(PROCESS_TERMINATE, false, pid) { let _ = TerminateProcess(p, 1); let _ = CloseHandle(p); }
        }).note("Ends it at once; unsaved work is lost").danger();
        let x = self.mon.left + ((self.hits.iter().find(|h| h.0 == Hit::App).map(|h| h.1[0]).unwrap_or(0.0)) * self.scale).round() as i32;
        self.menu_open = true;
        let me = self.hwnd;
        let hd = m.open(x, self.card_top_px(), At::Below);
        hd.on_closed(move || on(me, |b| b.menu_open = false));
    }
}

thread_local! { static SEEK: std::cell::Cell<[f32; 4]> = const { std::cell::Cell::new([0.0; 4]) }; }

/// Rows in the island's list of new notifications (the rest wait in the bell's panel).
const NOTE_ROWS: usize = 4;

/// The island's height with the list of `n` new notifications open.
fn note_list_h(n: usize) -> f32 { 48.0 + n.min(NOTE_ROWS) as f32 * 56.0 + if n > NOTE_ROWS { 22.0 } else { 0.0 } }

trait CeilPx { fn ceil_px(self, s: f32) -> f32; }
impl CeilPx for f32 { fn ceil_px(self, s: f32) -> f32 { (self * s - 0.001).ceil() / s } }

/// A row's width; texts take whole pixels, as they're drawn.
fn row_width(row: &[El], s: f32) -> f32 {
    row.iter().map(|e| match e {
        El::Gap(g) => *g, El::Sep => 1.0, El::Img { .. } => 16.0,
        El::Text { t, .. } => t.width.ceil_px(s), El::Tab { w, .. } | El::Weather { w } | El::SysMon { w, .. } | El::Button { w, .. } => *w,
    }).sum()
}

/// A rounded rectangle's 1-pixel outline with separate top and bottom radii (the island's edge).
fn draw_edge2(c: &Canvas, x: f32, y: f32, w: f32, h: f32, rt: f32, rb: f32, col: Rgba) {
    if (rt - rb).abs() < 0.01 { c.edge_round(x, y, w, h, rt, col); return; }
    let (x, y, w, h) = (x + 0.5, y + 0.5, w - 1.0, h - 1.0);
    let (rt, rb) = ((rt - 0.5).max(0.0), (rb - 0.5).max(0.0));
    let d = format!("M{} {y}H{}A{rt} {rt} 0 0 1 {} {}V{}A{rb} {rb} 0 0 1 {} {}H{}A{rb} {rb} 0 0 1 {x} {}V{}A{rt} {rt} 0 0 1 {} {y}Z",
        x + rt, x + w - rt, x + w, y + rt, y + h - rb, x + w - rb, y + h, x + rb, y + h - rb, y + rt, x + rt);
    c.path_once(&d, None, Some((1.0, col)));
}

/// A ring from the top, clockwise, for this much of a whole turn (Arc in TopBarExtras.cs).
fn arc(c: &Canvas, cx: f32, cy: f32, r: f32, frac: f32, col: Rgba) {
    if frac >= 0.999 { c.stroke_ellipse(cx, cy, r, r, 3.0, col); return; }
    if frac <= 0.001 { return; }
    let a = frac * std::f32::consts::TAU;
    let d = format!("M{cx} {}A{r} {r} 0 {} 1 {} {}", cy - r, (frac > 0.5) as i32, cx + r * a.sin(), cy - r * a.cos());
    c.path_once(&d, None, Some((3.0, col)));
}

fn icon_size(i: &Icon) -> (f32, f32) {
    let (mut w, mut h) = (0u32, 0u32);
    // SAFETY: `i` holds a live D2D bitmap, and `w`/`h` are locals for it to fill.
    unsafe { let _ = i.source().GetSize(&mut w, &mut h); }
    (w.max(1) as f32, h.max(1) as f32)
}

fn print_color(st: &printer::PrintStatus) -> Rgba { if st.failed { RED } else if st.paused { YELLOW } else { GREEN } }

/// The compact print line: "name · 42% · 1 h 05 min left".
fn print_line() -> String {
    let st = printer::status().unwrap_or_default();
    let name = if st.job_name.is_empty() { ui::settings().printer.display_name() } else { st.job_name.clone() };
    let what = if st.failed { "Failed".to_string() } else if st.finished { "Done".into() }
        else if st.paused { format!("Paused · {}%", st.percent.round()) }
        else { format!("{}%", st.percent.round()) + &st.remaining.map(|l| format!(" · {} left", time_left(l))).unwrap_or_default() };
    let n: Vec<char> = name.chars().collect();
    let trimmed = if n.len() <= 22 { name } else { n[..21].iter().collect::<String>() + "…" };
    format!("{trimmed} · {what}")
}

fn time_left(t: Duration) -> String {
    let m = t.as_secs_f64() / 60.0;
    if m < 1.0 { "<1 min".into() } else if m < 60.0 { format!("{} min", m.ceil() as i64) } else { format!("{} h {:02} min", (m / 60.0) as i64, (m as i64) % 60) }
}

fn times_label(t: Duration) -> String {
    let s = t.as_secs();
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

fn open_uri(uri: &str) { crate::search::launch(uri, None, false); }

/// Bring up the app that's playing: its window showing the song if there is one, else any of its windows.
fn go_to_media_app() {
    let (src, title) = media::with(|m| (m.source.clone(), m.title.clone()));
    if src.is_empty() { return; }
    let mut want = if src.to_lowercase().ends_with(".exe") { src[..src.len() - 4].to_string() } else { src.clone() }.to_lowercase();
    want = match want.as_str() { "msedge" | "microsoftedge" => "msedge".into(), "308046b0af4a39cb" | "firefox" => "firefox".into(), "chrome" | "google chrome" => "chrome".into(), _ => want };
    let wins: Vec<win::AppWindow> = win::windows().into_iter().filter(|w| {
        let exe = std::path::Path::new(&w.exe).file_stem().map(|s| s.to_string_lossy().to_lowercase()).unwrap_or_default();
        !exe.is_empty() && (exe == want || (!want.contains('.') && want.len() >= 4 && exe.contains(&want)))
    }).collect();
    let best = wins.iter().find(|w| !title.is_empty() && w.title.to_lowercase().contains(&title.to_lowercase())).or(wins.first());
    match best {
        Some(w) => { win::activate(w.hwnd); win::soon(); }
        None if src.contains('!') => crate::search::launch(&format!("shell:AppsFolder\\{src}"), None, false),
        None => crate::log(&format!("media: no window for {src}")),
    }
}

/// A menu or popup of another app is open: don't cover it (ForeignPopupOpen).
fn foreign_popup_open() -> bool {
    // SAFETY: the h! class name is static, and `pid` is a local out-param; the rest take only window handles,
    // which Windows checks.
    unsafe {
        if let Ok(m) = FindWindowW(Some(h!("#32768")), None) { if IsWindowVisible(m).as_bool() { return true; } }
        let fg = GetForegroundWindow();
        if fg.is_invalid() { return false; }
        let mut pid = 0;
        GetWindowThreadProcessId(fg, Some(&mut pid));
        if pid == std::process::id() { return false; }
        GetWindowLongPtrW(fg, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0
    }
}

/// Register a shortcut such as "Ctrl+Alt+B" (Hotkeys.Register).
unsafe fn register_hotkey(h: HWND, id: i32, text: &str) {
    let (mut mods, mut vk) = (HOT_KEY_MODIFIERS(0), 0u32);
    for p in text.split('+').map(|p| p.trim()) {
        match p.to_lowercase().as_str() {
            "win" => mods |= MOD_WIN, "ctrl" | "control" => mods |= MOD_CONTROL, "alt" => mods |= MOD_ALT, "shift" => mods |= MOD_SHIFT,
            k => {
                if vk != 0 { return; }
                vk = match k {
                    "space" => 0x20, "enter" | "return" => 0x0D, "tab" => 0x09, "escape" => 0x1B, "back" => 0x08, "delete" => 0x2E, "insert" => 0x2D,
                    "home" => 0x24, "end" => 0x23, "pageup" | "prior" => 0x21, "pagedown" | "next" => 0x22, "left" => 0x25, "up" => 0x26, "right" => 0x27, "down" => 0x28,
                    "oemtilde" => 0xC0, "oemcomma" => 0xBC, "oemperiod" => 0xBE, "oemminus" => 0xBD, "oemplus" => 0xBB, "oemquestion" => 0xBF,
                    _ if k.len() == 1 && k.chars().all(|c| c.is_ascii_alphanumeric()) => k.to_ascii_uppercase().as_bytes()[0] as u32,
                    _ if k.starts_with('d') && k.len() == 2 && k.as_bytes()[1].is_ascii_digit() => k.as_bytes()[1] as u32,
                    _ if k.starts_with('f') && k[1..].parse::<u32>().map(|n| (1..=24).contains(&n)).unwrap_or(false) => 0x6F + k[1..].parse::<u32>().unwrap(),
                    _ => return,
                };
            }
        }
    }
    if vk == 0 || mods.0 == 0 { return; }
    // SAFETY: RegisterHotKey takes only plain values; `h` is a bar window of this (the UI) thread.
    if unsafe { RegisterHotKey(h, id, mods | MOD_NOREPEAT, vk) }.is_err() { crate::log(&format!("shortcut {text}: taken by another app")); }
}

const WM_MOUSELEAVE: u32 = 0x02A3;
const WM_POWERBROADCAST: u32 = 0x0218;

/// The AppBar's callback message (the same registered message for every bar).
fn appbar_msg() -> u32 {
    thread_local! { static MSG: u32 = RegisterWindowMessageW(h!("BarDock.AppBarMessage")); }
    MSG.with(|m| *m)
}

fn xy(l: LPARAM) -> (i32, i32) { ((l.0 & 0xFFFF) as i16 as i32, ((l.0 >> 16) & 0xFFFF) as i16 as i32) }

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let dip = |b: &TopBar, l: LPARAM| { let (x, y) = xy(l); (x as f32 / b.scale, y as f32 / b.scale) };
    match msg {
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_MOUSEMOVE => {
            if super::with_bar(hwnd, |b| { let (x, y) = dip(b, lp); b.mouse_move(x, y); }).is_some() {
                let mut t = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
                // SAFETY: `t` is a local TRACKMOUSEEVENT with its cbSize set, for this window.
                let _ = unsafe { TrackMouseEvent(&mut t) };
            }
            return LRESULT(0);
        }
        WM_MOUSELEAVE => { super::with_bar(hwnd, |b| b.mouse_leave()); return LRESULT(0); }
        WM_LBUTTONDOWN => { super::with_bar(hwnd, |b| { let (x, y) = dip(b, lp); b.lbutton_down(x, y); }); return LRESULT(0); }
        WM_LBUTTONUP => { super::with_bar(hwnd, |b| { let (x, y) = dip(b, lp); b.lbutton_up(x, y); }); return LRESULT(0); }
        WM_CAPTURECHANGED => {
            super::with_bar(hwnd, |b| {
                if b.seeking.take().is_some() { b.kick(); }
                if let Some(d) = b.tray_drag.take() { b.press = None; if d.active { b.end_tray_drag(d); } }
            });
            return LRESULT(0);
        }
        WM_MBUTTONUP => { super::with_bar(hwnd, |b| { let (x, y) = dip(b, lp); b.middle_up(x, y); }); return LRESULT(0); }
        WM_RBUTTONUP => { super::with_bar(hwnd, |b| { let (x, y) = dip(b, lp); b.right_up(x, y); }); return LRESULT(0); }
        WM_MOUSEWHEEL => {
            let delta = ((wp.0 >> 16) & 0xFFFF) as i16 as i32;
            let mut p = POINT { x: xy(lp).0, y: xy(lp).1 };
            // SAFETY: `hwnd` is the window this message is for, and `p` a local POINT.
            let _ = unsafe { windows::Win32::Graphics::Gdi::ScreenToClient(hwnd, &mut p) };
            super::with_bar(hwnd, |b| b.wheel(p.x as f32 / b.scale, p.y as f32 / b.scale, delta));
            return LRESULT(0);
        }
        WM_TIMER => {
            match wp.0 {
                TIMER_EQ => { super::with_bar(hwnd, |b| b.eq_tick()); }
                TIMER_PEEK => { super::with_bar(hwnd, |b| b.peek_tick()); }
                TIMER_EXPLORER => { super::with_bar(hwnd, |b| b.update_explorer()); }
                _ => {}
            }
            return LRESULT(0);
        }
        WM_HOTKEY => {
            match wp.0 as i32 {
                HOTKEY_HIDE => ui::later(|| super::set_bars_hidden(!ui::settings().bar_hidden)),
                HOTKEY_SEARCH => ui::later(crate::search::toggle),
                _ => {}
            }
            return LRESULT(0);
        }
        WM_POWERBROADCAST => {
            // SAFETY: these are the message's own parameters, straight from Windows.
            unsafe { super::on_power(wp, lp) };
            return LRESULT(1);
        }
        WM_DPICHANGED | WM_DISPLAYCHANGE => { crate::shell::screens::forget(); ui::later(super::screens_changed); }
        _ => {}
    }
    // The AppBar's notifications. They can arrive while the bar is busy (inside its own request to the shell, say),
    // so they are handled from the message loop: none is lost.
    if msg >= 0xC000 && msg == appbar_msg() {
        let (what, full) = (wp.0, lp.0 != 0);
        ui::later(move || {
            if super::with_bar(hwnd, |b| b.appbar.is_some()) != Some(true) { return; }
            match what {
                super::appbar::ABN_FULLSCREENAPP => {
                    // Clicking the desktop can also report "full screen"; ignore that.
                    if !(full && win::is_desktop_foreground()) { super::with_bar(hwnd, |b| b.set_fullscreen_hidden(full)); }
                }
                super::appbar::ABN_POSCHANGED => {
                    let recent = super::with_bar(hwnd, |b| b.appbar.as_ref().map(|a| a.since_reserve().as_millis() < 300).unwrap_or(true)).unwrap_or(true);
                    if !recent { super::with_bar(hwnd, |b| b.reposition()); }
                }
                _ => {}
            }
        });
        return LRESULT(0);
    }
    if msg == super::taskbar_created_msg() { ui::later(super::taskbar_created); }
    // SAFETY: the arguments are the ones Windows passed to this window procedure, handed on unchanged.
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}
