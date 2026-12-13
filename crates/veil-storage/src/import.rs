//! Data handed over by `veil-import` (D-020). CONTRACT STUB for the types; writing them is
//! `StorageHandle::import`.

/// A bookmark with the folder path it had in the source browser (outermost first, without
/// the source's root folders such as "Bookmarks bar").
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportedBookmark {
    pub folders: Vec<String>,
    pub title: String,
    pub url: String,
}

/// One history entry with its original time.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportedVisit {
    pub url: String,
    pub title: String,
    pub last_visit_unix_ms: i64,
    pub visit_count: u32,
}

/// Everything read from one source profile.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ImportBatch {
    /// Bookmarks go into a new top-level folder with this title ("Imported from Chrome").
    pub folder_title: String,
    pub bookmarks: Vec<ImportedBookmark>,
    pub visits: Vec<ImportedVisit>,
}

/// What was written (duplicates already present in VEIL are skipped, not counted).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ImportReport {
    pub bookmarks: usize,
    pub visits: usize,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ProfileStore, StorageWorker};

    fn bm(folders: &[&str], title: &str, url: &str) -> ImportedBookmark {
        ImportedBookmark { folders: folders.iter().map(|s| s.to_string()).collect(), title: title.into(), url: url.into() }
    }
    fn visit(url: &str, title: &str, t: i64, n: u32) -> ImportedVisit {
        ImportedVisit { url: url.into(), title: title.into(), last_visit_unix_ms: t, visit_count: n }
    }

    #[test]
    fn imports_bookmarks_with_folders_and_skips_duplicates() {
        let mut s = ProfileStore::open_in_memory().unwrap();
        let batch = ImportBatch {
            folder_title: "Imported from Chrome".into(),
            bookmarks: vec![
                bm(&[], "A", "https://a.test/"),
                bm(&["Work", "Deep"], "B", "https://b.test/"),
                bm(&["Work"], "C", "https://c.test/"),
                bm(&["Work"], "C again", "https://c.test/"),
                bm(&[], "bad", "javascript:alert(1)"),
            ],
            visits: vec![],
        };
        let r = s.import_batch(&batch).unwrap();
        assert_eq!(r, ImportReport { bookmarks: 3, visits: 0 });
        let top = s.list_children(None).unwrap();
        assert_eq!(top.len(), 1);
        assert_eq!(top[0].title, "Imported from Chrome");
        let kids = s.list_children(Some(top[0].id)).unwrap();
        assert_eq!(kids.len(), 2); // A + Work
        let work = kids.iter().find(|k| k.is_folder).unwrap();
        let wk = s.list_children(Some(work.id)).unwrap();
        assert_eq!(wk.len(), 2); // Deep + C
        // Re-import: everything already present.
        let r2 = s.import_batch(&batch).unwrap();
        assert_eq!(r2.bookmarks, 0);
        assert_eq!(s.list_children(None).unwrap().len(), 1);
    }

    #[test]
    fn history_keeps_timestamps_and_merges() {
        let mut s = ProfileStore::open_in_memory().unwrap();
        s.record_visit("https://x.test/", "X").unwrap();
        let existing = s.recent_history(1).unwrap()[0].last_visit;
        let batch = ImportBatch {
            folder_title: "i".into(),
            bookmarks: vec![],
            visits: vec![
                visit("https://old.test/", "Old", 1_000_000, 5),
                visit("https://x.test/", "", 5, 4),
                visit("ftp://nope/", "n", 9, 1),
            ],
        };
        let r = s.import_batch(&batch).unwrap();
        assert_eq!(r.visits, 1);
        let h = s.recent_history(10).unwrap();
        assert_eq!(h.len(), 2);
        let x = h.iter().find(|e| e.url == "https://x.test/").unwrap();
        assert_eq!(x.visit_count, 5);
        assert_eq!(x.last_visit, existing);
        assert_eq!(x.title, "X");
        let old = h.iter().find(|e| e.url == "https://old.test/").unwrap();
        assert_eq!((old.last_visit, old.visit_count), (1_000_000, 5));
        assert!(s.list_children(None).unwrap().is_empty());
    }

    #[test]
    fn worker_import_replies() {
        let w = StorageWorker::spawn(ProfileStore::open_in_memory().unwrap());
        let h = w.handle();
        let rx = h.import(ImportBatch {
            folder_title: "t".into(),
            bookmarks: vec![bm(&[], "A", "https://a.test/")],
            visits: vec![visit("https://a.test/", "A", 42, 2)],
        });
        let rep = rx.recv_blocking().unwrap();
        assert_eq!(rep, ImportReport { bookmarks: 1, visits: 1 });
        let hist = h.recent_history(5).recv_blocking().unwrap();
        assert_eq!(hist[0].last_visit, 42);
        w.shutdown();
    }
}
