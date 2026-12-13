//! Window material (spec 9): Solid, Mica, Frosted, LiquidGlass.
//!
//! Status: Solid IMPLEMENTED; Mica / Frosted IMPLEMENTED via DWM system backdrop / GPUI
//! acrylic; LiquidGlass PARTIAL (Frosted backdrop plus edge-highlight cues; GPUI 0.2.2 has no
//! custom shaders, so there is no refraction). The material is resolved once per theme
//! change (never polled): if the system asks for reduced effects it falls back to Solid.

use gpui::{App, Global, WindowBackgroundAppearance};
use veil_design::{MaterialKind, Theme};

/// The material actually in effect after system fallbacks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effective {
    Solid,
    Mica,
    Frosted,
    Glass,
}

impl Effective {
    pub fn translucent(self) -> bool {
        self != Effective::Solid
    }

    pub fn background(self) -> WindowBackgroundAppearance {
        match self {
            Effective::Solid => WindowBackgroundAppearance::Opaque,
            Effective::Mica => WindowBackgroundAppearance::Transparent,
            Effective::Frosted | Effective::Glass => WindowBackgroundAppearance::Blurred,
        }
    }
}

struct Resolved(Effective);
impl Global for Resolved {}

/// Resolve the requested material against system settings. Logs when the fallback changes.
pub fn resolve(cx: &mut App, theme: &Theme) -> Effective {
    // Visual QA aid (debug builds only): force a material regardless of the theme.
    let forced = if cfg!(debug_assertions) { std::env::var("VEIL_DEBUG_MATERIAL").ok() } else { None };
    let kind = match forced.as_deref() {
        Some("mica") => MaterialKind::Mica,
        Some("frosted") => MaterialKind::Frosted,
        Some("glass") => MaterialKind::LiquidGlass,
        _ => theme.material.kind,
    };
    let wanted = match kind {
        MaterialKind::Solid => Effective::Solid,
        MaterialKind::Mica => Effective::Mica,
        MaterialKind::Frosted => Effective::Frosted,
        MaterialKind::LiquidGlass => Effective::Glass,
    };
    let eff = match (wanted, crate::platform::material_blocker()) {
        (Effective::Solid, _) => Effective::Solid,
        (_, Some(reason)) => {
            let before = cx.try_global::<Resolved>().map(|r| r.0);
            if before != Some(Effective::Solid) {
                tracing::info!(reason, "material falls back to Solid");
            }
            Effective::Solid
        }
        (w, None) => w,
    };
    cx.set_global(Resolved(eff));
    eff
}

pub fn current(cx: &App) -> Effective {
    cx.try_global::<Resolved>().map_or(Effective::Solid, |r| r.0)
}

/// Chrome surface alpha: opaque for Solid; otherwise decreases with `glass_intensity`
/// (blur adds a little tint back) and is floored so text contrast stays safe.
pub fn chrome_alpha(theme: &Theme, eff: Effective) -> f32 {
    if !eff.translucent() {
        return 1.0;
    }
    let m = &theme.material;
    (1.0 - 0.5 * m.glass_intensity + 0.1 * m.blur).clamp(0.5, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alpha_is_floored_and_solid_is_opaque() {
        let mut t = veil_design::obsidian();
        assert_eq!(chrome_alpha(&t, Effective::Solid), 1.0);
        t.material.glass_intensity = 1.0;
        t.material.blur = 0.0;
        assert!((chrome_alpha(&t, Effective::Mica) - 0.5).abs() < 1e-6);
        t.material.glass_intensity = 0.0;
        t.material.blur = 1.0;
        assert_eq!(chrome_alpha(&t, Effective::Frosted), 1.0);
    }
}
