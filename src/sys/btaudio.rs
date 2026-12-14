//! Connecting and disconnecting Bluetooth headphones and speakers (BtAudio in RadioLists.cs). Windows has no public
//! call for it; its Bluetooth audio driver takes a "reconnect" or "disconnect" request on the device's sound
//! endpoint, which is what Windows' own sound flyout sends. Runs on short-lived STA threads, like the sound output
//! switch.
#![allow(non_snake_case)] // the COM interfaces below keep Windows' method names

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use windows::core::{interface, IUnknown, IUnknown_Vtbl, GUID, HRESULT, HSTRING};
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::*;

use super::util::{err_text, log_once, prop_guid, take_pwstr, Com, Slot};
use crate::win::CoCreateInstance;

const KSPROPSETID_BT_AUDIO: GUID = GUID::from_u128(0x7FA06C40_B8F6_4C7E_8556_E8C33A12E54D);
const RECONNECT_ID: u32 = 0;
const DISCONNECT_ID: u32 = 1;
const KSPROPERTY_TYPE_GET: u32 = 1;
const STATE_ACTIVE: u32 = 1;
const STATE_UNPLUGGED: u32 = 8;
const CONTAINER_FMT: GUID = GUID::from_u128(0x8C7ED206_3F8A_4827_B3AB_AE9E1FAEFC6C); // PKEY_Device_ContainerId, pid 2

#[repr(C)]
struct KsProperty { set: GUID, id: u32, flags: u32 }

#[interface("28F54685-06FD-11D2-B27A-00A0C9223196")]
unsafe trait IKsControl: IUnknown {
    fn KsProperty(&self, property: *const KsProperty, len: u32, data: *mut core::ffi::c_void, data_len: u32, returned: *mut u32) -> HRESULT;
    fn KsMethod(&self, method: *const KsProperty, len: u32, data: *mut core::ffi::c_void, data_len: u32, returned: *mut u32) -> HRESULT;
    fn KsEvent(&self, event: *const KsProperty, len: u32, data: *mut core::ffi::c_void, data_len: u32, returned: *mut u32) -> HRESULT;
}

fn enumerator() -> windows::core::Result<IMMDeviceEnumerator> {
    CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
}

fn container(d: &IMMDevice) -> Option<GUID> {
    // SAFETY: `d` is a live IMMDevice.
    let store = unsafe { d.OpenPropertyStore(STGM_READ) }.ok()?;
    prop_guid(&store, CONTAINER_FMT, 2)
}

/// The Bluetooth sound devices' filters, by their container (the physical device). Only the connected devices'
/// endpoints (`states` = active) is quick everywhere; on some PCs a disconnected device's endpoint never answers.
fn filters(en: &IMMDeviceEnumerator, states: u32, only: Option<GUID>) -> HashMap<GUID, Vec<String>> {
    let mut map: HashMap<GUID, Vec<String>> = HashMap::new();
    // SAFETY: `en` is a live enumerator.
    let Ok(all) = (unsafe { en.EnumAudioEndpoints(eAll, DEVICE_STATE(states)) }) else { return map };
    // SAFETY: `all` is the live collection just returned.
    let n = unsafe { all.GetCount() }.unwrap_or(0);
    for i in 0..n {
        let r = (|| -> windows::core::Result<()> {
            // SAFETY: `all` is live and `i` is below its GetCount.
            let ep = unsafe { all.Item(i)? };
            let Some(cid) = container(&ep) else { return Ok(()) };
            if only.is_some_and(|o| o != cid) { return Ok(()); }
            // SAFETY: `ep` is a live endpoint, and IDeviceTopology is what Activate is asked for.
            let topo: IDeviceTopology = unsafe { ep.Activate(CLSCTX_ALL, None)? };
            // SAFETY: `topo` is the live topology just activated.
            let conn = unsafe { topo.GetConnector(0)? };
            // SAFETY: `conn` is a live connector, and the id string it returns is ours to read and free once.
            let Some(filter) = (unsafe { take_pwstr(conn.GetDeviceIdConnectedTo()?) }) else { return Ok(()) };
            if !filter.to_lowercase().contains("bth") { return Ok(()); }
            let l = map.entry(cid).or_default();
            if !l.contains(&filter) { l.push(filter); }
            Ok(())
        })();
        if let Err(e) = r { log_once("bluetooth audio endpoint", err_text(&e)); }
    }
    map
}

/// Run `f` on a short-lived STA thread; its result lands in the returned slot (`fallback` when it failed).
fn on_sta<T: Clone + Send + 'static>(f: impl FnOnce() -> windows::core::Result<T> + Send + 'static, fallback: T) -> Arc<Slot<T>> {
    let slot = Slot::new();
    let s = slot.clone();
    let spawned = std::thread::Builder::new().name("BarDock bluetooth audio".into()).spawn(move || {
        let _com = Com::sta();
        match f() {
            Ok(v) => s.set(v),
            Err(e) => { log_once("bluetooth audio", err_text(&e)); s.set(fallback); }
        }
    });
    if spawned.is_err() { log_once("bluetooth audio", "couldn't start a thread"); }
    slot
}

/// A look that's still under way (one that hangs, say): callers share it instead of starting another.
static LOOKING: Mutex<Option<Arc<Slot<HashSet<GUID>>>>> = Mutex::new(None);
/// What the last finished look found (empty before one has finished).
static LAST_KNOWN: Mutex<Option<HashSet<GUID>>> = Mutex::new(None);
/// Every sound device seen switchable since BarDock started, so one disconnected from here keeps its Connect
/// button on a PC where the full look never finishes.
static REMEMBERED: Mutex<Option<HashSet<GUID>>> = Mutex::new(None);

pub fn last_known() -> HashSet<GUID> { LAST_KNOWN.lock().unwrap_or_else(|e| e.into_inner()).clone().unwrap_or_default() }
pub fn remembered() -> HashSet<GUID> { REMEMBERED.lock().unwrap_or_else(|e| e.into_inner()).clone().unwrap_or_default() }
pub fn remember(ids: &HashSet<GUID>) {
    REMEMBERED.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashSet::new).extend(ids.iter().copied());
}

/// The devices that can be connected and disconnected from here.
pub fn containers() -> Arc<Slot<HashSet<GUID>>> {
    let mut g = LOOKING.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(s) = g.as_ref() { if !s.done() { return s.clone(); } }
    let s = on_sta(|| {
        let found: HashSet<GUID> = filters(&enumerator()?, STATE_ACTIVE | STATE_UNPLUGGED, None).into_keys().collect();
        *LAST_KNOWN.lock().unwrap_or_else(|e| e.into_inner()) = Some(found.clone());
        remember(&found);
        Ok(found)
    }, HashSet::new());
    *g = Some(s.clone());
    s
}

/// The connected sound devices that can be disconnected from here; quick, as it reads only those.
pub fn connected_containers() -> Arc<Slot<HashSet<GUID>>> {
    on_sta(|| Ok(filters(&enumerator()?, STATE_ACTIVE, None).into_keys().collect()), HashSet::new())
}

/// Ask the device's Bluetooth audio driver to reconnect or disconnect it: true when one channel took it.
pub fn set_connected(container: GUID, connect: bool) -> Arc<Slot<bool>> {
    on_sta(move || {
        let en = enumerator()?;
        // Disconnecting needs only the connected device's endpoints, so it doesn't wait on a disconnected one.
        // Only this device's endpoints are asked, so another device's that never answers can't hold it up.
        let states = if connect { STATE_ACTIVE | STATE_UNPLUGGED } else { STATE_ACTIVE };
        let Some(list) = filters(&en, states, Some(container)).remove(&container) else { return Ok(false) };
        for f in list {
            // SAFETY: `en` is live, and the temporary HSTRING lasts until the call returns.
            let Ok(dev) = (unsafe { en.GetDevice(&HSTRING::from(f.as_str())) }) else { continue };
            // SAFETY: `dev` is a live device, and IKsControl is what Activate is asked for.
            let Ok(ks) = (unsafe { dev.Activate::<IKsControl>(CLSCTX_ALL, None) }) else { continue };
            let prop = KsProperty { set: KSPROPSETID_BT_AUDIO, id: if connect { RECONNECT_ID } else { DISCONNECT_ID }, flags: KSPROPERTY_TYPE_GET };
            let mut ret = 0u32;
            // SAFETY: `prop` is a KSPROPERTY-shaped repr(C) local whose size is passed; no data buffer is passed (null, length 0),
            // and `ret` is a local.
            let hr = unsafe { ks.KsProperty(&prop, std::mem::size_of::<KsProperty>() as u32, std::ptr::null_mut(), 0, &mut ret) };
            crate::log(&format!("bluetooth audio {}: 0x{:08X}", if connect { "connect" } else { "disconnect" }, hr.0 as u32));
            // One channel answering is enough: asking a speaker's other channel (its hands-free one) after that
            // can block for good, and the device is already connected by then.
            if hr.0 == 0 { return Ok(true); }
        }
        Ok(false)
    }, false)
}
