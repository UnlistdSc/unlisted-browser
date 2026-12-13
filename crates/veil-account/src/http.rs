//! Transport: one blocking HTTP exchange. Production uses WinHTTP through
//! `veil_update::winhttp::request` (system TLS with certificate validation, system proxy,
//! redirects never followed, WinHTTP's own cookies and authentication off).

use std::io;

/// Largest answer accepted: a 4 MiB blob is ~5.6 MiB of base64 plus JSON.
pub const MAX_RESPONSE: usize = 8 * 1024 * 1024;
const TIMEOUT_MS: i32 = 20_000;

#[derive(Clone, Debug)]
pub struct HttpRequest {
    pub method: &'static str,
    pub url: url::Url,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

#[derive(Clone, Debug, Default)]
pub struct HttpResponse {
    pub status: u16,
    /// `(name, value)` in order; names as sent.
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl HttpResponse {
    pub fn header_values(&self, name: &str) -> impl Iterator<Item = &str> {
        self.headers.iter().filter(move |(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        self.header_values(name).next()
    }
}

pub trait Transport: Send + Sync {
    /// `Err` means no answer at all (offline, timeout, TLS failure).
    fn send(&self, req: &HttpRequest) -> io::Result<HttpResponse>;
}

/// `name: value` lines of a CRLF header block (the status line is skipped).
pub fn parse_raw_headers(raw: &str) -> Vec<(String, String)> {
    raw.split("\r\n")
        .skip(1)
        .filter_map(|l| l.split_once(':'))
        .map(|(n, v)| (n.trim().to_string(), v.trim().to_string()))
        .filter(|(n, _)| !n.is_empty())
        .collect()
}

/// The real transport.
#[derive(Clone, Copy, Debug, Default)]
pub struct WinHttp;

#[cfg(windows)]
impl Transport for WinHttp {
    fn send(&self, req: &HttpRequest) -> io::Result<HttpResponse> {
        use veil_update::winhttp;
        let headers: Vec<(&str, &str)> = req.headers.iter().map(|(n, v)| (n.as_str(), v.as_str())).collect();
        let r = winhttp::request(
            &winhttp::Request {
                method: req.method,
                url: &req.url,
                headers: &headers,
                body: &req.body,
                opts: winhttp::Options { user_agent: crate::api::USER_AGENT, timeout_ms: TIMEOUT_MS },
            },
            MAX_RESPONSE,
        )?;
        Ok(HttpResponse { status: u16::try_from(r.status).unwrap_or(0), headers: parse_raw_headers(&r.raw_headers), body: r.body })
    }
}

#[cfg(not(windows))]
impl Transport for WinHttp {
    fn send(&self, _req: &HttpRequest) -> io::Result<HttpResponse> {
        Err(io::Error::new(io::ErrorKind::Unsupported, "no HTTP transport on this platform"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raw_headers() {
        let h = parse_raw_headers("HTTP/1.1 200 OK\r\nSet-Cookie: a=1; Path=/\r\nset-cookie: b=2\r\nRetry-After: 5\r\n\r\n");
        let r = HttpResponse { status: 200, headers: h, body: vec![] };
        assert_eq!(r.header_values("SET-COOKIE").collect::<Vec<_>>(), ["a=1; Path=/", "b=2"]);
        assert_eq!(r.header("retry-after"), Some("5"));
    }

    /// The real WinHTTP path against a loopback server: method, headers and body go out as
    /// given, `Set-Cookie` comes back, and a redirect is not followed.
    #[cfg(windows)]
    #[test]
    fn winhttp_loopback() {
        use std::io::{BufRead, BufReader, Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let mut seen = Vec::new();
            for i in 0..2 {
                let (mut s, _) = listener.accept().unwrap();
                let mut r = BufReader::new(s.try_clone().unwrap());
                let mut head = String::new();
                let mut len = 0usize;
                loop {
                    let mut line = String::new();
                    r.read_line(&mut line).unwrap();
                    if line == "\r\n" || line.is_empty() {
                        break;
                    }
                    if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                        len = v.trim().parse().unwrap();
                    }
                    head.push_str(&line);
                }
                let mut body = vec![0u8; len];
                r.read_exact(&mut body).unwrap();
                seen.push((head, body));
                let resp = if i == 0 {
                    "HTTP/1.1 200 OK\r\nSet-Cookie: __Host-pm_session=tok; Path=/\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok".to_string()
                } else {
                    "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:1/elsewhere\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_string()
                };
                s.write_all(resp.as_bytes()).unwrap();
            }
            seen
        });
        let url = url::Url::parse(&format!("http://127.0.0.1:{port}/v1/x")).unwrap();
        let req = HttpRequest {
            method: "PUT",
            url: url.clone(),
            headers: vec![("Origin".into(), "https://unlistd.xyz".into()), ("Content-Type".into(), "application/json".into())],
            body: b"{\"a\":1}".to_vec(),
        };
        let r = WinHttp.send(&req).unwrap();
        assert_eq!((r.status, r.body.as_slice()), (200, &b"ok"[..]));
        assert_eq!(r.header("set-cookie"), Some("__Host-pm_session=tok; Path=/"));
        let r = WinHttp.send(&HttpRequest { method: "GET", url, headers: vec![], body: vec![] }).unwrap();
        assert_eq!(r.status, 302, "redirects are not followed");
        let seen = server.join().unwrap();
        assert!(seen[0].0.starts_with("PUT /v1/x HTTP/1.1"));
        assert!(seen[0].0.contains("Origin: https://unlistd.xyz"));
        assert!(seen[0].0.contains("User-Agent: Unlisted-Browser"));
        assert_eq!(seen[0].1, b"{\"a\":1}");
    }
}
