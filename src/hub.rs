//! Shared state for the bar and the dock (Hub.cs and WindowTracker.cs): the open app windows (the ones Alt+Tab would
//! show) and the one in front. Refreshed every 400 ms, and 40 ms after the foreground window changes, a window is
//! restored or a window moves (WinEvent hooks), as BarDock does. Listeners (`on_change`) hear about it only when
//! something they could show changed. The bar reads `foreground()`.
#![allow(dead_code)]

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use windows::core::PWSTR;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Storage::Packaging::Appx::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::Shell::PropertiesSystem::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use crate::win::{FindWindowExW, GetAncestor, GetForegroundWindow, IsIconic, IsWindow, IsWindowVisible, SetTimer, SetWinEventHook};
use windows::core::h;

#[derive(Clone, Debug)]
pub struct AppWindow {
    pub hwnd: HWND,
    pub title: String,
    /// The exe's full path ("" when it couldn't be read).
    pub exe: String,
    /// The Store app id ("family!app") when it's known already (see `app_id_of`), else "".
    pub app_id: String,
    /// A friendly app name: "File Explorer", "Microsoft Edge", "Notepad"… (DisplayName).
    pub name: String,
    pub pid: u32,
    /// The key windows are grouped by into one dock icon: the lower-case exe path, or "uwp:Title".
    pub key: String,
    pub frame: RECT,
    pub minimized: bool,
}

#[derive(Default)]
struct Hub {
    started: bool,
    windows: Vec<AppWindow>,
    foreground: Option<AppWindow>,
    desktop: bool,
    signature: u64,
    soon: bool,
    listeners: Vec<Rc<dyn Fn()>>,
    tick_listeners: Vec<Rc<dyn Fn()>>,
    paths: HashMap<u32, String>,
    frame_apps: HashMap<isize, String>,
    aumid_exe: HashMap<String, Option<String>>,
    names: HashMap<String, String>,
    exe_app_ids: HashMap<String, Option<String>>,
}

thread_local! {
    static HUB: RefCell<Hub> = RefCell::new(Hub::default());
}

/// The open app windows, in z-order (front first).
pub fn windows() -> Vec<AppWindow> { HUB.with(|h| h.borrow().windows.clone()) }
/// Look at the windows without copying them.
pub fn with_windows<R>(f: impl FnOnce(&[AppWindow]) -> R) -> R { HUB.with(|h| f(&h.borrow().windows)) }
/// The app window in front (kept while our own bar or dock is clicked); None when the desktop is.
pub fn foreground() -> Option<AppWindow> { HUB.with(|h| h.borrow().foreground.clone()) }
pub fn desktop_in_front() -> bool { HUB.with(|h| h.borrow().desktop) }

/// Call `f` whenever the windows or the one in front changed.
pub fn on_change(f: impl Fn() + 'static) { HUB.with(|h| h.borrow_mut().listeners.push(Rc::new(f))); }
/// Call `f` on every 400 ms look, changed or not (the C#'s Hub raises Changed on each).
pub fn on_tick(f: impl Fn() + 'static) { HUB.with(|h| h.borrow_mut().tick_listeners.push(Rc::new(f))); }

/// Start watching (once): a first look, the 400 ms timer and the hooks.
pub fn start() {
    if HUB.with(|h| std::mem::replace(&mut h.borrow_mut().started, true)) { return; }
    refresh();
    SetTimer(HWND::default(), 0, 400, Some(tick));
    let flags = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
    for (a, b) in [(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND), (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND),
                   (EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE), (EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_NAMECHANGE),
                   // Cloaked and uncloaked: Store apps and a switch of virtual desktop show and hide windows so.
                   (0x8017, 0x8018)] {
        SetWinEventHook(a, b, None, Some(on_event), 0, 0, flags);
    }
}

unsafe extern "system" fn tick(_: HWND, _: u32, _: usize, _: u32) {
    refresh();
    let ls: Vec<_> = HUB.with(|h| h.borrow().tick_listeners.clone());
    for f in ls { f(); }
}

unsafe extern "system" fn on_event(_: HWINEVENTHOOK, evt: u32, hwnd: HWND, obj: i32, child: i32, _: u32, _: u32) {
    if evt != EVENT_SYSTEM_FOREGROUND && evt != EVENT_SYSTEM_MINIMIZESTART && evt != EVENT_SYSTEM_MINIMIZEEND {
        // Only whole top-level windows (not the caret, the cursor or a control's text).
        if obj != OBJID_WINDOW.0 || child != 0 || hwnd.is_invalid() || GetAncestor(hwnd, GA_ROOT) != hwnd { return; }
        if evt == EVENT_OBJECT_REORDER || evt == EVENT_OBJECT_SELECTION || evt == EVENT_OBJECT_STATECHANGE || evt == EVENT_OBJECT_FOCUS { return; }
        if (evt == EVENT_OBJECT_SHOW || evt == EVENT_OBJECT_HIDE || evt == EVENT_OBJECT_NAMECHANGE || evt == EVENT_OBJECT_DESTROY)
            // SAFETY: GetWindow takes only a window handle, which Windows checks (a closed one just fails).
            && unsafe { GetWindow(hwnd, GW_OWNER) }.map(|o| !o.is_invalid()).unwrap_or(false) { return; }
    }
    soon();
}

/// Refresh in 40 ms (several events at once refresh once).
pub fn soon() {
    if HUB.with(|h| std::mem::replace(&mut h.borrow_mut().soon, true)) { return; }
    crate::ui::after(40, || { HUB.with(|h| h.borrow_mut().soon = false); refresh(); });
}

/// Look at the windows again now, and tell the listeners if anything changed.
pub fn refresh() {
    let changed = HUB.with(|h| {
        let mut h = h.borrow_mut();
        let list = snapshot(&mut h);
        let desktop = is_desktop_foreground();
        let mut fg = foreground_now(&mut h);
        // Minimizing a window can leave it, or a hidden shell window, in front: then no app is, as with the
        // desktop. An app kept from before (our own bar was clicked, say) only while its window is still up.
        if fg.as_ref().map(|w| w.minimized).unwrap_or(false) { fg = None; }
        if fg.is_some() { h.foreground = fg; }
        else if desktop || minimized_in_front() { h.foreground = None; }
        else if let Some(f) = &h.foreground {
            if !IsWindow(f.hwnd).as_bool() || IsIconic(f.hwnd).as_bool() || !IsWindowVisible(f.hwnd).as_bool() { h.foreground = None; }
            // Still up: keep it as it is now (it may have moved or been renamed meanwhile).
            else if let Some(n) = list.iter().find(|w| w.hwnd == f.hwnd) { h.foreground = Some(n.clone()); }
        }
        h.windows = list;
        h.desktop = desktop;
        let sig = signature(&h);
        let c = sig != h.signature;
        h.signature = sig;
        c
    });
    if changed {
        let ls: Vec<_> = HUB.with(|h| h.borrow().listeners.clone());
        for l in ls { l(); }
    }
}

fn signature(h: &Hub) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut s = std::collections::hash_map::DefaultHasher::new();
    for w in &h.windows {
        (w.hwnd.0 as isize, &w.title, &w.key, w.minimized, w.frame.left, w.frame.top, w.frame.right, w.frame.bottom).hash(&mut s);
    }
    h.foreground.as_ref().map(|f| f.hwnd.0 as isize).hash(&mut s);
    h.desktop.hash(&mut s);
    s.finish()
}

fn snapshot(h: &mut Hub) -> Vec<AppWindow> {
    struct Acc<'a> { h: &'a mut Hub, list: Vec<AppWindow> }
    unsafe extern "system" fn each(hw: HWND, l: LPARAM) -> BOOL {
        // SAFETY: an EnumWindows callback: lParam is the &mut Acc passed just below, alive for the whole
        // enumeration and not touched by anything else meanwhile.
        let acc = unsafe { &mut *(l.0 as *mut Acc) };
        if let Some(w) = describe(acc.h, hw) { acc.list.push(w); }
        TRUE
    }
    let mut acc = Acc { h, list: Vec::new() };
    // SAFETY: `each` reads lParam back as exactly this Acc, which outlives the (synchronous) enumeration.
    unsafe { let _ = EnumWindows(Some(each), LPARAM(&mut acc as *mut _ as isize)); }
    let list = acc.list;
    // Forget paths of processes that are gone (pids get reused), and store windows that closed.
    let pids: HashSet<u32> = list.iter().map(|w| w.pid).collect();
    h.paths.retain(|p, _| pids.contains(p));
    let hw: HashSet<isize> = list.iter().map(|w| w.hwnd.0 as isize).collect();
    h.frame_apps.retain(|k, _| hw.contains(k));
    list
}

const SKIP_CLASSES: [&str; 8] = [
    "Progman", "WorkerW", "Shell_TrayWnd", "Shell_SecondaryTrayWnd", "Windows.UI.Core.CoreWindow",
    "XamlExplorerHostIslandWindow", "TopLevelWindowForOverflowXamlIsland", "Shell_InputSwitchTopLevelWindow",
];

pub use crate::win::{class_of, package_folder, process_path, title_of, version_string};

fn cloaked(h: HWND) -> bool {
    let mut c = 0u32;
    // SAFETY: DWMWA_CLOAKED is a DWORD: `c` is a u32 local and the size given is 4.
    unsafe { DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut c as *mut _ as _, 4).is_ok() && c != 0 }
}

fn describe(hub: &mut Hub, h: HWND) -> Option<AppWindow> {
    // SAFETY: only window handles go in (one that has closed just makes a call fail), and the out-parameters are
    // locals: pids and a RECT.
    unsafe {
        if !IsWindowVisible(h).as_bool() || cloaked(h) { return None; }
        if GetWindow(h, GW_OWNER).map(|o| !o.is_invalid()).unwrap_or(false) { return None; }
        let ex = GetWindowLongPtrW(h, GWL_EXSTYLE) as u32;
        let app = ex & WS_EX_APPWINDOW.0 != 0;
        if ex & WS_EX_TOOLWINDOW.0 != 0 && !app { return None; }
        if ex & WS_EX_NOACTIVATE.0 != 0 && !app { return None; }
        let cls = class_of(h);
        if SKIP_CLASSES.contains(&cls.as_str()) { return None; }
        let title = title_of(h);
        if title.is_empty() { return None; }
        let mut pid = 0u32;
        GetWindowThreadProcessId(h, Some(&mut pid));
        if pid == GetCurrentProcessId() { return None; }

        let mut path = path_of(hub, pid);
        let mut key = path.to_lowercase();
        if cls == "ApplicationFrameWindow" {
            // A Store app: the real process owns a child CoreWindow (only while not minimized).
            let core = FindWindowExW(h, None, Some(h!("Windows.UI.Core.CoreWindow")), None).unwrap_or_default();
            let mut app_path = None;
            if !core.is_invalid() {
                let mut cpid = 0u32;
                GetWindowThreadProcessId(core, Some(&mut cpid));
                let cp = path_of(hub, cpid);
                if !cp.is_empty() { hub.frame_apps.insert(h.0 as isize, cp.clone()); app_path = Some(cp); }
            }
            if app_path.is_none() { app_path = hub.frame_apps.get(&(h.0 as isize)).cloned(); }
            if app_path.is_none() {
                // Minimized since before BarDock started: ask the window which app it is.
                if let Some(id) = aumid_of(h) {
                    app_path = exe_of_aumid(hub, &id);
                    if let Some(p) = &app_path { hub.frame_apps.insert(h.0 as isize, p.clone()); }
                }
            }
            match app_path { Some(p) => { key = p.to_lowercase(); path = p; } None => key = format!("uwp:{title}") }
        }
        // The visible frame, without the invisible resize border (Native.GetFrame).
        let frame = crate::bar::win::frame_of(h);
        let mut w = AppWindow { hwnd: h, title, exe: path, app_id: String::new(), name: String::new(), pid, key, frame, minimized: IsIconic(h).as_bool() };
        w.app_id = hub.exe_app_ids.get(&w.exe).cloned().flatten().unwrap_or_default();
        w.name = display_name_in(hub, &w);
        Some(w)
    }
}

fn path_of(hub: &mut Hub, pid: u32) -> String {
    if let Some(p) = hub.paths.get(&pid) { return p.clone(); }
    let p = process_path(pid).unwrap_or_default();
    hub.paths.insert(pid, p.clone());
    p
}

// ── Store app identity ──

/// The app id Windows groups a window under (PKEY_AppUserModel_ID).
fn aumid_of(h: HWND) -> Option<String> {
    // SAFETY: the property store is ours for this call; PropVariantToStringAlloc's string is read once, then
    // freed once with CoTaskMemFree as its docs say.
    unsafe {
        let store: IPropertyStore = SHGetPropertyStoreForWindow(h).ok()?;
        let key = PROPERTYKEY { fmtid: windows::core::GUID::from_u128(0x9F4C2855_9F79_4B39_A8D0_E1D42DE1D5F3), pid: 5 };
        let v = store.GetValue(&key).ok()?;
        let s = windows::Win32::System::Com::StructuredStorage::PropVariantToStringAlloc(&v).ok()?;
        let r = s.to_string().ok();
        windows::Win32::System::Com::CoTaskMemFree(Some(s.0 as _));
        r.filter(|s| !s.is_empty())
    }
}

/// True for an exe that belongs to a Store (packaged) app: it can't be started from the exe itself.
pub fn is_packaged(exe: &str) -> bool { exe.to_lowercase().contains("\\windowsapps\\") }

/// The id a Store app is started by ("family!app", as in shell:AppsFolder\family!app), or None. Asked of the window
/// first (Store apps in a frame), then of its process (packaged desktop apps such as Notepad or the new Outlook).
/// Remembered per exe, so it can still be told after the app has closed.
pub fn app_id_of(w: &AppWindow) -> Option<String> {
    if !w.exe.is_empty() {
        if let Some(k) = HUB.with(|h| h.borrow().exe_app_ids.get(&w.exe).cloned()) { return k; }
    }
    let mut id = aumid_of(w.hwnd).filter(|s| s.contains('!'));
    if id.is_none() {
        // SAFETY: `len` starts as buf's length (512), so Windows writes at most that many u16s, then sets it to the
        // count with the terminating null. The process handle is ours and closed once.
        unsafe {
            if let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, w.pid) {
                let mut len = 512u32;
                let mut buf = vec![0u16; 512];
                if GetApplicationUserModelId(h, &mut len, PWSTR(buf.as_mut_ptr())) == ERROR_SUCCESS {
                    let s = String::from_utf16_lossy(&buf[..(len as usize).saturating_sub(1)]);
                    if s.contains('!') { id = Some(s); }
                }
                let _ = CloseHandle(h);
            }
        }
    }
    if !w.exe.is_empty() && (id.is_some() || !w.key.starts_with("uwp:")) {
        HUB.with(|h| h.borrow_mut().exe_app_ids.insert(w.exe.clone(), id.clone()));
    }
    id
}

/// What to keep in the dock for an open app: its exe, or for a Store app its id (and the exe's name, so its windows
/// are still recognised as this app).
pub fn pin_for(w: &AppWindow, name: &str) -> Option<crate::settings::PinnedApp> {
    if w.exe.is_empty() { return None; }
    let mut p = crate::settings::PinnedApp { name: name.into(), ..Default::default() };
    if !is_packaged(&w.exe) { p.path = w.exe.clone(); return Some(p); }
    let id = app_id_of(w)?;
    p.path = format!("shell:AppsFolder\\{id}");
    p.matches = std::path::Path::new(&w.exe).file_name().map(|n| n.to_string_lossy().to_string());
    Some(p)
}

/// The exe of a Store app, from its package's manifest.
fn exe_of_aumid(hub: &mut Hub, aumid: &str) -> Option<String> {
    let bang = aumid.find('!')?;
    if let Some(c) = hub.aumid_exe.get(aumid) { return c.clone(); }
    let (family, app) = (&aumid[..bang], &aumid[bang + 1..]);
    let exe = package_folder(family).and_then(|folder| {
        let xml = std::fs::read_to_string(std::path::Path::new(&folder).join("AppxManifest.xml")).ok()?;
        let mut rest = &xml[..];
        while let Some(i) = rest.find("<Application ") {
            let tag = &rest[i..i + rest[i..].find('>').unwrap_or(0)];
            if attr(tag, "Id").map(|s| s.eq_ignore_ascii_case(app)).unwrap_or(false) {
                let rel = attr(tag, "Executable")?;
                let p = std::path::Path::new(&folder).join(rel.replace('/', "\\"));
                return p.exists().then(|| p.to_string_lossy().to_string());
            }
            rest = &rest[i + 1..];
        }
        None
    });
    hub.aumid_exe.insert(aumid.to_string(), exe.clone());
    exe
}

pub fn attr(s: &str, name: &str) -> Option<String> {
    let key = format!(" {name}=\"");
    let i = s.find(&key)? + key.len();
    let j = s[i..].find('"')?;
    Some(s[i..i + j].to_string())
}

// ── names ──

fn display_name_in(hub: &mut Hub, w: &AppWindow) -> String {
    if w.key.starts_with("uwp:") { return w.title.clone(); }
    let file = std::path::Path::new(&w.exe).file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    if file == "explorer.exe" { return "File Explorer".into(); }
    if file == "applicationframehost.exe" { return w.title.clone(); }
    if let Some(n) = hub.names.get(&w.exe) { return n.clone(); }
    let n = name_of_exe(&w.exe);
    hub.names.insert(w.exe.clone(), n.clone());
    n
}

/// A friendly app name: "File Explorer", "Microsoft Edge", "Notepad"…
pub fn display_name(w: &AppWindow) -> String { HUB.with(|h| display_name_in(&mut h.borrow_mut(), w)) }

/// An exe's name for people: its FileDescription, else its ProductName, else the file's name.
pub fn name_of_exe(exe: &str) -> String {
    if exe.is_empty() { return "App".into(); }
    let stem = std::path::Path::new(exe).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let mut n = version_string(exe, "FileDescription").or_else(|| version_string(exe, "ProductName")).unwrap_or_else(|| stem.clone());
    // The new Notepad describes itself as "Notepad.exe".
    if n.to_lowercase().ends_with(".exe") { n.truncate(n.len() - 4); }
    // Some descriptions are long ("Microsoft Edge Browser Process"…); keep them short.
    if n.chars().count() > 28 { n = stem; }
    n
}

// ── the window in front ──

fn foreground_now(hub: &mut Hub) -> Option<AppWindow> {
    // SAFETY: only window handles go in, and the pid is written to a local u32.
    unsafe {
        let mut fg = GetForegroundWindow();
        if fg.is_invalid() { return None; }
        let mut pid = 0u32;
        GetWindowThreadProcessId(fg, Some(&mut pid));
        if pid == GetCurrentProcessId() { return None; }
        // Dialogs: use their top-level owner.
        let root = GetAncestor(fg, GA_ROOTOWNER);
        if !root.is_invalid() { fg = root; }
        describe(hub, fg)
    }
}

/// The window in front is a minimized one (the last window was just minimized).
pub fn minimized_in_front() -> bool {
    let fg = GetForegroundWindow();
    if fg.is_invalid() { return false; }
    let root = GetAncestor(fg, GA_ROOTOWNER);
    IsIconic(if root.is_invalid() { fg } else { root }).as_bool()
}

pub fn is_desktop_foreground() -> bool {
    let fg = GetForegroundWindow();
    if fg.is_invalid() { return true; }
    matches!(class_of(fg).as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd")
}
