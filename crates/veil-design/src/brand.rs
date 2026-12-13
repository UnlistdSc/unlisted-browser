//! The Unlisted mark (D-040): the user's logo without its wordmark, three offset horizontal bars
//! with square corners and equal gaps. Data only; `veil-ui` draws it, and `xtask/src/brand.rs`
//! includes this file (`#[path]`) to build the app icon from the same numbers, so keep it free
//! of dependencies.

/// Product name shown to users.
pub const PRODUCT_NAME: &str = "Unlisted";

/// The logo's wordmark, always lower case.
pub const WORDMARK: &str = "unlisted";

/// Bounding box of the mark in design units (measured on the user's 1254 px artwork).
pub const MARK_W: f32 = 162.0;
pub const MARK_H: f32 = 114.0;

/// Thickness of each bar and the (equal) gap between bars, in design units: 3 x 26 + 2 x 18 =
/// `MARK_H`. The artwork measures 16 and 20; equal gaps were chosen.
pub const MARK_BAR: f32 = 26.0;
pub const MARK_GAP: f32 = 18.0;

/// The bars, `[x0, y0, x1, y1]` in design units. The middle one is shorter, right-aligned and
/// reaches past the first; the third is the shortest.
pub const MARK_BARS: [[f32; 4]; 3] = [[0.0, 0.0, 151.0, 26.0], [69.0, 44.0, 162.0, 70.0], [0.0, 88.0, 143.0, 114.0]];

/// The bars scaled to a mark about `height` px tall, every edge on a whole pixel so they stay
/// crisp: one rounded bar thickness and one gap (both at least 1 px; at the design size they are
/// `MARK_BAR` and `MARK_GAP`), so the gaps stay equal at every size, and the lengths keep their
/// order where rounding would make two equal.
/// Returns `(width, height, bars)`; the height is the bars' own (within a pixel of `height`).
pub fn mark_bars(height: f32) -> (f32, f32, [[f32; 4]; 3]) {
    let k = height / MARK_H;
    let r = |v: f32| (v * k).round();
    // The gap takes what the rounded bars leave, so the mark stays as tall as asked.
    let (w, bar) = (r(MARK_W), r(MARK_BAR).max(1.0));
    let gap = ((height - 3.0 * bar) / 2.0).round().max(1.0);
    let x1 = r(MARK_BARS[0][2]).min(w - 1.0);
    let x3 = r(MARK_BARS[2][2]).min(x1 - 1.0);
    let x2 = r(MARK_BARS[1][0]);
    let y = |i: f32| i * (bar + gap);
    (w, 3.0 * bar + 2.0 * gap, [[0.0, y(0.0), x1, y(0.0) + bar], [x2, y(1.0), w, y(1.0) + bar], [0.0, y(2.0), x3, y(2.0) + bar]])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mark_keeps_three_bars_at_ui_sizes() {
        for h in [8.0, 10.0, 11.0, 12.0, 13.0, 14.0, 16.0, 18.0, 20.0, 24.0, 32.0, 40.0, 114.0] {
            let (w, mh, b) = mark_bars(h);
            assert!(b[1][1] > b[0][3] && b[2][1] > b[1][3], "{h}: bars touch");
            assert_eq!(b[1][1] - b[0][3], b[2][1] - b[1][3], "{h}: gaps differ");
            assert_eq!(b[2][3], mh, "{h}");
            assert!((mh - h).abs() <= 1.0, "{h}: height {mh}");
            assert!(b[1][2] == w && b[0][2] < w && b[2][2] < b[0][2], "{h}: lengths");
            assert!(b.iter().all(|r| r.iter().all(|v| v.fract() == 0.0)), "{h}: whole pixels");
        }
    }
}
