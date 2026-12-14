//! AppBar.cs: reserves the bar's strip at the top of its screen, and hears from Windows when an app goes full
//! screen there.

use windows::Win32::Foundation::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::{MsgWaitForMultipleObjectsEx, PeekMessageW, MSG, MSG_WAIT_FOR_MULTIPLE_OBJECTS_EX_FLAGS, PM_NOREMOVE, PM_QS_SENDMESSAGE, QS_SENDMESSAGE};
use crate::win::{RegisterWindowMessageW, SHAppBarMessage};
use windows::core::h;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

pub struct AppBar {
    hwnd: HWND,
    pub callback: u32,
    registered: bool,
    /// The strip still to ask for (only the latest counts), and when the last ask was done.
    pending: Arc<Mutex<Option<(RECT, i32)>>>,
    done_at: Arc<Mutex<Instant>>,
    asking: Arc<AtomicBool>,
}

pub const ABN_POSCHANGED: usize = 1;
pub const ABN_FULLSCREENAPP: usize = 2;

impl AppBar {
    pub fn new(hwnd: HWND) -> AppBar {
        let callback = RegisterWindowMessageW(h!("BarDock.AppBarMessage"));
        AppBar { hwnd, callback, registered: false, pending: Arc::default(), done_at: Arc::new(Mutex::new(Instant::now())), asking: Arc::default() }
    }

    /// Ask Windows for the strip. Done on the AppBar thread: Windows passes these on to Explorer and waits for it,
    /// and an Explorer that's busy (waking from sleep, say) would hold up the bar, the dock and every menu.
    pub fn reserve(&mut self, mon: RECT, height_px: i32) {
        let (hwnd, callback, first) = (self.hwnd.0 as isize, self.callback, !self.registered);
        self.registered = true;
        *lock(&self.done_at) = Instant::now();
        // One ask waiting is enough: it takes the latest strip when its turn comes.
        if lock(&self.pending).replace((mon, height_px)).is_some() && !first { return; }
        let (pending, done_at, asking) = (self.pending.clone(), self.done_at.clone(), self.asking.clone());
        later(move || {
            let Some((mon, height_px)) = lock(&pending).take() else { return };
            asking.store(true, Ordering::Relaxed);
            let mut abd = APPBARDATA { cbSize: std::mem::size_of::<APPBARDATA>() as u32, hWnd: HWND(hwnd as _), uCallbackMessage: callback, ..Default::default() };
            if first { SHAppBarMessage(ABM_NEW, &mut abd); }
            abd.uEdge = ABE_TOP;
            abd.rc = RECT { left: mon.left, top: mon.top, right: mon.right, bottom: mon.top + height_px };
            SHAppBarMessage(ABM_QUERYPOS, &mut abd);
            abd.rc.bottom = abd.rc.top + height_px;
            SHAppBarMessage(ABM_SETPOS, &mut abd);
            *lock(&done_at) = Instant::now();
            asking.store(false, Ordering::Relaxed);
        });
    }

    /// How long since the strip was last asked for or the ask finished; zero while Windows is still answering.
    pub fn since_reserve(&self) -> Duration {
        if self.asking.load(Ordering::Relaxed) { Duration::ZERO } else { lock(&self.done_at).elapsed() }
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> { m.lock().unwrap_or_else(|e| e.into_inner()) }

impl Drop for AppBar {
    /// Give the strip back. This waits (two seconds at most) so that quitting doesn't leave it reserved.
    fn drop(&mut self) {
        if !self.registered { return; }
        let hwnd = self.hwnd.0 as isize;
        let (done, wait) = mpsc::channel();
        later(move || {
            let mut abd = APPBARDATA { cbSize: std::mem::size_of::<APPBARDATA>() as u32, hWnd: HWND(hwnd as _), ..Default::default() };
            SHAppBarMessage(ABM_REMOVE, &mut abd);
            let _ = done.send(());
        });
        // Explorer tells the bars (whose windows are this thread's) while it moves things up, and waits for them to
        // answer: so their calls are answered while waiting, as a call made here would have.
        let end = Instant::now() + Duration::from_secs(2);
        loop {
            if wait.try_recv().is_ok() { break; }
            let left = end.saturating_duration_since(Instant::now()).as_millis() as u32;
            if left == 0 { crate::log("appbar: Explorer didn't answer in 2 s on giving the strip back"); break; }
            // SAFETY: no handles are passed; the MSG is a local that outlives the call, and PM_NOREMOVE |
            // PM_QS_SENDMESSAGE only runs what other threads sent, taking nothing off the queue.
            unsafe {
                if MsgWaitForMultipleObjectsEx(None, left.min(20), QS_SENDMESSAGE, MSG_WAIT_FOR_MULTIPLE_OBJECTS_EX_FLAGS(0)) == WAIT_OBJECT_0 {
                    let mut m = MSG::default();
                    let _ = PeekMessageW(&mut m, None, 0, 0, PM_NOREMOVE | PM_QS_SENDMESSAGE);
                }
            }
        }
    }
}

type Job = Box<dyn FnOnce() + Send>;

/// Run `job` on the AppBar thread: one thread for every bar's calls, so they reach Explorer in the order made.
fn later(job: impl FnOnce() + Send + 'static) {
    static QUEUE: OnceLock<Option<Mutex<mpsc::Sender<Job>>>> = OnceLock::new();
    let q = QUEUE.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<Job>();
        std::thread::Builder::new().name("BarDock appbar".into()).spawn(move || { for job in rx { job(); } }).ok().map(|_| Mutex::new(tx))
    });
    match q {
        Some(tx) => { let _ = tx.lock().unwrap_or_else(|e| e.into_inner()).send(Box::new(job)); }
        None => job(), // no thread: as before, here
    }
}
