//! AppBar.cs: reserves the bar's strip at the top of its screen, and hears from Windows when an app goes full
//! screen there.

use windows::Win32::Foundation::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::{MsgWaitForMultipleObjectsEx, PeekMessageW, MSG, MSG_WAIT_FOR_MULTIPLE_OBJECTS_EX_FLAGS, PM_NOREMOVE, PM_QS_SENDMESSAGE, QS_SENDMESSAGE};
use crate::win::RegisterWindowMessageW;
use windows::core::h;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

pub struct AppBar {
    hwnd: HWND,
    pub callback: u32,
    st: Arc<Mutex<State>>,
    done_at: Arc<Mutex<Instant>>,
    asking: Arc<AtomicBool>,
}

/// What the AppBar thread works from: the latest strip wanted, whether Explorer has taken the bar on, and whether
/// a job is queued. Explorer can be too busy to answer (while screens come and go, say): then the same ask is made
/// again a little later, with the latest strip, rather than dropped.
#[derive(Default)]
struct State { want: Option<(RECT, i32)>, asked: bool, registered: bool, queued: bool, removed: bool, tries: u32 }

pub const ABN_POSCHANGED: usize = 1;
pub const ABN_FULLSCREENAPP: usize = 2;

/// How long one ask waits for Explorer (on the AppBar thread, so nothing else waits on it).
const ASK_MS: u32 = 5000;
/// The waits before asking again, after Explorer didn't answer; then the bar's own check takes over (on_tick).
const RETRY_MS: [u64; 6] = [500, 1000, 2000, 4000, 8000, 15000];

impl AppBar {
    pub fn new(hwnd: HWND) -> AppBar {
        let callback = RegisterWindowMessageW(h!("BarDock.AppBarMessage"));
        AppBar { hwnd, callback, st: Arc::default(), done_at: Arc::new(Mutex::new(Instant::now())), asking: Arc::default() }
    }

    /// Ask Windows for the strip. Done on the AppBar thread: Explorer can take seconds to answer (waking from sleep,
    /// screens coming and going), and that would hold up the bar, the dock and every menu.
    pub fn reserve(&mut self, mon: RECT, height_px: i32) {
        *lock(&self.done_at) = Instant::now();
        let mut st = lock(&self.st);
        st.want = Some((mon, height_px));
        st.asked = true;
        st.tries = 0;
        // One job queued is enough: it takes the latest strip when its turn comes.
        if st.queued { return; }
        st.queued = true;
        drop(st);
        queue_reserve(self.hwnd.0 as isize, self.callback, self.st.clone(), self.done_at.clone(), self.asking.clone());
    }

    /// How long since the strip was last asked for or the ask finished; zero while Windows is still answering.
    pub fn since_reserve(&self) -> Duration {
        if self.asking.load(Ordering::Relaxed) { Duration::ZERO } else { lock(&self.done_at).elapsed() }
    }
}

fn queue_reserve(hwnd: isize, callback: u32, st: Arc<Mutex<State>>, done_at: Arc<Mutex<Instant>>, asking: Arc<AtomicBool>) {
    later(move || {
        let (want, registered) = {
            let mut s = lock(&st);
            s.queued = false;
            if s.removed { return; }
            (s.want.take(), s.registered)
        };
        let Some((mon, height_px)) = want else { return };
        asking.store(true, Ordering::Relaxed);
        let ok = ask(hwnd, callback, registered, mon, height_px, &st);
        *lock(&done_at) = Instant::now();
        asking.store(false, Ordering::Relaxed);
        if ok { return; }
        // Explorer didn't answer: ask again later, with whatever strip is wanted by then.
        let mut s = lock(&st);
        if s.removed { return; }
        if s.want.is_none() { s.want = Some((mon, height_px)); }
        let Some(&wait) = RETRY_MS.get(s.tries as usize) else {
            crate::log("appbar: Explorer didn't take the strip after several tries; the bar will check again");
            s.tries = 0;
            return;
        };
        s.tries += 1;
        if s.queued { return; }
        s.queued = true;
        drop(s);
        crate::log(&format!("appbar: Explorer didn't answer; asking again in {wait} ms"));
        let (st2, done_at, asking) = (st.clone(), done_at.clone(), asking.clone());
        let spawned = std::thread::Builder::new().name("BarDock appbar retry".into()).spawn(move || {
            std::thread::sleep(Duration::from_millis(wait));
            queue_reserve(hwnd, callback, st2, done_at, asking);
        });
        if spawned.is_err() { lock(&st).queued = false; }
    });
}

/// Register the bar if Explorer hasn't taken it on yet, then ask for the strip: true once Explorer answered all.
fn ask(hwnd: isize, callback: u32, registered: bool, mon: RECT, height_px: i32, st: &Mutex<State>) -> bool {
    use crate::shell::trayhost::{app_bar_request, ABM_NEW, ABM_QUERYPOS, ABM_SETPOS};
    let h = HWND(hwnd as _);
    if !registered {
        let mut rc = RECT::default();
        // An answer of "no" means it already has the bar (an earlier ask it got to late): taken on either way.
        if app_bar_request(ABM_NEW, h, callback, 0, &mut rc, ASK_MS).is_none() { return false; }
        lock(st).registered = true;
    }
    let mut rc = RECT { left: mon.left, top: mon.top, right: mon.right, bottom: mon.top + height_px };
    if app_bar_request(ABM_QUERYPOS, h, callback, ABE_TOP, &mut rc, ASK_MS).is_none() { return false; }
    rc.bottom = rc.top + height_px;
    app_bar_request(ABM_SETPOS, h, callback, ABE_TOP, &mut rc, ASK_MS).is_some()
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> { m.lock().unwrap_or_else(|e| e.into_inner()) }

impl Drop for AppBar {
    /// Give the strip back. This waits (two seconds at most) so that quitting doesn't leave it reserved; if
    /// Explorer didn't answer, it's asked again a few times (screens coming and going keep it busy).
    fn drop(&mut self) {
        let asked = {
            let mut s = lock(&self.st);
            s.removed = true;
            s.want = None;
            s.asked
        };
        if !asked { return; }
        let hwnd = self.hwnd.0 as isize;
        let (done, wait) = mpsc::channel();
        remove(hwnd, 0, Some(done));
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

/// Give the strip back on the AppBar thread; asked again (a few times) when Explorer didn't answer.
fn remove(hwnd: isize, tries: usize, done: Option<mpsc::Sender<()>>) {
    later(move || {
        let mut rc = RECT::default();
        let ok = crate::shell::trayhost::app_bar_request(crate::shell::trayhost::ABM_REMOVE, HWND(hwnd as _), 0, 0, &mut rc, 1500).is_some();
        if let Some(d) = done { let _ = d.send(()); }
        if ok { return; }
        let Some(&wait) = RETRY_MS.get(tries) else { crate::log("appbar: Explorer never took the strip back"); return };
        let _ = std::thread::Builder::new().name("BarDock appbar retry".into()).spawn(move || {
            std::thread::sleep(Duration::from_millis(wait));
            remove(hwnd, tries + 1, None);
        });
    });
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
