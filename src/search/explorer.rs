//! Handy actions for File Explorer (ExplorerActions.cs): new folder, copy path, terminal here and show/hide hidden
//! files, acting on the folder open in the Explorer window in front. The bar draws the buttons; this is what they do.

use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicBool, Ordering};

use windows::core::{GUID, HSTRING, VARIANT};
use windows::Win32::Foundation::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Registry::*;
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use super::disp::{self, Disp};
use crate::win::class_of;
use crate::win::{IsWindow, IsWindowVisible, PostMessageW, SetForegroundWindow};

pub const EXPLORER_CLASS: &str = "CabinetWClass";
const SID_STOP_LEVEL_BROWSER: GUID = GUID::from_u128(0x4C96BE40_915C_11CF_99D3_00AA004AE837);
const ADVANCED_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Advanced";
const CMD_REFRESH: usize = 0x7103;

/// Explorer is asked on a thread of its own: each question is a call into Explorer, which waits as long as the
/// window does (a network folder that doesn't answer, "Working on it…"), and the bar mustn't wait with it.
static LANE: crate::sys::work::Lane = crate::sys::work::Lane::new("BarDock explorer", true);
static ASKING: AtomicBool = AtomicBool::new(false);

thread_local! {
    // Kept between calls: making it is the slow part. Only used on LANE's thread.
    static SHELL: RefCell<Option<Disp>> = const { RefCell::new(None) };
    static LOGGED: Cell<bool> = const { Cell::new(false) };
}

fn log_once(what: &str, e: &str) {
    if LOGGED.with(|l| l.replace(true)) { return; }
    crate::log(&format!("explorer actions {what}: {e}"));
}

/// Whether this window is a File Explorer window.
pub fn is_explorer(h: HWND) -> bool { !h.is_invalid() && !h.0.is_null() && class_of(h) == EXPLORER_CLASS }

/// The folder open in this Explorer window, to `then` on the UI thread; nothing happens while the last question
/// is still waiting on Explorer.
pub fn folder_soon(h: HWND, then: impl FnOnce(Option<String>) + 'static) {
    if ASKING.swap(true, Ordering::AcqRel) { return; }
    let hh = h.0 as isize;
    crate::sys::work::run_on(&LANE, move || {
        let f = current_folder(HWND(hh as _));
        ASKING.store(false, Ordering::Release);
        f
    }, then);
}

/// The folder open in this Explorer window (its active tab), or None for places that aren't folders on disk,
/// such as This PC or a library.
fn current_folder(h: HWND) -> Option<String> {
    let (item, _view) = active_tab(h)?;
    let path = item.obj("Document").and_then(|d| d.obj("Folder")).and_then(|f| f.obj("Self")).map(|s| s.str("Path"));
    path.filter(|p| is_folder_path(p))
}

fn is_folder_path(p: &str) -> bool {
    if p.is_empty() || p.starts_with("::") { return false; }
    let b = p.as_bytes();
    (b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/')) || p.starts_with("\\\\")
}

/// The last two parts of a path, for showing in the bar: "Documents › Projects".
pub fn crumb(path: &str) -> String {
    let parts: Vec<&str> = path.split(['\\', '/']).filter(|s| !s.is_empty()).collect();
    match parts.len() { 0 => path.to_string(), 1 => parts[0].to_string(), n => format!("{} › {}", parts[n - 2], parts[n - 1]) }
}

fn hwnd_of(w: &Disp) -> Option<i64> {
    let v = w.get("HWND").ok()?;
    i64::try_from(&v).ok().or_else(|| i32::try_from(&v).ok().map(|x| x as i64))
}

/// The Shell's object for the tab showing in this window. Windows 11 puts several tabs in one window (they share
/// its handle): the one in front is the one whose view is visible.
fn active_tab(h: HWND) -> Option<(Disp, Option<IShellView>)> {
    if !is_explorer(h) { return None; }
    let shell = SHELL.with(|s| {
        let mut s = s.borrow_mut();
        if s.is_none() { *s = Disp::create("Shell.Application"); }
        s.as_ref().map(|d| Disp(d.0.clone()))
    })?;
    let windows = match shell.call_obj("Windows", &[]) { Some(w) => w, None => { log_once("folder", "Shell.Application.Windows failed"); return None; } };
    let count = windows.get("Count").map(|v| disp::as_i32(&v)).unwrap_or(0);
    let want = h.0 as i64;
    let mut first: Option<Disp> = None;
    for i in 0..count {
        let Some(w) = windows.call_obj("Item", &[VARIANT::from(i)]) else { continue };
        if hwnd_of(&w) != Some(want) { continue; }
        if first.is_none() { first = Some(Disp(w.0.clone())); }
        let Some(view) = shell_view_of(&w) else { continue };
        // SAFETY: `view` is a live shell view we hold a reference to; it only hands back its window handle.
        if let Ok(vh) = unsafe { view.GetWindow() } {
            if IsWindowVisible(vh).as_bool() { return Some((w, Some(view))); }
        }
    }
    let first = first?;
    let view = shell_view_of(&first);
    Some((first, view))
}

fn shell_view_of(item: &Disp) -> Option<IShellView> {
    // SAFETY: COM calls on objects we hold references to; each returns a new owned interface or an error.
    unsafe {
        let sp: IServiceProvider = windows::core::Interface::cast(&item.0).ok()?;
        let browser: IShellBrowser = sp.QueryService(&SID_STOP_LEVEL_BROWSER).ok()?;
        browser.QueryActiveShellView().ok()
    }
}

// ───────────────────────── actions ─────────────────────────

/// Make "New folder" (or "New folder (2)"…) in `folder`, then select it in the Explorer window ready to type its
/// name, like Ctrl+Shift+N.
pub fn new_folder(h: HWND, folder: &str) {
    let (hh, folder) = (h.0 as isize, folder.to_string());
    crate::sys::work::run_on(&LANE, move || {
        let h = HWND(hh as _);
        let base = std::path::Path::new(&folder);
        let mut path = base.join("New folder");
        let mut n = 2;
        while path.exists() { path = base.join(format!("New folder ({n})")); n += 1; }
        if let Err(e) = std::fs::create_dir(&path) { crate::log(&format!("explorer new folder: {e}")); return; }
        // Explorer shows the new folder a moment later: try to select it a few times.
        let path = path.to_string_lossy().to_string();
        for tries in 0..8 {
            std::thread::sleep(std::time::Duration::from_millis(if tries == 0 { 120 } else { 200 }));
            if select_for_rename(h, &path) { break; }
        }
    }, |_| {});
}

fn select_for_rename(h: HWND, path: &str) -> bool {
    if !IsWindow(h).as_bool() { return true; } // the window has gone: nothing more to do
    let Some((item, view)) = active_tab(h) else { return false };
    let _ = SetForegroundWindow(h);
    const SVSI_SELECT: i32 = 1;
    const SVSI_EDIT: i32 = 3;
    const SVSI_DESELECTOTHERS: i32 = 4;
    const SVSI_ENSUREVISIBLE: i32 = 8;
    const SVSI_FOCUSED: i32 = 16;
    if let Some(view) = &view {
        // SAFETY: SHParseDisplayName gives us a pidl we own; `child` points into it and is used only before the
        // pidl is freed, once, with CoTaskMemFree.
        unsafe {
            let mut pidl: *mut ITEMIDLIST = std::ptr::null_mut();
            if SHParseDisplayName(&HSTRING::from(path), None, &mut pidl, 0, None).is_ok() && !pidl.is_null() {
                let child = ILFindLastID(pidl);
                let flags = SVSI_EDIT | SVSI_SELECT | SVSI_DESELECTOTHERS | SVSI_ENSUREVISIBLE | SVSI_FOCUSED;
                let ok = !child.is_null() && view.SelectItem(child, flags as u32).is_ok();
                CoTaskMemFree(Some(pidl as _));
                if ok { return true; }
            }
        }
    }
    // The other way in: the folder view's scripting object.
    let Some(doc) = item.obj("Document") else { return false };
    let name = path.rsplit('\\').next().unwrap_or(path);
    let Some(it) = doc.obj("Folder").and_then(|f| f.call_obj("ParseName", &[VARIANT::from(name)])) else { return false };
    let flags = SVSI_EDIT | SVSI_DESELECTOTHERS | SVSI_ENSUREVISIBLE | SVSI_FOCUSED;
    let obj = VARIANT::from(windows::core::IUnknown::from(it.0.clone()));
    doc.call("SelectItem", &[obj, VARIANT::from(flags)]).is_ok()
}

/// Put the selected items' paths on the clipboard (one per line), or the folder's path if nothing is selected;
/// then `done(true)` on the UI thread, or `done(false)` if it couldn't.
pub fn copy_path(h: HWND, folder: Option<&str>, done: impl FnOnce(bool) + 'static) {
    let (hh, folder) = (h.0 as isize, folder.map(str::to_string));
    crate::sys::work::run_on(&LANE, move || selected_paths(HWND(hh as _), folder.as_deref()), move |paths: Vec<String>| {
        if paths.is_empty() { return done(false); }
        let ok = crate::ui::edit::set_clipboard(&paths.join("\r\n"));
        if !ok { crate::log("explorer copy path: the clipboard is busy"); }
        done(ok)
    });
}

fn selected_paths(h: HWND, folder: Option<&str>) -> Vec<String> {
    let mut paths = Vec::new();
    if let Some((item, _view)) = active_tab(h) {
        if let Some(items) = item.obj("Document").and_then(|d| d.call_obj("SelectedItems", &[])) {
            let n = items.get("Count").map(|v| disp::as_i32(&v)).unwrap_or(0);
            for i in 0..n {
                let p = items.call_obj("Item", &[VARIANT::from(i)]).map(|x| x.str("Path")).unwrap_or_default();
                if !p.is_empty() && !p.starts_with("::") { paths.push(p); }
            }
        }
    }
    if paths.is_empty() { if let Some(f) = folder.filter(|f| !f.is_empty()) { paths.push(f.to_string()); } }
    paths
}

/// Open Windows Terminal in the folder, or PowerShell if Terminal isn't installed.
pub fn terminal_here(folder: &str) {
    let folder = folder.to_string();
    super::launch::in_background(move || terminal_now(&folder));
}

fn terminal_now(folder: &str) {
    let local = std::env::var("LOCALAPPDATA").unwrap_or_default();
    let wt = format!("{local}\\Microsoft\\WindowsApps\\wt.exe");
    if std::path::Path::new(&wt).exists() {
        // Terminal reads ";" as "next command": a folder with one in its name needs it escaped.
        let r = std::process::Command::new(&wt).current_dir(folder).arg("-d").arg(folder.replace(';', "\\;")).spawn();
        if let Err(e) = r { crate::log(&format!("explorer terminal here: {e}")); }
    } else if let Err(e) = super::launch::shell_execute(None, "powershell.exe", "", folder) {
        crate::log(&format!("explorer terminal here: error {e}"));
    }
}

/// Whether Explorer shows hidden files.
pub fn hidden_shown() -> bool {
    let mut v = 0u32;
    let mut len = 4u32;
    // SAFETY: asks for a REG_DWORD only, into the u32 `v`, with `len` saying it holds 4 bytes.
    let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, &HSTRING::from(ADVANCED_KEY), &HSTRING::from("Hidden"), RRF_RT_REG_DWORD, None, Some(&mut v as *mut u32 as _), Some(&mut len)) };
    r.is_ok() && v == 1
}

/// "Show hidden" or "Hide hidden", for the button.
pub fn hidden_label() -> &'static str { if hidden_shown() { "Hide hidden" } else { "Show hidden" } }

/// Show hidden files if they're hidden, hide them if they show, and refresh open Explorer windows.
pub fn toggle_hidden() {
    let v: u32 = if hidden_shown() { 2 } else { 1 };
    // SAFETY: writes 4 bytes from the u32 `v`, as REG_DWORD; the key and value names outlive the call.
    let r = unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(ADVANCED_KEY), &HSTRING::from("Hidden"), REG_DWORD.0, Some(&v as *const u32 as _), 4) };
    if r.is_err() { crate::log(&format!("explorer hidden files: {r:?}")); return; }
    // SAFETY: SHCNE_ASSOCCHANGED takes no items, so both item pointers are null.
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None); }
    // Explorer reads the setting again when a folder view refreshes (F5): refresh every view in every window.
    unsafe extern "system" fn child(h: HWND, lp: LPARAM) -> BOOL {
        // SAFETY: an EnumChildWindows callback started by `top`: lParam is the &mut Vec `views` below, alive for
        // the whole enumeration.
        if class_of(h) == "SHELLDLL_DefView" { unsafe { (*(lp.0 as *mut Vec<HWND>)).push(h); } }
        TRUE
    }
    unsafe extern "system" fn top(h: HWND, lp: LPARAM) -> BOOL {
        // SAFETY: passes on the same lParam (the `views` Vec) to `child`, which reads it as that Vec.
        if is_explorer(h) { let _ = unsafe { EnumChildWindows(h, Some(child), lp) }; }
        TRUE
    }
    let mut views: Vec<HWND> = Vec::new();
    // SAFETY: `top` and `child` read lParam as exactly this Vec, which outlives the (synchronous) enumeration.
    unsafe {
        let _ = EnumWindows(Some(top), LPARAM(&mut views as *mut _ as isize));
        for v in views { let _ = PostMessageW(v, WM_COMMAND, WPARAM(CMD_REFRESH), LPARAM(0)); }
    }
}
