//! Archive page (D-022, PRD TAB-02): tabs that were not used for a while, newest first, grouped
//! by the day they were archived. Click restores into a foreground tab (Ctrl / middle click: a
//! background tab). Same row rhythm and keyboard behaviour as History.

use std::ops::Range;

use gpui::{
    AnyElement, ClickEvent, Context, Div, FontWeight, InteractiveElement, IntoElement, MouseButton, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, Window, div, prelude::*, px, uniform_list,
};

use super::{LibraryView, MenuItem, local_offset_minutes, now_ms, storage};
use super::super::model::{ArchiveRow, archive_empty_text, build_archive_rows, restorable};
use crate::app::AppState;
use crate::settings_window::settings::controls::{Pal};
use crate::theme::ThemeExt;

fn row_h() -> f32 {
    if crate::browser_window::renaissance_enabled() { 36.0 } else { 44.0 }
}

/// Rows requested from the store (it caps the archive at 10 000).
const LIMIT: usize = 2000;

impl LibraryView {
    pub(super) fn archive_content(&mut self, p: &Pal, cx: &mut Context<Self>) -> Div {
        if !self.ar_loaded {
            return Self::content_shell(div());
        }
        if self.ar_rows.is_empty() {
            let el = if self.query.trim().is_empty() {
                let (title, detail) = archive_empty_text(cx.global::<AppState>().settings.tabs.archive_after);
                super::frame::empty("archive", title, Some(detail), p)
            } else {
                super::frame::empty("search", "No matching tabs", Some("Try a different search."), p)
            };
            return Self::content_shell(el);
        }
        let count = self.ar_rows.len();
        let list = uniform_list("archive-list", count, cx.processor(Self::render_archive_rows))
            .track_scroll(self.ar_scroll.clone())
            .size_full();
        let mut holder = div().relative().flex_1().min_h(px(0.)).child(list);
        if let Some(label) = self.archive_sticky_label() {
            holder = holder.child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .w_full()
                    .h(px(row_h()))
                    .px(px(8.))
                    .pb(px(6.))
                    .flex()
                    .items_end()
                    .bg(p.surface)
                    .text_size(px(12.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(p.text3)
                    .child(SharedString::from(label)),
            );
        }
        Self::content_shell(holder)
    }

    /// Day header that scrolled out of view above the first visible row.
    fn archive_sticky_label(&self) -> Option<String> {
        let offset = -f32::from(self.ar_scroll.0.borrow().base_handle.offset().y);
        if offset <= 0.5 {
            return None;
        }
        let first = (offset / row_h()).floor() as usize;
        if matches!(self.ar_rows.get(first), Some(ArchiveRow::Header(_))) {
            return None;
        }
        self.ar_rows[..first.min(self.ar_rows.len())].iter().rev().find_map(|r| match r {
            ArchiveRow::Header(l) => Some(l.clone()),
            ArchiveRow::Entry { .. } => None,
        })
    }

    fn render_archive_rows(&mut self, range: Range<usize>, _window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = crate::library_window::pal(cx.theme());
        range
            .filter_map(|ix| {
                let row = self.ar_rows.get(ix)?.clone();
                Some(match row {
                    ArchiveRow::Header(label) => div()
                        .id(("ah", ix))
                        .h(px(row_h()))
                        .px(px(8.))
                        .pb(px(6.))
                        .flex()
                        .items_end()
                        .text_size(px(12.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(p.text3)
                        .child(SharedString::from(label))
                        .into_any_element(),
                    ArchiveRow::Entry { title, host, ago, .. } => {
                        let cursor = self.ar_cursor == Some(ix);
                        let hover = p.st.hover;
                        let more = self
                            .ellipsis(("am", ix), &p, cx, move |this, pos, _, cx| {
                                this.ar_cursor = Some(ix);
                                this.open_archive_menu(ix, pos, cx);
                            })
                            .when(!cursor, |d| d.invisible().group_hover("lib-row", |s| s.visible()));
                        let tile = favicon_tile(&host, &p);
                        let row = div()
                            .id(("ae", ix))
                            .group("lib-row")
                            .h(px(row_h()))
                            .px(px(8.))
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .rounded(px(p.r_btn))
                            .border_1()
                            .border_color(if cursor { p.ring } else { gpui::transparent_black() })
                            .cursor_pointer()
                            .hover(move |s| s.bg(hover))
                            .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                                this.ar_cursor = Some(ix);
                                // Ctrl click keeps the archive in front, like a middle click.
                                this.restore_row(ix, !ev.modifiers().control, cx);
                                window.focus(&this.focus);
                            }))
                            .on_mouse_down(
                                MouseButton::Middle,
                                cx.listener(move |this, _: &gpui::MouseDownEvent, _, cx| {
                                    this.ar_cursor = Some(ix);
                                    this.restore_row(ix, false, cx);
                                }),
                            )
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                                    this.ar_cursor = Some(ix);
                                    this.open_archive_menu(ix, ev.position, cx);
                                }),
                            )
                            .child(tile)
                            .child(div().flex_1().min_w_0().truncate().text_color(p.text).child(SharedString::from(title)))
                            .child(div().w(px(180.)).flex_none().truncate().text_color(p.text3).child(SharedString::from(host)))
                            .child(
                                div()
                                    .w(px(136.))
                                    .flex_none()
                                    .truncate()
                                    .text_size(px(12.))
                                    .text_color(p.text3)
                                    .child(SharedString::from(ago)),
                            )
                            .child(more);
                        Self::hair(row, &p).into_any_element()
                    }
                })
            })
            .collect()
    }

    fn open_archive_menu(&mut self, ix: usize, pos: gpui::Point<gpui::Pixels>, cx: &mut Context<Self>) {
        let items = vec![
            MenuItem {
                label: "Restore".into(),
                danger: false,
                enabled: true,
                checked: None,
                act: Self::act(cx, move |this, _, cx| this.restore_row(ix, true, cx)),
            },
            MenuItem {
                label: "Delete".into(),
                danger: false,
                enabled: true,
                checked: None,
                act: Self::act(cx, move |this, _, cx| this.delete_archive_row(ix, cx)),
            },
        ];
        self.open_menu(pos, items, cx);
    }

    // ---- data ---------------------------------------------------------------------

    /// Loads the archive (search is done by the store); superseded results are dropped.
    pub(super) fn reload_archive(&mut self, cx: &mut Context<Self>) {
        self.ar_gen += 1;
        let generation = self.ar_gen;
        let Some(store) = storage(cx).filter(|_| !self.private) else {
            return;
        };
        let rx = store.search_archive(self.query.trim(), LIMIT);
        cx.spawn(async move |this, cx| {
            let result = rx.recv().await;
            this.update(cx, |this, cx| {
                if this.ar_gen != generation {
                    return;
                }
                if let Ok(list) = result {
                    this.ar_entries = list;
                }
                this.ar_loaded = true;
                this.rebuild_archive();
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn rebuild_archive(&mut self) {
        let id = self.ar_cursor.and_then(|i| self.ar_rows.get(i)).and_then(ArchiveRow::id);
        self.ar_rows = build_archive_rows(&self.ar_entries, now_ms(), local_offset_minutes());
        // The cursor stays on the same entry when it still exists.
        self.ar_cursor = id.and_then(|id| self.ar_rows.iter().position(|r| r.id() == Some(id)));
    }

    /// Removes the entry from the list at once (the store follows).
    fn drop_archive_entry(&mut self, id: i64) {
        self.ar_entries.retain(|e| e.id != id);
        self.rebuild_archive();
    }

    /// Restores the entry: removes it from the archive and opens its address as a new tab
    /// (`activate`: foreground, otherwise the archive stays in front).
    pub(super) fn restore_row(&mut self, ix: usize, activate: bool, cx: &mut Context<Self>) {
        let Some(ArchiveRow::Entry { id, url, .. }) = self.ar_rows.get(ix).cloned() else { return };
        let Some(store) = storage(cx) else { return };
        if !restorable(&url) {
            self.notice = Some("This address can't be restored.".into());
            cx.notify();
            return;
        }
        self.drop_archive_entry(id);
        let rx = store.take_archived(id);
        cx.spawn(async move |this, cx| {
            let taken = rx.recv().await.ok().flatten();
            this.update(cx, |this, cx| {
                if let Some(tab) = taken.filter(|t| restorable(&t.url)) {
                    this.open_url_new_tab(&tab.url, activate, cx);
                }
                this.reload_archive(cx);
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    pub(super) fn delete_archive_row(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(id) = self.ar_rows.get(ix).and_then(ArchiveRow::id) else { return };
        self.drop_archive_entry(id);
        self.write(cx, move |s| s.delete_archived(vec![id]));
        cx.notify();
    }
}

/// Monogram tile standing in for a favicon (the library never fetches icons): the host's
/// first letter on a small raised square.
pub(super) fn favicon_tile(host: &str, p: &Pal) -> gpui::Div {
    if crate::browser_window::renaissance_enabled() {
        return div()
            .size(px(16.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(veil_design::radius::CONTROL))
            .bg(p.st.hover)
            .text_size(px(11.))
            .text_color(p.text2)
            .child(SharedString::from(favicon_letter(host)));
    }
    div()
        .size(px(22.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(veil_design::radius::PANEL))
        .border_1()
        .border_color(p.border)
        .bg(p.elevated)
        .text_size(px(11.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(p.text2)
        .child(SharedString::from(favicon_letter(host)))
}

/// First letter or digit of the host, upper case ("•" when there is none).
fn favicon_letter(host: &str) -> String {
    host.chars().find(|c| c.is_alphanumeric()).map_or_else(|| "\u{2022}".to_owned(), |c| c.to_uppercase().collect())
}
