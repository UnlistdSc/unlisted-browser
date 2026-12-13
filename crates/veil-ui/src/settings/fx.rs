//! Motion and depth helpers shared by the secondary surfaces (welcome flow, Settings, the
//! library pages, palette, dialogs and cards).
//!
//! Every helper is one-shot: an entrance plays once when its element id first appears (a new
//! id, e.g. a bumped generation, replays it), a hover lift runs only for its duration after
//! the pointer state changes. Nothing here schedules frames while idle. Reduced motion keeps
//! the fades (shorter) and drops every translation and overshoot: `MotionConfig::travel` is 0
//! and durations come from the resolved config.
//!
//! TODO(design tokens): the elevation shadows and the stagger step are local constants until
//! `veil-design` exposes elevation / choreography tokens.

use std::time::Duration;

use gpui::{
    AnimationExt, AnyElement, BoxShadow, Div, ElementId, IntoElement, ParentElement, SharedString, Styled,
    div, point, prelude::*, px,
};
use veil_motion::{Category, Easing, MotionConfig, Spring};

use super::controls::{Pal, transition_t};

/// Delay between consecutive items of a staggered entrance.
pub(crate) const STAGGER_MS: u64 = 36;
/// Most items that get their own delay; later ones enter with the last.
const STAGGER_CAP: usize = 10;

/// Delayed, eased progress: 0 until `delay`, then `easing` over `dur`, within `total`.
fn delayed(easing: Easing, delay: Duration, dur: Duration, total: Duration) -> impl Fn(f32) -> f32 + 'static {
    let (delay, dur, total) = (delay.as_secs_f32(), dur.as_secs_f32().max(1e-3), total.as_secs_f32());
    move |t| {
        let local = ((t * total - delay) / dur).clamp(0.0, 1.0);
        easing.apply(local)
    }
}

/// Spring progress (0 to 1, may overshoot) over `secs`, ending exactly at 1. Never pass this
/// to `Animation::with_easing` (GPUI asserts eased progress is within 0..1): apply it to the
/// linear progress inside the animator, or sample it from wall time.
pub(crate) fn spring_progress(spring: Spring, secs: f32) -> impl Fn(f32) -> f32 + 'static {
    move |t| {
        if t >= 1.0 {
            return 1.0;
        }
        let (x, _) = spring.at(1.0, 0.0, f64::from(t * secs));
        (1.0 - x) as f32
    }
}

/// The springy settle used for knobs and selection marks: a small, quick overshoot.
pub(crate) fn knob_spring() -> Spring {
    Spring::from_coefficient(620.0, 30.0)
}

/// Staggered entrance: fade in and rise `rise` px, after `index * STAGGER_MS`.
/// `cat` picks the duration scale (Menu for lists, Dialog for page content).
pub(crate) fn enter<E>(el: E, id: impl Into<ElementId>, index: usize, rise: f32, cat: Category, cfg: &MotionConfig) -> AnyElement
where
    E: IntoElement + Styled + 'static,
{
    let dur = cfg.duration(cat);
    if dur.is_zero() {
        return el.into_any_element();
    }
    let delay = cfg.timed(cat, (index.min(STAGGER_CAP) as u64 * STAGGER_MS) as u32);
    let total = dur + delay;
    let rise = cfg.travel(rise);
    let ease = delayed(Easing::Enter, delay, dur, total);
    el.with_animation(id, gpui::Animation::new(total).with_easing(ease), move |d, t| d.opacity(t).top(px(rise * (1.0 - t))))
        .into_any_element()
}

/// Entrance with an explicit delay and duration (hero choreography), both scaled by the
/// Dialog speed knobs; fades only when motion is reduced.
pub(crate) fn enter_at<E>(el: E, id: impl Into<ElementId>, delay_ms: u32, dur_ms: u32, rise: f32, cfg: &MotionConfig) -> AnyElement
where
    E: IntoElement + Styled + 'static,
{
    let dur = cfg.timed(Category::Dialog, dur_ms);
    if dur.is_zero() {
        return el.into_any_element();
    }
    let delay = cfg.timed(Category::Dialog, delay_ms);
    let total = dur + delay;
    let rise = cfg.travel(rise);
    let ease = delayed(Easing::Enter, delay, dur, total);
    el.with_animation(id, gpui::Animation::new(total).with_easing(ease), move |d, t| d.opacity(t).top(px(rise * (1.0 - t))))
        .into_any_element()
}

/// Elevation shadow from the design tokens (`veil_design::Elevation`): `level` 0 =
/// flat, 1 = raised (resting card), 2 = floating (hovered card, popover), 3 = overlay (dialog).
pub(crate) fn shadow(level: u8, p: &Pal) -> Vec<BoxShadow> {
    use veil_design::Elevation;
    // Renaissance: floating surfaces (menus, popovers, palette, dialogs) get one subtle layer.
    if level >= 2 && crate::browser_window::renaissance() {
        return vec![BoxShadow {
            color: gpui::black().opacity(if p.dark { 0.35 } else { 0.14 }),
            offset: point(px(0.), px(2.)),
            blur_radius: px(8.),
            spread_radius: px(0.),
        }];
    }
    let e = match level {
        0 => Elevation::Flat,
        1 => Elevation::Raised,
        2 => Elevation::Floating,
        _ => Elevation::Overlay,
    };
    let appearance = if p.dark { veil_design::Appearance::Dark } else { veil_design::Appearance::Light };
    e.shadows(appearance)
        .into_iter()
        .map(|s| BoxShadow {
            color: crate::theme::hsla(s.color),
            offset: point(px(s.x), px(s.y)),
            blur_radius: px(s.blur),
            spread_radius: px(s.spread),
        })
        .collect()
}

/// Eased 0..1 progress of a boolean state under `key` (1 = on), sampled from wall time while
/// a change is in flight (the owning window must call `controls::pump`).
pub(crate) fn toward(key: &str, on: bool, dur: Duration, easing: Easing) -> f32 {
    match transition_t(key, u32::from(on), dur) {
        Some((t, _)) => {
            let e = easing.apply(t);
            if on { e } else { 1.0 - e }
        }
        None => f32::from(u8::from(on)),
    }
}

/// A keycap: `Ctrl`, `K`, ... in the mono font, on a faint raised tile.
pub(crate) fn kbd(text: impl Into<SharedString>, mono: SharedString, p: &Pal) -> Div {
    div()
        .h(px(18.))
        .min_w(px(18.))
        .px(px(5.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(veil_design::radius::CONTROL))
        .border_1()
        .border_color(p.border)
        .border_b_2()
        .bg(p.elevated)
        .font_family(mono)
        .text_size(px(11.))
        .line_height(px(12.))
        .text_color(p.text2)
        .child(text.into())
}

/// A chord like `Ctrl+Shift+T` as a row of keycaps.
pub(crate) fn chord(text: &str, mono: SharedString, p: &Pal) -> Div {
    let keys: Vec<String> = if text.len() > 1 { text.split('+').map(str::to_owned).collect() } else { vec![text.to_owned()] };
    div().flex().flex_none().items_center().gap(px(3.)).children(keys.into_iter().map(|k| kbd(k, mono.clone(), p)))
}

/// Mark for empty states: the glyph, muted, on no tile (no rings, no shadow: phase 2 keeps
/// decoration out of empty states).
pub(crate) fn empty_art(glyph: &'static str, p: &Pal) -> Div {
    div().size(px(48.)).flex_none().flex().items_center().justify_center().child(crate::assets::icon(glyph, 32., p.text3))
}

/// A centred empty state: illustration, title, one-line hint, optional action.
pub(crate) fn empty_state(glyph: &'static str, title: &str, hint: Option<&str>, p: &Pal) -> AnyElement {
    let cfg = super::controls::motion_cfg();
    let col = div()
        .w_full()
        .pt(px(72.))
        .flex()
        .flex_col()
        .items_center()
        .gap(px(4.))
        .child(empty_art(glyph, p))
        .child(
            div()
                .mt(px(12.))
                .text_size(px(15.))
                .line_height(px(22.))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(p.text)
                .child(SharedString::from(title.to_owned())),
        )
        .when_some(hint, |d, h| {
            d.child(
                div()
                    .max_w(px(360.))
                    .text_center()
                    .text_size(px(13.))
                    .line_height(px(19.))
                    .text_color(p.text3)
                    .child(SharedString::from(h.to_owned())),
            )
        });
    enter(col, SharedString::from(format!("empty:{title}")), 0, 8., Category::Dialog, &cfg)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// GPUI debug-asserts that eased progress is within 0..1: every curve handed to
    /// `with_easing` here must respect that. The spring overshoots (so it is applied inside
    /// the animator, never as the easing) and ends exactly at 1.
    #[test]
    fn easings_stay_in_unit_range_and_spring_settles() {
        let d = Duration::from_millis;
        let f = delayed(Easing::Enter, d(120), d(200), d(320));
        let g = delayed(Easing::Layout, d(0), d(200), d(200));
        for i in 0..=100 {
            let t = i as f32 / 100.0;
            assert!((0.0..=1.0).contains(&f(t)) && (0.0..=1.0).contains(&g(t)), "t = {t}");
        }
        assert!(f(0.2) < 1e-3, "nothing moves during the delay");
        let s = spring_progress(knob_spring(), 0.3);
        assert!((0..100).map(|i| s(i as f32 / 100.0)).any(|v| v > 1.0), "the knob spring overshoots");
        assert_eq!(s(1.0), 1.0);
    }
}
