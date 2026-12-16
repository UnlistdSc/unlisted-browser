//! One look for every floating surface: menus, popovers, the Shield and the downloads bubble
//! (docs/DESIGN_SYSTEM.md). The surface is the `lift` layer with the `line` edge, the panel
//! corner and one soft shadow; rows are 30 tall with the label left and the shortcut in Geist
//! Mono right; a separator is a thin line; a disabled row is dimmed. They open in 140 to 180 ms
//! (160 at the default speed), scaled by the Motion setting (`motion::nero_speed`), and as a
//! plain fade when motion is reduced.

use std::time::Duration;

use gpui::{AnyElement, App, Div, ElementId, Hsla, IntoElement, ParentElement, SharedString, Styled, div, px};

use crate::browser_window::RenaissanceTokens as Tokens;

/// Row height of a menu or popover list.
pub(crate) const ROW_H: f32 = 30.0;
/// Horizontal padding and icon-to-label gap of a row.
pub(crate) const ROW_PAD: f32 = 10.0;
pub(crate) const ROW_GAP: f32 = 11.0;
/// Padding of the surface around its rows.
pub(crate) const PAD: f32 = 4.0;
/// Opening time at the default speed, inside the 140 to 180 ms window of the design language.
pub(crate) const OPEN_MS: u64 = 160;
/// How far a surface rises while it opens.
pub(crate) const RISE: f32 = 4.0;

/// The floating surface: `pop` fill (`lift` on dark, white on light), `line` edge, panel corner,
/// soft shadow.
pub(crate) fn surface<T: Styled>(d: T, t: &Tokens) -> T {
    d.bg(t.pop).border_1().border_color(t.line).rounded(px(t.r_panel)).shadow(t.lift_shadow())
}

/// A row: height 34, padding 10, hover on the `hover` overlay. Compose with `.child(..)`.
pub(crate) fn row(t: &Tokens) -> Div {
    div().h(px(ROW_H)).flex_none().px(px(ROW_PAD)).flex().items_center().gap(px(ROW_GAP)).rounded(px((t.r_ctl - 2.0).max(0.0)))
}

/// The fill of a hovered or keyboard-selected row.
pub(crate) fn row_fill(t: &Tokens) -> Hsla {
    t.hover
}

/// The text colour of a row: dimmed when disabled.
pub(crate) fn row_text(t: &Tokens, enabled: bool) -> Hsla {
    if enabled { t.text } else { t.disabled }
}

/// A shortcut hint: Geist Mono, the key-hint size, muted.
pub(crate) fn kbd(text: impl Into<SharedString>, t: &Tokens) -> Div {
    div().flex_none().font_family(veil_design::nero::typography::MONO_FONT).text_size(px(t.kbd())).text_color(t.muted).child(text.into())
}

/// `ms` at the Motion speed: shorter when faster, zero when motion is off.
pub(crate) fn scaled(ms: u64, cx: &App) -> Duration {
    let speed = crate::motion::nero_speed(cx);
    if speed <= 0.0 {
        return Duration::ZERO;
    }
    Duration::from_millis((ms as f32 / speed.clamp(0.5, 2.0)).round() as u64)
}

/// Opening time: 160 ms at speed 1.
pub(crate) fn open_duration(cx: &App) -> Duration {
    scaled(OPEN_MS, cx)
}

/// Closing time: the design language's menu exit (140 ms at speed 1).
pub(crate) fn close_duration(cx: &App) -> Duration {
    scaled(veil_design::nero::motion::MENU_OUT, cx)
}

/// Opens `el` with the Nero entrance: opacity and a small rise (opacity only when reduced).
pub(crate) fn enter(el: Div, id: impl Into<ElementId>, cx: &App) -> AnyElement {
    use gpui::AnimationExt as _;
    let dur = open_duration(cx);
    if dur.is_zero() {
        return el.into_any_element();
    }
    let reduced = crate::motion::config(cx).reduced;
    let rise = if reduced { 0.0 } else { RISE };
    let curve = veil_design::nero::motion::GLIDE;
    el.with_animation(id, gpui::Animation::new(dur).with_easing(move |x| curve.apply(x)), move |d, x| d.opacity(x).mt(px(rise * (1.0 - x)))).into_any_element()
}
