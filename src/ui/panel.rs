//! Glass panels: the windows menus, cards, the Control Center and Settings are drawn in.
//!
//! A panel is two windows, as BarDock's Backdrop.cs does it: the content (composition visuals in a
//! no-redirection-bitmap window, drawn by DWM on the graphics card) and, just below it, a see-through window that
//! holds only the blur (the host backdrop brush, clipped to rounded rectangles). The content is drawn with
//! Direct2D into one composition surface, again only when something changed (the pointer moved onto another
//! row, a value changed, an animation is running); opening and closing animations move, scale and fade the
//! visuals, which costs no drawing at all.
//!
//! What's in a panel is a `View`: one function that draws it and handles its input in the same pass (an
//! "immediate mode" UI, see ctx.rs). Coordinates are DIPs from the panel's top-left; the panel scales them to its
//! monitor's DPI.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Instant;

use windows::core::{w, Interface};
use windows::Foundation::Numerics::{Vector2, Vector3};
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::WinRT::Composition::*;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use super::ctx::{Ctl, State, Ui};
use super::gpu;
use crate::win::{DestroyWindow, GetDpiForMonitor, GetWindowRect, KillTimer, MonitorFromPoint, PostMessageW, ReleaseCapture, SetCapture, SetForegroundWindow, SetTimer, SetWindowPos, ShowWindow, UnhookWindowsHookEx};

/// What a panel shows. `ui` draws it and handles input in one pass; see ctx.rs for what `Ui` offers.
pub trait View {
    fn ui(&mut self, ui: &mut Ui);
    /// The panel has closed (its windows are going away).
    fn closed(&mut self) {}
}

/// A blurred shape behind a panel's content (Backdrop.cs's BlurShape), in DIPs. A radius of 0 at the top or the
/// bottom gives square corners there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BlurShape { pub x: f32, pub y: f32, pub w: f32, pub h: f32, pub r_top: f32, pub r_bottom: f32, pub opacity: f32 }

impl BlurShape {
    pub fn round(x: f32, y: f32, w: f32, h: f32, r: f32) -> BlurShape { BlurShape { x, y, w, h, r_top: r, r_bottom: r, opacity: 1.0 } }
}

/// How a panel opens.
#[derive(Clone, Debug)]
pub struct Opts {
    /// Top-left on screen, device pixels.
    pub x: i32,
    pub y: i32,
    /// Size in DIPs (the view may change it with `ui.set_size`).
    pub w: f32,
    pub h: f32,
    /// Take the keyboard (menus, search, Settings). A panel that doesn't stays out of the way of the app in front.
    pub activate: bool,
    /// Close when another window takes the keyboard, or (for one that doesn't activate) on a click elsewhere.
    pub dismiss: bool,
    /// Clicks inside this rectangle (screen pixels: the button that opened the panel) don't dismiss it, so the
    /// button can toggle it.
    pub anchor: Option<RECT>,
    /// A normal window (Settings): in the taskbar and Alt+Tab, not topmost.
    pub app_window: bool,
    pub title: String,
    /// Never under the pointer: clicks and hover go to what's beneath (a tooltip).
    pub passive: bool,
}

impl Default for Opts {
    fn default() -> Self { Opts { x: 0, y: 0, w: 200.0, h: 100.0, activate: false, dismiss: true, anchor: None, app_window: false, title: "BarDock".into(), passive: false } }
}

/// Moving, scaling and fading the whole panel (content and blur together), for opening and closing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Visual {
    pub scale: f32,
    /// The point it scales about, DIPs.
    pub cx: f32,
    pub cy: f32,
    pub opacity: f32,
    pub dx: f32,
    pub dy: f32,
}

impl Default for Visual { fn default() -> Self { Visual { scale: 1.0, cx: 0.0, cy: 0.0, opacity: 1.0, dx: 0.0, dy: 0.0 } } }

pub(super) struct Inner {
    pub hwnd: HWND,
    blur_hwnd: HWND,
    _target: DesktopWindowTarget,
    _btarget: DesktopWindowTarget,
    root: ContainerVisual,
    sprite: SpriteVisual,
    surface: CompositionDrawingSurface,
    sw: i32,
    sh: i32,
    blur_root: ContainerVisual,
    blurs: Vec<(SpriteVisual, CompositionRoundedRectangleGeometry)>,
    blur_key: Vec<BlurShape>,
    region_key: Vec<[i32; 4]>,
    visual: Visual,
    pub x: i32,
    pub y: i32,
    pub w: f32,
    pub h: f32,
    pub scale: f32,
    view: Box<dyn View>,
    pub st: State,
    opts: Opts,
    shown: bool,
    closing: bool,
    last_frame: Instant,
}

thread_local! {
    static PANELS: RefCell<HashMap<isize, Rc<RefCell<Inner>>>> = RefCell::new(HashMap::new());
    static LATER: RefCell<Vec<Box<dyn FnOnce()>>> = const { RefCell::new(Vec::new()) };
    static HOOK: RefCell<Option<HHOOK>> = const { RefCell::new(None) };
}

/// Run `f` once the current message is handled: for anything that opens or closes panels or reaches into the
/// app's state from inside a view (which may be mid-draw, or called while the app is busy).
pub fn later(f: impl FnOnce() + 'static) { LATER.with(|l| l.borrow_mut().push(Box::new(f))); }

/// Run what `later` queued (the message loop calls this after every message).
pub fn run_later() {
    // What a closure queues runs in the same call, but only so many rounds: closures that keep queueing themselves
    // (waiting for something busy) would otherwise hold the message loop for ever. The rest runs after the next
    // message (the bar's 400 ms look brings one at the latest); posting one here would only turn the endless loop
    // into an endless stream of messages, which starves clicks and timers just the same.
    for _ in 0..32 {
        let v: Vec<_> = LATER.with(|l| std::mem::take(&mut *l.borrow_mut()));
        if v.is_empty() { return; }
        for f in v { f(); }
    }
}

thread_local! {
    static TIMERS: RefCell<HashMap<usize, Box<dyn FnOnce()>>> = RefCell::new(HashMap::new());
}

/// Run `f` once, `ms` milliseconds from now (a one-shot DispatcherTimer). Returns an id for `cancel_after`.
pub fn after(ms: u32, f: impl FnOnce() + 'static) -> usize {
    let id = SetTimer(HWND::default(), 0, ms.max(1), Some(timer_proc));
    if id != 0 { TIMERS.with(|t| t.borrow_mut().insert(id, Box::new(f))); }
    id
}

/// Forget a timer `after` started (nothing happens if it already ran).
pub fn cancel_after(id: usize) {
    if id == 0 { return; }
    let _ = KillTimer(HWND::default(), id);
    TIMERS.with(|t| t.borrow_mut().remove(&id));
}

unsafe extern "system" fn timer_proc(_h: HWND, _msg: u32, id: usize, _time: u32) {
    let _ = KillTimer(HWND::default(), id);
    // Run from the message loop (straight after this message), never inside whatever is borrowed now.
    if let Some(f) = TIMERS.with(|t| t.borrow_mut().remove(&id)) { later(f); }
}

const WM_OUTSIDE: u32 = WM_APP + 0x51;

/// A handle to an open panel (copyable; does nothing once the panel has closed).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Panel(pub HWND);

impl std::hash::Hash for Panel { fn hash<H: std::hash::Hasher>(&self, h: &mut H) { (self.0 .0 as isize).hash(h) } }

fn get(h: HWND) -> Option<Rc<RefCell<Inner>>> { PANELS.with(|p| p.borrow().get(&(h.0 as isize)).cloned()) }

/// For testing other display scales on a screen that is at 100%: BDRS_SCALE=1.5 makes everything lay out and draw
/// as on a 150% screen (the test VM's own scale can't be changed). None in normal use.
pub fn test_scale() -> Option<f32> {
    thread_local! { static S: Option<f32> = std::env::var("BDRS_SCALE").ok().and_then(|v| v.parse::<f32>().ok()).filter(|v| (0.5..=4.0).contains(v)); }
    S.with(|s| *s)
}

/// The scale (device pixels per DIP) of the monitor at a point on screen.
pub fn scale_at(x: i32, y: i32) -> f32 {
    if let Some(s) = test_scale() { return s; }
    let m = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST);
    let (mut dx, mut dy) = (96u32, 96u32);
    let _ = GetDpiForMonitor(m, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
    dx as f32 / 96.0
}

fn register() {
    use std::sync::Once;
    static ONCE: Once = Once::new();
    // SAFETY: the class structs are locals with their own size set, naming our own window procedures (both match WNDPROC) and static w!() names; Once makes sure they're registered only once.
    ONCE.call_once(|| unsafe {
        let hinst = GetModuleHandleW(None).unwrap();
        let cursor = LoadCursorW(None, IDC_ARROW).unwrap();
        RegisterClassExW(&WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32, style: CS_DBLCLKS, lpfnWndProc: Some(panel_proc), hInstance: hinst.into(),
            lpszClassName: w!("BarDockRsPanel"), hCursor: cursor, ..Default::default()
        });
        RegisterClassExW(&WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32, lpfnWndProc: Some(blur_proc), hInstance: hinst.into(),
            lpszClassName: w!("BarDockRsBlurHost"), hCursor: cursor, ..Default::default()
        });
    });
}

impl Panel {
    /// Open a panel showing `view`. It appears once its first pass has drawn it.
    pub fn open(view: impl View + 'static, o: Opts) -> Option<Panel> {
        register();
        let g = super::gfx();
        let scale = scale_at(o.x + 1, o.y + 1);
        let (pw, ph) = ((o.w * scale).ceil() as i32, (o.h * scale).ceil() as i32);
        // SAFETY: both windows are made here and kept in the panel's Inner; each DWM attribute gets a pointer to a local 4-byte value and that size, the title is a NUL-terminated Vec alive for the call, and the composition targets and visuals come from the Gfx's live compositor.
        unsafe {
            let hinst = GetModuleHandleW(None).ok()?;
            let blur_hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_NOREDIRECTIONBITMAP | if o.app_window { WINDOW_EX_STYLE(0) } else { WS_EX_TOPMOST },
                w!("BarDockRsBlurHost"), w!("BarDock blur"), WS_POPUP, o.x, o.y, pw, ph, None, None, hinst, None,
            ).ok()?;
            let on: i32 = 1;
            let _ = DwmSetWindowAttribute(blur_hwnd, DWMWINDOWATTRIBUTE(17), &on as *const _ as _, 4);
            let pref: i32 = 1;
            let _ = DwmSetWindowAttribute(blur_hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, &pref as *const _ as _, 4);
            let none: u32 = 0xFFFFFFFE;
            let _ = DwmSetWindowAttribute(blur_hwnd, DWMWA_BORDER_COLOR, &none as *const _ as _, 4);

            let mut ex = WS_EX_NOREDIRECTIONBITMAP;
            if !o.app_window { ex |= WS_EX_TOOLWINDOW | WS_EX_TOPMOST; }
            if !o.activate { ex |= WS_EX_NOACTIVATE; }
            let title: Vec<u16> = o.title.encode_utf16().chain([0]).collect();
            let hwnd = CreateWindowExW(ex, w!("BarDockRsPanel"), windows::core::PCWSTR(title.as_ptr()), WS_POPUP, o.x, o.y, pw, ph, None, None, hinst, None).ok()?;
            let _ = DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, &pref as *const _ as _, 4);
            let _ = DwmSetWindowAttribute(hwnd, DWMWA_BORDER_COLOR, &none as *const _ as _, 4);

            let interop: ICompositorDesktopInterop = g.compositor.cast().ok()?;
            let btarget = interop.CreateDesktopWindowTarget(blur_hwnd, false).ok()?;
            let blur_root = g.compositor.CreateContainerVisual().ok()?;
            btarget.SetRoot(&blur_root).ok()?;
            let target = interop.CreateDesktopWindowTarget(hwnd, false).ok()?;
            let root = g.compositor.CreateContainerVisual().ok()?;
            target.SetRoot(&root).ok()?;
            let surface = gpu::surface(&g, pw, ph).ok()?;
            let sprite = g.compositor.CreateSpriteVisual().ok()?;
            sprite.SetBrush(&gpu::brush(&g, &surface).ok()?).ok()?;
            sprite.SetSize(Vector2 { X: pw as f32, Y: ph as f32 }).ok()?;
            root.Children().ok()?.InsertAtTop(&sprite).ok()?;

            let inner = Inner {
                hwnd, blur_hwnd, _target: target, _btarget: btarget, root, sprite, surface, sw: pw, sh: ph, blur_root, blurs: Vec::new(),
                blur_key: Vec::new(), region_key: Vec::new(), visual: Visual::default(), x: o.x, y: o.y, w: o.w, h: o.h, scale,
                view: Box::new(view), st: State::new(scale), opts: o, shown: false, closing: false, last_frame: Instant::now(),
            };
            let mut inner = inner;
            inner.st.hwnd = hwnd;
            let rc = Rc::new(RefCell::new(inner));
            PANELS.with(|p| p.borrow_mut().insert(hwnd.0 as isize, rc.clone()));
            update_hook();
            pass(&rc, 0.0);
            Some(Panel(hwnd))
        }
    }

    /// (Asked from inside its own pass, it's being drawn: open.)
    pub fn is_open(&self) -> bool { get(self.0).map(|p| p.try_borrow().map(|p| !p.closing).unwrap_or(true)).unwrap_or(false) }

    /// Close it (its view gets `closed`).
    pub fn close(&self) {
        let h = self.0;
        let Some(rc) = get(h) else { return };
        let free = rc.try_borrow_mut().is_ok();
        drop(rc);
        if free { close_now(h) } else { later(move || close_now(h)) }
    }

    /// Draw it again (something the view shows changed).
    pub fn invalidate(&self) {
        let h = self.0;
        if let Some(rc) = get(h) {
            if rc.try_borrow_mut().is_ok() { pass(&rc, 0.0); } else { later(move || if let Some(rc) = get(h) { pass(&rc, 0.0) }); }
        }
    }

    /// Where it is on screen: x, y, width, height in pixels.
    #[allow(dead_code)]
    pub fn rect(&self) -> Option<(i32, i32, i32, i32)> {
        get(self.0).and_then(|p| p.try_borrow().ok().map(|p| (p.x, p.y, (p.w * p.scale).ceil() as i32, (p.h * p.scale).ceil() as i32)))
    }

    pub fn scale(&self) -> f32 { get(self.0).and_then(|p| p.try_borrow().ok().map(|p| p.scale)).unwrap_or(1.0) }

    /// The window holding its blur, just below the content: live window thumbnails go there (the dock's previews).
    pub fn blur_hwnd(&self) -> Option<HWND> { get(self.0).and_then(|p| p.try_borrow().ok().map(|p| p.blur_hwnd)) }

    /// Move it (screen pixels).
    #[allow(dead_code)]
    pub fn move_to(&self, x: i32, y: i32) {
        let h = self.0;
        let f = move || if let Some(rc) = get(h) { let mut p = rc.borrow_mut(); p.x = x; p.y = y; place(&mut p); };
        match get(h).map(|r| r.try_borrow_mut().is_ok()) { Some(true) => f(), Some(false) => later(f), None => {} }
    }
}

/// If the graphics device was lost (a driver update, a GPU reset), move to a new one and draw every panel again.
pub fn recover() {
    if super::gpu::recover(&super::gfx()) { for p in panels() { p.invalidate(); } crate::bar::each(|b| b.kick()); }
}

/// Every panel that's open.
pub fn panels() -> Vec<Panel> { PANELS.with(|p| p.borrow().keys().map(|&h| Panel(HWND(h as _))).collect()) }

/// True while some panel is animating: the message loop then runs frames (`frame`) in step with the screen.
pub fn busy() -> bool {
    PANELS.with(|p| p.borrow().values().any(|v| v.try_borrow().map(|v| v.st.animating && !v.closing).unwrap_or(false)))
}

/// One frame for every animating panel.
pub fn frame() {
    let all: Vec<_> = PANELS.with(|p| p.borrow().values().cloned().collect());
    for rc in all {
        let (anim, dt) = match rc.try_borrow_mut() {
            Ok(mut p) => { let now = Instant::now(); let dt = (now - p.last_frame).as_secs_f32().min(0.05); p.last_frame = now; (p.st.animating && !p.closing, dt) }
            Err(_) => (false, 0.0),
        };
        if anim { pass(&rc, dt); }
    }
}

fn close_now(h: HWND) {
    let Some(rc) = get(h) else { return };
    if super::tip::owner_is(h) { later(move || super::tip::leave(h)); }
    let blur = {
        let Ok(mut p) = rc.try_borrow_mut() else { return later(move || close_now(h)) };
        if p.closing { return; }
        p.closing = true;
        p.view.closed();
        p.blur_hwnd
    };
    PANELS.with(|p| p.borrow_mut().remove(&(h.0 as isize)));
    let _ = DestroyWindow(h);
    let _ = DestroyWindow(blur);
    update_hook();
}

/// Put the windows where the panel is, the blur just below the content.
fn place(p: &mut Inner) {
    let (pw, ph) = ((p.w * p.scale).ceil() as i32, (p.h * p.scale).ceil() as i32);
    let _ = SetWindowPos(p.hwnd, None, p.x, p.y, pw, ph, SWP_NOACTIVATE | SWP_NOZORDER);
    let _ = SetWindowPos(p.blur_hwnd, p.hwnd, p.x, p.y, pw, ph, SWP_NOACTIVATE);
}

thread_local! {
    /// A panel is being drawn: Direct2D draws one composition surface at a time per device, so a panel opened or
    /// redrawn from inside another's `ui` pass waits until that pass ends.
    static DRAWING: Cell<bool> = const { Cell::new(false) };
}

/// Whether a composition surface is being drawn right now (see DRAWING): the top bar waits too.
pub fn drawing() -> bool { DRAWING.with(|d| d.get()) }
/// The top bar draws its own surfaces: it says so while it does, as a panel's pass does.
pub fn set_drawing(on: bool) { DRAWING.with(|d| d.set(on)); }

/// Draw the panel (and let its view handle what input came in), then do what the view asked.
pub(super) fn pass(rc: &Rc<RefCell<Inner>>, dt: f32) {
    if DRAWING.with(|d| d.get()) {
        let rc = rc.clone();
        later(move || pass(&rc, dt));
        return;
    }
    let g = super::gfx();
    for _round in 0..3 {
        let Ok(mut guard) = rc.try_borrow_mut() else { return };
        let p = &mut *guard;
        if p.closing { return; }
        let (pw, ph) = ((p.w * p.scale).ceil() as i32, (p.h * p.scale).ceil() as i32);
        if (pw, ph) != (p.sw, p.sh) {
            let _ = gpu::resize(&p.surface, pw, ph);
            let _ = p.sprite.SetSize(Vector2 { X: pw as f32, Y: ph as f32 });
            p.sw = pw; p.sh = ph;
        }
        p.st.begin(dt);
        let mut ctl = Ctl::default();
        {
            let Inner { view, st, surface, w, h, scale, .. } = p;
            DRAWING.with(|d| d.set(true));
            let r = gpu::draw(&g, surface, *scale, |c| {
                let mut ui = Ui::new(&g, c, st, &mut ctl, *w, *h, *scale, dt);
                view.ui(&mut ui);
            });
            DRAWING.with(|d| d.set(false));
            if let Err(e) = r {
                crate::log(&format!("panel draw failed: {e}"));
                later(recover);
            }
        }
        let was = p.st.cursor;
        p.st.end();
        if p.st.cursor != was && p.st.mouse.is_some() { set_cursor(p.st.cursor); }
        // What the view asked for.
        if let Some(b) = ctl.blur.take() { set_blur(&g, p, &b); }
        if let Some(r) = ctl.region.take() { set_region(p, &r); }
        if let Some(v) = ctl.visual.take() { set_visual(p, v); }
        if !p.opts.passive {
            let (h, tip) = (p.hwnd, ctl.tip.take());
            if tip.is_some() || super::tip::owner_is(h) { later(move || match tip { Some((k, t)) => super::tip::hover(h, k, &t), None => super::tip::leave(h) }); }
        }
        let mut again = false;
        if let Some((x, y)) = ctl.move_to.take() { if (x, y) != (p.x, p.y) { p.x = x; p.y = y; place(p); } }
        if let Some((w, h)) = ctl.size.take() {
            if (w - p.w).abs() > 0.01 || (h - p.h).abs() > 0.01 { p.w = w; p.h = h; place(p); again = true; }
        }
        if !p.shown && !ctl.close {
            p.shown = true;
            place(p);
            let _ = ShowWindow(p.blur_hwnd, SW_SHOWNOACTIVATE);
            if p.opts.activate { let _ = ShowWindow(p.hwnd, SW_SHOW); let _ = SetForegroundWindow(p.hwnd); }
            else { let _ = ShowWindow(p.hwnd, SW_SHOWNOACTIVATE); }
            let _ = SetWindowPos(p.blur_hwnd, p.hwnd, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        }
        if ctl.redraw || p.st.hover_changed() { again = true; }
        p.last_frame = Instant::now();
        let close = ctl.close;
        let h = p.hwnd;
        drop(guard);
        if close { close_now(h); return; }
        if !again { return; }
    }
}

fn set_visual(p: &mut Inner, v: Visual) {
    if v == p.visual { return; }
    p.visual = v;
    let s = p.scale;
    for vis in [p.root.cast::<Visual_>().ok(), p.blur_root.cast::<Visual_>().ok()].into_iter().flatten() {
        let _ = vis.SetCenterPoint(Vector3 { X: v.cx * s, Y: v.cy * s, Z: 0.0 });
        let _ = vis.SetScale(Vector3 { X: v.scale, Y: v.scale, Z: 1.0 });
        let _ = vis.SetOffset(Vector3 { X: v.dx * s, Y: v.dy * s, Z: 0.0 });
    }
    let _ = p.root.SetOpacity(v.opacity);
}

type Visual_ = windows::UI::Composition::Visual;

/// Backdrop.cs's shapes: a sprite with the host backdrop brush per shape, clipped to its rounded rectangle; a
/// square end pushes the rounding outside the sprite. The blur window takes clicks nowhere (it's transparent to
/// the mouse); its region is the shapes' union so DWM blurs only there.
fn set_blur(g: &crate::gfx::Gfx, p: &mut Inner, shapes: &[BlurShape]) {
    if shapes == p.blur_key.as_slice() { return; }
    p.blur_key = shapes.to_vec();
    let s = p.scale;
    // SAFETY: the compositor, backdrop brush and the panel's visuals are live objects of this Gfx and panel; `part` is deleted once combined, and `rgn` is handed to the panel's own blur window, which owns it from then on.
    unsafe {
        while p.blurs.len() < shapes.len() {
            let sprite = g.compositor.CreateSpriteVisual().unwrap();
            sprite.SetBrush(&g.backdrop_brush()).unwrap();
            let geo = g.compositor.CreateRoundedRectangleGeometry().unwrap();
            sprite.SetClip(&g.compositor.CreateGeometricClipWithGeometry(&geo).unwrap()).unwrap();
            p.blur_root.Children().unwrap().InsertAtTop(&sprite).unwrap();
            p.blurs.push((sprite, geo));
        }
        for (i, (sp, geo)) in p.blurs.iter().enumerate() {
            let Some(b) = shapes.get(i) else { let _ = sp.SetIsVisible(false); continue };
            let (x, y, w, h) = ((b.x * s).round(), (b.y * s).round(), (b.w * s).round(), (b.h * s).round());
            let (rt, rb) = (b.r_top * s, b.r_bottom * s);
            let _ = sp.SetIsVisible(true);
            let _ = sp.SetOpacity(b.opacity);
            let _ = sp.SetOffset(Vector3 { X: x, Y: y, Z: 0.0 });
            let _ = sp.SetSize(Vector2 { X: w, Y: h });
            let (r, gy, gh) = if rt <= 0.01 && rb > 0.01 { (rb, -rb, h + rb) }
                else if rb <= 0.01 && rt > 0.01 { (rt, 0.0, h + rt) }
                else { (rt.max(rb), 0.0, h) };
            let _ = geo.SetOffset(Vector2 { X: 0.0, Y: gy });
            let _ = geo.SetSize(Vector2 { X: w, Y: gh });
            let _ = geo.SetCornerRadius(Vector2 { X: r, Y: r });
        }
        let rgn = CreateRectRgn(0, 0, 0, 0);
        for b in shapes {
            let part = CreateRectRgn((b.x * s).floor() as i32, (b.y * s).floor() as i32, ((b.x + b.w) * s).ceil() as i32, ((b.y + b.h) * s).ceil() as i32);
            CombineRgn(rgn, rgn, part, RGN_OR);
            let _ = DeleteObject(part);
        }
        SetWindowRgn(p.blur_hwnd, rgn, true);
    }
}

/// Where the content window takes the mouse: these rectangles (DIPs); elsewhere clicks go through.
fn set_region(p: &mut Inner, rects: &[[f32; 4]]) {
    let s = p.scale;
    let key: Vec<[i32; 4]> = rects.iter().map(|r| [(r[0] * s).floor() as i32, (r[1] * s).floor() as i32, ((r[0] + r[2]) * s).ceil() as i32, ((r[1] + r[3]) * s).ceil() as i32]).collect();
    if key == p.region_key { return; }
    // Hit-tested in WM_NCHITTEST rather than a window region, which would clip what's drawn there too (a shadow).
    p.region_key = key;
}

/// A low-level mouse hook while a panel that doesn't take the keyboard wants to close on a click elsewhere.
fn update_hook() {
    let want = PANELS.with(|p| p.borrow().values().any(|v| v.try_borrow().map(|v| v.opts.dismiss && !v.opts.activate).unwrap_or(true)));
    HOOK.with(|h| {
        let mut h = h.borrow_mut();
        // SAFETY: `mouse_hook` matches HOOKPROC and the hook is set on this thread, which pumps messages; HOOK holds the one handle, so it's unhooked exactly once.
        unsafe {
            if want && h.is_none() {
                *h = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_hook), HINSTANCE::from(GetModuleHandleW(None).unwrap_or_default()), 0).ok();
            } else if !want {
                if let Some(k) = h.take() { let _ = UnhookWindowsHookEx(k); }
            }
        }
    });
}

unsafe extern "system" fn mouse_hook(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code >= 0 && matches!(wp.0 as u32, WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN) {
        // SAFETY: for WH_MOUSE_LL with code >= 0, lp points at the MSLLHOOKSTRUCT Windows made for this call,
        // valid until the hook returns, which is as long as `m` is used.
        let m = unsafe { &*(lp.0 as *const MSLLHOOKSTRUCT) };
        let pt = m.pt;
        PANELS.with(|p| {
            for (&h, v) in p.borrow().iter() {
                let Ok(v) = v.try_borrow() else { continue };
                if !v.opts.dismiss || v.opts.activate { continue; }
                let (pw, ph) = ((v.w * v.scale).ceil() as i32, (v.h * v.scale).ceil() as i32);
                let inside = pt.x >= v.x && pt.y >= v.y && pt.x < v.x + pw && pt.y < v.y + ph;
                let on_anchor = v.opts.anchor.map(|a| pt.x >= a.left && pt.x < a.right && pt.y >= a.top && pt.y < a.bottom).unwrap_or(false);
                // A click on another panel (a submenu of this one, say) doesn't count as elsewhere.
                // SAFETY: takes a point by value and only returns a handle.
                let other = unsafe { WindowFromPoint(pt) };
                let on_panel = get(other).is_some();
                if !inside && !on_anchor && !on_panel { let _ = PostMessageW(HWND(h as _), WM_OUTSIDE, WPARAM(0), LPARAM(0)); }
            }
        });
    }
    // SAFETY: passes on, unchanged, the arguments Windows just handed this hook.
    unsafe { CallNextHookEx(None, code, wp, lp) }
}

unsafe extern "system" fn blur_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        // SAFETY: the arguments Windows just handed this window procedure, passed on unchanged.
        _ => unsafe { DefWindowProcW(h, msg, wp, lp) },
    }
}

fn xy(lp: LPARAM) -> (i32, i32) { ((lp.0 & 0xFFFF) as i16 as i32, ((lp.0 >> 16) & 0xFFFF) as i16 as i32) }

unsafe extern "system" fn panel_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // SAFETY: the arguments Windows just handed this window procedure, passed on unchanged.
    let Some(rc) = get(h) else { return unsafe { DefWindowProcW(h, msg, wp, lp) } };
    // SAFETY: as above, the arguments of this call passed on unchanged.
    let Ok(mut p) = rc.try_borrow_mut() else { return unsafe { DefWindowProcW(h, msg, wp, lp) } };
    let s = p.scale;
    let redraw: bool = match msg {
        WM_NCHITTEST if p.opts.passive => return LRESULT(HTTRANSPARENT as isize),
        WM_NCHITTEST if !p.region_key.is_empty() => {
            let (x, y) = xy(lp);
            let mut r = RECT::default();
            let _ = GetWindowRect(h, &mut r);
            let (x, y) = (x - r.left, y - r.top);
            let inside = p.region_key.iter().any(|k| x >= k[0] && x < k[2] && y >= k[1] && y < k[3]);
            return LRESULT(if inside { HTCLIENT as isize } else { HTTRANSPARENT as isize });
        }
        WM_MOUSEACTIVATE => { if !p.opts.activate { return LRESULT(MA_NOACTIVATE as isize); } false }
        WM_MOUSEMOVE => {
            let (x, y) = xy(lp);
            if p.st.mouse.is_none() {
                let mut t = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
                // SAFETY: `t` is a local TRACKMOUSEEVENT with its own size set, for `h`, this panel's window.
                let _ = unsafe { TrackMouseEvent(&mut t) };
            }
            p.st.pointer(Some((x as f32 / s, y as f32 / s)))
        }
        0x02A3 /* WM_MOUSELEAVE */ => { if p.st.down { false } else { p.st.pointer(None) } }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            let (x, y) = xy(lp);
            super::tip::hide();
            SetCapture(h);
            p.st.press((x as f32 / s, y as f32 / s), msg == WM_LBUTTONDBLCLK);
            true
        }
        WM_LBUTTONUP => {
            let (x, y) = xy(lp);
            let _ = ReleaseCapture();
            p.st.release((x as f32 / s, y as f32 / s));
            true
        }
        WM_RBUTTONDOWN | WM_MBUTTONDOWN => { super::tip::hide(); false }
        WM_RBUTTONUP => { let (x, y) = xy(lp); p.st.right = Some((x as f32 / s, y as f32 / s)); true }
        WM_MBUTTONUP => { let (x, y) = xy(lp); p.st.middle = Some((x as f32 / s, y as f32 / s)); true }
        WM_MOUSEWHEEL => { p.st.wheel += ((wp.0 >> 16) & 0xFFFF) as i16 as f32 / 120.0; true }
        WM_MOUSEHWHEEL => { p.st.hwheel += ((wp.0 >> 16) & 0xFFFF) as i16 as f32 / 120.0; true }
        WM_KEYDOWN | WM_SYSKEYDOWN => { p.st.keys.push(wp.0 as u32); true }
        // Letting go of Shift or Ctrl can change what a view shows (search's "As administrator").
        WM_KEYUP | WM_SYSKEYUP => matches!(VIRTUAL_KEY(wp.0 as u16), VK_SHIFT | VK_CONTROL),
        WM_CHAR => {
            let u = wp.0 as u32;
            if (0xD800..0xDC00).contains(&u) { p.st.high = u as u16; false }
            else if (0xDC00..0xE000).contains(&u) {
                let hi = std::mem::take(&mut p.st.high);
                if let Some(c) = char::decode_utf16([hi, u as u16]).next().and_then(|r| r.ok()) { p.st.chars.push(c); }
                true
            } else { if let Some(c) = char::from_u32(u) { p.st.chars.push(c); } true }
        }
        WM_ACTIVATE => {
            if (wp.0 & 0xFFFF) as u32 == WA_INACTIVE {
                p.st.deactivated = true;
                if p.opts.dismiss { let hh = p.hwnd; drop(p); later(move || close_now(hh)); return LRESULT(0); }
                true
            } else { false }
        }
        WM_OUTSIDE => {
            p.st.deactivated = true;
            if p.opts.dismiss { let hh = p.hwnd; drop(p); later(move || close_now(hh)); return LRESULT(0); }
            true
        }
        WM_DPICHANGED => {
            p.scale = (wp.0 & 0xFFFF) as f32 / 96.0;
            p.st.scale = p.scale;
            // Where Windows suggests it goes at the new scale (dragged onto another screen, it stays under the mouse).
            if lp.0 != 0 {
                // SAFETY: lParam of WM_DPICHANGED points at a RECT Windows keeps alive for this call.
                let r = unsafe { *(lp.0 as *const RECT) };
                p.x = r.left;
                p.y = r.top;
            }
            // The blur's shapes are in DIPs: the same shapes are other pixels now.
            p.blur_key.clear();
            place(&mut p);
            true
        }
        WM_MOVE => {
            // Moved by Windows (the Settings window dragged by its header): keep up, and take the blur along.
            let mut r = RECT::default();
            let _ = GetWindowRect(h, &mut r);
            if (r.left, r.top) != (p.x, p.y) {
                p.x = r.left;
                p.y = r.top;
                let _ = SetWindowPos(p.blur_hwnd, h, r.left, r.top, 0, 0, SWP_NOACTIVATE | SWP_NOSIZE);
            }
            false
        }
        WM_SETCURSOR if (lp.0 & 0xFFFF) as u32 == HTCLIENT => {
            let c = p.st.cursor;
            drop(p);
            set_cursor(c);
            return LRESULT(1);
        }
        // SAFETY: the arguments Windows just handed this window procedure, passed on unchanged.
        WM_SETCURSOR => { drop(p); return unsafe { DefWindowProcW(h, msg, wp, lp) }; }
        // SAFETY: as above, the arguments of this call passed on unchanged.
        _ => { drop(p); return unsafe { DefWindowProcW(h, msg, wp, lp) }; }
    };
    drop(p);
    if redraw { pass(&rc, 0.0); }
    LRESULT(0)
}

fn set_cursor(c: super::ctx::Cursor) {
    use super::ctx::Cursor::*;
    let id = match c { Arrow => IDC_ARROW, IBeam => IDC_IBEAM, Hand => IDC_HAND, SizeWE => IDC_SIZEWE, SizeNS => IDC_SIZENS };
    // SAFETY: loads a system cursor (no module of ours) and sets it; both take and return plain handles.
    unsafe { if let Ok(h) = LoadCursorW(None, id) { SetCursor(h); } }
}
