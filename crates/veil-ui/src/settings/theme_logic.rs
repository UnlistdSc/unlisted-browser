//! Pure logic for custom themes: hex fields, names and files, import rules,
//! derived colours and clamp-aware steppers. No GPUI types.

use veil_design::{Appearance, Color, Theme, presets};

pub(crate) const NAME_MAX: usize = 40;

/// Editable palette colours, in display order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ColorField {
    WindowBg,
    Sidebar,
    Elevated,
    Border,
    Text,
    TextSecondary,
    TextMuted,
    Accent,
    Surface,
    Toolbar,
    Field,
    Hover,
    Selected,
    FocusRing,
    AccentText,
    Danger,
}

impl ColorField {
    /// Every editable token, grouped for the Advanced editor.
    pub const GROUPS: [(&'static str, &'static [ColorField]); 5] = [
        (
            "Surfaces",
            &[
                ColorField::WindowBg,
                ColorField::Sidebar,
                ColorField::Surface,
                ColorField::Toolbar,
                ColorField::Field,
                ColorField::Elevated,
                ColorField::Border,
            ],
        ),
        ("Text", &[ColorField::Text, ColorField::TextSecondary, ColorField::TextMuted]),
        ("States", &[ColorField::Hover, ColorField::Selected, ColorField::FocusRing]),
        ("Accent", &[ColorField::Accent, ColorField::AccentText]),
        ("Status", &[ColorField::Danger]),
    ];


    pub fn label(self) -> &'static str {
        match self {
            ColorField::WindowBg => "Window background",
            ColorField::Sidebar => "Sidebar",
            ColorField::Elevated => "Elevated surface",
            ColorField::Border => "Border",
            ColorField::Text => "Text",
            ColorField::TextSecondary => "Secondary text",
            ColorField::TextMuted => "Muted text",
            ColorField::Accent => "Accent",
            ColorField::Surface => "Page surface",
            ColorField::Toolbar => "Toolbar",
            ColorField::Field => "Address bar",
            ColorField::Hover => "Hover",
            ColorField::Selected => "Selected",
            ColorField::FocusRing => "Focus ring",
            ColorField::AccentText => "Text on accent",
            ColorField::Danger => "Danger",
        }
    }

    /// Tokens a theme may leave unset (the UI then derives them).
    pub fn is_optional(self) -> bool {
        matches!(self, ColorField::Toolbar | ColorField::Field | ColorField::Hover | ColorField::Selected)
    }

    /// Whether the theme leaves this token to be derived (the field then shows "auto").
    pub fn is_auto(self, t: &Theme) -> bool {
        let p = &t.palette;
        match self {
            ColorField::Toolbar => p.toolbar.is_none(),
            ColorField::Field => p.field.is_none(),
            ColorField::Hover => p.hover.is_none(),
            ColorField::Selected => p.selected.is_none(),
            _ => false,
        }
    }

    /// Returns an optional token to "derived"; a no-op for required ones.
    pub fn clear(self, t: &mut Theme) {
        let p = &mut t.palette;
        match self {
            ColorField::Toolbar => p.toolbar = None,
            ColorField::Field => p.field = None,
            ColorField::Hover => p.hover = None,
            ColorField::Selected => p.selected = None,
            _ => {}
        }
    }

    /// The colour in effect (for optional tokens: the derived one when unset).
    pub fn get(self, t: &Theme) -> Color {
        let p = &t.palette;
        match self {
            ColorField::WindowBg => p.window_bg,
            ColorField::Sidebar => p.sidebar,
            ColorField::Elevated => p.elevated,
            ColorField::Border => p.border,
            ColorField::Text => p.text,
            ColorField::TextSecondary => p.text_secondary,
            ColorField::TextMuted => p.text_muted,
            ColorField::Accent => p.accent,
            ColorField::Surface => p.surface,
            ColorField::Toolbar => p.toolbar.unwrap_or(p.surface),
            ColorField::Field => p.field.unwrap_or(p.elevated),
            ColorField::Hover => p.hover.unwrap_or_else(|| blend(p.window_bg, p.text, 0.07)),
            ColorField::Selected => p.selected.unwrap_or_else(|| blend(p.window_bg, p.text, 0.13)),
            ColorField::FocusRing => p.focus_ring,
            ColorField::AccentText => p.accent_text,
            ColorField::Danger => p.danger,
        }
    }
}

/// `a` blended toward `b` by `t` (0..1), opaque.
pub(crate) fn blend(a: Color, b: Color, t: f32) -> Color {
    let l = |x: u8, y: u8| (f32::from(x) + (f32::from(y) - f32::from(x)) * t).round().clamp(0.0, 255.0) as u8;
    Color::rgb(l(a.r, b.r), l(a.g, b.g), l(a.b, b.b))
}

/// Parses `#RRGGBB` (the `#` is optional). Alpha is not accepted: theme
/// surfaces must be opaque.
pub(crate) fn parse_hex_field(s: &str) -> Result<Color, &'static str> {
    let t = s.trim();
    let hex = t.strip_prefix('#').unwrap_or(t);
    if hex.len() != 6 {
        return Err("Use #RRGGBB.");
    }
    Color::parse_hex(&format!("#{hex}")).map_err(|_| "Use #RRGGBB.")
}

/// Black or white, whichever reads better on `c`.
pub(crate) fn contrasting(c: Color) -> Color {
    let (black, white) = (Color::rgb(0, 0, 0), Color::rgb(255, 255, 255));
    if c.contrast_ratio(black) >= c.contrast_ratio(white) { black } else { white }
}

/// Sets one palette colour and the colours that follow from it: accent drives
/// accent text, focus ring and selection; the window background decides
/// whether the theme counts as dark or light.
pub(crate) fn set_color(t: &mut Theme, field: ColorField, c: Color) {
    let p = &mut t.palette;
    match field {
        ColorField::WindowBg => {
            p.window_bg = c;
            t.appearance = if c.relative_luminance() < 0.179 { Appearance::Dark } else { Appearance::Light };
        }
        ColorField::Sidebar => p.sidebar = c,
        ColorField::Elevated => p.elevated = c,
        ColorField::Border => p.border = c,
        ColorField::Text => p.text = c,
        ColorField::TextSecondary => p.text_secondary = c,
        ColorField::TextMuted => p.text_muted = c,
        ColorField::Accent => {
            p.accent = c;
            p.accent_text = contrasting(c);
            p.focus_ring = c;
            p.selection = c.with_alpha(0x40);
        }
        ColorField::Surface => p.surface = c,
        ColorField::Toolbar => p.toolbar = Some(c),
        ColorField::Field => p.field = Some(c),
        ColorField::Hover => p.hover = Some(c),
        ColorField::Selected => p.selected = Some(c),
        ColorField::FocusRing => p.focus_ring = c,
        ColorField::AccentText => p.accent_text = c,
        ColorField::Danger => p.danger = c,
    }
}

/// Inline warning when primary text on the window background is below WCAG AA.
pub(crate) fn contrast_warning(t: &Theme) -> Option<String> {
    let ratio = t.palette.text.contrast_ratio(t.palette.window_bg);
    (ratio < 4.5).then(|| format!("Text on the window background has a contrast ratio of {ratio:.1}:1; 4.5:1 or more is recommended."))
}

// ---- names and files --------------------------------------------------------

pub(crate) fn is_preset_name(name: &str) -> bool {
    presets().iter().any(|p| p.name.eq_ignore_ascii_case(name.trim()))
}

fn name_chars_ok(name: &str) -> bool {
    name.chars().all(|c| c.is_alphanumeric() || c == ' ' || c == '-' || c == '_')
}

/// File stem used for a theme name (must match `app::save_custom_theme`).
pub(crate) fn theme_file_stem(name: &str) -> String {
    name.trim().to_lowercase().replace(' ', "-")
}

/// Checks a user-chosen name; returns it trimmed.
#[cfg(test)]
pub(crate) fn validate_name(name: &str) -> Result<String, &'static str> {
    let n = name.trim();
    if n.is_empty() || n.chars().count() > NAME_MAX || !name_chars_ok(n) {
        return Err("Use 1\u{2013}40 letters, digits, spaces, '-' or '_'.");
    }
    if is_preset_name(n) {
        return Err("That name belongs to a built-in theme.");
    }
    Ok(n.to_owned())
}

/// The custom theme whose file `name` would overwrite, ignoring `ignore`
/// (the theme being edited).
pub(crate) fn file_collision<'a>(name: &str, customs: &'a [Theme], ignore: Option<&str>) -> Option<&'a Theme> {
    let stem = theme_file_stem(name);
    let ignore = ignore.map(theme_file_stem);
    customs.iter().find(|c| {
        let s = theme_file_stem(&c.name);
        s == stem && ignore.as_deref() != Some(s.as_str())
    })
}

/// Replaces characters not allowed in names and trims to the length limit.
pub(crate) fn sanitize_name(name: &str) -> String {
    let mapped: String = name.chars().map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { ' ' }).collect();
    let collapsed = mapped.split_whitespace().collect::<Vec<_>>().join(" ");
    let cut: String = collapsed.chars().take(NAME_MAX).collect();
    let cut = cut.trim().to_owned();
    if cut.is_empty() { "Custom theme".into() } else { cut }
}

/// `base` made valid and unique among presets and `customs` ("Name 2", ...).
pub(crate) fn unique_name(base: &str, customs: &[Theme]) -> String {
    let base = sanitize_name(base);
    let free = |n: &str| !is_preset_name(n) && file_collision(n, customs, None).is_none();
    if free(&base) {
        return base;
    }
    (2..)
        .map(|k| {
            let suffix = format!(" {k}");
            let room = NAME_MAX - suffix.chars().count();
            let head: String = base.chars().take(room).collect();
            format!("{}{suffix}", head.trim_end())
        })
        .find(|n| free(n))
        .expect("an unused suffix exists")
}

/// What importing a theme would do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ImportPlan {
    /// Save as a new custom theme.
    Save,
    /// A custom theme with this name (same file) exists: ask before replacing it.
    Overwrite(String),
    /// The name can't be used; offer to import under `suggested` instead.
    Rename { suggested: String, reason: &'static str },
}

pub(crate) fn plan_import(theme: &Theme, customs: &[Theme]) -> ImportPlan {
    let name = theme.name.trim();
    if is_preset_name(name) {
        return ImportPlan::Rename {
            suggested: unique_name(&format!("{name} imported"), customs),
            reason: "A built-in theme already has this name.",
        };
    }
    if name.is_empty() || name.chars().count() > NAME_MAX || !name_chars_ok(name) {
        return ImportPlan::Rename {
            suggested: unique_name(name, customs),
            reason: "The theme's name uses characters or a length that isn't allowed.",
        };
    }
    match file_collision(name, customs, None) {
        Some(existing) => ImportPlan::Overwrite(existing.name.clone()),
        None => ImportPlan::Save,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn custom(name: &str) -> Theme {
        Theme { name: name.into(), ..Theme::default() }
    }

    #[test]
    fn hex_fields() {
        assert_eq!(parse_hex_field("#101113").unwrap(), Color::rgb(0x10, 0x11, 0x13));
        assert_eq!(parse_hex_field("  c4cbd4 ").unwrap(), Color::rgb(0xC4, 0xCB, 0xD4));
        assert!(parse_hex_field("#fff").is_err());
        assert!(parse_hex_field("#10111380").is_err());
        assert!(parse_hex_field("#10111g").is_err());
        assert!(parse_hex_field("").is_err());
    }

    #[test]
    fn name_to_file_round_trip() {
        assert_eq!(theme_file_stem(" My Theme "), "my-theme");
        // Distinct names that share a file are detected as collisions.
        let existing = vec![custom("My Theme")];
        assert!(file_collision("my-theme", &existing, None).is_some());
        assert!(file_collision("MY THEME", &existing, None).is_some());
        assert!(file_collision("My Theme 2", &existing, None).is_none());
        // Editing the theme itself is not a collision.
        assert!(file_collision("My Theme", &existing, Some("my theme")).is_none());
        // Every accepted name yields a file-safe stem.
        for n in ["A", "a b_c-d", "Zażółć 1"] {
            let ok = validate_name(n).unwrap();
            let stem = theme_file_stem(&ok);
            assert!(!stem.contains(['/', '\\', ':', '.', ' ']), "{stem}");
        }
    }

    #[test]
    fn names() {
        assert!(validate_name("").is_err());
        assert!(validate_name("a/b").is_err());
        assert!(validate_name("..").is_err());
        assert!(validate_name(&"x".repeat(41)).is_err());
        assert!(validate_name("obsidian").is_err());
        assert!(validate_name(" PORCELAIN ").is_err());
        assert_eq!(validate_name("  Mine ").unwrap(), "Mine");
        assert_eq!(sanitize_name("a/b:c"), "a b c");
        assert_eq!(sanitize_name("///"), "Custom theme");
    }

    #[test]
    fn unique_names() {
        let customs = vec![custom("Mine"), custom("Mine 2")];
        assert_eq!(unique_name("Fresh", &customs), "Fresh");
        assert_eq!(unique_name("Mine", &customs), "Mine 3");
        assert_eq!(unique_name("Obsidian", &customs), "Obsidian 2");
        let long = "x".repeat(40);
        let n = unique_name(&long, &[custom(&long)]);
        assert_eq!(n.chars().count(), 40);
        assert!(n.ends_with(" 2"));
    }

    #[test]
    fn import_rules() {
        let customs = vec![custom("Mine")];
        assert_eq!(plan_import(&custom("Fresh"), &customs), ImportPlan::Save);
        assert_eq!(plan_import(&custom("mine"), &customs), ImportPlan::Overwrite("Mine".into()));
        match plan_import(&custom("Obsidian"), &customs) {
            ImportPlan::Rename { suggested, .. } => {
                assert_eq!(suggested, "Obsidian imported");
                assert!(validate_name(&suggested).is_ok());
            }
            other => panic!("{other:?}"),
        }
        match plan_import(&custom("bad/name"), &customs) {
            ImportPlan::Rename { suggested, .. } => assert_eq!(suggested, "bad name"),
            other => panic!("{other:?}"),
        }
        match plan_import(&custom(&"y".repeat(48)), &customs) {
            ImportPlan::Rename { suggested, .. } => assert_eq!(suggested.chars().count(), 40),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn derived_colours() {
        let mut t = Theme::default();
        set_color(&mut t, ColorField::Accent, Color::rgb(0xFF, 0xFF, 0xFF));
        assert_eq!(t.palette.accent_text, Color::rgb(0, 0, 0));
        assert_eq!(t.palette.focus_ring, Color::rgb(255, 255, 255));
        assert_eq!(t.palette.selection.a, 0x40);
        set_color(&mut t, ColorField::Accent, Color::rgb(0x10, 0x10, 0x40));
        assert_eq!(t.palette.accent_text, Color::rgb(255, 255, 255));
        set_color(&mut t, ColorField::WindowBg, Color::rgb(0xF5, 0xF5, 0xF5));
        assert_eq!(t.appearance, Appearance::Light);
        set_color(&mut t, ColorField::WindowBg, Color::rgb(0x10, 0x11, 0x13));
        assert_eq!(t.appearance, Appearance::Dark);
    }

    #[test]
    fn optional_tokens_round_trip() {
        let mut t = Theme::default();
        let c = Color::rgb(0x20, 0x30, 0x40);
        set_color(&mut t, ColorField::Hover, c);
        assert!(!ColorField::Hover.is_auto(&t));
        assert_eq!(ColorField::Hover.get(&t), c);
        ColorField::Hover.clear(&mut t);
        assert!(ColorField::Hover.is_auto(&t));
        // Every token in the editor is reachable and has a label.
        let n: usize = ColorField::GROUPS.iter().map(|(_, f)| f.len()).sum();
        assert_eq!(n, 16);
    }

    #[test]
    fn contrast_warning_threshold() {
        let mut t = Theme::default();
        assert!(contrast_warning(&t).is_none());
        set_color(&mut t, ColorField::Text, Color::rgb(0x18, 0x19, 0x1B));
        assert!(contrast_warning(&t).is_some());
    }

    #[test]
    fn presets_pass_their_own_rules() {
        for p in presets() {
            assert!(is_preset_name(&p.name));
            assert!(name_chars_ok(&p.name));
            assert!(contrast_warning(&p).is_none(), "{}", p.name);
        }
    }
}
