//! The update prompt: a small borderless window owned by the active browser window and kept
//! in its bottom-right corner (a separate top-level window, so it is never hidden behind the
//! engine's page window). Content follows the global updater status.

use std::rc::Rc;

use gpui::{Context, IntoElement, ParentElement, Render, Styled, Window, div, px, relative};

use super::{Info, Status};
use crate::settings_window::settings::controls::{Act, ButtonKind, Pal, button};
use crate::theme::{ThemeExt, font_family};

pub(crate) const CARD_W: f32 = 340.0;
pub(crate) const CARD_H: f32 = 140.0;

pub(super) struct Card;

fn bytes(n: u64) -> String {
    if n >= 1 << 30 {
        format!("{:.1} GB", n as f64 / (1u64 << 30) as f64)
    } else if n >= 1 << 20 {
        format!("{:.1} MB", n as f64 / (1u64 << 20) as f64)
    } else {
        format!("{} KB", n.div_ceil(1024))
    }
}

/// First non-empty line of the release notes, if any.
pub(super) fn first_line(notes: &str) -> Option<String> {
    notes.lines().map(str::trim).find(|l| !l.is_empty()).map(|l| l.trim_start_matches(['#', '-', '*', ' ']).to_string())
}

fn act(f: fn(&mut gpui::App)) -> Act {
    // Deferred: the handler may close the card window it is running in.
    Rc::new(move |_w, cx| cx.defer(f))
}

impl Render for Card {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let p = Pal::new(&theme);
        let status = super::status(cx);
        let version_of = |i: &Info| i.version.clone();

        let mut buttons = div().flex().items_center().gap(px(8.));
        let (title, detail, progress): (String, String, Option<f32>) = match &status {
            Status::Available(i) => {
                let detail = first_line(&i.notes).unwrap_or_else(|| format!("A new version is ready to download ({}).", bytes(i.size)));
                buttons = buttons
                    .child(button(("upd", 0usize), "Update", ButtonKind::Primary, true, &p, act(super::begin_download)))
                    .child(button(("upd", 1usize), "Later", ButtonKind::Normal, true, &p, act(super::later)))
                    .child(button(("upd", 2usize), "Skip this version", ButtonKind::Normal, true, &p, act(super::skip)));
                (format!("Unlisted {} is available", version_of(i)), detail, None)
            }
            Status::Downloading { info, done, total } => {
                let frac = if *total == 0 { 0.0 } else { (*done as f64 / *total as f64).clamp(0.0, 1.0) as f32 };
                buttons = buttons.child(button(("upd", 3usize), "Cancel", ButtonKind::Normal, true, &p, act(super::cancel_download)));
                (
                    format!("Downloading Unlisted {}", info.version),
                    format!("{} of {}  ({}%)", bytes(*done), bytes(*total), (frac * 100.0).floor() as u32),
                    Some(frac),
                )
            }
            Status::Ready(i) => {
                buttons = buttons
                    .child(button(("upd", 4usize), "Restart to update", ButtonKind::Primary, true, &p, act(super::restart)))
                    .child(button(("upd", 1usize), "Later", ButtonKind::Normal, true, &p, act(super::later)));
                (
                    format!("Unlisted {} is ready", version_of(i)),
                    "Verified. Your tabs come back after the restart.".to_string(),
                    Some(1.0),
                )
            }
            Status::DownloadFailed(msg) => {
                buttons = buttons
                    .child(button(("upd", 5usize), "Try again", ButtonKind::Primary, true, &p, act(super::begin_download)))
                    .child(button(("upd", 6usize), "Close", ButtonKind::Normal, true, &p, act(super::later)));
                ("The update did not finish".to_string(), msg.clone(), None)
            }
            _ => (String::new(), String::new(), None),
        };

        let ready = progress == Some(1.0);
        // Glyph tile: download arrow while fetching, check once verified.
        let tile = div()
            .size(px(32.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(veil_design::radius::CONTROL))
            .border_1()
            .border_color(p.st.border_strong)
            .bg(p.surface)
            .child(crate::assets::icon(if ready { "check" } else { "download" }, 16., if ready { p.st.success } else { p.text }));
        let text = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(2.))
            .child(div().font_weight(gpui::FontWeight::SEMIBOLD).text_size(px(p.size + 2.)).child(title))
            .child(div().h(px(36.)).overflow_hidden().text_color(p.text2).text_size(px(p.size - 1.)).line_height(px(18.)).child(detail));
        let head = div().flex().gap(px(12.)).child(tile).child(text);
        let cfg = crate::motion::config(cx);
        let mut body = div()
            .size_full()
            .flex()
            .flex_col()
            .gap(px(10.))
            .p(px(16.))
            .bg(p.elevated)
            .border_1()
            .border_color(p.border)
            .text_color(p.text)
            .font_family(font_family(&theme.typography.ui_font, false))
            .text_size(px(p.size))
            .child(crate::settings_window::settings::fx::enter(head, "update-card-head", 0, 6., veil_motion::Category::Menu, &cfg));
        if let Some(f) = progress {
            body = body.child(
                div()
                    .h(px(4.))
                    .w_full()
                    .flex_none()
                    .rounded_full()
                    .bg(p.st.border_strong)
                    .child(div().h_full().w(relative(f)).rounded_full().bg(if ready { p.st.success } else { p.accent })),
            );
        }
        body.child(div().flex_1()).child(buttons)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn byte_formatting() {
        assert_eq!(bytes(0), "0 KB");
        assert_eq!(bytes(1500), "2 KB");
        assert_eq!(bytes(5 * 1024 * 1024), "5.0 MB");
        assert_eq!(bytes(3 << 30), "3.0 GB");
    }

    #[test]
    fn notes_first_line() {
        assert_eq!(first_line(""), None);
        assert_eq!(first_line("\n\n  - Faster tabs\nMore"), Some("Faster tabs".into()));
        assert_eq!(first_line("## Highlights"), Some("Highlights".into()));
    }
}
