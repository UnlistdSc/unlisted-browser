//! The Zen-style colour field: hue across, lightness down. Click to place up to three dots,
//! drag a dot to move it, right-click a dot (or use the chips below) to remove it. Every move
//! is written live to the tint of the selected target (all spaces, or one space).

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    App, Bounds, Context, DispatchPhase, InteractiveElement, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, ParentElement, Pixels, Point, Render, Rgba, Styled, WeakEntity, Window, canvas, div,
    fill, hsla, linear_color_stop, linear_gradient, point, px, size,
};
use veil_core::settings::{FrameTint, Settings};

use super::controls::Pal;
use crate::app;
use crate::theme::ThemeExt;

pub(super) const FIELD_W: f32 = 360.0;
pub(super) const FIELD_H: f32 = 132.0;
const SAT: f32 = 0.52;
const L_TOP: f32 = 0.86;
const L_SPAN: f32 = 0.56;
const DOT: f32 = 18.0;
/// A press this close (px) to a dot grabs it instead of adding one.
const GRAB: f32 = 12.0;

/// The tint of `space` (0 = the global window colour). A space without its own tint reads as
/// empty here; the caller decides how to present inheritance.
pub(super) fn tint_of(st: &Settings, space: u32) -> FrameTint {
    if space == 0 {
        return st.appearance.tint.clone();
    }
    st.spaces.iter().find(|s| s.id == space).and_then(|s| s.tint.clone()).unwrap_or_default()
}

/// Whether `space` has no tint of its own (it inherits the global one).
pub(super) fn inherits(st: &Settings, space: u32) -> bool {
    space != 0 && st.spaces.iter().find(|s| s.id == space).is_some_and(|s| s.tint.is_none())
}

/// Changes the tint of `space` through the single settings entry point.
pub(super) fn edit_tint(cx: &mut App, space: u32, f: impl FnOnce(&mut FrameTint)) {
    app::update_settings(cx, |s| {
        if space == 0 {
            f(&mut s.appearance.tint);
        } else if let Some(sp) = s.spaces.iter_mut().find(|d| d.id == space) {
            f(sp.tint.get_or_insert_with(FrameTint::default));
        }
    });
}

/// `#RRGGBB` of the field at fractions (`xf` hue, `yf` lightness) of its size.
fn hex_at(xf: f32, yf: f32) -> String {
    let c: Rgba = hsla(xf.clamp(0.0, 1.0) * 0.9999, SAT, L_TOP - L_SPAN * yf.clamp(0.0, 1.0), 1.0).into();
    let b = |v: f32| (v * 255.0).round().clamp(0.0, 255.0) as u8;
    format!("#{:02X}{:02X}{:02X}", b(c.r), b(c.g), b(c.b))
}

/// Where `hex` sits in the field (fractions); colours off the field's saturation land on the
/// nearest hue and lightness.
pub(super) fn frac_of(hex: &str) -> (f32, f32) {
    let Some((r, g, b)) = FrameTint::parse(hex) else { return (0.5, 0.5) };
    let c = gpui::Hsla::from(Rgba { r: f32::from(r) / 255.0, g: f32::from(g) / 255.0, b: f32::from(b) / 255.0, a: 1.0 });
    (c.h.clamp(0.0, 1.0), ((L_TOP - c.l) / L_SPAN).clamp(0.0, 1.0))
}

pub(crate) struct ColourField {
    area: Rc<Cell<Bounds<Pixels>>>,
    /// Index of the dot being dragged.
    drag: Rc<Cell<Option<usize>>>,
    focus: gpui::FocusHandle,
    /// Selected target: 0 = all spaces, else a space id (shared with the page).
    target: Rc<Cell<u32>>,
}

impl ColourField {
    pub fn new(target: Rc<Cell<u32>>, cx: &mut Context<Self>) -> Self {
        Self {
            area: Rc::new(Cell::new(Bounds::default())),
            drag: Rc::new(Cell::new(None)),
            focus: cx.focus_handle().tab_stop(true),
            target,
        }
    }

    fn local(&self, at: Point<Pixels>) -> (f32, f32) {
        let b = self.area.get();
        let w = f32::from(b.size.width).max(1.0);
        let h = f32::from(b.size.height).max(1.0);
        (((f32::from(at.x) - f32::from(b.origin.x)) / w).clamp(0.0, 1.0), ((f32::from(at.y) - f32::from(b.origin.y)) / h).clamp(0.0, 1.0))
    }

    /// The dot nearest to the fractions, with its distance in px.
    fn nearest(&self, colors: &[String], xf: f32, yf: f32) -> Option<(usize, f32)> {
        let b = self.area.get();
        let (w, h) = (f32::from(b.size.width), f32::from(b.size.height));
        colors
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let (cx, cy) = frac_of(c);
                (i, (((cx - xf) * w).powi(2) + ((cy - yf) * h).powi(2)).sqrt())
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
    }

    fn move_dot(&self, i: usize, xf: f32, yf: f32, cx: &mut Context<Self>) {
        let hex = hex_at(xf, yf);
        edit_tint(cx, self.target.get(), move |t| {
            if let Some(c) = t.colors.get_mut(i) {
                *c = hex;
            }
        });
        cx.notify();
    }

    fn press(&mut self, at: Point<Pixels>, remove: bool, cx: &mut Context<Self>) {
        let (xf, yf) = self.local(at);
        let space = self.target.get();
        let colors = tint_of(app::settings(cx), space).colors;
        let near = self.nearest(&colors, xf, yf).filter(|(_, d)| *d <= GRAB);
        if remove {
            if let Some((i, _)) = near {
                edit_tint(cx, space, move |t| {
                    if i < t.colors.len() {
                        t.colors.remove(i);
                    }
                });
            }
            cx.notify();
            return;
        }
        match near {
            Some((i, _)) => self.drag.set(Some(i)),
            None if colors.len() < FrameTint::MAX_COLORS => {
                let hex = hex_at(xf, yf);
                edit_tint(cx, space, move |t| t.colors.push(hex));
                self.drag.set(Some(colors.len()));
            }
            None => {
                // Three dots already: the closest one jumps to the press.
                if let Some((i, _)) = self.nearest(&colors, xf, yf) {
                    self.move_dot(i, xf, yf, cx);
                    self.drag.set(Some(i));
                }
            }
        }
        cx.notify();
    }

    fn key(&mut self, key: &str, shift: bool, cx: &mut Context<Self>) -> bool {
        let space = self.target.get();
        let colors = tint_of(app::settings(cx), space).colors;
        let Some(last) = colors.len().checked_sub(1) else {
            if matches!(key, "enter" | "space") {
                let hex = hex_at(0.58, 0.45);
                edit_tint(cx, space, move |t| t.colors.push(hex));
                cx.notify();
                return true;
            }
            return false;
        };
        let (xf, yf) = frac_of(&colors[last]);
        let step = if shift { 0.08 } else { 0.02 };
        match key {
            "left" => self.move_dot(last, xf - step, yf, cx),
            "right" => self.move_dot(last, xf + step, yf, cx),
            "up" => self.move_dot(last, xf, yf - step, cx),
            "down" => self.move_dot(last, xf, yf + step, cx),
            "delete" | "backspace" => {
                edit_tint(cx, space, move |t| {
                    t.colors.pop();
                });
                cx.notify();
            }
            _ => return false,
        }
        true
    }
}

/// Window-level listeners of a drag in progress.
fn register_drag(window: &mut Window, this: WeakEntity<ColourField>, drag: Rc<Cell<Option<usize>>>) {
    let moves = this.clone();
    let flag = drag.clone();
    window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
        if phase != DispatchPhase::Bubble || flag.get().is_none() {
            return;
        }
        let held = ev.pressed_button == Some(MouseButton::Left);
        // Off-screen hover-reset moves (x = -10000) say nothing about the button.
        if !held && f32::from(ev.position.x) < -1000.0 {
            return;
        }
        let at = ev.position;
        let _ = moves.update(cx, |s, cx| {
            if !held {
                s.drag.set(None);
                cx.notify();
            } else if let Some(i) = s.drag.get() {
                let (xf, yf) = s.local(at);
                s.move_dot(i, xf, yf, cx);
            }
        });
    });
    window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
        if phase == DispatchPhase::Bubble && drag.get().is_some() {
            let _ = this.update(cx, |s, cx| {
                s.drag.set(None);
                cx.notify();
            });
        }
    });
}

impl Render for ColourField {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Pal::new(cx.theme());
        let colors = tint_of(app::settings(cx), self.target.get()).colors;
        let focused = self.focus.is_focused(window) && crate::focus_visible::keyboard();
        let (cell, drag, weak) = (self.area.clone(), self.drag.clone(), cx.entity().downgrade());
        let surface = canvas(
            move |b, _, _| cell.set(b),
            move |b, _, window, _| {
                // Rows of six horizontal gradients: for a fixed lightness the hue sweep is exactly
                // piecewise linear between the six primary hues.
                let rows = (f32::from(b.size.height) / 3.0).ceil().max(1.0) as usize;
                let (w, h) = (f32::from(b.size.width), f32::from(b.size.height));
                let seg = w / 6.0;
                for r in 0..rows {
                    let t = (r as f32 + 0.5) / rows as f32;
                    let l = L_TOP - L_SPAN * t;
                    let y0 = h * r as f32 / rows as f32;
                    let y1 = (h * (r + 1) as f32 / rows as f32 + 1.0).min(h);
                    for k in 0..6 {
                        let c0 = hsla(k as f32 / 6.0, SAT, l, 1.0);
                        let c1 = hsla((k as f32 + 1.0) / 6.0 - 0.0001, SAT, l, 1.0);
                        let x0 = seg * k as f32;
                        let x1 = (seg * (k + 1) as f32 + 1.0).min(w);
                        let bounds = Bounds { origin: point(b.origin.x + px(x0), b.origin.y + px(y0)), size: size(px(x1 - x0), px(y1 - y0)) };
                        window.paint_quad(fill(bounds, linear_gradient(90., linear_color_stop(c0, 0.), linear_color_stop(c1, 1.))));
                    }
                }
                register_drag(window, weak, drag);
            },
        )
        .absolute()
        .size_full();

        let dots = colors.iter().enumerate().map(|(i, hex)| {
            let (xf, yf) = frac_of(hex);
            let colour: gpui::Hsla = FrameTint::parse(hex)
                .map_or(gpui::black(), |(r, g, b)| Rgba { r: f32::from(r) / 255.0, g: f32::from(g) / 255.0, b: f32::from(b) / 255.0, a: 1.0 }.into());
            div()
                .absolute()
                .left(px(FIELD_W * xf - DOT / 2.0))
                .top(px(FIELD_H * yf - DOT / 2.0))
                .size(px(DOT))
                .rounded_full()
                .border_1()
                .border_color(gpui::black().opacity(0.35))
                .bg(gpui::white())
                .flex()
                .items_center()
                .justify_center()
                .child(div().size(px(DOT - 6.0)).rounded_full().bg(colour))
                .id(("colour-dot", i))
        });

        let ring = if focused { p.ring } else { p.border };
        div()
            .id("colour-field")
            .track_focus(&self.focus)
            .tab_index(0)
            .relative()
            .w(px(FIELD_W + 2.0))
            .h(px(FIELD_H + 2.0))
            .flex_none()
            .rounded(px(veil_design::radius::CONTROL))
            .border_1()
            .border_color(ring)
            .cursor_crosshair()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                    window.focus(&this.focus);
                    this.press(ev.position, false, cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, ev: &MouseDownEvent, _, cx| this.press(ev.position, true, cx)),
            )
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                if this.key(ev.keystroke.key.as_str(), ev.keystroke.modifiers.shift, cx) {
                    cx.stop_propagation();
                }
            }))
            .child(surface)
            .children(dots)
    }
}
