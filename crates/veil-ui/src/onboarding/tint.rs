//! Frame tint maths shared by every preview: the curated palette, and the paint layers a
//! `FrameTint` produces over a frame colour.
//!
//! The tint colours are blended with the frame colour on the CPU (opaque result), so the
//! GPU gradient interpolates between final colours and the preview is exact at every
//! intensity. Convention: `angle` is a CSS gradient angle (0 = towards the top, 90 = towards
//! the right, 180 = towards the bottom), the one GPUI's `linear_gradient` uses.

use gpui::{Background, Hsla, Rgba, linear_color_stop, linear_gradient, solid_background};
use veil_core::settings::FrameTint;

use crate::settings_window::settings::controls::mix;

/// Twelve tasteful colours: (name, `#RRGGBB`).
pub(crate) const PALETTE: [(&str, &str); 12] = [
    ("Rose", "#E5737F"),
    ("Tangerine", "#F0905A"),
    ("Amber", "#E8C55A"),
    ("Leaf", "#8FCB7A"),
    ("Teal", "#4FBFA5"),
    ("Sky", "#5BB5E0"),
    ("Cobalt", "#5B7FE8"),
    ("Violet", "#8B6FE8"),
    ("Orchid", "#C26FDB"),
    ("Pink", "#E86FA8"),
    ("Slate", "#8A94A6"),
    ("Sand", "#C9B79C"),
];

pub(crate) fn rgb_hsla((r, g, b): (u8, u8, u8)) -> Hsla {
    Rgba { r: f32::from(r) / 255.0, g: f32::from(g) / 255.0, b: f32::from(b) / 255.0, a: 1.0 }.into()
}

pub(crate) fn hex_hsla(hex: &str) -> Hsla {
    FrameTint::parse(hex).map_or(gpui::black(), rgb_hsla)
}

/// Paint layers (bottom to top) that tint `frame`. Empty = no tint (paint `frame` itself).
pub(crate) fn tint_layers(tint: &FrameTint, frame: Hsla) -> Vec<Background> {
    let k = f32::from(tint.intensity.min(100)) / 100.0;
    let c: Vec<Hsla> = tint.rgb().into_iter().map(|c| mix(frame, rgb_hsla(c), k)).collect();
    let angle = f32::from(tint.angle % 360);
    match c.as_slice() {
        [] => Vec::new(),
        [a] => vec![solid_background(*a)],
        [a, b] => vec![linear_gradient(angle, linear_color_stop(*a, 0.0), linear_color_stop(*b, 1.0))],
        [a, b, c3, ..] => {
            let mut clear = *c3;
            clear.a = 0.0;
            vec![
                // a -> b over the first half (b afterwards), then c fades in over the rest.
                linear_gradient(angle, linear_color_stop(*a, 0.0), linear_color_stop(*b, 0.5)),
                linear_gradient(angle, linear_color_stop(clear, 0.5), linear_color_stop(*c3, 1.0)),
            ]
        }
    }
}

/// Toggles `hex` in the colour list: remove when present, append when there is room, else
/// replace the last one.
pub(crate) fn toggle_color(colors: &mut Vec<String>, hex: &str) {
    if let Some(i) = colors.iter().position(|c| c.eq_ignore_ascii_case(hex)) {
        colors.remove(i);
    } else if colors.len() < FrameTint::MAX_COLORS {
        colors.push(hex.to_owned());
    } else if let Some(last) = colors.last_mut() {
        *last = hex.to_owned();
    }
}

/// Position (1-based) of `hex` in the colour list.
pub(crate) fn position_of(colors: &[String], hex: &str) -> Option<usize> {
    colors.iter().position(|c| c.eq_ignore_ascii_case(hex)).map(|i| i + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toggling_adds_removes_and_replaces_last() {
        let mut c = Vec::new();
        toggle_color(&mut c, "#111111");
        toggle_color(&mut c, "#222222");
        toggle_color(&mut c, "#333333");
        assert_eq!(c.len(), 3);
        toggle_color(&mut c, "#444444");
        assert_eq!(c, ["#111111", "#222222", "#444444"]);
        toggle_color(&mut c, "#222222");
        assert_eq!(c, ["#111111", "#444444"]);
        assert_eq!(position_of(&c, "#444444"), Some(2));
    }

    #[test]
    fn layer_count_follows_colour_count() {
        let frame = gpui::black();
        let mut t = FrameTint::default();
        assert!(tint_layers(&t, frame).is_empty());
        for (n, hex) in ["#112233", "#445566", "#778899"].into_iter().enumerate() {
            t.colors.push(hex.into());
            assert_eq!(tint_layers(&t, frame).len(), [1, 1, 2][n]);
        }
    }

    #[test]
    fn palette_is_valid() {
        for (_, hex) in PALETTE {
            assert!(FrameTint::parse(hex).is_some(), "{hex}");
        }
    }
}
