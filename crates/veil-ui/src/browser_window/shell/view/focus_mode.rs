//! Compact mode and focus mode of the Renaissance shell (PRD redesign, phase 3).
//!
//! Compact mode (`appearance.auto_hide`, Ctrl+Alt+C; `Auto` = on displays up to 1366 DIP)
//! takes the sidebar, or the sidebar and the toolbar, out of the layout. Focus mode
//! (Ctrl+Shift+F) is the same "sidebar and toolbar" state for this window until Escape. Both run
//! on the classic chrome's compact machine (`chrome::organise`): the pointer resting on a hot
//! edge for `reveal_delay_ms` slides the part in as an overlay over the page, it retreats a
//! moment after the pointer leaves, and the visible overlay is reported to the engine as the
//! `Reveal` occluder so clicks reach it. The page rect never changes while a part slides.

use gpui::{
    AnyElement, Bounds, Context, Div, InteractiveElement, IntoElement, ParentElement, Styled, Window, WindowControlArea, div,
    prelude::*, px,
};

use super::super::tokens::Tokens;
use super::Geo;
use crate::browser_window::chrome::organise::{self, CompactFrame, Part};
use crate::browser_window::chrome::{Colors, frame_fill, physical_rect};
use crate::browser_window::{BrowserWindow, Occluder};

impl BrowserWindow {
    /// The layout with the sidebar out of it (`fr.side_hidden`), and the toolbar too when
    /// `fr.band_hidden`. `full`: width of the revealed sidebar. `horizontal`: horizontal tabs,
    /// there is no sidebar to reveal and the revealed top is the tab strip and the toolbar.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn shell_compact_layout(
        &mut self,
        root: Div,
        viewport: Div,
        fr: CompactFrame,
        inset: f32,
        full: f32,
        horizontal: bool,
        t: &Tokens,
        c: &Colors,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let vw = f32::from(window.viewport_size().width);
        let vh = f32::from(window.viewport_size().height);
        let right = self.sidebar_right;
        // A hidden part's edge is a hot strip even when the page has no gutters (compact page).
        let gutter = inset.max(organise::HOT);

        // The frame around the card is the drag area; the strips on hidden parts' edges also
        // report the pointer to the compact machine.
        let frame = |id: &'static str| frame_fill(div().id(id).flex_none(), t.canvas, c).occlude().window_control_area(WindowControlArea::Drag);
        let side_edge = frame("compact-side-edge")
            .w(px(gutter))
            .h_full()
            .when(!horizontal, |d| d.on_hover(cx.listener(|this, h: &bool, _, cx| this.compact_hot(Part::Side, *h, cx))));
        let far_edge = frame("compact-far-edge").w(px(inset)).h_full();
        let (left_piece, right_piece) = if right { (far_edge, side_edge) } else { (side_edge, far_edge) };
        let card_row = div().flex_1().min_h_0().flex().child(left_piece).child(viewport).child(right_piece);
        let top: AnyElement = if fr.band_hidden {
            frame("compact-top-edge")
                .h(px(gutter))
                .w_full()
                .on_hover(cx.listener(|this, h: &bool, _, cx| this.compact_hot(Part::Top, *h, cx)))
                .into_any_element()
        } else {
            self.shell_toolbar(vw, t, c, window, cx).into_any_element()
        };
        let bottom = frame("compact-bottom").h(px(inset)).w_full();
        let mut root = root.child(div().size_full().flex().flex_col().child(top).child(card_row).child(bottom));
        // The ink loading bar still runs on the card's top edge (PRD phase 4).
        let card = super::signature::Card {
            left: if right { inset } else { gutter },
            top: if fr.band_hidden { gutter } else { t.geo.toolbar },
            right: if right { vw - gutter } else { vw - inset },
            bottom: vh - inset,
            radius: 0.0,
        };
        if let Some(ink) = self.shell_ink(card, t, cx) {
            root = root.child(ink);
        }
        if let Some(turn) = self.shell_page_turn(card, vw, vh, t, cx) {
            root = root.child(turn);
        }

        // Toolbar overlay: slides down from the top edge.
        let top_h = if horizontal { t.geo.strip + t.geo.toolbar } else { t.geo.toolbar };
        if fr.band_hidden && fr.top_live {
            let strip = horizontal.then(|| self.shell_tab_strip(vw, t, c, window, cx));
            let bar = self.shell_toolbar(vw, t, c, window, cx);
            let overlay = div()
                .id("compact-top-overlay")
                .absolute()
                .left_0()
                .top(px(-(1.0 - fr.top_p) * (top_h + 1.0)))
                .w_full()
                .flex()
                .flex_col()
                .occlude()
                .on_hover(cx.listener(|this, h: &bool, _, cx| this.compact_over(Part::Top, *h, cx)))
                .children(strip)
                .child(bar)
                .child(div().h(px(1.0)).w_full().flex_none().bg(t.divider));
            root = root.child(overlay);
        }

        // Sidebar overlay: a floating panel that slides in from its edge, under the toolbar row
        // when there is one.
        let side_top = if fr.band_hidden { 0.0 } else { t.geo.toolbar } + t.geo.inset;
        let shift = (1.0 - fr.side_p) * (full + t.geo.inset);
        let near = t.geo.inset - shift;
        if fr.side_live && !horizontal {
            let geo = Geo { width: full, full, rail: false, label_op: 1.0 };
            let content = self.shell_sidebar_content(&geo, None, t, c, window, cx);
            let panel = crate::browser_window::chrome::float_frame(div().id("compact-side-overlay"), c, veil_design::radius::PANEL)
                .bg(t.canvas)
                .absolute()
                .top(px(side_top))
                .bottom(px(t.geo.inset))
                .w(px(full))
                .when(!right, |d| d.left(px(near)))
                .when(right, |d| d.right(px(near)))
                .overflow_hidden()
                .occlude()
                .on_hover(cx.listener(|this, h: &bool, _, cx| this.compact_over(Part::Side, *h, cx)))
                .child(content);
            root = root.child(panel);
        }
        root = root.child(self.shell_bar(t, cx));

        // The hole in the page: the visible part of the wanted overlay (never larger than what
        // is painted; nothing while a part retreats).
        let hole = match self.compact.want {
            Some(Part::Side) if fr.side_hidden && !horizontal => {
                let w = (full + near.min(0.0)).max(0.0);
                let x = if right { vw - near.max(0.0) - w } else { near.max(0.0) };
                Some(Bounds::new(gpui::point(px(x), px(side_top)), gpui::size(px(w), px((vh - side_top - t.geo.inset).max(0.0)))))
            }
            Some(Part::Top) if fr.band_hidden => {
                Some(Bounds::new(gpui::point(px(0.0), px(0.0)), gpui::size(px(vw), px(top_h * fr.top_p))))
            }
            _ => None,
        };
        self.set_occluder(Occluder::Reveal, hole.map(|b| physical_rect(b, window)));
        root
    }

    /// Escape, last in the chain (nothing else open): leaves focus mode. Returns whether it did.
    pub(in crate::browser_window) fn shell_escape(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) -> bool {
        // The new tab page's engine menu, then its Customize dialog (D-035).
        let ntp = matches!(self.page(), crate::browser_window::Page::NewTab);
        if ntp && self.ntp_engine_menu {
            self.ntp_engine_menu = false;
            cx.notify();
            return true;
        }
        if ntp && self.ntp_dialog.is_some() {
            self.ntp_dialog_close(cx);
            return true;
        }
        if self.customizing() {
            // Escape keeps the changes (they are already applied), like Save.
            self.customize_close(true, window, cx);
            return true;
        }
        if !super::super::enabled() || !self.shell.focus_mode {
            return false;
        }
        self.shell.focus_mode = false;
        self.compact_hide_now(cx);
        self.set_occluder(Occluder::Reveal, None);
        cx.notify();
        true
    }
}
