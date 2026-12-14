//! BarDock's settings (Settings.cs): the same %APPDATA%\BarDock\settings.json, the same keys and defaults, written
//! the way System.Text.Json writes it (camelCase, indented, nulls kept). Keys this port doesn't know are kept in
//! `extra` and written back, so saving never drops them.
#![allow(dead_code)]

use std::io::{self, Write};

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use windows::core::{h, w, GUID, HSTRING};
use windows::Win32::Security::Cryptography::*;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Registry::*;
use windows::Win32::UI::Shell::*;

fn is_false(b: &bool) -> bool { !*b }

/// A DateTime is written as is: unlike a string, its "+" (the UTC offset) isn't escaped as \u002B.
fn date_time<S: serde::Serializer>(v: &Option<String>, ser: S) -> Result<S::Ok, S::Error> {
    match v {
        Some(t) if t.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, ':' | '.' | '+' | '-')) => {
            let raw = serde_json::value::RawValue::from_string(format!("\"{}\"", t)).map_err(serde::ser::Error::custom)?;
            raw.serialize(ser)
        }
        _ => v.serialize(ser),
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PinnedApp {
    pub name: String,
    /// An .exe, a shortcut (.lnk), a folder, a shell:AppsFolder\… id, or a URI such as ms-settings:
    pub path: String,
    pub args: Option<String>,
    /// Optional exe file name that running windows of this app have, e.g. SystemSettings.exe.
    #[serde(rename = "match")]
    pub matches: Option<String>,
    /// A stack placed among the pinned apps: `path` is its folder, or "downloads:" for Downloads.
    /// Its view, order and icon stay in `Settings::stacks` (or the Downloads settings).
    #[serde(skip_serializing_if = "is_false")]
    pub stack: bool,
}

impl Default for PinnedApp {
    fn default() -> Self { PinnedApp { name: String::new(), path: String::new(), args: None, matches: None, stack: false } }
}

impl PinnedApp {
    pub const DOWNLOADS_PATH: &'static str = "downloads:";
}

/// A folder kept in the dock next to Downloads; clicking it fans out its newest files.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct StackFolder {
    pub path: String,
    /// date | name | kind
    pub sort: String,
    /// How it opens: fan (newest files in a curve), grid (a panel of the whole folder) or list (a menu with subfolders).
    pub view: String,
    /// What its dock icon shows: folder, or newest (the newest file on a small pile).
    pub icon: String,
}

impl Default for StackFolder {
    fn default() -> Self {
        StackFolder { path: String::new(), sort: "date".into(), view: "grid".into(), icon: "folder".into() }
    }
}

/// A 3D printer on the local network whose print BarDock shows in the clock island (Printer.cs).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PrinterSettings {
    /// bambu | moonraker | octoprint
    pub kind: String,
    /// IP or host name on the local network (Moonraker and OctoPrint may add a port, e.g. 192.168.1.20:7125).
    pub host: String,
    /// Bambu: the printer's serial number.
    pub serial: String,
    /// Bambu: the LAN access code; OctoPrint (and Moonraker, if it asks for one): the API key.
    /// Encrypted for this Windows user, so it is never stored in plain text.
    pub secret_protected: String,
    /// Shown in the card; empty means "3D printer".
    pub name: String,
}

impl Default for PrinterSettings {
    fn default() -> Self {
        PrinterSettings { kind: "bambu".into(), host: String::new(), serial: String::new(), secret_protected: String::new(), name: String::new() }
    }
}

static UNPROTECT_LOGGED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
const PRINTER_ENTROPY: &[u8] = b"BarDock printer";

impl PrinterSettings {
    /// The access code / API key, decrypted (empty if there's none or it can't be read here).
    pub fn secret(&self) -> String { Self::unprotect(&self.secret_protected) }
    pub fn set_secret(&mut self, value: &str) { self.secret_protected = Self::protect(value); }

    pub fn display_name(&self) -> String {
        if self.name.trim().is_empty() { "3D printer".into() } else { self.name.trim().to_string() }
    }

    // Windows' data protection (DPAPI): only this user on this PC can read it back.
    fn protect(plain: &str) -> String {
        if plain.is_empty() { return String::new(); }
        let mut data = plain.as_bytes().to_vec();
        let r = match dpapi(&data, true) {
            Ok(b) => base64_encode(&b),
            Err(e) => { log(&format!("printer: couldn't encrypt the access code: {}", e)); String::new() }
        };
        data.iter_mut().for_each(|b| *b = 0);
        r
    }

    fn unprotect(stored: &str) -> String {
        if stored.is_empty() { return String::new(); }
        let r = base64_decode(stored).ok_or_else(|| "The input is not a valid Base-64 string.".to_string())
            .and_then(|raw| dpapi(&raw, false));
        match r {
            Ok(mut data) => {
                let s = String::from_utf8_lossy(&data).into_owned();
                data.iter_mut().for_each(|b| *b = 0);
                s
            }
            Err(e) => {
                // Saved by another Windows user or on another PC: it has to be entered again.
                if !UNPROTECT_LOGGED.swap(true, std::sync::atomic::Ordering::Relaxed) {
                    log(&format!("printer: couldn't read the saved access code: {}", e));
                }
                String::new()
            }
        }
    }
}

fn dpapi(input: &[u8], protect: bool) -> Result<Vec<u8>, String> {
    // SAFETY: the blobs point at `input` and the static entropy, which outlive the calls and which DPAPI only reads; on success `out` is a LocalAlloc'd buffer of cbData bytes that's ours, read (and for a secret wiped) within that length and freed once.
    unsafe {
        let inb = CRYPT_INTEGER_BLOB { cbData: input.len() as u32, pbData: input.as_ptr() as *mut u8 };
        let ent = CRYPT_INTEGER_BLOB { cbData: PRINTER_ENTROPY.len() as u32, pbData: PRINTER_ENTROPY.as_ptr() as *mut u8 };
        let mut out = CRYPT_INTEGER_BLOB::default();
        let r = if protect {
            CryptProtectData(&inb, w!("BarDock printer"), Some(&ent), None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out)
        } else {
            CryptUnprotectData(&inb, None, Some(&ent), None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out)
        };
        r.map_err(|e| e.message())?;
        // An empty result may come back with no buffer at all: a slice can't be made from a null pointer.
        if out.pbData.is_null() { return Ok(Vec::new()); }
        let v = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        if !protect { std::ptr::write_bytes(out.pbData, 0, out.cbData as usize); }
        let _ = windows::Win32::Foundation::LocalFree(windows::Win32::Foundation::HLOCAL(out.pbData as _));
        Ok(v)
    }
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn base64_encode(data: &[u8]) -> String {
    let mut s = String::with_capacity((data.len() + 2) / 3 * 4);
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        s.push(B64[(n >> 18) as usize & 63] as char);
        s.push(B64[(n >> 12) as usize & 63] as char);
        s.push(if c.len() > 1 { B64[(n >> 6) as usize & 63] as char } else { '=' });
        s.push(if c.len() > 2 { B64[n as usize & 63] as char } else { '=' });
    }
    s
}

/// Like Convert.FromBase64String: white space is ignored, anything else malformed is an error (None).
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

/// Stored in %APPDATA%\BarDock\settings.json. Edit it and choose Restart from the bar's menu.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    /// dark | light | auto (follows Windows)
    pub theme: String,
    pub accent: String,
    #[serde(rename = "use24Hour")]
    pub use_24_hour: bool,
    pub show_window_title: bool,
    pub blur: bool,
    /// How menus and cards move as they open: full | reduced | off; empty follows Windows' animation setting.
    pub motion: String,
    /// glass (graphite or frosted white, fine edges, rounder cards) | classic (the look before 0.13)
    pub look: String,
    pub hide_taskbar: bool,
    pub show_dock: bool,
    /// dodge | always | never
    pub dock_hide: String,
    pub dock_icon_size: i32,
    pub dock_magnify: bool,
    /// How icons answer the mouse when magnify is off: wave | lift | springy.
    pub dock_motion: String,
    pub dock_show_running: bool,
    /// The clock island shows the brightness when it changes, like it does the volume.
    pub brightness_island: bool,
    /// The sound icon turns into the headphones, earbuds or screen the sound goes to.
    pub sound_output_icon: bool,
    /// When the sound moves to another device, the clock shows it and its level for a moment.
    pub sound_output_island: bool,
    /// BarDock answers the keyboard's volume keys itself, so Windows' own volume pop-up stays away.
    pub volume_keys: bool,
    /// A divider between the pinned apps and the open ones that aren't pinned.
    pub dock_divider: bool,
    /// Keep the Downloads stack in the dock.
    pub dock_downloads: bool,
    pub dock_previews: bool,
    /// Only the windows on the virtual desktop you're on count as open in the dock.
    pub dock_this_desktop: bool,
    /// Show the last few apps you closed (that aren't pinned) after a divider.
    pub dock_recent: bool,
    /// Those apps, newest first (at most 3).
    pub recent_apps: Vec<PinnedApp>,
    /// date | name | kind
    pub downloads_sort: String,
    /// How Downloads opens: fan | grid | list.
    pub downloads_view: String,
    /// What the Downloads icon shows: folder | newest.
    pub downloads_icon: String,
    pub pinned: Vec<PinnedApp>,
    /// Folders shown as stacks after Downloads.
    pub stacks: Vec<StackFolder>,
    /// Show the background apps (tray icons) in the bar. Off gives them back to the Windows taskbar's tray.
    pub tray: bool,
    /// Show background apps' menus in the glass style (where they're ordinary Windows menus).
    pub tray_glass_menus: bool,
    /// Tray icons kept in the bar, in order. Empty until you change it: then the bar follows Windows' own choice.
    pub tray_pinned: Option<Vec<String>>,
    /// The order of the other tray icons in the Background apps card.
    pub tray_order: Vec<String>,
    // ── Dock: what apps ask for (all off until you turn them on) ──
    /// An app that wants your attention hops a few times in the dock.
    pub dock_bounce: bool,
    /// After the hops, an orange dot stays on the app until you open it.
    pub dock_attention_dot: bool,
    /// Counts apps put on their taskbar button (unread mail, say), on the dock icon.
    pub dock_badges: bool,
    /// A bar on the dock icon while an app shows progress (a download, a copy).
    pub dock_progress: bool,

    // ── Top bar extras (the ones that need nothing set up start on; see Features for what changed when) ──
    /// Clicking the clock opens a month calendar with today's events.
    pub calendar: bool,
    /// Calendar links (ICS) to read events from, encrypted for this Windows user.
    pub calendar_feeds_protected: Vec<String>,
    /// The temperature in the bar, with a forecast card.
    pub weather: bool,
    pub weather_place: String,
    pub weather_lat: Option<f64>,
    pub weather_lon: Option<f64>,
    /// c | f
    pub weather_unit: String,
    /// The bar's battery opens a card with the charge and Windows' power mode (off: Windows' battery settings).
    pub battery_card: bool,
    /// BarDock's own notifications: the bell lists them, and new ones pop up from BarDock (Windows' banners are
    /// off meanwhile).
    pub notifications: bool,
    /// Where new ones pop up: corner (top right, under the bar) | island (out of the clock).
    pub notification_popups: String,
    /// How long a new one shows, in seconds (longer while the pointer is on it).
    pub notification_seconds: u32,
    /// A Control Center button: Wi-Fi, Bluetooth, dark mode, night light, brightness and sound.
    pub control_center: bool,
    /// An arrow on the Control Center's Wi-Fi and Bluetooth tiles opens the networks or devices around.
    pub control_center_lists: bool,
    /// The Control Center's modules in the order chosen (ids from ControlCenterModules); None is the default order.
    pub control_center_order: Option<Vec<String>>,
    /// The Control Center's modules switched off.
    pub control_center_hidden: Vec<String>,
    /// Tiles not at their default size: id to "columns x rows", e.g. "1x1" or "4x2". (Keys aren't renamed:
    /// System.Text.Json's camelCase policy applies to property names only.)
    pub control_center_sizes: IndexMap<String, String>,
    /// Tiles that start a new row in the grid, also where the row before has room left. Only this port knows the
    /// key: the C# reads past it and drops it when it saves, so it's left out while empty.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub control_center_new_row: Vec<String>,
    /// CPU, memory and network speed in the bar.
    pub system_monitor: bool,
    /// A running 3D print shows in the clock island.
    #[serde(rename = "printer3D")]
    pub printer_3d: bool,
    pub printer: PrinterSettings,
    /// Buttons for File Explorer (new folder, copy path…) when it's in front.
    pub explorer_actions: bool,
    /// The front app's windows as tabs in the bar.
    pub window_tabs: bool,
    /// Clicking the app's name opens a menu for it (windows, minimise, quit…).
    pub app_menu: bool,
    /// A shortcut hides the bar; push the mouse to the top edge to peek at it.
    pub bar_hide_key: bool,
    pub bar_hide_shortcut: String,
    /// What "hidden" means: "dodge" (out of the way only while a window reaches into its strip, like the
    /// dock) or "always" (gone until you push the mouse against the top edge).
    pub bar_hide_mode: String,
    /// The bar's Start button: windows (Windows' Start) | menu (BarDock's menu) | launcher (the menu,
    /// and the Windows key opens BarDock's launcher).
    pub start_button: String,
    /// "Clear menu" in Recent items: files opened before this are left out. A .NET DateTime as System.Text.Json
    /// writes it (ISO 8601, e.g. "2026-05-01T09:30:00.1234567+02:00"), kept as text so it round-trips unchanged.
    #[serde(serialize_with = "date_time")]
    pub recent_cleared_at: Option<String>,
    /// The bar is hidden right now (kept across restarts).
    pub bar_hidden: bool,
    /// BarDock's own search for apps, files, settings and sums.
    pub search: bool,
    pub search_shortcut: String,

    // ── Screens ──
    /// Where the top bar shows: main | all | pick.
    pub bar_screens: String,
    pub bar_screen_ids: Vec<String>,
    /// Where the dock shows: main | all | pick.
    pub dock_screens: String,
    pub dock_screen_ids: Vec<String>,

    // ── Hot corners: none | desktop | taskview | search | lock | screenoff ──
    pub corner_top_left: String,
    pub corner_top_right: String,
    pub corner_bottom_left: String,
    pub corner_bottom_right: String,

    /// Where the accent colour comes from: custom (Accent) | windows | wallpaper.
    pub accent_source: String,

    /// The first-run setup has been shown.
    pub setup_done: bool,
    /// The version that ran last (major.minor): after an update, what's new since then is offered once.
    pub last_version: String,
    /// After an update, a window lists the new features (and ones now on by default) to switch on.
    pub whats_new: bool,

    /// Look for a new version on GitHub once a day and offer it.
    pub check_for_updates: bool,
    /// For testing: where to read the newest release from instead of GitHub (a URL or a file).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub update_feed: Option<String>,

    /// Keys this port doesn't know (written by a newer BarDock, say), kept so saving doesn't drop them.
    #[serde(flatten)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            theme: "auto".into(),
            accent: "#3B82F6".into(),
            use_24_hour: true,
            show_window_title: false,
            blur: true,
            motion: String::new(),
            look: "glass".into(),
            hide_taskbar: true,
            show_dock: true,
            dock_hide: "dodge".into(),
            dock_icon_size: 48,
            dock_magnify: true,
            dock_motion: "wave".into(),
            dock_show_running: true,
            brightness_island: true,
            sound_output_icon: true,
            sound_output_island: true,
            volume_keys: true,
            dock_divider: false,
            dock_downloads: true,
            dock_previews: true,
            dock_this_desktop: false,
            dock_recent: true,
            recent_apps: Vec::new(),
            downloads_sort: "date".into(),
            downloads_view: "fan".into(),
            downloads_icon: "folder".into(),
            pinned: Vec::new(),
            stacks: Vec::new(),
            tray: true,
            tray_glass_menus: true,
            tray_pinned: None,
            tray_order: Vec::new(),
            dock_bounce: true,
            dock_attention_dot: true,
            dock_badges: true,
            dock_progress: true,
            calendar: true,
            calendar_feeds_protected: Vec::new(),
            weather: false,
            weather_place: String::new(),
            weather_lat: None,
            weather_lon: None,
            weather_unit: "c".into(),
            battery_card: true,
            notifications: false,
            notification_popups: "corner".into(),
            notification_seconds: 6,
            control_center: true,
            control_center_lists: true,
            control_center_order: None,
            control_center_hidden: Vec::new(),
            control_center_sizes: IndexMap::new(),
            control_center_new_row: Vec::new(),
            system_monitor: false,
            printer_3d: false,
            printer: PrinterSettings::default(),
            explorer_actions: true,
            window_tabs: false,
            app_menu: false,
            bar_hide_key: true,
            bar_hide_shortcut: "Win+Ctrl+B".into(),
            bar_hide_mode: "dodge".into(),
            start_button: "menu".into(),
            recent_cleared_at: None,
            bar_hidden: false,
            search: true,
            search_shortcut: "Alt+Space".into(),
            bar_screens: "main".into(),
            bar_screen_ids: Vec::new(),
            dock_screens: "main".into(),
            dock_screen_ids: Vec::new(),
            corner_top_left: "none".into(),
            corner_top_right: "none".into(),
            corner_bottom_left: "none".into(),
            corner_bottom_right: "none".into(),
            accent_source: "custom".into(),
            setup_done: false,
            last_version: String::new(),
            whats_new: true,
            check_for_updates: true,
            update_feed: None,
            extra: serde_json::Map::new(),
        }
    }
}

impl Settings {
    pub fn dark(&self) -> bool {
        match self.theme.to_lowercase().as_str() {
            "light" => false,
            "auto" => !Self::windows_is_light(),
            _ => true,
        }
    }

    pub fn glass_look(&self) -> bool { !self.look.eq_ignore_ascii_case("classic") }
    pub fn auto_theme(&self) -> bool { self.theme.eq_ignore_ascii_case("auto") }

    /// Whether Windows is in light mode, as its taskbar and Start are ("Choose your Windows mode" in
    /// Settings → Personalisation → Colours; that's the one a taskbar follows, not the apps' mode).
    pub fn windows_is_light() -> bool {
        reg_dword_hkcu(h!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"), h!("SystemUsesLightTheme"))
            .map_or(false, |v| v != 0)
    }

    /// %APPDATA%\BarDock
    pub fn folder() -> String { combine(&known_folder(&FOLDERID_RoamingAppData), "BarDock") }
    pub fn file_path() -> String { combine(&Self::folder(), "settings.json") }

    pub fn load() -> Settings {
        let path = Self::file_path();
        if std::path::Path::new(&path).is_file() {
            // A file that can't be read just now (an antivirus scan, a sync client) isn't a broken one: try again a
            // few times, and if it still can't be read, run on the defaults without writing over it.
            let mut read = std::fs::read(&path);
            for _ in 0..5 {
                if read.is_ok() { break; }
                std::thread::sleep(std::time::Duration::from_millis(100));
                read = std::fs::read(&path);
            }
            let bytes = match read {
                Ok(b) => b,
                Err(e) => {
                    log(&format!("settings: can't read the file ({e}); using the defaults for now"));
                    return Settings { pinned: default_pins(), ..Default::default() };
                }
            };
            match parse(&bytes) {
                Ok(Some(mut s)) => {
                    // The first default, Win+Ctrl+T, is taken on some PCs (PowerToys' Always on top uses it): move it.
                    if s.bar_hide_shortcut == "Win+Ctrl+T" { s.bar_hide_shortcut = "Win+Ctrl+B".into(); }
                    return s;
                }
                Ok(None) => {}
                Err(e) => {
                    // Keep the user's file: move it aside and start from the defaults.
                    log(&format!("settings: {} (moved to settings.json.bad)", e));
                    let _ = std::fs::copy(&path, path.clone() + ".bad");
                }
            }
        }
        let d = Settings { pinned: default_pins(), ..Default::default() };
        d.save();
        d
    }

    pub fn save(&self) {
        let r = (|| -> io::Result<()> {
            std::fs::create_dir_all(Self::folder())?;
            // Written beside it, then swapped in whole (MoveFileEx, replacing): a crash mid-save leaves the old file.
            let path = Self::file_path();
            let tmp = path.clone() + ".tmp";
            let json = self.to_json()?;
            std::fs::write(&tmp, &json)?;
            // Something holding the file open can refuse the swap: then write it in place, as before.
            std::fs::rename(&tmp, &path).or_else(|_| { let _ = std::fs::remove_file(&tmp); std::fs::write(&path, &json) })
        })();
        if let Err(e) = r { log(&format!("save settings: {}", e)); }
    }

    /// The file's text, as BarDock's JsonSerializer writes it.
    pub fn to_json(&self) -> io::Result<Vec<u8>> {
        let mut out = Vec::new();
        let mut ser = serde_json::Serializer::with_formatter(&mut out, NetFormatter::new());
        self.serialize(&mut ser).map_err(io::Error::other)?;
        Ok(out)
    }
}

/// Read the file as System.Text.Json does with BarDock's options (comments skipped, trailing commas allowed, a
/// byte-order mark ignored). Ok(None) for a file that holds just `null`.
fn parse(bytes: &[u8]) -> Result<Option<Settings>, String> {
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    let text = std::str::from_utf8(bytes).map_err(|e| e.to_string())?;
    let clean = relax_json(text);
    let v: serde_json::Value = serde_json::from_str(&clean).map_err(|e| e.to_string())?;
    if v.is_null() { return Ok(None); }
    serde_json::from_value(v).map(Some).map_err(|e| e.to_string())
}

/// Blank out // and /* */ comments and drop commas before a closing bracket, outside strings.
fn relax_json(s: &str) -> String {
    let c: Vec<char> = s.chars().collect();
    let mut no_comments = String::with_capacity(s.len());
    let (mut i, mut in_str) = (0, false);
    while i < c.len() {
        let ch = c[i];
        if in_str {
            no_comments.push(ch);
            if ch == '\\' && i + 1 < c.len() { no_comments.push(c[i + 1]); i += 2; continue; }
            if ch == '"' { in_str = false; }
            i += 1;
        } else if ch == '"' {
            in_str = true;
            no_comments.push(ch);
            i += 1;
        } else if ch == '/' && c.get(i + 1) == Some(&'/') {
            while i < c.len() && c[i] != '\n' && c[i] != '\r' { i += 1; }
            no_comments.push(' ');
        } else if ch == '/' && c.get(i + 1) == Some(&'*') {
            i += 2;
            while i < c.len() && !(c[i] == '*' && c.get(i + 1) == Some(&'/')) { i += 1; }
            i += 2;
            no_comments.push(' ');
        } else {
            no_comments.push(ch);
            i += 1;
        }
    }
    let c: Vec<char> = no_comments.chars().collect();
    let mut out = String::with_capacity(no_comments.len());
    let mut in_str = false;
    let mut i = 0;
    while i < c.len() {
        let ch = c[i];
        if in_str {
            out.push(ch);
            if ch == '\\' && i + 1 < c.len() { out.push(c[i + 1]); i += 2; continue; }
            if ch == '"' { in_str = false; }
        } else if ch == '"' {
            in_str = true;
            out.push(ch);
        } else if ch == ',' {
            let next = c[i + 1..].iter().find(|x| !x.is_whitespace());
            if !matches!(next, Some('}') | Some(']')) { out.push(ch); }
        } else {
            out.push(ch);
        }
        i += 1;
    }
    out
}

/// JSON written like System.Text.Json with WriteIndented: two-space indents, CRLF line breaks (Environment.NewLine
/// on Windows), and the default encoder's escaping (anything outside ASCII and the HTML-sensitive characters
/// " & ' + < > ` as \uXXXX, upper-case hex).
struct NetFormatter {
    indent: usize,
    has_value: bool,
}

impl NetFormatter {
    fn new() -> Self { NetFormatter { indent: 0, has_value: false } }
    fn newline<W: ?Sized + Write>(&self, w: &mut W) -> io::Result<()> {
        w.write_all(b"\r\n")?;
        for _ in 0..self.indent { w.write_all(b"  ")?; }
        Ok(())
    }
}

fn write_u16_escape<W: ?Sized + Write>(w: &mut W, u: u16) -> io::Result<()> { write!(w, "\\u{:04X}", u) }

impl serde_json::ser::Formatter for NetFormatter {
    fn begin_array<W: ?Sized + Write>(&mut self, w: &mut W) -> io::Result<()> {
        self.indent += 1;
        self.has_value = false;
        w.write_all(b"[")
    }
    fn end_array<W: ?Sized + Write>(&mut self, w: &mut W) -> io::Result<()> {
        self.indent -= 1;
        if self.has_value { self.newline(w)?; }
        w.write_all(b"]")
    }
    fn begin_array_value<W: ?Sized + Write>(&mut self, w: &mut W, first: bool) -> io::Result<()> {
        if !first { w.write_all(b",")?; }
        self.newline(w)
    }
    fn end_array_value<W: ?Sized + Write>(&mut self, _w: &mut W) -> io::Result<()> {
        self.has_value = true;
        Ok(())
    }
    fn begin_object<W: ?Sized + Write>(&mut self, w: &mut W) -> io::Result<()> {
        self.indent += 1;
        self.has_value = false;
        w.write_all(b"{")
    }
    fn end_object<W: ?Sized + Write>(&mut self, w: &mut W) -> io::Result<()> {
        self.indent -= 1;
        if self.has_value { self.newline(w)?; }
        w.write_all(b"}")
    }
    fn begin_object_key<W: ?Sized + Write>(&mut self, w: &mut W, first: bool) -> io::Result<()> {
        if !first { w.write_all(b",")?; }
        self.newline(w)
    }
    fn begin_object_value<W: ?Sized + Write>(&mut self, w: &mut W) -> io::Result<()> { w.write_all(b": ") }
    fn end_object_value<W: ?Sized + Write>(&mut self, _w: &mut W) -> io::Result<()> {
        self.has_value = true;
        Ok(())
    }

    fn write_string_fragment<W: ?Sized + Write>(&mut self, w: &mut W, fragment: &str) -> io::Result<()> {
        let mut start = 0;
        for (i, ch) in fragment.char_indices() {
            let esc = !ch.is_ascii() || matches!(ch, '&' | '\'' | '+' | '<' | '>' | '`');
            if esc {
                w.write_all(fragment[start..i].as_bytes())?;
                let mut buf = [0u16; 2];
                for u in ch.encode_utf16(&mut buf) { write_u16_escape(w, *u)?; }
                start = i + ch.len_utf8();
            }
        }
        w.write_all(fragment[start..].as_bytes())
    }

    fn write_char_escape<W: ?Sized + Write>(&mut self, w: &mut W, e: serde_json::ser::CharEscape) -> io::Result<()> {
        use serde_json::ser::CharEscape::*;
        match e {
            Quote => w.write_all(b"\\u0022"),
            ReverseSolidus => w.write_all(b"\\\\"),
            Solidus => w.write_all(b"/"),
            Backspace => w.write_all(b"\\b"),
            FormFeed => w.write_all(b"\\f"),
            LineFeed => w.write_all(b"\\n"),
            CarriageReturn => w.write_all(b"\\r"),
            Tab => w.write_all(b"\\t"),
            AsciiControl(b) => write_u16_escape(w, b as u16),
        }
    }

    /// .NET writes whole doubles without a decimal point (1, not 1.0).
    fn write_f64<W: ?Sized + Write>(&mut self, w: &mut W, v: f64) -> io::Result<()> {
        if v.is_finite() && v.fract() == 0.0 && v.abs() < 1e15 { write!(w, "{}", v as i64) } else { write!(w, "{}", v) }
    }
}

// ───────────────────────── Windows ─────────────────────────

/// A DWORD under HKCU; None when it isn't there or isn't a DWORD.
pub(crate) fn reg_dword_hkcu(subkey: &HSTRING, value: &HSTRING) -> Option<u32> {
    let mut data = 0u32;
    let mut size = 4u32;
    // SAFETY: `data` and `size` are locals and `size` says 4, the size of the DWORD asked for; the names are HSTRINGs,
    // NUL-terminated and alive for the call.
    let r = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, subkey, value, RRF_RT_REG_DWORD, None, Some(&mut data as *mut u32 as *mut _), Some(&mut size))
    };
    if r.is_ok() { Some(data) } else { None }
}

/// Environment.GetFolderPath: the known folder's path, or "" if there's none.
pub(crate) fn known_folder(id: &GUID) -> String {
    // SAFETY: on success the shell hands back a NUL-terminated string it allocated with CoTaskMemAlloc; it's read once and freed once.
    unsafe {
        match SHGetKnownFolderPath(id, KF_FLAG_DONT_VERIFY, None) {
            Ok(p) => {
                let s = p.to_string().unwrap_or_default();
                CoTaskMemFree(Some(p.0 as *const _));
                s
            }
            Err(_) => String::new(),
        }
    }
}

/// Path.Combine for two parts.
pub(crate) fn combine(a: &str, b: &str) -> String {
    let rooted = b.starts_with('\\') || b.starts_with('/') || b.as_bytes().get(1) == Some(&b':');
    if a.is_empty() || rooted { return b.to_string(); }
    if a.ends_with('\\') || a.ends_with('/') || a.ends_with(':') { format!("{}{}", a, b) } else { format!("{}\\{}", a, b) }
}

fn default_pins() -> Vec<PinnedApp> {
    let win = known_folder(&FOLDERID_Windows);
    let pf86 = known_folder(&FOLDERID_ProgramFilesX86);
    let pf = known_folder(&FOLDERID_ProgramFiles);
    let local = known_folder(&FOLDERID_LocalAppData);
    let mut list = vec![PinnedApp { name: "File Explorer".into(), path: combine(&win, "explorer.exe"), ..Default::default() }];
    for (name, path) in [
        ("Microsoft Edge", combine(&pf86, "Microsoft\\Edge\\Application\\msedge.exe")),
        ("Google Chrome", combine(&pf, "Google\\Chrome\\Application\\chrome.exe")),
        ("Firefox", combine(&pf, "Mozilla Firefox\\firefox.exe")),
        ("Visual Studio Code", combine(&local, "Programs\\Microsoft VS Code\\Code.exe")),
        ("Terminal", combine(&local, "Microsoft\\WindowsApps\\wt.exe")),
        ("Notepad", combine(&win, "System32\\notepad.exe")),
    ] {
        if std::path::Path::new(&path).is_file() {
            list.push(PinnedApp {
                name: name.into(),
                path,
                matches: if name == "Terminal" { Some("WindowsTerminal.exe".into()) } else { None },
                ..Default::default()
            });
        }
    }
    list.push(PinnedApp {
        name: "Settings".into(),
        path: "shell:AppsFolder\\windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel".into(),
        matches: Some("SystemSettings.exe".into()),
        ..Default::default()
    });
    list
}

// ───────────────────────── Log ─────────────────────────

/// Add a line to %APPDATA%\BarDock\log.txt, stamped with the local time (Log.Write). The same file as `crate::log`.
pub fn log(msg: &str) { crate::log(msg) }
