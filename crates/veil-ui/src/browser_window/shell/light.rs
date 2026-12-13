//! Nero's light from above and grain on the window's black (prototype `#win::before`, `#grain`),
//! with the site's accent glow (unlistd.xyz `.ambient-light`: `radial-gradient(60% 38% at 50% -4%,
//! hsl(th 70% 52% / .2), transparent 70%)`).
//!
//! One small image holds all three: a soft elliptical white light centred above the window's top
//! edge (7 % fading to nothing at 72 % of the ellipse), the accent's glow over it, and white noise
//! at up to 3 %, which also breaks the banding of the dark gradient. It is made off the UI thread
//! for the current accent (again only when the accent changes), stretched over the whole window
//! and drawn under the chrome, clipped to each frame piece (like the frame tint), so the page card
//! never gets it. GPUI has no radial gradient and cannot tile an image (docs/DESIGN_SYSTEM.md §11):
//! one stretched image is the cheap way to have them. Nothing animates: no idle repaint.

use std::sync::{Arc, Mutex};

use gpui::{Hsla, ParentElement, RenderImage, Styled, canvas};

/// Size of the image (2.3 MB; stretched to the window, the noise comes out 1.5 px per grain).
const W: u32 = 960;
const H: u32 = 600;
/// The light: an ellipse 120 % of the width by 62 % of the height around a point 18 % above
/// the top, 7 % white at its centre, 2 % at 46 % of the way out, nothing from 72 %.
const LIGHT: [(f32, f32); 3] = [(0.0, 0.07), (0.46, 0.02), (0.72, 0.0)];
/// The accent glow's strongest alpha (the site: .2 over its page; the chrome carries text, so a
/// little less).
const GLOW: f32 = 0.16;
/// The grain's strongest alpha (prototype: noise at 3.5 % opacity on 1 px grains; a little
/// less here, where a grain is 1.5 px).
const GRAIN: f32 = 0.03;

/// Alpha of the light at normalised distance `d` from its centre.
fn light_at(d: f32) -> f32 {
    for w in LIGHT.windows(2) {
        let ((d0, a0), (d1, a1)) = (w[0], w[1]);
        if d <= d1 {
            let t = ((d - d0) / (d1 - d0)).clamp(0.0, 1.0);
            return a0 + (a1 - a0) * t;
        }
    }
    0.0
}

/// The glow's colour for an accent: the site's `hsl(th 70% 52%)`, from the accent's hue (a grey
/// accent such as Pearl keeps its own lightness and no saturation).
pub(crate) fn glow_rgb(accent: Hsla) -> [f32; 3] {
    let s = if accent.s < 0.08 { 0.0 } else { 0.70 };
    let c = gpui::Rgba::from(gpui::hsla(accent.h, s, 0.52, 1.0));
    [c.r, c.g, c.b]
}

/// BGRA pixels with straight alpha (GPUI blends sprites with SRC_ALPHA): the white light, the
/// accent glow `tint` over it and the grain over both.
pub(crate) fn pixels(w: u32, h: u32, tint: [f32; 3]) -> Vec<u8> {
    let mut s: u32 = 0x9e37_79b9;
    let mut out = Vec::with_capacity((w * h * 4) as usize);
    let (cx, cy) = (0.5, -0.18);
    for y in 0..h {
        for x in 0..w {
            let (u, v) = ((x as f32 + 0.5) / w as f32, (y as f32 + 0.5) / h as f32);
            let d = (((u - cx) / 1.2).powi(2) + ((v - cy) / 0.62).powi(2)).sqrt();
            let light = light_at(d);
            // The glow: an ellipse 60 % x 38 % around (50 %, -4 %), clear from 70 % of it.
            let dg = (((u - 0.5) / 0.6).powi(2) + ((v + 0.04) / 0.38).powi(2)).sqrt();
            let t = (1.0 - dg / 0.7).clamp(0.0, 1.0);
            let glow = GLOW * t * t * (3.0 - 2.0 * t);
            s ^= s << 13;
            s ^= s >> 17;
            s ^= s << 5;
            let grain = GRAIN * (s >> 24) as f32 / 255.0;
            // "Over" composition, bottom to top: white light, glow, white grain.
            let mut a = light;
            let mut c = [1.0f32; 3];
            let mut layer = |col: [f32; 3], al: f32| {
                let na = al + a * (1.0 - al);
                if na > 1e-6 {
                    for i in 0..3 {
                        c[i] = (col[i] * al + c[i] * a * (1.0 - al)) / na;
                    }
                }
                a = na;
            };
            layer(tint, glow);
            layer([1.0; 3], grain);
            let ch = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
            out.extend_from_slice(&[ch(c[2]), ch(c[1]), ch(c[0]), ch(a)]);
        }
    }
    out
}

/// The image for the current accent, the accent it was made for, and the accent being made.
struct State {
    img: Option<([u8; 3], Arc<RenderImage>)>,
    making: Option<[u8; 3]>,
}

static STATE: Mutex<State> = Mutex::new(State { img: None, making: None });

fn key(tint: [f32; 3]) -> [u8; 3] {
    tint.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)
}

/// Makes the image for `accent` on a background thread when it is not the one there is (about
/// 15 ms in a release build, 120-250 ms in a debug one) and repaints every window when it is
/// ready. Until then the chrome keeps the previous image (or none at startup: the light and the
/// glow are a few percent, there is no fade).
pub(crate) fn ensure(accent: Hsla, cx: &mut gpui::App) {
    let tint = glow_rgb(accent);
    let k = key(tint);
    {
        let mut st = STATE.lock().unwrap_or_else(|e| e.into_inner());
        if st.img.as_ref().is_some_and(|(have, _)| *have == k) || st.making == Some(k) {
            return;
        }
        st.making = Some(k);
    }
    let job = cx.background_executor().spawn(async move {
        let started = std::time::Instant::now();
        let buf = image::RgbaImage::from_raw(W, H, pixels(W, H, tint)).expect("buffer matches its size");
        let img = Arc::new(RenderImage::new(smallvec::smallvec![image::Frame::new(buf)]));
        tracing::info!(target: "veil_startup", ms = started.elapsed().as_millis() as u64, "light and grain image made");
        img
    });
    cx.spawn(async move |cx| {
        let img = job.await;
        {
            let mut st = STATE.lock().unwrap_or_else(|e| e.into_inner());
            if st.making == Some(k) {
                st.making = None;
            }
            st.img = Some((k, img));
        }
        let _ = cx.update(|cx| cx.refresh_windows());
    })
    .detach();
}

/// Startup: the image for the default accent, before the first window asks.
pub(crate) fn prewarm(cx: &mut gpui::App) {
    let accent = crate::theme::hsla(veil_design::nero::DEFAULT_ACCENT.color);
    ensure(accent, cx);
}

/// Adds the light, glow and grain to a frame piece (before its children, so they paint above).
pub(crate) fn fill<E: Styled + ParentElement>(el: E) -> E {
    let img = STATE.lock().unwrap_or_else(|e| e.into_inner()).img.as_ref().map(|(_, i)| i.clone());
    let Some(img) = img else { return el };
    el.child(
        canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                let full = gpui::Bounds::new(gpui::point(gpui::px(0.), gpui::px(0.)), window.viewport_size());
                window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
                    let _ = window.paint_image(full, gpui::Corners::default(), img.clone(), 0, false);
                });
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn light_falls_off_and_grain_stays_faint() {
        assert!((light_at(0.0) - 0.07).abs() < 1e-6);
        assert!((light_at(0.46) - 0.02).abs() < 1e-6);
        assert_eq!(light_at(0.72), 0.0);
        assert_eq!(light_at(2.0), 0.0);
        let px = pixels(48, 30, [0.3, 0.5, 0.9]);
        assert_eq!(px.len(), 48 * 30 * 4);
        // Top centre is lighter than the bottom corners and tinted (blue over red); nothing is
        // ever more than ~25 % opaque.
        let at = |x: usize, y: usize| &px[(y * 48 + x) * 4..(y * 48 + x) * 4 + 4];
        let top: u32 = (20..28).map(|x| u32::from(at(x, 0)[3])).sum();
        let bottom: u32 = (0..8).map(|x| u32::from(at(x, 29)[3])).sum();
        assert!(top > bottom);
        assert!(at(24, 0)[0] > at(24, 0)[2], "BGRA: the glow is bluer than it is red");
        assert!(px.chunks(4).all(|p| p[3] <= 64));
        // A grey accent gives a grey glow.
        let g = glow_rgb(gpui::hsla(0.1, 0.02, 0.9, 1.0));
        assert!((g[0] - g[2]).abs() < 1e-3);
    }
}
