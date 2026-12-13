//! Tooltip primitive for icon buttons: `.tooltip(tooltip::tooltip("Back"))`.
//!
//! Spec A3: shown after 600 ms, 100 ms fade, hidden on press, scroll, menu/modal open, focus
//! change and pointer leave. GPUI owns hover detection and the press/scroll/leave hiding, but
//! its delay is a fixed 500 ms, so the view stays transparent for the remaining 100 ms.
//! `dismiss` hides every live tooltip at once (the shell calls it on focus change, window
//! deactivation and overlay open), and a tooltip expires by itself after a few seconds so a
//! missed pointer-leave (pointer moved onto the engine's child window) can never leave one stuck.

use std::time::Duration;

use gpui::{
    Animation, AnimationExt, AnyView, App, Context, Global, IntoElement, ParentElement, Render, SharedString, Styled,
    WeakEntity, Window, div, prelude::*, px,
};
use veil_motion::Category;

use crate::settings_window::settings::controls::Pal;
use crate::theme::ThemeExt;

/// GPUI's built-in show delay is 500 ms; spec A3 wants 600 ms.
const EXTRA_DELAY: Duration = Duration::from_millis(100);
/// Hard upper bound of one tooltip's lifetime.
const MAX_LIFETIME: Duration = Duration::from_secs(5);

#[derive(Default)]
struct Hub {
    epoch: u64,
    live: Vec<WeakEntity<Tip>>,
    /// A menu, popover, palette or modal is open: no tooltip may appear over or beside it.
    suppressed: bool,
    /// Where the last press happened: GPUI re-arms a tooltip after the release while the
    /// pointer rests, so a tooltip asked for at that same spot stays hidden (the native
    /// behaviour: no tooltip again until the pointer moves).
    press_at: Option<gpui::Point<gpui::Pixels>>,
}

impl Global for Hub {}

/// Hide every visible tooltip (press, menu open, focus change, scroll...).
pub(crate) fn dismiss(cx: &mut App) {
    let live = {
        let hub = cx.default_global::<Hub>();
        hub.epoch += 1;
        std::mem::take(&mut hub.live)
    };
    for tip in live {
        if let Some(tip) = tip.upgrade() {
            tip.update(cx, |_, cx| cx.notify());
        }
    }
}

/// A pointer press: hides live tooltips and keeps them hidden until the pointer moves.
pub(crate) fn note_press(cx: &mut App, at: gpui::Point<gpui::Pixels>) {
    cx.default_global::<Hub>().press_at = Some(at);
    dismiss(cx);
}

/// Suppress tooltips while a transient surface is open; turning it on also hides live ones.
pub(crate) fn set_suppressed(cx: &mut App, on: bool) {
    let was = std::mem::replace(&mut cx.default_global::<Hub>().suppressed, on);
    if on && !was {
        dismiss(cx);
    }
}

struct Tip {
    text: SharedString,
    pal: Pal,
    /// Floating elevation, translucent edge and the mono family of the shortcut chip.
    shadow: Vec<gpui::BoxShadow>,
    hairline: gpui::Hsla,
    mono: SharedString,
    fade: Duration,
    travel: f32,
    /// Nero tokens when the Nero shell is on.
    nero: Option<crate::browser_window::RenaissanceTokens>,
    epoch: u64,
    expired: bool,
}

impl Render for Tip {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let hub = cx.global::<Hub>();
        let hidden = self.expired || hub.suppressed || hub.epoch != self.epoch || !window.is_window_active();
        if hidden {
            return div().into_any_element();
        }
        let p = self.pal;
        let travel = self.travel;
        // "Label  Shortcut": the shortcut is set apart in Geist Mono, muted.
        let (name, keys) = match self.text.split_once("  ") {
            Some((a, b)) => (SharedString::from(a.to_owned()), Some(SharedString::from(b.trim().to_owned()))),
            None => (self.text.clone(), None),
        };
        let label = match self.nero {
            // Nero: the same lift surface as every popover, one size smaller.
            Some(t) => crate::nero_pop::surface(div().flex().items_center().gap(px(8.)).px(px(8.)).py(px(4.)), &t)
                .rounded(px(t.r_ctl))
                .text_color(t.text)
                .text_size(px(t.small()))
                .child(name)
                .children(keys.map(|k| crate::nero_pop::kbd(k, &t))),
            None => div()
                .flex()
                .items_center()
                .gap(px(8.))
                .px(px(8.))
                .py(px(4.))
                .rounded(px(veil_design::radius::PANEL))
                .border_1()
                .border_color(self.hairline)
                .bg(p.elevated)
                .shadow(self.shadow.clone())
                .text_color(p.text)
                .text_size(px(p.size - 1.))
                .child(name)
                .children(keys.map(|k| div().font_family(self.mono.clone()).text_size(px(p.size - 2.)).text_color(p.text3).child(k))),
        };
        // GPUI anchors the tooltip at the pointer; the transparent top padding moves the
        // visible label below the control instead of over its neighbours.
        let (delay, fade) = (EXTRA_DELAY.as_secs_f32(), self.fade.as_secs_f32());
        let total = Animation::new(EXTRA_DELAY + self.fade);
        div()
            .pt(px(20.))
            .child(label.with_animation("tooltip-in", total, move |d, t| {
                let elapsed = t * (delay + fade);
                let v = if elapsed < delay {
                    0.0
                } else if fade <= f32::EPSILON {
                    1.0
                } else {
                    ((elapsed - delay) / fade).clamp(0.0, 1.0)
                };
                d.opacity(v).mt(px(travel * (1.0 - v)))
            }))
            .into_any_element()
    }
}

/// Builder for GPUI's `.tooltip(...)`.
pub(crate) fn tooltip(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let text: SharedString = text.into();
    move |window, cx| {
        let pal = crate::library_window::pal(cx.theme());
        let ren = crate::browser_window::renaissance_enabled();
        let shadow = if ren { Vec::new() } else { crate::theme::shadows(cx.theme(), veil_design::Elevation::Floating) };
        let hairline = if ren { pal.border } else { crate::theme::hairline(cx.theme()) };
        let mono = crate::theme::mono_family(cx.theme());
        let pos = window.mouse_position();
        let after_press = cx.default_global::<Hub>().press_at.is_some_and(|p| {
            (f32::from(p.x) - f32::from(pos.x)).abs() < 2.0 && (f32::from(p.y) - f32::from(pos.y)).abs() < 2.0
        });
        let cfg = crate::motion::config(cx);
        let nero = ren.then(|| crate::browser_window::RenaissanceTokens::from_theme(cx.theme()).with_nero(&crate::app::settings(cx).nero));
        let fade = if ren { crate::nero_pop::scaled(veil_design::nero::motion::MENU_OUT, cx) } else { cfg.duration(Category::Tooltip) };
        let travel = cfg.travel(3.0);
        let epoch = cx.default_global::<Hub>().epoch;
        let view = cx.new(|cx| {
            cx.spawn(async move |this: WeakEntity<Tip>, cx| {
                cx.background_executor().timer(MAX_LIFETIME).await;
                let _ = this.update(cx, |t, cx| {
                    t.expired = true;
                    cx.notify();
                });
            })
            .detach();
            Tip { text: text.clone(), pal, shadow: shadow.clone(), hairline, mono: mono.clone(), fade, travel, nero, epoch, expired: after_press }
        });
        let hub = cx.default_global::<Hub>();
        hub.live.retain(|w| w.upgrade().is_some());
        hub.live.push(view.downgrade());
        view.into()
    }
}
