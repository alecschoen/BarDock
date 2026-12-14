//! Files and folders for the dock (the dock's part of Launcher.cs, and FileDrag.cs): what a pin starts, which
//! windows are a pin's, the stacks' folders and their newest files, the Recycle Bin, and the small file actions of a
//! stack's menus. Starting things goes through `search::launch` (search's Launcher).

use std::cell::RefCell;
use std::collections::HashMap;
use std::os::windows::fs::MetadataExt;
use std::time::SystemTime;

use windows::core::{Interface, HSTRING, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Ole::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::hub::AppWindow;
use crate::settings::PinnedApp;
use crate::win::{CoCreateInstance, CoInitializeEx, SHQueryRecycleBinW, ShellExecuteW};
use windows::core::h;

/// Open a file, folder, app or link the way BarDock's Launcher does.
pub fn launch(path: &str, args: Option<&str>) { crate::search::launch(path, args, false); }

/// File Explorer with the file selected.
pub fn show_in_explorer(path: &str) { crate::search::show_in_explorer(path) }

thread_local! {
    /// Each path's target, and when it was looked up.
    static TARGETS: RefCell<HashMap<String, (Option<String>, std::time::Instant)>> = RefCell::new(HashMap::new());
}

/// The exe a pinned item starts: the path itself, or the target of a .lnk shortcut. A shortcut that leads nowhere
/// is asked again after half a minute (its app may have been installed meanwhile, or a drive come back).
pub fn target(path: &str) -> Option<String> {
    let known = TARGETS.with(|t| t.borrow().get(path).cloned());
    if let Some((t, at)) = known {
        if t.is_some() || at.elapsed().as_secs() < 30 { return t; }
    }
    let l = path.to_lowercase();
    let t = if l.ends_with(".exe") { Some(path.to_string()) }
        else if l.ends_with(".lnk") && std::path::Path::new(path).exists() { lnk_target(path) }
        else { None };
    TARGETS.with(|m| m.borrow_mut().insert(path.to_string(), (t.clone(), std::time::Instant::now())));
    t
}

fn lnk_target(path: &str) -> Option<String> {
    // SAFETY: the link object is ours and alive throughout (without COM on this thread CoCreateInstance just fails).
    // GetPath writes at most buf's length, null-terminated, and takes a null find-data pointer.
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        link.cast::<IPersistFile>().ok()?.Load(&HSTRING::from(path), STGM_READ).ok()?;
        let mut buf = [0u16; 1024];
        link.GetPath(&mut buf, std::ptr::null_mut(), 0).ok()?;
        let n = buf.iter().position(|&c| c == 0).unwrap_or(0);
        (n > 0).then(|| String::from_utf16_lossy(&buf[..n]))
    }
}

fn file_name(p: &str) -> &str { p.rsplit(['\\', '/']).next().unwrap_or(p) }

/// Whether an open window belongs to a pinned app: by its "match" exe names, else by what the pin starts.
pub fn matches(p: &PinnedApp, w: &AppWindow) -> bool {
    if w.exe.is_empty() { return false; }
    let file = file_name(&w.exe);
    if let Some(m) = p.matches.as_deref().filter(|m| !m.is_empty()) {
        return m.split(';').any(|m| file.eq_ignore_ascii_case(m.trim()));
    }
    let Some(t) = target(&p.path) else { return false };
    t.eq_ignore_ascii_case(&w.exe) || file.eq_ignore_ascii_case(file_name(&t))
}

pub fn same_path(a: &str, b: &str) -> bool { a.trim_end_matches('\\').eq_ignore_ascii_case(b.trim_end_matches('\\')) }

/// A known folder's path, remembered for ten seconds: the dock asks on every change of windows (moving one sends
/// many), and the folders move rarely.
fn known(id: &windows::core::GUID) -> Option<String> {
    use std::time::{Duration, Instant};
    thread_local! { static SEEN: std::cell::RefCell<Vec<(u128, Instant, Option<String>)>> = const { std::cell::RefCell::new(Vec::new()) }; }
    let key = id.to_u128();
    if let Some(p) = SEEN.with(|s| s.borrow().iter().find(|(k, at, _)| *k == key && at.elapsed() < Duration::from_secs(10)).map(|(_, _, p)| p.clone())) {
        return p;
    }
    let p = read_known(id);
    SEEN.with(|s| { let mut s = s.borrow_mut(); s.retain(|(k, _, _)| *k != key); s.push((key, Instant::now(), p.clone())); });
    p
}

fn read_known(id: &windows::core::GUID) -> Option<String> {
    // SAFETY: SHGetKnownFolderPath hands back a null-terminated string we own; it's read once, then freed once
    // with CoTaskMemFree as its docs say, and not used after.
    unsafe {
        let p = SHGetKnownFolderPath(id, KNOWN_FOLDER_FLAG(0), None).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as _));
        s.filter(|s| !s.is_empty())
    }
}

/// The Downloads folder.
pub fn downloads() -> String {
    known(&FOLDERID_Downloads).unwrap_or_else(|| format!("{}\\Downloads", std::env::var("USERPROFILE").unwrap_or_default()))
}

/// The symbol a folder's icon has printed on it: Downloads, Documents, Desktop, Pictures, Music or Videos.
pub fn glyph_for(folder: &str) -> Option<&'static str> {
    let is = |id: &windows::core::GUID| known(id).map(|k| same_path(folder, &k)).unwrap_or(false);
    if same_path(folder, &downloads()) { return Some(super::folder::DOWNLOAD); }
    if is(&FOLDERID_Documents) { return Some(super::folder::DOCUMENT); }
    if is(&FOLDERID_Desktop) { return Some(super::folder::DESKTOP); }
    if is(&FOLDERID_Pictures) { return Some(super::folder::PICTURE); }
    if is(&FOLDERID_Music) { return Some(super::folder::MUSIC); }
    if is(&FOLDERID_Videos) { return Some(super::folder::VIDEO); }
    None
}

/// A folder's name for the dock: "Documents", or the drive ("C:") for a drive's root.
pub fn folder_name(folder: &str) -> String {
    let t = folder.trim_end_matches(['\\', '/']);
    let n = file_name(t);
    if n.is_empty() { t.to_string() } else { n.to_string() }
}

// ── the Recycle Bin ──

/// How many items are in the Recycle Bin (all drives) and their total size in bytes; -1 items if it can't tell.
pub fn recycle_bin_info() -> (i64, i64) {
    let mut info = SHQUERYRBINFO { cbSize: std::mem::size_of::<SHQUERYRBINFO>() as u32, ..Default::default() };
    if SHQueryRecycleBinW(None, &mut info).is_ok() { (info.i64NumItems, info.i64Size) } else { (-1, 0) }
}

/// Empty the Recycle Bin. Windows asks for confirmation itself.
pub fn empty_recycle_bin() {
    // SAFETY: no window and a null root (all drives) are both allowed; nothing else is passed.
    unsafe { let _ = SHEmptyRecycleBinW(None, PCWSTR::null(), 0); }
}

pub fn format_size(bytes: i64) -> String {
    let units = ["bytes", "KB", "MB", "GB", "TB"];
    let (mut v, mut u) = (bytes as f64, 0);
    while v >= 1024.0 && u < units.len() - 1 { v /= 1024.0; u += 1; }
    if u == 0 { format!("{bytes} bytes") }
    else if v >= 100.0 { format!("{:.0} {}", v, units[u]) }
    else {
        // "0.#": one decimal, dropped when it's zero.
        let s = format!("{:.1}", v);
        format!("{} {}", s.strip_suffix(".0").unwrap_or(&s), units[u])
    }
}

// ── a folder's files ──

#[derive(Clone, Debug)]
pub struct Entry {
    pub path: String,
    pub name: String,
    pub is_dir: bool,
    pub modified: SystemTime,
    pub size: u64,
}

impl Entry {
    fn ext(&self) -> String {
        if self.is_dir { return String::new(); }
        match self.name.rfind('.') { Some(i) => self.name[i..].to_lowercase(), None => String::new() }
    }
}

const HIDDEN: u32 = 0x2;
const SYSTEM: u32 = 0x4;

fn entries(folder: &str, skip_system: bool) -> Vec<Entry> {
    let Ok(rd) = std::fs::read_dir(folder) else { return Vec::new() };
    rd.filter_map(|e| e.ok()).filter_map(|e| {
        let m = e.metadata().ok()?;
        let a = m.file_attributes();
        if a & HIDDEN != 0 || (skip_system && a & SYSTEM != 0) { return None; }
        // A name can hold a line break or other control character: shown as a space, so it stays on its line.
        let name: String = e.file_name().to_string_lossy().chars().map(|c| if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}') { ' ' } else { c }).collect();
        if name.eq_ignore_ascii_case("desktop.ini") { return None; }
        Some(Entry { path: e.path().to_string_lossy().to_string(), name, is_dir: m.is_dir(), modified: m.modified().unwrap_or(SystemTime::UNIX_EPOCH), size: m.len() })
    }).collect()
}

fn by_name(a: &Entry, b: &Entry) -> std::cmp::Ordering { a.name.to_lowercase().cmp(&b.name.to_lowercase()) }

/// The newest files in a folder (not hidden or system ones, nor downloads still going), newest first, then sorted.
pub fn recent_files(folder: &str, count: usize, sort: &str) -> Vec<Entry> {
    let mut v: Vec<Entry> = entries(folder, true).into_iter().filter(|e| {
        let l = e.name.to_lowercase();
        !(l.ends_with(".crdownload") || l.ends_with(".part") || l.ends_with(".tmp"))
    }).collect();
    v.sort_by(|a, b| b.modified.cmp(&a.modified));
    v.truncate(count);
    match sort {
        "name" => v.sort_by(by_name),
        "kind" => v.sort_by(|a, b| a.ext().cmp(&b.ext()).then_with(|| by_name(a, b))),
        _ => {}
    }
    v
}

/// Everything in a folder for a Grid or List view, folders first, at most `max`; and how many there are.
pub fn folder_items(folder: &str, sort: &str, max: usize) -> (Vec<Entry>, usize) {
    let mut all = entries(folder, true);
    let total = all.len();
    match sort {
        "name" => all.sort_by(by_name),
        "kind" => all.sort_by(|a, b| a.ext().cmp(&b.ext()).then_with(|| by_name(a, b))),
        _ => all.sort_by(|a, b| b.modified.cmp(&a.modified)),
    }
    all.sort_by_key(|e| if e.is_dir { 0 } else { 1 }); // stable: keeps the sort within each group
    all.truncate(max);
    (all, total)
}

/// How many visible things a folder holds.
pub fn count_items(folder: &str) -> usize {
    std::fs::read_dir(folder).map(|rd| rd.filter_map(|e| e.ok()).filter(|e| e.metadata().map(|m| m.file_attributes() & HIDDEN == 0).unwrap_or(false)).count()).unwrap_or(0)
}

/// A file time's year, in local time.
pub fn year(t: SystemTime) -> u16 {
    use windows::Win32::System::Time::*;
    let d = t.duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default();
    let ft = (d.as_secs() + 11_644_473_600) * 10_000_000;
    let ft = FILETIME { dwLowDateTime: ft as u32, dwHighDateTime: (ft >> 32) as u32 };
    let (mut utc, mut local) = (Default::default(), windows::Win32::Foundation::SYSTEMTIME::default());
    // SAFETY: all three are locals passed by reference, alive for the calls; no time zone means the current one.
    unsafe { if FileTimeToSystemTime(&ft, &mut utc).is_err() || SystemTimeToTzSpecificLocalTime(None, &utc, &mut local).is_err() { return 0; } }
    local.wYear
}

/// A file time as "d MMM, HH:mm" in local time.
pub fn short_date(t: SystemTime) -> String {
    use windows::Win32::System::Time::*;
    let d = t.duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default();
    let ft = (d.as_secs() + 11_644_473_600) * 10_000_000 + d.subsec_nanos() as u64 / 100;
    let ft = FILETIME { dwLowDateTime: ft as u32, dwHighDateTime: (ft >> 32) as u32 };
    let (mut utc, mut local) = (Default::default(), windows::Win32::Foundation::SYSTEMTIME::default());
    // SAFETY: all three are locals passed by reference, alive for the calls; no time zone means the current one.
    unsafe {
        if FileTimeToSystemTime(&ft, &mut utc).is_err() || SystemTimeToTzSpecificLocalTime(None, &utc, &mut local).is_err() { return String::new(); }
    }
    const M: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    format!("{} {}, {:02}:{:02}", local.wDay, M[(local.wMonth as usize).clamp(1, 12) - 1], local.wHour, local.wMinute)
}

// ── moving, recycling, the clipboard ──

fn double_null(paths: &[String]) -> Vec<u16> {
    let mut v = Vec::new();
    for p in paths { v.extend(p.encode_utf16()); v.push(0); }
    v.push(0);
    v
}

fn file_op(func: u32, from: &[String], to: Option<&str>, flags: u32) {
    let f = double_null(from);
    let t = to.map(|t| double_null(&[t.to_string()]));
    let mut op = SHFILEOPSTRUCTW {
        wFunc: func, pFrom: PCWSTR(f.as_ptr()), pTo: t.as_ref().map(|t| PCWSTR(t.as_ptr())).unwrap_or(PCWSTR::null()),
        fFlags: flags as u16, ..Default::default()
    };
    // SAFETY: pFrom/pTo point into `f` and `t`, double-null-terminated lists that outlive this blocking call.
    unsafe { let _ = SHFileOperationW(&mut op); }
}

/// Put files into a folder the way Explorer does when you drop them: moved on the same drive, copied to another
/// one. Windows shows its own progress and "replace or skip" questions. Runs on its own thread.
pub fn move_into(paths: Vec<String>, folder: String) {
    std::thread::spawn(move || {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let root = |p: &str| p.get(..2).unwrap_or("").to_lowercase();
        let dir = folder.trim_end_matches('\\').to_string();
        for p in &paths {
            let full = p.trim_end_matches('\\').to_string();
            let parent = full.rfind('\\').map(|i| &full[..i]).unwrap_or("");
            if parent.eq_ignore_ascii_case(&dir) { continue; } // already there
            if (dir.clone() + "\\").to_lowercase().starts_with(&(full.to_lowercase() + "\\")) { continue; } // into itself
            let func = if root(&full) == root(&dir) { FO_MOVE } else { FO_COPY };
            file_op(func, &[full], Some(&dir), 0);
        }
    });
}

/// Move files to the Recycle Bin (they can be put back from there), then `done` on the UI thread. On a thread of its
/// own: a big folder takes a while, and the UI thread holds the mouse and keyboard hooks, which Windows drops when
/// they keep it waiting.
pub fn recycle(paths: Vec<String>, done: impl FnOnce() + 'static) {
    static FILES: crate::sys::work::Lane = crate::sys::work::Lane::new("BarDock files", true);
    crate::sys::work::run_on(&FILES, move || {
        let paths: Vec<String> = paths.into_iter().filter(|p| std::path::Path::new(p.as_str()).exists()).collect();
        if !paths.is_empty() { file_op(FO_DELETE, &paths, None, (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT).0); }
    }, move |_| done());
}

/// Windows' "How do you want to open this file?" window.
pub fn open_with(path: &str) {
    let args = HSTRING::from(format!("shell32.dll,OpenAs_RunDLL {path}"));
    crate::sys::work::on_shell_thread(move || { ShellExecuteW(None, Some(h!("open")), h!("rundll32.exe"), Some(&args), None, SW_SHOWNORMAL); });
}

/// Copy a file, to paste in a folder or an app.
pub fn copy(path: &str) {
    let mut bytes = vec![0u8; std::mem::size_of::<DROPFILES>()];
    let df = DROPFILES { pFiles: bytes.len() as u32, fWide: TRUE, ..Default::default() };
    // SAFETY: `bytes` is exactly size_of::<DROPFILES>() long, and DROPFILES is plain repr(C) data (no padding),
    // so this copies the whole struct and nothing past either end.
    unsafe { std::ptr::copy_nonoverlapping(&df as *const _ as *const u8, bytes.as_mut_ptr(), bytes.len()); }
    for u in double_null(&[path.to_string()]) { bytes.extend_from_slice(&u.to_le_bytes()); }
    crate::ui::edit::set_clipboard_data(CF_HDROP.0 as u32, &bytes);
}

/// Copy a file's path, in quotes.
pub fn copy_path(path: &str) {
    let mut bytes = Vec::new();
    for u in format!("\"{path}\"").encode_utf16().chain(Some(0)) { bytes.extend_from_slice(&u.to_le_bytes()); }
    crate::ui::edit::set_clipboard_data(CF_UNICODETEXT.0 as u32, &bytes);
}

/// Drag a file or folder until it's dropped (this returns then), with Windows' own file data, so a drop does
/// exactly what it would from File Explorer. True if it was dropped somewhere that took it.
pub fn drag(hwnd: HWND, path: &str) -> bool {
    // SAFETY: `item` and `data` are ours and outlive the drag, which blocks until the drop. SHDoDragDrop takes a null drop source (it makes its own) and writes one u32 to `effect`.
    unsafe {
        let Ok(item) = SHCreateItemFromParsingName::<_, _, IShellItem>(&HSTRING::from(path), None) else { return false };
        let Ok(data) = item.BindToHandler::<_, IDataObject>(None, &BHID_DataObject) else { return false };
        let mut effect = 0u32;
        let hr = crate::shell::modal(|| raw::SHDoDragDrop(hwnd, data.as_raw(), std::ptr::null_mut(), (DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK).0, &mut effect));
        // A drop counts even when it reports no effect: File Explorer moves the file itself and says "none".
        hr == windows::core::HRESULT(0x00040100)
    }
}

mod raw {
    #[link(name = "shell32")]
    extern "system" {
        /// Declared here for its HRESULT: DRAGDROP_S_DROP and DRAGDROP_S_CANCEL are both successes.
        pub fn SHDoDragDrop(hwnd: windows::Win32::Foundation::HWND, data: *mut core::ffi::c_void, src: *mut core::ffi::c_void, ok: u32, effect: *mut u32) -> windows::core::HRESULT;
    }
}
