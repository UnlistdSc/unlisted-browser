//! Site permissions manager (spec A8.5 / A9.7) — `veil://permissions`.
//!
//! Remembered decisions are VEIL's own (D-017): the profile store for normal windows, an
//! in-memory map for private windows (see `permission_prompt`). This page lists them per
//! category (only permissions the engine can report), lets the user change one site to
//! Allow / Block / Ask, remove single decisions and reset everything. There are no
//! per-category defaults: every site asks until the user decides, and VEIL has no
//! mechanism that could make a default real.
//!
//! Frame as the library pages: header 56 (title, search, actions), rail, content (max 960).

use std::rc::Rc;

use gpui::{
    AnyElement, App, Context, Div, Entity, FocusHandle, Focusable, FontWeight, InteractiveElement, IntoElement,
    KeyDownEvent, ParentElement, Render, SharedString, Stateful, StatefulInteractiveElement, Styled, Subscription,
    Window, div, prelude::*, px,
};
use veil_engine::Permission;

use crate::permission_prompt::{self, Decision, model};
use crate::settings_window::settings::controls::{
    Act, ButtonKind, Pal, button, empty_state, interactive, label_small, note, segmented, tnum,
};
use crate::text_input::{TextInput, TextInputEvent};
use crate::theme::{ThemeExt, font_family};

/// Segmented-control ids: one per category so the animation state is per row.
const SEG_IDS: [&str; 18] = [
    "perm-seg-0", "perm-seg-1", "perm-seg-2", "perm-seg-3", "perm-seg-4", "perm-seg-5", "perm-seg-6", "perm-seg-7",
    "perm-seg-8", "perm-seg-9", "perm-seg-10", "perm-seg-11", "perm-seg-12", "perm-seg-13", "perm-seg-14",
    "perm-seg-15", "perm-seg-16", "perm-seg-17",
];

const RELOAD_NOTE: &str =
    "Changes apply to future requests. A permission an open page already has stays active until that page is reloaded.";

#[derive(Clone, PartialEq, Eq)]
enum Mode {
    Category,
    /// One origin, all categories.
    Detail(String),
}

pub(crate) struct PermissionsView {
    focus: FocusHandle,
    private: bool,
    search: Entity<TextInput>,
    query: String,
    cat: Permission,
    /// The user picked a category (otherwise the first non-empty one is shown).
    chosen: bool,
    mode: Mode,
    confirm_reset: bool,
    _subs: Vec<Subscription>,
}

/// Case-insensitive substring match; an empty query matches everything.
fn matches_query(origin: &str, query: &str) -> bool {
    let q = query.trim();
    q.is_empty() || origin.to_lowercase().contains(&q.to_lowercase())
}

impl PermissionsView {
    pub(crate) fn new(private: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        permission_prompt::ensure_loaded(cx);
        let search = cx.new(|cx| {
            let mut i = TextInput::new(window, cx);
            i.set_placeholder("Search sites", cx);
            i.set_chrome_height(34.0, cx);
            i
        });
        let _ = search.focus_handle(cx).tab_stop(true);
        let sub = cx.subscribe_in(&search, window, |this, input, ev: &TextInputEvent, _window, cx| match ev {
            TextInputEvent::Changed(t) => {
                if this.query != *t {
                    this.query = t.clone();
                    cx.notify();
                }
            }
            TextInputEvent::Cancelled => {
                this.query.clear();
                input.update(cx, |i, cx| i.set_text("", cx));
                cx.notify();
            }
            _ => {}
        });
        Self {
            focus: cx.focus_handle(),
            private,
            search,
            query: String::new(),
            cat: model::ALL[0],
            chosen: false,
            mode: Mode::Category,
            confirm_reset: false,
            _subs: vec![sub],
        }
    }

    fn act(cx: &Context<Self>, f: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static) -> Act {
        let this = cx.entity().downgrade();
        Rc::new(move |window, app| {
            this.update(app, |s, cx| f(s, window, cx)).ok();
        })
    }

    fn on_key(&mut self, ev: &KeyDownEvent, cx: &mut Context<Self>) {
        if ev.keystroke.key != "escape" {
            return;
        }
        if self.confirm_reset {
            self.confirm_reset = false;
        } else if self.mode != Mode::Category {
            self.mode = Mode::Category;
        } else {
            return;
        }
        cx.stop_propagation();
        cx.notify();
    }

    // ---- pieces -------------------------------------------------------------------------

    fn header(&self, all: &[Decision], p: &Pal, cx: &mut Context<Self>) -> Div {
        let mut h = div()
            .h(px(56.))
            .w_full()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(12.))
            .px(px(24.))
            .border_b_1()
            .border_color(p.border);
        match &self.mode {
            Mode::Category => {
                let ask = Self::act(cx, |this, _, cx| {
                    this.confirm_reset = true;
                    cx.notify();
                });
                h = h
                    .child(title_text("Site permissions", p))
                    .child(div().flex_1())
                    .child(div().w(px(280.)).min_w(px(120.)).flex_shrink().child(self.search.clone()))
                    .child(button("perm-reset-all", "Reset all\u{2026}", ButtonKind::Normal, !all.is_empty(), p, ask));
            }
            Mode::Detail(origin) => {
                let back = Self::act(cx, |this, _, cx| {
                    this.mode = Mode::Category;
                    cx.notify();
                });
                let o = origin.clone();
                let private = self.private;
                let reset = Self::act(cx, move |_, _, cx| permission_prompt::forget_origin(cx, private, &o));
                let has = all.iter().any(|d| d.origin == *origin);
                h = h
                    .child(button("perm-back", "Back", ButtonKind::Normal, true, p, back))
                    .child(div().min_w_0().truncate().child(title_text(origin.clone(), p)))
                    .child(div().flex_1())
                    .child(button("perm-reset-site", "Reset this site", ButtonKind::Normal, has, p, reset));
            }
        }
        h
    }

    fn confirm_bar(&self, p: &Pal, cx: &mut Context<Self>) -> Div {
        let cancel = Self::act(cx, |this, _, cx| {
            this.confirm_reset = false;
            cx.notify();
        });
        let private = self.private;
        let run = Self::act(cx, move |this, _, cx| {
            permission_prompt::reset_all(cx, private);
            this.confirm_reset = false;
            cx.notify();
        });
        let message = if self.private {
            "Reset all site permissions of private windows? Every site asks again."
        } else {
            "Reset all site permissions? Every allowed and blocked site asks again."
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .gap(px(12.))
            .mx(px(24.))
            .mt(px(8.))
            .px(px(12.))
            .py(px(8.))
            .rounded(px(p.r_input))
            .border_1()
            .border_color(p.border)
            .bg(p.elevated)
            .child(div().min_w_0().text_color(p.text).child(message))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .gap(px(8.))
                    .child(button("perm-confirm-cancel", "Cancel", ButtonKind::Normal, true, p, cancel))
                    .child(button("perm-confirm-run", "Reset all", ButtonKind::Danger, true, p, run)),
            )
    }

    fn rail(&self, all: &[Decision], p: &Pal, cx: &mut Context<Self>) -> Stateful<Div> {
        let mut rail = div()
            .id("perm-rail")
            .w(px(220.))
            .flex_none()
            .h_full()
            .flex()
            .flex_col()
            .gap(px(2.))
            .p(px(12.))
            .overflow_y_scroll()
            .bg(p.sidebar);
        for (i, perm) in model::ALL.iter().enumerate() {
            let perm = *perm;
            let count = all.iter().filter(|d| d.permission == perm).count();
            let selected = self.mode == Mode::Category && self.cat == perm;
            let act = Self::act(cx, move |this, _, cx| {
                this.cat = perm;
                this.chosen = true;
                this.mode = Mode::Category;
                cx.notify();
            });
            rail = rail.child(rail_item(("perm-cat", i), model::title(perm), count, selected, p, act));
        }
        rail
    }

    fn category_content(&self, all: &[Decision], p: &Pal, cx: &mut Context<Self>) -> Div {
        let cat = self.cat;
        let in_cat: Vec<&Decision> = all.iter().filter(|d| d.permission == cat).collect();
        let shown: Vec<&Decision> = in_cat.iter().copied().filter(|d| matches_query(&d.origin, &self.query)).collect();
        let mut col = div().flex().flex_col().gap(px(16.)).child(heading_text(model::title(cat), p));
        if in_cat.is_empty() {
            return col.child(empty_state(
                format!("No sites remembered for {}", model::title(cat).to_lowercase()),
                Some("Sites ask when they need it."),
                p,
            ));
        }
        if shown.is_empty() {
            return col.child(empty_state("No sites match your search", None, p));
        }
        for (allowed, label, base) in [(true, "Allowed", 0usize), (false, "Blocked", 10_000usize)] {
            let rows: Vec<&&Decision> = shown.iter().filter(|d| d.allow == allowed).collect();
            if rows.is_empty() {
                continue;
            }
            let mut section = div().flex().flex_col().child(div().pb(px(4.)).child(tnum(label_small(
                SharedString::from(format!("{label} ({})", rows.len())),
                p,
            ))));
            for (i, d) in rows.into_iter().enumerate() {
                let origin = d.origin.clone();
                let open_origin = origin.clone();
                let open = Self::act(cx, move |this, _, cx| {
                    this.mode = Mode::Detail(open_origin.clone());
                    cx.notify();
                });
                let private = self.private;
                let remove = Self::act(cx, move |_, _, cx| permission_prompt::forget(cx, private, &origin, cat));
                section = section.child(origin_row(base + i, &d.origin, p, open, remove));
            }
            col = col.child(section);
        }
        col.child(note(RELOAD_NOTE, p))
    }

    fn detail_content(&self, origin: &str, all: &[Decision], p: &Pal, cx: &mut Context<Self>) -> Div {
        let mut col = div().flex().flex_col().gap(px(2.)).child(note(RELOAD_NOTE, p));
        for (i, perm) in model::ALL.iter().enumerate() {
            let perm = *perm;
            let state = all.iter().find(|d| d.origin == origin && d.permission == perm).map(|d| d.allow);
            let selected = match state {
                Some(true) => 0,
                Some(false) => 1,
                None => 2,
            };
            let private = self.private;
            let acts: Vec<Act> = [Some(true), Some(false), None]
                .into_iter()
                .map(|choice| {
                    let origin = origin.to_owned();
                    Self::act(cx, move |_, _, cx| match choice {
                        Some(allow) => permission_prompt::set_decision(cx, private, &origin, perm, allow),
                        None => permission_prompt::forget(cx, private, &origin, perm),
                    })
                })
                .collect();
            col = col.child(
                div()
                    .h(px(40.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .child(div().min_w_0().truncate().text_color(p.text).child(model::title(perm)))
                    .child(segmented(SEG_IDS[i], &["Allow", "Block", "Ask"], selected, true, 56.0, p, acts)),
            );
        }
        col
    }
}

fn title_text(text: impl Into<SharedString>, p: &Pal) -> Div {
    heading_text(text, p)
}

fn heading_text(text: impl Into<SharedString>, p: &Pal) -> Div {
    div().text_size(px(15.)).line_height(px(22.)).font_weight(if crate::browser_window::renaissance_enabled() { FontWeight::MEDIUM } else { FontWeight::SEMIBOLD }).text_color(p.text).child(text.into())
}

/// Rail row (36): label and count; the selected row is filled.
fn rail_item(id: (&'static str, usize), label: &str, count: usize, selected: bool, p: &Pal, act: Act) -> Stateful<Div> {
    let (hover, sel) = (p.st.hover, p.st.selected);
    let el = div()
        .id(id)
        .h(px(36.))
        .px(px(8.))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.))
        .rounded(px(p.r_btn))
        .border_1()
        .border_color(gpui::transparent_black())
        .text_color(if selected { p.text } else { p.text2 })
        .when(selected, move |d| d.bg(sel).font_weight(FontWeight::MEDIUM))
        .when(!selected, move |d| d.hover(move |s| s.bg(hover)))
        .child(div().min_w_0().truncate().child(SharedString::from(label.to_owned())))
        .child(tnum(div().text_size(px(12.)).text_color(p.text3).child(SharedString::from(count.to_string()))));
    interactive(el, true, p, act)
}

/// Flat origin row (36): the origin opens its detail, Remove forgets the decision.
fn origin_row(ix: usize, origin: &str, p: &Pal, open: Act, remove: Act) -> Div {
    let hover = p.st.hover;
    let name = div()
        .id(("perm-origin", ix))
        .flex_1()
        .min_w_0()
        .h_full()
        .flex()
        .items_center()
        .px(px(4.))
        .rounded(px(p.r_btn))
        .border_1()
        .border_color(gpui::transparent_black())
        .text_color(p.text)
        .hover(move |s| s.bg(hover))
        .child(div().truncate().child(SharedString::from(origin.to_owned())));
    // Remove is revealed on hover; the same decision can be reset from the site's detail page
    // (Ask), which stays keyboard reachable through the origin link.
    let remove_btn = div()
        .flex_none()
        .child(button(("perm-remove", ix), "Remove", ButtonKind::Normal, true, p, remove))
        .invisible()
        .group_hover("perm-row", |s| s.visible());
    div()
        .group("perm-row")
        .h(px(40.))
        .flex()
        .items_center()
        .gap(px(8.))
        .child(interactive(name, true, p, open))
        .child(remove_btn)
}

impl Focusable for PermissionsView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for PermissionsView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let p = crate::library_window::pal(&theme);
        let loaded = self.private || permission_prompt::is_loaded(cx);
        let all = permission_prompt::decisions(cx, self.private);
        if !self.chosen
            && loaded
            && let Some(first) = model::ALL.iter().find(|c| all.iter().any(|d| d.permission == **c))
        {
            self.cat = *first;
        }

        let status: Option<&str> = if self.private {
            Some("Private window: decisions are kept in memory only and forgotten when the last private window closes.")
        } else if !permission_prompt::persistent(cx) {
            Some("The profile store is unavailable: decisions last until you quit Unlisted.")
        } else {
            None
        };

        let body: AnyElement = if !loaded {
            note("Loading\u{2026}", &p).into_any_element()
        } else {
            match self.mode.clone() {
                Mode::Category => self.category_content(&all, &p, cx).into_any_element(),
                Mode::Detail(origin) => self.detail_content(&origin, &all, &p, cx).into_any_element(),
            }
        };
        let content = div().flex_1().min_w_0().min_h(px(0.)).flex().justify_center().child(
            div()
                .id("perm-content")
                .w_full()
                .max_w(px(960.))
                .h_full()
                .flex()
                .flex_col()
                .gap(px(12.))
                .px(px(32.))
                .py(px(16.))
                .overflow_y_scroll()
                .children(status.map(|s| note(s, &p)))
                .child(body),
        );

        let mut root = div()
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .bg(p.surface)
            .text_color(p.text)
            .font_family(font_family(&theme.typography.ui_font, false))
            .text_size(px(p.size))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _window, cx| this.on_key(ev, cx)))
            .child(self.header(&all, &p, cx));
        if self.confirm_reset {
            root = root.child(self.confirm_bar(&p, cx));
        }
        root.child(div().flex_1().min_h(px(0.)).flex().child(self.rail(&all, &p, cx)).child(content))
    }
}

#[cfg(test)]
mod tests {
    use super::matches_query;

    #[test]
    fn search_matches_substrings_ignoring_case() {
        assert!(matches_query("https://Meet.Example", ""));
        assert!(matches_query("https://meet.example", "  MEET "));
        assert!(matches_query("https://meet.example", "example"));
        assert!(!matches_query("https://meet.example", "other"));
    }
}
