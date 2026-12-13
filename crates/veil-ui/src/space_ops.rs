//! Space operations shared by the switcher and the settings page (D-022, PRD SPC-01): glyph,
//! reorder, create, edit and delete with propagation to every window.

use gpui::{AnyElement, App, FontWeight, Hsla, IntoElement, ParentElement, SharedString, Styled, div, px};
use veil_core::settings::{FrameTint, SpaceDef};

use crate::app::{self, AppState};

/// What the switcher shows for a space: its icon name (one of `assets::SPACE_ICONS`), else
/// the first letter of its name.
pub(crate) fn glyph(sp: &SpaceDef) -> String {
    let icon = sp.icon.trim();
    if crate::assets::is_space_icon(icon) {
        return icon.to_owned();
    }
    sp.name.trim().chars().next().map(|c| c.to_uppercase().collect()).unwrap_or_else(|| "?".to_owned())
}

/// Draws `glyph(..)`: the icon at `size` DIP in `color`, or the initial centred in a tinted
/// rounded square of the same size, so letters of any width line up with icons and favicons.
pub(crate) fn mark(glyph: &str, size: f32, color: Hsla) -> AnyElement {
    if crate::assets::is_space_icon(glyph) {
        crate::assets::space_icon(glyph, size, color).into_any_element()
    } else {
        div()
            .size(px(size))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px((size * 0.28).round()))
            .bg(color.opacity(0.16))
            .text_color(color)
            .text_size(px((size * 0.66).round()))
            .line_height(px(size))
            .font_weight(FontWeight::BOLD)
            .child(SharedString::from(glyph.to_owned()))
            .into_any_element()
    }
}

/// Moves a space one place towards the end (`forward`) or the start.
pub(crate) fn move_space(cx: &mut App, id: u32, forward: bool) {
    app::update_settings(cx, |s| {
        let Some(i) = s.spaces.iter().position(|x| x.id == id) else { return };
        let j = if forward { i + 1 } else { i.wrapping_sub(1) };
        if j < s.spaces.len() {
            s.spaces.swap(i, j);
        }
    });
}

/// Id of the space that receives the tabs of a deleted `id`: the first remaining one.
pub(crate) fn fallback_for(spaces: &[SpaceDef], id: u32) -> Option<u32> {
    spaces.iter().find(|s| s.id != id).map(|s| s.id)
}

/// Creates a space and returns its id.
pub(crate) fn create_space(cx: &mut App, name: &str, icon: &str, tint: Option<FrameTint>, theme: Option<String>) -> u32 {
    let mut id = 0;
    app::update_settings(cx, |s| {
        id = s.next_space_id();
        s.spaces.push(SpaceDef { id, name: name.to_owned(), icon: icon.to_owned(), tint, theme });
    });
    id
}

/// Rewrites a space in place.
pub(crate) fn update_space(cx: &mut App, def: SpaceDef) {
    app::update_settings(cx, move |s| {
        if let Some(x) = s.spaces.iter_mut().find(|x| x.id == def.id) {
            *x = def;
        }
    });
}

/// Deletes a space. Its tabs move to the first remaining space in every window (nothing is
/// closed), then the definition is removed. Must not run inside a window update.
pub(crate) fn delete_space(cx: &mut App, id: u32) {
    let Some(fallback) = fallback_for(&app::settings(cx).spaces, id) else { return };
    let windows = cx.global::<AppState>().windows.clone();
    for w in windows {
        let _ = w.update(cx, |bw, window, cx| bw.space_removed(id, fallback, window, cx));
    }
    app::update_settings(cx, |s| s.spaces.retain(|x| x.id != id));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sp(id: u32, name: &str, icon: &str) -> SpaceDef {
        SpaceDef { id, name: name.into(), icon: icon.into(), tint: None, theme: None }
    }

    #[test]
    fn glyph_is_icon_or_initial() {
        assert_eq!(glyph(&sp(1, "work", "")), "W");
        assert_eq!(glyph(&sp(1, "Work", "briefcase")), "briefcase");
        // Anything that is not a space icon (an old emoji, stray text) shows the initial.
        assert_eq!(glyph(&sp(1, "Work", "\u{1F4BC}")), "W");
        assert_eq!(glyph(&sp(1, "  ", "")), "?");
    }

    #[test]
    fn fallback_is_first_remaining() {
        let v = [sp(3, "a", ""), sp(7, "b", ""), sp(9, "c", "")];
        assert_eq!(fallback_for(&v, 3), Some(7));
        assert_eq!(fallback_for(&v, 7), Some(3));
        assert_eq!(fallback_for(&v[..1], 3), None);
    }
}
