//! 4px spacing grid.

/// Grid unit in logical pixels.
pub const UNIT: f32 = 4.0;

/// `n` grid units in logical pixels (`space(2.0) == 8.0`).
pub fn space(n: f32) -> f32 {
    n * UNIT
}

/// Snap a value to the nearest grid multiple.
pub fn snap(v: f32) -> f32 {
    (v / UNIT).round() * UNIT
}

pub const S1: f32 = 4.0;
pub const S2: f32 = 8.0;
pub const S3: f32 = 12.0;
pub const S4: f32 = 16.0;
pub const S6: f32 = 24.0;
pub const S8: f32 = 32.0;
