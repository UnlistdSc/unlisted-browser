//! Renaissance shell layout: sidebar / rail, toolbar, page card (Phase 1, docs/renaissance/DESIGN.md).
//!
//! One frame surface around one page card. The window is
//! `[sidebar | [toolbar / card + 6 px right inset / 6 px bottom inset]]` (mirrored with
//! `appearance.sidebar_right`); the sidebar and the toolbar are the same surface (no divider).
//! The card's viewport stays unpainted (the engine's child window shows through); its four outer
//! corners are masks in the frame colour. The frame is the theme's canvas, or the frame tint
//! (Phase 6) painted into every frame piece.

mod bar;
mod customize;
mod deal;
mod drag;
mod focus_mode;
mod ntp;
mod ntp_clock;
mod ntp_favorites;
mod ntp_customize;
mod ntp_photos;
mod primitives;
mod rail;
mod sidebar;
mod signature;
mod space_switch;
mod tabstrip;
mod toolbar;

use gpui::{
    Context, Div, InteractiveElement, IntoElement, MouseButton, ParentElement, Styled, Window, WindowControlArea, canvas, div,
    prelude::*, px,
};
use veil_core::settings::{AutoHide, Layout};
use veil_design::renaissance::metrics as m;

use super::motion::Timing;
use super::tokens::Tokens;
use crate::app;
use crate::browser_window::chrome::{Colors, corner_mask, frame_fill};
use crate::browser_window::{BrowserWindow, Page};

/// `appearance.sidebar_width` before Nero (never changed by the user): the density's width applies.
const OLD_DEFAULT_SIDEBAR_W: u16 = 208;
/// Widest sidebar `appearance.sidebar_width` can ask for.
const SIDEBAR_CAP: f32 = 420.0;
/// Widest floating address bar (single toolbar, while editing).
const COMMAND_MAX_W: f32 = 720.0;

/// Sidebar geometry of one frame.
pub(super) struct Geo {
    /// Animated container width.
    pub width: f32,
    /// Width of the expanded sidebar (the content is laid out at this width and clipped).
    pub full: f32,
    /// The rail is what is on screen (collapsed and the motion has reached the rail width).
    pub rail: bool,
    /// 0..1 opacity of labels: out during the first 60 % of a collapse, in during the last 40 % of an expand.
    pub label_op: f32,
}

impl BrowserWindow {
    /// Width of the expanded sidebar: this window's drag (180-320, not persisted; while the
    /// interface editor is open the drag is the setting's own 200-420), else the
    /// `appearance.sidebar_width` setting. A sidebar that shares its top row with the window
    /// controls (on the right, or holding the single toolbar: `min`) keeps room for them.
    fn shell_full_width(&self, default_w: f32, min: f32) -> f32 {
        let (lo, hi) = if self.customizing() { customize::WIDTH_RANGE } else { (m::SIDEBAR_MIN, m::SIDEBAR_MAX) };
        let w = self.sidebar_user_w.map_or(default_w.clamp(m::SIDEBAR_MIN, SIDEBAR_CAP), |w| w.clamp(lo, hi));
        let w = if self.sidebar_right { w.max(m::SIDEBAR_MIN_RIGHT) } else { w };
        w.max(min)
    }

    /// Animated sidebar width plus the page-rect freeze (D-R5): while the width moves, the engine
    /// view is not resized. Collapsing: it takes its final rect at once (the shrinking sidebar is
    /// drawn over it); expanding or dragging: it keeps its rect until the motion ends, then
    /// resizes once.
    fn shell_geometry(&mut self, default_w: f32, min: f32) -> Geo {
        let full = self.shell_full_width(default_w, min);
        let collapsed = self.sidebar_collapsed;
        let target = if collapsed { m::RAIL_W } else { full };
        let dragging = self.sidebar_drag;
        // While dragging the width follows the pointer exactly (no value declared: it restarts
        // at the target afterwards).
        let width = if dragging { full } else { self.shell_anim.value(("sidebar-w", 0), target, target, Timing::LAYOUT) };
        let animating = !dragging && (width - target).abs() > 0.05;
        let p = ((width - m::RAIL_W) / (full - m::RAIL_W).max(1.0)).clamp(0.0, 1.0);
        let rail = collapsed && width <= m::RAIL_W + 0.5;
        let label_op = if rail {
            0.0
        } else if collapsed {
            ((p - 0.4) / 0.6).clamp(0.0, 1.0)
        } else {
            ((p - 0.6) / 0.4).clamp(0.0, 1.0)
        };
        self.viewport_frozen.set(animating || dragging);
        self.viewport_lead.set(if collapsed && animating { (width - m::RAIL_W).max(0.0) } else { 0.0 });
        self.viewport_lead_right.set(self.sidebar_right);
        self.rail_shown = rail;
        Geo { width, full, rail, label_op }
    }

    /// Adds the shell's layout to `root` (key context, actions and window-level listeners are
    /// already on it; overlays are appended after this by the shared render path).
    pub(in crate::browser_window) fn shell_layout(
        &mut self,
        root: Div,
        page: &Page,
        c: &Colors,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        // Colours of this frame: the (space) theme with the frame tint folded in. Menus and
        // popovers keep `c.rt`, the untinted tokens.
        let mut t = c.rt.with_nero(&app::settings(cx).nero);
        let spec = c.tint.as_ref().map(|(_, spec)| spec.clone());
        if let Some(spec) = &spec {
            t = t.on_tint(spec);
        }
        self.shell.tokens = Some(t);
        if t.nero && t.glow_on {
            // The light and grain image follows the accent's glow (made once per accent).
            super::light::ensure(c.rt.accent, cx);
        }
        self.bar_begin_frame();
        #[cfg(feature = "ui-test-hooks")]
        self.shell.probes.borrow_mut().clear();
        let (right_side, default_w) = {
            let a = &app::settings(cx).appearance;
            (a.sidebar_right, if a.sidebar_width == OLD_DEFAULT_SIDEBAR_W { t.geo.sidebar } else { f32::from(a.sidebar_width) })
        };
        // Side <-> top tabs: while the deal plays, the chrome under its cards is the side the
        // progress is on (`deal.rs`).
        let deal = self.deal_frame(window, cx);
        let layout = deal.layout(app::settings(cx).layout);
        let dealing = match deal {
            deal::DealFrame::Live(p) => Some(p),
            _ => None,
        };
        // Horizontal tabs: no sidebar (the tab strip is above the toolbar).
        let horizontal = layout == Layout::Horizontal;
        let right_side = right_side && !horizontal;
        self.sidebar_right = right_side;
        // Compact mode: the page fills its space edge to edge (no gutters, square corners).
        // `c.page_radius`: the Nero "Corners" setting, or an explicit page shape (see `chrome.rs`).
        let (inset, radius) = if c.compact { (0.0, 0.0) } else { (t.geo.inset, c.page_radius) };
        let viewport = self.viewport_element(page, window, c, cx);
        if self.page_fullscreen {
            // Page only; the sidebar motion state is reset so leaving fullscreen starts clean.
            self.viewport_frozen.set(false);
            self.viewport_lead.set(0.0);
            self.set_occluder(crate::browser_window::Occluder::Customize, None);
            let viewport = self.viewport_with_devtools(viewport, window, c, cx);
            return root.child(viewport);
        }
        // Page card: the unpainted viewport with frame-coloured corner masks (page radius).
        let masks: Vec<_> = if radius > 0.5 {
            (0..4u8).map(|i| corner_mask(i, t.canvas, radius, spec.clone()).into_any_element()).collect()
        } else {
            Vec::new()
        };
        // Compact mode (auto-hide, `appearance.auto_hide`) and focus mode (Ctrl+Shift+F, as
        // "hide everything") run on the classic chrome's compact machine: hot edges, dwell,
        // reveal, hide grace and occlusion are one implementation (PRD redesign, phase 3).
        // The interface editor shows everything it arranges.
        let mode = if self.customizing() {
            AutoHide::Off
        } else if self.shell.focus_mode {
            AutoHide::All
        } else {
            self.auto_hide
        };
        // Horizontal tabs have no sidebar to hide: only "hide everything" (focus mode, page only)
        // applies, and it hides the strip and the toolbar.
        let mode = if horizontal && mode != AutoHide::All { AutoHide::Off } else { mode };
        let fr = self.compact_frame(Layout::Vertical, mode, window, cx);
        self.compact_tick(cx);
        if horizontal {
            // No sidebar motion: the page rect is final.
            self.viewport_frozen.set(false);
            self.viewport_lead.set(0.0);
            self.rail_shown = false;
            let viewport = self.viewport_with_devtools(viewport.children(masks), window, c, cx);
            return self.shell_horizontal_layout(root, viewport, fr, inset, radius, dealing, &t, c, window, cx);
        }
        let single = layout == Layout::Single && !self.sidebar_collapsed && !fr.side_hidden;
        if fr.side_hidden {
            // No sidebar motion while it is out of the layout: the page rect is final.
            self.viewport_frozen.set(false);
            self.viewport_lead.set(0.0);
            self.rail_shown = false;
            self.shell.caption_gap = None;
            self.shell.command_open = false;
            self.set_occluder(crate::browser_window::Occluder::Command, None);
            self.set_occluder(crate::browser_window::Occluder::Customize, None);
            let viewport = self.viewport_with_devtools(viewport.children(masks), window, c, cx);
            let full = self.shell_full_width(default_w, 0.0);
            return self.shell_compact_layout(root, viewport, fr, inset, full, false, &t, c, window, cx);
        }
        let single_min = if single { Self::single_min_width(cx) } else { 0.0 };
        let geo = self.shell_geometry(default_w, single_min);
        let viewport = self.viewport_with_devtools(viewport.children(masks), window, c, cx);
        let vw = f32::from(window.viewport_size().width);
        let vh = f32::from(window.viewport_size().height);

        // Sidebar on the right: the window controls float above it (they stay top-right) and the
        // toolbar keeps clear of the part of them that reaches over it. The single toolbar
        // carries them in the sidebar's top row instead.
        let caption_w = 3.0 * m::CAPTION_W;
        self.shell.caption_gap = (right_side && !single).then(|| (caption_w - geo.width).max(0.0));
        let side_gutter = || frame_fill(div().w(px(inset)).h_full().flex_none(), t.canvas, c);
        let mut card_row = div().flex_1().min_h_0().flex();
        if inset > 0.0 && right_side {
            card_row = card_row.child(side_gutter());
        }
        card_row = card_row.child(viewport);
        if inset > 0.0 && !right_side {
            card_row = card_row.child(side_gutter());
        }
        let mut column = div().flex_1().min_w_0().h_full().flex().flex_col();
        let mut card_top = t.geo.toolbar;
        if single {
            // Single toolbar: no toolbar row; the page card starts under the frame inset. Page
            // state controls that need room (find bar, zoom, blocked permissions) get a strip of
            // their own above the card while they apply.
            let strip = self.shell_page_extras(&t, c, cx).map(|extras| {
                let drag = div().id("shell-extras-drag").h_full().flex_1().min_w_0().occlude().window_control_area(WindowControlArea::Drag);
                frame_fill(div().h(px(t.geo.toolbar)).w_full().flex_none().flex().items_center().px(px(4.0)), t.canvas, c)
                    .text_size(px(t.body()))
                    .text_color(t.text)
                    .child(drag)
                    .child(extras)
            });
            if strip.is_none() {
                card_top = inset.max(1.0);
            }
            let top_gap = strip.is_none().then(|| {
                frame_fill(div().id("shell-top-inset").h(px(inset.max(1.0))).w_full().flex_none(), t.canvas, c)
                    .occlude()
                    .window_control_area(WindowControlArea::Drag)
            });
            column = column.children(strip).children(top_gap).child(card_row);
        } else {
            let toolbar = self.shell_toolbar((vw - geo.width).max(0.0), &t, c, window, cx);
            column = column.child(toolbar).child(card_row);
        }
        if inset > 0.0 {
            column = column.child(frame_fill(div().h(px(inset)).w_full().flex_none(), t.canvas, c));
        }

        // The single toolbar's rows lead the sidebar; while the address bar is being edited it
        // leaves its slot for the floating command bar (the same entity, never a second field).
        let editing = single && self.addr_focused;
        let top = single.then(|| self.shell_single_top(editing, &t, window, cx).into_any_element());
        let content = if geo.rail { self.shell_rail_content(&geo, &t, c, cx) } else { self.shell_sidebar_content(&geo, top, &t, c, window, cx) };
        let mut sidebar = frame_fill(div().id("shell-sidebar").relative().h_full().flex_none().w(px(geo.width)).overflow_hidden(), t.canvas, c);
        if right_side && geo.rail {
            // Mirrored rail: the window controls are wider than the rail, so its header sits under
            // a drag strip that continues the toolbar row.
            let band = div().id("shell-sidebar-band").h(px(t.geo.toolbar)).w_full().flex_none().occlude().window_control_area(WindowControlArea::Drag);
            let anchored = div().absolute().top_0().right_0().bottom_0().w(px(m::RAIL_W)).child(content);
            sidebar = sidebar.flex().flex_col().child(band).child(div().relative().flex_1().min_h_0().w_full().child(anchored));
        } else if right_side {
            // Mirrored sidebar: full height, its header shares the top row with the window
            // controls (it reserves their width); content anchored to the right edge.
            sidebar = sidebar.child(div().absolute().top_0().right_0().bottom_0().w(px(geo.full)).child(content));
        } else {
            sidebar = sidebar.child(content);
        }
        if !self.sidebar_collapsed {
            sidebar = sidebar.child(self.shell_resize_handle(&t, right_side, cx));
        }
        if self.customizing() {
            // The edge persists the width while the editor is open: say so.
            let accent = t.accent;
            let edge = div().absolute().top_0().bottom_0().w(px(2.0)).bg(accent.opacity(0.7));
            sidebar = sidebar.child(if right_side { edge.left_0() } else { edge.right_0() });
        }
        let body = div().flex_1().min_h_0().w_full().flex();
        let body = if right_side { body.child(column).child(sidebar) } else { body.child(sidebar).child(column) };
        let cards = dealing.map(|p| self.deal_overlay(p, vw, &t, cx));
        let mut root = root.child(body).children(cards).child(self.shell_bar(&t, cx));
        // Signature touches on the card's edges (PRD phase 4): the thread, the ink.
        let card = signature::Card {
            left: if right_side { inset } else { geo.width },
            top: card_top,
            right: if right_side { vw - geo.width } else { vw - inset },
            bottom: vh - inset,
            radius,
        };
        let outline = app::settings(cx).appearance.page_border;
        if inset > 0.0 && (t.nero || outline) {
            root = root.child(Self::shell_page_border(card, outline, &t));
        }
        root = root.child(self.shell_dock_patch(&t));

        if let Some(ink) = self.shell_ink(card, &t, cx) {
            root = root.child(ink);
        }
        if self.shell.caption_gap.is_some() {
            let caps = self.shell_captions(window.is_maximized(), t.geo.toolbar, &t, cx);
            root = root.child(div().id("shell-captions").absolute().top_0().right_0().h(px(t.geo.toolbar)).flex().children(caps));
        }
        if let Some(turn) = self.shell_page_turn(card, vw, vh, &t, cx) {
            root = root.child(turn);
        }
        self.set_occluder(crate::browser_window::Occluder::Reveal, None);
        self.shell.command_open = editing;
        if editing {
            // Floating command bar over the page: centred on the page area, near the top (a third
            // down on the new tab page, where nothing else is shown).
            let page_left = if right_side { inset } else { geo.width };
            let page_w = (vw - geo.width - inset).max(0.0);
            let w = COMMAND_MAX_W.min(page_w - 32.0).max(240.0_f32.min(page_w));
            let x = page_left + ((page_w - w) / 2.0).max(0.0);
            let y = inset + if matches!(page, Page::NewTab) { ((vh - 2.0 * inset) * 0.22).round() } else { 12.0 };
            let weak = cx.entity().downgrade();
            let measure = canvas(
                move |bounds, window, cx| {
                    let rect = crate::browser_window::chrome::physical_rect(bounds, window);
                    let _ = weak.update(cx, |bw, _| bw.occluder_measured(crate::browser_window::Occluder::Command, rect));
                },
                |_, _, _, _| {},
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full();
            let field = self.shell_omnibox(&t, cx);
            let panel = crate::browser_window::chrome::float_frame(div().id("shell-command-bar"), c, veil_design::radius::PANEL)
                .absolute()
                .left(px(x))
                .top(px(y))
                .w(px(w))
                .p(px(6.0))
                .occlude()
                .child(field)
                .child(measure);
            root = root.child(panel);
        } else {
            self.set_occluder(crate::browser_window::Occluder::Command, None);
        }
        // The interface editor over the bottom of the page area.
        let page_left = if right_side { inset } else { geo.width };
        let page_w = (vw - geo.width - inset).max(0.0);
        match self.shell_customize_panel(page_left, page_w, inset + 12.0, c, cx) {
            Some(panel) => root = root.child(panel),
            None => self.set_occluder(crate::browser_window::Occluder::Customize, None),
        }
        root
    }

    /// The layout of `Layout::Horizontal`: `[strip / toolbar / card + 6 px insets]` over the full
    /// window width, no sidebar. The strip carries the window controls (the toolbar leaves their
    /// room empty: `caption_gap` of 0). Focus mode and page only hide the strip and the toolbar
    /// (`fr.band_hidden`) and run on the compact layout.
    #[allow(clippy::too_many_arguments)]
    fn shell_horizontal_layout(
        &mut self,
        root: Div,
        viewport: Div,
        fr: crate::browser_window::chrome::organise::CompactFrame,
        inset: f32,
        radius: f32,
        dealing: Option<f32>,
        t: &Tokens,
        c: &Colors,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        self.shell.caption_gap = Some(0.0);
        self.shell.command_open = false;
        self.set_occluder(crate::browser_window::Occluder::Command, None);
        if fr.side_hidden {
            self.set_occluder(crate::browser_window::Occluder::Customize, None);
            return self.shell_compact_layout(root, viewport, fr, inset, 0.0, true, t, c, window, cx);
        }
        let vw = f32::from(window.viewport_size().width);
        let vh = f32::from(window.viewport_size().height);
        let gutter = || frame_fill(div().w(px(inset)).h_full().flex_none(), t.canvas, c);
        let mut card_row = div().flex_1().min_h_0().flex();
        if inset > 0.0 {
            card_row = card_row.child(gutter());
        }
        card_row = card_row.child(viewport);
        if inset > 0.0 {
            card_row = card_row.child(gutter());
        }
        let strip = self.shell_tab_strip(vw, t, c, window, cx);
        let toolbar = self.shell_toolbar(vw, t, c, window, cx);
        let mut column = div().size_full().flex().flex_col().child(strip).child(toolbar).child(card_row);
        if inset > 0.0 {
            column = column.child(frame_fill(div().h(px(inset)).w_full().flex_none(), t.canvas, c));
        }
        let cards = dealing.map(|p| self.deal_overlay(p, vw, t, cx));
        let mut root = root.child(column).children(cards).child(self.shell_bar(t, cx));
        let card = signature::Card { left: inset, top: t.geo.strip + t.geo.toolbar, right: vw - inset, bottom: vh - inset, radius };
        let outline = app::settings(cx).appearance.page_border;
        if inset > 0.0 && (t.nero || outline) {
            root = root.child(Self::shell_page_border(card, outline, t));
        }
        root = root.child(self.shell_dock_patch(t));
        if let Some(ink) = self.shell_ink(card, t, cx) {
            root = root.child(ink);
        }
        if let Some(turn) = self.shell_page_turn(card, vw, vh, t, cx) {
            root = root.child(turn);
        }
        self.set_occluder(crate::browser_window::Occluder::Reveal, None);
        match self.shell_customize_panel(inset, (vw - 2.0 * inset).max(0.0), inset + 12.0, c, cx) {
            Some(panel) => root = root.child(panel),
            None => self.set_occluder(crate::browser_window::Occluder::Customize, None),
        }
        root
    }

    /// Ctrl+Shift+F: focus mode on / off (shell only; the classic chrome ignores it).
    pub(in crate::browser_window) fn shell_toggle_focus_mode(&mut self, cx: &mut Context<Self>) {
        if !super::enabled() || self.customizing() {
            return;
        }
        self.shell.focus_mode = !self.shell.focus_mode;
        self.compact_hide_now(cx);
        self.set_occluder(crate::browser_window::Occluder::Reveal, None);
        cx.notify();
    }

    /// Resize handle on the sidebar's inner edge: drag clamps 180-320, double click resets.
    fn shell_resize_handle(&self, t: &Tokens, right_side: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let hover = t.divider;
        div()
            .id("shell-sidebar-resize")
            .absolute()
            .top_0()
            .when(right_side, |d| d.left_0())
            .when(!right_side, |d| d.right_0())
            .w(px(m::RESIZE_HIT))
            .h_full()
            .cursor_col_resize()
            .hover(move |s| s.bg(hover))
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &gpui::MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    if ev.click_count >= 2 && this.customizing() {
                        let w = veil_core::interface::Arrangement::default().sidebar_width;
                        this.customize_edit(cx, |a| a.sidebar_width = w);
                    } else if ev.click_count >= 2 {
                        this.sidebar_user_w = None;
                    } else {
                        this.sidebar_drag = true;
                        crate::platform::capture_mouse(this.hwnd, true);
                    }
                    cx.notify();
                }),
            )
            // The handle occludes the root, so it must end the drag itself.
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, cx| this.end_sidebar_drag(cx)))
    }
}
