//! CEF-UI-thread-only state. Nothing in here may be touched from another thread;
//! the thread-local enforces it structurally.
//!
//! Re-entrancy rule: never call into CEF while `STATE` is borrowed (CEF may call
//! back into our handlers synchronously). Clone what you need out, drop the
//! borrow, then call CEF.

use std::{cell::RefCell, collections::HashMap, time::{Duration, Instant}};

use cef::*;
use veil_engine::{
    ContextMenuAction, ContextMenuId, ContextMenuInfo, CreateView, DownloadId, DownloadState, EngineCommand,
    EngineEvent, PermissionRequestId, PhysicalRect, StorageContext, ViewId,
};

use crate::{client::new_client, engine::Shared, win};

/// Extra switches for the browser process. Every entry must be justified in
/// docs/SECURITY.md or docs/DECISIONS.md. Nothing here may weaken security.
pub(crate) const BROWSER_SWITCHES: &[(&str, Option<&str>)] = &[
    // Chromium's built-in extensions that run a background page or service worker are not
    // loaded. In this CEF build that is only "Gemini in Chrome" (no VEIL UI uses it), whose
    // service worker started an extension renderer (~20 MB) at every launch. The PDF viewer
    // has no background page and stays. docs/PERFORMANCE.md 2026-12-11, SECURITY.md §1.
    ("disable-component-extensions-with-background-pages", None),
];

#[derive(Default)]
struct View {
    browser: Option<Browser>,
    /// Commands received before the browser finished creating.
    pending: Vec<EngineCommand>,
    storage: Option<StorageContext>,
    close_requested: bool,
    last_progress: f64,
    /// Occluded rects (view-relative physical px), re-applied after resizes.
    occlusion: Vec<PhysicalRect>,
    /// Docked DevTools: opening requested / HWND of the DevTools browser.
    devtools_open: bool,
    devtools_hwnd: Option<isize>,
    /// Last bounds the UI asked for. CEF ignores the child rect of an Alloy DevTools
    /// window, so it is applied again once the window exists.
    devtools_bounds: Option<PhysicalRect>,
    /// Plain child window owned by us that parents the DevTools browser, so CEF never
    /// repositions the VEIL top-level window.
    devtools_host: Option<isize>,
    /// Top-level window and its rect before DevTools opened (restored if it moved).
    devtools_toplevel: Option<(isize, (i32, i32, i32, i32))>,
    /// The DevTools browser itself. `close_dev_tools` on the inspected browser also
    /// closes the inspected browser in this CEF build, so it is closed directly.
    devtools_browser: Option<Browser>,
}

/// One download known to the engine. CEF callbacks live here (UI thread only).
struct DownloadEntry {
    /// Held until the UI answers `StartDownload`; dropping it cancels the download.
    before: Option<BeforeDownloadCallback>,
    item_cb: Option<DownloadItemCallback>,
    last_emit: Option<(Instant, DownloadState)>,
}

enum PendingKind {
    Media(MediaAccessCallback, u32),
    Prompt(PermissionPromptCallback, u64),
}

struct PendingMenu {
    view: ViewId,
    callback: RunContextMenuCallback,
    link_url: Option<String>,
    media_url: Option<String>,
    misspelled: String,
    suggestions: Vec<String>,
}

struct PendingPermission {
    view: ViewId,
    kind: PendingKind,
}

#[derive(Default)]
struct State {
    downloads: HashMap<u32, DownloadEntry>,
    permissions: HashMap<PermissionRequestId, PendingPermission>,
    next_permission: u64,
    menus: HashMap<ContextMenuId, PendingMenu>,
    next_menu: u64,
    views: HashMap<ViewId, View>,
    contexts: HashMap<StorageContext, RequestContext>,
    closing_all: bool,
}

/// Number of page context menus whose CEF callback is still pending (mirrors `State::menus`;
/// readable from any thread for the dev test hooks).
static PENDING_MENUS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

pub(crate) fn pending_menus() -> usize {
    PENDING_MENUS.load(std::sync::atomic::Ordering::Relaxed)
}

fn note_menus(s: &State) {
    PENDING_MENUS.store(s.menus.len(), std::sync::atomic::Ordering::Relaxed);
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

fn browser_of(id: ViewId) -> Option<Browser> {
    STATE.with_borrow(|s| s.views.get(&id).and_then(|v| v.browser.clone()))
}

fn host_of(id: ViewId) -> Option<BrowserHost> {
    browser_of(id).and_then(|b| b.host())
}

pub(crate) fn apply(shared: &std::sync::Arc<Shared>, cmd: EngineCommand) {
    // Commands for a view whose browser is still being created are deferred.
    if let Some(id) = command_target(&cmd) {
        let deferred = STATE.with_borrow_mut(|s| match s.views.get_mut(&id) {
            Some(v) if v.browser.is_none() => {
                if matches!(cmd, EngineCommand::CloseView(_)) {
                    v.close_requested = true;
                } else {
                    v.pending.push(cmd.clone());
                }
                true
            }
            Some(_) => false,
            None => {
                tracing::debug!(?id, ?cmd, "command for unknown view ignored");
                true
            }
        });
        if deferred {
            return;
        }
    }

    match cmd {
        EngineCommand::CreateView(cv) => create_view(shared, cv),
        EngineCommand::Navigate { id, url } => {
            if let Some(frame) = browser_of(id).and_then(|b| b.main_frame()) {
                frame.load_url(Some(&CefString::from(url.as_str())));
            }
        }
        EngineCommand::GoBack(id) => browser_of(id).inspect(|b| b.go_back()).map(drop).unwrap_or(()),
        EngineCommand::GoForward(id) => browser_of(id).inspect(|b| b.go_forward()).map(drop).unwrap_or(()),
        EngineCommand::Reload { id, ignore_cache } => {
            if let Some(b) = browser_of(id) {
                if ignore_cache { b.reload_ignore_cache() } else { b.reload() }
            }
        }
        EngineCommand::Stop(id) => browser_of(id).inspect(|b| b.stop_load()).map(drop).unwrap_or(()),
        EngineCommand::SetBounds { id, bounds } => {
            tracing::trace!(?id, ?bounds, "SetBounds");
            if let Some(h) = host_of(id) {
                let hwnd = h.window_handle().0 as isize;
                win::set_bounds(hwnd, bounds);
                h.notify_move_or_resize_started();
                // The region is in window coordinates of the old size: rebuild it.
                let rects = STATE.with_borrow(|s| s.views.get(&id).map(|v| v.occlusion.clone()).unwrap_or_default());
                if !rects.is_empty() {
                    win::set_occlusion(hwnd, &rects);
                }
            }
        }
        EngineCommand::SetVisible { id, visible } => {
            if let Some(h) = host_of(id) {
                win::set_visible(h.window_handle().0 as isize, visible);
                h.was_hidden((!visible) as i32);
            }
        }
        EngineCommand::Focus(id) => host_of(id).inspect(|h| h.set_focus(1)).map(drop).unwrap_or(()),
        EngineCommand::Blur(id) => host_of(id).inspect(|h| h.set_focus(0)).map(drop).unwrap_or(()),
        EngineCommand::SetZoom { id, level } => {
            host_of(id).inspect(|h| h.set_zoom_level(level.clamp(-7.6, 8.8))).map(drop).unwrap_or(())
        }
        EngineCommand::Find { id, text, forward, match_case, find_next } => {
            if let Some(h) = host_of(id) {
                h.find(Some(&CefString::from(text.as_str())), forward as i32, match_case as i32, find_next as i32);
            }
        }
        EngineCommand::StopFinding { id, clear_selection } => {
            host_of(id).inspect(|h| h.stop_finding(clear_selection as i32)).map(drop).unwrap_or(())
        }
        EngineCommand::ShowDevTools(id) => {
            if let Some(h) = host_of(id) {
                let owner = win::root_window(h.window_handle().0 as isize);
                let info = WindowInfo {
                    runtime_style: RuntimeStyle::ALLOY,
                    ..Default::default()
                }
                .set_as_popup(sys::HWND(owner as *mut _), "Developer Tools — Unlisted");
                h.show_dev_tools(Some(&info), None, None, None);
            }
        }
        EngineCommand::Print(id) => host_of(id).inspect(|h| h.print()).map(drop).unwrap_or(()),
        EngineCommand::SetAudioMuted { id, muted } => {
            host_of(id).inspect(|h| h.set_audio_muted(muted as i32)).map(drop).unwrap_or(())
        }
        EngineCommand::CloseView(id) => close_view(id),
        EngineCommand::SetShortcuts(_) => {} // handled in CefEngine::send
        EngineCommand::SetOcclusion { id, rects } => {
            STATE.with_borrow_mut(|s| {
                if let Some(v) = s.views.get_mut(&id) {
                    v.occlusion = rects.clone();
                }
            });
            if let Some(h) = host_of(id) {
                win::set_occlusion(h.window_handle().0 as isize, &rects);
            }
        }
        EngineCommand::SetViewInputEnabled { id, enabled } => {
            if let Some(h) = host_of(id) {
                win::set_input_enabled(h.window_handle().0 as isize, enabled);
            }
        }
        EngineCommand::StartDownload { download, path } => start_download(download, &path),
        EngineCommand::PauseDownload(d) => {
            if let Some(cb) = download_item_cb(d) {
                cb.pause();
            }
        }
        EngineCommand::ResumeDownload(d) => {
            if let Some(cb) = download_item_cb(d) {
                cb.resume();
            }
        }
        EngineCommand::CancelDownload(d) => cancel_download(shared, d),
        EngineCommand::RespondPermission { request, allow } => respond_permission(request, allow),
        EngineCommand::ShowDevToolsDocked { id, parent, bounds, inspect } => {
            show_devtools_docked(shared, id, parent, bounds, inspect)
        }
        EngineCommand::SetDevToolsBounds { id, bounds } => {
            let (host, h) = STATE.with_borrow_mut(|s| {
                s.views.get_mut(&id).map_or((None, None), |v| {
                    v.devtools_bounds = Some(bounds);
                    (v.devtools_host, v.devtools_hwnd)
                })
            });
            place_devtools(host, h, bounds);
        }
        EngineCommand::CloseDevTools(id) => {
            // CEF's own close paths (`close_dev_tools`, `close_browser`) end up posting WM_CLOSE
            // to the VEIL top-level window for this child DevTools browser (do_close is not
            // consulted), which quits the app. Destroy the DevTools window directly instead:
            // that ends the browser and triggers on_before_close.
            let (dt, host_win) = STATE.with_borrow(|s| {
                s.views.get(&id).map_or((None, None), |v| (v.devtools_hwnd, v.devtools_host))
            });
            if let Some(h) = dt {
                win::detach_to_graveyard(h, host_win);
                win::destroy(h);
            } else if let Some(h) = host_of(id) {
                h.close_dev_tools();
            }
        }
        EngineCommand::ContextMenuAction { menu, action } => context_menu_action(menu, action),
        EngineCommand::ForgetSite { storage, host, origins } => {
            let ctx = if matches!(storage, StorageContext::Private(_)) {
                STATE.with_borrow(|s| s.contexts.get(&storage).cloned())
            } else {
                request_context_for(shared, &storage)
            };
            let browsers: Vec<Browser> = STATE.with_borrow(|s| {
                s.views.values().filter(|v| v.storage.as_ref() == Some(&storage)).filter_map(|v| v.browser.clone()).collect()
            });
            if let Some(ctx) = ctx {
                crate::forget::run(&ctx, &storage, &host, &origins, &browsers);
            }
        }
        EngineCommand::ClearBrowsingData { storage, spec, request } => {
            // A private context that was never created holds nothing; persistent profiles are
            // created on demand (their data lives on disk).
            let ctx = if matches!(storage, StorageContext::Private(_)) {
                STATE.with_borrow(|s| s.contexts.get(&storage).cloned())
            } else {
                request_context_for(shared, &storage)
            };
            let browsers: Vec<Browser> = STATE.with_borrow(|s| {
                s.views
                    .values()
                    .filter(|v| v.storage.as_ref() == Some(&storage))
                    .filter_map(|v| v.browser.clone())
                    .collect()
            });
            let views: Vec<(BrowserHost, String)> = browsers
                .into_iter()
                .filter_map(|b| {
                    let url = crate::filter::userfree(b.main_frame()?.url());
                    Some((b.host()?, url))
                })
                .collect();
            crate::clear_data::run(shared, request, &spec, ctx, views);
        }
        EngineCommand::GetNavigationHistory(id) => {
            if let Some(host) = host_of(id) {
                let (entries, current) = navigation_entries(&host);
                shared.emit(EngineEvent::NavigationHistory { id, entries, current });
            }
        }
        EngineCommand::GoToHistoryOffset { id, offset } => go_to_history_offset(id, offset),
        EngineCommand::GetPageSource(id) => {
            if let Some(frame) = browser_of(id).and_then(|b| b.main_frame()) {
                let url = crate::filter::userfree(frame.url());
                let mut visitor = crate::client::new_source_visitor(shared.clone(), id, url);
                frame.source(Some(&mut visitor));
            }
        }
        EngineCommand::SavePage(id) => {
            if let Some(host) = host_of(id) {
                if host.can_execute_chrome_command(sys::IDC_SAVE_PAGE) != 0 {
                    host.execute_chrome_command(sys::IDC_SAVE_PAGE, WindowOpenDisposition::CURRENT_TAB);
                } else {
                    tracing::warn!(?id, "SavePage: IDC_SAVE_PAGE not executable for this view");
                }
            }
        }
        EngineCommand::SetShields(cfg) => crate::shields::configure(shared, cfg),
        EngineCommand::DetectLanguage(id) => {
            if let Some(b) = browser_of(id) {
                crate::translate::detect(&b);
            }
        }
        EngineCommand::TranslatePage { id, models } => {
            if let Some(b) = browser_of(id) {
                crate::translate::translate(shared, id, &b, models);
            }
        }
        EngineCommand::ShowOriginal(id) => {
            if let Some(b) = browser_of(id) {
                crate::translate::show_original(&b, id);
            }
        }
        EngineCommand::SetPrivacy(cfg) => {
            *shared.privacy.lock() = cfg.clone();
            // Clone the contexts out: never call into CEF while STATE is borrowed.
            let contexts: Vec<(StorageContext, RequestContext)> =
                STATE.with_borrow(|s| s.contexts.iter().map(|(k, v)| (k.clone(), v.clone())).collect());
            for (storage, ctx) in contexts {
                crate::privacy::apply(&ctx, &cfg, &format!("{storage:?}"));
            }
        }
        EngineCommand::CloseAll => {
            let ids: Vec<ViewId> = STATE.with_borrow_mut(|s| {
                s.closing_all = true;
                s.views.keys().copied().collect()
            });
            // The hidden translation view closes too: CEF must not shut down with it open.
            crate::translate::shutdown();
            if ids.is_empty() {
                all_closed_if_done(shared);
            }
            for id in ids {
                close_view(id);
            }
        }
    }
}

fn command_target(cmd: &EngineCommand) -> Option<ViewId> {
    use EngineCommand::*;
    match cmd {
        ShowDevToolsDocked { .. } | SetDevToolsBounds { .. } | CloseDevTools(_) | ContextMenuAction { .. } | ClearBrowsingData { .. } | ForgetSite { .. } => None,
        GetNavigationHistory(id) | SavePage(id) | GetPageSource(id) | GoToHistoryOffset { id, .. } => Some(*id),
        DetectLanguage(id) | TranslatePage { id, .. } | ShowOriginal(id) => Some(*id),
        CreateView(_) | CloseAll | SetShortcuts(_) | SetPrivacy(_) | SetShields(_) | StartDownload { .. } | PauseDownload(_)
        | ResumeDownload(_) | CancelDownload(_) | RespondPermission { .. } => None,
        Navigate { id, .. } | Reload { id, .. } | SetBounds { id, .. } | SetVisible { id, .. }
        | SetZoom { id, .. } | Find { id, .. } | StopFinding { id, .. } | SetAudioMuted { id, .. } | SetOcclusion { id, .. }
        | SetViewInputEnabled { id, .. } => Some(*id),
        GoBack(id) | GoForward(id) | Stop(id) | Focus(id) | Blur(id) | ShowDevTools(id) | Print(id)
        | CloseView(id) => Some(*id),
    }
}

fn request_context_for(shared: &std::sync::Arc<Shared>, storage: &StorageContext) -> Option<RequestContext> {
    if let Some(ctx) = STATE.with_borrow(|s| s.contexts.get(storage).cloned()) {
        return Some(ctx);
    }
    let ctx = match storage {
        // The default profile is the global context (Settings.cache_path).
        StorageContext::Profile(name) if *name == shared.default_profile => {
            request_context_get_global_context()
        }
        StorageContext::Profile(name) => {
            // Profile names are validated by veil-profiles; defend anyway: a single
            // path component, no traversal.
            if name.is_empty() || name.contains(['/', '\\', ':']) || name == "." || name == ".." {
                tracing::error!(name, "rejected invalid profile name");
                return None;
            }
            let path = shared.user_data_root.join(name);
            let _ = std::fs::create_dir_all(&path);
            let settings = RequestContextSettings {
                cache_path: CefString::from(path.to_string_lossy().as_ref()),
                ..Default::default()
            };
            let mut handler = crate::privacy::ContextInit::new(shared.clone(), format!("{storage:?}"));
            request_context_create_context(Some(&settings), Some(&mut handler))
        }
        // Empty cache_path => in-memory ("incognito") context; nothing is written to disk.
        StorageContext::Private(_) => {
            let mut handler = crate::privacy::ContextInit::new(shared.clone(), format!("{storage:?}"));
            request_context_create_context(Some(&RequestContextSettings::default()), Some(&mut handler))
        }
    }?;
    let cfg = shared.privacy.lock().clone();
    crate::privacy::apply(&ctx, &cfg, &format!("{storage:?}"));
    crate::shields::new_context(&ctx);
    STATE.with_borrow_mut(|s| s.contexts.insert(storage.clone(), ctx.clone()));
    Some(ctx)
}

/// Every storage context created so far (UI thread).
pub(crate) fn all_contexts() -> Vec<RequestContext> {
    STATE.with_borrow(|s| s.contexts.values().cloned().collect())
}

/// Every tab's browser (UI thread).
pub(crate) fn all_browsers() -> Vec<Browser> {
    STATE.with_borrow(|s| s.views.values().filter_map(|v| v.browser.clone()).collect())
}

pub(crate) fn browser(id: ViewId) -> Option<Browser> {
    browser_of(id)
}

fn create_view(shared: &std::sync::Arc<Shared>, cv: CreateView) {
    let CreateView { id, parent, bounds, url, visible, storage } = cv;
    if STATE.with_borrow(|s| s.views.contains_key(&id)) {
        tracing::error!(?id, "duplicate view id");
        return;
    }
    let Some(mut context) = request_context_for(shared, &storage) else {
        shared.emit(EngineEvent::LoadError { id, code: -1, text: "Invalid storage context".into(), url });
        return;
    };

    let mut info = WindowInfo { runtime_style: RuntimeStyle::ALLOY, ..Default::default() }
        .set_as_child(sys::HWND(parent.0 as *mut _), &to_cef_rect(bounds));
    if !visible {
        info.style &= !win::WS_VISIBLE_BITS;
    }
    let browser_settings = BrowserSettings {
        background_color: 0, // inherit Settings.background_color
        ..Default::default()
    };
    let mut client = new_client(shared.clone(), id);

    STATE.with_borrow_mut(|s| {
        s.views.insert(id, View { storage: Some(storage), last_progress: 0.0, ..Default::default() })
    });
    let ok = browser_host_create_browser(
        Some(&info),
        Some(&mut client),
        Some(&CefString::from(url.as_str())),
        Some(&browser_settings),
        None,
        Some(&mut context),
    );
    if ok != 1 {
        STATE.with_borrow_mut(|s| s.views.remove(&id));
        shared.emit(EngineEvent::LoadError { id, code: -2, text: "Failed to create browser".into(), url });
    }
}

fn close_view(id: ViewId) {
    let host = STATE.with_borrow_mut(|s| {
        let v = s.views.get_mut(&id)?;
        v.close_requested = true;
        v.browser.as_ref().and_then(|b| b.host())
    });
    // Not yet created: on_after_created will close it.
    if let Some(h) = host {
        h.close_browser(0);
    }
}

fn to_cef_rect(r: PhysicalRect) -> Rect {
    Rect { x: r.x, y: r.y, width: r.width.max(0), height: r.height.max(0) }
}

// ---- Called from handlers (CEF UI thread) ----

pub(crate) fn on_after_created(shared: &std::sync::Arc<Shared>, id: ViewId, browser: Browser) {
    let (pending, close, storage) = STATE.with_borrow_mut(|s| match s.views.get_mut(&id) {
        Some(v) => {
            v.browser = Some(browser.clone());
            (std::mem::take(&mut v.pending), v.close_requested, v.storage.clone())
        }
        None => (Vec::new(), true, None),
    });
    if let Some(storage) = &storage {
        crate::forget::flush(storage, &browser);
    }
    shared.emit(EngineEvent::ViewCreated(id));
    if close {
        close_view(id);
        return;
    }
    for cmd in pending {
        apply(shared, cmd);
    }
}

/// True when `browser` is the view's docked DevTools browser rather than the tab itself.
pub(crate) fn is_devtools_browser(id: ViewId, browser: &Browser) -> bool {
    let main = browser_of(id);
    let dev = STATE.with_borrow(|s| s.views.get(&id).and_then(|v| v.devtools_browser.clone()));
    let bid = browser.identifier();
    dev.is_some_and(|d| d.identifier() == bid) && main.is_none_or(|m| m.identifier() != bid)
}

/// Window handle of the view's browser, for the handler to destroy on close.
pub(crate) fn view_hwnd(id: ViewId) -> Option<isize> {
    host_of(id).map(|h| h.window_handle().0 as isize)
}

// ---- Context menu (D-016) ----

/// `run_context_menu`: keep the callback, describe what is under the pointer.
pub(crate) fn context_menu_requested(
    shared: &Shared,
    view: ViewId,
    browser: &Browser,
    params: &ContextMenuParams,
    callback: RunContextMenuCallback,
) {
    use crate::filter::userfree;
    use sys::cef_context_menu_edit_state_flags_t as F;
    let scale = host_of(view).map_or(1.0, |h| win::scale_factor(h.window_handle().0 as isize));
    let non_empty = |s: String| (!s.is_empty()).then_some(s);
    let link_url = non_empty(userfree(params.unfiltered_link_url())).or_else(|| non_empty(userfree(params.link_url())));
    let media = params.media_type();
    let is_image = media == ContextMenuMediaType::IMAGE;
    let is_media = is_image || media == ContextMenuMediaType::VIDEO || media == ContextMenuMediaType::AUDIO;
    let media_url = if is_media { non_empty(userfree(params.source_url())) } else { None };
    let flags = u32::try_from(params.edit_state_flags().as_ref().0).unwrap_or(0);
    let has = |bit: F| flags & bit.0 as u32 != 0;
    let misspelled = userfree(params.misspelled_word());
    let suggestions = if misspelled.is_empty() {
        Vec::new()
    } else {
        let mut list = CefStringList::default();
        params.dictionary_suggestions(Some(&mut list));
        crate::ffi::strings(&mut list, 5)
    };
    let info = ContextMenuInfo {
        x: (f64::from(params.xcoord()) * scale).round() as i32,
        y: (f64::from(params.ycoord()) * scale).round() as i32,
        page_url: userfree(params.page_url()),
        link_url: link_url.clone(),
        media_url: media_url.clone(),
        is_image,
        selection_text: userfree(params.selection_text()),
        is_editable: params.is_editable() != 0,
        can_undo: has(F::CM_EDITFLAG_CAN_UNDO),
        can_redo: has(F::CM_EDITFLAG_CAN_REDO),
        can_cut: has(F::CM_EDITFLAG_CAN_CUT),
        can_copy: has(F::CM_EDITFLAG_CAN_COPY),
        can_paste: has(F::CM_EDITFLAG_CAN_PASTE),
        can_delete: has(F::CM_EDITFLAG_CAN_DELETE),
        can_select_all: has(F::CM_EDITFLAG_CAN_SELECT_ALL),
        can_go_back: browser.can_go_back() != 0,
        can_go_forward: browser.can_go_forward() != 0,
        misspelled_word: misspelled.clone(),
        suggestions: suggestions.clone(),
        title_text: userfree(params.title_text()),
        // CEF's ContextMenuParams exposes no link text: stays empty.
        link_text: String::new(),
    };
    let (menu, stale) = STATE.with_borrow_mut(|s| {
        // A view has at most one pending menu: an older callback the UI never answered is
        // cancelled here, so a lost Dismiss can never block later right-clicks (the "right-click works once" bug).
        let old: Vec<ContextMenuId> = s.menus.iter().filter(|(_, m)| m.view == view).map(|(id, _)| *id).collect();
        let stale: Vec<PendingMenu> = old.iter().filter_map(|id| s.menus.remove(id)).collect();
        s.next_menu += 1;
        let id = ContextMenuId(s.next_menu);
        s.menus.insert(id, PendingMenu { view, callback, link_url, media_url, misspelled, suggestions });
        note_menus(s);
        (id, stale)
    });
    for m in stale {
        tracing::warn!(?view, "stale context menu callback cancelled");
        m.callback.cancel();
    }
    shared.emit(EngineEvent::ContextMenuRequested { id: view, menu, info: Box::new(info) });
}

/// Back/forward list of a view. CEF visits entries synchronously on the UI thread.
fn navigation_entries(host: &BrowserHost) -> (Vec<veil_engine::HistoryEntry>, usize) {
    let out: crate::client::HistoryCollector = Default::default();
    let mut visitor = crate::client::new_history_visitor(out.clone());
    host.navigation_entries(Some(&mut visitor), 0);
    let g = out.lock();
    (g.0.clone(), g.1)
}

/// CEF 158 has no "go to index" API. +-1 maps to the exact native back/forward; a larger
/// jump loads the target entry's URL (a normal navigation: the forward list is replaced).
/// No JavaScript is injected and go_back is not repeated.
fn go_to_history_offset(id: ViewId, offset: i32) {
    let (Some(browser), Some(host)) = (browser_of(id), host_of(id)) else { return };
    match offset {
        0 => {}
        -1 => browser.go_back(),
        1 => browser.go_forward(),
        _ => {
            let (entries, current) = navigation_entries(&host);
            let target = i64::try_from(current).unwrap_or(0) + i64::from(offset);
            let url = usize::try_from(target).ok().and_then(|i| entries.get(i)).map(|e| e.url.clone());
            if let (Some(url), Some(frame)) = (url, browser.main_frame()) {
                frame.load_url(Some(&CefString::from(url.as_str())));
            }
        }
    }
}

fn context_menu_action(menu: ContextMenuId, action: ContextMenuAction) {
    let Some(m) = STATE.with_borrow_mut(|s| {
        let m = s.menus.remove(&menu);
        note_menus(s);
        m
    }) else {
        tracing::debug!(?menu, "ContextMenuAction for unknown menu");
        return;
    };
    // Every action is executed through the browser/frame API; the menu callback is
    // only cancelled (CEF's own menu is never shown).
    m.callback.cancel();
    let (Some(browser), Some(host)) = (browser_of(m.view), host_of(m.view)) else { return };
    let frame = browser.focused_frame().or_else(|| browser.main_frame());
    match action {
        ContextMenuAction::Back => browser.go_back(),
        ContextMenuAction::Forward => browser.go_forward(),
        ContextMenuAction::Reload => browser.reload(),
        ContextMenuAction::Undo => frame.iter().for_each(|f| f.undo()),
        ContextMenuAction::Redo => frame.iter().for_each(|f| f.redo()),
        ContextMenuAction::Cut => frame.iter().for_each(|f| f.cut()),
        ContextMenuAction::Copy => frame.iter().for_each(|f| f.copy()),
        ContextMenuAction::Paste => frame.iter().for_each(|f| f.paste()),
        ContextMenuAction::PasteAsPlainText => frame.iter().for_each(|f| f.paste_and_match_style()),
        ContextMenuAction::Delete => frame.iter().for_each(|f| f.del()),
        ContextMenuAction::SelectAll => frame.iter().for_each(|f| f.select_all()),
        ContextMenuAction::Print => host.print(),
        ContextMenuAction::ViewSource => browser.main_frame().iter().for_each(|f| f.view_source()),
        ContextMenuAction::CopyImage => {
            if let Some(url) = &m.media_url {
                let owner = win::root_window(host.window_handle().0 as isize);
                let mut cb = crate::client::new_copy_image_callback(owner);
                host.download_image(Some(&CefString::from(url.as_str())), 0, 0, 0, Some(&mut cb));
            }
        }
        ContextMenuAction::ReplaceMisspelling(i) => {
            if let Some(word) = m.suggestions.get(usize::from(i)) {
                host.replace_misspelling(Some(&CefString::from(word.as_str())));
            }
        }
        ContextMenuAction::AddToDictionary => {
            if !m.misspelled.is_empty() {
                host.add_word_to_dictionary(Some(&CefString::from(m.misspelled.as_str())));
            }
        }
        ContextMenuAction::SaveLinkOrMedia => {
            if let Some(url) = m.media_url.or(m.link_url) {
                host.start_download(Some(&CefString::from(url.as_str())));
            }
        }
        // Inspect: the UI follows up with ShowDevToolsDocked; Dismiss: nothing to do.
        ContextMenuAction::Inspect | ContextMenuAction::Dismiss => {}
    }
}

// ---- Docked DevTools (D-016) ----

fn show_devtools_docked(
    shared: &std::sync::Arc<Shared>,
    id: ViewId,
    parent: veil_engine::NativeWindow,
    bounds: PhysicalRect,
    inspect: Option<(i32, i32)>,
) {
    let Some(host) = host_of(id) else { return };
    let (open, hwnd, host_win) = STATE.with_borrow(|s| {
        s.views.get(&id).map_or((false, None, None), |v| (v.devtools_open, v.devtools_hwnd, v.devtools_host))
    });
    // Inspect coordinates arrive in physical px; CEF wants DIP.
    let scale = win::scale_factor(host.window_handle().0 as isize);
    let point = inspect.map(|(x, y)| Point { x: (f64::from(x) / scale).round() as i32, y: (f64::from(y) / scale).round() as i32 });
    STATE.with_borrow_mut(|s| {
        if let Some(v) = s.views.get_mut(&id) {
            v.devtools_bounds = Some(bounds);
        }
    });
    if open {
        // Already open: move it; CEF ignores the window info and only updates the inspect point.
        place_devtools(host_win, hwnd, bounds);
        if point.is_some() {
            host.show_dev_tools(None, None, None, point.as_ref());
        }
        return;
    }
    // Own container as DevTools' parent: Chromium may move the root window of whatever
    // it is created in, which must never be the VEIL top-level window.
    let container = win::create_container(parent.0, bounds);
    let top = win::root_window(parent.0);
    let top_rect = win::window_rect(top).map(|r| (top, r));
    STATE.with_borrow_mut(|s| {
        if let Some(v) = s.views.get_mut(&id) {
            v.devtools_open = true;
            v.devtools_bounds = Some(bounds);
            v.devtools_host = container;
            v.devtools_toplevel = top_rect;
        }
    });
    let (cparent, crect) = match container {
        Some(c) => (c, PhysicalRect { x: 0, y: 0, width: bounds.width, height: bounds.height }),
        None => (parent.0, bounds),
    };
    let info = WindowInfo { runtime_style: RuntimeStyle::ALLOY, ..Default::default() }
        .set_as_child(sys::HWND(cparent as *mut _), &to_cef_rect(crect));
    tracing::debug!(?id, ?container, ?cparent, "show_dev_tools");
    let mut client = crate::client::new_devtools_client(shared.clone(), id);
    host.show_dev_tools(Some(&info), Some(&mut client), Some(&BrowserSettings::default()), point.as_ref());
}

pub(crate) fn devtools_created(id: ViewId, hwnd: isize, browser: Browser) {
    let (bounds, host, top) = STATE.with_borrow_mut(|s| {
        s.views.get_mut(&id).map_or((None, None, None), |v| {
            v.devtools_hwnd = Some(hwnd);
            v.devtools_browser = Some(browser);
            (v.devtools_bounds, v.devtools_host, v.devtools_toplevel)
        })
    });
    tracing::debug!(?id, ?bounds, "docked devtools created");
    if let Some(b) = bounds {
        place_devtools(host, Some(hwnd), b);
    }
    restore_toplevel(top);
}

/// Safety net: put the top-level window back if opening DevTools moved it.
fn restore_toplevel(top: Option<(isize, (i32, i32, i32, i32))>) {
    if let Some((h, rect)) = top
        && win::restore_window_rect(h, rect)
    {
        tracing::warn!("DevTools moved the top-level window; restored");
    }
}

/// Container takes the panel rect (parent coordinates); DevTools fills the container.
fn place_devtools(host: Option<isize>, devtools: Option<isize>, bounds: PhysicalRect) {
    match host {
        Some(c) => {
            win::set_bounds(c, bounds);
            if let Some(d) = devtools {
                win::set_bounds(d, PhysicalRect { x: 0, y: 0, width: bounds.width, height: bounds.height });
            }
        }
        None => {
            if let Some(d) = devtools {
                win::set_bounds(d, bounds);
            }
        }
    }
}

pub(crate) fn devtools_closed(shared: &Shared, id: ViewId) {
    let mut old_browser = None;
    let (was_open, host, top) = STATE.with_borrow_mut(|s| {
        s.views.get_mut(&id).map_or((false, None, None), |v| {
            v.devtools_hwnd = None;
            old_browser = v.devtools_browser.take();
            (std::mem::replace(&mut v.devtools_open, false), v.devtools_host.take(), v.devtools_toplevel.take())
        })
    });
    if let Some(h) = host {
        // Not inline: we are inside the DevTools window's own WM_DESTROY handling.
        let mut task = crate::client::new_destroy_window_task(h);
        post_task(ThreadId::UI, Some(&mut task));
    }
    restore_toplevel(top);
    drop(old_browser);
    if was_open {
        shared.emit(EngineEvent::DevToolsClosed { id });
    }
}

// ---- Downloads (D-014) ----

fn download_item_cb(d: DownloadId) -> Option<DownloadItemCallback> {
    STATE.with_borrow(|s| s.downloads.get(&d.0).and_then(|e| e.item_cb.clone()))
}

fn download_state_of(item: &DownloadItem) -> DownloadState {
    if item.is_canceled() != 0 {
        DownloadState::Cancelled
    } else if item.is_interrupted() != 0 {
        DownloadState::Interrupted
    } else if item.is_complete() != 0 {
        DownloadState::Complete
    } else if item.is_paused() != 0 {
        DownloadState::Paused
    } else {
        DownloadState::InProgress
    }
}

fn total_of(item: &DownloadItem) -> Option<u64> {
    u64::try_from(item.total_bytes()).ok().filter(|t| *t > 0)
}

/// `on_before_download`: hold the callback until the UI chooses a path.
pub(crate) fn download_requested(
    shared: &Shared,
    view: Option<ViewId>,
    item: &DownloadItem,
    suggested_name: String,
    cb: BeforeDownloadCallback,
) {
    let id = item.id();
    STATE.with_borrow_mut(|s| {
        s.downloads.insert(id, DownloadEntry { before: Some(cb), item_cb: None, last_emit: None });
    });
    shared.emit(EngineEvent::DownloadRequested {
        download: DownloadId(id),
        view,
        url: crate::filter::userfree(item.url()),
        suggested_name,
        mime: crate::filter::userfree(item.mime_type()),
        total_bytes: total_of(item),
    });
}

fn start_download(d: DownloadId, path: &str) {
    let cb = STATE.with_borrow_mut(|s| s.downloads.get_mut(&d.0).and_then(|e| e.before.take()));
    let Some(cb) = cb else {
        tracing::debug!(?d, "StartDownload for unknown or already started download");
        return;
    };
    if !std::path::Path::new(path).is_absolute() {
        // Contract violation by the caller: refuse rather than guess a location.
        tracing::warn!(?d, "StartDownload with a non-absolute path; cancelling");
        return; // dropping `cb` cancels
    }
    cb.cont(Some(&CefString::from(path)), 0);
}

fn cancel_download(shared: &Shared, d: DownloadId) {
    let (pending, item_cb) = STATE.with_borrow_mut(|s| match s.downloads.get_mut(&d.0) {
        Some(e) if e.before.is_some() => (e.before.take(), None),
        Some(e) => (None, e.item_cb.clone()),
        None => (None, None),
    });
    if let Some(cb) = pending {
        // Dropping an unanswered BeforeDownloadCallback cancels the download
        // (CEF releases it as a cancel).
        drop(cb);
        STATE.with_borrow_mut(|s| s.downloads.remove(&d.0));
        shared.emit(EngineEvent::DownloadUpdated {
            download: d,
            state: DownloadState::Cancelled,
            received_bytes: 0,
            total_bytes: None,
            bytes_per_sec: 0,
            path: None,
        });
    } else if let Some(cb) = item_cb {
        cb.cancel();
    }
}

/// `on_download_updated`: coalesced to 4/s per download plus every state change.
pub(crate) fn download_updated(shared: &Shared, item: &DownloadItem, cb: Option<DownloadItemCallback>) {
    const MIN_INTERVAL: Duration = Duration::from_millis(250);
    let id = item.id();
    let state = download_state_of(item);
    let terminal = matches!(state, DownloadState::Complete | DownloadState::Cancelled | DownloadState::Interrupted);
    let emit = STATE.with_borrow_mut(|s| {
        let e = s.downloads.entry(id).or_insert(DownloadEntry { before: None, item_cb: None, last_emit: None });
        e.item_cb = if terminal { None } else { cb };
        let due = match e.last_emit {
            Some((at, last)) => last != state || at.elapsed() >= MIN_INTERVAL,
            None => true,
        };
        if due {
            e.last_emit = Some((Instant::now(), state));
        }
        due
    });
    if emit {
        let path = crate::filter::userfree(item.full_path());
        shared.emit(EngineEvent::DownloadUpdated {
            download: DownloadId(id),
            state,
            received_bytes: u64::try_from(item.received_bytes()).unwrap_or(0),
            total_bytes: total_of(item),
            bytes_per_sec: u64::try_from(item.current_speed()).unwrap_or(0),
            path: (!path.is_empty()).then_some(path),
        });
    }
    if terminal {
        STATE.with_borrow_mut(|s| s.downloads.remove(&id));
    }
}

// ---- Permission prompts (D-015) ----

fn new_permission_id(s: &mut State) -> PermissionRequestId {
    s.next_permission += 1;
    PermissionRequestId(s.next_permission)
}

pub(crate) fn permission_media(shared: &Shared, view: ViewId, origin: String, bits: u32, cb: MediaAccessCallback) {
    let permissions = crate::permissions::media_permissions(bits);
    if permissions.is_empty() || permissions.iter().any(|p| matches!(p, veil_engine::Permission::Other(_))) {
        cb.cancel();
        shared.emit(EngineEvent::PermissionBlocked { id: view, origin, permissions });
        return;
    }
    let request = STATE.with_borrow_mut(|s| {
        let r = new_permission_id(s);
        s.permissions.insert(r, PendingPermission { view, kind: PendingKind::Media(cb, bits) });
        r
    });
    shared.emit(EngineEvent::PermissionRequested { request, id: view, origin, permissions });
}

pub(crate) fn permission_prompt(
    shared: &Shared,
    view: ViewId,
    origin: String,
    bits: u32,
    prompt_id: u64,
    cb: PermissionPromptCallback,
) {
    let permissions = crate::permissions::prompt_permissions(bits);
    if permissions.is_empty() || permissions.iter().any(|p| matches!(p, veil_engine::Permission::Other(_))) {
        cb.cont(PermissionRequestResult::DENY);
        shared.emit(EngineEvent::PermissionBlocked { id: view, origin, permissions });
        return;
    }
    let request = STATE.with_borrow_mut(|s| {
        let r = new_permission_id(s);
        s.permissions.insert(r, PendingPermission { view, kind: PendingKind::Prompt(cb, prompt_id) });
        r
    });
    shared.emit(EngineEvent::PermissionRequested { request, id: view, origin, permissions });
}

/// CEF dismissed a prompt (navigation, tab closed...): forget it.
pub(crate) fn permission_dismissed(shared: &Shared, view: ViewId, prompt_id: u64) {
    let removed = STATE.with_borrow_mut(|s| {
        let key = s
            .permissions
            .iter()
            .find(|(_, p)| p.view == view && matches!(p.kind, PendingKind::Prompt(_, id) if id == prompt_id))
            .map(|(k, _)| *k);
        key.and_then(|k| s.permissions.remove(&k).map(|p| (k, p)))
    });
    if let Some((request, _dropped)) = removed {
        shared.emit(EngineEvent::PermissionRequestDismissed { request });
    }
}

fn respond_permission(request: PermissionRequestId, allow: bool) {
    let Some(p) = STATE.with_borrow_mut(|s| s.permissions.remove(&request)) else {
        tracing::debug!(?request, "RespondPermission for unknown request");
        return;
    };
    match p.kind {
        // Grant exactly the requested media bits.
        PendingKind::Media(cb, bits) => {
            if allow {
                cb.cont(bits);
            } else {
                cb.cancel();
            }
        }
        PendingKind::Prompt(cb, _) => {
            cb.cont(if allow { PermissionRequestResult::ACCEPT } else { PermissionRequestResult::DENY })
        }
    }
}

pub(crate) fn on_before_close(shared: &Shared, id: ViewId) {
    // Prompts of a closing view can no longer be answered.
    // Pending page context menus of this view can no longer be shown: cancel them.
    let menus: Vec<PendingMenu> = STATE.with_borrow_mut(|s| {
        let keys: Vec<_> = s.menus.iter().filter(|(_, m)| m.view == id).map(|(k, _)| *k).collect();
        let removed = keys.into_iter().filter_map(|k| s.menus.remove(&k)).collect();
        note_menus(s);
        removed
    });
    for m in menus {
        m.callback.cancel();
    }
    // Removed entries are dropped after the STATE borrow ends (dropping a CEF
    // callback may call back into CEF).
    let dismissed: Vec<(PermissionRequestId, PendingPermission)> = STATE.with_borrow_mut(|s| {
        let keys: Vec<_> = s.permissions.iter().filter(|(_, p)| p.view == id).map(|(k, _)| *k).collect();
        keys.into_iter().filter_map(|k| s.permissions.remove(&k).map(|p| (k, p))).collect()
    });
    for (request, _callback) in dismissed {
        shared.emit(EngineEvent::PermissionRequestDismissed { request });
    }
    let (empty_and_closing, freed_private) = STATE.with_borrow_mut(|s| {
        let removed = s.views.remove(&id);
        // Drop in-memory contexts no longer referenced so private data is released.
        let mut freed = None;
        if let Some(StorageContext::Private(n)) = removed.and_then(|v| v.storage) {
            let still_used = s.views.values().any(|v| v.storage == Some(StorageContext::Private(n)));
            if !still_used {
                freed = s.contexts.remove(&StorageContext::Private(n));
            }
        }
        (s.views.is_empty() && s.closing_all, freed)
    });
    drop(freed_private);
    crate::translate::forget_view(id);
    shared.emit(EngineEvent::ViewClosed(id));
    if empty_and_closing {
        all_closed_if_done(shared);
    }
}

/// While closing everything: `AllViewsClosed` once no tab and no translation view is left
/// (the last of them to close calls this).
pub(crate) fn all_closed_if_done(shared: &Shared) {
    let done = STATE.with_borrow(|s| s.closing_all && s.views.is_empty());
    if done && !crate::translate::engine_open() {
        shared.emit(EngineEvent::AllViewsClosed);
    }
}

/// Coalesces progress events: only report meaningful changes.
pub(crate) fn should_report_progress(id: ViewId, progress: f64) -> bool {
    STATE.with_borrow_mut(|s| {
        let Some(v) = s.views.get_mut(&id) else { return false };
        let report = progress >= 1.0 || progress <= 0.0 || (progress - v.last_progress).abs() >= 0.05;
        if report {
            v.last_progress = progress;
        }
        report
    })
}
