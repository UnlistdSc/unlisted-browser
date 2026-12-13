//! The welcome page (`veil://welcome`, in a browser tab): header, step navigation, footer and
//! the Skip confirmation. The bodies of the individual steps live in `steps.rs`.
//!
//! Visual rules (redesign PRD, phase 0 follow-up): flat surface, left-aligned type, one
//! short opacity fade per step, a plain "2 / 4" counter. No washes, no progress pills, no
//! lifting cards, no springs.

use std::rc::Rc;

use gpui::{
    AnyElement, App, Context, Div, EventEmitter, FocusHandle, Focusable, FontWeight, InteractiveElement, IntoElement, KeyDownEvent,
    ParentElement, Render, SharedString, Stateful, Styled, Subscription, Window, div, prelude::*, px, transparent_black,
};
use veil_platform::default_browser::{self, DefaultStatus};

use super::import_step::ImportState;
use crate::settings_window::settings::controls::{Act, ButtonKind, Pal, button, interactive, pump, set_motion};
use crate::settings_window::settings::fx;

thread_local! {
    /// Generation of the step being rendered: keys its entrance fade.
    static STEP_GEN: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Nero motion speed of this render (0 = reduced motion).
    static STEP_SPEED: std::cell::Cell<f32> = const { std::cell::Cell::new(1.0) };
}
use crate::theme::ThemeExt;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Step {
    Welcome,
    Import,
    Layout,
    Appearance,
    Done,
}

pub(super) const STEPS: [Step; 5] = [Step::Welcome, Step::Import, Step::Layout, Step::Appearance, Step::Done];

const CAPTION_H: f32 = 48.0;
const FOOTER_H: f32 = 64.0;
/// The flow's frame inside the page: centred, at most this big.
const FRAME_W: f32 = 960.0;
const FRAME_H: f32 = 700.0;

/// The flow finished or was skipped: the hosting tab closes.
pub(crate) enum OnboardingEvent {
    Done,
}

impl EventEmitter<OnboardingEvent> for Onboarding {}

impl Focusable for Onboarding {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}
/// Left edge of every text column, caption and footer included: one vertical line.
pub(super) const GUTTER: f32 = 56.0;
/// The step transition: opacity and a small rise, scaled by the Nero motion speed.
const FADE_MS: f32 = 240.0;
/// The closing reveal: the page fades out over the browser behind it.
const REVEAL_MS: f32 = 380.0;

pub(crate) struct Onboarding {
    pub(super) step: usize,
    /// Bumped on every step change: restarts the entrance fade.
    pub(super) generation: usize,
    pub(super) focus: FocusHandle,
    pub(super) confirm_skip: bool,
    /// "Start browsing" was chosen: the page is fading out.
    pub(super) leaving: bool,
    pub(super) import: ImportState,
    pub(super) default_status: DefaultStatus,
    /// Result of the last "Set as default" attempt: (text, is_error).
    pub(super) default_note: Option<(String, bool)>,
    _subscriptions: Vec<Subscription>,
}

impl Onboarding {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus);
        // Windows asks the user to confirm in Settings, then returns here: re-check then.
        let activation = cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() && STEPS[this.step] == Step::Done {
                this.default_status = default_browser::status();
                cx.notify();
            }
        });
        // Profile detection scans the disk: keep it off the UI thread.
        cx.spawn(async move |this, cx| {
            let found = cx.background_executor().spawn(async { super::import_step::detect_profiles() }).await;
            let _ = this.update(cx, |s, cx| {
                s.import.profiles = Some(found);
                cx.notify();
            });
        })
        .detach();
        Self {
            step: 0,
            generation: 0,
            focus,
            confirm_skip: false,
            leaving: false,
            import:ImportState::new(),
            default_status: default_browser::status(),
            default_note: None,
            _subscriptions: vec![activation],
        }
    }

    pub(super) fn go(&mut self, to: usize, window: &mut Window, cx: &mut Context<Self>) {
        let to = to.min(STEPS.len() - 1);
        if to == self.step {
            return;
        }
        self.step = to;
        self.generation += 1;
        self.confirm_skip = false;
        if STEPS[to] == Step::Done {
            self.default_status = default_browser::status();
        }
        window.focus(&self.focus);
        cx.notify();
    }

    pub(super) fn next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.go(self.step + 1, window, cx);
    }

    pub(super) fn back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.go(self.step.saturating_sub(1), window, cx);
    }

    /// "Start browsing": the page fades away (Nero speed), then the tab closes and the configured
    /// browser is what remains. With reduced motion it closes at once.
    pub(super) fn reveal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.leaving {
            return;
        }
        let ms = (REVEAL_MS * crate::motion::nero_speed(cx)).round() as u64;
        if ms == 0 {
            self.close(window, cx);
            return;
        }
        self.leaving = true;
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(std::time::Duration::from_millis(ms)).await;
            let _ = this.update_in(cx, |s, window, cx| s.close(window, cx));
        })
        .detach();
    }

    /// Completes the flow (finishing and skipping alike); the hosting tab closes.
    pub(super) fn close(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        super::mark_done(cx);
        cx.emit(OnboardingEvent::Done);
    }

    fn on_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !crate::focus_visible::keyboard() {
            crate::focus_visible::note_key(ev);
            if crate::focus_visible::keyboard() {
                cx.notify();
            }
        }
        let on_root = self.focus.is_focused(window);
        match ev.keystroke.key.as_str() {
            "tab" => {
                cx.stop_propagation();
                if ev.keystroke.modifiers.shift {
                    window.focus_prev();
                } else {
                    window.focus_next();
                }
                cx.notify();
            }
            "escape" => {
                cx.stop_propagation();
                if self.confirm_skip {
                    self.confirm_skip = false;
                    window.focus(&self.focus);
                    cx.notify();
                } else if STEPS[self.step] == Step::Done {
                    self.close(window, cx);
                } else {
                    self.confirm_skip = true;
                    window.focus(&self.focus);
                    cx.notify();
                }
            }
            // Enter is "Next" unless the user tabbed onto a control: then it activates that.
            "enter" if on_root || !crate::focus_visible::keyboard() => {
                cx.stop_propagation();
                window.focus(&self.focus);
                if self.confirm_skip {
                    self.close(window, cx);
                } else if STEPS[self.step] == Step::Done {
                    self.reveal(window, cx);
                } else {
                    self.next(window, cx);
                }
            }
            _ => {}
        }
    }

    // ---------------------------------------------------------------- shared building blocks

    pub(super) fn act(&self, f: impl Fn(&mut Window, &mut App) + 'static) -> Act {
        Rc::new(f)
    }

    fn caption(&self, p: &Pal, mono: SharedString) -> Div {
        // "2 / 4": the four steps after the welcome. Nothing on the welcome itself.
        let counter = (self.step > 0 && !self.confirm_skip).then(|| format!("{} / {}", self.step, STEPS.len() - 1));
        div()
            .h(px(CAPTION_H))
            .flex_none()
            .pl(px(GUTTER))
            .flex()
            .items_center()
            .gap(px(12.0))
            .text_size(px(12.0))
            .text_color(p.text3)
            .child(crate::brand::lockup(10.0, 12.0, p.text3))
            .when_some(counter, |d, c| d.child(div().font_family(mono).child(SharedString::from(c))))
    }

    fn ghost(id: &'static str, label: &'static str, p: &Pal, act: Act) -> Stateful<Div> {
        let hover = p.st.hover;
        let el = div()
            .id(id)
            .h(px(32.0))
            .px(px(12.0))
            .flex()
            .items_center()
            .rounded(px(veil_design::radius::CONTROL))
            .border_1()
            .border_color(transparent_black())
            .text_color(p.text2)
            .hover(move |s| s.bg(hover))
            .child(label);
        interactive(el, true, p, act)
    }

    fn footer(&self, p: &Pal, cx: &mut Context<Self>) -> Div {
        let step = STEPS[self.step];
        let back_act = self.act({
            let this = cx.entity().downgrade();
            move |window, cx| {
                let _ = this.update(cx, |s, cx| s.back(window, cx));
            }
        });
        let skip_act = self.act({
            let this = cx.entity().downgrade();
            move |window, cx| {
                let _ = this.update(cx, |s, cx| {
                    s.confirm_skip = true;
                    window.focus(&s.focus);
                    cx.notify();
                });
            }
        });
        let next_act = self.act({
            let this = cx.entity().downgrade();
            move |window, cx| {
                let _ = this.update(cx, |s, cx| s.next(window, cx));
            }
        });
        // The welcome and the last step carry their own primary button in the body.
        let middle = !matches!(step, Step::Welcome | Step::Done);
        div()
            .h(px(FOOTER_H))
            .flex_none()
            .pl(px(GUTTER - 12.0))
            .pr(px(24.0))
            .flex()
            .items_center()
            .justify_between()
            .border_t_1()
            .border_color(p.border)
            .child(div().flex().items_center().when(step != Step::Welcome, |d| d.child(Self::ghost("onboarding-back", "Back", p, back_act))))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    // Only the welcome offers skipping everything; a step's own Skip moves on to
                    // the next step (what was already chosen on it stays).
                    .when(step == Step::Welcome, |d| d.child(Self::ghost("onboarding-skip", "Skip setup", p, skip_act)))
                    .when(middle, |d| d.child(Self::ghost("onboarding-skip-step", "Skip", p, next_act.clone())))
                    .when(middle, |d| d.child(button("onboarding-next", "Continue", ButtonKind::Primary, true, p, next_act))),
            )
    }

    fn confirm(&self, p: &Pal, cx: &mut Context<Self>) -> Div {
        let this = cx.entity().downgrade();
        let keep = self.act({
            let this = this.clone();
            move |window, cx| {
                let _ = this.update(cx, |s, cx| {
                    s.confirm_skip = false;
                    window.focus(&s.focus);
                    cx.notify();
                });
            }
        });
        let skip = self.act(move |window, cx| {
            let _ = this.update(cx, |s, cx| s.close(window, cx));
        });
        div().flex_1().px(px(GUTTER)).flex().flex_col().justify_center().child(
            div()
                .max_w(px(440.0))
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(div().font_family(crate::theme::TITLE_FONT).text_size(px(20.0)).line_height(px(28.0)).font_weight(FontWeight::SEMIBOLD).text_color(p.text).child("Skip the setup?"))
                .child(div().text_size(px(13.0)).line_height(px(20.0)).text_color(p.text2).child(
                    "What you already chose is kept. You can run the welcome again from Settings, About.",
                ))
                .child(
                    div()
                        .mt(px(16.0))
                        .flex()
                        .gap(px(8.0))
                        .child(button("confirm-skip", "Skip", ButtonKind::Primary, true, p, skip))
                        .child(button("confirm-keep", "Keep going", ButtonKind::Normal, true, p, keep)),
                ),
        )
    }
}

/// The transition every step body gets: opacity and a 6 px rise over `FADE_MS`, scaled by the
/// Nero motion speed (0 = none).
pub(super) fn fade_in(el: Div, key: &'static str, cfg: &veil_motion::MotionConfig) -> AnyElement {
    let generation = STEP_GEN.with(std::cell::Cell::get);
    let ms = (FADE_MS * STEP_SPEED.with(std::cell::Cell::get)).round() as u32;
    fx::enter_at(el, (key, generation), 0, ms, 6.0, cfg)
}

/// Title, subtitle and body of a step, left-aligned on the gutter, scrolling when the window
/// is short.
pub(super) fn step_frame(title: &str, subtitle: &str, body: impl IntoElement, p: &Pal) -> Div {
    let cfg = crate::settings_window::settings::controls::motion_cfg();
    let column = div()
        .w_full()
        .max_w(px(760.0))
        .flex()
        .flex_col()
        .child(
            div()
                .font_family(crate::theme::TITLE_FONT).text_size(px(28.0))
                .line_height(px(34.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(p.text)
                .child(SharedString::from(title.to_owned())),
        )
        .child(
            div()
                .mt(px(8.0))
                .max_w(px(520.0))
                .text_size(px(15.0))
                .line_height(px(22.0))
                .text_color(p.text2)
                .child(SharedString::from(subtitle.to_owned())),
        )
        .child(div().mt(px(28.0)).child(body));
    div().size_full().child(
        div()
            .id("onboarding-scroll")
            .size_full()
            .overflow_y_scroll()
            .px(px(GUTTER))
            .pt(px(20.0))
            .pb(px(24.0))
            .child(fade_in(column, "onb-step", &cfg)),
    )
}

/// A selectable option (theme, layout, search engine, profile): flat, a 1 px outline that
/// darkens on hover and turns to the text colour when chosen.
pub(super) fn choice_card(id: impl Into<gpui::ElementId>, selected: bool, p: &Pal, act: Act) -> Stateful<Div> {
    let hover = p.st.border_strong;
    let el = div()
        .id(id.into())
        .rounded(px(veil_design::radius::PANEL))
        .border_1()
        .border_color(if selected { p.text } else { p.border })
        .when(!selected, move |d| d.hover(move |s| s.border_color(hover)));
    interactive(el, true, p, act)
}

impl Render for Onboarding {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let p = Pal::new(&theme);
        set_motion(crate::motion::config(cx));
        STEP_GEN.with(|c| c.set(self.generation));
        STEP_SPEED.with(|c| c.set(crate::motion::nero_speed(cx)));
        let step = STEPS[self.step];
        let mono = crate::theme::font_family(&theme.typography.mono_font, true);

        let body: AnyElement = if self.confirm_skip {
            let cfg = crate::motion::config(cx);
            fade_in(self.confirm(&p, cx), "onb-confirm", &cfg)
        } else {
            let content = self.step_body(step, &p, cx);
            div().flex_1().min_h(px(0.0)).overflow_hidden().child(content).into_any_element()
        };
        let frame = div()
            .w_full()
            .max_w(px(FRAME_W))
            .h_full()
            .max_h(px(FRAME_H))
            .flex()
            .flex_col()
            .child(self.caption(&p, mono))
            .child(body)
            .when(!self.confirm_skip, |d| d.child(self.footer(&p, cx)));
        let root = div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(p.surface)
            .text_color(p.text)
            .font_family(crate::theme::font_family(&theme.typography.ui_font, false))
            .text_size(px(13.0)) // fixed: the text-size choice must not reflow this page while it is dragged
            .track_focus(&self.focus)
            .capture_any_mouse_down(cx.listener(|_, _, _, cx| {
                if crate::focus_visible::keyboard() {
                    crate::focus_visible::note_pointer();
                    cx.notify();
                }
            }))
            .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| this.on_key(ev, window, cx)))
            .child(frame);
        pump(window);
        if self.leaving {
            let ms = (REVEAL_MS * crate::motion::nero_speed(cx)).round() as u64;
            let anim = gpui::Animation::new(std::time::Duration::from_millis(ms.max(1))).with_easing(gpui::ease_in_out);
            gpui::AnimationExt::with_animation(root, "onb-reveal", anim, |d, t| d.opacity(1.0 - t)).into_any_element()
        } else {
            root.into_any_element()
        }
    }
}
