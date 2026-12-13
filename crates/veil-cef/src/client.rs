//! Per-view CEF client. Every handler knows its [`ViewId`], so events are
//! attributed without browser-id lookups. All callbacks run on the CEF UI thread.

use std::sync::Arc;

use cef::*;
use veil_engine::{EngineEvent, KeyChord, OpenDisposition, RendererTermination, ViewId};

use crate::{
    engine::Shared,
    filter::{self, ViewFilter},
    state, win,
};

// cef_event_flags_t (include/internal/cef_types.h)
const EVENTFLAG_SHIFT_DOWN: u32 = 1 << 1;
const EVENTFLAG_CONTROL_DOWN: u32 = 1 << 2;
const EVENTFLAG_ALT_DOWN: u32 = 1 << 3;

fn s(v: Option<&CefString>) -> String {
    v.map(CefString::to_string).unwrap_or_default()
}

pub(crate) fn new_client(shared: Arc<Shared>, id: ViewId) -> Client {
    VeilClient::new(shared, id, ViewFilter::new())
}

wrap_client! {
    struct VeilClient {
        shared: Arc<Shared>,
        id: ViewId,
        view: Arc<ViewFilter>,
    }

    impl Client {
        fn life_span_handler(&self) -> Option<LifeSpanHandler> {
            Some(VeilLifeSpan::new(self.shared.clone(), self.id))
        }
        fn display_handler(&self) -> Option<DisplayHandler> {
            Some(VeilDisplay::new(self.shared.clone(), self.id, self.view.clone()))
        }
        fn load_handler(&self) -> Option<LoadHandler> {
            Some(VeilLoad::new(self.shared.clone(), self.id, self.view.clone()))
        }
        fn keyboard_handler(&self) -> Option<KeyboardHandler> {
            Some(VeilKeyboard::new(self.shared.clone(), self.id))
        }
        fn focus_handler(&self) -> Option<FocusHandler> {
            Some(VeilFocus::new(self.shared.clone(), self.id))
        }
        fn request_handler(&self) -> Option<RequestHandler> {
            Some(VeilRequest::new(self.shared.clone(), self.id, self.view.clone()))
        }
        fn permission_handler(&self) -> Option<PermissionHandler> {
            Some(VeilPermissions::new(self.shared.clone(), self.id))
        }
        fn find_handler(&self) -> Option<FindHandler> {
            Some(VeilFind::new(self.shared.clone(), self.id))
        }
        fn download_handler(&self) -> Option<DownloadHandler> {
            Some(VeilDownload::new(self.shared.clone(), Some(self.id)))
        }
        fn context_menu_handler(&self) -> Option<ContextMenuHandler> {
            Some(VeilContextMenu::new(self.shared.clone(), self.id))
        }
        fn frame_handler(&self) -> Option<FrameHandler> {
            Some(VeilFrames::new(self.shared.clone(), self.id))
        }

        // Page translation replies from the view's renderer (D-036).
        fn on_process_message_received(
            &self,
            browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            _source_process: ProcessId,
            message: Option<&mut ProcessMessage>,
        ) -> ::std::os::raw::c_int {
            let (Some(browser), Some(frame), Some(message)) = (browser, frame, message) else { return 0 };
            if crate::filter::userfree(message.name()) == crate::activity::MSG_ACTIVITY {
                crate::activity::on_message(&self.shared, self.id, frame, message);
                return 1;
            }
            if crate::filter::userfree(message.name()) == crate::protected::MSG_DRM {
                if let Some(host) = crate::protected::requesting_host(browser) {
                    self.shared.emit(veil_engine::EngineEvent::ProtectedContentRequested { id: self.id, host });
                }
                return 1;
            }
            if crate::filter::userfree(message.name()) != crate::translate::MSG_PAGE_REPLY || frame.is_main() != 1 {
                return 0;
            }
            crate::translate::on_page_reply(&self.shared, self.id, browser, message);
            1
        }
    }
}

// Client for native popup windows (`window.open` with features, OAuth flows).
// They are not tabs: no events are forwarded, and closing them closes only
// their own top-level window (default CEF behaviour).
wrap_client! {
    struct PopupClient {
        shared: Arc<Shared>,
    }
    impl Client {
        fn download_handler(&self) -> Option<DownloadHandler> {
            Some(VeilDownload::new(self.shared.clone(), None))
        }
    }
}

wrap_life_span_handler! {
    struct VeilLifeSpan {
        shared: Arc<Shared>,
        id: ViewId,
    }

    impl LifeSpanHandler {
        fn on_before_popup(
            &self,
            browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            _popup_id: ::std::os::raw::c_int,
            target_url: Option<&CefString>,
            _target_frame_name: Option<&CefString>,
            target_disposition: WindowOpenDisposition,
            _user_gesture: ::std::os::raw::c_int,
            _popup_features: Option<&PopupFeatures>,
            window_info: Option<&mut WindowInfo>,
            client: Option<&mut Option<Client>>,
            _settings: Option<&mut BrowserSettings>,
            _extra_info: Option<&mut Option<DictionaryValue>>,
            _no_javascript_access: Option<&mut ::std::os::raw::c_int>,
        ) -> ::std::os::raw::c_int {
            let url = s(target_url);
            let disposition = match target_disposition {
                WindowOpenDisposition::NEW_POPUP => None,
                WindowOpenDisposition::NEW_BACKGROUND_TAB => Some(OpenDisposition::BackgroundTab),
                WindowOpenDisposition::NEW_WINDOW => Some(OpenDisposition::NewWindow),
                _ => Some(OpenDisposition::ForegroundTab),
            };
            match disposition {
                // Tabs/windows are owned by the UI: cancel and let it open a view.
                Some(disposition) => {
                    self.shared.emit(EngineEvent::OpenUrl { opener: self.id, url, disposition });
                    1
                }
                // Scripted popups keep their opener relationship (OAuth etc.) as a
                // native top-level window owned by the VEIL window.
                None => {
                    let owner = browser
                        .and_then(|b| b.host())
                        .map(|h| win::root_window(h.window_handle().0 as isize))
                        .unwrap_or(0);
                    if let Some(info) = window_info {
                        *info = WindowInfo { runtime_style: RuntimeStyle::ALLOY, ..info.clone() }
                            .set_as_popup(sys::HWND(owner as *mut _), "");
                    }
                    if let Some(client) = client {
                        *client = Some(PopupClient::new(self.shared.clone()));
                    }
                    0
                }
            }
        }

        fn on_after_created(&self, browser: Option<&mut Browser>) {
            if let Some(b) = browser {
                tracing::debug!(view = ?self.id, browser = b.identifier(), "view on_after_created");
                state::on_after_created(&self.shared, self.id, b.clone());
            }
        }

        fn do_close(&self, browser: Option<&mut Browser>) -> ::std::os::raw::c_int {
            tracing::debug!(view = ?self.id, browser = browser.as_deref().map(|b| b.identifier()), popup = browser.as_deref().map(|b| b.is_popup()), "view do_close detail");
            // CEF reports the docked DevTools browser's close to the inspected view's
            // handler too: handle it as DevTools, never as the tab closing.
            if let Some(b) = browser.as_deref()
                && state::is_devtools_browser(self.id, b)
            {
                tracing::debug!(view = ?self.id, "do_close for the DevTools browser");
                if let Some(h) = b.host() {
                    let mut task = DestroyBrowserWindow::new(h.window_handle().0 as isize);
                    post_task(ThreadId::UI, Some(&mut task));
                }
                return 1;
            }
            // This browser is a child window (a tab). Returning 0 would make CEF send
            // WM_CLOSE to the *top-level VEIL window*. Instead, report handled and
            // destroy just the browser's own window, which completes the close and
            // triggers on_before_close.
            tracing::debug!(view = ?self.id, "view do_close");
            if let Some(hwnd) = state::view_hwnd(self.id) {
                let mut task = DestroyBrowserWindow::new(hwnd);
                post_task(ThreadId::UI, Some(&mut task));
            }
            1
        }

        fn on_before_close(&self, browser: Option<&mut Browser>) {
            if let Some(b) = browser.as_deref()
                && state::is_devtools_browser(self.id, b)
            {
                state::devtools_closed(&self.shared, self.id);
                return;
            }
            tracing::debug!(view = ?self.id, "view on_before_close");
            crate::activity::view_reset(&self.shared, self.id, false);
            state::on_before_close(&self.shared, self.id);
        }
    }
}

wrap_display_handler! {
    struct VeilDisplay {
        shared: Arc<Shared>,
        id: ViewId,
        view: Arc<ViewFilter>,
    }

    impl DisplayHandler {
        fn on_address_change(&self, _browser: Option<&mut Browser>, frame: Option<&mut Frame>, url: Option<&CefString>) {
            if frame.map(|f| f.is_main() != 0).unwrap_or(false) {
                let url = s(url);
                self.view.set_first_party(&url);
                self.shared.emit(EngineEvent::AddressChanged { id: self.id, url });
            }
        }
        fn on_title_change(&self, _browser: Option<&mut Browser>, title: Option<&CefString>) {
            self.shared.emit(EngineEvent::TitleChanged { id: self.id, title: s(title) });
        }
        fn on_favicon_urlchange(&self, browser: Option<&mut Browser>, icon_urls: Option<&mut CefStringList>) {
            // Borrowed list: cloning keeps it borrowed, so dropping never frees CEF's memory.
            let url = icon_urls.and_then(crate::ffi::first_string);
            self.shared.emit(EngineEvent::FaviconUrlChanged { id: self.id, url: url.clone() });
            // Fetch the image through the browser's own request context (private
            // views stay in memory), at most 64 px.
            let fetchable = url.filter(|u| u.starts_with("https://") || u.starts_with("http://") || u.starts_with("data:"));
            let host = browser.and_then(|b| b.host());
            if let (Some(u), Some(host)) = (fetchable, host) {
                let mut cb = FaviconDownloaded::new(self.shared.clone(), self.id);
                host.download_image(Some(&CefString::from(u.as_str())), 1, 64, 0, Some(&mut cb));
            }
        }
        fn on_fullscreen_mode_change(&self, _browser: Option<&mut Browser>, fullscreen: ::std::os::raw::c_int) {
            self.shared.emit(EngineEvent::FullscreenChanged { id: self.id, fullscreen: fullscreen != 0 });
        }
        fn on_status_message(&self, _browser: Option<&mut Browser>, value: Option<&CefString>) {
            let text = value.map(CefString::to_string).filter(|t| !t.is_empty());
            self.shared.emit(EngineEvent::StatusMessage { id: self.id, text });
        }
        fn on_media_access_change(&self, _browser: Option<&mut Browser>, has_video_access: ::std::os::raw::c_int, has_audio_access: ::std::os::raw::c_int) {
            crate::activity::media_access(&self.shared, self.id, has_video_access != 0 || has_audio_access != 0);
        }
        fn on_loading_progress_change(&self, _browser: Option<&mut Browser>, progress: f64) {
            if state::should_report_progress(self.id, progress) {
                self.shared.emit(EngineEvent::LoadProgress { id: self.id, progress });
            }
        }
    }
}

wrap_load_handler! {
    struct VeilLoad {
        shared: Arc<Shared>,
        id: ViewId,
        view: Arc<ViewFilter>,
    }

    impl LoadHandler {
        // Shields: element hiding for the new document.
        fn on_load_start(&self, browser: Option<&mut Browser>, frame: Option<&mut Frame>, _transition_type: TransitionType) {
            if let Some(frame) = frame {
                crate::activity::frame_reset(&self.shared, self.id, frame);
                crate::shields::on_load_start(&self.shared, browser.as_deref(), frame);
            }
        }

        fn on_load_end(&self, _browser: Option<&mut Browser>, frame: Option<&mut Frame>, _http_status_code: ::std::os::raw::c_int) {
            if let Some(frame) = frame {
                crate::shields::on_load_end(&self.shared, self.id, frame);
            }
        }

        fn on_loading_state_change(
            &self,
            _browser: Option<&mut Browser>,
            is_loading: ::std::os::raw::c_int,
            can_go_back: ::std::os::raw::c_int,
            can_go_forward: ::std::os::raw::c_int,
        ) {
            self.shared.emit(EngineEvent::LoadingStateChanged {
                id: self.id,
                loading: is_loading != 0,
                can_go_back: can_go_back != 0,
                can_go_forward: can_go_forward != 0,
            });
        }

        fn on_load_error(
            &self,
            _browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            error_code: Errorcode,
            error_text: Option<&CefString>,
            failed_url: Option<&CefString>,
        ) {
            let code = sys::cef_errorcode_t::from(error_code);
            // ERR_ABORTED: user stop / download / replaced navigation. Not an error page.
            if code == sys::cef_errorcode_t::ERR_ABORTED {
                return;
            }
            let Some(frame) = frame else { return };
            if frame.is_main() != 0 {
                // An address Shields upgraded to HTTPS: load the http:// page instead.
                if crate::shields::on_main_load_error(&self.shared, &self.view, frame, &s(failed_url)) {
                    return;
                }
                self.shared.emit(EngineEvent::LoadError {
                    id: self.id,
                    code: code as i32,
                    text: s(error_text),
                    url: s(failed_url),
                });
            }
        }
    }
}

wrap_keyboard_handler! {
    struct VeilKeyboard {
        shared: Arc<Shared>,
        id: ViewId,
    }

    impl KeyboardHandler {
        fn on_pre_key_event(
            &self,
            _browser: Option<&mut Browser>,
            event: Option<&KeyEvent>,
            _os_event: Option<&mut sys::MSG>,
            _is_keyboard_shortcut: Option<&mut ::std::os::raw::c_int>,
        ) -> ::std::os::raw::c_int {
            let Some(ev) = event else { return 0 };
            tracing::trace!(key = ev.windows_key_code, ty = ?ev.type_, mods = ev.modifiers, "pre key event");
            if ev.type_ != KeyEventType::RAWKEYDOWN {
                return 0;
            }
            let chord = KeyChord {
                key: ev.windows_key_code as u32,
                ctrl: ev.modifiers & EVENTFLAG_CONTROL_DOWN != 0,
                shift: ev.modifiers & EVENTFLAG_SHIFT_DOWN != 0,
                alt: ev.modifiers & EVENTFLAG_ALT_DOWN != 0,
            };
            if self.shared.shortcuts.lock().contains(&chord) {
                tracing::debug!(view = ?self.id, ?chord, "engine shortcut");
                self.shared.emit(EngineEvent::Shortcut { id: self.id, chord });
                1 // consumed: the page never sees it
            } else {
                0
            }
        }
    }
}

wrap_focus_handler! {
    struct VeilFocus {
        shared: Arc<Shared>,
        id: ViewId,
    }

    impl FocusHandler {
        fn on_got_focus(&self, _browser: Option<&mut Browser>) {
            self.shared.emit(EngineEvent::ContentFocused(self.id));
        }
    }
}

wrap_request_handler! {
    struct VeilRequest {
        shared: Arc<Shared>,
        id: ViewId,
        view: Arc<ViewFilter>,
    }

    impl RequestHandler {
        // UI thread, every main-frame navigation (incl. redirects): new first party,
        // blocked counter restarts. Never cancels the navigation.
        fn on_before_browse(
            &self,
            _browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            request: Option<&mut Request>,
            _user_gesture: ::std::os::raw::c_int,
            is_redirect: ::std::os::raw::c_int,
        ) -> ::std::os::raw::c_int {
            let main = frame.map(|f| f.is_main() != 0).unwrap_or(false);
            if let (true, Some(r)) = (main, request) {
                let url = filter::userfree(r.url());
                if is_redirect == 0 {
                    self.view.take_upgrade();
                }
                self.view.on_main_navigation(&self.shared, self.id, &url);
                // Shields: the site's script and cookie settings, before it loads.
                crate::shields::before_main_navigation(&self.shared, &url);
            }
            0
        }

        // IO thread. Top-level documents get no handler (never filtered).
        fn resource_request_handler(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            request: Option<&mut Request>,
            _is_navigation: ::std::os::raw::c_int,
            _is_download: ::std::os::raw::c_int,
            _request_initiator: Option<&CefString>,
            _disable_default_handling: Option<&mut ::std::os::raw::c_int>,
        ) -> Option<ResourceRequestHandler> {
            filter::resource_handler(&self.shared, &self.view, self.id, request)
        }

        fn on_render_process_terminated(
            &self,
            _browser: Option<&mut Browser>,
            status: TerminationStatus,
            _error_code: ::std::os::raw::c_int,
            _error_string: Option<&CefString>,
        ) {
            let reason = match status {
                TerminationStatus::ABNORMAL_TERMINATION => RendererTermination::Abnormal,
                TerminationStatus::PROCESS_WAS_KILLED => RendererTermination::Killed,
                TerminationStatus::PROCESS_CRASHED => RendererTermination::Crashed,
                TerminationStatus::PROCESS_OOM => RendererTermination::OutOfMemory,
                _ => RendererTermination::Other,
            };
            crate::activity::view_reset(&self.shared, self.id, true);
            self.shared.emit(EngineEvent::RendererTerminated { id: self.id, reason });
        }
    }
}

wrap_find_handler! {
    struct VeilFind {
        shared: Arc<Shared>,
        id: ViewId,
    }

    impl FindHandler {
        fn on_find_result(
            &self,
            _browser: Option<&mut Browser>,
            _identifier: ::std::os::raw::c_int,
            count: ::std::os::raw::c_int,
            _selection_rect: Option<&Rect>,
            active_match_ordinal: ::std::os::raw::c_int,
            final_update: ::std::os::raw::c_int,
        ) {
            self.shared.emit(EngineEvent::FindResult {
                id: self.id,
                count,
                active_ordinal: active_match_ordinal,
                final_update: final_update != 0,
            });
        }
    }
}

wrap_task! {
    struct DestroyBrowserWindow {
        hwnd: isize,
    }

    impl Task {
        fn execute(&self) {
            win::destroy(self.hwnd);
        }
    }
}

pub(crate) fn new_destroy_window_task(hwnd: isize) -> Task {
    DestroyBrowserWindow::new(hwnd)
}

// Client of a docked DevTools browser: reports closing; nothing else.
wrap_client! {
    struct DevToolsClient {
        shared: Arc<Shared>,
        id: ViewId,
    }

    impl Client {
        fn life_span_handler(&self) -> Option<LifeSpanHandler> {
            Some(DevToolsLifeSpan::new(self.shared.clone(), self.id))
        }

        fn keyboard_handler(&self) -> Option<KeyboardHandler> {
            Some(DevToolsKeyboard::new(self.shared.clone(), self.id))
        }
    }
}

// F12 inside the DevTools browser: Chromium's own handler would close the DevTools via a path
// that quits the whole VEIL window (see `CloseDevTools`). Report it as the usual F12 shortcut for
// the inspected view instead, so the UI toggles DevTools through the safe close path.
wrap_keyboard_handler! {
    struct DevToolsKeyboard {
        shared: Arc<Shared>,
        id: ViewId,
    }

    impl KeyboardHandler {
        fn on_pre_key_event(
            &self,
            _browser: Option<&mut Browser>,
            event: Option<&KeyEvent>,
            _os_event: Option<&mut sys::MSG>,
            _is_keyboard_shortcut: Option<&mut ::std::os::raw::c_int>,
        ) -> ::std::os::raw::c_int {
            let Some(ev) = event else { return 0 };
            const VK_F12: i32 = 0x7B;
            if ev.type_ != KeyEventType::RAWKEYDOWN || ev.windows_key_code != VK_F12 || ev.modifiers != 0 {
                return 0;
            }
            let chord = KeyChord { key: VK_F12 as u32, ctrl: false, shift: false, alt: false };
            if self.shared.shortcuts.lock().contains(&chord) {
                tracing::debug!(view = ?self.id, "engine shortcut F12 (from DevTools)");
                self.shared.emit(EngineEvent::Shortcut { id: self.id, chord });
                1
            } else {
                0
            }
        }
    }
}

pub(crate) type HistoryCollector = Arc<parking_lot::Mutex<(Vec<veil_engine::HistoryEntry>, usize)>>;

wrap_navigation_entry_visitor! {
    struct HistoryVisitor {
        out: HistoryCollector,
    }

    impl NavigationEntryVisitor {
        fn visit(
            &self,
            entry: Option<&mut NavigationEntry>,
            current: ::std::os::raw::c_int,
            index: ::std::os::raw::c_int,
            _total: ::std::os::raw::c_int,
        ) -> ::std::os::raw::c_int {
            if let Some(e) = entry.filter(|e| e.is_valid() != 0) {
                let mut out = self.out.lock();
                out.0.push(veil_engine::HistoryEntry { title: filter::userfree(e.title()), url: filter::userfree(e.url()) });
                if current != 0 {
                    out.1 = usize::try_from(index).unwrap_or(0);
                }
            }
            1
        }
    }
}

pub(crate) fn new_history_visitor(out: HistoryCollector) -> NavigationEntryVisitor {
    HistoryVisitor::new(out)
}

wrap_string_visitor! {
    struct SourceVisitor {
        shared: Arc<Shared>,
        id: ViewId,
        url: String,
    }

    impl CefStringVisitor {
        fn visit(&self, string: Option<&CefString>) {
            let html = string.map(|s| s.to_string()).unwrap_or_default();
            tracing::debug!(view = ?self.id, bytes = html.len(), "page source");
            self.shared.emit(EngineEvent::PageSource { id: self.id, url: self.url.clone(), html });
        }
    }
}

/// Answers `GetPageSource`: CEF calls `visit` once, on the UI thread.
pub(crate) fn new_source_visitor(shared: Arc<Shared>, id: ViewId, url: String) -> CefStringVisitor {
    SourceVisitor::new(shared, id, url)
}

pub(crate) fn new_copy_image_callback(owner: isize) -> DownloadImageCallback {
    CopyImageDownloaded::new(owner)
}

pub(crate) fn new_devtools_client(shared: Arc<Shared>, id: ViewId) -> Client {
    DevToolsClient::new(shared, id)
}

wrap_life_span_handler! {
    struct DevToolsLifeSpan {
        shared: Arc<Shared>,
        id: ViewId,
    }

    impl LifeSpanHandler {
        fn on_after_created(&self, browser: Option<&mut Browser>) {
            if let Some(b) = browser
                && let Some(h) = b.host()
            {
                tracing::debug!(view = ?self.id, "devtools on_after_created");
                tracing::debug!(browser = b.identifier(), popup = b.is_popup(), "devtools browser identity");
                state::devtools_created(self.id, h.window_handle().0 as isize, b.clone());
            }
        }

        // Child window: destroy only our own window (see VeilLifeSpan::do_close).
        fn do_close(&self, browser: Option<&mut Browser>) -> ::std::os::raw::c_int {
            tracing::debug!(view = ?self.id, "devtools do_close");
            if let Some(h) = browser.and_then(|b| b.host()) {
                let mut task = DestroyBrowserWindow::new(h.window_handle().0 as isize);
                post_task(ThreadId::UI, Some(&mut task));
            }
            1
        }

        fn on_before_close(&self, _browser: Option<&mut Browser>) {
            state::devtools_closed(&self.shared, self.id);
        }
    }
}

wrap_context_menu_handler! {
    struct VeilContextMenu {
        shared: Arc<Shared>,
        id: ViewId,
    }

    impl ContextMenuHandler {
        // VEIL draws its own menu (D-016): keep the callback until the UI answers.
        fn run_context_menu(
            &self,
            browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            params: Option<&mut ContextMenuParams>,
            _model: Option<&mut MenuModel>,
            callback: Option<&mut RunContextMenuCallback>,
        ) -> ::std::os::raw::c_int {
            tracing::info!(view = ?self.id, "run_context_menu");
            let (Some(b), Some(p), Some(cb)) = (browser, params, callback) else { return 0 };
            state::context_menu_requested(&self.shared, self.id, b, p, cb.clone());
            1
        }
    }
}

wrap_download_image_callback! {
    struct FaviconDownloaded {
        shared: Arc<Shared>,
        id: ViewId,
    }

    impl DownloadImageCallback {
        fn on_download_image_finished(
            &self,
            _image_url: Option<&CefString>,
            _http_status_code: ::std::os::raw::c_int,
            image: Option<&mut Image>,
        ) {
            tracing::debug!(view = ?self.id, status = _http_status_code, has_image = image.is_some(), "favicon download finished");
            let Some(image) = image else { return };
            if image.is_empty() != 0 {
                return;
            }
            // CEF already filtered/resized to <= 64 DIP; take the 1x representation
            // as unpremultiplied RGBA.
            let (mut w, mut h) = (0, 0);
            let Some(bin) = image.as_bitmap(1.0, ColorType::RGBA_8888, AlphaType::POSTMULTIPLIED, Some(&mut w), Some(&mut h))
            else {
                return;
            };
            let (Ok(width), Ok(height)) = (u32::try_from(w), u32::try_from(h)) else { return };
            let n = bin.size();
            if width == 0 || height == 0 || width > 128 || height > 128 || n != (width * height * 4) as usize {
                return;
            }
            let mut buf = vec![0u8; n];
            if bin.data(Some(&mut buf), 0) != n {
                return;
            }
            tracing::debug!(view = ?self.id, width, height, "favicon image downloaded");
            self.shared.emit(EngineEvent::FaviconImage { id: self.id, width, height, rgba: Arc::from(buf) });
        }
    }
}

wrap_download_image_callback! {
    // "Copy image": decode the downloaded image and put it on the clipboard.
    struct CopyImageDownloaded {
        owner: isize,
    }

    impl DownloadImageCallback {
        fn on_download_image_finished(
            &self,
            _image_url: Option<&CefString>,
            _http_status_code: ::std::os::raw::c_int,
            image: Option<&mut Image>,
        ) {
            let Some(image) = image else { return };
            if image.is_empty() != 0 {
                return;
            }
            let (mut w, mut h) = (0, 0);
            let Some(bin) = image.as_bitmap(1.0, ColorType::BGRA_8888, AlphaType::POSTMULTIPLIED, Some(&mut w), Some(&mut h))
            else {
                return;
            };
            let n = bin.size();
            if w <= 0 || h <= 0 || n != (w as usize) * (h as usize) * 4 {
                return;
            }
            let mut buf = vec![0u8; n];
            if bin.data(Some(&mut buf), 0) != n {
                return;
            }
            if !win::copy_image_to_clipboard(self.owner, w, h, &buf) {
                tracing::warn!("copy image: clipboard write failed");
            }
        }
    }
}

wrap_download_handler! {
    struct VeilDownload {
        shared: Arc<Shared>,
        view: Option<ViewId>,
    }

    impl DownloadHandler {
        fn can_download(
            &self,
            _browser: Option<&mut Browser>,
            _url: Option<&CefString>,
            _request_method: Option<&CefString>,
        ) -> ::std::os::raw::c_int {
            1
        }

        // The UI picks the path (D-014): hold the callback until StartDownload.
        fn on_before_download(
            &self,
            _browser: Option<&mut Browser>,
            download_item: Option<&mut DownloadItem>,
            suggested_name: Option<&CefString>,
            callback: Option<&mut BeforeDownloadCallback>,
        ) -> ::std::os::raw::c_int {
            let (Some(item), Some(cb)) = (download_item, callback) else { return 0 };
            state::download_requested(&self.shared, self.view, item, s(suggested_name), cb.clone());
            1
        }

        fn on_download_updated(
            &self,
            _browser: Option<&mut Browser>,
            download_item: Option<&mut DownloadItem>,
            callback: Option<&mut DownloadItemCallback>,
        ) {
            if let Some(item) = download_item {
                state::download_updated(&self.shared, item, callback.map(|c| c.clone()));
            }
        }
    }
}

wrap_permission_handler! {
    struct VeilPermissions {
        shared: Arc<Shared>,
        id: ViewId,
    }

    impl PermissionHandler {
        // Camera / microphone / screen capture: held until the UI answers (D-015).
        fn on_request_media_access_permission(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            requesting_origin: Option<&CefString>,
            requested_permissions: u32,
            callback: Option<&mut MediaAccessCallback>,
        ) -> ::std::os::raw::c_int {
            let Some(cb) = callback else { return 0 };
            state::permission_media(&self.shared, self.id, s(requesting_origin), requested_permissions, cb.clone());
            1
        }

        // Every other permission prompt: held until the UI answers; unknown
        // permission kinds are denied immediately.
        fn on_show_permission_prompt(
            &self,
            _browser: Option<&mut Browser>,
            prompt_id: u64,
            requesting_origin: Option<&CefString>,
            requested_permissions: u32,
            callback: Option<&mut PermissionPromptCallback>,
        ) -> ::std::os::raw::c_int {
            let Some(cb) = callback else { return 0 };
            state::permission_prompt(&self.shared, self.id, s(requesting_origin), requested_permissions, prompt_id, cb.clone());
            1
        }

        fn on_dismiss_permission_prompt(
            &self,
            _browser: Option<&mut Browser>,
            prompt_id: u64,
            _result: PermissionRequestResult,
        ) {
            state::permission_dismissed(&self.shared, self.id, prompt_id);
        }
    }
}

// A detached frame's page activity no longer counts (D-039).
wrap_frame_handler! {
    struct VeilFrames {
        shared: Arc<Shared>,
        id: ViewId,
    }

    impl FrameHandler {
        fn on_frame_detached(&self, _browser: Option<&mut Browser>, frame: Option<&mut Frame>) {
            if let Some(frame) = frame {
                crate::activity::frame_reset(&self.shared, self.id, frame);
            }
        }
    }
}
