//! Renaissance toolbar (40 px): the arranged tools (D-031; navigation by default), omnibox,
//! more tools (reader and site shield by default), menu and the caption buttons. Shares the
//! canvas surface with the sidebar: no fill of its own beyond `canvas`, no divider.

use gpui::{
    AnyElement, Bounds, Context, Div, InteractiveElement, IntoElement, MouseButton, ParentElement, Pixels, Stateful,
    Styled, Window, WindowControlArea, canvas, div, prelude::*, px,
};
use veil_core::interface::Zone;
use veil_design::nero as n;
use veil_design::renaissance::metrics as m;

use super::super::tokens::Tokens;
use super::primitives::{Glyph, act, element_id};
use crate::address_bar::Skin;
use crate::browser_window::BrowserWindow;
use crate::browser_window::chrome::{CAPTION_ICON, Colors, frame_fill};
use crate::shortcuts::Cmd;

/// Omnibox width cap and floor (Nero: centred between the side clusters, up to 680).
const OMNIBOX_MAX_W: f32 = 680.0;
const OMNIBOX_MIN_W: f32 = 240.0;
/// Gap between the omnibox and the side clusters.
const GAP: f32 = 6.0;
/// Left cluster of the default arrangement: 4 px padding, three 32 px buttons, two 2 px gaps.
#[cfg(test)]
const LEFT_W: f32 = 4.0 + 3.0 * m::BUTTON + 2.0 * 2.0;
/// Right cluster without extras: shield + menu (32 + 2 + 32), 8 px, three caption buttons.
const RIGHT_MIN_W: f32 = 2.0 * m::BUTTON + 2.0 + 8.0 + 3.0 * m::CAPTION_W;

impl BrowserWindow {
    /// Omnibox (left, width) in a toolbar `total` wide whose clusters are `left` and `right`
    /// wide: centred over the page as far as they allow, up to 680 wide; under 240 of
    /// room it keeps 240 and slides left to stay clear of the right cluster.
    pub(super) fn omnibox_span(total: f32, left: f32, right: f32) -> (f32, f32) {
        let l = left + GAP;
        let r = right.max(RIGHT_MIN_W) + GAP;
        let room = (total - l - r).max(0.0);
        if room >= OMNIBOX_MIN_W {
            let w = room.min(OMNIBOX_MAX_W);
            return (((total - w) / 2.0).clamp(l, l + room - w), w);
        }
        let ow = OMNIBOX_MIN_W.min(total.max(0.0));
        ((total - r - ow).clamp(0.0, l), ow)
    }

    /// The toolbar's left cluster (the top row of the sidebar in the single-toolbar layout):
    /// the arranged start tools, back, forward and reload by default.
    pub(super) fn shell_nav_cluster(&mut self, t: &Tokens, cx: &mut Context<Self>) -> Div {
        self.shell_zone(Zone::Start, false, t, cx)
    }

    /// The address field: the existing AddressBar entity (focus, Ctrl+L, suggestions, Enter and
    /// Escape are its own) in its Renaissance skin, with the anchor the dropdown hangs from. It is
    /// the only address field, the new tab page included (PRD redesign, phase 0).
    pub(super) fn shell_omnibox(&mut self, t: &Tokens, cx: &mut Context<Self>) -> Stateful<Div> {
        // No outline for pointer focus (D-027): the field stays a rounded fill. Keyboard focus
        // keeps the ring, so where the focus is stays visible without a mouse.
        let keyboard = crate::focus_visible::keyboard();
        let dark = crate::theme::ThemeExt::theme(&**cx).appearance == veil_design::Appearance::Dark;
        // Quiet: the raised fill with a 1 px hairline at rest, a stronger one under the pointer;
        // while editing the page colour with a 1 px stronger neutral edge, no halo (the keyboard
        // focus ring after keyboard navigation). Other themes keep Nero's well.
        let quiet = t.nero;
        let ring = if keyboard { t.focus } else if quiet { t.over.opacity(n::overlay::FIELD_FOCUS_EDGE) } else { t.accent };
        let ring_w = if keyboard { m::FOCUS_RING } else { 1.0 };
        let skin = Skin {
            height: t.geo.field,
            radius: t.r_field,
            fill: if quiet { t.raised } else { t.well },
            hover_fill: if quiet { t.raised } else { t.well },
            focus_fill: if quiet { t.surface } else { t.well },
            rest_edge: t.over.opacity(n::overlay::FIELD_EDGE),
            hover_edge: t.over.opacity(n::overlay::FIELD_EDGE_HOVER),
            lip: if dark && !quiet { t.over.opacity(0.05) } else { gpui::transparent_black() },
            halo: if quiet { gpui::transparent_black() } else { t.accent.opacity(n::FOCUS_HALO_ALPHA) },
            ring,
            ring_w,
            shadow: 0.0,
            show_path: true,
            text_size: t.address(),
        };
        let engine = cx.global::<crate::app::AppState>().settings.search_engine().name;
        let hint = format!("Search with {engine} or enter address");
        self.address.update(cx, |a, cx| {
            a.set_skin(Some(skin), cx);
            a.set_placeholder_text(&hint, cx);
        });
        let addr_anchor = self.addr_anchor.clone();
        div().id("shell-omnibox").relative().w_full().occlude().child(self.address.clone()).child(
            canvas(move |bounds, _, _| addr_anchor.set(Some(bounds)), |_, _, _, _| {}).absolute().top_0().left_0().size_full(),
        )
    }

    /// The arranged end tools (reader view and site protection by default) and the main menu,
    /// which is not a tool: it is always there.
    pub(super) fn shell_site_and_menu(&mut self, t: &Tokens, cx: &mut Context<Self>) -> Div {
        let tools = self.shell_zone(Zone::End, false, t, cx);
        let menu_anchor = self.menu_anchor.clone();
        let menu = self
            .shell_icon_button(("main-menu", 0), Glyph::Svg("more"), true, "Menu", t, act(cx, |this, window, cx| this.open_main_menu(window, cx)), cx)
            .child(canvas(move |bounds, _, _| menu_anchor.set(Some(bounds)), |_, _, _, _| {}).absolute().top_0().left_0().size_full());
        div().flex().flex_none().items_center().gap(px(2.0)).child(tools).child(menu)
    }

    /// Page-state controls that are only there when they apply: the blocked-permission label,
    /// the zoom indicator, the find bar (existing, real controls) and the private-window label.
    pub(super) fn shell_page_extras(&mut self, t: &Tokens, c: &Colors, cx: &mut Context<Self>) -> Option<Div> {
        let mut out = div().relative().flex_none().flex().items_center();
        let extras = self.extras(c, cx);
        let any = !extras.is_empty() || self.is_private();
        if !extras.is_empty() {
            out = out.child(div().flex().items_center().gap(px(4.0)).mr(px(8.0)).children(extras));
        }
        if self.is_private() {
            out = out.child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .px(px(8.0))
                    .text_size(px(t.small()))
                    .text_color(t.muted)
                    .child(crate::assets::icon("private", 14.0, t.muted))
                    .child("Private"),
            );
        }
        any.then_some(out)
    }

    /// Single toolbar (PRD redesign, phase 3): the rows that lead the sidebar. Top row:
    /// navigation, a drag area and the window controls; second row: the address field (an empty
    /// slot while `editing`: the field is then in the floating command bar), site protection
    /// and the menu.
    pub(super) fn shell_single_top(&mut self, editing: bool, t: &Tokens, window: &Window, cx: &mut Context<Self>) -> Div {
        let nav = self.shell_nav_cluster(t, cx);
        let drag = div().id("shell-single-drag").h_full().flex_1().min_w(px(4.0)).occlude().window_control_area(WindowControlArea::Drag);
        let caps = self.shell_captions(window.is_maximized(), t.geo.toolbar, t, cx);
        let row_a = div().h(px(t.geo.toolbar)).w_full().flex_none().flex().items_center().pl(px(4.0)).child(nav).child(drag).children(caps);
        let field: gpui::AnyElement = if editing {
            div().h(px(m::OMNIBOX_H)).w_full().rounded(px(m::OMNIBOX_RADIUS)).bg(t.surface).into_any_element()
        } else {
            self.shell_omnibox(t, cx).into_any_element()
        };
        let site_menu = self.shell_site_and_menu(t, cx);
        let row_b = div()
            .h(px(m::OMNIBOX_H + 8.0))
            .w_full()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(4.0))
            .pl(px(super::sidebar::PAD))
            .pr(px(4.0))
            .child(div().flex_1().min_w_0().child(field))
            .child(site_menu);
        div().w_full().flex_none().flex().flex_col().text_size(px(t.body())).text_color(t.text).child(row_a).child(row_b)
    }

    /// `width`: the toolbar's own width in DIP (window width minus the sidebar).
    pub(super) fn shell_toolbar(&mut self, width: f32, t: &Tokens, c: &Colors, window: &Window, cx: &mut Context<Self>) -> Div {
        let left_w = self.shell.left_w.clone();
        let nav = self.shell_nav_cluster(t, cx).child(
            canvas(
                move |bounds: Bounds<Pixels>, window, _| {
                    // The cluster plus the row's 4 px padding.
                    let w = f32::from(bounds.size.width) + 4.0;
                    if (left_w.get() - w).abs() > 0.5 {
                        left_w.set(w);
                        window.request_animation_frame();
                    }
                },
                |_, _, _, _| {},
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full(),
        );
        let (omni_x, omni_w) = Self::omnibox_span(width, self.shell.left_w.get(), self.shell.right_w.get());
        let field = self.shell_omnibox(t, cx);
        // The deal fades the toolbar's tools out and back in (never the window controls).
        let fade = self.shell.toolbar_fade;
        let faded = |el: Div| match fade {
            Some((o, dy)) => el.opacity(o).relative().top(px(dy)),
            None => el,
        };
        let wrap = |el: AnyElement| match fade {
            Some(_) => faded(div().flex_none().flex().items_center().child(el)).into_any_element(),
            None => el,
        };
        let (omni_o, omni_dy) = fade.unwrap_or((1.0, 0.0));
        let omnibox = div()
            .absolute()
            .top(px(omni_dy))
            .left(px(omni_x))
            .w(px(omni_w))
            .h_full()
            .flex()
            .items_center()
            .when(fade.is_some(), |d| d.opacity(omni_o))
            .child(field);
        let drag = div().id("shell-toolbar-drag").h_full().flex_1().min_w_0().occlude().window_control_area(WindowControlArea::Drag);
        let site_menu = wrap(self.shell_site_and_menu(t, cx).into_any_element());

        let row = frame_fill(div().relative().h(px(t.geo.toolbar)).w_full().flex_none().flex().items_center().pl(px(4.0)), t.canvas, c)
            .text_size(px(t.body()))
            .text_color(t.text)
            .child(faded(nav))
            .child(drag);
        // Right cluster (measured: the omnibox keeps clear of it).
        let mut right = div().relative().flex_none().flex().items_center();
        if let Some(extras) = self.shell_page_extras(t, c, cx) {
            right = right.child(wrap(extras.into_any_element()));
        }
        let maximized = window.is_maximized();
        let measured = self.shell.right_w.clone();
        // Collapsed rail on the right: the window controls cover its top, so its expand button
        // moves into this row, on the rail's side (the left rail keeps it in its own header).
        let rail_toggle = (self.shell.caption_gap.is_some() && self.rail_shown).then(|| {
            self.shell_icon_button(
                ("sidebar-toggle", 0),
                Glyph::Svg("sidebar"),
                true,
                "Expand sidebar  Ctrl+Shift+S",
                t,
                act(cx, |this, _, cx| this.toggle_sidebar(cx)),
                cx,
            )
        });
        right = right
            .child(site_menu)
            .child(div().w(px(8.0)).flex_none())
            .children(rail_toggle)
            .children(match self.shell.caption_gap {
                // Sidebar on the right: the window controls float above it (see `shell_layout`);
                // here only the room they take over the toolbar is kept.
                Some(gap) => vec![div().w(px(gap)).flex_none().into_any_element()],
                None => self.shell_captions(maximized, t.geo.toolbar, t, cx),
            })
            .child(
                canvas(
                    move |bounds: Bounds<Pixels>, window, _| {
                        let w = f32::from(bounds.size.width);
                        if (measured.get() - w).abs() > 0.5 {
                            measured.set(w);
                            window.request_animation_frame();
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            );
        row.child(right).child(omnibox)
    }

    /// Back / forward: disabled when there is no history entry; right click (or the menu key)
    /// opens the history list; the bounds feed `nav_anchor`.
    pub(super) fn shell_nav_button(&mut self, id: &'static str, back: bool, enabled: bool, t: &Tokens, cx: &mut Context<Self>) -> Stateful<Div> {
        let tip = if back { "Back  Alt+Left" } else { "Forward  Alt+Right" };
        let anchor = self.nav_anchor.clone();
        let idx = usize::from(!back);
        let action = act(cx, move |this, window, cx| {
            // The release that ends a long press must not also navigate.
            if std::mem::take(&mut this.nav_long_fired) {
                return;
            }
            this.run(if back { Cmd::Back } else { Cmd::Forward }, window, cx);
        });
        self.shell_icon_button((id, 0), Glyph::Svg(id), enabled, tip, t, action, cx)
            .child(
                canvas(
                    move |bounds: Bounds<Pixels>, _, _| {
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
            // Long press (350 ms): the same history list. The sequence number makes a timer
            // from an earlier, released press harmless.
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                    this.shell.nav_seq += 1;
                    let seq = this.shell.nav_seq;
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
            // Not `nav_long_fired`: both buttons get this event for one release, and the other
            // button's would swallow the flag the pressed button's click still has to read.
            .on_mouse_up_out(MouseButton::Left, cx.listener(|this, _, _, _| this.nav_press = None))
            .on_key_down(cx.listener(move |this, ev: &gpui::KeyDownEvent, window, cx| {
                let k = &ev.keystroke;
                if k.key == "menu" || (k.key == "f10" && k.modifiers.shift) {
                    cx.stop_propagation();
                    let pos = window.mouse_position();
                    this.request_history_menu(back, pos, cx);
                }
            }))
    }

    /// Minimise, maximise / restore and close.
    pub(super) fn shell_captions(&mut self, maximized: bool, h: f32, t: &Tokens, cx: &mut Context<Self>) -> Vec<gpui::AnyElement> {
        vec![
            self.shell_caption(0, "win-min", WindowControlArea::Min, h, t, cx).into_any_element(),
            self.shell_caption(1, if maximized { "win-restore" } else { "win-max" }, WindowControlArea::Max, h, t, cx).into_any_element(),
            self.shell_caption(2, "win-close", WindowControlArea::Close, h, t, cx).into_any_element(),
        ]
    }

    /// Native caption button (46 x the row height, icon from the embedded set). Close turns red on hover.
    fn shell_caption(&mut self, idx: u64, glyph: &'static str, area: WindowControlArea, h: f32, t: &Tokens, cx: &mut Context<Self>) -> Stateful<Div> {
        let key = ("caption", idx);
        let hv = self.shell_anim.hover(key);
        let close = area == WindowControlArea::Close;
        let fill = if close { gpui::rgb(0xC42B1C).into() } else { t.over.opacity(n::overlay::PRESS) };
        let fg = Tokens::mix(t.muted, if close { gpui::white() } else { t.text }, hv);
        let el = div()
            .id(element_id(key))
            .w(px(m::CAPTION_W))
            .h(px(h))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .when(hv > 0.001, |d| d.bg(fill.opacity(hv)))
            // `occlude`: without it the focus-tracking root treats the click as handled and GPUI
            // skips the native minimise / maximise / close handling.
            .occlude()
            .window_control_area(area)
            .child(crate::assets::icon(glyph, CAPTION_ICON, fg));
        self.shell_hover(el, key, cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn omnibox_is_centred_over_the_page_and_caps_its_width() {
        // 1920 wide window, 256 sidebar: the full 680, on the same middle as the page under it.
        let total = 1664.0;
        let (x, w) = BrowserWindow::omnibox_span(total, LEFT_W, RIGHT_MIN_W);
        assert_eq!(w, OMNIBOX_MAX_W);
        assert!((x + w / 2.0 - total / 2.0).abs() < 0.01);
        // With less room it gives way to the wider cluster, then shrinks.
        let total = 1000.0;
        let (x, w) = BrowserWindow::omnibox_span(total, LEFT_W, RIGHT_MIN_W);
        assert!((x + w - (total - RIGHT_MIN_W - GAP)).abs() < 0.01 && x >= LEFT_W + GAP);
    }

    #[test]
    fn omnibox_shrinks_to_keep_clear_of_the_clusters() {
        // 1100 wide window: less than 680 of room, the field takes what is there.
        let total = 1100.0 - 256.0;
        let (x, w) = BrowserWindow::omnibox_span(total, LEFT_W, RIGHT_MIN_W);
        assert!((OMNIBOX_MIN_W..OMNIBOX_MAX_W).contains(&w));
        assert_eq!(x, LEFT_W + GAP);
        assert!((x + w - (total - RIGHT_MIN_W - GAP)).abs() < 0.01);
    }

    #[test]
    fn omnibox_keeps_its_floor_and_slides_left_of_the_right_cluster() {
        let (x, w) = BrowserWindow::omnibox_span(560.0, LEFT_W, RIGHT_MIN_W);
        assert_eq!(w, OMNIBOX_MIN_W);
        assert!((0.0..=LEFT_W + GAP).contains(&x));
        assert!(x + w <= 560.0 - RIGHT_MIN_W - GAP + 0.01 || x == 0.0);
    }
}
