//! What apps send to "the taskbar" about their windows (TaskSignals.cs, which used ManagedShell's TasksService): a
//! badge (overlay icon), progress, and asking for attention (flashing). A hidden window registers for shell hook
//! messages and takes Explorer's "TaskbandHWND" property, so ITaskbarList3's messages come here. Only running while
//! one of the dock settings that shows them is on; Explorer's taskbar gets them back when it stops.
//!
//! Ported to Rust from ManagedShell's TasksService (https://github.com/cairoshell/ManagedShell) and changed for
//! BarDock; those parts stay under ManagedShell's Apache License 2.0 (res/managedshell-license.txt).

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

use windows::core::w;
use windows::Win32::Foundation::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::gfx::Icon;
use crate::ui;
use crate::win::{DestroyWindow, FindWindowExW, GetClassNameW, IsWindow, RegisterWindowMessageW};
use windows::core::h;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub enum Progress { #[default] None, Indeterminate, Normal, Error, Paused }

#[derive(Default)]
struct Win { badge: Option<(u32, Rc<Icon>)>, state: u32, value: u32 }

struct Signals { hwnd: HWND, wins: HashMap<isize, Win>, flashing: HashSet<isize>, active: isize, announced: HashSet<isize>, due: bool, seq: u32 }

thread_local! { static SIG: RefCell<Option<Signals>> = const { RefCell::new(None) }; }
static SHELLHOOK: AtomicU32 = AtomicU32::new(0);
static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);
static BUTTON_CREATED: AtomicU32 = AtomicU32::new(0);

// Shell hook codes (WPARAM of the "SHELLHOOK" message).
const HSHELL_WINDOWCREATED: u32 = 1;
const HSHELL_WINDOWDESTROYED: u32 = 2;
const HSHELL_WINDOWACTIVATED: u32 = 4;
const HSHELL_ENDTASK: u32 = 10;
const HSHELL_WINDOWREPLACED: u32 = 13;
const HSHELL_RUDEAPPACTIVATED: u32 = 0x8004;
const HSHELL_FLASH: u32 = 0x8006;

const TBPF_INDETERMINATE: u32 = 1;
const TBPF_NORMAL: u32 = 2;
const TBPF_ERROR: u32 = 4;
const TBPF_PAUSED: u32 = 8;

/// App.SignalsWanted: the dock shows and one of the settings that use them is on.
fn wanted() -> bool {
    let s = ui::settings();
    s.show_dock && (s.dock_badges || s.dock_progress || s.dock_bounce || s.dock_attention_dot)
}

pub fn running() -> bool { SIG.with(|s| s.borrow().is_some()) }

/// Start or stop, as the settings want.
pub fn sync() {
    let want = wanted();
    if want == running() { return; }
    if want { start(); } else { stop(); }
}

fn start() {
    // SAFETY: the class names a wndproc with the WNDPROC signature and static strings; the window is ours, and
    // every pointer passed is a local or a static.
    unsafe {
        let hinst: HINSTANCE = GetModuleHandleW(None).unwrap().into();
        let wc = WNDCLASSEXW { cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32, lpfnWndProc: Some(wndproc), hInstance: hinst, lpszClassName: w!("BarDockRsTaskSignals"), ..Default::default() };
        RegisterClassExW(&wc);
        let Ok(hwnd) = CreateWindowExW(WINDOW_EX_STYLE(0), w!("BarDockRsTaskSignals"), w!(""), WS_POPUP, 0, 0, 0, 0, None, None, hinst, None) else {
            crate::log("task signals: no window");
            return;
        };
        SHELLHOOK.store(RegisterWindowMessageW(h!("SHELLHOOK")), Ordering::Relaxed);
        TASKBAR_CREATED.store(RegisterWindowMessageW(h!("TaskbarCreated")), Ordering::Relaxed);
        BUTTON_CREATED.store(RegisterWindowMessageW(h!("TaskbarButtonCreated")), Ordering::Relaxed);
        let _ = RegisterShellHookWindow(hwnd);
        SIG.with(|s| *s.borrow_mut() = Some(Signals { hwnd, wins: HashMap::new(), flashing: HashSet::new(), active: 0, announced: HashSet::new(), due: false, seq: 0 }));
        set_taskband(Some(hwnd));
        announce();
    }
}

/// Hand the taskbar messages back to Explorer's taskbar (call before quitting).
pub fn stop() {
    let Some(s) = SIG.with(|s| s.borrow_mut().take()) else { return };
    // SAFETY: s.hwnd is the window start() made on this thread; it was just taken out of SIG, so this is its only end.
    unsafe {
        let _ = DeregisterShellHookWindow(s.hwnd);
        let _ = DestroyWindow(s.hwnd);
    }
    set_taskband(None);
    changed();
}

/// The topmost "Shell_TrayWnd" after `after` (our own tray's, when the shell part runs one, else Explorer's).
fn find_tray(after: HWND) -> HWND {
    FindWindowExW(None, after, Some(h!("Shell_TrayWnd")), None).unwrap_or_default()
}

/// Point the taskbar's "TaskbandHWND" at our window (or back at Explorer's task band), as TasksService does.
/// Apps look it up on the first "Shell_TrayWnd" they find, which is ours or Explorer's depending on which is on top
/// (and that changes when Explorer restarts), so every one of them gets it.
fn set_taskband(hook: Option<HWND>) {
    // SAFETY: `found` outlives the EnumChildWindows call, which is how find_band gets its pointer; the rest is
    // window handles and a static property name.
    unsafe {
        let explorer = crate::shell::taskbar::explorer_tray();
        let target = match hook {
            Some(h) => h,
            None => {
                let mut found = HWND::default();
                if !explorer.is_invalid() { let _ = EnumChildWindows(explorer, Some(find_band), LPARAM(&mut found as *mut HWND as isize)); }
                found
            }
        };
        let mut tray = find_tray(HWND::default());
        while !tray.is_invalid() {
            if !target.is_invalid() && (hook.is_some() || tray == explorer) { let _ = SetPropW(tray, w!("TaskbandHWND"), HANDLE(target.0)); }
            else if hook.is_none() { let _ = RemovePropW(tray, w!("TaskbandHWND")); }
            tray = find_tray(tray);
        }
    }
}

unsafe extern "system" fn find_band(h: HWND, lp: LPARAM) -> BOOL {
    let mut buf = [0u16; 64];
    let n = GetClassNameW(h, &mut buf) as usize;
    // SAFETY: an EnumChildWindows callback: lParam is the &mut HWND `found` in set_taskband, alive for the whole enumeration.
    if String::from_utf16_lossy(&buf[..n]) == "MSTaskSwWClass" { unsafe { *(lp.0 as *mut HWND) = h; } return FALSE; }
    TRUE
}

/// Tell windows that a taskbar button is there for them, so apps that wait for it send progress and badges (as
/// TasksService does when it adds a window).
pub fn announce() {
    let Some(new): Option<Vec<isize>> = SIG.with(|s| {
        let mut s = s.borrow_mut();
        let s = s.as_mut()?;
        let all: Vec<isize> = crate::hub::windows().iter().map(|w| w.hwnd.0 as isize).collect();
        let new: Vec<isize> = all.iter().filter(|h| !s.announced.contains(h)).cloned().collect();
        s.announced = all.into_iter().collect();
        Some(new)
    }) else { return };
    let msg = BUTTON_CREATED.load(Ordering::Relaxed);
    // SAFETY: a registered message with no pointers in it; SendNotifyMessageW doesn't wait, and a closed window just fails.
    for h in new { unsafe { let _ = SendNotifyMessageW(HWND(h as _), msg, WPARAM(0), LPARAM(0)); } }
}

/// The window's badge: an id that changes with the picture, and the picture.
pub fn badge(h: HWND) -> Option<(u32, Rc<Icon>)> {
    SIG.with(|s| s.borrow().as_ref().and_then(|s| s.wins.get(&(h.0 as isize)).and_then(|w| w.badge.clone())))
}

/// The window's progress: its kind, and how far (0..1) for Normal, Error and Paused.
pub fn progress(h: HWND) -> (Progress, f32) {
    SIG.with(|s| {
        let s = s.borrow();
        let Some(w) = s.as_ref().and_then(|s| s.wins.get(&(h.0 as isize))) else { return (Progress::None, 0.0) };
        let v = (w.value as f32 / 65534.0).clamp(0.0, 1.0);
        if w.state & TBPF_ERROR != 0 { (Progress::Error, v) }
        else if w.state & TBPF_PAUSED != 0 { (Progress::Paused, v) }
        else if w.state & TBPF_INDETERMINATE != 0 { (Progress::Indeterminate, 0.0) }
        else if w.state & TBPF_NORMAL != 0 { (Progress::Normal, v) }
        else { (Progress::None, 0.0) }
    })
}

pub fn is_flashing(h: HWND) -> bool { SIG.with(|s| s.borrow().as_ref().map(|s| s.flashing.contains(&(h.0 as isize))).unwrap_or(false)) }

/// Something changed: the docks look again once the messages waiting now are handled.
fn changed() {
    let due = SIG.with(|s| s.borrow_mut().as_mut().map(|s| std::mem::replace(&mut s.due, true)).unwrap_or(false));
    if due { return; }
    ui::later(|| {
        SIG.with(|s| if let Some(s) = s.borrow_mut().as_mut() { s.due = false; });
        super::each_dock(|d| d.update_signals());
    });
}

fn with(f: impl FnOnce(&mut Signals)) { SIG.with(|s| if let Some(s) = s.borrow_mut().as_mut() { f(s) }); }

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let hook = SHELLHOOK.load(Ordering::Relaxed);
    if msg == hook && hook != 0 {
        let h = lp.0;
        match wp.0 as u32 {
            HSHELL_WINDOWDESTROYED | HSHELL_WINDOWREPLACED | HSHELL_ENDTASK => {
                with(|s| {
                    s.wins.remove(&h);
                    s.flashing.remove(&h);
                    s.announced.remove(&h);
                    // Windows the shell never reported (owned or tool windows that sent progress) go when they're gone.
                    s.wins.retain(|&k, _| IsWindow(HWND(k as _)).as_bool());
                });
                changed();
            }
            HSHELL_WINDOWCREATED => { ui::later(announce); }
            HSHELL_WINDOWACTIVATED | HSHELL_RUDEAPPACTIVATED => {
                // Bringing a window to the front ends its call for attention.
                with(|s| { s.active = h; s.flashing.remove(&h); });
                changed();
            }
            HSHELL_FLASH => {
                with(|s| if s.active != h { s.flashing.insert(h); });
                changed();
            }
            _ => {}
        }
        return LRESULT(0);
    }
    if msg == TASKBAR_CREATED.load(Ordering::Relaxed) && msg != 0 {
        // Explorer started again: take the taskbar messages again.
        set_taskband(Some(hwnd));
        return LRESULT(0);
    }
    // ITaskbarList3, sent to the TaskbandHWND window: the target window in wParam.
    let h = wp.0 as isize;
    match msg {
        m if m == WM_USER + 64 => { with(|s| s.wins.entry(h).or_default().value = lp.0 as u32); changed(); LRESULT(0) }
        m if m == WM_USER + 65 => { with(|s| s.wins.entry(h).or_default().state = lp.0 as u32); changed(); LRESULT(0) }
        m if m == WM_USER + 79 => {
            // The overlay icon: copied now (the app may destroy its icon once the call returns).
            let icon = if lp.0 == 0 { None } else { ui::gfx().icon_from_hicon(HICON(lp.0 as _)).map(Rc::new) };
            let set = icon.is_some();
            let mut had = false;
            with(|s| { s.seq += 1; let id = s.seq; let w = s.wins.entry(h).or_default(); had = w.badge.is_some(); w.badge = icon.map(|i| (id, i)); });
            // When an app sets or clears its badge, so a badge that seems to linger can be checked against the time.
            if set || had { crate::log(&format!("badge {} by {}", if set { "set" } else { "cleared" }, app_name(HWND(h as _)))); }
            changed();
            LRESULT(0)
        }
        m if (WM_USER + 50..=WM_USER + 90).contains(&m) => LRESULT(0),
        // SAFETY: passes on exactly the message Windows sent this window.
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

impl super::Dock {
    /// Show what apps sent about their windows: badges, progress, and a bounce for attention (Dock.UpdateSignals).
    pub(super) fn update_signals(&mut self) {
        if !running() { return; }
        let st = ui::settings();
        if !st.dock_attention_dot { for it in self.items.iter_mut() { it.attention = false; } }
        let fg = crate::hub::foreground().map(|f| f.hwnd);
        let now = std::time::Instant::now();
        let mut kick = false;
        let mut badges: Vec<(u32, Rc<Icon>)> = Vec::new();
        for it in self.items.iter_mut().filter(|i| i.kind == super::Kind::App) {
            let mut badge = None;
            let mut prog = (Progress::None, 0.0);
            let mut flashing = false;
            for w in &it.windows {
                if badge.is_none() && st.dock_badges { badge = self::badge(w.hwnd); }
                if prog.0 == Progress::None && st.dock_progress { prog = progress(w.hwnd); }
                flashing |= is_flashing(w.hwnd);
            }
            // A new call for attention (not one that's still going on).
            let front = fg.map(|f| it.windows.iter().any(|w| w.hwnd == f)).unwrap_or(false);
            if flashing && !it.was_flashing && !front {
                if st.dock_bounce && it.attn_start.map(|a| (now - a).as_secs_f32() > 30.0).unwrap_or(true) { it.attn_start = Some(now); kick = true; }
                if st.dock_attention_dot { it.attention = true; }
            }
            it.was_flashing = flashing;
            let id = badge.as_ref().map(|b| b.0);
            if id != it.badge { it.badge = id; kick = true; }
            if let Some(b) = badge { badges.push(b); }
            if prog.0 != it.prog.0 { it.prog_since = now; }
            if prog != it.prog { it.prog = prog; kick = true; }
        }
        // The badges' pictures, by id; the old ones go.
        self.icons.retain(|k, _| !k.starts_with("badge:"));
        for (id, i) in badges { self.icons.insert(format!("badge:{id}"), i); }
        if kick || self.items.iter().any(|i| i.attention) { self.kick(); }
    }
}

/// The program a window belongs to, by its file name ("an app" when it can't be read).
fn app_name(h: HWND) -> String {
    let mut pid = 0u32;
    // SAFETY: writes one u32 to the local `pid`; a closed window just gives 0.
    unsafe { windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId(h, Some(&mut pid)); }
    crate::hub::process_path(pid)
        .and_then(|p| std::path::Path::new(&p).file_stem().map(|n| n.to_string_lossy().into_owned()))
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| "an app".into())
}
