//! Sound outputs and the volume (AudioOutputs in SystemControls.cs, AudioVolume.cs, VolumeKeys.cs).
//! `outputs`, `set_default` and the volume calls are cheap COM calls: fine on the UI thread, as in the C#.
#![allow(non_snake_case)] // the COM interfaces below keep Windows' method names
#![allow(dead_code)]

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows::core::{implement, interface, IUnknown, IUnknown_Vtbl, GUID, HRESULT, HSTRING, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Media::Audio::Endpoints::*;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::*;
use windows::Win32::UI::Shell::PropertiesSystem::PROPERTYKEY;
use windows::Win32::UI::WindowsAndMessaging::*;

use super::util::{log_once, prop_text, prop_u32, round_even, take_pwstr};
use super::{Output, Sound};
use crate::win::{CoCreateInstance, UnhookWindowsHookEx};

/// An active output (AudioOutputs.Device).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device { pub id: String, pub name: String, pub kind: Output }

const FRIENDLY_NAME_FMT: GUID = GUID::from_u128(0xA45C254E_DF1C_4EFD_8020_67D146A850E0); // PKEY_Device_FriendlyName, pid 14
const FORM_FACTOR_FMT: GUID = GUID::from_u128(0x1DA5D803_D492_4EDD_8C23_E0C0FFEE7F0E); // PKEY_AudioEndpoint_FormFactor, pid 0
const DEVICE_ON_FMT: GUID = GUID::from_u128(0xB3F8FA53_0004_438E_9003_51A46E139BFC); // pid 2: the device under the endpoint

fn enumerator() -> windows::core::Result<IMMDeviceEnumerator> {
    CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
}

fn device_id(d: &IMMDevice) -> Option<String> {
    // SAFETY: `d` is a live IMMDevice, and the id string it returns is ours to read and free once.
    unsafe { d.GetId().ok().and_then(|p| take_pwstr(p)) }
}

/// The active outputs and the default one's id (AudioOutputs.List).
pub fn outputs() -> (Vec<Device>, Option<String>) {
    let mut list = Vec::new();
    let mut def = None;
    let r = (|| -> windows::core::Result<()> {
        let en = enumerator()?;
        // SAFETY: `en` and the devices and collection it hands out are live COM objects we hold; indices stay below GetCount.
        unsafe {
            if let Ok(d) = en.GetDefaultAudioEndpoint(eRender, eMultimedia) { def = device_id(&d); }
            let all = en.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
            for i in 0..all.GetCount()? {
                let Ok(dev) = all.Item(i) else { continue };
                let Some(id) = device_id(&dev) else { continue };
                list.push(describe(&dev, id));
            }
        }
        Ok(())
    })();
    if let Err(e) = r { log_once("audio outputs", e.message()); }
    (list, def)
}

/// The default output (AudioOutputs.Default).
pub fn default_output() -> Option<Device> {
    let r = (|| -> windows::core::Result<Option<Device>> {
        // SAFETY: the enumerator was just created and lives through the call.
        let d = match unsafe { enumerator()?.GetDefaultAudioEndpoint(eRender, eMultimedia) } { Ok(d) => d, Err(_) => return Ok(None) };
        Ok(device_id(&d).map(|id| describe(&d, id)))
    })();
    r.unwrap_or_else(|e| { log_once("audio default", e.message()); None })
}

fn describe(dev: &IMMDevice, id: String) -> Device {
    // SAFETY: `dev` is a live IMMDevice.
    let Ok(store) = (unsafe { dev.OpenPropertyStore(STGM_READ) }) else { return Device { id, name: "Speakers".into(), kind: Output::Speakers } };
    let name = prop_text(&store, FRIENDLY_NAME_FMT, 14).unwrap_or_else(|| "Speakers".into());
    let kind = kind_of(prop_u32(&store, FORM_FACTOR_FMT, 0), prop_text(&store, DEVICE_ON_FMT, 2).as_deref(), &name);
    Device { id, name, kind }
}

/// AudioOutputs.KindOf: Windows' form factor says headphones, headset, speakers or a screen (HDMI, DisplayPort).
/// For Bluetooth it comes from the device's own class, so a Bluetooth loudspeaker says Speakers. Earbuds say
/// Headphones like any other, so they're told apart by name.
pub fn kind_of(form_factor: Option<u32>, under: Option<&str>, name: &str) -> Output {
    let bluetooth = under.map(|u| u.to_uppercase().contains("BTH")).unwrap_or(false);
    let n = name.to_lowercase();
    let buds = n.contains("buds") || n.contains("pods") || n.contains("earphone");
    match form_factor {
        Some(3) => if bluetooth && buds { Output::Earbuds } else { Output::Headphones },          // Headphones
        Some(5) | Some(6) => if bluetooth && buds { Output::Earbuds } else { Output::Headset },   // Headset, Handset
        Some(9) => Output::Screen,                                                                 // DigitalAudioDisplayDevice
        _ => if bluetooth { if buds { Output::Earbuds } else { Output::BtSpeaker } } else { Output::Speakers },
    }
}

// Not documented by Microsoft, but stable since Windows 7 and what sound switchers use on Windows 10 and 11.
const POLICY_CONFIG_CLIENT: GUID = GUID::from_u128(0x870AF99C_171D_4F9E_AF0D_E63DF40C2BC9);

#[interface("F8679F50-850A-41CF-9C72-430F290290C8")]
unsafe trait IPolicyConfig: IUnknown {
    fn GetMixFormat(&self, device: PCWSTR, format: *mut *mut core::ffi::c_void) -> HRESULT;
    fn GetDeviceFormat(&self, device: PCWSTR, default: i32, format: *mut *mut core::ffi::c_void) -> HRESULT;
    fn ResetDeviceFormat(&self, device: PCWSTR) -> HRESULT;
    fn SetDeviceFormat(&self, device: PCWSTR, endpoint: *mut core::ffi::c_void, mix: *mut core::ffi::c_void) -> HRESULT;
    fn GetProcessingPeriod(&self, device: PCWSTR, default: i32, def: *mut i64, min: *mut i64) -> HRESULT;
    fn SetProcessingPeriod(&self, device: PCWSTR, period: *mut i64) -> HRESULT;
    fn GetShareMode(&self, device: PCWSTR, mode: *mut core::ffi::c_void) -> HRESULT;
    fn SetShareMode(&self, device: PCWSTR, mode: *mut core::ffi::c_void) -> HRESULT;
    fn GetPropertyValue(&self, device: PCWSTR, fx: i32, key: *const core::ffi::c_void, value: *mut core::ffi::c_void) -> HRESULT;
    fn SetPropertyValue(&self, device: PCWSTR, fx: i32, key: *const core::ffi::c_void, value: *mut core::ffi::c_void) -> HRESULT;
    fn SetDefaultEndpoint(&self, device: PCWSTR, role: i32) -> HRESULT;
    fn SetEndpointVisibility(&self, device: PCWSTR, visible: i32) -> HRESULT;
}

/// Make an output the default for every role (IPolicyConfig). Blocks briefly: call it through `work::run`.
/// Runs on a short-lived STA thread: the policy object has no published proxy, so it's called from the kind of
/// thread sound settings use.
pub fn set_default(id: &str) -> bool {
    let id = HSTRING::from(id);
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    let spawned = std::thread::Builder::new().name("BarDock sound output".into()).spawn(move || {
        let _com = super::util::Com::sta();
        let ok = match CoCreateInstance::<IPolicyConfig>(&POLICY_CONFIG_CLIENT, None, CLSCTX_ALL) {
            // SAFETY: `pc` is the policy object made on this STA thread, and `id` keeps the string alive through every call.
            Ok(pc) => (0..=2).fold(true, |ok, role| unsafe { pc.SetDefaultEndpoint(PCWSTR(id.as_ptr()), role) }.is_ok() && ok),
            Err(e) => { crate::log(&format!("audio output set: {}", e.message())); false }
        };
        let _ = tx.send(ok);
    });
    if let Err(e) = spawned { crate::log(&format!("audio output set: {e}")); return false; }
    rx.recv().unwrap_or(false)
}

// ───────────────────────── the volume (AudioVolume) ─────────────────────────

/// Bumped whenever Windows switches the default output, so every cached endpoint is looked up again.
static DEFAULT_GEN: AtomicU64 = AtomicU64::new(1);
/// True once Windows tells BarDock about output changes (AudioOutputs.Watching); until then endpoints are looked
/// up again every 5 s, as AudioVolume does.
static WATCHING: AtomicBool = AtomicBool::new(false);

struct Ep { vol: IAudioEndpointVolume, cb: Option<IAudioEndpointVolumeCallback>, gen: u64, at: Instant }

impl Drop for Ep {
    fn drop(&mut self) {
        // SAFETY: `vol` and `cb` are the live pair that was registered together when this Ep was made.
        if let Some(cb) = &self.cb { unsafe { let _ = self.vol.UnregisterControlChangeNotify(cb); } }
    }
}

thread_local! {
    static EP: RefCell<Option<Ep>> = const { RefCell::new(None) };
    /// The enumerator and listener that hear output changes (on the thread that first asked for the status).
    static WATCH: RefCell<Option<(IMMDeviceEnumerator, IMMNotificationClient)>> = const { RefCell::new(None) };
}

/// The default output's volume control, looked up again when the default changed (or, without notifications,
/// every 5 s). On the watching thread it carries a callback that keeps the status current.
fn endpoint() -> Option<IAudioEndpointVolume> {
    EP.with(|e| {
        let mut e = e.borrow_mut();
        let gen = DEFAULT_GEN.load(Ordering::Acquire);
        let fresh = match e.as_ref() {
            // Watching, it's fresh until the default changes; looked up again now and then all the same, should the
            // audio service have started over without a word (it does after a driver update).
            Some(x) => x.gen == gen && x.at.elapsed() < Duration::from_secs(if WATCHING.load(Ordering::Relaxed) { 60 } else { 5 }),
            None => false,
        };
        if !fresh {
            *e = None;
            let r = (|| -> windows::core::Result<Ep> {
                // SAFETY: the enumerator was just created and lives through the call.
                let dev = unsafe { enumerator()?.GetDefaultAudioEndpoint(eRender, eMultimedia)? };
                // SAFETY: `dev` is the live default endpoint, and IAudioEndpointVolume is what Activate is asked for.
                let vol: IAudioEndpointVolume = unsafe { dev.Activate(CLSCTX_ALL, None)? };
                let watching = WATCH.with(|w| w.borrow().is_some());
                let cb = if watching {
                    let cb: IAudioEndpointVolumeCallback = VolumeListener.into();
                    // SAFETY: `vol` is live and `cb` is our callback object, which Ep keeps alive until it unregisters it in Drop.
                    unsafe { vol.RegisterControlChangeNotify(&cb) }.ok().map(|_| cb)
                } else { None };
                Ok(Ep { vol, cb, gen, at: Instant::now() })
            })();
            match r {
                Ok(x) => *e = Some(x),
                Err(err) => {
                    // No output at all is normal (nothing plugged in); anything else is worth a line.
                    if err.code() != HRESULT::from_win32(ERROR_NOT_FOUND.0) { crate::log(&format!("audio: {}", err.message())); }
                }
            }
        }
        e.as_ref().map(|x| x.vol.clone())
    })
}

/// A call on the cached output failed (the audio service started over, the device went): forget it, and the
/// output-change listener with it (it went with the service), so both are made afresh on the next call.
fn forget_endpoint() {
    EP.with(|e| *e.borrow_mut() = None);
    if WATCH.with(|w| w.borrow_mut().take()).is_some() { WATCHING.store(false, Ordering::Release); }
    *STATUS.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

/// `f` on the default output's volume control; when that fails, once more on one looked up again.
fn with_endpoint<T>(f: impl Fn(&IAudioEndpointVolume) -> windows::core::Result<T>) -> Option<T> {
    match f(&endpoint()?) {
        Ok(v) => Some(v),
        Err(_) => { forget_endpoint(); watch(); f(&endpoint()?).ok() }
    }
}

fn has_callback() -> bool { EP.with(|e| e.borrow().as_ref().map(|x| x.cb.is_some()).unwrap_or(false)) }

/// The default output's level 0..100 and mute (AudioVolume.Level / Muted); None without an output.
pub fn volume() -> Option<(u8, bool)> {
    // SAFETY: `v` is a live IAudioEndpointVolume from endpoint().
    with_endpoint(|v| unsafe {
        let f = v.GetMasterVolumeLevelScalar()?;
        let m = v.GetMute().map(|m| m.as_bool()).unwrap_or(false);
        Ok((round_even(f as f64 * 100.0).clamp(0.0, 100.0) as u8, m))
    })
}

/// AudioVolume.Level's setter: the level, and turning it up from 0 unmutes.
pub fn set_volume(v: u8) {
    // SAFETY: `ep` is a live IAudioEndpointVolume and the event-context GUIDs live through each call.
    with_endpoint(|ep| unsafe {
        ep.SetMasterVolumeLevelScalar(v.min(100) as f32 / 100.0, &GUID::zeroed())?;
        if v > 0 && ep.GetMute().map(|m| m.as_bool()).unwrap_or(false) { let _ = ep.SetMute(false, &GUID::zeroed()); }
        Ok(())
    });
}

pub fn set_muted(m: bool) {
    // SAFETY: `ep` is a live IAudioEndpointVolume and the event-context GUID lives through the call.
    with_endpoint(|ep| unsafe { ep.SetMute(m, &GUID::zeroed()) });
}

// ───────────────────────── the bar's status ─────────────────────────

struct Status { sound: Sound, gen: u64 }
static STATUS: Mutex<Option<Status>> = Mutex::new(None);
/// Counts the volume callbacks, so a reading that one landed in the middle of isn't kept.
static NOTIFIES: AtomicU64 = AtomicU64::new(0);

/// Hears Windows change its sound output. Called on one of Windows' threads.
#[implement(IMMNotificationClient)]
struct OutputListener;

impl IMMNotificationClient_Impl for OutputListener_Impl {
    fn OnDeviceStateChanged(&self, _id: &PCWSTR, _state: DEVICE_STATE) -> windows::core::Result<()> { Ok(()) }
    fn OnDeviceAdded(&self, _id: &PCWSTR) -> windows::core::Result<()> { Ok(()) }
    fn OnDeviceRemoved(&self, _id: &PCWSTR) -> windows::core::Result<()> { Ok(()) }
    fn OnDefaultDeviceChanged(&self, flow: EDataFlow, role: ERole, _id: &PCWSTR) -> windows::core::Result<()> {
        if flow == eRender && role == eMultimedia {
            DEFAULT_GEN.fetch_add(1, Ordering::AcqRel);
            super::changed();
        }
        Ok(())
    }
    fn OnPropertyValueChanged(&self, _id: &PCWSTR, _key: &PROPERTYKEY) -> windows::core::Result<()> { Ok(()) }
}

/// Hears the default output's volume or mute change (from anywhere: keys, the mixer, BarDock). Windows' thread.
#[implement(IAudioEndpointVolumeCallback)]
struct VolumeListener;

impl IAudioEndpointVolumeCallback_Impl for VolumeListener_Impl {
    fn OnNotify(&self, data: *mut AUDIO_VOLUME_NOTIFICATION_DATA) -> windows::core::Result<()> {
        if data.is_null() { return Ok(()); }
        // SAFETY: `data` was checked non-null, and Windows passes a valid AUDIO_VOLUME_NOTIFICATION_DATA for this call.
        let (vol, muted) = unsafe { ((*data).fMasterVolume, (*data).bMuted.as_bool()) };
        NOTIFIES.fetch_add(1, Ordering::AcqRel);
        let differs = {
            let mut g = STATUS.lock().unwrap_or_else(|e| e.into_inner());
            match g.as_mut() {
                Some(s) if s.sound.volume != vol || s.sound.muted != muted => { s.sound.volume = vol; s.sound.muted = muted; true }
                _ => false,
            }
        };
        if differs { super::changed(); }
        Ok(())
    }
}

/// Start hearing output changes (once, on the thread that asks for the status: the UI thread).
fn watch() {
    if WATCH.with(|w| w.borrow().is_some()) || WATCHING.load(Ordering::Relaxed) { return; }
    let r = (|| -> windows::core::Result<(IMMDeviceEnumerator, IMMNotificationClient)> {
        let en = enumerator()?;
        let l: IMMNotificationClient = OutputListener.into();
        // SAFETY: `en` is live and `l` is our listener, which WATCH keeps alive for the thread's life.
        unsafe { en.RegisterEndpointNotificationCallback(&l)? };
        Ok((en, l))
    })();
    match r {
        Ok(x) => {
            WATCH.with(|w| *w.borrow_mut() = Some(x));
            WATCHING.store(true, Ordering::Release);
            // An endpoint looked up before now has no callback: look it up again.
            EP.with(|e| *e.borrow_mut() = None);
        }
        Err(e) => log_once("audio watch", e.message()),
    }
}

/// The status the bar shows (sys::sound): read when the default output changed, the volume kept current by its
/// callback. Without notifications it's read each time, as the C#'s bar does then.
pub(super) fn status() -> Sound {
    watch();
    let gen = DEFAULT_GEN.load(Ordering::Acquire);
    {
        let g = STATUS.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(s) = g.as_ref() {
            if s.gen == gen && WATCHING.load(Ordering::Relaxed) && has_callback() { return s.sound.clone(); }
        }
    }
    let d = default_output();
    let notified = NOTIFIES.load(Ordering::Acquire);
    // SAFETY: `v` is a live IAudioEndpointVolume from endpoint().
    let (level, muted) = with_endpoint(|v| unsafe {
        Ok((v.GetMasterVolumeLevelScalar()?, v.GetMute().map(|m| m.as_bool()).unwrap_or(false)))
    }).unwrap_or((0.0, false));
    let sound = Sound { volume: level, muted, output: d.as_ref().map(|d| d.kind).unwrap_or_default(), device: d.map(|d| d.name).unwrap_or_default() };
    // A change heard while reading (its callback found nothing to update yet) may be newer than what was read:
    // then nothing is kept, and the next look reads again.
    let keep = NOTIFIES.load(Ordering::Acquire) == notified;
    *STATUS.lock().unwrap_or_else(|e| e.into_inner()) = keep.then(|| Status { sound: sound.clone(), gen });
    if !keep { super::changed(); }
    sound
}

// ───────────────────────── the icon ─────────────────────────

/// The sound icon for `kind` at `level`, muted or not (AudioOutputs.Icon): a 24-grid path for line_icon.
/// Speakers show the level in their waves; anything else is drawn as itself, crossed out when muted.
pub fn icon(kind: Output, level: u8, muted: bool) -> &'static str {
    use crate::theme::icons_data as i;
    static SLASHED: OnceLock<[&'static str; 5]> = OnceLock::new();
    let silent = muted || level == 0;
    let n = match kind {
        Output::Headphones => 0,
        Output::Headset => 1,
        Output::Earbuds => 2,
        Output::BtSpeaker => 3,
        Output::Screen => 4,
        Output::Speakers => return if silent { i::MUTE } else if level > 60 { i::VOLUME_LOUD } else { i::VOLUME },
    };
    let plain = [i::HEADPHONES, i::HEADSET, i::EARBUDS, i::BT_SPEAKER, i::SCREEN];
    if !silent { return plain[n]; }
    SLASHED.get_or_init(|| plain.map(|p| &*Box::leak(format!("{p}{}", i::SLASH).into_boxed_str())))[n]
}

// ───────────────────────── the volume keys (VolumeKeys) ─────────────────────────

const VK_VOLUME_MUTE: u32 = 0xAD;
const VK_VOLUME_DOWN: u32 = 0xAE;
const VK_VOLUME_UP: u32 = 0xAF;

thread_local! {
    static HOOK: Cell<HHOOK> = const { Cell::new(HHOOK(std::ptr::null_mut())) };
    static ON_KEY: RefCell<Option<Rc<dyn Fn()>>> = const { RefCell::new(None) };
}

unsafe extern "system" fn key_proc(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code >= 0 {
        // SAFETY: for a WH_KEYBOARD_LL hook with code >= 0, lParam points to a KBDLLHOOKSTRUCT that's valid for
        // this call, and `k` doesn't outlive it.
        let k = unsafe { &*(lp.0 as *const KBDLLHOOKSTRUCT) };
        if matches!(k.vkCode, VK_VOLUME_MUTE | VK_VOLUME_DOWN | VK_VOLUME_UP) {
            let msg = wp.0 as u32;
            if msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN {
                // The hook only notes the key: the audio calls run from the message loop, so a slow device never
                // holds up the keyboard (Windows drops a hook that takes too long).
                let vk = k.vkCode;
                crate::ui::later(move || volume_key(vk));
                let _ = crate::win::PostMessageW(HWND::default(), WM_NULL, WPARAM(0), LPARAM(0));
            }
            return LRESULT(1); // handled: Windows doesn't see it, so no pop-up
        }
    }
    // SAFETY: passes on the arguments Windows gave this hook, with the hook handle this thread installed.
    unsafe { CallNextHookEx(HOOK.with(|h| h.get()), code, wp, lp) }
}

fn volume_key(vk: u32) {
    if vk == VK_VOLUME_MUTE {
        if let Some((_, m)) = volume() { set_muted(!m); }
    } else if let Some((v, m)) = volume() {
        // Like Windows: a step of 2, and turning it up unmutes.
        if vk == VK_VOLUME_UP && m { set_muted(false); }
        let next = if vk == VK_VOLUME_UP { v as i32 + 2 } else { v as i32 - 2 };
        set_volume(next.clamp(0, 100) as u8);
    }
    if let Some(f) = ON_KEY.with(|o| o.borrow().clone()) { f(); }
}

/// Volume keys (VolumeKeys.cs): a low-level keyboard hook that takes the volume keys (mute, up/down by 2) and
/// shows them in the bar. Call on the UI thread; `on_change` runs there after each key.
pub fn volume_keys(on: bool, on_change: Option<Box<dyn Fn()>>) {
    ON_KEY.with(|o| *o.borrow_mut() = on_change.map(Rc::from));
    let h = HOOK.with(|h| h.get());
    if on && h.0.is_null() {
        // SAFETY: GetModuleHandleW(None) only returns this exe's handle; it takes no pointers.
        let inst = unsafe { windows::Win32::System::LibraryLoader::GetModuleHandleW(None) }.unwrap_or_default();
        // SAFETY: key_proc has the HOOKPROC signature, and `inst` is this exe's module.
        match unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(key_proc), inst, 0) } {
            Ok(h) => HOOK.with(|c| c.set(h)),
            Err(e) => crate::log(&format!("volume keys: hook failed {}", e.code().0 & 0xFFFF)),
        }
    } else if !on && !h.0.is_null() {
        let _ = UnhookWindowsHookEx(h);
        HOOK.with(|c| c.set(HHOOK(std::ptr::null_mut())));
    }
}
