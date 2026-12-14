//! Virtual desktops: which one a window is on (VirtualDesktop.cs, from Windows' public IVirtualDesktopManager),
//! and the list of desktops with the current one, read from where Explorer stores them (SystemInfo.cs's
//! VirtualDesktops), for the bar's desktop dots.

use std::cell::RefCell;

use windows::core::{GUID, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Registry::*;
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_CONTROL, VK_LEFT, VK_LWIN, VK_RIGHT};
use windows::Win32::UI::Shell::{IVirtualDesktopManager, VirtualDesktopManager};
use crate::win::wide;

thread_local! {
    static MGR: RefCell<Option<Result<IVirtualDesktopManager, ()>>> = const { RefCell::new(None) };
}

/// True when the window is on the desktop you're looking at (or when Windows can't say).
pub fn is_on_current(hwnd: HWND) -> bool {
    MGR.with(|m| {
        let mut m = m.borrow_mut();
        if m.is_none() {
            // SAFETY: COM is set up on this (the UI) thread at startup; the windows crate checks the interface id it
            // asks for and hands back that interface or an error.
            *m = Some(unsafe { CoCreateInstance::<_, IVirtualDesktopManager>(&VirtualDesktopManager, None, CLSCTX_ALL) }.map_err(|e| {
                crate::log(&format!("virtual desktops: {e}"));
            }));
        }
        match m.as_ref().unwrap() {
            // SAFETY: `mgr` is our own live COM object, made on this thread; the window handle is a plain value
            // Windows checks.
            Ok(mgr) => match unsafe { mgr.IsWindowOnCurrentVirtualDesktop(hwnd) } {
                Ok(on) => on.as_bool(),
                // C#: a failing HRESULT counts as "on this desktop".
                Err(_) => true,
            },
            Err(()) => true,
        }
    })
}

/// One virtual desktop (VirtualDesktops.Desktop).
#[derive(Clone, Debug, PartialEq)]
pub struct Desktop { pub id: GUID, pub name: String }

const KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\VirtualDesktops";

fn reg_bytes(key: &str, value: &str) -> Option<Vec<u8>> {
    let (k, v) = (wide(key), wide(value));
    // SAFETY: `k` and `v` are null-terminated wide strings that outlive both calls. The buffer is made `size` bytes,
    // and `size` (what Windows may write) still holds that length on the second call.
    unsafe {
        let mut size = 0u32;
        RegGetValueW(HKEY_CURRENT_USER, PCWSTR(k.as_ptr()), PCWSTR(v.as_ptr()), RRF_RT_REG_BINARY, None, None, Some(&mut size)).ok().ok()?;
        let mut buf = vec![0u8; size as usize];
        RegGetValueW(HKEY_CURRENT_USER, PCWSTR(k.as_ptr()), PCWSTR(v.as_ptr()), RRF_RT_REG_BINARY, None, Some(buf.as_mut_ptr() as _), Some(&mut size)).ok().ok()?;
        buf.truncate(size as usize);
        Some(buf)
    }
}

fn reg_string(key: &str, value: &str) -> Option<String> {
    let (k, v) = (wide(key), wide(value));
    // SAFETY: `k` and `v` are null-terminated wide strings that outlive both calls. The buffer is `size / 2 + 1` wide
    // chars, at least `size` bytes, and `size` is what Windows is told it may write.
    unsafe {
        let mut size = 0u32;
        RegGetValueW(HKEY_CURRENT_USER, PCWSTR(k.as_ptr()), PCWSTR(v.as_ptr()), RRF_RT_REG_SZ, None, None, Some(&mut size)).ok().ok()?;
        let mut buf = vec![0u16; size as usize / 2 + 1];
        RegGetValueW(HKEY_CURRENT_USER, PCWSTR(k.as_ptr()), PCWSTR(v.as_ptr()), RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr() as _), Some(&mut size)).ok().ok()?;
        let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        Some(String::from_utf16_lossy(&buf[..n]))
    }
}

fn guid_of(b: &[u8]) -> GUID {
    GUID::from_values(
        u32::from_le_bytes([b[0], b[1], b[2], b[3]]),
        u16::from_le_bytes([b[4], b[5]]),
        u16::from_le_bytes([b[6], b[7]]),
        [b[8], b[9], b[10], b[11], b[12], b[13], b[14], b[15]],
    )
}

/// All desktops in order, and the index of the current one.
pub fn read() -> (Vec<Desktop>, usize) {
    let mut list = Vec::new();
    let mut current = 0;
    if let Some(ids) = reg_bytes(KEY, "VirtualDesktopIDs") {
        for c in ids.chunks_exact(16) {
            let id = guid_of(c);
            let name = reg_string(&format!(r"{KEY}\Desktops\{{{id:?}}}"), "Name").unwrap_or_default();
            let n = list.len() + 1;
            list.push(Desktop { id, name: if name.is_empty() { format!("Desktop {n}") } else { name } });
        }
    }
    // Windows 11 keeps the current desktop here; older builds keep it under SessionInfo.
    if let Some(cur) = reg_bytes(KEY, "CurrentVirtualDesktop") {
        if cur.len() == 16 {
            let id = guid_of(&cur);
            if let Some(i) = list.iter().position(|d| d.id == id) { current = i; }
        }
    }
    if list.is_empty() { list.push(Desktop { id: GUID::zeroed(), name: "Desktop 1".into() }); }
    (list, current)
}

/// Move from desktop `from` to `to` with Ctrl+Win+Left/Right.
pub fn switch_to(from: usize, to: usize) {
    let arrow = if to > from { VK_RIGHT } else { VK_LEFT };
    for _ in 0..from.abs_diff(to) { super::send_keys(&[VK_CONTROL.0, VK_LWIN.0, arrow.0]); }
}
