//! Getting back to the UI thread: worker threads (HTTP, a printer's connection) `post` closures that run on the
//! thread the bar lives on, from its message loop.

use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::Mutex;

use windows::core::w;
use windows::Win32::Foundation::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;
use crate::win::PostMessageW;

type Job = Box<dyn FnOnce() + Send>;
static QUEUE: Mutex<Vec<Job>> = Mutex::new(Vec::new());
static HWND_: AtomicIsize = AtomicIsize::new(0);
const WM_RUN: u32 = WM_APP + 0x31;

/// Make the window posted closures arrive at (once, on the UI thread, before any `post`).
pub fn init() {
    if HWND_.load(Ordering::SeqCst) != 0 { return; }
    // SAFETY: the class struct outlives RegisterClassExW, the w! names are static, and proc_ has the WNDPROC signature.
    unsafe {
        let hinst = GetModuleHandleW(None).unwrap();
        RegisterClassExW(&WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32, lpfnWndProc: Some(proc_), hInstance: hinst.into(),
            lpszClassName: w!("BarDockRsPost"), ..Default::default()
        });
        let h = CreateWindowExW(Default::default(), w!("BarDockRsPost"), w!(""), WINDOW_STYLE(0), 0, 0, 0, 0, HWND_MESSAGE, None, hinst, None).unwrap_or_default();
        HWND_.store(h.0 as isize, Ordering::SeqCst);
    }
}

/// Run `f` on the UI thread, soon. Callable from any thread.
pub fn post(f: impl FnOnce() + Send + 'static) {
    QUEUE.lock().unwrap().push(Box::new(f));
    let h = HWND_.load(Ordering::SeqCst);
    let _ = PostMessageW(HWND(h as _), WM_RUN, WPARAM(0), LPARAM(0));
}

unsafe extern "system" fn proc_(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_RUN {
        let jobs: Vec<Job> = std::mem::take(&mut *QUEUE.lock().unwrap());
        for j in jobs { j(); }
        return LRESULT(0);
    }
    // SAFETY: the arguments are the ones Windows passed to this window procedure, handed on unchanged.
    unsafe { DefWindowProcW(h, msg, wp, lp) }
}
