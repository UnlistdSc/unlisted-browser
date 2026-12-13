//! Where the browser keeps its data, and the one-time move of VEIL's folder (D-040).
//!
//! The browser was called VEIL and kept everything in `%LOCALAPPDATA%\Veil\User Data`. Now it is
//! Unlisted, with `%LOCALAPPDATA%\Unlisted\User Data`. At start, before the engine opens anything,
//! [`resolve`] moves the old folder to the new place once, as one rename on the same volume
//! (nothing is copied, so there is never a half-moved profile):
//!
//! * the new folder holds data: it is used; an old folder next to it is left alone;
//! * only the old folder exists and no process has it open: it is renamed to the new place;
//! * an old VEIL (or another browser process) still has it open, or the rename fails (a file in
//!   use, another volume): this session keeps using the old folder, which stays whole, and the
//!   next start tries again. Running on the old folder also lets CEF's process singleton hand the
//!   launch to that running instance, so the user's data is never split between two folders.
//!
//! The user-data base holds every profile (D-032: the first one is the base itself, the others
//! are `Profiles/<id>`), so moving the base moves all of them. Nothing the browser reads back
//! stores the absolute path of the base: a scan of a used profile found it only in LevelDB's
//! diagnostic `LOG` text files, which LevelDB rewrites on its own. The files need no rewriting.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// `%LOCALAPPDATA%\<NEW_DIR>\User Data`.
pub const NEW_DIR: &str = "Unlisted";
/// The folder VEIL used: `%LOCALAPPDATA%\<LEGACY_DIR>\User Data`.
pub const LEGACY_DIR: &str = "Veil";
pub const USER_DATA: &str = "User Data";
/// Chromium's process-singleton lock, held open by a running browser process in its root.
const CHROMIUM_LOCK: &str = "lockfile";
/// Where VEIL's updater put downloaded installers (`%LOCALAPPDATA%\Veil\updates`).
const LEGACY_UPDATES: &str = "updates";

/// What a folder looks like.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Found {
    Missing,
    /// An empty directory (nothing to keep).
    Empty,
    /// A directory with something in it (or a file where a directory belongs: never touched).
    Used,
}

impl Found {
    pub fn of(path: &Path) -> Found {
        match fs::symlink_metadata(path) {
            Err(_) => Found::Missing,
            Ok(m) if m.is_dir() => match fs::read_dir(path).map(|mut rd| rd.next().is_none()) {
                Ok(true) => Found::Empty,
                _ => Found::Used,
            },
            Ok(_) => Found::Used,
        }
    }
}

/// What to do at start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Plan {
    /// Use the new folder: it has data, or there is nothing to move (fresh start).
    New,
    /// Rename the old folder to the new place, then use it.
    Move,
    /// Use the old folder for this session: a process has it open. Moved on a later start.
    Old,
}

/// The decision, from what exists. Pure.
pub fn plan(new: Found, old: Found, old_in_use: bool) -> Plan {
    match (new, old) {
        // Data in the new folder always wins; the old one is never touched then.
        (Found::Used, _) => Plan::New,
        (_, Found::Missing) => Plan::New,
        _ if old_in_use => Plan::Old,
        _ => Plan::Move,
    }
}

/// How the start went, for the log (written once logging is set up).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Nothing to move.
    Current,
    /// Both folders hold data; the new one is used, the old one left as it is.
    BothExist,
    /// The old folder was moved to the new place.
    Moved,
    /// A process has the old folder open; this session uses it.
    OldInUse,
    /// The rename failed; this session uses the old folder.
    MoveFailed(String),
}

/// Result of [`resolve`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Resolved {
    /// The user-data base for this session.
    pub root: PathBuf,
    pub outcome: Outcome,
}

/// `<local app data>\Unlisted\User Data`.
pub fn new_root(local_app_data: &Path) -> PathBuf {
    local_app_data.join(NEW_DIR).join(USER_DATA)
}

/// `<local app data>\Veil\User Data`.
pub fn legacy_root(local_app_data: &Path) -> PathBuf {
    local_app_data.join(LEGACY_DIR).join(USER_DATA)
}

/// Picks the user-data base under `local_app_data` (`%LOCALAPPDATA%`), moving VEIL's folder to
/// the new place when that is safe. Must run before the engine starts and before any lock is
/// taken in either folder. Never deletes anything but empty folders and VEIL's downloaded
/// installers.
pub fn resolve(local_app_data: &Path) -> Resolved {
    let new = new_root(local_app_data);
    let old = legacy_root(local_app_data);
    let (new_state, old_state) = (Found::of(&new), Found::of(&old));
    let in_use = old_state != Found::Missing && new_state != Found::Used && open_by_a_process(&old);
    let resolved = match plan(new_state, old_state, in_use) {
        Plan::New if new_state == Found::Used && old_state == Found::Used => Resolved { root: new, outcome: Outcome::BothExist },
        Plan::New => Resolved { root: new, outcome: Outcome::Current },
        Plan::Old => Resolved { root: old, outcome: Outcome::OldInUse },
        Plan::Move => match move_folder(&old, &new) {
            Ok(()) => Resolved { root: new, outcome: Outcome::Moved },
            Err(e) => {
                // Look again: another process starting at the same moment may have moved it.
                let root = if Found::of(&new) == Found::Used || Found::of(&old) == Found::Missing { new } else { old };
                Resolved { root, outcome: Outcome::MoveFailed(e.to_string()) }
            }
        },
    };
    if resolved.root != legacy_root(local_app_data) {
        remove_legacy_leftovers(local_app_data);
    }
    resolved
}

/// Renames `old` to `new` (same volume: one atomic rename, nothing copied). An empty `new` is
/// removed first; its parent is created. Fails, changing nothing, while a file inside `old` is
/// open (Windows refuses to rename a folder with open files below it).
fn move_folder(old: &Path, new: &Path) -> io::Result<()> {
    if Found::of(new) == Found::Empty {
        fs::remove_dir(new)?;
    }
    let parent = new.parent().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "no parent folder"))?;
    let created_parent = !parent.exists();
    fs::create_dir_all(parent)?;
    if new.exists() {
        return Err(io::Error::new(io::ErrorKind::AlreadyExists, "the new folder appeared meanwhile"));
    }
    let r = fs::rename(old, new);
    if r.is_err() && created_parent {
        let _ = fs::remove_dir(parent);
    }
    r
}

/// True while a browser process has the old base or one of its profiles (D-032) open:
/// Chromium's `lockfile` or our instance lock is held in a profile root.
fn open_by_a_process(base: &Path) -> bool {
    let mut roots = vec![base.to_path_buf()];
    if let Ok(rd) = fs::read_dir(base.join("Profiles")) {
        roots.extend(rd.flatten().map(|e| e.path()).filter(|p| p.is_dir()));
    }
    roots.iter().any(|r| held_open(&r.join(CHROMIUM_LOCK)) || crate::profiles::in_use(r))
}

/// `true` when another process holds `path` open without sharing it (Chromium opens its
/// `lockfile` for writing, delete-on-close; a stale one left by a power loss is not held).
fn held_open(path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // ERROR_SHARING_VIOLATION: a running process has it open.
        matches!(fs::OpenOptions::new().read(true).share_mode(0).open(path), Err(e) if e.raw_os_error() == Some(32))
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// After the move (or when the new folder is in use): VEIL's downloaded installers in
/// `Veil\updates` (only `.exe` / `.part` files, which only the updater wrote there), then the
/// `updates` and `Veil` folders if they are empty. Best effort: a file still in use (the setup
/// that just installed this version may still be exiting) is retried at the next start.
fn remove_legacy_leftovers(local_app_data: &Path) {
    let legacy = local_app_data.join(LEGACY_DIR);
    let updates = legacy.join(LEGACY_UPDATES);
    if let Ok(rd) = fs::read_dir(&updates) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_ascii_lowercase();
            if e.file_type().is_ok_and(|t| t.is_file()) && (name.ends_with(".exe") || name.ends_with(".part")) {
                let _ = fs::remove_file(e.path());
            }
        }
        let _ = fs::remove_dir(&updates);
    }
    // Only an empty folder is removed (remove_dir refuses anything else).
    let _ = fs::remove_dir(&legacy);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decision_table() {
        use Found::*;
        // Fresh start: nothing anywhere.
        assert_eq!(plan(Missing, Missing, false), Plan::New);
        // The new folder has data: always used, the old one never touched (in use or not).
        for old in [Missing, Empty, Used] {
            for busy in [false, true] {
                assert_eq!(plan(Used, old, busy), Plan::New, "{old:?} {busy}");
            }
        }
        // Only the old folder: moved, unless a process has it open.
        assert_eq!(plan(Missing, Used, false), Plan::Move);
        assert_eq!(plan(Missing, Used, true), Plan::Old);
        // An empty new folder does not count as data.
        assert_eq!(plan(Empty, Used, false), Plan::Move);
        assert_eq!(plan(Empty, Used, true), Plan::Old);
        // No old folder: the new one, even if empty.
        assert_eq!(plan(Empty, Missing, false), Plan::New);
    }

    fn fake_profile(base: &Path) {
        let veil = base.join("Default").join("veil");
        fs::create_dir_all(&veil).unwrap();
        fs::write(veil.join("settings.toml"), "x = 1\n").unwrap();
        fs::write(base.join("Default").join("Cookies"), b"cookies").unwrap();
        let other = base.join("Profiles").join("work").join("Default").join("veil");
        fs::create_dir_all(&other).unwrap();
        fs::write(other.join("veil.db"), b"db").unwrap();
        fs::write(base.join("profiles.toml"), "[[profiles]]\nid = \"work\"\nname = \"Work\"\n").unwrap();
    }

    fn assert_profile(base: &Path) {
        assert_eq!(fs::read(base.join("Default").join("veil").join("settings.toml")).unwrap(), b"x = 1\n");
        assert_eq!(fs::read(base.join("Default").join("Cookies")).unwrap(), b"cookies");
        assert_eq!(fs::read(base.join("Profiles").join("work").join("Default").join("veil").join("veil.db")).unwrap(), b"db");
        assert!(base.join("profiles.toml").is_file());
    }

    #[test]
    fn moves_the_old_folder_once_and_cleans_up() {
        let tmp = tempfile::tempdir().unwrap();
        let lad = tmp.path();
        fake_profile(&legacy_root(lad));
        let updates = lad.join(LEGACY_DIR).join("updates");
        fs::create_dir_all(&updates).unwrap();
        fs::write(updates.join("Unlisted-Setup-0.5.0-x64.exe"), b"setup").unwrap();

        let r = resolve(lad);
        assert_eq!(r, Resolved { root: new_root(lad), outcome: Outcome::Moved });
        assert_profile(&new_root(lad));
        // `Veil` was left empty, so it is gone.
        assert!(!lad.join(LEGACY_DIR).exists());

        // Second start: nothing more to do.
        assert_eq!(resolve(lad), Resolved { root: new_root(lad), outcome: Outcome::Current });
        assert_profile(&new_root(lad));
    }

    #[test]
    fn keeps_other_things_in_the_old_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let lad = tmp.path();
        fake_profile(&legacy_root(lad));
        fs::write(lad.join(LEGACY_DIR).join("notes.txt"), b"mine").unwrap();
        fs::create_dir_all(lad.join(LEGACY_DIR).join("updates")).unwrap();
        fs::write(lad.join(LEGACY_DIR).join("updates").join("readme.txt"), b"not an installer").unwrap();
        assert_eq!(resolve(lad).outcome, Outcome::Moved);
        assert_eq!(fs::read(lad.join(LEGACY_DIR).join("notes.txt")).unwrap(), b"mine");
        assert!(lad.join(LEGACY_DIR).join("updates").join("readme.txt").is_file());
    }

    #[test]
    fn both_exist_uses_the_new_one_and_leaves_the_old_one() {
        let tmp = tempfile::tempdir().unwrap();
        let lad = tmp.path();
        fake_profile(&legacy_root(lad));
        fs::create_dir_all(new_root(lad)).unwrap();
        fs::write(new_root(lad).join("Local State"), b"{}").unwrap();
        assert_eq!(resolve(lad), Resolved { root: new_root(lad), outcome: Outcome::BothExist });
        assert_profile(&legacy_root(lad));
        assert!(!new_root(lad).join("Default").exists());
    }

    #[test]
    fn an_empty_new_folder_does_not_block_the_move() {
        let tmp = tempfile::tempdir().unwrap();
        let lad = tmp.path();
        fake_profile(&legacy_root(lad));
        fs::create_dir_all(new_root(lad)).unwrap();
        assert_eq!(resolve(lad).outcome, Outcome::Moved);
        assert_profile(&new_root(lad));
    }

    #[test]
    fn fresh_start() {
        let tmp = tempfile::tempdir().unwrap();
        assert_eq!(resolve(tmp.path()), Resolved { root: new_root(tmp.path()), outcome: Outcome::Current });
        // Nothing is created by deciding.
        assert!(!tmp.path().join(NEW_DIR).exists());
    }

    #[cfg(windows)]
    #[test]
    fn a_running_old_instance_keeps_its_folder() {
        use std::os::windows::fs::OpenOptionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let lad = tmp.path();
        let old = legacy_root(lad);
        fake_profile(&old);
        // Chromium's lock in the second profile, held as a running browser holds it.
        let lock = old.join("Profiles").join("work").join(CHROMIUM_LOCK);
        let held = fs::OpenOptions::new().write(true).create(true).truncate(true).share_mode(1).open(&lock).unwrap();
        assert_eq!(resolve(lad), Resolved { root: old.clone(), outcome: Outcome::OldInUse });
        assert!(!lad.join(NEW_DIR).exists());
        // The old `Veil` folder is not cleaned while it is in use.
        assert!(old.join("profiles.toml").is_file());
        drop(held);
        // Closed: the next start moves it (the stale lock file is not "in use").
        assert_eq!(resolve(lad).outcome, Outcome::Moved);
        assert_profile(&new_root(lad));
    }

    #[cfg(windows)]
    #[test]
    fn our_instance_lock_counts_as_in_use() {
        let tmp = tempfile::tempdir().unwrap();
        let lad = tmp.path();
        let old = legacy_root(lad);
        fake_profile(&old);
        let lock = crate::profiles::lock(&old).unwrap();
        assert_eq!(resolve(lad).outcome, Outcome::OldInUse);
        drop(lock);
        assert_eq!(resolve(lad).outcome, Outcome::Moved);
    }

    #[cfg(windows)]
    #[test]
    fn a_file_in_use_makes_the_rename_fail_without_damage() {
        use std::os::windows::fs::OpenOptionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let lad = tmp.path();
        let old = legacy_root(lad);
        fake_profile(&old);
        // Not a lock we look for, but open (even with every share flag): Windows refuses to
        // rename a folder with an open file below it.
        let open = fs::OpenOptions::new().read(true).share_mode(7).open(old.join("Default").join("Cookies")).unwrap();
        let r = resolve(lad);
        assert_eq!(r.root, old);
        assert!(matches!(r.outcome, Outcome::MoveFailed(_)), "{:?}", r.outcome);
        assert_profile(&old);
        assert!(!new_root(lad).exists());
        // The `Unlisted` folder created for the move is removed again.
        assert!(!lad.join(NEW_DIR).exists());
        drop(open);
        assert_eq!(resolve(lad).outcome, Outcome::Moved);
        assert_profile(&new_root(lad));
    }
}
