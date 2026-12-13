use super::*;

fn p(s: &str) -> Result<Vec<String>, SuggestError> {
    parse(s.as_bytes(), MAX_SUGGESTIONS)
}

#[test]
fn parses_opensearch_shapes() {
    assert_eq!(p(r#"["rust",["rustdesk","rust lang"]]"#).unwrap(), ["rustdesk", "rust lang"]);
    // Google appends metadata arrays/objects.
    assert_eq!(p(r#"["r",["a","b"],[],{"google:suggestsubtypes":[[1],[2]]}]"#).unwrap(), ["a", "b"]);
    // Bing escapes apostrophes.
    assert_eq!(p(r#"["x",["d\u0027abruzzo"]]"#).unwrap(), ["d'abruzzo"]);
    assert_eq!(p(r#"["x",[]]"#).unwrap(), Vec::<String>::new());
}

#[test]
fn rejects_malformed() {
    for bad in [
        "", "null", "{}", r#"{"a":1}"#, "[]", r#"["q"]"#, r#"["q",{}]"#, r#"["q",[1,2]]"#, r#"["q",["a",null]]"#, r#"[1,["a"]]"#,
        r#"["q",["a"]"#, "<html>", r#"["q",["a"]] trailing"#,
    ] {
        assert!(matches!(p(bad), Err(SuggestError::Malformed)), "{bad:?}");
    }
}

#[test]
fn cleans_and_caps() {
    let got = p(r#"["q",["  a  ","","A","b\u0000c","  ","b"]]"#).unwrap();
    assert_eq!(got, ["a", "b"]);
    let many: String = (0..40).map(|i| format!("\"s{i}\"")).collect::<Vec<_>>().join(",");
    assert_eq!(p(&format!(r#"["q",[{many}]]"#)).unwrap().len(), MAX_SUGGESTIONS);
    let long = "x".repeat(201);
    assert!(p(&format!(r#"["q",["{long}","ok"]]"#)).unwrap() == ["ok"]);
}

#[test]
fn body_cap_enforced() {
    let big = vec![b' '; MAX_BODY + 1];
    assert!(matches!(parse(&big, 8), Err(SuggestError::TooLarge)));
    let mut r: &[u8] = &big;
    assert!(matches!(read_capped(&mut r, Instant::now() + Duration::from_secs(5)), Err(SuggestError::TooLarge)));
    let ok = vec![b'x'; MAX_BODY];
    let mut r: &[u8] = &ok;
    assert_eq!(read_capped(&mut r, Instant::now() + Duration::from_secs(5)).unwrap().len(), MAX_BODY);
}

#[test]
fn read_deadline_enforced() {
    let mut r: &[u8] = b"abc";
    assert!(matches!(read_capped(&mut r, Instant::now() - Duration::from_millis(1)), Err(SuggestError::Timeout)));
}

#[test]
fn fetch_refuses_non_https() {
    for u in ["http://example.com/?q=a", "ftp://example.com", "file:///c:/x", "javascript:1", "not a url", "//example.com"] {
        assert!(matches!(fetch(u), Err(SuggestError::NotHttps)), "{u}");
    }
}

#[test]
fn eligibility_table() {
    for q in ["rust", "what is rust", "c++ templates", "weather tomorrow", "café au lait", "note: remember", "how to fix a.b c", "1.2.3", "über"] {
        assert!(eligible(q), "should send {q:?}");
    }
    for q in [
        "", "   ", "example.com", "https://example.com/a", "http://x", "localhost", "localhost:3000", "192.168.1.1", "[::1]:80",
        "unlisted://settings", "UNLISTED://history", "veil://settings", "unlisted:settings", "C:\\Users\\me\\x.txt", "c:/x", "\\\\server\\share", "/etc/passwd", "./a", "../a",
        "~/docs", "file:///C:/x", "javascript:alert(1)", "data:text/html,x", "about:blank", "about:config", "mailto:a@b.c", "user@example.com",
        "view-source:https://x.y", "a\\b", "rust.lang", "notes.txt", "foo.bar/baz", "tab\there",
    ] {
        assert!(!eligible(q), "must not send {q:?}");
    }
    assert!(!eligible(&"a".repeat(MAX_QUERY_CHARS + 1)));
    assert!(eligible(&"a".repeat(MAX_QUERY_CHARS)));
}

#[test]
fn debounce_only_latest_ticket_runs() {
    let t0 = Instant::now();
    let mut d = Debouncer::default();
    let a = d.input(t0);
    let b = d.input(t0 + Duration::from_millis(50));
    assert!(!d.is_current(a));
    assert!(d.is_current(b));
    // Not due until DEBOUNCE after the last edit.
    assert!(!d.due(b, t0 + Duration::from_millis(50) + DEBOUNCE - Duration::from_millis(1)));
    assert!(d.due(b, t0 + Duration::from_millis(50) + DEBOUNCE));
    // The superseded ticket is never due, however late.
    assert!(!d.due(a, t0 + Duration::from_secs(10)));
}

#[test]
fn cancel_invalidates_in_flight() {
    let t0 = Instant::now();
    let mut d = Debouncer::default();
    let a = d.input(t0);
    d.cancel();
    assert!(!d.is_current(a));
    assert!(!d.due(a, t0 + Duration::from_secs(1)));
    let b = d.input(t0 + Duration::from_secs(2));
    assert!(d.is_current(b) && !d.is_current(a));
}
