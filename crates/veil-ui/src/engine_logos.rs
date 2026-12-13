//! Monochrome search-engine glyphs, drawn for VEIL (no trademark bitmaps). They share the
//! 24 unit outline frame of the icon set (see `assets.rs`) and are painted as a mask tinted
//! with the text colour, so they follow every theme.

use gpui::{Hsla, Svg};

/// SVG body for the engine with this id, or None for an unknown id.
pub(crate) fn body(id: &str) -> Option<&'static str> {
    Some(match id {
        // G: open ring with the crossbar.
        "google" => r#"<path d="M17.7 6.3A8 8 0 1 0 20 12h-8"/>"#,
        // b: a stem with a faceted bowl.
        "bing" => r#"<path d="M8 3.5v14.2l4.3 2.6 6-3.5v-3.8l-6.2-2.3-2.2-3.4"/>"#,
        // Round badge with a duck: head, beak, back.
        "duckduckgo" => r#"<circle cx="12" cy="12" r="9"/><circle cx="11.2" cy="10" r="2.6"/><path d="M13.8 10.2l3 .9-3 1"/><path d="M7.4 17c0-3 1.8-4.6 4-4.6s3.2 1.1 3.2 2.6"/>"#,
        // Shield with a chevron.
        "brave" => r#"<path d="M12 3l7 2.5-.5 8c-.3 3-3.5 6-6.5 7.5-3-1.5-6.2-4.5-6.5-7.5l-.5-8z"/><path d="M9 10.5l3 2 3-2"/>"#,
        // Rounded square with a forward chevron.
        "startpage" => r#"<rect x="3.5" y="3.5" width="17" height="17" rx="5"/><path d="M10 8l4 4-4 4"/>"#,
        // Tree: crown and trunk.
        "ecosia" => r#"<circle cx="12" cy="9.5" r="6"/><path d="M12 21v-7.5"/><path d="M12 17l-3-2.8"/><path d="M12 15l3-2.8"/>"#,
        // Q: ring with a tail.
        "qwant" => r#"<circle cx="11.5" cy="11" r="7"/><path d="M13.5 13.5l6 6.5"/>"#,
        // K: stem with the two arms.
        "kagi" => r#"<path d="M8 4v16"/><path d="M17 4l-9 8.5"/><path d="M11 11.2l6.5 8.8"/>"#,
        _ => return None,
    })
}

/// The glyph for engine `id` at `size` DIP in `color` (a generic globe for unknown ids).
pub(crate) fn logo(id: &str, size: f32, color: Hsla) -> Svg {
    let name = if body(id).is_some() { format!("engine-{id}") } else { "globe".to_owned() };
    crate::assets::icon(&name, size, color)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_builtin_engine_has_a_logo() {
        for e in veil_core::omnibox::builtin_engines() {
            assert!(body(&e.id).is_some(), "{}", e.id);
        }
        assert!(body("nope").is_none());
    }
}
