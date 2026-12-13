//! Anonymous HTTPS GET through WinHTTP (system TLS stack, system proxy settings).
//!
//! The only `unsafe` in this crate. Requests carry exactly one identifying header, the
//! fixed User-Agent `Unlisted-Updater`; cookies and authentication are disabled, so nothing
//! about the user, the profile or the install is sent.
//!
//! [`request`] is the general form for the account client (veil-account, D-042): any method,
//! the caller's headers and body, redirects never followed; WinHTTP's own cookie handling and
//! authentication stay off (the caller sends its session cookie itself).

use std::{
    ffi::c_void,
    io::{self, Read},
    ptr,
};

use url::Url;
use windows::{
    Win32::Networking::WinHttp::{
        WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_DISABLE_AUTHENTICATION, WINHTTP_DISABLE_COOKIES, WINHTTP_FLAG_SECURE,
        WINHTTP_OPEN_REQUEST_FLAGS, WINHTTP_OPTION_DISABLE_FEATURE, WINHTTP_OPTION_REDIRECT_POLICY, WINHTTP_OPTION_REDIRECT_POLICY_NEVER,
        WINHTTP_QUERY_CONTENT_LENGTH, WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_RAW_HEADERS_CRLF, WINHTTP_QUERY_STATUS_CODE,
        WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryHeaders,
        WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetOption, WinHttpSetTimeouts,
    },
    core::PCWSTR,
};

pub const USER_AGENT: &str = "Unlisted-Updater";

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn last_error(what: &str) -> io::Error {
    let e = io::Error::last_os_error();
    io::Error::new(e.kind(), format!("{what}: {e}"))
}

/// An open response; reading yields the body. Handles are closed on drop.
pub struct Response {
    session: *mut c_void,
    connect: *mut c_void,
    request: *mut c_void,
    pub status: u32,
    pub content_length: Option<u64>,
}

/// Per-request transport settings. `get` uses the updater defaults.
#[derive(Clone, Copy, Debug)]
pub struct Options<'a> {
    pub user_agent: &'a str,
    /// Applied to each WinHTTP phase (resolve, connect, send, receive), in milliseconds.
    pub timeout_ms: i32,
}

/// Starts a GET and reads the response headers (updater defaults).
pub fn get(url: &Url, accept: Option<&str>) -> io::Result<Response> {
    get_with(url, accept, Options { user_agent: USER_AGENT, timeout_ms: 15_000 })
}

/// Starts a GET with explicit options. Cookies and authentication are always disabled.
pub fn get_with(url: &Url, accept: Option<&str>, opts: Options<'_>) -> io::Result<Response> {
    let host = url.host_str().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "URL without host"))?;
    let secure = match url.scheme() {
        "https" => true,
        "http" => false,
        _ => return Err(io::Error::new(io::ErrorKind::InvalidInput, "unsupported URL scheme")),
    };
    let port = url.port_or_known_default().unwrap_or(443);
    let mut target = url.path().to_string();
    if let Some(q) = url.query() {
        target.push('?');
        target.push_str(q);
    }
    let agent = wide(opts.user_agent);
    let host_w = wide(host);
    let verb = wide("GET");
    let target_w = wide(&target);
    let headers: Option<Vec<u16>> = accept.map(|a| format!("Accept: {a}\r\n").encode_utf16().collect());

    let mut r = Response { session: ptr::null_mut(), connect: ptr::null_mut(), request: ptr::null_mut(), status: 0, content_length: None };
    // SAFETY: every pointer passed below comes from a live, NUL-terminated UTF-16 buffer that
    // outlives the call; handles are checked for null before use and owned by `r`, whose Drop
    // closes them exactly once (request first, then connection, then session).
    unsafe {
        r.session = WinHttpOpen(PCWSTR(agent.as_ptr()), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0);
        if r.session.is_null() {
            return Err(last_error("WinHttpOpen"));
        }
        WinHttpSetTimeouts(r.session, opts.timeout_ms, opts.timeout_ms, opts.timeout_ms, opts.timeout_ms.saturating_mul(2)).map_err(|e| io::Error::other(format!("timeouts: {e}")))?;
        r.connect = WinHttpConnect(r.session, PCWSTR(host_w.as_ptr()), port, 0);
        if r.connect.is_null() {
            return Err(last_error("WinHttpConnect"));
        }
        let flags = if secure { WINHTTP_FLAG_SECURE } else { WINHTTP_OPEN_REQUEST_FLAGS(0) };
        r.request = WinHttpOpenRequest(r.connect, PCWSTR(verb.as_ptr()), PCWSTR(target_w.as_ptr()), PCWSTR::null(), PCWSTR::null(), ptr::null(), flags);
        if r.request.is_null() {
            return Err(last_error("WinHttpOpenRequest"));
        }
        let disable = WINHTTP_DISABLE_COOKIES | WINHTTP_DISABLE_AUTHENTICATION;
        WinHttpSetOption(Some(r.request as *const c_void), WINHTTP_OPTION_DISABLE_FEATURE, Some(&disable.to_le_bytes()))
            .map_err(|e| io::Error::other(format!("disable cookies: {e}")))?;
        WinHttpSendRequest(r.request, headers.as_deref(), None, 0, 0, 0).map_err(|e| io::Error::other(format!("send: {e}")))?;
        WinHttpReceiveResponse(r.request, ptr::null_mut()).map_err(|e| io::Error::other(format!("receive: {e}")))?;
        r.status = query_number(r.request, WINHTTP_QUERY_STATUS_CODE).unwrap_or(0);
        r.content_length = query_number(r.request, WINHTTP_QUERY_CONTENT_LENGTH).map(u64::from);
    }
    Ok(r)
}

/// One request with a body and headers of the caller's choosing (`request`). Used by the
/// account client (veil-account): everything it sends is in `headers` and `body`.
#[derive(Clone, Debug)]
pub struct Request<'a> {
    pub method: &'a str,
    pub url: &'a Url,
    /// `(name, value)`; names and values must not contain CR or LF (refused).
    pub headers: &'a [(&'a str, &'a str)],
    pub body: &'a [u8],
    pub opts: Options<'a>,
}

/// A finished `request`: status, raw response headers (CRLF separated, as WinHTTP gives
/// them) and the body, read up to the caller's limit.
#[derive(Clone, Debug)]
pub struct FullResponse {
    pub status: u32,
    pub raw_headers: String,
    pub body: Vec<u8>,
}

impl FullResponse {
    /// Every value of the header `name` (case-insensitive), in order.
    pub fn header_values(&self, name: &str) -> Vec<&str> {
        header_values(&self.raw_headers, name)
    }
}

/// Values of `name` in a CRLF header block (the status line is skipped: it has no colon
/// before its first space).
pub fn header_values<'h>(raw: &'h str, name: &str) -> Vec<&'h str> {
    raw.split("\r\n")
        .skip(1)
        .filter_map(|line| line.split_once(':'))
        .filter(|(n, _)| n.trim().eq_ignore_ascii_case(name))
        .map(|(_, v)| v.trim())
        .collect()
}

/// Sends `req` and reads the whole answer (at most `max_body` bytes, else an error).
/// Redirects are never followed (a 3xx comes back as it is), WinHTTP's own cookie handling
/// and authentication are off, TLS certificates are validated by the system as for `get`.
pub fn request(req: &Request<'_>, max_body: usize) -> io::Result<FullResponse> {
    if req.headers.iter().any(|(n, v)| n.contains(['\r', '\n', ':']) || v.contains(['\r', '\n'])) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "header with CR, LF or a colon in its name"));
    }
    if !req.method.chars().all(|c| c.is_ascii_uppercase()) || req.method.is_empty() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "bad method"));
    }
    let body_len = u32::try_from(req.body.len()).map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "body too large"))?;
    let url = req.url;
    let host = url.host_str().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "URL without host"))?;
    let secure = match url.scheme() {
        "https" => true,
        "http" => false,
        _ => return Err(io::Error::new(io::ErrorKind::InvalidInput, "unsupported URL scheme")),
    };
    let port = url.port_or_known_default().unwrap_or(443);
    let mut target = url.path().to_string();
    if let Some(q) = url.query() {
        target.push('?');
        target.push_str(q);
    }
    let agent = wide(req.opts.user_agent);
    let host_w = wide(host);
    let verb = wide(req.method);
    let target_w = wide(&target);
    let mut header_text = String::new();
    for (n, v) in req.headers {
        header_text.push_str(n);
        header_text.push_str(": ");
        header_text.push_str(v);
        header_text.push_str("\r\n");
    }
    let headers: Vec<u16> = header_text.encode_utf16().collect();
    let timeout = req.opts.timeout_ms;

    let mut r = Response { session: ptr::null_mut(), connect: ptr::null_mut(), request: ptr::null_mut(), status: 0, content_length: None };
    let raw_headers;
    // SAFETY: as in `get_with`: every pointer comes from a live buffer that outlives the call
    // (`req.body` is borrowed for the whole function), handles are null-checked and owned by
    // `r`, whose Drop closes them once.
    unsafe {
        r.session = WinHttpOpen(PCWSTR(agent.as_ptr()), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0);
        if r.session.is_null() {
            return Err(last_error("WinHttpOpen"));
        }
        WinHttpSetTimeouts(r.session, timeout, timeout, timeout, timeout.saturating_mul(2)).map_err(|e| io::Error::other(format!("timeouts: {e}")))?;
        r.connect = WinHttpConnect(r.session, PCWSTR(host_w.as_ptr()), port, 0);
        if r.connect.is_null() {
            return Err(last_error("WinHttpConnect"));
        }
        let flags = if secure { WINHTTP_FLAG_SECURE } else { WINHTTP_OPEN_REQUEST_FLAGS(0) };
        r.request = WinHttpOpenRequest(r.connect, PCWSTR(verb.as_ptr()), PCWSTR(target_w.as_ptr()), PCWSTR::null(), PCWSTR::null(), ptr::null(), flags);
        if r.request.is_null() {
            return Err(last_error("WinHttpOpenRequest"));
        }
        let disable = WINHTTP_DISABLE_COOKIES | WINHTTP_DISABLE_AUTHENTICATION;
        WinHttpSetOption(Some(r.request as *const c_void), WINHTTP_OPTION_DISABLE_FEATURE, Some(&disable.to_le_bytes()))
            .map_err(|e| io::Error::other(format!("disable cookies: {e}")))?;
        let never = WINHTTP_OPTION_REDIRECT_POLICY_NEVER;
        WinHttpSetOption(Some(r.request as *const c_void), WINHTTP_OPTION_REDIRECT_POLICY, Some(&never.to_le_bytes()))
            .map_err(|e| io::Error::other(format!("redirect policy: {e}")))?;
        let body_ptr = if req.body.is_empty() { None } else { Some(req.body.as_ptr() as *const c_void) };
        let hdrs = if headers.is_empty() { None } else { Some(headers.as_slice()) };
        WinHttpSendRequest(r.request, hdrs, body_ptr, body_len, body_len, 0).map_err(|e| io::Error::other(format!("send: {e}")))?;
        WinHttpReceiveResponse(r.request, ptr::null_mut()).map_err(|e| io::Error::other(format!("receive: {e}")))?;
        r.status = query_number(r.request, WINHTTP_QUERY_STATUS_CODE).unwrap_or(0);
        raw_headers = query_raw_headers(r.request).unwrap_or_default();
    }
    let mut body = Vec::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = r.read(&mut buf)?;
        if n == 0 {
            break;
        }
        if body.len() + n > max_body {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "response body too large"));
        }
        body.extend_from_slice(&buf[..n]);
    }
    Ok(FullResponse { status: r.status, raw_headers, body })
}

/// SAFETY: `request` must be a valid request handle with a received response.
unsafe fn query_raw_headers(request: *mut c_void) -> Option<String> {
    let mut len = 0u32;
    // SAFETY: first call with no buffer only reports the needed size in bytes (it fails with
    // ERROR_INSUFFICIENT_BUFFER, which is expected); the second call writes at most `len`
    // bytes into `buf`, which holds that many.
    unsafe {
        let _ = WinHttpQueryHeaders(request, WINHTTP_QUERY_RAW_HEADERS_CRLF, PCWSTR::null(), None, &mut len, ptr::null_mut());
        if len == 0 || len > 1 << 20 {
            return None;
        }
        let mut buf = vec![0u16; (len as usize).div_ceil(2)];
        WinHttpQueryHeaders(request, WINHTTP_QUERY_RAW_HEADERS_CRLF, PCWSTR::null(), Some(buf.as_mut_ptr() as *mut c_void), &mut len, ptr::null_mut())
            .ok()?;
        let chars = (len as usize / 2).min(buf.len());
        Some(String::from_utf16_lossy(&buf[..chars]))
    }
}

/// SAFETY: `request` must be a valid request handle with a received response.
unsafe fn query_number(request: *mut c_void, what: u32) -> Option<u32> {
    let mut value = 0u32;
    let mut len = size_of::<u32>() as u32;
    // SAFETY: `value`/`len` are valid for writes and `len` is the buffer size in bytes.
    unsafe {
        WinHttpQueryHeaders(request, what | WINHTTP_QUERY_FLAG_NUMBER, PCWSTR::null(), Some(&mut value as *mut u32 as *mut c_void), &mut len, ptr::null_mut())
            .ok()?;
    }
    Some(value)
}

impl Read for Response {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        let want = buf.len().min(1 << 20) as u32;
        let mut got = 0u32;
        // SAFETY: `buf` is valid for `want` bytes; `got` is a valid out pointer; the request
        // handle is open for the lifetime of `self`.
        unsafe { WinHttpReadData(self.request, buf.as_mut_ptr() as *mut c_void, want, &mut got) }
            .map_err(|e| io::Error::other(format!("read: {e}")))?;
        Ok(got as usize)
    }
}

impl Drop for Response {
    fn drop(&mut self) {
        for h in [self.request, self.connect, self.session] {
            if !h.is_null() {
                // SAFETY: each handle was returned by WinHTTP and is closed once.
                unsafe {
                    let _ = WinHttpCloseHandle(h);
                }
            }
        }
    }
}
