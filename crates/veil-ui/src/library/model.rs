//! Pure logic for the library window: day grouping, host extraction, ordering.

use veil_core::settings::ArchiveAfter;
use veil_storage::{ArchivedTab, Bookmark, HistoryEntry};

const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
const WEEKDAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];

/// Civil date (year, month 1..=12, day 1..=31) from days since 1970-01-01.
pub(crate) fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d)
}

/// Local day number (days since the epoch) of a Unix-millisecond timestamp.
pub(crate) fn day_number(ms: i64, offset_min: i32) -> i64 {
    (ms.div_euclid(1000) + i64::from(offset_min) * 60).div_euclid(86_400)
}

/// "Today", "Yesterday", otherwise "Mon, 3 Feb" (year added when it differs).
pub(crate) fn day_label(day: i64, today: i64) -> String {
    match today - day {
        0 => return "Today".into(),
        1 => return "Yesterday".into(),
        _ => {}
    }
    let (y, m, d) = civil_from_days(day);
    let (ty, _, _) = civil_from_days(today);
    let wd = WEEKDAYS[(day + 4).rem_euclid(7) as usize];
    let mon = MONTHS[(m - 1) as usize];
    if y == ty { format!("{wd}, {d} {mon}") } else { format!("{wd}, {d} {mon} {y}") }
}

/// "HH:MM" local time.
pub(crate) fn clock(ms: i64, offset_min: i32) -> String {
    let secs = (ms.div_euclid(1000) + i64::from(offset_min) * 60).rem_euclid(86_400);
    format!("{:02}:{:02}", secs / 3600, secs % 3600 / 60)
}

/// UTC offset in minutes from the local and UTC seconds-of-day read at (almost)
/// the same instant. Rounded to 15 minutes, normalised to -12h..=+14h.
pub(crate) fn offset_from_clock(local_sod: i64, utc_sod: i64) -> i32 {
    let mut diff = local_sod - utc_sod;
    if diff > 14 * 3600 {
        diff -= 86_400;
    } else if diff < -12 * 3600 {
        diff += 86_400;
    }
    let minutes = (diff as f64 / 60.0 / 15.0).round() as i32 * 15;
    minutes.clamp(-12 * 60, 14 * 60)
}

/// Bare host of a URL for display; non-hierarchical URLs are returned as-is.
pub(crate) fn host_of(url: &str) -> String {
    let Some((scheme, rest)) = url.split_once("://") else {
        return url.to_owned();
    };
    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
        return url.to_owned();
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let authority = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    let host = match authority.rsplit_once(':') {
        Some((h, port)) if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) => h,
        _ => authority,
    };
    let host = host.to_ascii_lowercase();
    host.strip_prefix("www.").map(str::to_owned).unwrap_or(host)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum HistoryRow {
    Header(String),
    Entry { url: String, title: String, host: String, time: String },
}

impl HistoryRow {
    pub fn url(&self) -> Option<&str> {
        match self {
            HistoryRow::Entry { url, .. } => Some(url),
            HistoryRow::Header(_) => None,
        }
    }
}

/// Rows (day headers + entries), newest first.
pub(crate) fn build_rows(entries: &[HistoryEntry], now_ms: i64, offset_min: i32) -> Vec<HistoryRow> {
    let mut sorted: Vec<&HistoryEntry> = entries.iter().collect();
    sorted.sort_by(|a, b| b.last_visit.cmp(&a.last_visit).then(b.id.cmp(&a.id)));
    let today = day_number(now_ms, offset_min);
    let mut rows = Vec::with_capacity(sorted.len() + 8);
    let mut current: Option<i64> = None;
    for e in sorted {
        let day = day_number(e.last_visit, offset_min);
        if current != Some(day) {
            current = Some(day);
            rows.push(HistoryRow::Header(day_label(day, today)));
        }
        let title = if e.title.trim().is_empty() { e.url.clone() } else { e.title.trim().to_owned() };
        rows.push(HistoryRow::Entry {
            url: e.url.clone(),
            title,
            host: host_of(&e.url),
            time: clock(e.last_visit, offset_min),
        });
    }
    rows
}

/// Index of the next selectable (entry) row after/before `from`, or the first/last
/// when there is no selection. `None` if no entry exists.
pub(crate) fn step_selection(rows: &[HistoryRow], from: Option<usize>, down: bool) -> Option<usize> {
    let is_entry = |i: &usize| matches!(rows[*i], HistoryRow::Entry { .. });
    match (from, down) {
        (None, true) => (0..rows.len()).find(is_entry),
        (None, false) => (0..rows.len()).rev().find(is_entry),
        (Some(i), true) => (i + 1..rows.len()).find(is_entry).or(Some(i)),
        (Some(i), false) => (0..i).rev().find(is_entry).or(Some(i)),
    }
}

/// Folders first, then stored position, then title.
pub(crate) fn sort_bookmarks(list: &mut [Bookmark]) {
    list.sort_by(|a, b| {
        b.is_folder
            .cmp(&a.is_folder)
            .then(a.position.cmp(&b.position))
            .then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase()))
            .then(a.id.cmp(&b.id))
    });
}

/// Date filter of the History rail (computed locally from visit times).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HistoryFilter {
    All,
    Today,
    Yesterday,
    Week,
    Older,
}

impl HistoryFilter {
    pub const ALL: [HistoryFilter; 5] =
        [HistoryFilter::All, HistoryFilter::Today, HistoryFilter::Yesterday, HistoryFilter::Week, HistoryFilter::Older];

    pub fn label(self) -> &'static str {
        match self {
            HistoryFilter::All => "All history",
            HistoryFilter::Today => "Today",
            HistoryFilter::Yesterday => "Yesterday",
            HistoryFilter::Week => "Last 7 days",
            HistoryFilter::Older => "Older",
        }
    }

    /// `day` and `today` are local day numbers (see [`day_number`]).
    pub fn matches(self, day: i64, today: i64) -> bool {
        let age = today - day;
        match self {
            HistoryFilter::All => true,
            HistoryFilter::Today => age <= 0,
            HistoryFilter::Yesterday => age == 1,
            HistoryFilter::Week => age <= 6,
            HistoryFilter::Older => age > 6,
        }
    }
}

/// Entries that pass `filter`.
pub(crate) fn filter_entries(entries: &[HistoryEntry], filter: HistoryFilter, now_ms: i64, offset_min: i32) -> Vec<HistoryEntry> {
    let today = day_number(now_ms, offset_min);
    entries.iter().filter(|e| filter.matches(day_number(e.last_visit, offset_min), today)).cloned().collect()
}

/// Indices between two row positions, inclusive, in ascending order.
pub(crate) fn range_between(a: usize, b: usize) -> std::ops::RangeInclusive<usize> {
    a.min(b)..=a.max(b)
}

/// Normalises a typed bookmark address: trims, adds `https://` to a bare host, and only
/// accepts http(s) URLs with a plausible host.
pub(crate) fn normalize_bookmark_url(input: &str) -> Result<String, &'static str> {
    let t = input.trim();
    if t.is_empty() {
        return Err("Enter an address.");
    }
    if t.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("The address can't contain spaces.");
    }
    let url = if t.contains("://") { t.to_owned() } else { format!("https://{t}") };
    let (scheme, rest) = url.split_once("://").unwrap_or(("", ""));
    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
        return Err("Only http and https addresses can be bookmarked.");
    }
    let host = host_of(&url);
    if host.is_empty() || rest.starts_with('/') || !(host.contains('.') || host == "localhost" || host.starts_with('[')) {
        return Err("Enter a valid address, for example example.com.");
    }
    Ok(url)
}

/// Folder path text ("Bookmarks / A / B") of `parent` from a flat bookmark list.
pub(crate) fn folder_path(all: &[Bookmark], parent: Option<i64>) -> String {
    let mut parts = Vec::new();
    let mut cur = parent;
    let mut guard = 0;
    while let Some(id) = cur {
        let Some(f) = all.iter().find(|b| b.id == id) else { break };
        parts.push(f.title.clone());
        cur = f.parent_id;
        guard += 1;
        if guard > 64 {
            break;
        }
    }
    parts.push("Bookmarks".into());
    parts.reverse();
    parts.join(" / ")
}

// ---- archive page (D-022) ----

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ArchiveRow {
    Header(String),
    Entry { id: i64, url: String, title: String, host: String, ago: String },
}

impl ArchiveRow {
    pub fn id(&self) -> Option<i64> {
        match self {
            ArchiveRow::Entry { id, .. } => Some(*id),
            ArchiveRow::Header(_) => None,
        }
    }
}

/// "Archived 5 min ago" style age of an archive entry.
pub(crate) fn ago_label(now_ms: i64, then_ms: i64) -> String {
    let secs = (now_ms - then_ms).max(0) / 1000;
    let plural = |n: i64, unit: &str| if n == 1 { format!("{n} {unit} ago") } else { format!("{n} {unit}s ago") };
    let s = match secs {
        0..=59 => "just now".to_owned(),
        60..=3599 => format!("{} min ago", secs / 60),
        3600..=86_399 => format!("{} h ago", secs / 3600),
        _ => plural(secs / 86_400, "day"),
    };
    format!("Archived {s}")
}

/// Rows (day headers by archive day + entries), newest first.
pub(crate) fn build_archive_rows(entries: &[ArchivedTab], now_ms: i64, offset_min: i32) -> Vec<ArchiveRow> {
    let mut sorted: Vec<&ArchivedTab> = entries.iter().collect();
    sorted.sort_by(|a, b| b.archived_ms.cmp(&a.archived_ms).then(b.id.cmp(&a.id)));
    let today = day_number(now_ms, offset_min);
    let mut rows = Vec::with_capacity(sorted.len() + 8);
    let mut current: Option<i64> = None;
    for e in sorted {
        let day = day_number(e.archived_ms, offset_min);
        if current != Some(day) {
            current = Some(day);
            rows.push(ArchiveRow::Header(day_label(day, today)));
        }
        let title = if e.title.trim().is_empty() { e.url.clone() } else { e.title.trim().to_owned() };
        rows.push(ArchiveRow::Entry {
            id: e.id,
            url: e.url.clone(),
            title,
            host: host_of(&e.url),
            ago: ago_label(now_ms, e.archived_ms),
        });
    }
    rows
}

/// Next/previous entry row (see [`step_selection`]).
pub(crate) fn step_archive_selection(rows: &[ArchiveRow], from: Option<usize>, down: bool) -> Option<usize> {
    let is_entry = |i: &usize| matches!(rows[*i], ArchiveRow::Entry { .. });
    match (from, down) {
        (None, true) => (0..rows.len()).find(is_entry),
        (None, false) => (0..rows.len()).rev().find(is_entry),
        (Some(i), true) => (i + 1..rows.len()).find(is_entry).or(Some(i)),
        (Some(i), false) => (0..i).rev().find(is_entry).or(Some(i)),
    }
}

/// Only web addresses are restored (the same rule as every library page).
pub(crate) fn restorable(url: &str) -> bool {
    url.starts_with("https://") || url.starts_with("http://")
}

/// Empty-state sentence following `tabs.archive_after`: (title, detail).
pub(crate) fn archive_empty_text(after: ArchiveAfter) -> (&'static str, &'static str) {
    match after {
        ArchiveAfter::Never => ("Archiving is off", "Tabs stay open until you close them. You can turn archiving on in Settings."),
        ArchiveAfter::Hours12 => ("No archived tabs", "Tabs you haven't used for 12 hours move here."),
        ArchiveAfter::Hours24 => ("No archived tabs", "Tabs you haven't used for 24 hours move here."),
        ArchiveAfter::Days7 => ("No archived tabs", "Tabs you haven't used for 7 days move here."),
        ArchiveAfter::Days30 => ("No archived tabs", "Tabs you haven't used for 30 days move here."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: i64, url: &str, title: &str, last_visit: i64) -> HistoryEntry {
        HistoryEntry { id, url: url.into(), title: title.into(), visit_count: 1, last_visit }
    }

    const DAY_MS: i64 = 86_400_000;

    #[test]
    fn civil_dates() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(19_723), (2024, 1, 1));
        assert_eq!(civil_from_days(19_782), (2024, 2, 29));
        assert_eq!(civil_from_days(-1), (1969, 12, 31));
    }

    #[test]
    fn labels() {
        let today = 19_723; // Mon 1 Jan 2024
        assert_eq!(day_label(today, today), "Today");
        assert_eq!(day_label(today - 1, today), "Yesterday");
        assert_eq!(day_label(today - 2, today), "Sat, 30 Dec 2023");
        assert_eq!(day_label(19_782 - 10, 19_782 + 5), "Mon, 19 Feb");
    }

    #[test]
    fn day_number_respects_offset() {
        let ms = 23 * 3_600_000; // 1970-01-01 23:00 UTC
        assert_eq!(day_number(ms, 0), 0);
        assert_eq!(day_number(ms, 120), 1);
        assert_eq!(day_number(ms, -1380 / 2), 0);
        assert_eq!(clock(ms, 120), "01:00");
        assert_eq!(clock(-60_000, 0), "23:59");
    }

    #[test]
    fn offsets() {
        assert_eq!(offset_from_clock(3600 * 12, 3600 * 10), 120);
        assert_eq!(offset_from_clock(3600, 3600 * 23), 120);
        assert_eq!(offset_from_clock(3600 * 23, 3600), -120);
        assert_eq!(offset_from_clock(3600 * 12 + 17, 3600 * 10), 120);
        assert_eq!(offset_from_clock(100, 100), 0);
        assert_eq!(offset_from_clock(3600 * 15 + 1800, 3600 * 10), 330);
    }

    #[test]
    fn hosts() {
        assert_eq!(host_of("https://www.Example.com:8443/a?b#c"), "example.com");
        assert_eq!(host_of("http://user:pw@sub.example.org/x"), "sub.example.org");
        assert_eq!(host_of("https://[::1]:80/"), "[::1]");
        assert_eq!(host_of("about:blank"), "about:blank");
        assert_eq!(host_of("file:///C:/a.txt"), "file:///C:/a.txt");
        assert_eq!(host_of("https://example.com"), "example.com");
    }

    #[test]
    fn rows_group_by_day_newest_first() {
        let now = 20_000 * DAY_MS + 12 * 3_600_000;
        let entries = vec![
            entry(1, "https://a.test/", "", now - 3_600_000),
            entry(2, "https://b.test/x", "  Bee ", now - DAY_MS),
            entry(3, "https://c.test/", "Sea", now - 60_000),
            entry(4, "https://d.test/", "Dee", now - 5 * DAY_MS),
        ];
        let rows = build_rows(&entries, now, 0);
        assert_eq!(rows[0], HistoryRow::Header("Today".into()));
        assert!(matches!(&rows[1], HistoryRow::Entry { title, .. } if title == "Sea"));
        assert!(matches!(&rows[2], HistoryRow::Entry { title, host, .. } if title == "https://a.test/" && host == "a.test"));
        assert_eq!(rows[3], HistoryRow::Header("Yesterday".into()));
        assert!(matches!(&rows[4], HistoryRow::Entry { title, .. } if title == "Bee"));
        assert!(matches!(&rows[5], HistoryRow::Header(_)));
        assert_eq!(rows.len(), 7);
    }

    #[test]
    fn selection_skips_headers() {
        let now = 20_000 * DAY_MS;
        let entries = vec![entry(1, "https://a.test/", "A", now), entry(2, "https://b.test/", "B", now - 2 * DAY_MS)];
        let rows = build_rows(&entries, now, 0); // H E H E
        assert_eq!(step_selection(&rows, None, true), Some(1));
        assert_eq!(step_selection(&rows, None, false), Some(3));
        assert_eq!(step_selection(&rows, Some(1), true), Some(3));
        assert_eq!(step_selection(&rows, Some(3), true), Some(3));
        assert_eq!(step_selection(&rows, Some(3), false), Some(1));
        assert_eq!(step_selection(&rows, Some(1), false), Some(1));
        assert_eq!(step_selection(&[], None, true), None);
    }

    #[test]
    fn history_filters() {
        let today = 100;
        assert!(HistoryFilter::Today.matches(100, today));
        assert!(!HistoryFilter::Today.matches(99, today));
        assert!(HistoryFilter::Yesterday.matches(99, today));
        assert!(HistoryFilter::Week.matches(94, today) && !HistoryFilter::Week.matches(93, today));
        assert!(HistoryFilter::Older.matches(93, today) && !HistoryFilter::Older.matches(94, today));
        assert!(HistoryFilter::All.matches(1, today));
    }

    #[test]
    fn bookmark_urls() {
        assert_eq!(normalize_bookmark_url(" example.com/a "), Ok("https://example.com/a".into()));
        assert_eq!(normalize_bookmark_url("http://localhost:3000"), Ok("http://localhost:3000".into()));
        assert!(normalize_bookmark_url("").is_err());
        assert!(normalize_bookmark_url("javascript:alert(1)").is_err());
        assert!(normalize_bookmark_url("ftp://x.com").is_err());
        assert!(normalize_bookmark_url("a b.com").is_err());
        assert!(normalize_bookmark_url("nodots").is_err());
        assert_eq!(range_between(5, 2).collect::<Vec<_>>(), vec![2, 3, 4, 5]);
    }

    #[test]
    fn folder_paths() {
        let f = |id, parent, t: &str| Bookmark { id, parent_id: parent, is_folder: true, title: t.into(), url: None, position: 0, created: 0 };
        let all = vec![f(1, None, "A"), f(2, Some(1), "B")];
        assert_eq!(folder_path(&all, Some(2)), "Bookmarks / A / B");
        assert_eq!(folder_path(&all, None), "Bookmarks");
    }

    #[test]
    fn bookmarks_folders_first() {
        let b = |id, folder, pos, title: &str| Bookmark {
            id,
            parent_id: None,
            is_folder: folder,
            title: title.into(),
            url: (!folder).then(|| "https://x.test/".into()),
            position: pos,
            created: 0,
        };
        let mut v = vec![b(1, false, 0, "Zed"), b(2, true, 5, "Folder"), b(3, false, 0, "alpha"), b(4, true, 1, "First")];
        sort_bookmarks(&mut v);
        let ids: Vec<i64> = v.iter().map(|x| x.id).collect();
        assert_eq!(ids, vec![4, 2, 3, 1]);
    }

    #[test]
    fn archive_rows_group_by_day_and_label_age() {
        let day = 86_400_000i64;
        let now = 10 * day + 5 * 3_600_000;
        let mk = |id, ms, title: &str| ArchivedTab { id, url: format!("https://www.ex{id}.com/p"), title: title.into(), space: 1, archived_ms: ms, last_active_ms: 0 };
        let rows = build_archive_rows(&[mk(1, now - 2 * day, "Old"), mk(2, now - 60_000, ""), mk(3, now - 120_000, "New")], now, 0);
        assert_eq!(rows.len(), 5);
        assert_eq!(rows[0], ArchiveRow::Header("Today".into()));
        assert!(matches!(&rows[1], ArchiveRow::Entry { id: 2, title, host, ago, .. } if title == "https://www.ex2.com/p" && host == "ex2.com" && ago == "Archived 1 min ago"));
        assert!(matches!(&rows[2], ArchiveRow::Entry { id: 3, .. }));
        assert!(matches!(&rows[3], ArchiveRow::Header(_)));
        assert!(matches!(&rows[4], ArchiveRow::Entry { id: 1, ago, .. } if ago == "Archived 2 days ago"));
        assert_eq!(step_archive_selection(&rows, None, true), Some(1));
        assert_eq!(step_archive_selection(&rows, Some(2), true), Some(4));
        assert_eq!(step_archive_selection(&rows, Some(1), false), Some(1));
    }

    #[test]
    fn archive_ago_and_empty_text() {
        assert_eq!(ago_label(5_000, 0), "Archived just now");
        assert_eq!(ago_label(3 * 3_600_000, 0), "Archived 3 h ago");
        assert_eq!(ago_label(86_400_000, 0), "Archived 1 day ago");
        assert_eq!(archive_empty_text(ArchiveAfter::Never).0, "Archiving is off");
        assert!(archive_empty_text(ArchiveAfter::Hours24).1.contains("24 hours"));
        assert!(archive_empty_text(ArchiveAfter::Days7).1.contains("7 days"));
        assert!(restorable("https://a.b/") && !restorable("unlisted://settings") && !restorable("file:///c"));
    }
}
