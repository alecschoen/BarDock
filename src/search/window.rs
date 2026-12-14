//! The search box (Search.cs): one box for apps, settings, files and sums. A glass card in the middle of the main
//! screen, a little above centre. Type to filter, Up/Down to choose, Enter to open (or copy the answer), Esc to
//! close. It also closes when you click anywhere else or switch to another window.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Instant;

use windows::core::Interface;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows::Win32::UI::HiDpi::MDT_EFFECTIVE_DPI;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::gfx::{Canvas, Family, Icon, Rgba, TextStyle, Weight};
use crate::ui::edit::{mid, Edit, EditStyle};
use crate::ui::motion::{self, Level};
use crate::ui::{BlurShape, Ease, Opts, Panel, Ui, View, Visual};

use super::calc;
use super::sources::{self, FileSearch, Item, Kind};
use crate::win::{GetDpiForMonitor, GetForegroundWindow, GetKeyState, GetMonitorInfoW, MonitorFromPoint, PostMessageW, SetForegroundWindow, UnhookWindowsHookEx};

const CARD_W: f32 = 560.0;
/// Room around the card for its shadow.
const MARGIN: f32 = 28.0;
const RADIUS: f32 = 16.0;
const MAX_ROWS: usize = 8;
const TOP_H: f32 = 56.0;
const ROW_H: f32 = 40.0;
const HINT: &str = "Search apps, files and settings";

#[derive(Default)]
struct Inbox { files: Option<(u32, Vec<Item>)>, apps: bool, text: Option<String> }

thread_local! {
    static OPEN: RefCell<Option<(Panel, Rc<RefCell<Inbox>>)>> = const { RefCell::new(None) };
    static CLOSED_BY_CLICK_AT: Cell<Option<Instant>> = const { Cell::new(None) };
    static SELF_CLOSE: Cell<bool> = const { Cell::new(false) };
    static HOOK: Cell<Option<HHOOK>> = const { Cell::new(None) };
    /// The card on screen (pixels), for the click watcher.
    static CARD_PX: Cell<RECT> = const { Cell::new(RECT { left: 0, top: 0, right: 0, bottom: 0 }) };
}

fn current() -> Option<(Panel, Rc<RefCell<Inbox>>)> {
    OPEN.with(|o| o.borrow().as_ref().map(|(p, i)| (*p, i.clone()))).filter(|(p, _)| p.is_open())
}

pub fn is_open() -> bool { current().is_some() }

/// Open the search box, or close it if it's open.
pub fn toggle() {
    if let Some((p, _)) = current() { close_self(p); return; }
    // The click that just closed it may have been on the button that opens it: leave it closed.
    if CLOSED_BY_CLICK_AT.with(|c| c.get()).map(|t| t.elapsed().as_millis() < 400).unwrap_or(false) { return; }
    open(None);
}

/// Open the search with something already typed (the Start launcher hands over its box this way).
pub fn open_with(text: &str) {
    if let Some((p, inbox)) = current() {
        inbox.borrow_mut().text = Some(text.to_string());
        p.invalidate();
        return;
    }
    open(Some(text));
}

fn close_self(p: Panel) {
    SELF_CLOSE.with(|s| s.set(true));
    p.close();
    SELF_CLOSE.with(|s| s.set(false));
}

fn open(text: Option<&str>) {
    super::wake::init();
    // Centred across the main screen, its top about a fifth of the way down; it grows downwards.
    let (r, scale) = {
        let mon = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(mon, &mut mi);
        let (mut dx, mut dy) = (96u32, 96u32);
        let s = if GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy).is_ok() && dx > 0 { dx as f32 / 96.0 } else { 1.0 };
        (mi.rcMonitor, crate::ui::test_scale().unwrap_or(s))
    };
    let cwpx = (CARD_W * scale).round() as i32;
    let m = (MARGIN * scale).round() as i32;
    let card_x = r.left + (r.right - r.left - cwpx) / 2;
    let card_y = r.top + ((r.bottom - r.top) as f32 * 0.22).round() as i32;

    let inbox = Rc::new(RefCell::new(Inbox { text: text.map(|s| s.to_string()), ..Default::default() }));
    let mut edit = Edit::new("");
    if let Some(t) = text { edit.set_text(t); edit.set_caret(t.chars().count()); }
    let view = SearchView {
        inbox: inbox.clone(), edit, query: String::new(), gen: 0, file_gen_done: None, file_items: Vec::new(), files: FileSearch::new(),
        debounce: Rc::new(Cell::new(0)), lines: Vec::new(), entries: Vec::new(), sel: None, last_mouse: None, closing: false,
        shadow: None, blur: crate::ui::settings().blur, level: motion::current(), card_px: (card_x, card_y), first: true, apps_hooked: false,
    };
    let h = TOP_H + 2.0 + 2.0 * MARGIN;
    let Some(p) = Panel::open(view, Opts {
        x: card_x - m, y: card_y - m, w: CARD_W + 2.0 * MARGIN, h, activate: true, dismiss: true, title: "BarDock search".into(), ..Default::default()
    }) else { crate::log("search: the window didn't open"); return };
    OPEN.with(|o| *o.borrow_mut() = Some((p, inbox)));
    take_focus(p.0);
    hook(true);
}

/// The bar and dock never take the keyboard, so Windows may not hand it over on its own: ask, and if it refuses,
/// borrow the active window's input for a moment (Native.Activate).
fn take_focus(h: HWND) {
    // SAFETY: only window handles and thread ids go in (a closed window just makes the calls fail), and the input
    // queue borrowed from the foreground thread is detached again before leaving.
    unsafe {
        if SetForegroundWindow(h).as_bool() && GetForegroundWindow() == h { let _ = SetFocus(h); return; }
        let fg = GetForegroundWindow();
        let me = GetCurrentThreadId();
        let other = if fg.0.is_null() { 0 } else { GetWindowThreadProcessId(fg, None) };
        let attached = other != 0 && other != me && AttachThreadInput(me, other, true).as_bool();
        let _ = BringWindowToTop(h);
        let _ = SetForegroundWindow(h);
        if attached { let _ = AttachThreadInput(me, other, false); }
        if GetForegroundWindow() != h { SwitchToThisWindow(h, true); }
        let _ = SetFocus(h);
    }
}

/// A click anywhere but the card closes the search (the bar and dock don't take the keyboard, so clicking them
/// wouldn't on its own).
fn hook(on: bool) {
    // SAFETY: mouse_hook has the LowLevelMouseProc signature and lives for the whole program; the HHOOK we
    // unhook is the one SetWindowsHookExW gave us, taken out of this thread's HOOK so it's unhooked once.
    HOOK.with(|k| unsafe {
        if on && k.get().is_none() {
            let hinst = GetModuleHandleW(None).unwrap_or_default();
            k.set(SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_hook), HINSTANCE::from(hinst), 0).ok());
        } else if !on {
            if let Some(h) = k.take() { let _ = UnhookWindowsHookEx(h); }
        }
    });
}

unsafe extern "system" fn mouse_hook(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code >= 0 && matches!(wp.0 as u32, WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN) {
        // SAFETY: a WH_MOUSE_LL hook with code >= 0: lParam points to the MSLLHOOKSTRUCT Windows made for this call.
        let pt = unsafe { (*(lp.0 as *const MSLLHOOKSTRUCT)).pt };
        let r = CARD_PX.with(|c| c.get());
        let inside = pt.x >= r.left && pt.x < r.right && pt.y >= r.top && pt.y < r.bottom;
        if !inside {
            if let Some((p, _)) = current() {
                CLOSED_BY_CLICK_AT.with(|c| c.set(Some(Instant::now())));
                crate::ui::later(move || p.close());
                // Wake the message loop so `later` runs now.
                let _ = PostMessageW(p.0, WM_NULL, WPARAM(0), LPARAM(0));
            }
        }
    }
    // SAFETY: passes on exactly the arguments Windows gave this hook.
    unsafe { CallNextHookEx(None, code, wp, lp) }
}

// ───────────────────────── the view ─────────────────────────

enum Line { Caption(String), Sum(f64), Row(Item), Empty(String) }

struct SearchView {
    inbox: Rc<RefCell<Inbox>>,
    edit: Edit,
    query: String,
    gen: u32,
    file_gen_done: Option<u32>,
    file_items: Vec<Item>,
    files: FileSearch,
    debounce: Rc<Cell<usize>>,
    lines: Vec<Line>,
    /// The lines that can be chosen (sums and rows), in order.
    entries: Vec<usize>,
    sel: Option<usize>,
    last_mouse: Option<(f32, f32)>,
    closing: bool,
    shadow: Option<([f32; 3], ID2D1Bitmap)>,
    blur: bool,
    level: Level,
    /// The card's top-left on screen (pixels).
    card_px: (i32, i32),
    first: bool,
    apps_hooked: bool,
}

fn u16_len(s: &str) -> usize { s.encode_utf16().count() }

/// Ctrl+Shift held: Enter or a click runs the chosen app as administrator, as in Windows' search.
fn admin_keys() -> bool { GetKeyState(VK_CONTROL.0 as i32) < 0 && GetKeyState(VK_SHIFT.0 as i32) < 0 }

impl SearchView {
    fn on_query_changed(&mut self, hwnd: HWND) {
        if self.closing { return; }
        self.query = self.edit.text().trim().to_string();
        self.gen = self.gen.wrapping_add(1);
        super::wake::set_files_sink(None);
        crate::ui::cancel_after(self.debounce.replace(0));

        // Files found for the last few letters that still fit stay put until the new search answers, so the list
        // doesn't flicker.
        let files = u16_len(&self.query) >= 2 && calc::evaluate(&self.query).is_none();
        if files {
            let q = self.query.to_lowercase();
            self.file_items.retain(|f| f.name.to_lowercase().contains(&q));
            let inbox = self.inbox.clone();
            super::wake::set_files_sink(Some(Box::new(move |gen, items| {
                inbox.borrow_mut().files = Some((gen, items));
                Panel(hwnd).invalidate();
            })));
            let (fs, term, gen, cell) = (self.files.clone(), self.query.clone(), self.gen, self.debounce.clone());
            self.debounce.set(crate::ui::after(150, move || { cell.set(0); fs.query(&term, gen); }));
        } else {
            self.file_items.clear();
        }
        self.render(false);
    }

    fn render(&mut self, keep_selection: bool) {
        if self.closing { return; }
        let keep: Option<Option<Item>> = if keep_selection {
            self.sel.and_then(|s| self.entries.get(s)).map(|&li| match &self.lines[li] { Line::Row(it) => Some(it.clone()), _ => None })
        } else { None };
        self.lines.clear();
        self.entries.clear();
        self.sel = None;
        let q = self.query.clone();

        if !q.is_empty() {
            let mut left = MAX_ROWS as i32;
            let sum = calc::evaluate(&q);
            if let Some(v) = sum { self.push_entry(Line::Sum(v)); left -= 2; }

            let mut apps = sources::rank(&sources::apps(), &q);
            let mut sets = sources::rank(&sources::settings_items(), &q);
            // A tool that's also in the Start menu (Task Manager) shows once, as the tool.
            apps.retain(|a| !sets.iter().any(|s| s.0.name.to_lowercase() == a.0.name.to_lowercase()));
            let mut files = self.file_items.clone();

            let mut top: Option<Item> = None;
            if sum.is_none() {
                if !apps.is_empty() && (sets.is_empty() || apps[0].1 >= sets[0].1) { top = Some(apps.remove(0).0); }
                else if !sets.is_empty() { top = Some(sets.remove(0).0); }
                else if !files.is_empty() { top = Some(files.remove(0)); }
            }
            if let Some(t) = top { self.lines.push(Line::Caption("Top hit".into())); self.push_entry(Line::Row(t)); left -= 1; }

            // Share the remaining rows out evenly, one at a time, so every kind gets a look in.
            let groups: [Vec<Item>; 3] = [apps.into_iter().map(|a| a.0).collect(), sets.into_iter().map(|s| s.0).collect(), files];
            let mut take = [0usize; 3];
            while left > 0 {
                let mut any = false;
                for g in 0..3 {
                    if left <= 0 { break; }
                    if take[g] < groups[g].len() { take[g] += 1; left -= 1; any = true; }
                }
                if !any { break; }
            }
            for (g, name) in ["Apps", "Settings", "Files"].iter().enumerate() {
                if take[g] == 0 { continue; }
                self.lines.push(Line::Caption(name.to_string()));
                for it in groups[g].iter().take(take[g]) { self.push_entry(Line::Row(it.clone())); }
            }

            if self.entries.is_empty() && (u16_len(&q) < 2 || self.file_gen_done == Some(self.gen)) {
                self.lines.push(Line::Empty(format!("No results for “{q}”")));
            }
        }

        let mut sel = 0;
        if let Some(k) = keep {
            let found = self.entries.iter().position(|&li| match (&self.lines[li], &k) {
                (Line::Sum(_), None) => true,
                (Line::Row(it), Some(want)) => it == want,
                _ => false,
            });
            if let Some(i) = found { sel = i; }
        }
        self.sel = if self.entries.is_empty() { None } else { Some(sel) };
    }

    fn push_entry(&mut self, l: Line) { self.entries.push(self.lines.len()); self.lines.push(l); }

    fn close(&mut self, ui: &mut Ui) {
        self.closing = true;
        ui.close();
    }

    /// Open the chosen line (Enter or a click).
    fn invoke(&mut self, ui: &mut Ui, entry: usize) {
        let Some(&li) = self.entries.get(entry) else { return };
        match &self.lines[li] {
            Line::Sum(v) => {
                if !crate::ui::edit::set_clipboard(&calc::plain(*v)) { crate::log("search copy: the clipboard is busy"); }
                self.close(ui);
            }
            Line::Row(it) => {
                let it = it.clone();
                let admin = admin_keys() && it.can_run_as_admin();
                self.close(ui);
                crate::ui::later(move || if admin { it.open_as_admin() } else { it.open() });
            }
            _ => {}
        }
    }

    /// Each line's height (DIPs).
    fn heights(&self, ui: &mut Ui) -> Vec<f32> {
        let mut out = Vec::with_capacity(self.lines.len());
        for (i, l) in self.lines.iter().enumerate() {
            out.push(match l {
                Line::Caption(s) => ui.text(&s.to_uppercase(), &caption_style()).height + if i == 0 { 4.0 } else { 10.0 } + 4.0,
                Line::Sum(v) => {
                    let big = ui.text(&format!("= {}", calc::format(*v)), &sum_style()).height;
                    let note = ui.text("Enter copies the answer", &TextStyle { size: 12.0, ..Default::default() }).height;
                    1.5 + 8.0 + big + 2.0 + note + 10.0 + 1.5 + 2.0
                }
                Line::Row(_) => ROW_H,
                Line::Empty(s) => ui.text(s, &TextStyle { size: 13.0, ..Default::default() }).height + 20.0,
            });
        }
        out
    }
}

fn caption_style() -> TextStyle { TextStyle { size: 10.5, weight: Weight::Semibold, ..Default::default() } }
fn sum_style() -> TextStyle { TextStyle { size: 30.0, weight: Weight::Semibold, family: Family::Display, ..Default::default() } }

impl View for SearchView {
    fn ui(&mut self, ui: &mut Ui) {
        let t = crate::ui::theme();
        let hwnd = ui.st.hwnd;
        let dark = t.fg.0 > 128;
        let tile = t.fg.alpha(if dark { 0.10 } else { 0.07 });
        let white = Rgba(255, 255, 255, 255);

        // ── what came in ──
        let msgs = std::mem::take(&mut *self.inbox.borrow_mut());
        let mut changed = false;
        if let Some(text) = msgs.text {
            if self.edit.text() != text { self.edit.set_text(&text); }
            self.edit.set_caret(text.chars().count());
            changed = true;
        } else if self.first {
            changed = !self.edit.is_empty();
        }
        if self.first {
            self.first = false;
            self.edit.focus(ui, "box");
        }
        if !self.apps_hooked {
            // The app list is read in the background the first time (and every 10 minutes); show it when ready.
            self.apps_hooked = true;
            let inbox = self.inbox.clone();
            sources::refresh_apps(move || { inbox.borrow_mut().apps = true; Panel(hwnd).invalidate(); });
        }
        if msgs.apps && !self.closing && !self.query.is_empty() { self.render(true); }
        if let Some((gen, items)) = msgs.files {
            if !self.closing && gen == self.gen {
                self.file_items = items;
                self.file_gen_done = Some(gen);
                self.render(true);
            }
        }
        if changed { self.on_query_changed(hwnd); }

        // ── the keyboard ──
        for vk in ui.keys().to_vec() {
            match VIRTUAL_KEY(vk as u16) {
                VK_ESCAPE => { self.close(ui); return; }
                VK_DOWN => { if !self.entries.is_empty() { self.sel = Some((self.sel.map(|s| s + 1).unwrap_or(0)).min(self.entries.len() - 1)); } }
                VK_UP => { if !self.entries.is_empty() { self.sel = Some(self.sel.map(|s| s.saturating_sub(1)).unwrap_or(0)); } }
                VK_RETURN => { if let Some(s) = self.sel { self.invoke(ui, s); return; } }
                _ => {}
            }
        }

        // ── size and place ──
        let k = ui.scale;
        let heights = self.heights(ui);
        let show = !self.lines.is_empty();
        let content: f32 = heights.iter().sum();
        let ch = ((2.0 + TOP_H + if show { 1.0 + 6.0 + content + 6.0 } else { 0.0 }) * k).ceil() / k;
        let (cw, m) = (CARD_W, MARGIN);
        ui.set_size(cw + 2.0 * m, ch + 2.0 * m);
        CARD_PX.with(|c| c.set(RECT {
            left: self.card_px.0, top: self.card_px.1,
            right: self.card_px.0 + (cw * k).round() as i32, bottom: self.card_px.1 + (ch * k).round() as i32,
        }));
        ui.region(&[[m, m, cw, ch]]);
        if self.blur { let rr = ui.snap(RADIUS); ui.blur(&[BlurShape::round(m, m, cw, ch, rr)]); }

        // Opening: a quick fade, and (Motion Full) a short slide down.
        let opacity = if self.level == Level::Off { 1.0 } else { ui.tween("fade", 0.0, 1.0, 120, Ease::CubicOut) };
        let dy = if self.level == Level::Full { ui.tween("slide", -8.0, 0.0, 160, Ease::CubicOut) } else { 0.0 };
        ui.visual(Visual { opacity, dy, ..Default::default() });

        // ── the card ──
        let ww = cw + 2.0 * m;
        let wh = ch + 2.0 * m;
        self.draw_shadow(ui.c, ww, wh, cw, ch);
        ui.c.fill_round(m + 1.0, m + 1.0, cw - 2.0, ch - 2.0, RADIUS - 0.5, t.card_bg);
        ui.c.stroke_round(m, m, cw, ch, RADIUS + 0.5, 1.0, t.edge);
        ui.c.ground(Some(t.card_bg));
        let (x0, y0, iw) = (m + 1.0, m + 1.0, cw - 2.0);

        // The search line: a magnifier and the text box, with a grey hint while it's empty.
        ui.icon(crate::theme::icons_data::SEARCH, x0 + 18.0, y0 + (TOP_H - 22.0) / 2.0, 22.0, 1.8, t.sub);
        let st = EditStyle { size: 20.0, hint: Some(HINT.into()), hint_color: t.sub, hint_dx: 1.0, ..EditStyle::new(&t) };
        let out = self.edit.ui(ui, "box", x0 + 52.0, y0, iw - 52.0 - 18.0, TOP_H, &st);
        if out.changed {
            self.on_query_changed(hwnd);
            ui.redraw();
            return;
        }
        if !show { return; }

        ui.c.fill_rect(x0, y0 + TOP_H, iw, 1.0, t.line);
        let (rx, rw) = (x0 + 6.0, iw - 12.0);
        let mut y = y0 + TOP_H + 1.0 + 6.0;

        // Mouse: moving over a row chooses it; rows appearing under a still pointer don't steal the choice.
        let mouse = ui.st.mouse;
        let moved = mouse.is_some() && mouse != self.last_mouse;
        if mouse.is_some() { self.last_mouse = mouse; }
        let mut hovered_entry = None;
        let mut clicked = None;
        let mut entry = 0usize;
        for (i, l) in self.lines.iter().enumerate() {
            let h = heights[i];
            if matches!(l, Line::Sum(_) | Line::Row(_)) {
                let bh = if matches!(l, Line::Sum(_)) { h - 2.0 } else { h };
                let hit = ui.hit(("entry", entry), rx, y, rw, bh);
                if hit.hovered { hovered_entry = Some(entry); }
                if hit.clicked { clicked = Some(entry); }
                entry += 1;
            }
            y += h;
        }
        if let Some(e) = hovered_entry {
            if moved && self.sel != Some(e) { self.sel = Some(e); }
            // Keep hearing the pointer while it rests on a row that isn't the chosen one.
            if self.sel != Some(e) { let _ = ui.mouse(); }
        }
        if let Some(e) = clicked { self.sel = Some(e); self.invoke(ui, e); return; }

        // ── the results ──
        let admin = admin_keys();
        let mut y = y0 + TOP_H + 1.0 + 6.0;
        let mut entry = 0usize;
        let lines = std::mem::take(&mut self.lines);
        for (i, l) in lines.iter().enumerate() {
            let h = heights[i];
            match l {
                Line::Caption(s) => {
                    let top = if i == 0 { 4.0 } else { 10.0 };
                    let tt = ui.text(&s.to_uppercase(), &TextStyle { max_w: Some(rw - 20.0), ..caption_style() });
                    ui.c.text(&tt, rx + 10.0, ui.snap(y + top), t.sub);
                }
                Line::Sum(v) => {
                    let on = self.sel == Some(entry);
                    let bh = h - 2.0;
                    ui.c.fill_round(rx, y, rw, bh, 10.0, tile);
                    if on { ui.c.stroke_round(rx, y, rw, bh, 10.0, 1.5, t.accent); }
                    let big = ui.text(&format!("= {}", calc::format(*v)), &TextStyle { max_w: Some(rw - 31.0), ..sum_style() });
                    let by = ui.snap(y + 1.5 + 8.0);
                    ui.c.text(&big, ui.snap(rx + 1.5 + 14.0), by, t.fg);
                    let note = ui.text("Enter copies the answer", &TextStyle { size: 12.0, max_w: Some(rw - 31.0), ..Default::default() });
                    ui.c.text(&note, ui.snap(rx + 1.5 + 14.0), ui.snap(by + big.height + 2.0), t.sub);
                    entry += 1;
                }
                Line::Row(it) => {
                    let on = self.sel == Some(entry);
                    self.draw_row(ui, it, rx, y, rw, on, admin, tile, white);
                    entry += 1;
                }
                Line::Empty(s) => {
                    let tt = ui.text(s, &TextStyle { size: 13.0, max_w: Some(rw - 24.0), ..Default::default() });
                    ui.c.text(&tt, rx + 12.0, ui.snap(y + 10.0), t.sub);
                }
            }
            y += h;
        }
        self.lines = lines;
    }

    fn closed(&mut self) {
        // Closed from inside (Esc, Enter, a result) or by toggling doesn't count as a click elsewhere.
        let by_self = self.closing || SELF_CLOSE.with(|s| s.get());
        self.closing = true;
        self.gen = self.gen.wrapping_add(1);
        crate::ui::cancel_after(self.debounce.replace(0));
        self.files.stop();
        super::wake::set_files_sink(None);
        hook(false);
        if !by_self {
            CLOSED_BY_CLICK_AT.with(|c| c.set(Some(Instant::now())));
        }
        OPEN.with(|o| *o.borrow_mut() = None);
    }
}

impl SearchView {
    #[allow(clippy::too_many_arguments)]
    fn draw_row(&self, ui: &mut Ui, it: &Item, rx: f32, y: f32, rw: f32, on: bool, admin: bool, tile: Rgba, white: Rgba) {
        let t = crate::ui::theme();
        if on {
            ui.c.fill_round(rx, y, rw, ROW_H, 8.0, t.accent);
            ui.c.ground(Some(t.accent));
        }
        // The icon: already-known ones show straight away; new ones arrive a moment after the list is drawn.
        let (ix, iy) = (rx + 8.0, y + (ROW_H - 28.0) / 2.0);
        let hwnd = ui.st.hwnd;
        match super::icon::get(&it.icon_key, 64, move || Panel(hwnd).invalidate()) {
            Some(Some(icon)) => {
                let c = ui.c;
                c.layer(Some((ix, iy, 28.0, 28.0, 6.0)), 1.0, || image_uniform(c, &icon, ix, iy, 28.0, 28.0));
            }
            Some(None) => {
                ui.c.fill_round(ix, iy, 28.0, 28.0, 6.0, tile);
                let glyph = match it.kind { Kind::Setting => crate::ui::menu::icons::GEAR, Kind::File => crate::theme::icons_data::FOLDER, Kind::App => crate::theme::icons_data::GRID };
                ui.icon(glyph, ix + 6.0, iy + 6.0, 16.0, 1.6, t.sub);
            }
            None => ui.c.fill_round(ix, iy, 28.0, 28.0, 6.0, tile),
        }

        // Right to left: the hint (when chosen), the detail, then the name in what's left.
        let mut right = rx + rw - 10.0;
        if on {
            let label = if it.can_run_as_admin() && admin { "As administrator" } else { "Enter" };
            let ht = ui.text(label, &TextStyle { size: 11.0, ..Default::default() });
            let (pw, ph) = (ht.width + 12.0, ht.height + 3.0);
            let (px, py) = (ui.snap(right - pw), ui.snap(y + (ROW_H - ph) / 2.0));
            let pill = Rgba(255, 255, 255, 56);
            ui.c.fill_round(px, py, pw, ph, 4.0, pill);
            ui.c.text_on(&ht, px + 6.0, py + 1.0, white, blend(t.accent, pill));
            right = px - 10.0;
        }
        let dt = ui.text(&it.detail, &TextStyle { size: 12.0, max_w: Some(230.0), ..Default::default() });
        let dw = dt.width.min(230.0);
        let dx = ui.snap(right - dw);
        let nx = rx + 8.0 + 28.0 + 12.0;
        let name_w = (dx - 12.0 - nx).max(1.0);
        let nt = ui.text(&it.name, &TextStyle { size: 14.0, max_w: Some(name_w), ..Default::default() });
        ui.c.text(&nt, nx, mid(ui, y, ROW_H, nt.height), if on { white } else { t.fg });
        ui.c.text(&dt, dx, mid(ui, y, ROW_H, dt.height), if on { Rgba(255, 255, 255, 200) } else { t.sub });
        if on { ui.c.ground(Some(t.card_bg)); }
    }

    /// The soft shadow under the card (black at 0.45, blurred 40, 12 down), its outline cut out: only the shadow may
    /// show, never the black shape (it would darken the glass). Drawn once per size into a bitmap.
    fn draw_shadow(&mut self, c: &Canvas, ww: f32, wh: f32, cw: f32, ch: f32) {
        let key = [ww, wh, ch];
        if self.shadow.as_ref().map(|s| s.0 != key).unwrap_or(true) {
            self.shadow = shadow_bitmap(c, ww, wh, cw, ch).map(|b| (key, b));
        }
        if let Some((_, b)) = &self.shadow {
            // SAFETY: drawing on the canvas's live target during this frame's draw; the bitmap was made from it.
            unsafe {
                let dst = D2D_RECT_F { left: 0.0, top: 0.0, right: ww, bottom: wh };
                c.target().DrawBitmap(b, Some(&dst), 0.45, D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR, None);
            }
        }
    }
}

/// `over` drawn on `under` (both see-through allowed; the result is opaque if `under` is).
fn blend(under: Rgba, over: Rgba) -> Rgba {
    let a = over.3 as f32 / 255.0;
    let m = |u: u8, o: u8| (u as f32 * (1.0 - a) + o as f32 * a).round() as u8;
    Rgba(m(under.0, over.0), m(under.1, over.1), m(under.2, over.2), under.3.max(over.3))
}

fn rrect(x: f32, y: f32, w: f32, h: f32, r: f32) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT { rect: D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + h }, radiusX: r, radiusY: r }
}

/// The black shape (6 in from the card's sides and top, 2 up from its bottom) with its DropShadowEffect, the card
/// cut out.
fn shadow_bitmap(c: &Canvas, ww: f32, wh: f32, cw: f32, ch: f32) -> Option<ID2D1Bitmap> {
    // SAFETY: the layers, brushes and effect are made here from the canvas's live target and alive to the end.
    // Each SetValue gets bytes of its property's exact type (an f32, then a u32 enum).
    unsafe {
        let rt = c.target();
        let size = D2D_SIZE_F { width: ww, height: wh };
        let shape_rt = rt.CreateCompatibleRenderTarget(Some(&size), None, None, D2D1_COMPATIBLE_RENDER_TARGET_OPTIONS_NONE).ok()?;
        shape_rt.BeginDraw();
        shape_rt.Clear(Some(&D2D1_COLOR_F::default()));
        let black = shape_rt.CreateSolidColorBrush(&Rgba(0, 0, 0, 255).d2d(), None).ok()?;
        shape_rt.FillRoundedRectangle(&rrect(MARGIN + 6.0, MARGIN + 6.0, cw - 12.0, (ch - 8.0).max(0.0), RADIUS), &black);
        shape_rt.EndDraw(None, None).ok()?;
        let shape: ID2D1Image = shape_rt.GetBitmap().ok()?.cast().ok()?;

        let out = rt.CreateCompatibleRenderTarget(Some(&size), None, None, D2D1_COMPATIBLE_RENDER_TARGET_OPTIONS_NONE).ok()?;
        let dc: ID2D1DeviceContext = out.cast().ok()?;
        out.BeginDraw();
        out.Clear(Some(&D2D1_COLOR_F::default()));
        let blur = dc.CreateEffect(&CLSID_D2D1GaussianBlur).ok()?;
        blur.SetInput(0, &shape, true);
        // WPF's blur radius is three standard deviations.
        let sd: f32 = 40.0 / 3.0;
        let _ = blur.SetValue(D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION.0 as u32, D2D1_PROPERTY_TYPE_FLOAT, &sd.to_le_bytes());
        let q = D2D1_GAUSSIANBLUR_OPTIMIZATION_QUALITY.0 as u32;
        let _ = blur.SetValue(D2D1_GAUSSIANBLUR_PROP_OPTIMIZATION.0 as u32, D2D1_PROPERTY_TYPE_ENUM, &q.to_le_bytes());
        let img = blur.GetOutput().ok()?;
        dc.DrawImage(&img, Some(&D2D_POINT_2F { x: 0.0, y: 12.0 }), None, D2D1_INTERPOLATION_MODE_LINEAR, D2D1_COMPOSITE_MODE_SOURCE_OVER);
        dc.DrawImage(&shape, None, None, D2D1_INTERPOLATION_MODE_LINEAR, D2D1_COMPOSITE_MODE_SOURCE_OVER);
        dc.SetPrimitiveBlend(D2D1_PRIMITIVE_BLEND_COPY);
        let clear = out.CreateSolidColorBrush(&D2D1_COLOR_F::default(), None).ok()?;
        out.FillRoundedRectangle(&rrect(MARGIN, MARGIN, cw, ch, RADIUS), &clear);
        dc.SetPrimitiveBlend(D2D1_PRIMITIVE_BLEND_SOURCE_OVER);
        out.EndDraw(None, None).ok()?;
        out.GetBitmap().ok()
    }
}

/// An icon fitted into a box keeping its shape (ImageBrush, Stretch Uniform).
pub(super) fn image_uniform(c: &Canvas, icon: &Icon, x: f32, y: f32, w: f32, h: f32) {
    let (mut iw, mut ih) = (0u32, 0u32);
    // SAFETY: the icon's WIC source is alive while `icon` is borrowed; GetSize writes two u32 locals.
    unsafe { let _ = icon.source().GetSize(&mut iw, &mut ih); }
    if iw == 0 || ih == 0 { return c.bitmap_hq(icon, x, y, w, h); }
    let s = (w / iw as f32).min(h / ih as f32);
    let (dw, dh) = (iw as f32 * s, ih as f32 * s);
    c.bitmap_hq(icon, x + (w - dw) / 2.0, y + (h - dh) / 2.0, dw, dh);
}
