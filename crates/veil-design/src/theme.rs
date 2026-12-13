//! Theme model. Themes are untrusted data: parsed, then clamped by [`Theme::validate`].

use serde::{Deserialize, Serialize};

use crate::{Color, Motion};

/// Maximum accepted theme file size.
pub const MAX_THEME_BYTES: usize = 64 * 1024;
const MAX_NAME_CHARS: usize = 48;
const MAX_FONT_CHARS: usize = 64;

#[derive(Debug, thiserror::Error)]
pub enum ThemeError {
    #[error("theme is too large ({len} bytes, max {max})")]
    TooLarge { len: usize, max: usize },
    #[error("invalid theme: {0}")]
    Parse(#[from] toml::de::Error),
    #[error("cannot serialise theme: {0}")]
    Serialize(#[from] toml::ser::Error),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Appearance {
    Dark,
    Light,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Density {
    Compact,
    Comfortable,
    /// Redesign phase 4: a third level with a real difference (36 px rows).
    Spacious,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MaterialKind {
    Solid,
    Mica,
    Frosted,
    LiquidGlass,
}

/// A font request. `Custom` names a font family only; never a path.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FontChoice {
    System,
    Inter,
    JetBrainsMono,
    /// Geist (embedded, SIL OFL 1.1): the default interface font.
    Geist,
    /// Geist Mono (embedded, SIL OFL 1.1).
    GeistMono,
    /// Hanken Grotesk (embedded, SIL OFL 1.1): the default interface font (redesign phase 2).
    HankenGrotesk,
    /// IBM Plex Mono (embedded, SIL OFL 1.1): the default monospace font, used for URLs.
    PlexMono,
    Custom(String),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Palette {
    pub window_bg: Color,
    pub sidebar: Color,
    pub surface: Color,
    pub elevated: Color,
    pub border: Color,
    pub text: Color,
    pub text_secondary: Color,
    pub text_muted: Color,
    pub accent: Color,
    pub accent_text: Color,
    pub danger: Color,
    pub focus_ring: Color,
    pub selection: Color,
    /// Obsidian PDR §8 state tokens. `None` (themes saved before they existed, custom themes)
    /// means the UI derives the state from the base tokens; field-level default so a saved
    /// light theme never inherits Obsidian's dark values.
    #[serde(default)]
    pub hover: Option<Color>,
    #[serde(default)]
    pub pressed: Option<Color>,
    #[serde(default)]
    pub selected: Option<Color>,
    /// Active surfaces (focused omnibox, open menu edge).
    #[serde(default)]
    pub border_strong: Option<Color>,
    /// Real confirmed success only (e.g. download finished).
    #[serde(default)]
    pub success: Option<Color>,
    /// Toolbar and active tab (they read as one surface). `None`: `surface`.
    #[serde(default)]
    pub toolbar: Option<Color>,
    /// Address bar fill. `None`: `elevated`.
    #[serde(default)]
    pub field: Option<Color>,
}

impl Default for Palette {
    fn default() -> Self {
        crate::presets::obsidian().palette
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Metrics {
    pub radius_sm: f32,
    pub radius_md: f32,
    pub radius_lg: f32,
    /// 0..=1
    pub border_opacity: f32,
    pub toolbar_height: f32,
    pub tab_height: f32,
    pub sidebar_width: f32,
    pub density: Density,
}

impl Default for Metrics {
    fn default() -> Self {
        crate::presets::obsidian().metrics
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Typography {
    pub ui_font: FontChoice,
    pub mono_font: FontChoice,
    /// 11..=18
    pub ui_font_size: f32,
}

impl Default for Typography {
    fn default() -> Self {
        crate::presets::obsidian().typography
    }
}

/// Material is data only for now; the renderer treats everything as `Solid`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Material {
    pub kind: MaterialKind,
    /// 0..=1
    pub glass_intensity: f32,
    /// 0..=1
    pub blur: f32,
}

impl Default for Material {
    fn default() -> Self {
        crate::presets::obsidian().material
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Theme {
    pub name: String,
    pub appearance: Appearance,
    pub palette: Palette,
    pub metrics: Metrics,
    pub typography: Typography,
    pub motion: Motion,
    pub material: Material,
}

impl Default for Theme {
    fn default() -> Self {
        crate::presets::obsidian()
    }
}

fn clamp_f(v: f32, lo: f32, hi: f32, fallback: f32) -> f32 {
    if v.is_finite() { v.clamp(lo, hi) } else { fallback }
}

fn valid_font_name(s: &str) -> bool {
    let s = s.trim();
    !s.is_empty()
        && s.chars().count() <= MAX_FONT_CHARS
        && !s.chars().any(|c| matches!(c, '/' | '\\' | ':' | '\0') || c.is_control())
}

fn validate_font(f: FontChoice) -> FontChoice {
    match f {
        FontChoice::Custom(name) if valid_font_name(&name) => FontChoice::Custom(name.trim().to_owned()),
        FontChoice::Custom(_) => FontChoice::System,
        other => other,
    }
}

impl Theme {
    /// Clamp every numeric field into its documented range and repair invalid values.
    pub fn validate(mut self) -> Theme {
        let base = crate::presets::obsidian();
        let name: String = self.name.chars().filter(|c| !c.is_control()).take(MAX_NAME_CHARS).collect();
        self.name = if name.trim().is_empty() { "Custom".to_owned() } else { name.trim().to_owned() };

        let m = &mut self.metrics;
        let b = &base.metrics;
        m.radius_sm = clamp_f(m.radius_sm, 0.0, 12.0, b.radius_sm);
        m.radius_md = clamp_f(m.radius_md, 0.0, 16.0, b.radius_md);
        m.radius_lg = clamp_f(m.radius_lg, 0.0, 24.0, b.radius_lg);
        m.border_opacity = clamp_f(m.border_opacity, 0.0, 1.0, b.border_opacity);
        m.toolbar_height = clamp_f(m.toolbar_height, 28.0, 64.0, b.toolbar_height);
        m.tab_height = clamp_f(m.tab_height, 24.0, 48.0, b.tab_height);
        m.sidebar_width = clamp_f(m.sidebar_width, 160.0, 400.0, b.sidebar_width);

        let t = &mut self.typography;
        t.ui_font_size = clamp_f(t.ui_font_size, 11.0, 18.0, base.typography.ui_font_size);
        t.ui_font = validate_font(std::mem::replace(&mut t.ui_font, FontChoice::System));
        t.mono_font = validate_font(std::mem::replace(&mut t.mono_font, FontChoice::System));

        self.motion.speed = clamp_f(self.motion.speed, 0.5, 2.0, 1.0);
        self.material.glass_intensity = clamp_f(self.material.glass_intensity, 0.0, 1.0, 0.0);
        self.material.blur = clamp_f(self.material.blur, 0.0, 1.0, 0.0);
        self
    }

    /// Parse and validate. Rejects input over [`MAX_THEME_BYTES`].
    pub fn from_toml(s: &str) -> Result<Theme, ThemeError> {
        if s.len() > MAX_THEME_BYTES {
            return Err(ThemeError::TooLarge { len: s.len(), max: MAX_THEME_BYTES });
        }
        Ok(toml::from_str::<Theme>(s)?.validate())
    }

    pub fn to_toml(&self) -> Result<String, ThemeError> {
        Ok(toml::to_string_pretty(self)?)
    }

    pub fn is_dark(&self) -> bool {
        self.appearance == Appearance::Dark
    }
}
