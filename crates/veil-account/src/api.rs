//! The mail API's rules, as the desktop mail client follows them
//! (unlisted-mail `apps/desktop/src-tauri/src/unlisted/api.rs`): base URL, CSRF headers,
//! problem bodies, `Retry-After`, the session cookie handled by hand.

use serde_json::Value;

pub const DEFAULT_BASE: &str = "https://unlistd.xyz/mail/api/v1";
pub const DEFAULT_ORIGIN: &str = "https://unlistd.xyz";
/// The domain a bare user name signs in with.
pub const DEFAULT_DOMAIN: &str = "unlistd.xyz";
pub const SESSION_COOKIE: &str = "__Host-pm_session";
pub const CSRF_HEADER: &str = "X-Requested-With";
pub const CSRF_HEADER_VALUE: &str = "private-mail";
/// Fixed, carries nothing about the install.
pub const USER_AGENT: &str = "Unlisted-Browser";
/// Shown in the account's device list.
pub const DEVICE_LABEL: &str = "Unlisted browser";
/// Debug builds only: point the client at a local test server (`http://127.0.0.1:port/...`).
pub const API_ENV: &str = "VEIL_ACCOUNT_API";
/// Debug builds only: the `Origin` that test server expects (default [`DEFAULT_ORIGIN`]).
pub const ORIGIN_ENV: &str = "VEIL_ACCOUNT_ORIGIN";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApiConfig {
    /// Without a trailing slash.
    pub base: String,
    pub origin: String,
}

impl ApiConfig {
    pub fn production() -> Self {
        Self { base: DEFAULT_BASE.into(), origin: DEFAULT_ORIGIN.into() }
    }

    /// The constants in release builds; in debug builds [`API_ENV`] may override them.
    pub fn from_env() -> Self {
        #[cfg(debug_assertions)]
        {
            if let Ok(base) = std::env::var(API_ENV) {
                let origin = std::env::var(ORIGIN_ENV).unwrap_or_else(|_| DEFAULT_ORIGIN.into());
                match Self::custom(&base, &origin) {
                    Ok(c) => {
                        tracing::warn!("account API base overridden for local testing");
                        return c;
                    }
                    Err(e) => tracing::error!("ignoring {API_ENV}: {e}"),
                }
            }
        }
        Self::production()
    }

    /// A non-default endpoint: https, or plain http to a loopback host only.
    pub fn custom(base: &str, origin: &str) -> Result<Self, String> {
        let u = url::Url::parse(base).map_err(|_| "invalid API base URL".to_string())?;
        let loopback = matches!(u.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"));
        match u.scheme() {
            "https" => {}
            "http" if loopback => {}
            _ => return Err("the API base must be https (http only for loopback)".into()),
        }
        if u.query().is_some() || u.fragment().is_some() || !u.username().is_empty() || u.password().is_some() {
            return Err("invalid API base URL".into());
        }
        Ok(Self { base: base.trim_end_matches('/').to_string(), origin: origin.trim_end_matches('/').to_string() })
    }

    pub fn url(&self, path: &str) -> Result<url::Url, String> {
        url::Url::parse(&format!("{}{}", self.base, path)).map_err(|e| e.to_string())
    }
}

/// `name@domain` (lower case) from what the user typed; a bare `name` gets `@unlistd.xyz`.
/// Only a plain addr-spec is accepted (ASCII, one `@`, no spaces or specials).
pub fn normalize_login(input: &str) -> Result<String, String> {
    let s = input.trim().to_ascii_lowercase();
    let s = if s.contains('@') { s } else { format!("{s}@{DEFAULT_DOMAIN}") };
    let Some((local, domain)) = s.split_once('@') else { return Err("Enter your unlisted address.".into()) };
    let local_ok = !local.is_empty()
        && local.len() <= 64
        && !local.starts_with('.')
        && !local.ends_with('.')
        && !local.contains("..")
        && local.chars().all(|c| c.is_ascii_alphanumeric() || "._-+".contains(c));
    let domain_ok = domain.len() <= 253
        && domain.contains('.')
        && domain.split('.').all(|l| !l.is_empty() && l.len() <= 63 && !l.starts_with('-') && !l.ends_with('-') && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'));
    if !local_ok || !domain_ok || s.len() > 254 {
        return Err("That is not a valid address.".into());
    }
    Ok(s)
}

/// Parsed `{ error: { code, message } }` / problem+json body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub code: String,
    pub message: String,
}

/// Same precedence as the mail clients: problem+json `type` tail, `detail`, top-level
/// `code`, then the `{ error: { code, message } }` envelope.
pub fn parse_problem(status: u16, body: &[u8]) -> Problem {
    let mut code = format!("http_{status}");
    let mut message = format!("Request failed ({status})");
    if let Ok(Value::Object(b)) = serde_json::from_slice::<Value>(body) {
        if let Some(t) = b.get("type").and_then(Value::as_str)
            && let Some(tail) = t.rsplit([':', '/']).next().filter(|s| !s.is_empty())
        {
            code = tail.to_string();
        }
        if let Some(d) = b.get("detail").and_then(Value::as_str) {
            message = d.to_string();
        }
        if let Some(c) = b.get("code").and_then(Value::as_str) {
            code = c.to_string();
        }
        if let Some(Value::Object(e)) = b.get("error") {
            if let Some(c) = e.get("code").and_then(Value::as_str) {
                code = c.to_string();
            }
            if let Some(m) = e.get("message").and_then(Value::as_str) {
                message = m.to_string();
            }
        }
    }
    let message: String = message.chars().filter(|c| !c.is_control()).take(300).collect();
    Problem { code, message }
}

pub fn parse_retry_after(v: Option<&str>) -> Option<u32> {
    let v = v?.trim();
    if v.is_empty() || !v.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    v.parse().ok()
}

/// "30 seconds", "about 5 minutes", "about 2 hours".
pub fn wait_text(seconds: u32) -> String {
    if seconds < 90 {
        format!("{} second{}", seconds.max(1), if seconds == 1 { "" } else { "s" })
    } else if seconds < 5400 {
        format!("about {} minutes", (seconds as f64 / 60.0).round() as u32)
    } else {
        let h = (seconds as f64 / 3600.0).round() as u32;
        format!("about {h} hour{}", if h == 1 { "" } else { "s" })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CookieUpdate {
    Set(String),
    Clear,
}

/// The session cookie's new value in a list of `Set-Cookie` header values, if any.
pub fn cookie_update<'a>(set_cookie_headers: impl IntoIterator<Item = &'a str>) -> Option<CookieUpdate> {
    let mut out = None;
    for h in set_cookie_headers {
        let first = h.split(';').next().unwrap_or("");
        let Some((name, value)) = first.split_once('=') else { continue };
        if name.trim() != SESSION_COOKIE {
            continue;
        }
        let value = value.trim();
        let expired = h.to_ascii_lowercase().contains("max-age=0");
        out = Some(if value.is_empty() || expired { CookieUpdate::Clear } else { CookieUpdate::Set(value.to_string()) });
    }
    out
}

/// A cookie value is an opaque token; refuse anything that could break a header.
pub fn valid_token(v: &str) -> bool {
    !v.is_empty() && v.len() <= 512 && v.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '~' | '+' | '/' | '='))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn logins() {
        assert_eq!(normalize_login("  Alice ").unwrap(), "alice@unlistd.xyz");
        assert_eq!(normalize_login("Bob@Example.ORG").unwrap(), "bob@example.org");
        assert_eq!(normalize_login("a.b-c+d@x.y").unwrap(), "a.b-c+d@x.y");
        for bad in ["", "@x.y", "a@b", "a b@c.d", "a@@c.d", ".a@c.d", "a..b@c.d", "a@-c.d", "é@c.d", "a@c.d\r\nx"] {
            assert!(normalize_login(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn problems() {
        let p = parse_problem(409, br#"{"error":{"code":"conflict","message":"Changed"},"revision":7}"#);
        assert_eq!(p, Problem { code: "conflict".into(), message: "Changed".into() });
        let p = parse_problem(400, br#"{"type":"urn:x:limit","detail":"Too big","code":"too_big"}"#);
        assert_eq!((p.code.as_str(), p.message.as_str()), ("too_big", "Too big"));
        let p = parse_problem(502, b"<html>");
        assert_eq!(p.code, "http_502");
        assert_eq!(parse_problem(400, br#"{"error":{"code":"x","message":"a\u0007b"}}"#).message, "ab");
    }

    #[test]
    fn retry_after_and_wait() {
        assert_eq!(parse_retry_after(Some(" 30 ")), Some(30));
        assert_eq!(parse_retry_after(Some("Wed, 21 Oct")), None);
        assert_eq!(parse_retry_after(None), None);
        assert_eq!(wait_text(1), "1 second");
        assert_eq!(wait_text(120), "about 2 minutes");
        assert_eq!(wait_text(7200), "about 2 hours");
    }

    #[test]
    fn cookies() {
        let h = ["__Host-pm_session=abc123; Path=/; HttpOnly; Secure; SameSite=Strict; Max-Age=86400"];
        assert_eq!(cookie_update(h), Some(CookieUpdate::Set("abc123".into())));
        let c = ["__Host-pm_session=; Path=/; Max-Age=0"];
        assert_eq!(cookie_update(c), Some(CookieUpdate::Clear));
        assert_eq!(cookie_update(["other=1"]), None);
        assert!(!valid_token("a b") && !valid_token("a\r\nb") && valid_token("abc-DEF_123.~"));
    }

    #[test]
    fn api_base_rules() {
        assert!(ApiConfig::custom("https://example.org/api/v1", "https://example.org").is_ok());
        assert!(ApiConfig::custom("http://127.0.0.1:8787/api/v1", "http://localhost").is_ok());
        assert!(ApiConfig::custom("http://example.org/api/v1", "x").is_err());
        assert!(ApiConfig::custom("https://u:p@example.org", "x").is_err());
        assert_eq!(ApiConfig::production().base, "https://unlistd.xyz/mail/api/v1");
        assert_eq!(ApiConfig::custom("https://e.org/v1/", "https://e.org/").unwrap().base, "https://e.org/v1");
    }
}
