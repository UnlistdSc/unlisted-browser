//! Compact storage for the most common network rule, a bare `||host^` (no options, no
//! wildcard): about 290 000 of the bundled lists' rules, most of them from AdGuard DNS.
//!
//! adblock-rust keeps every rule as a FlatBuffer table (about 45 bytes each, 13 MB for these
//! rules). [`HostSet`] keeps only the host names, reversed, sorted and front-coded in blocks
//! (about 3 MB), and [`HostSet::matches`] answers exactly what adblock-rust's matcher would
//! answer for these rules:
//!
//! * the rule's host must occur in the request's host name, and its *first* occurrence must be
//!   whole labels (preceded by the start or a `.`, followed by the end or a `.`);
//! * the request's host name, without one trailing `.`, must end with the rule's host;
//! * the request must be http(s) or ws(s) (`Request::is_supported`) and of any type except
//!   `csp_report` (a bare `||host^` rule applies to every other type, documents included);
//! * adblock-rust only tries a rule when the request's URL tokens hold the token the rule is
//!   filed under (see [`found`]); `split.rs` works out that token as adblock-rust would have.
//!
//! Which rules qualify, `$badfilter`, and keeping the other rules' token choices unchanged are
//! handled in `split.rs`. Exceptions (`@@`), `$important`, `$redirect`, `$removeparam` and `$csp`
//! rules stay in the engine; the caller asks the engine for them when a host here matches
//! (`Engine::check_network_request_subset`).

use adblock::request::{Request, RequestType};
use std::collections::HashSet;

/// Longest host name kept in the set; longer ones stay in the engine.
pub(crate) const MAX_HOST: usize = 255;
/// Most tokens a host kept in the set may have (one bit each in [`HostSet`]'s token mask).
pub(crate) const MAX_TOKENS: usize = 8;
/// Host names per front-coded block. Larger blocks are smaller and slower to search.
const BLOCK: usize = 16;

/// Sorted, front-coded set of reversed host names, each with the mask of the host's tokens
/// (in [`adblock::utils::tokenize`] order) that adblock-rust filed one of its rules under.
///
/// Block layout: the first name as `len, bytes, mask`, then each following name as
/// `shared prefix len, suffix len, suffix bytes, mask` (lengths one byte: names are at most
/// [`MAX_HOST`] bytes).
#[derive(Default)]
pub(crate) struct HostSet {
    data: Vec<u8>,
    blocks: Vec<u32>,
    len: usize,
}

impl HostSet {
    /// Builds the set from reversed host names `buf[offset..offset + len]` and token masks
    /// (duplicates allowed: their masks are merged, as adblock-rust tries every copy of a rule).
    pub(crate) fn build(buf: &[u8], mut entries: Vec<(u32, u8, u8)>) -> Self {
        let key_of = |&(o, n, _): &(u32, u8, u8)| &buf[o as usize..o as usize + n as usize];
        // Sort on the first 8 bytes (big-endian, zero-padded: same order as the bytes) and
        // compare whole names only on ties; much faster than slice comparisons alone.
        let prefix = |e: &(u32, u8, u8)| {
            let mut p = [0u8; 8];
            let k = key_of(e);
            let n = k.len().min(8);
            p[..n].copy_from_slice(&k[..n]);
            u64::from_be_bytes(p)
        };
        let mut keyed: Vec<(u64, (u32, u8, u8))> = entries.drain(..).map(|e| (prefix(&e), e)).collect();
        keyed.sort_unstable_by(|a, b| a.0.cmp(&b.0).then_with(|| key_of(&a.1).cmp(key_of(&b.1))));
        entries.extend(keyed.into_iter().map(|(_, e)| e));
        let mut set = HostSet { data: Vec::with_capacity(buf.len() / 2), ..HostSet::default() };
        let mut prev: &[u8] = &[];
        let mut i = 0;
        while i < entries.len() {
            let key = key_of(&entries[i]);
            let mut mask = 0;
            while i < entries.len() && key_of(&entries[i]) == key {
                mask |= entries[i].2;
                i += 1;
            }
            if set.len.is_multiple_of(BLOCK) {
                set.blocks.push(set.data.len() as u32);
                set.data.push(key.len() as u8);
                set.data.extend_from_slice(key);
            } else {
                let shared = key.iter().zip(prev).take_while(|(a, b)| a == b).count();
                set.data.push(shared as u8);
                set.data.push((key.len() - shared) as u8);
                set.data.extend_from_slice(&key[shared..]);
            }
            set.data.push(mask);
            set.len += 1;
            prev = key;
        }
        set.data.shrink_to_fit();
        set.blocks.shrink_to_fit();
        set
    }

    pub(crate) fn len(&self) -> usize {
        self.len
    }

    /// Heap bytes held.
    pub(crate) fn heap_bytes(&self) -> usize {
        self.data.capacity() + self.blocks.capacity() * size_of::<u32>()
    }

    fn first(&self, block: usize) -> &[u8] {
        let p = self.blocks[block] as usize;
        let n = self.data[p] as usize;
        &self.data[p + 1..p + 1 + n]
    }

    /// The token mask of the reversed host name `key`, if it is in the set.
    fn get_reversed(&self, key: &[u8]) -> Option<u8> {
        if key.is_empty() || key.len() > MAX_HOST || self.blocks.is_empty() {
            return None;
        }
        // The last block whose first name is <= key.
        let (mut lo, mut hi) = (0, self.blocks.len());
        while lo < hi {
            let mid = (lo + hi) / 2;
            if self.first(mid) <= key {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        let block = lo.checked_sub(1)?;
        let end = self.blocks.get(block + 1).map_or(self.data.len(), |&e| e as usize);
        let mut pos = self.blocks[block] as usize;
        let mut cur = [0u8; MAX_HOST];
        let n = self.data[pos] as usize;
        cur[..n].copy_from_slice(&self.data[pos + 1..pos + 1 + n]);
        let mut cur_len = n;
        pos += 1 + n;
        loop {
            match cur[..cur_len].cmp(key) {
                std::cmp::Ordering::Equal => return Some(self.data[pos]),
                std::cmp::Ordering::Greater => return None,
                std::cmp::Ordering::Less => {}
            }
            pos += 1;
            if pos >= end {
                return None;
            }
            let shared = self.data[pos] as usize;
            let tail = self.data[pos + 1] as usize;
            cur[shared..shared + tail].copy_from_slice(&self.data[pos + 2..pos + 2 + tail]);
            cur_len = shared + tail;
            pos += 2 + tail;
        }
    }

    /// The token mask of `host` (not reversed), if it is in the set.
    #[cfg(test)]
    pub(crate) fn get(&self, host: &str) -> Option<u8> {
        let rev: Vec<u8> = host.bytes().rev().collect();
        self.get_reversed(&rev)
    }

    /// Whether `host` (not reversed) is in the set.
    #[cfg(test)]
    pub(crate) fn contains(&self, host: &str) -> bool {
        self.get(host).is_some()
    }

    /// Whether adblock-rust would match the request against the `||host^` rule of some host in
    /// the set (see the module documentation for the exact conditions).
    pub(crate) fn matches(&self, req: &Request) -> bool {
        if self.len == 0 || !req.is_supported || req.request_type == RequestType::Csp {
            return false;
        }
        let h = req.hostname.as_bytes();
        let hs = h.strip_suffix(b".").unwrap_or(h);
        if hs.is_empty() {
            return false;
        }
        // Only suffixes of at most MAX_HOST bytes can be in the set: reverse that much.
        let tail = hs.len().min(MAX_HOST);
        let mut rev = [0u8; MAX_HOST];
        for (i, b) in hs[hs.len() - tail..].iter().rev().enumerate() {
            rev[i] = *b;
        }
        // The rule host `hs[p..]`: in the set, and matched the way adblock-rust matches it.
        let candidate = |p: usize| {
            let n = hs.len() - p;
            n <= MAX_HOST
                && self.get_reversed(&rev[..n]).is_some_and(|mask| anchored(&hs[p..], h) && found(&hs[p..], mask, req))
        };
        // Usual case: the rule's host is the host name or one of its parent domains.
        if candidate(0) {
            return true;
        }
        for (i, &b) in hs.iter().enumerate() {
            if b == b'.' && i + 1 < hs.len() && candidate(i + 1) {
                return true;
            }
        }
        // Unusual case: the host name ends with the rule's host but not at a label boundary,
        // and the rule's host also occurs earlier as whole labels (adblock-rust only looks at
        // the first occurrence): `||b.c^` matches `b.c.xb.c`. Then the rule host's first
        // label is a whole label of the host name that is also a proper suffix of another
        // label (here `b` of `xb`).
        let labels = || hs.split(|&b| b == b'.');
        let start_of = |l: &[u8]| l.as_ptr() as usize - hs.as_ptr() as usize;
        let few = labels().count() <= 64;
        let many: HashSet<&[u8]> = if few { HashSet::new() } else { labels().collect() };
        for li in labels() {
            let li_end = start_of(li) + li.len();
            if few {
                for lj in labels() {
                    if !lj.is_empty() && lj.len() < li.len() && li.ends_with(lj) && candidate(li_end - lj.len()) {
                        return true;
                    }
                }
            } else {
                for k in 1..li.len() {
                    if many.contains(&li[li.len() - k..]) && candidate(li_end - k) {
                        return true;
                    }
                }
            }
        }
        false
    }
}

/// adblock-rust's hostname anchoring for a rule host without wildcards and without a leading or
/// trailing dot (`rule`), against the request's host name `host`: the first occurrence of
/// `rule` in `host` must be whole labels.
pub(crate) fn anchored(rule: &[u8], host: &[u8]) -> bool {
    if rule.len() > host.len() {
        return false;
    }
    if rule.len() == host.len() {
        return rule == host;
    }
    let Some(i) = host.windows(rule.len()).position(|w| w == rule) else { return false };
    let before_ok = i == 0 || host[i - 1] == b'.';
    let after_ok = i + rule.len() == host.len() || host[i + rule.len()] == b'.';
    before_ok && after_ok
}

/// Whether adblock-rust's token index reaches a `||rule^` rule (`rule` a host name, ASCII)
/// for this request.
///
/// adblock-rust files a rule under one of its tokens and tries it for a request only if that
/// token is among the request's URL tokens (compared as 32-bit hashes); a rule without tokens
/// (single-character labels only) is tried for every request. `mask` says which of the host's
/// tokens its copies were filed under. When the rule matches, the host name holds all of the
/// rule's tokens, so this only matters when the URL has more than 254 tokens before the end of
/// the host name and adblock-rust's token list was cut.
fn found(rule: &[u8], mask: u8, req: &Request) -> bool {
    let Ok(rule) = std::str::from_utf8(rule) else { return false };
    let tokens = adblock::utils::tokenize(rule);
    if tokens.is_empty() {
        return true;
    }
    let short = |t: u64| t as u32;
    tokens
        .iter()
        .enumerate()
        .any(|(i, &t)| i < MAX_TOKENS && mask & (1 << i) != 0 && req.get_tokens().iter().any(|&r| short(r) == short(t)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set_with_masks(hosts: &[(&str, u8)]) -> HostSet {
        let mut buf = Vec::new();
        let mut entries = Vec::new();
        for (h, mask) in hosts {
            entries.push((buf.len() as u32, h.len() as u8, *mask));
            buf.extend(h.bytes().rev());
        }
        HostSet::build(&buf, entries)
    }

    fn set_of(hosts: &[&str]) -> HostSet {
        set_with_masks(&hosts.iter().map(|h| (*h, 1)).collect::<Vec<_>>())
    }

    #[test]
    fn front_coded_lookup_across_blocks() {
        // Many names sharing suffixes, so that blocks and shared prefixes are exercised.
        let names: Vec<String> = (0..1000).map(|i| format!("h{i}.s{}.example.com", i % 7)).collect();
        let refs: Vec<&str> = names.iter().map(String::as_str).chain(["example.com", "a.b", "zz"]).collect();
        let s = set_of(&refs);
        assert_eq!(s.len(), refs.len());
        for n in &refs {
            assert!(s.contains(n), "{n}");
        }
        for miss in ["h1000.s0.example.com", "xample.com", "com", "example.co", "h1.s1.example.comx", "", "a", "zzz", "b"] {
            assert!(!s.contains(miss), "{miss}");
        }
        assert!(s.heap_bytes() < refs.iter().map(|r| r.len()).sum::<usize>());
    }

    #[test]
    fn duplicates_are_stored_once_with_merged_masks() {
        let s = set_with_masks(&[("a.test", 1), ("b.test", 1), ("a.test", 4)]);
        assert_eq!(s.len(), 2);
        assert_eq!(s.get("a.test"), Some(5));
        assert_eq!(s.get("b.test"), Some(1));
        assert!(HostSet::default().len() == 0 && !HostSet::default().contains("a.test"));
    }

    #[test]
    fn anchoring_follows_the_first_occurrence() {
        assert!(anchored(b"b.c", b"b.c"));
        assert!(anchored(b"b.c", b"x.b.c"));
        assert!(anchored(b"b.c", b"b.c.xb.c"));
        assert!(!anchored(b"b.c", b"xb.c"));
        assert!(!anchored(b"a.b", b"xa.b.a.b"), "first occurrence is not whole labels");
        assert!(!anchored(b"b.c", b"b.cx"));
        assert!(anchored(b"b.c", b"b.c."));
        assert!(!anchored(b"long.host", b"host"));
    }
}
