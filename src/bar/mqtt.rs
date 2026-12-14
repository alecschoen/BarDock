//! Just enough MQTT 3.1.1 for a Bambu Lab printer (Printer.cs's Mqtt): connect, subscribe, QoS 0 publish both
//! ways, ping; over TLS on port 8883 (`tls`). One reader at a time; writes may come from any thread.

use std::io;
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use super::tls::{HandshakeError, Tls};

const MAX_PACKET: usize = 8 * 1024 * 1024;

/// What went wrong, sorted the way Printer.cs's Describe tells them apart.
#[derive(Debug)]
pub enum Error {
    /// Already worded for the user (PrinterException).
    Said(String),
    /// Finding or connecting to the printer failed (SocketException).
    Socket(io::Error),
    /// SChannel refused the TLS handshake (AuthenticationException).
    Tls(String),
    /// The connection broke or closed (IOException).
    Lost(io::Error),
    /// The printer sent something that isn't MQTT (InvalidDataException).
    Bad(&'static str),
    /// The caller's `Stop` came (its cancellation token).
    Cancelled,
}

/// The caller's cancellation: a flag (checked whenever a wait ends) and an optional deadline (waits end there).
pub struct Stop<'a> {
    pub flag: &'a AtomicBool,
    pub deadline: Option<Instant>,
}

impl Stop<'_> {
    pub fn stopped(&self) -> bool {
        self.flag.load(Ordering::SeqCst) || self.deadline.is_some_and(|d| Instant::now() >= d)
    }
    /// `t`, or the deadline if that comes first.
    pub fn cap(&self, t: Instant) -> Instant { self.deadline.map_or(t, |d| d.min(t)) }
}

pub struct Mqtt {
    tls: Tls,
    write: Mutex<()>,
    rx: Mutex<Vec<u8>>,
    closed: AtomicBool,
    last_received: Mutex<Instant>,
    next_id: Mutex<u16>,
}

impl Mqtt {
    /// Connect (5 s to reach the printer, then 10 s for TLS and MQTT's CONNECT), logged in as `user`.
    pub fn open(host: &str, user: &str, password: &str, stop: &Stop) -> Result<Mqtt, Error> {
        let reach_by = stop.cap(Instant::now() + Duration::from_secs(5));
        let late = |reached: bool| if stop.stopped() { Error::Cancelled } else if reached {
            Error::Said(format!("{host} didn't answer"))
        } else {
            Error::Said(format!("Can't reach {host}"))
        };

        let addrs: Vec<_> = match (host, 8883u16).to_socket_addrs() {
            Ok(a) => a.collect(),
            Err(e) => return Err(if Instant::now() >= reach_by { late(false) } else { Error::Socket(e) }),
        };
        // WSAHOST_NOT_FOUND, as .NET's ConnectAsync reports a name with no addresses.
        if addrs.is_empty() { return Err(Error::Socket(io::Error::from_raw_os_error(11001))); }
        let mut sock = None;
        let mut last = None;
        for a in &addrs {
            let now = Instant::now();
            if now >= reach_by { break; }
            match TcpStream::connect_timeout(a, reach_by - now) {
                Ok(s) => { sock = Some(s); break; }
                Err(e) if e.kind() == io::ErrorKind::TimedOut || e.kind() == io::ErrorKind::WouldBlock => last = None,
                Err(e) => last = Some(e),
            }
        }
        let sock = match sock {
            Some(s) => s,
            None => return Err(match last { Some(e) if Instant::now() < reach_by && !stop.stopped() => Error::Socket(e), _ => late(false) }),
        };
        let _ = sock.set_nodelay(true);

        let answer_by = stop.cap(Instant::now() + Duration::from_secs(10));
        let left = || Some(answer_by.saturating_duration_since(Instant::now()));
        let tls = match Tls::connect(sock, host, &left) {
            Ok(t) => t,
            Err(HandshakeError::Io(e)) if is_timeout(&e) => return Err(late(true)),
            Err(HandshakeError::Io(e)) => return Err(if stop.stopped() { Error::Cancelled } else { Error::Lost(e) }),
            Err(HandshakeError::Auth(m)) => return Err(Error::Tls(m)),
        };
        let m = Mqtt {
            tls, write: Mutex::new(()), rx: Mutex::new(Vec::new()), closed: AtomicBool::new(false),
            last_received: Mutex::new(Instant::now()), next_id: Mutex::new(0),
        };
        let r = (|| {
            // Level 4, user + password + clean session, keep-alive 60 s.
            let mut pw = string(password);
            let mut connect = packet(0x10, &[&string("MQTT"), &[4, 0xC2, 0, 60], &string(&format!("bardock_{}", client_suffix())),
                &string(user), &pw]);
            let sent = m.send(&connect);
            connect.iter_mut().chain(pw.iter_mut()).for_each(|b| *b = 0);
            sent?;
            let (kind, _, body) = match m.read_packet(Some(answer_by))? {
                Some(p) => p,
                None => return Err(late(true)),
            };
            if kind != 2 || body.len() < 2 { return Err(Error::Said("The printer answered something unexpected".into())); }
            if body[1] != 0 {
                return Err(Error::Said(match body[1] {
                    1 => "The printer doesn't accept this MQTT version".into(),
                    2 => "The printer refused BarDock's client id".into(),
                    3 => "The printer's MQTT service is unavailable".into(),
                    4 | 5 => "Wrong access code".into(),
                    c => format!("The printer refused the connection ({c})"),
                }));
            }
            Ok(())
        })();
        match r {
            Ok(()) => Ok(m),
            Err(e) => { m.close(); Err(if stop.stopped() { Error::Cancelled } else { e }) }
        }
    }

    /// Subscribe to `topic` (QoS 0) and wait up to 10 s for the printer to confirm it.
    pub fn subscribe(&self, topic: &str, stop: &Stop) -> Result<(), Error> {
        let until = stop.cap(Instant::now() + Duration::from_secs(10));
        let id = {
            let mut n = self.next_id.lock().unwrap_or_else(|e| e.into_inner());
            *n = n.wrapping_add(1);
            if *n == 0 { *n = 1; }
            *n
        };
        self.send(&packet(0x82, &[&[(id >> 8) as u8, id as u8], &string(topic), &[0]]))?;
        loop {
            match self.read_packet(Some(until))? {
                None => return Err(if stop.stopped() { Error::Cancelled } else { Error::Said("The printer didn't confirm the subscription".into()) }),
                Some((9, _, body)) => {
                    if body.len() >= 3 && body[2] == 0x80 { return Err(Error::Said("The printer refused the serial number".into())); }
                    return Ok(());
                }
                Some(_) => {}
            }
        }
    }

    /// Publish `payload` to `topic`, QoS 0.
    pub fn publish(&self, topic: &str, payload: &str) -> Result<(), Error> {
        self.send(&packet(0x30, &[&string(topic), payload.as_bytes()]))
    }

    pub fn ping(&self) -> Result<(), Error> { self.send(&[0xC0, 0]) }

    /// When the printer last sent a whole packet.
    pub fn last_received(&self) -> Instant { *self.last_received.lock().unwrap_or_else(|e| e.into_inner()) }

    /// The next message the printer publishes (answering QoS 1 on the way, skipping other packets), or None when
    /// `until` comes first.
    pub fn read_publish(&self, until: Option<Instant>) -> Result<Option<(String, Vec<u8>)>, Error> {
        loop {
            let Some((kind, flags, body)) = self.read_packet(until)? else { return Ok(None) };
            if kind != 3 { continue; }
            if body.len() < 2 { return Err(Error::Bad("short publish")); }
            let len = (body[0] as usize) << 8 | body[1] as usize;
            let mut at = 2 + len;
            if at > body.len() { return Err(Error::Bad("bad topic")); }
            let topic = String::from_utf8_lossy(&body[2..at]).into_owned();
            let qos = (flags >> 1) & 3;
            if qos > 0 {
                if at + 2 > body.len() { return Err(Error::Bad("bad packet id")); }
                if qos == 1 { self.send(&[0x40, 2, body[at], body[at + 1]])?; }
                at += 2;
            }
            return Ok(Some((topic, body[at..].to_vec())));
        }
    }

    /// One whole packet (type, flags, body), or None when `until` comes first (what came of it so far is kept).
    fn read_packet(&self, until: Option<Instant>) -> Result<Option<(u8, u8, Vec<u8>)>, Error> {
        let mut rx = self.rx.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if let Some((header, body)) = take_packet(&mut rx)? {
                *self.last_received.lock().unwrap_or_else(|e| e.into_inner()) = Instant::now();
                return Ok(Some((header >> 4, header & 0x0F, body)));
            }
            let timeout = match until {
                None => None,
                Some(u) => {
                    let now = Instant::now();
                    if now >= u { return Ok(None); }
                    Some(u - now)
                }
            };
            match self.tls.read(&mut rx, timeout) {
                Ok(0) => return Err(Error::Lost(io::Error::new(io::ErrorKind::UnexpectedEof, "the printer closed the connection"))),
                Ok(_) => {}
                Err(e) if is_timeout(&e) => {}
                Err(e) => return Err(Error::Lost(e)),
            }
        }
    }

    fn send(&self, packet: &[u8]) -> Result<(), Error> {
        let _g = self.write.lock().unwrap_or_else(|e| e.into_inner());
        self.tls.write_all(packet).map_err(Error::Lost)
    }

    /// Says goodbye if it can, then closes the socket. Safe to call more than once, from any thread.
    pub fn close(&self) {
        if self.closed.swap(true, Ordering::SeqCst) { return; }
        let give_up = Instant::now() + Duration::from_millis(200);
        loop {
            if let Ok(_g) = self.write.try_lock() {
                let _ = self.tls.write_all(&[0xE0, 0]);
                break;
            }
            if Instant::now() >= give_up { break; }
            std::thread::sleep(Duration::from_millis(5));
        }
        self.tls.shutdown();
    }
}

fn is_timeout(e: &io::Error) -> bool { matches!(e.kind(), io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock) }

/// Cut the first whole packet off `rx`: (fixed header, body). None while it isn't all there.
fn take_packet(rx: &mut Vec<u8>) -> Result<Option<(u8, Vec<u8>)>, Error> {
    let (mut len, mut mul, mut i) = (0usize, 1usize, 0usize);
    loop {
        let Some(&b) = rx.get(1 + i) else { return Ok(None) };
        len += (b & 0x7F) as usize * mul;
        if b & 0x80 == 0 { break; }
        if i == 3 { return Err(Error::Bad("bad length")); }
        mul *= 128;
        i += 1;
    }
    if len > MAX_PACKET { return Err(Error::Bad("packet too large")); }
    let start = 2 + i;
    if rx.len() < start + len { return Ok(None); }
    let header = rx[0];
    let body = rx[start..start + len].to_vec();
    rx.drain(..start + len);
    Ok(Some((header, body)))
}

fn packet(header: u8, parts: &[&[u8]]) -> Vec<u8> {
    let len: usize = parts.iter().map(|p| p.len()).sum();
    let mut v = Vec::with_capacity(len + 5);
    v.push(header);
    let mut x = len;
    loop {
        let mut b = (x % 128) as u8;
        x /= 128;
        if x > 0 { b |= 0x80; }
        v.push(b);
        if x == 0 { break; }
    }
    for p in parts { v.extend_from_slice(p); }
    v
}

fn string(s: &str) -> Vec<u8> {
    let b = s.as_bytes();
    let mut r = Vec::with_capacity(b.len() + 2);
    r.push((b.len() >> 8) as u8);
    r.push(b.len() as u8);
    r.extend_from_slice(b);
    r
}

/// 8 hex digits that differ from one connection to the next (C#: the start of a new Guid).
fn client_suffix() -> String {
    use std::hash::{BuildHasher, Hasher};
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0));
    format!("{:08x}", h.finish() as u32)
}
