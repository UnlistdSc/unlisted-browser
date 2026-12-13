//! Protected content (DRM, D-038), UI side.
//!
//! The engine reads `privacy.protected_content` once at start (it decides whether Chromium's
//! component updater, which fetches Widevine from Google, runs at all). This module keeps the
//! value the process started with, so Settings can offer **Restart now** when the switch no
//! longer matches, and restarts VEIL with the same profile.
//!
//! While protected content is off, a page that asks for Widevine gets a short toast with a
//! **Settings** action, at most once per site per session: many pages probe for DRM without
//! playing anything, so it never interrupts.

use std::collections::HashSet;
use std::time::Duration;

use gpui::{App, Global};
use veil_core::routes::{Route, SettingsSection};

use crate::app::AppState;
use crate::toast::{self, ToastKind};

/// How long the toast stays (longer than the default: it carries an action).
const TOAST_TTL: Duration = Duration::from_secs(8);
/// After "Restart now", the app is force-quit if the windows have not closed by then.
const QUIT_FALLBACK: Duration = Duration::from_secs(10);

struct State {
    at_start: bool,
    told: HashSet<String>,
}

impl Global for State {}

pub(crate) fn init(cx: &mut App, at_start: bool) {
    cx.set_global(State { at_start, told: HashSet::new() });
}

/// Whether this process started with protected content on.
pub(crate) fn running(cx: &App) -> bool {
    cx.try_global::<State>().is_some_and(|s| s.at_start)
}

/// A page asked for Widevine while protected content is off.
pub(crate) fn requested(cx: &mut App, host: String) {
    if running(cx) || cx.global::<AppState>().settings.privacy.protected_content {
        // On already, or turned on and waiting for the restart: Settings says so.
        return;
    }
    if !cx.has_global::<State>() || !cx.global_mut::<State>().told.insert(host.clone()) {
        return;
    }
    tracing::info!(%host, "page asked for protected content (off)");
    let action: toast::ToastAction = (
        "Settings".to_owned(),
        Box::new(|_, cx| crate::app::open_route_in_active_window(cx, Route::Settings(SettingsSection::Privacy))),
    );
    // Short: the toast is 320 px wide with its action.
    toast::show_for(cx, "Protected video is off.", ToastKind::Info, Some(action), TOAST_TTL);
}

/// Restarts VEIL with the same profile: starts the new process (it waits for this one to
/// exit before its engine starts, see `veil_cef::run`), then closes every window through the
/// normal path so the session is saved and restored.
pub(crate) fn restart(cx: &mut App) {
    let exe = match std::env::current_exe() {
        Ok(exe) => exe,
        Err(e) => {
            toast::show(cx, format!("Unlisted could not restart: {e}"), ToastKind::Error, None);
            return;
        }
    };
    // The profile id (D-032), not `AppState::profile` (the Chromium folder name, "Default").
    let profile = crate::profiles::current_id(cx);
    let mut cmd = std::process::Command::new(exe);
    cmd.arg(format!("{}={}", veil_engine::WAIT_PID_SWITCH, std::process::id()));
    if profile != veil_core::profiles::DEFAULT_ID {
        cmd.arg(format!("{}={profile}", veil_core::profiles::SWITCH));
    }
    // The relaunched browser restores its own session.
    cmd.env_remove("VEIL_START_URLS");
    if let Err(e) = cmd.spawn() {
        toast::show(cx, format!("Unlisted could not restart: {e}"), ToastKind::Error, None);
        return;
    }
    tracing::info!("restarting for protected content");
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
