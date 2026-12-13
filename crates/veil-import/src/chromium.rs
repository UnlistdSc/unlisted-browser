//! Chromium-family `Bookmarks` (JSON) and `History` (SQLite).

use crate::{bookmark, is_http, visit, with_db_copy, ImportError, SourceProfile, HISTORY_CAP};
use veil_storage::{ImportedBookmark, ImportedVisit};

/// Microseconds between 1601-01-01 (WebKit epoch) and 1970-01-01, in milliseconds.
const WEBKIT_TO_UNIX_MS: i64 = 11_644_473_600_000;

pub(crate) fn webkit_us_to_unix_ms(us: i64) -> i64 {
    us / 1000 - WEBKIT_TO_UNIX_MS
}

pub(crate) fn bookmarks(p: &SourceProfile) -> Result<Vec<ImportedBookmark>, ImportError> {
    let path = p.path.join("Bookmarks");
    let bytes = std::fs::read(&path).map_err(|_| ImportError::Locked(p.browser.label()))?;
    let v: serde_json::Value = serde_json::from_slice(&bytes).map_err(|e| ImportError::Read(e.to_string()))?;
    let mut out = Vec::new();
    if let Some(roots) = v.get("roots").and_then(|r| r.as_object()) {
        for key in ["bookmark_bar", "other", "synced"] {
            if let Some(root) = roots.get(key) {
                walk_children(root, &mut Vec::new(), &mut out, 0);
            }
        }
    }
    Ok(out)
}

fn walk_children(node: &serde_json::Value, path: &mut Vec<String>, out: &mut Vec<ImportedBookmark>, depth: usize) {
    if depth > 64 {
        return;
    }
    let Some(children) = node.get("children").and_then(|c| c.as_array()) else { return };
    for c in children {
        let name = c.get("name").and_then(|n| n.as_str()).unwrap_or("");
        match c.get("type").and_then(|t| t.as_str()) {
            Some("url") => {
                if let Some(url) = c.get("url").and_then(|u| u.as_str()).filter(|u| is_http(u)) {
                    out.push(bookmark(path, name, url));
                }
            }
            Some("folder") => {
                path.push(name.to_string());
                walk_children(c, path, out, depth + 1);
                path.pop();
            }
            _ => {}
        }
    }
}

pub(crate) fn history(p: &SourceProfile) -> Result<Vec<ImportedVisit>, ImportError> {
    with_db_copy(&p.path.join("History"), p.browser, |conn| {
        let mut st = conn.prepare(
            "SELECT url, title, visit_count, last_visit_time FROM urls
             WHERE (url LIKE 'http://%' OR url LIKE 'https://%') AND last_visit_time > 0
             ORDER BY last_visit_time DESC LIMIT ?1",
        )?;
        let rows = st.query_map([HISTORY_CAP as i64], |r| {
            Ok(visit(r.get(0)?, r.get(1)?, webkit_us_to_unix_ms(r.get(3)?), r.get(2)?))
        })?;
        rows.collect()
    })
}
