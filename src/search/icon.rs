//! Icons for the search results, found on a thread of their own (IconCache.GetAsync): the box never waits while
//! Windows looks for one. Store apps' plain logos come from icons.rs on the UI thread, a moment after the list
//! is drawn.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::mpsc::{channel, Sender};
use std::sync::Mutex;

use windows::Win32::System::Com::*;

use crate::gfx::Icon;
use crate::win::CoInitializeEx;

static WORKER: Mutex<Option<Sender<(String, String, i32)>>> = Mutex::new(None);

thread_local! {
    /// Icons already looked up, by key (files share one per type).
    static MEMO: RefCell<HashMap<String, Option<Rc<Icon>>>> = RefCell::new(HashMap::new());
    static PENDING: RefCell<HashSet<String>> = RefCell::new(HashSet::new());
    static WAITERS: RefCell<Vec<Rc<dyn Fn()>>> = const { RefCell::new(Vec::new()) };
}

/// Split an item's icon key into the memo's key and the path to load ("ext.docx|C:\…\a.docx").
pub fn split(icon_key: &str) -> (String, String) {
    match icon_key.find('|') { Some(i) => (icon_key[..i].to_string(), icon_key[i + 1..].to_string()), None => (icon_key.to_string(), icon_key.to_string()) }
}

/// The icon if it's known: Some(Some) found, Some(None) has none, None not yet (it's being looked for, and
/// `changed` runs when it arrives).
pub fn get(icon_key: &str, px: i32, changed: impl Fn() + 'static) -> Option<Option<Rc<Icon>>> {
    let (key, path) = split(icon_key);
    if let Some(v) = MEMO.with(|m| m.borrow().get(&key).cloned()) { return Some(v); }
    let fresh = PENDING.with(|p| p.borrow_mut().insert(key.clone()));
    WAITERS.with(|w| { let mut w = w.borrow_mut(); w.clear(); w.push(Rc::new(changed)); });
    if !fresh { return None; }
    let packaged = super::sources::starts_ci(&path, "shell:AppsFolder\\") && path.contains('!');
    if packaged {
        crate::ui::later(move || {
            let g = crate::ui::gfx();
            let icon = crate::icons::get(&g, &path, px).map(Rc::new);
            arrived(key, icon);
        });
        return None;
    }
    super::wake::init();
    super::wake::set_icon_sink(Box::new(|key, px| {
        let icon = px.and_then(|(w, h, bits)| crate::ui::gfx().icon_from_bgra(w, h, &bits)).map(Rc::new);
        arrived(key, icon);
    }));
    let mut w = WORKER.lock().unwrap();
    if w.is_none() {
        let (tx, rx) = channel::<(String, String, i32)>();
        std::thread::Builder::new().name("BarDock icons".into()).spawn(move || {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            while let Ok((key, path, px)) = rx.recv() {
                let t = std::time::Instant::now();
                let bits = crate::icons::shell_pixels(&path, px);
                let ms = t.elapsed().as_millis();
                if ms > 500 { crate::log(&format!("icon for a {} took {ms} ms", super::sources::ext(&path))); }
                super::wake::icon(key, bits);
            }
        }).ok();
        *w = Some(tx);
    }
    if let Some(tx) = w.as_ref() { let _ = tx.send((key, path, px)); }
    None
}

fn arrived(key: String, icon: Option<Rc<Icon>>) {
    PENDING.with(|p| p.borrow_mut().remove(&key));
    MEMO.with(|m| m.borrow_mut().insert(key, icon));
    // Copied out first: a waiter may redraw at once, and the redraw asks for icons again.
    let waiters: Vec<Rc<dyn Fn()>> = WAITERS.with(|w| w.borrow().clone());
    for f in waiters { f() }
}

