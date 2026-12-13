//! "Forget me when I close this site" (D-034).
//!
//! The sites in `privacy.shields.forget_sites` lose their cookies and site storage when their
//! last tab in a normal window closes or navigates elsewhere: every tab change schedules a sweep
//! that compares the sites open now with the ones open at the last sweep and sends
//! `EngineCommand::ForgetSite` for each one that is gone. The first sweep (a few seconds after
//! start, once the restored windows exist) forgets every listed site that is not open, which
//! covers sites left open when VEIL quit without restoring them. Private windows are skipped:
//! their data is discarded with them anyway.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use gpui::App;
use veil_engine::{EngineCommand, StorageContext};

use crate::app::AppState;

/// Delay of a sweep after a change, and of the first sweep after start.
const SWEEP_DELAY: Duration = Duration::from_millis(400);
const FIRST_SWEEP: Duration = Duration::from_secs(3);

thread_local! {
    static PENDING: Cell<bool> = const { Cell::new(false) };
    /// Forget entries open at the last sweep, with the origins (`scheme://host[:port]`) seen
    /// open for each since it opened; `None` before the first sweep.
    static OPEN: RefCell<Option<Open>> = const { RefCell::new(None) };
}

type Open = BTreeMap<String, BTreeSet<String>>;

/// `scheme://host[:port]` of an http(s) URL.
fn origin_of(url: &str) -> Option<String> {
    let (scheme, rest) = url.split_once("://")?;
    let authority = rest.split(['/', '?', '#']).next()?;
    let authority = authority.rsplit('@').next()?;
    (matches!(scheme, "http" | "https") && !authority.is_empty()).then(|| format!("{scheme}://{}", authority.to_ascii_lowercase()))
}

/// Schedules a sweep (coalesced). Called on every tab and window change.
pub(crate) fn schedule(cx: &mut App) {
    if PENDING.get() || cx.global::<AppState>().settings.privacy.shields.forget_sites.is_empty() && OPEN.with_borrow(Option::is_some) {
        return;
    }
    PENDING.set(true);
    let delay = if OPEN.with_borrow(Option::is_none) { FIRST_SWEEP } else { SWEEP_DELAY };
    cx.spawn(async move |cx| {
        cx.background_executor().timer(delay).await;
        let _ = cx.update(|cx| {
            PENDING.set(false);
            sweep(cx);
        });
    })
    .detach();
}

/// The forget entries that cover `host`.
fn entries_for<'a>(forget: &'a [String], host: &str) -> impl Iterator<Item = &'a String> {
    let host = host.to_ascii_lowercase();
    forget.iter().filter(move |e| host == **e || host.ends_with(&format!(".{e}")))
}

/// The entries that were open and no longer are (`before == None`: every entry not open now).
fn gone(forget: &[String], before: Option<&Open>, now: &Open) -> Vec<String> {
    let was: Vec<&String> = match before {
        Some(b) => b.keys().collect(),
        None => forget.iter().collect(),
    };
    was.into_iter().filter(|e| forget.contains(e) && !now.contains_key(*e)).cloned().collect()
}

fn sweep(cx: &mut App) {
    let state = cx.global::<AppState>();
    if state.quitting || state.windows.is_empty() {
        // Quitting: the tabs come back with the session or the next start forgets them.
        return;
    }
    let forget = state.settings.privacy.shields.forget_sites.clone();
    let profile = state.profile.clone();
    let windows = state.windows.clone();
    let mut now = Open::new();
    for w in &windows {
        let Ok(bw) = w.read(cx) else { continue };
        if bw.is_private() {
            continue;
        }
        for tab in bw.tab_model().tabs() {
            if !(tab.url.starts_with("https://") || tab.url.starts_with("http://")) {
                continue;
            }
            let (Some(host), Some(origin)) = (crate::site_info::host_of(&tab.url), origin_of(&tab.url)) else { continue };
            for e in entries_for(&forget, &host) {
                now.entry(e.clone()).or_default().insert(origin.clone());
            }
        }
    }
    let (gone, before) = OPEN.with_borrow_mut(|open| {
        let gone = gone(&forget, open.as_ref(), &now);
        let mut before = open.take().unwrap_or_default();
        // Origins seen earlier stay with a site that is still open.
        for (e, origins) in &mut now {
            if let Some(old) = before.get(e) {
                origins.extend(old.iter().cloned());
            }
        }
        let keep = now.clone();
        before.retain(|e, _| gone.contains(e));
        *open = Some(keep);
        (gone, before)
    });
    for host in gone {
        tracing::info!("forgetting a closed site");
        let origins: Vec<String> = before.get(&host).map(|o| o.iter().cloned().collect()).unwrap_or_default();
        cx.global::<AppState>().engine.send(EngineCommand::ForgetSite { storage: StorageContext::Profile(profile.clone()), host, origins });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(v: &[&str]) -> Open {
        v.iter().map(|s| ((*s).to_owned(), BTreeSet::new())).collect()
    }

    #[test]
    fn origins_of_tabs() {
        assert_eq!(origin_of("http://Forget.localhost:8080/a?b").as_deref(), Some("http://forget.localhost:8080"));
        assert_eq!(origin_of("https://u@example.com/").as_deref(), Some("https://example.com"));
        assert_eq!(origin_of("unlisted://settings"), None);
    }

    #[test]
    fn entries_cover_subdomains() {
        let f = vec!["example.com".to_owned(), "other.org".to_owned()];
        assert_eq!(entries_for(&f, "www.Example.com").collect::<Vec<_>>(), ["example.com"]);
        assert_eq!(entries_for(&f, "notexample.com").count(), 0);
    }

    #[test]
    fn closed_sites_are_forgotten_once() {
        let f = vec!["a.com".to_owned(), "b.com".to_owned(), "c.com".to_owned()];
        // First sweep: every entry that is not open.
        assert_eq!(gone(&f, None, &set(&["a.com"])), ["b.com", "c.com"]);
        // Then only the ones that were open and closed.
        assert_eq!(gone(&f, Some(&set(&["a.com"])), &set(&[])), ["a.com"]);
        assert!(gone(&f, Some(&set(&[])), &set(&[])).is_empty());
        // An entry removed from the list meanwhile is not forgotten.
        assert!(gone(&["b.com".to_owned()], Some(&set(&["a.com"])), &set(&[])).is_empty());
    }
}
