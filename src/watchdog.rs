//! Finds out why the app stops answering, and keeps the frame loop from waiting on Windows for ever.
//!
//! - **The watchdog:** a second thread asks the UI thread for a reply every few seconds. When none comes, or when
//!   the message loop hasn't come round for a while, it writes where that thread is (its call stack) to log.txt,
//!   and says when it answers again. Addresses in BarDockRs.exe are written as offsets; `tools/stack` turns them
//!   into function names with the unstripped build.
//! - **Crashes that aren't panics** (an access violation, a stack overflow) are logged the same way, and give the
//!   Windows taskbar back first.
//! - **`frame_wait`:** waits for the next screen refresh like DwmFlush, but never longer than 50 ms. DwmFlush
//!   itself doesn't return while the compositor isn't presenting (seen on the test VM), which froze the app.

use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

use windows::core::PCWSTR;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::System::Diagnostics::Debug::*;
use windows::Win32::System::LibraryLoader::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use crate::win::IsWindow;

static UI_THREAD: AtomicIsize = AtomicIsize::new(0);
static UI_HWND: AtomicIsize = AtomicIsize::new(0);
/// Bumped every time the message loop comes round.
static BEAT: AtomicU64 = AtomicU64::new(0);
/// The loop is asleep in GetMessage with nothing to do: not a hang.
static IDLE: AtomicBool = AtomicBool::new(false);

/// When Quit or Restart was asked (GetTickCount64; 0 = not asked).
static QUIT_AT: AtomicU64 = AtomicU64::new(0);

static WANT: AtomicIsize = AtomicIsize::new(0);
static TICK: AtomicIsize = AtomicIsize::new(0);

/// Call once from the UI thread, with a window of its own that lives as long as the app.
pub fn start(hwnd: HWND) {
    // SAFETY: DuplicateHandle turns this thread's pseudo handle into a real one written to the local `h`; `crashed`
    // has the exception-filter signature and lives for the whole program. The events made here are never closed, so
    // the handles stored for the other threads stay valid.
    unsafe {
        let p = GetCurrentProcess();
        let mut h = HANDLE::default();
        if DuplicateHandle(p, GetCurrentThread(), p, &mut h, 0, false, DUPLICATE_SAME_ACCESS).is_err() { return; }
        UI_THREAD.store(h.0 as isize, Relaxed);
        UI_HWND.store(hwnd.0 as isize, Relaxed);
        SetUnhandledExceptionFilter(Some(crashed));
        if let (Ok(want), Ok(tick)) = (CreateEventW(None, false, false, None), CreateEventW(None, false, false, None)) {
            WANT.store(want.0 as isize, Relaxed);
            TICK.store(tick.0 as isize, Relaxed);
            let _ = std::thread::Builder::new().name("BarDock refresh".into()).spawn(refresh_thread);
        }
    }
    let _ = std::thread::Builder::new().name("BarDock watchdog".into()).spawn(watch);
}

/// Quit or Restart was asked: from now the app has 5 s to be gone, or the watchdog ends it (a quit that hangs
/// leaves a dead bar on the screen and the taskbar hidden).
pub fn quitting() {
    // SAFETY: takes nothing and returns a number.
    let now = unsafe { windows::Win32::System::SystemInformation::GetTickCount64() };
    let _ = QUIT_AT.compare_exchange(0, now.max(1), Relaxed, Relaxed);
}

/// The last thing the app does: end the process at once. Returning from main would run every destructor during
/// process exit (COM and composition objects released after Windows has already stopped the other threads), which
/// can wait for ever with the bar still on the screen; everything that matters has been put back by now.
pub fn exit_now() -> ! {
    // SAFETY: ends our own process through its pseudo handle; nothing runs after it.
    unsafe {
        let _ = TerminateProcess(GetCurrentProcess(), 0);
    }
    std::process::abort()
}

/// The message loop came round.
pub fn beat() { BEAT.fetch_add(1, Relaxed); }

/// Around the loop's GetMessage: asleep there is not a hang.
pub fn idle(on: bool) { IDLE.store(on, Relaxed); if !on { beat(); } }

// ───────────────────────── waiting for the next refresh ─────────────────────────

fn refresh_thread() {
    let (want, tick) = (HANDLE(WANT.load(Relaxed) as _), HANDLE(TICK.load(Relaxed) as _));
    loop {
        // SAFETY: `want` and `tick` are the events `start` made before starting this thread; they're never closed.
        unsafe {
            if WaitForSingleObject(want, INFINITE) != WAIT_OBJECT_0 { return; }
            let _ = DwmFlush();
            let _ = SetEvent(tick);
        }
    }
}

/// Wait for the compositor's next frame, 50 ms at most.
pub fn frame_wait() {
    let (want, tick) = (HANDLE(WANT.load(Relaxed) as _), HANDLE(TICK.load(Relaxed) as _));
    if want.0.is_null() || tick.0.is_null() { std::thread::sleep(Duration::from_millis(8)); return; }
    // SAFETY: `want` and `tick` are non-null, so they're the events `start` made, which are never closed. The handle
    // slice and the MSG are locals that outlive each call.
    unsafe {
        let _ = ResetEvent(tick);
        let _ = SetEvent(want);
        // Low-level mouse and keyboard hooks (a click elsewhere closes a menu or the fan; the volume keys) are
        // called on this thread, and Windows holds every mouse move and key press, for all apps, until the hook has
        // answered. A plain wait here made each one wait for the next frame: the pointer stuttered across the whole
        // screen while anything of BarDock's animated. So calls from other threads are answered while waiting.
        let end = Instant::now() + Duration::from_millis(50);
        loop {
            let left = end.saturating_duration_since(Instant::now()).as_millis() as u32;
            let r = if left == 0 { WAIT_TIMEOUT } else { MsgWaitForMultipleObjectsEx(Some(&[tick]), left, QS_SENDMESSAGE, MSG_WAIT_FOR_MULTIPLE_OBJECTS_EX_FLAGS(0)) };
            if r == WAIT_OBJECT_0 { break; }
            if r.0 == WAIT_OBJECT_0.0 + 1 {
                // Runs what was sent (hook calls included) and takes nothing off the queue.
                let mut m = MSG::default();
                let _ = PeekMessageW(&mut m, None, 0, 0, PM_NOREMOVE | PM_QS_SENDMESSAGE);
                continue;
            }
            SLOW_FRAMES.fetch_add(1, Relaxed);
            break;
        }
    }
}

/// Frames that gave up waiting for the compositor (it took longer than 50 ms).
static SLOW_FRAMES: AtomicU64 = AtomicU64::new(0);

// ───────────────────────── the watchdog ─────────────────────────

fn watch() {
    let hwnd = HWND(UI_HWND.load(Relaxed) as _);
    let thread = HANDLE(UI_THREAD.load(Relaxed) as _);
    // (since when, whether it still answers messages, when the stack was last written)
    let mut stuck: Option<(Instant, Instant)> = None;
    let mut last_beat = BEAT.load(Relaxed);
    let mut beat_at = Instant::now();
    let mut slow = 0u64;
    loop {
        // Asleep in 250 ms steps, so a quit that hangs is noticed on time.
        let nap = if stuck.is_some() { 4 } else { 12 };
        for _ in 0..nap {
            std::thread::sleep(Duration::from_millis(250));
            let q = QUIT_AT.load(Relaxed);
            // SAFETY: takes nothing and returns a number.
            if q != 0 && unsafe { windows::Win32::System::SystemInformation::GetTickCount64() } > q + 5000 { quit_overdue(thread); }
        }
        let b = BEAT.load(Relaxed);
        if b != last_beat || IDLE.load(Relaxed) { last_beat = b; beat_at = Instant::now(); }
        let mut r = 0usize;
        // SAFETY: WM_NULL with plain values (no pointers); `r` is a local that outlives the call. Windows checks the
        // window handle.
        let answers = unsafe { SendMessageTimeoutW(hwnd, WM_NULL, WPARAM(0), LPARAM(0), SMTO_NORMAL, 4000, Some(&mut r)) }.0 != 0;
        if !answers && (!IsWindow(hwnd).as_bool()) { return; }
        // Not round the loop for 5 s while it had work: busy or blocked, even if a blocked SendMessage of its own
        // still lets it answer ours.
        let stalled = beat_at.elapsed() >= Duration::from_secs(5);
        let s = SLOW_FRAMES.load(Relaxed);
        if s >= slow + 100 { crate::log(&format!("watchdog: the compositor was late for {} more frames (over 50 ms each)", s - slow)); slow = s; }
        match (answers && !stalled, stuck) {
            (false, None) => {
                let since = if answers { beat_at } else { Instant::now() - Duration::from_secs(4) };
                crate::log(&format!("watchdog: the app {} for {} s. The UI thread is at:",
                    if answers { "hasn't been round its message loop" } else { "isn't answering" }, since.elapsed().as_secs()));
                write_stack(&stack_of(thread));
                stuck = Some((since, Instant::now()));
            }
            (false, Some((since, written))) if written.elapsed() >= Duration::from_secs(30) => {
                crate::log(&format!("watchdog: still stuck after {} s, at:", since.elapsed().as_secs()));
                write_stack(&stack_of(thread));
                stuck = Some((since, Instant::now()));
            }
            (true, Some((since, _))) => {
                crate::log(&format!("watchdog: answering again after {} s", since.elapsed().as_secs()));
                stuck = None;
            }
            _ => {}
        }
    }
}

/// Quit was asked 5 s ago and the app is still here: say where it is stuck, give the taskbar back, start the next
/// copy if this was a Restart, and end the process.
fn quit_overdue(thread: HANDLE) -> ! {
    crate::log("watchdog: quitting took over 5 s; ending the app.");
    // The taskbar first, on a thread of its own: if Explorer is what we're stuck on, this would wait on it too.
    let t = std::thread::spawn(crate::shell::taskbar::restore_dying);
    for _ in 0..20 { if t.is_finished() { break; } std::thread::sleep(Duration::from_millis(100)); }
    crate::log("watchdog: the UI thread is at:");
    write_stack(&stack_of(thread));
    crate::prefs::app::finish();
    exit_now()
}

fn write_stack(frames: &[u64]) {
    if frames.is_empty() { crate::log("    (couldn't read the stack)"); return; }
    for (i, &a) in frames.iter().enumerate() { crate::log(&format!("    {i:2} {}", describe(a))); }
}

/// Another thread's call stack: return addresses, innermost first.
/// The walk runs on a thread of its own, given a second: looking up unwind data takes a lock of Windows' that the
/// suspended thread may be holding (loading a module), and the UI thread must not stay suspended for ever.
fn stack_of(thread: HANDLE) -> Vec<u64> {
    use std::sync::{atomic::AtomicBool, mpsc, Arc};
    // Made before the thread is suspended: nothing may allocate or log between suspend and resume, as the
    // suspended thread may hold the heap's lock. A one-slot channel's send and receive don't allocate.
    let (ctx_tx, ctx_rx) = mpsc::sync_channel::<Box<AlignedContext>>(1);
    let (out_tx, out_rx) = mpsc::sync_channel::<([u64; 48], usize)>(1);
    let late = Arc::new(AtomicBool::new(false));
    let late2 = late.clone();
    // SAFETY: all-zero bytes are a valid CONTEXT.
    let mut boxed = Box::new(AlignedContext(unsafe { std::mem::zeroed() }));
    let walker = std::thread::Builder::new().name("BarDock stack".into()).spawn(move || {
        let Ok(mut ctx) = ctx_rx.recv() else { return };
        let mut frames = [0u64; 48];
        // SAFETY: `ctx` is the suspended thread's context; while `late` is unset that thread is still suspended, so
        // the stack the walk reads stays put (walk checks `late` around each lookup), and it writes at most 48 entries.
        let n = unsafe { walk(&mut ctx.0, &mut frames, Some(&late2)) };
        let _ = out_tx.send((frames, n));
    });
    if walker.is_err() { return Vec::new(); }
    let mut result = None;
    // SAFETY: `thread` is the UI thread's real handle from `start`, never closed; `boxed` is 16-byte aligned as
    // GetThreadContext needs. The thread is resumed on every path out.
    unsafe {
        if SuspendThread(thread) == u32::MAX { return Vec::new(); }
        boxed.0.ContextFlags = CONTEXT_FULL_AMD64;
        if GetThreadContext(thread, &mut boxed.0).is_ok() && ctx_tx.send(boxed).is_ok() {
            result = out_rx.recv_timeout(Duration::from_secs(1)).ok();
            if result.is_none() { late.store(true, Relaxed); }
        }
        ResumeThread(thread);
    }
    match result {
        Some((frames, n)) => frames[..n].to_vec(),
        None => { crate::log("    (the stack walk didn't finish in 1 s)"); Vec::new() }
    }
}

#[repr(align(16))]
struct AlignedContext(CONTEXT);

/// `late`, once set, stops the walk (the thread it reads was resumed: its stack no longer stays put).
unsafe fn walk(ctx: &mut CONTEXT, out: &mut [u64], late: Option<&std::sync::atomic::AtomicBool>) -> usize {
    let mut n = 0;
    while n < out.len() && ctx.Rip != 0 {
        if late.is_some_and(|l| l.load(Relaxed)) { break; }
        out[n] = ctx.Rip;
        n += 1;
        let mut base = 0u64;
        // SAFETY: Rip is taken only as an address to look up; `base` is a local that outlives the call.
        let f = unsafe { RtlLookupFunctionEntry(ctx.Rip, &mut base, None) };
        if late.is_some_and(|l| l.load(Relaxed)) { break; }
        if f.is_null() {
            // A leaf function: the return address is on top of the stack.
            let mut ret = 0u64;
            // SAFETY: writes 8 bytes into the 8-byte `ret`; ReadProcessMemory checks the stack address and fails on a bad one.
            if unsafe { ReadProcessMemory(GetCurrentProcess(), ctx.Rsp as *const _, &mut ret as *mut _ as *mut _, 8, None) }.is_err() { break; }
            ctx.Rip = ret;
            ctx.Rsp += 8;
        } else {
            let mut handler_data = std::ptr::null_mut();
            let mut frame = 0u64;
            // SAFETY: `f` is the unwind entry Windows found for Rip in the module at `base`, and the caller promises `ctx`
            // is a real context of a thread whose stack is stopped, so the stack slots this reads are there. The out
            // values are locals.
            unsafe { RtlVirtualUnwind(UNW_FLAG_NHANDLER, base, ctx.Rip, f, ctx, &mut handler_data, &mut frame, None); }
        }
    }
    n
}

/// "dwmapi.dll!DwmFlush+0x1a", or "BarDockRs.exe+0x1234" for our own code.
fn describe(addr: u64) -> String {
    let mut m = HMODULE::default();
    // SAFETY: FROM_ADDRESS makes Windows take the pointer as an address to look up, not a string to read; `m` is a
    // live out-parameter. Without UNCHANGED_REFCOUNT this takes a reference on the module, so it can't be unloaded
    // while it's read below; the guard gives that reference back.
    if unsafe { GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, PCWSTR(addr as *const u16), &mut m) }.is_err() || m.0.is_null() {
        return format!("{addr:#x}");
    }
    struct Held(HMODULE);
    impl Drop for Held {
        fn drop(&mut self) {
            // SAFETY: gives back the one reference GetModuleHandleExW took above.
            let _ = unsafe { FreeLibrary(self.0) };
        }
    }
    let _held = Held(m);
    let mut buf = [0u16; 512];
    // SAFETY: `m` is a module we hold a reference on; the file-name buffer goes as a sized slice.
    let len = unsafe { GetModuleFileNameW(m, &mut buf) } as usize;
    let path = String::from_utf16_lossy(&buf[..len]);
    let name = path.rsplit(['\\', '/']).next().unwrap_or("?").to_string();
    let off = addr - m.0 as u64;
    // SAFETY: None asks for this program's own module; nothing is read through a pointer.
    if unsafe { GetModuleHandleW(None) }.map(|me| me == m).unwrap_or(false) { return format!("{name}+{off:#x}"); }
    // SAFETY: `m` is the base of a loaded module, and the reference held above keeps it loaded until we return.
    match unsafe { nearest_export(m.0 as *const u8, off as u32) } {
        Some((f, d)) => format!("{name}!{f}+{d:#x}"),
        None => format!("{name}+{off:#x}"),
    }
}

/// The exported function at or before an offset in a loaded DLL (its export table, read from memory).
unsafe fn nearest_export(base: *const u8, off: u32) -> Option<(String, u32)> {
    // SAFETY: the caller passes the base of a loaded module, so its PE headers and export table are mapped there,
    // laid out as the loader checked. Every offset read comes from those headers and points inside the image; the
    // reads are unaligned, and the export name is a null-terminated string in the image.
    unsafe {
        let u32_at = |p: *const u8| (p as *const u32).read_unaligned();
        let u16_at = |p: *const u8| (p as *const u16).read_unaligned();
        if u16_at(base) != 0x5A4D { return None; }
        let nt = base.add(u32_at(base.add(0x3C)) as usize);
        if u32_at(nt) != 0x4550 || u16_at(nt.add(24)) != 0x20B { return None; }
        let (dir, dir_size) = (u32_at(nt.add(24 + 112)), u32_at(nt.add(24 + 116)));
        if dir == 0 { return None; }
        let e = base.add(dir as usize);
        let (names, funcs_at, names_at, ords_at) = (u32_at(e.add(24)), u32_at(e.add(28)), u32_at(e.add(32)), u32_at(e.add(36)));
        let mut best: Option<(u32, u32)> = None; // (the function's offset, its name's)
        for i in 0..names as usize {
            let ord = u16_at(base.add(ords_at as usize + i * 2)) as usize;
            let rva = u32_at(base.add(funcs_at as usize + ord * 4));
            // Inside the export table itself: a forwarder to another DLL, not code.
            if rva >= dir && rva < dir + dir_size { continue; }
            if rva <= off && best.map(|b| rva > b.0).unwrap_or(true) { best = Some((rva, u32_at(base.add(names_at as usize + i * 4)))); }
        }
        let (rva, name) = best?;
        let s = std::ffi::CStr::from_ptr(base.add(name as usize) as *const i8).to_string_lossy().to_string();
        Some((s, off - rva))
    }
}

// ───────────────────────── crashes ─────────────────────────

unsafe extern "system" fn crashed(info: *const EXCEPTION_POINTERS) -> i32 {
    static ONCE: AtomicBool = AtomicBool::new(false);
    if ONCE.swap(true, Relaxed) || info.is_null() { return 0; }
    // SAFETY: `info` is non-null here, and Windows passes the filter an EXCEPTION_POINTERS that stays valid for this call.
    let (rec, ctx) = unsafe { ((*info).ExceptionRecord, (*info).ContextRecord) };
    crate::shell::taskbar::restore_dying();
    if !rec.is_null() {
        // SAFETY: `rec` is non-null and is the exception record Windows keeps alive for this call.
        crate::log(&format!("crash: exception {:#010x} at {}", unsafe { (*rec).ExceptionCode.0 } as u32, describe(unsafe { (*rec).ExceptionAddress } as u64)));
    }
    if !ctx.is_null() {
        // SAFETY: `ctx` is non-null and is the faulting thread's CONTEXT, kept alive by Windows for this call; it's
        // copied out so the walk can change it.
        let mut copy = AlignedContext(unsafe { *ctx });
        let mut frames = [0u64; 48];
        // SAFETY: `copy` is the context at the fault, on this same thread; the filter runs below the faulting frames
        // on the stack, so the stack those frames use is still there while walk reads it.
        let n = unsafe { walk(&mut copy.0, &mut frames, None) };
        write_stack(&frames[..n]);
    }
    0 // EXCEPTION_CONTINUE_SEARCH: Windows ends the app as it would have
}
