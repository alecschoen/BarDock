//! A stack's fan (Dock.cs's "stacks: the fan"): the folder's front tips open and the papers lift, then its newest
//! files rise out of its top one after another onto a gentle curve, with "Open in File Explorer" at the top. Click a
//! file to open it, drag it somewhere, right-click it for its menu; a click anywhere else closes the fan.

use std::cell::Cell;

use windows::Win32::Foundation::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;

use super::files;
use super::folder::{ease_back, seg};
use super::{each_dock, with_dock, Dock, Kind, Piece, BOTTOM_MARGIN, PAD};
use crate::compdock::Sprite;
use crate::gfx::Weight;
use crate::ui;
use crate::ui::menu::{icons, At, Menu};
use crate::win::{GetCapture, PostMessageW, ReleaseCapture, UnhookWindowsHookEx};

pub(super) const OPEN_SEC: f32 = 0.45;
pub(super) const CLOSE_SEC: f32 = 0.45;
/// How long an opening fan waits for its files' icons before the files come out without them.
pub(super) const ICON_WAIT_MS: u128 = 350;
/// A file's icon that turned up late fades in over this long.
const LATE_FADE_SEC: f32 = 0.15;

/// One file in the fan (None: "Open in File Explorer").
pub(super) struct FanFile {
    pub path: Option<String>,
    pub is_dir: bool,
    pub text: String,
    /// Its icon's key in the dock's icons (None: the folder's drawn icon, or no icon found).
    pub icon: Option<String>,
    /// Its icon is still being loaded (nothing is drawn for it until then).
    pub waiting: bool,
    /// When its icon turned up, if the file was already out (it fades in from then).
    pub arrived: Option<std::time::Instant>,
    /// The label's size (DIPs).
    pub lw: f32,
    pub lh: f32,
    /// Where it was drawn last frame (DIPs): the icon's left and top, and how far it's turned (degrees).
    pub at: (f32, f32, f32),
}

/// A fan opening, measured: frames drawn, the longest wait between two and the longest one took to prepare.
pub(super) struct Trace { pub prep_ms: f32, pub frames: u32, pub worst_gap: f32, pub worst_work: f32, pub at: std::time::Instant }

thread_local! { static HOOK: Cell<Option<HHOOK>> = const { Cell::new(None) }; }

impl Dock {
    /// Open or close the fan; `stack` is which stack (when another one's fan is open it closes straight away).
    pub(super) fn set_fan(&mut self, open: bool, stack: Option<&str>) {
        if open && stack.is_some() && self.fan_stack.is_some() && stack != self.fan_stack.as_deref() {
            // Another stack is open (or still closing): put it away at once and open this one fresh.
            self.fan_open = false;
            self.clear_fan();
        }
        if open == self.fan_open { return; }
        self.fan_open = open;
        if open {
            self.hide_preview();
            let key = stack.map(String::from).or(self.fan_stack.clone()).or_else(|| self.items.iter().find(|i| i.kind == Kind::Stack).map(|i| i.key.clone()));
            self.fan_stack = key.clone();
            let st = ui::settings();
            let folder = key.as_ref().and_then(|k| self.item(k)).and_then(|i| i.folder.clone()).unwrap_or_else(files::downloads);
            let sort = key.as_ref().map(|k| super::items::sort_of(&st, k)).unwrap_or("date".into());
            let count = self.fan_count();
            let t = std::time::Instant::now();
            self.fan_since = t;
            // A moment at most: a folder that takes longer (a network folder, a disk waking up) fans out when it's read.
            let (f2, id) = (folder.clone(), self.id);
            let read = move || files::recent_files(&f2, count, &sort);
            let late = { let f = folder.clone(); move |list: Vec<files::Entry>| with_dock(id, move |d| d.fan_late(&f, list)) };
            let list = crate::sys::work::run_brief(150, read, late).unwrap_or_default();
            if t.elapsed().as_millis() > 140 { crate::log(&format!("stack: reading the folder took over {} ms", t.elapsed().as_millis())); }
            self.fan.clear();
            for e in list { let f = self.fan_file(Some(e.path), e.is_dir, &e.name); self.fan.push(f); }
            let top = self.fan_file(None, true, "Open in File Explorer");
            self.fan.push(top);
            self.fan_folder = Some(folder);
            self.fan_trace = Some(Trace { prep_ms: t.elapsed().as_secs_f32() * 1000.0, frames: 0, worst_gap: 0.0, worst_work: 0.0, at: t });
            hook(true);
        } else {
            // Unhooked once no dock's fan is open; asked from the loop, as the docks are borrowed while this runs.
            ui::later(sync_hook);
        }
        self.fan_hover = None;
        self.update_hidden();
        self.kick();
    }

    /// The folder read that took too long for the fan's opening is here: put its files in, if that fan is still out.
    fn fan_late(&mut self, folder: &str, list: Vec<files::Entry>) {
        if !self.fan_open || self.fan_folder.as_deref() != Some(folder) || self.fan.len() != 1 { return; }
        let top = self.fan.pop();
        for e in list { let f = self.fan_file(Some(e.path), e.is_dir, &e.name); self.fan.push(f); }
        self.fan.extend(top);
        self.kick();
    }

    /// As many files as fit between the dock and the top bar (at most 10).
    fn fan_count(&self) -> usize {
        let (step, panel_h) = (self.s + 10.0, self.s + 2.0 * PAD);
        (((self.max_h - panel_h - BOTTOM_MARGIN - 14.0 - 40.0) / step).floor() - 1.0).clamp(2.0, 10.0) as usize
    }

    /// The pointer came onto a stack that fans out: look its newest files up now (off the UI thread) and load their
    /// icons, so a click finds them ready. At most every few seconds for a stack.
    pub(super) fn fan_warm_up(&mut self) {
        let Some(key) = self.hover.clone() else { return };
        let Some(folder) = self.item(&key).filter(|i| i.kind == Kind::Stack).map(|i| i.folder.clone().unwrap_or_else(files::downloads)) else { return };
        let st = ui::settings();
        if super::items::view_of(&st, &key) != "fan" || self.fan_open { return; }
        let now = std::time::Instant::now();
        if self.fan_warmed.get(&key).map(|t| now.duration_since(*t).as_secs() < 5).unwrap_or(false) { return; }
        self.fan_warmed.insert(key.clone(), now);
        let (id, h, count, sort) = (self.id, self.hwnd.0 as isize, self.fan_count(), super::items::sort_of(&st, &key));
        std::thread::spawn(move || {
            let paths = files::recent_files(&folder, count, &sort).into_iter().map(|e| e.path).collect();
            super::post_done(h, super::Done::Warm(id, paths));
        });
    }

    /// The files a fan would show now: have their icons loaded.
    pub(super) fn fan_warm(&mut self, paths: Vec<String>) {
        for p in paths { let _ = super::iconload::icon(self.hwnd, &p, 128, || {}); }
    }

    /// One frame of the fan opening went by: `gap` seconds since the frame before, `work` seconds spent on it. Once
    /// it's open, a line in the log if it stuttered (always with BDRS_TRACE set).
    pub(super) fn trace_fan(&mut self, gap: f32, work: f32) {
        let Some(t) = self.fan_trace.as_mut() else { return };
        t.frames += 1;
        if t.frames > 1 { t.worst_gap = t.worst_gap.max(gap); }
        t.worst_work = t.worst_work.max(work);
        if self.fan_open && self.fan_u < 1.0 { return; }
        let t = self.fan_trace.take().unwrap();
        if t.worst_gap > 0.05 || t.prep_ms > 50.0 || std::env::var_os("BDRS_TRACE").is_some() {
            crate::log(&format!("fan: opened in {} ms, {} frames; getting ready took {:.0} ms, the longest wait between frames {:.0} ms, the longest frame {:.0} ms of work",
                t.at.elapsed().as_millis(), t.frames, t.prep_ms, t.worst_gap * 1000.0, t.worst_work * 1000.0));
        }
    }

    fn fan_file(&mut self, path: Option<String>, is_dir: bool, name: &str) -> FanFile {
        let mut text = name.to_string();
        let ch: Vec<char> = text.chars().collect();
        if ch.len() > 34 { text = ch[..22].iter().collect::<String>() + "\u{2026}" + &ch[ch.len() - 10..].iter().collect::<String>(); }
        let g = ui::gfx();
        let t = self.texts.entry(format!("fan:{text}")).or_insert_with(|| g.text_ideal(&text, 12.0, Weight::Semibold));
        // Border 1, padding 9,3,9,4.
        let (lw, lh) = (t.width.ceil() + 20.0, t.height.ceil() + 9.0);
        // At once when it's been loaded before, else when the icon thread has it.
        let mut waiting = false;
        let icon = match &path {
            Some(p) if crate::icons::is_cached(p, 128) => self.icon_for(p, 128),
            Some(p) => {
                let (id, p2) = (self.id, p.clone());
                let now = super::iconload::icon(self.hwnd, p, 128, move || with_dock(id, move |d| {
                    let key = d.icon_for(&p2, 128);
                    let out = d.fan_u > 0.22;
                    for f in d.fan.iter_mut().filter(|f| f.path.as_deref() == Some(p2.as_str())) {
                        f.icon = key.clone(); f.waiting = false;
                        if out { f.arrived = Some(std::time::Instant::now()); }
                    }
                    d.kick();
                }));
                waiting = now.is_none();
                if waiting { None } else { self.icon_for(p, 128) }
            }
            None => None,
        };
        FanFile { path, is_dir, text, icon, waiting, arrived: None, lw, lh, at: (0.0, 0.0, 0.0) }
    }

    /// Take the fan's files away at once and close its folder.
    pub(super) fn clear_fan(&mut self) {
        self.fan.clear();
        self.fan_stack = None;
        self.fan_u = 0.0;
        self.fan_press = None;
        self.fan_hover = None;
    }

    /// The fan's sprites this frame (DIPs → pixels by `p`), and the rectangles that take the mouse.
    /// True while an icon that turned up late is still fading in.
    pub(super) fn fan_sprites(&mut self, panel_bottom: f32, out: &mut Vec<Sprite<Piece>>, region: &mut Vec<RECT>) -> bool {
        let Some(sk) = self.fan_stack.clone() else { return false };
        let Some((sx, ssize)) = self.item(&sk).map(|i| (i.x, i.size)) else { return false };
        let mut fading = false;
        let glyph = self.item(&sk).and_then(|i| i.glyph);
        let (s, sc, u) = (self.s, self.scale, self.fan_u);
        let panel_h = s + 2.0 * PAD;
        let n = self.fan.len();
        let gap = if n > 1 { (0.3 / (n - 1) as f32).min(0.07) } else { 0.0 };
        let step = s + 10.0;
        // Where a file starts: small and see-through, at the top of the folder's opening.
        let in_x = sx + ssize / 2.0 - s / 2.0;
        let in_y = panel_bottom - PAD - ssize / 2.0 - s / 2.0 - ssize * 10.0 / 48.0;
        let px = (s * sc).round() as i32;
        for (i, f) in self.fan.iter_mut().enumerate() {
            let a = 0.22 + i as f32 * gap;
            let k = seg(u, a, a + 0.4);
            let e = ease_back(k);
            let out_x = sx + ssize / 2.0 - s / 2.0 + ((i + 1) as f32).powf(1.6) * 2.4;
            let out_y = panel_bottom - panel_h - 14.0 - (i + 1) as f32 * step;
            let (x, y) = (in_x + (out_x - in_x) * e, in_y + (out_y - in_y) * e);
            let scale = 0.35 + 0.65 * e;
            let rot = -((i + 1) as f32) * 1.1 * e;
            let op = (k * 3.0).min(1.0);
            f.at = (x, y, rot);
            if u <= 0.001 || op <= 0.0 { continue; }
            let pivot = ((x + s / 2.0) * sc, (y + s / 2.0) * sc);
            let look = match &f.icon {
                Some(k) => Piece::Smooth(Box::new(Piece::Icon(k.clone(), px))),
                None => Piece::Smooth(Box::new(Piece::Folder(if f.path.is_none() { glyph } else { None }, px, 0))),
            };
            let mut ic = Sprite::at(look, x * sc, y * sc, px, px);
            let late = match f.arrived.map(|t| t.elapsed().as_secs_f32() / LATE_FADE_SEC) {
                Some(k) if k < 1.0 => { fading = true; k }
                Some(_) => { f.arrived = None; 1.0 }
                None => 1.0,
            };
            ic.opacity = if f.waiting { 0.0 } else { op * late }; ic.rot = rot; ic.scale = scale; ic.pivot = pivot;
            let lop = seg(u, a + 0.24, a + 0.4) * op;
            let (lw, lh) = (f.lw, f.lh);
            let (lx, ly) = (x - lw - 8.0, y + (s - lh) / 2.0);
            let hovered = self.fan_hover == Some(i);
            let mut lb = Sprite::at(Piece::FanLabel(f.text.clone(), hovered), lx * sc, ly * sc, (lw * sc).round() as i32, (lh * sc).round() as i32);
            lb.opacity = lop; lb.rot = rot; lb.scale = scale; lb.pivot = pivot;
            if lop > 0.0 { out.push(lb); }
            out.push(ic);
            // The window's shape is also what shows of it: the files have to be in it all the way out and back, or
            // they rise unseen and pop in at the end (but for the strip over the dock's icons). Turned only slightly:
            // the box around the turned icon and label, grown a little while they move (they overshoot).
            let moving_now = u < 1.0 || !self.fan_open;
            if (self.fan_open && u > 0.95) || (moving_now && op > 0.0) {
                let pad = ((rot.abs().to_radians()).sin() * (lw + 8.0 + s)).ceil();
                let grow = if moving_now { (scale - 1.0).max(0.0) * (lw + 8.0 + s) / 2.0 + 2.0 } else { 0.0 };
                let r = |l: f32, t: f32, w: f32, h: f32| RECT { left: ((l - grow) * sc) as i32, top: ((t - pad - grow) * sc) as i32, right: ((l + w + grow) * sc).ceil() as i32, bottom: ((t + h + pad + grow) * sc).ceil() as i32 };
                region.push(r(lx, ly, lw + 8.0 + s, lh.max(s) ));
                region.push(r(x, y, s, s));
            }
        }
        if !self.fan_open && u <= 0.0 { self.clear_fan(); }
        fading
    }

    /// The fan file under a point in the window (DIPs), once the fan is out.
    pub(super) fn fan_at(&self, px: f32, py: f32) -> Option<usize> {
        if !self.fan_open || self.fan_u <= 0.95 { return None; }
        let s = self.s;
        self.fan.iter().enumerate().rev().find(|(_, f)| {
            let (x, y, rot) = f.at;
            // Undo the turn about the icon's middle, then test the icon and its label.
            let (cx, cy) = (x + s / 2.0, y + s / 2.0);
            let (sn, cs) = (-rot).to_radians().sin_cos();
            let (dx, dy) = (px - cx, py - cy);
            let (qx, qy) = (cx + dx * cs - dy * sn, cy + dx * sn + dy * cs);
            let on_icon = qx >= x && qx < x + s && qy >= y && qy < y + s;
            let (lx, ly) = (x - f.lw - 8.0, y + (s - f.lh) / 2.0);
            on_icon || (qx >= lx && qx < lx + f.lw && qy >= ly && qy < ly + f.lh)
        }).map(|(i, _)| i)
    }

    /// The mouse went up on a file the press started on: open it (or the folder) and close the fan.
    pub(super) fn fan_click(&mut self, i: usize) {
        let Some(f) = self.fan.get(i) else { return };
        let target = f.path.clone().or(self.fan_folder.clone());
        if let Some(t) = target { files::launch(&t, None); }
        self.set_fan(false, None);
    }

    /// Dragging a file out of the fan: to a folder, the Recycle Bin, an app. Runs after the mouse message (the drag
    /// has a message loop of its own).
    pub(super) fn fan_drag(&mut self, i: usize) {
        let Some(path) = self.fan.get(i).and_then(|f| f.path.clone()) else { return };
        self.fan_press = None;
        if GetCapture() == self.hwnd { let _ = ReleaseCapture(); }
        let (id, h) = (self.id, self.hwnd.0 as isize);
        ui::later(move || {
            let dropped = files::drag(HWND(h as _), &path);
            with_dock(id, move |d| {
                // Close the fan after a drop, or if the file went anywhere (it's no longer what the fan shows).
                if dropped || !std::path::Path::new(&path).exists() { d.set_fan(false, None); }
                d.kick();
            });
        });
    }

    /// The right-click menu for a file in the fan.
    pub(super) fn fan_menu(&mut self, i: usize) {
        let Some(f) = self.fan.get(i) else { return };
        let Some(path) = f.path.clone() else { return };
        let is_dir = f.is_dir;
        let id = self.id;
        if let Some(m) = crate::ui::menu::current() { m.close(); }
        let mut m = Menu::new();
        m.scale(self.scale);
        let meta = std::fs::metadata(&path).ok();
        let note = meta.map(|md| {
            let size = if is_dir { "Folder".to_string() } else { files::format_size(md.len() as i64) };
            let when = md.modified().map(files::short_date).unwrap_or_default();
            format!("{size} · {when}")
        }).unwrap_or_default();
        let name = std::path::Path::new(&path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or(path.clone());
        let g = ui::gfx();
        match crate::icons::cached(&g, &path, 64) { Some(i) => m.header_icon(i, &name, &note), None => m.header_tile(None, Some(icons::FOLDER), &name, &note, None) }
        m.separator();
        let close = move || with_dock(id, |d| d.set_fan(false, None));
        let p = path.clone();
        m.item("Open", Some(icons::OPEN), move || { files::launch(&p, None); close(); });
        if !is_dir { let p = path.clone(); m.item("Open with\u{2026}", Some(icons::OPEN), move || { files::open_with(&p); close(); }); }
        let p = path.clone();
        m.item("Show in File Explorer", Some(icons::FOLDER), move || { files::show_in_explorer(&p); close(); });
        m.separator();
        let p = path.clone();
        m.item("Copy", Some(icons::COPY), move || files::copy(&p)).note("Paste it in a folder or an app");
        let p = path.clone();
        m.item("Copy as path", Some(icons::COPY), move || files::copy_path(&p));
        m.separator();
        let p = path.clone();
        m.item("Move to Recycle Bin", Some(icons::TRASH), move || {
            with_dock(id, |d| d.set_fan(false, None));
            files::recycle(vec![p], move || with_dock(id, |d| d.check_bin()));
        }).danger();
        // Next to the file, on the side away from its name.
        let (x, y, _) = f.at;
        let ax = self.win.left + ((x + self.s + 12.0 + 24.0) * self.scale).round() as i32;
        let ay = self.win.top + (y * self.scale).round() as i32;
        self.menu_open = true;
        let h = m.open(ax, ay, At::Below);
        h.on_closed(move || with_dock(id, |d| { d.menu_open = false; d.update_hidden(); d.kick(); }));
    }
}

/// Keep the click hook while any dock's fan is open, and only then.
pub(super) fn sync_hook() {
    match super::DOCKS.try_with(|d| d.try_borrow().map(|d| d.iter().any(|d| d.fan_open)).ok()) {
        Ok(Some(any)) => hook(any),
        Ok(None) => ui::later(sync_hook),
        Err(_) => {}
    }
}

/// The fan label: the file's name on a tooltip-coloured pill (in the accent's direction when hovered).
pub(super) fn paint_label(c: &crate::gfx::Canvas, text: &crate::gfx::Text, w: f32, h: f32, hovered: bool) {
    let t = ui::theme();
    let bg = if hovered { crate::theme::Theme::lerp(t.tooltip, t.accent, 0.55) } else { t.tooltip };
    c.fill_round(0.0, 0.0, w, h, 8.0, bg);
    c.edge_round(0.0, 0.0, w, h, 8.0, t.edge);
    c.text_on(text, 10.0, 4.0, t.fg, bg);
}

// ───────────────────────── clicks elsewhere close it ─────────────────────────

fn hook(on: bool) {
    // SAFETY: mouse_hook has the LowLevelMouseProc signature and lives for the whole program; the HHOOK we
    // unhook is the one SetWindowsHookExW gave us, kept in this thread's HOOK and cleared right after.
    unsafe {
        match (on, HOOK.get()) {
            (true, None) => {
                let h = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_hook), HINSTANCE::from(GetModuleHandleW(None).unwrap_or_default()), 0).ok();
                if h.is_none() { crate::log("dock: fan mouse hook failed"); }
                HOOK.set(h);
            }
            (false, Some(h)) => { let _ = UnhookWindowsHookEx(h); HOOK.set(None); }
            _ => {}
        }
    }
}

/// Only notes the click and hands it to the message loop, so it never slows the mouse down (MouseHook.cs).
unsafe extern "system" fn mouse_hook(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code >= 0 && matches!(wp.0 as u32, WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN) {
        // SAFETY: a WH_MOUSE_LL hook with code >= 0: lParam points to the MSLLHOOKSTRUCT Windows made for this call.
        let pt = unsafe { (*(lp.0 as *const MSLLHOOKSTRUCT)).pt };
        ui::later(move || each_dock(move |d| if d.fan_open && !d.on_dock(pt) && !in_menu(pt) { d.set_fan(false, None); }));
        let _ = PostMessageW(HWND::default(), WM_NULL, WPARAM(0), LPARAM(0));
    }
    // SAFETY: passes on exactly the arguments Windows gave this hook.
    unsafe { CallNextHookEx(None, code, wp, lp) }
}

fn in_menu(pt: POINT) -> bool {
    crate::ui::menu::current().map(|m| { let r = m.card_px(); pt.x >= r.left && pt.x < r.right && pt.y >= r.top && pt.y < r.bottom }).unwrap_or(false)
}
