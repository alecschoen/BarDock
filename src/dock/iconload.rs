//! Icons for files, loaded on a thread of their own (IconCache.GetAsync), so the dock never stops while Windows
//! looks for one: at once when it's been loaded before, else a moment later.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::mpsc::{channel, Sender};
use std::sync::Mutex;

use windows::Win32::Foundation::*;

use crate::gfx::Icon;
use crate::ui;
use crate::win::{CoInitializeEx, PostMessageW};

type Pixels = Option<(u32, u32, Vec<u8>)>;

static QUEUE: Mutex<Option<Sender<(String, i32)>>> = Mutex::new(None);
static READY: Mutex<Vec<(String, i32, Pixels)>> = Mutex::new(Vec::new());
/// The dock window told when an icon is ready: the one that asked last. (Not the one that asked first: a new icon
/// size rebuilds the docks, and an icon still loading for a dock that's gone must still reach the new one.)
static TELL: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

thread_local! {
    static WAITING: RefCell<HashMap<(String, i32), Vec<Box<dyn FnOnce()>>>> = RefCell::new(HashMap::new());
}

/// A file's icon now if it's been loaded before; else None, and `ready` runs once it has been (`hwnd`: a dock's
/// window, which hears when it's there).
pub(super) fn icon(hwnd: HWND, path: &str, px: i32, ready: impl FnOnce() + 'static) -> Option<Rc<Icon>> {
    if crate::icons::is_cached(path, px) { return crate::icons::cached(&ui::gfx(), path, px); }
    TELL.store(hwnd.0 as isize, std::sync::atomic::Ordering::Relaxed);
    let key = (path.to_lowercase(), px);
    let first = WAITING.with(|w| {
        let mut w = w.borrow_mut();
        let list = w.entry(key).or_default();
        list.push(Box::new(ready));
        list.len() == 1
    });
    if first {
        let mut q = QUEUE.lock().unwrap();
        let tx = q.get_or_insert_with(|| {
            let (tx, rx) = channel::<(String, i32)>();
            std::thread::spawn(move || {
                let _ = CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
                for (path, px) in rx {
                    let pixels = crate::icons::shell_pixels(&path, px);
                    READY.lock().unwrap().push((path, px, pixels));
                    let hwnd = TELL.load(std::sync::atomic::Ordering::Relaxed);
                    let _ = PostMessageW(HWND(hwnd as _), super::WM_DONE, WPARAM(0), LPARAM(0));
                }
            });
            tx
        });
        let _ = tx.send((path.to_string(), px));
    }
    None
}

/// Icons the thread has loaded: into the cache, and tell whoever waits for them.
pub(super) fn deliver() {
    let done: Vec<_> = std::mem::take(&mut *READY.lock().unwrap());
    if done.is_empty() { return; }
    let g = ui::gfx();
    for (path, px, pixels) in done {
        crate::icons::put(&g, &path, px, pixels);
        let waiting = WAITING.with(|w| w.borrow_mut().remove(&(path.to_lowercase(), px))).unwrap_or_default();
        for f in waiting { f(); }
    }
}
