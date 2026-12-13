//! Motion tokens: durations (ms) and easing descriptors.

use std::time::Duration;

use serde::{Deserialize, Serialize};

/// Theme-level motion preferences.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Motion {
    pub enabled: bool,
    /// 0.5..=2.0; higher is faster.
    pub speed: f32,
}

impl Default for Motion {
    fn default() -> Self {
        Self { enabled: true, speed: 1.0 }
    }
}

/// Cubic-bezier easing descriptor (CSS `cubic-bezier(x1, y1, x2, y2)`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Easing {
    pub x1: f32,
    pub y1: f32,
    pub x2: f32,
    pub y2: f32,
}

impl Easing {
    pub const STANDARD: Easing = Easing { x1: 0.2, y1: 0.0, x2: 0.0, y2: 1.0 };
    pub const EMPHASIZED: Easing = Easing { x1: 0.3, y1: 0.0, x2: 0.0, y2: 1.0 };

    /// Evaluate the curve at progress `t` (0..=1) by solving x(s)=t with bisection.
    pub fn apply(self, t: f32) -> f32 {
        let t = t.clamp(0.0, 1.0);
        let bez = |a: f32, b: f32, s: f32| {
            let u = 1.0 - s;
            3.0 * u * u * s * a + 3.0 * u * s * s * b + s * s * s
        };
        let (mut lo, mut hi) = (0.0f32, 1.0f32);
        for _ in 0..24 {
            let mid = (lo + hi) * 0.5;
            if bez(self.x1, self.x2, mid) < t { lo = mid } else { hi = mid }
        }
        bez(self.y1, self.y2, (lo + hi) * 0.5)
    }
}

/// Base durations in milliseconds at speed 1.0.
pub const HOVER_MS: u32 = 120;
pub const PRESS_MS: u32 = 130;
pub const MENU_MS: u32 = 170;
pub const SIDEBAR_MS: u32 = 220;
pub const THEME_MS: u32 = 250;

/// Resolved durations. All zero when motion is disabled or the OS asks for reduced motion.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MotionTokens {
    pub hover: Duration,
    pub press: Duration,
    pub menu: Duration,
    pub sidebar: Duration,
    pub theme: Duration,
}

impl MotionTokens {
    pub fn new(motion: &Motion, reduced_motion: bool) -> Self {
        if !motion.enabled || reduced_motion {
            return Self::none();
        }
        let speed = if motion.speed.is_finite() { motion.speed.clamp(0.5, 2.0) } else { 1.0 };
        let d = |ms: u32| Duration::from_millis((ms as f32 / speed).round() as u64);
        Self {
            hover: d(HOVER_MS),
            press: d(PRESS_MS),
            menu: d(MENU_MS),
            sidebar: d(SIDEBAR_MS),
            theme: d(THEME_MS),
        }
    }

    pub const fn none() -> Self {
        let z = Duration::ZERO;
        Self { hover: z, press: z, menu: z, sidebar: z, theme: z }
    }

    pub fn is_none(&self) -> bool {
        self.hover.is_zero() && self.menu.is_zero() && self.sidebar.is_zero()
    }
}
