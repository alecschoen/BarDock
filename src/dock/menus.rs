//! The right-click menus of the dock's items (Dock.cs's ShowMenu): an app's windows and what to do with it, a
//! stack's view, icon and order, the Recycle Bin.

use windows::Win32::Foundation::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use super::files;
use super::items::{activate, icon_of, new_pin, stack_of, sync_others, view_of};
use super::{change_settings, with_dock, Dock, Kind};
use crate::gfx::Rgba;
use crate::settings::PinnedApp;
use crate::ui;
use crate::ui::menu::{icons, At, Menu};
use crate::win::{GetForegroundWindow, PostMessageW};

impl Dock {
    /// Where menus and panels open over an item: its centre and the top of its tile less 12 (screen pixels).
    pub(super) fn anchor(&self, key: &str) -> Option<(i32, i32)> {
        let it = self.item(key)?;
        let cx = self.win.left + ((it.x + it.size / 2.0) * self.scale).round() as i32;
        let edge = self.win.top + ((it.tile.1 - 12.0) * self.scale).round() as i32;
        Some((cx, edge))
    }

    pub(super) fn show_menu(&mut self, key: &str) {
        let Some(it) = self.item(key) else { return };
        if it.kind == Kind::Separator { return; }
        self.hide_preview();
        self.close_view();
        self.set_fan(false, None);
        let Some(it) = self.item(key) else { return };
        let st = ui::settings();
        let id = self.id;
        let mut m = Menu::new();
        m.scale(self.scale);
        let icon = it.icon.as_ref().and_then(|k| self.icons.get(k)).cloned();
        let k = key.to_string();
        match it.kind {
            Kind::App => {
                let n = it.windows.len();
                let note = if n == 0 { "Not running".to_string() } else if n == 1 { "1 window".into() } else { format!("{n} windows") };
                match icon { Some(i) => m.header_icon(i, &it.name, &note), None => m.header_tile(None, None, &it.name, &note, None) }
                if n > 0 {
                    m.separator();
                    let front = GetForegroundWindow();
                    for w in it.windows.iter().take(12) {
                        let h = w.hwnd.0 as isize;
                        let title = if w.title.is_empty() { it.name.clone() } else { w.title.clone() };
                        let text = if w.minimized { format!("{title} (minimized)") } else { title };
                        m.choice(&text, w.hwnd == front, move || { activate(HWND(h as _)); crate::hub::refresh(); });
                    }
                }
                m.separator();
                let exe = it.pin.as_ref().map(|p| p.path.clone()).or(it.exe.clone());
                let args = it.pin.as_ref().and_then(|p| p.args.clone());
                if let Some(exe) = exe {
                    let kk = k.clone();
                    m.item(if n > 0 { "New window" } else { "Open" }, Some(if n > 0 { icons::PLUS } else { icons::OPEN }), move || {
                        files::launch(&exe, args.as_deref());
                        with_dock(id, move |d| { if let Some(i) = d.item_mut(&kk) { i.bounce_start = Some(std::time::Instant::now()); } d.kick(); });
                    });
                }
                if it.pin.is_some() || it.exe.as_ref().map(|e| !e.is_empty()).unwrap_or(false) {
                    let pin = std::cell::RefCell::new(it.pin.clone());
                    let fresh = new_pin(&st, it);
                    m.toggle("Keep in Dock", Some(icons::PIN), it.pin.is_some(), move |on| {
                        let mut pin = pin.borrow_mut();
                        change_settings(|s| {
                            if !on { if let Some(p) = pin.as_ref() { if let Some(i) = s.pinned.iter().position(|x| x == p) { s.pinned.remove(i); } } }
                            else if let Some(p) = pin.as_ref() { if !s.pinned.contains(p) { s.pinned.push(p.clone()); } }
                            else if let Some(np) = fresh.clone() { *pin = Some(np.clone()); s.pinned.push(np); }
                        });
                        with_dock(id, |d| { d.items_key.clear(); d.on_hub_changed(); });
                        sync_others(id);
                    });
                }
                if let (true, Some(gone)) = (it.key.starts_with("recent:"), it.exe.clone()) {
                    m.item("Remove from recent apps", Some(icons::CLOSE), move || {
                        change_settings(|s| s.recent_apps.retain(|r| !r.path.eq_ignore_ascii_case(&gone)));
                        with_dock(id, |d| { d.items_key.clear(); d.on_hub_changed(); });
                        sync_others(id);
                    });
                }
                let target = it.exe.clone().or_else(|| it.pin.as_ref().and_then(|p| files::target(&p.path)));
                if let Some(t) = target.filter(|t| std::path::Path::new(t).is_file()) {
                    m.item("Show in File Explorer", Some(icons::FOLDER), move || files::show_in_explorer(&t));
                }
                if n > 0 {
                    m.separator();
                    let wins: Vec<isize> = it.windows.iter().map(|w| w.hwnd.0 as isize).collect();
                    m.item(&if n > 1 { format!("Close all {n} windows") } else { "Close window".into() }, Some(icons::CLOSE), move || {
                        for h in wins { let _ = PostMessageW(HWND(h as _), WM_SYSCOMMAND, WPARAM(SC_CLOSE as usize), LPARAM(0)); }
                    });
                }
            }
            Kind::Stack => {
                let Some(folder) = it.folder.clone() else { return };
                // Counted if the folder answers in a moment (a network folder or a sleeping disk may not).
                let f2 = folder.clone();
                let count = crate::sys::work::run_brief(150, move || files::count_items(&f2), |_| {});
                let downloads = it.key == "downloads";
                let sf = stack_of(&st, &it.key).cloned();
                let note = match count { Some(1) => "1 item".into(), Some(n) => format!("{n} items"), None => String::new() };
                m.header_tile(None, Some(icons::FOLDER), &it.name, &note, None);
                m.separator();
                let f2 = folder.clone();
                m.item(&format!("Open {}", it.name), Some(icons::OPEN), move || files::launch(&f2, None));
                m.separator();
                // The stack's own settings: Downloads has its own, the others are in `stacks`.
                let set = move |f: &dyn Fn(&mut String, &mut String, &mut String)| {
                    let p = sf.as_ref().map(|x| x.path.clone());
                    change_settings(|s| {
                        if downloads { f(&mut s.downloads_view, &mut s.downloads_icon, &mut s.downloads_sort); }
                        else if let Some(x) = s.stacks.iter_mut().find(|x| Some(&x.path) == p.as_ref()) { f(&mut x.view, &mut x.icon, &mut x.sort); }
                    });
                };
                let set = std::rc::Rc::new(set);
                m.heading("View as");
                let view = view_of(&st, &it.key);
                for (key, label) in [("fan", "Fan"), ("grid", "Grid"), ("list", "List")] {
                    let set = set.clone();
                    m.choice(label, view == key, move || set(&|v, _, _| *v = key.into()));
                }
                m.separator();
                m.heading("Dock icon");
                let shows = icon_of(&st, &it.key);
                for (key, label) in [("folder", "Folder"), ("newest", "Newest file")] {
                    let set = set.clone();
                    m.choice(label, shows == key, move || {
                        set(&|_, i, _| *i = key.into());
                        with_dock(id, |d| d.check_newest());
                        sync_others(id);
                    });
                }
                m.separator();
                m.heading("Sort by");
                let sort = super::items::sort_of(&st, &it.key);
                for (key, label) in [("date", "Date added"), ("name", "Name"), ("kind", "Kind")] {
                    let set = set.clone();
                    m.choice(label, sort == key, move || set(&|_, _, o| *o = key.into()));
                }
                let sf = stack_of(&st, &it.key).cloned();
                if sf.is_some() || downloads {
                    m.separator();
                    m.item("Remove from Dock", Some(icons::CLOSE), move || {
                        change_settings(|s| {
                            if downloads { s.dock_downloads = false; }
                            else if let Some(x) = &sf { s.stacks.retain(|y| y != x); }
                            s.pinned.retain(|p| !(p.stack && if downloads { p.path == PinnedApp::DOWNLOADS_PATH } else { sf.as_ref().map(|x| files::same_path(&p.path, &x.path)).unwrap_or(false) }));
                        });
                        with_dock(id, |d| { d.items_key.clear(); d.on_hub_changed(); });
                        sync_others(id);
                    }).note(if downloads { "Settings \u{2192} Dock brings it back" } else { "The folder itself stays where it is" });
                }
            }
            Kind::Trash => {
                // Asking the Recycle Bin wakes every drive: a sleeping one may take seconds, so only a moment's wait.
                let (items, bytes) = crate::sys::work::run_brief(200, files::recycle_bin_info, |_| {}).unwrap_or((-1, 0));
                let note = if items < 0 { String::new() } else if items == 0 { "Empty".into() }
                    else { format!("{} · {}", if items == 1 { "1 item".into() } else { format!("{items} items") }, files::format_size(bytes)) };
                match icon {
                    Some(i) => m.header_icon(i, "Recycle Bin", &note),
                    None => m.header_tile(Some(Rgba(0xE2, 0xE8, 0xF0, 255)), Some(icons::TRASH), "Recycle Bin", &note, Some(Rgba(0x33, 0x41, 0x55, 255))),
                }
                m.separator();
                m.item("Open Recycle Bin", Some(icons::OPEN), || files::launch("shell:RecycleBinFolder", None));
                m.separator();
                let any = items != 0;
                m.item("Empty Recycle Bin\u{2026}", Some(icons::TRASH), move || { files::empty_recycle_bin(); with_dock(id, |d| d.check_bin()); })
                    .note(if any { "Asks first. Files can\u{2019}t be brought back." } else { "Nothing to empty" }).danger().enabled(any);
            }
            Kind::Separator => return,
        }
        let Some((cx, edge)) = self.anchor(key) else { return };
        self.menu_open = true;
        self.menu_item = Some(key.to_string());
        let h = m.open(cx, edge, At::Above);
        h.on_closed(move || with_dock(id, |d| { d.menu_open = false; d.menu_item = None; d.update_hidden(); d.kick(); }));
        self.kick();
    }
}
