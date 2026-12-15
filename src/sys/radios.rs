//! The Wi-Fi networks and Bluetooth devices the Control Center lists (RadioLists.cs). Everything here BLOCKS
//! (WinRT async waited on): call it through `sys::work::run`. With the file "fake-radios" in the settings folder
//! the lists are made up (WifiNetworks.Fake), as in the C#.
#![allow(dead_code)]

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use windows::core::{Interface, GUID, HSTRING};
use windows::Devices::Enumeration::*;
use windows::Devices::WiFi::*;
use windows::Foundation::Collections::IIterable;
use windows::Foundation::{IPropertyValue, PropertyType, TypedEventHandler};
use windows::Networking::Connectivity::{NetworkAuthenticationType, NetworkInformation};
use windows::Security::Credentials::PasswordCredential;

use super::btaudio;
use super::util::{culture_cmp, err_text, guid_text, log_once, within, Com};

/// WifiNetworks.Fake: a test aid. With a file named "fake-radios" next to the settings, the lists show made-up
/// networks and devices, so the cards can be tried on a PC without Wi-Fi or Bluetooth.
pub fn fake() -> bool {
    std::path::Path::new(&crate::settings::Settings::folder()).join("fake-radios").exists()
}

// ───────────────────────── Wi-Fi (WifiNetworks) ─────────────────────────

/// A network in reach (WifiNetworks.Net). `bars` 0..4.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Net { pub ssid: String, pub bars: u8, pub secured: bool, pub known: bool, pub connected: bool }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScanStatus { Ok, NoAdapter, Denied }

/// The adapter of the last scan and the networks it found, by name (Net.Raw in the C#), for connecting.
static ADAPTER: Mutex<Option<WiFiAdapter>> = Mutex::new(None);
static RAW: Mutex<Option<HashMap<String, WiFiAvailableNetwork>>> = Mutex::new(None);

/// The networks in reach, connected first, then known ones, then by strength (WifiNetworks.ScanAsync). `fresh`
/// asks the adapter to look again (a few seconds) instead of using its last scan.
pub fn wifi_scan(fresh: bool) -> (ScanStatus, Vec<Net>) {
    if fake() { return (ScanStatus::Ok, fake_nets()); }
    let _com = Com::mta();
    let r = (|| -> windows::core::Result<(ScanStatus, Vec<Net>)> {
        if WiFiAdapter::RequestAccessAsync()?.get()? != WiFiAccessStatus::Allowed { return Ok((ScanStatus::Denied, Vec::new())); }
        let adapters = WiFiAdapter::FindAllAdaptersAsync()?.get()?;
        if adapters.Size()? == 0 { return Ok((ScanStatus::NoAdapter, Vec::new())); }
        let a = adapters.GetAt(0)?;
        *ADAPTER.lock().unwrap_or_else(|e| e.into_inner()) = Some(a.clone());
        if fresh {
            if let Err(e) = a.ScanAsync().and_then(|op| op.get()) { log_once("wifi scan", err_text(&e)); }
        }
        let connected = (|| -> windows::core::Result<String> {
            let p = a.NetworkAdapter()?.GetConnectedProfileAsync()?.get()?;
            Ok(p.WlanConnectionProfileDetails()?.GetConnectedSsid()?.to_string())
        })();
        // Not connected comes back as a null profile, which isn't worth a line in the log.
        let connected = match connected {
            Ok(s) => Some(s),
            Err(e) => { if e.code() != windows::Win32::Foundation::E_POINTER { log_once("wifi connected", err_text(&e)); } None }
        };
        let known = known_names();

        // One per name: the strongest.
        let mut order: Vec<String> = Vec::new();
        let mut best: HashMap<String, (i64, WiFiAvailableNetwork)> = HashMap::new();
        for n in a.NetworkReport()?.AvailableNetworks()? {
            let Ok(ssid) = n.Ssid().map(|s| s.to_string()) else { continue };
            if ssid.trim().is_empty() { continue; }
            let rssi = n.NetworkRssiInDecibelMilliwatts().map(|r| r as i64).unwrap_or(i64::MIN);
            match best.get(&ssid) {
                None => { order.push(ssid.clone()); best.insert(ssid, (rssi, n)); }
                Some((r, _)) if rssi > *r => { best.insert(ssid, (rssi, n)); }
                _ => {}
            }
        }
        let mut list = Vec::new();
        let mut raw = HashMap::new();
        for ssid in order {
            let Some((_, n)) = best.remove(&ssid) else { continue };
            list.push(Net {
                bars: n.SignalBars().unwrap_or(0).min(4),
                secured: secured(&n),
                known: known.contains(&ssid),
                connected: connected.as_deref() == Some(ssid.as_str()),
                ssid: ssid.clone(),
            });
            raw.insert(ssid, n);
        }
        list.sort_by(|a, b| b.connected.cmp(&a.connected).then(b.known.cmp(&a.known)).then(b.bars.cmp(&a.bars)).then_with(|| culture_cmp(&a.ssid, &b.ssid)));
        *RAW.lock().unwrap_or_else(|e| e.into_inner()) = Some(raw);
        Ok((ScanStatus::Ok, list))
    })();
    r.unwrap_or_else(|e| { log_once("wifi list", err_text(&e)); (ScanStatus::NoAdapter, Vec::new()) })
}

fn secured(n: &WiFiAvailableNetwork) -> bool {
    match n.SecuritySettings().and_then(|s| s.NetworkAuthenticationType()) {
        Ok(t) => !matches!(t, NetworkAuthenticationType::Open80211 | NetworkAuthenticationType::None | NetworkAuthenticationType::Unknown),
        Err(_) => false,
    }
}

fn known_names() -> HashSet<String> {
    let mut set = HashSet::new();
    let r = (|| -> windows::core::Result<()> {
        for p in NetworkInformation::GetConnectionProfiles()? {
            if p.IsWlanConnectionProfile().unwrap_or(false) {
                let name = p.ProfileName().map(|n| n.to_string()).unwrap_or_default();
                if !name.is_empty() { set.insert(name); }
            }
        }
        Ok(())
    })();
    if let Err(e) = r { log_once("wifi profiles", err_text(&e)); }
    set
}

/// Connect (WifiNetworks.ConnectAsync): None when it worked, else the message to show. `password` only for a
/// locked network Windows doesn't know yet; Windows keeps it, as when you connect from its own list.
pub fn wifi_connect(ssid: &str, password: Option<&str>, automatic: bool) -> Option<String> {
    if fake() {
        std::thread::sleep(Duration::from_millis(1200));
        return if password == Some("wrong") { Some("Wrong password".into()) } else { None };
    }
    let a = ADAPTER.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let n = RAW.lock().unwrap_or_else(|e| e.into_inner()).as_ref().and_then(|m| m.get(ssid).cloned());
    let (Some(a), Some(n)) = (a, n) else { return Some("Not available".into()) };
    let _com = Com::mta();
    let r = (|| -> windows::core::Result<WiFiConnectionStatus> {
        let kind = if automatic { WiFiReconnectionKind::Automatic } else { WiFiReconnectionKind::Manual };
        let res = match password {
            None => a.ConnectAsync(&n, kind)?.get()?,
            Some(p) => {
                let cred = PasswordCredential::new()?;
                cred.SetPassword(&HSTRING::from(p))?;
                a.ConnectWithPasswordCredentialAsync(&n, kind, &cred)?.get()?
            }
        };
        res.ConnectionStatus()
    })();
    let status = match r {
        Ok(s) => s,
        Err(e) => { crate::log(&format!("wifi connect: {}", e.message())); return Some("Couldn’t connect".into()); }
    };
    match status {
        WiFiConnectionStatus::Success => None,
        WiFiConnectionStatus::InvalidCredential => Some("Wrong password".into()),
        WiFiConnectionStatus::Timeout => Some("No answer".into()),
        WiFiConnectionStatus::NetworkNotAvailable => Some("Out of reach".into()),
        WiFiConnectionStatus::AccessRevoked => Some("Not allowed".into()),
        WiFiConnectionStatus::UnsupportedAuthenticationProtocol => Some("Not supported".into()),
        _ => Some("Couldn’t connect".into()),
    }
}

pub fn wifi_disconnect() {
    if fake() { return; }
    let a = ADAPTER.lock().unwrap_or_else(|e| e.into_inner()).clone();
    if let Some(a) = a {
        let _com = Com::mta();
        if let Err(e) = a.Disconnect() { crate::log(&format!("wifi disconnect: {}", e.message())); }
    }
}

fn fake_nets() -> Vec<Net> {
    let n = |ssid: &str, bars, secured, known, connected| Net { ssid: ssid.into(), bars, secured, known, connected };
    vec![
        n("Home", 4, true, true, true),
        n("Neighbours 5G", 3, true, false, false),
        n("Corner Café Guest", 2, false, false, false),
        n("DIRECT-42 Printer", 2, true, false, false),
        n("Office-2.4", 1, true, true, false),
    ]
}

// ───────────────────────── Bluetooth (BtDevices) ─────────────────────────

/// BtDevices.Kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BtKind { Audio, Input, Phone, Other }

/// A Bluetooth device (BtDevices.Device).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BtDevice { pub id: String, pub name: String, pub connected: bool, pub battery: Option<u8>, pub kind: BtKind, pub can_switch: bool }

const CLASSIC_PROTO: &str = "{e0cbf06c-cd8b-4647-bb8a-263b43f0f974}";
const LE_PROTO: &str = "{bb7bb05e-5972-42b5-94fc-76eaa7084d49}";
const IS_CONNECTED: &str = "System.Devices.Aep.IsConnected";
const CONTAINER_KEY: &str = "System.Devices.Aep.ContainerId";
const COD_MAJOR: &str = "System.Devices.Aep.Bluetooth.Cod.Major";
const LE_CATEGORY: &str = "System.Devices.Aep.Bluetooth.Le.Appearance.Category";
const ADDRESS_KEY: &str = "System.Devices.Aep.DeviceAddress";
const BATTERY_KEY: &str = "{104EA319-6EE2-4701-BD47-8DDBF425BBE5} 2"; // DEVPKEY_Bluetooth_Battery

fn props() -> windows::core::Result<IIterable<HSTRING>> {
    IIterable::<HSTRING>::try_from(vec![HSTRING::from(IS_CONNECTED), HSTRING::from(CONTAINER_KEY), HSTRING::from(COD_MAJOR), HSTRING::from(LE_CATEGORY),
                                       HSTRING::from(ADDRESS_KEY)])
}

fn aqs(proto: &str, paired: bool) -> HSTRING {
    HSTRING::from(format!("System.Devices.Aep.ProtocolId:=\"{proto}\" AND System.Devices.Aep.IsPaired:=System.StructuredQueryType.Boolean#{}",
                          if paired { "True" } else { "False" }))
}

fn watcher(proto: &str, paired: bool) -> windows::core::Result<DeviceWatcher> {
    DeviceInformation::CreateWatcherWithKindAqsFilterAndAdditionalProperties(&aqs(proto, paired), &props()?, DeviceInformationKind::AssociationEndpoint)
}

fn stop_watcher(w: &DeviceWatcher) {
    if let Ok(s) = w.Status() {
        if s == DeviceWatcherStatus::Started || s == DeviceWatcherStatus::EnumerationCompleted { let _ = w.Stop(); }
    }
}

/// A property of the type the C# expects (`v is T`), or None.
fn value(d: &DeviceInformation, key: &str, want: PropertyType) -> Option<IPropertyValue> {
    let v = d.Properties().ok()?.Lookup(&HSTRING::from(key)).ok()?;
    let pv = v.cast::<IPropertyValue>().ok()?;
    (pv.Type().ok()? == want).then_some(pv)
}

fn is_connected(d: &DeviceInformation) -> bool {
    value(d, IS_CONNECTED, PropertyType::Boolean).and_then(|v| v.GetBoolean().ok()).unwrap_or(false)
}

fn container_of(d: &DeviceInformation) -> GUID {
    value(d, CONTAINER_KEY, PropertyType::Guid).and_then(|v| v.GetGuid().ok()).unwrap_or_else(GUID::zeroed)
}

fn kind_of(d: &DeviceInformation) -> BtKind {
    // Classic: the major device class. Low energy: the appearance category.
    if let Some(m) = value(d, COD_MAJOR, PropertyType::UInt8).and_then(|v| v.GetUInt8().ok()) {
        return match m { 4 => BtKind::Audio, 5 => BtKind::Input, 2 => BtKind::Phone, _ => BtKind::Other };
    }
    if let Some(c) = value(d, LE_CATEGORY, PropertyType::UInt16).and_then(|v| v.GetUInt16().ok()) {
        return match c { 15 => BtKind::Input, 1 => BtKind::Phone, 0x21 | 0x25 | 0x26 => BtKind::Audio, _ => BtKind::Other };
    }
    BtKind::Other
}

/// The device's Bluetooth address ("aa:bb:cc:dd:ee:ff"), from its property or else the end of its id.
fn address_of(d: &DeviceInformation) -> Option<u64> {
    let text = value(d, ADDRESS_KEY, PropertyType::String).and_then(|v| v.GetString().ok()).map(|s| s.to_string())
        .or_else(|| d.Id().ok().map(|i| i.to_string()).and_then(|i| i.get(i.len().saturating_sub(17)..).map(str::to_owned)))?;
    parse_address(&text)
}

fn parse_address(s: &str) -> Option<u64> {
    let hex: String = s.chars().filter(|c| *c != ':' && *c != '-').collect();
    (hex.len() == 12).then(|| u64::from_str_radix(&hex, 16).ok()).flatten()
}

fn name_of(d: &DeviceInformation) -> String { d.Name().map(|n| n.to_string()).unwrap_or_default() }

/// Each listed device's container (the physical device), for connecting it later (Device.Container in the C#).
static CONTAINERS: Mutex<Option<HashMap<String, GUID>>> = Mutex::new(None);
/// Each listed device's Bluetooth address, for disconnecting one that isn't headphones or a speaker.
static ADDRESSES: Mutex<Option<HashMap<String, u64>>> = Mutex::new(None);

/// The paired devices, connected first; None when Windows didn't say in time (BtDevices.PairedAsync).
pub fn bt_paired() -> Option<Vec<BtDevice>> {
    if fake() { return Some(fake_paired()); }
    let _com = Com::mta();
    // Which devices can be connected from here comes from Windows' audio endpoints. On some PCs asking a
    // disconnected device's endpoint never returns, so it gets a few seconds; without it the devices are still
    // listed (the ones it knew from an earlier look keep their Connect button). The connected ones are read on
    // their own as well: that never hangs, so a connected headset always gets its Disconnect button.
    let audio_slot = btaudio::containers();
    let active_slot = btaudio::connected_containers();
    let all = paired_read(Duration::from_secs(8), "bluetooth paired")?;
    let mut audio = audio_slot.wait(Duration::from_secs(4), "bluetooth audio lookup").unwrap_or_else(btaudio::last_known);
    if let Some(active) = active_slot.wait(Duration::from_secs(3), "bluetooth connected audio lookup") { btaudio::remember(&active); }
    audio.extend(btaudio::remembered());

    struct Found { d: BtDevice, cid: GUID, addr: Option<u64> }
    let mut found = Vec::new();
    for d in &all {
        let name = name_of(d);
        if name.trim().is_empty() { continue; }
        let Ok(id) = d.Id().map(|i| i.to_string()) else { continue };
        let cid = container_of(d);
        let can = cid != GUID::zeroed() && audio.contains(&cid);
        found.push(Found { d: BtDevice { id, name, connected: is_connected(d), battery: None, kind: kind_of(d), can_switch: can }, cid, addr: address_of(d) });
    }
    // A device that speaks both kinds of Bluetooth shows up twice: keep one, connected if either is.
    let mut groups: Vec<(String, Vec<Found>)> = Vec::new();
    for f in found {
        let key = if f.cid == GUID::zeroed() { format!("id:{}", f.d.id) } else { guid_text(&f.cid) };
        match groups.iter_mut().find(|g| g.0 == key) { Some(g) => g.1.push(f), None => groups.push((key, vec![f])) }
    }
    let mut list: Vec<Found> = groups.into_iter().filter_map(|(_, g)| {
        let connected = g.iter().any(|f| f.d.connected);
        let can = g.iter().any(|f| f.d.can_switch);
        let pick = g.iter().position(|f| f.d.connected).unwrap_or(0);
        let mut f = g.into_iter().nth(pick)?;
        f.d.connected = connected;
        f.d.can_switch = can;
        Some(f)
    }).collect();
    for f in list.iter_mut() {
        if f.cid != GUID::zeroed() && f.d.connected { f.d.battery = battery(f.cid); }
    }
    {
        let mut m = CONTAINERS.lock().unwrap_or_else(|e| e.into_inner());
        let m = m.get_or_insert_with(HashMap::new);
        for f in &list { m.insert(f.d.id.clone(), f.cid); }
        let mut a = ADDRESSES.lock().unwrap_or_else(|e| e.into_inner());
        let a = a.get_or_insert_with(HashMap::new);
        for f in &list { if let Some(x) = f.addr { a.insert(f.d.id.clone(), x); } }
    }
    let mut out: Vec<BtDevice> = list.into_iter().map(|f| f.d).collect();
    out.sort_by(|a, b| b.connected.cmp(&a.connected).then_with(|| culture_cmp(&a.name, &b.name)));
    Some(out)
}

fn battery(container: GUID) -> Option<u8> {
    let r = (|| -> windows::core::Result<Option<u8>> {
        let q = HSTRING::from(format!("System.Devices.ContainerId:=\"{{{}}}\"", guid_text(&container)));
        let keys = IIterable::<HSTRING>::try_from(vec![HSTRING::from(BATTERY_KEY)])?;
        let op = DeviceInformation::FindAllAsyncWithKindAqsFilterAndAdditionalProperties(&q, &keys, DeviceInformationKind::Device)?;
        let Some(parts) = within(&op, Duration::from_secs(3), "bluetooth battery lookup")? else { return Ok(None) };
        for p in parts {
            if let Some(b) = value(&p, BATTERY_KEY, PropertyType::UInt8).and_then(|v| v.GetUInt8().ok()) {
                if b <= 100 { return Ok(Some(b)); }
            }
        }
        Ok(None)
    })();
    r.unwrap_or_else(|e| { log_once("bluetooth battery", err_text(&e)); None })
}

/// The connected devices' names, sound devices first: empty when none is, None when Windows didn't answer in time
/// (BtDevices.ConnectedNamesAsync). Lighter than `bt_paired`: no audio or battery lookups.
pub fn bt_connected_names() -> Option<Vec<String>> {
    if fake() {
        let mut l: Vec<BtDevice> = fake_paired().into_iter().filter(|d| d.connected).collect();
        l.sort_by_key(|d| d.kind != BtKind::Audio);
        return Some(l.into_iter().map(|d| d.name).collect());
    }
    let _com = Com::mta();
    let all = paired_read(Duration::from_secs(4), "bluetooth connected names")?;
    let mut l: Vec<(String, bool)> = all.iter()
        .filter(|d| is_connected(d))
        .map(|d| (name_of(d), kind_of(d) == BtKind::Audio))
        .filter(|(n, _)| !n.trim().is_empty())
        .collect();
    l.sort_by_key(|(_, audio)| !*audio);
    let mut seen = HashSet::new();
    Some(l.into_iter().map(|(n, _)| n).filter(|n| seen.insert(n.clone())).collect())
}

// ── the paired devices, as watchers report them (BtDevices.PairedWatch) ──
// What Windows already knows arrives at once, where FindAllAsync waits for the whole look to finish, and on some
// PCs that look (a scan of the air around) takes longer than anyone waits. The watchers keep running while they're
// read, so a device that connects or disconnects shows straight away, and stop half a minute after the last read.

struct Paired {
    found: Vec<(String, DeviceInformation)>,
    watchers: Vec<DeviceWatcher>,
    generation: u64,
    completed: u32,
    ready: bool,
    /// The settle timer: the first report counts as done once nothing new has come for 1.5 s.
    last_add: Instant,
    last_read: Instant,
    idle_running: bool,
}

static PAIRED: Mutex<Option<Paired>> = Mutex::new(None);
static PAIRED_CV: Condvar = Condvar::new();
const SETTLE: Duration = Duration::from_millis(1500);
const IDLE: Duration = Duration::from_secs(30);

fn paired_lock() -> std::sync::MutexGuard<'static, Option<Paired>> { PAIRED.lock().unwrap_or_else(|e| e.into_inner()) }

/// The paired devices now, or None when the first report took longer than `limit` (logged once under `what`).
fn paired_read(limit: Duration, what: &str) -> Option<Vec<DeviceInformation>> {
    let mut g = paired_lock();
    let st = g.get_or_insert_with(|| Paired {
        found: Vec::new(), watchers: Vec::new(), generation: 0, completed: 0, ready: false,
        last_add: Instant::now(), last_read: Instant::now(), idle_running: false,
    });
    let dead = st.watchers.is_empty() || st.watchers.iter().any(|w| matches!(w.Status(), Ok(DeviceWatcherStatus::Aborted) | Ok(DeviceWatcherStatus::Stopped) | Err(_)));
    let (old, new) = if dead { start_paired(st) } else { (Vec::new(), Vec::new()) };
    st.last_read = Instant::now();
    if !st.idle_running {
        st.idle_running = true;
        if std::thread::Builder::new().name("BarDock bluetooth idle".into()).spawn(idle_stop).is_err() { st.idle_running = false; }
    }
    if dead {
        // Started and stopped outside the lock, which their events take.
        drop(g);
        for w in &old { stop_watcher(w); }
        let mut failed = None;
        for w in &new { if let Err(e) = w.Start() { failed = Some(e); } }
        g = paired_lock();
        if let Some(e) = failed {
            log_once("bluetooth paired watch", err_text(&e));
            if let Some(st) = g.as_mut() { st.ready = true; }
        }
    }
    let end = Instant::now() + limit;
    loop {
        let st = g.as_mut()?;
        if !st.ready && st.last_add.elapsed() >= SETTLE { st.ready = true; }
        if st.ready { return Some(st.found.iter().map(|(_, d)| d.clone()).collect()); }
        let now = Instant::now();
        if now >= end {
            log_once(what, format!("no answer after {} s", limit.as_secs()));
            return None;
        }
        let wake = end.min(st.last_add + SETTLE).max(now + Duration::from_millis(1));
        g = PAIRED_CV.wait_timeout(g, wake - now).unwrap_or_else(|e| e.into_inner()).0;
    }
}

/// Stop the watchers half a minute after the last read.
fn idle_stop() {
    loop {
        let rest = {
            let mut g = paired_lock();
            let Some(st) = g.as_mut() else { return };
            let due = st.last_read + IDLE;
            let now = Instant::now();
            if now >= due {
                let old = stop_paired(st);
                st.idle_running = false;
                drop(g);
                for w in &old { stop_watcher(w); }
                return;
            }
            due - now
        };
        std::thread::sleep(rest);
    }
}

/// Retire the watchers (under the lock): their events are ignored from now on. Returns them, to be stopped once
/// the lock is let go.
fn stop_paired(st: &mut Paired) -> Vec<DeviceWatcher> {
    st.generation += 1;
    std::mem::take(&mut st.watchers)
}

/// Make both watchers afresh (under the lock); returns the old ones to stop and the new ones to start, once the
/// lock is let go. The first report counts as done when both say they've listed everything, or once nothing new
/// has come for a moment and a half.
fn start_paired(st: &mut Paired) -> (Vec<DeviceWatcher>, Vec<DeviceWatcher>) {
    let old = stop_paired(st);
    let gen = st.generation;
    st.found.clear();
    st.completed = 0;
    st.ready = false;
    st.last_add = Instant::now();
    let r = (|| -> windows::core::Result<()> {
        for proto in [CLASSIC_PROTO, LE_PROTO] {
            let w = watcher(proto, true)?;
            w.Added(&TypedEventHandler::new(move |_: &Option<DeviceWatcher>, d: &Option<DeviceInformation>| {
                let Some(d) = d else { return Ok(()) };
                let id = d.Id()?.to_string();
                let mut g = paired_lock();
                let Some(st) = g.as_mut() else { return Ok(()) };
                if st.generation != gen { return Ok(()); }
                match st.found.iter_mut().find(|(i, _)| *i == id) { Some(e) => e.1 = d.clone(), None => st.found.push((id, d.clone())) }
                if !st.ready { st.last_add = Instant::now(); }
                Ok(())
            }))?;
            w.Updated(&TypedEventHandler::new(move |_: &Option<DeviceWatcher>, u: &Option<DeviceInformationUpdate>| {
                let Some(u) = u else { return Ok(()) };
                let id = u.Id()?.to_string();
                let g = paired_lock();
                if let Some(st) = g.as_ref() {
                    if st.generation == gen {
                        if let Some((_, d)) = st.found.iter().find(|(i, _)| *i == id) { d.Update(u)?; }
                    }
                }
                Ok(())
            }))?;
            w.Removed(&TypedEventHandler::new(move |_: &Option<DeviceWatcher>, u: &Option<DeviceInformationUpdate>| {
                let Some(u) = u else { return Ok(()) };
                let id = u.Id()?.to_string();
                let mut g = paired_lock();
                if let Some(st) = g.as_mut() {
                    if st.generation == gen { st.found.retain(|(i, _)| *i != id); }
                }
                Ok(())
            }))?;
            w.EnumerationCompleted(&TypedEventHandler::new(move |_: &Option<DeviceWatcher>, _: &Option<windows::core::IInspectable>| {
                let mut g = paired_lock();
                if let Some(st) = g.as_mut() {
                    if st.generation == gen {
                        st.completed += 1;
                        if st.completed == 2 { st.ready = true; PAIRED_CV.notify_all(); }
                    }
                }
                Ok(())
            }))?;
            st.watchers.push(w);
        }
        Ok(())
    })();
    if let Err(e) = r {
        log_once("bluetooth paired watch", err_text(&e));
        st.ready = true;
    }
    (old, st.watchers.clone())
}

// ── nearby devices (BtDevices.Nearby) ──

fn nearby_add(found: &Mutex<Vec<BtDevice>>, id: String, name: String, kind: BtKind) -> bool {
    // Low-energy beacons without a name, or named after their address, aren't something to pair with.
    if name.trim().is_empty() || (name.starts_with("Bluetooth ") && name.contains(':')) { return false; }
    let d = BtDevice { id: id.clone(), name, connected: false, battery: None, kind, can_switch: false };
    let mut f = found.lock().unwrap_or_else(|e| e.into_inner());
    match f.iter_mut().find(|x| x.id == id) { Some(x) => *x = d, None => f.push(d) }
    true
}

fn nearby_list(found: &Mutex<Vec<BtDevice>>) -> Vec<BtDevice> {
    let mut l = found.lock().unwrap_or_else(|e| e.into_inner()).clone();
    l.sort_by(|a, b| culture_cmp(&a.name, &b.name));
    l.truncate(8);
    l
}

/// Start watching for unpaired devices; `changed` runs (on Windows' thread) after each change.
fn nearby_start(found: Arc<Mutex<Vec<BtDevice>>>, changed: Arc<dyn Fn() + Send + Sync>) -> Vec<DeviceWatcher> {
    let mut watchers = Vec::new();
    let r = (|| -> windows::core::Result<()> {
        for proto in [CLASSIC_PROTO, LE_PROTO] {
            let w = watcher(proto, false)?;
            let (f, c) = (found.clone(), changed.clone());
            w.Added(&TypedEventHandler::new(move |_: &Option<DeviceWatcher>, d: &Option<DeviceInformation>| {
                let Some(d) = d else { return Ok(()) };
                if nearby_add(&f, d.Id()?.to_string(), name_of(d), kind_of(d)) { c(); }
                Ok(())
            }))?;
            w.Updated(&TypedEventHandler::new(|_: &Option<DeviceWatcher>, _: &Option<DeviceInformationUpdate>| Ok(())))?;
            let (f, c) = (found.clone(), changed.clone());
            w.Removed(&TypedEventHandler::new(move |_: &Option<DeviceWatcher>, u: &Option<DeviceInformationUpdate>| {
                let Some(u) = u else { return Ok(()) };
                let id = u.Id()?.to_string();
                let removed = {
                    let mut l = f.lock().unwrap_or_else(|e| e.into_inner());
                    let n = l.len();
                    l.retain(|d| d.id != id);
                    l.len() != n
                };
                if removed { c(); }
                Ok(())
            }))?;
            w.Start()?;
            watchers.push(w);
        }
        Ok(())
    })();
    if let Err(e) = r { log_once("bluetooth nearby", err_text(&e)); }
    watchers
}

fn fake_nearby() -> Vec<BtDevice> {
    let d = |id: &str, name: &str| BtDevice { id: id.into(), name: name.into(), connected: false, battery: None, kind: BtKind::Audio, can_switch: false };
    vec![d("e", "Earbuds"), d("s", "Speaker")]
}

/// Devices nearby that aren't paired (BtDevices.Nearby), at most 8, by name. Looks for 6 seconds; for a list that
/// fills in as devices are found, use `bt_nearby_watch`.
pub fn bt_nearby() -> Vec<BtDevice> {
    if fake() { std::thread::sleep(Duration::from_secs(2)); return fake_nearby(); }
    let _com = Com::mta();
    let found = Arc::new(Mutex::new(Vec::new()));
    let watchers = nearby_start(found.clone(), Arc::new(|| {}));
    if watchers.is_empty() { return Vec::new(); }
    std::thread::sleep(Duration::from_secs(6));
    for w in &watchers { stop_watcher(w); }
    nearby_list(&found)
}

type NearbyFn = Rc<dyn Fn(Vec<BtDevice>)>;

thread_local! {
    static NEARBY: RefCell<HashMap<u64, NearbyFn>> = RefCell::new(HashMap::new());
    static NEARBY_NEXT: Cell<u64> = const { Cell::new(1) };
}

/// A watch for nearby devices (BtDevices.Nearby, while the list is open). Dropping it stops the watch.
pub struct NearbyWatch { id: u64, watchers: Rc<RefCell<Vec<DeviceWatcher>>> }

impl Drop for NearbyWatch {
    fn drop(&mut self) {
        for w in self.watchers.borrow_mut().drain(..) { stop_watcher(&w); }
        let id = self.id;
        NEARBY.with(|n| n.borrow_mut().remove(&id));
    }
}

/// Watch for devices nearby that aren't paired yet: `on_change` gets the list (at most 8, by name) on the UI thread
/// each time it changes, until the returned watch is dropped. Call on the UI thread; doesn't block.
pub fn bt_nearby_watch(on_change: impl Fn(Vec<BtDevice>) + 'static) -> NearbyWatch {
    super::work::init();
    let id = NEARBY_NEXT.with(|n| { let id = n.get(); n.set(id + 1); id });
    NEARBY.with(|n| n.borrow_mut().insert(id, Rc::new(on_change)));
    let tell = move |list: Vec<BtDevice>| {
        super::work::to_ui(move || {
            if let Some(f) = NEARBY.with(|n| n.borrow().get(&id).cloned()) { f(list); }
        });
    };
    if fake() {
        let _ = std::thread::Builder::new().name("BarDock bluetooth nearby".into()).spawn(move || {
            std::thread::sleep(Duration::from_secs(2));
            tell(fake_nearby());
        });
        return NearbyWatch { id, watchers: Rc::default() };
    }
    // Making the watchers can take Windows seconds (it parses their device query), so it's done on a worker; they
    // come back to the watch, or are stopped at once if the list closed meanwhile.
    let watchers: Rc<RefCell<Vec<DeviceWatcher>>> = Rc::default();
    let keep = watchers.clone();
    super::work::run(move || {
        let found: Arc<Mutex<Vec<BtDevice>>> = Arc::new(Mutex::new(Vec::new()));
        let f = found.clone();
        nearby_start(found, Arc::new(move || tell(nearby_list(&f))))
    }, move |started: Vec<DeviceWatcher>| {
        if NEARBY.with(|n| n.borrow().contains_key(&id)) { keep.borrow_mut().extend(started); }
        else { for w in &started { stop_watcher(w); } }
    });
    NearbyWatch { id, watchers }
}

/// Pair a nearby device (BtDevices.PairAsync). Devices that only need a yes are paired here; one that needs a PIN
/// returns false, and the caller opens Windows' Bluetooth settings to finish there.
pub fn bt_pair(id: &str) -> bool {
    if fake() { std::thread::sleep(Duration::from_millis(1500)); return true; }
    let _com = Com::mta();
    let r = (|| -> windows::core::Result<DevicePairingResultStatus> {
        let d = DeviceInformation::CreateFromIdAsync(&HSTRING::from(id))?.get()?;
        let custom = d.Pairing()?.Custom()?;
        let token = custom.PairingRequested(&TypedEventHandler::new(|_: &Option<DeviceInformationCustomPairing>, a: &Option<DevicePairingRequestedEventArgs>| {
            if let Some(a) = a { if a.PairingKind()? == DevicePairingKinds::ConfirmOnly { a.Accept()?; } }
            Ok(())
        }))?;
        let r = custom.PairAsync(DevicePairingKinds::ConfirmOnly)?.get();
        let _ = custom.RemovePairingRequested(token);
        r?.Status()
    })();
    match r {
        Ok(s) => {
            crate::log(&format!("bluetooth pair: {}", pairing_name(s)));
            s == DevicePairingResultStatus::Paired || s == DevicePairingResultStatus::AlreadyPaired
        }
        Err(e) => { crate::log(&format!("bluetooth pair: {}", e.message())); false }
    }
}

fn pairing_name(s: DevicePairingResultStatus) -> String {
    const NAMES: [&str; 20] = ["Paired", "NotReadyToPair", "NotPaired", "AlreadyPaired", "ConnectionRejected", "TooManyConnections",
        "HardwareFailure", "AuthenticationTimeout", "AuthenticationNotAllowed", "AuthenticationFailure", "NoSupportedProfiles",
        "ProtectionLevelCouldNotBeMet", "AccessDenied", "InvalidCeremonyData", "PairingCanceled", "OperationAlreadyInProgress",
        "RequiredHandlerNotRegistered", "RejectedByHandler", "RemoteDeviceHasAssociation", "Failed"];
    usize::try_from(s.0).ok().and_then(|i| NAMES.get(i)).map(|n| n.to_string()).unwrap_or_else(|| s.0.to_string())
}

/// Connect or disconnect an audio device (BtDevices.SetConnectedAsync): Some(true) when Windows took the request,
/// Some(false) when it refused, None when it hasn't answered in 12 s (the device may well have switched anyway:
/// read the list again to see).
pub fn bt_set_connected(d: &BtDevice, connect: bool) -> Option<bool> {
    if fake() {
        // Like a real headset: Windows takes the request at once, the device follows a few seconds later.
        // The game controller never answers, to show what happens then.
        std::thread::sleep(Duration::from_millis(300));
        if d.id != "g" {
            FAKE_SWITCH.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new)
                .insert(d.id.clone(), (connect, Instant::now() + Duration::from_secs(4)));
        }
        return Some(true);
    }
    let cid = CONTAINERS.lock().unwrap_or_else(|e| e.into_inner()).as_ref().and_then(|m| m.get(&d.id).copied()).unwrap_or_else(GUID::zeroed);
    // Headphones and speakers through their sound driver, as Windows' sound flyout does; anything else (and a
    // sound device whose driver didn't take it) is disconnected through the Bluetooth radio.
    let audio = if d.can_switch {
        btaudio::set_connected(cid, connect).wait(Duration::from_secs(12), if connect { "bluetooth connect" } else { "bluetooth disconnect" })
    } else { Some(false) };
    if connect || audio != Some(false) { return audio; }
    let addr = ADDRESSES.lock().unwrap_or_else(|e| e.into_inner()).as_ref().and_then(|m| m.get(&d.id).copied());
    Some(addr.is_some_and(radio_disconnect))
}

/// Ask each Bluetooth radio to drop its link to the device (IOCTL_BTH_DISCONNECT_DEVICE): true when one did.
fn radio_disconnect(addr: u64) -> bool {
    use windows::Win32::Devices::Bluetooth::*;
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::System::IO::DeviceIoControl;
    const IOCTL_BTH_DISCONNECT_DEVICE: u32 = 0x41000C;
    let params = BLUETOOTH_FIND_RADIO_PARAMS { dwSize: std::mem::size_of::<BLUETOOTH_FIND_RADIO_PARAMS>() as u32 };
    let mut radio = HANDLE::default();
    // SAFETY: `params` is sized as the call expects and `radio` is a local it fills in.
    let Ok(find) = (unsafe { BluetoothFindFirstRadio(&params, &mut radio) }) else {
        crate::log("bluetooth disconnect: no radio");
        return false;
    };
    let mut done = false;
    loop {
        let mut ret = 0u32;
        // SAFETY: `radio` is the open radio handle just found; the input is the 8-byte address, a local, and
        // there's no output buffer.
        let r = unsafe { DeviceIoControl(radio, IOCTL_BTH_DISCONNECT_DEVICE, Some(&addr as *const u64 as *const _), 8, None, 0, Some(&mut ret), None) };
        match &r { Ok(()) => done = true, Err(e) => crate::log(&format!("bluetooth disconnect: {}", err_text(e))) }
        // SAFETY: `radio` was opened by the find call and is closed once.
        unsafe { let _ = CloseHandle(radio); }
        // SAFETY: `find` is the live search handle.
        if done || unsafe { BluetoothFindNextRadio(find, &mut radio) }.is_err() { break; }
    }
    // SAFETY: `find` is the live search handle, closed once.
    unsafe { let _ = BluetoothFindRadioClose(find); }
    done
}

static FAKE_SWITCH: Mutex<Option<HashMap<String, (bool, Instant)>>> = Mutex::new(None);

fn fake_paired() -> Vec<BtDevice> {
    let sw = FAKE_SWITCH.lock().unwrap_or_else(|e| e.into_inner()).clone().unwrap_or_default();
    let on = |id: &str, start: bool| match sw.get(id) { Some(&(on, at)) => if Instant::now() >= at { on } else { !on }, None => start };
    let d = |id: &str, name: &str, start: bool, bat: u8, kind: BtKind, can: bool| {
        let c = on(id, start);
        BtDevice { id: id.into(), name: name.into(), connected: c, battery: c.then_some(bat), kind, can_switch: can }
    };
    vec![
        d("h", "Headphones", true, 80, BtKind::Audio, true),
        d("k", "Keyboard", true, 55, BtKind::Input, false),
        d("g", "Game controller", false, 0, BtKind::Other, true),
    ]
}
