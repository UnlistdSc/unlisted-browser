//! `EngineCommand::ForgetSite` (D-034, "Forget me when I close this site"): deletes one site's
//! cookies and site storage in one request context. CEF UI thread only.
//!
//! * Cookies: every cookie whose domain is the site, one of its subdomains or one of its parent
//!   domains (cookies a parent domain set are sent to the site too). `visit_all_cookies` with
//!   `delete_cookie` set; nothing else in the store is touched.
//! * Site storage (localStorage, IndexedDB, Cache Storage, service workers, ...): DevTools
//!   `Storage.clearDataForOrigin` for `https://host`, `http://host`, their `www.` form and the
//!   origins the UI saw open (other ports, subdomains), run through any live view of the same
//!   context (the call acts on the context's storage partition, not on the view's page).
//!   Without a live view it is queued until the next view of the context is created ([`flush`]).

use std::cell::RefCell;

use cef::*;
use veil_engine::StorageContext;

thread_local! {
    /// Origins waiting for a live view of their context.
    static PENDING: RefCell<Vec<(StorageContext, String)>> = const { RefCell::new(Vec::new()) };
}

/// Whether a cookie set for `domain` belongs to `host` (same host, a subdomain or a parent).
fn related(domain: &str, host: &str) -> bool {
    let d = domain.trim_start_matches('.').to_ascii_lowercase();
    !d.is_empty() && (d == host || d.ends_with(&format!(".{host}")) || host.ends_with(&format!(".{d}")))
}

/// The origins whose storage is cleared for `host`: its default ones and those of `seen` that
/// belong to it (http(s) only, `scheme://host[:port]`).
fn origins(host: &str, seen: &[String]) -> Vec<String> {
    let mut hosts = vec![host.to_owned()];
    if !host.starts_with("www.") {
        hosts.push(format!("www.{host}"));
    }
    let mut out: Vec<String> = hosts.iter().flat_map(|h| [format!("https://{h}"), format!("http://{h}")]).collect();
    for o in seen {
        let Some((scheme, rest)) = o.split_once("://") else { continue };
        let h = rest.split(':').next().unwrap_or("").to_ascii_lowercase();
        let fits = matches!(scheme, "http" | "https") && !rest.contains(['/', '?', '#', '@']) && (h == host || h.ends_with(&format!(".{host}")));
        if fits && !out.contains(o) {
            out.push(o.clone());
        }
    }
    out
}

wrap_cookie_visitor! {
    struct ForgetCookies {
        host: String,
    }

    impl CookieVisitor {
        fn visit(
            &self,
            cookie: Option<&Cookie>,
            _count: ::std::os::raw::c_int,
            _total: ::std::os::raw::c_int,
            delete_cookie: Option<&mut ::std::os::raw::c_int>,
        ) -> ::std::os::raw::c_int {
            if let (Some(c), Some(del)) = (cookie, delete_cookie)
                && related(&c.domain.to_string(), &self.host)
            {
                *del = 1;
            }
            1
        }
    }
}

/// Starts deleting the site's data in `ctx`; `browsers` are the live views of that context.
pub(crate) fn run(ctx: &RequestContext, storage: &StorageContext, host: &str, seen: &[String], browsers: &[Browser]) {
    let host = host.trim().trim_end_matches('.').to_ascii_lowercase();
    if host.is_empty() {
        return;
    }
    match ctx.cookie_manager(None) {
        Some(cm) => {
            let mut visitor = ForgetCookies::new(host.clone());
            if cm.visit_all_cookies(Some(&mut visitor)) != 1 {
                tracing::warn!("forget site: the cookie store cannot be read");
            }
        }
        None => tracing::warn!("forget site: no cookie store"),
    }
    let list = origins(&host, seen);
    match browsers.iter().find_map(|b| b.host()) {
        Some(bh) => clear_storage(&bh, &list),
        None => PENDING.with_borrow_mut(|p| p.extend(list.into_iter().map(|o| (storage.clone(), o)))),
    }
    tracing::info!("forget site: data deleted");
}

/// A view of `storage` was created: clears the storage queued for its context.
pub(crate) fn flush(storage: &StorageContext, browser: &Browser) {
    let list: Vec<String> = PENDING.with_borrow_mut(|p| {
        let (mine, rest): (Vec<_>, Vec<_>) = std::mem::take(p).into_iter().partition(|(s, _)| s == storage);
        *p = rest;
        mine.into_iter().map(|(_, o)| o).collect()
    });
    if let (false, Some(bh)) = (list.is_empty(), browser.host()) {
        clear_storage(&bh, &list);
    }
}

fn clear_storage(host: &BrowserHost, origins: &[String]) {
    for origin in origins {
        let Some(mut params) = dictionary_value_create() else { continue };
        params.set_string(Some(&CefString::from("origin")), Some(&CefString::from(origin.as_str())));
        params.set_string(Some(&CefString::from("storageTypes")), Some(&CefString::from("all")));
        // Message id 0: CEF assigns one; the result is not needed.
        if host.execute_dev_tools_method(0, Some(&CefString::from("Storage.clearDataForOrigin")), Some(&mut params)) == 0 {
            tracing::warn!("forget site: site storage could not be cleared");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cookie_domains_of_a_site() {
        assert!(related(".example.com", "example.com"));
        assert!(related("www.example.com", "example.com"));
        assert!(related("example.com", "shop.example.com"));
        assert!(!related("notexample.com", "example.com"));
        assert!(!related("example.org", "example.com"));
        assert!(!related(".", "example.com"));
    }

    #[test]
    fn storage_origins() {
        assert_eq!(
            origins("example.com", &[]),
            ["https://example.com", "http://example.com", "https://www.example.com", "http://www.example.com"]
        );
        assert_eq!(origins("www.example.com", &[]).len(), 2);
        let seen = ["http://example.com:8080".to_owned(), "https://shop.example.com".to_owned(), "https://evil.com".to_owned(), "file://example.com".to_owned()];
        let o = origins("example.com", &seen);
        assert_eq!(o.len(), 6);
        assert!(o.contains(&"http://example.com:8080".to_owned()) && o.contains(&"https://shop.example.com".to_owned()));
    }
}
