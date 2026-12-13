//! The account endpoints. Every request carries `Origin`, `X-Requested-With: private-mail`
//! and, once signed in, the session cookie (set by hand; there is no cookie jar). Redirects are
//! never followed by the transport, so the cookie cannot reach another host.

use std::sync::Arc;

use base64::Engine as _;
use serde_json::{Value, json};
use zeroize::Zeroizing;

use crate::Error;
use crate::api::{self, ApiConfig, CookieUpdate};
use crate::http::{HttpRequest, HttpResponse, Transport};

/// Decoded sync blob limit of the server.
pub const MAX_BLOB: usize = 4 * 1024 * 1024;

/// `GET /browser-sync`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Remote {
    pub revision: i64,
    pub updated_at: String,
    pub data: Vec<u8>,
}

pub struct Client {
    transport: Arc<dyn Transport>,
    cfg: ApiConfig,
    cookie: Option<Zeroizing<String>>,
}

impl Client {
    pub fn new(transport: Arc<dyn Transport>, cfg: ApiConfig) -> Self {
        Self { transport, cfg, cookie: None }
    }

    pub fn with_cookie(mut self, cookie: Option<String>) -> Self {
        self.cookie = cookie.filter(|c| api::valid_token(c)).map(Zeroizing::new);
        self
    }

    pub fn cookie(&self) -> Option<&str> {
        self.cookie.as_deref().map(String::as_str)
    }

    fn request(&mut self, method: &'static str, path: &str, body: Option<Vec<u8>>) -> Result<HttpResponse, Error> {
        let url = self.cfg.url(path).map_err(Error::Local)?;
        let mut headers = vec![
            ("Origin".to_string(), self.cfg.origin.clone()),
            (api::CSRF_HEADER.to_string(), api::CSRF_HEADER_VALUE.to_string()),
            ("Accept".to_string(), "application/json".to_string()),
        ];
        if body.is_some() {
            headers.push(("Content-Type".into(), "application/json".into()));
        }
        if let Some(c) = &self.cookie {
            headers.push(("Cookie".into(), format!("{}={}", api::SESSION_COOKIE, c.as_str())));
        }
        let req = HttpRequest { method, url, headers, body: body.unwrap_or_default() };
        let resp = self.transport.send(&req).map_err(|e| Error::Offline(e.to_string()))?;
        if resp.status == 0 {
            return Err(Error::Offline("no answer".into()));
        }
        if let Some(u) = api::cookie_update(resp.header_values("set-cookie")) {
            self.cookie = match u {
                CookieUpdate::Set(v) if api::valid_token(&v) => Some(Zeroizing::new(v)),
                CookieUpdate::Set(_) => self.cookie.take(),
                CookieUpdate::Clear => None,
            };
        }
        Ok(resp)
    }

    /// Non-2xx of an authenticated call.
    fn failure(resp: &HttpResponse) -> Error {
        let p = api::parse_problem(resp.status, &resp.body[..resp.body.len().min(64 * 1024)]);
        match resp.status {
            401 => Error::SessionExpired,
            413 => Error::TooLarge,
            429 => Error::RateLimited(api::parse_retry_after(resp.header("retry-after"))),
            300..=399 => Error::Server(format!("unexpected redirect ({})", resp.status)),
            400..=499 => Error::Server(format!("{}: {}", p.code, p.message)),
            s => Error::Server(format!("the server answered {s}")),
        }
    }

    /// `POST /auth/login`. `second`: a 6-digit TOTP code or a recovery code.
    pub fn login(&mut self, login: &str, password: &str, second: Option<&str>) -> Result<(), Error> {
        let mut body = json!({ "login": login, "password": password, "deviceLabel": api::DEVICE_LABEL });
        let second = second.map(str::trim).filter(|c| !c.is_empty());
        if let Some(code) = second {
            if code.len() == 6 && code.chars().all(|c| c.is_ascii_digit()) {
                body["totp"] = json!(code);
            } else {
                body["recoveryCode"] = json!(code);
            }
        }
        let bytes = Zeroizing::new(body.to_string().into_bytes());
        drop(body);
        // A prior cookie is sent along so the server ends that session (no fixation).
        let resp = self.request("POST", "/auth/login", Some(bytes.to_vec()))?;
        match resp.status {
            200..=299 => {
                if self.cookie.is_none() {
                    return Err(Error::Server("the server did not start a session".into()));
                }
                Ok(())
            }
            401 => {
                let p = api::parse_problem(401, &resp.body);
                Err(match p.code.as_str() {
                    "second_factor_required" => Error::SecondFactorRequired,
                    _ if second.is_some() => Error::InvalidSecondFactor,
                    _ => Error::InvalidCredentials,
                })
            }
            400 => Err(Error::InvalidCredentials),
            _ => Err(Self::failure(&resp)),
        }
    }

    /// `POST /auth/logout`, best effort; the local session is dropped either way.
    pub fn logout(&mut self) {
        if self.cookie.is_some()
            && let Err(e) = self.request("POST", "/auth/logout", None)
        {
            tracing::info!("account logout request failed: {e}");
        }
        self.cookie = None;
    }

    /// `GET /auth/session`: the signed-in login, `Err(SessionExpired)` when the session ended.
    pub fn session(&mut self) -> Result<Option<String>, Error> {
        let resp = self.request("GET", "/auth/session", None)?;
        if !(200..300).contains(&resp.status) {
            return Err(Self::failure(&resp));
        }
        let v: Value = serde_json::from_slice(&resp.body).map_err(|_| Error::Server("unexpected session answer".into()))?;
        Ok(v.pointer("/user/login").and_then(Value::as_str).map(str::to_ascii_lowercase))
    }

    /// `GET /browser-sync`; `None` when there is no copy yet.
    pub fn get_sync(&mut self) -> Result<Option<Remote>, Error> {
        let resp = self.request("GET", "/browser-sync", None)?;
        if resp.status == 404 {
            return Ok(None);
        }
        if !(200..300).contains(&resp.status) {
            return Err(Self::failure(&resp));
        }
        let v: Value = serde_json::from_slice(&resp.body).map_err(|_| Error::Server("unexpected sync answer".into()))?;
        let revision = v.get("revision").and_then(Value::as_i64).ok_or_else(|| Error::Server("sync answer without revision".into()))?;
        let data = v.get("data").and_then(Value::as_str).ok_or_else(|| Error::Server("sync answer without data".into()))?;
        let data = base64::engine::general_purpose::STANDARD.decode(data).map_err(|_| Error::Server("sync data is not base64".into()))?;
        if data.len() > MAX_BLOB {
            return Err(Error::Server("sync data larger than allowed".into()));
        }
        let updated_at = v.get("updatedAt").and_then(Value::as_str).unwrap_or_default().chars().take(64).collect();
        Ok(Some(Remote { revision, updated_at, data }))
    }

    /// `PUT /browser-sync`; returns the new revision. `base_revision` 0 = no copy yet.
    pub fn put_sync(&mut self, base_revision: i64, data: &[u8]) -> Result<i64, Error> {
        if data.len() > MAX_BLOB {
            return Err(Error::TooLarge);
        }
        let body = json!({ "baseRevision": base_revision, "data": base64::engine::general_purpose::STANDARD.encode(data) });
        let resp = self.request("PUT", "/browser-sync", Some(body.to_string().into_bytes()))?;
        if resp.status == 409 {
            let v: Value = serde_json::from_slice(&resp.body).unwrap_or(Value::Null);
            return Err(Error::Conflict(v.get("revision").and_then(Value::as_i64).unwrap_or(-1)));
        }
        if !(200..300).contains(&resp.status) {
            return Err(Self::failure(&resp));
        }
        let v: Value = serde_json::from_slice(&resp.body).map_err(|_| Error::Server("unexpected sync answer".into()))?;
        v.get("revision").and_then(Value::as_i64).ok_or_else(|| Error::Server("sync answer without revision".into()))
    }

    /// `DELETE /browser-sync` (no copy is fine too).
    pub fn delete_sync(&mut self) -> Result<(), Error> {
        let resp = self.request("DELETE", "/browser-sync", None)?;
        match resp.status {
            200..=299 | 404 => Ok(()),
            _ => Err(Self::failure(&resp)),
        }
    }
}

#[cfg(test)]
pub(crate) mod mock {
    //! An in-memory server speaking the auth + browser-sync contract.
    use super::*;
    use std::sync::Mutex;

    #[derive(Default)]
    pub struct State {
        pub password: String,
        pub totp: Option<String>,
        pub sessions: Vec<String>,
        pub blob: Option<(i64, Vec<u8>)>,
        pub requests: Vec<HttpRequest>,
        pub offline: bool,
        /// Answer the next PUT with 409 once (someone else wrote in between).
        pub conflict_once: bool,
    }

    #[derive(Default)]
    pub struct Mock(pub Mutex<State>);

    fn json_resp(status: u16, v: Value) -> HttpResponse {
        HttpResponse { status, headers: vec![("Content-Type".into(), "application/json".into())], body: v.to_string().into_bytes() }
    }

    impl Transport for Mock {
        fn send(&self, req: &HttpRequest) -> std::io::Result<HttpResponse> {
            let mut s = self.0.lock().unwrap();
            if s.offline {
                return Err(std::io::Error::other("offline"));
            }
            s.requests.push(req.clone());
            let hdr = |n: &str| req.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(n)).map(|(_, v)| v.clone());
            assert_eq!(hdr("origin").as_deref(), Some("https://unlistd.xyz"));
            assert_eq!(hdr("x-requested-with").as_deref(), Some("private-mail"));
            let cookie = hdr("cookie").and_then(|c| c.strip_prefix("__Host-pm_session=").map(str::to_string));
            let authed = cookie.as_ref().is_some_and(|c| s.sessions.contains(c));
            let path = req.url.path().trim_start_matches("/mail/api/v1");
            let body: Value = serde_json::from_slice(&req.body).unwrap_or(Value::Null);
            Ok(match (req.method, path) {
                ("POST", "/auth/login") => {
                    if body["password"] != json!(s.password) || body["login"] != json!("alice@unlistd.xyz") {
                        json_resp(401, json!({"error":{"code":"invalid_credentials","message":"Invalid credentials"}}))
                    } else if s.totp.is_some() && body["totp"].is_null() && body["recoveryCode"].is_null() {
                        json_resp(401, json!({"error":{"code":"second_factor_required","message":"x"}}))
                    } else if s.totp.as_ref().is_some_and(|t| body["totp"] != json!(t) && body["recoveryCode"] != json!("recovery-1")) {
                        json_resp(401, json!({"error":{"code":"invalid_credentials","message":"x"}}))
                    } else {
                        let tok = format!("tok{}", s.sessions.len() + 1);
                        s.sessions.push(tok.clone());
                        let mut r = json_resp(200, json!({"user":{"id":"u1","login":"alice@unlistd.xyz"}}));
                        r.headers.push(("Set-Cookie".into(), format!("__Host-pm_session={tok}; Path=/; HttpOnly; Secure")));
                        r
                    }
                }
                _ if !authed => json_resp(401, json!({"error":{"code":"unauthorized","message":"x"}})),
                ("POST", "/auth/logout") => {
                    let c = cookie.unwrap();
                    s.sessions.retain(|x| *x != c);
                    let mut r = json_resp(200, json!({}));
                    r.headers.push(("Set-Cookie".into(), "__Host-pm_session=; Path=/; Max-Age=0".into()));
                    r
                }
                ("GET", "/auth/session") => json_resp(200, json!({"user":{"login":"alice@unlistd.xyz"}})),
                ("GET", "/browser-sync") => match &s.blob {
                    None => json_resp(404, json!({"error":{"code":"not_found","message":"x"}})),
                    Some((rev, data)) => json_resp(
                        200,
                        json!({"revision": rev, "updatedAt": "2026-12-13T00:00:00Z", "data": base64::engine::general_purpose::STANDARD.encode(data)}),
                    ),
                },
                ("PUT", "/browser-sync") => {
                    let cur = s.blob.as_ref().map(|b| b.0).unwrap_or(0);
                    if s.conflict_once {
                        s.conflict_once = false;
                        return Ok(json_resp(409, json!({"error":{"code":"conflict","message":"x"},"revision": cur})));
                    }
                    if body["baseRevision"] != json!(cur) {
                        return Ok(json_resp(409, json!({"error":{"code":"conflict","message":"x"},"revision": cur})));
                    }
                    let data = base64::engine::general_purpose::STANDARD.decode(body["data"].as_str().unwrap()).unwrap();
                    if data.len() > MAX_BLOB {
                        return Ok(json_resp(413, json!({"error":{"code":"too_large","message":"x"}})));
                    }
                    s.blob = Some((cur + 1, data));
                    json_resp(200, json!({"revision": cur + 1, "updatedAt": "2026-12-13T00:00:00Z"}))
                }
                ("DELETE", "/browser-sync") => {
                    s.blob = None;
                    HttpResponse { status: 204, headers: vec![], body: vec![] }
                }
                _ => json_resp(404, json!({"error":{"code":"not_found","message":"x"}})),
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::mock::Mock;
    use super::*;

    fn client(m: &Arc<Mock>) -> Client {
        Client::new(m.clone(), ApiConfig::production())
    }

    #[test]
    fn login_flow_with_second_factor() {
        let m = Arc::new(Mock::default());
        m.0.lock().unwrap().password = "pw".into();
        m.0.lock().unwrap().totp = Some("123456".into());
        let mut c = client(&m);
        assert_eq!(c.login("alice@unlistd.xyz", "nope", None), Err(Error::InvalidCredentials));
        assert_eq!(c.login("alice@unlistd.xyz", "pw", None), Err(Error::SecondFactorRequired));
        assert_eq!(c.login("alice@unlistd.xyz", "pw", Some("000000")), Err(Error::InvalidSecondFactor));
        assert_eq!(c.login("alice@unlistd.xyz", "pw", Some("123456")), Ok(()));
        assert_eq!(c.cookie(), Some("tok1"));
        assert_eq!(c.session().unwrap().as_deref(), Some("alice@unlistd.xyz"));
        c.logout();
        assert!(c.cookie().is_none());
        let mut c = client(&m).with_cookie(Some("tok1".into()));
        assert_eq!(c.session(), Err(Error::SessionExpired), "logout ended the session on the server");
    }

    #[test]
    fn sync_endpoints() {
        let m = Arc::new(Mock::default());
        m.0.lock().unwrap().password = "pw".into();
        let mut c = client(&m);
        c.login("alice@unlistd.xyz", "pw", None).unwrap();
        assert_eq!(c.get_sync().unwrap(), None);
        assert_eq!(c.put_sync(0, b"one").unwrap(), 1);
        assert_eq!(c.put_sync(0, b"two"), Err(Error::Conflict(1)));
        assert_eq!(c.put_sync(1, b"two").unwrap(), 2);
        assert_eq!(c.get_sync().unwrap().unwrap().data, b"two");
        assert_eq!(c.put_sync(2, &vec![0u8; MAX_BLOB + 1]), Err(Error::TooLarge));
        c.delete_sync().unwrap();
        assert_eq!(c.get_sync().unwrap(), None);
        m.0.lock().unwrap().offline = true;
        assert!(matches!(c.get_sync(), Err(Error::Offline(_))));
        // The password went out only in the login request.
        let s = m.0.lock().unwrap();
        let with_pw = s.requests.iter().filter(|r| String::from_utf8_lossy(&r.body).contains("\"pw\"")).count();
        assert_eq!(with_pw, 1);
    }

    #[test]
    fn rate_limit_and_redirects() {
        struct Fixed(u16, Vec<(String, String)>);
        impl Transport for Fixed {
            fn send(&self, _: &HttpRequest) -> std::io::Result<HttpResponse> {
                Ok(HttpResponse { status: self.0, headers: self.1.clone(), body: vec![] })
            }
        }
        let mut c = Client::new(Arc::new(Fixed(429, vec![("Retry-After".into(), "60".into())])), ApiConfig::production());
        assert_eq!(c.login("a@b.c", "p", None), Err(Error::RateLimited(Some(60))));
        let mut c = Client::new(Arc::new(Fixed(302, vec![])), ApiConfig::production()).with_cookie(Some("t".into()));
        assert!(matches!(c.get_sync(), Err(Error::Server(_))));
    }
}
