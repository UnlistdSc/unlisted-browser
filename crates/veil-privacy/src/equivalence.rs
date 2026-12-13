//! Equivalence test: the rules as VEIL stores them (bare `||host^` rules in a [`HostSet`],
//! the rest in adblock-rust) against one adblock-rust engine holding every rule, as before.
//!
//! The corpus is built from the lists themselves, deterministically: for every bare host rule
//! the host, its subdomains, near misses (`x<host>`, `<host>x`, the parent domain), other
//! schemes, a port, a trailing dot, upper case; for every other network rule (exceptions,
//! `$important`, `$badfilter`, `$domain=`, typed rules, path patterns) a URL made from its
//! pattern, from the pages it names and from its host; request types and first/third-party
//! pages rotate. Compared per request: the decision VEIL uses (`should_block`) and adblock-
//! rust's whole result (blocking rule, exception, important, redirect, rewritten URL), and
//! VEIL's own `check` at both Shields levels. Cosmetic filtering: `url_cosmetic_resources` for
//! every page named by a cosmetic rule, and `hidden_class_id_selectors` for every generic
//! class and id.

use super::*;
use std::collections::HashSet;

const TYPES: [&str; 11] =
    ["script", "image", "stylesheet", "sub_frame", "xhr", "font", "media", "ping", "websocket", "other", "document"];
const KINDS: [ResourceKind; 11] = [
    ResourceKind::Script,
    ResourceKind::Image,
    ResourceKind::Stylesheet,
    ResourceKind::Subdocument,
    ResourceKind::Xhr,
    ResourceKind::Font,
    ResourceKind::Media,
    ResourceKind::Ping,
    ResourceKind::WebSocket,
    ResourceKind::Other,
    ResourceKind::Document,
];
const THIRD: &str = "https://news.example/";

/// One engine with every rule: what VEIL did before the host rules were taken out.
fn reference(lists: &[(String, String)]) -> ContentBlocker {
    let mut set = FilterSet::new(false);
    for (_, text) in lists {
        let _ = set.add_filter_list(text.clone(), ParseOptions::default());
    }
    ContentBlocker::from_rules(Rules { engine: Engine::new_with_filter_set(set), hosts: HostSet::default(), stand_ins: 0 })
}

type Summary = (bool, bool, bool, bool, Option<String>, Option<String>);
fn summary(r: &BlockerResult) -> Summary {
    (r.should_block(), r.filter.is_some(), r.exception.is_some(), r.important, r.redirect.clone(), r.rewritten_url.clone())
}

#[derive(Default, Debug)]
pub(crate) struct Report {
    pub requests: usize,
    pub blocked: usize,
    pub compact_hits: usize,
    pub veil_checks: usize,
    pub pages: usize,
    pub class_queries: usize,
    /// Requests whose URL token list adblock-rust cut at 254 tokens, and how many of them block.
    pub truncated: usize,
    pub truncated_blocked: usize,
    pub mismatches: usize,
    pub examples: Vec<String>,
}

pub(crate) struct Checker {
    old: ContentBlocker,
    new: ContentBlocker,
    pub report: Report,
    seen_pages: HashSet<String>,
    exception_sets: Vec<Vec<String>>,
}

impl Checker {
    pub(crate) fn new(lists: &[(String, String)]) -> Self {
        Self {
            old: reference(lists),
            new: ContentBlocker::from_rules(build_rules(lists.to_vec())),
            report: Report::default(),
            seen_pages: HashSet::new(),
            exception_sets: Vec::new(),
        }
    }

    pub(crate) fn compact_hosts(&self) -> (usize, usize) {
        let r = self.new.rules();
        (r.hosts.len(), r.stand_ins)
    }

    fn mismatch(&mut self, what: String) {
        self.report.mismatches += 1;
        if self.report.examples.len() < 40 {
            self.report.examples.push(what);
        }
    }

    pub(crate) fn request(&mut self, url: &str, source: &str, ty: &str) {
        self.report.requests += 1;
        let (old, new) = (self.old.rules(), self.new.rules());
        if let Ok(req) = Request::new(url, source, ty, "GET") {
            let a = summary(&old.check(&req));
            let b = summary(&new.check(&req));
            self.report.blocked += usize::from(a.0);
            self.report.compact_hits += usize::from(new.hosts.matches(&req));
            let truncated = req.get_tokens().len() >= 256;
            self.report.truncated += usize::from(truncated);
            self.report.truncated_blocked += usize::from(truncated && a.0);
            if a != b {
                self.mismatch(format!("{url} from {source:?} as {ty} (token list cut: {truncated}): {a:?} vs {b:?}"));
            }
        }
        // VEIL's own decision, at both levels, for every fourth request.
        if self.report.requests.is_multiple_of(4)
            && let Some(i) = TYPES.iter().position(|t| *t == ty)
        {
            for level in [TrackerLevel::Standard, TrackerLevel::Aggressive] {
                let fp = (!source.is_empty()).then_some(source);
                let info = RequestInfo { url, first_party_url: fp, kind: KINDS[i], level };
                self.report.veil_checks += 1;
                let (a, b) = (self.old.check(&info), self.new.check(&info));
                if a != b {
                    self.mismatch(format!("VEIL check {url} from {source:?} as {ty} at {level:?}: {a:?} vs {b:?}"));
                }
            }
        }
    }

    pub(crate) fn page(&mut self, url: &str) {
        if !self.seen_pages.insert(url.to_owned()) {
            return;
        }
        self.report.pages += 1;
        let (old, new) = (self.old.rules(), self.new.rules());
        let a = old.engine.url_cosmetic_resources(url);
        let b = new.engine.url_cosmetic_resources(url);
        let same = a.hide_selectors == b.hide_selectors
            && a.exceptions == b.exceptions
            && a.procedural_actions == b.procedural_actions
            && a.injected_script == b.injected_script
            && a.generichide == b.generichide;
        if !same {
            self.mismatch(format!("cosmetic resources of {url}"));
        }
        if self.old.cosmetic(url) != self.new.cosmetic(url) {
            self.mismatch(format!("VEIL cosmetic of {url}"));
        }
        if !a.exceptions.is_empty() && self.exception_sets.len() < 6 {
            let mut e: Vec<String> = a.exceptions.into_iter().collect();
            e.sort();
            self.exception_sets.push(e);
        }
    }

    pub(crate) fn classes(&mut self, classes: &[String], ids: &[String]) {
        let (old, new) = (self.old.rules(), self.new.rules());
        let mut sets = vec![Vec::new()];
        sets.extend(self.exception_sets.iter().cloned());
        for ex in &sets {
            self.report.class_queries += 1;
            let exs: HashSet<String> = ex.iter().cloned().collect();
            let mut a = old.engine.hidden_class_id_selectors(classes, ids, &exs);
            let mut b = new.engine.hidden_class_id_selectors(classes, ids, &exs);
            a.sort();
            b.sort();
            if a != b {
                self.mismatch(format!("hidden selectors for {} classes, {} ids", classes.len(), ids.len()));
            }
            // The same through VEIL: a page using those classes and ids.
            let html = format!(
                "<div class=\"{}\">{}</div>",
                classes.join(" "),
                ids.iter().map(|i| format!("<p id=\"{i}\"></p>")).collect::<String>()
            );
            if self.old.hidden_selectors(&html, ex) != self.new.hidden_selectors(&html, ex) {
                self.mismatch(format!("VEIL hidden selectors for {} classes, {} ids", classes.len(), ids.len()));
            }
        }
    }
}

fn mat(s: &str) -> String {
    s.replace('*', "x1").replace('^', "/")
}

fn type_option(opts: &str) -> Option<&'static str> {
    opts.split(',').find_map(|o| match o.trim_start_matches('~') {
        "script" => Some("script"),
        "image" => Some("image"),
        "stylesheet" | "css" => Some("stylesheet"),
        "subdocument" | "frame" => Some("sub_frame"),
        "xmlhttprequest" | "xhr" => Some("xhr"),
        "font" => Some("font"),
        "media" => Some("media"),
        "ping" => Some("ping"),
        "websocket" => Some("websocket"),
        "other" => Some("other"),
        "document" | "doc" => Some("document"),
        "object" => Some("object"),
        _ => None,
    })
}

/// Index of the cosmetic separator (`##`, `#@#`, `#?#`, `#$#`, ...) the way adblock-rust
/// detects cosmetic rules: a `#` followed by another `#` within 4 bytes.
fn cosmetic_sep(t: &str) -> Option<usize> {
    if t.starts_with('|') || t.starts_with("@@|") {
        return None;
    }
    let i = t.find('#')?;
    let b = t.as_bytes();
    b[i + 1..(i + 5).min(b.len())].contains(&b'#').then_some(i)
}

/// Feeds the whole corpus for `lists` to `c`.
/// With `stride` > 1 only every `stride`-th rule line is used (pick a prime: the variants rotate
/// with the line number).
pub(crate) fn run_corpus(c: &mut Checker, lists: &[(String, String)], stride: usize) {
    let mut k = 0usize;
    let mut hosts_seen: HashSet<String> = HashSet::new();
    let mut generic_classes: Vec<String> = Vec::new();
    let mut generic_ids: Vec<String> = Vec::new();
    let mut seen_tokens: HashSet<String> = HashSet::new();
    for (_, text) in lists {
        for line in text.lines() {
            let t = line.trim();
            if t.is_empty() || t.starts_with('!') || t.starts_with('[') {
                continue;
            }
            k += 1;
            if !k.is_multiple_of(stride) {
                continue;
            }
            let ty = |v: usize| TYPES[(k + v) % TYPES.len()];
            if let Some(i) = cosmetic_sep(t) {
                let domains = &t[..i];
                let rest = &t[i + 1..];
                let sel = rest.trim_start_matches(['@', '?', '$', '%']).trim_start_matches('#');
                if domains.is_empty() {
                    let mut chars = sel.chars();
                    let first = chars.next();
                    let token: String = chars.take_while(|ch| ch.is_ascii_alphanumeric() || *ch == '-' || *ch == '_').collect();
                    if !token.is_empty() && seen_tokens.insert(format!("{first:?}{token}")) {
                        match first {
                            Some('.') => generic_classes.push(token),
                            Some('#') => generic_ids.push(token),
                            _ => {}
                        }
                    }
                } else {
                    for d in domains.split(',').take(4) {
                        let d = d.trim_start_matches('~');
                        c.page(&format!("https://{d}/"));
                        c.page(&format!("https://www.{d}/a"));
                    }
                }
                continue;
            }
            if let Some(h) = t.strip_prefix("||").and_then(|r| r.strip_suffix('^'))
                && !h.contains(['$', '/', '*', '^', '|'])
            {
                if !hosts_seen.insert(h.to_owned()) {
                    continue;
                }
                let src = |v: usize| match (k + v) % 4 {
                    0 => THIRD.to_owned(),
                    1 => String::new(),
                    2 => format!("https://{h}/"),
                    _ => format!("https://www.{h}/page"),
                };
                c.request(&format!("https://{h}/"), &src(0), ty(0));
                match k % 9 {
                    0 => c.request(&format!("https://sub{}.{h}/path/{k}.js?q=1&utm_source=x", k % 3), &src(1), ty(3)),
                    1 => c.request(&format!("https://x{h}/"), &src(1), ty(5)),
                    2 => c.request(&format!("https://{h}x/a.png"), &src(1), ty(7)),
                    3 => match h.split_once('.') {
                        Some((_, parent)) if parent.contains('.') => c.request(&format!("https://{parent}/"), &src(2), ty(1)),
                        _ => c.request(&format!("https://a.{h}.{h}/"), &src(2), ty(1)),
                    },
                    4 => c.request(&format!("http://{h}:8080/x"), &src(1), ty(2)),
                    5 => c.request(&format!("wss://{h}/socket"), &src(3), "websocket"),
                    6 => c.request(&format!("https://{h}./trailing"), &src(1), ty(4)),
                    7 => c.request(&format!("https://{}/", h.to_ascii_uppercase()), &src(1), ty(6)),
                    _ => c.request(&format!("https://user:pw@cdn.{h}/x.js"), &src(1), ty(8)),
                }
                if k.is_multiple_of(50) {
                    c.page(&format!("https://{h}/"));
                }
                // A URL whose token list is cut before the host: it is only blocked through
                // this rule if the one token left in front is the token adblock-rust filed
                // the rule under.
                if k.is_multiple_of(16) {
                    let filler = "a1-".repeat(260);
                    for tok in h.split(|ch: char| !ch.is_alphanumeric()).filter(|t| t.len() > 1).take(4) {
                        c.request(&format!("https://{tok}-{filler}@{h}/x"), THIRD, ty(1));
                    }
                    c.request(&format!("https://{filler}@{h}/x"), THIRD, ty(2));
                }
                continue;
            }
            // Any other network rule: exceptions, $important, $badfilter, typed, path patterns.
            let body = t.strip_prefix("@@").unwrap_or(t);
            let (pat, opts) = match body.rfind('$') {
                Some(i) if i > 0 => (&body[..i], &body[i + 1..]),
                Some(_) => ("", &body[1..]),
                None => (body, ""),
            };
            let mut sources: Vec<String> = opts
                .split(',')
                .find_map(|o| o.strip_prefix("domain=").or_else(|| o.strip_prefix("from=")))
                .map(|d| d.split('|').take(2).map(|d| format!("https://{}/", d.trim_start_matches('~'))).collect())
                .unwrap_or_default();
            sources.push(THIRD.to_owned());
            let t1 = type_option(opts).unwrap_or(ty(0));
            let p = pat.trim_end_matches('|');
            let (url, host) = if let Some(rest) = p.strip_prefix("||") {
                let host = rest.split(['/', '^', '*', ':', '?', '$']).next().unwrap_or("").to_owned();
                (Some(format!("https://{}", mat(rest))), Some(host))
            } else if let Some(rest) = p.strip_prefix('|') {
                (rest.starts_with("http").then(|| mat(rest)), None)
            } else if p.len() > 2 && p.starts_with('/') && p.ends_with('/') {
                (None, None)
            } else {
                (Some(format!("https://example.org/{}", mat(p.trim_start_matches('/')))), None)
            };
            if let Some(url) = &url {
                c.request(url, &sources[0], t1);
                c.request(url, url, ty(1));
                c.request(url, "", ty(2));
                if host.is_none() {
                    // The pattern inside longer words: where adblock-rust's token index decides.
                    c.request(&format!("https://cdn.example.org/z{}z", mat(p)), &sources[0], t1);
                }
            }
            if let Some(h) = host.filter(|h| !h.is_empty()) {
                c.request(&format!("https://{h}/"), &sources[0], t1);
                c.request(&format!("https://img.{h}/a.gif"), THIRD, "image");
                c.request(&format!("https://{h}/s.js"), &format!("https://{h}/"), "script");
            }
            for s in &sources[..sources.len() - 1] {
                c.page(s);
            }
        }
    }
    for (cl, id) in generic_classes.chunks(150).zip(generic_ids.chunks(150).chain(std::iter::repeat(&[][..]))) {
        c.classes(cl, id);
    }
    if generic_classes.is_empty() && !generic_ids.is_empty() {
        c.classes(&[], &generic_ids);
    }
}

fn fixture_lists() -> Vec<(String, String)> {
    vec![
        ("equivalence-list.txt".into(), include_str!("../fixtures/equivalence-list.txt").into()),
        ("equivalence-list-2.txt".into(), include_str!("../fixtures/equivalence-list-2.txt").into()),
    ]
}

#[test]
fn fixture_lists_decide_the_same() {
    let lists = fixture_lists();
    let mut c = Checker::new(&lists);
    run_corpus(&mut c, &lists, 1);
    // Hand-made requests around the edges of adblock-rust's host matching.
    let long_labels = "a1.".repeat(300);
    let extra: Vec<(String, &str, &str)> = vec![
        ("https://b.c.xb.c/".into(), THIRD, "script"),
        ("https://bb.cc.xbb.cc/".into(), THIRD, "script"),
        ("https://xbb.cc/".into(), THIRD, "script"),
        ("https://xb.c/".into(), THIRD, "script"),
        ("https://a.b.xa.b/".into(), THIRD, "image"),
        ("https://com.xcom/".into(), THIRD, "image"),
        ("https://xcom.com.com/".into(), THIRD, "image"),
        ("https://zz.zz.zz/".into(), "", "xhr"),
        ("https://tracker.test./x".into(), THIRD, "script"),
        ("https://tracker.test../x".into(), THIRD, "script"),
        ("https://TRACKER.test/".into(), THIRD, "script"),
        ("https://Tracker.Test/".into(), THIRD, "script"),
        ("https://user:pw@tracker.test/".into(), THIRD, "script"),
        ("https://tracker.test:8443/".into(), THIRD, "script"),
        ("ws://tracker.test/".into(), THIRD, "websocket"),
        ("ftp://tracker.test/".into(), THIRD, "other"),
        ("data:text/plain,tracker.test".into(), THIRD, "image"),
        ("https://[::1]/tracker.test".into(), THIRD, "image"),
        ("https://1.2.3.4/x".into(), THIRD, "image"),
        ("https://11.2.3.4/x".into(), THIRD, "image"),
        ("https://5.1.2.3.4/x".into(), THIRD, "image"),
        ("https://tracker.test/".into(), THIRD, "csp_report"),
        ("https://tracker.test/".into(), THIRD, "beacon"),
        ("https://tracker.test/".into(), THIRD, "object"),
        ("https://www.tracker.test.evil.example/".into(), THIRD, "script"),
        ("https://tracker.test.tracker.test/".into(), THIRD, "script"),
        ("https://test.tracker.test/".into(), THIRD, "script"),
        ("https://xn--80ak6aa92e.com/".into(), THIRD, "script"),
        ("https://пример.com/".into(), THIRD, "script"),
        ("https://é.test/".into(), THIRD, "script"),
        ("https://xn--9ca.test/".into(), THIRD, "script"),
        ("https://upper.test/".into(), THIRD, "script"),
        ("https://allowed.test/a.js".into(), THIRD, "script"),
        ("https://allowed.test/a.png".into(), THIRD, "image"),
        ("https://imp.test/a.js".into(), THIRD, "script"),
        ("https://sub.ex.test/a.js".into(), THIRD, "script"),
        ("https://ex.test/ok/a.js".into(), THIRD, "script"),
        ("https://doc.test/".into(), THIRD, "document"),
        ("https://third.test/x".into(), THIRD, "script"),
        ("https://third.test/x".into(), "https://third.test/", "script"),
        ("https://frame.test/".into(), THIRD, "sub_frame"),
        ("https://everywhere.test/".into(), "https://trusted.example/", "script"),
        ("https://redir.test/x.js".into(), THIRD, "script"),
        ("https://rp.test/?utm_source=a&b=1".into(), THIRD, "xhr"),
        ("https://csp.test/".into(), THIRD, "document"),
        ("https://bad.test/".into(), THIRD, "script"),
        ("https://bad2.test/".into(), THIRD, "script"),
        ("https://allbad.test/".into(), THIRD, "script"),
        ("https://bad3.test/".into(), THIRD, "script"),
        ("https://second.test/a.png".into(), THIRD, "image"),
        ("https://second.test/a.js".into(), THIRD, "script"),
        // 300 tokens before the host: adblock-rust's token list is cut.
        (format!("https://{long_labels}tracker.test/"), THIRD, "script"),
        (format!("https://test.{long_labels}tracker.test/"), THIRD, "script"),
        (format!("https://{}@tracker.test/", "u1-".repeat(300)), THIRD, "script"),
    ];
    for (u, s, t) in &extra {
        c.request(u, s, t);
    }
    let r = &c.report;
    eprintln!("fixture equivalence: {r:?}; compact hosts, stand-ins {:?}", c.compact_hosts());
    assert_eq!(r.mismatches, 0, "{:#?}", r.examples);
    // The corner cases above really are exercised.
    let new = c.new.rules();
    let req = |u: &str| Request::new(u, THIRD, "script", "GET").unwrap();
    assert!(new.hosts.matches(&req("https://bb.cc.xbb.cc/")), "first occurrence is whole labels");
    assert!(!new.hosts.matches(&req("https://xbb.cc/")));
    assert!(new.hosts.matches(&req("https://com.xcom/")));
    assert!(new.check(&req("https://tracker.test./x")).should_block());
    assert!(!new.check(&req("https://TRACKER.test/")).should_block(), "adblock-rust does not lower-case hosts");
    assert!(!new.check(&req("https://allowed.test/a.js")).should_block(), "exception wins");
    assert!(new.check(&req("https://imp.test/a.js")).should_block(), "$important beats the exception");
    assert!(!new.check(&req("https://bad.test/")).should_block(), "$badfilter");
    assert!(!new.check(&req("https://bad2.test/")).should_block(), "$badfilter in another case");
    assert!(!new.check(&req("https://allbad.test/")).should_block(), "$badfilter with $all");
    assert!(!new.check(&req("https://bad3.test/")).should_block(), "$badfilter from another list");
    assert!(!new.hosts.contains("bad.test") && !new.hosts.contains("bad3.test"), "badfiltered rules stay in the engine");
    assert!(new.hosts.contains("dup.test") && new.hosts.contains("spaces.test"));
    assert!(!new.hosts.contains("a.b"), "a host without tokens stays in the engine");
    assert!(!new.hosts.contains("upper.test") && !new.hosts.contains("trailing.test."));
    assert!(r.truncated >= 3);
}

fn bundled_lists() -> Vec<(String, String)> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/filters");
    let lists = load_lists(&dir);
    if lists.is_empty() {
        eprintln!("no bundled lists at {}: skipped", dir.display());
    }
    lists
}

/// The bundled lists (`assets/filters`), every 23rd rule: part of the normal test run.
#[test]
fn bundled_lists_sample_decides_the_same() {
    let lists = bundled_lists();
    if lists.is_empty() {
        return;
    }
    let mut c = Checker::new(&lists);
    run_corpus(&mut c, &lists, 23);
    let r = &c.report;
    eprintln!("bundled lists equivalence, 1 rule in 23: {r:?}");
    assert_eq!(r.mismatches, 0, "{:#?}", r.examples);
    assert!(r.requests > 15_000 && r.truncated > 300, "corpus too small: {r:?}");
}

/// The bundled lists, every rule (about 0.7 million requests; a few minutes in a debug build).
/// Run with `cargo test -p veil-privacy --release -- --ignored`.
#[test]
#[ignore = "slow: the whole corpus of the bundled lists"]
fn bundled_lists_decide_the_same() {
    let lists = bundled_lists();
    if lists.is_empty() {
        return;
    }
    let t = std::time::Instant::now();
    let mut c = Checker::new(&lists);
    let build = t.elapsed();
    run_corpus(&mut c, &lists, 1);
    let r = &c.report;
    eprintln!(
        "bundled lists equivalence ({} lists, (compact hosts, stand-ins) {:?}, built in {build:?}, compared in {:?}): {r:?}",
        lists.len(),
        c.compact_hosts(),
        t.elapsed() - build
    );
    assert_eq!(r.mismatches, 0, "{:#?}", r.examples);
    assert!(r.requests > 400_000 && r.pages > 10_000 && r.class_queries > 50 && r.truncated > 10_000, "corpus too small: {r:?}");
}
