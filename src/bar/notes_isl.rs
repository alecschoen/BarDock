//! New notifications out of the clock island: the island grows into the newest one; with several, it shows a
//! count and the others peek out underneath, and a click lists them all. Back to the clock the time Settings
//! gives after the last one came (longer while the pointer is on it); what wasn't opened waits under the bell.
//! The volume, while it shows, comes first. The island itself is drawn by `top.rs`.

use std::cell::RefCell;

use super::notes;

#[derive(Default)]
struct St { ids: Vec<u32>, list: bool, held: bool, timer: usize, due: bool }

thread_local! { static I: RefCell<St> = RefCell::new(St::default()); }

fn seconds() -> u64 { crate::ui::settings().notification_seconds.clamp(2, 120) as u64 }

/// These came in (newest first).
pub fn arrived(ids: &[u32]) {
    let fresh: Vec<u32> = I.with(|s| {
        let mut s = s.borrow_mut();
        let fresh: Vec<u32> = ids.iter().copied().filter(|id| !s.ids.contains(id)).collect();
        for id in fresh.iter().rev() { s.ids.insert(0, *id); }
        s.due = false;
        crate::ui::cancel_after(s.timer);
        s.timer = crate::ui::after(seconds() as u32 * 1000, expire);
        fresh
    });
    for id in fresh { notes::set_popping(id, true); }
    super::island_changed();
}

/// What the island shows now, newest first.
pub fn showing() -> Vec<u32> { I.with(|s| s.borrow().ids.clone()) }

pub fn list_open() -> bool { I.with(|s| s.borrow().list) }

pub fn open_list() {
    I.with(|s| s.borrow_mut().list = true);
    super::island_changed();
}

/// The pointer came onto the island or left it.
pub fn set_held(held: bool) {
    let due = I.with(|s| { let mut s = s.borrow_mut(); s.held = held; !held && s.due });
    if due { finish(); }
}

fn expire() {
    let held = I.with(|s| { let mut s = s.borrow_mut(); s.timer = 0; s.due = true; s.held });
    if !held { finish(); }
}

/// Back to the clock; anything still showing waits under the bell.
pub fn finish() {
    let ids = I.with(|s| {
        let mut s = s.borrow_mut();
        crate::ui::cancel_after(s.timer);
        s.timer = 0;
        s.list = false;
        s.due = false;
        std::mem::take(&mut s.ids)
    });
    let any = !ids.is_empty();
    for id in ids { notes::set_popping(id, false); }
    if any { super::island_changed(); }
}

/// Open one (its app); it leaves the island when the list changes (`sync`).
pub fn open(id: u32) { notes::open(id); }

/// Clear everything the island shows.
pub fn clear() { notes::remove(&showing()); }

/// The list changed: what was cleared elsewhere leaves the island.
pub fn sync() {
    let (changed, empty) = I.with(|s| {
        let mut s = s.borrow_mut();
        let before = s.ids.len();
        s.ids.retain(|id| notes::get(*id).is_some());
        (s.ids.len() != before, s.ids.is_empty())
    });
    if changed { if empty { finish(); } super::island_changed(); }
}
