//! Bodies of the steps after the welcome. Every choice writes the live settings, so the browser
//! around this page previews it. Colours, corners, text size and motion are not asked one by
//! one: a scene sets the look, the rest lives in Settings, so the first run stays short.

use std::rc::Rc;

use gpui::{
    AnyElement, Context, Div, FontWeight, InteractiveElement, IntoElement, ParentElement, SharedString, Stateful, Styled, div,
    prelude::*, px, transparent_black,
};
use veil_core::settings::{Layout, Settings};
use veil_platform::default_browser::{self, DefaultStatus};

use super::import_step::{self, Phase};
use super::view::{Onboarding, Step, choice_card, step_frame};
use crate::settings_window::settings::controls::{Act, ButtonKind, Pal, button, interactive, toggle};

fn set(f: impl Fn(&mut Settings) + 'static) -> Act {
    Rc::new(move |_, cx| {
        crate::app::update_settings(cx, |s| f(s));
    })
}

fn section_label(text: &'static str, p: &Pal) -> Div {
    div().text_size(px(12.0)).font_weight(FontWeight::SEMIBOLD).text_color(p.text3).child(text)
}


fn check_row(id: &'static str, label: &str, checked: bool, enabled: bool, p: &Pal, act: Act) -> Stateful<Div> {
    let boxed = div()
        .size(px(16.0))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(veil_design::radius::CONTROL))
        .border_1()
        .border_color(if checked { p.text } else { p.text3 })
        .bg(if checked { p.text } else { transparent_black() })
        .when(checked, |d| d.child(crate::assets::icon("check", 12.0, p.surface)));
    let row = div()
        .id(id)
        .h(px(32.0))
        .px(px(4.0))
        .flex()
        .items_center()
        .gap(px(10.0))
        .rounded(px(veil_design::radius::CONTROL))
        .border_1()
        .border_color(transparent_black())
        .text_size(px(13.0))
        .text_color(p.text)
        .child(boxed)
        .child(SharedString::from(label.to_owned()));
    interactive(row, enabled, p, act)
}

impl Onboarding {
    pub(super) fn step_body(&mut self, step: Step, p: &Pal, cx: &mut Context<Self>) -> AnyElement {
        match step {
            // Written on the photograph (`hero`).
            Step::Welcome => div().into_any_element(),
            Step::Scene => self.scene(p, cx),
            Step::Import => self.import_step(p, cx),
            Step::Layout => self.layout(p, cx),
            Step::Done => self.done(p, cx),
        }
    }

    /// The last step: the default-browser choice (Windows makes the user confirm it in
    /// Settings) and the way out.
    fn done(&mut self, p: &Pal, cx: &mut Context<Self>) -> AnyElement {
        let this = cx.entity().downgrade();
        let status = self.default_status;
        let explain = match status {
            DefaultStatus::Default => "Unlisted is your default browser. Links from other apps open here.",
            DefaultStatus::Registered => "Windows asks you to confirm this yourself: choose Unlisted on the Default apps page.",
            DefaultStatus::NotRegistered => "Windows asks you to confirm this yourself: Unlisted registers, then opens the Default apps page where you choose it.",
        };
        let set_default = self.act(move |_, cx| {
            let _ = this.update(cx, |s, cx| {
                s.default_note = match std::env::current_exe().and_then(|exe| default_browser::register(&exe)) {
                    Ok(()) => {
                        s.default_status = default_browser::status();
                        Some(if default_browser::open_default_apps_settings() {
                            ("Windows Settings is open. Choose Unlisted there; this page updates when you come back.".into(), false)
                        } else {
                            ("Open Windows Settings, Apps, Default apps, and choose Unlisted.".into(), false)
                        })
                    }
                    Err(e) => Some((format!("Could not register Unlisted: {e}"), true)),
                };
                cx.notify();
            });
        });
        // The column's own width: wrapped text inside a wider box is measured as one line, and
        // what follows then sits on it.
        let default_row = div()
            .w_full()
            .py(px(16.0))
            .border_t_1()
            .border_b_1()
            .border_color(p.border)
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(section_label("Default browser", p))
            .child(div().text_size(px(13.0)).line_height(px(20.0)).text_color(p.text2).child(explain))
            .when(status != DefaultStatus::Default, |d| {
                let label = if status == DefaultStatus::Registered { "Open Default apps" } else { "Set as default" };
                d.child(div().mt(px(8.0)).flex().child(button("default-set", label, ButtonKind::Normal, true, p, set_default)))
            })
            .when_some(self.default_note.clone(), |d, (text, error)| {
                d.child(
                    div()
                        .mt(px(4.0))
                        .text_size(px(12.0))
                        .line_height(px(18.0))
                        .text_color(if error { p.danger } else { p.text3 })
                        .child(SharedString::from(text)),
                )
            });
        // Search: the engine and the suggestions switch (suggestions send what is typed in the
        // address bar to the engine, so the first run discloses and asks).
        let st = crate::app::settings(cx).clone();
        let current = st.search_engine();
        let chips = st.engines().into_iter().enumerate().map(|(i, e)| {
            let id = e.id.clone();
            let selected = e.id == current.id;
            let chip = div()
                .id(("engine", i))
                .h(px(28.0))
                .px(px(12.0))
                .flex()
                .items_center()
                .rounded_full()
                .border_1()
                .border_color(if selected { p.accent } else { p.st.border_strong })
                .text_size(px(12.0))
                .text_color(if selected { p.text } else { p.text2 })
                .child(SharedString::from(e.name.clone()));
            interactive(chip, true, p, set(move |s| s.search_engine = id.clone()))
        });
        let search_row = div()
            .w_full()
            .py(px(16.0))
            .border_t_1()
            .border_color(p.border)
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(section_label("Search", p))
            .child(div().flex().flex_wrap().gap(px(8.0)).children(chips))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(16.0))
                    .child(div().text_size(px(13.0)).text_color(p.text).child("Show search suggestions"))
                    .child(toggle("search-suggestions", st.search_suggestions, true, p, set(|s| s.search_suggestions = !s.search_suggestions))),
            )
            .child(div().text_size(px(12.0)).line_height(px(18.0)).text_color(p.text3).child(SharedString::from(format!(
                "What you type in the address bar is sent to {} for suggestions. Never in private windows.",
                current.name
            ))));
        let body = div().flex().flex_col().child(search_row).child(default_row);
        step_frame("You\u{2019}re all set", "Two last things. Everything can be changed later in Settings.", body, p).into_any_element()
    }

    // ------------------------------------------------------------------------------ import

    fn import_step(&mut self, p: &Pal, cx: &mut Context<Self>) -> AnyElement {
        let this = cx.entity().downgrade();
        let body: AnyElement = match &self.import.profiles {
            None => div().text_size(px(13.0)).text_color(p.text3).child("Looking for browsers\u{2026}").into_any_element(),
            Some(v) if v.is_empty() => div()
                .h(px(160.0))
                .flex()
                .flex_col()
                .items_start()
                .justify_center()
                .gap(px(6.0))
                .child(div().text_size(px(15.0)).font_weight(FontWeight::MEDIUM).text_color(p.text).child("No other browsers found"))
                .child(
                    div().max_w(px(460.0)).text_size(px(13.0)).line_height(px(20.0)).text_color(p.text3).child(
                        "Unlisted looks for profiles of Chrome, Edge, Brave, Vivaldi, Opera and Firefox on this PC. Only bookmarks and history are ever read, and nothing leaves your computer.",
                    ),
                )
                .into_any_element(),
            Some(v) => {
                let rows = v.iter().enumerate().map(|(i, prof)| {
                    let selected = i == self.import.selected;
                    let t = this.clone();
                    let act = self.act(move |_, cx| {
                        let _ = t.update(cx, |s, cx| {
                            s.import.selected = i;
                            s.import.phase = Phase::Idle;
                            cx.notify();
                        });
                    });
                    choice_card(("import-profile", i), selected, p, act)
                        .h(px(52.0))
                        .px(px(14.0))
                        .flex()
                        .items_center()
                        .gap(px(12.0))
                        .child(
                            div()
                                .size(px(16.0))
                                .flex_none()
                                .rounded_full()
                                .border_1()
                                .border_color(if selected { p.text } else { p.st.border_strong })
                                .flex()
                                .items_center()
                                .justify_center()
                                .when(selected, |d| d.child(div().size(px(8.0)).rounded_full().bg(p.text))),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .child(div().text_size(px(13.0)).font_weight(FontWeight::MEDIUM).text_color(p.text).child(prof.browser.label()))
                                .child(div().text_size(px(12.0)).text_color(p.text3).child(SharedString::from(format!(
                                    "{} \u{b7} {}",
                                    prof.name,
                                    import_step::provides(prof)
                                )))),
                        )
                });
                let cur = v.get(self.import.selected);
                let (bm_on, hi_on) = (self.import.items.bookmarks, self.import.items.history);
                let t1 = this.clone();
                let bm = check_row(
                    "import-bookmarks",
                    "Bookmarks",
                    bm_on && cur.is_some_and(|c| c.has_bookmarks),
                    cur.is_some_and(|c| c.has_bookmarks),
                    p,
                    self.act(move |_, cx| {
                        let _ = t1.update(cx, |s, cx| {
                            s.import.items.bookmarks = !s.import.items.bookmarks;
                            cx.notify();
                        });
                    }),
                );
                let t2 = this.clone();
                let hi = check_row(
                    "import-history",
                    "History",
                    hi_on && cur.is_some_and(|c| c.has_history),
                    cur.is_some_and(|c| c.has_history),
                    p,
                    self.act(move |_, cx| {
                        let _ = t2.update(cx, |s, cx| {
                            s.import.items.history = !s.import.items.history;
                            cx.notify();
                        });
                    }),
                );
                let go = {
                    let t = this.clone();
                    self.act(move |_, cx| {
                        let _ = t.update(cx, |s, cx| s.run_import(cx));
                    })
                };
                let running = matches!(self.import.phase, Phase::Running);
                let status: AnyElement = match &self.import.phase {
                    Phase::Idle => div().into_any_element(),
                    Phase::Running => div().text_size(px(13.0)).text_color(p.text2).child("Importing\u{2026}").into_any_element(),
                    Phase::Done(r) => div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .text_size(px(13.0))
                        .text_color(p.text)
                        .child(crate::assets::icon("check", 16.0, p.st.success))
                        .child(SharedString::from(import_step::summary(r)))
                        .into_any_element(),
                    Phase::Failed(e) => div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .text_size(px(13.0))
                        .text_color(p.danger)
                        .child(crate::assets::icon("warning", 16.0, p.danger))
                        .child(SharedString::from(e.clone()))
                        .into_any_element(),
                };
                div()
                    .flex()
                    .flex_col()
                    .gap(px(16.0))
                    .child(
                        div()
                            .id("import-list")
                            .max_h(px(208.0))
                            .overflow_y_scroll()
                            .flex()
                            .flex_col()
                            .gap(px(8.0))
                            .children(rows),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(section_label("What to bring", p))
                            .child(div().flex().gap(px(16.0)).child(bm).child(hi)),
                    )
                    .child(
                        div().flex().items_center().gap(px(16.0)).child(button(
                            "import-go",
                            "Import",
                            ButtonKind::Primary,
                            self.import.can_import() && !running,
                            p,
                            go,
                        ))
                        .child(status),
                    )
                    .into_any_element()
            }
        };
        step_frame(
            "Bring your bookmarks",
            "Bookmarks and history from another browser. Never passwords or cookies.",
            body,
            p,
        )
        .into_any_element()
    }

    fn run_import(&mut self, cx: &mut Context<Self>) {
        let Some(profile) = self.import.profiles.as_ref().and_then(|v| v.get(self.import.selected)).cloned() else { return };
        if !self.import.can_import() {
            return;
        }
        let items = self.import.effective_items();
        self.import.phase = Phase::Running;
        cx.notify();
        let storage = cx.global::<crate::app::AppState>().storage.clone();
        cx.spawn(async move |this, cx| {
            let read = cx
                .background_executor()
                .spawn({
                    let profile = profile.clone();
                    async move { import_step::read_profile(&profile, items) }
                })
                .await;
            let outcome: Result<veil_import::ImportReport, String> = match read {
                Err(e) => Err(import_step::friendly_error(&e)),
                Ok(batch) => match (import_step::fake_report(), storage) {
                    (Some(r), _) => Ok(r),
                    (None, Some(storage)) => storage.import(batch).recv().await.map_err(|_| "The import was interrupted.".to_owned()),
                    (None, None) => Err("Importing is not available in this window.".to_owned()),
                },
            };
            let _ = this.update(cx, |s, cx| {
                s.import.phase = match outcome {
                    Ok(r) => Phase::Done(r),
                    Err(e) => Phase::Failed(e),
                };
                cx.notify();
            });
        })
        .detach();
    }

    // ------------------------------------------------------------------------------- layout

    /// One decision: where the tabs go. Drawn miniatures of the real layouts, in the colours
    /// of the chosen tone and accent; the window around the page changes as you click.
    fn layout(&mut self, p: &Pal, cx: &mut Context<Self>) -> AnyElement {
        use crate::settings_window::settings::nero_look::layout_cards;
        let st = crate::app::settings(cx).clone();
        let body = layout_cards(&st, p, &[(Layout::Vertical, "At the side"), (Layout::Horizontal, "On top")]);
        step_frame("Where should your tabs go?", "The window changes as you choose.", body, p).into_any_element()
    }

    /// The chosen layout drawn large on the photograph.
    pub(super) fn layout_preview(&self, p: &Pal, cx: &mut Context<Self>) -> AnyElement {
        let st = crate::app::settings(cx).clone();
        let mut mock = crate::settings_window::settings::nero_look::layout_large(&st, p, 2.3);
        mock.style().box_shadow = Some(vec![gpui::BoxShadow {
            color: gpui::black().opacity(0.45),
            offset: gpui::point(px(0.0), px(16.0)),
            blur_radius: px(48.0),
            spread_radius: px(0.0),
        }]);
        div().absolute().inset_0().flex().items_center().justify_center().child(mock).into_any_element()
    }

    // ------------------------------------------------------------------------------- scene

    /// One click sets the photograph, the window's tone, the accent and the mode.
    fn scene(&mut self, p: &Pal, cx: &mut Context<Self>) -> AnyElement {
        use crate::settings_window::settings::nero_look::{online_card, scene_tiles};
        let st = crate::app::settings(cx).clone();
        // Online photographs (D-045): nothing is downloaded before they are chosen.
        let body = div()
            .mx(px(-4.0))
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(online_card(&st, true, 104.0, p))
            .child(div().flex().flex_wrap().gap(px(4.0)).children(scene_tiles(&st, p, 148.0, 96.0, true)));
        step_frame("Choose a look", "It sets the new tab photo and the window's colours. New photos are downloaded, the others are included.", body, p).into_any_element()
    }
}
