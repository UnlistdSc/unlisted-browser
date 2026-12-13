//! Per-window animator for the Renaissance shell (docs/renaissance/DESIGN.md).
//!
//! The classic chrome keeps animated values and hover state in a process-wide thread-local
//! keyed by strings: windows share hover state, any window's render resets the "in flight"
//! flag of the others, and keys of closed tabs are never released. This animator is owned by
//! one `BrowserWindow`, keyed by a static role plus a numeric id (no allocation per frame), and
//! drops every value that was not declared during a render pass.
//!
//! Contract: `begin_frame` at the start of `render`, `value` / `hovered` while building the
//! tree, `end_frame` at the end (returns whether another frame is needed). Values retarget
//! from their current visual position, so a reversal mid-flight never jumps.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use veil_design::renaissance::motion as m;
use veil_motion::{Animated, Drive, Easing};

/// Animation slot identity: a static role and an id (tab id, button index, ...).
pub(crate) type Key = (&'static str, u64);

/// How a value travels: entry (rising) and exit (falling) legs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Timing {
    pub enter: Duration,
    pub exit: Duration,
    pub enter_easing: Easing,
    pub exit_easing: Easing,
}

impl Timing {
    const fn new(enter_ms: u64, exit_ms: u64, enter_easing: Easing, exit_easing: Easing) -> Self {
        Self { enter: Duration::from_millis(enter_ms), exit: Duration::from_millis(exit_ms), enter_easing, exit_easing }
    }
    pub const HOVER: Self = Self::new(m::HOVER_MS, m::HOVER_MS, Easing::EaseOut, Easing::EaseIn);

    /// Layout changes (sidebar width): ease-in-out both ways.
    pub const LAYOUT: Self = Self::new(m::SIDEBAR_MS, m::SIDEBAR_MS, Easing::EaseInOut, Easing::EaseInOut);

    /// Ink loading bar (PRD phase 4, touch 2): follows the engine's progress.
    pub const INK: Self = Self::new(300, 300, Easing::EaseOut, Easing::EaseOut);
    /// The ink drying from the accent to the border colour.
    pub const DRY: Self = Self::new(400, 400, Easing::EaseInOut, Easing::EaseInOut);
    /// The dried line leaving.
    pub const FADE: Self = Self::new(300, 300, Easing::EaseOut, Easing::EaseOut);
}

/// A key animates on independent channels (its own value, its hover progress).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Channel {
    Value,
    Hover,
}

struct Slot {
    value: Animated<f32>,
    seen: u64,
    /// Last sampled value, for the test dump.
    #[cfg(feature = "ui-test-hooks")]
    last: f32,
}

#[derive(Default)]
pub(crate) struct Animator {
    slots: HashMap<(Key, Channel), Slot>,
    hovered: HashSet<Key>,
    pass: u64,
    in_flight: bool,
    reduced: bool,
}

impl Animator {
    /// Start of a render pass. `reduced`: reduced motion (user setting or system), values jump.
    pub fn begin_frame(&mut self, reduced: bool) {
        self.pass = self.pass.wrapping_add(1);
        self.in_flight = false;
        self.reduced = reduced;
    }

    /// End of a render pass: forget values not declared in it (closed tabs, hidden controls)
    /// and report whether another frame is needed.
    pub fn end_frame(&mut self) -> bool {
        let pass = self.pass;
        self.slots.retain(|_, s| s.seen == pass);
        self.in_flight
    }

    /// Animated value for `key` easing toward `target`. A key seen for the first time starts
    /// at `initial` (pass `target` for no entrance animation).
    pub fn value(&mut self, key: Key, target: f32, initial: f32, timing: Timing) -> f32 {
        self.channel(key, Channel::Value, target, initial, timing)
    }

    fn channel(&mut self, key: Key, ch: Channel, target: f32, initial: f32, timing: Timing) -> f32 {
        let now = Instant::now();
        let reduced = self.reduced;
        let pass = self.pass;
        let slot = self.slots.entry((key, ch)).or_insert_with(|| Slot {
            value: Animated::new(initial, now),
            seen: pass,
            #[cfg(feature = "ui-test-hooks")]
            last: initial,
        });
        slot.seen = pass;
        if slot.value.target() != target || (reduced && slot.value.is_animating()) {
            let rising = target >= slot.value.target();
            let drive = if reduced {
                Drive::Instant
            } else if rising {
                Drive::Timed(timing.enter, timing.enter_easing)
            } else {
                Drive::Timed(timing.exit, timing.exit_easing)
            };
            slot.value.set_target(target, now, drive);
        }
        let (v, done) = slot.value.sample(now);
        #[cfg(feature = "ui-test-hooks")]
        {
            slot.last = v;
        }
        if !done {
            self.in_flight = true;
        }
        v
    }

    /// Test dump: the slots still animating, as `[role, id, channel, value, target]`.
    #[cfg(feature = "ui-test-hooks")]
    pub fn test_values(&self) -> Vec<serde_json::Value> {
        self.slots
            .iter()
            .filter(|(_, s)| s.value.is_animating())
            .map(|((k, ch), s)| serde_json::json!([k.0, k.1, format!("{ch:?}"), s.last, s.value.target()]))
            .collect()
    }

    /// 0..1 hover progress for `key` (the element reports hover through `set_hovered`).
    pub fn hover(&mut self, key: Key) -> f32 {
        let on = self.hovered.contains(&key);
        self.channel(key, Channel::Hover, if on { 1.0 } else { 0.0 }, 0.0, Timing::HOVER)
    }

    pub fn is_hovered(&self, key: Key) -> bool {
        self.hovered.contains(&key)
    }

    pub fn set_hovered(&mut self, key: Key, on: bool) -> bool {
        if on { self.hovered.insert(key) } else { self.hovered.remove(&key) }
    }


    #[cfg(test)]
    fn len(&self) -> usize {
        self.slots.len()
    }
}

/// A rectangle (`[x, y, w, h]`) that follows a moving target with a spring: the Nero bar.
///
/// The target belongs to an element (`key`). While the key stays the same the rectangle moves
/// with the target at once (scrolling, a width glide, a drag: the bar stays glued to its tab);
/// when the key changes it travels to the new target on the spring. Retargeting mid-flight keeps
/// the position and the velocity, so any number of fast tab changes never jumps or restarts.
#[derive(Debug, Default)]
pub(crate) struct Glide {
    key: Option<u64>,
    target: [f32; 4],
    pos: [f32; 4],
    vel: [f32; 4],
    last: Option<Instant>,
    moving: bool,
}

impl Glide {
    /// Below this distance (px) and speed (px/s) the rectangle rests on its target.
    const REST_POS: f32 = 0.02;
    const REST_VEL: f32 = 0.5;

    /// The rectangle at `now` for the target `rect` of element `key`. `spring`: `None` jumps
    /// (reduced motion).
    pub fn step(&mut self, key: u64, rect: [f32; 4], now: Instant, spring: Option<veil_motion::Spring>) -> [f32; 4] {
        match self.key {
            // First target (or the first after none): appear on it.
            None => self.snap(rect),
            // Same element: carry the offset along with it.
            Some(k) if k == key => {
                for (p, (new, old)) in self.pos.iter_mut().zip(rect.iter().zip(self.target)) {
                    *p += new - old;
                }
            }
            Some(_) => {}
        }
        self.key = Some(key);
        self.target = rect;
        // A journey starts now: the time since the last frame of an earlier one does not count.
        let dt = match (self.moving, self.last) {
            (true, Some(last)) => now.saturating_duration_since(last).as_secs_f64(),
            _ => 0.0,
        };
        self.last = Some(now);
        let Some(spring) = spring else {
            self.snap(rect);
            return self.pos;
        };
        let mut rest = true;
        for i in 0..4 {
            let (x, v) = spring.at(f64::from(self.pos[i] - rect[i]), f64::from(self.vel[i]), dt);
            self.pos[i] = rect[i] + x as f32;
            self.vel[i] = v as f32;
            rest &= (self.pos[i] - rect[i]).abs() < Self::REST_POS && self.vel[i].abs() < Self::REST_VEL;
        }
        if rest {
            self.snap(rect);
        } else {
            self.moving = true;
        }
        self.pos
    }

    /// No target this frame (no active tab on screen): the next one is appeared on, not
    /// travelled to.
    pub fn clear(&mut self) {
        self.key = None;
        self.moving = false;
        self.last = None;
    }

    /// Still travelling (another frame is needed).
    pub fn moving(&self) -> bool {
        self.moving
    }

    /// The element the rectangle belongs to.
    pub fn key(&self) -> Option<u64> {
        self.key
    }

    fn snap(&mut self, rect: [f32; 4]) {
        self.pos = rect;
        self.target = rect;
        self.vel = [0.0; 4];
        self.moving = false;
    }
}

/// Where the bar goes this frame: the active tab's element, as its probe saw it at prepaint.
#[derive(Clone, Copy, Debug)]
pub(crate) struct BarTarget {
    /// The element (tab and the place that shows it): a new key is a journey.
    pub key: u64,
    /// Beside the element (side tabs, the rail) or under it (top tabs, Essentials).
    pub side: bool,
    /// The element's padding box (inside its 2 px focus border), window space.
    pub bounds: gpui::Bounds<gpui::Pixels>,
    /// The clip the element is drawn in (its scrolling list), window space.
    pub mask: gpui::Bounds<gpui::Pixels>,
}

/// The bar of one window: written by the probe at prepaint, read by the bar's paint.
#[derive(Debug, Default)]
pub(crate) struct BarState {
    pub target: Option<BarTarget>,
    pub glide: Glide,
    /// The clip of the last target, and the clip of the journey under way (both ends).
    pub mask: Option<gpui::Bounds<gpui::Pixels>>,
    pub travel_mask: Option<gpui::Bounds<gpui::Pixels>>,
    /// Test hooks: frames painted with no target while the bar had one the frame before.
    #[cfg(feature = "ui-test-hooks")]
    pub lost: u32,
}

/// The bar's spring for Nero's `motion.speed` (`speed` 0: reduced motion, no spring).
pub(crate) fn bar_spring(speed: f32) -> Option<veil_motion::Spring> {
    use veil_design::nero::motion as nm;
    (speed > 0.01).then(|| {
        let ms = (nm::BAR as f32 / speed).round() as u64;
        veil_motion::Spring::new(nm::spring_stiffness(ms), nm::SPRING_ZETA)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(g: &mut Glide, key: u64, rect: [f32; 4], t0: Instant, from_ms: u64, to_ms: u64) -> [f32; 4] {
        let mut p = [0.0; 4];
        for ms in (from_ms..=to_ms).step_by(8) {
            p = g.step(key, rect, t0 + Duration::from_millis(ms), bar_spring(1.0));
        }
        p
    }

    #[test]
    fn the_bar_appears_on_its_first_target_and_travels_to_the_next() {
        let t0 = Instant::now();
        let mut g = Glide::default();
        let a = [5.0, 100.0, 3.0, 16.0];
        assert_eq!(g.step(1, a, t0, bar_spring(1.0)), a);
        assert!(!g.moving());
        let b = [5.0, 300.0, 3.0, 16.0];
        // The first frame of the journey starts where the bar is.
        assert_eq!(g.step(2, b, t0 + Duration::from_secs(5), bar_spring(1.0))[1], 100.0);
        let mid = run(&mut g, 2, b, t0 + Duration::from_secs(5), 8, 120);
        assert!(mid[1] > 100.0 && mid[1] < 300.0 + 8.0, "{mid:?}");
        let end = run(&mut g, 2, b, t0 + Duration::from_secs(5), 128, 1200);
        assert_eq!(end, b);
        assert!(!g.moving());
    }

    #[test]
    fn fast_changes_never_jump_and_keep_the_velocity() {
        let t0 = Instant::now();
        let mut g = Glide::default();
        g.step(1, [0.0, 0.0, 3.0, 16.0], t0, bar_spring(1.0));
        let p1 = run(&mut g, 2, [0.0, 400.0, 3.0, 16.0], t0, 0, 80);
        assert!(p1[1] > 0.0 && p1[1] < 400.0);
        // Retarget mid-flight: the next frame continues from the same place, still moving down.
        let p2 = g.step(3, [0.0, 200.0, 3.0, 16.0], t0 + Duration::from_millis(88), bar_spring(1.0));
        assert!((p2[1] - p1[1]).abs() < 40.0, "{p1:?} -> {p2:?}");
        assert!(p2[1] >= p1[1], "kept its downward velocity");
        let end = run(&mut g, 3, [0.0, 200.0, 3.0, 16.0], t0, 96, 2000);
        assert_eq!(end[1], 200.0);
    }

    #[test]
    fn the_same_target_moving_carries_the_bar_with_it() {
        let t0 = Instant::now();
        let mut g = Glide::default();
        g.step(7, [5.0, 100.0, 3.0, 16.0], t0, bar_spring(1.0));
        // The list scrolls by 37 px: the bar follows in the same frame.
        assert_eq!(g.step(7, [5.0, 63.0, 3.0, 16.0], t0 + Duration::from_millis(16), bar_spring(1.0)), [5.0, 63.0, 3.0, 16.0]);
        assert!(!g.moving());
    }

    #[test]
    fn reduced_motion_and_a_lost_target_jump() {
        let t0 = Instant::now();
        let mut g = Glide::default();
        g.step(1, [0.0; 4], t0, None);
        assert_eq!(g.step(2, [10.0, 20.0, 3.0, 16.0], t0, None), [10.0, 20.0, 3.0, 16.0]);
        g.clear();
        assert_eq!(g.step(3, [50.0, 60.0, 18.0, 3.0], t0, bar_spring(1.0)), [50.0, 60.0, 18.0, 3.0]);
        assert!(bar_spring(0.0).is_none());
    }

    #[test]
    fn values_not_declared_are_dropped() {
        let mut a = Animator::default();
        a.begin_frame(false);
        a.value(("tab", 1), 1.0, 0.0, Timing::HOVER);
        a.value(("tab", 2), 1.0, 0.0, Timing::HOVER);
        a.end_frame();
        assert_eq!(a.len(), 2);
        a.begin_frame(false);
        a.value(("tab", 1), 1.0, 0.0, Timing::HOVER);
        a.end_frame();
        assert_eq!(a.len(), 1);
    }

    #[test]
    fn reduced_motion_jumps() {
        let mut a = Animator::default();
        a.begin_frame(true);
        assert_eq!(a.value(("x", 0), 1.0, 0.0, Timing::LAYOUT), 1.0);
        assert!(!a.end_frame());
    }

    #[test]
    fn in_flight_requests_frames_then_settles() {
        let mut a = Animator::default();
        a.begin_frame(false);
        let v = a.value(("x", 0), 1.0, 0.0, Timing::HOVER);
        assert!(v < 1.0);
        assert!(a.end_frame());
        std::thread::sleep(Duration::from_millis(m::HOVER_MS + 20));
        a.begin_frame(false);
        assert_eq!(a.value(("x", 0), 1.0, 0.0, Timing::HOVER), 1.0);
        assert!(!a.end_frame());
    }

    #[test]
    fn reversal_starts_from_current_value() {
        let mut a = Animator::default();
        a.begin_frame(false);
        a.value(("x", 0), 1.0, 0.0, Timing::LAYOUT);
        a.end_frame();
        std::thread::sleep(Duration::from_millis(m::SIDEBAR_MS / 2));
        a.begin_frame(false);
        let mid = a.value(("x", 0), 1.0, 0.0, Timing::LAYOUT);
        let back = a.value(("x", 0), 0.0, 0.0, Timing::LAYOUT);
        assert!(mid > 0.05 && mid < 0.95, "{mid}");
        assert!((back - mid).abs() < 0.05, "reversal jumped: {mid} -> {back}");
    }

    #[test]
    fn hover_is_per_animator() {
        let mut w1 = Animator::default();
        let w2 = Animator::default();
        w1.set_hovered(("btn", 0), true);
        assert!(w1.is_hovered(("btn", 0)));
        assert!(!w2.is_hovered(("btn", 0)));
        assert!(w1.set_hovered(("btn", 0), false));
        assert!(!w1.is_hovered(("btn", 0)));
    }
}
