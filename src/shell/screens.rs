//! The connected screens, and which of them the bar and the dock go on (Screens.cs).
//!
//! A screen's `id` is made from the monitor's name and the port it's plugged into, so a choice made for it survives
//! unplugging and Windows renumbering its displays. The ids are the C#'s, so settings.json's `barScreenIds` and
//! `dockScreenIds` mean the same screens to both.

use windows::Win32::Devices::Display::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use crate::win::wstr;
use crate::win::{GetMonitorInfoW, MonitorFromPoint};

/// One connected screen (ScreenInfo).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScreenInfo {
    pub id: String,
    pub name: String,
    pub handle: HMONITOR,
    pub bounds: RECT,
    pub work: RECT,
    pub primary: bool,
}

/// The main screen's area and work area (Native.PrimaryMonitor).
pub fn primary() -> MONITORINFO {
    let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    let _ = GetMonitorInfoW(MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY), &mut mi);
    mi
}

/// Every connected screen, left to right (then top to bottom).
pub fn all() -> Vec<ScreenInfo> {
    let names = target_names();
    let mut list: Vec<(HMONITOR, MONITORINFOEXW)> = Vec::new();
    unsafe extern "system" fn each(h: HMONITOR, _dc: HDC, _r: *mut RECT, data: LPARAM) -> BOOL {
        // SAFETY: `data` is the `&mut list` passed to EnumDisplayMonitors below, which calls this only before it returns,
        // while nothing else touches the list.
        let list = unsafe { &mut *(data.0 as *mut Vec<(HMONITOR, MONITORINFOEXW)>) };
        let mut mi = MONITORINFOEXW::default();
        mi.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        // SAFETY: MONITORINFOEXW starts with a MONITORINFO, and cbSize tells Windows the whole EX struct is there to fill.
        if unsafe { windows::Win32::Graphics::Gdi::GetMonitorInfoW(h, &mut mi as *mut _ as *mut MONITORINFO) }.as_bool() { list.push((h, mi)); }
        TRUE
    }
    // SAFETY: `each` reads LPARAM as a pointer to `list`, which lives on this stack frame until the call returns.
    unsafe { let _ = EnumDisplayMonitors(HDC::default(), None, Some(each), LPARAM(&mut list as *mut _ as isize)); }
    list.sort_by_key(|(_, mi)| (mi.monitorInfo.rcMonitor.left, mi.monitorInfo.rcMonitor.top));

    let mut result: Vec<ScreenInfo> = Vec::new();
    let mut used = std::collections::HashSet::new();
    for (n, (h, mi)) in list.iter().enumerate() {
        let primary = mi.monitorInfo.dwFlags & 1 != 0;
        let device = wstr(&mi.szDevice);
        // The last path for a device wins (a dictionary in the C#), for cloned screens.
        let t = names.iter().rfind(|(d, _, _)| d.eq_ignore_ascii_case(&device));
        let name = match t { Some((_, f, _)) if !f.is_empty() => f.clone(), _ => format!("Screen {}", n + 1) };
        let mut id = t.map(|(_, _, k)| k.clone()).unwrap_or(device);
        // Two identical monitors on identical ports can't be told apart: keep their ids unique anyway.
        while !used.insert(id.clone()) { id.push('+'); }
        result.push(ScreenInfo { id, name, handle: *h, bounds: mi.monitorInfo.rcMonitor, work: mi.monitorInfo.rcWork, primary });
    }
    if result.is_empty() {
        let p = primary();
        result.push(ScreenInfo { id: "primary".into(), name: "Main screen".into(), handle: HMONITOR::default(), bounds: p.rcMonitor, work: p.rcWork, primary: true });
    }
    result
}

/// The screens a bar or dock should be on: main | all | pick (the ids picked). Never none.
pub fn chosen(mode: &str, picked: &[String]) -> Vec<ScreenInfo> {
    let all = all();
    let main = all.iter().find(|s| s.primary).unwrap_or(&all[0]).clone();
    let mut res: Vec<ScreenInfo> = match mode {
        "all" => all.clone(),
        "pick" => all.iter().filter(|s| picked.contains(&s.id)).cloned().collect(),
        _ => vec![main.clone()],
    };
    // None of the picked screens is connected: the main screen keeps it, so it's never lost.
    if res.is_empty() { res.push(main); }
    res
}

/// The screen with this id now, or the main screen if it's gone.
/// The dock asks every frame while it moves, and naming the screens (QueryDisplayConfig) is slow, so which handle
/// an id has is remembered for a second, or until the screens change (`forget`).
pub fn info(id: Option<&str>) -> MONITORINFO {
    use std::time::{Duration, Instant};
    if let Some(id) = id {
        let read = |h: HMONITOR| {
            let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
            (!h.is_invalid() && GetMonitorInfoW(h, &mut mi).as_bool()).then_some(mi)
        };
        let kept = KNOWN.with(|k| k.borrow().as_ref().filter(|(at, _)| at.elapsed() < Duration::from_secs(1))
            .and_then(|(_, l)| l.iter().find(|(i, _)| i == id).map(|(_, h)| *h)));
        if let Some(mi) = kept.and_then(read) { return mi; }
        let list: Vec<(String, HMONITOR)> = all().into_iter().map(|s| (s.id, s.handle)).collect();
        let h = list.iter().find(|(i, _)| i == id).map(|(_, h)| *h);
        KNOWN.with(|k| *k.borrow_mut() = Some((Instant::now(), list)));
        if let Some(mi) = h.and_then(read) { return mi; }
    }
    primary()
}

thread_local! {
    static KNOWN: std::cell::RefCell<Option<(std::time::Instant, Vec<(String, HMONITOR)>)>> = const { std::cell::RefCell::new(None) };
}

/// The screens changed: look them up again next time.
pub fn forget() { KNOWN.with(|k| *k.borrow_mut() = None); }

/// The screen's handle now (null if it's gone or it's the main screen's job).
pub fn handle(id: Option<&str>) -> HMONITOR {
    match id { None => HMONITOR::default(), Some(id) => all().into_iter().find(|s| s.id == id).map(|s| s.handle).unwrap_or_default() }
}

/// This screen's area, or the main screen's if the handle is null or no longer valid.
pub fn of(handle: HMONITOR) -> MONITORINFO {
    let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    if !handle.is_invalid() && GetMonitorInfoW(handle, &mut mi).as_bool() { return mi; }
    primary()
}

/// The screen a window is on (Native.MonitorOf).
pub fn monitor_of(hwnd: HWND) -> MONITORINFO {
    // SAFETY: plain values only; Windows checks the window handle and falls back to the nearest screen.
    unsafe { of(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST)) }
}

/// Windows' display device (\\.\DISPLAY1) → the monitor's name and a key of name, model and port.
fn target_names() -> Vec<(String, String, String)> {
    let mut map = Vec::new();
    // SAFETY: the two arrays are made as long as GetDisplayConfigBufferSizes asked for, and their lengths are passed
    // in np and nm. Each device-info header has its size set to the whole struct it heads, so Windows fills only that.
    unsafe {
        let (mut np, mut nm) = (0u32, 0u32);
        if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut np, &mut nm).is_err() { return map; }
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); np as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); nm as usize];
        if QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS, &mut np, paths.as_mut_ptr(), &mut nm, modes.as_mut_ptr(), None).is_err() { return map; }
        for p in paths.iter().take(np as usize) {
            let mut src = DISPLAYCONFIG_SOURCE_DEVICE_NAME::default();
            src.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME;
            src.header.size = std::mem::size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32;
            src.header.adapterId = p.sourceInfo.adapterId;
            src.header.id = p.sourceInfo.id;
            if DisplayConfigGetDeviceInfo(&mut src.header) != 0 { continue; }
            let mut tgt = DISPLAYCONFIG_TARGET_DEVICE_NAME::default();
            tgt.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME;
            tgt.header.size = std::mem::size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32;
            tgt.header.adapterId = p.targetInfo.adapterId;
            tgt.header.id = p.targetInfo.id;
            if DisplayConfigGetDeviceInfo(&mut tgt.header) != 0 { continue; }
            let mut friendly = wstr(&tgt.monitorFriendlyDeviceName);
            let tech = tgt.outputTechnology.0 as u32;
            if friendly.is_empty() && tech == 0x8000_0000 { friendly = "Built-in screen".into(); }
            let key = format!("{friendly}|{:04X}{:04X}|{:X}-{}", tgt.edidManufactureId, tgt.edidProductCodeId, tech, tgt.connectorInstance);
            map.push((wstr(&src.viewGdiDeviceName), friendly, key));
        }
    }
    map
}
