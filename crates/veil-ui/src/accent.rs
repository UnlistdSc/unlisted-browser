//! "Accent from wallpaper" (Nero): the dominant colour of the wallpaper, made readable as an
//! accent on black. The extraction is a pure function of the pixels (`from_pixels`); the picture
//! is read once per file and the answer cached (`for_picture`).
//!
//! Built-in wallpapers do not go through this: their accents are the prototype's
//! (`NtpBackground::accent_hint`).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use veil_core::settings::{AccentMode, AccentPreset, NtpBackground, Settings};

/// The lightest page colour an accent may sit on in Dark: Moss' surface (`#21322B`, the hardest of
/// the tones). Contrast against it is what the result is checked with.
const VOID: [f32; 3] = [0x21 as f32 / 255.0, 0x32 as f32 / 255.0, 0x2B as f32 / 255.0];
/// Minimum contrast of the accent against the void (WCAG AA for text).
pub(crate) const MIN_CONTRAST: f32 = 4.5;
/// Hue buckets.
const BINS: usize = 36;
/// Pixels with less saturation or brightness do not vote (greys, near-black).
const MIN_SAT: f32 = 0.22;
const MIN_VAL: f32 = 0.18;

fn lin(c: f32) -> f32 {
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

/// WCAG relative luminance of an sRGB colour (0..1 channels).
pub(crate) fn luminance(c: [f32; 3]) -> f32 {
    0.2126 * lin(c[0]) + 0.7152 * lin(c[1]) + 0.0722 * lin(c[2])
}

/// WCAG contrast ratio of `c` on the void.
pub(crate) fn contrast_on_void(c: [f32; 3]) -> f32 {
    (luminance(c) + 0.05) / (luminance(VOID) + 0.05)
}

fn to_hsv(c: [f32; 3]) -> (f32, f32, f32) {
    let max = c[0].max(c[1]).max(c[2]);
    let min = c[0].min(c[1]).min(c[2]);
    let d = max - min;
    let h = if d <= 1e-6 {
        0.0
    } else if max == c[0] {
        ((c[1] - c[2]) / d).rem_euclid(6.0)
    } else if max == c[1] {
        (c[2] - c[0]) / d + 2.0
    } else {
        (c[0] - c[1]) / d + 4.0
    } / 6.0;
    (h, if max <= 0.0 { 0.0 } else { d / max }, max)
}

fn from_hsv(h: f32, s: f32, v: f32) -> [f32; 3] {
    let h6 = h.rem_euclid(1.0) * 6.0;
    let i = h6.floor();
    let f = h6 - i;
    let (p, q, t) = (v * (1.0 - s), v * (1.0 - s * f), v * (1.0 - s * (1.0 - f)));
    match i as u32 % 6 {
        0 => [v, t, p],
        1 => [q, v, p],
        2 => [p, v, t],
        3 => [p, q, v],
        4 => [t, p, v],
        _ => [v, p, q],
    }
}

/// Makes a colour usable as an accent on black: saturation at least 0.5, brightness raised until
/// the contrast against the void reaches `MIN_CONTRAST`.
pub(crate) fn readable(c: [f32; 3]) -> [f32; 3] {
    let (h, s, mut v) = to_hsv(c);
    let mut s = s.clamp(0.5, 0.95);
    v = v.max(0.78);
    let mut out = from_hsv(h, s, v);
    while contrast_on_void(out) < MIN_CONTRAST && v < 1.0 {
        v = (v + 0.02).min(1.0);
        out = from_hsv(h, s, v);
    }
    // Pure blues and reds stay dark at full brightness: lighten them towards white.
    while contrast_on_void(out) < MIN_CONTRAST && s > 0.0 {
        s = (s - 0.02).max(0.0);
        out = from_hsv(h, s, v);
    }
    out
}

/// `#rrggbb`.
pub(crate) fn hex(c: [f32; 3]) -> String {
    let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{:02x}{:02x}{:02x}", b(c[0]), b(c[1]), b(c[2]))
}

/// The dominant colour of RGB (0..1) pixels as a readable accent, or `None` when the picture has
/// no colour to speak of (greys, black and white). Pixels vote for their hue with their
/// saturation times brightness, so a small vivid object beats a large dull area; the winning hue
/// (with its two neighbours, to survive bucket edges) is averaged.
pub(crate) fn from_pixels(px: &[[f32; 3]]) -> Option<[f32; 3]> {
    let mut weight = [0.0f64; BINS];
    let mut sum = [[0.0f64; 3]; BINS];
    for &c in px {
        let (h, s, v) = to_hsv(c);
        if s < MIN_SAT || v < MIN_VAL {
            continue;
        }
        let w = f64::from(s * v);
        let bin = ((h * BINS as f32) as usize).min(BINS - 1);
        weight[bin] += w;
        for k in 0..3 {
            sum[bin][k] += f64::from(c[k]) * w;
        }
    }
    let score = |b: usize| weight[b] + 0.5 * (weight[(b + 1) % BINS] + weight[(b + BINS - 1) % BINS]);
    let best = (0..BINS).max_by(|&a, &b| score(a).total_cmp(&score(b)))?;
    // Colour needs some weight: at least 0.4 % of the pixels fully saturated and bright.
    if score(best) < px.len() as f64 * 0.004 {
        return None;
    }
    let mut acc = [0.0f64; 3];
    let mut w = 0.0;
    for b in [(best + BINS - 1) % BINS, best, (best + 1) % BINS] {
        for k in 0..3 {
            acc[k] += sum[b][k];
        }
        w += weight[b];
    }
    if w <= 0.0 {
        return None;
    }
    Some(readable([(acc[0] / w) as f32, (acc[1] / w) as f32, (acc[2] / w) as f32]))
}

/// The accent of a picture file, `#rrggbb`: read once (downscaled) and cached for the file
/// (path and modification time). `None` when the file cannot be read or has no colour.
pub(crate) fn for_picture(path: &Path) -> Option<String> {
    type Cache = Mutex<HashMap<(PathBuf, u64), Option<String>>>;
    static CACHE: OnceLock<Cache> = OnceLock::new();
    let stamp = std::fs::metadata(path).ok()?.modified().ok().and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
    let key = (path.to_path_buf(), stamp);
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(v) = cache.lock().ok()?.get(&key) {
        return v.clone();
    }
    let value = crate::backgrounds::sample_picture(path, 96, 54).and_then(|px| from_pixels(&px)).map(hex);
    if let Ok(mut c) = cache.lock() {
        if c.len() > 16 {
            c.clear();
        }
        c.insert(key, value.clone());
    }
    value
}

/// The accent colour `#rrggbb` the Nero look uses now: the preset, the custom colour, or for
/// "from wallpaper" the wallpaper's (built-in hint, or extracted from the user's picture, the default
/// while there is none). Reads the picture on the calling thread the first time (about 20 ms
/// for the 96 x 54 sample of an already downscaled copy), then answers from the cache.
pub(crate) fn effective_hex(s: &Settings) -> String {
    let online = (s.new_tab.background == NtpBackground::Online).then(crate::online_photos::current).flatten();
    if s.photo_colors()
        && let Some(p) = online
    {
        return p.accent.hex().to_owned();
    }
    if let Some(h) = s.nero_accent_hex() {
        return h;
    }
    debug_assert!(s.nero.accent_mode == AccentMode::FromWallpaper);
    if let Some(p) = online {
        return p.accent.hex().to_owned();
    }
    if s.new_tab.background == NtpBackground::PhotoDaily {
        return crate::backgrounds::photo_of_day(s.nero.mode).accent.hex().to_owned();
    }
    if s.new_tab.background == NtpBackground::Custom
        && !s.new_tab.custom_background.trim().is_empty()
        && let Some(h) = for_picture(Path::new(s.new_tab.custom_background.trim()))
    {
        return h;
    }
    AccentPreset::default().hex().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backgrounds;

    fn solid(c: [f32; 3], n: usize) -> Vec<[f32; 3]> {
        vec![c; n]
    }

    #[test]
    fn readable_colours_pass_aa_on_the_void() {
        for c in [[0.0, 0.0, 0.5], [0.3, 0.0, 0.0], [0.1, 0.2, 0.9], [0.2, 0.2, 0.2], [1.0, 0.0, 0.0]] {
            let r = readable(c);
            assert!(contrast_on_void(r) >= MIN_CONTRAST, "{c:?} -> {r:?}");
        }
        for p in AccentPreset::ALL {
            let h = p.hex();
            let c = [1, 3, 5].map(|i| u8::from_str_radix(&h[i..i + 2], 16).unwrap() as f32 / 255.0);
            assert!(contrast_on_void(c) >= MIN_CONTRAST, "{h}");
        }
    }

    #[test]
    fn synthetic_images() {
        // A dull blue: the hue is kept and the result is readable.
        let blue = from_pixels(&solid([0.1, 0.15, 0.4], 1000)).unwrap();
        let (h, s, _) = to_hsv(blue);
        assert!((0.55..0.72).contains(&h) && s >= 0.5 && contrast_on_void(blue) >= MIN_CONTRAST, "{blue:?}");
        // Greys and black have no accent.
        assert!(from_pixels(&solid([0.5, 0.5, 0.5], 1000)).is_none());
        assert!(from_pixels(&solid([0.02, 0.02, 0.03], 1000)).is_none());
        assert!(from_pixels(&[]).is_none());
        // A small vivid red object on a big dull green field: saturation x brightness wins.
        let mut px = solid([0.12, 0.2, 0.12], 900);
        px.extend(solid([0.95, 0.1, 0.1], 100));
        let c = from_pixels(&px).unwrap();
        let (h, _, _) = to_hsv(c);
        assert!(!(0.05..0.95).contains(&h), "{c:?}");
        // A dark scene with an orange glow.
        let mut px = solid([0.01, 0.01, 0.01], 900);
        px.extend(solid([1.0, 0.45, 0.1], 60));
        let (h, _, _) = to_hsv(from_pixels(&px).unwrap());
        assert!((0.03..0.12).contains(&h));
    }

    #[test]
    fn built_in_wallpapers() {
        let bg = [0.02, 0.02, 0.025];
        // Dune is orange.
        let dune = backgrounds::pixels(backgrounds::Style::Dune, bg, 0.0, true, 160, 100);
        let c = from_pixels(&dune).expect("dune has colour");
        let (h, _, _) = to_hsv(c);
        assert!((0.0..0.1).contains(&h) && contrast_on_void(c) >= MIN_CONTRAST, "{c:?}");
        // Nero and Silk are neutral greys: no accent (their hints, sage and pearl, apply).
        for style in [backgrounds::Style::Nero, backgrounds::Style::Silk] {
            let px = backgrounds::pixels(style, bg, 0.0, true, 96, 60);
            assert!(from_pixels(&px).is_none(), "{style:?}");
        }
        // The old generated Eclipse follows the hue it is given: an amber one gives amber.
        let ec = backgrounds::pixels(backgrounds::Style::Eclipse, bg, 0.11, true, 160, 100);
        if let Some(c) = from_pixels(&ec) {
            assert!(contrast_on_void(c) >= MIN_CONTRAST);
        }
    }

    #[test]
    fn effective_accent_follows_the_mode() {
        let mut s = Settings::default();
        assert_eq!(effective_hex(&s), "#80a7ea");
        s.nero.accent_mode = AccentMode::FromWallpaper;
        s.new_tab.background = NtpBackground::Dune;
        assert_eq!(effective_hex(&s), "#ee8a72");
        s.new_tab.background = NtpBackground::Custom;
        s.new_tab.custom_background = "Z:/missing.png".into();
        assert_eq!(effective_hex(&s), "#80a7ea");
    }
}
