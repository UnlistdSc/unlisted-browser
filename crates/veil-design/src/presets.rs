//! Built-in themes.

use crate::{
    renaissance,
    Appearance, Color, Density, FontChoice, Material, MaterialKind, Metrics, Motion, Palette, Theme, Typography,
};

const fn c(v: u32) -> Color {
    Color::from_rgb_u32(v)
}

fn metrics() -> Metrics {
    // Radius scale (tokens::radius): 2 controls, 6 panels.
    Metrics {
        radius_sm: crate::radius::CONTROL,
        radius_md: crate::radius::CONTROL,
        radius_lg: crate::radius::PANEL,
        border_opacity: 1.0,
        toolbar_height: 52.0,
        tab_height: 34.0,
        sidebar_width: 216.0,
        density: Density::Comfortable,
    }
}

fn typography() -> Typography {
    // One face everywhere (D-026): Inter, embedded in the UI crate, also for URLs.
    Typography { ui_font: FontChoice::Inter, mono_font: FontChoice::Inter, ui_font_size: 13.0 }
}

fn material(kind: MaterialKind, glass: f32, blur: f32) -> Material {
    Material { kind, glass_intensity: glass, blur }
}

/// Base palette, in order: window_bg, sidebar, surface, elevated, border, text, secondary,
/// muted, accent, accent_text, danger.
fn theme(name: &str, appearance: Appearance, p: [u32; 11], selection: Color, material: Material) -> Theme {
    Theme {
        name: name.to_owned(),
        appearance,
        palette: Palette {
            window_bg: c(p[0]),
            sidebar: c(p[1]),
            surface: c(p[2]),
            elevated: c(p[3]),
            border: c(p[4]),
            text: c(p[5]),
            text_secondary: c(p[6]),
            text_muted: c(p[7]),
            accent: c(p[8]),
            accent_text: c(p[9]),
            danger: c(p[10]),
            focus_ring: c(p[8]),
            selection,
            hover: None,
            pressed: None,
            selected: None,
            border_strong: None,
            success: None,
            toolbar: None,
            field: None,
        },
        metrics: metrics(),
        typography: typography(),
        motion: Motion::default(),
        material,
    }
}

/// State tokens, in order: hover, pressed, selected, border_strong, success, toolbar, field.
fn states(mut t: Theme, s: [u32; 7]) -> Theme {
    let p = &mut t.palette;
    p.hover = Some(c(s[0]));
    p.pressed = Some(c(s[1]));
    p.selected = Some(c(s[2]));
    p.border_strong = Some(c(s[3]));
    p.success = Some(c(s[4]));
    p.toolbar = Some(c(s[5]));
    p.field = Some(c(s[6]));
    t
}

/// Carta (redesign PRD, phase 2): warm paper, ink text, a vermilion accent used only to mark
/// state. Base #F2EEE4, surface #FBF8F1, text #1E1B16, accent #C8442A.
pub fn carta() -> Theme {
    let mut t = theme(
        "Carta",
        Appearance::Light,
        [0xF2EEE4, 0xF2EEE4, 0xFBF8F1, 0xFFFDF8, 0xDDD7CA, 0x1E1B16, 0x5E574C, 0x7F776A, 0xC8442A, 0xFFFFFF, 0xB3261E],
        Color::rgba(0xC8, 0x44, 0x2A, 0x2E),
        material(MaterialKind::Solid, 0.0, 0.0),
    );
    t.palette.focus_ring = c(0xC8442A);
    states(t, [0xE8E3D7, 0xDFD9CB, 0xFBF8F1, 0xC5BDAE, 0x2E6B45, 0xF2EEE4, 0xFBF8F1])
}

/// Inchiostro (the default; dark and bold since the redesign's look review, D-026): deep ink
/// black, near-white text, a vivid lime accent, strong contrast. Base #0B0B0C, surface #141416,
/// text #F4F4F5, accent #C6F432 (black text on it).
pub fn inchiostro() -> Theme {
    let t = theme(
        "Inchiostro",
        Appearance::Dark,
        [0x0B0B0C, 0x0B0B0C, 0x141416, 0x1C1C1F, 0x2A2A2E, 0xF4F4F5, 0xA1A1AA, 0x7C7C85, 0xC6F432, 0x0B0B0C, 0xFF6B6B],
        Color::rgba(0xC6, 0xF4, 0x32, 0x38),
        material(MaterialKind::Solid, 0.0, 0.0),
    );
    states(t, [0x18181B, 0x202024, 0x232327, 0x3F3F46, 0x4ADE80, 0x0B0B0C, 0x141416])
}

/// Ardesia (redesign PRD, phase 2): slate grey, cool light text, a sea-green accent.
/// Base #16191B, surface #1F2326, text #DCE3E6, accent #5FB3A1.
pub fn ardesia() -> Theme {
    let t = theme(
        "Ardesia",
        Appearance::Dark,
        [0x16191B, 0x16191B, 0x1F2326, 0x272C30, 0x30363A, 0xDCE3E6, 0x9AA4A9, 0x6E777C, 0x5FB3A1, 0x16191B, 0xE8837B],
        Color::rgba(0x5F, 0xB3, 0xA1, 0x40),
        material(MaterialKind::Solid, 0.0, 0.0),
    );
    states(t, [0x1E2225, 0x262B2F, 0x282D31, 0x3D4448, 0x8CCFA4, 0x16191B, 0x1F2326])
}

/// Obsidian: the monochrome reference (D-018), layered instead of slabbed. Near-black
/// toolbar and active tab (#0D0D0D, never pure #000), frame #141414, raised #1A1A1A and
/// #232323, hairlines #2B2B2B, soft white text (#F2F2F2), greys tuned for 4.5:1 / 3.5:1.
pub fn obsidian() -> Theme {
    let mut t = theme(
        "Obsidian",
        Appearance::Dark,
        [0x141414, 0x141414, 0x1A1A1A, 0x232323, 0x2B2B2B, 0xF2F2F2, 0xA1A1A1, 0x7C7C7C, 0xEDEDED, 0x0D0D0D, 0xEF8A8A],
        Color::rgba(0xFF, 0xFF, 0xFF, 0x38),
        material(MaterialKind::Solid, 0.0, 0.0),
    );
    t.palette.focus_ring = c(0xD4D4D4);
    states(t, [0x1E1E1E, 0x2A2A2A, 0x262626, 0x3A3A3A, 0x8CCFA4, 0x0D0D0D, 0x1A1A1A])
}

/// Graphite: cool slate with a steel accent.
pub fn graphite() -> Theme {
    let t = theme(
        "Graphite",
        Appearance::Dark,
        [0x0F1012, 0x131417, 0x18191C, 0x1F2024, 0x2A2C31, 0xEDEEF0, 0xA2A6AF, 0x6F737C, 0xB4C0D0, 0x0F1012, 0xF08A8A],
        Color::rgba(0xB4, 0xC0, 0xD0, 0x3D),
        material(MaterialKind::Solid, 0.0, 0.0),
    );
    states(t, [0x1A1B1F, 0x25272C, 0x222429, 0x3A3D44, 0x8FCBA5, 0x0C0D0F, 0x18191C])
}

/// Porcelain: warm paper light theme; white raised surfaces on an off-white frame, ink accent.
pub fn porcelain() -> Theme {
    let t = theme(
        "Porcelain",
        Appearance::Light,
        [0xF3F2EF, 0xEBE9E5, 0xF7F6F3, 0xFFFFFF, 0xDDDAD4, 0x1A1918, 0x55524C, 0x7F7B73, 0x2F3A4A, 0xFFFFFF, 0xB0242F],
        Color::rgba(0x2F, 0x3A, 0x4A, 0x2E),
        material(MaterialKind::Solid, 0.0, 0.0),
    );
    states(t, [0xE3E1DC, 0xD9D6D0, 0xFFFFFF, 0xC7C3BB, 0x2E6B45, 0xFAF9F7, 0xFFFFFF])
}

/// Frost: cool, airy light theme with a blue-ink accent (frosted material).
pub fn frost() -> Theme {
    let t = theme(
        "Frost",
        Appearance::Light,
        [0xE9EDF2, 0xE1E6ED, 0xEEF1F5, 0xFBFCFD, 0xCFD6E0, 0x121821, 0x46505E, 0x6D7786, 0x2F5A8A, 0xFFFFFF, 0xC1323C],
        Color::rgba(0x2F, 0x5A, 0x8A, 0x2E),
        material(MaterialKind::Frosted, 0.5, 0.5),
    );
    states(t, [0xD8DFE8, 0xCCD4DF, 0xFBFCFD, 0xB6C1CE, 0x2E6B4F, 0xF4F6F9, 0xFBFCFD])
}

/// Midnight: deep ink blue with a periwinkle accent.
pub fn midnight() -> Theme {
    let t = theme(
        "Midnight",
        Appearance::Dark,
        [0x0B0E15, 0x0E121B, 0x131824, 0x1A2030, 0x252C3D, 0xE6E9F2, 0x9AA2B6, 0x667086, 0x8EA6D8, 0x0B0E15, 0xEC6E76],
        Color::rgba(0x8E, 0xA6, 0xD8, 0x40),
        material(MaterialKind::Solid, 0.0, 0.0),
    );
    states(t, [0x151A26, 0x1F2637, 0x1C2333, 0x343D54, 0x86C9A2, 0x090C12, 0x131824])
}

/// Liquid: neutral dark glass (translucent chrome where the platform allows it).
pub fn liquid() -> Theme {
    let t = theme(
        "Liquid",
        Appearance::Dark,
        [0x101113, 0x15161A, 0x1A1B1F, 0x222428, 0x2E3137, 0xF2F3F5, 0xA4A8B1, 0x6F747E, 0xB7C2D6, 0x101113, 0xE5646B],
        Color::rgba(0xB7, 0xC2, 0xD6, 0x40),
        material(MaterialKind::LiquidGlass, 0.6, 0.6),
    );
    states(t, [0x1C1E22, 0x272A2F, 0x24272C, 0x3C4048, 0x8FCBA5, 0x0D0E10, 0x1A1B1F])
}

/// Renaissance (dark, the default): the fixed shell tokens of `renaissance::DARK` as a theme,
/// so the shell, menus and internal pages look exactly as designed until the user changes it.
pub fn renaissance_dark() -> Theme {
    from_renaissance("Renaissance", Appearance::Dark, &renaissance::DARK, [0x292929, 0x444444, 0x8CCFA4])
}

/// Renaissance Light: the light counterpart of [`renaissance_dark`].
pub fn renaissance_light() -> Theme {
    from_renaissance("Renaissance Light", Appearance::Light, &renaissance::LIGHT, [0xFFFFFF, 0xBEBEBE, 0x2E6B45])
}

/// A theme whose palette reproduces a Renaissance palette. Extra: `elevated`, `border_strong`,
/// `success`. Accent is the text colour (monochrome).
fn from_renaissance(name: &str, appearance: Appearance, p: &renaissance::Palette, extra: [u32; 3]) -> Theme {
    Theme {
        name: name.to_owned(),
        appearance,
        palette: Palette {
            window_bg: p.canvas,
            sidebar: p.canvas,
            surface: p.surface,
            elevated: c(extra[0]),
            border: p.divider,
            text: p.text,
            text_secondary: p.muted,
            text_muted: p.disabled,
            accent: p.text,
            accent_text: p.canvas,
            danger: p.danger,
            focus_ring: p.focus,
            selection: p.selection,
            hover: Some(p.hover),
            pressed: Some(p.pressed),
            selected: Some(p.selected),
            border_strong: Some(c(extra[1])),
            success: Some(c(extra[2])),
            toolbar: Some(p.canvas),
            field: Some(p.surface),
        },
        metrics: Metrics {
            radius_sm: renaissance::metrics::RADIUS_SM,
            radius_md: renaissance::metrics::RADIUS,
            radius_lg: renaissance::metrics::RADIUS_LG,
            border_opacity: 1.0,
            toolbar_height: renaissance::metrics::TOOLBAR_H,
            tab_height: renaissance::metrics::TAB_ROW_H,
            sidebar_width: renaissance::metrics::SIDEBAR_W,
            density: Density::Comfortable,
        },
        typography: typography(),
        motion: Motion::default(),
        material: material(MaterialKind::Solid, 0.0, 0.0),
    }
}

/// All built-in themes; the first is the default (Nero, the current design), then the three
/// earlier design-system palettes.
pub fn presets() -> Vec<Theme> {
    vec![
        crate::nero::nero(),
        inchiostro(),
        carta(),
        ardesia(),
        renaissance_dark(),
        renaissance_light(),
        obsidian(),
        graphite(),
        porcelain(),
        frost(),
        midnight(),
        liquid(),
    ]
}
