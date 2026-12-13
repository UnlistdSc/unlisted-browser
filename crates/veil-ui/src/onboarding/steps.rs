//! Bodies of the five steps. Every choice writes the live settings, so the browser window
//! behind this one previews it. Colour, corners, text size and motion are not asked here:
//! they live in Settings, so the first run stays short.

use std::rc::Rc;

use gpui::{
    AnyElement, Context, Div, FontWeight, InteractiveElement, IntoElement, ParentElement, SharedString, Stateful, Styled, div,
    prelude::*, px, transparent_black,
};
use veil_core::settings::{Layout, Settings};
use veil_platform::default_browser::{self, DefaultStatus};

use super::import_step::{self, Phase};
use super::view::{GUTTER, Onboarding, Step, choice_card, fade_in, step_frame};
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
        .border_color(if checked { p.text } else { p.st.border_strong })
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
            Step::Welcome => self.welcome(p, cx),
            Step::Import => self.import_step(p, cx),
            Step::Layout => self.layout(p, cx),
            Step::Appearance => self.appearance(p, cx),
            Step::Done => self.done(p, cx),
        }
    }

    /// Plain type on the gutter, a little above the middle. No mark, no animation beyond
    /// the step fade.
    fn welcome(&mut self, p: &Pal, cx: &mut Context<Self>) -> AnyElement {
        let this = cx.entity().downgrade();
        let start = self.act(move |window, cx| {
            let _ = this.update(cx, |s, cx| s.next(window, cx));
        });
        let cfg = crate::motion::config(cx);
        let column = div()
            .max_w(px(520.0))
            .flex()
            .flex_col()
            .child(div().font_family(crate::theme::TITLE_FONT).text_size(px(56.0)).line_height(px(60.0)).font_weight(FontWeight::SEMIBOLD).text_color(p.text).child("Welcome to Unlisted"))
            .child(div().mt(px(16.0)).text_size(px(15.0)).line_height(px(22.0)).text_color(p.text2).child(
                "Private by default. Three quick choices, every one optional.",
            ))
            .child(div().mt(px(32.0)).flex().child(button("welcome-start", "Get started", ButtonKind::Primary, true, p, start)));
        div()
            .size_full()
            .px(px(GUTTER))
            .pb(px(48.0))
            .flex()
            .flex_col()
            .justify_center()
            .child(fade_in(column, "welcome", &cfg))
            .into_any_element()
    }

    /// The last step: the default-browser choice (Windows makes the user confirm it in
    /// Settings) and the way out.
    fn done(&mut self, p: &Pal, cx: &mut Context<Self>) -> AnyElement {
        let this = cx.entity().downgrade();
        let finish = self.act({
            let this = this.clone();
            move |window, cx| {
                let _ = this.update(cx, |s, cx| s.reveal(window, cx));
            }
        });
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
        // A definite width: wrapped text inside a max-width-only box is measured as one line,
        // and the button then sits on the bottom rule.
        let default_row = div()
            .w(px(560.0))
            .max_w_full()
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
                .border_color(if selected { p.accent } else { p.border })
                .text_size(px(12.0))
                .text_color(if selected { p.text } else { p.text2 })
                .child(SharedString::from(e.name.clone()));
            interactive(chip, true, p, set(move |s| s.search_engine = id.clone()))
        });
        let search_row = div()
            .w(px(560.0))
            .max_w_full()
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
        let body = div()
            .flex()
            .flex_col()
            .child(search_row)
            .child(default_row)
            .child(div().mt(px(28.0)).flex().child(button("done-start", "Start browsing", ButtonKind::Primary, true, p, finish)));
        step_frame("You\u{2019}re all set", "Everything here can be changed later in Settings.", body, p).into_any_element()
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
            "Bring your things along",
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
    /// of the chosen black and accent; the window behind changes as you click.
    fn layout(&mut self, p: &Pal, cx: &mut Context<Self>) -> AnyElement {
        use crate::settings_window::settings::nero_look::layout_cards;
        let st = crate::app::settings(cx).clone();
        let body = layout_cards(&st, p, &[(Layout::Vertical, "Side tabs"), (Layout::Horizontal, "Top tabs")]);
        step_frame("Where should your tabs go?", "You can change it any time in Settings.", body, p).into_any_element()
    }

    // --------------------------------------------------------------------------- appearance

    /// Black, accent, wallpaper. The accent picked here is the one the buttons of this page
    /// (and the rest of the browser) use from then on.
    fn appearance(&mut self, p: &Pal, cx: &mut Context<Self>) -> AnyElement {
        use crate::backgrounds::{self as bg, Source, Spec};
        use crate::settings_window::settings::nero_look::{accent_dots, black_cards, caption};
        use veil_core::settings::NtpBackground;
        const W: f32 = 120.0;
        const H: f32 = 72.0;
        let st = crate::app::settings(cx).clone();
        let cur = if st.new_tab.show_background { st.new_tab.background } else { NtpBackground::None };
        let mut walls = div().flex().flex_wrap().gap(px(8.0));
        let options: [(&'static str, Option<bg::Style>, NtpBackground); 5] = [
            ("wall-ambient", Some(bg::Style::Ambient), NtpBackground::Ambient),
            ("wall-nero", Some(bg::Style::Nero), NtpBackground::Nero),
            ("wall-dune", Some(bg::Style::Dune), NtpBackground::Dune),
            ("wall-silk", Some(bg::Style::Silk), NtpBackground::Silk),
            ("wall-none", None, NtpBackground::None),
        ];
        for (id, style, value) in options {
            let selected = cur == value;
            let image = style.and_then(|s| bg::thumbnail(&Spec::thumbnail(Source::Generated(s), p.surface, p.accent, p.dark, W / H)));
            let preview = match image {
                Some(img) => gpui::img(gpui::ImageSource::Render(img)).size_full().into_any_element(),
                None => div().size_full().bg(p.surface).into_any_element(),
            };
            let name = style.map_or("None", bg::Style::label);
            let act = set(move |s| {
                s.new_tab.show_background = value != NtpBackground::None;
                s.new_tab.background = value;
            });
            let tile = div()
                .id(id)
                .flex()
                .flex_col()
                .gap(px(6.0))
                .p(px(3.0))
                .rounded(px(veil_design::radius::PANEL))
                .border_2()
                .border_color(if selected { p.accent } else { transparent_black() })
                .child(
                    div()
                        .w(px(W))
                        .h(px(H))
                        .overflow_hidden()
                        .rounded(px(veil_design::radius::CONTROL))
                        .border_1()
                        .border_color(p.border)
                        .child(preview),
                )
                .child(div().px(px(2.0)).pb(px(2.0)).text_size(px(12.0)).text_color(if selected { p.text } else { p.text2 }).child(name));
            walls = walls.child(interactive(tile, true, p, act));
        }
        let group = |title: &'static str, content: Div| div().flex().flex_col().gap(px(8.0)).child(caption(title, p)).child(content);
        let body = div()
            .flex()
            .flex_col()
            .gap(px(20.0))
            .child(group("Black", black_cards(&st, p)))
            .child(group("Accent", accent_dots(&st, p, false)))
            .child(group("Wallpaper", walls));
        step_frame("Make it yours", "Dark, your colour, your wallpaper.", body, p).into_any_element()
    }
}
