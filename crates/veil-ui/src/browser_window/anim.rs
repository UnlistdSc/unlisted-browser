//! Keyed animated scalars for chrome (hover, press, crossfades, tab widths).
//!
//! Callers declare a target every frame; the value eases toward it using `veil-motion`.
//! A frame is requested only while some value is still in flight (see `animating`).

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::time::Instant;

use veil_motion::{Animated, Category, MotionConfig};

struct State {
    cfg: Option<MotionConfig>,
    values: HashMap<String, Animated<f32>>,
    animating: bool,
    hovered: HashSet<String>,
    pressed: HashSet<String>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State {
        cfg: None,
        values: HashMap::new(),
        animating: false,
        hovered: HashSet::new(),
        pressed: HashSet::new(),
    });
}

/// Start of a render pass: install the config and reset the in-flight flag.
pub(super) fn begin_frame(cfg: MotionConfig) {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.cfg = Some(cfg);
        s.animating = false;
    });
}

pub(super) fn animating() -> bool {
    STATE.with(|s| s.borrow().animating)
}

/// Animated value for `key` easing toward `target`. A key seen for the first time starts at
/// `initial` (pass `target` for no entrance animation).
pub(super) fn value(key: &str, target: f32, initial: f32, cat: Category) -> f32 {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        let now = Instant::now();
        let cfg = s.cfg;
        let mut a = s.values.remove(key).unwrap_or_else(|| {
            let mut a = Animated::new(initial, now);
            if initial != target {
                let drive = cfg.map_or(veil_motion::Drive::Instant, |c| c.drive(cat));
                a.set_target(target, now, drive);
            }
            a
        });
        if a.target() != target {
            // Falling toward a lower value is the exit / release leg (shorter, exit easing).
            let down = target < a.target();
            let drive = cfg.map_or(veil_motion::Drive::Instant, |c| if down { c.exit_drive(cat) } else { c.drive(cat) });
            a.set_target(target, now, drive);
        }
        let (v, done) = a.sample(now);
        if !done {
            s.animating = true;
        }
        s.values.insert(key.to_owned(), a);
        v
    })
}

/// Like [`value`] for displaced rows during tab drag and drop: the reorder spring
/// (`Spring::tab`, stiffness 380 / damping 32) when springs are on, otherwise the tab timing;
/// jumps under reduced motion. A key seen for the first time starts at `initial`.
pub(super) fn reorder(key: &str, target: f32, initial: f32) -> f32 {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        let now = Instant::now();
        let cfg = s.cfg;
        let mut a = s.values.remove(key).unwrap_or_else(|| Animated::new(initial, now));
        if a.target() != target {
            let drive = cfg.map_or(veil_motion::Drive::Instant, |c| {
                if c.reduced || !c.enabled(Category::Tab) || !c.enabled_any() {
                    veil_motion::Drive::Instant
                } else if c.features.springs {
                    veil_motion::Drive::Spring(veil_motion::Spring::tab())
                } else {
                    c.drive(Category::Tab)
                }
            });
            a.set_target(target, now, drive);
        }
        let (v, done) = a.sample(now);
        if !done {
            s.animating = true;
        }
        s.values.insert(key.to_owned(), a);
        v
    })
}

pub(super) fn forget(key: &str) {
    STATE.with(|s| {
        s.borrow_mut().values.remove(key);
    });
}

pub(super) fn set_hover(key: &str, on: bool) {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        if on {
            s.hovered.insert(key.to_owned());
        } else {
            s.hovered.remove(key);
        }
    });
}

pub(super) fn set_press(key: &str, on: bool) {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        if on {
            s.pressed.insert(key.to_owned());
        } else {
            s.pressed.remove(key);
        }
    });
}

pub(super) fn is_hovered(key: &str) -> bool {
    STATE.with(|s| s.borrow().hovered.contains(key))
}

pub(super) fn is_pressed(key: &str) -> bool {
    STATE.with(|s| s.borrow().pressed.contains(key))
}

/// True while `key` is still travelling toward its target.
pub(super) fn in_flight(key: &str) -> bool {
    STATE.with(|s| s.borrow().values.get(key).is_some_and(|a| a.is_animating()))
}
