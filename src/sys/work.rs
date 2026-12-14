//! Blocking work off the UI thread, with its result handed back to the UI thread (Task.Run + Dispatcher.BeginInvoke).
//!
//! ```ignore
//! sys::work::run(|| sys::ctl::radios(), |(wifi, bt)| { /* on the UI thread */ });
//! ```
//! `init()` must have run on the UI thread first (cc::toggle and sys's watchers do it). A worker thread is started
//! per call (they're rare: a click, a card opening); nothing runs at rest.
#![allow(dead_code)]

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicIsize, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex, OnceLock};

use windows::core::w;
use windows::Win32::Foundation::*;
use windows::Win32::System::Com::{CoUninitialize, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, COINIT_MULTITHREADED};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;
use crate::win::{CoInitializeEx, PostMessageW};

const WM_DONE: u32 = WM_APP + 0x3C1;

static HWND_: AtomicIsize = AtomicIsize::new(0);
static NEXT: AtomicUsize = AtomicUsize::new(1);
/// Results waiting for the UI thread: (job id, the boxed result).
static DONE: Mutex<Vec<(usize, Box<dyn std::any::Any + Send>)>> = Mutex::new(Vec::new());

type Then = Box<dyn FnOnce(Box<dyn std::any::Any + Send>)>;

thread_local! {
    static THEN: RefCell<HashMap<usize, Then>> = RefCell::new(HashMap::new());
}

/// Make the window results come back through (once, on the UI thread).
pub fn init() {
    if HWND_.load(Ordering::Relaxed) != 0 { return; }
    // SAFETY: `wc` outlives RegisterClassW, the w! names are static, and proc_ has the WNDPROC signature.
    unsafe {
        let inst: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
        let wc = WNDCLASSW { lpfnWndProc: Some(proc_), hInstance: inst, lpszClassName: w!("BarDockRsWork"), ..Default::default() };
        RegisterClassW(&wc);
        if let Ok(h) = CreateWindowExW(WINDOW_EX_STYLE(0), w!("BarDockRsWork"), w!(""), WINDOW_STYLE(0), 0, 0, 0, 0, HWND_MESSAGE, None, inst, None) {
            HWND_.store(h.0 as isize, Ordering::Relaxed);
        }
    }
}

/// The message-only window's handle, for code that wants to post to the UI thread itself.
pub fn hwnd() -> HWND { HWND(HWND_.load(Ordering::Relaxed) as *mut _) }

/// Run `work` on a new thread (COM set up, multithreaded), then `then(result)` on the UI thread.
pub fn run<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static, then: impl FnOnce(T) + 'static) {
    init();
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    THEN.with(|t| t.borrow_mut().insert(id, Box::new(move |b: Box<dyn std::any::Any + Send>| {
        if let Ok(v) = b.downcast::<T>() { then(*v); }
    })));
    let spawned = std::thread::Builder::new().name("bardock-work".into()).spawn(move || {
        let com = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
        let v = work();
        // SAFETY: balances this thread's own successful CoInitializeEx, after `work` has finished with COM.
        if com { unsafe { CoUninitialize(); } }
        post(id, Box::new(v));
    });
    if spawned.is_err() { THEN.with(|t| t.borrow_mut().remove(&id)); crate::log("work: couldn't start a thread"); }
}

type Job = Box<dyn FnOnce() + Send>;

/// A thread of its own that does its jobs one at a time, in order, and stays: for work that keeps COM objects
/// between jobs (Explorer's windows) or that mustn't pile up threads when Windows is slow (a folder on a sleeping
/// disk). `sta` gives it a single-threaded apartment, as the shell's objects want.
pub struct Lane { name: &'static str, sta: bool, tx: OnceLock<Option<Mutex<mpsc::Sender<Job>>>> }

impl Lane {
    pub const fn new(name: &'static str, sta: bool) -> Lane { Lane { name, sta, tx: OnceLock::new() } }

    fn send(&self, job: Job) -> bool {
        let tx = self.tx.get_or_init(|| {
            let (tx, rx) = mpsc::channel::<Job>();
            let sta = self.sta;
            std::thread::Builder::new().name(self.name.into()).spawn(move || {
                let _ = CoInitializeEx(None, if sta { COINIT_APARTMENTTHREADED } else { COINIT_MULTITHREADED });
                for job in rx { job(); }
            }).ok().map(|_| Mutex::new(tx))
        });
        match tx { Some(tx) => tx.lock().unwrap_or_else(|e| e.into_inner()).send(job).is_ok(), None => false }
    }
}

/// Run `work` on `lane`'s thread, then `then(result)` on the UI thread.
pub fn run_on<T: Send + 'static>(lane: &'static Lane, work: impl FnOnce() -> T + Send + 'static, then: impl FnOnce(T) + 'static) {
    init();
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    THEN.with(|t| t.borrow_mut().insert(id, Box::new(move |b: Box<dyn std::any::Any + Send>| {
        if let Ok(v) = b.downcast::<T>() { then(*v); }
    })));
    if !lane.send(Box::new(move || post(id, Box::new(work())))) {
        THEN.with(|t| t.borrow_mut().remove(&id));
        crate::log(&format!("work: couldn't start {}", lane.name));
    }
}

/// Run `work` on a new thread and wait up to `wait_ms` for it: its result when it was that quick (the usual case:
/// a folder read, a disk asked), or None and `then(result)` on the UI thread once it's done (a sleeping disk, a
/// network folder that doesn't answer), so the UI thread waits a moment at most.
pub fn run_brief<T: Send + 'static>(wait_ms: u64, work: impl FnOnce() -> T + Send + 'static, then: impl FnOnce(T) + 'static) -> Option<T> {
    init();
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    THEN.with(|t| t.borrow_mut().insert(id, Box::new(move |b: Box<dyn std::any::Any + Send>| {
        if let Ok(v) = b.downcast::<T>() { then(*v); }
    })));
    // The result, and whether the UI thread stopped waiting (then the result goes to `then`), under one lock.
    let slot = Arc::new((Mutex::new((None::<T>, false)), Condvar::new()));
    let slot2 = slot.clone();
    let spawned = std::thread::Builder::new().name("bardock-brief".into()).spawn(move || {
        let com = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
        let v = work();
        // SAFETY: balances this thread's own successful CoInitializeEx, after `work` has finished with COM.
        if com { unsafe { CoUninitialize(); } }
        let (m, cv) = &*slot2;
        let mut g = m.lock().unwrap_or_else(|e| e.into_inner());
        if g.1 { drop(g); post(id, Box::new(v)); } else { g.0 = Some(v); cv.notify_one(); }
    });
    if spawned.is_err() { THEN.with(|t| t.borrow_mut().remove(&id)); crate::log("work: couldn't start a thread"); return None; }
    let (m, cv) = &*slot;
    let g = m.lock().unwrap_or_else(|e| e.into_inner());
    let (mut g, _) = cv.wait_timeout_while(g, std::time::Duration::from_millis(wait_ms), |g| g.0.is_none()).unwrap_or_else(|e| e.into_inner());
    match g.0.take() {
        Some(v) => { drop(g); THEN.with(|t| t.borrow_mut().remove(&id)); Some(v) }
        None => { g.1 = true; None }
    }
}

/// Run `f` on a new thread with COM as the shell wants it (a single-threaded apartment): for starting programs and
/// opening things, which Windows can take seconds over (an antivirus scan, Settings starting cold) while the UI
/// thread carries on.
pub fn on_shell_thread(f: impl FnOnce() + Send + 'static) {
    let spawned = std::thread::Builder::new().name("BarDock shell".into()).spawn(move || {
        let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE).is_ok();
        f();
        // SAFETY: balances this thread's own successful CoInitializeEx, after `f` has finished with COM.
        if com { unsafe { CoUninitialize(); } }
    });
    if let Err(e) = spawned { crate::log(&format!("work: couldn't start a thread: {e}")); }
}

/// Run `f` on the UI thread soon (from any thread): for watchers' callbacks.
pub fn to_ui(f: impl FnOnce() + Send + 'static) {
    let b: Box<dyn FnOnce() + Send> = Box::new(f);
    post(0, Box::new(b));
}

fn post(id: usize, v: Box<dyn std::any::Any + Send>) {
    DONE.lock().unwrap_or_else(|e| e.into_inner()).push((id, v));
    let _ = PostMessageW(hwnd(), WM_DONE, WPARAM(0), LPARAM(0));
}

unsafe extern "system" fn proc_(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_DONE {
        let ready: Vec<_> = std::mem::take(&mut *DONE.lock().unwrap_or_else(|e| e.into_inner()));
        for (id, v) in ready {
            if id == 0 {
                if let Ok(f) = v.downcast::<Box<dyn FnOnce() + Send>>() { crate::ui::later(*f); }
                continue;
            }
            if let Some(f) = THEN.with(|t| t.borrow_mut().remove(&id)) { crate::ui::later(move || f(v)); }
        }
        return LRESULT(0);
    }
    // SAFETY: the arguments are the ones Windows passed to this window procedure, handed on unchanged.
    unsafe { DefWindowProcW(h, msg, wp, lp) }
}
