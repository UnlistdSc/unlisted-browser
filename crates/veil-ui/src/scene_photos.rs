//! The bundled photographs of the scenes (`veil_core::scenes`, files and credits in
//! `assets/scenes`). Compiled in: the new tab page never goes to the network for its picture.

macro_rules! photos {
    ($($id:literal),* $(,)?) => {
        /// (scene id, the photograph up to 3840 x 2400, a 640 x 400 copy for tiles).
        static PHOTOS: &[(&str, &[u8], &[u8])] = &[$((
            $id,
            include_bytes!(concat!("../../../assets/scenes/", $id, ".jpg")),
            include_bytes!(concat!("../../../assets/scenes/thumbs/", $id, ".jpg")),
        )),*];
    };
}

photos!("ridge", "lake", "dusk", "cape", "canyon", "summit", "night", "aurora", "shade", "snow", "shore", "sand");

/// The JPEG of a scene's photograph; `small`: the tile copy.
pub(crate) fn jpeg(id: &str, small: bool) -> Option<&'static [u8]> {
    PHOTOS.iter().find(|p| p.0 == id).map(|p| if small { p.2 } else { p.1 })
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_scene_has_its_photograph() {
        for s in veil_core::scenes::SCENES {
            for small in [false, true] {
                let bytes = super::jpeg(s.id, small).unwrap_or_else(|| panic!("{} has no photograph", s.id));
                let reader = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().unwrap();
                let (w, h) = reader.into_dimensions().unwrap();
                assert!(if small { w == 640 } else { (3600..=3840).contains(&w) }, "{} is {w} wide", s.id);
                assert!((w as f32 / h as f32 - 1.6).abs() < 0.01, "{} is {w} x {h}", s.id);
                assert!(bytes.len() < if small { 120_000 } else { 4_000_000 }, "{} weighs {}", s.id, bytes.len());
            }
        }
        assert!(super::jpeg("nowhere", false).is_none());
    }
}
