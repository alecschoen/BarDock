//! The Control Center (ControlCenter.cs, ControlCenterGrid.cs): the card that drops from the bar's right pill. A
//! grid of tiles (Wi-Fi, Bluetooth, Airplane mode, Do not disturb, Dark mode, Night light, the display's
//! brightness, sound, what's playing, the battery, Low power mode, a way into Settings), each in a size of its own,
//! with Edit mode to move, resize and hide them. It opens at once with what it knew last time, then reads the real
//! state in the background, and again every 2 seconds while it's open.
//!
//! The card is a `ui::menu::Menu` (GlassMenu in the C#) holding one custom element: the main page or a list.
//! `toggle(anchor)`: the bar's Control Center button. BDRS_DEMO=cc opens it on its own (`demo()`).

pub mod battery;
mod edit;
mod lists;
mod modules;
pub mod sysmon;
mod tiles;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::time::Instant;

use windows::Win32::Foundation::{POINT, RECT};

use crate::settings::Settings;
use crate::sys::audio::Device;
use crate::sys::ctl::{self, BrightSource, PowerMode, SwitchState};
use crate::sys::{self, radios, work, Output};
use crate::ui::menu::{At, Content, Menu, MenuHandle};
use crate::ui::{self, Ui};

use modules as m;
use crate::win::{GetCursorPos, GetSystemMetrics};

const WIDTH: f32 = 340.0;

/// What the card knew when it last closed, so it opens showing that instead of dots.
#[derive(Clone, Default)]
struct Last {
    wifi: SwitchState, bt: SwitchState, air: SwitchState, dnd: SwitchState, power: SwitchState,
    ssid: Option<String>,
    bt_names: Vec<String>,
    bt_names_at: Option<Instant>,
    dark: Option<bool>, night: Option<bool>,
    bright: Option<u8>,
    outputs: Vec<Device>,
    default: Option<String>,
}

thread_local! {
    static OPEN: RefCell<Option<Rc<RefCell<Cc>>>> = const { RefCell::new(None) };
    static CLOSED_AT: Cell<Option<Instant>> = const { Cell::new(None) };
    static LAST: RefCell<Last> = RefCell::new(Last::default());
}

/// The switches.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Sw { Wifi, Bt, Air, Dnd, Dark, Night, Power }

impl Sw {
    pub fn of(id: &str) -> Option<Sw> {
        Some(match id {
            "wifi" => Sw::Wifi, "bluetooth" => Sw::Bt, "airplane" => Sw::Air, "dnd" => Sw::Dnd,
            "dark" => Sw::Dark, "night" => Sw::Night, "power" => Sw::Power, _ => return None,
        })
    }
    pub fn title(self) -> &'static str {
        match self {
            Sw::Wifi => "Wi-Fi", Sw::Bt => "Bluetooth", Sw::Air => "Airplane mode", Sw::Dnd => "Do not disturb",
            Sw::Dark => "Dark mode", Sw::Night => "Night light", Sw::Power => "Low power mode",
        }
    }
    pub fn icon(self) -> (&'static str, Option<&'static str>) {
        match self {
            Sw::Wifi => (m::WIFI_ICON, None), Sw::Bt => (m::BLUETOOTH_ICON, None), Sw::Air => (m::AIRPLANE_ICON, None),
            Sw::Dnd => (m::MOON_ICON, None), Sw::Dark => (m::CONTRAST_ICON, Some(m::CONTRAST_FILL)),
            Sw::Night => (m::NIGHT_ICON, None), Sw::Power => (m::LOW_POWER_ICON, None),
        }
    }
}

/// One switch's state (ControlCenter.Tile without its drawing).
#[derive(Clone, Default)]
pub(crate) struct Tile { pub state: SwitchState, pub status: String, pub held: bool }

impl Tile {
    /// A state read from Windows (ignored while a change of ours is under way).
    fn show(&mut self, s: SwitchState, status: &str) { if !self.held { self.state = s; self.status = status.into(); } }
    /// The new state right away while it's being switched.
    fn hold(&mut self, s: SwitchState, status: &str) { self.held = true; self.state = s; self.status = status.into(); }
    fn release(&mut self) { self.held = false; }
}

/// A slider's state (ControlCenter.Slider).
#[derive(Clone, Default)]
pub(crate) struct Slider { pub value: i32, pub dragging: bool }

pub(crate) struct Cc {
    pub me: Weak<RefCell<Cc>>,
    pub menu: Option<MenuHandle>,
    pub closed: bool,
    pub scale: f32,
    pub tiles: HashMap<Sw, Tile>,
    pub display: Slider,
    pub sound: Slider,
    /// The volume as read (-1: no output), and muted.
    pub level: i32,
    pub muted: bool,
    pub outputs: Vec<Device>,
    pub default: Option<String>,
    pub outputs_open: bool,
    pub has_battery: bool,
    pub shown: Vec<String>,
    busy: bool,
    /// Counts the switches flipped here, so a reading taken before one isn't shown after it.
    toggles: u32,
    pub first_read: bool,
    bright_set_at: Option<Instant>,
    volume_set_at: Option<Instant>,
    timer: usize,
    pub editing: bool,
    pub selected: Option<String>,
    pub edit: edit::State,
    pub page: Option<lists::Page>,
    pub lists: lists::Keep,
    /// Laid out each pass: where things are.
    pub lay: tiles::Layout,
    pub media: tiles::MediaUi,
}

/// The card's one element in the menu.
struct Body(Rc<RefCell<Cc>>, f32);

impl Content for Body {
    fn height(&mut self, w: f32) -> f32 {
        // Busy (a pass started while the state is being changed): the height it had.
        if let Ok(mut c) = self.0.try_borrow_mut() { self.1 = c.height(w); }
        self.1
    }
    fn ui(&mut self, ui: &mut Ui, x: f32, y: f32, w: f32, h: f32, _menu: &MenuHandle) {
        if let Ok(mut c) = self.0.try_borrow_mut() { c.ui(ui, x, y, w, h); }
    }
}

/// Open the Control Center, or close it if it's open. `anchor` is the bar's right pill in screen pixels: the card's
/// right edge goes at `anchor.right`, its top 6 DIPs under `anchor.bottom` (TopBar's RightEdgePx and CardTopPx).
#[allow(dead_code)]
pub fn toggle(anchor: RECT) { toggle_at(anchor, false); }

/// The same, opening on the Wi-Fi networks when the lists are on (the bar's network icon).
#[allow(dead_code)]
pub fn toggle_wifi(anchor: RECT) { toggle_at(anchor, true); }

fn toggle_at(anchor: RECT, wifi_list: bool) {
    if let Some(c) = OPEN.with(|o| o.borrow().clone()) {
        let menu = c.borrow().menu.clone();
        if let Some(mh) = menu { mh.close(); }
        return;
    }
    // This click is what just closed it.
    if CLOSED_AT.with(|t| t.get()).map(|t| t.elapsed().as_millis() < 300).unwrap_or(false) { return; }
    let scale = ui::scale_at(anchor.right - 1, anchor.bottom);
    let top = anchor.bottom + (6.0 * scale).round() as i32;
    show(anchor.right, top, scale, wifi_list);
}

#[allow(dead_code)]
pub fn is_open() -> bool { OPEN.with(|o| o.borrow().is_some()) }

/// BDRS_DEMO=cc: the card where it hangs from the bar's right end on the primary screen (BDRS_DEMO_PAGE: wifi,
/// bluetooth, edit or outputs opens it that way).
#[allow(dead_code)]
pub fn demo() {
    use windows::Win32::UI::WindowsAndMessaging::SM_CXSCREEN;
    let s = ui::scale_at(0, 0);
    let w = GetSystemMetrics(SM_CXSCREEN);
    let right = w - (8.0 * s).round() as i32;
    // The floating bar's bottom (TopBar: FloatTop 5 + FloatH 30).
    let bottom = (35.0 * s).round() as i32;
    let page = std::env::var("BDRS_DEMO_PAGE").unwrap_or_default();
    toggle_at(RECT { left: right - 200, top: 0, right, bottom }, page == "wifi");
    if let Some(c) = OPEN.with(|o| o.borrow().clone()) {
        let mut c = c.borrow_mut();
        match page.as_str() {
            // After the first read, as a click on the tile's arrow would be (the nearby watch needs Bluetooth on).
            "bluetooth" => {
                let w = c.me.clone();
                ui::after(1500, move || if let Some(c) = w.upgrade() { c.borrow_mut().open_page(lists::Which::Bluetooth); });
            }
            // As from the Wi-Fi tile's menu (Edit Control Center), which picks the tile.
            "edit" => c.enter_edit(Some("wifi".into())),
            "edit-plain" => c.enter_edit(None),
            "outputs" => c.outputs_open = true,
            _ => {}
        }
    }
}

/// Another song, its cover, play or pause: the open card shows it (Media.Changed += ShowMedia). Listened to once,
/// for as long as BarDock runs.
fn hook_media() {
    thread_local! { static HOOKED: Cell<bool> = const { Cell::new(false) }; static NEWS: Cell<bool> = const { Cell::new(false) }; }
    if HOOKED.with(|h| h.replace(true)) { return; }
    // Later: the card may be in the middle of a pass when the news comes, and a player often sends several
    // changes at once (the song, its length, playing), which are one redraw.
    crate::bar::media::on_change(|| {
        if NEWS.with(|n| n.replace(true)) { return; }
        ui::later(|| {
            NEWS.with(|n| n.set(false));
            if let Some(c) = OPEN.with(|o| o.borrow().clone()) {
                if let Ok(c) = c.try_borrow() { c.invalidate(); }
            }
        });
    });
}

fn show(right_px: i32, top_px: i32, scale: f32, wifi_list: bool) {
    work::init();
    hook_media();
    let mut c = Cc {
        me: Weak::new(), menu: None, closed: false, scale, tiles: HashMap::new(), display: Slider::default(),
        sound: Slider::default(), level: 0, muted: false, outputs: Vec::new(), default: None, outputs_open: false,
        has_battery: sys::battery().is_some(), shown: Vec::new(), busy: false, toggles: 0, first_read: true, bright_set_at: None,
        volume_set_at: None, timer: 0, editing: false, selected: None,
        edit: edit::State::default(), page: None, lists: lists::Keep::default(), lay: tiles::Layout::default(),
        media: tiles::MediaUi::default(),
    };
    for sw in [Sw::Wifi, Sw::Bt, Sw::Air, Sw::Dnd, Sw::Dark, Sw::Night, Sw::Power] { c.tiles.insert(sw, Tile { status: "…".into(), ..Default::default() }); }
    c.update_shown();
    c.show_last();
    let rc = Rc::new(RefCell::new(c));
    rc.borrow_mut().me = Rc::downgrade(&rc);
    let mut menu = Menu::with_width(WIDTH);
    menu.scale(scale);
    menu.custom(Body(rc.clone(), 0.0));
    let h = menu.open(right_px, top_px, At::BelowRight);
    let weak = Rc::downgrade(&rc);
    h.on_closed(move || {
        if let Some(c) = weak.upgrade() { c.borrow_mut().closing(); }
        OPEN.with(|o| *o.borrow_mut() = None);
        CLOSED_AT.with(|t| t.set(Some(Instant::now())));
    });
    rc.borrow_mut().menu = Some(h);
    OPEN.with(|o| *o.borrow_mut() = Some(rc.clone()));
    let mut c = rc.borrow_mut();
    c.refresh();
    c.arm_timer();
    if wifi_list && ui::settings().control_center_lists { c.open_page(lists::Which::Wifi); }
}

/// Change the settings and save them (the C# edits Hub.Settings in place, then saves).
pub(crate) fn edit_settings(f: impl FnOnce(&mut Settings)) {
    let mut s = (*ui::settings()).clone();
    f(&mut s);
    s.save();
    ui::set_settings(Rc::new(s));
    // Settings' window (its Control Center list) follows.
    ui::later(crate::prefs::changed);
}

impl Cc {
    /// Lay the card out and draw it again, once the change under way is over (a pass now couldn't see this state).
    pub fn invalidate(&self) { if let Some(mh) = self.menu.clone() { ui::later(move || mh.relayout()); } }
    pub fn relayout_smooth(&self) { if let Some(mh) = self.menu.clone() { ui::later(move || mh.relayout_smooth()); } }

    /// Close the card (from inside a pass: once the pass is over).
    pub fn close(&self) {
        if let Some(mh) = self.menu.clone() { ui::later(move || mh.close()); }
    }

    /// Close the card and open a Settings page or a program.
    pub fn close_and_open(&self, uri: &'static str) {
        self.close();
        ui::later(move || ctl::open_uri(uri));
    }

    fn closing(&mut self) {
        self.closed = true;
        ui::cancel_after(self.timer);
        self.timer = 0;
        self.media.stop();
        self.stop_page();
        LAST.with(|l| { let mut l = l.borrow_mut(); l.outputs = self.outputs.clone(); l.default = self.default.clone(); });
    }

    pub fn tile(&self, s: Sw) -> &Tile { &self.tiles[&s] }
    pub fn tile_mut(&mut self, s: Sw) -> &mut Tile { self.tiles.get_mut(&s).unwrap() }

    /// Show a switch as just flipped until it's done.
    fn hold(&mut self, t: Sw, s: SwitchState, status: &str) { self.toggles += 1; self.tile_mut(t).hold(s, status); }

    /// The modules shown (the battery only where there is one).
    pub fn update_shown(&mut self) {
        let mut ids = m::visible(&ui::settings());
        if !self.has_battery { ids.retain(|x| x != "battery"); }
        self.shown = ids;
    }
    pub fn is_shown(&self, id: &str) -> bool { self.shown.iter().any(|x| x == id) }

    /// The display's brightness can be set here.
    pub fn has_display(&self) -> bool { matches!(ctl::brightness_source(), BrightSource::Laptop | BrightSource::Monitor) }

    fn arm_timer(&mut self) {
        let w = self.me.clone();
        self.timer = ui::after(2000, move || {
            let Some(c) = w.upgrade() else { return };
            let mut c = c.borrow_mut();
            if c.closed { return; }
            c.refresh();
            c.arm_timer();
        });
    }

    // ───────────────────────── reading the state ─────────────────────────

    fn show_last(&mut self) {
        let l = LAST.with(|l| l.borrow().clone());
        self.show_wifi(l.wifi, l.ssid.as_deref());
        self.show_bluetooth(l.bt, &l.bt_names);
        self.show_simple(Sw::Air, l.air);
        self.show_simple(Sw::Dnd, l.dnd);
        self.show_simple(Sw::Power, l.power);
        self.show_bool(Sw::Dark, l.dark);
        self.show_night(l.night);
        if let (Some(b), true) = (l.bright, self.has_display()) { self.display.value = b as i32; }
        self.show_volume();
        self.outputs = l.outputs;
        self.default = l.default;
    }

    /// Read everything again (ControlCenter.Refresh): the volume and outputs here, the rest on another thread.
    pub fn refresh(&mut self) {
        if self.busy || self.closed { return; }
        self.show_volume();
        let probe = self.first_read;
        // An external monitor's brightness is read only when the card opens: DDC is slow, and nothing else changes
        // it behind our back the way a laptop's brightness keys do.
        let read_bright = self.is_shown("display") && (probe || ctl::brightness_source() == BrightSource::Laptop)
            && self.bright_set_at.map(|t| t.elapsed().as_secs_f32() > 2.0).unwrap_or(true) && !self.display.dragging;
        let air = self.is_shown("airplane") && !self.tile(Sw::Air).held;
        let dnd = self.is_shown("dnd") && !self.tile(Sw::Dnd).held;
        let power = self.is_shown("power") && !self.tile(Sw::Power).held;
        let fake = radios::fake();
        let last = LAST.with(|l| l.borrow().clone());
        // The test aid keeps whatever was last switched.
        let fake_air = if last.air == SwitchState::Unknown { SwitchState::Off } else { last.air };
        let fake_dnd = if last.dnd == SwitchState::Unknown { SwitchState::Off } else { last.dnd };
        let names = self.is_shown("bluetooth") && !self.tile(Sw::Bt).held
            && (probe || last.bt_names_at.map(|t| t.elapsed().as_secs_f32() >= 6.0).unwrap_or(true));
        self.busy = true;
        let toggles = self.toggles;
        let w = self.me.clone();
        work::run(move || {
            let (wifi, bt) = ctl::radios();
            let ssid = ctl::wifi_name();
            let dark = ctl::dark_mode();
            let night = ctl::night_light();
            let bright = if read_bright { ctl::brightness(probe) } else { None };
            let a = if !air { SwitchState::Unknown } else if fake { fake_air } else { ctl::airplane() };
            let d = if !dnd { SwitchState::Unknown } else if fake { fake_dnd } else { ctl::dnd() };
            let p = if !power { SwitchState::Unknown } else {
                match ctl::power_mode() { None => SwitchState::Unavailable, Some(PowerMode::Efficiency) => SwitchState::On, Some(_) => SwitchState::Off }
            };
            (wifi, bt, ssid, dark, night, bright, a, d, p)
        }, move |(mut wifi, mut bt, mut ssid, dark, night, bright, a, d, p)| {
            let Some(c) = w.upgrade() else { return };
            let mut c = c.borrow_mut();
            c.busy = false;
            if c.closed { return; }
            // A switch was flipped while this was being read: what was read is from before it. Read again.
            if c.toggles != toggles {
                let w = c.me.clone();
                ui::later(move || if let Some(c) = w.upgrade() { if let Ok(mut c) = c.try_borrow_mut() { c.refresh(); } });
                return;
            }
            // The lists' test aid pretends both radios are there and on.
            if radios::fake() { wifi = SwitchState::On; bt = SwitchState::On; ssid = Some("Home".into()); }
            LAST.with(|l| { let mut l = l.borrow_mut(); l.wifi = wifi; l.bt = bt; l.ssid = ssid.clone(); });
            c.show_wifi(wifi, ssid.as_deref());
            let bt_names = LAST.with(|l| l.borrow().bt_names.clone());
            c.show_bluetooth(bt, &bt_names);
            if a != SwitchState::Unknown { LAST.with(|l| l.borrow_mut().air = a); c.show_simple(Sw::Air, a); }
            if d != SwitchState::Unknown { LAST.with(|l| l.borrow_mut().dnd = d); c.show_simple(Sw::Dnd, d); }
            if p != SwitchState::Unknown { LAST.with(|l| l.borrow_mut().power = p); c.show_simple(Sw::Power, p); }
            LAST.with(|l| { let mut l = l.borrow_mut(); l.dark = dark; l.night = night; });
            c.first_read = false;
            c.show_bool(Sw::Dark, dark);
            c.show_night(night);
            if read_bright {
                if let Some(b) = bright {
                    if c.bright_set_at.map(|t| t.elapsed().as_secs_f32() > 2.0).unwrap_or(true) && !c.display.dragging {
                        c.display.value = b as i32;
                        LAST.with(|l| l.borrow_mut().bright = Some(b));
                    }
                }
            }
            // On this thread, like the volume.
            let (outs, def) = sys::audio::outputs();
            LAST.with(|l| { let mut l = l.borrow_mut(); l.outputs = outs.clone(); l.default = def.clone(); });
            c.outputs = outs;
            c.default = def;
            c.show_volume();
            c.page_refreshed();
            c.invalidate();
        });
        // Which devices are connected, for the Bluetooth tile: when the card opens, then every 6 seconds.
        if names {
            let w = self.me.clone();
            work::run(radios::bt_connected_names, move |found| {
                let Some(c) = w.upgrade() else { return };
                let mut c = c.borrow_mut();
                if c.closed { return; }
                if let Some(found) = found {
                    LAST.with(|l| { let mut l = l.borrow_mut(); l.bt_names = found.clone(); l.bt_names_at = Some(Instant::now()); });
                    let s = c.tile(Sw::Bt).state;
                    c.show_bluetooth(s, &found);
                    c.invalidate();
                }
            });
        }
    }

    fn show_wifi(&mut self, s: SwitchState, ssid: Option<&str>) {
        let status = match s {
            SwitchState::Unknown => "…", SwitchState::Unavailable => "Not available", SwitchState::Off => "Off",
            SwitchState::On => ssid.unwrap_or("Not connected"),
        };
        self.tile_mut(Sw::Wifi).show(s, status);
    }

    /// Bluetooth's tile: the connected device's name when it's on (and how many more), like macOS.
    pub fn show_bluetooth(&mut self, s: SwitchState, names: &[String]) {
        if s == SwitchState::On {
            if let Some(n) = self.connecting_name() { self.tile_mut(Sw::Bt).show(s, &format!("Connecting to {n}…")); return; }
            if let Some(first) = names.first() {
                let more = if names.len() > 1 { format!(" +{}", names.len() - 1) } else { String::new() };
                self.tile_mut(Sw::Bt).show(s, &format!("{first}{more}"));
                return;
            }
        }
        self.show_simple(Sw::Bt, s);
    }

    /// Bluetooth's tile again with the names known last (after a list changed what's connecting).
    pub fn show_bluetooth_again(&mut self) {
        let names = LAST.with(|l| l.borrow().bt_names.clone());
        let s = self.tile(Sw::Bt).state;
        self.show_bluetooth(s, &names);
    }

    /// Forget when the connected names were read, so the next refresh reads them again.
    pub fn reread_bt_names() { LAST.with(|l| l.borrow_mut().bt_names_at = None); }

    fn show_simple(&mut self, t: Sw, s: SwitchState) {
        let status = match s { SwitchState::Unknown => "…", SwitchState::Unavailable => "Not available", SwitchState::On => "On", SwitchState::Off => "Off" };
        self.tile_mut(t).show(s, status);
    }

    fn show_bool(&mut self, t: Sw, on: Option<bool>) {
        self.show_simple(t, match on { Some(true) => SwitchState::On, Some(false) => SwitchState::Off, None => SwitchState::Unknown });
    }

    fn show_night(&mut self, on: Option<bool>) {
        // A stored state BarDock can't read: the switch opens Settings instead.
        if on.is_none() && !self.first_read { self.tile_mut(Sw::Night).show(SwitchState::Off, "Open in Settings"); }
        else { self.show_bool(Sw::Night, on); }
    }

    // ───────────────────────── switching ─────────────────────────

    pub fn toggle_switch(&mut self, t: Sw) {
        match t {
            Sw::Wifi => self.toggle_radio(true),
            Sw::Bt => self.toggle_radio(false),
            Sw::Air => self.toggle_quick(Sw::Air, "ms-settings:network-airplanemode"),
            Sw::Dnd => self.toggle_quick(Sw::Dnd, "ms-settings:notifications"),
            Sw::Power => self.toggle_quick(Sw::Power, "ms-settings:powersleep"),
            Sw::Dark => self.toggle_dark(),
            Sw::Night => self.toggle_night(),
        }
        self.invalidate();
    }

    pub fn toggle_radio(&mut self, wifi: bool) {
        let (t, settings) = if wifi { (Sw::Wifi, "ms-settings:network-wifi") } else { (Sw::Bt, "ms-settings:bluetooth") };
        let st = self.tile(t).state;
        if st == SwitchState::Unavailable { self.close_and_open(settings); return; }
        if st == SwitchState::Unknown { return; }
        let on = st != SwitchState::On;
        self.hold(t, SwitchState::from(on), if on { if wifi { "Not connected" } else { "On" } } else { "Off" });
        let w = self.me.clone();
        work::run(move || ctl::set_radio(wifi, on), move |ok| {
            if !wifi { Cc::reread_bt_names(); } // look again for what reconnects
            let Some(c) = w.upgrade() else { return };
            let mut c = c.borrow_mut();
            if c.closed { return; }
            c.tile_mut(t).release();
            if !ok { c.close_and_open(settings); return; }
            c.refresh();
            c.radio_switched(wifi);
            c.invalidate();
        });
    }

    /// Switch one of the quick toggles that may have no way in from here (then Settings opens).
    fn toggle_quick(&mut self, t: Sw, settings: &'static str) {
        let st = self.tile(t).state;
        if st == SwitchState::Unavailable { self.close_and_open(settings); return; }
        if st == SwitchState::Unknown { return; }
        let on = st != SwitchState::On;
        let now = SwitchState::from(on);
        self.hold(t, now, if on { "On" } else { "Off" });
        let fake = radios::fake();
        let w = self.me.clone();
        work::run(move || {
            fake || match t {
                Sw::Air => ctl::set_airplane(on),
                Sw::Dnd => ctl::set_dnd(on),
                // On: Windows' "Best power efficiency"; off: back to Balanced.
                _ => ctl::set_power_mode(if on { PowerMode::Efficiency } else { PowerMode::Balanced }),
            }
        }, move |ok| {
            let Some(c) = w.upgrade() else { return };
            let mut c = c.borrow_mut();
            if c.closed { return; }
            c.tile_mut(t).release();
            if !ok { c.close_and_open(settings); return; }
            LAST.with(|l| { let mut l = l.borrow_mut(); match t { Sw::Air => l.air = now, Sw::Dnd => l.dnd = now, _ => l.power = now } });
            if fake { c.tile_mut(t).show(now, if on { "On" } else { "Off" }); }
            c.refresh();
            c.invalidate();
        });
    }

    fn toggle_dark(&mut self) {
        let st = self.tile(Sw::Dark).state;
        if st == SwitchState::Unknown { return; }
        let dark = st != SwitchState::On;
        self.hold(Sw::Dark, SwitchState::from(dark), if dark { "On" } else { "Off" });
        let w = self.me.clone();
        work::run(move || ctl::set_dark_mode(dark), move |_| {
            LAST.with(|l| l.borrow_mut().dark = Some(dark));
            let Some(c) = w.upgrade() else { return };
            let mut c = c.borrow_mut();
            if c.closed { return; }
            c.tile_mut(Sw::Dark).release();
            c.refresh();
            c.invalidate();
        });
    }

    fn toggle_night(&mut self) {
        let st = self.tile(Sw::Night).state;
        if st == SwitchState::Unknown { return; }
        let on = st != SwitchState::On;
        self.hold(Sw::Night, SwitchState::from(on), if on { "On" } else { "Off" });
        let w = self.me.clone();
        work::run(move || ctl::set_night_light(on), move |ok| {
            let Some(c) = w.upgrade() else { return };
            let mut c = c.borrow_mut();
            if c.closed { return; }
            c.tile_mut(Sw::Night).release();
            if !ok { c.close_and_open("ms-settings:nightlight"); return; }
            LAST.with(|l| l.borrow_mut().night = Some(on));
            c.refresh();
            c.invalidate();
        });
    }

    // ───────────────────────── sliders ─────────────────────────

    pub fn set_brightness(&mut self, v: i32) {
        self.bright_set_at = Some(Instant::now());
        LAST.with(|l| l.borrow_mut().bright = Some(v as u8));
        ctl::set_brightness(v as u8);
    }

    pub fn show_volume(&mut self) {
        if self.sound.dragging || self.volume_set_at.map(|t| t.elapsed().as_secs_f32() < 1.0).unwrap_or(false) { return; }
        match sys::audio::volume() {
            Some((v, mu)) => { self.level = v as i32; self.muted = mu; self.sound.value = v as i32; }
            None => { self.level = -1; self.sound.value = 0; }
        }
    }

    pub fn set_volume(&mut self, v: i32) {
        self.volume_set_at = Some(Instant::now());
        sys::audio::set_volume(v as u8);
        if v == 0 && !self.muted { sys::audio::set_muted(true); }
        self.level = v;
        self.muted = v == 0 || self.muted;
    }

    /// The kind of output the sound goes to, if the sound icon is to show it.
    pub fn output_kind(&self, id: Option<&str>) -> Output {
        let id = id.or(self.default.as_deref());
        if !ui::settings().sound_output_icon { return Output::Speakers; }
        self.outputs.iter().find(|d| Some(d.id.as_str()) == id).map(|d| d.kind).unwrap_or(Output::Speakers)
    }

    /// The sound slider's icon: the level as the bar shows it (just set: muted only at 0).
    pub fn volume_icon(&self) -> &'static str {
        let v = self.sound.value.max(0) as u8;
        let set = self.volume_set_at.map(|t| t.elapsed().as_secs_f32() < 1.0).unwrap_or(false) || self.sound.dragging;
        sys::audio::icon(self.output_kind(None), v, if set { v == 0 } else { self.muted })
    }

    pub fn pick_output(&mut self, id: String) {
        if self.default.as_deref() == Some(id.as_str()) { return; }
        self.default = Some(id.clone());
        let w = self.me.clone();
        work::run(move || sys::audio::set_default(&id), move |_| {
            let Some(c) = w.upgrade() else { return };
            let mut c = c.borrow_mut();
            if c.closed { return; }
            // What Windows has now, whether the switch took or not (refresh may be busy and skip it).
            let (outs, def) = sys::audio::outputs();
            LAST.with(|l| { let mut l = l.borrow_mut(); l.outputs = outs.clone(); l.default = def.clone(); });
            c.outputs = outs;
            c.default = def;
            c.show_volume();
            c.invalidate();
            c.refresh();
        });
    }

    // ───────────────────────── menus ─────────────────────────

    /// A tile's right-click menu: into Edit mode with it picked, or hide it straight away.
    pub fn tile_menu(&self, id: &str) {
        let Some(parent) = self.menu.clone() else { return };
        let id = id.to_string();
        let w = self.me.clone();
        ui::later(move || {
            let lists = ui::settings().control_center_lists;
            let mut mm = Menu::with_width(220.0);
            mm.keeps_parent();
            let (w1, i1) = (w.clone(), id.clone());
            mm.item("Edit Control Center", Some(edit::PENCIL_ICON), move || { if let Some(c) = w1.upgrade() { c.borrow_mut().enter_edit(Some(i1)); } });
            if id == "wifi" && lists {
                let w2 = w.clone();
                mm.item("Wi-Fi networks…", None, move || { if let Some(c) = w2.upgrade() { c.borrow_mut().open_page(lists::Which::Wifi); } });
            }
            if id == "bluetooth" && lists {
                let w2 = w.clone();
                mm.item("Bluetooth devices…", None, move || { if let Some(c) = w2.upgrade() { c.borrow_mut().open_page(lists::Which::Bluetooth); } });
            }
            mm.separator();
            let (w3, i3) = (w.clone(), id.clone());
            mm.item(&format!("Hide {}", m::name(&id)), Some(edit::MINUS_ICON), move || { if let Some(c) = w3.upgrade() { c.borrow_mut().hide(&i3); } });
            let mut p = POINT::default();
            let _ = GetCursorPos(&mut p);
            mm.open_over(&parent, p.x, p.y, At::Below);
        });
    }

    // ───────────────────────── the card's content ─────────────────────────

    fn height(&mut self, w: f32) -> f32 {
        if self.page.is_some() { return self.page_height(w); }
        self.layout(w);
        self.lay.height
    }

    fn ui(&mut self, ui: &mut Ui, x: f32, y: f32, w: f32, h: f32) {
        if self.page.is_some() { self.page_ui(ui, x, y, w, h); return; }
        self.main_ui(ui, x, y, w);
    }
}
