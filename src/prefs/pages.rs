//! What each page lists (SettingsWindow.Render, SettingsExtras, SettingsControlCenter, SetupPages, WhatsNewPage),
//! and what its switches, choices and buttons do. window.rs lays the rows out and draws them.

use crate::settings::Settings;

use super::features;

pub type Opts = &'static [(&'static str, &'static str)];

/// A row's control, on its right.
pub enum Ctl {
    Toggle(bool),
    Seg(Opts, String),
    Button(String),
    Swatches,
    Size,
    Dropdown(Opts, String),
    Hotkey(String),
    /// A text box (WPF's TextBox; `secret`: a PasswordBox); `example`, if not empty, is its tooltip ("e.g. …").
    Field { value: String, example: &'static str, secret: bool },
    Nothing,
}

pub struct Row { pub label: String, pub note: Option<String>, pub ctl: Ctl, pub key: String }

pub enum Item {
    Row(Row),
    /// What's new's group captions.
    Caption(String),
    /// The dock's apps (drag to reorder).
    Apps,
    /// The dock's stacks.
    Stacks,
    /// Control Center's modules (indented).
    Cc,
    /// The calendar's links (indented).
    Calendar,
    /// The weather's place (indented).
    Weather,
}

pub struct Section { pub id: &'static str, pub name: &'static str, pub blurb: &'static str, pub icon: &'static str, pub fill: Option<&'static str> }

const FRAME: &str = "M5.5 4h13A2.5 2.5 0 0 1 21 6.5v11a2.5 2.5 0 0 1-2.5 2.5h-13A2.5 2.5 0 0 1 3 17.5v-11A2.5 2.5 0 0 1 5.5 4z";

pub static SECTIONS: [Section; 6] = [
    Section { id: "general", name: "General", blurb: "How BarDock starts and what it takes over from Windows.", icon: crate::ui::menu::icons::GEAR, fill: None },
    Section { id: "look", name: "Appearance", blurb: "Colours, glass and motion for the bar, the dock and their menus.",
        icon: "M12 22A1 1 0 0 1 12 2A10 9 0 0 1 22 11A5 5 0 0 1 17 16L14.75 16A1.75 1.75 0 0 0 13.35 18.8L13.65 19.2A1.75 1.75 0 0 1 12.25 22Z",
        // Icons.Dot(7.5, 11, 1.2) + Dot(10, 7, 1.2) + Dot(14.5, 7, 1.2) + Dot(17.2, 10.6, 1.2)
        fill: Some("M12 6.5A1.5 1.5 0 1 0 15 6.5A1.5 1.5 0 1 0 12 6.5ZM16 10.5A1.5 1.5 0 1 0 19 10.5A1.5 1.5 0 1 0 16 10.5ZM5 12.5A1.5 1.5 0 1 0 8 12.5A1.5 1.5 0 1 0 5 12.5ZM7 7.5A1.5 1.5 0 1 0 10 7.5A1.5 1.5 0 1 0 7 7.5Z") },
    Section { id: "bar", name: "Top bar", blurb: "The strip across the top of the screen.", icon: FRAME, fill: Some("M5.5 4h13A2.5 2.5 0 0 1 21 6.5V9H3V6.5A2.5 2.5 0 0 1 5.5 4z") },
    Section { id: "dock", name: "Dock", blurb: "The row of apps along the bottom of the screen.", icon: FRAME, fill: Some("M8.25 14h7.5a1.75 1.75 0 0 1 0 3.5h-7.5a1.75 1.75 0 0 1 0-3.5z") },
    Section { id: "tray", name: "Background apps", blurb: "Tray icons, in the bar and in the Background apps card.",
        icon: "M5 3L19 3A2 2 0 0 1 21 5L21 19A2 2 0 0 1 19 21L5 21A2 2 0 0 1 3 19L3 5A2 2 0 0 1 5 3ZM3 15L21 15M9 10L12 7L15 10",
        // Icons.Dot(8, 16.5, 1) + Dot(12, 16.5, 1) + Dot(16, 16.5, 1)
        fill: None },
    Section { id: "screens", name: "Screens & corners", blurb: "Which screens get the bar and the dock, and what the screen’s corners do.",
        icon: "M4.5 4h15a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2h-15a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2zM9 21h6M12 17v4M5.5 10V7h3M18.5 11v3h-3", fill: None },
];

pub static ACCENTS: [(&str, &str); 6] = [
    ("#3B82F6", "Blue"), ("#7C3AED", "Purple"), ("#DB2777", "Pink"), ("#EA580C", "Orange"), ("#16A34A", "Green"), ("#64748B", "Graphite"),
];

pub static STEPS: [(&str, &str); 6] = [
    ("Welcome", "BarDock puts a bar across the top of the screen and a dock along the bottom. A few choices, one page at a time; all of them are in Settings later too."),
    ("Look", "Colours and glass for the bar, the dock and their menus."),
    ("Top bar", "Extras for the bar at the top of the screen. Turned off, they use nothing: no timers, no network."),
    ("Dock", "What the dock shows besides your apps."),
    ("Screens", "With more than one screen: where the bar and the dock go, and what the corners do."),
    ("Done", "That’s it. Right-click the bar and choose Settings to change any of this."),
];

pub static CORNER_CHOICES: Opts = &[("none", "Nothing"), ("desktop", "Show desktop"), ("taskview", "Task view"), ("search", "Search"), ("lock", "Lock screen"), ("screenoff", "Screen off")];
pub static VIEW_OPTIONS: Opts = &[("fan", "Fan"), ("grid", "Grid"), ("list", "List")];
pub static ICON_OPTIONS: Opts = &[("folder", "Folder"), ("newest", "Newest file")];
pub static STACK_ICON_OPTIONS: Opts = &[("folder", "Folder"), ("newest", "Newest")];
pub static UNIT_OPTIONS: Opts = &[("c", "°C"), ("f", "°F")];

// ───────────────────────── Control Center's modules (ControlCenterModules.cs) ─────────────────────────

pub struct Module { pub id: &'static str, pub name: &'static str, pub blurb: &'static str, pub icon: &'static str }

pub static MODULES: [Module; 12] = [
    Module { id: "wifi", name: "Wi-Fi", blurb: "Switch it, and the networks around", icon: "M12 20L12.01 20M2 8.82A15 15 0 0 1 22 8.82M5 12.859A10 10 0 0 1 19 12.859M8.5 16.429A5 5 0 0 1 15.5 16.429" },
    Module { id: "bluetooth", name: "Bluetooth", blurb: "Switch it, and your devices", icon: "M7 7L17 17L12 22L12 2L17 7L7 17" },
    Module { id: "airplane", name: "Airplane mode", blurb: "All radios off at once", icon: "M17.8 19.2L16 11L19.5 7.5C21 6 21.5 4 21 3C20 2.5 18 3 16.5 4.5L13 8L4.8 6.2C4.3 6.1 3.9 6.3 3.7 6.7L3.4 7.2C3.2 7.7 3.3 8.2 3.7 8.5L9 12L7 15L4 15L3 16L6 18L8 21L9 20L9 17L12 15L15.5 20.3C15.8 20.7 16.3 20.8 16.8 20.6L17.3 20.4C17.7 20.1 17.9 19.7 17.8 19.2" },
    Module { id: "dnd", name: "Do not disturb", blurb: "Hold back notifications", icon: "M20.985 12.486A9 9 0 1 1 11.512 3.014C11.917 2.992 12.129 3.474 11.914 3.817A6 6 0 0 0 20.182 12.085C20.526 11.87 21.007 12.081 20.985 12.486" },
    Module { id: "dark", name: "Dark mode", blurb: "Windows’ dark or light mode", icon: "M12 3a9 9 0 1 0 0 18a9 9 0 1 0 0-18zM12 3v18" },
    Module { id: "night", name: "Night light", blurb: "Warmer colours at night", icon: "M12 3v3M4.9 7.9l2.1 2.1M19.1 7.9l-2.1 2.1M2 18h20M7 18a5 5 0 0 1 10 0" },
    Module { id: "display", name: "Display", blurb: "The screen’s brightness", icon: "M8 12A4 4 0 1 0 16 12A4 4 0 1 0 8 12ZM12 2L12 4M12 20L12 22M4.93 4.93L6.34 6.34M17.66 17.66L19.07 19.07M2 12L4 12M20 12L22 12M6.34 17.66L4.93 19.07M19.07 4.93L17.66 6.34" },
    Module { id: "sound", name: "Sound", blurb: "Volume and where sound goes", icon: crate::theme::icons_data::VOLUME_LOUD },
    Module { id: "media", name: "Now playing", blurb: "What’s playing, to pause or skip", icon: crate::theme::icons_data::MUSIC },
    Module { id: "battery", name: "Battery", blurb: "Charge and time left, on a laptop", icon: "M22 14L22 10M4 6L16 6A2 2 0 0 1 18 8L18 16A2 2 0 0 1 16 18L4 18A2 2 0 0 1 2 16L2 8A2 2 0 0 1 4 6Z" },
    Module { id: "power", name: "Low power mode", blurb: "Windows’ power mode: best power efficiency, or back to balanced", icon: "M11 20A10 10 0 0 0 21 10A25.9 25.9 0 0 0 19.96 2.719A1 1 0 0 0 18.205 2.394C15.833 5.5 13 5.5 9.8 6.1A7 7 0 0 0 11 20M2 21A5 5 0 0 1 4.911 16.456C7.613 15.212 8.351 15.24 11 13" },
    Module { id: "settings", name: "Settings", blurb: "Into Windows Settings", icon: crate::ui::menu::icons::GEAR },
];

pub fn module(id: &str) -> Option<&'static Module> { MODULES.iter().find(|m| m.id == id) }

/// Every module, in the user's order: any the saved order doesn't know go where they'd be by default.
pub fn cc_order(s: &Settings) -> Vec<String> {
    let known: Vec<&str> = MODULES.iter().map(|m| m.id).collect();
    let mut order: Vec<String> = Vec::new();
    for id in s.control_center_order.as_deref().map(|o| o.iter().map(|x| x.as_str()).collect::<Vec<_>>()).unwrap_or_else(|| known.clone()) {
        if known.contains(&id) && !order.iter().any(|x| x == id) { order.push(id.to_string()); }
    }
    for i in 0..known.len() {
        if order.iter().any(|x| x == known[i]) { continue; }
        let at = if i == 0 { 0 } else { order.iter().position(|x| x == known[i - 1]).map_or(0, |p| p + 1) };
        order.insert(at.min(order.len()), known[i].to_string());
    }
    order
}

pub fn cc_shown(s: &Settings, id: &str) -> bool { !s.control_center_hidden.iter().any(|x| x == id) }

pub fn cc_is_default(s: &Settings) -> bool {
    s.control_center_hidden.is_empty() && cc_order(s).iter().map(|x| x.as_str()).eq(MODULES.iter().map(|m| m.id)) && s.control_center_sizes.is_empty()
        && s.control_center_new_row.is_empty()
}

// ───────────────────────── the rows of each page ─────────────────────────

/// What the window shows besides the settings themselves, which some rows need.
pub struct Ctx<'a> {
    pub startup: bool,
    pub printer_test: Option<&'a str>,
    pub news: Option<(&'a [usize], &'a [usize], bool)>,
}

#[derive(Default)]
pub struct Rows(pub Vec<Item>);

impl Rows {
    fn add(&mut self, label: &str, note: Option<&str>, ctl: Ctl, key: &str) {
        self.0.push(Item::Row(Row { label: label.into(), note: note.filter(|n| !n.is_empty()).map(|n| n.into()), ctl, key: key.into() }));
    }
    fn toggle(&mut self, label: &str, note: Option<&str>, on: bool, key: &str) { self.add(label, note, Ctl::Toggle(on), key) }
    fn seg(&mut self, label: &str, note: Option<&str>, opts: Opts, cur: &str, key: &str) { self.add(label, note, Ctl::Seg(opts, cur.into()), key) }
    fn button(&mut self, label: &str, note: Option<&str>, text: &str, key: &str) { self.add(label, note, Ctl::Button(text.into()), key) }
}

fn theme_key(s: &Settings) -> &'static str { if s.auto_theme() { "auto" } else if s.dark() { "dark" } else { "light" } }

pub fn section_rows(id: &str, s: &Settings, cx: &Ctx) -> Rows {
    let mut r = Rows::default();
    match id {
        "general" => {
            r.toggle("Start with Windows", Some("Opens BarDock when you sign in"), cx.startup, "startup");
            r.toggle("Hide the Windows taskbar", Some("The bar and dock take its place; quitting BarDock brings it back"), s.hide_taskbar, "hide_taskbar");
            r.toggle("Check for updates", Some("Looks for a new version on GitHub once a day and offers it"), s.check_for_updates, "check_for_updates");
            use super::updater as u;
            let label = format!("Version {}", u::show(u::current()));
            match u::available() {
                Some(rel) => r.button(&label, Some(&u::status()), &format!("Update to {}", u::show(rel.version)), "update"),
                None => r.button(&label, Some(&u::status()), if u::busy() { "Checking…" } else { "Check now" }, "check_now"),
            }
            r.button("What’s new", Some(&format!("What version {} added, with its switches", features::show(features::current()))), "Show", "whats_new");
            r.toggle("Show what’s new after updating", Some("Once after each update, the new features to switch on"), s.whats_new, "whats_new_after");
            r.button("First-run setup", Some("The pages that came up the first time, one area at a time"), "Run again", "setup");
            r.button("Settings file", Some("Everything here, as text, for anything this window doesn't cover"), "Open", "settings_file");
        }
        "look" => {
            let auto_note = if s.auto_theme() { format!("Follows Windows: {} right now", if s.dark() { "dark" } else { "light" }) } else { String::new() };
            r.seg("Theme", Some(&auto_note), &[("auto", "Automatic"), ("dark", "Dark"), ("light", "Light")], theme_key(s), "theme");
            r.seg("Style", Some(if s.glass_look() { "Graphite or frosted glass with fine edges and rounder cards" } else { "BarDock’s look before 0.13" }),
                &[("glass", "Glass"), ("classic", "Classic")], if s.glass_look() { "glass" } else { "classic" }, "look");
            r.seg("Accent colour", match s.accent_source.as_str() {
                "windows" => Some("The accent colour set in Windows"),
                "wallpaper" => Some("Picked from your wallpaper; follows it when it changes"),
                _ => None,
            }, &[("custom", "Your pick"), ("windows", "Windows"), ("wallpaper", "Wallpaper")], &s.accent_source, "accent_source");
            if !matches!(s.accent_source.as_str(), "windows" | "wallpaper") { r.add("", None, Ctl::Swatches, "accent"); }
            r.toggle("Glass blur", Some("Blurs what is behind the bar, the dock and menus"), s.blur, "blur");
            use crate::ui::motion::{self, Level};
            let level = motion::parse(&s.motion);
            let mut note = match level {
                Level::Reduced => "Menus and cards fade in and out, without moving",
                Level::Off => "Menus and cards appear and go at once",
                Level::Full => "Menus and cards grow out of the button you click, and shrink back into it",
            }.to_string();
            if s.motion.is_empty() { note.push_str(" (as Windows’ animation effects are set)"); }
            r.seg("Motion", Some(&note), &[("full", "Full"), ("reduced", "Reduced"), ("off", "Off")], motion::key(level), "motion");
        }
        "bar" => {
            r.toggle("24-hour clock", Some(if s.use_24_hour { "Shows 14:05" } else { "Shows 2:05" }), s.use_24_hour, "use_24_hour");
            r.toggle("Show the active app’s name", Some("Next to the Start button, like a menu bar"), s.show_window_title, "show_window_title");
            bar_extras(&mut r, s, cx);
        }
        "screens" => screens_rows(&mut r, s),
        "dock" => {
            r.toggle("Show the dock", None, s.show_dock, "show_dock");
            r.add("Icon size", None, Ctl::Size, "dock_icon_size");
            r.toggle("Magnify icons under the mouse", Some("When off, icons answer the mouse with the motion below"), s.dock_magnify, "dock_magnify");
            r.seg("Motion without magnify", Some(match s.dock_motion.as_str() {
                "lift" => "Only the icon under the mouse lifts",
                "springy" => "The icon under the mouse grows a little and springs back",
                _ => "Icons rise in a soft hill around the mouse",
            }), &[("wave", "Wave"), ("lift", "Lift"), ("springy", "Springy")], &s.dock_motion, "dock_motion");
            r.seg("Hide the dock", None, &[("dodge", "When covered"), ("always", "Always"), ("never", "Never")], &s.dock_hide, "dock_hide");
            r.toggle("Show open apps that aren’t pinned", None, s.dock_show_running, "dock_show_running");
            if s.dock_show_running {
                r.toggle("Divider before open apps", Some("A line between the pinned apps and the open ones that aren’t pinned"), s.dock_divider, "dock_divider");
            }
            r.toggle("Window previews on hover", None, s.dock_previews, "dock_previews");
            r.toggle("Badges", Some("Counts apps show on their taskbar button, like unread mail"), s.dock_badges, "dock_badges");
            r.toggle("Progress bars", Some("A bar on the icon while an app downloads or copies"), s.dock_progress, "dock_progress");
            r.toggle("Bounce when an app needs you", Some("It hops 3 times when it asks for attention"), s.dock_bounce, "dock_bounce");
            r.toggle("Attention dot", Some("Then an orange dot stays until you open the app"), s.dock_attention_dot, "dock_attention_dot");
            r.toggle("Only this desktop’s windows", Some("With several virtual desktops, the dock shows the apps open on the one you’re on"), s.dock_this_desktop, "dock_this_desktop");
            r.toggle("Recent apps", Some("The last 3 apps you closed, after a divider"), s.dock_recent, "dock_recent");
            r.toggle("Downloads", Some("The Downloads folder as a stack in the dock"), s.dock_downloads, "dock_downloads");
            if s.dock_downloads {
                r.seg("Downloads opens as", Some("Fan: the newest files in a curve. Grid: the whole folder as icons. List: a menu, with subfolders beside it"), VIEW_OPTIONS, &s.downloads_view, "downloads_view");
                r.seg("Downloads icon", Some("The folder, or its newest file on a little pile"), ICON_OPTIONS, &s.downloads_icon, "downloads_icon");
                r.seg("Downloads order", Some("Each stack has its own order and view in its right-click menu"), &[("date", "Newest"), ("name", "Name"), ("kind", "Kind")], &s.downloads_sort, "downloads_sort");
            }
            r.0.push(Item::Apps);
            r.0.push(Item::Stacks);
        }
        "tray" => {
            r.toggle("Show background apps in the bar", Some("Off hands them back to the Windows tray"), s.tray, "tray");
            r.toggle("Glass-style app menus", Some("Where apps use ordinary Windows menus"), s.tray_glass_menus, "tray_glass_menus");
        }
        _ => {}
    }
    r
}

fn bar_extras(r: &mut Rows, s: &Settings, cx: &Ctx) {
    r.toggle("Calendar", Some("Clicking the clock opens the month, with events from calendar links you add"), s.calendar, "calendar");
    if s.calendar { r.0.push(Item::Calendar); }
    r.toggle("Weather", Some("The temperature in the bar; click it for the forecast"), s.weather, "weather");
    if s.weather { r.0.push(Item::Weather); }
    r.toggle("Control Center", Some("Wi-Fi, Bluetooth, Do not disturb, brightness, sound, what’s playing and more in one card"), s.control_center, "control_center");
    if s.control_center {
        r.toggle("Wi-Fi and Bluetooth lists", Some("Click Wi-Fi’s or Bluetooth’s name to see the networks and devices around, to connect or pair right there"), s.control_center_lists, "control_center_lists");
        r.0.push(Item::Cc);
    }
    r.toggle("Battery card", Some("Click the battery for the charge, time left and Windows’ power mode; off opens Windows’ battery settings"), s.battery_card, "battery_card");
    r.toggle("Notifications", Some("The bell lists your notifications, and new ones pop up from BarDock instead of Windows"), s.notifications, "notifications");
    if s.notifications {
        r.seg("New notifications", Some(if s.notification_popups == "island" {
            "They grow out of the clock. If more come in, the newest shows with a count and the others stack behind it; click to see them all"
        } else {
            "They slide in under the bar on the right, up to three at a time"
        }), &[("corner", "Top-right corner"), ("island", "Clock island")], &s.notification_popups, "notification_popups");
        let secs = s.notification_seconds.to_string();
        r.seg("Show each for", Some("Longer while the pointer is on it; then it waits under the bell"),
            &[("4", "4 s"), ("6", "6 s"), ("10", "10 s"), ("20", "20 s")], &secs, "notification_seconds");
    }
    r.toggle("System info", Some("CPU, memory and network speed in the bar; click for the busiest apps"), s.system_monitor, "system_monitor");
    r.toggle("3D printer", Some("A running print shows in the clock island, with pause and stop"), s.printer_3d, "printer_3d");
    if s.printer_3d { printer_rows(r, s, cx); }
    r.toggle("File Explorer buttons", Some("New folder, copy path, open in Terminal and hidden files, while File Explorer is in front"), s.explorer_actions, "explorer_actions");
    r.toggle("Window tabs", Some("When the app in front has several windows, they show as tabs in the bar"), s.window_tabs, "window_tabs");
    r.seg("Start button", Some(match s.start_button.as_str() {
        "launcher" => "The button opens BarDock’s menu; the Windows key alone opens its launcher (Win plus a key still goes to Windows)",
        "menu" => "The button opens BarDock’s menu: this PC, settings, recent items and power",
        _ => "The button opens Windows’ Start",
    }), &[("windows", "Windows Start"), ("menu", "Menu"), ("launcher", "Menu + launcher")], &s.start_button, "start_button");
    r.toggle("App menu", Some("Clicking the app’s name lists its windows, and can minimise, zoom or quit it"), s.app_menu, "app_menu");
    r.toggle("Brightness in the clock", Some("The clock shows the screen’s brightness when it changes, like the volume"), s.brightness_island, "brightness_island");
    r.toggle("BarDock’s volume pop-up", Some("The volume keys show the change in the clock instead of Windows’ pop-up"), s.volume_keys, "volume_keys");
    r.toggle("Sound icon shows the device", Some("Headphones, earbuds, a headset or a screen instead of the speaker, when the sound goes there"), s.sound_output_icon, "sound_output_icon");
    r.toggle("Show when the sound moves", Some("Plug in headphones or connect earbuds and the clock shows the device and its volume for a moment"), s.sound_output_island, "sound_output_island");
    r.toggle("Hide the bar with a shortcut", Some("Hidden, it gets out of windows’ way like the dock; push the mouse against the top edge to see it"), s.bar_hide_key, "bar_hide_key");
    if s.bar_hide_key {
        r.add("Hide shortcut", None, Ctl::Hotkey(s.bar_hide_shortcut.clone()), "bar_hide_shortcut");
        r.seg("Hidden", Some("Out of the way: there while the top of the screen is clear, gone when a window reaches it"),
            &[("dodge", "Out of the way"), ("always", "Fully")], &s.bar_hide_mode, "bar_hide_mode");
    }
    r.toggle("BarDock search", Some("The bar’s magnifier and a shortcut open a search for apps, files, settings and sums"), s.search, "search");
    if s.search { r.add("Search shortcut", Some("Alt+Space is free unless another launcher took it"), Ctl::Hotkey(s.search_shortcut.clone()), "search_shortcut"); }
}

fn printer_rows(r: &mut Rows, s: &Settings, cx: &Ctx) {
    let p = &s.printer;
    let kind = if p.kind.is_empty() { "bambu".to_string() } else { p.kind.to_lowercase() };
    r.seg("Printer", Some(match kind.as_str() {
        "moonraker" => "Klipper printers (Voron, Creality K1, Sovol…) through Moonraker",
        "octoprint" => "Any printer run by OctoPrint",
        _ => "Bambu Lab, in LAN mode: the access code and serial are on the printer’s screen",
    }), &[("bambu", "Bambu Lab"), ("moonraker", "Klipper"), ("octoprint", "OctoPrint")], &kind, "printer.kind");
    // The example is the C#'s tooltip ("e.g. …").
    let field = |value: &str, example: &'static str, secret: bool| Ctl::Field { value: value.into(), example, secret };
    r.add("Address", Some("The printer’s IP address or name on your network"), field(&p.host, "192.168.1.50", false), "printer.host");
    let secret = p.secret();
    if kind == "bambu" {
        r.add("Serial number", None, field(&p.serial, "01P00A…", false), "printer.serial");
        r.add("Access code", Some("Kept encrypted for your Windows account"), field(&secret, "", true), "printer.secret");
    } else {
        r.add(if kind == "octoprint" { "API key" } else { "API key (if set)" }, Some("Kept encrypted for your Windows account"), field(&secret, "", true), "printer.secret");
    }
    r.add("Name", Some("What the island calls it"), field(&p.name, "3D printer", false), "printer.name");
    r.button("Test connection", cx.printer_test, if cx.printer_test == Some("Testing…") { "Testing…" } else { "Test" }, "printer_test");
}

fn screens_rows(r: &mut Rows, s: &Settings) {
    let screens = screens();
    screen_choice(r, "Top bar", "bar", &screens, &s.bar_screens, &s.bar_screen_ids);
    if s.show_dock { screen_choice(r, "Dock", "dock", &screens, &s.dock_screens, &s.dock_screen_ids); }
    for (label, cur, key) in [
        ("Top-left corner", &s.corner_top_left, "corner_tl"),
        ("Top-right corner", &s.corner_top_right, "corner_tr"),
        ("Bottom-left corner", &s.corner_bottom_left, "corner_bl"),
        ("Bottom-right corner", &s.corner_bottom_right, "corner_br"),
    ] {
        let note = if key == "corner_tl" { Some("Push the mouse into a corner to do something. Not while a mouse button is held or a game is full screen") } else { None };
        r.add(label, note, Ctl::Dropdown(CORNER_CHOICES, cur.clone()), key);
    }
}

fn screen_choice(r: &mut Rows, what: &str, key: &str, screens: &[Screen], mode: &str, picked: &[String]) {
    r.seg(&format!("{what} on"), if screens.len() < 2 { Some("Only one screen is connected now") } else { None },
        &[("main", "Main screen"), ("all", "All screens"), ("pick", "Choose")], mode, &format!("{key}_screens"));
    if mode != "pick" { return; }
    for sc in screens {
        let on = picked.iter().any(|p| *p == sc.id);
        r.toggle(&format!("    {}{}", sc.name, if sc.primary { " (main)" } else { "" }), Some(&format!("{} × {}", sc.w, sc.h)), on, &format!("screen:{key}:{}", sc.id));
    }
}

pub fn setup_rows(step: usize, s: &Settings, cx: &Ctx) -> Rows {
    let mut r = Rows::default();
    match step {
        0 => {
            r.toggle("Start with Windows", Some("Opens BarDock when you sign in"), cx.startup, "startup");
            r.toggle("Hide the Windows taskbar", Some("The bar and dock take its place; quitting BarDock brings it back"), s.hide_taskbar, "hide_taskbar");
            r.toggle("Show the dock", None, s.show_dock, "show_dock");
            r.toggle("Check for updates", Some("Looks for a new version on GitHub once a day and offers it"), s.check_for_updates, "check_for_updates");
            r.toggle("Show what’s new after updating", Some("Once after each update, the new features to switch on"), s.whats_new, "whats_new_after");
        }
        1 => {
            r.seg("Theme", None, &[("auto", "Automatic"), ("dark", "Dark"), ("light", "Light")], theme_key(s), "theme");
            r.seg("Style", None, &[("glass", "Glass"), ("classic", "Classic")], if s.glass_look() { "glass" } else { "classic" }, "look");
            r.seg("Accent colour", None, &[("custom", "Your pick"), ("windows", "Windows"), ("wallpaper", "Wallpaper")], &s.accent_source, "accent_source");
            if !matches!(s.accent_source.as_str(), "windows" | "wallpaper") { r.add("", None, Ctl::Swatches, "accent"); }
            r.toggle("Glass blur", Some("Blurs what is behind the bar, the dock and menus"), s.blur, "blur");
            r.toggle("24-hour clock", Some(if s.use_24_hour { "Shows 14:05" } else { "Shows 2:05" }), s.use_24_hour, "use_24_hour");
        }
        2 => bar_extras(&mut r, s, cx),
        3 => {
            r.toggle("Magnify icons under the mouse", None, s.dock_magnify, "dock_magnify");
            r.toggle("Badges", Some("Counts apps show on their taskbar button, like unread mail"), s.dock_badges, "dock_badges");
            r.toggle("Progress bars", Some("A bar on the icon while an app downloads or copies"), s.dock_progress, "dock_progress");
            r.toggle("Bounce when an app needs you", Some("It hops 3 times when it asks for attention"), s.dock_bounce, "dock_bounce");
            r.toggle("Attention dot", Some("Then an orange dot stays until you open the app"), s.dock_attention_dot, "dock_attention_dot");
            r.toggle("Divider before open apps", Some("A line between the pinned apps and the open ones that aren’t pinned"), s.dock_divider, "dock_divider");
            r.toggle("Downloads", Some("The Downloads folder as a stack in the dock"), s.dock_downloads, "dock_downloads");
            r.toggle("Recent apps", Some("The last 3 apps you closed, after a divider"), s.dock_recent, "dock_recent");
            r.toggle("Only this desktop’s windows", Some("With several virtual desktops, only the apps open on the one you’re on"), s.dock_this_desktop, "dock_this_desktop");
        }
        4 => screens_rows(&mut r, s),
        _ => {
            let n = extras_on(s);
            let label = match n { 0 => "Nothing extra is on".to_string(), 1 => "1 extra is on".to_string(), n => format!("{n} extras are on") };
            r.button(&label, Some("Settings is in the bar’s right-click menu, and in BarDock’s icon in Start"), "Open Settings", "open_settings");
        }
    }
    r
}

pub fn news_rows(s: &Settings, cx: &Ctx) -> Rows {
    let mut r = Rows::default();
    let Some((added, now_on, from)) = cx.news else { return r };
    let mut group = |caption: &str, list: &[usize]| {
        if list.is_empty() { return; }
        r.0.push(Item::Caption(caption.to_uppercase()));
        for &i in list {
            let f = &features::ALL[i];
            r.toggle(f.name, Some(f.blurb), (f.get)(s), &format!("feature:{i}"));
        }
    };
    group("New", added);
    group(if from { "Now on for new installs" } else { "On for new installs from this version" }, now_on);
    if r.0.is_empty() { r.add("Nothing to switch on", Some("This version brings fixes and polish only"), Ctl::Nothing, ""); }
    r
}

pub fn extras_on(s: &Settings) -> usize {
    [
        s.search, s.control_center, s.calendar, s.weather, s.notifications, s.system_monitor, s.printer_3d, s.explorer_actions, s.window_tabs,
        s.bar_hide_key, s.start_button != "windows", s.app_menu, s.brightness_island, s.volume_keys, s.sound_output_icon, s.sound_output_island,
        s.dock_badges, s.dock_progress, s.dock_bounce, s.dock_attention_dot, s.dock_recent,
    ].iter().filter(|&&x| x).count()
}

// ───────────────────────── what the controls do ─────────────────────────

/// A switch was flipped. Returns false for keys that aren't settings (the caller handles those).
pub fn set_bool(s: &mut Settings, key: &str, on: bool) -> bool {
    match key {
        "hide_taskbar" => s.hide_taskbar = on,
        "check_for_updates" => s.check_for_updates = on,
        "whats_new_after" => s.whats_new = on,
        "blur" => s.blur = on,
        "use_24_hour" => s.use_24_hour = on,
        "show_window_title" => s.show_window_title = on,
        "show_dock" => s.show_dock = on,
        "dock_magnify" => s.dock_magnify = on,
        "dock_show_running" => s.dock_show_running = on,
        "dock_divider" => s.dock_divider = on,
        "dock_previews" => s.dock_previews = on,
        "dock_badges" => s.dock_badges = on,
        "dock_progress" => s.dock_progress = on,
        "dock_bounce" => s.dock_bounce = on,
        "dock_attention_dot" => s.dock_attention_dot = on,
        "dock_this_desktop" => s.dock_this_desktop = on,
        "dock_recent" => { s.dock_recent = on; if !on { s.recent_apps.clear(); } }
        "dock_downloads" => s.dock_downloads = on,
        "tray" => s.tray = on,
        "tray_glass_menus" => s.tray_glass_menus = on,
        "calendar" => s.calendar = on,
        "weather" => s.weather = on,
        "control_center" => s.control_center = on,
        "control_center_lists" => s.control_center_lists = on,
        "battery_card" => s.battery_card = on,
        "notifications" => s.notifications = on,
        "system_monitor" => s.system_monitor = on,
        "printer_3d" => s.printer_3d = on,
        "explorer_actions" => s.explorer_actions = on,
        "window_tabs" => s.window_tabs = on,
        "app_menu" => s.app_menu = on,
        "brightness_island" => s.brightness_island = on,
        "volume_keys" => s.volume_keys = on,
        "sound_output_icon" => s.sound_output_icon = on,
        "sound_output_island" => s.sound_output_island = on,
        "bar_hide_key" => { s.bar_hide_key = on; if !on { s.bar_hidden = false; } }
        "search" => s.search = on,
        k if k.starts_with("feature:") => {
            if let Some(f) = k[8..].parse::<usize>().ok().and_then(|i| features::ALL.get(i)) { (f.set)(s, on); }
        }
        k if k.starts_with("screen:") => {
            let mut parts = k[7..].splitn(2, ':');
            let (which, id) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
            let picked = if which == "bar" { &mut s.bar_screen_ids } else { &mut s.dock_screen_ids };
            if on { if !picked.iter().any(|p| p == id) { picked.push(id.into()); } }
            else if picked.len() > 1 { picked.retain(|p| p != id); } // never none
        }
        _ => return false,
    }
    true
}

/// A segment or a dropdown's choice was picked.
pub fn set_choice(s: &mut Settings, key: &str, v: &str) {
    match key {
        "theme" => s.theme = v.into(),
        "look" => s.look = v.into(),
        "accent_source" => s.accent_source = v.into(),
        "accent" => s.accent = v.into(),
        "motion" => s.motion = v.into(),
        "dock_motion" => s.dock_motion = v.into(),
        "dock_hide" => s.dock_hide = v.into(),
        "downloads_view" => s.downloads_view = v.into(),
        "downloads_icon" => s.downloads_icon = v.into(),
        "downloads_sort" => s.downloads_sort = v.into(),
        "start_button" => s.start_button = v.into(),
        "bar_hide_mode" => s.bar_hide_mode = v.into(),
        "bar_hide_shortcut" => s.bar_hide_shortcut = v.into(),
        "search_shortcut" => s.search_shortcut = v.into(),
        "printer.kind" => s.printer.kind = v.into(),
        "weather_unit" => s.weather_unit = v.into(),
        "notification_popups" => s.notification_popups = v.into(),
        "notification_seconds" => s.notification_seconds = v.parse().unwrap_or(6),
        "corner_tl" => s.corner_top_left = v.into(),
        "corner_tr" => s.corner_top_right = v.into(),
        "corner_bl" => s.corner_bottom_left = v.into(),
        "corner_br" => s.corner_bottom_right = v.into(),
        "bar_screens" | "dock_screens" => {
            let bar = key == "bar_screens";
            if bar { s.bar_screens = v.into() } else { s.dock_screens = v.into() }
            let picked = if bar { &mut s.bar_screen_ids } else { &mut s.dock_screen_ids };
            if v == "pick" && picked.is_empty() {
                let all = screens();
                if let Some(sc) = all.iter().find(|x| x.primary).or(all.first()) { picked.push(sc.id.clone()); }
            }
        }
        k if k.starts_with("stack_view:") || k.starts_with("stack_icon:") => {
            if let Some(st) = k[11..].parse::<usize>().ok().and_then(|i| s.stacks.get_mut(i)) {
                if k.starts_with("stack_view:") { st.view = v.into() } else { st.icon = v.into() }
            }
        }
        _ => {}
    }
}

/// A text box was changed (and left, or Enter pressed).
pub fn set_text(s: &mut Settings, key: &str, v: &str) {
    match key {
        "printer.host" => s.printer.host = v.into(),
        "printer.serial" => s.printer.serial = v.into(),
        "printer.name" => s.printer.name = v.into(),
        "printer.secret" => s.printer.set_secret(v),
        _ => {}
    }
}

// ───────────────────────── screens (Screens.All) ─────────────────────────

pub struct Screen { pub id: String, pub name: String, pub w: i32, pub h: i32, pub primary: bool }

/// The connected screens, left to right, with the ids BarDock keeps in settings.json (the shell's Screens).
pub fn screens() -> Vec<Screen> {
    crate::shell::screens::all().into_iter().map(|s| {
        let (w, h) = (s.bounds.right - s.bounds.left, s.bounds.bottom - s.bounds.top);
        Screen { id: s.id, name: s.name, w, h, primary: s.primary }
    }).collect()
}
