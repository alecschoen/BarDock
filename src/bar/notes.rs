//! BarDock's own notifications (optional, off by default): what apps put in Windows' notification centre, read
//! with UserNotificationListener. The bell lists them (`notes_card`), and new ones pop up from BarDock, in the
//! top-right corner (`notes_pop`) or out of the clock island (`top.rs`), while Windows' own banners are turned off.
//!
//! Without package identity the listener's change event isn't there (it throws "element not found"), so a worker
//! thread asks for the list once a second while the feature is on and tells the UI thread what came and went.
//! Removing and clearing go through the same thread.
//!
//! Windows' banners: only once the list has been read (so if Windows won't let BarDock read it, its notifications
//! still show as usual), per app, `ShowBanner = 0` under HKCU\…\Notifications\Settings\<app id> (what its own
//! "Show notification banners" switch writes). What was there is kept in a file first and put back when the
//! feature goes off or BarDock quits; after a crash, the next start puts it back.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use windows::core::{HSTRING, PWSTR};
use windows::Foundation::Size;
use windows::Storage::Streams::DataReader;
use windows::UI::Notifications::Management::{UserNotificationListener, UserNotificationListenerAccessStatus};
use windows::UI::Notifications::{KnownNotificationBindings, NotificationKinds, UserNotification};
use windows::Win32::System::Registry::*;

use super::rt;
use crate::gfx::Icon;
use crate::win::CoInitializeEx;

/// One notification.
#[derive(Clone)]
pub struct Note {
    pub id: u32,
    pub app: String,
    pub aumid: String,
    pub title: String,
    pub body: String,
    /// When it came (seconds since 1970).
    pub at: i64,
}

/// What a listener hears.
#[derive(Clone, Debug)]
pub enum Event {
    /// The list changed (came, went, or the count under the bell).
    Changed,
    /// These just came in (newest first), to pop up.
    Arrived(Vec<u32>),
}

enum Cmd { Remove(Vec<u32>), Clear }

struct State {
    on: bool,
    /// Newest first.
    notes: Vec<Note>,
    icons: HashMap<String, Option<Rc<Icon>>>,
    /// Showing as a popup now (not counted under the bell yet).
    popping: HashSet<u32>,
    listeners: Vec<Rc<dyn Fn(&Event)>>,
    /// Gone from the list on our side, until Windows says so too (so a poll in between doesn't bring them back).
    removed: HashSet<u32>,
    /// The bell bumps when a popup goes away into it.
    bumped_at: Option<Instant>,
    /// Why BarDock can't show notifications (for the bell's list); then Windows' banners are left as they were.
    problem: Option<String>,
}

thread_local! {
    static ST: RefCell<State> = RefCell::new(State {
        on: false, notes: Vec::new(), icons: HashMap::new(), popping: HashSet::new(), listeners: Vec::new(),
        removed: HashSet::new(), bumped_at: None, problem: None,
    });
}

static TX: Mutex<Option<Sender<Cmd>>> = Mutex::new(None);

// ───────────────────────── the UI thread's side ─────────────────────────

/// Start or stop with the setting (at start and whenever the settings change).
pub fn apply() {
    let want = crate::ui::settings().notifications;
    let on = ST.with(|s| s.borrow().on);
    if want == on {
        if !want { banners::restore(); }
        return;
    }
    ST.with(|s| s.borrow_mut().on = want);
    if want {
        ST.with(|s| s.borrow_mut().problem = None);
        let (tx, rx) = mpsc::channel();
        *TX.lock().unwrap() = Some(tx);
        std::thread::spawn(move || worker(rx));
    } else {
        // Dropping the sender ends the worker.
        *TX.lock().unwrap() = None;
        banners::restore();
        ST.with(|s| { let mut s = s.borrow_mut(); s.notes.clear(); s.popping.clear(); s.removed.clear(); s.problem = None; });
        tell(&Event::Changed);
    }
}

/// At quit: Windows' banners back as they were.
pub fn quit() {
    *TX.lock().unwrap() = None;
    banners::restore();
}

pub fn on() -> bool { ST.with(|s| s.borrow().on) }

/// Why the list can't be shown, if it can't.
pub fn problem() -> Option<String> { ST.with(|s| s.borrow().problem.clone()) }

/// Hear about changes (on the UI thread).
pub fn on_change(f: impl Fn(&Event) + 'static) { ST.with(|s| s.borrow_mut().listeners.push(Rc::new(f))); }

fn tell(e: &Event) {
    let ls = ST.with(|s| s.borrow().listeners.clone());
    for l in ls { l(e); }
}

/// The notifications, newest first.
pub fn list() -> Vec<Note> { ST.with(|s| s.borrow().notes.clone()) }

pub fn get(id: u32) -> Option<Note> { ST.with(|s| s.borrow().notes.iter().find(|n| n.id == id).cloned()) }

/// The app's logo (None: draw its initial).
pub fn icon(aumid: &str) -> Option<Rc<Icon>> { ST.with(|s| s.borrow().icons.get(aumid).cloned().flatten()) }

/// How many wait under the bell (those not showing as a popup).
pub fn waiting() -> usize { ST.with(|s| { let s = s.borrow(); s.notes.iter().filter(|n| !s.popping.contains(&n.id)).count() }) }

/// The bell's bump: 0..1 while it plays, None otherwise.
pub fn bump() -> Option<f32> {
    let t = ST.with(|s| s.borrow().bumped_at)?;
    let k = t.elapsed().as_secs_f32() / 0.32;
    if k >= 1.0 { None } else { Some(k) }
}

/// Mark these as showing as a popup (or not any more: then the bell counts them, and bumps).
pub fn set_popping(id: u32, popping: bool) {
    let changed = ST.with(|s| {
        let mut s = s.borrow_mut();
        if popping { s.popping.insert(id) } else {
            let was = s.popping.remove(&id);
            if was && s.notes.iter().any(|n| n.id == id) { s.bumped_at = Some(Instant::now()); }
            was
        }
    });
    if changed { tell(&Event::Changed); }
}

/// Clear these notifications (here and in Windows).
pub fn remove(ids: &[u32]) {
    if ids.is_empty() { return; }
    ST.with(|s| {
        let mut s = s.borrow_mut();
        s.notes.retain(|n| !ids.contains(&n.id));
        for id in ids { s.popping.remove(id); s.removed.insert(*id); }
    });
    send(Cmd::Remove(ids.to_vec()));
    tell(&Event::Changed);
}

/// Clear them all.
pub fn clear_all() {
    ST.with(|s| {
        let mut s = s.borrow_mut();
        let ids: Vec<u32> = s.notes.iter().map(|n| n.id).collect();
        s.removed.extend(ids);
        s.notes.clear();
        s.popping.clear();
    });
    send(Cmd::Clear);
    tell(&Event::Changed);
}

/// Open the notification's app and clear it (Windows gives no way to do what the notification itself would).
pub fn open(id: u32) {
    if let Some(n) = get(id) {
        if !n.aumid.is_empty() { crate::search::launch(&format!("shell:AppsFolder\\{}", n.aumid), None, false); }
    }
    remove(&[id]);
}

/// "now", "5 min", "2 h", "3 d".
pub fn age(at: i64) -> String {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(at);
    let s = (now - at).max(0);
    if s < 60 { "now".into() } else if s < 3600 { format!("{} min", s / 60) } else if s < 86400 { format!("{} h", s / 3600) } else { format!("{} d", s / 86400) }
}

/// A colour for an app without a logo, the same each time.
pub fn tint(app: &str) -> crate::gfx::Rgba {
    const C: [(u8, u8, u8); 6] = [(0x2F, 0x7D, 0xE1), (0xD9, 0x65, 0x3B), (0x3A, 0x9D, 0x6B), (0x8A, 0x63, 0xD2), (0xC2, 0x4E, 0x8C), (0x4A, 0x8F, 0xA8)];
    let h = app.bytes().fold(7u32, |a, b| a.wrapping_mul(31).wrapping_add(b as u32));
    let (r, g, b) = C[(h % C.len() as u32) as usize];
    crate::gfx::Rgba(r, g, b, 255)
}

fn send(c: Cmd) {
    if let Some(tx) = TX.lock().unwrap().as_ref() { let _ = tx.send(c); }
}

/// What the worker found: the ids in Windows' list now, and the ones new to it (read in full).
fn arrived(ids: Vec<u32>, fresh: Vec<Raw>, first: bool) {
    if !on() { return; }
    let g = crate::ui::gfx();
    let mut new_ids = Vec::new();
    ST.with(|s| {
        let mut s = s.borrow_mut();
        s.removed.retain(|id| ids.contains(id));
        let gone: Vec<u32> = s.notes.iter().map(|n| n.id).filter(|id| !ids.contains(id)).collect();
        s.notes.retain(|n| ids.contains(&n.id));
        for id in gone { s.popping.remove(&id); }
        for r in fresh {
            if let Some(px) = r.logo { let icon = g.icon_from_bgra(px.0, px.1, &px.2).map(Rc::new); s.icons.insert(r.note.aumid.clone(), icon); }
            else { s.icons.entry(r.note.aumid.clone()).or_insert(None); }
            if s.removed.contains(&r.note.id) || s.notes.iter().any(|n| n.id == r.note.id) { continue; }
            new_ids.push(r.note.id);
            s.notes.push(r.note);
        }
        s.notes.sort_by(|a, b| b.at.cmp(&a.at).then(b.id.cmp(&a.id)));
    });
    // Apps that just showed their first notification: their banners off from now on.
    for id in &new_ids { if let Some(n) = get(*id) { banners::suppress(&n.aumid); } }
    tell(&Event::Changed);
    if !first && !new_ids.is_empty() {
        let mut list = new_ids;
        list.sort_by_key(|id| std::cmp::Reverse((get(*id).map(|n| n.at).unwrap_or(0), *id)));
        tell(&Event::Arrived(list));
    }
}

/// It can't work: say so in the log and the bell's list, and give Windows its banners back.
fn failed(why: String, shown: &str) {
    crate::log(&format!("notifications: {why}"));
    if !on() { return; }
    ST.with(|s| s.borrow_mut().problem = Some(shown.to_string()));
    banners::restore();
    tell(&Event::Changed);
}

/// The first read of Windows' list worked: from now on BarDock shows them, not Windows.
fn working(count: usize) {
    crate::log(&format!("notifications: reading Windows' list ({count} in it now)"));
    if !on() { return; }
    ST.with(|s| s.borrow_mut().problem = None);
    banners::suppress_all();
    tell(&Event::Changed);
}

const NO_ACCESS: &str = "Windows isn't letting BarDock read your notifications, so Windows shows them as usual.";
const CANT_READ: &str = "BarDock couldn't read Windows' notifications, so Windows shows them as usual.";

// ───────────────────────── the worker ─────────────────────────

struct Raw { note: Note, logo: Option<(u32, u32, Vec<u8>)> }

fn worker(rx: mpsc::Receiver<Cmd>) {
    let _com = CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
    let l = match UserNotificationListener::Current() {
        Ok(l) => l,
        Err(e) => { let m = e.message(); rt::post(move || failed(format!("no listener: {m}"), CANT_READ)); return; }
    };
    // Asked only if it isn't allowed already, and not waited on for ever (it can go unanswered).
    let status = match l.GetAccessStatus() {
        Ok(UserNotificationListenerAccessStatus::Allowed) => Ok(UserNotificationListenerAccessStatus::Allowed),
        _ => l.RequestAccessAsync().and_then(|op| {
            let until = Instant::now() + Duration::from_secs(10);
            while op.Status()? == windows::Foundation::AsyncStatus::Started {
                if Instant::now() > until { op.Cancel().ok(); return Err(windows::core::Error::new(windows::core::HRESULT(0x800705B4u32 as i32), "no answer in 10 s")); }
                std::thread::sleep(Duration::from_millis(100));
            }
            op.GetResults()
        }),
    };
    // BDRS_NOTES_DENY=1 acts as if Windows said no (to try what that looks like).
    let status = if std::env::var("BDRS_NOTES_DENY").is_ok() { Ok(UserNotificationListenerAccessStatus::Denied) } else { status };
    match status {
        Ok(UserNotificationListenerAccessStatus::Allowed) => {}
        Ok(s) => { let v = s.0; rt::post(move || failed(format!("access {} ({v})", if v == 2 { "denied" } else { "unspecified" }), NO_ACCESS)); return; }
        Err(e) => { let m = e.message(); rt::post(move || failed(format!("access: {m}"), NO_ACCESS)); return; }
    }
    let mut known: HashSet<u32> = HashSet::new();
    let mut tries: std::collections::HashMap<u32, u8> = std::collections::HashMap::new();
    let mut logos: HashSet<String> = HashSet::new();
    let mut first = true;
    let mut errors = 0;
    loop {
        match rx.recv_timeout(Duration::from_millis(1000)) {
            Ok(Cmd::Remove(ids)) => { for id in ids { let _ = l.RemoveNotification(id); } }
            Ok(Cmd::Clear) => { let _ = l.ClearNotifications(); }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
        let list = match l.GetNotificationsAsync(NotificationKinds::Toast).and_then(|op| op.get()) {
            Ok(v) => { errors = 0; v }
            Err(e) => {
                errors += 1;
                if errors == 3 {
                    let (m, read_before) = (e.message(), !first);
                    rt::post(move || if read_before { crate::log(&format!("notifications: reading the list: {m}")) } else { failed(format!("reading the list: {m}"), CANT_READ) });
                }
                continue;
            }
        };
        let mut ids = Vec::new();
        let mut fresh = Vec::new();
        let mut unread = Vec::new();
        for n in list {
            let Ok(id) = n.Id() else { continue };
            ids.push(id);
            if known.contains(&id) { continue; }
            if let Some(r) = read(&n, id, &mut logos) { fresh.push(r); }
            else {
                // Not readable yet (it may still be arriving): asked again next time, up to five times.
                let n = tries.entry(id).or_insert(0);
                *n += 1;
                if *n < 5 { unread.push(id); }
            }
        }
        tries.retain(|id, _| ids.contains(id));
        let now: HashSet<u32> = ids.iter().copied().filter(|id| !unread.contains(id)).collect();
        if !first && fresh.is_empty() && now == known { continue; }
        known = now;
        let f = first;
        first = false;
        if f { let n = ids.len(); rt::post(move || working(n)); }
        rt::post(move || arrived(ids, fresh, f));
    }
}

/// A notification's app, words and time (and its app's logo, the first time that app is seen).
fn read(n: &UserNotification, id: u32, logos: &mut HashSet<String>) -> Option<Raw> {
    let info = n.AppInfo().ok();
    let aumid = info.as_ref().and_then(|i| i.AppUserModelId().ok()).map(|h| h.to_string()).unwrap_or_default();
    let disp = info.as_ref().and_then(|i| i.DisplayInfo().ok());
    let app = disp.as_ref().and_then(|d| d.DisplayName().ok()).map(|h| h.to_string()).filter(|s| !s.is_empty()).unwrap_or_else(|| "App".into());
    let mut texts = Vec::new();
    if let Ok(b) = n.Notification().and_then(|x| x.Visual()).and_then(|v| v.GetBinding(&KnownNotificationBindings::ToastGeneric()?)) {
        if let Ok(els) = b.GetTextElements() {
            for e in els { if let Ok(t) = e.Text() { let t = t.to_string(); if !t.trim().is_empty() { texts.push(t); } } }
        }
    }
    let title = texts.first().cloned().unwrap_or_else(|| app.clone());
    let body = texts.iter().skip(1).cloned().collect::<Vec<_>>().join("\n");
    // DateTime: 100 ns ticks since 1601.
    let at = n.CreationTime().map(|t| (t.UniversalTime - 116_444_736_000_000_000) / 10_000_000)
        .unwrap_or_else(|_| SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0));
    let mut logo = None;
    if logos.insert(aumid.clone()) {
        logo = disp.as_ref().and_then(|d| (|| -> windows::core::Result<Option<(u32, u32, Vec<u8>)>> {
            let r = d.GetLogo(Size { Width: 64.0, Height: 64.0 })?;
            let stream = r.OpenReadAsync()?.get()?;
            let size = stream.Size()? as u32;
            if size == 0 { return Ok(None); }
            let reader = DataReader::CreateDataReader(&stream)?;
            reader.LoadAsync(size)?.get()?;
            let mut bytes = vec![0u8; size as usize];
            reader.ReadBytes(&mut bytes)?;
            Ok(super::media::decode(&bytes, 64))
        })().ok().flatten());
    }
    Some(Raw { note: Note { id, app, aumid, title, body, at }, logo })
}

// ───────────────────────── Windows' banners ─────────────────────────

mod banners {
    use super::*;

    const ROOT: &str = r"Software\Microsoft\Windows\CurrentVersion\Notifications\Settings";

    fn file() -> String { crate::settings::combine(&crate::settings::Settings::folder(), "notification-banners.txt") }

    /// What was there before BarDock turned the banners off: app id → its ShowBanner (None: not set).
    fn load() -> Vec<(String, Option<u32>)> {
        let Ok(text) = std::fs::read_to_string(file()) else { return Vec::new() };
        text.lines().filter_map(|l| {
            let (id, v) = l.rsplit_once('\t')?;
            Some((id.to_string(), if v == "-" { None } else { Some(v.parse().ok()?) }))
        }).collect()
    }

    fn save(list: &[(String, Option<u32>)]) -> bool {
        let text: String = list.iter().map(|(id, v)| format!("{id}\t{}\n", v.map(|v| v.to_string()).unwrap_or("-".into()))).collect();
        let _ = std::fs::create_dir_all(crate::settings::Settings::folder());
        std::fs::write(file(), text).is_ok()
    }

    fn key_of(id: &str) -> String { format!(r"{ROOT}\{id}") }

    fn read(id: &str) -> Option<u32> { crate::settings::reg_dword_hkcu(&HSTRING::from(key_of(id)), windows::core::h!("ShowBanner")) }

    fn write(id: &str, v: u32) {
        let (k, n) = (HSTRING::from(key_of(id)), HSTRING::from("ShowBanner"));
        // SAFETY: `k` and `n` outlive the call, and the data pointer is `v`, a live u32 whose 4 bytes are what's passed.
        unsafe { let _ = RegSetKeyValueW(HKEY_CURRENT_USER, &k, &n, REG_DWORD.0, Some(&v as *const u32 as _), 4); }
    }

    fn delete(id: &str) {
        let (k, n) = (HSTRING::from(key_of(id)), HSTRING::from("ShowBanner"));
        // SAFETY: `k` and `n` outlive the call.
        unsafe { let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, &k, &n); }
    }

    /// The apps Windows keeps notification settings for.
    fn apps() -> Vec<String> {
        let mut v = Vec::new();
        // SAFETY: `root` is used only between a successful RegOpenKeyExW and its RegCloseKey, and each RegEnumKeyExW gets
        // `name`'s true capacity in `len`.
        unsafe {
            let mut root = HKEY::default();
            if RegOpenKeyExW(HKEY_CURRENT_USER, &HSTRING::from(ROOT), 0, KEY_READ, &mut root).is_err() { return v; }
            let mut i = 0;
            loop {
                let mut name = [0u16; 512];
                let mut len = name.len() as u32;
                if RegEnumKeyExW(root, i, PWSTR(name.as_mut_ptr()), &mut len, None, PWSTR::null(), None, None).is_err() { break; }
                i += 1;
                v.push(String::from_utf16_lossy(&name[..len as usize]));
            }
            let _ = RegCloseKey(root);
        }
        v
    }

    /// Windows' banners off for every app it has notification settings for.
    pub fn suppress_all() {
        let mut list = load();
        let mut changed = false;
        let mut todo = Vec::new();
        for id in apps() {
            if list.iter().any(|(x, _)| x.eq_ignore_ascii_case(&id)) { continue; }
            list.push((id.clone(), read(&id)));
            todo.push(id);
            changed = true;
        }
        // Written down before anything changes, so nothing is lost if BarDock stops halfway.
        if changed && !save(&list) { crate::log("notifications: couldn't keep Windows' banner settings; leaving them alone"); return; }
        for (id, _) in &list { if read(id) != Some(0) { write(id, 0); } }
        let _ = todo;
    }

    /// The banners off for one more app.
    pub fn suppress(id: &str) {
        if id.is_empty() { return; }
        let mut list = load();
        if !list.iter().any(|(x, _)| x.eq_ignore_ascii_case(id)) {
            list.push((id.to_string(), read(id)));
            if !save(&list) { return; }
        }
        if read(id) != Some(0) { write(id, 0); }
    }

    /// Put back what was there.
    pub fn restore() {
        let list = load();
        if list.is_empty() { let _ = std::fs::remove_file(file()); return; }
        for (id, v) in &list { match v { Some(v) => write(id, *v), None => delete(id) } }
        let _ = std::fs::remove_file(file());
    }
}

// ───────────────────────── drawing shared by the panel and the popups ─────────────────────────

pub mod look {
    use crate::gfx::{ink, Canvas, Rgba, TextStyle, Weight};
    use crate::ui::Ui;

    pub const CLOSE: &str = "M18 6L6 18M6 6L18 18";

    pub fn st(size: f32, weight: Weight, max_w: f32) -> TextStyle {
        TextStyle { size, weight, max_w: Some(max_w.max(1.0)), ellipsis: true, ..Default::default() }
    }

    /// The app's logo, or its initial on a colour of its own.
    pub fn app_icon(c: &Canvas, app: &str, aumid: &str, x: f32, y: f32, size: f32, r: f32) {
        if let Some(i) = super::icon(aumid) { c.bitmap_hq(&i, x, y, size, size); return; }
        c.fill_round(x, y, size, size, r, super::tint(app));
        let letter: String = app.chars().find(|ch| ch.is_alphanumeric()).map(|ch| ch.to_uppercase().collect()).unwrap_or_else(|| "?".into());
        let t = crate::ui::gfx().text_with(&letter, &TextStyle { size: (size * 0.45).round(), weight: Weight::Bold, ..Default::default() });
        c.text(&t, x + (size - t.width) / 2.0, y + (size - t.height) / 2.0, Rgba(255, 255, 255, 255));
    }

    /// A round 24 × 24 button with an X. Returns whether it was clicked.
    pub fn close_button(ui: &mut Ui, key: impl std::hash::Hash, x: f32, y: f32, over: Rgba) -> bool {
        let t = crate::ui::theme();
        let h = ui.hit(key, x, y, 24.0, 24.0);
        ui.c.fill_round(x, y, 24.0, 24.0, 12.0, t.fg.alpha(if h.pressed { 0.2 } else if h.hovered { 0.14 } else { 0.08 }));
        ui.c.line_icon(CLOSE, x + 6.0, y + 6.0, 12.0, 1.5, ink(t.fg, over));
        h.clicked
    }

    /// A small rounded text button with its right edge at `right`. Returns (clicked, its width).
    pub fn text_button(ui: &mut Ui, key: impl std::hash::Hash, label: &str, right: f32, y: f32, over: Rgba) -> (bool, f32) {
        let t = crate::ui::theme();
        let tx = ui.text(label, &TextStyle { size: 12.0, ..Default::default() });
        let (w, h) = (ui.snap(tx.width + 20.0), 24.0);
        let x = right - w;
        let hit = ui.hit(key, x, y, w, h);
        ui.c.fill_round(x, y, w, h, 8.0, t.fg.alpha(if hit.pressed { 0.2 } else if hit.hovered { 0.14 } else { 0.08 }));
        ui.c.text(&tx, x + 10.0, ui.snap(y + (h - tx.height) / 2.0), ink(t.fg, over));
        (hit.clicked, w)
    }
}
