//! Locating browser profiles (existence checks + small JSON/INI reads only).

use crate::{BrowserKind, SourceProfile};
use std::path::{Path, PathBuf};

pub(crate) fn detect_in(local: Option<&Path>, roaming: Option<&Path>) -> Vec<SourceProfile> {
    let mut out = Vec::new();
    if let Some(l) = local {
        for (kind, rel) in [
            (BrowserKind::Chrome, "Google/Chrome/User Data"),
            (BrowserKind::Edge, "Microsoft/Edge/User Data"),
            (BrowserKind::Brave, "BraveSoftware/Brave-Browser/User Data"),
            (BrowserKind::Vivaldi, "Vivaldi/User Data"),
        ] {
            chromium_user_data(kind, &l.join(rel), &mut out);
        }
    }
    if let Some(r) = roaming {
        let opera = r.join("Opera Software/Opera Stable");
        if let Some(p) = chromium_profile(BrowserKind::Opera, "Default".into(), opera) {
            out.push(p);
        }
        firefox(&r.join("Mozilla/Firefox"), &mut out);
    }
    out
}

fn chromium_profile(browser: BrowserKind, name: String, path: PathBuf) -> Option<SourceProfile> {
    let has_bookmarks = path.join("Bookmarks").is_file();
    let has_history = path.join("History").is_file();
    (has_bookmarks || has_history).then_some(SourceProfile { browser, name, path, has_bookmarks, has_history })
}

fn profile_order(dir: &str) -> Option<u32> {
    if dir == "Default" {
        return Some(0);
    }
    dir.strip_prefix("Profile ")?.parse::<u32>().ok().map(|n| n.saturating_add(1))
}

fn chromium_user_data(kind: BrowserKind, root: &Path, out: &mut Vec<SourceProfile>) {
    let Ok(rd) = std::fs::read_dir(root) else { return };
    let names: Option<serde_json::Value> = std::fs::read(root.join("Local State"))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok());
    let mut dirs: Vec<(u32, String)> = rd
        .flatten()
        .filter_map(|e| {
            let n = e.file_name().to_string_lossy().into_owned();
            profile_order(&n).map(|o| (o, n))
        })
        .collect();
    dirs.sort();
    for (_, dir) in dirs {
        let display = names
            .as_ref()
            .and_then(|v| v.pointer("/profile/info_cache"))
            .and_then(|c| c.get(&dir))
            .and_then(|p| p.get("name"))
            .and_then(|n| n.as_str())
            .filter(|n| !n.is_empty())
            .unwrap_or(&dir)
            .to_string();
        if let Some(p) = chromium_profile(kind, display, root.join(&dir)) {
            out.push(p);
        }
    }
}

fn firefox(base: &Path, out: &mut Vec<SourceProfile>) {
    let Ok(ini) = std::fs::read_to_string(base.join("profiles.ini")) else { return };
    for (name, path) in parse_profiles_ini(&ini) {
        let path = if path.is_absolute() { path } else { base.join(path) };
        if path.join("places.sqlite").is_file() {
            // Bookmarks and history live in the same database.
            out.push(SourceProfile { browser: BrowserKind::Firefox, name, path, has_bookmarks: true, has_history: true });
        }
    }
}

/// `(Name, Path)` of every `[ProfileN]` section; `IsRelative=0` paths are absolute.
fn parse_profiles_ini(text: &str) -> Vec<(String, PathBuf)> {
    let mut out = Vec::new();
    let mut cur: Option<(Option<String>, Option<String>, bool)> = None;
    let mut flush = |c: Option<(Option<String>, Option<String>, bool)>| {
        // Relative vs absolute is decided by the path itself (IsRelative is redundant).
        if let Some((Some(name), Some(path), _)) = c {
            out.push((name, PathBuf::from(path.replace('/', "\\"))));
        }
    };
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            flush(cur.take());
            if line.to_ascii_lowercase().starts_with("[profile") {
                cur = Some((None, None, true));
            }
        } else if let (Some(c), Some((k, v))) = (cur.as_mut(), line.split_once('=')) {
            match k.trim().to_ascii_lowercase().as_str() {
                "name" => c.0 = Some(v.trim().to_string()),
                "path" => c.1 = Some(v.trim().to_string()),
                "isrelative" => c.2 = v.trim() != "0",
                _ => {}
            }
        }
    }
    flush(cur.take());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn touch(p: &Path) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, b"x").unwrap();
    }

    #[test]
    fn detects_chromium_profiles_with_display_names() {
        let t = tempfile::tempdir().unwrap();
        let ud = t.path().join("Google/Chrome/User Data");
        touch(&ud.join("Default/Bookmarks"));
        touch(&ud.join("Profile 2/History"));
        touch(&ud.join("Profile 3/Cookies")); // nothing importable -> skipped
        touch(&ud.join("System Profile/History")); // not a profile dir
        std::fs::write(
            ud.join("Local State"),
            br#"{"profile":{"info_cache":{"Default":{"name":"Person 1"},"Profile 2":{"name":"Work"}}}}"#,
        )
        .unwrap();
        touch(&t.path().join("Vivaldi/User Data/Default/Bookmarks"));
        let found = detect_in(Some(t.path()), None);
        assert_eq!(found.len(), 3);
        assert_eq!(found[0].name, "Person 1");
        assert!(found[0].has_bookmarks && !found[0].has_history);
        assert_eq!(found[1].name, "Work");
        assert!(!found[1].has_bookmarks && found[1].has_history);
        assert_eq!(found[2].browser, BrowserKind::Vivaldi);
        assert_eq!(found[2].name, "Default"); // no Local State -> dir name
    }

    #[test]
    fn detects_opera_and_firefox() {
        let t = tempfile::tempdir().unwrap();
        touch(&t.path().join("Opera Software/Opera Stable/History"));
        let ff = t.path().join("Mozilla/Firefox");
        touch(&ff.join("Profiles/abc.default-release/places.sqlite"));
        let abs = t.path().join("elsewhere");
        touch(&abs.join("places.sqlite"));
        let ini = format!(
            "[Install123]\nDefault=Profiles/abc.default-release\n\n[Profile1]\nName=other\nIsRelative=0\nPath={}\n\n[Profile0]\nName=default-release\nIsRelative=1\nPath=Profiles/abc.default-release\n\n[Profile2]\nName=gone\nIsRelative=1\nPath=Profiles/missing\n",
            abs.display()
        );
        std::fs::write(ff.join("profiles.ini"), ini).unwrap();
        let found = detect_in(None, Some(t.path()));
        assert_eq!(found.len(), 3);
        assert_eq!(found[0].browser, BrowserKind::Opera);
        assert!(found[0].has_history && !found[0].has_bookmarks);
        let names: Vec<_> = found[1..].iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["other", "default-release"]);
    }

    #[test]
    fn missing_roots_are_fine() {
        let t = tempfile::tempdir().unwrap();
        assert!(detect_in(Some(t.path()), Some(t.path())).is_empty());
        assert!(detect_in(None, None).is_empty());
    }
}
