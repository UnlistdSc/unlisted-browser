//! First-run welcome flow (D-020): the `veil://welcome` page, opened in a tab of the first
//! browser window while `settings.needs_onboarding()`, and again from Settings, About. It is a
//! page of the browser, not a window of its own. Every choice is written to the live settings,
//! so the browser around it previews it.
//! Contract: `open(cx)` opens (or activates) the page; `open_if_needed(cx)` is the startup
//! hook. Finishing, skipping and closing the tab all complete the flow.

mod import_step;
mod mockups;
mod stage;
mod steps;
mod tint;
mod view;
mod widgets;

use gpui::App;
use veil_core::routes::Route;
use veil_core::settings::Settings;

pub(crate) use view::{Onboarding, OnboardingEvent};
pub(crate) use widgets::{Slider, TintPicker, TintTarget};

/// Startup hook: opens the flow when this profile has not completed it.
pub(crate) fn open_if_needed(cx: &mut App) {
    if cx.global::<crate::app::AppState>().settings.needs_onboarding() {
        open(cx);
    }
}

/// Opens the welcome page in the active browser window, or activates its tab.
pub(crate) fn open(cx: &mut App) {
    crate::app::open_route_in_active_window(cx, Route::Welcome);
}

/// Records that this welcome version was finished or skipped (idempotent).
pub(crate) fn mark_done(cx: &mut App) {
    if cx.global::<crate::app::AppState>().settings.onboarding_version != Settings::ONBOARDING_VERSION {
        crate::app::update_settings(cx, |s| s.onboarding_version = Settings::ONBOARDING_VERSION);
    }
}
