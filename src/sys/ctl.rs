//! The Windows side of the Control Center's switches and sliders (SystemControls.cs, QuickToggles.cs,
//! PowerMode.cs, DisplayBrightness). Everything here BLOCKS (WinRT radios, COM on STA threads, WMI, DDC): call it
//! through `sys::work::run` from the UI thread, never on it. Every function is safe to call from any thread
//! (each sets up COM as it needs it).
#![allow(non_snake_case)] // the COM interfaces below keep Windows' method names
#![allow(dead_code)]

use std::sync::Mutex;
use std::time::Duration;

use windows::core::{interface, w, IUnknown, IUnknown_Vtbl, GUID, HRESULT, HSTRING, PCWSTR, PWSTR};
use windows::Devices::Radios::{Radio, RadioAccessStatus, RadioKind, RadioState};
use windows::Win32::Foundation::*;
use windows::Win32::System::Com::CLSCTX_ALL;
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::System::Registry::REG_DWORD;
use windows::Win32::UI::WindowsAndMessaging::{SendMessageTimeoutW, HWND_BROADCAST, SMTO_ABORTIFHUNG, SW_SHOWNORMAL, WM_SETTINGCHANGE};

use super::util::{err_text, log_once, on_sta, reg_dword, reg_set, take_pwstr, Com};
use crate::win::{CoCreateInstance, ShellExecuteW};

/// A switch as the Control Center knows it (SwitchState).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum SwitchState { #[default] Unknown, Unavailable, Off, On }

impl SwitchState {
    pub fn from(on: bool) -> SwitchState { if on { SwitchState::On } else { SwitchState::Off } }
    pub fn on(self) -> bool { self == SwitchState::On }
}

/// Open a ms-settings: URI or a program (SystemControls.OpenUri: ShellExecute, errors logged).
/// Started on a thread of its own: Settings starting cold can take seconds.
pub fn open_uri(uri: &str) {
    let uri = uri.to_string();
    super::work::on_shell_thread(move || {
        let h = ShellExecuteW(None, None, &HSTRING::from(&uri), None, None, SW_SHOWNORMAL);
        let code = h.0 as isize;
        if code <= 32 {
            let msg = windows::core::Error::from(HRESULT::from_win32(code as u32)).message();
            crate::log(&format!("open {uri}: {msg}"));
        }
    });
}

/// Write a failure to the log once per area (SystemControls.LogOnce), for the Control Center's own use.
pub fn log_once_area(area: &str, msg: &str) { log_once(area, msg) }

// ───────────────────────── Wi-Fi and Bluetooth radios ─────────────────────────

/// Windows' answer to the access request, asked once (RadiosAsync keeps its task; a failure asks again).
static ACCESS: Mutex<Option<RadioAccessStatus>> = Mutex::new(None);

fn radio_access() -> windows::core::Result<RadioAccessStatus> {
    if let Some(a) = *ACCESS.lock().unwrap_or_else(|e| e.into_inner()) { return Ok(a); }
    let a = Radio::RequestAccessAsync()?.get()?;
    *ACCESS.lock().unwrap_or_else(|e| e.into_inner()) = Some(a);
    Ok(a)
}

fn state_of(radios: &[Radio], kind: RadioKind) -> SwitchState {
    let mine: Vec<_> = radios.iter().filter(|r| r.Kind().map(|k| k == kind).unwrap_or(false)).collect();
    if mine.is_empty() { return SwitchState::Unavailable; }
    if mine.iter().any(|r| r.State().map(|s| s == RadioState::On).unwrap_or(false)) { SwitchState::On } else { SwitchState::Off }
}

/// The Wi-Fi and Bluetooth radios (SystemControls.RadiosAsync: WinRT Radio.GetRadiosAsync, access requested).
/// Unavailable when there is no such radio or Windows says no.
pub fn radios() -> (SwitchState, SwitchState) {
    let _com = Com::mta();
    let r = (|| -> windows::core::Result<(SwitchState, SwitchState)> {
        if radio_access()? != RadioAccessStatus::Allowed { return Ok((SwitchState::Unavailable, SwitchState::Unavailable)); }
        let list: Vec<Radio> = Radio::GetRadiosAsync()?.get()?.into_iter().collect();
        Ok((state_of(&list, RadioKind::WiFi), state_of(&list, RadioKind::Bluetooth)))
    })();
    r.unwrap_or_else(|e| { log_once("radios", e.message()); (SwitchState::Unavailable, SwitchState::Unavailable) })
}

/// Turn a radio on or off (SetRadioAsync); false when Windows refused or there is no radio (the caller opens
/// Settings then).
pub fn set_radio(wifi: bool, on: bool) -> bool {
    let _com = Com::mta();
    let kind = if wifi { RadioKind::WiFi } else { RadioKind::Bluetooth };
    // Ask first: switching can be refused (or fail) for an app that hasn't.
    match Radio::RequestAccessAsync().and_then(|op| op.get()) {
        Ok(a) if a != RadioAccessStatus::Allowed => { crate::log(&format!("radio set: access {}", access_name(a))); return false; }
        Ok(_) => {}
        Err(e) => crate::log(&format!("radio access: {}", err_text(&e))),
    }
    let r = (|| -> windows::core::Result<bool> {
        let mine: Vec<Radio> = Radio::GetRadiosAsync()?.get()?.into_iter().filter(|r| r.Kind().map(|k| k == kind).unwrap_or(false)).collect();
        if mine.is_empty() { return Ok(false); }
        let mut ok = true;
        for r in mine {
            let res = r.SetStateAsync(if on { RadioState::On } else { RadioState::Off })?.get()?;
            if res != RadioAccessStatus::Allowed { ok = false; }
        }
        Ok(ok)
    })();
    r.unwrap_or_else(|e| { crate::log(&format!("radio set: {}", err_text(&e))); false })
}

fn access_name(a: RadioAccessStatus) -> &'static str {
    match a {
        RadioAccessStatus::Allowed => "Allowed",
        RadioAccessStatus::DeniedByUser => "DeniedByUser",
        RadioAccessStatus::DeniedBySystem => "DeniedBySystem",
        _ => "Unspecified",
    }
}

/// The Wi-Fi network this PC is on, or None (SystemControls.WifiName: wlanapi, then the connection profile).
pub fn wifi_name() -> Option<String> {
    let _com = Com::mta();
    super::netstat::wifi_name()
}

// ───────────────────────── Airplane mode (QuickToggles) ─────────────────────────
// The radio manager behind Settings › Network › Airplane mode. GetSystemRadioState says whether radios are allowed
// (1) or airplane mode is on (0); SetSystemRadioState switches it. It needs no admin rights.

#[interface("DB3AFBFB-08E6-46C6-AA70-BF9A34C30AB7")]
unsafe trait IRadioManager: IUnknown {
    fn IsRMSupported(&self, state: *mut u32) -> HRESULT;
    fn GetUIRadioInstances(&self, collection: *mut *mut core::ffi::c_void) -> HRESULT;
    fn GetSystemRadioState(&self, enabled: *mut i32, unknown: *mut i32, reason: *mut i32) -> HRESULT;
    fn SetSystemRadioState(&self, enabled: i32) -> HRESULT;
}

const RADIO_MANAGER: GUID = GUID::from_u128(0x581333F6_28DB_41BE_BC7A_FF201F12F3F6);
const STA_LIMIT: Option<Duration> = Some(Duration::from_secs(3));

fn radio_enabled(rm: &IRadioManager) -> Option<i32> {
    let (mut enabled, mut a, mut b) = (0, 0, 0);
    // SAFETY: `rm` is a live IRadioManager, and the three out-params are locals.
    unsafe { rm.GetSystemRadioState(&mut enabled, &mut a, &mut b) }.is_ok().then_some(enabled)
}

/// Airplane mode (QuickToggles.Airplane: IRadioManager on an STA thread, 3 s limit). Unavailable when this PC has
/// no radio manager.
pub fn airplane() -> SwitchState {
    on_sta("airplane", SwitchState::Unavailable, STA_LIMIT, || {
        let rm: IRadioManager = CoCreateInstance(&RADIO_MANAGER, None, CLSCTX_ALL)?;
        Ok(match radio_enabled(&rm) { Some(0) => SwitchState::On, Some(_) => SwitchState::Off, None => SwitchState::Unavailable })
    })
}

pub fn set_airplane(on: bool) -> bool {
    on_sta("airplane set", false, STA_LIMIT, move || {
        let rm: IRadioManager = CoCreateInstance(&RADIO_MANAGER, None, CLSCTX_ALL)?;
        // SAFETY: `rm` is the IRadioManager we just created on this thread; the state is passed by value.
        let hr = unsafe { rm.SetSystemRadioState(if on { 0 } else { 1 }) };
        if hr.is_err() { crate::log(&format!("airplane set: 0x{:08X}", hr.0 as u32)); return Ok(false); }
        Ok(radio_enabled(&rm).map(|e| (e == 0) == on).unwrap_or(false))
    })
}

// ───────────────────────── Do not disturb (QuickToggles) ─────────────────────────
// Windows keeps it as the chosen "quiet hours" profile: Unrestricted is off, Priority only (or Alarms only) is on.

#[interface("6BFF4732-81EC-4FFB-AE67-B6C1BC29631F")]
unsafe trait IQuietHoursSettings: IUnknown {
    fn get_UserSelectedProfile(&self, id: *mut PWSTR) -> HRESULT;
    fn put_UserSelectedProfile(&self, id: PCWSTR) -> HRESULT;
}

const QUIET_HOURS: GUID = GUID::from_u128(0xF53321FA_34F8_4B7F_B9A3_361877CB94CF);
const UNRESTRICTED: &str = "Microsoft.QuietHoursProfile.Unrestricted";
const PRIORITY_ONLY: &str = "Microsoft.QuietHoursProfile.PriorityOnly";

fn quiet_profile(q: &IQuietHoursSettings) -> Option<String> {
    let mut p = PWSTR::null();
    // SAFETY: `q` is a live IQuietHoursSettings and `p` a local out-param.
    if unsafe { q.get_UserSelectedProfile(&mut p) }.is_err() { return None; }
    // SAFETY: `p` is the profile string the call just gave us to own (CoTaskMem), and it isn't used again.
    unsafe { take_pwstr(p) }
}

/// Do not disturb (QuickToggles.DoNotDisturb: IQuietHoursSettings, PriorityOnly profile). Unavailable when
/// Windows has no quiet hours settings to read.
pub fn dnd() -> SwitchState {
    on_sta("do not disturb", SwitchState::Unavailable, STA_LIMIT, || {
        let q: IQuietHoursSettings = CoCreateInstance(&QUIET_HOURS, None, CLSCTX_ALL)?;
        Ok(match quiet_profile(&q) {
            Some(id) if !id.is_empty() => if id.eq_ignore_ascii_case(UNRESTRICTED) { SwitchState::Off } else { SwitchState::On },
            _ => SwitchState::Unavailable,
        })
    })
}

pub fn set_dnd(on: bool) -> bool {
    on_sta("do not disturb set", false, STA_LIMIT, move || {
        let q: IQuietHoursSettings = CoCreateInstance(&QUIET_HOURS, None, CLSCTX_ALL)?;
        let id = HSTRING::from(if on { PRIORITY_ONLY } else { UNRESTRICTED });
        // SAFETY: `q` is a live IQuietHoursSettings, and `id` keeps the string alive through the call.
        let hr = unsafe { q.put_UserSelectedProfile(PCWSTR(id.as_ptr())) };
        if hr.is_err() { crate::log(&format!("do not disturb set: 0x{:08X}", hr.0 as u32)); return Ok(false); }
        Ok(quiet_profile(&q).map(|id| id.eq_ignore_ascii_case(UNRESTRICTED) != on).unwrap_or(false))
    })
}

// ───────────────────────── dark mode ─────────────────────────

const PERSONALIZE_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";

/// Apps in dark mode (Personalize\AppsUseLightTheme). Cheap: fine on the UI thread. None if it can't be read.
pub fn dark_mode() -> Option<bool> {
    match reg_dword(PERSONALIZE_KEY, "AppsUseLightTheme") {
        Ok(v) => Some(v == Some(0)),
        Err(e) => { log_once("dark mode", e); None }
    }
}

/// Apps and Windows dark or light, then WM_SETTINGCHANGE "ImmersiveColorSet" so open apps follow (SetDarkMode).
pub fn set_dark_mode(dark: bool) {
    let v = (if dark { 0u32 } else { 1 }).to_le_bytes();
    let r = reg_set(PERSONALIZE_KEY, "AppsUseLightTheme", REG_DWORD, &v).and_then(|_| reg_set(PERSONALIZE_KEY, "SystemUsesLightTheme", REG_DWORD, &v));
    if let Err(e) = r { crate::log(&format!("dark mode set: {e}")); return; }
    // SAFETY: the w! string is static, so the pointer in lParam stays valid while the broadcast is delivered.
    unsafe {
        SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, WPARAM(0), LPARAM(w!("ImmersiveColorSet").as_ptr() as isize),
                            SMTO_ABORTIFHUNG, 200, None);
    }
}

// ───────────────────────── Night light ─────────────────────────

/// Night light (the CloudStore blob). Cheap: fine on the UI thread. None when its stored state isn't in a layout
/// BarDock knows.
pub fn night_light() -> Option<bool> { super::nightlight::get() }
/// Turn Night light on or off by rewriting its stored state. False when the state isn't in the expected layout or
/// the write didn't stick (the old value is put back); the caller opens Settings then.
pub fn set_night_light(on: bool) -> bool { super::nightlight::set(on) }
/// Put back Night light's stored state from before BarDock's last change (UndoNightLight).
pub fn undo_night_light() { super::nightlight::undo() }

// ───────────────────────── brightness ─────────────────────────

/// Where brightness comes from (DisplayBrightness.Source).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum BrightSource { #[default] Unknown, None, Laptop, Monitor }

/// The display's brightness 0..100 (DisplayBrightness.Read: WMI on a laptop, DDC/CI on a monitor). `probe` tries
/// every way the first time; later reads use what worked. None: nothing to set.
pub fn brightness(probe: bool) -> Option<u8> {
    let _com = Com::mta();
    super::brightness::read(probe)
}
pub fn brightness_source() -> BrightSource { super::brightness::found() }
/// Set it (DisplayBrightness.Set: a worker writes the latest value, at most every 150 ms). Doesn't block.
/// On the UI thread it also tells `on_brightness`'s listeners, as DisplayBrightness.Announce does.
pub fn set_brightness(v: u8) { super::brightness::set(v) }
/// The last brightness asked for or announced, if any (DisplayBrightness.Last), so the island can step it.
pub fn brightness_last() -> Option<u8> { super::brightness::last() }
/// The brightness changed (from a laptop's keys or Windows, or set from BarDock): DisplayBrightness.Announce.
/// Call on the UI thread; it runs `on_brightness`'s listeners.
pub fn announce_brightness(v: u8) { super::brightness::announce(v) }
/// Run `f` (on the UI thread) whenever the brightness is announced or set (DisplayBrightness.Changed).
pub fn on_brightness(f: impl Fn(u8) + 'static) { super::brightness::on_change(f) }

// ───────────────────────── power ─────────────────────────

/// Windows' power mode (PowerMode.Mode).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PowerMode { Efficiency, Balanced, Performance }

impl PowerMode {
    /// PowerMode.Name.
    pub fn name(self) -> &'static str {
        match self { PowerMode::Efficiency => "Best power efficiency", PowerMode::Balanced => "Balanced", PowerMode::Performance => "Best performance" }
    }
}

const BEST_EFFICIENCY: GUID = GUID::from_u128(0x961cc777_2547_4f9d_8174_7d86181b8a7a);
const BEST_PERFORMANCE: GUID = GUID::from_u128(0xded574b5_45a0_4f42_8737_46345c09c238);

fn mode_from(g: GUID) -> PowerMode {
    if g == BEST_EFFICIENCY { PowerMode::Efficiency } else if g == BEST_PERFORMANCE { PowerMode::Performance } else { PowerMode::Balanced }
}

fn mode_to(m: PowerMode) -> GUID {
    match m { PowerMode::Efficiency => BEST_EFFICIENCY, PowerMode::Performance => BEST_PERFORMANCE, PowerMode::Balanced => GUID::zeroed() }
}

/// A powrprof.dll function, or None where this Windows doesn't have it (EntryPointNotFoundException in the C#).
/// SAFETY (for callers): `F` must be the function's real `extern "system"` signature.
unsafe fn powrprof<F: Copy>(name: windows::core::PCSTR) -> Option<F> {
    // F is a function pointer: the same size as what GetProcAddress gives.
    const { assert!(std::mem::size_of::<F>() == std::mem::size_of::<usize>()) };
    static MODULE: std::sync::OnceLock<isize> = std::sync::OnceLock::new();
    // SAFETY: the w! name is static and NUL-terminated.
    let m = *MODULE.get_or_init(|| unsafe { LoadLibraryW(w!("powrprof.dll")) }.map(|m| m.0 as isize).unwrap_or(0));
    if m == 0 { return None; }
    // SAFETY: `m` is powrprof.dll's module, loaded once and never freed, and `name` is a NUL-terminated s! string.
    let p = unsafe { GetProcAddress(HMODULE(m as _), name) }?;
    // SAFETY: F is pointer-sized (checked above) and, by this function's contract, the real signature of `name`.
    Some(unsafe { std::mem::transmute_copy(&p) })
}

type GetMode = unsafe extern "system" fn(*mut GUID) -> u32;
type SetMode = unsafe extern "system" fn(*const GUID) -> u32;
type SetOverlay = unsafe extern "system" fn(GUID) -> u32;

/// Battery() says "charging" whenever it's on mains power; a PC without a battery always is.
fn plugged_in() -> bool { super::battery().map(|b| b.charging).unwrap_or(true) }

/// The power mode for the power source in use now (PowerMode.Get: PowerGetUserConfiguredAC/DCPowerMode, the
/// overlay scheme otherwise); None when this PC has no power modes to choose.
pub fn power_mode() -> Option<PowerMode> {
    // SAFETY: each F matches powrprof's real export: Get{AC,DC}PowerMode and GetEffectiveOverlayScheme are
    // DWORD (GUID*), and `g` is a local GUID for them to write.
    unsafe {
        let name = if plugged_in() { windows::core::s!("PowerGetUserConfiguredACPowerMode") } else { windows::core::s!("PowerGetUserConfiguredDCPowerMode") };
        if let Some(f) = powrprof::<GetMode>(name) {
            let mut g = GUID::zeroed();
            if f(&mut g) == 0 { return Some(mode_from(g)); }
        }
        if let Some(f) = powrprof::<GetMode>(windows::core::s!("PowerGetEffectiveOverlayScheme")) {
            let mut g = GUID::zeroed();
            if f(&mut g) == 0 { return Some(mode_from(g)); }
        }
    }
    None
}

/// Choose the mode for the power source in use now; false when Windows refused (Settings can then).
pub fn set_power_mode(m: PowerMode) -> bool {
    let g = mode_to(m);
    // SAFETY: each F matches powrprof's real export: Set{AC,DC}PowerMode is DWORD (const GUID*) and
    // SetActiveOverlayScheme is DWORD (GUID) by value; `g` lives through the calls.
    unsafe {
        let name = if plugged_in() { windows::core::s!("PowerSetUserConfiguredACPowerMode") } else { windows::core::s!("PowerSetUserConfiguredDCPowerMode") };
        if let Some(f) = powrprof::<SetMode>(name) {
            let r = f(&g);
            if r == 0 { return true; }
            crate::log(&format!("power mode set: {r}"));
        }
        if let Some(f) = powrprof::<SetOverlay>(windows::core::s!("PowerSetActiveOverlayScheme")) {
            let r = f(g);
            if r == 0 { return true; }
            crate::log(&format!("power mode overlay set: {r}"));
        }
    }
    false
}

/// GetSystemPowerStatus, or None when it fails.
pub(crate) fn power_status() -> Option<SYSTEM_POWER_STATUS> {
    let mut s = SYSTEM_POWER_STATUS::default();
    // SAFETY: `s` is a local SYSTEM_POWER_STATUS for the call to fill.
    unsafe { GetSystemPowerStatus(&mut s) }.ok().map(|_| s)
}

/// Energy saver on (PowerMode.EnergySaver: GetSystemPowerStatus's SystemStatusFlag).
pub fn energy_saver() -> bool { power_status().map(|s| s.SystemStatusFlag == 1).unwrap_or(false) }

/// The battery's time left in seconds, while on battery and Windows can tell (SystemStatus.BatteryLeft).
pub fn battery_left() -> Option<u32> {
    let s = power_status()?;
    if s.ACLineStatus == 1 || (s.BatteryLifeTime as i32) < 0 { return None; }
    Some(s.BatteryLifeTime)
}
