//! Appearance, Nero: drawn previews of the real tab layouts, the four blacks and the accents.
//! Every card writes the setting it shows (`layout`, `nero.black`, `nero.accent_mode`,
//! `nero.accent`), so the window changes as you click.

use gpui::{AnyElement, Context, Div, FontWeight, InteractiveElement, IntoElement, ParentElement, SharedString, Styled, div, prelude::*, px, transparent_black};
use veil_core::settings::{AccentMode, AccentPreset, BlackVariant, Density, Layout, NeroMode, NeroSettings, Settings, TabMarker};
use veil_design::nero::{self, Black};

use super::controls::{Act, Pal, interactive, row, segmented};
use super::view::{SettingsView, set};
use crate::theme::hsla;

pub(crate) const CARD_W: f32 = 168.0;
const CARD_H: f32 = 104.0;

pub(crate) fn black_of(b: BlackVariant) -> Black {
    match b {
        BlackVariant::Graphite => Black::Graphite,
        BlackVariant::Navy => Black::Navy,
        BlackVariant::Neutral => Black::Neutral,
        BlackVariant::Warm => Black::Warm,
        BlackVariant::Cool => Black::Cool,
        BlackVariant::Oled => Black::Oled,
    }
}

fn bar(x: f32, y: f32, w: f32, h: f32, colour: gpui::Hsla) -> Div {
    div().absolute().left(px(x)).top(px(y)).w(px(w)).h(px(h)).rounded(px(1.0)).bg(colour)
}

/// A drawn miniature of the window: tab layout in the colours of the chosen black and accent.
pub(crate) fn layout_mini(layout: Layout, l: nero::Layers, accent: gpui::Hsla) -> Div {
    let (void, surface, lift, t1, t3) = (hsla(l.void), hsla(l.surface), hsla(l.lift), hsla(l.t1), hsla(l.t3));
    let root = div().relative().w(px(CARD_W)).h(px(CARD_H)).flex_none().overflow_hidden().rounded(px(veil_design::radius::PANEL)).bg(void);
    match layout {
        Layout::Horizontal => root
            // A strip of tabs on top, the page below.
            .child(div().absolute().left(px(8.)).top(px(8.)).w(px(46.)).h(px(12.)).rounded(px(veil_design::radius::CONTROL)).bg(lift))
            .child(bar(14., 13., 24., 2., t1))
            .child(bar(62., 13., 28., 2., t3))
            .child(bar(100., 13., 20., 2., t3))
            .child(div().absolute().left(px(8.)).top(px(26.)).w(px(CARD_W - 16.)).h(px(CARD_H - 34.)).rounded(px(veil_design::radius::CONTROL)).bg(surface))
            .child(bar(18., 38., 60., 3., t1))
            .child(bar(18., 48., 96., 2., t3))
            .child(div().absolute().left(px(18.)).top(px(CARD_H - 24.)).w(px(20.)).h(px(6.)).rounded(px(veil_design::radius::CONTROL)).bg(accent)),
        Layout::Zen => root
            // No tabs on screen: the page fills the window.
            .child(div().absolute().left(px(8.)).top(px(8.)).w(px(CARD_W - 16.)).h(px(CARD_H - 16.)).rounded(px(veil_design::radius::CONTROL)).bg(surface))
            .child(bar(18., 20., 60., 3., t1))
            .child(bar(18., 30., 96., 2., t3))
            .child(div().absolute().left(px(18.)).top(px(CARD_H - 24.)).w(px(20.)).h(px(6.)).rounded(px(veil_design::radius::CONTROL)).bg(accent)),
        _ => root
            // Tabs down the side, the page beside them.
            .child(div().absolute().left(px(6.)).top(px(14.)).w(px(40.)).h(px(12.)).rounded(px(veil_design::radius::CONTROL)).bg(lift))
            .child(bar(12., 19., 24., 2., t1))
            .child(bar(12., 36., 28., 2., t3))
            .child(bar(12., 48., 20., 2., t3))
            .child(div().absolute().left(px(52.)).top(px(8.)).w(px(CARD_W - 60.)).h(px(CARD_H - 16.)).rounded(px(veil_design::radius::CONTROL)).bg(surface))
            .child(bar(62., 20., 50., 3., t1))
            .child(bar(62., 30., 80., 2., t3))
            .child(div().absolute().left(px(62.)).top(px(CARD_H - 24.)).w(px(20.)).h(px(6.)).rounded(px(veil_design::radius::CONTROL)).bg(accent)),
    }
}

/// A selectable card: the miniature with its name under it.
pub(crate) fn card(id: (&'static str, usize), selected: bool, name: &str, preview: impl IntoElement, p: &Pal, act: Act) -> gpui::Stateful<Div> {
    let hover = p.st.hover;
    let ring = if selected { p.accent } else { transparent_black() };
    let el = div()
        .id(id)
        .flex()
        .flex_col()
        .gap(px(6.))
        .p(px(3.))
        .rounded(px(veil_design::radius::PANEL))
        .border_2()
        .border_color(ring)
        .when(!selected, move |d| d.hover(move |s| s.bg(hover)))
        .child(preview)
        .child(
            div()
                .px(px(2.))
                .pb(px(2.))
                .text_size(px(12.))
                .line_height(px(16.))
                .text_color(if selected { p.text } else { p.text2 })
                .when(selected, |d| d.font_weight(FontWeight::MEDIUM))
                .child(SharedString::from(name.to_owned())),
        );
    interactive(el, true, p, act)
}

pub(crate) fn caption(text: &str, p: &Pal) -> Div {
    div().text_size(px(12.)).line_height(px(16.)).font_weight(FontWeight::MEDIUM).text_color(p.text3).child(SharedString::from(text.to_owned()))
}


/// Tab layout miniatures for the given layouts (the Settings page and the welcome step).
pub(crate) fn layout_cards(st: &Settings, p: &Pal, layouts: &[(Layout, &'static str)]) -> Div {
    let light = st.nero.mode == NeroMode::Light;
    let black = black_of(st.nero.black);
    let l = if light { nero::light_layers(black) } else { nero::layers(black) };
    let accent = veil_design::Color::parse_hex(&crate::accent::effective_hex(st));
    let accent_colour = accent.map_or(p.accent, |a| hsla(if light { nero::accent_on_light(a, l.surface) } else { a }));
    let mut row = div().flex().flex_wrap().gap(px(8.));
    for (i, (value, name)) in layouts.iter().copied().enumerate() {
        let selected = st.layout.classic() == value;
        let act = set(move |s| s.layout = value);
        row = row.child(card(("look-layout", i), selected, name, layout_mini(value, l, accent_colour), p, act));
    }
    row
}

/// The four blacks as drawn swatches.
pub(crate) fn black_cards(st: &Settings, p: &Pal) -> Div {
    let mut row = div().flex().flex_wrap().gap(px(8.));
    let light = st.nero.mode == NeroMode::Light;
    for (i, &b) in BlackVariant::offered(st.nero.mode).iter().enumerate() {
        let l = if light { nero::light_layers(black_of(b)) } else { nero::layers(black_of(b)) };
        let selected = b.chosen(st.nero.black, st.nero.mode);
        let swatch = div()
            .relative()
            .w(px(CARD_W / 2.0 + 8.))
            .h(px(48.))
            .flex_none()
            .overflow_hidden()
            .rounded(px(veil_design::radius::PANEL))
            .bg(hsla(l.void))
            .child(div().absolute().left(px(10.)).top(px(10.)).w(px(CARD_W / 2.0 - 12.)).h(px(28.)).rounded(px(veil_design::radius::CONTROL)).bg(hsla(l.surface)))
            .child(div().absolute().left(px(18.)).top(px(18.)).w(px(24.)).h(px(4.)).rounded(px(1.)).bg(hsla(l.t1)))
            .child(div().absolute().left(px(18.)).top(px(26.)).w(px(40.)).h(px(3.)).rounded(px(1.)).bg(hsla(l.t3)));
        row = row.child(card(("look-black", i), selected, b.label(), swatch, p, set(move |s| s.nero.black = b)));
    }
    row
}

/// The eight accents as dots; `wallpaper` adds the "From wallpaper" choice.
pub(crate) fn accent_dots(st: &Settings, p: &Pal, wallpaper: bool) -> Div {
    let mut row = div().flex().flex_wrap().gap(px(8.)).items_center();
    for (i, a) in AccentPreset::ALL.into_iter().enumerate() {
        let colour = veil_design::Color::parse_hex(a.hex()).map_or(p.accent, hsla);
        let selected = st.nero.accent_mode == AccentMode::Preset && st.nero.accent == a;
        let el = div()
            .id(("look-accent", i))
            .size(px(28.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .border_2()
            .border_color(if selected { p.text } else { transparent_black() })
            .child(div().size(px(18.)).rounded_full().bg(colour));
        let act = set(move |s| {
            s.nero.accent_mode = AccentMode::Preset;
            s.nero.accent = a;
        });
        row = row.child(interactive(el, true, p, act));
    }
    if wallpaper {
        let on = st.nero.accent_mode == AccentMode::FromWallpaper;
        let from_wallpaper = div()
            .id("look-accent-wallpaper")
            .h(px(28.))
            .px(px(12.))
            .flex()
            .items_center()
            .rounded_full()
            .border_1()
            .border_color(if on { p.accent } else { p.border })
            .text_size(px(12.))
            .text_color(if on { p.text } else { p.text2 })
            .child("From wallpaper");
        row = row.child(interactive(from_wallpaper, true, p, set(|s| s.nero.accent_mode = AccentMode::FromWallpaper)));
    }
    row
}

impl SettingsView {
    /// Quiet's look, one row each (label and a short description left, the control right):
    /// Mode, Tone, Accent, Tab layout, Active tab, Corners, Density.
    pub(super) fn item_nero_look(&mut self, st: &Settings, p: &Pal, cx: &mut Context<Self>) -> AnyElement {
        let n = &st.nero;
        let line = |el: Div, first: bool| el.when(!first, |d| d.border_t_1().border_color(p.border));

        let labels: Vec<&str> = NeroMode::ALL.iter().map(|m| m.label()).collect();
        let at = NeroMode::ALL.iter().position(|&m| m == n.mode).unwrap_or(0);
        let acts = NeroMode::ALL.iter().map(|&m| set(move |s| s.nero.mode = m)).collect();
        let mode = segmented("look-mode", &labels, at, true, 72., p, acts);

        let tones = BlackVariant::offered(n.mode).iter().map(|&b| (b.label().to_owned(), b.chosen(n.black, n.mode), set(move |s| s.nero.black = b))).collect();
        let tone = self.select_row("look-tone", "Tone", Some("The greys the window is built from"), tones, p, cx);
        let accent_name = match n.accent_mode {
            AccentMode::Preset => n.accent.label(),
            AccentMode::Custom => "Custom",
            AccentMode::FromWallpaper => "From wallpaper",
        };

        let layouts = [(Layout::Vertical, "Side"), (Layout::Horizontal, "Top"), (Layout::Zen, "Compact")];
        let labels: Vec<&str> = layouts.iter().map(|l| l.1).collect();
        let at = layouts.iter().position(|l| l.0 == st.layout.classic()).unwrap_or(0);
        let acts = layouts.iter().map(|&(v, _)| set(move |s| s.layout = v)).collect();
        let layout = segmented("look-layout", &labels, at, true, 72., p, acts);

        let labels: Vec<&str> = TabMarker::ALL.iter().map(|m| m.label()).collect();
        let at = TabMarker::ALL.iter().position(|&m| m == n.marker).unwrap_or(0);
        let acts = TabMarker::ALL.iter().map(|&m| set(move |s| s.nero.marker = m)).collect();
        let marker = segmented("look-marker", &labels, at, true, 72., p, acts);

        // Corners: the nearest of the three presets is shown chosen (Customize has the fine slider).
        let r = n.radius.min(NeroSettings::RADIUS_MAX);
        let presets = NeroSettings::RADIUS_PRESETS;
        let labels: Vec<&str> = presets.iter().map(|&(_, l)| l).collect();
        let at = presets.iter().enumerate().min_by_key(|(_, (v, _))| v.abs_diff(r)).map_or(1, |(i, _)| i);
        let acts = presets.iter().map(|&(v, _)| set(move |s| s.nero.radius = v)).collect();
        let corners = segmented("look-corners", &labels, at, true, 72., p, acts);

        let labels: Vec<&str> = Density::ALL.iter().map(|d| d.label()).collect();
        let at = Density::ALL.iter().position(|&d| d == n.density).unwrap_or(1);
        let acts = Density::ALL.iter().map(|&d| set(move |s| s.nero.density = d)).collect();
        let density = segmented("look-density", &labels, at, true, 92., p, acts);

        div()
            .flex()
            .flex_col()
            .child(line(row(p, "Mode", Some("Dark or light"), mode), true))
            .child(line(div().child(tone), false))
            .child(line(row(p, "Accent", Some(accent_name), accent_swatches(st, p)), false))
            .child(line(row(p, "Tab layout", Some("Tabs at the side, on top, or hidden until needed"), layout), false))
            .child(line(row(p, "Active tab", Some("How the selected tab is marked besides its fill"), marker), false))
            .child(line(row(p, "Corners", Some("Roundness of the page, menus and controls"), corners), false))
            .child(line(row(p, "Density", Some("Height of tabs and rows"), density), false))
            .into_any_element()
    }
}

/// The eight accents as small dots (and "From wallpaper"), the chosen one ringed.
fn accent_swatches(st: &Settings, p: &Pal) -> Div {
    let mut out = div().flex().items_center().gap(px(4.));
    for (i, a) in AccentPreset::ALL.into_iter().enumerate() {
        let colour = veil_design::Color::parse_hex(a.hex()).map_or(p.accent, hsla);
        let on = st.nero.accent_mode == AccentMode::Preset && st.nero.accent == a;
        let el = div()
            .id(("look-accent", i))
            .size(px(26.))
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .border_2()
            .border_color(if on { p.text2 } else { transparent_black() })
            .tooltip(crate::tooltip::tooltip(a.label()))
            .child(div().size(px(16.)).rounded_full().bg(colour));
        let act = set(move |s| {
            s.nero.accent_mode = AccentMode::Preset;
            s.nero.accent = a;
        });
        out = out.child(interactive(el, true, p, act));
    }
    let on = st.nero.accent_mode == AccentMode::FromWallpaper;
    let wall = div()
        .id("look-accent-wallpaper")
        .ml(px(6.))
        .h(px(24.))
        .px(px(10.))
        .flex()
        .items_center()
        .rounded(px(p.r_btn))
        .border_1()
        .border_color(if on { p.text2 } else { p.border })
        .text_size(px(12.))
        .text_color(if on { p.text } else { p.text2 })
        .child("From wallpaper");
    out.child(interactive(wall, true, p, set(|s| s.nero.accent_mode = AccentMode::FromWallpaper)))
}
