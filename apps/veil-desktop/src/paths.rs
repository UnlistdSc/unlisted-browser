use std::path::PathBuf;
use std::sync::OnceLock;

use veil_core::data_dir::{self, Outcome};

/// Page translation (D-036): the bundled engine (`<exe dir>\translate`) and the language packs
/// (`<user data>\Translate Models`, shared by every profile: they hold no personal data).
/// `None` when this build has no engine.
pub fn translation() -> Option<(PathBuf, PathBuf)> {
    let exe = std::env::current_exe().ok()?;
    let engine = exe.parent()?.join("translate");
    engine.join("engine.html").is_file().then(|| (engine, user_data_root().join("Translate Models")))
}

/// The user-data base of this session and how it was chosen (`None` = `VEIL_USER_DATA`).
static ROOT: OnceLock<(PathBuf, Option<Outcome>)> = OnceLock::new();

/// `%LOCALAPPDATA%\Unlisted\User Data`. Overridable with `VEIL_USER_DATA` for tests (the
/// `--user-data-dir` Chromium switch is deliberately forbidden).
///
/// Decided once per process, on the first call, which the browser process makes before CEF
/// starts: VEIL's old `%LOCALAPPDATA%\Veil\User Data` is moved here then, when that is safe
/// (`veil_core::data_dir`, D-040). A session that could not move it keeps using the old folder
/// throughout. With `VEIL_USER_DATA` set nothing is moved.
pub fn user_data_root() -> PathBuf {
    ROOT.get_or_init(|| {
        if let Some(p) = std::env::var_os("VEIL_USER_DATA") {
            return (PathBuf::from(p), None);
        }
        let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
        let r = data_dir::resolve(&base);
        (r.root, Some(r.outcome))
    })
    .0
    .clone()
}

/// Logs how the data folder was chosen (once logging is set up).
pub fn log_data_folder() {
    let Some((root, outcome)) = ROOT.get() else { return };
    match outcome {
        None => tracing::info!("user data from VEIL_USER_DATA; nothing moved"),
        Some(Outcome::Current) => {}
        Some(Outcome::Moved) => tracing::info!("moved the VEIL data folder to {}", root.display()),
        Some(Outcome::BothExist) => tracing::warn!("both the Unlisted and the old VEIL data folder exist; using {}, the old one is left as it is", root.display()),
        Some(Outcome::OldInUse) => tracing::warn!("the old VEIL data folder is open in another process; using it this session, moving it at a later start"),
        Some(Outcome::MoveFailed(e)) => tracing::warn!("could not move the old VEIL data folder ({e}); using {} this session, retrying at the next start", root.display()),
    }
}
