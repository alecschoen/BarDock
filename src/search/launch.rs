//! Starting things (Launcher.cs): apps, shortcuts, files, ms-settings: pages and shell folders.

use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

use super::sources::starts_ci;
use crate::win::CoCreateInstance;

/// Start `path`. With `as_admin` Windows asks to run it as administrator; when it can't be (a Store app that
/// doesn't allow it, say) it starts as usual, and a declined prompt starts nothing. It starts on a thread of its own:
/// Windows can take seconds to start a program (an antivirus scan, a slow disk), and the dock shouldn't wait.
pub fn launch(path: &str, args: Option<&str>, as_admin: bool) {
    let (path, args) = (path.to_string(), args.map(str::to_string));
    in_background(move || launch_now(&path, args.as_deref(), as_admin));
}

fn launch_now(path: &str, args: Option<&str>, as_admin: bool) {
    if as_admin {
        match shell_execute(Some("runas"), path, args.unwrap_or(""), &safe_dir(path)) {
            Ok(()) => return,
            Err(e) if e == ERROR_CANCELLED.0 => return, // the prompt was declined
            Err(e) => crate::log(&format!("launch as admin {path}: error {e}")),
        }
    }
    let r = if starts_ci(path, "shell:") || path.starts_with("::") {
        shell_execute(None, "explorer.exe", &format!("\"{path}\""), "")
    } else {
        shell_execute(None, path, args.unwrap_or(""), &safe_dir(path))
    };
    if let Err(e) = r { crate::log(&format!("launch {path}: error {e}")); }
}

/// Open Explorer with `path` selected (on a thread of its own, as `launch`).
pub fn show_in_explorer(path: &str) {
    let args = format!("/select,\"{path}\"");
    in_background(move || {
        if let Err(e) = shell_execute(None, "explorer.exe", &args, "") { crate::log(&format!("reveal: error {e}")); }
    });
}

/// Run `f` on a thread of its own (see `work::on_shell_thread`), so a slow start doesn't hold up the UI thread.
pub(super) fn in_background(f: impl FnOnce() + Send + 'static) { crate::sys::work::on_shell_thread(f) }

fn safe_dir(path: &str) -> String {
    if std::path::Path::new(path).is_file() {
        if let Some(p) = std::path::Path::new(path).parent() { return p.to_string_lossy().to_string(); }
    }
    String::new()
}

/// ShellExecuteEx (Process.Start with UseShellExecute); the Win32 error when it fails.
pub(super) fn shell_execute(verb: Option<&str>, file: &str, args: &str, dir: &str) -> Result<(), u32> {
    let (v, f, a, d) = (verb.map(HSTRING::from), HSTRING::from(file), HSTRING::from(args), HSTRING::from(dir));
    let pc = |h: &HSTRING| if h.is_empty() { PCWSTR::null() } else { PCWSTR(h.as_ptr()) };
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI | SEE_MASK_NOCLOSEPROCESS,
        lpVerb: v.as_ref().map(pc).unwrap_or(PCWSTR::null()),
        lpFile: PCWSTR(f.as_ptr()),
        lpParameters: pc(&a),
        lpDirectory: pc(&d),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    // SAFETY: the strings `info` points to are the HSTRINGs above, alive past this blocking (NOASYNC) call; the
    // process handle it returns is ours and closed once.
    unsafe {
        if ShellExecuteExW(&mut info).is_err() { return Err(GetLastError().0); }
        if !info.hProcess.is_invalid() { let _ = CloseHandle(info.hProcess); }
    }
    Ok(())
}

/// The program a shortcut starts (".lnk" → its target), or the path itself for an exe.
pub fn target(path: &str) -> Option<String> {
    use windows::Win32::System::Com::{IPersistFile, CLSCTX_INPROC_SERVER, STGM_READ};
    let l = path.to_lowercase();
    if l.ends_with(".exe") { return Some(path.to_string()); }
    if !l.ends_with(".lnk") || !std::path::Path::new(path).exists() { return None; }
    // SAFETY: the link object is ours and alive throughout (without COM on this thread CoCreateInstance just fails).
    // GetPath writes at most buf's length, null-terminated, and takes a null find-data pointer.
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        let file: IPersistFile = windows::core::Interface::cast(&link).ok()?;
        file.Load(&HSTRING::from(path), STGM_READ).ok()?;
        let mut buf = [0u16; 1024];
        link.GetPath(&mut buf, std::ptr::null_mut(), 0).ok()?;
        let n = buf.iter().position(|&c| c == 0).unwrap_or(0);
        (n > 0).then(|| String::from_utf16_lossy(&buf[..n]))
    }
}
