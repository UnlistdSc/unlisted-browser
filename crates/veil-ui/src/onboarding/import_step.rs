//! Import step: list the browser profiles found on this PC, let the user pick what to bring
//! (bookmarks, history), run the read on a background thread and write it through the
//! storage worker. Never passwords, cookies or payment data (D-020).

#[cfg(any(test, feature = "ui-test-hooks"))]
use veil_import::BrowserKind;
use veil_import::{ImportError, ImportItems, SourceProfile};
use veil_storage::{ImportBatch, ImportReport};

pub(super) enum Phase {
    Idle,
    Running,
    Done(ImportReport),
    Failed(String),
}

pub(super) struct ImportState {
    /// `None` while the (background) detection is still running.
    pub profiles: Option<Vec<SourceProfile>>,
    pub selected: usize,
    pub items: ImportItems,
    pub phase: Phase,
}

impl ImportState {
    pub fn new() -> Self {
        Self { profiles: None, selected: 0, items: ImportItems { bookmarks: true, history: true }, phase: Phase::Idle }
    }

    /// Items that the chosen profile can actually provide and the user ticked.
    pub fn effective_items(&self) -> ImportItems {
        let p = self.profiles.as_ref().and_then(|v| v.get(self.selected));
        ImportItems {
            bookmarks: self.items.bookmarks && p.is_some_and(|p| p.has_bookmarks),
            history: self.items.history && p.is_some_and(|p| p.has_history),
        }
    }

    pub fn can_import(&self) -> bool {
        let i = self.effective_items();
        (i.bookmarks || i.history) && !matches!(self.phase, Phase::Running)
    }
}

/// What the profile can provide, for the row's subtitle.
pub(super) fn provides(p: &SourceProfile) -> String {
    match (p.has_bookmarks, p.has_history) {
        (true, true) => "Bookmarks and history".into(),
        (true, false) => "Bookmarks".into(),
        (false, true) => "History".into(),
        (false, false) => "Nothing to import".into(),
    }
}

pub(super) fn friendly_error(e: &ImportError) -> String {
    match e {
        ImportError::Locked(name) => format!("Close {name} and try again."),
        ImportError::Empty => "There was nothing to import from that profile.".into(),
        ImportError::Read(detail) => format!("Could not read that profile ({detail})."),
    }
}

pub(super) fn summary(r: &ImportReport) -> String {
    let n = |count: usize, one: &str, many: &str| format!("{count} {}", if count == 1 { one } else { many });
    match (r.bookmarks, r.visits) {
        (0, 0) => "Nothing new to import: everything was already here.".into(),
        (b, 0) => format!("Imported {}.", n(b, "bookmark", "bookmarks")),
        (0, v) => format!("Imported {}.", n(v, "page", "pages")),
        (b, v) => format!("Imported {}, {}.", n(b, "bookmark", "bookmarks"), n(v, "page", "pages")),
    }
}

/// Blocking: scans the disk. Run on the background executor.
pub(super) fn detect_profiles() -> Vec<SourceProfile> {
    #[cfg(feature = "ui-test-hooks")]
    if std::env::var_os("VEIL_TEST_IMPORT_FAKE").is_some() {
        let fake = |browser, name: &str, has_history| SourceProfile {
            browser,
            name: name.into(),
            path: std::path::PathBuf::new(),
            has_bookmarks: true,
            has_history,
        };
        return vec![fake(BrowserKind::Chrome, "Default", true), fake(BrowserKind::Firefox, "default-release", false)];
    }
    veil_import::detect()
}

/// Blocking: reads and parses the profile files. Run on the background executor.
pub(super) fn read_profile(profile: &SourceProfile, items: ImportItems) -> Result<ImportBatch, ImportError> {
    #[cfg(feature = "ui-test-hooks")]
    if std::env::var_os("VEIL_TEST_IMPORT_FAKE").is_some() {
        return match profile.browser {
            BrowserKind::Firefox => Err(ImportError::Locked(profile.browser.label())),
            _ => Ok(ImportBatch { folder_title: "Imported from fake".into(), ..Default::default() }),
        };
    }
    veil_import::read(profile, items)
}

/// Test hook: the fake read has nothing to write, so it reports fixed counts.
pub(super) fn fake_report() -> Option<ImportReport> {
    #[cfg(feature = "ui-test-hooks")]
    if std::env::var_os("VEIL_TEST_IMPORT_FAKE").is_some() {
        return Some(ImportReport { bookmarks: 128, visits: 2340 });
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summaries_and_errors_read_well() {
        assert_eq!(summary(&ImportReport { bookmarks: 1, visits: 0 }), "Imported 1 bookmark.");
        assert_eq!(summary(&ImportReport { bookmarks: 12, visits: 3 }), "Imported 12 bookmarks, 3 pages.");
        assert!(summary(&ImportReport::default()).starts_with("Nothing new"));
        assert_eq!(friendly_error(&ImportError::Locked("Google Chrome")), "Close Google Chrome and try again.");
    }

    #[test]
    fn effective_items_follow_the_profile() {
        let mut s = ImportState::new();
        assert!(!s.can_import(), "no profiles yet");
        s.profiles = Some(vec![SourceProfile {
            browser: BrowserKind::Firefox,
            name: "x".into(),
            path: Default::default(),
            has_bookmarks: true,
            has_history: false,
        }]);
        let i = s.effective_items();
        assert!(i.bookmarks && !i.history);
        s.items.bookmarks = false;
        assert!(!s.can_import());
    }
}
