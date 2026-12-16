//! Rendering of the browser window: layouts, tab strip, sidebar, palette overlay, native pages.

use std::sync::atomic::{AtomicU64, Ordering};

use gpui::{
    AnimationExt, AnyElement, App, Bounds, ClickEvent, Div, FontWeight, Hsla, InteractiveElement,
    IntoElement, KeyDownEvent, MouseButton, ParentElement, Pixels, Render, Stateful, StatefulInteractiveElement,
    Styled, WindowControlArea, canvas, div, prelude::*, px, relative, transparent_black,
};
use veil_core::folders::DragItem;
use veil_design::Theme;
use veil_motion::Easing;

use super::*;
use super::anim;
use veil_motion::Category;
use crate::fuzzy;
use crate::motion::{self, Kind};
use super::overlays::{self, Surface};
use super::shell::overlay::Phase;
use super::shell::tokens::Tokens as RTokens;
use crate::theme::{ThemeExt, control_height, font_family, hsla};

/// `text` shortened with an ellipsis to fit `width` DIP in the UI font (empty when no room).
pub(super) fn fit_text(cx: &App, text: &SharedString, weight: FontWeight, size: f32, width: f32) -> SharedString {
    if width < 8.0 {
        return SharedString::default();
    }
    let mut font = gpui::font(font_family(&cx.theme().typography.ui_font, false));
    font.weight = weight;
    let mut runs = vec![gpui::TextRun {
        len: text.len(),
        font: font.clone(),
        color: gpui::black(),
        background_color: None,
        underline: None,
        strikethrough: None,
    }];
    cx.text_system().line_wrapper(font, px(size)).truncate_line(text.clone(), px(width), "\u{2026}", &mut runs)
}
const ZEN_STRIP: f32 = 4.0;
/// Sidebar selection glide. Off: at runtime the indicator did not paint (active row left
/// without a fill), so rows paint their own selected fill until it is fixed.
const GLIDE_ROWS: bool = false;
pub(super) mod organise;
pub(super) mod sidebar;
pub(super) mod spaces;
pub(super) mod reader;
pub(super) mod split;
/// Sidebar geometry (PDR §9): 208 default, 176..320 resizable, 44 collapsed rail.
const SIDEBAR_MIN: f32 = 176.0;
const SIDEBAR_MAX: f32 = 320.0;
/// Double click on the resize handle restores this width.
const SIDEBAR_DEFAULT: u16 = 208;
/// Collapsed rail width.
const RAIL_W: f32 = 44.0;
/// Content inset around the floating page frame.
const INSET: f32 = 8.0;
/// Radius of the floating page card (vertical layout); 0 in fullscreen.
const PAGE_RADIUS: f32 = veil_design::radius::PAGE;
/// Vertical layout: height of the band above the page card (caption buttons, actions) and
/// of the sidebar header beside it.
const BAND_H: f32 = 40.0;
/// Sidebar list rows and Essentials cells.
const ROW_H: f32 = 36.0;
const ROW_RADIUS: f32 = veil_design::radius::CONTROL;
const CELL_H: f32 = 40.0;
/// Horizontal shell geometry (shell reference board): strip 46, tab 196 x 34 with radius 9,
/// toolbar 52, address bar 34 high and at most 640 wide, centred.
const STRIP_H: f32 = 46.0;
const TAB_H: f32 = 34.0;
const TAB_RADIUS: f32 = veil_design::radius::PANEL;
const TAB_PIN_W: f32 = 40.0;
/// Tabs shrink from 196 towards 76 before the strip scrolls.
const TAB_MIN_W: f32 = 76.0;
const TAB_MAX_W: f32 = 196.0;
/// Space before the first and after the last tab (room for the active tab's outer fillets).
const TAB_LEAD: f32 = 10.0;
/// Tab separators: 1 DIP, this tall, centred on the tab.
const SEP_H: f32 = 16.0;
const NEW_TAB: f32 = 28.0;
const TOOLBAR_H: f32 = 52.0;
const URL_MAX_W: f32 = 640.0;
const CAPTION_W: f32 = 46.0;
/// Size of the window-control icons (minimise, maximise, restore, close).
pub(super) const CAPTION_ICON: f32 = 14.0;
/// Menu row height and padding (PDR §10.3).
pub(super) const MENU_ROW: f32 = 32.0;
/// Height of a group label in the omnibox dropdown ("Open tabs", "Bookmarks", ...).
const OMNI_GROUP_H: f32 = 24.0;
pub(super) const MENU_PAD: f32 = 6.0;
pub(super) const MENU_RADIUS: f32 = veil_design::radius::PANEL;
/// Radius of buttons.
const BTN_RADIUS: f32 = veil_design::radius::CONTROL;

static ANIM_SEQ: AtomicU64 = AtomicU64::new(1);

pub(super) fn next_anim_id() -> u64 {
    ANIM_SEQ.fetch_add(1, Ordering::Relaxed)
}

/// Shared action callback used by mouse and keyboard activation.
type Act = Rc<dyn Fn(&mut Window, &mut App)>;

fn act(
    cx: &Context<BrowserWindow>,
    f: impl Fn(&mut BrowserWindow, &mut Window, &mut Context<BrowserWindow>) + 'static,
) -> Act {
    let weak = cx.entity().downgrade();
    Rc::new(move |window, app| {
        let _ = weak.update(app, |this, cx| f(this, window, cx));
    })
}

fn activates(ev: &KeyDownEvent) -> bool {
    matches!(ev.keystroke.key.as_str(), "enter" | "space")
}

/// Theme colours and sizes resolved once per frame. All sizes derive from the UI font size.
pub(super) struct Colors {
    window_bg: Hsla,
    sidebar: Hsla,
    surface: Hsla,
    elevated: Hsla,
    /// Opaque `surface` token for menus and popovers.
    panel: Hsla,
    /// Toolbar and active tab (one surface).
    toolbar: Hsla,
    /// Vertical layout: the one continuous surface around the floating page card (the
    /// darkest of window, sidebar and toolbar tokens), and the card's hairline ring.
    frame: Hsla,
    card_ring: Hsla,
    /// Frame tint (D-020): gradient image painted into the frame pieces, and the spec used to
    /// colour the page-card corner masks at their own position. `None` = solid `frame`.
    pub(in crate::browser_window) tint: Option<(Arc<gpui::RenderImage>, Rc<crate::tint::TintSpec>)>,
    /// Paper texture over the frame (Carta palette, `appearance.signature.paper`): the tile and
    /// its 0..1 opacity.
    pub(in crate::browser_window) texture: Option<(Arc<gpui::RenderImage>, f32)>,
    /// Sidebar row fills: raised surfaces on a solid frame, translucent ones on a tint.
    row_selected: Hsla,
    row_hover: Hsla,
    /// Page card corner radius and compact mode (`appearance.page_radius` / `.compact`).
    pub(in crate::browser_window) page_radius: f32,
    pub(in crate::browser_window) compact: bool,
    border: Hsla,
    text: Hsla,
    text2: Hsla,
    text3: Hsla,
    accent: Hsla,
    danger: Hsla,
    ring: Hsla,
    radius_sm: f32,
    radius_md: f32,
    size: f32,
    ctl: f32,
    /// Toolbar button hitbox (spec A2: 32 x 32).
    hit: f32,
    toolbar_h: f32,
    /// LiquidGlass optical cues (edge highlight, stronger elevation). PARTIAL: no refraction.
    glass: bool,
    highlight: Hsla,
    /// Hover / pressed / selected / strong border / success (Obsidian PDR §8).
    st: crate::theme::StateTokens,
    /// Translucent edge of floating surfaces (menus, popovers, raised rows).
    hairline: Hsla,
    /// Elevation shadow stacks (`veil_design::Elevation`).
    shadow_raised: Vec<gpui::BoxShadow>,
    shadow_float: Vec<gpui::BoxShadow>,
    dark: bool,
    /// Monospace family (kbd hints).
    mono: SharedString,
    /// Renaissance tokens of the active (or space) theme: menus, popovers and the shell.
    pub(in crate::browser_window) rt: RTokens,
}

impl Colors {
    /// Private windows get a subtle accent tint on the window surfaces.
    pub(super) fn new_for(t: &Theme, private: bool, eff: crate::material::Effective) -> Self {
        let p = &t.palette;
        let ctl = control_height(t);
        let alpha = crate::material::chrome_alpha(t, eff);
        let tint = |c: Hsla| if private { c.blend(hsla(p.accent).opacity(0.07)) } else { c };
        // Only chrome bars become translucent; window_bg (native pages) stays opaque.
        let chrome = |c: Hsla| tint(c).opacity(alpha);
        Self {
            window_bg: tint(hsla(p.window_bg)),
            sidebar: chrome(hsla(p.sidebar)),
            surface: chrome(hsla(p.surface)),
            elevated: hsla(p.elevated),
            panel: hsla(p.surface),
            // Never tinted: the address bar and the active tab must keep their contrast with
            // it; private windows are marked by the tinted strip and the Private badge.
            toolbar: hsla(p.toolbar.unwrap_or(p.surface)).opacity(alpha),
            frame: {
                let luma = |c: veil_design::Color| 0.2126 * f32::from(c.r) + 0.7152 * f32::from(c.g) + 0.0722 * f32::from(c.b);
                let darkest = [p.window_bg, p.sidebar, p.toolbar.unwrap_or(p.surface)]
                    .into_iter()
                    .fold(p.window_bg, |a, b| if luma(b) < luma(a) { b } else { a });
                tint(hsla(darkest)).opacity(alpha)
            },
            card_ring: hsla(p.text).opacity(if t.appearance == veil_design::Appearance::Dark { 0.08 } else { 0.10 }),
            tint: None,
            texture: None,
            row_selected: hsla(p.elevated),
            row_hover: crate::theme::state_tokens(t).hover,
            page_radius: PAGE_RADIUS,
            compact: false,
            border: hsla(p.border).opacity(t.metrics.border_opacity),
            text: hsla(p.text),
            text2: hsla(p.text_secondary),
            text3: hsla(p.text_muted),
            accent: hsla(p.accent),
            danger: hsla(p.danger),
            ring: hsla(p.focus_ring),
            radius_sm: veil_design::radius::CONTROL,
            radius_md: veil_design::radius::CONTROL,
            size: t.typography.ui_font_size,
            ctl,
            hit: 32.0_f32.max(ctl),
            toolbar_h: TOOLBAR_H,
            glass: eff == crate::material::Effective::Glass,
            highlight: hsla(p.text).opacity(0.10),
            st: crate::theme::state_tokens(t),
            hairline: crate::theme::hairline(t),
            shadow_raised: crate::theme::shadows(t, veil_design::Elevation::Raised),
            shadow_float: crate::theme::shadows(t, veil_design::Elevation::Floating),
            dark: t.appearance == veil_design::Appearance::Dark,
            mono: crate::theme::mono_family(t),
            rt: RTokens::from_theme(t),
        }
    }
}

/// Make a button keyboard accessible: Tab stop, theme focus ring, Enter/Space activation.
fn focusable(el: Stateful<Div>, c: &Colors, action: Act) -> Stateful<Div> {
    let ring = c.ring;
    let on_key = action.clone();
    el.tab_index(0)
        .border_1()
        .border_color(transparent_black())
        .when(crate::focus_visible::keyboard(), |d| d.focus(move |s| s.border_color(ring)))
        .cursor_pointer()
        .on_click(move |_: &ClickEvent, window, cx| {
            cx.stop_propagation();
            action(window, cx);
        })
        .on_key_down(move |ev, window, cx| {
            if activates(ev) {
                cx.stop_propagation();
                on_key(window, cx);
            }
        })
}

fn tip_for(id: &str) -> &'static str {
    match id {
        "back" => "Back  Alt+Left",
        "forward" => "Forward  Alt+Right",
        "reload" => "Reload  Ctrl+R",
        "home" => "Home  Alt+Home",
        "new-tab" | "sidebar-new-tab" => "New tab  Ctrl+T",
        "sidebar-toggle" => "Toggle sidebar  Ctrl+Shift+S",
        "settings-gear" => "Settings  Ctrl+,",
        "shield" => "Site protection",
        "downloads" => "Downloads  Ctrl+J",
        "bookmark" => "Bookmark this page  Ctrl+D",
        "reader" => "Reader view  F9",
        "main-menu" => "Menu",
        "find-prev" => "Previous match",
        "find-next" => "Next match",
        "find-close" => "Close find",
        _ => "",
    }
}

fn icon_button(id: &'static str, glyph: &'static str, enabled: bool, c: &Colors, action: Act) -> Stateful<Div> {
    icon_button_fade(id, glyph, glyph, 0.0, enabled, c, action)
}

/// Shared chrome icon button: hover background and press darkening interpolate through
/// `veil-motion` (only while transitioning); `mix` cross-fades between two glyphs
/// (0 = `glyph`, 1 = `alt`).
fn icon_button_fade(
    id: &'static str,
    glyph: &'static str,
    alt: &'static str,
    mix: f32,
    enabled: bool,
    c: &Colors,
    action: Act,
) -> Stateful<Div> {
    // Press: the glyph shrinks by 1 DIP (GPUI has no transforms; an SVG resizes cleanly).
    let pr = if enabled { anim::value(&format!("{id}:p"), f32::from(anim::is_pressed(id)), 0.0, Category::Press) } else { 0.0 };
    let size = 16.0 - pr;
    // Disabled <-> enabled colour fade, then hover brightening (enabled only).
    let en = anim::value(&format!("{id}:e"), f32::from(enabled), f32::from(enabled), Category::Hover);
    // Disabled icons recede clearly (forward with no history reads as unavailable).
    let base_fg = c.text3.opacity(0.5).blend(c.text2.opacity(en));
    let hv = if enabled { anim::value(&format!("{id}:h"), f32::from(anim::is_hovered(id)), 0.0, Category::Hover) } else { 0.0 };
    let fg = base_fg.blend(c.text.opacity(hv));
    let faded = |g: &'static str, o: f32| {
        let d = div().absolute().inset_0().flex().items_center().justify_center().opacity(o);
        d.child(crate::assets::icon(g, size, fg))
    };
    let mut base = div()
        .id(id)
        .relative()
        .w(px(c.hit))
        .h(px(c.hit))
        .flex_none()
        .rounded(px(BTN_RADIUS))
        .tooltip(crate::tooltip::tooltip(tip_for(id)));
    base = if glyph == alt || mix <= 0.0 {
        base.child(faded(glyph, 1.0))
    } else if mix >= 1.0 {
        base.child(faded(alt, 1.0))
    } else {
        base.child(faded(glyph, 1.0 - mix)).child(faded(alt, mix))
    };
    if !enabled {
        return base.text_color(base_fg);
    }
    let mut bg = c.st.hover.opacity(hv);
    if pr > 0.0 {
        bg = bg.blend(c.st.pressed.opacity(pr));
    }
    focusable(base, c, action)
        .bg(bg)
        .text_color(fg)
        .on_hover(move |h: &bool, window, _| {
            anim::set_hover(id, *h);
            window.refresh();
        })
        .on_mouse_down(MouseButton::Left, move |_, window, _| {
            anim::set_press(id, true);
            window.refresh();
        })
        // Capture phase: the click handler (bubble phase) stops propagation, so a bubble
        // listener would never see the release and the pressed fill would stick.
        .capture_any_mouse_up(move |_, window, _| {
            anim::set_press(id, false);
            window.refresh();
        })
        .on_mouse_up_out(MouseButton::Left, move |_, window, _| {
            anim::set_press(id, false);
            window.refresh();
        })
}

/// Frame of a floating panel (popover): classic panel fill, border, `radius` and medium shadow;
/// Renaissance `surface` fill, 1 px divider, radius 8 and one subtle shadow.
pub(super) fn float_frame<T: Styled>(d: T, c: &Colors, radius: f32) -> T {
    if super::shell::enabled() {
        return crate::nero_pop::surface(d, &c.rt);
    }
    d.bg(c.panel).border_1().border_color(c.border).rounded(px(radius)).shadow_md()
}

/// One menu row: 30 DIP, small radius, label left and hint or check right (Renaissance: 28 DIP,
/// radius 6).
fn popup_row(c: &Colors) -> Div {
    if super::shell::enabled() {
        return crate::nero_pop::row(&c.rt).justify_between().gap(px(16.));
    }
    div().h(px(MENU_ROW)).px(px(10.)).flex().items_center().justify_between().gap(px(16.)).rounded(px(veil_design::radius::CONTROL))
}

/// Colours of one menu: classic from the theme, Renaissance from its tokens.
struct MenuColors {
    sep: Hsla,
    sel_bg: Hsla,
    on: Hsla,
    selected: Hsla,
    off: Hsla,
}

fn menu_colors(c: &Colors) -> MenuColors {
    if super::shell::enabled() {
        let t = c.rt;
        MenuColors { sep: t.line, sel_bg: crate::nero_pop::row_fill(&t), on: crate::nero_pop::row_text(&t, true), selected: t.text, off: crate::nero_pop::row_text(&t, false) }
    } else {
        MenuColors { sep: c.hairline, sel_bg: c.st.selected, on: c.text2, selected: c.text, off: c.text3 }
    }
}

fn caption_button(id: &'static str, glyph: &'static str, area: WindowControlArea, h: f32, c: &Colors) -> Stateful<Div> {
    let close = area == WindowControlArea::Close;
    // Hover fades in (and out) like every chrome control; Close turns red.
    let hv = anim::value(&format!("{id}:h"), f32::from(anim::is_hovered(id)), 0.0, Category::Hover);
    let fill = if close { gpui::rgb(0xC42B1C).into() } else { c.st.hover };
    let fg = c.text2.blend(if close { gpui::white().opacity(hv) } else { c.text.opacity(hv) });
    div()
        .id(id)
        .w(px(CAPTION_W))
        .h(px(h))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .when(hv > 0.001, |d| d.bg(fill.opacity(hv)))
        .on_hover(move |h: &bool, window, _| {
            anim::set_hover(id, *h);
            window.refresh();
        })
        // `occlude` stops the focus-tracking root from treating the click as handled
        // (GPUI then skips the native close/min/max handling â€” the buttons did nothing).
        .occlude()
        .window_control_area(area)
        .child(crate::assets::icon(glyph, CAPTION_ICON, fg))
}

fn private_badge(c: &Colors) -> Div {
    div()
        .flex_none()
        .flex()
        .items_center()
        .gap(px(6.))
        .px(px(8.))
        .text_size(px(c.size - 1.0))
        .text_color(c.text2)
        .child(crate::assets::icon("private", 14.0, c.text2))
        .child("Private")
}

/// A closing tab shrinking away (not interactive).
fn ghost_tab(title: SharedString, w: f32, full: f32, c: &Colors) -> Div {
    div()
        .w(px(w.max(0.0)))
        .h(px(TAB_H))
        .flex_none()
        .overflow_hidden()
        .opacity((w / full.max(1.0)).clamp(0.0, 1.0))
        .flex()
        .items_center()
        .pl(px(12.))
        .rounded_t(px(TAB_RADIUS))
        .text_size(px(c.size - 1.))
        .text_color(c.text2)
        .whitespace_nowrap()
        .child(title)
}

/// The page card with the 8 DIP inset. The gutters are separate painted strips: the viewport
/// itself must stay unpainted (the engine's child window shows through it). A 1 DIP ring is
/// drawn just outside the card (on the gutters, never over the page).
fn framed(viewport: Div, status: Option<Div>, top_gutter: bool, c: &Colors) -> Div {
    if c.compact {
        // Compact: the page fills the space edge to edge (no gutters, ring or corners).
        return div().flex_1().min_w_0().min_h_0().flex().flex_col().children(status).child(viewport);
    }
    let gutter = |w: Option<f32>, h: Option<f32>| {
        let mut d = frame_fill(div().flex_none(), c.frame, c);
        if let Some(w) = w {
            d = d.w(px(w)).h_full();
        }
        if let Some(h) = h {
            d = d.h(px(h)).w_full();
        }
        d
    };
    let ring = div()
        .absolute()
        .top(px(-1.))
        .left(px(-1.))
        .right(px(-1.))
        .bottom(px(-1.))
        .rounded(px(c.page_radius + 1.0))
        .border_1()
        .border_color(c.card_ring);
    let card = div().flex_1().min_h_0().min_w_0().flex().relative().child(viewport).child(ring);
    let middle = div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .children(top_gutter.then(|| gutter(None, Some(INSET))))
        .children(status)
        .child(card)
        .child(gutter(None, Some(INSET)));
    div()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .flex()
        .child(gutter(Some(INSET), None))
        .child(middle)
        .child(gutter(Some(INSET), None))
}

fn native_page(c: &Colors) -> Div {
    div().absolute().inset_0().flex().flex_col().items_center().justify_center().bg(c.panel)
}

/// Cache key of the frame-tint image.
#[derive(Clone, PartialEq)]
pub(super) struct TintKey {
    tint: veil_core::settings::FrameTint,
    base: Hsla,
    text: Hsla,
    size: (u32, u32),
}

/// Paints a frame piece: the solid colour, or (frame tint) the window-wide gradient image
/// clipped to this element, then the paper texture if set. Call before adding children so they
/// paint above it.
pub(in crate::browser_window) fn frame_fill<E: Styled + ParentElement>(el: E, solid: Hsla, c: &Colors) -> E {
    let el = match &c.tint {
        // Nero: the light from above and the grain on the black (shell only).
        None if c.rt.nero && c.rt.glow_on && super::shell::enabled() => super::shell::light::fill(el.bg(solid)),
        None => el.bg(solid),
        Some((img, _)) => {
            let img = img.clone();
            el.child(
                canvas(
                    |_, _, _| {},
                    move |bounds, _, window, _| {
                        let full = Bounds::new(gpui::point(px(0.), px(0.)), window.viewport_size());
                        window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
                            let _ = window.paint_image(full, gpui::Corners::default(), img.clone(), 0, false);
                        });
                    },
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            )
        }
    };
    match &c.texture {
        None => el,
        Some((tile, opacity)) => {
            let tile = tile.clone();
            el.child(
                div().absolute().top_0().left_0().size_full().opacity(*opacity).child(
                    canvas(
                        |_, _, _| {},
                        move |bounds, _, window, _| {
                            // Static texture: tiles aligned to the window origin so neighbouring
                            // frame pieces continue the same pattern.
                            let t = crate::assets::PAPER_TILE;
                            let (l, tp) = (f32::from(bounds.left()), f32::from(bounds.top()));
                            let (r, b) = (f32::from(bounds.right()), f32::from(bounds.bottom()));
                            window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
                                let mut y = (tp / t).floor() * t;
                                while y < b {
                                    let mut x = (l / t).floor() * t;
                                    while x < r {
                                        let tb = Bounds::new(gpui::point(px(x), px(y)), gpui::size(px(t), px(t)));
                                        let _ = window.paint_image(tb, gpui::Corners::default(), tile.clone(), 0, false);
                                        x += t;
                                    }
                                    y += t;
                                }
                            });
                        },
                    )
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full(),
                ),
            )
        }
    }
}

/// One outer corner of the live page: the part of the corner square outside a radius-6 arc,
/// painted in the window colour above the engine's (rectangular) child window.
pub(in crate::browser_window) fn corner_mask(corner: u8, color: Hsla, r: f32, tint: Option<Rc<crate::tint::TintSpec>>) -> impl IntoElement {
    let (fx, fy) = (corner & 1 == 1, corner & 2 == 2);
    #[allow(non_snake_case)]
    let R = r;
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            // On a tint the mask takes the frame colour where it sits (the corner is small
            // enough for one colour to be indistinguishable from the gradient around it).
            let color = tint.as_ref().map_or(color, |t| {
                let vs = window.viewport_size();
                let o = bounds.center();
                t.at(f32::from(o.x), f32::from(o.y), f32::from(vs.width), f32::from(vs.height))
            });
            let pt = |x: f32, y: f32| {
                gpui::point(
                    bounds.origin.x + px(if fx { R - x } else { x }),
                    bounds.origin.y + px(if fy { R - y } else { y }),
                )
            };
            let mut b = gpui::PathBuilder::fill();
            b.move_to(pt(0.0, 0.0));
            b.line_to(pt(R, 0.0));
            // Top -> left around the corner point; mirroring one axis flips the direction.
            b.arc_to(gpui::point(px(R), px(R)), px(0.0), false, fx ^ fy, pt(0.0, R));
            b.close();
            if let Ok(path) = b.build() {
                window.paint_path(path, color);
            }
        },
    )
    .absolute()
    .size(px(R))
    .when(corner & 2 == 0, |d| d.top_0())
    .when(corner & 2 == 2, |d| d.bottom_0())
    .when(corner & 1 == 0, |d| d.left_0())
    .when(corner & 1 == 1, |d| d.right_0())
}

/// Letter favicon: a 16 DIP tile, #3A3A3A with a light letter; inverted (white tile, black
/// letter) on the active tab.
fn fav_tile(letter: String, active: bool, c: &Colors) -> Div {
    div()
        .size(px(16.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(veil_design::radius::CONTROL))
        .bg(if active { c.text } else { c.st.border_strong })
        .text_size(px(11.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(if active { c.toolbar.opacity(1.0) } else { c.text.opacity(0.78) })
        .child(letter)
}

/// Outer fillet of the active tab: the `r` x `r` square beside the tab's bottom corner,
/// filled outside a quarter circle, so the tab flows into the toolbar below.
fn fillet(right: bool, r: f32, color: Hsla) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let pt = |x: f32, y: f32| gpui::point(bounds.origin.x + px(x), bounds.origin.y + px(y));
            let mut b = gpui::PathBuilder::fill();
            if right {
                // Filled towards the bottom-left; arc centred on the top-right corner.
                b.move_to(pt(0.0, 0.0));
                b.line_to(pt(0.0, r));
                b.line_to(pt(r, r));
                b.arc_to(gpui::point(px(r), px(r)), px(0.0), false, true, pt(0.0, 0.0));
            } else {
                // Filled towards the bottom-right; arc centred on the top-left corner.
                b.move_to(pt(r, 0.0));
                b.line_to(pt(r, r));
                b.line_to(pt(0.0, r));
                b.arc_to(gpui::point(px(r), px(r)), px(0.0), false, false, pt(r, 0.0));
            }
            b.close();
            if let Ok(path) = b.build() {
                window.paint_path(path, color);
            }
        },
    )
    .absolute()
    .bottom_0()
    .size(px(r))
    .when(right, |d| d.right_0())
    .when(!right, |d| d.left_0())
}

fn host_initial(tab: &Tab) -> String {
    let rest = tab.url.split_once("://").map_or(tab.url.as_str(), |(_, r)| r);
    let host = rest.split(['/', '?', '#']).next().unwrap_or("").trim_start_matches("www.");
    let from_host = host.chars().find(|c| c.is_alphanumeric());
    let from_title = tab.title.chars().find(|c| c.is_alphanumeric());
    from_host
        .or(from_title)
        .map(|c| c.to_uppercase().collect())
        .unwrap_or_else(|| "\u{00B7}".to_owned())
}

#[derive(Clone, Copy)]
enum TabKind {
    /// Horizontal strip tab with a fixed width.
    Strip(f32),
    Pinned,
    /// Pinned favicon cell: Essentials grid (given width) or collapsed rail (36).
    Cell(f32),
    /// Sidebar list row (full width, 32 high); the row width, for the title ellipsis.
    Row(f32),
}

impl BrowserWindow {
    /// A sidebar / rail tab, positioned in the drag preview while a tab is being dragged.
    fn tab_button(&self, tab: &Tab, kind: TabKind, active: bool, c: &Colors, cx: &mut Context<Self>) -> Stateful<Div> {
        let el = self.tab_button_raw(tab, kind, active, c, cx);
        self.drag_decorate(el, DragItem::Tab(tab.id))
    }

    fn tab_button_raw(&self, tab: &Tab, kind: TabKind, active: bool, c: &Colors, cx: &mut Context<Self>) -> Stateful<Div> {
        let tab_id = tab.id;
        let (text, text2, text3, hover) = (c.text, c.text2, c.text3, c.row_hover);
        let c_pressed = c.st.pressed;
        let (strong, raised) = (c.st.border_strong, c.surface);
        // Zen-style rows: the active row is a raised fill on the frame, hover a faint one.
        let selected = c.row_selected;
        let cell_bg = c.text.opacity(0.05);
        let strip = matches!(kind, TabKind::Strip(_) | TabKind::Pinned);
        let title = tab_title(tab);
        let mut el = div()
            .id(("tab", tab_id.0 as usize))
            .flex()
            .items_center()
            .h(px(match kind {
                TabKind::Row(_) => ROW_H,
                TabKind::Cell(w) if w > 36.0 => CELL_H,
                TabKind::Cell(_) => 36.0,
                _ => TAB_H,
            }))
            .text_size(px(c.size))
            .text_color(if active { text } else { text2 })
            .when(active, |d| d.font_weight(FontWeight::MEDIUM))
            // Active strip tab: raised fill in the toolbar colour plus a strong edge on top and
            // sides, so it fuses with the toolbar below. Vertical rows use the selected token.
            .when(strip, |d| d.rounded_t(px(veil_design::radius::PANEL)))
            .when(!strip, |d| d.rounded(px(ROW_RADIUS)))
            .when(active && strip, |d| d.bg(raised).border_color(strong))
            // The active list row leaves its fill to the gliding indicator when it is on.
            .when(active && !strip && !(self.glide_row && matches!(kind, TabKind::Row(_))), |d| {
                d.bg(selected).when(!c.dark, |d| d.shadow(c.shadow_raised.clone()))
            })
            // Essentials cells sit on a quiet fill even when inactive.
            .when(!active && matches!(kind, TabKind::Cell(w) if w > 36.0), |d| d.bg(cell_bg));
        match kind {
            TabKind::Strip(w) => el = el.group("tab").relative().w(px(w)).flex_none().gap(px(6.)).pl(px(10.)).pr(px(4.)),
            // Icon at row + 10, title at row + 34, close slot (24) last and always reserved.
            TabKind::Row(_) => el = el.group("tab-row").w_full().gap(px(10.)).pl(px(10.)).pr(px(6.)),
            TabKind::Pinned => el = el.w(px(TAB_PIN_W)).flex_none().justify_center().font_weight(FontWeight::MEDIUM),
            TabKind::Cell(w) => el = el.w(px(w)).flex_none().justify_center().font_weight(FontWeight::MEDIUM),
        }
        // Hover fill and text brighten with the hover timing (fade in and out, never a pop).
        if !active {
            let key: SharedString = format!("tabh:{}", tab_id.0).into();
            let hv = anim::value(&key, f32::from(anim::is_hovered(&key)), 0.0, Category::Hover);
            let k2 = key.clone();
            el = el
                .when(hv > 0.001, |d| d.bg(hover.opacity(hv)).text_color(text2.blend(text.opacity(hv))))
                .on_hover(move |h: &bool, window, _| {
                    anim::set_hover(&k2, *h);
                    window.refresh();
                });
        }
        let activate = act(cx, move |this, window, cx| this.activate_tab_id(tab_id, window, cx));
        el = focusable(el, c, activate);
        if active && strip {
            // After `focusable` (which sets a transparent 1 DIP border): keep the edge, drop the
            // bottom edge so the tab runs straight into the toolbar.
            el = el.border_color(strong).border_b_0();
        }
        el = self.tab_events(el, tab_id, title.clone(), cx);
        match kind {
            TabKind::Pinned | TabKind::Cell(_) => el.child(self.tab_icon(tab, active, c)),
            _ => {
                let close = act(cx, move |this, window, cx| this.close_tab(tab_id, window, cx));
                let row = matches!(kind, TabKind::Row(_));
                let close_group = SharedString::from(format!("row-close-{}", tab_id.0));
                let close_btn = focusable(
                    div()
                        .id(("tab-close", tab_id.0 as usize))
                        .group(close_group.clone())
                        .w(px(24.))
                        .h(px(24.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(veil_design::radius::CONTROL))
                        .hover(move |s| s.bg(c_pressed))
                        // The slot stays reserved; the icon shows on hover or for the active tab.
                        .when(!active, |d| {
                            d.invisible().group_hover(if row { "tab-row" } else { "tab" }, |s| s.visible())
                        })
                        .child(crate::assets::icon("close", 13.0, text3).group_hover(close_group, move |s| s.text_color(text))),
                    c,
                    close,
                );
                // Narrow inactive tabs keep the title readable: the close button floats over the
                // right edge on hover instead of reserving a slot.
                let narrow = !active && matches!(kind, TabKind::Strip(w) if w < 112.0);
                // A narrow active tab drops its icon so the title keeps a few characters.
                let compact = active && matches!(kind, TabKind::Strip(w) if w < 100.0);
                // GPUI caches the unconstrained text size, so its ellipsis never applies here:
                // truncate to the real title width (tab geometry is known) with its line wrapper.
                let shown = match kind {
                    TabKind::Strip(w) => {
                        let icon = if compact { 0.0 } else { 16.0 + 6.0 };
                        let close = if narrow { 0.0 } else { 24.0 + 6.0 };
                        let weight = if active { FontWeight::MEDIUM } else { FontWeight::NORMAL };
                        fit_text(cx, &title, weight, c.size, w - 10.0 - 4.0 - 2.0 - icon - close)
                    }
                    // Row: icon 16 + gaps 10 + close 24, padding 10 + 4.
                    TabKind::Row(w) => {
                        let weight = if active { FontWeight::MEDIUM } else { FontWeight::NORMAL };
                        fit_text(cx, &title, weight, c.size, w - 10.0 - 4.0 - 16.0 - 10.0 - 10.0 - 24.0 - 2.0)
                    }
                    _ => title.clone(),
                };
                let close_btn = close_btn.when(narrow, |d| d.absolute().right(px(2.)).top(px(4.)).bg(hover));
                el.children((!compact).then(|| self.tab_icon(tab, active, c)))
                    .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().child(shown))
                    .child(close_btn)
            }
        }
    }

    /// Pointer, keyboard, menu and drag handling shared by every tab element.
    fn tab_events(&self, el: Stateful<Div>, tab_id: TabId, _title: SharedString, cx: &mut Context<Self>) -> Stateful<Div> {
        el.on_mouse_up(
            MouseButton::Middle,
            cx.listener(move |this, _, window, cx| {
                if app::settings(cx).tabs.middle_click_closes {
                    this.close_tab(tab_id, window, cx);
                }
            }),
        )
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, ev: &gpui::MouseDownEvent, window, cx| {
                cx.stop_propagation();
                this.open_tab_menu(tab_id, ev.position, window, cx);
            }),
        )
        .on_key_down(cx.listener(move |this, ev: &KeyDownEvent, window, cx| {
            let k = &ev.keystroke;
            if k.key == "menu" || (k.key == "f10" && k.modifiers.shift) {
                cx.stop_propagation();
                let pos = window.mouse_position();
                this.open_tab_menu(tab_id, pos, window, cx);
            }
        }))
        // Press only records the start of a possible drag (organise.rs); it never consumes the
        // event, so clicks, the close button and middle click are unaffected.
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| this.item_press(DragItem::Tab(tab_id), ev.position, cx)),
        )
    }

    /// Horizontal strip tab: content only. Its fills (active slab with outer fillets, hover)
    /// are painted by the strip underneath, so the active tab always sits above a hovered
    /// neighbour and its fillets are never cut.
    fn strip_tab(&self, tab: &Tab, kind: TabKind, active: bool, c: &Colors, cx: &mut Context<Self>) -> Stateful<Div> {
        let tab_id = tab.id;
        let hovered = self.hover_tab == Some(tab_id);
        let unread = !active && self.tab_ui.get(&tab_id).is_some_and(|u| u.unread);
        let title = tab_title(tab);
        let size = c.size - 1.;
        let weight = if active { FontWeight::MEDIUM } else { FontWeight::NORMAL };
        let mut el = div()
            .id(("tab", tab_id.0 as usize))
            .relative()
            .h(px(TAB_H))
            .flex_none()
            .flex()
            .items_center()
            .rounded_t(px(TAB_RADIUS))
            .text_size(px(size))
            .font_weight(weight)
            .text_color(if active { c.text } else { c.text2 });
        el = match kind {
            TabKind::Strip(w) => el.w(px(w)).gap(px(8.)).pl(px(12.)).pr(px(7.)),
            _ => el.w(px(TAB_PIN_W)).justify_center(),
        };
        el = focusable(el, c, act(cx, move |this, window, cx| this.activate_tab_id(tab_id, window, cx)));
        el = el.on_hover(cx.listener(move |this, h: &bool, _, cx| {
            let next = match (*h, this.hover_tab) {
                (true, _) => Some(tab_id),
                (false, Some(cur)) if cur == tab_id => None,
                (false, cur) => cur,
            };
            if next != this.hover_tab {
                this.hover_tab = next;
                cx.notify();
            }
        }));
        el = self.tab_events(el, tab_id, title.clone(), cx);

        let icon = |c: &Colors| -> AnyElement { self.tab_icon(tab, active, c) };
        let TabKind::Strip(w) = kind else {
            return el.child(icon(c));
        };
        // Narrow inactive tabs keep the title readable: the close button floats over the
        // right edge on hover instead of reserving a slot; a narrow active tab drops its icon.
        let narrow = !active && w < 112.0;
        let compact = active && w < 100.0;
        let slot = 20.0;
        let show_close = active || hovered;
        let close_bg = if active { c.st.hover } else { c.st.pressed };
        let (text, text2) = (c.text, c.text2);
        let close_group = SharedString::from(format!("tab-close-{}", tab_id.0));
        let close = focusable(
            div()
                .id(("tab-close", tab_id.0 as usize))
                .group(close_group.clone())
                .size(px(slot))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(veil_design::radius::CONTROL))
                .text_color(text2)
                .hover(move |s| s.bg(close_bg).text_color(text))
                .child(crate::assets::icon("close", 13.0, text2).group_hover(close_group, move |s| s.text_color(text))),
            c,
            act(cx, move |this, window, cx| this.close_tab(tab_id, window, cx)),
        );
        let dot = || div().size(px(6.)).rounded_full().bg(text);
        let trailing: Option<AnyElement> = if show_close {
            Some(close.when(narrow, |d| d.absolute().right(px(6.)).top(px((TAB_H - slot) / 2.0)).bg(c.st.hover)).into_any_element())
        } else if unread {
            let holder = div().size(px(slot)).flex_none().flex().items_center().justify_center().child(dot());
            Some(holder.when(narrow, |d| d.absolute().right(px(6.)).top(px((TAB_H - slot) / 2.0))).into_any_element())
        } else if narrow {
            None
        } else {
            Some(div().size(px(slot)).flex_none().into_any_element())
        };
        // GPUI caches the unconstrained text size, so its ellipsis never applies here:
        // truncate to the real title width (tab geometry is known) with its line wrapper.
        let icon_w = if compact { 0.0 } else { 16.0 + 8.0 };
        let slot_w = if narrow { 0.0 } else { slot + 8.0 };
        let shown = fit_text(cx, &title, weight, size, w - 12.0 - 7.0 - 2.0 - icon_w - slot_w);
        el.children((!compact).then(|| icon(c)))
            .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().child(shown))
            .children(trailing)
    }

    /// The menu button; reports its bounds so the menu opens right below it.
    fn main_menu_button(&self, c: &Colors, cx: &mut Context<Self>) -> Stateful<Div> {
        let anchor = self.menu_anchor.clone();
        icon_button("main-menu", "more", true, c, act(cx, |this, window, cx| this.open_main_menu(window, cx)))
            .child(canvas(move |bounds, _, _| anchor.set(Some(bounds)), |_, _, _, _| {}).absolute().top_0().left_0().size_full())
    }

    fn new_tab_button(&self, c: &Colors, cx: &mut Context<Self>) -> Stateful<Div> {
        icon_button("new-tab", "plus", true, c, act(cx, |this, window, cx| this.run(Cmd::NewTab, window, cx)))
            .w(px(NEW_TAB))
            .h(px(NEW_TAB))
            .on_mouse_up(MouseButton::Middle, cx.listener(|this, _, window, cx| this.run(Cmd::NewTab, window, cx)))
    }

    fn nav_buttons(&self, c: &Colors, cx: &mut Context<Self>) -> Vec<Stateful<Div>> {
        let (can_back, can_forward, loading) = self
            .model
            .active()
            .map(|t| (t.can_go_back, t.can_go_forward, t.loading))
            .unwrap_or_default();
        let has_view = self.active_view().is_some();
        let nav = |id: &'static str, glyph: &'static str, back: bool, enabled: bool, cx: &mut Context<Self>| {
            let action = act(cx, move |this, window, cx| {
                if std::mem::take(&mut this.nav_long_fired) {
                    return;
                }
                this.run(if back { Cmd::Back } else { Cmd::Forward }, window, cx);
            });
            let anchor = self.nav_anchor.clone();
            let idx = usize::from(!back);
            icon_button(id, glyph, enabled, c, action)
                .child(
                    canvas(
                        move |bounds, _, _| {
                            let mut a = anchor.get();
                            a[idx] = Some(bounds);
                            anchor.set(a);
                        },
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .size_full(),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                        // No stop_propagation: the press must also dismiss the tooltip.
                        this.request_history_menu(back, ev.position, cx);
                    }),
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                        let seq = next_anim_id();
                        this.nav_press = Some((back, seq));
                        this.nav_long_fired = false;
                        let pos = ev.position;
                        cx.spawn(async move |this, cx| {
                            cx.background_executor().timer(std::time::Duration::from_millis(350)).await;
                            let _ = this.update(cx, |this, cx| {
                                if this.nav_press == Some((back, seq)) {
                                    this.nav_press = None;
                                    this.nav_long_fired = true;
                                    this.request_history_menu(back, pos, cx);
                                }
                            });
                        })
                        .detach();
                    }),
                )
                .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, _| this.nav_press = None))
                .on_mouse_up_out(
                    MouseButton::Left,
                    cx.listener(|this, _, _, _| {
                        this.nav_press = None;
                        this.nav_long_fired = false;
                    }),
                )
                .on_key_down(cx.listener(move |this, ev: &KeyDownEvent, window, cx| {
                    let k = &ev.keystroke;
                    if k.key == "menu" || (k.key == "f10" && k.modifiers.shift) {
                        cx.stop_propagation();
                        let m = window.mouse_position();
                        this.request_history_menu(back, m, cx);
                    }
                }))
        };
        let mut buttons = vec![
            nav("back", "back", true, can_back, cx),
            nav("forward", "forward", false, can_forward, cx),
            icon_button_fade(
                "reload",
                "reload",
                "close",
                anim::value("reload:icon", f32::from(loading), f32::from(loading), Category::Button),
                has_view,
                c,
                act(cx, move |this, window, cx| this.run(if loading { Cmd::Stop } else { Cmd::Reload }, window, cx)),
            ),
        ];
        // Optional Home button right after Reload (general.show_home_button).
        if app::settings(cx).general.show_home_button {
            buttons.push(icon_button("home", "home", true, c, act(cx, |this, window, cx| this.run(Cmd::Home, window, cx))));
        }
        buttons
    }

    /// Blocked-permission label, zoom indicator and find bar (toolbar extras).
    pub(in crate::browser_window) fn extras(&self, c: &Colors, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut out: Vec<AnyElement> = Vec::new();
        let ui = self.model.active_id().and_then(|id| self.tab_ui.get(&id));
        let has_view = self.active_view().is_some();
        if let Some(u) = ui.filter(|u| !u.blocked.is_empty()) {
            let names: Vec<&str> = u.blocked.iter().map(|p| permission_name(*p)).collect();
            out.push(
                div()
                    .flex_none()
                    .max_w(px(220.))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_size(px(c.size - 1.))
                    .text_color(c.text2)
                    .child(format!("Blocked: {}", names.join(", ")))
                    .into_any_element(),
            );
        }
        let zoom = ui.map_or(0.0, |u| u.zoom);
        if zoom.abs() > 0.01 {
            let (elevated, text) = (c.elevated, c.text);
            let el = div()
                .id("zoom")
                .h(px(c.ctl - 4.0))
                .px(px(8.))
                .flex_none()
                .flex()
                .items_center()
                .rounded(px(c.radius_sm))
                .text_size(px(c.size - 1.))
                .text_color(c.text2)
                .hover(move |s| s.bg(elevated).text_color(text))
                .child(format!("{}%", zoom_percent(zoom)));
            out.push(
                focusable(el, c, act(cx, |this, window, cx| this.run(Cmd::ZoomReset, window, cx))).into_any_element(),
            );
        }
        if ui.is_some_and(|u| u.find_open) && has_view {
            let label = ui
                .filter(|u| !u.find_text.is_empty())
                .map(|u| format!("{}/{}", u.find_ordinal, u.find_count))
                .unwrap_or_default();
            out.push(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .flex_none()
                    .child(div().w(px(c.size * 15.)).child(self.find_input.clone()))
                    .child(div().min_w(px(c.size * 2.8)).text_size(px(c.size - 1.)).text_color(c.text2).child(label))
                    .child(icon_button("find-prev", "up", true, c, act(cx, |this, _, _| this.find_step(false))))
                    .child(icon_button("find-next", "down", true, c, act(cx, |this, _, _| this.find_step(true))))
                    .child(icon_button("find-close", "close", true, c, act(cx, |this, window, cx| this.close_find(window, cx))))
                    .into_any_element(),
            );
        }
        out
    }

    /// Downloads button (always present; the dot marks unseen or running downloads).
    fn downloads_button(&self, c: &Colors, cx: &mut Context<Self>) -> AnyElement {
        let unseen = crate::downloads::has_unseen(cx);
        let active = crate::downloads::active_count(cx) > 0;
        let btn = icon_button(
            "downloads",
            "download",
            true,
            c,
            act(cx, |this, window, cx| this.toggle_downloads(window, cx)),
        );
        let accent = c.accent;
        let anchor = self.downloads_anchor.clone();
        btn.relative()
            .child(canvas(move |bounds, _, _| anchor.set(Some(bounds)), |_, _, _, _| {}).absolute().top_0().left_0().size_full())
            .children((unseen || active).then(|| div().absolute().top(px(5.)).right(px(5.)).size(px(6.)).rounded_full().bg(accent)))
            .into_any_element()
    }

    /// Right group: [bookmark][downloads][menu]. Site information opens from the lock in the
    /// address bar; extensions and profile buttons are hidden because neither is implemented.
    fn right_group(&self, c: &Colors, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut v: Vec<AnyElement> = Vec::new();
        if self.reader_shown() || self.reader_available() {
            v.push(icon_button("reader", "reader", true, c, act(cx, |this, window, cx| this.reader_toggle(window, cx))).into_any_element());
        }
        if let Some((_, marked)) = self.bookmark.as_ref().filter(|_| !self.is_private()) {
            let mix = anim::value("bookmark:fill", f32::from(*marked), f32::from(*marked), Category::Button);
            v.push(
                icon_button_fade("bookmark", "bookmark", "bookmark-fill", mix, true, c, act(cx, |this, _, cx| this.bookmark_page(cx)))
                    .into_any_element(),
            );
        }
        v.push(self.downloads_button(c, cx));
        v.push(self.main_menu_button(c, cx).into_any_element());
        v
    }

    /// Distance from the window's right edge to the menu button's right edge.
    pub(super) fn right_inset(&self, cx: &App) -> f32 {
        match app::settings(cx).layout.classic() {
            Layout::Horizontal => 10.0,
            // Native caption buttons (3 x 46) plus a 4 gap.
            _ => 142.0,
        }
    }

    /// Horizontal layout: tab strip titlebar.
    /// Strip geometry: `(tab_w, gap)` for unpinned tabs.
    fn strip_metrics(&self, window: &Window, c: &Colors) -> (f32, f32) {
        let vis = self.visible_tabs();
        let n_unpinned = vis.iter().filter(|(_, g)| *g == sidebar::Group::Today).count();
        let pinned = vis.len() - n_unpinned;
        let gap = 0.0;
        let _ = c;
        // Strip lead and tail + new-tab button + minimum drag area + caption buttons.
        let private = if self.is_private() { 80.0 } else { 0.0 };
        let reserved = TAB_LEAD * 2.0 + NEW_TAB + 8.0 + 48.0 + CAPTION_W * 3.0 + private;
        let avail = (f32::from(window.viewport_size().width) - reserved - pinned as f32 * (TAB_PIN_W + gap)).max(0.0);
        let mut tab_w =
            if n_unpinned == 0 { TAB_MAX_W } else { (avail / n_unpinned as f32 - gap).clamp(TAB_MIN_W, TAB_MAX_W) };
        if let Some(w) = self.strip_freeze {
            tab_w = w.min(tab_w);
        }
        (tab_w, gap)
    }

    fn titlebar_horizontal(&mut self, window: &mut Window, c: &Colors, cx: &mut Context<Self>) -> Stateful<Div> {
        self.drag.mode_now = Some(organise::Mode::Strip);
        let (mut tab_w, gap) = self.strip_metrics(window, c);
        let vis = self.visible_tabs();
        let pinned = vis.iter().filter(|(_, g)| *g != sidebar::Group::Today).count();
        let n = vis.len();
        let now = std::time::Instant::now();
        // Tab count changes open a short window in which widths animate; otherwise (window
        // resize) widths follow the layout immediately.
        if n != self.strip_n {
            if n > self.strip_n {
                self.strip_freeze = None;
                (tab_w, _) = self.strip_metrics(window, c);
            }
            self.strip_n = n;
            self.strip_anim_until = Some(now + std::time::Duration::from_millis(700));
        }
        let animate = self.strip_anim_until.is_some_and(|t| now < t);
        self.last_tab_w = tab_w;
        let pin_w = TAB_PIN_W;
        let ids: Vec<TabId> = vis.iter().map(|(id, _)| *id).collect();
        let mut widths: Vec<f32> = Vec::with_capacity(n);
        for (i, id) in ids.iter().enumerate() {
            if i < pinned {
                widths.push(pin_w);
                continue;
            }
            let key = format!("tabw:{}", id.0);
            if !animate {
                anim::forget(&key);
            }
            let initial = if self.anim_ready && animate { 0.0 } else { tab_w };
            widths.push(anim::value(&key, tab_w, initial, veil_motion::Category::Tab));
        }
        // Ghosts of closed tabs contract to nothing.
        let mut ghosts: Vec<(usize, TabId, SharedString, f32)> = Vec::new();
        let mut keep = Vec::new();
        for (id, title, idx) in std::mem::take(&mut self.closing_tabs) {
            let key = format!("tabw:{}", id.0);
            let w = anim::value(&key, 0.0, 0.0, veil_motion::Category::Tab);
            if w > 0.5 {
                ghosts.push((idx, id, title.clone(), w));
                keep.push((id, title, idx));
            } else {
                anim::forget(&key);
            }
        }
        self.closing_tabs = keep;
        self.anim_ready = true;

        let active = self.model.active_id();
        // Looking at a tab marks it read.
        if let Some(ui) = active.and_then(|id| self.tab_ui.get_mut(&id)) {
            ui.unread = false;
        }
        let tabs: Vec<Tab> = ids.iter().filter_map(|id| self.model.tab(*id).cloned()).collect();
        // A tab that went away (closed, moved to another window) is no longer hovered.
        if self.hover_tab.is_some_and(|h| !ids.contains(&h)) {
            self.hover_tab = None;
        }
        // Test hook: pin the hover on one strip tab (posted pointer moves lose hover at once,
        // because the real cursor is elsewhere).
        #[cfg(feature = "ui-test-hooks")]
        if let Some(ix) = std::env::var("VEIL_TEST_HOVER_TAB").ok().and_then(|v| v.parse::<usize>().ok()) {
            self.hover_tab = ids.get(ix).copied();
        }
        let mut strip: Vec<AnyElement> = Vec::new();
        let mut lefts: Vec<f32> = Vec::with_capacity(n);
        let mut x = TAB_LEAD;
        let mut active_child = None;
        for (i, t) in tabs.iter().enumerate() {
            for g in ghosts.iter().filter(|g| g.0 == i) {
                strip.push(ghost_tab(g.2.clone(), g.3, tab_w, c).into_any_element());
                x += g.3 + gap;
            }
            if Some(t.id) == active {
                active_child = Some(strip.len());
            }
            lefts.push(x);
            let kind = if i < pinned { TabKind::Pinned } else { TabKind::Strip(widths[i].max(0.0)) };
            let fade = if i < pinned { 1.0 } else { (widths[i] / tab_w.max(1.0)).clamp(0.0, 1.0) };
            let tab = self.strip_tab(t, kind, Some(t.id) == active, c, cx).opacity(fade);
            strip.push(self.drag_decorate(tab, DragItem::Tab(t.id)).into_any_element());
            x += widths[i] + gap;
        }
        self.drag.strip_items = tabs.iter().enumerate().map(|(i, t)| (t.id, lefts[i], widths[i].max(0.0))).collect();
        let dragging = self.drag_active() || self.drag_settling();
        let shift: Vec<f32> = tabs.iter().map(|t| self.drag_offset(DragItem::Tab(t.id)).0).collect();
        for g in ghosts.iter().filter(|g| g.0 >= tabs.len()) {
            strip.push(ghost_tab(g.2.clone(), g.3, tab_w, c).into_any_element());
        }
        // While widths animate, keep the active tab in view every frame: scrolling once when it
        // is created (width 0) leaves it outside the strip once it has grown.
        if animate && let Some(ix) = active_child {
            self.tab_scroll.scroll_to_item(ix);
        }

        // Fills under the tab contents: hover, separators, then the active slab on top.
        let active_ix = active.and_then(|a| ids.iter().position(|id| *id == a));
        let hover_ix = self
            .hover_tab
            .filter(|h| Some(*h) != active && !dragging)
            .and_then(|h| ids.iter().position(|id| *id == h));
        let mut fills: Vec<AnyElement> = Vec::new();
        // Hover fill fades in and out per tab (the leaving tab fades while the next one rises).
        for (i, t) in tabs.iter().enumerate() {
            let key = format!("striph:{}", t.id.0);
            let hv = anim::value(&key, f32::from(Some(i) == hover_ix), 0.0, Category::Hover);
            if hv <= 0.001 || Some(i) == active_ix {
                continue;
            }
            fills.push(
                div()
                    .absolute()
                    .bottom_0()
                    .left(px(lefts[i] + shift[i]))
                    .w(px(widths[i].max(0.0)))
                    .h(px(TAB_H))
                    .rounded_t(px(TAB_RADIUS))
                    .bg(c.st.hover.opacity(hv))
                    .into_any_element(),
            );
        }
        let quiet = |j: usize| Some(j) == active_ix || Some(j) == hover_ix;
        for i in 1..n {
            if dragging || quiet(i - 1) || quiet(i) || widths[i] < 1.0 {
                continue;
            }
            fills.push(
                div()
                    .absolute()
                    .top(px((TAB_H - SEP_H) / 2.0))
                    .left(px(lefts[i].round() - 1.0))
                    .w(px(1.))
                    .h(px(SEP_H))
                    .bg(c.border)
                    .into_any_element(),
            );
        }
        // The dragged tab is the active one; its slab travels with the ghost, not with the strip.
        if let Some(i) = active_ix.filter(|i| !self.drag_hidden(DragItem::Tab(tabs[*i].id))) {
            let (tx, tw) = (lefts[i] + shift[i], widths[i].max(0.0));
            // The active slab glides between tabs (Tab timing); it follows a drag or a width
            // animation directly, and jumps under reduced motion.
            let follow = dragging || animate;
            let ax = if follow { anim::forget("slab:x"); tx } else { anim::value("slab:x", tx, tx, Category::Tab) };
            let aw = if follow { anim::forget("slab:w"); tw } else { anim::value("slab:w", tw, tw, Category::Tab) };
            let r = TAB_RADIUS;
            fills.push(
                div()
                    .absolute()
                    .bottom_0()
                    .left(px(ax - r))
                    .w(px(aw + 2.0 * r))
                    .h(px(TAB_H))
                    .child(div().absolute().top_0().bottom_0().left(px(r)).w(px(aw)).rounded_t(px(r)).bg(c.toolbar))
                    .child(fillet(false, r, c.toolbar))
                    .child(fillet(true, r, c.toolbar))
                    .into_any_element(),
            );
        }

        let h = STRIP_H;
        let bar = div()
            .id("titlebar")
            .h(px(h))
            .flex_none()
            .flex()
            .items_end()
            .relative();
        frame_fill(bar, c.sidebar, c)
            .children(c.glass.then(|| div().absolute().top_0().left_0().right_0().h(px(1.)).bg(c.highlight)))
            // The band above the tabs is draggable too (painted before the caption buttons, so
            // they stay on top and never overlap an interactive control: tabs start below it).
            .child(div().id("drag-top").absolute().top_0().left_0().right_0().h(px(STRIP_H - TAB_H)).occlude().window_control_area(WindowControlArea::Drag))
            .child(
                div()
                    .id("tab-strip")
                    .h(px(TAB_H))
                    .flex()
                    .items_end()
                    .min_w_0()
                    .px(px(TAB_LEAD))
                    .overflow_x_scroll()
                    .track_scroll(&self.tab_scroll)
                    .relative()
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.strip_hovered = *h;
                        if !*h && this.strip_freeze.take().is_some() {
                            cx.notify();
                        }
                    }))
                    .children(fills)
                    .children(strip),
            )
            .child(div().h(px(TAB_H)).flex_none().flex().items_center().child(self.new_tab_button(c, cx)))
            .child(
                div()
                    .id("drag")
                    .h_full()
                    .flex_1()
                    .min_w(px(48.))
                    .occlude()
                    .window_control_area(WindowControlArea::Drag)
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|this, ev: &gpui::MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            this.open_strip_menu(ev.position, window, cx);
                        }),
                    )
                    // Swallow the matching release so Windows does not show its system menu.
                    .on_mouse_up(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    .on_mouse_up(MouseButton::Middle, cx.listener(|this, _, window, cx| this.run(Cmd::NewTab, window, cx))),
            )
            .children(self.is_private().then(|| div().h(px(TAB_H)).flex().items_center().child(private_badge(c))))
            .child(caption_button("min", "win-min", WindowControlArea::Min, h, c))
            .child(caption_button("max", if window.is_maximized() { "win-restore" } else { "win-max" }, WindowControlArea::Max, h, c))
            .child(caption_button("close", "win-close", WindowControlArea::Close, h, c))
    }

    /// Address bar wrapped with a probe reporting its bounds (anchors suggestions, the site
    /// panel and permission prompts), optionally capped in width.
    fn address_field(&self, max_w: Option<f32>) -> Div {
        let anchor = self.addr_anchor.clone();
        div()
            .relative()
            .map(|d| match max_w {
                // Focus widens the capped field by 64 DIP (sidebar timing); it narrows back on blur.
                Some(w) => {
                    let w = anim::value("addr:w", if self.addr_focused { w + 64.0 } else { w }, w, Category::Sidebar);
                    d.flex_shrink().w(px(w)).min_w(px(160.))
                }
                None => d.w_full(),
            })
            .child(self.address.clone())
            .child(canvas(move |bounds, _, _| anchor.set(Some(bounds)), |_, _, _, _| {}).absolute().top_0().left_0().size_full())
    }

    /// Vertical layout: the band above the page card. Expanded sidebar: drag space, extras,
    /// [bookmark][downloads][menu] and the caption buttons. Collapsed rail: navigation and the
    /// address bar move here.
    fn vertical_band(&self, window: &Window, c: &Colors, cx: &mut Context<Self>) -> Stateful<Div> {
        let h = BAND_H;
        let mut row = frame_fill(div().id("titlebar").h(px(h)).flex_none().flex().items_center().gap(px(2.)).pl(px(8.)), c.frame, c).relative();
        if self.rail_shown {
            for b in self.nav_buttons(c, cx) {
                row = row.child(b);
            }
            row = row.child(div().flex_1().min_w(px(180.)).max_w(px(URL_MAX_W)).pl(px(6.)).child(self.address_field(None)));
        }
        row = row.child(div().id("drag").h_full().flex_1().min_w(px(24.)).occlude().window_control_area(WindowControlArea::Drag));
        for e in self.extras(c, cx) {
            row = row.child(e);
        }
        for e in self.right_group(c, cx) {
            row = row.child(e);
        }
        row.children(self.is_private().then(|| private_badge(c)))
            .child(div().w(px(4.)).flex_none())
            .child(caption_button("min", "win-min", WindowControlArea::Min, h, c))
            .child(caption_button("max", if window.is_maximized() { "win-restore" } else { "win-max" }, WindowControlArea::Max, h, c))
            .child(caption_button("close", "win-close", WindowControlArea::Close, h, c))
    }

    /// Toolbar: navigation left, the address bar centred (at most 640 wide), extras and the
    /// right group at the right. With extras showing (find bar, zoom) the address bar gives
    /// way instead of being overlapped.
    fn toolbar_row(&self, c: &Colors, cx: &mut Context<Self>) -> Div {
        let mut left = div().flex_1().flex().items_center().gap(px(2.));
        for b in self.nav_buttons(c, cx) {
            left = left.child(b);
        }
        left = left.children(self.space_toolbar_button(c, cx));
        let field = self.address_field(Some(URL_MAX_W));
        let extras = self.extras(c, cx);
        let mut right = div().flex().items_center().justify_end().gap(px(2.)).map(|d| if extras.is_empty() { d.flex_1() } else { d.flex_none() });
        for e in extras {
            right = right.child(e);
        }
        for e in self.right_group(c, cx) {
            right = right.child(e);
        }
        div()
            .relative()
            .flex()
            .items_center()
            .gap(px(12.))
            .px(px(10.))
            .h(px(c.toolbar_h))
            .flex_none()
            .bg(c.toolbar)
            .child(left)
            .child(field)
            .child(right)
    }

    /// Loading bar: eases toward the progress reported by the engine (never fabricated),
    /// runs to full and fades out when loading completes.
    fn progress_bar(&self, c: &Colors) -> Option<Div> {
        let t = self.model.active()?;
        let showing = t.loading;
        let opacity = anim::value("loadbar:o", f32::from(showing), 0.0, Category::Hover);
        if !showing && opacity <= 0.01 {
            anim::forget("loadbar:w");
            return None;
        }
        let target = if showing { (t.progress as f32).clamp(0.0, 1.0) } else { 1.0 };
        let w = anim::value("loadbar:w", target, 0.0, Category::Menu);
        Some(div().absolute().left_0().bottom_0().h(px(2.)).w(relative(w.clamp(0.0, 1.0))).opacity(opacity).bg(c.accent))
    }

    // ---- vertical layout ---------------------------------------------------------------------

    /// Collapsed rail (44 DIP): one icon cell per tab (pinned first), New tab and Settings.
    fn sidebar_rail(&mut self, c: &Colors, cx: &mut Context<Self>) -> Div {
        self.drag.mode_now = Some(organise::Mode::Rail);
        let active = self.model.active_id();
        let tabs: Vec<Tab> = self.visible_tabs().iter().filter_map(|(id, _)| self.model.tab(*id).cloned()).collect();
        let cells: Vec<Stateful<Div>> =
            tabs.iter().map(|t| self.tab_button(t, TabKind::Cell(36.0), Some(t.id) == active, c, cx)).collect();
        let list = div()
            .id("rail-list")
            .flex_shrink()
            .min_h_0()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(4.))
            .pt(px(8.))
            .overflow_y_scroll()
            .track_scroll(&self.list_scroll)
            .children(cells);
        div()
            .w(px(RAIL_W))
            .h_full()
            .relative()
            .flex()
            .flex_col()
            .items_center()
            .child(organise::probe(&self.drag.geo.region))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, ev: &gpui::MouseDownEvent, window, cx| this.open_strip_menu(ev.position, window, cx)),
            )
            .child(
                div().h(px(BAND_H)).flex_none().flex().items_center().child(icon_button(
                    "sidebar-toggle",
                    "sidebar",
                    true,
                    c,
                    act(cx, |this, _, cx| this.toggle_sidebar(cx)),
                )),
            )
            .child(self.space_slide(list, cx))
            .child(div().pt(px(4.)).flex_none().child(icon_button(
                "sidebar-new-tab",
                "plus",
                true,
                c,
                act(cx, |this, window, cx| this.run(Cmd::NewTab, window, cx)),
            )))
            .child(div().flex_1())
            .children(self.space_rail(c, cx))
            .child(
                div()
                    .h(px(44.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .child(icon_button(
                        "settings-gear",
                        "settings",
                        true,
                        c,
                        act(cx, |this, window, cx| this.run(Cmd::OpenSettings, window, cx)),
                    )),
            )
    }

    /// `overlay`: the compact-mode drawer. It has no header and address bar (those stay with
    /// the band, never on screen twice) and shows the full list even when the rail is on.
    fn sidebar_content(&mut self, width: f32, rail: bool, overlay: bool, c: &Colors, window: &Window, cx: &mut Context<Self>) -> Div {
        if rail {
            return self.sidebar_rail(c, cx);
        }
        self.drag.mode_now = Some(organise::Mode::Side);
        self.drag.geo.grid.set(None);
        let space = self.model.active_space();
        let essentials = self.model.essentials();
        let tree = self.model.pinned_tree(space);
        let today = self.model.today_tabs(space);
        let active = self.model.active_id();
        let pinned = essentials.len();
        // The filter only appears when the list is long enough to need it.
        let show_filter = pinned + self.model.tabs_in_space(space).len() > 15;
        let query = if show_filter { self.tab_filter.read(cx).text().trim().to_owned() } else { String::new() };
        self.rename_focus(window, cx);

        // Essentials: a grid of three cells per row (every space shows the same ones).
        let cell_w = ((width - 16.0 - 2.0 * 6.0) / 3.0).floor();
        self.drag.cell_w = cell_w;
        self.drag.row_w = width - 16.0;
        let mut grid = div().relative().flex().flex_wrap().gap(px(6.)).px(px(8.)).pt(px(4.));
        if pinned > 0 {
            grid = grid.child(organise::probe(&self.drag.geo.grid));
        }
        for id in &essentials {
            if let Some(t) = self.model.tab(*id) {
                grid = grid.child(self.tab_button(t, TabKind::Cell(cell_w), Some(t.id) == active, c, cx));
            }
        }

        // Selection glide: the active list row's fill is one indicator that travels between
        // rows. Off while dragging, under reduced motion and when the active tab is not a row.
        let cfg = motion::config(cx);
        let in_list = active.is_some_and(|a| today.contains(&a) || sidebar::visible_in_tree(&tree, a, &self.model));
        self.glide_row = GLIDE_ROWS && in_list && !(self.drag_active() || self.drag_settling()) && !cfg.reduced && cfg.enabled(Category::Tab);
        // Pinned tree of the space, the Clear separator, then today.
        let mut side_rows: Vec<sidebar::SideRow> = Vec::new();
        let (mut rows, _) = self.side_tree(&tree, 0, None, width - 16.0, active, c, cx, &mut side_rows);
        let clear_dy = self.drag_offset_clear();
        let clear = self.clear_row(!today.is_empty(), clear_dy, c, cx);
        rows.push(clear);
        for id in &today {
            let Some(t) = self.model.tab(*id) else { continue };
            if !(query.is_empty() || fuzzy::score(&query, &tab_title(t)).is_some() || fuzzy::score(&query, &t.url).is_some()) {
                continue;
            }
            side_rows.push(sidebar::SideRow { key: DragItem::Tab(*id), depth: 0, parent: None, group: sidebar::Group::Today });
            let el = self.tab_button(t, TabKind::Row(width - 16.0), Some(t.id) == active, c, cx);
            rows.push(self.row_slot(DragItem::Tab(*id), 0, el));
        }
        let side_rows_depths: Vec<(DragItem, usize)> = side_rows.iter().map(|r| (r.key, r.depth)).collect();
        self.drag.rows = side_rows;

        let _ = window;
        // The list shrinks (and scrolls) only when it overflows; "New tab" follows the last row
        // and stays fixed at the bottom of the region otherwise.
        let list = div()
            .id("tab-list")
            .flex_shrink()
            .min_h_0()
            .flex()
            .flex_col()
            .px(px(8.))
            .pt(px(6.))
            .overflow_y_scroll()
            .track_scroll(&self.list_scroll)
            .relative()
            .children(rows);
        let new_tab = div().px(px(8.)).pt(px(2.)).flex_none().relative().top(px(self.drag_offset_new_tab())).child(focusable(
            div()
                .id("sidebar-new-tab")
                .group("sidebar-new-tab")
                .h(px(ROW_H))
                .pl(px(10.))
                .pr(px(6.))
                .flex()
                .items_center()
                .gap(px(10.))
                .rounded(px(ROW_RADIUS))
                .text_size(px(c.size))
                .text_color(c.text3)
                .hover({
                    let (e, t) = (c.st.hover, c.text);
                    move |s| s.bg(e).text_color(t)
                })
                .child(
                    div().size(px(16.)).flex_none().flex().items_center().justify_center().child(
                        crate::assets::icon("plus", 15.0, c.text3).group_hover("sidebar-new-tab", {
                            let t = c.text;
                            move |s| s.text_color(t)
                        }),
                    ),
                )
                .child("New tab"),
            c,
            act(cx, |this, window, cx| this.run(Cmd::NewTab, window, cx)),
        ));
        let region = div()
            .id("tab-region")
            .flex_1()
            .min_h_0()
            .relative()
            .flex()
            .flex_col()
            .child(organise::probe(&self.drag.geo.region))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, ev: &gpui::MouseDownEvent, window, cx| this.open_strip_menu(ev.position, window, cx)),
            )
            .on_mouse_up(MouseButton::Middle, cx.listener(|this, _, window, cx| this.run(Cmd::NewTab, window, cx)))
            .when(show_filter, |d| d.child(div().px(px(8.)).pt(px(8.)).child(self.tab_filter.clone())))
            .children(self.glide_indicator(active, &side_rows_depths, c, cx))
            .child(self.space_slide(list, cx))
            .child(new_tab);

        // Header: sidebar toggle and navigation (aligned with the band beside it), then the
        // address bar. Empty header space drags the window.
        let head: Option<(Div, Div)> = (!overlay).then(|| {
            let mut header = div().h(px(BAND_H)).flex_none().flex().items_center().gap(px(2.)).px(px(6.)).child(icon_button(
                "sidebar-toggle",
                "sidebar",
                true,
                c,
                act(cx, |this, _, cx| this.toggle_sidebar(cx)),
            ));
            for b in self.nav_buttons(c, cx) {
                header = header.child(b);
            }
            let header = header.child(div().id("sidebar-drag").flex_1().h_full().occlude().window_control_area(WindowControlArea::Drag));
            let url = div().flex_none().px(px(8.)).pb(px(6.)).child(self.address_field(None));
            (header, url)
        });

        // Footer: never scrolls. Settings and the space switcher.
        let footer = div().h(px(44.)).flex_none().flex().items_center().px(px(6.)).child(icon_button(
            "settings-gear",
            "settings",
            true,
            c,
            act(cx, |this, window, cx| this.run(Cmd::OpenSettings, window, cx)),
        ))
        .children(self.space_switcher(c, cx));

        // Essentials region: the pinned grid, or (while a tab is dragged out of the list and
        // nothing is pinned yet) a drop zone that opens and closes with the drag.
        let (sep_dy, sep_hidden) = self.drag_offset_sep();
        // Spacing only: the "Clear" row below is the one divider (as in Zen).
        let sep = div().h(px(1.)).mx(px(14.)).mt(px(10.)).mb(px(2.)).relative().top(px(sep_dy)).when(sep_hidden, |d| d.opacity(0.0));
        let zone_h = if pinned == 0 {
            anim::value("dragzone", if self.drag.zone_open { organise::ZONE_H } else { 0.0 }, 0.0, veil_motion::Category::Sidebar)
        } else {
            anim::forget("dragzone");
            0.0
        };
        let zone = (pinned == 0 && zone_h > 0.5).then(|| {
            let faint = c.text.opacity(0.05);
            let cells = (0..3).map(|_| div().w(px(cell_w)).h(px(CELL_H)).flex_none().rounded(px(ROW_RADIUS)).bg(faint));
            let inner = div()
                .relative()
                .flex()
                .gap(px(6.))
                .px(px(8.))
                .pt(px(4.))
                .children(cells)
                .child(organise::probe(&self.drag.geo.grid));
            div()
                .h(px(zone_h))
                .flex_none()
                .overflow_hidden()
                .child(div().h(px(organise::ZONE_H)).flex().flex_col().child(inner).child(div().h(px(1.)).mt(px(10.)).mb(px(2.))))
        });
        let mut col = div().w(px(width)).h_full().flex().flex_col();
        col = match head {
            Some((header, url)) => col.child(header).child(url),
            None => col.child(div().h(px(8.)).flex_none()),
        };
        col.when(pinned > 0, |d| d.child(grid).child(sep)).children(zone).child(region).child(footer)
    }

    /// The gliding selection fill of the sidebar list, positioned from the active row's slot
    /// measured last frame (rows never move on activation, so the lag is invisible). It eases
    /// to a newly selected row and otherwise follows the row exactly (scroll, layout).
    fn glide_indicator(&mut self, active: Option<TabId>, rows: &[(DragItem, usize)], c: &Colors, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.glide_row {
            self.glide_tab = None;
            return None;
        }
        let a = active?;
        let depth = rows.iter().find(|(k, _)| *k == DragItem::Tab(a)).map(|(_, d)| *d)?;
        let slot = self.drag.rects.borrow().get(&DragItem::Tab(a)).copied();
        let region = self.drag.geo.region.get();
        let (Some(slot), Some(region)) = (slot, region) else {
            // Not measured yet: let the row paint its own fill next frame.
            self.glide_tab = None;
            return None;
        };
        let indent = depth as f32 * sidebar::INDENT;
        let y = f32::from(slot.origin.y - region.origin.y);
        let x = f32::from(slot.origin.x - region.origin.x) + indent;
        let w = f32::from(slot.size.width) - indent;
        let changed = self.glide_tab.is_some() && self.glide_tab != Some(a);
        let first = self.glide_tab.is_none();
        self.glide_tab = Some(a);
        let y = if first || (!changed && !anim::in_flight("glide:y")) {
            anim::forget("glide:y");
            anim::value("glide:y", y, y, Category::Tab)
        } else {
            anim::value("glide:y", y, y, Category::Tab)
        };
        let fill = div()
            .absolute()
            .left(px(x))
            .top(px(y))
            .w(px(w.max(0.0)))
            .h(px(ROW_H))
            .rounded(px(ROW_RADIUS))
            .bg(c.row_selected)
            .when(!c.dark, |d| d.shadow(c.shadow_raised.clone()));
        // `space_slide` makes its element `relative`, so it wraps a full-size layer inside the
        // absolute clip (never the clip itself).
        let layer = self.space_slide(div().size_full(), cx).child(fill);
        Some(div().absolute().inset_0().overflow_hidden().child(layer).into_any_element())
    }

    pub(in crate::browser_window) fn end_sidebar_drag(&mut self, cx: &mut Context<Self>) {
        if self.sidebar_drag {
            self.sidebar_drag = false;
            crate::platform::capture_mouse(self.hwnd, false);
            // Persist the dragged width (appearance.sidebar_width) once, on release. The Renaissance
            // shell keeps the width per window (D-R6) and persists nothing.
            if !super::shell::enabled()
                && let Some(w) = self.sidebar_user_w.take()
            {
                app::update_settings(cx, |s| s.appearance.sidebar_width = w.round() as u16);
            } else if self.customizing()
                && let Some(w) = self.sidebar_user_w.take()
            {
                // Interface editor (D-031): the edge sets the saved width, undoably.
                self.customize_edit(cx, |a| a.sidebar_width = w.round() as u16);
            }
            // One engine resize once the drag has settled.
            self.viewport_frozen.set(false);
            cx.notify();
        }
    }

    fn sidebar(&mut self, _theme: &Theme, c: &Colors, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let full = self.sidebar_user_w.unwrap_or_else(|| f32::from(app::settings(cx).appearance.sidebar_width));
        let full = full.clamp(SIDEBAR_MIN, SIDEBAR_MAX);
        let target = if self.sidebar_collapsed { RAIL_W } else { full };
        let cfg = motion::config(cx);
        let now = motion::now();
        if self.sidebar_w.target() < 0.0 || self.sidebar_drag {
            self.sidebar_w.snap(target, now);
        } else if self.sidebar_w.target() != target {
            self.sidebar_w.set_target(target, now, cfg.drive(veil_motion::Category::Sidebar));
        }
        let (w, done) = self.sidebar_w.sample(now);
        #[cfg(feature = "ui-test-hooks")]
        {
            self.frame_probe.sidebar_w = Some((w, self.sidebar_w.target(), !done));
        }
        if !done {
            motion::keep_animating(window);
        }
        // The engine view is resized once, when the animation has settled.
        self.viewport_frozen.set(!done || self.sidebar_drag);
        // The content follows the motion, not the flag: collapsing keeps the full sidebar at its
        // own width, clipped like a closing drawer, and swaps to the rail only once the rail
        // width is reached; expanding shows the full sidebar at once and the width reveals it.
        // The band reads the same state, so the address bar is never shown twice or missing.
        let rail = self.sidebar_collapsed && (done || w <= RAIL_W + 0.5);
        self.viewport_lead.set(if self.sidebar_collapsed && !done && !self.sidebar_drag { (w - RAIL_W).max(0.0) } else { 0.0 });
        self.rail_shown = rail;
        let content = self.sidebar_content(full, rail, false, c, window, cx);
        // Resize handle (6 DIP) on the boundary; double click restores the default width.
        let accent = c.text.opacity(0.12);
        let handle = div()
            .id("sidebar-resize")
            .absolute()
            .top_0()
            .right_0()
            .w(px(6.))
            .h_full()
            .cursor_col_resize()
            .hover(move |s| s.bg(accent))
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &gpui::MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    if ev.click_count >= 2 {
                        this.sidebar_user_w = None;
                        app::update_settings(cx, |s| s.appearance.sidebar_width = SIDEBAR_DEFAULT);
                    } else {
                        this.sidebar_drag = true;
                        crate::platform::capture_mouse(this.hwnd, true);
                    }
                    cx.notify();
                }),
            )
            // The handle occludes the root, so it must end the drag itself.
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, cx| this.end_sidebar_drag(cx)));
        frame_fill(div().id("sidebar").relative().h_full().flex_none().overflow_hidden(), c.frame, c)
            .w(px(w.max(0.0)))
            .child(content)
            .children((!self.sidebar_collapsed).then_some(handle))
            .into_any_element()
    }

    // ---- zen layout --------------------------------------------------------------------------

    fn zen_overlay(&self, window: &Window, c: &Colors, cx: &mut Context<Self>) -> AnyElement {
        let h = c.toolbar_h;
        let mut row = self.toolbar_row(c, cx);
        row = row
            .child(div().id("drag").h_full().w(px(24.)).flex_none().occlude().window_control_area(WindowControlArea::Drag))
            .children(self.is_private().then(|| private_badge(c)))
            .child(caption_button("min", "win-min", WindowControlArea::Min, h, c))
            .child(caption_button("max", if window.is_maximized() { "win-restore" } else { "win-max" }, WindowControlArea::Max, h, c))
            .child(caption_button("close", "win-close", WindowControlArea::Close, h, c));
        // Measure the overlay so the engine can be told which part of the view it covers.
        let weak = cx.entity().downgrade();
        let measure = canvas(
            move |bounds, window, cx| report_bounds(&weak, Occluder::Zen, bounds, window, cx),
            |_, _, _, _| {},
        )
        .absolute()
        .size_full()
        .top_0()
        .left_0();
        let el = div()
            .id("zen-overlay")
            .absolute()
            .left_0()
            .right_0()
            .bg(c.surface)
            .border_b_1()
            .border_color(c.border)
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| this.zen_pointer(*hovered, cx)))
            .child(measure)
            .child(row);
        let generation = self.zen_generation as usize;
        let travel = motion::config(cx).travel(8.0);
        let leaving = self.zen_leaving;
        match motion::animation(cx, Kind::Menu, Easing::Enter) {
            Some(a) => el
                .with_animation(("zen-reveal", generation), a, move |d, t| {
                    let t = if leaving { 1.0 - t } else { t };
                    d.top(px(ZEN_STRIP - travel * (1.0 - t))).opacity(t)
                })
                .into_any_element(),
            None => el.top(px(ZEN_STRIP)).into_any_element(),
        }
    }

    // ---- palette overlay ---------------------------------------------------------------------

    fn palette_overlay(&self, window: &Window, c: &Colors, cx: &mut Context<Self>) -> Option<AnyElement> {
        let palette = self.palette.clone()?;
        // Upper third of the page area (PDR §10.4), measured from the viewport's real top so it
        // never sits on the toolbar or the frame edge.
        let sf = window.scale_factor();
        let vp = self.viewport.get();
        let (vp_top, vp_h) = if vp.height > 0 {
            (vp.y as f32 / sf, vp.height as f32 / sf)
        } else {
            (STRIP_H + c.toolbar_h + INSET, f32::from(window.viewport_size().height) - STRIP_H - c.toolbar_h)
        };
        // Nero (prototype `#pal`): a fixed distance below the page's top, centred on the page.
        let nero = c.rt.nero && super::shell::enabled();
        let top = if nero { vp_top + veil_design::nero::palette::TOP } else { vp_top + (vp_h * 0.14).clamp(24.0, 120.0) };
        let (span_left, span_w) = match (nero, vp.width > 0) {
            (true, true) => (vp.x as f32 / sf, vp.width as f32 / sf),
            _ => (0.0, f32::from(window.viewport_size().width)),
        };
        let weak = cx.entity().downgrade();
        let measure = canvas(move |bounds, _, cx| overlays::report_overlay(&weak, Surface::Palette, bounds, cx), |_, _, _, _| {})
            .absolute()
            .size_full()
            .top_0()
            .left_0();
        let boxed = div().relative().child(palette).child(measure);
        let anim = motion::animation(cx, Kind::Menu, Easing::Enter);
        let generation = self.palette_generation as usize;
        let travel = motion::config(cx).travel(8.0);
        let inner = div().absolute().top(px(top)).left(px(span_left)).w(px(span_w)).flex().justify_center();
        Some(match anim {
            Some(a) => inner
                .child(boxed)
                .with_animation(("palette-open", generation), a, move |d, t| d.opacity(t).mt(px(-travel * (1.0 - t))))
                .into_any_element(),
            None => inner.child(boxed).into_any_element(),
        })
    }

    // ---- modal overlay -----------------------------------------------------------------------

    /// Scrim plus a centred panel (spec A3 Modal: 420-520 wide, focus trapped). The scrim covers
    /// the whole window, so the whole window is reported as occluded to the engine.
    fn modal_overlay(&mut self, window: &Window, c: &Colors, cx: &mut Context<Self>) -> Option<AnyElement> {
        let body: AnyElement = match &self.modal {
            None => return None,
            // The Clear data modal brings its own scrim, centred card, focus trap and Escape;
            // wrapping it in the panel below would collapse it (its root is absolutely sized).
            Some(modal::Modal::ClearData { view, .. }) => {
                let weak = cx.entity().downgrade();
                let measure = canvas(move |bounds, _, cx| overlays::report_overlay(&weak, Surface::Modal, bounds, cx), |_, _, _, _| {})
                .absolute()
                .size_full()
                .top_0()
                .left_0();
                let view = view.clone();
                return Some(div().absolute().inset_0().child(measure).child(view).into_any_element());
            }
            Some(modal::Modal::ConfirmClose { scope, ids, .. }) => {
                let n = ids.len();
                let noun = if n == 1 { "tab" } else { "tabs" };
                let title = match scope {
                    Some(BulkClose::Others) => format!("Close {n} other {noun}?"),
                    Some(BulkClose::Right) => format!("Close {n} {noun} to the right?"),
                    None => format!("Close {n} unpinned {noun}?"),
                };
                let button = |id: &'static str, text: String, handle: Option<&FocusHandle>, danger: bool, action: Act| {
                    let (elevated, border, fg) = (c.elevated, c.st.hover, if danger { c.danger } else { c.text });
                    let b = focusable(
                        div()
                            .id(id)
                            .h(px(c.ctl))
                            .px(px(12.))
                            .flex()
                            .items_center()
                            .rounded(px(veil_design::radius::CONTROL))
                            .border_1()
                            .text_size(px(c.size))
                            .text_color(fg)
                            .bg(elevated)
                            .hover(move |s| s.bg(border))
                            .child(text),
                        c,
                        action,
                    );
                    match handle {
                        Some(h) => b.track_focus(h),
                        None => b,
                    }
                };
                let mut col = div().flex().flex_col().gap(px(8.)).p(px(16.)).child(
                    div().text_size(px(c.size + 2.)).font_weight(FontWeight::MEDIUM).text_color(c.text).child(title),
                );
                if self.model.pinned_count() > 0 {
                    col = col.child(div().text_size(px(c.size - 1.)).text_color(c.text2).child("Pinned tabs stay open."));
                }
                let row = div()
                    .mt(px(8.))
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    // Cancel is the default (non-destructive) action.
                    .child(button(
                        "modal-cancel",
                        "Cancel".into(),
                        Some(&self.modal_cancel),
                        false,
                        act(cx, |this, window, cx| this.close_modal(window, cx)),
                    ))
                    .child(button(
                        "modal-confirm",
                        format!("Close {n} {noun}"),
                        None,
                        true,
                        act(cx, |this, window, cx| this.confirm_modal(window, cx)),
                    ));
                col.child(row).into_any_element()
            }
        };
        let width = (f32::from(window.viewport_size().width) - 32.0).clamp(280.0, 480.0);
        let weak = cx.entity().downgrade();
        let measure = canvas(move |bounds, _, cx| overlays::report_overlay(&weak, Surface::Modal, bounds, cx), |_, _, _, _| {})
        .absolute()
        .size_full()
        .top_0()
        .left_0();
        let panel = div()
            .id("modal-panel")
            .track_focus(&self.modal_focus)
            .w(px(width))
            .max_h_full()
            .overflow_hidden()
            .bg(c.panel)
            .border_1()
            .border_color(c.border)
            .rounded(px(veil_design::radius::PANEL))
            .shadow_lg()
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                if ev.keystroke.key == "escape" {
                    // Reached only when the modal content did not handle Escape itself.
                    cx.stop_propagation();
                    this.close_modal(window, cx);
                }
            }))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(body);
        // Dim and panel fade together (focus is valid immediately; this is paint only).
        let scrim = div()
            .id("modal-scrim")
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(gpui::black().opacity(0.5))
            .occlude()
            .child(measure)
            .child(panel);
        Some(match motion::animation(cx, Kind::Dialog, Easing::Enter) {
            Some(a) => scrim
                .with_animation(("modal-open", self.modal_generation as usize), a, |d, t| d.opacity(t))
                .into_any_element(),
            None => scrim.into_any_element(),
        })
    }

    /// Permission bubble under the address bar; reported as an occluder.
    fn prompt_overlay(&mut self, window: &mut Window, top: f32, left: f32, cx: &mut Context<Self>) -> Option<AnyElement> {
        let view = self.active_view();
        let pending = view.is_some_and(|v| crate::permission_prompt::has_pending(cx, v));
        if pending && !self.prompt_pending {
            // Make sure the top-level window has keyboard focus so Enter/Esc reach the bubble.
            crate::platform::focus_window(self.hwnd);
        }
        self.prompt_pending = pending;
        let bubble = view.and_then(|v| crate::permission_prompt::render_for(v, window, cx));
        let Some(bubble) = bubble else {
            self.set_occluder(Occluder::Prompt, None);
            return None;
        };
        let weak = cx.entity().downgrade();
        let measure = canvas(
            move |bounds, window, cx| report_bounds(&weak, Occluder::Prompt, bounds, window, cx),
            |_, _, _, _| {},
        )
        .absolute()
        .size_full()
        .top_0()
        .left_0();
        // Outer: absolutely placed (out of flow). Inner: relative box sized by the bubble, so the
        // measure canvas reports exactly the bubble's bounds.
        Some(
            div()
                .absolute()
                .top(px(top + 4.0))
                .left(px(left))
                .child(div().relative().child(bubble).child(measure))
                .into_any_element(),
        )
    }

    fn omni_overlay(&mut self, top: f32, left: f32, c: &Colors, cx: &mut Context<Self>) -> Option<AnyElement> {
        #[allow(clippy::type_complexity)]
        let (rows, omni_query): (Vec<(String, String, Option<String>, Option<&'static str>, super::features::OmniGroup)>, String) = {
            let o = self.omni.as_ref()?;
            (o.rows.iter().map(|r| (r.label.clone(), r.hint.clone(), r.engine.clone(), r.icon, r.group)).collect(), o.query.clone())
        };
        let ntp = self.ntp_focused && matches!(self.page(), Page::NewTab);
        if rows.is_empty() || !(self.address_focused || ntp) {
            self.set_occluder(Occluder::Omnibox, None);
            return None;
        }
        // Anchored to the field that is being edited, field width, leading aligned.
        let (list_top, list_left, list_w) = match (self.ntp_anchor.get().filter(|_| ntp), self.addr_anchor.get()) {
            (Some(b), _) => (f32::from(b.bottom()) + 2.0, f32::from(b.left()), f32::from(b.size.width)),
            (None, Some(b)) => (f32::from(b.bottom()) + 6.0, f32::from(b.left()), f32::from(b.size.width).max(480.0)),
            (None, None) => (top + 2.0, left, 560.0),
        };
        let selected = self.omni.as_ref().and_then(|o| o.selected);
        let weak = cx.entity().downgrade();
        let measure = canvas(
            move |bounds, window, cx| report_bounds(&weak, Occluder::Omnibox, bounds, window, cx),
            |_, _, _, _| {},
        )
        .absolute()
        .size_full()
        .top_0()
        .left_0();
        let (surface, text, text2, text3) = (c.st.selected, c.text, c.text2, c.text3);
        let hover_bg = c.st.hover;
        let mut list = div()
            .id("omnibox")
            .absolute()
            .top(px(list_top))
            .left(px(list_left))
            .w(px(list_w))
            .max_w_full()
            .p(px(6.))
            .flex()
            .flex_col()
            .bg(c.panel)
            .border_1()
            .border_color(c.border)
            .rounded(px(veil_design::renaissance::metrics::RADIUS_LG + 2.0))
            .shadow(vec![gpui::BoxShadow {
                color: gpui::black().opacity(if c.dark { 0.45 } else { 0.16 }),
                offset: gpui::point(px(0.), px(8.)),
                blur_radius: px(24.),
                spread_radius: px(0.),
            }])
            .text_size(px(c.size))
            .child(measure);
        let mut group = None;
        for (i, (label, hint, engine, icon, g)) in rows.into_iter().enumerate() {
            // A label where a list starts ("Open tabs", "Bookmarks", ...); the typed text's own
            // rows have none.
            if group != Some(g) {
                group = Some(g);
                if let Some(name) = g.label() {
                    list = list.child(
                        div()
                            .h(px(OMNI_GROUP_H))
                            .when(i > 0, |d| d.mt(px(4.)))
                            .px(px(10.))
                            .flex()
                            .items_end()
                            .pb(px(4.))
                            .text_size(px(veil_design::type_scale::XS))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(text3)
                            .child(name),
                    );
                }
            }
            let is_sel = selected == Some(i);
            let label_el = match (engine, icon) {
                // Typed text: what Enter does (row 0) and the other reading, each with its icon.
                (_, Some(icon)) => div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap(px(8.))
                    .child(crate::assets::icon(icon, 14., if is_sel { text } else { text3 }))
                    .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().child(label)),
                // Live suggestion: engine logo, typed part emphasised.
                (Some(id), None) => div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap(px(8.))
                    .child(crate::engine_logos::logo(&id, 14., text3))
                    .child(crate::address_bar::emphasised_label(&label, &omni_query, text, if is_sel { text } else { text2 })),
                (None, None) => div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().child(label),
            };
            list = list.child(
                div()
                    .id(("omni-row", i))
                    .h(px(MENU_ROW))
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .rounded(px(veil_design::radius::CONTROL))
                    .cursor_pointer()
                    .text_color(if selected == Some(i) { text } else { text2 })
                    .when(selected == Some(i), |d| d.bg(surface))
                    .hover(move |s| s.bg(hover_bg).text_color(text))
                    .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| {
                        if let Some(o) = this.omni.as_mut() {
                            o.selected = Some(i);
                        }
                        cx.stop_propagation();
                        this.omni_accept(window, cx);
                    }))
                    .child(label_el)
                    .child(div().flex_none().text_size(px(c.size - 1.)).text_color(text3).child(hint)),
            );
        }
        Some(match motion::animation(cx, Kind::Menu, Easing::Enter) {
            Some(a) => list.with_animation(("omni-open", 0usize), a, |d, t| d.opacity(t)).into_any_element(),
            None => list.into_any_element(),
        })
    }

    fn site_info_overlay(&mut self, top: f32, left: f32, window: &Window, c: &Colors, cx: &mut Context<Self>) -> Option<AnyElement> {
        let info = self.site_panel.clone()?;
        let viewport_h = f32::from(window.viewport_size().height);
        let (panel_left, panel_top) = self.site_panel_at(window).unwrap_or((left, top + 2.0));
        let weak = cx.entity().downgrade();
        let reload_weak = weak.clone();
        let measure = canvas(move |bounds, _, cx| overlays::report_overlay(&weak, Surface::Site, bounds, cx), |_, _, _, _| {})
        .absolute()
        .size_full()
        .top_0()
        .left_0()
        .into_any_element();
        let panel = crate::site_info::panel(
            info,
            Box::new(move |window, cx| {
                let _ = reload_weak.update(cx, |this, cx| this.run(Cmd::Reload, window, cx));
            }),
            measure,
            viewport_h - panel_top - 12.0,
            cx,
        );
        let _ = c;
        Some(
            div()
                .id("site-info")
                .absolute()
                .top(px(panel_top))
                .left(px(panel_left))
                .child(panel)
                .into_any_element(),
        )
    }

    fn downloads_popover(&self, top: f32, c: &Colors, cx: &mut Context<Self>) -> AnyElement {
        let weak = cx.entity().downgrade();
        let measure = canvas(move |bounds, _, cx| overlays::report_overlay(&weak, Surface::Downloads, bounds, cx), |_, _, _, _| {})
        .absolute()
        .size_full()
        .top_0()
        .left_0();
        let el = div()
            .id("downloads-popover")
            .absolute()
            .top(px(top + 4.0))
            .right(px(self.right_inset(cx) + 36.0))
            .w(px(380.))
            .map(|d| float_frame(d, c, 12.0))
            .overflow_hidden()
            .child(measure)
            .child(crate::downloads::panel(cx));
        match motion::animation(cx, Kind::Menu, Easing::Enter) {
            Some(a) => el.with_animation("downloads-open", a, |d, t| d.opacity(t)).into_any_element(),
            None => el.into_any_element(),
        }
    }

    pub(super) fn viewport_with_devtools(&mut self, viewport: Stateful<Div>, window: &Window, c: &Colors, cx: &mut Context<Self>) -> Div {
        let row = div().flex_1().min_h_0().min_w_0().flex();
        if self.devtools.as_ref().is_some_and(|d| Some(d.view) != self.active_view()) {
            self.close_devtools(cx);
        }
        if self.devtools.is_none() {
            return row.child(viewport);
        }
        let w = self.devtools_width(window);
        let weak = cx.entity().downgrade();
        let measure = canvas(
            move |bounds, window, cx| {
                let rect = physical_rect(bounds, window);
                let _ = weak.update(cx, |bw, _| bw.devtools_measured(rect));
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full();
        let accent = c.accent;
        let splitter = div()
            .id("devtools-splitter")
            .w(px(5.))
            .h_full()
            .flex_none()
            .bg(c.border)
            .cursor_col_resize()
            .hover(move |s| s.bg(accent))
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.splitter_drag = true;
                    crate::platform::capture_mouse(this.hwnd, true);
                    cx.stop_propagation();
                }),
            );
        let panel = div().id("devtools-panel").relative().w(px(w)).h_full().flex_none().child(measure);
        row.child(viewport).child(splitter).child(panel)
    }

    /// The menu that just closed, fading out in place (exit leg of the menu motion). Not
    /// interactive: no handlers, no occlusion. Painted while its stack entry is `Closing`; the
    /// entry's `finished` removes it.
    fn popup_ghost_overlay(&mut self, c: &Colors, cx: &mut Context<Self>) -> Option<AnyElement> {
        let g = self.popup_ghost.as_ref()?;
        if !self.overlays.get(g.overlay).is_some_and(|e| e.phase == Phase::Closing) {
            return None;
        }
        let anim = overlays::menu_animation(cx, false)?;
        let mc = menu_colors(c);
        let shell = super::shell::enabled();
        let travel = motion::config(cx).travel(if shell { 4.0 } else { 2.0 });
        let mut list = self.popup_panel(c).id("popup-ghost");
        for (i, it) in g.items.iter().enumerate() {
            if it.sep_before {
                list = list.child(self.popup_sep(&mc));
            }
            let fg = if !it.enabled { mc.off } else if g.selected == Some(i) { mc.selected } else { mc.on };
            let trailing = if it.checked {
                crate::assets::icon("check", 14.0, mc.on).into_any_element()
            } else {
                self.kbd_hint(it.hint.into(), c).into_any_element()
            };
            list = list.child(
                popup_row(c)
                    .text_color(fg)
                    .when(it.enabled && g.selected == Some(i), |d| d.bg(mc.sel_bg))
                    .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().child(it.label.clone()))
                    .child(trailing),
            );
        }
        let list = list.with_animation(("popup-close", g.generation as usize), anim, move |d, t| d.opacity(1.0 - t).top(px(-travel * t)));
        Some(div().absolute().left(g.pos.x).top(g.pos.y).w(px(g.width)).child(list).into_any_element())
    }

    /// Menu separator: 1 DIP line with 4 DIP margins.
    fn popup_sep(&self, mc: &MenuColors) -> Div {
        let d = div().h(px(1.)).flex_none().bg(mc.sep);
        if super::shell::enabled() { d.my(px(crate::nero_pop::PAD)).mx(px(crate::nero_pop::PAD)) } else { d.my(px(4.)).mx(px(6.)) }
    }

    /// Menu surface. Classic: overlay fill, translucent hairline, floating shadow, large radius.
    /// Renaissance: `surface` fill, 1 px divider, radius 8, one subtle shadow.
    fn popup_panel(&self, c: &Colors) -> Div {
        if super::shell::enabled() {
            let t = c.rt;
            return crate::nero_pop::surface(div().relative().w_full().p(px(crate::nero_pop::PAD)).flex().flex_col(), &t)
                .text_size(px(t.body()))
                .text_color(t.text);
        }
        div()
            .relative()
            .w_full()
            .p(px(MENU_PAD))
            .flex()
            .flex_col()
            .bg(c.panel)
            .border_1()
            .border_color(c.hairline)
            .rounded(px(MENU_RADIUS))
            .shadow(c.shadow_float.clone())
            .text_size(px(c.size))
    }

    /// Shortcut hint of a menu row. Classic: Geist Mono, muted. Renaissance: UI font, 12, muted.
    fn kbd_hint(&self, hint: SharedString, c: &Colors) -> Div {
        if super::shell::enabled() {
            return crate::nero_pop::kbd(hint, &c.rt);
        }
        div()
            .flex_none()
            .font_family(c.mono.clone())
            .text_size(px(c.size - 2.0))
            .text_color(c.text3)
            .child(hint)
    }

    fn popup_overlay(&mut self, window: &mut Window, c: &Colors, cx: &mut Context<Self>) -> Option<AnyElement> {
        let _ = window;
        if self.popup.is_none() {
            return self.popup_ghost_overlay(c, cx);
        }
        let (pos, items, selected, generation, focus, width) = {
            let p = self.popup.as_ref()?;
            (p.pos, p.items.clone(), p.selected, p.generation, p.focus.clone(), p.width)
        };
        let zoom = self.model.active_id().and_then(|id| self.tab_ui.get(&id)).map_or(0.0, |u| u.zoom);
        let shell = super::shell::enabled();
        let mc = menu_colors(c);
        let (row_h, _) = overlays::menu_metrics();
        let hover_bg = c.st.hover;
        let text = c.text;
        // The wrapper never moves (its bounds are the stack's rect); only the inner list
        // animates, via a relative offset, so the hit region is stable during the fade.
        let mut list = self
            .popup_panel(c)
            .id("popup-menu")
            .track_focus(&focus)
            .overflow_hidden()
            .occlude()
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                cx.stop_propagation();
                let sel_zoom = this.popup.as_ref().is_some_and(|p| {
                    p.selected.and_then(|s| p.items.get(s)).is_some_and(|i| matches!(i.act, popup::MAct::Zoom))
                });
                match ev.keystroke.key.as_str() {
                    "escape" => this.close_popup(window, cx, true),
                    "down" => this.popup_move(1, cx),
                    "up" => this.popup_move(-1, cx),
                    "tab" => this.popup_move(if ev.keystroke.modifiers.shift { -1 } else { 1 }, cx),
                    "left" if sel_zoom => this.run(Cmd::ZoomOut, window, cx),
                    "left" => {
                        this.popup_back(cx);
                    }
                    "right" if sel_zoom => this.run(Cmd::ZoomIn, window, cx),
                    "enter" | "space" => {
                        if let Some(i) = this.popup.as_ref().and_then(|p| p.selected) {
                            this.popup_activate(i, window, cx);
                        }
                    }
                    _ => {}
                }
            }));
        let h_est = Self::menu_height(&items);
        // A window too low for the list: it scrolls inside the room the stack gave it.
        if let Some(p) = self.popup.as_ref()
            && let Some(r) = self.overlays.rect(p.overlay)
            && r.h + 1.0 < h_est
        {
            list = list.max_h(px(r.h)).overflow_y_scroll().track_scroll(&p.scroll);
        }
        for (i, it) in items.into_iter().enumerate() {
            if it.sep_before {
                list = list.child(self.popup_sep(&mc));
            }
            let enabled = it.enabled;
            let is_zoom = matches!(it.act, popup::MAct::Zoom);
            let fg = if !enabled { mc.off } else if selected == Some(i) { mc.selected } else { mc.on };
            let mut row = popup_row(c)
                .id(("popup-item", i))
                .text_color(fg)
                .when(enabled && selected == Some(i), |d| d.bg(mc.sel_bg))
                .when(enabled, |d| {
                    d.on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                        if *hovered {
                            this.popup_hover(i, cx);
                        }
                    }))
                })
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .children(it.dot.map(|col| div().size(px(10.)).flex_none().rounded_full().bg(col)))
                        .child(
                            div()
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .when(it.bold, |d| d.font_weight(FontWeight::BOLD))
                                .child(it.label.clone()),
                        ),
                );
            if is_zoom {
                let step = |id: &'static str, glyph: &'static str, cmd: Cmd, cx: &mut Context<Self>| {
                    div()
                        .id(id)
                        .w(px(row_h - 6.0))
                        .h(px(row_h - 6.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(veil_design::radius::PANEL))
                        .cursor_pointer()
                        .hover(move |s| s.bg(hover_bg).text_color(text))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.run(cmd, window, cx);
                        }))
                        .child(glyph)
                };
                row = row.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(2.))
                        .child(step("zoom-out", "\u{2212}", Cmd::ZoomOut, cx))
                        .child(div().min_w(px(40.)).flex().justify_center().child(format!("{}%", zoom_percent(zoom))))
                        .child(step("zoom-in", "+", Cmd::ZoomIn, cx)),
                );
            } else {
                if it.checked {
                    row = row.child(crate::assets::icon("check", 14.0, mc.on));
                } else {
                    row = row.child(self.kbd_hint(it.hint.into(), c));
                }
                if enabled {
                    row = row
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, window, cx| this.popup_activate(i, window, cx)));
                }
            }
            list = list.child(row);
        }
        // Open: fade plus a tiny slide from the anchor (GPUI divs have no transform). Renaissance:
        // opacity and 4 px translate only. Classic: it also grows from 96 % x 90 % (clipped).
        // Reduced motion: travel is 0, fade only.
        let cfg = motion::config(cx);
        let (sw, sh) = (cfg.travel(0.04), cfg.travel(0.10));
        let dy = cfg.travel(4.0);
        let list = match overlays::menu_animation(cx, true) {
            Some(a) => list
                .with_animation(("popup-open", generation as usize), a, move |d, t| {
                    let k = 1.0 - t;
                    let d = d.opacity(t).top(px(-dy * k));
                    if shell {
                        return d;
                    }
                    let d = d.w(px(width * (1.0 - sw * k)));
                    // Height only while in flight: the estimate must never clip the settled menu.
                    if t < 1.0 { d.h(px(h_est * (1.0 - sh * k))) } else { d }
                })
                .into_any_element(),
            None => list.into_any_element(),
        };
        Some(div().absolute().left(pos.x).top(pos.y).w(px(width)).child(list).into_any_element())
    }

    // ---- native pages ------------------------------------------------------------------------

    fn clock_label(&self, c: &Colors) -> Option<Div> {
        let (h, m, _) = crate::platform::local_time();
        self.clock_wanted
            .then(|| div().text_size(px(c.size)).text_color(c.text3).child(format!("{h:02}:{m:02}")))
    }

    /// Quiet Start (spec A9.1): centred column (max 560) whose top sits at about 30 % of the
    /// viewport height; wordmark, optional clock, 52 high search field sharing the omnibox
    /// suggestions. No fabricated shortcuts: shortcuts are not implemented, so none are shown.
    fn render_new_tab_page(&self, window: &Window, c: &Colors, cx: &mut Context<Self>) -> Div {
        let measured = self.viewport.get().height as f32 / window.scale_factor();
        let vp_h = if measured > 1.0 { measured } else { f32::from(window.viewport_size().height) - 90.0 };
        let top = (vp_h * 0.30).min((vp_h - 200.0).max(0.0)).max(16.0);
        let focused = self.ntp_input.read(cx).is_focused(window);
        let anchor = self.ntp_anchor.clone();
        let field = div()
            .id("ntp-field")
            .relative()
            .w_full()
            .h(px(52.))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(12.))
            .px(px(16.))
            .rounded(px(veil_design::radius::PANEL))
            .bg(c.elevated)
            .border_1()
            .border_color(if focused { crate::focus_visible::field_edge(c.ring, c.st.border_strong) } else { c.hairline })
            .shadow(c.shadow_raised.clone())
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| match ev.keystroke.key.as_str() {
                "down" => this.omni_nav(1, cx),
                "up" => this.omni_nav(-1, cx),
                _ => {}
            }))
            .child(canvas(move |bounds, _, _| anchor.set(Some(bounds)), |_, _, _, _| {}).absolute().size_full())
            .child(crate::assets::icon("search", c.size + 2., c.text3))
            .child(div().flex_1().min_w_0().child(self.ntp_input.clone()));
        let private = self.is_private();
        let mut col = div().w_full().max_w(px(560.)).px(px(16.)).flex().flex_col().items_center().child(
            // The logo: mark and lower-case wordmark (D-040).
            crate::brand::lockup(16., c.size + 7., c.text3).mb(px(20.)).font_family(crate::theme::TITLE_FONT),
        );
        if private {
            col = col.child(
                div().mb(px(16.)).text_size(px(c.size + 2.)).font_weight(FontWeight::MEDIUM).text_color(c.text2).child("Private window"),
            );
        } else if let Some(clock) = self.clock_label(c) {
            col = col.child(div().mb(px(16.)).child(clock));
        }
        col = col.child(field);
        if private {
            col = col.child(
                div()
                    .mt(px(16.))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(4.))
                    .text_size(px(c.size - 1.))
                    .text_color(c.text3)
                    .child("History, cookies and site data are discarded when this window closes.")
                    .child("Downloaded files are kept. Sites and networks can still see your activity."),
            );
        }
        // Entrance: the column fades in and rises 8 DIP once per tab (fade only when reduced).
        let rise = motion::config(cx).travel(8.0);
        let key = self.model.active_id().map_or(0, |t| t.0 as usize);
        let col: AnyElement = match motion::animation(cx, Kind::Dialog, Easing::Enter) {
            Some(a) => col.with_animation(("ntp-in", key), a, move |d, t| d.opacity(t).mt(px(rise * (1.0 - t)))).into_any_element(),
            None => col.into_any_element(),
        };
        // Framed like every page: the internal-page surface inside the window colour (PDR §9/§11).
        div().absolute().inset_0().flex().flex_col().items_center().bg(c.panel).pt(px(top)).child(col)
    }

    fn render_error_page(&self, title: &str, detail: Option<&LoadErrorInfo>, button: &'static str, c: &Colors, cx: &mut Context<Self>) -> Div {
        let (elevated, border, text) = (c.elevated, c.border, c.text);
        let mut col = div().flex().flex_col().items_center().text_center().gap(px(8.)).w(px(c.size * 37.)).max_w_full().px(px(16.));
        col = col.child(div().font_family(crate::theme::TITLE_FONT).text_size(px(c.size + 7.)).font_weight(FontWeight::SEMIBOLD).text_color(c.text).child(title.to_owned()));
        if let Some(e) = detail {
            col = col
                .child(div().max_w(px(c.size * 32.)).text_size(px(c.size)).line_height(px(c.size * 1.5)).text_color(c.text2).child(super::error_help(e.code, &super::host_of_url(&e.url))))
                .child(
                    div()
                        .max_w_full()
                        .text_size(px(c.size - 1.))
                        .text_color(c.text3)
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(e.text.clone()),
                );
        }
        let retry = focusable(
            div()
                .id("page-retry")
                .h(px(c.ctl))
                .px(px(12.))
                .flex()
                .items_center()
                .rounded(px(c.radius_md))
                .bg(c.elevated)
                .text_size(px(c.size))
                .text_color(c.text)
                .hover(move |s| s.bg(border).text_color(text))
                .child(button),
            c,
            act(cx, |this, window, cx| this.run(Cmd::Reload, window, cx)),
        )
        .border_color(c.text.opacity(0.14));
        let _ = elevated;
        col = col.child(div().mt(px(16.)).flex().child(retry));
        native_page(c).pb(px(64.)).child(col)
    }

    /// `veil://<unknown>`: nothing is rendered from the address, only a fixed message.
    fn render_not_found(&self, path: &str, c: &Colors, cx: &mut Context<Self>) -> Div {
        let (elevated, border, text) = (c.elevated, c.border, c.text);
        let btn = |id: &'static str, label: &'static str, action: Act, primary: bool| {
            focusable(
                div()
                    .id(id)
                    .h(px(c.ctl))
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .rounded(px(c.radius_md))
                    .bg(if primary { elevated } else { transparent_black() })
                    .text_size(px(c.size))
                    .text_color(text)
                    .hover(move |s| s.bg(border))
                    .child(label),
                c,
                action,
            )
            .border_color(text.opacity(0.14))
        };
        let shown: String = format!("{}{path}", veil_core::routes::SCHEME);
        let col = div()
            .flex()
            .flex_col()
            .items_center()
            .text_center()
            .gap(px(8.))
            .w(px(c.size * 37.))
            .max_w_full()
            .px(px(16.))
            .child(div().font_family(crate::theme::TITLE_FONT).text_size(px(c.size + 7.)).font_weight(FontWeight::SEMIBOLD).text_color(c.text).child("This page doesn't exist"))
            .child(div().text_size(px(c.size - 1.)).text_color(c.text3).overflow_hidden().whitespace_nowrap().text_ellipsis().child(shown))
            .child(
                div()
                    .mt(px(16.))
                    .flex()
                    .gap(px(8.))
                    .child(btn(
                        "nf-settings",
                        "Go to settings",
                        act(cx, |this, window, cx| {
                            this.open_internal(Route::Settings(SettingsSection::General), false, window, cx)
                        }),
                        true,
                    ))
                    .child(btn("nf-newtab", "New tab", act(cx, |this, window, cx| this.run(Cmd::NewTab, window, cx)), false)),
            );
        native_page(c).pb(px(64.)).child(col)
    }

    pub(super) fn viewport_element(&mut self, page: &Page, window: &Window, c: &Colors, cx: &mut Context<Self>) -> Stateful<Div> {
        // The viewport stays unpainted for live pages so the CEF child window shows through.
        let weak = cx.entity().downgrade();
        let vp = self.viewport.clone();
        let frozen = self.viewport_frozen.clone();
        let lead = self.viewport_lead.clone();
        let lead_right = self.viewport_lead_right.clone();
        let vp_paint = self.viewport.clone();
        let gap_fill = c.panel;
        let measure = canvas(
            move |bounds, window, cx| {
                // Collapsing sidebar: the engine view takes its final (wider) rect at once; the
                // part still under the sidebar stays covered and is revealed as it closes, so
                // no gap ever opens. Expanding (or dragging): it keeps the wider rect until the
                // motion settles. Either way the view is resized once per motion.
                let lead = lead.get();
                if frozen.get() && lead <= 0.0 {
                    return;
                }
                let bounds = if frozen.get() && lead_right.get() {
                    Bounds::from_corners(bounds.origin, gpui::point(bounds.right() + px(lead), bounds.bottom()))
                } else if frozen.get() {
                    Bounds::from_corners(gpui::point(bounds.left() - px(lead), bounds.top()), bounds.bottom_right())
                } else {
                    bounds
                };
                let rect = physical_rect(bounds, window);
                if vp.get() != rect {
                    vp.set(rect);
                    let _ = weak.update(cx, |bw, _| bw.on_viewport(rect));
                }
            },
            move |bounds, _, window, _| {
                // While the engine view is frozen (sidebar animation) or lagging a window resize,
                // part of the card is not covered by it. Nothing else paints there, so the
                // desktop would show through: fill exactly the uncovered strips. Sub-pixel
                // rounding differences are ignored so no hairline ever crosses the page.
                let r = vp_paint.get();
                if r.width <= 0 || r.height <= 0 {
                    return;
                }
                let sf = window.scale_factor().max(0.5);
                let (ex0, ey0) = (r.x as f32 / sf, r.y as f32 / sf);
                let (ex1, ey1) = (ex0 + r.width as f32 / sf, ey0 + r.height as f32 / sf);
                let (bx0, by0) = (f32::from(bounds.left()), f32::from(bounds.top()));
                let (bx1, by1) = (f32::from(bounds.right()), f32::from(bounds.bottom()));
                let mut strip = |x0: f32, y0: f32, x1: f32, y1: f32| {
                    if x1 - x0 > 1.0 && y1 - y0 > 1.0 {
                        let b = Bounds::from_corners(gpui::point(px(x0), px(y0)), gpui::point(px(x1), px(y1)));
                        window.paint_quad(gpui::fill(b, gap_fill));
                    }
                };
                strip(bx0, by0, ex0.min(bx1), by1);
                strip(ex1.max(bx0), by0, bx1, by1);
                strip(ex0.max(bx0), by0, ex1.min(bx1), ey0.min(by1));
                strip(ex0.max(bx0), ey1.max(by0), ex1.min(bx1), by1);
            },
        )
        .absolute()
        .size_full();
        // Rounded page corners (PDR §9, 6 DIP), painted above every page kind (the live page's
        // child window and native/internal pages alike), only where the window colour is opaque.
        let framed_layout = app::settings(cx).layout.classic() != Layout::Horizontal;
        let masks = (!super::shell::enabled() && framed_layout && c.frame.a >= 0.999 && !self.page_fullscreen && !c.compact && c.page_radius > 0.0)
            .then(|| {
                let tint = c.tint.as_ref().map(|(_, spec)| spec.clone());
                (0..4u8).map(|i| corner_mask(i, c.frame, c.page_radius, tint.clone()).into_any_element()).collect::<Vec<_>>()
            });
        if !matches!(page, Page::NewTab) {
            // Coming back to a new tab page plays its entrance again.
            self.shell.ntp.entrance = None;
        }
        let content = match page {
            // A view that has not drawn yet leaves the page area empty, and the desktop would
            // show through it (a new tab page turning into a site, a link opened in a new tab, a
            // sleeping tab woken): a plain page until it has drawn (`pending_views`).
            Page::Live if self.active_view_cover(cx) => Some(native_page(c)),
            Page::Live => None,
            Page::NewTab if super::shell::enabled() => Some(self.shell_ntp(window, cx)),
            Page::NewTab => Some(self.render_new_tab_page(window, c, cx)),
            Page::Error(e) => Some(self.render_error_page(error_copy(e.code), Some(e), "Try again", c, cx)),
            Page::Crashed => Some(self.render_error_page("This page crashed", None, "Reload", c, cx)),
            Page::Blank => Some(native_page(c)),
            Page::Reader => Some(div().absolute().inset_0().child(self.render_reader(c, cx))),
            Page::Internal(Route::NotFound(path)) => Some(self.render_not_found(path, c, cx)),
            Page::Internal(_) => Some(match self.active_page() {
                Some(p) => div().absolute().inset_0().child(p.element()),
                None => native_page(c),
            }),
        };
        let content: Option<AnyElement> = content.map(IntoElement::into_any_element);
        let (content, split) = if self.model.split_shown().is_some() {
            self.split_layer(content, c, window, cx)
        } else {
            (content, Vec::new())
        };
        div()
            .id("viewport")
            .flex_1()
            .min_h_0()
            .min_w_0()
            .relative()
            .child(measure)
            .children(content)
            .children(split)
            .children(masks.into_iter().flatten())
    }
}

impl BrowserWindow {
    /// Frame tint (D-020): resolves the spec, keeps one gradient image per tint and window
    /// size (the previous one is released from the atlas), and switches the frame colours.
    fn apply_tint(&mut self, c: &mut Colors, tint: &veil_core::settings::FrameTint, window: &mut Window) {
        let Some(spec) = crate::tint::TintSpec::new(tint, c.frame, c.text) else {
            if let Some((_, img, _)) = self.tint_cache.take() {
                let _ = window.drop_image(img);
            }
            return;
        };
        let vs = window.viewport_size();
        let (w, h) = (f32::from(vs.width).max(1.0), f32::from(vs.height).max(1.0));
        let (iw, ih) = crate::tint::image_size(w, h);
        let key = TintKey { tint: tint.clone(), base: c.frame.opacity(1.0), text: c.text, size: (iw, ih) };
        if self.tint_cache.as_ref().is_none_or(|(k, _, _)| *k != key) {
            let Some(img) = spec.image(w, h, iw, ih) else { return };
            if let Some((_, old, _)) = self.tint_cache.replace((key, img, Rc::new(spec))) {
                let _ = window.drop_image(old);
            }
        }
        let Some((_, img, spec)) = self.tint_cache.as_ref() else { return };
        let dark = spec.is_dark();
        let over = if dark { gpui::white() } else { gpui::black() };
        c.frame = spec.average();
        c.row_selected = over.opacity(if dark { 0.14 } else { 0.08 });
        c.row_hover = over.opacity(if dark { 0.08 } else { 0.05 });
        // Secondary text follows the tint (fixed greys lose contrast on a coloured frame).
        c.text2 = c.text.opacity(crate::tint::TEXT2_ALPHA);
        c.text3 = c.text.opacity(crate::tint::TEXT3_ALPHA);
        c.tint = Some((img.clone(), spec.clone()));
    }

    /// GPUI keeps the last pointer position when the pointer leaves the window (onto the
    /// engine's child window or off screen), so hover fills would stay lit. On losing window
    /// hover, post one pointer move far outside: every hitbox un-hovers and `on_hover(false)`
    /// runs. That synthetic move briefly re-marks the window hovered and Windows answers with
    /// another leave, so only one is sent until a real move inside the window arrives.
    /// Skipped while a drag or resize owns the pointer.
    fn clear_stale_hover(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Not "was hovered -> is not": enter and leave can land in the same frame.
        let lost = !window.is_window_hovered();
        // QA: posted pointer moves never match the real cursor; keep their hover.
        #[cfg(feature = "ui-test-hooks")]
        let lost = lost && std::env::var_os("VEIL_TEST_KEEP_HOVER").is_none();
        if lost && !self.hover_reset_sent && !self.splitter_drag && !self.sidebar_drag && !cx.has_active_drag() {
            self.hover_reset_sent = true;
            crate::platform::post_pointer_outside(self.hwnd);
        }
    }
}

pub(super) fn physical_rect(bounds: Bounds<Pixels>, window: &Window) -> PhysicalRect {
    let sf = window.scale_factor();
    PhysicalRect {
        x: (f32::from(bounds.origin.x) * sf).round() as i32,
        y: (f32::from(bounds.origin.y) * sf).round() as i32,
        width: (f32::from(bounds.size.width) * sf).round() as i32,
        height: (f32::from(bounds.size.height) * sf).round() as i32,
    }
}

fn report_bounds(weak: &gpui::WeakEntity<BrowserWindow>, key: Occluder, bounds: Bounds<Pixels>, window: &Window, cx: &mut App) {
    let rect = physical_rect(bounds, window);
    let _ = weak.update(cx, |bw, _| bw.occluder_measured(key, rect));
}

impl Render for BrowserWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::backgrounds::note_scale(window.scale_factor());
        // Dev test hooks: one render starts (its work is closed by the deferred record below).
        #[cfg(feature = "ui-test-hooks")]
        self.frame_probe.tick();
        {
            static FIRST: std::sync::Once = std::sync::Once::new();
            FIRST.call_once(|| tracing::info!(target: "veil_startup", "first render begins"));
        }
        let (theme, space_tint) = self.space_look(cx.theme().clone(), window, cx); // spaces: per-space look
        anim::begin_frame(motion::config(cx));
        let shell_on = super::shell::enabled();
        self.shell_anim.begin_frame(motion::config(cx).reduced);
        self.addr_focused = self.address.read(cx).is_focused(window, cx);
        self.sync_translate_button(cx);
        self.clear_stale_hover(window, cx);
        let eff = crate::material::current(cx);
        if self.applied_material != Some(eff) {
            self.applied_material = Some(eff);
            window.set_background_appearance(eff.background());
            crate::platform::set_dwm_backdrop(
                self.hwnd,
                eff == crate::material::Effective::Mica,
                theme.appearance == veil_design::Appearance::Dark,
            );
        }
        let mut c = Colors::new_for(&theme, self.is_private(), eff);
        c.rt = c.rt.with_glow(app::settings(cx).nero.glow);
        let (tint, radius, compact, paper) = {
            let s = app::settings(cx);
            let a = &s.appearance;
            // The shell's page follows the Nero "Corners" setting unless the page shape was
            // chosen explicitly (`appearance.page_radius` other than its old default, 8).
            let radius = if shell_on && a.page_radius == 8 { veil_design::nero::radius::page(s.nero.radius_popover()) } else { f32::from(a.page_radius) };
            (space_tint.unwrap_or_else(|| a.tint.clone()), radius, a.compact, a.signature.paper)
        };
        c.page_radius = radius;
        c.compact = compact;
        if shell_on {
            // The shell's frame is the theme's canvas (the tint covers that, not the classic frame colour).
            c.frame = hsla(theme.palette.window_bg);
        }
        self.apply_tint(&mut c, &tint, window);
        // Paper texture (PRD phase 4, touch 8): the Carta palette's frame only, shell only.
        c.texture = (shell_on && paper && theme.name == "Carta").then(|| (crate::assets::paper(), 1.0));
        // The classic chrome has no single toolbar: it draws `Single` as `Vertical`.
        let layout = app::settings(cx).layout.classic();
        let page = self.page();
        // Compact mode (NAV-05) and tab drag (TAB-01): per-frame state before the layout is built.
        // The shell resolves compact mode in its own layout (it adds focus mode to it).
        self.auto_hide = self.resolve_auto_hide(window, cx);
        let cf = if shell_on { organise::CompactFrame::default() } else { self.compact_frame(layout, self.auto_hide, window, cx) };
        self.drag.mode_now = None;
        self.drag_frame(window, cx);

        // Tooltips hide whenever focus moves; they are suppressed while any overlay exists
        // (`sync_overlay_state`, not derived here).
        let focus = window.focused(cx);
        if focus != self.tip_focus {
            crate::tooltip::dismiss(cx);
        }
        self.tip_focus = focus;

        self.manage_clock(matches!(page, Page::NewTab), window, cx);
        // Dev test hooks: record after this frame's layout (occluders are measured in prepaint);
        // the deferred record runs once the frame is drawn and presented.
        #[cfg(feature = "ui-test-hooks")]
        cx.defer_in(window, |this, window, cx| {
            this.frame_probe.done();
            this.record_test_state(cx.entity_id(), window, cx);
        });
        let mut root = div()
            .key_context(shortcuts::KEY_CONTEXT)
            .track_focus(&self.focus_handle)
            .size_full()
            .flex()
            .flex_col()
            .relative()
            .font_family(if shell_on { super::shell::ui_font(&theme.typography.ui_font) } else { font_family(&theme.typography.ui_font, false) })
            .text_size(px(c.size))
            .text_color(c.text)
            .capture_any_mouse_down(cx.listener(|this, ev: &gpui::MouseDownEvent, window, cx| {
                crate::tooltip::note_press(cx, ev.position);
                if crate::focus_visible::keyboard() {
                    crate::focus_visible::note_pointer();
                    cx.notify();
                }
                // Overlays see the press first (outside press dismisses and is consumed); then only
                // a text field that took focus takes it from the page (R6).
                this.chrome_pointer_down(ev, window, cx);
            }))
            .capture_key_down(cx.listener(|_, ev: &KeyDownEvent, _, cx| {
                if !crate::focus_visible::keyboard() {
                    crate::focus_visible::note_key(ev);
                    if crate::focus_visible::keyboard() {
                        cx.notify();
                    }
                }
            }))
            .on_mouse_move(cx.listener(|this, ev: &gpui::MouseMoveEvent, window, cx| {
                // A real move inside the window re-arms the stale-hover reset.
                this.hover_reset_sent = false;
                if this.split_drag && ev.pressed_button != Some(MouseButton::Left) {
                    this.split_drag_end();
                    cx.notify();
                } else if this.split_drag {
                    this.split_drag_move(ev.position, window, cx);
                }
                if this.splitter_drag {
                    let total = f32::from(window.viewport_size().width);
                    this.devtools_w = total - f32::from(ev.position.x) - 2.5;
                    cx.notify();
                }
                if this.sidebar_drag && ev.pressed_button != Some(MouseButton::Left) {
                    // Button released elsewhere (capture lost): never leave the drag stuck.
                    this.end_sidebar_drag(cx);
                } else if this.sidebar_drag {
                    let (lo, hi) = if this.customizing() {
                        super::shell::CUSTOMIZE_WIDTH
                    } else if super::shell::enabled() {
                        (veil_design::renaissance::metrics::SIDEBAR_MIN, veil_design::renaissance::metrics::SIDEBAR_MAX)
                    } else {
                        (SIDEBAR_MIN, SIDEBAR_MAX)
                    };
                    // A right-hand sidebar measures from the window's right edge and keeps room
                    // for the window controls that share its header row.
                    let lo = if this.sidebar_right && super::shell::enabled() { lo.max(veil_design::renaissance::metrics::SIDEBAR_MIN_RIGHT) } else { lo };
                    let x = f32::from(ev.position.x);
                    let w = if this.sidebar_right { f32::from(window.viewport_size().width) - x } else { x };
                    this.sidebar_user_w = Some(w.clamp(lo, hi));
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.splitter_drag {
                        this.splitter_drag = false;
                        crate::platform::capture_mouse(this.hwnd, false);
                    }
                    this.split_drag_end();
                    this.end_sidebar_drag(cx);
                }),
            );
        root = bind_actions(root, cx);

        if shell_on {
            root = self.shell_layout(root, &page, &c, window, cx);
        } else {
        let viewport = self.viewport_element(&page, window, &c, cx);
        let viewport = self.viewport_with_devtools(viewport, window, &c, cx);
        if self.page_fullscreen {
            root = root.child(viewport);
        } else {
            match layout {
                Layout::Horizontal if cf.top_hidden => {
                    // Compact: strip and toolbar float in on demand; a thin strip keeps the hot
                    // edge outside the page.
                    root = root.child(frame_fill(div().h(px(organise::HOT)).flex_none(), c.sidebar, &c)).child(viewport);
                }
                Layout::Horizontal => {
                    let toolbar = self.toolbar_row(&c, cx).children(self.progress_bar(&c));
                    // The page sits flush under the toolbar (no inset frame, square corners).
                    root = root.child(self.titlebar_horizontal(window, &c, cx)).child(toolbar).child(viewport);
                }
                Layout::Vertical | Layout::Single => {
                    // Zen-style: the sidebar runs the full height on one continuous surface; the
                    // page floats as a rounded card under a slim band of actions.
                    let sidebar = if cf.side_hidden {
                        // Compact: the band takes over the address bar like the rail does.
                        self.rail_shown = true;
                        self.viewport_frozen.set(false);
                        self.viewport_lead.set(0.0);
                        None
                    } else {
                        Some(self.sidebar(&theme, &c, window, cx))
                    };
                    let band = (!cf.band_hidden).then(|| self.vertical_band(window, &c, cx));
                    let mut page = framed(viewport, None, cf.band_hidden, &c);
                    if cf.side_hidden && c.compact {
                        let strip = frame_fill(div().w(px(organise::HOT)).h_full().flex_none(), c.frame, &c);
                        page = div().flex_1().min_w_0().min_h_0().flex().child(strip).child(page);
                    }
                    let mut col = div().flex_1().min_w_0().flex().flex_col();
                    if cf.band_hidden && c.compact {
                        col = col.child(frame_fill(div().h(px(organise::HOT)).w_full().flex_none(), c.frame, &c));
                    }
                    // No fill on this container: GPUI composites above the engine's child
                    // window, so anything painted behind the card would hide the page.
                    root = root.child(div().flex_1().min_h_0().flex().children(sidebar).child(col.children(band).child(page)));
                }
                Layout::Zen => {
                    let strip = div()
                        .id("zen-strip")
                        .h(px(ZEN_STRIP))
                        .flex_none()
                        .bg(c.sidebar)
                        .on_hover(cx.listener(|this, hovered: &bool, _, cx| this.zen_pointer(*hovered, cx)));
                    root = root.child(strip).child(viewport);
                    if self.zen_revealed {
                        root = root.child(self.zen_overlay(window, &c, cx));
                    }
                }
            }
        }

        if !self.page_fullscreen {
            root = self.compact_layers(root, layout, &cf, &c, window, cx);
        }
        self.compact_tick(cx);
        }
        if let Some(p) = self.palette_overlay(window, &c, cx) {
            root = root.child(p);
        }
        if let Some(m) = self.popup_overlay(window, &c, cx) {
            root = root.child(m);
        }
        let top = match layout {
            Layout::Horizontal => STRIP_H + c.toolbar_h,
            Layout::Vertical | Layout::Single => BAND_H,
            Layout::Zen => ZEN_STRIP + c.toolbar_h,
        };
        let left = match layout {
            // Omnibox starts at x = 8 + 4 * (32 + 4) = 152 (spec A2).
            Layout::Vertical => 152.0,
            _ => 116.0,
        };
        // Prompts hang under the address bar wherever it is (toolbar, sidebar or band).
        let (prompt_top, prompt_left) =
            self.addr_anchor.get().map_or((top, left), |b| (f32::from(b.bottom()) + 2.0, f32::from(b.left())));
        if let Some(p) = self.prompt_overlay(window, prompt_top, prompt_left, cx) {
            root = root.child(p);
        }
        if super::shell::enabled() {
            if let Some(p) = self.downloads_peek(window, cx) {
                root = root.child(p);
            }
            if let Some(b) = self.downloads_bubble(window, cx) {
                root = root.child(b);
            }
        } else if self.downloads_open {
            root = root.child(self.downloads_popover(top, &c, cx));
        }
        if let Some(o) = self.omni_overlay(top, left, &c, cx) {
            root = root.child(o);
        }
        if let Some(sp) = self.site_info_overlay(top, left, window, &c, cx) {
            root = root.child(sp);
        }
        if let Some(tr) = self.translate_overlay(cx) {
            root = root.child(tr);
        }
        if let Some(m) = self.modal_overlay(window, &c, cx) {
            root = root.child(m);
        }
        root = root.child(organise::drag_controller(cx));
        if let Some(i) = self.drag_indicator(&c) {
            root = root.child(i);
        }
        if let Some(s) = self.drag_shield() {
            root = root.child(s);
        }
        if let Some(g) = self.drag_ghost(window, &c, cx) {
            root = root.child(g);
        }
        match crate::toast::bounds(cx, window) {
            Some(b) => self.set_occluder(Occluder::Toast, Some(physical_rect(b, window))),
            None => self.set_occluder(Occluder::Toast, None),
        }
        if let Some(t) = crate::toast::render(window, cx) {
            root = root.child(t);
        }
        #[cfg(feature = "ui-test-hooks")]
        if super::spike::active() {
            root = root.child(super::spike::overlay());
            motion::keep_animating(window);
        }
        let shell_frames = self.shell_anim.end_frame();
        if anim::animating() || shell_frames {
            motion::keep_animating(window);
        }
        root.when(self.closing, |d| {
            d.child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(c.window_bg)
                    .text_color(c.text3)
                    .child("Closing\u{2026}"),
            )
        })
    }
}

fn bind_actions(root: Div, cx: &mut Context<BrowserWindow>) -> Div {
    use crate::shortcuts as s;
    macro_rules! act {
        ($root:ident, $($a:ty => $cmd:expr),* $(,)?) => {{
            $( $root = $root.on_action(cx.listener(|this, _: &$a, window, cx| this.run($cmd, window, cx))); )*
        }};
    }
    let mut root = root;
    act!(root,
        s::NewTab => Cmd::NewTab,
        s::NewWindow => Cmd::NewWindow,
        s::NewPrivateWindow => Cmd::NewPrivateWindow,
        s::CloseTab => Cmd::CloseTab,
        s::ReopenTab => Cmd::ReopenTab,
        s::NextTab => Cmd::NextTab,
        s::PrevTab => Cmd::PrevTab,
        s::Tab1 => Cmd::SelectTab(0),
        s::Tab2 => Cmd::SelectTab(1),
        s::Tab3 => Cmd::SelectTab(2),
        s::Tab4 => Cmd::SelectTab(3),
        s::Tab5 => Cmd::SelectTab(4),
        s::Tab6 => Cmd::SelectTab(5),
        s::Tab7 => Cmd::SelectTab(6),
        s::Tab8 => Cmd::SelectTab(7),
        s::LastTab => Cmd::LastTab,
        s::Reload => Cmd::Reload,
        s::ReloadHard => Cmd::ReloadHard,
        s::Stop => Cmd::Stop,
        s::GoBack => Cmd::Back,
        s::GoForward => Cmd::Forward,
        s::DevTools => Cmd::DevTools,
        s::Print => Cmd::Print,
        s::FocusAddress => Cmd::FocusAddress,
        s::Find => Cmd::Find,
        s::ZoomIn => Cmd::ZoomIn,
        s::ZoomOut => Cmd::ZoomOut,
        s::ZoomReset => Cmd::ZoomReset,
        s::ToggleFullscreen => Cmd::Fullscreen,
        s::ToggleSidebar => Cmd::ToggleSidebar,
        s::OpenPalette => Cmd::Palette,
        s::BookmarkPage => Cmd::Bookmark,
        s::OpenSettings => Cmd::OpenSettings,
        s::TaskManager => Cmd::TaskManager,
        s::ViewSource => Cmd::ViewSource,
        s::OpenHistory => Cmd::OpenHistory,
        s::OpenBookmarks => Cmd::OpenBookmarks,
        s::OpenDownloads => Cmd::Downloads,
        s::ClearData => Cmd::ClearData,
        s::FindNext => Cmd::FindNext,
        s::FindPrev => Cmd::FindPrev,
        s::SavePage => Cmd::SavePage,
        s::MoveTabLeft => Cmd::MoveTabLeft,
        s::MoveTabRight => Cmd::MoveTabRight,
        s::CloseWindow => Cmd::CloseWindow,
        s::GoHome => Cmd::Home,
        s::OpenMainMenu => Cmd::MainMenu,
        s::CopyUrl => Cmd::CopyUrl,
        s::ToggleCompactMode => Cmd::ToggleCompactMode,
        s::ToggleFocusMode => Cmd::ToggleFocusMode,
        s::ToggleSplitView => Cmd::SplitView,
        s::ToggleReaderMode => Cmd::ReaderMode,
        s::ToggleLayout => Cmd::ToggleLayout,
    );
    root = root
        .on_action(cx.listener(|_, _: &s::FocusNext, window, cx| {
            crate::focus_visible::note_navigation();
            window.focus_next();
            cx.notify();
        }))
        .on_action(cx.listener(|_, _: &s::FocusPrev, window, cx| {
            crate::focus_visible::note_navigation();
            window.focus_prev();
            cx.notify();
        }));
    root
}
