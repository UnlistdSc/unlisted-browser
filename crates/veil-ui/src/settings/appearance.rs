//! The Appearance page sections: theme gallery, colour (Zen workspace gradient), accent,
//! layout helpers, text and motion. Every control writes the real setting (or the active
//! theme file, see `theme_editor::edit_theme`) and the change is live in every window.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyElement, Background, Context, Div, Entity, Hsla, InteractiveElement, IntoElement, ParentElement, Rgba,
    SharedString, Styled, Subscription, Window, div, linear_color_stop, linear_gradient, prelude::*, px,
    solid_background, transparent_black,
};
use veil_core::settings::{FrameTint, Settings};
use veil_design::{FontChoice, Theme};

use super::colour::{ColourField, FIELD_H, edit_tint, inherits, tint_of};
use super::controls::{Act, ButtonKind, Pal, button, error_text, interactive, mix, row, segmented};
use super::theme_editor::{font_label, font_options, hex_of};
use super::theme_logic::{ColorField, parse_hex_field, set_color};
use super::view::{SettingsView, new_input, set};
use crate::app;
use crate::onboarding::Slider;
use crate::text_input::{TextInput, TextInputEvent};
use crate::theme::{ThemeExt, hsla};

/// Accent colours: tasteful, none neon. The first is VEIL's own.
const ACCENTS: [(&str, &str); 10] = [
    ("Silver", "#C4CBD4"),
    ("Rose", "#E5737F"),
    ("Tangerine", "#F0905A"),
    ("Amber", "#E8C55A"),
    ("Leaf", "#8FCB7A"),
    ("Teal", "#4FBFA5"),
    ("Sky", "#5BB5E0"),
    ("Cobalt", "#5B7FE8"),
    ("Violet", "#8B6FE8"),
    ("Orchid", "#C26FDB"),
];

/// One-click gradients: (name, colours, angle).
const GRADIENTS: [(&str, &[&str], u16); 8] = [
    ("Dusk", &["#5B7FE8", "#8B6FE8"], 135),
    ("Ember", &["#E5737F", "#F0905A"], 135),
    ("Meadow", &["#4FBFA5", "#8FCB7A"], 135),
    ("Lagoon", &["#5BB5E0", "#4FBFA5"], 160),
    ("Blush", &["#E86FA8", "#C26FDB", "#8B6FE8"], 135),
    ("Dune", &["#E8C55A", "#C9B79C"], 135),
    ("Aurora", &["#4FBFA5", "#5B7FE8", "#C26FDB"], 150),
    ("Slate", &["#8A94A6"], 135),
];
/// Intensity applied by a gradient preset.
const PRESET_INTENSITY: u8 = 55;

/// State of the Appearance controls that is not a plain setting.
pub(super) struct AppearanceState {
    /// Tint target: 0 = all spaces, else a space id (shared with the colour field).
    pub target: Rc<Cell<u32>>,
    pub field: Entity<ColourField>,
    pub intensity: Entity<Slider>,
    pub angle: Entity<Slider>,

    pub sidebar: Entity<Slider>,
    pub text_size: Entity<Slider>,
    pub accent_input: Entity<TextInput>,
    pub accent_bad: bool,
    pub font_input: Entity<TextInput>,
    pub font_error: Option<String>,
    /// "Other..." was chosen in the font menu: show the family field.
    pub font_custom: bool,
    /// Quiet: the classic theme gallery is unfolded.
    pub classic_open: bool,
    /// Quiet: the window tint editor is unfolded.
    pub tint_open: bool,
    installed: Vec<String>,
}

fn slider(
    id: &'static str,
    range: (i32, i32, i32),
    unit: &'static str,
    get: impl Fn(&Settings) -> i32 + 'static,
    put: impl Fn(&mut Settings, i32) + 'static,
    cx: &mut Context<SettingsView>,
) -> Entity<Slider> {
    let put = Rc::new(put);
    cx.new(|cx| {
        Slider::new(
            id,
            range,
            160.0,
            unit,
            Rc::new(move |cx: &gpui::App| get(app::settings(cx))),
            Rc::new(move |v, cx| {
                let put = put.clone();
                app::update_settings(cx, move |s| put(s, v));
            }),
            cx,
        )
    })
}

impl AppearanceState {
    pub fn new(window: &mut Window, cx: &mut Context<SettingsView>) -> (Self, Vec<Subscription>) {
        let target = Rc::new(Cell::new(0u32));
        let field = {
            let t = target.clone();
            cx.new(|cx| ColourField::new(t, cx))
        };
        let t = target.clone();
        let intensity = {
            let (t_get, t_set) = (t.clone(), t.clone());
            cx.new(|cx| {
                Slider::new(
                    "tint-intensity",
                    (0, 100, 5),
                    160.0,
                    "%",
                    Rc::new(move |cx: &gpui::App| i32::from(tint_of(app::settings(cx), t_get.get()).intensity)),
                    Rc::new(move |v, cx| edit_tint(cx, t_set.get(), move |t| t.intensity = v.clamp(0, 100) as u8)),
                    cx,
                )
            })
        };
        let angle = {
            let (t_get, t_set) = (t.clone(), t.clone());
            cx.new(|cx| {
                Slider::new(
                    "tint-angle",
                    (0, 355, 5),
                    160.0,
                    "\u{b0}",
                    Rc::new(move |cx: &gpui::App| i32::from(tint_of(app::settings(cx), t_get.get()).angle)),
                    Rc::new(move |v, cx| edit_tint(cx, t_set.get(), move |t| t.angle = v.rem_euclid(360) as u16)),
                    cx,
                )
            })
        };

        let sidebar = slider(
            "sidebar-width",
            (200, 420, 4),
            " px",
            |s| i32::from(s.appearance.sidebar_width),
            |s, v| s.appearance.sidebar_width = v.clamp(200, 420) as u16,
            cx,
        );
        let text_size = slider(
            "ui-font-size",
            (11, 18, 1),
            " px",
            |s| i32::from(s.appearance.ui_font_size),
            |s, v| s.appearance.ui_font_size = v.clamp(11, 18) as u8,
            cx,
        );
        let accent_input = new_input(window, cx, "#RRGGBB");
        let font_input = new_input(window, cx, "Installed font family");
        let current = hex_of(cx.theme().palette.accent);
        accent_input.update(cx, |i, cx| i.set_text(&current, cx));

        let subs = vec![
            cx.subscribe_in(&accent_input, window, |this, _, ev: &TextInputEvent, window, cx| {
                if let TextInputEvent::Changed(text) = ev {
                    match parse_hex_field(text) {
                        Ok(c) => {
                            this.look.accent_bad = false;
                            if this.active_theme(cx).palette.accent != c {
                                this.edit_theme(window, cx, move |t| set_color(t, ColorField::Accent, c));
                            }
                        }
                        Err(_) => {
                            this.look.accent_bad = !text.trim().is_empty();
                            cx.notify();
                        }
                    }
                }
            }),
            cx.subscribe_in(&font_input, window, |this, input, ev: &TextInputEvent, window, cx| match ev {
                TextInputEvent::Submitted(_) => {
                    let name = input.read(cx).text().trim().to_owned();
                    if name.is_empty() {
                        return;
                    }
                    if this.look.installed.iter().any(|f| f.eq_ignore_ascii_case(&name)) {
                        let exact = this.look.installed.iter().find(|f| f.eq_ignore_ascii_case(&name)).cloned().unwrap_or(name);
                        this.look.font_error = None;
                        this.edit_theme(window, cx, move |t| t.typography.ui_font = FontChoice::Custom(exact));
                    } else {
                        this.look.font_error = Some("That font isn't installed.".into());
                        cx.notify();
                    }
                }
                TextInputEvent::Changed(_) => {
                    this.look.font_error = None;
                    cx.notify();
                }
                _ => {}
            }),
        ];
        let installed = cx.text_system().all_font_names();
        (
            Self {
                target,
                field,
                intensity,
                angle,
                sidebar,
                text_size,
                accent_input,
                accent_bad: false,
                font_input,
                font_error: None,
                font_custom: false,
                classic_open: false,
                tint_open: false,
                installed,
            },
            subs,
        )
    }
}

// ---- drawing ------------------------------------------------------------------------

fn rgb_hsla((r, g, b): (u8, u8, u8)) -> Hsla {
    Rgba { r: f32::from(r) / 255.0, g: f32::from(g) / 255.0, b: f32::from(b) / 255.0, a: 1.0 }.into()
}

fn hex_colour(hex: &str) -> Hsla {
    FrameTint::parse(hex).map_or(gpui::black(), rgb_hsla)
}

/// Paint layers (bottom to top) of `tint` over `frame`; empty = no tint.
fn tint_layers(tint: &FrameTint, frame: Hsla) -> Vec<Background> {
    let k = f32::from(tint.intensity.min(100)) / 100.0;
    let c: Vec<Hsla> = tint.rgb().into_iter().map(|c| mix(frame, rgb_hsla(c), k)).collect();
    let angle = f32::from(tint.angle % 360);
    match c.as_slice() {
        [] => Vec::new(),
        [a] => vec![solid_background(*a)],
        [a, b] => vec![linear_gradient(angle, linear_color_stop(*a, 0.0), linear_color_stop(*b, 1.0))],
        [a, b, c3, ..] => {
            let mut clear = *c3;
            clear.a = 0.0;
            vec![
                linear_gradient(angle, linear_color_stop(*a, 0.0), linear_color_stop(*b, 0.5)),
                linear_gradient(angle, linear_color_stop(clear, 0.5), linear_color_stop(*c3, 1.0)),
            ]
        }
    }
}

fn bar(x: f32, y: f32, w: f32, h: f32, color: Hsla) -> Div {
    div().absolute().left(px(x)).top(px(y)).w(px(w)).h(px(h)).rounded(px(1.0)).bg(color)
}

/// A drawn miniature of the shell in `theme`: tinted frame, sidebar rows, the page card.
fn mini(theme: &Theme, tint: &FrameTint, right: bool, radius: f32, w: f32, h: f32) -> Div {
    let p = &theme.palette;
    let frame = hsla(p.window_bg);
    let (page, text, muted, accent) = (hsla(p.surface), hsla(p.text), hsla(p.text_muted), hsla(p.accent));
    let selected = p.selected.map_or_else(|| mix(frame, text, 0.13), hsla);
    let side_w = (w * 0.26).round();
    let inset = 4.0;
    let page_w = w - side_w - inset * 2.0;
    let page_x = if right { inset } else { side_w + inset };
    let side_x = if right { w - side_w } else { 0.0 };
    let mut root = div().relative().w(px(w)).h(px(h)).flex_none().overflow_hidden().rounded(px(veil_design::radius::PANEL)).bg(frame);
    for layer in tint_layers(tint, frame) {
        root = root.child(div().absolute().top(px(0.)).left(px(0.)).size_full().bg(layer));
    }
    root = root
        // Sidebar: a selected row and two quiet ones.
        .child(div().absolute().left(px(side_x + 4.)).top(px(h * 0.18)).w(px(side_w - 8.)).h(px(7.)).rounded(px(veil_design::radius::CONTROL)).bg(selected))
        .child(bar(side_x + 7., h * 0.18 + 2.5, side_w * 0.5, 2., text))
        .child(bar(side_x + 7., h * 0.18 + 14.5, side_w * 0.6, 2., muted.opacity(0.7)))
        .child(bar(side_x + 7., h * 0.18 + 24.5, side_w * 0.45, 2., muted.opacity(0.7)))
        // The page card.
        .child(
            div()
                .absolute()
                .left(px(page_x))
                .top(px(inset))
                .w(px(page_w))
                .h(px(h - inset * 2.0))
                .rounded(px(radius.clamp(2.0, 8.0) * 0.6))
                .bg(page)
                .child(bar(7., 8., page_w * 0.42, 3., text))
                .child(bar(7., 17., page_w * 0.7, 2., muted.opacity(0.6)))
                .child(bar(7., 23., page_w * 0.55, 2., muted.opacity(0.6)))
                .child(div().absolute().left(px(7.)).bottom(px(7.)).w(px(16.)).h(px(5.)).rounded(px(veil_design::radius::CONTROL)).bg(accent)),
        );
    root
}

impl SettingsView {
    // ---- theme -------------------------------------------------------------------

    /// Theme gallery: one card per preset and custom theme, each a drawn miniature.
    pub(super) fn item_theme(&mut self, st: &Settings, p: &Pal, cx: &mut Context<Self>) -> AnyElement {
        if p.ren.is_some_and(|r| r.nero) {
            return self.item_classic_themes(st, p, cx);
        }
        self.theme_gallery(st, p, cx)
    }

    /// Quiet: the gallery folded under one row ("Show" / "Hide"); a search unfolds it.
    fn item_classic_themes(&mut self, st: &Settings, p: &Pal, cx: &mut Context<Self>) -> AnyElement {
        let open = self.look.classic_open || !self.query.trim().is_empty();
        let toggle = Self::act(cx, |this, _, cx| {
            this.look.classic_open = !this.look.classic_open;
            cx.notify();
        });
        let head = row(
            p,
            "Classic themes",
            Some("The earlier looks, each with its own colours and type"),
            button("classic-themes", if open { "Hide" } else { "Show" }, ButtonKind::Normal, true, p, toggle),
        );
        div().flex().flex_col().child(head).when(open, |d| d.child(div().pt(px(6.)).pb(px(14.)).child(self.theme_gallery(st, p, cx)))).into_any_element()
    }

    /// Every preset and custom theme as a card.
    fn theme_gallery(&mut self, st: &Settings, p: &Pal, cx: &mut Context<Self>) -> AnyElement {
        let presets = veil_design::presets();
        let customs = self.themes.customs().to_vec();
        let right = st.appearance.sidebar_right;
        let radius = f32::from(st.appearance.page_radius);
        let cards = presets.iter().chain(customs.iter()).enumerate().map(|(i, t)| {
            let selected = st.theme.eq_ignore_ascii_case(&t.name);
            let name = t.name.clone();
            let weak = cx.entity().downgrade();
            let act: Act = Rc::new(move |window, app| {
                let name = name.clone();
                app::update_settings(app, move |s| s.theme = name);
                weak.update(app, |this, cx| this.sync_theme_inputs(window, cx)).ok();
            });
            let hover = p.st.hover;
            let el = div()
                .id(("theme", i))
                .w(px(124.))
                .flex()
                .flex_col()
                .gap(px(6.))
                .p(px(3.))
                .rounded(px(veil_design::radius::PANEL))
                .border_2()
                .border_color(if selected { p.accent } else { transparent_black() })
                .when(!selected, move |d| d.hover(move |s| s.bg(hover)))
                .child(mini(t, &FrameTint::default(), right, radius, 114.0, 72.0))
                .child(
                    div()
                        .px(px(2.))
                        .pb(px(2.))
                        .truncate()
                        .text_size(px(12.))
                        .line_height(px(16.))
                        .text_color(if selected { p.text } else { p.text2 })
                        .when(selected, |d| d.font_weight(gpui::FontWeight::MEDIUM))
                        .child(SharedString::from(t.name.clone())),
                );
            interactive(el, true, p, act)
        });
        div().flex().flex_wrap().gap(px(6.)).children(cards).into_any_element()
    }

    // ---- colour -------------------------------------------------------------------

    fn space_options(&self, st: &Settings, cx: &mut Context<Self>) -> Vec<(String, bool, Act)> {
        let cur = self.look.target.get();
        let mut opts = vec![("All spaces".to_owned(), cur == 0, self.pick_target(0, cx))];
        for sp in &st.spaces {
            let label = if sp.icon.is_empty() { sp.name.clone() } else { format!("{} {}", sp.icon, sp.name) };
            opts.push((label, cur == sp.id, self.pick_target(sp.id, cx)));
        }
        opts
    }

    fn pick_target(&self, id: u32, cx: &mut Context<Self>) -> Act {
        Self::act(cx, move |this, _, cx| {
            this.look.target.set(id);
            cx.notify();
        })
    }

    /// Colour: the gradient field, live preview, angle / intensity, curated gradients.
    pub(super) fn item_colour(&mut self, st: &Settings, p: &Pal, cx: &mut Context<Self>) -> AnyElement {
        if p.ren.is_some_and(|r| r.nero) {
            // Quiet: one row; the editor unfolds under it (a search or a tint in use opens it).
            let open = self.look.tint_open || !self.query.trim().is_empty();
            let toggle = Self::act(cx, |this, _, cx| {
                this.look.tint_open = !this.look.tint_open;
                cx.notify();
            });
            let used = !tint_of(st, 0).rgb().is_empty();
            let head = row(
                p,
                "Window tint",
                Some(if used { "The frame around the page is tinted" } else { "Colour the frame around the page" }),
                button("tint-open", if open { "Hide" } else { "Edit" }, ButtonKind::Normal, true, p, toggle),
            );
            let mut col = div().flex().flex_col().child(head);
            if open {
                col = col.child(div().pt(px(4.)).pb(px(14.)).child(self.tint_editor(st, p, cx)));
            }
            return col.into_any_element();
        }
        self.tint_editor(st, p, cx)
    }

    /// The tint editor: target space, field and preview, chips and presets.
    fn tint_editor(&mut self, st: &Settings, p: &Pal, cx: &mut Context<Self>) -> AnyElement {
        // The chosen space may have been deleted meanwhile.
        if self.look.target.get() != 0 && !st.spaces.iter().any(|s| s.id == self.look.target.get()) {
            self.look.target.set(0);
        }
        let space = self.look.target.get();
        let tint = tint_of(st, space);
        let n = tint.rgb().len();
        let theme = self.active_theme(cx);

        let mut col = div().flex().flex_col().gap(px(12.));
        if st.spaces.len() > 1 {
            let opts = self.space_options(st, cx);
            let desc = (space != 0).then(|| if inherits(st, space) { "Uses the colour of all spaces" } else { "This space has its own colour" });
            col = col.child(div().child(self.select_row("tint-target", "Applies to", desc, opts, p, cx)));
        }

        // Field + live preview side by side.
        let preview = mini(&theme, &tint_for_preview(st, space), st.appearance.sidebar_right, f32::from(st.appearance.page_radius), 220.0, FIELD_H + 2.0);
        let field_block = div().flex().gap(px(16.)).items_start().child(self.look.field.clone()).child(preview);

        // Chips: one per dot, with a remove button.
        let mut chips = div().flex().flex_wrap().gap(px(8.)).items_center().min_h(px(24.));
        if n == 0 {
            chips = chips.child(div().text_size(px(12.)).text_color(p.text3).child("Click the field to place a colour"));
        }
        for (i, hex) in tint.colors.iter().enumerate() {
            let rm: Act = Rc::new(move |_, cx| {
                edit_tint(cx, space, move |t| {
                    if i < t.colors.len() {
                        t.colors.remove(i);
                    }
                });
            });
            let chip = div()
                .id(("tint-chip", i))
                .h(px(24.))
                .pl(px(6.))
                .pr(px(4.))
                .gap(px(6.))
                .flex()
                .items_center()
                .rounded(px(veil_design::radius::PANEL))
                .border_1()
                .border_color(p.border)
                .text_size(px(12.))
                .text_color(p.text2)
                .child(div().size(px(10.)).rounded_full().bg(hex_colour(hex)))
                .child(SharedString::from(hex.clone()))
                .child(div().w(px(14.)).text_color(p.text3).flex().justify_center().child("\u{d7}"));
            chips = chips.child(interactive(chip, true, p, rm));
        }
        let compact = |label: &'static str, control: Entity<Slider>| {
            div()
                .flex()
                .items_center()
                .justify_between()
                .min_h(px(32.))
                .child(div().text_size(px(13.)).text_color(p.text).child(label))
                .child(control)
        };
        let mut sliders = div().flex().flex_col();
        if n >= 2 {
            sliders = sliders.child(compact("Angle", self.look.angle.clone()));
        }
        if n >= 1 {
            sliders = sliders.child(compact("Intensity", self.look.intensity.clone()));
        }


        // Curated gradients and the reset.
        let mut presets = div().flex().flex_wrap().gap(px(8.)).items_center();
        let frame = hsla(theme.palette.window_bg);
        for (i, (_, colors, angle)) in GRADIENTS.iter().enumerate() {
            let sample = FrameTint { colors: colors.iter().map(|c| (*c).to_owned()).collect(), angle: *angle, intensity: 100 };
            let selected = n == colors.len() && tint.colors.iter().zip(colors.iter()).all(|(a, b)| a.eq_ignore_ascii_case(b));
            let mut sw = div().relative().size_full().rounded(px(veil_design::radius::CONTROL)).overflow_hidden().bg(frame);
            for layer in tint_layers(&sample, frame) {
                sw = sw.child(div().absolute().top(px(0.)).left(px(0.)).size_full().bg(layer));
            }
            let (list, angle) = (colors.iter().map(|c| (*c).to_owned()).collect::<Vec<_>>(), *angle);
            let act: Act = Rc::new(move |_, cx| {
                let list = list.clone();
                edit_tint(cx, space, move |t| {
                    t.colors = list;
                    t.angle = angle;
                    t.intensity = PRESET_INTENSITY;
                });
            });
            let el = div()
                .id(("gradient", i))
                .w(px(44.))
                .h(px(30.))
                .p(px(2.))
                .rounded(px(veil_design::radius::CONTROL))
                .border_1()
                .border_color(if selected { p.accent } else { p.border })
                .child(sw);
            presets = presets.child(interactive(el, true, p, act));
        }
        let none: Act = Rc::new(move |_, cx| edit_tint(cx, space, |t| t.colors.clear()));
        presets = presets.child(button("tint-none", "No tint", ButtonKind::Normal, n > 0, p, none));
        if space != 0 {
            let inherit: Act = Rc::new(move |_, cx| {
                app::update_settings(cx, move |s| {
                    if let Some(sp) = s.spaces.iter_mut().find(|d| d.id == space) {
                        sp.tint = None;
                    }
                });
            });
            presets = presets.child(button("tint-inherit", "Use all spaces", ButtonKind::Normal, !inherits(st, space), p, inherit));
        }
        col.child(presets).child(field_block).child(chips).child(sliders).into_any_element()
    }

    // ---- accent -------------------------------------------------------------------

    pub(super) fn item_accent(&mut self, _st: &Settings, p: &Pal, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.active_theme(cx);
        let cur = theme.palette.accent;
        let mut swatches = div().flex().flex_wrap().gap(px(6.)).items_center();
        for (i, (_, hex)) in ACCENTS.iter().enumerate() {
            let colour = hex_colour(hex);
            let selected = hex_of(cur).eq_ignore_ascii_case(hex);
            let c = parse_hex_field(hex).unwrap_or(cur);
            let el = div()
                .id(("accent", i))
                .size(px(26.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .border_2()
                .border_color(if selected { p.text } else { transparent_black() })
                .child(div().size(px(16.)).rounded_full().bg(colour));
            let act = Self::act(cx, move |this, window, cx| this.edit_theme(window, cx, move |t| set_color(t, ColorField::Accent, c)));
            swatches = swatches.child(interactive(el, true, p, act));
        }
        let bad = self.look.accent_bad;
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(swatches)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(div().size(px(16.)).flex_none().rounded(px(veil_design::radius::CONTROL)).border_1().border_color(p.border).bg(hsla(cur)))
                    .child(div().w(px(104.)).child(self.look.accent_input.clone()))
                    .when(bad, |d| d.child(error_text("Use #RRGGBB.", p))),
            )
            .into_any_element()
    }

    // ---- layout ---------------------------------------------------------------------

    pub(super) fn item_sidebar_side(&mut self, st: &Settings, p: &Pal) -> AnyElement {
        let right = st.appearance.sidebar_right;
        let acts: Vec<Act> = vec![set(|s| s.appearance.sidebar_right = false), set(|s| s.appearance.sidebar_right = true)];
        row(p, "Sidebar position", None, segmented("sidebar-side", &["Left", "Right"], usize::from(right), true, 64.0, p, acts)).into_any_element()
    }

    // ---- text -----------------------------------------------------------------------

    /// Theme density: the shell's rows are 28 (Compact), 32 (Comfortable) or 36 px (Spacious).
    pub(super) fn item_density(&mut self, p: &Pal, cx: &mut Context<Self>) -> AnyElement {
        use veil_design::Density;
        let cur = match self.active_theme(cx).metrics.density {
            Density::Compact => 0,
            Density::Comfortable => 1,
            Density::Spacious => 2,
        };
        let pick = |d: Density| Self::act(cx, move |this, window, cx| this.edit_theme(window, cx, move |t| t.metrics.density = d));
        let acts: Vec<Act> = vec![pick(Density::Compact), pick(Density::Comfortable), pick(Density::Spacious)];
        row(
            p,
            "Density",
            Some("Row height of tabs and lists: 28, 32 or 36 px."),
            segmented("density", &["Compact", "Comfortable", "Spacious"], cur, true, 92.0, p, acts),
        )
        .into_any_element()
    }

    pub(super) fn item_ui_font(&mut self, p: &Pal, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.active_theme(cx);
        let current = theme.typography.ui_font.clone();
        let mut opts: Vec<(String, bool, Act)> = font_options(&current, &self.look.installed)
            .into_iter()
            .map(|f| {
                let sel = f == current && !self.look.font_custom;
                let choice = f.clone();
                let act = Self::act(cx, move |this, window, cx| {
                    this.look.font_custom = false;
                    this.look.font_error = None;
                    let choice = choice.clone();
                    this.edit_theme(window, cx, move |t| t.typography.ui_font = choice);
                });
                (font_label(&f), sel, act)
            })
            .collect();
        let other = Self::act(cx, |this, window, cx| {
            this.look.font_custom = true;
            this.look.font_input.read(cx).focus(window);
            cx.notify();
        });
        opts.push(("Other\u{2026}".to_owned(), self.look.font_custom, other));
        let value_row = self.select_row("ui-font", "Interface font", None, opts, p, cx);
        let show_input = self.look.font_custom;
        let mut col = div().flex().flex_col().child(value_row);
        if show_input {
            col = col.child(row(
                p,
                "Font family",
                None,
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .when_some(self.look.font_error.clone(), |d, e| d.child(error_text(e, p)))
                    .child(div().w(px(200.)).child(self.look.font_input.clone())),
            ));
        }
        col.into_any_element()
    }
}

/// The tint the preview shows for `space`: its own, or the global one it inherits.
fn tint_for_preview(st: &Settings, space: u32) -> FrameTint {
    if inherits(st, space) { tint_of(st, 0) } else { tint_of(st, space) }
}
