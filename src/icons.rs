//! Icons, found the way BarDock's IconCache finds them: a Store app's plain logo from its package, anything else
//! from the shell, the Recycle Bin's from the icon resource Windows names for it.

use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Registry::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use crate::gfx::{Gfx, Icon};
use crate::win::package_folder;
use crate::win::SHQueryRecycleBinW;

pub fn get(g: &Gfx, path: &str, px: i32) -> Option<Icon> {
    store_logo(g, path, px).or_else(|| shell(g, path, px))
}

thread_local! {
    static CACHE: RefCell<HashMap<String, Option<Rc<Icon>>>> = RefCell::new(HashMap::new());
    static LIGHT: Cell<bool> = const { Cell::new(false) };
}

/// Store apps have separate logos for light backgrounds: set from the theme (IconCache.Light).
pub fn set_light(on: bool) {
    if LIGHT.with(|l| l.replace(on)) != on { CACHE.with(|c| c.borrow_mut().clear()); }
}

/// An icon, loaded once per path and size (IconCache.Get). None is remembered too.
pub fn cached(g: &Gfx, path: &str, px: i32) -> Option<Rc<Icon>> {
    if path.is_empty() { return None; }
    let key = format!("{}|{px}", path.to_lowercase());
    if let Some(i) = CACHE.with(|c| c.borrow().get(&key).cloned()) { return i; }
    let i = get(g, path, px).map(Rc::new);
    CACHE.with(|c| c.borrow_mut().insert(key, i.clone()));
    i
}

/// Whether `cached` has this icon already (it may be None).
pub fn is_cached(path: &str, px: i32) -> bool { CACHE.with(|c| c.borrow().contains_key(&format!("{}|{px}", path.to_lowercase()))) }

/// Let go of a cached icon (a big folder's files, once its panel has closed); it's loaded again when asked for.
pub fn forget(path: &str, px: i32) { CACHE.with(|c| { c.borrow_mut().remove(&format!("{}|{px}", path.to_lowercase())); }); }

/// Pixels loaded on another thread (`shell_pixels`) into the cache, as `cached` would have loaded them.
pub fn put(g: &Gfx, path: &str, px: i32, pixels: Option<(u32, u32, Vec<u8>)>) -> Option<Rc<Icon>> {
    let key = format!("{}|{px}", path.to_lowercase());
    let i = pixels.and_then(|(w, h, b)| g.icon_from_bgra(w, h, &b)).map(Rc::new);
    CACHE.with(|c| c.borrow_mut().insert(key, i.clone()));
    i
}

/// From the shell, as an icon (no thumbnail), with straight alpha; old icons without alpha made opaque.
pub fn shell(g: &Gfx, path: &str, px: i32) -> Option<Icon> {
    shell_pixels(path, px).and_then(|(w, h, bits)| g.icon_from_bgra(w, h, &bits))
}

/// The shell's icon for a path as BGRA pixels: works on any thread with COM (for loading icons in the background).
pub fn shell_pixels(path: &str, px: i32) -> Option<(u32, u32, Vec<u8>)> {
    // SAFETY: the path is an HSTRING that outlives the call, and `hbm` is the shell's new bitmap, ours to delete (done once, at the end); `bm` and `bi` are locals of the sizes we pass, and `bits` holds exactly the h rows of w * 4 bytes that a top-down 32-bit DIB of `bi`'s size needs. The screen DC is released right after.
    unsafe {
        let factory: IShellItemImageFactory = SHCreateItemFromParsingName(&HSTRING::from(path), None).ok()?;
        let hbm = factory.GetImage(SIZE { cx: px, cy: px }, SIIGBF_BIGGERSIZEOK | SIIGBF_ICONONLY).ok()?;
        let mut bm = BITMAP::default();
        GetObjectW(hbm, std::mem::size_of::<BITMAP>() as i32, Some(&mut bm as *mut _ as _));
        let (w, h) = (bm.bmWidth, bm.bmHeight.abs());
        let mut out = None;
        if w > 0 && h > 0 {
            let mut bi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits = vec![0u8; (w * h * 4) as usize];
            let dc = GetDC(None);
            GetDIBits(dc, hbm, 0, h as u32, Some(bits.as_mut_ptr() as _), &mut bi, DIB_RGB_COLORS);
            ReleaseDC(None, dc);
            if !bits.chunks(4).any(|p| p[3] != 0) { for p in bits.chunks_mut(4) { p[3] = 255; } }
            out = Some((w as u32, h as u32, bits));
        }
        let _ = DeleteObject(hbm);
        out
    }
}

/// "file.dll,-55" as the registry gives icons (negative: a resource id), at `px`.
pub fn from_resource(g: &Gfx, spec: &str, px: i32) -> Option<Icon> {
    let (file, num) = match spec.rfind(',') { Some(i) => (&spec[..i], &spec[i + 1..]), None => (spec, "0") };
    let file = expand(file.trim().trim_matches('"'));
    let index: i32 = num.trim().parse().unwrap_or(0);
    // SAFETY: `name` is a MAX_PATH buffer holding the path and its 0 (longer paths are turned away above), and `icons` has room for the one icon its length asks for; the icon we get is ours, copied by WIC and then destroyed once.
    unsafe {
        let mut icons = [HICON::default()];
        let wide: Vec<u16> = file.encode_utf16().chain(Some(0)).collect();
        // PrivateExtractIconsW takes a MAX_PATH buffer and reads to its 0: a longer path can't be passed.
        if wide.len() > 260 { return None; }
        let mut name = [0u16; 260];
        name[..wide.len()].copy_from_slice(&wide);
        let n = PrivateExtractIconsW(&name, index, px, px, Some(&mut icons), None, 0);
        if n == 0 || icons[0].is_invalid() { return None; }
        let r = g.icon_from_hicon(icons[0]);
        let _ = DestroyIcon(icons[0]);
        r
    }
}

fn expand(s: &str) -> String {
    let w: Vec<u16> = s.encode_utf16().chain(Some(0)).collect();
    let mut buf = vec![0u16; 1024];
    // SAFETY: `w` is NUL-terminated and outlives the call, and the binding passes `buf`'s real length, so Windows writes no further than it.
    let n = unsafe { windows::Win32::System::Environment::ExpandEnvironmentStringsW(PCWSTR(w.as_ptr()), Some(&mut buf)) };
    if n == 0 { return s.to_string(); }
    String::from_utf16_lossy(&buf[..(n as usize).saturating_sub(1).min(buf.len())])
}

/// The Recycle Bin's icon, empty or full, from where Windows keeps it.
pub fn recycle_bin(g: &Gfx, full: bool) -> Option<Icon> {
    let clsid = "CLSID\\{645FF040-5081-101B-9F08-00AA002F954E}\\DefaultIcon";
    let user = reg_str(HKEY_CURRENT_USER, &format!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\{clsid}"), if full { "full" } else { "empty" });
    let spec = user
        .or_else(|| reg_str(HKEY_CLASSES_ROOT, clsid, if full { "Full" } else { "Empty" }))
        .unwrap_or_else(|| format!("%SystemRoot%\\System32\\imageres.dll,{}", if full { -54 } else { -55 }));
    from_resource(g, &spec, 128).or_else(|| shell(g, "shell:RecycleBinFolder", 128))
}

pub fn recycle_bin_full() -> bool {
    let mut info = SHQUERYRBINFO { cbSize: std::mem::size_of::<SHQUERYRBINFO>() as u32, ..Default::default() };
    SHQueryRecycleBinW(None, &mut info).is_ok() && info.i64NumItems > 0
}

fn reg_str(root: HKEY, key: &str, value: &str) -> Option<String> {
    // SAFETY: the key and value names are HSTRINGs that outlive the call, and `len` is `buf`'s size in bytes, so RegGetValueW writes within it; `n` stays inside `buf` as `len` can only shrink.
    unsafe {
        let mut buf = vec![0u16; 1024];
        let mut len = (buf.len() * 2) as u32;
        let r = RegGetValueW(root, &HSTRING::from(key), &HSTRING::from(value), RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ | RRF_NOEXPAND, None, Some(buf.as_mut_ptr() as _), Some(&mut len));
        if r.is_err() { return None; }
        let n = (len as usize / 2).saturating_sub(1);
        Some(String::from_utf16_lossy(&buf[..n]))
    }
}

/// Store apps hand out their icon on a coloured plate; the plain one the taskbar shows is a file in the app's
/// folder, named in its manifest. For "shell:AppsFolder\family!app" pins and for a packaged app's exe.
fn store_logo(g: &Gfx, path: &str, px: i32) -> Option<Icon> {
    const APPS: &str = "shell:AppsFolder\\";
    let (folder, app_id, exe) = if path.len() > APPS.len() && path[..APPS.len()].eq_ignore_ascii_case(APPS) && path.contains('!') {
        let aumid = &path[APPS.len()..];
        let bang = aumid.find('!')?;
        (package_folder(&aumid[..bang])?, Some(aumid[bang + 1..].to_string()), None)
    } else if path.to_lowercase().ends_with(".exe") && std::path::Path::new(path).exists() {
        let mut found = None;
        let mut d = std::path::Path::new(path).parent();
        let start = d.map(|p| p.as_os_str().len()).unwrap_or(0);
        while let Some(dir) = d {
            if dir.join("AppxManifest.xml").exists() { found = Some(dir.to_string_lossy().to_string()); break; }
            if dir.as_os_str().len() <= 3 || start - dir.as_os_str().len() > 60 { break; }
            d = dir.parent();
        }
        (found?, None, std::path::Path::new(path).file_name().map(|n| n.to_string_lossy().to_lowercase()))
    } else {
        return None;
    };
    let xml = std::fs::read_to_string(std::path::Path::new(&folder).join("AppxManifest.xml")).ok()?;
    let logo = manifest_logo(&xml, app_id.as_deref(), exe.as_deref())?;
    let logo = logo.replace('/', "\\");
    let (dir_part, file) = match logo.rfind('\\') { Some(i) => (&logo[..i], &logo[i + 1..]), None => ("", &logo[..]) };
    let dir = std::path::Path::new(&folder).join(dir_part);
    let (stem, ext) = match file.rfind('.') { Some(i) => (&file[..i], &file[i..]), None => (file, "") };
    let (stem_l, ext_l) = (stem.to_lowercase(), ext.to_lowercase());
    let names: Vec<String> = std::fs::read_dir(&dir).ok()?.filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().to_string()).collect();
    let kinds: &[&str] = if LIGHT.with(|l| l.get()) { &["_altform-lightunplated", "_altform-unplated"] } else { &["_altform-unplated"] };
    let mut best: Option<(String, i32)> = None;
    for kind in kinds {
        for n in &names {
            let l = n.to_lowercase();
            if !(l.starts_with(&(stem_l.clone() + ".")) && l.ends_with(&ext_l)) { continue; }
            if !(l.contains(&format!("{kind}{ext_l}")) || l.contains(&format!("{kind}_"))) || l.contains("contrast-") { continue; }
            let size = l.find("targetsize-").and_then(|i| l[i + 11..].chars().take_while(|c| c.is_ascii_digit()).collect::<String>().parse::<i32>().ok()).unwrap_or(0);
            if size <= 0 || size > 256 { continue; }
            // Big enough first (at least half the size asked for), then the biggest.
            let rank = |s: i32| (if s >= px / 2 { 0 } else { 1 }, -s);
            if best.as_ref().map(|b| rank(size) < rank(b.1)).unwrap_or(true) { best = Some((n.clone(), size)); }
        }
        if best.is_some() { break; }
    }
    let (name, _) = best?;
    g.icon_from_file(&dir.join(name).to_string_lossy())
}

fn manifest_logo(xml: &str, app_id: Option<&str>, exe: Option<&str>) -> Option<String> {
    // Each <Application …> … </Application>, with its Id, Executable and VisualElements' Square44x44Logo.
    let mut apps = Vec::new();
    let mut rest = xml;
    while let Some(i) = rest.match_indices("<Application").map(|(i, _)| i).find(|&i| rest[i + 12..].starts_with(|c: char| c.is_ascii_whitespace())) {
        let body = &rest[i..];
        let end = body.find("</Application>").unwrap_or(body.len());
        let tag_end = body.find('>').unwrap_or(0);
        let tag = &body[..tag_end];
        apps.push((attr(tag, "Id"), attr(tag, "Executable"), attr(&body[..end], "Square44x44Logo")));
        rest = &body[end.max(1)..];
    }
    let pick = apps.iter().find(|a| app_id.is_some() && a.0.as_deref().map(|s| s.eq_ignore_ascii_case(app_id.unwrap())).unwrap_or(false))
        .or_else(|| apps.iter().find(|a| exe.is_some() && a.1.as_deref().map(|s| s.rsplit(['\\', '/']).next().unwrap_or(s).eq_ignore_ascii_case(exe.unwrap())).unwrap_or(false)))
        .or_else(|| if apps.len() == 1 { apps.first() } else { None })?;
    pick.2.clone()
}

/// An attribute's value in a piece of XML: `name="…"` after any white space (manifests put attributes on lines of
/// their own, indented with spaces or tabs).
fn attr(s: &str, name: &str) -> Option<String> {
    let key = format!("{name}=\"");
    let mut from = 0;
    while let Some(k) = s[from..].find(&key) {
        let at = from + k;
        if at > 0 && s.as_bytes()[at - 1].is_ascii_whitespace() {
            let i = at + key.len();
            let j = s[i..].find('"')?;
            return Some(s[i..i + j].to_string());
        }
        from = at + key.len();
    }
    None
}

