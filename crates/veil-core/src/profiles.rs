//! Separate profiles (D-032): independent cookies, site data, history, bookmarks, sessions and
//! settings. One profile per VEIL process: every profile has its own Chromium root folder, so
//! its own process singleton, and two profiles can be open at the same time.
//!
//! Folders under the user-data base (`%LOCALAPPDATA%\Unlisted\User Data`, see `data_dir`):
//! * the first profile ("default") is the base itself, exactly as before profiles existed
//!   (cookies in `Default/`, VEIL's data in `Default/veil/`): nothing is migrated;
//! * every other profile is `Profiles/<id>/` with the same layout inside;
//! * `profiles.toml` lists the profiles (id, name, colour). Every change re-reads it first, so
//!   two running profiles never undo each other's edits.
//!
//! A profile is chosen with `--veil-profile=<id>` on the command line; an id that is not in the
//! list is refused (the process does not start on a guessed folder).

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Id of the first profile, whose folder is the user-data base itself.
pub const DEFAULT_ID: &str = "default";
/// Command-line switch that selects a profile: `--veil-profile=<id>`.
pub const SWITCH: &str = "--veil-profile";
/// Most profiles.
pub const MAX_PROFILES: usize = 16;
/// Longest profile name, in characters.
pub const MAX_NAME: usize = 40;
/// Longest id, in bytes.
const MAX_ID: usize = 32;
const FILE: &str = "profiles.toml";
const DIR: &str = "Profiles";
/// Held open, unshared, by the running process of a profile.
const LOCK: &str = "veil-instance.lock";
/// A deleted profile's folder is renamed to this prefix first, then removed.
const TRASH: &str = ".deleted-";

/// The colour that marks a profile (avatar, window accent dot).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ProfileColor {
    #[default]
    Slate,
    Blue,
    Teal,
    Green,
    Amber,
    Orange,
    Rose,
    Violet,
}

impl ProfileColor {
    pub const ALL: [ProfileColor; 8] = [
        ProfileColor::Slate,
        ProfileColor::Blue,
        ProfileColor::Teal,
        ProfileColor::Green,
        ProfileColor::Amber,
        ProfileColor::Orange,
        ProfileColor::Rose,
        ProfileColor::Violet,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ProfileColor::Slate => "Slate",
            ProfileColor::Blue => "Blue",
            ProfileColor::Teal => "Teal",
            ProfileColor::Green => "Green",
            ProfileColor::Amber => "Amber",
            ProfileColor::Orange => "Orange",
            ProfileColor::Rose => "Rose",
            ProfileColor::Violet => "Violet",
        }
    }

    /// 0xRRGGBB. Mid-tone colours: white initials on them stay readable (a test checks 3:1).
    pub fn rgb(self) -> u32 {
        match self {
            ProfileColor::Slate => 0x5B6573,
            ProfileColor::Blue => 0x2F6FDB,
            ProfileColor::Teal => 0x167A7A,
            ProfileColor::Green => 0x2E7D3A,
            ProfileColor::Amber => 0x9A6A00,
            ProfileColor::Orange => 0xC2521B,
            ProfileColor::Rose => 0xC23B63,
            ProfileColor::Violet => 0x7348C8,
        }
    }

    /// The colour a new profile gets: the first one no profile uses yet.
    pub fn next_free(used: &[ProfileColor]) -> ProfileColor {
        Self::ALL.into_iter().skip(1).find(|c| !used.contains(c)).unwrap_or(ProfileColor::Blue)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Profile {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub color: ProfileColor,
}

impl Profile {
    pub fn is_default(&self) -> bool {
        self.id == DEFAULT_ID
    }

    /// The letter shown in the avatar.
    pub fn initial(&self) -> String {
        self.name.chars().find(|c| c.is_alphanumeric()).map_or_else(|| "?".to_owned(), |c| c.to_uppercase().collect())
    }
}

/// Why a profile change was refused. The messages are shown to the user as they are.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum ProfileError {
    #[error("Enter a name.")]
    EmptyName,
    #[error("Use at most 40 characters.")]
    NameTooLong,
    #[error("A profile with this name already exists.")]
    DuplicateName,
    #[error("Unlisted supports at most 16 profiles.")]
    TooMany,
    #[error("This profile no longer exists.")]
    NotFound,
    #[error("The first profile cannot be deleted.")]
    Default,
    #[error("This profile is open in this window. Open another profile to delete it.")]
    Current,
    #[error("This profile is open. Close its windows, then try again.")]
    InUse,
    #[error("{0}")]
    Io(String),
}

impl From<io::Error> for ProfileError {
    fn from(e: io::Error) -> Self {
        ProfileError::Io(format!("The profile folder could not be changed: {e}"))
    }
}

/// The list of profiles (`profiles.toml`). Always holds the default profile, first.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Registry {
    #[serde(default)]
    profiles: Vec<Profile>,
}

impl Default for Registry {
    fn default() -> Self {
        Registry { profiles: vec![default_profile()] }
    }
}

fn default_profile() -> Profile {
    Profile { id: DEFAULT_ID.to_owned(), name: "Main".to_owned(), color: ProfileColor::Slate }
}

/// `true` for an id that can name a folder: 1..=32 of `a-z 0-9 -`, starting with a letter or digit.
pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_ID
        && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !id.starts_with('-')
}

/// A trimmed name with control characters removed, or why it is refused.
pub fn clean_name(name: &str) -> Result<String, ProfileError> {
    let s: String = name.chars().filter(|c| !c.is_control()).collect::<String>().trim().to_owned();
    if s.is_empty() {
        return Err(ProfileError::EmptyName);
    }
    if s.chars().count() > MAX_NAME {
        return Err(ProfileError::NameTooLong);
    }
    Ok(s)
}

impl Registry {
    /// Reads `<base>/profiles.toml`; a missing or unreadable file is the default list.
    pub fn load(base: &Path) -> Registry {
        let path = base.join(FILE);
        let reg = match fs::read_to_string(&path) {
            Ok(text) => toml::from_str::<Registry>(&text).unwrap_or_else(|e| {
                tracing::warn!("profiles.toml is not valid, using the default list: {e}");
                Registry::default()
            }),
            Err(_) => Registry::default(),
        };
        reg.normalized()
    }

    /// Writes `<base>/profiles.toml` (temporary file, then rename).
    pub fn save(&self, base: &Path) -> io::Result<()> {
        fs::create_dir_all(base)?;
        let text = toml::to_string_pretty(self).map_err(io::Error::other)?;
        let path = base.join(FILE);
        let tmp = base.join(format!("{FILE}.tmp"));
        fs::write(&tmp, text)?;
        fs::rename(&tmp, &path)
    }

    /// Default first, valid and distinct ids, clean names, at most [`MAX_PROFILES`].
    fn normalized(self) -> Registry {
        let mut out: Vec<Profile> = Vec::new();
        let default = self.profiles.iter().find(|p| p.id == DEFAULT_ID).cloned().unwrap_or_else(default_profile);
        for p in std::iter::once(default).chain(self.profiles.into_iter().filter(|p| p.id != DEFAULT_ID)) {
            if !valid_id(&p.id) || out.iter().any(|q| q.id == p.id) || out.len() >= MAX_PROFILES {
                continue;
            }
            let name = clean_name(&p.name).unwrap_or_else(|_| "Profile".to_owned());
            out.push(Profile { name, ..p });
        }
        Registry { profiles: out }
    }

    pub fn profiles(&self) -> &[Profile] {
        &self.profiles
    }

    pub fn get(&self, id: &str) -> Option<&Profile> {
        self.profiles.iter().find(|p| p.id == id)
    }

    fn check_name(&self, name: &str, except: Option<&str>) -> Result<String, ProfileError> {
        let name = clean_name(name)?;
        let taken = self.profiles.iter().any(|p| Some(p.id.as_str()) != except && p.name.to_lowercase() == name.to_lowercase());
        if taken { Err(ProfileError::DuplicateName) } else { Ok(name) }
    }

    /// Adds a profile with a new id (`profile-<n>`, never reused while its folder exists:
    /// `folder_exists` is asked about each candidate).
    pub fn create(&mut self, name: &str, color: ProfileColor, folder_exists: impl Fn(&str) -> bool) -> Result<Profile, ProfileError> {
        if self.profiles.len() >= MAX_PROFILES {
            return Err(ProfileError::TooMany);
        }
        let name = self.check_name(name, None)?;
        let id = (1..)
            .map(|n| format!("profile-{n}"))
            .find(|id| self.get(id).is_none() && !folder_exists(id))
            .unwrap_or_default();
        let p = Profile { id, name, color };
        self.profiles.push(p.clone());
        Ok(p)
    }

    pub fn rename(&mut self, id: &str, name: &str) -> Result<(), ProfileError> {
        let name = self.check_name(name, Some(id))?;
        let p = self.profiles.iter_mut().find(|p| p.id == id).ok_or(ProfileError::NotFound)?;
        p.name = name;
        Ok(())
    }

    pub fn set_color(&mut self, id: &str, color: ProfileColor) -> Result<(), ProfileError> {
        let p = self.profiles.iter_mut().find(|p| p.id == id).ok_or(ProfileError::NotFound)?;
        p.color = color;
        Ok(())
    }

    fn remove(&mut self, id: &str) -> Result<Profile, ProfileError> {
        if id == DEFAULT_ID {
            return Err(ProfileError::Default);
        }
        let at = self.profiles.iter().position(|p| p.id == id).ok_or(ProfileError::NotFound)?;
        Ok(self.profiles.remove(at))
    }
}

/// The Chromium root folder of a profile.
pub fn data_root(base: &Path, id: &str) -> PathBuf {
    if id == DEFAULT_ID { base.to_path_buf() } else { base.join(DIR).join(id) }
}

/// VEIL's own data of a profile (settings, history, bookmarks, sessions).
pub fn veil_dir(base: &Path, id: &str) -> PathBuf {
    data_root(base, id).join("Default").join("veil")
}

/// The profile named by `--veil-profile=<id>` (or `--veil-profile <id>`); `None` when the switch
/// is absent. `Some(Err(raw))` when it names something that is not a valid id.
pub fn id_from_args<S: AsRef<str>>(args: &[S]) -> Option<Result<String, String>> {
    let mut it = args.iter().skip(1).map(AsRef::as_ref);
    while let Some(a) = it.next() {
        if a == "--" || a.eq_ignore_ascii_case("--single-argument") {
            break; // what follows are addresses, never switches
        }
        let raw = if let Some(v) = a.strip_prefix(SWITCH).and_then(|r| r.strip_prefix('=')) {
            v.to_owned()
        } else if a == SWITCH {
            it.next().unwrap_or_default().to_owned()
        } else {
            continue;
        };
        let raw = raw.trim().trim_matches('"').to_owned();
        return Some(if valid_id(&raw) { Ok(raw) } else { Err(raw) });
    }
    None
}

/// Held for the life of a profile's process: another process can see the profile is open.
pub struct InstanceLock {
    _file: fs::File,
}

/// Takes the lock of the profile whose root folder is `root`.
pub fn lock(root: &Path) -> io::Result<InstanceLock> {
    fs::create_dir_all(root)?;
    let mut o = fs::OpenOptions::new();
    o.read(true).write(true).create(true).truncate(false);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        o.share_mode(0);
    }
    Ok(InstanceLock { _file: o.open(root.join(LOCK))? })
}

/// `true` while another process holds the lock of the profile at `root`.
pub fn in_use(root: &Path) -> bool {
    let path = root.join(LOCK);
    if !path.exists() {
        return false;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // ERROR_SHARING_VIOLATION: the running process holds it unshared.
        matches!(fs::OpenOptions::new().read(true).share_mode(0).open(&path), Err(e) if e.raw_os_error() == Some(32))
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// Creates a profile: re-reads the list, adds the profile, saves. Its folder is created when
/// the profile is first opened.
pub fn create(base: &Path, name: &str, color: ProfileColor) -> Result<Profile, ProfileError> {
    let mut reg = Registry::load(base);
    let p = reg.create(name, color, |id| data_root(base, id).exists())?;
    reg.save(base)?;
    Ok(p)
}

pub fn rename(base: &Path, id: &str, name: &str) -> Result<(), ProfileError> {
    let mut reg = Registry::load(base);
    reg.rename(id, name)?;
    reg.save(base)?;
    Ok(())
}

pub fn set_color(base: &Path, id: &str, color: ProfileColor) -> Result<(), ProfileError> {
    let mut reg = Registry::load(base);
    reg.set_color(id, color)?;
    reg.save(base)?;
    Ok(())
}

/// Deletes a profile and everything in it (cookies, history, bookmarks, settings). Refused for
/// the first profile, for `current` (the caller's own) and for a profile open in another
/// process. The folder is first renamed aside (an open file inside makes that fail, and nothing
/// is lost), then removed from the list; the returned folder is what is left to remove.
pub fn delete(base: &Path, id: &str, current: &str) -> Result<Option<PathBuf>, ProfileError> {
    if id == DEFAULT_ID {
        return Err(ProfileError::Default);
    }
    if id == current {
        return Err(ProfileError::Current);
    }
    let mut reg = Registry::load(base);
    if reg.get(id).is_none() {
        return Err(ProfileError::NotFound);
    }
    let root = data_root(base, id);
    if in_use(&root) {
        return Err(ProfileError::InUse);
    }
    let trash = if root.exists() {
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis());
        let to = base.join(DIR).join(format!("{TRASH}{id}-{stamp}"));
        fs::rename(&root, &to).map_err(|e| {
            if e.kind() == io::ErrorKind::PermissionDenied { ProfileError::InUse } else { ProfileError::from(e) }
        })?;
        Some(to)
    } else {
        None
    };
    reg.remove(id)?;
    if let Err(e) = reg.save(base) {
        // Put the folder back: the profile stays listed and whole.
        if let Some(t) = &trash {
            let _ = fs::rename(t, &root);
        }
        return Err(e.into());
    }
    Ok(trash)
}

/// Removes folders left by deletions that did not finish (VEIL closed during the removal).
pub fn sweep_deleted(base: &Path) {
    let Ok(entries) = fs::read_dir(base.join(DIR)) else { return };
    for e in entries.flatten() {
        if e.file_name().to_string_lossy().starts_with(TRASH) {
            let _ = fs::remove_dir_all(e.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_list_and_normalization() {
        let reg = Registry::default();
        assert_eq!(reg.profiles().len(), 1);
        assert!(reg.profiles()[0].is_default());
        // Default moved last, a bad id, a duplicate id and an empty name.
        let text = r#"
            [[profiles]]
            id = "work"
            name = "Work"
            color = "blue"
            [[profiles]]
            id = "../evil"
            name = "Evil"
            [[profiles]]
            id = "work"
            name = "Again"
            [[profiles]]
            id = "x"
            name = "   "
            [[profiles]]
            id = "default"
            name = "Home"
            color = "unknown-colour"
        "#;
        // An unknown colour makes the whole file invalid: the list falls back to the default.
        assert!(toml::from_str::<Registry>(text).is_err());
        let text = text.replace("unknown-colour", "green");
        let reg = toml::from_str::<Registry>(&text).unwrap().normalized();
        let ids: Vec<&str> = reg.profiles().iter().map(|p| p.id.as_str()).collect();
        assert_eq!(ids, ["default", "work", "x"]);
        assert_eq!(reg.profiles()[0].name, "Home");
        assert_eq!(reg.get("x").unwrap().name, "Profile");
    }

    #[test]
    fn ids_names_and_args() {
        assert!(valid_id("profile-12"));
        for bad in ["", "-a", "A", "a/b", "..", "a b", "a\\b", &"a".repeat(33)] {
            assert!(!valid_id(bad), "{bad}");
        }
        assert_eq!(clean_name("  Work\u{7} "), Ok("Work".into()));
        assert_eq!(clean_name(" "), Err(ProfileError::EmptyName));
        assert_eq!(clean_name(&"x".repeat(41)), Err(ProfileError::NameTooLong));

        let args = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(id_from_args(&args(&["veil.exe"])), None);
        assert_eq!(id_from_args(&args(&["veil.exe", "--veil-profile=profile-2"])), Some(Ok("profile-2".into())));
        assert_eq!(id_from_args(&args(&["veil.exe", "--veil-profile", "work", "https://a.b"])), Some(Ok("work".into())));
        assert_eq!(id_from_args(&args(&["veil.exe", "--veil-profile=..\\x"])), Some(Err("..\\x".into())));
        // After --single-argument everything is one address, even a switch-like text.
        assert_eq!(id_from_args(&args(&["veil.exe", "--single-argument", "--veil-profile=work"])), None);
    }

    #[test]
    fn create_rename_colour_and_ids_are_not_reused() {
        let mut reg = Registry::default();
        let a = reg.create("Work", ProfileColor::Blue, |_| false).unwrap();
        assert_eq!(a.id, "profile-1");
        assert_eq!(reg.create("work", ProfileColor::Blue, |_| false), Err(ProfileError::DuplicateName));
        // profile-2's folder is still on disk (a deletion in progress): skipped.
        let b = reg.create("School", ProfileColor::Teal, |id| id == "profile-2").unwrap();
        assert_eq!(b.id, "profile-3");
        assert_eq!(reg.rename("profile-1", "School"), Err(ProfileError::DuplicateName));
        reg.rename("profile-1", "Office").unwrap();
        reg.rename("profile-1", "office").unwrap(); // its own name, other case
        reg.set_color("profile-3", ProfileColor::Rose).unwrap();
        assert_eq!(reg.get("profile-3").unwrap().color, ProfileColor::Rose);
        assert_eq!(reg.remove(DEFAULT_ID), Err(ProfileError::Default));
        for i in reg.profiles().len()..MAX_PROFILES {
            reg.create(&format!("P{i}"), ProfileColor::Slate, |_| false).unwrap();
        }
        assert_eq!(reg.create("One more", ProfileColor::Slate, |_| false), Err(ProfileError::TooMany));
        assert_eq!(ProfileColor::next_free(&[ProfileColor::Slate, ProfileColor::Blue]), ProfileColor::Teal);
    }

    #[test]
    fn folders_lock_and_delete() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path();
        assert_eq!(data_root(base, DEFAULT_ID), base);
        assert_eq!(veil_dir(base, "profile-1"), base.join("Profiles").join("profile-1").join("Default").join("veil"));

        let p = create(base, "Work", ProfileColor::Blue).unwrap();
        assert_eq!(Registry::load(base).profiles().len(), 2);
        let root = data_root(base, &p.id);
        fs::create_dir_all(veil_dir(base, &p.id)).unwrap();
        fs::write(veil_dir(base, &p.id).join("settings.toml"), "x").unwrap();

        assert_eq!(delete(base, DEFAULT_ID, DEFAULT_ID), Err(ProfileError::Default));
        assert_eq!(delete(base, &p.id, &p.id), Err(ProfileError::Current));
        {
            let _held = lock(&root).unwrap();
            if cfg!(windows) {
                assert!(in_use(&root));
                assert_eq!(delete(base, &p.id, DEFAULT_ID), Err(ProfileError::InUse));
                assert!(root.join("Default").exists(), "nothing removed while in use");
            }
        }
        assert!(!in_use(&root));
        let trash = delete(base, &p.id, DEFAULT_ID).unwrap().unwrap();
        assert!(!root.exists() && trash.exists());
        assert_eq!(Registry::load(base).profiles().len(), 1);
        sweep_deleted(base);
        assert!(!trash.exists());
        assert_eq!(delete(base, &p.id, DEFAULT_ID), Err(ProfileError::NotFound));
    }

    #[test]
    fn avatar_colours_are_readable_with_white_text() {
        fn lum(rgb: u32) -> f64 {
            let ch = |s: u32| {
                let c = f64::from(s & 0xFF) / 255.0;
                if c <= 0.03928 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
            };
            0.2126 * ch(rgb >> 16) + 0.7152 * ch(rgb >> 8) + 0.0722 * ch(rgb)
        }
        for c in ProfileColor::ALL {
            let ratio = 1.05 / (lum(c.rgb()) + 0.05);
            assert!(ratio >= 3.0, "{c:?} {ratio:.2}");
        }
        let p = Profile { id: "a".into(), name: " école".into(), color: ProfileColor::Blue };
        assert_eq!(p.initial(), "É");
    }
}
