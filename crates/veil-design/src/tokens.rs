//! Shared visual scales: radius, type, elevation. Data only; the UI crate maps them to GPUI.
//!
//! Every surface picks from these scales instead of ad-hoc numbers, so the shell, the
//! internal pages and the popovers read as one product.

use crate::{Appearance, Color};

/// Corner radius scale (DIP). Three roles only (redesign PRD, phase 2): 2 for controls, 6 for
/// panels, 0..=12 for the page card (a user setting). Circles (dots, knobs, radios) and
/// hairline tracks use `rounded_full`; nothing else is a pill.
pub mod radius {
    /// Controls: buttons, inputs, list and menu rows, tabs, chips, kbd hints, swatches.
    /// Rounded since the 0.4 look review (D-027): 6 px.
    pub const CONTROL: f32 = 6.0;
    /// Panels: menus, popovers, cards, dialogs, toasts; also the address field.
    pub const PANEL: f32 = 10.0;
    /// The page card's default radius.
    pub const PAGE: f32 = 8.0;
    /// The page card's largest radius (the setting is clamped to 0..=PAGE_MAX).
    pub const PAGE_MAX: f32 = 12.0;
    /// Every radius a literal may use in the UI: none, the 1 px cap of a 2 px marker or of a
    /// miniature preview, control, panel.
    pub const LITERALS: [f32; 4] = [0.0, 1.0, CONTROL, PANEL];
}

/// The type scale (redesign PRD, phase 2): every text size at the 13 px base.
pub mod type_scale {
    pub const XS: f32 = 11.0;
    pub const SM: f32 = 12.0;
    pub const BASE: f32 = 13.0;
    pub const MD: f32 = 15.0;
    pub const LG: f32 = 20.0;
    pub const XL: f32 = 28.0;
    /// Display: the new tab page's clock (D-026, "large and heavy").
    pub const DISPLAY: f32 = 56.0;
    pub const ALL: [f32; 7] = [XS, SM, BASE, MD, LG, XL, DISPLAY];
}

/// Text roles of the type scale. Sizes are for a 13 px base and scale with the user's UI
/// font size; weights and line heights are tuned per size.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TextRole {
    /// 11: badges, kbd hints, timestamps.
    Micro,
    /// 12: secondary labels, captions, menu hints.
    Caption,
    /// 13: body text, tabs, menu rows.
    Body,
    /// 13 medium: active tab, buttons, emphasised rows.
    Label,
    /// 15 semibold: page and panel titles.
    Title,
    /// 20 semibold: section headings on internal pages.
    Heading,
    /// 28 semibold: hero text (new tab page, welcome).
    Display,
}

/// A resolved text style.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextSpec {
    /// Font size, logical px.
    pub size: f32,
    /// Line height, logical px.
    pub line_height: f32,
    /// CSS-style weight (400 regular, 500 medium, 600 semibold).
    pub weight: u16,
    /// Letter spacing in em (negative = tighter). GPUI 0.2.2 has no letter-spacing, so the
    /// UI cannot apply it yet; Geist's own spacing is tuned for UI sizes. Kept so themes and a
    /// future renderer share one definition.
    pub tracking: f32,
}

impl TextRole {
    pub const ALL: [TextRole; 7] = [
        TextRole::Micro,
        TextRole::Caption,
        TextRole::Body,
        TextRole::Label,
        TextRole::Title,
        TextRole::Heading,
        TextRole::Display,
    ];

    /// (size at a 13 px base, line height ratio, weight, tracking em)
    const fn base(self) -> (f32, f32, u16, f32) {
        match self {
            TextRole::Micro => (11.0, 1.36, 500, 0.01),
            TextRole::Caption => (12.0, 1.40, 400, 0.0),
            TextRole::Body => (13.0, 1.45, 400, -0.003),
            TextRole::Label => (13.0, 1.45, 500, -0.006),
            TextRole::Title => (15.0, 1.35, 600, -0.012),
            TextRole::Heading => (20.0, 1.25, 600, -0.02),
            TextRole::Display => (28.0, 1.15, 600, -0.028),
        }
    }

    /// The style at UI base size `base` (the theme's `ui_font_size`, 11..=18). Sizes keep
    /// their ratio to the base and land on half pixels.
    pub fn spec(self, base: f32) -> TextSpec {
        let (size, lh, weight, tracking) = self.base();
        let scale = if base.is_finite() { base.clamp(11.0, 18.0) / 13.0 } else { 1.0 };
        let size = (size * scale * 2.0).round() / 2.0;
        TextSpec { size, line_height: (size * lh).round(), weight, tracking }
    }
}

/// Elevation levels. Floating elements carry soft, layered shadows; nothing glows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Elevation {
    /// Flat on its surface.
    Flat,
    /// Slightly lifted (selected row, tile, card on the frame).
    Raised,
    /// Menus, popovers, the address dropdown, toasts.
    Floating,
    /// Dialogs and sheets above a scrim.
    Overlay,
}

/// One shadow layer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shadow {
    pub x: f32,
    pub y: f32,
    pub blur: f32,
    pub spread: f32,
    pub color: Color,
}

const fn sh(y: f32, blur: f32, spread: f32, alpha: u8) -> Shadow {
    Shadow { x: 0.0, y, blur, spread, color: Color::rgba(0, 0, 0, alpha) }
}

impl Elevation {
    /// The shadow stack for this level. Dark themes need denser shadows (they read against
    /// dark surfaces); light themes use lighter, wider ones.
    pub fn shadows(self, appearance: Appearance) -> Vec<Shadow> {
        let dark = appearance == Appearance::Dark;
        match (self, dark) {
            (Elevation::Flat, _) => Vec::new(),
            (Elevation::Raised, true) => vec![sh(1.0, 2.0, 0.0, 0x40), sh(1.0, 1.0, 0.0, 0x26)],
            (Elevation::Raised, false) => vec![sh(1.0, 2.0, 0.0, 0x14), sh(0.0, 0.0, 0.5, 0x0D)],
            (Elevation::Floating, true) => vec![sh(2.0, 4.0, 0.0, 0x33), sh(8.0, 16.0, -2.0, 0x4D), sh(20.0, 40.0, -8.0, 0x59)],
            (Elevation::Floating, false) => vec![sh(1.0, 3.0, 0.0, 0x0F), sh(6.0, 16.0, -2.0, 0x14), sh(18.0, 40.0, -8.0, 0x1F)],
            (Elevation::Overlay, true) => vec![sh(4.0, 8.0, 0.0, 0x40), sh(16.0, 32.0, -4.0, 0x59), sh(32.0, 64.0, -12.0, 0x73)],
            (Elevation::Overlay, false) => vec![sh(2.0, 6.0, 0.0, 0x14), sh(12.0, 28.0, -4.0, 0x1F), sh(28.0, 64.0, -12.0, 0x2E)],
        }
    }
}

/// Hairline alpha of the text colour used for borders on floating surfaces (menus, cards):
/// a translucent edge reads on any surface and tint, unlike a fixed grey.
pub fn hairline_alpha(appearance: Appearance) -> f32 {
    if appearance == Appearance::Dark { 0.09 } else { 0.10 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn type_scale_is_monotonic_and_scales() {
        let s: Vec<f32> = TextRole::ALL.iter().map(|r| r.spec(13.0).size).collect();
        assert_eq!(s, vec![11.0, 12.0, 13.0, 13.0, 15.0, 20.0, 28.0]);
        assert!(TextRole::Display.spec(13.0).tracking < TextRole::Body.spec(13.0).tracking);
        assert_eq!(TextRole::Body.spec(15.0).size, 15.0);
        assert_eq!(TextRole::Body.spec(f32::NAN).size, 13.0);
        for r in TextRole::ALL {
            let t = r.spec(18.0);
            assert!(t.line_height >= t.size, "{r:?}");
        }
    }

    #[test]
    fn elevation_layers() {
        for a in [Appearance::Dark, Appearance::Light] {
            assert!(Elevation::Flat.shadows(a).is_empty());
            let f = Elevation::Floating.shadows(a);
            let o = Elevation::Overlay.shadows(a);
            assert!(f.len() >= 2 && o.len() >= 2);
            assert!(o.iter().map(|s| s.blur).fold(0.0, f32::max) > f.iter().map(|s| s.blur).fold(0.0, f32::max));
        }
    }
}
