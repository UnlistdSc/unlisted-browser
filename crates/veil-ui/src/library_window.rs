//! Host module of the History / Bookmarks / Downloads pages (`library/`). They are internal
//! `veil://history`, `veil://bookmarks` and `veil://downloads` tabs, not windows.

#[path = "library/mod.rs"]
pub(crate) mod library;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LibraryPage {
    History,
    Bookmarks,
    Downloads,
    Archive,
}

/// Palette for the internal pages and small surfaces: the classic theme palette, or the
/// Renaissance tokens (surface fill, divider borders, muted secondary text, radius 6/8).
pub(crate) fn pal(theme: &veil_design::Theme) -> crate::settings_window::settings::controls::Pal {
    use crate::browser_window::{RenaissanceTokens, renaissance_enabled};
    use veil_design::renaissance::metrics;
    let mut p = crate::settings_window::settings::controls::Pal::new(theme);
    if !renaissance_enabled() {
        return p;
    }
    let t = RenaissanceTokens::from_theme(theme);
    p.bg = t.canvas;
    p.surface = t.surface;
    p.sidebar = t.surface;
    p.elevated = t.surface;
    p.border = t.divider;
    p.text = t.text;
    p.text2 = t.muted;
    p.text3 = t.muted;
    p.accent = t.accent;
    p.accent_text = t.accent_text;
    p.danger = t.danger;
    p.ring = t.focus;
    p.radius_sm = metrics::RADIUS_SM;
    p.r_btn = metrics::RADIUS;
    p.r_input = metrics::RADIUS;
    p.r_menu = metrics::RADIUS_LG;
    p.r_dialog = metrics::RADIUS_LG;
    p.size = t.body();
    p.st.hover = t.hover;
    p.st.pressed = t.pressed;
    p.st.selected = t.selected;
    p.st.border_strong = t.divider;
    p
}

/// The empty state of our list pages: a glyph, what is missing and one hint, in the middle of the
/// space the list would take (a little above, where the eye rests).
pub(crate) fn empty_page(glyph: &'static str, title: &str, hint: Option<&str>, p: &crate::settings_window::settings::controls::Pal) -> gpui::AnyElement {
    use gpui::{FontWeight, IntoElement, ParentElement, SharedString, Styled, div, prelude::*, px};
    div()
        .size_full()
        .min_h(px(220.))
        .pb(px(96.))
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .text_center()
        .child(crate::assets::icon(glyph, 28., p.text3))
        .child(div().mt(px(14.)).text_size(px(15.)).line_height(px(22.)).font_weight(FontWeight::MEDIUM).text_color(p.text).child(SharedString::from(title.to_owned())))
        .when_some(hint, |d, h| d.child(div().mt(px(4.)).text_size(px(13.)).line_height(px(20.)).text_color(p.text3).child(SharedString::from(h.to_owned()))))
        .into_any_element()
}

impl LibraryPage {
    pub(crate) fn title(self) -> &'static str {
        match self {
            LibraryPage::History => "History",
            LibraryPage::Bookmarks => "Bookmarks",
            LibraryPage::Downloads => "Downloads",
            LibraryPage::Archive => "Archive",
        }
    }
}
