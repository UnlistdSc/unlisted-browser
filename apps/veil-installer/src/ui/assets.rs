//! Embedded typeface (the browser's: Inter) and the
//! browser's icon set (Phosphor). Nothing is loaded from disk or network at run time.

use std::borrow::Cow;

use gpui::{App, AssetSource, Hsla, SharedString, Styled, Svg, px, svg};

/// Inter (SIL Open Font License 1.1, the `OFL.txt` in `assets/fonts/inter`): the browser's
/// face (D-026).
const FACES: [&[u8]; 3] = [
    include_bytes!("../../../../assets/fonts/inter/Inter-Regular.ttf"),
    include_bytes!("../../../../assets/fonts/inter/Inter-Medium.ttf"),
    include_bytes!("../../../../assets/fonts/inter/Inter-SemiBold.ttf"),
];

pub const FONT: &str = "Inter";
/// The screen heading: the same face, heavier.
pub const TITLE_FONT: &str = "Inter";

pub fn load_fonts(cx: &App) {
    let fonts = FACES.iter().map(|b| Cow::Borrowed(*b)).collect();
    // Without them GPUI falls back to the system UI font; still usable.
    let _ = cx.text_system().add_fonts(fonts);
}

/// The browser's icon set: Phosphor Icons (MIT, `assets/icons/phosphor/LICENSE`), embedded
/// unchanged; GPUI paints an SVG as a mask in the element's text colour.
macro_rules! ph {
    ($weight:literal, $file:literal) => {
        include_str!(concat!("../../../../assets/icons/phosphor/", $weight, "/", $file, ".svg"))
    };
}

fn document(name: &str) -> Option<&'static str> {
    Some(match name {
        "close" => ph!("regular", "x"),
        "minimize" => ph!("regular", "minus"),
        "folder" => ph!("regular", "folder-simple"),
        "check-bold" => ph!("bold", "check-bold"),
        "warning" => ph!("regular", "warning"),
        _ => return None,
    })
}

pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        let name = path.strip_prefix("icons/").and_then(|p| p.strip_suffix(".svg"));
        Ok(name.and_then(document).map(|d| Cow::Borrowed(d.as_bytes())))
    }

    fn list(&self, _path: &str) -> gpui::Result<Vec<SharedString>> {
        Ok(Vec::new())
    }
}

/// An icon `size` DIP square. GPUI tints SVGs with their own text colour only.
pub fn icon(name: &'static str, size: f32, color: Hsla) -> Svg {
    svg().path(SharedString::from(format!("icons/{name}.svg"))).size(px(size)).flex_none().text_color(color)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_is_a_phosphor_svg() {
        for n in ["close", "minimize", "folder", "check-bold", "warning"] {
            let bytes = Assets.load(&format!("icons/{n}.svg")).unwrap().expect(n);
            let text = std::str::from_utf8(&bytes).unwrap();
            assert!(text.starts_with("<svg") && text.contains(r#"viewBox="0 0 256 256""#), "{n}");
        }
        assert!(Assets.load("icons/none.svg").unwrap().is_none());
    }
}
