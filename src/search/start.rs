//! BarDock's own Start (StartMenu.cs): the bar's Start button opens a short menu like the Apple menu (this PC,
//! settings, recent items, power), and with "Menu + launcher" a lone press of the Windows key opens a launcher with
//! a search box, the dock's pinned apps and recent files. With "Windows Start" the button opens Windows' Start.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use windows::core::{HSTRING, PWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::gfx::{Icon, Rgba, TextStyle, Weight};
use crate::settings::PinnedApp;
use crate::ui::edit::{mid, Edit, EditStyle};
use crate::ui::menu::{icons, At, Content, Menu, MenuHandle};
use crate::ui::Ui;
use crate::win::{GetDateFormatEx, GetLocaleInfoEx, GetMonitorInfoW, GetTimeFormatEx, GetWindowRect, MonitorFromPoint, MonitorFromRect, SendInput, UnhookWindowsHookEx};

thread_local! {
    static MENU: RefCell<Option<(u64, MenuHandle)>> = const { RefCell::new(None) };
    static MENU_CLOSED_AT: Cell<Option<Instant>> = const { Cell::new(None) };
    static LAUNCHER: RefCell<Option<(u64, MenuHandle)>> = const { RefCell::new(None) };
    static SERIAL: Cell<u64> = const { Cell::new(0) };
    static LAUNCHER_CLOSED_AT: Cell<Option<Instant>> = const { Cell::new(None) };
    /// Where the last card hung from (screen pixels), for the Windows key, which has no button to hang from.
    static ANCHOR: Cell<Option<(i32, i32)>> = const { Cell::new(None) };
    static ICONS: RefCell<HashMap<(String, i32), Option<Rc<Icon>>>> = RefCell::new(HashMap::new());
    /// The recent files as last read, for when reading them takes too long (a share that doesn't answer).
    static RECENT: RefCell<(Option<SystemTime>, Vec<RecentFile>)> = const { RefCell::new((None, Vec::new())) };
}

/// The bar's Start button was clicked (`anchor`: the button, screen pixels). Opens BarDock's menu under it (or closes
/// it), or Windows' Start when that's the setting. The card hangs 9 DIPs below the button (6 below the floating bar).
pub fn start_menu(anchor: RECT) {
    let s = crate::ui::settings();
    if s.start_button == "windows" { send_keys(&[VK_LWIN]); return; }
    let (x, y) = card_anchor(Some(anchor));
    toggle_menu(x, y);
}

/// The launcher (what a lone Windows key opens with "Menu + launcher"), or close it.
pub fn start_launcher() {
    let (x, y) = ANCHOR.with(|a| a.get()).unwrap_or_else(|| card_anchor(None));
    toggle_launcher(x, y);
}

pub fn launcher_open() -> bool { LAUNCHER.with(|l| l.borrow().as_ref().map(|h| h.1.is_open()).unwrap_or(false)) }

/// Where cards from the Start button hang: 40 DIPs in from the screen's left, 9 below the button (TopBar's
/// CardAnchor). Without a button: the main screen's top bar.
fn card_anchor(button: Option<RECT>) -> (i32, i32) {
    let mon = match button {
        Some(r) => MonitorFromRect(&r, MONITOR_DEFAULTTONEAREST),
        None => MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY),
    };
    let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    let _ = GetMonitorInfoW(mon, &mut mi);
    let m = mi.rcMonitor;
    let scale = crate::ui::scale_at(m.left + 1, m.top + 1);
    let x = m.left + (40.0 * scale).round() as i32;
    let y = match button {
        Some(r) => r.bottom + (9.0 * scale).round() as i32,
        None => m.top + (41.0 * scale).round() as i32,
    };
    ANCHOR.with(|a| a.set(Some((x, y))));
    (x, y)
}

/// Remember the card that's open in `slot`; when it closes (and nothing newer took the slot), note the time.
fn keep(slot: &'static std::thread::LocalKey<RefCell<Option<(u64, MenuHandle)>>>, closed_at: &'static std::thread::LocalKey<Cell<Option<Instant>>>, h: MenuHandle) {
    let n = SERIAL.with(|s| { s.set(s.get() + 1); s.get() });
    h.on_closed(move || {
        let same = slot.with(|m| m.borrow().as_ref().map(|c| c.0 == n).unwrap_or(false));
        if same { slot.with(|m| *m.borrow_mut() = None); closed_at.with(|c| c.set(Some(Instant::now()))); }
    });
    slot.with(|m| *m.borrow_mut() = Some((n, h)));
}

fn open_one(slot: &'static std::thread::LocalKey<RefCell<Option<(u64, MenuHandle)>>>) -> Option<MenuHandle> {
    slot.with(|m| m.borrow().as_ref().map(|c| c.1.clone())).filter(|h| h.is_open())
}

fn recently(at: &'static std::thread::LocalKey<Cell<Option<Instant>>>, ms: u128) -> bool {
    at.with(|c| c.get()).map(|t| t.elapsed().as_millis() < ms).unwrap_or(false)
}

// ───────────────────────── A: the menu ─────────────────────────

fn toggle_menu(x: i32, y: i32) {
    if let Some(h) = open_one(&MENU) { h.close(); return; }
    // The click that just closed it was on the button: leave it closed.
    if recently(&MENU_CLOSED_AT, 350) { return; }
    let mut m = Menu::with_width(250.0);
    m.item("About this PC", None, || open_uri("ms-settings:about"));
    m.separator();
    m.item("Settings…", None, || open_uri("ms-settings:")).key("Win+I");
    m.item("Microsoft Store…", None, || open_uri("ms-windows-store:"));
    m.separator();
    m.sub("Recent items", None, fill_recent).sub_width(270.0);
    m.separator();
    m.item("Force quit…", None, || super::launch("taskmgr.exe", None, false)).key("Ctrl+Shift+Esc");
    m.separator();
    power_items(&mut m, x, y);
    keep(&MENU, &MENU_CLOSED_AT, m.open(x, y, At::Below));
}

fn power_items(m: &mut Menu, x: i32, y: i32) {
    m.item("Sleep", None, sleep);
    m.item("Restart…", None, move || confirm(x, y, "Restart now?", "Apps that are open will close.", "Restart", || shutdown("/r")));
    m.item("Shut down…", None, move || confirm(x, y, "Shut down now?", "Apps that are open will close.", "Shut down", || shutdown("/s")));
    m.separator();
    // SAFETY: LockWorkStation takes nothing and only starts the lock.
    m.item("Lock screen", None, || unsafe { let _ = windows::Win32::System::Shutdown::LockWorkStation(); }).key("Win+L");
    let who = format!("Sign out of {}?", account_name());
    m.item("Sign out…", None, move || confirm(x, y, &who, "Apps that are open will close.", "Sign out", sign_out));
}

/// A small card asking before something that closes every app.
fn confirm(x: i32, y: i32, title: &str, note: &str, action: &str, act: fn()) {
    let mut m = Menu::with_width(250.0);
    m.header_tile(None, Some(icons::POWER), title, note, None);
    m.separator();
    m.item(action, None, act).danger();
    m.item("Cancel", None, || ());
    m.open(x, y, At::Below);
}

fn fill_recent(m: &mut Menu) {
    let s = crate::ui::settings();
    let cleared = s.recent_cleared_at.as_deref().and_then(parse_date_time);
    let apps: Vec<PinnedApp> = if s.dock_recent { s.recent_apps.iter().take(3).cloned().collect() } else { Vec::new() };
    if !apps.is_empty() {
        m.heading("Apps");
        for a in apps.iter().cloned() {
            m.image_item(&a.name, icon_sync(&a.path, 32), move || super::launch(&a.path, a.args.as_deref(), false));
        }
    }
    let docs = recent_quick(6, cleared, 32);
    let any = !apps.is_empty() || !docs.is_empty();
    m.heading("Documents");
    if docs.is_empty() { m.item("Nothing yet", None, || ()).enabled(false); }
    for (d, icon) in docs {
        let target = d.target.clone();
        m.image_item(&d.name, icon, move || super::launch(&target, None, false));
    }
    m.separator();
    m.item("Clear menu", None, clear_recent).enabled(any);
}

/// Only hides what's there now; Windows' own recent list is left alone.
fn clear_recent() {
    let mut s = (*crate::ui::settings()).clone();
    s.recent_cleared_at = Some(now_dotnet());
    s.recent_apps.clear();
    s.save();
    crate::ui::set_settings(Rc::new(s));
    crate::prefs::changed();
}

// ───────────────────────── power ─────────────────────────

fn sleep() {
    // A moment first, so the menu is gone and the click is done before the PC sleeps.
    // SAFETY: plain flags; GetLastError is read right after the failed call on the same thread.
    crate::ui::after(400, || unsafe {
        if !windows::Win32::System::Power::SetSuspendState(false, false, false).as_bool() {
            crate::log(&format!("sleep: {}", GetLastError().0));
        }
    });
}

fn shutdown(how: &str) {
    use std::os::windows::process::CommandExt;
    let r = std::process::Command::new("shutdown.exe").args([how, "/t", "0"]).creation_flags(0x0800_0000 /* CREATE_NO_WINDOW */).spawn();
    if let Err(e) = r { crate::log(&format!("shutdown: {e}")); }
}

fn sign_out() {
    use windows::Win32::System::Shutdown::*;
    // SAFETY: plain flags, no pointers; Windows asks the apps to close and signs out.
    unsafe { let _ = ExitWindowsEx(EWX_LOGOFF, SHUTDOWN_REASON(0)); }
}

/// The account's display name ("Alex Smith"), or its user name.
pub fn account_name() -> String {
    use windows::Win32::Security::Authentication::Identity::*;
    // SAFETY: `size` starts as buf's length in u16s, so Windows writes at most that much, then sets it to the
    // count it wrote (without the null), which is what's read.
    unsafe {
        let mut buf = [0u16; 256];
        let mut size = buf.len() as u32;
        if GetUserNameExW(NameDisplay, PWSTR(buf.as_mut_ptr()), &mut size).as_bool() && size > 0 {
            return String::from_utf16_lossy(&buf[..size as usize]);
        }
    }
    std::env::var("USERNAME").unwrap_or_default()
}

fn open_uri(uri: &str) {
    let uri = uri.to_string();
    super::launch::in_background(move || {
        if let Err(e) = super::launch::shell_execute(None, &uri, "", "") { crate::log(&format!("open {uri}: {e}")); }
    });
}

/// Press and release keys (Native.SendKeys): all down in order, then up in reverse.
fn send_keys(keys: &[VIRTUAL_KEY]) {
    let mut v: Vec<INPUT> = keys.iter().map(|&k| key_input(k, false)).collect();
    v.extend(keys.iter().rev().map(|&k| key_input(k, true)));
    SendInput(&v);
}

fn key_input(vk: VIRTUAL_KEY, up: bool) -> INPUT {
    let ext = matches!(vk, VK_LWIN | VK_RWIN);
    let mut flags = if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) };
    if ext && up { flags |= KEYEVENTF_EXTENDEDKEY; }
    INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, wScan: 0, dwFlags: flags, time: 0, dwExtraInfo: 0 } } }
}

/// An icon now (IconCache.Get), kept for next time.
fn icon_sync(path: &str, px: i32) -> Option<Rc<Icon>> {
    let key = (path.to_lowercase(), px);
    if let Some(v) = ICONS.with(|m| m.borrow().get(&key).cloned()) { return v; }
    let g = crate::ui::gfx();
    let icon = crate::icons::get(&g, path, px).map(Rc::new);
    ICONS.with(|m| m.borrow_mut().insert(key, icon.clone()));
    icon
}

// ───────────────────────── B: the launcher ─────────────────────────

fn toggle_launcher(x: i32, y: i32) {
    if let Some(h) = open_one(&LAUNCHER) { h.close(); return; }
    if recently(&LAUNCHER_CLOSED_AT, 250) { return; }
    let s = crate::ui::settings();
    let cleared = s.recent_cleared_at.as_deref().and_then(parse_date_time);
    let pins: Vec<PinnedApp> = s.pinned.iter().filter(|p| !p.stack).take(12).cloned().collect();
    let pin_icons = pins.iter().map(|p| icon_sync(&p.path, 64)).collect();
    let (files, file_icons) = recent_quick(4, cleared, 48).into_iter().unzip();
    let mut m = Menu::with_width(452.0);
    m.custom(Launcher {
        edit: Edit::new(""), focused: false, search: s.search, pins, pin_icons, files, file_icons,
        account: account_name(), anchor: (x, y),
    });
    keep(&LAUNCHER, &LAUNCHER_CLOSED_AT, m.open(x, y, At::Below));
}

struct Launcher {
    edit: Edit,
    focused: bool,
    search: bool,
    pins: Vec<PinnedApp>,
    pin_icons: Vec<Option<Rc<Icon>>>,
    files: Vec<RecentFile>,
    file_icons: Vec<Option<Rc<Icon>>>,
    account: String,
    anchor: (i32, i32),
}

const HINT: &str = "Search apps, files and settings";
const BOX_H: f32 = 38.0;
const FOOT_H: f32 = 30.0;

fn line_h(size: f32) -> f32 { crate::ui::gfx().text_with("Ag", &TextStyle { size, ..Default::default() }).height }

impl Launcher {
    fn cell_h() -> f32 { 1.0 + 8.0 + 36.0 + 5.0 + line_h(11.0) + 6.0 + 1.0 }
    fn file_h() -> f32 { 5.0 + (line_h(12.5) + line_h(11.0)).max(24.0) + 5.0 }
    fn heading_h() -> f32 { 14.0 + line_h(12.0).max(line_h(10.5)) + 6.0 }
    fn empty_h() -> f32 { 4.0 + line_h(12.0) + 8.0 }
}

impl Content for Launcher {
    fn height(&mut self, _w: f32) -> f32 {
        let rows = self.pins.len().div_ceil(6);
        let pins = if rows == 0 { Self::empty_h() } else { rows as f32 * Self::cell_h() };
        let files = if self.files.is_empty() { Self::empty_h() } else { self.files.len() as f32 * Self::file_h() };
        8.0 + BOX_H + Self::heading_h() + pins + Self::heading_h() + files + 8.0 + 1.0 + 8.0 + FOOT_H + 4.0 + 4.0
    }

    fn ui(&mut self, ui: &mut Ui, x0: f32, y0: f32, iw: f32, _h: f32, menu: &MenuHandle) {
        let t = crate::ui::theme();
        let (cx, cw) = (x0 + 10.0, iw - 20.0);
        let mut y = y0 + 8.0;
        let hover_bg = t.fg.alpha(0.10);
        let card = t.card_bg;

        // ── search ──
        let box_bg = t.fg.alpha(0.08);
        ui.c.fill_round(cx, y, cw, BOX_H, 10.0, box_bg);
        ui.c.stroke_round(cx, y, cw, BOX_H, 10.0, 1.0, t.fg.alpha(0.14));
        ui.icon(crate::theme::icons_data::SEARCH, cx + 12.0, y + (BOX_H - 16.0) / 2.0, 16.0, 1.9, t.sub);
        ui.c.ground(Some(blend(card, box_bg)));
        if !self.focused { self.edit.focus(ui, "launcher-box"); self.focused = true; }
        let mut st = EditStyle { size: 14.0, ..EditStyle::new(&t) };
        st.hint = if self.search || self.edit.is_empty() { Some(HINT.into()) } else { None };
        st.hint_dx = -st.inset;
        let fx = cx + 13.0 + 16.0 + 8.0;
        let r = self.edit.ui(ui, "launcher-box", fx, y + 1.0, cx + cw - 13.0 - fx, BOX_H - 2.0, &st);
        if r.changed && !self.edit.is_empty() && self.search {
            // Typing hands over to BarDock's search, with what was typed.
            let text = self.edit.text();
            menu.close();
            crate::ui::later(move || super::open_with(&text));
        }
        if r.enter && !self.search && !self.edit.is_empty() {
            let q = uri_escape(&self.edit.text());
            menu.close();
            crate::ui::later(move || open_uri(&format!("search-ms:query={q}")));
        }
        ui.c.ground(Some(card));
        y += BOX_H;

        // ── pinned apps ──
        if self.heading(ui, "Pinned", "All apps ›", cx, y, cw) {
            menu.close();
            crate::ui::later(|| send_keys(&[VK_LWIN]));
        }
        y += Self::heading_h();
        if self.pins.is_empty() {
            let tt = ui.text("Pin apps to the dock to see them here.", &TextStyle { size: 12.0, max_w: Some(cw - 12.0), ..Default::default() });
            ui.c.text(&tt, cx + 6.0, y + 4.0, t.sub);
            y += Self::empty_h();
        } else {
            let (colw, ch) = (cw / 6.0, Self::cell_h());
            for (i, p) in self.pins.iter().enumerate() {
                let (bx, by) = (cx + (i % 6) as f32 * colw + 1.0, y + (i / 6) as f32 * ch + 1.0);
                let (bw, bh) = (colw - 2.0, ch - 2.0);
                let hit = ui.hit(("pin", i), bx, by, bw, bh);
                ui.tip(&hit, p.name.as_str());
                if hit.hovered { ui.c.fill_round(bx, by, bw, bh, 10.0, hover_bg); }
                let ix = ui.snap(bx + (bw - 36.0) / 2.0);
                if let Some(Some(icon)) = self.pin_icons.get(i) { super::window::image_uniform(ui.c, icon, ix, by + 8.0, 36.0, 36.0); }
                ui.c.ground(Some(if hit.hovered { blend(card, hover_bg) } else { card }));
                let nt = ui.text(&p.name, &TextStyle { size: 11.0, max_w: Some(bw - 8.0), ..Default::default() });
                ui.c.text(&nt, ui.snap(bx + (bw - nt.width.min(bw - 8.0)) / 2.0), by + 8.0 + 36.0 + 5.0, t.fg);
                ui.c.ground(Some(card));
                if hit.clicked {
                    let (path, args) = (p.path.clone(), p.args.clone());
                    menu.close();
                    crate::ui::later(move || super::launch(&path, args.as_deref(), false));
                }
            }
            y += self.pins.len().div_ceil(6) as f32 * ch;
        }

        // ── recent files ──
        if self.heading(ui, "Recent files", "More ›", cx, y, cw) {
            menu.close();
            crate::ui::later(|| super::launch("shell:recent", None, false));
        }
        y += Self::heading_h();
        if self.files.is_empty() {
            let tt = ui.text("Files you open show here.", &TextStyle { size: 12.0, ..Default::default() });
            ui.c.text(&tt, cx + 6.0, y + 4.0, t.sub);
            y += Self::empty_h();
        } else {
            let fh = Self::file_h();
            for (i, f) in self.files.iter().enumerate() {
                let hit = ui.hit(("file", i), cx, y, cw, fh);
                if hit.hovered { ui.c.fill_round(cx, y, cw, fh, 8.0, hover_bg); }
                ui.c.ground(Some(if hit.hovered { blend(card, hover_bg) } else { card }));
                if let Some(Some(icon)) = self.file_icons.get(i) { super::window::image_uniform(ui.c, icon, cx + 8.0, ui.snap(y + (fh - 24.0) / 2.0), 24.0, 24.0); }
                let wt = ui.text(&when(f.when), &TextStyle { size: 11.0, ..Default::default() });
                let wx = ui.snap(cx + cw - 10.0 - wt.width);
                ui.c.text(&wt, wx, mid(ui, y, fh, wt.height), t.sub);
                let lx = cx + 8.0 + 24.0 + 10.0;
                let lw = (wx - 8.0 - lx).max(1.0);
                let nt = ui.text(&f.name, &TextStyle { size: 12.5, max_w: Some(lw), ..Default::default() });
                let dt = ui.text(&f.place, &TextStyle { size: 11.0, max_w: Some(lw), ..Default::default() });
                let ly = mid(ui, y, fh, nt.height + dt.height);
                ui.c.text(&nt, lx, ly, t.fg);
                ui.c.text(&dt, lx, ly + nt.height, t.sub);
                ui.c.ground(Some(card));
                if hit.clicked {
                    let target = f.target.clone();
                    menu.close();
                    crate::ui::later(move || super::launch(&target, None, false));
                }
                y += fh;
            }
        }

        // ── account and power ──
        y += 8.0;
        ui.c.fill_rect(cx, y, cw, 1.0, t.line);
        y += 1.0 + 8.0;
        let ay = y + (FOOT_H - 28.0) / 2.0;
        ui.c.fill_round(cx + 6.0, ay, 28.0, 28.0, 14.0, t.accent);
        let initial: String = self.account.chars().next().map(|c| c.to_uppercase().collect()).unwrap_or_else(|| "?".into());
        let it = ui.text(&initial, &TextStyle { size: 13.0, weight: Weight::Semibold, ..Default::default() });
        ui.c.text_on(&it, ui.snap(cx + 6.0 + (28.0 - it.width) / 2.0), ui.snap(ay + (28.0 - it.height) / 2.0), Rgba(255, 255, 255, 255), t.accent);
        let px = cx + cw - 30.0;
        let gx = px - 4.0 - 30.0;
        let wx = cx + 6.0 + 28.0 + 10.0;
        let wt = ui.text(&self.account, &TextStyle { size: 12.5, weight: Weight::Semibold, max_w: Some((gx - wx).max(1.0)), ..Default::default() });
        ui.c.text(&wt, wx, mid(ui, y, FOOT_H, wt.height), t.fg);
        if button(ui, "gear", icons::GEAR, "Settings", gx, y) {
            menu.close();
            crate::ui::later(|| open_uri("ms-settings:"));
        }
        if button(ui, "power", icons::POWER, "Power", px, y) {
            // Opens under the button, its right edge on the card's.
            let mut r = RECT::default();
            let _ = GetWindowRect(ui.st.hwnd, &mut r);
            let k = ui.scale;
            let (sx, sy) = (r.left + ((px + 30.0) * k).round() as i32, r.top + ((y + FOOT_H + 4.0) * k).round() as i32);
            let (ax, ay) = self.anchor;
            let parent = menu.clone();
            crate::ui::later(move || {
                let mut pm = Menu::with_width(200.0);
                power_items(&mut pm, ax, ay);
                pm.open_over(&parent, sx, sy, At::BelowRight);
            });
        }
        ui.c.ground(None);
    }
}

impl Launcher {
    /// A caption on the left and a link on the right (Heading); true when the link was clicked.
    fn heading(&self, ui: &mut Ui, text: &str, link: &str, cx: f32, y: f32, cw: f32) -> bool {
        let t = crate::ui::theme();
        let ct = ui.text(&text.to_uppercase(), &TextStyle { size: 10.5, weight: Weight::Semibold, ..Default::default() });
        let lt = ui.text(link, &TextStyle { size: 12.0, ..Default::default() });
        let row_h = ct.height.max(lt.height);
        let top = y + 14.0;
        ui.c.text(&ct, cx + 6.0, mid(ui, top, row_h, ct.height), t.sub);
        let lx = ui.snap(cx + cw - 6.0 - lt.width);
        let hit = ui.hit(("link", text), lx, top, lt.width, row_h);
        ui.c.text(&lt, lx, mid(ui, top, row_h, lt.height), if hit.hovered { t.fg } else { t.sub });
        hit.clicked
    }
}

/// A round button with a line icon and a tooltip (Ui.Button, 30 high); true when clicked.
fn button(ui: &mut Ui, key: &str, d: &str, tip: &str, x: f32, y: f32) -> bool {
    let t = crate::ui::theme();
    let hit = ui.hit(("button", key), x, y, 30.0, 30.0);
    ui.tip(&hit, tip);
    if hit.hovered { ui.c.fill_round(x, y, 30.0, 30.0, 15.0, t.fg.alpha(0.13)); }
    ui.icon(d, x + 7.0, y + 7.0, 16.0, 1.7, t.fg);
    hit.clicked
}

fn blend(under: Rgba, over: Rgba) -> Rgba {
    let a = over.3 as f32 / 255.0;
    let m = |u: u8, o: u8| (u as f32 * (1.0 - a) + o as f32 * a).round() as u8;
    Rgba(m(under.0, over.0), m(under.1, over.1), m(under.2, over.2), under.3.max(over.3))
}

/// Uri.EscapeDataString: everything but A–Z a–z 0–9 - _ . ~ as %XX of its UTF-8.
fn uri_escape(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') { out.push(b as char); } else { out.push_str(&format!("%{b:02X}")); }
    }
    out
}

// ───────────────────────── recent files ─────────────────────────

type Pixels = Option<(u32, u32, Vec<u8>)>;

/// The recent files with their icons (`px`), read off the UI thread: every one is a shortcut whose target is checked,
/// and a target on a share the PC can't reach takes Windows half a minute. When that takes more than a moment, the
/// list as last read (and its icons as far as they were loaded) is used, and the new one kept for next time.
fn recent_quick(count: usize, after: Option<SystemTime>, px: i32) -> Vec<(RecentFile, Option<Rc<Icon>>)> {
    let read = move || -> Vec<(RecentFile, Pixels)> {
        recent_files(6, after).into_iter().map(|f| { let p = crate::icons::shell_pixels(&f.link, px); (f, p) }).collect()
    };
    let keep = move |list: Vec<(RecentFile, Pixels)>| -> Vec<(RecentFile, Option<Rc<Icon>>)> {
        let g = crate::ui::gfx();
        let out: Vec<_> = list.into_iter().map(|(f, pixels)| {
            let key = (f.link.to_lowercase(), px);
            let icon = ICONS.with(|m| m.borrow().get(&key).cloned()).unwrap_or_else(|| {
                let i = pixels.and_then(|(w, h, b)| g.icon_from_bgra(w, h, &b)).map(Rc::new);
                ICONS.with(|m| m.borrow_mut().insert(key, i.clone()));
                i
            });
            (f, icon)
        }).collect();
        RECENT.with(|r| *r.borrow_mut() = (after, out.iter().map(|(f, _)| f.clone()).collect()));
        out
    };
    let late = move |list| { keep(list); };
    let list = match crate::sys::work::run_brief(300, read, late) {
        Some(list) => keep(list),
        None => {
            crate::log("start: the recent files took over 300 ms; showing them as last read");
            RECENT.with(|r| {
                let r = r.borrow();
                if r.0 != after { return Vec::new(); }
                r.1.iter().map(|f| (f.clone(), ICONS.with(|m| m.borrow().get(&(f.link.to_lowercase(), px)).cloned().flatten()))).collect()
            })
        }
    };
    list.into_iter().take(count).collect()
}

/// Windows' own list of recent files and folders (the shortcuts in the Recent folder).
#[derive(Clone)]
pub struct RecentFile { pub link: String, pub target: String, pub name: String, pub place: String, pub when: SystemTime }

/// The newest `count` that still exist, opened after `after`.
pub fn recent_files(count: usize, after: Option<SystemTime>) -> Vec<RecentFile> {
    let mut list = Vec::new();
    let dir = crate::settings::known_folder(&windows::Win32::UI::Shell::FOLDERID_Recent);
    let Ok(rd) = std::fs::read_dir(&dir) else { return list };
    let mut links: Vec<(SystemTime, std::path::PathBuf)> = rd
        .flatten()
        .filter(|e| e.path().extension().map(|x| x.eq_ignore_ascii_case("lnk")).unwrap_or(false))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    links.sort_by(|a, b| b.0.cmp(&a.0));
    let mut seen = std::collections::HashSet::new();
    for (when, path) in links.into_iter().take(count * 5) {
        if let Some(a) = after { if when <= a { break; } }
        let link = path.to_string_lossy().to_string();
        let Some(target) = super::target(&link).filter(|t| !t.is_empty()) else { continue };
        if !seen.insert(target.to_lowercase()) { continue; }
        let p = std::path::Path::new(&target);
        if !p.exists() { continue; }
        let trimmed = target.trim_end_matches('\\');
        let tp = std::path::Path::new(trimmed);
        let mut name = tp.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        if name.is_empty() { name = target.clone(); }
        let place = tp.parent().and_then(|d| d.file_name()).map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        list.push(RecentFile { link, target, name, place, when });
        if list.len() >= count { break; }
    }
    list
}

// ───────────────────────── dates ─────────────────────────

const EPOCH_TICKS: i64 = 116_444_736_000_000_000; // 1601 → 1970 in 100 ns ticks

fn ticks_of(t: SystemTime) -> i64 {
    match t.duration_since(UNIX_EPOCH) {
        Ok(d) => EPOCH_TICKS + (d.as_nanos() / 100) as i64,
        Err(e) => EPOCH_TICKS - (e.duration().as_nanos() / 100) as i64,
    }
}
fn time_of(ticks: i64) -> SystemTime {
    let d = ticks - EPOCH_TICKS;
    if d >= 0 { UNIX_EPOCH + Duration::from_nanos(d as u64 * 100) } else { UNIX_EPOCH - Duration::from_nanos((-d) as u64 * 100) }
}
fn ft(ticks: i64) -> FILETIME { FILETIME { dwLowDateTime: ticks as u32, dwHighDateTime: (ticks >> 32) as u32 } }
fn ticks_ft(f: &FILETIME) -> i64 { ((f.dwHighDateTime as i64) << 32) | f.dwLowDateTime as i64 }

/// A UTC moment as local wall-clock time.
fn local(t: SystemTime) -> SYSTEMTIME {
    use windows::Win32::System::Time::*;
    // SAFETY: every argument is a reference to a local, alive for the calls; no time zone means the current one.
    unsafe {
        let mut utc = SYSTEMTIME::default();
        let _ = FileTimeToSystemTime(&ft(ticks_of(t)), &mut utc);
        let mut loc = SYSTEMTIME::default();
        let _ = SystemTimeToTzSpecificLocalTime(None, &utc, &mut loc);
        loc
    }
}
fn st_ticks(s: &SYSTEMTIME) -> i64 {
    let mut f = FILETIME::default();
    // SAFETY: reads the borrowed SYSTEMTIME and writes the local FILETIME `f`.
    unsafe { let _ = windows::Win32::System::Time::SystemTimeToFileTime(s, &mut f); }
    ticks_ft(&f)
}

/// Now as .NET's DateTime.Now serializes: "2026-05-01T09:30:00.1234567+02:00".
fn now_dotnet() -> String {
    let now = SystemTime::now();
    let ticks = ticks_of(now);
    let l = local(now);
    let offset_min = ((st_ticks(&l) - (ticks - ticks % 10_000)) as f64 / 600_000_000.0).round() as i64;
    let frac = ticks % 10_000_000;
    let (sign, o) = if offset_min < 0 { ('-', -offset_min) } else { ('+', offset_min) };
    format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:07}{}{:02}:{:02}", l.wYear, l.wMonth, l.wDay, l.wHour, l.wMinute, l.wSecond, frac, sign, o / 60, o % 60)
}

/// A .NET DateTime as text ("2026-05-01T09:30:00.1234567+02:00", "…Z", or no offset: local time).
pub fn parse_date_time(s: &str) -> Option<SystemTime> {
    let s = s.trim();
    let (date, rest) = s.split_once('T')?;
    let mut d = date.split('-').map(|p| p.parse::<u16>().ok());
    let (y, mo, da) = (d.next()??, d.next()??, d.next()??);
    let (clock, offset): (&str, Option<i64>) = if let Some(c) = rest.strip_suffix('Z') {
        (c, Some(0))
    } else if let Some(i) = rest.rfind(['+', '-']) {
        let (c, o) = rest.split_at(i);
        let sign = if o.starts_with('-') { -1 } else { 1 };
        let (oh, om) = o[1..].split_once(':').unwrap_or((&o[1..], "0"));
        (c, Some(sign * (oh.parse::<i64>().ok()? * 60 + om.parse::<i64>().ok()?)))
    } else { (rest, None) };
    let (hms, frac) = clock.split_once('.').unwrap_or((clock, ""));
    let mut h = hms.split(':').map(|p| p.parse::<u16>().ok());
    let (hh, mm, ss) = (h.next()??, h.next()??, h.next().flatten().unwrap_or(0));
    let frac_ticks: i64 = if frac.is_empty() { 0 } else { format!("{:0<7}", &frac[..frac.len().min(7)]).parse().ok()? };
    let st = SYSTEMTIME { wYear: y, wMonth: mo, wDay: da, wHour: hh, wMinute: mm, wSecond: ss, ..Default::default() };
    let wall = st_ticks(&st);
    if wall == 0 { return None; }
    let utc = match offset {
        Some(m) => wall - m * 600_000_000,
        // SAFETY: reads the local `st` and writes the local `u`; no time zone means the current one.
        None => unsafe {
            let mut u = SYSTEMTIME::default();
            if windows::Win32::System::Time::TzSpecificLocalTimeToSystemTime(None, &st, &mut u).is_err() { return None; }
            st_ticks(&u)
        },
    };
    Some(time_of(utc + frac_ticks))
}

/// Days since 1970 of a calendar date.
fn day_number(y: i32, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y } as i64;
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m as i64 + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// "14:05" today, "Yesterday", "Monday" this week, else "3 Dec" (StartMenu.When).
fn when(t: SystemTime) -> String {
    let (a, n) = (local(t), local(SystemTime::now()));
    let days = day_number(n.wYear as i32, n.wMonth as u32, n.wDay as u32) - day_number(a.wYear as i32, a.wMonth as u32, a.wDay as u32);
    if days <= 0 { return format_time(&a); }
    if days == 1 { return "Yesterday".into(); }
    if days <= 6 { return format_date(&a, "dddd"); }
    format_date(&a, "d MMM")
}

fn format_date(st: &SYSTEMTIME, pattern: &str) -> String {
    use windows::Win32::Globalization::ENUM_DATE_FORMATS_FLAGS;
    let mut buf = [0u16; 80];
    let f = HSTRING::from(pattern);
    let n = GetDateFormatEx(None, ENUM_DATE_FORMATS_FLAGS(0), Some(st), Some(&f), Some(&mut buf));
    if n > 1 { String::from_utf16_lossy(&buf[..n as usize - 1]) } else { String::new() }
}

/// .NET's "t": the user's short time pattern.
fn format_time(st: &SYSTEMTIME) -> String {
    use windows::Win32::Globalization::{LOCALE_SSHORTTIME, TIME_FORMAT_FLAGS};
    let mut pat = [0u16; 80];
    let n = GetLocaleInfoEx(None, LOCALE_SSHORTTIME, Some(&mut pat));
    let fmt = (n > 1).then(|| HSTRING::from(String::from_utf16_lossy(&pat[..n as usize - 1])));
    let mut buf = [0u16; 80];
    let n = GetTimeFormatEx(None, TIME_FORMAT_FLAGS(0), Some(st), fmt.as_ref(), Some(&mut buf));
    if n > 1 { String::from_utf16_lossy(&buf[..n as usize - 1]) } else { format!("{:02}:{:02}", st.wHour, st.wMinute) }
}

// ───────────────────────── the Windows key ─────────────────────────

thread_local! {
    static KEY_HOOK: Cell<Option<HHOOK>> = const { Cell::new(None) };
    static WIN_DOWN: Cell<bool> = const { Cell::new(false) };
    static COMBO: Cell<bool> = const { Cell::new(false) };
}

/// Take the Windows key for the launcher (or give it back), to match the setting (App.ApplyStartKey).
pub fn apply_start_key() {
    let on = crate::ui::settings().start_button == "launcher";
    let hook = KEY_HOOK.with(|h| h.get());
    // SAFETY: key_proc has the LowLevelKeyboardProc signature and lives for the whole program; the HHOOK we
    // unhook is the one SetWindowsHookExW gave us, kept in this thread's KEY_HOOK and cleared right after.
    unsafe {
        if on && hook.is_none() {
            let inst = windows::Win32::System::LibraryLoader::GetModuleHandleW(None).ok().map(|m| HINSTANCE(m.0));
            match SetWindowsHookExW(WH_KEYBOARD_LL, Some(key_proc), inst.unwrap_or_default(), 0) {
                Ok(h) => KEY_HOOK.with(|k| k.set(Some(h))),
                Err(e) => crate::log(&format!("start key: hook failed {e}")),
            }
        } else if !on {
            if let Some(h) = hook { let _ = UnhookWindowsHookEx(h); KEY_HOOK.with(|k| k.set(None)); }
        }
    }
}

/// With "Menu + launcher", a press of the Windows key on its own opens BarDock's launcher instead of Start. Win plus
/// any other key (Win+E, Win+L, Win+Shift+S…) still goes to Windows. The key's release is held back and replaced by
/// an unused key and a release, so Windows sees a combination and doesn't open Start.
unsafe extern "system" fn key_proc(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code >= 0 {
        // SAFETY: a WH_KEYBOARD_LL hook with code >= 0: lParam points to the KBDLLHOOKSTRUCT Windows made for this
        // call, alive until we return.
        let k = unsafe { &*(lp.0 as *const KBDLLHOOKSTRUCT) };
        let msg = wp.0 as u32;
        let down = msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN;
        let up = msg == WM_KEYUP || msg == WM_SYSKEYUP;
        let win = k.vkCode == VK_LWIN.0 as u32 || k.vkCode == VK_RWIN.0 as u32;
        // SAFETY: passes on exactly the arguments Windows gave this hook.
        if (k.flags.0 & LLKHF_INJECTED.0) != 0 { return unsafe { CallNextHookEx(None, code, wp, lp) }; }
        if win && down {
            if !WIN_DOWN.with(|w| w.get()) { WIN_DOWN.with(|w| w.set(true)); COMBO.with(|c| c.set(false)); }
        } else if down && WIN_DOWN.with(|w| w.get()) {
            COMBO.with(|c| c.set(true));
        } else if win && up && WIN_DOWN.with(|w| w.get()) {
            WIN_DOWN.with(|w| w.set(false));
            if !COMBO.with(|c| c.get()) {
                // Windows would open Start now: show it a combination instead, then open ours.
                const VK_MASK: VIRTUAL_KEY = VIRTUAL_KEY(0xE8); // unassigned, does nothing
                let inputs = [key_input(VK_MASK, false), key_input(VK_MASK, true), key_input(VIRTUAL_KEY(k.vkCode as u16), true)];
                SendInput(&inputs);
                // A timer wakes the message loop (a hook isn't a message).
                crate::ui::after(1, start_launcher);
                return LRESULT(1);
            }
        }
    }
    // SAFETY: passes on exactly the arguments Windows gave this hook.
    unsafe { CallNextHookEx(None, code, wp, lp) }
}
