//! Shields (D-033), browser-process side: the per-site configuration, the HTTPS upgrade and
//! its fallback, the script and cookie content settings, element hiding (cosmetic filtering)
//! and the fingerprinting configuration handed to renderers (see `farble.rs`).
//!
//! # Threads
//! [`Shields`] lives in `Shared` and is read on the IO thread (request filtering, HTTPS
//! upgrade). Everything else here runs on the CEF UI thread; its bookkeeping is in
//! thread-locals of this module, separate from `state::STATE`.
//!
//! # Content settings
//! Script and cookie blocking use Chromium's per-origin content settings. They are set for
//! the origin of every main-frame navigation just before it starts (so ports and subdomains
//! follow the site's Shields), on every storage context, and reset to the default when the
//! site no longer needs them. Only origins that were set are remembered.

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    hash::{BuildHasher, Hasher},
    net::IpAddr,
    sync::Arc,
};

use cef::*;
use parking_lot::{Mutex, RwLock};
use veil_engine::{CookiePolicy, FingerprintLevel, ShieldsConfig, SiteShields, TrackerLevel, ViewId, url_host};

use crate::engine::Shared;

/// Process message carrying the fingerprinting configuration to renderers.
pub(crate) const FP_MESSAGE: &str = "veil.fp";
/// Renderer switch carrying the same configuration at launch.
pub(crate) const FP_SWITCH: &str = "veil-fp";
/// Longest encoded fingerprinting configuration (it travels on a command line).
const MAX_FP_CONFIG: usize = 12 * 1024;

pub(crate) struct Shields {
    config: RwLock<Arc<ShieldsConfig>>,
    /// Hosts whose HTTPS failed this session: their `http://` pages load as they are.
    fallback: Mutex<HashSet<String>>,
    /// Fingerprinting seed of this session (never stored, never sent anywhere).
    seed: u64,
}

impl Shields {
    pub(crate) fn new() -> Self {
        let seed = std::collections::hash_map::RandomState::new().build_hasher().finish();
        Self { config: RwLock::new(Arc::new(ShieldsConfig::default())), fallback: Mutex::new(HashSet::new()), seed }
    }

    pub(crate) fn set(&self, cfg: ShieldsConfig) {
        *self.config.write() = Arc::new(cfg);
    }

    pub(crate) fn for_url(&self, url: &str) -> SiteShields {
        self.config.read().for_url(url)
    }

    /// The `https://` address to load instead of `url` (a main-frame `http://` address), or
    /// `None` when the page loads as it is.
    pub(crate) fn upgrade(&self, url: &str) -> Option<String> {
        let rest = url.strip_prefix("http://")?;
        let host = url_host(url)?;
        if exempt(&host) || !self.for_url(url).https_upgrade || self.fallback.lock().contains(&host) {
            return None;
        }
        Some(format!("https://{rest}"))
    }

    fn add_fallback(&self, host: String) {
        self.fallback.lock().insert(host);
    }

    /// The fingerprinting configuration as renderers read it: `seed|default|host=level,...`
    /// with levels 0 (off), 1 (standard), 2 (strict). Only entries that change the outcome of
    /// the longest-match lookup are kept.
    pub(crate) fn fp_encoded(&self) -> String {
        let cfg = self.config.read().clone();
        encode_fp(&cfg, self.seed)
    }
}

/// Hosts never upgraded: local names and addresses.
fn exempt(host: &str) -> bool {
    host == "localhost"
        || host.parse::<IpAddr>().is_ok()
        || !host.contains('.')
        || host.ends_with(".local")
        || host.ends_with(".internal")
}

fn fp_digit(l: FingerprintLevel) -> char {
    match l {
        FingerprintLevel::Off => '0',
        FingerprintLevel::Standard => '1',
        FingerprintLevel::Strict => '2',
    }
}

fn encode_fp(cfg: &ShieldsConfig, seed: u64) -> String {
    let mut out = format!("{seed:016x}|{}|", fp_digit(cfg.defaults.fingerprinting));
    let mut first = true;
    for (host, s) in &cfg.sites {
        // The level this host would get without its own entry.
        let parent = cfg
            .sites
            .iter()
            .filter(|(h, _)| h.len() < host.len() && host.strip_suffix(h.as_str()).is_some_and(|r| r.ends_with('.')))
            .max_by_key(|(h, _)| h.len())
            .map_or(cfg.defaults.fingerprinting, |(_, p)| p.fingerprinting);
        if s.fingerprinting == parent {
            continue;
        }
        let item = format!("{host}={}", fp_digit(s.fingerprinting));
        if out.len() + item.len() + 1 > MAX_FP_CONFIG {
            tracing::warn!("too many sites with their own fingerprinting setting; the rest use the default");
            break;
        }
        if !first {
            out.push(',');
        }
        first = false;
        out.push_str(&item);
    }
    out
}

// ---- HTTPS upgrade (IO thread + UI thread) -----------------------------------------------

/// Main-frame request handler: loads `http://` pages over `https://` when the site's Shields
/// say so (and HTTPS-only mode is off: Chromium then upgrades, with its own warning page).
pub(crate) fn upgrade_handler(shared: &Arc<Shared>, view: &Arc<crate::filter::ViewFilter>) -> Option<ResourceRequestHandler> {
    if shared.privacy.lock().https_only {
        return None;
    }
    Some(Upgrade::new(shared.clone(), view.clone()))
}

wrap_resource_request_handler! {
    struct Upgrade {
        shared: Arc<Shared>,
        view: Arc<crate::filter::ViewFilter>,
    }

    impl ResourceRequestHandler {
        // IO thread.
        fn on_before_resource_load(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            request: Option<&mut Request>,
            _callback: Option<&mut Callback>,
        ) -> ReturnValue {
            let Some(request) = request else { return ReturnValue::CONTINUE };
            let url = crate::filter::userfree(request.url());
            if let Some(https) = self.shared.shields.upgrade(&url) {
                tracing::debug!(target: "veil_cef::shields", "https upgrade");
                self.view.note_upgrade(&url);
                request.set_url(Some(&CefString::from(https.as_str())));
            }
            ReturnValue::CONTINUE
        }

        // IO thread. A redirect to `http://` is upgraded too, except the site's own
        // downgrade from `https://` (it has no working HTTPS: remember that).
        fn on_resource_redirect(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            request: Option<&mut Request>,
            _response: Option<&mut Response>,
            new_url: Option<&mut CefString>,
        ) {
            let (Some(request), Some(new_url)) = (request, new_url) else { return };
            let target = new_url.to_string();
            if !target.starts_with("http://") {
                return;
            }
            let from = crate::filter::userfree(request.url());
            let host = url_host(&target);
            if from.starts_with("https://") && url_host(&from) == host {
                if let Some(h) = host {
                    self.shared.shields.add_fallback(h);
                }
                return;
            }
            if let Some(https) = self.shared.shields.upgrade(&target) {
                self.view.note_upgrade(&target);
                *new_url = CefString::from(https.as_str());
            }
        }
    }
}

/// A main-frame load failed (UI thread). When it was an address Shields upgraded, the site
/// goes on the fallback list and the `http://` address loads instead. Returns whether the
/// error was handled that way.
pub(crate) fn on_main_load_error(shared: &Shared, view: &crate::filter::ViewFilter, frame: &Frame, failed_url: &str) -> bool {
    let Some(original) = view.take_upgrade() else { return false };
    let (Some(failed), Some(orig)) = (url_host(failed_url), url_host(&original)) else { return false };
    if !failed_url.starts_with("https://") || failed != orig {
        return false;
    }
    tracing::info!(target: "veil_cef::shields", "https upgrade failed; loading the http page");
    shared.shields.add_fallback(orig);
    frame.load_url(Some(&CefString::from(original.as_str())));
    true
}

// ---- Content settings (UI thread) -----------------------------------------------------------

thread_local! {
    /// Origin -> (script setting, cookie setting) set by Shields (raw values; absent = default).
    static ORIGINS: RefCell<HashMap<String, (i32, i32)>> = RefCell::new(HashMap::new());
    /// Frame id -> (class/id exceptions, generichide) between load start and load end.
    static COSMETIC: RefCell<HashMap<String, (Vec<String>, bool)>> = RefCell::new(HashMap::new());
}

/// `scheme://host[:port]/` of an http(s) URL.
fn origin_of(url: &str) -> Option<String> {
    let u = url::Url::parse(url).ok()?;
    if !matches!(u.scheme(), "http" | "https") {
        return None;
    }
    let host = u.host_str()?;
    Some(match u.port() {
        Some(p) => format!("{}://{host}:{p}/", u.scheme()),
        None => format!("{}://{host}/", u.scheme()),
    })
}

fn wanted(site: SiteShields) -> (ContentSettingValues, ContentSettingValues) {
    let js = if site.block_scripts { ContentSettingValues::BLOCK } else { ContentSettingValues::DEFAULT };
    let cookies = if site.cookies == CookiePolicy::BlockAll { ContentSettingValues::BLOCK } else { ContentSettingValues::DEFAULT };
    (js, cookies)
}

fn set_origin(contexts: &[RequestContext], origin: &str, js: ContentSettingValues, cookies: ContentSettingValues) {
    let url = CefString::from(origin);
    for ctx in contexts {
        ctx.set_content_setting(Some(&url), Some(&url), ContentSettingTypes::JAVASCRIPT, js);
        ctx.set_content_setting(Some(&url), Some(&url), ContentSettingTypes::COOKIES, cookies);
    }
}

/// Brings one origin's content settings in line with its Shields, on every context.
fn sync_origin(shared: &Shared, origin: &str, contexts: &[RequestContext]) {
    let (js, cookies) = wanted(shared.shields.for_url(origin));
    let now = (js.get_raw(), cookies.get_raw());
    let default = (ContentSettingValues::DEFAULT.get_raw(), ContentSettingValues::DEFAULT.get_raw());
    let before = ORIGINS.with_borrow(|m| m.get(origin).copied()).unwrap_or(default);
    if before == now {
        return;
    }
    set_origin(contexts, origin, js, cookies);
    tracing::debug!(target: "veil_cef::shields", js = now.0, cookies = now.1, "content settings for an origin");
    ORIGINS.with_borrow_mut(|m| {
        if now == default {
            m.remove(origin);
        } else {
            m.insert(origin.to_string(), now);
        }
    });
}

/// A main-frame navigation is about to start (UI thread).
pub(crate) fn before_main_navigation(shared: &Shared, url: &str) {
    if let Some(origin) = origin_of(url) {
        sync_origin(shared, &origin, &crate::state::all_contexts());
    }
}

/// New configuration (UI thread): content settings follow, renderers get the fingerprinting
/// configuration.
pub(crate) fn configure(shared: &Shared, cfg: veil_engine::ShieldsConfig) {
    shared.shields.set(cfg);
    let contexts = crate::state::all_contexts();
    let origins: Vec<String> = ORIGINS.with_borrow(|m| m.keys().cloned().collect());
    for origin in origins {
        sync_origin(shared, &origin, &contexts);
    }
    let fp = shared.shields.fp_encoded();
    for browser in crate::state::all_browsers() {
        let Some(frame) = browser.main_frame() else { continue };
        let Some(mut msg) = process_message_create(Some(&CefString::from(FP_MESSAGE))) else { continue };
        if let Some(args) = msg.argument_list() {
            args.set_string(0, Some(&CefString::from(fp.as_str())));
        }
        frame.send_process_message(ProcessId::RENDERER, Some(&mut msg));
    }
}

/// A storage context was created (UI thread): it gets the origins set so far.
pub(crate) fn new_context(ctx: &RequestContext) {
    let origins: Vec<(String, (i32, i32))> = ORIGINS.with_borrow(|m| m.iter().map(|(k, v)| (k.clone(), *v)).collect());
    let block = ContentSettingValues::BLOCK.get_raw();
    let value = |raw: i32| if raw == block { ContentSettingValues::BLOCK } else { ContentSettingValues::DEFAULT };
    for (origin, (js, cookies)) in origins {
        set_origin(std::slice::from_ref(ctx), &origin, value(js), value(cookies));
    }
}

// ---- Cosmetic filtering (UI thread) ---------------------------------------------------------

/// Escapes text as a JavaScript string literal.
fn js_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '<' => out.push_str("\\u003c"),
            '\u{2028}' => out.push_str("\\u2028"),
            '\u{2029}' => out.push_str("\\u2029"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// One `display:none` rule per selector (an invalid selector drops only its own rule).
/// Selectors that could close the rule are skipped.
pub(crate) fn hiding_css(selectors: &[String]) -> String {
    let mut css = String::new();
    for s in selectors {
        if s.is_empty() || s.contains(['{', '}']) || s.contains("/*") {
            continue;
        }
        css.push_str(s);
        css.push_str("{display:none!important}\n");
    }
    css
}

/// Adds a constructed style sheet to the frame's document (not subject to the page's CSP).
fn inject(frame: &Frame, selectors: &[String]) {
    let css = hiding_css(selectors);
    if css.is_empty() {
        return;
    }
    let js = format!(
        "(()=>{{try{{const s=new CSSStyleSheet();s.replaceSync({});document.adoptedStyleSheets=[...document.adoptedStyleSheets,s];}}catch(e){{}}}})();",
        js_string(&css)
    );
    frame.execute_java_script(Some(&CefString::from(js.as_str())), Some(&CefString::from("")), 0);
}

/// The page's tracker protection for a frame: the top-level page's Shields decide.
fn frame_level(shared: &Shared, browser: Option<&Browser>, frame: &Frame) -> TrackerLevel {
    let top = browser.and_then(|b| b.main_frame()).map(|f| crate::filter::userfree(f.url()));
    let url = top.filter(|u| u.starts_with("http")).unwrap_or_else(|| crate::filter::userfree(frame.url()));
    shared.shields.for_url(&url).trackers
}

/// A frame started loading: hide the elements its site's rules name.
pub(crate) fn on_load_start(shared: &Shared, browser: Option<&Browser>, frame: &Frame) {
    let Some(filter) = shared.request_filter.as_ref() else { return };
    let url = crate::filter::userfree(frame.url());
    if !url.starts_with("http") || frame_level(shared, browser, frame) == TrackerLevel::Off {
        return;
    }
    let Some(c) = filter.cosmetic(&url) else { return };
    inject(frame, &c.hide);
    let id = crate::filter::userfree(frame.identifier());
    COSMETIC.with_borrow_mut(|m| {
        if m.len() > 512 {
            m.clear();
        }
        m.insert(id, (c.exceptions, c.generichide));
    });
}

/// A frame finished loading: hide elements matched by generic class and id rules.
pub(crate) fn on_load_end(shared: &Arc<Shared>, id: ViewId, frame: &Frame) {
    let frame_id = crate::filter::userfree(frame.identifier());
    let Some((exceptions, generichide)) = COSMETIC.with_borrow_mut(|m| m.remove(&frame_id)) else { return };
    if generichide || shared.request_filter.is_none() {
        return;
    }
    let mut visitor = GenericHiding::new(shared.clone(), id, frame_id, exceptions);
    frame.source(Some(&mut visitor));
}

wrap_string_visitor! {
    struct GenericHiding {
        shared: Arc<Shared>,
        id: ViewId,
        frame_id: String,
        exceptions: Vec<String>,
    }

    impl CefStringVisitor {
        // UI thread, once, with the frame's current markup.
        fn visit(&self, string: Option<&CefString>) {
            let Some(filter) = self.shared.request_filter.as_ref() else { return };
            let html = string.map(|s| s.to_string()).unwrap_or_default();
            let selectors = filter.hidden_selectors(&html, &self.exceptions);
            if selectors.is_empty() {
                return;
            }
            let frame = crate::state::browser(self.id)
                .and_then(|b| b.frame_by_identifier(Some(&CefString::from(self.frame_id.as_str()))));
            if let Some(frame) = frame {
                tracing::debug!(target: "veil_cef::shields", count = selectors.len(), "generic hiding rules");
                inject(&frame, &selectors);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upgrade_rules() {
        let s = Shields::new();
        assert_eq!(s.upgrade("http://example.com/a?b").as_deref(), Some("https://example.com/a?b"));
        assert_eq!(s.upgrade("http://x.localhost:8080/").as_deref(), Some("https://x.localhost:8080/"));
        assert_eq!(s.upgrade("https://example.com/"), None);
        for local in ["http://localhost/", "http://127.0.0.1/", "http://[::1]/", "http://intranet/", "http://nas.local/"] {
            assert_eq!(s.upgrade(local), None, "{local}");
        }
        s.add_fallback("example.com".into());
        assert_eq!(s.upgrade("http://example.com/"), None);
        s.set(ShieldsConfig {
            defaults: SiteShields::default(),
            sites: vec![("plain.example".into(), SiteShields { https_upgrade: false, ..SiteShields::default() })],
        });
        assert_eq!(s.upgrade("http://www.plain.example/"), None);
        assert!(s.upgrade("http://other.example/").is_some());
    }

    #[test]
    fn fp_encoding_keeps_only_changes() {
        let strict = SiteShields { fingerprinting: FingerprintLevel::Strict, ..SiteShields::default() };
        let cfg = ShieldsConfig {
            defaults: SiteShields::default(),
            sites: vec![
                ("a.example".into(), SiteShields::DOWN),
                ("same.example".into(), SiteShields::default()),
                ("b.a.example".into(), SiteShields::default()),
                ("s.example".into(), strict),
            ],
        };
        assert_eq!(encode_fp(&cfg, 0xab), "00000000000000ab|1|a.example=0,b.a.example=1,s.example=2");
    }

    #[test]
    fn css_and_js_escaping() {
        let css = hiding_css(&[".ad".into(), "a{}body".into(), "#x /* y".into(), String::new(), "div[title=\"q\"]".into()]);
        assert_eq!(css, ".ad{display:none!important}\ndiv[title=\"q\"]{display:none!important}\n");
        assert_eq!(js_string("a\"b\\c\n</style>\u{2028}"), "\"a\\\"b\\\\c\\n\\u003c/style>\\u2028\"");
        assert_eq!(origin_of("https://Ex.com:8443/p?q").as_deref(), Some("https://ex.com:8443/"));
        assert_eq!(origin_of("http://ex.com/").as_deref(), Some("http://ex.com/"));
        assert_eq!(origin_of("file:///c:/x"), None);
    }
}
