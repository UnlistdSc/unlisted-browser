//! App-global toast stack ("Link copied", "Theme exported", ...).
//!
//! `show` adds a toast; windows that want to display toasts call `render(window, cx)`
//! last in their root (it returns an absolutely positioned strip at the bottom centre).
//! A single GPUI timer runs only while at least one toast exists; it sleeps until the
//! next expiry and then stops. Appearance: 8 px slide-up + fade (Menu/Standard token);
//! dismissal fades out. Reduced motion: opacity only; motion off: instant.
//!
//! Occlusion: toasts sit over the page, and clicks over the viewport go to the engine
//! window. Windows with a viewport must clip it with `bounds(cx, window)`.

use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    Animation, AnimationExt, AnyElement, App, Bounds, Global, IntoElement, ParentElement, SharedString, Styled, Window, div,
    point, px, size, Pixels, prelude::FluentBuilder as _,
};
use veil_motion::Category;

use crate::settings_window::settings::controls::{Act, ButtonKind, button};
use crate::theme::ThemeExt;

const TTL: Duration = Duration::from_millis(3500);
const MAX_LIVE: usize = 3;
const TOAST_W: f32 = 320.0;
const TOAST_H: f32 = 36.0;
const GAP: f32 = 8.0;
const MARGIN_BOTTOM: f32 = 16.0;
const MARGIN_RIGHT: f32 = 16.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ToastKind {
    Info,
    Success,
    Error,
}

/// Optional action button: label and callback.
pub(crate) type ToastAction = (String, Box<dyn Fn(&mut Window, &mut App)>);

struct Toast {
    id: u64,
    text: String,
    kind: ToastKind,
    action: Option<(String, Act)>,
    created: Instant,
    /// How long it stays before dismissal starts.
    ttl: Duration,
    dismissing: Option<Instant>,
}

/// Pure stack logic (timing is passed in, so it is unit-testable).
#[derive(Default)]
struct Stack {
    toasts: Vec<Toast>,
    next_id: u64,
    running: bool,
}

impl Stack {
    fn push(&mut self, now: Instant, ttl: Duration, text: String, kind: ToastKind, action: Option<(String, Act)>) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        let live: Vec<usize> = (0..self.toasts.len()).filter(|&i| self.toasts[i].dismissing.is_none()).collect();
        if live.len() >= MAX_LIVE {
            for &i in &live[..live.len() + 1 - MAX_LIVE] {
                self.toasts[i].dismissing = Some(now);
            }
        }
        self.toasts.push(Toast { id, text, kind, action, created: now, ttl, dismissing: None });
        id
    }

    fn dismiss(&mut self, id: u64, now: Instant) {
        if let Some(t) = self.toasts.iter_mut().find(|t| t.id == id && t.dismissing.is_none()) {
            t.dismissing = Some(now);
        }
    }

    /// Starts dismissal of expired toasts and drops finished ones.
    fn tick(&mut self, now: Instant, out: Duration) {
        for t in &mut self.toasts {
            if t.dismissing.is_none() && now >= t.created + t.ttl {
                t.dismissing = Some(now);
            }
        }
        self.toasts.retain(|t| t.dismissing.is_none_or(|d| now < d + out));
    }

    fn next_deadline(&self, out: Duration) -> Option<Instant> {
        self.toasts.iter().map(|t| t.dismissing.map_or(t.created + t.ttl, |d| d + out)).min()
    }
}

#[derive(Default)]
struct ToastGlobal(Stack);
impl Global for ToastGlobal {}

fn out_duration(cx: &App) -> Duration {
    crate::motion::config(cx).duration(Category::Menu)
}

/// Shows a toast. Safe to call from any window context.
pub(crate) fn show(cx: &mut App, text: impl Into<String>, kind: ToastKind, action: Option<ToastAction>) {
    show_for(cx, text, kind, action, TTL);
}

/// Like [`show`], with an explicit time before the toast starts to fade out.
pub(crate) fn show_for(cx: &mut App, text: impl Into<String>, kind: ToastKind, action: Option<ToastAction>, ttl: Duration) {
    let action = action.map(|(label, f)| (label, Rc::from(f) as Act));
    let stack = &mut cx.default_global::<ToastGlobal>().0;
    stack.push(Instant::now(), ttl, text.into(), kind, action);
    let start = !stack.running;
    stack.running = true;
    cx.refresh_windows();
    if start {
        cx.spawn(async move |cx| {
            loop {
                let Ok(deadline) = cx.update(|cx| {
                    let out = out_duration(cx);
                    let g = &mut cx.default_global::<ToastGlobal>().0;
                    let d = g.next_deadline(out);
                    if d.is_none() {
                        g.running = false;
                    }
                    d
                }) else {
                    break;
                };
                let Some(deadline) = deadline else { break };
                let wait = deadline.saturating_duration_since(Instant::now()).max(Duration::from_millis(16));
                cx.background_executor().timer(wait).await;
                if cx
                    .update(|cx| {
                        let out = out_duration(cx);
                        cx.default_global::<ToastGlobal>().0.tick(Instant::now(), out);
                        cx.refresh_windows();
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }
}

fn dismiss(cx: &mut App, id: u64) {
    cx.default_global::<ToastGlobal>().0.dismiss(id, Instant::now());
    cx.refresh_windows();
}

fn count(cx: &App) -> usize {
    cx.try_global::<ToastGlobal>().map_or(0, |g| g.0.toasts.len())
}

/// Area the toast stack covers in a window of `window` size, or `None` when empty.
pub(crate) fn bounds(cx: &App, window: &Window) -> Option<Bounds<Pixels>> {
    let n = count(cx);
    if n == 0 {
        return None;
    }
    let vp = window.viewport_size();
    let h = n as f32 * TOAST_H + (n as f32 - 1.0) * GAP;
    let w = TOAST_W.min(f32::from(vp.width));
    // Same placement as `render`: centred in the Renaissance shell, right-aligned otherwise.
    let x = if crate::browser_window::renaissance_enabled() {
        (f32::from(vp.width) - w) / 2.0
    } else {
        f32::from(vp.width) - w - MARGIN_RIGHT
    };
    Some(Bounds::new(point(px(x.max(0.0)), px(f32::from(vp.height) - MARGIN_BOTTOM - h)), size(px(w), px(h))))
}

/// The toast strip, or `None` when there are no toasts. Add it as the last child of the root.
pub(crate) fn render(_window: &mut Window, cx: &mut App) -> Option<AnyElement> {
    #[allow(clippy::type_complexity)]
    let items: Vec<(u64, String, ToastKind, Option<(String, Act)>, bool)> = cx
        .try_global::<ToastGlobal>()?
        .0
        .toasts
        .iter()
        .map(|t| (t.id, t.text.clone(), t.kind, t.action.clone(), t.dismissing.is_some()))
        .collect();
    if items.is_empty() {
        return None;
    }
    let p = crate::library_window::pal(cx.theme());
    let ren = crate::browser_window::renaissance_enabled();
    let shadow = if ren { Vec::new() } else { crate::theme::shadows(cx.theme(), veil_design::Elevation::Floating) };
    let hairline = if ren { p.border } else { crate::theme::hairline(cx.theme()) };
    let cfg = crate::motion::config(cx);
    let dur = cfg.duration(Category::Menu);
    let travel = cfg.travel(8.0);
    let easing = cfg.easing(Category::Menu);
    let mut col = div().flex().flex_col().gap(px(GAP)).w(px(TOAST_W));
    for (id, text, kind, action, dismissing) in items {
        let stripe = match kind {
            ToastKind::Info => p.text3,
            ToastKind::Success => p.st.success,
            ToastKind::Error => p.danger,
        };
        let mut el = div()
            .h(px(TOAST_H))
            .px(px(12.))
            .flex()
            .items_center()
            .gap(px(12.))
            .rounded(px(veil_design::radius::PANEL))
            .border_1()
            .border_color(hairline)
            .bg(p.elevated)
            .shadow(shadow.clone())
            .text_size(px(p.size))
            .text_color(if kind == ToastKind::Error { p.danger } else { p.text })
            .child(div().w(px(2.)).h(px(14.)).flex_none().rounded_full().bg(stripe))
            .child(div().flex_1().min_w(px(0.)).truncate().child(SharedString::from(text)));
        if let Some((label, f)) = action {
            let act: Act = Rc::new(move |w, cx| {
                f(w, cx);
                dismiss(cx, id);
            });
            el = el.child(button(("toast-action", id as usize), &label, ButtonKind::Normal, !dismissing, &p, act));
        }
        let el = if dur.is_zero() {
            el.when_dismissing(dismissing)
        } else if dismissing {
            el.with_animation(
                ("toast-out", id as usize),
                Animation::new(dur).with_easing(move |t| easing.apply(t)),
                |d, t| d.opacity(1.0 - t),
            )
            .into_any_element()
        } else {
            el.with_animation(
                ("toast-in", id as usize),
                Animation::new(dur).with_easing(move |t| easing.apply(t)),
                move |d, t| d.opacity(t).mt(px(travel * (1.0 - t))),
            )
            .into_any_element()
        };
        col = col.child(el);
    }
    Some(
        div()
            .absolute()
            .left(px(0.))
            .right(px(if ren { 0. } else { MARGIN_RIGHT }))
            .bottom(px(MARGIN_BOTTOM))
            .flex()
            .when(ren, |d| d.justify_center())
            .when(!ren, |d| d.justify_end())
            .child(col)
            .into_any_element(),
    )
}

trait DismissingExt {
    fn when_dismissing(self, dismissing: bool) -> AnyElement;
}

impl DismissingExt for gpui::Div {
    fn when_dismissing(self, dismissing: bool) -> AnyElement {
        if dismissing { self.opacity(0.0).into_any_element() } else { self.into_any_element() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OUT: Duration = Duration::from_millis(200);

    fn push(s: &mut Stack, now: Instant) -> u64 {
        s.push(now, TTL, "x".into(), ToastKind::Info, None)
    }

    #[test]
    fn at_most_three_live_toasts() {
        let (mut s, t0) = (Stack::default(), Instant::now());
        for _ in 0..5 {
            push(&mut s, t0);
        }
        assert_eq!(s.toasts.iter().filter(|t| t.dismissing.is_none()).count(), 3);
    }

    #[test]
    fn expires_then_disappears() {
        let (mut s, t0) = (Stack::default(), Instant::now());
        push(&mut s, t0);
        assert_eq!(s.next_deadline(OUT), Some(t0 + TTL));
        s.tick(t0 + TTL, OUT);
        assert_eq!(s.toasts.len(), 1);
        assert!(s.toasts[0].dismissing.is_some());
        assert_eq!(s.next_deadline(OUT), Some(t0 + TTL + OUT));
        s.tick(t0 + TTL + OUT, OUT);
        assert!(s.toasts.is_empty());
        assert_eq!(s.next_deadline(OUT), None);
    }

    #[test]
    fn dismiss_by_id_and_instant_removal() {
        let (mut s, t0) = (Stack::default(), Instant::now());
        let a = push(&mut s, t0);
        push(&mut s, t0);
        s.dismiss(a, t0);
        s.tick(t0, Duration::ZERO);
        assert_eq!(s.toasts.len(), 1);
    }
}
