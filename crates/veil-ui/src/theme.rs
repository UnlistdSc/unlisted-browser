//! GPUI glue for `veil_design::Theme`.

use std::sync::OnceLock;

use gpui::{App, Global, Hsla, Rgba, SharedString};
use veil_design::{Color, FontChoice, Theme};

/// The active theme, stored as a GPUI global.
pub struct ActiveTheme(pub Theme);

impl Global for ActiveTheme {}

/// The theme change that is playing, if any (its number; a newer one ends it).
#[derive(Default)]
struct Fade {
    generation: u64,
    running: bool,
}

impl Global for Fade {}

/// One theme is fading into another: colours are between the two.
pub(crate) fn fading(cx: &App) -> bool {
    cx.try_global::<Fade>().is_some_and(|f| f.running)
}

/// `to` with its colours `t` (0..1) of the way from `from`'s.
fn between(from: &Theme, to: &Theme, t: f32) -> Theme {
    let mix = |a: Color, b: Color| {
        let ch = |a: u8, b: u8| (f32::from(a) + (f32::from(b) - f32::from(a)) * t).round() as u8;
        Color { r: ch(a.r, b.r), g: ch(a.g, b.g), b: ch(a.b, b.b), a: ch(a.a, b.a) }
    };
    let opt = |a: Option<Color>, b: Option<Color>| b.map(|b| a.map_or(b, |a| mix(a, b)));
    let (a, b) = (&from.palette, &to.palette);
    let mut out = to.clone();
    out.palette = veil_design::Palette {
        window_bg: mix(a.window_bg, b.window_bg),
        sidebar: mix(a.sidebar, b.sidebar),
        surface: mix(a.surface, b.surface),
        elevated: mix(a.elevated, b.elevated),
        border: mix(a.border, b.border),
        text: mix(a.text, b.text),
        text_secondary: mix(a.text_secondary, b.text_secondary),
        text_muted: mix(a.text_muted, b.text_muted),
        accent: mix(a.accent, b.accent),
        // Text on the accent jumps with it: halfway it would not read on either.
        accent_text: b.accent_text,
        danger: mix(a.danger, b.danger),
        focus_ring: mix(a.focus_ring, b.focus_ring),
        selection: mix(a.selection, b.selection),
        hover: opt(a.hover, b.hover),
        pressed: opt(a.pressed, b.pressed),
        selected: opt(a.selected, b.selected),
        border_strong: opt(a.border_strong, b.border_strong),
        success: opt(a.success, b.success),
        toolbar: opt(a.toolbar, b.toolbar),
        field: opt(a.field, b.field),
    };
    out
}

/// Replaces the active theme, its colours crossing from the present ones in
/// `nero::motion::THEME` (at once with reduced motion). A newer change starts from wherever
/// this one is.
pub(crate) fn fade_to(cx: &mut App, theme: Theme) {
    use veil_design::nero::motion as nm;
    let speed = crate::motion::nero_speed(cx);
    let from = cx.theme().clone();
    let generation = cx.try_global::<Fade>().map_or(0, |f| f.generation) + 1;
    if speed <= 0.0 || from.palette == theme.palette {
        set_theme(cx, theme);
        return;
    }
    cx.set_global(Fade { generation, running: true });
    cx.spawn(async move |cx| {
        let start = std::time::Instant::now();
        loop {
            let t = (start.elapsed().as_secs_f32() * 1000.0 * speed / nm::THEME as f32).min(1.0);
            let live = cx.update(|cx| {
                if cx.global::<Fade>().generation != generation {
                    return false;
                }
                if t >= 1.0 {
                    set_theme(cx, theme.clone());
                } else {
                    paint_theme(cx, between(&from, &theme, nm::GLIDE.apply(t)));
                }
                t < 1.0
            });
            if !live.unwrap_or(false) {
                break;
            }
            cx.background_executor().timer(std::time::Duration::from_millis(16)).await;
        }
    })
    .detach();
}

/// Replace the active theme (validated) and refresh all windows. Ends a fade.
pub fn set_theme(cx: &mut App, theme: Theme) {
    let generation = cx.try_global::<Fade>().map_or(0, |f| f.generation) + 1;
    cx.set_global(Fade { generation, running: false });
    paint_theme(cx, theme);
}

fn paint_theme(cx: &mut App, theme: Theme) {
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
    let mut shown = s.clone();
    crate::online_photos::show_colors(&mut shown);
    let s = &shown;
    let black = match s.nero.black {
        BlackVariant::Graphite => Black::Graphite,
        BlackVariant::Navy => Black::Navy,
        BlackVariant::Neutral => Black::Neutral,
        BlackVariant::Warm => Black::Warm,
        BlackVariant::Cool => Black::Cool,
        BlackVariant::Oled => Black::Oled,
        BlackVariant::Tide => Black::Tide,
        BlackVariant::Moss => Black::Moss,
        BlackVariant::Dusk => Black::Dusk,
        BlackVariant::Ember => Black::Ember,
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

/// Family of large titles (page headings, the welcome, error pages): the interface's own.
pub(crate) const TITLE_FONT: &str = veil_design::nero::typography::UI_FONT;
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
