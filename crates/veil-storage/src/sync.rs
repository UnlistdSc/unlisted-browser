//! Account sync support (D-042): stable bookmark ids, deletion records, export and apply.
//!
//! - Every bookmark/folder row has a random `sync_id` (set by a trigger on insert, so the
//!   existing write paths are unchanged) and a `modified` time (bumped by a trigger when its
//!   parent, title, url or position changes). These are what the account merge works on.
//! - Deletions are only recorded while sync *tracking* is on (`set_sync_tracking`, turned on
//!   while the profile is signed in to an account): a bookmark deletion stores its random
//!   id; a deleted history page stores the SHA-256 of its URL, never the URL; "clear history"
//!   stores only a time range. Turning tracking off erases every record.
//! - [`ProfileStore::sync_export`] reads what a sync sends; [`ProfileStore::sync_apply`] writes a
//!   merged result back in one transaction. While applying, the triggers are muted (the merged
//!   times are written as they are).
//! - [`ProfileStore::sync_stamp`] is a cheap "changed since" fingerprint.
//!
//! Private windows never reach this store (they use no storage at all), so nothing private
//! can be exported.

use std::collections::HashMap;

use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::store::{ProfileStore, now_ms};

/// History older than this is not exported (90 days).
pub const SYNC_HISTORY_MAX_AGE_MS: i64 = 90 * 24 * 60 * 60 * 1000;
/// At most this many history pages are exported (the most recent).
pub const SYNC_HISTORY_MAX: usize = 20_000;
/// Bookmark deletion records are kept this long (180 days).
pub const SYNC_TOMBSTONE_MAX_AGE_MS: i64 = 180 * 24 * 60 * 60 * 1000;

const NOW_SQL: &str = "CAST(ROUND((julianday('now') - 2440587.5) * 86400000) AS INTEGER)";

pub(crate) fn migration_4() -> String {
    format!(
        "
ALTER TABLE bookmarks ADD COLUMN sync_id TEXT;
ALTER TABLE bookmarks ADD COLUMN modified INTEGER NOT NULL DEFAULT 0;
UPDATE bookmarks SET sync_id = lower(hex(randomblob(16))), modified = created;
CREATE UNIQUE INDEX idx_bookmarks_sync ON bookmarks(sync_id);
CREATE TABLE sync_meta(k TEXT PRIMARY KEY, v TEXT NOT NULL);
CREATE TABLE bookmark_tombstones(sync_id TEXT PRIMARY KEY, deleted INTEGER NOT NULL);
CREATE TABLE history_tombstones(url_hash TEXT PRIMARY KEY, deleted INTEGER NOT NULL);
CREATE TABLE history_clears(from_ms INTEGER NOT NULL, to_ms INTEGER NOT NULL, at INTEGER NOT NULL, PRIMARY KEY(from_ms, to_ms));
CREATE TRIGGER bookmarks_sync_id AFTER INSERT ON bookmarks WHEN NEW.sync_id IS NULL BEGIN
    UPDATE bookmarks SET sync_id = lower(hex(randomblob(16))),
        modified = CASE WHEN NEW.modified = 0 THEN NEW.created ELSE NEW.modified END
    WHERE id = NEW.id;
END;
CREATE TRIGGER bookmarks_touch AFTER UPDATE OF parent_id, title, url, position ON bookmarks
WHEN (SELECT v FROM sync_meta WHERE k = 'applying') IS NOT '1'
 AND (NEW.parent_id IS NOT OLD.parent_id OR NEW.title IS NOT OLD.title OR NEW.url IS NOT OLD.url OR NEW.position IS NOT OLD.position)
BEGIN
    UPDATE bookmarks SET modified = MAX({NOW_SQL}, OLD.modified + 1) WHERE id = NEW.id;
END;
CREATE TRIGGER bookmarks_tombstone AFTER DELETE ON bookmarks
WHEN (SELECT v FROM sync_meta WHERE k = 'tracking') IS '1' AND (SELECT v FROM sync_meta WHERE k = 'applying') IS NOT '1'
BEGIN
    INSERT OR REPLACE INTO bookmark_tombstones(sync_id, deleted) VALUES(OLD.sync_id, MAX({NOW_SQL}, OLD.modified + 1));
END;
"
    )
}

/// One bookmark or folder as the account sync sees it. Parents are named by `sync_id`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncBookmark {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    #[serde(default)]
    pub folder: bool,
    #[serde(default)]
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default)]
    pub position: i64,
    #[serde(default)]
    pub created: i64,
    /// Unix ms of the last change of parent, title, url or position.
    #[serde(default)]
    pub modified: i64,
}

/// One history page (this store keeps one row per URL).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncVisit {
    pub url: String,
    #[serde(default)]
    pub title: String,
    #[serde(default = "one")]
    pub visit_count: i64,
    /// Unix ms.
    pub last_visit: i64,
}

fn one() -> i64 {
    1
}

/// "Clear history" over `[from, to]` (Unix ms), done at `at`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct HistoryClear {
    pub from: i64,
    pub to: i64,
    pub at: i64,
}

/// Bookmarks and history as exported for, or merged by, the account sync.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncData {
    pub bookmarks: Vec<SyncBookmark>,
    /// `sync_id` → Unix ms of the deletion.
    pub bookmark_tombstones: Vec<(String, i64)>,
    pub visits: Vec<SyncVisit>,
    /// [`url_hash`] → Unix ms of the deletion.
    pub history_tombstones: Vec<(String, i64)>,
    pub history_clears: Vec<HistoryClear>,
}

/// Deletion records: id (bookmarks) or URL hash (history) → Unix ms of the deletion.
pub type Tombstones = Vec<(String, i64)>;

/// What [`ProfileStore::sync_apply`] writes. `None` leaves that category alone.
#[derive(Clone, Debug, Default)]
pub struct SyncApply {
    pub bookmarks: Option<(Vec<SyncBookmark>, Tombstones)>,
    pub history: Option<(Vec<SyncVisit>, Tombstones, Vec<HistoryClear>)>,
}

/// Cheap fingerprint of everything the sync exports; equal stamps mean nothing changed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SyncStamp {
    pub bookmarks: i64,
    pub bookmarks_modified: i64,
    pub bookmark_tombstones: i64,
    pub history: i64,
    pub history_last_visit: i64,
    pub history_visits: i64,
    pub history_deletions: i64,
}

/// Lower-case hex SHA-256 of a URL: how a deleted history page is remembered.
pub fn url_hash(url: &str) -> String {
    let d = Sha256::digest(url.as_bytes());
    d.iter().map(|b| format!("{b:02x}")).collect()
}

impl ProfileStore {
    fn meta(&self, k: &str) -> crate::Result<Option<String>> {
        Ok(self.conn.query_row("SELECT v FROM sync_meta WHERE k=?1", params![k], |r| r.get(0)).optional()?)
    }

    /// Whether deletions are being recorded for the account sync.
    pub fn sync_tracking(&self) -> crate::Result<bool> {
        Ok(self.meta("tracking")?.as_deref() == Some("1"))
    }

    /// Turns the recording of deletions on (signed in) or off (signed out: every record is
    /// erased).
    pub fn set_sync_tracking(&mut self, on: bool) -> crate::Result<()> {
        let tx = self.conn.transaction()?;
        if on {
            tx.execute("INSERT OR REPLACE INTO sync_meta(k, v) VALUES('tracking', '1')", [])?;
        } else {
            tx.execute("DELETE FROM sync_meta WHERE k='tracking'", [])?;
            tx.execute("DELETE FROM bookmark_tombstones", [])?;
            tx.execute("DELETE FROM history_tombstones", [])?;
            tx.execute("DELETE FROM history_clears", [])?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Records a deleted history page (only while tracking).
    pub(crate) fn note_history_deleted(&self, url: &str) -> crate::Result<()> {
        if self.sync_tracking()? {
            self.conn.execute(
                "INSERT OR REPLACE INTO history_tombstones(url_hash, deleted) VALUES(?1, ?2)",
                params![url_hash(url), now_ms()],
            )?;
        }
        Ok(())
    }

    /// Records "clear history from `from`" (only while tracking).
    pub(crate) fn note_history_cleared(&self, from: i64) -> crate::Result<()> {
        if self.sync_tracking()? {
            let now = now_ms();
            self.conn.execute(
                "INSERT OR REPLACE INTO history_clears(from_ms, to_ms, at) VALUES(?1, ?2, ?2)",
                params![from.max(0), now],
            )?;
        }
        Ok(())
    }

    pub fn sync_stamp(&self) -> crate::Result<SyncStamp> {
        let (bookmarks, bookmarks_modified): (i64, i64) =
            self.conn.query_row("SELECT COUNT(*), COALESCE(MAX(modified), 0) FROM bookmarks", [], |r| Ok((r.get(0)?, r.get(1)?)))?;
        let bookmark_tombstones: i64 = self.conn.query_row("SELECT COUNT(*) + COALESCE(MAX(deleted), 0) FROM bookmark_tombstones", [], |r| r.get(0))?;
        let (history, history_last_visit, history_visits): (i64, i64, i64) = self.conn.query_row(
            "SELECT COUNT(*), COALESCE(MAX(last_visit), 0), COALESCE(SUM(visit_count), 0) FROM history",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        let history_deletions: i64 = self.conn.query_row(
            "SELECT (SELECT COUNT(*) + COALESCE(MAX(deleted), 0) FROM history_tombstones) + (SELECT COUNT(*) + COALESCE(MAX(at), 0) FROM history_clears)",
            [],
            |r| r.get(0),
        )?;
        Ok(SyncStamp { bookmarks, bookmarks_modified, bookmark_tombstones, history, history_last_visit, history_visits, history_deletions })
    }

    /// Everything the sync sends, as of `now` (Unix ms): all bookmarks, history of the last
    /// 90 days (at most 20 000 pages, the most recent), and the deletion records still kept.
    pub fn sync_export(&self, now: i64) -> crate::Result<SyncData> {
        let mut out = SyncData::default();
        let mut by_row: HashMap<i64, String> = HashMap::new();
        // (row id, parent row id, node without its parent)
        let rows: Vec<(i64, Option<i64>, SyncBookmark)> = {
            let mut st = self.conn.prepare("SELECT id, parent_id, is_folder, title, url, position, created, modified, sync_id FROM bookmarks")?;
            st.query_map([], |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    SyncBookmark {
                        id: r.get::<_, Option<String>>(8)?.unwrap_or_default(),
                        parent: None,
                        folder: r.get::<_, i64>(2)? != 0,
                        title: r.get(3)?,
                        url: r.get(4)?,
                        position: r.get(5)?,
                        created: r.get(6)?,
                        modified: r.get(7)?,
                    },
                ))
            })?
            .collect::<rusqlite::Result<_>>()?
        };
        for (row, _, n) in &rows {
            by_row.insert(*row, n.id.clone());
        }
        for (_, parent, mut n) in rows {
            if n.id.is_empty() {
                continue;
            }
            n.parent = parent.and_then(|p| by_row.get(&p).cloned());
            out.bookmarks.push(n);
        }
        let cutoff = now - SYNC_TOMBSTONE_MAX_AGE_MS;
        {
            let mut st = self.conn.prepare("SELECT sync_id, deleted FROM bookmark_tombstones WHERE deleted >= ?1")?;
            out.bookmark_tombstones = st.query_map(params![cutoff], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
        }
        let hcut = now - SYNC_HISTORY_MAX_AGE_MS;
        {
            let mut st = self.conn.prepare(
                "SELECT url, title, visit_count, last_visit FROM history WHERE last_visit >= ?1 ORDER BY last_visit DESC, id DESC LIMIT ?2",
            )?;
            out.visits = st
                .query_map(params![hcut, SYNC_HISTORY_MAX as i64], |r| {
                    Ok(SyncVisit { url: r.get(0)?, title: r.get::<_, Option<String>>(1)?.unwrap_or_default(), visit_count: r.get(2)?, last_visit: r.get(3)? })
                })?
                .collect::<rusqlite::Result<_>>()?;
        }
        {
            let mut st = self.conn.prepare("SELECT url_hash, deleted FROM history_tombstones WHERE deleted >= ?1")?;
            out.history_tombstones = st.query_map(params![hcut], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
        }
        {
            let mut st = self.conn.prepare("SELECT from_ms, to_ms, at FROM history_clears WHERE at >= ?1")?;
            out.history_clears = st.query_map(params![hcut], |r| Ok(HistoryClear { from: r.get(0)?, to: r.get(1)?, at: r.get(2)? }))?.collect::<rusqlite::Result<_>>()?;
        }
        Ok(out)
    }

    /// Writes a merged result in one transaction (all or nothing).
    ///
    /// Bookmarks: every given node is inserted or updated by `sync_id` (parents first; a
    /// parent that does not exist puts the node at the top level); rows named by a tombstone
    /// are deleted (with their descendants); rows that are in neither list are left alone
    /// (they were added while the sync ran and go with the next one). The tombstone table
    /// becomes the given list.
    ///
    /// History: pages are inserted or merged (later visit, larger count); pages matching a
    /// deletion record (URL hash, visited no later than the deletion) or a clear range are
    /// deleted; the record tables become the given lists.
    pub fn sync_apply(&mut self, apply: &SyncApply) -> crate::Result<()> {
        let tx = self.conn.transaction()?;
        tx.execute("INSERT OR REPLACE INTO sync_meta(k, v) VALUES('applying', '1')", [])?;
        if let Some((nodes, tombstones)) = &apply.bookmarks {
            apply_bookmarks(&tx, nodes, tombstones)?;
        }
        if let Some((visits, tombstones, clears)) = &apply.history {
            apply_history(&tx, visits, tombstones, clears)?;
        }
        tx.execute("DELETE FROM sync_meta WHERE k='applying'", [])?;
        tx.commit()?;
        Ok(())
    }
}

fn apply_bookmarks(tx: &rusqlite::Transaction<'_>, nodes: &[SyncBookmark], tombstones: &[(String, i64)]) -> crate::Result<()> {
    let mut local: HashMap<String, i64> = {
        let mut st = tx.prepare("SELECT sync_id, id FROM bookmarks WHERE sync_id IS NOT NULL")?;
        st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?
    };
    for (sid, _) in tombstones {
        if let Some(id) = local.get(sid).copied() {
            tx.execute("DELETE FROM bookmarks WHERE id=?1", params![id])?;
        }
    }
    // Cascades removed descendants too: refresh the map.
    local = {
        let mut st = tx.prepare("SELECT sync_id, id FROM bookmarks WHERE sync_id IS NOT NULL")?;
        st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?
    };
    // Parents first: repeatedly take nodes whose parent is placed (or absent from the input).
    let input: HashMap<&str, &SyncBookmark> = nodes.iter().map(|n| (n.id.as_str(), n)).collect();
    let mut placed: std::collections::HashSet<&str> = std::collections::HashSet::new();
    let mut pending: Vec<&SyncBookmark> = nodes.iter().collect();
    while !pending.is_empty() {
        let before = pending.len();
        let mut rest = Vec::new();
        for n in pending {
            let ready = match n.parent.as_deref() {
                None => true,
                Some(p) => !input.contains_key(p) || placed.contains(p),
            };
            if !ready {
                rest.push(n);
                continue;
            }
            let parent_row = n.parent.as_deref().and_then(|p| local.get(p).copied());
            let url = if n.folder { None } else { n.url.as_deref() };
            if !n.folder && url.is_none_or(str::is_empty) {
                placed.insert(n.id.as_str());
                continue;
            }
            match local.get(&n.id).copied() {
                Some(row) => {
                    tx.execute(
                        "UPDATE bookmarks SET parent_id=?2, is_folder=?3, title=?4, url=?5, position=?6, created=?7, modified=?8 WHERE id=?1",
                        params![row, parent_row, n.folder as i64, n.title, url, n.position, n.created, n.modified],
                    )?;
                }
                None => {
                    tx.execute(
                        "INSERT INTO bookmarks(parent_id, is_folder, title, url, position, created, modified, sync_id) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
                        params![parent_row, n.folder as i64, n.title, url, n.position, n.created, n.modified, n.id],
                    )?;
                    local.insert(n.id.clone(), tx.last_insert_rowid());
                }
            }
            placed.insert(n.id.as_str());
        }
        if rest.len() == before {
            // A cycle in the input (the merge never produces one): put the rest at the top.
            for n in &rest {
                if let Some(row) = local.get(&n.id).copied() {
                    tx.execute("UPDATE bookmarks SET parent_id=NULL WHERE id=?1", params![row])?;
                }
            }
            break;
        }
        pending = rest;
    }
    tx.execute("DELETE FROM bookmark_tombstones", [])?;
    for (sid, at) in tombstones {
        tx.execute("INSERT OR REPLACE INTO bookmark_tombstones(sync_id, deleted) VALUES(?1, ?2)", params![sid, at])?;
    }
    Ok(())
}

fn apply_history(tx: &rusqlite::Transaction<'_>, visits: &[SyncVisit], tombstones: &[(String, i64)], clears: &[HistoryClear]) -> crate::Result<()> {
    {
        let mut st = tx.prepare(
            "INSERT INTO history(url, title, visit_count, last_visit) VALUES(?1, ?2, ?3, ?4)
             ON CONFLICT(url) DO UPDATE SET
               visit_count = MAX(visit_count, excluded.visit_count),
               title = CASE WHEN excluded.title <> '' AND (excluded.last_visit > last_visit OR COALESCE(title, '') = '') THEN excluded.title ELSE title END,
               last_visit = MAX(last_visit, excluded.last_visit)",
        )?;
        for v in visits {
            if !crate::store::is_recordable(&v.url) {
                continue;
            }
            st.execute(params![v.url, v.title, v.visit_count.max(1), v.last_visit.max(0)])?;
        }
    }
    for c in clears {
        tx.execute("DELETE FROM history WHERE last_visit >= ?1 AND last_visit <= ?2", params![c.from, c.to])?;
    }
    if !tombstones.is_empty() {
        let dead: HashMap<&str, i64> = tombstones.iter().map(|(h, t)| (h.as_str(), *t)).collect();
        let rows: Vec<(i64, String, i64)> = {
            let mut st = tx.prepare("SELECT id, url, last_visit FROM history")?;
            st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<rusqlite::Result<_>>()?
        };
        for (id, url, last) in rows {
            if dead.get(url_hash(&url).as_str()).is_some_and(|t| last <= *t) {
                tx.execute("DELETE FROM history WHERE id=?1", params![id])?;
            }
        }
    }
    tx.execute("DELETE FROM history_tombstones", [])?;
    for (h, t) in tombstones {
        tx.execute("INSERT OR REPLACE INTO history_tombstones(url_hash, deleted) VALUES(?1, ?2)", params![h, t])?;
    }
    tx.execute("DELETE FROM history_clears", [])?;
    for c in clears {
        tx.execute("INSERT OR REPLACE INTO history_clears(from_ms, to_ms, at) VALUES(?1, ?2, ?3)", params![c.from, c.to, c.at])?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> ProfileStore {
        ProfileStore::open_in_memory().unwrap()
    }

    #[test]
    fn bookmarks_get_stable_ids_and_modified_times() {
        let mut s = store();
        let f = s.add_folder(None, "Work").unwrap();
        let b = s.add_bookmark(Some(f), "A", "https://a.test/").unwrap();
        let e = s.sync_export(now_ms()).unwrap();
        assert_eq!(e.bookmarks.len(), 2);
        let folder = e.bookmarks.iter().find(|n| n.folder).unwrap();
        let bm = e.bookmarks.iter().find(|n| !n.folder).unwrap();
        assert_eq!(folder.id.len(), 32);
        assert_eq!(bm.parent.as_deref(), Some(folder.id.as_str()));
        assert!(bm.modified > 0);
        // Force old times, then a rename bumps it.
        s.conn.execute("UPDATE bookmarks SET modified = 5", []).unwrap();
        let stamp = s.sync_stamp().unwrap();
        s.update_bookmark(b, "A2", None).unwrap();
        let m: i64 = s.conn.query_row("SELECT modified FROM bookmarks WHERE id=?1", params![b], |r| r.get(0)).unwrap();
        assert!(m > 5);
        assert_ne!(s.sync_stamp().unwrap(), stamp);
        // An update that changes nothing does not bump.
        let before: i64 = s.conn.query_row("SELECT modified FROM bookmarks WHERE id=?1", params![f], |r| r.get(0)).unwrap();
        s.move_bookmark(b, Some(f), 0).unwrap();
        let after: i64 = s.conn.query_row("SELECT modified FROM bookmarks WHERE id=?1", params![f], |r| r.get(0)).unwrap();
        assert_eq!(before, after);
    }

    #[test]
    fn deletions_are_recorded_only_while_tracking() {
        let mut s = store();
        let f = s.add_folder(None, "F").unwrap();
        s.add_bookmark(Some(f), "A", "https://a.test/").unwrap();
        s.record_visit("https://h.test/", "H").unwrap();
        s.remove(f).unwrap();
        s.delete_history_url("https://h.test/").unwrap();
        let e = s.sync_export(now_ms()).unwrap();
        assert!(e.bookmark_tombstones.is_empty() && e.history_tombstones.is_empty());

        s.set_sync_tracking(true).unwrap();
        let f = s.add_folder(None, "F").unwrap();
        s.add_bookmark(Some(f), "A", "https://a.test/").unwrap();
        s.record_visit("https://h.test/", "H").unwrap();
        s.remove(f).unwrap(); // the child goes by cascade: both are recorded
        s.delete_history_url("https://h.test/").unwrap();
        s.clear_history_since(Some(1000)).unwrap();
        let e = s.sync_export(now_ms()).unwrap();
        assert_eq!(e.bookmark_tombstones.len(), 2);
        assert_eq!(e.history_tombstones, vec![(url_hash("https://h.test/"), e.history_tombstones[0].1)]);
        assert_eq!(e.history_clears.len(), 1);
        assert_eq!(e.history_clears[0].from, 1000);
        // The URL itself is never stored.
        let n: i64 = s.conn.query_row("SELECT COUNT(*) FROM history_tombstones WHERE url_hash LIKE '%h.test%'", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 0);

        s.set_sync_tracking(false).unwrap();
        let e = s.sync_export(now_ms()).unwrap();
        assert!(e.bookmark_tombstones.is_empty() && e.history_tombstones.is_empty() && e.history_clears.is_empty());
    }

    #[test]
    fn export_caps_history_to_recent_pages() {
        let s = store();
        let now = 200 * 24 * 60 * 60 * 1000_i64;
        for (i, t) in [(0, now - SYNC_HISTORY_MAX_AGE_MS - 1), (1, now - 1000), (2, now)] {
            s.conn
                .execute("INSERT INTO history(url, title, visit_count, last_visit) VALUES(?1, '', 1, ?2)", params![format!("https://{i}.test/"), t])
                .unwrap();
        }
        let e = s.sync_export(now).unwrap();
        assert_eq!(e.visits.iter().map(|v| v.url.as_str()).collect::<Vec<_>>(), ["https://2.test/", "https://1.test/"]);
    }

    #[test]
    fn apply_round_trips_into_another_store() {
        let a = store();
        let f = a.add_folder(None, "Work").unwrap();
        a.add_bookmark(Some(f), "A", "https://a.test/").unwrap();
        a.add_bookmark(None, "B", "https://b.test/").unwrap();
        a.record_visit("https://h.test/", "H").unwrap();
        let e = a.sync_export(now_ms()).unwrap();

        let mut b = store();
        b.sync_apply(&SyncApply {
            bookmarks: Some((e.bookmarks.clone(), vec![])),
            history: Some((e.visits.clone(), vec![], vec![])),
        })
        .unwrap();
        let e2 = b.sync_export(now_ms()).unwrap();
        let mut x = e.bookmarks.clone();
        let mut y = e2.bookmarks.clone();
        x.sort_by(|p, q| p.id.cmp(&q.id));
        y.sort_by(|p, q| p.id.cmp(&q.id));
        assert_eq!(x, y, "same ids, parents, times");
        assert_eq!(e2.visits, e.visits);
        let top = b.list_children(None).unwrap();
        assert_eq!(top.len(), 2);
        let work = top.iter().find(|t| t.is_folder).unwrap();
        assert_eq!(b.list_children(Some(work.id)).unwrap()[0].url.as_deref(), Some("https://a.test/"));

        // Tombstones delete (with descendants) and are kept; applying is silent (no new records).
        b.set_sync_tracking(true).unwrap();
        let wid = x.iter().find(|n| n.folder).unwrap().id.clone();
        b.sync_apply(&SyncApply { bookmarks: Some((vec![], vec![(wid.clone(), 77)])), history: None }).unwrap();
        let e3 = b.sync_export(now_ms()).unwrap();
        assert_eq!(e3.bookmarks.len(), 1);
        // Kept as given (77 is older than the export window, so check the table directly).
        let n: i64 = b.conn.query_row("SELECT COUNT(*) FROM bookmark_tombstones WHERE sync_id=?1 AND deleted=77", params![wid], |r| r.get(0)).unwrap();
        assert_eq!(n, 1);
        let all: i64 = b.conn.query_row("SELECT COUNT(*) FROM bookmark_tombstones", [], |r| r.get(0)).unwrap();
        assert_eq!(all, 1, "the cascade during apply wrote no records");
    }

    #[test]
    fn apply_history_deletions() {
        let mut s = store();
        s.conn.execute("INSERT INTO history(url, title, visit_count, last_visit) VALUES('https://a.test/', 'A', 3, 100)", []).unwrap();
        s.conn.execute("INSERT INTO history(url, title, visit_count, last_visit) VALUES('https://b.test/', 'B', 1, 500)", []).unwrap();
        s.conn.execute("INSERT INTO history(url, title, visit_count, last_visit) VALUES('https://c.test/', 'C', 1, 900)", []).unwrap();
        let visits = vec![SyncVisit { url: "https://a.test/".into(), title: "A new".into(), visit_count: 2, last_visit: 200 }];
        s.sync_apply(&SyncApply {
            bookmarks: None,
            history: Some((visits, vec![(url_hash("https://b.test/"), 600)], vec![HistoryClear { from: 850, to: 950, at: 950 }])),
        })
        .unwrap();
        let rows = s.recent_history(10).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!((rows[0].title.as_str(), rows[0].visit_count, rows[0].last_visit), ("A new", 3, 200));
        // A page visited again after its deletion stays.
        s.conn.execute("INSERT INTO history(url, title, visit_count, last_visit) VALUES('https://b.test/', 'B', 1, 700)", []).unwrap();
        s.sync_apply(&SyncApply { bookmarks: None, history: Some((vec![], vec![(url_hash("https://b.test/"), 600)], vec![])) }).unwrap();
        assert_eq!(s.recent_history(10).unwrap().len(), 2);
    }
}
