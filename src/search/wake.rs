//! Bringing what the background threads found (apps, files, icons) back to the UI thread: they post to a
//! message-only window, which hands it on from the message loop.

use std::cell::RefCell;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::Mutex;

use windows::core::w;
use windows::Win32::Foundation::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;

use super::sources::Item;
use crate::win::PostMessageW;

pub enum Msg {
    Apps,
    Files(u32, Vec<Item>),
    /// An icon's pixels (BGRA, straight alpha) for a key, or None if it has none.
    Icon(String, Option<(u32, u32, Vec<u8>)>),
}

static HWND_: AtomicIsize = AtomicIsize::new(0);
static INBOX: Mutex<Vec<Msg>> = Mutex::new(Vec::new());
const WM_WAKE: u32 = WM_APP + 0x5E;

thread_local! {
    static APPS_DONE: RefCell<Vec<Box<dyn FnOnce()>>> = const { RefCell::new(Vec::new()) };
    static FILES: RefCell<Option<Box<dyn FnMut(u32, Vec<Item>)>>> = const { RefCell::new(None) };
    static ICONS: RefCell<Option<Box<dyn FnMut(String, Option<(u32, u32, Vec<u8>)>)>>> = const { RefCell::new(None) };
}

/// Make the window (on the UI thread, before any thread posts).
pub fn init() {
    if HWND_.load(Ordering::Relaxed) != 0 { return; }
    // SAFETY: the class names `proc_`, which has the WNDPROC signature, and a static class name; the message-only
    // window is ours.
    unsafe {
        let Ok(hinst) = GetModuleHandleW(None) else { return };
        RegisterClassExW(&WNDCLASSEXW { cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32, lpfnWndProc: Some(proc_), hInstance: hinst.into(), lpszClassName: w!("BarDockRsSearchWake"), ..Default::default() });
        if let Ok(h) = CreateWindowExW(WINDOW_EX_STYLE(0), w!("BarDockRsSearchWake"), w!(""), WINDOW_STYLE(0), 0, 0, 0, 0, HWND_MESSAGE, None, hinst, None) {
            HWND_.store(h.0 as isize, Ordering::Relaxed);
        }
    }
}

fn post(m: Msg) {
    INBOX.lock().unwrap().push(m);
    let h = HWND_.load(Ordering::Relaxed);
    if h != 0 { let _ = PostMessageW(HWND(h as _), WM_WAKE, WPARAM(0), LPARAM(0)); }
}

/// Run `f` (UI thread) once the app list has been read.
pub fn on_apps(f: impl FnOnce() + 'static) { APPS_DONE.with(|a| a.borrow_mut().push(Box::new(f))); }
pub fn apps_ready() { post(Msg::Apps) }
pub fn files(gen: u32, items: Vec<Item>) { post(Msg::Files(gen, items)) }
pub fn icon(key: String, px: Option<(u32, u32, Vec<u8>)>) { post(Msg::Icon(key, px)) }

/// Where file results go (the open search box).
pub fn set_files_sink(f: Option<Box<dyn FnMut(u32, Vec<Item>)>>) { FILES.with(|x| *x.borrow_mut() = f); }
pub fn set_icon_sink(f: Box<dyn FnMut(String, Option<(u32, u32, Vec<u8>)>)>) { ICONS.with(|x| *x.borrow_mut() = Some(f)); }

unsafe extern "system" fn proc_(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // SAFETY: passes on exactly the message Windows sent this window.
    if msg != WM_WAKE { return unsafe { DefWindowProcW(h, msg, wp, lp) }; }
    let msgs: Vec<Msg> = std::mem::take(&mut *INBOX.lock().unwrap());
    for m in msgs {
        match m {
            Msg::Apps => { let v: Vec<_> = APPS_DONE.with(|a| std::mem::take(&mut *a.borrow_mut())); for f in v { crate::ui::later(f); } }
            Msg::Files(gen, items) => {
                let sink = FILES.with(|x| x.borrow_mut().take());
                if let Some(mut f) = sink {
                    f(gen, items);
                    FILES.with(|x| { let mut x = x.borrow_mut(); if x.is_none() { *x = Some(f); } });
                }
            }
            Msg::Icon(key, px) => {
                let sink = ICONS.with(|x| x.borrow_mut().take());
                if let Some(mut f) = sink {
                    f(key, px);
                    ICONS.with(|x| { let mut x = x.borrow_mut(); if x.is_none() { *x = Some(f); } });
                }
            }
        }
    }
    LRESULT(0)
}
