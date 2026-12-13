//! GPUI glue for `veil_design::Theme`.

use std::sync::OnceLock;

use gpui::{App, Global, Hsla, Rgba, SharedString};
use veil_design::{Color, FontChoice, Theme};

/// The active theme, stored as a GPUI global.
pub struct ActiveTheme(pub Theme);

impl Global for ActiveTheme {}

/// Replace the active theme (validated) and refresh all windows.
pub fn set_theme(cx: &mut App, theme: Theme) {
    let theme = theme.validate();
    crate::material::resolve(cx, &theme);
    cx.set_global(ActiveTheme(theme));
    cx.refresh_windows();
}

/// `cx.theme()` accessor. Falls back to the default preset if no theme is installed.
pub trait ThemeExt {
    fn theme(&self) -> &Theme;
}

impl ThemeExt for App {
    fn theme(&self) -> &Theme {
        static FALLBACK: OnceLock<Theme> = OnceLock::new();
        match self.try_global::<ActiveTheme>() {
            Some(t) => &t.0,
            None => FALLBACK.get_or_init(veil_design::nero),
        }
    }
}

/// Convert a design colour to GPUI.
pub fn hsla(c: Color) -> Hsla {
    Rgba {
        r: f32::from(c.r) / 255.0,
        g: f32::from(c.g) / 255.0,
        b: f32::from(c.b) / 255.0,
        a: f32::from(c.a) / 255.0,
    }
    .into()
}

/// The Nero theme of these settings: the `[nero]` black and accent (an accent taken from the
/// wallpaper that is not known yet falls back to the default accent).
pub(crate) fn nero_theme(s: &veil_core::settings::Settings) -> Theme {
    use veil_core::settings::BlackVariant;
    use veil_design::nero::{self, Black};
    let black = match s.nero.black {
        BlackVariant::Graphite => Black::Graphite,
        BlackVariant::Navy => Black::Navy,
        BlackVariant::Neutral => Black::Neutral,
        BlackVariant::Warm => Black::Warm,
        BlackVariant::Cool => Black::Cool,
        BlackVariant::Oled => Black::Oled,
    };
    let accent = Color::parse_hex(&crate::accent::effective_hex(s)).unwrap_or(nero::DEFAULT_ACCENT.color);
    nero::theme_for(black, accent, s.nero.mode == veil_core::settings::NeroMode::Light)
}

/// Obsidian PDR §8 state tokens: explicit in the theme, or derived from its base tokens
/// (themes saved before they existed, custom themes). Widgets use these, never raw hex.
#[derive(Clone, Copy, Debug)]
pub(crate) struct StateTokens {
    pub hover: Hsla,
    pub pressed: Hsla,
    pub selected: Hsla,
    pub border_strong: Hsla,
    pub success: Hsla,
}

pub(crate) fn state_tokens(t: &Theme) -> StateTokens {
    let p = &t.palette;
    let text = hsla(p.text);
    let over = |base: Color, amount: f32| hsla(base).blend(text.opacity(amount));
    let dark = t.appearance == veil_design::Appearance::Dark;
    let success = if dark { Color::rgb(0x91, 0xC5, 0xA3) } else { Color::rgb(0x2E, 0x6B, 0x45) };
    StateTokens {
        // Hover stays clearly quieter than selected, so a hovered row never reads as active.
        hover: p.hover.map_or_else(|| over(p.surface, 0.045), hsla),
        pressed: p.pressed.map_or_else(|| over(p.surface, 0.12), hsla),
        selected: p.selected.map_or_else(|| over(p.surface, 0.10), hsla),
        border_strong: p.border_strong.map_or_else(|| over(p.border, 0.12), hsla),
        success: hsla(p.success.unwrap_or(success)),
    }
}

/// Serif family for large titles (20 and 28 px): page headings, the welcome, the new tab page.
pub(crate) const TITLE_FONT: &str = veil_design::renaissance::typography::TITLE_FONT;
/// Face of figures and receipts (with tabular numbers where counts line up): Inter, as
/// everywhere (D-026).
pub(crate) const MONO_FONT: &str = "Inter";

/// Font family name for a (validated) font choice.
pub fn font_family(f: &FontChoice, mono: bool) -> SharedString {
    match f {
        FontChoice::System if mono => "Cascadia Mono".into(),
        FontChoice::System => "Segoe UI Variable".into(),
        FontChoice::Inter => "Inter".into(),
        FontChoice::JetBrainsMono => "JetBrains Mono".into(),
        FontChoice::Geist => "Geist".into(),
        FontChoice::GeistMono => "Geist Mono".into(),
        FontChoice::HankenGrotesk => "Hanken Grotesk".into(),
        FontChoice::PlexMono => "IBM Plex Mono".into(),
        FontChoice::Custom(name) => SharedString::from(name.clone()),
    }
}

/// Height of one-line controls (buttons, address bar, inputs), on the 4px grid and derived
/// from the UI font size so the font-size setting scales the chrome.
pub fn control_height(t: &Theme) -> f32 {
    veil_design::spacing::snap(t.typography.ui_font_size * 2.15).clamp(24.0, 40.0)
}


/// GPUI shadow stack of an elevation level for this theme.
pub fn shadows(t: &Theme, level: veil_design::Elevation) -> Vec<gpui::BoxShadow> {
    level
        .shadows(t.appearance)
        .into_iter()
        .map(|s| gpui::BoxShadow {
            color: hsla(s.color),
            offset: gpui::point(gpui::px(s.x), gpui::px(s.y)),
            blur_radius: gpui::px(s.blur),
            spread_radius: gpui::px(s.spread),
        })
        .collect()
}

/// Translucent hairline for floating surfaces (menus, popovers, cards): the text colour at
/// a low alpha, so the edge reads on any surface or tint.
pub fn hairline(t: &Theme) -> Hsla {
    hsla(t.palette.text).opacity(veil_design::hairline_alpha(t.appearance))
}

/// Monospace family of the theme (kbd hints, versions).
pub fn mono_family(t: &Theme) -> SharedString {
    font_family(&t.typography.mono_font, true)
}

/// Quiet's section header: the text as written (sentence case), the interface face at 12.5 px,
/// weight 600, in the colour given (a muted one).
pub(crate) fn section_label(text: &str, color: gpui::Hsla) -> gpui::Div {
    use gpui::{FontWeight, ParentElement, Styled, div, px};
    let size = veil_design::nero::typography::SECTION_LABEL;
    div()
        .flex_none()
        .font_family(veil_design::nero::typography::UI_FONT)
        .text_size(px(size))
        .line_height(px(16.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(color)
        .whitespace_nowrap()
        .child(SharedString::from(text.to_owned()))
}
