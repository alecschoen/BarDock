//! TLS over a `TcpStream` with Windows' own SChannel (SSPI), for a Bambu Lab printer's MQTT (port 8883). The
//! printer's certificate is self-signed, so it isn't checked (manual validation, never done): it's a device on
//! the LAN, as Printer.cs's SslStream accepts any certificate.
//!
//! One reader and one writer may use it at once from different threads (SChannel allows an EncryptMessage and a
//! DecryptMessage on one context at the same time, as .NET's SslStream relies on); a renegotiation holds off the
//! writer. Reads wait with WSAPoll rather than SO_RCVTIMEO, whose timeouts leave a Windows socket "in an
//! indeterminate state".

use std::io::{self, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::os::windows::io::AsRawSocket;
use std::sync::Mutex;
use std::time::Duration;

use windows::core::PCWSTR;
use windows::Win32::Foundation::*;
use windows::Win32::Networking::WinSock::{WSAPoll, POLLRDNORM, SOCKET, WSAPOLLFD};
use windows::Win32::Security::Authentication::Identity::*;
use windows::Win32::Security::Credentials::SecHandle;
use crate::win::wide;

/// Why the handshake failed: the socket (`Io`, .NET's IOException) or SChannel itself (`Auth`, AuthenticationException).
#[derive(Debug)]
pub enum HandshakeError { Io(io::Error), Auth(String) }

impl From<io::Error> for HandshakeError { fn from(e: io::Error) -> Self { HandshakeError::Io(e) } }

pub struct Tls {
    sock: TcpStream,
    target: Vec<u16>,
    cred: SecHandle,
    ctx: SecHandle,
    sizes: SecPkgContext_StreamSizes,
    rd: Mutex<Incoming>,
    wr: Mutex<()>,
}

#[derive(Default)]
struct Incoming {
    /// Received, not decrypted yet (part of a record, or records after the one just decrypted).
    enc: Vec<u8>,
    /// Decrypted, not handed out yet.
    plain: Vec<u8>,
}

const ISC_FLAGS: ISC_REQ_FLAGS = ISC_REQ_FLAGS(
    ISC_REQ_SEQUENCE_DETECT.0 | ISC_REQ_REPLAY_DETECT.0 | ISC_REQ_CONFIDENTIALITY.0 | ISC_REQ_ALLOCATE_MEMORY.0
        | ISC_REQ_STREAM.0 | ISC_REQ_USE_SUPPLIED_CREDS.0);

fn timed_out() -> io::Error { io::Error::new(io::ErrorKind::TimedOut, "timed out") }

/// Wait until `sock` has something to read (data, the end, or an error). `None` waits for ever.
fn wait_readable(sock: &TcpStream, timeout: Option<Duration>) -> io::Result<()> {
    let ms = match timeout {
        None => -1,
        Some(t) => t.as_millis().clamp(1, i32::MAX as u128) as i32,
    };
    let mut fd = WSAPOLLFD { fd: SOCKET(sock.as_raw_socket() as usize), events: POLLRDNORM, revents: Default::default() };
    // SAFETY: `fd` is one local WSAPOLLFD (the count passed) for a socket `sock` keeps open through the call.
    let n = unsafe { WSAPoll(&mut fd, 1, ms) };
    if n < 0 { return Err(io::Error::last_os_error()); }
    if n == 0 { return Err(timed_out()); }
    Ok(())
}

/// Read what's there (at most `buf.len()`), waiting up to `timeout`. 0 means the other side closed.
fn recv(sock: &TcpStream, buf: &mut [u8], timeout: Option<Duration>) -> io::Result<usize> {
    wait_readable(sock, timeout)?;
    let mut s = sock;
    s.read(buf)
}

impl Tls {
    /// Make the TLS handshake over a connected socket. `timeout` gives what's left of the time allowed, each time
    /// it's about to wait for the printer.
    pub fn connect(sock: TcpStream, host: &str, timeout: &dyn Fn() -> Option<Duration>) -> Result<Tls, HandshakeError> {
        // SAFETY: `ctx` starts empty, as handshake's `fresh` call wants; once it's complete it's the context
        // QueryContextAttributesW reads, and SECPKG_ATTR_STREAM_SIZES fills exactly the SecPkgContext_StreamSizes
        // it's pointed at.
        unsafe {
            let cred = acquire()?;
            let mut t = Tls { sock, target: wide(host), cred, ctx: SecHandle::default(), sizes: Default::default(), rd: Mutex::new(Incoming::default()), wr: Mutex::new(()) };
            // On failure `t` is dropped, which frees the credentials; a half-made context is deleted here.
            let mut ctx = SecHandle::default();
            let extra = match t.handshake(&mut ctx, true, Vec::new(), timeout) {
                Ok(x) => x,
                Err(e) => {
                    if ctx.dwLower != 0 || ctx.dwUpper != 0 { let _ = DeleteSecurityContext(&ctx); }
                    return Err(e);
                }
            };
            t.ctx = ctx;
            QueryContextAttributesW(&t.ctx, SECPKG_ATTR_STREAM_SIZES, &mut t.sizes as *mut _ as *mut _)
                .map_err(|e| HandshakeError::Auth(e.message()))?;
            t.rd.get_mut().unwrap().enc = extra;
            Ok(t)
        }
    }

    /// Close both ways, waking a read waiting on another thread. Safe to call more than once.
    pub fn shutdown(&self) { let _ = self.sock.shutdown(Shutdown::Both); }

    /// The handshake (`fresh`), or after SEC_I_RENEGOTIATE its continuation on `ctx`: `input` is what's been
    /// received for it so far. Returns the bytes received after it (the start of the next records).
    unsafe fn handshake(&self, ctx: &mut SecHandle, fresh: bool, mut input: Vec<u8>, timeout: &dyn Fn() -> Option<Duration>) -> Result<Vec<u8>, HandshakeError> {
        let eof = || HandshakeError::Io(io::Error::new(io::ErrorKind::UnexpectedEof, "the connection closed during the TLS handshake"));
        let mut first = fresh;
        let mut calls = 0;
        let mut chunk = vec![0u8; 16 * 1024];
        loop {
            // Before each call but the first, SChannel needs something to work on.
            if calls > 0 && input.is_empty() {
                let n = recv(&self.sock, &mut chunk, timeout())?;
                if n == 0 { return Err(eof()); }
                input.extend_from_slice(&chunk[..n]);
            }
            let mut inb = [
                SecBuffer { cbBuffer: input.len() as u32, BufferType: SECBUFFER_TOKEN, pvBuffer: input.as_mut_ptr() as _ },
                SecBuffer { cbBuffer: 0, BufferType: SECBUFFER_EMPTY, pvBuffer: std::ptr::null_mut() },
            ];
            let indesc = SecBufferDesc { ulVersion: SECBUFFER_VERSION, cBuffers: 2, pBuffers: inb.as_mut_ptr() };
            let mut outb = [
                SecBuffer { cbBuffer: 0, BufferType: SECBUFFER_TOKEN, pvBuffer: std::ptr::null_mut() },
                SecBuffer { cbBuffer: 0, BufferType: SECBUFFER_ALERT, pvBuffer: std::ptr::null_mut() },
            ];
            let mut outdesc = SecBufferDesc { ulVersion: SECBUFFER_VERSION, cBuffers: 2, pBuffers: outb.as_mut_ptr() };
            let mut attrs = 0u32;
            let prev = *ctx;
            // SAFETY: `cred` is our live credentials handle and `target` is NUL-terminated; `prev` is passed only
            // after the first call, when it's the context SChannel made (or, unfresh, the caller's live one). The
            // in-buffer covers `input`, which isn't touched until the call returns, and the out-buffers are
            // empty for SChannel to allocate.
            let hr = unsafe { InitializeSecurityContextW(
                Some(&self.cred), if first { None } else { Some(&prev) }, Some(self.target.as_ptr()),
                ISC_FLAGS, 0, 0, if first { None } else { Some(&indesc) }, 0,
                Some(ctx), Some(&mut outdesc), &mut attrs, None) };
            first = false;
            calls += 1;
            // Whatever SChannel wants sent (the next handshake message), send it.
            let mut sent = Ok(());
            for b in &outb {
                if !b.pvBuffer.is_null() {
                    if b.cbBuffer > 0 && b.BufferType == SECBUFFER_TOKEN && sent.is_ok() {
                        // SAFETY: a non-null out-buffer is one SChannel allocated (ISC_REQ_ALLOCATE_MEMORY) with
                        // cbBuffer bytes, and it isn't freed until just below.
                        sent = (&self.sock).write_all(unsafe { std::slice::from_raw_parts(b.pvBuffer as *const u8, b.cbBuffer as usize) });
                    }
                    // SAFETY: SChannel allocated this buffer for us; it's freed once here and not used after.
                    let _ = unsafe { FreeContextBuffer(b.pvBuffer) };
                }
            }
            let extra = if inb[1].BufferType == SECBUFFER_EXTRA { (inb[1].cbBuffer as usize).min(input.len()) } else { 0 };
            if hr == SEC_E_OK {
                sent?;
                return Ok(input.split_off(input.len() - extra));
            } else if hr == SEC_I_CONTINUE_NEEDED {
                sent?;
                // Keep what SChannel didn't use: the start of the next message.
                input = input.split_off(input.len() - extra);
            } else if hr == SEC_E_INCOMPLETE_MESSAGE {
                // Need more: keep all of it and read on.
                let n = recv(&self.sock, &mut chunk, timeout())?;
                if n == 0 { return Err(eof()); }
                input.extend_from_slice(&chunk[..n]);
            } else if hr == SEC_I_INCOMPLETE_CREDENTIALS {
                // The other side asks for a client certificate: go on without one.
                continue;
            } else {
                return Err(HandshakeError::Auth(windows::core::Error::from(hr).message()));
            }
        }
    }

    /// Append what the printer sent (decrypted) to `out`, waiting up to `timeout` for it (`None`: as long as
    /// it takes). Ok(0) when the connection closed. A timeout is an error of kind TimedOut, and loses nothing.
    pub fn read(&self, out: &mut Vec<u8>, timeout: Option<Duration>) -> io::Result<usize> {
        let mut rd = self.rd.lock().unwrap_or_else(|e| e.into_inner());
        let deadline = timeout.map(|t| std::time::Instant::now() + t);
        let mut chunk = [0u8; 16 * 1024];
        loop {
            if !rd.plain.is_empty() {
                let n = rd.plain.len();
                out.append(&mut rd.plain);
                return Ok(n);
            }
            if !rd.enc.is_empty() {
                // SAFETY: a Tls only exists after connect completed `ctx`, as decrypt needs.
                match unsafe { self.decrypt(&mut rd) }? {
                    Decrypted::Some => continue,
                    Decrypted::Closed => return Ok(0),
                    Decrypted::NeedMore => {}
                }
            }
            let left = deadline.map(|d| d.saturating_duration_since(std::time::Instant::now()));
            let n = recv(&self.sock, &mut chunk, left)?;
            if n == 0 {
                if rd.enc.is_empty() { return Ok(0); }
                return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "the connection closed in the middle of a record"));
            }
            rd.enc.extend_from_slice(&chunk[..n]);
        }
    }

    unsafe fn decrypt(&self, rd: &mut Incoming) -> io::Result<Decrypted> {
        let len = rd.enc.len();
        let mut b = [
            SecBuffer { cbBuffer: len as u32, BufferType: SECBUFFER_DATA, pvBuffer: rd.enc.as_mut_ptr() as _ },
            SecBuffer { cbBuffer: 0, BufferType: SECBUFFER_EMPTY, pvBuffer: std::ptr::null_mut() },
            SecBuffer { cbBuffer: 0, BufferType: SECBUFFER_EMPTY, pvBuffer: std::ptr::null_mut() },
            SecBuffer { cbBuffer: 0, BufferType: SECBUFFER_EMPTY, pvBuffer: std::ptr::null_mut() },
        ];
        let desc = SecBufferDesc { ulVersion: SECBUFFER_VERSION, cBuffers: 4, pBuffers: b.as_mut_ptr() };
        // SAFETY: `ctx` is our complete context (decrypt's contract); the DATA buffer is exactly `enc`, which
        // SChannel decrypts in place and nothing else touches meanwhile (we hold `rd`).
        let hr = unsafe { DecryptMessage(&self.ctx, &desc, 0, None) };
        if hr == SEC_E_INCOMPLETE_MESSAGE { return Ok(Decrypted::NeedMore); }
        if hr != SEC_E_OK && hr != SEC_I_RENEGOTIATE && hr != SEC_I_CONTEXT_EXPIRED {
            return Err(io::Error::new(io::ErrorKind::InvalidData, format!("decrypt: {}", windows::core::Error::from(hr).message())));
        }
        // Decrypted in place: the data and what's left over both point into `enc`. As .NET reads them: the DATA
        // buffer only when it worked, and the EXTRA buffer (after SEC_I_RENEGOTIATE, the input for SChannel).
        if hr == SEC_E_OK {
            for x in &b {
                if x.BufferType == SECBUFFER_DATA && x.cbBuffer > 0 && !x.pvBuffer.is_null() {
                    // SAFETY: after SEC_E_OK the DATA buffer is the decrypted record, cbBuffer bytes inside `enc`,
                    // which is still alive and unchanged here.
                    rd.plain.extend_from_slice(unsafe { std::slice::from_raw_parts(x.pvBuffer as *const u8, x.cbBuffer as usize) });
                }
            }
        }
        let extra = b.iter().find(|x| x.BufferType == SECBUFFER_EXTRA).map(|x| x.cbBuffer as usize).unwrap_or(0).min(len);
        rd.enc.drain(..len - extra);
        if hr == SEC_I_CONTEXT_EXPIRED { return Ok(Decrypted::Closed); }
        if hr == SEC_I_RENEGOTIATE {
            // TLS 1.3's post-handshake messages (session tickets) or a renegotiation: hand them to SChannel.
            let input = std::mem::take(&mut rd.enc);
            // No writes meanwhile: the handshake may send records of its own, which mustn't land inside one of
            // write_all's, and SChannel doesn't promise an EncryptMessage may run alongside it. (Lock order: rd,
            // then wr; write_all takes only wr.)
            let _w = self.wr.lock().unwrap_or_else(|e| e.into_inner());
            let mut ctx = self.ctx;
            // SAFETY: `ctx` is our complete context, as handshake's unfresh continuation needs.
            rd.enc = match unsafe { self.handshake(&mut ctx, false, input, &|| Some(Duration::from_secs(10))) } {
                Ok(rest) => rest,
                Err(HandshakeError::Io(e)) => return Err(e),
                Err(HandshakeError::Auth(m)) => return Err(io::Error::new(io::ErrorKind::InvalidData, format!("renegotiate: {m}"))),
            };
            // SChannel keeps the handle it was given. If it ever didn't, `self.ctx` would be stale: drop the
            // connection (the printer link reconnects) rather than go on with it.
            if ctx.dwLower != self.ctx.dwLower || ctx.dwUpper != self.ctx.dwUpper {
                return Err(io::Error::new(io::ErrorKind::InvalidData, "renegotiate: SChannel changed the context handle"));
            }
        }
        Ok(Decrypted::Some)
    }

    /// Encrypt and send all of `data`.
    pub fn write_all(&self, data: &[u8]) -> io::Result<()> {
        let _g = self.wr.lock().unwrap_or_else(|e| e.into_inner());
        let (h, t, max) = (self.sizes.cbHeader as usize, self.sizes.cbTrailer as usize, self.sizes.cbMaximumMessage.max(1) as usize);
        for part in data.chunks(max) {
            let mut buf = vec![0u8; h + part.len() + t];
            buf[h..h + part.len()].copy_from_slice(part);
            let p = buf.as_mut_ptr();
            // SAFETY: `buf` is h + part.len() + t bytes, so both offsets stay inside it (or at its very end when t is 0).
            let mut b = unsafe { [
                SecBuffer { cbBuffer: h as u32, BufferType: SECBUFFER_STREAM_HEADER, pvBuffer: p as _ },
                SecBuffer { cbBuffer: part.len() as u32, BufferType: SECBUFFER_DATA, pvBuffer: p.add(h) as _ },
                SecBuffer { cbBuffer: t as u32, BufferType: SECBUFFER_STREAM_TRAILER, pvBuffer: p.add(h + part.len()) as _ },
                SecBuffer { cbBuffer: 0, BufferType: SECBUFFER_EMPTY, pvBuffer: std::ptr::null_mut() },
            ] };
            let desc = SecBufferDesc { ulVersion: SECBUFFER_VERSION, cBuffers: 4, pBuffers: b.as_mut_ptr() };
            // SAFETY: `ctx` is our complete context, and the header, data and trailer buffers are the sizes
            // SChannel asked for, all inside `buf`, which outlives the call.
            let hr = unsafe { EncryptMessage(&self.ctx, 0, &desc, 0) };
            if hr != SEC_E_OK {
                buf.iter_mut().for_each(|x| *x = 0);
                return Err(io::Error::new(io::ErrorKind::InvalidData, format!("encrypt: {}", windows::core::Error::from(hr).message())));
            }
            let total = (b[0].cbBuffer + b[1].cbBuffer + b[2].cbBuffer) as usize;
            let r = (&self.sock).write_all(&buf[..total.min(buf.len())]);
            buf.iter_mut().for_each(|x| *x = 0);
            r?;
        }
        Ok(())
    }
}

enum Decrypted { Some, NeedMore, Closed }

impl Drop for Tls {
    fn drop(&mut self) {
        // SAFETY: `ctx` (when set) and `cred` are handles this Tls owns alone, released once here.
        unsafe {
            if self.ctx.dwLower != 0 || self.ctx.dwUpper != 0 { let _ = DeleteSecurityContext(&self.ctx); }
            let _ = FreeCredentialsHandle(&self.cred);
        }
    }
}

/// SChannel credentials for a client that checks no certificate and offers none. SCH_CREDENTIALS (TLS 1.3
/// too) where Windows has it, SCHANNEL_CRED before that.
unsafe fn acquire() -> Result<SecHandle, HandshakeError> {
    let flags = (SCH_CRED_MANUAL_CRED_VALIDATION | SCH_CRED_NO_DEFAULT_CREDS).0;
    let mut cred = SecHandle::default();
    let sc = SCH_CREDENTIALS { dwVersion: SCH_CREDENTIALS_VERSION, dwFlags: flags, ..Default::default() };
    // SAFETY: for SChannel the auth data is an SCH_CREDENTIALS, which `sc` is, and it and `cred` outlive the call.
    let r = unsafe { AcquireCredentialsHandleW(PCWSTR::null(), UNISP_NAME_W, SECPKG_CRED_OUTBOUND, None,
        Some(&sc as *const _ as *const _), None, None, &mut cred, None) };
    if r.is_ok() { return Ok(cred); }
    let old = SCHANNEL_CRED { dwVersion: SCHANNEL_CRED_VERSION, dwFlags: SCHANNEL_CRED_FLAGS(flags), ..Default::default() };
    // SAFETY: the same with the older SCHANNEL_CRED, whose dwVersion tells SChannel which struct it is.
    unsafe { AcquireCredentialsHandleW(PCWSTR::null(), UNISP_NAME_W, SECPKG_CRED_OUTBOUND, None,
        Some(&old as *const _ as *const _), None, None, &mut cred, None) }
        .map_err(|e| HandshakeError::Auth(e.message()))?;
    Ok(cred)
}
