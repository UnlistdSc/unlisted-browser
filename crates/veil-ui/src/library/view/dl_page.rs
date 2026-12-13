//! Downloads page (spec A9.3): rail with real counts, rows 72, explicit actions only.

use std::time::{Duration, Instant};

use gpui::{
    AnyElement, Context, Div, FontWeight, InteractiveElement, IntoElement, ParentElement, SharedString, StatefulInteractiveElement,
    Styled, div, prelude::*, px, relative,
};
use veil_engine::DownloadState;

use super::{Confirm, DlFilter, LibraryView, MenuItem, local_offset_minutes, now_ms};
use super::super::model::{day_label, day_number};
use crate::downloads::{self, Item};
use crate::settings_window::settings::controls::{ButtonKind, Pal, button, error_text, tnum};

fn row_h() -> f32 {
    if crate::browser_window::renaissance_enabled() { 44.0 } else { 72.0 }
}
const EXISTS_TTL: Duration = Duration::from_secs(2);

fn class(s: DownloadState) -> DlFilter {
    match s {
        DownloadState::InProgress | DownloadState::Paused => DlFilter::Active,
        DownloadState::Complete => DlFilter::Completed,
        DownloadState::Cancelled | DownloadState::Interrupted => DlFilter::Failed,
    }
}

fn matches_query(it: &Item, q: &str) -> bool {
    q.is_empty() || it.name.to_lowercase().contains(q) || it.url.to_lowercase().contains(q)
}

impl LibraryView {
    pub(super) fn dl_label(f: DlFilter) -> &'static str {
        match f {
            DlFilter::All => "All",
            DlFilter::Active => "Active",
            DlFilter::Completed => "Completed",
            DlFilter::Failed => "Failed",
        }
    }

    pub(super) fn downloads_rail(&self, p: &Pal, cx: &mut Context<Self>) -> gpui::Stateful<Div> {
        let items = downloads::items(cx, self.private);
        let mut rail = Self::rail_shell(p, 208.);
        for (i, f) in [DlFilter::All, DlFilter::Active, DlFilter::Completed, DlFilter::Failed].into_iter().enumerate() {
            let n = if f == DlFilter::All { items.len() } else { items.iter().filter(|it| class(it.state) == f).count() };
            let act = Self::act(cx, move |this, _, cx| {
                this.dl_filter = f;
                cx.notify();
            });
            rail = rail.child(Self::rail_item(("dl-filter", i), Self::dl_label(f), Some(n), 0., self.dl_filter == f, p, act));
        }
        rail
    }

    /// Rows the page shows right now (filter + search), in display order.
    pub(super) fn dl_shown(&self, cx: &mut Context<Self>) -> Vec<Item> {
        let q = self.query.trim().to_lowercase();
        downloads::items(cx, self.private)
            .into_iter()
            .filter(|it| (self.dl_filter == DlFilter::All || class(it.state) == self.dl_filter) && matches_query(it, &q))
            .collect()
    }

    pub(super) fn downloads_content(&mut self, p: &Pal, cx: &mut Context<Self>) -> Div {
        let all = downloads::items(cx, self.private);
        // Refresh "does the file still exist" at most every couple of seconds per file.
        let now = Instant::now();
        for it in all.iter().filter(|i| i.state == DownloadState::Complete) {
            let stale = self.exists.get(&it.id.0).is_none_or(|(_, t)| now.duration_since(*t) > EXISTS_TTL);
            if stale {
                self.exists.insert(it.id.0, (downloads::file_exists(&it.location), now));
            }
        }
        let shown: Vec<Item> = self.dl_shown(cx);
        if shown.is_empty() {
            let el = if all.is_empty() {
                super::frame::empty("download", "No downloads yet", Some("Files you download appear here."), p)
            } else {
                super::frame::empty("search", "No matching downloads", Some("Try a different filter or search."), p)
            };
            return Self::content_shell(el);
        }
        let (today, off) = (day_number(now_ms(), local_offset_minutes()), local_offset_minutes());
        let mut list = div().id("downloads-list").flex().flex_col().flex_1().min_h(px(0.)).overflow_y_scroll();
        let header = |label: String, first: bool| {
            div()
                .h(px(32.))
                .flex_none()
                .mt(px(if first { 0. } else { 12. }))
                .flex()
                .items_end()
                .pb(px(6.))
                .text_size(px(12.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(p.text3)
                .child(SharedString::from(label))
        };
        let mut last_group: Option<String> = None;
        for it in &shown {
            let group = if class(it.state) == DlFilter::Active {
                "In progress".to_owned()
            } else {
                day_label(day_number(it.added_ms, off), today)
            };
            if last_group.as_deref() != Some(group.as_str()) {
                list = list.child(header(group.clone(), last_group.is_none()));
                last_group = Some(group);
            }
            let missing = it.state == DownloadState::Complete && self.exists.get(&it.id.0).is_some_and(|(e, _)| !*e);
            list = list.child(Self::hair(self.dl_row(it, missing, p, cx), p));
        }
        Self::content_shell(list)
    }

    fn dl_row(&self, it: &Item, missing: bool, p: &Pal, cx: &mut Context<Self>) -> AnyElement {
        let n = it.id.0 as usize;
        let id = it.id;
        let active = class(it.state) == DlFilter::Active;

        // State line: only facts the engine reported.
        let mut parts: Vec<String> = Vec::new();
        if !it.host.is_empty() {
            parts.push(it.host.clone());
        }
        let complete = it.state == DownloadState::Complete;
        if complete || active || it.received > 0 {
            parts.push(downloads::size_text(it.received, it.total, complete));
        }
        let (state_text, state_bad) = match it.state {
            DownloadState::InProgress => ("Downloading".to_owned(), false),
            DownloadState::Paused => ("Paused".to_owned(), false),
            DownloadState::Complete if missing => ("File no longer exists".to_owned(), true),
            DownloadState::Complete => ("Completed".to_owned(), false),
            DownloadState::Cancelled => ("Cancelled".to_owned(), false),
            DownloadState::Interrupted => (it.error.unwrap_or("The download failed.").to_owned(), true),
        };
        parts.push(state_text);
        if it.state == DownloadState::InProgress {
            parts.extend(downloads::speed_eta(it.received, it.total, it.bytes_per_sec));
        }
        let meta = parts.join(" \u{00B7} ");

        let cursor = self.dl_cursor == Some(it.id.0);
        let mut actions = div().flex().items_center().gap(px(6.)).flex_none();
        match it.state {
            DownloadState::InProgress => {
                let a = Self::act(cx, move |_, _, cx| downloads::pause(cx, id));
                actions = actions.child(button(("dl-pause", n), "Pause", ButtonKind::Normal, true, p, a));
            }
            DownloadState::Paused => {
                let a = Self::act(cx, move |_, _, cx| downloads::resume(cx, id));
                actions = actions.child(button(("dl-resume", n), "Resume", ButtonKind::Normal, true, p, a));
            }
            _ => {}
        }
        if active {
            let a = Self::act(cx, move |_, _, cx| downloads::cancel(cx, id));
            actions = actions.child(button(("dl-cancel", n), "Cancel", ButtonKind::Normal, true, p, a));
        }
        if complete {
            let path = it.location.clone();
            let open_path = path.clone();
            // Open is explicit, never offered for executable types or a missing file.
            let can_open = !missing && !it.dangerous;
            let open = Self::act(cx, move |this, _, cx| {
                if !downloads::open_file(&open_path) {
                    this.notice = Some("The file could not be opened.".into());
                }
                cx.notify();
            });
            let show = Self::act(cx, move |_, _, _| downloads::show_file_in_folder(&path));
            actions = actions
                .child(button(("dl-open", n), "Open file", ButtonKind::Normal, can_open, p, open))
                .child(button(("dl-show", n), "Show in folder", ButtonKind::Normal, !missing, p, show));
        }
        let (url, name, loc) = (it.url.clone(), it.name.clone(), it.location.clone());
        let finished = !active;
        let more = self.ellipsis(("dl-more-row", n), p, cx, move |this, pos, _, cx| {
            let mut items = Vec::new();
            let copy = url.clone();
            items.push(MenuItem {
                label: "Copy link".into(),
                danger: false,
                enabled: !url.is_empty(),
                checked: None,
                act: Self::act(cx, move |this, _, cx| this.copy(&copy, cx)),
            });
            if finished {
                items.push(MenuItem {
                    label: "Remove from list".into(),
                    danger: false,
                    enabled: true,
                    checked: None,
                    act: Self::act(cx, move |_, _, cx| downloads::remove_record(cx, id)),
                });
            }
            if complete && !missing {
                let (loc, name) = (loc.clone(), name.clone());
                items.push(MenuItem {
                    label: "Delete file\u{2026}".into(),
                    danger: true,
                    enabled: true,
                    checked: None,
                    act: Self::act(cx, move |this, _, cx| {
                        this.confirm = Some(Confirm::DeleteFile(id, loc.clone(), name.clone()));
                        cx.notify();
                    }),
                });
            }
            this.dl_cursor = Some(id.0);
            this.open_menu(pos, items, cx);
        });
        // Controls of a finished row appear on hover or when the row holds the keyboard cursor
        // (Up / Down); a transfer in progress always shows Pause / Cancel.
        let reveal = !active && !cursor;
        let actions = div().flex().items_center().gap(px(6.)).flex_none().child(actions).child(more);
        let actions = if reveal { actions.invisible().group_hover("dl-row", |s| s.visible()) } else { actions };

        let ren = crate::browser_window::renaissance_enabled();
        let bar = downloads::progress_fraction(it.received, it.total).filter(|_| active).map(|f| {
            div()
                .mt(px(2.))
                .h(px(if ren { 2. } else { 3. }))
                .w_full()
                .rounded_full()
                .bg(p.border)
                .child(div().h_full().w(relative(f)).rounded_full().bg(p.accent))
        });
        let (hover, selected_bg) = (p.st.hover, p.st.selected);
        div()
            .id(("dl-row", n))
            .group("dl-row")
            .min_h(px(row_h()))
            .py(px(8.))
            .px(px(8.))
            .flex()
            .items_center()
            .gap(px(12.))
            .rounded(px(p.r_btn))
            .border_1()
            .border_color(if cursor { p.ring } else { gpui::transparent_black() })
            .when(cursor, move |d| d.bg(selected_bg))
            .hover(move |s| s.bg(if cursor { selected_bg } else { hover }))
            .on_click(cx.listener(move |this, _: &gpui::ClickEvent, _, cx| {
                this.dl_cursor = Some(id.0);
                cx.notify();
            }))
            .when(!ren, |d| d.child(
                div()
                    .w(px(32.))
                    .h(px(32.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(p.r_btn))
                    .bg(p.elevated)
                    .child(crate::assets::icon("file", 16., p.text2)),
            ))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(div().truncate().text_color(p.text).font_weight(FontWeight::MEDIUM).child(SharedString::from(it.name.clone())))
                    .child(tnum(
                        div()
                            .truncate()
                            .text_size(px(12.))
                            .text_color(if state_bad { p.danger } else { p.text3 })
                            .child(SharedString::from(meta)),
                    ))
                    .children(bar)
                    .when(it.dangerous, |d| d.child(error_text(downloads::DANGEROUS_WARNING, p))),
            )
            .child(actions)
            .into_any_element()
    }
}
