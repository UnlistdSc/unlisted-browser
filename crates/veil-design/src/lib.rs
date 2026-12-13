//! Unlisted design tokens and theme model (data only, no GPUI dependency).

pub mod brand;
mod color;
mod motion;
pub mod nero;
mod presets;
pub mod renaissance;
pub mod spacing;
mod theme;
mod tokens;

pub use color::{Color, ColorParseError};
pub use motion::{Easing, Motion, MotionTokens};
pub use tokens::{Elevation, Shadow, TextRole, TextSpec, hairline_alpha, radius, type_scale};
pub use nero::nero;
pub use presets::{
    ardesia, carta, frost, graphite, inchiostro, liquid, midnight, obsidian, porcelain, presets, renaissance_dark,
    renaissance_light,
};
pub use theme::{
    Appearance, Density, FontChoice, MAX_THEME_BYTES, Material, MaterialKind, Metrics, Palette, Theme, ThemeError,
    Typography,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_roundtrip() {
        assert_eq!(Color::parse_hex("#C4CBD4").unwrap(), Color::rgb(0xC4, 0xCB, 0xD4));
        assert_eq!(Color::parse_hex("#11223344").unwrap().to_hex(), "#11223344");
        for bad in ["", "#", "C4CBD4", "#12345", "#GGGGGG", "#1234567", "#+12345", "#１２３４５６"] {
            assert!(Color::parse_hex(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn toml_roundtrip_all_presets() {
        for t in presets() {
            let s = t.to_toml().unwrap();
            assert_eq!(Theme::from_toml(&s).unwrap(), t.clone().validate(), "{}", t.name);
        }
    }

    #[test]
    fn saved_theme_without_state_tokens_derives_them() {
        // A light theme saved before the Obsidian state tokens existed must not inherit
        // Obsidian's dark hover/selected values.
        let mut t = porcelain();
        t.palette.hover = Some(Color::rgb(1, 2, 3));
        let s = t.to_toml().unwrap();
        let state = |l: &str| ["hover", "selected"].iter().any(|k| l.trim_start().starts_with(k));
        let old: String = s.lines().filter(|l| !state(l)).collect::<Vec<_>>().join("
");
        let back = Theme::from_toml(&old).unwrap();
        assert_eq!(back.palette.hover, None);
        assert_eq!(back.palette.selected, None);
        assert_eq!(obsidian().palette.hover, Some(Color::rgb(0x1E, 0x1E, 0x1E)));
    }

    #[test]
    fn custom_font_roundtrip() {
        let mut t = obsidian();
        t.typography.ui_font = FontChoice::Custom("Cascadia Code".into());
        let back = Theme::from_toml(&t.to_toml().unwrap()).unwrap();
        assert_eq!(back.typography.ui_font, FontChoice::Custom("Cascadia Code".into()));
    }

    #[test]
    fn partial_theme_falls_back_to_base() {
        let t = Theme::from_toml("name = \"x\"\n[palette]\naccent = \"#FF0000\"").unwrap();
        assert_eq!(t.palette.accent, Color::rgb(255, 0, 0));
        assert_eq!(t.palette.window_bg, obsidian().palette.window_bg);
        assert_eq!(Theme::from_toml("name = \"  \"").unwrap().name, "Custom");
    }

    #[test]
    fn clamping() {
        let mut t = obsidian();
        t.metrics.radius_lg = 9999.0;
        t.metrics.border_opacity = -3.0;
        t.metrics.sidebar_width = f32::NAN;
        t.typography.ui_font_size = 400.0;
        t.motion.speed = 0.0;
        t.material.blur = f32::INFINITY;
        let v = t.validate();
        assert_eq!(v.metrics.radius_lg, 24.0);
        assert_eq!(v.metrics.border_opacity, 0.0);
        assert_eq!(v.metrics.sidebar_width, obsidian().metrics.sidebar_width);
        assert_eq!(v.typography.ui_font_size, 18.0);
        assert_eq!(v.motion.speed, 0.5);
        assert_eq!(v.material.blur, 0.0);
    }

    #[test]
    fn hostile_input() {
        for f in ["C:\\Windows\\Fonts\\x.ttf", "../../x", "a/b", "", &"a".repeat(65), "evil\u{0}"] {
            let mut t = obsidian();
            t.typography.mono_font = FontChoice::Custom(f.to_owned());
            assert_eq!(t.validate().typography.mono_font, FontChoice::System, "{f:?}");
        }
        let big = format!("name = \"{}\"", "a".repeat(MAX_THEME_BYTES));
        assert!(matches!(Theme::from_toml(&big), Err(ThemeError::TooLarge { .. })));
        assert!(Theme::from_toml("palette = 5").is_err());
        assert!(Theme::from_toml("[palette]\ntext = \"javascript:alert(1)\"").is_err());
        let long = format!("name = \"{}\\u0007x\"", "n".repeat(500));
        let t = Theme::from_toml(&long).unwrap();
        assert!(t.name.chars().count() <= 48 && !t.name.chars().any(|c| c.is_control()));
    }

    #[test]
    fn preset_contrast() {
        for t in presets() {
            let p = &t.palette;
            for (bn, bg) in [("bg", p.window_bg), ("sidebar", p.sidebar), ("surface", p.surface), ("elevated", p.elevated)] {
                let c1 = p.text.contrast_ratio(bg);
                let c2 = p.text_secondary.contrast_ratio(bg);
                assert!(c1 >= 4.5, "{} text/{bn} {c1:.2}", t.name);
                assert!(c2 >= 3.0, "{} secondary/{bn} {c2:.2}", t.name);
            }
            assert!(p.accent_text.contrast_ratio(p.accent) >= 4.5, "{} accent_text", t.name);
        }
    }

    #[test]
    fn obsidian_exact() {
        // Monochrome reference (D-018), layered: no pure-black slab, no pure-white text.
        let p = obsidian().palette;
        assert_eq!(p.window_bg.to_hex(), "#141414");
        assert_eq!(p.surface.to_hex(), "#1A1A1A");
        assert_eq!(p.elevated.to_hex(), "#232323");
        assert_eq!(p.border.to_hex(), "#2B2B2B");
        assert_eq!(p.text.to_hex(), "#F2F2F2");
        let hex = |c: Option<Color>| c.map(|c| c.to_hex());
        assert_eq!(hex(p.toolbar).as_deref(), Some("#0D0D0D"));
        assert_eq!(hex(p.border_strong).as_deref(), Some("#3A3A3A"));
        // Every token is grey (r == g == b) except the semantic danger/success colours.
        for c in [p.window_bg, p.sidebar, p.surface, p.elevated, p.border, p.text, p.text_secondary, p.text_muted, p.accent] {
            assert!(c.r == c.g && c.g == c.b, "{} is not grey", c.to_hex());
        }
        assert!(p.text_muted.contrast_ratio(p.toolbar.unwrap()) >= 4.5);
        for bg in [p.window_bg, p.sidebar, p.surface, p.elevated] {
            assert!(p.text_muted.contrast_ratio(bg) >= 3.5, "muted on {}", bg.to_hex());
        }
    }

    #[test]
    fn presets_are_layered() {
        // Surfaces step in one direction with visible but quiet contrast; no theme is a flat slab.
        for t in presets() {
            let p = &t.palette;
            let l = |c: Color| c.relative_luminance();
            let (frame, surface, elevated) = (l(p.sidebar).min(l(p.window_bg)), l(p.surface), l(p.elevated));
            let renaissance = t.name.starts_with("Renaissance");
            if t.is_dark() && nero::is_nero(&t) && surface < frame {
                // Nero on Navy (the site's frame): pages sit darker than the frame around them.
                assert!(surface < frame && frame < elevated, "{} dark layers", t.name);
                assert!(p.window_bg.to_hex() != "#000000" && p.toolbar.is_some_and(|c| c.to_hex() != "#000000"), "{}", t.name);
            } else if t.is_dark() {
                assert!(frame < surface && surface < elevated, "{} dark layers", t.name);
                assert!(p.window_bg.to_hex() != "#000000" && p.toolbar.is_some_and(|c| c.to_hex() != "#000000"), "{}", t.name);
            } else {
                assert!(frame < surface && surface <= elevated, "{} light layers", t.name);
                assert!(renaissance || p.window_bg.r != p.window_bg.g || p.window_bg.g != p.window_bg.b, "{} flat grey", t.name);
            }
            assert!(p.hover.is_some() && p.selected.is_some() && p.border_strong.is_some(), "{}", t.name);
            // One face everywhere (D-026): Inter, also for URLs; Nero's face is Hanken Grotesk.
            let face = if nero::is_nero(&t) { FontChoice::HankenGrotesk } else { FontChoice::Inter };
            assert_eq!(t.typography.ui_font, face, "{}", t.name);
            assert_eq!(t.typography.mono_font, face, "{}", t.name);
        }
    }

    #[test]
    fn design_palettes_match_the_prd_and_pass_aa() {
        let hex = |c: Color| c.to_hex();
        for (t, base, surface, text, accent) in [
            (carta(), "#F2EEE4", "#FBF8F1", "#1E1B16", "#C8442A"),
            (inchiostro(), "#0B0B0C", "#141416", "#F4F4F5", "#C6F432"),
            (ardesia(), "#16191B", "#1F2326", "#DCE3E6", "#5FB3A1"),
        ] {
            let p = &t.palette;
            assert_eq!((hex(p.window_bg), hex(p.surface), hex(p.text), hex(p.accent)), (base.into(), surface.into(), text.into(), accent.into()));
            for bg in [p.window_bg, p.surface, p.hover.unwrap(), p.selected.unwrap()] {
                // WCAG AA: body text 4.5:1, secondary text 4.5:1, muted (hints, disabled) 3:1.
                assert!(p.text.contrast_ratio(bg) >= 7.0, "{} text on {bg}", t.name);
                assert!(p.text_secondary.contrast_ratio(bg) >= 4.5, "{} secondary on {bg}", t.name);
                assert!(p.text_muted.contrast_ratio(bg) >= 3.0, "{} muted on {bg}", t.name);
                // The accent marks state (UI component, 3:1) and the danger colour is text.
                assert!(p.accent.contrast_ratio(bg) >= 3.0, "{} accent on {bg}", t.name);
                assert!(p.danger.contrast_ratio(bg) >= 4.5, "{} danger on {bg}", t.name);
            }
            assert!(p.accent_text.contrast_ratio(p.accent) >= 4.5, "{} text on accent", t.name);
            assert!(p.focus_ring.contrast_ratio(p.window_bg) >= 3.0, "{} focus ring", t.name);
        }
        assert_eq!(presets()[0].name, "Nero");
        assert_eq!(presets()[1].name, "Inchiostro");
    }

    #[test]
    fn renaissance_presets_reproduce_the_fixed_tokens() {
        for (t, r) in [(renaissance_dark(), renaissance::DARK), (renaissance_light(), renaissance::LIGHT)] {
            let p = &t.palette;
            assert_eq!((p.window_bg, p.surface, p.border), (r.canvas, r.surface, r.divider));
            assert_eq!((p.text, p.text_secondary, p.text_muted, p.focus_ring), (r.text, r.muted, r.disabled, r.focus));
            assert_eq!((p.hover, p.pressed, p.selected), (Some(r.hover), Some(r.pressed), Some(r.selected)));
            assert_eq!((p.accent, p.accent_text), (r.text, r.canvas));
            assert!(Theme::from_toml(&t.to_toml().unwrap()).is_ok());
        }
    }

    #[test]
    fn motion_tokens() {
        let m = Motion { enabled: true, speed: 2.0 };
        assert_eq!(MotionTokens::new(&m, false).hover.as_millis(), 60);
        assert_eq!(MotionTokens::new(&Motion::default(), false).sidebar.as_millis(), 220);
        assert!(MotionTokens::new(&Motion::default(), true).is_none());
        assert!(MotionTokens::new(&Motion { enabled: false, speed: 1.0 }, false).is_none());
        assert!((Easing::STANDARD.apply(0.0)).abs() < 1e-3 && (Easing::STANDARD.apply(1.0) - 1.0).abs() < 1e-3);
    }

    #[test]
    fn spacing_grid() {
        assert_eq!(spacing::space(3.0), 12.0);
        assert_eq!(spacing::snap(9.0), 8.0);
    }
}
