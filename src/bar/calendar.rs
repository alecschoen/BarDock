//! Events from the calendar links in settings (Google's secret iCal address, Outlook's published ICS link…):
//! CalendarFeed.cs's port. Windows' own calendar can't be read by an app like BarDock, so links are the way in.
//! Downloads every link when started and every 20 minutes, reads them on a worker thread (they can be several MB)
//! and keeps the events from a week ago to six weeks ahead, by day.
//!
//! The links are stored encrypted with Windows' data protection for this user (`calendar_feeds_protected`),
//! because a calendar's secret address lets anyone read it: `load_urls`, `protect_urls` and friends (CalendarFeeds).
//!
//! The ICS reading (Ical.Net in the C#) is the `ics` module below: components, values, time zones (IANA and Windows
//! names through Windows' ICU; unknown ones count as this PC's own), RRULE (every FREQ and BY* part, COUNT, UNTIL,
//! WKST, BYSETPOS), RDATE, EXDATE, changed times of a series (RECURRENCE-ID, highest SEQUENCE wins), cancelled ones.
//!
//! Times handed out are this PC's local wall time in seconds since 1970-01-01 00:00 (`CalEvent::start`), and days
//! are day numbers since 1970-01-01 (`day`, `civil`).
#![allow(dead_code)] // the API is for the bar, Settings and the island; not all of it is called yet

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use windows::core::{w, PCSTR};
use windows::Win32::Foundation::SYSTEMTIME;
use windows::Win32::Globalization::*;
use windows::Win32::Security::Cryptography::*;
use windows::Win32::System::Time::*;

use super::{http, rt};
use crate::win::GetLocalTime;

pub use ics::{civil, day, weekday};

/// One event (or one time of a repeating event), in this PC's local time (seconds since 1970, wall clock).
/// `end` is exclusive; for all-day events, midnight after the last day. `feed_index`: which link it came from
/// (picks its colour).
#[derive(Clone, Debug, PartialEq)]
pub struct CalEvent { pub title: String, pub start: i64, pub end: i64, pub all_day: bool, pub feed_index: usize }

pub const DAYS_BACK: i64 = 7;
pub const DAYS_AHEAD: i64 = 42;
const EVERY_MS: u32 = 20 * 60 * 1000;

// ───────────────────────── the links (CalendarFeeds) ─────────────────────────

// Ties the encrypted links to BarDock, so other apps' DPAPI data can't be swapped in.
const ENTROPY: &[u8] = b"BarDock calendar feeds";

/// The saved links, decrypted. Ones that can't be read (another user's, a damaged file) are left out.
pub fn load_urls(s: &crate::settings::Settings) -> Vec<String> {
    let mut list = Vec::new();
    for p in &s.calendar_feeds_protected {
        let r = base64_decode(p).ok_or_else(|| "FormatException".to_string()).and_then(|raw| dpapi(&raw, false));
        match r {
            Ok(mut plain) => {
                list.push(String::from_utf8_lossy(&plain).into_owned());
                plain.iter_mut().for_each(|b| *b = 0);
            }
            Err(e) => crate::log(&format!("calendar links: one couldn't be read ({e})")),
        }
    }
    list
}

/// The links encrypted, as `calendar_feeds_protected` stores them (CalendarFeeds.Save without the saving: set the
/// field and save the settings).
pub fn protect_urls(urls: &[String]) -> Vec<String> {
    let mut list = Vec::new();
    for u in urls {
        match dpapi(u.as_bytes(), true) {
            Ok(enc) => list.push(base64_encode(&enc)),
            Err(e) => crate::log(&format!("calendar links: couldn't encrypt one ({e})")),
        }
    }
    list
}

/// webcal:// is the same feed over https.
pub fn normalize(url: &str) -> String {
    let url = url.trim();
    let low = url.to_ascii_lowercase();
    if low.starts_with("webcals://") { return format!("https://{}", &url[10..]); }
    if low.starts_with("webcal://") { return format!("https://{}", &url[9..]); }
    url.to_string()
}

/// The host of an absolute http(s) address, if it is one.
fn host_of(url: &str) -> Option<String> {
    let low = url.to_ascii_lowercase();
    let rest = if low.starts_with("https://") { &url[8..] } else if low.starts_with("http://") { &url[7..] } else { return None };
    let auth = rest.split(['/', '?', '#']).next().unwrap_or("");
    let hostport = auth.rsplit('@').next().unwrap_or("");
    let host = if hostport.starts_with('[') { hostport.split(']').next().map(|h| format!("{h}]")).unwrap_or_default() }
        else { hostport.split(':').next().unwrap_or("").to_string() };
    if host.is_empty() || host.contains(char::is_whitespace) { return None; }
    Some(host.to_ascii_lowercase())
}

/// A link someone may paste: an absolute http(s) or webcal address.
pub fn is_valid(url: &str) -> bool { host_of(&normalize(url)).is_some() }

/// "calendar.google.com/…ab12": enough to tell links apart without showing the secret part.
pub fn mask(url: &str) -> String {
    let Some(host) = host_of(&normalize(url)) else { return "…".into() };
    let mut tail: Vec<char> = url.trim_end_matches('/').chars().collect();
    if let Some(dot) = tail.iter().rposition(|&c| c == '.') {
        if dot as isize > tail.len() as isize - 6 && dot > 0 { tail.truncate(dot); } // drop ".ics"
    }
    let t: String = if tail.len() >= 4 { tail[tail.len() - 4..].iter().collect() } else { String::new() };
    format!("{host}/…{t}")
}

fn dpapi(input: &[u8], protect: bool) -> Result<Vec<u8>, String> {
    // SAFETY: the in-blobs point at `input` and the static ENTROPY, which outlive the call and are only read; on success
    // `out` holds a LocalAlloc'd buffer of cbData bytes that's read, wiped, then freed once here.
    unsafe {
        let inb = CRYPT_INTEGER_BLOB { cbData: input.len() as u32, pbData: input.as_ptr() as *mut u8 };
        let ent = CRYPT_INTEGER_BLOB { cbData: ENTROPY.len() as u32, pbData: ENTROPY.as_ptr() as *mut u8 };
        let mut out = CRYPT_INTEGER_BLOB::default();
        let r = if protect {
            CryptProtectData(&inb, w!("BarDock"), Some(&ent), None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out)
        } else {
            CryptUnprotectData(&inb, None, Some(&ent), None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out)
        };
        r.map_err(|e| format!("DPAPI error {}", e.code().0 & 0xFFFF))?;
        let v = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        if !protect { std::ptr::write_bytes(out.pbData, 0, out.cbData as usize); }
        let _ = windows::Win32::Foundation::LocalFree(windows::Win32::Foundation::HLOCAL(out.pbData as _));
        Ok(v)
    }
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn base64_encode(data: &[u8]) -> String {
    let mut s = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        s.push(B64[(n >> 18) as usize & 63] as char);
        s.push(B64[(n >> 12) as usize & 63] as char);
        s.push(if c.len() > 1 { B64[(n >> 6) as usize & 63] as char } else { '=' });
        s.push(if c.len() > 2 { B64[n as usize & 63] as char } else { '=' });
    }
    s
}

/// As Convert.FromBase64String: white space ignored, anything else malformed is an error.
fn base64_decode(s: &str) -> Option<Vec<u8>> {
    let chars: Vec<u8> = s.bytes().filter(|b| !matches!(b, b' ' | b'\t' | b'\r' | b'\n')).collect();
    if chars.len() % 4 != 0 { return None; }
    let pad = chars.iter().rev().take_while(|&&b| b == b'=').count();
    if pad > 2 { return None; }
    let mut out = Vec::with_capacity(chars.len() / 4 * 3);
    for (i, q) in chars.chunks(4).enumerate() {
        let last = i == chars.len() / 4 - 1;
        let mut n = 0u32;
        for (j, &b) in q.iter().enumerate() {
            let v = match b {
                b'A'..=b'Z' => b - b'A',
                b'a'..=b'z' => b - b'a' + 26,
                b'0'..=b'9' => b - b'0' + 52,
                b'+' => 62,
                b'/' => 63,
                b'=' if last && j >= 4 - pad => 0,
                _ => return None,
            };
            n = n << 6 | v as u32;
        }
        out.push((n >> 16) as u8);
        if !(last && pad >= 2) { out.push((n >> 8) as u8); }
        if !(last && pad >= 1) { out.push(n as u8); }
    }
    Some(out)
}

// ───────────────────────── the feed (UI thread) ─────────────────────────

/// What we know of one link: its events and what the server said last time (to skip unchanged downloads).
#[derive(Default)]
struct FeedState { events: Vec<CalEvent>, etag: Option<String>, last_modified: Option<String>, window_start: i64 }

#[derive(Default)]
struct Feed {
    running: bool,
    /// The stored links it was started with (a change restarts it, as Hub.ApplyExtras("calendar")).
    key: Vec<String>,
    generation: u64,
    cancel: Arc<AtomicBool>,
    timer: usize,
    busy: bool,
    again: bool,
    /// Per link; taken by the refresh that's running.
    feeds: Option<HashMap<String, FeedState>>,
    by_day: HashMap<i64, Vec<CalEvent>>,
    feed_count: usize,
    updated: Option<i64>,
}

thread_local! {
    static FEED: RefCell<Feed> = RefCell::new(Feed::default());
    static LISTENERS: RefCell<Vec<Rc<dyn Fn()>>> = const { RefCell::new(Vec::new()) };
}

/// Errors already in the log (logged once, not every 20 minutes).
static LOGGED: Mutex<Option<HashSet<String>>> = Mutex::new(None);

fn note(msg: &str) {
    let mut l = LOGGED.lock().unwrap();
    if !l.get_or_insert_with(HashSet::new).insert(msg.to_string()) { return; }
    drop(l);
    crate::log(msg);
}

/// Start, stop or restart the feed to match the settings (Hub.ApplyExtras): on while the calendar is on and there
/// are links; started afresh when the links changed.
pub fn apply() {
    let s = crate::ui::settings();
    let want = s.calendar && !s.calendar_feeds_protected.is_empty();
    let (running, same) = FEED.with(|f| { let f = f.borrow(); (f.running, f.key == s.calendar_feeds_protected) });
    if running && (!want || !same) { stop(); }
    if want && !(running && same) { start(s.calendar_feeds_protected.clone()); }
}

/// Run `f` (on the UI thread) whenever the events changed.
pub fn on_change(f: impl Fn() + 'static) { LISTENERS.with(|l| l.borrow_mut().push(Rc::new(f))); }

fn changed() {
    let ls: Vec<_> = LISTENERS.with(|l| l.borrow().clone());
    for f in ls { f(); }
}

/// Whether the feed runs (the calendar is on and there are links).
pub fn running() -> bool { FEED.with(|f| f.borrow().running) }

/// How many links are set (some may have failed to load); 0 when it isn't running.
pub fn feed_count() -> usize { FEED.with(|f| f.borrow().feed_count) }

/// When the last refresh finished (local wall seconds), or None before the first.
pub fn updated() -> Option<i64> { FEED.with(|f| f.borrow().updated) }

/// The events on a day (day number, see `day`), all-day ones first, then by start time.
pub fn events_on(d: i64) -> Vec<CalEvent> { FEED.with(|f| f.borrow().by_day.get(&d).cloned().unwrap_or_default()) }

/// Whether anything is on that day (for the dots in the month).
pub fn has_events(d: i64) -> bool { FEED.with(|f| f.borrow().by_day.contains_key(&d)) }

/// Download and read the links now.
pub fn refresh() {
    let job = FEED.with(|f| {
        let mut f = f.borrow_mut();
        if !f.running { return None; }
        if f.busy { f.again = true; return None; }
        f.busy = true;
        let urls: Vec<String> = load_urls(&crate::ui::settings()).iter().map(|u| normalize(u)).collect();
        f.feed_count = urls.len();
        Some((urls, f.feeds.take().unwrap_or_default(), f.cancel.clone(), f.generation))
    });
    let Some((urls, feeds, cancel, generation)) = job else { return };
    let today = today();
    let spawned = std::thread::Builder::new().name("calendar".into()).spawn(move || {
        let r = load_all(&urls, today, feeds, &cancel);
        rt::post(move || done(generation, r));
    });
    if spawned.is_err() { FEED.with(|f| f.borrow_mut().busy = false); }
}

fn done(generation: u64, r: Option<(HashMap<i64, Vec<CalEvent>>, HashMap<String, FeedState>)>) {
    let (fire, again) = FEED.with(|f| {
        let mut f = f.borrow_mut();
        if f.generation != generation || !f.running { return (false, false); }
        f.busy = false;
        let mut fire = false;
        if let Some((by_day, feeds)) = r {
            f.by_day = by_day;
            f.feeds = Some(feeds);
            f.updated = Some(now_local());
            fire = true;
        }
        (fire, std::mem::take(&mut f.again))
    });
    if fire { changed(); }
    if again { refresh(); }
}

fn start(key: Vec<String>) {
    FEED.with(|f| {
        let mut f = f.borrow_mut();
        let generation = f.generation + 1;
        *f = Feed { running: true, key, generation, cancel: Arc::new(AtomicBool::new(false)), ..Default::default() };
    });
    arm_timer();
    refresh();
}

fn arm_timer() {
    let generation = FEED.with(|f| f.borrow().generation);
    let id = crate::ui::after(EVERY_MS, move || {
        if FEED.with(|f| { let f = f.borrow(); f.running && f.generation == generation }) {
            arm_timer();
            refresh();
        }
    });
    FEED.with(|f| f.borrow_mut().timer = id);
}

fn stop() {
    let timer = FEED.with(|f| {
        let mut f = f.borrow_mut();
        f.cancel.store(true, Ordering::SeqCst);
        let generation = f.generation + 1;
        let timer = f.timer;
        *f = Feed { generation, ..Default::default() };
        timer
    });
    crate::ui::cancel_after(timer);
    changed();
}

// ───────────────────────── local time ─────────────────────────

fn st_to_wall(t: &SYSTEMTIME) -> i64 {
    day(t.wYear as i32, t.wMonth as u32, t.wDay as u32) * 86400 + t.wHour as i64 * 3600 + t.wMinute as i64 * 60 + t.wSecond as i64
}

fn wall_to_st(w: i64) -> SYSTEMTIME {
    let d = w.div_euclid(86400);
    let s = w.rem_euclid(86400);
    let (y, m, dd) = civil(d);
    SYSTEMTIME { wYear: y as u16, wMonth: m as u16, wDayOfWeek: 0, wDay: dd as u16, wHour: (s / 3600) as u16, wMinute: (s / 60 % 60) as u16, wSecond: (s % 60) as u16, wMilliseconds: 0 }
}

/// Now, this PC's wall clock (seconds since 1970).
pub fn now_local() -> i64 { st_to_wall(&GetLocalTime()) }

/// Today's day number.
pub fn today() -> i64 { now_local().div_euclid(86400) }

/// Time zones: IANA names and Windows' own ("W. Europe Standard Time") through Windows' ICU, this PC's zone
/// through Windows. Zones neither knows (Outlook's "Customized Time Zone") count as this PC's own.
struct WinZones {
    cals: HashMap<String, Option<usize>>,
    tz: DYNAMIC_TIME_ZONE_INFORMATION,
}

impl WinZones {
    fn new() -> WinZones {
        let mut tz = DYNAMIC_TIME_ZONE_INFORMATION::default();
        // SAFETY: `tz` is a local for the call to fill.
        unsafe { GetDynamicTimeZoneInformation(&mut tz); }
        WinZones { cals: HashMap::new(), tz }
    }

    fn canonical(id: &[u16]) -> Option<Vec<u16>> {
        if id.is_empty() { return None; }
        let mut out = [0u16; 128];
        let mut status = U_ZERO_ERROR;
        let mut sys = 0i8;
        // SAFETY: `id` is a live slice of the length passed, and `out` is a local of the capacity passed; ICU writes no more.
        let n = unsafe { ucal_getCanonicalTimeZoneID(id.as_ptr(), id.len() as i32, out.as_mut_ptr(), out.len() as i32, &mut sys, &mut status) };
        if status.0 > 0 || n <= 0 || n as usize > out.len() { return None; }
        let r = out[..n as usize].to_vec();
        // "Etc/Unknown" is what ICU answers for names it doesn't know.
        if String::from_utf16_lossy(&r) == "Etc/Unknown" { return None; }
        Some(r)
    }

    fn from_windows(id: &[u16]) -> Option<Vec<u16>> {
        let mut out = [0u16; 128];
        let mut status = U_ZERO_ERROR;
        // SAFETY: `id` is a live slice of the length passed, and `out` is a local of the capacity passed; ICU writes no more.
        let n = unsafe { ucal_getTimeZoneIDForWindowsID(id.as_ptr(), id.len() as i32, PCSTR::null(), out.as_mut_ptr(), out.len() as i32, &mut status) };
        if status.0 > 0 || n <= 0 || n as usize > out.len() { return None; }
        Some(out[..n as usize].to_vec())
    }

    fn open(id: &str) -> Option<usize> {
        let id = id.trim().trim_matches('"');
        let wide: Vec<u16> = id.encode_utf16().collect();
        // As it is (IANA), as a Windows name, then the IANA name at the end of a longer one
        // ("/mozilla.org/20050126_1/Europe/Brussels").
        let mut zone = Self::canonical(&wide).or_else(|| Self::from_windows(&wide));
        if zone.is_none() {
            let mut rest = id;
            while let Some(i) = rest.find('/') {
                rest = &rest[i + 1..];
                let w: Vec<u16> = rest.encode_utf16().collect();
                if rest.contains('/') || rest.eq_ignore_ascii_case("UTC") || rest.eq_ignore_ascii_case("GMT") {
                    if let Some(z) = Self::canonical(&w) { zone = Some(z); break; }
                }
            }
        }
        let zone = zone?;
        let mut status = U_ZERO_ERROR;
        // SAFETY: `zone` is a live UTF-16 buffer of the length passed and `status` is a local.
        let cal = unsafe { ucal_open(zone.as_ptr(), zone.len() as i32, PCSTR::null(), UCAL_GREGORIAN, &mut status) };
        if status.0 > 0 || cal.is_null() { return None; }
        Some(cal as usize)
    }
}

impl Drop for WinZones {
    fn drop(&mut self) {
        // SAFETY: each value is a UCalendar ucal_open gave this WinZones, closed only here, once.
        for c in self.cals.values().flatten() { unsafe { ucal_close(*c as *mut *mut core::ffi::c_void); } }
    }
}

impl ics::Zones for WinZones {
    fn to_utc(&mut self, tzid: &str, wall: i64) -> Option<i64> {
        let cal = *self.cals.entry(tzid.to_string()).or_insert_with(|| WinZones::open(tzid));
        let Some(cal) = cal else {
            note("calendar: a time zone wasn't recognised; its events are shown in local time");
            return None;
        };
        let cal = cal as *mut *mut core::ffi::c_void;
        let d = wall.div_euclid(86400);
        let s = wall.rem_euclid(86400);
        let (y, m, dd) = civil(d);
        let mut status = U_ZERO_ERROR;
        // SAFETY: `cal` is a UCalendar this WinZones opened and hasn't closed (it closes them only in Drop).
        unsafe {
            ucal_clear(cal);
            ucal_setDateTime(cal, y, m as i32 - 1, dd as i32, (s / 3600) as i32, (s / 60 % 60) as i32, (s % 60) as i32, &mut status);
            let ms = ucal_getMillis(cal as *const *const core::ffi::c_void, &mut status);
            if status.0 > 0 { return None; }
            Some((ms / 1000.0).floor() as i64)
        }
    }

    fn local_to_utc(&mut self, wall: i64) -> i64 {
        let st = wall_to_st(wall);
        let mut out = SYSTEMTIME::default();
        // SAFETY: `self.tz`, `st` and `out` are all live for the call.
        match unsafe { TzSpecificLocalTimeToSystemTimeEx(Some(&self.tz), &st, &mut out) } { Ok(()) => st_to_wall(&out), Err(_) => wall }
    }

    fn utc_to_local(&mut self, utc: i64) -> i64 {
        let st = wall_to_st(utc);
        let mut out = SYSTEMTIME::default();
        // SAFETY: `self.tz`, `st` and `out` are all live for the call.
        match unsafe { SystemTimeToTzSpecificLocalTimeEx(Some(&self.tz), &st, &mut out) } { Ok(()) => st_to_wall(&out), Err(_) => utc }
    }
}

// ───────────────────────── downloading (worker thread) ─────────────────────────

fn load_all(urls: &[String], today: i64, mut feeds: HashMap<String, FeedState>, cancel: &AtomicBool) -> Option<(HashMap<i64, Vec<CalEvent>>, HashMap<String, FeedState>)> {
    let mut next: HashMap<String, FeedState> = HashMap::new();
    let mut all = Vec::new();
    let mut zones = WinZones::new();
    for (i, url) in urls.iter().enumerate() {
        if cancel.load(Ordering::SeqCst) { return None; }
        if next.contains_key(url) { continue; } // the same link twice
        let mut st = feeds.remove(url).unwrap_or_default();
        if let Err(why) = load_one(url, i, &mut st, today, &mut zones, cancel) {
            if cancel.load(Ordering::SeqCst) { return None; }
            // Keep what this link gave last time. Never log the link itself: it's a secret address.
            note(&format!("calendar link {}: {}", i + 1, why));
        }
        // Its colour follows its place in the list, even when the list changed since it loaded.
        for e in &st.events { all.push(CalEvent { feed_index: i, ..e.clone() }); }
        next.insert(url.clone(), st);
    }
    Some((ics::by_day(all, today, DAYS_BACK, DAYS_AHEAD), next))
}

fn header(raw: &str, name: &str) -> Option<String> {
    raw.lines().find_map(|l| {
        let (k, v) = l.split_once(':')?;
        k.trim().eq_ignore_ascii_case(name).then(|| v.trim().to_string())
    })
}

fn status_name(code: u32) -> &'static str {
    match code {
        400 => " BadRequest", 401 => " Unauthorized", 403 => " Forbidden", 404 => " NotFound", 405 => " MethodNotAllowed",
        408 => " RequestTimeout", 410 => " Gone", 429 => " TooManyRequests", 500 => " InternalServerError",
        502 => " BadGateway", 503 => " ServiceUnavailable", 504 => " GatewayTimeout", _ => "",
    }
}

fn load_one(url: &str, index: usize, st: &mut FeedState, today: i64, zones: &mut WinZones, cancel: &AtomicBool) -> Result<(), String> {
    let window_start = today - DAYS_BACK;
    let mut headers = Vec::new();
    // Unchanged since last time and the same days wanted: the server can answer "not modified".
    let same_window = st.window_start == window_start && !st.events.is_empty();
    if same_window {
        if let Some(e) = &st.etag { headers.push(format!("If-None-Match: {e}")); }
        if let Some(lm) = &st.last_modified { headers.push(format!("If-Modified-Since: {lm}")); }
    }
    let resp = http::send(&http::Request { method: "GET", url, headers, timeout_s: 45, decompress: true, ..Default::default() }).map_err(|e| {
        let low = e.to_ascii_lowercase();
        if low.contains("timed out") || low.contains("0x80072ee2") { "timed out".to_string() } else { format!("couldn't connect ({e})") }
    })?;
    if resp.status == 304 && same_window { return Ok(()); }
    if !resp.ok() { return Err(format!("the server said {}{}", resp.status, status_name(resp.status))); }
    let body = resp.body.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&resp.body);
    let text = String::from_utf8_lossy(body);
    let (events, failed) = ics::parse(&text, index, window_start, today + DAYS_AHEAD + 1, zones, &|| cancel.load(Ordering::SeqCst))
        .ok_or_else(|| "cancelled".to_string())?;
    if failed > 0 { note(&format!("calendar link {}: {} event(s) couldn't be read and were skipped", index + 1, failed)); }
    st.events = events;
    st.etag = header(&resp.headers, "ETag");
    st.last_modified = header(&resp.headers, "Last-Modified");
    st.window_start = window_start;
    Ok(())
}

// ───────────────────────── reading ICS ─────────────────────────
// Plain Rust, no Windows: time zones come in through `Zones`. (Checked on its own with a few sample feeds.)

// ── ics begin
pub mod ics {
    use std::collections::HashMap;

    use super::CalEvent;

    /// Time zones, for the reader: wall time (seconds since 1970) to UTC and back.
    pub trait Zones {
        /// A wall time in the zone `tzid` as UTC, or None for a zone that isn't known.
        fn to_utc(&mut self, tzid: &str, wall: i64) -> Option<i64>;
        /// This PC's wall time as UTC, and back.
        fn local_to_utc(&mut self, wall: i64) -> i64;
        fn utc_to_local(&mut self, utc: i64) -> i64;
    }

    // ── dates ──

    /// The day number (days since 1970-01-01) of a date.
    pub fn day(y: i32, m: u32, d: u32) -> i64 {
        let y = if m <= 2 { y as i64 - 1 } else { y as i64 };
        let era = y.div_euclid(400);
        let yoe = y - era * 400;
        let mp = (m as i64 + 9) % 12;
        let doy = (153 * mp + 2) / 5 + d as i64 - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        era * 146097 + doe - 719468
    }

    /// The date of a day number: (year, month 1-12, day 1-31).
    pub fn civil(z: i64) -> (i32, u32, u32) {
        let z = z + 719468;
        let era = z.div_euclid(146097);
        let doe = z - era * 146097;
        let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
        let y = yoe + era * 400;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
        let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
        ((if m <= 2 { y + 1 } else { y }) as i32, m, d)
    }

    /// Day of the week, 0 = Monday … 6 = Sunday.
    pub fn weekday(d: i64) -> u32 { (d + 3).rem_euclid(7) as u32 }

    pub fn leap(y: i32) -> bool { (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 }
    pub fn days_in_month(y: i32, m: u32) -> u32 {
        match m { 2 => if leap(y) { 29 } else { 28 }, 4 | 6 | 9 | 11 => 30, _ => 31 }
    }
    fn days_in_year(y: i32) -> i64 { if leap(y) { 366 } else { 365 } }

    // ── values ──

    #[derive(Clone, Debug, PartialEq)]
    pub enum Tz { Utc, Floating, Named(String) }

    /// A DATE or DATE-TIME: its wall time (seconds since 1970) in its zone.
    #[derive(Clone, Debug, PartialEq)]
    pub struct Dt { pub wall: i64, pub date_only: bool, pub tz: Tz }

    /// A DURATION: weeks and days (nominal: whole days of the wall clock) and an exact part in seconds.
    #[derive(Clone, Copy, Debug, Default, PartialEq)]
    pub struct Dur { pub days: i64, pub secs: i64 }

    struct Line { name: String, params: Vec<(String, String)>, value: String }

    impl Line {
        fn param(&self, k: &str) -> Option<&str> { self.params.iter().find(|p| p.0.eq_ignore_ascii_case(k)).map(|p| p.1.as_str()) }
    }

    fn parse_line(l: &str) -> Option<Line> {
        // NAME *(;PARAM=VALUE[,VALUE]) : VALUE, with quoted parameter values.
        let b = l.as_bytes();
        let mut i = 0;
        while i < b.len() && b[i] != b';' && b[i] != b':' { i += 1; }
        if i >= b.len() { return None; }
        let name = l[..i].trim().to_ascii_uppercase();
        let mut params = Vec::new();
        while i < b.len() && b[i] == b';' {
            i += 1;
            let ks = i;
            while i < b.len() && b[i] != b'=' && b[i] != b';' && b[i] != b':' { i += 1; }
            let key = l[ks..i].trim().to_ascii_uppercase();
            let mut val = String::new();
            if i < b.len() && b[i] == b'=' {
                i += 1;
                loop {
                    if i < b.len() && b[i] == b'"' {
                        let s = i + 1;
                        i = s;
                        while i < b.len() && b[i] != b'"' { i += 1; }
                        val.push_str(&l[s..i.min(b.len())]);
                        if i < b.len() { i += 1; }
                    } else {
                        let s = i;
                        while i < b.len() && b[i] != b';' && b[i] != b':' && b[i] != b',' { i += 1; }
                        val.push_str(&l[s..i]);
                    }
                    if i < b.len() && b[i] == b',' { val.push(','); i += 1; continue; }
                    break;
                }
            }
            params.push((key, val));
        }
        if i >= b.len() || b[i] != b':' { return None; }
        Some(Line { name, params, value: l[i + 1..].to_string() })
    }

    fn unescape(s: &str) -> String {
        let mut out = String::with_capacity(s.len());
        let mut it = s.chars();
        while let Some(c) = it.next() {
            if c == '\\' {
                match it.next() {
                    Some('n') | Some('N') => out.push('\n'),
                    Some(x) => out.push(x),
                    None => {}
                }
            } else { out.push(c); }
        }
        out
    }

    fn num(s: &str) -> Option<i64> { if s.is_empty() || !s.bytes().all(|c| c.is_ascii_digit()) { None } else { s.parse().ok() } }

    /// "20261209", "20261209T093000", "20261209T093000Z".
    fn parse_dt_str(v: &str, tz: Option<&str>, date_param: bool) -> Option<Dt> {
        let v = v.trim();
        if v.len() < 8 { return None; }
        let (y, m, d) = (num(&v[0..4])? as i32, num(&v[4..6])? as u32, num(&v[6..8])? as u32);
        if !(1..=12).contains(&m) || d < 1 || d > days_in_month(y, m) { return None; }
        let dd = day(y, m, d);
        if v.len() == 8 { return Some(Dt { wall: dd * 86400, date_only: true, tz: Tz::Floating }); }
        if v.as_bytes()[8] != b'T' && v.as_bytes()[8] != b't' { return None; }
        let t = &v[9..];
        let (t, utc) = match t.strip_suffix(['Z', 'z']) { Some(x) => (x, true), None => (t, false) };
        if t.len() < 6 { return None; }
        let (h, mi, s) = (num(&t[0..2])?, num(&t[2..4])?, num(&t[4..6])?);
        if h > 23 || mi > 59 || s > 60 { return None; }
        let wall = dd * 86400 + h * 3600 + mi * 60 + s.min(59);
        let tz = if utc { Tz::Utc } else {
            match tz { Some(z) if !z.trim().is_empty() => Tz::Named(z.trim().to_string()), _ => Tz::Floating }
        };
        // A DATE-TIME marked VALUE=DATE: keep the time (as Ical.Net reads what's there).
        let _ = date_param;
        Some(Dt { wall, date_only: false, tz })
    }

    fn parse_dt(l: &Line) -> Option<Dt> {
        let date = l.param("VALUE").map(|v| v.eq_ignore_ascii_case("DATE")).unwrap_or(false);
        parse_dt_str(&l.value, l.param("TZID"), date)
    }

    /// "P1W", "-P2DT3H", "PT45M".
    pub fn parse_dur(s: &str) -> Option<Dur> {
        let s = s.trim();
        let (neg, s) = match s.as_bytes().first() { Some(b'-') => (true, &s[1..]), Some(b'+') => (false, &s[1..]), _ => (false, s) };
        let s = s.strip_prefix(['P', 'p'])?;
        let mut d = Dur::default();
        let mut n = String::new();
        let mut time = false;
        let mut any = false;
        for c in s.chars() {
            match c.to_ascii_uppercase() {
                '0'..='9' => n.push(c),
                'T' => time = true,
                u @ ('W' | 'D' | 'H' | 'M' | 'S') => {
                    let v: i64 = n.parse().ok()?;
                    n.clear();
                    any = true;
                    match (u, time) {
                        ('W', _) => d.days += 7 * v,
                        ('D', _) => d.days += v,
                        ('H', true) => d.secs += 3600 * v,
                        ('M', true) => d.secs += 60 * v,
                        ('S', true) => d.secs += v,
                        _ => return None,
                    }
                }
                _ => return None,
            }
        }
        if !any || !n.is_empty() { return None; }
        if neg { d.days = -d.days; d.secs = -d.secs; }
        Some(d)
    }

    // ── recurrence rules ──

    #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
    pub enum Freq { Secondly, Minutely, Hourly, Daily, Weekly, Monthly, Yearly }

    #[derive(Clone, Debug)]
    pub struct Rule {
        pub freq: Freq,
        pub interval: i64,
        pub count: Option<u32>,
        pub until: Option<Dt>,
        pub wkst: u32,
        pub by_second: Vec<i64>,
        pub by_minute: Vec<i64>,
        pub by_hour: Vec<i64>,
        /// (ordinal, weekday 0 = Monday); ordinal 0: every one.
        pub by_day: Vec<(i64, u32)>,
        pub by_month_day: Vec<i64>,
        pub by_year_day: Vec<i64>,
        pub by_week_no: Vec<i64>,
        pub by_month: Vec<i64>,
        pub by_set_pos: Vec<i64>,
    }

    fn wd(s: &str) -> Option<u32> {
        Some(match s.to_ascii_uppercase().as_str() { "MO" => 0, "TU" => 1, "WE" => 2, "TH" => 3, "FR" => 4, "SA" => 5, "SU" => 6, _ => return None })
    }

    pub fn parse_rule(v: &str, tz: Option<&str>) -> Option<Rule> {
        let mut r = Rule {
            freq: Freq::Daily, interval: 1, count: None, until: None, wkst: 0, by_second: vec![], by_minute: vec![], by_hour: vec![],
            by_day: vec![], by_month_day: vec![], by_year_day: vec![], by_week_no: vec![], by_month: vec![], by_set_pos: vec![],
        };
        let mut freq = None;
        let ints = |s: &str| -> Option<Vec<i64>> { s.split(',').filter(|x| !x.trim().is_empty()).map(|x| x.trim().trim_start_matches('+').parse().ok()).collect() };
        for part in v.split(';') {
            let Some((k, val)) = part.split_once('=') else { continue };
            let val = val.trim();
            match k.trim().to_ascii_uppercase().as_str() {
                "FREQ" => freq = Some(match val.to_ascii_uppercase().as_str() {
                    "SECONDLY" => Freq::Secondly, "MINUTELY" => Freq::Minutely, "HOURLY" => Freq::Hourly, "DAILY" => Freq::Daily,
                    "WEEKLY" => Freq::Weekly, "MONTHLY" => Freq::Monthly, "YEARLY" => Freq::Yearly, _ => return None,
                }),
                "INTERVAL" => r.interval = val.parse::<i64>().ok()?.max(1),
                "COUNT" => r.count = Some(val.parse().ok()?),
                "UNTIL" => r.until = Some(parse_dt_str(val, tz, false)?),
                "WKST" => r.wkst = wd(val)?,
                "BYSECOND" => r.by_second = ints(val)?,
                "BYMINUTE" => r.by_minute = ints(val)?,
                "BYHOUR" => r.by_hour = ints(val)?,
                "BYMONTHDAY" => r.by_month_day = ints(val)?,
                "BYYEARDAY" => r.by_year_day = ints(val)?,
                "BYWEEKNO" => r.by_week_no = ints(val)?,
                "BYMONTH" => r.by_month = ints(val)?,
                "BYSETPOS" => r.by_set_pos = ints(val)?,
                "BYDAY" => {
                    for x in val.split(',').map(str::trim).filter(|x| !x.is_empty()) {
                        if x.len() < 2 { return None; }
                        let (n, w) = x.split_at(x.len() - 2);
                        let n = if n.is_empty() || n == "+" { 0 } else { n.trim_start_matches('+').parse().ok()? };
                        r.by_day.push((n, wd(w)?));
                    }
                }
                _ => {}
            }
        }
        r.freq = freq?;
        Some(r)
    }

    /// The first day of week 1 of year y (the first week with at least 4 days in the year), weeks starting on wkst.
    fn week1(y: i32, wkst: u32) -> i64 {
        let jan1 = day(y, 1, 1);
        let off = (weekday(jan1) + 7 - wkst) % 7;
        if 7 - off >= 4 { jan1 - off as i64 } else { jan1 + 7 - off as i64 }
    }

    /// Whether day d (in year y) has a week number in `set` (negatives count from the year's last week).
    fn week_no_match(d: i64, y: i32, wkst: u32, set: &[i64]) -> bool {
        let (w1, w1n) = (week1(y, wkst), week1(y + 1, wkst));
        let (start, weeks) = if d < w1 { let p = week1(y - 1, wkst); (p, (w1 - p) / 7) }
            else if d >= w1n { (w1n, (week1(y + 2, wkst) - w1n) / 7) }
            else { (w1, (w1n - w1) / 7) };
        let n = (d - start) / 7 + 1;
        set.iter().any(|&s| s == n || (s < 0 && weeks + s + 1 == n))
    }

    /// The n-th (1-based, negative from the end) weekday `w` in days [first, last].
    fn nth_weekday(first: i64, last: i64, n: i64, w: u32) -> Option<i64> {
        if n > 0 {
            let d = first + ((w + 7 - weekday(first)) % 7) as i64 + (n - 1) * 7;
            (d <= last).then_some(d)
        } else if n < 0 {
            let d = last - ((weekday(last) + 7 - w) % 7) as i64 + (n + 1) * 7;
            (d >= first).then_some(d)
        } else { None }
    }

    pub struct Expander<'a> { r: &'a Rule, start: i64, by_hour: Vec<i64>, by_minute: Vec<i64>, by_second: Vec<i64>, by_day: Vec<(i64, u32)>, by_month_day: Vec<i64>, by_month: Vec<i64> }

    impl<'a> Expander<'a> {
        /// Defaults from DTSTART for what the rule leaves out (RFC 5545).
        pub fn new(r: &'a Rule, start: i64) -> Expander<'a> {
            let (sd, ss) = (start.div_euclid(86400), start.rem_euclid(86400));
            let (_, sm, sday) = civil(sd);
            let mut e = Expander { r, start, by_hour: r.by_hour.clone(), by_minute: r.by_minute.clone(), by_second: r.by_second.clone(), by_day: r.by_day.clone(), by_month_day: r.by_month_day.clone(), by_month: r.by_month.clone() };
            if r.by_week_no.is_empty() && r.by_year_day.is_empty() && r.by_month_day.is_empty() && r.by_day.is_empty() {
                match r.freq {
                    Freq::Yearly => { if e.by_month.is_empty() { e.by_month = vec![sm as i64]; } e.by_month_day = vec![sday as i64]; }
                    Freq::Monthly => e.by_month_day = vec![sday as i64],
                    Freq::Weekly => e.by_day = vec![(0, weekday(sd))],
                    _ => {}
                }
            }
            if r.freq > Freq::Hourly && e.by_hour.is_empty() { e.by_hour = vec![ss / 3600]; }
            if r.freq > Freq::Minutely && e.by_minute.is_empty() { e.by_minute = vec![ss / 60 % 60]; }
            if r.freq > Freq::Secondly && e.by_second.is_empty() { e.by_second = vec![ss % 60]; }
            e
        }

        /// The first day (or second, for under a day) of period n, in wall seconds.
        pub fn period_start(&self, n: i64) -> i64 {
            let (sd, ss) = (self.start.div_euclid(86400), self.start.rem_euclid(86400));
            let (y, m, _) = civil(sd);
            let k = n * self.r.interval;
            match self.r.freq {
                Freq::Yearly => day(y + k as i32, 1, 1) * 86400,
                Freq::Monthly => { let mi = y as i64 * 12 + (m as i64 - 1) + k; day(mi.div_euclid(12) as i32, mi.rem_euclid(12) as u32 + 1, 1) * 86400 }
                Freq::Weekly => (sd - ((weekday(sd) + 7 - self.r.wkst) % 7) as i64 + 7 * k) * 86400,
                Freq::Daily => (sd + k) * 86400,
                Freq::Hourly => sd * 86400 + ss / 3600 * 3600 + k * 3600,
                Freq::Minutely => sd * 86400 + ss / 60 * 60 + k * 60,
                Freq::Secondly => self.start + k,
            }
        }

        /// The period a wall time falls in, roughly (for skipping ahead), never past it.
        pub fn period_at(&self, wall: i64) -> i64 {
            let (sd, ss) = (self.start.div_euclid(86400), self.start.rem_euclid(86400));
            let (y, m, _) = civil(sd);
            let (wy, wm, _) = civil(wall.div_euclid(86400));
            let iv = self.r.interval;
            let units = match self.r.freq {
                Freq::Yearly => (wy - y) as i64,
                Freq::Monthly => (wy as i64 * 12 + wm as i64) - (y as i64 * 12 + m as i64),
                Freq::Weekly => (wall.div_euclid(86400) - sd) / 7,
                Freq::Daily => wall.div_euclid(86400) - sd,
                Freq::Hourly => (wall - (sd * 86400 + ss / 3600 * 3600)) / 3600,
                Freq::Minutely => (wall - (sd * 86400 + ss / 60 * 60)) / 60,
                Freq::Secondly => wall - self.start,
            };
            (units.div_euclid(iv) - 1).max(0)
        }

        fn day_ok(&self, d: i64, nth_in: Option<(i64, i64)>) -> bool {
            let r = self.r;
            let (y, m, md) = civil(d);
            if !self.by_month.is_empty() && !self.by_month.contains(&(m as i64)) { return false; }
            if !r.by_week_no.is_empty() && !week_no_match(d, y, r.wkst, &r.by_week_no) { return false; }
            if !r.by_year_day.is_empty() {
                let yd = d - day(y, 1, 1) + 1;
                let n = days_in_year(y);
                if !r.by_year_day.iter().any(|&v| v == yd || (v < 0 && n + v + 1 == yd)) { return false; }
            }
            if !self.by_month_day.is_empty() {
                let n = days_in_month(y, m) as i64;
                if !self.by_month_day.iter().any(|&v| v == md as i64 || (v < 0 && n + v + 1 == md as i64)) { return false; }
            }
            if !self.by_day.is_empty() {
                let w = weekday(d);
                let ok = self.by_day.iter().any(|&(n, bw)| {
                    if bw != w { return false; }
                    match (n, nth_in) {
                        (0, _) | (_, None) => true,
                        (n, Some((first, last))) => nth_weekday(first, last, n, bw) == Some(d),
                    }
                });
                if !ok { return false; }
            }
            true
        }

        /// The times (wall) of period n, sorted, BYSETPOS applied.
        pub fn period(&self, n: i64) -> Vec<i64> {
            let r = self.r;
            let ps = self.period_start(n);
            let pd = ps.div_euclid(86400);
            let (y, m, _) = civil(pd);
            // The days to look at, and what an ordinal BYDAY counts within.
            let (first, last, nth): (i64, i64, Option<(i64, i64)>) = match r.freq {
                Freq::Yearly => {
                    let (a, b) = (day(y, 1, 1), day(y, 12, 31));
                    (a, b, Some((a, b)))
                }
                Freq::Monthly => { let (a, b) = (pd, pd + days_in_month(y, m) as i64 - 1); (a, b, Some((a, b))) }
                Freq::Weekly => (pd, pd + 6, None),
                _ => (pd, pd, None),
            };
            let mut days = Vec::new();
            for d in first..=last {
                // In a year with BYMONTH, ordinals count within each month.
                let nth = match (r.freq, nth) {
                    (Freq::Yearly, Some(_)) if !self.by_month.is_empty() => {
                        let (yy, mm, _) = civil(d);
                        Some((day(yy, mm, 1), day(yy, mm, days_in_month(yy, mm))))
                    }
                    (_, x) => x,
                };
                if self.day_ok(d, nth) { days.push(d); }
            }
            if days.is_empty() { return vec![]; }
            // The times of day.
            let mut times = Vec::new();
            let s = ps.rem_euclid(86400);
            let (hs, ms, ss): (Vec<i64>, Vec<i64>, Vec<i64>) = match r.freq {
                Freq::Hourly => (vec![s / 3600], self.by_minute.clone(), self.by_second.clone()),
                Freq::Minutely => (vec![s / 3600], vec![s / 60 % 60], self.by_second.clone()),
                Freq::Secondly => (vec![s / 3600], vec![s / 60 % 60], vec![s % 60]),
                _ => (self.by_hour.clone(), self.by_minute.clone(), self.by_second.clone()),
            };
            if r.freq <= Freq::Hourly && !r.by_hour.is_empty() && !r.by_hour.contains(&hs[0]) { return vec![]; }
            if r.freq <= Freq::Minutely && !r.by_minute.is_empty() && !r.by_minute.contains(&ms[0]) { return vec![]; }
            if r.freq <= Freq::Secondly && !r.by_second.is_empty() && !r.by_second.contains(&ss[0]) { return vec![]; }
            for &h in &hs { for &mi in &ms { for &se in &ss {
                if (0..24).contains(&h) && (0..60).contains(&mi) && (0..61).contains(&se) { times.push(h * 3600 + mi * 60 + se.min(59)); }
            } } }
            times.sort_unstable();
            times.dedup();
            let mut all: Vec<i64> = days.iter().flat_map(|d| times.iter().map(move |t| d * 86400 + t)).collect();
            if !r.by_set_pos.is_empty() {
                let n = all.len() as i64;
                let mut pick: Vec<i64> = r.by_set_pos.iter().filter_map(|&p| {
                    let i = if p > 0 { p - 1 } else { n + p };
                    (0..n).contains(&i).then(|| all[i as usize])
                }).collect();
                pick.sort_unstable();
                pick.dedup();
                all = pick;
            }
            all
        }
    }

    // ── events ──

    #[derive(Default, Debug)]
    struct Ev {
        uid: Option<String>,
        summary: Option<String>,
        status: Option<String>,
        sequence: i64,
        start: Option<Dt>,
        end: Option<Dt>,
        duration: Option<Dur>,
        rrules: Vec<String>,
        exrules: Vec<String>,
        rdates: Vec<(Dt, Option<RdEnd>)>,
        exdates: Vec<Dt>,
        rid: Option<Dt>,
        bad: bool,
    }

    #[derive(Clone, Debug)]
    enum RdEnd { At(Dt), For(Dur) }

    /// The calendars in a file: each one's events.
    fn read(ics: &str) -> Vec<Vec<Ev>> {
        // Unfold lines (a line starting with a space or a tab goes on the one before).
        let mut lines: Vec<String> = Vec::new();
        for raw in ics.split('\n') {
            let raw = raw.strip_suffix('\r').unwrap_or(raw);
            if (raw.starts_with(' ') || raw.starts_with('\t')) && !lines.is_empty() {
                lines.last_mut().unwrap().push_str(&raw[1..]);
            } else if !raw.is_empty() { lines.push(raw.to_string()); }
        }
        let mut cals = Vec::new();
        let mut cal: Option<Vec<Ev>> = None;
        let mut ev: Option<Ev> = None;
        // Components inside the event (alarms) and other components: their lines aren't the event's.
        let mut depth_other = 0usize;
        for l in &lines {
            let Some(p) = parse_line(l) else { continue };
            match p.name.as_str() {
                "BEGIN" => {
                    let what = p.value.trim().to_ascii_uppercase();
                    if depth_other > 0 || (ev.is_some()) { depth_other += 1; continue; }
                    match what.as_str() {
                        "VCALENDAR" if cal.is_none() => cal = Some(Vec::new()),
                        "VEVENT" if cal.is_some() => ev = Some(Ev::default()),
                        _ => depth_other += 1,
                    }
                    continue;
                }
                "END" => {
                    if depth_other > 0 { depth_other -= 1; continue; }
                    let what = p.value.trim().to_ascii_uppercase();
                    if what == "VEVENT" { if let (Some(e), Some(c)) = (ev.take(), cal.as_mut()) { c.push(e); } }
                    else if what == "VCALENDAR" { if let Some(c) = cal.take() { cals.push(c); } }
                    continue;
                }
                _ => {}
            }
            if depth_other > 0 { continue; }
            let Some(e) = ev.as_mut() else { continue };
            let tz = p.param("TZID");
            match p.name.as_str() {
                "UID" => e.uid = Some(p.value.trim().to_string()),
                "SUMMARY" => e.summary = Some(unescape(&p.value)),
                "STATUS" => e.status = Some(p.value.trim().to_string()),
                "SEQUENCE" => e.sequence = p.value.trim().parse().unwrap_or(0),
                "DTSTART" => match parse_dt(&p) { Some(d) => e.start = Some(d), None => e.bad = true },
                "DTEND" => match parse_dt(&p) { Some(d) => e.end = Some(d), None => e.bad = true },
                "DURATION" => match parse_dur(&p.value) { Some(d) => e.duration = Some(d), None => e.bad = true },
                "RECURRENCE-ID" => e.rid = parse_dt(&p),
                "RRULE" => e.rrules.push(p.value.clone()),
                "EXRULE" => e.exrules.push(p.value.clone()),
                "EXDATE" => for v in p.value.split(',').filter(|v| !v.trim().is_empty()) {
                    match parse_dt_str(v, tz, false) { Some(d) => e.exdates.push(d), None => e.bad = true }
                },
                "RDATE" => for v in p.value.split(',').filter(|v| !v.trim().is_empty()) {
                    let (a, b) = match v.split_once('/') { Some((a, b)) => (a, Some(b)), None => (v, None) };
                    let Some(s) = parse_dt_str(a, tz, false) else { e.bad = true; continue };
                    let end = match b {
                        Some(b) if b.trim_start().starts_with(['P', 'p', '-', '+']) => parse_dur(b).map(RdEnd::For),
                        Some(b) => parse_dt_str(b, tz, false).map(RdEnd::At),
                        None => None,
                    };
                    e.rdates.push((s, end));
                },
                _ => {}
            }
        }
        if let Some(c) = cal.take() { cals.push(c); }
        cals
    }

    struct Ctx<'a> { z: &'a mut dyn Zones }

    impl Ctx<'_> {
        /// UTC of a value; floating ones (and zones nobody knows) are this PC's own.
        fn inst(&mut self, d: &Dt) -> i64 {
            match &d.tz {
                Tz::Utc => d.wall,
                Tz::Floating => self.z.local_to_utc(d.wall),
                Tz::Named(id) => match self.z.to_utc(id, d.wall) { Some(u) => u, None => self.z.local_to_utc(d.wall) },
            }
        }
        /// This PC's wall time of a value. Times without a zone ("floating") already are local.
        fn local(&mut self, d: &Dt) -> i64 {
            match &d.tz {
                Tz::Floating => d.wall,
                Tz::Utc => self.z.utc_to_local(d.wall),
                Tz::Named(id) => match self.z.to_utc(id, d.wall) { Some(u) => self.z.utc_to_local(u), None => d.wall },
            }
        }
    }

    /// A value read in the event's zone when it has none of its own (UNTIL, EXDATE).
    fn in_zone(d: &Dt, reference: &Tz) -> Dt {
        if d.tz == Tz::Floating && !d.date_only { Dt { tz: reference.clone(), ..d.clone() } } else { d.clone() }
    }

    /// An occurrence: its start (in the zone of where it came from) and, for an RDATE period, its own end.
    struct Occ { start: Dt, end: Option<RdEnd> }

    const MAX_UNMATCHED: u32 = 2000;

    /// Every time of a rule from `gen_from` to `gen_to` (wall), as Ical.Net's RecurrencePatternEvaluator with
    /// MaxUnmatchedIncrementsLimit = 2000: a rule that stops producing dates (the 31st of February) ends.
    fn expand(cx: &mut Ctx, r: &Rule, start: &Dt, gen_from: i64, gen_to: i64, cancel: &dyn Fn() -> bool) -> Option<Vec<i64>> {
        let ex = Expander::new(r, start.wall);
        let until = r.until.as_ref().map(|u| {
            if u.date_only { (true, u.wall + 86399) }
            else if start.date_only { (true, cx.local(u)) }
            else { (false, cx.inst(&in_zone(u, &start.tz))) }
        });
        let mut out = Vec::new();
        let mut n = if r.count.is_none() { ex.period_at(gen_from) } else { 0 };
        let mut produced = 0u32;
        let mut unmatched = 0u32;
        loop {
            if n % 256 == 0 && cancel() { return None; }
            let ps = ex.period_start(n);
            if ps > gen_to { break; }
            let times = ex.period(n);
            let mut any = false;
            for t in times {
                if t < start.wall { continue; }
                if let Some((wall_cmp, u)) = until {
                    let v = if wall_cmp { t } else { cx.inst(&Dt { wall: t, ..start.clone() }) };
                    if v > u { return Some(out); }
                }
                any = true;
                if t > gen_to { return Some(out); }
                out.push(t);
                produced += 1;
                if let Some(c) = r.count { if produced >= c { return Some(out); } }
            }
            if any { unmatched = 0; } else { unmatched += 1; if unmatched > MAX_UNMATCHED { break; } }
            n += 1;
        }
        Some(out)
    }

    /// The events of a file between two days (from inclusive, to exclusive), in this PC's local time, and how many
    /// couldn't be read. None if cancelled.
    pub fn parse(ics: &str, index: usize, from_day: i64, to_day: i64, zones: &mut dyn Zones, cancel: &dyn Fn() -> bool) -> Option<(Vec<CalEvent>, usize)> {
        let mut cx = Ctx { z: zones };
        let mut result = Vec::new();
        let (from, to) = (from_day * 86400, to_day * 86400);
        // Generous wall-time bounds (zones are at most 14 h off); the exact cut is on local times below.
        let (gen_from, gen_to) = (from - 2 * 86400, to + 2 * 86400);
        let mut failed = 0usize;
        for events in read(ics) {
            // A changed time of a repeating event (RECURRENCE-ID) replaces that time in the series.
            // If it was changed more than once, the highest SEQUENCE wins.
            let mut overrides: HashMap<(String, i64), usize> = HashMap::new();
            for (i, ev) in events.iter().enumerate() {
                let (Some(rid), Some(uid)) = (&ev.rid, &ev.uid) else { continue };
                let key = (uid.clone(), rid.wall);
                match overrides.get(&key) {
                    Some(&had) if ev.sequence < events[had].sequence => {}
                    _ => { overrides.insert(key, i); }
                }
            }
            for (i, ev) in events.iter().enumerate() {
                if cancel() { return None; }
                let Some(start) = ev.start.clone() else { continue };
                if ev.bad { failed += 1; continue; }
                let is_override = ev.rid.is_some() && ev.uid.is_some();
                if is_override && overrides.get(&(ev.uid.clone().unwrap(), ev.rid.as_ref().unwrap().wall)) != Some(&i) { continue; }
                // Cancelled (a cancelled change removes that time too).
                if ev.status.as_deref().map(|s| s.trim().eq_ignore_ascii_case("CANCELLED")).unwrap_or(false) { continue; }
                let title = match &ev.summary { Some(s) if !s.trim().is_empty() => s.trim().to_string(), _ => "(No title)".to_string() };
                let Some(occs) = occurrences(&mut cx, ev, &start, gen_from, gen_to, cancel) else {
                    if cancel() { return None; }
                    failed += 1;
                    continue;
                };
                for o in occs {
                    if !is_override {
                        if let Some(uid) = &ev.uid { if overrides.contains_key(&(uid.clone(), o.start.wall)) { continue; } }
                    }
                    let e = convert(&mut cx, ev, &start, &o, &title, index);
                    if e.end > from && e.start < to { result.push(e); }
                }
            }
        }
        Some((result, failed))
    }

    /// An event's times in a window: DTSTART alone, or its rules' times and RDATEs, less EXDATEs and EXRULEs.
    fn occurrences(cx: &mut Ctx, ev: &Ev, start: &Dt, gen_from: i64, gen_to: i64, cancel: &dyn Fn() -> bool) -> Option<Vec<Occ>> {
        let span = nominal_span(ev, start);
        let rules: Vec<Rule> = ev.rrules.iter().map(|r| parse_rule(r, None)).collect::<Option<_>>()?;
        let mut occ: Vec<Occ> = Vec::new();
        if rules.is_empty() {
            occ.push(Occ { start: start.clone(), end: None });
        } else {
            for r in &rules {
                for t in expand(cx, r, start, gen_from - span, gen_to, cancel)? { occ.push(Occ { start: Dt { wall: t, ..start.clone() }, end: None }); }
            }
        }
        for (d, end) in &ev.rdates {
            if d.wall > gen_to || d.wall < gen_from - span - 86400 { continue; }
            occ.push(Occ { start: d.clone(), end: end.clone() });
        }
        // In order, each start once.
        let mut keyed: Vec<(i64, Occ)> = occ.into_iter().map(|o| (cx.inst(&o.start), o)).collect();
        keyed.sort_by_key(|k| k.0);
        keyed.dedup_by_key(|k| k.0);
        // EXDATE: a date and time takes out that time; a date alone, every time on that day (as Outlook means it).
        let mut ex_at = std::collections::HashSet::new();
        let mut ex_day = std::collections::HashSet::new();
        for x in &ev.exdates {
            if x.date_only { ex_day.insert(x.wall.div_euclid(86400)); } else { ex_at.insert(cx.inst(&in_zone(x, &start.tz))); }
        }
        for r in &ev.exrules {
            let Some(r) = parse_rule(r, None) else { continue };
            for t in expand(cx, &r, start, gen_from - span, gen_to, cancel)? { ex_at.insert(cx.inst(&Dt { wall: t, ..start.clone() })); }
        }
        Some(keyed.into_iter().filter(|(i, o)| !ex_at.contains(i) && !ex_day.contains(&o.start.wall.div_euclid(86400))).map(|(_, o)| o).collect())
    }

    /// Roughly how long the event lasts (wall seconds), so a long one that began before the window still counts.
    fn nominal_span(ev: &Ev, start: &Dt) -> i64 {
        if let Some(d) = ev.duration { return (d.days * 86400 + d.secs).max(0); }
        if let Some(e) = &ev.end { return (e.wall - start.wall).max(0) + 86400; }
        86400
    }

    fn convert(cx: &mut Ctx, ev: &Ev, start: &Dt, o: &Occ, title: &str, index: usize) -> CalEvent {
        let s = &o.start;
        if s.date_only {
            // All day: the dates are the same everywhere, so no time zone conversion.
            let sd = s.wall.div_euclid(86400);
            let end_wall = match &o.end {
                Some(RdEnd::At(e)) => e.wall,
                Some(RdEnd::For(d)) => s.wall + d.days * 86400 + d.secs,
                None => match (&ev.duration, &ev.end) {
                    (Some(d), _) => s.wall + d.days * 86400 + d.secs,
                    (None, Some(e)) => s.wall + (e.wall - start.wall),
                    (None, None) => s.wall + 86400,
                },
            };
            let mut ed = end_wall.div_euclid(86400);
            if ed <= sd { ed = sd + 1; }
            return CalEvent { title: title.to_string(), start: sd * 86400, end: ed * 86400, all_day: true, feed_index: index };
        }
        let si = cx.inst(s);
        // The end: a DURATION's days on the wall clock, then its hours exactly; a DTEND as the exact time between.
        let ei = match &o.end {
            Some(RdEnd::At(e)) => si + (cx.inst(e) - si).max(0),
            Some(RdEnd::For(d)) => cx.inst(&Dt { wall: s.wall + d.days * 86400, ..s.clone() }) + d.secs,
            None => match (&ev.duration, &ev.end) {
                (Some(d), _) => cx.inst(&Dt { wall: s.wall + d.days * 86400, ..s.clone() }) + d.secs,
                (None, Some(e)) => {
                    let e = if e.tz == Tz::Floating && !e.date_only { Dt { tz: start.tz.clone(), ..e.clone() } } else { e.clone() };
                    si + (cx.inst(&e) - cx.inst(start)).max(0)
                }
                (None, None) => si,
            },
        };
        let ls = cx.local(s);
        let floating = match &s.tz { Tz::Floating => true, Tz::Named(id) => cx.z.to_utc(id, s.wall).is_none(), Tz::Utc => false };
        let mut le = if floating { ls + (ei - si) } else { cx.z.utc_to_local(ei) };
        if le < ls { le = ls; }
        CalEvent { title: title.to_string(), start: ls, end: le, all_day: false, feed_index: index }
    }

    /// Each event under every day it covers (from today - back to today + ahead), each day sorted: all-day ones
    /// first, then by start, end and title.
    pub fn by_day(all: Vec<CalEvent>, today: i64, back: i64, ahead: i64) -> HashMap<i64, Vec<CalEvent>> {
        let (first, last) = (today - back, today + ahead);
        let mut map: HashMap<i64, Vec<CalEvent>> = HashMap::new();
        for e in all {
            let mut d0 = e.start.div_euclid(86400);
            // The end is exclusive: an event to midnight doesn't show on the next day.
            let end_last = if e.end > e.start { e.end - 1 } else { e.start };
            let mut d1 = end_last.div_euclid(86400);
            if d0 < first { d0 = first; }
            if d1 > last { d1 = last; }
            let mut d = d0;
            while d <= d1 { map.entry(d).or_default().push(e.clone()); d += 1; }
        }
        for list in map.values_mut() {
            list.sort_by(|a, b| {
                b.all_day.cmp(&a.all_day)
                    .then(a.start.cmp(&b.start))
                    .then(a.end.cmp(&b.end))
                    .then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase()))
            });
        }
        map
    }
}
// ── ics end
