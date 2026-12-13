//! `dump_state` of one browser window for the dev test hooks (`ui-test-hooks` feature only).
//! UI structure only: ids, kinds, flags. No page content, no URLs, no typed text.

use serde_json::{Value, json};

use super::*;

impl BrowserWindow {
    pub(super) fn test_key(&self) -> String {
        format!("{:?}", self.window_id)
    }

    pub(super) fn record_test_state(&self, eid: gpui::EntityId, window: &Window, cx: &gpui::App) {
        // `overlays`: live stack entries only (what the user can interact with). `stack`: every
        // entry including the ones still fading out, with ids and phases.
        let mut overlays: Vec<Value> = Vec::new();
        let mut stack: Vec<Value> = Vec::new();
        for e in self.overlays.visible() {
            let kind = match e.payload {
                overlays::Surface::Popup => match &self.popup {
                    Some(p) if p.page.is_some() => "page_context_menu",
                    _ => "menu",
                },
                overlays::Surface::Site => "site_info",
                overlays::Surface::Translate => "translate",
                overlays::Surface::Downloads => "downloads",
                overlays::Surface::Spaces => "spaces_popover",
                overlays::Surface::Palette => "palette",
                overlays::Surface::Modal => match &self.modal {
                    Some(modal::Modal::ConfirmClose { .. }) => "modal_confirm_close",
                    _ => "modal_clear_data",
                },
            };
            let r = e.rect;
            stack.push(json!({
                "id": e.id.0,
                "kind": kind,
                "phase": Self::overlay_phase_name(e.phase),
                "rect": [r.x, r.y, r.w, r.h],
                "hit_testable": self.overlays.is_hit_testable(e.id),
            }));
            if e.is_live() {
                let mut o = json!({ "kind": kind, "id": e.id.0, "rect": [r.x, r.y, r.w, r.h] });
                if let (overlays::Surface::Popup, Some(p)) = (e.payload, &self.popup) {
                    o["generation"] = json!(p.generation);
                    o["items"] = json!(p.items.len());
                }
                overlays.push(o);
            }
        }
        if self.omni.is_some() {
            overlays.push(json!({ "kind": "omnibox_suggestions" }));
        }
        if self.prompt_pending {
            overlays.push(json!({ "kind": "permission_prompt" }));
        }
        let find_open = self.model.active_id().and_then(|id| self.tab_ui.get(&id)).is_some_and(|u| u.find_open);
        if find_open {
            overlays.push(json!({ "kind": "find" }));
        }

        let focus = if self.popup.as_ref().is_some_and(|p| p.focus.is_focused(window)) {
            "popup"
        } else if self.address.read(cx).is_focused(window, cx) {
            "address_bar"
        } else if self.find_input.read(cx).focus_handle(cx).is_focused(window) {
            "find"
        } else if self.tab_filter.read(cx).focus_handle(cx).is_focused(window) {
            "tab_filter"
        } else if self.modal_focus.contains_focused(window, cx) {
            "modal"
        } else if self.focus_handle.is_focused(window) {
            "chrome"
        } else if window.focused(cx).is_some() {
            "other_ui"
        } else {
            "none_or_page"
        };

        let viewport = self.viewport.get();
        let occluders: Vec<String> = self.occluders.keys().map(|k| format!("{k:?}")).collect();
        let shields = {
            let tab = self.model.active();
            let host = tab.and_then(|t| crate::site_info::host_of(&t.url));
            json!({
                "blocked": tab.and_then(|t| self.tab_ui.get(&t.id)).map_or(0, |u| u.blocked_requests),
                "down": host.as_deref().is_some_and(|h| app::settings(cx).shields_down(h)),
                "panel": self.site_panel.is_some(),
                "list": crate::site_info::unfolded().0,
                "select": crate::site_info::unfolded().1,
            })
        };
        let state = json!({
            "scale": window.scale_factor(),
            "window_size": [f32::from(window.viewport_size().width), f32::from(window.viewport_size().height)],
            "viewport": [viewport.x, viewport.y, viewport.width, viewport.height],
            "private": self.is_private(),
            "active": window.is_window_active(),
            "tabs": self.model.tabs().len(),
            "sleeping_tabs": self.model.tabs().iter().filter(|t| t.lifecycle == veil_core::tabs::Lifecycle::Discarded).count(),
            // Per tab, in model order: lifecycle and sound flags (tab sound / sleep UI).
            "tab_states": self.model.tabs().iter().map(|t| {
                let ui = self.tab_ui.get(&t.id);
                json!({
                    "tab": t.id.0,
                    "lifecycle": format!("{:?}", t.lifecycle),
                    "muted": ui.is_some_and(|u| u.muted),
                    "audible": ui.is_some_and(|u| u.audible),
                })
            }).collect::<Vec<_>>(),
            // Tab order as the strip and the rail show it (Essentials, pinned, today), and the
            // horizontal strip's scroll and slot geometry.
            "tab_order": self.visible_tabs().iter().map(|(id, _)| id.0).collect::<Vec<_>>(),
            "strip": json!({
                "scroll_x": -f32::from(self.tab_scroll.offset().x),
                "max_x": f32::from(self.tab_scroll.max_offset().width),
                "view_w": f32::from(self.tab_scroll.bounds().size.width),
                "tab_w": self.last_tab_w,
                "slots": self.drag.strip_items.iter().map(|(id, l, w)| json!([id.0, l, w])).collect::<Vec<_>>(),
            }),
            "active_tab": self.model.active_id().map(|t| format!("{t:?}")),
            "active_view": self.active_view().map(|v| format!("{v:?}")),
            "active_url": self.model.active().map(|t| t.url.clone()),
            "address_text": self.address.read(cx).edit_state(cx).0,
            "omni_rows": self.omni.as_ref().map(|o| o.rows.iter().map(|r| r.label.clone()).collect::<Vec<_>>()),
            "omni_groups": self.omni.as_ref().map(|o| o.rows.iter().map(|r| format!("{:?}", r.group)).collect::<Vec<_>>()),
            "page": match self.page() {
                Page::Live => "live",
                Page::NewTab => "new_tab",
                Page::Internal(_) => "internal",
                Page::Error(_) => "error",
                Page::Crashed => "crashed",
                Page::Blank => "blank",
                Page::Reader => "reader",
            },
            "overlays": overlays,
            "stack": stack,
            "focus": focus,
            "focus_region": format!("{:?}", self.focus.region()),
            "page_input_blocked_by_stack": self.overlays.blocks_page_input(),
            "occluders": occluders,
            "input_blocked_view": self.input_blocked.first().map(|v| format!("{v:?}")),
            "input_blocked_views": self.input_blocked.len(),
            "capture": {
                "splitter_drag": self.splitter_drag,
                "sidebar_drag": self.sidebar_drag,
                "split_drag": self.split_drag,
            },
            "split": self.model.split().map(|s| serde_json::json!({
                "shown": self.model.split_shown().is_some(),
                "first": s.first.0,
                "second": s.second.0,
                "stacked": s.stacked,
                "ratio": s.ratio,
                "views": self.model.visible_views().iter().map(|(t, _, r)| serde_json::json!({
                    "tab": t.0, "x": r.x, "y": r.y, "w": r.width, "h": r.height
                })).collect::<Vec<_>>(),
            })),
            "reader": self.reader_test_state(window, cx),
            "customize": self.customize_test_state(window, cx),
            "translate": self.translate_test_state(cx),
            "profiles": serde_json::json!({
                "current": crate::profiles::current_id(cx),
                "list": crate::profiles::list(cx).iter().map(|p| serde_json::json!({ "id": p.id, "name": p.name, "color": p.color.label() })).collect::<Vec<_>>(),
                "title": self.last_title.to_string(),
            }),
            "shields": shields,
            "compact": self.compact_test_state(),
            "tab_drag": self.drag_test_state(),
            "frames": self.frame_test_state(),
            "space_anim": self.space_anim_test_state(eid),
            "animating": self.shell_anim.test_values(),
        });
        crate::test_hooks::record(self.test_key(), state);
    }
}

/// Ring of the last frame intervals of one window (`ui-test-hooks` only; the type does not exist
/// in normal builds). A frame is a render of the window; GPUI renders only when something
/// changed, so intervals are meaningful while an animation runs (`motion::keep_animating`)
/// and long when idle. Consumers pick the run of frames that follows the input they sent.
///
/// An interval also counts the idle time between two unrelated frames (a press and its release
/// are two frames), so each entry also carries the frame's own work: from the start of the
/// render to the end of its present (`done`, run by the deferred test-state record).
pub(super) struct FrameProbe {
    t0: std::time::Instant,
    last: Option<std::time::Instant>,
    /// (time since window start, interval since the previous render, work), in ms.
    ring: std::collections::VecDeque<(f32, f32, f32)>,
    total: u64,
    /// Sidebar width as sampled by the last render: (value, target, still animating).
    pub(super) sidebar_w: Option<(f32, f32, bool)>,
}

const FRAME_RING: usize = 240;
const FRAME_DUMP: usize = 120;

impl FrameProbe {
    pub(super) fn new() -> Self {
        Self { t0: std::time::Instant::now(), last: None, ring: std::collections::VecDeque::with_capacity(FRAME_RING), total: 0, sidebar_w: None }
    }

    /// One render happened now.
    pub(super) fn tick(&mut self) {
        let now = std::time::Instant::now();
        if let Some(last) = self.last {
            if self.ring.len() == FRAME_RING {
                self.ring.pop_front();
            }
            self.ring.push_back((now.duration_since(self.t0).as_secs_f32() * 1000.0, now.duration_since(last).as_secs_f32() * 1000.0, 0.0));
        }
        self.last = Some(now);
        self.total += 1;
    }

    /// The frame that `tick` started has been drawn and presented.
    pub(super) fn done(&mut self) {
        if let (Some(start), Some(entry)) = (self.last, self.ring.back_mut()) {
            entry.2 = start.elapsed().as_secs_f32() * 1000.0;
        }
    }

    fn json(&self) -> Value {
        let skip = self.ring.len().saturating_sub(FRAME_DUMP);
        let r = |v: f32| (v * 10.0).round() / 10.0;
        json!({
            "total": self.total,
            "sidebar_w": self.sidebar_w.map(|(v, to, anim)| json!({ "value": r(v), "target": r(to), "animating": anim })),
            "now_ms": r(self.t0.elapsed().as_secs_f32() * 1000.0),
            // [time since window start, interval since the previous render, the frame's own work
            // (render to present)], in ms, oldest first.
            "recent": self.ring.iter().skip(skip).map(|(t, dt, w)| json!([r(*t), r(*dt), r(*w)])).collect::<Vec<_>>(),
        })
    }
}

impl BrowserWindow {
    pub(super) fn frame_test_state(&self) -> Value {
        self.frame_probe.json()
    }
}
