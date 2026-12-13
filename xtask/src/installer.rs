//! `cargo xtask installer [--debug] [--fast]` — build `dist/Unlisted-Setup-<version>-x64.exe`:
//! the veil-installer exe with the whole bundle appended as one zstd-compressed overlay
//! (format: `apps/veil-installer/src/format.rs`).

use std::{
    fs::File,
    io::{BufWriter, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    process::Command,
    time::Instant,
};

use anyhow::{Context, bail};
use sha2::{Digest, Sha256};

use crate::format::{Entry, FOOTER_LEN, Footer, Index};

/// `dist/<SETUP_NAME>-<version>-x64.exe` (the release asset name too).
pub const SETUP_NAME: &str = "Unlisted-Setup";

/// Build artifacts that must not ship: debug symbols, import libraries, CEF's sample build
/// file and download metadata, logs, and the crash-reporter config (crash uploads).
fn excluded(rel: &str) -> bool {
    let lower = rel.to_ascii_lowercase();
    [".pdb", ".lib", ".exp", ".ilk", ".log"].iter().any(|e| lower.ends_with(e))
        || matches!(lower.as_str(), "cmakelists.txt" | "archive.json" | "crash_reporter.cfg")
}

fn collect(dir: &Path, base: &Path, out: &mut Vec<(String, PathBuf)>) -> anyhow::Result<()> {
    let mut entries: Vec<_> = std::fs::read_dir(dir)?.collect::<Result<_, _>>()?;
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let path = e.path();
        let rel = path.strip_prefix(base)?.to_string_lossy().replace('\\', "/");
        if e.file_type()?.is_dir() {
            collect(&path, base, out)?;
        } else if !excluded(&rel) {
            if !crate::format::is_safe_relative_path(&rel) {
                bail!("unsupported file name in bundle: {rel}");
            }
            out.push((rel, path));
        }
    }
    Ok(())
}

pub fn build(root: &Path, args: &[String]) -> anyhow::Result<()> {
    let debug = args.iter().any(|a| a == "--debug");
    let fast = args.iter().any(|a| a == "--fast");
    let profile = if debug { "debug" } else { "release" };
    let version = env!("CARGO_PKG_VERSION");

    crate::bundle(!debug)?;

    // The installer itself is always a release build: small, fast extraction.
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let status = Command::new(&cargo).current_dir(root).args(["build", "-p", "veil-installer", "--release"]).status()?;
    if !status.success() {
        bail!("building veil-installer failed");
    }
    let target_dir = std::env::var_os("CARGO_TARGET_DIR").map(PathBuf::from).unwrap_or_else(|| root.join("target"));
    let stub = target_dir.join("release").join("veil-installer.exe");

    let bundle_dir = root.join("dist").join(profile);
    let mut files = Vec::new();
    collect(&bundle_dir, &bundle_dir, &mut files)?;
    for required in [crate::APP_EXE, crate::APP_DLL, "libcef.dll"] {
        if !files.iter().any(|(r, _)| r == required) {
            bail!("{required} missing from {}", bundle_dir.display());
        }
    }
    let mut entries = Vec::new();
    for (rel, path) in &files {
        entries.push(Entry { path: rel.clone(), size: std::fs::metadata(path)?.len() });
    }
    let total: u64 = entries.iter().map(|e| e.size).sum();
    let index = Index { version: version.to_string(), total, entries };

    let suffix = if debug { "-debug" } else { "" };
    let out_path = root.join("dist").join(format!("{SETUP_NAME}-{version}-x64{suffix}.exe"));
    let tmp_path = out_path.with_extension("partial");
    let t0 = Instant::now();
    {
        let mut out = BufWriter::with_capacity(1 << 20, File::create(&tmp_path)?);
        let stub_bytes = std::fs::read(&stub).with_context(|| format!("reading {}", stub.display()))?;
        out.write_all(&stub_bytes)?;
        let offset = stub_bytes.len() as u64;

        let level = if fast { 3 } else { 19 };
        let mut enc = zstd::stream::write::Encoder::new(&mut out, level)?;
        enc.include_checksum(true)?;
        enc.long_distance_matching(true)?;
        enc.window_log(27)?;
        enc.multithread(std::thread::available_parallelism().map(|n| n.get() as u32).unwrap_or(4))?;
        index.write(&mut enc)?;
        let mut buf = vec![0u8; 1 << 20];
        for (rel, path) in &files {
            let mut f = File::open(path).with_context(|| rel.clone())?;
            loop {
                let n = f.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                enc.write_all(&buf[..n])?;
            }
        }
        enc.finish()?;
        out.flush()?;
        let mut file = out.into_inner().map_err(|e| e.into_error())?;
        let end = file.stream_position()?;
        let len = end - offset;

        // Hash the payload as written.
        file.seek(SeekFrom::Start(offset))?;
        let mut hasher = Sha256::new();
        let mut left = len;
        let mut rd = File::open(&tmp_path)?;
        rd.seek(SeekFrom::Start(offset))?;
        while left > 0 {
            let n = rd.read(&mut buf[..left.min(1 << 20) as usize])?;
            if n == 0 {
                bail!("short read while hashing");
            }
            hasher.update(&buf[..n]);
            left -= n as u64;
        }
        let footer = Footer { offset, len, sha256: hasher.finalize().into() };
        file.seek(SeekFrom::End(0))?;
        file.write_all(&footer.encode())?;
        file.sync_all()?;
        let size = file.stream_position()?;
        debug_assert_eq!(size, offset + len + FOOTER_LEN);
        println!(
            "payload: {} files, {:.1} MB -> {:.1} MB (zstd {level}, {:.0} s)",
            files.len(),
            total as f64 / 1e6,
            len as f64 / 1e6,
            t0.elapsed().as_secs_f64()
        );
    }
    std::fs::rename(&tmp_path, &out_path)?;
    println!("installer: {} ({:.1} MB)", out_path.display(), std::fs::metadata(&out_path)?.len() as f64 / 1e6);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::excluded;

    #[test]
    fn exclusions() {
        for f in ["Unlisted.pdb", "veil.pdb", "libcef.lib", "CMakeLists.txt", "archive.json", "debug.log", "crash_reporter.cfg"] {
            assert!(excluded(f), "{f}");
        }
        for f in ["Unlisted.exe", "Unlisted.dll", "locales/en-US.pak", "CREDITS.html", "filters/easylist.txt", "translate/engine.html", "translate/bergamot-translator-worker.wasm"] {
            assert!(!excluded(f), "{f}");
        }
    }
}
