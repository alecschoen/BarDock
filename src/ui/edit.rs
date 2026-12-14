//! A single-line text box: WPF's TextBox as BarDock uses it (the search box, the launcher's box, Settings'
//! fields). The caret blinks at Windows' rate, the selection is the accent at 40 % over the text (WPF's
//! SelectionBrush and SelectionOpacity), and it takes the usual keys: arrows, Ctrl+arrows by word, Home/End,
//! Shift to select, Backspace/Delete (with Ctrl by word), Ctrl+A/C/X/V/Z/Y, Shift+Insert/Ctrl+Insert/Shift+Delete.
//! The mouse places the caret, drags a selection, double-click selects a word, Shift+click extends.
//!
//! IME: Windows' input methods (Japanese, Chinese, Korean …) type into it: their composition window is placed at
//! the caret, in the box's font size, and what they commit arrives as typed characters. The emoji panel (Win+.)
//! works the same way.
//!
//! ```ignore
//! struct V { name: Edit }
//! fn ui(&mut self, ui: &mut Ui) {
//!     let st = EditStyle { size: 12.5, hint: Some("e.g. Kitchen".into()), ..EditStyle::new(&t) };
//!     let r = self.name.ui(ui, "name", 20.0, 40.0, 220.0, 30.0, &st);   // the text area: padding is yours
//!     if r.changed { /* self.name.text() */ }
//!     if r.enter { /* commit */ }
//! }
//! ```
//!
//! `Frame` draws the box around it the way BarDock's boxes look (`frame()`); the search box has none.
//! Keyboard focus is `ui.st.focus` (the edit's id); `focus()` gives it the keyboard, a click on it does too.

#![allow(dead_code)]

use std::cell::Cell;
use std::hash::Hash;
use std::rc::Rc;
use std::time::Instant;

use windows::Win32::Foundation::*;
use windows::Win32::Graphics::DirectWrite::DWRITE_HIT_TEST_METRICS;
use windows::Win32::Graphics::Gdi::LOGFONTW;
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::Memory::*;
use windows::Win32::UI::Input::Ime::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::gfx::{Family, Rgba, Text, TextStyle, Weight};
use crate::theme::Theme;

use super::ctx::{id, Ui};
use super::panel::Panel;
use crate::win::{GetFocus, GetKeyState};

/// Where WPF puts something `h` high centred in `avail` from `y` (VerticalAlignment.Center with layout rounding):
/// its height rounds to whole pixels first, then the offset rounds half to even. Draws text 1 px higher than
/// plain rounding about half the time, as WPF does.
pub fn mid(ui: &Ui, y: f32, avail: f32, h: f32) -> f32 {
    let k = ui.scale;
    let off = ((avail * k - (h * k).round()) / 2.0).round_ties_even();
    ((y * k).round() + off) / k
}

/// How the text looks.
#[derive(Clone)]
pub struct EditStyle {
    pub size: f32,
    pub weight: Weight,
    pub family: Family,
    /// The text and the caret (CaretBrush is the text's colour in BarDock).
    pub fg: Rgba,
    /// SelectionBrush (drawn at 40 %).
    pub selection: Rgba,
    /// A grey hint while it's empty, its colour, and how far right of the text's start it sits.
    pub hint: Option<String>,
    pub hint_color: Rgba,
    pub hint_dx: f32,
    /// WPF's TextBox keeps its text this far in from its sides (TextBoxView's margin).
    pub inset: f32,
    /// A password box (WPF's PasswordBox): every character drawn as this one, and nothing copied out.
    pub mask: Option<char>,
}

impl EditStyle {
    /// 13 px text in the theme's colours, the accent for the selection.
    pub fn new(t: &Theme) -> EditStyle {
        EditStyle {
            size: 13.0, weight: Weight::Normal, family: Family::Text, fg: t.fg, selection: t.accent, hint: None,
            hint_color: t.sub, hint_dx: 1.0, inset: INSET, mask: None,
        }
    }
}

/// WPF's TextBox puts its text 2 px in from the content area (the caret's room).
pub const INSET: f32 = 2.0;

/// What happened in a pass.
#[derive(Clone, Copy, Debug, Default)]
pub struct EditOut {
    /// The text changed (TextChanged).
    pub changed: bool,
    /// Enter was pressed in it.
    pub enter: bool,
    /// It has the keyboard.
    pub focused: bool,
    pub hovered: bool,
}

#[derive(Clone)]
struct Snap { chars: Vec<char>, caret: usize, anchor: usize }

#[derive(Clone, Copy, PartialEq, Eq)]
enum Op { None, Type, Delete, Other }

/// The box's state: its text, caret and selection, undo.
pub struct Edit {
    chars: Vec<char>,
    caret: usize,
    anchor: usize,
    scroll: f32,
    undo: Vec<Snap>,
    redo: Vec<Snap>,
    last_op: Op,
    blink_from: Instant,
    timer: Rc<Cell<usize>>,
    last_down: Option<(f32, f32)>,
    ime_at: Option<(i32, i32, i32)>,
    was_focused: bool,
    /// Set from the style each pass: the text is a password.
    masked: bool,
}

impl Default for Edit { fn default() -> Self { Edit::new("") } }

impl Edit {
    pub fn new(text: &str) -> Edit {
        let chars: Vec<char> = text.chars().collect();
        let n = chars.len();
        Edit {
            chars, caret: n, anchor: n, scroll: 0.0, undo: Vec::new(), redo: Vec::new(), last_op: Op::None,
            blink_from: Instant::now(), timer: Rc::new(Cell::new(0)), last_down: None, ime_at: None, was_focused: false, masked: false,
        }
    }

    pub fn text(&self) -> String { self.chars.iter().collect() }

    /// The text as drawn: the password's mask character once per character, or the text.
    fn shown(&self, mask: Option<char>) -> String {
        match mask { Some(m) => std::iter::repeat(m).take(self.chars.len()).collect(), None => self.text() }
    }
    pub fn is_empty(&self) -> bool { self.chars.is_empty() }

    /// Replace the text (the caret goes to its end); not an edit you can undo.
    pub fn set_text(&mut self, s: &str) {
        self.chars = s.chars().collect();
        self.caret = self.chars.len();
        self.anchor = self.caret;
        self.undo.clear();
        self.redo.clear();
        self.last_op = Op::None;
    }

    pub fn select_all(&mut self) { self.anchor = 0; self.caret = self.chars.len(); }
    /// Put the caret at a character index (CaretIndex).
    pub fn set_caret(&mut self, i: usize) { self.caret = i.min(self.chars.len()); self.anchor = self.caret; }
    pub fn caret(&self) -> usize { self.caret }
    pub fn selection(&self) -> (usize, usize) { (self.caret.min(self.anchor), self.caret.max(self.anchor)) }

    /// Give it the keyboard (Keyboard.Focus).
    pub fn focus(&mut self, ui: &mut Ui, key: impl Hash) {
        ui.st.focus = Some(id(("edit", id(key))));
        self.blink_from = Instant::now();
    }

    // ───────────────────────── editing ─────────────────────────

    fn save(&mut self, op: Op) {
        if op != Op::Type || self.last_op != Op::Type {
            self.undo.push(Snap { chars: self.chars.clone(), caret: self.caret, anchor: self.anchor });
            if self.undo.len() > 100 { self.undo.remove(0); }
        }
        self.redo.clear();
        self.last_op = op;
    }

    fn delete_selection(&mut self) -> bool {
        let (a, b) = self.selection();
        if a == b { return false; }
        self.chars.drain(a..b);
        self.caret = a;
        self.anchor = a;
        true
    }

    fn insert(&mut self, s: &[char], op: Op) {
        self.save(op);
        self.delete_selection();
        // One line: line breaks in pasted text go (as WPF's TextBox with AcceptsReturn off keeps only the first line).
        let mut s: Vec<char> = s.to_vec();
        if let Some(p) = s.iter().position(|&c| c == '\r' || c == '\n') { s.truncate(p); }
        s.retain(|&c| c >= ' ' && c != '\u{7f}');
        let at = self.caret;
        self.chars.splice(at..at, s.iter().copied());
        self.caret = at + s.len();
        self.anchor = self.caret;
    }

    fn is_word(c: char) -> bool { c.is_alphanumeric() || c == '_' }

    /// The start of the word before `i` (Ctrl+Left): back over spaces, then over a run of one kind.
    fn word_left(&self, mut i: usize) -> usize {
        while i > 0 && self.chars[i - 1].is_whitespace() { i -= 1; }
        if i == 0 { return 0; }
        let w = Self::is_word(self.chars[i - 1]);
        while i > 0 && !self.chars[i - 1].is_whitespace() && Self::is_word(self.chars[i - 1]) == w { i -= 1; }
        i
    }

    /// The start of the next word (Ctrl+Right): over a run of one kind, then over spaces.
    fn word_right(&self, mut i: usize) -> usize {
        let n = self.chars.len();
        if i < n && !self.chars[i].is_whitespace() {
            let w = Self::is_word(self.chars[i]);
            while i < n && !self.chars[i].is_whitespace() && Self::is_word(self.chars[i]) == w { i += 1; }
        }
        while i < n && self.chars[i].is_whitespace() { i += 1; }
        i
    }

    /// The word around `i` (double-click).
    fn word_at(&self, i: usize) -> (usize, usize) {
        let n = self.chars.len();
        if n == 0 { return (0, 0); }
        let i = i.min(n - 1);
        let kind = |c: char| if c.is_whitespace() { 0 } else if Self::is_word(c) { 1 } else { 2 };
        let k = kind(self.chars[i]);
        let (mut a, mut b) = (i, i + 1);
        while a > 0 && kind(self.chars[a - 1]) == k { a -= 1; }
        while b < n && kind(self.chars[b]) == k { b += 1; }
        // A word takes the spaces after it, as WPF's double-click does.
        if k == 1 { while b < n && self.chars[b] == ' ' { b += 1; } }
        (a, b)
    }

    fn selected(&self) -> String { let (a, b) = self.selection(); self.chars[a..b].iter().collect() }

    /// A key, with the modifiers held. True if the text changed.
    fn key(&mut self, vk: u32, ctrl: bool, shift: bool) -> bool {
        let n = self.chars.len();
        let mv = |e: &mut Edit, to: usize| { e.caret = to; if !shift { e.anchor = to; } e.last_op = Op::Other; };
        let (a, b) = self.selection();
        match VIRTUAL_KEY(vk as u16) {
            VK_LEFT => {
                let to = if ctrl { self.word_left(self.caret) } else if !shift && a != b { a } else { self.caret.saturating_sub(1) };
                mv(self, to);
            }
            VK_RIGHT => {
                let to = if ctrl { self.word_right(self.caret) } else if !shift && a != b { b } else { (self.caret + 1).min(n) };
                mv(self, to);
            }
            VK_HOME => mv(self, 0),
            VK_END => mv(self, n),
            VK_BACK => {
                if a != b { self.save(Op::Delete); self.delete_selection(); return true; }
                if self.caret == 0 { return false; }
                let from = if ctrl { self.word_left(self.caret) } else { self.caret - 1 };
                self.save(Op::Delete);
                self.chars.drain(from..self.caret);
                self.caret = from;
                self.anchor = from;
                return true;
            }
            VK_DELETE if shift && !ctrl => { if a != b { if !self.masked { set_clipboard(&self.selected()); } self.save(Op::Delete); self.delete_selection(); return true; } }
            VK_DELETE => {
                if a != b { self.save(Op::Delete); self.delete_selection(); return true; }
                if self.caret >= n { return false; }
                let to = if ctrl { self.word_right(self.caret) } else { self.caret + 1 };
                self.save(Op::Delete);
                self.chars.drain(self.caret..to);
                self.anchor = self.caret;
                return true;
            }
            VK_INSERT if ctrl && !shift => { if a != b { if !self.masked { set_clipboard(&self.selected()); } } }
            VK_INSERT if shift && !ctrl => return self.paste(),
            _ if ctrl => match vk as u8 {
                b'A' => { self.select_all(); self.last_op = Op::Other; }
                b'C' => { if a != b { if !self.masked { set_clipboard(&self.selected()); } } }
                b'X' => { if a != b { if !self.masked { set_clipboard(&self.selected()); } self.save(Op::Delete); self.delete_selection(); return true; } }
                b'V' => return self.paste(),
                b'Z' if !shift => return self.undo(),
                b'Y' | b'Z' => return self.redo(),
                _ => {}
            },
            _ => {}
        }
        false
    }

    fn paste(&mut self) -> bool {
        let Some(s) = get_clipboard() else { return false };
        let c: Vec<char> = s.chars().collect();
        self.insert(&c, Op::Other);
        true
    }

    fn undo(&mut self) -> bool {
        let Some(s) = self.undo.pop() else { return false };
        self.redo.push(Snap { chars: self.chars.clone(), caret: self.caret, anchor: self.anchor });
        self.chars = s.chars; self.caret = s.caret; self.anchor = s.anchor;
        self.last_op = Op::Other;
        true
    }

    fn redo(&mut self) -> bool {
        let Some(s) = self.redo.pop() else { return false };
        self.undo.push(Snap { chars: self.chars.clone(), caret: self.caret, anchor: self.anchor });
        self.chars = s.chars; self.caret = s.caret; self.anchor = s.anchor;
        self.last_op = Op::Other;
        true
    }

    // ───────────────────────── the pass ─────────────────────────

    /// UTF-16 offset of a character index (DirectWrite counts in UTF-16).
    fn u16_at(&self, i: usize) -> u32 { self.chars[..i.min(self.chars.len())].iter().map(|c| c.len_utf16() as u32).sum() }

    fn char_at_u16(&self, u: u32) -> usize {
        let mut n = 0u32;
        for (i, c) in self.chars.iter().enumerate() {
            if n >= u { return i; }
            n += c.len_utf16() as u32;
        }
        self.chars.len()
    }

    fn caret_x(&self, t: &Text, i: usize) -> f32 {
        let (mut x, mut y) = (0.0f32, 0.0f32);
        let mut m = DWRITE_HIT_TEST_METRICS::default();
        // SAFETY: `t.layout` is a live DirectWrite layout the caller holds, and the outputs are locals.
        unsafe { let _ = t.layout.HitTestTextPosition(self.u16_at(i), false, &mut x, &mut y, &mut m); }
        x
    }

    fn index_at(&self, t: &Text, x: f32) -> usize {
        let (mut trailing, mut inside) = (BOOL(0), BOOL(0));
        let mut m = DWRITE_HIT_TEST_METRICS::default();
        // SAFETY: `t.layout` is a live DirectWrite layout the caller holds, and the outputs are locals.
        unsafe { let _ = t.layout.HitTestPoint(x, 1.0, &mut trailing, &mut inside, &mut m); }
        let pos = m.textPosition + if trailing.as_bool() { m.length } else { 0 };
        self.char_at_u16(pos)
    }

    /// Draw it in the text area (x, y, w, h) and handle its input. `key` tells it apart from other boxes in the view.
    pub fn ui(&mut self, ui: &mut Ui, key: impl Hash, x: f32, y: f32, w: f32, h: f32, st: &EditStyle) -> EditOut {
        let me = id(("edit", id(key)));
        let hit = ui.hit(me, x, y, w, h);
        ui.cursor(&hit, super::ctx::Cursor::IBeam);
        let mut out = EditOut { hovered: hit.hovered, ..Default::default() };
        let hwnd = ui.st.hwnd;
        let ctrl = GetKeyState(VK_CONTROL.0 as i32) < 0;
        let shift = GetKeyState(VK_SHIFT.0 as i32) < 0;
        let style = TextStyle { size: st.size, weight: st.weight, family: st.family, ellipsis: false, ..Default::default() };
        self.masked = st.mask.is_some();
        let tx = x + st.inset;
        let tw = (w - 2.0 * st.inset).max(1.0);

        // ── the mouse ──
        let new_press = ui.st.down && ui.st.down_id == Some(id(me)) && ui.st.down_at != self.last_down;
        if !ui.st.down { self.last_down = None; }
        if new_press {
            self.last_down = ui.st.down_at;
            ui.st.focus = Some(me);
            let t = ui.text(&self.shown(st.mask), &style);
            let at = ui.st.down_at.map(|p| self.index_at(&t, p.0 - tx + self.scroll)).unwrap_or(self.caret);
            if ui.st.double && self.masked { self.anchor = 0; self.caret = self.chars.len(); }
            else if ui.st.double { let (a, b) = self.word_at(at); self.anchor = a; self.caret = b; }
            else { self.caret = at; if !shift { self.anchor = at; } }
            self.last_op = Op::Other;
            self.blink_from = Instant::now();
        } else if let Some((mx, _)) = ui.dragging(me) {
            if !ui.st.double {
                let t = ui.text(&self.shown(st.mask), &style);
                let at = self.index_at(&t, mx - tx + self.scroll);
                if at != self.caret { self.caret = at; self.blink_from = Instant::now(); }
            }
        }

        // ── the keyboard ──
        let focused = ui.st.focus == Some(me);
        out.focused = focused;
        if focused {
            let keys: Vec<u32> = ui.keys().to_vec();
            let chars: Vec<char> = ui.chars().to_vec();
            let mut any = false;
            for vk in keys {
                if vk == VK_RETURN.0 as u32 { out.enter = true; continue; }
                if vk == VK_PROCESSKEY.0 as u32 { continue; }
                let before = (self.caret, self.anchor);
                if self.key(vk, ctrl, shift) { out.changed = true; }
                if before != (self.caret, self.anchor) || out.changed { any = true; }
            }
            let typed: Vec<char> = chars.into_iter().filter(|&c| c >= ' ' && c != '\u{7f}').collect();
            if !typed.is_empty() { self.insert(&typed, Op::Type); out.changed = true; any = true; }
            if any { self.blink_from = Instant::now(); }
        }
        if focused && !self.was_focused { self.blink_from = Instant::now(); }
        self.was_focused = focused;

        // ── drawing ──
        let s = self.shown(st.mask);
        let t = ui.text(&s, &style);
        let line_h = t.height;
        let ty = mid(ui, y, h, line_h);
        let cx = self.caret_x(&t, self.caret);
        // Keep the caret in view.
        if cx - self.scroll > tw - 1.0 { self.scroll = cx - tw + 1.0; }
        if cx - self.scroll < 0.0 { self.scroll = cx; }
        let max_scroll = (t.width - tw + 1.0).max(0.0);
        self.scroll = self.scroll.clamp(0.0, max_scroll);
        let ox = tx - self.scroll;

        let window_has_keys = GetFocus() == hwnd && hwnd != HWND::default();
        ui.c.clip(x, y, w, h, || {
            if self.chars.is_empty() {
                if let Some(hint) = &st.hint {
                    let ht = ui.g.text_with(hint, &TextStyle { ppd: ui.scale, ..style.clone() });
                    ui.c.text(&ht, tx + st.hint_dx, mid(ui, y, h, ht.height), st.hint_color);
                }
            }
            ui.c.text(&t, ox, ty, st.fg);
            let (a, b) = self.selection();
            // WPF hides an unfocused box's selection.
            if a != b && focused && window_has_keys {
                let (ua, ub) = (self.u16_at(a), self.u16_at(b));
                let mut n = 0u32;
                // SAFETY: `t.layout` is the live layout drawn just above; with no buffer this only counts the rectangles into the local `n`.
                unsafe { let _ = t.layout.HitTestTextRange(ua, ub - ua, 0.0, 0.0, None, &mut n); }
                let mut ms = vec![DWRITE_HIT_TEST_METRICS::default(); n.max(1) as usize];
                // SAFETY: `ms` has room for at least `n` rectangles and the binding passes its real length, so DirectWrite writes no more than fits.
                unsafe { let _ = t.layout.HitTestTextRange(ua, ub - ua, 0.0, 0.0, Some(&mut ms), &mut n); }
                for m in ms.iter().take(n as usize) {
                    ui.c.fill_rect(ox + m.left, ty + m.top, m.width, m.height, st.selection.alpha(0.4));
                }
            }
        });

        if focused && window_has_keys {
            // SAFETY: takes and returns plain numbers; nothing of ours is touched.
            let blink = unsafe { GetCaretBlinkTime() };
            let on = if blink == 0 || blink == u32::MAX { true } else {
                let ms = self.blink_from.elapsed().as_millis() as u64;
                let phase = ms / blink as u64;
                // Wake for the next change (a timer, not frames: nothing else moves).
                if self.timer.get() == 0 {
                    let wait = (blink as u64 - ms % blink as u64).max(1) as u32;
                    let cell = self.timer.clone();
                    let id = super::after(wait, move || { cell.set(0); Panel(hwnd).invalidate(); });
                    self.timer.set(id);
                }
                phase % 2 == 0
            };
            let caret_px = ui.snap(ox + cx);
            if on && caret_px >= x - 0.5 && caret_px <= x + w {
                // SystemParameters.CaretWidth: one pixel.
                ui.c.fill_rect(caret_px, ty, 1.0 / ui.scale, line_h, st.fg);
            }
            // The IME's window at the caret, in this box's size.
            let k = ui.scale;
            let at = ((caret_px * k).round() as i32, (ty * k).round() as i32, (line_h * k).round() as i32);
            if self.ime_at != Some(at) {
                self.ime_at = Some(at);
                place_ime(hwnd, at.0, at.1, at.2, st.size * k);
            }
        } else {
            self.ime_at = None;
        }
        out
    }
}

/// Put the input method's composition and candidate windows at the caret (client pixels).
fn place_ime(hwnd: HWND, x: i32, y: i32, h: i32, font_px: f32) {
    // SAFETY: `hwnd` is the window whose box has the keyboard; the input context is released once after use, and every struct is a local (the face name, 8 units, fits the 32 of lfFaceName).
    unsafe {
        let imc = ImmGetContext(hwnd);
        if imc.is_invalid() { return; }
        let comp = COMPOSITIONFORM { dwStyle: CFS_POINT, ptCurrentPos: POINT { x, y }, rcArea: RECT::default() };
        let _ = ImmSetCompositionWindow(imc, &comp);
        let cand = CANDIDATEFORM {
            dwIndex: 0, dwStyle: CFS_EXCLUDE, ptCurrentPos: POINT { x, y },
            rcArea: RECT { left: x, top: y, right: x + 1, bottom: y + h },
        };
        let _ = ImmSetCandidateWindow(imc, &cand);
        let mut lf = LOGFONTW { lfHeight: -(font_px.round() as i32), lfCharSet: windows::Win32::Graphics::Gdi::DEFAULT_CHARSET, ..Default::default() };
        for (i, c) in "Segoe UI".encode_utf16().enumerate() { lf.lfFaceName[i] = c; }
        let _ = ImmSetCompositionFontW(imc, &lf);
        let _ = ImmReleaseContext(hwnd, imc);
    }
}

const CF_UNICODETEXT: u32 = 13;

/// Put text on the clipboard (tries a few times: another app may have it open for a moment).
pub fn set_clipboard(text: &str) -> bool {
    let bytes: Vec<u8> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    set_clipboard_data(CF_UNICODETEXT, &bytes)
}

/// A hidden window of this thread's to own what it puts on the clipboard: opened without one, EmptyClipboard leaves
/// no owner and Windows may refuse SetClipboardData. (WinForms, in the C#, has OLE's own hidden window for this.)
fn clipboard_owner() -> Option<HWND> {
    thread_local! { static OWNER: Cell<Option<HWND>> = const { Cell::new(None) }; }
    OWNER.with(|o| {
        if o.get().is_none() {
            // SAFETY: "STATIC" is a system class, so no window procedure of ours runs; HWND_MESSAGE makes it a
            // message-only window that's never shown. It lives as long as the thread.
            let h = unsafe {
                CreateWindowExW(WINDOW_EX_STYLE(0), windows::core::w!("STATIC"), None, WINDOW_STYLE(0), 0, 0, 0, 0, HWND_MESSAGE, None, None, None)
            };
            o.set(h.ok());
        }
        o.get()
    })
}

/// Put `bytes` on the clipboard as `format` (CF_UNICODETEXT, CF_HDROP …), replacing what's there.
pub fn set_clipboard_data(format: u32, bytes: &[u8]) -> bool {
    let owner = clipboard_owner();
    for i in 0..4 {
        // SAFETY: the block is `bytes.len()` long and we copy exactly that much into it. Once SetClipboardData
        // takes it, the clipboard owns it; if it doesn't, it's still ours and freed here.
        unsafe {
            if OpenClipboard(owner.unwrap_or_default()).is_ok() {
                let _ = EmptyClipboard();
                let mut ok = false;
                if let Ok(mem) = GlobalAlloc(GMEM_MOVEABLE, bytes.len()) {
                    let p = GlobalLock(mem) as *mut u8;
                    if !p.is_null() {
                        std::ptr::copy_nonoverlapping(bytes.as_ptr(), p, bytes.len());
                        let _ = GlobalUnlock(mem);
                        ok = SetClipboardData(format, HANDLE(mem.0)).is_ok();
                    }
                    if !ok { let _ = GlobalFree(mem); }
                }
                let _ = CloseClipboard();
                return ok;
            }
        }
        if i < 3 { std::thread::sleep(std::time::Duration::from_millis(40)); }
    }
    crate::log("clipboard: couldn't open it");
    false
}

/// The text on the clipboard, if there is some. Read on a thread of its own, given half a second: an app that put
/// it there "to be made when asked" (delayed rendering) is asked now, and one that hangs would freeze the UI thread.
pub fn get_clipboard() -> Option<String> {
    crate::sys::work::run_brief(500, read_clipboard, |_| {}).flatten()
}

fn read_clipboard() -> Option<String> {
    // SAFETY: the clipboard is open for the whole block and closed once; the block's text is read only while it's locked and never past GlobalSize, and copied out before the unlock.
    unsafe {
        OpenClipboard(None).ok()?;
        let mut out = None;
        if let Ok(h) = GetClipboardData(CF_UNICODETEXT) {
            let mem = windows::Win32::Foundation::HGLOBAL(h.0);
            let p = GlobalLock(mem) as *const u16;
            if !p.is_null() {
                // Up to the first 0, but never past the block: another app put it there, and may not have ended it.
                let cap = GlobalSize(mem) / 2;
                let mut n = 0;
                while n < cap && *p.add(n) != 0 { n += 1; }
                out = Some(String::from_utf16_lossy(std::slice::from_raw_parts(p, n)));
                let _ = GlobalUnlock(mem);
            }
        }
        let _ = CloseClipboard();
        out
    }
}

/// The box drawn around a text box, as BarDock's look.
#[derive(Clone, Copy)]
pub enum Frame {
    /// WPF's own TextBox (Settings' fields): square, 1 px border; under the mouse #7EB4EA, with the keyboard #569DE5.
    Wpf { bg: Rgba, border: Rgba },
    /// Rounded with a 1 px border that turns the accent with the keyboard (the weather card's box).
    Round { r: f32, bg: Rgba, border: Rgba, focus: Rgba },
}

/// Draw a frame at (x, y, w, h) for a box in the state `o` (from the last pass: draw it before the edit).
pub fn frame(ui: &mut Ui, f: Frame, x: f32, y: f32, w: f32, h: f32, focused: bool, hovered: bool) {
    match f {
        Frame::Wpf { bg, border } => {
            ui.c.fill_rect(x, y, w, h, bg);
            let b = if focused { Rgba(0x56, 0x9D, 0xE5, 255) } else if hovered { Rgba(0x7E, 0xB4, 0xEA, 255) } else { border };
            ui.c.edge_round(x, y, w, h, 0.0, b);
        }
        Frame::Round { r, bg, border, focus } => {
            ui.c.fill_round(x, y, w, h, r, bg);
            ui.c.edge_round(x, y, w, h, r, if focused { focus } else { border });
        }
    }
}

/// Whether the edit with this key has the keyboard (for drawing its frame before it).
pub fn has_focus(ui: &Ui, key: impl Hash) -> bool { ui.st.focus == Some(id(("edit", id(key)))) }
/// The id an edit has the focus by (a Tab stop's id).
pub fn focus_id(key: impl Hash) -> u64 { id(("edit", id(key))) }
