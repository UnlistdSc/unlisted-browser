//! Unlisted auto-update client (crate `veil-update`; the browser was called VEIL, D-040).
//!
//! Three blocking calls (run them on a background thread):
//! - [`check`]: one anonymous HTTPS GET of the latest release of the public releases repo, then
//!   the signed manifest (`veil-update.json` + `.sig`); `Some(Release)` only when the signature is
//!   valid and the version is strictly newer.
//! - [`download`]: streams the installer into `%LOCALAPPDATA%\Unlisted\updates\`, verifies size and
//!   SHA-256 against the *signed* manifest and deletes it on any mismatch.
//! - [`apply`]: starts the verified setup in update mode and returns; the caller quits VEIL.
//!
//! Trust: only the Ed25519 public key compiled into this crate ([`PUBLIC_KEY`]). Neither the
//! GitHub response nor the transport (TLS is defence in depth) is trusted for content. What is
//! sent and why it is safe: docs/SECURITY.md (Updates).

mod version;
/// Shared anonymous WinHTTP GET transport (also used by `veil-suggest`).
#[cfg(windows)]
pub mod winhttp;

use std::{
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

use ed25519_dalek::{Signature, Verifier, VerifyingKey};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use url::Url;

pub use version::Version;

/// The public repository releases are published to (VEIL used `typemap/veil-releases`, D-040).
pub const RELEASES_REPO: &str = "typemap/unlisted-releases";
/// `GET` target of the update check (public repo, no credentials).
pub const LATEST_RELEASE_API: &str = "https://api.github.com/repos/typemap/unlisted-releases/releases/latest";
/// Only installer assets under this prefix are downloaded from GitHub.
const ASSET_PREFIX: &str = "https://github.com/typemap/unlisted-releases/releases/download/";
pub const MANIFEST_NAME: &str = "veil-update.json";
pub const SIGNATURE_NAME: &str = "veil-update.json.sig";
/// Test/QA override: a URL (`http://127.0.0.1:port/dir`, `https://...`) or a local directory
/// holding `veil-update.json`, `veil-update.json.sig` and the installer. The signature is
/// still verified, so this cannot be used to install anything not signed by the release key.
pub const FEED_ENV: &str = "VEIL_UPDATE_FEED";

/// Ed25519 public key whose private half signs `veil-update.json` (see `cargo xtask keygen`).
pub const PUBLIC_KEY: [u8; 32] = [
    0xd3, 0xef, 0x0e, 0xe3, 0x66, 0x45, 0xa7, 0x28, 0x08, 0x2b, 0x5a, 0xd7, 0x75, 0x19, 0xff, 0x9e, 0x0f, 0xeb, 0x7b, 0x1c, 0xb7, 0x40, 0x4f,
    0xd3, 0xca, 0x42, 0xcc, 0x3e, 0x6c, 0x80, 0xee, 0xcb,
];

const MAX_MANIFEST: u64 = 64 * 1024;
const MAX_API_JSON: u64 = 4 * 1024 * 1024;
const MAX_INSTALLER: u64 = 2 * 1024 * 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum UpdateError {
    #[error("network error: {0}")]
    Network(String),
    #[error("the update server answered HTTP {0}")]
    Http(u32),
    #[error("the update information is malformed: {0}")]
    BadManifest(String),
    #[error("the update information is not signed by Unlisted")]
    BadSignature,
    #[error("the release has no signed update manifest")]
    NoManifest,
    #[error("this version cannot update directly; install {0} or newer first")]
    NeedsIntermediate(String),
    #[error("the downloaded file has the wrong size")]
    SizeMismatch,
    #[error("the downloaded file does not match its checksum")]
    HashMismatch,
    #[error("cancelled")]
    Cancelled,
    #[error("file error: {0}")]
    Io(#[from] io::Error),
}

/// A verified, strictly newer release.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub version: String,
    pub notes: String,
    /// Installer file name (validated: plain `.exe` name).
    pub file: String,
    pub size: u64,
    /// Lowercase hex SHA-256 of the installer, from the signed manifest.
    pub sha256: String,
    pub min_version: Option<String>,
    asset: Location,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Location {
    Url(Url),
    Path(PathBuf),
}

#[derive(Deserialize)]
struct Manifest {
    version: String,
    file: String,
    size: u64,
    sha256: String,
    #[serde(default)]
    notes: String,
    #[serde(default)]
    min_version: Option<String>,
}

#[derive(Deserialize)]
struct ApiRelease {
    #[serde(default)]
    assets: Vec<ApiAsset>,
}

#[derive(Deserialize)]
struct ApiAsset {
    name: String,
    browser_download_url: String,
}

/// Where release files come from.
#[derive(Clone, Debug)]
pub enum Feed {
    /// The public GitHub releases repository (default).
    GitHub,
    /// A local directory.
    Dir(PathBuf),
    /// A base URL; files are `<base>/<name>`.
    Base(Url),
}

/// The update client with an injectable trust anchor and feed (tests; the free functions use
/// the compiled-in key and the environment override).
pub struct Updater {
    key: VerifyingKey,
    feed: Feed,
}

impl Updater {
    pub fn new(key: VerifyingKey, feed: Feed) -> Updater {
        Updater { key, feed }
    }

    /// Compiled-in key; feed from [`FEED_ENV`] when set.
    pub fn from_env() -> Result<Updater, UpdateError> {
        let key = VerifyingKey::from_bytes(&PUBLIC_KEY).map_err(|_| UpdateError::BadSignature)?;
        Ok(Updater { key, feed: feed_from_env() })
    }

    /// See [`check`].
    pub fn check(&self, current: &str) -> Result<Option<Release>, UpdateError> {
        let cur = Version::parse(current).ok_or_else(|| UpdateError::BadManifest(format!("current version {current:?}")))?;
        let (manifest, sig, asset_for) = self.fetch_manifest()?;
        self.evaluate(&manifest, &sig, &cur, asset_for)
    }

    /// Verifies and interprets a manifest; `asset_for(file)` locates the installer.
    fn evaluate(
        &self,
        manifest: &[u8],
        sig: &[u8],
        current: &Version,
        asset_for: impl FnOnce(&str) -> Result<Location, UpdateError>,
    ) -> Result<Option<Release>, UpdateError> {
        verify_signature(&self.key, manifest, sig)?;
        let m: Manifest = serde_json::from_slice(manifest).map_err(|e| UpdateError::BadManifest(e.to_string()))?;
        let new = Version::parse(&m.version).ok_or_else(|| UpdateError::BadManifest(format!("version {:?}", m.version)))?;
        if !valid_file_name(&m.file) {
            return Err(UpdateError::BadManifest(format!("file name {:?}", m.file)));
        }
        if m.size == 0 || m.size > MAX_INSTALLER {
            return Err(UpdateError::BadManifest("size".into()));
        }
        let sha256 = m.sha256.to_ascii_lowercase();
        if sha256.len() != 64 || !sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(UpdateError::BadManifest("sha256".into()));
        }
        if new <= *current {
            return Ok(None);
        }
        if let Some(min) = &m.min_version {
            let min_v = Version::parse(min).ok_or_else(|| UpdateError::BadManifest(format!("min_version {min:?}")))?;
            if *current < min_v {
                return Err(UpdateError::NeedsIntermediate(min.clone()));
            }
        }
        let asset = asset_for(&m.file)?;
        Ok(Some(Release { version: m.version, notes: m.notes, file: m.file, size: m.size, sha256, min_version: m.min_version, asset }))
    }

    /// Returns (manifest bytes, signature bytes, installer locator).
    #[allow(clippy::type_complexity)]
    fn fetch_manifest(&self) -> Result<(Vec<u8>, Vec<u8>, Box<dyn FnOnce(&str) -> Result<Location, UpdateError>>), UpdateError> {
        match &self.feed {
            Feed::Dir(dir) => {
                let read = |name: &str, limit| read_limited(&mut fs::File::open(dir.join(name))?, limit);
                let (m, s) = (read(MANIFEST_NAME, MAX_MANIFEST)?, read(SIGNATURE_NAME, 1024)?);
                let dir = dir.clone();
                Ok((m, s, Box::new(move |f| Ok(Location::Path(dir.join(f))))))
            }
            Feed::Base(base) => {
                let (m, s) = (get_bytes(&join_url(base, MANIFEST_NAME)?, MAX_MANIFEST, None)?, get_bytes(&join_url(base, SIGNATURE_NAME)?, 1024, None)?);
                let base = base.clone();
                Ok((m, s, Box::new(move |f| Ok(Location::Url(join_url(&base, f)?)))))
            }
            Feed::GitHub => {
                let api = Url::parse(LATEST_RELEASE_API).expect("constant URL");
                let json = match get_bytes(&api, MAX_API_JSON, Some("application/vnd.github+json")) {
                    // No release published yet.
                    Err(UpdateError::Http(404)) => return Err(UpdateError::NoManifest),
                    other => other?,
                };
                let rel: ApiRelease = serde_json::from_slice(&json).map_err(|e| UpdateError::BadManifest(format!("release list: {e}")))?;
                let url_of = |name: &str| -> Result<Url, UpdateError> {
                    let a = rel.assets.iter().find(|a| a.name == name).ok_or(UpdateError::NoManifest)?;
                    if !a.browser_download_url.starts_with(ASSET_PREFIX) {
                        return Err(UpdateError::BadManifest("asset URL outside the releases repository".into()));
                    }
                    Url::parse(&a.browser_download_url).map_err(|e| UpdateError::BadManifest(e.to_string()))
                };
                let (m, s) = (get_bytes(&url_of(MANIFEST_NAME)?, MAX_MANIFEST, None)?, get_bytes(&url_of(SIGNATURE_NAME)?, 1024, None)?);
                let urls: Vec<(String, String)> = rel.assets.into_iter().map(|a| (a.name, a.browser_download_url)).collect();
                Ok((
                    m,
                    s,
                    Box::new(move |f| {
                        let (_, u) = urls.iter().find(|(n, _)| n == f).ok_or_else(|| UpdateError::BadManifest(format!("release has no asset {f}")))?;
                        if !u.starts_with(ASSET_PREFIX) {
                            return Err(UpdateError::BadManifest("asset URL outside the releases repository".into()));
                        }
                        Url::parse(u).map(Location::Url).map_err(|e| UpdateError::BadManifest(e.to_string()))
                    }),
                ))
            }
        }
    }
}

fn feed_from_env() -> Feed {
    match std::env::var(FEED_ENV) {
        Ok(v) if !v.trim().is_empty() => parse_feed(v.trim()),
        _ => Feed::GitHub,
    }
}

fn parse_feed(v: &str) -> Feed {
    match Url::parse(v) {
        // `C:\feed` parses as scheme "c": only real URL schemes count.
        Ok(u) if matches!(u.scheme(), "http" | "https") => Feed::Base(u),
        Ok(u) if u.scheme() == "file" => u.to_file_path().map(Feed::Dir).unwrap_or_else(|_| Feed::Dir(PathBuf::from(v))),
        _ => Feed::Dir(PathBuf::from(v)),
    }
}

fn join_url(base: &Url, name: &str) -> Result<Url, UpdateError> {
    let mut b = base.clone();
    if !b.path().ends_with('/') {
        let p = format!("{}/", b.path());
        b.set_path(&p);
    }
    b.join(name).map_err(|e| UpdateError::BadManifest(e.to_string()))
}

fn valid_file_name(f: &str) -> bool {
    !f.is_empty()
        && f.len() <= 128
        && f.to_ascii_lowercase().ends_with(".exe")
        && !f.starts_with('.')
        && f.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// `true` for https, or http to the local machine (QA feeds only).
fn url_allowed(u: &Url) -> bool {
    match u.scheme() {
        "https" => true,
        "http" => matches!(u.host_str(), Some("127.0.0.1" | "localhost" | "[::1]")),
        _ => false,
    }
}

/// Verifies the raw 64-byte Ed25519 signature over the exact manifest bytes.
fn verify_signature(key: &VerifyingKey, manifest: &[u8], sig: &[u8]) -> Result<(), UpdateError> {
    let sig: [u8; 64] = sig.try_into().map_err(|_| UpdateError::BadSignature)?;
    key.verify(manifest, &Signature::from_bytes(&sig)).map_err(|_| UpdateError::BadSignature)
}

/// Verifies a manifest/signature pair against the compiled-in [`PUBLIC_KEY`] (release tooling
/// uses this as a self-check before anything is published).
pub fn verify_with_embedded_key(manifest: &[u8], sig: &[u8]) -> Result<(), UpdateError> {
    let key = VerifyingKey::from_bytes(&PUBLIC_KEY).map_err(|_| UpdateError::BadSignature)?;
    verify_signature(&key, manifest, sig)
}

fn read_limited(r: &mut dyn Read, limit: u64) -> Result<Vec<u8>, UpdateError> {
    let mut out = Vec::new();
    r.take(limit + 1).read_to_end(&mut out)?;
    if out.len() as u64 > limit {
        return Err(UpdateError::BadManifest("response too large".into()));
    }
    Ok(out)
}

// ---- transport -------------------------------------------------------------------------

/// Opens a URL for streaming; returns the reader and the declared length.
fn open_url(url: &Url, accept: Option<&str>) -> Result<(Box<dyn Read>, Option<u64>), UpdateError> {
    if !url_allowed(url) {
        return Err(UpdateError::Network(format!("refusing non-HTTPS URL {url}")));
    }
    #[cfg(windows)]
    {
        let r = winhttp::get(url, accept).map_err(|e| UpdateError::Network(e.to_string()))?;
        if r.status != 200 {
            return Err(UpdateError::Http(r.status));
        }
        let len = r.content_length;
        Ok((Box::new(r), len))
    }
    #[cfg(not(windows))]
    {
        let _ = accept;
        Err(UpdateError::Network("updates are only supported on Windows".into()))
    }
}

fn get_bytes(url: &Url, limit: u64, accept: Option<&str>) -> Result<Vec<u8>, UpdateError> {
    let (mut r, _) = open_url(url, accept)?;
    read_limited(&mut r, limit).map_err(|e| match e {
        UpdateError::Io(e) => UpdateError::Network(e.to_string()),
        other => other,
    })
}

// ---- public API -------------------------------------------------------------------------

/// Checks for a newer release. `Ok(None)` = up to date (or nothing published yet). The caller
/// filters `skipped_version`. Blocking.
pub fn check(current: &str) -> Result<Option<Release>, UpdateError> {
    match Updater::from_env()?.check(current) {
        Err(UpdateError::NoManifest) => Ok(None),
        other => other,
    }
}

/// `%LOCALAPPDATA%\Unlisted\updates` (VEIL used `Veil\updates`; the browser removes installers
/// left there, `veil_core::data_dir`).
pub fn updates_dir() -> io::Result<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA").ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "LOCALAPPDATA is not set"))?;
    Ok(PathBuf::from(base).join("Unlisted").join("updates"))
}

/// Downloads and verifies the installer into [`updates_dir`]. `progress(done, total)`.
pub fn download(release: &Release, progress: impl FnMut(u64, u64), cancel: &AtomicBool) -> Result<PathBuf, UpdateError> {
    download_to(release, &updates_dir()?, progress, cancel)
}

/// [`download`] into an explicit folder.
pub fn download_to(release: &Release, dir: &Path, mut progress: impl FnMut(u64, u64), cancel: &AtomicBool) -> Result<PathBuf, UpdateError> {
    fs::create_dir_all(dir)?;
    // Only one update is kept: drop leftovers of earlier attempts and versions.
    if let Ok(rd) = fs::read_dir(dir) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_ascii_lowercase();
            if e.path().is_file() && (name.ends_with(".exe") || name.ends_with(".part")) {
                let _ = fs::remove_file(e.path());
            }
        }
    }
    let final_path = dir.join(&release.file);
    let part = dir.join(format!("{}.part", release.file));
    let result = (|| -> Result<(), UpdateError> {
        let (mut reader, declared): (Box<dyn Read>, Option<u64>) = match &release.asset {
            Location::Path(p) => {
                let f = fs::File::open(p)?;
                let len = f.metadata()?.len();
                (Box::new(f), Some(len))
            }
            Location::Url(u) => open_url(u, None)?,
        };
        if declared.is_some_and(|d| d != release.size) {
            return Err(UpdateError::SizeMismatch);
        }
        let mut out = fs::File::create(&part)?;
        let mut hasher = Sha256::new();
        let mut buf = vec![0u8; 64 * 1024];
        let mut done = 0u64;
        progress(0, release.size);
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Err(UpdateError::Cancelled);
            }
            let n = reader.read(&mut buf).map_err(|e| UpdateError::Network(e.to_string()))?;
            if n == 0 {
                break;
            }
            done += n as u64;
            if done > release.size {
                return Err(UpdateError::SizeMismatch);
            }
            hasher.update(&buf[..n]);
            out.write_all(&buf[..n])?;
            progress(done, release.size);
        }
        out.flush()?;
        drop(out);
        if done != release.size {
            return Err(UpdateError::SizeMismatch);
        }
        if hex(&hasher.finalize()) != release.sha256 {
            return Err(UpdateError::HashMismatch);
        }
        Ok(())
    })();
    match result {
        Ok(()) => {
            let _ = fs::remove_file(&final_path);
            fs::rename(&part, &final_path)?;
            Ok(final_path)
        }
        Err(e) => {
            let _ = fs::remove_file(&part);
            Err(e)
        }
    }
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::with_capacity(bytes.len() * 2), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

/// Starts the verified setup in update mode: `--update --wait-pid <this pid> --launch`.
/// Setup waits for this process to exit, replaces the install and restarts the browser, so the
/// caller must save its state and quit right after this returns `Ok`.
pub fn apply(installer: &Path) -> io::Result<()> {
    if !installer.is_file() {
        return Err(io::Error::new(io::ErrorKind::NotFound, "the update file is missing"));
    }
    let mut cmd = std::process::Command::new(installer);
    cmd.args(["--update", "--wait-pid", &std::process::id().to_string(), "--launch"]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP: setup must outlive this process.
        cmd.creation_flags(0x0000_0008 | 0x0000_0200);
    }
    cmd.spawn().map(|_| ())
}

#[cfg(test)]
mod tests;
