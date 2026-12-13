//! Where things go. Every location the installer writes is decided here, and all of them
//! move under `VEIL_INSTALLER_TEST_ROOT` (with a separate registry key name) for tests, so a
//! test run never touches the real Start menu, desktop, uninstall entry or browser profile.

use std::path::{Path, PathBuf};

use crate::platform::{self, Folder};

pub const PRODUCT: &str = "Unlisted";
pub const EXE: &str = "Unlisted.exe";
pub const UNINSTALLER: &str = "uninstall.exe";
/// Written into every install directory; the uninstaller refuses to delete a directory
/// recursively unless this file (and Unlisted.exe) are in it.
pub const MARKER: &str = "unlisted-install.ini";
const UNINSTALL_ROOT: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall";

/// The browser was called VEIL up to 0.4.6 (D-040). Setup replaces such an installation:
/// `%LOCALAPPDATA%\Programs\VEIL\veil.exe` with `veil-install.ini` (`product=VEIL`), the
/// uninstall entry `...\Uninstall\VEIL` and the shortcut `VEIL.lnk`.
pub mod legacy {
    pub const PRODUCT: &str = "VEIL";
    pub const EXE: &str = "veil.exe";
    pub const MARKER: &str = "veil-install.ini";
    /// Profile folder name under `%LOCALAPPDATA%` (the browser moves it to `Unlisted` itself).
    pub const DATA_DIR: &str = "Veil";
}

#[derive(Clone, Debug)]
pub struct Env {
    test_root: Option<PathBuf>,
}

impl Env {
    pub fn from_process() -> Env {
        let test_root = std::env::var_os("VEIL_INSTALLER_TEST_ROOT").filter(|v| !v.is_empty()).map(PathBuf::from);
        Env { test_root }
    }

    pub fn is_test(&self) -> bool {
        self.test_root.is_some()
    }

    /// Registry key name / display name suffix of this environment.
    pub fn key_name(&self) -> &'static str {
        if self.is_test() { "Unlisted-Test" } else { PRODUCT }
    }

    pub fn display_name(&self) -> &'static str {
        if self.is_test() { "Unlisted (installer test)" } else { PRODUCT }
    }

    /// `HKCU\...\Uninstall\Unlisted` (Apps > Installed apps entry).
    pub fn uninstall_key(&self) -> String {
        format!(r"{UNINSTALL_ROOT}\{}", self.key_name())
    }

    /// VEIL's entry, `HKCU\...\Uninstall\VEIL` (test mode: `VEIL-Test`, as VEIL's setup used).
    pub fn legacy_uninstall_key(&self) -> String {
        format!(r"{UNINSTALL_ROOT}\{}", if self.is_test() { "VEIL-Test" } else { legacy::PRODUCT })
    }

    /// Per-user default: `%LOCALAPPDATA%\Programs\Unlisted`.
    pub fn default_install_dir(&self) -> PathBuf {
        self.programs_dir().join(PRODUCT)
    }

    /// VEIL's default: `%LOCALAPPDATA%\Programs\VEIL`.
    pub fn legacy_default_install_dir(&self) -> PathBuf {
        self.programs_dir().join(legacy::PRODUCT)
    }

    fn programs_dir(&self) -> PathBuf {
        if let Some(root) = &self.test_root {
            return root.join("Programs");
        }
        platform::known_folder(Folder::UserPrograms)
            .or_else(|| platform::known_folder(Folder::LocalAppData).map(|p| p.join("Programs")))
            .unwrap_or_else(|| std::env::temp_dir().join("Programs"))
    }

    pub fn start_menu_dir(&self) -> Option<PathBuf> {
        match &self.test_root {
            Some(root) => Some(root.join("StartMenu")),
            None => platform::known_folder(Folder::StartMenuPrograms),
        }
    }

    pub fn desktop_dir(&self) -> Option<PathBuf> {
        match &self.test_root {
            Some(root) => Some(root.join("Desktop")),
            None => platform::known_folder(Folder::Desktop),
        }
    }

    pub fn shortcut_name(&self) -> String {
        format!("{}.lnk", self.display_name())
    }

    /// VEIL's shortcut name (Start menu and desktop).
    pub fn legacy_shortcut_name(&self) -> String {
        format!("{}.lnk", if self.is_test() { "VEIL (installer test)" } else { legacy::PRODUCT })
    }

    /// The browser's profile root, mirroring `veil_core::data_dir`
    /// (`%LOCALAPPDATA%\Unlisted\User Data`).
    pub fn user_data_dir(&self) -> Option<PathBuf> {
        self.local_app_data().map(|p| p.join(PRODUCT).join("User Data"))
    }

    /// VEIL's profile root (`%LOCALAPPDATA%\Veil\User Data`), still there until the browser's
    /// first start moved it.
    pub fn legacy_user_data_dir(&self) -> Option<PathBuf> {
        self.local_app_data().map(|p| p.join(legacy::DATA_DIR).join("User Data"))
    }

    fn local_app_data(&self) -> Option<PathBuf> {
        match &self.test_root {
            Some(root) => Some(root.clone()),
            None => platform::known_folder(Folder::LocalAppData),
        }
    }

    /// Test windows open on the second monitor without taking focus (like the browser's
    /// debug builds). Honoured in debug builds and in test mode only.
    pub fn honour_test_display(&self) -> bool {
        cfg!(debug_assertions) || self.is_test()
    }
}

/// Lower-case, `\`-separated, no trailing separator, no `\\?\` prefix: for prefix tests.
pub fn normalize_for_compare(p: &Path) -> String {
    let s = p.to_string_lossy().replace('/', "\\");
    let s = s.strip_prefix(r"\\?\").unwrap_or(&s);
    s.trim_end_matches('\\').to_lowercase()
}

/// [`normalize_for_compare`] after spelling the path the way the file system does: the
/// deepest part that still exists is resolved, so a short 8.3 name (`ADMINI~1`, as `%TEMP%`
/// may contain) matches the long name a shortcut stores. The rest (e.g. a folder already
/// moved away) is appended unchanged.
pub fn comparable(p: &Path) -> String {
    let mut rest = Vec::new();
    let mut base = p;
    loop {
        if let Ok(full) = std::fs::canonicalize(base) {
            let joined = rest.iter().rev().fold(full, |acc: PathBuf, part| acc.join(part));
            return normalize_for_compare(&joined);
        }
        match (base.parent(), base.file_name()) {
            (Some(parent), Some(name)) => {
                rest.push(name.to_owned());
                base = parent;
            }
            _ => return normalize_for_compare(p),
        }
    }
}

/// `child` equals `dir` or lies below it (both normalized).
pub fn is_inside(child: &str, dir: &str) -> bool {
    child == dir || (child.starts_with(dir) && child[dir.len()..].starts_with('\\'))
}

/// A directory the uninstaller may delete recursively: it carries our marker and Unlisted.exe,
/// and it is not a drive root or a well-known shared folder.
pub fn is_veil_install(dir: &Path) -> bool {
    read_marker(dir).is_some() && dir.join(EXE).is_file() && !is_protected(dir)
}

/// The same test for an installation of VEIL (the browser's old name): VEIL's marker
/// (`veil-install.ini`, `product=VEIL`) and `veil.exe`, not a protected folder. Only such a
/// folder is ever removed when setup replaces VEIL.
pub fn is_legacy_install(dir: &Path) -> bool {
    read_marker_of(dir, legacy::MARKER, legacy::PRODUCT).is_some() && dir.join(legacy::EXE).is_file() && !is_protected(dir)
}

pub fn is_protected(dir: &Path) -> bool {
    let n = normalize_for_compare(dir);
    if dir.parent().is_none() || n.len() <= 3 || !dir.is_absolute() {
        return true;
    }
    let mut protected: Vec<PathBuf> = [Folder::UserPrograms, Folder::StartMenuPrograms, Folder::Desktop, Folder::LocalAppData]
        .into_iter()
        .filter_map(platform::known_folder)
        .collect();
    for var in ["USERPROFILE", "APPDATA", "ProgramFiles", "ProgramFiles(x86)", "SystemRoot", "TEMP", "ProgramData"] {
        if let Some(v) = std::env::var_os(var) {
            protected.push(PathBuf::from(v));
        }
    }
    protected.iter().any(|p| normalize_for_compare(p) == n)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Marker {
    pub version: String,
}

pub fn read_marker(dir: &Path) -> Option<Marker> {
    read_marker_of(dir, MARKER, PRODUCT)
}

fn read_marker_of(dir: &Path, file: &str, want: &str) -> Option<Marker> {
    let text = std::fs::read_to_string(dir.join(file)).ok()?;
    let mut product = None;
    let mut version = None;
    for line in text.lines() {
        if let Some((k, v)) = line.split_once('=') {
            match k.trim() {
                "product" => product = Some(v.trim().to_string()),
                "version" => version = Some(v.trim().to_string()),
                _ => {}
            }
        }
    }
    (product.as_deref() == Some(want)).then_some(Marker { version: version.unwrap_or_default() })
}

pub fn marker_text(version: &str, date: &str) -> String {
    format!(
        "; Written by Unlisted Setup. The uninstaller only removes folders that contain this file.\r\n\
         product={PRODUCT}\r\nversion={version}\r\ninstalled={date}\r\n"
    )
}

/// What is installed in this environment.
#[derive(Clone, Debug)]
pub struct Existing {
    /// The Unlisted install folder: replaced in place, or created next to a VEIL installation.
    pub dir: PathBuf,
    /// Installed version (VEIL's when only VEIL is installed).
    pub version: String,
    /// `dir` holds an Unlisted installation.
    pub installed: bool,
    /// A VEIL installation this setup replaces (removed once Unlisted is in place).
    pub legacy: Option<PathBuf>,
}

impl Existing {
    /// Only VEIL is installed: this setup moves it to Unlisted.
    pub fn replaces_veil(&self) -> bool {
        !self.installed && self.legacy.is_some()
    }
}

/// Finds the Unlisted installation recorded in the uninstall entry, else one in the default
/// folder; else a VEIL installation (its entry, else its default folder), which Unlisted then
/// replaces from a folder next to it (`...\Programs\VEIL` -> `...\Programs\Unlisted`).
pub fn find_existing(env: &Env) -> Option<Existing> {
    let legacy = find_legacy(env);
    let from_registry = platform::reg_get_string(&env.uninstall_key(), "InstallLocation").map(PathBuf::from);
    for dir in from_registry.into_iter().chain([env.default_install_dir()]) {
        if is_veil_install(&dir)
            && let Some(m) = read_marker(&dir)
        {
            return Some(Existing { dir, version: m.version, installed: true, legacy: legacy.map(|l| l.0) });
        }
    }
    let (dir, version) = legacy?;
    let target = dir.parent().map(|p| p.join(PRODUCT)).unwrap_or_else(|| env.default_install_dir());
    Some(Existing { dir: target, version, installed: false, legacy: Some(dir) })
}

/// A valid VEIL installation: (folder, version).
fn find_legacy(env: &Env) -> Option<(PathBuf, String)> {
    let from_registry = platform::reg_get_string(&env.legacy_uninstall_key(), "InstallLocation").map(PathBuf::from);
    from_registry.into_iter().chain([env.legacy_default_install_dir()]).find_map(|dir| {
        let m = read_marker_of(&dir, legacy::MARKER, legacy::PRODUCT)?;
        is_legacy_install(&dir).then_some((dir, m.version))
    })
}

/// Numeric comparison of dotted versions ("0.10.0" > "0.9.3").
pub fn compare_versions(a: &str, b: &str) -> std::cmp::Ordering {
    let parse = |v: &str| -> Vec<u64> {
        v.split(['-', '+']).next().unwrap_or("").split('.').map(|p| p.parse().unwrap_or(0)).collect()
    };
    let (mut x, mut y) = (parse(a), parse(b));
    let n = x.len().max(y.len());
    x.resize(n, 0);
    y.resize(n, 0);
    x.cmp(&y)
}

/// Applies the "Browse" convention: a picked folder that is not itself named Unlisted gets an
/// `Unlisted` subfolder, so the browser never spreads its files into e.g. `D:\Apps`.
pub fn with_product_folder(picked: &Path) -> PathBuf {
    let named = picked.file_name().is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(PRODUCT));
    if named { picked.to_path_buf() } else { picked.join(PRODUCT) }
}

/// Human size in Explorer's 1024-based units (whole MB, GB with one decimal).
pub fn human_bytes(b: u64) -> String {
    const KB: f64 = 1024.0;
    let f = b as f64;
    if f >= KB * KB * KB {
        format!("{:.1} GB", f / (KB * KB * KB))
    } else if f >= KB * KB {
        format!("{:.0} MB", f / (KB * KB))
    } else {
        format!("{:.0} KB", (f / KB).max(1.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cmp::Ordering;

    #[test]
    fn prefix_tests() {
        let d = normalize_for_compare(Path::new(r"C:\Users\A\AppData\Local\Programs\VEIL\"));
        assert!(is_inside(&normalize_for_compare(Path::new(r"c:\users\a\appdata\local\programs\veil\veil.exe")), &d));
        assert!(is_inside(&d, &d));
        assert!(!is_inside(&normalize_for_compare(Path::new(r"C:\Users\A\AppData\Local\Programs\VEIL2\veil.exe")), &d));
        assert_eq!(normalize_for_compare(Path::new(r"\\?\C:\X\")), r"c:\x");
    }

    #[test]
    fn comparable_resolves_what_exists_and_keeps_the_rest() {
        let base = std::env::temp_dir().join(format!("unlisted-cmp-{}", std::process::id()));
        std::fs::create_dir_all(base.join("Sub")).unwrap();
        let full = normalize_for_compare(&std::fs::canonicalize(&base).unwrap());
        // Existing part spelled differently (case, separators, trailing slash) still matches.
        let odd = PathBuf::from(base.to_string_lossy().to_uppercase().replace('\\', "/") + "/sub/");
        assert_eq!(comparable(&odd), format!(r"{full}\sub"));
        // A part that is gone is appended as given.
        assert_eq!(comparable(&base.join("Gone").join("Unlisted.exe")), format!(r"{full}\gone\unlisted.exe"));
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn versions() {
        assert_eq!(compare_versions("0.10.0", "0.9.3"), Ordering::Greater);
        assert_eq!(compare_versions("0.1.0", "0.1"), Ordering::Equal);
        assert_eq!(compare_versions("1.0.0-beta", "1.0.1"), Ordering::Less);
    }

    #[test]
    fn product_folder() {
        assert_eq!(with_product_folder(Path::new(r"D:\Apps")), PathBuf::from(r"D:\Apps\Unlisted"));
        assert_eq!(with_product_folder(Path::new(r"D:\Apps\unlisted")), PathBuf::from(r"D:\Apps\unlisted"));
        // VEIL's folder is not ours: Unlisted never installs into it.
        assert_eq!(with_product_folder(Path::new(r"D:\Apps\VEIL")), PathBuf::from(r"D:\Apps\VEIL\Unlisted"));
    }

    #[test]
    fn marker_roundtrip() {
        let dir = std::env::temp_dir().join(format!("veil-marker-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(MARKER), marker_text("1.2.3", "20261209")).unwrap();
        assert_eq!(read_marker(&dir), Some(Marker { version: "1.2.3".into() }));
        assert!(!is_veil_install(&dir), "Unlisted.exe missing");
        std::fs::write(dir.join(EXE), b"x").unwrap();
        assert!(is_veil_install(&dir));
        // Unlisted's marker never makes a folder look like VEIL's, and the other way round.
        assert!(!is_legacy_install(&dir));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// VEIL's setup wrote `veil-install.ini` with these lines (0.1.0 - 0.4.6).
    fn veil_marker(version: &str) -> String {
        format!(
            "; Written by VEIL Setup. The uninstaller only removes folders that contain this file.\r\n\
             product=VEIL\r\nversion={version}\r\ninstalled=20261201\r\n"
        )
    }

    #[test]
    fn finds_a_veil_installation_and_targets_a_folder_next_to_it() {
        let root = std::env::temp_dir().join(format!("veil-legacy-find-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let env = Env { test_root: Some(root.clone()) };
        assert!(find_existing(&env).is_none());

        let old = env.legacy_default_install_dir();
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(old.join(legacy::MARKER), veil_marker("0.4.6")).unwrap();
        // Marker without veil.exe: not an installation, never touched.
        assert!(!is_legacy_install(&old));
        assert!(find_existing(&env).is_none());
        std::fs::write(old.join(legacy::EXE), b"x").unwrap();
        assert!(is_legacy_install(&old));
        assert!(!is_veil_install(&old));

        let e = find_existing(&env).expect("VEIL found");
        assert!(e.replaces_veil());
        assert_eq!(e.version, "0.4.6");
        assert_eq!(e.dir, env.default_install_dir());
        assert_eq!(e.dir, root.join("Programs").join("Unlisted"));
        assert_eq!(e.legacy.as_deref(), Some(old.as_path()));

        // Unlisted installed as well (e.g. an earlier attempt left VEIL behind): Unlisted is
        // updated in place and VEIL still removed.
        let new = env.default_install_dir();
        std::fs::create_dir_all(&new).unwrap();
        std::fs::write(new.join(MARKER), marker_text("0.5.0", "20261211")).unwrap();
        std::fs::write(new.join(EXE), b"x").unwrap();
        let e = find_existing(&env).unwrap();
        assert!(e.installed && !e.replaces_veil());
        assert_eq!(e.version, "0.5.0");
        assert_eq!(e.legacy.as_deref(), Some(old.as_path()));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn test_environment_names() {
        let env = Env { test_root: Some(PathBuf::from(r"C:\t")) };
        assert_eq!(env.uninstall_key(), r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Unlisted-Test");
        assert_eq!(env.legacy_uninstall_key(), r"Software\Microsoft\Windows\CurrentVersion\Uninstall\VEIL-Test");
        assert_eq!(env.shortcut_name(), "Unlisted (installer test).lnk");
        assert_eq!(env.legacy_shortcut_name(), "VEIL (installer test).lnk");
        assert_eq!(env.user_data_dir(), Some(PathBuf::from(r"C:\t\Unlisted\User Data")));
        assert_eq!(env.legacy_user_data_dir(), Some(PathBuf::from(r"C:\t\Veil\User Data")));
        let real = Env { test_root: None };
        assert_eq!(real.uninstall_key(), r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Unlisted");
        assert_eq!(real.legacy_uninstall_key(), r"Software\Microsoft\Windows\CurrentVersion\Uninstall\VEIL");
        assert_eq!(real.shortcut_name(), "Unlisted.lnk");
        assert_eq!(real.legacy_shortcut_name(), "VEIL.lnk");
        assert!(real.default_install_dir().ends_with(r"Programs\Unlisted"));
    }

    #[test]
    fn protected_dirs() {
        assert!(is_protected(Path::new(r"C:\")));
        assert!(is_protected(Path::new("relative")));
        if let Some(p) = std::env::var_os("USERPROFILE") {
            assert!(is_protected(Path::new(&p)));
        }
    }

    #[test]
    fn sizes() {
        assert_eq!(human_bytes(412 * 1024 * 1024), "412 MB");
        assert_eq!(human_bytes(3 * 1024 * 1024 * 1024 / 2), "1.5 GB");
    }
}
