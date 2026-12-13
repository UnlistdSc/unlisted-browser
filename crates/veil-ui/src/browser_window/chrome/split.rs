//! Split view in the window (D-029): two tabs in the page card, side by side or stacked.
//!
//! The tab model owns the pair and places the engine views (`veil_core::tabs::Split`). Here:
//! the commands (Ctrl+Alt+S, the command bar, the tab menu), the gap between the panes (the
//! frame colour, and the divider: drag to resize, double click to share evenly), the outline
//! of the focused pane, the native page of the focused pane drawn in its pane, and a card for
//! the other pane when it shows a native page (click to bring it forward). A click into a page
//! focuses its pane.

use veil_core::tabs::{Split, pane_rects};

use super::*;

/// Gap between the panes (DIP), also the divider's grab area.
pub(in crate::browser_window) const SPLIT_GAP: f32 = 8.0;

impl BrowserWindow {
    /// Ctrl+Alt+S: shows the active tab beside the most recently used other tab of the space
    /// (beside a new tab page when there is none); again: back to one page.
    pub(in crate::browser_window) fn split_toggle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.model.split_shown().is_some() {
            let cmds = self.model.unsplit();
            self.split_applied(cmds, window, cx);
            return;
        }
        let Some(active) = self.model.active_id() else { return };
        let space = self.model.active_space();
        let partner = self
            .model
            .tabs()
            .iter()
            .filter(|t| t.id != active && (t.essential || t.space == space))
            .max_by_key(|t| t.last_active_ms)
            .map(|t| t.id);
        match partner {
            Some(p) => {
                let cmds = self.model.split_with(p);
                self.split_applied(cmds, window, cx);
            }
            None => {
                // A new tab page beside the page: it takes the focus (and the second pane).
                let (_, mut cmds) = self.model.open_new_tab_at(OpenPosition::AfterActive, true);
                cmds.extend(self.model.split_with(active));
                cmds.extend(self.model.swap_split());
                self.split_applied(cmds, window, cx);
                if self.ntp_has_field(cx) {
                    self.focus_user(Region::NewTabField, window, cx);
                } else {
                    self.focus_address(window, cx);
                }
            }
        }
    }

    /// Tab menu: the active tab beside `other`.
    pub(in crate::browser_window) fn split_with_tab(&mut self, other: TabId, window: &mut Window, cx: &mut Context<Self>) {
        let cmds = self.model.split_with(other);
        self.split_applied(cmds, window, cx);
    }

    pub(in crate::browser_window) fn split_swap(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let cmds = self.model.swap_split();
        self.split_applied(cmds, window, cx);
    }

    /// Side by side <-> stacked.
    pub(in crate::browser_window) fn split_rotate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = self.model.split() else { return };
        let cmds = self.model.set_split_stacked(!s.stacked);
        self.split_applied(cmds, window, cx);
    }

    fn split_applied(&mut self, cmds: Vec<EngineCommand>, window: &mut Window, cx: &mut Context<Self>) {
        self.send(cmds);
        self.model_changed(window, cx);
    }

    /// A click into the page of the other pane: that pane takes the focus.
    pub(in crate::browser_window) fn split_focus_view(&mut self, view: ViewId, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(id) = self.model.tab_by_view(view).map(|t| t.id) else { return false };
        let other_pane = self.model.active_id() != Some(id) && self.model.split_shown().is_some_and(|s| s.contains(id));
        if other_pane {
            self.activate_tab_id(id, window, cx);
        }
        other_pane
    }

    /// Divider drag (pointer anywhere in the window while the button is held).
    pub(in crate::browser_window) fn split_drag_move(&mut self, pos: gpui::Point<Pixels>, window: &Window, cx: &mut Context<Self>) {
        let Some(s) = self.model.split() else {
            self.split_drag_end();
            return;
        };
        let sf = window.scale_factor().max(0.5);
        let vp = self.viewport.get();
        let gap = self.model.split_gap() as f32;
        let (at, start, len) = if s.stacked {
            (f32::from(pos.y) * sf, vp.y as f32, vp.height as f32)
        } else {
            (f32::from(pos.x) * sf, vp.x as f32, vp.width as f32)
        };
        let ratio = (at - start - gap / 2.0) / (len - gap).max(1.0);
        let cmds = self.model.set_split_ratio(ratio);
        if !cmds.is_empty() {
            self.send(cmds);
            self.sync_occlusion();
            cx.notify();
        }
    }

    pub(in crate::browser_window) fn split_drag_end(&mut self) {
        if self.split_drag {
            self.split_drag = false;
            crate::platform::capture_mouse(self.hwnd, false);
        }
    }

    /// The panes inside the page card while the pair is shown: `content` (the focused tab's
    /// native page, if any) goes into its pane; the rest are the gap, the divider, the other
    /// pane's card (native page) and the focus outline. Without a shown pair `content` comes back as is.
    pub(in crate::browser_window) fn split_layer(
        &mut self,
        content: Option<AnyElement>,
        c: &Colors,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> (Option<AnyElement>, Vec<AnyElement>) {
        let sf = window.scale_factor().max(0.5);
        let gap_cmds = self.model.set_split_gap((SPLIT_GAP * sf).round() as i32);
        self.send(gap_cmds);
        let vp = self.viewport.get();
        let (Some(s), Some(active)) = (self.model.split_shown(), self.model.active_id()) else { return (content, Vec::new()) };
        if vp.width <= 0 || vp.height <= 0 {
            return (content, Vec::new());
        }
        let s: Split = s;
        let (ra, rb) = pane_rects(vp, s.stacked, s.ratio, self.model.split_gap());
        // Pane rectangles in DIP, relative to the card.
        let dip = |r: PhysicalRect| {
            let x = (r.x - vp.x) as f32 / sf;
            let y = (r.y - vp.y) as f32 / sf;
            (x, y, r.width as f32 / sf, r.height as f32 / sf)
        };
        let place = |el: Div, (x, y, w, h): (f32, f32, f32, f32)| el.absolute().left(px(x)).top(px(y)).w(px(w)).h(px(h));
        let (pa, pb) = (dip(ra), dip(rb));
        let (mine, other) = if s.first == active { (pa, pb) } else { (pb, pa) };
        let frame = if super::super::shell::enabled() { self.shell.tokens.map_or(c.rt.canvas, |t| t.canvas) } else { c.frame };
        let radius = if c.compact { 0.0 } else { c.page_radius };
        let tint = c.tint.as_ref().map(|(_, spec)| spec.clone());
        let masks = |area| {
            let corners: Vec<AnyElement> = if radius > 0.5 {
                (0..4u8).map(|i| corner_mask(i, frame, radius, tint.clone()).into_any_element()).collect()
            } else {
                Vec::new()
            };
            place(div(), area).children(corners).into_any_element()
        };
        let mut layer: Vec<AnyElement> = Vec::new();

        // The gap: frame colour, the divider's grab area.
        let gap_area = if s.stacked {
            (0.0, pa.1 + pa.3, pa.2, (pb.1 - pa.1 - pa.3).max(0.0))
        } else {
            (pa.0 + pa.2, 0.0, (pb.0 - pa.0 - pa.2).max(0.0), pa.3)
        };
        let grip = {
            let (w, h) = if s.stacked { (36.0, 4.0) } else { (4.0, 36.0) };
            div().w(px(w)).h(px(h)).rounded_full().bg(c.text.opacity(if self.split_drag { 0.55 } else { 0.22 }))
        };
        let divider = frame_fill(place(div(), gap_area), frame, c)
            .id("split-divider")
            .flex()
            .items_center()
            .justify_center()
            .when(s.stacked, |d| d.cursor_row_resize())
            .when(!s.stacked, |d| d.cursor_col_resize())
            .occlude()
            .child(grip)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &gpui::MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    if ev.click_count >= 2 {
                        let cmds = this.model.set_split_ratio(0.5);
                        this.send(cmds);
                        this.sync_occlusion();
                    } else {
                        this.split_drag = true;
                        crate::platform::capture_mouse(this.hwnd, true);
                    }
                    let _ = window;
                    cx.notify();
                }),
            )
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, cx| {
                this.split_drag_end();
                cx.notify();
            }));
        layer.push(divider.into_any_element());

        // The other pane: its page is a view of its own, unless it is a native page.
        let partner = s.partner(active).and_then(|id| self.model.tab(id)).cloned();
        if let Some(p) = partner.filter(|p| p.route.is_some() || p.view.is_none()) {
            let id = p.id;
            let title: SharedString = tab_title(&p);
            let card = place(div(), other)
                .id("split-other")
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(6.0))
                .bg(c.panel)
                .cursor_pointer()
                .child(div().text_size(px(13.0)).text_color(c.text).child(title))
                .child(div().text_size(px(12.0)).text_color(c.text2).child("Click to show this page"))
                .on_click(cx.listener(move |this, _, window, cx| this.activate_tab_id(id, window, cx)));
            layer.push(card.into_any_element());
        }

        // Rounded corners of both panes, and the focused pane's outline.
        layer.push(masks(pa));
        layer.push(masks(pb));
        let ring = place(div(), mine).rounded(px(radius)).border_2().border_color(c.accent.opacity(0.55));
        layer.push(ring.into_any_element());

        let content = content.map(|el| place(div(), mine).child(el).into_any_element());
        (content, layer)
    }
}
