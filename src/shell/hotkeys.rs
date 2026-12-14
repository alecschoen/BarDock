//! Shortcuts that work from any app ("Win+Ctrl+B"), registered with Windows (Hotkeys.cs).
//!
//! The C# registers them on the bar's window and the bar's window procedure handles WM_HOTKEY. Here that works the
//! same (`register(hwnd, id, text)`, then `WM_HOTKEY` in your window procedure), and there's a simpler way that
//! needs no window of yours: `on(id, text, f)` registers it on the shell's own message window and calls `f`.
//! The shortcut editor itself (Hotkeys.Editor) belongs to Settings; `describe` is what it needs from here.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use windows::Win32::Foundation::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use crate::win::UnregisterHotKey;

pub const WM_HOTKEY: u32 = 0x0312;
pub const MOD_ALT_: u32 = 1;
pub const MOD_CONTROL_: u32 = 2;
pub const MOD_SHIFT_: u32 = 4;
pub const MOD_WIN_: u32 = 8;
const MOD_NOREPEAT_: u32 = 0x4000;

/// WPF's Key names (what settings.json holds, e.g. "B", "D1", "F5", "Space", "OemPlus") and their key codes.
const KEYS: &[(&str, u32)] = &[
    ("Back", 0x08), ("Tab", 0x09), ("Clear", 0x0C), ("Return", 0x0D), ("Enter", 0x0D), ("Pause", 0x13),
    ("Capital", 0x14), ("CapsLock", 0x14), ("Escape", 0x1B), ("Space", 0x20), ("PageUp", 0x21), ("Prior", 0x21),
    ("PageDown", 0x22), ("Next", 0x22), ("End", 0x23), ("Home", 0x24), ("Left", 0x25), ("Up", 0x26), ("Right", 0x27),
    ("Down", 0x28), ("Select", 0x29), ("Print", 0x2A), ("Execute", 0x2B), ("PrintScreen", 0x2C), ("Snapshot", 0x2C),
    ("Insert", 0x2D), ("Delete", 0x2E), ("Help", 0x2F),
    ("D0", 0x30), ("D1", 0x31), ("D2", 0x32), ("D3", 0x33), ("D4", 0x34), ("D5", 0x35), ("D6", 0x36), ("D7", 0x37), ("D8", 0x38), ("D9", 0x39),
    ("A", 0x41), ("B", 0x42), ("C", 0x43), ("D", 0x44), ("E", 0x45), ("F", 0x46), ("G", 0x47), ("H", 0x48), ("I", 0x49), ("J", 0x4A),
    ("K", 0x4B), ("L", 0x4C), ("M", 0x4D), ("N", 0x4E), ("O", 0x4F), ("P", 0x50), ("Q", 0x51), ("R", 0x52), ("S", 0x53), ("T", 0x54),
    ("U", 0x55), ("V", 0x56), ("W", 0x57), ("X", 0x58), ("Y", 0x59), ("Z", 0x5A), ("Apps", 0x5D), ("Sleep", 0x5F),
    ("NumPad0", 0x60), ("NumPad1", 0x61), ("NumPad2", 0x62), ("NumPad3", 0x63), ("NumPad4", 0x64), ("NumPad5", 0x65),
    ("NumPad6", 0x66), ("NumPad7", 0x67), ("NumPad8", 0x68), ("NumPad9", 0x69), ("Multiply", 0x6A), ("Add", 0x6B),
    ("Separator", 0x6C), ("Subtract", 0x6D), ("Decimal", 0x6E), ("Divide", 0x6F),
    ("F1", 0x70), ("F2", 0x71), ("F3", 0x72), ("F4", 0x73), ("F5", 0x74), ("F6", 0x75), ("F7", 0x76), ("F8", 0x77), ("F9", 0x78),
    ("F10", 0x79), ("F11", 0x7A), ("F12", 0x7B), ("F13", 0x7C), ("F14", 0x7D), ("F15", 0x7E), ("F16", 0x7F), ("F17", 0x80),
    ("F18", 0x81), ("F19", 0x82), ("F20", 0x83), ("F21", 0x84), ("F22", 0x85), ("F23", 0x86), ("F24", 0x87),
    ("NumLock", 0x90), ("Scroll", 0x91),
    ("BrowserBack", 0xA6), ("BrowserForward", 0xA7), ("BrowserRefresh", 0xA8), ("BrowserStop", 0xA9), ("BrowserSearch", 0xAA),
    ("BrowserFavorites", 0xAB), ("BrowserHome", 0xAC), ("VolumeMute", 0xAD), ("VolumeDown", 0xAE), ("VolumeUp", 0xAF),
    ("MediaNextTrack", 0xB0), ("MediaPreviousTrack", 0xB1), ("MediaStop", 0xB2), ("MediaPlayPause", 0xB3), ("LaunchMail", 0xB4),
    ("SelectMedia", 0xB5), ("LaunchApplication1", 0xB6), ("LaunchApplication2", 0xB7),
    ("OemSemicolon", 0xBA), ("Oem1", 0xBA), ("OemPlus", 0xBB), ("OemComma", 0xBC), ("OemMinus", 0xBD), ("OemPeriod", 0xBE),
    ("OemQuestion", 0xBF), ("Oem2", 0xBF), ("OemTilde", 0xC0), ("Oem3", 0xC0), ("OemOpenBrackets", 0xDB), ("Oem4", 0xDB),
    ("OemPipe", 0xDC), ("Oem5", 0xDC), ("OemCloseBrackets", 0xDD), ("Oem6", 0xDD), ("OemQuotes", 0xDE), ("Oem7", 0xDE),
    ("Oem8", 0xDF), ("OemBackslash", 0xE2), ("Oem102", 0xE2),
];

/// Read "Win+Ctrl+B" into Windows' modifier flags and key code (Hotkeys.TryParse).
pub fn try_parse(text: &str) -> Option<(u32, u32)> {
    if text.trim().is_empty() { return None; }
    let (mut mods, mut vk) = (0u32, 0u32);
    for raw in text.split('+') {
        let p = raw.trim();
        match p.to_ascii_lowercase().as_str() {
            "win" => { mods |= MOD_WIN_; continue; }
            "ctrl" | "control" => { mods |= MOD_CONTROL_; continue; }
            "alt" => { mods |= MOD_ALT_; continue; }
            "shift" => { mods |= MOD_SHIFT_; continue; }
            _ => {}
        }
        if vk != 0 { return None; }
        if p.eq_ignore_ascii_case("Space") { vk = 0x20; continue; }
        match KEYS.iter().find(|(n, _)| n.eq_ignore_ascii_case(p)) { Some(&(_, v)) => vk = v, None => return None }
    }
    (vk != 0 && mods != 0).then_some((mods, vk))
}

/// Register a shortcut on a window of yours; false when it's not valid or another app already has it.
pub fn register(hwnd: HWND, id: i32, text: &str) -> bool {
    // SAFETY: plain values only: a window handle (Windows checks it and fails on a stale one), an id and key codes.
    unsafe {
        let _ = UnregisterHotKey(hwnd, id);
        let Some((mods, vk)) = try_parse(text) else { return false };
        match RegisterHotKey(hwnd, id, HOT_KEY_MODIFIERS(mods | MOD_NOREPEAT_), vk) {
            Ok(()) => true,
            Err(e) => { crate::log(&format!("shortcut {text}: taken by another app (error {})", e.code().0 & 0xFFFF)); false }
        }
    }
}

pub fn unregister(hwnd: HWND, id: i32) { let _ = UnregisterHotKey(hwnd, id); }

/// How a key press reads as a shortcut, e.g. "Ctrl+Alt+K"; None for a lone modifier (Hotkeys.Describe).
/// `mods` uses the MOD_* flags above.
pub fn describe(mods: u32, vk: u32) -> Option<String> {
    if matches!(vk, 0 | 0x10 | 0x11 | 0x12 | 0x5B | 0x5C | 0xA0..=0xA5) { return None; }
    let mut parts = Vec::new();
    if mods & MOD_WIN_ != 0 { parts.push("Win".to_string()); }
    if mods & MOD_CONTROL_ != 0 { parts.push("Ctrl".into()); }
    if mods & MOD_ALT_ != 0 { parts.push("Alt".into()); }
    if mods & MOD_SHIFT_ != 0 { parts.push("Shift".into()); }
    if parts.is_empty() { return None; }
    parts.push(KEYS.iter().find(|(_, v)| *v == vk).map(|(n, _)| n.to_string())?);
    Some(parts.join("+"))
}

type Handler = Rc<dyn Fn()>;

thread_local! {
    static HANDLERS: RefCell<HashMap<i32, Handler>> = RefCell::new(HashMap::new());
}

/// Register a shortcut on the shell's own window and call `f` when it's pressed (an empty or invalid `text`, or
/// one another app has, leaves it unregistered: false). Registering the same id again replaces it.
pub fn on(id: i32, text: &str, f: impl Fn() + 'static) -> bool {
    let hwnd = super::window();
    HANDLERS.with(|h| h.borrow_mut().insert(id, Rc::new(f)));
    let ok = register(hwnd, id, text);
    if !ok { HANDLERS.with(|h| h.borrow_mut().remove(&id)); }
    ok
}

/// Forget a shortcut registered with `on`.
pub fn off(id: i32) {
    unregister(super::window(), id);
    HANDLERS.with(|h| h.borrow_mut().remove(&id));
}

/// The shell window got WM_HOTKEY.
pub(super) fn pressed(id: i32) {
    if let Some(f) = HANDLERS.with(|h| h.borrow().get(&id).cloned()) { super::later(move || f()); }
}
