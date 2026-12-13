use std::{
    io::{Read, Write},
    net::TcpListener,
    sync::atomic::AtomicBool,
};

use ed25519_dalek::{Signer, SigningKey};

use super::*;

fn test_key(seed: u8) -> SigningKey {
    SigningKey::from_bytes(&[seed; 32])
}

fn sha_hex(data: &[u8]) -> String {
    hex(&Sha256::digest(data))
}

fn manifest_json(version: &str, file: &str, data: &[u8]) -> String {
    format!(
        r#"{{"version":"{version}","file":"{file}","size":{},"sha256":"{}","notes":"Faster.\nFixes."}}"#,
        data.len(),
        sha_hex(data)
    )
}

/// Writes a signed feed directory; returns (dir guard, installer bytes).
fn feed(key: &SigningKey, version: &str, data: &[u8]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let file = format!("Unlisted-Setup-{version}-x64.exe");
    let m = manifest_json(version, &file, data);
    fs::write(dir.path().join(MANIFEST_NAME), &m).unwrap();
    fs::write(dir.path().join(SIGNATURE_NAME), key.sign(m.as_bytes()).to_bytes()).unwrap();
    fs::write(dir.path().join(&file), data).unwrap();
    dir
}

fn updater(key: &SigningKey, feed: Feed) -> Updater {
    Updater::new(key.verifying_key(), feed)
}

fn no_asset(_: &str) -> Result<Location, UpdateError> {
    Ok(Location::Path(PathBuf::from("x.exe")))
}

fn eval(u: &Updater, m: &[u8], sig: &[u8], current: &str) -> Result<Option<Release>, UpdateError> {
    u.evaluate(m, sig, &Version::parse(current).unwrap(), no_asset)
}

#[test]
fn compiled_in_public_key_is_a_valid_point() {
    VerifyingKey::from_bytes(&PUBLIC_KEY).expect("PUBLIC_KEY must be a valid Ed25519 key");
}

/// The check and the asset filter name the same repository (D-040: `typemap/unlisted-releases`).
#[test]
fn release_urls_name_one_repository() {
    assert_eq!(LATEST_RELEASE_API, format!("https://api.github.com/repos/{RELEASES_REPO}/releases/latest"));
    assert_eq!(ASSET_PREFIX, format!("https://github.com/{RELEASES_REPO}/releases/download/"));
    // An asset of the VEIL-era repository is not accepted by this client.
    assert!(!"https://github.com/typemap/veil-releases/releases/download/v0.4.6/veil-update.json".starts_with(ASSET_PREFIX));
}

#[test]
fn manifest_parsing_and_newer_check() {
    let key = test_key(1);
    let u = updater(&key, Feed::GitHub);
    let m = manifest_json("0.2.0", "Unlisted-Setup-0.2.0-x64.exe", b"abc");
    let sig = key.sign(m.as_bytes()).to_bytes();
    let rel = eval(&u, m.as_bytes(), &sig, "0.1.0").unwrap().expect("newer");
    assert_eq!(rel.version, "0.2.0");
    assert_eq!(rel.file, "Unlisted-Setup-0.2.0-x64.exe");
    assert_eq!(rel.size, 3);
    assert_eq!(rel.sha256, sha_hex(b"abc"));
    assert_eq!(rel.notes, "Faster.\nFixes.");
    // Equal or older: nothing to offer.
    assert_eq!(eval(&u, m.as_bytes(), &sig, "0.2.0").unwrap(), None);
    assert_eq!(eval(&u, m.as_bytes(), &sig, "0.3.0").unwrap(), None);
    // A release is newer than its own pre-release.
    assert!(eval(&u, m.as_bytes(), &sig, "0.2.0-rc.1").unwrap().is_some());
}

#[test]
fn rejects_bad_manifest_fields() {
    let key = test_key(1);
    let u = updater(&key, Feed::GitHub);
    let sha = sha_hex(b"x");
    let cases = [
        format!(r#"{{"version":"nope","file":"a.exe","size":1,"sha256":"{sha}"}}"#),
        format!(r#"{{"version":"0.2.0","file":"..\\evil.exe","size":1,"sha256":"{sha}"}}"#),
        format!(r#"{{"version":"0.2.0","file":"sub/a.exe","size":1,"sha256":"{sha}"}}"#),
        format!(r#"{{"version":"0.2.0","file":"a.txt","size":1,"sha256":"{sha}"}}"#),
        format!(r#"{{"version":"0.2.0","file":"a.exe","size":0,"sha256":"{sha}"}}"#),
        r#"{"version":"0.2.0","file":"a.exe","size":1,"sha256":"abcd"}"#.to_string(),
        r#"{"version":"0.2.0","file":"a.exe","size":1}"#.to_string(),
        "not json".to_string(),
    ];
    for m in cases {
        let sig = key.sign(m.as_bytes()).to_bytes();
        assert!(matches!(eval(&u, m.as_bytes(), &sig, "0.1.0"), Err(UpdateError::BadManifest(_))), "{m}");
    }
}

#[test]
fn signature_good_bad_and_tampered() {
    let key = test_key(1);
    let u = updater(&key, Feed::GitHub);
    let m = manifest_json("0.2.0", "Unlisted-Setup-0.2.0-x64.exe", b"abc");
    let sig = key.sign(m.as_bytes()).to_bytes();
    assert!(eval(&u, m.as_bytes(), &sig, "0.1.0").is_ok());

    // Signed by another key.
    let other = test_key(2).sign(m.as_bytes()).to_bytes();
    assert!(matches!(eval(&u, m.as_bytes(), &other, "0.1.0"), Err(UpdateError::BadSignature)));
    // Wrong length / empty / corrupted signature.
    assert!(matches!(eval(&u, m.as_bytes(), &sig[..63], "0.1.0"), Err(UpdateError::BadSignature)));
    assert!(matches!(eval(&u, m.as_bytes(), &[], "0.1.0"), Err(UpdateError::BadSignature)));
    let mut flipped = sig;
    flipped[10] ^= 1;
    assert!(matches!(eval(&u, m.as_bytes(), &flipped, "0.1.0"), Err(UpdateError::BadSignature)));
    // Every signed field is covered: tamper with each in turn.
    for (from, to) in [
        ("0.2.0\",\"file", "9.9.9\",\"file"),
        ("Unlisted-Setup-0.2.0-x64.exe", "Unlisted-Setup-0.2.1-x64.exe"),
        ("\"size\":3", "\"size\":4"),
        (&sha_hex(b"abc"), &sha_hex(b"abd")),
        ("Faster", "Slower"),
    ] {
        let t = m.replacen(from, to, 1);
        assert_ne!(t, m, "{from}");
        assert!(matches!(eval(&u, t.as_bytes(), &sig, "0.1.0"), Err(UpdateError::BadSignature)), "{from}");
    }
}

#[test]
fn min_version_blocks_direct_update() {
    let key = test_key(1);
    let u = updater(&key, Feed::GitHub);
    let m = format!(
        r#"{{"version":"0.5.0","file":"a.exe","size":1,"sha256":"{}","min_version":"0.3.0"}}"#,
        sha_hex(b"x")
    );
    let sig = key.sign(m.as_bytes()).to_bytes();
    assert!(matches!(eval(&u, m.as_bytes(), &sig, "0.2.0"), Err(UpdateError::NeedsIntermediate(v)) if v == "0.3.0"));
    assert!(eval(&u, m.as_bytes(), &sig, "0.3.0").unwrap().is_some());
}

#[test]
fn feed_override_parsing() {
    assert!(matches!(parse_feed(r"C:\feeds\one"), Feed::Dir(p) if p.as_path() == Path::new(r"C:\feeds\one")));
    assert!(matches!(parse_feed("http://127.0.0.1:8080/x"), Feed::Base(u) if u.port() == Some(8080)));
    assert!(matches!(parse_feed("https://example.test/u"), Feed::Base(_)));
    assert!(matches!(parse_feed("file:///C:/feeds/one"), Feed::Dir(_)));
}

#[test]
fn only_https_or_loopback_http() {
    let ok = |s: &str| url_allowed(&Url::parse(s).unwrap());
    assert!(ok("https://api.github.com/x"));
    assert!(ok("http://127.0.0.1:1/x"));
    assert!(ok("http://localhost/x"));
    assert!(!ok("http://example.com/x"));
    assert!(!ok("ftp://example.com/x"));
    assert!(!ok("file:///C:/x"));
}

#[test]
fn file_name_validation() {
    assert!(valid_file_name("Unlisted-Setup-0.2.0-x64.exe"));
    for bad in ["", "a", "a.exe.txt", r"..\a.exe", "a/b.exe", "C:a.exe", ".hidden.exe", "a b.exe", "a\0.exe"] {
        assert!(!valid_file_name(bad), "{bad:?}");
    }
}

#[test]
fn end_to_end_local_feed_check_download_verify() {
    let key = test_key(7);
    let data: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
    let feed_dir = feed(&key, "0.2.0", &data);
    let u = updater(&key, Feed::Dir(feed_dir.path().to_path_buf()));

    assert!(u.check("0.2.0").unwrap().is_none());
    let rel = u.check("0.1.0").unwrap().expect("newer release");
    assert_eq!(rel.version, "0.2.0");

    let out = tempfile::tempdir().unwrap();
    let mut last = (0, 0);
    let path = download_to(&rel, out.path(), |d, t| last = (d, t), &AtomicBool::new(false)).unwrap();
    assert_eq!(last, (data.len() as u64, data.len() as u64));
    assert_eq!(fs::read(&path).unwrap(), data);
    assert_eq!(path.file_name().unwrap(), "Unlisted-Setup-0.2.0-x64.exe");
    // No temp file left behind.
    assert_eq!(fs::read_dir(out.path()).unwrap().count(), 1);
}

#[test]
fn download_rejects_hash_and_size_mismatch_and_deletes() {
    let key = test_key(7);
    let data = vec![5u8; 100_000];
    let feed_dir = feed(&key, "0.2.0", &data);
    let u = updater(&key, Feed::Dir(feed_dir.path().to_path_buf()));
    let rel = u.check("0.1.0").unwrap().unwrap();
    let installer = feed_dir.path().join(&rel.file);
    let out = tempfile::tempdir().unwrap();

    // Same length, different content: hash mismatch.
    let mut bad = data.clone();
    bad[500] ^= 0xff;
    fs::write(&installer, &bad).unwrap();
    let r = download_to(&rel, out.path(), |_, _| {}, &AtomicBool::new(false));
    assert!(matches!(r, Err(UpdateError::HashMismatch)), "{r:?}");
    assert_eq!(fs::read_dir(out.path()).unwrap().count(), 0, "mismatching file must be deleted");

    // Truncated and extended: size mismatch.
    fs::write(&installer, &data[..99_999]).unwrap();
    assert!(matches!(download_to(&rel, out.path(), |_, _| {}, &AtomicBool::new(false)), Err(UpdateError::SizeMismatch)));
    fs::write(&installer, [data.as_slice(), b"x"].concat()).unwrap();
    assert!(matches!(download_to(&rel, out.path(), |_, _| {}, &AtomicBool::new(false)), Err(UpdateError::SizeMismatch)));
    assert_eq!(fs::read_dir(out.path()).unwrap().count(), 0);

    // Intact again: succeeds.
    fs::write(&installer, &data).unwrap();
    assert!(download_to(&rel, out.path(), |_, _| {}, &AtomicBool::new(false)).is_ok());
}

#[test]
fn download_cancel_leaves_nothing() {
    let key = test_key(7);
    let data = vec![1u8; 400_000];
    let feed_dir = feed(&key, "0.2.0", &data);
    let rel = updater(&key, Feed::Dir(feed_dir.path().to_path_buf())).check("0.1.0").unwrap().unwrap();
    let out = tempfile::tempdir().unwrap();
    let cancel = AtomicBool::new(false);
    let r = download_to(&rel, out.path(), |d, _| if d > 100_000 { cancel.store(true, Ordering::Relaxed) }, &cancel);
    assert!(matches!(r, Err(UpdateError::Cancelled)));
    assert_eq!(fs::read_dir(out.path()).unwrap().count(), 0);
}

#[test]
fn download_prunes_older_installers() {
    let key = test_key(7);
    let feed_dir = feed(&key, "0.2.0", b"new installer");
    let rel = updater(&key, Feed::Dir(feed_dir.path().to_path_buf())).check("0.1.0").unwrap().unwrap();
    let out = tempfile::tempdir().unwrap();
    fs::write(out.path().join("VEIL-Setup-0.1.5-x64.exe"), b"old").unwrap();
    fs::write(out.path().join("stale.part"), b"old").unwrap();
    fs::write(out.path().join("notes.txt"), b"keep").unwrap();
    download_to(&rel, out.path(), |_, _| {}, &AtomicBool::new(false)).unwrap();
    let mut names: Vec<_> = fs::read_dir(out.path()).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    assert_eq!(names, ["Unlisted-Setup-0.2.0-x64.exe", "notes.txt"]);
}

/// Serves `files` (path -> bytes) over HTTP on a loopback port until the process ends.
fn serve(files: Vec<(String, Vec<u8>)>) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut s) = stream else { continue };
            let files = files.clone();
            std::thread::spawn(move || {
                let mut req = Vec::new();
                let mut b = [0u8; 1024];
                while !req.windows(4).any(|w| w == b"\r\n\r\n") {
                    match s.read(&mut b) {
                        Ok(0) | Err(_) => return,
                        Ok(n) => req.extend_from_slice(&b[..n]),
                    }
                }
                let head = String::from_utf8_lossy(&req).to_string();
                let path = head.split_whitespace().nth(1).unwrap_or("/").to_string();
                let ua_ok = head.lines().any(|l| l.eq_ignore_ascii_case("user-agent: Unlisted-Updater"));
                let cookie = head.lines().any(|l| l.to_ascii_lowercase().starts_with("cookie:"));
                match files.iter().find(|(p, _)| *p == path) {
                    Some((_, body)) if ua_ok && !cookie => {
                        let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                        let _ = s.write_all(body);
                    }
                    _ => {
                        let _ = write!(s, "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                    }
                }
            });
        }
    });
    port
}

#[cfg(windows)]
#[test]
fn end_to_end_over_http_via_winhttp() {
    let key = test_key(9);
    let data: Vec<u8> = (0..2_000_000u32).map(|i| (i.wrapping_mul(2654435761) >> 24) as u8).collect();
    let file = "Unlisted-Setup-0.3.0-x64.exe";
    let m = manifest_json("0.3.0", file, &data);
    let sig = key.sign(m.as_bytes()).to_bytes().to_vec();
    let port = serve(vec![
        ("/feed/veil-update.json".into(), m.into_bytes()),
        ("/feed/veil-update.json.sig".into(), sig),
        (format!("/feed/{file}"), data.clone()),
    ]);
    let base = Url::parse(&format!("http://127.0.0.1:{port}/feed")).unwrap();
    let u = updater(&key, Feed::Base(base));
    let rel = u.check("0.1.0").unwrap().expect("newer");
    assert_eq!(rel.version, "0.3.0");
    let out = tempfile::tempdir().unwrap();
    let path = download_to(&rel, out.path(), |_, _| {}, &AtomicBool::new(false)).unwrap();
    assert_eq!(fs::read(path).unwrap(), data);

    // A server that signs with a different key is rejected.
    let wrong = updater(&test_key(10), Feed::Base(Url::parse(&format!("http://127.0.0.1:{port}/feed")).unwrap()));
    assert!(matches!(wrong.check("0.1.0"), Err(UpdateError::BadSignature)));
    // Missing files surface as an HTTP error, not a panic.
    let missing = updater(&key, Feed::Base(Url::parse(&format!("http://127.0.0.1:{port}/nothing")).unwrap()));
    assert!(matches!(missing.check("0.1.0"), Err(UpdateError::Http(404))));
}

#[test]
fn apply_requires_existing_file() {
    assert!(apply(Path::new(r"C:\definitely\not\here\setup.exe")).is_err());
}
