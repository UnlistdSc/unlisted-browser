//! Unlisted Setup: a self-contained, offline, per-user installer and uninstaller.
//!
//! `Unlisted-Setup-<v>-x64.exe`        install / update / reinstall (also replaces VEIL, D-040)
//! `uninstall.exe [--uninstall]`       (in the install folder) uninstall; hands over to a
//!                                      temporary copy so the folder can be removed entirely
//! `... --uninstall --from <dir> --wait-pid <pid>`   that temporary copy
//!
//! `Unlisted-Setup.exe --update --wait-pid <pid> [--launch]`   update mode (see `update_mode.rs`)
//!
//! The installer makes no network requests. See docs/INSTALLER.md and docs/SECURITY.md.

#![cfg_attr(not(test), windows_subsystem = "windows")]

// The writer half of the format is used by xtask (and the tests here).
#[allow(dead_code)]
mod format;
mod ops;
mod paths;
mod payload;
mod platform;
mod ui;
mod update_mode;

use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    sync::Arc,
};

use paths::Env;
use payload::Package;
use ui::Start;

fn arg_value(args: &[OsString], name: &str) -> Option<OsString> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned()
}

fn main() {
    let env = Env::from_process();
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let exe = std::env::current_exe().ok();
    let exe_dir = exe.as_deref().and_then(Path::parent).map(Path::to_path_buf);
    let package = exe.as_deref().map(Package::open);
    let has_payload = matches!(package, Some(Ok(_)));
    // The payload-less copy in an install folder is the uninstaller, with or without flag.
    let uninstall = args.iter().any(|a| a == "--uninstall")
        || (!has_payload && exe_dir.as_deref().is_some_and(|d| paths::read_marker(d).is_some()));

    if uninstall {
        // Second stage: the temporary copy.
        if let Some(dir) = arg_value(&args, "--from").map(PathBuf::from) {
            if let Some(pid) = arg_value(&args, "--wait-pid").and_then(|p| p.to_str()?.parse().ok()) {
                platform::wait_for_exit(pid, 15_000);
            }
            ops::schedule_temp_cleanup();
            let version = paths::read_marker(&dir).map(|m| m.version).unwrap_or_default();
            ui::run(env, Start::Uninstall { dir, version });
            return;
        }
        let dir = exe_dir
            .clone()
            .filter(|d| paths::is_veil_install(d))
            .or_else(|| paths::find_existing(&env).filter(|e| e.installed).map(|e| e.dir));
        let Some(dir) = dir else {
            // Shows "Unlisted isn't installed here".
            let dir = exe_dir.unwrap_or_else(|| env.default_install_dir());
            ui::run(env, Start::Uninstall { dir, version: String::new() });
            return;
        };
        let inside = exe_dir.as_deref().is_some_and(|d| {
            paths::is_inside(&paths::normalize_for_compare(d), &paths::normalize_for_compare(&dir))
        });
        if inside && ops::relaunch_from_temp(&dir) {
            return;
        }
        let version = paths::read_marker(&dir).map(|m| m.version).unwrap_or_default();
        ui::run(env, Start::Uninstall { dir, version });
        return;
    }

    let package = match package {
        Some(Ok(p)) => Ok(Arc::new(p)),
        Some(Err(e)) => Err(e.to_string()),
        None => Err("the setup file could not be located".to_string()),
    };
    let existing = paths::find_existing(&env);
    // Update mode (started by the browser after it verified the download). Without an
    // existing installation there is nothing to update: fall through to the normal Welcome.
    if let (Some(update), Ok(_), Some(_)) = (update_mode::UpdateArgs::parse(&args), &package, &existing) {
        ui::run(env, Start::Update { package, existing, update });
        return;
    }
    ui::run(env, Start::Install { package, existing });
}
