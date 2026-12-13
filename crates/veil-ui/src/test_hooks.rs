//! Dev-only UI test hooks (Obsidian PDR §4). Compiled only with the
//! `ui-test-hooks` feature, which is refused in release builds.
//!
//! * `dump_state`: every browser window reports its UI state (overlays, focus, blocked input,
//!   pending engine menus...) each frame; when it changes, the combined JSON is written to the
//!   file named by `VEIL_TEST_STATE`. Nothing is written when that variable is unset. Only UI
//!   structure is recorded: no page content, no URLs of other profiles, no typed text.
//! * `inject` / `screenshot`: done from outside by `scripts/veil-test.ps1`, which posts input
//!   messages to the test instance's own windows (the same message path as real OS input) and
//!   captures its HWND with PrintWindow.
//! * Not reachable from web content: no IPC, no network, no engine command.

#[cfg(not(debug_assertions))]
compile_error!("the `ui-test-hooks` feature is for debug builds only and must not ship");

use std::collections::BTreeMap;
use std::sync::{Mutex, OnceLock};

use serde_json::Value;

struct Hub {
    path: Option<std::path::PathBuf>,
    windows: BTreeMap<String, Value>,
    last: String,
}

static HUB: OnceLock<Mutex<Hub>> = OnceLock::new();
/// Bounds of named elements outside the browser shell (settings pages), window coordinates.
static PROBES: Mutex<BTreeMap<String, [f32; 4]>> = Mutex::new(BTreeMap::new());

/// An invisible element that records the bounds of its parent under `name` (dumped as `probes`).
pub(crate) fn probe(name: impl Into<String>) -> gpui::AnyElement {
    use gpui::{IntoElement, Styled};
    let name = name.into();
    gpui::canvas(
        move |b, _, _| {
            let r = [f32::from(b.origin.x), f32::from(b.origin.y), f32::from(b.size.width), f32::from(b.size.height)];
            if let Ok(mut m) = PROBES.lock()
                && m.get(&name) != Some(&r)
            {
                m.insert(name.clone(), r);
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
    .into_any_element()
}
static ENGINE_PROBE: OnceLock<fn() -> usize> = OnceLock::new();

fn hub() -> &'static Mutex<Hub> {
    HUB.get_or_init(|| {
        let path: Option<std::path::PathBuf> = std::env::var_os("VEIL_TEST_STATE").map(Into::into);
        if path.is_some() {
            // The engine count changes on the CEF thread without a UI frame: re-check it.
            std::thread::spawn(|| {
                loop {
                    std::thread::sleep(std::time::Duration::from_millis(200));
                    if let Ok(mut hub) = hub().lock() {
                        flush(&mut hub);
                    }
                }
            });
        }
        Mutex::new(Hub { path, windows: BTreeMap::new(), last: String::new() })
    })
}

/// The host (veil-desktop) supplies the engine's pending context-menu count.
pub fn set_engine_probe(probe: fn() -> usize) {
    let _ = ENGINE_PROBE.set(probe);
}

/// Pending engine context-menu callbacks, if the host installed the probe.
pub(crate) fn engine_pending_menus() -> Option<usize> {
    ENGINE_PROBE.get().map(|p| p())
}

/// Record one window's state; writes the combined dump when anything changed.
pub(crate) fn record(window: String, state: Value) {
    let Ok(mut hub) = hub().lock() else { return };
    if hub.path.is_none() {
        return;
    }
    hub.windows.insert(window, state);
    flush(&mut hub);
}

/// A window closed: drop its entry.
pub(crate) fn forget(window: &str) {
    let Ok(mut hub) = hub().lock() else { return };
    if hub.windows.remove(window).is_some() {
        flush(&mut hub);
    }
}

fn flush(hub: &mut Hub) {
    let probes = PROBES.lock().map(|m| m.clone()).unwrap_or_default();
    let dump = serde_json::json!({
        "windows": hub.windows,
        "probes": probes,
        "cef_pending_menu_callbacks": engine_pending_menus(),
    });
    let text = serde_json::to_string_pretty(&dump).unwrap_or_default();
    if text == hub.last {
        return;
    }
    if let Some(path) = &hub.path {
        // Write-then-rename so a reader never sees a half-written file.
        let tmp = path.with_extension("tmp");
        if std::fs::write(&tmp, &text).is_ok() {
            let _ = std::fs::rename(&tmp, path);
        }
    }
    hub.last = text;
}
