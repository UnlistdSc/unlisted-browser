//! Embeds the browser icon (resource ID 1, which GPUI loads for the window and taskbar),
//! Windows version information and the application manifest (asInvoker, PerMonitorV2).

use std::{env, fs, path::PathBuf};

fn main() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let icon = manifest_dir.join("../../assets/brand/unlisted.ico");
    let manifest = manifest_dir.join("res/installer.manifest");
    println!("cargo:rerun-if-changed={}", icon.display());
    println!("cargo:rerun-if-changed={}", manifest.display());
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let v = |k: &str| env::var(k).unwrap().parse::<u16>().unwrap_or(0);
    let (major, minor, patch) = (v("CARGO_PKG_VERSION_MAJOR"), v("CARGO_PKG_VERSION_MINOR"), v("CARGO_PKG_VERSION_PATCH"));
    let version = env::var("CARGO_PKG_VERSION").unwrap();
    // rc.exe wants plain (non-verbatim) paths with escaped backslashes.
    let esc = |p: &PathBuf| {
        let full = p.canonicalize().unwrap_or_else(|_| p.clone()).display().to_string();
        full.strip_prefix(r"\\?\").unwrap_or(&full).replace('\\', "\\\\")
    };

    let rc = format!(
        r#"#pragma code_page(65001)
LANGUAGE 0x09, 0x01
1 ICON "{icon}"
1 24 "{manifest}"
1 VERSIONINFO
FILEVERSION {major},{minor},{patch},0
PRODUCTVERSION {major},{minor},{patch},0
FILEFLAGSMASK 0x3F
FILEFLAGS 0x0
FILEOS 0x40004
FILETYPE 0x1
FILESUBTYPE 0x0
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "FileDescription", "Unlisted Setup"
      VALUE "FileVersion", "{version}"
      VALUE "InternalName", "veil-installer"
      VALUE "LegalCopyright", "Licensed under MPL-2.0"
      VALUE "OriginalFilename", "Unlisted-Setup.exe"
      VALUE "ProductName", "Unlisted"
      VALUE "ProductVersion", "{version}"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#,
        icon = esc(&icon),
        manifest = esc(&manifest),
    );
    let out = PathBuf::from(env::var("OUT_DIR").unwrap()).join("installer.rc");
    fs::write(&out, rc).unwrap();
    embed_resource::compile(&out, embed_resource::NONE).manifest_required().unwrap();
}
