//! The package appended to the installer exe (see `format.rs`): locate, verify, extract.

use std::{
    fs::File,
    io::{self, BufReader, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

use sha2::{Digest, Sha256};

use crate::format::{FOOTER_LEN, Footer, Index};

const CHUNK: usize = 1 << 20;

#[derive(Debug)]
pub enum PackageError {
    /// No payload: a bare build (cargo run) or the uninstaller copy.
    Missing,
    /// Footer, hash or index do not check out: a truncated or altered download.
    Damaged(String),
    Io(io::Error),
}

impl std::fmt::Display for PackageError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PackageError::Missing => write!(f, "this setup file contains no Unlisted package"),
            PackageError::Damaged(why) => write!(f, "the setup file is damaged ({why})"),
            PackageError::Io(e) => write!(f, "the setup file could not be read ({e})"),
        }
    }
}

impl From<io::Error> for PackageError {
    fn from(e: io::Error) -> Self {
        PackageError::Io(e)
    }
}

#[derive(Debug, Clone)]
pub struct Package {
    pub exe: PathBuf,
    pub footer: Footer,
    pub index: Index,
}

/// Why an extraction stopped.
#[derive(Debug)]
pub enum ExtractError {
    Cancelled,
    Package(PackageError),
    /// Writing to the destination failed (disk full, access denied, ...).
    Write { path: PathBuf, error: io::Error },
}

impl Package {
    /// Reads the footer and the index of the package appended to `exe`. Cheap: only the
    /// footer and the first few KB of the stream are read. Call [`Package::verify`] before
    /// trusting anything else.
    pub fn open(exe: &Path) -> Result<Package, PackageError> {
        let mut f = File::open(exe)?;
        let len = f.metadata()?.len();
        if len < FOOTER_LEN {
            return Err(PackageError::Missing);
        }
        f.seek(SeekFrom::Start(len - FOOTER_LEN))?;
        let mut buf = [0u8; FOOTER_LEN as usize];
        f.read_exact(&mut buf)?;
        if &buf[56..64] != crate::format::FOOTER_MAGIC {
            return Err(PackageError::Missing);
        }
        let footer = Footer::decode(&buf, len).ok_or_else(|| PackageError::Damaged("bad footer".into()))?;
        let mut dec = decoder(&f, &footer)?;
        let index = Index::read(&mut dec).map_err(|e| PackageError::Damaged(e.to_string()))?;
        Ok(Package { exe: exe.to_path_buf(), footer, index })
    }

    /// SHA-256 of the compressed payload against the footer. `progress(done, total)`.
    pub fn verify(&self, cancel: &AtomicBool, mut progress: impl FnMut(u64, u64)) -> Result<(), ExtractError> {
        let mut f = File::open(&self.exe).map_err(|e| ExtractError::Package(e.into()))?;
        f.seek(SeekFrom::Start(self.footer.offset)).map_err(|e| ExtractError::Package(e.into()))?;
        let mut hasher = Sha256::new();
        let mut buf = vec![0u8; CHUNK];
        let mut left = self.footer.len;
        while left > 0 {
            if cancel.load(Ordering::Relaxed) {
                return Err(ExtractError::Cancelled);
            }
            let n = f.read(&mut buf[..left.min(CHUNK as u64) as usize]).map_err(|e| ExtractError::Package(e.into()))?;
            if n == 0 {
                return Err(ExtractError::Package(PackageError::Damaged("payload truncated".into())));
            }
            hasher.update(&buf[..n]);
            left -= n as u64;
            progress(self.footer.len - left, self.footer.len);
        }
        if <[u8; 32]>::from(hasher.finalize()) != self.footer.sha256 {
            return Err(ExtractError::Package(PackageError::Damaged("checksum mismatch".into())));
        }
        Ok(())
    }

    /// Writes every file into `dest` (which must exist). `progress(done_bytes, file)` is
    /// called per chunk with the uncompressed bytes written so far.
    pub fn extract(&self, dest: &Path, cancel: &AtomicBool, mut progress: impl FnMut(u64, &str)) -> Result<(), ExtractError> {
        let f = File::open(&self.exe).map_err(|e| ExtractError::Package(e.into()))?;
        let mut dec = decoder(&f, &self.footer).map_err(ExtractError::Package)?;
        // Skip the index (already parsed and validated in `open`).
        let index = Index::read(&mut dec).map_err(|e| ExtractError::Package(PackageError::Damaged(e.to_string())))?;
        if index != self.index {
            return Err(ExtractError::Package(PackageError::Damaged("index changed".into())));
        }
        let mut buf = vec![0u8; CHUNK];
        let mut done = 0u64;
        for entry in &index.entries {
            let path = entry.path.split('/').fold(dest.to_path_buf(), |p, c| p.join(c));
            let werr = |error: io::Error| ExtractError::Write { path: path.clone(), error };
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).map_err(werr)?;
            }
            let mut out = File::create(&path).map_err(werr)?;
            let mut left = entry.size;
            progress(done, &entry.path);
            while left > 0 {
                if cancel.load(Ordering::Relaxed) {
                    return Err(ExtractError::Cancelled);
                }
                let want = left.min(CHUNK as u64) as usize;
                dec.read_exact(&mut buf[..want])
                    .map_err(|e| ExtractError::Package(PackageError::Damaged(format!("decompression failed: {e}"))))?;
                out.write_all(&buf[..want]).map_err(werr)?;
                left -= want as u64;
                done += want as u64;
                progress(done, &entry.path);
            }
            out.sync_all().map_err(werr)?;
        }
        // The stream must end here; reading to the end also checks zstd's content checksum.
        let mut tail = [0u8; 1];
        match dec.read(&mut tail) {
            Ok(0) => Ok(()),
            Ok(_) => Err(ExtractError::Package(PackageError::Damaged("trailing data".into()))),
            Err(e) => Err(ExtractError::Package(PackageError::Damaged(e.to_string()))),
        }
    }

    /// Copies the installer without its payload: the uninstaller.
    pub fn write_stub(exe: &Path, stub_len: u64, to: &Path) -> io::Result<()> {
        let mut src = File::open(exe)?.take(stub_len);
        let mut dst = File::create(to)?;
        io::copy(&mut src, &mut dst)?;
        dst.sync_all()
    }
}

fn decoder<'a>(f: &'a File, footer: &Footer) -> Result<zstd::stream::read::Decoder<'static, BufReader<io::Take<&'a File>>>, PackageError> {
    let mut r: &File = f;
    r.seek(SeekFrom::Start(footer.offset))?;
    let mut dec = zstd::stream::read::Decoder::new(r.take(footer.len))?;
    // The packer uses a 128 MiB window (long-distance matching).
    dec.window_log_max(27)?;
    Ok(dec)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::format::Entry;

    /// Builds a tiny installer file the way xtask does (stub + zstd payload + footer).
    fn build(dir: &Path, files: &[(&str, &[u8])]) -> PathBuf {
        let index = Index {
            version: "9.9.9".into(),
            total: files.iter().map(|f| f.1.len() as u64).sum(),
            entries: files.iter().map(|(p, b)| Entry { path: p.to_string(), size: b.len() as u64 }).collect(),
        };
        let mut raw = Vec::new();
        index.write(&mut raw).unwrap();
        for (_, b) in files {
            raw.extend_from_slice(b);
        }
        let mut enc = zstd::stream::write::Encoder::new(Vec::new(), 3).unwrap();
        enc.include_checksum(true).unwrap();
        enc.write_all(&raw).unwrap();
        let payload = enc.finish().unwrap();
        let stub = b"MZ-stub-bytes".to_vec();
        let footer = Footer { offset: stub.len() as u64, len: payload.len() as u64, sha256: Sha256::digest(&payload).into() };
        let exe = dir.join("setup.exe");
        let mut all = stub;
        all.extend_from_slice(&payload);
        all.extend_from_slice(&footer.encode());
        std::fs::write(&exe, all).unwrap();
        exe
    }

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("veil-payload-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn roundtrip_verify_extract_stub() {
        let d = tmp("ok");
        let exe = build(&d, &[("veil.exe", b"exe"), ("locales/en-US.pak", &[7u8; 3_000_000])]);
        let pkg = Package::open(&exe).unwrap();
        assert_eq!(pkg.index.version, "9.9.9");
        let cancel = AtomicBool::new(false);
        pkg.verify(&cancel, |_, _| {}).unwrap();
        let out = d.join("out");
        std::fs::create_dir_all(&out).unwrap();
        let mut last = 0;
        pkg.extract(&out, &cancel, |done, _| last = done).unwrap();
        assert_eq!(last, 3_000_003);
        assert_eq!(std::fs::read(out.join("veil.exe")).unwrap(), b"exe");
        assert_eq!(std::fs::read(out.join("locales").join("en-US.pak")).unwrap().len(), 3_000_000);
        let stub = d.join("uninstall.exe");
        Package::write_stub(&exe, pkg.footer.offset, &stub).unwrap();
        assert_eq!(std::fs::read(&stub).unwrap(), b"MZ-stub-bytes");
        assert!(matches!(Package::open(&stub), Err(PackageError::Missing)));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn corruption_is_detected_before_writing() {
        let d = tmp("bad");
        let exe = build(&d, &[("veil.exe", &[1u8; 100_000])]);
        let mut bytes = std::fs::read(&exe).unwrap();
        let mid = 13 + 40; // inside the payload, past the index
        bytes[mid] ^= 0xFF;
        std::fs::write(&exe, &bytes).unwrap();
        // The index may or may not still parse; the hash must fail either way.
        if let Ok(pkg) = Package::open(&exe) {
            let r = pkg.verify(&AtomicBool::new(false), |_, _| {});
            assert!(matches!(r, Err(ExtractError::Package(PackageError::Damaged(_)))));
        }
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn cancel_stops_extraction() {
        let d = tmp("cancel");
        let exe = build(&d, &[("a.bin", &[0u8; 4_000_000])]);
        let pkg = Package::open(&exe).unwrap();
        let out = d.join("out");
        std::fs::create_dir_all(&out).unwrap();
        let cancel = AtomicBool::new(false);
        let r = pkg.extract(&out, &cancel, |done, _| {
            if done > 0 {
                cancel.store(true, Ordering::Relaxed);
            }
        });
        assert!(matches!(r, Err(ExtractError::Cancelled)));
        std::fs::remove_dir_all(&d).unwrap();
    }
}
