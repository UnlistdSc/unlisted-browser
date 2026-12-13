//! Live search suggestions for the address bar.
//!
//! Privacy contract (docs/SECURITY.md section 4, "Search suggestions"):
//! * Only the text typed into the address bar / new tab search box is sent, to the selected
//!   engine's suggest endpoint, and only when the user setting is on, the window is not
//!   private and [`eligible`] accepts the text (never URLs, file paths, `veil://` input).
//! * https only, no cookies, no authentication, fixed User-Agent `Unlisted`, 2 s timeout,
//!   response capped at 64 KiB, strict JSON.
//!
//! The pieces are separate so each is testable without a network: [`eligible`] (what may be
//! sent), [`Debouncer`] (when to send / drop stale work), [`parse`] (strict OpenSearch JSON)
//! and [`fetch`] (transport).

use std::{
    io::{self, Read},
    time::{Duration, Instant},
};

use veil_core::omnibox::{self, Resolved};

/// Quiet period after the last keystroke before a request is sent.
pub const DEBOUNCE: Duration = Duration::from_millis(120);
/// Whole-request budget.
pub const TIMEOUT: Duration = Duration::from_secs(2);
/// Largest response body accepted.
pub const MAX_BODY: usize = 64 * 1024;
/// Most suggestions kept per response.
pub const MAX_SUGGESTIONS: usize = 8;
/// Longest query sent, in characters.
pub const MAX_QUERY_CHARS: usize = 100;
/// Fixed User-Agent: identifies nothing about the user, install or version.
pub const USER_AGENT: &str = "Unlisted";

#[derive(Debug, thiserror::Error)]
pub enum SuggestError {
    #[error("suggest endpoint must be https")]
    NotHttps,
    #[error("suggestions are unavailable on this platform")]
    Unsupported,
    #[error("HTTP status {0}")]
    Status(u32),
    #[error("response larger than {MAX_BODY} bytes")]
    TooLarge,
    #[error("request timed out")]
    Timeout,
    #[error("malformed suggestion response")]
    Malformed,
    #[error("network: {0}")]
    Io(#[from] io::Error),
}

// ---- eligibility -------------------------------------------------------------------------------

/// Whether `input` may be sent to a suggest endpoint. False for anything that is, or may be,
/// an address rather than a search: URLs, host names, IP literals, file paths, internal
/// `veil://` input, `scheme:` prefixes (`javascript:`, `data:`, `about:`...), e-mail-like
/// words, and very long text.
pub fn eligible(input: &str) -> bool {
    let q = input.trim();
    if q.is_empty() || q.chars().count() > MAX_QUERY_CHARS || q.chars().any(char::is_control) {
        return false;
    }
    let lower = q.to_ascii_lowercase();
    if lower.starts_with("veil:") || lower.contains("://") {
        return false;
    }
    // Windows / UNC / unix / relative / home paths.
    let b = q.as_bytes();
    let drive = b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b.len() == 2 || matches!(b[2], b'\\' | b'/'));
    if drive || q.starts_with("\\\\") || q.starts_with('/') || q.starts_with("./") || q.starts_with(".\\") || q.starts_with("../") || q.starts_with("..\\") || q.starts_with('~') {
        return false;
    }
    if q.contains('\\') && !q.contains(char::is_whitespace) {
        return false;
    }
    // `word:rest` with no whitespace right after the colon is a scheme-like address.
    if let Some((scheme, rest)) = q.split_once(':')
        && !scheme.is_empty()
        && scheme.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-'))
        && rest.chars().next().is_some_and(|c| !c.is_whitespace())
    {
        return false;
    }
    // Single words with an `@` look like accounts / e-mail addresses.
    if q.contains('@') && !q.contains(char::is_whitespace) {
        return false;
    }
    // Anything the omnibox would navigate to (hosts, IPs, localhost...) is an address.
    let probe = omnibox::builtin_engines().remove(0);
    !matches!(omnibox::resolve(q, &probe), Some(Resolved::Navigate(_)) | None)
}

// ---- debounce / cancel -------------------------------------------------------------------------

/// Identifies one scheduled request; only the newest ticket is ever current.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ticket(u64);

/// Debounce + stale-request cancellation. Every keystroke calls [`Debouncer::input`]; the
/// request task sleeps [`DEBOUNCE`], then proceeds only if [`Debouncer::is_current`], and
/// applies its result only if its ticket is still current. [`Debouncer::cancel`] (field
/// closed, engine changed, private window...) invalidates everything in flight.
#[derive(Debug, Default)]
pub struct Debouncer {
    generation: u64,
    last_input: Option<Instant>,
}

impl Debouncer {
    /// Register an edit at `now`; supersedes every earlier ticket.
    pub fn input(&mut self, now: Instant) -> Ticket {
        self.generation += 1;
        self.last_input = Some(now);
        Ticket(self.generation)
    }

    /// Invalidate all outstanding tickets.
    pub fn cancel(&mut self) {
        self.generation += 1;
        self.last_input = None;
    }

    pub fn is_current(&self, t: Ticket) -> bool {
        t.0 == self.generation && self.last_input.is_some()
    }

    /// True when `t` is current and the debounce interval since the last edit has elapsed.
    pub fn due(&self, t: Ticket, now: Instant) -> bool {
        self.is_current(t) && self.last_input.is_some_and(|at| now.saturating_duration_since(at) >= DEBOUNCE)
    }
}

// ---- parsing -----------------------------------------------------------------------------------

/// Strict OpenSearch suggestion parser: the body must be a JSON array whose first element is
/// the query string and whose second is an array of strings (further elements, such as
/// Google's metadata, are ignored). Suggestions are trimmed; empty, over-long, control-char
/// and duplicate entries are dropped; at most `max` are returned.
pub fn parse(body: &[u8], max: usize) -> Result<Vec<String>, SuggestError> {
    if body.len() > MAX_BODY {
        return Err(SuggestError::TooLarge);
    }
    let v: serde_json::Value = serde_json::from_slice(body).map_err(|_| SuggestError::Malformed)?;
    let arr = v.as_array().ok_or(SuggestError::Malformed)?;
    if !arr.first().is_some_and(serde_json::Value::is_string) {
        return Err(SuggestError::Malformed);
    }
    let items = arr.get(1).and_then(serde_json::Value::as_array).ok_or(SuggestError::Malformed)?;
    let mut out: Vec<String> = Vec::new();
    for item in items {
        let s = item.as_str().ok_or(SuggestError::Malformed)?.trim();
        if s.is_empty() || s.chars().count() > 200 || s.chars().any(char::is_control) {
            continue;
        }
        if out.iter().any(|o| o.eq_ignore_ascii_case(s)) {
            continue;
        }
        out.push(s.to_owned());
        if out.len() >= max {
            break;
        }
    }
    Ok(out)
}

/// Reads at most [`MAX_BODY`] bytes; errors on more data or when `deadline` passes.
pub fn read_capped<R: Read>(r: &mut R, deadline: Instant) -> Result<Vec<u8>, SuggestError> {
    let mut body = Vec::new();
    let mut buf = [0u8; 4096];
    loop {
        if Instant::now() >= deadline {
            return Err(SuggestError::Timeout);
        }
        let n = r.read(&mut buf)?;
        if n == 0 {
            return Ok(body);
        }
        if body.len() + n > MAX_BODY {
            return Err(SuggestError::TooLarge);
        }
        body.extend_from_slice(&buf[..n]);
    }
}

// ---- transport ---------------------------------------------------------------------------------

/// Blocking GET of `url` (an engine suggest URL built by `SearchEngine::suggest_url`) and
/// parse. Run it on a background thread. https only; no cookies or auth; 2 s budget.
pub fn fetch(url: &str) -> Result<Vec<String>, SuggestError> {
    let parsed = url::Url::parse(url).map_err(|_| SuggestError::NotHttps)?;
    if parsed.scheme() != "https" || parsed.host_str().is_none() {
        return Err(SuggestError::NotHttps);
    }
    fetch_https(&parsed)
}

#[cfg(windows)]
fn fetch_https(url: &url::Url) -> Result<Vec<String>, SuggestError> {
    use veil_update::winhttp;
    let deadline = Instant::now() + TIMEOUT;
    let opts = winhttp::Options { user_agent: USER_AGENT, timeout_ms: TIMEOUT.as_millis() as i32 };
    let mut resp = winhttp::get_with(url, Some("application/json"), opts)?;
    if resp.status != 200 {
        return Err(SuggestError::Status(resp.status));
    }
    if resp.content_length.is_some_and(|n| n > MAX_BODY as u64) {
        return Err(SuggestError::TooLarge);
    }
    let body = read_capped(&mut resp, deadline)?;
    parse(&body, MAX_SUGGESTIONS)
}

#[cfg(not(windows))]
fn fetch_https(_: &url::Url) -> Result<Vec<String>, SuggestError> {
    Err(SuggestError::Unsupported)
}

#[cfg(test)]
mod tests;
