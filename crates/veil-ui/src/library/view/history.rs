//! History page (spec A9.2): date rail, rows 44 with selection mode, sticky date headers.

use std::ops::Range;

use gpui::{
    AnimationExt, AnyElement, ClickEvent, Context, Div, FontWeight, InteractiveElement, IntoElement, MouseButton, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, Window, div, prelude::*, px, uniform_list,
};

use super::{LibraryView, MenuItem};
use super::super::model::{HistoryFilter, HistoryRow, host_of, range_between};
use crate::settings_window::settings::controls::{ButtonKind, Pal, button, checkbox, note, tnum};
use crate::settings_window::settings::fx;
use crate::theme::ThemeExt;

fn row_h() -> f32 {
    if crate::browser_window::renaissance_enabled() { 36.0 } else { 44.0 }
}
/// Row exit before a removal is written.
const EXIT_MS: u32 = 180;

impl LibraryView {
    pub(super) fn history_rail(&self, p: &Pal, cx: &mut Context<Self>) -> gpui::Stateful<Div> {
        let mut rail = Self::rail_shell(p, 176.);
        for f in HistoryFilter::ALL {
            let act = Self::act(cx, move |this, _, cx| {
                this.hist_filter = f;
                this.rebuild_history();
                cx.notify();
            });
            rail = rail.child(Self::rail_item(("hist-filter", f as usize), f.label(), None, 0., self.hist_filter == f, p, act));
        }
        rail
    }

    pub(super) fn history_content(&mut self, p: &Pal, cx: &mut Context<Self>) -> Div {
        if !self.hist_loaded {
            return Self::content_shell(div());
        }
        if self.hist_failed {
            let retry = Self::act(cx, |this, _, cx| this.reload_history(cx));
            let el = div()
                .flex()
                .flex_col()
                .items_start()
                .gap(px(8.))
                .child(note("History could not be loaded.", p))
                .child(button("hist-retry", "Retry", ButtonKind::Normal, true, p, retry));
            return Self::content_shell(el);
        }
        if self.rows.is_empty() {
            let el = if self.query.trim().is_empty() && self.hist_filter == HistoryFilter::All {
                super::frame::empty("history", "No history yet", Some("Pages you visit appear here."), p)
            } else {
                super::frame::empty("search", "No matching history", Some("Try a different search or date."), p)
            };
            return Self::content_shell(el);
        }
        let count = self.rows.len();
        let list = uniform_list("history-list", count, cx.processor(Self::render_history_rows))
            .track_scroll(self.hist_scroll.clone())
            .size_full();
        let mut holder = div().relative().flex_1().min_h(px(0.)).child(list);
        if let Some(label) = self.sticky_label() {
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

    /// Label of the date header that has scrolled out of view above the first visible row.
    fn sticky_label(&self) -> Option<String> {
        let offset = -f32::from(self.hist_scroll.0.borrow().base_handle.offset().y);
        if offset <= 0.5 {
            return None;
        }
        let first = (offset / row_h()).floor() as usize;
        if matches!(self.rows.get(first), Some(HistoryRow::Header(_))) {
            return None;
        }
        self.rows[..first.min(self.rows.len())].iter().rev().find_map(|r| match r {
            HistoryRow::Header(l) => Some(l.clone()),
            HistoryRow::Entry { .. } => None,
        })
    }

    fn render_history_rows(&mut self, range: Range<usize>, _window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = crate::library_window::pal(cx.theme());
        let selecting = !self.selected.is_empty();
        let cfg = crate::settings_window::settings::controls::motion_cfg();
        // A freshly built list cascades in from the top of the visible range; rows scrolled
        // into view later appear without animation.
        let (generation, at) = self.rows_anim;
        let ren = crate::browser_window::renaissance_enabled();
        let fresh = !ren && at.is_some_and(|t| t.elapsed() < std::time::Duration::from_millis(450));
        let first = range.start;
        let animate = move |el: Div, ix: usize| -> AnyElement {
            if fresh {
                fx::enter(el, ("hist-in", generation as usize * 100_000 + ix), ix - first, 6., veil_motion::Category::Menu, &cfg)
            } else {
                el.into_any_element()
            }
        };
        let leave = move |el: Div, ix: usize, since: std::time::Instant| -> AnyElement {
            let dur = cfg.timed(veil_motion::Category::Menu, EXIT_MS);
            if dur.is_zero() {
                return el.opacity(0.).into_any_element();
            }
            let travel = cfg.travel(24.);
            let start = since.elapsed().as_secs_f32() / dur.as_secs_f32();
            el.with_animation(("hist-out", ix), gpui::Animation::new(dur), move |d, t| {
                let t = (start + t * (1. - start)).clamp(0., 1.);
                let e = veil_motion::Easing::Exit.apply(t);
                d.opacity(1. - e).left(px(travel * e))
            })
            .into_any_element()
        };
        range
            .filter_map(|ix| {
                let row = self.rows.get(ix)?.clone();
                Some(match row {
                    HistoryRow::Header(label) => {
                        let el = div()
                            .id(("hh", ix))
                            .h(px(row_h()))
                            .px(px(8.))
                            .pb(px(8.))
                            .flex()
                            .items_end()
                            .text_size(px(if ren { 12. } else { 13. }))
                            .line_height(px(18.))
                            .font_weight(if ren { FontWeight::MEDIUM } else { FontWeight::SEMIBOLD })
                            .text_color(if ren { p.text3 } else { p.text })
                            .child(SharedString::from(label));
                        animate(div().w_full().child(el), ix)
                    }
                    HistoryRow::Entry { title, host, time, url } => {
                        let checked = self.selected.contains(&url);
                        let cursor = self.hist_cursor == Some(ix);
                        let (hover, selected_bg) = (p.st.hover, p.st.selected);
                        let toggle = Self::act(cx, move |this, window, cx| {
                            let shift = window.modifiers().shift;
                            this.toggle_row(ix, shift, cx);
                        });
                        let check = div()
                            .id(("hc", ix))
                            .w(px(24.))
                            .flex_none()
                            .on_click(|_, _, cx| cx.stop_propagation())
                            .when(!selecting && !checked, |d| d.invisible().group_hover("lib-row", |s| s.visible()))
                            .child(checkbox(("hcb", ix), checked, true, &p, toggle));
                        let menu_url = url.clone();
                        // Row actions appear on hover or when the row holds the keyboard cursor.
                        let more = self
                            .ellipsis(("hm", ix), &p, cx, move |this, pos, _, cx| {
                                this.hist_cursor = Some(ix);
                                this.open_history_menu(&menu_url, pos, cx);
                            })
                            .when(!cursor, |d| d.invisible().group_hover("lib-row", |s| s.visible()));
                        let click_url = url.clone();
                        let ctx_url = url.clone();
                        let mid_url = url.clone();
                        let row = div()
                            .id(("he", ix))
                            .group("lib-row")
                            .h(px(row_h()))
                            .px(px(8.))
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .rounded(px(p.r_btn))
                            .border_1()
                            .border_color(if cursor { p.ring } else { gpui::transparent_black() })
                            .cursor_pointer()
                            .when(checked, move |d| d.bg(selected_bg))
                            .hover(move |s| s.bg(if checked { selected_bg } else { hover }))
                            .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                                this.hist_cursor = Some(ix);
                                if !this.selected.is_empty() {
                                    this.toggle_row(ix, ev.modifiers().shift, cx);
                                } else {
                                    this.open_url(&click_url, cx);
                                    window.focus(&this.focus);
                                }
                                cx.notify();
                            }))
                            .on_mouse_down(
                                MouseButton::Middle,
                                cx.listener(move |this, _: &gpui::MouseDownEvent, _, cx| {
                                    if this.selected.is_empty() {
                                        this.hist_cursor = Some(ix);
                                        this.open_url_new_tab(&mid_url, false, cx);
                                        cx.notify();
                                    }
                                }),
                            )
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                                    this.hist_cursor = Some(ix);
                                    this.open_history_menu(&ctx_url, ev.position, cx);
                                }),
                            )
                            .child(check)
                            .child(super::archive::favicon_tile(&host, &p))
                            .child(div().flex_1().min_w_0().truncate().text_color(p.text).child(SharedString::from(title)))
                            .child(div().w(px(200.)).flex_none().truncate().text_size(px(12.)).text_color(p.text3).child(SharedString::from(host)))
                            .child(tnum(
                                div().w(px(56.)).flex_none().text_color(p.text3).child(SharedString::from(time)),
                            ))
                            .child(more);
                        // Rows size to their content inside uniform_list; a block wrapper stretches them.
                        if let Some(since) = self.leaving.get(&url).copied() {
                            leave(Self::hair(row, &p), ix, since)
                        } else {
                            animate(Self::hair(row, &p), ix)
                        }
                    }
                })
            })
            .collect()
    }

    fn open_history_menu(&mut self, url: &str, pos: gpui::Point<gpui::Pixels>, cx: &mut Context<Self>) {
        let (open, tab, copy, remove, filter) =
            (url.to_owned(), url.to_owned(), url.to_owned(), url.to_owned(), host_of(url));
        let items = vec![
            MenuItem {
                label: "Open".into(),
                danger: false,
                enabled: true,
                checked: None,
                act: Self::act(cx, move |this, _, cx| this.open_url(&open, cx)),
            },
            MenuItem {
                label: "Open in new tab".into(),
                danger: false,
                enabled: true,
                checked: None,
                act: Self::act(cx, move |this, _, cx| this.open_url_new_tab(&tab, true, cx)),
            },
            MenuItem {
                label: "Copy URL".into(),
                danger: false,
                enabled: true,
                checked: None,
                act: Self::act(cx, move |this, _, cx| this.copy(&copy, cx)),
            },
            MenuItem {
                label: "Filter by site".into(),
                danger: false,
                enabled: !filter.is_empty(),
                checked: None,
                act: Self::act(cx, move |this, _, cx| {
                    this.search.update(cx, |i, cx| i.set_text(&filter, cx));
                }),
            },
            MenuItem {
                label: "Remove from history".into(),
                danger: false,
                enabled: true,
                checked: None,
                act: Self::act(cx, move |this, _, cx| {
                    let u = remove.clone();
                    this.selected.remove(&u);
                    this.leave_then_delete(u, cx);
                }),
            },
        ];
        self.open_menu(pos, items, cx);
    }

    /// Checkbox toggle; with Shift every entry between the anchor and `ix` is selected.
    pub(super) fn toggle_row(&mut self, ix: usize, shift: bool, cx: &mut Context<Self>) {
        let Some(url) = self.rows.get(ix).and_then(|r| r.url()).map(str::to_owned) else { return };
        match (shift, self.anchor) {
            (true, Some(a)) => {
                for i in range_between(a, ix) {
                    if let Some(u) = self.rows.get(i).and_then(|r| r.url()) {
                        self.selected.insert(u.to_owned());
                    }
                }
            }
            _ => {
                if !self.selected.remove(&url) {
                    self.selected.insert(url);
                }
                self.anchor = Some(ix);
            }
        }
        cx.notify();
    }

    /// Ctrl+A: only what the current search and filter show.
    pub(super) fn select_all_filtered(&mut self, cx: &mut Context<Self>) {
        self.selected = self.rows.iter().filter_map(|r| r.url().map(str::to_owned)).collect();
        cx.notify();
    }

    /// Deletes the selected records (not site data).
    pub(super) fn delete_selected(&mut self, cx: &mut Context<Self>) {
        let urls: Vec<String> = self.selected.drain().collect();
        if urls.is_empty() {
            return;
        }
        self.write(cx, move |s| {
            for u in &urls {
                s.delete_history_url(u);
            }
        });
        cx.notify();
    }

    pub(super) fn remove_history_row(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(url) = self.rows.get(ix).and_then(|r| r.url()).map(str::to_owned) else { return };
        self.leave_then_delete(url, cx);
    }

    /// Plays the row's exit (fade and slide right), then deletes the record. With motion
    /// off the delete is immediate.
    fn leave_then_delete(&mut self, url: String, cx: &mut Context<Self>) {
        let dur = crate::motion::config(cx).timed(veil_motion::Category::Menu, EXIT_MS);
        if dur.is_zero() {
            self.write(cx, move |s| s.delete_history_url(&url));
            return;
        }
        self.leaving.insert(url.clone(), std::time::Instant::now());
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(dur).await;
            this.update(cx, |this, cx| this.write(cx, move |s| s.delete_history_url(&url))).ok();
        })
        .detach();
    }
}
