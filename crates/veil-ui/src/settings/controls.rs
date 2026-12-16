//! Small reusable controls (toggle, radio row, segmented control, stepper, button).
//! All colours come from the active theme; focusable controls get a visible focus ring.
//!
//! Motion: controls animate state changes with one-shot GPUI animations whose durations
//! and easing come from `veil-motion` (`set_motion` is called once per render by the
//! owning window). An animation exists only for `duration` after a state change; nothing
//! runs while idle, and with motion off or reduced the change is instant.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    Animation, AnimationExt, AnyElement, App, Div, ElementId, FontWeight, Hsla, InteractiveElement, IntoElement,
    ParentElement, SharedString, Stateful, StatefulInteractiveElement, Styled, Window, div, prelude::*, px,
    transparent_black,
};
use veil_design::Theme;
use veil_motion::{Category, MotionConfig};

use crate::theme::hsla;

thread_local! {
    static HOVER: RefCell<std::collections::HashSet<String>> = RefCell::new(std::collections::HashSet::new());
    static QUERY: RefCell<String> = const { RefCell::new(String::new()) };
    static MOTION: Cell<Option<MotionConfig>> = const { Cell::new(None) };
    static LAST: RefCell<HashMap<String, Last>> = RefCell::new(HashMap::new());
    static NEED_FRAME: Cell<bool> = const { Cell::new(false) };
}

struct Last {
    value: u32,
    from: u32,
    since: Instant,
    generation: u32,
}

/// Publishes the resolved motion config for the controls rendered next.
pub(crate) fn set_motion(cfg: MotionConfig) {
    MOTION.with(|m| m.set(Some(cfg)));
}

/// The motion config published by the window rendering now (defaults when none was set).
pub(crate) fn motion_cfg() -> MotionConfig {
    MOTION.with(Cell::get).unwrap_or_else(|| MotionConfig::resolve(&veil_core::settings::MotionSettings::default(), false))
}

fn motion_duration(cat: Category) -> Duration {
    MOTION.with(Cell::get).map_or(Duration::ZERO, |c| c.duration(cat))
}

/// A spec-specific duration (ms) scaled by the category's speed knobs / reduced motion.
fn motion_timed(cat: Category, ms: u32) -> Duration {
    MOTION.with(Cell::get).map_or(Duration::ZERO, |c| c.timed(cat, ms))
}

fn easing(cat: Category) -> veil_motion::Easing {
    MOTION.with(Cell::get).map_or(veil_motion::Easing::EaseOut, |c| c.easing(cat))
}

/// Tracks the last value rendered for `key`. Returns `(generation, from)` while a change to
/// `value` is still within `dur` of happening, so repeated renders keep the same animation id.
pub(crate) fn transition(key: &str, value: u32, dur: Duration) -> Option<(u32, u32)> {
    LAST.with(|m| {
        let mut m = m.borrow_mut();
        let Some(l) = m.get_mut(key) else {
            m.insert(key.to_owned(), Last { value, from: value, since: Instant::now(), generation: 0 });
            return None;
        };
        if l.value != value {
            l.from = l.value;
            l.value = value;
            l.since = Instant::now();
            l.generation += 1;
        }
        (!dur.is_zero() && l.from != l.value && l.since.elapsed() < dur).then_some((l.generation, l.from))
    })
}

/// Like [`transition`], but returns the linear progress (0..1) of the running change and its
/// start value, and asks the owning window for another frame (see [`pump`]).
pub(crate) fn transition_t(key: &str, value: u32, dur: Duration) -> Option<(f32, u32)> {
    let (_, from) = transition(key, value, dur)?;
    let t = LAST.with(|m| m.borrow().get(key).map_or(1.0, |l| l.since.elapsed().as_secs_f32() / dur.as_secs_f32().max(1e-3)));
    if t >= 1.0 {
        return None;
    }
    NEED_FRAME.with(|f| f.set(true));
    Some((t, from))
}

/// Requests the next frame when a [`transition_t`] value was in flight during this render.
/// Call once at the end of `render` of every surface that uses time-sampled transitions; an
/// idle window never requests a frame.
pub(crate) fn pump(window: &mut Window) {
    if NEED_FRAME.with(|f| f.replace(false)) {
        window.request_animation_frame();
    }
}

/// Whether the pointer is over the element registered with [`track_hover`] under `key`.
pub(crate) fn hovered(key: &str) -> bool {
    HOVER.with(|h| h.borrow().contains(key))
}

/// Records hover enter/leave of `el` under `key` and repaints, so the next render can
/// animate the change (no frame is requested once the transition has finished).
pub(crate) fn track_hover(el: Stateful<Div>, key: String) -> Stateful<Div> {
    el.on_hover(move |on, window, _| {
        HOVER.with(|h| {
            let mut h = h.borrow_mut();
            if *on {
                h.insert(key.clone());
            } else {
                h.remove(&key);
            }
        });
        window.refresh();
    })
}

/// Linear blend of two colours in RGB space.
pub(crate) fn mix(a: Hsla, b: Hsla, t: f32) -> Hsla {
    let (a, b) = (a.to_rgb(), b.to_rgb());
    let l = |x: f32, y: f32| x + (y - x) * t;
    gpui::Rgba { r: l(a.r, b.r), g: l(a.g, b.g), b: l(a.b, b.b), a: l(a.a, b.a) }.into()
}

fn anim(cat: Category, dur: Duration) -> Animation {
    let e = easing(cat);
    Animation::new(dur).with_easing(move |t| e.apply(t))
}

/// Knob animation: a *linear* GPUI animation plus the progress curve to apply inside the
/// animator. GPUI debug-asserts that eased progress stays within 0..1, so a spring that
/// overshoots must never be passed as the easing itself.
fn knob_anim(dur: Duration) -> (Animation, Rc<dyn Fn(f32) -> f32>) {
    let reduced = MOTION.with(Cell::get).is_none_or(|c| c.reduced);
    let curve: Rc<dyn Fn(f32) -> f32> = if reduced {
        let e = easing(Category::Button);
        Rc::new(move |t| e.apply(t))
    } else {
        Rc::new(super::fx::spring_progress(super::fx::knob_spring(), dur.as_secs_f32()))
    };
    (Animation::new(dur), curve)
}

fn anim_id(key: &str, generation: u32) -> ElementId {
    (SharedString::from(key.to_owned()), generation as usize).into()
}

/// Activation callback shared by click and keyboard (Enter/Space) paths.
pub(crate) type Act = Rc<dyn Fn(&mut Window, &mut App)>;

#[derive(Clone, Copy)]
pub(crate) struct Pal {
    pub bg: Hsla,
    /// Internal page background (`surface`, PDR §8).
    pub surface: Hsla,
    pub sidebar: Hsla,
    pub elevated: Hsla,
    pub border: Hsla,
    pub text: Hsla,
    pub text2: Hsla,
    pub text3: Hsla,
    pub accent: Hsla,
    pub accent_text: Hsla,
    pub danger: Hsla,
    pub ring: Hsla,
    pub radius_sm: f32,
    /// Radii by role (PDR §8): buttons 6-8, inputs 9-12, menus 10, dialogs 12.
    pub r_btn: f32,
    pub r_input: f32,
    pub r_menu: f32,
    pub r_dialog: f32,
    pub size: f32,
    /// Hover / pressed / selected / strong border / success (Obsidian PDR §8).
    pub st: crate::theme::StateTokens,
    /// Dark appearance (shadows read less there, so they are drawn stronger).
    pub dark: bool,
    /// Renaissance tokens when the Renaissance shell is active (flat rows, 28 px controls).
    pub ren: Option<crate::browser_window::RenaissanceTokens>,
}

impl Pal {
    pub fn new(t: &Theme) -> Self {
        let mut pal = Self::classic(t);
        if crate::browser_window::renaissance_enabled() {
            // Settings follows the user's theme: every colour comes from the active palette.
            let r = crate::browser_window::RenaissanceTokens::from_theme(t);
            pal.bg = r.surface;
            pal.surface = r.surface;
            pal.sidebar = r.surface;
            pal.elevated = r.surface;
            pal.border = r.divider;
            pal.text = r.text;
            pal.text2 = r.muted;
            pal.text3 = mix(r.muted, r.disabled, 0.5);
            pal.accent = r.accent;
            pal.accent_text = r.accent_text;
            pal.danger = r.danger;
            pal.ring = r.focus;
            pal.radius_sm = veil_design::radius::CONTROL;
            pal.r_btn = veil_design::radius::CONTROL;
            pal.r_input = veil_design::radius::CONTROL;
            pal.r_menu = veil_design::radius::PANEL;
            pal.r_dialog = veil_design::radius::PANEL;
            pal.size = 13.0;
            pal.st.hover = r.hover;
            pal.st.pressed = r.pressed;
            pal.st.selected = r.selected;
            pal.st.border_strong = r.divider;
            pal.ren = Some(r);
        }
        pal
    }

    fn classic(t: &Theme) -> Self {
        let p = &t.palette;
        Self {
            ren: None,
            bg: hsla(p.window_bg),
            surface: hsla(p.surface),
            sidebar: hsla(p.sidebar),
            elevated: hsla(p.elevated),
            border: hsla(p.border).opacity(t.metrics.border_opacity),
            text: hsla(p.text),
            text2: hsla(p.text_secondary),
            text3: hsla(p.text_muted),
            accent: hsla(p.accent),
            accent_text: hsla(p.accent_text),
            danger: hsla(p.danger),
            ring: hsla(p.focus_ring),
            radius_sm: veil_design::radius::CONTROL,
            r_btn: veil_design::radius::CONTROL,
            r_input: veil_design::radius::CONTROL,
            r_menu: veil_design::radius::PANEL,
            r_dialog: veil_design::radius::PANEL,
            size: t.typography.ui_font_size,
            st: crate::theme::state_tokens(t),
            dark: t.appearance == veil_design::Appearance::Dark,
        }
    }
}

/// Makes `el` activatable by mouse and keyboard (GPUI turns Enter/Space on a
/// focused element into a click). Disabled elements are dimmed and skipped by Tab.
pub(crate) fn interactive(el: Stateful<Div>, enabled: bool, p: &Pal, act: Act) -> Stateful<Div> {
    if !enabled {
        return el.opacity(0.45).cursor_not_allowed();
    }
    let ring = p.ring;
    el.tab_index(0).cursor_pointer().when(crate::focus_visible::keyboard(), |d| d.focus(move |s| s.border_color(ring))).on_click(move |_, window, cx| act(window, cx))
}

/// Small muted group heading.
pub(crate) fn heading(text: impl Into<SharedString>, p: &Pal) -> Div {
    if p.ren.is_some_and(|r| r.nero) {
        let text: SharedString = text.into();
        return crate::theme::section_label(&text, p.text2);
    }
    if p.ren.is_some() {
        return div().text_size(px(13.)).line_height(px(18.)).font_weight(FontWeight::MEDIUM).text_color(p.text3).child(text.into());
    }
    div().text_size(px(15.)).line_height(px(22.)).font_weight(FontWeight::SEMIBOLD).text_color(p.text).child(text.into())
}

/// Secondary explanatory text.
pub(crate) fn note(text: impl Into<SharedString>, p: &Pal) -> Div {
    div().text_size(px(p.size - 1.)).text_color(p.text3).child(text.into())
}

/// Small group label (11-12 px, 500, muted) above a list or table.
pub(crate) fn label_small(text: impl Into<SharedString>, p: &Pal) -> Div {
    div().text_size(px(12.)).line_height(px(16.)).font_weight(FontWeight::MEDIUM).text_color(p.text3).child(text.into())
}

/// Empty state: a short title and an optional one-line hint, left aligned, no artwork.
pub(crate) fn empty_state(title: impl Into<SharedString>, hint: Option<&str>, p: &Pal) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(4.))
        .pt(px(16.))
        .child(div().text_size(px(13.)).line_height(px(20.)).font_weight(FontWeight::MEDIUM).text_color(p.text2).child(title.into()))
        .when_some(hint, |d, h| d.child(div().text_size(px(12.)).line_height(px(18.)).text_color(p.text3).child(SharedString::from(h.to_owned()))))
}

/// Enables tabular (fixed-width) digits for counts, sizes and times.
pub(crate) fn tnum<E: Styled>(mut el: E) -> E {
    el.text_style().get_or_insert_with(Default::default).font_features =
        Some(gpui::FontFeatures(std::sync::Arc::new(vec![("tnum".to_owned(), 1)])));
    el
}

pub(crate) fn error_text(text: impl Into<SharedString>, p: &Pal) -> Div {
    div().text_size(px(p.size - 1.)).text_color(p.danger).child(text.into())
}

/// Setting row: label (+ optional one-line description) on the left, control on the right.
pub(crate) fn row(p: &Pal, label: &str, desc: Option<&str>, control: impl IntoElement) -> Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(16.))
        .min_h(px(if p.ren.is_some() { 48. } else { 52. }))
        .py(px(8.))
        .child(
            div()
                .flex()
                .flex_col()
                .min_w_0()
                .flex_1()
                .child(
                    div()
                        .text_size(px(13.))
                        .line_height(px(20.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(p.text)
                        .child(highlighted(label, p)),
                )
                .when_some(desc, |d, t| {
                    d.child(div().text_size(px(12.)).line_height(px(18.)).text_color(p.text3).child(highlighted(t, p)))
                }),
        )
        .child(div().flex_none().child(control))
}

/// Renaissance toggle: 32x18 track, `selected` fill when on, `text` knob, linear slide (no overshoot).
fn toggle_ren(id: ElementId, on: bool, enabled: bool, p: &Pal, r: crate::browser_window::RenaissanceTokens, act: Act) -> Stateful<Div> {
    const TRAVEL: f32 = 14.0;
    let key = format!("toggle:{id}");
    let dur = motion_timed(Category::Button, 120);
    let tr = transition(&key, u32::from(on), dur);
    // On: the theme's accent track with an `accent_text` knob, so the state reads at a glance.
    // Off: a track the eye finds on the page (a wash of the text colour), not just an outline.
    let (off_bg, on_bg) = (p.text.opacity(0.12), r.accent);
    let (off_knob, on_knob) = (r.muted, r.accent_text);
    let knob = div().w(px(12.)).h(px(12.)).rounded_full().bg(if on { on_knob } else { off_knob });
    let (bg, border) = if on { (on_bg, r.accent) } else { (off_bg, p.text.opacity(0.18)) };
    let knob = knob.ml(px(if on { TRAVEL } else { 0. }));
    let knob = match tr {
        Some((generation, _)) => {
            let (from, to) = (if on { 0.0 } else { TRAVEL }, if on { TRAVEL } else { 0.0 });
            knob.with_animation(anim_id(&format!("{key}:thumb"), generation), anim(Category::Button, dur), move |d, t| {
                d.ml(px(from + (to - from) * t))
            })
            .into_any_element()
        }
        None => knob.into_any_element(),
    };
    let track = div().w(px(32.)).h(px(18.)).rounded_full().flex().items_center().px(px(2.)).border_1().border_color(border).bg(bg).child(knob);
    let wrap = div().id(id).p(px(1.)).rounded_full().border_1().border_color(transparent_black()).child(track);
    interactive(wrap, enabled, p, act)
}

pub(crate) fn toggle(id: impl Into<ElementId>, on: bool, enabled: bool, p: &Pal, act: Act) -> Stateful<Div> {
    const TRAVEL: f32 = 16.0;
    if let Some(r) = p.ren {
        return toggle_ren(id.into(), on, enabled, p, r, act);
    }
    let id: ElementId = id.into();
    let key = format!("toggle:{id}");
    // The knob settles with a small spring (plain ease when reduced) and stretches while it
    // travels; the state itself changes immediately.
    let dur = motion_timed(Category::Button, 300);
    let tr = transition(&key, u32::from(on), dur);
    let pos = |on: bool| if on { 1.0 } else { 0.0 };
    let (off_bg, on_bg) = (p.elevated, p.accent);
    let (off_border, on_border) = (p.st.border_strong, p.accent);
    let (off_thumb, on_thumb) = (p.text2, p.accent_text);
    let colors = move |t: f32| {
        // `t` is the progress toward the *current* state.
        let t = t.clamp(0.0, 1.0);
        let (bg, border, thumb) = if on { (off_bg, off_border, off_thumb) } else { (on_bg, on_border, on_thumb) };
        let (tbg, tborder, tthumb) = if on { (on_bg, on_border, on_thumb) } else { (off_bg, off_border, off_thumb) };
        (mix(bg, tbg, t), mix(border, tborder, t), mix(thumb, tthumb, t))
    };
    let (bg0, border0, thumb0) = colors(1.0);
    let shadow = vec![gpui::BoxShadow {
        color: gpui::black().opacity(if p.dark { 0.35 } else { 0.18 }),
        offset: gpui::point(px(0.), px(1.)),
        blur_radius: px(2.),
        spread_radius: px(0.),
    }];
    let mut thumb = div().w(px(14.)).h(px(14.)).rounded_full().bg(thumb0).ml(px(pos(on) * TRAVEL));
    thumb.style().box_shadow = Some(shadow);
    let curve = knob_anim(dur).1;
    let thumb = match tr {
        Some((generation, _)) => {
            let (from, to) = (pos(!on), pos(on));
            thumb
                .with_animation(anim_id(&format!("{key}:thumb"), generation), knob_anim(dur).0, move |d, t| {
                    let t = curve(t);
                    // Stretch up to 4 px mid-travel, anchored on the leading edge.
                    let stretch = 4.0 * (std::f32::consts::PI * t.clamp(0.0, 1.0)).sin();
                    let x = (from + (to - from) * t) * TRAVEL - if to < from { stretch } else { 0.0 };
                    d.ml(px(x.clamp(-1.0, TRAVEL + 1.0))).w(px(14.0 + stretch)).bg(colors(t).2)
                })
                .into_any_element()
        }
        None => thumb.into_any_element(),
    };
    let track = div()
        .w(px(36.))
        .h(px(20.))
        .rounded_full()
        .flex()
        .items_center()
        .px(px(2.))
        .border_1()
        .border_color(border0)
        .bg(bg0)
        .child(thumb);
    let track = match tr {
        Some((generation, _)) => track
            .with_animation(anim_id(&format!("{key}:track"), generation), anim(Category::Button, dur), move |d, t| {
                let (bg, border, _) = colors(t);
                d.bg(bg).border_color(border)
            })
            .into_any_element(),
        None => track.into_any_element(),
    };
    // 36x20 track inside a 1px ring (the ring carries the keyboard focus colour).
    let wrap = div().id(id).p(px(1.)).rounded_full().border_1().border_color(transparent_black()).child(track);
    interactive(wrap, enabled, p, act)
}

/// Segmented control with a sliding selection indicator. Every segment has the same
/// `seg_w`, so the indicator can be positioned without measuring.
pub(crate) fn segmented(
    id: &'static str,
    labels: &[&str],
    selected: usize,
    enabled: bool,
    seg_w: f32,
    p: &Pal,
    acts: Vec<Act>,
) -> AnyElement {
    const H: f32 = 24.0;
    const PAD: f32 = 2.0;
    let dur = motion_duration(Category::Button);
    let key = format!("segmented:{id}");
    let tr = transition(&key, selected as u32, dur);
    let left = move |i: f32| PAD + i * seg_w;
    let indicator = div()
        .absolute()
        .top(px(PAD))
        .left(px(left(selected as f32)))
        .w(px(seg_w))
        .h(px(H))
        .rounded(px(p.r_btn))
        .bg(p.st.selected);
    let indicator = match tr {
        Some((generation, from)) => {
            let (from, to) = (from as f32, selected as f32);
            indicator
                .with_animation(anim_id(&key, generation), anim(Category::Button, dur), move |d, t| {
                    d.left(px(left(from + (to - from) * t)))
                })
                .into_any_element()
        }
        None => indicator.into_any_element(),
    };
    let segments = labels.iter().zip(acts).enumerate().map(|(i, (label, act))| {
        let el = div()
            .id((id, i))
            .w(px(seg_w))
            .h(px(H))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(p.r_btn))
            .border_1()
            .border_color(transparent_black())
            .text_color(if i == selected { p.text } else { p.text2 })
            .child(SharedString::from((*label).to_owned()));
        interactive(el, enabled, p, act)
    });
    div()
        .relative()
        .flex()
        .flex_none()
        .p(px(PAD))
        .rounded(px(p.r_btn))
        .border_1()
        .border_color(p.border)
        .bg(p.elevated)
        .child(indicator)
        .children(segments)
        .into_any_element()
}

/// A selectable row with a radio dot, label and optional description.
pub(crate) fn radio_row(
    id: impl Into<ElementId>,
    selected: bool,
    label: &str,
    desc: Option<String>,
    enabled: bool,
    p: &Pal,
    act: Act,
) -> Stateful<Div> {
    let id: ElementId = id.into();
    let key = format!("radio:{id}");
    let dur = motion_duration(Category::Button);
    let tr = transition(&key, u32::from(selected), dur);
    // The inner dot scales and fades in (or out) around the state change.
    let inner = (selected || tr.is_some()).then(|| {
        let dot = div().w(px(6.)).h(px(6.)).rounded_full().bg(p.accent);
        match tr {
            Some((generation, _)) => dot
                .with_animation(anim_id(&key, generation), anim(Category::Button, dur), move |d, t| {
                    let s = if selected { t } else { 1.0 - t };
                    d.w(px(6.0 * s)).h(px(6.0 * s)).opacity(s)
                })
                .into_any_element(),
            None => dot.into_any_element(),
        }
    });
    let dot = div()
        .flex_none()
        .mt(px(2.))
        .w(px(14.))
        .h(px(14.))
        .rounded_full()
        .border_1()
        .border_color(if selected { p.accent } else { p.text3 })
        .flex()
        .items_center()
        .justify_center()
        .children(inner);
    let hover = p.st.hover;
    let base = div()
        .id(id)
        .flex()
        .items_start()
        .gap(px(8.))
        .px(px(8.))
        .py(px(6.))
        .rounded(px(p.r_btn))
        .border_1()
        .border_color(transparent_black())
        .when(selected, |d| d.bg(p.st.selected))
        .when(enabled && !selected, move |d| d.hover(move |s| s.bg(hover)))
        .child(dot)
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .min_w_0()
                .child(div().text_color(p.text).child(highlighted(label, p)))
                .when_some(desc, |d, t| d.child(div().text_size(px(p.size - 1.)).text_color(p.text3).child(highlighted(&t, p)))),
        );
    interactive(base, enabled, p, act)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ButtonKind {
    Normal,
    /// Silver accent fill: the one affirmative action of a dialog or page.
    Primary,
    /// Destructive actions only.
    Danger,
}

pub(crate) fn button(
    id: impl Into<ElementId>,
    label: &str,
    kind: ButtonKind,
    enabled: bool,
    p: &Pal,
    act: Act,
) -> Stateful<Div> {
    let id: ElementId = id.into();
    if p.ren.is_some() {
        return site_button(id, label, kind, enabled, p, act);
    }
    let key = format!("button:{id}");
    let (bg, fg, border, hover) = match kind {
        ButtonKind::Normal => (p.elevated, p.text, p.border, p.st.hover),
        ButtonKind::Primary => (p.accent, p.accent_text, p.accent, p.accent.opacity(0.88)),
        ButtonKind::Danger => (p.danger, p.bg, p.danger, p.danger.opacity(0.85)),
    };
    // Hover colour eases in and out (the fill is an inner element so the focus ring
    // on the outer border stays instant and always visible).
    let hovered = enabled && HOVER.with(|h| h.borrow().contains(&key));
    let dur = motion_duration(Category::Hover);
    let tr = if enabled { transition(&key, u32::from(hovered), dur) } else { None };
    let (from, to) = if hovered { (bg, hover) } else { (hover, bg) };
    let fill = div()
        .size_full()
        .px(px(12.))
        .flex()
        .items_center()
        .justify_center()
        .font_weight(FontWeight::MEDIUM)
        .rounded(px(p.r_btn))
        .bg(if hovered { hover } else { bg })
        .text_color(fg)
        .child(SharedString::from(label.to_owned()));
    let fill = match tr {
        Some((generation, _)) => fill
            .with_animation(anim_id(&key, generation), anim(Category::Hover, dur), move |d, t| d.bg(mix(from, to, t)))
            .into_any_element(),
        None => fill.into_any_element(),
    };
    let hover_key = key.clone();
    let base = div()
        .id(id)
        .h(px(if p.ren.is_some() { 28. } else { 32. }))
        .flex()
        .flex_none()
        .rounded(px(p.r_btn))
        .border_1()
        .border_color(border)
        .when(enabled, move |d| {
            d.on_hover(move |on, window, _| {
                HOVER.with(|h| {
                    let mut h = h.borrow_mut();
                    if *on { h.insert(hover_key.clone()); } else { h.remove(&hover_key); }
                });
                window.refresh();
            })
        })
        .child(fill);
    interactive(base, enabled, p, act)
}

/// The site's buttons (unlistd.xyz `.btn`), the Nero look: 34 high, radius 10, semibold.
/// Primary is ink with the page's colour as text and turns the soft accent under the pointer;
/// Normal is quiet, a strong hairline that takes the accent under the pointer; Danger is quiet in
/// the danger colour. A press sinks it by 1 px.
fn site_button(id: ElementId, label: &str, kind: ButtonKind, enabled: bool, p: &Pal, act: Act) -> Stateful<Div> {
    let key = format!("button:{id}");
    let line = p.text.opacity(0.15);
    let soft = mix(p.accent, gpui::white(), 0.45);
    // (fill at rest, fill hovered, edge at rest, edge hovered, text)
    let (bg, bg_h, edge, edge_h, fg) = match kind {
        ButtonKind::Normal => (transparent_black(), p.text.opacity(0.04), line, p.accent, p.text),
        ButtonKind::Primary => (p.text, soft, p.text, soft, p.bg),
        ButtonKind::Danger => (transparent_black(), p.danger.opacity(0.10), p.danger.opacity(0.45), p.danger, p.danger),
    };
    let hovered = enabled && HOVER.with(|h| h.borrow().contains(&key));
    let dur = motion_duration(Category::Hover);
    let tr = if enabled { transition(&key, u32::from(hovered), dur) } else { None };
    let (from, to) = if hovered { (0.0, 1.0) } else { (1.0, 0.0) };
    let at = move |t: f32| (mix(bg, bg_h, t), mix(edge, edge_h, t));
    let (fill_now, edge_now) = at(if hovered { 1.0 } else { 0.0 });
    let face = div()
        .size_full()
        .px(px(16.))
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(13.))
        .font_weight(FontWeight::SEMIBOLD)
        .rounded(px(SITE_BUTTON_R))
        .border_1()
        .border_color(edge_now)
        .bg(fill_now)
        .text_color(fg)
        .child(SharedString::from(label.to_owned()));
    let face = match tr {
        Some((generation, _)) => face
            .with_animation(anim_id(&key, generation), anim(Category::Hover, dur), move |d, t| {
                let (f, e) = at(from + (to - from) * t);
                d.bg(f).border_color(e)
            })
            .into_any_element(),
        None => face.into_any_element(),
    };
    let hover_key = key.clone();
    let base = div()
        .id(id)
        .relative()
        .h(px(SITE_BUTTON_H))
        .flex()
        .flex_none()
        .rounded(px(SITE_BUTTON_R))
        .border_1()
        .border_color(transparent_black())
        .when(enabled, move |d| {
            d.active(|s| s.top(px(1.)))
                .on_hover(move |on, window, _| {
                    HOVER.with(|h| {
                        let mut h = h.borrow_mut();
                        if *on { h.insert(hover_key.clone()); } else { h.remove(&hover_key); }
                    });
                    window.refresh();
                })
        })
        .child(face);
    interactive(base, enabled, p, act)
}

/// The site's small button: height and corner radius.
pub(crate) const SITE_BUTTON_H: f32 = 34.0;
pub(crate) const SITE_BUTTON_R: f32 = 10.0;

/// Checkbox whose check mark is drawn left to right (clip-width reveal).
pub(crate) fn checkbox(id: impl Into<ElementId>, checked: bool, enabled: bool, p: &Pal, act: Act) -> Stateful<Div> {
    const BOX: f32 = 16.0;
    let id: ElementId = id.into();
    let key = format!("checkbox:{id}");
    let dur = motion_duration(Category::Button);
    let tr = transition(&key, u32::from(checked), dur);
    let width = |c: bool| if c { BOX - 4.0 } else { 0.0 };
    let mark = div()
        .w(px(BOX - 4.0))
        .flex_none()
        .child(crate::assets::icon("check-bold", BOX - 4.0, p.accent_text));
    let clip = div().h(px(BOX - 4.0)).overflow_hidden().w(px(width(checked))).child(mark);
    let clip = match tr {
        Some((generation, _)) => {
            let (from, to) = (width(!checked), width(checked));
            clip.with_animation(anim_id(&key, generation), anim(Category::Button, dur), move |d, t| d.w(px(from + (to - from) * t)))
                .into_any_element()
        }
        None => clip.into_any_element(),
    };
    let (off_bg, on_bg) = (p.elevated, p.accent);
    let (off_border, on_border) = (p.text3, p.accent);
    let boxed = div()
        .w(px(BOX))
        .h(px(BOX))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px((p.radius_sm - 1.).max(2.)))
        .border_1()
        .border_color(if checked { on_border } else { off_border })
        .bg(if checked { on_bg } else { off_bg })
        .child(clip);
    let wrap = div().id(id).p(px(1.)).rounded(px(p.radius_sm)).border_1().border_color(transparent_black()).child(boxed);
    interactive(wrap, enabled, p, act)
}

/// "-  13 px  +" stepper.
pub(crate) fn stepper(
    id: &'static str,
    value: &str,
    can_dec: bool,
    can_inc: bool,
    p: &Pal,
    dec: Act,
    inc: Act,
) -> AnyElement {
    let sq = |glyph: &'static str, key: &'static str, enabled: bool, act: Act| {
        let (elevated, border, text, hover) = (p.elevated, p.border, p.text, p.st.hover);
        let b = div()
            .id((ElementId::from(id), key))
            .w(px(24.))
            .h(px(24.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(p.r_btn))
            .border_1()
            .border_color(border)
            .bg(elevated)
            .text_color(text)
            .when(enabled, move |d| d.hover(move |s| s.bg(hover)))
            .child(glyph);
        interactive(b, enabled, p, act)
    };
    // The value cross-fades in when it changes.
    let dur = motion_duration(Category::Button);
    let key = format!("stepper:{id}");
    let hash = value.bytes().fold(5381u32, |h, b| h.wrapping_mul(33) ^ u32::from(b));
    let shown = tnum(div().min_w(px(48.)).flex().justify_center().text_color(p.text).child(SharedString::from(value.to_owned())));
    let shown = match transition(&key, hash, dur) {
        Some((generation, _)) => shown
            .with_animation(anim_id(&key, generation), anim(Category::Button, dur), |d, t| d.opacity(0.3 + 0.7 * t))
            .into_any_element(),
        None => shown.into_any_element(),
    };
    div()
        .flex()
        .items_center()
        .gap(px(4.))
        .child(sq("\u{2212}", "dec", can_dec, dec))
        .child(shown)
        .child(sq("+", "inc", can_inc, inc))
        .into_any_element()
}

/// One-shot animation for `cat` using the published motion config.
pub(crate) fn anim_for(cat: Category, dur: Duration) -> Animation {
    anim(cat, dur)
}


/// Sets the active search query so labels rendered next highlight their matches.
pub(crate) fn set_highlight(query: &str) {
    QUERY.with(|q| {
        let mut q = q.borrow_mut();
        q.clear();
        q.push_str(query.trim());
    });
}

/// `text` with the current search query highlighted (plain text when not searching).
pub(crate) fn highlighted(text: &str, p: &Pal) -> AnyElement {
    let query = QUERY.with(|q| q.borrow().clone());
    let runs = super::model::highlight_runs(text, &query);
    if runs.iter().all(|(_, m)| !m) {
        return SharedString::from(text.to_owned()).into_any_element();
    }
    let mut at = 0;
    let mut marks = Vec::new();
    for (s, m) in &runs {
        if *m {
            marks.push((at..at + s.len(), gpui::HighlightStyle { background_color: Some(p.accent.opacity(0.16)), ..Default::default() }));
        }
        at += s.len();
    }
    gpui::StyledText::new(SharedString::from(text.to_owned())).with_highlights(marks).into_any_element()
}

/// Pointer press callback receiving the window-space x position.
pub(crate) type PointerAct = Rc<dyn Fn(f32, &mut Window, &mut App)>;

pub(crate) const SELECT_W: f32 = 200.0;
pub(crate) const SLIDER_W: f32 = 180.0;

/// Trigger of a select: 200x32, current value left, chevron right.
pub(crate) fn select_trigger(id: impl Into<ElementId>, value: &str, open: bool, p: &Pal, act: Act) -> Stateful<Div> {
    let hover = p.st.hover;
    let el = div()
        .id(id)
        .w(px(SELECT_W))
        .h(px(if p.ren.is_some() { 28. } else { 32. }))
        .px(px(10.))
        .gap(px(8.))
        .flex()
        .items_center()
        .justify_between()
        .rounded(px(p.r_input))
        .border_1()
        .border_color(if open { p.st.border_strong } else { p.border })
        .bg(p.elevated)
        .text_color(p.text)
        .when(!open, move |d| d.hover(move |s| s.bg(hover)))
        .child(div().min_w_0().truncate().child(SharedString::from(value.to_owned())))
        .child(
            div()
                .flex_none()
                .child(crate::assets::icon(if open { "up" } else { "down" }, 12., p.text3)),
        );
    interactive(el, true, p, act)
}

/// The option list below a select, trailing-aligned to it. `hi` is the keyboard-highlighted option.
pub(crate) fn select_menu(options: &[(String, bool, Act)], hi: usize, p: &Pal) -> Div {
    let rows = options.iter().enumerate().map(|(i, (label, selected, act))| {
        let act = act.clone();
        let (hover, sel) = (p.st.hover, p.st.selected);
        div()
            .id(("select-option", i))
            .h(px(32.))
            .px(px(8.))
            .gap(px(8.))
            .flex()
            .items_center()
            .rounded(px(p.r_btn))
            .cursor_pointer()
            .text_color(p.text)
            .when(i == hi, move |d| d.bg(sel))
            .hover(move |s| s.bg(hover))
            // Commit on press: the open menu also closes on outside presses, and that must not
            // swallow the choice.
            .on_mouse_down(gpui::MouseButton::Left, move |_, window, cx| act(window, cx))
            .child(
                div()
                    .w(px(14.))
                    .flex_none()
                    .when(*selected, |d| d.child(crate::assets::icon("check", 14., p.accent))),
            )
            .child(SharedString::from(label.clone()))
    });
    div()
        .absolute()
        .top(px(if p.ren.is_some() { 32. } else { 36. }))
        .right(px(0.))
        .w(px(SELECT_W))
        .p(px(4.))
        .flex()
        .flex_col()
        .gap(px(2.))
        .rounded(px(p.r_menu))
        .border_1()
        .border_color(p.border)
        .bg(p.elevated)
        .shadow_lg()
        .occlude()
        .children(rows)
}

/// Horizontal slider track (180 wide, 32 tall hit area). `left` receives the track's
/// window-space left edge each frame so pointer positions can be converted to values.
pub(crate) fn slider(
    id: &'static str,
    focus: &gpui::FocusHandle,
    left: Rc<Cell<f32>>,
    frac: f32,
    p: &Pal,
    on_down: PointerAct,
) -> AnyElement {
    let frac = frac.clamp(0.0, 1.0);
    let measure = gpui::canvas(move |b, _, _| left.set(f32::from(b.origin.x)), |_, _, _, _| {}).absolute().size_full();
    let ring = p.ring;
    let line = div()
        .absolute()
        .top(px(14.))
        .left(px(0.))
        .w(px(SLIDER_W - 2.))
        .h(px(4.))
        .rounded_full()
        .bg(p.border)
        .child(div().h_full().w(px((SLIDER_W - 2.) * frac)).rounded_full().bg(p.accent));
    let thumb = div()
        .absolute()
        .top(px(8.))
        .left(px((SLIDER_W - 2. - 14.) * frac))
        .w(px(14.))
        .h(px(14.))
        .rounded_full()
        .bg(p.text)
        .border_1()
        .border_color(p.accent);
    div()
        .id(id)
        .track_focus(focus)
        .tab_index(0)
        .relative()
        .w(px(SLIDER_W))
        .h(px(32.))
        .flex_none()
        .rounded(px(p.radius_sm))
        .border_1()
        .border_color(transparent_black())
        .cursor_pointer()
        .when(crate::focus_visible::keyboard(), |d| d.focus(move |s| s.border_color(ring)))
        .on_mouse_down(gpui::MouseButton::Left, move |ev, window, cx| on_down(f32::from(ev.position.x), window, cx))
        .child(measure)
        .child(line)
        .child(thumb)
        .into_any_element()
}
