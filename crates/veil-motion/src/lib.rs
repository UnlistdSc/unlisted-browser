//! VEIL motion engine (KINETIC). See docs/MOTION_SYSTEM.md.
//!
//! Pure Rust: no GPUI, no CEF. Everything is a function of *elapsed time* (never per-frame
//! integration), so results are frame-rate independent and trivially testable.

use std::time::{Duration, Instant};

use veil_core::settings::{MotionFeatures, MotionPreset, MotionSettings};

// ---- duration tokens (milliseconds) -----------------------------------------------------------

pub mod tokens {
    pub const INSTANT: u32 = 50;
    pub const MICRO: u32 = 90;
    pub const FAST: u32 = 120;
    pub const STANDARD: u32 = 180;
    pub const SMOOTH: u32 = 240;
    pub const LAYOUT: u32 = 300;
    pub const SIGNATURE: u32 = 380;
    pub const CINEMATIC: u32 = 500;
    // Interaction-specific timings from spec A12 (not part of the shared token ladder).
    /// Button press-in.
    pub const PRESS: u32 = 70;
    /// Button press release.
    pub const RELEASE: u32 = 110;
    /// Menu enter.
    pub const MENU: u32 = 140;
    /// Menu / toast exit.
    pub const MENU_EXIT: u32 = 100;
    /// Dialog exit.
    pub const DIALOG_EXIT: u32 = 140;
    /// Tooltip fade.
    pub const TOOLTIP: u32 = 100;
    /// Tab close.
    pub const TAB_CLOSE: u32 = 160;
    /// Thread edge slide between tabs / categories.
    pub const THREAD: u32 = 140;
}

// ---- easing -----------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Easing {
    Linear,
    EaseOut,
    EaseIn,
    EaseInOut,
    Emphasized,
    /// Art-direction enter: `cubic-bezier(.2, 0, 0, 1)`.
    Enter,
    /// Art-direction exit: `cubic-bezier(.3, 0, 1, 1)`.
    Exit,
    /// Spec A12 layout: `cubic-bezier(.22, 1, .36, 1)`.
    Layout,
    /// `cubic-bezier(x1, y1, x2, y2)`.
    Bezier(f32, f32, f32, f32),
}

impl Easing {
    fn points(self) -> Option<(f32, f32, f32, f32)> {
        match self {
            Easing::Linear => None,
            Easing::EaseOut => Some((0.0, 0.0, 0.2, 1.0)),
            Easing::EaseIn => Some((0.4, 0.0, 1.0, 1.0)),
            Easing::EaseInOut => Some((0.4, 0.0, 0.2, 1.0)),
            Easing::Emphasized => Some((0.3, 0.0, 0.0, 1.0)),
            Easing::Enter => Some((0.2, 0.0, 0.0, 1.0)),
            Easing::Exit => Some((0.3, 0.0, 1.0, 1.0)),
            Easing::Layout => Some((0.22, 1.0, 0.36, 1.0)),
            Easing::Bezier(a, b, c, d) => Some((a, b, c, d)),
        }
    }

    /// Eased progress for linear progress `t` (clamped to 0..=1).
    pub fn apply(self, t: f32) -> f32 {
        let t = t.clamp(0.0, 1.0);
        let Some((x1, y1, x2, y2)) = self.points() else { return t };
        let x1 = x1.clamp(0.0, 1.0);
        let x2 = x2.clamp(0.0, 1.0);
        let bez = |a: f32, b: f32, s: f32| {
            let u = 1.0 - s;
            3.0 * u * u * s * a + 3.0 * u * s * s * b + s * s * s
        };
        // Solve x(s) = t by bisection (monotonic because x1,x2 are clamped to 0..=1).
        let (mut lo, mut hi) = (0.0f32, 1.0f32);
        for _ in 0..24 {
            let mid = 0.5 * (lo + hi);
            if bez(x1, x2, mid) < t {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        bez(y1, y2, 0.5 * (lo + hi))
    }
}

// ---- spring -----------------------------------------------------------------------------------

/// Unit-mass spring: stiffness `k`, damping ratio `zeta` (1 = critical).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spring {
    pub stiffness: f32,
    pub damping: f32,
}

impl Spring {
    pub const fn new(stiffness: f32, damping: f32) -> Self {
        Self { stiffness, damping }
    }

    /// Tab reorder / settle spring (art direction: stiffness 380, damping coefficient 32,
    /// i.e. ratio `32 / (2 * sqrt(380))` for a unit mass).
    pub fn tab() -> Self {
        Self::from_coefficient(380.0, 32.0)
    }

    /// Spring from an absolute damping coefficient `c` (unit mass).
    pub fn from_coefficient(stiffness: f32, c: f32) -> Self {
        Self { stiffness, damping: c / (2.0 * stiffness.max(1.0).sqrt()) }
    }

    /// Displacement from the rest position and velocity at time `t` seconds, for initial
    /// displacement `x0` and initial velocity `v0`. Analytic closed form.
    pub fn at(self, x0: f64, v0: f64, t: f64) -> (f64, f64) {
        let w = f64::from(self.stiffness.max(1.0)).sqrt();
        let z = f64::from(self.damping.max(0.05));
        if z < 1.0 - 1e-6 {
            let wd = w * (1.0 - z * z).sqrt();
            let a = x0;
            let b = (v0 + z * w * x0) / wd;
            let e = (-z * w * t).exp();
            let (s, c) = (wd * t).sin_cos();
            let x = e * (a * c + b * s);
            let v = e * ((-z * w) * (a * c + b * s) + (-a * wd * s + b * wd * c));
            (x, v)
        } else if z <= 1.0 + 1e-6 {
            let e = (-w * t).exp();
            let c = v0 + w * x0;
            ((x0 + c * t) * e, (c - w * (x0 + c * t)) * e)
        } else {
            let q = w * (z * z - 1.0).sqrt();
            let (r1, r2) = (-z * w + q, -z * w - q);
            let c2 = (v0 - r1 * x0) / (r2 - r1);
            let c1 = x0 - c2;
            let (e1, e2) = ((r1 * t).exp(), (r2 * t).exp());
            (c1 * e1 + c2 * e2, c1 * r1 * e1 + c2 * r2 * e2)
        }
    }
}

const REST_POS: f64 = 0.0005;
const REST_VEL: f64 = 0.005;
const SPRING_MAX_SECS: f64 = 2.5;

// ---- animated values --------------------------------------------------------------------------

pub trait Lerp: Copy + PartialEq {
    fn lerp(a: Self, b: Self, t: f32) -> Self;
    /// Signed distance for scalars, magnitude otherwise. Used to carry velocity over a retarget.
    fn dist(a: Self, b: Self) -> f32;
}

impl Lerp for f32 {
    fn lerp(a: f32, b: f32, t: f32) -> f32 {
        a + (b - a) * t
    }
    fn dist(a: f32, b: f32) -> f32 {
        b - a
    }
}

impl Lerp for (f32, f32) {
    fn lerp(a: Self, b: Self, t: f32) -> Self {
        (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t)
    }
    fn dist(a: Self, b: Self) -> f32 {
        ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt()
    }
}

/// How a value travels to its target.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Drive {
    /// Jump immediately (motion off / reduced).
    Instant,
    Timed(Duration, Easing),
    Spring(Spring),
}

/// A value that animates toward a target and can be retargeted mid-flight.
#[derive(Clone, Copy, Debug)]
pub struct Animated<T: Lerp> {
    from: T,
    to: T,
    start: Instant,
    drive: Drive,
    /// Progress velocity (1/s) at `start` (springs only).
    v0: f64,
    settled: bool,
}

impl<T: Lerp> Animated<T> {
    pub fn new(value: T, now: Instant) -> Self {
        Self { from: value, to: value, start: now, drive: Drive::Instant, v0: 0.0, settled: true }
    }

    pub fn target(&self) -> T {
        self.to
    }

    pub fn is_animating(&self) -> bool {
        !self.settled
    }

    /// Progress (0 = from, 1 = to) and its velocity at `now`; spring overshoot may exceed 1.
    fn progress(&self, now: Instant) -> (f64, f64, bool) {
        let dt = now.saturating_duration_since(self.start).as_secs_f64();
        match self.drive {
            Drive::Instant => (1.0, 0.0, true),
            Drive::Timed(d, e) => {
                let total = d.as_secs_f64();
                if total <= 0.0 || dt >= total {
                    (1.0, 0.0, true)
                } else {
                    // A retarget carries the previous velocity as a bump `c * T * s(1-s)^2`
                    // (zero at both ends, slope `c` at the start) on top of the eased curve.
                    let corr = if self.v0 == 0.0 {
                        0.0
                    } else {
                        let e0 = f64::from(e.apply(2e-3)) / 2e-3;
                        (self.v0 - e0 / total) * total
                    };
                    let f = |t: f64| {
                        let s = (t / total).clamp(0.0, 1.0);
                        f64::from(e.apply(s as f32)) + corr * s * (1.0 - s) * (1.0 - s)
                    };
                    let eps = 1e-3;
                    let p = f(dt);
                    let p2 = f(dt + eps);
                    (p, (p2 - p) / eps, false)
                }
            }
            Drive::Spring(s) => {
                let (x, v) = s.at(-1.0, self.v0, dt);
                // Hard cap so a pathological spring can never keep requesting frames.
                (1.0 + x, v, (x.abs() < REST_POS && v.abs() < REST_VEL) || dt > SPRING_MAX_SECS)
            }
        }
    }

    /// Retarget (or start) an animation toward `target`. The current value becomes the new
    /// start; for springs the current velocity is preserved.
    pub fn set_target(&mut self, target: T, now: Instant, drive: Drive) {
        if target == self.to && !self.settled {
            return;
        }
        let (cur, vel_progress) = {
            let (p, v, _) = self.progress(now);
            (T::lerp(self.from, self.to, p as f32), v)
        };
        let old_dist = T::dist(self.from, self.to);
        let new_dist = T::dist(cur, target);
        self.v0 = if new_dist.abs() > f32::EPSILON && !self.settled {
            vel_progress * f64::from(old_dist) / f64::from(new_dist)
        } else {
            0.0
        };
        self.from = cur;
        self.to = target;
        self.start = now;
        self.drive = drive;
        self.settled = matches!(drive, Drive::Instant) || cur == target;
        if self.settled {
            self.from = target;
            self.v0 = 0.0;
        }
    }

    /// Jump to `value` with no animation.
    pub fn snap(&mut self, value: T, now: Instant) {
        *self = Self::new(value, now);
    }

    /// Current value and whether the animation has finished (a finished animation is settled
    /// exactly on the target and stops requesting frames).
    pub fn sample(&mut self, now: Instant) -> (T, bool) {
        if self.settled {
            return (self.to, true);
        }
        let (p, _, done) = self.progress(now);
        if done {
            self.settled = true;
            self.from = self.to;
            self.v0 = 0.0;
            return (self.to, true);
        }
        (T::lerp(self.from, self.to, p as f32), false)
    }
}

// ---- resolved configuration -------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Category {
    Hover,
    Button,
    Menu,
    Tab,
    Sidebar,
    Layout,
    Theme,
    Signature,
    /// Dialog + scrim.
    Dialog,
    Toast,
    Tooltip,
    /// Button scale press (release uses `exit_duration`).
    Press,
    /// The Thread edge sliding between selection targets (140 ms).
    Thread,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MotionConfig {
    pub preset: MotionPreset,
    /// OS or user reduced motion: opacity-only, short, no overshoot.
    pub reduced: bool,
    /// Amplitude of translations / scale deltas, 0..=1 (0 when reduced).
    pub intensity: f32,
    pub spring: Spring,
    pub features: MotionFeatures,
    speed: f32,
    hover_speed: f32,
    menu_speed: f32,
    layout_speed: f32,
    tab_speed: f32,
    /// Extra multiplier applied to Layout and Signature durations (Expressive = 1.25).
    long_scale: f32,
    /// Overall scale of every duration (Minimal = 0.7).
    scale: f32,
    off: bool,
}

const REDUCED_CAP: Duration = Duration::from_millis(90);

impl MotionConfig {
    pub fn resolve(s: &MotionSettings, os_reduced: bool) -> Self {
        let reduced = os_reduced && s.follow_system_reduced_motion;
        let mut c = Self {
            preset: s.preset,
            reduced,
            intensity: s.intensity,
            spring: Spring::new(s.spring_stiffness, s.spring_damping),
            features: s.features,
            speed: s.speed,
            hover_speed: s.hover_speed,
            menu_speed: s.menu_speed,
            layout_speed: s.layout_speed,
            tab_speed: s.tab_speed,
            long_scale: 1.0,
            scale: 1.0,
            off: false,
        };
        match s.preset {
            MotionPreset::Off => {
                c.off = true;
                c.intensity = 0.0;
                c.features = MotionFeatures {
                    buttons: false, icons: false, inputs: false, menus: false, tooltips: false, tabs: false,
                    sidebar: false, layout: false, theme: false, downloads: false, springs: false, flow: false,
                    fold: false, lens: false, thread: false, awake: false, morph: false, presence: false,
                    ambient: false, orbit: false,
                };
            }
            // Calm (the default): opacity only, no travel, durations near the redesign
            // targets (hover 90 -> 77 ms, menu 140 -> 119 ms, sidebar 240 -> 204 ms).
            MotionPreset::Minimal => {
                c.intensity = 0.0;
                c.scale = 0.85;
                c.features = MotionFeatures {
                    springs: false, flow: false, fold: false, lens: false, thread: false, awake: false,
                    morph: false, presence: false, ambient: false, orbit: false,
                    ..MotionFeatures::default()
                };
            }
            MotionPreset::Balanced => {
                c.intensity = 1.0;
                c.spring = Spring::new(320.0, 0.9);
                c.features = MotionFeatures::default();
            }
            MotionPreset::Expressive => {
                c.intensity = 1.0;
                c.spring = Spring::new(280.0, 0.72);
                c.long_scale = 1.25;
                c.features = MotionFeatures { lens: true, ..MotionFeatures::default() };
            }
            MotionPreset::Custom => {}
        }
        if reduced {
            c.intensity = 0.0;
            c.features.springs = false;
            c.features.fold = false;
            c.features.thread = false;
            c.features.flow = false;
            c.features.morph = false;
            c.features.lens = false;
            c.features.presence = false;
            c.features.ambient = false;
            c.features.orbit = false;
        }
        c
    }

    /// Master switch: false means every duration is zero.
    pub fn enabled_any(&self) -> bool {
        !self.off && self.speed > 0.0
    }

    /// Is this category's feature switch on?
    pub fn enabled(&self, cat: Category) -> bool {
        let f = &self.features;
        match cat {
            Category::Hover | Category::Button | Category::Press => f.buttons,
            Category::Menu | Category::Dialog | Category::Toast => f.menus,
            Category::Tooltip => f.tooltips,
            Category::Tab => f.tabs,
            Category::Thread => f.thread && !self.reduced,
            Category::Sidebar => f.sidebar,
            Category::Layout => f.layout,
            Category::Theme => f.theme,
            Category::Signature => (f.thread || f.fold || f.morph) && !self.reduced,
        }
    }

    fn base_ms(cat: Category) -> (u32, f32, bool) {
        // (token ms, which speed knob, long-scale applies)
        match cat {
            Category::Hover | Category::Button => (tokens::MICRO, 0.0, false),
            Category::Press => (tokens::PRESS, 0.0, false),
            Category::Thread => (tokens::THREAD, 2.0, false),
            Category::Menu => (tokens::MENU, 1.0, false),
            Category::Dialog | Category::Toast => (tokens::STANDARD, 1.0, false),
            Category::Tooltip => (tokens::TOOLTIP, 0.0, false),
            Category::Tab => (tokens::STANDARD, 2.0, false),
            Category::Sidebar => (tokens::SMOOTH, 3.0, false),
            Category::Layout => (tokens::LAYOUT, 3.0, true),
            Category::Theme => (tokens::SMOOTH, 4.0, false),
            Category::Signature => (tokens::SIGNATURE, 4.0, true),
        }
    }

    /// A custom token `ms` scaled by this category's speed knobs, reduced-motion cap and switches.
    pub fn timed(&self, cat: Category, ms: u32) -> Duration {
        if !self.enabled_any() || !self.enabled(cat) {
            return Duration::ZERO;
        }
        let (_, knob, long) = Self::base_ms(cat);
        let cat_speed = match knob as u32 {
            0 => self.hover_speed,
            1 => self.menu_speed,
            2 => self.tab_speed,
            3 => self.layout_speed,
            _ => 1.0,
        };
        let long = if long { self.long_scale } else { 1.0 };
        let ms = f64::from(ms) * f64::from(long) * f64::from(self.scale) / f64::from((self.speed * cat_speed).max(0.05));
        let d = Duration::from_secs_f64(ms / 1000.0);
        if self.reduced { d.min(REDUCED_CAP) } else { d }
    }

    /// Enter / forward duration.
    pub fn duration(&self, cat: Category) -> Duration {
        self.timed(cat, Self::base_ms(cat).0)
    }

    /// Exit / reverse duration (menu 100, dialog 140, toast 100, tab close 160, press release 110).
    pub fn exit_duration(&self, cat: Category) -> Duration {
        let ms = match cat {
            Category::Menu | Category::Toast => tokens::MENU_EXIT,
            Category::Dialog => tokens::DIALOG_EXIT,
            Category::Tab => tokens::TAB_CLOSE,
            Category::Press => tokens::RELEASE,
            Category::Tooltip => tokens::MENU_EXIT,
            other => Self::base_ms(other).0,
        };
        self.timed(cat, ms)
    }

    pub fn easing(&self, cat: Category) -> Easing {
        match cat {
            Category::Signature | Category::Layout | Category::Sidebar | Category::Tab | Category::Thread => Easing::Layout,
            Category::Menu | Category::Dialog | Category::Toast | Category::Tooltip => Easing::Enter,
            Category::Hover | Category::Button | Category::Press | Category::Theme => Easing::EaseOut,
        }
    }

    /// Geometry categories jump under reduced motion (no decorative movement).
    fn is_geometry(cat: Category) -> bool {
        matches!(cat, Category::Sidebar | Category::Layout | Category::Tab | Category::Signature | Category::Thread)
    }

    /// How a value of this category should travel: timed (spec easing) by default, a spring only
    /// for `Layout` when springs are enabled, `Instant` when the category is off or the motion is
    /// decorative geometry under reduced motion.
    pub fn drive(&self, cat: Category) -> Drive {
        let d = self.duration(cat);
        if d.is_zero() || (self.reduced && Self::is_geometry(cat)) {
            return Drive::Instant;
        }
        if self.features.springs && !self.reduced && cat == Category::Layout {
            return Drive::Spring(self.spring);
        }
        Drive::Timed(d, self.easing(cat))
    }

    /// Exit / reverse drive with the spec exit easing.
    pub fn exit_drive(&self, cat: Category) -> Drive {
        let d = self.exit_duration(cat);
        if d.is_zero() || (self.reduced && Self::is_geometry(cat)) {
            return Drive::Instant;
        }
        let easing = if matches!(cat, Category::Tab | Category::Sidebar | Category::Layout) { Easing::Layout } else { Easing::Exit };
        Drive::Timed(d, easing)
    }

    /// Press scale drive: 70 ms in, 110 ms release.
    pub fn press_drive(&self, down: bool) -> Drive {
        if down { self.drive(Category::Press) } else { self.exit_drive(Category::Press) }
    }

    /// Scale a translation distance (px) by the intensity (0 when reduced).
    pub fn travel(&self, px: f32) -> f32 {
        px * self.intensity
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t0() -> Instant {
        Instant::now()
    }
    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn easing_endpoints_and_monotonic() {
        for e in [Easing::Linear, Easing::EaseOut, Easing::EaseIn, Easing::EaseInOut, Easing::Emphasized, Easing::Enter, Easing::Exit, Easing::Layout] {
            assert!(e.apply(0.0).abs() < 1e-4);
            assert!((e.apply(1.0) - 1.0).abs() < 1e-4);
            let mut prev = -1.0;
            for i in 0..=20 {
                let v = e.apply(i as f32 / 20.0);
                assert!(v >= prev - 1e-4);
                prev = v;
            }
        }
        assert!(Easing::EaseOut.apply(0.5) > 0.5);
    }

    #[test]
    fn spring_converges_for_all_damping_regimes() {
        for z in [0.4, 0.9, 1.0, 1.5] {
            let (x, v) = Spring::new(320.0, z).at(-1.0, 0.0, 3.0);
            assert!(x.abs() < 1e-3 && v.abs() < 1e-2, "z={z} x={x} v={v}");
        }
        // Critically damped: no overshoot.
        for i in 0..100 {
            let (x, _) = Spring::new(320.0, 1.0).at(-1.0, 0.0, f64::from(i) * 0.01);
            assert!(x <= 1e-9);
        }
        // Under-damped overshoots.
        let over = (0..200).any(|i| Spring::new(320.0, 0.4).at(-1.0, 0.0, f64::from(i) * 0.005).0 > 0.0);
        assert!(over);
    }

    #[test]
    fn spring_velocity_is_derivative_of_position() {
        let s = Spring::new(300.0, 0.7);
        let (t, h) = (0.13, 1e-6);
        let (_, v) = s.at(-1.0, 2.0, t);
        let num = (s.at(-1.0, 2.0, t + h).0 - s.at(-1.0, 2.0, t - h).0) / (2.0 * h);
        assert!((v - num).abs() < 1e-3, "{v} vs {num}");
    }

    #[test]
    fn frame_rate_independent() {
        let start = t0();
        let mk = || {
            let mut a = Animated::new(0.0f32, start);
            a.set_target(100.0, start, Drive::Spring(Spring::new(320.0, 0.8)));
            a
        };
        // Sample the same instant after stepping at 60 Hz and at 240 Hz.
        let (mut a, mut b) = (mk(), mk());
        let mut va = 0.0;
        for i in 1..=15 {
            va = a.sample(start + Duration::from_micros(i * 16_667)).0;
        }
        let mut vb = 0.0;
        for i in 1..=60 {
            vb = b.sample(start + Duration::from_micros(i * 4_167)).0;
        }
        assert!((va - vb).abs() < 0.05, "{va} vs {vb}");
    }

    #[test]
    fn retarget_is_continuous_and_keeps_velocity() {
        let start = t0();
        let drive = Drive::Spring(Spring::new(320.0, 1.0));
        let mut a = Animated::new(0.0f32, start);
        a.set_target(100.0, start, drive);
        let mid = start + ms(80);
        let (before, _) = a.sample(mid);
        a.set_target(40.0, mid, drive);
        let (after, _) = a.sample(mid);
        assert!((before - after).abs() < 1e-3, "value jumps {before} -> {after}");
        // Velocity carried over: still moving up for a moment after retargeting to a nearer
        // target, instead of stopping dead.
        let (later, _) = a.sample(mid + ms(8));
        assert!(later > after, "velocity lost: {after} -> {later}");
        // And it converges to the new target.
        let (end, done) = a.sample(mid + ms(3000));
        assert!(done && (end - 40.0).abs() < 1e-3);
        assert!(!a.is_animating());
    }

    #[test]
    fn timed_animation_finishes_exactly() {
        let start = t0();
        let mut a = Animated::new(0.0f32, start);
        a.set_target(10.0, start, Drive::Timed(ms(100), Easing::EaseOut));
        assert!(a.is_animating());
        let (mid, done) = a.sample(start + ms(50));
        assert!(!done && mid > 5.0 && mid < 10.0);
        assert_eq!(a.sample(start + ms(100)), (10.0, true));
        assert!(!a.is_animating());
    }

    #[test]
    fn same_target_does_not_restart() {
        let start = t0();
        let mut a = Animated::new(0.0f32, start);
        a.set_target(10.0, start, Drive::Timed(ms(100), Easing::Linear));
        a.set_target(10.0, start + ms(50), Drive::Timed(ms(100), Easing::Linear));
        let (v, _) = a.sample(start + ms(75));
        assert!((v - 7.5).abs() < 1e-3);
    }

    #[test]
    fn presets_map() {
        let mut s = MotionSettings { preset: MotionPreset::Balanced, ..MotionSettings::default() };
        let balanced = MotionConfig::resolve(&s, false);
        assert_eq!(balanced.duration(Category::Menu), ms(140));
        assert_eq!(balanced.exit_duration(Category::Menu), ms(100));
        assert_eq!(balanced.duration(Category::Dialog), ms(180));
        assert_eq!(balanced.exit_duration(Category::Dialog), ms(140));
        assert_eq!(balanced.duration(Category::Hover), ms(90));
        assert_eq!(balanced.duration(Category::Press), ms(70));
        assert_eq!(balanced.exit_duration(Category::Press), ms(110));
        assert_eq!(balanced.duration(Category::Sidebar), ms(240));
        assert_eq!(balanced.duration(Category::Tab), ms(180));
        assert_eq!(balanced.exit_duration(Category::Tab), ms(160));
        assert!(matches!(balanced.drive(Category::Sidebar), Drive::Timed(_, Easing::Layout)));

        s.preset = MotionPreset::Off;
        let off = MotionConfig::resolve(&s, false);
        for c in [Category::Hover, Category::Menu, Category::Tab, Category::Sidebar, Category::Layout, Category::Signature] {
            assert_eq!(off.duration(c), Duration::ZERO);
            assert_eq!(off.drive(c), Drive::Instant);
        }

        s.preset = MotionPreset::Minimal;
        let min = MotionConfig::resolve(&s, false);
        assert!(min.duration(Category::Menu) < ms(140) && min.duration(Category::Menu) > Duration::ZERO);
        assert!(!min.features.springs);
        assert_eq!(min.duration(Category::Signature), Duration::ZERO);
        assert_eq!(min.intensity, 0.0);
        assert_eq!(min.travel(8.0), 0.0);
        assert_eq!(min.duration(Category::Menu).as_millis(), 119);
        assert_eq!(min.duration(Category::Sidebar).as_millis(), 204);
        assert_eq!(min.duration(Category::Hover).as_millis(), 76);
        assert!(matches!(min.drive(Category::Sidebar), Drive::Timed(..)));

        s.preset = MotionPreset::Expressive;
        let ex = MotionConfig::resolve(&s, false);
        assert_eq!(ex.duration(Category::Layout), Duration::from_micros(375_000));
        assert_eq!(ex.duration(Category::Menu), ms(140));

        s.preset = MotionPreset::Custom;
        s.features.menus = false;
        s.speed = 2.0 * 0.75;
        let custom = MotionConfig::resolve(&s, false);
        assert_eq!(custom.duration(Category::Menu), Duration::ZERO);
        assert_eq!(custom.duration(Category::Hover), ms(60));
    }

    #[test]
    fn reduced_motion_is_opacity_only_and_short() {
        let s = MotionSettings::default();
        let r = MotionConfig::resolve(&s, true);
        assert!(r.reduced);
        assert_eq!(r.intensity, 0.0);
        assert_eq!(r.travel(8.0), 0.0);
        assert!(r.duration(Category::Layout) <= ms(90));
        assert!(r.duration(Category::Menu) <= ms(90));
        assert!(!matches!(r.drive(Category::Sidebar), Drive::Spring(_)));
        assert_eq!(r.drive(Category::Sidebar), Drive::Instant);
        assert_eq!(r.drive(Category::Tab), Drive::Instant);
        assert_eq!(r.exit_drive(Category::Tab), Drive::Instant);
        assert_eq!(r.duration(Category::Signature), Duration::ZERO);
        // Not following the system setting: unaffected.
        let mut s2 = s;
        s2.follow_system_reduced_motion = false;
        assert!(!MotionConfig::resolve(&s2, true).reduced);
    }

    #[test]
    fn speed_zero_disables() {
        let mut s = MotionSettings::default();
        s.speed = 0.0;
        let c = MotionConfig::resolve(&s, false);
        assert!(!c.enabled_any());
        assert_eq!(c.duration(Category::Menu), Duration::ZERO);
    }

    #[test]
    fn thread_is_140ms_and_instant_when_reduced_or_off() {
        let balanced = MotionSettings { preset: MotionPreset::Balanced, ..MotionSettings::default() };
        let c = MotionConfig::resolve(&balanced, false);
        assert_eq!(c.duration(Category::Thread), ms(140));
        assert!(matches!(c.drive(Category::Thread), Drive::Timed(..)));
        let r = MotionConfig::resolve(&MotionSettings::default(), true);
        assert_eq!(r.drive(Category::Thread), Drive::Instant);
        let off = MotionSettings { preset: MotionPreset::Off, ..MotionSettings::default() };
        assert_eq!(MotionConfig::resolve(&off, false).drive(Category::Thread), Drive::Instant);
    }

    #[test]
    fn spec_easings() {
        assert_eq!(Easing::Enter.points(), Some((0.2, 0.0, 0.0, 1.0)));
        assert_eq!(Easing::Exit.points(), Some((0.3, 0.0, 1.0, 1.0)));
        assert_eq!(Easing::Layout.points(), Some((0.22, 1.0, 0.36, 1.0)));
        assert!(Easing::Enter.apply(0.5) > Easing::Exit.apply(0.5), "enter leads exit");
        let tab = Spring::tab();
        assert!((tab.damping - 0.82).abs() < 0.01, "{}", tab.damping);
        // Tab spring settles well under half a second.
        let (x, v) = tab.at(-1.0, 0.0, 0.5);
        assert!(x.abs() < 0.01 && v.abs() < 0.05, "{x} {v}");
        assert!(Easing::Exit.apply(0.5) < 0.5, "exit is back-loaded");
    }

    #[test]
    fn timed_retarget_keeps_velocity_and_value() {
        let start = t0();
        let drive = Drive::Timed(ms(180), Easing::Layout);
        let mut a = Animated::new(0.0f32, start);
        a.set_target(100.0, start, drive);
        let mid = start + ms(40);
        let (before, _) = a.sample(mid);
        a.set_target(150.0, mid, drive);
        let (after, _) = a.sample(mid);
        assert!((before - after).abs() < 1e-3, "{before} -> {after}");
        // Still moving forward immediately after the retarget and ends exactly on target.
        let (later, _) = a.sample(mid + ms(8));
        assert!(later > after);
        assert_eq!(a.sample(mid + ms(181)), (150.0, true));
        assert!(!a.is_animating());
    }

    #[test]
    fn sparse_frames_still_finish() {
        let start = t0();
        for drive in [Drive::Timed(ms(180), Easing::Enter), Drive::Spring(Spring::new(280.0, 0.5))] {
            let mut a = Animated::new(0.0f32, start);
            a.set_target(10.0, start, drive);
            // One sample long after the start (e.g. the window was occluded) settles it.
            assert_eq!(a.sample(start + Duration::from_secs(10)), (10.0, true));
        }
    }
}
