//! The Nero wallpapers, ported from the HTML prototype's generators (
//! `genWall`): Nero (a soft light from above), Dune (lit dune ridges at dusk) and Silk (folded
//! cloth). They are drawn on the page's own tone (`base`, D-046): the shapes and their light are
//! the prototype's, the ground is never blacker than the window around it. Every function is a pure
//! function of its inputs; the prototype's 1440 x 900 canvas is the reference for the shapes.

const REF_W: f32 = 1440.0;
const REF_H: f32 = 900.0;

type Rgb = [f32; 3];

fn rgb(r: f32, g: f32, b: f32) -> Rgb {
    [r / 255.0, g / 255.0, b / 255.0]
}

/// `c` made lighter or darker by the factor `k`.
fn tone(c: Rgb, k: f32) -> Rgb {
    [c[0] * k, c[1] * k, c[2] * k]
}

/// `colour` over `under` with alpha `a`.
fn over(under: Rgb, c: Rgb, a: f32) -> Rgb {
    let a = a.clamp(0.0, 1.0);
    [under[0] + (c[0] - under[0]) * a, under[1] + (c[1] - under[1]) * a, under[2] + (c[2] - under[2]) * a]
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// A gradient's colour stops: (position 0..1, colour, alpha); linear between stops, clamped.
fn stops(s: &[(f32, Rgb, f32)], t: f32) -> (Rgb, f32) {
    let t = t.clamp(0.0, 1.0);
    for w in s.windows(2) {
        let (a, b) = (w[0], w[1]);
        if t <= b.0 {
            let k = if b.0 > a.0 { (t - a.0) / (b.0 - a.0) } else { 0.0 };
            return ([lerp(a.1[0], b.1[0], k), lerp(a.1[1], b.1[1], k), lerp(a.1[2], b.1[2], k)], lerp(a.2, b.2, k));
        }
    }
    let l = s[s.len() - 1];
    (l.1, l.2)
}

/// Canvas `createRadialGradient(cx, cy, r0, cx, cy, r1)` position of a point.
fn radial_t(x: f32, y: f32, cx: f32, cy: f32, r0: f32, r1: f32) -> f32 {
    (((x - cx).powi(2) + (y - cy).powi(2)).sqrt() - r0) / (r1 - r0)
}

/// Nero: the tone alone with a soft light falling from above the middle.
pub(super) fn nero_wall(base: Rgb, w: u32, h: u32) -> Vec<Rgb> {
    let g = [(0.0, [1.0; 3], 0.16), (0.55, [1.0; 3], 0.045), (1.0, [1.0; 3], 0.0)];
    let mut out = Vec::with_capacity((w * h) as usize);
    for yi in 0..h {
        for xi in 0..w {
            let (x, y) = ((xi as f32 + 0.5) / w as f32 * REF_W, (yi as f32 + 0.5) / h as f32 * REF_H);
            let (c, a) = stops(&g, radial_t(x, y, REF_W / 2.0, -REF_H * 0.25, 10.0, REF_H * 1.15));
            out.push(over(base, c, a));
        }
    }
    out
}

/// The five dune ridges' height at reference x: (base, amplitude, phase) per layer.
fn dune_y(k: usize, x: f32) -> f32 {
    let base = REF_H * (0.56 + 0.085 * k as f32);
    let amp = 22.0 + k as f32 * 14.0;
    let ph = k as f32 * 1.7;
    base + amp * ((x * 0.0042 + ph).sin() * 0.62 + (x * 0.0107 + ph * 2.1).sin() * 0.28 + (x * 0.023 + ph).sin() * 0.08)
}

/// Dune: a dusk sky with a low glow and five lit ridges.
pub(super) fn dune_wall(base: Rgb, w: u32, h: u32) -> Vec<Rgb> {
    let warm = rgb(224.0, 132.0, 92.0);
    let sky = [(0.0, tone(base, 0.92), 1.0), (0.7, over(tone(base, 1.12), warm, 0.10), 1.0), (1.0, over(tone(base, 1.25), warm, 0.26), 1.0)];
    let haze = [(0.0, rgb(255.0, 140.0, 70.0), 0.34), (0.25, rgb(255.0, 110.0, 50.0), 0.10), (0.6, rgb(255.0, 100.0, 50.0), 0.03), (1.0, rgb(255.0, 100.0, 50.0), 0.0)];
    // The far ridge keeps some of the dusk; each nearer one is a step deeper.
    let fills = [over(tone(base, 1.14), warm, 0.14), over(tone(base, 1.0), warm, 0.08), over(tone(base, 0.88), warm, 0.04), tone(base, 0.77), tone(base, 0.66)];
    let sx = REF_W / w as f32;
    let sy = REF_H / h as f32;
    // Ridge heights per column, in output pixels.
    let ridge: Vec<Vec<f32>> = (0..5).map(|k| (0..w).map(|xi| dune_y(k, (xi as f32 + 0.5) * sx) / sy).collect()).collect();
    let stroke = rgb(255.0, 170.0, 110.0);
    let mut out = Vec::with_capacity((w * h) as usize);
    for yi in 0..h {
        let py = yi as f32 + 0.5;
        for xi in 0..w {
            let (x, y) = ((xi as f32 + 0.5) * sx, py * sy);
            let (sc, _) = stops(&sky, y / (REF_H * 0.62));
            let mut c = sc;
            let (hc, ha) = stops(&haze, radial_t(x, y, REF_W * 0.16, REF_H * 0.55, 10.0, REF_W * 0.7));
            c = over(c, hc, ha);
            let u = xi as f32 / w as f32;
            for k in 0..5 {
                let ry = ridge[k][xi as usize];
                if py >= ry {
                    c = fills[k];
                }
                // Rim light: a 1.2 px line fading to the right, with a soft glow (blur 10).
                let la = if u < 0.5 {
                    lerp(0.85 - k as f32 * 0.12, 0.28 - k as f32 * 0.04, u / 0.5)
                } else {
                    lerp(0.28 - k as f32 * 0.04, 0.0, (u - 0.5) / 0.5)
                };
                let d = py - ry;
                let core = (-(d / 0.9).powi(2)).exp() * la;
                let glow = (-(d / 5.0).powi(2)).exp() * 0.5 * la * 0.5;
                c = over(c, rgb(255.0, 120.0, 60.0), glow);
                c = over(c, stroke, core);
            }
            out.push(c);
        }
    }
    out
}

/// Silk: a folded cloth lit from the upper left (height field, normals, diffuse and specular).
pub(super) fn silk_wall(base: Rgb, w: u32, h: u32) -> Vec<Rgb> {
    let ground = tone(base, 0.8);
    let th = -0.52f32;
    let (ct, st) = (th.cos(), th.sin());
    let hf = |x: f32, y: f32| -> f32 {
        let u = x * ct + y * st;
        let v = -x * st + y * ct;
        0.9 * (u * 5.2 + 1.3 * (v * 1.7 + 0.4).sin() + 0.5 * (v * 3.1).sin()).sin()
            + 0.35 * (u * 11.0 + 2.2 * (v * 1.3 + 2.0).sin()).sin()
            + 0.12 * (u * 23.0 + v * 2.0).sin()
    };
    let norm = |v: [f32; 3]| {
        let n = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        [v[0] / n, v[1] / n, v[2] / n]
    };
    let l = norm([-0.35, -0.85, 0.4]);
    let hh = norm([l[0], l[1], l[2] + 1.0]);
    let e = 0.0015f32;
    let mut out = Vec::with_capacity((w * h) as usize);
    for yi in 0..h {
        for xi in 0..w {
            let (u, v) = ((xi as f32 + 0.5) / w as f32, (yi as f32 + 0.5) / h as f32);
            let (x, y) = (u * 1.6, v);
            let dx = (hf(x + e, y) - hf(x - e, y)) / (2.0 * e);
            let dy = (hf(x, y + e) - hf(x, y - e)) / (2.0 * e);
            let n = norm([-dx * 0.045, -dy * 0.045, 1.0]);
            let dif = (n[0] * l[0] + n[1] * l[1] + n[2] * l[2]).max(0.0);
            let spec = (n[0] * hh[0] + n[1] * hh[1] + n[2] * hh[2]).max(0.0).powi(14);
            let (vx, vy) = (u - 0.42, v - 0.1);
            let vig = (1.05 - (vx * vx * 1.6 + vy * vy * 1.4)).clamp(0.0, 1.0);
            let s = (0.015 + 0.55 * dif * dif * dif + 0.55 * spec) * vig;
            out.push(screen(ground, rgb(240.0, 236.0, 232.0), s));
        }
    }
    out
}

/// Eclipse: a huge deep disk whose upper edge glows (a thin hot rim fading to the sides, a
/// warm atmosphere above it). The prototype's default wallpaper.
pub(super) fn eclipse_wall(base: Rgb, w: u32, h: u32) -> Vec<Rgb> {
    let glow = [
        (0.0, rgb(255.0, 214.0, 170.0), 0.0),
        (0.06, rgb(255.0, 214.0, 170.0), 0.42),
        (0.1, rgb(255.0, 170.0, 110.0), 0.16),
        (0.3, rgb(255.0, 130.0, 70.0), 0.045),
        (1.0, rgb(255.0, 130.0, 70.0), 0.0),
    ];
    let disk = [(0.0, tone(base, 0.82), 1.0), (1.0, tone(base, 0.58), 1.0)];
    let rim = [(0.0, rgb(255.0, 230.0, 200.0), 0.0), (0.5, rgb(255.0, 240.0, 220.0), 0.95), (1.0, rgb(255.0, 230.0, 200.0), 0.0)];
    let big_r = REF_W * 0.98;
    let (cx, cy) = (REF_W * 0.5, REF_H * 0.80 + big_r);
    let s = REF_W / w as f32; // reference pixels per pixel
    let mut out = Vec::with_capacity((w * h) as usize);
    for yi in 0..h {
        for xi in 0..w {
            let (x, y) = ((xi as f32 + 0.5) * s, (yi as f32 + 0.5) * REF_H / h as f32);
            let dist = ((x - cx).powi(2) + (y - cy).powi(2)).sqrt();
            let mut c = base;
            let (gc, ga) = stops(&glow, (dist - big_r * 0.96) / (big_r * 1.5 - big_r * 0.96));
            c = over(c, gc, ga);
            let d = (dist - big_r) / s; // signed distance to the edge in pixels (outside > 0)
            if d < 0.0 {
                c = stops(&disk, (y - (cy - big_r)) / 220.0).0;
            }
            if y < cy {
                let (_, ra) = stops(&rim, (x - (cx - big_r * 0.7)) / (big_r * 1.4));
                // The 1.4 px line, and the shadow blur 18 (sigma 9) of the stroke.
                let core = (-(d / 0.7).powi(2)).exp() * ra;
                let halo = (-(d / 9.0).powi(2) * 0.5).exp() * 0.9 * ra * 0.056;
                c = over(c, rgb(255.0, 190.0, 130.0), halo);
                c = over(c, rgb(255.0, 240.0, 220.0), core);
            }
            out.push(c);
        }
    }
    out
}

/// Contour: iso-lines of a smooth field on the tone, every fifth one stronger, fading out
/// towards the edges (a topographic map).
pub(super) fn contour_wall(base: Rgb, w: u32, h: u32) -> Vec<Rgb> {
    let field = |x: f32, y: f32| -> f32 {
        (x * 0.0042 + (y * 0.003).sin() * 1.6).sin()
            + (y * 0.0051 - x * 0.0013).cos() * 0.9
            + ((x + y) * 0.0021 + 1.3).sin() * 0.7
            + (-((x - REF_W * 0.62).powi(2) + (y - REF_H * 0.58).powi(2)) / 90000.0).exp() * 1.4
    };
    let s = REF_W / w as f32;
    let vignette = [(0.0, base, 0.0), (1.0, base, 0.92)];
    let line = rgb(232.0, 232.0, 238.0);
    let mut out = Vec::with_capacity((w * h) as usize);
    for yi in 0..h {
        for xi in 0..w {
            let (x, y) = ((xi as f32 + 0.5) * s, (yi as f32 + 0.5) * REF_H / h as f32);
            let v = field(x, y);
            let e = 1.0;
            let gx = (field(x + e, y) - field(x - e, y)) / (2.0 * e);
            let gy = (field(x, y + e) - field(x, y - e)) / (2.0 * e);
            // Gradient per output pixel.
            let g = ((gx * gx + gy * gy).sqrt() * s).max(1e-5);
            let idx = (v + 2.4) / 0.2;
            let lvl = idx.round().clamp(0.0, 25.0);
            let d_px = (idx - lvl).abs() * 0.2 / g;
            let major = lvl as i32 % 5 == 0;
            let (width, alpha) = if major { (1.1, 0.30) } else { (0.9, 0.15) };
            let cov = (width * 0.5 + 0.5 - d_px).clamp(0.0, 1.0);
            let mut c = over(base, line, cov * alpha);
            let t = radial_t(x, y, REF_W / 2.0, REF_H * 0.4, REF_H * 0.2, REF_H * 1.0);
            let (vc, va) = stops(&vignette, t);
            c = over(c, vc, va);
            out.push(c);
        }
    }
    out
}

// ---- Ambient (the site's background, unlistd.xyz `.ambient`) -----------------------------------

/// `hsl(h s l)` with h in turns (0..1).
fn hsl_turns(h: f32, s: f32, l: f32) -> Rgb {
    let h6 = h.rem_euclid(1.0) * 6.0;
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - (h6 % 2.0 - 1.0).abs());
    let (r, g, b) = match h6 as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c / 2.0;
    [r + m, g + m, b + m]
}

/// Hue (turns) and saturation of a colour.
fn hue_sat(c: Rgb) -> (f32, f32) {
    let (max, min) = (c[0].max(c[1]).max(c[2]), c[0].min(c[1]).min(c[2]));
    let d = max - min;
    if d < 1e-5 {
        return (0.0, 0.0);
    }
    let l = (max + min) / 2.0;
    let s = d / (1.0 - (2.0 * l - 1.0).abs()).max(1e-5);
    let h = if max == c[0] {
        ((c[1] - c[2]) / d).rem_euclid(6.0)
    } else if max == c[1] {
        (c[2] - c[0]) / d + 2.0
    } else {
        (c[0] - c[1]) / d + 4.0
    };
    (h / 6.0, s)
}

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// CSS `screen` of `c` at alpha `a` over `under`.
fn screen(under: Rgb, c: Rgb, a: f32) -> Rgb {
    let s = |u: f32, v: f32| u + v * a - u * v * a;
    [s(under[0], c[0]), s(under[1], c[1]), s(under[2], c[2])]
}

/// Bayer 4 x 4 thresholds (the site's halftone).
const BAYER: [f32; 16] = [0.0, 8.0, 2.0, 10.0, 12.0, 4.0, 14.0, 6.0, 3.0, 11.0, 1.0, 9.0, 15.0, 7.0, 13.0, 5.0];

/// Ambient: the page colour `bg` under four soft colour clouds (the accent hue `th` and the
/// neutrals' hue around it), a vignette that keeps the middle calm, light from the top edge in the
/// accent, and a still halftone of round dots, busier towards the sides and clear under the clock
/// band. The site animates the clouds and the dots; here it is one still picture (no idle repaint).
pub(super) fn ambient_wall(bg: Rgb, th: f32, w: u32, h: u32) -> Vec<Rgb> {
    // The neutrals' hue: the page colour's own when it has one (navy: 218), else the accent's.
    let (bh, bs) = hue_sat(bg);
    let nh = if bs > 0.08 { bh } else { th };
    let deg = |d: f32| d / 360.0;
    // (centre u, v, radius u, v, colour, alpha) in the clouds' box (the page grown by 14 % each side).
    let clouds = [
        (0.08, 0.86, 0.30, 0.36, hsl_turns(nh - deg(14.0), 0.50, 0.30), 0.22),
        (0.62, 0.12, 0.34, 0.40, hsl_turns(nh, 0.64, 0.42), 0.22),
        (0.82, 0.72, 0.44, 0.52, hsl_turns(nh + deg(24.0), 0.58, 0.32), 0.34),
        (0.20, 0.28, 0.38, 0.46, hsl_turns(th, 0.62, 0.38), 0.32),
    ];
    let glow_top = hsl_turns(th, 0.70, 0.52);
    let glow_corner = hsl_turns(th, 0.68, 0.42);
    let ink = hsl_turns(nh, 0.30, 0.62);
    let aspect = w as f32 / h.max(1) as f32;

    // The dot field, once per cell: domain-warped noise, calm in the middle and clear at the
    // top and bottom (the site's FIELD pass at time 0).
    let cell = ((w as f32 / 1280.0) * 6.0).round().max(4.0) as u32;
    let (cols, rows) = (w.div_ceil(cell), h.div_ceil(cell));
    let mut field = vec![0.0f32; (cols * rows) as usize];
    for cy in 0..rows {
        for cx in 0..cols {
            let (px, py) = ((cx * cell) as f32 + cell as f32 / 2.0, (cy * cell) as f32 + cell as f32 / 2.0);
            let (ux, uy) = ((px - 0.5 * w as f32) / h as f32, (py - 0.5 * h as f32) / h as f32);
            let (qx, qy) = (ux * 1.35, uy * 1.35);
            let wx = super::fbm(qx, qy, 7, 4) * 1.2;
            let wy = super::fbm(qx + 4.1, qy, 11, 4) * 1.2;
            // Value noise spreads less than the site's simplex noise: scaled up to the same range.
            let f = super::fbm(qx + 1.6 * wx, qy + 1.6 * wy, 23, 4) * 1.6;
            let mut v = smoothstep(-0.28, 0.6, f);
            v *= v;
            let side = ((ux * 0.8).powi(2) + (uy * 1.15).powi(2)).sqrt();
            v *= lerp(0.3, 1.0, smoothstep(0.18, 0.66, side));
            v *= smoothstep(0.5, 0.32, uy.abs());
            field[(cy * cols + cx) as usize] = v.clamp(0.0, 1.0);
        }
    }

    let mut out = Vec::with_capacity((w * h) as usize);
    for yi in 0..h {
        for xi in 0..w {
            let (u, v) = ((xi as f32 + 0.5) / w as f32, (yi as f32 + 0.5) / h as f32);
            let mut c = bg;
            // Clouds (the bottom layer first), slightly grown as the site's drift holds them.
            let (bu, bv) = ((u + 0.14) / 1.28, (v + 0.14) / 1.28);
            for &(cx, cy, rx, ry, col, a) in &clouds {
                let d = (((bu - cx) / (rx * 1.09)).powi(2) + ((bv - cy) / (ry * 1.09)).powi(2)).sqrt();
                // `transparent 70%`, softened like the site's 40 px blur.
                let k = 1.0 - smoothstep(0.0, 0.78, d);
                c = over(c, col, a * k);
            }
            // A touch more colour (the site's `saturate(1.2)`).
            let l = (c[0] + c[1] + c[2]) / 3.0;
            c = [l + (c[0] - l) * 1.2, l + (c[1] - l) * 1.2, l + (c[2] - l) * 1.2];
            // Shade: the page colour over everything, lighter in the middle.
            let d = (((u - 0.5) / 0.8525).powi(2) + ((v - 0.42) / 0.716).powi(2)).sqrt();
            let shade = if d < 0.1 {
                0.5
            } else if d < 0.75 {
                lerp(0.5, 0.8, (d - 0.1) / 0.65)
            } else {
                lerp(0.8, 0.94, ((d - 0.75) / 0.25).min(1.0))
            };
            c = over(c, bg, shade);
            // Light from the top edge and a little from the bottom right corner.
            let dt = (((u - 0.5) / 0.6).powi(2) + ((v + 0.04) / 0.38).powi(2)).sqrt();
            c = screen(c, glow_top, 0.2 * (1.0 - smoothstep(0.0, 0.7, dt)));
            let dc = (((u - 1.02) / 0.45).powi(2) + ((v - 1.04) / 0.45 * aspect.min(2.0) / 1.6).powi(2)).sqrt();
            c = screen(c, glow_corner, 0.12 * (1.0 - smoothstep(0.0, 0.7, dc)));
            // The halftone dot of this cell.
            let (cx, cy) = (xi / cell, yi / cell);
            let f = field[(cy * cols + cx) as usize];
            let th_b = (BAYER[((cy % 4) * 4 + cx % 4) as usize] + 0.5) / 16.0;
            if f >= th_b {
                let rad = lerp(0.15, 0.25, f);
                let (fx, fy) = ((xi % cell) as f32 + 0.5, (yi % cell) as f32 + 0.5);
                let dd = (((fx / cell as f32) - 0.5).powi(2) + ((fy / cell as f32) - 0.5).powi(2)).sqrt();
                let a = 1.0 - smoothstep(rad - 1.2 / cell as f32, rad, dd);
                if a > 0.0 {
                    let alpha = a * lerp(0.28, 0.75, (f - th_b).clamp(0.0, 1.0)) * 0.9;
                    c = screen(c, ink, alpha);
                }
            }
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Navy's page colour.
    const BASE: Rgb = [0.129, 0.157, 0.204];

    #[test]
    fn eclipse_has_a_lit_rim_on_the_tone() {
        let (w, h) = (144, 90);
        let px = eclipse_wall(BASE, w, h);
        let lum = |i: usize| px[i][0] + px[i][1] + px[i][2];
        // The brightest pixel sits on the arc (centre column, about 80 % down), the top is the tone.
        let col = (w / 2) as usize;
        let best = (0..h as usize).max_by(|&a, &b| lum(a * w as usize + col).total_cmp(&lum(b * w as usize + col))).unwrap();
        assert!((60..85).contains(&best), "{best}");
        assert!((lum(col) - (BASE[0] + BASE[1] + BASE[2])).abs() < 0.05, "{}", lum(col));
        assert!(lum(best * w as usize + col) > 1.0);
    }

    #[test]
    fn contour_lines_stand_out_of_the_page() {
        let px = contour_wall(BASE, 144, 90);
        let max = px.iter().map(|p| p[0]).fold(0.0f32, f32::max);
        let mean = px.iter().map(|p| p[0]).sum::<f32>() / px.len() as f32;
        assert!(max > BASE[0] + 0.1 && mean < BASE[0] + 0.05, "{max} {mean}");
    }

    fn mean(px: &[Rgb]) -> f32 {
        px.iter().map(|p| p[0] + p[1] + p[2]).sum::<f32>() / (3.0 * px.len() as f32)
    }

    #[test]
    fn nero_is_the_tone_and_lighter_at_the_top() {
        let (w, h) = (96, 60);
        let px = nero_wall(BASE, w, h);
        assert_eq!(px.len(), (w * h) as usize);
        let top = mean(&px[(w / 2) as usize..(w / 2 + 1) as usize]);
        let bottom = mean(&px[((h - 1) * w + w / 2) as usize..((h - 1) * w + w / 2 + 1) as usize]);
        assert!(top > bottom && top < 0.32 && bottom >= mean(&[BASE]) - 0.01, "{top} {bottom}");
    }

    #[test]
    fn dune_has_lit_ridges_and_a_dark_foot() {
        let (w, h) = (144, 90);
        let px = dune_wall(BASE, w, h);
        let bottom = mean(&px[((h - 1) * w) as usize..(h * w) as usize]);
        let band = mean(&px[(55 * w) as usize..(75 * w) as usize]);
        // Deeper than the page, but never black.
        assert!((0.08..0.14).contains(&bottom), "{bottom}");
        assert!(band > bottom, "{band} {bottom}");
    }

    #[test]
    fn silk_is_the_tone_with_highlights() {
        let px = silk_wall(BASE, 96, 60);
        let max = px.iter().map(|p| p[0]).fold(0.0f32, f32::max);
        // As in the prototype: a dark cloth whose folds catch a little light.
        assert!(mean(&px) < 0.28 && max > 0.2, "{} {max}", mean(&px));
        assert!(px.iter().all(|p| p.iter().all(|v| (0.0..=1.0).contains(v))));
    }
}
