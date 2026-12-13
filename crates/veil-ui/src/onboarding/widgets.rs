//! Reusable controls of the welcome flow and the Settings Appearance page: a draggable
//! `Slider`, an angle `Dial` and the `TintPicker` (swatch palette + angle + intensity).
//!
//! The controls are small GPUI views that read their value from, and write it to, the live
//! settings through closures, so the same component works wherever it is embedded. Drags
//! register window-level mouse listeners only while a drag is in progress (no idle work).

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    App, Bounds, Context, DispatchPhase, Div, ElementId, Entity, FocusHandle, FontWeight, Hsla, InteractiveElement,
    IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement, Pixels, Point,
    Render, SharedString, Styled, WeakEntity, Window, canvas, div, prelude::*, px,
    transparent_black,
};
use veil_core::settings::FrameTint;

use super::mockups::{Mock, browser_mock};
use super::tint::{PALETTE, hex_hsla, position_of, toggle_color};
use crate::settings_window::settings::controls::{Act, Pal, interactive, mix, tnum};
use crate::settings_window::settings::fx;
use crate::theme::ThemeExt;

pub(crate) type Get = Rc<dyn Fn(&App) -> i32>;
pub(crate) type SetFn = Rc<dyn Fn(i32, &mut App)>;

/// A view driven by a pointer drag.
trait Drag: Sized + 'static {
    fn drag_to(&mut self, at: Point<Pixels>, cx: &mut Context<Self>);
    fn drag_end(&mut self, cx: &mut Context<Self>);
}

/// Registers the window-level listeners of a drag in progress (paint phase only).
///
/// Registered on every paint (not only while dragging): a drag must work even when the frame
/// after the press is slow, and an idle listener costs one flag read per mouse event.
fn register_drag<T: Drag>(window: &mut Window, this: WeakEntity<T>, active: Rc<Cell<bool>>) {
    let moves = this.clone();
    let flag = active.clone();
    window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
        if phase != DispatchPhase::Bubble || !flag.get() {
            return;
        }
        let held = ev.pressed_button == Some(MouseButton::Left);
        let at = ev.position;
        // The browser window injects off-screen "hover reset" moves (x = -10000, no button):
        // those say nothing about the button, so they must not end a drag.
        if !held && f32::from(at.x) < -1000.0 {
            return;
        }
        let _ = moves.update(cx, |s, cx| if held { s.drag_to(at, cx) } else { s.drag_end(cx) });
    });
    window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
        if phase == DispatchPhase::Bubble && active.get() {
            let _ = this.update(cx, |s, cx| s.drag_end(cx));
        }
    });
}

fn focus_ring(el: gpui::Stateful<Div>, ring: Hsla) -> gpui::Stateful<Div> {
    el.border_1()
        .border_color(transparent_black())
        .when(crate::focus_visible::keyboard(), move |d| d.focus(move |s| s.border_color(ring)))
}

// ---------------------------------------------------------------------------------- Slider

const THUMB: f32 = 14.0;

pub(crate) struct Slider {
    id: &'static str,
    focus: FocusHandle,
    track: Rc<Cell<Bounds<Pixels>>>,
    dragging: Rc<Cell<bool>>,
    min: i32,
    max: i32,
    step: i32,
    width: f32,
    unit: &'static str,
    get: Get,
    set: SetFn,
}

impl Slider {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        id: &'static str,
        range: (i32, i32, i32),
        width: f32,
        unit: &'static str,
        get: Get,
        set: SetFn,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            id,
            focus: cx.focus_handle().tab_stop(true),
            track: Rc::new(Cell::new(Bounds::default())),
            dragging: Rc::new(Cell::new(false)),
            min: range.0,
            max: range.1,
            step: range.2.max(1),
            width,
            unit,
            get,
            set,
        }
    }

    fn value_at(&self, x: f32) -> i32 {
        let b = self.track.get();
        let span = (f32::from(b.size.width) - THUMB).max(1.0);
        let f = ((x - f32::from(b.origin.x) - THUMB / 2.0) / span).clamp(0.0, 1.0);
        let raw = self.min as f32 + f * (self.max - self.min) as f32;
        let steps = ((raw - self.min as f32) / self.step as f32).round() as i32;
        (self.min + steps * self.step).clamp(self.min, self.max)
    }

    fn apply(&mut self, v: i32, cx: &mut Context<Self>) {
        let v = v.clamp(self.min, self.max);
        if v != (self.get)(cx) {
            (self.set)(v, cx);
        }
        cx.notify();
    }
}

impl Drag for Slider {
    fn drag_to(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        if self.dragging.get() {
            let v = self.value_at(f32::from(at.x));
            self.apply(v, cx);
        }
    }
    fn drag_end(&mut self, cx: &mut Context<Self>) {
        if self.dragging.replace(false) {
            cx.notify();
        }
    }
}

impl Render for Slider {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Pal::new(cx.theme());
        let v = (self.get)(cx).clamp(self.min, self.max);
        let frac = (v - self.min) as f32 / (self.max - self.min).max(1) as f32;
        let travel = (self.width - 2.0 - THUMB).max(0.0);
        let weak = cx.entity().downgrade();
        let (cell, dragging) = (self.track.clone(), self.dragging.clone());
        let measure = canvas(
            move |b, _, _| cell.set(b),
            move |_, _, window, _| register_drag(window, weak, dragging),
        )
        .absolute()
        .size_full();
        let line = div()
            .absolute()
            .top(px(10.0))
            .left(px(THUMB / 2.0))
            .w(px(travel))
            .h(px(4.0))
            .rounded_full()
            .bg(p.st.border_strong)
            .child(div().h_full().w(px(travel * frac)).rounded_full().bg(p.accent));
        // The thumb grows a halo on hover and while dragged (eased, no idle frames).
        let cfg = crate::settings_window::settings::controls::motion_cfg();
        let key = format!("slider:{}", self.id);
        let hot = self.dragging.get() || crate::settings_window::settings::controls::hovered(&key);
        let h = fx::toward(&key, hot, cfg.timed(veil_motion::Category::Hover, 140), veil_motion::Easing::EaseOut);
        let halo = 6.0 * h;
        let halo_el = div()
            .absolute()
            .top(px(12.0 - (THUMB / 2.0 + halo)))
            .left(px(travel * frac + THUMB / 2.0 - (THUMB / 2.0 + halo)))
            .size(px(THUMB + 2.0 * halo))
            .rounded_full()
            .bg(p.text.opacity(0.10 * h));
        let mut thumb = div()
            .absolute()
            .top(px(5.0))
            .left(px(travel * frac))
            .size(px(THUMB))
            .rounded_full()
            .bg(p.text)
            .border_1()
            .border_color(p.bg.opacity(0.6));
        thumb.style().box_shadow = Some(fx::shadow(1, &p));
        let hit = focus_ring(div().id(self.id).track_focus(&self.focus).tab_index(0), p.ring)
            .relative()
            .w(px(self.width))
            .h(px(24.0))
            .flex_none()
            .rounded(px(veil_design::radius::PANEL))
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                    window.focus(&this.focus);
                    this.dragging.set(true);
                    let v = this.value_at(f32::from(ev.position.x));
                    this.apply(v, cx);
                }),
            )
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                let cur = (this.get)(cx);
                let big = this.step * 4;
                let next = match ev.keystroke.key.as_str() {
                    "left" | "down" => cur - this.step,
                    "right" | "up" => cur + this.step,
                    "pagedown" => cur - big,
                    "pageup" => cur + big,
                    "home" => this.min,
                    "end" => this.max,
                    _ => return,
                };
                cx.stop_propagation();
                this.apply(next, cx);
            }))
            .child(measure)
            .child(line)
            .child(halo_el)
            .child(thumb);
        let hit = crate::settings_window::settings::controls::track_hover(hit, key);
        crate::settings_window::settings::controls::pump(_window);
        div()
            .flex()
            .items_center()
            .gap(px(12.0))
            .child(hit)
            .child(tnum(
                div().w(px(44.0)).flex_none().flex().justify_end().text_color(p.text2).child(SharedString::from(format!("{v}{}", self.unit))),
            ))
    }
}

// ------------------------------------------------------------------------------------ Dial

const DIAL: f32 = 56.0;

pub(crate) struct Dial {
    focus: FocusHandle,
    area: Rc<Cell<Bounds<Pixels>>>,
    dragging: Rc<Cell<bool>>,
    get: Get,
    set: SetFn,
}

impl Dial {
    pub fn new(get: Get, set: SetFn, cx: &mut Context<Self>) -> Self {
        Self {
            focus: cx.focus_handle().tab_stop(true),
            area: Rc::new(Cell::new(Bounds::default())),
            dragging: Rc::new(Cell::new(false)),
            get,
            set,
        }
    }

    fn apply(&mut self, deg: i32, cx: &mut Context<Self>) {
        let deg = deg.rem_euclid(360);
        if deg != (self.get)(cx) {
            (self.set)(deg, cx);
        }
        cx.notify();
    }
}

impl Drag for Dial {
    fn drag_to(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        if !self.dragging.get() {
            return;
        }
        let b = self.area.get();
        let c = b.center();
        let (dx, dy) = (f32::from(at.x - c.x), f32::from(at.y - c.y));
        if dx.abs() + dy.abs() < 3.0 {
            return;
        }
        // CSS convention: 0 = up, clockwise.
        let deg = dx.atan2(-dy).to_degrees().rem_euclid(360.0);
        self.apply(((deg / 5.0).round() as i32) * 5, cx);
    }
    fn drag_end(&mut self, cx: &mut Context<Self>) {
        if self.dragging.replace(false) {
            cx.notify();
        }
    }
}

impl Render for Dial {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Pal::new(cx.theme());
        let deg = (self.get)(cx).rem_euclid(360);
        let rad = (deg as f32).to_radians();
        let r = DIAL / 2.0 - 10.0;
        let (hx, hy) = (DIAL / 2.0 - 5.0 + r * rad.sin(), DIAL / 2.0 - 5.0 - r * rad.cos());
        let weak = cx.entity().downgrade();
        let (cell, dragging) = (self.area.clone(), self.dragging.clone());
        let measure = canvas(
            move |b, _, _| cell.set(b),
            move |_, _, window, _| register_drag(window, weak, dragging),
        )
        .absolute()
        .size_full();
        let face = focus_ring(div().id("tint-angle").track_focus(&self.focus).tab_index(0), p.ring)
            .relative()
            .size(px(DIAL))
            .flex_none()
            .rounded_full()
            .bg(p.elevated)
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                    window.focus(&this.focus);
                    this.dragging.set(true);
                    this.drag_to(ev.position, cx);
                }),
            )
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                let cur = (this.get)(cx);
                let next = match ev.keystroke.key.as_str() {
                    "left" | "down" => cur - 5,
                    "right" | "up" => cur + 5,
                    "pagedown" => cur - 45,
                    "pageup" => cur + 45,
                    "home" => 0,
                    _ => return,
                };
                cx.stop_propagation();
                this.apply(next, cx);
            }))
            .child(measure)
            .child(div().absolute().inset(px(3.0)).rounded_full().border_1().border_color(p.border))
            .child(div().absolute().left(px(DIAL / 2.0 - 2.0)).top(px(DIAL / 2.0 - 2.0)).size(px(4.0)).rounded_full().bg(p.text3))
            .child(div().absolute().left(px(hx)).top(px(hy)).size(px(10.0)).rounded_full().bg(p.text).border_1().border_color(p.bg));
        div()
            .flex()
            .items_center()
            .gap(px(12.0))
            .child(face)
            .child(tnum(div().w(px(44.0)).text_color(p.text2).child(SharedString::from(format!("{deg}\u{b0}")))))
    }
}

// ------------------------------------------------------------------------------ TintPicker

/// Where a [`TintPicker`] reads and writes its tint: the global window colour by default, or
/// any other store (a space's own colour while it is being edited).
type TintGet = Rc<dyn Fn(&App) -> FrameTint>;
type TintEdit = Rc<dyn Fn(&mut App, &dyn Fn(&mut FrameTint))>;

#[derive(Clone)]
pub(crate) struct TintTarget {
    get: TintGet,
    edit: TintEdit,
}

impl TintTarget {
    pub(crate) fn new(get: TintGet, edit: TintEdit) -> Self {
        Self { get, edit }
    }

    /// `appearance.tint` in the live settings.
    pub(crate) fn global() -> Self {
        Self {
            get: Rc::new(|cx: &App| crate::app::settings(cx).appearance.tint.clone()),
            edit: Rc::new(|cx: &mut App, f: &dyn Fn(&mut FrameTint)| {
                crate::app::update_settings(cx, |s| f(&mut s.appearance.tint));
            }),
        }
    }
}

fn tint_get(t: &TintTarget, f: fn(&FrameTint) -> i32) -> Get {
    let get = t.get.clone();
    Rc::new(move |cx: &App| f(&get(cx)))
}

/// Palette of up to three colours, angle dial and intensity slider; every change is live.
pub(crate) struct TintPicker {
    angle: Entity<Dial>,
    intensity: Entity<Slider>,
    /// Draw a small preview of the shell above the controls.
    preview: bool,
    target: TintTarget,
}

impl TintPicker {
    pub fn new(preview: bool, cx: &mut Context<Self>) -> Self {
        Self::with_target(preview, TintTarget::global(), cx)
    }

    pub fn with_target(preview: bool, target: TintTarget, cx: &mut Context<Self>) -> Self {
        let t = target.clone();
        let angle = cx.new(|cx| {
            Dial::new(
                tint_get(&t, |t| i32::from(t.angle)),
                {
                    let edit = t.edit.clone();
                    Rc::new(move |v, cx| edit(cx, &move |t: &mut FrameTint| t.angle = v.rem_euclid(360) as u16))
                },
                cx,
            )
        });
        let t = target.clone();
        let intensity = cx.new(|cx| {
            Slider::new(
                "tint-intensity",
                (0, 100, 5),
                160.0,
                "%",
                tint_get(&t, |t| i32::from(t.intensity)),
                {
                    let edit = t.edit.clone();
                    Rc::new(move |v, cx| edit(cx, &move |t: &mut FrameTint| t.intensity = v.clamp(0, 100) as u8))
                },
                cx,
            )
        });
        Self { angle, intensity, preview, target }
    }
}

fn swatch(i: usize, hex: &'static str, order: Option<usize>, count: usize, p: &Pal, target: &TintTarget) -> gpui::Stateful<Div> {
    let colour = hex_hsla(hex);
    let selected = order.is_some();
    let ink = if colour.l > 0.62 { gpui::black() } else { gpui::white() };
    let inner = div()
        .size(px(20.0))
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .bg(colour)
        .text_size(px(11.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(ink)
        .when_some(order.filter(|_| count > 1), |d, n| d.child(SharedString::from(n.to_string())))
        .when(order.is_some() && count <= 1, |d| d.child(crate::assets::icon("check", 12.0, ink)));
    let cfg = crate::settings_window::settings::controls::motion_cfg();
    let key = format!("swatch:{i}");
    let dur = cfg.timed(veil_motion::Category::Button, 320);
    let s = match crate::settings_window::settings::controls::transition_t(&key, u32::from(selected), dur) {
        Some((t, _)) => {
            let v = if cfg.reduced { t } else { fx::spring_progress(fx::knob_spring(), dur.as_secs_f32())(t) };
            if selected { v } else { 1.0 - v }
        }
        None => f32::from(u8::from(selected)),
    };
    let hover_key = format!("swatch-hover:{i}");
    let hv = fx::toward(&hover_key, crate::settings_window::settings::controls::hovered(&hover_key), cfg.timed(veil_motion::Category::Hover, 120), veil_motion::Easing::EaseOut);
    // Selected: the disc settles 2 px smaller inside the ring; hovered: it grows 1 px.
    let inner = inner.size(px(20.0 - 2.0 * s + 1.0 * hv * (1.0 - s.clamp(0.0, 1.0))));
    let el = div()
        .id(ElementId::Name(SharedString::from(format!("swatch-{i}"))))
        .size(px(28.0))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .border_2()
        .border_color(mix(transparent_black(), p.text, s.clamp(0.0, 1.0)))
        .child(inner);
    let el = crate::settings_window::settings::controls::track_hover(el, hover_key);
    let hex = hex.to_owned();
    let edit = target.edit.clone();
    let act: Act = Rc::new(move |_, cx| {
        let hex = hex.clone();
        edit(cx, &move |t: &mut FrameTint| toggle_color(&mut t.colors, &hex));
    });
    interactive(el, true, p, act)
}

impl Render for TintPicker {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let p = Pal::new(&theme);
        let st = crate::app::settings(cx).clone();
        let tint = (self.target.get)(cx);
        let n = tint.rgb().len();

        let none_selected = tint.colors.is_empty();
        let none = interactive(
            div()
                .id("swatch-none")
                .size(px(28.0))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .border_2()
                .border_color(if none_selected { p.text } else { transparent_black() })
                .child(
                    div()
                        .size(px(20.0))
                        .rounded_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .border_1()
                        .border_color(p.st.border_strong)
                        .child(crate::assets::icon("minus", 12.0, p.text2)),
                ),
            true,
            &p,
            {
                let edit = self.target.edit.clone();
                Rc::new(move |_, cx| edit(cx, &|t: &mut FrameTint| t.colors.clear()))
            },
        );
        let swatches = div()
            .flex()
            .flex_wrap()
            .gap(px(4.0))
            .child(none)
            .children(PALETTE.iter().enumerate().map(|(i, (_, hex))| swatch(i, hex, position_of(&tint.colors, hex), tint.colors.len(), &p, &self.target)));

        let hint = if n == 0 {
            "No tint: the frame keeps the theme colour."
        } else if n == 1 {
            "Add a second colour for a gradient. Select a colour again to remove it."
        } else {
            "Select a colour again to remove it. A fourth pick replaces the third."
        };
        let labelled = |label: &'static str, control: gpui::AnyElement| {
            div()
                .flex()
                .items_center()
                .gap(px(16.0))
                .child(div().w(px(72.0)).flex_none().text_color(p.text2).child(label))
                .child(control)
        };

        crate::settings_window::settings::controls::pump(_window);
        div()
            .flex()
            .flex_col()
            .gap(px(16.0))
            .when(self.preview, |d| {
                d.child(browser_mock(Mock {
                    theme: &theme,
                    layout: st.layout,
                    tint: &tint,
                    radius: st.appearance.page_radius,
                    compact: st.appearance.compact,
                    w: 240.0,
                    h: 150.0,
                }))
            })
            .child(swatches)
            .child(div().text_size(px(12.0)).text_color(p.text3).child(hint))
            .when(n >= 2, |d| d.child(labelled("Angle", self.angle.clone().into_any_element())))
            .when(n >= 1, |d| d.child(labelled("Intensity", self.intensity.clone().into_any_element())))
    }
}
