//! Sleep and archive service (D-022, PRD TAB-07 / TAB-08): once a minute every normal window
//! puts long-idle background tabs to sleep (renderer released, tab stays) and moves tabs that
//! were not used for `tabs.archive_after` into the archive (`veil://archive`).
//!
//! * One timer per app, one tick a minute; nothing else runs while idle. Settings changes
//!   take effect at the next tick (the tick reads the live settings).
//! * Selection is the pure [`plan`] over the tab model with an injected clock; the window
//!   applies it (`browser_window/organise.rs`).
//! * A tab whose page plays sound, uses the camera or microphone, or holds text the user
//!   typed neither sleeps nor archives (D-039): sleeping reloads the page and would lose
//!   all three. The state per engine view is tracked here from the engine's
//!   `AudioStateChanged`, `MediaCaptureChanged` and `TypedInputChanged` events.
//! * Memory pressure (D-039): while Windows reports at least [`PRESSURE_LOAD`] % of physical
//!   memory in use, tabs sleep after [`PRESSURE_SLEEP_MIN`] minutes instead of the setting
//!   (a shorter setting stays; "Never" stays never).
//! * Private windows neither archive nor sleep tabs (`BrowserWindow::run_organise`).
//!
//! Test builds (`ui-test-hooks`, debug only): `VEIL_TEST_CLOCK_SKEW_SECS` shifts the clock the
//! tick compares against, `VEIL_TEST_TICK_SECS` shortens the interval and
//! `VEIL_TEST_MEMORY_LOAD` replaces the measured memory load (percent).

use std::collections::HashSet;
use std::time::Duration;

use gpui::{App, Global};
use veil_core::settings::TabsSettings;
use veil_core::tabs::{TabId, TabModel, unix_now_ms};
use veil_engine::{EngineEvent, ViewId};

use crate::app::{self, AppState};

/// Interval of the sleep / archive check.
pub(crate) const TICK: Duration = Duration::from_secs(60);
/// Physical memory in use (percent) from which tabs sleep sooner.
pub(crate) const PRESSURE_LOAD: u32 = 85;
/// Minutes of idleness after which tabs sleep under memory pressure.
pub(crate) const PRESSURE_SLEEP_MIN: u16 = 5;

#[derive(Default)]
struct Service {
    /// Views playing sound, using the camera or microphone, or holding typed text.
    audible: HashSet<ViewId>,
    capturing: HashSet<ViewId>,
    typed: HashSet<ViewId>,
    /// Whether the last tick saw memory pressure (logged on change only).
    pressure: bool,
}

impl Service {
    fn keep_awake(&self) -> HashSet<ViewId> {
        self.audible.iter().chain(&self.capturing).chain(&self.typed).copied().collect()
    }
}

impl Global for Service {}

/// What one tick does to one window: tabs to put to sleep and tabs to archive (disjoint).
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Plan {
    pub sleep: Vec<TabId>,
    pub archive: Vec<TabId>,
}

/// Only web pages (and blank new tab pages, which are just closed) are archived: internal
/// pages stay open, and an address that cannot be restored would be lost.
fn archivable(model: &TabModel, id: TabId) -> bool {
    model.tab(id).is_some_and(|t| t.is_new_tab_page() || (t.route.is_none() && crate::library_window::library::restorable(&t.url)))
}

/// Selection of one tick. `keep_awake` answers per engine view (sound, camera or microphone,
/// typed text). A tab that is about to be archived is not put to sleep first.
pub(crate) fn plan(model: &TabModel, now_ms: i64, tabs: &TabsSettings, keep_awake: impl Fn(ViewId) -> bool) -> Plan {
    let is_busy = |id: TabId| model.tab(id).and_then(|t| t.view).is_some_and(&keep_awake);
    let archive: Vec<TabId> = tabs
        .archive_after
        .duration()
        .map(|after| model.archive_candidates(now_ms, after))
        .unwrap_or_default()
        .into_iter()
        .filter(|id| !is_busy(*id) && archivable(model, *id))
        .collect();
    let sleep = model
        .sleep_candidates(now_ms, tabs.sleep_after_min, &tabs.sleep_exceptions, is_busy)
        .into_iter()
        .filter(|id| !archive.contains(id))
        .collect();
    Plan { sleep, archive }
}

/// Starts the timer. Call once, after the first window exists.
pub(crate) fn init(cx: &mut App) {
    cx.default_global::<Service>();
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor().timer(interval()).await;
            let _ = cx.update(crate::online_photos::tick);
            if cx.update(tick).is_err() {
                break;
            }
        }
    })
    .detach();
}

fn set_flag(set: &mut HashSet<ViewId>, id: ViewId, on: bool) {
    if on {
        set.insert(id);
    } else {
        set.remove(&id);
    }
}

/// Keeps the keep-awake sets current. Called for every engine event before it is routed.
pub(crate) fn note_event(cx: &mut App, event: &EngineEvent) {
    match event {
        EngineEvent::AudioStateChanged { id, audible } => set_flag(&mut cx.default_global::<Service>().audible, *id, *audible),
        EngineEvent::MediaCaptureChanged { id, capturing } => {
            set_flag(&mut cx.default_global::<Service>().capturing, *id, *capturing)
        }
        EngineEvent::TypedInputChanged { id, typed } => set_flag(&mut cx.default_global::<Service>().typed, *id, *typed),
        EngineEvent::ViewClosed(id) => {
            let s = cx.default_global::<Service>();
            s.audible.remove(id);
            s.capturing.remove(id);
            s.typed.remove(id);
        }
        _ => {}
    }
}

/// The sleep threshold to use: the setting, or [`PRESSURE_SLEEP_MIN`] under memory pressure
/// when that is sooner. 0 (never) stays 0.
pub(crate) fn effective_sleep_after(setting_min: u16, memory_load: Option<u32>) -> u16 {
    let pressure = memory_load.is_some_and(|l| l >= PRESSURE_LOAD);
    if setting_min == 0 || !pressure { setting_min } else { setting_min.min(PRESSURE_SLEEP_MIN) }
}

fn tick(cx: &mut App) {
    let now = clock_now();
    let mut tabs = app::settings(cx).tabs.clone();
    let load = memory_load();
    let service = cx.default_global::<Service>();
    let pressure = load.is_some_and(|l| l >= PRESSURE_LOAD);
    if pressure != service.pressure {
        service.pressure = pressure;
        tracing::info!(load = load.unwrap_or(0), pressure, "memory pressure changed: tab sleep threshold adjusted");
    }
    tabs.sleep_after_min = effective_sleep_after(tabs.sleep_after_min, load);
    let keep_awake = service.keep_awake();
    let windows = cx.global::<AppState>().windows.clone();
    for w in windows {
        let _ = w.update(cx, |bw, window, cx| bw.run_organise(now, &tabs, &keep_awake, window, cx));
    }
}

#[cfg(not(feature = "ui-test-hooks"))]
fn interval() -> Duration {
    TICK
}

#[cfg(not(feature = "ui-test-hooks"))]
fn clock_now() -> i64 {
    unix_now_ms()
}

#[cfg(not(feature = "ui-test-hooks"))]
fn memory_load() -> Option<u32> {
    crate::platform::memory_load()
}

#[cfg(feature = "ui-test-hooks")]
fn memory_load() -> Option<u32> {
    match env_secs("VEIL_TEST_MEMORY_LOAD") {
        Some(l) => u32::try_from(l).ok(),
        None => crate::platform::memory_load(),
    }
}

#[cfg(feature = "ui-test-hooks")]
fn env_secs(name: &str) -> Option<i64> {
    std::env::var(name).ok()?.trim().parse().ok()
}

#[cfg(feature = "ui-test-hooks")]
fn interval() -> Duration {
    env_secs("VEIL_TEST_TICK_SECS").filter(|s| *s > 0).map_or(TICK, |s| Duration::from_secs(s as u64))
}

#[cfg(feature = "ui-test-hooks")]
fn clock_now() -> i64 {
    unix_now_ms() + env_secs("VEIL_TEST_CLOCK_SKEW_SECS").unwrap_or(0) * 1000
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::AtomicU64;
    use veil_core::settings::ArchiveAfter;
    use veil_core::tabs::OpenPosition;
    use veil_engine::{NativeWindow, PhysicalRect, StorageContext};

    const MIN: i64 = 60_000;
    const HOUR: i64 = 60 * MIN;

    fn model(private: bool) -> TabModel {
        let storage = if private { StorageContext::Private(1) } else { StorageContext::Profile("p".into()) };
        TabModel::new(NativeWindow(0), PhysicalRect::default(), storage, Arc::new(AtomicU64::new(1)))
    }

    /// Tabs a (active), b, c, d with finished page loads (sleep needs a settled view).
    fn four(m: &mut TabModel) -> [TabId; 4] {
        let ids: Vec<TabId> = ["https://a.test/", "https://b.test/", "https://c.test/", "https://d.test/"]
            .iter()
            .enumerate()
            .map(|(i, u)| m.open(u, OpenPosition::End, i == 0).0)
            .collect();
        for id in &ids {
            let v = m.tab(*id).and_then(|t| t.view).unwrap();
            m.apply_event(&EngineEvent::LoadingStateChanged { id: v, loading: false, can_go_back: false, can_go_forward: false });
        }
        [ids[0], ids[1], ids[2], ids[3]]
    }

    fn tabs(sleep_min: u16, archive: ArchiveAfter) -> TabsSettings {
        TabsSettings { sleep_after_min: sleep_min, archive_after: archive, ..TabsSettings::default() }
    }

    #[test]
    fn nothing_before_the_thresholds() {
        let mut m = model(false);
        four(&mut m);
        let t0 = unix_now_ms();
        let p = plan(&m, t0 + 10 * MIN, &tabs(30, ArchiveAfter::Hours24), |_| false);
        assert_eq!(p, Plan::default());
    }

    #[test]
    fn idle_background_tabs_sleep_but_never_the_active_one() {
        let mut m = model(false);
        let ids = four(&mut m);
        let t0 = unix_now_ms();
        let p = plan(&m, t0 + 31 * MIN, &tabs(30, ArchiveAfter::Hours24), |_| false);
        assert_eq!(p.sleep, vec![ids[1], ids[2], ids[3]]);
        assert!(p.archive.is_empty());
        // 0 = never sleep.
        assert!(plan(&m, t0 + 31 * MIN, &tabs(0, ArchiveAfter::Hours24), |_| false).sleep.is_empty());
    }

    #[test]
    fn busy_tabs_neither_sleep_nor_archive() {
        let mut m = model(false);
        let ids = four(&mut m);
        let t0 = unix_now_ms();
        let view = m.tab(ids[2]).and_then(|t| t.view).unwrap();
        let p = plan(&m, t0 + 25 * HOUR, &tabs(30, ArchiveAfter::Hours24), |v| v == view);
        assert_eq!(p.archive, vec![ids[1], ids[3]]);
        assert!(!p.sleep.contains(&ids[2]));
    }

    #[test]
    fn archive_wins_over_sleep_and_follows_the_setting() {
        let mut m = model(false);
        let ids = four(&mut m);
        let t0 = unix_now_ms();
        let p = plan(&m, t0 + 25 * HOUR, &tabs(30, ArchiveAfter::Hours24), |_| false);
        assert_eq!(p.archive, vec![ids[1], ids[2], ids[3]]);
        assert!(p.sleep.is_empty(), "tabs about to be archived are not put to sleep first");
        // Never: nothing archives, everything idle sleeps.
        let p = plan(&m, t0 + 25 * HOUR, &tabs(30, ArchiveAfter::Never), |_| false);
        assert!(p.archive.is_empty());
        assert_eq!(p.sleep.len(), 3);
        // 7 days: 25 h is not enough.
        assert!(plan(&m, t0 + 25 * HOUR, &tabs(30, ArchiveAfter::Days7), |_| false).archive.is_empty());
    }

    #[test]
    fn private_windows_never_archive() {
        let mut m = model(true);
        four(&mut m);
        let t0 = unix_now_ms();
        let p = plan(&m, t0 + 25 * HOUR, &tabs(30, ArchiveAfter::Hours24), |_| false);
        assert!(p.archive.is_empty());
        assert_eq!(p.sleep.len(), 3, "private tabs still sleep");
    }

    #[test]
    fn internal_pages_stay_open_and_blank_tabs_are_cleaned_up() {
        let mut m = model(false);
        four(&mut m);
        let t0 = unix_now_ms();
        let (settings, _) = m.open("unlisted://settings", OpenPosition::End, false);
        let (ntp, _) = m.open_new_tab(false);
        let p = plan(&m, t0 + 25 * HOUR, &tabs(30, ArchiveAfter::Hours24), |_| false);
        assert!(!p.archive.contains(&settings));
        assert!(p.archive.contains(&ntp));
    }

    #[test]
    fn memory_pressure_shortens_the_sleep_threshold_but_never_enables_it() {
        assert_eq!(effective_sleep_after(30, Some(50)), 30);
        assert_eq!(effective_sleep_after(30, None), 30);
        assert_eq!(effective_sleep_after(30, Some(PRESSURE_LOAD)), PRESSURE_SLEEP_MIN);
        assert_eq!(effective_sleep_after(240, Some(97)), PRESSURE_SLEEP_MIN);
        assert_eq!(effective_sleep_after(0, Some(99)), 0, "never stays never");
        assert_eq!(effective_sleep_after(3, Some(99)), 3, "a shorter setting stays");
    }

    #[test]
    fn every_keep_awake_signal_counts() {
        let mut s = Service::default();
        let (a, c, t) = (ViewId(1), ViewId(2), ViewId(3));
        set_flag(&mut s.audible, a, true);
        set_flag(&mut s.capturing, c, true);
        set_flag(&mut s.typed, t, true);
        assert_eq!(s.keep_awake(), HashSet::from([a, c, t]));
        set_flag(&mut s.typed, t, false);
        assert!(!s.keep_awake().contains(&t));
    }
}
