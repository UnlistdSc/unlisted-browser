use crate::{ArchivedTab, Bookmark, HistoryEntry, ProfileStore, SessionSnapshot, SitePermission};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender, TrySendError};
use std::thread::JoinHandle;

const QUEUE: usize = 256;

type Reply<T> = async_channel::Sender<T>;

/// Requests processed on the storage thread.
pub enum StorageRequest {
    RecordVisit { url: String, title: String },
    UpdateTitle { url: String, title: String },
    SaveSession(SessionSnapshot),
    DeleteHistoryUrl(String),
    ClearHistory,
    ClearHistorySince(Option<i64>),
    SearchHistory { query: String, limit: usize, reply: Reply<Vec<HistoryEntry>> },
    RecentHistory { limit: usize, reply: Reply<Vec<HistoryEntry>> },
    MostVisited { limit: usize, reply: Reply<Vec<HistoryEntry>> },
    LoadSession { reply: Reply<Option<SessionSnapshot>> },
    IsBookmarked { url: String, reply: Reply<bool> },
    AddBookmark { title: String, url: String },
    AddBookmarkIn { parent: Option<i64>, title: String, url: String },
    UpdateBookmark { id: i64, title: String, url: Option<String> },
    MoveBookmark { id: i64, new_parent: Option<i64>, position: i64 },
    AddFolder { parent: Option<i64>, title: String },
    RemoveBookmark(i64),
    RemoveBookmarkUrl(String),
    ListBookmarks { parent: Option<i64>, reply: Reply<Vec<Bookmark>> },
    SetSitePermission { origin: String, permission: String, allow: bool },
    RemoveSitePermission { origin: String, permission: Option<String> },
    ClearSitePermissions,
    SitePermissions { reply: Reply<Vec<SitePermission>> },
    ArchiveTabs(Vec<ArchivedTab>),
    SearchArchive { query: String, limit: usize, reply: Reply<Vec<ArchivedTab>> },
    TakeArchived { id: i64, reply: Reply<Option<ArchivedTab>> },
    DeleteArchived(Vec<i64>),
    ClearArchive,
    Import { batch: Box<crate::ImportBatch>, reply: Reply<crate::ImportReport> },
    /// Account sync (D-042): see `sync.rs`. Errors come back as text.
    SyncExport { now: i64, reply: Reply<Result<crate::SyncData, String>> },
    SyncApply { apply: Box<crate::SyncApply>, reply: Reply<Result<(), String>> },
    SyncStamp { reply: Reply<Result<crate::SyncStamp, String>> },
    SetSyncTracking { on: bool, reply: Reply<Result<(), String>> },
    /// Flush marker: reply once everything queued before it has been applied.
    Flush { reply: Reply<()> },
    Shutdown,
}

/// Owns the [`ProfileStore`] on one dedicated thread.
pub struct StorageWorker {
    handle: StorageHandle,
    thread: Option<JoinHandle<()>>,
}

#[derive(Clone)]
pub struct StorageHandle {
    tx: SyncSender<StorageRequest>,
}

impl StorageWorker {
    pub fn spawn(store: ProfileStore) -> Self {
        let (tx, rx) = sync_channel(QUEUE);
        let thread = std::thread::Builder::new()
            .name("veil-storage".into())
            .spawn(move || run(store, rx))
            .expect("spawn storage thread");
        Self { handle: StorageHandle { tx }, thread: Some(thread) }
    }

    pub fn handle(&self) -> StorageHandle {
        self.handle.clone()
    }

    /// Drains queued requests, then stops and joins the thread.
    pub fn shutdown(mut self) {
        self.stop();
    }

    fn stop(&mut self) {
        if let Some(t) = self.thread.take() {
            // Blocking send is fine here: shutdown is not on a UI hot path and
            // the worker keeps draining.
            let _ = self.handle.tx.send(StorageRequest::Shutdown);
            let _ = t.join();
        }
    }
}

impl Drop for StorageWorker {
    fn drop(&mut self) {
        self.stop();
    }
}

fn run(mut store: ProfileStore, rx: Receiver<StorageRequest>) {
    use StorageRequest::*;
    while let Ok(req) = rx.recv() {
        let res: crate::Result<()> = (|| {
            match req {
                RecordVisit { url, title } => {
                    store.record_visit(&url, &title)?;
                }
                UpdateTitle { url, title } => store.update_title(&url, &title)?,
                SaveSession(s) => store.save_session(&s)?,
                DeleteHistoryUrl(u) => store.delete_history_url(&u)?,
                ClearHistory => store.clear_history()?,
                ClearHistorySince(t) => store.clear_history_since(t)?,
                AddBookmark { title, url } => {
                    store.add_bookmark(None, &title, &url)?;
                }
                AddBookmarkIn { parent, title, url } => {
                    store.add_bookmark(parent, &title, &url)?;
                }
                UpdateBookmark { id, title, url } => {
                    store.update_bookmark(id, &title, url.as_deref())?;
                }
                MoveBookmark { id, new_parent, position } => {
                    store.move_bookmark(id, new_parent, position)?;
                }
                AddFolder { parent, title } => {
                    store.add_folder(parent, &title)?;
                }
                RemoveBookmark(id) => store.remove(id)?,
                RemoveBookmarkUrl(u) => store.remove_bookmark_url(&u)?,
                ListBookmarks { parent, reply } => {
                    let _ = reply.try_send(store.list_children(parent)?);
                }
                SearchHistory { query, limit, reply } => {
                    let _ = reply.try_send(store.search_history(&query, limit)?);
                }
                RecentHistory { limit, reply } => {
                    let _ = reply.try_send(store.recent_history(limit)?);
                }
                MostVisited { limit, reply } => {
                    let _ = reply.try_send(store.most_visited(limit)?);
                }
                LoadSession { reply } => {
                    let _ = reply.try_send(store.load_session()?);
                }
                IsBookmarked { url, reply } => {
                    let _ = reply.try_send(store.is_bookmarked(&url)?);
                }
                SetSitePermission { origin, permission, allow } => store.set_site_permission(&origin, &permission, allow)?,
                RemoveSitePermission { origin, permission } => store.remove_site_permission(&origin, permission.as_deref())?,
                ClearSitePermissions => store.clear_site_permissions()?,
                SitePermissions { reply } => {
                    let _ = reply.try_send(store.site_permissions()?);
                }
                ArchiveTabs(t) => store.archive_tabs(&t)?,
                SearchArchive { query, limit, reply } => {
                    let _ = reply.try_send(store.search_archive(&query, limit)?);
                }
                TakeArchived { id, reply } => {
                    let _ = reply.try_send(store.take_archived(id)?);
                }
                DeleteArchived(ids) => store.delete_archived(&ids)?,
                ClearArchive => store.clear_archive()?,
                Import { batch, reply } => {
                    let _ = reply.try_send(store.import_batch(&batch)?);
                }
                SyncExport { now, reply } => {
                    let _ = reply.try_send(store.sync_export(now).map_err(|e| e.to_string()));
                }
                SyncApply { apply, reply } => {
                    let _ = reply.try_send(store.sync_apply(&apply).map_err(|e| e.to_string()));
                }
                SyncStamp { reply } => {
                    let _ = reply.try_send(store.sync_stamp().map_err(|e| e.to_string()));
                }
                SetSyncTracking { on, reply } => {
                    let _ = reply.try_send(store.set_sync_tracking(on).map_err(|e| e.to_string()));
                }
                Flush { reply } => {
                    let _ = reply.try_send(());
                }
                Shutdown => return Err(crate::StorageError::Invalid("shutdown")),
            }
            Ok(())
        })();
        if let Err(e) = res {
            if matches!(e, crate::StorageError::Invalid("shutdown")) {
                break;
            }
            tracing::warn!("storage request failed: {e}");
        }
    }
}

impl StorageHandle {
    /// Fire-and-forget; dropped with a warning when the queue is full.
    fn post(&self, req: StorageRequest) {
        match self.tx.try_send(req) {
            Ok(()) => {}
            Err(TrySendError::Full(_)) => tracing::warn!("storage queue full; write dropped"),
            Err(TrySendError::Disconnected(_)) => tracing::warn!("storage worker stopped; write dropped"),
        }
    }

    /// Queries must not be lost: wait for queue space (the worker keeps draining).
    /// If the worker is gone, the reply channel is closed so receivers see an error.
    fn query(&self, req: StorageRequest) {
        let _ = self.tx.send(req);
    }

    /// Remembers an allow/block decision for `origin` (replaces an earlier one).
    pub fn set_site_permission(&self, origin: &str, permission: &str, allow: bool) {
        self.post(StorageRequest::SetSitePermission { origin: origin.into(), permission: permission.into(), allow });
    }
    /// Forgets one decision, or all decisions of `origin` with `permission == None`.
    pub fn remove_site_permission(&self, origin: &str, permission: Option<&str>) {
        self.post(StorageRequest::RemoveSitePermission { origin: origin.into(), permission: permission.map(Into::into) });
    }
    pub fn clear_site_permissions(&self) {
        self.post(StorageRequest::ClearSitePermissions);
    }
    pub fn site_permissions(&self) -> async_channel::Receiver<Vec<SitePermission>> {
        let (reply, rx) = async_channel::bounded(1);
        self.query(StorageRequest::SitePermissions { reply });
        rx
    }

    pub fn record_visit(&self, url: &str, title: &str) {
        self.post(StorageRequest::RecordVisit { url: url.into(), title: title.into() });
    }
    pub fn update_title(&self, url: &str, title: &str) {
        self.post(StorageRequest::UpdateTitle { url: url.into(), title: title.into() });
    }
    pub fn save_session(&self, s: SessionSnapshot) {
        self.post(StorageRequest::SaveSession(s));
    }
    pub fn delete_history_url(&self, url: &str) {
        self.post(StorageRequest::DeleteHistoryUrl(url.into()));
    }
    pub fn clear_history(&self) {
        self.post(StorageRequest::ClearHistory);
    }
    /// Deletes entries last visited at or after `since_unix_ms` (`None` = all).
    pub fn clear_history_since(&self, since_unix_ms: Option<i64>) {
        self.post(StorageRequest::ClearHistorySince(since_unix_ms));
    }
    /// Writes an import batch (D-020) as one worker request in a single transaction; the
    /// receiver gets the report when done (closed without a value if the write failed).
    pub fn import(&self, batch: crate::ImportBatch) -> async_channel::Receiver<crate::ImportReport> {
        let (reply, rx) = async_channel::bounded(1);
        self.query(StorageRequest::Import { batch: Box::new(batch), reply });
        rx
    }

    // ---- tab archive (D-022) ----

    /// Stores archived tabs (never call for private contexts). Capped at `ARCHIVE_CAP`.
    pub fn archive_tabs(&self, tabs: Vec<ArchivedTab>) {
        if !tabs.is_empty() {
            self.post(StorageRequest::ArchiveTabs(tabs));
        }
    }
    /// Title/URL search, newest first; empty query = newest.
    pub fn search_archive(&self, query: &str, limit: usize) -> async_channel::Receiver<Vec<ArchivedTab>> {
        let (reply, rx) = async_channel::bounded(1);
        self.query(StorageRequest::SearchArchive { query: query.into(), limit, reply });
        rx
    }
    /// Removes and returns an archived tab (restore it by opening its url).
    pub fn take_archived(&self, id: i64) -> async_channel::Receiver<Option<ArchivedTab>> {
        let (reply, rx) = async_channel::bounded(1);
        self.query(StorageRequest::TakeArchived { id, reply });
        rx
    }
    pub fn delete_archived(&self, ids: Vec<i64>) {
        self.post(StorageRequest::DeleteArchived(ids));
    }
    pub fn clear_archive(&self) {
        self.post(StorageRequest::ClearArchive);
    }

    pub fn add_bookmark(&self, title: &str, url: &str) {
        self.post(StorageRequest::AddBookmark { title: title.into(), url: url.into() });
    }

    pub fn add_bookmark_in(&self, parent: Option<i64>, title: &str, url: &str) {
        self.post(StorageRequest::AddBookmarkIn { parent, title: title.into(), url: url.into() });
    }

    /// Renames a bookmark/folder; `url` is applied to bookmarks only (ignored for folders).
    pub fn update_bookmark(&self, id: i64, title: &str, url: Option<String>) {
        self.post(StorageRequest::UpdateBookmark { id, title: title.into(), url });
    }

    pub fn move_bookmark(&self, id: i64, new_parent: Option<i64>, position: i64) {
        self.post(StorageRequest::MoveBookmark { id, new_parent, position });
    }

    pub fn add_folder(&self, parent: Option<i64>, title: &str) {
        self.post(StorageRequest::AddFolder { parent, title: title.into() });
    }
    /// Removes a bookmark or a folder with all its descendants.
    pub fn remove_bookmark(&self, id: i64) {
        self.post(StorageRequest::RemoveBookmark(id));
    }
    pub fn remove_bookmark_url(&self, url: &str) {
        self.post(StorageRequest::RemoveBookmarkUrl(url.into()));
    }
    /// Children of `parent` (`None` = root), ordered by position.
    pub fn list_bookmarks(&self, parent: Option<i64>) -> async_channel::Receiver<Vec<Bookmark>> {
        let (reply, rx) = async_channel::bounded(1);
        self.query(StorageRequest::ListBookmarks { parent, reply });
        rx
    }

    pub fn search_history(&self, query: &str, limit: usize) -> async_channel::Receiver<Vec<HistoryEntry>> {
        let (reply, rx) = async_channel::bounded(1);
        self.query(StorageRequest::SearchHistory { query: query.into(), limit, reply });
        rx
    }
    pub fn most_visited(&self, limit: usize) -> async_channel::Receiver<Vec<HistoryEntry>> {
        let (reply, rx) = async_channel::bounded(1);
        self.query(StorageRequest::MostVisited { limit, reply });
        rx
    }
    pub fn recent_history(&self, limit: usize) -> async_channel::Receiver<Vec<HistoryEntry>> {
        let (reply, rx) = async_channel::bounded(1);
        self.query(StorageRequest::RecentHistory { limit, reply });
        rx
    }
    pub fn load_session(&self) -> async_channel::Receiver<Option<SessionSnapshot>> {
        let (reply, rx) = async_channel::bounded(1);
        self.query(StorageRequest::LoadSession { reply });
        rx
    }
    pub fn is_bookmarked(&self, url: &str) -> async_channel::Receiver<bool> {
        let (reply, rx) = async_channel::bounded(1);
        self.query(StorageRequest::IsBookmarked { url: url.into(), reply });
        rx
    }

    /// Account sync: everything a sync sends (see `ProfileStore::sync_export`).
    pub fn sync_export(&self, now: i64) -> async_channel::Receiver<Result<crate::SyncData, String>> {
        let (reply, rx) = async_channel::bounded(1);
        self.query(StorageRequest::SyncExport { now, reply });
        rx
    }

    /// Account sync: writes a merged result (see `ProfileStore::sync_apply`).
    pub fn sync_apply(&self, apply: crate::SyncApply) -> async_channel::Receiver<Result<(), String>> {
        let (reply, rx) = async_channel::bounded(1);
        self.query(StorageRequest::SyncApply { apply: Box::new(apply), reply });
        rx
    }

    /// Account sync: "changed since" fingerprint.
    pub fn sync_stamp(&self) -> async_channel::Receiver<Result<crate::SyncStamp, String>> {
        let (reply, rx) = async_channel::bounded(1);
        self.query(StorageRequest::SyncStamp { reply });
        rx
    }

    /// Account sync: record deletions (signed in) or stop and erase the records (signed out).
    pub fn set_sync_tracking(&self, on: bool) -> async_channel::Receiver<Result<(), String>> {
        let (reply, rx) = async_channel::bounded(1);
        self.query(StorageRequest::SetSyncTracking { on, reply });
        rx
    }
    /// Resolves once all previously queued requests were applied.
    pub fn flush(&self) -> async_channel::Receiver<()> {
        let (reply, rx) = async_channel::bounded(1);
        self.query(StorageRequest::Flush { reply });
        rx
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{TabSnapshot, WindowSnapshot};

    #[test]
    fn worker_round_trip() {
        let w = StorageWorker::spawn(ProfileStore::open_in_memory().unwrap());
        let h = w.handle();
        h.record_visit("https://example.com/", "Example");
        h.record_visit("about:blank", "x");
        let r = h.search_history("exam", 5).recv_blocking().unwrap();
        assert_eq!(r.len(), 1);
        let snap = SessionSnapshot::new(vec![WindowSnapshot {
            tabs: vec![TabSnapshot { url: "https://a/".into(), ..Default::default() }],
            ..Default::default()
        }]);
        h.save_session(snap.clone());
        assert_eq!(h.load_session().recv_blocking().unwrap(), Some(snap));
        h.add_folder(None, "F");
        h.flush().recv_blocking().unwrap();
        let f = h.list_bookmarks(None).recv_blocking().unwrap()[0].id;
        h.add_bookmark_in(Some(f), "A", "https://a/");
        h.flush().recv_blocking().unwrap();
        let c = h.list_bookmarks(Some(f)).recv_blocking().unwrap();
        assert_eq!(c.len(), 1);
        h.update_bookmark(c[0].id, "A2", Some("https://a2/".into()));
        h.move_bookmark(c[0].id, None, 0);
        h.flush().recv_blocking().unwrap();
        let root = h.list_bookmarks(None).recv_blocking().unwrap();
        assert_eq!(root[0].title, "A2");
        assert_eq!(root[0].url.as_deref(), Some("https://a2/"));
        h.archive_tabs(vec![ArchivedTab { url: "https://old/".into(), title: "Old".into(), ..Default::default() }]);
        let found = h.search_archive("old", 5).recv_blocking().unwrap();
        assert_eq!(found.len(), 1);
        let taken = h.take_archived(found[0].id).recv_blocking().unwrap().unwrap();
        assert_eq!(taken.url, "https://old/");
        h.archive_tabs(vec![ArchivedTab { url: "https://x/".into(), ..Default::default() }]);
        h.clear_history();
        assert!(h.search_archive("", 5).recv_blocking().unwrap().is_empty());
        w.shutdown();
        // after shutdown, writes are dropped without panic
        h.record_visit("https://example.com/", "x");
    }
}
