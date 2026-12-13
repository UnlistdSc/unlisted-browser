//! Project Renaissance shell (docs/renaissance/DESIGN.md).
//!
//! A new presentation layer for the browser window: Adaptive Chrome (standard / compact /
//! focus), Renaissance tokens, a per-window animator, and (Phase 3) one overlay stack and one
//! focus owner. `BrowserWindow` stays the single owner of tab, engine and session state; the
//! shell only renders it and sends the same commands the classic chrome does.
//!
//! Rollback: the classic chrome is still compiled and is used when `VEIL_UI=classic`
//! (Phase 1 gate). Nothing in here changes engine, storage or settings semantics.

pub(crate) mod focus;
pub(crate) mod light;
pub(crate) mod motion;
pub(crate) mod overlay;
pub(crate) mod state;
pub(crate) mod tokens;
mod view;

/// A most-visited site on the Home new tab page (D-027): the site root and the title of its most
/// visited page.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct NtpSite {
    pub url: String,
    pub title: String,
    /// A favourite: its bookmark (at the top of the bookmarks) and that bookmark's position
    /// among its siblings (folders included), for reordering.
    pub bookmark: Option<(i64, i64)>,
}

/// The Home background this window shows: what it was made for and the image (held here, so the
/// backgrounds cache may let it go without blanking the page).
pub(crate) type NtpBg = (crate::backgrounds::Spec, std::sync::Arc<gpui::RenderImage>);

/// The new tab page's Customize panel is open (Nero; it replaced the D-035 dialog's sections).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct NtpSection;


use std::sync::OnceLock;

/// The Renaissance shell renders this process's browser windows. It is the default;
/// `VEIL_UI=classic` restores the classic chrome (rollback until the redesign is signed off).
pub(crate) fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| !std::env::var("VEIL_UI").is_ok_and(|v| v.eq_ignore_ascii_case("classic")))
}

/// The shell's UI font: the theme's choice, with the system face being the Windows 11 UI font
/// the design specifies.
pub(crate) fn ui_font(f: &veil_design::FontChoice) -> gpui::SharedString {
    if *f == veil_design::FontChoice::System {
        veil_design::renaissance::typography::UI_FONT.into()
    } else {
        crate::theme::font_family(f, false)
    }
}

/// Sidebar width range of the interface editor (D-031): the `appearance.sidebar_width` range,
/// which its stepper and the sidebar edge both set.
pub(crate) const CUSTOMIZE_WIDTH: (f32, f32) = (200.0, 420.0);
