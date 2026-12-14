//! The network the PC is on (SystemStatus.Network), the Wi-Fi network's name (SystemControls.WifiName) and its
//! signal, and Windows' notifications that something about the network changed.
#![allow(dead_code)]

use std::sync::atomic::{AtomicBool, Ordering};

use windows::core::GUID;
use windows::Networking::Connectivity::{NetworkConnectivityLevel, NetworkInformation};
use windows::Win32::Foundation::{BOOLEAN, ERROR_BUFFER_OVERFLOW, HANDLE};
use windows::Win32::NetworkManagement::IpHelper::*;
use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
use windows::Win32::NetworkManagement::WiFi::*;
use windows::Win32::Networking::WinSock::AF_UNSPEC;

use super::util::log_once;
use super::Net;

const IF_TYPE_LOOPBACK: u32 = 24;
const IF_TYPE_TUNNEL: u32 = 131;
const IF_TYPE_WIFI: u32 = 71;

/// The adapters, walked with `f` (GetAdaptersAddresses, gateways included).
pub(super) fn adapters(mut f: impl FnMut(&IP_ADAPTER_ADDRESSES_LH)) -> bool {
    let flags = GAA_FLAG_INCLUDE_GATEWAYS | GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
    let mut size: u32 = 16 * 1024;
    for _ in 0..4 {
        let mut buf = vec![0u64; (size as usize).div_ceil(8)];
        let p = buf.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH;
        // SAFETY: `buf` has at least `size` bytes, 8-aligned like the struct, and `size` is updated by the call when it's too small.
        let r = unsafe { GetAdaptersAddresses(AF_UNSPEC.0 as u32, flags, None, Some(p), &mut size) };
        if r == ERROR_BUFFER_OVERFLOW.0 { continue; }
        if r != 0 { return false; }
        let mut a = p as *const IP_ADAPTER_ADDRESSES_LH;
        while !a.is_null() {
            // SAFETY: `a` is the first entry or a Next link GetAdaptersAddresses wrote into `buf`, which is alive and unchanged here.
            unsafe { f(&*a); a = (*a).Next; }
        }
        return true;
    }
    false
}

fn description(a: &IP_ADAPTER_ADDRESSES_LH) -> String {
    if a.Description.is_null() { return String::new(); }
    // SAFETY: Description was just checked non-null; it's a NUL-terminated string inside the adapter buffer that `a` borrows.
    unsafe { a.Description.to_string().unwrap_or_default() }
}

/// SystemStatus.Network: an adapter that's up, not loopback or a tunnel, not virtual or Hyper-V, with a gateway.
pub(super) fn network() -> Net {
    let (mut wifi, mut any) = (false, false);
    let ok = adapters(|a| {
        if a.OperStatus != IfOperStatusUp || a.IfType == IF_TYPE_LOOPBACK || a.IfType == IF_TYPE_TUNNEL { return; }
        let d = description(a).to_lowercase();
        if d.contains("virtual") || d.contains("hyper-v") || a.FirstGatewayAddress.is_null() { return; }
        any = true;
        if a.IfType == IF_TYPE_WIFI { wifi = true; }
    });
    if !ok { return Net::Offline; }
    if wifi { Net::Wifi } else if any { Net::Wired } else { Net::Offline }
}

/// The connected Wi-Fi network's name and signal quality (0–100) from wlanapi, for the first connected
/// interface; the name is empty when Windows keeps it back (newer Windows gives it only with location access).
fn wlan_current() -> Option<(String, u32)> {
    // SAFETY: `h`, `ver`, `list`, `size` and `data` are locals; `list` holds dwNumberOfItems entries and, for this opcode,
    // `data` holds `size` bytes of a WLAN_CONNECTION_ATTRIBUTES, read only as far as checked; both are freed once and not used after.
    unsafe {
        let mut h = HANDLE::default();
        let mut ver = 0u32;
        if WlanOpenHandle(2, None, &mut ver, &mut h) != 0 { return None; }
        let mut list: *mut WLAN_INTERFACE_INFO_LIST = std::ptr::null_mut();
        let mut found = None;
        if WlanEnumInterfaces(h, None, &mut list) == 0 && !list.is_null() {
            let n = (*list).dwNumberOfItems as usize;
            let items = std::slice::from_raw_parts((*list).InterfaceInfo.as_ptr(), n);
            for it in items {
                if it.isState != wlan_interface_state_connected { continue; }
                let mut size = 0u32;
                let mut data: *mut core::ffi::c_void = std::ptr::null_mut();
                let id: GUID = it.InterfaceGuid;
                if WlanQueryInterface(h, &id, wlan_intf_opcode_current_connection, None, &mut size, &mut data, None) != 0 || data.is_null() { continue; }
                let mut got = None;
                // As far as the signal quality, the last field read (the C# checks as far as the SSID). Read through the
                // pointer, field by field, so nothing past what was checked is touched.
                let assoc = std::mem::offset_of!(WLAN_CONNECTION_ATTRIBUTES, wlanAssociationAttributes);
                if size as usize >= assoc + std::mem::offset_of!(WLAN_ASSOCIATION_ATTRIBUTES, wlanSignalQuality) + 4 {
                    let c = data as *const WLAN_CONNECTION_ATTRIBUTES;
                    let s: DOT11_SSID = std::ptr::addr_of!((*c).wlanAssociationAttributes.dot11Ssid).read_unaligned();
                    let q: u32 = std::ptr::addr_of!((*c).wlanAssociationAttributes.wlanSignalQuality).read_unaligned();
                    let len = (s.uSSIDLength as usize).min(32);
                    got = Some((String::from_utf8_lossy(&s.ucSSID[..len]).into_owned(), q));
                }
                WlanFreeMemory(data);
                if got.is_some() { found = got; break; }
            }
        }
        if !list.is_null() { WlanFreeMemory(list as *const _); }
        WlanCloseHandle(h, None);
        found
    }
}

/// The connected Wi-Fi profile (name, signal bars) from WinRT: the fallback for the name.
fn wifi_profile() -> Option<(String, Option<u8>)> {
    let r = (|| -> windows::core::Result<Option<(String, Option<u8>)>> {
        for p in NetworkInformation::GetConnectionProfiles()? {
            if p.IsWlanConnectionProfile()? && p.GetNetworkConnectivityLevel()? != NetworkConnectivityLevel::None {
                let bars = p.GetSignalBars().ok().and_then(|b| b.Value().ok());
                return Ok(Some((p.ProfileName()?.to_string(), bars)));
            }
        }
        Ok(None)
    })();
    match r {
        Ok(v) => v,
        Err(e) => { log_once("wifi profile", super::util::err_text(&e)); None }
    }
}

/// Bars 0–4 from wlanapi's signal quality (0–100).
fn bars(quality: u32) -> u8 {
    match quality { 0 => 0, 1..=24 => 1, 25..=49 => 2, 50..=74 => 3, _ => 4 }
}

/// SystemControls.WifiName, with the signal: the name ("" when unknown) and 0–4 bars. COM must be set up.
pub(super) fn wifi() -> (String, u8) {
    let cur = wlan_current();
    let (mut name, mut sig) = match &cur { Some((n, q)) => (n.clone(), bars(*q)), None => (String::new(), 0) };
    if name.is_empty() || cur.is_none() {
        if let Some((n, b)) = wifi_profile() {
            if name.is_empty() { name = n; }
            if cur.is_none() { sig = b.unwrap_or(0).min(4); }
        }
    }
    (name, sig)
}

/// SystemControls.WifiName: the Wi-Fi network's name, or None when the PC isn't on one. COM must be set up.
pub fn wifi_name() -> Option<String> {
    if network() != Net::Wifi { return None; }
    let (name, _) = wifi();
    if name.is_empty() { None } else { Some(name) }
}

// ── notifications ──

static WATCHING: AtomicBool = AtomicBool::new(false);

unsafe extern "system" fn on_iface(_ctx: *const core::ffi::c_void, _row: *const MIB_IPINTERFACE_ROW, _kind: MIB_NOTIFICATION_TYPE) {
    super::net_changed();
}

unsafe extern "system" fn on_route(_ctx: *const core::ffi::c_void, _row: *const MIB_IPFORWARD_ROW2, _kind: MIB_NOTIFICATION_TYPE) {
    super::net_changed();
}

/// Hear Windows say an interface or a route changed (once; the handles are kept for the app's life).
pub(super) fn watch() {
    if WATCHING.swap(true, Ordering::Relaxed) { return; }
    // SAFETY: the callbacks have the PIPINTERFACE_CHANGE_CALLBACK / PIPFORWARD_CHANGE_CALLBACK signatures and need no
    // context; the handles are locals that are kept registered for the app's life.
    unsafe {
        let mut h1 = HANDLE::default();
        let r = NotifyIpInterfaceChange(AF_UNSPEC, Some(on_iface), None, BOOLEAN(0), &mut h1);
        if r.is_err() { log_once("network watch", format!("interface changes: {}", r.0)); }
        let mut h2 = HANDLE::default();
        let r = NotifyRouteChange2(AF_UNSPEC, Some(on_route), std::ptr::null(), BOOLEAN(0), &mut h2);
        if r.is_err() { log_once("network watch routes", format!("route changes: {}", r.0)); }
    }
}
