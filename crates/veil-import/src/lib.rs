//! Import from other browsers (D-020). Reads local profile files only, never the network,
//! never passwords, cookies or payment data. The source files are never modified: databases
//! are copied to a temp dir first (and the copy is deleted afterwards).

mod chromium;
mod detect;
mod firefox;

use std::path::{Path, PathBuf};

pub use veil_storage::{ImportBatch, ImportReport};
use veil_storage::{ImportedBookmark, ImportedVisit};

/// Most recent history entries imported per profile.
pub const HISTORY_CAP: usize = 20_000;

/// Browsers VEIL can read from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BrowserKind {
    Chrome,
    Edge,
    Brave,
    Vivaldi,
    Opera,
    Firefox,
}

impl BrowserKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Chrome => "Google Chrome",
            Self::Edge => "Microsoft Edge",
            Self::Brave => "Brave",
            Self::Vivaldi => "Vivaldi",
            Self::Opera => "Opera",
            Self::Firefox => "Firefox",
        }
    }
}

/// One profile of an installed browser that has something to import.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceProfile {
    pub browser: BrowserKind,
    /// The browser's own display name for the profile ("Default", "Work", ...).
    pub name: String,
    pub path: PathBuf,
    pub has_bookmarks: bool,
    pub has_history: bool,
}

/// What to import.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ImportItems {
    pub bookmarks: bool,
    pub history: bool,
}

#[derive(Debug, thiserror::Error)]
pub enum ImportError {
    /// The source browser holds an exclusive lock (it is running) and no copy could be read.
    #[error("{0} is running; close it and try again")]
    Locked(&'static str),
    #[error("nothing to import")]
    Empty,
    #[error("could not read the profile: {0}")]
    Read(String),
}

/// Installed browser profiles with importable data (fast: file existence checks only).
pub fn detect() -> Vec<SourceProfile> {
    detect::detect_in(
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from).as_deref(),
        std::env::var_os("APPDATA").map(PathBuf::from).as_deref(),
    )
}

/// Reads the selected items. Blocking (file I/O, SQLite): call off the UI thread.
pub fn read(profile: &SourceProfile, items: ImportItems) -> Result<ImportBatch, ImportError> {
    let multi = detect().iter().filter(|p| p.browser == profile.browser).count() > 1;
    read_impl(profile, items, multi)
}

fn read_impl(profile: &SourceProfile, items: ImportItems, multi: bool) -> Result<ImportBatch, ImportError> {
    let mut folder_title = format!("Imported from {}", profile.browser.label());
    if multi {
        folder_title.push_str(&format!(" ({})", profile.name));
    }
    let mut batch = ImportBatch { folder_title, ..Default::default() };
    let firefox = profile.browser == BrowserKind::Firefox;
    if items.bookmarks && profile.has_bookmarks {
        batch.bookmarks = if firefox { firefox::bookmarks(profile)? } else { chromium::bookmarks(profile)? };
    }
    if items.history && profile.has_history {
        batch.visits = if firefox { firefox::history(profile)? } else { chromium::history(profile)? };
    }
    if batch.bookmarks.is_empty() && batch.visits.is_empty() {
        return Err(ImportError::Empty);
    }
    Ok(batch)
}

pub(crate) fn is_http(url: &str) -> bool {
    let l = url.get(..8).unwrap_or(url).to_ascii_lowercase();
    l.starts_with("http://") || l.starts_with("https://")
}

/// Copies `src` (and its `-wal`) into a temp dir, opens the copy and runs `f`. The temp dir
/// (and with it the copy) is deleted afterwards. A failing copy means the file is locked.
pub(crate) fn with_db_copy<T>(
    src: &Path,
    browser: BrowserKind,
    f: impl FnOnce(&rusqlite::Connection) -> rusqlite::Result<T>,
) -> Result<T, ImportError> {
    let locked = || ImportError::Locked(browser.label());
    let dir = tempfile::tempdir().map_err(|e| ImportError::Read(e.to_string()))?;
    let name = src.file_name().ok_or_else(|| ImportError::Read("bad path".into()))?;
    let dst = dir.path().join(name);
    std::fs::copy(src, &dst).map_err(|_| locked())?;
    let mut wal_src = src.as_os_str().to_owned();
    wal_src.push("-wal");
    let wal_src = PathBuf::from(wal_src);
    if wal_src.exists() {
        let mut wal_dst = dst.as_os_str().to_owned();
        wal_dst.push("-wal");
        std::fs::copy(&wal_src, PathBuf::from(wal_dst)).map_err(|_| locked())?;
    }
    let conn = rusqlite::Connection::open_with_flags(&dst, rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE)
        .map_err(|e| ImportError::Read(e.to_string()))?;
    let out = f(&conn).map_err(|e| {
        let msg = e.to_string();
        if msg.contains("locked") || msg.contains("busy") {
            locked()
        } else {
            ImportError::Read(msg)
        }
    });
    drop(conn);
    out
}

pub(crate) fn bookmark(folders: &[String], title: &str, url: &str) -> ImportedBookmark {
    ImportedBookmark { folders: folders.to_vec(), title: title.to_string(), url: url.to_string() }
}

pub(crate) fn visit(url: String, title: Option<String>, ms: i64, count: i64) -> ImportedVisit {
    ImportedVisit {
        url,
        title: title.unwrap_or_default(),
        last_visit_unix_ms: ms.max(0),
        visit_count: u32::try_from(count.max(1)).unwrap_or(u32::MAX),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::Connection;

    fn profile(browser: BrowserKind, path: &Path) -> SourceProfile {
        SourceProfile { browser, name: "Default".into(), path: path.to_path_buf(), has_bookmarks: true, has_history: true }
    }
    const ALL: ImportItems = ImportItems { bookmarks: true, history: true };

    #[test]
    fn chromium_bookmarks_and_history() {
        let t = tempfile::tempdir().unwrap();
        std::fs::write(
            t.path().join("Bookmarks"),
            r#"{"roots":{
              "bookmark_bar":{"type":"folder","name":"Bookmarks bar","children":[
                {"type":"url","name":"A","url":"https://a.test/"},
                {"type":"folder","name":"Dev","children":[
                  {"type":"url","name":"B","url":"http://b.test/x"},
                  {"type":"folder","name":"Deep","children":[{"type":"url","name":"C","url":"https://c.test/"}]},
                  {"type":"url","name":"JS","url":"javascript:alert(1)"}]}]},
              "other":{"type":"folder","name":"Other","children":[{"type":"url","name":"D","url":"https://d.test/"},
                  {"type":"url","name":"F","url":"file:///c:/x"}]},
              "synced":{"type":"folder","name":"Mobile","children":[]}}}"#,
        )
        .unwrap();
        let c = Connection::open(t.path().join("History")).unwrap();
        c.execute_batch("CREATE TABLE urls(id INTEGER PRIMARY KEY, url TEXT, title TEXT, visit_count INTEGER, typed_count INTEGER, last_visit_time INTEGER, hidden INTEGER);").unwrap();
        // unix 1_700_000_000_000 ms -> webkit us
        let wk = (1_700_000_000_000i64 + 11_644_473_600_000) * 1000;
        for (i, (u, ts)) in [("https://old.test/", wk), ("https://new.test/", wk + 5_000_000), ("chrome://x", wk), ("https://never.test/", 0)].iter().enumerate() {
            c.execute("INSERT INTO urls(id,url,title,visit_count,last_visit_time) VALUES(?1,?2,'T',3,?3)", rusqlite::params![i as i64, u, ts]).unwrap();
        }
        drop(c);
        let p = profile(BrowserKind::Chrome, t.path());
        let b = read_impl(&p, ALL, false).unwrap();
        assert_eq!(b.folder_title, "Imported from Google Chrome");
        let flat: Vec<(Vec<&str>, &str)> = b.bookmarks.iter().map(|x| (x.folders.iter().map(|s| s.as_str()).collect(), x.url.as_str())).collect();
        assert_eq!(flat.len(), 4);
        assert_eq!(flat[0], (vec![], "https://a.test/"));
        assert_eq!(flat[1], (vec!["Dev"], "http://b.test/x"));
        assert_eq!(flat[2], (vec!["Dev", "Deep"], "https://c.test/"));
        assert_eq!(flat[3], (vec![], "https://d.test/"));
        assert_eq!(b.visits.len(), 2);
        assert_eq!(b.visits[0].url, "https://new.test/");
        assert_eq!(b.visits[0].last_visit_unix_ms, 1_700_000_005_000);
        assert_eq!(b.visits[1].last_visit_unix_ms, 1_700_000_000_000);
        assert_eq!(b.visits[1].visit_count, 3);
        // Multi-profile suffix, items selection.
        let only_bm = read_impl(&p, ImportItems { bookmarks: true, history: false }, true).unwrap();
        assert_eq!(only_bm.folder_title, "Imported from Google Chrome (Default)");
        assert!(only_bm.visits.is_empty());
        // Source untouched, temp copies gone: only the two source files remain.
        assert_eq!(std::fs::read_dir(t.path()).unwrap().count(), 2);
    }

    #[test]
    fn history_cap_keeps_most_recent() {
        let t = tempfile::tempdir().unwrap();
        let c = Connection::open(t.path().join("History")).unwrap();
        c.execute_batch("CREATE TABLE urls(id INTEGER PRIMARY KEY, url TEXT, title TEXT, visit_count INTEGER, last_visit_time INTEGER);").unwrap();
        let wk = (1_000_000_000_000i64 + 11_644_473_600_000) * 1000;
        let tx = c.unchecked_transaction().unwrap();
        for i in 0..(HISTORY_CAP as i64 + 50) {
            tx.execute("INSERT INTO urls(url,title,visit_count,last_visit_time) VALUES(?1,'',1,?2)", rusqlite::params![format!("https://h{i}.test/"), wk + i * 1000]).unwrap();
        }
        tx.commit().unwrap();
        drop(c);
        let mut p = profile(BrowserKind::Edge, t.path());
        p.has_bookmarks = false;
        let b = read_impl(&p, ALL, false).unwrap();
        assert_eq!(b.visits.len(), HISTORY_CAP);
        assert_eq!(b.visits[0].url, format!("https://h{}.test/", HISTORY_CAP + 49));
    }

    #[test]
    fn firefox_places() {
        let t = tempfile::tempdir().unwrap();
        let c = Connection::open(t.path().join("places.sqlite")).unwrap();
        c.execute_batch(
            "CREATE TABLE moz_places(id INTEGER PRIMARY KEY, url TEXT, title TEXT, visit_count INTEGER, hidden INTEGER, last_visit_date INTEGER);
             CREATE TABLE moz_bookmarks(id INTEGER PRIMARY KEY, type INTEGER, fk INTEGER, parent INTEGER, position INTEGER, title TEXT, guid TEXT);
             INSERT INTO moz_places VALUES(1,'https://a.test/','A',2,0,1700000000123456);
             INSERT INTO moz_places VALUES(2,'place:type=6','q',0,0,NULL);
             INSERT INTO moz_places VALUES(3,'https://hidden.test/','h',1,1,1700000000000000);
             INSERT INTO moz_places VALUES(4,'https://b.test/','B',1,0,1700000009000000);
             INSERT INTO moz_places VALUES(5,'https://tag.test/','tg',1,0,NULL);
             INSERT INTO moz_places VALUES(6,'ftp://x/','f',1,0,1700000000000000);
             INSERT INTO moz_bookmarks VALUES(1,2,NULL,0,0,'','root________');
             INSERT INTO moz_bookmarks VALUES(2,2,NULL,1,0,'menu','menu________');
             INSERT INTO moz_bookmarks VALUES(3,2,NULL,1,1,'toolbar','toolbar_____');
             INSERT INTO moz_bookmarks VALUES(4,2,NULL,1,2,'tags','tags________');
             INSERT INTO moz_bookmarks VALUES(5,2,NULL,1,3,'unfiled','unfiled_____');
             INSERT INTO moz_bookmarks VALUES(10,1,1,3,0,'A bm','g1');
             INSERT INTO moz_bookmarks VALUES(11,2,NULL,3,1,'Sub','g2');
             INSERT INTO moz_bookmarks VALUES(12,1,4,11,0,'B bm','g3');
             INSERT INTO moz_bookmarks VALUES(13,1,2,2,0,'query','g4');
             INSERT INTO moz_bookmarks VALUES(14,2,NULL,4,0,'sometag','g5');
             INSERT INTO moz_bookmarks VALUES(15,1,5,14,0,'tagged','g6');
             INSERT INTO moz_bookmarks VALUES(16,1,6,5,0,'ftp','g7');",
        )
        .unwrap();
        drop(c);
        let b = read_impl(&profile(BrowserKind::Firefox, t.path()), ALL, false).unwrap();
        assert_eq!(b.folder_title, "Imported from Firefox");
        assert_eq!(b.bookmarks.len(), 2);
        assert_eq!((b.bookmarks[0].folders.len(), b.bookmarks[0].url.as_str()), (0, "https://a.test/"));
        assert_eq!(b.bookmarks[1].folders, vec!["Sub".to_string()]);
        let urls: Vec<_> = b.visits.iter().map(|v| v.url.as_str()).collect();
        assert_eq!(urls, ["https://b.test/", "https://a.test/"]);
        assert_eq!(b.visits[1].last_visit_unix_ms, 1_700_000_000_123);
        assert_eq!(b.visits[1].visit_count, 2);
    }

    #[test]
    fn missing_file_is_locked_and_empty_is_empty() {
        let t = tempfile::tempdir().unwrap();
        let p = profile(BrowserKind::Brave, t.path()); // claims files that do not exist
        assert!(matches!(read_impl(&p, ImportItems { bookmarks: false, history: true }, false), Err(ImportError::Locked("Brave"))));
        assert!(matches!(read_impl(&p, ImportItems::default(), false), Err(ImportError::Empty)));
    }

    /// Read-only smoke check on this machine's real profiles; prints counts only.
    /// Run: cargo test -p veil-import real_machine -- --ignored --nocapture
    #[test]
    #[ignore]
    fn real_machine_counts() {
        for p in detect() {
            let key = format!("{} / {}", p.browser.label(), p.name);
            match read(&p, ALL) {
                Ok(b) => println!("{key}: bookmarks={} history={}", b.bookmarks.len(), b.visits.len()),
                Err(e) => println!("{key}: error: {e}"),
            }
        }
    }
}
