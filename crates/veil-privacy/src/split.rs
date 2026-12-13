//! Splits the filter lists into the bare `||host^` rules (for a [`HostSet`]) and everything else
//! (for the adblock-rust engine) so that the pair decides exactly as one engine with every rule.
//!
//! One subtlety makes this more than a filter on lines. adblock-rust files each blocking rule
//! under one of its tokens: the one least used by the rules filed before it (`TokenSelector`,
//! adblock-rust 0.13.6 `src/filters/token_selector.rs`). A rule is then only tried for requests
//! whose URL has that token. For most rules any of their tokens works, but not for all: a
//! pattern like `banner/ad1/` also matches `xbanner/ad1/`, where `banner` is not a URL token.
//! Taking 290 000 host rules out of the engine would change those counts, hence the token
//! some remaining rules are filed under, hence whether they block such URLs.
//!
//! So [`split`] replays the original token selection over every rule of the engine's blocking
//! list in list order ([`Selector`], [`filter_tokens`], [`in_filters_list`] mirror adblock-rust
//! 0.13.6), and:
//!
//! * records, per host kept outside the engine, which of its tokens adblock-rust filed it under
//!   (used by `hosts::found` when a URL's token list is cut);
//! * where a removed host rule's token is also a token of a remaining blocking rule, puts in
//!   its place a rule that is filed under the same token but never matches (all request types
//!   excluded), so that every remaining rule sees the same counts and gets the same token.
//!
//! This relies on adblock-rust's internals: the workspace pins adblock to `=0.13.6`, and the
//! equivalence tests (`equivalence.rs`) compare against a single engine on a large corpus,
//! including URLs whose token list is cut, which only block if the token is the one replayed.

use crate::hosts::{HostSet, MAX_HOST, MAX_TOKENS};
use adblock::filters::network::{FilterPart, NetworkFilter, NetworkFilterMask, NetworkFilterMaskHelper};
use adblock::lists::{ParseOptions, ParsedLine, parse_filter};
use adblock::utils::fast_hash;
use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasherDefault, Hasher};

/// adblock-rust's request and filter token buffers hold 256 hashes.
const TOKEN_CAPACITY: usize = 256;

/// Options for the stand-in rule: every request type excluded, so it matches nothing.
const NO_TYPES: &str = "~image,~media,~object,~other,~ping,~script,~stylesheet,~subdocument,~websocket,~xmlhttprequest,~font";

/// Hasher for keys that are already hashes (token hashes) and short strings: one multiply per
/// word instead of SipHash (nothing here is attacker-chosen beyond the local filter lists).
#[derive(Default)]
struct Quick(u64);

impl Hasher for Quick {
    fn write(&mut self, bytes: &[u8]) {
        for chunk in bytes.chunks(8) {
            let mut w = [0u8; 8];
            w[..chunk.len()].copy_from_slice(chunk);
            self.write_u64(u64::from_le_bytes(w));
        }
    }
    fn write_u32(&mut self, i: u32) {
        self.write_u64(u64::from(i));
    }
    fn write_u64(&mut self, i: u64) {
        self.0 = (self.0.rotate_left(5) ^ i).wrapping_mul(0x51_7c_c1_b7_27_22_0a_95);
    }
    fn finish(&self) -> u64 {
        self.0
    }
}

type QuickBuild = BuildHasherDefault<Quick>;

/// The result of [`split`].
pub(crate) struct Split {
    /// `(list name, rules for the engine)`, in the original order.
    pub lists: Vec<(String, String)>,
    pub hosts: HostSet,
    /// Stand-in rules added to the engine.
    pub stand_ins: usize,
}

/// Mirror of adblock-rust 0.13.6's `TokenSelector`.
struct Selector {
    usage: HashMap<u32, usize, QuickBuild>,
}

impl Selector {
    fn new() -> Self {
        const WORST: [&str; 4] = ["https", "http", "www", "com"];
        const BAD: [&str; 36] = [
            "uk", "net", "org", "io", "de", "fr", "es", "it", "nl", "se", "ru", "pl", "co", "js", "css", "img", "jpg",
            "html", "png", "cdn", "static", "images", "api", "wp", "ad", "ads", "content", "doubleclick", "analytics",
            "assets", "id", "min", "amazon", "google", "googlesyndication", "googleapis",
        ];
        let mut usage = HashMap::default();
        for t in WORST {
            usage.insert(short(fast_hash(t)), usize::MAX / 2);
        }
        for t in BAD {
            usage.insert(short(fast_hash(t)), usize::MAX / 4);
        }
        Self { usage }
    }

    fn select(&self, tokens: &[u64]) -> u64 {
        let (mut best, mut best_used) = (0, usize::MAX);
        for &t in tokens {
            if t == 0 {
                continue;
            }
            match self.usage.get(&short(t)) {
                Some(&n) if n < best_used => (best, best_used) = (t, n),
                Some(_) => {}
                None => return t,
            }
        }
        best
    }

    fn record(&mut self, t: u64) {
        *self.usage.entry(short(t)).or_insert(0) += 1;
    }
}

fn short(t: u64) -> u32 {
    t as u32
}

/// adblock-rust's tokenizer (`fast_tokenizer_no_regex`): spans of the tokens of `s` appended to
/// `out`, which, like adblock-rust's buffer, never grows past [`TOKEN_CAPACITY`] - 1.
fn tokenize(s: &str, skip_first: bool, skip_last: bool, out: &mut Vec<(usize, usize)>) {
    let mut inside = false;
    let mut start = 0;
    let mut preceding: Option<char> = None;
    for (i, c) in s.char_indices() {
        if TOKEN_CAPACITY - out.len() <= 1 {
            return;
        }
        if c.is_alphanumeric() {
            if !inside {
                inside = true;
                start = i;
            }
        } else if inside {
            inside = false;
            if (start != 0 || !skip_first) && i - start > 1 && c != '*' && preceding != Some('*') {
                out.push((start, i));
            }
            preceding = Some(c);
        } else {
            preceding = Some(c);
        }
    }
    if !skip_last && inside && s.len() - start > 1 && preceding != Some('*') {
        out.push((start, s.len()));
    }
}

/// The tokens adblock-rust chooses from when filing `f` in a pattern bucket (its
/// `NetworkFilter::get_tokens` returning `FilterTokens::Other`); `None` for rules filed by
/// `$domain=`/`$to=` or under no token, which do not touch the token counts that matter.
fn filter_tokens(f: &NetworkFilter) -> Option<Vec<u64>> {
    if f.opt_not_domains.is_none() && f.opt_domains.as_ref().is_some_and(|d| d.len() == 1) {
        return None;
    }
    let mut hashes = Vec::new();
    let mut spans = Vec::new();
    if let FilterPart::Simple(p) = &f.filter
        && !f.is_complete_regex()
    {
        tokenize(p, f.is_right_anchor(), !f.is_right_anchor(), &mut spans);
        hashes.extend(spans.iter().map(|&(a, b)| fast_hash(&p[a..b])));
    }
    if let Some(h) = f.hostname.as_deref() {
        let h = if f.mask.contains(NetworkFilterMask::IS_HOSTNAME_REGEX) { h.rfind('.').map(|i| &h[..i]) } else { Some(h) };
        if let Some(h) = h {
            let from = spans.len();
            tokenize(h, false, false, &mut spans);
            hashes.extend(spans[from..].iter().map(|&(a, b)| fast_hash(&h[a..b])));
        }
    }
    if hashes.is_empty() {
        return None;
    }
    if f.for_http() && !f.for_https() {
        hashes.push(fast_hash("http"));
    } else if f.for_https() && !f.for_http() {
        hashes.push(fast_hash("https"));
    }
    Some(hashes)
}

/// Whether adblock-rust adds `f` (parsed from `line`) to its main blocking list, the one whose
/// token counts are replayed (`NetworkRulesBuilder::add_filter`).
fn in_filters_list(f: &NetworkFilter, line: &str) -> bool {
    if f.is_badfilter() || f.is_csp() || f.is_removeparam() || f.is_generic_hide() || f.is_exception() || f.is_important() {
        return false;
    }
    if f.is_redirect() {
        return f.also_block_redirect();
    }
    // `$tag=` rules go to their own list; the tag is not public, so read the options as
    // adblock-rust does (after the last `$`, comma-separated, optional `~`).
    let tagged = line.rfind('$').is_some_and(|i| {
        line[i + 1..].split(',').any(|o| o.trim_start_matches('~').split('=').next() == Some("tag"))
    });
    !tagged
}

/// adblock-rust's `detect_filter_type` for a trimmed, non-empty line: may it be a network rule?
fn may_be_network(t: &str) -> bool {
    if t.len() == 1 || t.starts_with('!') || (t.starts_with('#') && t[1..].starts_with(char::is_whitespace)) || t.starts_with("[Adblock") {
        return false;
    }
    if t.starts_with('|') || t.starts_with("@@|") {
        return true;
    }
    if let Some(i) = t.find('#')
        && t.as_bytes()[i + 1..(i + 5).min(t.len())].contains(&b'#')
    {
        return false;
    }
    !t.contains("$$")
}

/// The host of `t` (a trimmed line) if it has the form `||host^` with a host the set can hold:
/// lower-case ASCII letters, digits, `.`, `-`, `_`, no leading or trailing dot.
fn plain_syntax(t: &str) -> Option<&str> {
    let host = t.strip_prefix("||")?.strip_suffix('^')?;
    let ok = !host.is_empty()
        && host.len() <= MAX_HOST
        && host.bytes().all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'.' | b'-' | b'_'))
        && !host.starts_with('.')
        && !host.ends_with('.');
    ok.then_some(host)
}

/// Whether adblock-rust's parse of the `||host^` line `t` (`f`) is the plain host rule for
/// `host`, not cancelled by a `$badfilter`.
fn parsed_plain(f: &NetworkFilter, host: &str, plain: &NetworkFilter, bad: &HashSet<u64>) -> bool {
    f.mask == plain.mask
        && f.features_mask == plain.features_mask
        && matches!(f.filter, FilterPart::Empty)
        && f.opt_domains.is_none()
        && f.opt_not_domains.is_none()
        && f.opt_to_domains.is_none()
        && f.opt_not_to_domains.is_none()
        && f.modifier_option.is_none()
        && f.hostname.as_deref() == Some(host)
        && !bad.contains(&f.get_id())
}

/// Whether a [`plain_syntax`] host certainly parses as itself without running the parser:
/// adblock-rust's parse of `||host^` is then fixed (no options, hostname anchor, right anchor,
/// all request types), and its IDNA step leaves lower-case ASCII labels unchanged unless one is
/// punycode (`xn--`, which it validates). Checked against the parser for every bundled rule by
/// `fast_path_agrees_with_the_parser`.
fn needs_no_parse(host: &str) -> bool {
    !host.contains("xn--") && !host.contains("..")
}

/// A host rule taken out of a list: its line, its chosen token (span in the host, short hash),
/// and whether it leaves a stand-in.
struct Taken {
    line: u32,
    token: (u8, u8),
    short: u32,
    stand_in: bool,
}

/// Splits `lists` (see the module documentation). Every line goes either to the engine
/// unchanged, or to the host set (possibly leaving a stand-in rule).
pub(crate) fn split(lists: Vec<(String, String)>) -> Split {
    let Ok(ParsedLine::Network(plain)) = parse_filter("||example.com^", false, ParseOptions::default()) else {
        unreachable!("adblock-rust parses a plain host rule")
    };
    // `$badfilter` in any list cancels the rule in every list (same id: same host name among
    // other things, so a host no `$badfilter` names cannot be cancelled).
    let mut bad = HashSet::new();
    let mut bad_hosts: HashSet<String, QuickBuild> = HashSet::default();
    for (_, text) in &lists {
        for line in text.lines() {
            // adblock-rust matches option names case-sensitively.
            if line.contains("badfilter")
                && let Ok(ParsedLine::Network(f)) = parse_filter(line, false, ParseOptions::default())
                && f.is_badfilter()
            {
                bad.insert(f.get_id());
                bad_hosts.extend(f.hostname.as_deref().map(str::to_owned));
            }
        }
    }
    // Replay adblock-rust's token choices over its main blocking list, in order.
    let mut selector = Selector::new();
    // Taken hosts, reversed and back to back, with (offset, length, token mask).
    let mut buf: Vec<u8> = Vec::new();
    let mut entries: Vec<(u32, u8, u8)> = Vec::new();
    let mut taken: Vec<Vec<Taken>> = Vec::with_capacity(lists.len());
    let mut relevant: HashSet<u32, QuickBuild> = HashSet::default();
    let mut spans = Vec::new();
    for (_, text) in &lists {
        let mut list_taken = Vec::new();
        for (ln, line) in text.lines().enumerate() {
            let t = line.trim();
            // `@@` rules are exceptions: never in the blocking list.
            if t.is_empty() || t.starts_with("@@") || !may_be_network(t) {
                continue;
            }
            let fast = plain_syntax(t).filter(|h| needs_no_parse(h) && !bad_hosts.contains(*h));
            let (tokens, host) = match fast {
                Some(host) => {
                    spans.clear();
                    tokenize(host, false, false, &mut spans);
                    (spans.iter().map(|&(a, b)| fast_hash(&host[a..b])).collect::<Vec<_>>(), Some(host))
                }
                None => {
                    let Ok(ParsedLine::Network(f)) = parse_filter(t, false, ParseOptions::default()) else { continue };
                    if !in_filters_list(&f, t) {
                        continue;
                    }
                    let Some(tokens) = filter_tokens(&f) else { continue };
                    let host = plain_syntax(t).filter(|h| parsed_plain(&f, h, &plain, &bad));
                    (tokens, host)
                }
            };
            // Rules filed under no token (hosts of one-letter labels) touch no count that
            // matters; they stay in the engine.
            if tokens.is_empty() {
                continue;
            }
            let pick = selector.select(&tokens);
            selector.record(pick);
            match host.filter(|_| tokens.len() <= MAX_TOKENS) {
                Some(host) => {
                    let index = tokens.iter().position(|&x| x == pick).unwrap_or(0);
                    spans.clear();
                    tokenize(host, false, false, &mut spans);
                    let (a, b) = spans[index];
                    list_taken.push(Taken { line: ln as u32, token: (a as u8, (b - a) as u8), short: short(pick), stand_in: false });
                    entries.push((buf.len() as u32, host.len() as u8, 1 << index));
                    buf.extend(host.bytes().rev());
                }
                None => relevant.extend(tokens.iter().map(|&x| short(x))),
            }
        }
        taken.push(list_taken);
    }
    let mut stand_ins = 0;
    for t in taken.iter_mut().flatten() {
        t.stand_in = relevant.contains(&t.short);
        stand_ins += usize::from(t.stand_in);
    }
    let hosts = HostSet::build(&buf, entries);
    drop(buf);
    let lists = lists
        .into_iter()
        .zip(taken)
        .map(|((name, text), taken)| {
            let mut rest = String::with_capacity(text.len() / 4);
            let mut next = taken.iter().peekable();
            for (ln, line) in text.lines().enumerate() {
                match next.peek() {
                    Some(t) if t.line as usize == ln => {
                        if t.stand_in {
                            let host = &line.trim()[2..];
                            let (a, n) = (t.token.0 as usize, t.token.1 as usize);
                            rest.push_str("||");
                            rest.push_str(&host[a..a + n]);
                            rest.push_str("^$");
                            rest.push_str(NO_TYPES);
                            rest.push('\n');
                        }
                        next.next();
                    }
                    _ => {
                        rest.push_str(line);
                        rest.push('\n');
                    }
                }
            }
            (name, rest)
        })
        .collect();
    Split { lists, hosts, stand_ins }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokenizer_matches_adblock_rust() {
        for s in ["ads.example.com", "a.b", "x-y_z.test", "foo*bar.baz", "*foo.bar*", "/banner/ad1/", "é.täst.com", ""] {
            let mut spans = Vec::new();
            tokenize(s, false, false, &mut spans);
            let ours: Vec<u64> = spans.iter().map(|&(a, b)| fast_hash(&s[a..b])).collect();
            assert_eq!(ours, adblock::utils::tokenize(s), "{s}");
        }
    }

    /// The parser-free path gives what adblock-rust's parser gives, for every bundled rule and
    /// the fixtures.
    #[test]
    fn fast_path_agrees_with_the_parser() {
        let Ok(ParsedLine::Network(plain)) = parse_filter("||example.com^", false, ParseOptions::default()) else { panic!() };
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/filters");
        let mut texts: Vec<String> = crate::load_lists(&dir).into_iter().map(|(_, t)| t).collect();
        texts.push(include_str!("../fixtures/equivalence-list.txt").into());
        texts.push("||a--b.test^\n||-x-.test^\n||_.test^\n||1.2.3.4^\n||a^\n||0x7f.1^\n||a-.b_^\n".into());
        let mut checked = 0;
        for text in &texts {
            for t in text.lines().map(str::trim) {
                let Some(host) = plain_syntax(t).filter(|h| needs_no_parse(h)) else { continue };
                let Ok(ParsedLine::Network(f)) = parse_filter(t, false, ParseOptions::default()) else { panic!("{t}") };
                assert!(parsed_plain(&f, host, &plain, &HashSet::new()) && in_filters_list(&f, t), "{t}");
                let mut spans = Vec::new();
                tokenize(host, false, false, &mut spans);
                let ours: Vec<u64> = spans.iter().map(|&(a, b)| fast_hash(&host[a..b])).collect();
                assert_eq!(filter_tokens(&f).unwrap_or_default(), ours, "{t}");
                checked += 1;
            }
        }
        assert!(checked > 20, "{checked}");
    }

    #[test]
    fn only_plain_host_rules_are_taken() {
        let text = "||a.test^\n||B.test^\n||c.test^$third-party\n@@||d.test^\n||e.test\n||f.test/^\n||g.*.test^\n||h.test.^\n||ok-_.test^\n||a.b^\n||bad.test^\n||bad.test^$badfilter\n";
        let s = split(vec![("l".into(), text.into())]);
        assert!(s.hosts.contains("a.test") && s.hosts.contains("ok-_.test"));
        assert!(!s.hosts.contains("a.b"), "no tokens: stays in the engine");
        assert!(!s.hosts.contains("bad.test"), "badfiltered: stays in the engine");
        assert_eq!(s.hosts.len(), 2);
        // `a.test` is filed under `test`, a token of rules that stay: it leaves a stand-in.
        assert_eq!(s.stand_ins, 1);
        assert_eq!(s.lists[0].1.lines().count(), 11, "{}", s.lists[0].1);
    }

    #[test]
    fn stand_in_keeps_a_shared_token_count() {
        // `tracker` is a token of a remaining rule: the host rule leaves a stand-in.
        let text = "||tracker.test^\n||other.example^\n/tracker/pixel.\n";
        let s = split(vec![("l".into(), text.into())]);
        assert_eq!(s.stand_ins, 1);
        let rest = &s.lists[0].1;
        assert!(rest.starts_with("||tracker^$~image,"), "{rest}");
        assert_eq!(rest.lines().count(), 2);
        assert_eq!(s.hosts.get("tracker.test"), Some(1));
        assert_eq!(s.hosts.get("other.example"), Some(1));
        // The stand-in parses as a blocking rule filed under `tracker` that matches nothing.
        let Ok(ParsedLine::Network(f)) = parse_filter(rest.lines().next().unwrap(), false, ParseOptions::default()) else {
            panic!()
        };
        assert!(in_filters_list(&f, rest.lines().next().unwrap()));
        assert_eq!(filter_tokens(&f), Some(vec![fast_hash("tracker")]));
        let mut no_type = f.mask;
        no_type.remove(NetworkFilterMask::FROM_ALL_TYPES);
        assert_eq!(f.mask, no_type, "no request type left");
    }

    #[test]
    fn selector_prefers_unseen_then_least_used() {
        let mut s = Selector::new();
        let (a, b, com) = (fast_hash("alpha"), fast_hash("beta"), fast_hash("com"));
        assert_eq!(s.select(&[com, a, b]), a);
        s.record(a);
        assert_eq!(s.select(&[a, b]), b);
        s.record(b);
        s.record(b);
        assert_eq!(s.select(&[b, a]), a);
        assert_eq!(s.select(&[com]), com);
        assert_eq!(s.select(&[0]), 0);
    }
}
