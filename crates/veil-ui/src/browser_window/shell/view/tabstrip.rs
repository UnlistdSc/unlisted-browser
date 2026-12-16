//! Renaissance horizontal tab strip (`Layout::Horizontal`): the row above the toolbar that holds
//! the space button, the tabs, the new tab button and the window controls.
//!
//! Tabs are the same data and helpers as the sidebar's rows (`sidebar.rs`: icon, sound and close
//! buttons, sleeping dimming, context menu, middle click) and the drag and drop is the classic
//! strip's (`chrome/organise.rs`, `Mode::Strip`): only what is drawn is new here. Essentials and
//! pinned tabs are compact icons on the left; the other tabs share the rest of the row, shrink to
//! [`TAB_MIN_W`] and then the strip scrolls (wheel, or the two arrow buttons). Every measurement
//! of the strip is a constant in this file's first block, so a restyle touches one place.

use std::time::{Duration, Instant};

use gpui::{
    AnyElement, Bounds, Context, Div, FontWeight, InteractiveElement, IntoElement, MouseButton, ParentElement, Pixels, Stateful,
    StatefulInteractiveElement, Styled, Window, WindowControlArea, canvas, div, point, prelude::*, px,
};
use veil_core::folders::DragItem;
use veil_core::tabs::Tab;
use veil_design::nero as n;
use veil_design::renaissance::metrics as m;

use super::super::tokens::Tokens;
use super::primitives::{Glyph, act, element_id, focusable};
use super::bar::Host;
use super::sidebar::{SLEEP_OPACITY, SLOT, icon_tab_tip, quiet_lists, selected_surface, sleeping, top_light};
use crate::app;
use crate::browser_window::chrome::fit_text;
use crate::browser_window::chrome::organise::{Metrics, Mode};
use crate::browser_window::chrome::sidebar::Group;
use crate::browser_window::chrome::{Colors, frame_fill};
use crate::browser_window::{BrowserWindow, tab_title};
use crate::shortcuts::Cmd;

// ---- measurements (the one place to restyle the strip) -------------------------------------------

/// Height of a tab (centred in the strip row, whose height is the density's `Tokens::geo.strip`).
pub(super) const TAB_H: f32 = n::size::TOP_TAB_H;
/// Width of an unpinned tab's slot at most / at least; between them tabs share the room.
const TAB_MAX_W: f32 = n::size::TOP_TAB_MAX_W;
const TAB_MIN_W: f32 = n::size::TOP_TAB_MIN_W;
/// Space between two neighbouring round Essential / pinned tabs: each slot keeps half of it.
const PIN_GAP: f32 = 6.0;
/// Width of an Essential or pinned tab's slot (a round icon as tall as a tab, and its gap).
const TAB_PIN_W: f32 = TAB_H + PIN_GAP;
/// Space between the visible shapes of two neighbouring tabs: each slot keeps half of it.
const TAB_GAP: f32 = n::size::TAB_GAP;
/// Padding inside a tab (left, right) and between its icon, title, sound mark and close button.
const TAB_PAD_L: f32 = 10.0;
const TAB_PAD_R: f32 = 6.0;
const TAB_INNER_GAP: f32 = 10.0;
/// Space before the first and after the last tab, inside the scrolling area.
const LEAD: f32 = 4.0;
const TAIL: f32 = 4.0;
/// Padding of the row at its left edge, and after the space tile.
const ROW_PAD: f32 = 8.0;
const SPACE_GAP: f32 = 3.0;
/// The new tab and the scroll buttons.
const NEW_W: f32 = m::BUTTON;
const ARROW_W: f32 = 24.0;
/// Room always kept free after the tabs for dragging the window.
const DRAG_MIN: f32 = 32.0;
/// Distance one press on a scroll button moves the strip.
const SCROLL_STEP: f32 = 240.0;
/// Room of the strip before it has been measured (window width minus the other items).
const UNMEASURED_RESERVE: f32 = 3.0 * m::CAPTION_W + 160.0;
/// How long tab widths animate after a tab opens or closes.
const WIDTH_ANIM: Duration = Duration::from_millis(320);
/// Position of the sound mark of a compact tab, from the icon's right edge and the tab's top.
const BADGE_DX: f32 = -3.0;
const BADGE_TOP: f32 = 1.0;

// ---- pure layout ---------------------------------------------------------------------------------

/// How the strip lays its tabs out in `avail` DIP.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Plan {
    /// Width of an unpinned tab's slot.
    pub tab_w: f32,
    /// The tabs do not fit at their minimum width: the strip scrolls.
    pub overflow: bool,
    /// Width of the scrolling area (the tabs when they fit, else what is left for them).
    pub scroll_w: f32,
}

/// Plan for `compact` Essential / pinned tabs and `normal` other tabs in `avail` DIP, the room
/// of the tabs, the scroll buttons, the new tab button and the free drag area.
pub(super) fn plan(avail: f32, compact: usize, normal: usize) -> Plan {
    let fixed = LEAD + TAIL + compact as f32 * TAB_PIN_W;
    let chrome = NEW_W + DRAG_MIN;
    let room = avail - chrome - fixed;
    if normal > 0 {
        let w = room / normal as f32;
        if w >= TAB_MIN_W {
            let tab_w = w.min(TAB_MAX_W);
            return Plan { tab_w, overflow: false, scroll_w: fixed + normal as f32 * tab_w };
        }
    } else if room >= 0.0 {
        return Plan { tab_w: TAB_MAX_W, overflow: false, scroll_w: fixed };
    }
    Plan { tab_w: TAB_MIN_W, overflow: true, scroll_w: (avail - chrome - 2.0 * ARROW_W).max(0.0) }
}

/// Content width of the scrolling area.
pub(super) fn content_w(compact: usize, normal: usize, tab_w: f32) -> f32 {
    LEAD + TAIL + compact as f32 * TAB_PIN_W + normal as f32 * tab_w
}

/// Left edge and width of each slot, in the scrolling area's content space (the first tab starts
/// after [`LEAD`]). Compact tabs come first, as in `BrowserWindow::visible_tabs`.
pub(super) fn slots(compact: usize, normal: usize, tab_w: f32) -> Vec<(f32, f32)> {
    let mut x = LEAD;
    (0..compact + normal)
        .map(|i| {
            let w = if i < compact { TAB_PIN_W } else { tab_w };
            let s = (x, w);
            x += w;
            s
        })
        .collect()
}

/// The scroll distance (>= 0, how far the content moved left) that shows the slot
/// `[left, left + width]` inside a view `view_w` wide of `content_w` content, moving as little as
/// possible from `scrolled` and leaving a little context beside the slot when it moves.
pub(super) fn reveal(scrolled: f32, view_w: f32, content_w: f32, left: f32, width: f32) -> f32 {
    let max = (content_w - view_w).max(0.0);
    let ctx = (view_w - width).clamp(0.0, TAB_PIN_W);
    let mut x = scrolled;
    if left - ctx < x {
        x = left - ctx;
    } else if left + width + ctx > x + view_w {
        x = left + width + ctx - view_w;
    }
    x.clamp(0.0, max)
}

/// Where the strip draws its items (border boxes `[x, y, w, h]`, window space) in a window `vw`
/// wide: what the deal lands its cards on before the strip itself is shown.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Targets {
    pub space: [f32; 4],
    /// The tabs in `visible_tabs` order (compact ones first).
    pub tabs: Vec<[f32; 4]>,
    pub new_tab: [f32; 4],
    /// The plan's tab width and the room it was made for (the strip starts from them).
    pub tab_w: f32,
    pub avail: f32,
}

/// The strip's layout without drawing it: the same rules as [`BrowserWindow::shell_tab_strip`]
/// (row padding, the space tile, the scrolling room between it and the window controls). An
/// overflowing strip is taken as scrolled just enough to show the `active` slot.
pub(super) fn targets(vw: f32, strip_h: f32, compact: usize, normal: usize, active: Option<usize>, space: bool) -> Targets {
    let space_w = if space { m::BUTTON } else { 0.0 };
    let room_x = ROW_PAD + if space { m::BUTTON + SPACE_GAP } else { 0.0 };
    let avail = (vw - room_x - 3.0 * m::CAPTION_W).max(0.0);
    let p = plan(avail, compact, normal);
    let slots = slots(compact, normal, p.tab_w);
    let total = content_w(compact, normal, p.tab_w);
    let arrow = if p.overflow { ARROW_W } else { 0.0 };
    let scrolled = match active.filter(|_| p.overflow).and_then(|i| slots.get(i)) {
        Some(&(left, w)) => reveal(0.0, p.scroll_w, total, left, w),
        None => 0.0,
    };
    let tab_y = (strip_h - TAB_H) / 2.0;
    let button_y = (strip_h - m::BUTTON) / 2.0;
    let tabs = slots
        .iter()
        .enumerate()
        .map(|(i, &(left, w))| {
            let gap = if i < compact { PIN_GAP } else { TAB_GAP };
            [room_x + arrow + left + gap / 2.0 - scrolled, tab_y, w - gap, TAB_H]
        })
        .collect();
    Targets {
        space: [ROW_PAD, button_y, space_w, m::BUTTON],
        tabs,
        new_tab: [room_x + 2.0 * arrow + p.scroll_w, button_y, NEW_W, m::BUTTON],
        tab_w: p.tab_w,
        avail,
    }
}

/// Where a tab dropped with the pointer at `p` (window space, along the strip) goes among the
/// other slots: the number of their centres before it. Same rule as the drag code's.
#[cfg(test)]
pub(super) fn insertion_slot(centers: &[f32], p: f32) -> usize {
    crate::browser_window::chrome::organise::slot_by_centers(centers, p)
}

// ---- view ----------------------------------------------------------------------------------------

impl BrowserWindow {
    /// The metrics the drag code needs for this frame's strip.
    fn shell_drag_metrics_strip(&mut self, strip_h: f32) {
        self.drag.metrics = Metrics { strip_h: TAB_H, strip_pin_w: TAB_PIN_W, strip_slack: (strip_h - TAB_H) / 2.0, ..Metrics::default() };
    }

    /// One tab of the strip. `slot_w`: its slot's width; `compact`: an icon only (Essential,
    /// pinned); `i`: its place in the strip (test probes).
    fn shell_strip_tab(&mut self, tab: &Tab, i: usize, slot_w: f32, compact: bool, t: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        let id = tab.id;
        let key = ("strip-tab", id.0);
        let active = self.model.active_id() == Some(id);
        let hv = self.shell_anim.hover(key);
        let hovered = self.shell_anim.is_hovered(key);
        let sound = self.sound_mark(tab);
        let asleep = sleeping(tab);
        let dim = if asleep { SLEEP_OPACITY } else { 1.0 };
        let title = tab_title(tab);
        let quiet = quiet_lists(cx);
        let weight = if active { FontWeight::MEDIUM } else { FontWeight::NORMAL };
        let (close_left, icons) = {
            let a = &app::settings(cx).appearance;
            (a.tab_close_left, a.tab_icons)
        };
        let gap = if compact { PIN_GAP } else { TAB_GAP };
        let w = slot_w - gap;
        let font = t.row_font();
        let wash = n::overlay::HOVER * if quiet { 0.6 } else { 1.0 };
        let pressed = t.over.opacity(n::overlay::PRESS);
        let raised_pressed = Tokens::mix(t.raised, t.lift, 0.5);

        let mut el = div()
            .id(element_id(key))
            .relative()
            .w(px(w))
            .h(px(TAB_H))
            .flex_none()
            .flex()
            .items_center()
            .text_size(px(font))
            .font_weight(weight)
            .text_color(if active { t.text } else { Tokens::mix(t.muted, t.text, hv) })
            .tooltip(crate::tooltip::tooltip(icon_tab_tip(&title, asleep)));
        if compact {
            // Essentials and pinned tabs: round buttons on the raised black with the top light.
            let round = w / 2.0;
            let badge_left = (w + n::size::ICON) / 2.0 + BADGE_DX;
            el = el
                .rounded(px(round))
                .justify_center()
                .child(div().flex_none().opacity(dim).child(self.shell_tab_icon(tab, n::size::ICON, t, cx)))
                .children(self.shell_sound_badge(tab, badge_left, BADGE_TOP, t));
            el = if active {
                selected_surface(el, t, round)
            } else {
                el.bg(Tokens::mix(t.raised, t.lift, hv)).active(move |s| s.bg(raised_pressed)).child(top_light(t.hi, round, 2.0))
            };
        } else {
            // Border 2 (the focus ring) + padding, then [icon + gap], [sound slot + gap], the
            // close slot.
            let inner = w - 4.0 - (TAB_PAD_L - 2.0) - (TAB_PAD_R - 2.0);
            let text_w = inner
                - SLOT
                - TAB_INNER_GAP
                - if icons { n::size::ICON + TAB_INNER_GAP } else { 0.0 }
                - if sound.is_some() { SLOT + TAB_INNER_GAP } else { 0.0 };
            let shown = fit_text(cx, &title, weight, font, text_w.max(0.0));
            let close = self.shell_tab_close(id, active || hovered, t, cx);
            let (close_l, close_r) = if close_left { (Some(close), None) } else { (None, Some(close)) };
            let sound = sound.map(|mark| div().flex_none().child(self.shell_tab_sound(id, mark, dim, t, cx)));
            let icon = icons.then(|| div().flex_none().opacity(dim).child(self.shell_tab_icon(tab, n::size::ICON, t, cx)));
            el = el
                .rounded(px(t.r_ctl))
                .gap(px(TAB_INNER_GAP))
                .pl(px(TAB_PAD_L - 2.0))
                .pr(px(TAB_PAD_R - 2.0))
                .children(close_l)
                .children(icon)
                .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().opacity(dim).child(shown))
                .children(sound)
                .children(close_r);
            el = if active { selected_surface(el, t, t.r_ctl) } else { el.bg(t.over.opacity(wash * hv)).active(move |s| s.bg(pressed)) };
        }
        // The state is not colour alone: the bar travels under the active tab (`bar.rs`).
        // While the deal plays, its cards stand in for the tabs (and carry the bar); a tab
        // leaving with its space has no bar.
        let dealing = self.deal_live();
        let leaving = !tab.essential && self.space_motion(cx).is_some_and(|m| m.leaving());
        if active && !dealing && !leaving {
            el = el.child(self.bar_probe(id, Host::Strip));
        }
        let el = el.when(dealing, |d| d.opacity(0.0));
        let name = format!("strip-tab-{i}");
        let el = focusable(el, t, act(cx, move |this, window, cx| this.activate_tab_id(id, window, cx)));
        let el = self.shell_hover(el, key, cx);
        let el = self.shell_tab_events(el, id, cx).children(self.probe(name));
        // The slot is what drag and drop measures and moves; the tab inside keeps the gap.
        let slot = div().w(px(slot_w)).h(px(TAB_H)).flex_none().pl(px(gap / 2.0)).child(el);
        self.shell_drag_place(slot, DragItem::Tab(id)).into_any_element()
    }

    /// A scroll button at one end of the strip (only while the strip overflows).
    fn shell_strip_arrow(&mut self, left: bool, enabled: bool, t: &Tokens, cx: &mut Context<Self>) -> Stateful<Div> {
        let (key, glyph, tip) = if left { (("strip-left", 0), "left", "Scroll tabs left") } else { (("strip-right", 0), "right", "Scroll tabs right") };
        let action = act(cx, move |this, _, cx| {
            let max = f32::from(this.tab_scroll.max_offset().width);
            let x = -f32::from(this.tab_scroll.offset().x);
            let to = (if left { x - SCROLL_STEP } else { x + SCROLL_STEP }).clamp(0.0, max);
            this.tab_scroll.set_offset(point(px(-to), px(0.0)));
            cx.notify();
        });
        self.shell_button(key, ARROW_W, enabled, tip, t, move |fg| Glyph::Svg(glyph).element(m::ICON_SMALL, fg), action, cx)
            .children(self.probe(if left { "strip-left" } else { "strip-right" }))
    }

    /// The strip row: space button, tabs, new tab button, drag area, window controls.
    pub(super) fn shell_tab_strip(&mut self, vw: f32, t: &Tokens, c: &Colors, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        self.drag.mode_now = Some(Mode::Strip);
        let strip_h = t.geo.strip;
        self.shell_drag_metrics_strip(strip_h);
        let vis = self.visible_tabs();
        let compact = vis.iter().filter(|(_, g)| *g != Group::Today).count();
        let normal = vis.len() - compact;
        let measured = self.shell.strip_w.get();
        let avail = if measured > 0.0 { measured } else { (vw - UNMEASURED_RESERVE).max(0.0) };
        let mut p = plan(avail, compact, normal);

        // A tab opening or closing makes the widths glide; a window resize follows at once.
        let now = Instant::now();
        if vis.len() != self.strip_n {
            self.strip_n = vis.len();
            self.strip_anim_until = Some(now + WIDTH_ANIM);
        }
        if !p.overflow && normal > 0 && self.strip_anim_until.is_some_and(|until| now < until) {
            let from = if self.last_tab_w > 0.0 { self.last_tab_w } else { p.tab_w };
            p.tab_w = self.shell_anim.value(("strip-w", 0), p.tab_w, from, super::super::motion::Timing::LAYOUT);
            p.scroll_w = content_w(compact, normal, p.tab_w);
        }
        self.last_tab_w = p.tab_w;
        let slots = slots(compact, normal, p.tab_w);
        let total = content_w(compact, normal, p.tab_w);
        self.drag.strip_items = vis.iter().zip(&slots).map(|((id, _), (left, w))| (*id, *left, *w)).collect();

        // The active tab stays in view: once per change of the active tab or of the tab count,
        // and every frame while the widths glide.
        let active = self.model.active_id();
        let active_ix = active.and_then(|a| vis.iter().position(|(id, _)| *id == a));
        let marker = (active, vis.len());
        let gliding = self.strip_anim_until.is_some_and(|until| now < until);
        if p.overflow || self.tab_scroll.offset().x != px(0.0) {
            let scrolled = -f32::from(self.tab_scroll.offset().x);
            let to = match active_ix.filter(|_| p.overflow && (self.shell.strip_revealed != Some(marker) || gliding)) {
                Some(ix) => reveal(scrolled, p.scroll_w, total, slots[ix].0, slots[ix].1),
                None => scrolled.clamp(0.0, (total - p.scroll_w).max(0.0)),
            };
            if (to - scrolled).abs() > 0.01 {
                self.tab_scroll.set_offset(point(px(-to), px(0.0)));
            }
        }
        self.shell.strip_revealed = Some(marker);

        // Looking at a tab marks it read.
        if let Some(ui) = active.and_then(|id| self.tab_ui.get_mut(&id)) {
            ui.unread = false;
        }
        let tabs: Vec<(Tab, bool)> = vis.iter().filter_map(|(id, g)| self.model.tab(*id).cloned().map(|tab| (tab, *g != Group::Today))).collect();
        let mut items: Vec<AnyElement> = Vec::with_capacity(tabs.len() + 2);
        items.push(div().w(px(LEAD)).h(px(TAB_H)).flex_none().into_any_element());
        // A space switch: the space's tabs (not the Essentials, in every space) leave upwards and
        // come in from below, one after the other (`space_switch.rs`).
        let motion = self.space_motion(cx);
        let mut k = 0;
        for (i, (tab, is_compact)) in tabs.iter().enumerate() {
            let w = if *is_compact { TAB_PIN_W } else { p.tab_w };
            let el = self.shell_strip_tab(tab, i, w, *is_compact, t, cx);
            items.push(match motion.filter(|_| !tab.essential) {
                Some(m) => {
                    k += 1;
                    m.place(el, k - 1, false)
                }
                None => el,
            });
        }
        items.push(div().w(px(TAIL)).h(px(TAB_H)).flex_none().into_any_element());

        // As tall as the row: the scroll area clips both axes, and the bar under the active tab
        // sits in the row's bottom margin.
        let scroll = div()
            .id("shell-tab-strip")
            .relative()
            .w(px(p.scroll_w))
            .h(px(strip_h))
            .flex_none()
            .flex()
            .items_center()
            .overflow_x_scroll()
            .track_scroll(&self.tab_scroll)
            .children(items);

        let max = f32::from(self.tab_scroll.max_offset().width);
        let x = -f32::from(self.tab_scroll.offset().x);
        let arrows = p.overflow.then(|| (self.shell_strip_arrow(true, x > 0.5, t, cx), self.shell_strip_arrow(false, x < max - 0.5, t, cx)));
        let (arrow_l, arrow_r) = match arrows {
            Some((l, r)) => (Some(l), Some(r)),
            None => (None, None),
        };
        let new_tab = self
            .shell_icon_button(("strip-new-tab", 0), Glyph::Svg("plus"), true, "New tab  Ctrl+T", t, act(cx, |this, window, cx| this.run(Cmd::NewTab, window, cx)), cx)
            .on_mouse_up(MouseButton::Middle, cx.listener(|this, _, window, cx| this.run(Cmd::NewTab, window, cx)))
            .children(self.probe("strip-new-tab"))
            .when(self.deal_live(), |d| d.opacity(0.0));
        // What is left of the row: draggable, a right click opens the strip menu, a middle click
        // opens a tab.
        let free = div()
            .id("shell-strip-drag")
            .h_full()
            .flex_1()
            .min_w_0()
            .occlude()
            .window_control_area(WindowControlArea::Drag)
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, ev: &gpui::MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.open_strip_menu(ev.position, window, cx);
                }),
            )
            // The matching release must not reach Windows, which would show its system menu.
            .on_mouse_up(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_mouse_up(MouseButton::Middle, cx.listener(|this, _, window, cx| this.run(Cmd::NewTab, window, cx)))
            .children(self.probe("strip-free"));

        let strip_w = self.shell.strip_w.clone();
        let measure = canvas(
            move |bounds: Bounds<Pixels>, window, _| {
                let w = f32::from(bounds.size.width);
                if (strip_w.get() - w).abs() > 0.5 {
                    strip_w.set(w);
                    window.request_animation_frame();
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();
        let room = div()
            .relative()
            .h_full()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .child(measure)
            .children(arrow_l)
            .child(scroll)
            .children(arrow_r)
            .child(new_tab)
            .child(free);

        // The space: its tile alone (the name is in the tooltip and the menu).
        let space = div()
            .relative()
            .flex_none()
            .when(self.shell_space_shown(cx), |d| d.pr(px(SPACE_GAP)))
            .child(self.shell_space_button(true, m::BUTTON, 1.0, t, c, cx))
            .children(self.probe("strip-space"))
            .when(self.deal_live(), |d| d.opacity(0.0));
        let caps = self.shell_captions(window.is_maximized(), strip_h, t, cx);
        frame_fill(div().id("shell-strip").relative().h(px(strip_h)).w_full().flex_none().flex().items_center().pl(px(ROW_PAD)), t.canvas, c)
            .text_size(px(t.body()))
            .text_color(t.text)
            .child(space)
            .child(room)
            .children(caps)
            .children(self.probe("strip-row"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn few_tabs_keep_their_full_width_and_the_strip_does_not_scroll() {
        let p = plan(1400.0, 0, 3);
        assert_eq!(p.tab_w, TAB_MAX_W);
        assert!(!p.overflow);
        assert_eq!(p.scroll_w, LEAD + TAIL + 3.0 * TAB_MAX_W);
    }

    #[test]
    fn tabs_share_the_room_between_max_and_min_width() {
        let avail = 800.0;
        let p = plan(avail, 0, 6);
        assert!(!p.overflow);
        assert!(p.tab_w > TAB_MIN_W && p.tab_w < TAB_MAX_W);
        // The strip, the new tab button and the free drag area exactly fill the row.
        assert!((p.scroll_w + NEW_W + DRAG_MIN - avail).abs() < 0.01);
    }

    #[test]
    fn tabs_stop_shrinking_at_the_minimum_and_the_strip_scrolls() {
        let p = plan(800.0, 0, 30);
        assert!(p.overflow);
        assert_eq!(p.tab_w, TAB_MIN_W);
        // Scroll buttons, new tab button and the drag area are kept; the rest scrolls.
        assert_eq!(p.scroll_w, 800.0 - NEW_W - DRAG_MIN - 2.0 * ARROW_W);
        assert!(content_w(0, 30, p.tab_w) > p.scroll_w);
    }

    #[test]
    fn the_switch_to_scrolling_happens_exactly_at_the_minimum_width() {
        // n tabs just fit at the minimum width; one more does not.
        let n = 7;
        let fit = LEAD + TAIL + n as f32 * TAB_MIN_W + NEW_W + DRAG_MIN;
        assert!(!plan(fit, 0, n).overflow);
        assert!(plan(fit - 0.5, 0, n).overflow);
        assert!(plan(fit, 0, n + 1).overflow);
    }

    #[test]
    fn compact_tabs_take_their_icon_width_before_the_others_share() {
        let p = plan(900.0, 4, 3);
        assert!(!p.overflow);
        let expected = (900.0 - NEW_W - DRAG_MIN - LEAD - TAIL - 4.0 * TAB_PIN_W) / 3.0;
        assert!((p.tab_w - expected.min(TAB_MAX_W)).abs() < 0.01);
        // Only compact tabs: no scrolling until they alone do not fit.
        assert!(!plan(400.0, 4, 0).overflow);
        assert!(plan(100.0, 4, 0).overflow);
    }

    #[test]
    fn tiny_windows_never_ask_for_a_negative_width() {
        let p = plan(10.0, 2, 5);
        assert!(p.overflow);
        assert_eq!(p.scroll_w, 0.0);
    }

    #[test]
    fn slots_are_adjacent_and_compact_tabs_come_first() {
        let s = slots(2, 3, 120.0);
        assert_eq!(s.len(), 5);
        assert_eq!(s[0], (LEAD, TAB_PIN_W));
        assert_eq!(s[1], (LEAD + TAB_PIN_W, TAB_PIN_W));
        assert_eq!(s[2], (LEAD + 2.0 * TAB_PIN_W, 120.0));
        for w in s.windows(2) {
            assert_eq!(w[0].0 + w[0].1, w[1].0, "no hole between slots");
        }
        let last = s.last().unwrap();
        assert_eq!(last.0 + last.1 + TAIL, content_w(2, 3, 120.0));
    }

    #[test]
    fn the_active_tab_is_always_revealed() {
        // 20 tabs of 112 in a 600 wide view.
        let (n, w, view) = (20usize, TAB_MIN_W, 600.0);
        let s = slots(0, n, w);
        let total = content_w(0, n, w);
        for (ix, slot) in s.iter().enumerate() {
            for scrolled in [0.0, 300.0, total - view] {
                let x = reveal(scrolled, view, total, slot.0, slot.1);
                assert!(x >= 0.0 && x <= total - view + 0.01, "inside the content");
                assert!(slot.0 >= x - 0.01 && slot.0 + slot.1 <= x + view + 0.01, "tab {ix} from {scrolled} is visible at {x}");
            }
        }
    }

    #[test]
    fn revealing_moves_as_little_as_possible() {
        let total = content_w(0, 20, TAB_MIN_W);
        // Already visible: no move.
        let s = slots(0, 20, TAB_MIN_W);
        assert_eq!(reveal(0.0, 600.0, total, s[1].0, s[1].1), 0.0);
        // Just past the right edge: moves right by the overshoot plus the context.
        let past = s.iter().position(|(l, w)| l + w > 600.0).unwrap();
        let x = reveal(0.0, 600.0, total, s[past].0, s[past].1);
        assert!(x > 0.0 && x < s[past].0);
        // The first tab at the far end scrolls back to the start.
        assert_eq!(reveal(total - 600.0, 600.0, total, s[0].0, s[0].1), 0.0);
    }

    #[test]
    fn nothing_scrolls_when_everything_fits() {
        assert_eq!(reveal(50.0, 800.0, 500.0, 400.0, 100.0), 0.0);
    }

    #[test]
    fn dragging_across_the_strip_reorders_with_a_gap_at_the_pointer() {
        use crate::browser_window::chrome::organise::strip_layout;
        use veil_core::tabs::TabId;
        let s = slots(0, 4, 120.0);
        let items: Vec<(TabId, f32, f32)> = s.iter().enumerate().map(|(i, (l, w))| (TabId(i as u64 + 1), *l, *w)).collect();
        let dragged = TabId(1);
        // The centres of the other tabs, in the content space.
        let centers: Vec<f32> = items.iter().filter(|i| i.0 != dragged).map(|i| i.1 + i.2 / 2.0).collect();
        // Pointer over the third tab: the gap opens after the second other tab; the ones it
        // passed move left by a slot, the rest stay.
        let slot = insertion_slot(&centers, items[2].1 + 60.0 + 1.0);
        assert_eq!(slot, 2);
        let (offs, gap_left) = strip_layout(&items, dragged, slot, 120.0);
        assert_eq!(offs[&TabId(2)], -120.0);
        assert_eq!(offs[&TabId(3)], -120.0);
        assert_eq!(offs[&TabId(4)], 0.0);
        assert_eq!(gap_left, items[2].1);
        // Back to the start: nothing is displaced and the gap is where the tab was.
        let (offs, gap_left) = strip_layout(&items, dragged, 0, 120.0);
        assert!(offs.values().all(|o| *o == 0.0));
        assert_eq!(gap_left, items[0].1);
        // Past the last tab: the gap closes the strip.
        let slot = insertion_slot(&centers, 10_000.0);
        assert_eq!(slot, 3);
        let (_, gap_left) = strip_layout(&items, dragged, slot, 120.0);
        assert_eq!(gap_left, items[3].1);
    }

    #[test]
    fn insertion_slot_counts_the_centres_before_the_pointer() {
        // Four other tabs, centres at 100, 200, 300, 400.
        let centers = [100.0, 200.0, 300.0, 400.0];
        assert_eq!(insertion_slot(&centers, 50.0), 0);
        assert_eq!(insertion_slot(&centers, 150.0), 1);
        assert_eq!(insertion_slot(&centers, 250.0), 2);
        assert_eq!(insertion_slot(&centers, 999.0), 4);
        // On a centre: not past it yet.
        assert_eq!(insertion_slot(&centers, 200.0), 1);
    }

    #[test]
    fn targets_follow_the_strip_layout() {
        // 1440 wide, 40 px row, one Essential and five tabs: the measured strip of the live check
        // (tabs at 51 + k * 228 with their 2 px border, the plus after the last one).
        let tg = targets(1440.0, 40.0, 1, 5, Some(1), true);
        let room_x = ROW_PAD + m::BUTTON + SPACE_GAP;
        assert_eq!(tg.space, [ROW_PAD, (40.0 - m::BUTTON) / 2.0, m::BUTTON, m::BUTTON]);
        assert_eq!(tg.tabs.len(), 6);
        assert_eq!(tg.tabs[0], [room_x + LEAD + PIN_GAP / 2.0, (40.0 - TAB_H) / 2.0, TAB_H, TAB_H]);
        let near = |a: f32, b: f32| (a - b).abs() < 1e-3;
        for w in tg.tabs[1..].windows(2) {
            assert!(near(w[1][0] - w[0][0], tg.tab_w), "neighbours are one slot apart");
            assert!(near(w[0][2], tg.tab_w - TAB_GAP));
        }
        let last = tg.tabs[5];
        assert!(near(tg.new_tab[0], last[0] - TAB_GAP / 2.0 + tg.tab_w + TAIL));
        // One space only: no tile, the tabs start at the row's padding.
        let one = targets(1440.0, 40.0, 1, 5, Some(1), false);
        assert_eq!(one.tabs[0][0], ROW_PAD + LEAD + PIN_GAP / 2.0);
        // Too many tabs: the strip scrolls to show the active one, which stays on screen.
        let tg = targets(900.0, 40.0, 0, 40, Some(30), true);
        let r = tg.tabs[30];
        assert!(r[0] >= room_x + ARROW_W && r[0] + r[2] <= 900.0 - 3.0 * m::CAPTION_W);
    }
}
