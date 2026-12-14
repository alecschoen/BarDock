//! A small blocking HTTP(S) client on WinHTTP, for the bar's extras (weather, calendar feeds, the 3D printer).
//! Call it from a worker thread (std::thread::spawn), then hand the result to the UI thread with `bar::rt::post`.
#![allow(dead_code)]

use std::sync::OnceLock;

use windows::core::{w, PCWSTR};
use windows::Win32::Networking::WinHttp::*;
use crate::win::wide;

/// What came back: the status code, the body, and the response headers (raw, CRLF-separated).
pub struct Response { pub status: u32, pub body: Vec<u8>, pub headers: String }

impl Response {
    pub fn text(&self) -> String { String::from_utf8_lossy(&self.body).into_owned() }
    pub fn ok(&self) -> bool { (200..300).contains(&self.status) }
}

#[derive(Clone, Default)]
pub struct Request<'a> {
    pub method: &'a str,
    pub url: &'a str,
    /// Extra headers, "Name: value" each.
    pub headers: Vec<String>,
    pub body: Option<&'a [u8]>,
    /// Whole request, seconds (0: 30).
    pub timeout_s: u32,
    /// Accept any certificate (a printer's self-signed one on the local network).
    pub insecure: bool,
    /// Ask for gzip/deflate and decompress (HttpClientHandler.AutomaticDecompression; the calendar's feeds). Off by
    /// default, as HttpClient: with it on, open-meteo's chunked answers fail in WinHttpReadData with E_ABORT.
    pub decompress: bool,
}

struct Session(usize);
static SESSION: OnceLock<Session> = OnceLock::new();

fn session() -> *mut core::ffi::c_void {
    // SAFETY: the w! agent name is static; the session handle is kept for the app's life, and WinHTTP lets
    // threads share it.
    SESSION.get_or_init(|| unsafe {
        let h = WinHttpOpen(w!("BarDock"), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0);
        Session(h as usize)
    }).0 as *mut _
}

struct Handle(*mut core::ffi::c_void);
impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: a non-null handle here is one WinHTTP gave this Handle, closed only here, once.
        if !self.0.is_null() { unsafe { let _ = WinHttpCloseHandle(self.0); } }
    }
}

pub fn get(url: &str) -> Result<Response, String> { send(&Request { method: "GET", url, ..Default::default() }) }

/// Send a request and read the whole answer (decompressed, redirects followed).
pub fn send(r: &Request) -> Result<Response, String> {
    // SAFETY: every buffer handed over is a local that outlives the call, with its true length (in bytes or units, as each
    // API wants); the temporary host and path strings last to the end of their statements, and WinHTTP copies them.
    unsafe {
        let s = session();
        if s.is_null() { return Err("WinHTTP unavailable".into()); }
        let url = wide(r.url);
        let mut host = vec![0u16; 512];
        let mut path = vec![0u16; 8192];
        let mut uc = URL_COMPONENTS {
            dwStructSize: std::mem::size_of::<URL_COMPONENTS>() as u32,
            lpszHostName: windows::core::PWSTR(host.as_mut_ptr()), dwHostNameLength: host.len() as u32,
            lpszUrlPath: windows::core::PWSTR(path.as_mut_ptr()), dwUrlPathLength: path.len() as u32,
            dwSchemeLength: 1, dwExtraInfoLength: 0,
            ..Default::default()
        };
        // The path keeps its query (UrlPath runs to the end when ExtraInfo isn't asked for separately).
        WinHttpCrackUrl(&url[..url.len() - 1], 0, &mut uc).map_err(|e| format!("bad url: {e}"))?;
        let https = uc.nScheme == WINHTTP_INTERNET_SCHEME_HTTPS;
        let host_s = String::from_utf16_lossy(&host[..uc.dwHostNameLength as usize]);
        let mut path_s = String::from_utf16_lossy(&path[..uc.dwUrlPathLength as usize]);
        if path_s.is_empty() { path_s = "/".into(); }
        let conn = Handle(WinHttpConnect(s, PCWSTR(wide(&host_s).as_ptr()), uc.nPort, 0));
        if conn.0.is_null() { return Err(format!("connect {host_s}: {}", windows::core::Error::from_win32())); }
        let method = wide(if r.method.is_empty() { "GET" } else { r.method });
        let p = wide(&path_s);
        let req = Handle(WinHttpOpenRequest(conn.0, PCWSTR(method.as_ptr()), PCWSTR(p.as_ptr()), PCWSTR::null(), PCWSTR::null(), std::ptr::null(),
            if https { WINHTTP_FLAG_SECURE } else { WINHTTP_OPEN_REQUEST_FLAGS(0) }));
        if req.0.is_null() { return Err(format!("request: {}", windows::core::Error::from_win32())); }
        let t = if r.timeout_s == 0 { 30_000 } else { (r.timeout_s * 1000) as i32 };
        let _ = WinHttpSetTimeouts(req.0, t, t, t, t);
        let dec: u32 = 3; // WINHTTP_DECOMPRESSION_FLAG_ALL (gzip | deflate)
        if r.decompress { let _ = WinHttpSetOption(Some(req.0), WINHTTP_OPTION_DECOMPRESSION, Some(&dec.to_ne_bytes())); }
        if r.insecure {
            let f: u32 = SECURITY_FLAG_IGNORE_UNKNOWN_CA | SECURITY_FLAG_IGNORE_CERT_DATE_INVALID | SECURITY_FLAG_IGNORE_CERT_CN_INVALID | SECURITY_FLAG_IGNORE_CERT_WRONG_USAGE;
            let _ = WinHttpSetOption(Some(req.0), WINHTTP_OPTION_SECURITY_FLAGS, Some(&f.to_ne_bytes()));
        }
        let hdrs: Vec<u16> = r.headers.join("\r\n").encode_utf16().collect();
        let (bp, bl) = match r.body { Some(b) => (Some(b.as_ptr() as *const _), b.len() as u32), None => (None, 0) };
        WinHttpSendRequest(req.0, if hdrs.is_empty() { None } else { Some(&hdrs) }, bp, bl, bl, 0).map_err(|e| format!("send: {e}"))?;
        WinHttpReceiveResponse(req.0, std::ptr::null_mut()).map_err(|e| format!("receive: {e}"))?;
        let mut status = 0u32;
        let mut len = 4u32;
        let _ = WinHttpQueryHeaders(req.0, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, PCWSTR::null(), Some(&mut status as *mut _ as _), &mut len, std::ptr::null_mut());
        let mut hlen = 0u32;
        let _ = WinHttpQueryHeaders(req.0, WINHTTP_QUERY_RAW_HEADERS_CRLF, PCWSTR::null(), None, &mut hlen, std::ptr::null_mut());
        let mut hbuf = vec![0u16; (hlen as usize / 2) + 1];
        let headers = if WinHttpQueryHeaders(req.0, WINHTTP_QUERY_RAW_HEADERS_CRLF, PCWSTR::null(), Some(hbuf.as_mut_ptr() as _), &mut hlen, std::ptr::null_mut()).is_ok() {
            String::from_utf16_lossy(&hbuf[..hlen as usize / 2])
        } else { String::new() };
        let mut body = Vec::new();
        let mut buf = vec![0u8; 16384];
        loop {
            let mut n = 0u32;
            WinHttpReadData(req.0, buf.as_mut_ptr() as _, buf.len() as u32, &mut n).map_err(|e| format!("read: {e}"))?;
            if n == 0 { break; }
            body.extend_from_slice(&buf[..n as usize]);
            if body.len() > 32 << 20 { return Err("answer too large".into()); }
        }
        Ok(Response { status, body, headers })
    }
}
