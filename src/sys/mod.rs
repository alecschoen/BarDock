//! The system's state as the bar shows it and the Control Center changes it: network, sound, Bluetooth,
//! battery, brightness. The bar reads these too (polling on its timer, as TopBar.UpdateStatus does).
//!
//! The four status calls are cheap and never block: they return what's cached. The cache follows Windows'
//! notifications (sound output and volume, network interfaces and routes) and `on_change` tells the bar, so
//! nothing here runs at rest. Call them on the UI thread.
#![allow(dead_code)]

pub mod audio;
pub mod ctl;
pub mod monitor;
pub mod radios;
pub mod work;

mod brightness;
mod btaudio;
mod netstat;
mod nightlight;
mod util;

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// The network the bar shows (SystemStatus.Net).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Net { #[default] Offline, Wifi, Wired }

#[derive(Clone, Debug, Default, PartialEq)]
pub struct NetState { pub kind: Net, pub name: String, /// 0..4 bars
    pub signal: u8 }

/// What the sound comes out of (picks the bar's sound icon: Icons.Headphones, Headset, Earbuds, BtSpeaker,
/// Screen, or the speaker).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Output { #[default] Speakers, Headphones, Headset, Earbuds, BtSpeaker, Screen }

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sound { pub volume: f32, pub muted: bool, pub output: Output, pub device: String }

#[derive(Clone, Debug, Default)]
pub struct Battery { pub percent: u8, pub charging: bool, pub plugged: bool, pub saver: bool }

// ───────────────────────── telling the bar ─────────────────────────

thread_local! {
    static LISTENERS: RefCell<Vec<Rc<dyn Fn()>>> = const { RefCell::new(Vec::new()) };
}
static PENDING: AtomicBool = AtomicBool::new(false);

/// Run `f` on the UI thread whenever the sound output or volume, the network or Bluetooth changes, so the bar can
/// redraw without polling. Call on the UI thread.
pub fn on_change(f: impl Fn() + 'static) {
    work::init();
    LISTENERS.with(|l| l.borrow_mut().push(Rc::new(f)));
}

/// Something changed (from any thread): run the listeners once on the UI thread, however many changes come.
pub(crate) fn changed() {
    if PENDING.swap(true, Ordering::AcqRel) { return; }
    work::to_ui(|| {
        PENDING.store(false, Ordering::Release);
        let all: Vec<_> = LISTENERS.with(|l| l.borrow().clone());
        for f in all { f(); }
    });
}

// ───────────────────────── network ─────────────────────────

struct NetCache { state: NetState, at: Instant }
static NET: Mutex<Option<NetCache>> = Mutex::new(None);
static NET_BUSY: AtomicBool = AtomicBool::new(false);
static NET_AGAIN: AtomicBool = AtomicBool::new(false);

fn read_net() -> NetState {
    let kind = netstat::network();
    if kind != Net::Wifi { return NetState { kind, ..Default::default() }; }
    let (name, signal) = netstat::wifi();
    NetState { kind, name, signal }
}

/// Look again off the UI thread (one look at a time; a change during a look makes another).
fn refresh_net() {
    if NET_BUSY.swap(true, Ordering::AcqRel) { NET_AGAIN.store(true, Ordering::Release); return; }
    let spawned = std::thread::Builder::new().name("BarDock network".into()).spawn(|| {
        let _com = util::Com::mta();
        loop {
            loop {
                NET_AGAIN.store(false, Ordering::Release);
                keep_net(read_net());
                if !NET_AGAIN.load(Ordering::Acquire) { break; }
            }
            NET_BUSY.store(false, Ordering::Release);
            // A change that came in just before this let go of the look (it saw it busy) still gets one.
            if !NET_AGAIN.load(Ordering::Acquire) || NET_BUSY.swap(true, Ordering::AcqRel) { break; }
        }
    });
    if spawned.is_err() { NET_BUSY.store(false, Ordering::Release); }
}

fn keep_net(s: NetState) {
    let differs = {
        let mut g = NET.lock().unwrap_or_else(|e| e.into_inner());
        let differs = g.as_ref().map(|c| c.state != s).unwrap_or(true);
        *g = Some(NetCache { state: s, at: Instant::now() });
        differs
    };
    if differs { changed(); }
}

/// Windows said an interface or route changed (one of its threads).
pub(crate) fn net_changed() { refresh_net(); }

/// The network the bar shows. Read once, then again when Windows says the network changed; on Wi-Fi, also when
/// the reading is older than 10 s (for the signal), off the UI thread.
pub fn net() -> NetState {
    work::init();
    netstat::watch();
    let mut g = NET.lock().unwrap_or_else(|e| e.into_inner());
    match g.as_ref() {
        None => {
            // The first look, given a moment (Wi-Fi can take a while to say); later it fills in when it comes.
            *g = Some(NetCache { state: NetState::default(), at: Instant::now() });
            drop(g);
            let s = work::run_brief(300, || { let _com = util::Com::mta(); read_net() }, keep_net);
            if let Some(s) = &s { keep_net(s.clone()); }
            s.unwrap_or_default()
        }
        Some(c) => {
            let s = c.state.clone();
            let stale = s.kind == Net::Wifi && c.at.elapsed() > Duration::from_secs(10);
            drop(g);
            if stale { refresh_net(); }
            s
        }
    }
}

// ───────────────────────── sound ─────────────────────────

/// The default output's volume (0..1), mute, kind and name. Windows tells when they change (the default output,
/// its volume): read once, then from those notifications.
pub fn sound() -> Sound {
    work::init();
    audio::status()
}

// ───────────────────────── battery ─────────────────────────

/// None on a PC without a battery (SystemStatus.Battery). `charging` and `plugged` both mean on mains power, as
/// the C#'s "charging" does; `saver` is Energy saver.
pub fn battery() -> Option<Battery> {
    let s = ctl::power_status()?;
    if (s.BatteryFlag & 128) != 0 || s.BatteryFlag == 255 || s.BatteryLifePercent > 100 { return None; }
    let ac = s.ACLineStatus == 1;
    Some(Battery { percent: s.BatteryLifePercent, charging: ac, plugged: ac, saver: s.SystemStatusFlag == 1 })
}

// ───────────────────────── Bluetooth ─────────────────────────

struct BtCache { on: bool, names: Vec<String>, at: Instant }
static BT: Mutex<Option<BtCache>> = Mutex::new(None);
static BT_BUSY: AtomicBool = AtomicBool::new(false);

/// Bluetooth on, and the names of connected devices. What's cached; when that's older than 6 s, one look starts
/// off the UI thread (as the Control Center's Bluetooth row reads it: the radio, then the connected names).
pub fn bluetooth() -> (bool, Vec<String>) {
    work::init();
    let (out, stale) = {
        let g = BT.lock().unwrap_or_else(|e| e.into_inner());
        match g.as_ref() {
            Some(c) => ((c.on, c.names.clone()), c.at.elapsed() > Duration::from_secs(6)),
            None => ((false, Vec::new()), true),
        }
    };
    if stale && !BT_BUSY.swap(true, Ordering::AcqRel) {
        let spawned = std::thread::Builder::new().name("BarDock bluetooth".into()).spawn(|| {
            let _com = util::Com::mta();
            let on = ctl::radios().1 == ctl::SwitchState::On;
            let names = if on { radios::bt_connected_names() } else { Some(Vec::new()) };
            let differs = {
                let mut g = BT.lock().unwrap_or_else(|e| e.into_inner());
                let old = g.take();
                // When Windows didn't answer in time, keep the names from before.
                let names = names.or_else(|| old.as_ref().map(|c| c.names.clone())).unwrap_or_default();
                let differs = old.as_ref().map(|c| c.on != on || c.names != names).unwrap_or(true);
                *g = Some(BtCache { on, names, at: Instant::now() });
                differs
            };
            BT_BUSY.store(false, Ordering::Release);
            if differs { changed(); }
        });
        if spawned.is_err() { BT_BUSY.store(false, Ordering::Release); }
    }
    out
}
