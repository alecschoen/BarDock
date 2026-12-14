//! The weather (Weather.cs): the forecast from Open-Meteo (free, no key, data CC BY 4.0), fetched when started and
//! every 30 minutes, sooner again after a failure; the bar's pill (a small icon and the temperature); the words and
//! pictures for a WMO weather code; and finding a place by name for Settings. Nothing runs until `apply` finds
//! weather on with a place chosen, so with weather off it costs nothing. The card that opens from the pill is in
//! weather_card.rs.
//!
//! Everything here lives on the UI thread; a fetch runs on a worker thread and hands its result back with `rt::post`.
#![allow(dead_code)] // the API other parts call (Settings' place search, the bar's tooltip)

use std::cell::RefCell;
use std::rc::Rc;
use std::time::SystemTime;

use serde_json::Value;

use crate::gfx::{Canvas, Gfx, Text, TextStyle};
use crate::theme::Theme;
use crate::win::{CoInitializeEx, GetLocalTime, GetSystemMetrics};

#[allow(unused_imports)]
pub use super::weather_card::{card_open, on_card_closed, toggle_card};

// ───────────────────────── what a forecast is ─────────────────────────

/// A day (the place's own calendar).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Date { pub year: i32, pub month: u32, pub day: u32 }

impl Date {
    /// 0 = Sunday … 6 = Saturday.
    pub fn weekday(&self) -> u32 {
        // Sakamoto's method.
        const T: [i32; 12] = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
        let mut y = self.year;
        if self.month < 3 { y -= 1; }
        ((y + y / 4 - y / 100 + y / 400 + T[(self.month as usize + 11) % 12] + self.day as i32).rem_euclid(7)) as u32
    }

    /// "ddd": the day's short name.
    pub fn short_name(&self) -> &'static str { ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"][self.weekday() as usize] }

    fn parse(s: &str) -> Option<Date> {
        let b = s.as_bytes();
        if b.len() != 10 || b[4] != b'-' || b[7] != b'-' { return None; }
        let (y, m, d) = (s[0..4].parse().ok()?, s[5..7].parse().ok()?, s[8..10].parse().ok()?);
        if !(1..=12).contains(&m) || !(1..=31).contains(&d) { return None; }
        Some(Date { year: y, month: m, day: d })
    }
}

/// A moment in the place's own time (Open-Meteo's `timezone=auto`), to the minute.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct When { pub date: Date, pub hour: u32, pub minute: u32 }

impl When {
    /// This PC's clock now.
    pub fn local_now() -> When {
        let t = GetLocalTime();
        When { date: Date { year: t.wYear as i32, month: t.wMonth as u32, day: t.wDay as u32 }, hour: t.wHour as u32, minute: t.wMinute as u32 }
    }

    /// "yyyy-MM-ddTHH:mm" or "yyyy-MM-ddTHH:mm:ss"; anything else is now (as ParseTime).
    fn parse(s: Option<&str>) -> When {
        let p = |s: &str| -> Option<When> {
            if s.len() != 16 && s.len() != 19 { return None; }
            let b = s.as_bytes();
            if b[10] != b'T' || b[13] != b':' || (s.len() == 19 && b[16] != b':') { return None; }
            let date = Date::parse(&s[0..10])?;
            let (hour, minute): (u32, u32) = (s[11..13].parse().ok()?, s[14..16].parse().ok()?);
            if s.len() == 19 { let _: u32 = s[17..19].parse().ok()?; }
            (hour < 24 && minute < 60).then_some(When { date, hour, minute })
        };
        s.and_then(p).unwrap_or_else(When::local_now)
    }

    /// "HH" with a 24-hour clock, else "h tt" ("3 PM").
    pub fn hour_label(&self, use24: bool) -> String {
        if use24 { format!("{:02}", self.hour) } else { format!("{} {}", h12(self.hour), ampm(self.hour)) }
    }

    /// "HH:mm" with a 24-hour clock, else "h:mm tt" ("3:05 PM").
    pub fn time_label(&self, use24: bool) -> String {
        if use24 { format!("{:02}:{:02}", self.hour, self.minute) } else { format!("{}:{:02} {}", h12(self.hour), self.minute, ampm(self.hour)) }
    }
}

fn h12(h: u32) -> u32 { if h % 12 == 0 { 12 } else { h % 12 } }
fn ampm(h: u32) -> &'static str { if h < 12 { "AM" } else { "PM" } }

/// A place found by name, for the city picker.
#[derive(Clone, Debug, PartialEq)]
pub struct Place { pub name: String, pub admin1: Option<String>, pub country: Option<String>, pub lat: f64, pub lon: f64 }

impl Place {
    /// "Amsterdam, North Holland, Netherlands": many places share a name, so show where it is.
    pub fn label(&self) -> String {
        let mut parts = vec![self.name.clone()];
        if let Some(a) = self.admin1.as_ref().filter(|a| !a.trim().is_empty() && **a != self.name) { parts.push(a.clone()); }
        if let Some(c) = self.country.as_ref().filter(|c| !c.trim().is_empty()) { parts.push(c.clone()); }
        parts.join(", ")
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct HourForecast { pub time: When, pub temp: f64, pub code: i32, pub is_day: bool }

#[derive(Clone, Debug, PartialEq)]
pub struct DayForecast { pub date: Date, pub hi: f64, pub lo: f64, pub code: i32 }

/// The weather as last fetched: now, the next hours and the next days.
#[derive(Clone, Debug)]
pub struct WeatherNow {
    pub temp: f64,
    pub code: i32,
    pub is_day: bool,
    pub today_hi: f64,
    pub today_lo: f64,
    pub hours: Vec<HourForecast>,
    pub days: Vec<DayForecast>,
    /// When BarDock fetched it (this PC's clock), and that moment on this PC's clock face (for "updated 15:05").
    pub fetched: SystemTime,
    pub fetched_local: When,
    /// The place, units and position it is for, so a changed setting doesn't show old numbers.
    pub key: String,
}

// ───────────────────────── the service ─────────────────────────

const EVERY_MS: u32 = 30 * 60 * 1000;
/// After a failure (no network yet after start or sleep), try again sooner, then back off.
const RETRY_MS: [u32; 4] = [60_000, 120_000, 300_000, 600_000];

struct Svc {
    running: bool,
    /// The settings it was started for (place, position, unit): `apply` starts it afresh when they change.
    started: String,
    /// Bumped on every start and stop, so a fetch or a timer from an earlier run is ignored.
    run: u64,
    timer: usize,
    interval_ms: u32,
    failures: usize,
    busy: bool,
    again: bool,
    last_error: Option<String>,
    current: Option<Rc<WeatherNow>>,
}

thread_local! {
    static SVC: RefCell<Svc> = const { RefCell::new(Svc {
        running: false, started: String::new(), run: 0, timer: 0, interval_ms: EVERY_MS, failures: 0, busy: false, again: false,
        last_error: None, current: None,
    }) };
    static LISTENERS: RefCell<Vec<(u64, Rc<dyn Fn()>)>> = const { RefCell::new(Vec::new()) };
    static NEXT_ID: std::cell::Cell<u64> = const { std::cell::Cell::new(1) };
}

/// Start, stop or restart the forecast to match the settings (Hub.ApplyExtras): on while weather is on and a place is
/// chosen; started afresh when the place or the unit changed.
pub fn apply() {
    let s = crate::ui::settings();
    let on = s.weather && s.weather_lat.is_some() && s.weather_lon.is_some();
    let want = format!("{}|{:?}|{:?}|{}", s.weather_place, s.weather_lat, s.weather_lon, s.weather_unit);
    let (running, same) = SVC.with(|v| { let v = v.borrow(); (v.running, v.started == want) });
    if running && (!on || !same) { stop(); }
    if on && !(running && same) { start(want); }
}

/// The latest forecast for the chosen place, or None while there is none (weather off, no place, not fetched yet).
pub fn now() -> Option<Rc<WeatherNow>> { SVC.with(|v| v.borrow().current.clone()) }

/// Called on the UI thread whenever `now` changes (a new forecast, or the old one put away).
pub fn on_change(f: impl Fn() + 'static) { subscribe(f); }

/// The last fetch failed (offline, or Open-Meteo didn't answer).
pub fn failing() -> bool { SVC.with(|v| v.borrow().failures > 0) }

/// Running (weather on, with a place).
pub fn running() -> bool { SVC.with(|v| v.borrow().running) }

/// Which run of the service this is (changes on every start and stop).
pub(super) fn run_id() -> u64 { SVC.with(|v| v.borrow().run) }

pub(super) fn subscribe(f: impl Fn() + 'static) -> u64 {
    let id = NEXT_ID.with(|n| { let id = n.get(); n.set(id + 1); id });
    LISTENERS.with(|l| l.borrow_mut().push((id, Rc::new(f))));
    id
}

pub(super) fn unsubscribe(id: u64) { LISTENERS.with(|l| l.borrow_mut().retain(|x| x.0 != id)); }

fn raise() {
    let all: Vec<Rc<dyn Fn()>> = LISTENERS.with(|l| l.borrow().iter().map(|x| x.1.clone()).collect());
    for f in all { f(); }
}

fn start(key: String) {
    SVC.with(|v| {
        let mut v = v.borrow_mut();
        v.running = true;
        v.started = key;
        v.run += 1;
        v.interval_ms = EVERY_MS;
        v.failures = 0;
        v.busy = false;
        v.again = false;
        v.last_error = None;
        arm(&mut v);
    });
    refresh();
}

fn stop() {
    let had = SVC.with(|v| {
        let mut v = v.borrow_mut();
        crate::ui::cancel_after(v.timer);
        v.timer = 0;
        v.running = false;
        v.run += 1;
        v.busy = false;
        v.again = false;
        v.failures = 0;
        v.current.take().is_some()
    });
    if had { raise(); }
}

/// (Re)start the countdown to the next fetch (a DispatcherTimer: repeats at its interval).
fn arm(v: &mut Svc) {
    crate::ui::cancel_after(v.timer);
    let run = v.run;
    v.timer = crate::ui::after(v.interval_ms, move || {
        let go = SVC.with(|v| {
            let mut v = v.borrow_mut();
            if !v.running || v.run != run { return false; }
            arm(&mut v);
            true
        });
        if go { refresh(); }
    });
}

fn key_of(s: &crate::settings::Settings) -> String { format!("{:?}|{:?}|{}", s.weather_lat, s.weather_lon, s.weather_unit) }

/// Fetch now (also after the place or the units changed in Settings).
pub fn refresh() {
    let s = crate::ui::settings();
    let key = key_of(&s);
    let mut hide = false;
    let job = SVC.with(|v| {
        let mut v = v.borrow_mut();
        if !v.running { return None; }
        if v.current.as_ref().map(|c| c.key != key).unwrap_or(false) {
            // Another place or unit: the old numbers would be wrong, so hide them until the new ones arrive.
            v.current = None;
            hide = true;
        }
        let (Some(lat), Some(lon)) = (s.weather_lat, s.weather_lon) else { return None };
        if v.busy { v.again = true; return None; }
        v.busy = true;
        Some((lat, lon, s.weather_unit.eq_ignore_ascii_case("f"), key.clone(), v.run))
    });
    if hide { raise(); }
    let Some((lat, lon, f, key, run)) = job else { return };
    std::thread::spawn(move || {
        let r = fetch(lat, lon, f, &key);
        super::rt::post(move || done(run, r));
    });
}

fn done(run: u64, r: Result<WeatherNow, String>) {
    let mut fire = false;
    let again = SVC.with(|v| {
        let mut v = v.borrow_mut();
        if v.run != run { return false; }
        v.busy = false;
        if !v.running { return false; }
        let key = key_of(&crate::ui::settings());
        match r {
            Ok(now) if now.key == key => {
                v.failures = 0;
                v.last_error = None;
                v.interval_ms = EVERY_MS;
                v.current = Some(Rc::new(now));
                fire = true;
            }
            Ok(_) => {}
            Err(msg) => {
                // Log each kind of failure once, not every half hour while offline.
                if v.last_error.as_deref() != Some(msg.as_str()) { crate::log(&format!("weather: {msg}")); v.last_error = Some(msg); }
                // Keep the last good forecast; try again a little sooner.
                v.interval_ms = RETRY_MS[v.failures.min(RETRY_MS.len() - 1)];
                v.failures += 1;
            }
        }
        arm(&mut v);
        std::mem::take(&mut v.again)
    });
    if fire { raise(); }
    if again { refresh(); }
}

/// "0.####" (invariant): up to four decimals, no trailing zeros.
fn num4(v: f64) -> String {
    let s = format!("{:.4}", v);
    let s = if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s };
    if s == "-0" { "0".into() } else { s }
}

fn fetch(lat: f64, lon: f64, fahrenheit: bool, key: &str) -> Result<WeatherNow, String> {
    let url = format!(
        "https://api.open-meteo.com/v1/forecast?latitude={}&longitude={}&current=temperature_2m,weather_code,is_day\
         &hourly=temperature_2m,weather_code,is_day&daily=weather_code,temperature_2m_max,temperature_2m_min\
         &timezone=auto&forecast_days=6{}",
        num4(lat), num4(lon), if fahrenheit { "&temperature_unit=fahrenheit" } else { "" });
    let resp = super::http::send(&super::http::Request { method: "GET", url: &url, timeout_s: 10, ..Default::default() })
        .map_err(|e| if e.to_ascii_lowercase().contains("timed out") || e.contains("12002") { "timed out".to_string() } else { e })?;
    if !resp.ok() { return Err(format!("HttpRequestException: status {}", resp.status)); }
    let root: Value = serde_json::from_slice(&resp.body).map_err(|e| format!("JsonException: {e}"))?;
    parse(&root, key)
}

fn num(v: Option<&Value>) -> Option<f64> { v.and_then(Value::as_f64) }

fn prop<'a>(v: &'a Value, k: &str) -> Result<&'a Value, String> { v.get(k).ok_or_else(|| format!("KeyNotFoundException: {k}")) }

fn arr<'a>(v: &'a Value, k: &str) -> Result<&'a Vec<Value>, String> {
    prop(v, k)?.as_array().ok_or_else(|| format!("InvalidOperationException: {k} isn't a list"))
}

fn parse(root: &Value, key: &str) -> Result<WeatherNow, String> {
    let cur = prop(root, "current")?;
    let now_there = When::parse(prop(cur, "time")?.as_str());

    let hourly = prop(root, "hourly")?;
    let (h_times, h_temps, h_codes) = (arr(hourly, "time")?, arr(hourly, "temperature_2m")?, arr(hourly, "weather_code")?);
    let h_day = hourly.get("is_day").and_then(Value::as_array);
    let mut hours = Vec::new();
    for i in 0..h_times.len() {
        if hours.len() >= 6 { break; }
        let t = When::parse(h_times[i].as_str());
        if t <= now_there { continue; } // the next six whole hours from now
        let Some(temp) = num(h_temps.get(i)) else { continue };
        let day = match h_day { Some(d) => num(d.get(i)).unwrap_or(1.0) != 0.0, None => true };
        hours.push(HourForecast { time: t, temp, code: num(h_codes.get(i)).unwrap_or(0.0) as i32, is_day: day });
    }

    let daily = prop(root, "daily")?;
    let (d_times, d_max, d_min, d_codes) = (arr(daily, "time")?, arr(daily, "temperature_2m_max")?, arr(daily, "temperature_2m_min")?, arr(daily, "weather_code")?);
    let today = now_there.date;
    let mut days = Vec::new();
    for i in 0..d_times.len() {
        if days.len() >= 5 { break; }
        let Some(d) = d_times[i].as_str().and_then(Date::parse) else { continue };
        if d < today { continue; }
        let (Some(hi), Some(lo)) = (num(d_max.get(i)), num(d_min.get(i))) else { continue };
        days.push(DayForecast { date: d, hi, lo, code: num(d_codes.get(i)).unwrap_or(0.0) as i32 });
    }

    let temp0 = num(cur.get("temperature_2m")).unwrap_or(0.0);
    let first = days.first().cloned();
    Ok(WeatherNow {
        temp: temp0,
        code: num(cur.get("weather_code")).unwrap_or(0.0) as i32,
        is_day: num(cur.get("is_day")).unwrap_or(1.0) != 0.0,
        today_hi: first.as_ref().map(|d| d.hi).unwrap_or(temp0),
        today_lo: first.as_ref().map(|d| d.lo).unwrap_or(temp0),
        hours,
        days,
        fetched: SystemTime::now(),
        fetched_local: When::local_now(),
        key: key.to_string(),
    })
}

// ───────────────────────── finding a place ─────────────────────────

/// Uri.EscapeDataString: everything but the unreserved characters, as UTF-8 percent escapes.
fn escape(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') { out.push(b as char); } else { out.push_str(&format!("%{b:02X}")); }
    }
    out
}

/// Up to five places with this name (Open-Meteo's geocoding), named in `lang` (the UI language's two letters,
/// CultureInfo.CurrentUICulture.TwoLetterISOLanguageName; anything not two letters is "en"). Empty when none; Err when
/// offline. Blocking: call it from a worker thread.
pub fn search_places(name: &str, lang: &str) -> Result<Vec<Place>, String> {
    let mut list = Vec::new();
    let name = name.trim();
    if name.chars().count() < 2 { return Ok(list); }
    let lang = if lang.chars().count() == 2 { lang } else { "en" };
    let url = format!("https://geocoding-api.open-meteo.com/v1/search?name={}&count=5&language={}&format=json", escape(name), lang);
    let resp = super::http::send(&super::http::Request { method: "GET", url: &url, timeout_s: 10, ..Default::default() })?;
    if !resp.ok() { return Err(format!("status {}", resp.status)); }
    let root: Value = serde_json::from_slice(&resp.body).map_err(|e| e.to_string())?;
    let Some(results) = root.get("results").and_then(Value::as_array) else { return Ok(list) };
    let s = |r: &Value, k: &str| r.get(k).and_then(Value::as_str).map(str::to_string);
    let round4 = |v: f64| (v * 10000.0).round_ties_even() / 10000.0;
    for r in results {
        if list.len() >= 5 { break; }
        let (Some(la), Some(lo)) = (r.get("latitude").and_then(Value::as_f64), r.get("longitude").and_then(Value::as_f64)) else { continue };
        list.push(Place { name: s(r, "name").unwrap_or_else(|| name.to_string()), admin1: s(r, "admin1"), country: s(r, "country"), lat: round4(la), lon: round4(lo) });
    }
    Ok(list)
}

/// Where this PC is (Windows' location service), to two decimals; None when location is off or not allowed.
/// Blocking (up to about 15 s): call it from a worker thread.
pub fn current_location() -> Option<(f64, f64)> {
    use windows::Devices::Geolocation::*;
    use windows::Foundation::TimeSpan;
    let _ = CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
    let r = (|| -> windows::core::Result<Option<(f64, f64)>> {
        if Geolocator::RequestAccessAsync()?.get()? != GeolocationAccessStatus::Allowed { return Ok(None); }
        let g = Geolocator::new()?;
        g.SetDesiredAccuracy(PositionAccuracy::Default)?;
        let pos = g.GetGeopositionAsyncWithAgeAndTimeout(TimeSpan { Duration: 10 * 60 * 10_000_000 }, TimeSpan { Duration: 15 * 10_000_000 })?.get()?;
        let p = pos.Coordinate()?.Point()?.Position()?;
        Ok(Some(((p.Latitude * 100.0).round() / 100.0, (p.Longitude * 100.0).round() / 100.0)))
    })();
    r.unwrap_or_else(|e| { crate::log(&format!("weather location: {e}")); None })
}

// ───────────────────────── words and pictures ─────────────────────────

/// A short name for a WMO weather code.
pub fn describe(code: i32) -> &'static str {
    match code {
        0 => "Clear",
        1 => "Mostly clear",
        2 => "Partly cloudy",
        3 => "Cloudy",
        45 | 48 => "Fog",
        51 | 53 | 55 => "Drizzle",
        56 | 57 => "Freezing drizzle",
        61 => "Light rain",
        63 => "Rain",
        65 => "Heavy rain",
        66 | 67 => "Freezing rain",
        71 => "Light snow",
        73 => "Snow",
        75 => "Heavy snow",
        77 => "Snow grains",
        80 | 81 => "Showers",
        82 => "Heavy showers",
        85 | 86 => "Snow showers",
        95 => "Thunderstorm",
        96 | 99 => "Thunderstorm, hail",
        _ => "—",
    }
}

// 24×24 line drawings: Lucide 1.91's weather set.
pub const SUN_ICON: &str = "M8 12A4 4 0 1 0 16 12A4 4 0 1 0 8 12ZM12 2L12 4M12 20L12 22M4.93 4.93L6.34 6.34M17.66 17.66L19.07 19.07M2 12L4 12M20 12L22 12M6.34 17.66L4.93 19.07M19.07 4.93L17.66 6.34";
pub const MOON_ICON: &str = "M20.985 12.486A9 9 0 1 1 11.512 3.014C11.917 2.992 12.129 3.474 11.914 3.817A6 6 0 0 0 20.182 12.085C20.526 11.87 21.007 12.081 20.985 12.486";
pub const CLOUD_ICON: &str = "M17.5 19L9 19A7 7 0 1 1 15.71 10L17.5 10A4.5 4.5 0 1 1 17.5 19";
pub const SUN_CLOUD_ICON: &str = "M12 2L12 4M4.93 4.93L6.34 6.34M20 12L22 12M19.07 4.93L17.66 6.34M15.947 12.65A4 4 0 0 0 10.022 8.522M13 22L7 22A5 5 0 1 1 11.9 16L13 16A3 3 0 0 1 13 22";
pub const MOON_CLOUD_ICON: &str = "M13 16A3 3 0 0 1 13 22L7 22A5 5 0 1 1 11.9 16ZM18.376 14.512A6 6 0 0 0 21.837 10.385C21.985 9.76 21.178 9.415 20.589 9.671A4 4 0 0 1 15.33 4.411C15.585 3.822 15.24 3.016 14.614 3.163A6 6 0 0 0 10.02 8.523";
pub const RAIN_ICON: &str = "M4 14.899A7 7 0 1 1 15.71 8L17.5 8A4.5 4.5 0 0 1 20 16.242M16 14L16 20M8 14L8 20M12 16L12 22";
pub const SNOW_ICON: &str = "M4 14.899A7 7 0 1 1 15.71 8L17.5 8A4.5 4.5 0 0 1 20 16.242M8 15L8.01 15M8 19L8.01 19M12 17L12.01 17M12 21L12.01 21M16 15L16.01 15M16 19L16.01 19";
pub const FOG_ICON: &str = "M4 14.899A7 7 0 1 1 15.71 8L17.5 8A4.5 4.5 0 0 1 20 16.242M16 17L7 17M17 21L9 21";
pub const STORM_ICON: &str = "M6 16.326A7 7 0 1 1 15.71 8L17.5 8A4.5 4.5 0 0 1 18 16.973M13 12L10 17L14 17L11 22";

/// The line drawing for a WMO weather code; clear and partly cloudy show a moon at night.
pub fn icon_for(code: i32, is_day: bool) -> &'static str {
    match code {
        0 | 1 => if is_day { SUN_ICON } else { MOON_ICON },
        2 => if is_day { SUN_CLOUD_ICON } else { MOON_CLOUD_ICON },
        3 => CLOUD_ICON,
        45 | 48 => FOG_ICON,
        51..=67 => RAIN_ICON,
        80..=82 => RAIN_ICON,
        71..=77 => SNOW_ICON,
        85 | 86 => SNOW_ICON,
        95.. => STORM_ICON,
        _ => CLOUD_ICON,
    }
}

/// "7°": rounded (half away from zero), in the units the forecast was fetched in.
pub fn deg(t: f64) -> String { format!("{}°", t.round() as i64) }

// ───────────────────────── in the bar ─────────────────────────

/// The pill's height (Ui.Button's 24); the bar centres it.
pub fn pill_height() -> f32 { 24.0 }

/// The room the bar leaves after the pill, before the Control Center button (its Margin's right; none while hidden).
pub const PILL_MARGIN_RIGHT: f32 = 4.0;

thread_local! {
    static PILL_TEXT: RefCell<Option<(String, u32, Text)>> = const { RefCell::new(None) };
}

/// The temperature as the bar draws it: 12 pt Segoe UI Variable Text, Display mode at `ppd`.
fn pill_text(g: &Gfx, ppd: f32, s: &str) -> Text {
    let k = ppd.to_bits();
    if let Some(t) = PILL_TEXT.with(|p| p.borrow().as_ref().filter(|p| p.0 == s && p.1 == k).map(|p| p.2.clone())) { return t; }
    let t = g.text_with(s, &TextStyle { size: 12.0, classic: true, ppd, ..Default::default() });
    PILL_TEXT.with(|p| *p.borrow_mut() = Some((s.to_string(), k, t.clone())));
    t
}

fn ceil_px(v: f32, ppd: f32) -> f32 { (v * ppd).ceil() / ppd }
fn round_px(v: f32, ppd: f32) -> f32 { ((v * ppd) as f64).round_ties_even() as f32 / ppd }

/// The pill's width (DIPs): 6 + the 16 px icon + 4 + the temperature + 6. 0 while there's no forecast: the C# pill is
/// collapsed then (no room taken, its margin neither) until the first forecast arrives.
pub fn pill_width(g: &Gfx, ppd: f32) -> f32 {
    let Some(w) = now() else { return 0.0 };
    let t = pill_text(g, ppd, &deg(w.temp));
    6.0 + 16.0 + 4.0 + ceil_px(t.width, ppd) + 6.0
}

/// Draw the pill with its top-left at (x, y) (DIPs): the weather's icon and the temperature, with Ui.Button's soft
/// highlight (the text colour at 13%, fully rounded) while hovered. Nothing while there's no forecast.
pub fn draw_pill(c: &Canvas, g: &Gfx, ppd: f32, x: f32, y: f32, hover: bool) {
    let Some(w) = now() else { return };
    let t = crate::ui::theme();
    let text = pill_text(g, ppd, &deg(w.temp));
    let width = 6.0 + 16.0 + 4.0 + ceil_px(text.width, ppd) + 6.0;
    let h = pill_height();
    if hover { c.fill_round(x, y, width, h, h / 2.0, Theme::with_alpha(t.fg, 0.13)); }
    // The row (icon, then the text 4 to its right) is centred in the button; each is centred in the row.
    let th = round_px(text.height, ppd);
    let row_h = th.max(16.0);
    let row_y = y + round_px((h - row_h) / 2.0, ppd);
    c.line_icon(icon_for(w.code, w.is_day), x + 6.0, row_y + round_px((row_h - 16.0) / 2.0, ppd), 16.0, 1.6, t.fg);
    c.text(&text, x + 6.0 + 16.0 + 4.0, row_y + round_px((row_h - th) / 2.0, ppd), t.fg);
}

/// The pill's tooltip and accessible name ("Partly cloudy, 7°"; the name is "Weather: " and that), None while hidden.
pub fn pill_tooltip() -> Option<String> { now().map(|w| format!("{}, {}", describe(w.code), deg(w.temp))) }

// ───────────────────────── testing (BDRS_WEATHER) ─────────────────────────

/// BDRS_WEATHER=card: open the card as soon as there's a forecast (or after 3 s without one), under the bar's right
/// end as the bar would.
pub fn test_open() {
    let Ok(v) = std::env::var("BDRS_WEATHER") else { return };
    if v != "card" { return; }
    let open = || {
        if card_open() { return; }
        let sw = GetSystemMetrics(windows::Win32::UI::WindowsAndMessaging::SM_CXSCREEN);
        let k = crate::ui::scale_at(sw - 10, 10);
        let right = sw - (8.0 * k).round() as i32;
        let top = ((5.0 + 30.0 + 6.0) * k).round() as i32;
        toggle_card(right, top, k);
    };
    if now().is_some() { open(); return; }
    let id = Rc::new(std::cell::Cell::new(0u64));
    let id2 = id.clone();
    id.set(subscribe(move || if now().is_some() { unsubscribe(id2.get()); crate::ui::later(open); }));
    crate::ui::after(3000, move || if !card_open() { open(); });
}
