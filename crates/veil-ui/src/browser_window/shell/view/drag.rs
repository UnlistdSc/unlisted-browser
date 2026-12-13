//! Tab drag and drop in the Renaissance sidebar and rail. The state machine, the drop targets
//! (`TabModel::move_item`) and the previews are the classic ones (`chrome/organise.rs`); this
//! file only supplies what is drawn: animated displacement of the other rows (through
//! `shell_anim`), the floating copy and the placeholder where the item will land.

use gpui::{AnyElement, App, Div, FontWeight, IntoElement, ParentElement, SharedString, Styled, div, prelude::*, px};
use veil_core::folders::DragItem;
use veil_design::nero as n;
use veil_design::renaissance::metrics as m;

use super::super::motion::Timing;
use super::super::tokens::Tokens;
use crate::browser_window::BrowserWindow;
use crate::browser_window::chrome::fit_text;
use crate::browser_window::chrome::organise::{GapView, GhostView, Metrics};
use crate::theme::ThemeExt;

/// Space between the last pinned row and the first today row when the divider sits between them
/// (8 + 1 + 8 px divider block plus one extra 2 px gap).
pub(super) const DIVIDER_BLOCK: f32 = 19.0;
/// Pinned label (24 px) plus the gap after it.
pub(super) const LABEL_BLOCK: f32 = m::SECTION_LABEL_H + 2.0;
/// Rail: extra space at a group boundary (4 px gap + 4 px margins + 1 px line).
const RAIL_SEP: f32 = n::size::RAIL_GAP + 9.0;

impl BrowserWindow {
    /// Sidebar geometry for the drop code this frame. `label`: the Pinned label is shown;
    /// `divider`: the divider between the pinned tree and today is shown.
    pub(super) fn shell_drag_metrics_side(&mut self, cols: usize, row_h: f32, label: bool, divider: bool) {
        self.drag.metrics = Metrics {
            cols,
            grid_gap: super::sidebar::ESS_GAP,
            cell_h: super::sidebar::ESS_H,
            grid_pad_x: super::sidebar::PAD + super::sidebar::ESS_INSET,
            grid_pad_top: 4.0,
            grid_tail: super::sidebar::ESS_TAIL,
            pitch: row_h + 2.0,
            row_h,
            list_top: 4.0 + if label { LABEL_BLOCK } else { 0.0 },
            row_pad_x: super::sidebar::PAD,
            sep_h: if divider { DIVIDER_BLOCK } else { 0.0 },
            // Rows keep their full width at every depth (the indent is inside the row).
            indent: 0.0,
            ..Metrics::default()
        };
    }

    pub(super) fn shell_drag_metrics_rail(&mut self) {
        self.drag.metrics = Metrics {
            rail_pitch: n::size::RAIL_ITEM_H + n::size::RAIL_GAP,
            rail_cell: n::size::RAIL_ITEM_H,
            rail_top: 4.0,
            rail_sep: RAIL_SEP,
            ..Metrics::default()
        };
    }

    /// Displaces `el` for the drag preview (animated) and hides it while it is the dragged item
    /// (the floating copy or the settle animation stands in).
    pub(super) fn shell_drag_place<E: Styled + IntoElement>(&mut self, el: E, item: DragItem) -> E {
        let hidden = self.drag_hidden(item);
        let (kx, ky) = match item {
            DragItem::Tab(id) => (("drag-tx", id.0), ("drag-ty", id.0)),
            DragItem::Folder(f) => (("drag-fx", f.0), ("drag-fy", f.0)),
        };
        let (dx, dy) = match self.drag_preview_offset(item) {
            Some((tx, ty)) => (
                self.shell_anim.value(kx, tx, 0.0, Timing::LAYOUT),
                self.shell_anim.value(ky, ty, 0.0, Timing::LAYOUT),
            ),
            None => (0.0, 0.0),
        };
        let moved = dx.abs() > 0.01 || dy.abs() > 0.01;
        el.when(moved, |d| d.relative().top(px(dy)).left(px(dx))).when(hidden, |d| d.opacity(0.0))
    }

    /// Animated displacement of the dividers: (under Essentials: dy, hidden; pinned / today: dy).
    pub(super) fn shell_drag_dividers(&mut self) -> (f32, bool, f32) {
        match self.drag_preview_dividers() {
            Some((sep, hidden, clear)) => (
                self.shell_anim.value(("drag-sep", 0), sep, 0.0, Timing::LAYOUT),
                hidden,
                self.shell_anim.value(("drag-clear", 0), clear, 0.0, Timing::LAYOUT),
            ),
            None => (0.0, false, 0.0),
        }
    }

    /// The floating copy of the dragged item.
    pub(in crate::browser_window) fn shell_drag_ghost(&self, g: &GhostView, cx: &App) -> Option<AnyElement> {
        let t = self.shell.tokens.unwrap_or_else(|| Tokens::from_theme(cx.theme()));
        let r = g.rect;
        let (icon, title): (AnyElement, SharedString) = match g.item {
            DragItem::Tab(id) => {
                let tab = self.model.tab(id)?;
                (self.shell_tab_icon(tab, m::ICON, &t, cx), crate::browser_window::tab_title(tab))
            }
            DragItem::Folder(fid) => {
                let fo = self.model.folder(fid)?;
                (crate::assets::icon("folder", m::ICON, t.muted).into_any_element(), SharedString::from(fo.name.clone()))
            }
        };
        let cell = g.cell && !matches!(g.item, DragItem::Folder(_));
        let shown = fit_text(cx, &title, FontWeight::MEDIUM, t.body(), f32::from(r.size.width) - 6.0 - 16.0 - 8.0 - 6.0);
        Some(
            div()
                .absolute()
                .left(r.origin.x)
                .top(r.origin.y)
                .w(r.size.width)
                .h(r.size.height)
                .flex()
                .items_center()
                .when(cell, |d| d.justify_center())
                .when(!cell, |d| d.gap(px(8.0)).pl(px(6.0)).pr(px(6.0)))
                .rounded(px(m::RADIUS))
                .bg(Tokens::mix(t.canvas, t.selected, 1.0))
                .border_1()
                .border_color(t.divider)
                .text_size(px(t.body()))
                .font_weight(FontWeight::MEDIUM)
                .text_color(t.text)
                .child(icon)
                .when(!cell, |d| d.child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().child(shown)))
                .into_any_element(),
        )
    }

    /// The placeholder where the item will land (or the folder that receives it), clipped to the
    /// surface it lives on.
    pub(in crate::browser_window) fn shell_drag_indicator(&self, g: &GapView) -> Option<AnyElement> {
        let t = self.shell.tokens.unwrap_or_else(|| Tokens::new(true));
        let (clip, mark) = (g.clip, g.mark);
        let el: Div = div()
            .absolute()
            .left(mark.origin.x - clip.origin.x)
            .top(mark.origin.y - clip.origin.y)
            .w(mark.size.width)
            .h(mark.size.height)
            .rounded(px(m::RADIUS))
            .bg(if g.into { Tokens::mix(t.canvas, t.selected, 1.0) } else { t.surface })
            .when(!g.into, |d| d.border_1().border_color(t.divider));
        Some(
            div()
                .absolute()
                .left(clip.origin.x)
                .top(clip.origin.y)
                .w(clip.size.width)
                .h(clip.size.height)
                .overflow_hidden()
                .child(el)
                .into_any_element(),
        )
    }
}
