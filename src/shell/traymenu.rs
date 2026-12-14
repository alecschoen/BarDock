//! Shows a background app's own menu in BarDock's glass style (TrayMenu.cs).
//!
//! Most tray menus are ordinary Windows menus. When one opens, it's moved out of sight, its items are read, it's
//! closed, and the same items are shown in a glass menu. When you pick one, the app's menu is opened again out of
//! sight and that item is chosen in it, so the app does exactly what its own menu would do.
//!
//! Menus an app draws itself (OneDrive, Steam and others) can't be read: those stay as they are, and are only
//! moved below the bar. So are Windows menus whose items are drawn by the app (no text to read).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use windows::Win32::Foundation::*;
use windows::Win32::UI::Accessibility::HWINEVENTHOOK;
use windows::Win32::UI::WindowsAndMessaging::*;

use super::trayhost::{Button, Target};
use crate::gfx::Icon;
use crate::ui::menu::{icons, At, Menu};
use crate::win::{GetMenuItemCount, GetWindowRect, PostMessageW, SetWinEventHook, SetWindowPos, UnhookWinEvent};

const EVENT_SYSTEM_MENUPOPUPSTART_: u32 = 0x0006;
const MN_GETHMENU: u32 = 0x01E1;
const MN_SELECTITEM: u32 = 0x01E5;
const VK_RETURN_: usize = 0x0D;
const VK_ESCAPE_: usize = 0x1B;
const VK_RIGHT_: usize = 0x27;

/// One item of an app's menu, as read.
#[derive(Clone, Default, Debug)]
struct Entry { text: String, key: String, separator: bool, disabled: bool, checked: bool, position: usize, sub: Option<Vec<Entry>> }

/// Picking: the path of positions to choose once the app's menu is open again.
struct Pick { path: Vec<usize>, text: Vec<String>, depth: usize }

struct TrayMenu {
    target: Target,
    icon: Option<Rc<Icon>>,
    name: String,
    button: Button,
    /// Sends the click to the app again.
    click: Rc<dyn Fn()>,
    scale: f32,
    anchor_x: i32,
    edge_y: i32,
    bar_bottom: i32,
    hook: Cell<Option<HWINEVENTHOOK>>,
    timeout: Cell<usize>,
    pick: RefCell<Option<Pick>>,
}

thread_local! {
    static ACTIVE: RefCell<Option<Rc<TrayMenu>>> = const { RefCell::new(None) };
}

fn active() -> Option<Rc<TrayMenu>> { ACTIVE.with(|a| a.borrow().clone()) }

/// Send a click to a tray icon and, if the app answers with a Windows menu, show it as a glass menu instead.
/// `click` sends the click; it's used again when an item is picked.
#[allow(clippy::too_many_arguments)]
pub fn click(target: Target, icon: Option<Rc<Icon>>, name: &str, button: Button, click: Rc<dyn Fn()>, scale: f32, anchor_x: i32, edge_y: i32, bar_bottom: i32) {
    if let Some(a) = active() { a.stop(); }
    let m = Rc::new(TrayMenu {
        target, icon, name: name.to_string(), button, click: click.clone(), scale, anchor_x, edge_y, bar_bottom,
        hook: Cell::new(None), timeout: Cell::new(0), pick: RefCell::new(None),
    });
    ACTIVE.with(|a| *a.borrow_mut() = Some(m.clone()));
    m.listen();
    click();
}

impl TrayMenu {
    fn listen(self: &Rc<Self>) {
        let pid = self.target.pid();
        if pid == 0 { crate::log(&format!("tray menu: no process for {}", self.name)); return; }
        if let Some(h) = self.hook.take() { let _ = UnhookWinEvent(h); }
        let hook = SetWinEventHook(EVENT_SYSTEM_MENUPOPUPSTART_, EVENT_SYSTEM_MENUPOPUPSTART_, None, Some(on_popup), pid, 0, 0);
        if !hook.is_invalid() { self.hook.set(Some(hook)); }
        crate::log(&format!("tray menu: watching {} (pid {pid}, picking {})", self.name, self.pick.borrow().is_some()));
        crate::ui::cancel_after(self.timeout.get());
        let me = Rc::downgrade(self);
        self.timeout.set(crate::ui::after(1500, move || {
            let Some(me) = me.upgrade() else { return };
            me.timeout.set(0);
            if me.hook.get().is_some() { crate::log("tray menu: no Windows menu came"); }
            *me.pick.borrow_mut() = None;
            me.stop();
        }));
    }

    fn stop(self: &Rc<Self>) {
        crate::ui::cancel_after(self.timeout.replace(0));
        if let Some(h) = self.hook.take() { let _ = UnhookWinEvent(h); }
        if self.pick.borrow().is_none() { forget(self); }
    }

    fn done(self: &Rc<Self>) {
        *self.pick.borrow_mut() = None;
        self.stop();
        forget(self);
    }

    // ───────────────────────── the glass menu ─────────────────────────

    fn show(self: &Rc<Self>, items: &[Entry]) {
        let mut m = Menu::new();
        match &self.icon {
            Some(i) => m.header_icon(i.clone(), &self.name, ""),
            None => m.header_tile(None, Some(icons::TRAY), &self.name, "", None),
        }
        m.separator();
        self.add(&mut m, items, &[], &[]);
        m.scale(self.scale);
        m.open(self.anchor_x, self.edge_y, At::Below);
    }

    fn add(self: &Rc<Self>, m: &mut Menu, items: &[Entry], path: &[usize], texts: &[String]) {
        let mut last_sep = true;
        for e in items {
            if e.separator { if !last_sep { m.separator(); } last_sep = true; continue; }
            last_sep = false;
            let p: Vec<usize> = path.iter().copied().chain([e.position]).collect();
            let tx: Vec<String> = texts.iter().cloned().chain([e.text.clone()]).collect();
            if let Some(sub) = &e.sub {
                // Submenus are shown in place, under their name.
                m.heading(&e.text);
                self.add(m, sub, &p, &tx);
                m.separator();
                last_sep = true;
                continue;
            }
            let me = self.clone();
            let act = move || me.start_pick(p, tx);
            // Some apps fake indenting with "   -   Item": show the item plainly (picking still uses the real text).
            let shown = match e.text.strip_prefix("- ").or_else(|| e.text.strip_prefix("– ")) { Some(s) => s.trim(), None => e.text.as_str() };
            if e.checked && !e.disabled { m.choice(shown, true, act); } else {
                let row = m.item(shown, e.checked.then_some(icons::CHECK), act);
                if !e.key.is_empty() { row.key(&e.key); }
                row.enabled(!e.disabled);
            }
        }
    }

    // ───────────────────────── picking ─────────────────────────

    /// Open the app's menu again, out of sight, and choose the item there.
    fn start_pick(self: &Rc<Self>, path: Vec<usize>, text: Vec<String>) {
        if let Some(a) = active() { a.stop(); }
        ACTIVE.with(|a| *a.borrow_mut() = Some(self.clone()));
        *self.pick.borrow_mut() = Some(Pick { path, text, depth: 0 });
        self.listen();
        (self.click)();
    }

    fn choose(self: &Rc<Self>, menu_wnd: HWND, hmenu: HMENU) {
        let step = {
            let pick = self.pick.borrow();
            let Some(p) = pick.as_ref() else { return };
            (p.path[p.depth], p.text[p.depth].clone(), p.depth < p.path.len() - 1)
        };
        let (mut pos, want, deeper) = step;
        // The menu may have changed since it was read: find the item by its name if it moved.
        if let Some(items) = (!hmenu.is_invalid()).then(|| read_flat(hmenu)).flatten() {
            if pos >= items.len() || items[pos] != want {
                match items.iter().position(|s| *s == want) {
                    Some(f) => pos = f,
                    None => { crate::log(&format!("tray menu: item gone: {want}")); key(menu_wnd, VK_ESCAPE_); self.done(); return; }
                }
            }
        }
        // SAFETY: plain values only (a position, no pointers); Windows checks the window handle. Half a second at most:
        // the menu is another app's.
        unsafe { let _ = SendMessageTimeoutW(menu_wnd, MN_SELECTITEM, WPARAM(pos), LPARAM(0), SMTO_ABORTIFHUNG, 500, None); }
        if deeper {
            if let Some(p) = self.pick.borrow_mut().as_mut() { p.depth += 1; }
            key(menu_wnd, VK_RIGHT_); // opens the submenu; its popup comes back here
            return;
        }
        key(menu_wnd, VK_RETURN_);
        self.done();
    }
}

fn forget(m: &Rc<TrayMenu>) {
    ACTIVE.with(|a| {
        let mut a = a.borrow_mut();
        if a.as_ref().is_some_and(|x| Rc::ptr_eq(x, m)) { *a = None; }
    });
}

fn key(menu_wnd: HWND, vk: usize) {
    let _ = PostMessageW(menu_wnd, WM_KEYDOWN, WPARAM(vk), LPARAM(0x00010001));
    let _ = PostMessageW(menu_wnd, WM_KEYUP, WPARAM(vk), LPARAM(0xC0010001u32 as i32 as isize));
}

unsafe extern "system" fn on_popup(_hook: HWINEVENTHOOK, _ev: u32, hwnd: HWND, _obj: i32, _child: i32, _thread: u32, _time: u32) {
    if hwnd.is_invalid() { return; }
    let Some(me) = active() else { return };
    let mut at = RECT::default();
    let _ = GetWindowRect(hwnd, &mut at);
    // Out of sight before it has faded in.
    let _ = SetWindowPos(hwnd, None, -32000, -32000, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
    // SAFETY: MN_GETHMENU takes no pointers and returns the popup's menu handle (or null), which is what HMENU wraps.
    // Half a second at most: the menu belongs to another app, which may be hanging.
    let mut r = 0usize;
    // SAFETY: as above; `r` is a local that outlives the call.
    let _ = unsafe { SendMessageTimeoutW(hwnd, MN_GETHMENU, WPARAM(0), LPARAM(0), SMTO_ABORTIFHUNG, 500, Some(&mut r)) };
    let hmenu = HMENU(r as *mut _);
    crate::log(&format!("tray menu: popup {:?} menu {:?} at {},{}", hwnd.0, hmenu.0, at.left, at.top));
    if me.pick.borrow().is_some() { me.choose(hwnd, hmenu); return; }
    me.stop();
    let items = if hmenu.is_invalid() { None } else { read(hmenu, 0) };
    match items {
        Some(items) if items.iter().any(|e| !e.separator) => {
            crate::log(&format!("tray menu: {} items read", items.len()));
            key(hwnd, VK_ESCAPE_);
            // Opened from the message loop, not from inside this Windows callback.
            super::later(move || me.show(&items));
        }
        _ => {
            // Can't be read (the app draws its items): show the app's own menu, below the bar.
            let y = if at.top < me.bar_bottom + 2 { me.bar_bottom + 4 } else { at.top };
            let _ = SetWindowPos(hwnd, None, at.left, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        }
    }
}

/// An item's type, state, submenu and text (None if it can't be read).
fn item_info(hmenu: HMENU, i: usize, full: bool) -> Option<(MENUITEMINFOW, String)> {
    let mut buf = [0u16; 1024];
    let mut mi = MENUITEMINFOW {
        cbSize: std::mem::size_of::<MENUITEMINFOW>() as u32,
        fMask: if full { MIIM_FTYPE | MIIM_STATE | MIIM_ID | MIIM_SUBMENU | MIIM_STRING } else { MIIM_FTYPE | MIIM_STRING },
        dwTypeData: windows::core::PWSTR(buf.as_mut_ptr()),
        cch: 1023,
        ..Default::default()
    };
    // SAFETY: dwTypeData points at `buf` (1024 wide chars) and cch says 1023, so the text and its terminator fit; `buf`
    // outlives the call. A stale menu handle just makes the call fail.
    unsafe { GetMenuItemInfoW(hmenu, i as u32, true, &mut mi) }.ok()?;
    let n = (mi.cch as usize).min(1023);
    let text = if n > 0 { String::from_utf16_lossy(&buf[..n]) } else { String::new() };
    mi.dwTypeData = windows::core::PWSTR::null();
    Some((mi, text))
}

/// Read a menu's items (and those of its submenus, two levels deep). None if any can't be read.
fn read(hmenu: HMENU, depth: usize) -> Option<Vec<Entry>> {
    let n = GetMenuItemCount(hmenu);
    if n <= 0 { return Some(Vec::new()); }
    let mut list = Vec::new();
    for i in 0..(n as usize).min(60) {
        let (mi, raw) = item_info(hmenu, i, true)?;
        let mut e = Entry { position: i, ..Default::default() };
        if mi.fType.contains(MFT_SEPARATOR) { e.separator = true; list.push(e); continue; }
        if raw.is_empty() { return None; } // drawn by the app, or a picture: can't show it faithfully
        let tab = raw.find('\t');
        e.text = clean(tab.map_or(raw.as_str(), |t| &raw[..t]));
        if e.text.is_empty() { continue; } // only spaces: nothing to show
        e.key = tab.map_or(String::new(), |t| clean(&raw[t + 1..]));
        e.disabled = (mi.fState.0 & 0x3) != 0; // MFS_GRAYED
        e.checked = (mi.fState.0 & 0x8) != 0; // MFS_CHECKED
        if !mi.hSubMenu.is_invalid() {
            if depth >= 2 { continue; }
            let sub = read(mi.hSubMenu, depth + 1)?;
            if sub.is_empty() { continue; } // filled in only when opened: leave it out
            e.sub = Some(sub);
        }
        list.push(e);
    }
    Some(list)
}

/// Just the names, by position ("" for separators and unreadable items).
fn read_flat(hmenu: HMENU) -> Option<Vec<String>> {
    let n = GetMenuItemCount(hmenu);
    if n < 0 { return None; }
    Some((0..n as usize).map(|i| match item_info(hmenu, i, false) {
        Some((mi, raw)) if !mi.fType.contains(MFT_SEPARATOR) && !raw.is_empty() => {
            clean(raw.find('\t').map_or(raw.as_str(), |t| &raw[..t]))
        }
        _ => String::new(),
    }).collect())
}

/// "&Open" → "Open", "Save && quit" → "Save & quit".
fn clean(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if c == '&' { if it.peek() == Some(&'&') { out.push('&'); it.next(); } continue; }
        out.push(c);
    }
    out.trim().to_string()
}
