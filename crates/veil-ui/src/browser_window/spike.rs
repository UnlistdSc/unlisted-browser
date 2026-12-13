//! Rendering spike for the Nero look (`ui-test-hooks` only; never compiled into releases).
//!
//! `VEIL_SPIKE=<mode>[,<mode>..]` and `VEIL_SPIKE_N=<count>` paint `count` copies of one
//! primitive over the window while the window re-renders every frame, so the frame ring
//! (`frames` in the test dump) shows what the primitive costs. Modes: `base` (nothing
//! extra), `grad` (accent-tinted vertical gradient on rounded cards), `edge` (1 px light top
//! edge on raised cards), `shadow` (soft popover shadow), `text` (clock with a vertical
//! gradient, drawn in clipped bands), `grain` (tiled noise texture), `grainone` (one stretched
//! noise image). Results: docs/DESIGN_SYSTEM.md, "GPUI feasibility (P1 spike)".

use std::sync::{Arc, OnceLock};

use gpui::{
    AnyElement, BoxShadow, IntoElement, ObjectFit, ParentElement, RenderImage, Styled, StyledImage, div, hsla, img, linear_color_stop,
    linear_gradient, point, px,
};

fn modes() -> &'static (Vec<String>, usize) {
    static M: OnceLock<(Vec<String>, usize)> = OnceLock::new();
    M.get_or_init(|| {
        let m = std::env::var("VEIL_SPIKE").unwrap_or_default().split(',').map(|s| s.trim().to_owned()).filter(|s| !s.is_empty()).collect();
        let n = std::env::var("VEIL_SPIKE_N").ok().and_then(|v| v.parse().ok()).unwrap_or(50);
        (m, n)
    })
}

/// Whether the spike is on (then the window keeps rendering every frame).
pub(super) fn active() -> bool {
    !modes().0.is_empty()
}

/// A tile of white noise at 0..~7 % alpha, premultiplied BGRA.
fn noise(w: u32, h: u32) -> Arc<RenderImage> {
    let mut s: u32 = 0x9e37_79b9;
    let mut data = Vec::with_capacity((w * h * 4) as usize);
    for _ in 0..w * h {
        s ^= s << 13;
        s ^= s >> 17;
        s ^= s << 5;
        let a = (s >> 24) as u8 % 18;
        data.extend_from_slice(&[a, a, a, a]);
    }
    let buf = image::RgbaImage::from_raw(w, h, data).expect("buffer matches its size");
    Arc::new(RenderImage::new(smallvec::smallvec![image::Frame::new(buf)]))
}

fn tile() -> Arc<RenderImage> {
    static T: OnceLock<Arc<RenderImage>> = OnceLock::new();
    T.get_or_init(|| noise(128, 128)).clone()
}

fn full() -> Arc<RenderImage> {
    static T: OnceLock<Arc<RenderImage>> = OnceLock::new();
    T.get_or_init(|| noise(1400, 800)).clone()
}

/// The overlay: absolutely positioned, no handlers, so it never takes input.
pub(super) fn overlay() -> AnyElement {
    let (modes, n) = modes();
    let accent = hsla(0.21, 0.88, 0.62, 1.0);
    let mut root = div().absolute().top_0().left_0().w(px(1400.)).h(px(800.)).overflow_hidden();
    for mode in modes {
        match mode.as_str() {
            "grad" => {
                for i in 0..*n {
                    root = root.child(
                        div()
                            .absolute()
                            .left(px(8. + (i % 10) as f32 * 40.))
                            .top(px(8. + (i / 10) as f32 * 30.))
                            .w(px(380.))
                            .h(px(240.))
                            .rounded(px(12.))
                            .bg(linear_gradient(180., linear_color_stop(accent.opacity(0.16), 0.), linear_color_stop(hsla(0., 0., 0.05, 1.0), 1.))),
                    );
                }
            }
            "edge" => {
                for i in 0..*n {
                    root = root.child(
                        div()
                            .absolute()
                            .left(px(8. + (i % 10) as f32 * 40.))
                            .top(px(8. + (i / 10) as f32 * 30.))
                            .w(px(380.))
                            .h(px(240.))
                            .rounded(px(12.))
                            .bg(hsla(0.67, 0.05, 0.09, 1.0))
                            .border_t_1()
                            .border_color(hsla(0., 0., 1., 0.10)),
                    );
                }
            }
            "shadow" => {
                for i in 0..*n {
                    root = root.child(
                        div()
                            .absolute()
                            .left(px(60. + (i % 10) as f32 * 40.))
                            .top(px(60. + (i / 10) as f32 * 30.))
                            .w(px(300.))
                            .h(px(200.))
                            .rounded(px(12.))
                            .bg(hsla(0.67, 0.05, 0.11, 1.0))
                            .shadow(vec![
                                BoxShadow { color: hsla(0., 0., 0., 0.6), offset: point(px(0.), px(20.)), blur_radius: px(40.), spread_radius: px(-18.) },
                                BoxShadow { color: hsla(0., 0., 0., 0.4), offset: point(px(0.), px(2.)), blur_radius: px(6.), spread_radius: px(0.) },
                            ]),
                    );
                }
            }
            "text" => {
                // One clock = BANDS clipped copies of the same text, each in its band's colour.
                const BANDS: usize = 8;
                const H: f32 = 136.;
                for i in 0..*n {
                    let band_h = H / BANDS as f32;
                    let mut clock = div()
                        .absolute()
                        .left(px(10. + (i % 4) as f32 * 340.))
                        .top(px(10. + (i / 4) as f32 * 150.))
                        .w(px(330.))
                        .h(px(H));
                    for b in 0..BANDS {
                        let t = b as f32 / (BANDS - 1) as f32;
                        let l = 1.0 - 0.28 * t;
                        clock = clock.child(
                            div().absolute().top(px(b as f32 * band_h)).left_0().w_full().h(px(band_h)).overflow_hidden().child(
                                div()
                                    .absolute()
                                    .top(px(-(b as f32) * band_h))
                                    .left_0()
                                    .text_size(px(H))
                                    .line_height(px(H))
                                    .font_family("Hanken Grotesk")
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(hsla(0., 0., l, 1.))
                                    .child("14:32"),
                            ),
                        );
                    }
                    root = root.child(clock);
                }
            }
            "grain" => {
                for i in 0..*n {
                    for (x, y) in (0..11).flat_map(|x| (0..7).map(move |y| (x, y))) {
                        root = root.child(
                            img(tile()).absolute().left(px(x as f32 * 128. + i as f32 * 0.0)).top(px(y as f32 * 128.)).w(px(128.)).h(px(128.)),
                        );
                    }
                }
            }
            "grainone" => {
                for _ in 0..*n {
                    root = root.child(img(full()).absolute().top_0().left_0().w(px(1400.)).h(px(800.)).object_fit(ObjectFit::Fill));
                }
            }
            _ => {}
        }
    }
    root.into_any_element()
}
