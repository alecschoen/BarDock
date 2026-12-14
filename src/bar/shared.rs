//! What every bar shows alike (one copy for all screens): the clock's words, the volume or brightness level the
//! island shows, the sound icon, the virtual desktops and app icons. The timers in `bar.rs` keep it current.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Instant;

use crate::gfx::Icon;
use crate::sys::Output;
use crate::theme::icons_data as ic;
use crate::win::GetLocalTime;

#[derive(Clone, Default)]
pub struct Shared {
    pub time: String,
    pub date: String,
    pub long_date: String,
    pub info1: String,
    pub info2: String,
    /// When the island last started showing a level (volume or brightness).
    pub volume_shown_at: Option<Instant>,
    pub music_seen_at: Option<Instant>,
    /// The level the island shows is the screen's brightness (not the volume).
    pub level_bright: bool,
    pub bright: i32,
    /// The volume as last read: -2 before the first read, -1 with no output.
    pub vol: i32,
    pub muted: bool,
    pub output: Output,
    pub output_device: Option<String>,
    pub desks: Vec<String>,
    pub desk: usize,
}

thread_local! {
    static S: RefCell<Shared> = RefCell::new(Shared { vol: -2, ..Default::default() });
    static VOLUME: RefCell<crate::audio::Volume> = RefCell::new(crate::audio::Volume::new());
    static ICONS: RefCell<HashMap<String, Option<Rc<Icon>>>> = RefCell::new(HashMap::new());
    static LEAKED: RefCell<HashMap<String, &'static str>> = RefCell::new(HashMap::new());
}

pub fn get() -> Shared { S.with(|s| s.borrow().clone()) }
pub fn set(f: impl FnOnce(&mut Shared)) { S.with(|s| f(&mut s.borrow_mut())) }

pub fn desktops() -> (Vec<String>, usize) { S.with(|s| { let s = s.borrow(); (s.desks.clone(), s.desk) }) }
pub fn set_desktop(i: usize) { set(|s| s.desk = i); }

/// The app's icon (32 px, drawn at 16), kept for next time.
pub fn app_icon(path: &str) -> Option<Rc<Icon>> {
    if path.is_empty() { return None; }
    if let Some(i) = ICONS.with(|m| m.borrow().get(path).cloned()) { return i; }
    let i = crate::icons::get(&crate::ui::gfx(), path, 32).map(Rc::new);
    ICONS.with(|m| { let mut m = m.borrow_mut(); if m.len() > 64 { m.clear(); } m.insert(path.to_string(), i.clone()); });
    i
}

fn leak(s: String) -> &'static str {
    LEAKED.with(|m| *m.borrow_mut().entry(s.clone()).or_insert_with(|| Box::leak(s.into_boxed_str())))
}

/// The sound icon: the device Windows plays to (struck through when silent), or a speaker (AudioOutputs.Icon).
pub fn volume_icon() -> &'static str {
    let s = get();
    let kind = if crate::ui::settings().sound_output_icon { s.output } else { Output::Speakers };
    sound_icon(kind, s.vol.max(0), s.muted)
}

pub fn sound_icon(kind: Output, level: i32, muted: bool) -> &'static str {
    let silent = muted || level <= 0;
    let device = match kind {
        Output::Headphones => Some(ic::HEADPHONES), Output::Headset => Some(ic::HEADSET), Output::Earbuds => Some(ic::EARBUDS),
        Output::BtSpeaker => Some(ic::BT_SPEAKER), Output::Screen => Some(ic::SCREEN), Output::Speakers => None,
    };
    match device {
        Some(d) if silent => leak(format!("{d}{}", ic::SLASH)),
        Some(d) => d,
        None if silent => ic::MUTE,
        None if level > 60 => ic::VOLUME_LOUD,
        None => ic::VOLUME,
    }
}

/// What the island's level row shows: icon, how full, the number.
pub fn level_display() -> (&'static str, f32, String) {
    let s = get();
    if s.level_bright { return (crate::bar::weather::SUN_ICON, s.bright as f32 / 100.0, s.bright.to_string()); }
    let v = s.vol.max(0);
    (volume_icon(), if s.muted { 0.0 } else { v as f32 / 100.0 }, if s.muted { "–".into() } else { v.to_string() })
}

/// Read the volume; true when it changed since last time (PollVolume).
pub fn poll_volume() -> bool {
    // From the sound status Windows keeps current through its volume callback (a COM read only without one).
    let snd = crate::sys::sound();
    let (v, m) = if snd.device.is_empty() { (-1, false) } else { ((snd.volume * 100.0).round() as i32, snd.muted) };
    let first = get().vol == -2;
    let changed = S.with(|s| {
        let mut s = s.borrow_mut();
        let changed = !first && (v != s.vol || m != s.muted);
        s.vol = v;
        s.muted = m;
        if changed { s.volume_shown_at = Some(Instant::now()); s.level_bright = false; }
        changed
    });
    changed
}

pub fn nudge_volume(delta: i32) {
    let v = get().vol;
    if v < 0 { return; }
    VOLUME.with(|x| x.borrow_mut().set((v + delta).clamp(0, 100)));
    if poll_volume() { crate::bar::island_changed(); }
}

/// Which output Windows plays to. True when it moved (and the island should show the level for a moment).
pub fn read_output() -> bool {
    let snd = crate::sys::sound();
    let known = get().output_device.is_some();
    if known && get().output_device.as_deref() == Some(snd.device.as_str()) { return false; }
    let moved = known;
    VOLUME.with(|x| x.borrow_mut().forget());
    set(|s| { s.output = snd.output; s.output_device = Some(snd.device.clone()); });
    if moved {
        crate::log(&format!("sound output: now {:?}", snd.output));
        let (v, m) = VOLUME.with(|x| x.borrow_mut().get());
        set(|s| { s.vol = v; s.muted = m; });
        if crate::ui::settings().sound_output_island { set(|s| { s.volume_shown_at = Some(Instant::now()); s.level_bright = false; }); return true; }
    }
    false
}

pub fn show_brightness(v: i32) {
    set(|s| { s.level_bright = true; s.bright = v.clamp(0, 100); s.volume_shown_at = Some(Instant::now()); });
}

/// The clock's words; true when they changed.
pub fn update_clock() -> bool {
    let t = GetLocalTime();
    const DAYS: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
    const MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
    let h24 = crate::ui::settings().use_24_hour;
    let time = if h24 { format!("{:02}:{:02}", t.wHour, t.wMinute) } else { format!("{}:{:02}", if t.wHour % 12 == 0 { 12 } else { t.wHour % 12 }, t.wMinute) };
    let (dn, mn) = (DAYS[t.wDayOfWeek as usize % 7], MONTHS[(t.wMonth as usize + 11) % 12]);
    let date = format!("{} {} {}", &dn[..3], t.wDay, &mn[..3]);
    let long_date = format!("{dn} {} {mn}", t.wDay);
    S.with(|s| {
        let mut s = s.borrow_mut();
        if s.time == time && s.date == date && s.long_date == long_date { return false; }
        s.time = time; s.date = date; s.long_date = long_date;
        true
    })
}

/// The idle island's right column: battery or network, and the week (UpdateStatus).
pub fn update_status() -> bool {
    let info1 = match crate::sys::battery() {
        Some(b) => format!("Battery {}%", b.percent) + if b.charging { " ⚡" } else { "" },
        None => match crate::sys::net().kind { crate::sys::Net::Wifi => "Wi-Fi connected".into(), crate::sys::Net::Wired => "Ethernet connected".into(), crate::sys::Net::Offline => "Offline".into() },
    };
    let t = GetLocalTime();
    let info2 = format!("Week {}", iso_week(t.wYear as i32, t.wMonth as u32, t.wDay as u32));
    S.with(|s| {
        let mut s = s.borrow_mut();
        if s.info1 == info1 && s.info2 == info2 { return false; }
        s.info1 = info1; s.info2 = info2;
        true
    })
}

/// The week as .NET's GetWeekOfYear(FirstFourDayWeek, Monday) counts it: week 1 holds Jan 4th, early-January days
/// before it belong to the last week of the year before, and late-December days stay in this year (53, not 1).
pub fn iso_week(y: i32, m: u32, d: u32) -> u32 {
    let doy = |y: i32, m: u32, d: u32| -> i32 {
        const CUM: [i32; 12] = [0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334];
        let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
        CUM[(m - 1) as usize] + d as i32 + (if leap && m > 2 { 1 } else { 0 }) - 1
    };
    // Weekday of Jan 1st (0 = Monday).
    let y1 = y - 1;
    let jan1 = (y1 * 365 + y1 / 4 - y1 / 100 + y1 / 400) % 7; // 0001-01-01 was a Monday
    let day = doy(y, m, d);
    let week = (day + jan1) / 7 + (if jan1 <= 3 { 1 } else { 0 });
    // Early January before week 1: the last week of the year before.
    if week == 0 { return iso_week(y - 1, 12, 31); }
    week as u32
}
