//! All-time count of the requests the content blocker stopped in normal windows (D-035), for
//! the new tab page's stats card. Kept in `blocked-stats.txt` in the profile folder: two
//! numbers (the count and since when), nothing about the sites. Private windows never count.
//! Written at most every `SAVE_DELAY` after a change, off the UI thread.

use std::path::PathBuf;
use std::time::Duration;

use gpui::{App, Global};

use crate::app::AppState;

const FILE: &str = "blocked-stats.txt";
const SAVE_DELAY: Duration = Duration::from_secs(5);
/// Estimated time a page spends on one blocked request (load, script, layout). An estimate,
/// labelled as one on the page.
#[allow(dead_code)] // for the full statistics in the Shield (the new tab page shows only the count)
pub(crate) const MS_PER_REQUEST: u64 = 50;

#[derive(Default)]
struct Store {
    loaded: bool,
    total: u64,
    /// Unix seconds of the first count (0: none yet).
    since: i64,
    saving: bool,
}

impl Global for Store {}

fn path(cx: &App) -> Option<PathBuf> {
    cx.try_global::<AppState>().and_then(|s| s.settings_path.parent().map(|d| d.join(FILE)))
}

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

/// `total=…` and `since=…` lines; anything else is ignored.
fn parse(text: &str) -> (u64, i64) {
    let mut out = (0, 0);
    for line in text.lines() {
        match line.trim().split_once('=') {
            Some(("total", v)) => out.0 = v.trim().parse().unwrap_or(0),
            Some(("since", v)) => out.1 = v.trim().parse().unwrap_or(0),
            _ => {}
        }
    }
    out
}

fn format(total: u64, since: i64) -> String {
    format!("total={total}\nsince={since}\n")
}

fn ensure(cx: &mut App) {
    if !cx.has_global::<Store>() {
        cx.set_global(Store::default());
    }
    if cx.global::<Store>().loaded {
        return;
    }
    let read = path(cx).and_then(|p| std::fs::read_to_string(p).ok()).map(|t| parse(&t)).unwrap_or((0, 0));
    let s = cx.global_mut::<Store>();
    s.loaded = true;
    s.total = s.total.saturating_add(read.0);
    if s.since == 0 || (read.1 != 0 && read.1 < s.since) {
        s.since = read.1;
    }
}

/// Adds `n` blocked requests of a normal window.
pub(crate) fn add(cx: &mut App, n: u64) {
    if n == 0 {
        return;
    }
    ensure(cx);
    let s = cx.global_mut::<Store>();
    s.total = s.total.saturating_add(n);
    if s.since == 0 {
        s.since = now();
    }
    schedule_save(cx);
}

fn schedule_save(cx: &mut App) {
    if std::mem::replace(&mut cx.global_mut::<Store>().saving, true) {
        return;
    }
    cx.spawn(async move |cx| {
        cx.background_executor().timer(SAVE_DELAY).await;
        let job = cx.update(|cx| {
            let s = cx.global_mut::<Store>();
            s.saving = false;
            let text = format(s.total, s.since);
            path(cx).map(|p| (p, text))
        });
        if let Ok(Some((p, text))) = job {
            cx.background_executor()
                .spawn(async move {
                    if let Err(e) = std::fs::write(&p, text) {
                        tracing::warn!("blocked stats not saved: {e}");
                    }
                })
                .await;
        }
    })
    .detach();
}

/// The all-time count and since when (Unix seconds, 0 when nothing was counted yet).
pub(crate) fn totals(cx: &mut App) -> (u64, i64) {
    ensure(cx);
    let s = cx.global::<Store>();
    (s.total, s.since)
}

/// The Customize dialog's "Reset statistics".
pub(crate) fn reset(cx: &mut App) {
    ensure(cx);
    let s = cx.global_mut::<Store>();
    s.total = 0;
    s.since = 0;
    if let Some(p) = path(cx) {
        let _ = std::fs::remove_file(p);
    }
}

/// "2 h 5 min", "3 min", "40 s" for an estimated `ms`.
#[allow(dead_code)] // for the full statistics in the Shield (the new tab page shows only the count)
pub(crate) fn time_saved(ms: u64) -> String {
    let s = ms / 1000;
    match s {
        0..=59 => format!("{s} s"),
        60..=3599 => format!("{} min", s / 60),
        3600..=86_399 => format!("{} h {} min", s / 3600, (s % 3600) / 60),
        _ => format!("{} d {} h", s / 86_400, (s % 86_400) / 3600),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_round_trip_and_time() {
        assert_eq!(parse(&format(1234, 1_700_000_000)), (1234, 1_700_000_000));
        assert_eq!(parse("junk\ntotal = x\nsince=5"), (0, 5));
        assert_eq!(time_saved(40_000), "40 s");
        assert_eq!(time_saved(185_000), "3 min");
        assert_eq!(time_saved(7_500_000), "2 h 5 min");
        assert_eq!(time_saved(90_000_000), "1 d 1 h");
    }
}
