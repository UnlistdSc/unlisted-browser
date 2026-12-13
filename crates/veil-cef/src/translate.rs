//! Page translation on this computer (D-036), browser-process side.
//!
//! * A hidden **engine view** loads `veil-translate://engine/engine.html` in a request context
//!   of its own (in memory, nothing on disk). Only that context has a handler for the
//!   `veil-translate` scheme: it serves the bundled Bergamot files (`<exe>/translate/`) and the
//!   downloaded models (`<models>/<from>-<to>/`), nothing else. Its client refuses every
//!   request of another scheme, so the engine never reaches the network.
//! * The **page** side runs `translate_page.js` in the view's main frame through VEIL's renderer
//!   handler (`farble.rs`): `collect` reads the text blocks, `apply` writes translations back,
//!   `restore` puts the original back, `detect` reads a text sample. Replies come back as
//!   `veil.tr.page.reply` process messages to the view's client.
//! * The engine page answers through `veilEngineReply`, a native function the renderer adds to
//!   that page only (`veil.tr.engine` messages to the engine view's client): translated parts
//!   are forwarded to the page as they arrive.
//!
//! Everything here runs on the CEF UI thread except the scheme handler (IO thread).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};

use cef::*;
use serde_json::{Value, json};
use veil_engine::{EngineEvent, TranslateStatus, TranslationModel, ViewId};

use crate::engine::Shared;
use crate::filter::userfree;

pub(crate) const SCHEME: &str = "veil-translate";
const HOST: &str = "engine";
const ENGINE_URL: &str = "veil-translate://engine/engine.html";
/// Browser -> renderer: `[op, job, payload JSON]` for the frame's page script.
pub(crate) const MSG_PAGE: &str = "veil.tr.page";
/// Renderer -> browser: `[op, job, result JSON]`.
pub(crate) const MSG_PAGE_REPLY: &str = "veil.tr.page.reply";
/// Renderer (engine page) -> browser: `[JSON]`.
pub(crate) const MSG_ENGINE: &str = "veil.tr.engine";
pub(crate) const PAGE_JS: &str = include_str!("translate_page.js");
/// Files of the engine page served from the bundled folder.
const ENGINE_FILES: [&str; 5] =
    ["engine.html", "engine.js", "translator-worker.js", "bergamot-translator-worker.js", "bergamot-translator-worker.wasm"];

struct Paths {
    engine: PathBuf,
    models: PathBuf,
}

static PATHS: OnceLock<Paths> = OnceLock::new();

/// Where the bundled engine files and the downloaded models are (set once at startup).
pub(crate) fn set_paths(engine: PathBuf, models: PathBuf) {
    let _ = PATHS.set(Paths { engine, models });
}

/// Every process registers the scheme the same way (`App::on_register_custom_schemes`).
pub(crate) fn register_scheme(registrar: &mut SchemeRegistrar) {
    let options = SchemeOptions::STANDARD.get_raw()
        | SchemeOptions::SECURE.get_raw()
        | SchemeOptions::CORS_ENABLED.get_raw()
        | SchemeOptions::FETCH_ENABLED.get_raw();
    registrar.add_custom_scheme(Some(&CefString::from(SCHEME)), options);
}

// ---- state (UI thread) -----------------------------------------------------------------------

#[derive(Default)]
struct Engine {
    browser: Option<Browser>,
    creating: bool,
    /// Asked to close; open until `on_before_close`.
    closing: bool,
    ready: bool,
    /// Requests waiting for the engine page.
    queue: Vec<String>,
}

struct Job {
    view: ViewId,
    total: usize,
    done: usize,
    models: Vec<TranslationModel>,
    finished: bool,
}

thread_local! {
    static ENGINE: RefCell<Engine> = RefCell::new(Engine::default());
    static JOBS: RefCell<HashMap<u64, Job>> = RefCell::new(HashMap::new());
    /// The current job of each view (a newer request or ShowOriginal replaces it).
    static CURRENT: RefCell<HashMap<ViewId, u64>> = RefCell::new(HashMap::new());
    static NEXT: Cell<u64> = const { Cell::new(1) };
    /// VEIL is closing everything: no new engine, and one being created closes at once.
    static SHUTDOWN: Cell<bool> = const { Cell::new(false) };
}

/// Whether the hidden engine view exists (or is being created or closed).
pub(crate) fn engine_open() -> bool {
    ENGINE.with_borrow(|e| e.browser.is_some() || e.creating || e.closing)
}

/// Closes the engine view (VEIL is quitting); `state::all_closed_if_done` runs when it is gone.
pub(crate) fn shutdown() {
    SHUTDOWN.set(true);
    close_engine();
}

fn close_engine() {
    let browser = ENGINE.with_borrow_mut(|e| {
        let b = e.browser.take();
        if b.is_some() {
            e.closing = true;
        }
        e.ready = false;
        e.queue.clear();
        b
    });
    if let Some(host) = browser.and_then(|b| b.host()) {
        host.close_browser(1);
    }
}

fn status(shared: &Arc<Shared>, id: ViewId, status: TranslateStatus) {
    shared.emit(EngineEvent::TranslateStatus { id, status });
}

fn send_page(browser: &Browser, op: &str, job: u64, payload: &str) -> bool {
    let Some(frame) = browser.main_frame() else { return false };
    let Some(mut msg) = process_message_create(Some(&CefString::from(MSG_PAGE))) else { return false };
    if let Some(args) = msg.argument_list() {
        args.set_string(0, Some(&CefString::from(op)));
        args.set_string(1, Some(&CefString::from(job.to_string().as_str())));
        args.set_string(2, Some(&CefString::from(payload)));
    }
    frame.send_process_message(ProcessId::RENDERER, Some(&mut msg));
    true
}

pub(crate) fn detect(browser: &Browser) {
    send_page(browser, "detect", 0, "null");
}

pub(crate) fn translate(shared: &Arc<Shared>, id: ViewId, browser: &Browser, models: Vec<TranslationModel>) {
    if PATHS.get().is_none() || models.is_empty() {
        status(shared, id, TranslateStatus::Failed("Translation is not available".into()));
        return;
    }
    let job = NEXT.with(|n| {
        let v = n.get();
        n.set(v + 1);
        v
    });
    if let Some(old) = CURRENT.with_borrow_mut(|c| c.insert(id, job)) {
        JOBS.with_borrow_mut(|j| j.remove(&old));
    }
    JOBS.with_borrow_mut(|j| j.insert(job, Job { view: id, total: 0, done: 0, models, finished: false }));
    status(shared, id, TranslateStatus::Working { done: 0, total: 0 });
    ensure_engine(shared);
    if !send_page(browser, "collect", job, "null") {
        status(shared, id, TranslateStatus::Failed("The page is not ready".into()));
    }
}

pub(crate) fn show_original(browser: &Browser, id: ViewId) {
    if let Some(job) = CURRENT.with_borrow_mut(|c| c.remove(&id)) {
        JOBS.with_borrow_mut(|j| j.remove(&job));
    }
    send_page(browser, "restore", 0, "null");
}

/// A view closed or navigated: its job (if any) is dropped.
pub(crate) fn forget_view(id: ViewId) {
    if let Some(job) = CURRENT.with_borrow_mut(|c| c.remove(&id)) {
        JOBS.with_borrow_mut(|j| j.remove(&job));
    }
}

fn current(job: u64) -> Option<ViewId> {
    let view = JOBS.with_borrow(|j| j.get(&job).map(|j| j.view))?;
    (CURRENT.with_borrow(|c| c.get(&view).copied()) == Some(job)).then_some(view)
}

/// `veil.tr.page.reply` from a view's renderer.
pub(crate) fn on_page_reply(shared: &Arc<Shared>, id: ViewId, browser: &Browser, message: &ProcessMessage) {
    let Some(args) = message.argument_list() else { return };
    let op = userfree(args.string(0));
    let job: u64 = userfree(args.string(1)).parse().unwrap_or(0);
    let raw = userfree(args.string(2));
    let value: Value = serde_json::from_str(&raw).unwrap_or(Value::Null);
    if let Some(err) = value.get("error").and_then(Value::as_str) {
        tracing::debug!(target: "veil_cef::translate", ?id, op, err, "page script failed");
        if op != "detect" && current(job) == Some(id) {
            status(shared, id, TranslateStatus::Failed(err.to_owned()));
            forget_view(id);
        }
        return;
    }
    match op.as_str() {
        "detect" => {
            let url = browser.main_frame().map(|f| userfree(f.url())).unwrap_or_default();
            let declared = value.get("lang").and_then(Value::as_str).unwrap_or_default().to_owned();
            let sample = value.get("text").and_then(Value::as_str).unwrap_or_default().to_owned();
            shared.emit(EngineEvent::PageLanguage { id, url, declared, sample });
        }
        "collect" => {
            if current(job) != Some(id) {
                return;
            }
            let texts = value.get("texts").cloned().unwrap_or(Value::Array(Vec::new()));
            let total = texts.as_array().map_or(0, Vec::len);
            if total == 0 {
                status(shared, id, TranslateStatus::Empty);
                forget_view(id);
                return;
            }
            let models = JOBS.with_borrow_mut(|j| {
                j.get_mut(&job).map(|j| {
                    j.total = total;
                    j.models.clone()
                })
            });
            let Some(models) = models else { return };
            status(shared, id, TranslateStatus::Working { done: 0, total });
            let models: Vec<Value> =
                models.iter().map(|m| json!({ "key": m.key, "from": m.from, "to": m.to, "files": m.files })).collect();
            let req = json!({ "view": id.0, "job": job, "models": models, "texts": texts });
            engine_send(shared, req.to_string());
        }
        "apply" => {
            let applied = value.get("applied").and_then(Value::as_u64).unwrap_or(0) as usize;
            let state = JOBS.with_borrow_mut(|j| {
                j.get_mut(&job).map(|j| {
                    j.done = (j.done + applied).min(j.total);
                    (j.done, j.total, j.finished)
                })
            });
            if let (Some((done, total, finished)), Some(view)) = (state, current(job)) {
                if finished && done >= total {
                    status(shared, view, TranslateStatus::Done);
                } else {
                    status(shared, view, TranslateStatus::Working { done, total });
                }
            }
        }
        "restore" => status(shared, id, TranslateStatus::Original),
        _ => {}
    }
}

// ---- the engine view -------------------------------------------------------------------------

fn engine_send(shared: &Arc<Shared>, json: String) {
    ensure_engine(shared);
    let ready = ENGINE.with_borrow_mut(|e| {
        if e.ready {
            true
        } else {
            e.queue.push(json.clone());
            false
        }
    });
    if ready {
        run_in_engine(&json);
    }
}

fn run_in_engine(json: &str) {
    let Some(frame) = ENGINE.with_borrow(|e| e.browser.clone()).and_then(|b| b.main_frame()) else { return };
    // `json` is serde_json output: a JS string literal of it is its JSON encoding.
    let code = format!("window.veilTranslate({})", Value::String(json.to_owned()));
    frame.execute_java_script(Some(&CefString::from(code.as_str())), Some(&CefString::from(ENGINE_URL)), 0);
}

fn ensure_engine(shared: &Arc<Shared>) {
    if SHUTDOWN.get() {
        return;
    }
    let start = ENGINE.with_borrow_mut(|e| {
        if e.browser.is_some() || e.creating || e.closing {
            false
        } else {
            e.creating = true;
            true
        }
    });
    if !start {
        return;
    }
    let Some(parent) = crate::win::hidden_host() else {
        fail_all(shared, "The translation engine could not start");
        return;
    };
    let Some(mut context) = request_context_create_context(Some(&RequestContextSettings::default()), None) else {
        fail_all(shared, "The translation engine could not start");
        return;
    };
    let mut factory = SchemeFactory::new();
    context.register_scheme_handler_factory(Some(&CefString::from(SCHEME)), Some(&CefString::from(HOST)), Some(&mut factory));
    let rect = Rect { x: 0, y: 0, width: 16, height: 16 };
    let info = WindowInfo { runtime_style: RuntimeStyle::ALLOY, ..Default::default() }
        .set_as_child(sys::HWND(parent as *mut _), &rect);
    let mut client = EngineClient::new(shared.clone());
    let ok = browser_host_create_browser(
        Some(&info),
        Some(&mut client),
        Some(&CefString::from(ENGINE_URL)),
        Some(&BrowserSettings::default()),
        None,
        Some(&mut context),
    );
    if ok != 1 {
        fail_all(shared, "The translation engine could not start");
    }
    tracing::debug!(target: "veil_cef::translate", "translation engine view starting");
}

/// The engine failed: every running job fails and the next request starts a new engine.
fn fail_all(shared: &Arc<Shared>, why: &str) {
    ENGINE.with_borrow_mut(|e| e.creating = false);
    close_engine();
    let views: Vec<ViewId> = CURRENT.with_borrow_mut(|c| c.drain().map(|(v, _)| v).collect());
    JOBS.with_borrow_mut(|j| j.clear());
    for v in views {
        status(shared, v, TranslateStatus::Failed(why.to_owned()));
    }
}

/// `veil.tr.engine` from the engine page.
fn on_engine_message(shared: &Arc<Shared>, raw: &str) {
    let value: Value = serde_json::from_str(raw).unwrap_or(Value::Null);
    if value.get("ready").and_then(Value::as_bool) == Some(true) {
        tracing::debug!(target: "veil_cef::translate", "translation engine ready");
        let queued = ENGINE.with_borrow_mut(|e| {
            e.ready = true;
            std::mem::take(&mut e.queue)
        });
        for q in queued {
            run_in_engine(&q);
        }
        return;
    }
    if let Some(err) = value.get("fatal").and_then(Value::as_str) {
        tracing::warn!(target: "veil_cef::translate", err, "translation engine failed");
        fail_all(shared, &format!("The translation engine failed: {err}"));
        return;
    }
    let job = value.get("job").and_then(Value::as_u64).unwrap_or(0);
    let Some(view) = current(job) else { return };
    if let Some(err) = value.get("error").and_then(Value::as_str) {
        tracing::warn!(target: "veil_cef::translate", err, "translation failed");
        status(shared, view, TranslateStatus::Failed(err.to_owned()));
        forget_view(view);
        return;
    }
    if value.get("done").and_then(Value::as_bool) == Some(true) {
        let state = JOBS.with_borrow_mut(|j| {
            j.get_mut(&job).map(|j| {
                j.finished = true;
                (j.done, j.total)
            })
        });
        if let Some((done, total)) = state
            && done >= total
        {
            status(shared, view, TranslateStatus::Done);
        }
        return;
    }
    if let (Some(start), Some(texts)) = (value.get("start").and_then(Value::as_u64), value.get("texts")) {
        let Some(browser) = crate::state::browser(view) else { return };
        let payload = json!({ "start": start, "texts": texts }).to_string();
        send_page(&browser, "apply", job, &payload);
    }
}

wrap_client! {
    struct EngineClient {
        shared: Arc<Shared>,
    }

    impl Client {
        fn life_span_handler(&self) -> Option<LifeSpanHandler> {
            Some(EngineLifeSpan::new(self.shared.clone()))
        }

        fn request_handler(&self) -> Option<RequestHandler> {
            Some(EngineRequests::new(self.shared.clone()))
        }

        fn on_process_message_received(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            _source_process: ProcessId,
            message: Option<&mut ProcessMessage>,
        ) -> ::std::os::raw::c_int {
            let Some(message) = message else { return 0 };
            if userfree(message.name()) != MSG_ENGINE {
                return 0;
            }
            let raw = message.argument_list().map(|a| userfree(a.string(0))).unwrap_or_default();
            on_engine_message(&self.shared, &raw);
            1
        }
    }
}

wrap_life_span_handler! {
    struct EngineLifeSpan {
        shared: Arc<Shared>,
    }

    impl LifeSpanHandler {
        fn on_after_created(&self, browser: Option<&mut Browser>) {
            let Some(b) = browser else { return };
            ENGINE.with_borrow_mut(|e| {
                e.browser = Some(b.clone());
                e.creating = false;
            });
            if SHUTDOWN.get() {
                close_engine();
            }
        }

        // No popups from the engine page.
        fn on_before_popup(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            _popup_id: ::std::os::raw::c_int,
            _target_url: Option<&CefString>,
            _target_frame_name: Option<&CefString>,
            _target_disposition: WindowOpenDisposition,
            _user_gesture: ::std::os::raw::c_int,
            _popup_features: Option<&PopupFeatures>,
            _window_info: Option<&mut WindowInfo>,
            _client: Option<&mut Option<Client>>,
            _settings: Option<&mut BrowserSettings>,
            _extra_info: Option<&mut Option<DictionaryValue>>,
            _no_javascript_access: Option<&mut ::std::os::raw::c_int>,
        ) -> ::std::os::raw::c_int {
            1
        }

        fn on_before_close(&self, _browser: Option<&mut Browser>) {
            ENGINE.with_borrow_mut(|e| *e = Engine::default());
            tracing::debug!(target: "veil_cef::translate", "translation engine view closed");
            crate::state::all_closed_if_done(&self.shared);
        }
    }
}

wrap_request_handler! {
    struct EngineRequests {
        shared: Arc<Shared>,
    }

    impl RequestHandler {
        // Only the engine page itself may load in the engine view.
        fn on_before_browse(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            request: Option<&mut Request>,
            _user_gesture: ::std::os::raw::c_int,
            _is_redirect: ::std::os::raw::c_int,
        ) -> ::std::os::raw::c_int {
            let url = request.map(|r| userfree(r.url())).unwrap_or_default();
            i32::from(!url.starts_with("veil-translate://engine/"))
        }

        fn resource_request_handler(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            _request: Option<&mut Request>,
            _is_navigation: ::std::os::raw::c_int,
            _is_download: ::std::os::raw::c_int,
            _request_initiator: Option<&CefString>,
            _disable_default_handling: Option<&mut ::std::os::raw::c_int>,
        ) -> Option<ResourceRequestHandler> {
            Some(EngineResources::new())
        }

        fn on_render_process_terminated(
            &self,
            _browser: Option<&mut Browser>,
            _status: TerminationStatus,
            _error_code: ::std::os::raw::c_int,
            _error_string: Option<&CefString>,
        ) {
            fail_all(&self.shared, "The translation engine stopped");
        }
    }
}

wrap_resource_request_handler! {
    struct EngineResources {}

    impl ResourceRequestHandler {
        // IO thread: the engine never reaches anything but its own scheme.
        fn on_before_resource_load(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            request: Option<&mut Request>,
            _callback: Option<&mut Callback>,
        ) -> ReturnValue {
            let url = request.map(|r| userfree(r.url())).unwrap_or_default();
            if url.starts_with("veil-translate://engine/") { ReturnValue::CONTINUE } else { ReturnValue::CANCEL }
        }
    }
}

// ---- the scheme (IO thread) ------------------------------------------------------------------

/// The file a `veil-translate://engine/...` path names, if it is one the engine may read.
fn resolve(url: &str) -> Option<PathBuf> {
    let paths = PATHS.get()?;
    let path = url.strip_prefix("veil-translate://engine/")?;
    let path = path.split(['?', '#']).next()?;
    if ENGINE_FILES.contains(&path) {
        return Some(paths.engine.join(path));
    }
    let rest = path.strip_prefix("models/")?;
    let (key, file) = rest.split_once('/')?;
    let key_ok = !key.is_empty() && key.len() <= 24 && key.contains('-') && key.chars().all(|c| c.is_ascii_lowercase() || c == '-' || c == '_');
    let file_ok = !file.is_empty()
        && file.len() <= 96
        && !file.starts_with('.')
        && file.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
    (key_ok && file_ok).then(|| paths.models.join(key).join(file))
}

fn mime(path: &std::path::Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()) {
        Some("html") => "text/html",
        Some("js") => "text/javascript",
        Some("wasm") => "application/wasm",
        _ => "application/octet-stream",
    }
}

wrap_scheme_handler_factory! {
    struct SchemeFactory {}

    impl SchemeHandlerFactory {
        fn create(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            _scheme_name: Option<&CefString>,
            request: Option<&mut Request>,
        ) -> Option<ResourceHandler> {
            let url = request.map(|r| userfree(r.url()))?;
            let path = resolve(&url)?;
            let data = std::fs::read(&path).ok()?;
            Some(FileResource::new(Arc::new(Mutex::new((data, 0))), mime(&path)))
        }
    }
}

wrap_resource_handler! {
    struct FileResource {
        body: Arc<Mutex<(Vec<u8>, usize)>>,
        mime: &'static str,
    }

    impl ResourceHandler {
        fn open(
            &self,
            _request: Option<&mut Request>,
            handle_request: Option<&mut ::std::os::raw::c_int>,
            _callback: Option<&mut Callback>,
        ) -> ::std::os::raw::c_int {
            if let Some(h) = handle_request {
                *h = 1;
            }
            1
        }

        fn response_headers(
            &self,
            response: Option<&mut Response>,
            response_length: Option<&mut i64>,
            _redirect_url: Option<&mut CefString>,
        ) {
            let len = self.body.lock().map(|b| b.0.len()).unwrap_or(0);
            if let Some(r) = response {
                r.set_status(200);
                r.set_status_text(Some(&CefString::from("OK")));
                r.set_mime_type(Some(&CefString::from(self.mime)));
                r.set_header_by_name(Some(&CefString::from("Cache-Control")), Some(&CefString::from("no-store")), 1);
            }
            if let Some(l) = response_length {
                *l = len as i64;
            }
        }

        fn read(
            &self,
            data_out: *mut u8,
            bytes_to_read: ::std::os::raw::c_int,
            bytes_read: Option<&mut ::std::os::raw::c_int>,
            _callback: Option<&mut ResourceReadCallback>,
        ) -> ::std::os::raw::c_int {
            let Ok(mut body) = self.body.lock() else { return 0 };
            let (data, offset) = &mut *body;
            let n = (data.len() - *offset).min(bytes_to_read.max(0) as usize);
            if n > 0 && !data_out.is_null() {
                // SAFETY: CEF provides `data_out` with room for `bytes_to_read` bytes for the
                // duration of this call; `n` never exceeds it and the source range is in bounds.
                unsafe { std::ptr::copy_nonoverlapping(data.as_ptr().add(*offset), data_out, n) };
            }
            *offset += n;
            if let Some(r) = bytes_read {
                *r = n as i32;
            }
            i32::from(n > 0)
        }

        fn cancel(&self) {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scheme_paths_stay_inside() {
        set_paths(PathBuf::from("E"), PathBuf::from("M"));
        assert_eq!(resolve("veil-translate://engine/engine.js"), Some(PathBuf::from("E").join("engine.js")));
        assert_eq!(resolve("veil-translate://engine/models/en-it/vocab.enit.spm"), Some(PathBuf::from("M").join("en-it").join("vocab.enit.spm")));
        for bad in [
            "veil-translate://engine/../x",
            "veil-translate://engine/models/../x/y",
            "veil-translate://engine/models/en-it/..",
            "veil-translate://engine/models/en-it/a/b",
            "veil-translate://engine/models/EN-IT/x",
            "veil-translate://engine/other.js",
            "veil-translate://other/engine.js",
            "https://engine/engine.js",
        ] {
            assert_eq!(resolve(bad), None, "{bad}");
        }
        assert_eq!(mime(std::path::Path::new("a.wasm")), "application/wasm");
        assert!(PAGE_JS.trim_start().starts_with("//"));
    }
}
