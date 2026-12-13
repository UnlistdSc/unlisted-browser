//! Frame tint (D-020): the colour or gradient laid over the window frame (sidebar, top band,
//! gutters, horizontal tab strip). Pure colour maths plus the image the shell paints; the
//! page card itself is never painted (GPUI composites above the engine's child window).

use std::sync::Arc;

use gpui::{Hsla, RenderImage, Rgba};
use veil_core::settings::FrameTint;

/// Minimum contrast kept between the theme's text colour and every tinted frame colour.
/// (On a tint the secondary/muted text is the text colour at reduced opacity, so it follows.)
const MIN_CONTRAST: f32 = 4.5;
/// Secondary and muted text on a tinted frame: the text colour at these opacities.
pub(crate) const TEXT2_ALPHA: f32 = 0.84;
pub(crate) const TEXT3_ALPHA: f32 = 0.72;
/// The strongest a tint may cover the theme's frame colour.
const MAX_ALPHA: f32 = 0.85;

/// A resolved tint: the blended stop colours (already over the frame colour), evenly spaced
/// along the gradient line at `angle` degrees (CSS convention: 0 = towards the top, 90 = towards the right, 135 = top-left to
/// bottom-right).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct TintSpec {
    stops: Vec<[f32; 3]>,
    angle: f32,
}

fn to_rgb(c: Hsla) -> [f32; 3] {
    let r = Rgba::from(c);
    [r.r, r.g, r.b]
}

fn luminance(c: [f32; 3]) -> f32 {
    let lin = |v: f32| if v <= 0.040_45 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
    0.2126 * lin(c[0]) + 0.7152 * lin(c[1]) + 0.0722 * lin(c[2])
}

pub(crate) fn contrast(a: [f32; 3], b: [f32; 3]) -> f32 {
    let (la, lb) = (luminance(a), luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

fn mix(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}

impl TintSpec {
    /// `None` when the tint is off (no colours or zero intensity). Each colour covers `base`
    /// at the requested intensity, lowered where needed so `text` stays readable.
    pub(crate) fn new(tint: &FrameTint, base: Hsla, text: Hsla) -> Option<Self> {
        let colors = tint.rgb();
        if colors.is_empty() || tint.intensity == 0 {
            return None;
        }
        let (base, text) = (to_rgb(base.opacity(1.0)), to_rgb(text));
        let readable = |c: [f32; 3]| contrast(c, text) >= MIN_CONTRAST;
        let want = (f32::from(tint.intensity) / 100.0 * MAX_ALPHA).clamp(0.0, MAX_ALPHA);
        let stops = colors
            .into_iter()
            .map(|(r, g, b)| {
                let c = [f32::from(r) / 255.0, f32::from(g) / 255.0, f32::from(b) / 255.0];
                let mut a = want;
                // Step down until the text stays readable (base itself is assumed readable).
                while a > 0.0 && !readable(mix(base, c, a)) {
                    a = (a - 0.02).max(0.0);
                }
                mix(base, c, a)
            })
            .collect();
        Some(Self { stops, angle: f32::from(tint.angle % 360) })
    }

    fn rgb_at(&self, x: f32, y: f32, w: f32, h: f32) -> [f32; 3] {
        if self.stops.len() == 1 {
            return self.stops[0];
        }
        let rad = self.angle.to_radians();
        // CSS: the gradient line points along (sin a, -cos a) with y growing downwards.
        let (dx, dy) = (rad.sin(), -rad.cos());
        // CSS gradient-line length: the corners get the first and last colours.
        let len = (w * dx.abs() + h * dy.abs()).max(1.0);
        let t = (((x - w / 2.0) * dx + (y - h / 2.0) * dy) / len + 0.5).clamp(0.0, 1.0);
        let seg = (self.stops.len() - 1) as f32;
        let i = ((t * seg).floor() as usize).min(self.stops.len() - 2);
        mix(self.stops[i], self.stops[i + 1], t * seg - i as f32)
    }

    /// The frame colour at window point (x, y) for a window of w x h (logical px).
    pub(crate) fn at(&self, x: f32, y: f32, w: f32, h: f32) -> Hsla {
        let [r, g, b] = self.rgb_at(x, y, w, h);
        Hsla::from(Rgba { r, g, b, a: 1.0 })
    }

    /// Mean colour (for the few solid uses of the frame colour).
    pub(crate) fn average(&self) -> Hsla {
        let n = self.stops.len() as f32;
        let s = self.stops.iter().fold([0.0; 3], |a, c| [a[0] + c[0], a[1] + c[1], a[2] + c[2]]);
        Hsla::from(Rgba { r: s[0] / n, g: s[1] / n, b: s[2] / n, a: 1.0 })
    }

    /// Lowest contrast of `fg` against any stop of the gradient.
    pub(crate) fn min_contrast(&self, fg: Hsla) -> f32 {
        let fg = to_rgb(fg);
        self.stops.iter().map(|s| contrast(*s, fg)).fold(f32::MAX, f32::min)
    }

    /// Whether the tinted frame is dark (decides the translucent overlays on it).
    pub(crate) fn is_dark(&self) -> bool {
        self.stops.iter().map(|c| luminance(*c)).sum::<f32>() / (self.stops.len() as f32) < 0.18
    }

    /// BGRA pixels of the gradient for a w x h window, sampled at iw x ih and ordered-dithered
    /// (the image is stretched to the window with linear filtering: no visible banding).
    pub(crate) fn pixels(&self, w: f32, h: f32, iw: u32, ih: u32) -> Vec<u8> {
        const BAYER: [[f32; 4]; 4] = [[0., 8., 2., 10.], [12., 4., 14., 6.], [3., 11., 1., 9.], [15., 7., 13., 5.]];
        let mut out = Vec::with_capacity((iw * ih * 4) as usize);
        for py in 0..ih {
            for px in 0..iw {
                let x = (px as f32 + 0.5) / iw as f32 * w;
                let y = (py as f32 + 0.5) / ih as f32 * h;
                let c = self.rgb_at(x, y, w, h);
                let d = BAYER[(py % 4) as usize][(px % 4) as usize] / 16.0 - 0.47;
                let q = |v: f32| (v * 255.0 + d).round().clamp(0.0, 255.0) as u8;
                out.extend_from_slice(&[q(c[2]), q(c[1]), q(c[0]), 255]);
            }
        }
        out
    }

    pub(crate) fn image(&self, w: f32, h: f32, iw: u32, ih: u32) -> Option<Arc<RenderImage>> {
        let buf = image::RgbaImage::from_raw(iw, ih, self.pixels(w, h, iw, ih))?;
        Some(Arc::new(RenderImage::new(smallvec::smallvec![image::Frame::new(buf)])))
    }
}

/// Image resolution for a window: a quarter of the logical size, in steps of 8 so a window
/// resize regenerates the image only every 32 px.
pub(crate) fn image_size(w: f32, h: f32) -> (u32, u32) {
    let side = |v: f32| (((v / 4.0) / 8.0).ceil() as u32 * 8).clamp(8, 512);
    (side(w), side(h))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tint(colors: &[&str], angle: u16, intensity: u8) -> FrameTint {
        FrameTint { colors: colors.iter().map(|c| (*c).to_owned()).collect(), angle, intensity }
    }
    fn dark() -> Hsla {
        Hsla::from(Rgba { r: 0.07, g: 0.075, b: 0.08, a: 1.0 })
    }
    fn white() -> Hsla {
        Hsla::from(Rgba { r: 1.0, g: 1.0, b: 1.0, a: 1.0 })
    }

    #[test]
    fn off_without_colours_or_intensity() {
        assert!(TintSpec::new(&tint(&[], 0, 60), dark(), white()).is_none());
        assert!(TintSpec::new(&tint(&["#FF0000"], 0, 0), dark(), white()).is_none());
    }

    #[test]
    fn text_keeps_contrast_even_with_a_light_tint() {
        let s = TintSpec::new(&tint(&["#FFFF00", "#FFFFFF", "#7B61FF"], 90, 100), dark(), white()).unwrap();
        for c in &s.stops {
            assert!(contrast(*c, to_rgb(white())) >= MIN_CONTRAST - 0.01, "{c:?}");
            // Muted text (text at TEXT3_ALPHA over the tint) stays at least 3:1.
            let muted = mix(*c, to_rgb(white()), TEXT3_ALPHA);
            assert!(contrast(*c, muted) >= 3.0, "{c:?}");
        }
        assert!(s.is_dark());
    }

    #[test]
    fn gradient_runs_from_first_to_last_colour_along_the_angle() {
        let s = TintSpec { stops: vec![[1.0, 0.0, 0.0], [0.0, 0.0, 1.0]], angle: 90.0 };
        // 90 degrees: left edge = first colour, right edge = last, vertical position irrelevant.
        assert_eq!(s.rgb_at(0.0, 10.0, 100.0, 50.0), [1.0, 0.0, 0.0]);
        assert_eq!(s.rgb_at(100.0, 40.0, 100.0, 50.0), [0.0, 0.0, 1.0]);
        let mid = s.rgb_at(50.0, 0.0, 100.0, 50.0);
        assert!((mid[0] - 0.5).abs() < 1e-4 && (mid[2] - 0.5).abs() < 1e-4);
        // 0 degrees (CSS): towards the top, so the first colour is at the bottom.
        let v = TintSpec { angle: 0.0, ..s.clone() };
        assert_eq!(v.rgb_at(70.0, 50.0, 100.0, 50.0), [1.0, 0.0, 0.0]);
        assert_eq!(v.rgb_at(10.0, 0.0, 100.0, 50.0), [0.0, 0.0, 1.0]);
        // 135 degrees: top-left corner = first colour, bottom-right corner = last.
        let d = TintSpec { angle: 135.0, ..s.clone() };
        assert_eq!(d.rgb_at(0.0, 0.0, 100.0, 50.0), [1.0, 0.0, 0.0]);
        assert_eq!(d.rgb_at(100.0, 50.0, 100.0, 50.0), [0.0, 0.0, 1.0]);
    }

    #[test]
    fn three_stops_and_image_shape() {
        let s = TintSpec { stops: vec![[0.0; 3], [1.0; 3], [0.0; 3]], angle: 90.0 };
        assert!(s.rgb_at(50.0, 0.0, 100.0, 100.0).iter().all(|c| (c - 1.0).abs() < 1e-5));
        let px = s.pixels(100.0, 100.0, 8, 8);
        assert_eq!(px.len(), 8 * 8 * 4);
        assert!(px.chunks(4).all(|p| p[3] == 255));
        assert_eq!(image_size(1280.0, 820.0), (320, 208));
        assert_eq!(image_size(10.0, 10_000.0), (8, 512));
    }
}
