//! `EngineCommand::ClearBrowsingData`: clears data of one `RequestContext`.
//! CEF UI thread only; every step completes asynchronously and the single
//! `BrowsingDataCleared` event is emitted when the last one has reported.
//!
//! Mechanisms (all per request context, nothing global):
//! * cookies: `CookieManager::delete_cookies(None, None)` (all cookies; CEF has no
//!   time-range deletion).
//! * site storage (localStorage, IndexedDB, Cache Storage, service workers, ...):
//!   DevTools `Storage.clearDataForOrigin` (storageTypes `all`) for the origin of every
//!   live view of that context. CEF/Chromium offers no "clear all origins" call, so
//!   origins that are not open (and carry no other trace) cannot be reached; this is
//!   reported in `failed`.
//! * cache: `RequestContext::clear_http_cache`.
//! * site permissions: the persisted content-setting exception prefs are reset to
//!   their default.
//!
//! A time range (`since_unix_ms`) is not supported by any of these: such categories
//! are NOT cleared and are reported in `failed` so the UI can ask the user to clear
//! all time instead.

use std::{cell::RefCell, rc::Rc, sync::Arc};

use cef::*;
use veil_engine::{ClearDataSpec, EngineEvent};

use crate::engine::Shared;

const PERMISSION_PREFS: &[&str] = &[
    "profile.content_settings.exceptions.geolocation",
    "profile.content_settings.exceptions.notifications",
    "profile.content_settings.exceptions.media_stream_mic",
    "profile.content_settings.exceptions.media_stream_camera",
    "profile.content_settings.exceptions.clipboard",
    "profile.content_settings.exceptions.midi_sysex",
];

struct Job {
    shared: Arc<Shared>,
    request: u64,
    failed: Vec<String>,
    /// Outstanding async steps, plus one guard held while steps are being started.
    pending: usize,
    done: bool,
    /// Observer registrations must outlive their DevTools calls.
    regs: Vec<Registration>,
}

type JobRef = Rc<RefCell<Job>>;

fn step_started(job: &JobRef) {
    job.borrow_mut().pending += 1;
}

/// Marks one step finished (`error` = reason when it failed).
fn step_done(job: &JobRef, error: Option<String>) {
    let finished = {
        let mut j = job.borrow_mut();
        if let Some(e) = error.filter(|e| !j.failed.contains(e)) {
            j.failed.push(e);
        }
        j.pending -= 1;
        if j.pending == 0 && !j.done {
            j.done = true;
            // Registrations are dropped after the borrow ends.
            Some((j.shared.clone(), j.request, std::mem::take(&mut j.failed), std::mem::take(&mut j.regs)))
        } else {
            None
        }
    };
    if let Some((shared, request, failed, regs)) = finished {
        drop(regs);
        tracing::info!(request, ?failed, "browsing data cleared");
        shared.emit(EngineEvent::BrowsingDataCleared { request, failed });
    }
}

wrap_completion_callback! {
    struct StepDone {
        job: JobRef,
        error: Option<String>,
    }

    impl CompletionCallback {
        fn on_complete(&self) {
            step_done(&self.job, self.error.clone());
        }
    }
}

wrap_delete_cookies_callback! {
    struct CookiesDeleted {
        job: JobRef,
    }

    impl DeleteCookiesCallback {
        fn on_complete(&self, num_deleted: ::std::os::raw::c_int) {
            tracing::debug!(num_deleted, "cookies deleted");
            step_done(&self.job, None);
        }
    }
}

wrap_dev_tools_message_observer! {
    struct StorageCleared {
        job: JobRef,
    }

    impl DevToolsMessageObserver {
        fn on_dev_tools_method_result(
            &self,
            _browser: Option<&mut Browser>,
            _message_id: ::std::os::raw::c_int,
            success: ::std::os::raw::c_int,
            _result: Option<&[u8]>,
        ) {
            let err = (success != 1).then(|| "cookies_and_site_data: site storage of an open site could not be cleared".to_string());
            step_done(&self.job, err);
        }
    }
}

/// `scheme://host[:port]` of an http(s) URL.
fn origin_of(url: &str) -> Option<String> {
    let rest = url.strip_prefix("https://").map(|r| ("https", r)).or_else(|| url.strip_prefix("http://").map(|r| ("http", r)))?;
    let authority = rest.1.split(['/', '?', '#']).next()?;
    let authority = authority.rsplit('@').next()?;
    (!authority.is_empty()).then(|| format!("{}://{}", rest.0, authority))
}

/// `views`: (browser host, current main-frame URL) of every live view of the context.
pub(crate) fn run(
    shared: &Arc<Shared>,
    request: u64,
    spec: &ClearDataSpec,
    ctx: Option<RequestContext>,
    views: Vec<(BrowserHost, String)>,
) {
    let job: JobRef = Rc::new(RefCell::new(Job {
        shared: shared.clone(),
        request,
        failed: Vec::new(),
        pending: 1, // guard: released at the end of this function
        done: false,
        regs: Vec::new(),
    }));
    let ranged = spec.since_unix_ms.is_some();
    let fail = |msg: &str| job.borrow_mut().failed.push(msg.to_string());

    if spec.cookies_and_site_data {
        if ranged {
            fail("cookies_and_site_data: time range not supported");
        } else if let Some(ctx) = &ctx {
            clear_cookies_and_storage(&job, ctx, &views);
        }
        // `ctx == None`: a private context that was never created holds nothing.
    }
    if spec.cache {
        if ranged {
            fail("cache: time range not supported");
        } else if let Some(ctx) = &ctx {
            step_started(&job);
            let mut cb = StepDone::new(job.clone(), None);
            ctx.clear_http_cache(Some(&mut cb));
        }
    }
    if spec.site_permissions {
        if ranged {
            fail("site_permissions: time range not supported");
        } else if let Some(ctx) = &ctx {
            reset_permissions(&job, ctx);
        }
    }
    step_done(&job, None);
}

fn clear_cookies_and_storage(job: &JobRef, ctx: &RequestContext, views: &[(BrowserHost, String)]) {
    match ctx.cookie_manager(None) {
        Some(cm) => {
            step_started(job);
            let mut cb = CookiesDeleted::new(job.clone());
            // `None`/`None` = every cookie of this context.
            if cm.delete_cookies(None, None, Some(&mut cb)) != 1 {
                step_done(job, Some("cookies_and_site_data: cookie store unavailable".into()));
            }
        }
        None => job.borrow_mut().failed.push("cookies_and_site_data: cookie store unavailable".into()),
    }

    let mut seen: Vec<String> = Vec::new();
    for (host, url) in views {
        let Some(origin) = origin_of(url) else { continue };
        if seen.contains(&origin) {
            continue;
        }
        seen.push(origin.clone());
        let (Some(mut params), Some(mut observer)) = (dictionary_value_create(), Some(StorageCleared::new(job.clone()))) else {
            continue;
        };
        params.set_string(Some(&CefString::from("origin")), Some(&CefString::from(origin.as_str())));
        params.set_string(Some(&CefString::from("storageTypes")), Some(&CefString::from("all")));
        step_started(job);
        if let Some(reg) = host.add_dev_tools_message_observer(Some(&mut observer)) {
            job.borrow_mut().regs.push(reg);
        }
        // Message ids only need to be unique per browser; one call per origin per view.
        let id = i32::try_from(seen.len()).unwrap_or(1);
        if host.execute_dev_tools_method(id, Some(&CefString::from("Storage.clearDataForOrigin")), Some(&mut params)) == 0 {
            step_done(job, Some("cookies_and_site_data: site storage of an open site could not be cleared".into()));
        }
    }
    // Sites that are not open cannot be enumerated through CEF.
    job.borrow_mut()
        .failed
        .push("cookies_and_site_data: local storage of sites that are not open is not cleared".into());
}

fn reset_permissions(job: &JobRef, ctx: &RequestContext) {
    let mut reset = 0;
    for name in PERMISSION_PREFS {
        let cname = CefString::from(*name);
        if ctx.has_preference(Some(&cname)) != 1 || ctx.can_set_preference(Some(&cname)) != 1 {
            tracing::debug!(pref = name, "permission pref not available in this context");
            continue;
        }
        let mut err = CefString::from("");
        // A NULL value restores the pref's default (empty exception list).
        if ctx.set_preference(Some(&cname), None, Some(&mut err)) == 1 {
            reset += 1;
        } else {
            tracing::warn!(pref = name, error = %err, "could not reset permission pref");
            job.borrow_mut().failed.push(format!("site_permissions: could not reset {name}"));
        }
    }
    tracing::info!(reset, "site permission prefs reset");
    if reset == 0 && !job.borrow().failed.iter().any(|f| f.starts_with("site_permissions")) {
        job.borrow_mut().failed.push("site_permissions: no resettable permission store in this context".into());
    }
}
