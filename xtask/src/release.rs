//! Release tooling for the auto-updater (docs/INSTALLER.md, docs/SECURITY.md).
//!
//! `cargo xtask keygen`   create the Ed25519 release-signing key pair (once).
//! `cargo xtask release [--notes <file>] [--no-build] [--publish] [--bridge]`
//!                        build the installer, write + sign `veil-update.json`, print (or, with
//!                        `--publish`, run) the `gh release create` command. `--bridge` also
//!                        publishes the same files to the VEIL-era repository (see
//!                        [`LEGACY_RELEASES_REPO`]).
//!
//! The asset names `veil-update.json` / `veil-update.json.sig` stay as they are: installed VEIL
//! copies (up to 0.4.6) look for exactly these names.

use std::{
    fmt::Write as _,
    path::{Path, PathBuf},
    process::Command,
};

use anyhow::{Context, bail};
use ed25519_dalek::{Signer, SigningKey};
use sha2::{Digest, Sha256};

/// The public repository releases are published to (what `veil_update` checks).
const RELEASES_REPO: &str = veil_update::RELEASES_REPO;
/// The repository VEIL (<= 0.4.6) checks. Those copies accept installer and manifest URLs only
/// below `https://github.com/typemap/veil-releases/releases/download/`, and after a rename
/// GitHub's API answers with the *new* repository name in every asset URL, so they would refuse
/// every release of the renamed repository. A public repository under this name holding an
/// Unlisted release (`--bridge`) is what brings them over; once updated they use
/// [`RELEASES_REPO`].
const LEGACY_RELEASES_REPO: &str = "typemap/veil-releases";

fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

fn unhex(s: &str) -> anyhow::Result<Vec<u8>> {
    let s = s.trim();
    if !s.len().is_multiple_of(2) || !s.is_ascii() {
        bail!("not a hex string");
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).map_err(Into::into)).collect()
}

/// `%APPDATA%\VEIL Release\update-signing.key`: outside the repository on purpose.
pub fn key_path() -> anyhow::Result<PathBuf> {
    let appdata = std::env::var_os("APPDATA").context("APPDATA is not set")?;
    Ok(PathBuf::from(appdata).join("VEIL Release").join("update-signing.key"))
}

fn rust_array(bytes: &[u8]) -> String {
    let body: Vec<String> = bytes.iter().map(|b| format!("0x{b:02x}")).collect();
    format!("[{}]", body.join(", "))
}

pub fn keygen() -> anyhow::Result<()> {
    let path = key_path()?;
    if path.exists() {
        bail!("{} already exists; refusing to overwrite a signing key (delete it by hand if you really mean to rotate)", path.display());
    }
    let mut seed = [0u8; 32];
    getrandom::fill(&mut seed).map_err(|e| anyhow::anyhow!("OS random generator: {e}"))?;
    let key = SigningKey::from_bytes(&seed);
    std::fs::create_dir_all(path.parent().unwrap())?;
    // `create_new`: never replaces an existing file, even in a race.
    {
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(&path)?;
        writeln!(f, "{}", hex(&seed))?;
        f.sync_all()?;
    }
    let public = key.verifying_key().to_bytes();
    println!("private key written to: {}", path.display());
    println!("  (32-byte seed, hex; BACK IT UP, losing it means no more updates can be signed for installed copies)");
    println!("public key (hex): {}", hex(&public));
    println!("public key (Rust): pub const PUBLIC_KEY: [u8; 32] = {};", rust_array(&public));
    Ok(())
}

fn load_key() -> anyhow::Result<SigningKey> {
    let path = key_path()?;
    let text = std::fs::read_to_string(&path).with_context(|| format!("reading {} (run `cargo xtask keygen` first)", path.display()))?;
    let seed: [u8; 32] = unhex(&text)?.try_into().map_err(|_| anyhow::anyhow!("{} is not a 32-byte hex seed", path.display()))?;
    Ok(SigningKey::from_bytes(&seed))
}

/// Manifest text. Keys are sorted (serde_json map), so the output is deterministic.
pub fn manifest(version: &str, file: &str, size: u64, sha256: &str, notes: &str) -> String {
    let v = serde_json::json!({ "version": version, "file": file, "size": size, "sha256": sha256, "notes": notes });
    let mut s = serde_json::to_string_pretty(&v).expect("json");
    s.push('\n');
    s
}

fn sha256_file(path: &Path) -> anyhow::Result<(u64, String)> {
    use std::io::Read;
    let mut f = std::fs::File::open(path)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    let mut size = 0u64;
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
        size += n as u64;
    }
    Ok((size, hex(&h.finalize())))
}

/// Writes `veil-update.json` + `.sig` for `installer` into `out` and self-verifies the signature
/// with the compiled-in public key. Returns (manifest, signature, size, sha256).
fn write_signed(
    key: &SigningKey,
    version: &str,
    file: &str,
    installer: &Path,
    notes: &str,
    out: &Path,
) -> anyhow::Result<(PathBuf, PathBuf, u64, String)> {
    let (size, sha) = sha256_file(installer)?;
    std::fs::create_dir_all(out)?;
    // Notes written by Windows PowerShell 5.1 start with a UTF-8 BOM; keep it out of the manifest.
    let manifest_text = manifest(version, file, size, &sha, notes.trim_start_matches('\u{feff}').trim());
    let manifest_path = out.join(veil_update::MANIFEST_NAME);
    let sig_path = out.join(veil_update::SIGNATURE_NAME);
    std::fs::write(&manifest_path, &manifest_text)?;
    // Raw 64-byte Ed25519 signature over the exact bytes of the manifest file.
    let sig = key.sign(manifest_text.as_bytes()).to_bytes();
    std::fs::write(&sig_path, sig)?;
    veil_update::verify_with_embedded_key(manifest_text.as_bytes(), &sig).map_err(|e| anyhow::anyhow!("self-check failed: {e}"))?;
    Ok((manifest_path, sig_path, size, sha))
}

/// QA helper: `cargo xtask feed --installer <exe> --version <v> --out <dir> [--notes <file>]` writes a
/// signed local feed (for `VEIL_UPDATE_FEED`) around any installer file, signed with the real key.
pub fn feed(args: &[String]) -> anyhow::Result<()> {
    let arg = |name: &str| -> anyhow::Result<&String> {
        args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).with_context(|| format!("{name} <value> is required"))
    };
    let (installer, version, out) = (PathBuf::from(arg("--installer")?), arg("--version")?, PathBuf::from(arg("--out")?));
    let notes = match args.iter().position(|a| a == "--notes").and_then(|i| args.get(i + 1)) {
        Some(p) => std::fs::read_to_string(p)?,
        None => String::new(),
    };
    let key = load_key()?;
    let file = format!("{}-{version}-x64.exe", crate::installer::SETUP_NAME);
    std::fs::create_dir_all(&out)?;
    std::fs::copy(&installer, out.join(&file)).with_context(|| format!("copying {}", installer.display()))?;
    let (m, s, size, sha) = write_signed(&key, version, &file, &out.join(&file), &notes, &out)?;
    println!("feed written to {} ({} , {}, {size} bytes, sha256 {sha})", out.display(), m.display(), s.display());
    Ok(())
}

pub fn release(root: &Path, args: &[String]) -> anyhow::Result<()> {
    let version = env!("CARGO_PKG_VERSION");
    let publish = args.iter().any(|a| a == "--publish");
    let notes_file = args.iter().position(|a| a == "--notes").map(|i| args.get(i + 1).context("--notes needs a file")).transpose()?;
    let notes = match notes_file {
        Some(p) => std::fs::read_to_string(p).with_context(|| format!("reading notes {p}"))?,
        None => String::new(),
    };
    // Fail before the long build when the key is missing.
    let key = load_key()?;
    if key.verifying_key().to_bytes() != veil_update::PUBLIC_KEY {
        bail!("the key in {} does not match veil_update::PUBLIC_KEY; clients would reject this release", key_path()?.display());
    }

    if !args.iter().any(|a| a == "--no-build") {
        crate::installer::build(root, &[])?;
    }
    let file = format!("{}-{version}-x64.exe", crate::installer::SETUP_NAME);
    let installer = root.join("dist").join(&file);
    if !installer.is_file() {
        bail!("{} not found (run without --no-build)", installer.display());
    }
    let out = root.join("dist").join("release");
    let (manifest_path, sig_path, size, sha) = write_signed(&key, version, &file, &installer, &notes, &out)?;
    println!("manifest:  {}", manifest_path.display());
    println!("signature: {} (raw 64 bytes, Ed25519)", sig_path.display());
    println!("installer: {} ({size} bytes, sha256 {sha})", installer.display());

    let mut repos = vec![RELEASES_REPO];
    if args.iter().any(|a| a == "--bridge") {
        repos.push(LEGACY_RELEASES_REPO);
    }
    let files = [installer.display().to_string(), manifest_path.display().to_string(), sig_path.display().to_string()];
    let commands: Vec<Vec<String>> = repos.iter().map(|repo| gh_release_args(version, repo, notes_file.map(String::as_str), &files)).collect();
    println!("\npublish with:");
    for gh in &commands {
        let shown: Vec<String> = gh.iter().map(|a| if a.contains(' ') { format!("\"{a}\"") } else { a.clone() }).collect();
        println!("  gh {}", shown.join(" "));
    }
    if publish {
        println!("\n--publish given: running it now");
        for gh in &commands {
            let status = Command::new("gh").args(gh).status().context("running gh (is the GitHub CLI installed and logged in?)")?;
            if !status.success() {
                bail!("gh release create failed");
            }
        }
    } else {
        println!("\n(nothing uploaded; pass --publish to run it)");
    }
    Ok(())
}

/// `gh release create v<version> --repo <repo> --title "Unlisted <version>" ... <files>`.
fn gh_release_args(version: &str, repo: &str, notes_file: Option<&str>, files: &[String]) -> Vec<String> {
    let mut gh = vec![
        "release".to_string(),
        "create".into(),
        format!("v{version}"),
        "--repo".into(),
        repo.into(),
        "--title".into(),
        format!("Unlisted {version}"),
    ];
    match notes_file {
        Some(p) => gh.extend(["--notes-file".to_string(), p.to_owned()]),
        None => gh.extend(["--notes".to_string(), format!("Unlisted {version}")]),
    }
    gh.extend(files.iter().cloned());
    gh
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_is_deterministic_and_parses() {
        let a = manifest("1.2.3", "Unlisted-Setup-1.2.3-x64.exe", 42, &"ab".repeat(32), "Notes\nline 2");
        assert_eq!(a, manifest("1.2.3", "Unlisted-Setup-1.2.3-x64.exe", 42, &"ab".repeat(32), "Notes\nline 2"));
        let v: serde_json::Value = serde_json::from_str(&a).unwrap();
        assert_eq!(v["version"], "1.2.3");
        assert_eq!(v["size"], 42);
        assert_eq!(v["notes"], "Notes\nline 2");
    }

    /// What installed VEIL copies (<= 0.4.6) require of a release: the manifest asset names and
    /// the asset URL prefix of the repository they query (the bridge repository).
    #[test]
    fn veil_clients_can_still_take_a_bridge_release() {
        assert_eq!(veil_update::MANIFEST_NAME, "veil-update.json");
        assert_eq!(veil_update::SIGNATURE_NAME, "veil-update.json.sig");
        assert_eq!(
            format!("https://github.com/{LEGACY_RELEASES_REPO}/releases/download/"),
            "https://github.com/typemap/veil-releases/releases/download/"
        );
        assert_ne!(RELEASES_REPO, LEGACY_RELEASES_REPO);
        let files = ["a.exe".to_string()];
        let gh = gh_release_args("0.5.0", LEGACY_RELEASES_REPO, None, &files);
        assert_eq!(&gh[..5], ["release", "create", "v0.5.0", "--repo", "typemap/veil-releases"]);
        assert_eq!(gh.last().unwrap(), "a.exe");
    }

    #[test]
    fn hex_round_trip() {
        assert_eq!(unhex(&hex(&[0, 1, 254, 255])).unwrap(), [0, 1, 254, 255]);
        assert!(unhex("abc").is_err());
    }

    #[test]
    fn signed_manifest_verifies_with_the_updater_code() {
        use veil_update::{Feed, Updater};
        let key = SigningKey::from_bytes(&[3u8; 32]);
        let dir = std::env::temp_dir().join(format!("veil-xtask-release-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let data = b"installer bytes";
        let m = manifest("0.9.0", "Unlisted-Setup-0.9.0-x64.exe", data.len() as u64, &hex(&Sha256::digest(data)), "n");
        std::fs::write(dir.join(veil_update::MANIFEST_NAME), &m).unwrap();
        std::fs::write(dir.join(veil_update::SIGNATURE_NAME), key.sign(m.as_bytes()).to_bytes()).unwrap();
        let rel = Updater::new(key.verifying_key(), Feed::Dir(dir.clone())).check("0.1.0").unwrap().expect("newer");
        assert_eq!(rel.version, "0.9.0");
        assert_eq!(rel.sha256, hex(&Sha256::digest(data)));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
