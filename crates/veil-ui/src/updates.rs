//! Automatic updates (D-021): the app-level updater service.
//!
//! - `init(cx)` (after the first window): when `settings.updates.auto_check`, one check a few
//!   seconds after startup and then every 24 h. With the setting off there is no network
//!   activity at all; only an explicit [`check_now`] (Settings > About) checks.
//! - A newer, not skipped version shows a discreet card (`card.rs`) in the bottom-right corner
//!   of the active browser window: **Update** downloads (progress in the card, cancellable),
//!   **Restart to update** applies and quits, **Later** hides it, **Skip this version** stores
//!   `settings.updates.skipped_version`. Nothing is downloaded or installed without the click.
//! - All network and file work (`veil-update`) runs on background threads; every state change
//!   goes through the UI thread and is visible via [`status`].
//!
//! Settings > About: call [`check_now`] from "Check for updates", render [`status`] and
//! [`current_version`], and call [`settings_changed`] after the auto-check toggle changed
//! (`app::update_settings` already does, so nothing else is needed for the toggle).

mod card;
mod sys;

use std::{
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, SystemTime},
};

use gpui::{
    AnyWindowHandle, App, AppContext, Bounds, DisplayId, Global, WindowBounds, WindowHandle, WindowKind, WindowOptions, point, px, size,
};
use veil_update::Release;

use crate::app::AppState;
use card::{CARD_H, CARD_W, Card};

/// Delay of the startup check: the first window and its session restore come first.
const STARTUP_DELAY: Duration = Duration::from_secs(8);
const CHECK_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);
const CARD_MARGIN: f32 = 16.0;
/// After "Restart to update", the app is force-quit if the windows have not closed by then.
const QUIT_FALLBACK: Duration = Duration::from_secs(10);

/// What the updater knows about a release (all fields from the signed manifest).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Info {
    pub version: String,
    pub notes: String,
    pub size: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Status {
    /// Nothing checked yet in this session.
    Idle,
    Checking,
    /// The last check found nothing newer (or only a skipped version).
    UpToDate,
    /// The check itself failed (offline, bad signature, ...).
    CheckFailed(String),
    Available(Info),
    Downloading { info: Info, done: u64, total: u64 },
    /// Downloaded and verified; waiting for the user's restart.
    Ready(Info),
    DownloadFailed(String),
}

#[derive(Default)]
struct Service {
    status: Option<Status>,
    release: Option<Release>,
    installer: Option<PathBuf>,
    last_checked: Option<SystemTime>,
    /// "Later" / "Close": the card stays hidden until the next check or [`check_now`].
    hidden: bool,
    /// An automatic check has been scheduled/run (so enabling the setting later starts one).
    auto_started: bool,
    cancel: Option<Arc<AtomicBool>>,
    card: Option<CardWindow>,
}

struct CardWindow {
    handle: WindowHandle<Card>,
    hwnd: isize,
}

impl Global for Service {}

fn svc(cx: &mut App) -> &mut Service {
    cx.default_global::<Service>()
}

fn set_status(cx: &mut App, s: Status) {
    svc(cx).status = Some(s);
    sync_card(cx);
    cx.refresh_windows();
}

// ---- public API (Settings > About) ----------------------------------------------------------

pub(crate) fn current_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// Current state; cheap, call from `render`.
pub(crate) fn status(cx: &App) -> Status {
    cx.try_global::<Service>().and_then(|s| s.status.clone()).unwrap_or(Status::Idle)
}


/// "Check for updates": an explicit user request, so it runs even with auto-check off and
/// ignores a skipped version. While a download is running or a verified update waits, it
/// just brings the card back.
pub(crate) fn check_now(cx: &mut App) {
    match status(cx) {
        Status::Checking | Status::Downloading { .. } => {}
        Status::Available(_) | Status::Ready(_) | Status::DownloadFailed(_) => {
            svc(cx).hidden = false;
            sync_card(cx);
        }
        _ => start_check(cx, true),
    }
}

/// Call after settings changed: turning auto-check on starts the first automatic check.
pub(crate) fn settings_changed(cx: &mut App) {
    if cx.try_global::<Service>().is_some() && crate::app::settings(cx).updates.auto_check && !svc(cx).auto_started {
        svc(cx).auto_started = true;
        start_check(cx, false);
    }
}

// ---- lifecycle --------------------------------------------------------------------------------

/// Called once after the first window opened.
pub(crate) fn init(cx: &mut App) {
    cx.set_global(Service::default());
    // Test instances (driven by scripts/veil-test.ps1, which sets VEIL_TEST_STATE) never contact
    // GitHub on their own; QA of this feature points VEIL_UPDATE_FEED at a local feed instead.
    if std::env::var_os("VEIL_TEST_STATE").is_some() && std::env::var_os(veil_update::FEED_ENV).is_none() {
        tracing::info!("update checks disabled in a test instance (no VEIL_UPDATE_FEED)");
        return;
    }
    if crate::app::settings(cx).updates.auto_check {
        svc(cx).auto_started = true;
    }
    cx.spawn(async move |cx| {
        cx.background_executor().timer(STARTUP_DELAY).await;
        loop {
            let ok = cx.update(|cx| {
                if crate::app::settings(cx).updates.auto_check {
                    svc(cx).auto_started = true;
                    start_check(cx, false);
                }
            });
            if ok.is_err() {
                break;
            }
            cx.background_executor().timer(CHECK_INTERVAL).await;
        }
    })
    .detach();
}

fn start_check(cx: &mut App, manual: bool) {
    if matches!(status(cx), Status::Checking | Status::Downloading { .. } | Status::Ready(_)) {
        return;
    }
    set_status(cx, Status::Checking);
    cx.spawn(async move |cx| {
        let result = cx.background_executor().spawn(async { veil_update::check(current_version()) }).await;
        let _ = cx.update(|cx| finish_check(cx, result, manual));
    })
    .detach();
}

fn finish_check(cx: &mut App, result: Result<Option<Release>, veil_update::UpdateError>, manual: bool) {
    svc(cx).last_checked = Some(SystemTime::now());
    match result {
        Ok(Some(rel)) => {
            let skipped = crate::app::settings(cx).updates.skipped_version.clone();
            if !manual && skipped == rel.version {
                tracing::info!(version = %rel.version, "update skipped by the user");
                set_status(cx, Status::UpToDate);
                return;
            }
            let info = Info { version: rel.version.clone(), notes: rel.notes.clone(), size: rel.size };
            let s = svc(cx);
            s.release = Some(rel);
            s.hidden = false;
            set_status(cx, Status::Available(info));
        }
        Ok(None) => set_status(cx, Status::UpToDate),
        Err(e) => {
            tracing::warn!("update check failed: {e}");
            set_status(cx, Status::CheckFailed(e.to_string()));
        }
    }
}

// ---- card actions ---------------------------------------------------------------------------

/// Progress shared with the download thread.
#[derive(Default)]
struct Progress {
    done: AtomicU64,
    total: AtomicU64,
    result: Mutex<Option<Result<PathBuf, (String, bool)>>>,
}

pub(super) fn begin_download(cx: &mut App) {
    let Some(release) = svc(cx).release.clone() else { return };
    if matches!(status(cx), Status::Downloading { .. }) {
        return;
    }
    let info = Info { version: release.version.clone(), notes: release.notes.clone(), size: release.size };
    let cancel = Arc::new(AtomicBool::new(false));
    let s = svc(cx);
    s.cancel = Some(cancel.clone());
    s.hidden = false;
    set_status(cx, Status::Downloading { info: info.clone(), done: 0, total: release.size });

    let progress = Arc::new(Progress::default());
    let (p2, c2) = (progress.clone(), cancel.clone());
    let spawned = std::thread::Builder::new().name("veil-update-download".into()).spawn(move || {
        let p3 = p2.clone();
        let r = veil_update::download(
            &release,
            move |d, t| {
                p3.done.store(d, Ordering::Relaxed);
                p3.total.store(t, Ordering::Relaxed);
            },
            &c2,
        );
        let r = r.map_err(|e| (e.to_string(), matches!(e, veil_update::UpdateError::Cancelled)));
        *p2.result.lock().unwrap_or_else(|e| e.into_inner()) = Some(r);
    });
    if let Err(e) = spawned {
        set_status(cx, Status::DownloadFailed(e.to_string()));
        return;
    }
    // Poll the shared progress at 10 Hz, only while the download runs.
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor().timer(Duration::from_millis(100)).await;
            let finished = cx.update(|cx| {
                if let Some(r) = progress.result.lock().unwrap_or_else(|e| e.into_inner()).take() {
                    finish_download(cx, &info, r);
                    return true;
                }
                if matches!(status(cx), Status::Downloading { .. }) {
                    let (done, total) = (progress.done.load(Ordering::Relaxed), progress.total.load(Ordering::Relaxed));
                    if total > 0 {
                        set_status(cx, Status::Downloading { info: info.clone(), done, total });
                    }
                }
                false
            });
            if finished.unwrap_or(true) {
                break;
            }
        }
    })
    .detach();
}

fn finish_download(cx: &mut App, info: &Info, result: Result<PathBuf, (String, bool)>) {
    svc(cx).cancel = None;
    match result {
        Ok(path) => {
            svc(cx).installer = Some(path);
            svc(cx).hidden = false;
            set_status(cx, Status::Ready(info.clone()));
        }
        Err((_, true)) => set_status(cx, Status::Available(info.clone())),
        Err((msg, false)) => {
            tracing::warn!("update download failed: {msg}");
            set_status(cx, Status::DownloadFailed(msg));
        }
    }
}

pub(super) fn cancel_download(cx: &mut App) {
    if let Some(c) = &svc(cx).cancel {
        c.store(true, Ordering::Relaxed);
    }
}

pub(super) fn later(cx: &mut App) {
    svc(cx).hidden = true;
    sync_card(cx);
}

pub(super) fn skip(cx: &mut App) {
    if let Status::Available(i) = status(cx) {
        crate::app::update_settings(cx, |s| s.updates.skipped_version = i.version.clone());
        let s = svc(cx);
        s.release = None;
        set_status(cx, Status::UpToDate);
    }
}

/// Starts the verified setup and quits VEIL cleanly (every window closes through the normal
/// path, so the session is saved and restored by the relaunched browser).
pub(super) fn restart(cx: &mut App) {
    let Some(path) = svc(cx).installer.clone() else { return };
    if let Err(e) = veil_update::apply(&path) {
        set_status(cx, Status::DownloadFailed(format!("Setup could not be started: {e}")));
        return;
    }
    tracing::info!("update setup started; closing Unlisted");
    svc(cx).hidden = true;
    sync_card(cx);
    let windows = cx.global::<AppState>().windows.clone();
    for w in windows {
        let _ = w.update(cx, |bw, window, cx| {
            if !bw.is_closing() {
                bw.run(crate::shortcuts::Cmd::CloseWindow, window, cx);
            }
        });
    }
    if cx.global::<AppState>().windows.is_empty() {
        cx.quit();
        return;
    }
    cx.spawn(async move |cx| {
        cx.background_executor().timer(QUIT_FALLBACK).await;
        let _ = cx.update(|cx| cx.quit());
    })
    .detach();
}

// ---- the card window --------------------------------------------------------------------------

fn card_wanted(cx: &mut App) -> bool {
    let s = svc(cx);
    !s.hidden && matches!(s.status, Some(Status::Available(_) | Status::Downloading { .. } | Status::Ready(_) | Status::DownloadFailed(_)))
}

/// Opens or closes the card to match the status.
fn sync_card(cx: &mut App) {
    let wanted = card_wanted(cx);
    let open = card_open(cx);
    match (wanted, open) {
        (true, false) => open_card(cx),
        (false, true) => {
            if let Some(c) = svc(cx).card.take() {
                let _ = c.handle.update(cx, |_, window, _| window.remove_window());
            }
        }
        (false, false) => svc(cx).card = None,
        (true, true) => {}
    }
}

/// True while the card window exists (a closed window's handle fails to update).
fn card_open(cx: &mut App) -> bool {
    let Some(handle) = svc(cx).card.as_ref().map(|c| c.handle) else { return false };
    handle.update(cx, |_, _, _| ()).is_ok()
}

struct Owner {
    hwnd: isize,
    bounds: Bounds<gpui::Pixels>,
    display: Option<DisplayId>,
}

/// The active browser window (any live one when none is active).
fn owner(cx: &mut App) -> Option<Owner> {
    let windows = cx.global::<AppState>().windows.clone();
    let active = cx.active_window();
    let live: Vec<_> = windows.into_iter().filter(|w| w.read(cx).map(|bw| !bw.is_closing()).unwrap_or(false)).collect();
    let target = live.iter().find(|w| active.is_some_and(|a| a == AnyWindowHandle::from(**w))).or(live.last()).copied()?;
    target
        .update(cx, |_, window, cx| Owner {
            hwnd: crate::platform::hwnd_of(window),
            bounds: window.bounds(),
            display: window.display(cx).map(|d| d.id()),
        })
        .ok()
}

fn open_card(cx: &mut App) {
    let Some(owner) = owner(cx) else { return };
    let (w, h) = (px(CARD_W), px(CARD_H));
    let origin = point(
        owner.bounds.origin.x + owner.bounds.size.width - w - px(CARD_MARGIN),
        owner.bounds.origin.y + owner.bounds.size.height - h - px(CARD_MARGIN),
    );
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds { origin, size: size(w, h) })),
        display_id: owner.display,
        titlebar: None,
        // Never steals focus: the user may be typing.
        focus: false,
        show: true,
        kind: WindowKind::PopUp,
        is_movable: false,
        is_resizable: false,
        is_minimizable: false,
        ..Default::default()
    };
    match cx.open_window(options, |_, cx| cx.new(|_| Card)) {
        Ok(handle) => {
            let Ok(hwnd) = handle.update(cx, |_, window, _| crate::platform::hwnd_of(window)) else { return };
            sys::set_owner(hwnd, owner.hwnd);
            sys::follow(hwnd, owner.hwnd, CARD_MARGIN);
            svc(cx).card = Some(CardWindow { handle, hwnd });
            follow_owner(cx, hwnd);
        }
        Err(e) => tracing::error!("failed to open the update card: {e}"),
    }
}

/// While the card is visible, keeps it in the owner's corner (the user may move or resize the
/// browser window, or close it: then another window becomes the owner). Ends with the card.
fn follow_owner(cx: &mut App, mine: isize) {
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor().timer(Duration::from_millis(400)).await;
            let alive = cx.update(|cx| {
                // A card that was closed and reopened has a new HWND and its own loop.
                let Some(card_hwnd) = svc(cx).card.as_ref().map(|c| c.hwnd).filter(|h| *h == mine) else { return false };
                let open = card_open(cx);
                if !open {
                    svc(cx).card = None;
                    return false;
                }
                match owner(cx) {
                    Some(o) => {
                        sys::set_owner(card_hwnd, o.hwnd);
                        sys::follow(card_hwnd, o.hwnd, CARD_MARGIN);
                        true
                    }
                    None => {
                        // No browser window left: nothing to attach to.
                        if let Some(c) = svc(cx).card.take() {
                            let _ = c.handle.update(cx, |_, window, _| window.remove_window());
                        }
                        false
                    }
                }
            });
            if !alive.unwrap_or(false) {
                break;
            }
        }
    })
    .detach();
}
