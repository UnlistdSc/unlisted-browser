//! Omnibox input resolution: decides whether typed text is a navigation or a search.
//!
//! Security: only `http`, `https`, `about:blank`, `file://` and
//! `view-source:http(s)://` are ever navigated when typed with a scheme. Any
//! other scheme (`javascript:`, `data:`, `chrome:`, `devtools:`, ...) is treated
//! as plain search text, so a typed `javascript:` URL can never execute.
//!
//! Scheme-less input is HTTPS-first. It is host-like when it has no whitespace
//! and its host is `localhost`, an IPv4/IPv6 literal, or a dotted name whose
//! last label is alphabetic (>= 2 chars) or `xn--`. Because of that rule any
//! `word.word` (for example `rust.lang`, or a file name like `notes.txt`)
//! navigates instead of searching; this matches mainstream browsers. Local
//! hosts (`localhost`, IPs, `.local`, `.test`, `.internal`, `.home.arpa`) use
//! `http://`, everything else `https://`.

use std::net::{Ipv4Addr, Ipv6Addr};
use url::Url;

/// A built-in search engine. Engines are curated by VEIL, never user-supplied templates.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchEngine {
    pub id: String,
    pub name: String,
    /// Search page URL with one `{query}` placeholder.
    pub template: String,
    /// OpenSearch-JSON suggest endpoint (https, one `{query}` placeholder), when the engine has one.
    pub suggest: Option<String>,
}

impl SearchEngine {
    pub const DEFAULT_ID: &'static str = "duckduckgo";

    fn builtin(id: &str, name: &str, template: &str, suggest: &str) -> Self {
        Self { id: id.into(), name: name.into(), template: template.into(), suggest: Some(suggest.into()) }
    }

    pub fn search_url(&self, query: &str) -> String {
        self.template.replace("{query}", &encode_query(query))
    }

    /// The suggest request URL for `query`, if this engine has a suggest endpoint.
    pub fn suggest_url(&self, query: &str) -> Option<String> {
        self.suggest.as_ref().map(|t| t.replace("{query}", &encode_query(query)))
    }
}

fn encode_query(query: &str) -> String {
    url::form_urlencoded::byte_serialize(query.as_bytes()).collect()
}

/// The curated engine list (first entry is the default). Every suggest endpoint answers the
/// OpenSearch suggestion format `[query, [suggestion, ...]]` over https.
pub fn builtin_engines() -> Vec<SearchEngine> {
    vec![
        SearchEngine::builtin("duckduckgo", "DuckDuckGo", "https://duckduckgo.com/?q={query}", "https://duckduckgo.com/ac/?q={query}&type=list"),
        SearchEngine::builtin("google", "Google", "https://www.google.com/search?q={query}", "https://suggestqueries.google.com/complete/search?client=firefox&q={query}"),
        SearchEngine::builtin("bing", "Bing", "https://www.bing.com/search?q={query}", "https://api.bing.com/osjson.aspx?query={query}"),
        SearchEngine::builtin("brave", "Brave Search", "https://search.brave.com/search?q={query}", "https://search.brave.com/api/suggest?q={query}"),
        SearchEngine::builtin("startpage", "Startpage", "https://www.startpage.com/do/search?query={query}", "https://www.startpage.com/osuggestions?q={query}"),
        SearchEngine::builtin("ecosia", "Ecosia", "https://www.ecosia.org/search?q={query}", "https://ac.ecosia.org/autocomplete?q={query}&type=list"),
        SearchEngine::builtin("qwant", "Qwant", "https://www.qwant.com/?q={query}", "https://api.qwant.com/api/suggest/?q={query}&client=opensearch"),
        SearchEngine::builtin("kagi", "Kagi", "https://kagi.com/search?q={query}", "https://kagi.com/api/autosuggest?q={query}"),
    ]
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Resolved {
    /// Final URL to load.
    Navigate(String),
    /// Final search-engine URL to load.
    Search(String),
}

impl Resolved {
    pub fn url(&self) -> &str {
        match self {
            Resolved::Navigate(u) | Resolved::Search(u) => u,
        }
    }
}

pub fn resolve(input: &str, engine: &SearchEngine) -> Option<Resolved> {
    let input = collapse_breaks(input);
    let input = input.trim();
    if input.is_empty() {
        return None;
    }
    if let Some(u) = navigable(unwrap(input)) {
        return Some(Resolved::Navigate(u));
    }
    Some(Resolved::Search(engine.search_url(input)))
}

/// Shift+Enter: always a search, whatever the text looks like.
pub fn force_search(input: &str, engine: &SearchEngine) -> Option<Resolved> {
    let input = collapse_breaks(input);
    let input = input.trim();
    (!input.is_empty()).then(|| Resolved::Search(engine.search_url(input)))
}

/// The other reading of `input`, offered as the second suggestion row: a bare word that
/// searches also opens `word.com`; text that navigates can also be searched. `None` when there
/// is no sensible alternative (multi-word searches, full URLs with a scheme).
pub fn alternate(input: &str, engine: &SearchEngine) -> Option<Resolved> {
    let input = collapse_breaks(input);
    let input = input.trim();
    match resolve(input, engine)? {
        Resolved::Search(_) => {
            let word = unwrap(input);
            let bare = !word.is_empty() && word.chars().all(|c| c.is_alphanumeric() || c == '-');
            if !bare {
                return None;
            }
            host_like(&format!("{word}.com")).map(Resolved::Navigate)
        }
        Resolved::Navigate(_) => {
            let unwrapped = unwrap(input);
            let schemeful = unwrapped.contains("://") || starts_with_ci(unwrapped, "about:") || starts_with_ci(unwrapped, "view-source:");
            (!schemeful).then(|| Resolved::Search(engine.search_url(input)))
        }
    }
}

/// Text pasted into the address field: line breaks collapsed, surrounding whitespace trimmed,
/// and quotes or `<>` around an address removed. Quotes around a phrase that is not an address
/// stay (an exact-phrase search).
pub fn clean_paste(text: &str) -> String {
    let text = collapse_breaks(text);
    let text = text.trim();
    let inner = unwrap(text);
    if inner.len() != text.len() && (navigable(inner).is_some() || crate::routes::is_internal_url(inner)) {
        inner.to_owned()
    } else {
        text.to_owned()
    }
}

/// A navigation URL for `input` when it is an address (explicit allowed scheme or host-like).
fn navigable(input: &str) -> Option<String> {
    explicit_scheme(input).or_else(|| host_like(input))
}

/// Whitespace runs that contain a line break: removed when the rest of the text has no
/// whitespace (an address wrapped over lines), otherwise replaced by one space (prose).
fn collapse_breaks(text: &str) -> std::borrow::Cow<'_, str> {
    if !text.contains(['\n', '\r']) {
        return std::borrow::Cow::Borrowed(text);
    }
    let mut runs: Vec<(String, bool)> = Vec::new(); // (text, is whitespace run with a break)
    let mut cur = String::new();
    let mut in_ws = false;
    for c in text.chars() {
        if c.is_whitespace() != in_ws && !cur.is_empty() {
            let brk = in_ws && cur.contains(['\n', '\r']);
            runs.push((std::mem::take(&mut cur), brk));
        }
        in_ws = c.is_whitespace();
        cur.push(c);
    }
    if !cur.is_empty() {
        let brk = in_ws && cur.contains(['\n', '\r']);
        runs.push((cur, brk));
    }
    let inner_ws = {
        let n = runs.len();
        runs.iter().enumerate().any(|(i, (r, brk))| !brk && i > 0 && i + 1 < n && r.starts_with(char::is_whitespace))
    };
    let joiner = if inner_ws { " " } else { "" };
    let out: String = runs.iter().map(|(r, brk)| if *brk { joiner } else { r.as_str() }).collect();
    std::borrow::Cow::Owned(out)
}

/// `input` without one pair of quotes or angle brackets around it (repeated, e.g. `"<url>"`).
fn unwrap(input: &str) -> &str {
    const PAIRS: [(char, char); 8] =
        [('"', '"'), ('\'', '\''), ('`', '`'), ('<', '>'), ('\u{201C}', '\u{201D}'), ('\u{201D}', '\u{201D}'), ('\u{2018}', '\u{2019}'), ('\u{AB}', '\u{BB}')];
    let mut s = input.trim();
    loop {
        let mut chars = s.chars();
        let (Some(first), Some(last)) = (chars.next(), chars.next_back()) else { return s };
        match PAIRS.iter().find(|(o, c)| *o == first && *c == last) {
            Some(_) => s = s[first.len_utf8()..s.len() - last.len_utf8()].trim(),
            None => return s,
        }
    }
}

fn starts_with_ci(s: &str, prefix: &str) -> bool {
    s.len() >= prefix.len() && s.is_char_boundary(prefix.len()) && s[..prefix.len()].eq_ignore_ascii_case(prefix)
}

fn parse_web(s: &str) -> Option<Url> {
    let u = Url::parse(s).ok()?;
    (matches!(u.scheme(), "http" | "https") && u.host_str().is_some()).then_some(u)
}

fn explicit_scheme(input: &str) -> Option<String> {
    if starts_with_ci(input, "http://") || starts_with_ci(input, "https://") {
        return parse_web(input).map(String::from);
    }
    if input.eq_ignore_ascii_case("about:blank") {
        return Some("about:blank".into());
    }
    if starts_with_ci(input, "file://") {
        let u = Url::parse(input).ok()?;
        return (u.scheme() == "file").then(|| u.into());
    }
    if starts_with_ci(input, "view-source:") {
        let inner = &input["view-source:".len()..];
        if starts_with_ci(inner, "http://") || starts_with_ci(inner, "https://") {
            return parse_web(inner).map(|u| format!("view-source:{u}"));
        }
    }
    None
}

fn valid_port(p: &str) -> bool {
    !p.is_empty() && p.len() <= 5 && p.bytes().all(|b| b.is_ascii_digit()) && p.parse::<u32>().is_ok_and(|n| n <= 65535)
}

fn valid_label(l: &str) -> bool {
    !l.is_empty()
        && !l.starts_with('-')
        && !l.ends_with('-')
        && l.chars().all(|c| c.is_alphanumeric() || c == '-')
}

fn plausible_tld(l: &str) -> bool {
    let lower = l.to_ascii_lowercase();
    lower.starts_with("xn--") && l.len() > 4 || (l.chars().count() >= 2 && l.chars().all(|c| c.is_alphabetic()))
}

fn host_like(input: &str) -> Option<String> {
    if input.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return None;
    }
    let end = input.find(['/', '?', '#']).unwrap_or(input.len());
    let authority = &input[..end];
    if authority.contains('@') || authority.contains('\\') {
        return None;
    }
    let (host, port) = if let Some(stripped) = authority.strip_prefix('[') {
        let close = stripped.find(']')?;
        let (h, after) = stripped.split_at(close);
        h.parse::<Ipv6Addr>().ok()?;
        let after = &after[1..];
        let port = match after {
            "" => None,
            _ => Some(after.strip_prefix(':')?),
        };
        (authority[..close + 2].to_string(), port)
    } else {
        match authority.rsplit_once(':') {
            Some((h, p)) => (h.to_string(), Some(p)),
            None => (authority.to_string(), None),
        }
    };
    if port.is_some_and(|p| !valid_port(p)) {
        return None;
    }
    let local;
    if host.starts_with('[') {
        local = true;
    } else {
        let lower = host.to_lowercase();
        if lower == "localhost" || lower.ends_with(".localhost") || host.parse::<Ipv4Addr>().is_ok() {
            local = true;
        } else {
            let labels: Vec<&str> = host.split('.').collect();
            if labels.len() < 2 || !labels.iter().all(|l| valid_label(l)) || !plausible_tld(labels[labels.len() - 1]) {
                return None;
            }
            local = [".local", ".test", ".internal", ".home.arpa"].iter().any(|s| lower.ends_with(s));
        }
    }
    let scheme = if local { "http" } else { "https" };
    parse_web(&format!("{scheme}://{input}")).map(String::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ddg() -> SearchEngine {
        builtin_engines().remove(0)
    }

    #[derive(Debug)]
    enum Exp {
        Nav(&'static str),
        Search(&'static str),
        None,
    }
    use Exp::*;

    #[test]
    fn table() {
        let cases: Vec<(&str, Exp)> = vec![
            ("", None),
            ("   ", None),
            ("\t\n", None),
            ("example.com", Nav("https://example.com/")),
            ("  example.com  ", Nav("https://example.com/")),
            ("example.com/path?q=1", Nav("https://example.com/path?q=1")),
            ("example.com/path#frag", Nav("https://example.com/path#frag")),
            ("www.example.co.uk", Nav("https://www.example.co.uk/")),
            ("example.com:8443/x", Nav("https://example.com:8443/x")),
            ("localhost", Nav("http://localhost/")),
            ("localhost:3000", Nav("http://localhost:3000/")),
            ("localhost:3000/api?x=1", Nav("http://localhost:3000/api?x=1")),
            ("LOCALHOST:80", Nav("http://localhost/")),
            ("192.168.1.1", Nav("http://192.168.1.1/")),
            ("192.168.1.1:8080/admin", Nav("http://192.168.1.1:8080/admin")),
            ("[::1]:8080", Nav("http://[::1]:8080/")),
            ("[::1]", Nav("http://[::1]/")),
            ("[2001:db8::1]/x", Nav("http://[2001:db8::1]/x")),
            ("router.local", Nav("http://router.local/")),
            ("app.test:3000", Nav("http://app.test:3000/")),
            ("nas.internal", Nav("http://nas.internal/")),
            ("printer.home.arpa", Nav("http://printer.home.arpa/")),
            ("foo.localhost:5173", Nav("http://foo.localhost:5173/")),
            ("what is rust", Search("https://duckduckgo.com/?q=what+is+rust")),
            ("rust", Search("https://duckduckgo.com/?q=rust")),
            ("rust.lang", Nav("https://rust.lang/")),
            ("a.b c", Search("https://duckduckgo.com/?q=a.b+c")),
            ("a.b", Search("https://duckduckgo.com/?q=a.b")),
            ("1.2.3", Search("https://duckduckgo.com/?q=1.2.3")),
            ("999.1.1.1", Search("https://duckduckgo.com/?q=999.1.1.1")),
            ("example.com:99999", Search("https://duckduckgo.com/?q=example.com%3A99999")),
            ("example.com:abc", Search("https://duckduckgo.com/?q=example.com%3Aabc")),
            ("user@example.com", Search("https://duckduckgo.com/?q=user%40example.com")),
            ("-bad.com", Search("https://duckduckgo.com/?q=-bad.com")),
            ("example..com", Search("https://duckduckgo.com/?q=example..com")),
            ("example.com.", Search("https://duckduckgo.com/?q=example.com.")),
            ("C++ & Rust?", Search("https://duckduckgo.com/?q=C%2B%2B+%26+Rust%3F")),
            ("http://example.com", Nav("http://example.com/")),
            ("https://example.com/a b", Nav("https://example.com/a%20b")),
            ("HTTPS://Example.COM", Nav("https://example.com/")),
            ("Http://LOCALHOST:8080/X", Nav("http://localhost:8080/X")),
            ("https://", Search("https://duckduckgo.com/?q=https%3A%2F%2F")),
            ("about:blank", Nav("about:blank")),
            ("ABOUT:BLANK", Nav("about:blank")),
            ("about:config", Search("https://duckduckgo.com/?q=about%3Aconfig")),
            ("file:///C:/x.txt", Nav("file:///C:/x.txt")),
            ("file:C:/x.txt", Search("https://duckduckgo.com/?q=file%3AC%3A%2Fx.txt")),
            ("file", Search("https://duckduckgo.com/?q=file")),
            ("view-source:https://example.com/", Nav("view-source:https://example.com/")),
            ("view-source:example.com", Search("https://duckduckgo.com/?q=view-source%3Aexample.com")),
            ("view-source:javascript:alert(1)", Search("https://duckduckgo.com/?q=view-source%3Ajavascript%3Aalert%281%29")),
            ("javascript:alert(1)", Search("https://duckduckgo.com/?q=javascript%3Aalert%281%29")),
            ("JavaScript:alert(1)", Search("https://duckduckgo.com/?q=JavaScript%3Aalert%281%29")),
            ("data:text/html,x", Search("https://duckduckgo.com/?q=data%3Atext%2Fhtml%2Cx")),
            ("vbscript:msgbox", Search("https://duckduckgo.com/?q=vbscript%3Amsgbox")),
            ("chrome://settings", Search("https://duckduckgo.com/?q=chrome%3A%2F%2Fsettings")),
            ("devtools://devtools/bundled/x.html", Search("https://duckduckgo.com/?q=devtools%3A%2F%2Fdevtools%2Fbundled%2Fx.html")),
            ("münchen.de", Nav("https://xn--mnchen-3ya.de/")),
            ("münchen.de/straße", Nav("https://xn--mnchen-3ya.de/stra%C3%9Fe")),
            ("xn--mnchen-3ya.de", Nav("https://xn--mnchen-3ya.de/")),
            ("例え.jp", Nav("https://xn--r8jz45g.jp/")),
            ("café au lait", Search("https://duckduckgo.com/?q=caf%C3%A9+au+lait")),
        ];
        assert!(cases.len() >= 40);
        let e = ddg();
        for (input, exp) in cases {
            let got = resolve(input, &e);
            match (&exp, &got) {
                (None, Option::None) => {}
                (Nav(u), Some(Resolved::Navigate(g))) if u == g => {}
                (Search(u), Some(Resolved::Search(g))) if u == g => {}
                _ => panic!("input {input:?}: expected {exp:?}, got {got:?}"),
            }
        }
    }

    /// PRD redesign, phase 0: the paste matrix (resolution of the cleaned text).
    #[test]
    fn paste_matrix() {
        let e = ddg();
        let go = |s: &str| resolve(&clean_paste(s), &e);
        let nav = |u: &str| Some(Resolved::Navigate(u.into()));
        assert_eq!(go("https://github.com/rust-lang/rust"), nav("https://github.com/rust-lang/rust"));
        assert_eq!(go("  github.com/rust-lang/rust\n"), nav("https://github.com/rust-lang/rust"));
        assert_eq!(go("\"https://example.com\""), nav("https://example.com/"));
        assert_eq!(go("localhost:3000"), nav("http://localhost:3000/"));
        assert_eq!(go("192.168.1.1:8080/admin"), nav("http://192.168.1.1:8080/admin"));
        assert_eq!(go("file:///C:/Users/x/a.html"), nav("file:///C:/Users/x/a.html"));
        assert_eq!(clean_paste(" unlisted://settings\r\n"), "unlisted://settings");
        assert_eq!(go("come fare la pasta"), Some(Resolved::Search("https://duckduckgo.com/?q=come+fare+la+pasta".into())));
        assert_eq!(go("example"), Some(Resolved::Search("https://duckduckgo.com/?q=example".into())));
        assert_eq!(alternate("example", &e), nav("https://example.com/"));
    }

    #[test]
    fn paste_cleaning() {
        assert_eq!(clean_paste("<https://example.com/a>"), "https://example.com/a");
        assert_eq!(clean_paste("\u{201C}example.com\u{201D}"), "example.com");
        assert_eq!(clean_paste("'\"<example.com>\"'"), "example.com");
        assert_eq!(clean_paste("https://example.com/very/\nlong/path"), "https://example.com/very/long/path");
        assert_eq!(clean_paste("come fare\nla pasta"), "come fare la pasta");
        // Quotes around a phrase that is not an address are an exact-phrase search: kept.
        assert_eq!(clean_paste("\"rust borrow checker\""), "\"rust borrow checker\"");
        assert_eq!(clean_paste("  \t "), "");
        // Typed quotes resolve the same way as pasted ones.
        let e = ddg();
        assert_eq!(resolve("\"example.com\"", &e), Some(Resolved::Navigate("https://example.com/".into())));
        assert!(matches!(resolve("\"javascript:alert(1)\"", &e), Some(Resolved::Search(_))));
    }

    #[test]
    fn alternates_and_forced_search() {
        let e = ddg();
        assert_eq!(alternate("rust.lang", &e), Some(Resolved::Search("https://duckduckgo.com/?q=rust.lang".into())));
        assert_eq!(alternate("what is rust", &e), Option::None);
        assert_eq!(alternate("https://example.com", &e), Option::None);
        assert_eq!(alternate("a.b", &e), Option::None);
        assert_eq!(force_search("example.com", &e), Some(Resolved::Search("https://duckduckgo.com/?q=example.com".into())));
        assert_eq!(force_search("  ", &e), Option::None);
    }

    #[test]
    fn javascript_never_navigates() {
        let e = ddg();
        for i in ["javascript:alert(1)", " javascript:void(0)", "JAVASCRIPT:1", "data:text/html,<script>", "blob:https://x/y", "ftp://example.com", "chrome-extension://x"] {
            assert!(matches!(resolve(i, &e), Some(Resolved::Search(_))), "{i}");
        }
    }

    #[test]
    fn builtins_are_valid() {
        let b = builtin_engines();
        assert_eq!(b[0].id, SearchEngine::DEFAULT_ID);
        assert_eq!(b.len(), 8);
        let mut ids: Vec<_> = b.iter().map(|e| e.id.clone()).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), b.len(), "unique ids");
        for e in b {
            assert!(e.template.starts_with("https://") && e.template.matches("{query}").count() == 1, "{}", e.id);
            let s = e.suggest.as_deref().expect("suggest endpoint");
            assert!(s.starts_with("https://") && s.matches("{query}").count() == 1, "{}", e.id);
            let u = Url::parse(&e.suggest_url("a b&c").unwrap()).unwrap();
            assert_eq!(u.scheme(), "https");
            assert!(u.as_str().contains("a+b%26c"), "{}", e.id);
        }
    }

    #[test]
    fn other_engine_used() {
        let brave = builtin_engines().into_iter().find(|e| e.id == "brave").unwrap();
        assert_eq!(
            resolve("hello world", &brave),
            Some(Resolved::Search("https://search.brave.com/search?q=hello+world".into()))
        );
    }
}
