//! Small pictures of windows taken while they're on screen, for the previews of minimized windows (WindowSnapshots.cs):
//! Windows draws no live picture of a minimized window. The window in front is pictured a moment after it comes to
//! the front and every few seconds while it stays there (one small capture, off the UI thread), and the dock takes
//! one just before it minimizes a window. Only while the dock's previews are on.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;

use crate::gfx::Icon;
use crate::ui;
use crate::win::{GetWindowRect, IsIconic, IsWindowVisible};

const MAX_W: i32 = 400;
const MAX_H: i32 = 260;

/// A picture: its size, BGRA pixels, and a number that changes with every new one.
struct Shot { w: u32, h: u32, bits: Arc<Vec<u8>>, gen: u64 }

static SHOTS: Mutex<Option<HashMap<isize, Shot>>> = Mutex::new(None);
static GEN: AtomicU64 = AtomicU64::new(1);
/// Pictures being taken now. A window that doesn't answer keeps its thread for as long as it hangs.
static BUSY: AtomicU32 = AtomicU32::new(0);
static BUSY_SINCE: AtomicU64 = AtomicU64::new(0);

/// Take a picture on a thread of its own, unless too many are still waiting on windows that don't answer.
fn capture_in_background(h: isize) -> Option<std::sync::mpsc::Receiver<()>> {
    if BUSY.fetch_add(1, Ordering::SeqCst) >= 3 { BUSY.fetch_sub(1, Ordering::SeqCst); return None; }
    BUSY_SINCE.store(now_s(), Ordering::SeqCst);
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    let spawned = std::thread::Builder::new().name("BarDock preview".into()).spawn(move || {
        if let Some(s) = capture(HWND(h as _)) { store(h, s); }
        BUSY.fetch_sub(1, Ordering::SeqCst);
        let _ = tx.send(());
    });
    if spawned.is_err() { BUSY.fetch_sub(1, Ordering::SeqCst); return None; }
    Some(rx)
}

thread_local! {
    static ICONS: RefCell<HashMap<isize, (u64, Rc<Icon>)>> = RefCell::new(HashMap::new());
    static LAST_FRONT: Cell<isize> = const { Cell::new(0) };
    static SOON: Cell<usize> = const { Cell::new(0) };
    static STARTED: Cell<bool> = const { Cell::new(false) };
}

#[link(name = "user32")]
extern "system" { fn PrintWindow(hwnd: HWND, hdc: HDC, flags: u32) -> BOOL; }
const PW_RENDERFULLCONTENT: u32 = 2;

fn wanted() -> bool { let s = ui::settings(); s.show_dock && s.dock_previews }

fn now_s() -> u64 { SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0) }

pub(super) fn start() {
    if STARTED.with(|s| s.replace(true)) { return; }
    crate::hub::on_change(|| ui::later(changed));
    every();
}

fn every() {
    capture_front();
    ui::after(8000, every);
}

/// The last picture of a window, if one was taken.
pub(super) fn get(hwnd: HWND) -> Option<Rc<Icon>> {
    let key = hwnd.0 as isize;
    let (gen, w, h, bits) = {
        let g = SHOTS.lock().unwrap();
        let s = g.as_ref()?.get(&key)?;
        (s.gen, s.w, s.h, s.bits.clone())
    };
    if let Some(i) = ICONS.with(|c| c.borrow().get(&key).filter(|x| x.0 == gen).map(|x| x.1.clone())) { return Some(i); }
    let icon = Rc::new(ui::gfx().icon_from_bgra(w, h, &bits)?);
    ICONS.with(|c| c.borrow_mut().insert(key, (gen, icon.clone())));
    Some(icon)
}

fn changed() {
    if !wanted() {
        if let Some(m) = SHOTS.lock().unwrap().as_mut() { m.clear(); }
        ICONS.with(|c| c.borrow_mut().clear());
        return;
    }
    let front = crate::hub::foreground().map(|f| f.hwnd.0 as isize).unwrap_or(0);
    if front != LAST_FRONT.with(|l| l.replace(front)) {
        ui::cancel_after(SOON.with(|s| s.get()));
        // After it has drawn itself.
        SOON.with(|s| s.set(ui::after(700, capture_front)));
    }
    let live: std::collections::HashSet<isize> = crate::hub::with_windows(|ws| ws.iter().map(|w| w.hwnd.0 as isize).collect());
    if let Some(m) = SHOTS.lock().unwrap().as_mut() { m.retain(|k, _| live.contains(k)); }
    ICONS.with(|c| c.borrow_mut().retain(|k, _| live.contains(k)));
}

fn capture_front() {
    if !wanted() { return; }
    let Some(f) = crate::hub::foreground() else { return };
    if f.minimized { return; }
    // One at a time; a window that doesn't answer holds it up for at most 10 seconds (and three at most wait).
    if BUSY.load(Ordering::SeqCst) > 0 && now_s().saturating_sub(BUSY_SINCE.load(Ordering::SeqCst)) < 10 { return; }
    capture_in_background(f.hwnd.0 as isize);
}

/// Picture a window now, on this thread (the dock, just before it minimizes one).
/// Waits a fifth of a second at most: an app that doesn't answer would otherwise freeze the dock with it.
pub(super) fn capture_now(hwnd: HWND) {
    if !wanted() { return; }
    if let Some(done) = capture_in_background(hwnd.0 as isize) { let _ = done.recv_timeout(std::time::Duration::from_millis(200)); }
}

fn store(h: isize, (w, hgt, bits): (u32, u32, Vec<u8>)) {
    let gen = GEN.fetch_add(1, Ordering::SeqCst);
    SHOTS.lock().unwrap().get_or_insert_with(HashMap::new).insert(h, Shot { w, h: hgt, bits: Arc::new(bits), gen });
}

fn capture(hwnd: HWND) -> Option<(u32, u32, Vec<u8>)> {
    // SAFETY: each DwmGetWindowAttribute gets a local of the attribute's type and its size. `bits` is the
    // CreateDIBSection buffer of a tw x th 32-bit top-down bitmap, so exactly tw*th*4 bytes, read only while
    // `small` is alive; every DC and bitmap made here is selected out and deleted once.
    unsafe {
        if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() { return None; }
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, &mut cloaked as *mut _ as _, 4);
        if cloaked != 0 { return None; }
        let mut wr = RECT::default();
        GetWindowRect(hwnd, &mut wr).ok()?;
        let mut fr = wr;
        let _ = DwmGetWindowAttribute(hwnd, DWMWA_EXTENDED_FRAME_BOUNDS, &mut fr as *mut _ as _, std::mem::size_of::<RECT>() as u32);
        let (w, h) = (wr.right - wr.left, wr.bottom - wr.top);
        if !(16..=16000).contains(&w) || !(16..=16000).contains(&h) { return None; }
        // The visible frame inside the window's rectangle (which has invisible borders for resizing).
        let fx = (fr.left - wr.left).clamp(0, w - 1);
        let fy = (fr.top - wr.top).clamp(0, h - 1);
        let fw = (fr.right - fr.left).clamp(1, w - fx);
        let fh = (fr.bottom - fr.top).clamp(1, h - fy);
        let k = 1f64.min((MAX_W as f64 / fw as f64).min(MAX_H as f64 / fh as f64));
        let (tw, th) = (((fw as f64 * k).round() as i32).max(1), ((fh as f64 * k).round() as i32).max(1));

        let screen = GetDC(None);
        let dc = CreateCompatibleDC(screen);
        let bmp = CreateCompatibleBitmap(screen, w, h);
        let small_dc = CreateCompatibleDC(screen);
        ReleaseDC(None, screen);
        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: tw, biHeight: -th, biPlanes: 1, biBitCount: 32,
                biCompression: BI_RGB.0, ..Default::default()
            },
            ..Default::default()
        };
        let small = CreateDIBSection(small_dc, &bi, DIB_RGB_COLORS, &mut bits, None, 0).ok();
        let mut out = None;
        if !dc.is_invalid() && !bmp.is_invalid() && !small_dc.is_invalid() {
            if let Some(small) = small {
                let old = SelectObject(dc, bmp);
                let ok = PrintWindow(hwnd, dc, PW_RENDERFULLCONTENT).as_bool();
                if ok {
                    let old2 = SelectObject(small_dc, small);
                    SetStretchBltMode(small_dc, HALFTONE);
                    let _ = SetBrushOrgEx(small_dc, 0, 0, None);
                    let _ = StretchBlt(small_dc, 0, 0, tw, th, dc, fx, fy, fw, fh, SRCCOPY);
                    let _ = GdiFlush();
                    let n = (tw * th * 4) as usize;
                    let mut v = std::slice::from_raw_parts(bits as *const u8, n).to_vec();
                    // Opaque.
                    for px in v.chunks_exact_mut(4) { px[3] = 255; }
                    out = Some((tw as u32, th as u32, v));
                    SelectObject(small_dc, old2);
                }
                SelectObject(dc, old);
                let _ = DeleteObject(small);
            }
        }
        if !small_dc.is_invalid() { let _ = DeleteDC(small_dc); }
        if !dc.is_invalid() { let _ = DeleteDC(dc); }
        if !bmp.is_invalid() { let _ = DeleteObject(bmp); }
        out
    }
}
