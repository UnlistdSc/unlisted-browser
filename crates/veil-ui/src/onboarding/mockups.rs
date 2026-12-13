//! Drawn mini browser windows used as previews (theme cards, layout cards, tint and corner
//! previews). Pure GPUI divs filled from a theme palette; nothing here touches the engine.

use gpui::{Div, Hsla, IntoElement, ParentElement, Styled, div, px};
use veil_core::settings::{FrameTint, Layout};
use veil_design::{Color, Theme};

use super::tint::tint_layers;
use crate::theme::hsla;

fn luma(c: Color) -> f32 {
    0.2126 * f32::from(c.r) + 0.7152 * f32::from(c.g) + 0.0722 * f32::from(c.b)
}

/// The frame colour of a theme: the darkest of window, sidebar and toolbar (D-019).
pub(crate) fn frame_color(t: &Theme) -> Hsla {
    let p = &t.palette;
    let toolbar = p.toolbar.unwrap_or(p.surface);
    hsla([p.window_bg, p.sidebar, toolbar].into_iter().min_by(|a, b| luma(*a).total_cmp(&luma(*b))).unwrap_or(p.window_bg))
}

pub(crate) struct Mock<'a> {
    pub theme: &'a Theme,
    pub layout: Layout,
    pub tint: &'a FrameTint,
    pub radius: u8,
    pub compact: bool,
    pub w: f32,
    pub h: f32,
}

fn bar(x: f32, y: f32, w: f32, h: f32, color: Hsla) -> Div {
    div().absolute().left(px(x)).top(px(y)).w(px(w)).h(px(h)).rounded(px((h / 2.0).min(3.0))).bg(color)
}

/// A drawn browser window. The tint covers the frame (sidebar, top band, gutters) and never
/// the page card, as in the real shell.
pub(crate) fn browser_mock(m: Mock<'_>) -> impl IntoElement {
    let p = &m.theme.palette;
    let frame = frame_color(m.theme);
    let (page, elevated, border) = (hsla(p.surface), hsla(p.elevated), hsla(p.border));
    let faint = hsla(p.text_muted).opacity(0.35);
    let (w, h) = (m.w, m.h);
    let vertical = m.layout != Layout::Horizontal;

    let tint_h = if vertical { h } else { (h * 0.27).round() };
    let layers = tint_layers(m.tint, frame);
    let mut root = div()
        .relative()
        .w(px(w))
        .h(px(h))
        .flex_none()
        .overflow_hidden()
        .rounded(px(veil_design::radius::PANEL))
        .border_1()
        .border_color(border)
        .bg(frame);
    // GPUI clips children to a rectangle, not to the rounded corners: round the layers too.
    for layer in layers {
        let l = div().absolute().left_0().top_0().w(px(w - 2.0)).h(px(tint_h - 2.0)).bg(layer);
        root = root.child(if vertical { l.rounded(px(veil_design::radius::PANEL)) } else { l.rounded_tl(px(veil_design::radius::PANEL)).rounded_tr(px(veil_design::radius::PANEL)) });
    }

    if vertical {
        let single = m.layout == Layout::Single;
        let side = (w * 0.26).round();
        let gutter = if m.compact { 0.0 } else { (w * 0.024).round().max(3.0) };
        // Single toolbar: no toolbar row, the card starts under the frame inset.
        let band = if single { gutter.max(3.0) } else { (h * 0.10).round().max(8.0) };
        // Navigation buttons, then the address field: at the top of the sidebar (single toolbar)
        // or in the toolbar row over the page.
        let nav_y = if single { 4.0 } else { band / 2.0 - 2.0 };
        for i in 0..3 {
            root = root.child(div().absolute().left(px(6.0 + 7.0 * i as f32)).top(px(nav_y)).size(px(4.0)).rounded_full().bg(faint));
        }
        let list_top = if single {
            root = root.child(bar(6.0, 12.0, side - 12.0, 8.0, elevated));
            26.0
        } else {
            let span = w - side;
            root = root.child(bar(side + span * 0.2, band / 2.0 - 3.5, span * 0.6, 7.0, elevated));
            band + 4.0
        };
        // Tab rows (the first is active).
        let rows = ((h - list_top - 8.0) / 12.0).floor().clamp(1.0, 5.0) as usize;
        for i in 0..rows {
            let y = list_top + 12.0 * i as f32;
            root = root.child(bar(6.0, y, side - 12.0, 8.0, if i == 0 { elevated } else { faint.opacity(0.5) }));
        }
        // Page card.
        let card_l = side + gutter;
        let card_t = band;
        let card_r = gutter;
        let card_b = gutter;
        let radius = f32::from(m.radius) * 0.5;
        let cw = (w - card_l - card_r).max(8.0);
        let ch = (h - card_t - card_b).max(8.0);
        root = root.child(page_card(card_l, card_t, cw, ch, radius, page, border, faint));
    } else {
        let strip = (h * 0.13).round().max(8.0);
        let bar_h = (h * 0.12).round().max(8.0);
        for i in 0..3 {
            let active = i == 0;
            root = root.child(bar(6.0 + 34.0 * i as f32, strip - 9.0, 30.0, 9.0, if active { page } else { faint.opacity(0.5) }));
        }
        root = root.child(bar(w * 0.2, strip + (bar_h - 7.0) / 2.0, w * 0.6, 7.0, elevated));
        let top = strip + bar_h;
        root = root.child(page_card(0.0, top, w - 2.0, h - top - 2.0, 0.0, page, border, faint).border_0().rounded_bl(px(veil_design::radius::PANEL)).rounded_br(px(veil_design::radius::PANEL)));
    }
    root
}

#[allow(clippy::too_many_arguments)]
fn page_card(l: f32, t: f32, w: f32, h: f32, radius: f32, fill: Hsla, border: Hsla, line: Hsla) -> Div {
    let mut card = div()
        .absolute()
        .left(px(l))
        .top(px(t))
        .w(px(w))
        .h(px(h))
        .overflow_hidden()
        .rounded(px(radius))
        .border_1()
        .border_color(border.opacity(0.6))
        .bg(fill);
    card = card.child(bar(8.0, 8.0, (w * 0.4).max(6.0), 5.0, line));
    card = card.child(bar(8.0, 18.0, (w * 0.7).max(6.0), 4.0, line.opacity(0.6)));
    card.child(bar(8.0, 26.0, (w * 0.55).max(6.0), 4.0, line.opacity(0.6)))
}
