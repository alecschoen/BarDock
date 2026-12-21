//! The background apps: the Windows notification area, or "tray" (TrayHost.cs, with the parts of ManagedShell's
//! TrayService, NotificationArea, NotifyIcon and ExplorerTrayService it uses).
//!
//! Those parts are ported to Rust from ManagedShell (https://github.com/cairoshell/ManagedShell) and changed for
//! BarDock; they stay under ManagedShell's Apache License 2.0 (res/managedshell-license.txt).
//!
//! Windows only hands tray icons to the window that acts as the taskbar's tray, so BarDock makes one of its own: a
//! window of class Shell_TrayWnd, kept above Explorer's. Apps' Shell_NotifyIcon calls then arrive here as
//! WM_COPYDATA. Messages it doesn't handle itself, such as the ones that keep the top bar's space reserved, go on
//! to Explorer. When BarDock quits, apps are told to give their icons back to Explorer.
//!
//! Which icons sit in the bar, and in what order, is kept in settings.json (trayPinned, trayOrder). Until you
//! change it, the bar shows the icons you had showing on the Windows taskbar.

use std::ffi::c_void;
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;
use std::time::{Duration, Instant};

use windows::core::{w, GUID, PCWSTR, PWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::Diagnostics::Debug::ReadProcessMemory;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::{VirtualAllocEx, VirtualFreeEx, MEM_COMMIT, MEM_RELEASE, PAGE_READWRITE};
use windows::Win32::System::Registry::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::gfx::Icon;
use crate::win::wstr;
use crate::win::{DestroyWindow, FindWindowExW, FindWindowW, GetCursorPos, GetSystemMetrics, GetWindowRect, IsWindow, IsWindowVisible, KillTimer, PostMessageW, RegisterWindowMessageW, SetTimer, SetWindowPos, ShellExecuteW};
use windows::core::h;

pub(super) const MONITOR_TIMER: usize = 0xC2;

// Network, volume and battery: the bar has its own buttons for those.
pub const NETWORK_GUID: GUID = GUID::from_u128(0x7820ae74_23e3_4229_82c1_e41cb67d5b9c);
pub const VOLUME_GUID: GUID = GUID::from_u128(0x7820ae73_23e3_4229_82c1_e41cb67d5b9c);
pub const POWER_GUID: GUID = GUID::from_u128(0x7820ae75_23e3_4229_82c1_e41cb67d5b9c);

const NIF_MESSAGE: u32 = 1;
const NIF_ICON: u32 = 2;
const NIF_TIP: u32 = 4;
const NIF_STATE: u32 = 8;
const NIF_GUID: u32 = 0x20;
const NIM_ADD: u32 = 0;
const NIM_MODIFY: u32 = 1;
const NIM_DELETE: u32 = 2;
const NIM_SETVERSION: u32 = 4;
const NIN_SELECT: u32 = 0x400;
const NIN_POPUPOPEN: u32 = 0x406;
const NIN_POPUPCLOSE: u32 = 0x407;
const WM_MOUSEHOVER_: u32 = 0x2A1;
const WM_MOUSELEAVE_: u32 = 0x2A3;

/// NOTIFYICONDATA as Shell_NotifyIcon passes it to the tray (32-bit handles, whatever the app's bitness).
#[repr(C)]
#[derive(Clone, Copy)]
struct NotifyIconData32 {
    cb_size: i32,
    hwnd: u32,
    uid: u32,
    flags: u32,
    callback: u32,
    hicon: u32,
    tip: [u16; 128],
    state: i32,
    state_mask: i32,
    info: [u16; 256],
    version: u32,
    info_title: [u16; 64],
    info_flags: u32,
    guid: GUID,
    balloon_icon: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct ShellTrayData { unknown: i32, message: u32, nid: NotifyIconData32 }

#[repr(C)]
#[derive(Clone, Copy)]
struct WinNotifyIconIdentifier { magic: i32, message: i32, cb_size: i32, padding: i32, hwnd: u32, uid: u32, guid: GUID }

#[repr(C)]
#[derive(Clone, Copy)]
struct AppBarDataV2 { cb_size: i32, hwnd: u32, callback: u32, edge: u32, rc: RECT, lparam: i64 }

#[repr(C)]
#[derive(Clone, Copy)]
struct AppBarMsgDataV3 { abd: AppBarDataV2, message: i32, pad1: i32, shared: i64, source_pid: i32, pad2: i32 }

/// One app's icon (ManagedShell's NotifyIcon).
pub struct NotifyIcon {
    pub hwnd: HWND,
    pub uid: u32,
    pub guid: GUID,
    pub callback: u32,
    pub version: u32,
    pub title: String,
    pub hidden: bool,
    pub icon: Option<Rc<Icon>>,
    pub path: String,
    /// Where the icon is on screen, for apps that ask (Shell_NotifyIconGetRect).
    pub placement: RECT,
    last_click: [Option<Instant>; 3],
    /// The exe's description, read once (for icons without a tooltip).
    desc: Option<String>,
}

impl NotifyIcon {
    /// Stays the same while the app runs and across restarts (unlike the tooltip, which changes).
    pub fn key(&self) -> String {
        if self.guid != GUID::zeroed() { format!("{:?}", self.guid).to_lowercase() } else { format!("{}:{}", self.path.to_lowercase(), self.uid) }
    }

    pub fn name(&self) -> String {
        let t = self.title.trim();
        if !t.is_empty() {
            // Tooltips are often "App name - status" or have the status on a second line.
            return match t.find(['\r', '\n']) { Some(n) if n > 0 => t[..n].trim().to_string(), _ => t.to_string() };
        }
        if !self.path.is_empty() {
            if let Some(d) = &self.desc { return d.clone(); }
            if let Some(s) = std::path::Path::new(&self.path).file_stem() { return s.to_string_lossy().into_owned(); }
        }
        "Background app".into()
    }

    fn file_name(&self) -> String {
        std::path::Path::new(&self.path).file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
    }

    fn is_skipped(&self) -> bool { self.guid == NETWORK_GUID || self.guid == VOLUME_GUID || self.guid == POWER_GUID }

    fn matches(&self, hwnd: HWND, uid: u32, guid: GUID) -> bool {
        (guid != GUID::zeroed() && guid == self.guid) || (self.hwnd == hwnd && self.uid == uid)
    }
}

/// What a click needs, copied out so no borrow is held while apps are messaged.
#[derive(Clone, Copy)]
pub struct Target { pub hwnd: HWND, pub uid: u32, pub callback: u32, pub version: u32 }

impl Target {
    fn send(&self, message: u32, mouse: u32) {
        let (wp, hi) = if self.version > 3 { (mouse as usize, self.uid) } else { (self.uid as usize, 0) };
        // SAFETY: plain values only (no pointers), so nothing of ours is read; Windows checks the app's window handle.
        unsafe { let _ = SendNotifyMessageW(self.hwnd, self.callback, WPARAM(wp), LPARAM((message | (hi << 16)) as isize)); }
    }

    /// The process that owns the icon.
    pub fn pid(&self) -> u32 {
        let mut pid = 0;
        // SAFETY: `pid` is a local that outlives the call; Windows checks the window handle (a stale one gives 0).
        unsafe { GetWindowThreadProcessId(self.hwnd, Some(&mut pid)); }
        pid
    }
}

struct Host {
    tray: HWND,
    notify: HWND,
    forward: HWND,
    icons: Vec<NotifyIcon>,
    arrival: Vec<String>,
    promoted: HashSet<String>,
    default_icon: Option<Rc<Icon>>,
}

thread_local! {
    static HOST: RefCell<Option<Host>> = const { RefCell::new(None) };
    static QUEUED: Cell<bool> = const { Cell::new(false) };
    static LISTENERS: RefCell<Vec<Rc<dyn Fn()>>> = const { RefCell::new(Vec::new()) };
}

fn with<R>(f: impl FnOnce(&mut Host) -> R) -> Option<R> {
    HOST.with(|h| h.try_borrow_mut().ok().and_then(|mut h| h.as_mut().map(f)))
}

pub fn running() -> bool { HOST.with(|h| h.borrow().is_some()) }

/// The handle of BarDock's tray window (Explorer's must be told apart from it).
pub fn handle() -> HWND { with(|h| h.tray).unwrap_or_default() }

/// Call `f` when the icons change: one came or went, or its picture or name changed.
pub fn on_change(f: impl Fn() + 'static) { LISTENERS.with(|l| l.borrow_mut().push(Rc::new(f))); }

/// Apps often change several things at once; tell the bar once.
fn queue() {
    if QUEUED.with(|q| q.replace(true)) { return; }
    let _ = PostMessageW(super::window(), super::WM_TRAY_CHANGED, WPARAM(0), LPARAM(0));
}

/// The posted change arrived.
pub(super) fn flush() {
    QUEUED.with(|q| q.set(false));
    for f in LISTENERS.with(|l| l.borrow().clone()) { f(); }
}

/// Our Shell_TrayWnd exists (readable from any thread: the crash and hang paths ask).
static WINDOW_UP: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub fn window_up() -> bool { WINDOW_UP.load(std::sync::atomic::Ordering::Acquire) }

/// Start hosting the tray (TrayHost.TryStart).
pub fn start() {
    if running() { return; }
    // SAFETY: `proc` has the window-procedure signature and lives for the whole program; class and window names are
    // static wide strings, the module handle is our own exe's, and every window handle used is one made here.
    unsafe {
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        for class in [w!("Shell_TrayWnd"), w!("TrayNotifyWnd")] {
            let wc = WNDCLASSW { style: CS_DBLCLKS, lpfnWndProc: Some(proc), hInstance: hinst.into(), lpszClassName: class, ..Default::default() };
            if RegisterClassW(&wc) == 0 { crate::log("tray: could not register its window class"); }
        }
        let p = super::screens::primary().rcMonitor;
        let scale = crate::ui::scale_at(p.left, p.top);
        let (w, h) = (GetSystemMetrics(SM_CXSCREEN), (23.0 * scale).round() as i32);
        let tray = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW, w!("Shell_TrayWnd"), w!(""), WS_POPUP | WS_CLIPCHILDREN | WS_CLIPSIBLINGS,
            0, 0, w, h, None, None, hinst, None).unwrap_or_default();
        if tray.is_invalid() {
            crate::log("tray: could not start");
            let _ = UnregisterClassW(w!("Shell_TrayWnd"), hinst);
            let _ = UnregisterClassW(w!("TrayNotifyWnd"), hinst);
            return;
        }
        let notify = CreateWindowExW(WINDOW_EX_STYLE(0), w!("TrayNotifyWnd"), PCWSTR::null(), WS_CHILD | WS_CLIPCHILDREN | WS_CLIPSIBLINGS,
            0, 0, w, h, tray, None, hinst, None).unwrap_or_default();
        let default_icon = LoadIconW(None, IDI_APPLICATION).ok().and_then(|i| crate::ui::gfx().icon_from_hicon(i)).map(Rc::new);
        WINDOW_UP.store(true, std::sync::atomic::Ordering::Release);
        HOST.with(|x| *x.borrow_mut() = Some(Host {
            tray, notify, forward: HWND::default(), icons: Vec::new(), arrival: Vec::new(), promoted: load_promoted(), default_icon,
        }));
        // The icons Explorer has now (Windows 10; Windows 11's taskbar has no toolbar to read them from).
        explorer_items();
        // Explorer's tray goes to the bottom, ours on top, and stays there (TrayService.Resume).
        let explorer = super::taskbar::explorer_tray();
        if !explorer.is_invalid() { let _ = SetWindowPos(explorer, HWND_BOTTOM, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE); }
        make_topmost(tray);
        SetTimer(super::window(), MONITOR_TIMER, 100, None);
        // Every app re-adds its icon, now to us.
        send_taskbar_created();
        crate::log(&format!("tray: hosting, {} icons so far", with(|h| h.icons.len()).unwrap_or(0)));
    }
}

/// Hand the icons back: close the tray window and tell every app to re-add its icon (to Explorer).
pub fn stop() {
    let Some(h) = HOST.with(|x| x.borrow_mut().take()) else { return };
    // SAFETY: the windows are the ones `start` made on this thread (taken out of HOST, so destroyed once); the class
    // names are static wide strings and the module handle is our own exe's.
    unsafe {
        let _ = KillTimer(super::window(), MONITOR_TIMER);
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let _ = DestroyWindow(h.notify);
        let _ = UnregisterClassW(w!("TrayNotifyWnd"), hinst);
        let _ = DestroyWindow(h.tray);
        let _ = UnregisterClassW(w!("Shell_TrayWnd"), hinst);
    }
    WINDOW_UP.store(false, std::sync::atomic::Ordering::Release);
    send_taskbar_created();
    queue();
}

fn send_taskbar_created() {
    // SAFETY: a broadcast of plain values only (no pointers); the message name is a static wide string.
    unsafe {
        let msg = RegisterWindowMessageW(h!("TaskbarCreated"));
        let _ = SendNotifyMessageW(HWND_BROADCAST, msg, WPARAM(0), LPARAM(0));
    }
}

fn make_topmost(tray: HWND) {
    let _ = SetWindowPos(tray, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOACTIVATE | SWP_NOSIZE);
}

/// The 100 ms tray monitor: apps find the tray with FindWindow("Shell_TrayWnd"), which gives the topmost one.
pub(super) fn monitor_tick() {
    let Some(tray) = with(|h| h.tray) else { return };
    let found = FindWindowW(Some(h!("Shell_TrayWnd")), Some(h!(""))).unwrap_or_default();
    if found != tray { make_topmost(tray); }
    // Every 5 s: icons of apps that ended without taking them away (a crash) go, as Explorer's do when the mouse
    // passes over them.
    thread_local! { static TICKS: Cell<u32> = const { Cell::new(0) }; }
    if TICKS.with(|t| { t.set(t.get().wrapping_add(1)); t.get() % 50 }) != 0 { return; }
    let gone = with(|h| {
        let before = h.icons.len();
        h.icons.retain(|i| IsWindow(i.hwnd).as_bool());
        before - h.icons.len()
    }).unwrap_or(0);
    if gone > 0 { crate::log(&format!("tray: {gone} icon(s) of apps that have ended taken away")); queue(); }
}

// ───────────────────────── the window ─────────────────────────

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_COPYDATA if lp.0 != 0 => {
            // SAFETY: lParam of WM_COPYDATA points at a COPYDATASTRUCT Windows keeps alive for this call.
            let cds = unsafe { &*(lp.0 as *const COPYDATASTRUCT) };
            match cds.dwData {
                0 => {
                    if cds.cbData as usize == std::mem::size_of::<AppBarMsgDataV3>() && !cds.lpData.is_null() {
                        // SAFETY: lpData holds cbData bytes (Windows copied them in for this call), checked above to be
                        // exactly one AppBarMsgDataV3. It's all integers, so any bytes are valid; read unaligned since
                        // nothing promises the copy is aligned.
                        let amd = unsafe { std::ptr::read_unaligned(cds.lpData as *const AppBarMsgDataV3) };
                        if amd.abd.cb_size as usize == std::mem::size_of::<AppBarDataV2>() {
                            // SAFETY: `amd` is our own copy; the shared-memory handle and pid in it only go to
                            // SHLockShared, which checks them and gives null for bad ones.
                            if let Some(r) = unsafe { pass_app_bar_message(amd) } { return r; }
                        }
                    }
                }
                1 => {
                    // SAFETY: Windows keeps lpData valid for cbData bytes for this WM_COPYDATA call.
                    if let Some(data) = unsafe { read_tray_data(cds) } {
                        if tray_message(data.message, &data.nid) { return LRESULT(1); }
                    }
                }
                3 => {
                    if cds.cbData as usize >= std::mem::size_of::<WinNotifyIconIdentifier>() && !cds.lpData.is_null() {
                        // SAFETY: lpData holds cbData bytes, checked above to be at least one WinNotifyIconIdentifier,
                        // which is all integers; read unaligned since nothing promises the copy is aligned.
                        let id = unsafe { std::ptr::read_unaligned(cds.lpData as *const WinNotifyIconIdentifier) };
                        return icon_rect(id);
                    }
                }
                _ => {}
            }
        }
        WM_WINDOWPOSCHANGED if lp.0 != 0 => {
            // SAFETY: lParam of WM_WINDOWPOSCHANGED points at a WINDOWPOS Windows keeps alive for this call.
            let pos = unsafe { &*(lp.0 as *const WINDOWPOS) };
            if pos.flags.contains(SWP_SHOWWINDOW) {
                // SAFETY: `hwnd` is our own tray window, the one this procedure is running for; only its style bits change.
                unsafe {
                    let style = GetWindowLongW(hwnd, GWL_STYLE);
                    SetWindowLongW(hwnd, GWL_STYLE, style & !(WS_VISIBLE.0 as i32));
                }
            }
        }
        _ => {}
    }
    // SAFETY: both pass on exactly the message and parameters Windows gave this window procedure, unchanged.
    if msg == WM_COPYDATA || msg == WM_ACTIVATEAPP || msg == WM_COMMAND || msg >= WM_USER { return unsafe { forward(hwnd, msg, wp, lp) }; }
    // SAFETY: as above, the message and parameters are the ones Windows gave this call.
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

/// Everything else goes on to Explorer's tray.
unsafe fn forward(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let mut fwd = with(|h| h.forward).unwrap_or_default();
    if fwd.is_invalid() || !IsWindow(fwd).as_bool() {
        fwd = super::taskbar::explorer_tray();
        with(|h| h.forward = fwd);
    }
    // SAFETY: the caller passes on the message and parameters Windows gave its window procedure, unchanged.
    if fwd.is_invalid() { return unsafe { DefWindowProcW(hwnd, msg, wp, lp) }; }
    if msg == WM_USER + 372 {
        let _ = PostMessageW(fwd, msg, wp, lp);
        // SAFETY: as above, the message and parameters are the ones Windows gave the window procedure.
        return unsafe { DefWindowProcW(hwnd, msg, wp, lp) };
    }
    // SAFETY: `fwd` is Explorer's tray, another process, so the parameters are only numbers to us; Windows itself
    // copies WM_COPYDATA's data across.
    unsafe { send_to_explorer(fwd, msg, wp, lp) }
}

/// SendMessage to Explorer that gives up after a second: a busy Explorer must not freeze the bar and the dock (and
/// with them every app that talks to the tray). Zero when it didn't answer.
/// After Explorer didn't answer, the next 3 s of messages aren't sent at all: one second for each would add up to a
/// frozen bar while it's busy.
unsafe fn send_to_explorer(to: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    thread_local! { static QUIET_UNTIL: Cell<Option<Instant>> = const { Cell::new(None) }; }
    if QUIET_UNTIL.with(|q| q.get()).is_some_and(|t| Instant::now() < t) { return LRESULT(0); }
    // SAFETY: passes on the caller's promise about these parameters unchanged.
    let r = unsafe { send_to_explorer_now(to, msg, wp, lp) };
    if r.is_none() {
        if QUIET_UNTIL.with(|q| q.get()).is_none() { crate::log("tray: Explorer didn't answer in 1 s; not asking it for 3 s"); }
        QUIET_UNTIL.with(|q| q.set(Some(Instant::now() + Duration::from_secs(3))));
    }
    r.unwrap_or_default()
}

unsafe fn send_to_explorer_now(to: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    let mut r = 0usize;
    // SAFETY: `r` is a local that outlives the call. `to` is Explorer's window (explorer_tray skips our own), so the
    // parameters aren't read in this process; Windows copies WM_COPYDATA's data across itself.
    if unsafe { SendMessageTimeoutW(to, msg, wp, lp, SMTO_NORMAL, 1000, Some(&mut r)) }.0 == 0 { return None; }
    Some(LRESULT(r as isize))
}

/// Ask a toolbar in Explorer, giving up after half a second (zero then).
unsafe fn ask_toolbar(bar: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> isize {
    let mut r = 0usize;
    // SAFETY: `r` is a local that outlives the call; the caller vouches for the parameters, as for SendMessageW.
    if unsafe { SendMessageTimeoutW(bar, msg, wp, lp, SMTO_ABORTIFHUNG, 500, Some(&mut r)) }.0 == 0 { return 0; }
    r as isize
}

unsafe fn read_tray_data(cds: &COPYDATASTRUCT) -> Option<ShellTrayData> {
    if cds.lpData.is_null() || (cds.cbData as usize) < 8 + 24 { return None; }
    // SAFETY: ShellTrayData is all integers, arrays of them and a GUID, so all-zero bytes (and any others) are valid.
    let mut data: ShellTrayData = unsafe { std::mem::zeroed() };
    let n = (cds.cbData as usize).min(std::mem::size_of::<ShellTrayData>());
    // SAFETY: the caller promises lpData is valid for cbData bytes, and `n` is no more than that or than `data`'s size;
    // copied as bytes, so alignment doesn't matter.
    unsafe { std::ptr::copy_nonoverlapping(cds.lpData as *const u8, &mut data as *mut _ as *mut u8, n); }
    Some(data)
}

/// An app's Shell_NotifyIcon call (NotificationArea.SysTrayCallback): true when it worked.
fn tray_message(message: u32, nid: &NotifyIconData32) -> bool {
    let hwnd = HWND(nid.hwnd as usize as *mut _);
    // We always need hWnd for new icons, or for existing icons if no GUID is present.
    if hwnd.is_invalid() && (nid.guid == GUID::zeroed() || message == NIM_ADD) { return false; }
    let r = with(|h| match message {
        NIM_ADD | NIM_MODIFY => {
            let found = h.icons.iter().position(|i| i.matches(hwnd, nid.uid, nid.guid));
            let mut icon = match found {
                Some(n) => h.icons.remove(n),
                None => NotifyIcon {
                    hwnd, uid: nid.uid, guid: GUID::zeroed(), callback: 0, version: 0, title: String::new(), hidden: false,
                    icon: None, path: String::new(), placement: RECT::default(), last_click: [None; 3], desc: None,
                },
            };
            let mut changed = false;
            if nid.flags & NIF_STATE != 0 {
                let hidden = nid.state == 1;
                changed |= hidden != icon.hidden;
                icon.hidden = hidden;
            }
            if nid.flags & NIF_TIP != 0 {
                let tip = wstr(&nid.tip);
                if !tip.is_empty() && tip != icon.title { icon.title = tip; changed = true; }
            }
            if nid.flags & NIF_ICON != 0 {
                if nid.hicon != 0 {
                    match crate::ui::gfx().icon_from_hicon(HICON(nid.hicon as usize as *mut _)) {
                        Some(i) => icon.icon = Some(Rc::new(i)),
                        // Use the default only if there's no good icon already.
                        None => if icon.icon.is_none() { icon.icon = h.default_icon.clone() },
                    }
                } else { icon.icon = None; }
                changed = true;
            }
            if !hwnd.is_invalid() { icon.hwnd = hwnd; icon.uid = nid.uid; }
            if nid.flags & NIF_GUID != 0 { icon.guid = nid.guid; }
            if nid.version > 0 && nid.version <= 4 { icon.version = nid.version; }
            if nid.flags & NIF_MESSAGE != 0 { icon.callback = nid.callback; }
            match found {
                Some(n) => {
                    h.icons.insert(n, icon);
                    if changed { queue(); }
                    true
                }
                None => {
                    // We need a valid window to add a new icon.
                    if hwnd.is_invalid() { return false; }
                    // A menu bar-like place until the bar says where it is (ManagedShell's default).
                    let sw = GetSystemMetrics(SM_CXSCREEN);
                    icon.placement = RECT { left: sw - 200, top: 0, right: 23, bottom: 23 };
                    icon.path = window_path(hwnd);
                    if !icon.path.is_empty() { icon.desc = file_description(&icon.path); }
                    if icon.icon.is_none() { icon.icon = h.default_icon.clone(); }
                    let k = icon.key();
                    if !h.arrival.contains(&k) { h.arrival.push(k); }
                    h.icons.push(icon);
                    queue();
                    // A modify for an icon we didn't have yet: it's added, but the app hears it failed.
                    message != NIM_MODIFY
                }
            }
        }
        NIM_DELETE => match h.icons.iter().position(|i| i.hwnd == hwnd && i.uid == nid.uid) {
            Some(n) => { h.icons.remove(n); queue(); true }
            None => false,
        },
        NIM_SETVERSION => {
            if nid.version > 4 { return false; }
            if let Some(i) = h.icons.iter_mut().find(|i| i.matches(hwnd, nid.uid, nid.guid)) { i.version = nid.version; }
            true
        }
        _ => true,
    });
    r.unwrap_or(false)
}

/// Shell_NotifyIconGetRect: where an icon is.
fn icon_rect(id: WinNotifyIconIdentifier) -> LRESULT {
    let hwnd = HWND(id.hwnd as usize as *mut _);
    let make = |x: i32, y: i32| LRESULT((((y as u32 & 0xFFFF) << 16) | (x as u32 & 0xFFFF)) as isize);
    let r = with(|h| {
        if let Some(i) = h.icons.iter().find(|i| i.matches(hwnd, id.uid, id.guid)) { return Some(i.placement); }
        // A volume control asks where its (hidden) icon is: give it the tray.
        if id.guid == VOLUME_GUID {
            let sw = GetSystemMetrics(SM_CXSCREEN);
            return Some(RECT { left: 0, top: 0, right: sw, bottom: 23 });
        }
        None
    }).flatten();
    match (r, id.message) {
        (Some(p), 1) => make(p.left, p.top),
        (Some(p), 2) => make(p.right, p.bottom),
        _ => LRESULT(0),
    }
}

// ───────────────────────── app bars (the strip the top bar keeps free) ─────────────────────────

pub const ABM_NEW: i32 = 0;
pub const ABM_REMOVE: i32 = 1;
pub const ABM_QUERYPOS: i32 = 2;
pub const ABM_SETPOS: i32 = 3;
const ABM_GETTASKBARPOS: i32 = 5;

/// Windows sends app bar requests (such as the top bar's "keep this strip free") to whichever window is the
/// taskbar, which is now BarDock's tray window. Passed on as they are, Explorer can't read the ones that carry
/// their data in shared memory, and the strip stops being kept free. So copy that data into memory Explorer can
/// read, hand the request to Explorer, and copy its answer back. Every other request goes on unchanged (None).
unsafe fn pass_app_bar_message(mut amd: AppBarMsgDataV3) -> Option<LRESULT> {
    if !matches!(amd.message, ABM_QUERYPOS | ABM_SETPOS | ABM_GETTASKBARPOS) { return None; }
    let Some(Shared { alloc: sh_alloc, lock: sh_lock, unlock: sh_unlock, free: sh_free }) = shared_fns() else { return None };
    let explorer = super::taskbar::explorer_tray();
    if explorer.is_invalid() { return None; }
    let mut explorer_pid = 0;
    // SAFETY: `explorer_pid` is a local that outlives the call; Windows checks the window handle.
    unsafe { GetWindowThreadProcessId(explorer, Some(&mut explorer_pid)); }
    let size = std::mem::size_of::<AppBarDataV2>();
    // SAFETY: SHLockShared takes the app's handle and pid as plain values and checks them: it gives null unless the
    // handle is a memory block of that process, which it then maps into ours.
    let old = unsafe { sh_lock(amd.shared as isize as *mut c_void, amd.source_pid as u32) };
    if old.is_null() { return None; }
    // SAFETY: a null source asks for a new, empty block of `size` bytes for Explorer; nothing of ours is read.
    let shared = unsafe { sh_alloc(std::ptr::null(), size as u32, explorer_pid) };
    let mut result = None;
    if !shared.is_null() {
        // SAFETY: `shared` is the block just made for Explorer's pid; null if it can't be mapped.
        let data = unsafe { sh_lock(shared, explorer_pid) };
        if !data.is_null() {
            // SAFETY: `data` is our mapping of the new `size`-byte block. `old` is the app's APPBARDATA block, which
            // Windows made for these messages; it's mapped in whole pages, so `size` (48) bytes from it are in our
            // view even if the app made it smaller. Both are unlocked once here and not used after.
            unsafe {
                std::ptr::copy_nonoverlapping(old as *const u8, data as *mut u8, size);
                let _ = sh_unlock(data);
            }
            amd.shared = shared as isize as i64;
            amd.source_pid = explorer_pid as i32;
            let cds = COPYDATASTRUCT { dwData: 0, cbData: std::mem::size_of::<AppBarMsgDataV3>() as u32, lpData: &mut amd as *mut _ as *mut _ };
            // SAFETY: `cds` and the `amd` it points at live on this stack until the send returns, and cbData is
            // `amd`'s size; Windows copies them into Explorer.
            let r = unsafe { send_to_explorer(explorer, WM_COPYDATA, WPARAM(amd.abd.hwnd as usize), LPARAM(&cds as *const _ as isize)) };
            // Explorer may have changed the rectangle (that's what "query" is for): pass its answer back.
            // SAFETY: `shared` is still our block for Explorer's pid (freed only below); null if it can't be mapped.
            let answer = unsafe { sh_lock(shared, explorer_pid) };
            if !answer.is_null() {
                // SAFETY: both are mapped blocks with `size` bytes in view (see above), and `old` is still locked.
                unsafe {
                    std::ptr::copy_nonoverlapping(answer as *const u8, old as *mut u8, size);
                    let _ = sh_unlock(answer);
                }
            }
            result = Some(r);
        }
    }
    // SAFETY: `old` was locked above and not unlocked since; `shared` (if made) is ours and freed once, after its
    // last use.
    unsafe {
        let _ = sh_unlock(old);
        if !shared.is_null() { let _ = sh_free(shared, explorer_pid); }
    }
    result
}

/// The top bar's own app bar requests, sent straight to Explorer's taskbar from the caller's thread (the bar's
/// AppBar thread) rather than through BarDock's tray window: that relays on the UI thread, so it gives up after a
/// second, and while screens come and go Explorer is often busier than that. `rc` comes back as Explorer left it.
/// None when Explorer isn't there or didn't answer in `timeout_ms`; otherwise its answer.
pub fn app_bar_request(message: i32, hwnd: HWND, callback: u32, edge: u32, rc: &mut RECT, timeout_ms: u32) -> Option<usize> {
    let explorer = super::taskbar::explorer_tray();
    if explorer.is_invalid() { return None; }
    let mut explorer_pid = 0;
    // SAFETY: `explorer_pid` is a local that outlives the call; Windows checks the window handle.
    unsafe { GetWindowThreadProcessId(explorer, Some(&mut explorer_pid)); }
    let abd = AppBarDataV2 { cb_size: std::mem::size_of::<AppBarDataV2>() as i32, hwnd: hwnd.0 as usize as u32, callback, edge, rc: *rc, lparam: 0 };
    // As SHAppBarMessage does: the requests that answer with a rectangle carry the data in a block Explorer can
    // read and write too.
    let with_block = matches!(message, ABM_QUERYPOS | ABM_SETPOS | ABM_GETTASKBARPOS);
    let sh = if with_block { shared_fns() } else { None };
    if with_block && sh.is_none() { return None; }
    let block = match sh {
        // SAFETY: `abd` is a local of `size` bytes that SHAllocShared copies into a new block for Explorer's pid.
        Some(f) => unsafe { (f.alloc)(&abd as *const _ as *const c_void, std::mem::size_of::<AppBarDataV2>() as u32, explorer_pid) },
        None => std::ptr::null_mut(),
    };
    if with_block && block.is_null() { return None; }
    let mut amd = AppBarMsgDataV3 { abd, message, pad1: 0, shared: block as isize as i64, source_pid: explorer_pid as i32, pad2: 0 };
    let cds = COPYDATASTRUCT { dwData: 0, cbData: std::mem::size_of::<AppBarMsgDataV3>() as u32, lpData: &mut amd as *mut _ as *mut _ };
    let mut r = 0usize;
    // SAFETY: `cds` and the `amd` it points at live on this stack until the send returns, and cbData is `amd`'s
    // size; Windows copies them into Explorer. `r` is a local that outlives the call.
    let sent = unsafe { SendMessageTimeoutW(explorer, WM_COPYDATA, WPARAM(hwnd.0 as usize), LPARAM(&cds as *const _ as isize), SMTO_NORMAL, timeout_ms, Some(&mut r)) }.0 != 0;
    if let Some(f) = sh {
        if !sent {
            // Explorer may still read the block once it gets to the request, so it's left to it rather than freed.
            return None;
        }
        // SAFETY: `block` is ours for Explorer's pid and freed once, here; the mapping is AppBarDataV2-sized, read
        // unaligned, and unlocked once.
        unsafe {
            let p = (f.lock)(block, explorer_pid);
            if !p.is_null() {
                *rc = std::ptr::read_unaligned(p as *const AppBarDataV2).rc;
                let _ = (f.unlock)(p);
            }
            let _ = (f.free)(block, explorer_pid);
        }
    }
    sent.then_some(r)
}

/// shlwapi's shared-memory calls, found by name at run time as the C# does (DllImport "shlwapi.dll"). Linked at
/// build time they can bind to mingw's libshell32.a, whose names shell32 doesn't export, and the exe won't start.
#[derive(Clone, Copy)]
struct Shared {
    alloc: unsafe extern "system" fn(*const c_void, u32, u32) -> *mut c_void,
    lock: unsafe extern "system" fn(*mut c_void, u32) -> *mut c_void,
    unlock: unsafe extern "system" fn(*const c_void) -> BOOL,
    free: unsafe extern "system" fn(*mut c_void, u32) -> BOOL,
}

fn shared_fns() -> Option<Shared> {
    thread_local! { static FNS: std::cell::OnceCell<Option<Shared>> = const { std::cell::OnceCell::new() }; }
    // SAFETY: the dll and function names are static strings. Each pointer GetProcAddress gives is turned into the
    // signature shlwapi documents for that function, and shlwapi is never unloaded, so the pointers stay valid.
    FNS.with(|f| *f.get_or_init(|| unsafe {
        use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
        let lib = LoadLibraryW(w!("shlwapi.dll")).ok()?;
        let get = |name: windows::core::PCSTR| GetProcAddress(lib, name);
        Some(Shared {
            alloc: std::mem::transmute(get(windows::core::s!("SHAllocShared"))?),
            lock: std::mem::transmute(get(windows::core::s!("SHLockShared"))?),
            unlock: std::mem::transmute(get(windows::core::s!("SHUnlockShared"))?),
            free: std::mem::transmute(get(windows::core::s!("SHFreeShared"))?),
        })
    }))
}

// ───────────────────────── icons Explorer already has (ExplorerTrayService) ─────────────────────────

/// Explorer's TRAYDATA, which each tray toolbar button points to (64-bit Explorer).
#[repr(C)]
#[derive(Clone, Copy)]
struct TrayItem {
    hwnd: usize, uid: u32, callback: u32, state: u32, version: u32, hicon: usize, timer: usize,
    user_pref: u32, last_sound: u32, exe: [u16; 260], text: [u16; 260], seconds: u32, guid: GUID,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct TbButton { bitmap: i32, command: i32, state: u8, style: u8, reserved: [u8; 6], data: usize, string: isize }

/// On Windows 10 the icons Explorer is showing sit in toolbars: read them, so apps that don't answer
/// TaskbarCreated still show. (ManagedShell switches Explorer's auto-tray off while it reads; this reads the
/// overflow toolbar as well instead.) Windows 11 has no such toolbars: nothing to do.
fn explorer_items() {
    // SAFETY: read_toolbar only reads Explorer's memory through ReadProcessMemory into local structs of the sizes
    // asked for; any window handle is fine (a wrong one just makes its calls fail).
    unsafe {
        let tray = super::taskbar::explorer_tray();
        if tray.is_invalid() { return; }
        let mut bars = Vec::new();
        let notify = FindWindowExW(tray, None, Some(h!("TrayNotifyWnd")), None).unwrap_or_default();
        if !notify.is_invalid() {
            let pager = FindWindowExW(notify, None, Some(h!("SysPager")), None).unwrap_or_default();
            if !pager.is_invalid() { bars.push(FindWindowExW(pager, None, Some(h!("ToolbarWindow32")), None).unwrap_or_default()); }
        }
        let overflow = FindWindowW(Some(h!("NotifyIconOverflowWindow")), None).unwrap_or_default();
        if !overflow.is_invalid() { bars.push(FindWindowExW(overflow, None, Some(h!("ToolbarWindow32")), None).unwrap_or_default()); }
        for bar in bars.into_iter().filter(|b| !b.is_invalid()) { read_toolbar(bar); }
    }
}

unsafe fn read_toolbar(bar: HWND) {
    // SAFETY: TB_BUTTONCOUNT takes no pointers; Windows checks the window handle.
    let count = unsafe { ask_toolbar(bar, WM_USER + 24, WPARAM(0), LPARAM(0)) }; // TB_BUTTONCOUNT
    if count <= 0 { return; }
    let mut pid = 0;
    // SAFETY: `pid` is a local that outlives the call; Windows checks the window handle.
    unsafe { GetWindowThreadProcessId(bar, Some(&mut pid)); }
    // SAFETY: plain values only; the handle it gives is ours and closed at the end.
    let Ok(process) = (unsafe { OpenProcess(PROCESS_VM_OPERATION | PROCESS_VM_READ | PROCESS_VM_WRITE, false, pid) }) else { return };
    let size = std::mem::size_of::<TbButton>();
    // SAFETY: `process` is the open handle above; this reserves memory in Explorer's process, not ours.
    let buf = unsafe { VirtualAllocEx(process, None, size, MEM_COMMIT, PAGE_READWRITE) };
    if !buf.is_null() {
        for i in 0..count {
            // SAFETY: `buf` is a TbButton-sized block in the toolbar's own process (Explorer's), so TB_GETBUTTON writes
            // a TBBUTTON (the same 64-bit layout) into memory made for it there, not into ours.
            if unsafe { ask_toolbar(bar, WM_USER + 23, WPARAM(i as usize), LPARAM(buf as isize)) } == 0 { continue; } // TB_GETBUTTON
            // SAFETY: TbButton is all integers, so all-zero bytes are a valid value.
            let mut btn: TbButton = unsafe { std::mem::zeroed() };
            // SAFETY: writes at most `size` bytes, exactly `btn`'s size, into `btn`; any bytes are a valid TbButton.
            // A bad remote address only makes the call fail.
            if unsafe { ReadProcessMemory(process, buf, &mut btn as *mut _ as _, size, None) }.is_err() || btn.data == 0 { continue; }
            // SAFETY: TrayItem is all integers, arrays of them and a GUID, so all-zero bytes are a valid value.
            let mut item: TrayItem = unsafe { std::mem::zeroed() };
            // SAFETY: writes at most TrayItem's size into `item`, and any bytes are a valid TrayItem. `btn.data` is only
            // an address in Explorer's process; if it's wrong the call fails.
            if unsafe { ReadProcessMemory(process, btn.data as *const _, &mut item as *mut _ as _, std::mem::size_of::<TrayItem>(), None) }.is_err() { continue; }
            // SAFETY: NotifyIconData32 is all integers, arrays of them and a GUID, so all-zero bytes are a valid value.
            let mut nid: NotifyIconData32 = unsafe { std::mem::zeroed() };
            nid.cb_size = std::mem::size_of::<NotifyIconData32>() as i32;
            nid.hwnd = item.hwnd as u32;
            nid.uid = item.uid;
            nid.callback = item.callback;
            nid.hicon = item.hicon as u32;
            nid.version = item.version;
            nid.guid = item.guid;
            nid.state = if btn.state & 8 != 0 { 1 } else { 0 }; // TBSTATE_HIDDEN
            let text = wstr(&item.text);
            for (d, s) in nid.tip.iter_mut().zip(text.encode_utf16().take(127)) { *d = s; }
            nid.flags = NIF_GUID | NIF_MESSAGE | NIF_TIP | NIF_STATE | if item.hicon != 0 { NIF_ICON } else { 0 };
            tray_message(NIM_ADD, &nid);
        }
        // SAFETY: `buf` was reserved in that process by VirtualAllocEx above and is freed once, after its last use.
        let _ = unsafe { VirtualFreeEx(process, buf, 0, MEM_RELEASE) };
    }
    // SAFETY: `process` is the handle OpenProcess gave above, closed once here.
    let _ = unsafe { CloseHandle(process) };
}

// ───────────────────────── which icons, in what order ─────────────────────────

/// A copy of an icon for drawing.
#[derive(Clone)]
pub struct Shown { pub key: String, pub name: String, pub title: String, pub icon: Option<Rc<Icon>>, pub pinned: bool }

fn shown(h: &Host, i: &NotifyIcon) -> Shown {
    Shown { key: i.key(), name: i.name(), title: i.title.clone(), icon: i.icon.clone(), pinned: is_pinned(h, i) }
}

fn visible(h: &Host) -> impl Iterator<Item = &NotifyIcon> {
    h.icons.iter().filter(|i| !i.hidden && i.icon.is_some() && !i.is_skipped())
}

fn promoted_by_windows(h: &Host, i: &NotifyIcon) -> bool {
    !i.path.is_empty() && h.promoted.contains(&i.file_name().to_lowercase())
}

fn is_pinned(h: &Host, i: &NotifyIcon) -> bool {
    match &crate::ui::settings().tray_pinned { Some(p) => p.contains(&i.key()), None => promoted_by_windows(h, i) }
}

fn pinned_of(h: &Host) -> Vec<&NotifyIcon> {
    let s = crate::ui::settings();
    let mut v: Vec<&NotifyIcon>;
    match &s.tray_pinned {
        None => {
            v = visible(h).filter(|i| promoted_by_windows(h, i)).collect();
            v.sort_by_key(|i| h.arrival.iter().position(|k| *k == i.key()).map_or(-1, |n| n as i64));
        }
        Some(order) => {
            v = visible(h).filter(|i| order.contains(&i.key())).collect();
            v.sort_by_key(|i| order.iter().position(|k| *k == i.key()).unwrap_or(0));
        }
    }
    v
}

fn others_of(h: &Host) -> Vec<&NotifyIcon> {
    let s = crate::ui::settings();
    let mut v: Vec<&NotifyIcon> = visible(h).filter(|i| !is_pinned(h, i)).collect();
    v.sort_by_key(|i| {
        let k = i.key();
        match s.tray_order.iter().position(|o| *o == k) {
            Some(n) => n as i64,
            None => 100000 + h.arrival.iter().position(|a| *a == k).map_or(-1, |n| n as i64),
        }
    });
    v
}

/// The icons that sit in the bar, in your order.
pub fn pinned() -> Vec<Shown> { with(|h| pinned_of(h).into_iter().map(|i| shown(h, i)).collect()).unwrap_or_default() }

/// The rest, shown only in the card, in your order; new ones go at the end.
pub fn others() -> Vec<Shown> { with(|h| others_of(h).into_iter().map(|i| shown(h, i)).collect()).unwrap_or_default() }

/// Put an icon in the bar or the card, at a position in that group (usize::MAX: at the end).
pub fn place(key: &str, pinned: bool, index: usize) {
    let Some((pins_now, others_now)) = with(|h| {
        (pinned_of(h).iter().map(|i| i.key()).collect::<Vec<_>>(), others_of(h).iter().map(|i| i.key()).collect::<Vec<_>>())
    }) else { return };
    let mut s = (*crate::ui::settings()).clone();
    let k = key.to_string();
    // The first change takes over from "whatever Windows showed": write the current list down.
    let mut pins = s.tray_pinned.clone().unwrap_or_else(|| pins_now.clone());
    let mut others = others_now.clone();
    for o in &s.tray_order { if !others.contains(o) { others.push(o.clone()); } } // keep the order of apps not running now
    pins.retain(|x| *x != k);
    others.retain(|x| *x != k);
    // index counts only the icons showing in that group right now, not remembered ones that aren't running.
    let shown: Vec<&String> = if pinned { pins_now.iter() } else { others_now.iter() }.filter(|x| **x != k).collect();
    let list = if pinned { &mut pins } else { &mut others };
    let at = if index >= shown.len() {
        match shown.last() { Some(last) => list.iter().position(|x| x == *last).map_or(list.len(), |n| n + 1), None => list.len() }
    } else {
        list.iter().position(|x| x == shown[index]).unwrap_or(0)
    };
    list.insert(at.min(list.len()), k);
    s.tray_pinned = Some(pins);
    s.tray_order = others;
    s.save();
    crate::ui::set_settings(Rc::new(s));
    queue();
}

/// The apps whose icons you had showing on the Windows taskbar (Settings › Personalization › Taskbar › Other
/// system tray icons), by exe file name (lowercase).
fn load_promoted() -> HashSet<String> {
    let mut set = HashSet::new();
    // SAFETY: every buffer is passed with its real length (`len` = 256 wide chars, 4 bytes for the DWORD, 2048 bytes
    // for the path) and outlives its call. Key and value names are null-terminated: static ones, or the subkey name
    // RegEnumKeyExW just wrote with its terminator. `root` is opened here and closed once at the end.
    unsafe {
        let mut root = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, w!(r"Control Panel\NotifyIconSettings"), 0, KEY_READ, &mut root).is_err() { return set; }
        let mut i = 0;
        loop {
            let mut name = [0u16; 256];
            let mut len = name.len() as u32;
            if RegEnumKeyExW(root, i, PWSTR(name.as_mut_ptr()), &mut len, None, PWSTR::null(), None, None).is_err() { break; }
            i += 1;
            let mut promoted = 0u32;
            let mut size = 4u32;
            let sub = PCWSTR(name.as_ptr());
            if RegGetValueW(root, sub, w!("IsPromoted"), RRF_RT_REG_DWORD, None, Some(&mut promoted as *mut _ as _), Some(&mut size)).is_err() || promoted == 0 { continue; }
            let mut exe = [0u16; 1024];
            let mut size = (exe.len() * 2) as u32;
            if RegGetValueW(root, sub, w!("ExecutablePath"), RRF_RT_REG_SZ, None, Some(exe.as_mut_ptr() as _), Some(&mut size)).is_err() { continue; }
            let exe = wstr(&exe);
            if let Some(f) = std::path::Path::new(&exe).file_name() { set.insert(f.to_string_lossy().to_lowercase()); }
        }
        let _ = RegCloseKey(root);
    }
    set
}

// ───────────────────────── talking to the apps ─────────────────────────

fn cursor_param() -> u32 {
    let mut p = POINT::default();
    let _ = GetCursorPos(&mut p);
    ((p.y as u32 & 0xFFFF) << 16) | (p.x as u32 & 0xFFFF)
}

/// What a click on `key` needs, after telling the app where its icon is (some open their panel next to it).
fn target(key: &str, px: Option<RECT>) -> Option<(Target, String, String, Option<Rc<Icon>>)> {
    with(|h| {
        let i = h.icons.iter_mut().find(|i| i.key() == key)?;
        if let Some(px) = px { i.placement = px; }
        let t = Target { hwnd: i.hwnd, uid: i.uid, callback: i.callback, version: i.version };
        Some((t, i.name(), i.path.clone(), i.icon.clone()))
    }).flatten()
}

/// Mouse buttons as the C# names them.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Button { Left, Right, Middle }

fn button_index(b: Button) -> usize { match b { Button::Left => 0, Button::Right => 1, Button::Middle => 2 } }

/// The messages a press and release of `button` send (NotifyIcon.IconMouseDown + IconMouseUp).
fn send_click(key: &str, t: Target, button: Button, mouse: u32) {
    // Let the app take the focus, so its menu goes away when you click elsewhere.
    // SAFETY: plain values only: a process id.
    if let Err(e) = unsafe { AllowSetForegroundWindow(t.pid()) } { crate::log(&format!("tray click: the app may not take the focus ({e})")); }
    // SAFETY: takes nothing and returns a number.
    let dbl = unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime() } as u128;
    let n = button_index(button);
    let double = with(|h| {
        h.icons.iter_mut().find(|i| i.key() == key).map(|i| {
            let d = i.last_click[n].is_some_and(|l| l.elapsed().as_millis() <= dbl);
            i.last_click[n] = Some(Instant::now());
            d
        })
    }).flatten().unwrap_or(false);
    match button {
        Button::Left => {
            t.send(if double { WM_LBUTTONDBLCLK } else { WM_LBUTTONDOWN }, mouse);
            t.send(WM_LBUTTONUP, mouse);
            // Documented as version 4, but Explorer does this for version 3 as well.
            if t.version >= 3 { t.send(NIN_SELECT, mouse); }
        }
        Button::Middle => {
            t.send(if double { WM_MBUTTONDBLCLK } else { WM_MBUTTONDOWN }, mouse);
            t.send(WM_MBUTTONUP, mouse);
        }
        Button::Right => {
            t.send(if double { WM_RBUTTONDBLCLK } else { WM_RBUTTONDOWN }, mouse);
            t.send(WM_RBUTTONUP, mouse);
            if t.version >= 3 { t.send(WM_CONTEXTMENU, mouse); }
        }
    }
    with(|h| if let Some(i) = h.icons.iter_mut().find(|i| i.key() == key) { i.last_click[n] = Some(Instant::now()); });
}

/// A click on an icon: the app gets the same messages the Windows taskbar would send it.
/// `bar_bottom` is where the top bar ends (pixels): the app's menu opens below it.
pub fn click(key: &str, button: Button, px: RECT, bar_bottom: i32, scale: f32) {
    let Some((t, name, path, icon)) = target(key, Some(px)) else { return };
    // Apps written for current Windows open their menu at the point they're given: give them the spot just under
    // the icon, so the menu hangs below the bar. Older apps use the mouse position.
    let below = px.bottom.max(bar_bottom);
    let m = if button == Button::Right { ((below as u32 & 0xFFFF) << 16) | (((px.left + px.right) / 2) as u32 & 0xFFFF) } else { cursor_param() };
    let anchor_x = (px.left + px.right) / 2 + (16.0 * scale).round() as i32;
    let edge_y = below + (6.0 * scale).round() as i32;
    if t.callback == 0 {
        // Windows Security only tells the tray it started with (Explorer's, at sign-in) how its clicks come; to us
        // it says nothing, so clicks can't reach it. Do what its icon does instead.
        if path.to_lowercase().ends_with("securityhealthsystray.exe") {
            if button == Button::Right { security_menu(icon, &name, scale, anchor_x, edge_y) } else { open_windows_security() }
        } else {
            crate::log(&format!("tray click: {name} didn't say how to click it"));
        }
        return;
    }
    crate::log(&format!("tray click: {button:?} on {name} (window {:?}, version {}, message {}, id {})", t.hwnd.0, t.version, t.callback, t.uid));
    let k = key.to_string();
    let send: Rc<dyn Fn()> = Rc::new(move || {
        if let Some((t, ..)) = target(&k, Some(px)) { send_click(&k, t, button, m); }
    });
    if crate::ui::settings().tray_glass_menus {
        super::traymenu::click(t, icon, &name, button, send, scale, anchor_x, edge_y, bar_bottom);
    } else {
        send();
        keep_menu_below(bar_bottom);
    }
}

fn open_windows_security() {
    crate::sys::work::on_shell_thread(|| {
        let r = ShellExecuteW(None, Some(h!("open")), h!("windowsdefender:"), None, None, SW_SHOWNORMAL);
        if r.0 as isize <= 32 { crate::log("windows security: could not open"); }
    });
}

fn security_menu(icon: Option<Rc<Icon>>, name: &str, scale: f32, anchor_x: i32, edge_y: i32) {
    use crate::ui::menu::{icons, At, Menu};
    let mut m = Menu::new();
    match icon {
        Some(i) => m.header_icon(i, name, ""),
        None => m.header_tile(None, Some(icons::TRAY), name, "", None),
    }
    m.separator();
    m.item("Open Windows Security", None, open_windows_security);
    m.scale(scale);
    m.open(anchor_x, edge_y, At::Below);
}

/// Apps place tray menus as if the taskbar were at the bottom of the screen, so at the top they open upward into
/// the bar. For a moment after a click, move a Windows menu that does that down below the bar (every 15 ms, for
/// up to 1.5 s, as the C#).
pub(super) fn keep_menu_below(bar_bottom: i32) {
    fn step(until: Instant, bar_bottom: i32) {
        if Instant::now() > until { return; }
        let menu = FindWindowW(Some(h!("#32768")), None).unwrap_or_default();
        let mut r = RECT::default();
        if menu.is_invalid() || !IsWindowVisible(menu).as_bool() || GetWindowRect(menu, &mut r).is_err() {
            crate::ui::after(15, move || step(until, bar_bottom));
            return;
        }
        if r.top < bar_bottom + 2 {
            let _ = SetWindowPos(menu, None, r.left, bar_bottom + 4, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        }
    }
    let until = Instant::now() + Duration::from_millis(1500);
    crate::ui::after(15, move || step(until, bar_bottom));
}

fn alive(t: &Target, key: &str) -> bool {
    if IsWindow(t.hwnd).as_bool() { return true; }
    // RemoveIfInvalid: the app went without saying.
    with(|h| h.icons.retain(|i| i.key() != key));
    queue();
    false
}

/// The pointer came onto (true) or left an icon.
pub fn hover(key: &str, enter: bool, px: RECT) {
    let Some((t, ..)) = target(key, Some(px)) else { return };
    if !alive(&t, key) { return; }
    let m = cursor_param();
    if enter {
        t.send(WM_MOUSEHOVER_, m);
        if t.version > 3 { t.send(NIN_POPUPOPEN, m); }
    } else {
        t.send(WM_MOUSELEAVE_, m);
        if t.version > 3 { t.send(NIN_POPUPCLOSE, m); }
    }
}

/// The pointer moved over an icon.
pub fn mouse_move(key: &str) {
    let Some((t, ..)) = target(key, None) else { return };
    if alive(&t, key) { t.send(WM_MOUSEMOVE, cursor_param()); }
}

// ───────────────────────── helpers ─────────────────────────

/// The exe of the process that owns a window.
fn window_path(hwnd: HWND) -> String {
    let mut pid = 0;
    // SAFETY: `pid` is a local that outlives the call; Windows checks the window handle (a stale one gives 0).
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    crate::win::process_path(pid).unwrap_or_default()
}

fn file_description(exe: &str) -> Option<String> { crate::win::version_string(exe, "FileDescription") }

