//! The Unlisted mark in the interface (D-040): three offset bars from `veil_design::brand`,
//! drawn as plain quads in the text colour of where they sit, every edge on a whole pixel.

use gpui::{Div, FontWeight, Hsla, ParentElement, Styled, div, px};

/// The mark, `height` px tall.
pub(crate) fn mark(height: f32, color: Hsla) -> Div {
    let (width, height, bars) = veil_design::brand::mark_bars(height);
    bars.iter().fold(div().relative().flex_none().w(px(width)).h(px(height)), |d, b| {
        d.child(div().absolute().left(px(b[0])).top(px(b[1])).w(px(b[2] - b[0])).h(px(b[3] - b[1])).bg(color))
    })
}

/// The mark followed by the lower-case wordmark, as in the logo, in the interface's own face.
pub(crate) fn lockup(mark_height: f32, text_size: f32, color: Hsla) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px((mark_height * 0.5).round()))
        .text_size(px(text_size))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(color)
        .child(mark(mark_height, color))
        .child(veil_design::brand::WORDMARK)
}
