//! The menu: GlassMenu.cs's port. The same glass card as the bar's, a header with the app's icon, rows that light
//! up in the accent colour, switches for on/off settings, ticks for choices, submenus, and dimmed shortcuts on the
//! right. It closes on a click anywhere else, on Esc, or when you pick something; what you picked runs once it has
//! started closing (through `ui::later`).
//!
//! ```ignore
//! use crate::ui::menu::{icons, At, Menu};
//!
//! let mut m = Menu::with_width(288.0);                 // Menu::new() is GlassMenu's default 264
//! m.header_tile(None, Some(icons::FOLDER), "Downloads", "12 items", None);
//! m.separator();
//! m.item("Open", Some(icons::OPEN), || open_it()).key("Enter");
//! m.item("Remove from the dock", Some(icons::CLOSE), || remove()).note("Keeps the app installed");
//! m.toggle("Magnify dock icons", Some(icons::MAGNIFY), s.dock_magnify, |on| save_magnify(on));
//! m.heading("Hide the dock");
//! m.choice("Always", hide == "always", || set_hide("always"));
//! m.sub("Sort by", None, |sub| { sub.choice("Name", true, || ()); sub.choice("Date", false, || ()); });
//! m.item("Quit", Some(icons::POWER), || quit()).danger();
//! let h = m.open(click_x, bar_bottom_px + gap_px, At::Below);   // screen pixels
//! h.on_closed(|| menu_gone());
//! ```
//!
//! Building (one method per GlassMenu method): `header_icon` / `header_tile` (Header with an app's icon or a
//! coloured tile with a drawing), `header_pic` (Header with a picture of its own; `draw_logo` draws BarDock's),
//! `heading` (Caption), `item` (Item), `image_item` (ImageItem), `sub` (Submenu; its menu is filled each time it
//! opens), `choice` (Radio), `toggle` (Toggle: flips in place, the menu stays open), `separator`, `custom` (AddContent:
//! anything else, drawn by your `Content`). `item`, `image_item`, `sub`, `choice` and `toggle` return the `Row`, for
//! `.key()`, `.note()`, `.danger()`, `.enabled(false)` and `.sub_width()`.
//!
//! Options: `quiet()` (a card that pops up on its own: doesn't take the keyboard), `keeps_parent()` (a submenu over a
//! card whose choices act on that card, which stays open), `hosts_menus()` (a card that stays open under menus
//! opened from it, like the Background apps card), `scale()` (the owner's DPI scale; by default the monitor's at the
//! anchor).
//!
//! Showing: `open(anchor_x, edge_y, At)` in screen pixels, placed and kept on screen exactly as GlassMenu.Open:
//! `At::Below` hangs the card from edge_y starting 24 DIPs left of anchor_x (the top bar), `At::BelowRight` puts its
//! right edge at anchor_x, `At::Above` stands it on edge_y centred on anchor_x (the dock). `open_over(parent, ..)` opens
//! it as a submenu of another menu (the parent stays open under it). It grows out of the pointer as it opens and
//! shrinks back into it as it closes (Settings › Motion: Full; Reduced fades; Off is instant).
//!
//! While it's open, the `MenuHandle` that `open` returns (or `handle()` before) can `close()`, `hold_open(time)`,
//! `relayout()` / `relayout_smooth()` (custom content changed size), give `card_px()`, and `on_closed(f)`.
//! Keys: Up/Down move the highlight, Enter or Space picks, Right opens a submenu, Left closes it, Esc closes.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use windows::core::Interface;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::gfx::ink;
use crate::gfx::{Canvas, Icon, Rgba, TextStyle, Weight};
use crate::theme::Theme;

use super::motion::{self, Level};
use super::{later, BlurShape, Ease, Opts, Panel, Ui, View, Visual};
use crate::win::{GetCursorPos, GetForegroundWindow, GetMonitorInfoW, MonitorFromPoint, PostMessageW, SetForegroundWindow, UnhookWindowsHookEx};

/// Line icons used in the menus (24×24 grid, Lucide 1.91 drawings): GlassMenu.cs's MenuIcons.
pub mod icons {
    pub const PLUS: &str = "M5 12L19 12M12 5L12 19";
    pub const PIN: &str = "M12 17L12 22M9 10.76A2 2 0 0 1 7.89 12.55L6.11 13.45A2 2 0 0 0 5 15.24L5 16A1 1 0 0 0 6 17L18 17A1 1 0 0 0 19 16L19 15.24A2 2 0 0 0 17.89 13.45L16.11 12.55A2 2 0 0 1 15 10.76L15 7A1 1 0 0 1 16 6A2 2 0 0 0 16 2L8 2A2 2 0 0 0 8 6A1 1 0 0 1 9 7Z";
    pub const FOLDER: &str = "M20 20A2 2 0 0 0 22 18L22 8A2 2 0 0 0 20 6L12.1 6A2 2 0 0 1 10.41 5.1L9.6 3.9A2 2 0 0 0 7.93 3L4 3A2 2 0 0 0 2 5L2 18A2 2 0 0 0 4 20Z";
    pub const CLOSE: &str = "M18 6L6 18M6 6L18 18";
    pub const OPEN: &str = "M7 7L17 7L17 17M7 17L17 7";
    pub const TRASH: &str = "M10 11L10 17M14 11L14 17M19 6L19 20A2 2 0 0 1 17 22L7 22A2 2 0 0 1 5 20L5 6M3 6L21 6M8 6L8 4A2 2 0 0 1 10 2L14 2A2 2 0 0 1 16 4L16 6";
    /// Lucide's settings cog (also Settings' General).
    pub const GEAR: &str = "M9.671 4.136A2.34 2.34 0 0 1 14.33 4.136A2.34 2.34 0 0 0 17.649 6.051A2.34 2.34 0 0 1 19.979 10.084A2.34 2.34 0 0 0 19.979 13.915A2.34 2.34 0 0 1 17.649 17.948A2.34 2.34 0 0 0 14.33 19.863A2.34 2.34 0 0 1 9.671 19.863A2.34 2.34 0 0 0 6.351 17.948A2.34 2.34 0 0 1 4.021 13.915A2.34 2.34 0 0 0 4.021 10.084A2.34 2.34 0 0 1 6.35 6.051A2.34 2.34 0 0 0 9.669 4.136M9 12A3 3 0 1 0 15 12A3 3 0 1 0 9 12Z";
    pub const UPDATE: &str = "M12 17L12 3M6 11L12 17L18 11M19 21L5 21";
    pub const RESTART: &str = "M21 12A9 9 0 1 1 12 3C14.52 3 16.93 4 18.74 5.74L21 8M21 3L21 8L16 8";
    pub const POWER: &str = "M12 2L12 12M18.4 6.6A9 9 0 1 1 5.63 6.64";
    pub const BOOT: &str = "M10 17L15 12L10 7M15 12L3 12M15 3L19 3A2 2 0 0 1 21 5L21 19A2 2 0 0 1 19 21L15 21";
    pub const MAGNIFY: &str = "M3 11A8 8 0 1 0 19 11A8 8 0 1 0 3 11ZM21 21L16.65 16.65M11 8L11 14M8 11L14 11";
    pub const CHECK: &str = "M20 6L9 17L4 12";
    #[allow(dead_code)]
    pub const BAR: &str = "M4 5h16v3H4zM7 19h10";
    #[allow(dead_code)]
    pub const DOWNLOAD: &str = "M12 10v6M9 13l3 3 3-3";
    pub const TRAY: &str = "M5 3L19 3A2 2 0 0 1 21 5L21 19A2 2 0 0 1 19 21L5 21A2 2 0 0 1 3 19L3 5A2 2 0 0 1 5 3ZM3 15L21 15M9 10L12 7L15 10";
    pub const COPY: &str = "M10 8L20 8A2 2 0 0 1 22 10L22 20A2 2 0 0 1 20 22L10 22A2 2 0 0 1 8 20L8 10A2 2 0 0 1 10 8ZM4 16C2.9 16 2 15.1 2 14L2 4C2 2.9 2.9 2 4 2L14 2C15.1 2 16 2.9 16 4";
}

/// Room around the card for its shadow (DIPs).
const MARGIN: f32 = 24.0;
/// GlassMenu's default width.
pub const WIDTH: f32 = 264.0;
const ARROW: &str = "M9 18L15 12L9 6";
const WHITE: Rgba = Rgba(255, 255, 255, 255);
const WHITE_SUB: Rgba = Rgba(255, 255, 255, 200);
const DANGER_BG: Rgba = Rgba(0xDC, 0x26, 0x26, 255);

/// Where the card goes relative to the anchor (GlassMenu.Open's `above` and `alignRight`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum At {
    /// Its top at edge_y, starting 24 DIPs left of anchor_x (menus from the top bar).
    Below,
    /// Its top at edge_y, its right edge at anchor_x (cards from the bar's right end).
    BelowRight,
    /// Its bottom at edge_y, centred on anchor_x (menus from the dock).
    Above,
}

/// Things in a menu that aren't rows (GlassMenu.AddContent): the Background apps card's grid, a list.
pub trait Content {
    /// Its height for the card's inner width `w` (DIPs). Asked every pass; call `relayout()` when it changes.
    fn height(&mut self, w: f32) -> f32;
    /// Draw it and handle its input at (x, y), w × h, in the menu's panel (DIPs).
    fn ui(&mut self, ui: &mut Ui, x: f32, y: f32, w: f32, h: f32, menu: &MenuHandle);
}

/// Custom content of a fixed height, drawn by a closure.
#[allow(dead_code)]
struct Fixed<F> { h: f32, f: F }

impl<F: FnMut(&mut Ui, f32, f32, f32, f32, &MenuHandle)> Content for Fixed<F> {
    fn height(&mut self, _w: f32) -> f32 { self.h }
    fn ui(&mut self, ui: &mut Ui, x: f32, y: f32, w: f32, h: f32, menu: &MenuHandle) { (self.f)(ui, x, y, w, h, menu) }
}

enum Lead { Line { d: String, size: f32, thick: f32 }, Image(Rc<Icon>) }
enum Trail { Key(String), Arrow, Switch }
enum Act {
    Pick(Option<Box<dyn FnOnce()>>),
    Sub { fill: Rc<dyn Fn(&mut Menu)>, width: f32 },
    Toggle { on: bool, set: Rc<RefCell<Box<dyn FnMut(bool)>>> },
}

/// A row of a menu, as `item`, `choice`, `toggle`, `sub` and `image_item` add it: change it with these.
pub struct Row {
    text: String,
    note: Option<String>,
    lead: Option<Lead>,
    trail: Option<Trail>,
    danger: bool,
    enabled: bool,
    act: Act,
}

impl Row {
    /// A dimmed shortcut on the right ("Ctrl+C").
    pub fn key(&mut self, k: &str) -> &mut Row { self.trail = Some(Trail::Key(k.into())); self }
    /// A second, smaller line under the text.
    pub fn note(&mut self, n: &str) -> &mut Row { self.note = if n.is_empty() { None } else { Some(n.into()) }; self }
    /// Red, for things that can't be undone.
    pub fn danger(&mut self) -> &mut Row { self.danger = true; self }
    /// Greyed out and can't be picked.
    pub fn enabled(&mut self, on: bool) -> &mut Row { self.enabled = on; self }
    /// The width of the menu a `sub` row opens (264 by default).
    pub fn sub_width(&mut self, w: f32) -> &mut Row { if let Act::Sub { width, .. } = &mut self.act { *width = w; } self }
}

enum Pic {
    Icon(Rc<Icon>),
    Tile { bg: Rgba, glyph: Option<String>, color: Rgba },
    Draw { w: f32, h: f32, f: Box<dyn Fn(&Canvas, f32, f32)> },
}

impl Pic {
    fn size(&self) -> (f32, f32) { match self { Pic::Draw { w, h, .. } => (*w, *h), _ => (30.0, 30.0) } }
}

enum Elem {
    /// `note` can be changed while the menu is open (`header_pic_live`), then `relayout`.
    Header { pic: Pic, title: String, note: Rc<RefCell<String>> },
    Separator,
    Heading(String),
    Row(Row),
    Custom(Box<dyn Content>),
}

/// What a menu and the code around it share while it's open.
struct Shared {
    panel: Cell<Option<Panel>>,
    shown: Cell<bool>,
    closing: Cell<bool>,
    parent: RefCell<Weak<Shared>>,
    child: RefCell<Option<Rc<Shared>>>,
    /// The parent's row this submenu opened from.
    from_row: Cell<Option<usize>>,
    opening_sub: Cell<Option<usize>>,
    hold_until: Cell<Instant>,
    card_px: Cell<RECT>,
    quiet: Cell<bool>,
    keeps_parent: Cell<bool>,
    hosts_menus: Cell<bool>,
    level: Cell<Level>,
    closed: RefCell<Vec<Box<dyn FnOnce()>>>,
    raised: Cell<bool>,
    /// The row under the pointer (IsMouseOver), for the submenu's timer.
    pointer_row: Cell<Option<usize>>,
    /// The submenu timer fired for this row: open it in the next pass.
    want_sub: Cell<Option<usize>>,
    smooth: Cell<bool>,
}

impl Shared {
    fn new() -> Rc<Shared> {
        Rc::new(Shared {
            panel: Cell::new(None), shown: Cell::new(false), closing: Cell::new(false), parent: RefCell::new(Weak::new()),
            child: RefCell::new(None), from_row: Cell::new(None), opening_sub: Cell::new(None), hold_until: Cell::new(Instant::now()),
            card_px: Cell::new(RECT::default()), quiet: Cell::new(false), keeps_parent: Cell::new(false), hosts_menus: Cell::new(false),
            level: Cell::new(Level::Off), closed: RefCell::new(Vec::new()), raised: Cell::new(false), pointer_row: Cell::new(None),
            want_sub: Cell::new(None), smooth: Cell::new(false),
        })
    }
}

thread_local! {
    /// GlassMenu.Current: the menu opened last that's still open.
    static CURRENT: RefCell<Option<Rc<Shared>>> = const { RefCell::new(None) };
    /// Every open menu, for the mouse hook.
    static OPEN: RefCell<Vec<Rc<Shared>>> = const { RefCell::new(Vec::new()) };
    static HOOK: Cell<Option<HHOOK>> = const { Cell::new(None) };
}

/// Draw every open menu again: the theme changed while they were open (Windows' dark mode, switched from the
/// Control Center's own tile, say).
pub fn redraw_open() {
    let open: Vec<Rc<Shared>> = OPEN.with(|o| o.borrow().clone());
    for m in open { if let Some(p) = m.panel.get() { p.invalidate(); } }
}

/// A menu that's open (or about to be): close it, keep it open a moment, resize it. Cheap to clone.
#[derive(Clone)]
pub struct MenuHandle(Rc<Shared>);

impl PartialEq for MenuHandle { fn eq(&self, o: &Self) -> bool { Rc::ptr_eq(&self.0, &o.0) } }

#[allow(dead_code)] // the menu API every part uses
impl MenuHandle {
    /// Close it (and its submenus); it shrinks away for a moment after.
    pub fn close(&self) { close_menu(&self.0); }
    /// Open and not closing.
    pub fn is_open(&self) -> bool { self.0.panel.get().is_some() && !self.0.closing.get() }
    /// Stay open for a moment even if another window takes the focus (an app's own menu opening).
    pub fn hold_open(&self, time: Duration) { self.0.hold_until.set(Instant::now() + time); }
    /// The content changed size: resize the card, keeping it where it hangs from.
    pub fn relayout(&self) { if let Some(p) = self.0.panel.get() { p.invalidate(); } }
    /// As `relayout`, but the card's height glides to the new one (cards hanging from the bar, Motion Full).
    pub fn relayout_smooth(&self) { self.0.smooth.set(true); self.relayout(); }
    /// The card's place on screen, in pixels.
    pub fn card_px(&self) -> RECT { self.0.card_px.get() }
    /// Run `f` as the menu starts to close (it may still be shrinking away for a moment after).
    pub fn on_closed(&self, f: impl FnOnce() + 'static) {
        if self.0.raised.get() { later(f); } else { self.0.closed.borrow_mut().push(Box::new(f)); }
    }
    /// A menu that stays open under menus opened from it (GlassMenu.HostsMenus).
    pub fn set_hosts_menus(&self, on: bool) { self.0.hosts_menus.set(on); }
    /// Its panel (while it's open).
    pub fn panel(&self) -> Option<Panel> { self.0.panel.get() }
    pub fn parent(&self) -> Option<MenuHandle> { self.0.parent.borrow().upgrade().map(MenuHandle) }
    pub fn child(&self) -> Option<MenuHandle> { self.0.child.borrow().clone().map(MenuHandle) }
}

/// The menu opened last that's still open (GlassMenu.Current).
pub fn current() -> Option<MenuHandle> { CURRENT.with(|c| c.borrow().clone()).map(MenuHandle) }

fn is_current(sh: &Rc<Shared>) -> bool { CURRENT.with(|c| c.borrow().as_ref().map(|c| Rc::ptr_eq(c, sh)).unwrap_or(false)) }
fn set_current(sh: Option<Rc<Shared>>) { CURRENT.with(|c| *c.borrow_mut() = sh); }

/// C#'s Math.Round (to even) for pixels.
fn px(v: f32) -> i32 { (v as f64).round_ties_even() as i32 }
/// WPF's layout rounding: to whole device pixels at scale k.
fn snap(v: f32, k: f32) -> f32 { ((v * k) as f64).round_ties_even() as f32 / k }

fn style(size: f32, weight: Weight, max_w: Option<f32>) -> TextStyle {
    TextStyle { size, weight, max_w: max_w.map(|w| w.max(0.0)), ..Default::default() }
}

/// A menu being built. See the top of this file.
pub struct Menu {
    sh: Rc<Shared>,
    width: f32,
    elems: Vec<Elem>,
    scale: Option<f32>,
    t: Rc<Theme>,
    blur: bool,
}

impl Default for Menu { fn default() -> Self { Menu::new() } }

#[allow(dead_code)]
impl Menu {
    pub fn new() -> Menu { Menu::with_width(WIDTH) }

    pub fn with_width(width: f32) -> Menu {
        Menu { sh: Shared::new(), width, elems: Vec::new(), scale: None, t: super::theme(), blur: super::settings().blur }
    }

    /// Its handle, before it's open (to hand to the actions).
    pub fn handle(&self) -> MenuHandle { MenuHandle(self.sh.clone()) }

    /// A card that appears on its own (the update offer): it doesn't take the keyboard from the app you're in, and
    /// clicking anywhere else puts it away.
    pub fn quiet(&mut self) -> &mut Menu { self.sh.quiet.set(true); self }
    /// A submenu whose choices act on the card it opened over (the Control Center's tile menu): picking one leaves
    /// that card open.
    pub fn keeps_parent(&mut self) -> &mut Menu { self.sh.keeps_parent.set(true); self }
    /// A menu that stays open under menus opened from it (the Background apps card: right-click an app there and its
    /// menu opens on top, with the card still behind it).
    pub fn hosts_menus(&mut self) -> &mut Menu { self.sh.hosts_menus.set(true); self }
    /// The DPI scale to lay it out at (the owner's); by default the monitor's at the anchor.
    pub fn scale(&mut self, s: f32) -> &mut Menu { self.scale = Some(s); self }
    /// Stay open for a moment even if another window takes the focus.
    pub fn hold_open(&mut self, time: Duration) -> &mut Menu { self.handle().hold_open(time); self }
    pub fn is_empty(&self) -> bool { self.elems.is_empty() }

    // ───────────────────────── building ─────────────────────────

    /// The top of the menu: the app's icon, its name and a short status.
    pub fn header_icon(&mut self, icon: Rc<Icon>, title: &str, note: &str) {
        self.elems.push(Elem::Header { pic: Pic::Icon(icon), title: title.into(), note: Rc::new(RefCell::new(note.into())) });
    }

    /// The top of the menu with a coloured tile (the accent by default) with a line drawing in it (white by default).
    pub fn header_tile(&mut self, tile: Option<Rgba>, glyph: Option<&str>, title: &str, note: &str, glyph_color: Option<Rgba>) {
        let pic = Pic::Tile { bg: tile.unwrap_or(self.t.accent), glyph: glyph.map(Into::into), color: glyph_color.unwrap_or(WHITE) };
        self.elems.push(Elem::Header { pic, title: title.into(), note: Rc::new(RefCell::new(note.into())) });
    }

    /// The top of the menu with a picture of its own, w × h DIPs, drawn by `draw(canvas, x, y)` (BarDock's logo:
    /// `header_pic(30.0, 30.0, |c, x, y| draw_logo(c, x, y, 30.0), ..)`).
    pub fn header_pic(&mut self, w: f32, h: f32, draw: impl Fn(&Canvas, f32, f32) + 'static, title: &str, note: &str) {
        self.elems.push(Elem::Header { pic: Pic::Draw { w, h, f: Box::new(draw) }, title: title.into(), note: Rc::new(RefCell::new(note.into())) });
    }

    /// As `header_pic`, with a note the caller changes while the menu is open (then `MenuHandle::relayout`).
    pub fn header_pic_live(&mut self, w: f32, h: f32, draw: impl Fn(&Canvas, f32, f32) + 'static, title: &str, note: Rc<RefCell<String>>) {
        self.elems.push(Elem::Header { pic: Pic::Draw { w, h, f: Box::new(draw) }, title: title.into(), note });
    }

    /// A line (only after something).
    pub fn separator(&mut self) {
        if self.elems.is_empty() { return; }
        self.elems.push(Elem::Separator);
    }

    /// A small grey heading over a group of choices (Caption).
    pub fn heading(&mut self, text: &str) { self.elems.push(Elem::Heading(text.into())); }

    fn row(&mut self, text: &str, lead: Option<Lead>, trail: Option<Trail>, act: Act) -> &mut Row {
        self.elems.push(Elem::Row(Row { text: text.into(), note: None, lead, trail, danger: false, enabled: true, act }));
        match self.elems.last_mut() { Some(Elem::Row(r)) => r, _ => unreachable!() }
    }

    fn line(icon: Option<&str>) -> Option<Lead> { icon.map(|d| Lead::Line { d: d.into(), size: 16.0, thick: 1.7 }) }

    /// A normal row (a line icon from `icons` or theme::icons_data). The menu closes, then `act` runs.
    pub fn item(&mut self, text: &str, icon: Option<&str>, act: impl FnOnce() + 'static) -> &mut Row {
        self.row(text, Menu::line(icon), None, Act::Pick(Some(Box::new(act))))
    }

    /// A row with a picture (an app's or a file's icon) instead of a line icon.
    pub fn image_item(&mut self, text: &str, image: Option<Rc<Icon>>, act: impl FnOnce() + 'static) -> &mut Row {
        self.row(text, image.map(Lead::Image), None, Act::Pick(Some(Box::new(act))))
    }

    /// A row that opens a menu beside it, under the pointer after a moment (200 ms) or on a click. `fill` fills that
    /// menu each time it opens.
    pub fn sub(&mut self, text: &str, icon: Option<&str>, fill: impl Fn(&mut Menu) + 'static) -> &mut Row {
        self.row(text, Menu::line(icon), Some(Trail::Arrow), Act::Sub { fill: Rc::new(fill), width: WIDTH })
    }

    /// One of several choices; the current one gets a tick (Radio).
    pub fn choice(&mut self, text: &str, on: bool, act: impl FnOnce() + 'static) -> &mut Row {
        let lead = on.then(|| Lead::Line { d: icons::CHECK.into(), size: 14.0, thick: 2.4 });
        self.row(text, lead, None, Act::Pick(Some(Box::new(act))))
    }

    /// An on/off setting with a switch. It flips in place, `set` gets the new state, and the menu stays open.
    pub fn toggle(&mut self, text: &str, icon: Option<&str>, on: bool, set: impl FnMut(bool) + 'static) -> &mut Row {
        let set: Box<dyn FnMut(bool)> = Box::new(set);
        self.row(text, Menu::line(icon), Some(Trail::Switch), Act::Toggle { on, set: Rc::new(RefCell::new(set)) })
    }

    /// Put things in the menu that aren't rows (AddContent). They span the card's inner width.
    pub fn custom(&mut self, content: impl Content + 'static) { self.elems.push(Elem::Custom(Box::new(content))); }

    /// Custom content of a fixed height, drawn by `f(ui, x, y, w, h, menu)`.
    pub fn custom_fixed(&mut self, h: f32, f: impl FnMut(&mut Ui, f32, f32, f32, f32, &MenuHandle) + 'static) {
        self.custom(Fixed { h, f });
    }

    // ───────────────────────── showing ─────────────────────────

    /// Open the menu. `anchor_x` and `edge_y` are screen pixels; see `At`.
    pub fn open(self, anchor_x: i32, edge_y: i32, at: At) -> MenuHandle { self.open_in(None, anchor_x, edge_y, at) }

    /// Open as a submenu of `parent` (a stack's List view opens its folders this way): the parent stays open under it,
    /// and clicks in either count as inside.
    pub fn open_over(self, parent: &MenuHandle, anchor_x: i32, edge_y: i32, at: At) -> MenuHandle {
        self.open_in(Some(parent.0.clone()), anchor_x, edge_y, at)
    }

    fn open_in(self, parent: Option<Rc<Shared>>, anchor_x: i32, edge_y: i32, at: At) -> MenuHandle {
        let sh = self.sh.clone();
        let link = |p: &Rc<Shared>| {
            let old = p.child.borrow_mut().take();
            if let Some(c) = old { if !Rc::ptr_eq(&c, &sh) { close_menu(&c); } }
            *sh.parent.borrow_mut() = Rc::downgrade(p);
            *p.child.borrow_mut() = Some(sh.clone());
        };
        let cur = CURRENT.with(|c| c.borrow().clone()).filter(|c| !Rc::ptr_eq(c, &sh));
        match (parent.filter(|p| !p.closing.get()), cur) {
            (Some(p), _) => link(&p),
            (None, Some(c)) if c.hosts_menus.get() && !c.closing.get() => link(&c),
            (None, Some(c)) => close_menu(&c),
            (None, None) => {}
        }
        set_current(Some(sh.clone()));

        let scale = self.scale.unwrap_or_else(|| super::scale_at(anchor_x, edge_y));
        let level = motion::current();
        sh.level.set(level);
        let g = super::gfx();
        let mut v = MenuView::new(self, anchor_x, edge_y, at, scale, level);
        let natural = v.layout(scale, &mut |s, st| {
            let mut st = st.clone();
            st.ppd = scale;
            let t = g.text_with(s, &st);
            (t.width, t.height)
        });
        v.ch = natural;
        v.room = natural;
        let (x, y, ww, wh) = v.place();
        v.origin = v.grow_origin();
        let quiet = sh.quiet.get();
        OPEN.with(|o| o.borrow_mut().push(sh.clone()));
        let panel = Panel::open(v, Opts { x, y, w: ww, h: wh, activate: !quiet, dismiss: false, anchor: None, app_window: false, title: "BarDock menu".into(), passive: false });
        sh.panel.set(panel);
        if panel.is_none() { crate::log("menu: couldn't open its window"); close_menu(&sh); }
        update_hook();
        MenuHandle(sh)
    }
}

/// Close a menu (GlassMenu.CloseMenu): its submenus go, the card it opened over gets the keyboard back, and it
/// shrinks away.
fn close_menu(sh: &Rc<Shared>) {
    if sh.closing.get() { return; }
    sh.closing.set(true);
    let child = sh.child.borrow_mut().take();
    if let Some(c) = child { close_menu(&c); }
    let parent = sh.parent.borrow().upgrade();
    if let Some(p) = parent {
        {
            let mut pc = p.child.borrow_mut();
            if pc.as_ref().map(|c| Rc::ptr_eq(c, sh)).unwrap_or(false) { *pc = None; }
        }
        if is_current(sh) { set_current(if p.closing.get() { None } else { Some(p.clone()) }); }
        // Back to the card behind, unless the focus went to another app (then the card goes too).
        later(move || {
            if p.closing.get() { return; }
            // SAFETY: takes and returns plain handles and numbers; `pid` is a local for the process id, and a window that's gone by now is only refused by Windows.
            unsafe {
                let fg = GetForegroundWindow();
                let mut pid = 0u32;
                GetWindowThreadProcessId(fg, Some(&mut pid));
                let ph = p.panel.get().map(|x| x.0);
                if pid != GetCurrentProcessId() && Instant::now() >= p.hold_until.get() { close_menu(&p); }
                else if Some(fg) != ph && !p.quiet.get() { if let Some(h) = ph { let _ = SetForegroundWindow(h); } }
            }
        });
    } else if is_current(sh) { set_current(None); }
    OPEN.with(|o| o.borrow_mut().retain(|m| !Rc::ptr_eq(m, sh)));
    update_hook();
    if !sh.raised.replace(true) {
        let fs: Vec<_> = std::mem::take(&mut *sh.closed.borrow_mut());
        for f in fs { later(f); }
    }
    if let Some(p) = sh.panel.get() {
        if sh.level.get() == Level::Off || !sh.shown.get() { p.close(); return; }
        // Shrink back into the button. Clicks go through to what's behind while it does.
        // SAFETY: `p` is this menu's own window, still open (it closes after the shrink); only its extended style bits are read and set.
        unsafe {
            let ex = GetWindowLongPtrW(p.0, GWL_EXSTYLE);
            SetWindowLongPtrW(p.0, GWL_EXSTYLE, ex | (WS_EX_TRANSPARENT.0 | WS_EX_NOACTIVATE.0) as isize);
        }
        p.invalidate();
    }
}

/// Picking something: the menu closes (and the card it opened over, unless that card keeps it), then `act` runs.
fn pick(sh: &Rc<Shared>, act: Box<dyn FnOnce()>) {
    let parent = sh.parent.borrow().upgrade();
    close_menu(sh);
    if !sh.keeps_parent.get() { if let Some(p) = parent { close_menu(&p); } }
    later(act);
}

// ───────────────────────── clicks elsewhere ─────────────────────────

fn update_hook() {
    let want = OPEN.with(|o| !o.borrow().is_empty());
    // SAFETY: `mouse_hook` matches HOOKPROC and the hook is set on this thread, which pumps messages; HOOK keeps the one handle so it's unhooked exactly once.
    unsafe {
        match (want, HOOK.get()) {
            (true, None) => {
                let h = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_hook), HINSTANCE::from(GetModuleHandleW(None).unwrap_or_default()), 0).ok();
                if h.is_none() { crate::log("menu: mouse hook failed"); }
                HOOK.set(h);
            }
            (false, Some(h)) => { let _ = UnhookWindowsHookEx(h); HOOK.set(None); }
            _ => {}
        }
    }
}

/// Only notes the click and hands it to the message loop, so it never slows the mouse down (MouseHook.cs).
unsafe extern "system" fn mouse_hook(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code >= 0 && matches!(wp.0 as u32, WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN) {
        // SAFETY: for WH_MOUSE_LL with code >= 0, lp points at the MSLLHOOKSTRUCT Windows made for this call.
        let pt = unsafe { (*(lp.0 as *const MSLLHOOKSTRUCT)).pt };
        later(move || clicked_at(pt));
        let _ = PostMessageW(HWND::default(), WM_NULL, WPARAM(0), LPARAM(0));
    }
    // SAFETY: passes on, unchanged, the arguments Windows just handed this hook.
    unsafe { CallNextHookEx(None, code, wp, lp) }
}

fn contains(r: RECT, p: POINT) -> bool { p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom }

/// A button went down somewhere: every menu that it isn't in (counting the menus opened from it) closes.
fn clicked_at(pt: POINT) {
    let all: Vec<_> = OPEN.with(|o| o.borrow().clone());
    for m in all {
        if m.closing.get() { continue; }
        let mut inside = false;
        let mut at = Some(m.clone());
        while let Some(x) = at {
            if contains(x.card_px.get(), pt) { inside = true; break; }
            at = x.child.borrow().clone();
        }
        if !inside { close_menu(&m); }
    }
}

// ───────────────────────── the view ─────────────────────────

struct MenuView {
    sh: Rc<Shared>,
    t: Rc<Theme>,
    blur: bool,
    width: f32,
    elems: Vec<Elem>,
    /// Each row's place in `elems` (GlassMenu's _rows).
    rows: Vec<usize>,
    anchor: (i32, i32),
    at: At,
    scale: f32,
    heights: Vec<f32>,
    /// The card's height as shown, and the height the window keeps room for (DIPs).
    ch: f32,
    room: f32,
    placed: Option<(f32, f32)>,
    /// Where it grows from and shrinks into (window DIPs).
    origin: (f32, f32),
    hi: Option<usize>,
    ptr_row: Option<usize>,
    level: Level,
    opened: Option<Instant>,
    closing_at: Option<Instant>,
    settled: bool,
    g_scale: f32,
    g_opacity: f32,
    b_opacity: f32,
    from_scale: f32,
    from_opacity: f32,
    morph: Option<(f32, f32, Instant)>,
    morph_now: Option<f32>,
    shadow: Option<([f32; 5], ID2D1Bitmap)>,
    sub_timer: usize,
}

impl MenuView {
    fn new(m: Menu, ax: i32, ey: i32, at: At, scale: f32, level: Level) -> MenuView {
        let rows = m.elems.iter().enumerate().filter(|(_, e)| matches!(e, Elem::Row(_))).map(|(i, _)| i).collect();
        let (g_scale, g_opacity) = match level { Level::Full => (motion::GROW_FROM, 0.0), Level::Reduced => (1.0, 0.0), Level::Off => (1.0, 1.0) };
        MenuView {
            sh: m.sh, t: m.t, blur: m.blur, width: m.width, elems: m.elems, rows, anchor: (ax, ey), at, scale, heights: Vec::new(),
            ch: 0.0, room: 0.0, placed: None, origin: (0.0, 0.0), hi: None, ptr_row: None, level, opened: None, closing_at: None,
            settled: level != Level::Full, g_scale, g_opacity, b_opacity: g_opacity, from_scale: g_scale, from_opacity: g_opacity,
            morph: None, morph_now: None, shadow: None, sub_timer: 0,
        }
    }

    fn red(&self) -> Rgba { if self.t.fg.0 > 128 { Rgba(0xF8, 0x71, 0x71, 255) } else { DANGER_BG } }

    /// The trailing element's size.
    fn trail_size(tr: &Trail, k: f32, m: &mut dyn FnMut(&str, &TextStyle) -> (f32, f32)) -> (f32, f32) {
        match tr {
            Trail::Key(s) => { let (w, h) = m(s, &style(12.0, Weight::Normal, None)); (snap(w, k), snap(h, k)) }
            Trail::Arrow => (12.0, 12.0),
            Trail::Switch => (28.0, 16.0),
        }
    }

    /// The row's grid: its height and the label column's height.
    fn row_grid(row: &Row, k: f32, m: &mut dyn FnMut(&str, &TextStyle) -> (f32, f32)) -> (f32, f32) {
        let mut col = snap(m(&row.text, &style(13.0, Weight::Normal, None)).1, k);
        if let Some(n) = &row.note { col += 1.0 + snap(m(n, &style(11.0, Weight::Normal, None)).1, k); }
        let lead = if row.lead.is_some() { 18.0 } else { 0.0 };
        let trail = row.trail.as_ref().map(|t| MenuView::trail_size(t, k, m).1).unwrap_or(0.0);
        (col.max(lead).max(trail), col)
    }

    /// Every element's height, and the card's natural height (GlassMenu.NaturalHeight), in DIPs.
    fn layout(&mut self, k: f32, m: &mut dyn FnMut(&str, &TextStyle) -> (f32, f32)) -> f32 {
        let iw = self.width - 12.0;
        let mut hs = Vec::with_capacity(self.elems.len());
        for e in self.elems.iter_mut() {
            let h = match e {
                Elem::Header { pic, title, note } => {
                    let note = note.borrow();
                    let mut col = snap(m(title, &style(13.0, Weight::Semibold, None)).1, k);
                    if !note.is_empty() { col += 1.0 + snap(m(&note, &style(11.0, Weight::Normal, None)).1, k); }
                    6.0 + col.max(pic.size().1) + 8.0
                }
                Elem::Separator => 9.0,
                Elem::Heading(s) => 6.0 + snap(m(s, &style(11.0, Weight::Semibold, None)).1, k) + 3.0,
                Elem::Row(r) => (MenuView::row_grid(r, k, m).0 + 8.0).max(28.0),
                Elem::Custom(c) => snap(c.height(iw), k),
            };
            hs.push(h);
        }
        let total: f32 = 12.0 + hs.iter().sum::<f32>();
        self.heights = hs;
        total.ceil()
    }

    /// Where the window goes (GlassMenu.Layout): (x, y) in pixels, (w, h) in DIPs. Sets the card's place on screen.
    fn place(&self) -> (i32, i32, f32, f32) {
        let k = self.scale;
        let (cw, ch, room) = (self.width, self.ch, self.room);
        let (ww, wh) = (cw + 2.0 * MARGIN, room + 2.0 * MARGIN);
        let m = px(MARGIN * k);
        let (cwpx, chpx, roompx) = (px(cw * k), px(ch * k), px(room * k));
        let (ax, ey) = self.anchor;
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(MonitorFromPoint(POINT { x: ax, y: ey }, MONITOR_DEFAULTTONEAREST), &mut mi);
        let mon = mi.rcMonitor;
        let gap = px(8.0 * k);
        let mut card_x = match self.at { At::Above => ax - cwpx / 2, At::BelowRight => ax - cwpx, At::Below => ax - px(24.0 * k) };
        card_x = card_x.clamp(mon.left + gap, (mon.left + gap).max(mon.right - cwpx - gap));
        let mut card_y = if self.at == At::Above { ey - chpx } else { ey };
        card_y = card_y.clamp(mon.top + gap, (mon.top + gap).max(mon.bottom - roompx - gap));
        self.sh.card_px.set(RECT { left: card_x, top: card_y, right: card_x + cwpx, bottom: card_y + chpx });
        (card_x - m, card_y - m, ww, wh)
    }

    /// The point the card grows from and shrinks back into: the pointer (where the button was clicked), moved onto
    /// the card's edge that faces it. A card that pops up on its own grows from where it hangs.
    fn grow_origin(&self) -> (f32, f32) {
        let c = self.sh.card_px.get();
        let above = self.at == At::Above;
        let mut p = POINT::default();
        let (mut x, mut y);
        if self.sh.quiet.get() || GetCursorPos(&mut p).is_err() {
            x = if self.at == At::BelowRight { c.right } else if above { (c.left + c.right) / 2 } else { self.anchor.0 };
            y = if above { c.bottom } else { c.top };
        } else {
            x = p.x;
            y = p.y;
            if self.sh.parent.borrow().upgrade().is_none() { y = if above { c.bottom } else { c.top }; }
        }
        x = x.clamp(c.left, c.right.max(c.left));
        y = y.clamp(c.top, c.bottom.max(c.top));
        let m = MARGIN * self.scale;
        ((x - c.left) as f32 / self.scale + m / self.scale, (y - c.top) as f32 / self.scale + m / self.scale)
    }

    /// The card's height this pass: its natural one, or on the way to it (RelayoutSmooth). Moves and sizes the window.
    fn update_height(&mut self, ui: &mut Ui, natural: f32, now: Instant) {
        if self.sh.smooth.replace(false) && !self.sh.closing.get() && self.level == Level::Full && self.at != At::Above {
            let from = self.morph_now.unwrap_or(self.ch);
            if (natural - from).abs() < 1.0 { self.morph = None; self.morph_now = None; }
            else { self.morph = Some((from, natural, now)); self.morph_now = Some(from); }
        }
        let (mut ch, mut room) = (natural, natural);
        if let Some((a, b, t0)) = self.morph {
            let p = motion::progress((now - t0).as_secs_f32() * 1000.0, 300.0, 0.0);
            let v = a + (b - a) * motion::ease(p);
            if p >= 1.0 || self.sh.closing.get() { self.morph = None; self.morph_now = None; }
            else { self.morph_now = Some(v); ch = v.ceil(); room = a.max(b).ceil(); ui.animate(); }
        }
        self.ch = ch;
        self.room = room;
        if self.placed != Some((ch, room)) {
            self.placed = Some((ch, room));
            let (x, y, ww, wh) = self.place();
            ui.set_size(ww, wh);
            ui.move_to(x, y);
        }
    }

    /// The opening or closing animation at this moment; true while it goes on.
    fn step_motion(&mut self, now: Instant) -> bool {
        let full = self.level == Level::Full;
        if let Some(c0) = self.closing_at {
            let e = (now - c0).as_secs_f32() * 1000.0;
            let more = match self.level {
                Level::Full => {
                    self.g_scale = self.from_scale - (self.from_scale - motion::GROW_FROM) * motion::shrink(motion::progress(e, motion::SHRINK_MS, 0.0));
                    self.g_opacity = self.from_opacity * (1.0 - motion::out(motion::progress(e, motion::FADE_OUT_MS, motion::FADE_OUT_DELAY_MS)));
                    e < motion::SHRINK_MS.max(motion::FADE_OUT_DELAY_MS + motion::FADE_OUT_MS)
                }
                Level::Reduced => {
                    self.g_opacity = self.from_opacity * (1.0 - motion::out(motion::progress(e, motion::REDUCED_OUT_MS, 0.0)));
                    e < motion::REDUCED_OUT_MS
                }
                Level::Off => false,
            };
            // The blur goes first when closing (Windows draws it a frame or two before the card).
            self.b_opacity = if full { self.b_opacity.min(self.g_opacity * (1.0 - motion::progress(e, 70.0, 0.0))) } else { self.g_opacity };
            return more;
        }
        if self.settled { return false; }
        let e = (now - self.opened.unwrap_or(now)).as_secs_f32() * 1000.0;
        let more = if full {
            self.g_scale = motion::GROW_FROM + (1.0 - motion::GROW_FROM) * motion::grow(motion::progress(e, motion::GROW_MS, 0.0));
            self.g_opacity = motion::ease(motion::progress(e, motion::FADE_IN_MS, 0.0));
            // The blur comes in once the card is nearly full size.
            self.b_opacity = self.g_opacity * motion::ease(motion::progress(e, 140.0, motion::GROW_MS * 0.4));
            e < motion::GROW_MS
        } else {
            self.g_opacity = motion::ease(motion::progress(e, motion::REDUCED_IN_MS, 0.0));
            self.b_opacity = self.g_opacity;
            e < motion::REDUCED_IN_MS
        };
        if !more { self.settled = true; self.g_scale = 1.0; self.g_opacity = 1.0; self.b_opacity = 1.0; }
        more
    }

    /// The rows' ripple as the menu opens (Motion Full): element i's opacity and vertical offset.
    fn ripple(&self, i: usize, e: f32) -> (f32, f32) {
        if self.level != Level::Full { return (1.0, 0.0); }
        let n = self.elems.len();
        let above = self.at == At::Above;
        let j = if above { n - 1 - i } else { i };
        let delay = motion::ROW_DELAY_MS + j as f32 * motion::ROW_STEP_MS;
        let dist = if above { motion::ROW_DISTANCE } else { -motion::ROW_DISTANCE };
        let f = motion::progress(e, motion::ROW_FADE_MS, delay);
        let mv = motion::progress(e, motion::ROW_MOVE_MS, delay);
        (motion::ease(f), dist * (1.0 - motion::ease(mv)))
    }

    fn ripple_end(&self) -> f32 {
        if self.level != Level::Full || self.elems.is_empty() { return 0.0; }
        motion::ROW_DELAY_MS + (self.elems.len() - 1) as f32 * motion::ROW_STEP_MS + motion::ROW_FADE_MS.max(motion::ROW_MOVE_MS)
    }

    fn set_highlight(&mut self, idx: Option<usize>) {
        if self.hi == idx { return; }
        // On to another row: a submenu opened from a different row goes.
        if let Some(i) = idx {
            let c = self.sh.child.borrow().clone();
            if let Some(c) = c { if c.from_row.get().map(|r| r != i).unwrap_or(false) { close_menu(&c); } }
        }
        self.hi = idx;
    }

    fn row(&self, n: usize) -> Option<&Row> { match self.elems.get(*self.rows.get(n)?) { Some(Elem::Row(r)) => Some(r), _ => None } }

    fn move_hi(&mut self, dir: i32) {
        let n = self.rows.len() as i32;
        if n == 0 { return; }
        let mut i = self.hi.map(|h| h as i32).unwrap_or(-1);
        for step in 0..n {
            i = (i + dir + n) % n;
            if self.hi.is_none() && dir < 0 && step == 0 { i = n - 1; }
            if self.row(i as usize).map(|r| r.enabled).unwrap_or(false) { self.set_highlight(Some(i as usize)); return; }
        }
    }

    fn invoke(&mut self, n: usize) {
        let Some(&ei) = self.rows.get(n) else { return };
        let Some(Elem::Row(row)) = self.elems.get_mut(ei) else { return };
        match &mut row.act {
            Act::Pick(a) => { if let Some(f) = a.take() { pick(&self.sh, f); } }
            Act::Sub { .. } => self.open_sub(n),
            Act::Toggle { on, set } => {
                *on = !*on;
                let (v, set) = (*on, set.clone());
                later(move || {
                    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| (set.borrow_mut())(v)));
                    if r.is_err() { crate::log("menu toggle: failed"); }
                });
            }
        }
    }

    /// The card's top to the row's top (DIPs).
    fn row_y(&self, n: usize) -> f32 {
        let ei = self.rows[n];
        6.0 + self.heights.iter().take(ei).sum::<f32>()
    }

    fn open_sub(&mut self, n: usize) {
        let sh = self.sh.clone();
        if sh.closing.get() || sh.opening_sub.get() == Some(n) { return; }
        if let Some(c) = sh.child.borrow().as_ref() { if c.from_row.get() == Some(n) && !c.closing.get() { return; } }
        let old = sh.child.borrow_mut().take();
        if let Some(c) = old { close_menu(&c); }
        let Some(Elem::Row(Row { act: Act::Sub { fill, width }, .. })) = self.elems.get(self.rows[n]) else { return };
        let (fill, width) = (fill.clone(), *width);
        let k = self.scale;
        // Its first row level with this one, just right of this card (open starts a card 24 px left of the anchor).
        let card = sh.card_px.get();
        let x = card.right + px((24.0 + 3.0) * k);
        let y = card.top + px((self.row_y(n) - 6.0) * k);
        sh.opening_sub.set(Some(n));
        later(move || {
            sh.opening_sub.set(None);
            if sh.closing.get() { return; }
            let mut m = Menu::with_width(width);
            m.sh.from_row.set(Some(n));
            m.scale = Some(k);
            fill(&mut m);
            m.open_over(&MenuHandle(sh.clone()), x, y, At::Below);
        });
    }

    fn start_sub_timer(&mut self, n: usize) {
        super::cancel_after(self.sub_timer);
        let w = Rc::downgrade(&self.sh);
        self.sub_timer = super::after(200, move || {
            let Some(sh) = w.upgrade() else { return };
            if sh.pointer_row.get() == Some(n) && !sh.closing.get() {
                sh.want_sub.set(Some(n));
                if let Some(p) = sh.panel.get() { p.invalidate(); }
            }
        });
    }

    /// Input: the pointer moving over rows, clicks, keys, the window losing the keyboard.
    fn input(&mut self, ui: &mut Ui) {
        let x0 = MARGIN + 6.0;
        let iw = self.width - 12.0;
        let mut y = MARGIN + 6.0;
        let mut rects = Vec::with_capacity(self.rows.len());
        let mut over = None;
        for (i, h) in self.heights.clone().into_iter().enumerate() {
            if let Elem::Row(_) = self.elems[i] {
                let n = rects.len();
                if ui.hit(("menu-row", n), x0, y, iw, h).hovered { over = Some(n); }
                rects.push([x0, y, iw, h]);
            }
            y += h;
        }
        if over != self.ptr_row {
            if let Some(o) = self.ptr_row { if self.hi == Some(o) { self.set_highlight(None); } }
            if let Some(n) = over {
                let r = self.row(n).map(|r| (r.enabled, matches!(r.act, Act::Sub { .. }))).unwrap_or((false, false));
                self.set_highlight(if r.0 { Some(n) } else { None });
                if r.1 { self.start_sub_timer(n); }
            }
            self.ptr_row = over;
            self.sh.pointer_row.set(over);
        }
        if let Some(n) = self.sh.want_sub.take() { self.open_sub(n); }
        if let Some(p) = ui.st.click {
            if let Some(n) = rects.iter().position(|r| p.0 >= r[0] && p.1 >= r[1] && p.0 < r[0] + r[2] && p.1 < r[1] + r[3]) {
                if self.row(n).map(|r| r.enabled).unwrap_or(false) { self.invoke(n); }
            }
        }
        for vk in ui.keys().to_vec() {
            if self.sh.closing.get() { break; }
            match VIRTUAL_KEY(vk as u16) {
                VK_ESCAPE => close_menu(&self.sh),
                VK_DOWN => self.move_hi(1),
                VK_UP => self.move_hi(-1),
                VK_RIGHT => {
                    if let Some(h) = self.hi { if self.row(h).map(|r| matches!(r.act, Act::Sub { .. })).unwrap_or(false) { self.invoke(h); } }
                }
                VK_LEFT => {
                    if self.sh.parent.borrow().upgrade().is_some() && self.sh.from_row.get().is_some() { close_menu(&self.sh); }
                }
                VK_RETURN | VK_SPACE => { if let Some(h) = self.hi { self.invoke(h); } }
                _ => {}
            }
        }
        if ui.deactivated() && !self.sh.quiet.get() && self.sh.child.borrow().is_none() && Instant::now() >= self.sh.hold_until.get() {
            close_menu(&self.sh);
        }
    }

    // ───────────────────────── drawing ─────────────────────────

    /// The soft shadow under the card, its outline cut out (only the shadow may show, never the black shape: it
    /// would darken the glass). Drawn once per size into a bitmap.
    fn draw_shadow(&mut self, c: &Canvas, ww: f32, wh: f32) {
        let r = self.t.card_radius as f32;
        let key = [ww, wh, self.width, self.ch, r];
        if self.shadow.as_ref().map(|s| s.0 != key).unwrap_or(true) {
            self.shadow = shadow_bitmap(c, ww, wh, self.width, self.ch, r).map(|b| (key, b));
        }
        if let Some((_, b)) = &self.shadow {
            // SAFETY: the shadow bitmap was made by shadow_bitmap on this card's canvas (every UI surface draws with ui::gpu's one device); the rectangle is a local.
            unsafe {
                let dst = D2D_RECT_F { left: 0.0, top: 0.0, right: ww, bottom: wh };
                c.target().DrawBitmap(b, Some(&dst), 0.42, D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR, None);
            }
        }
    }

    fn draw_header(&self, ui: &mut Ui, pic: &Pic, title: &str, note: &str, y: f32, h: f32) {
        let k = ui.scale;
        let (dx, dy, dw, rowh) = (MARGIN + 6.0 + 8.0, y + 6.0, self.width - 12.0 - 16.0, h - 14.0);
        let (pw, ph) = pic.size();
        let (px_, py_) = (dx, dy + snap((rowh - ph) / 2.0, k));
        let c = ui.c;
        match pic {
            Pic::Icon(i) => image_uniform(c, i, px_, py_, 30.0, 30.0),
            Pic::Tile { bg, glyph, color } => {
                c.fill_round(px_, py_, 30.0, 30.0, 8.0, *bg);
                if let Some(gl) = glyph { c.line_icon(gl, px_ + 6.0, py_ + 6.0, 18.0, 1.9, *color); }
            }
            Pic::Draw { f, .. } => f(c, px_, py_),
        }
        let max_w = Some(dw - pw - 10.0);
        let tt = ui.text(title, &style(13.0, Weight::Semibold, max_w));
        let mut colh = snap(tt.height, k);
        let nt = (!note.is_empty()).then(|| ui.text(note, &style(11.0, Weight::Normal, max_w)));
        if let Some(n) = &nt { colh += 1.0 + snap(n.height, k); }
        let cx = dx + pw + 10.0;
        let cy = dy + snap((rowh - colh) / 2.0, k);
        c.text(&tt, cx, cy, self.t.fg);
        if let Some(n) = &nt { c.text(n, cx, cy + snap(tt.height, k) + 1.0, ink(self.t.sub, self.t.card_bg)); }
    }

    fn draw_row(&self, ui: &mut Ui, n: usize, row: &Row, y: f32, h: f32) {
        let k = ui.scale;
        let t = &self.t;
        let hi = self.hi == Some(n);
        let fg = if row.danger { self.red() } else { t.fg };
        let hi_bg = if row.danger { DANGER_BG } else { t.accent };
        let sub_ink = if hi { ink(WHITE_SUB, hi_bg) } else { ink(t.sub, t.card_bg) };
        let x0 = MARGIN + 6.0;
        let iw = self.width - 12.0;
        let c = ui.c;
        if hi { c.fill_round(x0, y, iw, h, 7.0, hi_bg); }
        let (gx, gy, gw, gh) = (x0 + 8.0, y + 4.0, iw - 18.0, h - 8.0);
        // The icon (or tick, or picture) in an 18 × 18 box.
        let hy = gy + snap((gh - 18.0) / 2.0, k);
        match &row.lead {
            Some(Lead::Line { d, size, thick }) => {
                let o = (18.0 - size) / 2.0;
                c.line_icon(d, gx + o, hy + o, *size, *thick, if hi { WHITE } else { fg });
            }
            Some(Lead::Image(i)) => image_uniform(c, i, gx + 1.0, hy + 1.0, 16.0, 16.0),
            None => {}
        }
        // The shortcut, the arrow or the switch on the right.
        let mut tw = 0.0;
        if let Some(tr) = &row.trail {
            let (w, th) = MenuView::trail_size(tr, k, &mut |s, st| { let x = ui.text(s, st); (x.width, x.height) });
            tw = w;
            let tx = gx + gw - w;
            let ty = gy + snap((gh - th) / 2.0, k);
            match tr {
                Trail::Key(s) => { let x = ui.text(s, &style(12.0, Weight::Normal, None)); c.text(&x, tx, ty, sub_ink); }
                Trail::Arrow => c.line_icon(ARROW, tx, ty, 12.0, 2.0, if hi { WHITE } else { t.sub }),
                Trail::Switch => {
                    let on = matches!(row.act, Act::Toggle { on: true, .. });
                    let target = if on { 1.0 } else { 0.0 };
                    let kn = ui.tween(("menu-knob", n), target, target, 160, Ease::CubicOut);
                    let bg = if on { t.accent } else { Theme::with_alpha(t.fg, 0.25) };
                    c.fill_round(tx + 1.0, ty + 1.0, 26.0, 14.0, 7.5, bg);
                    if hi { c.stroke_round(tx, ty, 28.0, 16.0, 8.5, 1.0, Rgba(255, 255, 255, 140)); }
                    c.fill_ellipse(tx + 3.0 + 12.0 * kn + 6.0, ty + 2.0 + 6.0, 6.0, 6.0, WHITE);
                }
            }
        }
        // The text, and the note under it.
        let max_w = Some(gw - 18.0 - tw - 20.0);
        let lt = ui.text(&row.text, &style(13.0, Weight::Normal, max_w));
        let mut colh = snap(lt.height, k);
        let nt = row.note.as_ref().map(|s| ui.text(s, &style(11.0, Weight::Normal, max_w)));
        if let Some(x) = &nt { colh += 1.0 + snap(x.height, k); }
        let (lx, ly) = (gx + 18.0 + 10.0, gy + snap((gh - colh) / 2.0, k));
        c.text(&lt, lx, ly, if hi { WHITE } else { fg });
        if let Some(x) = &nt { c.text(x, lx, ly + snap(lt.height, k) + 1.0, sub_ink); }
    }

    fn draw_elem(&mut self, ui: &mut Ui, i: usize, y: f32, h: f32, handle: &MenuHandle) {
        let x0 = MARGIN + 6.0;
        let iw = self.width - 12.0;
        // Take the element out while it's drawn (custom content needs `&mut`).
        let mut e = std::mem::replace(&mut self.elems[i], Elem::Separator);
        match &mut e {
            Elem::Header { pic, title, note } => { let note = note.borrow().clone(); self.draw_header(ui, pic, title, &note, y, h) }
            Elem::Separator => ui.c.fill_rect(x0 + 8.0, y + 4.0, iw - 16.0, 1.0, self.t.line),
            Elem::Heading(s) => { let tt = ui.text(s, &style(11.0, Weight::Semibold, Some(iw - 46.0))); ui.c.text(&tt, x0 + 36.0, y + 6.0, ink(self.t.sub, self.t.card_bg)); }
            Elem::Row(r) => {
                let n = self.rows.iter().position(|&ei| ei == i).unwrap_or(0);
                self.draw_row(ui, n, r, y, h);
            }
            Elem::Custom(c) => c.ui(ui, x0, y, iw, h, handle),
        }
        self.elems[i] = e;
    }
}

impl View for MenuView {
    fn ui(&mut self, ui: &mut Ui) {
        let now = Instant::now();
        if self.opened.is_none() { self.opened = Some(now); }
        let k = self.scale;
        let natural = self.layout(k, &mut |s, st| { let t = ui.text(s, st); (t.width, t.height) });
        self.update_height(ui, natural, now);

        // Opening and closing.
        if self.sh.closing.get() && self.closing_at.is_none() {
            self.closing_at = Some(now);
            self.from_scale = self.g_scale;
            self.from_opacity = self.g_opacity;
        }
        let more = self.step_motion(now);
        let e = (now - self.opened.unwrap_or(now)).as_secs_f32() * 1000.0;
        let rippling = e < self.ripple_end();
        if more || rippling { ui.animate(); }
        if self.closing_at.is_some() && !more { ui.close(); return; }
        ui.visual(Visual { scale: self.g_scale, cx: self.origin.0, cy: self.origin.1, opacity: self.g_opacity, dx: 0.0, dy: 0.0 });
        // The theme in use now, not the one it opened with, or the card stays light while what's in it turns dark.
        let now_t = super::theme();
        if !Rc::ptr_eq(&now_t, &self.t) { self.t = now_t; }
        let (cw, ch) = (self.width, self.ch);
        let r = self.t.card_radius as f32;
        if self.blur {
            let rr = snap(r, k);
            ui.blur(&[BlurShape { x: MARGIN, y: MARGIN, w: cw, h: ch, r_top: rr, r_bottom: rr, opacity: self.b_opacity.clamp(0.0, 1.0) }]);
        }
        if !self.sh.closing.get() { self.input(ui); }
        if self.sh.closing.get() && self.closing_at.is_none() {
            // Something in this pass closed it: start shrinking from here.
            self.closing_at = Some(now);
            self.from_scale = self.g_scale;
            self.from_opacity = self.g_opacity;
            ui.animate();
        }

        // The shadow, the card, what's in it.
        let (ww, wh) = (cw + 2.0 * MARGIN, self.room + 2.0 * MARGIN);
        let c = ui.c;
        self.draw_shadow(c, ww, wh);
        c.fill_round(MARGIN + 1.0, MARGIN + 1.0, cw - 2.0, ch - 2.0, r - 0.5, self.t.card_bg);
        c.stroke_round(MARGIN, MARGIN, cw, ch, r + 0.5, 1.0, self.t.edge);
        let handle = MenuHandle(self.sh.clone());
        let draw_all = |me: &mut MenuView, ui: &mut Ui| {
            let mut y = MARGIN + 6.0;
            for i in 0..me.elems.len() {
                let h = me.heights[i];
                let (op, dy) = me.ripple(i, e);
                let base = match &me.elems[i] { Elem::Row(r) if !r.enabled => 0.45, _ => 1.0 };
                let op = op * base;
                if op <= 0.001 { y += h; continue; }
                if op < 0.999 || dy.abs() > 0.001 {
                    let c = ui.c;
                    c.layer(None, op, || c.offset(0.0, dy, 1.0, || me.draw_elem(ui, i, y, h, &handle)));
                } else {
                    me.draw_elem(ui, i, y, h, &handle);
                }
                y += h;
            }
        };
        if self.morph.is_some() { c.clip(MARGIN, MARGIN, cw, ch, || draw_all(self, ui)); } else { draw_all(self, ui); }
        self.sh.shown.set(true);
    }

    fn closed(&mut self) {
        super::cancel_after(self.sub_timer);
        if !self.sh.closing.get() { self.sh.panel.set(None); close_menu(&self.sh); }
        self.sh.panel.set(None);
    }
}

/// The black shape (the card, 6 in from its sides and the top, 2 from the bottom) and its DropShadowEffect (blur
/// radius 34, 10 down, opacity 1), with the card's outline cut out.
fn shadow_bitmap(c: &Canvas, ww: f32, wh: f32, cw: f32, ch: f32, r: f32) -> Option<ID2D1Bitmap> {
    // SAFETY: everything here is made from `c`'s live target (compatible targets, their bitmaps, the effect and brushes), each drawn into only between its BeginDraw and EndDraw; the property values are 4-byte locals, as FLOAT and ENUM properties are.
    unsafe {
        let rt = c.target();
        let size = D2D_SIZE_F { width: ww, height: wh };
        let shape_rt = rt.CreateCompatibleRenderTarget(Some(&size), None, None, D2D1_COMPATIBLE_RENDER_TARGET_OPTIONS_NONE).ok()?;
        shape_rt.BeginDraw();
        shape_rt.Clear(Some(&D2D1_COLOR_F::default()));
        let black = shape_rt.CreateSolidColorBrush(&Rgba(0, 0, 0, 255).d2d(), None).ok()?;
        shape_rt.FillRoundedRectangle(&rrect(MARGIN + 6.0, MARGIN + 6.0, cw - 12.0, (ch - 8.0).max(0.0), r), &black);
        shape_rt.EndDraw(None, None).ok()?;
        let shape: ID2D1Image = shape_rt.GetBitmap().ok()?.cast().ok()?;

        let out = rt.CreateCompatibleRenderTarget(Some(&size), None, None, D2D1_COMPATIBLE_RENDER_TARGET_OPTIONS_NONE).ok()?;
        let dc: ID2D1DeviceContext = out.cast().ok()?;
        out.BeginDraw();
        out.Clear(Some(&D2D1_COLOR_F::default()));
        let blur = dc.CreateEffect(&CLSID_D2D1GaussianBlur).ok()?;
        blur.SetInput(0, &shape, true);
        // WPF's blur radius is three standard deviations.
        let sd: f32 = 34.0 / 3.0;
        let _ = blur.SetValue(D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION.0 as u32, D2D1_PROPERTY_TYPE_FLOAT, &sd.to_le_bytes());
        let q = D2D1_GAUSSIANBLUR_OPTIMIZATION_QUALITY.0 as u32;
        let _ = blur.SetValue(D2D1_GAUSSIANBLUR_PROP_OPTIMIZATION.0 as u32, D2D1_PROPERTY_TYPE_ENUM, &q.to_le_bytes());
        let img = blur.GetOutput().ok()?;
        dc.DrawImage(&img, Some(&D2D_POINT_2F { x: 0.0, y: 10.0 }), None, D2D1_INTERPOLATION_MODE_LINEAR, D2D1_COMPOSITE_MODE_SOURCE_OVER);
        dc.DrawImage(&shape, None, None, D2D1_INTERPOLATION_MODE_LINEAR, D2D1_COMPOSITE_MODE_SOURCE_OVER);
        // The card's outline out.
        dc.SetPrimitiveBlend(D2D1_PRIMITIVE_BLEND_COPY);
        let clear = out.CreateSolidColorBrush(&D2D1_COLOR_F::default(), None).ok()?;
        out.FillRoundedRectangle(&rrect(MARGIN, MARGIN, cw, ch, r), &clear);
        dc.SetPrimitiveBlend(D2D1_PRIMITIVE_BLEND_SOURCE_OVER);
        out.EndDraw(None, None).ok()?;
        out.GetBitmap().ok()
    }
}

fn rrect(x: f32, y: f32, w: f32, h: f32, r: f32) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT { rect: D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + h }, radiusX: r, radiusY: r }
}

/// An icon fitted into a box keeping its shape (ImageBrush, Stretch Uniform).
fn image_uniform(c: &Canvas, icon: &Icon, x: f32, y: f32, w: f32, h: f32) {
    let (mut iw, mut ih) = (0u32, 0u32);
    // SAFETY: `icon.source()` is a live WIC bitmap, and the size goes into locals.
    unsafe { let _ = icon.source().GetSize(&mut iw, &mut ih); }
    if iw == 0 || ih == 0 { return c.bitmap_hq(icon, x, y, w, h); }
    let s = (w / iw as f32).min(h / ih as f32);
    let (dw, dh) = (iw as f32 * s, ih as f32 * s);
    c.bitmap_hq(icon, x + (w - dw) / 2.0, y + (h - dh) / 2.0, dw, dh);
}

/// BarDock's logo (Ui.Logo), `size` DIPs square with its top-left at (x, y).
pub fn draw_logo(c: &Canvas, x: f32, y: f32, size: f32) {
    let k = size / 824.0;
    let white = |a: f32| Rgba(255, 255, 255, (a * 255.0) as u8);
    let blue = Rgba(0x3B, 0x82, 0xF6, 255);
    c.offset(x, y, k, || {
        // The tile: a gradient from top to bottom.
        // SAFETY: `c.target()` is the live target being drawn, and the stops, properties and rectangle are locals.
        unsafe {
            let rt = c.target();
            let stops = [
                D2D1_GRADIENT_STOP { position: 0.0, color: Rgba(0x2A, 0x31, 0x42, 255).d2d() },
                D2D1_GRADIENT_STOP { position: 1.0, color: Rgba(0x11, 0x15, 0x1F, 255).d2d() },
            ];
            if let Ok(sc) = rt.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP) {
                let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES { startPoint: D2D_POINT_2F { x: 0.0, y: 0.0 }, endPoint: D2D_POINT_2F { x: 0.0, y: 824.0 } };
                if let Ok(b) = rt.CreateLinearGradientBrush(&props, None, &sc) {
                    rt.FillRoundedRectangle(&rrect(0.0, 0.0, 824.0, 824.0, 185.0), &b);
                }
            }
        }
        let bx = |x: f32, y: f32, w: f32, h: f32, r: f32, col: Rgba| c.fill_round(x - 100.0, y - 100.0, w, h, r, col);
        bx(200.0, 220.0, 624.0, 44.0, 22.0, white(0.9));
        bx(196.0, 672.0, 92.0, 92.0, 26.0, white(0.55));
        bx(306.0, 626.0, 138.0, 138.0, 36.0, white(0.8));
        bx(462.0, 560.0, 204.0, 204.0, 52.0, blue);
        bx(684.0, 626.0, 138.0, 138.0, 36.0, white(0.8));
        bx(550.0, 792.0, 28.0, 28.0, 14.0, blue);
    });
}

/// A cached card shadow for `card_shadow`.
pub(crate) type ShadowCache = Option<([f32; 3], ID2D1Bitmap)>;

/// The soft shadow menus have, under a card at (x, y), w × h with corners of `r` (a popup that isn't a menu).
pub(crate) fn card_shadow(c: &Canvas, x: f32, y: f32, w: f32, h: f32, r: f32, opacity: f32, cache: &mut ShadowCache) {
    let key = [w, h, r];
    if cache.as_ref().map(|s| s.0 != key).unwrap_or(true) {
        *cache = shadow_bitmap(c, w + 2.0 * MARGIN, h + 2.0 * MARGIN, w, h, r).map(|b| (key, b));
    }
    if let Some((_, b)) = cache.as_ref() {
        // SAFETY: the cached bitmap was made by shadow_bitmap on a canvas of the same device (every UI surface draws with ui::gpu's one device); the rectangle is a local.
        unsafe {
            let dst = D2D_RECT_F { left: x - MARGIN, top: y - MARGIN, right: x + w + MARGIN, bottom: y + h + MARGIN };
            c.target().DrawBitmap(b, Some(&dst), 0.42 * opacity, D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR, None);
        }
    }
}
