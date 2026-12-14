//! Updater.cs, the checking half: 20 s after start and then once a day it asks GitHub for the newest release;
//! when that's newer it offers it in a small card under the bar, and Settings › General shows it.
//!
//! Installing (Updater.Install) downloads the zip this copy matches, checks it against the release's SHA256SUMS,
//! unpacks BarDock.exe, checks it says it's BarDock, then swaps it in: Windows lets a running exe be renamed, so
//! this one becomes BarDock.old.exe, the new one takes its place, and BarDock restarts. The next start deletes the
//! old file. The C# BarDock updates the same way, so either can update to the other.
//!
//! The network runs WinHTTP on worker threads; answers come back to the UI thread through a message-only window,
//! so nothing waits or polls.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;

use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Networking::WinHttp::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;

use super::app::VERSION;
use crate::win::{GetLocalTime, GetMonitorInfoW, MonitorFromPoint, PostMessageW};

pub const LATEST_RELEASE: &str = "https://api.github.com/repos/alecschoen/BarDock/releases/latest";

/// major, minor, build
pub type Version = (u32, u32, u32);

#[derive(Clone, Debug)]
pub struct Release {
    pub version: Version,
    pub page_url: String,
    pub zip_url: String,
    pub zip_name: String,
    pub sums_url: Option<String>,
}

struct State {
    available: Option<Release>,
    status: String,
    busy: bool,
    card_shown_for: Option<Version>,
    offer: bool,
    hwnd: HWND,
}

thread_local! {
    static ST: RefCell<State> = RefCell::new(State {
        available: None, status: "Not checked yet".into(), busy: false, card_shown_for: None, offer: false, hwnd: HWND::default(),
    });
}

/// The worker's answer: Ok(Some) newer, Ok(None) up to date, Err(why).
static RESULT: Mutex<Option<Result<Option<Release>, String>>> = Mutex::new(None);
const WM_DONE: u32 = WM_APP + 7;

pub fn current() -> Version { VERSION }

/// "0.9", or "0.9.1" when there is a third number.
pub fn show(v: Version) -> String { if v.2 > 0 { format!("{}.{}.{}", v.0, v.1, v.2) } else { format!("{}.{}", v.0, v.1) } }

pub fn status() -> String { ST.with(|s| s.borrow().status.clone()) }
pub fn available() -> Option<Release> { ST.with(|s| s.borrow().available.clone()) }
pub fn busy() -> bool { ST.with(|s| s.borrow().busy) }

/// Available, Status or Busy changed: Settings shows them.
fn changed() { super::window::refresh_general(); }

/// Updater.Start: tidy up after an update, then the first check 20 s from now and every 24 hours after (while the
/// setting is on).
pub fn start() {
    clean_up();
    schedule(20_000);
}

fn schedule(ms: u32) {
    crate::ui::after(ms, || {
        schedule(24 * 60 * 60 * 1000);
        if crate::ui::settings().check_for_updates { check(true); }
    });
}

/// The setting was switched: off forgets the offer, on checks now.
pub fn setting_changed() {
    if !crate::ui::settings().check_for_updates {
        ST.with(|s| { let mut s = s.borrow_mut(); s.available = None; s.status = "Turned off".into(); });
        changed();
    } else {
        check(false);
    }
}

/// Updater.CheckAsync: ask for the newest release (on a worker thread). `offer`: show the card if there's one.
pub fn check(offer: bool) {
    let hwnd = match window() { Some(h) => h, None => return };
    let go = ST.with(|s| {
        let mut s = s.borrow_mut();
        if s.busy { return false; }
        s.busy = true;
        s.offer = offer;
        true
    });
    if !go { return; }
    changed();
    let feed = crate::ui::settings().update_feed.clone().filter(|f| !f.trim().is_empty()).unwrap_or_else(|| LATEST_RELEASE.into());
    let h = hwnd.0 as isize;
    std::thread::spawn(move || {
        let r = fetch(&feed).and_then(|bytes| {
            let v: serde_json::Value = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
            Ok(parse(&v))
        });
        *RESULT.lock().unwrap_or_else(|e| e.into_inner()) = Some(r);
        let _ = PostMessageW(HWND(h as _), WM_DONE, WPARAM(0), LPARAM(0));
    });
}

/// Back on the UI thread with the worker's answer.
fn finish() {
    let Some(r) = RESULT.lock().unwrap_or_else(|e| e.into_inner()).take() else { return };
    let mut card = None;
    ST.with(|s| {
        let mut s = s.borrow_mut();
        s.busy = false;
        match r {
            Ok(None) => { s.available = None; s.status = format!("Up to date (checked {})", now_hhmm()); }
            Ok(Some(rel)) => {
                s.status = format!("BarDock {} is available", show(rel.version));
                crate::log(&format!("update: {} available", show(rel.version)));
                if s.offer && s.card_shown_for != Some(rel.version) { s.card_shown_for = Some(rel.version); card = Some(rel.clone()); }
                s.available = Some(rel);
            }
            Err(e) => {
                crate::log(&format!("update check: {e}"));
                s.status = format!("Couldn't check: {}", e.trim_end_matches('.'));
            }
        }
    });
    changed();
    if let Some(r) = card { show_offer(&r); }
}

/// The release, if it is newer than this copy and has a zip for it: `BarDock-<version>.zip`, the one zip from 0.18 on.
/// 0.17 also has a `-small.zip` (the same files, for the C# build's small copies); either will do.
pub fn parse(r: &serde_json::Value) -> Option<Release> {
    let tag = r.get("tag_name")?.as_str()?.trim_start_matches(['v', 'V']);
    let mut parts = tag.split('.').map(|p| p.parse::<u32>());
    let v = (parts.next()?.ok()?, parts.next()?.ok()?, parts.next().and_then(|p| p.ok()).unwrap_or(0));
    if v <= current() { return None; }
    let page = r.get("html_url").and_then(|h| h.as_str()).unwrap_or("").to_string();
    let (mut zip, mut zip_name, mut sums) = (None, None, None);
    for a in r.get("assets")?.as_array()? {
        let name = a.get("name").and_then(|n| n.as_str()).unwrap_or("");
        let url = a.get("browser_download_url").and_then(|n| n.as_str()).unwrap_or("").to_string();
        let lower = name.to_lowercase();
        if lower.contains("sha256sums") { sums = Some(url); }
        else if lower.ends_with(".zip") && (zip.is_none() || !lower.ends_with("-small.zip")) { zip = Some(url); zip_name = Some(name.to_string()); }
    }
    Some(Release { version: v, page_url: page, zip_url: zip?, zip_name: zip_name?, sums_url: sums })
}

// ───────────────────────── installing ─────────────────────────

/// The update being installed: its card's note (changed as it goes) and the card.
struct Installing { note: Rc<RefCell<String>>, card: crate::ui::menu::MenuHandle, version: Version }

thread_local! { static INSTALLING: RefCell<Option<Installing>> = const { RefCell::new(None) }; }
/// How far the download is, in percent (the worker writes it, then posts WM_PROGRESS).
static PROGRESS: AtomicU32 = AtomicU32::new(0);
/// The worker's answer: the new exe, unpacked and checked, in the temp folder; or why not.
static FETCHED: Mutex<Option<Result<std::path::PathBuf, String>>> = Mutex::new(None);
const WM_PROGRESS: u32 = WM_APP + 8;
const WM_FETCHED: u32 = WM_APP + 9;

/// Updater.Install: download, check and swap in the new version, showing how far it has got in a card.
pub fn install(r: &Release) {
    if busy() { return; }
    let Some(hwnd) = window() else { return };
    let note = Rc::new(RefCell::new("Downloading…".to_string()));
    let card = progress_card(r, note.clone());
    INSTALLING.with(|i| *i.borrow_mut() = Some(Installing { note, card, version: r.version }));
    let dir = std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.to_path_buf()));
    if !dir.as_deref().map(can_write).unwrap_or(false) {
        // Somewhere like Program Files: BarDock can't replace itself there without asking for admin.
        set_note("This folder is read-only: opening the download page");
        if !r.page_url.is_empty() { super::app::shell_open(&r.page_url); }
        return;
    }
    ST.with(|s| s.borrow_mut().busy = true);
    changed();
    PROGRESS.store(0, Ordering::Relaxed);
    let (r, h) = (r.clone(), hwnd.0 as isize);
    std::thread::spawn(move || {
        let mut last = 0;
        let res = download(&r, &mut |done, total| {
            let p = (done * 100).checked_div(total).unwrap_or(0) as u32;
            if p != last {
                last = p;
                PROGRESS.store(p, Ordering::Relaxed);
                let _ = PostMessageW(HWND(h as _), WM_PROGRESS, WPARAM(0), LPARAM(0));
            }
        });
        *FETCHED.lock().unwrap_or_else(|e| e.into_inner()) = Some(res);
        let _ = PostMessageW(HWND(h as _), WM_FETCHED, WPARAM(0), LPARAM(0));
    });
}

/// "Updating to BarDock X" with a note that says how far it has got.
fn progress_card(r: &Release, note: Rc<RefCell<String>>) -> crate::ui::menu::MenuHandle {
    use crate::ui::menu::{draw_logo, At, Menu};
    let mut m = Menu::with_width(300.0);
    m.quiet();
    m.header_pic_live(30.0, 30.0, |c, x, y| draw_logo(c, x, y, 30.0), &format!("Updating to BarDock {}", show(r.version)), note);
    let (x, y) = card_anchor();
    m.open(x, y, At::BelowRight)
}

fn set_note(text: &str) {
    INSTALLING.with(|i| {
        if let Some(i) = i.borrow().as_ref() { *i.note.borrow_mut() = text.to_string(); i.card.relayout(); }
    });
}

fn progress() { set_note(&format!("Downloading… {}%", PROGRESS.load(Ordering::Relaxed))); }

/// The download is in (or failed): swap the exe and restart, as Updater.Install does.
fn fetched() {
    let Some(res) = FETCHED.lock().unwrap_or_else(|e| e.into_inner()).take() else { return };
    let version = INSTALLING.with(|i| i.borrow().as_ref().map(|i| i.version)).unwrap_or_default();
    let swapped = res.and_then(|new_exe| {
        set_note("Restarting…");
        let exe = std::env::current_exe().map_err(|_| "can't find BarDock.exe".to_string())?;
        let dir = exe.parent().ok_or("can't find BarDock's folder")?.to_path_buf();
        let mut old = dir.join("BarDock.old.exe");
        if old.exists() && std::fs::remove_file(&old).is_err() {
            let t = GetLocalTime();
            old = dir.join(format!("BarDock.old-{:04}{:02}{:02}{:02}{:02}{:02}.exe", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond));
        }
        std::fs::rename(&exe, &old).map_err(|e| e.to_string())?;
        if let Err(e) = std::fs::copy(&new_exe, &exe) {
            let _ = std::fs::rename(&old, &exe);
            return Err(e.to_string());
        }
        // The readme next to the exe, if this copy has one (the zip's folder).
        let readme = new_exe.with_file_name("README.md");
        if readme.exists() && dir.join("README.md").exists() { let _ = std::fs::copy(&readme, dir.join("README.md")); }
        Ok(exe)
    });
    match swapped {
        Ok(exe) => {
            crate::log(&format!("update: {} → {}, restarting", show(current()), show(version)));
            super::app::restart_exe(Some(exe.display().to_string()));
        }
        Err(e) => {
            crate::log(&format!("update: {e}"));
            let text = format!("Couldn't update: {}", e.trim_end_matches('.'));
            set_note(&text);
            ST.with(|s| { let mut s = s.borrow_mut(); s.busy = false; s.status = text; });
            changed();
        }
    }
}

/// On the worker: the checksums, the zip (checked against them), and BarDock.exe out of it, into the temp folder.
fn download(r: &Release, progress: &mut dyn FnMut(u64, u64)) -> Result<std::path::PathBuf, String> {
    let tmp = temp_dir();
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
    let sums_url = r.sums_url.as_deref().ok_or("the release has no checksums")?;
    let sums = String::from_utf8_lossy(&get(sums_url, 1 << 20, &mut |_, _| {})?).into_owned();
    let want = sums.lines().find_map(|l| {
        let p: Vec<&str> = l.split_whitespace().collect();
        (p.len() >= 2 && p[p.len() - 1].trim_start_matches('*') == r.zip_name).then(|| p[0].to_lowercase())
    }).ok_or_else(|| format!("no checksum for {}", r.zip_name))?;
    let zip = get(&r.zip_url, 512 << 20, progress)?;
    if sha256_hex(&zip)? != want { return Err("the download doesn't match its checksum".into()); }
    let out = tmp.join("x");
    std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
    for (name, bytes) in unzip(&zip, &["BarDock.exe", "README.md"])? {
        std::fs::write(out.join(name), bytes).map_err(|e| e.to_string())?;
    }
    let exe = out.join("BarDock.exe");
    if !exe.exists() { return Err("the zip has no BarDock.exe".into()); }
    if crate::win::version_string(&exe.display().to_string(), "ProductName").as_deref() != Some("BarDock") {
        return Err("the zip's exe isn't BarDock".into());
    }
    Ok(exe)
}

fn temp_dir() -> std::path::PathBuf { std::env::temp_dir().join("BarDock-update") }

/// After an update: remove the old exe and the download.
fn clean_up() {
    if let Some(dir) = std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.to_path_buf())) {
        for f in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let n = f.file_name().to_string_lossy().to_lowercase();
            if n.starts_with("bardock.old") && n.ends_with(".exe") { let _ = std::fs::remove_file(f.path()); }
        }
    }
    let _ = std::fs::remove_dir_all(temp_dir());
}

fn can_write(dir: &std::path::Path) -> bool {
    let probe = dir.join(".bardock-write-test");
    std::fs::write(&probe, b"").is_ok() && std::fs::remove_file(&probe).is_ok()
}

fn sha256_hex(data: &[u8]) -> Result<String, String> {
    use windows::Win32::Security::Cryptography::*;
    let mut out = [0u8; 32];
    // SAFETY: the hash object is made on Windows' own SHA-256 provider, fed `data` and finished into `out` (32
    // bytes, a SHA-256), then destroyed once; nothing is used after.
    let ok = unsafe {
        let mut h = BCRYPT_HASH_HANDLE::default();
        if BCryptCreateHash(BCRYPT_SHA256_ALG_HANDLE, &mut h, None, None, 0).is_err() { return Err("can't make a checksum".into()); }
        let ok = BCryptHashData(h, data, 0).is_ok() && BCryptFinishHash(h, &mut out, 0).is_ok();
        let _ = BCryptDestroyHash(h);
        ok
    };
    if !ok { return Err("can't make a checksum".into()); }
    Ok(out.iter().map(|b| format!("{b:02x}")).collect())
}

/// The files named `want` (by their name without folders, any case) out of a zip in memory, as ZipFile does.
fn unzip(z: &[u8], want: &[&str]) -> Result<Vec<(String, Vec<u8>)>, String> {
    let bad = || "the zip is damaged".to_string();
    let u16_at = |o: usize| z.get(o..o + 2).map(|b| u16::from_le_bytes([b[0], b[1]]) as usize);
    let u32_at = |o: usize| z.get(o..o + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize);
    // The end-of-directory record is in the last 64 KiB (it ends with a comment of up to 65535 bytes).
    let eocd = (0..=z.len().saturating_sub(22)).rev().take(65_557).find(|&i| u32_at(i) == Some(0x0605_4b50)).ok_or_else(bad)?;
    let count = u16_at(eocd + 10).ok_or_else(bad)?;
    let mut p = u32_at(eocd + 16).ok_or_else(bad)?;
    let mut out = Vec::new();
    for _ in 0..count {
        if u32_at(p) != Some(0x0201_4b50) { return Err(bad()); }
        let field = |o: usize, four: bool| if four { u32_at(p + o) } else { u16_at(p + o) };
        let (method, packed, size) = (field(10, false).ok_or_else(bad)?, field(20, true).ok_or_else(bad)?, field(24, true).ok_or_else(bad)?);
        let (nlen, elen, clen, local) = (field(28, false).ok_or_else(bad)?, field(30, false).ok_or_else(bad)?, field(32, false).ok_or_else(bad)?, field(42, true).ok_or_else(bad)?);
        let name = String::from_utf8_lossy(z.get(p + 46..p + 46 + nlen).ok_or_else(bad)?).into_owned();
        p += 46 + nlen + elen + clen;
        let file = name.rsplit(['/', '\\']).next().unwrap_or("");
        let Some(w) = want.iter().find(|w| w.eq_ignore_ascii_case(file)) else { continue };
        if u32_at(local) != Some(0x0403_4b50) { return Err(bad()); }
        let start = local + 30 + u16_at(local + 26).ok_or_else(bad)? + u16_at(local + 28).ok_or_else(bad)?;
        let data = z.get(start..start + packed).ok_or_else(bad)?;
        let bytes = match method {
            0 => data.to_vec(),
            8 => miniz_oxide::inflate::decompress_to_vec_with_limit(data, size).map_err(|_| bad())?,
            _ => return Err("the zip is packed in a way BarDock can't open".into()),
        };
        if bytes.len() != size { return Err(bad()); }
        out.push((w.to_string(), bytes));
    }
    Ok(out)
}

/// "BarDock X is available": Update and restart, What's new, Later. Quiet: it doesn't take the keyboard.
pub fn show_offer(r: &Release) {
    use crate::ui::menu::{draw_logo, icons, At, Menu};
    let mut m = Menu::with_width(300.0);
    m.quiet();
    m.header_pic(30.0, 30.0, |c, x, y| draw_logo(c, x, y, 30.0), &format!("BarDock {} is available", show(r.version)), &format!("You have {}", show(current())));
    m.separator();
    let rel = r.clone();
    m.item("Update and restart", Some(icons::UPDATE), move || install(&rel));
    if !r.page_url.is_empty() {
        let url = r.page_url.clone();
        m.item("What's new", Some(icons::OPEN), move || super::app::shell_open(&url));
    }
    m.item("Later", None, || {});
    let (x, y) = card_anchor();
    m.open(x, y, At::BelowRight);
}

/// Where cards from the bar's right end open: under the bar, at the main screen's right (App.CardAnchor).
fn card_anchor() -> (i32, i32) {
    use windows::Win32::Graphics::Gdi::{MONITORINFO, MONITOR_DEFAULTTOPRIMARY};
    let mon = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
    let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    let _ = GetMonitorInfoW(mon, &mut mi);
    let r = mi.rcMonitor;
    let k = crate::ui::scale_at(r.left + 1, r.top + 1);
    (r.right - (8.0 * k).round() as i32, r.top + (40.0 * k).round() as i32)
}

fn now_hhmm() -> String {
    let t = GetLocalTime();
    format!("{:02}:{:02}", t.wHour, t.wMinute)
}

// ───────────────────────── the worker ─────────────────────────

/// GET a web address (or, for testing, read a local file: a path or a file:// address).
fn fetch(url: &str) -> Result<Vec<u8>, String> { get(url, 4 << 20, &mut |_, _| {}) }

/// GET up to `limit` bytes, telling `progress` (done, total) as they come; a local file comes in one go.
fn get(url: &str, limit: usize, progress: &mut dyn FnMut(u64, u64)) -> Result<Vec<u8>, String> {
    let local = url.strip_prefix("file:///").map(|p| p.replace('/', "\\")).or_else(|| (!url.contains("://")).then(|| url.to_string()));
    if let Some(p) = local {
        let b = std::fs::read(p).map_err(|e| e.to_string())?;
        progress(b.len() as u64, b.len() as u64);
        return Ok(b);
    }
    let (secure, rest) = if let Some(r) = url.strip_prefix("https://") { (true, r) } else if let Some(r) = url.strip_prefix("http://") { (false, r) } else { return Err("not a web address".into()) };
    let (hostport, path) = match rest.find('/') { Some(i) => (&rest[..i], &rest[i..]), None => (rest, "/") };
    let (host, port) = match hostport.rsplit_once(':') {
        Some((h, p)) if p.parse::<u16>().is_ok() => (h, p.parse().unwrap()),
        _ => (hostport, if secure { 443 } else { 80 }),
    };
    // SAFETY: every handle is checked for null before use and closed once, innermost first; the strings passed are HSTRINGs or w!() literals that outlive each call (WinHTTP copies them), the header goes as a slice with its length, `code`, `total` and `len` are local DWORDs (and the size of one), and ReadData is given `buf`'s real length.
    unsafe {
        let agent = HSTRING::from(format!("BarDock/{}", show(current())));
        let session = WinHttpOpen(&agent, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0);
        if session.is_null() { return Err("no connection to GitHub".into()); }
        let _ = WinHttpSetTimeouts(session, 30_000, 30_000, 30_000, 30_000);
        let conn = WinHttpConnect(session, &HSTRING::from(host), port, 0);
        let mut out = Vec::new();
        let mut err = None;
        if conn.is_null() { err = Some("no connection to GitHub".to_string()); } else {
            let req = WinHttpOpenRequest(conn, w!("GET"), &HSTRING::from(path), PCWSTR::null(), PCWSTR::null(), std::ptr::null(),
                if secure { WINHTTP_FLAG_SECURE } else { WINHTTP_OPEN_REQUEST_FLAGS(0) });
            if req.is_null() { err = Some("no connection to GitHub".into()); } else {
                let hdr: Vec<u16> = "Accept: application/vnd.github+json".encode_utf16().collect();
                let _ = WinHttpAddRequestHeaders(req, &hdr, WINHTTP_ADDREQ_FLAG_ADD);
                if WinHttpSendRequest(req, None, None, 0, 0, 0).is_err() || WinHttpReceiveResponse(req, std::ptr::null_mut()).is_err() {
                    err = Some("no connection to GitHub".into());
                } else {
                    let mut code = 0u32;
                    let mut len = 4u32;
                    let _ = WinHttpQueryHeaders(req, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, PCWSTR::null(), Some(&mut code as *mut u32 as _), &mut len, std::ptr::null_mut());
                    if code != 200 { err = Some(format!("Response status code does not indicate success: {code}")); } else {
                        let mut total = 0u32;
                        let mut len = 4u32;
                        let _ = WinHttpQueryHeaders(req, WINHTTP_QUERY_CONTENT_LENGTH | WINHTTP_QUERY_FLAG_NUMBER, PCWSTR::null(), Some(&mut total as *mut u32 as _), &mut len, std::ptr::null_mut());
                        let mut buf = vec![0u8; 65536];
                        loop {
                            let mut n = 0u32;
                            if WinHttpReadData(req, buf.as_mut_ptr() as _, buf.len() as u32, &mut n).is_err() { err = Some("no connection to GitHub".into()); break; }
                            if n == 0 { break; }
                            out.extend_from_slice(&buf[..n as usize]);
                            progress(out.len() as u64, total as u64);
                            if out.len() > limit { err = Some("the answer was too long".into()); break; }
                        }
                    }
                }
                let _ = WinHttpCloseHandle(req);
            }
            let _ = WinHttpCloseHandle(conn);
        }
        let _ = WinHttpCloseHandle(session);
        match err { Some(e) => Err(e), None => Ok(out) }
    }
}

// ───────────────────────── the message-only window ─────────────────────────

fn window() -> Option<HWND> {
    let h = ST.with(|s| s.borrow().hwnd);
    if !h.0.is_null() { return Some(h); }
    // SAFETY: the class names our own `proc_`, which matches WNDPROC, and the window is a message-only one of this thread, kept in ST.
    unsafe {
        let inst = GetModuleHandleW(None).ok()?;
        let wc = WNDCLASSW { lpfnWndProc: Some(proc_), hInstance: inst.into(), lpszClassName: w!("BarDockRsUpdater"), ..Default::default() };
        RegisterClassW(&wc);
        let h = CreateWindowExW(WINDOW_EX_STYLE(0), w!("BarDockRsUpdater"), w!(""), WINDOW_STYLE(0), 0, 0, 0, 0, HWND_MESSAGE, None, inst, None).ok()?;
        ST.with(|s| s.borrow_mut().hwnd = h);
        Some(h)
    }
}

unsafe extern "system" fn proc_(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_DONE { crate::ui::later(finish); return LRESULT(0); }
    if msg == WM_PROGRESS { crate::ui::later(progress); return LRESULT(0); }
    if msg == WM_FETCHED { crate::ui::later(fetched); return LRESULT(0); }
    // SAFETY: the arguments are the ones Windows just handed this window procedure, passed on unchanged.
    unsafe { DefWindowProcW(h, msg, wp, lp) }
}
