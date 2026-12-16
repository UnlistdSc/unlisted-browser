//! Appearance, Nero: the scenes, drawn previews of the real tab layouts, the tones and the
//! accents. Every control writes the setting it shows, so the window changes as you click.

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
        BlackVariant::Tide => Black::Tide,
        BlackVariant::Moss => Black::Moss,
        BlackVariant::Dusk => Black::Dusk,
        BlackVariant::Ember => Black::Ember,
    }
}

/// A drawn miniature of the window, `s` times its base size (168 x 104): the tab layout in the
/// colours of the chosen tone and accent.
pub(crate) fn layout_mini(layout: Layout, l: nero::Layers, accent: gpui::Hsla, s: f32) -> Div {
    let px = |v: f32| gpui::px(v * s);
    let bar = |x: f32, y: f32, w: f32, h: f32, colour: gpui::Hsla| div().absolute().left(px(x)).top(px(y)).w(px(w)).h(px(h)).rounded(px(1.0)).bg(colour);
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

/// The scenes as photograph tiles (`w` x `h`): each sets the photo, the tone, the accent and the
/// mode. `names`: written on the tiles (otherwise in a tooltip).
pub(crate) fn scene_tiles(st: &Settings, p: &Pal, w: f32, h: f32, names: bool) -> Vec<AnyElement> {
    use crate::backgrounds::{Source, Spec, thumbnail};
    let chosen = st.scene();
    veil_core::scenes::SCENES
        .iter()
        .enumerate()
        .map(|(i, scene)| {
            let img = thumbnail(&Spec::tile(Source::Photo(scene.id), w - 8.0, h - 8.0));
            let on = chosen.is_some_and(|c| c.id == scene.id);
            photo_tile(("scene", i), img, scene.name, names, on, true, w, h, p, set(move |s| s.apply_scene(scene)))
        })
        .collect()
}

/// Photographs on the card of the online ones, side by side.
const STRIP: usize = 6;

/// The online photographs (D-045) as a card as wide as its column (a flex column): a few of them side by side.
/// Chosen, the photograph changes by itself; nothing is downloaded before.
pub(crate) fn online_card(st: &Settings, enabled: bool, h: f32, p: &Pal) -> AnyElement {
    use crate::backgrounds::{Source, Spec, thumbnail};
    use veil_core::photos;
    thread_local! {
        /// The card's width as last laid out: each photograph is cut to its own share of it.
        static WIDTH: std::cell::Cell<f32> = const { std::cell::Cell::new(440.0) };
    }
    let on = enabled && st.online_photos();
    let share = (WIDTH.get() / STRIP as f32 / 2.0).round().max(4.0) * 2.0;
    let measure = gpui::canvas(
        |b, window, _| {
            let w = f32::from(b.size.width);
            if (WIDTH.replace(w) - w).abs() > 1.0 {
                window.on_next_frame(|window, _| window.refresh());
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .inset_0();
    let mut strip = div().absolute().inset_0().flex().child(measure);
    // One from every other topic, so they look as different as they are.
    for (i, topic) in photos::Topic::ALL.into_iter().step_by(2).chain([photos::Topic::Sea]).take(STRIP).enumerate() {
        let Some(photo) = photos::all().iter().filter(|x| x.topic == topic && x.light == photos::Light::Middle).nth(2) else { continue };
        let img = thumbnail(&Spec::tile(Source::Small(photo.id), share, h - 8.0));
        strip = strip.children(img.map(|img| {
            let img = gpui::img(gpui::ImageSource::Render(img)).flex_1().min_w_0().h_full().object_fit(gpui::ObjectFit::Fill);
            match i {
                0 => img.rounded_l(px(TILE_R)),
                STRIP_LAST => img.rounded_r(px(TILE_R)),
                _ => img,
            }
        }));
    }
    // It grows into the card: a percentage of a width not laid out yet would collapse (Settings).
    let picture = div()
        .relative()
        .flex_1()
        .min_w_0()
        .h_full()
        .rounded(px(TILE_R))
        .bg(p.st.hover)
        .child(strip)
        .child(
            div().absolute().left_0().right_0().bottom_0().h(px(64.)).rounded_b(px(TILE_R)).bg(gpui::linear_gradient(
                180.0,
                gpui::linear_color_stop(gpui::black().opacity(0.0), 0.0),
                gpui::linear_color_stop(gpui::black().opacity(0.7), 0.75),
            )),
        )
        .child(
            div()
                .absolute()
                .left(px(11.))
                .right(px(11.))
                .bottom(px(7.))
                .text_color(gpui::white())
                .child(div().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).child("New photos"))
                .child(div().text_size(px(12.)).line_height(px(16.)).text_color(gpui::white().opacity(0.85)).child(format!("{} photos from Wikimedia Commons, another in each new tab", photos::all().len()))),
        );
    let el = div()
        .id("online-photos")
        .flex()
        .h(px(h))
        .flex_none()
        .p(px(2.))
        .rounded(px(TILE_R + 4.0))
        .border_2()
        .border_color(if on { p.accent } else { transparent_black() })
        .child(picture);
    let act = set(|s| {
        s.new_tab.show_background = true;
        s.new_tab.background = veil_core::settings::NtpBackground::Online;
    });
    interactive(el, enabled, p, act).into_any_element()
}

const STRIP_LAST: usize = STRIP - 1;

/// Corners of a tile's picture (the ring around it is 4 px wider).
const TILE_R: f32 = 7.0;

/// A picture tile with the accent ring when chosen and, with `named`, its name at the bottom left.
#[allow(clippy::too_many_arguments)]
pub(crate) fn photo_tile(
    id: impl Into<gpui::ElementId>,
    img: Option<std::sync::Arc<gpui::RenderImage>>,
    name: impl Into<SharedString>,
    named: bool,
    on: bool,
    enabled: bool,
    w: f32,
    h: f32,
    p: &Pal,
    act: Act,
) -> AnyElement {
    const R: f32 = TILE_R;
    let name: SharedString = name.into();
    let picture = div()
        .relative()
        .size_full()
        .rounded(px(R))
        .bg(p.st.hover)
        .children(img.map(|img| gpui::img(gpui::ImageSource::Render(img)).size_full().rounded(px(R))))
        .when(named, |d| {
            d.child(
                div().absolute().left_0().right_0().bottom_0().h(px(44.)).rounded_b(px(R)).bg(gpui::linear_gradient(
                    180.0,
                    gpui::linear_color_stop(gpui::black().opacity(0.0), 0.0),
                    gpui::linear_color_stop(gpui::black().opacity(0.58), 0.7),
                )),
            )
            .child(div().absolute().left(px(9.)).bottom(px(6.)).text_size(px(12.)).line_height(px(16.)).text_color(gpui::white()).child(name.clone()))
        });
    let el = div()
        .id(id)
        .w(px(w))
        .h(px(h))
        .flex_none()
        .p(px(2.))
        .rounded(px(R + 4.))
        .border_2()
        .border_color(if on { p.accent } else { transparent_black() })
        .when(!on, |d| d.hover(|s| s.border_color(p.st.border_strong)))
        .when(!named, |d| d.tooltip(crate::tooltip::tooltip(name)))
        .child(picture);
    interactive(el, enabled, p, act).into_any_element()
}

/// A tile of the same size without a picture: an icon and a name, or only the name.
#[allow(clippy::too_many_arguments)]
pub(crate) fn plain_tile(id: &'static str, icon: Option<&'static str>, name: &'static str, on: bool, enabled: bool, w: f32, h: f32, p: &Pal, act: Act) -> AnyElement {
    let el = div()
        .id(id)
        .w(px(w))
        .h(px(h))
        .flex_none()
        .p(px(2.))
        .rounded(px(TILE_R + 4.))
        .border_2()
        .border_color(if on { p.accent } else { transparent_black() })
        .when(!on, |d| d.hover(|s| s.border_color(p.st.border_strong)))
        .child(
            div()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(6.))
                .rounded(px(TILE_R))
                .border_1()
                .border_color(p.border)
                .bg(p.st.hover)
                .text_size(px(12.))
                .text_color(p.text2)
                .children(icon.map(|i| crate::assets::icon(i, 18., p.text2)))
                .child(name),
        );
    interactive(el, enabled, p, act).into_any_element()
}

/// The layers and the accent the miniatures are drawn in.
fn mini_colours(st: &Settings, p: &Pal) -> (nero::Layers, gpui::Hsla) {
    let light = st.nero.mode == NeroMode::Light;
    let black = black_of(st.nero.black);
    let l = if light { nero::light_layers(black) } else { nero::layers(black) };
    let accent = veil_design::Color::parse_hex(&crate::accent::effective_hex(st));
    (l, accent.map_or(p.accent, |a| hsla(if light { nero::accent_on_light(a, l.surface) } else { a })))
}

/// The present layout drawn large (the welcome's preview).
pub(crate) fn layout_large(st: &Settings, p: &Pal, s: f32) -> Div {
    let (l, accent) = mini_colours(st, p);
    layout_mini(st.layout.classic(), l, accent, s)
}

/// How much larger than its base the cards' miniature is.
const CARD_SCALE: f32 = 1.2;

/// Tab layout miniatures for the given layouts (the Settings page and the welcome step).
pub(crate) fn layout_cards(st: &Settings, p: &Pal, layouts: &[(Layout, &'static str)]) -> Div {
    let (l, accent_colour) = mini_colours(st, p);
    let mut row = div().flex().flex_wrap().gap(px(8.));
    for (i, (value, name)) in layouts.iter().copied().enumerate() {
        let selected = st.layout.classic() == value;
        let act = set(move |s| s.layout = value);
        row = row.child(card(("look-layout", i), selected, name, layout_mini(value, l, accent_colour, CARD_SCALE), p, act));
    }
    row
}

impl SettingsView {
    /// Quiet's look, one row each (label and a short description left, the control right):
    /// Scene, Mode, Tone, Accent, Tab layout, Active tab, Corners, Density.
    pub(super) fn item_nero_look(&mut self, st: &Settings, p: &Pal, cx: &mut Context<Self>) -> AnyElement {
        let mut shown = st.clone();
        crate::online_photos::show_colors(&mut shown);
        let st = &shown;
        let n = &st.nero;
        let line = |el: Div, first: bool| el.when(!first, |d| d.border_t_1().border_color(p.border));

        let labels: Vec<&str> = NeroMode::ALL.iter().map(|m| m.label()).collect();
        let at = NeroMode::ALL.iter().position(|&m| m == n.mode).unwrap_or(0);
        let acts = NeroMode::ALL.iter().map(|&m| set(move |s| s.nero.mode = m)).collect();
        let mode = segmented("look-mode", &labels, at, true, 72., p, acts);

        let tones = BlackVariant::offered(n.mode).iter().map(|&b| (b.label().to_owned(), b.chosen(n.black, n.mode), set(move |s| {
            crate::online_photos::own_colors(s);
            s.nero.black = b;
        }))).collect();
        let tone = self.select_row("look-tone", "Tone", Some("The colour the window is built from"), tones, p, cx);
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

        let name = st.scene().map_or("Sets the photo, tone, accent and mode together", |s| s.name);
        let scenes = div()
            .pb(px(14.))
            .child(row(p, "Scene", Some(name), div()))
            .child(div().mx(px(-4.)).flex().flex_wrap().gap(px(3.)).children(scene_tiles(st, p, 127., 82., false)));
        div()
            .flex()
            .flex_col()
            .child(line(scenes, true))
            .child(line(row(p, "Mode", Some("Dark or light"), mode), false))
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
            crate::online_photos::own_colors(s);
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
    out.child(interactive(wall, true, p, set(|s| {
        crate::online_photos::own_colors(s);
        s.nero.accent_mode = AccentMode::FromWallpaper;
    })))
}
