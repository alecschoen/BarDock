//! Safe versions of the Windows calls BarDock makes most, and small helpers several parts shared copies of.
//!
//! Each function here keeps its Win32 name, so a file that imports it (`use crate::win::{GetCursorPos, …}`)
//! reads the same as before, without `unsafe` around the call. A call belongs here only when no argument can
//! make Windows read or write memory it shouldn't:
//! - handles (HWND, HMONITOR, timers, hooks) are checked by Windows: a stale one fails, it doesn't corrupt;
//! - out-parameters are `&mut`, and size fields Windows trusts (cbSize, dwLength) are filled in here;
//! - strings are `&HSTRING` (a literal is `h!("…")`), never a bare PCWSTR, which could point anywhere;
//! - buffers are slices, which carry their own length.
//! Left out on purpose: SendMessageW / SendMessageTimeoutW / SendNotifyMessageW (Windows reads through lparam
//! for messages such as WM_SETTEXT), CoUninitialize (frees COM under objects still alive: use [`Com`]), and
//! anything taking a raw buffer or a callback with caller-chosen data.
//!
//! Every wrapper is `#[inline]`: it compiles to the same call as before.
#![allow(non_snake_case, dead_code)]

use windows::core::{Interface, Param, Result, GUID, HRESULT, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, BOOL, HANDLE, HINSTANCE, HMODULE, HWND, LPARAM, POINT, RECT, SYSTEMTIME, WPARAM};
use windows::Win32::Graphics::Gdi::{HMONITOR, MONITORINFO, MONITOR_FROM_FLAGS};
use windows::Win32::System::Com::{CoUninitialize, CLSCTX, COINIT};
use windows::Win32::UI::Input::KeyboardAndMouse::{INPUT, VIRTUAL_KEY};
use windows::Win32::UI::Shell::{APPBARDATA, SHQUERYRBINFO};
use windows::Win32::UI::WindowsAndMessaging::{
    GET_ANCESTOR_FLAGS, HHOOK, HMENU, SET_WINDOW_POS_FLAGS, SHOW_WINDOW_CMD, SYSTEM_METRICS_INDEX, TIMERPROC,
};
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, WINEVENTPROC};

fn opt(s: Option<&HSTRING>) -> PCWSTR { s.map_or(PCWSTR::null(), |s| PCWSTR(s.as_ptr())) }

// ───────────────────────── text ─────────────────────────

/// A 0-ended UTF-16 copy of `s`, for calls that take a PCWSTR.
pub fn wide(s: &str) -> Vec<u16> { s.encode_utf16().chain([0]).collect() }

/// UTF-16 from a fixed buffer, up to its first 0 (or all of it).
pub fn wstr(s: &[u16]) -> String { String::from_utf16_lossy(&s[..s.iter().position(|&c| c == 0).unwrap_or(s.len())]) }

/// A window's class name.
pub fn class_of(h: HWND) -> String {
    let mut b = [0u16; 256];
    let n = GetClassNameW(h, &mut b);
    String::from_utf16_lossy(&b[..n.max(0) as usize])
}

/// A window's title.
pub fn title_of(h: HWND) -> String {
    let mut b = [0u16; 512];
    let n = GetWindowTextW(h, &mut b);
    String::from_utf16_lossy(&b[..n.max(0) as usize])
}

// ───────────────────────── processes and files ─────────────────────────

/// The full path of a process's exe.
pub fn process_path(pid: u32) -> Option<String> {
    use windows::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION};
    // SAFETY: `len` starts as the buffer's length and Windows writes at most that much, then sets it to what it wrote.
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len).is_ok();
        let _ = CloseHandle(h);
        ok.then(|| String::from_utf16_lossy(&buf[..(len as usize).min(buf.len())]))
    }
}

/// A string from an exe's version resource ("FileDescription", "ProductName").
pub fn version_string(exe: &str, key: &str) -> Option<String> {
    use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
    let path = HSTRING::from(exe);
    // SAFETY: `data` is the size Windows asked for. VerQueryValueW points into `data` and says how long the value
    // is: the language pair is read only when it's at least 4 bytes, the string only for the `len` it gave.
    unsafe {
        let size = GetFileVersionInfoSizeW(&path, None);
        if size == 0 { return None; }
        let mut data = vec![0u8; size as usize];
        GetFileVersionInfoW(&path, 0, size, data.as_mut_ptr() as _).ok()?;
        let mut ptr = std::ptr::null_mut();
        let mut len = 0u32;
        if !VerQueryValueW(data.as_ptr() as _, windows::core::w!("\\VarFileInfo\\Translation"), &mut ptr, &mut len).as_bool() || len < 4 { return None; }
        let (lang, cp) = (std::ptr::read_unaligned(ptr as *const u16), std::ptr::read_unaligned((ptr as *const u16).add(1)));
        let k = HSTRING::from(format!("\\StringFileInfo\\{lang:04x}{cp:04x}\\{key}"));
        if !VerQueryValueW(data.as_ptr() as _, &k, &mut ptr, &mut len).as_bool() || len == 0 { return None; }
        let s = String::from_utf16_lossy(std::slice::from_raw_parts(ptr as *const u16, len as usize));
        let s = s.trim_end_matches('\0').trim().to_string();
        (!s.is_empty()).then_some(s)
    }
}

/// The folder a Store app's package is installed in.
pub fn package_folder(family: &str) -> Option<String> {
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::Storage::Packaging::Appx::{GetPackagePathByFullName, GetPackagesByPackageFamily};
    let fam = HSTRING::from(family);
    // SAFETY: both calls are asked for the sizes first, and given buffers of exactly those sizes. `names[0]`
    // points into `buf`, which lives until the end.
    unsafe {
        let (mut count, mut len) = (0u32, 0u32);
        let _ = GetPackagesByPackageFamily(&fam, &mut count, None, &mut len, PWSTR::null());
        if count == 0 || len == 0 { return None; }
        let mut names = vec![PWSTR::null(); count as usize];
        let mut buf = vec![0u16; len as usize];
        if GetPackagesByPackageFamily(&fam, &mut count, Some(names.as_mut_ptr()), &mut len, PWSTR(buf.as_mut_ptr())) != ERROR_SUCCESS { return None; }
        let full = PCWSTR(names[0].0);
        let mut plen = 0u32;
        let _ = GetPackagePathByFullName(full, &mut plen, PWSTR::null());
        if plen == 0 { return None; }
        let mut p = vec![0u16; plen as usize];
        if GetPackagePathByFullName(full, &mut plen, PWSTR(p.as_mut_ptr())) != ERROR_SUCCESS { return None; }
        Some(String::from_utf16_lossy(&p[..(plen as usize).min(p.len()).saturating_sub(1)]))
    }
}

// ───────────────────────── COM ─────────────────────────

/// COM on this thread for as long as the guard lives (CoUninitialize when dropped, if this one started it).
pub struct Com(bool);

impl Com {
    pub fn mta() -> Com { Com(CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED).is_ok()) }
    pub fn sta() -> Com { Com(CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED).is_ok()) }
}

impl Drop for Com {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: balanced with the CoInitializeEx above, on the same thread; the guard outlives what it was made for.
            unsafe { CoUninitialize() }
        }
    }
}

/// COM on this thread for the rest of its life (never uninitialised, so nothing made with it can outlive it).
#[inline] pub fn CoInitializeEx(_reserved: Option<()>, coinit: COINIT) -> HRESULT {
    // SAFETY: the reserved pointer is null, as Windows requires; the flags are plain values.
    unsafe { windows::Win32::System::Com::CoInitializeEx(None, coinit) }
}

/// A COM object of type T (its interface id is T's: Windows hands back that interface or an error).
#[inline] pub fn CoCreateInstance<T: Interface>(clsid: &GUID, outer: Option<&windows::core::IUnknown>, ctx: CLSCTX) -> Result<T> {
    // SAFETY: COM checks T's interface id and hands back that interface or an error.
    unsafe { windows::Win32::System::Com::CoCreateInstance(clsid, outer, ctx) }
}

// ───────────────────────── windows and messages ─────────────────────────

/// Posted messages that carry pointers are refused by Windows (ERROR_MESSAGE_SYNC_ONLY); BarDock's own posted
/// messages carry none.
#[inline] pub fn PostMessageW<P0: Param<HWND>, P1: Param<WPARAM>, P2: Param<LPARAM>>(h: P0, msg: u32, w: P1, l: P2) -> Result<()> {
    // SAFETY: Windows checks the handle, and refuses posted messages that carry pointers (see above).
    unsafe { windows::Win32::UI::WindowsAndMessaging::PostMessageW(h, msg, w, l) }
}
#[inline] pub fn PostQuitMessage(code: i32) {
    // SAFETY: no pointers in, plain values out.
    unsafe { windows::Win32::UI::WindowsAndMessaging::PostQuitMessage(code) }
}
#[inline] pub fn SetTimer<P0: Param<HWND>>(h: P0, id: usize, ms: u32, f: TIMERPROC) -> usize {
    // SAFETY: handles and plain values (Windows checks a handle; a stale one fails); the callback gets only what Windows passes it.
    unsafe { windows::Win32::UI::WindowsAndMessaging::SetTimer(h, id, ms, f) }
}
#[inline] pub fn KillTimer<P0: Param<HWND>>(h: P0, id: usize) -> Result<()> {
    // SAFETY: handles and plain values (Windows checks a handle; a stale one fails).
    unsafe { windows::Win32::UI::WindowsAndMessaging::KillTimer(h, id) }
}
#[inline] pub fn SetWindowPos<P0: Param<HWND>, P1: Param<HWND>>(h: P0, after: P1, x: i32, y: i32, cx: i32, cy: i32, f: SET_WINDOW_POS_FLAGS) -> Result<()> {
    // SAFETY: handles and plain values (Windows checks a handle; a stale one fails).
    unsafe { windows::Win32::UI::WindowsAndMessaging::SetWindowPos(h, after, x, y, cx, cy, f) }
}
#[inline] pub fn ShowWindow<P0: Param<HWND>>(h: P0, cmd: SHOW_WINDOW_CMD) -> BOOL {
    // SAFETY: handles and plain values (Windows checks a handle; a stale one fails).
    unsafe { windows::Win32::UI::WindowsAndMessaging::ShowWindow(h, cmd) }
}
#[inline] pub fn ShowWindowAsync<P0: Param<HWND>>(h: P0, cmd: SHOW_WINDOW_CMD) -> BOOL {
    // SAFETY: handles and plain values (Windows checks a handle; a stale one fails).
    unsafe { windows::Win32::UI::WindowsAndMessaging::ShowWindowAsync(h, cmd) }
}
#[inline] pub fn DestroyWindow<P0: Param<HWND>>(h: P0) -> Result<()> {
    // SAFETY: handles and plain values (Windows checks a handle; a stale one fails).
    unsafe { windows::Win32::UI::WindowsAndMessaging::DestroyWindow(h) }
}
#[inline] pub fn IsWindow<P0: Param<HWND>>(h: P0) -> BOOL {
    // SAFETY: handles and plain values (Windows checks a handle; a stale one fails).
    unsafe { windows::Win32::UI::WindowsAndMessaging::IsWindow(h) }
}
#[inline] pub fn IsWindowVisible<P0: Param<HWND>>(h: P0) -> BOOL {
    // SAFETY: handles and plain values (Windows checks a handle; a stale one fails).
    unsafe { windows::Win32::UI::WindowsAndMessaging::IsWindowVisible(h) }
}
#[inline] pub fn IsIconic<P0: Param<HWND>>(h: P0) -> BOOL {
    // SAFETY: handles and plain values (Windows checks a handle; a stale one fails).
    unsafe { windows::Win32::UI::WindowsAndMessaging::IsIconic(h) }
}
#[inline] pub fn IsZoomed<P0: Param<HWND>>(h: P0) -> BOOL {
    // SAFETY: handles and plain values (Windows checks a handle; a stale one fails).
    unsafe { windows::Win32::UI::WindowsAndMessaging::IsZoomed(h) }
}
#[inline] pub fn GetForegroundWindow() -> HWND {
    // SAFETY: no pointers in, plain values out.
    unsafe { windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow() }
}
#[inline] pub fn SetForegroundWindow<P0: Param<HWND>>(h: P0) -> BOOL {
    // SAFETY: handles and plain values (Windows checks a handle; a stale one fails).
    unsafe { windows::Win32::UI::WindowsAndMessaging::SetForegroundWindow(h) }
}
#[inline] pub fn GetAncestor<P0: Param<HWND>>(h: P0, f: GET_ANCESTOR_FLAGS) -> HWND {
    // SAFETY: handles and plain values (Windows checks a handle; a stale one fails).
    unsafe { windows::Win32::UI::WindowsAndMessaging::GetAncestor(h, f) }
}
#[inline] pub fn GetWindowRect<P0: Param<HWND>>(h: P0, r: &mut RECT) -> Result<()> {
    // SAFETY: handles and plain values (Windows checks a handle; a stale one fails); out-parameters are live &mut of the type Windows writes.
    unsafe { windows::Win32::UI::WindowsAndMessaging::GetWindowRect(h, r) }
}
#[inline] pub fn GetClassNameW<P0: Param<HWND>>(h: P0, buf: &mut [u16]) -> i32 {
    // SAFETY: handles and plain values (Windows checks a handle; a stale one fails); buffers are slices, passed with their own length.
    unsafe { windows::Win32::UI::WindowsAndMessaging::GetClassNameW(h, buf) }
}
#[inline] pub fn GetWindowTextW<P0: Param<HWND>>(h: P0, buf: &mut [u16]) -> i32 {
    // SAFETY: handles and plain values (Windows checks a handle; a stale one fails); buffers are slices, passed with their own length.
    unsafe { windows::Win32::UI::WindowsAndMessaging::GetWindowTextW(h, buf) }
}
#[inline] pub fn GetSystemMetrics(i: SYSTEM_METRICS_INDEX) -> i32 {
    // SAFETY: no pointers in, plain values out.
    unsafe { windows::Win32::UI::WindowsAndMessaging::GetSystemMetrics(i) }
}
#[inline] pub fn GetCursorPos(p: &mut POINT) -> Result<()> {
    // SAFETY: out-parameters are live &mut of the type Windows writes.
    unsafe { windows::Win32::UI::WindowsAndMessaging::GetCursorPos(p) }
}
#[inline] pub fn GetMenuItemCount<P0: Param<HMENU>>(m: P0) -> i32 {
    // SAFETY: handles and plain values (Windows checks a handle; a stale one fails).
    unsafe { windows::Win32::UI::WindowsAndMessaging::GetMenuItemCount(m) }
}
#[inline] pub fn RegisterWindowMessageW(name: &HSTRING) -> u32 {
    // SAFETY: strings are HSTRINGs, 0-ended and alive for the call.
    unsafe { windows::Win32::UI::WindowsAndMessaging::RegisterWindowMessageW(name) }
}
#[inline] pub fn FindWindowW(class: Option<&HSTRING>, title: Option<&HSTRING>) -> Result<HWND> {
    // SAFETY: strings are HSTRINGs, 0-ended and alive for the call.
    unsafe { windows::Win32::UI::WindowsAndMessaging::FindWindowW(opt(class), opt(title)) }
}
#[inline] pub fn FindWindowExW<P0: Param<HWND>, P1: Param<HWND>>(parent: P0, after: P1, class: Option<&HSTRING>, title: Option<&HSTRING>) -> Result<HWND> {
    // SAFETY: handles and plain values (Windows checks a handle; a stale one fails); strings are HSTRINGs, 0-ended and alive for the call.
    unsafe { windows::Win32::UI::WindowsAndMessaging::FindWindowExW(parent, after, opt(class), opt(title)) }
}
#[inline] pub fn UnhookWindowsHookEx<P0: Param<HHOOK>>(h: P0) -> Result<()> {
    // SAFETY: handles and plain values (Windows checks a handle; a stale one fails).
    unsafe { windows::Win32::UI::WindowsAndMessaging::UnhookWindowsHookEx(h) }
}
/// The callback gets only what Windows passes it (no caller data), so any WINEVENTPROC is fine.
#[inline] pub fn SetWinEventHook<P0: Param<HMODULE>>(min: u32, max: u32, module: P0, f: WINEVENTPROC, pid: u32, tid: u32, flags: u32) -> HWINEVENTHOOK {
    // SAFETY: handles and plain values (Windows checks a handle; a stale one fails); the callback gets only what Windows passes it.
    unsafe { windows::Win32::UI::Accessibility::SetWinEventHook(min, max, module, f, pid, tid, flags) }
}
#[inline] pub fn UnhookWinEvent<P0: Param<HWINEVENTHOOK>>(h: P0) -> BOOL {
    // SAFETY: handles and plain values (Windows checks a handle; a stale one fails).
    unsafe { windows::Win32::UI::Accessibility::UnhookWinEvent(h) }
}

// ───────────────────────── input ─────────────────────────

#[inline] pub fn GetKeyState(vk: i32) -> i16 {
    // SAFETY: a plain value in, a plain value out.
    unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState(vk) }
}
/// Whether a key is down right now (the high bit of GetKeyState).
#[inline] pub fn key_down(vk: VIRTUAL_KEY) -> bool { GetKeyState(vk.0 as i32) < 0 }
#[inline] pub fn SetCapture<P0: Param<HWND>>(h: P0) -> HWND {
    // SAFETY: handles and plain values (Windows checks a handle; a stale one fails).
    unsafe { windows::Win32::UI::Input::KeyboardAndMouse::SetCapture(h) }
}
#[inline] pub fn ReleaseCapture() -> Result<()> {
    // SAFETY: no pointers in, plain values out.
    unsafe { windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture() }
}
#[inline] pub fn GetCapture() -> HWND {
    // SAFETY: no pointers in, plain values out.
    unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetCapture() }
}
#[inline] pub fn GetFocus() -> HWND {
    // SAFETY: no pointers in, plain values out.
    unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetFocus() }
}
#[inline] pub fn UnregisterHotKey<P0: Param<HWND>>(h: P0, id: i32) -> Result<()> {
    // SAFETY: handles and plain values (Windows checks a handle; a stale one fails).
    unsafe { windows::Win32::UI::Input::KeyboardAndMouse::UnregisterHotKey(h, id) }
}
/// Windows reads `inputs.len()` entries of INPUT's own size: the size isn't left to the caller.
#[inline] pub fn SendInput(inputs: &[INPUT]) -> u32 {
    // SAFETY: buffers are slices, passed with their own length.
    unsafe { windows::Win32::UI::Input::KeyboardAndMouse::SendInput(inputs, std::mem::size_of::<INPUT>() as i32) }
}

// ───────────────────────── screens ─────────────────────────

#[inline] pub fn MonitorFromPoint(p: POINT, f: MONITOR_FROM_FLAGS) -> HMONITOR {
    // SAFETY: no pointers in, plain values out.
    unsafe { windows::Win32::Graphics::Gdi::MonitorFromPoint(p, f) }
}
#[inline] pub fn MonitorFromRect(r: &RECT, f: MONITOR_FROM_FLAGS) -> HMONITOR {
    // SAFETY: the rectangle is a live &RECT.
    unsafe { windows::Win32::Graphics::Gdi::MonitorFromRect(r, f) }
}
/// Fills a MONITORINFO (its cbSize is set here). For the device name, MONITORINFOEXW, call Windows' own.
#[inline] pub fn GetMonitorInfoW<P0: Param<HMONITOR>>(m: P0, mi: &mut MONITORINFO) -> BOOL {
    mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
    // SAFETY: handles and plain values (Windows checks a handle; a stale one fails); out-parameters are live &mut of the type Windows writes; its size field is set here.
    unsafe { windows::Win32::Graphics::Gdi::GetMonitorInfoW(m, mi) }
}
#[inline] pub fn GetDpiForWindow<P0: Param<HWND>>(h: P0) -> u32 {
    // SAFETY: handles and plain values (Windows checks a handle; a stale one fails).
    unsafe { windows::Win32::UI::HiDpi::GetDpiForWindow(h) }
}
#[inline] pub fn GetDpiForMonitor<P0: Param<HMONITOR>>(m: P0, t: windows::Win32::UI::HiDpi::MONITOR_DPI_TYPE, x: &mut u32, y: &mut u32) -> Result<()> {
    // SAFETY: handles and plain values (Windows checks a handle; a stale one fails); out-parameters are live &mut of the type Windows writes.
    unsafe { windows::Win32::UI::HiDpi::GetDpiForMonitor(m, t, x, y) }
}
#[inline] pub fn GetMonitorBrightness<P0: Param<HANDLE>>(m: P0, min: &mut u32, cur: &mut u32, max: &mut u32) -> i32 {
    // SAFETY: handles and plain values (Windows checks a handle; a stale one fails); out-parameters are live &mut of the type Windows writes.
    unsafe { windows::Win32::Devices::Display::GetMonitorBrightness(m, min, cur, max) }
}
#[inline] pub fn DwmGetColorizationColor(color: &mut u32, opaque: &mut BOOL) -> Result<()> {
    // SAFETY: out-parameters are live &mut of the type Windows writes.
    unsafe { windows::Win32::Graphics::Dwm::DwmGetColorizationColor(color, opaque) }
}

// ───────────────────────── shell ─────────────────────────

/// An appbar message; cbSize is set here.
#[inline] pub fn SHAppBarMessage(msg: u32, data: &mut APPBARDATA) -> usize {
    data.cbSize = std::mem::size_of::<APPBARDATA>() as u32;
    // SAFETY: handles and plain values (Windows checks a handle; a stale one fails); out-parameters are live &mut of the type Windows writes; its size field is set here.
    unsafe { windows::Win32::UI::Shell::SHAppBarMessage(msg, data) }
}
#[inline] pub fn ShellExecuteW<P0: Param<HWND>>(h: P0, verb: Option<&HSTRING>, file: &HSTRING, args: Option<&HSTRING>, dir: Option<&HSTRING>, show: SHOW_WINDOW_CMD) -> HINSTANCE {
    // SAFETY: handles and plain values (Windows checks a handle; a stale one fails); strings are HSTRINGs, 0-ended and alive for the call.
    unsafe { windows::Win32::UI::Shell::ShellExecuteW(h, opt(verb), file, opt(args), opt(dir), show) }
}
/// The recycle bin's size, for one drive or all (None); cbSize is set here.
#[inline] pub fn SHQueryRecycleBinW(root: Option<&HSTRING>, info: &mut SHQUERYRBINFO) -> Result<()> {
    info.cbSize = std::mem::size_of::<SHQUERYRBINFO>() as u32;
    // SAFETY: strings are HSTRINGs, 0-ended and alive for the call; out-parameters are live &mut of the type Windows writes; its size field is set here.
    unsafe { windows::Win32::UI::Shell::SHQueryRecycleBinW(opt(root), info) }
}

// ───────────────────────── system, time, locale ─────────────────────────

/// Memory use; dwLength is set here.
#[inline] pub fn GlobalMemoryStatusEx(ms: &mut windows::Win32::System::SystemInformation::MEMORYSTATUSEX) -> Result<()> {
    ms.dwLength = std::mem::size_of_val(ms) as u32;
    // SAFETY: out-parameters are live &mut of the type Windows writes; its size field is set here.
    unsafe { windows::Win32::System::SystemInformation::GlobalMemoryStatusEx(ms) }
}
#[inline] pub fn GetLocalTime() -> SYSTEMTIME {
    // SAFETY: no pointers in, plain values out.
    unsafe { windows::Win32::System::SystemInformation::GetLocalTime() }
}
#[inline] pub fn GetUserDefaultLocaleName(buf: &mut [u16]) -> i32 {
    // SAFETY: buffers are slices, passed with their own length.
    unsafe { windows::Win32::Globalization::GetUserDefaultLocaleName(buf) }
}
/// `locale` None: the user's.
#[inline] pub fn GetLocaleInfoEx(locale: Option<&HSTRING>, what: u32, buf: Option<&mut [u16]>) -> i32 {
    // SAFETY: handles and plain values (Windows checks a handle; a stale one fails); strings are HSTRINGs, 0-ended and alive for the call; buffers are slices, passed with their own length.
    unsafe { windows::Win32::Globalization::GetLocaleInfoEx(opt(locale), what, buf) }
}
#[inline] pub fn GetDateFormatEx(locale: Option<&HSTRING>, flags: windows::Win32::Globalization::ENUM_DATE_FORMATS_FLAGS, date: Option<&SYSTEMTIME>,
                                 format: Option<&HSTRING>, buf: Option<&mut [u16]>) -> i32 {
    // SAFETY: strings are HSTRINGs, 0-ended and alive for the call; buffers are slices, passed with their own length; the time is a live &SYSTEMTIME.
    unsafe { windows::Win32::Globalization::GetDateFormatEx(opt(locale), flags, date.map(|d| d as *const _), opt(format), buf, PCWSTR::null()) }
}
#[inline] pub fn GetTimeFormatEx(locale: Option<&HSTRING>, flags: windows::Win32::Globalization::TIME_FORMAT_FLAGS, time: Option<&SYSTEMTIME>,
                                 format: Option<&HSTRING>, buf: Option<&mut [u16]>) -> i32 {
    // SAFETY: strings are HSTRINGs, 0-ended and alive for the call; buffers are slices, passed with their own length; the time is a live &SYSTEMTIME.
    unsafe { windows::Win32::Globalization::GetTimeFormatEx(opt(locale), flags, time.map(|t| t as *const _), opt(format), buf) }
}
