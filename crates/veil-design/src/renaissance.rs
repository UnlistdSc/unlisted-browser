//! Project Renaissance design tokens (docs/renaissance/DESIGN.md).
//!
//! Monochrome, neutral, compact. Pure data: no GPUI. The shell (`veil-ui` browser_window/shell)
//! converts these to render colours. Values are the PDR starting points, checked on the real
//! renderer; change them here, never inline in views.

use crate::Color;

/// Colour roles of the Renaissance chrome. One set per appearance.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Palette {
    /// The single chrome surface (sidebar + toolbar share it).
    pub canvas: Color,
    /// Raised surface: omnibox field, menus, popovers, the new tab page.
    pub surface: Color,
    pub hover: Color,
    pub pressed: Color,
    pub selected: Color,
    pub divider: Color,
    pub text: Color,
    /// Secondary text and idle icons. Contrast >= 4.5:1 on `canvas`.
    pub muted: Color,
    /// Disabled controls (not text that must be read).
    pub disabled: Color,
    /// Keyboard focus ring, high contrast against canvas and surface.
    pub focus: Color,
    /// Text selection fill.
    pub selection: Color,
    /// Destructive actions and errors only.
    pub danger: Color,
}

pub const DARK: Palette = Palette {
    canvas: Color::rgb(0x17, 0x17, 0x17),
    surface: Color::rgb(0x20, 0x20, 0x20),
    hover: Color::rgb(0x29, 0x29, 0x29),
    pressed: Color::rgb(0x2E, 0x2E, 0x2E),
    selected: Color::rgb(0x33, 0x33, 0x33),
    divider: Color::rgb(0x34, 0x34, 0x34),
    text: Color::rgb(0xF2, 0xF2, 0xF2),
    muted: Color::rgb(0xA6, 0xA6, 0xA6),
    disabled: Color::rgb(0x5C, 0x5C, 0x5C),
    focus: Color::rgb(0xE6, 0xE6, 0xE6),
    selection: Color::rgba(0xF2, 0xF2, 0xF2, 0x40),
    danger: Color::rgb(0xF2, 0x6D, 0x6D),
};

pub const LIGHT: Palette = Palette {
    canvas: Color::rgb(0xF1, 0xF1, 0xF1),
    surface: Color::rgb(0xFF, 0xFF, 0xFF),
    hover: Color::rgb(0xE8, 0xE8, 0xE8),
    pressed: Color::rgb(0xE2, 0xE2, 0xE2),
    selected: Color::rgb(0xDE, 0xDE, 0xDE),
    divider: Color::rgb(0xDC, 0xDC, 0xDC),
    text: Color::rgb(0x20, 0x20, 0x20),
    muted: Color::rgb(0x5C, 0x5C, 0x5C),
    disabled: Color::rgb(0xB4, 0xB4, 0xB4),
    focus: Color::rgb(0x20, 0x20, 0x20),
    selection: Color::rgba(0x20, 0x20, 0x20, 0x2E),
    danger: Color::rgb(0xC4, 0x2B, 0x2B),
};

pub const fn palette(dark: bool) -> Palette {
    if dark { DARK } else { LIGHT }
}

/// Geometry in logical pixels (4 px grid). Since the Nero restyle these are the Nero values at
/// the default density and corner setting (`crate::nero`); density- and corner-dependent sizes
/// come from the shell tokens at run time.
pub mod metrics {
    use crate::nero::{self, Density};

    const G: nero::Geometry = nero::geometry(Density::Default);

    pub const SIDEBAR_W: f32 = G.sidebar;
    pub const SIDEBAR_MIN: f32 = 180.0;
    pub const SIDEBAR_MAX: f32 = 320.0;
    /// Right-hand sidebar: its header shares the row with the window controls (3 x CAPTION_W),
    /// so it needs room for the collapse button and the space name beside them.
    pub const SIDEBAR_MIN_RIGHT: f32 = 3.0 * CAPTION_W + 150.0;
    /// Compact mode rail.
    pub const RAIL_W: f32 = nero::size::RAIL;
    pub const TOOLBAR_H: f32 = G.toolbar;
    /// Gap between the page card and the window edge / chrome.
    pub const INSET: f32 = nero::size::INSET;
    pub const PAGE_RADIUS: f32 = nero::radius::DEFAULT;
    pub const TAB_ROW_H: f32 = G.row;
    pub const SECTION_LABEL_H: f32 = 24.0;
    pub const BUTTON: f32 = nero::size::BUTTON;
    pub const ICON: f32 = nero::size::ICON;
    pub const ICON_SMALL: f32 = nero::size::ICON_SMALL;
    pub const OMNIBOX_H: f32 = G.field;
    /// The address field's corners: the field radius of the default corner setting.
    pub const OMNIBOX_RADIUS: f32 = nero::radius::DEFAULT;
    /// Controls and tabs: round(12 x 2/3).
    pub const RADIUS_SM: f32 = 8.0;
    pub const RADIUS: f32 = 8.0;
    /// Popovers, menus, panels.
    pub const RADIUS_LG: f32 = nero::radius::DEFAULT;
    /// Native caption button width (Windows 11 uses 46 x 32; here the toolbar height).
    pub const CAPTION_W: f32 = nero::size::CAPTION_W;
    /// Sidebar edge hit zone for resizing.
    pub const RESIZE_HIT: f32 = 6.0;
    pub const FOCUS_RING: f32 = 2.0;
}

/// Type scale (system UI font, weights 400 / 500 only).
pub mod typography {
    /// Windows 11 system UI font; GPUI falls back to the default family if missing.
    pub const UI_FONT: &str = "Segoe UI Variable Text";
    pub const UI_FONT_FALLBACK: &str = "Segoe UI";
    pub const MONO_FONT: &str = "Cascadia Mono";
    /// Face of large titles (20, 28 and the 56 px display): page headings, the welcome, the new
    /// tab page. Inter, as everywhere (D-026), set heavier than body text.
    pub const TITLE_FONT: &str = "Inter";
    pub const BODY: f32 = 13.0;
    pub const SMALL: f32 = 12.0;
    pub const LABEL: f32 = 11.0;
    pub const TITLE: f32 = 15.0;
}

/// Durations in milliseconds; easing names map to `veil_motion::Easing`.
/// Since the Nero restyle: the Nero motion tokens (`crate::nero::motion`).
pub mod motion {
    use crate::nero::motion as n;

    pub const HOVER_MS: u64 = n::HOVER;
    pub const PRESS_MS: u64 = n::PRESS;
    pub const MENU_IN_MS: u64 = n::MENU_IN;
    pub const MENU_OUT_MS: u64 = n::MENU_OUT;
    pub const SIDEBAR_MS: u64 = n::SIDEBAR;
    pub const THEME_MS: u64 = n::THEME;
    /// Focus mode: pointer rest on the top edge before the toolbar slides in.
    pub const REVEAL_DWELL_MS: u64 = 250;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn luminance(c: Color) -> f64 {
        let ch = |v: u8| {
            let s = f64::from(v) / 255.0;
            if s <= 0.03928 { s / 12.92 } else { ((s + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * ch(c.r) + 0.7152 * ch(c.g) + 0.0722 * ch(c.b)
    }

    fn contrast(a: Color, b: Color) -> f64 {
        let (x, y) = (luminance(a), luminance(b));
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    }

    #[test]
    fn readable_text_contrast() {
        for p in [DARK, LIGHT] {
            for bg in [p.canvas, p.surface, p.hover, p.selected] {
                assert!(contrast(p.text, bg) >= 4.5, "text on {bg:?}");
                assert!(contrast(p.muted, bg) >= 4.5, "muted on {bg:?}");
            }
            assert!(contrast(p.focus, p.canvas) >= 3.0);
            assert!(contrast(p.focus, p.surface) >= 3.0);
        }
    }

    #[test]
    fn grid() {
        use metrics::*;
        for v in [TOOLBAR_H, TAB_ROW_H, BUTTON, ICON, RAIL_W, SIDEBAR_W, OMNIBOX_H, SECTION_LABEL_H] {
            assert_eq!(v % 4.0, 0.0, "{v} off the 4 px grid");
        }
        const { assert!(SIDEBAR_MIN <= SIDEBAR_W && SIDEBAR_W <= SIDEBAR_MAX) };
    }
}
