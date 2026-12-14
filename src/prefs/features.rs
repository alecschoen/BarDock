//! Features.cs: the optional features as What's new offers them, when each came and since when it's on for new
//! installs. A feature's switch does what the same switch in Settings does (here: change the setting; everything
//! that shows it rebuilds from `prefs::changed`).

use crate::settings::Settings;

/// major.minor
pub type Version = (u32, u32);

pub struct Feature {
    pub name: &'static str,
    pub blurb: &'static str,
    pub added: Version,
    pub on_since: Option<Version>,
    pub get: fn(&Settings) -> bool,
    pub set: fn(&mut Settings, bool),
}

const NEW_MODULES: [&str; 4] = ["airplane", "dnd", "media", "battery"];

const fn f(name: &'static str, blurb: &'static str, added: Version, on_since: Option<Version>, get: fn(&Settings) -> bool, set: fn(&mut Settings, bool)) -> Feature {
    Feature { name, blurb, added, on_since, get, set }
}

const V011: Version = (0, 11);
const V012: Version = (0, 12);
const V013: Version = (0, 13);
const V014: Version = (0, 14);
const V016: Version = (0, 16);
const V017: Version = (0, 17);

pub static ALL: &[Feature] = &[
    f("Notifications", "The bell lists your notifications, and new ones pop up from BarDock: in the top-right corner or out of the clock", V017, None,
        |s| s.notifications, |s, on| s.notifications = on),
    f("Sound icon shows the device", "Headphones, earbuds, a headset or a screen in place of the speaker when the sound goes there; the Control Center lists them the same way", V016, Some(V016),
        |s| s.sound_output_icon, |s, on| s.sound_output_icon = on),
    f("Show when the sound moves", "Plug in headphones or connect earbuds and the clock shows the device and its volume for a moment", V016, Some(V016),
        |s| s.sound_output_island, |s, on| s.sound_output_island = on),
    f("Menus that grow from the button", "Menus and cards open out of what you clicked and shrink back into it; Settings › Appearance › Motion also has Reduced and Off", V016, Some(V016),
        |s| crate::ui::motion::parse(&s.motion) == crate::ui::motion::Level::Full, |s, on| s.motion = if on { "full" } else { "reduced" }.into()),
    f("Battery card", "Click the battery in the bar for the charge, time left and Windows’ power mode", V014, Some(V014),
        |s| s.battery_card, |s, on| s.battery_card = on),
    f("Low power mode", "A Control Center tile that switches Windows to best power efficiency, and back", V014, Some(V014),
        |s| !s.control_center_hidden.iter().any(|x| x == "power"),
        |s, on| { s.control_center_hidden.retain(|x| x != "power"); if !on { s.control_center_hidden.push("power".into()); s.control_center_new_row.retain(|x| x != "power"); } }),
    f("Glass style", "Graphite glass (frosted white in light mode) with fine edges and rounder cards; off is the classic look", V013, Some(V013),
        |s| s.glass_look(), |s, on| s.look = if on { "glass" } else { "classic" }.into()),
    f("More in the Control Center", "Airplane mode, Do not disturb, what’s playing and the battery, in modules you can reorder or switch off in Settings", V013, Some(V013),
        |s| !NEW_MODULES.iter().any(|m| s.control_center_hidden.iter().any(|x| x == m)),
        |s, on| { s.control_center_hidden.retain(|x| !NEW_MODULES.contains(&x.as_str())); if !on { s.control_center_hidden.extend(NEW_MODULES.iter().map(|m| m.to_string())); s.control_center_new_row.retain(|x| !NEW_MODULES.contains(&x.as_str())); } }),
    f("Follow Windows’ light and dark", "The bar, dock and menus switch with Windows", (0, 10), Some(V012),
        |s| s.auto_theme(), |s, on| s.theme = if on { "auto".into() } else if s.dark() { "dark".into() } else { "light".into() }),
    f("Control Center", "Wi-Fi, Bluetooth, dark mode, night light, brightness and sound in one card; the bar’s Wi-Fi and volume icons open it", V011, Some(V012),
        |s| s.control_center, |s, on| s.control_center = on),
    f("Wi-Fi and Bluetooth lists", "Pick a network or a device right in the Control Center", V011, Some(V012),
        |s| s.control_center_lists, |s, on| s.control_center_lists = on),
    f("Search", "Apps, files, settings and sums from the magnifier in the bar, or Alt+Space", V011, Some(V012),
        |s| s.search, |s, on| s.search = on),
    f("Calendar", "Clicking the clock opens the month", V011, Some(V012),
        |s| s.calendar, |s, on| s.calendar = on),
    f("BarDock’s Start menu", "The button at the top left opens this PC, settings, recent items and power", V011, Some(V012),
        |s| s.start_button != "windows", |s, on| s.start_button = if on { "menu" } else { "windows" }.into()),
    f("File Explorer buttons", "New folder, copy path, Terminal and hidden files, while File Explorer is in front", V011, Some(V012),
        |s| s.explorer_actions, |s, on| s.explorer_actions = on),
    f("Shortcut to hide the bar", "Win+Ctrl+B hides the bar; push the mouse to the top edge to peek", V011, Some(V012),
        |s| s.bar_hide_key, |s, on| { s.bar_hide_key = on; if !on { s.bar_hidden = false; } }),
    f("Brightness in the clock", "The clock shows the screen’s brightness when it changes, like the volume", V011, Some(V012),
        |s| s.brightness_island, |s, on| s.brightness_island = on),
    f("BarDock’s volume pop-up", "The volume keys show the volume in the clock instead of Windows’ pop-up", V011, Some(V012),
        |s| s.volume_keys, |s, on| s.volume_keys = on),
    f("Badges", "Counts apps show on their dock icon, like unread mail", V011, Some(V012),
        |s| s.dock_badges, |s, on| s.dock_badges = on),
    f("Progress bars", "A bar on the dock icon while an app downloads or copies", V011, Some(V012),
        |s| s.dock_progress, |s, on| s.dock_progress = on),
    f("Bounce when an app needs you", "Its dock icon hops 3 times when it asks for attention", V011, Some(V012),
        |s| s.dock_bounce, |s, on| s.dock_bounce = on),
    f("Attention dot", "Then an orange dot stays until you open the app", V011, Some(V012),
        |s| s.dock_attention_dot, |s, on| s.dock_attention_dot = on),
    f("Recent apps", "The last 3 apps you closed, after a divider in the dock", V011, Some(V012),
        |s| s.dock_recent, |s, on| { s.dock_recent = on; if !on { s.recent_apps.clear(); } }),
];

/// This build's version, major.minor.
pub fn current() -> Version { (super::app::VERSION.0, super::app::VERSION.1) }

pub fn show(v: Version) -> String { format!("{}.{}", v.0, v.1) }

/// Features.Parse: "0.14" or "0.14.2" → (0, 14).
pub fn parse(text: &str) -> Option<Version> {
    let mut it = text.trim().split('.');
    let a = it.next()?.parse().ok()?;
    let b = it.next()?.parse().ok()?;
    if it.any(|p| p.parse::<u32>().is_err()) { return None; }
    Some((a, b))
}

/// What to offer someone coming from `from`: the indexes (into ALL) of features added since, and of features
/// turned on for new installs since that are off here.
pub fn since(from: Version, s: &Settings) -> (Vec<usize>, Vec<usize>) {
    let cur = current();
    let added = (0..ALL.len()).filter(|&i| ALL[i].added > from && ALL[i].added <= cur).collect();
    let now_on = (0..ALL.len())
        .filter(|&i| { let f = &ALL[i]; f.added <= from && f.on_since.is_some_and(|v| v > from && v <= cur) && !(f.get)(s) })
        .collect();
    (added, now_on)
}

/// Everything this version added or turned on, whatever its state (Settings › General › What's new).
pub fn in_this_version() -> (Vec<usize>, Vec<usize>) {
    let cur = current();
    ((0..ALL.len()).filter(|&i| ALL[i].added == cur).collect(), (0..ALL.len()).filter(|&i| ALL[i].added < cur && ALL[i].on_since == Some(cur)).collect())
}
