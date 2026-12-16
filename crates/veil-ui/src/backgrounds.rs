//! Backgrounds of the Home new tab page (D-028).
//!
//! Five generated styles, drawn on this computer from the theme's page colour and accent (no
//! image is downloaded): Aurora (soft colour fields), Waves (silk lines), Contours (a
//! topographic map), Eclipse (a planet's lit rim under stars) and Rings. "Daily" shows a
//! different one each day. The scenes' photographs are bundled (`scene_photos`); the online ones
//! (`online_photos`, D-045) are files in the profile, shown like the user's own picture. The user's
//! own picture is read from where it is and never leaves the computer. Images are made off the
//! UI thread and kept in a small cache (the last two page images, a few thumbnails); the page
//! shows its plain colour until one is ready. The soft styles are made at half size
//! and stretched by the GPU (`Style::half_size`).

mod nero;
use nero::{ambient_wall, contour_wall, dune_wall, eclipse_wall, nero_wall, silk_wall};

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};

use gpui::{Hsla, RenderImage};
use veil_core::settings::NtpBackground;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Style {
    Aurora,
    Waves,
    Contours,
    Eclipse,
    Rings,
    /// Nero's wallpapers: fixed dark colours, whatever the theme. Not part
    /// of `STYLES` (Daily and the old pickers); the Nero settings choose them by name.
    Nero,
    Dune,
    Silk,
    /// The site's ambient (unlistd.xyz): clouds in the accent hue over the page colour, halftone dots.
    Ambient,
}

pub(crate) const STYLES: [Style; 5] = [Style::Aurora, Style::Waves, Style::Contours, Style::Eclipse, Style::Rings];

impl Style {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Style::Aurora => "Aurora",
            Style::Waves => "Waves",
            Style::Contours => "Contours",
            Style::Eclipse => "Eclipse",
            Style::Rings => "Rings",
            Style::Nero => "Nero",
            Style::Dune => "Dune",
            Style::Silk => "Silk",
            Style::Ambient => "Ambient",
        }
    }

    pub(crate) fn setting(self) -> NtpBackground {
        match self {
            Style::Aurora => NtpBackground::Aurora,
            Style::Waves => NtpBackground::Waves,
            Style::Contours => NtpBackground::Contours,
            Style::Eclipse => NtpBackground::Eclipse,
            Style::Rings => NtpBackground::Rings,
            Style::Nero => NtpBackground::Nero,
            Style::Dune => NtpBackground::Dune,
            Style::Silk => NtpBackground::Silk,
            Style::Ambient => NtpBackground::Ambient,
        }
    }

    /// Soft enough to be drawn at half size each way (a quarter of the memory) and stretched by
    /// the GPU when painted without it showing (`write_half_size_comparison`). Waves and
    /// Contours are made of 1–2 px lines, Dune of rim lights and Eclipse of a 1 px rim, which would
    /// come out twice as wide and blurred: they keep their full size. (`_dark`: no style depends
    /// on the theme any more.)
    pub(crate) fn half_size(self, _dark: bool) -> bool {
        match self {
            Style::Aurora | Style::Rings | Style::Nero | Style::Silk => true,
            Style::Waves | Style::Contours | Style::Dune | Style::Eclipse | Style::Ambient => false,
        }
    }
}

/// The style "Daily" shows today (local date).
pub(crate) fn daily() -> Style {
    let (_, day, month) = crate::platform::local_date();
    STYLES[((month * 31 + day) as usize) % STYLES.len()]
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Source {
    Generated(Style),
    /// A bundled photograph, by its scene's id.
    Photo(&'static str),
    /// The small copy of an online photograph (`veil_core::photos`), for the pickers.
    Small(&'static str),
    Picture(PathBuf),
}

impl Source {
    /// A photograph: its own colours whatever the theme, and text on it chosen from what it shows.
    pub(crate) fn photographic(&self) -> bool {
        matches!(self, Source::Photo(_) | Source::Small(_) | Source::Picture(_))
    }
}

/// Today's bundled photograph for a window in `mode`.
pub(crate) fn photo_of_day(mode: veil_core::settings::NeroMode) -> &'static veil_core::scenes::Scene {
    let (_, day, month) = crate::platform::local_date();
    veil_core::scenes::of_day(month * 31 + day, mode)
}

/// What the new tab page of these settings shows behind its content.
pub(crate) fn source_of(s: &veil_core::settings::Settings) -> Option<Source> {
    match s.new_tab.background {
        NtpBackground::Photo => Some(Source::Photo(veil_core::scenes::by_id(&s.new_tab.photo).unwrap_or(&veil_core::scenes::DEFAULT).id)),
        NtpBackground::PhotoDaily => Some(Source::Photo(photo_of_day(s.nero.mode).id)),
        // Until the first one is here, and when its file cannot be read: a bundled one.
        NtpBackground::Online => Some(match crate::online_photos::current_file() {
            Some(file) => Source::Picture(file),
            None => Source::Photo(photo_of_day(s.nero.mode).id),
        }),
        other => source(other, &s.new_tab.custom_background),
    }
}

/// What the setting shows; `None` = the plain page colour. A custom choice without a file
/// falls back to today's style.
pub(crate) fn source(bg: NtpBackground, custom: &str) -> Option<Source> {
    let style = match bg {
        // Plain colours and gradients are painted directly (no image).
        NtpBackground::None | NtpBackground::Color | NtpBackground::Gradient => return None,
        NtpBackground::Photo | NtpBackground::PhotoDaily | NtpBackground::Online => return Some(Source::Photo(veil_core::scenes::DEFAULT.id)),
        NtpBackground::Daily => daily(),
        NtpBackground::Aurora => Style::Aurora,
        NtpBackground::Waves => Style::Waves,
        NtpBackground::Contours => Style::Contours,
        NtpBackground::Eclipse => Style::Eclipse,
        NtpBackground::Rings => Style::Rings,
        NtpBackground::Nero => Style::Nero,
        NtpBackground::Dune => Style::Dune,
        NtpBackground::Silk => Style::Silk,
        NtpBackground::Ambient => Style::Ambient,
        NtpBackground::Custom if custom.trim().is_empty() => daily(),
        NtpBackground::Custom => return Some(Source::Picture(PathBuf::from(custom.trim()))),
    };
    Some(Source::Generated(style))
}

/// One image to make: what, in which colours, at which size.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Spec {
    pub source: Source,
    pub bg: [f32; 3],
    pub hue: f32,
    pub dark: bool,
    /// The size the image is made for; the bitmap may be smaller (`pixel_size`).
    pub w: u32,
    pub h: u32,
    /// A settings thumbnail: kept apart from the page images, always at full size.
    pub thumb: bool,
    /// A photograph left as it was taken, without the shade for the new tab page's text.
    pub plain: bool,
}

/// Width of the settings thumbnails' images.
const THUMB_WIDTH: u32 = 192;

/// Widest page photograph made: the bundled ones are no larger.
const PHOTO_MAX: u32 = 3840;

/// Physical pixels per DIP (x 1000) of the window drawn last.
static SCALE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1000);

/// Remembers the scale factor, so tiles are made at the pixels they cover.
pub(crate) fn note_scale(sf: f32) {
    SCALE.store((sf.clamp(0.5, 8.0) * 1000.0).round() as u32, std::sync::atomic::Ordering::Relaxed);
}

impl Spec {
    /// A page background. `aspect` (width / height of the page) is bucketed so a resize does not
    /// remake the image for every pixel; the painted image is stretched by at most a few percent.
    pub(crate) fn new(source: Source, bg: Hsla, accent: Hsla, dark: bool, aspect: f32, width: u32) -> Self {
        let b = gpui::Rgba::from(bg);
        let aspect = ((aspect.clamp(0.5, 4.0) * 20.0).round() / 20.0).max(0.5);
        let h = ((width as f32 / aspect).round() as u32).max(1);
        if source.photographic() {
            // One image whatever the theme.
            return Spec { source, bg: [0.0; 3], hue: 0.0, dark: true, w: width, h, thumb: false, plain: false };
        }
        Spec { source, bg: [b.r, b.g, b.b], hue: accent.h, dark, w: width, h, thumb: false, plain: false }
    }

    /// A photograph at exactly `w` x `h` physical pixels: painted one to one it loses nothing.
    pub(crate) fn photo(source: Source, w: u32, h: u32) -> Self {
        let k = (PHOTO_MAX as f32 / w.max(1) as f32).min(1.0);
        let fit = |v: u32| ((v as f32 * k).round() as u32).max(1);
        Spec { source, bg: [0.0; 3], hue: 0.0, dark: true, w: fit(w), h: fit(h), thumb: false, plain: false }
    }

    /// A photograph's tile of `w` x `h` DIP, at the pixels it covers on this screen.
    pub(crate) fn tile(source: Source, w: f32, h: f32) -> Self {
        let sf = SCALE.load(std::sync::atomic::Ordering::Relaxed) as f32 / 1000.0;
        Spec { thumb: true, ..Spec::photo(source, (w * sf).round() as u32, (h * sf).round() as u32) }
    }

    /// The same picture as it was taken, for a page that does not write over its middle.
    pub(crate) fn plain(self) -> Self {
        Spec { plain: true, ..self }
    }

    /// A settings thumbnail (Customize dialog, Settings > New tab).
    pub(crate) fn thumbnail(source: Source, bg: Hsla, accent: Hsla, dark: bool, aspect: f32) -> Self {
        Spec { thumb: true, ..Spec::new(source, bg, accent, dark, aspect, THUMB_WIDTH) }
    }

    /// How many page pixels one bitmap pixel covers each way: 2 for the page images of the
    /// styles that allow it (`Style::half_size`), else 1. Pictures are never reduced.
    fn stretch(&self) -> u32 {
        match self.source {
            Source::Generated(style) if !self.thumb && style.half_size(self.dark) => 2,
            _ => 1,
        }
    }

    /// The bitmap's size (GPUI stretches it over the page when painting).
    fn pixel_size(&self) -> (u32, u32) {
        let s = self.stretch();
        (self.w.div_ceil(s).max(1), self.h.div_ceil(s).max(1))
    }

    /// The same background in the same colours, at any size: what may stand in, stretched,
    /// while another size is made.
    pub(crate) fn same_look(&self, other: &Spec) -> bool {
        self.source == other.source && self.bg == other.bg && self.hue == other.hue && self.dark == other.dark && self.thumb == other.thumb && self.plain == other.plain
    }

    fn key(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut s = std::collections::hash_map::DefaultHasher::new();
        self.source.hash(&mut s);
        for v in self.bg {
            ((v * 255.0).round() as u32).hash(&mut s);
        }
        ((self.hue * 1000.0).round() as u32).hash(&mut s);
        (self.dark, self.w, self.h, self.thumb, self.plain).hash(&mut s);
        s.finish()
    }
}

/// A few values by key, the least recently used dropped first.
struct Lru<T> {
    max: usize,
    /// Oldest first.
    items: Vec<(u64, T)>,
}

impl<T: Clone> Lru<T> {
    const fn new(max: usize) -> Self {
        Lru { max, items: Vec::new() }
    }

    fn contains(&self, key: u64) -> bool {
        self.items.iter().any(|(k, _)| *k == key)
    }

    /// The value, now the most recently used.
    fn get(&mut self, key: u64) -> Option<T> {
        let i = self.items.iter().position(|(k, _)| *k == key)?;
        let item = self.items.remove(i);
        let value = item.1.clone();
        self.items.push(item);
        Some(value)
    }

    /// Stores the value as the most recently used, dropping the oldest beyond `max`.
    fn put(&mut self, key: u64, value: T) {
        self.items.retain(|(k, _)| *k != key);
        self.items.push((key, value));
        let over = self.items.len().saturating_sub(self.max);
        self.items.drain(..over);
    }
}

struct Cache {
    /// Page images (up to a few MB each): the one shown and the one before it, so a resize back
    /// and forth or a style tried and undone is not made again. A window keeps the image it
    /// shows itself (`BrowserWindow::ntp_bg`), so dropping it here never blanks a page.
    pages: Lru<Arc<RenderImage>>,
    /// Settings thumbnails (≈ 90 KB each).
    thumbs: Lru<Arc<RenderImage>>,
    pending: HashSet<u64>,
    failed: HashSet<u64>,
}

impl Cache {
    fn pool(&mut self, spec: &Spec) -> &mut Lru<Arc<RenderImage>> {
        if spec.thumb { &mut self.thumbs } else { &mut self.pages }
    }
}

/// Page images kept.
const PAGES_MAX: usize = 2;
/// Thumbnails kept: the scenes, the drawn styles, the daily one and the whole online
/// collection unfolded, with room to spare (more than are ever on screen at once, or
/// `thumbnail` would make them again every frame). Each is made only once it is shown.
const THUMBS_MAX: usize = 900;

fn cache() -> &'static Mutex<Cache> {
    static C: OnceLock<Mutex<Cache>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(Cache { pages: Lru::new(PAGES_MAX), thumbs: Lru::new(THUMBS_MAX), pending: HashSet::new(), failed: HashSet::new() }))
}

/// The finished image, if it was made (and is still kept).
pub(crate) fn cached(spec: &Spec) -> Option<Arc<RenderImage>> {
    let key = spec.key();
    cache().lock().ok()?.pool(spec).get(key)
}

/// Page photographs made so far -> whether text on them is dark (`make_room_for_text`).
fn inks() -> &'static Mutex<Lru<bool>> {
    static I: OnceLock<Mutex<Lru<bool>>> = OnceLock::new();
    I.get_or_init(|| Mutex::new(Lru::new(64)))
}

/// Whether text on this (finished) photograph is dark; `None` for drawn backgrounds.
pub(crate) fn dark_ink(spec: &Spec) -> Option<bool> {
    if !spec.source.photographic() {
        return None;
    }
    Some(inks().lock().ok().and_then(|mut i| i.get(spec.key())).unwrap_or(false))
}

/// The picture could not be read (missing file, not an image).
pub(crate) fn failed(spec: &Spec) -> bool {
    cache().lock().is_ok_and(|c| c.failed.contains(&spec.key()))
}

/// Claims the job: true when nobody is making this image yet and it is not done or failed.
pub(crate) fn begin(spec: &Spec) -> bool {
    let key = spec.key();
    let Ok(mut c) = cache().lock() else { return false };
    if c.pending.contains(&key) || c.failed.contains(&key) || c.pool(spec).contains(key) {
        return false;
    }
    c.pending.insert(key);
    true
}

/// Makes the image (any thread) and stores it; `None` when a picture cannot be read.
pub(crate) fn make(spec: &Spec) -> Option<Arc<RenderImage>> {
    let key = spec.key();
    let (w, h) = spec.pixel_size();
    let bgra = match &spec.source {
        Source::Generated(style) => Some(to_bgra(&pixels(*style, spec.bg, spec.hue, spec.dark, w, h))),
        Source::Photo(id) => crate::scene_photos::jpeg(id, spec.thumb).and_then(|bytes| cover(bytes, w, h)),
        Source::Small(id) => crate::online_photos::thumb(id).and_then(|bytes| cover(bytes, w, h)),
        Source::Picture(path) => picture(path, w, h),
    };
    let bgra = bgra.map(|mut px| {
        if spec.source.photographic() && !spec.thumb && !spec.plain {
            let dark_ink = make_room_for_text(&mut px, w, h);
            if let Ok(mut inks) = inks().lock() {
                inks.put(key, dark_ink);
            }
        }
        px
    });
    let img = bgra.map(|data| {
        let buf = image::RgbaImage::from_raw(w, h, data).expect("buffer matches its size");
        Arc::new(RenderImage::new(smallvec::smallvec![image::Frame::new(buf)]))
    });
    if let Ok(mut c) = cache().lock() {
        c.pending.remove(&key);
        match &img {
            Some(i) => c.pool(spec).put(key, i.clone()),
            None => {
                c.failed.insert(key);
            }
        }
    }
    img
}

/// A small image now (settings thumbnails): made on the calling thread when missing.
pub(crate) fn thumbnail(spec: &Spec) -> Option<Arc<RenderImage>> {
    if let Some(i) = cached(spec) {
        return Some(i);
    }
    if failed(spec) {
        return None;
    }
    make(spec)
}

/// Picture files accepted (by extension; the decoder checks the content).
pub(crate) fn is_picture(path: &std::path::Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "png" | "jpg" | "jpeg" | "webp"))
}

/// Largest picture file read (bytes).
const PICTURE_MAX: u64 = 40 * 1024 * 1024;
/// Most pixels a picture may have (decoded it takes 4 bytes each): 100 megapixels.
const PICTURE_MAX_PIXELS: u64 = 100_000_000;
/// The longest side kept in the profile's copy; bigger pictures are scaled down on import, so
/// every later decode is cheap and no window needs more.
const IMPORT_MAX_SIDE: u32 = 3840;

/// Why a picture could not become the wallpaper.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ImportError {
    /// Not a PNG, JPEG or WebP file.
    NotPicture,
    /// The file is larger than 40 MB.
    TooLarge,
    /// More than 100 megapixels.
    TooManyPixels,
    /// The file could not be read or copied.
    Unreadable,
    /// The content is not a picture the decoder understands.
    Corrupt,
}

impl ImportError {
    /// A sentence for the user.
    pub(crate) fn message(self) -> &'static str {
        match self {
            ImportError::NotPicture => "That file is not a PNG, JPEG or WebP picture.",
            ImportError::TooLarge => "That picture is larger than 40 MB. Choose a smaller one.",
            ImportError::TooManyPixels => "That picture is too large (over 100 megapixels). Choose a smaller one.",
            ImportError::Unreadable => "The picture could not be read.",
            ImportError::Corrupt => "That file could not be opened as a picture.",
        }
    }
}

/// `<settings folder>/Wallpapers`: where the user's pictures are copied to.
pub(crate) fn wallpapers_dir(settings_path: &std::path::Path) -> PathBuf {
    settings_path.parent().map(|d| d.join("Wallpapers")).unwrap_or_else(|| PathBuf::from("Wallpapers"))
}

/// Copies the user's picture into `dir` (made when missing) and returns the copy's path.
/// A picture longer than `IMPORT_MAX_SIDE` is scaled down and kept as a JPEG; others are copied
/// byte for byte. The name comes from the content, so choosing the same picture again keeps one
/// file. `old` (the previous copy) is deleted when it lives in `dir` and is not the new file.
/// Nothing panics: every failure is an `ImportError`.
pub(crate) fn import_picture(src: &std::path::Path, dir: &std::path::Path, old: &str) -> Result<PathBuf, ImportError> {
    if !is_picture(src) {
        return Err(ImportError::NotPicture);
    }
    let len = std::fs::metadata(src).map_err(|_| ImportError::Unreadable)?.len();
    if len > PICTURE_MAX {
        return Err(ImportError::TooLarge);
    }
    let bytes = std::fs::read(src).map_err(|_| ImportError::Unreadable)?;
    let reader = image::ImageReader::new(std::io::Cursor::new(&bytes)).with_guessed_format().map_err(|_| ImportError::Corrupt)?;
    let (iw, ih) = reader.into_dimensions().map_err(|_| ImportError::Corrupt)?;
    if u64::from(iw) * u64::from(ih) > PICTURE_MAX_PIXELS {
        return Err(ImportError::TooManyPixels);
    }
    let (data, ext) = if iw.max(ih) > IMPORT_MAX_SIDE {
        let img = image::load_from_memory(&bytes).map_err(|_| ImportError::Corrupt)?;
        let small = img.resize(IMPORT_MAX_SIDE, IMPORT_MAX_SIDE, image::imageops::FilterType::Lanczos3).to_rgb8();
        let mut out = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 93).encode_image(&small).map_err(|_| ImportError::Corrupt)?;
        (out, "jpg")
    } else {
        image::load_from_memory(&bytes).map_err(|_| ImportError::Corrupt)?;
        let ext = match src.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).as_deref() {
            Some("jpg" | "jpeg") => "jpg",
            Some("webp") => "webp",
            _ => "png",
        };
        (bytes, ext)
    };
    std::fs::create_dir_all(dir).map_err(|_| ImportError::Unreadable)?;
    let dest = dir.join(format!("wallpaper-{:016x}.{ext}", content_hash(&data)));
    if !dest.exists() {
        let tmp = dir.join("wallpaper.tmp");
        std::fs::write(&tmp, &data).map_err(|_| ImportError::Unreadable)?;
        std::fs::rename(&tmp, &dest).map_err(|_| {
            let _ = std::fs::remove_file(&tmp);
            ImportError::Unreadable
        })?;
    }
    remove_old_copy(old, dir, &dest);
    Ok(dest)
}

fn content_hash(data: &[u8]) -> u64 {
    // FNV-1a: a stable name, not a security measure.
    data.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3))
}

/// Deletes `old` when it is one of our copies in `dir` (never a file elsewhere) and not `keep`.
fn remove_old_copy(old: &str, dir: &std::path::Path, keep: &std::path::Path) {
    let old = std::path::Path::new(old.trim());
    if old == keep || old.as_os_str().is_empty() || old.parent() != Some(dir) {
        return;
    }
    if old.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("wallpaper-")) {
        let _ = std::fs::remove_file(old);
    }
}

/// Opens the system file dialog and makes the chosen picture the Home wallpaper: copied into the
/// profile's `Wallpapers` folder (the previous copy is removed), then `custom_background` and
/// `background = Custom` are saved. A failure shows a toast and changes nothing. `done` runs
/// after a successful change (to refresh the view).
pub(crate) fn choose_picture(cx: &mut gpui::App, done: impl Fn(&mut gpui::App) + 'static) {
    let rx = cx.prompt_for_paths(gpui::PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some("Use as background".into()) });
    cx.spawn(async move |cx| {
        let Ok(Ok(Some(paths))) = rx.await else { return };
        let Some(src) = paths.into_iter().next() else { return };
        let Ok((dir, old)) = cx.update(|cx| (wallpapers_dir(&crate::app::settings_path(cx)), crate::app::settings(cx).new_tab.custom_background.clone())) else { return };
        let job = cx.background_executor().spawn(async move { import_picture(&src, &dir, &old) });
        let result = job.await;
        let _ = cx.update(|cx| match result {
            Ok(path) => {
                let path = path.to_string_lossy().into_owned();
                crate::app::update_settings(cx, |s| {
                    s.new_tab.show_background = true;
                    s.new_tab.background = NtpBackground::Custom;
                    s.new_tab.custom_background = path;
                });
                done(cx);
            }
            Err(e) => crate::toast::show(cx, e.message(), crate::toast::ToastKind::Error, None),
        });
    })
    .detach();
}

/// The user's picture, centre-cropped to `w` x `h` and scaled, as BGRA.
fn picture(path: &std::path::Path, w: u32, h: u32) -> Option<Vec<u8>> {
    if !is_picture(path) || std::fs::metadata(path).ok()?.len() > PICTURE_MAX {
        return None;
    }
    cover(&std::fs::read(path).ok()?, w, h)
}

/// An encoded picture, centre-cropped to `w` x `h` and scaled, as BGRA.
fn cover(bytes: &[u8], w: u32, h: u32) -> Option<Vec<u8>> {
    // Never decode a picture that would take more than ~400 MB.
    let (pw, ph) = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().ok()?.into_dimensions().ok()?;
    if u64::from(pw) * u64::from(ph) > PICTURE_MAX_PIXELS {
        return None;
    }
    let img = image::load_from_memory(bytes).ok()?.to_rgba8();
    let (iw, ih) = img.dimensions();
    if iw == 0 || ih == 0 {
        return None;
    }
    // Lanczos over the largest centred crop with the target's shape: fine detail stays sharp.
    use fast_image_resize::{FilterType, PixelType, ResizeAlg, ResizeOptions, Resizer, images::{Image, ImageRef}};
    let src = ImageRef::new(iw, ih, img.as_raw(), PixelType::U8x4).ok()?;
    let mut dst = Image::new(w, h, PixelType::U8x4);
    let opts = ResizeOptions::new().resize_alg(ResizeAlg::Convolution(FilterType::Lanczos3)).fit_into_destination(None).use_alpha(false);
    Resizer::new().resize(&src, &mut dst, &opts).ok()?;
    let mut out = dst.into_vec();
    for px in out.as_chunks_mut::<4>().0 {
        px.swap(0, 2);
    }
    Some(out)
}

/// The picture as a small RGB (0..1) sample, for the accent extraction.
pub(crate) fn sample_picture(path: &std::path::Path, w: u32, h: u32) -> Option<Vec<[f32; 3]>> {
    let bgra = picture(path, w, h)?;
    Some(bgra.as_chunks::<4>().0.iter().map(|p| [f32::from(p[2]) / 255.0, f32::from(p[1]) / 255.0, f32::from(p[0]) / 255.0]).collect())
}

/// How much of the page colour lies over the image at (x, y) (x in 0..aspect, y in 0..1): a soft
/// oval behind the clock and the date.
fn clock_veil(x: f32, y: f32, aspect: f32) -> f32 {
    let (sx, sy) = ((x - aspect * 0.5) / 0.5, (y - 0.24) / 0.16);
    (-(sx * sx + sy * sy)).exp()
}

/// Photographs brighter than this in the middle take dark text instead of being darkened.
const DARK_INK_FROM: f32 = 0.42;
/// Most a part of a photograph is darkened or lightened.
const SHADE_MAX: f32 = 0.6;

/// Part of the page that carries text, as an oval in page heights around the middle column, with
/// the brightest background white text reads on there and the darkest for dark text.
struct TextArea {
    y: f32,
    rx: f32,
    ry: f32,
    white_max: f32,
    dark_min: f32,
}

/// The clock: large figures, 3:1 is enough (WCAG 1.4.3).
const CLOCK_AREA: TextArea = TextArea { y: 0.30, rx: 0.36, ry: 0.13, white_max: 0.28, dark_min: 0.24 };
/// The date and the names under the favourites: 16 px and smaller, 4.5:1.
const SMALL_AREA: TextArea = TextArea { y: 0.57, rx: 0.40, ry: 0.21, white_max: 0.18, dark_min: 0.30 };

impl TextArea {
    /// Distance (squared) from the middle of the area, 1 at its edge.
    fn dist(&self, xi: u32, yi: u32, w: u32, h: u32) -> f32 {
        let (x, y) = (xi as f32 / h as f32, yi as f32 / h as f32);
        let (sx, sy) = ((x - w as f32 / h as f32 * 0.5) / self.rx, (y - self.y) / self.ry);
        sx * sx + sy * sy
    }

    /// The luminances found in the area, sorted.
    fn luminances(&self, px: &[u8], w: u32, h: u32) -> Vec<f32> {
        let step = (w / 96).max(1) as usize;
        let mut lum = Vec::new();
        for yi in (0..h).step_by(step) {
            for xi in (0..w).step_by(step) {
                if self.dist(xi, yi, w, h) <= 1.0 {
                    let i = ((yi * w + xi) * 4) as usize;
                    lum.push(crate::accent::luminance([2, 1, 0].map(|c| f32::from(px[i + c]) / 255.0)));
                }
            }
        }
        lum.sort_by(f32::total_cmp);
        lum
    }
}

/// Makes the parts of a photograph (BGRA) that carry text quiet enough for it: measures how
/// bright each is, then darkens it (or lightens it, for dark text) by just what is missing, as
/// a soft oval that reads as the photograph's own light. One that is dark enough already is left
/// as it was taken. Returns whether text on it is dark.
fn make_room_for_text(px: &mut [u8], w: u32, h: u32) -> bool {
    let whole = TextArea { y: 0.45, rx: 0.62, ry: 0.36, ..SMALL_AREA }.luminances(px, w, h);
    let dark_ink = whole.get(whole.len() / 2).is_some_and(|m| *m > DARK_INK_FROM);
    // How much black (white) brings the bright (dark) end to the limit, in gamma space.
    let gamma = |y: f32| y.max(0.0).powf(1.0 / 2.2);
    let target = if dark_ink { 255.0 } else { 0.0 };
    for area in [CLOCK_AREA, SMALL_AREA] {
        let lum = area.luminances(px, w, h);
        if lum.is_empty() {
            continue;
        }
        let at = |q: f32| lum[((lum.len() - 1) as f32 * q) as usize];
        let strength = if dark_ink {
            let v = gamma(at(0.1));
            (gamma(area.dark_min) - v) / (1.0 - v).max(0.01)
        } else {
            1.0 - gamma(area.white_max) / gamma(at(0.9)).max(0.01)
        };
        // The oval has faded a little where the outer text sits.
        let strength = (strength * 1.25).clamp(0.0, SHADE_MAX);
        if strength < 0.01 {
            continue;
        }
        // exp(-(x² + y²) / 2) is the product of a column's share and a row's.
        let fall = |d: f32| (-0.5 * d * d).exp();
        let columns: Vec<f32> = (0..w).map(|xi| fall((xi as f32 - w as f32 * 0.5) / h as f32 / area.rx)).collect();
        for (yi, row) in px.chunks_exact_mut(w as usize * 4).enumerate() {
            let k_row = strength * fall((yi as f32 / h as f32 - area.y) / area.ry);
            if k_row < 0.004 {
                continue;
            }
            for (xi, (p, column)) in row.as_chunks_mut::<4>().0.iter_mut().zip(&columns).enumerate() {
                let k = k_row * column;
                if k < 0.004 {
                    continue;
                }
                // Half a level of noise, so the soft edge never shows as bands.
                let n = hash(xi as i32, yi as i32, 7) - 0.5;
                for c in &mut p[..3] {
                    let v = f32::from(*c);
                    *c = (v + (target - v) * k + n).round().clamp(0.0, 255.0) as u8;
                }
            }
        }
    }
    dark_ink
}

fn to_bgra(px: &[[f32; 3]]) -> Vec<u8> {
    let c = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    let mut out = Vec::with_capacity(px.len() * 4);
    for p in px {
        out.extend_from_slice(&[c(p[2]), c(p[1]), c(p[0]), 255]);
    }
    out
}

// ---- generated styles -------------------------------------------------------------------------
//
// Coordinates: x in 0..aspect, y in 0..1 (y down). Every style is a pure function of its inputs.

fn hsl(h: f32, s: f32, l: f32) -> [f32; 3] {
    let c = gpui::Rgba::from(gpui::hsla(h.rem_euclid(1.0), s, l, 1.0));
    [c.r, c.g, c.b]
}

fn mix(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}

fn hash(ix: i32, iy: i32, seed: u32) -> f32 {
    let mut h = (ix as u32).wrapping_mul(0x8DA6_B343) ^ (iy as u32).wrapping_mul(0xD816_3841) ^ seed.wrapping_mul(0xCB1A_B31F);
    h ^= h >> 13;
    h = h.wrapping_mul(0x5BD1_E995);
    h ^= h >> 15;
    (h & 0x00FF_FFFF) as f32 / 16_777_215.0
}

/// Smooth value noise, -1..1.
fn noise(x: f32, y: f32, seed: u32) -> f32 {
    let (x0, y0) = (x.floor(), y.floor());
    let (fx, fy) = (x - x0, y - y0);
    let (sx, sy) = (fx * fx * (3.0 - 2.0 * fx), fy * fy * (3.0 - 2.0 * fy));
    let (ix, iy) = (x0 as i32, y0 as i32);
    let a = hash(ix, iy, seed);
    let b = hash(ix + 1, iy, seed);
    let c = hash(ix, iy + 1, seed);
    let d = hash(ix + 1, iy + 1, seed);
    let top = a + (b - a) * sx;
    let bottom = c + (d - c) * sx;
    (top + (bottom - top) * sy) * 2.0 - 1.0
}

fn fbm(x: f32, y: f32, seed: u32, octaves: u32) -> f32 {
    let (mut sum, mut amp, mut freq, mut norm) = (0.0, 1.0, 1.0, 0.0);
    for o in 0..octaves {
        sum += noise(x * freq, y * freq, seed + o * 17) * amp;
        norm += amp;
        amp *= 0.5;
        freq *= 2.03;
    }
    sum / norm
}

/// The ground of Nero's wallpapers in Light mode: the default tone's page colour (Tide).
const LIGHT_GROUND: [f32; 3] = [0x21 as f32 / 255.0, 0x2E as f32 / 255.0, 0x42 as f32 / 255.0];

/// RGB (0..1) pixels, row-major.
pub(crate) fn pixels(style: Style, bg: [f32; 3], hue: f32, dark: bool, w: u32, h: u32) -> Vec<[f32; 3]> {
    // Nero's wallpapers are drawn on the page's tone (no clock veil: the page's shade does that),
    // with only a little grain against banding. Light has no dark tone of its own: it takes the
    // default one.
    let base = if dark { bg } else { LIGHT_GROUND };
    let fixed = match style {
        Style::Nero => Some(nero_wall(base, w, h)),
        Style::Dune => Some(dune_wall(base, w, h)),
        Style::Silk => Some(silk_wall(base, w, h)),
        // Eclipse and Contours as in the prototype (the old settings values map onto them).
        Style::Eclipse => Some(eclipse_wall(base, w, h)),
        Style::Contours => Some(contour_wall(base, w, h)),
        Style::Ambient => Some(ambient_wall(bg, hue, w, h)),
        _ => None,
    };
    if let Some(mut px) = fixed {
        for (i, p) in px.iter_mut().enumerate() {
            let (xi, yi) = ((i as u32 % w) as i32, (i as u32 / w) as i32);
            let g = (hash(xi, yi, 99) - 0.5) * 0.008;
            *p = [(p[0] + g).clamp(0.0, 1.0), (p[1] + g).clamp(0.0, 1.0), (p[2] + g).clamp(0.0, 1.0)];
        }
        return px;
    }
    let mut px = match style {
        Style::Nero | Style::Dune | Style::Silk | Style::Eclipse | Style::Contours | Style::Ambient => unreachable!("handled above"),
        Style::Aurora => aurora(bg, hue, dark, w, h),
        Style::Waves => waves(bg, hue, dark, w, h),
        Style::Rings => rings(bg, hue, dark, w, h),
    };
    finish(&mut px, bg, dark, w, h, style);
    px
}

/// Shared last pass: a veil behind the clock (upper middle) so the time stays legible, a
/// vignette on dark themes and a little grain against banding.
fn finish(px: &mut [[f32; 3]], bg: [f32; 3], dark: bool, w: u32, h: u32, style: Style) {
    let aspect = w as f32 / h as f32;
    let veil_strength = match style {
        Style::Rings | Style::Waves => 0.8,
        Style::Aurora => 0.6,
        Style::Nero | Style::Dune | Style::Silk | Style::Eclipse | Style::Contours | Style::Ambient => 0.0,
    };
    for yi in 0..h {
        for xi in 0..w {
            let (x, y) = (xi as f32 / h as f32, yi as f32 / h as f32);
            let i = (yi * w + xi) as usize;
            let mut c = px[i];
            c = mix(c, bg, veil_strength * clock_veil(x, y, aspect));
            if dark {
                let (ux, uy) = (x / aspect - 0.5, y - 0.5);
                let v = 1.0 - 0.4 * (ux * ux + uy * uy);
                c = [c[0] * v, c[1] * v, c[2] * v];
            }
            let g = (hash(xi as i32, yi as i32, 99) - 0.5) * 0.012;
            px[i] = [(c[0] + g).clamp(0.0, 1.0), (c[1] + g).clamp(0.0, 1.0), (c[2] + g).clamp(0.0, 1.0)];
        }
    }
}

/// Soft colour fields drifting into each other (a warped mesh of five glows).
fn aurora(bg: [f32; 3], hue: f32, dark: bool, w: u32, h: u32) -> Vec<[f32; 3]> {
    let a = w as f32 / h as f32;
    // Analogous, cool-leaning hues from the accent: light adds up (dark) or washes over the
    // page (light) instead of averaging, which turned mixed hues muddy.
    let (s, l) = if dark { (0.85, 0.42) } else { (0.75, 0.72) };
    let blobs = [
        (0.10 * a, 0.02, 0.60, hsl(hue, s, l)),
        (0.80 * a, 0.10, 0.50, hsl(hue + 0.22, s, l)),
        (0.58 * a, 1.02, 0.62, hsl(hue + 0.40, s, l)),
        (-0.02 * a, 0.92, 0.48, hsl(hue + 0.55, s, l)),
        (1.02 * a, 0.80, 0.44, hsl(hue + 0.12, s, l)),
    ];
    let mut out = Vec::with_capacity((w * h) as usize);
    for yi in 0..h {
        for xi in 0..w {
            let (x, y) = (xi as f32 / h as f32, yi as f32 / h as f32);
            let wx = x + 0.25 * fbm(x * 1.3, y * 1.3, 11, 3);
            let wy = y + 0.25 * fbm(x * 1.3 + 7.3, y * 1.3 - 2.1, 23, 3);
            // Faint vertical curtains, as in a real aurora.
            let curtain = 0.78 + 0.22 * (wx * 26.0 + 5.0 * fbm(x * 2.0, y * 0.6, 31, 2)).sin();
            let mut c = bg;
            for &(bx, by, r, col) in &blobs {
                let d2 = ((wx - bx).powi(2) + (wy - by).powi(2)) / (r * r);
                let k = (-d2).exp() * curtain;
                if dark {
                    c = [c[0] + col[0] * k * 0.6, c[1] + col[1] * k * 0.6, c[2] + col[2] * k * 0.6];
                } else {
                    c = mix(c, col, (k * 0.6).min(1.0));
                }
            }
            out.push(c);
        }
    }
    out
}

/// Silk: many thin lines bending together, colour drifting along them.
fn waves(bg: [f32; 3], hue: f32, dark: bool, w: u32, h: u32) -> Vec<[f32; 3]> {
    let hf = h as f32;
    let mut acc = vec![[0.0f32; 3]; (w * h) as usize];
    let mut alpha = vec![0.0f32; (w * h) as usize];
    const N: usize = 64;
    for xi in 0..w {
        let x = xi as f32 / hf;
        for i in 0..N {
            let t = i as f32 / (N - 1) as f32;
            let y = 0.62 + (t - 0.5) * 0.46 + 0.17 * (1.25 * x + 0.4 + t * 1.9).sin() + 0.06 * (2.9 * x - 1.3 + t * 3.4).sin();
            let centre = y * hf;
            let bright = 0.25 + 0.75 * (std::f32::consts::PI * t).sin();
            let c = hsl(hue + 0.32 * (t - 0.5) + 0.08 * (x * 1.7).sin(), 0.7, if dark { 0.62 } else { 0.5 });
            // A crisp 1 px core and a faint wide glow.
            let (lo, hi) = ((centre - 14.0).floor().max(0.0) as i64, (centre + 14.0).ceil().min(hf - 1.0) as i64);
            for yi in lo..=hi {
                let d = yi as f32 - centre;
                let a = bright * (0.55 * (-(d / 0.9).powi(2)).exp() + 0.035 * (-(d / 9.0).powi(2)).exp());
                let k = (yi as u32 * w + xi) as usize;
                acc[k] = [acc[k][0] + c[0] * a, acc[k][1] + c[1] * a, acc[k][2] + c[2] * a];
                alpha[k] += a;
            }
        }
    }
    acc.iter()
        .zip(alpha.iter())
        .map(|(c, &a)| {
            if a <= 0.0 {
                return bg;
            }
            let col = [c[0] / a, c[1] / a, c[2] / a];
            if dark {
                let k = a.min(1.6);
                [bg[0] + col[0] * k * 0.8, bg[1] + col[1] * k * 0.8, bg[2] + col[2] * k * 0.8]
            } else {
                mix(bg, col, (a * 0.7).min(0.85))
            }
        })
        .collect()
}

/// Glowing rings with a slow hue drift (0.4.1's background).
fn rings(bg: [f32; 3], hue: f32, dark: bool, w: u32, h: u32) -> Vec<[f32; 3]> {
    let aspect = w as f32 / h as f32;
    let rings: [(f32, f32, f32, f32, f32, f32); 3] =
        [(0.45, -1.05, 1.32, 0.020, 0.0, 1.0), (0.45, -1.05, 1.43, 0.008, 1.3, 0.5), (aspect + 0.05, 2.05, 1.38, 0.024, 2.4, 0.9)];
    let mut out = Vec::with_capacity((w * h) as usize);
    for yi in 0..h {
        for xi in 0..w {
            let (x, y) = (xi as f32 / h as f32, yi as f32 / h as f32);
            let mut c = bg;
            for &(cx, cy, r, cw, phase, strength) in &rings {
                let (dx, dy) = (x - cx, y - cy);
                let d = (dx * dx + dy * dy).sqrt() - r;
                let glow_w = cw * 6.0;
                if d.abs() > glow_w * 3.0 {
                    continue;
                }
                let core = (-(d / cw).powi(2)).exp();
                let glow = (-(d / glow_w).powi(2)).exp() * 0.35;
                let theta = dy.atan2(dx);
                let ring = hsl(hue + 0.22 * (theta * 4.0 + phase).sin() + 0.12 * (d / cw).clamp(-3.0, 3.0), 0.62, if dark { 0.60 } else { 0.52 });
                let a = (core * 0.85 + glow) * strength;
                if dark {
                    let spec = (-(d / (cw * 0.35)).powi(2)).exp() * 0.55 * strength;
                    c = [c[0] + ring[0] * a + spec, c[1] + ring[1] * a + spec, c[2] + ring[2] * a + spec];
                } else {
                    c = mix(c, ring, (a * 0.55).min(1.0));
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

    fn lum(c: [f32; 3]) -> f32 {
        0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
    }

    #[test]
    fn every_style_lights_up_and_keeps_the_clock_quiet() {
        let (w, h) = (160, 100);
        for dark in [true, false] {
            let bg = if dark { [0.05, 0.05, 0.06] } else { [0.97, 0.96, 0.94] };
            for style in STYLES {
                // Eclipse and Contours are fixed dark pictures now (as in the Nero prototype).
                if !dark && matches!(style, Style::Eclipse | Style::Contours) {
                    continue;
                }
                let px = pixels(style, bg, 0.21, dark, w, h);
                assert_eq!(px.len(), (w * h) as usize);
                // Something visible somewhere…
                let spread = px.iter().map(|&c| (lum(c) - lum(bg)).abs()).fold(0.0, f32::max);
                assert!(spread > 0.15, "{style:?} dark={dark}: flat ({spread})");
                // …and the clock's spot stays near the page colour.
                let clock = px[((h * 24 / 100) * w + w / 2) as usize];
                assert!((lum(clock) - lum(bg)).abs() < 0.2, "{style:?} dark={dark}: busy clock spot {clock:?}");
            }
        }
    }

    /// Writes every style to PNG files for a look (`VEIL_BG_PREVIEW=<dir>`; run with `--ignored`).
    #[test]
    #[ignore]
    fn write_previews() {
        let Ok(dir) = std::env::var("VEIL_BG_PREVIEW") else { return };
        let (w, h) = (1280, 720);
        for (dark, bg, name) in [(true, [0.043, 0.043, 0.047], "dark"), (false, [0.965, 0.961, 0.949], "light")] {
            for style in STYLES.into_iter().chain([Style::Nero, Style::Dune, Style::Silk]) {
                let px = pixels(style, bg, 0.21, dark, w, h);
                let img = image::RgbImage::from_fn(w, h, |x, y| {
                    let c = px[(y * w + x) as usize];
                    image::Rgb([(c[0] * 255.0) as u8, (c[1] * 255.0) as u8, (c[2] * 255.0) as u8])
                });
                img.save(format!("{dir}/{}-{name}.png", style.label())).unwrap();
            }
        }
    }

    /// Full size against half size, both stretched to a large page as the GPU does (bilinear):
    /// three crops per style and theme, full size left, half size right, enlarged 2x, plus the
    /// difference in 0..255 levels (`VEIL_BG_PREVIEW=<dir>`; run with `--ignored --nocapture`).
    #[test]
    #[ignore]
    fn write_half_size_comparison() {
        let Ok(dir) = std::env::var("VEIL_BG_PREVIEW") else { return };
        // The large bucket (1920 wide, 16:10) on a page about 2400 px wide: the worst stretch.
        let (w, h, dw, dh) = (1920u32, 1200u32, 2400u32, 1500u32);
        let rgb = |px: &[[f32; 3]], w: u32, h: u32| {
            let c = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
            image::RgbImage::from_fn(w, h, |x, y| {
                let p = px[(y * w + x) as usize];
                image::Rgb([c(p[0]), c(p[1]), c(p[2])])
            })
        };
        let shown = |img: &image::RgbImage| image::imageops::resize(img, dw, dh, image::imageops::FilterType::Triangle);
        for (dark, bg, name) in [(true, [0.043, 0.043, 0.047], "dark"), (false, [0.965, 0.961, 0.949], "light")] {
            for style in STYLES {
                let full = shown(&rgb(&pixels(style, bg, 0.21, dark, w, h), w, h));
                let half = shown(&rgb(&pixels(style, bg, 0.21, dark, w / 2, h / 2), w / 2, h / 2));
                let mut diffs: Vec<u8> = full.as_raw().iter().zip(half.as_raw()).map(|(a, b)| a.abs_diff(*b)).collect();
                let mean = diffs.iter().map(|&d| f64::from(d)).sum::<f64>() / diffs.len() as f64;
                diffs.sort_unstable();
                let p99 = diffs[diffs.len() * 99 / 100];
                let p999 = diffs[diffs.len() * 999 / 1000];
                eprintln!("{}-{name}: mean {mean:.2}, p99 {p99}, p99.9 {p999}, max {}", style.label(), diffs[diffs.len() - 1]);
                let (cw, ch) = (400u32, 250u32);
                let crops = [(0.5, 0.74), (0.25, 0.3), (0.8, 0.72)];
                let mut sheet = image::RgbImage::from_pixel(cw * 4 + 16, (ch * 2 + 16) * 3, image::Rgb([255, 0, 255]));
                for (i, (fx, fy)) in crops.into_iter().enumerate() {
                    let x = ((dw as f32 * fx) as u32 - cw / 2).min(dw - cw);
                    let y = ((dh as f32 * fy) as u32 - ch / 2).min(dh - ch);
                    for (j, src) in [&full, &half].into_iter().enumerate() {
                        let crop = image::imageops::crop_imm(src, x, y, cw, ch).to_image();
                        let big = image::imageops::resize(&crop, cw * 2, ch * 2, image::imageops::FilterType::Nearest);
                        image::imageops::replace(&mut sheet, &big, i64::from(j as u32 * (cw * 2 + 16)), i64::from(i as u32 * (ch * 2 + 16)));
                    }
                }
                sheet.save(format!("{dir}/cmp-{}-{name}.png", style.label())).unwrap();
                // The same at 1:1 (as on screen): the upper half of the page, full size on top.
                let (cw, ch) = (1600u32, 560u32);
                let mut sheet = image::RgbImage::from_pixel(cw, ch * 2 + 16, image::Rgb([255, 0, 255]));
                for (j, src) in [&full, &half].into_iter().enumerate() {
                    let crop = image::imageops::crop_imm(src, (dw - cw) / 2, 200, cw, ch).to_image();
                    image::imageops::replace(&mut sheet, &crop, 0, i64::from(j as u32 * (ch + 16)));
                }
                sheet.save(format!("{dir}/cmp1-{}-{name}.png", style.label())).unwrap();
            }
        }
    }

    #[test]
    #[ignore = "timing, run by hand"]
    fn time_a_scene() {
        let bytes = crate::scene_photos::jpeg("canyon", false).unwrap();
        for w in [1280, 1920, 2560, 3840] {
            let t = std::time::Instant::now();
            let mut px = cover(bytes, w, w * 10 / 17).unwrap();
            let a = t.elapsed();
            make_room_for_text(&mut px, w, w * 10 / 17);
            println!("{w}: decode and crop {a:?}, all {:?}", t.elapsed());
        }
    }

    #[test]
    fn photographs_make_room_for_text() {
        let solid = |v: u8| [v, v, v, 255].repeat(160 * 100);
        let middle = |px: &[u8]| {
            let i = (57 * 160 + 80) * 4;
            crate::accent::luminance([2, 1, 0].map(|c| f32::from(px[i + c]) / 255.0))
        };
        // Dark already: untouched, white text.
        let mut night = solid(40);
        assert!(!make_room_for_text(&mut night, 160, 100));
        assert_eq!(night, solid(40));
        // Mid grey is darkened until white reads on it, and only in the middle.
        let mut mid = solid(150);
        assert!(!make_room_for_text(&mut mid, 160, 100));
        assert!(1.05 / (middle(&mid) + 0.05) >= 4.5, "{}", middle(&mid));
        assert!(mid[0] > 125, "the corner stays: {}", mid[0]);
        // A snow field takes dark text.
        let mut snow = solid(235);
        assert!(make_room_for_text(&mut snow, 160, 100));
    }

    #[test]
    fn text_reads_on_every_scene() {
        for s in veil_core::scenes::SCENES {
            let spec = Spec::new(Source::Photo(s.id), gpui::black(), gpui::white(), true, 1.7, 640);
            assert!(make(&spec).is_some(), "{}", s.id);
            let dark = dark_ink(&spec).unwrap();
            assert_eq!(dark, s.mode == veil_core::settings::NeroMode::Light, "{}: light scenes take dark text, dark ones white", s.id);
        }
    }

    #[test]
    fn sources_and_specs() {
        let mut st = veil_core::settings::Settings::default();
        assert_eq!(source_of(&st), Some(Source::Photo("ridge")));
        st.new_tab.background = NtpBackground::PhotoDaily;
        assert!(matches!(source_of(&st), Some(Source::Photo(_))));
        st.new_tab.background = NtpBackground::Waves;
        assert_eq!(source_of(&st), Some(Source::Generated(Style::Waves)));
        assert_eq!(source(NtpBackground::None, ""), None);
        assert_eq!(source(NtpBackground::Waves, ""), Some(Source::Generated(Style::Waves)));
        assert!(matches!(source(NtpBackground::Custom, ""), Some(Source::Generated(_))));
        assert_eq!(source(NtpBackground::Custom, " C:/a.png "), Some(Source::Picture(PathBuf::from("C:/a.png"))));
        let s = Spec::new(Source::Generated(Style::Aurora), gpui::black(), gpui::white(), true, 1.61, 1280);
        assert_eq!((s.w, s.h), (1280, 800));
        assert!(is_picture(std::path::Path::new("x/Y.JPG")) && !is_picture(std::path::Path::new("x/y.gif")));
    }

    #[test]
    fn soft_styles_are_made_at_half_size_on_the_page_only() {
        let (bg, accent) = (gpui::black(), gpui::white());
        let page = |source: Source, aspect: f32| Spec::new(source, bg, accent, true, aspect, 1280);
        for dark in [true, false] {
            for style in STYLES {
                let s = Spec { dark, ..page(Source::Generated(style), 1.6) };
                let half = style.half_size(dark);
                assert_eq!(s.pixel_size(), if half { (640, 400) } else { (1280, 800) }, "{style:?} dark={dark}");
                assert_eq!(s.stretch(), if half { 2 } else { 1 });
            }
        }
        // Soft styles only; Eclipse's 1 px rim, like the lines of Waves and Contours, needs every pixel.
        assert!(Style::Aurora.half_size(true) && Style::Rings.half_size(true));
        assert!(!Style::Eclipse.half_size(true) && !Style::Eclipse.half_size(false) && !Style::Waves.half_size(false) && !Style::Contours.half_size(false));
        // Odd sizes round up (the bitmap covers the whole page).
        let odd = page(Source::Generated(Style::Aurora), 1.75);
        assert_eq!((odd.w, odd.h), (1280, 731));
        assert_eq!(odd.pixel_size(), (640, 366));
        // The user's picture and thumbnails keep their size.
        assert_eq!(page(Source::Picture(PathBuf::from("C:/a.png")), 1.6).pixel_size(), (1280, 800));
        let thumb = Spec::thumbnail(Source::Generated(Style::Aurora), bg, accent, true, 1.6);
        assert_eq!((thumb.pixel_size(), thumb.stretch()), ((192, 120), 1));
        // Another size of the same background may stand in; another theme, style or kind may not.
        let small = Spec::new(Source::Generated(Style::Aurora), bg, accent, true, 1.2, 1920);
        assert!(small.same_look(&page(Source::Generated(Style::Aurora), 1.6)));
        assert!(!small.same_look(&page(Source::Generated(Style::Rings), 1.6)));
        assert!(!small.same_look(&Spec { dark: false, ..small.clone() }));
        assert!(!small.same_look(&Spec { thumb: true, ..small.clone() }));
        assert_ne!(small.key(), Spec { thumb: true, ..small.clone() }.key());
    }

    #[test]
    fn lru_drops_the_least_recently_used() {
        let mut l = Lru::new(2);
        l.put(1, "a");
        l.put(2, "b");
        assert_eq!(l.get(1), Some("a")); // 1 is now the most recent
        l.put(3, "c");
        assert!(l.contains(1) && l.contains(3) && !l.contains(2));
        assert_eq!(l.get(2), None);
        // Storing a key again replaces it and makes it the most recent.
        l.put(1, "A");
        l.put(4, "d");
        assert_eq!((l.get(1), l.get(3), l.get(4)), (Some("A"), None, Some("d")));
        assert_eq!(l.items.len(), 2);
    }

    #[test]
    fn the_cache_keeps_two_page_images_and_thumbnails_apart() {
        // A colour no other test uses, so the shared cache holds only this test's images.
        let bg = gpui::hsla(0.5, 0.3, 0.37, 1.0);
        let spec = |style: Style| Spec::new(Source::Generated(style), bg, gpui::white(), false, 1.6, 32);
        let (a, b, c) = (spec(Style::Aurora), spec(Style::Waves), spec(Style::Rings));
        let thumb = Spec::thumbnail(Source::Generated(Style::Aurora), bg, gpui::white(), false, 1.6);
        assert!(begin(&a) && !begin(&a), "claimed once");
        let img = make(&a).unwrap();
        assert_eq!(img.size(0), gpui::size(gpui::DevicePixels(16), gpui::DevicePixels(10)), "half size");
        assert!(!begin(&a), "done");
        make(&b);
        assert!(cached(&a).is_some()); // a is the most recent again
        make(&thumb);
        make(&c);
        assert!(cached(&b).is_none() && begin(&b), "b was dropped and can be made again");
        assert!(cached(&a).is_some() && cached(&c).is_some() && cached(&thumb).is_some());
    }

    #[test]
    fn a_missing_picture_fails_once_and_is_not_retried() {
        let s = Spec::new(Source::Picture(PathBuf::from("Z:/does/not/exist.png")), gpui::black(), gpui::white(), true, 1.6, 64);
        assert!(begin(&s));
        assert!(make(&s).is_none());
        assert!(failed(&s) && !begin(&s) && cached(&s).is_none());
    }

    #[test]
    fn pictures_are_cropped_to_cover() {
        let dir = std::env::temp_dir().join(format!("veil-bg-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("wide.png");
        // 40 x 10: left half red, right half blue; a 2:1 crop keeps the middle.
        let img = image::RgbaImage::from_fn(40, 10, |x, _| if x < 20 { image::Rgba([255, 0, 0, 255]) } else { image::Rgba([0, 0, 255, 255]) });
        img.save(&path).unwrap();
        let out = picture(&path, 20, 10).unwrap();
        assert_eq!(out.len(), 20 * 10 * 4);
        // BGRA: the first pixel is red (B=0, R=255), the last blue.
        assert_eq!((out[0], out[2]), (0, 255));
        assert_eq!((out[out.len() - 4], out[out.len() - 2]), (255, 0));
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("veil-bg-import-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn importing_copies_into_the_profile_and_replaces_the_old_copy() {
        let tmp = scratch("copy");
        let profile = tmp.join("Wallpapers");
        let a = tmp.join("a.png");
        let b = tmp.join("b.PNG");
        image::RgbaImage::from_fn(64, 40, |x, _| image::Rgba([x as u8 * 4, 10, 20, 255])).save(&a).unwrap();
        image::RgbaImage::from_fn(64, 40, |_, y| image::Rgba([10, y as u8 * 6, 20, 255])).save(&b).unwrap();
        let first = import_picture(&a, &profile, "").unwrap();
        assert_eq!(first.parent(), Some(profile.as_path()));
        assert!(first.exists() && is_picture(&first));
        // Same picture again: one file.
        assert_eq!(import_picture(&a, &profile, first.to_str().unwrap()).unwrap(), first);
        assert!(first.exists());
        // Another picture replaces it: the old copy is deleted, the user's original is not.
        let second = import_picture(&b, &profile, first.to_str().unwrap()).unwrap();
        assert!(second.exists() && !first.exists() && a.exists());
        // A path outside the profile is never deleted.
        let third = import_picture(&a, &profile, b.to_str().unwrap()).unwrap();
        assert!(b.exists() && third.exists());
        assert_eq!(std::fs::read_dir(&profile).unwrap().count(), 2);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn big_pictures_are_scaled_down_and_bad_files_are_refused() {
        let tmp = scratch("limits");
        let profile = tmp.join("Wallpapers");
        let big = tmp.join("big.png");
        image::RgbaImage::from_fn(4800, 100, |x, _| image::Rgba([(x % 256) as u8, 0, 0, 255])).save(&big).unwrap();
        let out = import_picture(&big, &profile, "").unwrap();
        assert_eq!(out.extension().and_then(|e| e.to_str()), Some("jpg"));
        let (w, h) = image::image_dimensions(&out).unwrap();
        assert_eq!(w, IMPORT_MAX_SIDE);
        assert!(h >= 1 && h < 100);
        // Not a picture by name, corrupt content, missing file.
        let txt = tmp.join("a.txt");
        std::fs::write(&txt, b"hello").unwrap();
        assert_eq!(import_picture(&txt, &profile, ""), Err(ImportError::NotPicture));
        let bad = tmp.join("bad.jpg");
        std::fs::write(&bad, b"this is not a jpeg").unwrap();
        assert_eq!(import_picture(&bad, &profile, ""), Err(ImportError::Corrupt));
        assert_eq!(import_picture(&tmp.join("none.png"), &profile, ""), Err(ImportError::Unreadable));
        // Every error has a sentence for the user.
        for e in [ImportError::NotPicture, ImportError::TooLarge, ImportError::TooManyPixels, ImportError::Unreadable, ImportError::Corrupt] {
            assert!(e.message().ends_with('.'));
        }
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn nero_styles_take_the_tone_and_map_to_the_settings() {
        for (bg, style) in [(NtpBackground::Nero, Style::Nero), (NtpBackground::Dune, Style::Dune), (NtpBackground::Silk, Style::Silk)] {
            assert_eq!(source(bg, ""), Some(Source::Generated(style)));
            assert_eq!(style.setting(), bg);
        }
        // Never near-black on a lighter tone, the same picture in Light whatever the page colour.
        let bg = [0x21 as f32 / 255.0, 0x28 as f32 / 255.0, 0x34 as f32 / 255.0];
        for style in [Style::Nero, Style::Dune, Style::Silk, Style::Eclipse, Style::Contours] {
            let mean = |bg| pixels(style, bg, 0.1, true, 48, 30).iter().map(|&c| lum(c)).sum::<f32>() / (48.0 * 30.0);
            assert!(mean(bg) > 0.7 * lum(bg), "{style:?}: {}", mean(bg));
            assert!(mean(bg) > mean([0.0; 3]), "{style:?}");
            assert_eq!(pixels(style, [0.9; 3], 0.6, false, 48, 30), pixels(style, [0.8; 3], 0.6, false, 48, 30), "{style:?}");
        }
    }
}
