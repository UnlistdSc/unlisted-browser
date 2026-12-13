//! Downloads bubble and peek card (replaces the "downloaded" toast and the Downloads page as the
//! button's target).
//!
//! - The Downloads button opens a bubble anchored to it (above when the button sits low in the
//!   window, as in the sidebar footer; below when it is in the toolbar): what is downloading and
//!   the recent downloads, each with its own actions (open, show in folder, pause, resume,
//!   cancel), and "Show all downloads" for the full page.
//! - When a download starts or finishes, a small card appears beside the button for a few
//!   seconds (`downloads::PEEK_FOR`); clicking it opens the bubble. It is not an overlay: it
//!   takes no focus and does not block the page.
//! - The button itself shows a progress bar under its icon while something downloads, and a dot
//!   when something finished that the bubble has not shown yet.

use std::rc::Rc;

use gpui::{
    AnyElement, App, Bounds, FontWeight, InteractiveElement, IntoElement, ParentElement, Pixels, SharedString, StatefulInteractiveElement,
    Styled, Window, canvas, div, point, prelude::FluentBuilder as _, px, relative, size,
};
use veil_engine::DownloadState;

use super::overlays::{self, Surface};
use super::*;
use crate::downloads::{self as dl, Item};
use crate::settings_window::settings::controls::Pal;
use crate::theme::ThemeExt;

const BUBBLE_W: f32 = 360.0;
const PEEK_W: f32 = 288.0;
const PEEK_H: f32 = 58.0;
/// Rows shown before the list scrolls.
const LIST_MAX_H: f32 = 6.0 * 56.0;

/// Where a floating surface of width `w` goes next to the Downloads button: `(top, bottom,
/// left)`, exactly one of `top` / `bottom` set (window DIP).
fn place(anchor: Option<Bounds<Pixels>>, fallback: Option<Bounds<Pixels>>, w: f32, window: &Window) -> (Option<f32>, Option<f32>, f32) {
    let vp = window.viewport_size();
    let (vw, vh) = (f32::from(vp.width), f32::from(vp.height));
    let clamp = |x: f32| x.min(vw - w - 6.0).max(6.0);
    match anchor {
        // Low in the window (sidebar footer): above the button, starting at its left edge.
        Some(a) if f32::from(a.center().y) > vh / 2.0 => (None, Some(vh - f32::from(a.top()) + 6.0), clamp(f32::from(a.left()) - 4.0)),
        // In the toolbar: under the button, its right edge on the button's.
        Some(a) => (Some(f32::from(a.bottom()) + 6.0), None, clamp(f32::from(a.right()) - w + 4.0)),
        // The button is not shown: under the end of the address bar.
        None => {
            let (top, right) = fallback.map_or((48.0, vw - 8.0), |b| (f32::from(b.bottom()) + 6.0, f32::from(b.right())));
            (Some(top), None, clamp(right - w))
        }
    }
}

fn file_kind(name: &str) -> String {
    let ext = name.rsplit_once('.').map(|(_, e)| e).filter(|e| !e.is_empty() && e.len() <= 4 && e.chars().all(|c| c.is_ascii_alphanumeric()));
    ext.map_or_else(|| "FILE".to_owned(), str::to_ascii_uppercase)
}

/// The second line of a row: progress while it runs, size and site once done.
fn status(it: &Item) -> String {
    let dot = " \u{00B7} ";
    match it.state {
        DownloadState::InProgress => {
            let size = dl::size_text(it.received, it.total, false);
            match dl::speed_eta(it.received, it.total, it.bytes_per_sec) {
                Some(s) => format!("{size}{dot}{s}"),
                None => size,
            }
        }
        DownloadState::Paused => format!("Paused{dot}{}", dl::size_text(it.received, it.total, false)),
        DownloadState::Complete if it.dangerous => "Not opened: this kind of file can harm your computer".to_owned(),
        DownloadState::Complete if !dl::file_exists(&it.location) => "Deleted or moved".to_owned(),
        DownloadState::Complete => {
            let size = dl::size_text(it.received, it.total, true);
            if it.host.is_empty() { size } else { format!("{size}{dot}{}", it.host) }
        }
        DownloadState::Cancelled => "Cancelled".to_owned(),
        DownloadState::Interrupted => it.error.unwrap_or("Failed").to_owned(),
    }
}

/// A 24 DIP icon button inside a row (stops the row's own click).
fn icon_button(id: (&'static str, usize), glyph: &'static str, tip: &'static str, p: &Pal, act: Rc<dyn Fn(&mut App)>) -> AnyElement {
    let hover = p.st.hover;
    div()
        .id(id)
        .size(px(26.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(p.r_btn))
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
        .tooltip(crate::tooltip::tooltip(tip))
        .child(crate::assets::icon(glyph, 15., p.text2))
        .on_click(move |_, _, cx| {
            cx.stop_propagation();
            act(cx);
        })
        .into_any_element()
}

fn tile(it: &Item, p: &Pal) -> AnyElement {
    let failed = matches!(it.state, DownloadState::Interrupted | DownloadState::Cancelled);
    let fg = if failed { p.danger } else { p.text2 };
    div()
        .size(px(34.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.))
        .bg(p.st.hover)
        .text_size(px(11.))
        .font_weight(FontWeight::BOLD)
        .text_color(fg)
        .child(SharedString::from(file_kind(&it.name)))
        .into_any_element()
}

fn progress_bar(f: Option<f32>, p: &Pal) -> AnyElement {
    div()
        .mt(px(5.))
        .h(px(3.))
        .w_full()
        .rounded_full()
        .bg(p.border)
        .child(div().h_full().rounded_full().bg(p.accent).w(relative(f.unwrap_or(0.08).clamp(0.02, 1.0))))
        .into_any_element()
}

fn row(it: &Item, ix: usize, p: &Pal) -> AnyElement {
    let id = it.id;
    let active = matches!(it.state, DownloadState::InProgress | DownloadState::Paused);
    let openable = it.state == DownloadState::Complete && !it.dangerous && dl::file_exists(&it.location);
    let mut actions: Vec<AnyElement> = Vec::new();
    match it.state {
        DownloadState::InProgress => {
            actions.push(icon_button(("dl-b-pause", ix), "pause", "Pause", p, Rc::new(move |cx| dl::pause(cx, id))));
            actions.push(icon_button(("dl-b-cancel", ix), "close", "Cancel", p, Rc::new(move |cx| dl::cancel(cx, id))));
        }
        DownloadState::Paused => {
            actions.push(icon_button(("dl-b-resume", ix), "play", "Resume", p, Rc::new(move |cx| dl::resume(cx, id))));
            actions.push(icon_button(("dl-b-cancel", ix), "close", "Cancel", p, Rc::new(move |cx| dl::cancel(cx, id))));
        }
        DownloadState::Complete if dl::file_exists(&it.location) => {
            let path = it.location.clone();
            actions.push(icon_button(("dl-b-show", ix), "folder", "Show in folder", p, Rc::new(move |_| dl::show_file_in_folder(&path))));
        }
        _ => {}
    }
    let hover = p.st.hover;
    let path = it.location.clone();
    let name_color = if openable || active { p.text } else { p.text2 };
    let status_color = if matches!(it.state, DownloadState::Interrupted) || it.dangerous { p.danger } else { p.text2 };
    let text = div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .child(div().truncate().text_color(name_color).font_weight(FontWeight::MEDIUM).child(SharedString::from(it.name.clone())))
        .child(
            div()
                .truncate()
                .text_size(px(veil_design::type_scale::SM))
                .text_color(status_color)
                .child(SharedString::from(status(it))),
        )
        .when(active, |d| d.child(progress_bar(dl::progress_fraction(it.received, it.total), p)));
    div()
        .id(("dl-b-row", ix))
        .flex()
        .items_center()
        .gap(px(10.))
        .px(px(8.))
        .py(px(7.))
        .rounded(px(6.))
        .when(openable, |d| {
            d.cursor_pointer().hover(move |s| s.bg(hover)).tooltip(crate::tooltip::tooltip("Open")).on_click(move |_, _, _| {
                if !dl::open_file(&path) {
                    tracing::warn!("could not open {}", path.display());
                }
            })
        })
        .child(tile(it, p))
        .child(text)
        .child(div().flex().flex_none().gap(px(2.)).children(actions))
        .into_any_element()
}

/// The Downloads button's content: its icon, a progress bar under it while `active` downloads
/// run (`f`: how far, `None` when a size is unknown), a dot when a finished download has not
/// been seen.
pub(super) fn glyph(fg: gpui::Hsla, icon: f32, active: usize, f: Option<f32>, unseen: bool, accent: gpui::Hsla) -> AnyElement {
        let n = active;
        let track = fg.opacity(0.25);
        div()
            .relative()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            // Quiet: the icon keeps its colour; only the thin bar under it moves.
            .child(crate::assets::icon("download", icon, fg))
            .when(n > 0, |d| {
                d.child(
                    div()
                        .absolute()
                        .bottom(px(2.))
                        .left(px(5.))
                        .right(px(5.))
                        .h(px(2.))
                        .rounded_full()
                        .bg(track)
                        .child(div().h_full().rounded_full().bg(accent).w(relative(f.unwrap_or(0.15).clamp(0.08, 1.0)))),
                )
            })
            .when(unseen, |d| d.child(div().absolute().top(px(3.)).right(px(3.)).size(px(6.)).rounded_full().bg(accent)))
            .into_any_element()
}

impl BrowserWindow {
    /// The bubble (open while `downloads_open`).
    pub(super) fn downloads_bubble(&mut self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.downloads_open {
            return None;
        }
        let theme = cx.theme().clone();
        let p = Pal::new(&theme);
        let t = crate::browser_window::RenaissanceTokens::from_theme(&theme).with_nero(&app::settings(cx).nero);
        let items = dl::items(cx, self.is_private());
        let (top, bottom, left) = place(self.downloads_anchor.get(), self.addr_anchor.get(), BUBBLE_W, window);

        let hover = p.st.hover;
        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .px(px(8.))
            .pb(px(4.))
            .child(div().font_weight(FontWeight::SEMIBOLD).child("Downloads"))
            .child(
                div()
                    .id("dl-b-folder")
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .px(px(8.))
                    .h(px(26.))
                    .rounded(px(p.r_btn))
                    .text_size(px(veil_design::type_scale::SM))
                    .text_color(p.text2)
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover))
                    .child(crate::assets::icon("folder", 14., p.text2))
                    .child("Open folder")
                    .on_click(|_, _, _| {
                        if !dl::open_download_folder() {
                            tracing::warn!("could not open the Downloads folder");
                        }
                    }),
            );
        let list = if items.is_empty() {
            div()
                .px(px(8.))
                .py(px(18.))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(6.))
                .text_color(p.text2)
                .child(crate::assets::icon("download", 22., p.text3))
                .child("Nothing downloaded yet")
                .into_any_element()
        } else {
            div()
                .id("dl-b-list")
                .max_h(px(LIST_MAX_H))
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .children(items.iter().enumerate().map(|(i, it)| row(it, i, &p)))
                .into_any_element()
        };
        let weak = cx.entity().downgrade();
        let all = div()
            .id("dl-b-all")
            .mt(px(4.))
            .h(px(32.))
            .px(px(8.))
            .flex()
            .items_center()
            .justify_between()
            .rounded(px(6.))
            .cursor_pointer()
            .hover(move |s| s.bg(hover))
            .child("Show all downloads")
            .child(crate::assets::icon("right", 14., p.text2))
            .on_click(move |_, window, cx| {
                let _ = weak.update(cx, |this, cx| {
                    this.close_surface(Surface::Downloads, false, window, cx);
                    this.open_internal(veil_core::routes::Route::Downloads, true, window, cx);
                });
            });
        let weak = cx.entity().downgrade();
        let measure = canvas(move |bounds, _, cx| overlays::report_overlay(&weak, Surface::Downloads, bounds, cx), |_, _, _, _| {})
            .absolute()
            .size_full()
            .top_0()
            .left_0();
        let panel = crate::nero_pop::surface(div().id("downloads-bubble").relative().w(px(BUBBLE_W)).flex().flex_col().p(px(8.)).pt(px(10.)), &t)
            .text_size(px(t.body()))
            .text_color(t.text)
            .occlude()
            .child(header)
            .child(list)
            .child(div().mx(px(8.)).mt(px(4.)).h(px(1.)).bg(t.line))
            .child(all)
            .child(measure);
        let mut host = div().absolute().left(px(left));
        host = match (top, bottom) {
            (Some(t), _) => host.top(px(t)),
            (_, Some(b)) => host.bottom(px(b)),
            _ => host,
        };
        Some(crate::nero_pop::enter(host.child(panel), "downloads-bubble-in", cx))
    }

    /// The card beside the Downloads button while a download just started or finished.
    pub(super) fn downloads_peek(&mut self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let it = (!self.downloads_open).then(|| dl::peek(cx, self.is_private())).flatten();
        let Some(it) = it else {
            self.set_occluder(Occluder::Peek, None);
            return None;
        };
        let theme = cx.theme().clone();
        let p = Pal::new(&theme);
        let t = crate::browser_window::RenaissanceTokens::from_theme(&theme).with_nero(&app::settings(cx).nero);
        let (top, bottom, left) = place(self.downloads_anchor.get(), self.addr_anchor.get(), PEEK_W, window);
        let vh = f32::from(window.viewport_size().height);
        let y = top.unwrap_or_else(|| vh - bottom.unwrap_or(0.0) - PEEK_H);
        self.set_occluder(Occluder::Peek, Some(chrome::physical_rect(Bounds::new(point(px(left), px(y)), size(px(PEEK_W), px(PEEK_H))), window)));

        let headline = match it.state {
            DownloadState::InProgress | DownloadState::Paused => "Downloading",
            DownloadState::Complete => "Download complete",
            DownloadState::Cancelled => "Download cancelled",
            DownloadState::Interrupted => "Download failed",
        };
        let done = it.state == DownloadState::Complete;
        let active = matches!(it.state, DownloadState::InProgress | DownloadState::Paused);
        let badge = if done {
            Some(crate::assets::icon("check", 14., p.accent).into_any_element())
        } else if matches!(it.state, DownloadState::Interrupted) {
            Some(crate::assets::icon("warning", 14., p.danger).into_any_element())
        } else {
            None
        };
        let weak = cx.entity().downgrade();
        let card = crate::nero_pop::surface(div().id("downloads-peek").w(px(PEEK_W)).h(px(PEEK_H)).flex().items_center().gap(px(10.)).px(px(10.)), &t)
            .text_size(px(t.body()))
            .text_color(t.text)
            .cursor_pointer()
            .occlude()
            .child(tile(&it, &p))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .text_size(px(veil_design::type_scale::SM))
                            .text_color(p.text2)
                            .children(badge)
                            .child(headline),
                    )
                    .child(div().truncate().font_weight(FontWeight::MEDIUM).child(SharedString::from(it.name.clone())))
                    .when(active, |d| d.child(progress_bar(dl::progress_fraction(it.received, it.total), &p))),
            )
            .on_click(move |_, window, cx| {
                dl::dismiss_peek(cx);
                let _ = weak.update(cx, |this, cx| {
                    if !this.downloads_open {
                        this.toggle_downloads(window, cx);
                    }
                });
            });
        let mut host = div().absolute().left(px(left));
        host = match (top, bottom) {
            (Some(t), _) => host.top(px(t)),
            (_, Some(b)) => host.bottom(px(b)),
            _ => host,
        };
        Some(crate::nero_pop::enter(host.child(card), ("downloads-peek-in", it.id.0 as usize), cx))
    }
}
