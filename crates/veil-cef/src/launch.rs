//! Addresses handed to VEIL on a command line (D-020): the launch of the first instance and
//! a second launch relayed by CEF's process singleton. Pure functions, no CEF objects.
//!
//! A command line is untrusted input (any web page can start `Unlisted.exe <link>` through the
//! http handler registration). Only addresses that are safe to open in a tab get through:
//! http, https, file and the allowlisted `unlisted://` (and old `veil://`) routes. Everything else (switches,
//! `javascript:`, `data:`, other schemes, plain words that would become a search) is dropped.

use std::path::{Path, PathBuf};

use veil_core::{omnibox, routes::Route};

/// Most addresses taken from one command line.
pub const MAX_LAUNCH_URLS: usize = 32;
/// Longest address accepted, in bytes.
const MAX_URL_LEN: usize = 8192;
/// Switch after which the rest of the command line is one address (`%1` of the ProgID).
pub const SINGLE_ARGUMENT: &str = "--single-argument";

/// Splits a Windows command line into arguments with the MSVC runtime rules (program name
/// first, no escape processing inside it; `2n` backslashes + quote = `n` backslashes and a
/// quote toggle, `2n+1` = `n` backslashes and a literal quote).
pub fn split_command_line(line: &str) -> Vec<String> {
    let c: Vec<char> = line.chars().collect();
    let n = c.len();
    let mut i = 0;
    let mut out = Vec::new();
    let skip_ws = |i: &mut usize| {
        while *i < n && matches!(c[*i], ' ' | '\t') {
            *i += 1;
        }
    };
    skip_ws(&mut i);
    if i < n {
        let mut prog = String::new();
        if c[i] == '"' {
            i += 1;
            while i < n && c[i] != '"' {
                prog.push(c[i]);
                i += 1;
            }
            i = (i + 1).min(n);
        } else {
            while i < n && !matches!(c[i], ' ' | '\t') {
                prog.push(c[i]);
                i += 1;
            }
        }
        out.push(prog);
    }
    loop {
        skip_ws(&mut i);
        if i >= n {
            break;
        }
        let mut cur = String::new();
        let mut quoted = false;
        while i < n {
            match c[i] {
                '\\' => {
                    let mut k = 0;
                    while i < n && c[i] == '\\' {
                        k += 1;
                        i += 1;
                    }
                    if i < n && c[i] == '"' {
                        cur.extend(std::iter::repeat_n('\\', k / 2));
                        if k % 2 == 1 {
                            cur.push('"');
                            i += 1;
                        }
                    } else {
                        cur.extend(std::iter::repeat_n('\\', k));
                    }
                }
                '"' => {
                    if quoted && i + 1 < n && c[i + 1] == '"' {
                        cur.push('"');
                        i += 2;
                    } else {
                        quoted = !quoted;
                        i += 1;
                    }
                }
                ' ' | '\t' if !quoted => break,
                ch => {
                    cur.push(ch);
                    i += 1;
                }
            }
        }
        out.push(cur);
    }
    out
}

/// Validated addresses of `args` (`args[0]` is the program and is skipped). `cwd` resolves
/// relative file paths (the working directory of the launching process).
pub fn urls_from_args<S: AsRef<str>>(args: &[S], cwd: Option<&Path>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut push = |candidate: &str| {
        if out.len() < MAX_LAUNCH_URLS
            && let Some(u) = validate(candidate, cwd)
            && !out.contains(&u)
        {
            out.push(u);
        }
    };
    let mut it = args.iter().skip(1).map(AsRef::as_ref);
    while let Some(a) = it.next() {
        if a.eq_ignore_ascii_case(SINGLE_ARGUMENT) {
            // Everything after it is a single address, whatever it contains.
            // (A relayed command line comes back from CEF with a `--` terminator before its
            // loose arguments: drop that one token.)
            let rest: Vec<&str> = it.by_ref().skip_while(|t| *t == "--").collect();
            push(&rest.join(" "));
            break;
        }
        if a == "--" {
            continue; // end-of-switches marker; the arguments after it are still addresses
        }
        if a.starts_with('-') {
            continue; // a switch (or a switch value of the form --x=y)
        }
        push(a);
    }
    out
}

/// One command-line token to an address that is safe to open, or `None`.
pub fn validate(raw: &str, cwd: Option<&Path>) -> Option<String> {
    let mut s = raw.trim();
    if s.len() >= 2 && s.starts_with('"') && s.ends_with('"') {
        s = s[1..s.len() - 1].trim();
    }
    if s.is_empty() || s.len() > MAX_URL_LEN || s.starts_with('-') || s.chars().any(char::is_control) {
        return None;
    }
    if let Some(route) = Route::parse(s) {
        return (!matches!(route, Route::NotFound(_))).then(|| route.url());
    }
    if let Some(url) = file_url(s, cwd) {
        return Some(url);
    }
    let engine = omnibox::builtin_engines().into_iter().next()?;
    match omnibox::resolve(s, &engine)? {
        omnibox::Resolved::Navigate(u) => {
            let scheme = u.split(':').next().unwrap_or("").to_ascii_lowercase();
            matches!(scheme.as_str(), "http" | "https" | "file").then_some(u)
        }
        // Plain words would become a search: a launch must never send text to a search engine.
        omnibox::Resolved::Search(_) => None,
    }
}

/// A local path (absolute, or relative to `cwd` and existing) as a `file://` URL.
fn file_url(s: &str, cwd: Option<&Path>) -> Option<String> {
    if s.contains("://") {
        return None; // an address, not a path
    }
    let p = Path::new(s);
    let abs: PathBuf = if p.is_absolute() {
        p.to_path_buf()
    } else {
        let base = cwd.map(Path::to_path_buf).or_else(|| std::env::current_dir().ok())?;
        let joined = base.join(p);
        if !joined.exists() {
            return None;
        }
        joined
    };
    url::Url::from_file_path(&abs).ok().map(String::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(args: &[&str]) -> Vec<String> {
        let mut v = vec!["Unlisted.exe"];
        v.extend_from_slice(args);
        urls_from_args(&v, Some(Path::new(r"C:\nonexistent-cwd")))
    }

    #[test]
    fn splits_like_the_c_runtime() {
        assert_eq!(split_command_line(r#""C:\a b\Unlisted.exe" --x "u v" w"#), vec![r"C:\a b\Unlisted.exe", "--x", "u v", "w"]);
        assert_eq!(split_command_line(r"Unlisted.exe  a   b"), vec!["Unlisted.exe", "a", "b"]);
        assert_eq!(split_command_line(r#"v.exe "a\"b" c\\d "e\\" f"#), vec!["v.exe", "a\"b", r"c\\d", r"e\", "f"]);
        assert_eq!(split_command_line(r#"v.exe --single-argument https://x.y/a b"#), vec!["v.exe", "--single-argument", "https://x.y/a", "b"]);
        assert!(split_command_line("   ").is_empty());
        assert_eq!(split_command_line(r#"v.exe """#), vec!["v.exe", ""]);
    }

    #[test]
    fn plain_urls() {
        assert_eq!(run(&["https://example.com/a?b=c"]), vec!["https://example.com/a?b=c"]);
        assert_eq!(run(&["http://example.com"]), vec!["http://example.com/"]);
        assert_eq!(run(&["https://a.example", "https://b.example"]).len(), 2);
    }

    #[test]
    fn bare_hostnames() {
        let got = run(&["example.com"]);
        assert!(got.len() == 1 && got[0].contains("://example.com"), "{got:?}");
        assert_eq!(run(&["localhost:3000"]), vec!["http://localhost:3000/"]);
        assert_eq!(run(&["localhost:8080/x"]).len(), 1);
    }

    #[test]
    fn no_program_only() {
        assert!(urls_from_args::<&str>(&[], None).is_empty());
        assert!(run(&[]).is_empty());
        // The program name is never an address.
        assert!(urls_from_args(&["https://example.com"], None).is_empty());
    }

    #[test]
    fn switches_ignored() {
        assert_eq!(run(&["--foo", "--bar=baz", "-x", "https://example.com"]), vec!["https://example.com/"]);
        assert!(run(&["--user-data-dir=C:\\x", "--new-window"]).is_empty());
    }

    #[test]
    fn dangerous_schemes_dropped() {
        for bad in [
            "javascript:alert(1)",
            "JavaScript:alert(1)",
            "data:text/html,<script>alert(1)</script>",
            "vbscript:msgbox(1)",
            "blob:https://example.com/x",
            "ftp://example.com/x",
            "ms-settings:defaultapps",
            "chrome://settings",
            "about:blank",
            "view-source:https://example.com",
            "ws://example.com",
            "\\\\evil\\share\\x\\..\\..",
        ] {
            let got = run(&[bad]);
            assert!(
                got.iter().all(|u| u.starts_with("http://") || u.starts_with("https://") || u.starts_with("file://")),
                "{bad} gave {got:?}"
            );
            assert!(!bad.to_ascii_lowercase().starts_with("javascript") || got.is_empty(), "{bad}");
            assert!(!bad.starts_with("data:") || got.is_empty(), "{bad}");
        }
        assert!(run(&["javascript:alert(1)"]).is_empty());
        assert!(run(&["data:text/html,hello"]).is_empty());
        assert!(run(&["vbscript:msgbox(1)"]).is_empty());
        assert!(run(&["ftp://example.com"]).is_empty());
        assert!(run(&["chrome://settings"]).is_empty());
        assert!(run(&["view-source:https://example.com"]).is_empty());
    }

    #[test]
    fn plain_words_are_not_searched() {
        assert!(run(&["hello"]).is_empty());
        assert!(run(&["two", "words"]).is_empty());
    }

    #[test]
    fn veil_routes() {
        assert_eq!(run(&["unlisted://settings"]), vec!["unlisted://settings"]);
        assert_eq!(run(&["veil://settings"]), vec!["unlisted://settings"], "old scheme");
        assert_eq!(run(&["UNLISTED://history"]), vec!["unlisted://history"]);
        assert!(run(&["unlisted://nonsense"]).is_empty());
    }

    #[test]
    fn file_paths() {
        assert_eq!(run(&[r"C:\Users\me\page one.html"]), vec!["file:///C:/Users/me/page%20one.html"]);
        assert_eq!(run(&["file:///C:/x/y.html"]), vec!["file:///C:/x/y.html"]);
        assert!(run(&["relative-missing.html"]).len() <= 1); // host-like at most, never a file
        assert!(!run(&["relative-missing.html"]).iter().any(|u| u.starts_with("file:")));
    }

    #[test]
    fn relative_existing_file_uses_cwd() {
        let dir = std::env::temp_dir().join(format!("veil-launch-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("page.html"), "x").unwrap();
        let got = urls_from_args(&["Unlisted.exe", "page.html"], Some(&dir));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(got.len(), 1);
        assert!(got[0].starts_with("file:///") && got[0].ends_with("/page.html"), "{got:?}");
    }

    #[test]
    fn single_argument_is_one_address_and_cannot_inject_switches() {
        // A link containing spaces and what looks like switches stays ONE address (the
        // text is percent-encoded into the path); nothing is ever read as a switch.
        let got = run(&["--single-argument", "https://example.com/a", "--no-sandbox", "--x"]);
        assert_eq!(got.len(), 1, "{got:?}");
        assert!(got[0].starts_with("https://example.com/a") && !got[0].contains(' '), "{got:?}");
        // The address itself is taken whole, switches before it are ignored.
        assert_eq!(run(&["--foo", "--single-argument", "https://example.com/a%20b"]), vec!["https://example.com/a%20b"]);
        // Nothing after --single-argument is parsed as a second address.
        let got = run(&["--single-argument", "https://a.example/", "https://b.example/"]);
        assert!(got.len() <= 1, "{got:?}");
        // The form CEF relays: switches, a `--` terminator, then the loose arguments.
        let relayed = split_command_line(r#""C:\v\Unlisted.exe" --single-argument -- https://example.org/second one"#);
        assert_eq!(urls_from_args(&relayed, None), vec!["https://example.org/second%20one"]);
        let relayed = split_command_line(r#""C:\v\Unlisted.exe" -- https://example.org/a https://example.org/b"#);
        assert_eq!(urls_from_args(&relayed, None).len(), 2);
        // A leading dash after it is still a switch, not an address.
        assert!(run(&["--single-argument", "--no-sandbox"]).is_empty());
        assert!(run(&["--SINGLE-ARGUMENT", "-x"]).is_empty());
    }

    #[test]
    fn quotes_control_chars_and_length() {
        assert_eq!(run(&["\"https://example.com\""]), vec!["https://example.com/"]);
        assert!(run(&["https://example.com/\nX"]).is_empty());
        assert!(run(&["https://example.com/\0"]).is_empty());
        let long = format!("https://example.com/{}", "a".repeat(9000));
        assert!(run(&[&long]).is_empty());
    }

    #[test]
    fn dedup_and_cap() {
        assert_eq!(run(&["https://a.example", "https://a.example/"]).len(), 1);
        let many: Vec<String> = (0..100).map(|i| format!("https://h{i}.example/")).collect();
        let refs: Vec<&str> = many.iter().map(String::as_str).collect();
        assert_eq!(run(&refs).len(), MAX_LAUNCH_URLS);
    }
}
