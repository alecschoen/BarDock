//! The screens a bar goes on (Screens.cs's All and Chosen, App.Wanted). (`shell::screens` has the
//! shell's own copy.)

use windows::Win32::Devices::Display::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use crate::win::wstr;
use crate::win::{GetMonitorInfoW, MonitorFromPoint};

#[derive(Clone, Debug)]
pub struct Screen { pub id: String, #[allow(dead_code)] pub handle: HMONITOR, pub bounds: RECT, pub work: RECT, pub primary: bool }

/// Windows' display device (\\.\DISPLAY1) → a key of the monitor's name, model and port.
fn target_keys() -> Vec<(String, String)> {
    let mut map = Vec::new();
    // SAFETY: the counts and buffers are locals: `paths` and `modes` are made as long as the sizes Windows gave, and
    // each DisplayConfigGetDeviceInfo gets a header whose size field names the whole struct it heads.
    unsafe {
        let (mut np, mut nm) = (0u32, 0u32);
        if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut np, &mut nm).is_err() { return map; }
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); np as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); nm as usize];
        if QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS, &mut np, paths.as_mut_ptr(), &mut nm, modes.as_mut_ptr(), None).is_err() { return map; }
        for p in &paths[..np as usize] {
            let mut src = DISPLAYCONFIG_SOURCE_DEVICE_NAME::default();
            src.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME;
            src.header.size = std::mem::size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32;
            src.header.adapterId = p.sourceInfo.adapterId; src.header.id = p.sourceInfo.id;
            if DisplayConfigGetDeviceInfo(&mut src.header) != 0 { continue; }
            let mut tgt = DISPLAYCONFIG_TARGET_DEVICE_NAME::default();
            tgt.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME;
            tgt.header.size = std::mem::size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32;
            tgt.header.adapterId = p.targetInfo.adapterId; tgt.header.id = p.targetInfo.id;
            if DisplayConfigGetDeviceInfo(&mut tgt.header) != 0 { continue; }
            let mut friendly = wstr(&tgt.monitorFriendlyDeviceName);
            if friendly.is_empty() && tgt.outputTechnology.0 as u32 == 0x80000000 { friendly = "Built-in screen".into(); }
            let key = format!("{friendly}|{:04X}{:04X}|{:X}-{}", tgt.edidManufactureId, tgt.edidProductCodeId, tgt.outputTechnology.0 as u32, tgt.connectorInstance);
            map.push((wstr(&src.viewGdiDeviceName).to_lowercase(), key));
        }
    }
    map
}

pub fn all() -> Vec<Screen> {
    unsafe extern "system" fn each(h: HMONITOR, _: HDC, _: *mut RECT, l: LPARAM) -> BOOL {
        // SAFETY: `l` is the `&mut list` that all() passes to EnumDisplayMonitors, which calls this only while
        // that call runs, so the Vec is alive and nothing else touches it meanwhile.
        let v = unsafe { &mut *(l.0 as *mut Vec<(HMONITOR, MONITORINFOEXW)>) };
        let mut mi = MONITORINFOEXW::default();
        mi.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        // SAFETY: `mi` is a whole local MONITORINFOEXW and cbSize says so, so Windows may fill the extended fields.
        if unsafe { windows::Win32::Graphics::Gdi::GetMonitorInfoW(h, &mut mi as *mut _ as *mut MONITORINFO) }.as_bool() { v.push((h, mi)); }
        TRUE
    }
    let mut list: Vec<(HMONITOR, MONITORINFOEXW)> = Vec::new();
    // SAFETY: `each` has the MONITORENUMPROC signature and casts lParam back to this same `list`, which outlives the call.
    unsafe { let _ = EnumDisplayMonitors(None, None, Some(each), LPARAM(&mut list as *mut _ as isize)); }
    list.sort_by_key(|(_, m)| (m.monitorInfo.rcMonitor.left, m.monitorInfo.rcMonitor.top));
    let keys = target_keys();
    let mut used = std::collections::HashSet::new();
    let mut res = Vec::new();
    for (h, mi) in list {
        let dev = wstr(&mi.szDevice);
        // The last path for a device wins, as in shell::screens (cloned screens).
        let mut id = keys.iter().rfind(|k| k.0 == dev.to_lowercase()).map(|k| k.1.clone()).unwrap_or(dev);
        while !used.insert(id.clone()) { id.push('+'); }
        res.push(Screen { id, handle: h, bounds: mi.monitorInfo.rcMonitor, work: mi.monitorInfo.rcWork, primary: mi.monitorInfo.dwFlags & 1 != 0 });
    }
    if res.is_empty() { res.push(primary()); }
    res
}

/// The main screen.
pub fn primary() -> Screen {
    let h = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
    let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    let _ = GetMonitorInfoW(h, &mut mi);
    Screen { id: "primary".into(), handle: h, bounds: mi.rcMonitor, work: mi.rcWork, primary: true }
}

/// The screen ids the bars go on: None for the main screen, then the other chosen ones (App.Wanted).
pub fn wanted(mode: &str, picked: &[String]) -> Vec<Option<String>> {
    if mode != "all" && mode != "pick" { return vec![None]; }
    let all = all();
    let mut res: Vec<Option<String>> = all.iter()
        .filter(|s| mode == "all" || picked.contains(&s.id))
        .map(|s| if s.primary { None } else { Some(s.id.clone()) }).collect();
    if res.is_empty() { res.push(None); }
    res
}

/// The screen with this id now (None, or gone: the main screen).
pub fn of(id: Option<&str>) -> Screen {
    match id { Some(id) => all().into_iter().find(|s| s.id == id).unwrap_or_else(primary), None => primary() }
}
