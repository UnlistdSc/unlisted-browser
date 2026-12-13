//! VEIL's monochrome reference palette (docs/DECISIONS.md D-018) and the installer's
//! geometry. Everything sits on a 4 px grid.

use gpui::Hsla;
use veil_design::{Color, Easing};

pub const BLACK: Color = Color::rgb(0x00, 0x00, 0x00);
pub const SURFACE: Color = Color::rgb(0x16, 0x16, 0x16);
pub const RAISED: Color = Color::rgb(0x20, 0x20, 0x20);
pub const RAISED_HOVER: Color = Color::rgb(0x2A, 0x2A, 0x2A);
pub const HAIRLINE: Color = Color::rgb(0x2E, 0x2E, 0x2E);
pub const MUTED_LINE: Color = Color::rgb(0x3A, 0x3A, 0x3A);
pub const TEXT: Color = Color::rgb(0xFF, 0xFF, 0xFF);
/// Secondary text. The only grey used for text on the #161616 pane (5.5:1).
pub const TEXT_2: Color = Color::rgb(0x8C, 0x8C, 0x8C);
pub const PRIMARY_HOVER: Color = Color::rgb(0xE6, 0xE6, 0xE6);
pub const PRIMARY_PRESS: Color = Color::rgb(0xCC, 0xCC, 0xCC);

pub fn c(color: Color) -> Hsla {
    gpui::rgba(color.to_u32()).into()
}

pub const WIN_W: f32 = 640.0;
pub const WIN_H: f32 = 480.0;
pub const TITLE_H: f32 = 40.0;
pub const PANE_PAD_X: f32 = 40.0;
pub const PANE_TOP: f32 = 64.0;
pub const FOOTER_PAD: f32 = 24.0;
pub const CONTROL_H: f32 = 36.0;
/// Controls: the design system's control radius (6 px since D-027).
pub const RADIUS: f32 = veil_design::radius::CONTROL;
pub const CAPTION_W: f32 = 46.0;

/// Motion: screen content fades in (opacity only); the progress bar eases toward its target.
pub const SCREEN_MS: u64 = 120;

pub fn ease(t: f32) -> f32 {
    Easing::STANDARD.apply(t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_contrast_meets_aa() {
        for (fg, bg, min) in [
            (TEXT, SURFACE, 7.0),
            (TEXT, BLACK, 7.0),
            (TEXT_2, SURFACE, 4.5),
            (TEXT_2, RAISED, 4.5),
                        (BLACK, TEXT, 7.0),
        ] {
            let r = fg.contrast_ratio(bg);
            assert!(r >= min, "{} on {}: {r:.2}", fg.to_hex(), bg.to_hex());
        }
    }

    #[test]
    fn geometry_on_4px_grid() {
        for v in [WIN_W, WIN_H, TITLE_H, PANE_PAD_X, PANE_TOP, FOOTER_PAD, CONTROL_H] {
            assert_eq!(v % 4.0, 0.0, "{v}");
        }
    }
}
