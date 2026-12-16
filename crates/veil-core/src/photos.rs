//! The online photographs of the new tab page (D-045): a compiled-in catalogue of landscapes
//! picked by hand from Wikimedia Commons (all CC0), and the rotation that decides which one
//! shows, which to fetch next and which copies to drop. No network and no files here: the UI
//! (`veil-ui/src/online_photos.rs`) downloads and keeps the copies.

use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

use crate::settings::{AccentPreset, BlackVariant, NeroMode, NtpBackground, Settings};

/// What a photograph shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Topic {
    Mountains,
    Sea,
    Forests,
    Water,
    Deserts,
    Skies,
    Night,
    Cities,
    Flowers,
}

impl Topic {
    pub const ALL: [Topic; 9] = [Self::Mountains, Self::Sea, Self::Forests, Self::Water, Self::Deserts, Self::Skies, Self::Night, Self::Cities, Self::Flowers];

    pub fn label(self) -> &'static str {
        match self {
            Self::Mountains => "Mountains",
            Self::Sea => "Sea",
            Self::Forests => "Forests",
            Self::Water => "Lakes",
            Self::Deserts => "Deserts",
            Self::Skies => "Skies",
            Self::Night => "Night",
            Self::Cities => "Cities",
            Self::Flowers => "Flowers",
        }
    }

    fn from_code(c: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|t| t.label()[..2].eq_ignore_ascii_case(c))
    }
}

/// When the photograph changes by itself.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PhotoEvery {
    /// Each new tab shows another one.
    #[default]
    Tab,
    Hour,
    Day,
    /// The one showing stays.
    Never,
}

impl PhotoEvery {
    pub const ALL: [PhotoEvery; 4] = [Self::Tab, Self::Hour, Self::Day, Self::Never];

    pub fn label(self) -> &'static str {
        match self {
            Self::Tab => "New tab",
            Self::Hour => "Hour",
            Self::Day => "Day",
            Self::Never => "Never",
        }
    }
}

/// How bright a photograph is as a whole.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Light {
    Dark,
    Middle,
    Bright,
}

/// One photograph of the catalogue.
#[derive(Clone, Debug, PartialEq)]
pub struct Photo {
    /// Stable, safe as a file name.
    pub id: &'static str,
    pub author: &'static str,
    pub topic: Topic,
    /// `a/ab/File_name.jpg` on Wikimedia Commons, percent-encoded.
    pub path: &'static str,
    pub light: Light,
    /// The window tone and the accent that go with it.
    pub tone: BlackVariant,
    pub accent: AccentPreset,
    /// Its small copy inside `assets/photos/thumbs.bin`.
    pub thumb: std::ops::Range<usize>,
}

/// The only host photographs come from.
pub const HOST: &str = "upload.wikimedia.org";
/// Widths asked for: sizes Wikimedia keeps ready.
pub const WIDTHS: [u32; 2] = [1920, 3840];

impl Photo {
    /// The address of the copy `width` pixels wide (one of `WIDTHS`).
    pub fn url(&self, width: u32) -> String {
        let name = self.path.rsplit('/').next().unwrap_or_default();
        format!("https://{HOST}/wikipedia/commons/thumb/{}/{width}px-{name}", self.path)
    }

    /// The photograph's own page: author, licence, original.
    pub fn page(&self) -> String {
        format!("https://commons.wikimedia.org/wiki/File:{}", self.path.rsplit('/').next().unwrap_or_default())
    }

    /// Fits a window in `mode`: no glaring white in a dark one, no night in a light one.
    pub fn suits(&self, mode: NeroMode) -> bool {
        match mode {
            NeroMode::Dark => self.light != Light::Bright,
            NeroMode::Light => self.light != Light::Dark,
        }
    }
}

/// One line: id, path, author, topic, light, tone, accent, thumbnail offset and length.
fn parse(line: &'static str) -> Option<Photo> {
    let f: Vec<&'static str> = line.split('\t').collect();
    let [id, path, author, topic, light, tone, accent, at, len] = f[..] else { return None };
    let (at, len): (usize, usize) = (at.parse().ok()?, len.parse().ok()?);
    Some(Photo {
        id,
        author,
        path,
        topic: Topic::from_code(topic)?,
        light: match light {
            "d" => Light::Dark,
            "m" => Light::Middle,
            "b" => Light::Bright,
            _ => return None,
        },
        tone: BlackVariant::ALL.into_iter().find(|t| t.label() == tone)?,
        accent: AccentPreset::ALL.into_iter().find(|a| a.label() == accent)?,
        thumb: at..at + len,
    })
}

/// Every photograph, topic by topic.
pub fn all() -> &'static [Photo] {
    static ALL: OnceLock<Vec<Photo>> = OnceLock::new();
    ALL.get_or_init(|| include_str!("../../../assets/photos/catalog.tsv").lines().filter_map(parse).collect())
}

pub fn by_id(id: &str) -> Option<&'static Photo> {
    static INDEX: OnceLock<HashMap<&'static str, usize>> = OnceLock::new();
    let index = INDEX.get_or_init(|| all().iter().enumerate().map(|(i, p)| (p.id, i)).collect());
    index.get(id).map(|&i| &all()[i])
}

impl Settings {
    /// The new tab page shows online photographs.
    pub fn online_photos(&self) -> bool {
        self.new_tab.style == crate::settings::NewTabStyle::Home && self.new_tab.show_background && self.new_tab.background == NtpBackground::Online
    }

    /// The tone and the accent come from the online photograph.
    pub fn photo_colors(&self) -> bool {
        self.online_photos() && self.new_tab.photo_colors
    }

    /// The photographs these settings let through: the chosen topics (none: all) in the mode.
    pub fn eligible_photos(&self) -> Vec<&'static Photo> {
        let topics = &self.new_tab.photo_topics;
        all().iter().filter(|p| p.suits(self.nero.mode) && (topics.is_empty() || topics.contains(&p.topic))).collect()
    }
}

/// Photographs kept ready ahead of the one showing.
pub const READY: usize = 4;
/// Copies kept on disk, and their size together.
pub const KEEP_FILES: usize = 40;
pub const KEEP_BYTES: u64 = 160 * 1024 * 1024;
/// Downloads in an hour that nobody asked for one by one. Past it the kept copies go round.
pub const PER_HOUR: usize = 12;

/// What has been shown, in order, and what shows now. Saved between runs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Rotation {
    pub current: Option<&'static str>,
    /// When it appeared (Unix seconds) and on which local day (any number, one per day).
    pub since: i64,
    pub day: u32,
    /// Shown so far, the latest last; each once.
    seen: Vec<&'static str>,
}

impl Rotation {
    /// `current=id`, `since=…`, `day=…`, `seen=id id …`; anything unknown is dropped.
    pub fn from_text(text: &str) -> Self {
        let mut r = Self::default();
        let known = |id: &str| by_id(id).map(|p| p.id);
        for line in text.lines() {
            match line.trim().split_once('=') {
                Some(("current", v)) => r.current = known(v),
                Some(("since", v)) => r.since = v.parse().unwrap_or(0),
                Some(("day", v)) => r.day = v.parse().unwrap_or(0),
                Some(("seen", v)) => {
                    for id in v.split(' ').filter_map(known) {
                        if !r.seen.contains(&id) {
                            r.seen.push(id);
                        }
                    }
                }
                _ => {}
            }
        }
        r
    }

    pub fn to_text(&self) -> String {
        format!("current={}\nsince={}\nday={}\nseen={}\n", self.current.unwrap_or_default(), self.since, self.day, self.seen.join(" "))
    }

    /// `id` shows from now on.
    pub fn show(&mut self, id: &'static str, now: i64, day: u32) {
        self.current = Some(id);
        (self.since, self.day) = (now, day);
        self.seen.retain(|s| *s != id);
        self.seen.push(id);
    }

    /// It is time for another one. `new_tab`: one was just opened.
    pub fn due(&self, every: PhotoEvery, new_tab: bool, now: i64, day: u32) -> bool {
        if self.current.is_none() {
            return true;
        }
        match every {
            PhotoEvery::Tab => new_tab,
            // A clock set back must not freeze the photograph.
            PhotoEvery::Hour => now - self.since >= 3600 || now < self.since,
            PhotoEvery::Day => day != self.day,
            PhotoEvery::Never => false,
        }
    }

    fn recency(&self, id: &str) -> usize {
        self.seen.iter().position(|s| *s == id).map_or(0, |i| i + 1)
    }

    /// The next photograph among the copies on disk: one never shown, else the one shown
    /// longest ago. `None` when there is no other.
    pub fn next(&self, eligible: &[&'static Photo], on_disk: &HashSet<&'static str>, roll: u64) -> Option<&'static str> {
        let have: Vec<&'static str> = eligible.iter().map(|p| p.id).filter(|id| on_disk.contains(id) && Some(*id) != self.current).collect();
        let fresh: Vec<&'static str> = have.iter().copied().filter(|id| self.recency(id) == 0).collect();
        if fresh.is_empty() { have.into_iter().min_by_key(|id| self.recency(id)) } else { Some(fresh[roll as usize % fresh.len()]) }
    }

    /// The next photograph to download, while fewer than `READY` unseen ones are on disk. One
    /// never shown comes first; when every one has been, the half shown longest ago is as good
    /// as new.
    pub fn wanted(&self, eligible: &[&'static Photo], on_disk: &HashSet<&'static str>, roll: u64) -> Option<&'static str> {
        let fresh = |id: &str| self.recency(id) == 0;
        if eligible.iter().filter(|p| on_disk.contains(p.id) && fresh(p.id)).count() >= READY {
            return None;
        }
        let mut missing: Vec<&'static str> = eligible.iter().map(|p| p.id).filter(|id| !on_disk.contains(id) && Some(*id) != self.current).collect();
        if missing.iter().any(|id| fresh(id)) {
            missing.retain(|id| fresh(id));
        } else {
            missing.sort_by_key(|id| self.recency(id));
            missing.truncate(missing.len().div_ceil(2));
        }
        (!missing.is_empty()).then(|| missing[roll as usize % missing.len()])
    }

    /// Marks copies downloaded again as not shown yet, so they take their turn.
    pub fn renewed(&mut self, id: &str) {
        if self.current != Some(by_id(id).map_or("", |p| p.id)) {
            self.seen.retain(|s| *s != id);
        }
    }

    /// The copies to delete so that what is left is within `KEEP_FILES` and `KEEP_BYTES`: those
    /// shown longest ago first, never the one showing nor one still to be shown.
    pub fn evict(&self, files: &[(&'static str, u64)]) -> Vec<&'static str> {
        let (mut n, mut bytes) = (files.len(), files.iter().map(|f| f.1).sum::<u64>());
        let mut shown: Vec<_> = files.iter().filter(|(id, _)| self.recency(id) > 0 && Some(*id) != self.current).collect();
        shown.sort_by_key(|(id, _)| self.recency(id));
        let mut out = Vec::new();
        for (id, size) in shown {
            if n <= KEEP_FILES && bytes <= KEEP_BYTES {
                break;
            }
            out.push(*id);
            (n, bytes) = (n - 1, bytes - size);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_catalogue_is_complete() {
        let lines = include_str!("../../../assets/photos/catalog.tsv").lines().count();
        assert_eq!(all().len(), lines, "a line does not parse");
        assert!(all().len() >= 200, "{}", all().len());
        let ids: HashSet<_> = all().iter().map(|p| p.id).collect();
        let paths: HashSet<_> = all().iter().map(|p| p.path).collect();
        assert_eq!((ids.len(), paths.len()), (all().len(), all().len()), "each once");
        for p in all() {
            assert!(p.id.len() == 8 && p.id.bytes().all(|b| b.is_ascii_hexdigit()), "{}", p.id);
            assert!(!p.author.trim().is_empty(), "{} has no credit", p.id);
            let u = url::Url::parse(&p.url(3840)).unwrap();
            assert_eq!((u.scheme(), u.host_str()), ("https", Some(HOST)));
            assert!(p.path.ends_with(".jpg") && !p.path.contains(' ') && p.path.split('/').count() == 3, "{}", p.path);
            assert_eq!(by_id(p.id), Some(p));
        }
        for t in Topic::ALL {
            for mode in [NeroMode::Dark, NeroMode::Light] {
                let n = all().iter().filter(|p| p.topic == t && p.suits(mode)).count();
                assert!(n >= 2, "{t:?} has {n} for {mode:?}");
            }
        }
    }

    fn some(n: usize) -> Vec<&'static Photo> {
        all().iter().take(n).collect()
    }

    #[test]
    fn nothing_comes_back_before_everything_was_shown() {
        let eligible = some(10);
        let mut r = Rotation::default();
        let mut disk = HashSet::new();
        let mut shown = Vec::new();
        for turn in 0..10u64 {
            while let Some(id) = r.wanted(&eligible, &disk, turn * 7 + 3) {
                assert!(disk.insert(id), "asked for twice");
            }
            let id = r.next(&eligible, &disk, turn * 5 + 1).unwrap();
            r.show(id, turn as i64, 0);
            shown.push(id);
        }
        assert_eq!(shown.iter().collect::<HashSet<_>>().len(), 10, "{shown:?}");
        // Now they go round, the one seen longest ago first.
        assert_eq!(r.wanted(&eligible, &disk, 0), None);
        assert_eq!(r.next(&eligible, &disk, 9), Some(shown[0]));
    }

    #[test]
    fn without_copies_nothing_changes_and_one_is_wanted() {
        let eligible = some(3);
        let mut r = Rotation::default();
        assert_eq!(r.next(&eligible, &HashSet::new(), 0), None);
        assert!(r.wanted(&eligible, &HashSet::new(), 1).is_some());
        r.show(eligible[0].id, 0, 0);
        let only = HashSet::from([eligible[0].id]);
        assert_eq!(r.next(&eligible, &only, 0), None, "the one showing is not another one");
        assert_eq!(r.next(&[], &only, 0), None);
        assert_eq!(r.wanted(&[], &only, 0), None);
    }

    #[test]
    fn seen_everything_the_oldest_are_fetched_again() {
        let eligible = some(6);
        let mut r = Rotation::default();
        for p in &eligible {
            r.show(p.id, 0, 0);
        }
        let disk = HashSet::from([eligible[5].id]);
        let again = r.wanted(&eligible, &disk, 4).unwrap();
        assert!(eligible[..3].iter().any(|p| p.id == again));
        r.renewed(again);
        assert_eq!(r.next(&eligible, &HashSet::from([again, eligible[4].id]), 0), Some(again));
        r.renewed(eligible[5].id);
        assert_eq!(r.recency(eligible[5].id), 5, "the one showing stays shown");
    }

    #[test]
    fn when_it_is_due() {
        let mut r = Rotation::default();
        assert!(r.due(PhotoEvery::Never, false, 0, 0), "there is none yet");
        r.show(all()[0].id, 10_000, 40);
        assert!(r.due(PhotoEvery::Tab, true, 10_001, 40) && !r.due(PhotoEvery::Tab, false, 99_999, 41));
        assert!(!r.due(PhotoEvery::Hour, true, 13_599, 40) && r.due(PhotoEvery::Hour, false, 13_600, 40));
        assert!(r.due(PhotoEvery::Hour, false, 5_000, 40), "the clock was set back");
        assert!(!r.due(PhotoEvery::Day, true, 99_999, 40) && r.due(PhotoEvery::Day, false, 10_001, 41));
        assert!(!r.due(PhotoEvery::Never, true, 999_999, 99));
    }

    #[test]
    fn the_folder_stays_small() {
        let ids: Vec<_> = all().iter().take(50).map(|p| p.id).collect();
        let mut r = Rotation::default();
        for id in &ids[..45] {
            r.show(id, 0, 0);
        }
        let files: Vec<_> = ids.iter().map(|id| (*id, 1_000_000)).collect();
        assert_eq!(r.evict(&files), ids[..10].to_vec(), "the oldest go");
        assert!(r.evict(&files[..KEEP_FILES]).is_empty());
        let heavy: Vec<_> = ids[40..48].iter().map(|id| (*id, 40 * 1024 * 1024)).collect();
        let gone = r.evict(&heavy);
        assert_eq!(gone, ids[40..44].to_vec(), "not the one showing nor those to come");
    }

    #[test]
    fn saved_and_read_again() {
        let mut r = Rotation::default();
        r.show(all()[3].id, 77, 5);
        r.show(all()[8].id, 99, 6);
        assert_eq!(Rotation::from_text(&r.to_text()), r);
        assert_eq!(Rotation::from_text("current=../../x\nseen=nope nope\nsince=abc\n???"), Rotation::default());
    }
}
