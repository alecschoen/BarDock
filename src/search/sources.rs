//! What the search box finds (SearchSources.cs): installed apps, Windows' settings pages and a few tools, and
//! files from the Windows Search index.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows::core::{PWSTR, VARIANT};
use windows::Win32::System::Com::*;
use windows::Win32::UI::Shell::*;

use super::disp::{self, Disp};
use crate::win::CoInitializeEx;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind { App, Setting, File }

/// One thing the search box can find. `target` is what opens it (a shortcut, "shell:AppsFolder\…", an
/// ms-settings: page, a file); `icon_key` is where its icon comes from.
#[derive(Clone, PartialEq, Debug)]
pub struct Item { pub kind: Kind, pub name: String, pub detail: String, pub target: String, pub icon_key: String, pub keywords: String }

impl Item {
    pub fn open(&self) { super::launch(&self.target, None, false); }
    pub fn open_as_admin(&self) { super::launch(&self.target, None, true); }

    /// Apps, Windows tools and programs can start as administrator (Ctrl+Shift+Enter, as in Windows' search).
    pub fn can_run_as_admin(&self) -> bool {
        match self.kind {
            Kind::App => true,
            Kind::Setting => !starts_ci(&self.target, "ms-settings:"),
            Kind::File => matches!(ext(&self.target).as_str(), ".exe" | ".lnk" | ".bat" | ".cmd" | ".msc"),
        }
    }
}

pub fn starts_ci(s: &str, p: &str) -> bool { s.len() >= p.len() && s.is_char_boundary(p.len()) && s[..p.len()].eq_ignore_ascii_case(p) }
fn lower(s: &str) -> String { s.to_lowercase() }

/// A path's extension in lower case with its dot (Path.GetExtension), or "".
pub fn ext(p: &str) -> String {
    let name = p.rsplit(['\\', '/']).next().unwrap_or(p);
    match name.rfind('.') { Some(i) => name[i..].to_lowercase(), None => String::new() }
}

// ───────────────────────── ranking ─────────────────────────

const WORD_BREAKS: &[char] = &[' ', '-', '_', '.', '(', ')', '&', '/', '\\', ',', '+', '›'];

fn words(s: &str) -> Vec<String> { s.split(WORD_BREAKS).filter(|w| !w.is_empty()).map(lower).collect() }
fn bare(s: &str) -> String { s.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase() }

fn all_words_start(words: &[String], q: &str) -> bool {
    q.split(' ').filter(|p| !p.is_empty()).all(|part| words.iter().any(|w| w.starts_with(part)))
}

/// How well `name` (and its keywords) matches the query; 0 means not at all. Whole name, then the start of the
/// name, then the start of any word, then anywhere.
pub fn score(name: &str, keywords: &str, q: &str) -> i32 {
    if q.is_empty() { return 0; }
    let (n, q) = (lower(name), lower(q));
    if n == q { return 1000; }
    if n.starts_with(&q) { return 900; }
    let ws = words(name);
    if ws.iter().any(|w| w.starts_with(&q)) { return 750; }
    if q.contains(' ') && all_words_start(&ws, &q) { return 700; }
    let b = bare(&q); // "wifi" finds "Wi-Fi"
    if b.chars().count() > 1 && bare(name).starts_with(&b) { return 650; }
    if n.contains(&q) { return 500; }
    if !keywords.is_empty() {
        let kw = words(keywords);
        if kw.iter().any(|w| w.starts_with(&q)) { return 450; }
        if lower(keywords).contains(&q) { return 350; }
        if q.contains(' ') {
            let both: Vec<String> = ws.iter().chain(kw.iter()).cloned().collect();
            if all_words_start(&both, &q) { return 300; }
        }
    }
    0
}

/// The items that match, best first (shorter names win a tie: "Edge" before "Edge Beta").
pub fn rank(items: &[Item], q: &str) -> Vec<(Item, i32)> {
    let mut list: Vec<(Item, i32)> = items.iter().filter_map(|it| { let s = score(&it.name, &it.keywords, q); (s > 0).then(|| (it.clone(), s)) }).collect();
    list.sort_by(|a, b| {
        b.1.cmp(&a.1)
            .then(a.0.name.encode_utf16().count().cmp(&b.0.name.encode_utf16().count()))
            .then_with(|| lower(&a.0.name).cmp(&lower(&b.0.name)))
    });
    list
}

// ───────────────────────── apps ─────────────────────────

/// Installed apps: shortcuts in the Start menu folders, plus Store apps from the Apps folder. Read once on a
/// background thread and kept for 10 minutes.
struct AppState { items: Option<Arc<Vec<Item>>>, loaded_at: Option<Instant>, loading: bool }

static APPS: Mutex<AppState> = Mutex::new(AppState { items: None, loaded_at: None, loading: false });

pub fn apps() -> Arc<Vec<Item>> { APPS.lock().unwrap().items.clone().unwrap_or_default() }

/// Read the apps again if the list is missing or older than 10 minutes. True if it's ready now; otherwise
/// `done` runs on the UI thread when it is.
pub fn refresh_apps(done: impl FnOnce() + 'static) -> bool {
    let mut st = APPS.lock().unwrap();
    let fresh = st.items.is_some() && st.loaded_at.map(|t| t.elapsed() < Duration::from_secs(600)).unwrap_or(false);
    if fresh && !st.loading { return true; }
    super::wake::on_apps(done);
    if st.loading { return false; }
    st.loading = true;
    drop(st);
    std::thread::Builder::new().name("Search apps".into()).spawn(|| {
        // The shell's Apps folder wants a single-threaded apartment.
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let items = load_apps();
        {
            let mut st = APPS.lock().unwrap();
            st.items = Some(Arc::new(items));
            st.loaded_at = Some(Instant::now());
            st.loading = false;
        }
        super::wake::apps_ready();
        // SAFETY: balances the CoInitializeEx at the top of this fresh thread; every COM object load_apps made
        // has been dropped by now (it returns plain strings).
        unsafe { CoUninitialize(); }
    }).ok();
    false
}

fn known(id: &windows::core::GUID) -> Option<String> {
    // SAFETY: SHGetKnownFolderPath hands back a null-terminated string we own; it's read once, then freed once
    // with CoTaskMemFree as its docs say.
    unsafe {
        let p: PWSTR = SHGetKnownFolderPath(id, KNOWN_FOLDER_FLAG(0), None).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as _));
        s
    }
}

fn load_apps() -> Vec<Item> {
    use std::os::windows::fs::MetadataExt;
    let mut by_name: indexmap::IndexMap<String, Item> = indexmap::IndexMap::new();
    for f in [&FOLDERID_CommonStartMenu, &FOLDERID_StartMenu] {
        let Some(root) = known(f) else { continue };
        let root = format!("{root}\\Programs");
        // Breadth first, as .NET's enumeration goes; hidden and system files and folders are skipped.
        let mut queue = std::collections::VecDeque::from([root]);
        while let Some(dir) = queue.pop_front() {
            let Ok(rd) = std::fs::read_dir(&dir) else { continue };
            let mut subdirs = Vec::new();
            for e in rd.flatten() {
                let Ok(md) = e.metadata() else { continue };
                if md.file_attributes() & 0x6 != 0 { continue; } // hidden | system
                let path = e.path().to_string_lossy().to_string();
                if md.is_dir() { subdirs.push(path); continue; }
                let x = ext(&path);
                let (lnk, url) = (x == ".lnk", x == ".url");
                if !lnk && !url { continue; }
                let file = e.file_name().to_string_lossy().to_string();
                let name = file[..file.len() - x.len()].to_string();
                if skip(&name) { continue; }
                if url && is_web_link(&path) { continue; } // keep game links (steam://…), not websites
                by_name.entry(lower(&name)).or_insert(Item { kind: Kind::App, name, detail: "App".into(), target: path.clone(), icon_key: path, keywords: String::new() });
            }
            queue.extend(subdirs);
        }
    }

    // Store apps (and anything else with an app id) only show up in the Apps folder.
    // SAFETY: on this thread's apartment (made by the caller); the folder, enumerator and items are ours and alive
    // while used, and Next fills at most `got`'s one slot.
    unsafe {
        let r: windows::core::Result<()> = (|| {
            let folder: IShellItem = SHGetKnownFolderItem(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None)?;
            let en: IEnumShellItems = folder.BindToHandler(None, &BHID_EnumItems)?;
            loop {
                let mut got = [None];
                let mut n = 0u32;
                if en.Next(&mut got, Some(&mut n)).is_err() || n == 0 { break; }
                let Some(it) = got[0].take() else { break };
                let name = display(&it, SIGDN_NORMALDISPLAY);
                let id = display(&it, SIGDN_PARENTRELATIVEPARSING);
                if name.is_empty() || id.is_empty() || by_name.contains_key(&lower(&name)) || skip(&name) { continue; }
                if id.contains("://") { continue; }
                let packaged = id.contains('!');
                if !packaged && !lower(&id).ends_with(".exe") { continue; }
                let target = format!("shell:AppsFolder\\{id}");
                by_name.insert(lower(&name), Item { kind: Kind::App, name, detail: "App".into(), target: target.clone(), icon_key: target, keywords: String::new() });
            }
            Ok(())
        })();
        if let Err(e) = r { crate::log(&format!("search apps folder: {e}")); }
    }
    by_name.into_values().collect()
}

unsafe fn display(it: &IShellItem, how: SIGDN) -> String {
    // SAFETY: `it` is a live shell item the caller holds. GetDisplayName's string is ours, null-terminated; it's
    // read once, then freed once with CoTaskMemFree as its docs say.
    unsafe {
        match it.GetDisplayName(how) {
            Ok(p) => { let s = p.to_string().unwrap_or_default(); CoTaskMemFree(Some(p.0 as _)); s }
            Err(_) => String::new(),
        }
    }
}

/// Uninstallers, help files and read-me links aren't apps.
fn skip(name: &str) -> bool {
    let n = lower(name);
    n.starts_with("uninstall") || n.contains(" uninstall") || n.contains("uninstaller")
        || n.contains("readme") || n.contains("read me") || n == "help" || n.starts_with("help ") || n.ends_with(" help")
        || n.contains("documentation") || n.contains("release notes") || n.ends_with(" website") || n.ends_with(" web site")
        || n.ends_with(" license") || n.ends_with(" licence")
}

fn is_web_link(path: &str) -> bool {
    let Ok(bytes) = std::fs::read(path) else { return false };
    let text = String::from_utf8_lossy(&bytes);
    for line in text.lines() {
        if !starts_ci(line, "URL=") { continue; }
        let u = line[4..].trim();
        return starts_ci(u, "http:") || starts_ci(u, "https:");
    }
    false
}

// ───────────────────────── settings ─────────────────────────

/// The Settings app, for the settings' icon.
pub const SETTINGS_APP_ICON: &str = "shell:AppsFolder\\windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel";

thread_local! {
    static SETTINGS: std::cell::OnceCell<Vec<Item>> = const { std::cell::OnceCell::new() };
}

/// Common Windows settings pages, and a few classic Windows tools.
pub fn settings_items() -> Vec<Item> { SETTINGS.with(|s| s.get_or_init(build_settings).clone()) }

fn build_settings() -> Vec<Item> {
    let mut list = Vec::new();
    let mut s = |name: &str, section: &str, uri: &str, kw: &str| list.push(Item {
        kind: Kind::Setting, name: name.into(), detail: format!("Settings › {section}"), target: format!("ms-settings:{uri}"),
        icon_key: SETTINGS_APP_ICON.into(), keywords: kw.into(),
    });
    // System
    s("Display", "System", "display", "screen monitor resolution brightness hdr refresh rate orientation rotate");
    s("Display scaling", "System", "display", "scale dpi size text bigger zoom layout");
    s("Night light", "System", "nightlight", "blue light warm evening");
    s("Graphics", "System", "display-advancedgraphics", "gpu graphics card performance");
    s("Sound", "System", "sound", "audio speakers headphones output input volume");
    s("Sound devices", "System", "sound-devices", "audio speakers microphone");
    s("Volume mixer", "System", "apps-volume", "app volume audio");
    s("Notifications", "System", "notifications", "alerts banners do not disturb");
    s("Do not disturb", "System", "notifications", "notifications quiet silence");
    s("Focus", "System", "quiethours", "focus assist concentrate session");
    s("Power & battery", "System", "powersleep", "sleep screen timeout battery power mode energy shut down lid");
    s("Energy saver", "System", "batterysaver", "battery saver");
    s("Storage", "System", "storagesense", "disk space drive free up clean");
    s("Storage Sense", "System", "storagepolicies", "clean up temporary files recycle bin");
    s("Disks & volumes", "System", "disksandvolumes", "drive partition format");
    s("Multitasking", "System", "multitasking", "snap windows alt tab title bar shake");
    s("Snap windows", "System", "multitasking", "multitasking layouts");
    s("Virtual desktops", "System", "multitasking", "desktops multitasking");
    s("Nearby sharing", "System", "crossdevice", "share shared experiences");
    s("Clipboard", "System", "clipboard", "history copy paste");
    s("Projecting to this PC", "System", "project", "miracast wireless display cast");
    s("Remote Desktop", "System", "remotedesktop", "rdp remote access");
    s("Activation", "System", "activation", "product key license");
    s("Troubleshoot", "System", "troubleshoot", "fix problems troubleshooters");
    s("Recovery", "System", "recovery", "reset this pc advanced startup reinstall go back");
    s("Optional features", "System", "optionalfeatures", "features add install");
    s("For developers", "System", "developers", "developer mode sudo dev drive");
    s("About", "System", "about", "pc name rename specs system info version windows edition ram processor");
    // Bluetooth & devices
    s("Bluetooth & devices", "Bluetooth & devices", "bluetooth", "bluetooth pair connect devices headphones");
    s("Devices", "Bluetooth & devices", "connecteddevices", "add device connected");
    s("Printers & scanners", "Bluetooth & devices", "printers", "print printer scanner");
    s("Mouse", "Bluetooth & devices", "mousetouchpad", "pointer speed scroll buttons primary");
    s("Touchpad", "Bluetooth & devices", "devices-touchpad", "trackpad gestures tap scroll");
    s("Cameras", "Bluetooth & devices", "camera", "webcam camera");
    s("Pen & Windows Ink", "Bluetooth & devices", "pen", "stylus ink handwriting");
    s("AutoPlay", "Bluetooth & devices", "autoplay", "usb removable drive");
    s("USB", "Bluetooth & devices", "usb", "usb notifications");
    s("Phone Link", "Bluetooth & devices", "mobile-devices", "mobile phone android iphone");
    // Network & internet
    s("Network & internet", "Network & internet", "network-status", "network internet connection status");
    s("Wi-Fi", "Network & internet", "network-wifi", "wifi wireless wlan");
    s("Known networks", "Network & internet", "network-wifisettings", "wifi saved networks forget");
    s("Ethernet", "Network & internet", "network-ethernet", "cable wired lan");
    s("VPN", "Network & internet", "network-vpn", "virtual private network");
    s("Mobile hotspot", "Network & internet", "network-mobilehotspot", "tethering share internet");
    s("Airplane mode", "Network & internet", "network-airplanemode", "flight mode aeroplane");
    s("Proxy", "Network & internet", "network-proxy", "proxy server");
    s("Advanced network settings", "Network & internet", "network-advancedsettings", "adapters network reset dns ip");
    // Personalisation
    s("Personalisation", "Personalisation", "personalization", "personalization look appearance");
    s("Background", "Personalisation", "personalization-background", "wallpaper desktop picture slideshow");
    s("Colours", "Personalisation", "personalization-colors", "colors accent dark mode light mode transparency");
    s("Themes", "Personalisation", "themes", "theme desktop icons cursor");
    s("Lock screen", "Personalisation", "lockscreen", "lock screen picture");
    s("Start", "Personalisation", "personalization-start", "start menu folders recommended");
    s("Taskbar", "Personalisation", "taskbar", "taskbar alignment system tray corner icons");
    s("Fonts", "Personalisation", "fonts", "typeface install font");
    s("Text input", "Personalisation", "personalization-textinput", "touch keyboard emoji themes ime");
    // Apps
    s("Installed apps", "Apps", "appsfeatures", "apps & features uninstall remove programs");
    s("Default apps", "Apps", "defaultapps", "default browser open with file types associations");
    s("Startup apps", "Apps", "startupapps", "startup autostart login boot");
    s("Apps for websites", "Apps", "appsforwebsites", "links open");
    s("Video playback", "Apps", "videoplayback", "hdr video");
    s("Offline maps", "Apps", "maps", "maps download");
    // Accounts
    s("Your info", "Accounts", "yourinfo", "accounts profile picture microsoft account");
    s("Sign-in options", "Accounts", "signinoptions", "password pin windows hello fingerprint face login dynamic lock");
    s("Email & accounts", "Accounts", "emailandaccounts", "mail accounts");
    s("Family", "Accounts", "family-group", "family children kids");
    s("Other users", "Accounts", "otherusers", "add user account guest");
    s("Windows backup", "Accounts", "backup", "backup onedrive sync remember");
    s("Access work or school", "Accounts", "workplace", "work school organisation organization");
    // Time & language
    s("Date & time", "Time & language", "dateandtime", "clock time zone sync");
    s("Language & region", "Time & language", "regionlanguage", "language region country locale format display language");
    s("Region format", "Time & language", "regionformatting", "date format number format currency");
    s("Typing", "Time & language", "typing", "keyboard autocorrect spelling spell check suggestions");
    s("Advanced keyboard settings", "Time & language", "keyboard-advanced", "keyboard input method switch layout language bar");
    s("Speech", "Time & language", "speech", "voice recognition");
    // Gaming
    s("Game Mode", "Gaming", "gaming-gamemode", "games performance");
    s("Game Bar", "Gaming", "gaming-gamebar", "xbox game bar");
    s("Captures", "Gaming", "gaming-gamedvr", "game dvr recording screenshots clips");
    // Accessibility
    s("Text size", "Accessibility", "easeofaccess-display", "bigger text font size accessibility");
    s("Visual effects", "Accessibility", "easeofaccess-visualeffects", "animations transparency scroll bars accessibility");
    s("Mouse pointer and touch", "Accessibility", "easeofaccess-mousepointer", "cursor size pointer colour color accessibility");
    s("Text cursor", "Accessibility", "easeofaccess-cursor", "caret indicator thickness accessibility");
    s("Magnifier", "Accessibility", "easeofaccess-magnifier", "zoom accessibility");
    s("Colour filters", "Accessibility", "easeofaccess-colorfilter", "color filters colour blind grayscale accessibility");
    s("Contrast themes", "Accessibility", "easeofaccess-highcontrast", "high contrast accessibility");
    s("Narrator", "Accessibility", "easeofaccess-narrator", "screen reader accessibility");
    s("Audio accessibility", "Accessibility", "easeofaccess-audio", "mono audio flash accessibility");
    s("Captions", "Accessibility", "easeofaccess-closedcaptioning", "subtitles closed captions accessibility");
    s("Voice access", "Accessibility", "easeofaccess-speechrecognition", "speech voice typing accessibility");
    s("Keyboard accessibility", "Accessibility", "easeofaccess-keyboard", "keyboard sticky keys filter keys on-screen keyboard accessibility");
    s("Mouse keys", "Accessibility", "easeofaccess-mouse", "mouse keys numeric keypad accessibility");
    s("Eye control", "Accessibility", "easeofaccess-eyecontrol", "eye tracker accessibility");
    // Privacy & security
    s("Privacy & security", "Privacy & security", "privacy", "privacy security permissions");
    s("Windows Security", "Privacy & security", "windowsdefender", "antivirus virus defender firewall protection");
    s("Find my device", "Privacy & security", "findmydevice", "lost stolen location");
    s("Location", "Privacy & security", "privacy-location", "gps location services");
    s("Camera access", "Privacy & security", "privacy-webcam", "camera webcam privacy permission");
    s("Microphone access", "Privacy & security", "privacy-microphone", "microphone mic privacy permission");
    s("Diagnostics & feedback", "Privacy & security", "privacy-feedback", "telemetry diagnostic data feedback");
    s("Activity history", "Privacy & security", "privacy-activityhistory", "history timeline");
    s("Searching Windows", "Privacy & security", "search", "search index indexer");
    // Windows Update
    s("Windows Update", "Windows Update", "windowsupdate", "update updates check patches upgrade");
    s("Update history", "Windows Update", "windowsupdate-history", "installed updates uninstall updates");
    s("Advanced update options", "Windows Update", "windowsupdate-options", "active hours optional updates delivery");
    s("Windows Insider Program", "Windows Update", "windowsinsider", "insider preview builds");
    s("Delivery Optimisation", "Windows Update", "delivery-optimization", "delivery optimization bandwidth download");

    // Classic tools
    let sys = known(&FOLDERID_System).unwrap_or_else(|| "C:\\Windows\\system32".into());
    for (name, file, kw) in [
        ("Device Manager", "devmgmt.msc", "drivers hardware devices"),
        ("Task Manager", "Taskmgr.exe", "processes kill end task performance cpu memory"),
        ("Control Panel", "control.exe", "control panel classic"),
        ("Disk Cleanup", "cleanmgr.exe", "clean temporary files free space"),
    ] {
        let path = format!("{sys}\\{file}");
        list.push(Item { kind: Kind::Setting, name: name.into(), detail: "Windows tool".into(), target: path.clone(), icon_key: path, keywords: kw.into() });
    }
    list
}

// ───────────────────────── files ─────────────────────────

/// Files and folders from the Windows Search index. Queries run one at a time on a background thread; only the
/// newest asked-for term runs, older ones are dropped.
#[derive(Clone)]
pub struct FileSearch { gate: Arc<Mutex<FsState>> }

struct FsState { pending: Option<(String, u32)>, running: bool, stopped: bool }

static FAIL_LOGGED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

impl FileSearch {
    pub fn new() -> FileSearch { FileSearch { gate: Arc::new(Mutex::new(FsState { pending: None, running: false, stopped: false })) } }

    /// Look for `term`; `gen` comes back with the results (through `wake::files`) to spot stale ones.
    pub fn query(&self, term: &str, gen: u32) {
        {
            let mut g = self.gate.lock().unwrap();
            if g.stopped { return; }
            g.pending = Some((term.to_string(), gen));
            if g.running { return; }
            g.running = true;
        }
        let gate = self.gate.clone();
        std::thread::Builder::new().name("Search files".into()).spawn(move || {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            run_loop(&gate);
            // SAFETY: balances the CoInitializeEx at the top of this fresh thread; run_loop's COM objects are all
            // dropped once it returns.
            unsafe { CoUninitialize(); }
        }).ok();
    }

    /// Drop anything waiting; the query running now finishes and the thread ends.
    pub fn stop(&self) { let mut g = self.gate.lock().unwrap(); g.stopped = true; g.pending = None; }
}

fn run_loop(gate: &Mutex<FsState>) {
    let mut conn: Option<Disp> = None;
    loop {
        let (term, gen) = {
            let mut g = gate.lock().unwrap();
            match g.pending.take() { Some(p) => p, None => { g.running = false; break; } }
        };
        let found = (|| -> Result<Vec<Item>, String> {
            if conn.is_none() {
                let c = Disp::create("ADODB.Connection").ok_or("ADODB is not installed")?;
                c.call("Open", &[VARIANT::from("Provider=Search.CollatorDSO;Extended Properties='Application=Windows';")]).map_err(|e| e.message())?;
                conn = Some(c);
            }
            run(conn.as_ref().unwrap(), &term).map_err(|e| e.message())
        })();
        let found = match found {
            Ok(f) => f,
            Err(e) => {
                if !FAIL_LOGGED.swap(true, std::sync::atomic::Ordering::Relaxed) { crate::log(&format!("file search: {e}")); }
                if let Some(c) = conn.take() { let _ = c.call("Close", &[]); }
                Vec::new()
            }
        };
        super::wake::files(gen, found);
    }
    if let Some(c) = conn.take() { let _ = c.call("Close", &[]); }
}

fn run(conn: &Disp, term: &str) -> windows::core::Result<Vec<Item>> {
    let mut list = Vec::new();
    let rs = disp::as_obj(&conn.call("Execute", &[VARIANT::from(sql(term).as_str())])?).ok_or_else(|| windows::core::Error::from_hresult(windows::Win32::Foundation::E_FAIL))?;
    let profile = known(&FOLDERID_Profile).unwrap_or_default().trim_end_matches('\\').to_string();
    let field = |name: &str| -> String {
        rs.obj("Fields").and_then(|f| f.call_obj("Item", &[VARIANT::from(name)])).map(|f| f.str("Value")).unwrap_or_default()
    };
    while !rs.get("EOF").map(|v| disp::as_bool(&v)).unwrap_or(true) && list.len() < 8 {
        let path = field("System.ItemPathDisplay");
        let mut name = field("System.ItemNameDisplay");
        let folder = field("System.ItemFolderPathDisplay");
        rs.call("MoveNext", &[])?;
        if path.is_empty() { continue; }
        // Start menu shortcuts are already listed as apps.
        if lower(&path).contains("\\start menu\\") { continue; }
        if name.is_empty() { name = path.rsplit('\\').next().unwrap_or(&path).to_string(); }
        list.push(Item { kind: Kind::File, name, detail: short_folder(&folder, &profile), target: path.clone(), icon_key: icon_key(&path), keywords: String::new() });
    }
    let _ = rs.call("Close", &[]);
    Ok(list)
}

/// The index query. The term is escaped for SQL quotes and LIKE's wildcards; CONTAINS only gets letters, digits
/// and spaces (it has its own syntax and can't take quotes).
pub fn sql(term: &str) -> String {
    let mut like = String::new();
    for c in term.chars() {
        match c { '\'' => like.push_str("''"), '%' | '_' | '[' => { like.push('['); like.push(c); like.push(']'); } _ => like.push(c) }
    }
    let words: String = term.chars().map(|c| if c.is_alphanumeric() { c } else { ' ' }).collect();
    let contains = words.split(' ').filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ");
    let mut w = format!("System.FileName LIKE '{like}%'");
    if !contains.is_empty() { w += &format!(" OR CONTAINS(System.FileName, '\"{contains}*\"')"); }
    format!("SELECT TOP 8 System.ItemPathDisplay, System.ItemNameDisplay, System.ItemFolderPathDisplay FROM SYSTEMINDEX WHERE SCOPE='file:' AND ({w}) ORDER BY System.DateModified DESC")
}

/// The folder to show next to a file: inside your user folder it starts there ("Documents\Work"); long ones keep
/// their end.
fn short_folder(folder: &str, profile: &str) -> String {
    let mut f = folder.to_string();
    if !profile.is_empty() && starts_ci(&f, &format!("{profile}\\")) { f = f[profile.len() + 1..].to_string(); }
    else if f.eq_ignore_ascii_case(profile) { f = profile.rsplit('\\').next().unwrap_or(profile).to_string(); }
    f = f.replace('\\', " › ");
    const MAX: usize = 44;
    let len = |s: &str| s.encode_utf16().count();
    if len(&f) > MAX {
        let parts: Vec<&str> = f.split(" › ").collect();
        let mut tail = parts[parts.len() - 1].to_string();
        let mut i = parts.len() as i32 - 2;
        while i >= 0 && len(&tail) + len(parts[i as usize]) + 3 <= MAX - 2 { tail = format!("{} › {tail}", parts[i as usize]); i -= 1; }
        f = format!("… › {tail}");
    }
    f
}

/// Most files share their type's icon; programs, shortcuts and icons have their own.
fn icon_key(path: &str) -> String {
    if std::path::Path::new(path).is_dir() { return format!("folder|{path}"); }
    let x = ext(path);
    if matches!(x.as_str(), ".exe" | ".lnk" | ".url" | ".ico" | ".msc" | ".appref-ms") { return path.to_string(); }
    format!("ext{x}|{path}")
}
