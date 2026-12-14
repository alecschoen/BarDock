//! Where the accent colour comes from (setting accent_source): your own colour, Windows' accent colour, or a
//! colour picked from the desktop wallpaper (WallpaperAccent.cs).
#![allow(dead_code)]

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::*;
use windows::Win32::UI::Shell::{DesktopWallpaper, IDesktopWallpaper, FOLDERID_RoamingAppData};
use windows::Win32::UI::WindowsAndMessaging::{SystemParametersInfoW, SPI_GETDESKWALLPAPER, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS};

use crate::gfx::Rgba;
use crate::settings::{combine, known_folder, log, Settings};
use crate::theme::Theme;
use crate::win::{CoCreateInstance, CoInitializeEx, DwmGetColorizationColor, GetMonitorInfoW, MonitorFromPoint};

/// (key, colour) of the last wallpaper looked at.
static CACHE: Mutex<(Option<String>, Option<Rgba>)> = Mutex::new((None, None));
static LOGGED: AtomicBool = AtomicBool::new(false);

fn log_once(what: &str, err: &str) {
    if LOGGED.swap(true, Ordering::Relaxed) { return; }
    log(&format!("accent {}: {}", what, err));
}

const fn rgb(r: u8, g: u8, b: u8) -> Rgba { Rgba(r, g, b, 255) }

/// The accent colour for the chosen source, or `fallback` if there's none.
pub fn resolve(s: &Settings, fallback: Rgba) -> Rgba {
    match s.accent_source.to_lowercase().as_str() {
        "windows" => windows_accent().unwrap_or(fallback),
        "wallpaper" => cached_wallpaper_color().unwrap_or(fallback),
        _ => Theme::try_parse(&s.accent).unwrap_or(fallback),
    }
}

/// The wallpaper's colour, worked out again only when the wallpaper changes.
fn cached_wallpaper_color() -> Option<Rgba> {
    let key = current_wallpaper_key();
    {
        let c = CACHE.lock().unwrap_or_else(|e| e.into_inner());
        if key.is_some() && key == c.0 { return c.1; }
    }
    let c = from_wallpaper();
    *CACHE.lock().unwrap_or_else(|e| e.into_inner()) = (key, c);
    c
}

// ───────────────────────── Windows' accent ─────────────────────────

/// The accent colour chosen in Windows Settings → Personalisation → Colours.
pub fn windows_accent() -> Option<Rgba> {
    if let Some(abgr) = crate::settings::reg_dword_hkcu(windows::core::h!("Software\\Microsoft\\Windows\\DWM"), windows::core::h!("AccentColor")) {
        return Some(rgb((abgr & 0xFF) as u8, ((abgr >> 8) & 0xFF) as u8, ((abgr >> 16) & 0xFF) as u8));
    }
    let mut argb = 0u32;
    let mut opaque = BOOL(0);
    // A failing HRESULT gives None (the C# checks for 0 and logs only exceptions, which this can't throw).
    DwmGetColorizationColor(&mut argb, &mut opaque)
        .ok()
        .map(|()| rgb(((argb >> 16) & 0xFF) as u8, ((argb >> 8) & 0xFF) as u8, (argb & 0xFF) as u8))
}

// ───────────────────────── the wallpaper ─────────────────────────

/// Something that changes when the wallpaper does (its file and when it was written), to tell cheaply
/// whether to pick the colour again. None if the wallpaper can't be found.
pub fn current_wallpaper_key() -> Option<String> {
    let (path, solid) = wallpaper();
    if let Some(p) = path { return Some(format!("{}|{}", p, last_write_ticks_utc(&p))); }
    // WPF's Color.ToString(): #AARRGGBB.
    solid.map(|c| format!("colour|#{:02X}{:02X}{:02X}{:02X}", c.3, c.0, c.1, c.2))
}

/// File.GetLastWriteTimeUtc(path).Ticks: 100 ns steps since 0001-01-01 (a missing file gives 1601-01-01, as .NET does).
fn last_write_ticks_utc(path: &str) -> i64 {
    use std::os::windows::fs::MetadataExt;
    const FILETIME_TO_TICKS: i64 = 504_911_232_000_000_000;
    let ft = std::fs::metadata(path).map(|m| m.last_write_time()).unwrap_or(0);
    ft as i64 + FILETIME_TO_TICKS
}

/// A vivid colour from the wallpaper, made dark enough for white text. None if the wallpaper is grey or
/// can't be read. Reading the picture takes some milliseconds: `from_wallpaper_async` keeps it off the UI thread.
pub fn from_wallpaper() -> Option<Rgba> {
    let (path, solid) = wallpaper();
    if let Some(p) = path {
        return match from_picture(&p) {
            Ok(c) => c,
            Err(e) => { log_once("wallpaper", &e); None }
        };
    }
    if let Some(c) = solid {
        // A plain colour background: use it if it's a colour at all.
        let (_, s, v) = to_hsv(c.0 as f64 / 255.0, c.1 as f64 / 255.0, c.2 as f64 / 255.0);
        return if s < 0.2 || v < 0.2 { None } else { Some(usable_color(c)) };
    }
    None
}

/// from_wallpaper on another thread (Task.Run). The thread joins COM's multithreaded apartment for the shell and
/// WIC calls, as a .NET thread-pool thread is.
pub fn from_wallpaper_async() -> std::thread::JoinHandle<Option<Rgba>> {
    std::thread::spawn(|| {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        from_wallpaper()
    })
}

/// The primary screen's wallpaper file, or the background colour if there's no picture.
fn wallpaper() -> (Option<String>, Option<Rgba>) {
    let (path, solid) = match from_desktop_wallpaper() {
        Ok(r) => r,
        Err(e) => { log_once("desktop wallpaper", &e.message()); (None, None) }
    };
    if let Some(p) = path.filter(|p| usable_path(p)) { return (Some(p), None); }

    let mut buf = [0u16; 520];
    // SAFETY: `buf` is a local of 520 UTF-16 units and its length in characters is what we pass, so Windows can't write past it.
    let ok = unsafe {
        SystemParametersInfoW(SPI_GETDESKWALLPAPER, buf.len() as u32, Some(buf.as_mut_ptr() as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0))
    };
    if ok.is_ok() {
        let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        let s = String::from_utf16_lossy(&buf[..n]);
        if usable_path(&s) { return (Some(s), None); }
    }

    // What Windows keeps a copy of (the original file may have been moved or deleted).
    let transcoded = combine(&known_folder(&FOLDERID_RoamingAppData), "Microsoft\\Windows\\Themes\\TranscodedWallpaper");
    if solid.is_none() && std::path::Path::new(&transcoded).is_file() { return (Some(transcoded), None); }
    (None, solid)
}

fn usable_path(path: &str) -> bool { !path.trim().is_empty() && std::path::Path::new(path).is_file() }

/// A string the shell allocated, read and freed.
unsafe fn take(p: PWSTR) -> Option<String> {
    if p.is_null() { return None; }
    // SAFETY: the caller hands over a string the shell made, NUL-terminated and not null (checked above).
    let s = unsafe { p.to_string() }.ok();
    // SAFETY: the shell allocated it with CoTaskMemAlloc and the caller doesn't use it again, so it's freed once.
    unsafe { CoTaskMemFree(Some(p.0 as *const _)); }
    s
}

fn from_desktop_wallpaper() -> windows::core::Result<(Option<String>, Option<Rgba>)> {
    // SAFETY: `dw` is the shell's wallpaper object, alive for the block; every string it hands back goes through `take` exactly once (null ones are skipped), and `id`/`first` are only borrowed as PCWSTR while still unfreed.
    unsafe {
        let dw: IDesktopWallpaper = CoCreateInstance(&DesktopWallpaper, None, CLSCTX_ALL)?;
        let mut path: Option<String> = None;

        // The primary screen's wallpaper (each screen can have its own).
        let primary = primary_monitor();
        if let Ok(n) = dw.GetMonitorDevicePathCount() {
            let mut i = 0;
            while i < n && path.is_none() {
                let id = match dw.GetMonitorDevicePathAt(i) { Ok(p) if !p.is_null() => p, _ => { i += 1; continue; } };
                if let Ok(r) = dw.GetMonitorRECT(PCWSTR(id.0)) {
                    if r.left == primary.left && r.top == primary.top && r.right == primary.right && r.bottom == primary.bottom {
                        if let Ok(p) = dw.GetWallpaper(PCWSTR(id.0)) {
                            path = take(p).filter(|s| !s.is_empty());
                        }
                    }
                }
                let _ = take(id);
                i += 1;
            }
            if path.is_none() && n > 0 {
                if let Ok(first) = dw.GetMonitorDevicePathAt(0) {
                    if !first.is_null() {
                        if let Ok(p) = dw.GetWallpaper(PCWSTR(first.0)) {
                            path = take(p).filter(|s| !s.is_empty());
                        }
                    }
                    let _ = take(first);
                }
            }
        }
        if path.is_some() { return Ok((path, None)); }

        if let Ok(bgr) = dw.GetBackgroundColor() {
            let bgr = bgr.0;
            return Ok((None, Some(rgb((bgr & 0xFF) as u8, ((bgr >> 8) & 0xFF) as u8, ((bgr >> 16) & 0xFF) as u8))));
        }
        Ok((None, None))
    }
}

/// The primary screen's rectangle (Native.PrimaryMonitor().rcMonitor).
fn primary_monitor() -> RECT {
    let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    let _ = GetMonitorInfoW(MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY), &mut mi);
    mi.rcMonitor
}

/// Shrink the picture to about 64 pixels wide, sort its colourful pixels into 24 hues, weighted by how
/// vivid they are, and take the average colour of the strongest hue.
fn from_picture(path: &str) -> Result<Option<Rgba>, String> {
    // Read it all first (BitmapCacheOption.OnLoad), sharing the file as FileShare.ReadWrite | Delete does.
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    // SAFETY: `bytes` lives through the call, and decode_bgra needs nothing else of us (without COM on this thread the WIC factory just fails to come).
    let (w, h, px) = unsafe { decode_bgra(&bytes, 64) }.map_err(|e| e.message())?;
    if w == 0 || h == 0 { return Ok(None); }

    const BUCKETS: usize = 24;
    let mut weight = [0f64; BUCKETS];
    let mut rs = [0f64; BUCKETS];
    let mut gs = [0f64; BUCKETS];
    let mut bs = [0f64; BUCKETS];
    let mut count = 0usize;
    for p in px.chunks_exact(4) {
        if p[3] < 128 { continue; }
        count += 1;
        let (b, g, r) = (p[0] as f64 / 255.0, p[1] as f64 / 255.0, p[2] as f64 / 255.0);
        let (hue, s, v) = to_hsv(r, g, b);
        // Leave out greys, near-black and near-white: they're not what makes a picture's colour.
        if s < 0.2 || v < 0.18 || (v > 0.92 && s < 0.3) { continue; }
        let k = (BUCKETS - 1).min((hue / 360.0 * BUCKETS as f64) as i32 as usize);
        let wt = s * v;
        weight[k] += wt;
        rs[k] += r * wt;
        gs[k] += g * wt;
        bs[k] += b * wt;
    }
    if count == 0 { return Ok(None); }

    // The strongest hue, counting its neighbours a little so a colour split across two buckets still wins.
    let mut best: i32 = -1;
    let mut best_score = 0.0;
    for k in 0..BUCKETS {
        let score = weight[k] + 0.5 * (weight[(k + BUCKETS - 1) % BUCKETS] + weight[(k + 1) % BUCKETS]);
        if score > best_score { best_score = score; best = k as i32; }
    }
    // Almost nothing colourful: a grey or black-and-white picture.
    if best < 0 || weight[best as usize] < count as f64 * 0.02 { return Ok(None); }

    let best = best as usize;
    let wsum = weight[best];
    let ch = |x: f64| ((x / wsum).clamp(0.0, 1.0) * 255.0).round_ties_even() as u8;
    let avg = rgb(ch(rs[best]), ch(gs[best]), ch(bs[best]));
    Ok(Some(usable_color(avg)))
}

/// Decode the first frame with WIC, scaled to `width` pixels wide keeping its shape (BitmapImage with
/// DecodePixelWidth; Fant scaling, as WPF's TransformedBitmap), as 32-bit BGRA.
unsafe fn decode_bgra(bytes: &[u8], width: u32) -> windows::core::Result<(u32, u32, Vec<u8>)> {
    // SAFETY: `bytes` is borrowed for the whole call and the stream reads it in place, so it outlives the stream, the
    // decoder and everything made from them, all dropped before we return; the sizes are locals for GetSize, and
    // CopyPixels is given `px`'s real length, which WIC checks against the stride (w * 4) times h.
    unsafe {
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let stream = wic.CreateStream()?;
        stream.InitializeFromMemory(bytes)?;
        let decoder = wic.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnLoad)?;
        let frame = decoder.GetFrame(0)?;
        let (mut sw, mut sh) = (0u32, 0u32);
        frame.GetSize(&mut sw, &mut sh)?;
        if sw == 0 || sh == 0 { return Ok((0, 0, Vec::new())); }
        let dw = width;
        let dh = ((sh as f64 * width as f64 / sw as f64).round_ties_even() as u32).max(1);
        let scaler = wic.CreateBitmapScaler()?;
        scaler.Initialize(&frame, dw, dh, WICBitmapInterpolationModeFant)?;
        let conv = wic.CreateFormatConverter()?;
        conv.Initialize(&scaler, &GUID_WICPixelFormat32bppBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
        let (mut w, mut h) = (0u32, 0u32);
        conv.GetSize(&mut w, &mut h)?;
        let mut px = vec![0u8; (w * h * 4) as usize];
        conv.CopyPixels(std::ptr::null(), w * 4, &mut px)?;
        Ok((w, h, px))
    }
}

/// Turn a colour into one that works as an accent: saturated enough to look like a colour, and not so
/// light that white text on it is hard to read.
fn usable_color(c: Rgba) -> Rgba {
    let (h, s, v) = to_hsv(c.0 as f64 / 255.0, c.1 as f64 / 255.0, c.2 as f64 / 255.0);
    let s = s.max(0.45);
    let mut v = v.clamp(0.55, 0.85);
    let mut out = from_hsv(h, s, v);
    // Yellows and light greens are bright even at the same value: darken until white text has 3:1 contrast.
    while v > 0.55 && 1.05 / (luminance(out) + 0.05) < 3.0 {
        v = (v - 0.03).max(0.55);
        out = from_hsv(h, s, v);
    }
    out
}

fn luminance(c: Rgba) -> f64 {
    fn l(x: u8) -> f64 {
        let s = x as f64 / 255.0;
        if s <= 0.03928 { s / 12.92 } else { ((s + 0.055) / 1.055).powf(2.4) }
    }
    0.2126 * l(c.0) + 0.7152 * l(c.1) + 0.0722 * l(c.2)
}

/// (hue in degrees, saturation, value), all from 0..1 channels.
fn to_hsv(r: f64, g: f64, b: f64) -> (f64, f64, f64) {
    let max = r.max(g.max(b));
    let min = r.min(g.min(b));
    let d = max - min;
    let v = max;
    let s = if max <= 0.0 { 0.0 } else { d / max };
    if d <= 0.0 { return (0.0, s, v); }
    let mut h = if max == r { 60.0 * (((g - b) / d) % 6.0) } else if max == g { 60.0 * ((b - r) / d + 2.0) } else { 60.0 * ((r - g) / d + 4.0) };
    if h < 0.0 { h += 360.0; }
    (h, s, v)
}

fn from_hsv(h: f64, s: f64, v: f64) -> Rgba {
    let c = v * s;
    let x = c * (1.0 - (h / 60.0 % 2.0 - 1.0).abs());
    let m = v - c;
    let (r, g, b) = if h < 60.0 { (c, x, 0.0) }
        else if h < 120.0 { (x, c, 0.0) }
        else if h < 180.0 { (0.0, c, x) }
        else if h < 240.0 { (0.0, x, c) }
        else if h < 300.0 { (x, 0.0, c) }
        else { (c, 0.0, x) };
    let ch = |x: f64| ((x + m) * 255.0).round_ties_even() as u8;
    rgb(ch(r), ch(g), ch(b))
}
