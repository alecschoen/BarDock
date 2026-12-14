//! Plumbing shared by sys: logging a failing area once (SystemControls.LogOnce), COM on the calling thread,
//! short-lived STA threads with a time limit (QuickToggles.OnSta, BtAudio.OnSta), waiting on a WinRT operation
//! with a time limit (BtDevices.Within), a result handed between threads (Slot), the registry, property stores.
#![allow(dead_code)]

use std::collections::HashSet;
use std::sync::{mpsc, Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use windows::core::{Interface, RuntimeType, GUID, HSTRING, PCWSTR, PWSTR};
use windows::Foundation::{AsyncOperationCompletedHandler, IAsyncInfo, IAsyncOperation};
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, WIN32_ERROR};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Registry::*;
use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, PROPERTYKEY};

static LOGGED: Mutex<Option<HashSet<String>>> = Mutex::new(None);

/// Write a failure to the log once per area, so a timer that keeps failing doesn't fill it.
pub fn log_once(area: &str, msg: impl std::fmt::Display) {
    {
        let mut g = LOGGED.lock().unwrap_or_else(|e| e.into_inner());
        if !g.get_or_insert_with(HashSet::new).insert(area.to_string()) { return; }
    }
    crate::log(&format!("{area}: {msg}"));
}

/// A WinRT/COM error as BarDock logs it: "0x80070005 Access is denied."
pub fn err_text(e: &windows::core::Error) -> String {
    format!("0x{:08X} {}", e.code().0 as u32, e.message()).trim_end().to_string()
}

pub use crate::win::Com;

/// Run `work` on its own STA thread named after `area`; an error is logged once under `area`. Waits at most
/// `limit` (forever with None); `fallback` when it failed or took longer.
pub fn on_sta<T: Send + 'static>(area: &'static str, fallback: T, limit: Option<Duration>,
                                 work: impl FnOnce() -> windows::core::Result<T> + Send + 'static) -> T {
    let (tx, rx) = mpsc::sync_channel::<T>(1);
    let spawned = std::thread::Builder::new().name(format!("BarDock {area}")).spawn(move || {
        let _com = Com::sta();
        match work() {
            Ok(v) => { let _ = tx.send(v); }
            Err(e) => log_once(area, err_text(&e)),
        }
    });
    if spawned.is_err() { log_once(area, "couldn't start a thread"); return fallback; }
    let got = match limit { Some(l) => rx.recv_timeout(l).ok(), None => rx.recv().ok() };
    got.unwrap_or(fallback)
}

/// The operation's result, or Ok(None) when it takes longer than `limit` (logged once under `what`, and the
/// operation is cancelled).
pub fn within<T: RuntimeType + 'static>(op: &IAsyncOperation<T>, limit: Duration, what: &str) -> windows::core::Result<Option<T>> {
    let (tx, rx) = mpsc::sync_channel::<()>(1);
    op.SetCompleted(&AsyncOperationCompletedHandler::new(move |_, _| { let _ = tx.try_send(()); Ok(()) }))?;
    if rx.recv_timeout(limit).is_ok() { return op.GetResults().map(Some); }
    if let Ok(i) = op.cast::<IAsyncInfo>() { let _ = i.Cancel(); }
    log_once(what, format!("no answer after {} s", limit.as_secs()));
    Ok(None)
}

/// A result one thread hands to others that wait for it with a time limit (a shared Task in the C#).
pub struct Slot<T> { v: Mutex<Option<T>>, cv: Condvar }

impl<T: Clone> Slot<T> {
    pub fn new() -> Arc<Slot<T>> { Arc::new(Slot { v: Mutex::new(None), cv: Condvar::new() }) }
    pub fn set(&self, v: T) {
        *self.v.lock().unwrap_or_else(|e| e.into_inner()) = Some(v);
        self.cv.notify_all();
    }
    pub fn done(&self) -> bool { self.v.lock().unwrap_or_else(|e| e.into_inner()).is_some() }
    /// The value, or None (logged once under `what`) when it isn't there within `limit`.
    pub fn wait(&self, limit: Duration, what: &str) -> Option<T> {
        let end = Instant::now() + limit;
        let mut g = self.v.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if let Some(v) = g.as_ref() { return Some(v.clone()); }
            let now = Instant::now();
            if now >= end {
                log_once(what, format!("no answer after {} s", limit.as_secs()));
                return None;
            }
            g = self.cv.wait_timeout(g, end - now).unwrap_or_else(|e| e.into_inner()).0;
        }
    }
}

/// Round as .NET's Math.Round does (to even on a tie).
pub fn round_even(x: f64) -> f64 { x.round_ties_even() }

/// Compare two names roughly as .NET's culture-aware string comparer does: letters before case, lower case first.
pub fn culture_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    let (la, lb) = (a.to_lowercase(), b.to_lowercase());
    la.cmp(&lb).then_with(|| b.cmp(a))
}

/// A GUID as .NET's Guid.ToString() writes it: lower case, no braces.
pub fn guid_text(g: &GUID) -> String {
    format!("{:08x}-{:04x}-{:04x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}", g.data1, g.data2, g.data3,
            g.data4[0], g.data4[1], g.data4[2], g.data4[3], g.data4[4], g.data4[5], g.data4[6], g.data4[7])
}

/// A string COM allocated, freed after it's read.
pub unsafe fn take_pwstr(p: PWSTR) -> Option<String> {
    if p.is_null() { return None; }
    // SAFETY: the caller hands over a non-null, NUL-terminated string COM allocated and nobody else frees: it's
    // read, then freed once here and not touched again.
    unsafe {
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const _));
        s
    }
}

// ── the registry (HKEY_CURRENT_USER) ──

fn hkcu_get(sub: &str, name: &str, flags: REG_ROUTINE_FLAGS) -> Result<Option<(REG_VALUE_TYPE, Vec<u8>)>, WIN32_ERROR> {
    let (sub, name) = (HSTRING::from(sub), HSTRING::from(name));
    // SAFETY: `kind` and `size` are locals, and the second call writes at most `size` bytes into `buf`, which was made that
    // big from the first call's answer.
    unsafe {
        let mut size = 0u32;
        let mut kind = REG_VALUE_TYPE(0);
        let r = RegGetValueW(HKEY_CURRENT_USER, &sub, &name, flags, Some(&mut kind), None, Some(&mut size));
        if r == ERROR_FILE_NOT_FOUND { return Ok(None); }
        if r.is_err() { return Err(r); }
        let mut buf = vec![0u8; size as usize];
        let r = RegGetValueW(HKEY_CURRENT_USER, &sub, &name, flags, Some(&mut kind), Some(buf.as_mut_ptr() as *mut _), Some(&mut size));
        if r == ERROR_FILE_NOT_FOUND { return Ok(None); }
        if r.is_err() { return Err(r); }
        buf.truncate(size as usize);
        Ok(Some((kind, buf)))
    }
}

/// A DWORD under HKCU; None when the key or value isn't there or isn't a DWORD.
pub fn reg_dword(sub: &str, name: &str) -> Result<Option<u32>, String> {
    match hkcu_get(sub, name, RRF_RT_ANY) {
        Ok(Some((REG_DWORD, b))) if b.len() >= 4 => Ok(Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))),
        Ok(_) => Ok(None),
        Err(e) => Err(windows::core::Error::from(e.to_hresult()).message()),
    }
}

/// A binary value under HKCU; None when the key or value isn't there or isn't binary.
pub fn reg_binary(sub: &str, name: &str) -> Result<Option<Vec<u8>>, String> {
    match hkcu_get(sub, name, RRF_RT_ANY) {
        Ok(Some((REG_BINARY, b))) => Ok(Some(b)),
        Ok(_) => Ok(None),
        Err(e) => Err(windows::core::Error::from(e.to_hresult()).message()),
    }
}

/// Set a value under HKCU (the key is made when it isn't there).
pub fn reg_set(sub: &str, name: &str, kind: REG_VALUE_TYPE, data: &[u8]) -> Result<(), String> {
    let (sub, name) = (HSTRING::from(sub), HSTRING::from(name));
    // SAFETY: `key` is a local out-param, used only between a successful RegCreateKeyExW and its RegCloseKey; `data` is
    // a live slice.
    unsafe {
        let mut key = HKEY::default();
        let r = RegCreateKeyExW(HKEY_CURRENT_USER, &sub, 0, PCWSTR::null(), REG_OPTION_NON_VOLATILE, KEY_SET_VALUE, None, &mut key, None);
        if r.is_err() { return Err(windows::core::Error::from(r.to_hresult()).message()); }
        let r = RegSetValueExW(key, &name, 0, kind, Some(data));
        let _ = RegCloseKey(key);
        if r.is_err() { return Err(windows::core::Error::from(r.to_hresult()).message()); }
    }
    Ok(())
}

// ── property stores (PROPVARIANTs read only when they hold the expected type, as the C# does) ──

pub const VT_LPWSTR: u16 = 31;
pub const VT_UI4: u16 = 19;
pub const VT_CLSID: u16 = 72;

fn prop(store: &IPropertyStore, fmt: GUID, pid: u32) -> Option<windows::core::PROPVARIANT> {
    let key = PROPERTYKEY { fmtid: fmt, pid };
    // SAFETY: `store` is a live IPropertyStore and `key` a local PROPERTYKEY.
    unsafe { store.GetValue(&key).ok() }
}

pub fn prop_text(store: &IPropertyStore, fmt: GUID, pid: u32) -> Option<String> {
    let pv = prop(store, fmt, pid)?;
    // SAFETY: `pv` is our PROPVARIANT; the union is read as pwszVal only after vt says VT_LPWSTR and the pointer is
    // non-null, and the string belongs to `pv`, which outlives the read.
    unsafe {
        let raw = &pv.as_raw().Anonymous.Anonymous;
        if raw.vt != VT_LPWSTR || raw.Anonymous.pwszVal.is_null() { return None; }
        PWSTR(raw.Anonymous.pwszVal).to_string().ok()
    }
}

pub fn prop_u32(store: &IPropertyStore, fmt: GUID, pid: u32) -> Option<u32> {
    let pv = prop(store, fmt, pid)?;
    // SAFETY: `pv` is our PROPVARIANT, and ulVal is read only after vt says VT_UI4.
    unsafe {
        let raw = &pv.as_raw().Anonymous.Anonymous;
        if raw.vt != VT_UI4 { return None; }
        Some(raw.Anonymous.ulVal)
    }
}

pub fn prop_guid(store: &IPropertyStore, fmt: GUID, pid: u32) -> Option<GUID> {
    let pv = prop(store, fmt, pid)?;
    // SAFETY: `pv` is our PROPVARIANT; puuid is read only after vt says VT_CLSID and the pointer is non-null, and the GUID
    // belongs to `pv`, which is still alive.
    unsafe {
        let raw = &pv.as_raw().Anonymous.Anonymous;
        if raw.vt != VT_CLSID || raw.Anonymous.puuid.is_null() { return None; }
        let g = *raw.Anonymous.puuid;
        Some(GUID::from_values(g.data1, g.data2, g.data3, g.data4))
    }
}
