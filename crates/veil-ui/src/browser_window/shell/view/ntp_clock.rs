//! The new tab page's clock in its five styles (Nero, prototype `#clock`).
//!
//! GPUI paints text in one solid colour: the Stacked clock's outlined minutes are the minutes
//! drawn eight times around their place in the outline colour with the page colour on top. The
//! big clocks carry no AM / PM: beside the digits it would push them off the page's middle. The
//! wipe that reveals a clock (entrance, style change) clips it from the left; the accent capsule
//! under it is "the bar" sweeping across.

use gpui::{Div, FontWeight, Hsla, ParentElement, SharedString, Styled, div, prelude::FluentBuilder, px, relative};
use veil_core::settings::ClockStyle;
use veil_design::nero::ntp as k;
use veil_design::nero::typography as ty;

use super::super::tokens::Tokens;

/// Stacked: outline width and strength (prototype `-webkit-text-stroke: 1.5px`, 55 %).
const STROKE: f32 = 1.5;
const STROKE_MIX: f32 = 0.55;

/// Colours of the clock on this page: the text, the page behind it (the Stacked minutes'
/// fill).
#[derive(Clone, Copy)]
pub(super) struct Ink {
    pub fg: Hsla,
    pub page: Hsla,
}

/// Font, size and line height of a style's big clock.
fn face(style: ClockStyle) -> (&'static str, f32, f32, FontWeight, bool) {
    match style {
        ClockStyle::Serif => (k::SERIF_FONT, k::CLOCK, k::CLOCK, FontWeight::NORMAL, true),
        ClockStyle::Mono => (ty::MONO_FONT, k::CLOCK_MONO, k::CLOCK_MONO, FontWeight::NORMAL, false),
        ClockStyle::Stacked => (ty::UI_FONT, k::CLOCK_STACKED, (k::CLOCK_STACKED * k::STACKED_LINE).round(), FontWeight::SEMIBOLD, false),
        // Grotesk: the light big clock of the site's mock (the lightest bundled weight).
        ClockStyle::Grotesk | ClockStyle::Minimal | ClockStyle::None => (ty::UI_FONT, k::CLOCK, k::CLOCK, FontWeight::NORMAL, false),
    }
}

/// One line of the clock in `style`'s face.
fn line(style: ClockStyle, text: SharedString, color: Hsla) -> Div {
    let (font, size, lh, weight, italic) = face(style);
    div()
        .flex_none()
        .whitespace_nowrap()
        .font_family(font)
        .text_size(px(size))
        .line_height(px(lh))
        .font_weight(weight)
        .when(italic, |d| d.italic())
        .text_color(color)
        .child(text)
}

/// The clock's text laid out for `style` (no wipe): the sizing copy when `ghost`.
fn body(style: ClockStyle, hours: &str, minutes: &str, ink: Ink, ghost: bool) -> Div {
    let clear = gpui::transparent_black();
    match style {
        ClockStyle::Stacked => {
            let (_, _, lh, _, _) = face(style);
            let hrs = line(style, hours.to_owned().into(), if ghost { clear } else { ink.fg });
            let mins: SharedString = minutes.to_owned().into();
            let mut m = div().relative().child(line(style, mins.clone(), clear));
            if !ghost {
                let stroke = Tokens::mix(ink.page, ink.fg, STROKE_MIX);
                for (dx, dy) in [(-1.0, 0.0), (1.0, 0.0), (0.0, -1.0), (0.0, 1.0), (-0.7, -0.7), (0.7, -0.7), (-0.7, 0.7), (0.7, 0.7)] {
                    m = m.child(line(style, mins.clone(), stroke).absolute().left(px(dx * STROKE)).top(px(dy * STROKE)));
                }
                m = m.child(line(style, mins, ink.page).absolute().left_0().top_0());
            }
            div().flex().flex_col().h(px(lh * 2.0)).child(hrs).child(m)
        }
        _ => line(style, format!("{hours}:{minutes}").into(), if ghost { clear } else { ink.fg }),
    }
}

/// The big clock of `style`, revealed from the left up to `wipe` (0..1), with "the bar"
/// sweeping under it while `sweep` is `Some((x, alpha))` (x: 0..1 across).
pub(super) fn big(style: ClockStyle, hours: &str, minutes: &str, ink: Ink, wipe: f32, sweep: Option<(f32, f32)>, t: &Tokens) -> Div {
    let digits = if wipe >= 0.999 {
        body(style, hours, minutes, ink, false)
    } else {
        // The ghost gives the size; the copy inside the clip is as wide as the ghost
        // (`relative(1 / wipe)` of a clip `wipe` wide). The clip reaches 10 % above and below
        // (prototype `inset(-10% ...)`) so nothing is cut vertically.
        let (_, size, _, _, _) = face(style);
        let pad = (size * 0.1).round();
        let mut d = div().relative().child(body(style, hours, minutes, ink, true));
        if wipe > 0.001 {
            d = d.child(
                div()
                    .absolute()
                    .left_0()
                    .top(px(-pad))
                    .bottom(px(-pad))
                    .w(relative(wipe))
                    .overflow_hidden()
                    .child(div().absolute().left_0().top(px(pad)).w(relative(1.0 / wipe)).child(body(style, hours, minutes, ink, false))),
            );
        }
        d
    };
    let mut wrap = div().relative().flex().flex_col().items_center().child(digits);
    if let Some((x, alpha)) = sweep
        && alpha > 0.001
    {
        let (_, h) = veil_design::nero::size::BAR_UNDER;
        wrap = wrap.child(
            div()
                .absolute()
                .bottom(px(-k::SWEEP_GAP))
                .left(relative(x))
                .ml(px(-k::SWEEP_W * x))
                .w(px(k::SWEEP_W))
                .h(px(h))
                .rounded(px(h))
                .bg(t.accent)
                .shadow(t.bar_glow())
                .opacity(alpha),
        );
    }
    wrap
}

/// The Minimal style: a small clock and the date at the page's top left.
pub(super) fn mini(time: &str, date: &str, ink: Ink, muted: Hsla) -> Div {
    div()
        .flex()
        .items_baseline()
        .gap(px(12.0))
        .child(
            div()
                .font_family(ty::UI_FONT)
                .text_size(px(k::MINI_CLOCK))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(ink.fg)
                .child(SharedString::from(time.to_owned())),
        )
        .child(div().text_size(px(k::MINI_DATE)).text_color(muted).child(SharedString::from(date.to_owned())))
}

/// The sample of a style in the Customize panel ("14:32"; Stacked on two lines).
pub(super) fn sample(style: ClockStyle, color: Hsla) -> Div {
    let d = div().text_color(color).line_height(px(k::PANEL_CLOCK)).font_weight(FontWeight::SEMIBOLD);
    match style {
        ClockStyle::Grotesk => d.font_family(ty::UI_FONT).text_size(px(k::PANEL_CLOCK)).child("14:32"),
        ClockStyle::Serif => d.font_family(k::SERIF_FONT).italic().font_weight(FontWeight::NORMAL).text_size(px(k::PANEL_CLOCK)).child("14:32"),
        ClockStyle::Mono => d.font_family(ty::MONO_FONT).text_size(px(k::PANEL_CLOCK_MONO)).child("14:32"),
        ClockStyle::Stacked => d.font_family(ty::UI_FONT).text_size(px(k::PANEL_CLOCK)).flex().flex_col().items_center().child("14").child("32"),
        ClockStyle::Minimal => d.font_family(ty::UI_FONT).text_size(px(k::PANEL_CLOCK_MINI)).child("14:32"),
        // No clock: an empty line of the same height.
        ClockStyle::None => d.h(px(k::PANEL_CLOCK)),
    }
}
