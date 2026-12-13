//! Monogram favicons (redesign PRD phase 4, signature touch 3): a site without a favicon shows
//! the initial of its domain in the title face, on a colour derived from a hash of the domain,
//! so the same site always looks the same. No generic globe.

use gpui::{Hsla, hsla};

/// The domain a monogram stands for: the URL's host without `www.`, lower case. Empty for
/// URLs without a host.
pub(crate) fn domain(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = host.rsplit('@').next().unwrap_or("");
    let host = host.split(':').next().unwrap_or("");
    host.trim_start_matches("www.").to_ascii_lowercase()
}

/// The letter shown: the domain's first alphanumeric character, else the title's, else a dot.
pub(crate) fn letter(url: &str, title: &str) -> String {
    domain(url)
        .chars()
        .find(|c| c.is_alphanumeric())
        .or_else(|| title.chars().find(|c| c.is_alphanumeric()))
        .map(|c| c.to_uppercase().collect())
        .unwrap_or_else(|| "\u{00B7}".to_owned())
}

/// FNV-1a: stable across runs and platforms (never `std`'s randomised hasher).
fn fnv1a(s: &str) -> u32 {
    s.bytes().fold(0x811C_9DC5_u32, |h, b| (h ^ u32::from(b)).wrapping_mul(0x0100_0193))
}

/// Background of `domain`'s monogram: a hue from the hash, a muted saturation, and the lightest
/// lightness at which white text keeps 4.5:1.
pub(crate) fn tone(domain: &str) -> Hsla {
    let h = fnv1a(domain);
    let hue = (h % 360) as f32 / 360.0;
    let sat = 0.30 + ((h >> 9) % 16) as f32 / 100.0;
    let mut l = 0.56_f32;
    while l > 0.2 && contrast_with_white(hsla(hue, sat, l, 1.0)) < 4.5 {
        l -= 0.01;
    }
    hsla(hue, sat, l, 1.0)
}

fn luminance(c: Hsla) -> f32 {
    let rgb = c.to_rgb();
    let lin = |v: f32| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
    0.2126 * lin(rgb.r) + 0.7152 * lin(rgb.g) + 0.0722 * lin(rgb.b)
}

fn contrast_with_white(c: Hsla) -> f32 {
    1.05 / (luminance(c) + 0.05)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_site_same_monogram_and_readable() {
        assert_eq!(domain("https://www.Example.com:8080/a?b"), "example.com");
        assert_eq!(domain("file:///C:/x.html"), "");
        assert_eq!(letter("https://news.ycombinator.com/", "Hacker News"), "N");
        assert_eq!(letter("file:///C:/x.html", "plain"), "P");
        assert_eq!(tone("example.com"), tone("example.com"));
        assert_ne!(tone("example.com"), tone("example.org"));
        // White letters stay readable on every colour a domain can get.
        for i in 0..2000 {
            let d = format!("site{i}.test");
            assert!(contrast_with_white(tone(&d)) >= 4.5, "{d}");
        }
    }
}
