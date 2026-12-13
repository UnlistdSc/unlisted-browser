//! Shared building blocks of the Renaissance shell views: keyboard-accessible buttons whose
//! hover progress comes from the per-window `Animator` (never a process-wide store).

use std::rc::Rc;

use gpui::{
    AnyElement, App, ClickEvent, Context, Div, ElementId, Hsla, InteractiveElement, IntoElement, KeyDownEvent, ParentElement,
    SharedString, Stateful, StatefulInteractiveElement, Styled, Window, div, prelude::*, px, transparent_black,
};
use veil_design::nero as n;
use veil_design::renaissance::metrics as m;

use super::super::motion::Key;
use super::super::tokens::Tokens;
use crate::browser_window::BrowserWindow;

/// Shared action callback used by mouse and keyboard activation.
pub(super) type Act = Rc<dyn Fn(&mut Window, &mut App)>;

pub(super) fn act(
    cx: &Context<BrowserWindow>,
    f: impl Fn(&mut BrowserWindow, &mut Window, &mut Context<BrowserWindow>) + 'static,
) -> Act {
    let weak = cx.entity().downgrade();
    Rc::new(move |window, app| {
        let _ = weak.update(app, |this, cx| f(this, window, cx));
    })
}

pub(super) fn element_id(key: Key) -> ElementId {
    ElementId::from((key.0, key.1 as usize))
}

/// Glyph of an icon button: a name of the embedded icon set (`assets::icon`).
#[derive(Clone, Copy)]
pub(super) enum Glyph {
    Svg(&'static str),
}

impl Glyph {
    pub(super) fn element(self, size: f32, color: Hsla) -> AnyElement {
        match self {
            Glyph::Svg(name) => crate::assets::icon(name, size, color).into_any_element(),
        }
    }
}

/// Makes `el` a Tab stop with the 2 px keyboard focus ring and Enter / Space activation. The
/// ring is a transparent border at rest (no layout shift) that takes the `focus` colour only
/// after keyboard navigation (never for pointer focus).
pub(super) fn focusable(el: Stateful<Div>, t: &Tokens, action: Act) -> Stateful<Div> {
    let ring = t.focus;
    let on_key = action.clone();
    el.tab_index(0)
        .border_2()
        .border_color(transparent_black())
        .when(crate::focus_visible::keyboard(), |d| d.focus(move |s| s.border_color(ring)))
        .cursor_pointer()
        .on_click(move |_: &ClickEvent, window, cx| {
            cx.stop_propagation();
            action(window, cx);
        })
        .on_key_down(move |ev: &KeyDownEvent, window, cx| {
            if matches!(ev.keystroke.key.as_str(), "enter" | "space") {
                cx.stop_propagation();
                on_key(window, cx);
            }
        })
}

impl BrowserWindow {
    /// Hover reporting for the animator: marks `key` hovered / not and repaints on change.
    pub(super) fn shell_hover(&self, el: Stateful<Div>, key: Key, cx: &mut Context<Self>) -> Stateful<Div> {
        el.on_hover(cx.listener(move |this, h: &bool, _, cx| {
            if this.shell_anim.set_hovered(key, *h) {
                cx.notify();
            }
        }))
    }

    /// A square icon button (28 px by default): `muted` glyph that brightens to `text` on hover
    /// with a `hover` fill, `pressed` fill while held. Disabled buttons use the `disabled`
    /// colour, have no hover and no action. `content` receives the glyph colour.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn shell_button(
        &mut self,
        key: Key,
        size: f32,
        enabled: bool,
        tip: impl Into<SharedString>,
        t: &Tokens,
        content: impl FnOnce(Hsla) -> AnyElement,
        action: Act,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let hv = if enabled { self.shell_anim.hover(key) } else { 0.0 };
        let fg = if enabled { Tokens::mix(t.muted, t.text, hv) } else { t.disabled };
        let tip: SharedString = tip.into();
        let base = div()
            .id(element_id(key))
            .relative()
            .size(px(size))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(m::RADIUS))
            .text_color(fg)
            .when(!enabled, |d| d.opacity(0.55))
            .when(!tip.is_empty(), |d| d.tooltip(crate::tooltip::tooltip(tip.clone())))
            .child(content(fg));
        if !enabled {
            return base;
        }
        let pressed = t.over.opacity(n::overlay::PRESS + 0.02);
        let el = focusable(base, t, action).bg(t.over.opacity(n::overlay::HOVER_BUTTON * hv)).active(move |s| s.bg(pressed));
        self.shell_hover(el, key, cx)
    }

    /// Icon button for a [`Glyph`]: 32 px hit area, 18 px glyph.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn shell_icon_button(
        &mut self,
        key: Key,
        glyph: Glyph,
        enabled: bool,
        tip: impl Into<SharedString>,
        t: &Tokens,
        action: Act,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        self.shell_button(key, m::BUTTON, enabled, tip, t, move |fg| glyph.element(n::size::BUTTON_ICON, fg), action, cx)
    }
}

/// Base text style of the shell surfaces.
pub(super) fn text_base(t: &Tokens) -> Div {
    div().text_size(px(t.body())).text_color(t.text)
}
