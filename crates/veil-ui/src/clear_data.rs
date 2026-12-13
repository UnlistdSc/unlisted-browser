//! "Clear browsing data" modal (spec A9.10).
//!
//! Contract for the shell: create with `ClearDataModal::new(storage, private, cx)`, render it
//! as a full-size layer over the window (it draws its own scrim and centres a 480 px card),
//! and drop it when it emits `ClearDataEvent::Closed`. The modal does the clearing itself:
//! veil-storage for history, the in-memory download list for download records and
//! `app::clear_engine_data` for cookies / cache / site permissions (the latter also forgets
//! VEIL's remembered per-site decisions via `permission_prompt::clear_for_data`).

use std::rc::Rc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use gpui::{
    Animation, AnimationExt, App, Context, EventEmitter, FocusHandle, Focusable, FontWeight, InteractiveElement, IntoElement,
    KeyDownEvent, ParentElement, Render, SharedString, StatefulInteractiveElement, Styled, Window, black, div, px,
    relative,
};
use veil_engine::{ClearDataSpec, StorageContext};

use crate::app::AppState;
use crate::settings_window::settings::controls::{Act, ButtonKind, Pal, button, checkbox, error_text, label_small, note, segmented};
use crate::theme::{ThemeExt, font_family};

pub enum ClearDataEvent {
    Closed,
}

// ---- pure logic -------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Range {
    Hour,
    Day,
    Week,
    Month,
    All,
}

impl Range {
    const ALL: [Range; 5] = [Range::Hour, Range::Day, Range::Week, Range::Month, Range::All];

    fn label(self) -> &'static str {
        match self {
            Range::Hour => "Last hour",
            Range::Day => "24 hours",
            Range::Week => "7 days",
            Range::Month => "4 weeks",
            Range::All => "All time",
        }
    }

    /// Unix ms from which data is cleared; `None` = everything.
    fn since(self, now_ms: i64) -> Option<i64> {
        const HOUR: i64 = 3_600_000;
        let back = match self {
            Range::Hour => HOUR,
            Range::Day => 24 * HOUR,
            Range::Week => 7 * 24 * HOUR,
            Range::Month => 28 * 24 * HOUR,
            Range::All => return None,
        };
        Some(now_ms - back)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Cat {
    History,
    Cookies,
    Cache,
    Downloads,
    Permissions,
}

impl Cat {
    fn label(self) -> &'static str {
        match self {
            Cat::History => "History",
            Cat::Cookies => "Cookies and site data",
            Cat::Cache => "Cached files",
            Cat::Downloads => "Download history",
            Cat::Permissions => "Site permissions",
        }
    }

}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Failure {
    cat: Cat,
    reason: String,
    /// The category cannot be cleared for the chosen time range (only for all time).
    range_unsupported: bool,
}

/// Whether the engine's answer says the time range (not the category) is the problem.
fn range_unsupported(failed: &[String], since: Option<i64>) -> bool {
    since.is_some()
        && failed.iter().any(|f| {
            let f = f.to_lowercase();
            f.contains("range") || f.contains("unsupported") || f.contains("not supported")
        })
}

fn describe(failed: &[String]) -> String {
    if failed.iter().any(|f| f.to_lowercase().contains("not implemented")) {
        return "Not available in this build yet.".into();
    }
    let text = failed.join(", ");
    if text.is_empty() { "It could not be cleared.".into() } else { text }
}

fn engine_failure(cat: Cat, failed: Vec<String>, since: Option<i64>) -> Option<Failure> {
    if failed.is_empty() {
        return None;
    }
    let unsupported = range_unsupported(&failed, since);
    let reason = if unsupported { "This time range isn't supported for it.".into() } else { describe(&failed) };
    Some(Failure { cat, reason, range_unsupported: unsupported })
}

fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

// ---- modal -------------------------------------------------------------------------------

enum Phase {
    Form,
    Clearing,
    /// Some categories failed; the rest was cleared.
    Result,
}

pub struct ClearDataModal {
    pub storage: StorageContext,
    pub private: bool,
    range: Range,
    history: bool,
    cookies: bool,
    cache: bool,
    downloads: bool,
    permissions: bool,
    phase: Phase,
    pending: usize,
    failures: Vec<Failure>,
    root: FocusHandle,
    cancel: FocusHandle,
    clear: FocusHandle,
    needs_focus: bool,
}

impl ClearDataModal {
    pub fn new(storage: StorageContext, private: bool, cx: &mut Context<Self>) -> Self {
        Self {
            storage,
            private,
            range: Range::Hour,
            history: !private,
            cookies: false,
            cache: true,
            downloads: false,
            permissions: false,
            phase: Phase::Form,
            pending: 0,
            failures: Vec::new(),
            root: cx.focus_handle(),
            cancel: cx.focus_handle(),
            clear: cx.focus_handle(),
            needs_focus: true,
        }
    }

    fn selected(&self) -> Vec<Cat> {
        let mut v = Vec::new();
        if self.history && !self.private {
            v.push(Cat::History);
        }
        if self.cookies {
            v.push(Cat::Cookies);
        }
        if self.cache {
            v.push(Cat::Cache);
        }
        if self.downloads {
            v.push(Cat::Downloads);
        }
        if self.permissions {
            v.push(Cat::Permissions);
        }
        v
    }

    fn act(cx: &Context<Self>, f: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static) -> Act {
        let this = cx.entity().downgrade();
        Rc::new(move |window, app| {
            this.update(app, |s, cx| f(s, window, cx)).ok();
        })
    }

    /// Escape forwarded from the window: closes unless a clearing job is running.
    pub(crate) fn request_close(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.phase, Phase::Clearing) {
            self.close(cx);
        }
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        cx.emit(ClearDataEvent::Closed);
    }

    fn start(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.phase, Phase::Form) {
            return;
        }
        let since = self.range.since(now_ms());
        let jobs: Vec<(Cat, Option<i64>)> = self.selected().into_iter().map(|c| (c, since)).collect();
        if jobs.is_empty() {
            return;
        }
        self.failures.clear();
        self.run(jobs, cx);
    }

    /// Runs `jobs`; `self.failures` keeps what failed earlier and is not part of `jobs`.
    fn run(&mut self, jobs: Vec<(Cat, Option<i64>)>, cx: &mut Context<Self>) {
        if self.pending > 0 {
            return; // never dispatch twice
        }
        self.failures.retain(|f| !jobs.iter().any(|(c, _)| *c == f.cat));
        self.phase = Phase::Clearing;
        self.needs_focus = true;
        self.pending = jobs.len();
        cx.notify();
        for (cat, since) in jobs {
            match cat {
                Cat::History => self.clear_history(since, cx),
                Cat::Downloads => {
                    crate::downloads::clear_completed(cx, since, self.private, false);
                    self.job_done(None, cx);
                }
                Cat::Cookies | Cat::Cache | Cat::Permissions => self.clear_engine(cat, since, cx),
            }
        }
    }

    fn clear_history(&mut self, since: Option<i64>, cx: &mut Context<Self>) {
        let fail = |reason: &str, unsupported: bool| Failure { cat: Cat::History, reason: reason.into(), range_unsupported: unsupported };
        let Some(store) = cx.global::<AppState>().storage.clone() else {
            let f = fail("The profile store is unavailable.", false);
            self.job_done(Some(f), cx);
            return;
        };
        store.clear_history_since(since);
        // Site icons are kept per site, not per visit: any history clear removes them all.
        crate::favicons::clear(cx);
        let rx = store.flush();
        cx.spawn(async move |this, cx| {
            let ok = rx.recv().await.is_ok();
            this.update(cx, |this, cx| {
                let f = (!ok).then(|| fail("The profile store did not confirm the change.", false));
                this.job_done(f, cx);
            })
            .ok();
        })
        .detach();
    }

    fn clear_engine(&mut self, cat: Cat, since: Option<i64>, cx: &mut Context<Self>) {
        if cat == Cat::Permissions {
            // VEIL's remembered decisions (D-017): profile store for normal windows, the
            // in-memory map for private ones. The engine reset below covers the rest.
            crate::permission_prompt::clear_for_data(cx, self.private, since);
        }
        let spec = ClearDataSpec {
            since_unix_ms: since,
            cookies_and_site_data: cat == Cat::Cookies,
            cache: cat == Cat::Cache,
            site_permissions: cat == Cat::Permissions,
        };
        let this = cx.entity().downgrade();
        crate::app::clear_engine_data(
            cx,
            self.storage.clone(),
            spec,
            Box::new(move |failed, app: &mut App| {
                this.update(app, |m, cx| m.job_done(engine_failure(cat, failed, since), cx)).ok();
            }),
        );
    }

    fn job_done(&mut self, failure: Option<Failure>, cx: &mut Context<Self>) {
        self.failures.extend(failure);
        self.pending = self.pending.saturating_sub(1);
        if self.pending > 0 {
            return;
        }
        if self.failures.is_empty() {
            crate::toast::show(cx, "Browsing data cleared", crate::toast::ToastKind::Success, None);
            self.close(cx);
        } else {
            self.phase = Phase::Result;
            self.needs_focus = true;
            cx.notify();
        }
    }

    fn retry(&mut self, cx: &mut Context<Self>) {
        let since = self.range.since(now_ms());
        let jobs: Vec<_> = self.failures.iter().filter(|f| !f.range_unsupported).map(|f| (f.cat, since)).collect();
        if !jobs.is_empty() {
            self.run(jobs, cx);
        }
    }

    fn clear_all_time(&mut self, cat: Cat, cx: &mut Context<Self>) {
        self.run(vec![(cat, None)], cx);
    }

    fn on_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let m = ev.keystroke.modifiers;
        match ev.keystroke.key.as_str() {
            "escape" => {
                if !matches!(self.phase, Phase::Clearing) {
                    self.close(cx);
                }
            }
            "tab" if !m.control && !m.alt => {
                if m.shift {
                    window.focus_prev();
                } else {
                    window.focus_next();
                }
                // Focus stays inside the modal.
                if !self.root.contains_focused(window, cx) {
                    window.focus(if m.shift { &self.clear } else { &self.cancel });
                }
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    // ---- rendering ----

    fn check_row(&self, id: &'static str, cat: Cat, on: bool, p: &Pal, cx: &mut Context<Self>) -> gpui::Div {
        let toggle = Self::act(cx, move |this, _, cx| {
            match cat {
                Cat::History => this.history = !this.history,
                Cat::Cookies => this.cookies = !this.cookies,
                Cat::Cache => this.cache = !this.cache,
                Cat::Downloads => this.downloads = !this.downloads,
                Cat::Permissions => this.permissions = !this.permissions,
            }
            cx.notify();
        });
        let t2 = toggle.clone();
        div()
            .flex()
            .items_center()
            .gap(px(10.))
            .h(px(28.))
            .child(checkbox(id, on, true, p, toggle))
            .child(
                div()
                    .id((id, 1usize))
                    .flex_1()
                    .cursor_pointer()
                    .text_color(p.text)
                    .on_click(move |_, window, cx| t2(window, cx))
                    .child(cat.label()),
            )
    }

    fn progress_bar(&self, p: &Pal, cx: &App) -> gpui::AnyElement {
        let track = div().h(px(3.)).w_full().rounded_full().bg(p.border).overflow_hidden().relative();
        let calm = crate::motion::config(cx).duration(veil_motion::Category::Hover).is_zero();
        if calm {
            // Reduced motion: a static partial bar still reads as "working".
            return track.child(div().h_full().w(relative(0.4)).rounded_full().bg(p.accent)).into_any_element();
        }
        let accent = p.accent;
        track
            .child(
                div().absolute().top_0().h_full().w(relative(0.3)).rounded_full().bg(accent).with_animation(
                    "clear-progress",
                    Animation::new(Duration::from_millis(1200)).repeat(),
                    |d, t| d.left(relative(-0.3 + 1.3 * t)),
                ),
            )
            .into_any_element()
    }
}

impl EventEmitter<ClearDataEvent> for ClearDataModal {}

impl Focusable for ClearDataModal {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.root.clone()
    }
}

impl Render for ClearDataModal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let p = Pal::new(&theme);
        if self.needs_focus {
            self.needs_focus = false;
            // Cancel owns the default focus; during clearing the card itself keeps it.
            window.focus(if matches!(self.phase, Phase::Clearing) { &self.root } else { &self.cancel });
        }
        let busy = matches!(self.phase, Phase::Clearing);

        let mut body = div().flex().flex_col().gap(px(4.)).px(px(20.)).pb(px(8.));
        #[allow(clippy::needless_late_init)]
        let footer;
        match self.phase {
            Phase::Form | Phase::Clearing => {
                let scope = if self.private { "This private window only." } else { "Current profile." };
                body = body.child(note(scope, &p));

                let sel = Range::ALL.iter().position(|r| *r == self.range).unwrap_or(0);
                let acts: Vec<Act> = Range::ALL
                    .iter()
                    .map(|r| {
                        let r = *r;
                        Self::act(cx, move |this, _, cx| {
                            if !matches!(this.phase, Phase::Clearing) {
                                this.range = r;
                                cx.notify();
                            }
                        })
                    })
                    .collect();
                body = body
                    .child(div().mt(px(8.)).mb(px(4.)).child(label_small("Time range", &p)))
                    .child(segmented("clear-range", &Range::ALL.map(Range::label), sel, !busy, 82.0, &p, acts));
                body = body.child(div().mt(px(12.)).mb(px(2.)).child(label_small("Data", &p)));
                let items: [(&'static str, Cat, bool); 5] = [
                    ("clear-history", Cat::History, self.history),
                    ("clear-cookies", Cat::Cookies, self.cookies),
                    ("clear-cache", Cat::Cache, self.cache),
                    ("clear-downloads", Cat::Downloads, self.downloads),
                    ("clear-perms", Cat::Permissions, self.permissions),
                ];
                for (id, cat, on) in items {
                    if cat == Cat::History && self.private {
                        continue; // private windows keep no history
                    }
                    let row = self.check_row(id, cat, on, &p, cx);
                    body = body.child(if busy { row.opacity(0.5) } else { row });
                }
                if self.cookies {
                    body = body.child(div().mt(px(4.)).child(note("Clearing cookies signs you out of most sites.", &p)));
                }
                body = body.child(div().mt(px(4.)).child(note("Downloaded files are not deleted.", &p)));
                if busy {
                    body = body.child(div().mt(px(12.)).child(self.progress_bar(&p, cx)));
                }
                let none = self.selected().is_empty();
                let cancel = button("clear-cancel", "Cancel", ButtonKind::Normal, !busy, &p, Self::act(cx, |this, _, cx| this.close(cx)))
                    .track_focus(&self.cancel);
                let go = button(
                    "clear-go",
                    if busy { "Clearing\u{2026}" } else { "Clear data" },
                    ButtonKind::Danger,
                    !busy && !none,
                    &p,
                    Self::act(cx, |this, _, cx| this.start(cx)),
                )
                .track_focus(&self.clear);
                footer = div().flex().justify_end().gap(px(8.)).child(cancel).child(go);
            }
            Phase::Result => {
                body = body.child(div().text_color(p.text).child("Some data could not be cleared. Everything else was cleared."));
                for (i, f) in self.failures.clone().into_iter().enumerate() {
                    let mut row = div().flex().items_center().justify_between().gap(px(12.)).min_h(px(36.)).child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .child(div().text_color(p.text).font_weight(FontWeight::MEDIUM).child(f.cat.label()))
                            .child(error_text(SharedString::from(f.reason.clone()), &p)),
                    );
                    if f.range_unsupported {
                        let cat = f.cat;
                        let act = Self::act(cx, move |this, _, cx| this.clear_all_time(cat, cx));
                        row = row.child(button(("clear-all-time", i), "Clear all time", ButtonKind::Normal, true, &p, act));
                    }
                    body = body.child(row);
                }
                let retryable = self.failures.iter().any(|f| !f.range_unsupported);
                let close = button("clear-close", "Close", ButtonKind::Normal, true, &p, Self::act(cx, |this, _, cx| this.close(cx)))
                    .track_focus(&self.cancel);
                let retry = button("clear-retry", "Retry", ButtonKind::Normal, retryable, &p, Self::act(cx, |this, _, cx| this.retry(cx)))
                    .track_focus(&self.clear);
                footer = div().flex().justify_end().gap(px(8.)).child(close).child(retry);
            }
        }

        let card = div()
            .w(px(480.))
            .max_w(relative(0.95))
            .flex()
            .flex_col()
            .rounded(px(p.r_dialog))
            .border_1()
            .border_color(p.border)
            .bg(p.elevated)
            .shadow(crate::settings_window::settings::fx::shadow(3, &p))
            .text_color(p.text)
            .font_family(font_family(&theme.typography.ui_font, false))
            .text_size(px(p.size))
            .child(
                div()
                    .px(px(20.))
                    .pt(px(20.))
                    .pb(px(8.))
                    .text_size(px(15.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.text)
                    .child("Clear browsing data"),
            )
            .child(body)
            .child(div().px(px(20.)).pt(px(12.)).pb(px(16.)).child(footer))
            // Clicks on the card never reach the scrim.
            .occlude();

        div()
            .id("clear-data-modal")
            .size_full()
            .track_focus(&self.root)
            .tab_group()
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| this.on_key(ev, window, cx)))
            .absolute()
            .top_0()
            .left_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(black().opacity(0.5))
            .occlude()
            .child(crate::settings_window::settings::fx::enter(card, "clear-data-card", 0, 10., veil_motion::Category::Dialog, &crate::motion::config(cx)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn since_ranges() {
        let now = 1_000_000_000_000;
        assert_eq!(Range::All.since(now), None);
        assert_eq!(Range::Hour.since(now), Some(now - 3_600_000));
        assert_eq!(Range::Month.since(now), Some(now - 28 * 86_400_000));
    }

    #[test]
    fn engine_failures_are_classified() {
        assert_eq!(engine_failure(Cat::Cache, vec![], None), None);
        let f = engine_failure(Cat::Cache, vec!["not implemented".into()], Some(5)).unwrap();
        assert!(!f.range_unsupported);
        assert_eq!(f.reason, "Not available in this build yet.");
        let f = engine_failure(Cat::Cookies, vec!["time range unsupported".into()], Some(5)).unwrap();
        assert!(f.range_unsupported);
        // All time can never be a range problem.
        let f = engine_failure(Cat::Cookies, vec!["time range unsupported".into()], None).unwrap();
        assert!(!f.range_unsupported);
    }

}
