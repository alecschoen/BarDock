//! CPU, memory and network use (SysMonitor.cs), sampled every 2 s while something shows them.
#![allow(dead_code)]

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use windows::Wdk::System::SystemInformation::{NtQuerySystemInformation, SYSTEM_INFORMATION_CLASS};
use windows::Win32::Foundation::FILETIME;
use windows::Win32::NetworkManagement::IpHelper::{GetIfEntry2, MIB_IF_ROW2};
use windows::Win32::NetworkManagement::Ndis::{IfOperStatusUp, NET_LUID_LH};
use windows::Win32::System::SystemInformation::MEMORYSTATUSEX;
use windows::Win32::System::Threading::GetSystemTimes;
use windows::Win32::System::WindowsProgramming::SYSTEM_PROCESS_INFORMATION;

use super::util::{log_once, round_even};
use crate::win::GlobalMemoryStatusEx;

#[derive(Clone, Debug, Default)]
pub struct Sample {
    /// 0..100.
    pub cpu: f32,
    pub memory: f32,
    pub mem_used: u64,
    pub mem_total: u64,
    /// Bytes per second, all adapters together.
    pub down: f64,
    pub up: f64,
}

const HISTORY_LENGTH: usize = 30;
/// A sample this long after the last one starts afresh (the monitor was stopped in between), as SysMonitor.Start.
const GAP: Duration = Duration::from_secs(5);

struct State {
    at: Instant,
    /// The system's idle/kernel/user times at the last sample.
    cpu: Option<(u64, u64, u64)>,
    /// Byte counters per interface at the last sample.
    net: HashMap<u64, (u64, u64)>,
    net_at: Instant,
    nics: Vec<u64>,
    nic_age: u32,
    history: Vec<f32>,
    last: Sample,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn ft(f: FILETIME) -> u64 { ((f.dwHighDateTime as u64) << 32) | f.dwLowDateTime as u64 }

/// Take a sample (the first one after a gap reads 0 CPU and network: they need two readings). Cheap.
pub fn sample() -> Sample {
    let mut g = STATE.lock().unwrap_or_else(|e| e.into_inner());
    let now = Instant::now();
    if g.as_ref().map(|s| now.duration_since(s.at) > GAP).unwrap_or(true) {
        let history = g.take().map(|s| s.history).unwrap_or_default();
        *g = Some(State { at: now, cpu: None, net: HashMap::new(), net_at: now, nics: Vec::new(), nic_age: u32::MAX, history, last: Sample::default() });
    }
    let Some(st) = g.as_mut() else { return Sample::default() };
    st.at = now;
    sample_cpu(st);
    sample_memory(st);
    sample_network(st);
    st.last.clone()
}

/// The last 30 CPU samples (oldest first), for the sparkline (SysMonitor.CpuHistory).
pub fn cpu_history() -> Vec<f32> {
    STATE.lock().unwrap_or_else(|e| e.into_inner()).as_ref().map(|s| s.history.clone()).unwrap_or_default()
}

fn sample_cpu(st: &mut State) {
    let (mut i, mut k, mut u) = (FILETIME::default(), FILETIME::default(), FILETIME::default());
    // SAFETY: the three out-pointers are locals that live for the whole call.
    if let Err(e) = unsafe { GetSystemTimes(Some(&mut i), Some(&mut k), Some(&mut u)) } {
        log_once("sysmonitor cpu", e.message());
        return;
    }
    let (idle, kernel, user) = (ft(i), ft(k), ft(u));
    if let Some((pi, pk, pu)) = st.cpu {
        // Kernel time includes idle time.
        let total = kernel.wrapping_sub(pk) as f64 + user.wrapping_sub(pu) as f64;
        let busy = total - idle.wrapping_sub(pi) as f64;
        if total > 0.0 {
            st.last.cpu = (busy / total * 100.0).clamp(0.0, 100.0) as f32;
            st.history.push(st.last.cpu);
            if st.history.len() > HISTORY_LENGTH { st.history.remove(0); }
        }
    }
    st.cpu = Some((idle, kernel, user));
}

fn sample_memory(st: &mut State) {
    let mut ms = MEMORYSTATUSEX { dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    if let Err(e) = GlobalMemoryStatusEx(&mut ms) { log_once("sysmonitor memory", e.message()); return; }
    if ms.ullTotalPhys == 0 { return; }
    st.last.mem_total = ms.ullTotalPhys;
    st.last.mem_used = ms.ullTotalPhys - ms.ullAvailPhys.min(ms.ullTotalPhys);
    st.last.memory = (st.last.mem_used as f64 * 100.0 / st.last.mem_total as f64) as f32;
}

const IF_TYPE_LOOPBACK: u32 = 24;
const IF_TYPE_TUNNEL: u32 = 131;

fn sample_network(st: &mut State) {
    // Listing the adapters is the slow part: do it every 30 seconds; the counters are read each time.
    st.nic_age = st.nic_age.saturating_add(1);
    if st.nic_age > 15 {
        st.nic_age = 0;
        let mut nics = Vec::new();
        let ok = super::netstat::adapters(|a| {
            if a.OperStatus == IfOperStatusUp && a.IfType != IF_TYPE_LOOPBACK && a.IfType != IF_TYPE_TUNNEL {
                // SAFETY: both views of the NET_LUID_LH union are a plain u64, so reading Value is valid for any bits.
                nics.push(unsafe { a.Luid.Value });
            }
        });
        if !ok { log_once("sysmonitor network", "couldn't list the adapters"); }
        st.nics = nics;
    }
    let now = Instant::now();
    let mut next = HashMap::with_capacity(st.nics.len());
    let (mut rx, mut tx) = (0u64, 0u64);
    for &luid in &st.nics {
        let mut row = MIB_IF_ROW2 { InterfaceLuid: NET_LUID_LH { Value: luid }, ..Default::default() };
        // SAFETY: `row` is a local MIB_IF_ROW2 with its InterfaceLuid set, as GetIfEntry2 expects.
        if unsafe { GetIfEntry2(&mut row) }.is_err() { continue; }
        let cur = (row.InOctets, row.OutOctets);
        next.insert(luid, cur);
        // Only adapters seen last time count, so one coming up doesn't look like a burst.
        if let Some(prev) = st.net.get(&luid) {
            rx += cur.0.saturating_sub(prev.0);
            tx += cur.1.saturating_sub(prev.1);
        }
    }
    if !st.net.is_empty() {
        let secs = now.duration_since(st.net_at).as_secs_f64();
        if secs > 0.2 { st.last.down = rx as f64 / secs; st.last.up = tx as f64 / secs; }
    }
    st.net = next;
    st.net_at = now;
}

/// Round half away from zero to one decimal and write it, as .NET's "0.0" format does.
fn one_decimal(x: f64) -> String { format!("{:.1}", (x * 10.0).round() / 10.0) }
fn no_decimals(x: f64) -> String { format!("{:.0}", x.round()) }

/// SysMonitor.Speed: "2.4 MB/s", "312 KB/s". (The C# uses the user's decimal separator; this always writes ".".)
pub fn speed(bps: f64) -> String {
    let kb = bps.max(0.0) / 1024.0;
    if kb < 999.5 { return format!("{:.0} KB/s", round_even(kb)); }
    let mb = kb / 1024.0;
    if mb < 99.95 { return format!("{} MB/s", one_decimal(mb)); }
    if mb < 999.5 { return format!("{} MB/s", no_decimals(mb)); }
    format!("{} GB/s", one_decimal(mb / 1024.0))
}

/// SysMonitor.Size: "7.9 GB", "16 GB" (the memory pill's tooltip).
pub fn size_text(bytes: u64) -> String {
    let gb = bytes as f64 / (1024.0 * 1024.0 * 1024.0);
    format!("{} GB", if gb < 10.0 { one_decimal(gb) } else { no_decimals(gb) })
}

/// SysMonitor.Mb: "312 MB", "1.4 GB" (the Top apps card's memory column).
pub fn mb_text(bytes: u64) -> String {
    let mb = bytes as f64 / (1024.0 * 1024.0);
    if mb >= 1024.0 { format!("{} GB", one_decimal(mb / 1024.0)) } else { format!("{} MB", no_decimals(mb)) }
}

// ───────────────────────── top apps ─────────────────────────

/// An app using the most CPU (the "Top apps" card): name, CPU %, memory bytes.
#[derive(Clone, Debug)]
pub struct TopApp { pub name: String, pub cpu: f32, pub mem: u64 }

struct Proc { name: String, cpu: i64, ws: u64 }

struct Snap { at: Instant, procs: HashMap<usize, Proc> }

static LAST_SNAP: Mutex<Option<Snap>> = Mutex::new(None);

/// Every process: name (without ".exe"), CPU time (100 ns ticks) and working set. Idle and System are left out.
fn snapshot() -> HashMap<usize, Proc> {
    let mut map = HashMap::new();
    let mut size: u32 = 512 * 1024;
    let mut buf: Vec<u64>;
    loop {
        buf = vec![0u64; (size as usize).div_ceil(8)];
        let mut need = 0u32;
        // SAFETY: `buf` holds size.div_ceil(8) u64s, so it has at least `size` writable bytes.
        let st = unsafe { NtQuerySystemInformation(SYSTEM_INFORMATION_CLASS(5), buf.as_mut_ptr() as *mut _, size, &mut need) };
        if st.0 == 0 { break; }
        // STATUS_INFO_LENGTH_MISMATCH: grow and try again.
        if st.0 as u32 == 0xC000_0004 && size < 64 * 1024 * 1024 { size = need.max(size * 2) + 64 * 1024; continue; }
        log_once("sysmonitor top apps", format!("0x{:08X}", st.0 as u32));
        return map;
    }
    let base = buf.as_ptr() as *const u8;
    let mut off = 0usize;
    let end = buf.len() * 8;
    loop {
        if off + std::mem::size_of::<SYSTEM_PROCESS_INFORMATION>() > end { break; }
        // SAFETY: the entry lies inside `buf` (checked above), which is 8-aligned like the struct.
        let p = unsafe { &*(base.add(off) as *const SYSTEM_PROCESS_INFORMATION) };
        let pid = p.UniqueProcessId.0 as usize;
        if pid != 0 && pid != 4 && !p.ImageName.Buffer.is_null() {
            // A UNICODE_STRING: Length bytes, with no promise of a 0 after them.
            // SAFETY: Windows points Buffer at Length bytes of the name, inside the same answer.
            let name = String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(p.ImageName.Buffer.0, p.ImageName.Length as usize / 2) });
            let name = match name.len().checked_sub(4) {
                Some(i) if name.is_char_boundary(i) && name[i..].eq_ignore_ascii_case(".exe") => name[..i].to_string(),
                _ => name,
            };
            let r = &p.Reserved1;
            let user = i64::from_le_bytes(r[32..40].try_into().unwrap_or_default());
            let kernel = i64::from_le_bytes(r[40..48].try_into().unwrap_or_default());
            map.insert(pid, Proc { name, cpu: user + kernel, ws: p.WorkingSetSize as u64 });
        }
        if p.NextEntryOffset == 0 { break; }
        off += p.NextEntryOffset as usize;
        if off >= buf.len() * 8 { break; }
    }
    map
}

/// The apps using the most processor and the most memory (SysMonitor.Measure): the CPU time used since the last
/// call, per app name, so an app made of many processes (a browser) counts once. The first call (or one after a
/// gap of over 10 s) measures over a second. Blocks: through `work::run`.
pub fn top_usage(n: usize) -> (Vec<TopApp>, Vec<TopApp>) {
    let mut g = LAST_SNAP.lock().unwrap_or_else(|e| e.into_inner());
    let prev = match g.take() {
        Some(s) if s.at.elapsed() <= Duration::from_secs(10) => s,
        _ => {
            let s = Snap { at: Instant::now(), procs: snapshot() };
            std::thread::sleep(Duration::from_secs(1));
            s
        }
    };
    let cur = Snap { at: Instant::now(), procs: snapshot() };
    let secs = cur.at.duration_since(prev.at).as_secs_f64().max(0.001);
    let cores = std::thread::available_parallelism().map(|c| c.get()).unwrap_or(1).max(1) as f64;

    // Group by name (ignoring case), keeping the first spelling seen.
    let mut names: HashMap<String, String> = HashMap::new();
    let mut cpu: HashMap<String, f64> = HashMap::new();
    let mut mem: HashMap<String, u64> = HashMap::new();
    for (pid, p) in &cur.procs {
        let key = p.name.to_lowercase();
        names.entry(key.clone()).or_insert_with(|| p.name.clone());
        *mem.entry(key.clone()).or_default() += p.ws;
        let Some(old) = prev.procs.get(pid) else { continue };
        if p.cpu < 0 || old.cpu < 0 || old.name != p.name { continue; }
        let used = (p.cpu - old.cpu).max(0) as f64 / 10_000_000.0;
        *cpu.entry(key).or_default() += used / (secs * cores) * 100.0;
    }
    *g = Some(cur);

    let app = |k: &String| TopApp {
        name: names.get(k).cloned().unwrap_or_else(|| k.clone()),
        cpu: cpu.get(k).copied().unwrap_or(0.0).min(100.0) as f32,
        mem: mem.get(k).copied().unwrap_or(0),
    };
    let mut by_cpu: Vec<(&String, f64)> = cpu.iter().filter(|(_, v)| **v >= 0.05).map(|(k, v)| (k, *v)).collect();
    by_cpu.sort_by(|a, b| b.1.total_cmp(&a.1));
    let cpu_top = by_cpu.into_iter().take(n).map(|(k, _)| app(k)).collect();
    let mut by_mem: Vec<(&String, u64)> = mem.iter().map(|(k, v)| (k, *v)).collect();
    by_mem.sort_by(|a, b| b.1.cmp(&a.1));
    let mem_top = by_mem.into_iter().take(n).map(|(k, _)| app(k)).collect();
    (cpu_top, mem_top)
}

/// The apps using the most CPU since the last call (SysMonitor's top apps). Blocks ~ms (a second on the first
/// call): through `work::run`. `top_usage` also gives the memory list.
pub fn top_apps(n: usize) -> Vec<TopApp> { top_usage(n).0 }
