//! The online photographs of the new tab page (D-045): downloads and keeps the copies that
//! `veil_core::photos` asks for, and says which photograph shows now.
//!
//! Nothing happens until the user chooses "New photos" as the background. From then on a few
//! photographs are kept ready (`photos::READY`), fetched one at a time from Wikimedia Commons
//! when a new tab page of a normal window opens or the user asks for another one. Requests
//! carry no cookies and nothing about the user, go to one host only and never follow a
//! redirect (docs/SECURITY.md §4). The copies and what was shown live in the profile's
//! `Photos` folder. With no connection the copies go round; with no copy yet the page shows a
//! bundled photograph.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::RwLock;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use gpui::{App, BorrowAppContext, Global};
use veil_core::photos::{self, PhotoEvery, Photo, Rotation};
use veil_core::settings::{AccentMode, Settings};

use crate::app;

const STATE_FILE: &str = "shown.txt";
/// Wikimedia asks programs to name themselves and give a contact: the site, nothing about the user.
const USER_AGENT: &str = "NewTabPhotos/1.0 (https://unlistd.xyz)";
const TIMEOUT_MS: i32 = 20_000;
/// Largest copy accepted.
const MAX_BYTES: usize = 24 * 1024 * 1024;
/// Pause between two downloads nobody waits for: Wikimedia answers 429 to more than about one
/// every five seconds (measured 2026-12-16).
const SPACING: Duration = Duration::from_secs(8);
/// Wait after a failure, doubled for each one in a row.
const RETRY: Duration = Duration::from_secs(5);
const RETRY_MAX: Duration = Duration::from_secs(3600);
/// Failures in a row after which it is left until the next new tab page, and a photograph the
/// user asked for is given up.
const PATIENCE: u32 = 4;
const HOUR: Duration = Duration::from_secs(3600);

/// The small copies for the pickers, one JPEG after another (`Photo::thumb`).
static THUMBS: &[u8] = include_bytes!("../../../assets/photos/thumbs.bin");

/// The photograph that shows now, for the theme and the page (read without a context).
static CURRENT: RwLock<Option<(&'static Photo, PathBuf)>> = RwLock::new(None);
/// Widest page drawn so far, in physical pixels: what the copies must cover.
static PAGE_WIDTH: AtomicU32 = AtomicU32::new(0);

/// The photograph that shows now.
pub(crate) fn current() -> Option<&'static Photo> {
    CURRENT.read().ok()?.as_ref().map(|c| c.0)
}

/// The file of the photograph that shows now.
pub(crate) fn current_file() -> Option<PathBuf> {
    CURRENT.read().ok()?.as_ref().map(|c| c.1.clone())
}

/// The small copy of a photograph (JPEG).
pub(crate) fn thumb(id: &str) -> Option<&'static [u8]> {
    THUMBS.get(photos::by_id(id)?.thumb.clone())
}

/// Remembers how large a page is, so the copies downloaded are sharp on it.
pub(crate) fn note_page(w: u32, h: u32) {
    // The photographs are 3:2 at the narrowest crop.
    PAGE_WIDTH.fetch_max(w.max(h * 3 / 2), Ordering::Relaxed);
}

fn wanted_width() -> u32 {
    // Half as wide again as the page, for the crop and a clean reduction.
    let need = PAGE_WIDTH.load(Ordering::Relaxed) * 13 / 10;
    if need > photos::WIDTHS[0] { photos::WIDTHS[1] } else { photos::WIDTHS[0] }
}

/// Puts the photograph's tone and accent in `s` when the window follows it: what the pickers
/// and the theme show.
pub(crate) fn show_colors(s: &mut Settings) {
    if s.photo_colors()
        && let Some(p) = current()
    {
        s.nero.black = p.tone;
        s.nero.accent_mode = AccentMode::Preset;
        s.nero.accent = p.accent;
    }
}

/// The user picks a colour: the window keeps its present ones and stops following the
/// photograph. Call before changing the tone or the accent.
pub(crate) fn own_colors(s: &mut Settings) {
    if s.photo_colors() {
        show_colors(s);
        s.new_tab.photo_colors = false;
    }
}

#[derive(Default)]
struct Service {
    loaded: bool,
    dir: PathBuf,
    rotation: Rotation,
    /// Copies on disk and their size.
    disk: HashMap<&'static str, u64>,
    /// Being downloaded.
    busy: Option<&'static str>,
    /// Asked for by the user: shown as soon as it is here.
    asked: Option<&'static str>,
    /// Shows after the present one; prepared ahead.
    upcoming: Option<&'static str>,
    /// When the downloads of the last hour started.
    started: Vec<Instant>,
    retry_at: Option<Instant>,
    failures: u32,
    /// The last failure was the server asking to wait.
    told_to_wait: bool,
    /// No longer on Wikimedia Commons (until the next start).
    gone: HashSet<&'static str>,
    /// Random enough for a shuffle.
    seed: u64,
}

impl Global for Service {}

impl Service {
    fn roll(&mut self) -> u64 {
        // SplitMix64.
        self.seed = self.seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.seed;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn file(&self, id: &str) -> PathBuf {
        self.dir.join(format!("{id}.jpg"))
    }

    fn on_disk(&self) -> HashSet<&'static str> {
        self.disk.keys().copied().collect()
    }

    fn publish(&self) {
        if let Ok(mut c) = CURRENT.write() {
            *c = self.rotation.current.filter(|id| self.disk.contains_key(id)).and_then(|id| Some((photos::by_id(id)?, self.file(id))));
        }
    }

    fn eligible(&self, s: &Settings) -> Vec<&'static Photo> {
        s.eligible_photos().into_iter().filter(|p| !self.gone.contains(p.id)).collect()
    }

    /// The photograph that comes after the present one, kept until it has shown.
    fn choose_upcoming(&mut self, s: &Settings) -> Option<&'static str> {
        let eligible = self.eligible(s);
        let good = |id: &str, me: &Self| me.disk.contains_key(id) && me.rotation.current != Some(id) && eligible.iter().any(|p| p.id == id);
        if self.upcoming.is_none_or(|id| !good(id, self)) {
            let roll = self.roll();
            self.upcoming = self.rotation.next(&eligible, &self.on_disk(), roll);
        }
        self.upcoming
    }

    fn show(&mut self, id: &'static str) {
        self.rotation.show(id, now(), today());
        self.upcoming = None;
        self.publish();
        let (text, file) = (self.rotation.to_text(), self.dir.join(STATE_FILE));
        if let Err(e) = std::fs::create_dir_all(&self.dir).and_then(|()| std::fs::write(file, text)) {
            tracing::warn!("photos: what was shown is not saved: {e}");
        }
    }

    /// Goes on to the next copy on disk. False when there is no other.
    fn advance(&mut self, s: &Settings) -> bool {
        match self.choose_upcoming(s) {
            Some(id) => {
                self.show(id);
                true
            }
            None => false,
        }
    }
}

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

/// A number that is different each local day.
fn today() -> u32 {
    let (_, day, month) = crate::platform::local_date();
    month * 31 + day
}

/// Copies already in `dir`: known photographs only, anything else is left alone.
fn scan(dir: &Path) -> HashMap<&'static str, u64> {
    let Ok(entries) = std::fs::read_dir(dir) else { return HashMap::new() };
    entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            let id = photos::by_id(name.strip_suffix(".jpg")?)?.id;
            let m = e.metadata().ok()?;
            (m.is_file() && m.len() > 0).then_some((id, m.len()))
        })
        .collect()
}

/// Runs `f` on the service, read from the profile the first time.
fn with<R>(cx: &mut App, f: impl FnOnce(&mut Service, &Settings) -> R) -> R {
    let settings = app::settings(cx).clone();
    let dir = app::settings_path(cx).parent().map(|d| d.join("Photos")).unwrap_or_default();
    cx.default_global::<Service>();
    cx.update_global(|s: &mut Service, _| {
        if !s.loaded {
            s.loaded = true;
            s.disk = scan(&dir);
            s.rotation = std::fs::read_to_string(dir.join(STATE_FILE)).map(|t| Rotation::from_text(&t)).unwrap_or_default();
            s.dir = dir;
            use std::hash::{BuildHasher, Hasher};
            s.seed = std::collections::hash_map::RandomState::new().build_hasher().finish();
            s.publish();
        }
        f(s, &settings)
    })
}

/// At startup: the photograph shown last, so the first window opens on it. No network.
pub(crate) fn init(cx: &mut App) {
    if app::settings(cx).online_photos() {
        with(cx, |_, _| {});
    }
}

/// A new tab page opened in a normal window (`new_tab`: for the first time, not one switched
/// back to). Goes on to the next photograph when it is time and keeps a few ready.
pub(crate) fn opened(cx: &mut App, new_tab: bool) {
    let changed = with(cx, |s, st| s.rotation.due(st.new_tab.photo_every, new_tab, now(), today()) && s.advance(st));
    if changed {
        cx.defer(app::photo_changed);
    }
    cx.defer(refill);
}

/// Once a minute: the photograph of the hour or of the day. No network.
pub(crate) fn tick(cx: &mut App) {
    if !app::settings(cx).online_photos() {
        return;
    }
    if with(cx, |s, st| s.rotation.current.is_some() && s.rotation.due(st.new_tab.photo_every, false, now(), today()) && s.advance(st)) {
        app::photo_changed(cx);
    }
}

/// The settings changed: chosen just now, or other topics or another mode.
pub(crate) fn settings_changed(cx: &mut App, before: &Settings) {
    let s = app::settings(cx);
    if !s.online_photos() {
        return;
    }
    let chosen = !before.online_photos();
    if !chosen && s.new_tab.photo_topics == before.new_tab.photo_topics && s.nero.mode == before.nero.mode {
        return;
    }
    let changed = with(cx, |s, st| {
        let fits = s.rotation.current.is_some_and(|id| s.disk.contains_key(id) && (st.new_tab.photo_every == PhotoEvery::Never || s.eligible(st).iter().any(|p| p.id == id)));
        !fits && s.advance(st)
    });
    if changed || chosen {
        app::photo_changed(cx);
    }
    refill(cx);
}

/// "Next photo": another one now, downloaded first when no copy is ready.
pub(crate) fn next_photo(cx: &mut App) {
    let changed = with(cx, |s, st| {
        s.asked = None;
        if s.advance(st) {
            return true;
        }
        let (eligible, roll) = (s.eligible(st), s.roll());
        s.asked = s.rotation.wanted(&eligible, &s.on_disk(), roll);
        (s.retry_at, s.failures) = (None, 0);
        false
    });
    if changed {
        app::photo_changed(cx);
    }
    refill(cx);
    cx.refresh_windows();
}

/// The user picked this one: it shows, and stays until told otherwise.
pub(crate) fn pick(cx: &mut App, id: &'static str) {
    let here = with(cx, |s, _| {
        s.asked = None;
        if s.disk.contains_key(id) {
            s.show(id);
            return true;
        }
        s.asked = Some(id);
        (s.retry_at, s.failures) = (None, 0);
        false
    });
    app::update_settings(cx, |s| {
        s.new_tab.show_background = true;
        s.new_tab.background = veil_core::settings::NtpBackground::Online;
        s.new_tab.photo_every = PhotoEvery::Never;
    });
    if here {
        app::photo_changed(cx);
    }
    refill(cx);
    cx.refresh_windows();
}

/// What to tell in the picker besides the photograph.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Status {
    Ready,
    /// The photograph asked for (or the first one) is on its way.
    Loading(Option<&'static str>),
    /// The last download failed, or the server asked to wait; the copies go round meanwhile.
    Offline,
    Waiting,
}

pub(crate) fn status(cx: &App) -> Status {
    let Some(s) = cx.try_global::<Service>() else { return Status::Ready };
    let trying = s.busy.is_some() || (s.retry_at.is_some() && s.failures < PATIENCE);
    if trying && (s.asked.is_some() || s.rotation.current.is_none()) {
        return Status::Loading(s.asked);
    }
    match s.failures {
        0 => Status::Ready,
        _ if s.told_to_wait => Status::Waiting,
        _ => Status::Offline,
    }
}

/// The file of the photograph that shows next, to prepare it while nothing else happens.
pub(crate) fn upcoming_file(cx: &mut App) -> Option<PathBuf> {
    with(cx, |s, st| s.choose_upcoming(st).map(|id| s.file(id)))
}

/// Why a download gave nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Failure {
    /// No connection, a broken answer, a disk error.
    Unreachable,
    /// The server asks to wait this long.
    Busy(Duration),
    /// The photograph is not there any more.
    Gone,
}

/// Starts the next download when one is needed and allowed.
fn refill(cx: &mut App) {
    if !app::settings(cx).online_photos() {
        return;
    }
    let job = with(cx, |s, st| {
        if s.busy.is_some() || s.retry_at.is_some_and(|at| at > Instant::now()) {
            return None;
        }
        s.started.retain(|at| at.elapsed() < HOUR);
        let id = match s.asked {
            Some(id) => id,
            None if s.started.len() >= photos::PER_HOUR => return None,
            None => {
                let (eligible, roll) = (s.eligible(st), s.roll());
                s.rotation.wanted(&eligible, &s.on_disk(), roll)?
            }
        };
        s.busy = Some(id);
        s.started.push(Instant::now());
        Some((id, photos::by_id(id)?.url(wanted_width()), s.file(id)))
    });
    let Some((id, url, file)) = job else { return };
    let task = cx.background_executor().spawn(async move { fetch(&url, &file) });
    cx.spawn(async move |cx| {
        let result = task.await;
        let Ok(pause) = cx.update(|cx| finished(cx, id, result)) else { return };
        if let Some(pause) = pause {
            cx.background_executor().timer(pause).await;
            let _ = cx.update(refill);
        }
    })
    .detach();
}

/// Takes in a finished download; returns how long to wait before the next one, if there is to
/// be one now.
fn finished(cx: &mut App, id: &'static str, result: Result<u64, Failure>) -> Option<Duration> {
    let (changed, told, old, pause) = with(cx, |s, st| {
        s.busy = None;
        let asked = s.asked == Some(id);
        match result {
            Ok(bytes) => {
                s.asked = s.asked.filter(|a| *a != id);
                (s.failures, s.retry_at) = (0, None);
                s.disk.insert(id, bytes);
                s.rotation.renewed(id);
                let first = s.rotation.current.is_none_or(|c| !s.disk.contains_key(c));
                // Someone else's turn: the topics changed while it was on its way.
                let fits = s.eligible(st).iter().any(|p| p.id == id);
                if asked || (first && fits) {
                    s.show(id);
                }
                let files: Vec<_> = s.disk.iter().map(|(id, n)| (*id, *n)).collect();
                let old: Vec<PathBuf> = s.rotation.evict(&files).into_iter().map(|id| (s.disk.remove(id), s.file(id)).1).collect();
                (asked || first, None, old, Some(SPACING))
            }
            Err(Failure::Gone) => {
                s.gone.insert(id);
                s.asked = s.asked.filter(|a| *a != id);
                (false, asked.then_some("That photo is no longer available."), Vec::new(), Some(SPACING))
            }
            Err(why) => {
                s.failures += 1;
                s.told_to_wait = matches!(why, Failure::Busy(_));
                let wait = RETRY.saturating_mul(1 << (s.failures - 1).min(10)).min(RETRY_MAX);
                let wait = if let Failure::Busy(d) = why { d.max(wait) } else { wait };
                s.retry_at = Some(Instant::now() + wait);
                if s.failures < PATIENCE {
                    (false, None, Vec::new(), Some(wait + Duration::from_millis(50)))
                } else {
                    let told = s.asked.take().map(|_| if s.told_to_wait { "Wikimedia is busy. Try that photo again in a while." } else { "The photo could not be downloaded. Check the connection and try again." });
                    (false, told, Vec::new(), None)
                }
            }
        }
    });
    if !old.is_empty() {
        cx.background_executor()
            .spawn(async move {
                for f in old {
                    let _ = std::fs::remove_file(f);
                }
            })
            .detach();
    }
    if let Some(text) = told {
        crate::toast::show(cx, text, crate::toast::ToastKind::Error, None);
    }
    if changed {
        app::photo_changed(cx);
    } else {
        cx.refresh_windows();
    }
    pause
}

/// Downloads one photograph to `file`; returns its size. Blocks: never on the UI thread.
fn fetch(url: &str, file: &Path) -> Result<u64, Failure> {
    use veil_update::winhttp;
    let url = url::Url::parse(url).map_err(|_| Failure::Gone)?;
    let req = winhttp::Request {
        method: "GET",
        url: &url,
        headers: &[("Accept", "image/jpeg")],
        body: &[],
        opts: winhttp::Options { user_agent: USER_AGENT, timeout_ms: TIMEOUT_MS },
    };
    let answer = winhttp::request(&req, MAX_BYTES).map_err(|e| {
        tracing::info!("photos: not downloaded: {e}");
        Failure::Unreachable
    })?;
    if answer.status != 200 {
        tracing::info!("photos: the server answered {}", answer.status);
    }
    let wait = answer.header_values("retry-after").first().and_then(|v| v.parse().ok());
    check(answer.status, wait, &answer.body)?;
    let save = || -> std::io::Result<()> {
        if let Some(dir) = file.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let part = file.with_extension("part");
        std::fs::write(&part, &answer.body)?;
        std::fs::rename(&part, file)
    };
    save().map_err(|e| {
        tracing::warn!("photos: not saved: {e}");
        Failure::Unreachable
    })?;
    Ok(answer.body.len() as u64)
}

/// The answer is a photograph large enough to show.
fn check(status: u32, wait: Option<u64>, body: &[u8]) -> Result<(), Failure> {
    match status {
        200 => {}
        404 | 410 => return Err(Failure::Gone),
        429 | 503 => return Err(Failure::Busy(Duration::from_secs(wait.unwrap_or(60).min(6 * 3600)))),
        _ => return Err(Failure::Unreachable),
    }
    let size = image::ImageReader::with_format(std::io::Cursor::new(body), image::ImageFormat::Jpeg).into_dimensions();
    match size {
        Ok((w, h)) if w >= photos::WIDTHS[0] && h >= 600 => Ok(()),
        // A captive portal's page, or half a file.
        _ => Err(Failure::Unreachable),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_photograph_has_its_small_copy() {
        let mut end = 0;
        for p in photos::all() {
            assert_eq!(p.thumb.start, end, "{} leaves a gap", p.id);
            end = p.thumb.end;
            let bytes = thumb(p.id).unwrap();
            let (w, h) = image::ImageReader::with_format(std::io::Cursor::new(bytes), image::ImageFormat::Jpeg).into_dimensions().unwrap();
            assert_eq!((w, h), (288, 180), "{}", p.id);
        }
        assert_eq!(end, THUMBS.len());
        assert!(THUMBS.len() < 5_000_000, "{}", THUMBS.len());
        assert!(thumb("nothing").is_none());
    }

    fn jpeg(w: u32, h: u32) -> Vec<u8> {
        let mut out = Vec::new();
        image::codecs::jpeg::JpegEncoder::new(&mut out).encode_image(&image::RgbImage::new(w, h)).unwrap();
        out
    }

    #[test]
    fn only_photographs_are_kept() {
        assert_eq!(check(200, None, &jpeg(1920, 1280)), Ok(()));
        assert_eq!(check(200, None, &jpeg(640, 400)), Err(Failure::Unreachable), "too small");
        assert_eq!(check(200, None, b"<html>Sign in to the network</html>"), Err(Failure::Unreachable));
        assert_eq!(check(302, None, b""), Err(Failure::Unreachable), "redirects are not followed");
        assert_eq!(check(404, None, b""), Err(Failure::Gone));
        assert_eq!(check(429, Some(120), b""), Err(Failure::Busy(Duration::from_secs(120))));
        assert_eq!(check(503, None, b""), Err(Failure::Busy(Duration::from_secs(60))));
    }

    #[test]
    fn the_folder_is_read_by_name() {
        let dir = std::env::temp_dir().join(format!("photos-scan-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let id = photos::all()[0].id;
        for name in [format!("{id}.jpg"), format!("{id}.part"), "other.jpg".into(), STATE_FILE.into()] {
            std::fs::write(dir.join(name), b"1234").unwrap();
        }
        assert_eq!(scan(&dir), HashMap::from([(id, 4)]));
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(scan(&dir).is_empty());
    }

    #[test]
    fn the_upcoming_one_is_kept_until_it_shows() {
        let dir = std::env::temp_dir().join(format!("photos-next-{}", std::process::id()));
        let mut st = Settings::default();
        st.new_tab.background = veil_core::settings::NtpBackground::Online;
        let eligible = st.eligible_photos();
        let mut s = Service { loaded: true, dir: dir.clone(), disk: eligible[..5].iter().map(|p| (p.id, 1)).collect(), ..Service::default() };
        let first = s.choose_upcoming(&st).unwrap();
        assert_eq!(s.choose_upcoming(&st), Some(first));
        assert!(s.advance(&st));
        assert_eq!(s.rotation.current, Some(first));
        assert_ne!(s.choose_upcoming(&st), Some(first));
        // Other topics without a copy: nothing to go on to.
        let topic = veil_core::photos::Topic::ALL.into_iter().find(|t| eligible[..5].iter().all(|p| p.topic != *t)).unwrap();
        st.new_tab.photo_topics = vec![topic];
        assert!(!s.advance(&st));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
