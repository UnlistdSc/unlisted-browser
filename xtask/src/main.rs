//! Unlisted build automation (run inside scripts/dev.ps1 so CMake/Ninja/MSVC, the Windows SDK
//! and CEF_PATH are available):
//!
//! `cargo xtask bundle [--release]` — build the browser DLL and assemble a runnable sandboxed
//! distribution in `dist/<profile>/`:
//!   Unlisted.exe  (CEF bootstrap.exe, creates the sandbox and loads Unlisted.dll; branded with
//!                  the icon and version information, code untouched)
//!   Unlisted.dll  (all browser code: crate `veil-desktop`, lib `unlisted`)
//!   libcef.dll, chrome_elf.dll, *.pak, icudtl.dat, locales/, ...
//!
//! `cargo xtask installer [--debug] [--fast]` — `dist/Unlisted-Setup-<version>-x64.exe`
//! (see docs/INSTALLER.md).
//!
//! `cargo xtask keygen` / `cargo xtask release [--notes <file>] [--no-build] [--publish] [--bridge]` —
//! update-signing key and signed release files (docs/INSTALLER.md).
//!
//! `cargo xtask icon [--preview <dir>]` — regenerate `assets/brand/unlisted.ico`.

use std::{path::PathBuf, process::Command};

use anyhow::{Context, bail};

mod brand;
// Shared with the installer, which reads what xtask writes.
#[allow(dead_code)]
#[path = "../../apps/veil-installer/src/format.rs"]
mod format;
mod installer;
mod peres;
mod release;

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("bundle") => bundle(args.iter().any(|a| a == "--release")),
        Some("installer") => installer::build(&workspace_root(), &args[1..]),
        Some("keygen") => release::keygen(),
        Some("feed") => release::feed(&args[1..]),
        Some("release") => release::release(&workspace_root(), &args[1..]),
        Some("icon") => brand::icon_command(&workspace_root(), &args[1..]),
        _ => {
            eprintln!("usage: cargo xtask bundle [--release] | installer [--debug] [--fast] | keygen | feed --installer <exe> --version <v> --out <dir> | release [--notes <file>] [--no-build] [--publish] [--bridge] | icon [--preview <dir>]");
            std::process::exit(2);
        }
    }
}

/// Base name of the executable and of the DLL it loads (D-040: the browser is called Unlisted).
pub const APP_NAME: &str = "Unlisted";
/// `<APP_NAME>.exe`.
pub const APP_EXE: &str = "Unlisted.exe";
/// `<APP_NAME>.dll`.
pub const APP_DLL: &str = "Unlisted.dll";
/// Files of the VEIL-era bundle, removed from `dist/<profile>/` so they never ship again.
const LEGACY_BUNDLE_FILES: [&str; 4] = ["veil.exe", "veil.dll", "veil.pdb", "veil.exe.manifest"];

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf()
}

fn bundle(release: bool) -> anyhow::Result<()> {
    let root = workspace_root();
    let profile = if release { "release" } else { "debug" };

    let mut cmd = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()));
    cmd.current_dir(&root).args(["build", "-p", "veil-desktop", "--lib"]);
    if release {
        cmd.arg("--release");
    }
    if !cmd.status().context("running cargo build")?.success() {
        bail!("cargo build failed");
    }

    let target_dir = std::env::var_os("CARGO_TARGET_DIR").map(PathBuf::from).unwrap_or_else(|| root.join("target"));
    let target = target_dir.join(profile);
    let out = root.join("dist").join(profile);
    std::fs::create_dir_all(&out)?;
    for old in LEGACY_BUNDLE_FILES {
        let p = out.join(old);
        if p.is_file() {
            std::fs::remove_file(&p).with_context(|| format!("removing the old {}", p.display()))?;
        }
    }
    // Copies `<target>/unlisted.dll` (+ .pdb) as `Unlisted.dll` and CEF's bootstrap as `Unlisted.exe`.
    let exe = cef::build_util::win::bundle(&out, &target, APP_NAME).map_err(|e| anyhow::anyhow!("{e:?}"))?;

    // Icon + version info on the bootstrap (resources only).
    brand::brand_exe(
        &exe,
        &root.join("assets").join("brand").join("unlisted.ico"),
        env!("CARGO_PKG_VERSION"),
        &target_dir.join("xtask-brand"),
    )
    .with_context(|| format!("branding {APP_EXE}"))?;

    // The sandbox setup is only valid if no crash-reporter config is shipped (it
    // would enable crash uploads). Make sure none slipped in.
    let crash_cfg = out.join("crash_reporter.cfg");
    if crash_cfg.exists() {
        std::fs::remove_file(&crash_cfg)?;
    }
    // Bundled content-blocking lists (data only; see assets/filters/LICENSE.md) and the page
    // translation engine (Bergamot, MPL-2.0; see assets/translate/LICENSE.md, D-036).
    for dir in ["filters", "translate"] {
        let target = out.join(dir);
        std::fs::create_dir_all(&target)?;
        for entry in std::fs::read_dir(root.join("assets").join(dir))? {
            let path = entry?.path();
            if path.is_file() {
                std::fs::copy(&path, target.join(path.file_name().unwrap()))?;
            }
        }
    }
    println!("bundled: {}", exe.display());
    Ok(())
}
