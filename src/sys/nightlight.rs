//! Night light (SystemControls.NightLight). Windows keeps its on/off state in a small binary value with no public
//! API. The layout below is the one Windows 10 and 11 write (documented by the open-source sem-reg project):
//!   43 42 01 00 0A 02 01 00 2A 06 <seconds since 1970, LEB128> 2A 2B 0E <body length, LEB128> 43 42 01
//!   body: 00 [10 00 when on] [D0 0A 02 when switched by hand] C6 14 <FILETIME, LEB128> 00 00 00 00
//! Before Night light was ever switched on, the value is just the header and an empty record:
//!   43 42 01 00 0A 02 01 00 2A 2A 00 00 00   (off)
//! Anything else is left alone and Settings opens instead.

use std::sync::Mutex;

use windows::Win32::System::Registry::REG_BINARY;
use windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime;

use super::util::{log_once, reg_binary, reg_set};

const KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\CloudStore\Store\DefaultAccount\Current\default$windows.data.bluelightreduction.bluelightreductionstate\windows.data.bluelightreduction.bluelightreductionstate";
const HEAD: [u8; 10] = [0x43, 0x42, 0x01, 0x00, 0x0A, 0x02, 0x01, 0x00, 0x2A, 0x06];
const NEVER_USED: [u8; 13] = [0x43, 0x42, 0x01, 0x00, 0x0A, 0x02, 0x01, 0x00, 0x2A, 0x2A, 0x00, 0x00, 0x00];

/// The stored state from before BarDock's last change (guarded: one change at a time).
static BEFORE: Mutex<Option<Vec<u8>>> = Mutex::new(None);

/// Whether Night light is on; None when its stored state isn't in a layout BarDock knows.
pub fn get() -> Option<bool> {
    match reg_binary(KEY, "Data") {
        Ok(None) => Some(false), // never used: it's off
        Ok(Some(d)) => parse(&d).map(|(on, _)| on),
        Err(e) => { log_once("night light", e); None }
    }
}

pub fn set(on: bool) -> bool {
    let mut before = BEFORE.lock().unwrap_or_else(|e| e.into_inner());
    let old = match reg_binary(KEY, "Data") {
        Ok(Some(d)) => d,
        Ok(None) => return false,
        Err(e) => { crate::log(&format!("night light set: {e}")); undo_locked(&before); return false; }
    };
    let Some((_, epoch)) = parse(&old) else {
        let shown: String = old.iter().take(64).map(|b| format!("{b:02X}")).collect();
        log_once("night light layout", format!("unexpected layout: {shown}"));
        return false;
    };
    let fresh = build(on, epoch);
    *before = Some(old.clone());
    if let Err(e) = reg_set(KEY, "Data", REG_BINARY, &fresh) { crate::log(&format!("night light set: {e}")); undo_locked(&before); return false; }
    // Read it back: if it doesn't say what we wrote, undo.
    if let Ok(Some(check)) = reg_binary(KEY, "Data") {
        if parse(&check).map(|(o, _)| o) == Some(on) { return true; }
    }
    crate::log("night light: the new state didn't read back, putting the old one back");
    let _ = reg_set(KEY, "Data", REG_BINARY, &old);
    false
}

/// Put back Night light's stored state from before BarDock's last change.
pub fn undo() { undo_locked(&BEFORE.lock().unwrap_or_else(|e| e.into_inner())); }

fn undo_locked(before: &Option<Vec<u8>>) {
    let Some(b) = before else { return };
    if let Err(e) = reg_set(KEY, "Data", REG_BINARY, b) { crate::log(&format!("night light undo: {e}")); }
}

/// On or off from the stored bytes and the change time, or None if they aren't in the known layout.
fn parse(d: &[u8]) -> Option<(bool, u64)> {
    if d == NEVER_USED { return Some((false, 0)); }
    let mut i = 0;
    if !expect(d, &mut i, &HEAD) { return None; }
    let epoch = read_leb(d, &mut i)?;
    if !expect(d, &mut i, &[0x2A, 0x2B, 0x0E]) { return None; }
    let body_len = read_leb(d, &mut i)?;
    if !expect(d, &mut i, &[0x43, 0x42, 0x01]) { return None; }
    if (d.len() - i) as u64 != body_len { return None; }
    if !expect(d, &mut i, &[0x00]) { return None; }
    let on = expect(d, &mut i, &[0x10, 0x00]);
    expect(d, &mut i, &[0xD0, 0x0A, 0x02]); // switched by hand rather than by the schedule
    if !expect(d, &mut i, &[0xC6, 0x14]) { return None; }
    read_leb(d, &mut i)?;
    if !expect(d, &mut i, &[0x00, 0x00, 0x00, 0x00]) { return None; }
    if i == d.len() { Some((on, epoch)) } else { None }
}

fn build(on: bool, old_epoch: u64) -> Vec<u8> {
    let mut body = vec![0x00];
    if on { body.extend_from_slice(&[0x10, 0x00]); }
    body.extend_from_slice(&[0xD0, 0x0A, 0x02]); // switched by hand
    body.extend_from_slice(&[0xC6, 0x14]);
    // SAFETY: GetSystemTimeAsFileTime takes no pointers and has no preconditions; it just returns the time.
    let ft = unsafe { GetSystemTimeAsFileTime() };
    write_leb(&mut body, ((ft.dwHighDateTime as u64) << 32) | ft.dwLowDateTime as u64);
    body.extend_from_slice(&[0x00, 0x00, 0x00, 0x00]);

    // The change time must move forward, or Windows ignores the new value.
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let mut all = HEAD.to_vec();
    write_leb(&mut all, now.max(old_epoch + 2));
    all.extend_from_slice(&[0x2A, 0x2B, 0x0E]);
    write_leb(&mut all, body.len() as u64);
    all.extend_from_slice(&[0x43, 0x42, 0x01]);
    all.extend_from_slice(&body);
    all
}

fn expect(d: &[u8], i: &mut usize, want: &[u8]) -> bool {
    if *i + want.len() > d.len() || &d[*i..*i + want.len()] != want { return false; }
    *i += want.len();
    true
}

fn read_leb(d: &[u8], i: &mut usize) -> Option<u64> {
    let mut value = 0u64;
    let mut shift = 0;
    while shift < 64 && *i < d.len() {
        let b = d[*i];
        *i += 1;
        value |= ((b & 0x7F) as u64) << shift;
        if b & 0x80 == 0 { return Some(value); }
        shift += 7;
    }
    None
}

fn write_leb(to: &mut Vec<u8>, mut value: u64) {
    loop {
        let mut b = (value & 0x7F) as u8;
        value >>= 7;
        if value != 0 { b |= 0x80; }
        to.push(b);
        if value == 0 { break; }
    }
}
