//! Unlisted brand assets: the app icon (`cargo xtask icon`) and branding of the CEF bootstrap
//! executable (icon + version information) during `cargo xtask bundle`.
//!
//! The mark is the user's logo without its wordmark: three offset horizontal bars with square
//! corners and equal gaps, cream on a near-black rounded square. Every bar edge lands on a whole
//! pixel at every size and bars are at least 2 px, so the title bar and taskbar icons stay three
//! distinct bars instead of turning into grey mush.

use std::{
    io::Write,
    path::{Path, PathBuf},
    process::Command,
};

use anyhow::{Context, bail};

pub const ICON_SIZES: [u32; 10] = [16, 20, 24, 32, 40, 48, 64, 96, 128, 256];

/// File names under `assets/brand/` written by `cargo xtask icon`.
pub const ICO_FILE: &str = "unlisted.ico";
pub const MARK_SVG_FILE: &str = "unlisted-mark.svg";

/// The app icon, `assets/brand/unlisted.ico`.
pub fn ico_path(root: &Path) -> PathBuf {
    root.join("assets").join("brand").join(ICO_FILE)
}

/// Product name in an executable's version information (Explorer, Task Manager, "Open with").
pub const PRODUCT_NAME: &str = "Unlisted";

/// The mark's geometry, shared with the interface: the same source file as `veil_design::brand`
/// (xtask does not depend on the UI crates, so it includes the file rather than the crate).
#[allow(dead_code)]
#[path = "../../crates/veil-design/src/brand.rs"]
mod design;
use design::{MARK_BAR, MARK_BARS, MARK_GAP, MARK_W};

const TILE: &str = "#0A0A0A";
const INK: &str = "#F5F2EA";
/// Lifts the near-black tile off a dark taskbar.
const HAIRLINE: &str = "#2E2E2E";

/// Width of the mark in pixels: about 3/4 of the tile up to 24 px (the title bar and taskbar
/// sizes need the bars as large as possible), 3/5 of it from 40 px.
fn mark_width(size: u32) -> u32 {
    match size {
        0..=16 => 12,
        17..=20 => 14,
        21..=24 => 18,
        25..=32 => 22,
        _ => (size as f32 * 0.6).round() as u32,
    }
}

/// The three bars at `size`, in whole pixels: `(x0, y0, x1, y1)`.
pub fn mark_bars(size: u32) -> [(u32, u32, u32, u32); 3] {
    let w = mark_width(size);
    let k = w as f32 / MARK_W;
    let r = |v: f32| (v * k).round() as u32;
    // One bar thickness (at least 2 px) and one gap, so the gaps stay equal at every size.
    let (bar, gap) = (r(MARK_BAR).max(2), r(MARK_GAP).max(1));
    let h = 3 * bar + 2 * gap;
    let (ox, oy) = ((size - w) / 2, (size - h) / 2);
    // The lengths keep their order (second bar past the first, third the shortest) even where
    // rounding would make two of them equal.
    let x1 = r(MARK_BARS[0][2]).min(w - 1);
    let x3 = r(MARK_BARS[2][2]).min(x1 - 1);
    let x2 = r(MARK_BARS[1][0]);
    let ys = [0, bar + gap, 2 * (bar + gap)];
    [
        (ox, oy + ys[0], ox + x1, oy + ys[0] + bar),
        (ox + x2, oy + ys[1], ox + w, oy + ys[1] + bar),
        (ox, oy + ys[2], ox + x3, oy + ys[2] + bar),
    ]
}

/// SVG of the app icon at `size` px.
pub fn icon_svg(size: u32) -> String {
    let s = size as f32;
    let k = s / 256.0;
    // Windows 11 style tile: full bleed up to 32 px, a small inset above.
    let (tile_inset, radius) = if size <= 32 { (0.0, s * 0.23) } else { (8.0 * k, 56.0 * k) };
    let tile = s - 2.0 * tile_inset;
    let hair = (4.0 * k).max(1.0);
    let mut body = format!(
        r##"<rect x="{i:.2}" y="{i:.2}" width="{t:.2}" height="{t:.2}" rx="{r:.2}" fill="{TILE}"/>
<rect x="{hi:.2}" y="{hi:.2}" width="{ht:.2}" height="{ht:.2}" rx="{hr:.2}" fill="none" stroke="{HAIRLINE}" stroke-width="{hair:.2}"/>"##,
        i = tile_inset,
        t = tile,
        r = radius,
        hi = tile_inset + hair / 2.0,
        ht = tile - hair,
        hr = (radius - hair / 2.0).max(0.0),
    );
    for (x0, y0, x1, y1) in mark_bars(size) {
        body.push_str(&format!(
            r##"
<rect x="{x0}" y="{y0}" width="{w}" height="{h}" fill="{INK}" shape-rendering="crispEdges"/>"##,
            w = x1 - x0,
            h = y1 - y0,
        ));
    }
    format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="{size}" height="{size}" viewBox="0 0 {size} {size}">{body}</svg>"#)
}

pub fn render_png(size: u32) -> anyhow::Result<Vec<u8>> {
    let tree = resvg::usvg::Tree::from_str(&icon_svg(size), &resvg::usvg::Options::default())?;
    let mut pixmap = tiny_skia::Pixmap::new(size, size).context("pixmap")?;
    resvg::render(&tree, tiny_skia::Transform::default(), &mut pixmap.as_mut());
    Ok(pixmap.encode_png()?)
}

/// Multi-resolution .ico with PNG-compressed entries (Windows Vista and later).
pub fn write_ico(path: &Path) -> anyhow::Result<()> {
    let images: Vec<(u32, Vec<u8>)> = ICON_SIZES.iter().map(|&s| Ok((s, render_png(s)?))).collect::<anyhow::Result<_>>()?;
    let mut out = Vec::new();
    out.extend_from_slice(&0u16.to_le_bytes()); // reserved
    out.extend_from_slice(&1u16.to_le_bytes()); // type: icon
    out.extend_from_slice(&(images.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * images.len() as u32;
    for (size, png) in &images {
        let dim = if *size >= 256 { 0u8 } else { *size as u8 };
        out.extend_from_slice(&[dim, dim, 0, 0]);
        out.extend_from_slice(&1u16.to_le_bytes()); // planes
        out.extend_from_slice(&32u16.to_le_bytes()); // bit count
        out.extend_from_slice(&(png.len() as u32).to_le_bytes());
        out.extend_from_slice(&offset.to_le_bytes());
        offset += png.len() as u32;
    }
    for (_, png) in &images {
        out.extend_from_slice(png);
    }
    std::fs::write(path, out)?;
    Ok(())
}

/// `cargo xtask icon [--preview <dir>]`
pub fn icon_command(root: &Path, args: &[String]) -> anyhow::Result<()> {
    let ico = ico_path(root);
    let dir = ico.parent().unwrap();
    std::fs::create_dir_all(dir)?;
    write_ico(&ico)?;
    std::fs::write(dir.join(MARK_SVG_FILE), icon_svg(256))?;
    // Earlier names of the same files (the browser was called VEIL until D-040).
    for old in ["veil.ico", "veil-mark.svg"] {
        let _ = std::fs::remove_file(dir.join(old));
    }
    println!("icon: {}", ico.display());
    if let Some(i) = args.iter().position(|a| a == "--preview") {
        let dir = PathBuf::from(args.get(i + 1).context("--preview <dir>")?);
        std::fs::create_dir_all(&dir)?;
        for s in ICON_SIZES {
            std::fs::write(dir.join(format!("unlisted-{s}.png")), render_png(s)?)?;
        }
        println!("previews: {}", dir.display());
    }
    Ok(())
}

/// Version resource + icon for an executable, as an .rc script. `original_name` is the file
/// name the executable ships under (e.g. `Unlisted.exe`); its stem is the internal name.
pub fn version_rc(ico: &Path, version: &str, description: &str, original_name: &str) -> String {
    let nums: Vec<u16> = version.split(['.', '-', '+']).take(3).map(|p| p.parse().unwrap_or(0)).collect();
    let (ma, mi, pa) = (nums.first().copied().unwrap_or(0), nums.get(1).copied().unwrap_or(0), nums.get(2).copied().unwrap_or(0));
    let internal = Path::new(original_name).file_stem().and_then(|s| s.to_str()).unwrap_or(original_name);
    let ico = ico.display().to_string();
    let ico = ico.strip_prefix(r"\\?\").unwrap_or(&ico).replace('\\', "\\\\");
    format!(
        r#"#pragma code_page(65001)
LANGUAGE 0x09, 0x01
1 ICON "{ico}"
1 VERSIONINFO
FILEVERSION {ma},{mi},{pa},0
PRODUCTVERSION {ma},{mi},{pa},0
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
      VALUE "FileDescription", "{description}"
      VALUE "FileVersion", "{version}"
      VALUE "InternalName", "{internal}"
      VALUE "LegalCopyright", "Licensed under MPL-2.0"
      VALUE "OriginalFilename", "{original_name}"
      VALUE "ProductName", "{PRODUCT_NAME}"
      VALUE "ProductVersion", "{version}"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#
    )
}

/// One resource from a compiled .res file.
pub struct ResEntry {
    pub kind: ResId,
    pub name: ResId,
    pub language: u16,
    pub data: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ResId {
    Id(u16),
    Name(Vec<u16>),
}

/// Parses the 32-bit .res format written by rc.exe.
pub fn parse_res(bytes: &[u8]) -> anyhow::Result<Vec<ResEntry>> {
    let u32_at = |o: usize| -> anyhow::Result<u32> {
        Ok(u32::from_le_bytes(bytes.get(o..o + 4).context("truncated .res")?.try_into()?))
    };
    let u16_at = |o: usize| -> anyhow::Result<u16> {
        Ok(u16::from_le_bytes(bytes.get(o..o + 2).context("truncated .res")?.try_into()?))
    };
    let read_id = |o: &mut usize| -> anyhow::Result<ResId> {
        if u16_at(*o)? == 0xFFFF {
            let id = u16_at(*o + 2)?;
            *o += 4;
            Ok(ResId::Id(id))
        } else {
            let mut name = Vec::new();
            loop {
                let c = u16_at(*o)?;
                *o += 2;
                if c == 0 {
                    break;
                }
                name.push(c);
            }
            Ok(ResId::Name(name))
        }
    };
    let mut out = Vec::new();
    let mut pos = 0usize;
    while pos + 8 <= bytes.len() {
        let start = pos;
        let data_size = u32_at(start)? as usize;
        let header_size = u32_at(start + 4)? as usize;
        let mut o = start + 8;
        let kind = read_id(&mut o)?;
        let name = read_id(&mut o)?;
        o = (o + 3) & !3;
        let _data_version = u32_at(o)?;
        let _memory_flags = u16_at(o + 4)?;
        let language = u16_at(o + 6)?;
        let data_start = start + header_size;
        let data = bytes.get(data_start..data_start + data_size).context("truncated .res data")?.to_vec();
        if !(data_size == 0 && kind == ResId::Id(0)) {
            out.push(ResEntry { kind, name, language, data });
        }
        pos = (data_start + data_size + 3) & !3;
    }
    Ok(out)
}

/// Compiles `rc` with rc.exe (from the dev environment) and returns the resources.
pub fn compile_rc(rc: &str, scratch: &Path) -> anyhow::Result<Vec<ResEntry>> {
    std::fs::create_dir_all(scratch)?;
    let rc_path = scratch.join("veil-exe.rc");
    let res_path = scratch.join("veil-exe.res");
    std::fs::File::create(&rc_path)?.write_all(rc.as_bytes())?;
    let status = Command::new("rc.exe")
        .args(["/nologo", "/fo"])
        .arg(&res_path)
        .arg(&rc_path)
        .status()
        .context("running rc.exe (run through scripts/dev.ps1 so the Windows SDK is on PATH)")?;
    if !status.success() {
        bail!("rc.exe failed");
    }
    parse_res(&std::fs::read(&res_path)?)
}

/// Gives the CEF bootstrap executable the Unlisted icon (group ID 1, which GPUI loads for the
/// browser window) and Unlisted version information; `OriginalFilename` is `exe`'s own file
/// name. Only resources change; the bootstrap's code and manifest stay as CEF built them.
pub fn brand_exe(exe: &Path, ico: &Path, version: &str, scratch: &Path) -> anyhow::Result<()> {
    if !ico.exists() {
        bail!("{} missing: run `cargo xtask icon`", ico.display());
    }
    let file_name = exe.file_name().and_then(|n| n.to_str()).context("executable file name")?;
    let res = compile_rc(&version_rc(ico, version, PRODUCT_NAME, file_name), scratch)?;
    crate::peres::replace_icon_and_version(exe, &res)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn svgs_parse_at_every_size() {
        for s in ICON_SIZES {
            assert!(render_png(s).unwrap().starts_with(b"\x89PNG"), "{s}");
        }
    }

    #[test]
    fn mark_stays_three_distinct_bars() {
        for s in ICON_SIZES {
            let [a, b, c] = mark_bars(s);
            for (x0, y0, x1, y1) in [a, b, c] {
                assert!(y1 - y0 >= 2 && x1 > x0 && x1 <= s && y1 <= s, "{s}: {:?}", (x0, y0, x1, y1));
            }
            assert!(b.1 > a.3 && c.1 > b.3, "{s}: bars touch");
            assert_eq!(b.1 - a.3, c.1 - b.3, "{s}: gaps differ");
            assert!(b.2 > a.2 && a.2 > c.2, "{s}: second bar past the first, third the shortest");
            assert!(b.0 > a.0 && a.0 == c.0, "{s}: first and third bars share the left edge");
            // Centred: the margins differ by at most a pixel.
            assert!((a.0 + b.2).abs_diff(s) <= 1 && (a.1 + c.3).abs_diff(s) <= 1, "{s}: not centred");
            assert_eq!(a.3 - a.1, b.3 - b.1, "{s}");
            assert_eq!(a.3 - a.1, c.3 - c.1, "{s}");
        }
    }

    #[test]
    fn version_info_names_unlisted() {
        let rc = version_rc(Path::new(r"C:\x\unlisted.ico"), "0.3.1", PRODUCT_NAME, "Unlisted.exe");
        assert!(rc.contains(r#""ProductName", "Unlisted""#));
        assert!(rc.contains(r#""FileDescription", "Unlisted""#));
        assert!(rc.contains(r#""InternalName", "Unlisted""#));
        assert!(rc.contains(r#""OriginalFilename", "Unlisted.exe""#));
        assert!(rc.contains("FILEVERSION 0,3,1,0"));
    }
}
