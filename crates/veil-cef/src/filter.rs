//! Request filtering glue: per-view first-party tracking, blocked counters and
//! the `ResourceRequestHandler` that consults the engine's `RequestFilter`.
//!
//! # Where the first-party URL comes from (CEF 158)
//! `on_before_resource_load` runs on the IO thread, where browser/frame objects
//! must not be queried. We therefore track the top-level URL ourselves, per view:
//! it is set on the CEF UI thread in `RequestHandler::on_before_browse` (every
//! main-frame navigation, before any of its sub-resources is requested) and kept
//! current by `on_address_change`. `request.first_party_for_cookies()` is used as a
//! fallback when nothing is tracked yet. `request_initiator` is NOT used: for
//! sub-frames it is the frame origin, not the top-level site.
//!
//! # Known limits
//! * Redirects of an allowed request to a blocked host are not re-checked
//!   (`on_resource_redirect` cannot cancel).
//! * WebSocket connections do not pass through `ResourceRequestHandler`.
//! * Service-worker / shared-worker initiated requests may lack a first party.

use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU32, Ordering},
};

use cef::*;
use parking_lot::Mutex;
use veil_engine::{BlockedItem, EngineEvent, FilterDecision, RequestFilter, RequestInfo, ResourceKind, TrackerLevel, ViewId};

use crate::engine::Shared;

/// Minimum interval between `BlockedRequests` events for one view.
const FLUSH_DELAY_MS: i64 = 500;
/// Max `RequestsBlocked` items per event (the count stays exact).
const MAX_ITEMS: usize = 300;

pub(crate) fn userfree(u: CefStringUserfree) -> String {
    CefString::from(&u).to_string()
}

/// Per-view state shared between the UI thread and IO-thread callbacks.
pub(crate) struct ViewFilter {
    first_party: Mutex<Arc<str>>,
    blocked: AtomicU32,
    reported: AtomicU32,
    flush_pending: AtomicBool,
    pending: Mutex<Vec<BlockedItem>>,
    /// The `http://` address of the current main-frame load when Shields upgraded it.
    upgraded: Mutex<Option<String>>,
}

impl ViewFilter {
    pub(crate) fn new() -> Arc<Self> {
        Arc::new(Self {
            first_party: Mutex::new(Arc::from("")),
            blocked: AtomicU32::new(0),
            reported: AtomicU32::new(0),
            flush_pending: AtomicBool::new(false),
            pending: Mutex::new(Vec::new()),
            upgraded: Mutex::new(None),
        })
    }

    pub(crate) fn note_upgrade(&self, http_url: &str) {
        *self.upgraded.lock() = Some(http_url.to_string());
    }

    pub(crate) fn take_upgrade(&self) -> Option<String> {
        self.upgraded.lock().take()
    }

    pub(crate) fn set_first_party(&self, url: &str) {
        let mut g = self.first_party.lock();
        if &**g != url {
            *g = Arc::from(url);
        }
    }

    fn first_party(&self) -> Arc<str> {
        self.first_party.lock().clone()
    }

    /// Main-frame navigation started (UI thread): new page, counter restarts.
    pub(crate) fn on_main_navigation(&self, shared: &Shared, id: ViewId, url: &str) {
        self.set_first_party(url);
        self.blocked.store(0, Ordering::Relaxed);
        self.pending.lock().clear();
        if self.reported.swap(0, Ordering::Relaxed) != 0 {
            shared.emit(EngineEvent::BlockedRequests { id, count: 0 });
        }
    }

    /// IO thread: count a block and schedule a coalesced report.
    fn on_blocked(self: &Arc<Self>, shared: &Arc<Shared>, id: ViewId, url: &str, kind: ResourceKind) {
        self.blocked.fetch_add(1, Ordering::Relaxed);
        if let Some(host) = host_of(url) {
            let mut p = self.pending.lock();
            if p.len() < MAX_ITEMS {
                p.push(BlockedItem { host, kind });
            }
        }
        if !self.flush_pending.swap(true, Ordering::AcqRel) {
            let mut task = FlushBlocked::new(self.clone(), shared.clone(), id);
            // post_delayed_task is thread-safe.
            post_delayed_task(ThreadId::UI, Some(&mut task), FLUSH_DELAY_MS);
        }
    }

    fn flush(&self, shared: &Shared, id: ViewId) {
        self.flush_pending.store(false, Ordering::Release);
        let items = std::mem::take(&mut *self.pending.lock());
        if !items.is_empty() {
            shared.emit(EngineEvent::RequestsBlocked { id, items });
        }
        let count = self.blocked.load(Ordering::Relaxed);
        if self.reported.swap(count, Ordering::Relaxed) != count {
            shared.emit(EngineEvent::BlockedRequests { id, count });
        }
    }
}

/// Lowercase host of an absolute URL: no scheme, userinfo, port, path or query.
pub(crate) fn host_of(url: &str) -> Option<String> {
    let rest = url.split_once("://")?.1;
    let auth = rest.split(['/', '?', '#']).next()?;
    let auth = auth.rsplit('@').next()?;
    let host = if let Some(v6) = auth.strip_prefix('[') {
        v6.split(']').next()?
    } else {
        auth.split(':').next()?
    };
    let host = host.trim_end_matches('.');
    (!host.is_empty()).then(|| host.to_ascii_lowercase())
}

#[cfg(test)]
mod tests {
    use super::host_of;
    #[test]
    fn hosts() {
        assert_eq!(host_of("https://Ads.Example.COM:8080/a/b?q=1#x").as_deref(), Some("ads.example.com"));
        assert_eq!(host_of("http://u:p@t.net/x").as_deref(), Some("t.net"));
        assert_eq!(host_of("https://[::1]:80/").as_deref(), Some("::1"));
        assert_eq!(host_of("data:text/plain,hi"), None);
    }
}

wrap_task! {
    struct FlushBlocked {
        view: Arc<ViewFilter>,
        shared: Arc<Shared>,
        id: ViewId,
    }

    impl Task {
        fn execute(&self) {
            self.view.flush(&self.shared, self.id);
        }
    }
}

/// `cef_resource_type_t` -> contract kind.
pub(crate) fn kind_of(t: ResourceType) -> ResourceKind {
    if t == ResourceType::MAIN_FRAME {
        ResourceKind::Document
    } else if t == ResourceType::SUB_FRAME {
        ResourceKind::Subdocument
    } else if t == ResourceType::STYLESHEET {
        ResourceKind::Stylesheet
    } else if t == ResourceType::SCRIPT {
        ResourceKind::Script
    } else if t == ResourceType::IMAGE || t == ResourceType::FAVICON {
        ResourceKind::Image
    } else if t == ResourceType::FONT_RESOURCE {
        ResourceKind::Font
    } else if t == ResourceType::MEDIA {
        ResourceKind::Media
    } else if t == ResourceType::XHR {
        // CEF reports fetch() as XHR as well.
        ResourceKind::Xhr
    } else if t == ResourceType::PING || t == ResourceType::CSP_REPORT {
        ResourceKind::Ping
    } else {
        ResourceKind::Other
    }
}

/// Handler for one request, or `None` when the request needs no filtering.
pub(crate) fn resource_handler(
    shared: &Arc<Shared>,
    view: &Arc<ViewFilter>,
    id: ViewId,
    request: Option<&mut Request>,
) -> Option<ResourceRequestHandler> {
    let t = request?.resource_type();
    // Top-level documents are never filtered; Shields may load them over HTTPS.
    if t == ResourceType::MAIN_FRAME {
        return crate::shields::upgrade_handler(shared, view);
    }
    Some(VeilResources::new(shared.request_filter.clone(), shared.clone(), view.clone(), id))
}

wrap_resource_request_handler! {
    struct VeilResources {
        filter: Option<Arc<dyn RequestFilter>>,
        shared: Arc<Shared>,
        view: Arc<ViewFilter>,
        id: ViewId,
    }

    impl ResourceRequestHandler {
        // IO thread. Must stay cheap: one URL string, one Arc clone, one filter call.
        fn on_before_resource_load(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            request: Option<&mut Request>,
            _callback: Option<&mut Callback>,
        ) -> ReturnValue {
            let Some(request) = request else { return ReturnValue::CONTINUE };
            let kind = kind_of(request.resource_type());
            if kind == ResourceKind::Document {
                return ReturnValue::CONTINUE;
            }
            let url = userfree(request.url());
            let mut first_party = self.view.first_party();
            if first_party.is_empty() {
                first_party = Arc::from(userfree(request.first_party_for_cookies()).as_str());
            }
            // Shields of the page (D-033): scripts blocked outright, then the tracker level.
            let site = self.shared.shields.for_url(&first_party);
            let decision = if site.block_scripts && kind == ResourceKind::Script {
                FilterDecision::Block
            } else if site.trackers == TrackerLevel::Off {
                FilterDecision::Allow
            } else if let Some(filter) = &self.filter {
                let info = RequestInfo {
                    url: &url,
                    first_party_url: (!first_party.is_empty()).then_some(&*first_party),
                    kind,
                    level: site.trackers,
                };
                filter.check(&info)
            } else {
                FilterDecision::Allow
            };
            match decision {
                FilterDecision::Allow => ReturnValue::CONTINUE,
                FilterDecision::Block => {
                    self.view.on_blocked(&self.shared, self.id, &url, kind);
                    ReturnValue::CANCEL
                }
            }
        }
    }
}
