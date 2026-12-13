//! Content blocking (adblock-rust) and privacy policy. No UI, no CEF.
//!
//! # What is enforced and what is not
//!
//! * **Network request blocking**: ENFORCED by the engine backend when it is given
//!   a [`ContentBlocker`] as its `RequestFilter`. Applies to sub-resources and
//!   sub-frames only; top-level documents are never blocked. The page's Shields level
//!   (D-033) decides: Standard lets the page's own site through, Aggressive does not.
//! * **Element hiding** (`##` rules): [`RequestFilter::cosmetic`] and
//!   [`RequestFilter::hidden_selectors`] give the selectors; the backend applies them.
//!   Scriptlets and procedural filters are not run.
//! * **Filter lists**: loaded from disk only ([`load_lists`]). Nothing is ever
//!   downloaded by this crate. The bare `||host^` rules (most of the bundled lists) are kept
//!   in a compact host set beside the adblock-rust engine instead of in it (`hosts.rs`,
//!   `split.rs`); the decisions are the same as with one engine holding every rule, which the
//!   equivalence tests check on a corpus built from the bundled lists (`equivalence.rs`).
//! * **Privacy preferences** ([`privacy_config`]): the mapping is pure data; the
//!   engine backend applies it as Chromium prefs (third-party cookie blocking,
//!   WebRTC IP handling, HTTPS-only mode, DNS-over-HTTPS). Whether each pref is
//!   honoured by CEF is verified at runtime by the backend (see its logs).
//! * Fingerprinting protection, script and cookie blocking per site: the engine backend
//!   (Shields, D-033). Not implemented: referrer trimming.
//!
//! # Threading
//! [`ContentBlocker`] is `Send + Sync`; `check` takes only brief read locks to clone
//! an `Arc` and never holds a lock while matching. Building an engine from lists
//! ([`ContentBlocker::from_lists`], [`ContentBlocker::reload`]) can take hundreds
//! of milliseconds: run it off the UI thread.

#![forbid(unsafe_code)]

#[cfg(test)]
mod equivalence;
mod hosts;
mod split;

use adblock::Engine;
use adblock::blocker::BlockerResult;
use adblock::lists::{FilterSet, ParseOptions};
use adblock::request::Request;
use hosts::HostSet;
use std::collections::HashSet;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, RwLock};
use veil_engine::{
    Cosmetic, FilterDecision, PrivacyConfig, RequestFilter, RequestInfo, ResourceKind, TrackerLevel, WebRtcIpPolicy,
};

/// Maximum size of one filter list file.
pub const MAX_LIST_BYTES: u64 = 8 * 1024 * 1024;

pub struct ContentBlocker {
    rules: RwLock<Arc<Rules>>,
    enabled: AtomicBool,
    exceptions: RwLock<HashSet<String>>,
    blocked: AtomicU64,
}

/// The loaded filter rules: the bare `||host^` rules in a compact [`HostSet`], everything else
/// (and every cosmetic rule) in the adblock-rust engine. Decides exactly as one engine holding
/// all the rules (see `hosts.rs` and `split.rs`), in about 9 MB less with the bundled lists.
struct Rules {
    engine: Engine,
    hosts: HostSet,
    /// Never-matching rules left in the engine to keep its token choices (see `split.rs`).
    stand_ins: usize,
}

impl Rules {
    /// The engine's result for `req`, as if the engine held the host rules too.
    fn check(&self, req: &Request) -> BlockerResult {
        if self.hosts.matches(req) {
            // A blocking rule matched: the engine still applies `$important` rules (which
            // exceptions cannot override) and `@@` exceptions, exactly as for its own matches.
            self.engine.check_network_request_subset(req, true, false)
        } else {
            self.engine.check_network_request(req)
        }
    }
}

/// Builds the rules, taking the list texts by value: the parser keeps its own copy of each
/// text until the engine is built, so owned texts avoid a second copy of every list (about
/// 11 MB more at peak with the bundled lists).
fn build_rules(lists: Vec<(String, String)>) -> Rules {
    let split = split::split(lists);
    let mut set = FilterSet::new(false);
    for (name, text) in split.lists {
        let bytes = text.len();
        // Malformed lines are skipped by the parser; the record is only informational.
        let _ = set.add_filter_list(text, ParseOptions::default());
        tracing::debug!(list = %name, bytes, "filter list parsed");
    }
    let (hosts, stand_ins) = (split.hosts, split.stand_ins);
    tracing::debug!(hosts = hosts.len(), bytes = hosts.heap_bytes(), stand_ins, "host rules stored compactly");
    Rules { engine: Engine::new_with_filter_set(set), hosts, stand_ins }
}

fn owned(lists: &[(&str, &str)]) -> Vec<(String, String)> {
    lists.iter().map(|(n, t)| (n.to_string(), t.to_string())).collect()
}

fn lock_read<T>(l: &RwLock<T>) -> std::sync::RwLockReadGuard<'_, T> {
    l.read().unwrap_or_else(|e| e.into_inner())
}
fn lock_write<T>(l: &RwLock<T>) -> std::sync::RwLockWriteGuard<'_, T> {
    l.write().unwrap_or_else(|e| e.into_inner())
}

fn host_of(url: &str) -> Option<String> {
    url::Url::parse(url).ok()?.host_str().map(|h| h.to_ascii_lowercase())
}

fn adblock_type(kind: ResourceKind) -> &'static str {
    match kind {
        ResourceKind::Document => "document",
        ResourceKind::Subdocument => "sub_frame",
        ResourceKind::Stylesheet => "stylesheet",
        ResourceKind::Script => "script",
        ResourceKind::Image => "image",
        ResourceKind::Font => "font",
        ResourceKind::Media => "media",
        // adblock-rust (like uBlock Origin) treats fetch() as $xhr.
        ResourceKind::Xhr | ResourceKind::Fetch => "xhr",
        ResourceKind::Ping => "ping",
        ResourceKind::WebSocket => "websocket",
        ResourceKind::Other => "other",
    }
}

impl ContentBlocker {
    /// Builds a blocker from `(list name, list text)` pairs. Slow: call off the UI thread.
    pub fn from_lists(lists: &[(&str, &str)]) -> Self {
        Self::from_rules(build_rules(owned(lists)))
    }

    fn from_rules(rules: Rules) -> Self {
        Self {
            rules: RwLock::new(Arc::new(rules)),
            enabled: AtomicBool::new(true),
            exceptions: RwLock::new(HashSet::new()),
            blocked: AtomicU64::new(0),
        }
    }

    /// Blocker with no rules (blocks nothing).
    pub fn empty() -> Self {
        Self::from_lists(&[])
    }

    /// Replaces the rules. Builds the new engine without holding any lock, then
    /// swaps it in; in-flight `check`s finish on the old engine. Slow: call off the UI thread.
    pub fn reload(&self, lists: &[(&str, &str)]) {
        self.reload_owned(owned(lists));
    }

    /// [`reload`](Self::reload) taking the `(list name, list text)` pairs by value, so the texts
    /// are not copied again while parsing (lower peak memory). Slow: call off the UI thread.
    pub fn reload_owned(&self, lists: Vec<(String, String)>) {
        let rules = Arc::new(build_rules(lists));
        *lock_write(&self.rules) = rules;
    }

    fn rules(&self) -> Arc<Rules> {
        lock_read(&self.rules).clone()
    }

    pub fn set_enabled(&self, enabled: bool) {
        self.enabled.store(enabled, Ordering::Relaxed);
    }
    pub fn is_enabled(&self) -> bool {
        self.enabled.load(Ordering::Relaxed)
    }

    /// Disables blocking on pages whose host is `host` or a subdomain of it.
    /// (No public-suffix list: `news.example` covers `www.news.example`, but a
    /// `www.news.example` exception does not cover `news.example`.)
    pub fn add_exception(&self, host: &str) {
        lock_write(&self.exceptions).insert(host.trim().trim_end_matches('.').to_ascii_lowercase());
    }
    pub fn remove_exception(&self, host: &str) {
        lock_write(&self.exceptions).remove(&host.trim().trim_end_matches('.').to_ascii_lowercase());
    }
    pub fn is_exception(&self, host: &str) -> bool {
        let host = host.trim().trim_end_matches('.').to_ascii_lowercase();
        let ex = lock_read(&self.exceptions);
        if ex.is_empty() {
            return false;
        }
        let mut h = host.as_str();
        loop {
            if ex.contains(h) {
                return true;
            }
            match h.split_once('.') {
                Some((_, rest)) => h = rest,
                None => return false,
            }
        }
    }

    /// Bare `||host^` rules held outside the engine, the bytes they take, and the never-matching
    /// stand-in rules left in the engine for them (diagnostics only).
    pub fn compact_host_rules(&self) -> (usize, usize, usize) {
        let rules = self.rules();
        (rules.hosts.len(), rules.hosts.heap_bytes(), rules.stand_ins)
    }

    /// Total requests blocked since creation (diagnostics only).
    pub fn blocked_total(&self) -> u64 {
        self.blocked.load(Ordering::Relaxed)
    }
}

impl RequestFilter for ContentBlocker {
    fn check(&self, request: &RequestInfo<'_>) -> FilterDecision {
        if !self.is_enabled() || request.kind == ResourceKind::Document {
            return FilterDecision::Allow;
        }
        let excepted = request.first_party_url.and_then(host_of).is_some_and(|h| self.is_exception(&h));
        if excepted {
            return FilterDecision::Allow;
        }
        let Ok(req) = Request::new(request.url, request.first_party_url.unwrap_or(""), adblock_type(request.kind), "GET")
        else {
            return FilterDecision::Allow;
        };
        // Standard: the page's own site may load what it wants (fewer broken sites). An unknown
        // first party is treated as third party.
        let own_site = request.first_party_url.is_some() && !req.is_third_party;
        if request.level != TrackerLevel::Aggressive && own_site {
            return FilterDecision::Allow;
        }
        if self.rules().check(&req).should_block() {
            self.blocked.fetch_add(1, Ordering::Relaxed);
            FilterDecision::Block
        } else {
            FilterDecision::Allow
        }
    }

    fn cosmetic(&self, url: &str) -> Option<Cosmetic> {
        if !self.is_enabled() {
            return None;
        }
        if host_of(url).is_some_and(|h| self.is_exception(&h)) {
            return None;
        }
        let r = self.rules().engine.url_cosmetic_resources(url);
        let mut hide: Vec<String> = r.hide_selectors.into_iter().collect();
        hide.sort();
        let mut exceptions: Vec<String> = r.exceptions.into_iter().collect();
        exceptions.sort();
        Some(Cosmetic { hide, exceptions, generichide: r.generichide })
    }

    fn hidden_selectors(&self, html: &str, exceptions: &[String]) -> Vec<String> {
        if !self.is_enabled() {
            return Vec::new();
        }
        let (classes, ids) = class_id_tokens(html);
        let ex: HashSet<String> = exceptions.iter().cloned().collect();
        let mut out = self.rules().engine.hidden_class_id_selectors(&classes, &ids, &ex);
        out.sort();
        out.dedup();
        out
    }
}

/// Most class and id names [`class_id_tokens`] returns (each).
pub const MAX_TOKENS: usize = 4000;

/// The class names and ids used in an HTML document (deduplicated, in order of appearance,
/// at most [`MAX_TOKENS`] each), for [`RequestFilter::hidden_selectors`]. A plain scan of
/// `class=` and `id=` attributes inside tags: no DOM is built.
pub fn class_id_tokens(html: &str) -> (Vec<String>, Vec<String>) {
    let mut classes = Vec::new();
    let mut ids = Vec::new();
    let mut seen_c = HashSet::new();
    let mut seen_i = HashSet::new();
    let b = html.as_bytes();
    let mut i = 0;
    let mut in_tag = false;
    while i < b.len() {
        let c = b[i];
        if !in_tag {
            if c == b'<' && b.get(i + 1).is_some_and(|n| n.is_ascii_alphabetic()) {
                in_tag = true;
            }
            i += 1;
            continue;
        }
        match c {
            b'>' => {
                in_tag = false;
                i += 1;
            }
            b'"' | b'\'' => {
                // A quoted value of an attribute this scan does not want.
                i = html[i + 1..].find(c as char).map_or(b.len(), |p| i + 1 + p + 1);
            }
            _ if c.is_ascii_alphabetic() && (i == 0 || matches!(b[i - 1], b' ' | b'\t' | b'\n' | b'\r' | b'/' | b'"' | b'\'')) => {
                let start = i;
                while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'-' || b[i] == b'_' || b[i] == b':') {
                    i += 1;
                }
                let name = &html[start..i];
                let is_class = name.eq_ignore_ascii_case("class");
                let is_id = name.eq_ignore_ascii_case("id");
                let mut j = i;
                while j < b.len() && b[j].is_ascii_whitespace() {
                    j += 1;
                }
                if j >= b.len() || b[j] != b'=' {
                    continue;
                }
                j += 1;
                while j < b.len() && b[j].is_ascii_whitespace() {
                    j += 1;
                }
                let (value, end) = match b.get(j) {
                    Some(&q @ (b'"' | b'\'')) => match html[j + 1..].find(q as char) {
                        Some(p) => (&html[j + 1..j + 1 + p], j + 1 + p + 1),
                        None => (&html[j + 1..], b.len()),
                    },
                    Some(_) => {
                        let mut k = j;
                        while k < b.len() && !b[k].is_ascii_whitespace() && b[k] != b'>' {
                            k += 1;
                        }
                        (&html[j..k], k)
                    }
                    None => ("", b.len()),
                };
                i = end;
                if is_class {
                    for t in value.split_ascii_whitespace() {
                        if classes.len() < MAX_TOKENS && seen_c.insert(t) {
                            classes.push(t.to_string());
                        }
                    }
                } else if is_id {
                    let t = value.trim();
                    if !t.is_empty() && ids.len() < MAX_TOKENS && seen_i.insert(t) {
                        ids.push(t.to_string());
                    }
                }
            }
            _ => i += 1,
        }
    }
    (classes, ids)
}

/// Reads every `*.txt` file (<= [`MAX_LIST_BYTES`], valid UTF-8) in `dir`, sorted by
/// name. Missing directory yields no lists. Never touches the network.
pub fn load_lists(dir: &Path) -> Vec<(String, String)> {
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut out = Vec::new();
    for entry in rd.flatten() {
        let path = entry.path();
        let is_txt = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("txt"));
        if !is_txt || !path.is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        match entry.metadata() {
            Ok(m) if m.len() <= MAX_LIST_BYTES => {}
            Ok(m) => {
                tracing::warn!(list = %name, bytes = m.len(), "filter list too large; skipped");
                continue;
            }
            Err(e) => {
                tracing::warn!(list = %name, "filter list unreadable: {e}");
                continue;
            }
        }
        match std::fs::read_to_string(&path) {
            Ok(text) => out.push((name, text)),
            Err(e) => tracing::warn!(list = %name, "filter list unreadable: {e}"),
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PrivacyMode {
    #[default]
    Standard,
    Strict,
    /// Use the caller-supplied configuration unchanged.
    Custom,
}

/// Maps a mode to the engine configuration.
///
/// * Standard: block third-party cookies, WebRTC public-interface-only, HTTPS-only off.
/// * Strict: Standard + HTTPS-only. WebRTC stays public-interface-only on purpose:
///   `DisableNonProxiedUdp` breaks voice/video calls.
/// * Custom: `custom` as given.
///
/// DNS-over-HTTPS is never enabled by a mode; Standard/Strict take it from
/// `custom.dns_over_https` (default Off) because the DoH server is the user's choice.
pub fn privacy_config(mode: PrivacyMode, custom: &PrivacyConfig) -> PrivacyConfig {
    let base = PrivacyConfig {
        https_only: false,
        block_third_party_cookies: true,
        webrtc_ip_policy: WebRtcIpPolicy::DefaultPublicInterfaceOnly,
        dns_over_https: custom.dns_over_https.clone(),
    };
    match mode {
        PrivacyMode::Standard => base,
        PrivacyMode::Strict => PrivacyConfig { https_only: true, ..base },
        PrivacyMode::Custom => custom.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use veil_engine::DnsOverHttps;

    const LIST: &str = include_str!("../fixtures/test-list.txt");

    fn blocker() -> ContentBlocker {
        ContentBlocker::from_lists(&[("test", LIST)])
    }
    fn chk(b: &ContentBlocker, url: &str, fp: Option<&str>, kind: ResourceKind) -> FilterDecision {
        b.check(&RequestInfo { url, first_party_url: fp, kind, level: TrackerLevel::Aggressive })
    }
    fn std_chk(b: &ContentBlocker, url: &str, fp: Option<&str>, kind: ResourceKind) -> FilterDecision {
        b.check(&RequestInfo { url, first_party_url: fp, kind, level: TrackerLevel::Standard })
    }

    #[test]
    fn standard_allows_the_sites_own_requests() {
        let b = blocker();
        // Third party: blocked at both levels.
        assert_eq!(std_chk(&b, "https://tracker.test/t.js", NEWS, ResourceKind::Script), Block);
        // Own site (and its subdomains): only Aggressive blocks.
        let own = Some("https://www.tracker.test/");
        assert_eq!(std_chk(&b, "https://tracker.test/t.js", own, ResourceKind::Script), Allow);
        assert_eq!(chk(&b, "https://tracker.test/t.js", own, ResourceKind::Script), Block);
        // Unknown first party counts as third party.
        assert_eq!(std_chk(&b, "https://tracker.test/t.js", None, ResourceKind::Script), Block);
    }

    #[test]
    fn cosmetic_rules() {
        let list = "news.example##.promo-box\n##.ad-banner\n###sponsor\nother.example##.x\nnews.example#@#.ad-banner\n";
        let b = ContentBlocker::from_lists(&[("c", list)]);
        let c = b.cosmetic("https://news.example/a").unwrap();
        assert_eq!(c.hide, vec![".promo-box".to_string()]);
        assert!(!c.generichide);
        let page = r#"<div class="ad-banner plain"><p id="sponsor">x</p></div>"#;
        let generic = b.hidden_selectors(page, &c.exceptions);
        assert_eq!(generic, vec!["#sponsor".to_string()], "the site's #@# exception removes .ad-banner");
        let elsewhere = b.cosmetic("https://elsewhere.example/").unwrap();
        assert!(elsewhere.hide.is_empty());
        let generic = b.hidden_selectors("<b class=ad-banner>", &elsewhere.exceptions);
        assert_eq!(generic, vec![".ad-banner".to_string()]);
        b.add_exception("news.example");
        assert!(b.cosmetic("https://news.example/").is_none());
        b.set_enabled(false);
        assert!(b.cosmetic("https://elsewhere.example/").is_none());
        assert!(b.hidden_selectors("<b class=ad-banner>", &[]).is_empty());
    }

    #[test]
    fn class_and_id_scan() {
        let html = r#"<!doctype html><html><body class="home  dark"><div id='top' class=ad-banner data-x="class=&quot;no&quot;">
            <p title="id=fake">x</p><span ID = "s1" CLASS="dark z"></span>text class="notinatag" <img src=a.png id=img1></body></html>"#;
        let (c, i) = class_id_tokens(html);
        assert_eq!(c, ["home", "dark", "ad-banner", "z"]);
        assert_eq!(i, ["top", "s1", "img1"]);
        let (c, i) = class_id_tokens("<div class=\"unterminated");
        assert_eq!(c, ["unterminated"]);
        assert!(i.is_empty());
        assert_eq!(class_id_tokens("").0.len(), 0);
    }
    use FilterDecision::{Allow, Block};
    const NEWS: Option<&str> = Some("https://news.example/");

    #[test]
    fn blocks_third_party_tracker_script() {
        let b = blocker();
        assert_eq!(chk(&b, "https://tracker.test/t.js", NEWS, ResourceKind::Script), Block);
        assert_eq!(chk(&b, "https://tracker.test/t.js", Some("https://tracker.test/"), ResourceKind::Script), Block);
        assert_eq!(chk(&b, "https://ads.test/x.js", NEWS, ResourceKind::Script), Block);
        assert_eq!(b.blocked_total(), 3);
    }

    #[test]
    fn third_party_option_allows_first_party() {
        let b = blocker();
        assert_eq!(chk(&b, "https://ads.test/x.js", Some("https://ads.test/"), ResourceKind::Script), Allow);
        assert_eq!(chk(&b, "https://ads.test/x.js", Some("https://www.ads.test/"), ResourceKind::Script), Allow);
    }

    #[test]
    fn exception_rule_wins() {
        let b = blocker();
        assert_eq!(chk(&b, "https://ads.test/allowed/x.js", NEWS, ResourceKind::Script), Allow);
        assert_eq!(chk(&b, "https://ads.test/other/x.js", NEWS, ResourceKind::Script), Block);
    }

    #[test]
    fn type_options_respected() {
        let b = blocker();
        assert_eq!(chk(&b, "https://news.example/banner/a.png", NEWS, ResourceKind::Image), Block);
        assert_eq!(chk(&b, "https://news.example/banner/a.js", NEWS, ResourceKind::Script), Allow);
        assert_eq!(chk(&b, "https://cdn-widget.test/w.js", NEWS, ResourceKind::Script), Block);
        assert_eq!(chk(&b, "https://cdn-widget.test/w.png", NEWS, ResourceKind::Image), Allow);
    }

    #[test]
    fn unlisted_and_unknown_first_party() {
        let b = blocker();
        assert_eq!(chk(&b, "https://cdn.example/lib.js", NEWS, ResourceKind::Script), Allow);
        assert_eq!(chk(&b, "https://tracker.test/t.js", None, ResourceKind::Script), Block);
        assert_eq!(chk(&b, "not a url", NEWS, ResourceKind::Script), Allow);
        assert_eq!(chk(&b, "data:text/plain,x", NEWS, ResourceKind::Image), Allow);
    }

    #[test]
    fn per_site_exception_disables_blocking() {
        let b = blocker();
        b.add_exception("News.Example");
        assert!(b.is_exception("news.example"));
        assert!(b.is_exception("www.news.example"));
        assert!(!b.is_exception("notnews.example"));
        assert!(!b.is_exception("example"));
        assert_eq!(chk(&b, "https://tracker.test/t.js", NEWS, ResourceKind::Script), Allow);
        assert_eq!(chk(&b, "https://tracker.test/t.js", Some("https://www.news.example/a"), ResourceKind::Script), Allow);
        assert_eq!(chk(&b, "https://tracker.test/t.js", Some("https://other.example/"), ResourceKind::Script), Block);
        b.remove_exception("news.example");
        assert_eq!(chk(&b, "https://tracker.test/t.js", NEWS, ResourceKind::Script), Block);
    }

    #[test]
    fn document_never_blocked() {
        let b = blocker();
        assert_eq!(chk(&b, "https://tracker.test/", None, ResourceKind::Document), Allow);
        assert_eq!(chk(&b, "https://tracker.test/", NEWS, ResourceKind::Document), Allow);
        // sub-frames are filtered
        assert_eq!(chk(&b, "https://tracker.test/f.html", NEWS, ResourceKind::Subdocument), Block);
    }

    #[test]
    fn disabled_allows_everything() {
        let b = blocker();
        b.set_enabled(false);
        assert_eq!(chk(&b, "https://tracker.test/t.js", NEWS, ResourceKind::Script), Allow);
        b.set_enabled(true);
        assert_eq!(chk(&b, "https://tracker.test/t.js", NEWS, ResourceKind::Script), Block);
    }

    #[test]
    fn malformed_lines_do_not_panic() {
        // Degenerate rules (bare `@@`, `*`) may legitimately match everything; they only
        // must not panic.
        let degenerate = ContentBlocker::from_lists(&[("d", "@@\n*\n||\n")]);
        let _ = chk(&degenerate, "https://a.test/", NEWS, ResourceKind::Script);
        let junk = "||\n$$$\n##\n/[/\n||a.test^$unknownoption\n\u{0}\u{1}\n!\n#@#\n||x.test^$domain=\n||tracker.test^\n";
        let b = ContentBlocker::from_lists(&[("junk", junk)]);
        assert_eq!(chk(&b, "https://tracker.test/t.js", NEWS, ResourceKind::Script), Block);
        let _ = chk(&b, "https://a.test/", NEWS, ResourceKind::Script);
        let empty = ContentBlocker::empty();
        assert_eq!(chk(&empty, "https://tracker.test/t.js", NEWS, ResourceKind::Script), Allow);
    }

    #[test]
    fn reload_swaps_rules() {
        let b = ContentBlocker::empty();
        assert_eq!(chk(&b, "https://tracker.test/t.js", NEWS, ResourceKind::Script), Allow);
        b.reload(&[("t", LIST)]);
        assert_eq!(chk(&b, "https://tracker.test/t.js", NEWS, ResourceKind::Script), Block);
    }

    #[test]
    fn concurrent_checks_and_reload() {
        let b = Arc::new(blocker());
        let mut handles = Vec::new();
        for i in 0..8 {
            let b = b.clone();
            handles.push(std::thread::spawn(move || {
                for _ in 0..200 {
                    assert_eq!(chk(&b, "https://tracker.test/t.js", NEWS, ResourceKind::Script), Block, "thread {i}");
                    assert_eq!(chk(&b, "https://cdn.example/x.js", NEWS, ResourceKind::Script), Allow);
                }
            }));
        }
        for _ in 0..3 {
            b.reload(&[("t", LIST)]);
            std::thread::sleep(Duration::from_millis(1));
        }
        for h in handles {
            h.join().unwrap();
        }
    }

    #[test]
    fn load_lists_reads_txt_only() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("b.txt"), "||b.test^").unwrap();
        std::fs::write(d.path().join("a.TXT"), "||a.test^").unwrap();
        std::fs::write(d.path().join("c.dat"), "x").unwrap();
        std::fs::write(d.path().join("bad.txt"), [0xff, 0xfe, 0xfd]).unwrap();
        let big = vec![b'a'; (MAX_LIST_BYTES + 1) as usize];
        std::fs::write(d.path().join("big.txt"), big).unwrap();
        let l = load_lists(d.path());
        let names: Vec<_> = l.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, ["a.TXT", "b.txt"]);
        assert!(load_lists(&d.path().join("missing")).is_empty());
    }

    #[test]
    fn mode_mapping() {
        let custom = PrivacyConfig::default();
        let s = privacy_config(PrivacyMode::Standard, &custom);
        assert!(s.block_third_party_cookies && !s.https_only);
        assert_eq!(s.webrtc_ip_policy, WebRtcIpPolicy::DefaultPublicInterfaceOnly);
        assert_eq!(s.dns_over_https, DnsOverHttps::Off);
        let st = privacy_config(PrivacyMode::Strict, &custom);
        assert!(st.https_only && st.block_third_party_cookies);
        assert_eq!(st.webrtc_ip_policy, WebRtcIpPolicy::DefaultPublicInterfaceOnly);
        let c = PrivacyConfig { https_only: true, block_third_party_cookies: false, ..PrivacyConfig::default() };
        assert_eq!(privacy_config(PrivacyMode::Custom, &c), c);
        let doh = PrivacyConfig {
            dns_over_https: DnsOverHttps::Automatic { template: "https://d.example/dns-query".into() },
            ..PrivacyConfig::default()
        };
        assert_eq!(privacy_config(PrivacyMode::Strict, &doh).dns_over_https, doh.dns_over_https);
    }

    #[test]
    fn content_blocker_is_send_sync() {
        fn assert_ss<T: Send + Sync + 'static>() {}
        assert_ss::<ContentBlocker>();
    }
}
