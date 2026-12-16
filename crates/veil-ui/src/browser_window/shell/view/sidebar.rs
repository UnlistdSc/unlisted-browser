//! Renaissance sidebar (standard mode, 232 px, drag 180-320): space button, collapse button,
//! New tab, Essentials, Pinned tree, Today rows and the bottom tools. Real data and the same
//! `BrowserWindow` commands as the classic sidebar.

use std::time::Duration;

use gpui::{
    Animation, AnimationExt, AnyElement, Context, Div, FontWeight, InteractiveElement, IntoElement, MouseButton, ParentElement,
    SharedString, Stateful, StatefulInteractiveElement, Styled, Transformation, WindowControlArea, div, percentage,
    prelude::*, px,
};
use veil_core::folders::{DragItem, FolderId, PinnedNode};
use veil_core::routes::Route;
use veil_core::tabs::{Lifecycle, Tab, TabId};
use veil_design::nero as n;
use veil_design::renaissance::metrics as m;

use super::super::state::DealKey;
use super::super::tokens::Tokens;
use super::bar::Host;
use super::primitives::{Glyph, act, element_id, focusable, text_base};
use super::Geo;
use crate::app;
use crate::browser_window::chrome::fit_text;
use crate::browser_window::chrome::Colors;
use crate::browser_window::chrome::organise::{self, Mode};
use crate::browser_window::chrome::sidebar::{Group, SideRow};
use crate::browser_window::chrome::spaces::popover::HostKind;
use crate::browser_window::{BrowserWindow, tab_title};
use crate::shortcuts::Cmd;

/// Horizontal padding of every sidebar section.
pub(super) const PAD: f32 = 8.0;
/// Round essentials: as many as fit in a row, 8 px apart, inset 2 px from the section padding.
pub(super) const ESS_INSET: f32 = 2.0;
pub(super) const ESS_GAP: f32 = n::size::ESSENTIAL_GAP;
pub(super) const ESS_H: f32 = n::size::ESSENTIAL;
/// Space under the essentials before the new tab row.
pub(super) const ESS_TAIL: f32 = 12.0;
pub(super) const ESS_ICON: f32 = 18.0;
/// Right slot of a tab row (close button; the sound button uses the same slot).
pub(super) const SLOT: f32 = n::size::CLOSE;
/// The close button's corners.
const CLOSE_RADIUS: f32 = 6.0;
/// Gap between a row's icon, title and buttons.
const ROW_GAP: f32 = 10.0;
/// Left padding of a row inside its 2 px focus border (icon at 10 px from the row's edge).
const ROW_PAD_L: f32 = 8.0;
const ROW_PAD_R: f32 = 4.0;
/// Folder indent per level.
const INDENT: f32 = 12.0;

/// The sidebar's space button: its widest, and the drag room the header keeps beside it.
const SPACE_BTN_MAX: f32 = 184.0;
const HEADER_DRAG_MIN: f32 = 4.0;

/// Widest the space button can be in a sidebar header `full` wide, `reserve` of which the
/// window controls take (sidebar on the right): the row's padding, the collapse button (with
/// its focus border) and the least drag room stay clear, so a long name ends in an ellipsis
/// instead of running under the controls. Never narrower than the tile itself.
pub(super) fn space_button_max(full: f32, reserve: f32) -> f32 {
    (full - 2.0 * PAD - (m::BUTTON + 4.0) - HEADER_DRAG_MIN - reserve).clamp(m::BUTTON, SPACE_BTN_MAX)
}

/// Opacity of a sleeping tab's icon and title (D-039): quieter, not disabled.
pub(super) const SLEEP_OPACITY: f32 = 0.5;
/// Tooltip line of a sleeping tab.
pub(super) const SLEEP_TIP: &str = "Sleeping to save memory. Click to wake.";

/// The tab sleeps: its view was closed to save memory and a click reloads the page.
pub(super) fn sleeping(tab: &Tab) -> bool {
    asleep(tab.lifecycle)
}

/// Only a discarded tab sleeps; a restored tab that was never loaded (`Unloaded`) is not shown
/// as sleeping.
fn asleep(lc: Lifecycle) -> bool {
    lc == Lifecycle::Discarded
}

/// Tooltip of a tab shown as an icon only (Essentials tile, rail): its title, and a second
/// line when it sleeps.
pub(super) fn icon_tab_tip(title: &str, sleeping: bool) -> SharedString {
    if sleeping { format!("{title}\n{SLEEP_TIP}").into() } else { SharedString::from(title.to_owned()) }
}

/// Where the sound badge of an Essentials tile `w` wide goes (inside the tile's 2 px focus
/// border): just right of the favicon, raised like a superscript, kept inside the tile.
pub(super) fn ess_badge_pos(w: f32) -> (f32, f32) {
    let inner_w = w - 4.0;
    let inner_h = ESS_H - 4.0;
    let icon_right = (inner_w + ESS_ICON) / 2.0;
    let icon_top = (inner_h - ESS_ICON) / 2.0;
    let left = (icon_right + 1.0).min(inner_w - m::ICON_SMALL + 1.0);
    (left.floor(), (icon_top - 5.0).max(0.0))
}

/// The sound mark of a tab: muted wins (shown even while silent, it is how the tab is
/// unmuted); "playing" needs a live view.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum SoundMark {
    Playing,
    Muted,
}

impl SoundMark {
    pub(super) fn of(muted: bool, audible: bool, has_view: bool) -> Option<Self> {
        if muted {
            Some(Self::Muted)
        } else if audible && has_view {
            Some(Self::Playing)
        } else {
            None
        }
    }

    pub(super) fn glyph(self) -> &'static str {
        match self {
            Self::Playing => "audio",
            Self::Muted => "mute",
        }
    }

    /// What a click on the mark does.
    pub(super) fn tip(self) -> &'static str {
        match self {
            Self::Playing => "Mute tab",
            Self::Muted => "Unmute tab",
        }
    }
}

/// First letter of the page's host (or title) for tabs without a favicon.
fn initial(tab: &Tab) -> String {
    let rest = tab.url.split_once("://").map_or(tab.url.as_str(), |(_, r)| r);
    let host = rest.split(['/', '?', '#']).next().unwrap_or("").trim_start_matches("www.");
    host.chars()
        .find(|c| c.is_alphanumeric())
        .or_else(|| tab.title.chars().find(|c| c.is_alphanumeric()))
        .map(|c| c.to_uppercase().collect())
        .unwrap_or_else(|| "\u{00B7}".to_owned())
}

/// Quiet lists (PRD phase 4, touch 4): list rows show hover and selection as a 2 px bar and a
/// weight change instead of a filled shape.
pub(super) fn quiet_lists(cx: &gpui::App) -> bool {
    app::settings(cx).appearance.signature.quiet_lists
}

/// The 2 x 14 bar on a list row's left edge (inside the row's 2 px focus border).
pub(super) fn row_bar(row_h: f32, color: gpui::Hsla) -> Div {
    div().absolute().left(px(0.0)).top(px((row_h - 14.0) / 2.0 - 2.0)).w(px(2.0)).h(px(14.0)).rounded(px(1.0)).bg(color)
}

/// The 1 px top light of a raised surface: a hairline along the top edge that follows the
/// corners, over the element's 2 px focus border (`inset`: that border's width).
pub(super) fn top_light(color: gpui::Hsla, radius: f32, inset: f32) -> Div {
    div().absolute().top(px(-inset)).left(px(-inset)).right(px(-inset)).bottom(px(-inset)).rounded(px(radius)).border_t_1().border_color(color)
}

/// The selected surface (Nero `lift`): its fill, a soft drop shadow and the top light.
/// Quiet (the Nero theme): the flat selected wash, nothing else.
pub(super) fn selected_surface<E: Styled + ParentElement>(el: E, t: &Tokens, radius: f32) -> E {
    if t.nero {
        return el.bg(t.lift);
    }
    el.bg(t.lift).shadow(t.lift_shadow()).child(top_light(t.hi_selected, radius, 2.0))
}

/// A 1 px hairline ring that follows the corners, over the element's 2 px focus border
/// (`inset`: that border's width): Quiet's edge of raised surfaces (`inset 0 0 0 1px var(--line)`).
pub(super) fn hairline_ring(color: gpui::Hsla, radius: f32, inset: f32) -> Div {
    div().absolute().top(px(-inset)).left(px(-inset)).right(px(-inset)).bottom(px(-inset)).rounded(px(radius)).border_1().border_color(color)
}

/// The space's mark on its tile (22 px, light on the black, the letter or icon in the black):
/// the one solid light object of the chrome.
pub(super) fn space_tile(glyph: &str, t: &Tokens) -> Div {
    let s = n::size::SPACE_GLYPH;
    let inner: AnyElement = if crate::assets::is_space_icon(glyph) {
        crate::assets::space_icon(glyph, 14.0, t.canvas).into_any_element()
    } else {
        div()
            .text_size(px(12.0))
            .line_height(px(s))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(t.canvas)
            .child(SharedString::from(glyph.to_owned()))
            .into_any_element()
    };
    div().size(px(s)).flex_none().flex().items_center().justify_center().rounded(px(n::size::SPACE_GLYPH_RADIUS)).bg(t.text).child(inner)
}

/// A key hint chip ("Ctrl T"): mono, quiet, on a faint wash.
pub(super) fn kbd_hint(keys: &'static str, t: &Tokens) -> Div {
    div()
        .flex_none()
        .px(px(5.0))
        .py(px(3.0))
        .rounded(px(n::radius::KBD))
        .bg(t.over.opacity(n::overlay::KBD))
        .font_family(n::typography::MONO_FONT)
        .text_size(px(t.kbd()))
        .line_height(px(t.kbd()))
        .text_color(t.hint)
        .child(keys)
}

/// Round essentials per row in a section `avail` wide.
pub(super) fn ess_cols(avail: f32) -> usize {
    (((avail - 2.0 * ESS_INSET + ESS_GAP) / (ESS_H + ESS_GAP)).floor() as usize).max(1)
}

/// A monogram favicon (PRD phase 4, touch 3): the domain's initial in the title face on the
/// domain's own colour.
pub(super) fn monogram_tile(url: &str, title: &str, size: f32) -> gpui::Div {
    // Pages without a host (files) take their colour from the title.
    let domain = crate::monogram::domain(url);
    let tone = crate::monogram::tone(if domain.is_empty() { title } else { &domain });
    div()
        .size(px(size))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(m::RADIUS_SM))
        .bg(tone)
        .font_family(crate::theme::TITLE_FONT)
        .text_size(px(if size >= 20.0 { veil_design::type_scale::MD } else { veil_design::type_scale::SM }))
        .line_height(px(size))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(gpui::white())
        .child(crate::monogram::letter(url, title))
}

/// The neutral monogram (the default): the site's initial in muted ink on `bg` (the raised
/// colour; transparent where the icon already sits on a raised tile).
pub(super) fn neutral_monogram(url: &str, title: &str, size: f32, bg: gpui::Hsla, t: &Tokens) -> gpui::Div {
    div()
        .size(px(size))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(m::RADIUS_SM))
        .bg(bg)
        .font_family(veil_design::nero::typography::UI_FONT)
        .text_size(px((size * 0.62).round().max(10.0)))
        .line_height(px(size))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(t.muted)
        .child(crate::monogram::letter(url, title))
}

/// Glyph of a native page's tab (outline set).
fn internal_glyph(route: &Route) -> &'static str {
    match route {
        Route::NewTab => "tab-new",
        Route::Settings(_) => "settings",
        Route::History => "history",
        Route::Downloads => "download",
        Route::Bookmarks => "bookmark",
        Route::Privacy => "shield",
        Route::Permissions => "sliders",
        Route::Archive => "archive",
        Route::Welcome => "home",
        Route::NotFound(_) => "info",
    }
}

impl BrowserWindow {
    /// The tab's sound mark, if any.
    pub(super) fn sound_mark(&self, tab: &Tab) -> Option<SoundMark> {
        let ui = self.tab_ui.get(&tab.id);
        SoundMark::of(ui.is_some_and(|u| u.muted), ui.is_some_and(|u| u.audible), tab.view.is_some())
    }

    /// The sound mark as a small, non-interactive badge beside the top-right corner of an
    /// icon-only tab's favicon (Essentials tile, rail button), at `left` / `top` in the
    /// container; the tab menu mutes and unmutes there.
    pub(super) fn shell_sound_badge(&self, tab: &Tab, left: f32, top: f32, t: &Tokens) -> Option<Div> {
        let mark = self.sound_mark(tab)?;
        Some(
            div()
                .absolute()
                .left(px(left))
                .top(px(top))
                .size(px(m::ICON_SMALL))
                .flex()
                .items_center()
                .justify_center()
                .opacity(if sleeping(tab) { SLEEP_OPACITY } else { 1.0 })
                .child(crate::assets::icon(mark.glyph(), m::ICON_SMALL, t.muted)),
        )
    }

    /// The tab's icon ([`Self::shell_tab_icon_plain`]) and, on the active tab with the Dot marker
    /// (`[nero] marker`), the 6 px accent dot on its bottom-right corner, ringed in the selected wash.
    pub(super) fn shell_tab_icon(&self, tab: &Tab, size: f32, t: &Tokens, cx: &gpui::App) -> AnyElement {
        let icon = self.shell_tab_icon_plain(tab, size, t, cx);
        let dot = t.marker == veil_core::settings::TabMarker::Dot && self.model.active_id() == Some(tab.id) && !self.deal_live();
        if !dot {
            return icon;
        }
        let (d, ring) = (n::size::MARKER_DOT, n::size::MARKER_DOT_RING);
        let o = -(d / 2.0 + ring);
        let mark = div().absolute().right(px(o)).bottom(px(o)).size(px(d + 2.0 * ring)).rounded_full().border_2().border_color(t.lift).bg(t.accent);
        div().relative().flex_none().size(px(size)).child(icon).child(mark).into_any_element()
    }

    /// 16 px tab icon: ring spinner while loading, else the favicon, else a letter tile.
    pub(super) fn shell_tab_icon_plain(&self, tab: &Tab, size: f32, t: &Tokens, cx: &gpui::App) -> AnyElement {
        let slot = div().size(px(size)).flex_none().flex().items_center().justify_center();
        if tab.loading {
            let spin = crate::assets::icon("reload", m::ICON_SMALL, t.muted);
            let inner: AnyElement = if crate::motion::config(cx).reduced {
                spin.into_any_element()
            } else {
                spin.with_animation(
                    ("shell-spin", tab.id.0 as usize),
                    Animation::new(Duration::from_millis(900)).repeat(),
                    |s, d| s.with_transformation(Transformation::rotate(percentage(d))),
                )
                .into_any_element()
            };
            return slot.child(inner).into_any_element();
        }
        if let Some(route) = &tab.route {
            // Native pages have their own glyph (never a letter tile, never a favicon).
            return slot.child(crate::assets::icon(internal_glyph(route), size, t.muted)).into_any_element();
        }
        // The tab's own icon, else the one kept for its site (a tab that has not loaded yet).
        if let Some(img) = self.favicons.get(&tab.id).cloned().or_else(|| crate::favicons::get(cx, &tab.url))
        {
            return slot.child(gpui::img(gpui::ImageSource::Render(img)).size(px(size)).flex_none()).into_any_element();
        }
        if app::settings(cx).appearance.signature.monograms {
            return slot.child(monogram_tile(&tab.url, &tab.title, size)).into_any_element();
        }
        if t.nero {
            return slot.child(neutral_monogram(&tab.url, &tab.title, size, t.raised, t)).into_any_element();
        }
        let letter = initial(tab);
        slot.child(
            div()
                .size(px(size))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(m::RADIUS_SM))
                .bg(t.selected)
                .text_size(px(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(t.muted)
                .child(letter),
        )
        .into_any_element()
    }

    /// Pointer / keyboard handling shared by every tab element: right click and the menu key
    /// open the tab menu, middle click closes (setting).
    pub(super) fn shell_tab_events(&self, el: Stateful<Div>, id: TabId, cx: &mut Context<Self>) -> Stateful<Div> {
        el.on_mouse_up(
            MouseButton::Middle,
            cx.listener(move |this, _, window, cx| {
                if app::settings(cx).tabs.middle_click_closes {
                    this.close_tab(id, window, cx);
                }
            }),
        )
        // A press may become a drag (after 4 DIP); it never consumes the click.
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| this.item_press(DragItem::Tab(id), ev.position, cx)),
        )
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, ev: &gpui::MouseDownEvent, window, cx| {
                cx.stop_propagation();
                this.open_tab_menu(id, ev.position, window, cx);
            }),
        )
        .on_key_down(cx.listener(move |this, ev: &gpui::KeyDownEvent, window, cx| {
            let k = &ev.keystroke;
            if k.key == "menu" || (k.key == "f10" && k.modifiers.shift) {
                cx.stop_propagation();
                let pos = window.mouse_position();
                this.open_tab_menu(id, pos, window, cx);
            }
        }))
    }

    /// The close button of a tab element (20 px slot); `visible`: shown (the active or the hovered
    /// tab), else transparent until it is focused. Shared by the sidebar rows and the tab strip.
    pub(super) fn shell_tab_close(&mut self, id: TabId, visible: bool, t: &Tokens, cx: &mut Context<Self>) -> Stateful<Div> {
        let ckey = ("tab-close", id.0);
        let chv = self.shell_anim.hover(ckey);
        let el = div()
            .id(element_id(ckey))
            .size(px(SLOT))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(CLOSE_RADIUS))
            .bg(t.over.opacity(0.08 * chv))
            .opacity(if visible { 1.0 } else { 0.0 })
            .focus(|s| s.opacity(1.0))
            .tooltip(crate::tooltip::tooltip("Close tab  Ctrl+W"))
            .child(crate::assets::icon("close", n::size::CLOSE_ICON, Tokens::mix(t.hint, t.text, chv)));
        let el = focusable(el, t, act(cx, move |this, window, cx| this.close_tab(id, window, cx))).border_1();
        self.shell_hover(el, ckey, cx)
    }

    /// The sound button of a tab element: a click mutes / unmutes the tab, never activates or
    /// drags it. `dim`: opacity of a sleeping tab's contents.
    pub(super) fn shell_tab_sound(&mut self, id: TabId, mark: SoundMark, dim: f32, t: &Tokens, cx: &mut Context<Self>) -> Stateful<Div> {
        let skey = ("tab-sound", id.0);
        let shv = self.shell_anim.hover(skey);
        let el = div()
            .id(element_id(skey))
            .size(px(SLOT))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(m::RADIUS_SM))
            .bg(t.hover.opacity(shv))
            .tooltip(crate::tooltip::tooltip(mark.tip()))
            // The row's press would start a drag and its click activate the tab.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(div().opacity(dim).child(crate::assets::icon(mark.glyph(), m::ICON_SMALL, Tokens::mix(t.muted, t.text, shv))));
        let el = focusable(el, t, act(cx, move |this, _, cx| this.toggle_tab_mute(id, cx))).border_1();
        self.shell_hover(el, skey, cx)
    }

    /// One tab row (32 px): icon, title, sound button (playing / muted), close button. A
    /// sleeping tab's icon and title are dimmed.
    fn shell_tab_row(&mut self, tab: &Tab, depth: usize, avail_w: f32, label_op: f32, t: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        let id = tab.id;
        let key = ("tab-row", id.0);
        let active = self.model.active_id() == Some(id);
        let hv = self.shell_anim.hover(key);
        let hovered = self.shell_anim.is_hovered(key);
        let sound = self.sound_mark(tab);
        let asleep = sleeping(tab);
        let dim = if asleep { SLEEP_OPACITY } else { 1.0 };
        let title = tab_title(tab);
        let quiet = quiet_lists(cx);
        // Quiet lists (PRD phase 4, touch 4): the weight carries the state with the 2 px bar.
        let weight = match (quiet, active) {
            (true, true) => FontWeight::SEMIBOLD,
            (true, false) if hv > 0.5 => FontWeight::MEDIUM,
            (false, true) => FontWeight::MEDIUM,
            _ => FontWeight::NORMAL,
        };
        let indent = depth as f32 * INDENT;
        let (close_left, icons) = {
            let a = &app::settings(cx).appearance;
            (a.tab_close_left, a.tab_icons)
        };
        // Row = border 2 + left padding, [icon 16 + gap], title, [sound slot + gap], close slot,
        // right padding + border 2.
        let gaps = |n: f32| n * ROW_GAP;
        let text_w = avail_w
            - indent
            - 4.0
            - ROW_PAD_L
            - ROW_PAD_R
            - if icons { 16.0 + gaps(1.0) } else { 0.0 }
            - SLOT
            - gaps(1.0)
            - if sound.is_some() { SLOT + gaps(1.0) } else { 0.0 };
        let shown = fit_text(cx, &title, weight, t.row_font(), text_w);
        let show_close = active || hovered;
        let pressed = t.over.opacity(n::overlay::PRESS);

        let close = self.shell_tab_close(id, show_close, t, cx);
        let sound = sound.map(|mark| div().flex_none().opacity(label_op).child(self.shell_tab_sound(id, mark, dim, t, cx)));

        let mut el = div()
            .id(element_id(key))
            .relative()
            .h(px(t.row_h))
            .w_full()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(ROW_GAP))
            .pl(px(ROW_PAD_L + indent))
            .pr(px(ROW_PAD_R))
            .rounded(px(t.r_ctl))
            .text_size(px(t.row_font()))
            .font_weight(weight)
            .text_color(if active { t.text } else { Tokens::mix(t.muted, t.text, hv) })
            .when(!quiet && !active, |d| d.bg(t.over.opacity(n::overlay::HOVER * hv)).active(move |s| s.bg(pressed)));
        if active && !quiet {
            el = selected_surface(el, t, t.r_ctl);
        }
        // Tab rows (PRD phase 4 customisation): the close button's side, icons on or off.
        let close = div().opacity(label_op).child(close);
        let (close_l, close_r) = if close_left { (Some(close), None) } else { (None, Some(close)) };
        let icon = icons.then(|| div().flex_none().opacity(dim).child(self.shell_tab_icon(tab, 16.0, t, cx)));
        el = el
            .children(close_l)
            .children(icon)
            .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().opacity(label_op * dim).child(shown))
            .children(sound)
            .children(close_r)
            .when(asleep, |d| d.tooltip(crate::tooltip::tooltip(SLEEP_TIP)));

        // While the deal plays, its card stands in for the row (and carries the bar); a row
        // leaving with its space has no bar.
        let dealing = self.deal_live();
        let leaving = self.space_motion(cx).is_some_and(|m| m.leaving());
        if active && !dealing && !leaving {
            // The bar beside the row (the state is not colour-only): it travels to it (`bar.rs`).
            el = el.child(self.bar_probe(id, Host::List));
        } else if quiet && hv > 0.01 {
            el = el.child(row_bar(t.row_h, t.muted.opacity(hv)));
        }
        el = el.child(self.deal_probe(DealKey::Tab(id))).when(dealing, |d| d.opacity(0.0));
        let el = focusable(el, t, act(cx, move |this, window, cx| this.activate_tab_id(id, window, cx)));
        let el = self.shell_hover(el, key, cx);
        let el = self.shell_tab_events(el, id, cx);
        let el = self.shell_drag_place(el, DragItem::Tab(id));
        self.shell_slot(DragItem::Tab(id), el, t.row_h)
    }

    /// A fixed-height slot measured at the row's natural place; the row inside is what moves in a
    /// drag preview.
    fn shell_slot(&self, key: DragItem, inner: impl IntoElement, row_h: f32) -> AnyElement {
        div()
            .relative()
            .w_full()
            .h(px(row_h))
            .flex_none()
            .child(organise::probe_item(&self.drag.rects, key))
            .child(inner)
            .into_any_element()
    }

    /// An Essential (Nero): a round 38 px button on the raised black with its top light and an
    /// 18 px favicon; the active one is the lifted surface with the bar under it.
    fn shell_essential_tile(&mut self, tab: &Tab, w: f32, t: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        let id = tab.id;
        let key = ("tab-tile", id.0);
        let active = self.model.active_id() == Some(id);
        let hv = self.shell_anim.hover(key);
        let pressed = Tokens::mix(t.raised, t.lift, 0.5);
        let asleep = sleeping(tab);
        let icon = div().flex_none().opacity(if asleep { SLEEP_OPACITY } else { 1.0 }).child(self.shell_tab_icon(tab, ESS_ICON, t, cx));
        let badge = ess_badge_pos(w);
        // Quiet: rounded squares (the rows' radius); other themes: round.
        let round = if t.nero { t.r_ctl } else { w / 2.0 };
        let mut el = div()
            .id(element_id(key))
            .relative()
            .w(px(w))
            .h(px(ESS_H))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(round))
            .tooltip(crate::tooltip::tooltip(icon_tab_tip(&tab_title(tab), asleep)))
            .child(icon)
            .children(self.shell_sound_badge(tab, badge.0, badge.1, t));
        let dealing = self.deal_live();
        if active {
            el = selected_surface(el, t, round);
            if t.nero {
                el = el.child(hairline_ring(t.over.opacity(n::overlay::LINE_STRONG), round, 2.0));
            }
            if !dealing {
                el = el.child(self.bar_probe(id, Host::Essentials));
            }
        } else {
            let edge = if t.nero { hairline_ring(t.line, round, 2.0) } else { top_light(t.hi, round, 2.0) };
            el = el.bg(Tokens::mix(t.raised, t.lift, hv)).active(move |s| s.bg(pressed)).child(edge);
        }
        el = el.child(self.deal_probe(DealKey::Tab(id))).when(dealing, |d| d.opacity(0.0));
        let el = focusable(el, t, act(cx, move |this, window, cx| this.activate_tab_id(id, window, cx)));
        let el = self.shell_hover(el, key, cx);
        let el = self.shell_tab_events(el, id, cx);
        self.shell_drag_place(el, DragItem::Tab(id)).into_any_element()
    }

    /// Folder row of the pinned tree: chevron, folder icon, name; click toggles, right click
    /// opens the folder menu, F2 / double click renames (existing inline rename input).
    fn shell_folder_row(&mut self, fid: veil_core::folders::FolderId, depth: usize, avail_w: f32, label_op: f32, t: &Tokens, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (name, collapsed) = self.model.folder(fid).map(|f| (f.name.clone(), f.collapsed))?;
        let key = ("folder-row", fid.0);
        let hv = self.shell_anim.hover(key);
        let quiet = quiet_lists(cx);
        let indent = depth as f32 * INDENT;
        let pressed = t.pressed;
        let chevron = crate::assets::icon("forward", m::ICON_SMALL, t.muted)
            .with_transformation(Transformation::rotate(percentage(if collapsed { 0.0 } else { 0.25 })));
        let base = div()
            .id(element_id(key))
            .h(px(t.row_h))
            .w_full()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(8.0))
            .pl(px(6.0 + indent))
            .pr(px(6.0))
            .rounded(px(m::RADIUS))
            .text_size(px(t.body()))
            .text_color(Tokens::mix(t.muted, t.text, hv))
            .when(quiet, |d| d.relative().font_weight(if hv > 0.5 { FontWeight::MEDIUM } else { FontWeight::NORMAL }))
            .when(quiet && hv > 0.01, |d| d.child(row_bar(t.row_h, t.muted.opacity(hv))))
            .when(!quiet, |d| d.bg(t.hover.opacity(hv)).active(move |s| s.bg(pressed)))
            .child(div().size(px(16.0)).flex_none().flex().items_center().justify_center().child(chevron))
            .child(crate::assets::icon("folder", m::ICON, t.muted));
        if let Some(r) = self.side.rename.as_ref().filter(|r| r.folder == fid) {
            let field = div()
                .flex_1()
                .min_w_0()
                .h(px(24.0))
                .px(px(6.0))
                .flex()
                .items_center()
                .rounded(px(m::RADIUS_SM))
                .bg(t.surface)
                .border_1()
                .border_color(t.focus)
                .text_color(t.text)
                .child(r.input.clone());
            return Some(self.shell_slot(DragItem::Folder(fid), base.child(field), t.row_h));
        }
        let name: SharedString = if name.is_empty() { "Untitled".into() } else { name.into() };
        let shown = fit_text(cx, &name, FontWeight::NORMAL, t.body(), avail_w - indent - 16.0 - 16.0 - 16.0 - 16.0);
        let el = base.child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().opacity(label_op).child(shown));
        let toggle = act(cx, move |this, _, cx| {
            this.model.toggle_folder_collapsed(fid);
            app::mark_session_dirty(cx);
            cx.notify();
        });
        let el = focusable(el, t, toggle)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &gpui::MouseDownEvent, window, cx| {
                    if ev.click_count >= 2 {
                        // The two clicks of the double click toggled twice: the name becomes editable.
                        this.drag_cancel_press();
                        this.begin_rename(fid, window, cx);
                    } else {
                        this.item_press(DragItem::Folder(fid), ev.position, cx);
                    }
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &gpui::MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.open_folder_menu(fid, ev.position, window, cx);
                }),
            )
            .on_key_down(cx.listener(move |this, ev: &gpui::KeyDownEvent, window, cx| {
                let k = &ev.keystroke;
                match k.key.as_str() {
                    "f2" => {
                        cx.stop_propagation();
                        this.begin_rename(fid, window, cx);
                    }
                    "right" | "left" => {
                        cx.stop_propagation();
                        this.model.set_folder_collapsed(fid, k.key == "left");
                        app::mark_session_dirty(cx);
                        cx.notify();
                    }
                    "menu" => {
                        cx.stop_propagation();
                        let pos = window.mouse_position();
                        this.open_folder_menu(fid, pos, window, cx);
                    }
                    _ => {}
                }
            }));
        let el = self.shell_hover(el, key, cx);
        let el = self.shell_drag_place(el, DragItem::Folder(fid));
        Some(self.shell_slot(DragItem::Folder(fid), el, t.row_h))
    }

    /// Rows of the pinned tree (folders open to their children).
    #[allow(clippy::too_many_arguments)]
    fn shell_pinned_rows(
        &mut self,
        nodes: &[PinnedNode],
        depth: usize,
        parent: Option<FolderId>,
        avail_w: f32,
        label_op: f32,
        active: Option<TabId>,
        t: &Tokens,
        out: &mut Vec<AnyElement>,
        rows: &mut Vec<SideRow>,
        active_ix: &mut Option<usize>,
        cx: &mut Context<Self>,
    ) {
        for n in nodes {
            match n {
                PinnedNode::Tab(id) => {
                    let Some(tab) = self.model.tab(*id).cloned() else { continue };
                    if active == Some(*id) {
                        *active_ix = Some(out.len());
                    }
                    rows.push(SideRow { key: DragItem::Tab(*id), depth, parent, group: Group::Pinned });
                    out.push(self.shell_tab_row(&tab, depth, avail_w, label_op, t, cx));
                }
                PinnedNode::Folder(fid, kids) => {
                    let open = self.model.folder(*fid).is_some_and(|f| !f.collapsed);
                    rows.push(SideRow { key: DragItem::Folder(*fid), depth, parent, group: Group::Pinned });
                    if let Some(row) = self.shell_folder_row(*fid, depth, avail_w, label_op, t, cx) {
                        out.push(row);
                    }
                    if open {
                        self.shell_pinned_rows(kids, depth + 1, Some(*fid), avail_w, label_op, active, t, out, rows, active_ix, cx);
                    }
                }
            }
        }
    }

    /// The space button is shown only when asked for (Settings > Tabs & Spaces): by default it would
    /// be one more initial next to the profile's. Spaces switch with Alt+1 to Alt+9, the command
    /// palette and Settings without it.
    pub(super) fn shell_space_shown(&self, cx: &gpui::App) -> bool {
        app::settings(cx).tabs.space_button
    }

    /// The space button: space glyph, name and a chevron; opens the existing spaces menu. `rail`:
    /// the tile alone (rail, strip); else at most `max_w` wide ([`space_button_max`]), the name
    /// ending in an ellipsis when it does not fit.
    pub(super) fn shell_space_button(&mut self, rail: bool, max_w: f32, label_op: f32, t: &Tokens, c: &Colors, cx: &mut Context<Self>) -> AnyElement {
        if !self.shell_space_shown(cx) {
            // Nothing to see, but the space editor still opens from here.
            let place = div().relative().flex_none().when(!rail, |d| d.child(self.deal_probe(DealKey::Space)));
            return place.children(self.space_popover(HostKind::Toolbar, c, cx)).into_any_element();
        }
        let spaces = app::settings(cx).spaces.clone();
        let active = self.model.active_space();
        let Some(sp) = spaces.iter().find(|s| s.id == active).or(spaces.first()) else {
            return div().into_any_element();
        };
        let glyph = crate::space_ops::glyph(sp);
        let key = ("space-btn", 0);
        let hv = self.shell_anim.hover(key);
        let pressed = t.over.opacity(n::overlay::PRESS);
        let mark = space_tile(&glyph, t);
        let mut el = div()
            .id(element_id(key))
            .h(px(m::BUTTON))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(9.0))
            .rounded(px(t.r_ctl))
            .text_size(px(t.row_font()))
            .text_color(t.text)
            .bg(t.over.opacity(n::overlay::HOVER * hv))
            .active(move |s| s.bg(pressed))
            .tooltip(crate::tooltip::tooltip(format!("{}  Spaces", sp.name)))
            .child(mark);
        el = if rail {
            el.w(px(m::BUTTON)).justify_center()
        } else {
            // The sidebar's space button is where the deal picks the space up.
            let el = el.relative().child(self.deal_probe(DealKey::Space)).when(self.deal_live(), |d| d.opacity(0.0));
            let name: SharedString = sp.name.clone().into();
            el.pl(px(3.0)).pr(px(6.0)).max_w(px(max_w)).child(
                div().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().font_weight(FontWeight::SEMIBOLD).opacity(label_op).child(name),
            )
            .child(div().flex_none().opacity(label_op).child(crate::assets::icon("down", m::ICON_SMALL, t.hint)))
        };
        let button = focusable(el, t, act(cx, |this, window, cx| this.open_space_list(HostKind::Toolbar, window, cx)));
        let button = self.shell_hover(button, key, cx);
        div().relative().flex_none().child(button).children(self.space_popover(HostKind::Toolbar, c, cx)).into_any_element()
    }

    /// Header (40 px): space button, drag area, collapse / expand button.
    fn shell_sidebar_header(&mut self, geo: &Geo, t: &Tokens, c: &Colors, cx: &mut Context<Self>) -> Div {
        // On the right the row is shared with the floating window controls: their width is kept.
        let reserve = if self.sidebar_right && self.shell.caption_gap.is_some() { 3.0 * m::CAPTION_W - PAD } else { 0.0 };
        let space = self.shell_space_button(false, space_button_max(geo.full, reserve), geo.label_op, t, c, cx);
        let toggle = self.shell_icon_button(
            ("sidebar-toggle", 0),
            Glyph::Svg("sidebar"),
            true,
            "Collapse sidebar  Ctrl+Shift+S",
            t,
            act(cx, |this, _, cx| this.toggle_sidebar(cx)),
            cx,
        );
        let drag = div().id("shell-sidebar-drag").h_full().flex_1().min_w(px(4.0)).occlude().window_control_area(WindowControlArea::Drag);
        let toggle = div().flex_none().opacity(geo.label_op).child(toggle);
        let row = div().h(px(t.geo.toolbar)).flex_none().flex().items_center().px(px(PAD));
        if self.sidebar_right {
            // Mirror of the left header: collapse button on the inner edge, then the space. When
            // the row is shared with the floating window controls, their width is reserved.
            let reserve = self.shell.caption_gap.is_some().then(|| div().w(px(3.0 * m::CAPTION_W - PAD)).flex_none());
            row.child(toggle).child(div().min_w_0().child(space)).child(drag).children(reserve)
        } else {
            row.child(space).child(drag).child(toggle)
        }
    }

    /// "New tab" row: a plus, the label and the key hint, quieter than the tabs.
    fn shell_new_tab_row(&mut self, label_op: f32, t: &Tokens, cx: &mut Context<Self>) -> Stateful<Div> {
        let key = ("new-tab-row", 0);
        let hv = self.shell_anim.hover(key);
        let pressed = t.over.opacity(n::overlay::PRESS);
        let quiet = quiet_lists(cx);
        let fg = Tokens::mix(t.hint, t.text, hv);
        let el = div()
            .id(element_id(key))
            .relative()
            .h(px(t.row_h))
            .w_full()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(ROW_GAP))
            .pl(px(ROW_PAD_L))
            .pr(px(ROW_PAD_R + 2.0))
            .rounded(px(t.r_ctl))
            .text_size(px(t.row_font()))
            .text_color(fg)
            .when(quiet, |d| d.font_weight(if hv > 0.5 { FontWeight::MEDIUM } else { FontWeight::NORMAL }))
            .when(quiet && hv > 0.01, |d| d.child(row_bar(t.row_h, t.muted.opacity(hv))))
            .when(!quiet, |d| d.bg(t.over.opacity(n::overlay::HOVER * hv)).active(move |s| s.bg(pressed)))
            .tooltip(crate::tooltip::tooltip("New tab  Ctrl+T"))
            .child(div().size(px(16.0)).flex_none().flex().items_center().justify_center().child(crate::assets::icon("plus", m::ICON, fg)))
            .child(div().flex_1().min_w_0().opacity(label_op).whitespace_nowrap().child("New tab"))
            .child(div().opacity(label_op).child(kbd_hint("Ctrl T", t)))
            .children(self.probe("new-tab-row"))
            .child(self.deal_probe(DealKey::NewTab))
            .when(self.deal_live(), |d| d.opacity(0.0));
        let el = focusable(el, t, act(cx, |this, window, cx| this.run(Cmd::NewTab, window, cx)))
            .on_mouse_up(MouseButton::Middle, cx.listener(|this, _, window, cx| this.run(Cmd::NewTab, window, cx)));
        self.shell_hover(el, key, cx)
    }

    /// Bottom tools (40 px): the arranged sidebar tools (D-031; Downloads, History, Settings
    /// by default). Each runs the existing command.
    pub(super) fn shell_bottom_tools(&mut self, vertical: bool, t: &Tokens, cx: &mut Context<Self>) -> Div {
        let d = div().flex_none().flex().child(self.shell_zone(veil_core::interface::Zone::Sidebar, vertical, t, cx));
        if vertical { d.flex_col().items_center().py(px(4.0)) } else { d.h(px(t.geo.toolbar)).items_center().px(px(PAD)) }
    }

    /// Standard sidebar content, laid out at `geo.full` width (clipped by the animated container).
    /// `top`: rows above the header (the single toolbar).
    pub(super) fn shell_sidebar_content(
        &mut self,
        geo: &Geo,
        top: Option<AnyElement>,
        t: &Tokens,
        c: &Colors,
        window: &gpui::Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let avail = geo.full - 2.0 * PAD;
        let label_op = geo.label_op;
        let space = self.model.active_space();
        let active = self.model.active_id();
        let ess: Vec<TabId> = self.model.essentials();
        let tree = self.model.pinned_tree(space);
        let today = self.model.today_tabs(space);

        // Drag and drop: this frame's tab UI and geometry.
        self.drag.mode_now = Some(Mode::Side);
        self.drag.geo.grid.set(None);
        let tile_w = ESS_H;
        let cols = ess_cols(avail);
        self.drag.cell_w = tile_w;
        self.drag.row_w = avail;
        let has_divider = !tree.is_empty() && !today.is_empty();
        self.shell_drag_metrics_side(cols, t.row_h, !tree.is_empty(), has_divider);
        let mut side_rows: Vec<SideRow> = Vec::new();

        // Essentials: round buttons, as many per row as fit.
        let mut ess_rows: Vec<AnyElement> = Vec::new();
        if !ess.is_empty() {
            for chunk in ess.chunks(cols) {
                let mut row = div().flex().gap(px(ESS_GAP)).flex_none();
                for id in chunk {
                    if let Some(tab) = self.model.tab(*id).cloned() {
                        row = row.child(self.shell_essential_tile(&tab, tile_w, t, cx));
                    }
                }
                ess_rows.push(row.into_any_element());
            }
        }

        // Scrolling list: Pinned label + tree, divider, Today rows.
        let (sep_dy, sep_hidden, clear_dy) = self.shell_drag_dividers();
        let mut items: Vec<AnyElement> = Vec::new();
        let mut active_ix: Option<usize> = None;
        if !tree.is_empty() {
            items.push(
                div()
                    .h(px(m::SECTION_LABEL_H))
                    .flex_none()
                    .flex()
                    .items_center()
                    .px(px(6.0))
                    .opacity(label_op)
                    .text_size(px(t.label() + 1.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(t.hint)
                    .child("Pinned")
                    .into_any_element(),
            );
            self.shell_pinned_rows(&tree, 0, None, avail, label_op, active, t, &mut items, &mut side_rows, &mut active_ix, cx);
        }
        // The "Pinned" label and the pinned tree.
        let pinned_rows = 0..items.len();
        if has_divider {
            items.push(
                div()
                    .relative()
                    .h(px(1.0))
                    .flex_none()
                    .my(px(8.0))
                    .mx(px(6.0))
                    .top(px(clear_dy))
                    .bg(t.line)
                    .child(organise::probe(&self.drag.sep))
                    .into_any_element(),
            );
        } else {
            // No divider: a zero-height marker (cancelling its gap) tells the drop code where the
            // pinned list ends and today begins.
            let marker = div().relative().h(px(0.0)).flex_none().mt(px(-2.0)).child(organise::probe(&self.drag.sep)).into_any_element();
            if tree.is_empty() {
                items.insert(0, marker);
            } else {
                items.push(marker);
            }
        }
        let today_from = items.len();
        for id in &today {
            let Some(tab) = self.model.tab(*id).cloned() else { continue };
            if active == Some(*id) {
                active_ix = Some(items.len());
            }
            side_rows.push(SideRow { key: DragItem::Tab(*id), depth: 0, parent: None, group: Group::Today });
            items.push(self.shell_tab_row(&tab, 0, avail, label_op, t, cx));
        }
        // A space switch: the space's rows (not the Essentials, in every space) leave and come
        // in one after the other (`space_switch.rs`).
        if let Some(motion) = self.space_motion(cx) {
            let rows: Vec<usize> = pinned_rows.chain(today_from..items.len()).collect();
            let mut taken: Vec<Option<AnyElement>> = std::mem::take(&mut items).into_iter().map(Some).collect();
            for (k, &i) in rows.iter().enumerate() {
                if let Some(el) = taken[i].take() {
                    taken[i] = Some(motion.place(el, k, true));
                }
            }
            items = taken.into_iter().flatten().collect();
        }
        self.drag.rows = side_rows;
        // Keep the active tab in view: once per change of the active tab (never fights the wheel).
        if self.shell_scrolled_to != active {
            if let Some(ix) = active_ix {
                self.list_scroll.scroll_to_item(ix);
            }
            self.shell_scrolled_to = active;
        }
        self.rename_focus(window, cx);

        let list = div()
            .id("shell-tab-list")
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .px(px(PAD))
            .pt(px(4.0))
            .gap(px(2.0))
            .overflow_y_scroll()
            .track_scroll(&self.list_scroll)
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, ev: &gpui::MouseDownEvent, window, cx| this.open_strip_menu(ev.position, window, cx)),
            )
            .children(items);
        // The drop region: the (non-scrolling) area of the list.
        let region = div().relative().flex_1().min_h_0().flex().flex_col().child(organise::probe(&self.drag.geo.region)).child(list);

        let header = self.shell_sidebar_header(geo, t, c, cx);
        // The new tab row follows the essentials; during a drag it moves with the list below
        // the grid (the grid's tail grows and shrinks).
        let new_tab = div().relative().top(px(sep_dy)).px(px(PAD)).flex_none().child(self.shell_new_tab_row(label_op, t, cx));
        let has_ess = !ess_rows.is_empty();
        let grid_probe = has_ess.then(|| organise::probe(&self.drag.geo.grid));
        let ess_block = has_ess.then(|| {
            div()
                .relative()
                .px(px(PAD + ESS_INSET))
                .pt(px(4.0))
                .pb(px(ESS_TAIL))
                .flex()
                .flex_col()
                .flex_none()
                .gap(px(ESS_GAP))
                .children(grid_probe)
                .children(ess_rows)
        });
        let _ = sep_hidden;
        let tools = self.shell_bottom_tools(false, t, cx);
        text_base(t)
            .when_some(self.deal_side_fade(), |d, o| d.opacity(o))
            .w(px(geo.full))
            .h_full()
            .flex()
            .flex_col()
            .children(top)
            .child(header)
            .children(ess_block)
            .child(new_tab)
            .child(region)
            .child(div().opacity(label_op).child(tools))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_space_button_keeps_clear_of_the_window_controls() {
        // A wide sidebar on the left: the button's own cap.
        assert_eq!(space_button_max(300.0, 0.0), SPACE_BTN_MAX);
        // On the right the controls' width is kept: the button and everything beside it fit.
        let reserve = 3.0 * m::CAPTION_W - PAD;
        let w = space_button_max(288.0, reserve);
        assert!(w < SPACE_BTN_MAX);
        assert!(2.0 * PAD + (m::BUTTON + 4.0) + HEADER_DRAG_MIN + reserve + w <= 288.0 + 1e-3);
        // Never narrower than the tile.
        assert_eq!(space_button_max(120.0, reserve), m::BUTTON);
    }

    #[test]
    fn sound_mark_muted_wins_and_playing_needs_a_view() {
        // Nothing to show: silent, or "audible" left over from a view that is gone.
        assert_eq!(SoundMark::of(false, false, true), None);
        assert_eq!(SoundMark::of(false, true, false), None);
        assert_eq!(SoundMark::of(false, false, false), None);
        // Playing sound in a live view.
        assert_eq!(SoundMark::of(false, true, true), Some(SoundMark::Playing));
        // Muted shows whether or not the page plays, with or without a view (a sleeping muted
        // tab stays muted and can be unmuted).
        for (audible, view) in [(false, false), (false, true), (true, false), (true, true)] {
            assert_eq!(SoundMark::of(true, audible, view), Some(SoundMark::Muted));
        }
    }

    #[test]
    fn sound_mark_glyphs_and_actions() {
        assert_eq!((SoundMark::Playing.glyph(), SoundMark::Playing.tip()), ("audio", "Mute tab"));
        assert_eq!((SoundMark::Muted.glyph(), SoundMark::Muted.tip()), ("mute", "Unmute tab"));
        assert!(crate::assets::is_icon("audio") && crate::assets::is_icon("mute"));
    }

    #[test]
    fn essentials_badge_clears_the_favicon_and_stays_in_the_tile() {
        // Tile widths from the narrowest sidebar (180) to the widest (320).
        // Coordinates are inside the tile's 2 px border.
        for w in [38.0_f32, 45.0, 51.0, 60.0, 74.0] {
            let (left, top) = ess_badge_pos(w);
            let inner_w = w - 4.0;
            let icon_right = (inner_w + ESS_ICON) / 2.0;
            // Never past the border; only the narrowest tiles let it touch the favicon's corner.
            assert!(left + m::ICON_SMALL <= inner_w + 1.0, "w {w}: badge leaves the tile");
            let overlap = if w >= 45.0 { 1.0 } else { 4.0 };
            assert!(left >= icon_right - overlap, "w {w}: badge covers the favicon");
            assert!(top >= 0.0 && top + m::ICON_SMALL <= ESS_H - 4.0, "w {w}");
        }
    }

    #[test]
    fn only_discarded_tabs_sleep() {
        for (lc, want) in [
            (Lifecycle::Discarded, true),
            (Lifecycle::Unloaded, false),
            (Lifecycle::Loading, false),
            (Lifecycle::Background, false),
            (Lifecycle::Active, false),
            (Lifecycle::Crashed, false),
        ] {
            assert_eq!(asleep(lc), want, "{lc:?}");
        }
        assert_eq!(icon_tab_tip("Example", false).as_ref(), "Example");
        assert_eq!(icon_tab_tip("Example", true).as_ref(), "Example\nSleeping to save memory. Click to wake.");
    }
}
