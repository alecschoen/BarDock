//! The brightness of the main display (DisplayBrightness in SystemControls.cs): a laptop's own panel through WMI,
//! or an external monitor over DDC/CI. Setting it is slow (DDC especially), so writes go to one background worker
//! that only writes the latest value, at most every 150 ms.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicI32, AtomicU8, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use windows::core::{BSTR, VARIANT};
use windows::Win32::Devices::Display::*;
use windows::Win32::Foundation::POINT;
use windows::Win32::Graphics::Gdi::MONITOR_DEFAULTTOPRIMARY;
use windows::Win32::System::Com::*;
use windows::Win32::System::Wmi::*;

use super::ctl::BrightSource;
use super::util::{err_text, log_once, round_even, Com};
use crate::win::{CoCreateInstance, GetMonitorBrightness, MonitorFromPoint};

/// Where the brightness comes from, found the first time the card opens (0 Unknown, 1 None, 2 Laptop, 3 Monitor).
static FOUND: AtomicU8 = AtomicU8::new(0);
/// One WMI/DDC call at a time.
static IO: Mutex<()> = Mutex::new(());
/// The value waiting to be written (-1: none) and whether the worker runs.
static GATE: Mutex<(i32, bool)> = Mutex::new((-1, false));
/// DisplayBrightness.Last (-1: none yet).
static LAST: AtomicI32 = AtomicI32::new(-1);

thread_local! {
    static LISTENERS: RefCell<Vec<Rc<dyn Fn(u8)>>> = const { RefCell::new(Vec::new()) };
}

pub fn found() -> BrightSource {
    match FOUND.load(Ordering::Acquire) { 1 => BrightSource::None, 2 => BrightSource::Laptop, 3 => BrightSource::Monitor, _ => BrightSource::Unknown }
}

fn set_found(s: BrightSource) {
    FOUND.store(match s { BrightSource::Unknown => 0, BrightSource::None => 1, BrightSource::Laptop => 2, BrightSource::Monitor => 3 }, Ordering::Release);
}

/// The brightness 0–100, or None if it can't be read. With `probe`, look again for a laptop panel or a DDC monitor
/// (a monitor may have been plugged in since); otherwise use what was found. Slow: off the UI thread.
pub fn read(probe: bool) -> Option<u8> {
    let _io = IO.lock().unwrap_or_else(|e| e.into_inner());
    if probe || found() == BrightSource::Unknown {
        if let Some(v) = read_wmi() { set_found(BrightSource::Laptop); return Some(v); }
        let v = read_ddc();
        set_found(if v.is_some() { BrightSource::Monitor } else { BrightSource::None });
        return v;
    }
    match found() {
        BrightSource::Laptop => read_wmi(),
        BrightSource::Monitor => read_ddc(),
        _ => None,
    }
}

pub fn last() -> Option<u8> { u8::try_from(LAST.load(Ordering::Acquire)).ok() }

pub fn on_change(f: impl Fn(u8) + 'static) { LISTENERS.with(|l| l.borrow_mut().push(Rc::new(f))); }

/// DisplayBrightness.Announce: remember it and tell the listeners (on the UI thread).
pub fn announce(v: u8) {
    let v = v.min(100);
    LAST.store(v as i32, Ordering::Release);
    let all: Vec<_> = LISTENERS.with(|l| l.borrow().clone());
    for f in all { f(v); }
}

/// Ask for a new brightness. Returns at once; the newest value wins.
pub fn set(v: u8) {
    let v = v.min(100);
    announce(v);
    {
        let mut g = GATE.lock().unwrap_or_else(|e| e.into_inner());
        g.0 = v as i32;
        if g.1 { return; }
        g.1 = true;
    }
    let spawned = std::thread::Builder::new().name("BarDock brightness".into()).spawn(worker);
    if spawned.is_err() { GATE.lock().unwrap_or_else(|e| e.into_inner()).1 = false; }
}

fn worker() {
    let _com = Com::mta();
    loop {
        let v = {
            let mut g = GATE.lock().unwrap_or_else(|e| e.into_inner());
            if g.0 < 0 { g.1 = false; return; }
            let v = g.0;
            g.0 = -1;
            v as u8
        };
        let start = Instant::now();
        {
            let _io = IO.lock().unwrap_or_else(|e| e.into_inner());
            let r = match found() {
                BrightSource::Laptop => write_wmi(v),
                BrightSource::Monitor => { write_ddc(v); Ok(()) }
                _ => Ok(()),
            };
            if let Err(e) = r { log_once("brightness set", err_text(&e)); }
        }
        let rest = Duration::from_millis(150).saturating_sub(start.elapsed());
        if !rest.is_zero() { std::thread::sleep(rest); }
    }
}

// ── laptop panel (WMI) ──

fn wmi() -> windows::core::Result<IWbemServices> {
    // SAFETY: plain COM calls on interfaces we just created and own; the BSTRs live through each call.
    unsafe {
        let loc: IWbemLocator = CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER)?;
        let svc = loc.ConnectServer(&BSTR::from(r"root\wmi"), &BSTR::new(), &BSTR::new(), &BSTR::new(), 0, &BSTR::new(), None)?;
        // What the scripting objects the C# uses do by themselves: let WMI act as us.
        CoSetProxyBlanket(&svc, 10 /* RPC_C_AUTHN_WINNT */, 0 /* RPC_C_AUTHZ_NONE */, None, RPC_C_AUTHN_LEVEL_CALL,
                          RPC_C_IMP_LEVEL_IMPERSONATE, None, EOAC_NONE)?;
        Ok(svc)
    }
}

fn query(svc: &IWbemServices, q: &str) -> windows::core::Result<Vec<IWbemClassObject>> {
    let mut out = Vec::new();
    // SAFETY: `svc` is a live IWbemServices; `row` and `n` are locals sized for the one object asked for.
    unsafe {
        let en = svc.ExecQuery(&BSTR::from("WQL"), &BSTR::from(q), WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY, None)?;
        loop {
            let mut row = [None];
            let mut n = 0u32;
            let hr = en.Next(WBEM_INFINITE, &mut row, &mut n);
            if hr.is_err() { return Err(hr.into()); }
            match row[0].take() { Some(o) if n > 0 => out.push(o), _ => break }
        }
    }
    Ok(out)
}

fn read_wmi() -> Option<u8> {
    let r = (|| -> windows::core::Result<Option<u8>> {
        let svc = wmi()?;
        let set = query(&svc, "SELECT CurrentBrightness FROM WmiMonitorBrightness WHERE Active=TRUE")?;
        let Some(o) = set.first() else { return Ok(None) };
        let mut v = VARIANT::new();
        // SAFETY: `o` is a live IWbemClassObject from the query, the name is a static w! string, and `v` is a local VARIANT.
        unsafe { o.Get(windows::core::w!("CurrentBrightness"), 0, &mut v, None, None)? };
        Ok(Some(i32::try_from(&v)?.clamp(0, 100) as u8))
    })();
    // A desktop PC has no such panel.
    r.unwrap_or_else(|e| { log_once("brightness wmi", err_text(&e)); None })
}

fn write_wmi(v: u8) -> windows::core::Result<()> {
    let svc = wmi()?;
    let set = query(&svc, "SELECT * FROM WmiMonitorBrightnessMethods WHERE Active=TRUE")?;
    if set.is_empty() { return Ok(()); }
    // SAFETY: every object used here is ours and alive (from the query or the calls before it); the names are static w!
    // strings or BSTRs that outlive the calls, and the out-params are locals.
    unsafe {
        let mut class = None;
        svc.GetObject(&BSTR::from("WmiMonitorBrightnessMethods"), WBEM_GENERIC_FLAG_TYPE(0), None, Some(&mut class), None)?;
        let Some(class) = class else { return Ok(()) };
        for o in &set {
            let mut path = VARIANT::new();
            o.Get(windows::core::w!("__PATH"), 0, &mut path, None, None)?;
            let path = BSTR::try_from(&path)?;
            let mut sig = None;
            class.GetMethod(windows::core::w!("WmiSetBrightness"), 0, &mut sig, std::ptr::null_mut())?;
            let Some(sig) = sig else { continue };
            let args = sig.SpawnInstance(0)?;
            args.Put(windows::core::w!("Timeout"), 0, &VARIANT::from(1i32), 0)?;
            args.Put(windows::core::w!("Brightness"), 0, &VARIANT::from(v), 0)?;
            svc.ExecMethod(&path, &BSTR::from("WmiSetBrightness"), WBEM_GENERIC_FLAG_TYPE(0), None, &args, None, None)?;
        }
    }
    Ok(())
}

// ── external monitor (DDC/CI) ──

fn with_monitors<T>(use_: impl FnOnce(&[PHYSICAL_MONITOR]) -> Option<T>) -> Option<T> {
    // SAFETY: `n` and `mons` are locals, `mons` is sized to the count Windows gave, and the handles are only used before
    // DestroyPhysicalMonitors releases them.
    unsafe {
        let hmon = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        if hmon.is_invalid() { return None; }
        let mut n = 0u32;
        if GetNumberOfPhysicalMonitorsFromHMONITOR(hmon, &mut n).is_err() || n == 0 { return None; }
        let mut mons = vec![PHYSICAL_MONITOR::default(); n as usize];
        if GetPhysicalMonitorsFromHMONITOR(hmon, &mut mons).is_err() { return None; }
        let r = use_(&mons);
        let _ = DestroyPhysicalMonitors(&mons);
        r
    }
}

fn read_ddc() -> Option<u8> {
    with_monitors(|mons| {
        for m in mons {
            let (mut min, mut cur, mut max) = (0u32, 0u32, 0u32);
            if GetMonitorBrightness(m.hPhysicalMonitor, &mut min, &mut cur, &mut max) != 0 && max > min {
                return Some(round_even((cur.clamp(min, max) - min) as f64 * 100.0 / (max - min) as f64) as u8);
            }
        }
        None
    })
}

fn write_ddc(v: u8) {
    with_monitors(|mons| {
        for m in mons {
            let (mut min, mut cur, mut max) = (0u32, 0u32, 0u32);
            if GetMonitorBrightness(m.hPhysicalMonitor, &mut min, &mut cur, &mut max) != 0 && max > min {
                let to = min + round_even((max - min) as f64 * v as f64 / 100.0) as u32;
                // SAFETY: `m` is a physical monitor handle from GetPhysicalMonitorsFromHMONITOR that with_monitors hasn't destroyed yet.
                unsafe { SetMonitorBrightness(m.hPhysicalMonitor, to); }
            }
        }
        Some(())
    });
}
