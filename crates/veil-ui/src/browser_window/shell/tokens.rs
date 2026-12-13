//! Render-ready Renaissance tokens (data in `veil_design::renaissance`).

use gpui::Hsla;
use veil_design::nero as n;
use veil_design::renaissance as r;

use crate::theme::hsla;

/// Colours for one render pass. Appearance follows the active theme's `appearance`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Tokens {
    /// The frame surface (sidebar, toolbar band, gutters). On a frame tint: its average colour.
    pub canvas: Hsla,
    pub surface: Hsla,
    pub hover: Hsla,
    pub pressed: Hsla,
    pub selected: Hsla,
    pub divider: Hsla,
    pub text: Hsla,
    pub muted: Hsla,
    pub disabled: Hsla,
    pub focus: Hsla,

    pub danger: Hsla,
    /// The theme's accent: marks state (the active tab's marker). Never a large fill.
    pub accent: Hsla,
    /// Text on an accent fill (settings controls).
    pub accent_text: Hsla,
    /// UI scale: the theme's UI font size over the 13 px design size.
    pub scale: f32,
    /// Height of a tab / list row (theme density).
    pub row_h: f32,

    // ---- Nero layers (docs/DESIGN_SYSTEM.md §2). Every theme fills them: Nero from its own
    // layers, other themes from their nearest tokens.
    /// Raised controls: essentials, the space glyph's tile, option cards.
    pub raised: Hsla,
    /// The selected tab's surface, popovers.
    pub lift: Hsla,
    /// Recessed fields (the address field).
    pub well: Hsla,
    /// Hints, hosts, key hints (Nero `t3`; readable, unlike `disabled`).
    pub hint: Hsla,
    /// Hairline (`line`) and the 1 px top light of raised surfaces (`hi`).
    pub line: Hsla,
    pub hi: Hsla,
    /// The selected tab's top light.
    pub hi_selected: Hsla,
    /// Light (dark themes) or dark (light themes) used for washes and edges.
    pub over: Hsla,
    /// The bar's glow (the accent, soft). Only drawn with `glow_on` (`[nero] glow`).
    pub glow: Hsla,
    /// The accent glows (bar, clock sweep) and the frame carries Nero's light from above.
    /// Quiet's default is off.
    pub glow_on: bool,
    /// How the active tab is marked (`[nero] marker`): the travelling line, a dot, or nothing.
    pub marker: veil_core::settings::TabMarker,
    /// Shadow under the selected surface.
    pub shade: Hsla,
    /// Geometry of the density.
    pub geo: veil_design::nero::Geometry,
    /// Corner radii: controls and tabs, panels and the page, fields.
    pub r_ctl: f32,
    pub r_panel: f32,
    pub r_field: f32,
    /// The Nero theme: its page edge (hairline ring and lip) is part of the look, not an option.
    pub nero: bool,
    /// A dark theme (white overlays); false for Light and the light presets.
    pub dark: bool,
    /// Popovers and panels over the page (Customize, the favourite editor, menus): `lift` on
    /// dark, the white page colour in Quiet Light (where `lift` is the darker selected wash).
    pub pop: Hsla,
}

impl Tokens {
    /// The default palettes (Nero dark, Carta light), for code that has no theme at hand.
    pub fn new(dark: bool) -> Self {
        Self::from_theme(&if dark { veil_design::nero() } else { veil_design::carta() })
    }

    /// Tokens for the user's active theme: every surface follows the theme (presets, the theme
    /// editor and imported themes), state colours the theme leaves unset are derived from its
    /// base colours. This is the single place where a theme becomes Renaissance colours.
    pub fn from_theme(theme: &veil_design::Theme) -> Self {
        let p = &theme.palette;
        let canvas = hsla(p.window_bg);
        let text = hsla(p.text);
        let state = |c: Option<veil_design::Color>, t: f32| c.map(hsla).unwrap_or_else(|| Self::mix(canvas, text, t));
        let dark = theme.is_dark();
        let over = if dark { gpui::white() } else { gpui::black() };
        let geo = n::geometry(n::Density::from_theme(theme.metrics.density));
        let r = n::radius::DEFAULT;
        // Quiet (the Nero theme): no light from above, the same 7 % hairline in Dark and Light.
        let quiet = n::is_nero(theme);
        Self {
            canvas,
            surface: hsla(p.surface),
            hover: state(p.hover, 0.07),
            pressed: state(p.pressed, 0.10),
            selected: state(p.selected, 0.13),
            divider: hsla(p.border),
            text,
            muted: hsla(p.text_secondary),
            disabled: hsla(p.text_muted),
            focus: hsla(p.focus_ring),

            danger: hsla(p.danger),
            accent: hsla(p.accent),
            accent_text: hsla(p.accent_text),
            scale: (theme.typography.ui_font_size / r::typography::BODY).clamp(0.8, 1.4),
            row_h: geo.row,
            raised: hsla(p.elevated),
            lift: state(p.selected, 0.13),
            well: p.field.map(hsla).unwrap_or_else(|| Self::mix(canvas, if dark { gpui::black() } else { gpui::white() }, 0.6)),
            hint: hsla(p.text_muted),
            line: over.opacity(if dark || quiet { n::overlay::LINE } else { 0.09 }),
            hi: if quiet {
                gpui::transparent_black()
            } else if dark {
                over.opacity(n::overlay::HI)
            } else {
                gpui::white().opacity(0.7)
            },
            hi_selected: if quiet {
                gpui::transparent_black()
            } else if dark {
                over.opacity(n::overlay::HI_SELECTED)
            } else {
                gpui::white().opacity(0.8)
            },
            over,
            glow: hsla(p.accent).opacity(n::BAR_GLOW_ALPHA),
            glow_on: false,
            marker: veil_core::settings::TabMarker::Line,
            shade: gpui::black().opacity(if dark { 0.55 } else { 0.10 }),
            geo,
            r_ctl: n::radius::control(r),
            r_panel: n::radius::panel(r),
            r_field: n::radius::field(r),
            nero: quiet,
            dark,
            pop: if quiet && !dark { hsla(p.surface) } else { state(p.selected, 0.13) },
        }
    }

    /// Geometry and corners of the `[nero]` settings (density, corner radius): they apply to
    /// every theme in the shell.
    pub fn with_nero(mut self, s: &veil_core::settings::NeroSettings) -> Self {
        let d = s.density.metrics();
        self.geo = n::Geometry {
            row: f32::from(d.row),
            toolbar: f32::from(d.bar),
            strip: f32::from(d.strip),
            sidebar: f32::from(d.side),
            font: f32::from(d.font),
            field: f32::from(d.field),
            inset: f32::from(d.inset),
        };
        self.row_h = self.geo.row;
        self.r_ctl = s.radius_control();
        self.r_panel = s.radius_popover();
        self.r_field = s.radius_field();
        self.marker = s.marker;
        self.with_glow(s.glow)
    }

    /// The accent glow and the frame light on or off (`[nero] glow`).
    pub fn with_glow(mut self, on: bool) -> Self {
        self.glow_on = on;
        self
    }

    /// The tokens on a frame tint (Zen-style gradient): the frame surface is the tint's mean
    /// colour, state fills become translucent overlays (they must follow the gradient under
    /// them) and secondary text keeps 4.5:1 on every stop of the gradient.
    pub fn on_tint(mut self, spec: &crate::tint::TintSpec) -> Self {
        let dark = spec.is_dark();
        let over = if dark { gpui::white() } else { gpui::black() };
        let (hover, pressed, selected) = if dark { (0.08, 0.12, 0.16) } else { (0.06, 0.09, 0.12) };
        self.canvas = spec.average();
        self.hover = over.opacity(hover);
        self.pressed = over.opacity(pressed);
        self.selected = over.opacity(selected);
        if spec.min_contrast(self.muted) < 4.5 {
            self.muted = self.text.opacity(crate::tint::TEXT2_ALPHA);
        }
        self.divider = self.text.opacity(0.14);
        self.disabled = self.text.opacity(0.38);
        self
    }

    /// Type scale: sizes follow the UI font size setting.
    pub fn body(&self) -> f32 {
        r::typography::BODY * self.scale
    }

    pub fn small(&self) -> f32 {
        r::typography::SMALL * self.scale
    }

    pub fn label(&self) -> f32 {
        r::typography::LABEL * self.scale
    }

    /// Tab titles and sidebar rows: the density's size (14 at the default density).
    pub fn row_font(&self) -> f32 {
        self.geo.font * self.scale
    }

    /// The address field's text.
    pub fn address(&self) -> f32 {
        n::typography::ADDRESS * self.scale
    }

    /// Key hints (mono).
    pub fn kbd(&self) -> f32 {
        n::typography::KBD * self.scale
    }

    /// The bar's glow shadow.
    pub fn bar_glow(&self) -> Vec<gpui::BoxShadow> {
        if !self.glow_on {
            return Vec::new();
        }
        vec![gpui::BoxShadow {
            color: self.glow,
            offset: gpui::point(gpui::px(0.0), gpui::px(0.0)),
            blur_radius: gpui::px(n::BAR_GLOW_BLUR),
            spread_radius: gpui::px(0.0),
        }]
    }

    /// Shadow of the selected surface: a soft drop under it (0 2 6 at 55 % black on dark).
    pub fn lift_shadow(&self) -> Vec<gpui::BoxShadow> {
        vec![gpui::BoxShadow {
            color: gpui::black().opacity(self.shade.a),
            offset: gpui::point(gpui::px(0.0), gpui::px(2.0)),
            blur_radius: gpui::px(6.0),
            spread_radius: gpui::px(0.0),
        }]
    }


    /// The deep shadow under a popover (prototype `.pop`): full on dark, a quarter on light so a
    /// menu over a white page reads as lifted, not smudged.
    pub fn pop_shadow(&self) -> Vec<gpui::BoxShadow> {
        let k = if self.dark { 1.0 } else { 0.25 };
        vec![
            gpui::BoxShadow { color: gpui::black().opacity(0.65 * k), offset: gpui::point(gpui::px(0.0), gpui::px(24.0)), blur_radius: gpui::px(60.0), spread_radius: gpui::px(0.0) },
            gpui::BoxShadow { color: gpui::black().opacity(0.5 * k), offset: gpui::point(gpui::px(0.0), gpui::px(6.0)), blur_radius: gpui::px(16.0), spread_radius: gpui::px(0.0) },
        ]
    }

    /// `base` blended toward `over` by `t` (0..1): hover/press transitions between two tokens.
    /// A translucent `over` (a state overlay on a tint) composites over an opaque `base`.
    pub fn mix(base: Hsla, over: Hsla, t: f32) -> Hsla {
        let t = t.clamp(0.0, 1.0);
        let (a, b) = (base.to_rgb(), over.to_rgb());
        if b.a < 0.999 && a.a >= 0.999 {
            let k = t * b.a;
            return gpui::Rgba { r: a.r + (b.r - a.r) * k, g: a.g + (b.g - a.g) * k, b: a.b + (b.b - a.b) * k, a: 1.0 }.into();
        }
        gpui::Rgba {
            r: a.r + (b.r - a.r) * t,
            g: a.g + (b.g - a.g) * t,
            b: a.b + (b.b - a.b) * t,
            a: a.a + (b.a - a.a) * t,
        }
        .into()
    }
}
