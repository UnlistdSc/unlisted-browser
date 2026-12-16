//! Scenes: one choice that sets the whole look. A scene is a photograph for the new tab page
//! together with the window tone, the accent and the mode (dark or light) that go with it. The
//! photographs are bundled (`assets/scenes`, CC0); nothing is downloaded. Everything a scene
//! sets can be changed on its own afterwards.

use crate::settings::{AccentMode, AccentPreset, BlackVariant, NeroMode, NtpBackground, Settings};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Scene {
    /// Saved in `new_tab.photo`; also the name of the files in `assets/scenes`.
    pub id: &'static str,
    pub name: &'static str,
    /// Who took the photograph (shown as a credit).
    pub author: &'static str,
    pub tone: BlackVariant,
    pub accent: AccentPreset,
    pub mode: NeroMode,
}

const fn scene(id: &'static str, name: &'static str, author: &'static str, tone: BlackVariant, accent: AccentPreset, mode: NeroMode) -> Scene {
    Scene { id, name, author, tone, accent, mode }
}

/// In picker order. The first one is the look of a new profile.
pub const SCENES: [Scene; 12] = [
    scene("ridge", "Ridge", "Robert Magnusson", BlackVariant::Tide, AccentPreset::Unlisted, NeroMode::Dark),
    scene("lake", "Lake", "Greg Shield", BlackVariant::Moss, AccentPreset::Sage, NeroMode::Dark),
    scene("dusk", "Dusk", "Janko Ferlič", BlackVariant::Dusk, AccentPreset::Coral, NeroMode::Dark),
    scene("cape", "Cape", "Bruno Wolff", BlackVariant::Tide, AccentPreset::Amber, NeroMode::Dark),
    scene("canyon", "Canyon", "Joe Gardner", BlackVariant::Ember, AccentPreset::Coral, NeroMode::Dark),
    scene("summit", "Summit", "Nathan Anderson", BlackVariant::Dusk, AccentPreset::Rose, NeroMode::Dark),
    scene("night", "Night", "Nathan Anderson", BlackVariant::Navy, AccentPreset::Unlisted, NeroMode::Dark),
    scene("aurora", "Aurora", "Johannes Groll", BlackVariant::Moss, AccentPreset::Sage, NeroMode::Dark),
    scene("shade", "Shade", "Todd Vogel", BlackVariant::Graphite, AccentPreset::Pearl, NeroMode::Dark),
    scene("snow", "Snow", "Max Lawton", BlackVariant::Tide, AccentPreset::Unlisted, NeroMode::Light),
    scene("shore", "Shore", "Shawnn Tan", BlackVariant::Moss, AccentPreset::Sage, NeroMode::Light),
    scene("sand", "Sand", "Jonatan Pie", BlackVariant::Ember, AccentPreset::Coral, NeroMode::Light),
];

pub const DEFAULT: Scene = SCENES[0];

/// The scene saved as `id`.
pub fn by_id(id: &str) -> Option<&'static Scene> {
    SCENES.iter().find(|s| s.id == id)
}

/// The photograph of the day among those of `mode`, so a light window never gets a night sky.
/// `day` is any number that grows by one each day.
pub fn of_day(day: u32, mode: NeroMode) -> &'static Scene {
    let n = SCENES.iter().filter(|s| s.mode == mode).count().max(1);
    SCENES.iter().filter(|s| s.mode == mode).nth(day as usize % n).unwrap_or(&SCENES[0])
}

impl Settings {
    /// Takes the whole look of `scene`.
    pub fn apply_scene(&mut self, scene: &Scene) {
        self.new_tab.show_background = true;
        self.new_tab.background = NtpBackground::Photo;
        self.new_tab.photo = scene.id.to_owned();
        self.nero.black = scene.tone;
        self.nero.accent_mode = AccentMode::Preset;
        self.nero.accent = scene.accent;
        self.nero.mode = scene.mode;
    }

    /// The scene whose photograph is on the new tab page (`None` for any other background).
    pub fn scene(&self) -> Option<&'static Scene> {
        (self.new_tab.show_background && self.new_tab.background == NtpBackground::Photo).then(|| by_id(&self.new_tab.photo)).flatten()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_unique_and_found() {
        for (i, s) in SCENES.iter().enumerate() {
            assert_eq!(by_id(s.id), Some(s));
            assert!(SCENES[i + 1..].iter().all(|o| o.id != s.id && o.name != s.name));
            assert!(!s.author.is_empty(), "{} has no credit", s.id);
        }
        assert_eq!(by_id("nowhere"), None);
    }

    #[test]
    fn a_new_profile_starts_on_the_default_scene() {
        let mut s = Settings::default();
        assert_eq!(s.scene(), Some(&DEFAULT));
        let fresh = s.clone();
        s.apply_scene(&DEFAULT);
        assert_eq!(s, fresh, "the defaults are the default scene's look");
        let snow = by_id("snow").unwrap();
        s.apply_scene(snow);
        assert_eq!((s.scene(), s.nero.mode, s.nero.black), (Some(snow), NeroMode::Light, BlackVariant::Tide));
        // The photo stays the scene's while a part of the look is changed on its own.
        s.nero.accent = AccentPreset::Rose;
        assert_eq!(s.scene(), Some(snow));
        s.new_tab.show_background = false;
        assert_eq!(s.scene(), None);
    }

    #[test]
    fn the_day_keeps_to_the_mode() {
        for day in 0..40 {
            assert_eq!(of_day(day, NeroMode::Light).mode, NeroMode::Light);
            assert_eq!(of_day(day, NeroMode::Dark).mode, NeroMode::Dark);
            assert_ne!(of_day(day, NeroMode::Dark), of_day(day + 1, NeroMode::Dark));
        }
    }
}
