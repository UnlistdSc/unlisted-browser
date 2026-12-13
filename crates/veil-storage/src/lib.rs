//! Per-profile local storage (SQLite WAL): history, session, bookmarks, tab archive.
//!
//! [`ProfileStore`] is a synchronous store; [`StorageWorker`] owns one on a dedicated
//! thread so the UI thread never blocks on disk I/O.

#![forbid(unsafe_code)]

mod archive;
mod import;
mod session;
mod store;
mod sync;
mod worker;

pub use import::{ImportBatch, ImportReport, ImportedBookmark, ImportedVisit};
pub use archive::{ArchivedTab, ARCHIVE_CAP};
pub use session::{FolderSnapshot, PinnedItemSnapshot, SessionSnapshot, TabSnapshot, WindowSnapshot, SESSION_VERSION};
pub use store::{Bookmark, HistoryEntry, ProfileStore, SitePermission, StorageError};
pub use sync::{
    HistoryClear, SyncApply, SyncBookmark, Tombstones, SyncData, SyncStamp, SyncVisit, SYNC_HISTORY_MAX, SYNC_HISTORY_MAX_AGE_MS,
    SYNC_TOMBSTONE_MAX_AGE_MS, url_hash,
};
pub use worker::{StorageHandle, StorageRequest, StorageWorker};

pub type Result<T> = std::result::Result<T, StorageError>;
