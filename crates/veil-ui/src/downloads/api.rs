//! API of the Downloads page (library view): snapshots and explicit user actions.

use super::*;

/// Read-only copy of one download for the page.
#[derive(Clone)]
pub(crate) struct Item {
    pub id: DownloadId,
    pub name: String,
    pub url: String,
    pub host: String,
    pub state: DownloadState,
    pub received: u64,
    pub total: Option<u64>,
    pub bytes_per_sec: u64,
    pub dangerous: bool,
    pub error: Option<&'static str>,
    pub location: PathBuf,
    pub added_ms: i64,
}

/// Downloads of this session visible to a normal (`private == false`) or private window,
/// newest first.
pub(crate) fn items(cx: &App, private: bool) -> Vec<Item> {
    cx.try_global::<DownloadManager>()
        .map(|m| m.items.iter().filter(|e| e.private == private).map(item_of).collect())
        .unwrap_or_default()
}

fn item_of(e: &Entry) -> Item {
    Item {
        id: e.id,
        name: e.name.clone(),
        url: e.url.clone(),
        host: crate::library_window::library::host_of(&e.url),
        state: e.state,
        received: e.received,
        total: e.total,
        bytes_per_sec: e.bytes_per_sec,
        dangerous: e.dangerous,
        error: e.error,
        location: e.location().to_path_buf(),
        added_ms: e.added_ms,
    }
}

/// The download that started or finished in the last [`PEEK_FOR`] (shown beside the Downloads
/// button), for a normal or a private window.
pub(crate) fn peek(cx: &App, private: bool) -> Option<Item> {
    let m = cx.try_global::<DownloadManager>()?;
    let (id, at) = m.peek?;
    if at.elapsed() >= PEEK_FOR {
        return None;
    }
    m.items.iter().find(|e| e.id == id && e.private == private).map(item_of)
}

/// Hides the card beside the Downloads button (the bubble opened, or the card was clicked).
pub(crate) fn dismiss_peek(cx: &mut App) {
    if cx.try_global::<DownloadManager>().is_some_and(|m| m.peek.is_some()) {
        cx.default_global::<DownloadManager>().peek = None;
        cx.refresh_windows();
    }
}

/// Downloads in progress for a normal or private window, and how far they are together (`None`
/// while a size is unknown).
pub(crate) fn activity(cx: &App, private: bool) -> (usize, Option<f32>) {
    let Some(m) = cx.try_global::<DownloadManager>() else { return (0, None) };
    let active: Vec<&Entry> = m.items.iter().filter(|e| e.private == private && e.is_active()).collect();
    if active.is_empty() {
        return (0, None);
    }
    let mut got = 0u64;
    let mut all = 0u64;
    for e in &active {
        let Some(t) = e.total.filter(|t| *t > 0) else { return (active.len(), None) };
        got += e.received.min(t);
        all += t;
    }
    (active.len(), Some(got as f32 / all as f32))
}

pub(crate) fn pause(cx: &App, id: DownloadId) {
    send(cx, EngineCommand::PauseDownload(id));
}

pub(crate) fn resume(cx: &App, id: DownloadId) {
    send(cx, EngineCommand::ResumeDownload(id));
}

pub(crate) fn cancel(cx: &App, id: DownloadId) {
    send(cx, EngineCommand::CancelDownload(id));
}

/// Removes the record of a finished download; the file stays on disk.
pub(crate) fn remove_record(cx: &mut App, id: DownloadId) {
    cx.default_global::<DownloadManager>().items.retain(|e| e.id != id || e.is_active());
    cx.refresh_windows();
}

/// Removes records of finished downloads (never files). `only_complete` keeps failed and
/// cancelled ones; `since` limits to downloads requested at or after that Unix ms.
pub(crate) fn clear_completed(cx: &mut App, since: Option<i64>, private: bool, only_complete: bool) {
    cx.default_global::<DownloadManager>().items.retain(|e| {
        let victim = e.private == private
            && !e.is_active()
            && (!only_complete || e.state == DownloadState::Complete)
            && since.is_none_or(|s| e.added_ms >= s);
        !victim
    });
    cx.refresh_windows();
}

/// Deletes the downloaded file of a completed download (explicit, confirmed by the page).
pub(crate) fn delete_file(path: &Path) -> std::io::Result<()> {
    std::fs::remove_file(path)
}

pub(crate) fn file_exists(path: &Path) -> bool {
    path.is_file()
}

/// Opens the file with its default app. Returns false when the shell refused.
pub(crate) fn open_file(path: &Path) -> bool {
    sys::shell_open(path)
}

pub(crate) fn show_file_in_folder(path: &Path) {
    sys::show_in_folder(path);
}

/// Opens the user's Downloads folder; false when it cannot be found or opened.
pub(crate) fn open_download_folder() -> bool {
    sys::downloads_dir().is_some_and(|d| sys::shell_open(&d))
}

/// "12 MB of 40 MB" / "40 MB" style size text.
pub(crate) fn size_text(received: u64, total: Option<u64>, complete: bool) -> String {
    if complete {
        return model::format_bytes(received.max(total.unwrap_or(0)));
    }
    match total {
        Some(t) if t > 0 => format!("{} of {}", model::format_bytes(received), model::format_bytes(t)),
        _ => model::format_bytes(received),
    }
}

/// Speed and time left, only from real numbers (no estimate without a total and a speed).
pub(crate) fn speed_eta(received: u64, total: Option<u64>, bytes_per_sec: u64) -> Option<String> {
    if bytes_per_sec == 0 {
        return None;
    }
    let speed = format!("{}/s", model::format_bytes(bytes_per_sec));
    match total.filter(|t| *t > received) {
        Some(t) => Some(format!("{speed} \u{00B7} {}", model::format_eta((t - received) / bytes_per_sec))),
        None => Some(speed),
    }
}

pub(crate) const DANGEROUS_WARNING: &str = model::DANGEROUS_NOTE;

pub(crate) fn progress_fraction(received: u64, total: Option<u64>) -> Option<f32> {
    model::fraction(received, total)
}
