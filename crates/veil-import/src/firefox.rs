//! Firefox `places.sqlite` (moz_places / moz_bookmarks).

use crate::{bookmark, is_http, visit, with_db_copy, ImportError, SourceProfile, HISTORY_CAP};
use std::collections::HashMap;
use veil_storage::{ImportedBookmark, ImportedVisit};

struct Row {
    id: i64,
    kind: i64,
    parent: i64,
    title: String,
    url: Option<String>,
    guid: String,
}

pub(crate) fn bookmarks(p: &SourceProfile) -> Result<Vec<ImportedBookmark>, ImportError> {
    let rows = with_db_copy(&p.path.join("places.sqlite"), p.browser, |conn| {
        let mut st = conn.prepare(
            "SELECT b.id, b.type, b.parent, COALESCE(b.title,''), pl.url, COALESCE(b.guid,'')
             FROM moz_bookmarks b LEFT JOIN moz_places pl ON pl.id = b.fk
             ORDER BY b.parent, b.position, b.id",
        )?;
        let v = st.query_map([], |r| {
            Ok(Row { id: r.get(0)?, kind: r.get(1)?, parent: r.get(2)?, title: r.get(3)?, url: r.get(4)?, guid: r.get(5)? })
        })?;
        v.collect::<rusqlite::Result<Vec<Row>>>()
    })?;
    let mut by_parent: HashMap<i64, Vec<&Row>> = HashMap::new();
    for r in &rows {
        by_parent.entry(r.parent).or_default().push(r);
    }
    let mut out = Vec::new();
    // Root container (guid root________) -> menu/toolbar/unfiled/mobile (tags skipped).
    let root_ids: Vec<i64> = rows.iter().filter(|r| r.guid == "root________").map(|r| r.id).collect();
    for rid in root_ids {
        for c in by_parent.get(&rid).into_iter().flatten() {
            if c.kind == 2 && c.guid != "tags________" {
                walk(c.id, &by_parent, &mut Vec::new(), &mut out, 0);
            }
        }
    }
    Ok(out)
}

fn walk(parent: i64, by_parent: &HashMap<i64, Vec<&Row>>, path: &mut Vec<String>, out: &mut Vec<ImportedBookmark>, depth: usize) {
    if depth > 64 {
        return;
    }
    for c in by_parent.get(&parent).into_iter().flatten() {
        match c.kind {
            1 => {
                if let Some(url) = c.url.as_deref().filter(|u| is_http(u)) {
                    out.push(bookmark(path, &c.title, url));
                }
            }
            2 => {
                path.push(c.title.clone());
                walk(c.id, by_parent, path, out, depth + 1);
                path.pop();
            }
            _ => {}
        }
    }
}

pub(crate) fn history(p: &SourceProfile) -> Result<Vec<ImportedVisit>, ImportError> {
    with_db_copy(&p.path.join("places.sqlite"), p.browser, |conn| {
        let mut st = conn.prepare(
            "SELECT url, title, visit_count, last_visit_date FROM moz_places
             WHERE hidden = 0 AND last_visit_date IS NOT NULL AND last_visit_date > 0
               AND (url LIKE 'http://%' OR url LIKE 'https://%')
             ORDER BY last_visit_date DESC LIMIT ?1",
        )?;
        let rows = st.query_map([HISTORY_CAP as i64], |r| {
            Ok(visit(r.get(0)?, r.get(1)?, r.get::<_, i64>(3)? / 1000, r.get(2)?))
        })?;
        rows.collect()
    })
}
