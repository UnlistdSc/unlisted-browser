//! Permission prompts and remembered site decisions (D-015, D-017).
//!
//! A request is first answered from the decisions remembered for its origin (all requested
//! permissions must be remembered, with no block among them); otherwise a bubble asks. The
//! bubble has "Remember for this site", off by default (the safest choice: nothing is stored
//! unless asked). Esc and Enter on the bubble always block for this request only.
//!
//! Where decisions live: normal windows keep a cache of the profile store
//! (`StorageHandle::site_permissions`, loaded once, written through on every change);
//! private windows keep an in-memory map that is never written anywhere and is dropped when
//! the last private view closes. The two never answer each other's requests.
//!
//! Embedding API for windows (all `pub(crate)`):
//! - `set_view_private(cx, view, private)`: call when a view is created. Unknown views
//!   are treated as private (decisions stay isolated).
//! - `render_for(view, window, cx) -> Option<AnyElement>`: the bubble for the oldest pending
//!   request of `view` (320 px wide; the window anchors it). Focuses itself once.
//! - `has_pending(cx, view)`: true while a bubble should be shown.
//! - `view_closed(cx, view)`: drops that view's pending requests and privacy flag.
//! - Manager API (`decisions`, `set_decision`, `forget`, `forget_origin`, `reset_all`,
//!   `clear_for_data`): used by `veil://permissions`, the site panel and Clear browsing data.

pub(crate) mod model;

use std::collections::HashMap;
use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

use gpui::{
    AnyElement, App, FocusHandle, FontWeight, Global, InteractiveElement, KeyDownEvent, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, Window, div, prelude::*, px,
};
use veil_engine::{EngineCommand, EngineEvent, Permission, PermissionRequestId, ViewId};
use veil_storage::StorageHandle;

use crate::app::AppState;
use crate::settings_window::settings::controls::{Act, ButtonKind, button, checkbox, note};
use crate::theme::ThemeExt;
pub(crate) use model::Decision;
use model::{Decisions, Resolution, describe, title};

struct Pending {
    request: PermissionRequestId,
    view: ViewId,
    origin: String,
    permissions: Vec<Permission>,
    private: bool,
    /// The "Remember for this site" checkbox. Off by default.
    remember: bool,
    focus: Option<FocusHandle>,
    focused: bool,
}

/// A request from a normal window that arrived before the stored decisions were loaded.
struct Queued {
    request: PermissionRequestId,
    view: ViewId,
    origin: String,
    permissions: Vec<Permission>,
}

#[derive(Default, PartialEq, Eq, Clone, Copy)]
enum Load {
    #[default]
    Idle,
    Loading,
    Done,
}

#[derive(Default)]
struct PermissionPrompts {
    /// Oldest first.
    pending: Vec<Pending>,
    decisions: Decisions,
    private_views: HashMap<ViewId, bool>,
    load: Load,
    queued: Vec<Queued>,
}

impl Global for PermissionPrompts {}

fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

fn send(cx: &App, request: PermissionRequestId, allow: bool) {
    cx.global::<AppState>().engine.send(EngineCommand::RespondPermission { request, allow });
}

fn store(cx: &App) -> Option<StorageHandle> {
    cx.try_global::<AppState>().and_then(|a| a.storage.clone())
}

// ---- loading the profile's remembered decisions -------------------------------------------

/// Starts loading the profile's remembered decisions (once). Without a profile store the
/// cache is simply empty and decisions last for this session.
pub(crate) fn ensure_loaded(cx: &mut App) {
    if cx.default_global::<PermissionPrompts>().load != Load::Idle {
        return;
    }
    let Some(store) = store(cx) else {
        cx.default_global::<PermissionPrompts>().load = Load::Done;
        return;
    };
    let rx = store.site_permissions();
    cx.default_global::<PermissionPrompts>().load = Load::Loading;
    cx.spawn(async move |cx| {
        let rows = rx.recv().await.unwrap_or_default();
        cx.update(|cx| finish_load(cx, rows)).ok();
    })
    .detach();
}

fn finish_load(cx: &mut App, rows: Vec<veil_storage::SitePermission>) {
    let g = cx.default_global::<PermissionPrompts>();
    for r in rows {
        // Rows whose key is unknown (written by another version) are left alone and not used.
        if let Some(p) = model::from_key(&r.permission)
            && g.decisions.get(false, &r.origin, p).is_none()
        {
            g.decisions.set(false, &r.origin, p, r.allow, r.updated);
        }
    }
    g.load = Load::Done;
    for q in std::mem::take(&mut g.queued) {
        process_request(cx, q.request, q.view, q.origin, q.permissions);
    }
    cx.refresh_windows();
}

pub(crate) fn is_loaded(cx: &App) -> bool {
    cx.try_global::<PermissionPrompts>().is_some_and(|g| g.load == Load::Done)
}

/// Whether normal-window decisions are written to the profile store.
pub(crate) fn persistent(cx: &App) -> bool {
    store(cx).is_some()
}

// ---- engine events -------------------------------------------------------------------------

pub(crate) fn handle_event(cx: &mut App, event: EngineEvent) {
    match event {
        EngineEvent::PermissionRequested { request, id: view, origin, permissions } => {
            ensure_loaded(cx);
            let g = cx.default_global::<PermissionPrompts>();
            // Unknown views count as private: their decisions are never shared.
            let private = g.private_views.get(&view).copied().unwrap_or(true);
            if !private && g.load != Load::Done {
                g.queued.push(Queued { request, view, origin, permissions });
            } else {
                process_request(cx, request, view, origin, permissions);
            }
        }
        EngineEvent::PermissionRequestDismissed { request } => {
            let g = cx.default_global::<PermissionPrompts>();
            let before = g.pending.len();
            g.pending.retain(|p| p.request != request);
            g.queued.retain(|q| q.request != request);
            if g.pending.len() != before {
                cx.refresh_windows();
            }
        }
        _ => {}
    }
}

fn process_request(cx: &mut App, request: PermissionRequestId, view: ViewId, origin: String, permissions: Vec<Permission>) {
    let g = cx.default_global::<PermissionPrompts>();
    let private = g.private_views.get(&view).copied().unwrap_or(true);
    match g.decisions.resolve(private, &origin, &permissions) {
        Resolution::Allow => send(cx, request, true),
        Resolution::Deny => send(cx, request, false),
        Resolution::Ask => {
            g.pending.push(Pending { request, view, origin, permissions, private, remember: false, focus: None, focused: false });
            cx.refresh_windows();
        }
    }
}

pub(crate) fn set_view_private(cx: &mut App, view: ViewId, private: bool) {
    cx.default_global::<PermissionPrompts>().private_views.insert(view, private);
}

pub(crate) fn view_closed(cx: &mut App, view: ViewId) {
    let g = cx.default_global::<PermissionPrompts>();
    let was_private = g.private_views.remove(&view);
    let mut dropped: Vec<PermissionRequestId> = g.pending.iter().filter(|p| p.view == view).map(|p| p.request).collect();
    dropped.extend(g.queued.iter().filter(|q| q.view == view).map(|q| q.request));
    g.pending.retain(|p| p.view != view);
    g.queued.retain(|q| q.view != view);
    // Private decisions end with the last private view (memory only, never on disk).
    if was_private == Some(true) && !g.private_views.values().any(|p| *p) {
        g.decisions.clear(true);
    }
    for request in dropped {
        send(cx, request, false);
    }
}

pub(crate) fn has_pending(cx: &App, view: ViewId) -> bool {
    cx.try_global::<PermissionPrompts>().is_some_and(|g| g.pending.iter().any(|p| p.view == view))
}

// ---- decisions: shared by the prompt, the manager, the site panel and Clear data ---------------

/// Remembers one decision (memory, plus the profile store for normal windows).
fn remember(cx: &mut App, private: bool, origin: &str, permission: Permission, allow: bool) {
    let Some(key) = model::key(permission) else { return };
    cx.default_global::<PermissionPrompts>().decisions.set(private, origin, permission, allow, now_ms());
    if !private && let Some(s) = store(cx) {
        s.set_site_permission(&model::norm(origin), key, allow);
    }
}

/// Answers every pending request that the decisions now settle, then redraws.
fn settle(cx: &mut App) {
    let g = cx.default_global::<PermissionPrompts>();
    let mut answers = Vec::new();
    let mut still = Vec::new();
    for p in std::mem::take(&mut g.pending) {
        match g.decisions.resolve(p.private, &p.origin, &p.permissions) {
            Resolution::Allow => answers.push((p.request, true)),
            Resolution::Deny => answers.push((p.request, false)),
            Resolution::Ask => still.push(p),
        }
    }
    g.pending = still;
    for (request, allow) in answers {
        send(cx, request, allow);
    }
    cx.refresh_windows();
}

/// Decisions of one kind of window, sorted by origin.
pub(crate) fn decisions(cx: &App, private: bool) -> Vec<Decision> {
    cx.try_global::<PermissionPrompts>().map(|g| g.decisions.list(private)).unwrap_or_default()
}

/// Sets Allow or Block for one origin and permission (manager).
pub(crate) fn set_decision(cx: &mut App, private: bool, origin: &str, permission: Permission, allow: bool) {
    remember(cx, private, origin, permission, allow);
    settle(cx);
}

/// Back to "ask" for one decision. An active grant in an open page is not revoked (D-017).
pub(crate) fn forget(cx: &mut App, private: bool, origin: &str, permission: Permission) {
    let removed = cx.default_global::<PermissionPrompts>().decisions.remove(private, origin, permission);
    if removed && !private && let (Some(s), Some(key)) = (store(cx), model::key(permission)) {
        s.remove_site_permission(&model::norm(origin), Some(key));
    }
    cx.refresh_windows();
}

/// Back to "ask" for everything remembered about one origin.
pub(crate) fn forget_origin(cx: &mut App, private: bool, origin: &str) {
    cx.default_global::<PermissionPrompts>().decisions.remove_origin(private, origin);
    if !private && let Some(s) = store(cx) {
        s.remove_site_permission(&model::norm(origin), None);
    }
    cx.refresh_windows();
}

/// Forgets every remembered decision of this kind of window.
pub(crate) fn reset_all(cx: &mut App, private: bool) {
    clear_for_data(cx, private, None);
}

/// Forgets decisions changed at or after `since` (unix ms; `None` = all). Used by Clear
/// browsing data ("Site permissions") next to the engine reset.
pub(crate) fn clear_for_data(cx: &mut App, private: bool, since: Option<i64>) {
    let gone = cx.default_global::<PermissionPrompts>().decisions.clear_since(private, since);
    if !private && let Some(s) = store(cx) {
        match since {
            // Also drops rows this version cannot name.
            None => s.clear_site_permissions(),
            Some(_) => {
                for (origin, permission) in gone {
                    if let Some(key) = model::key(permission) {
                        s.remove_site_permission(&origin, Some(key));
                    }
                }
            }
        }
    }
    cx.refresh_windows();
}

/// Records the user's answer, tells the engine, and answers any other pending
/// request the new decision now settles. `buttons`: the answer came from a button (Esc and
/// Enter never remember).
fn respond(cx: &mut App, request: PermissionRequestId, allow: bool, buttons: bool) {
    let g = cx.default_global::<PermissionPrompts>();
    let Some(ix) = g.pending.iter().position(|p| p.request == request) else { return };
    let done = g.pending.remove(ix);
    if buttons && done.remember {
        for perm in &done.permissions {
            remember(cx, done.private, &done.origin, *perm, allow);
        }
    }
    send(cx, request, allow);
    settle(cx);
}

fn toggle_remember(cx: &mut App, request: PermissionRequestId) {
    if let Some(p) = cx.default_global::<PermissionPrompts>().pending.iter_mut().find(|p| p.request == request) {
        p.remember = !p.remember;
        cx.refresh_windows();
    }
}

/// The bubble for the oldest pending request of `view`.
pub(crate) fn render_for(view: ViewId, window: &mut Window, cx: &mut App) -> Option<AnyElement> {
    let p = crate::library_window::pal(cx.theme());
    let (request, origin, permissions, private, remember, handle, focused) = {
        let g = cx.try_global::<PermissionPrompts>()?;
        let pending = g.pending.iter().find(|x| x.view == view)?;
        (
            pending.request,
            pending.origin.clone(),
            pending.permissions.clone(),
            pending.private,
            pending.remember,
            pending.focus.clone(),
            pending.focused,
        )
    };
    let handle = match handle {
        Some(h) => h,
        None => {
            let h = cx.focus_handle();
            if let Some(x) = cx.default_global::<PermissionPrompts>().pending.iter_mut().find(|x| x.request == request) {
                x.focus = Some(h.clone());
            }
            h
        }
    };
    if !focused {
        // Focus once so Enter/Esc work immediately; Enter on the bubble itself means Block.
        window.focus(&handle);
        if let Some(x) = cx.default_global::<PermissionPrompts>().pending.iter_mut().find(|x| x.request == request) {
            x.focused = true;
        }
    }
    let lines = permissions.iter().filter_map(|perm| describe(*perm)).enumerate().map(|(i, text)| {
        div()
            .min_h(px(32.))
            .px(px(10.))
            .flex()
            .items_center()
            .gap(px(8.))
            .when(i > 0, |d| d.border_t_1().border_color(p.border))
            .child(div().size(px(6.)).flex_none().rounded_full().bg(p.accent))
            .child(div().text_color(p.text).child(text))
    });
    let key_handle = handle.clone();
    let block: Act = Rc::new(move |_: &mut Window, cx: &mut App| respond(cx, request, false, true));
    let allow: Act = Rc::new(move |_: &mut Window, cx: &mut App| respond(cx, request, true, true));
    let flip: Act = Rc::new(move |_: &mut Window, cx: &mut App| toggle_remember(cx, request));
    let on_key = move |ev: &KeyDownEvent, window: &mut Window, cx: &mut App| match ev.keystroke.key.as_str() {
        // Esc always blocks; Enter blocks only when the bubble itself (not a button) has focus.
        // Neither remembers the answer.
        "escape" => {
            respond(cx, request, false, false);
            cx.stop_propagation();
        }
        "enter" if key_handle.is_focused(window) => {
            respond(cx, request, false, false);
            cx.stop_propagation();
        }
        _ => {}
    };
    let label_flip = flip.clone();
    let remember_row = div()
        .flex()
        .items_center()
        .gap(px(8.))
        .child(checkbox("perm-remember", remember, true, &p, flip))
        .child(
            div()
                .id("perm-remember-label")
                .cursor_pointer()
                .text_color(p.text)
                .on_click(move |_, window, cx| label_flip(window, cx))
                .child("Remember for this site"),
        );
    let remember_hint = remember.then(|| {
        note(
            if private {
                "Forgotten when the last private window closes."
            } else {
                "Saved in this profile. Change it under Site permissions."
            },
            &p,
        )
    });
    let cfg = crate::motion::config(cx);
    let mut card = div()
        .id(("permission-prompt", request.0 as usize))
        .key_context("PermissionPrompt")
        .track_focus(&handle)
        .on_key_down(on_key)
        .w(px(344.))
        .flex()
        .flex_col()
        .gap(px(12.))
        .p(px(16.))
        .rounded(px(p.r_dialog))
        .border_1()
        .border_color(p.border)
        .bg(p.elevated)
        .text_color(p.text)
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .child(
                    div()
                        .size(px(28.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(veil_design::radius::CONTROL))
                        .border_1()
                        .border_color(p.st.border_strong)
                        .bg(p.surface)
                        .child(crate::assets::icon("info", 15., p.text)),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .min_w_0()
                        .child(div().truncate().font_weight(FontWeight::SEMIBOLD).child(SharedString::from(origin)))
                        .child(note("wants to", &p)),
                ),
        )
        .child(div().flex().flex_col().rounded(px(p.r_input)).border_1().border_color(p.border).bg(p.surface).children(lines))
        .child(remember_row)
        .children(remember_hint)
        .child(
            div()
                .mt(px(4.))
                .flex()
                .justify_end()
                .gap(px(8.))
                .child(button("perm-block", "Block", ButtonKind::Normal, true, &p, block))
                .child(button("perm-allow", "Allow", ButtonKind::Primary, true, &p, allow)),
        );
    if !crate::browser_window::renaissance_enabled() {
        card.style().box_shadow = Some(crate::settings_window::settings::fx::shadow(3, &p));
    }
    Some(crate::settings_window::settings::fx::enter(card, ("permission-prompt-in", request.0 as usize), 0, 6., veil_motion::Category::Menu, &cfg))
}

/// Short display name of a permission (for lists elsewhere).
pub(crate) fn permission_title(p: Permission) -> &'static str {
    title(p)
}
