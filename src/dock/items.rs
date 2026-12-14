//! What's in the dock (Dock.cs's items part): the pins, the open apps, the recent ones, the stacks and the Recycle
//! Bin, from the settings and the open windows; clicking an icon; dragging one to a new place.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use windows::Win32::UI::WindowsAndMessaging::*;

use super::files::{self, same_path};
use super::{change_settings, Dock, Item, Kind};
use crate::hub::{self, AppWindow};
use crate::settings::{PinnedApp, Settings, StackFolder};
use crate::ui;
use crate::win::{GetForegroundWindow, IsIconic, IsWindowVisible, PostMessageW, SetForegroundWindow, ShowWindowAsync};

/// Keys that stay the same when pins are reordered, so the icons slide instead of being rebuilt.
fn pin_keys(pins: &[PinnedApp]) -> Vec<String> {
    let mut seen: HashMap<String, usize> = HashMap::new();
    pins.iter().map(|p| {
        let k = format!("pin:{}|{}", p.path, p.args.as_deref().unwrap_or(""));
        let n = seen.entry(k.clone()).and_modify(|n| *n += 1).or_insert(0);
        format!("{k}#{n}")
    }).collect()
}

/// A stack's item key, the same wherever it sits in the dock (so it slides instead of being rebuilt).
fn stack_key(path: &str) -> String { if path == PinnedApp::DOWNLOADS_PATH { "downloads".into() } else { format!("stack:{}", path.to_lowercase()) } }

pub(super) fn stack_of<'a>(s: &'a Settings, key: &str) -> Option<&'a StackFolder> { s.stacks.iter().find(|x| format!("stack:{}", x.path.to_lowercase()) == key) }
pub(super) fn icon_of(s: &Settings, key: &str) -> String { if key == "downloads" { s.downloads_icon.clone() } else { stack_of(s, key).map(|x| x.icon.clone()).unwrap_or("folder".into()) } }
pub(super) fn view_of(s: &Settings, key: &str) -> String { if key == "downloads" { s.downloads_view.clone() } else { stack_of(s, key).map(|x| x.view.clone()).unwrap_or("grid".into()) } }
pub(super) fn sort_of(s: &Settings, key: &str) -> String { if key == "downloads" { s.downloads_sort.clone() } else { stack_of(s, key).map(|x| x.sort.clone()).unwrap_or("date".into()) } }

fn same_app(a: &PinnedApp, b: &PinnedApp) -> bool { a.path.eq_ignore_ascii_case(&b.path) }

/// Whether one of these windows belongs to the recent app (by exe, or a Store app's exe name).
fn is_open(r: &PinnedApp, windows: &[AppWindow]) -> bool {
    match &r.matches {
        Some(m) => windows.iter().any(|w| std::path::Path::new(&w.exe).file_name().map(|n| n.to_string_lossy().eq_ignore_ascii_case(m)).unwrap_or(false)),
        None => windows.iter().any(|w| w.exe.eq_ignore_ascii_case(&r.path)),
    }
}

struct Want { kind: Kind, key: String, name: String, pin: Option<PinnedApp>, exe: Option<String>, wins: Vec<AppWindow> }

impl Dock {
    pub(super) fn on_hub_changed(&mut self) {
        // Don't reshuffle the icons under a drag; catch up when it ends.
        if self.drag.is_some() { return; }
        let st = ui::settings();
        let all = hub::windows();
        let windows: Vec<AppWindow> = if st.dock_this_desktop { all.iter().filter(|w| super::on_current_desktop(w.hwnd)).cloned().collect() } else { all.clone() };
        let pins = &st.pinned;
        let mut list: Vec<Want> = Vec::new();
        let mut claimed: HashSet<isize> = HashSet::new();
        let keys = pin_keys(pins);
        for (pi, p) in pins.iter().enumerate() {
            if p.stack {
                // A stack moved in among the pinned apps.
                let dl = p.path == PinnedApp::DOWNLOADS_PATH;
                if if dl { !st.dock_downloads } else { !st.stacks.iter().any(|x| same_path(&x.path, &p.path)) } { continue; }
                let name = if dl { "Downloads".to_string() } else { files::folder_name(&p.path) };
                list.push(Want { kind: Kind::Stack, key: stack_key(&p.path), name, pin: Some(p.clone()), exe: Some(if dl { files::downloads() } else { p.path.clone() }), wins: vec![] });
                continue;
            }
            let wins: Vec<AppWindow> = windows.iter().filter(|w| files::matches(p, w)).cloned().collect();
            for w in &wins { claimed.insert(w.hwnd.0 as isize); }
            list.push(Want { kind: Kind::App, key: keys[pi].clone(), name: p.name.clone(), pin: Some(p.clone()), exe: files::target(&p.path), wins });
        }
        if st.dock_show_running {
            let mut groups: HashMap<String, Vec<AppWindow>> = HashMap::new();
            for w in windows.iter().filter(|w| !claimed.contains(&(w.hwnd.0 as isize))) {
                if !groups.contains_key(&w.key) && !self.running_order.contains(&w.key) { self.running_order.push(w.key.clone()); }
                groups.entry(w.key.clone()).or_default().push(w.clone());
            }
            self.running_order.retain(|k| groups.contains_key(k));
            let mut sep = false;
            for k in &self.running_order {
                let wins = groups.remove(k).unwrap_or_default();
                if !sep && st.dock_divider { list.push(Want { kind: Kind::Separator, key: "sep1".into(), name: String::new(), pin: None, exe: None, wins: vec![] }); }
                sep = true;
                let name = hub::display_name(&wins[0]);
                let exe = Some(wins[0].exe.clone());
                list.push(Want { kind: Kind::App, key: format!("run:{k}"), name, pin: None, exe, wins });
            }
        }
        if st.dock_recent {
            // All desktops' windows: switching desktops doesn't close anything.
            self.track_recent(&all, &claimed);
            let st = ui::settings();
            let pinned: HashSet<String> = st.pinned.iter().map(|p| files::target(&p.path).unwrap_or(p.path.clone()).to_lowercase()).collect();
            let mut sep = false;
            for r in st.recent_apps.iter().filter(|r| !is_open(r, &all) && !pinned.contains(&r.path.to_lowercase())).take(3) {
                if !sep { list.push(Want { kind: Kind::Separator, key: "sep3".into(), name: String::new(), pin: None, exe: None, wins: vec![] }); sep = true; }
                list.push(Want { kind: Kind::App, key: format!("recent:{}", r.path.to_lowercase()), name: r.name.clone(), pin: None, exe: Some(r.path.clone()), wins: vec![] });
            }
        }
        let st = ui::settings();
        let pins = &st.pinned;
        list.push(Want { kind: Kind::Separator, key: "sep2".into(), name: String::new(), pin: None, exe: None, wins: vec![] });
        // The stacks that aren't among the pinned apps: Downloads first, then the others.
        if st.dock_downloads && !pins.iter().any(|p| p.stack && p.path == PinnedApp::DOWNLOADS_PATH) {
            list.push(Want { kind: Kind::Stack, key: "downloads".into(), name: "Downloads".into(), pin: None, exe: Some(files::downloads()), wins: vec![] });
        }
        for sf in &st.stacks {
            if !pins.iter().any(|p| p.stack && same_path(&p.path, &sf.path)) {
                list.push(Want { kind: Kind::Stack, key: stack_key(&sf.path), name: files::folder_name(&sf.path), pin: None, exe: Some(sf.path.clone()), wins: vec![] });
            }
        }
        list.push(Want { kind: Kind::Trash, key: "trash".into(), name: "Recycle Bin".into(), pin: None, exe: None, wins: vec![] });

        let key = list.iter().map(|w| w.key.as_str()).collect::<Vec<_>>().join("\n");
        if key != self.items_key {
            let mut old: HashMap<String, Item> = self.items.drain(..).map(|i| (i.key.clone(), i)).collect();
            for d in &list {
                let mut it = match old.remove(&d.key) {
                    Some(o) => o,
                    None => self.new_item(d),
                };
                if it.kind == Kind::Stack { it.pin = d.pin.clone(); } // among the pinned apps, or not
                self.items.push(it);
            }
            self.items_key = key;
            self.reposition();
            self.check_newest();
        }
        // Windows and running dots.
        let fg_key = hub::foreground().map(|f| f.key);
        for (it, d) in self.items.iter_mut().zip(list) {
            it.windows = d.wins;
            if it.kind == Kind::App { it.pin = d.pin; it.name = d.name; }
            let running = !it.windows.is_empty();
            let front = running && fg_key.as_ref().map(|k| it.windows.iter().any(|w| &w.key == k)).unwrap_or(false);
            it.running = running;
            it.front = front;
            // Bringing the app to the front answers its call for attention.
            if front || !running { it.attention = false; }
        }
        self.update_signals();
        self.update_preview();
        self.update_hidden();
        if let Some(m) = self.menu_item.clone() { if self.item(&m).is_none() { self.menu_item = None; } }
        self.kick();
    }

    /// Notice apps that were open (and not pinned) and now aren't: they go to the front of the recent list.
    fn track_recent(&mut self, windows: &[AppWindow], claimed: &HashSet<isize>) {
        let mut now: HashMap<String, PinnedApp> = HashMap::new();
        for w in windows {
            if claimed.contains(&(w.hwnd.0 as isize)) || now.contains_key(&w.key) || w.exe.is_empty() { continue; }
            // How to start it again: its exe, or a Store app's id (asked while it's still open).
            if let Some(known) = self.last_open.as_ref().and_then(|l| l.get(&w.key)) { now.insert(w.key.clone(), known.clone()); continue; }
            if let Some(p) = hub::pin_for(w, &hub::display_name(w)) { now.insert(w.key.clone(), p); }
        }
        // Only the main screen's dock keeps the list, or each screen's dock would add the same app again.
        if let (Some(last), true) = (&self.last_open, self.screen_id.is_none()) {
            let gone: Vec<PinnedApp> = last.iter().filter(|(k, a)| !now.contains_key(*k) && (a.matches.is_some() || std::path::Path::new(&a.path).exists())).map(|(_, a)| a.clone()).collect();
            if !gone.is_empty() {
                change_settings(|s| {
                    for app in gone {
                        s.recent_apps.retain(|r| !same_app(r, &app));
                        s.recent_apps.insert(0, app);
                    }
                    s.recent_apps.truncate(3);
                });
            }
        }
        self.last_open = Some(now);
    }

    fn new_item(&mut self, d: &Want) -> Item {
        let mut it = Item::new(d.kind, &d.key, &d.name);
        it.pin = d.pin.clone();
        match d.kind {
            Kind::Separator => {}
            Kind::Stack => {
                // Drawn rather than Windows' icon, so its front can tip open as the fan's files rise out of it.
                it.folder = d.exe.clone();
                it.glyph = files::glyph_for(d.exe.as_deref().unwrap_or(""));
            }
            Kind::Trash => it.icon = self.bin_icon(),
            Kind::App => {
                it.exe = d.exe.clone();
                let first = d.pin.as_ref().map(|p| p.path.clone()).or(d.exe.clone()).unwrap_or_default();
                it.icon = self.icon_for(&first, 128).or_else(|| d.exe.clone().and_then(|e| self.icon_for(&e, 128)));
            }
        }
        it
    }

    // ───────────────────────── clicking ─────────────────────────

    pub(super) fn click(&mut self, key: &str) {
        let Some(it) = self.item(key) else { return };
        match it.kind {
            Kind::Stack => { self.open_stack(key); return; }
            Kind::Trash => { files::launch("shell:RecycleBinFolder", None); return; }
            Kind::Separator => return,
            Kind::App => {}
        }
        self.set_fan(false, None);
        self.hide_preview();
        let Some(it) = self.item(key) else { return };
        if it.windows.is_empty() {
            if let Some(p) = &it.pin { files::launch(&p.path, p.args.as_deref()); }
            else if let Some(e) = &it.exe { files::launch(e, None); }
            if let Some(it) = self.item_mut(key) { it.bounce_start = Some(Instant::now()); }
            self.kick();
            return;
        }
        // Ask Windows directly instead of trusting the last snapshot: after a minimize, Windows often still reports
        // the minimized window as the active one.
        let fg = GetForegroundWindow();
        let idx = it.windows.iter().position(|w| w.hwnd == fg);
        let in_front = idx.is_some() && IsWindowVisible(fg).as_bool() && !IsIconic(fg).as_bool();
        if !in_front { activate(if idx.is_some() { fg } else { it.windows[0].hwnd }); }
        else if it.windows.len() > 1 { activate(it.windows[(idx.unwrap() + 1) % it.windows.len()].hwnd); }
        else { super::snapshots::capture_now(fg); minimize(fg); }
        hub::refresh();
    }

    /// A stack: its fan, grid or list.
    pub(super) fn open_stack(&mut self, key: &str) {
        let st = ui::settings();
        let view = view_of(&st, key);
        if view != "grid" && view != "list" {
            self.close_view();
            let open = !(self.fan_open && self.fan_stack.as_deref() == Some(key));
            self.set_fan(open, Some(key));
            return;
        }
        // Clicking the stack again closes it. Usually the press has already done that (it's a click outside the
        // panel), so a panel of this stack that closed a moment ago stays closed.
        if self.view.as_ref().map(|v| v.0 == key).unwrap_or(false) { self.close_view(); return; }
        if self.view_closed.as_ref().map(|(k, t)| k == key && t.elapsed().as_millis() < 400).unwrap_or(false) { return; }
        let Some(folder) = self.item(key).and_then(|i| i.folder.clone()) else { return };
        self.set_fan(false, None);
        self.close_view();
        self.hide_preview();
        let v = super::stackview::StackView::new(&folder, &sort_of(&st, key), view == "grid", self.hwnd, self.scale);
        if self.lid_stack.as_deref() != Some(key) { self.lid_stack = Some(key.into()); self.lid_u = 0.0; }
        self.menu_open = true;
        self.menu_item = Some(key.into());
        let Some((cx, edge)) = self.anchor(key) else { return };
        let h = v.open_above(cx, edge);
        let (id, k2) = (self.id, key.to_string());
        h.on_closed(move || super::with_dock(id, move |d| {
            if d.view.as_ref().map(|v| v.0 != k2).unwrap_or(true) { return; }
            d.view = None;
            d.view_closed = Some((k2, Instant::now()));
            d.menu_open = false;
            d.menu_item = None;
            d.update_hidden();
            d.kick();
        }));
        self.view = Some((key.into(), h));
        self.kick();
    }

    pub(super) fn close_view(&mut self) { if let Some((_, h)) = &self.view { h.close(); } }

    // ───────────────────────── drag to reorder ─────────────────────────

    pub(super) fn start_drag(&mut self, key: &str) {
        self.hide_preview();
        let Some(it) = self.item(key) else { return };
        self.drag_x = it.x + it.size / 2.0;
        self.drag = Some(key.into());
        self.slide_until = Some(Instant::now() + Duration::from_secs(3600));
        self.kick();
    }

    /// Move the dragged icon to the slot under the mouse. Everything can go among the pinned apps (dropping an app
    /// there pins it, a stack moves there). Besides that, an open app can go among the open apps, and a stack back
    /// among the stacks on the right. Pinned apps stay among the pinned ones.
    pub(super) fn drag_to(&mut self) {
        let Some(dk) = self.drag.clone() else { return };
        let Some(pos) = self.items.iter().position(|i| i.key == dk) else { return };
        let d = self.items.remove(pos);
        let is_pin = |i: &Item| i.pin.is_some() && matches!(i.kind, Kind::App | Kind::Stack);
        let pin_c: Vec<String> = self.items.iter().filter(|i| is_pin(i)).map(|i| i.key.clone()).collect();
        let home: Option<Vec<String>> = if d.kind == Kind::Stack { Some(self.items.iter().filter(|i| i.kind == Kind::Stack && i.pin.is_none()).map(|i| i.key.clone()).collect()) }
            else if d.key.starts_with("run:") { Some(self.items.iter().filter(|i| i.key.starts_with("run:")).map(|i| i.key.clone()).collect()) }
            else if d.key.starts_with("recent:") { Some(self.items.iter().filter(|i| i.key.starts_with("recent:")).map(|i| i.key.clone()).collect()) }
            else { None };
        let geo = |k: &str| self.items.iter().find(|i| i.key == k).map(|i| (i.x, i.size)).unwrap_or((0.0, 0.0));
        let count = pin_c.iter().chain(home.iter().flatten()).filter(|k| { let (x, s) = geo(k); x + s / 2.0 < self.drag_x }).count();
        let last_pin = pin_c.last().cloned();
        let pins_end = match &last_pin { Some(k) => { let (x, s) = geo(k); x + s } None => self.items.first().map(|i| i.x).unwrap_or(0.0) };
        let idx = |k: &str, items: &Vec<Item>| items.iter().position(|i| i.key == k).unwrap_or(0);
        let at;
        if count < pin_c.len() { at = idx(&pin_c[count], &self.items); self.drag_to_pins = true; }
        else {
            // Past the last pinned app: still among them, or already in its own part?
            let boundary = match &home {
                None => f32::MAX,
                Some(h) => {
                    if d.kind == Kind::Stack { self.items.iter().find(|i| i.key == "sep2").map(|s| s.x + s.size / 2.0).unwrap_or(f32::MAX) }
                    else if let Some(sp) = self.items.iter().find(|i| (i.key == "sep1" || i.key == "sep3") && i.x > pins_end) { sp.x + sp.size / 2.0 }
                    else if let Some(h0) = h.first() { (pins_end + geo(h0).0) / 2.0 }
                    else { pins_end + self.s }
                }
            };
            let k = count - pin_c.len();
            let after_pins = || last_pin.as_ref().map(|l| idx(l, &self.items) + 1).unwrap_or(0);
            if home.is_none() || (k == 0 && self.drag_x < boundary) { at = after_pins(); self.drag_to_pins = true; }
            else {
                self.drag_to_pins = false;
                let h = home.as_ref().unwrap();
                if k < h.len() { at = idx(&h[k], &self.items); }
                else if let Some(l) = h.last() { at = idx(l, &self.items) + 1; }
                else {
                    // Its part is empty apart from itself: just after the divider that starts it.
                    let sep = if d.kind == Kind::Stack { "sep2" } else if d.key.starts_with("recent:") { "sep3" } else { "sep1" };
                    at = self.items.iter().position(|i| i.key == sep).map(|i| i + 1).unwrap_or_else(after_pins);
                }
            }
        }
        let at = at.min(self.items.len());
        self.items.insert(at, d);
    }

    pub(super) fn end_drag(&mut self) {
        let Some(dk) = self.drag.take() else { return };
        let drag_x = self.drag_x;
        if let Some(d) = self.item_mut(&dk) { d.draw_x.value = drag_x - d.size / 2.0; } // fly from the mouse into its slot
        self.slide_until = Some(Instant::now() + Duration::from_millis(450));
        let to_pins = self.drag_to_pins;

        // Save the new order: the pins (an app dropped among them becomes a pin, a stack moves there), then the open
        // apps, then the stacks on the right.
        let st = ui::settings();
        if let Some(d) = self.item_mut(&dk) { if d.kind == Kind::Stack && !to_pins { d.pin = None; } }
        let mut pinned: Vec<(String, PinnedApp)> = Vec::new();
        for n in 0..self.items.len() {
            let in_pins = if self.items[n].key == dk { to_pins } else { self.items[n].pin.is_some() };
            if !in_pins { continue; }
            match self.items[n].kind {
                Kind::Stack => {
                    if self.items[n].pin.is_none() {
                        let i = &self.items[n];
                        let path = if i.key == "downloads" { PinnedApp::DOWNLOADS_PATH.to_string() } else { stack_of(&st, &i.key).map(|x| x.path.clone()).or(i.folder.clone()).unwrap_or_default() };
                        let p = PinnedApp { name: i.name.clone(), path, stack: true, ..Default::default() };
                        self.items[n].pin = Some(p);
                    }
                    pinned.push((self.items[n].key.clone(), self.items[n].pin.clone().unwrap()));
                }
                Kind::App => {
                    if self.items[n].pin.is_none() {
                        let Some(np) = new_pin(&st, &self.items[n]) else { continue };
                        self.items[n].pin = Some(np);
                    }
                    pinned.push((self.items[n].key.clone(), self.items[n].pin.clone().unwrap()));
                }
                _ => {}
            }
        }
        let pins: Vec<PinnedApp> = pinned.iter().map(|x| x.1.clone()).collect();
        let keys = pin_keys(&pins);
        for (n, (k, _)) in pinned.iter().enumerate() {
            if let Some(it) = self.item_mut(k) { if it.kind == Kind::App { it.key = keys[n].clone(); } }
        }
        // The stacks on the right, in their new order (the ones among the pins keep their place in the list).
        let right: Vec<StackFolder> = self.items.iter().filter(|i| i.kind == Kind::Stack && i.pin.is_none()).filter_map(|i| stack_of(&st, &i.key).cloned()).collect();
        change_settings(|s| {
            s.pinned = pins;
            if !right.is_empty() {
                let rest: Vec<StackFolder> = s.stacks.iter().filter(|x| !right.contains(x)).cloned().collect();
                s.stacks = right.into_iter().chain(rest).collect();
            }
        });
        sync_others(self.id);
        let mut run: Vec<String> = self.items.iter().filter_map(|i| i.key.strip_prefix("run:").map(String::from)).collect();
        for k in &self.running_order { if !run.contains(k) { run.push(k.clone()); } }
        self.running_order = run;
        self.items_key.clear();
        self.on_hub_changed();
        self.check_newest();
        self.kick();
    }
}

/// What to keep in the dock for an app that isn't pinned yet (a Store app by its id, not its exe).
pub(super) fn new_pin(st: &Settings, it: &Item) -> Option<PinnedApp> {
    if it.key.starts_with("recent:") {
        if let Some(r) = st.recent_apps.iter().find(|r| Some(r.path.to_lowercase()) == it.exe.as_ref().map(|e| e.to_lowercase())) {
            return Some(PinnedApp { name: r.name.clone(), path: r.path.clone(), matches: r.matches.clone(), ..Default::default() });
        }
    }
    if let Some(w) = it.windows.first() { return hub::pin_for(w, &it.name); }
    it.exe.as_ref().filter(|e| !e.is_empty()).map(|e| PinnedApp { name: it.name.clone(), path: e.clone(), ..Default::default() })
}

/// With a dock on several screens, the others show this dock's change to pins or stacks too.
pub(super) fn sync_others(me: u32) {
    super::each_dock(move |d| if d.id != me { d.items_key.clear(); d.on_hub_changed(); d.check_newest(); });
}

/// Bring a window to the front, restoring it if it's minimized (Native.Activate). Async calls only: a hung app must
/// never freeze the dock.
pub(super) fn activate(h: windows::Win32::Foundation::HWND) {
    // SAFETY: only window handles and thread ids go in (a closed window just makes the calls fail), and the input
    // queue borrowed from the foreground thread is detached again before leaving.
    unsafe {
        if IsIconic(h).as_bool() { let _ = ShowWindowAsync(h, SW_RESTORE); }
        if SetForegroundWindow(h).as_bool() && GetForegroundWindow() == h { return; }
        // Windows sometimes refuses (the "foreground lock"), most often right after a window was minimized and
        // nothing else took its place. Borrowing the active window's input queue for a moment lifts it.
        let fg = GetForegroundWindow();
        let me = windows::Win32::System::Threading::GetCurrentThreadId();
        let other = if fg.is_invalid() { 0 } else { GetWindowThreadProcessId(fg, None) };
        let attached = other != 0 && other != me && windows::Win32::System::Threading::AttachThreadInput(me, other, true).as_bool();
        let _ = BringWindowToTop(h);
        let _ = SetForegroundWindow(h);
        if attached { let _ = windows::Win32::System::Threading::AttachThreadInput(me, other, false); }
        if GetForegroundWindow() != h { SwitchToThisWindow(h, true); }
    }
}

/// Minimize a window the way the taskbar does: the window is asked, so a busy app can't freeze us.
pub(super) fn minimize(h: windows::Win32::Foundation::HWND) {
    let _ = PostMessageW(h, WM_SYSCOMMAND, windows::Win32::Foundation::WPARAM(SC_MINIMIZE as usize), windows::Win32::Foundation::LPARAM(0));
}
