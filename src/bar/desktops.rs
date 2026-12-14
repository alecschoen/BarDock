//! Virtual desktops for the bar's dots (VirtualDesktops in SystemInfo.cs): read from the registry, switched with
//! Ctrl+Win+Left/Right.

use windows::core::{w, PCWSTR};
use windows::Win32::System::Registry::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use crate::win::wide;
use crate::win::SendInput;

const KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\VirtualDesktops";

fn value(key: &str, name: PCWSTR) -> Option<Vec<u8>> {
    // SAFETY: `k` and `name` are NUL-terminated and outlive the calls; the second call writes at most `size` bytes into
    // `buf`, which was made that big from the first call's answer.
    unsafe {
        let k = wide(key);
        let mut size = 0u32;
        if RegGetValueW(HKEY_CURRENT_USER, PCWSTR(k.as_ptr()), name, RRF_RT_ANY, None, None, Some(&mut size)).is_err() || size == 0 { return None; }
        let mut buf = vec![0u8; size as usize];
        RegGetValueW(HKEY_CURRENT_USER, PCWSTR(k.as_ptr()), name, RRF_RT_ANY, None, Some(buf.as_mut_ptr() as _), Some(&mut size)).ok().ok()?;
        buf.truncate(size as usize);
        Some(buf)
    }
}

fn guid_text(b: &[u8]) -> String {
    let d1 = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
    let d2 = u16::from_le_bytes([b[4], b[5]]);
    let d3 = u16::from_le_bytes([b[6], b[7]]);
    format!("{{{d1:08X}-{d2:04X}-{d3:04X}-{:02X}{:02X}-{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}}}", b[8], b[9], b[10], b[11], b[12], b[13], b[14], b[15])
}

/// All desktops' names in order, and the index of the current one.
pub fn read() -> (Vec<String>, usize) {
    let mut list = Vec::new();
    let mut ids: Vec<Vec<u8>> = Vec::new();
    if let Some(b) = value(KEY, w!("VirtualDesktopIDs")) {
        for c in b.chunks_exact(16) {
            let sub = format!("{KEY}\\Desktops\\{}", guid_text(c));
            let name = value(&sub, w!("Name")).map(|v| {
                let u: Vec<u16> = v.chunks_exact(2).map(|p| u16::from_le_bytes([p[0], p[1]])).take_while(|&c| c != 0).collect();
                String::from_utf16_lossy(&u)
            }).unwrap_or_default();
            list.push(if name.is_empty() { format!("Desktop {}", list.len() + 1) } else { name });
            ids.push(c.to_vec());
        }
    }
    let mut current = 0;
    if let Some(cur) = value(KEY, w!("CurrentVirtualDesktop")) {
        if cur.len() == 16 { if let Some(i) = ids.iter().position(|id| *id == cur) { current = i; } }
    }
    if list.is_empty() { list.push("Desktop 1".into()); }
    (list, current)
}

/// Tell the bars as soon as Windows changes desktops or their names (Ctrl+Win+arrows, Task View, the dots), rather
/// than at the next slow tick.
pub fn watch() {
    std::thread::spawn(|| {
        let k = wide(KEY);
        let mut key = HKEY::default();
        // SAFETY: `k` is NUL-terminated and outlives the call; `key` is a local the call fills in.
        if unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, PCWSTR(k.as_ptr()), 0, KEY_NOTIFY, &mut key) }.is_err() { return; }
        loop {
            // SAFETY: `key` is open for KEY_NOTIFY for as long as this thread runs; with no event the call blocks
            // until something under the key changes.
            let r = unsafe { RegNotifyChangeKeyValue(key, true, REG_NOTIFY_CHANGE_NAME | REG_NOTIFY_CHANGE_LAST_SET, windows::Win32::Foundation::HANDLE::default(), false) };
            if r.is_err() { crate::log(&format!("virtual desktops: watch stopped ({r:?})")); return; }
            super::rt::post(super::refresh_desktops);
        }
    });
}

/// Move from desktop `from` to `to`.
pub fn switch_to(from: usize, to: usize) {
    let arrow = if to > from { VK_RIGHT } else { VK_LEFT };
    for _ in 0..from.abs_diff(to) { send_keys(&[VK_CONTROL, VK_LWIN, arrow]); }
}

/// Press these keys together and let go (Native.SendKeys).
pub fn send_keys(keys: &[VIRTUAL_KEY]) {
    let mut v = Vec::new();
    let ext = |k: VIRTUAL_KEY| matches!(k, VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN | VK_LWIN | VK_RWIN);
    for &k in keys {
        let mut i = INPUT { r#type: INPUT_KEYBOARD, ..Default::default() };
        i.Anonymous.ki = KEYBDINPUT { wVk: k, dwFlags: if ext(k) { KEYEVENTF_EXTENDEDKEY } else { KEYBD_EVENT_FLAGS(0) }, ..Default::default() };
        v.push(i);
    }
    for &k in keys.iter().rev() {
        let mut i = INPUT { r#type: INPUT_KEYBOARD, ..Default::default() };
        i.Anonymous.ki = KEYBDINPUT { wVk: k, dwFlags: KEYEVENTF_KEYUP | if ext(k) { KEYEVENTF_EXTENDEDKEY } else { KEYBD_EVENT_FLAGS(0) }, ..Default::default() };
        v.push(i);
    }
    SendInput(&v);
}
