//! The 3D printer in the clock island (Printer.cs's PrinterWatcher): follows a printer on the local network, a
//! Bambu Lab printer over its MQTT service (TLS, port 8883) or Klipper (Moonraker) and OctoPrint over HTTP, and
//! pauses, resumes or stops its print. The work runs on worker threads; the status arrives on the UI thread.
#![allow(dead_code)]

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use serde_json::Value;

use super::mqtt::{self, Mqtt, Stop};
use super::{http, rt};
use crate::settings::{log, PrinterSettings};

/// What the printer is doing, as last heard (Printer.cs's PrintStatus, field for field).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PrintStatus {
    /// BarDock is talking to the printer. When false, `error` says why (or it hasn't connected yet).
    pub connected: bool,
    /// A job is under way, paused or not.
    pub printing: bool,
    pub paused: bool,
    /// The last job finished (or failed / was stopped). Stays set until the next job starts.
    pub finished: bool,
    pub failed: bool,
    pub job_name: String,
    /// 0 to 100.
    pub percent: f64,
    pub remaining: Option<Duration>,
    pub layer: Option<i32>,
    pub total_layers: Option<i32>,
    pub nozzle: Option<f64>,
    pub nozzle_target: Option<f64>,
    pub bed: Option<f64>,
    pub bed_target: Option<f64>,
    /// Short and user-facing, e.g. "Wrong access code" or "Can't reach 192.168.1.20".
    pub error: Option<String>,
}

// ---- the UI thread's side ----

struct Watcher {
    shared: Arc<Shared>,
    settings: PrinterSettings,
    status: PrintStatus,
}

#[derive(Default)]
struct UiState {
    watcher: Option<Watcher>,
    listeners: Vec<Rc<dyn Fn()>>,
    tests: Vec<(u64, Box<dyn FnOnce(Option<String>)>)>,
    next_test: u64,
}

thread_local! { static UI: RefCell<UiState> = RefCell::new(UiState::default()); }

/// Start, stop or restart the watcher to match the settings (Hub.ApplyExtras): it runs while the 3D printer is
/// on and has an address, and starts afresh when the printer's settings change. When it starts or stops, the
/// `on_change` callbacks run (soon, from the message loop), since `status()` changed with it.
pub fn apply() {
    let s = crate::ui::settings();
    let want = s.printer_3d && !s.printer.host.trim().is_empty();
    let changed = UI.with(|u| {
        let mut u = u.borrow_mut();
        let mut changed = false;
        if let Some(w) = &u.watcher {
            if !want || w.settings != s.printer {
                w.shared.dispose();
                u.watcher = None;
                changed = true;
            }
        }
        if want && u.watcher.is_none() {
            u.watcher = Some(Watcher { shared: start(&s.printer), settings: s.printer.clone(), status: PrintStatus::default() });
            changed = true;
        }
        changed
    });
    if changed { rt::post(notify); }
}

/// The last known state; None when no printer is set up.
pub fn status() -> Option<PrintStatus> {
    UI.with(|u| u.borrow().watcher.as_ref().map(|w| w.status.clone()))
}

/// Call `f` (on the UI thread) after the status changes.
pub fn on_change(f: impl Fn() + 'static) {
    UI.with(|u| u.borrow_mut().listeners.push(Rc::new(f)));
}

pub fn pause() { command("pause"); }
pub fn resume() { command("resume"); }
pub fn stop() { command("stop"); }

/// "Test connection": `done(None)` when the printer answers, otherwise `done(Some(what's wrong))`. Gives up
/// after 12 s with "Cancelled", as Settings' test does.
pub fn test(s: PrinterSettings, done: impl FnOnce(Option<String>) + 'static) {
    let id = UI.with(|u| {
        let mut u = u.borrow_mut();
        u.next_test += 1;
        let id = u.next_test;
        u.tests.push((id, Box::new(done)));
        id
    });
    let (kind, host, serial, secret) = (s.kind.trim().to_lowercase(), s.host.trim().to_string(), s.serial.trim().to_string(), s.secret().trim().to_string());
    let deadline = Instant::now() + Duration::from_secs(12);
    std::thread::spawn(move || {
        let r = test_blocking(&kind, &host, &serial, &secret, deadline);
        rt::post(move || {
            let cb = UI.with(|u| {
                let mut u = u.borrow_mut();
                let i = u.tests.iter().position(|t| t.0 == id)?;
                Some(u.tests.remove(i).1)
            });
            if let Some(cb) = cb { cb(r); }
        });
    });
}

fn notify() {
    let ls = UI.with(|u| u.borrow().listeners.clone());
    for f in ls { f(); }
}

/// A status from the worker: shown if it's still this watcher's and differs from the last (C#'s Post + SameAs).
fn deliver(sh: &Arc<Shared>, s: PrintStatus) {
    let sh = sh.clone();
    rt::post(move || {
        let changed = UI.with(|u| {
            let mut u = u.borrow_mut();
            match u.watcher.as_mut() {
                Some(w) if Arc::ptr_eq(&w.shared, &sh) && !sh.stopped() && w.status != s => { w.status = s; true }
                _ => false,
            }
        });
        if changed { notify(); }
    });
}

fn command(what: &'static str) {
    let Some(sh) = UI.with(|u| u.borrow().watcher.as_ref().map(|w| w.shared.clone())) else { return };
    if sh.stopped() { return; }
    std::thread::spawn(move || {
        let r = match sh.kind.as_str() {
            "bambu" => {
                let m = sh.mqtt.lock().unwrap_or_else(|e| e.into_inner()).clone();
                let Some(m) = m else { log(&format!("printer {what}: not connected")); return };
                m.publish(&format!("device/{}/request", sh.serial),
                    &format!("{{\"print\":{{\"sequence_id\":\"0\",\"command\":\"{what}\",\"param\":\"\"}}}}")).map_err(Fail::Mqtt)
            }
            "moonraker" => request("POST", &format!("{}/printer/print/{}", sh.base, if what == "stop" { "cancel" } else { what }), &sh.secret, None).map(|_| ()),
            "octoprint" => {
                let body = if what == "stop" { "{\"command\":\"cancel\"}".to_string() } else { format!("{{\"command\":\"pause\",\"action\":\"{what}\"}}") };
                request("POST", &format!("{}/api/job", sh.base), &sh.secret, Some(body.as_bytes())).map(|_| ())
            }
            _ => Ok(()),
        };
        match r {
            Ok(()) => sh.wake(),
            Err(_) if sh.stopped() => {}
            Err(e) => log(&format!("printer {what}: {}", describe(&e, &sh.kind, &sh.host))),
        }
    });
}

// ---- shared with the worker ----

struct Shared {
    kind: String,
    host: String,
    serial: String,
    secret: String,
    base: String,
    stop: AtomicBool,
    /// Set by a command, to poll again now (C#'s _wake semaphore).
    woken: Mutex<bool>,
    cv: Condvar,
    /// The Bambu connection while there is one, for commands and for closing it.
    mqtt: Mutex<Option<Arc<Mqtt>>>,
}

impl Shared {
    fn stopped(&self) -> bool { self.stop.load(Ordering::SeqCst) }

    fn wake(&self) {
        *self.woken.lock().unwrap_or_else(|e| e.into_inner()) = true;
        self.cv.notify_all();
    }

    /// Wait `d`, less if stopped (or, with `wakeable`, woken). True when stopped.
    fn sleep(&self, d: Duration, wakeable: bool) -> bool {
        let until = Instant::now() + d;
        let mut w = self.woken.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if self.stopped() { return true; }
            if wakeable && *w { *w = false; return false; }
            let now = Instant::now();
            if now >= until { return false; }
            w = self.cv.wait_timeout(w, until - now).unwrap_or_else(|e| e.into_inner()).0;
        }
    }

    /// Stop everything (C#'s Dispose).
    fn dispose(&self) {
        {
            let _g = self.woken.lock().unwrap_or_else(|e| e.into_inner());
            self.stop.store(true, Ordering::SeqCst);
            self.cv.notify_all();
        }
        let m = self.mqtt.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if let Some(m) = m { m.close(); }
    }
}

fn start(s: &PrinterSettings) -> Arc<Shared> {
    let host = s.host.trim().to_string();
    let sh = Arc::new(Shared {
        kind: s.kind.trim().to_lowercase(), base: base_url(&host), host, serial: s.serial.trim().to_string(),
        secret: s.secret().trim().to_string(), stop: AtomicBool::new(false), woken: Mutex::new(false), cv: Condvar::new(),
        mqtt: Mutex::new(None),
    });
    let w = sh.clone();
    let _ = std::thread::Builder::new().name("printer".into()).spawn(move || run(w));
    sh
}

// ---- the worker ----

#[derive(Clone, Copy, PartialEq, Debug, Default)]
enum Phase { #[default] Idle, Printing, Paused, Finished, Failed }

/// One reading from any kind of printer, before "finished stays finished" is applied.
#[derive(Default, Debug)]
struct Reading {
    phase: Phase,
    job: String,
    percent: f64,
    remaining: Option<Duration>,
    layer: Option<i32>,
    total_layers: Option<i32>,
    nozzle: Option<f64>,
    nozzle_target: Option<f64>,
    bed: Option<f64>,
    bed_target: Option<f64>,
}

/// What went wrong (the exceptions Printer.cs's Describe tells apart).
#[derive(Debug)]
enum Fail {
    /// Already worded for the user (PrinterException).
    Said(String),
    /// The server answered with this status (HttpRequestException with a StatusCode).
    Status(u32),
    /// The request didn't get an answer (HttpRequestException / a timeout), with WinHTTP's words for the log.
    Net(Net, String),
    Mqtt(mqtt::Error),
    /// Not the JSON expected (JsonException, InvalidDataException).
    Bad(String),
    /// Anything else: its message is shown.
    Other(String),
    Cancelled,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Net { NotFound, Refused, Timeout, Unreachable }

const PUSH_ALL: &str = "{\"pushing\":{\"sequence_id\":\"0\",\"command\":\"pushall\"}}";

/// The loop's own state (C#'s fields "owned by the background loop").
struct Core {
    sh: Arc<Shared>,
    last: PrintStatus,
    ended: Option<Phase>,
    octo_active: bool,
    got_report: bool,
    logged: Option<String>,
}

fn run(sh: Arc<Shared>) {
    let mut c = Core { sh: sh.clone(), last: PrintStatus::default(), ended: None, octo_active: false, got_report: false, logged: None };
    if let Some(m) = missing(&sh.kind, &sh.host, &sh.serial, &sh.secret) { c.publish_error(m, None); return; }
    if sh.kind == "bambu" { run_bambu(&mut c) } else { run_http(&mut c) }
}

impl Core {
    fn publish(&mut self, r: Reading) {
        let active = matches!(r.phase, Phase::Printing | Phase::Paused);
        if active { self.ended = None; } else if matches!(r.phase, Phase::Finished | Phase::Failed) { self.ended = Some(r.phase); }
        let mut s = PrintStatus {
            connected: true,
            printing: active,
            paused: r.phase == Phase::Paused,
            finished: self.ended == Some(Phase::Finished),
            failed: self.ended == Some(Phase::Failed),
            job_name: r.job,
            percent: r.percent.clamp(0.0, 100.0),
            remaining: if active { r.remaining } else { None },
            layer: r.layer,
            total_layers: r.total_layers,
            nozzle: r.nozzle, nozzle_target: r.nozzle_target, bed: r.bed, bed_target: r.bed_target,
            error: None,
        };
        // After a job the printer may forget its name and progress (Klipper does on a reset): keep showing them.
        if !active && self.ended.is_some() && s.job_name.is_empty() {
            s.job_name = self.last.job_name.clone();
            s.percent = self.last.percent;
            s.layer = s.layer.or(self.last.layer);
            s.total_layers = s.total_layers.or(self.last.total_layers);
        }
        if self.ended == Some(Phase::Finished) { s.percent = 100.0; }
        if !active && self.ended.is_none() { s.layer = None; s.total_layers = None; }
        self.post(s);
    }

    fn publish_error(&mut self, msg: String, why: Option<&Fail>) {
        let mut s = self.last.clone();
        s.connected = false;
        s.printing = false;
        s.paused = false;
        s.remaining = None;
        s.error = Some(msg.clone());
        self.post(s);
        self.log_once(msg, why);
    }

    fn post(&mut self, s: PrintStatus) {
        if self.sh.stopped() { return; }
        self.last = s.clone();
        deliver(&self.sh, s);
    }

    fn log_once(&mut self, msg: String, why: Option<&Fail>) {
        if self.logged.as_deref() == Some(msg.as_str()) { return; }
        log(&format!("printer: {msg}{}", why.map(detail).unwrap_or_default()));
        self.logged = Some(msg);
    }

    fn connected(&mut self) { self.logged = None; }
}

fn missing(kind: &str, host: &str, serial: &str, secret: &str) -> Option<String> {
    let m = if !matches!(kind, "bambu" | "moonraker" | "octoprint") { "Choose the kind of printer" }
        else if host.is_empty() { "Enter the printer's address" }
        else if kind != "bambu" && !valid_url(&base_url(host)) { "That address doesn't look right" }
        else if kind == "bambu" && serial.is_empty() { "Enter the printer's serial number" }
        else if kind == "bambu" && secret.is_empty() { "Enter the printer's access code" }
        else if kind == "octoprint" && secret.is_empty() { "Enter OctoPrint's API key" }
        else { return None };
    Some(m.into())
}

fn base_url(host: &str) -> String {
    let h = host.trim().trim_end_matches('/');
    if h.contains("://") { h.to_string() } else { format!("http://{h}") }
}

/// Roughly .NET's Uri.TryCreate(url, UriKind.Absolute): a scheme, "://", a host without spaces or stray
/// characters, and a port that's a number up to 65535.
fn valid_url(u: &str) -> bool {
    let Some(i) = u.find("://") else { return false };
    let scheme = &u[..i];
    if !scheme.starts_with(|c: char| c.is_ascii_alphabetic()) || !scheme.chars().all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c)) { return false; }
    let rest = &u[i + 3..];
    let auth = &rest[..rest.find(['/', '?', '#']).unwrap_or(rest.len())];
    let hp = auth.rsplit_once('@').map_or(auth, |x| x.1);
    let (host, port) = if let Some(v6) = hp.strip_prefix('[') {
        let Some((h, after)) = v6.split_once(']') else { return false };
        if h.parse::<std::net::Ipv6Addr>().is_err() { return false; }
        match after.strip_prefix(':') { Some(p) => ("v6", Some(p)), None if after.is_empty() => ("v6", None), None => return false }
    } else {
        match hp.rsplit_once(':') { Some((h, p)) => (h, Some(p)), None => (hp, None) }
    };
    if host.is_empty() || host.chars().any(|c| c.is_whitespace() || c.is_control() || "<>\"{}|\\^`:%[]".contains(c)) { return false; }
    match port {
        Some(p) if !p.is_empty() => p.len() <= 5 && p.chars().all(|c| c.is_ascii_digit()) && p.parse::<u32>().is_ok_and(|n| n <= 65535),
        _ => true,
    }
}

fn describe(f: &Fail, kind: &str, host: &str) -> String {
    let brand = match kind { "octoprint" => "OctoPrint", "moonraker" => "Moonraker", _ => "a Bambu Lab printer" };
    match f {
        Fail::Said(m) => m.clone(),
        Fail::Status(code) => match code {
            401 | 403 => if kind == "octoprint" { "Wrong API key".into() } else { "Moonraker wants an API key (or add this PC to its trusted clients)".into() },
            404 => format!("{host} doesn't look like {brand}"),
            503 if kind == "moonraker" => "Klipper isn't ready".into(),
            c => format!("{host} answered {c} {}", status_name(*c)),
        },
        Fail::Net(Net::NotFound, _) => format!("Can't find {host}"),
        Fail::Net(Net::Refused, _) => format!("{host} refused the connection"),
        Fail::Net(Net::Timeout, _) => format!("{host} didn't answer"),
        Fail::Net(Net::Unreachable, _) => format!("Can't reach {host}"),
        Fail::Mqtt(e) => match e {
            mqtt::Error::Said(m) => m.clone(),
            mqtt::Error::Socket(se) => match se.raw_os_error() {
                // WSAHOST_NOT_FOUND, WSANO_DATA, WSATRY_AGAIN
                Some(11001 | 11004 | 11002) => format!("Can't find {host}"),
                _ if se.kind() == std::io::ErrorKind::ConnectionRefused => format!("{host} refused the connection"),
                _ => format!("Can't reach {host}"),
            },
            mqtt::Error::Tls(_) => format!("Couldn't make a secure connection to {host}"),
            mqtt::Error::Lost(_) => format!("Lost the connection to {host}"),
            mqtt::Error::Bad(_) => format!("{host} sent something unexpected"),
            mqtt::Error::Cancelled => format!("{host} didn't answer"),
        },
        Fail::Bad(_) => format!("{host} sent something unexpected"),
        Fail::Other(m) => m.trim_end_matches('.').to_string(),
        Fail::Cancelled => format!("{host} didn't answer"),
    }
}

/// For the log: what lay behind the message (C# adds the exception's type and message).
fn detail(f: &Fail) -> String {
    match f {
        Fail::Said(_) | Fail::Mqtt(mqtt::Error::Said(_)) => String::new(),
        Fail::Status(c) => format!(" (HTTP {c})"),
        Fail::Net(_, w) => format!(" (WinHTTP: {})", w.trim_end_matches('.')),
        Fail::Mqtt(mqtt::Error::Socket(e)) => format!(" (socket: {})", e.to_string().trim_end_matches('.')),
        Fail::Mqtt(mqtt::Error::Tls(m)) => format!(" (TLS: {})", m.trim_end_matches('.')),
        Fail::Mqtt(mqtt::Error::Lost(e)) => format!(" (IO: {})", e.to_string().trim_end_matches('.')),
        Fail::Mqtt(mqtt::Error::Bad(m)) => format!(" (invalid data: {m})"),
        Fail::Bad(m) => format!(" (JSON: {})", m.trim_end_matches('.')),
        Fail::Other(m) => format!(" ({})", m.trim_end_matches('.')),
        Fail::Mqtt(mqtt::Error::Cancelled) | Fail::Cancelled => " (cancelled)".into(),
    }
}

/// .NET's HttpStatusCode names, as `{code}` prints them.
fn status_name(c: u32) -> String {
    let n = match c {
        100 => "Continue", 101 => "SwitchingProtocols", 102 => "Processing", 103 => "EarlyHints",
        200 => "OK", 201 => "Created", 202 => "Accepted", 203 => "NonAuthoritativeInformation", 204 => "NoContent",
        205 => "ResetContent", 206 => "PartialContent", 207 => "MultiStatus", 208 => "AlreadyReported", 226 => "IMUsed",
        300 => "Ambiguous", 301 => "Moved", 302 => "Redirect", 303 => "RedirectMethod", 304 => "NotModified",
        305 => "UseProxy", 306 => "Unused", 307 => "RedirectKeepVerb", 308 => "PermanentRedirect",
        400 => "BadRequest", 401 => "Unauthorized", 402 => "PaymentRequired", 403 => "Forbidden", 404 => "NotFound",
        405 => "MethodNotAllowed", 406 => "NotAcceptable", 407 => "ProxyAuthenticationRequired", 408 => "RequestTimeout",
        409 => "Conflict", 410 => "Gone", 411 => "LengthRequired", 412 => "PreconditionFailed",
        413 => "RequestEntityTooLarge", 414 => "RequestUriTooLong", 415 => "UnsupportedMediaType",
        416 => "RequestedRangeNotSatisfiable", 417 => "ExpectationFailed", 421 => "MisdirectedRequest",
        422 => "UnprocessableEntity", 423 => "Locked", 424 => "FailedDependency", 426 => "UpgradeRequired",
        428 => "PreconditionRequired", 429 => "TooManyRequests", 431 => "RequestHeaderFieldsTooLarge",
        451 => "UnavailableForLegalReasons", 500 => "InternalServerError", 501 => "NotImplemented", 502 => "BadGateway",
        503 => "ServiceUnavailable", 504 => "GatewayTimeout", 505 => "HttpVersionNotSupported",
        506 => "VariantAlsoNegotiates", 507 => "InsufficientStorage", 508 => "LoopDetected", 510 => "NotExtended",
        511 => "NetworkAuthenticationRequired",
        _ => return c.to_string(),
    };
    n.into()
}

// ---- Moonraker and OctoPrint ----

fn run_http(c: &mut Core) {
    let sh = c.sh.clone();
    loop {
        if sh.stopped() { return; }
        let mut active = false;
        match read_http(&sh.kind, &sh.base, &sh.secret, c.octo_active) {
            Ok(r) => {
                if sh.stopped() { return; }
                active = matches!(r.phase, Phase::Printing | Phase::Paused);
                if sh.kind == "octoprint" { c.octo_active = active; }
                c.publish(r);
                c.connected();
            }
            Err(e) => {
                if sh.stopped() { return; }
                let msg = describe(&e, &sh.kind, &sh.host);
                c.publish_error(msg, Some(&e));
            }
        }
        if sh.sleep(Duration::from_secs(if active { 5 } else { 30 }), true) { return; }
    }
}

fn read_http(kind: &str, base: &str, secret: &str, octo_was_active: bool) -> Result<Reading, Fail> {
    if kind == "octoprint" { read_octoprint(base, secret, octo_was_active) } else { read_moonraker(base, secret) }
}

fn read_moonraker(base: &str, secret: &str) -> Result<Reading, Fail> {
    let doc = get_json(&format!("{base}/printer/objects/query?print_stats&display_status&extruder&heater_bed&virtual_sdcard"), secret)?;
    moonraker_reading(&doc)
}

fn moonraker_reading(doc: &Value) -> Result<Reading, Fail> {
    let st = child(child(Some(doc), "result"), "status");
    if !st.is_some_and(Value::is_object) { return Err(Fail::Bad("no status".into())); }
    let ps = child(st, "print_stats");
    let mut r = Reading {
        phase: match text(ps, "state").unwrap_or_default().to_lowercase().as_str() {
            "printing" => Phase::Printing,
            "paused" => Phase::Paused,
            "complete" => Phase::Finished,
            "error" | "cancelled" => Phase::Failed,
            _ => Phase::Idle,
        },
        job: clean_name(text(ps, "filename").as_deref()),
        ..Default::default()
    };
    // Slicers that send M73 fill display_status; otherwise go by how far through the file it is.
    let mut p = num(child(st, "display_status"), "progress").unwrap_or(0.0);
    if p <= 0.0 { p = num(child(st, "virtual_sdcard"), "progress").unwrap_or(0.0); }
    r.percent = p * 100.0;
    let took = num(ps, "print_duration").unwrap_or(0.0);
    if p > 0.005 && took > 0.0 { r.remaining = Some(span(took * (1.0 - p) / p, 1e7)?); }
    let info = child(ps, "info");
    r.layer = int(info, "current_layer");
    r.total_layers = int(info, "total_layer");
    if r.total_layers.is_some_and(|t| t <= 0) { r.layer = None; r.total_layers = None; }
    let ex = child(st, "extruder");
    r.nozzle = num(ex, "temperature");
    r.nozzle_target = num(ex, "target");
    let bed = child(st, "heater_bed");
    r.bed = num(bed, "temperature");
    r.bed_target = num(bed, "target");
    Ok(r)
}

fn read_octoprint(base: &str, secret: &str, was_active: bool) -> Result<Reading, Fail> {
    let mut r = octoprint_job(&get_json(&format!("{base}/api/job"), secret)?, was_active)?;
    // 409 while OctoPrint isn't connected to the printer: no temperatures then.
    if let Ok(doc) = get_json(&format!("{base}/api/printer?exclude=sd,state"), secret) { octoprint_temps(&doc, &mut r); }
    Ok(r)
}

fn octoprint_job(root: &Value, was_active: bool) -> Result<Reading, Fail> {
    let root = Some(root);
    let mut r = Reading::default();
    let state = text(root, "state").unwrap_or_default();
    let progress = child(root, "progress");
    let done = num(progress, "completion").unwrap_or(0.0);
    let file = child(child(root, "job"), "file");
    r.job = clean_name(text(file, "display").or_else(|| text(file, "name")).as_deref());
    r.percent = done;
    let starts = |p: &str| state.len() >= p.len() && state.is_char_boundary(p.len()) && state[..p.len()].eq_ignore_ascii_case(p);
    r.phase = if starts("Paus") { Phase::Paused }
        else if starts("Printing") || starts("Starting") || starts("Finishing") || starts("Resuming") || starts("Cancelling") { Phase::Printing }
        // OctoPrint has no "finished" state: it goes back to Operational, at 100 % when the job ran to the end.
        else if starts("Operational") && !r.job.is_empty() && done >= 99.9 { Phase::Finished }
        else if was_active { Phase::Failed }
        else { Phase::Idle };
    if let Some(left) = num(progress, "printTimeLeft") { if left > 0.0 { r.remaining = Some(span(left, 1e7)?); } }
    Ok(r)
}

fn octoprint_temps(doc: &Value, r: &mut Reading) {
    let t = child(Some(doc), "temperature");
    let tool = child(t, "tool0");
    r.nozzle = num(tool, "actual");
    r.nozzle_target = num(tool, "target");
    let bed = child(t, "bed");
    r.bed = num(bed, "actual");
    r.bed_target = num(bed, "target");
}

fn get_json(url: &str, secret: &str) -> Result<Value, Fail> {
    let r = request("GET", url, secret, None)?;
    parse_json(&r.body)
}

fn parse_json(b: &[u8]) -> Result<Value, Fail> {
    let b = b.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(b);
    serde_json::from_slice(b).map_err(|e| Fail::Bad(e.to_string()))
}

/// One request with the API key, 5 s at most (C#'s HttpClient); a status other than 2xx is a failure.
fn request(method: &str, url: &str, secret: &str, json: Option<&[u8]>) -> Result<http::Response, Fail> {
    let scheme = url.split("://").next().unwrap_or("").to_ascii_lowercase();
    if scheme != "http" && scheme != "https" { return Err(Fail::Other(format!("The '{scheme}' scheme is not supported."))); }
    if secret.contains(['\r', '\n', '\0']) { return Err(Fail::Other("New-line or NUL characters are not allowed in header values.".into())); }
    let mut headers = Vec::new();
    if !secret.is_empty() { headers.push(format!("X-Api-Key: {secret}")); }
    if json.is_some() { headers.push("Content-Type: application/json; charset=utf-8".into()); }
    let r = http::send(&http::Request { method, url, headers, body: json, timeout_s: 5, insecure: false, decompress: false })
        .map_err(|e| net_fail(e, url))?;
    if !r.ok() { return Err(Fail::Status(r.status)); }
    Ok(r)
}

/// Sort WinHTTP's error (its HRESULT is in the text) the way .NET's would come out.
fn net_fail(e: String, url: &str) -> Fail {
    if e.starts_with("bad url") { return Fail::Said("That address doesn't look right".into()); }
    let kind = if e.contains("0x80072EE7") { Net::NotFound } // ERROR_WINHTTP_NAME_NOT_RESOLVED
        else if e.contains("0x80072EE2") { Net::Timeout } // ERROR_WINHTTP_TIMEOUT
        else if e.contains("0x80072EFD") { refused_or_unreachable(url) } // ERROR_WINHTTP_CANNOT_CONNECT
        else { Net::Unreachable };
    Fail::Net(kind, e)
}

/// WinHTTP says "can't connect" both when the connection was refused and when nothing answered; .NET tells them
/// apart, so ask the socket once.
fn refused_or_unreachable(url: &str) -> Net {
    use std::net::{TcpStream, ToSocketAddrs};
    let Some((scheme, rest)) = url.split_once("://") else { return Net::Unreachable };
    let auth = &rest[..rest.find(['/', '?', '#']).unwrap_or(rest.len())];
    let hp = auth.rsplit_once('@').map_or(auth, |x| x.1);
    let default = if scheme.eq_ignore_ascii_case("https") { 443 } else { 80 };
    let (host, port) = if let Some(v6) = hp.strip_prefix('[') {
        let Some((h, after)) = v6.split_once(']') else { return Net::Unreachable };
        (h, after.strip_prefix(':').and_then(|p| p.parse().ok()).unwrap_or(default))
    } else {
        match hp.rsplit_once(':') { Some((h, p)) => (h, p.parse().unwrap_or(default)), None => (hp, default) }
    };
    let Some(addr) = (host, port).to_socket_addrs().ok().and_then(|mut a| a.next()) else { return Net::Unreachable };
    match TcpStream::connect_timeout(&addr, Duration::from_secs(5)) {
        Err(e) if e.kind() == std::io::ErrorKind::ConnectionRefused => Net::Refused,
        _ => Net::Unreachable,
    }
}

// ---- Bambu Lab ----

fn run_bambu(c: &mut Core) {
    let sh = c.sh.clone();
    let waits = [5u64, 15, 60];
    let mut attempt = 0usize;
    loop {
        if sh.stopped() { return; }
        if let Err(e) = bambu_session(c) {
            if sh.stopped() || matches!(e, Fail::Cancelled | Fail::Mqtt(mqtt::Error::Cancelled)) { return; }
            let msg = describe(&e, &sh.kind, &sh.host);
            c.publish_error(msg, Some(&e));
        }
        if c.got_report { attempt = 0; }
        let wait = waits[attempt.min(waits.len() - 1)];
        attempt += 1;
        if sh.sleep(Duration::from_secs(wait), false) { return; }
    }
}

fn bambu_session(c: &mut Core) -> Result<(), Fail> {
    c.got_report = false;
    let sh = c.sh.clone();
    let stop = Stop { flag: &sh.stop, deadline: None };
    let m = Arc::new(Mqtt::open(&sh.host, "bblp", &sh.secret, &stop).map_err(Fail::Mqtt)?);
    *sh.mqtt.lock().unwrap_or_else(|e| e.into_inner()) = Some(m.clone());
    let mut subscribed = false;
    let r = if sh.stopped() { Ok(()) } else { bambu_talk(c, &m, &stop, &mut subscribed) };
    *sh.mqtt.lock().unwrap_or_else(|e| e.into_inner()) = None;
    m.close();
    match r {
        Err(_) if sh.stopped() => Err(Fail::Cancelled),
        Err(Fail::Mqtt(mqtt::Error::Lost(_))) if subscribed && !c.got_report => Err(Fail::Said("The printer hung up: check the serial number".into())),
        r => r,
    }
}

/// Subscribe, ask for everything, then read reports for as long as the connection lasts. Every 5 s (C#'s
/// WatchAsync) it pings when 30 s went by since the last ping, and drops a connection that went quiet or never
/// sent a report.
fn bambu_talk(c: &mut Core, m: &Mqtt, stop: &Stop, subscribed: &mut bool) -> Result<(), Fail> {
    let sh = c.sh.clone();
    let report = format!("device/{}/report", sh.serial);
    m.subscribe(&report, stop).map_err(Fail::Mqtt)?;
    *subscribed = true;
    m.publish(&format!("device/{}/request", sh.serial), PUSH_ALL).map_err(Fail::Mqtt)?;
    let started = Instant::now();
    let mut last_ping = started;
    let mut next_tick = started + Duration::from_secs(5);
    let mut watching = true;
    let mut state = BambuState::default();
    loop {
        if let Some((topic, payload)) = m.read_publish(Some(next_tick)).map_err(Fail::Mqtt)? {
            if topic == report {
                let doc = parse_json(&payload)?;
                if let Some(print) = doc.get("print").filter(|p| p.is_object()) {
                    state.merge(print);
                    if !c.got_report { c.got_report = true; c.connected(); }
                    c.publish(state.to_reading()?);
                }
            }
        }
        if sh.stopped() { return Err(Fail::Cancelled); }
        while Instant::now() >= next_tick {
            next_tick += Duration::from_secs(5);
            if !watching { continue; }
            let now = Instant::now();
            if !c.got_report && now - started > Duration::from_secs(20) {
                m.close();
                return Err(Fail::Said("No reports from the printer: check the serial number".into()));
            }
            if now.saturating_duration_since(m.last_received()) > Duration::from_secs(75) {
                m.close();
                return Err(Fail::Said(format!("{} stopped answering", sh.host)));
            }
            if now - last_ping >= Duration::from_secs(30) {
                last_ping = now;
                // A failed ping ends the watch, as in C# (reading will fail soon enough).
                if m.ping().is_err() { watching = false; }
            }
        }
    }
}

fn test_bambu(host: &str, serial: &str, secret: &str, stop: &Stop) -> Result<(), Fail> {
    let report = format!("device/{serial}/report");
    let m = Mqtt::open(host, "bblp", secret, stop).map_err(Fail::Mqtt)?;
    let r = (|| {
        m.subscribe(&report, stop)?;
        m.publish(&format!("device/{serial}/request"), PUSH_ALL)?;
        let until = stop.cap(Instant::now() + Duration::from_secs(10));
        loop {
            match m.read_publish(Some(until))? {
                Some((topic, _)) if topic == report => return Ok(()),
                Some(_) => {}
                None if stop.stopped() => return Err(mqtt::Error::Cancelled),
                None => return Err(mqtt::Error::Said("No reports from the printer: check the serial number".into())),
            }
        }
    })();
    m.close();
    match r {
        Ok(()) => Ok(()),
        Err(mqtt::Error::Lost(_)) if !stop.stopped() => Err(Fail::Said("The printer hung up: check the serial number".into())),
        Err(e) => Err(Fail::Mqtt(e)),
    }
}

fn test_blocking(kind: &str, host: &str, serial: &str, secret: &str, deadline: Instant) -> Option<String> {
    if let Some(m) = missing(kind, host, serial, secret) { return Some(m); }
    let flag = AtomicBool::new(false);
    let stop = Stop { flag: &flag, deadline: Some(deadline) };
    let r = if kind == "bambu" { test_bambu(host, serial, secret, &stop) } else { read_http(kind, &base_url(host), secret, false).map(|_| ()) };
    match r {
        Ok(()) => None,
        Err(Fail::Cancelled | Fail::Mqtt(mqtt::Error::Cancelled)) => Some("Cancelled".into()),
        Err(e) => Some(describe(&e, kind, host)),
    }
}

/// The printer's last full report with each later change merged in (P1 and A1 only send changes).
#[derive(Default)]
struct BambuState {
    state: Option<String>,
    job: Option<String>,
    percent: Option<f64>,
    left: Option<f64>,
    layer: Option<f64>,
    layers: Option<f64>,
    nozzle: Option<f64>,
    nozzle_t: Option<f64>,
    bed: Option<f64>,
    bed_t: Option<f64>,
}

impl BambuState {
    fn merge(&mut self, p: &Value) {
        let p = Some(p);
        if let Some(s) = text(p, "gcode_state") { self.state = Some(s); }
        let mut job = text(p, "subtask_name");
        if job.as_deref().is_none_or(|j| j.trim().is_empty()) { job = text(p, "gcode_file"); }
        if let Some(j) = job { if !j.trim().is_empty() { self.job = Some(j); } }
        let keep = |v: Option<f64>, old: Option<f64>| v.or(old);
        self.percent = keep(num(p, "mc_percent"), self.percent);
        self.left = keep(num(p, "mc_remaining_time"), self.left);
        self.layer = keep(num(p, "layer_num"), self.layer);
        self.layers = keep(num(p, "total_layer_num"), self.layers);
        self.nozzle = keep(num(p, "nozzle_temper"), self.nozzle);
        self.nozzle_t = keep(num(p, "nozzle_target_temper"), self.nozzle_t);
        self.bed = keep(num(p, "bed_temper"), self.bed);
        self.bed_t = keep(num(p, "bed_target_temper"), self.bed_t);
    }

    fn to_reading(&self) -> Result<Reading, Fail> {
        let mut r = Reading {
            phase: match self.state.as_deref().unwrap_or("").to_uppercase().as_str() {
                "RUNNING" | "PREPARE" | "SLICING" => Phase::Printing,
                "PAUSE" => Phase::Paused,
                "FINISH" => Phase::Finished,
                "FAILED" => Phase::Failed,
                _ => Phase::Idle,
            },
            job: clean_name(self.job.as_deref()),
            percent: self.percent.unwrap_or(0.0),
            remaining: match self.left { Some(l) if l >= 0.0 => Some(span(l, 6e8)?), _ => None },
            nozzle: self.nozzle, nozzle_target: self.nozzle_t, bed: self.bed, bed_target: self.bed_t,
            ..Default::default()
        };
        if let Some(n) = self.layers.filter(|&n| n > 0.0) {
            r.total_layers = Some(n as i32);
            r.layer = Some(self.layer.unwrap_or(0.0) as i32);
        }
        Ok(r)
    }
}

// ---- helpers ----

/// `value` units of `ticks_per_unit` 100-ns ticks, as .NET's TimeSpan.FromSeconds / FromMinutes make it
/// (truncated to a tick). A negative span (TimeSpan allows it) becomes zero.
fn span(value: f64, ticks_per_unit: f64) -> Result<Duration, Fail> {
    let ticks = value * ticks_per_unit;
    if ticks.is_nan() || ticks > i64::MAX as f64 || ticks < i64::MIN as f64 {
        return Err(Fail::Other("TimeSpan overflowed because the duration is too long.".into()));
    }
    let t = ticks as i64;
    if t <= 0 { return Ok(Duration::ZERO); }
    Ok(Duration::new((t / 10_000_000) as u64, ((t % 10_000_000) * 100) as u32))
}

fn child<'a>(o: Option<&'a Value>, name: &str) -> Option<&'a Value> { o?.as_object()?.get(name) }

fn text(o: Option<&Value>, name: &str) -> Option<String> { child(o, name)?.as_str().map(str::to_string) }

/// A number, or a string holding one (invariant culture, as C#'s Num).
fn num(o: Option<&Value>, name: &str) -> Option<f64> {
    match child(o, name)? {
        Value::Number(n) => n.as_f64().filter(|d| d.is_finite()),
        Value::String(s) => parse_float(s),
        _ => None,
    }
}

fn int(o: Option<&Value>, name: &str) -> Option<i32> { num(o, name).map(|d| d as i32) }

/// double.TryParse(s, NumberStyles.Float, CultureInfo.InvariantCulture): white space around, a sign, digits with
/// a decimal point, an exponent; or NaN / Infinity.
fn parse_float(s: &str) -> Option<f64> {
    let t = s.trim_matches(|c: char| c == ' ' || ('\t'..='\r').contains(&c));
    let body = t.strip_prefix(['+', '-']).unwrap_or(t);
    if body.eq_ignore_ascii_case("nan") || body.eq_ignore_ascii_case("infinity") || body == "∞" {
        let v = if body.eq_ignore_ascii_case("nan") { f64::NAN } else { f64::INFINITY };
        return Some(if t.starts_with('-') && !v.is_nan() { -v } else { v });
    }
    if body.is_empty() || !body.chars().all(|c| c.is_ascii_digit() || ".eE+-".contains(c)) { return None; }
    t.parse().ok()
}

/// "Benchy.gcode.3mf" → "Benchy"; folders dropped.
fn clean_name(name: Option<&str>) -> String {
    let mut n = name.unwrap_or("").trim();
    if let Some(i) = n.rfind(['/', '\\']) { n = &n[i + 1..]; }
    for ext in [".gcode.3mf", ".3mf", ".bgcode", ".gcode"] {
        if n.len() >= ext.len() && n.is_char_boundary(n.len() - ext.len()) && n[n.len() - ext.len()..].eq_ignore_ascii_case(ext) {
            n = &n[..n.len() - ext.len()];
            break;
        }
    }
    n.to_string()
}
