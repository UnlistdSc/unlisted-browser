//! Downloads manager and UI (D-014: the UI chooses every path; nothing opens
//! automatically). The list lives in memory for this session only.
//!
//! Embedding API for windows (all `pub(crate)`):
//! - `panel(cx) -> impl IntoElement`: popover content (list + actions).
//! - `active_count(cx)` / `has_unseen(cx)` / `has_any(cx)`: toolbar button state.
//! - `mark_seen(cx)`: call when the popover is opened.
//! - `page(cx) -> AnyElement`: the same list for a full page (library window).

mod api;
mod model;
mod sys;

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    Animation, AnimationExt, AnyElement, App, Div, FontWeight, Global, InteractiveElement, IntoElement, ParentElement, SharedString, Styled, div,
    prelude::*, px, relative,
};
use veil_engine::{DownloadId, DownloadState, EngineCommand, EngineEvent};

use crate::app::AppState;
use crate::settings_window::settings::controls::{Act, ButtonKind, Pal, button, error_text, heading, note};
use crate::theme::ThemeExt;
pub(crate) use api::*;
use model::{DANGEROUS_NOTE, fraction, is_dangerous, progress_text, sanitize_file_name, unique_path};

/// Progress-only updates repaint at most this often.
const REFRESH_EVERY: Duration = Duration::from_millis(250);

struct Entry {
    id: DownloadId,
    name: String,
    /// Where we told the engine to write.
    target: PathBuf,
    /// Final path as reported by the engine.
    path: Option<PathBuf>,
    state: DownloadState,
    received: u64,
    total: Option<u64>,
    bytes_per_sec: u64,
    dangerous: bool,
    error: Option<&'static str>,
    /// When the row was created (drives its one-shot insertion animation).
    added: Instant,
    /// Source address (for "Copy link" and the domain shown on the page).
    url: String,
    /// Unix ms the download was requested (history ranges).
    added_ms: i64,
    /// Started in a private window: listed only by private windows.
    private: bool,
}

impl Entry {
    fn location(&self) -> &Path {
        self.path.as_deref().unwrap_or(&self.target)
    }

    fn is_active(&self) -> bool {
        matches!(self.state, DownloadState::InProgress | DownloadState::Paused)
    }
}

#[derive(Default)]
struct DownloadManager {
    /// Newest first.
    items: Vec<Entry>,
    unseen: bool,
    last_refresh: Option<Instant>,
    /// The download shown beside the Downloads button (it started or finished just now) and
    /// since when. Replaces the old "downloaded" toast.
    peek: Option<(DownloadId, Instant)>,
}

/// How long the card beside the Downloads button stays after a download starts or finishes.
pub(crate) const PEEK_FOR: Duration = Duration::from_millis(4500);

/// Shows `id` beside the Downloads button for [`PEEK_FOR`], then repaints so it goes away.
fn start_peek(cx: &mut App, id: DownloadId) {
    let at = Instant::now();
    cx.default_global::<DownloadManager>().peek = Some((id, at));
    cx.spawn(async move |cx| {
        cx.background_executor().timer(PEEK_FOR + Duration::from_millis(50)).await;
        let _ = cx.update(|cx| {
            let m = cx.default_global::<DownloadManager>();
            if m.peek.is_some_and(|(_, t)| t == at) {
                m.peek = None;
                cx.refresh_windows();
            }
        });
    })
    .detach();
}

impl Global for DownloadManager {}

pub(crate) fn handle_event(cx: &mut App, event: EngineEvent) {
    match event {
        EngineEvent::DownloadRequested { download, view, url, suggested_name, total_bytes, .. } => {
            let private = view_is_private(cx, view);
            on_requested(cx, download, &url, &suggested_name, total_bytes, private);
        }
        EngineEvent::DownloadUpdated { download, state, received_bytes, total_bytes, bytes_per_sec, path } => {
            on_updated(cx, download, state, received_bytes, total_bytes, bytes_per_sec, path);
        }
        _ => {}
    }
}

fn send(cx: &App, cmd: EngineCommand) {
    cx.global::<AppState>().engine.send(cmd);
}

fn key(p: &Path) -> String {
    p.to_string_lossy().to_lowercase()
}

fn view_is_private(cx: &App, view: Option<veil_engine::ViewId>) -> bool {
    let Some(view) = view else { return false };
    cx.global::<AppState>()
        .windows
        .iter()
        .find_map(|w| w.read(cx).ok().filter(|bw| bw.owns(view)).map(|bw| bw.is_private()))
        .unwrap_or(false)
}

fn now_unix_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

fn on_requested(cx: &mut App, id: DownloadId, url: &str, suggested: &str, total: Option<u64>, private: bool) {
    let name = sanitize_file_name(suggested);
    let Some(dir) = sys::downloads_dir() else {
        send(cx, EngineCommand::CancelDownload(id));
        let manager = cx.default_global::<DownloadManager>();
        manager.items.insert(
            0,
            Entry {
                added: Instant::now(),
                id,
                name,
                target: PathBuf::new(),
                path: None,
                state: DownloadState::Interrupted,
                received: 0,
                total,
                bytes_per_sec: 0,
                dangerous: false,
                error: Some("The Downloads folder could not be found."),
                url: url.to_owned(),
                added_ms: now_unix_ms(),
                private,
            },
        );
        cx.refresh_windows();
        return;
    };
    if let Err(e) = std::fs::create_dir_all(&dir) {
        tracing::warn!("cannot create {}: {e}", dir.display());
    }
    let manager = cx.default_global::<DownloadManager>();
    // Targets of downloads still in flight are reserved even though no file may exist yet.
    let reserved: Vec<String> = manager.items.iter().filter(|e| e.is_active()).map(|e| key(&e.target)).collect();
    let target = unique_path(&dir, &name, |p| p.exists() || reserved.contains(&key(p)));
    let file_name = target.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or(name);
    tracing::info!(download = id.0, host_only = %url.split('/').nth(2).unwrap_or(""), "download requested");
    manager.items.insert(
        0,
        Entry {
            added: Instant::now(),
            id,
            dangerous: is_dangerous(&file_name),
            name: file_name,
            target: target.clone(),
            path: None,
            state: DownloadState::InProgress,
            received: 0,
            total,
            bytes_per_sec: 0,
            error: None,
            url: url.to_owned(),
            added_ms: now_unix_ms(),
            private,
        },
    );
    manager.unseen = true;
    send(cx, EngineCommand::StartDownload { download: id, path: target.to_string_lossy().into_owned() });
    start_peek(cx, id);
    cx.refresh_windows();
}

fn on_updated(
    cx: &mut App,
    id: DownloadId,
    state: DownloadState,
    received: u64,
    total: Option<u64>,
    bps: u64,
    path: Option<String>,
) {
    let manager = cx.default_global::<DownloadManager>();
    let Some(e) = manager.items.iter_mut().find(|e| e.id == id) else {
        tracing::trace!(download = id.0, "update for an unknown download");
        return;
    };
    let changed = e.state != state;
    e.state = state;
    e.received = received;
    e.total = total.or(e.total);
    e.bytes_per_sec = if state == DownloadState::InProgress { bps } else { 0 };
    if let Some(p) = path.filter(|p| !p.is_empty()) {
        e.path = Some(PathBuf::from(p));
    }
    if state == DownloadState::Interrupted && e.error.is_none() {
        e.error = Some("The download failed or was blocked.");
    }
    let finished = changed && matches!(state, DownloadState::Complete | DownloadState::Interrupted);
    if finished {
        manager.unseen = true;
    }
    let due = manager.last_refresh.is_none_or(|t| t.elapsed() >= REFRESH_EVERY);
    if changed || due {
        manager.last_refresh = Some(Instant::now());
        cx.refresh_windows();
    }
    // No toast: the card beside the Downloads button shows the result.
    if finished {
        start_peek(cx, id);
        cx.refresh_windows();
    }
}

// ---- state for toolbar buttons ---------------------------------------------------

pub(crate) fn active_count(cx: &App) -> usize {
    cx.try_global::<DownloadManager>().map_or(0, |m| m.items.iter().filter(|e| e.is_active()).count())
}

pub(crate) fn has_unseen(cx: &App) -> bool {
    cx.try_global::<DownloadManager>().is_some_and(|m| m.unseen)
}


pub(crate) fn mark_seen(cx: &mut App) {
    if cx.try_global::<DownloadManager>().is_some_and(|m| m.unseen) {
        cx.default_global::<DownloadManager>().unseen = false;
        cx.refresh_windows();
    }
}

// ---- actions (explicit user clicks only) -------------------------------------------

fn act(f: impl Fn(&mut App) + 'static) -> Act {
    Rc::new(move |_window, cx| f(cx))
}

fn clear_finished(cx: &mut App) {
    cx.default_global::<DownloadManager>().items.retain(Entry::is_active);
    cx.refresh_windows();
}

// ---- rendering ---------------------------------------------------------------------

fn status_line(e: &Entry) -> String {
    match e.state {
        DownloadState::InProgress => progress_text(e.received, e.total, e.bytes_per_sec),
        DownloadState::Paused => format!("Paused \u{00B7} {}", progress_text(e.received, e.total, 0)),
        DownloadState::Complete => format!("Complete \u{00B7} {}", progress_text(e.received.max(e.total.unwrap_or(0)), None, 0)),
        DownloadState::Cancelled => "Cancelled".into(),
        DownloadState::Interrupted => e.error.unwrap_or("The download failed.").into(),
    }
}

fn row(e: &Entry, p: &Pal) -> Div {
    let id = e.id;
    let n = id.0 as usize;
    let mut actions: Vec<AnyElement> = Vec::new();
    let mut add = |label: &str, kind_id: &'static str, act: Act| {
        actions.push(button((kind_id, n), label, ButtonKind::Normal, true, p, act).into_any_element());
    };
    match e.state {
        DownloadState::InProgress => {
            add("Pause", "dl-pause", act(move |cx| send(cx, EngineCommand::PauseDownload(id))));
            add("Cancel", "dl-cancel", act(move |cx| send(cx, EngineCommand::CancelDownload(id))));
        }
        DownloadState::Paused => {
            add("Resume", "dl-resume", act(move |cx| send(cx, EngineCommand::ResumeDownload(id))));
            add("Cancel", "dl-cancel", act(move |cx| send(cx, EngineCommand::CancelDownload(id))));
        }
        DownloadState::Complete => {
            let path = e.location().to_path_buf();
            if !e.dangerous {
                let open = path.clone();
                add("Open", "dl-open", act(move |_| {
                    if !sys::shell_open(&open) {
                        tracing::warn!("could not open {}", open.display());
                    }
                }));
            }
            add("Show in folder", "dl-show", act(move |_| sys::show_in_folder(&path)));
        }
        DownloadState::Cancelled | DownloadState::Interrupted => {}
    }
    let bar = fraction(e.received, e.total).filter(|_| e.is_active()).map(|f| {
        div()
            .h(px(3.))
            .w_full()
            .rounded_full()
            .bg(p.border)
            .child(div().h_full().w(relative(f)).rounded_full().bg(p.accent))
    });
    div()
        .flex()
        .flex_col()
        .gap(px(4.))
        .px(px(12.))
        .py(px(8.))
        .border_b_1()
        .border_color(p.border)
        .child(div().truncate().text_color(p.text).font_weight(FontWeight::MEDIUM).child(SharedString::from(e.name.clone())))
        .child(note(status_line(e), p))
        .children(bar)
        .when(e.dangerous, |d| d.child(error_text(DANGEROUS_NOTE, p)))
        .when(!actions.is_empty(), |d| d.child(div().flex().flex_wrap().gap(px(6.)).children(actions)))
}

fn rows(cx: &App, p: &Pal) -> Vec<AnyElement> {
    // Only a row created within the last animation period gets an animation element.
    let dur = crate::motion::config(cx).duration(veil_motion::Category::Hover);
    cx.try_global::<DownloadManager>()
        .map(|m| {
            m.items
                .iter()
                .map(|e| {
                    let el = row(e, p);
                    if !dur.is_zero() && e.added.elapsed() < dur {
                        el.with_animation(("dl-in", e.id.0 as usize), Animation::new(dur), |d, t| {
                            d.opacity(t).mt(px(-6.0 * (1.0 - t)))
                        })
                        .into_any_element()
                    } else {
                        el.into_any_element()
                    }
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Popover content: header, list and "Clear finished".
pub(crate) fn panel(cx: &App) -> impl IntoElement {
    let p = Pal::new(cx.theme());
    let rows = rows(cx, &p);
    let any_finished = cx.try_global::<DownloadManager>().is_some_and(|m| m.items.iter().any(|e| !e.is_active()));
    let body = if rows.is_empty() {
        div().p(px(12.)).child(note("No downloads in this session.", &p)).into_any_element()
    } else {
        div().id("downloads-list").max_h(px(320.)).overflow_y_scroll().children(rows).into_any_element()
    };
    // The popover frame (surface, border, radius, shadow) is drawn by the window.
    div()
        .w_full()
        .flex()
        .flex_col()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .px(px(16.))
                .py(px(12.))
                .border_b_1()
                .border_color(p.border)
                .child(heading("Downloads", &p))
                .child(button("dl-clear", "Clear finished", ButtonKind::Normal, any_finished, &p, act(clear_finished))),
        )
        .child(body)
        .child(
            div().flex().justify_end().px(px(16.)).py(px(12.)).child(button(
                "dl-show-all",
                "Show all downloads",
                ButtonKind::Normal,
                true,
                &p,
                Rc::new(|_window, cx| {
                    crate::app::open_route_in_active_window(cx, veil_core::routes::Route::Downloads);
                }),
            )),
        )
}

