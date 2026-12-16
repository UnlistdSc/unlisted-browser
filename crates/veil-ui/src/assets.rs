//! Embedded UI assets: the typefaces (Inter, the interface's face since D-026; Hanken Grotesk,
//! IBM Plex Mono and Geist for themes that pick them), the paper texture and the Phosphor icon
//! set (see the icons section).

use std::borrow::Cow;

use gpui::{App, AssetSource, Hsla, Pixels, SharedString, Styled, Svg, px, svg};

/// Inter (SIL Open Font License 1.1, see `assets/fonts/inter/OFL.txt`): the interface's face,
/// for titles too (D-026).
const INTER: [&[u8]; 3] = [
    include_bytes!("../../../assets/fonts/inter/Inter-Regular.ttf"),
    include_bytes!("../../../assets/fonts/inter/Inter-Medium.ttf"),
    include_bytes!("../../../assets/fonts/inter/Inter-SemiBold.ttf"),
];

/// Geist and Geist Mono (SIL Open Font License 1.1, see `assets/fonts/geist/OFL.txt`):
/// offered in the theme editor.
const GEIST: [&[u8]; 5] = [
    include_bytes!("../../../assets/fonts/geist/Geist-Regular.ttf"),
    include_bytes!("../../../assets/fonts/geist/Geist-Medium.ttf"),
    include_bytes!("../../../assets/fonts/geist/Geist-SemiBold.ttf"),
    include_bytes!("../../../assets/fonts/geist/GeistMono-Regular.ttf"),
    include_bytes!("../../../assets/fonts/geist/GeistMono-Medium.ttf"),
];

/// Phase 2's faces (SIL Open Font License 1.1, see the `OFL.txt` in each folder), still offered
/// in the theme editor: Hanken Grotesk and IBM Plex Mono.
const DESIGN: [&[u8]; 4] = [
    include_bytes!("../../../assets/fonts/hanken-grotesk/HankenGrotesk-Regular.ttf"),
    include_bytes!("../../../assets/fonts/hanken-grotesk/HankenGrotesk-Medium.ttf"),
    include_bytes!("../../../assets/fonts/hanken-grotesk/HankenGrotesk-SemiBold.ttf"),
    include_bytes!("../../../assets/fonts/ibm-plex-mono/IBMPlexMono-Regular.ttf"),
];

/// Edge of the paper tile in pixels (logical px when painted: one texel per DIP).
pub(crate) const PAPER_TILE: f32 = 256.0;

/// The paper texture of the Carta palette (PRD phase 4, signature touch 8): a seamless tile
/// computed once from a fixed seed (no file, no randomness between runs). Cloudy formation at
/// three scales, short faint fibres and a fine tooth; warm dark where the sheet is denser, white
/// where it is thinner, every texel at most 7 % opaque.
pub(crate) fn paper() -> std::sync::Arc<gpui::RenderImage> {
    static TILE: std::sync::OnceLock<std::sync::Arc<gpui::RenderImage>> = std::sync::OnceLock::new();
    TILE.get_or_init(|| {
        let field = paper_field();
        let n = PAPER_TILE as u32;
        let img = image::RgbaImage::from_fn(n, n, |x, y| {
            let v = field[(y * n + x) as usize];
            // BGRA (GPUI's order): denser = warm ink brown, thinner = white.
            let a = (v.abs() * 255.0 * 0.07).round().clamp(0.0, 255.0) as u8;
            if v >= 0.0 { image::Rgba([0x30, 0x46, 0x5A, a]) } else { image::Rgba([0xFF, 0xFF, 0xFF, a]) }
        });
        std::sync::Arc::new(gpui::RenderImage::new(smallvec::smallvec![image::Frame::new(img)]))
    })
    .clone()
}

/// The paper tile's density field, -1..=1, row-major, seamless at its edges.
pub(crate) fn paper_field() -> Vec<f32> {
    let n = PAPER_TILE as usize;
    let mut seed: u32 = 0x5EED_CA27;
    let mut rnd = move || {
        // xorshift32: deterministic, good enough for texture.
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        (seed as f32 / u32::MAX as f32) * 2.0 - 1.0
    };
    let mut field = vec![0.0_f32; n * n];
    // Formation: periodic value noise (lattice wraps at the tile edge), smoothstep blend.
    for (cells, amp) in [(4usize, 0.45_f32), (8, 0.3), (32, 0.12)] {
        let lattice: Vec<f32> = (0..cells * cells).map(|_| rnd()).collect();
        let step = n as f32 / cells as f32;
        for y in 0..n {
            for x in 0..n {
                let (fx, fy) = (x as f32 / step, y as f32 / step);
                let (x0, y0) = (fx.floor() as usize % cells, fy.floor() as usize % cells);
                let (x1, y1) = ((x0 + 1) % cells, (y0 + 1) % cells);
                let s = |t: f32| t * t * (3.0 - 2.0 * t);
                let (tx, ty) = (s(fx.fract()), s(fy.fract()));
                let l = |i: usize, j: usize| lattice[j * cells + i];
                let top = l(x0, y0) + (l(x1, y0) - l(x0, y0)) * tx;
                let bot = l(x0, y1) + (l(x1, y1) - l(x0, y1)) * tx;
                field[y * n + x] += (top + (bot - top) * ty) * amp;
            }
        }
    }
    // Fibres: short, gently curving strokes, darker or lighter than the sheet, wrapping.
    for _ in 0..180 {
        let (mut x, mut y) = ((rnd() + 1.0) * 0.5 * n as f32, (rnd() + 1.0) * 0.5 * n as f32);
        let mut dir = rnd() * std::f32::consts::PI;
        let len = 8.0 + (rnd() + 1.0) * 12.0;
        let tone = if rnd() > 0.0 { 0.22 } else { -0.3 };
        let bend = rnd() * 0.06;
        let mut walked = 0.0;
        while walked < len {
            let (ix, iy) = (x.rem_euclid(n as f32) as usize % n, y.rem_euclid(n as f32) as usize % n);
            // Fade in and out along the fibre.
            let k = (std::f32::consts::PI * walked / len).sin();
            field[iy * n + ix] += tone * k;
            x += dir.cos();
            y += dir.sin();
            dir += bend;
            walked += 1.0;
        }
    }
    // Tooth: a fine per-texel grain.
    for v in &mut field {
        *v += rnd() * 0.12;
    }
    for v in &mut field {
        *v = v.clamp(-1.0, 1.0);
    }
    field
}

/// Register the embedded fonts with the text system (before any window opens).
pub(crate) fn load_fonts(cx: &App) {
    let fonts = DESIGN.iter().chain(INTER.iter()).chain(GEIST.iter()).map(|b| Cow::Borrowed(*b)).collect();
    if let Err(e) = cx.text_system().add_fonts(fonts) {
        tracing::warn!("embedded fonts not loaded: {e}");
    }
}


// ---- icons ---------------------------------------------------------------------------------
//
// One icon set: Phosphor Icons (MIT, `assets/icons/phosphor/LICENSE`), regular weight unless
// a name says fill or bold. 256 unit grid, filled outlines; at 16 DIP the regular weight is a
// 1 DIP line. GPUI paints an SVG as a mask tinted with the element's text colour, so the
// files are embedded unchanged. Redesign PRD phase 1: no icon font, no emoji in the UI.

macro_rules! ph {
    ($weight:literal, $file:literal) => {
        include_str!(concat!("../../../assets/icons/phosphor/", $weight, "/", $file, ".svg"))
    };
}

/// Every icon name the interface may ask for, with its Phosphor file.
const ICONS: &[(&str, &str)] = &[
    // navigation and window
    ("back", ph!("regular", "arrow-left")),
    ("forward", ph!("regular", "arrow-right")),
    ("up", ph!("regular", "caret-up")),
    ("down", ph!("regular", "caret-down")),
    ("left", ph!("regular", "caret-left")),
    ("right", ph!("regular", "caret-right")),
    ("reload", ph!("regular", "arrow-clockwise")),
    ("undo", ph!("regular", "arrow-counter-clockwise")),
    ("redo", ph!("regular", "arrow-clockwise")),
    ("user", ph!("regular", "user")),
    ("close", ph!("regular", "x")),
    ("win-min", ph!("regular", "minus")),
    ("win-max", ph!("regular", "square")),
    ("win-restore", ph!("regular", "copy-simple")),
    ("win-close", ph!("regular", "x")),
    ("sidebar", ph!("regular", "sidebar-simple")),
    ("fullscreen", ph!("regular", "arrows-out")),
    ("layout", ph!("regular", "layout")),
    ("window", ph!("regular", "app-window")),
    ("tab", ph!("regular", "browser")),
    ("tab-new", ph!("regular", "plus-square")),
    // actions
    ("plus", ph!("regular", "plus")),
    ("minus", ph!("regular", "minus")),
    ("check", ph!("regular", "check")),
    ("check-bold", ph!("bold", "check-bold")),
    ("more", ph!("regular", "dots-three")),
    ("search", ph!("regular", "magnifying-glass")),
    ("zoom", ph!("regular", "magnifying-glass-plus")),
    ("copy", ph!("regular", "copy")),
    ("pin", ph!("regular", "push-pin")),
    ("trash", ph!("regular", "trash")),
    ("print", ph!("regular", "printer")),
    ("download", ph!("regular", "download-simple")),
    ("pause", ph!("regular", "pause")),
    ("play", ph!("regular", "play")),
    ("mute", ph!("regular", "speaker-slash")),
    ("audio", ph!("regular", "speaker-high")),
    // places and objects
    ("home", ph!("regular", "house")),
    ("globe", ph!("regular", "globe-simple")),
    ("bookmark", ph!("regular", "bookmark-simple")),
    ("reader", ph!("regular", "newspaper")),
    ("bookmark-fill", ph!("fill", "bookmark-simple-fill")),
    ("star", ph!("regular", "star")),
    ("star-fill", ph!("fill", "star-fill")),
    ("folder", ph!("regular", "folder-simple")),
    ("folder-fill", ph!("fill", "folder-simple-fill")),
    ("file", ph!("regular", "file")),
    ("history", ph!("regular", "clock-counter-clockwise")),
    ("archive", ph!("regular", "archive")),
    ("settings", ph!("regular", "gear-six")),
    ("sliders", ph!("regular", "sliders-horizontal")),
    ("palette", ph!("regular", "palette")),
    ("motion", ph!("regular", "wave-sine")),
    ("keyboard", ph!("regular", "keyboard")),
    ("code", ph!("regular", "code")),
    ("cpu", ph!("regular", "cpu")),
    // status and privacy
    ("lock", ph!("regular", "lock-simple")),
    ("shield", ph!("regular", "shield")),
    ("shield-check", ph!("regular", "shield-check")),
    ("shield-slash", ph!("regular", "shield-slash")),
    ("fingerprint", ph!("regular", "fingerprint")),
    ("cookie", ph!("regular", "cookie")),
    ("broom", ph!("regular", "broom")),
    ("funnel", ph!("regular", "funnel")),
    ("translate", ph!("regular", "translate")),
    ("image", ph!("regular", "image")),
    ("upload", ph!("regular", "upload-simple")),
    ("paint-bucket", ph!("regular", "paint-bucket")),
    ("gradient", ph!("regular", "gradient")),
    ("clock", ph!("regular", "clock")),
    ("open-external", ph!("regular", "arrow-square-out")),
    ("grid", ph!("regular", "squares-four")),
    ("eraser", ph!("regular", "eraser")),
    ("code-block", ph!("regular", "code-block")),
    ("prohibit", ph!("regular", "prohibit")),
    ("private", ph!("regular", "eye-slash")),
    ("warning", ph!("regular", "warning")),
    ("info", ph!("regular", "info")),
    ("exclaim", ph!("regular", "exclamation-mark")),
];

/// Icons a space can wear (`SpaceDef::icon` holds one of these names; empty = the initial).
pub(crate) const SPACE_ICONS: &[(&str, &str)] = &[
    ("house", ph!("regular", "house")),
    ("briefcase", ph!("regular", "briefcase")),
    ("graduation-cap", ph!("regular", "graduation-cap")),
    ("shopping-cart", ph!("regular", "shopping-cart")),
    ("game-controller", ph!("regular", "game-controller")),
    ("music-notes", ph!("regular", "music-notes")),
    ("film-slate", ph!("regular", "film-slate")),
    ("books", ph!("regular", "books")),
    ("lightbulb", ph!("regular", "lightbulb")),
    ("wrench", ph!("regular", "wrench")),
    ("coins", ph!("regular", "coins")),
    ("flask", ph!("regular", "flask")),
    ("palette", ph!("regular", "palette")),
    ("newspaper", ph!("regular", "newspaper")),
    ("lock", ph!("regular", "lock")),
    ("star", ph!("regular", "star")),
    ("plant", ph!("regular", "plant")),
    ("fire", ph!("regular", "fire")),
    ("globe-hemisphere-west", ph!("regular", "globe-hemisphere-west")),
    ("camera", ph!("regular", "camera")),
    ("cooking-pot", ph!("regular", "cooking-pot")),
    ("cat", ph!("regular", "cat")),
    ("rocket", ph!("regular", "rocket")),
    ("brain", ph!("regular", "brain")),
];

/// Search-engine marks (engine_logos.rs) are drawn on the old 24 unit stroke frame: they are
/// brand marks, not interface icons.
const LOGO_FRAME: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="black" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round">"#;

/// The SVG document of an icon name: interface icons first, then space icons
/// (`space-<name>`), then search-engine marks (`engine-<id>`).
fn document(name: &str) -> Option<Cow<'static, str>> {
    if let Some((_, svg)) = ICONS.iter().find(|(n, _)| *n == name) {
        return Some(Cow::Borrowed(svg));
    }
    if let Some(space) = name.strip_prefix("space-")
        && let Some((_, svg)) = SPACE_ICONS.iter().find(|(n, _)| *n == space)
    {
        return Some(Cow::Borrowed(svg));
    }
    let logo = name.strip_prefix("engine-").and_then(crate::engine_logos::body)?;
    Some(Cow::Owned(format!("{LOGO_FRAME}{logo}</svg>")))
}

/// Serves `icons/<name>.svg` from the embedded icon set.
pub(crate) struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        let name = path.strip_prefix("icons/").and_then(|p| p.strip_suffix(".svg"));
        Ok(name.and_then(document).map(|d| match d {
            Cow::Borrowed(s) => Cow::Borrowed(s.as_bytes()),
            Cow::Owned(s) => Cow::Owned(s.into_bytes()),
        }))
    }

    fn list(&self, _path: &str) -> gpui::Result<Vec<SharedString>> {
        Ok(Vec::new())
    }
}

/// True when `name` is one of the icons a space can wear.
pub(crate) fn is_space_icon(name: &str) -> bool {
    SPACE_ICONS.iter().any(|(n, _)| *n == name)
}

/// An icon, `size` DIP square. GPUI paints an SVG only with its own text colour (it does not
/// inherit the parent's), so the colour is required.
pub(crate) fn icon(name: &str, size: f32, color: Hsla) -> Svg {
    let s: Pixels = px(size);
    svg().path(SharedString::from(format!("icons/{name}.svg"))).size(s).flex_none().text_color(color)
}

/// The icon of a space (`SpaceDef::icon`), `size` DIP square.
pub(crate) fn space_icon(name: &str, size: f32, color: Hsla) -> Svg {
    icon(&format!("space-{name}"), size, color)
}

/// True for names of the embedded icon set (tests check every name the code uses).
#[cfg(test)]
pub(crate) fn is_icon(name: &str) -> bool {
    document(name).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_is_a_plain_svg() {
        let names = ICONS.iter().map(|(n, _)| n.to_string()).chain(SPACE_ICONS.iter().map(|(n, _)| format!("space-{n}")));
        for n in names {
            let bytes = Assets.load(&format!("icons/{n}.svg")).unwrap().expect(&n);
            let text = std::str::from_utf8(&bytes).unwrap();
            assert!(text.starts_with("<svg") && text.trim_end().ends_with("</svg>"), "{n}");
            assert!(text.contains(r#"viewBox="0 0 256 256""#), "{n}: not a Phosphor icon");
            for bad in ["<script", "href", "<image", "style"] {
                assert!(!text.contains(bad), "{n}: {bad}");
            }
        }
        assert!(Assets.load("icons/nope.svg").unwrap().is_none());
        assert!(Assets.load("icons/engine-google.svg").unwrap().is_some());
    }

    /// Source files of the interface: this crate and the installer.
    fn ui_sources() -> Vec<std::path::PathBuf> {
        fn walk(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
            for e in std::fs::read_dir(dir).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    walk(&p, out);
                } else if p.extension().is_some_and(|x| x == "rs") && !p.ends_with("browser_window/spike.rs") && !p.ends_with("browser_window\\spike.rs") {
                    // (spike.rs is the hooks-only rendering experiment: gradients and shadows by design.)
                    out.push(p);
                }
            }
        }
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut out = Vec::new();
        walk(&root.join("src"), &mut out);
        walk(&root.join("../../apps/veil-installer/src"), &mut out);
        assert!(out.len() > 50, "source scan found too few files");
        out
    }

    /// The non-test part of a source file (test modules sit at the end of each file).
    fn shipped(text: &str) -> &str {
        text.split("#[cfg(test)]").next().unwrap_or(text)
    }

    /// Emoji, dingbats, symbol blocks and the private use area (icon-font glyphs).
    fn banned_char(c: char) -> bool {
        matches!(u32::from(c), 0x2600..=0x27BF | 0x2B00..=0x2BFF | 0xE000..=0xF8FF | 0x1F000..=0x1FAFF)
    }

    /// Redesign PRD phase 1 gate: one SVG icon set. No icon or emoji font, no emoji or glyph
    /// code points (literal or `\u{..}`) in shipped interface code.
    #[test]
    fn gate_one_icon_set_no_emoji() {
        let fonts = [concat!("Segoe ", "Fluent Icons"), concat!("Segoe ", "MDL2"), concat!("Segoe UI ", "Emoji"), concat!("Segoe UI ", "Symbol"), concat!("ICON_", "FONT")];
        let mut problems = Vec::new();
        for path in ui_sources() {
            let text = std::fs::read_to_string(&path).unwrap();
            let code = shipped(&text);
            for f in fonts {
                if code.contains(f) {
                    problems.push(format!("{}: {f}", path.display()));
                }
            }
            for (n, line) in code.lines().enumerate() {
                if line.chars().any(banned_char) {
                    problems.push(format!("{}:{}: emoji or glyph character", path.display(), n + 1));
                }
                let mut rest = line;
                while let Some(i) = rest.find("\\u{") {
                    rest = &rest[i + 3..];
                    let hex: String = rest.chars().take_while(char::is_ascii_hexdigit).collect();
                    if u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32).is_some_and(banned_char) {
                        problems.push(format!("{}:{}: \\u{{{hex}}}", path.display(), n + 1));
                    }
                }
            }
        }
        assert!(problems.is_empty(), "icon gate:\n{}", problems.join("\n"));
    }

    /// The numeric literal at the start of `s` (`12.`, `13.0`, `1.5`), if any.
    fn literal(s: &str) -> Option<f32> {
        let n: String = s.chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
        let end = s[n.len()..].chars().next();
        (!n.is_empty() && end == Some(')')).then(|| n.trim_end_matches('.').parse().ok()).flatten()
    }

    /// Redesign PRD phase 2 gate: one type scale, three radii, no decorative gradient, no
    /// coloured shadow. Literal text sizes are on 11/12/13/15/20/28 (sizes relative to the UI
    /// font size, `size + n`, land on it at the 13 px base); literal radii are 0, 1 (cap of a
    /// 2 px marker or a miniature), 2 (controls) or 6 (panels); gradients only paint the
    /// user's frame tint, the colour picker and the new tab gradient the user chose (D-035);
    /// shadows are black.
    ///
    /// Changed on 2026-12-11 with the user's approval (Nero, D-041 to come): named exceptions
    /// only. The bar's accent glow (`Tokens::bar_glow`, colour `self.glow` in `shell/tokens.rs`)
    /// is the one coloured shadow; the site look (D-043) adds the new tab dock's "trackers blocked"
    /// ping (`green.opacity(halo.1)` in `shell/view/ntp.rs`, a ring that fades three times and
    /// stops) and the settings rail's copy of the bar glow (`bar_glow` in `settings/view.rs`). Nero radii come from `veil_design::nero::radius` (setting-driven
    /// tokens, and the key-hint chip's `nero::radius::KBD`), never from new literals.
    #[test]
    fn gate_two_design_system() {
        use veil_design::{radius, type_scale};
        let on = |set: &[f32], v: f32| set.iter().any(|s| (s - v).abs() < 0.01);
        let gradient_ok = ["onboarding\\tint.rs", "onboarding/tint.rs", "appearance.rs", "colour.rs", "ntp_customize.rs"];
        // Scenes (D-044): the shade under white text on a photograph, black fading to nothing.
        let shade_ok = ["settings\\nero_look.rs", "settings/nero_look.rs", "onboarding\\view.rs", "onboarding/view.rs", "ntp_photos.rs"];
        let mut problems = Vec::new();
        for path in ui_sources() {
            let text = std::fs::read_to_string(&path).unwrap();
            let code = shipped(&text);
            let at = |n: usize| format!("{}:{}", path.display(), n + 1);
            for (n, line) in code.lines().enumerate() {
                for part in line.split("text_size(px(").skip(1) {
                    if let Some(v) = literal(part)
                        && !on(&type_scale::ALL, v)
                    {
                        problems.push(format!("{}: text size {v}", at(n)));
                    }
                    // Relative to the UI font size: `c.size + 2.`, `p.size - 1.`.
                    let rel = part.trim_start_matches(|c: char| c.is_ascii_alphanumeric() || c == '.' || c == '_');
                    if part.split(['+', '-', ')']).next().is_some_and(|h| h.trim().ends_with("size")) {
                        for (sign, op) in [(1.0, "+ "), (-1.0, "- ")] {
                            if let Some(v) = rel.trim_start().strip_prefix(op).and_then(literal)
                                && !on(&type_scale::ALL, type_scale::BASE + sign * v)
                            {
                                problems.push(format!("{}: text size base {op}{v}", at(n)));
                            }
                        }
                    }
                }
                for call in [".rounded(px(", ".rounded_t(px(", ".rounded_b(px(", ".rounded_l(px(", ".rounded_r(px(", ".rounded_tl(px(", ".rounded_tr(px(", ".rounded_bl(px(", ".rounded_br(px("] {
                    for part in line.split(call).skip(1) {
                        if let Some(v) = literal(part)
                            && !on(&radius::LITERALS, v)
                        {
                            problems.push(format!("{}: radius {v}", at(n)));
                        }
                    }
                }
                if line.contains("linear_gradient(") && !line.trim_start().starts_with("use ") {
                    let p = path.to_string_lossy();
                    let shade = shade_ok.iter().any(|g| p.ends_with(g)) && code.lines().skip(n + 1).take(3).filter(|l| l.contains("black()")).count() == 2;
                    if !shade && !gradient_ok.iter().any(|g| p.ends_with(g)) {
                        problems.push(format!("{}: gradient", at(n)));
                    }
                }
            }
            // Named coloured shadows: (file, colour expression).
            let named_shadows = [("shell/tokens.rs", "self.glow"), ("shell/view/ntp.rs", "green.opacity(halo.1)"), ("settings/view.rs", "bar_glow")];
            let p = path.to_string_lossy().replace('\\', "/");
            for block in code.split("BoxShadow {").skip(1) {
                let body = block.split('}').next().unwrap_or_default();
                let colour = body.split("color:").nth(1).and_then(|c| c.split(',').next()).unwrap_or_default();
                let named = named_shadows.iter().any(|(file, expr)| p.ends_with(file) && colour.trim() == *expr);
                if !(colour.contains("black()") || colour.contains("s.color") || named) {
                    problems.push(format!("{}: shadow colour {}", path.display(), colour.trim()));
                }
            }
        }
        assert!(problems.is_empty(), "design gate:\n{}", problems.join("\n"));
    }

    /// Every icon name written in a call (`icon("..")`, `Glyph::Svg("..")`) exists.
    #[test]
    fn every_named_icon_exists() {
        let mut missing = Vec::new();
        for path in ui_sources().into_iter().filter(|p| !p.to_string_lossy().contains("veil-installer")) {
            let text = std::fs::read_to_string(&path).unwrap();
            let code = shipped(&text);
            let mut names: Vec<&str> = Vec::new();
            // Calls and fields whose first string literal is an icon name.
            for call in ["assets::icon(\"", "Glyph::Svg(\"", "icon: \"", "empty(\"", "empty_page(\""] {
                names.extend(code.split(call).skip(1).map(|part| part.split('"').next().unwrap_or_default()));
            }
            for line in code.lines() {
                let quoted: Vec<&str> = line.split('"').skip(1).step_by(2).collect();
                // Window controls: every "win-..." literal.
                names.extend(quoted.iter().copied().filter(|q| q.starts_with("win-")));
                // Command palette rows: c("label", "keywords", "icon", ...).
                if line.trim_start().starts_with("c(\"") && quoted.len() >= 3 {
                    names.push(quoted[2]);
                }
            }
            for name in names {
                if !is_icon(name) {
                    missing.push(format!("{}: {name}", path.display()));
                }
            }
        }
        assert!(missing.is_empty(), "unknown icons:\n{}", missing.join("\n"));
    }

    #[test]
    fn names_are_unique() {
        let mut seen = std::collections::HashSet::new();
        for (n, _) in ICONS {
            assert!(seen.insert(*n), "duplicate icon name {n}");
        }
    }
}
