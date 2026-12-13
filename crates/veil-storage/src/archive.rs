//! Tab archive (D-022, PRD TAB-02/07): unpinned tabs that were not selected for a while.
//!
//! Search is a case-insensitive (Unicode lower-casing done in Rust) substring match over a
//! `haystack` column (`lower(title) + ' ' + lower(url)`); every whitespace-separated word of
//! the query must occur (AND). SQLite's FTS5 is not needed at this size: 10,000 rows scan in
//! a few milliseconds. The archive holds URLs, so it is wiped together with history.
//! Private contexts never reach storage (no archive for them, enforced by the tab model).

use crate::store::{now_ms, ProfileStore};
use rusqlite::params;

/// Maximum rows kept; the oldest (by `archived_ms`) are pruned on insert.
pub const ARCHIVE_CAP: usize = 10_000;

pub(crate) const MIGRATION_3: &str = "
CREATE TABLE archive(
    id INTEGER PRIMARY KEY,
    url TEXT NOT NULL,
    title TEXT NOT NULL DEFAULT '',
    space INTEGER NOT NULL DEFAULT 0,
    archived_ms INTEGER NOT NULL DEFAULT 0,
    last_active_ms INTEGER NOT NULL DEFAULT 0,
    haystack TEXT NOT NULL DEFAULT ''
);
CREATE INDEX idx_archive_time ON archive(archived_ms DESC, id DESC);
";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ArchivedTab {
    /// Row id; ignored (0) when inserting.
    pub id: i64,
    pub url: String,
    pub title: String,
    /// Space id the tab belonged to.
    pub space: u32,
    /// Unix ms.
    pub archived_ms: i64,
    /// Unix ms of the last selection before archiving.
    pub last_active_ms: i64,
}

fn haystack(title: &str, url: &str) -> String {
    format!("{} {}", title.to_lowercase(), url.to_lowercase())
}

impl ProfileStore {
    /// Adds tabs to the archive (one transaction) and prunes to [`ARCHIVE_CAP`].
    pub fn archive_tabs(&mut self, tabs: &[ArchivedTab]) -> crate::Result<()> {
        if tabs.is_empty() {
            return Ok(());
        }
        let tx = self.conn.transaction()?;
        {
            let mut st = tx.prepare(
                "INSERT INTO archive(url,title,space,archived_ms,last_active_ms,haystack) VALUES(?1,?2,?3,?4,?5,?6)",
            )?;
            for t in tabs {
                if t.url.is_empty() {
                    continue;
                }
                let archived = if t.archived_ms > 0 { t.archived_ms } else { now_ms() };
                st.execute(params![t.url, t.title, t.space, archived, t.last_active_ms, haystack(&t.title, &t.url)])?;
            }
        }
        tx.execute(
            "DELETE FROM archive WHERE id NOT IN
               (SELECT id FROM archive ORDER BY archived_ms DESC, id DESC LIMIT ?1)",
            params![ARCHIVE_CAP as i64],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Newest first. Empty query = newest entries. Every word must match title or URL.
    pub fn search_archive(&self, query: &str, limit: usize) -> crate::Result<Vec<ArchivedTab>> {
        let words: Vec<String> = query.split_whitespace().take(8).map(str::to_lowercase).collect();
        let mut sql = String::from("SELECT id,url,title,space,archived_ms,last_active_ms FROM archive");
        for i in 0..words.len() {
            sql.push_str(if i == 0 { " WHERE " } else { " AND " });
            sql.push_str(&format!("instr(haystack, ?{}) > 0", i + 1));
        }
        sql.push_str(&format!(" ORDER BY archived_ms DESC, id DESC LIMIT ?{}", words.len() + 1));
        let mut args: Vec<rusqlite::types::Value> = words.into_iter().map(Into::into).collect();
        args.push((limit as i64).into());
        let mut st = self.conn.prepare(&sql)?;
        let rows = st.query_map(rusqlite::params_from_iter(args), row_to_tab)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Removes and returns an entry (restore).
    pub fn take_archived(&mut self, id: i64) -> crate::Result<Option<ArchivedTab>> {
        let tx = self.conn.transaction()?;
        let found = {
            let mut st = tx.prepare("SELECT id,url,title,space,archived_ms,last_active_ms FROM archive WHERE id=?1")?;
            let mut rows = st.query_map(params![id], row_to_tab)?;
            rows.next().transpose()?
        };
        if found.is_some() {
            tx.execute("DELETE FROM archive WHERE id=?1", params![id])?;
        }
        tx.commit()?;
        Ok(found)
    }

    pub fn delete_archived(&mut self, ids: &[i64]) -> crate::Result<()> {
        let tx = self.conn.transaction()?;
        for id in ids {
            tx.execute("DELETE FROM archive WHERE id=?1", params![id])?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn clear_archive(&self) -> crate::Result<()> {
        self.conn.execute("DELETE FROM archive", [])?;
        Ok(())
    }

    pub fn archive_len(&self) -> crate::Result<usize> {
        let n: i64 = self.conn.query_row("SELECT COUNT(*) FROM archive", [], |r| r.get(0))?;
        Ok(n as usize)
    }
}

fn row_to_tab(r: &rusqlite::Row<'_>) -> rusqlite::Result<ArchivedTab> {
    Ok(ArchivedTab {
        id: r.get(0)?,
        url: r.get(1)?,
        title: r.get(2)?,
        space: r.get::<_, i64>(3)? as u32,
        archived_ms: r.get(4)?,
        last_active_ms: r.get(5)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    fn tab(url: &str, title: &str, archived: i64) -> ArchivedTab {
        ArchivedTab { id: 0, url: url.into(), title: title.into(), space: 1, archived_ms: archived, last_active_ms: archived - 10 }
    }

    #[test]
    fn insert_search_newest_first() {
        let mut s = ProfileStore::open_in_memory().unwrap();
        s.archive_tabs(&[
            tab("https://rust-lang.org/", "Rust Language", 1_000),
            tab("https://example.com/Docs", "Ünïcode Page", 3_000),
            tab("https://other.net/", "Rusty things", 2_000),
        ])
        .unwrap();
        let all = s.search_archive("", 10).unwrap();
        assert_eq!(all.iter().map(|t| t.archived_ms).collect::<Vec<_>>(), vec![3_000, 2_000, 1_000]);
        let r = s.search_archive("RUST", 10).unwrap();
        assert_eq!(r.iter().map(|t| t.archived_ms).collect::<Vec<_>>(), vec![2_000, 1_000]);
        assert_eq!(s.search_archive("docs ünï", 10).unwrap().len(), 1); // AND of words, unicode, URL case
        assert!(s.search_archive("rust zzz", 10).unwrap().is_empty());
        assert_eq!(s.search_archive("", 2).unwrap().len(), 2);
        // wildcard characters are literals
        assert!(s.search_archive("%", 10).unwrap().is_empty());
        assert_eq!(all[0].space, 1);
        assert_eq!(all[0].last_active_ms, 2_990);
    }

    #[test]
    fn upgrades_a_v2_database() {
        let dir = tempfile::tempdir().unwrap();
        {
            let c = rusqlite::Connection::open(dir.path().join("veil.db")).unwrap();
            c.execute_batch("CREATE TABLE history(id INTEGER PRIMARY KEY, url TEXT UNIQUE NOT NULL, title TEXT, visit_count INTEGER NOT NULL DEFAULT 0, last_visit INTEGER NOT NULL DEFAULT 0);
                CREATE TABLE bookmarks(id INTEGER PRIMARY KEY, parent_id INTEGER NULL, is_folder INTEGER NOT NULL DEFAULT 0, title TEXT NOT NULL DEFAULT '', url TEXT NULL, position INTEGER NOT NULL DEFAULT 0, created INTEGER NOT NULL DEFAULT 0);
                CREATE TABLE session(id INTEGER PRIMARY KEY CHECK(id=1), data TEXT NOT NULL, saved INTEGER NOT NULL DEFAULT 0);
                CREATE TABLE site_permissions(origin TEXT NOT NULL, permission TEXT NOT NULL, allow INTEGER NOT NULL, updated INTEGER NOT NULL DEFAULT 0, PRIMARY KEY(origin, permission));
                PRAGMA user_version = 2;").unwrap();
        }
        let mut s = ProfileStore::open(dir.path()).unwrap();
        assert_eq!(s.schema_version().unwrap(), 4);
        s.archive_tabs(&[tab("https://a/", "A", 1)]).unwrap();
        assert_eq!(s.archive_len().unwrap(), 1);
    }

    #[test]
    fn take_removes_and_delete_clear() {
        let mut s = ProfileStore::open_in_memory().unwrap();
        s.archive_tabs(&[tab("https://a/", "A", 1), tab("https://b/", "B", 2), tab("https://c/", "C", 3)]).unwrap();
        let all = s.search_archive("", 10).unwrap();
        let b = all.iter().find(|t| t.title == "B").unwrap().id;
        let got = s.take_archived(b).unwrap().unwrap();
        assert_eq!(got.url, "https://b/");
        assert!(s.take_archived(b).unwrap().is_none());
        assert_eq!(s.archive_len().unwrap(), 2);
        s.delete_archived(&[all[0].id, 9_999]).unwrap();
        assert_eq!(s.archive_len().unwrap(), 1);
        s.clear_archive().unwrap();
        assert_eq!(s.archive_len().unwrap(), 0);
    }

    #[test]
    fn prunes_oldest_over_cap() {
        let mut s = ProfileStore::open_in_memory().unwrap();
        let batch: Vec<_> = (1..=(ARCHIVE_CAP as i64 + 5)).map(|i| tab(&format!("https://x/{i}"), "t", i)).collect();
        s.archive_tabs(&batch).unwrap();
        assert_eq!(s.archive_len().unwrap(), ARCHIVE_CAP);
        let oldest = s.search_archive("", ARCHIVE_CAP).unwrap().pop().unwrap();
        assert_eq!(oldest.archived_ms, 6);
    }

    #[test]
    fn clearing_history_clears_archive() {
        let mut s = ProfileStore::open_in_memory().unwrap();
        s.archive_tabs(&[tab("https://a/", "A", 1_000), tab("https://b/", "B", 5_000)]).unwrap();
        s.clear_history_since(Some(2_000)).unwrap();
        assert_eq!(s.archive_len().unwrap(), 1);
        s.archive_tabs(&[tab("https://c/", "C", 6_000)]).unwrap();
        s.clear_history().unwrap();
        assert_eq!(s.archive_len().unwrap(), 0);
    }

    #[test]
    fn empty_url_skipped_and_missing_time_defaults() {
        let mut s = ProfileStore::open_in_memory().unwrap();
        s.archive_tabs(&[tab("", "x", 1), ArchivedTab { url: "https://a/".into(), ..Default::default() }]).unwrap();
        let r = s.search_archive("", 10).unwrap();
        assert_eq!(r.len(), 1);
        assert!(r[0].archived_ms > 1_600_000_000_000);
    }

    #[test]
    fn search_10k_rows_is_fast() {
        let mut s = ProfileStore::open_in_memory().unwrap();
        let batch: Vec<_> = (1..=ARCHIVE_CAP as i64)
            .map(|i| tab(&format!("https://site{}.example.com/path/{i}/article-about-things", i % 97), &format!("Article number {i} about topic {}", i % 13), i))
            .collect();
        s.archive_tabs(&batch).unwrap();
        let t = Instant::now();
        let r = s.search_archive("topic 7 article", 50).unwrap();
        let took = t.elapsed();
        assert_eq!(r.len(), 50);
        // Requirement is < 100 ms; debug builds get a generous bound (release is a few ms).
        let bound = if cfg!(debug_assertions) { 1_000 } else { 100 };
        assert!(took.as_millis() < bound, "search took {took:?}");
        println!("archive search over {ARCHIVE_CAP} rows: {took:?}");
    }
}
