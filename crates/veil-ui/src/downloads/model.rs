//! Pure download logic: file name sanitisation, unique targets, dangerous types
//! and progress text. No GPUI or Win32 types.

use std::path::{Path, PathBuf};

const MAX_NAME_CHARS: usize = 200;

/// Extensions that can run code when opened. They still download, but are
/// flagged and never offered an "Open" action.
const DANGEROUS_EXTENSIONS: &[&str] = &[
    "exe", "msi", "bat", "cmd", "ps1", "vbs", "js", "jse", "wsf", "scr", "lnk", "hta", "cpl", "msc", "jar", "com",
    "pif", "reg", "dll",
];

pub(crate) const DANGEROUS_NOTE: &str = "Executable file \u{2014} open only if you trust the source";

fn is_reserved_device(stem: &str) -> bool {
    let s = stem.to_ascii_uppercase();
    matches!(s.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ((s.starts_with("COM") || s.starts_with("LPT"))
            && s.len() == 4
            && s.as_bytes()[3].is_ascii_digit()
            && s.as_bytes()[3] != b'0')
}

/// A safe single file name from a server-suggested one: no directories, no
/// control or reserved characters, no reserved Windows device names, no trailing
/// dots/spaces, at most 200 characters; never empty.
pub(crate) fn sanitize_file_name(suggested: &str) -> String {
    // Only the last path component counts (handles both separators and `..\..\x`).
    let last = suggested.rsplit(['/', '\\']).next().unwrap_or("");
    let cleaned: String = last
        .chars()
        .filter(|c| !c.is_control() && !matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*'))
        .collect();
    let mut name = cleaned.trim_start().trim_end_matches(['.', ' ']).to_owned();
    if name.is_empty() {
        return "download".into();
    }
    // Reserved device names are reserved with any extension ("con.txt").
    let stem = name.split('.').next().unwrap_or("");
    if is_reserved_device(stem.trim_end()) {
        name.insert(0, '_');
    }
    if name.chars().count() > MAX_NAME_CHARS {
        let (stem, ext) = split_ext(&name);
        let ext: String = ext.chars().take(16).collect();
        let room = MAX_NAME_CHARS.saturating_sub(ext.chars().count());
        let head: String = stem.chars().take(room).collect();
        name = format!("{}{ext}", head.trim_end_matches(['.', ' ']));
    }
    name
}

/// (stem, ".ext") split at the last dot; a leading dot is part of the stem.
fn split_ext(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(i) if i > 0 => name.split_at(i),
        _ => (name, ""),
    }
}

/// `dir/name`, or `dir/stem (n).ext` for the first n >= 1 where `taken` is false.
pub(crate) fn unique_path(dir: &Path, name: &str, taken: impl Fn(&Path) -> bool) -> PathBuf {
    let first = dir.join(name);
    if !taken(&first) {
        return first;
    }
    let (stem, ext) = split_ext(name);
    (1..)
        .map(|n| dir.join(format!("{stem} ({n}){ext}")))
        .find(|p| !taken(p))
        .expect("an unused suffix exists")
}

/// Whether the file name has an executable-type extension.
pub(crate) fn is_dangerous(file_name: &str) -> bool {
    // Windows treats ".exe" (a leading dot only) as an extension too.
    let Some((_, ext)) = file_name.trim_end().rsplit_once('.') else { return false };
    DANGEROUS_EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str())
}

pub(crate) fn format_bytes(b: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = b as f64;
    let mut u = 0;
    while v >= 1024.0 && u < UNITS.len() - 1 {
        v /= 1024.0;
        u += 1;
    }
    if u == 0 { format!("{b} B") } else if v >= 100.0 { format!("{v:.0} {}", UNITS[u]) } else { format!("{v:.1} {}", UNITS[u]) }
}

pub(crate) fn format_eta(secs: u64) -> String {
    match secs {
        0..=59 => format!("{secs} s left"),
        60..=3599 => format!("{} min left", secs.div_ceil(60)),
        _ => format!("{} h {} min left", secs / 3600, secs % 3600 / 60),
    }
}

/// Fraction 0..=1 when the total is known and non-zero.
pub(crate) fn fraction(received: u64, total: Option<u64>) -> Option<f32> {
    total.filter(|t| *t > 0).map(|t| (received as f64 / t as f64).clamp(0.0, 1.0) as f32)
}

/// "12 MB of 40 MB · 1.2 MB/s · 23 s left" for an active download.
pub(crate) fn progress_text(received: u64, total: Option<u64>, bytes_per_sec: u64) -> String {
    let mut parts = vec![match total {
        Some(t) => format!("{} of {}", format_bytes(received), format_bytes(t)),
        None => format_bytes(received),
    }];
    if bytes_per_sec > 0 {
        parts.push(format!("{}/s", format_bytes(bytes_per_sec)));
        if let Some(t) = total.filter(|t| *t > received) {
            parts.push(format_eta((t - received).div_ceil(bytes_per_sec)));
        }
    }
    parts.join(" \u{00B7} ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizes_traversal_and_separators() {
        assert_eq!(sanitize_file_name("..\\..\\evil.exe"), "evil.exe");
        assert_eq!(sanitize_file_name("../../etc/passwd"), "passwd");
        assert_eq!(sanitize_file_name("C:\\Windows\\System32\\x.dll"), "x.dll");
        assert_eq!(sanitize_file_name("a/b\\c.txt"), "c.txt");
        assert_eq!(sanitize_file_name("dir/"), "download");
        assert_eq!(sanitize_file_name(".."), "download");
        assert_eq!(sanitize_file_name("."), "download");
    }

    #[test]
    fn sanitizes_characters() {
        assert_eq!(sanitize_file_name("a<b>c:d\"e|f?g*h.txt"), "abcdefgh.txt");
        assert_eq!(sanitize_file_name("tab\tnew\nline\u{7}.txt"), "tabnewline.txt");
        assert_eq!(sanitize_file_name("  report.pdf. . "), "report.pdf");
        assert_eq!(sanitize_file_name("name..."), "name");
        assert_eq!(sanitize_file_name(""), "download");
        assert_eq!(sanitize_file_name("???"), "download");
        assert_eq!(sanitize_file_name("Zażółć gęślą.txt"), "Zażółć gęślą.txt");
    }

    #[test]
    fn reserved_names() {
        for n in ["CON", "con.txt", "Prn", "AUX.tar.gz", "nul", "COM1", "com9.bin", "LPT1", "lpt9.x"] {
            assert!(sanitize_file_name(n).starts_with('_'), "{n}");
        }
        for n in ["COM0", "COM10", "LPT0", "console.txt", "conn", "com.txt", "auxiliary"] {
            assert_eq!(sanitize_file_name(n), n, "{n}");
        }
        assert_eq!(sanitize_file_name("..\\CON"), "_CON");
    }

    #[test]
    fn length_limit_keeps_extension() {
        let long = format!("{}.pdf", "a".repeat(300));
        let s = sanitize_file_name(&long);
        assert_eq!(s.chars().count(), 200);
        assert!(s.ends_with(".pdf"));
        let no_ext = "b".repeat(500);
        assert_eq!(sanitize_file_name(&no_ext).chars().count(), 200);
        // A huge "extension" cannot defeat the limit.
        let weird = format!("x.{}", "z".repeat(400));
        assert!(sanitize_file_name(&weird).chars().count() <= 200);
    }

    #[test]
    fn unique_targets() {
        let dir = Path::new("D:\\dl");
        let none = |_: &Path| false;
        assert_eq!(unique_path(dir, "a.txt", none), dir.join("a.txt"));
        let taken = [dir.join("a.txt"), dir.join("a (1).txt")];
        let t = |p: &Path| taken.iter().any(|x| x == p);
        assert_eq!(unique_path(dir, "a.txt", t), dir.join("a (2).txt"));
        let taken2 = [dir.join("noext")];
        let t2 = |p: &Path| taken2.iter().any(|x| x == p);
        assert_eq!(unique_path(dir, "noext", t2), dir.join("noext (1)"));
        let taken3 = [dir.join(".hidden")];
        let t3 = |p: &Path| taken3.iter().any(|x| x == p);
        assert_eq!(unique_path(dir, ".hidden", t3), dir.join(".hidden (1)"));
        let taken4 = [dir.join("a.tar.gz")];
        let t4 = |p: &Path| taken4.iter().any(|x| x == p);
        assert_eq!(unique_path(dir, "a.tar.gz", t4), dir.join("a.tar (1).gz"));
    }

    #[test]
    fn dangerous_types() {
        for n in [
            "setup.exe", "A.MSI", "x.bat", "x.cmd", "x.ps1", "x.vbs", "x.js", "x.jse", "x.wsf", "x.scr", "x.lnk",
            "x.hta", "x.cpl", "x.msc", "x.jar", "x.com", "x.pif", "x.reg", "x.dll", "invoice.pdf.exe", ".exe",
        ] {
            assert!(is_dangerous(n), "{n}");
        }
        for n in ["a.txt", "photo.jpg", "exe", "archive.zip", "x.exe.txt", "readme"] {
            assert!(!is_dangerous(n), "{n}");
        }
    }

    #[test]
    fn progress_formatting() {
        assert_eq!(format_bytes(0), "0 B");
        assert_eq!(format_bytes(1536), "1.5 KB");
        assert_eq!(format_bytes(40 * 1024 * 1024), "40.0 MB");
        assert_eq!(fraction(50, Some(200)), Some(0.25));
        assert_eq!(fraction(5, Some(0)), None);
        assert_eq!(fraction(5, None), None);
        assert_eq!(fraction(500, Some(200)), Some(1.0));
        assert_eq!(progress_text(1024, None, 0), "1.0 KB");
        let t = progress_text(1024 * 1024, Some(3 * 1024 * 1024), 1024 * 1024);
        assert_eq!(t, "1.0 MB of 3.0 MB \u{00B7} 1.0 MB/s \u{00B7} 2 s left");
        assert_eq!(format_eta(61), "2 min left");
        assert_eq!(format_eta(3700), "1 h 1 min left");
    }
}
