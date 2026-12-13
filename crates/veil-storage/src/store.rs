use crate::session::SessionSnapshot;
use rusqlite::{params, Connection, OptionalExtension};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, thiserror::Error)]
pub enum StorageError {
    #[error("sqlite: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("json: {0}")]
    Json(#[from] serde_json::Error),
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("invalid argument: {0}")]
    Invalid(&'static str),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoryEntry {
    pub id: i64,
    pub url: String,
    pub title: String,
    pub visit_count: i64,
    /// Unix milliseconds.
    pub last_visit: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SitePermission {
    /// Serialized origin (`scheme://host[:port]`), as the engine reports it.
    pub origin: String,
    /// Stable permission key chosen by the UI (e.g. "camera", "geolocation").
    pub permission: String,
    /// Remembered decision: `true` = allow, `false` = block. No row = ask.
    pub allow: bool,
    /// Unix milliseconds of the last change.
    pub updated: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bookmark {
    pub id: i64,
    pub parent_id: Option<i64>,
    pub is_folder: bool,
    pub title: String,
    pub url: Option<String>,
    pub position: i64,
    pub created: i64,
}

const SCHEMA_VERSION: i64 = 4;

const MIGRATION_1: &str = "
CREATE TABLE history(
    id INTEGER PRIMARY KEY,
    url TEXT UNIQUE NOT NULL,
    title TEXT,
    visit_count INTEGER NOT NULL DEFAULT 0,
    last_visit INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX idx_history_last_visit ON history(last_visit);
CREATE TABLE bookmarks(
    id INTEGER PRIMARY KEY,
    parent_id INTEGER NULL REFERENCES bookmarks(id) ON DELETE CASCADE,
    is_folder INTEGER NOT NULL DEFAULT 0,
    title TEXT NOT NULL DEFAULT '',
    url TEXT NULL,
    position INTEGER NOT NULL DEFAULT 0,
    created INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX idx_bookmarks_parent ON bookmarks(parent_id, position);
CREATE INDEX idx_bookmarks_url ON bookmarks(url);
CREATE TABLE session(
    id INTEGER PRIMARY KEY CHECK(id=1),
    data TEXT NOT NULL,
    saved INTEGER NOT NULL DEFAULT 0
);
";

pub(crate) fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Only http/https pages are ever recorded in history.
pub(crate) fn is_recordable(url: &str) -> bool {
    match url::Url::parse(url) {
        Ok(u) => matches!(u.scheme(), "http" | "https") && u.host_str().is_some(),
        Err(_) => false,
    }
}

fn escape_like(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if matches!(c, '%' | '_' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

pub struct ProfileStore {
    pub(crate) conn: Connection,
}

/// Remembered per-site permission decisions (spec A8.5 / A9.7). Never written for private
/// contexts: those use an in-memory store.
const MIGRATION_2: &str = "
CREATE TABLE site_permissions(
    origin TEXT NOT NULL,
    permission TEXT NOT NULL,
    allow INTEGER NOT NULL,
    updated INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY(origin, permission)
);
";

impl ProfileStore {
    pub fn open(dir: &Path) -> crate::Result<Self> {
        std::fs::create_dir_all(dir)?;
        let conn = Connection::open(dir.join("veil.db"))?;
        Self::init(conn)
    }

    pub fn open_in_memory() -> crate::Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> crate::Result<Self> {
        // journal_mode returns a row; in-memory DBs report "memory".
        let _mode: String = conn.query_row("PRAGMA journal_mode=WAL", [], |r| r.get(0))?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        let mut s = Self { conn };
        s.migrate()?;
        Ok(s)
    }

    fn migrate(&mut self) -> crate::Result<()> {
        let v: i64 = self.conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if v < 1 {
            let tx = self.conn.transaction()?;
            tx.execute_batch(MIGRATION_1)?;
            tx.pragma_update(None, "user_version", 1)?;
            tx.commit()?;
        }
        if v < 2 {
            let tx = self.conn.transaction()?;
            tx.execute_batch(MIGRATION_2)?;
            tx.pragma_update(None, "user_version", 2)?;
            tx.commit()?;
        }
        if v < 3 {
            let tx = self.conn.transaction()?;
            tx.execute_batch(crate::archive::MIGRATION_3)?;
            tx.pragma_update(None, "user_version", 3)?;
            tx.commit()?;
        }
        if v < 4 {
            let tx = self.conn.transaction()?;
            tx.execute_batch(&crate::sync::migration_4())?;
            tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
            tx.commit()?;
        }
        Ok(())
    }

    pub fn set_site_permission(&mut self, origin: &str, permission: &str, allow: bool) -> crate::Result<()> {
        if origin.is_empty() || permission.is_empty() {
            return Err(StorageError::Invalid("empty origin or permission"));
        }
        self.conn.execute(
            "INSERT INTO site_permissions(origin, permission, allow, updated) VALUES(?1, ?2, ?3, ?4)
             ON CONFLICT(origin, permission) DO UPDATE SET allow = excluded.allow, updated = excluded.updated",
            params![origin, permission, allow, now_ms()],
        )?;
        Ok(())
    }

    /// Forgets one decision, or every decision of `origin` when `permission` is `None`.
    pub fn remove_site_permission(&mut self, origin: &str, permission: Option<&str>) -> crate::Result<()> {
        match permission {
            Some(p) => self.conn.execute("DELETE FROM site_permissions WHERE origin = ?1 AND permission = ?2", params![origin, p])?,
            None => self.conn.execute("DELETE FROM site_permissions WHERE origin = ?1", params![origin])?,
        };
        Ok(())
    }

    pub fn clear_site_permissions(&mut self) -> crate::Result<()> {
        self.conn.execute("DELETE FROM site_permissions", [])?;
        Ok(())
    }

    /// All remembered decisions, ordered by origin then permission.
    pub fn site_permissions(&self) -> crate::Result<Vec<SitePermission>> {
        let mut st = self.conn.prepare(
            "SELECT origin, permission, allow, updated FROM site_permissions ORDER BY origin, permission",
        )?;
        let rows = st.query_map([], |r| {
            Ok(SitePermission { origin: r.get(0)?, permission: r.get(1)?, allow: r.get(2)?, updated: r.get(3)? })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn schema_version(&self) -> crate::Result<i64> {
        Ok(self.conn.query_row("PRAGMA user_version", [], |r| r.get(0))?)
    }

    pub fn journal_mode(&self) -> crate::Result<String> {
        Ok(self.conn.query_row("PRAGMA journal_mode", [], |r| r.get(0))?)
    }

    // ---- history ----

    pub fn record_visit(&self, url: &str, title: &str) -> crate::Result<bool> {
        if !is_recordable(url) {
            return Ok(false);
        }
        self.conn.execute(
            "INSERT INTO history(url, title, visit_count, last_visit) VALUES(?1, ?2, 1, ?3)
             ON CONFLICT(url) DO UPDATE SET
               visit_count = visit_count + 1,
               last_visit = excluded.last_visit,
               title = CASE WHEN excluded.title <> '' THEN excluded.title ELSE title END",
            params![url, title, now_ms()],
        )?;
        Ok(true)
    }

    pub fn update_title(&self, url: &str, title: &str) -> crate::Result<()> {
        self.conn
            .execute("UPDATE history SET title = ?2 WHERE url = ?1", params![url, title])?;
        Ok(())
    }

    fn row_to_entry(r: &rusqlite::Row<'_>) -> rusqlite::Result<HistoryEntry> {
        Ok(HistoryEntry {
            id: r.get(0)?,
            url: r.get(1)?,
            title: r.get::<_, Option<String>>(2)?.unwrap_or_default(),
            visit_count: r.get(3)?,
            last_visit: r.get(4)?,
        })
    }

    /// Case-insensitive (ASCII) substring match on url/title; ranked by visit
    /// count, then recency.
    pub fn search_history(&self, query: &str, limit: usize) -> crate::Result<Vec<HistoryEntry>> {
        let q = query.trim();
        if q.is_empty() {
            return self.recent_history(limit);
        }
        let pat = format!("%{}%", escape_like(q));
        let mut st = self.conn.prepare(
            "SELECT id,url,title,visit_count,last_visit FROM history
             WHERE url LIKE ?1 ESCAPE '\\' OR title LIKE ?1 ESCAPE '\\'
             ORDER BY visit_count DESC, last_visit DESC, id DESC LIMIT ?2",
        )?;
        let rows = st.query_map(params![pat, limit as i64], Self::row_to_entry)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The most visited pages (visit count, then recency): the new tab page's site tiles.
    pub fn most_visited(&self, limit: usize) -> crate::Result<Vec<HistoryEntry>> {
        let mut st = self.conn.prepare(
            "SELECT id,url,title,visit_count,last_visit FROM history
             ORDER BY visit_count DESC, last_visit DESC, id DESC LIMIT ?1",
        )?;
        let rows = st.query_map(params![limit as i64], Self::row_to_entry)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn recent_history(&self, limit: usize) -> crate::Result<Vec<HistoryEntry>> {
        let mut st = self.conn.prepare(
            "SELECT id,url,title,visit_count,last_visit FROM history
             ORDER BY last_visit DESC, id DESC LIMIT ?1",
        )?;
        let rows = st.query_map(params![limit as i64], Self::row_to_entry)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn delete_history_url(&self, url: &str) -> crate::Result<()> {
        let n = self.conn.execute("DELETE FROM history WHERE url = ?1", params![url])?;
        if n > 0 {
            self.note_history_deleted(url)?;
        }
        Ok(())
    }

    /// Clears history and the tab archive (the archive holds URLs too, D-022).
    pub fn clear_history(&self) -> crate::Result<()> {
        self.conn.execute("DELETE FROM history", [])?;
        self.note_history_cleared(0)?;
        self.conn.execute("DELETE FROM archive", [])?;
        Ok(())
    }

    /// Deletes history entries whose last visit is at or after `since_unix_ms`
    /// (`None` = everything). History keeps one row per URL, so a URL visited both
    /// before and after `since` is removed (its last visit is in the range).
    pub fn clear_history_since(&self, since_unix_ms: Option<i64>) -> crate::Result<()> {
        match since_unix_ms {
            None => self.clear_history(),
            Some(t) => {
                self.conn.execute("DELETE FROM history WHERE last_visit >= ?1", params![t])?;
                self.note_history_cleared(t)?;
                // Archived tabs count by the time they were archived.
                self.conn.execute("DELETE FROM archive WHERE archived_ms >= ?1", params![t])?;
                Ok(())
            }
        }
    }

    // ---- bookmarks ----

    fn next_position(&self, parent: Option<i64>) -> crate::Result<i64> {
        Ok(self.conn.query_row(
            "SELECT COALESCE(MAX(position)+1, 0) FROM bookmarks WHERE parent_id IS ?1",
            params![parent],
            |r| r.get(0),
        )?)
    }

    pub fn add_bookmark(&self, parent: Option<i64>, title: &str, url: &str) -> crate::Result<i64> {
        if url.is_empty() {
            return Err(StorageError::Invalid("empty bookmark url"));
        }
        let pos = self.next_position(parent)?;
        self.conn.execute(
            "INSERT INTO bookmarks(parent_id,is_folder,title,url,position,created) VALUES(?1,0,?2,?3,?4,?5)",
            params![parent, title, url, pos, now_ms()],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Renames a bookmark or folder. `url` replaces the URL of a bookmark; a folder
    /// never gets a url (the argument is ignored for folders).
    pub fn update_bookmark(&self, id: i64, title: &str, url: Option<&str>) -> crate::Result<()> {
        let is_folder: i64 = self
            .conn
            .query_row("SELECT is_folder FROM bookmarks WHERE id=?1", params![id], |r| r.get(0))
            .map_err(|_| StorageError::Invalid("no such bookmark"))?;
        match (is_folder != 0, url) {
            (false, Some(u)) => {
                if u.is_empty() {
                    return Err(StorageError::Invalid("empty bookmark url"));
                }
                self.conn.execute(
                    "UPDATE bookmarks SET title=?2, url=?3 WHERE id=?1",
                    params![id, title, u],
                )?;
            }
            _ => {
                self.conn.execute("UPDATE bookmarks SET title=?2 WHERE id=?1", params![id, title])?;
            }
        }
        Ok(())
    }

    /// Moves a bookmark/folder under `new_parent` at `position` (clamped), keeping
    /// sibling positions dense (0..n) in both the old and new parent.
    pub fn move_bookmark(&mut self, id: i64, new_parent: Option<i64>, position: i64) -> crate::Result<()> {
        let tx = self.conn.transaction()?;
        let old_parent: Option<i64> = tx
            .query_row("SELECT parent_id FROM bookmarks WHERE id=?1", params![id], |r| r.get(0))
            .map_err(|_| StorageError::Invalid("no such bookmark"))?;
        if let Some(np) = new_parent {
            let folder: i64 = tx
                .query_row("SELECT is_folder FROM bookmarks WHERE id=?1", params![np], |r| r.get(0))
                .map_err(|_| StorageError::Invalid("no such parent"))?;
            if folder == 0 {
                return Err(StorageError::Invalid("parent is not a folder"));
            }
            // Walk up from the target; meeting `id` means a cycle.
            let mut cur = Some(np);
            while let Some(c) = cur {
                if c == id {
                    return Err(StorageError::Invalid("cannot move a folder into itself"));
                }
                cur = tx.query_row("SELECT parent_id FROM bookmarks WHERE id=?1", params![c], |r| r.get(0))?;
            }
        }
        let siblings = |parent: Option<i64>| -> crate::Result<Vec<i64>> {
            let mut st = tx.prepare(
                "SELECT id FROM bookmarks WHERE parent_id IS ?1 ORDER BY position, id",
            )?;
            let v = st.query_map(params![parent], |r| r.get(0))?.collect::<rusqlite::Result<Vec<i64>>>()?;
            Ok(v)
        };
        let mut dest: Vec<i64> = siblings(new_parent)?;
        dest.retain(|x| *x != id);
        let pos = position.clamp(0, dest.len() as i64) as usize;
        dest.insert(pos, id);
        tx.execute("UPDATE bookmarks SET parent_id=?2 WHERE id=?1", params![id, new_parent])?;
        for (i, b) in dest.iter().enumerate() {
            tx.execute("UPDATE bookmarks SET position=?2 WHERE id=?1", params![b, i as i64])?;
        }
        if old_parent != new_parent {
            for (i, b) in siblings(old_parent)?.iter().enumerate() {
                tx.execute("UPDATE bookmarks SET position=?2 WHERE id=?1", params![b, i as i64])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn add_folder(&self, parent: Option<i64>, title: &str) -> crate::Result<i64> {
        let pos = self.next_position(parent)?;
        self.conn.execute(
            "INSERT INTO bookmarks(parent_id,is_folder,title,url,position,created) VALUES(?1,1,?2,NULL,?3,?4)",
            params![parent, title, pos, now_ms()],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn list_children(&self, parent: Option<i64>) -> crate::Result<Vec<Bookmark>> {
        let mut st = self.conn.prepare(
            "SELECT id,parent_id,is_folder,title,url,position,created FROM bookmarks
             WHERE parent_id IS ?1 ORDER BY position, id",
        )?;
        let rows = st.query_map(params![parent], |r| {
            Ok(Bookmark {
                id: r.get(0)?,
                parent_id: r.get(1)?,
                is_folder: r.get::<_, i64>(2)? != 0,
                title: r.get(3)?,
                url: r.get(4)?,
                position: r.get(5)?,
                created: r.get(6)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Removes a bookmark (and, for folders, all descendants via cascade).
    pub fn remove(&self, id: i64) -> crate::Result<()> {
        self.conn.execute("DELETE FROM bookmarks WHERE id = ?1", params![id])?;
        Ok(())
    }

    /// Removes every non-folder bookmark with this exact URL.
    pub fn remove_bookmark_url(&self, url: &str) -> crate::Result<()> {
        self.conn.execute("DELETE FROM bookmarks WHERE is_folder=0 AND url = ?1", params![url])?;
        Ok(())
    }

    pub fn is_bookmarked(&self, url: &str) -> crate::Result<bool> {
        let n: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM bookmarks WHERE is_folder=0 AND url = ?1",
            params![url],
            |r| r.get(0),
        )?;
        Ok(n > 0)
    }

    // ---- import (D-020) ----

    /// Writes an import batch in ONE transaction (all or nothing). Bookmarks go into a
    /// top-level folder titled `folder_title` (reused when it already exists, so a repeated
    /// import skips what is there); subfolders are recreated; a URL already present in the
    /// same target folder is skipped. History keeps one row per URL: a new URL is inserted
    /// with its original time and count, an existing one keeps the later `last_visit` and
    /// gets the counts added (not counted in the report). Non-http(s) URLs are ignored.
    pub fn import_batch(&mut self, batch: &crate::ImportBatch) -> crate::Result<crate::ImportReport> {
        let tx = self.conn.transaction()?;
        let mut report = crate::ImportReport::default();
        let now = now_ms();

        fn find_folder(tx: &rusqlite::Transaction<'_>, parent: Option<i64>, title: &str) -> rusqlite::Result<Option<i64>> {
            tx.query_row(
                "SELECT id FROM bookmarks WHERE parent_id IS ?1 AND is_folder=1 AND title=?2 ORDER BY id LIMIT 1",
                params![parent, title],
                |r| r.get(0),
            )
            .optional()
        }
        fn folder(tx: &rusqlite::Transaction<'_>, parent: Option<i64>, title: &str, now: i64) -> rusqlite::Result<i64> {
            if let Some(id) = find_folder(tx, parent, title)? {
                return Ok(id);
            }
            let pos: i64 = tx.query_row(
                "SELECT COALESCE(MAX(position)+1, 0) FROM bookmarks WHERE parent_id IS ?1",
                params![parent],
                |r| r.get(0),
            )?;
            tx.execute(
                "INSERT INTO bookmarks(parent_id,is_folder,title,url,position,created) VALUES(?1,1,?2,NULL,?3,?4)",
                params![parent, title, pos, now],
            )?;
            Ok(tx.last_insert_rowid())
        }

        let mut root: Option<i64> = None;
        for b in &batch.bookmarks {
            if !is_recordable(&b.url) {
                continue;
            }
            let top = match root {
                Some(r) => r,
                None => {
                    let r = folder(&tx, None, &batch.folder_title, now)?;
                    root = Some(r);
                    r
                }
            };
            let mut parent = top;
            for f in &b.folders {
                parent = folder(&tx, Some(parent), f, now)?;
            }
            let exists: i64 = tx.query_row(
                "SELECT COUNT(*) FROM bookmarks WHERE parent_id=?1 AND is_folder=0 AND url=?2",
                params![parent, b.url],
                |r| r.get(0),
            )?;
            if exists > 0 {
                continue;
            }
            let pos: i64 = tx.query_row(
                "SELECT COALESCE(MAX(position)+1, 0) FROM bookmarks WHERE parent_id=?1",
                params![parent],
                |r| r.get(0),
            )?;
            tx.execute(
                "INSERT INTO bookmarks(parent_id,is_folder,title,url,position,created) VALUES(?1,0,?2,?3,?4,?5)",
                params![parent, b.title, b.url, pos, now],
            )?;
            report.bookmarks += 1;
        }

        for v in &batch.visits {
            if !is_recordable(&v.url) {
                continue;
            }
            let count = i64::from(v.visit_count.max(1));
            let existed: bool = tx
                .query_row("SELECT 1 FROM history WHERE url=?1", params![v.url], |_| Ok(()))
                .optional()?
                .is_some();
            tx.execute(
                "INSERT INTO history(url, title, visit_count, last_visit) VALUES(?1, ?2, ?3, ?4)
                 ON CONFLICT(url) DO UPDATE SET
                   visit_count = visit_count + excluded.visit_count,
                   last_visit = MAX(last_visit, excluded.last_visit),
                   title = CASE WHEN COALESCE(title,'') = '' THEN excluded.title ELSE title END",
                params![v.url, v.title, count, v.last_visit_unix_ms.max(0)],
            )?;
            if !existed {
                report.visits += 1;
            }
        }
        tx.commit()?;
        Ok(report)
    }

    // ---- session ----

    pub fn save_session(&mut self, s: &SessionSnapshot) -> crate::Result<()> {
        let data = serde_json::to_string(s)?;
        let tx = self.conn.transaction()?;
        tx.execute(
            "INSERT INTO session(id,data,saved) VALUES(1,?1,?2)
             ON CONFLICT(id) DO UPDATE SET data=excluded.data, saved=excluded.saved",
            params![data, now_ms()],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Returns `None` when no session is stored or it cannot be parsed.
    pub fn load_session(&self) -> crate::Result<Option<SessionSnapshot>> {
        let data: Option<String> = self
            .conn
            .query_row("SELECT data FROM session WHERE id=1", [], |r| r.get(0))
            .optional()?;
        Ok(data.and_then(|d| match serde_json::from_str(&d) {
            Ok(s) => Some(s),
            Err(e) => {
                tracing::warn!("stored session unreadable: {e}");
                None
            }
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::{TabSnapshot, WindowSnapshot};

    #[test]
    fn site_permissions_roundtrip() {
        let mut s = ProfileStore::open_in_memory().unwrap();
        s.set_site_permission("https://a.test", "camera", true).unwrap();
        s.set_site_permission("https://a.test", "geolocation", false).unwrap();
        s.set_site_permission("https://b.test", "camera", false).unwrap();
        s.set_site_permission("https://a.test", "camera", false).unwrap(); // replaces
        let all = s.site_permissions().unwrap();
        assert_eq!(all.len(), 3);
        assert!(!all[0].allow && all[0].permission == "camera" && all[0].origin == "https://a.test");
        s.remove_site_permission("https://a.test", Some("camera")).unwrap();
        assert_eq!(s.site_permissions().unwrap().len(), 2);
        s.remove_site_permission("https://a.test", None).unwrap();
        assert_eq!(s.site_permissions().unwrap().len(), 1);
        assert!(s.set_site_permission("", "camera", true).is_err());
        s.clear_site_permissions().unwrap();
        assert!(s.site_permissions().unwrap().is_empty());
    }

    #[test]
    fn migrates_from_empty() {
        let s = ProfileStore::open_in_memory().unwrap();
        assert_eq!(s.schema_version().unwrap(), SCHEMA_VERSION);
        // idempotent
        let dir = tempfile::tempdir().unwrap();
        drop(ProfileStore::open(dir.path()).unwrap());
        let s = ProfileStore::open(dir.path()).unwrap();
        assert_eq!(s.schema_version().unwrap(), SCHEMA_VERSION);
    }

    #[test]
    fn most_visited_ranks_by_count_then_recency() {
        let s = ProfileStore::open_in_memory().unwrap();
        for (url, n, t) in [("https://a.com/", 2_i64, 10_i64), ("https://b.com/", 5, 5), ("https://c.com/", 2, 20)] {
            s.conn
                .execute(
                    "INSERT INTO history(url, title, visit_count, last_visit) VALUES(?1, '', ?2, ?3)",
                    params![url, n, t],
                )
                .unwrap();
        }
        let urls: Vec<String> = s.most_visited(2).unwrap().into_iter().map(|e| e.url).collect();
        assert_eq!(urls, vec!["https://b.com/".to_string(), "https://c.com/".to_string()]);
    }

    #[test]
    fn wal_enabled_on_disk() {
        let dir = tempfile::tempdir().unwrap();
        let s = ProfileStore::open(dir.path()).unwrap();
        assert_eq!(s.journal_mode().unwrap().to_lowercase(), "wal");
    }

    #[test]
    fn clear_history_since_keeps_older_rows() {
        let s = ProfileStore::open_in_memory().unwrap();
        for (url, t) in [("https://old.com/", 1_000_i64), ("https://edge.com/", 2_000), ("https://new.com/", 3_000)] {
            s.conn
                .execute(
                    "INSERT INTO history(url, title, visit_count, last_visit) VALUES(?1, '', 1, ?2)",
                    params![url, t],
                )
                .unwrap();
        }
        s.clear_history_since(Some(2_000)).unwrap();
        let left: Vec<String> = s.recent_history(10).unwrap().into_iter().map(|e| e.url).collect();
        assert_eq!(left, vec!["https://old.com/".to_string()]);
        s.clear_history_since(None).unwrap();
        assert!(s.recent_history(10).unwrap().is_empty());
    }

    #[test]
    fn history_ranking() {
        let s = ProfileStore::open_in_memory().unwrap();
        s.record_visit("https://a.com/", "A").unwrap();
        s.record_visit("https://b.com/", "B").unwrap();
        s.record_visit("https://b.com/", "").unwrap();
        s.record_visit("https://b.com/", "").unwrap();
        let r = s.search_history("com", 10).unwrap();
        assert_eq!(r[0].url, "https://b.com/");
        assert_eq!(r[0].visit_count, 3);
        assert_eq!(r[0].title, "B");
        assert_eq!(r[1].url, "https://a.com/");
        assert_eq!(s.search_history("com", 1).unwrap().len(), 1);
        s.update_title("https://a.com/", "Alpha").unwrap();
        assert_eq!(s.search_history("alph", 5).unwrap()[0].url, "https://a.com/");
        s.delete_history_url("https://a.com/").unwrap();
        assert_eq!(s.recent_history(10).unwrap().len(), 1);
        s.clear_history().unwrap();
        assert!(s.recent_history(10).unwrap().is_empty());
    }

    #[test]
    fn like_escaping() {
        let s = ProfileStore::open_in_memory().unwrap();
        s.record_visit("https://x.com/100%25", "pct").unwrap();
        s.record_visit("https://x.com/a_b", "under").unwrap();
        s.record_visit("https://x.com/aXb", "other").unwrap();
        assert_eq!(s.search_history("%", 10).unwrap().len(), 1);
        let r = s.search_history("a_b", 10).unwrap();
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].url, "https://x.com/a_b");
        assert!(s.search_history("\\", 10).unwrap().is_empty());
    }

    #[test]
    fn non_http_not_recorded() {
        let s = ProfileStore::open_in_memory().unwrap();
        for u in ["about:blank", "file:///C:/x", "data:text/html,x", "view-source:https://a.com/", "javascript:1", "garbage"] {
            assert!(!s.record_visit(u, "t").unwrap(), "{u}");
        }
        assert!(s.recent_history(10).unwrap().is_empty());
        assert!(s.record_visit("http://a.com/", "t").unwrap());
    }

    #[test]
    fn session_round_trip() {
        let mut s = ProfileStore::open_in_memory().unwrap();
        assert!(s.load_session().unwrap().is_none());
        let snap = SessionSnapshot::new(vec![WindowSnapshot {
            tabs: vec![TabSnapshot { url: "https://a.com/".into(), title: "A".into(), pinned: true, ..Default::default() }],
            ..Default::default()
        }]);
        s.save_session(&snap).unwrap();
        s.save_session(&snap).unwrap();
        assert_eq!(s.load_session().unwrap().unwrap(), snap);
    }

    #[test]
    fn bookmarks_and_cascade() {
        let s = ProfileStore::open_in_memory().unwrap();
        let f = s.add_folder(None, "F").unwrap();
        let b = s.add_bookmark(Some(f), "A", "https://a.com/").unwrap();
        s.add_bookmark(None, "B", "https://b.com/").unwrap();
        assert!(s.is_bookmarked("https://a.com/").unwrap());
        assert_eq!(s.list_children(None).unwrap().len(), 2);
        assert_eq!(s.list_children(Some(f)).unwrap()[0].id, b);
        s.remove(f).unwrap();
        assert!(!s.is_bookmarked("https://a.com/").unwrap());
        assert!(s.is_bookmarked("https://b.com/").unwrap());
    }

    #[test]
    fn bookmark_update_and_move() {
        let mut s = ProfileStore::open_in_memory().unwrap();
        let f = s.add_folder(None, "F").unwrap();
        let g = s.add_folder(Some(f), "G").unwrap();
        let a = s.add_bookmark(None, "A", "https://a/").unwrap();
        let b = s.add_bookmark(None, "B", "https://b/").unwrap();
        let c = s.add_bookmark(None, "C", "https://c/").unwrap();
        s.update_bookmark(a, "A2", Some("https://a2/")).unwrap();
        s.update_bookmark(f, "F2", Some("https://evil/")).unwrap();
        let root = s.list_children(None).unwrap();
        assert_eq!(root[1].title, "A2");
        assert_eq!(root[1].url.as_deref(), Some("https://a2/"));
        assert_eq!(root[0].title, "F2");
        assert!(root[0].url.is_none());
        // cycles rejected
        assert!(matches!(s.move_bookmark(f, Some(f), 0), Err(StorageError::Invalid(_))));
        assert!(matches!(s.move_bookmark(f, Some(g), 0), Err(StorageError::Invalid(_))));
        // move c to front of root: dense positions
        s.move_bookmark(c, None, 0).unwrap();
        let ids: Vec<_> = s.list_children(None).unwrap().iter().map(|x| (x.id, x.position)).collect();
        assert_eq!(ids, vec![(c, 0), (f, 1), (a, 2), (b, 3)]);
        // move a into folder; root closes the gap
        s.move_bookmark(a, Some(f), 0).unwrap();
        let ids: Vec<_> = s.list_children(None).unwrap().iter().map(|x| (x.id, x.position)).collect();
        assert_eq!(ids, vec![(c, 0), (f, 1), (b, 2)]);
        let kids: Vec<_> = s.list_children(Some(f)).unwrap().iter().map(|x| (x.id, x.position)).collect();
        assert_eq!(kids, vec![(a, 0), (g, 1)]);
    }
}
