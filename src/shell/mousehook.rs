//! Mouse clicks anywhere on screen (MouseHook.cs), but only while something is listening (the Downloads fan or a
//! menu is open), so it can close when you click somewhere else. The hook only notes the click and hands it to
//! the UI later, so it never slows the mouse down.
//!
//! ```ignore
//! let sub = shell::mousehook::listen(|pt| if !inside(pt) { close() });   // dropping `sub` stops listening
//! ```

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use windows::Win32::Foundation::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;
use crate::win::UnhookWindowsHookEx;

type Listener = Rc<dyn Fn(POINT)>;

thread_local! {
    static LISTENERS: RefCell<Vec<(usize, Listener)>> = const { RefCell::new(Vec::new()) };
    static HOOK: Cell<Option<HHOOK>> = const { Cell::new(None) };
    static NEXT: Cell<usize> = const { Cell::new(1) };
}

/// Listening for clicks; stops when dropped.
pub struct Subscription(usize);

/// Call `on_down` with the screen position (pixels) of every button press until the subscription is dropped.
#[must_use]
pub fn listen(on_down: impl Fn(POINT) + 'static) -> Subscription {
    let id = NEXT.with(|n| { let v = n.get(); n.set(v + 1); v });
    LISTENERS.with(|l| l.borrow_mut().push((id, Rc::new(on_down))));
    if HOOK.with(|h| h.get()).is_none() {
        // SAFETY: `proc` has the signature a low-level mouse hook needs and lives for the whole program; the module
        // handle is our own exe's. The hook is installed on this thread and removed on it when the last listener goes.
        match unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(proc), GetModuleHandleW(None).unwrap_or_default(), 0) } {
            Ok(h) => HOOK.with(|x| x.set(Some(h))),
            Err(e) => crate::log(&format!("mouse hook failed: {e}")),
        }
    }
    Subscription(id)
}

impl Drop for Subscription {
    fn drop(&mut self) {
        let empty = LISTENERS.with(|l| { let mut l = l.borrow_mut(); l.retain(|(i, _)| *i != self.0); l.is_empty() });
        if empty {
            if let Some(h) = HOOK.with(|x| x.take()) { let _ = UnhookWindowsHookEx(h); }
        }
    }
}

unsafe extern "system" fn proc(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code >= 0 {
        let msg = wp.0 as u32;
        if matches!(msg, WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN) {
            // SAFETY: for WH_MOUSE_LL with code >= 0, lParam points at an MSLLHOOKSTRUCT Windows keeps alive for this call.
            let pt = unsafe { (*(lp.0 as *const MSLLHOOKSTRUCT)).pt };
            let copy: Vec<Listener> = LISTENERS.with(|l| l.borrow().iter().map(|(_, f)| f.clone()).collect());
            super::later(move || for l in &copy { l(pt) });
        }
    }
    // SAFETY: passes on exactly the code, wParam and lParam Windows gave this hook, unchanged.
    unsafe { CallNextHookEx(HOOK.with(|h| h.get()).unwrap_or_default(), code, wp, lp) }
}
