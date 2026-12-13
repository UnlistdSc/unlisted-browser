//! GPUI adapter for `veil-motion`.
//!
//! The resolved [`MotionConfig`] is an app-global, recomputed when settings or the theme
//! change (never polled). Every animation is one-shot or driven only while an `Animated`
//! value is in flight, so an idle window never repaints.

use std::time::{Duration, Instant};

use gpui::{Animation, App, Global, Window};
use veil_core::settings::MotionSettings;
use veil_motion::{Category, Easing, MotionConfig};

struct Resolved(MotionConfig);
impl Global for Resolved {}

/// Recompute the global config. The OS reduced-motion flag is read here only (startup and
/// settings/theme changes).
pub fn refresh(cx: &mut App, settings: &MotionSettings, user_reduced: bool) {
    // The user's own "Reduce motion" always applies; Windows' "Show animations" off applies
    // while `follow_system_reduced_motion` is on (`MotionConfig::resolve`).
    let mut s = *settings;
    if user_reduced {
        s.follow_system_reduced_motion = true;
    }
    let reduced = user_reduced || crate::platform::os_reduced_motion();
    cx.set_global(Resolved(MotionConfig::resolve(&s, reduced)));
}

/// Re-reads Windows' "Show animations" whenever the user changes it while the browser runs
/// (`WM_SETTINGCHANGE`, no polling) and repaints. Call once at startup.
pub fn watch_system(cx: &mut App) {
    let Some(rx) = crate::platform::watch_animation_setting() else { return };
    cx.spawn(async move |cx| {
        while rx.recv().await.is_ok() {
            if cx
                .update(|cx| {
                    let s = crate::app::settings(cx).clone();
                    refresh(cx, &s.motion, s.appearance.reduce_motion);
                    cx.refresh_windows();
                })
                .is_err()
            {
                break;
            }
        }
    })
    .detach();
}

/// The speed multiplier of the whole interface now: 0 when reduced motion is on (the user's
/// setting, or Windows' "Show animations" off while following the system), else the Motion
/// speed setting (`Settings::nero_motion_speed`).
#[allow(dead_code)] // read by the Nero shell animations (P2)
pub fn nero_speed(cx: &App) -> f32 {
    if config(cx).reduced { 0.0 } else { crate::app::settings(cx).nero_motion_speed() }
}

pub fn config(cx: &App) -> MotionConfig {
    cx.try_global::<Resolved>()
        .map_or_else(|| MotionConfig::resolve(&MotionSettings::default(), false), |r| r.0)
}

pub fn now() -> Instant {
    Instant::now()
}

/// Request another frame (call from `render` only while an animated value is in flight).
pub fn keep_animating(window: &mut Window) {
    window.request_animation_frame();
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Menu,
    Dialog,
}

fn category(kind: Kind) -> Category {
    match kind {
        Kind::Menu => Category::Menu,
        Kind::Dialog => Category::Dialog,
    }
}

pub fn duration(cx: &App, kind: Kind) -> Duration {
    config(cx).duration(category(kind))
}

/// An eased one-shot animation, or `None` when motion is off.
pub fn animation(cx: &App, kind: Kind, easing: Easing) -> Option<Animation> {
    let d = duration(cx, kind);
    (!d.is_zero()).then(|| Animation::new(d).with_easing(move |t| easing.apply(t)))
}
