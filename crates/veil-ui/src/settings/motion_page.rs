//! Motion Studio: the "Motion" settings category. Every control writes
//! `Settings.motion` through `app::update_settings`. The preview animates only after
//! the user interacts with it (no idle loop).

use std::io::Read;
use std::time::Duration;

use gpui::{
    Animation, AnimationExt, AnyElement, Context, InteractiveElement, IntoElement, ParentElement, PathBuilder,
    PathPromptOptions, SharedString, Styled, canvas, div, point, prelude::*, px,
};
use veil_core::settings::{MotionFeatures, MotionPreset, MotionSettings, Settings};
use veil_motion::{Category, Spring};

use super::controls::{
    ButtonKind, Pal, anim_for, button, error_text, heading, interactive, note, row, segmented, stepper, toggle, transition,
};
use super::model::Item;
use super::theme_editor::export_dir;
use super::view::{SettingsView, set};
use crate::app;

const PLOT_W: f32 = 240.0;
const PLOT_H: f32 = 80.0;
const PLOT_PAD: f32 = 8.0;
const PLOT_SECS: f64 = 0.6;
const V_MIN: f64 = -0.05;
const V_MAX: f64 = 1.25;

/// View-local preview state (never persisted).
pub(super) struct MotionState {
    message: Option<(String, bool)>,
    on: bool,
    tabs: Vec<u32>,
    next_id: u32,
    selected: usize,
    added: Option<(u32, u32)>,
    replay: u32,
}

impl MotionState {
    pub fn new() -> Self {
        Self { message: None, on: false, tabs: vec![1, 2, 3], next_id: 4, selected: 0, added: None, replay: 0 }
    }
}

/// Motion features that currently change something in VEIL. Everything else is shown
/// disabled as "Not available yet"; update this list when a feature gains an effect.
pub(super) fn feature_available(name: &str) -> bool {
    matches!(name, "Buttons and controls" | "Sidebar" | "Tab indicator" | "Springs" | "Menus" | "Tabs" | "Icons")
}

type Getter = fn(&MotionFeatures) -> bool;
type Setter = fn(&mut MotionFeatures, bool);

#[allow(clippy::type_complexity)]
fn feature_table() -> [(&'static str, &'static str, Getter, Setter); 20] {
    [
        ("Buttons and controls", "Hover, press and state changes", |f| f.buttons, |f, v| f.buttons = v),
        ("Sidebar", "Vertical sidebar collapse", |f| f.sidebar, |f, v| f.sidebar = v),
        ("Tab indicator", "Accent bar that slides to the active sidebar tab", |f| f.thread, |f, v| f.thread = v),
        ("Springs", "Spring motion instead of fixed curves", |f| f.springs, |f, v| f.springs = v),
        ("Icons", "Icon transitions", |f| f.icons, |f, v| f.icons = v),
        ("Inputs", "Text field focus", |f| f.inputs, |f, v| f.inputs = v),
        ("Menus", "Settings page transitions", |f| f.menus, |f, v| f.menus = v),
        ("Tooltips", "Tooltip appearance", |f| f.tooltips, |f, v| f.tooltips = v),
        ("Tabs", "Tab open, close and reorder", |f| f.tabs, |f, v| f.tabs = v),
        ("Layout", "Layout switching", |f| f.layout, |f, v| f.layout = v),
        ("Theme", "Theme cross-fade", |f| f.theme, |f, v| f.theme = v),
        ("Downloads", "Download indicator", |f| f.downloads, |f, v| f.downloads = v),
        ("Flow", "Flowing transitions", |f| f.flow, |f, v| f.flow = v),
        ("Fold", "Fold transitions", |f| f.fold, |f, v| f.fold = v),
        ("Morph", "Morphing shapes", |f| f.morph, |f, v| f.morph = v),
        ("Awake", "Wake-up effects", |f| f.awake, |f, v| f.awake = v),
        ("Lens", "Lens refraction", |f| f.lens, |f, v| f.lens = v),
        ("Presence", "Presence cues", |f| f.presence, |f, v| f.presence = v),
        ("Ambient", "Ambient background", |f| f.ambient, |f, v| f.ambient = v),
        ("Orbit", "Orbit effects", |f| f.orbit, |f, v| f.orbit = v),
    ]
}

/// Rounds a stepped value to its step grid and clamps it.
pub(super) fn step_value(v: f32, delta: f32, lo: f32, hi: f32) -> f32 {
    (((v + delta) * 1000.0).round() / 1000.0).clamp(lo, hi)
}

/// Spring displacement from the target (1 - progress) mapped to plot Y.
fn plot_y(progress: f64) -> f32 {
    let t = ((progress - V_MIN) / (V_MAX - V_MIN)).clamp(0.0, 1.0);
    PLOT_PAD + (PLOT_H - 2.0 * PLOT_PAD) * (1.0 - t as f32)
}

fn plot_x(secs: f64) -> f32 {
    PLOT_PAD + (PLOT_W - 2.0 * PLOT_PAD) * (secs / PLOT_SECS).clamp(0.0, 1.0) as f32
}

fn spring_progress(spring: Spring, secs: f64) -> f64 {
    1.0 - spring.at(1.0, 0.0, secs).0
}

fn preset_text(p: MotionPreset) -> &'static str {
    match p {
        MotionPreset::Off => "No interface animation.",
        MotionPreset::Minimal => "The default: short fades, nothing moves or bounces.",        MotionPreset::Balanced => "Springs and subtle movement.",
        MotionPreset::Expressive => "Softer springs and slightly longer transitions.",
        MotionPreset::Custom => "You choose every value below.",
    }
}

impl SettingsView {
    fn motion_say(&mut self, text: String, error: bool, cx: &mut Context<Self>) {
        self.motion.message = Some((text, error));
        cx.notify();
    }

    pub(super) fn render_motion_item(&mut self, item: Item, st: &Settings, p: &Pal, cx: &mut Context<Self>) -> AnyElement {
        match item {
            Item::MotionPreset => self.motion_preset(st, p),
            Item::MotionAdvanced => {
                let flip = Self::act(cx, |this, _, cx| {
                    this.motion_advanced = !this.motion_advanced;
                    cx.notify();
                });
                row(
                    p,
                    "Show advanced motion settings",
                    Some("Speed, springs, single effects, a live preview, and import or export."),
                    toggle("motion-advanced", self.motion_advanced, true, p, flip),
                )
                .into_any_element()
            }
            Item::MotionTuning => self.motion_tuning(st, p),
            Item::MotionFeatures => self.motion_features(st, p),
            Item::MotionPreview => self.motion_preview(st, p, cx),
            _ => self.motion_io(p, cx),
        }
    }

    fn motion_preset(&self, st: &Settings, p: &Pal) -> AnyElement {
        let m = &st.motion;
        let presets = [
            (MotionPreset::Off, "Off"),
            (MotionPreset::Minimal, "Subtle"),
            (MotionPreset::Balanced, "Balanced"),
            (MotionPreset::Expressive, "Expressive"),
            (MotionPreset::Custom, "Custom"),
        ];
        let labels: Vec<&str> = presets.iter().map(|(_, l)| *l).collect();
        let acts = presets.iter().map(|(v, _)| { let v = *v; set(move |s| s.motion.preset = v) }).collect();
        let index = presets.iter().position(|(v, _)| *v == m.preset).unwrap_or(0);
        let reduced_now = crate::platform::os_reduced_motion() && m.follow_system_reduced_motion;
        div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(heading("Preset", p))
            .child(div().flex().child(segmented("motion-preset", &labels, index, true, 84.0, p, acts)))
            .child(note(preset_text(m.preset), p))
            .child(row(
                p,
                "Follow system reduced motion",
                Some("When Windows animation effects are off, Unlisted uses opacity-only transitions."),
                toggle(
                    "motion-follow-system",
                    m.follow_system_reduced_motion,
                    true,
                    p,
                    set(|s| s.motion.follow_system_reduced_motion = !s.motion.follow_system_reduced_motion),
                ),
            ))
            .when(reduced_now, |d| d.child(note("Reduced motion is active right now.", p)))
            .into_any_element()
    }

    fn motion_tuning(&self, st: &Settings, p: &Pal) -> AnyElement {
        let m = &st.motion;
        let custom = m.preset == MotionPreset::Custom;
        let mut col = div().flex().flex_col().gap(px(2.)).child(heading("Speed and feel", p));        #[allow(clippy::type_complexity)]
        let nums: [(&'static str, &str, Option<&str>, f32, f32, f32, f32, bool, fn(&mut MotionSettings) -> &mut f32); 6] = [
            ("m-speed", "Global speed", None, 0.0, 1.5, 0.1, m.speed, true, |m| &mut m.speed),
            ("m-hover", "Hover and button speed", None, 0.5, 2.0, 0.1, m.hover_speed, true, |m| &mut m.hover_speed),
            ("m-layout", "Sidebar and layout speed", None, 0.5, 2.0, 0.1, m.layout_speed, true, |m| &mut m.layout_speed),
            ("m-tab", "Tab and thread speed", None, 0.5, 2.0, 0.1, m.tab_speed, true, |m| &mut m.tab_speed),
            ("m-intens", "Intensity", Some("Distance of movements. Custom preset only."), 0.0, 1.0, 0.1, m.intensity, custom, |m| &mut m.intensity),
            ("m-stiff", "Spring stiffness", Some("Higher is snappier. Custom preset only."), 50.0, 600.0, 10.0, m.spring_stiffness, custom, |m| &mut m.spring_stiffness),
        ];
        for (id, label, desc, lo, hi, step, v, enabled, field) in nums {
            let pct = !matches!(id, "m-stiff");
            let text = if pct { format!("{:.0} %", v * 100.0) } else { format!("{v:.0}") };
            let dec = set(move |s| *field(&mut s.motion) = step_value(*field(&mut s.motion), -step, lo, hi));
            let inc = set(move |s| *field(&mut s.motion) = step_value(*field(&mut s.motion), step, lo, hi));
            col = col.child(row(p, label, desc, stepper(id, &text, enabled && v > lo + 1e-4, enabled && v < hi - 1e-4, p, dec, inc)));
        }
        let (d, lo, hi) = (m.spring_damping, 0.5, 1.2);
        col = col.child(row(
            p,
            "Spring damping",
            Some("1 is critical (no overshoot); lower bounces more. Custom preset only."),
            stepper(
                "m-damp",
                &format!("{d:.2}"),
                custom && d > lo + 1e-4,
                custom && d < hi - 1e-4,
                p,
                set(move |s| s.motion.spring_damping = step_value(s.motion.spring_damping, -0.05, lo, hi)),
                set(move |s| s.motion.spring_damping = step_value(s.motion.spring_damping, 0.05, lo, hi)),
            ),
        ));
        col.into_any_element()
    }

    fn motion_features(&self, st: &Settings, p: &Pal) -> AnyElement {
        let m = &st.motion;
        let custom = m.preset == MotionPreset::Custom;
        let shown = veil_motion::MotionConfig::resolve(m, false).features;
        let mut col = div().flex().flex_col().gap(px(2.)).child(heading("Features", p)).child(note(
            if custom { "Turn individual effects on or off." } else { "Choose the Custom preset to change features; the list shows what this preset uses." },
            p,
        ));
        for (i, (name, desc, get, setf)) in feature_table().into_iter().enumerate() {
            let available = feature_available(name);
            let value = if custom { get(&m.features) } else { get(&shown) };
            let secondary = if available { desc.to_owned() } else { format!("{desc}. Not available yet.") };
            
            col = col.child(row(
                p,
                name,
                Some(&secondary),
                toggle(("mf", i), value && available, available && custom, p, set(move |s| { let v = !get(&s.motion.features); setf(&mut s.motion.features, v) })),
            ));
        }
        col.into_any_element()
    }

    fn motion_preview(&mut self, st: &Settings, p: &Pal, cx: &mut Context<Self>) -> AnyElement {
        let cfg = crate::motion::config(cx);
        let spring = cfg.spring;
        let ms = &mut self.motion;
        let _ = st;
        // Tab strip with the Thread.
        let tab_w = 72.0;
        let thread_dur = if cfg.features.thread { cfg.duration(Category::Tab) } else { Duration::ZERO };
        let tr = transition("pv-thread", ms.selected as u32, thread_dur);
        let sel = ms.selected;
        let tabs = ms.tabs.clone();
        let added = ms.added;
        let mut strip = div().relative().flex().h(px(28.)).rounded(px(p.r_btn)).border_1().border_color(p.border).bg(p.elevated);
        for (i, id) in tabs.iter().enumerate() {
            let this = cx.entity().downgrade();
            let act: super::controls::Act = std::rc::Rc::new(move |_, app| {
                this.update(app, |s, cx| { s.motion.selected = i; cx.notify(); }).ok();
            });
            let mut t = interactive(
                div().id(("pv-tab", *id as usize)).w(px(tab_w)).h_full().flex().items_center().justify_center()
                    .text_color(if i == sel { p.text } else { p.text2 })
                    .child(SharedString::from(format!("Tab {id}"))),
                true,
                p,
                act,
            )
            .into_any_element();
            if let Some((aid, generation)) = added {
                let d = cfg.duration(Category::Tab);
                if aid == *id && !d.is_zero() {
                    t = div().child(t).with_animation(("pv-new", generation as usize), Animation::new(d), |e, k| e.opacity(k)).into_any_element();
                }
            }
            strip = strip.child(t);
        }
        let thread = div().absolute().bottom(px(0.)).h(px(2.)).w(px(tab_w)).bg(p.accent);
        let thread = match tr {
            Some((generation, from)) => {
                let (from, to) = (from as f32, sel as f32);
                thread
                    .left(px(from * tab_w))
                    .with_animation(("pv-thread-anim", generation as usize), anim_for(Category::Tab, thread_dur), move |d, t| d.left(px((from + (to - from) * t) * tab_w)))
                    .into_any_element()
            }
            None => thread.left(px(sel as f32 * tab_w)).into_any_element(),
        };
        strip = strip.child(thread);

        let on = ms.on;
        let replay = ms.replay;
        let add = {
            let this = cx.entity().downgrade();
            std::rc::Rc::new(move |_: &mut gpui::Window, app: &mut gpui::App| {
                this.update(app, |s, cx| {
                    let m = &mut s.motion;
                    if m.tabs.len() < 6 {
                        let id = m.next_id;
                        m.next_id += 1;
                        m.tabs.push(id);
                        m.selected = m.tabs.len() - 1;
                        m.added = Some((id, id));
                    }
                    cx.notify();
                }).ok();
            }) as super::controls::Act
        };
        let close = {
            let this = cx.entity().downgrade();
            std::rc::Rc::new(move |_: &mut gpui::Window, app: &mut gpui::App| {
                this.update(app, |s, cx| {
                    let m = &mut s.motion;
                    if m.tabs.len() > 1 {
                        m.tabs.remove(m.selected);
                        m.selected = m.selected.min(m.tabs.len() - 1);
                        m.added = None;
                    }
                    cx.notify();
                }).ok();
            }) as super::controls::Act
        };
        let flip = {
            let this = cx.entity().downgrade();
            std::rc::Rc::new(move |_: &mut gpui::Window, app: &mut gpui::App| {
                this.update(app, |s, cx| { s.motion.on = !s.motion.on; cx.notify(); }).ok();
            }) as super::controls::Act
        };
        let replay_act = {
            let this = cx.entity().downgrade();
            std::rc::Rc::new(move |_: &mut gpui::Window, app: &mut gpui::App| {
                this.update(app, |s, cx| {
                    let m = &mut s.motion;
                    m.on = !m.on;
                    m.selected = (m.selected + 1) % m.tabs.len();
                    m.replay += 1;
                    cx.notify();
                }).ok();
            }) as super::controls::Act
        };

        // Spring response plot, with a marker that moves only after "Replay".
        let (line, dim) = (p.accent, p.border);
        let plot = canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                let o = bounds.origin;
                let at = |x: f32, y: f32| point(o.x + px(x), o.y + px(y));
                let mut target = PathBuilder::stroke(px(1.0));
                target.move_to(at(PLOT_PAD, plot_y(1.0)));
                target.line_to(at(PLOT_W - PLOT_PAD, plot_y(1.0)));
                if let Ok(path) = target.build() {
                    window.paint_path(path, dim);
                }
                let mut curve = PathBuilder::stroke(px(1.5));
                for n in 0..=60 {
                    let secs = PLOT_SECS * f64::from(n) / 60.0;
                    let pt = at(plot_x(secs), plot_y(spring_progress(spring, secs)));
                    if n == 0 { curve.move_to(pt) } else { curve.line_to(pt) }
                }
                if let Ok(path) = curve.build() {
                    window.paint_path(path, line);
                }
            },
        )
        .size_full();
        let mut plot_box = div().relative().w(px(PLOT_W)).h(px(PLOT_H)).rounded(px(p.r_btn)).border_1().border_color(p.border).child(plot);
        if replay > 0 && cfg.enabled_any() {
            let dot = div().absolute().w(px(6.)).h(px(6.)).rounded_full().bg(p.text);
            plot_box = plot_box.child(dot.with_animation(
                ("pv-dot", replay as usize),
                Animation::new(Duration::from_secs_f64(PLOT_SECS)),
                move |d, t| {
                    let secs = PLOT_SECS * f64::from(t);
                    d.left(px(plot_x(secs) - 3.0)).top(px(plot_y(spring_progress(spring, secs)) - 3.0))
                },
            ));
        }

        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(heading("Preview", p))
            .child(note("Interact with the samples to see the current motion settings. Nothing here animates by itself.", p))
            .child(row(p, "Toggle", None, toggle("pv-toggle", on, true, p, flip)))
            .child(
                div().flex().flex_col().gap(px(6.)).child(strip).child(
                    div()
                        .flex()
                        .gap(px(8.))
                        .child(button("pv-add", "Add tab", ButtonKind::Normal, ms.tabs.len() < 6, p, add))
                        .child(button("pv-close", "Close tab", ButtonKind::Normal, ms.tabs.len() > 1, p, close)),
                ),
            )
            .child(div().flex().flex_col().gap(px(6.)).child(note(
                format!("Spring response (stiffness {:.0}, damping {:.2}). Overshoot is the part of the curve above the thin target line.", spring.stiffness, spring.damping),
                p,
            )).child(plot_box))
            .child(div().flex().child(button("pv-replay", "Replay", ButtonKind::Normal, true, p, replay_act)))
            .into_any_element()
    }

    fn motion_io(&mut self, p: &Pal, cx: &mut Context<Self>) -> AnyElement {
        let export = Self::act(cx, |this, _w, cx| this.export_motion(cx));
        let import = Self::act(cx, |this, _w, cx| this.import_motion(cx));
        let mut col = div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(heading("Import and export", p))
            .child(note("Motion settings are exported as a plain TOML file. Imported values are validated and clamped.", p))
            .child(div().flex().gap(px(8.)).child(button("motion-export", "Export…", ButtonKind::Normal, true, p, export)).child(button("motion-import", "Import…", ButtonKind::Normal, true, p, import)));
        if let Some((text, err)) = self.motion.message.clone() {
            col = col.child(if err { error_text(text, p) } else { note(text, p) });
        }
        col.into_any_element()
    }

    fn export_motion(&mut self, cx: &mut Context<Self>) {
        let text = app::settings(cx).motion.to_toml();
        let rx = cx.prompt_for_new_path(&export_dir(), Some("unlisted-motion.toml"));
        cx.spawn(async move |this, cx| {
            let outcome = match rx.await {
                Ok(Ok(Some(mut path))) => {
                    if path.extension().is_none() {
                        path.set_extension("toml");
                    }
                    Some(std::fs::write(&path, text).map(|()| path).map_err(|e| e.to_string()))
                }
                Ok(Err(e)) => Some(Err(e.to_string())),
                _ => None,
            };
            if let Some(outcome) = outcome {
                this.update(cx, |this, cx| match outcome {
                    Ok(path) => {
                        crate::toast::show(cx, "Motion settings exported", crate::toast::ToastKind::Success, None);
                        this.motion_say(format!("Exported to {}.", path.display()), false, cx)
                    }
                    Err(e) => this.motion_say(format!("Export failed: {e}"), true, cx),
                })
                .ok();
            }
        })
        .detach();
    }

    fn import_motion(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some("Import motion".into()) });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else { return };
            let Some(path) = paths.into_iter().next() else { return };
            let cap = veil_core::settings::MAX_MOTION_TOML as u64;
            let parsed = std::fs::File::open(&path).map_err(|e| e.to_string()).and_then(|f| {
                let mut text = String::new();
                f.take(cap + 1).read_to_string(&mut text).map_err(|e| e.to_string())?;
                MotionSettings::from_toml(&text)
            });
            this.update(cx, |this, cx| match parsed {
                Ok(m) => {
                    app::update_settings(cx, |s| s.motion = m);
                    crate::toast::show(cx, "Motion settings imported", crate::toast::ToastKind::Success, None);
                    this.motion_say("Imported motion settings.".into(), false, cx);
                }
                Err(e) => this.motion_say(format!("Could not import: {e}"), true, cx),
            })
            .ok();
        })
        .detach();
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_round_and_clamp() {
        assert_eq!(step_value(1.0, 0.1, 0.0, 1.5), 1.1);
        assert_eq!(step_value(1.45, 0.1, 0.0, 1.5), 1.5);
        assert_eq!(step_value(0.05, -0.1, 0.0, 1.5), 0.0);
        assert_eq!(step_value(0.7, 0.1, 0.0, 1.0), 0.8);
    }

    #[test]
    fn plot_maps_inside_box() {
        for v in [-1.0, 0.0, 1.0, 2.0] {
            let y = plot_y(v);
            assert!((PLOT_PAD..=PLOT_H - PLOT_PAD).contains(&y));
        }
        assert_eq!(plot_x(0.0), PLOT_PAD);
        assert_eq!(plot_x(10.0), PLOT_W - PLOT_PAD);
    }

    #[test]
    fn feature_table_is_complete_and_unique() {
        let t = feature_table();
        let mut names: Vec<_> = t.iter().map(|f| f.0).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), 20);
        let mut f = MotionFeatures::default();
        for (_, _, get, setf) in t {
            setf(&mut f, false);
            assert!(!get(&f));
        }
    }
}
