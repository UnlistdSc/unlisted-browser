//! The synced document (v1, JSON) and its merge rules. All pure.
//!
//! - Settings: last writer wins, by the time the synced settings last changed.
//! - Bookmarks: union by stable id; for one id the later `modified` wins; a deletion record
//!   (tombstone) removes a node it is not older than; children of a deleted folder go with it
//!   unless changed after the deletion (then they move to the top level); same URL in the
//!   same folder (or same folder name in the same parent) counts as one item.
//! - History: union by URL (one row per URL, the later visit and the larger count), minus
//!   deletion records and cleared ranges, last 90 days, at most 20 000 pages.
//!
//! Each section is present only when that category is synced; a device that does not sync
//! a category carries the account's section over unchanged.

use std::collections::{BTreeMap, HashMap, HashSet};

use serde::{Deserialize, Serialize};
use veil_storage::{HistoryClear, SYNC_HISTORY_MAX, SYNC_HISTORY_MAX_AGE_MS, SYNC_TOMBSTONE_MAX_AGE_MS, SyncBookmark, SyncVisit, url_hash};

pub const PAYLOAD_VERSION: u32 = 1;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Payload {
    pub version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settings: Option<SettingsSection>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bookmarks: Option<BookmarksSection>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub history: Option<HistorySection>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsSection {
    /// Unix ms of the last change of the synced settings.
    pub modified: i64,
    /// `settings_sync::view` of the settings.
    pub values: serde_json::Value,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BookmarksSection {
    pub items: Vec<SyncBookmark>,
    #[serde(default)]
    pub tombstones: Vec<(String, i64)>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistorySection {
    pub visits: Vec<SyncVisit>,
    /// URL hash → deletion time.
    #[serde(default)]
    pub tombstones: Vec<(String, i64)>,
    #[serde(default)]
    pub clears: Vec<HistoryClear>,
}

impl Payload {
    pub fn to_json(&self) -> Vec<u8> {
        serde_json::to_vec(self).unwrap_or_default()
    }

    /// `Err(NewerFormat)` for a document of a later version.
    pub fn from_json(bytes: &[u8]) -> Result<Self, crate::Error> {
        let p: Payload = serde_json::from_slice(bytes).map_err(|_| crate::Error::CannotDecrypt)?;
        if p.version > PAYLOAD_VERSION {
            return Err(crate::Error::NewerFormat);
        }
        Ok(p)
    }
}

/// Later `modified` wins; equal times pick the same side on every device.
pub fn merge_settings(local: Option<&SettingsSection>, remote: Option<&SettingsSection>) -> Option<SettingsSection> {
    match (local, remote) {
        (None, None) => None,
        (Some(x), None) | (None, Some(x)) => Some(x.clone()),
        (Some(l), Some(r)) => {
            let pick_remote = r.modified > l.modified || (r.modified == l.modified && r.values.to_string().as_str() > l.values.to_string().as_str());
            Some(if pick_remote { r.clone() } else { l.clone() })
        }
    }
}

fn newer(a: &SyncBookmark, b: &SyncBookmark) -> bool {
    let key = |n: &SyncBookmark| (n.modified, n.title.clone(), n.url.clone(), n.parent.clone(), n.position, n.folder);
    key(a) > key(b)
}

pub fn merge_bookmarks(local: &BookmarksSection, remote: &BookmarksSection, now: i64) -> BookmarksSection {
    let cutoff = now - SYNC_TOMBSTONE_MAX_AGE_MS;
    let mut tombs: HashMap<String, i64> = HashMap::new();
    for (id, t) in local.tombstones.iter().chain(&remote.tombstones) {
        let e = tombs.entry(id.clone()).or_insert(*t);
        *e = (*e).max(*t);
    }
    let mut nodes: BTreeMap<String, SyncBookmark> = BTreeMap::new();
    for n in local.items.iter().chain(&remote.items) {
        if n.id.is_empty() || (!n.folder && n.url.as_deref().is_none_or(str::is_empty)) {
            continue;
        }
        match nodes.get(&n.id) {
            Some(cur) if !newer(n, cur) => {}
            _ => {
                nodes.insert(n.id.clone(), n.clone());
            }
        }
    }
    // Deleted unless changed after the deletion (then the record is dropped).
    nodes.retain(|id, n| match tombs.get(id) {
        Some(t) if *t >= n.modified => false,
        Some(_) => {
            tombs.remove(id);
            true
        }
        None => true,
    });
    // Orphans: a deleted folder takes unchanged children along; otherwise to the top level.
    loop {
        let mut changed = false;
        let ids: Vec<String> = nodes.keys().cloned().collect();
        for id in ids {
            let Some(p) = nodes[&id].parent.clone() else { continue };
            let parent_ok = nodes.get(&p).is_some_and(|pn| pn.folder);
            if parent_ok {
                continue;
            }
            match tombs.get(&p).copied() {
                Some(t) if t >= nodes[&id].modified => {
                    nodes.remove(&id);
                    tombs.insert(id, t);
                }
                _ => nodes.get_mut(&id).unwrap().parent = None,
            }
            changed = true;
        }
        if !changed {
            break;
        }
    }
    // Cycles: the walk up from a node meets itself; cut the smallest id of the cycle.
    let ids: Vec<String> = nodes.keys().cloned().collect();
    for id in ids {
        let mut seen = vec![id.clone()];
        let mut cur = nodes.get(&id).and_then(|n| n.parent.clone());
        while let Some(c) = cur {
            if let Some(pos) = seen.iter().position(|s| *s == c) {
                let cut = seen[pos..].iter().min().unwrap().clone();
                nodes.get_mut(&cut).unwrap().parent = None;
                break;
            }
            seen.push(c.clone());
            cur = nodes.get(&c).and_then(|n| n.parent.clone());
        }
    }
    // Duplicates (two devices with the same bookmarks): folders by (parent, name), repeated
    // until stable since merging folders can bring their children together; then bookmarks by
    // (parent, url). The oldest (created, id) is kept; the others get a deletion record.
    loop {
        let mut keep: HashMap<(Option<String>, String), String> = HashMap::new();
        let mut remap: HashMap<String, String> = HashMap::new();
        let mut order: Vec<&SyncBookmark> = nodes.values().filter(|n| n.folder).collect();
        order.sort_by(|a, b| (a.created, &a.id).cmp(&(b.created, &b.id)));
        for n in order {
            let k = (n.parent.clone(), n.title.clone());
            match keep.get(&k) {
                Some(kept) => {
                    remap.insert(n.id.clone(), kept.clone());
                }
                None => {
                    keep.insert(k, n.id.clone());
                }
            }
        }
        if remap.is_empty() {
            break;
        }
        for (dup, kept) in &remap {
            let gone = nodes.remove(dup).unwrap();
            tombs.insert(dup.clone(), now.max(gone.modified));
            for n in nodes.values_mut() {
                if n.parent.as_deref() == Some(dup.as_str()) {
                    n.parent = Some(kept.clone());
                    n.modified = n.modified.max(now);
                }
            }
        }
    }
    {
        let mut keep: HashSet<(Option<String>, String)> = HashSet::new();
        let mut order: Vec<&SyncBookmark> = nodes.values().filter(|n| !n.folder).collect();
        order.sort_by(|a, b| (a.created, &a.id).cmp(&(b.created, &b.id)));
        let mut drop = Vec::new();
        for n in order {
            if !keep.insert((n.parent.clone(), n.url.clone().unwrap_or_default())) {
                drop.push((n.id.clone(), n.modified));
            }
        }
        for (id, m) in drop {
            nodes.remove(&id);
            tombs.insert(id, now.max(m));
        }
    }
    // Dense positions per folder, in (position, id) order.
    let mut by_parent: HashMap<Option<String>, Vec<String>> = HashMap::new();
    for n in nodes.values() {
        by_parent.entry(n.parent.clone()).or_default().push(n.id.clone());
    }
    for ids in by_parent.values_mut() {
        ids.sort_by(|a, b| (nodes[a].position, a).cmp(&(nodes[b].position, b)));
        for (i, id) in ids.iter().enumerate() {
            nodes.get_mut(id).unwrap().position = i as i64;
        }
    }
    let mut tombstones: Vec<(String, i64)> = tombs.into_iter().filter(|(id, t)| *t >= cutoff && !nodes.contains_key(id)).collect();
    tombstones.sort();
    BookmarksSection { items: nodes.into_values().collect(), tombstones }
}

pub fn merge_history(local: &HistorySection, remote: &HistorySection, now: i64) -> HistorySection {
    let cutoff = now - SYNC_HISTORY_MAX_AGE_MS;
    let mut tombs: HashMap<String, i64> = HashMap::new();
    for (h, t) in local.tombstones.iter().chain(&remote.tombstones) {
        let e = tombs.entry(h.clone()).or_insert(*t);
        *e = (*e).max(*t);
    }
    tombs.retain(|_, t| *t >= cutoff);
    let mut clears: HashMap<(i64, i64), i64> = HashMap::new();
    for c in local.clears.iter().chain(&remote.clears) {
        let e = clears.entry((c.from, c.to)).or_insert(c.at);
        *e = (*e).max(c.at);
    }
    clears.retain(|_, at| *at >= cutoff);
    let mut visits: HashMap<String, SyncVisit> = HashMap::new();
    for v in local.visits.iter().chain(&remote.visits) {
        match visits.get_mut(&v.url) {
            None => {
                visits.insert(v.url.clone(), v.clone());
            }
            Some(cur) => {
                if v.last_visit > cur.last_visit && !v.title.is_empty() || cur.title.is_empty() {
                    cur.title = v.title.clone();
                }
                cur.last_visit = cur.last_visit.max(v.last_visit);
                cur.visit_count = cur.visit_count.max(v.visit_count);
            }
        }
    }
    let mut out: Vec<SyncVisit> = visits
        .into_values()
        .filter(|v| v.last_visit >= cutoff)
        .filter(|v| !clears.keys().any(|(f, t)| v.last_visit >= *f && v.last_visit <= *t))
        .filter(|v| tombs.get(&url_hash(&v.url)).is_none_or(|t| v.last_visit > *t))
        .collect();
    out.sort_by(|a, b| b.last_visit.cmp(&a.last_visit).then_with(|| a.url.cmp(&b.url)));
    out.truncate(SYNC_HISTORY_MAX);
    let mut tombstones: Vec<(String, i64)> = tombs.into_iter().collect();
    tombstones.sort();
    let mut clears: Vec<HistoryClear> = clears.into_iter().map(|((from, to), at)| HistoryClear { from, to, at }).collect();
    clears.sort_by_key(|c| (c.from, c.to));
    HistorySection { visits: out, tombstones, clears }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: i64 = 24 * 60 * 60 * 1000;
    const NOW: i64 = 1000 * DAY;

    fn bm(id: &str, parent: Option<&str>, url: &str, modified: i64) -> SyncBookmark {
        SyncBookmark {
            id: id.into(),
            parent: parent.map(Into::into),
            folder: false,
            title: id.into(),
            url: Some(url.into()),
            position: 0,
            created: modified,
            modified,
        }
    }

    fn folder(id: &str, parent: Option<&str>, title: &str, modified: i64) -> SyncBookmark {
        SyncBookmark { id: id.into(), parent: parent.map(Into::into), folder: true, title: title.into(), url: None, position: 0, created: modified, modified }
    }

    fn ids(s: &BookmarksSection) -> Vec<&str> {
        s.items.iter().map(|n| n.id.as_str()).collect()
    }

    #[test]
    fn settings_last_writer_wins() {
        let a = SettingsSection { modified: 10, values: serde_json::json!({"theme":"a"}) };
        let b = SettingsSection { modified: 20, values: serde_json::json!({"theme":"b"}) };
        assert_eq!(merge_settings(Some(&a), Some(&b)), Some(b.clone()));
        assert_eq!(merge_settings(Some(&b), Some(&a)), Some(b.clone()));
        assert_eq!(merge_settings(None, Some(&a)), Some(a.clone()));
        let c = SettingsSection { modified: 20, values: serde_json::json!({"theme":"c"}) };
        assert_eq!(merge_settings(Some(&b), Some(&c)), merge_settings(Some(&c), Some(&b)), "ties agree on both devices");
    }

    #[test]
    fn bookmarks_union_and_later_edit_wins() {
        let l = BookmarksSection { items: vec![bm("a", None, "https://a/", 10), bm("b", None, "https://b/", 10)], tombstones: vec![] };
        let mut b2 = bm("b", None, "https://b2/", 20);
        b2.title = "B two".into();
        let r = BookmarksSection { items: vec![b2.clone(), bm("c", None, "https://c/", 5)], tombstones: vec![] };
        let m = merge_bookmarks(&l, &r, NOW);
        assert_eq!(ids(&m), ["a", "b", "c"]);
        assert_eq!(m.items[1].title, "B two");
        assert_eq!(merge_bookmarks(&r, &l, NOW), m, "symmetric");
        let mut pos: Vec<i64> = m.items.iter().map(|n| n.position).collect();
        pos.sort();
        assert_eq!(pos, [0, 1, 2], "dense positions");
    }

    #[test]
    fn bookmark_deletions() {
        let l = BookmarksSection {
            items: vec![folder("f", None, "F", NOW - 50), bm("x", Some("f"), "https://x/", NOW - 50), bm("y", Some("f"), "https://y/", NOW - 10)],
            tombstones: vec![],
        };
        // The other device deleted folder f at 30; y was edited here at 50, after that.
        let r = BookmarksSection { items: vec![], tombstones: vec![("f".into(), NOW - 30)] };
        let m = merge_bookmarks(&l, &r, NOW);
        assert_eq!(ids(&m), ["y"]);
        assert_eq!(m.items[0].parent, None, "survivor moved to the top level");
        let t: Vec<&str> = m.tombstones.iter().map(|(i, _)| i.as_str()).collect();
        assert_eq!(t, ["f", "x"], "the cascade is recorded too");
        // A node edited after its own deletion comes back, and its record is dropped.
        let l = BookmarksSection { items: vec![bm("z", None, "https://z/", NOW - 20)], tombstones: vec![] };
        let r = BookmarksSection { items: vec![], tombstones: vec![("z".into(), NOW - 30)] };
        let m = merge_bookmarks(&l, &r, NOW);
        assert_eq!(ids(&m), ["z"]);
        assert!(m.tombstones.is_empty());
        // Old records expire.
        let r = BookmarksSection { items: vec![], tombstones: vec![("old".into(), NOW - 200 * DAY)] };
        assert!(merge_bookmarks(&BookmarksSection::default(), &r, NOW).tombstones.is_empty());
    }

    #[test]
    fn duplicates_from_two_devices_become_one() {
        let l = BookmarksSection { items: vec![folder("f1", None, "Work", 10), bm("a1", Some("f1"), "https://a/", 10)], tombstones: vec![] };
        let r = BookmarksSection {
            items: vec![folder("f2", None, "Work", 20), bm("a2", Some("f2"), "https://a/", 20), bm("b2", Some("f2"), "https://b/", 20)],
            tombstones: vec![],
        };
        let m = merge_bookmarks(&l, &r, NOW);
        assert_eq!(ids(&m), ["a1", "b2", "f1"]);
        assert!(m.items.iter().filter(|n| !n.folder).all(|n| n.parent.as_deref() == Some("f1")));
        let t: Vec<&str> = m.tombstones.iter().map(|(i, _)| i.as_str()).collect();
        assert_eq!(t, ["a2", "f2"]);
        // Applying the result on the other side changes nothing more.
        assert_eq!(merge_bookmarks(&m, &r, NOW).items, m.items);
    }

    #[test]
    fn orphans_and_cycles_are_repaired() {
        let l = BookmarksSection {
            items: vec![bm("a", Some("missing"), "https://a/", 1), folder("p", Some("q"), "P", 1), folder("q", Some("p"), "Q", 1)],
            tombstones: vec![],
        };
        let m = merge_bookmarks(&l, &BookmarksSection::default(), NOW);
        assert_eq!(m.items.iter().find(|n| n.id == "a").unwrap().parent, None);
        assert_eq!(m.items.iter().find(|n| n.id == "p").unwrap().parent, None, "smallest id of the cycle cut");
        assert_eq!(m.items.iter().find(|n| n.id == "q").unwrap().parent.as_deref(), Some("p"));
    }

    fn v(url: &str, t: i64, n: i64) -> SyncVisit {
        SyncVisit { url: url.into(), title: format!("{url}@{t}"), visit_count: n, last_visit: t }
    }

    #[test]
    fn history_union_dedup_and_deletions() {
        let l = HistorySection { visits: vec![v("https://a/", NOW - 10, 3), v("https://b/", NOW - 5, 1)], ..Default::default() };
        let r = HistorySection {
            visits: vec![v("https://a/", NOW - 1, 2), v("https://c/", NOW - 3, 1), v("https://old/", NOW - 91 * DAY, 9)],
            tombstones: vec![(url_hash("https://b/"), NOW - 4)],
            clears: vec![HistoryClear { from: NOW - 3, to: NOW - 3, at: NOW - 2 }],
        };
        let m = merge_history(&l, &r, NOW);
        assert_eq!(m.visits.len(), 1);
        assert_eq!((m.visits[0].url.as_str(), m.visits[0].last_visit, m.visits[0].visit_count), ("https://a/", NOW - 1, 3));
        assert_eq!(m.visits[0].title, format!("https://a/@{}", NOW - 1), "title of the latest visit");
        assert_eq!(m.tombstones.len(), 1);
        assert_eq!(m.clears.len(), 1);
        assert_eq!(merge_history(&r, &l, NOW), m, "symmetric");
    }

    #[test]
    fn history_is_capped() {
        let visits: Vec<SyncVisit> = (0..(SYNC_HISTORY_MAX as i64 + 10)).map(|i| v(&format!("https://{i}/"), NOW - i, 1)).collect();
        let m = merge_history(&HistorySection { visits, ..Default::default() }, &HistorySection::default(), NOW);
        assert_eq!(m.visits.len(), SYNC_HISTORY_MAX);
        assert_eq!(m.visits[0].last_visit, NOW, "the most recent are kept");
    }

    #[test]
    fn payload_versions() {
        let p = Payload { version: 1, settings: None, bookmarks: Some(BookmarksSection::default()), history: None };
        assert_eq!(Payload::from_json(&p.to_json()).unwrap(), p);
        assert_eq!(Payload::from_json(br#"{"version":2}"#), Err(crate::Error::NewerFormat));
        assert!(!String::from_utf8(p.to_json()).unwrap().contains("history"), "absent sections are left out");
    }
}
