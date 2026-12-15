//! The Control Center's lists (ControlCenterLists.cs): the arrow on the Wi-Fi and Bluetooth tiles turns the card
//! into the networks or devices around, with a back arrow to return. Only there when "Wi-Fi and Bluetooth lists"
//! is on.
//!
//! The C# rebuilds the list's elements whenever something changes (RenderWifi, RenderBluetooth); here the page is
//! drawn from its state every pass, and `render_wifi`/`render_bt` stand in for those calls: they take what the
//! list shows from what was read (so a scan doesn't move the list under a password being typed) and lay the card
//! out again.

use std::collections::{HashMap, HashSet};
use std::time::Instant;

use crate::gfx::{Rgba, Weight};
use crate::sys::ctl::SwitchState;
use crate::sys::radios::{self, BtDevice, BtKind, NearbyWatch, Net, ScanStatus};
use crate::sys::work;
use crate::theme::Theme;
use crate::ui::edit::{Edit, EditStyle, INSET};
use crate::ui::{self, motion, Ui};

use super::modules as m;
use super::tiles::{comp, line_h, measure, snap, st, st_w, st_wrap, Pal, WHITE};
use super::{Cc, Sw, LAST};

const BACK_ICON: &str = "M15 18L9 12L15 6";
const LOCK_ICON: &str = "M5 11L19 11A2 2 0 0 1 21 13L21 20A2 2 0 0 1 19 22L5 22A2 2 0 0 1 3 20L3 13A2 2 0 0 1 5 11ZM7 11L7 7A5 5 0 0 1 17 7L17 11";
const HEADPHONES_ICON: &str = "M3 14L6 14A2 2 0 0 1 8 16L8 19A2 2 0 0 1 6 21L5 21A2 2 0 0 1 3 19L3 12A9 9 0 0 1 21 12L21 19A2 2 0 0 1 19 21L18 21A2 2 0 0 1 16 19L16 16A2 2 0 0 1 18 14L21 14";
const KEYBOARD_ICON: &str = "M10 8L10.01 8M12 12L12.01 12M14 8L14.01 8M16 12L16.01 12M18 8L18.01 8M6 8L6.01 8M7 16L17 16M8 12L8.01 12M4 4L20 4A2 2 0 0 1 22 6L22 18A2 2 0 0 1 20 20L4 20A2 2 0 0 1 2 18L2 6A2 2 0 0 1 4 4Z";
const PHONE_ICON: &str = "M8 2L16 2A2 2 0 0 1 18 4L18 20A2 2 0 0 1 16 22L8 22A2 2 0 0 1 6 20L6 4A2 2 0 0 1 8 2ZM12 18L12.01 18";
const SPINNER: &str = "M8 1.5a6.5 6.5 0 1 1 -6.5 6.5";
const ARCS: [&str; 3] = ["M8.5 16.429A5 5 0 0 1 15.5 16.429", "M5 12.859A10 10 0 0 1 19 12.859", "M2 8.82A15 15 0 0 1 22 8.82"];
/// WPF's CheckBox mark (Aero2).
const CHECK: &str = "M9.97498 1.22334L4.6983 9.09834L4.52164 9.09834L0 5.19331L1.04294 3.93708L4.50331 6.86834L8.9873 0.00146L9.97498 1.22334Z";
const RED: Rgba = Rgba(0xF2, 0x6D, 0x6D, 255);
const AMBER: Rgba = Rgba(0xF2, 0xB3, 0x6B, 255);
/// The list scrolls past this.
const MAX_BODY: f32 = 440.0;
/// A device Windows took a connect for gets this long to say it did.
const PENDING_SEC: f32 = 20.0;
/// RippleList: delay, step, distance, fade, move.
const RIP: (f32, f32, f32, f32, f32) = (60.0, 40.0, -6.0, 200.0, 260.0);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Which { Wifi, Bluetooth }

/// What the list shows of the networks (taken from what was read when it renders).
#[derive(Default)]
struct View { nets: Vec<Net>, status: Option<ScanStatus>, looking: bool, scanned_once: bool }

/// A page open over the card.
pub struct Page {
    pub which: Which,
    opened: Instant,
    timer: usize,
    scroll: f32,
    view: View,
    scanning: bool,
    pw_for: Option<String>,
    connecting: Option<String>,
    error_for: Option<String>,
    error: Option<String>,
    pw: Edit,
    auto: bool,
    /// Give the password box the keyboard when it next shows; it had it last pass.
    pw_focus: bool,
    focused: bool,
    nearby: Option<NearbyWatch>,
    near: Vec<BtDevice>,
}

/// What lasts while the card is open, page or not (the C#'s instance fields).
#[derive(Default)]
pub struct Keep {
    nets: Vec<Net>,
    status: Option<ScanStatus>,
    scanned_once: bool,
    paired: Vec<BtDevice>,
    paired_read: bool,
    bt_busy: bool,
    working: HashSet<String>,
    /// Devices Windows took a connect or disconnect for, until it says they did: (connect, since, name).
    pending: HashMap<String, (bool, Instant, String)>,
    didnt_connect: HashSet<String>,
    pending_timer: usize,
}

thread_local! {
    /// The last list read, so the page opens showing it (then reads again) instead of "…".
    static LAST_PAIRED: std::cell::RefCell<Option<Vec<BtDevice>>> = const { std::cell::RefCell::new(None) };
}

/// A list's row.
#[derive(Clone)]
enum It {
    Note(String),
    Caption(&'static str, Option<&'static str>),
    Net(Net),
    Pw(Net),
    Dev(BtDevice, bool),
    Link(&'static str, &'static str),
}

// ───────────────────────── sizes (WPF's) ─────────────────────────

fn pill_w(k: f32, label: &str) -> f32 { (12.0 + measure(k, label, &st(12.0, Weight::Semibold)).0 + 12.0).max(28.0) }
/// A caption; with "Looking…" beside it (a DockPanel), the taller of the two.
fn caption_h(k: f32, right: bool) -> f32 {
    10.0 + line_h(k, 10.5, Weight::Semibold).max(if right { line_h(k, 11.0, Weight::Normal) } else { 0.0 }) + 4.0
}
fn link_h(k: f32) -> f32 { 7.0 + line_h(k, 12.5, Weight::Normal) + 7.0 }
fn header_h() -> f32 { 4.0 + 28.0 + 8.0 }
fn check_h(k: f32) -> f32 { (line_h(k, 12.0, Weight::Normal) - 1.0).max(13.0) }

fn later_with(me: &std::rc::Weak<std::cell::RefCell<Cc>>, f: impl FnOnce(&mut Cc) + 'static) {
    let me = me.clone();
    ui::later(move || if let Some(c) = me.upgrade() { f(&mut c.borrow_mut()); });
}

impl Cc {
    fn wifi_state(&self) -> SwitchState { self.tile(Sw::Wifi).state }
    fn bt_state(&self) -> SwitchState { self.tile(Sw::Bt).state }
    fn kind(&self) -> Option<Which> { self.page.as_ref().map(|p| p.which) }
    fn pg(&mut self) -> &mut Page { self.page.as_mut().unwrap() }

    // ───────────────────────── moving between the card and a list ─────────────────────────

    pub fn open_page(&mut self, which: Which) {
        if self.closed { return; }
        self.leave_page();
        let wifi = which == Which::Wifi;
        self.page = Some(Page {
            which, opened: Instant::now(), timer: 0, scroll: 0.0, view: View::default(),
            scanning: false, pw_for: None, connecting: None, error_for: None, error: None, pw: Edit::new(""), auto: true,
            pw_focus: false, focused: false, nearby: None, near: Vec::new(),
        });
        if wifi {
            self.render_wifi(true);
            self.scan(false);
            self.scan(true);
        } else {
            if !self.lists.paired_read {
                if let Some(l) = LAST_PAIRED.with(|l| l.borrow().clone()) { self.lists.paired = l; self.lists.paired_read = true; }
            }
            self.start_nearby();
            self.render_bt();
            self.read_paired();
        }
        self.arm_page_timer();
        self.pg().opened = Instant::now();
        self.relayout_smooth();
    }

    fn arm_page_timer(&mut self) {
        let Some(which) = self.kind() else { return };
        let w = self.me.clone();
        let id = ui::after(if which == Which::Wifi { 12_000 } else { 5_000 }, move || {
            let Some(c) = w.upgrade() else { return };
            let mut c = c.borrow_mut();
            if c.closed || c.kind() != Some(which) { return; }
            if which == Which::Wifi {
                let p = c.pg();
                if p.pw_for.is_none() && p.connecting.is_none() { c.scan(true); }
            } else { c.read_paired(); }
            c.arm_page_timer();
        });
        self.pg().timer = id;
    }

    pub fn back(&mut self) {
        self.leave_page();
        self.relayout_smooth();
    }

    /// Leave the page: what it was doing stops, and the card's main page shows again.
    pub fn leave_page(&mut self) {
        self.stop_page();
        self.page = None;
    }

    /// Stop what the list was doing: its timer and the watch for devices nearby. (The card closing keeps showing
    /// the page as it goes.)
    pub fn stop_page(&mut self) {
        if let Some(p) = self.page.as_mut() {
            ui::cancel_after(p.timer);
            p.timer = 0;
            p.nearby = None;
        }
        self.lists.working.clear();
        // The pending connects stay: the main page's Bluetooth tile keeps saying "Connecting to …" until done.
    }

    /// The card read the state again (the list's switch is drawn from the tile's).
    pub fn page_refreshed(&mut self) {}

    /// A switch on a tile or the list's header changed a radio: bring the list up to date.
    pub fn radio_switched(&mut self, wifi: bool) {
        if wifi && self.kind() == Some(Which::Wifi) {
            self.lists.nets.clear();
            self.lists.scanned_once = false;
            self.render_wifi(true);
            if self.wifi_state() == SwitchState::On { self.scan(true); }
        } else if !wifi && self.kind() == Some(Which::Bluetooth) {
            if self.bt_state() == SwitchState::On { self.start_nearby(); } else { self.pg().nearby = None; }
            self.render_bt();
            self.read_paired();
        }
    }

    /// The device Bluetooth is connecting to, for the tile ("Connecting to …").
    pub fn connecting_name(&self) -> Option<String> {
        self.lists.pending.values().find(|p| p.0).map(|p| p.2.clone())
    }

    // ───────────────────────── Wi-Fi ─────────────────────────

    fn scan(&mut self, fresh: bool) {
        if self.kind() != Some(Which::Wifi) || self.wifi_state() == SwitchState::Off { return; }
        if fresh {
            if self.pg().scanning { return; }
            self.pg().scanning = true;
        }
        let w = self.me.clone();
        work::run(move || radios::wifi_scan(fresh), move |(status, list)| {
            let Some(c) = w.upgrade() else { return };
            let mut c = c.borrow_mut();
            if c.kind() != Some(Which::Wifi) { return; }
            c.lists.status = Some(status);
            if !list.is_empty() || fresh || status != ScanStatus::Ok { c.lists.nets = list; }
            if fresh { c.lists.scanned_once = true; }
            c.render_wifi(false);
            // After the render, as the C#'s `finally` is: the list keeps saying "Looking…" until it's drawn again.
            if fresh { c.pg().scanning = false; }
        });
    }

    /// Show what was read. A new scan (`force` false) waits while a password is being typed, so the box isn't
    /// rebuilt under the keys; what you click always shows. Like the C#'s, the password box comes back empty.
    fn render_wifi(&mut self, force: bool) {
        if self.kind() != Some(Which::Wifi) { return; }
        let (nets, status, once) = (self.lists.nets.clone(), self.lists.status, self.lists.scanned_once);
        let p = self.pg();
        if !force && p.pw_for.is_some() && p.focused { return; }
        p.view = View { nets, status, looking: p.scanning || !once, scanned_once: once };
        p.pw = Edit::new("");
        p.auto = true;
        p.pw_focus = p.pw_for.is_some() && p.connecting.is_none();
        self.invalidate();
    }

    fn rescan(&self) {
        let w = self.me.clone();
        ui::after(1500, move || { if let Some(c) = w.upgrade() { c.borrow_mut().scan(false); } });
    }

    fn pick_network(&mut self, n: &Net) {
        if self.kind() != Some(Which::Wifi) || self.pg().connecting.is_some() { return; }
        if n.secured && !n.known {
            let p = self.pg();
            p.pw_for = if p.pw_for.as_deref() == Some(&n.ssid) { None } else { Some(n.ssid.clone()) };
            if p.error_for.as_deref() != Some(&n.ssid) { p.error = None; }
            self.render_wifi(true);
            return;
        }
        self.connect(n.clone(), None, true);
    }

    fn connect(&mut self, n: Net, password: Option<String>, automatic: bool) {
        if self.kind() != Some(Which::Wifi) { return; }
        let p = self.pg();
        p.connecting = Some(n.ssid.clone());
        p.error_for = None;
        p.error = None;
        self.render_wifi(true);
        let w = self.me.clone();
        let ssid = n.ssid.clone();
        work::run(move || radios::wifi_connect(&ssid, password.as_deref(), automatic), move |why| {
            let Some(c) = w.upgrade() else { return };
            let mut c = c.borrow_mut();
            if c.kind() != Some(Which::Wifi) { return; }
            let p = c.pg();
            p.connecting = None;
            let ok = why.is_none();
            match why { None => p.pw_for = None, Some(e) => { p.error_for = Some(n.ssid.clone()); p.error = Some(e); } }
            c.render_wifi(true);
            if ok { c.refresh(); c.scan(false); c.rescan(); }
        });
    }

    fn disconnect_wifi(&mut self) {
        let w = self.me.clone();
        work::run(radios::wifi_disconnect, move |_| {
            let Some(c) = w.upgrade() else { return };
            let mut c = c.borrow_mut();
            if c.closed { return; }
            c.refresh();
            c.rescan();
        });
    }

    // ───────────────────────── Bluetooth ─────────────────────────

    fn start_nearby(&mut self) {
        if self.kind() != Some(Which::Bluetooth) || self.pg().nearby.is_some() || self.bt_state() != SwitchState::On { return; }
        let w = self.me.clone();
        let watch = radios::bt_nearby_watch(move |list| show_nearby(w.clone(), list));
        self.pg().nearby = Some(watch);
    }

    /// Read the paired devices. While a device is connecting this keeps looking from the main page too: its
    /// Bluetooth tile says so.
    fn read_paired(&mut self) {
        let watching = self.kind() == Some(Which::Bluetooth) || !self.lists.pending.is_empty();
        if !watching || self.closed || self.lists.bt_busy || !self.lists.working.is_empty() { return; }
        if self.bt_state() == SwitchState::Off { self.lists.pending.clear(); self.render_bt(); return; }
        self.lists.bt_busy = true;
        let w = self.me.clone();
        work::run(radios::bt_paired, move |list| {
            let Some(c) = w.upgrade() else { return };
            let mut c = c.borrow_mut();
            c.lists.bt_busy = false;
            // No answer yet: the list keeps what it showed, and the next tick asks again.
            let Some(list) = list else { return };
            if c.closed || (c.kind() != Some(Which::Bluetooth) && c.lists.pending.is_empty()) { return; }
            LAST_PAIRED.with(|l| *l.borrow_mut() = Some(list.clone()));
            c.lists.paired = list;
            c.lists.paired_read = true;
            c.settle_pending();
            c.know_connected();
            c.render_bt();
        });
    }

    /// A device that's waiting is done once Windows says it's connected (or gone); after PENDING_SEC it gives up.
    fn settle_pending(&mut self) {
        let ids: Vec<String> = self.lists.pending.keys().cloned().collect();
        for id in ids {
            let (connect, since, _) = self.lists.pending[&id].clone();
            let d = self.lists.paired.iter().find(|x| x.id == id);
            if d.map(|d| d.connected == connect).unwrap_or(true) { self.lists.pending.remove(&id); continue; }
            if since.elapsed().as_secs_f32() < PENDING_SEC { continue; }
            self.lists.pending.remove(&id);
            if connect { self.lists.didnt_connect.insert(id); }
            crate::log(&format!("bluetooth: {} not done after {PENDING_SEC} s", if connect { "connect" } else { "disconnect" }));
        }
        if self.lists.pending.is_empty() { ui::cancel_after(self.lists.pending_timer); self.lists.pending_timer = 0; }
    }

    /// What the list knows is connected goes to the Bluetooth tile on the main page too.
    fn know_connected(&mut self) {
        let mut on: Vec<&BtDevice> = self.lists.paired.iter().filter(|p| p.connected).collect();
        on.sort_by_key(|p| p.kind != BtKind::Audio);
        let names: Vec<String> = on.into_iter().map(|p| p.name.clone()).collect();
        LAST.with(|l| { let mut l = l.borrow_mut(); l.bt_names = names.clone(); l.bt_names_at = Some(Instant::now()); });
        let s = self.bt_state();
        self.show_bluetooth(s, &names);
    }

    fn render_bt(&mut self) {
        self.invalidate();
    }

    /// Connect or disconnect. Windows answers "taken" at once but only says the device is connected once it
    /// really is, so the row says Connecting… until then.
    fn switch_device(&mut self, d: BtDevice) {
        let connect = !d.connected;
        self.lists.didnt_connect.remove(&d.id);
        self.lists.working.insert(d.id.clone());
        self.lists.pending.insert(d.id.clone(), (connect, Instant::now(), d.name.clone()));
        self.render_bt();
        self.show_bluetooth_again();
        let w = self.me.clone();
        let dd = d.clone();
        work::run(move || radios::bt_set_connected(&dd, connect), move |ok| {
            let Some(c) = w.upgrade() else { return };
            let mut c = c.borrow_mut();
            c.lists.working.remove(&d.id);
            if c.closed { return; }
            if ok == Some(false) { c.lists.pending.remove(&d.id); c.close_and_open("ms-settings:bluetooth"); return; }
            // Taken (or no answer, when the device may still follow): wait for Windows to say it's done.
            c.lists.pending.insert(d.id.clone(), (connect, Instant::now(), d.name.clone()));
            c.render_bt();
            c.show_bluetooth_again();
            if c.lists.pending_timer == 0 { c.arm_pending_timer(); }
            c.read_paired();
        });
    }

    fn arm_pending_timer(&mut self) {
        let w = self.me.clone();
        self.lists.pending_timer = ui::after(1000, move || {
            let Some(c) = w.upgrade() else { return };
            let mut c = c.borrow_mut();
            c.lists.pending_timer = 0;
            if c.closed || c.lists.pending.is_empty() { return; }
            c.arm_pending_timer();
            c.read_paired();
        });
    }

    fn pair(&mut self, d: BtDevice) {
        self.lists.working.insert(d.id.clone());
        self.render_bt();
        let w = self.me.clone();
        let id = d.id.clone();
        work::run(move || radios::bt_pair(&id), move |ok| {
            let Some(c) = w.upgrade() else { return };
            let mut c = c.borrow_mut();
            c.lists.working.remove(&d.id);
            if c.kind() != Some(Which::Bluetooth) { return; }
            if !ok { c.close_and_open("ms-settings:bluetooth"); return; }
            if radios::fake() { c.lists.paired.push(BtDevice { connected: true, ..d }); }
            c.render_bt();
            c.read_paired();
        });
    }

    // ───────────────────────── layout ─────────────────────────

    /// The rows of the list's scrolling part.
    fn body_items(&self) -> Vec<It> {
        let Some(p) = self.page.as_ref() else { return Vec::new() };
        let mut v = Vec::new();
        if p.which == Which::Wifi {
            let s = self.wifi_state();
            if s == SwitchState::Off { v.push(It::Note("Wi-Fi is off.".into())); }
            else if s == SwitchState::Unavailable || p.view.status == Some(ScanStatus::NoAdapter) { v.push(It::Note("There’s no Wi-Fi on this PC.".into())); }
            else if p.view.status == Some(ScanStatus::Denied) {
                v.push(It::Note("Windows lets apps list Wi-Fi networks only with location access. Turn on “Let desktop apps access your location” to see them here.".into()));
                v.push(It::Link("Location settings…", "ms-settings:privacy-location"));
            } else {
                let known: Vec<&Net> = p.view.nets.iter().filter(|n| n.connected || n.known).collect();
                let other: Vec<&Net> = p.view.nets.iter().filter(|n| !n.connected && !n.known).collect();
                if !known.is_empty() {
                    v.push(It::Caption(if known.len() == 1 { "Known network" } else { "Known networks" }, None));
                    for n in known { self.net_items(&mut v, n); }
                }
                v.push(It::Caption("Other networks", Some(if p.view.looking { "Looking…" } else { "" })));
                if other.is_empty() { v.push(It::Note(if p.view.scanned_once { "No other networks in reach." } else { "Looking for networks…" }.into())); }
                for n in other { self.net_items(&mut v, n); }
            }
        } else {
            let s = self.bt_state();
            if s == SwitchState::Off { v.push(It::Note("Bluetooth is off.".into())); }
            else if s == SwitchState::Unavailable { v.push(It::Note("There’s no Bluetooth on this PC.".into())); }
            else {
                v.push(It::Caption("My devices", None));
                if !self.lists.paired_read { v.push(It::Note("…".into())); }
                else if self.lists.paired.is_empty() { v.push(It::Note("No devices paired yet.".into())); }
                for d in &self.lists.paired { v.push(It::Dev(d.clone(), false)); }
                v.push(It::Caption("Nearby", Some("Looking…")));
                let near: Vec<&BtDevice> = p.near.iter().filter(|n| !self.lists.paired.iter().any(|q| q.name == n.name)).collect();
                if near.is_empty() { v.push(It::Note("Put a device in pairing mode to see it here.".into())); }
                for d in near { v.push(It::Dev(d.clone(), true)); }
            }
        }
        v
    }

    fn net_items(&self, v: &mut Vec<It>, n: &Net) {
        v.push(It::Net(n.clone()));
        let p = self.page.as_ref().unwrap();
        if !n.connected && p.pw_for.as_deref() == Some(&n.ssid) { v.push(It::Pw(n.clone())); }
    }

    /// The links under the list.
    fn links(&self) -> Vec<It> {
        if self.kind() == Some(Which::Wifi) {
            vec![It::Link("Hidden network…", "ms-settings:network-wifisettings"), It::Link("Wi-Fi settings…", "ms-settings:network-wifi")]
        } else { vec![It::Link("Bluetooth settings…", "ms-settings:bluetooth")] }
    }

    fn item_h(&self, it: &It, bw: f32) -> f32 {
        let k = self.scale;
        let l13 = line_h(k, 13.0, Weight::Semibold);
        match it {
            It::Note(s) => 6.0 + measure(k, s, &st_wrap(12.0, Weight::Normal, bw - 16.0)).1 + 6.0,
            It::Caption(_, r) => caption_h(k, r.is_some()),
            It::Link(..) => link_h(k),
            It::Net(n) => {
                let mid = l13 + if self.net_second(n).is_some() { line_h(k, 11.0, Weight::Normal) } else { 0.0 };
                (12.0 + mid.max(20.0).max(if n.connected { 28.0 } else { 13.0 })).max(44.0)
            }
            It::Dev(_, nearby) => {
                let mid = l13 + if !nearby { line_h(k, 11.0, Weight::Normal).max(8.0) } else { 0.0 };
                (12.0 + mid.max(32.0).max(28.0)).max(44.0)
            }
            It::Pw(n) => self.pw_h(n),
        }
    }

    fn pw_h(&self, n: &Net) -> f32 {
        let k = self.scale;
        let p = self.page.as_ref().unwrap();
        let err = p.error_for.as_deref() == Some(&n.ssid) && p.error.is_some();
        2.0 + 2.0 + line_h(k, 11.5, Weight::Normal) + 5.0 + line_h(k, 13.0, Weight::Normal) + 12.0 + 8.0 + check_h(k)
            + if err { 6.0 + line_h(k, 12.0, Weight::Semibold) } else { 0.0 } + 8.0 + 28.0 + 8.0 + 4.0
    }

    fn body_h(&self, items: &[It], bw: f32) -> f32 { items.iter().map(|i| self.item_h(i, bw)).sum() }

    pub fn page_height(&mut self, w: f32) -> f32 {
        let bw = w - 8.0;
        let items = self.body_items();
        let body = self.body_h(&items, bw).min(MAX_BODY);
        let links: f32 = self.links().iter().map(|i| self.item_h(i, bw)).sum();
        snap(2.0 + header_h() + body + 11.0 + links, self.scale)
    }

    // ───────────────────────── drawing ─────────────────────────

    /// Row i's opacity and offset as the page's rows come in one after another (RippleList): the header, the list's
    /// rows, the links. Each keeps its turn by its place, whenever it's there: the paired devices or the networks
    /// often arrive a moment after the page opens, and they used to show at once, before the header and links.
    fn rip(&self, i: usize, ui: &mut Ui) -> (f32, f32) {
        if motion::current() != motion::Level::Full { return (1.0, 0.0); }
        let Some(p) = self.page.as_ref() else { return (1.0, 0.0) };
        let e = p.opened.elapsed().as_secs_f32() * 1000.0;
        let (d0, step, dist, fade, mv) = RIP;
        let delay = d0 + i as f32 * step;
        if e >= delay + fade.max(mv) { return (1.0, 0.0); }
        // Frames in step with the screen until it's in (a redraw is one more pass only: the rest waited for
        // something else to draw the card, a second or more later).
        ui.animate();
        (motion::ease(motion::progress(e, fade, delay)), dist * (1.0 - motion::ease(motion::progress(e, mv, delay))))
    }

    pub fn page_ui(&mut self, ui: &mut Ui, x: f32, y: f32, w: f32, _h: f32) {
        let pal = Pal::new();
        let k = ui.scale;
        let (cx, cw) = (x + 4.0, w - 8.0);
        let mut yy = y + 2.0;
        let c = ui.c;
        // The header: back, title, the radio's switch.
        let (op, dy) = self.rip(0, ui);
        c.layer(None, op, || c.offset(0.0, dy, 1.0, || self.header_ui(ui, &pal, cx, yy, cw)));
        yy += header_h();

        let items = self.body_items();
        let full = self.body_h(&items, cw);
        let vis = full.min(MAX_BODY);
        // The list scrolls (its bar hidden) when it's taller than MAX_BODY.
        let n = ui.wheel_in(cx, yy, cw, vis);
        let p = self.pg();
        if n != 0.0 { p.scroll -= n * 48.0; }
        p.scroll = p.scroll.clamp(0.0, (full - vis).max(0.0));
        let scroll = snap(p.scroll, k);
        let (top, bottom) = (yy, yy + vis);
        // The links come in after the last row in view (not after the rows scrolled out of it).
        let mut in_view = 0;
        c.clip(cx, top, cw, vis, || {
            let mut ry = top - scroll;
            for (i, it) in items.iter().enumerate() {
                let h = self.item_h(it, cw);
                if ry + h > top && ry < bottom {
                    in_view = i + 1;
                    let (op, dy) = self.rip(1 + i, ui);
                    c.layer(None, op, || c.offset(0.0, dy, 1.0, || self.item_ui(ui, &pal, it, cx, ry, cw, h, (top, bottom))));
                }
                ry += h;
            }
        });
        yy += vis;
        let after = 1 + in_view;
        let (op, dy) = self.rip(after, ui);
        c.layer(None, op, || c.offset(0.0, dy, 1.0, || c.fill_round(cx + 4.0, yy + 6.0, cw - 8.0, 1.0, 0.0, pal.line)));
        yy += 11.0;
        for (i, it) in self.links().iter().enumerate() {
            let h = self.item_h(it, cw);
            let (op, dy) = self.rip(after + 1 + i, ui);
            c.layer(None, op, || c.offset(0.0, dy, 1.0, || self.item_ui(ui, &pal, it, cx, yy, cw, h, (f32::MIN, f32::MAX))));
            yy += h;
        }
    }

    fn header_ui(&mut self, ui: &mut Ui, p: &Pal, x: f32, y: f32, w: f32) {
        let k = ui.scale;
        let (x, y, w) = (x + 2.0, y + 4.0, w - 6.0);
        if self.pill_ui(ui, p, "cc-back", x, y, 30.0, None, Some(BACK_ICON), p.card, false) { later_with(&self.me, |c| c.back()); }
        let wifi = self.kind() == Some(Which::Wifi);
        let title = ui.text(if wifi { "Wi-Fi" } else { "Bluetooth" }, &st(15.0, Weight::Semibold));
        ui.c.text_on(&title, x + 40.0, y + snap((28.0 - title.height) / 2.0, k), p.fg, p.card);
        // The switch: 40 × 24, its knob 18.
        let s = if wifi { self.wifi_state() } else { self.bt_state() };
        let on = s == SwitchState::On;
        let (sx, sy) = (x + w - 40.0, y + 2.0);
        let hit = ui.hit("cc-page-switch", sx, sy, 40.0, 24.0);
        let op = if matches!(s, SwitchState::Unknown | SwitchState::Unavailable) { 0.5 } else { 1.0 };
        let c = ui.c;
        c.layer(None, op, || {
            c.fill_round(sx, sy, 40.0, 24.0, 12.0, if on { p.accent } else { Theme::with_alpha(p.fg, 0.22) });
            c.fill_ellipse(sx + if on { 19.0 } else { 3.0 } + 9.0, sy + 12.0, 9.0, 9.0, WHITE);
        });
        if hit.clicked { later_with(&self.me, move |c| c.toggle_switch(if wifi { Sw::Wifi } else { Sw::Bt })); }
    }

    /// A small rounded button (Pill): text or an icon. True when clicked.
    #[allow(clippy::too_many_arguments)]
    fn pill_ui(&self, ui: &mut Ui, p: &Pal, key: impl std::hash::Hash, x: f32, y: f32, w: f32, label: Option<&str>, icon: Option<&str>, over: Rgba, accent: bool) -> bool {
        let k = ui.scale;
        let hit = ui.hit(key, x, y, w, 28.0);
        let bg = if hit.hovered { Theme::with_alpha(p.fg, 0.24) } else if accent { p.accent } else { Theme::with_alpha(p.fg, 0.14) };
        ui.c.fill_round(x, y, w, 28.0, 14.0, bg);
        let fg = if accent { WHITE } else { p.fg };
        if let Some(d) = icon { ui.c.line_icon(d, x + (w - 14.0) / 2.0, y + 7.0, 14.0, 2.4, fg); }
        if let Some(s) = label {
            let t = ui.text(s, &st(12.0, Weight::Semibold));
            ui.c.text_on(&t, x + snap((w - t.width) / 2.0, k), y + snap((28.0 - t.height) / 2.0, k), fg, comp(over, bg));
        }
        hit.clicked
    }

    #[allow(clippy::too_many_arguments)]
    fn item_ui(&mut self, ui: &mut Ui, p: &Pal, it: &It, x: f32, y: f32, w: f32, h: f32, view: (f32, f32)) {
        // Hits only for what shows in the list's window.
        let (vy, vh) = { let a = y.max(view.0); (a, ((y + h).min(view.1) - a).max(0.0)) };
        match it {
            It::Note(s) => {
                let t = ui.text(s, &st_wrap(12.0, Weight::Normal, w - 16.0));
                ui.c.text_on(&t, x + 8.0, y + 6.0, p.sub, p.card);
            }
            It::Caption(s, right) => {
                let t = ui.text(&s.to_uppercase(), &st(10.5, Weight::Semibold));
                ui.c.text_on(&t, x + 8.0, y + 10.0, p.sub, p.card);
                if let Some(r) = right.filter(|r| !r.is_empty()) {
                    let t = ui.text(r, &st(11.0, Weight::Normal));
                    ui.c.text_on(&t, x + w - 8.0 - t.width, y + 10.0, p.sub, p.card);
                }
            }
            It::Link(s, uri) => {
                let hit = ui.hit(("cc-link", *s), x, vy, w, vh);
                let hover = hit.hovered;
                if hover { ui.c.fill_round(x, y, w, h, 8.0, p.hover_bg); }
                let t = ui.text(s, &st(12.5, Weight::Normal));
                ui.c.text_on(&t, x + 8.0, y + 7.0, if hover { p.fg } else { p.sub }, if hover { comp(p.card, p.hover_bg) } else { p.card });
                if hit.clicked { self.close_and_open(uri); }
            }
            It::Net(n) => self.net_ui(ui, p, n, x, y, w, h, vy, vh),
            It::Pw(n) => self.pw_ui(ui, p, n, x, y, w),
            It::Dev(d, nearby) => self.dev_ui(ui, p, d, *nearby, x, y, w, h),
        }
    }

    fn net_second(&self, n: &Net) -> Option<String> {
        let pg = self.page.as_ref()?;
        if pg.connecting.as_deref() == Some(&n.ssid) { return Some("Connecting…".into()); }
        if n.connected { return Some(if n.secured { "Connected, secured" } else { "Connected" }.into()); }
        if pg.error_for.as_deref() == Some(&n.ssid) && pg.pw_for.as_deref() != Some(&n.ssid) { return pg.error.clone(); }
        None
    }

    #[allow(clippy::too_many_arguments)]
    fn net_ui(&mut self, ui: &mut Ui, p: &Pal, n: &Net, x: f32, y: f32, w: f32, h: f32, vy: f32, vh: f32) {
        let k = ui.scale;
        let busy = self.page.as_ref().map(|g| g.connecting.as_deref() == Some(&n.ssid)).unwrap_or(false);
        let clickable = !n.connected && !busy;
        let hit = if clickable { ui.hit(("cc-net", &n.ssid), x, vy, w, vh) } else { Default::default() };
        let bg = if n.connected { Theme::with_alpha(p.accent, 0.30) } else if hit.hovered { p.hover_bg } else { Rgba(0, 0, 0, 0) };
        if bg.3 > 0 { ui.c.fill_round(x, y, w, h, 10.0, bg); }
        let over = comp(p.card, bg);
        let (ix, iy, iw, ih) = (x + 8.0, y + 6.0, w - 16.0, h - 12.0);
        // Three arcs and a dot, the arcs lit by signal strength.
        let ic = if n.connected { WHITE } else { p.fg };
        let sy = iy + snap((ih - 20.0) / 2.0, k);
        for (i, a) in ARCS.iter().enumerate() {
            let lit = n.bars as usize >= i + 2 || i == 0 && n.bars >= 1;
            ui.c.line_icon(a, ix, sy, 20.0, 2.0, if lit { ic } else { ic.alpha(0.28) });
        }
        ui.c.line_icon(crate::theme::icons_data::WIFI_DOT, ix, sy, 20.0, 2.0, ic);
        // On the right: Disconnect, or a lock.
        let mut right = 0.0;
        if n.connected {
            let pw = pill_w(k, "Disconnect");
            right = pw;
            if self.pill_ui(ui, p, ("cc-disc", &n.ssid), ix + iw - pw, iy + snap((ih - 28.0) / 2.0, k), pw, Some("Disconnect"), None, over, false) {
                later_with(&self.me, |c| c.disconnect_wifi());
            }
        } else if n.secured {
            right = 13.0;
            ui.c.line_icon(LOCK_ICON, ix + iw - 13.0, iy + snap((ih - 13.0) / 2.0, k), 13.0, 2.0, p.sub);
        }
        let second = self.net_second(n).map(|s| (s, if n.connected { Rgba(255, 255, 255, 210) } else { p.sub }));
        self.two_lines(ui, p, &n.ssid, second.as_ref().map(|(s, c)| (s.as_str(), *c)), None, ix + 20.0, iy, iw - 20.0 - right, ih, over);
        if hit.clicked { let n = n.clone(); later_with(&self.me, move |c| c.pick_network(&n)); }
    }

    /// Name over a smaller second line, filling the row's middle (margin 10, 0, 8, 0).
    #[allow(clippy::too_many_arguments)]
    fn two_lines(&self, ui: &mut Ui, p: &Pal, top: &str, second: Option<(&str, Rgba)>, battery: Option<u8>, x: f32, y: f32, w: f32, h: f32, over: Rgba) {
        let k = ui.scale;
        let (x, w) = (x + 10.0, (w - 18.0).max(1.0));
        let l1 = line_h(k, 13.0, Weight::Semibold);
        let l2 = if second.is_some() { line_h(k, 11.0, Weight::Normal).max(if battery.is_some() { 8.0 } else { 0.0 }) } else { 0.0 };
        let ty = y + snap((h - l1 - l2) / 2.0, k);
        let t = ui.text(top, &st_w(13.0, Weight::Semibold, w));
        ui.c.text_on(&t, x, ty, p.fg, over);
        if let Some((s, c)) = second {
            let bw = if battery.is_some() { 8.0 + 16.0 + 4.0 + measure(k, "100%", &st(11.0, Weight::Normal)).0 } else { 0.0 };
            let t2 = ui.text(s, &st_w(11.0, Weight::Normal, (w - bw).max(1.0)));
            let y2 = ty + l1;
            ui.c.text_on(&t2, x, y2 + snap((l2 - t2.height) / 2.0, k), c, over);
            if let Some(b) = battery {
                // A small battery and its percentage.
                let bx = x + t2.width + 8.0;
                let by = y2 + snap((l2 - 8.0) / 2.0, k);
                ui.c.stroke_round(bx, by, 16.0, 8.0, 2.0, 1.0, p.sub);
                let fill = (12.0 * b as f32 / 100.0).max(1.0);
                ui.c.fill_round(bx + 2.0, by + 2.0, fill, 4.0, 1.0, if b <= 15 { RED } else { p.sub });
                let pt = ui.text(&format!("{b}%"), &st(11.0, Weight::Normal));
                ui.c.text_on(&pt, bx + 16.0 + 4.0, y2 + snap((l2 - pt.height) / 2.0, k), p.sub, over);
            }
        }
    }

    fn pw_ui(&mut self, ui: &mut Ui, p: &Pal, n: &Net, x: f32, y: f32, w: f32) {
        let k = ui.scale;
        let h = self.pw_h(n);
        let (by, bh) = (y + 2.0, h - 6.0);
        ui.c.fill_round(x, by, w, bh, 10.0, p.faint);
        let over = comp(p.card, p.faint);
        let (ix, iw) = (x + 8.0, w - 16.0);
        let mut yy = by + 2.0;
        let label = ui.text(&format!("Password for {}", n.ssid), &st_w(11.5, Weight::Normal, iw - 2.0));
        ui.c.text_on(&label, ix + 2.0, yy, p.sub, over);
        yy += line_h(k, 11.5, Weight::Normal) + 5.0;
        // The box: 13 px text, padding 8, 5, a 1 px border, corners 6.
        let eh = line_h(k, 13.0, Weight::Normal) + 12.0;
        ui.c.fill_round(ix, yy, iw, eh, 6.0, Theme::with_alpha(p.fg, 0.08));
        ui.c.stroke_round(ix, yy, iw, eh, 6.0, 1.0, Theme::with_alpha(p.fg, 0.25));
        let enabled = self.page.as_ref().map(|g| g.connecting.is_none()).unwrap_or(false);
        let mut go = false;
        if enabled {
            let mut es = EditStyle::new(&ui::theme());
            es.mask = Some('●');
            es.inset = INSET + 8.0;
            let pg = self.pg();
            if pg.pw_focus { pg.pw_focus = false; pg.pw.focus(ui, ("cc-pw", &n.ssid)); }
            let out = pg.pw.ui(ui, ("cc-pw", &n.ssid), ix + 1.0, yy + 1.0, iw - 2.0, eh - 2.0, &es);
            pg.focused = out.focused;
            if out.enter { go = true; }
        }
        yy += eh + 8.0;
        // Connect automatically (WPF's CheckBox).
        let auto = self.page.as_ref().map(|g| g.auto).unwrap_or(true);
        let ch = check_h(k);
        let lt = ui.text("Connect automatically", &st(12.0, Weight::Normal));
        let hit = ui.hit(("cc-auto", &n.ssid), ix, yy, 13.0 + 4.0 + lt.width, ch);
        let bx_y = yy + snap((ch - 13.0) / 2.0, k);
        let (bbg, bbd) = if hit.hovered { (Rgba(0xF3, 0xF9, 0xFF, 255), Rgba(0x55, 0x93, 0xFF, 255)) } else { (WHITE, Rgba(0x70, 0x70, 0x70, 255)) };
        ui.c.fill_round(ix, bx_y, 13.0, 13.0, 0.0, bbg);
        ui.c.stroke_round(ix, bx_y, 13.0, 13.0, 0.0, 1.0, bbd);
        if auto { ui.c.fill_path(CHECK, [1.0, 0.0, 0.0, 1.0, ix + 1.5, bx_y + 2.0], Rgba(0x21, 0x21, 0x21, 255)); }
        ui.c.text_on(&lt, ix + 13.0 + 4.0, yy + snap((ch - lt.height) / 2.0, k) - 1.0, p.fg, over);
        if hit.clicked { let g = self.pg(); g.auto = !g.auto; ui.redraw(); }
        yy += ch;
        let pg = self.page.as_ref().unwrap();
        if pg.error_for.as_deref() == Some(&n.ssid) {
            if let Some(e) = pg.error.clone() {
                let t = ui.text(&e, &st_w(12.0, Weight::Semibold, iw - 2.0));
                ui.c.text_on(&t, ix + 2.0, yy + 6.0, RED, over);
                yy += 6.0 + line_h(k, 12.0, Weight::Semibold);
            }
        }
        yy += 8.0;
        // Cancel, Connect: on the right.
        let connecting = pg.connecting.as_deref() == Some(&n.ssid);
        let cl = if connecting { "Connecting…" } else { "Connect" };
        let (cw1, cw2) = (pill_w(k, "Cancel"), pill_w(k, cl));
        let right = ix + iw;
        if self.pill_ui(ui, p, ("cc-pw-cancel", &n.ssid), right - cw2 - 8.0 - cw1, yy, cw1, Some("Cancel"), None, over, false) {
            let g = self.pg();
            g.pw_for = None;
            g.error_for = None;
            g.error = None;
            later_with(&self.me, |c| c.render_wifi(true));
        }
        if self.pill_ui(ui, p, ("cc-pw-go", &n.ssid), right - cw2, yy, cw2, Some(cl), None, over, enabled) { go = true; }
        if go && enabled {
            let g = self.pg();
            let pw = g.pw.text();
            if !pw.is_empty() {
                let (n, auto) = (n.clone(), g.auto);
                later_with(&self.me, move |c| c.connect(n, Some(pw), auto));
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn dev_ui(&mut self, ui: &mut Ui, p: &Pal, d: &BtDevice, nearby: bool, x: f32, y: f32, w: f32, h: f32) {
        let k = ui.scale;
        let (ix, iy, iw, ih) = (x + 8.0, y + 6.0, w - 16.0, h - 12.0);
        let icon = match d.kind { BtKind::Audio => HEADPHONES_ICON, BtKind::Input => KEYBOARD_ICON, BtKind::Phone => PHONE_ICON, BtKind::Other => m::BLUETOOTH_ICON };
        let lit = d.connected && !nearby;
        let cy = iy + snap((ih - 32.0) / 2.0, k);
        ui.c.fill_ellipse(ix + 16.0, cy + 16.0, 16.0, 16.0, if lit { p.accent } else { Theme::with_alpha(p.fg, 0.12) });
        ui.c.line_icon(icon, ix + 7.5, cy + 7.5, 17.0, 1.8, if lit { WHITE } else { p.fg });
        let working = self.lists.working.contains(&d.id);
        let pending = if nearby { None } else { self.lists.pending.get(&d.id).map(|x| x.0) };
        let failed = !nearby && !working && pending.is_none() && !d.connected && self.lists.didnt_connect.contains(&d.id);
        let second: Option<(&str, Rgba)> = if !nearby {
            let connecting = pending.unwrap_or(!d.connected);
            let s = if working || pending.is_some() { if connecting { "Connecting…" } else { "Disconnecting…" } }
                else if failed { "Didn’t connect. Is it on and in reach?" }
                else if d.connected { "Connected" } else { "Not connected" };
            Some((s, if failed { AMBER } else { p.sub }))
        } else if working { Some(("Pairing…", p.sub)) } else { None };
        let battery = if !nearby && d.connected && !working && pending.is_none() { d.battery } else { None };
        // On the right: Pair, a spinner while waiting, or Connect / Disconnect / Try again.
        let mut right = 0.0;
        let ry = iy + snap((ih - 28.0) / 2.0, k);
        if nearby && !working {
            let pw = pill_w(k, "Pair");
            right = pw;
            if self.pill_ui(ui, p, ("cc-pair", &d.id), ix + iw - pw, ry, pw, Some("Pair"), None, p.card, false) {
                let d = d.clone();
                later_with(&self.me, move |c| c.pair(d));
            }
        } else if !nearby && (working || pending.is_some()) {
            right = 16.0 + 8.0;
            let (sx, sy) = (ix + iw - 24.0, iy + snap((ih - 16.0) / 2.0, k));
            // A small turning ring, a turn every 900 ms.
            let a = if motion::current() == motion::Level::Off { 0.0 } else {
                ui.redraw();
                let ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() % 900).unwrap_or(0);
                ms as f32 / 900.0 * 360.0
            };
            let (sn, cs) = a.to_radians().sin_cos();
            let mm = [cs, sn, -sn, cs, sx + 8.0 - (8.0 * cs - 8.0 * sn), sy + 8.0 - (8.0 * sn + 8.0 * cs)];
            ui.c.stroke_path_t(SPINNER, mm, 1.8, p.sub);
        } else if !nearby && (d.can_switch || d.connected) {
            // Any connected device can be disconnected; only headphones and speakers can be connected from here
            // (the others connect themselves when they're used).
            let l = if failed { "Try again" } else if d.connected { "Disconnect" } else { "Connect" };
            let pw = pill_w(k, l);
            right = pw;
            if self.pill_ui(ui, p, ("cc-dev", &d.id), ix + iw - pw, ry, pw, Some(l), None, p.card, false) {
                let d = d.clone();
                later_with(&self.me, move |c| c.switch_device(d));
            }
        }
        self.two_lines(ui, p, &d.name, second, battery, ix + 32.0, iy, iw - 32.0 - right, ih, p.card);
    }
}

/// The devices nearby, on the Bluetooth page; if the panel is busy just now, a moment later rather than not at all.
fn show_nearby(w: std::rc::Weak<std::cell::RefCell<Cc>>, list: Vec<BtDevice>) {
    let Some(c) = w.upgrade() else { return };
    let Ok(mut c) = c.try_borrow_mut() else { ui::later(move || show_nearby(w, list)); return };
    if c.kind() != Some(Which::Bluetooth) { return; }
    c.pg().near = list;
    c.render_bt();
}
