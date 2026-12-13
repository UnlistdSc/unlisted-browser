//! Win32 helpers for downloads: the Downloads folder and opening a file.
//! The only `unsafe` of the downloads module lives here.

use std::path::{Path, PathBuf};

/// `%USERPROFILE%\Downloads`, used when the shell cannot answer.
fn env_fallback() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE").map(|h| PathBuf::from(h).join("Downloads"))
}

/// The user's Downloads folder (known-folder API, with an environment fallback).
#[cfg(windows)]
pub(super) fn downloads_dir() -> Option<PathBuf> {
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{FOLDERID_Downloads, KF_FLAG_DEFAULT, SHGetKnownFolderPath};

    // SAFETY: FOLDERID_Downloads is a valid static GUID; no token is passed. On success the
    // returned PWSTR is a NUL-terminated string allocated by the shell, which we copy into a
    // `String` and then free exactly once with CoTaskMemFree.
    let known = unsafe {
        SHGetKnownFolderPath(&FOLDERID_Downloads, KF_FLAG_DEFAULT, None).ok().and_then(|p| {
            let s = p.to_string().ok();
            CoTaskMemFree(Some(p.0.cast_const().cast()));
            s
        })
    };
    known.filter(|s| !s.is_empty()).map(PathBuf::from).or_else(env_fallback)
}

#[cfg(not(windows))]
pub(super) fn downloads_dir() -> Option<PathBuf> {
    env_fallback()
}

/// Opens `path` with its default application (ShellExecuteW "open"). Call only
/// from an explicit user click, never for executable types.
#[cfg(windows)]
pub(super) fn shell_open(path: &Path) -> bool {
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    use windows::core::{HSTRING, PCWSTR, w};

    let file = HSTRING::from(path.as_os_str());
    // SAFETY: `file` outlives the call and is NUL-terminated; the verb is a static wide string;
    // the remaining pointer arguments are null, which ShellExecuteW documents as allowed.
    let result = unsafe { ShellExecuteW(None, w!("open"), PCWSTR(file.as_ptr()), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL) };
    // Values above 32 mean success.
    result.0 as isize > 32
}

#[cfg(not(windows))]
pub(super) fn shell_open(_path: &Path) -> bool {
    false
}

/// Reveals `path` in Explorer. The path is a single argument; no shell is involved.
pub(super) fn show_in_folder(path: &Path) {
    let arg = format!("/select,{}", path.display());
    if let Err(e) = std::process::Command::new("explorer.exe").arg(arg).spawn() {
        tracing::warn!("could not start explorer: {e}");
    }
}
