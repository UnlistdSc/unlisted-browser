//! The Home new tab page's Customize panel (Nero, prototype prototype `#custom`; it
//! replaced the D-035 dialog). It slides in on the right of the page while the page's column
//! moves aside, so the page stays the preview: tabs on the side or on top, the accent (eight
//! presets, a custom hue, or from the wallpaper), the scenes (a photograph with its tone, accent and
//! mode), your photo, the drawn backgrounds folded under "More backgrounds", the tone, the clock style, the density,
//! the corners and the motion, then what the page shows. Every change goes to the settings at
//! once; closing (Escape, the close button, a click outside) keeps them.

use std::rc::Rc;
use std::time::Instant;

use gpui::{
    AnyElement, Context, DispatchPhase, Div, FontWeight, Hsla, InteractiveElement, IntoElement, KeyDownEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement, Pixels, SharedString, Stateful, StatefulInteractiveElement,
    Styled, Window, canvas, div, linear_color_stop, linear_gradient, prelude::*, px, relative,
};
use veil_core::scenes;
use veil_core::settings::{
    AccentMode, AccentPreset, BlackVariant, ClockFormat, ClockStyle, Density, Layout, NTP_GRADIENTS, NeroSettings, NtpBackground,
    NeroMode, Settings, TabMarker, TopSites,
};
use veil_design::nero::motion as nm;
use veil_design::nero::ntp as k;
use veil_design::nero::typography as ty;

use super::super::NtpSection;
use super::super::tokens::Tokens;
use super::ntp::{elapsed, risen, step};
use super::ntp_clock;
use super::primitives::{act, focusable};
use super::sidebar::top_light;
use crate::app;
use crate::browser_window::BrowserWindow;

/// The page's column follows the panel a little slower than the panel itself (prototype).
const SHIFT_IN: u64 = 420;
const SHIFT_OUT: u64 = 320;
/// The panel slides in from this far right.
const SLIDE: f32 = 18.0;
/// Sections fade in one after another (the eighth and later together).
const SECTION_STAGGER: u64 = 26;
const SECTION_FADE: u64 = 200;
const SECTION_RISE: f32 = 6.0;
/// Inner width of the panel's body (its 1 px border, then 20 of padding each side).
pub(super) const BODY_W: f32 = k::PANEL_W - 42.0;
const SWATCH: f32 = 28.0;
pub(super) const WALL_H: f32 = 62.0;
pub(super) const WALL_GAP: f32 = 8.0;
const CLOCK_H: f32 = 50.0;
const SEG_H: f32 = 30.0;
const SLIDER_HIT: f32 = 20.0;
const SLIDER_THUMB: f32 = 18.0;
const HUE_H: f32 = 10.0;
/// Corners of the layout diagrams' bars and page.
const DIA_BAR_R: f32 = 2.0;
const DIA_PAGE_R: f32 = 3.0;
/// The custom accent's hue steps (each step is one settings write while dragging).
const HUE_STEPS: f32 = 72.0;
/// Motion choices: label and speed (`None`: reduced motion).
const MOTION: [(&str, Option<f32>); 4] = [("Reduced", None), ("Slower", Some(0.6)), ("Normal", Some(1.0)), ("Faster", Some(1.3))];

/// Plain colours offered (`#rrggbb`).
pub(super) const SWATCHES: [&str; 12] = [
    "#24304a", "#1f3d36", "#3b2a4a", "#4a2a2a", "#2b2b2b", "#0f172a", "#e8e4dc", "#dfe8f0", "#f3e3e0", "#e3efe2", "#f2ead3", "#ffffff",
];

/// The built-in gradients: start and end colours and the angle (degrees).
pub(super) const GRADIENTS: [(u32, u32, f32); NTP_GRADIENTS as usize] = [
    (0x1e3a8a, 0x7c3aed, 135.0),
    (0x0f766e, 0x1e40af, 160.0),
    (0xbe185d, 0xf59e0b, 120.0),
    (0x111827, 0x374151, 180.0),
    (0x065f46, 0x84cc16, 140.0),
    (0x7f1d1d, 0x1e1b4b, 200.0),
    (0xfbcfe8, 0xbfdbfe, 135.0),
    (0xfde68a, 0xfca5a5, 150.0),
];

/// `#rrggbb` as a colour (the settings validate the format).
pub(super) fn hex(s: &str) -> Hsla {
    let v = u32::from_str_radix(s.trim_start_matches('#'), 16).unwrap_or(0x24304a);
    gpui::rgb(v).into()
}

/// The background of gradient `i`.
pub(super) fn gradient(i: u8) -> gpui::Background {
    let (a, b, angle) = GRADIENTS[usize::from(i).min(GRADIENTS.len() - 1)];
    linear_gradient(angle, linear_color_stop(gpui::rgb(a), 0.0), linear_color_stop(gpui::rgb(b), 1.0))
}

/// A colour is light enough that dark text reads on it.
pub(super) fn is_light(c: Hsla) -> bool {
    c.l > 0.6
}

pub(super) type Edit = Rc<dyn Fn(&mut Settings)>;

pub(super) fn edit(f: impl Fn(&mut Settings) + 'static) -> Edit {
    Rc::new(f)
}

/// The panel's progress (0 closed, 1 open) and the column's, `ms` into a slide that started at
/// `from` (both start there: a reversal carries on from where it was).
fn panel_progress(open: bool, from: f32, ms: f32) -> (f32, f32) {
    if open {
        let go = |dur| from + (1.0 - from) * nm::GLIDE.apply(step(ms, 0, dur));
        (go(nm::PANEL_IN), go(SHIFT_IN))
    } else {
        (from * (1.0 - nm::EXIT.apply(step(ms, 0, nm::PANEL_OUT))), from * (1.0 - nm::GLIDE.apply(step(ms, 0, SHIFT_OUT))))
    }
}

/// When a slide is over (the opening also waits for the last section to settle).
fn slide_end(open: bool) -> f32 {
    if open { (SECTION_STAGGER * 7 + nm::PANEL_IN).max(SHIFT_IN) as f32 } else { nm::PANEL_OUT.max(SHIFT_OUT) as f32 }
}

/// Opacity and offset of section `i`, `ms` into the opening.
fn section_in(ms: f32, i: usize) -> (f32, f32) {
    let delay = SECTION_STAGGER * i.min(7) as u64;
    let rise = nm::GLIDE.apply(step(ms, delay, nm::PANEL_IN));
    (step(ms, delay, SECTION_FADE), SECTION_RISE * (1.0 - rise))
}

/// The hue (0..1) a custom accent shows on the hue slider.
fn hue_of(hex_str: &str) -> f32 {
    hex(hex_str).h
}

/// The custom accent for a hue: vivid, then made readable on black.
fn accent_for_hue(h: f32) -> String {
    let c = gpui::Rgba::from(gpui::hsla(h.rem_euclid(1.0), 1.0, 0.6, 1.0));
    crate::accent::hex(crate::accent::readable([c.r, c.g, c.b]))
}

/// Selecting a background shows it.
pub(super) fn set_background(s: &mut Settings, value: NtpBackground) {
    s.new_tab.background = value;
    s.new_tab.show_background = true;
}

/// "10 Dec 2026" for Unix seconds (UTC date: precise enough for "since").
fn day_of(secs: i64) -> String {
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    // Civil-from-days (Howard Hinnant's algorithm).
    let z = secs.div_euclid(86_400) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{d} {} {y}", MONTHS[(m - 1) as usize])
}

/// The motion choice the settings are on, if any.
fn motion_choice(s: &Settings) -> Option<usize> {
    if s.appearance.reduce_motion {
        return Some(0);
    }
    MOTION.iter().position(|(_, v)| v.is_some_and(|v| (v - s.motion.speed).abs() < 0.01))
}

/// Border width that the fixed `border_N` steps do not have (1.5 px rings).
pub(super) fn border_w<E: Styled>(mut el: E, w: f32) -> E {
    let s = el.style();
    let w: gpui::AbsoluteLength = px(w).into();
    s.border_widths.top = Some(w);
    s.border_widths.right = Some(w);
    s.border_widths.bottom = Some(w);
    s.border_widths.left = Some(w);
    el
}

/// The "from wallpaper" swatch: a ring with a conic sweep of four accents (prototype `.sw .auto`),
/// drawn once at 2x.
fn auto_ring() -> std::sync::Arc<gpui::RenderImage> {
    static IMG: std::sync::OnceLock<std::sync::Arc<gpui::RenderImage>> = std::sync::OnceLock::new();
    IMG.get_or_init(|| {
        let n = (SWATCH * 2.0) as u32;
        let buf = image::RgbaImage::from_raw(n, n, ring_pixels(n)).expect("buffer matches its size");
        std::sync::Arc::new(gpui::RenderImage::new(smallvec::smallvec![image::Frame::new(buf)]))
    })
    .clone()
}

/// BGRA, straight alpha: a ring from 45 % of the radius out, coloured by angle (from 200°, clockwise).
fn ring_pixels(n: u32) -> Vec<u8> {
    const STOPS: [[f32; 3]; 5] = [[255., 194., 75.], [255., 122., 77.], [198., 244., 50.], [67., 229., 168.], [255., 194., 75.]];
    let r = n as f32 / 2.0;
    let mut out = Vec::with_capacity((n * n * 4) as usize);
    for y in 0..n {
        for x in 0..n {
            let (dx, dy) = (x as f32 + 0.5 - r, y as f32 + 0.5 - r);
            let d = (dx * dx + dy * dy).sqrt();
            let a = ((r - d).clamp(0.0, 1.0)) * ((d - r * 0.45).clamp(0.0, 1.0));
            let ang = (dx.atan2(-dy).to_degrees() - 200.0).rem_euclid(360.0) / 90.0;
            let (i, f) = ((ang.floor() as usize).min(3), ang.fract());
            let c = |k: usize| STOPS[i][k] + (STOPS[i + 1][k] - STOPS[i][k]) * f;
            out.extend_from_slice(&[c(2) as u8, c(1) as u8, c(0) as u8, (a * 255.0).round() as u8]);
        }
    }
    out
}

impl BrowserWindow {
    /// Opens the Customize panel, or closes it when it is open (the page's Customize button).
    pub(in crate::browser_window) fn ntp_dialog_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.ntp_dialog.is_some() {
            self.ntp_dialog_close(cx);
            return;
        }
        self.omni_close(cx);
        self.ntp_engine_menu = false;
        let (p, _) = self.ntp_panel_now(cx);
        self.ntp_dialog = Some(NtpSection);
        self.shell.ntp.panel = Some((true, p, Instant::now()));
        window.focus(&self.ntp_dialog_focus);
        cx.notify();
    }

    /// Slides the panel out; the choices stay.
    pub(in crate::browser_window) fn ntp_dialog_close(&mut self, cx: &mut Context<Self>) {
        if self.ntp_dialog.take().is_none() {
            return;
        }
        let (p, _) = self.ntp_panel_now(cx);
        self.shell.ntp.panel = (p > 0.001).then(|| (false, p, Instant::now()));
        self.shell.ntp.dragging.set(None);
        cx.notify();
    }

    /// Where the panel's slide is now (panel, column).
    fn ntp_panel_now(&self, cx: &Context<Self>) -> (f32, f32) {
        match self.shell.ntp.panel {
            Some((open, from, at)) => panel_progress(open, from, elapsed(at, crate::motion::nero_speed(cx))),
            None => (0.0, 0.0),
        }
    }

    /// How far the page's column is moved aside for the panel (DIP); ends a finished slide.
    pub(super) fn ntp_panel_shift(&mut self, speed: f32, moving: &mut bool) -> f32 {
        let Some((open, from, at)) = self.shell.ntp.panel else { return 0.0 };
        let ms = elapsed(at, speed);
        let (_, shift) = panel_progress(open, from, ms);
        if ms < slide_end(open) {
            *moving = true;
        } else if !open {
            self.shell.ntp.panel = None;
            return 0.0;
        }
        k::PANEL_SHIFT * shift
    }

    fn ntp_set(&mut self, f: &Edit, cx: &mut Context<Self>) {
        let f = f.clone();
        app::update_settings(cx, move |s| f(s));
        cx.notify();
    }

    /// `el` as a choice that applies `f` (click, Enter, Space).
    pub(super) fn ntp_choice(&self, el: Stateful<Div>, t: &Tokens, f: Edit, cx: &mut Context<Self>) -> Stateful<Div> {
        focusable(el, t, act(cx, move |this, _, cx| this.ntp_set(&f, cx)))
    }

    /// The panel over the right of the page, while open or sliding.
    pub(super) fn ntp_panel(&mut self, t: &Tokens, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (open, from, at) = self.shell.ntp.panel?;
        let speed = crate::motion::nero_speed(cx);
        let ms = elapsed(at, speed);
        let (p, _) = panel_progress(open, from, ms);
        let mut st = app::settings(cx).clone();
        // The tone and the accent that show, also when they come from the photograph.
        crate::online_photos::show_colors(&mut st);
        let mut moving = false;

        // The background first: one click sets the whole look; below, each part on its own.
        let sections = [
            self.ntp_cz_wallpaper(&st, t, speed, &mut moving, cx),
            self.ntp_cz_black(&st, t, speed, &mut moving, cx),
            self.ntp_cz_accent(&st, t, cx),
            self.ntp_cz_tabs(t, cx),
            self.ntp_cz_marker(&st, t, speed, &mut moving, cx),
            self.ntp_cz_clock(&st, t, cx),
            self.ntp_cz_density(&st, t, speed, &mut moving, cx),
            self.ntp_cz_corners(&st, t, speed, &mut moving, cx),
            self.ntp_cz_motion(&st, t, speed, &mut moving, cx),
            self.ntp_cz_page(&st, t, speed, &mut moving, window, cx),
        ];
        let mut body = div().id("ntp-cz-body").flex_1().min_h_0().overflow_y_scroll().px(px(20.0)).pt(px(4.0)).pb(px(20.0));
        for (i, s) in sections.into_iter().enumerate() {
            let fade = if open && from < 0.5 { section_in(ms, i) } else { (1.0, 0.0) };
            body = body.child(risen(s, fade));
        }

        let close = div()
            .id("ntp-cz-close")
            .relative()
            .size(px(32.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(t.r_ctl))
            .hover(|s| s.bg(t.over.opacity(0.06)))
            .child(crate::assets::icon("close", 16.0, t.muted))
            .children(self.probe("ntp-cz-close"));
        let close = focusable(close, t, act(cx, |this, _, cx| this.ntp_dialog_close(cx)));
        let header = div()
            .h(px(56.0))
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .pl(px(20.0))
            .pr(px(10.0))
            .border_b_1()
            .border_color(t.line)
            .child(div().text_size(px(k::PANEL_TITLE)).font_weight(FontWeight::SEMIBOLD).text_color(t.text).child("Customize"))
            .child(close);

        let reset = div()
            .id("ntp-cz-reset")
            .relative()
            .px(px(6.0))
            .py(px(4.0))
            .ml(px(-8.0))
            .rounded(px(t.r_ctl))
            .text_color(t.muted)
            .hover(|s| s.text_color(t.text))
            .child("Reset to defaults")
            .children(self.probe("ntp-cz-reset"));
        let reset = self.ntp_choice(
            reset,
            t,
            edit(|s| {
                s.nero = NeroSettings::default();
                s.apply_scene(&scenes::DEFAULT);
                s.new_tab.photo_topics.clear();
                s.new_tab.photo_every = Default::default();
                s.new_tab.photo_colors = true;
                s.appearance.reduce_motion = false;
                s.motion.speed = 1.0;
            }),
            cx,
        );
        let footer = div()
            .h(px(50.0))
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .px(px(20.0))
            .border_t_1()
            .border_color(t.line)
            .text_size(px(k::PANEL_FOOT))
            .text_color(t.hint)
            .child(reset);

        let opacity = if open { (p * 2.0).min(1.0) } else { p };
        let mut panel = div()
            .id("ntp-cz")
            .track_focus(&self.ntp_dialog_focus)
            .absolute()
            .top(px(k::PANEL_MARGIN))
            .bottom(px(k::PANEL_MARGIN))
            .right(px(12.0 - SLIDE * (1.0 - p)))
            .w(px(k::PANEL_W))
            .flex()
            .flex_col()
            .font_family(ty::UI_FONT)
            .rounded(px(t.r_panel))
            .bg(t.pop)
            .border_1()
            .border_color(t.over.opacity(0.07))
            .shadow(t.pop_shadow())
            .opacity(opacity)
            .when(!t.nero, |d| d.child(top_light(t.over.opacity(0.09), t.r_panel, 1.0)))
            .child(header)
            .child(body)
            .child(footer)
            .children(self.probe("ntp-cz"));
        if open {
            panel = panel
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                    if this.shell.ntp.dragging.get().is_none() {
                        this.ntp_dialog_close(cx);
                    }
                }))
                .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                    if ev.keystroke.key == "escape" {
                        cx.stop_propagation();
                        this.ntp_dialog_close(cx);
                    }
                }));
        }
        if moving {
            window.request_animation_frame();
        }
        Some(panel.into_any_element())
    }

    // ---- controls ----------------------------------------------------------------------------

    /// A section: its title (and the current value on the right) over its controls.
    fn ntp_section(title: &'static str, value: Option<SharedString>, body: impl IntoElement, t: &Tokens) -> Div {
        div()
            .pt(px(18.0))
            .flex()
            .flex_col()
            .child(
                div()
                    .mb(px(10.0))
                    .flex()
                    .justify_between()
                    .text_size(px(k::PANEL_SECTION))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(t.hint)
                    .items_center()
                    .when(t.nero, |d| d.child(crate::theme::section_label(title, t.muted)))
                    .when(!t.nero, |d| d.child(title))
                    .children(value.map(|v| div().text_color(t.muted).child(v))),
            )
            .child(body)
    }

    /// Where a segmented control's knob is (in options) on its way to `target`.
    fn ntp_knob(&mut self, key: &'static str, target: Option<usize>, speed: f32, moving: &mut bool) -> Option<f32> {
        let target = target?;
        let now = Instant::now();
        let (from, to, at) = *self.shell.ntp.knobs.entry(key).or_insert((target as f32, target, now));
        let pos = |ms: f32| from + (to as f32 - from) * nm::GLIDE.apply(step(ms, 0, nm::SELECT));
        if to != target {
            self.shell.ntp.knobs.insert(key, (pos(elapsed(at, speed)), target, now));
            *moving = true;
            return Some(pos(elapsed(at, speed)));
        }
        let ms = elapsed(at, speed);
        if ms < nm::SELECT as f32 {
            *moving = true;
        }
        Some(pos(ms))
    }

    /// A segmented control (prototype `.seg`): equal options in a well, the knob gliding to the
    /// chosen one. `on`: the chosen option, if any is.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn ntp_seg(
        &mut self,
        key: &'static str,
        options: Vec<(SharedString, Edit)>,
        on: Option<usize>,
        t: &Tokens,
        speed: f32,
        moving: &mut bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let n = options.len().max(1) as f32;
        let knob = self.ntp_knob(key, on, speed, moving).map(|pos| {
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left(relative(pos / n))
                .w(relative(1.0 / n))
                .rounded(px(t.r_ctl))
                .bg(t.lift)
                .shadow(vec![gpui::BoxShadow { color: gpui::black().opacity(if t.dark { 0.5 } else { 0.18 }), offset: gpui::point(px(0.0), px(1.0)), blur_radius: px(3.0), spread_radius: px(0.0) }])
                .when(!t.nero, |d| d.child(top_light(t.over.opacity(0.09), t.r_ctl, 0.0)))
        });
        let mut row = div().relative().flex().children(knob);
        for (i, (label, f)) in options.into_iter().enumerate() {
            let chosen = on == Some(i);
            let id = format!("{key}-{i}");
            let el = div()
                .id(SharedString::from(id.clone()))
                .relative()
                .flex_1()
                .min_w_0()
                .h(px(SEG_H))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(t.r_ctl))
                .text_size(px(k::PANEL_OPTION))
                .text_color(if chosen { t.text } else { t.muted })
                .when(chosen, |d| d.font_weight(FontWeight::MEDIUM))
                .when(!chosen, |d| d.hover(|s| s.text_color(t.text)))
                .child(label)
                .children(self.probe(id));
            row = row.child(self.ntp_choice(el, t, f, cx));
        }
        div().p(px(3.0)).rounded(px(t.r_ctl + 2.0)).bg(t.well).border_1().border_color(t.over.opacity(0.04)).child(row)
    }

    /// A slider (prototype `.range`): `frac` (0..1) along `track`; dragging or arrow keys call
    /// `ntp_slider_set`.
    #[allow(clippy::too_many_arguments)]
    fn ntp_slider(&mut self, key: &'static str, frac: f32, track: Div, thumb: Hsla, out: SharedString, t: &Tokens, cx: &mut Context<Self>) -> Div {
        let tracks = self.shell.ntp.tracks.clone();
        let dragging = self.shell.ntp.dragging.clone();
        let weak = cx.entity().downgrade();
        let knob = div()
            .absolute()
            .top(px((SLIDER_HIT - SLIDER_THUMB) / 2.0))
            .left(relative(frac.clamp(0.0, 1.0)))
            .ml(px(-SLIDER_THUMB / 2.0))
            .size(px(SLIDER_THUMB))
            .rounded_full()
            .bg(thumb)
            .border_2()
            .border_color(gpui::rgb(0xededf0))
            .shadow(vec![gpui::BoxShadow { color: gpui::black().opacity(if t.dark { 0.6 } else { 0.22 }), offset: gpui::point(px(0.0), px(1.0)), blur_radius: px(4.0), spread_radius: px(0.0) }]);
        let listen = canvas(
            move |bounds, _, _| {
                tracks.borrow_mut().insert(key, bounds);
            },
            move |_, _, window, _| {
                // Registered on every paint: a drag must work even when the frame after the press
                // is late. Idle, a listener reads one cell.
                let moves = weak;
                let (held_key, up_key) = (dragging.clone(), dragging);
                window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                    if phase != DispatchPhase::Bubble || held_key.get() != Some(key) {
                        return;
                    }
                    // The window's off-screen hover resets say nothing about the button.
                    if ev.pressed_button.is_none() && f32::from(ev.position.x) < -1000.0 {
                        return;
                    }
                    let held = ev.pressed_button == Some(MouseButton::Left);
                    let x = ev.position.x;
                    let _ = moves.update(cx, |this, cx| {
                        if held {
                            this.ntp_slide(key, x, cx);
                        } else {
                            this.shell.ntp.dragging.set(None);
                        }
                    });
                });
                window.on_mouse_event(move |_: &MouseUpEvent, phase, _, _| {
                    if phase == DispatchPhase::Bubble && up_key.get() == Some(key) {
                        up_key.set(None);
                    }
                });
            },
        )
        .absolute()
        .inset_0();
        let area = div()
            .id(key)
            .relative()
            .flex_1()
            .h(px(SLIDER_HIT))
            .flex()
            .items_center()
            .cursor_pointer()
            .tab_index(0)
            .child(track.w_full())
            .child(knob)
            .child(listen)
            .children(self.probe(key))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.shell.ntp.dragging.set(Some(key));
                    this.ntp_slide(key, ev.position.x, cx);
                }),
            )
            .on_key_down(cx.listener(move |this, ev: &KeyDownEvent, _, cx| {
                let d = match ev.keystroke.key.as_str() {
                    "left" | "down" => -1.0,
                    "right" | "up" => 1.0,
                    _ => return,
                };
                cx.stop_propagation();
                this.ntp_slider_nudge(key, d, cx);
            }));
        div()
            .flex()
            .items_center()
            .gap(px(12.0))
            .child(area)
            .child(div().w(px(56.0)).flex_none().text_right().font_family(if t.nero { ty::UI_FONT } else { ty::MONO_FONT }).text_size(px(k::PANEL_VALUE)).text_color(t.muted).child(out))
    }

    fn ntp_slide(&mut self, key: &'static str, x: Pixels, cx: &mut Context<Self>) {
        let Some(b) = self.shell.ntp.tracks.borrow().get(key).copied() else { return };
        let frac = (f32::from(x - b.origin.x) / f32::from(b.size.width).max(1.0)).clamp(0.0, 1.0);
        self.ntp_slider_set(key, frac, cx);
    }

    fn ntp_slider_set(&mut self, key: &'static str, frac: f32, cx: &mut Context<Self>) {
        match key {
            "ntp-cz-corners" => {
                let r = ((frac * f32::from(NeroSettings::RADIUS_MAX) / 2.0).round() * 2.0) as u8;
                self.ntp_set(&edit(move |s| s.nero.radius = r), cx);
            }
            "ntp-cz-hue" => {
                let hex = accent_for_hue((frac * HUE_STEPS).round() / HUE_STEPS);
                self.ntp_set(
                    &edit(move |s| {
                        s.nero.accent_mode = AccentMode::Custom;
                        s.nero.accent_custom = hex.clone();
                    }),
                    cx,
                );
            }
            _ => {}
        }
    }

    fn ntp_slider_nudge(&mut self, key: &'static str, d: f32, cx: &mut Context<Self>) {
        let st = app::settings(cx);
        let frac = match key {
            "ntp-cz-corners" => (f32::from(st.nero.radius) + 2.0 * d) / f32::from(NeroSettings::RADIUS_MAX),
            "ntp-cz-hue" => (hue_of(&st.nero.accent_custom) * HUE_STEPS + 2.0 * d).rem_euclid(HUE_STEPS) / HUE_STEPS,
            _ => return,
        };
        self.ntp_slider_set(key, frac.clamp(0.0, 1.0), cx);
    }

    /// A switch (Nero: accent track when on).
    pub(super) fn ntp_switch(&mut self, id: &'static str, on: bool, t: &Tokens, f: Edit, cx: &mut Context<Self>) -> AnyElement {
        let knob = div().size(px(14.0)).rounded_full().bg(if on { t.accent_text } else { t.muted });
        let el = div()
            .id(id)
            .relative()
            .w(px(36.0))
            .h(px(20.0))
            .flex_none()
            .flex()
            .items_center()
            .px(px(1.0))
            .rounded_full()
            .bg(if on { t.accent } else { t.well })
            .when(on, |d| d.justify_end())
            .child(knob)
            .children(self.probe(id));
        let el = self.ntp_choice(el, t, f, cx).rounded_full();
        if on { el.into_any_element() } else { el.border_color(t.over.opacity(0.1)).into_any_element() }
    }

    /// A row of the page section: label on the left, control on the right.
    pub(super) fn ntp_row(label: impl Into<SharedString>, control: impl IntoElement, t: &Tokens) -> Div {
        div()
            .min_h(px(34.0))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .text_size(px(k::PANEL_OPTION))
            .text_color(t.text)
            .child(div().flex_1().min_w_0().child(label.into()))
            .child(control)
    }

    /// A quiet text button (footer style).
    pub(super) fn ntp_link(&mut self, id: &'static str, label: impl Into<SharedString>, t: &Tokens, f: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static, cx: &mut Context<Self>) -> AnyElement {
        let el = div()
            .id(id)
            .relative()
            .flex_none()
            .px(px(6.0))
            .py(px(3.0))
            .rounded(px(t.r_ctl))
            .text_size(px(k::PANEL_OPTION))
            .text_color(t.accent)
            .hover(|s| s.bg(t.over.opacity(0.06)))
            .child(label.into())
            .children(self.probe(id));
        focusable(el, t, act(cx, f)).into_any_element()
    }

    /// An image for a wallpaper tile, made in the background (the tile is plain until then).
    pub(super) fn ntp_wall_image(&mut self, spec: &crate::backgrounds::Spec, cx: &mut Context<Self>) -> Option<std::sync::Arc<gpui::RenderImage>> {
        use crate::backgrounds as bg;
        if let Some(img) = bg::cached(spec) {
            return Some(img);
        }
        if bg::begin(spec) {
            let job = spec.clone();
            let task = cx.background_executor().spawn(async move { bg::make(&job) });
            cx.spawn(async move |this, cx| {
                let _ = task.await;
                let _ = this.update(cx, |_, cx| cx.notify());
            })
            .detach();
        }
        None
    }

    /// A wallpaper tile: its picture, its name at the bottom left, the accent ring when chosen.
    #[allow(clippy::too_many_arguments)]
    fn ntp_wall_tile(
        &mut self,
        id: &str,
        image: Option<std::sync::Arc<gpui::RenderImage>>,
        label: impl Into<SharedString>,
        on: bool,
        t: &Tokens,
        f: Edit,
        cx: &mut Context<Self>,
    ) -> Div {
        let r = t.r_ctl + 2.0;
        let w = (BODY_W - 2.0 * WALL_GAP) / 3.0;
        let tile = div()
            .id(SharedString::from(id.to_owned()))
            .relative()
            .size_full()
            .rounded(px(r))
            .bg(if image.is_some() { gpui::transparent_black() } else { t.raised })
            .children(image.map(|img| gpui::img(gpui::ImageSource::Render(img)).absolute().top_0().left_0().size_full().rounded(px(r))))
            .child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .h(px(36.0))
                    .rounded_b(px(r))
                    .bg(linear_gradient(180.0, linear_color_stop(gpui::black().opacity(0.0), 0.0), linear_color_stop(gpui::black().opacity(0.58), 0.7))),
            )
            .child(div().absolute().left(px(6.0)).bottom(px(4.0)).text_size(px(k::PANEL_THUMB)).text_color(gpui::white()).child(label.into()))
            .children(self.probe(id.to_owned()));
        let tile = border_w(self.ntp_choice(tile, t, f, cx), 1.5).border_color(if on { t.accent } else { gpui::transparent_black() });
        div()
            .relative()
            .w(px(w))
            .h(px(WALL_H))
            .when(on, |d| d.child(div().absolute().top(px(-4.0)).left(px(-4.0)).right(px(-4.0)).bottom(px(-4.0)).rounded(px(r + 4.0)).border_4().border_color(t.accent.opacity(0.16))))
            .child(tile)
    }

    // ---- sections ----------------------------------------------------------------------------

    fn ntp_cz_tabs(&mut self, t: &Tokens, cx: &mut Context<Self>) -> Div {
        // Where the tabs are going (a deal under way already shows its end).
        let side = self.shell_layout_target(cx) != Layout::Horizontal;
        let mut row = div().flex().gap(px(10.0));
        for (vertical, label, slug) in [(true, "Side tabs", "ntp-cz-side"), (false, "Top tabs", "ntp-cz-top")] {
            let on = side == vertical;
            let card = div()
                .id(slug)
                .relative()
                .flex_1()
                .min_w_0()
                .p(px(8.0))
                .flex()
                .flex_col()
                .gap(px(9.0))
                .rounded(px(t.r_ctl + 2.0))
                .bg(t.raised)
                .hover(|s| s.bg(Tokens::mix(t.raised, t.lift, 0.7)))
                .text_size(px(k::PANEL_OPTION))
                .text_color(if on { t.text } else { t.muted })
                .child(top_light(t.hi, t.r_ctl + 2.0, 2.0))
                .child(layout_diagram(vertical, t))
                .child(label)
                .children(self.probe(slug));
            // Side keeps a sidebar layout the user already has (single toolbar); the change
            // between side and top tabs plays the deal.
            let card = focusable(
                card,
                t,
                act(cx, move |this, _, cx| {
                    let now = this.shell_layout_target(cx);
                    if vertical && now == Layout::Horizontal {
                        this.shell_set_layout(Layout::Vertical, cx);
                    } else if !vertical {
                        this.shell_set_layout(Layout::Horizontal, cx);
                    }
                }),
            );
            row = row.child(border_w(card, 1.5).border_color(if on { t.accent } else { gpui::transparent_black() }));
        }
        Self::ntp_section("Tabs", None, row, t)
    }

    fn ntp_cz_accent(&mut self, st: &Settings, t: &Tokens, cx: &mut Context<Self>) -> Div {
        let n = &st.nero;
        let ring = |el: Div, on: bool| {
            el.when(on, |d| {
                d.child(border_w(div().absolute().top(px(-4.0)).left(px(-4.0)).size(px(SWATCH + 8.0)).rounded_full(), 1.5).border_color(t.text))
            })
        };
        let mut row = div().flex().items_center().justify_between().px(px(4.0)).h(px(SWATCH + 10.0));
        for a in AccentPreset::ALL {
            let on = n.accent_mode == AccentMode::Preset && n.accent == a;
            let id = format!("ntp-accent-{}", a.label().to_ascii_lowercase());
            let el = div().id(SharedString::from(id.clone())).relative().size(px(SWATCH)).rounded_full().bg(hex(a.hex())).children(self.probe(id));
            let el = self.ntp_choice(
                el,
                t,
                edit(move |s| {
                    crate::online_photos::own_colors(s);
                    s.nero.accent_mode = AccentMode::Preset;
                    s.nero.accent = a;
                }),
                cx,
            )
            .rounded_full();
            row = row.child(ring(div().relative().child(el), on));
        }
        // Custom: the user's colour (a hue below picks it).
        let custom = n.accent_mode == AccentMode::Custom;
        let el = div()
            .id("ntp-accent-custom")
            .relative()
            .size(px(SWATCH))
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .bg(if custom { hex(&n.accent_custom) } else { t.raised })
            .when(!custom, |d| d.child(crate::assets::icon("plus", 14.0, t.muted)))
            .children(self.probe("ntp-accent-custom"));
        let el = self.ntp_choice(el, t, edit(|s| {
            crate::online_photos::own_colors(s);
            s.nero.accent_mode = AccentMode::Custom;
        }), cx).rounded_full();
        let el = if custom { el } else { el.border_color(t.over.opacity(0.12)) };
        row = row.child(ring(div().relative().child(el), custom));
        // From the wallpaper.
        let auto = n.accent_mode == AccentMode::FromWallpaper;
        let el = div()
            .id("ntp-accent-auto")
            .relative()
            .size(px(SWATCH))
            .rounded_full()
            .child(gpui::img(gpui::ImageSource::Render(auto_ring())).absolute().top(px(-2.0)).left(px(-2.0)).size(px(SWATCH)))
            .children(self.probe("ntp-accent-auto"));
        let el = self.ntp_choice(el, t, edit(|s| {
            crate::online_photos::own_colors(s);
            s.nero.accent_mode = AccentMode::FromWallpaper;
        }), cx).rounded_full();
        row = row.child(ring(div().relative().child(el), auto));

        let name: SharedString = match n.accent_mode {
            AccentMode::Preset => n.accent.label().into(),
            AccentMode::Custom => format!("Custom · {}", n.accent_custom).into(),
            AccentMode::FromWallpaper => match st.scene().map(|s| s.accent).or(st.new_tab.background.accent_hint()) {
                Some(a) => format!("From wallpaper · {}", a.label()).into(),
                None if matches!(st.new_tab.background, NtpBackground::Custom | NtpBackground::Online) => "From your photo".into(),
                None => "From wallpaper".into(),
            },
        };
        let mut col = div().flex().flex_col().child(row);
        if custom {
            let hue = hue_of(&n.accent_custom);
            let mut strip = div().h(px(HUE_H)).flex();
            for i in 0..6 {
                let (a, b) = (gpui::hsla(i as f32 / 6.0, 1.0, 0.55, 1.0), gpui::hsla((i + 1) as f32 / 6.0, 1.0, 0.55, 1.0));
                let seg = div().flex_1().h_full().bg(linear_gradient(90.0, linear_color_stop(a, 0.0), linear_color_stop(b, 1.0)));
                strip = strip.child(match i {
                    0 => seg.rounded_l(px(HUE_H / 2.0)),
                    5 => seg.rounded_r(px(HUE_H / 2.0)),
                    _ => seg,
                });
            }
            let slider = self.ntp_slider("ntp-cz-hue", hue, strip, hex(&n.accent_custom), n.accent_custom.clone().into(), t, cx);
            col = col.child(div().mt(px(12.0)).child(slider));
        }
        Self::ntp_section("Accent", Some(name), col, t)
    }

    fn ntp_cz_wallpaper(&mut self, st: &Settings, t: &Tokens, speed: f32, moving: &mut bool, cx: &mut Context<Self>) -> Div {
        use crate::backgrounds::{self as bg, Source, Spec, Style};
        let nt = &st.new_tab;
        let cur = if nt.show_background { nt.background } else { NtpBackground::None };
        let aspect = ((BODY_W - 2.0 * WALL_GAP) / 3.0) / WALL_H;
        // Photographs and Nero's wallpapers have their own colours: one thumbnail whatever the theme.
        let own = |source: Source| {
            if source.photographic() {
                Spec::tile(source, (BODY_W - 2.0 * WALL_GAP) / 3.0 - 3.0, WALL_H - 3.0)
            } else {
                Spec::thumbnail(source, gpui::black(), gpui::black(), true, aspect)
            }
        };
        let mut grid = div().flex().flex_wrap().gap(px(WALL_GAP));
        let chosen = st.scene();
        for scene in &scenes::SCENES {
            let img = self.ntp_wall_image(&own(Source::Photo(scene.id)), cx);
            let id = format!("ntp-scene-{}", scene.id);
            let on = chosen.is_some_and(|c| c.id == scene.id);
            grid = grid.child(self.ntp_wall_tile(&id, img, scene.name, on, t, edit(move |s| s.apply_scene(scene)), cx));
        }
        // Your photo: chosen with the system picker; once there, a click shows it and the small
        // button replaces it.
        let custom = nt.custom_background.trim().to_owned();
        let w = (BODY_W - 2.0 * WALL_GAP) / 3.0;
        if custom.is_empty() {
            let el = div()
                .id("ntp-wall-photo")
                .relative()
                .w(px(w))
                .h(px(WALL_H))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(4.0))
                .rounded(px(t.r_ctl + 2.0))
                .bg(t.raised)
                .hover(|s| s.bg(Tokens::mix(t.raised, t.lift, 0.7)))
                .child(crate::assets::icon("upload", 18.0, t.muted))
                .child(div().text_size(px(k::PANEL_THUMB)).text_color(t.muted).child("Your photo"))
                .children(self.probe("ntp-wall-photo"));
            let el = focusable(el, t, act(cx, |this, _, cx| this.ntp_choose_picture(cx)));
            grid = grid.child(border_w(el, 1.5).border_color(t.over.opacity(0.06)));
        } else {
            let spec = own(Source::Picture(custom.into()));
            let img = self.ntp_wall_image(&spec, cx);
            let failed = img.is_none() && bg::failed(&spec);
            let label = if failed { "Can't be read" } else { "Your photo" };
            let tile = self.ntp_wall_tile("ntp-wall-photo", img, label, cur == NtpBackground::Custom, t, edit(|s| set_background(s, NtpBackground::Custom)), cx);
            let replace = div()
                .id("ntp-wall-replace")
                .relative()
                .size(px(26.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(gpui::black().opacity(0.55))
                .hover(|s| s.bg(gpui::black().opacity(0.8)))
                .child(crate::assets::icon("upload", 14.0, gpui::rgb(0xe8e8ec).into()))
                .children(self.probe("ntp-wall-replace"));
            let replace = focusable(replace, t, act(cx, |this, _, cx| this.ntp_choose_picture(cx))).rounded_full();
            grid = grid.child(tile.child(div().absolute().top(px(4.0)).right(px(4.0)).child(replace)));
        }

        // A different scene's photograph each day, then the plain page.
        let today = bg::photo_of_day(st.nero.mode);
        let img = self.ntp_wall_image(&own(Source::Photo(today.id)), cx);
        let on = cur == NtpBackground::PhotoDaily;
        grid = grid.child(self.ntp_wall_tile("ntp-wall-photo-daily", img, "Daily photo", on, t, edit(|s| set_background(s, NtpBackground::PhotoDaily)), cx));
        let none = div()
            .id("ntp-wall-none")
            .relative()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(t.r_ctl + 2.0))
            .bg(t.surface)
            .text_size(px(k::PANEL_THUMB))
            .text_color(t.muted)
            .child("None")
            .children(self.probe("ntp-wall-none"));
        let none_on = cur == NtpBackground::None;
        let none = border_w(self.ntp_choice(none, t, edit(|s| s.new_tab.show_background = false), cx), 1.5)
            .border_color(if none_on { t.accent } else { t.over.opacity(0.1) });
        grid = grid.child(div().w(px(w)).h(px(WALL_H)).child(none));

        let shown = if on { Some(today) } else { chosen };
        let credit = shown.map(|s| div().mt(px(10.0)).text_size(px(k::PANEL_THUMB)).text_color(t.hint).child(format!("Photo: {}, Unsplash", s.author)));

        // The drawn backgrounds.
        let more = self.shell.ntp.more_backgrounds;
        let toggle = self.ntp_fold("ntp-wall-more", more, "More backgrounds", t, |this| this.shell.ntp.more_backgrounds = !this.shell.ntp.more_backgrounds, cx);
        let included = div().mt(px(16.0)).mb(px(8.0)).text_size(px(k::PANEL_THUMB)).text_color(t.hint).child("Included, with their own colours");
        let mut col = div().flex().flex_col().child(self.ntp_cz_online(st, t, speed, moving, cx)).child(included).child(grid).children(credit).child(div().flex().child(toggle));
        if more {
            let dark = cx.theme_dark();
            let themed = |source| Spec::thumbnail(source, t.surface, t.accent, dark, aspect);
            let mut older = div().mt(px(8.0)).flex().flex_wrap().gap(px(WALL_GAP));
            // Ambient (the site's) is drawn in this page's colour and accent.
            for (style, label) in [(Style::Ambient, "Ambient"), (Style::Nero, "Nero"), (Style::Eclipse, "Eclipse"), (Style::Dune, "Dunes"), (Style::Silk, "Silk")] {
                let value = style.setting();
                let source = Source::Generated(style);
                let spec = if style == Style::Ambient { Spec::thumbnail(source, t.surface, t.accent, true, aspect) } else { own(source) };
                let img = self.ntp_wall_image(&spec, cx);
                let id = format!("ntp-wall-{}", style.label().to_ascii_lowercase());
                older = older.child(self.ntp_wall_tile(&id, img, label, cur == value, t, edit(move |s| set_background(s, value)), cx));
            }
            let today = bg::daily();
            for (source, value, label) in [
                (Source::Generated(today), NtpBackground::Daily, format!("Daily · {}", today.label())),
                (Source::Generated(Style::Aurora), NtpBackground::Aurora, "Aurora".into()),
                (Source::Generated(Style::Waves), NtpBackground::Waves, "Waves".into()),
                (Source::Generated(Style::Rings), NtpBackground::Rings, "Rings".into()),
                (Source::Generated(Style::Contours), NtpBackground::Contours, "Contour".into()),
            ] {
                let img = self.ntp_wall_image(&themed(source), cx);
                let id = format!("ntp-wall-{}", value_slug(value));
                older = older.child(self.ntp_wall_tile(&id, img, label, cur == value, t, edit(move |s| set_background(s, value)), cx));
            }
            col = col.child(older);

            let mut colours = div().mt(px(14.0)).flex().justify_between();
            for (i, sw) in SWATCHES.iter().enumerate() {
                let on = cur == NtpBackground::Color && nt.color == *sw;
                let value = (*sw).to_owned();
                let id = format!("ntp-color-{i}");
                let el = div().id(SharedString::from(id.clone())).relative().size(px(22.0)).rounded_full().bg(hex(sw)).children(self.probe(id));
                let el = self
                    .ntp_choice(
                        el,
                        t,
                        edit(move |s| {
                            set_background(s, NtpBackground::Color);
                            s.new_tab.color = value.clone();
                        }),
                        cx,
                    )
                    .rounded_full();
                colours = colours.child(border_w(el, 1.5).border_color(if on { t.accent } else { t.over.opacity(0.12) }));
            }
            let mut grads = div().mt(px(10.0)).flex().flex_wrap().gap(px(8.0));
            for i in 0..NTP_GRADIENTS {
                let on = cur == NtpBackground::Gradient && nt.gradient == i;
                let id = format!("ntp-gradient-{i}");
                let el = div().id(SharedString::from(id.clone())).relative().w(px(34.0)).h(px(24.0)).rounded(px(t.r_ctl)).bg(gradient(i)).children(self.probe(id));
                let el = self.ntp_choice(
                    el,
                    t,
                    edit(move |s| {
                        set_background(s, NtpBackground::Gradient);
                        s.new_tab.gradient = i;
                    }),
                    cx,
                );
                grads = grads.child(border_w(el, 1.5).border_color(if on { t.accent } else { t.over.opacity(0.12) }));
            }
            col = col.child(colours).child(grads);
        }
        let name: SharedString = match shown {
            Some(s) => s.name.into(),
            None if cur == NtpBackground::Custom => "Your photo".into(),
            None if cur == NtpBackground::Online => "New photos".into(),
            None => drawn_label(cur).into(),
        };
        Self::ntp_section("Background", Some(name), col, t)
    }

    /// The quiet line that unfolds more choices below it.
    pub(super) fn ntp_fold(&mut self, id: &'static str, open: bool, label: impl Into<SharedString>, t: &Tokens, flip: impl Fn(&mut Self) + 'static, cx: &mut Context<Self>) -> Stateful<Div> {
        let toggle = div()
            .id(id)
            .relative()
            .mt(px(6.0))
            .h(px(28.0))
            .flex()
            .items_center()
            .gap(px(6.0))
            .px(px(4.0))
            .ml(px(-6.0))
            .rounded(px(t.r_ctl))
            .text_size(px(k::PANEL_OPTION))
            .text_color(t.muted)
            .hover(|s| s.text_color(t.text))
            .child(crate::assets::icon(if open { "up" } else { "down" }, 14.0, t.muted))
            .child(label.into())
            .children(self.probe(id));
        focusable(
            toggle,
            t,
            act(cx, move |this, _, cx| {
                flip(this);
                cx.notify();
            }),
        )
    }

    fn ntp_choose_picture(&mut self, cx: &mut Context<Self>) {
        let weak = cx.entity().downgrade();
        crate::backgrounds::choose_picture(cx, move |cx| {
            let _ = weak.update(cx, |_, cx| cx.notify());
        });
    }

    fn ntp_cz_black(&mut self, st: &Settings, t: &Tokens, speed: f32, moving: &mut bool, cx: &mut Context<Self>) -> Div {
        // Dark or Light, then the tones: one row of dots, the chosen one named above.
        let options = NeroMode::ALL.iter().map(|&m| (SharedString::from(m.label()), edit(move |s| s.nero.mode = m))).collect();
        let on = NeroMode::ALL.iter().position(|&m| m == st.nero.mode);
        let mode = self.ntp_seg("ntp-cz-mode", options, on, t, speed, moving, cx);
        let light = st.nero.mode == NeroMode::Light;
        let offered = BlackVariant::offered(st.nero.mode);
        let mut name = None;
        let mut row = div().mt(px(12.0)).flex().items_center().px(px(4.0)).h(px(SWATCH + 10.0));
        row = if offered.len() > 8 { row.justify_between() } else { row.gap(px(9.0)) };
        for &b in offered {
            let on = b.chosen(st.nero.black, st.nero.mode);
            let pal = if light { b.light_palette() } else { b.palette() };
            let id = format!("ntp-black-{}", b.label().to_ascii_lowercase());
            if on {
                name = Some(SharedString::from(b.label()));
            }
            let (tint, deep) = tone_dot(hex(pal.lift), hex(pal.void), light);
            let el = div()
                .id(SharedString::from(id.clone()))
                .relative()
                .size(px(SWATCH))
                .rounded_full()
                .bg(linear_gradient(135.0, linear_color_stop(tint, 0.5), linear_color_stop(deep, 0.5)))
                .tooltip(crate::tooltip::tooltip(b.label()))
                .children(self.probe(id));
            let el = border_w(self.ntp_choice(el, t, edit(move |s| {
                crate::online_photos::own_colors(s);
                s.nero.black = b;
            }), cx).rounded_full(), 1.0).border_color(t.over.opacity(0.16));
            let ring = on.then(|| border_w(div().absolute().top(px(-4.0)).left(px(-4.0)).size(px(SWATCH + 8.0)).rounded_full(), 1.5).border_color(t.text));
            row = row.child(div().relative().child(el).children(ring));
        }
        Self::ntp_section("Tone", name, div().flex().flex_col().child(mode).child(row), t)
    }

    fn ntp_cz_clock(&mut self, st: &Settings, t: &Tokens, cx: &mut Context<Self>) -> Div {
        // No clock and the five clocks: two rows of three.
        let mut rows = div().flex().flex_col().gap(px(6.0));
        let mut row = div().flex().gap(px(6.0));
        for (i, c) in ClockStyle::ALL.into_iter().enumerate() {
            if i > 0 && i % 3 == 0 {
                rows = rows.child(std::mem::replace(&mut row, div().flex().gap(px(6.0))));
            }
            let shown = st.new_tab.home_clock && st.nero.clock != ClockStyle::None;
            let on = if c == ClockStyle::None { !shown } else { shown && st.nero.clock == c };
            let id = format!("ntp-clock-{}", c.label().to_ascii_lowercase());
            let el = div()
                .id(SharedString::from(id.clone()))
                .relative()
                .flex_1()
                .min_w_0()
                .h(px(CLOCK_H))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(2.0))
                .rounded(px(t.r_ctl))
                .bg(t.raised)
                .hover(|s| s.bg(Tokens::mix(t.raised, t.lift, 0.7)))
                .child(top_light(t.hi, t.r_ctl, 2.0))
                .child(ntp_clock::sample(c, t.text))
                .child(div().text_size(px(k::PANEL_CLOCK_NAME)).line_height(px(k::PANEL_CLOCK_NAME + 2.0)).text_color(t.hint).child(c.label()))
                .children(self.probe(id));
            let el = self.ntp_choice(
                el,
                t,
                edit(move |s| {
                    s.nero.clock = c;
                    s.new_tab.home_clock = true;
                }),
                cx,
            );
            row = row.child(border_w(el, 1.5).border_color(if on { t.accent } else { gpui::transparent_black() }));
        }
        rows = rows.child(row);
        Self::ntp_section("Clock", None, rows, t)
    }

    /// How the active tab is marked (Quiet).
    fn ntp_cz_marker(&mut self, st: &Settings, t: &Tokens, speed: f32, moving: &mut bool, cx: &mut Context<Self>) -> Div {
        let options = TabMarker::ALL.iter().map(|&m| (SharedString::from(m.label()), edit(move |s| s.nero.marker = m))).collect();
        let on = TabMarker::ALL.iter().position(|&m| m == st.nero.marker);
        let seg = self.ntp_seg("ntp-cz-marker", options, on, t, speed, moving, cx);
        Self::ntp_section("Active tab", None, seg, t)
    }

    fn ntp_cz_density(&mut self, st: &Settings, t: &Tokens, speed: f32, moving: &mut bool, cx: &mut Context<Self>) -> Div {
        let options = Density::ALL.iter().map(|&d| (SharedString::from(d.label()), edit(move |s| s.nero.density = d))).collect();
        let on = Density::ALL.iter().position(|&d| d == st.nero.density);
        let seg = self.ntp_seg("ntp-cz-density", options, on, t, speed, moving, cx);
        Self::ntp_section("Density", None, seg, t)
    }

    fn ntp_cz_corners(&mut self, st: &Settings, t: &Tokens, speed: f32, moving: &mut bool, cx: &mut Context<Self>) -> Div {
        let r = st.nero.radius.min(NeroSettings::RADIUS_MAX);
        // Quiet's three presets over the fine slider.
        let options = NeroSettings::RADIUS_PRESETS.iter().map(|&(v, label)| (SharedString::from(label), edit(move |s| s.nero.radius = v))).collect();
        let on = NeroSettings::RADIUS_PRESETS.iter().position(|&(v, _)| v == r);
        let presets = self.ntp_seg("ntp-cz-corner-presets", options, on, t, speed, moving, cx);
        let frac = f32::from(r) / f32::from(NeroSettings::RADIUS_MAX);
        let track = div()
            .h(px(4.0))
            .flex()
            .child(div().h_full().w(relative(frac)).rounded_l(px(1.0)).bg(t.accent))
            .child(div().h_full().flex_1().rounded_r(px(1.0)).bg(t.over.opacity(0.12)));
        let slider = self.ntp_slider("ntp-cz-corners", frac, track, if t.dark { gpui::rgb(0xededf0).into() } else { gpui::white() }, format!("{r} px").into(), t, cx);
        Self::ntp_section("Corners", None, div().flex().flex_col().gap(px(10.0)).child(presets).child(slider), t)
    }

    fn ntp_cz_motion(&mut self, st: &Settings, t: &Tokens, speed: f32, moving: &mut bool, cx: &mut Context<Self>) -> Div {
        let options = MOTION
            .iter()
            .map(|&(label, v)| {
                let f = edit(move |s| match v {
                    None => s.appearance.reduce_motion = true,
                    Some(v) => {
                        s.appearance.reduce_motion = false;
                        s.motion.speed = v;
                    }
                });
                (SharedString::from(label), f)
            })
            .collect();
        let on = motion_choice(st);
        let value = on.is_none().then(|| SharedString::from(format!("{:.1}×", st.motion.speed)));
        let seg = self.ntp_seg("ntp-cz-motion", options, on, t, speed, moving, cx);
        Self::ntp_section("Motion", value, seg, t)
    }

    /// What the page shows: clock, search field, favourites, the blocked count, and their options.
    fn ntp_cz_page(&mut self, st: &Settings, t: &Tokens, speed: f32, moving: &mut bool, window: &Window, cx: &mut Context<Self>) -> Div {
        let _ = window;
        let nt = &st.new_tab;
        let mut col = div().flex().flex_col();

        // Quiet: the Clock section above turns the clock on and off (None); its format stays here.
        if !t.nero {
            let sw = self.ntp_switch("ntp-page-clock", nt.home_clock, t, edit(|s| s.new_tab.home_clock = !s.new_tab.home_clock), cx);
            col = col.child(Self::ntp_row("Clock", sw, t));
        }
        if nt.home_clock && (!t.nero || st.nero.clock != ClockStyle::None) {
            let options = [("Automatic", ClockFormat::Auto), ("12-hour", ClockFormat::H12), ("24-hour", ClockFormat::H24)]
                .into_iter()
                .map(|(l, v)| (SharedString::from(l), edit(move |s| s.new_tab.clock_format = v)))
                .collect();
            let on = [ClockFormat::Auto, ClockFormat::H12, ClockFormat::H24].iter().position(|&v| v == nt.clock_format);
            col = col.child(div().pb(px(8.0)).child(self.ntp_seg("ntp-page-format", options, on, t, speed, moving, cx)));
        }

        let sw = self.ntp_switch("ntp-page-search", nt.show_search, t, edit(|s| s.new_tab.show_search = !s.new_tab.show_search), cx);
        col = col.child(Self::ntp_row("Search field", sw, t));
        if nt.show_search {
            let default_id = st.search_engine().id;
            let mut chips = div().pb(px(8.0)).flex().flex_wrap().gap(px(6.0));
            for engine in st.engines() {
                let id = engine.id.clone();
                let is_default = id == default_id;
                let on = is_default || nt.search_engines.contains(&id);
                let logo: AnyElement = match crate::engine_logos::body(&id) {
                    Some(_) => crate::engine_logos::logo(&id, 14.0, if on { t.text } else { t.muted }).into_any_element(),
                    None => crate::assets::icon("search", 14.0, t.muted).into_any_element(),
                };
                let probe = format!("ntp-engine-{id}");
                let chip = div()
                    .id(SharedString::from(probe.clone()))
                    .relative()
                    .h(px(28.0))
                    .px(px(9.0))
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .rounded(px(t.r_ctl))
                    .bg(t.raised)
                    .text_size(px(k::PANEL_THUMB))
                    .text_color(if on { t.text } else { t.muted })
                    .child(logo)
                    .child(engine.name.clone())
                    .children(self.probe(probe));
                let chip = if is_default {
                    chip.border_2().border_color(gpui::transparent_black())
                } else {
                    let key = id.clone();
                    self.ntp_choice(
                        chip.hover(|s| s.bg(Tokens::mix(t.raised, t.lift, 0.7))),
                        t,
                        edit(move |s| {
                            let list = &mut s.new_tab.search_engines;
                            if let Some(i) = list.iter().position(|e| *e == key) {
                                list.remove(i);
                            } else {
                                list.push(key.clone());
                            }
                        }),
                        cx,
                    )
                };
                chips = chips.child(border_w(chip, 1.5).border_color(if on { t.accent.opacity(if is_default { 0.5 } else { 1.0 }) } else { gpui::transparent_black() }));
            }
            col = col.child(div().pb(px(2.0)).text_size(px(k::PANEL_THUMB)).text_color(t.hint).child("Engines in the field (the default is set in Settings › Search)"));
            col = col.child(chips);
        }

        let sw = self.ntp_switch("ntp-page-favs", nt.show_top_sites, t, edit(|s| s.new_tab.show_top_sites = !s.new_tab.show_top_sites), cx);
        col = col.child(Self::ntp_row("Favourites", sw, t));
        if nt.show_top_sites {
            let options = vec![
                (SharedString::from("Favourites only"), edit(|s| s.new_tab.top_sites = TopSites::Favorites)),
                (SharedString::from("With most visited"), edit(|s| s.new_tab.top_sites = TopSites::Frequent)),
            ];
            let on = Some(usize::from(nt.top_sites == TopSites::Frequent));
            col = col.child(div().pb(px(6.0)).child(self.ntp_seg("ntp-page-tiles", options, on, t, speed, moving, cx)));
            let options = vec![
                (SharedString::from("1 row"), edit(|s| s.new_tab.top_site_rows = 1)),
                (SharedString::from("2 rows"), edit(|s| s.new_tab.top_site_rows = 2)),
            ];
            let on = Some(usize::from(nt.top_site_rows >= 2));
            col = col.child(div().pb(px(8.0)).child(self.ntp_seg("ntp-page-rows", options, on, t, speed, moving, cx)));
            let hidden = nt.hidden_sites.len();
            if hidden > 0 {
                let restore = self.ntp_link("ntp-page-restore", "Restore", t, |this, _, cx| this.ntp_set(&edit(|s| s.new_tab.hidden_sites.clear()), cx), cx);
                let label = if hidden == 1 { "1 site removed from the tiles".to_owned() } else { format!("{hidden} sites removed from the tiles") };
                col = col.child(Self::ntp_row(label, restore, t).text_color(t.muted));
            }
        }

        // Quiet's page has no blocked count (the Shield shows what was blocked).
        let (total, since) = crate::blocked_stats::totals(cx);
        if !t.nero {
            let sw = self.ntp_switch("ntp-page-stats", nt.show_stats, t, edit(|s| s.new_tab.show_stats = !s.new_tab.show_stats), cx);
            col = col.child(Self::ntp_row("Blocked count", sw, t));
        }
        if total > 0 && !t.nero {
            let reset = self.ntp_link(
                "ntp-page-stats-reset",
                "Reset",
                t,
                |_, _, cx| {
                    crate::blocked_stats::reset(cx);
                    cx.notify();
                },
                cx,
            );
            let label = if since > 0 { format!("Counted since {}, on this computer only", day_of(since)) } else { "Counted on this computer only".to_owned() };
            col = col.child(Self::ntp_row(label, reset, t).text_color(t.muted));
        }
        let more = self.ntp_link(
            "ntp-page-settings",
            "More in Settings",
            t,
            |this, window, cx| {
                this.ntp_dialog_close(cx);
                this.open_internal(veil_core::routes::Route::Settings(veil_core::routes::SettingsSection::NewTab), false, window, cx);
            },
            cx,
        );
        col = col.child(div().pt(px(6.0)).ml(px(-6.0)).flex().child(more));
        Self::ntp_section("New tab page", None, col, t)
    }
}

/// The two halves of a tone's dot: its tint, lifted so that deep tones tell apart at this size,
/// and its window colour.
fn tone_dot(lift: Hsla, void: Hsla, light: bool) -> (Hsla, Hsla) {
    let tint = match (light, lift.s > 0.08) {
        (false, true) => Hsla { l: 0.46, s: (lift.s * 1.1).min(0.5), ..lift },
        (true, true) => Hsla { l: lift.l * 0.82, ..lift },
        _ => lift,
    };
    (tint, void)
}

/// The name of a background that is not a photograph.
fn drawn_label(value: NtpBackground) -> &'static str {
    match value {
        NtpBackground::Color => "Colour",
        NtpBackground::Gradient => "Gradient",
        NtpBackground::None => "None",
        _ => match crate::backgrounds::source(value, "") {
            Some(crate::backgrounds::Source::Generated(style)) if value != NtpBackground::Daily => style.label(),
            _ => "Daily",
        },
    }
}

/// The slug of an older background in probe ids.
fn value_slug(value: NtpBackground) -> &'static str {
    match value {
        NtpBackground::Daily => "daily",
        NtpBackground::Aurora => "aurora",
        NtpBackground::Waves => "waves",
        NtpBackground::Rings => "rings",
        NtpBackground::Contours => "contour",
        _ => "other",
    }
}

/// The layout diagram of a Tabs card (prototype `.dia`): the sidebar or the strip, the page.
fn layout_diagram(vertical: bool, t: &Tokens) -> Div {
    let bar = |l: f32, top: f32, w: f32, h: f32, c: Hsla| div().absolute().left(px(l)).top(px(top)).w(px(w)).h(px(h)).rounded(px(DIA_BAR_R)).bg(c);
    // Light draws the window in its own colours: the wash for the frame, white for the page.
    let o = t.over;
    let (dim, strong, faint) = (o.opacity(0.16), o.opacity(0.28), o.opacity(0.1));
    let page_fill = if t.dark { gpui::white().opacity(0.07) } else { gpui::white() };
    let page = move |l: f32, top: f32| div().absolute().left(px(l)).top(px(top)).right(px(5.0)).bottom(px(5.0)).rounded(px(DIA_PAGE_R)).bg(page_fill);
    let d = div().relative().h(px(64.0)).rounded(px(6.0)).bg(if t.dark { gpui::black() } else { t.lift }).border_1().border_color(o.opacity(0.05)).overflow_hidden();
    if vertical {
        d.child(bar(6.0, 8.0, 30.0, 5.0, dim))
            .child(bar(3.0, 17.0, 2.0, 6.0, t.accent))
            .child(bar(6.0, 17.0, 30.0, 6.0, strong))
            .child(bar(6.0, 27.0, 26.0, 5.0, dim))
            .child(bar(6.0, 36.0, 28.0, 5.0, dim))
            .child(page(42.0, 12.0))
            .child(bar(62.0, 4.0, 60.0, 4.0, faint))
    } else {
        d.child(bar(6.0, 5.0, 26.0, 6.0, strong))
            .child(bar(15.0, 12.0, 8.0, 2.0, t.accent))
            .child(bar(36.0, 5.0, 26.0, 6.0, dim))
            .child(bar(66.0, 5.0, 26.0, 6.0, dim))
            .child(bar(40.0, 17.0, 70.0, 5.0, faint))
            .child(page(5.0, 26.0))
    }
}

trait ThemeDark {
    fn theme_dark(&self) -> bool;
}

impl ThemeDark for gpui::App {
    fn theme_dark(&self) -> bool {
        use crate::theme::ThemeExt;
        self.theme().appearance == veil_design::Appearance::Dark
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_and_dates() {
        assert!(SWATCHES.iter().all(|s| veil_core::settings::valid_hex_color(s)));
        assert!(is_light(hex("#ffffff")) && !is_light(hex("#24304a")));
        assert_eq!(day_of(0), "1 Jan 1970");
        assert_eq!(day_of(1_796_860_800), "10 Dec 2026");
    }

    #[test]
    fn panel_slide_reverses_from_where_it_is() {
        let (p, s) = panel_progress(true, 0.0, 0.0);
        assert!(p < 1e-4 && s < 1e-4);
        let (p, s) = panel_progress(true, 0.0, nm::PANEL_IN as f32);
        assert!((p - 1.0).abs() < 1e-3 && s < 1.0 && s > 0.5, "the column follows a little later");
        let (p, s) = panel_progress(true, 0.0, f32::INFINITY);
        assert!(p > 0.9999 && s > 0.9999);
        // Closing halfway starts from there and reaches 0.
        assert!((panel_progress(false, 0.5, 0.0).0 - 0.5).abs() < 1e-6);
        let (p, s) = panel_progress(false, 0.5, f32::INFINITY);
        assert!(p < 1e-4 && s < 1e-4);
        // Sections: the first is visible first, the eighth and later together.
        assert!(section_in(60.0, 0).0 > section_in(60.0, 1).0);
        assert_eq!(section_in(100.0, 7), section_in(100.0, 9));
        assert!(slide_end(true) >= SHIFT_IN as f32 && slide_end(false) >= nm::PANEL_OUT as f32);
    }

    #[test]
    fn custom_accents_are_readable_and_keep_their_hue() {
        for i in 0..12 {
            let h = i as f32 / 12.0;
            let hx = accent_for_hue(h);
            assert!(veil_core::settings::valid_hex_color(&hx));
            let c = hex(&hx).to_rgb();
            assert!(crate::accent::contrast_on_void([c.r, c.g, c.b]) >= crate::accent::MIN_CONTRAST - 0.05, "{hx}");
            let d = (hue_of(&hx) - h).abs();
            assert!(d.min(1.0 - d) < 0.03, "hue {h} came back as {}", hue_of(&hx));
        }
    }

    #[test]
    fn motion_choices() {
        let mut s = Settings::default();
        s.motion.speed = 1.0;
        assert_eq!(motion_choice(&s), Some(2));
        s.appearance.reduce_motion = true;
        assert_eq!(motion_choice(&s), Some(0));
        s.appearance.reduce_motion = false;
        s.motion.speed = 0.8;
        assert_eq!(motion_choice(&s), None);
    }

    #[test]
    fn tones_tell_apart_in_their_dots() {
        for light in [false, true] {
            let mode = if light { NeroMode::Light } else { NeroMode::Dark };
            let dots: Vec<_> = BlackVariant::offered(mode)
                .iter()
                .map(|b| {
                    let p = if light { b.light_palette() } else { b.palette() };
                    tone_dot(hex(p.lift), hex(p.void), light)
                })
                .collect();
            for (i, a) in dots.iter().enumerate() {
                assert!(dots[i + 1..].iter().all(|b| a != b), "two tones look the same");
            }
        }
    }

    #[test]
    fn auto_ring_is_a_ring() {
        let n = 56;
        let px = ring_pixels(n);
        let alpha = |x: u32, y: u32| px[((y * n + x) * 4 + 3) as usize];
        assert_eq!(alpha(28, 28), 0, "hollow centre");
        assert_eq!(alpha(0, 0), 0, "round outside");
        assert!(alpha(28, 4) > 200 && alpha(4, 28) > 200, "solid ring");
    }
}
