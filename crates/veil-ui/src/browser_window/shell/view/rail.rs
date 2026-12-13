//! Renaissance compact rail (Nero, 60 px): space tile, new tab, one favicon button per tab
//! (round Essentials, then pinned and today), bottom tools. Every button has a tooltip with the full title.

use gpui::{
    AnyElement, Context, Div, InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement, Styled, WindowControlArea,
    div, prelude::*, px,
};
use veil_design::nero as n;
use veil_design::renaissance::metrics as m;

use super::super::tokens::Tokens;
use super::primitives::{Glyph, act, element_id, focusable, text_base};
use super::Geo;
use crate::browser_window::chrome::organise::{self, Mode};
use veil_core::folders::DragItem;
use crate::browser_window::chrome::Colors;
use crate::browser_window::{BrowserWindow, chrome::sidebar::Group, tab_title};
use crate::shortcuts::Cmd;

impl BrowserWindow {
    /// One rail item (Nero): a 40 x 36 favicon button, or a round one on the raised black for
    /// an Essential; the active one is the lifted surface with the bar beside it.
    fn shell_rail_item(&mut self, id: veil_core::tabs::TabId, essential: bool, t: &Tokens, cx: &mut Context<Self>) -> Option<AnyElement> {
        let tab = self.model.tab(id).cloned()?;
        let key = ("rail-tab", id.0);
        let active = self.model.active_id() == Some(id);
        let hv = self.shell_anim.hover(key);
        let asleep = super::sidebar::sleeping(&tab);
        let h = n::size::RAIL_ITEM_H;
        let (w, radius) = if essential { (h, h / 2.0) } else { (n::size::RAIL_ITEM_W, t.r_ctl) };
        let icon = div()
            .flex_none()
            .opacity(if asleep { super::sidebar::SLEEP_OPACITY } else { 1.0 })
            .child(self.shell_tab_icon(&tab, n::size::ICON, t, cx));
        let mut btn = div()
            .id(element_id(key))
            .relative()
            .w(px(w))
            .h(px(h))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(radius))
            .tooltip(crate::tooltip::tooltip(super::sidebar::icon_tab_tip(&tab_title(&tab), asleep)))
            .child(icon);
        btn = if active {
            super::sidebar::selected_surface(btn, t, radius).child(self.bar_probe(id, super::bar::Host::Rail))
        } else if essential {
            let pressed = Tokens::mix(t.raised, t.lift, 0.5);
            btn.bg(Tokens::mix(t.raised, t.lift, hv)).active(move |s| s.bg(pressed)).child(super::sidebar::top_light(t.hi, radius, 2.0))
        } else {
            let pressed = t.over.opacity(n::overlay::PRESS);
            btn.bg(t.over.opacity(n::overlay::HOVER * hv)).active(move |s| s.bg(pressed))
        };
        let btn = focusable(btn, t, act(cx, move |this, window, cx| this.activate_tab_id(id, window, cx)));
        let btn = self.shell_hover(btn, key, cx);
        let btn = self.shell_tab_events(btn, id, cx);
        let item = div()
            .relative()
            .w_full()
            .h(px(h))
            .flex_none()
            .flex()
            .justify_center()
            .child(btn)
            // In the margin beside the button's top-right corner, clear of the favicon.
            .children(self.shell_sound_badge(&tab, (m::RAIL_W + n::size::ICON) / 2.0 + 1.0, (h - n::size::ICON) / 2.0 - 5.0, t));
        Some(self.shell_drag_place(item, DragItem::Tab(id)).into_any_element())
    }

    pub(super) fn shell_rail_content(&mut self, geo: &Geo, t: &Tokens, c: &Colors, cx: &mut Context<Self>) -> AnyElement {
        let _ = geo;
        self.drag.mode_now = Some(Mode::Rail);
        self.shell_drag_metrics_rail();
        let active = self.model.active_id();
        let ids: Vec<(veil_core::tabs::TabId, Group)> = self.visible_tabs();
        let mut items: Vec<AnyElement> = Vec::new();
        let mut active_ix = None;
        let mut last = None;
        for (id, group) in ids {
            // A hairline between sections, as in the standard sidebar.
            if last.is_some_and(|g| g != group) {
                items.push(div().w(px(n::size::RAIL_ITEM_W - 8.0)).h(px(1.0)).flex_none().my(px(4.0)).bg(t.line).into_any_element());
            }
            last = Some(group);
            if Some(id) == active {
                active_ix = Some(items.len());
            }
            if let Some(it) = self.shell_rail_item(id, group == Group::Essential, t, cx) {
                items.push(it);
            }
        }
        if self.shell_scrolled_to != active {
            if let Some(ix) = active_ix {
                self.list_scroll.scroll_to_item(ix);
            }
            self.shell_scrolled_to = active;
        }
        let toggle = self.shell_icon_button(
            ("sidebar-toggle", 0),
            Glyph::Svg("sidebar"),
            true,
            "Expand sidebar  Ctrl+Shift+S",
            t,
            act(cx, |this, _, cx| this.toggle_sidebar(cx)),
            cx,
        );
        // Header (40 px): the expand button between two drag areas.
        let drag = |id: &'static str| div().id(id).h_full().flex_1().min_w_0().occlude().window_control_area(WindowControlArea::Drag);
        let header = div().h(px(t.geo.toolbar)).w_full().flex_none().flex().items_center().child(drag("shell-rail-drag-l")).child(toggle).child(drag("shell-rail-drag-r"));
        let space = self.shell_space_button(true, m::BUTTON, 1.0, t, c, cx);
        let new_tab = self.shell_icon_button(("rail-new-tab", 0), Glyph::Svg("plus"), true, "New tab  Ctrl+T", t, act(cx, |this, window, cx| this.run(Cmd::NewTab, window, cx)), cx);
        let list = div()
            .id("shell-rail-list")
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(n::size::RAIL_GAP))
            .pt(px(4.0))
            .overflow_y_scroll()
            .track_scroll(&self.list_scroll)
            .on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(|this, ev: &gpui::MouseDownEvent, window, cx| this.open_strip_menu(ev.position, window, cx)),
            )
            .children(items);
        let tools = self.shell_bottom_tools(true, t, cx);
        let top: Div = div().w_full().flex_none().flex().flex_col().items_center().gap(px(n::size::RAIL_GAP)).pb(px(n::size::RAIL_GAP)).child(space).child(new_tab);
        text_base(t)
            .relative()
            .w(px(m::RAIL_W))
            .h_full()
            .flex()
            .flex_col()
            .child(organise::probe(&self.drag.geo.region))
            // On the right the expand button lives in the toolbar row (the window controls cover
            // the rail's top), so the rail starts with the space button under them.
            .when(!self.sidebar_right, |d| d.child(header))
            .child(top)
            .child(list)
            .child(tools)
            .into_any_element()
    }
}
