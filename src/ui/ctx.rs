//! The immediate-mode side of the UI layer: a view draws itself and handles its input in the same pass.
//!
//! ```ignore
//! fn ui(&mut self, ui: &mut Ui) {
//!     let t = crate::ui::theme();
//!     ui.c.fill_round(0.0, 0.0, ui.w, ui.h, t.card_radius, t.card_bg);
//!     let row = ui.hit("wifi", 5.0, 5.0, 200.0, 28.0);
//!     if row.hovered { ui.c.fill_round(5.0, 5.0, 200.0, 28.0, 7.0, t.fg.alpha(0.1)); }
//!     ui.label("Wi-Fi", 20.0, 11.0, &TextStyle::default(), t.fg);
//!     if row.clicked { /* ... */ ui.redraw(); }
//! }
//! ```
//!
//! Hover comes from where things were in the last pass, so a pass is only redrawn when what's under the pointer
//! changes (or the view asks). Animations (`smooth`, `tween`) keep frames coming until they settle.

use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::time::Instant;

use windows::Win32::UI::Input::KeyboardAndMouse::{VK_RETURN, VK_SHIFT, VK_SPACE, VK_TAB};

use crate::gfx::{Canvas, Gfx, Icon, Rgba, Text, TextStyle};
use crate::win::GetKeyState;

use super::anim::{Ease, Smooth, Tween};
use super::panel::{BlurShape, Visual};

/// An id for something a view draws: any hashable value (a string, a tuple of a name and an index …).
pub fn id(v: impl Hash) -> u64 { let mut h = DefaultHasher::new(); v.hash(&mut h); h.finish() }

/// What the pointer is doing to a rectangle registered with `Ui::hit`.
#[derive(Clone, Copy, Debug, Default)]
pub struct Hit {
    pub hovered: bool,
    /// The button is down on it (and the pointer still over it).
    pub pressed: bool,
    /// Pressed and released on it (this pass).
    pub clicked: bool,
    #[allow(dead_code)]
    pub double: bool,
    pub right_clicked: bool,
    /// The middle button went up on it (this pass).
    pub middle_clicked: bool,
    /// Its key (`id` of what was passed to `Ui::hit`).
    pub id: u64,
}

/// Input and per-panel memory (animations, text layouts) kept between passes.
/// A pointer shape over part of a panel.
#[allow(dead_code)]
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Cursor { #[default] Arrow, IBeam, Hand, SizeWE, SizeNS }

pub struct State {
    pub mouse: Option<(f32, f32)>,
    pub down: bool,
    pub down_at: Option<(f32, f32)>,
    pub down_id: Option<u64>,
    pub click: Option<(f32, f32)>,
    pub double: bool,
    pub right: Option<(f32, f32)>,
    pub middle: Option<(f32, f32)>,
    pub wheel: f32,
    pub hwheel: f32,
    pub keys: Vec<u32>,
    pub chars: Vec<char>,
    pub deactivated: bool,
    pub scale: f32,
    pub animating: bool,
    hits: Vec<(u64, [f32; 4])>,
    prev_hits: Vec<(u64, [f32; 4])>,
    hover: Option<u64>,
    hover_was: Option<u64>,
    wants_mouse: bool,
    smooth: HashMap<u64, Smooth>,
    tweens: HashMap<u64, Tween>,
    texts: HashMap<u64, Text>,
    pub focus: Option<u64>,
    /// Stops for the Tab key, in order, this pass and the last: (id, rect).
    tabs: Vec<(u64, [f32; 4])>,
    prev_tabs: Vec<(u64, [f32; 4])>,
    /// The stop the Tab key last moved the focus to (its focus ring shows while it keeps the focus).
    tab_focus: Option<u64>,
    /// The Tab key moved the focus before this pass.
    tabbed: bool,
    /// Tab goes to the view instead (a shortcut box listening for keys); a view sets it for its next pass.
    pub tab_off: bool,
    pub opened: Instant,
    /// Free-form memory for views (scroll offsets and the like), by id.
    pub mem: HashMap<u64, f32>,
    /// The pointer shape asked for this frame (`Ui::cursor`), and the one in use.
    pub cursor_next: Cursor,
    pub cursor: Cursor,
    /// The panel's window (for text input: the caret, the IME's window).
    pub hwnd: windows::Win32::Foundation::HWND,
    /// The first half of a character typed as two UTF-16 units (an emoji), waiting for the second.
    pub high: u16,
}

impl State {
    pub fn new(scale: f32) -> State {
        State {
            mouse: None, down: false, down_at: None, down_id: None, click: None, double: false, right: None, middle: None, wheel: 0.0, hwheel: 0.0,
            keys: Vec::new(), chars: Vec::new(), deactivated: false, scale, animating: false, hits: Vec::new(), prev_hits: Vec::new(),
            hover: None, hover_was: None, wants_mouse: false, smooth: HashMap::new(), tweens: HashMap::new(), texts: HashMap::new(),
            focus: None, tabs: Vec::new(), prev_tabs: Vec::new(), tab_focus: None, tabbed: false, tab_off: false, opened: Instant::now(), mem: HashMap::new(), hwnd: Default::default(), high: 0, cursor_next: Cursor::Arrow, cursor: Cursor::Arrow,
        }
    }

    fn top_at(hits: &[(u64, [f32; 4])], p: (f32, f32)) -> Option<u64> {
        hits.iter().rev().find(|(_, r)| p.0 >= r[0] && p.1 >= r[1] && p.0 < r[0] + r[2] && p.1 < r[1] + r[3]).map(|h| h.0)
    }

    /// The pointer moved (None: left the panel). True if the panel needs drawing again.
    pub fn pointer(&mut self, p: Option<(f32, f32)>) -> bool {
        self.mouse = p;
        let h = p.and_then(|p| Self::top_at(&self.prev_hits, p));
        let changed = h != self.hover;
        self.hover = h;
        changed || self.wants_mouse || self.down
    }

    pub fn press(&mut self, p: (f32, f32), double: bool) {
        self.mouse = Some(p);
        self.down = true;
        self.down_at = Some(p);
        self.double = double;
        self.down_id = Self::top_at(&self.prev_hits, p);
        self.hover = self.down_id;
    }

    pub fn release(&mut self, p: (f32, f32)) {
        self.mouse = Some(p);
        if self.down { self.click = Some(p); }
        self.down = false;
    }

    pub(super) fn begin(&mut self, _dt: f32) {
        self.hits.clear();
        self.tabs.clear();
        self.tab_keys();
        self.animating = false;
        self.wants_mouse = false;
        self.hover_was = self.hover;
        self.cursor_next = Cursor::Arrow;
    }

    pub(super) fn end(&mut self) {
        self.cursor = self.cursor_next;
        self.prev_hits = std::mem::take(&mut self.hits);
        self.prev_tabs = std::mem::take(&mut self.tabs);
        // What's under the pointer may have moved under it.
        self.hover = self.mouse.and_then(|p| Self::top_at(&self.prev_hits, p));
        self.click = None;
        self.double = false;
        self.right = None;
        self.middle = None;
        self.wheel = 0.0;
        self.hwheel = 0.0;
        self.keys.clear();
        self.chars.clear();
        self.deactivated = false;
        if !self.down { self.down_id = None; }
        if self.texts.len() > 400 { self.texts.clear(); }
    }

    /// Tab and Shift+Tab move the focus through the last pass's stops, round and round (a WPF window's Cycle). A view
    /// with no stops gets the Tab key itself.
    fn tab_keys(&mut self) {
        self.tabbed = false;
        let tab = VK_TAB.0 as u32;
        if self.tab_off || self.prev_tabs.is_empty() || !self.keys.contains(&tab) { return; }
        let n = self.prev_tabs.len();
        let back = GetKeyState(VK_SHIFT.0 as i32) < 0;
        let presses = self.keys.iter().filter(|&&k| k == tab).count();
        for _ in 0..presses {
            let at = self.focus.and_then(|f| self.prev_tabs.iter().position(|t| t.0 == f));
            let next = match (at, back) { (None, false) => 0, (None, true) => n - 1, (Some(i), false) => (i + 1) % n, (Some(i), true) => (i + n - 1) % n };
            self.focus = Some(self.prev_tabs[next].0);
        }
        self.tab_focus = self.focus;
        self.tabbed = true;
        self.keys.retain(|&k| k != tab);
        self.chars.retain(|&c| c != '\t');
    }

    /// Whether the thing under the pointer changed during the pass (then it's drawn again).
    pub(super) fn hover_changed(&self) -> bool { self.hover != self.hover_was }
}

/// What a view asks of its panel during a pass; done once the pass ends.
#[derive(Default)]
pub struct Ctl {
    pub close: bool,
    pub redraw: bool,
    pub move_to: Option<(i32, i32)>,
    pub size: Option<(f32, f32)>,
    pub blur: Option<Vec<BlurShape>>,
    pub region: Option<Vec<[f32; 4]>>,
    pub visual: Option<Visual>,
    /// The tooltip of what's under the pointer (`Ui::tip`): its hit's key and text.
    pub tip: Option<(u64, String)>,
}

/// A pass over a view: the canvas to draw on, and the input.
pub struct Ui<'a> {
    pub g: &'a Gfx,
    /// The canvas, in DIPs.
    pub c: &'a Canvas<'a>,
    pub st: &'a mut State,
    pub ctl: &'a mut Ctl,
    /// The panel's size, DIPs.
    #[allow(dead_code)]
    pub w: f32,
    #[allow(dead_code)]
    pub h: f32,
    /// Device pixels per DIP.
    pub scale: f32,
    /// Seconds since the last frame (0 for a pass that input caused).
    pub dt: f32,
}

impl<'a> Ui<'a> {
    pub(super) fn new(g: &'a Gfx, c: &'a Canvas<'a>, st: &'a mut State, ctl: &'a mut Ctl, w: f32, h: f32, scale: f32, dt: f32) -> Ui<'a> {
        Ui { g, c, st, ctl, w, h, scale, dt }
    }

    // ---- The panel ----

    pub fn close(&mut self) { self.ctl.close = true; }
    /// Draw again after this pass (something changed that this pass drew the old way).
    pub fn redraw(&mut self) { self.ctl.redraw = true; }
    /// Keep frames coming (something moves on its own, like an equaliser).
    pub fn animate(&mut self) { self.st.animating = true; }
    pub fn set_size(&mut self, w: f32, h: f32) { self.ctl.size = Some((w, h)); }
    /// Move the panel (screen pixels).
    pub fn move_to(&mut self, x: i32, y: i32) { self.ctl.move_to = Some((x, y)); }
    /// The shapes blurred behind the content (DIPs). Set them every pass they might change; unchanged ones cost nothing.
    pub fn blur(&mut self, shapes: &[BlurShape]) { self.ctl.blur = Some(shapes.to_vec()); }
    /// Where the panel takes the mouse (DIPs); elsewhere clicks go to what's behind.
    pub fn region(&mut self, rects: &[[f32; 4]]) { self.ctl.region = Some(rects.to_vec()); }
    /// Move, scale and fade the whole panel with its blur (opening and closing animations).
    pub fn visual(&mut self, v: Visual) { self.ctl.visual = Some(v); }
    /// Seconds since the panel opened.
    pub fn time(&self) -> f32 { self.st.opened.elapsed().as_secs_f32() }
    /// Round a coordinate to whole device pixels (WPF's layout rounding).
    pub fn snap(&self, v: f32) -> f32 { (v * self.scale).round() / self.scale }

    // ---- Input ----

    /// Register a rectangle that reacts to the pointer, and get what the pointer is doing to it. Later ones are on
    /// top of earlier ones.
    /// Show this pointer shape while `hit` is hovered (an I-beam over a text box, say).
    pub fn cursor(&mut self, hit: &Hit, c: Cursor) { if hit.hovered { self.st.cursor_next = c; } }

    /// A tooltip for `hit` (shown after a moment while the pointer rests on it; see tip.rs).
    pub fn tip(&mut self, hit: &Hit, text: impl Into<String>) { if hit.hovered { self.ctl.tip = Some((hit.id, text.into())); } }

    pub fn hit(&mut self, key: impl Hash, x: f32, y: f32, w: f32, h: f32) -> Hit {
        let k = id(key);
        self.st.hits.push((k, [x, y, w, h]));
        let inside = |p: Option<(f32, f32)>| p.map(|p| p.0 >= x && p.1 >= y && p.0 < x + w && p.1 < y + h).unwrap_or(false);
        let hovered = self.st.hover == Some(k);
        Hit {
            hovered,
            pressed: self.st.down && self.st.down_id == Some(k) && inside(self.st.mouse),
            clicked: self.st.down_id == Some(k) && inside(self.st.click),
            double: self.st.double && self.st.down_id == Some(k),
            right_clicked: hovered && inside(self.st.right),
            middle_clicked: hovered && inside(self.st.middle),
            id: k,
        }
    }

    /// The pointer, DIPs (and redraw on every move while the view reads it).
    pub fn mouse(&mut self) -> Option<(f32, f32)> { self.st.wants_mouse = true; self.st.mouse }

    /// While the button went down on `key` and is still held: where the pointer is (it may be outside).
    pub fn dragging(&mut self, key: impl Hash) -> Option<(f32, f32)> {
        let k = id(key);
        if self.st.down && self.st.down_id == Some(k) { self.st.wants_mouse = true; self.st.mouse } else { None }
    }

    /// Wheel notches over a rectangle this pass (taken: a second call gets 0).
    pub fn wheel_in(&mut self, x: f32, y: f32, w: f32, h: f32) -> f32 {
        match self.st.mouse { Some(p) if p.0 >= x && p.1 >= y && p.0 < x + w && p.1 < y + h => std::mem::take(&mut self.st.wheel), _ => 0.0 }
    }

    // ---- Keyboard focus ----

    /// A stop for the Tab key (WPF's Focusable): Tab moves the focus through the stops in the order a pass registers
    /// them. The rectangle is where it is, even if it's scrolled out of sight.
    pub fn tab_stop(&mut self, id: u64, x: f32, y: f32, w: f32, h: f32) { self.st.tabs.push((id, [x, y, w, h])); }
    /// Give `id` the focus (as a click on a control that takes it does: no focus ring).
    pub fn take_focus(&mut self, id: u64) { self.st.focus = Some(id); }
    /// Whether `id` has the focus and the Tab key put it there: WPF draws its focus rectangle only then.
    pub fn focus_ring(&self, id: u64) -> bool { self.st.focus == Some(id) && self.st.tab_focus == Some(id) }
    /// Enter or Space while `id` has the focus: it acts as if clicked. Taken: a second call gets false.
    pub fn activated(&mut self, id: u64) -> bool {
        if self.st.focus != Some(id) { return false; }
        let (enter, space) = (VK_RETURN.0 as u32, VK_SPACE.0 as u32);
        if !self.st.keys.iter().any(|&k| k == enter || k == space) { return false; }
        self.st.keys.retain(|&k| k != enter && k != space);
        self.st.chars.retain(|&c| c != ' ' && c != '\r');
        true
    }
    /// How many stops this pass has registered so far.
    pub fn tab_count(&self) -> usize { self.st.tabs.len() }
    /// If the Tab key moved the focus before this pass to one of the stops registered since `from`: where it is (to
    /// scroll it into view).
    pub fn tabbed_to(&self, from: usize) -> Option<[f32; 4]> {
        if !self.st.tabbed { return None; }
        self.st.tabs.get(from..)?.iter().find(|t| Some(t.0) == self.st.focus).map(|t| t.1)
    }
    /// The keyboard has been moving the focus (stops out of sight count too, then).
    pub fn tabbing(&self) -> bool { self.st.tab_focus.is_some() }

    /// Keys pressed (virtual-key codes) and characters typed since the last pass.
    pub fn keys(&self) -> &[u32] { &self.st.keys }
    pub fn key(&self, vk: u32) -> bool { self.st.keys.contains(&vk) }
    pub fn chars(&self) -> &[char] { &self.st.chars }
    /// Another window took the keyboard, or there was a click elsewhere (for panels that don't close on their own).
    pub fn deactivated(&self) -> bool { self.st.deactivated }

    // ---- Animation ----

    /// A value easing towards `target` (Anim.cs's Smooth, speed 14 there by default).
    pub fn smooth(&mut self, key: impl Hash, target: f32, speed: f32) -> f32 {
        let s = self.st.smooth.entry(id(key)).or_insert_with(|| Smooth::new(target, speed));
        s.target = target;
        if self.dt > 0.0 { s.step(self.dt); }
        if (s.value - s.target).abs() >= 0.01 { self.st.animating = true; }
        s.value
    }

    /// A value animated to `target` over `ms` (WPF's DoubleAnimation). The first call starts at `from`
    /// (so a row can fade in), later ones go on from wherever it is.
    pub fn tween(&mut self, key: impl Hash, from: f32, target: f32, ms: u32, ease: Ease) -> f32 {
        let t = self.st.tweens.entry(id(key)).or_insert_with(|| Tween::new(from));
        t.to(target, ms, ease);
        if t.moving() { self.st.animating = true; }
        t.value()
    }

    /// Jump an animation to a value (no animation).
    pub fn snap_anim(&mut self, key: impl Hash, v: f32) {
        let k = id(key);
        if let Some(t) = self.st.tweens.get_mut(&k) { t.set(v); }
        if let Some(s) = self.st.smooth.get_mut(&k) { s.value = v; s.target = v; }
    }

    // ---- Drawing ----

    /// A text layout (cached by the panel while it's open), at this panel's DPI.
    pub fn text(&mut self, s: &str, st: &TextStyle) -> Text {
        let mut st = st.clone();
        st.ppd = self.scale;
        // Hashed in place: building the key used to copy the string and print the whole style, for every label of
        // every frame.
        let key = id((s, st.size.to_bits(), st.weight as u8, st.family as u8, st.tabular, st.classic, st.ppd.to_bits(),
            st.max_w.map(f32::to_bits), st.wrap, st.ellipsis, st.align));
        if let Some(t) = self.st.texts.get(&key) { return t.clone(); }
        let t = self.g.text_with(s, &st);
        self.st.texts.insert(key, t.clone());
        t
    }

    /// Draw text with its top-left at (x, y); returns its size.
    pub fn label(&mut self, s: &str, x: f32, y: f32, st: &TextStyle, c: Rgba) -> (f32, f32) {
        let t = self.text(s, st);
        self.c.text(&t, x, y, c);
        (t.width, t.height)
    }

    /// Draw text centred vertically in a box of height h starting at y.
    pub fn label_mid(&mut self, s: &str, x: f32, y: f32, h: f32, st: &TextStyle, c: Rgba) -> (f32, f32) {
        let t = self.text(s, st);
        let ty = self.snap(y + (h - t.height) / 2.0);
        self.c.text(&t, x, ty, c);
        (t.width, t.height)
    }

    /// A 24×24-grid line icon (theme::icons) at `size`, stroked `thickness` thick (BarDock's Icons.Line, 1.6 by default).
    pub fn icon(&self, d: &str, x: f32, y: f32, size: f32, thickness: f32, c: Rgba) { self.c.line_icon(d, x, y, size, thickness, c); }

    /// An app's or a file's icon.
    pub fn image(&self, icon: &Icon, x: f32, y: f32, w: f32, h: f32) { self.c.bitmap_hq(icon, x, y, w, h); }

    // ---- Controls drawn the way BarDock draws them ----

    /// GlassMenu's switch: 28 × 16, a 12 px white knob, sliding over 160 ms. Returns its size; flip `on` yourself
    /// when the row is clicked.
    pub fn switch(&mut self, key: impl Hash, x: f32, y: f32, on: bool, on_bg: Rgba, off_bg: Rgba) -> (f32, f32) {
        let k = id(key);
        let t = self.tween(("switch", k), if on { 1.0 } else { 0.0 }, if on { 1.0 } else { 0.0 }, 160, Ease::CubicInOut);
        let bg = lerp(off_bg, on_bg, t);
        self.c.fill_round(x, y, 28.0, 16.0, 8.0, bg);
        self.c.fill_ellipse(x + 2.0 + 12.0 * t + 6.0, y + 8.0, 6.0, 6.0, Rgba(255, 255, 255, 255));
        (28.0, 16.0)
    }

    /// A horizontal slider (value 0..1) in a box; dragging or clicking it sets the value, returned when it changed.
    #[allow(dead_code)]
    pub fn slider_input(&mut self, key: impl Hash + Copy, x: f32, y: f32, w: f32, h: f32, value: f32) -> Option<f32> {
        let hit = self.hit(key, x, y, w, h);
        if let Some((mx, _)) = self.dragging(key) {
            let v = ((mx - x) / w).clamp(0.0, 1.0);
            if (v - value).abs() > 1e-4 { return Some(v); }
        }
        if hit.clicked { if let Some((mx, _)) = self.st.click { return Some(((mx - x) / w).clamp(0.0, 1.0)); } }
        None
    }

    /// Scrolling: the offset (DIPs, 0..content_h - view_h) of a scrolled area, moved by the wheel over it.
    /// Draw its content inside `ui.c.clip(...)` moved up by the offset.
    pub fn scroll(&mut self, key: impl Hash, x: f32, y: f32, w: f32, h: f32, content_h: f32) -> f32 {
        let k = id(("scroll", id(key)));
        let max = (content_h - h).max(0.0);
        let mut target = *self.st.mem.get(&k).unwrap_or(&0.0);
        let notches = self.wheel_in(x, y, w, h);
        if notches != 0.0 { target = (target - notches * 48.0).clamp(0.0, max); }
        target = target.clamp(0.0, max);
        self.st.mem.insert(k, target);
        self.smooth(("scrollpos", k), target, 18.0).clamp(0.0, max)
    }
}

/// Between two colours (Theme.Lerp).
pub fn lerp(a: Rgba, b: Rgba, t: f32) -> Rgba {
    let t = t.clamp(0.0, 1.0);
    let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Rgba(m(a.0, b.0), m(a.1, b.1), m(a.2, b.2), m(a.3, b.3))
}
