//! Window features: command palette, zen reveal, sidebar, bookmarks, engine occlusion, tab ops.

use std::time::Duration;

use super::*;
use crate::palette::{Availability, PaletteAction, PaletteEvent, PaletteMode, PaletteOptions, TabEntry};

/// The new tab page shows the time: the classic setting, the shell's typographic page, or the
/// shell's empty page with the clock on.
fn ntp_clock(cx: &gpui::App) -> bool {
    let nt = &app::settings(cx).new_tab;
    if super::shell::enabled() { nt.style == veil_core::settings::NewTabStyle::Home || nt.show_clock } else { nt.show_clock }
}

const ZEN_HIDE_DELAY: Duration = Duration::from_millis(600);

impl BrowserWindow {
    // ---- sidebar ---------------------------------------------------------------------------

    pub(super) fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        // Compact mode: the sidebar is not in the layout; the command shows or hides the drawer.
        if self.compact_sidebar_hidden() {
            self.compact_toggle_side(cx);
            return;
        }
        self.sidebar_collapsed = !self.sidebar_collapsed;
        cx.notify();
    }

    // ---- copy URL ---------------------------------------------------------------------------

    /// Ctrl+Shift+C (NAV-06): the active tab's address to the clipboard, confirmed by a toast.
    pub(super) fn copy_page_url(&mut self, cx: &mut Context<Self>) {
        let Some(t) = self.model.active() else { return };
        if t.is_new_tab_page() || t.url.is_empty() {
            return;
        }
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(t.url.clone()));
        crate::toast::show_for(cx, "Link copied", crate::toast::ToastKind::Success, None, Duration::from_millis(1500));
    }

    // ---- new-tab clock -----------------------------------------------------------------------

    /// Run the minute-aligned clock timer only while a new-tab page is visible in an active
    /// window and the setting is on; otherwise no timer exists.
    pub(super) fn manage_clock(&mut self, ntp_visible: bool, window: &mut Window, cx: &mut Context<Self>) {
        let want = ntp_visible && ntp_clock(cx) && window.is_window_active() && !self.closing;
        self.clock_wanted = want;
        if !want {
            self.clock_task = None;
            return;
        }
        if self.clock_task.is_some() {
            return;
        }
        self.clock_task = Some(cx.spawn_in(window, async move |this, cx| {
            loop {
                let (_, _, sec) = crate::platform::local_time();
                let wait = Duration::from_millis(u64::from(60 - sec.min(59)) * 1000 + 50);
                cx.background_executor().timer(wait).await;
                let keep = this
                    .update_in(cx, |this, window, cx| {
                        let still = ntp_clock(cx)
                            && window.is_window_active()
                            && matches!(this.page(), Page::NewTab);
                        if still {
                            cx.notify();
                        } else {
                            this.clock_task = None;
                        }
                        still
                    })
                    .unwrap_or(false);
                if !keep {
                    break;
                }
            }
        }));
    }

    // ---- zen -------------------------------------------------------------------------------

    pub(super) fn zen_show(&mut self, cx: &mut Context<Self>) {
        self.zen_hide_task = None;
        self.zen_leave_task = None;
        if !self.zen_revealed || self.zen_leaving {
            self.zen_revealed = true;
            self.zen_leaving = false;
            self.zen_generation = chrome::next_anim_id();
            cx.notify();
        }
    }

    pub(super) fn zen_hide(&mut self, cx: &mut Context<Self>) {
        self.zen_hide_task = None;
        self.zen_hovered = false;
        if !self.zen_revealed || self.zen_leaving {
            return;
        }
        // Fold: the toolbar retreats with the reveal animation played backwards (the engine
        // view is not resized; only the overlay is removed once it has finished). Instant
        // when motion is off or reduced.
        let d = crate::motion::duration(cx, crate::motion::Kind::Menu);
        if d.is_zero() {
            self.zen_revealed = false;
            self.set_occluder(Occluder::Zen, None);
            cx.notify();
            return;
        }
        self.zen_leaving = true;
        self.zen_generation = chrome::next_anim_id();
        self.zen_leave_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(d).await;
            let _ = this.update(cx, |this, cx| {
                if this.zen_leaving {
                    this.zen_leaving = false;
                    this.zen_revealed = false;
                    this.set_occluder(Occluder::Zen, None);
                    cx.notify();
                }
            });
        }));
        cx.notify();
    }

    /// Pointer entered or left the reveal strip / overlay.
    pub(super) fn zen_pointer(&mut self, inside: bool, cx: &mut Context<Self>) {
        self.zen_hovered = inside;
        if inside {
            self.zen_show(cx);
        } else {
            self.zen_schedule_hide(cx);
        }
    }

    fn zen_schedule_hide(&mut self, cx: &mut Context<Self>) {
        if !self.zen_revealed {
            return;
        }
        // One-shot timer; replaced (cancelled) by any newer pointer event.
        self.zen_hide_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(ZEN_HIDE_DELAY).await;
            let _ = this.update(cx, |this, cx| this.zen_maybe_hide(cx));
        }));
    }

    /// Hide the zen overlay unless the user is still interacting with it.
    pub(super) fn zen_maybe_hide(&mut self, cx: &mut Context<Self>) {
        if self.zen_revealed && !self.zen_hovered && !self.address_focused && !self.find_focused {
            self.zen_hide(cx);
        }
    }

    // ---- occlusion -------------------------------------------------------------------------

    /// A layer measured its window-space rectangle (physical px) during prepaint.
    pub(super) fn occluder_measured(&mut self, key: Occluder, rect: PhysicalRect) {
        self.set_occluder(key, Some(rect));
    }

    pub(super) fn set_occluder(&mut self, key: Occluder, rect: Option<PhysicalRect>) {
        let changed = match rect {
            Some(r) => self.occluders.insert(key, r) != Some(r),
            None => self.occluders.remove(&key).is_some(),
        };
        if changed {
            self.sync_occlusion();
        }
    }

    /// Tell the engine which parts of the views on screen (the active one, and the other pane of
    /// a split) are covered by GPUI overlays. Rectangles are relative to each view's origin.
    /// Only sent when they change.
    pub(super) fn sync_occlusion(&mut self) {
        self.sync_input_block();
        let active = self.model.active_id();
        let live = matches!(self.page(), Page::Live);
        let desired: Vec<(ViewId, Vec<PhysicalRect>)> = self
            .model
            .visible_views()
            .into_iter()
            // The active tab's view is hidden behind a native error or crash page.
            .filter(|(id, _, _)| Some(*id) != active || live)
            .map(|(_, v, b)| {
                // Blocking surfaces need no hole: the page is disabled while they are open, so
                // Windows routes the pointer to the UI window (verified with WindowFromPoint), and
                // the UI is composited above the page. Without a hole the page stays visible
                // around rounded corners and under translucent scrims (modal dim).
                let mut rects: Vec<PhysicalRect> = self
                    .occluders
                    .iter()
                    .filter(|(k, _)| !k.blocks_input())
                    .map(|(_, r)| *r)
                    .filter(|r| !r.is_empty() && overlaps(r, &b))
                    .map(|r| PhysicalRect { x: r.x - b.x, y: r.y - b.y, width: r.width, height: r.height })
                    .collect();
                rects.sort_by_key(|r| (r.y, r.x));
                (v, rects)
            })
            .collect();
        if desired == self.sent_occlusion {
            return;
        }
        // Clear the rectangles of views no longer on screen.
        for (old, rects) in &self.sent_occlusion {
            if !rects.is_empty() && !desired.iter().any(|(v, _)| v == old) {
                self.engine.send(EngineCommand::SetOcclusion { id: *old, rects: Vec::new() });
            }
        }
        for (v, rects) in &desired {
            let before = self.sent_occlusion.iter().find(|(o, _)| o == v).map(|(_, r)| r);
            if before == Some(rects) || (before.is_none() && rects.is_empty()) {
                continue;
            }
            self.engine.send(EngineCommand::SetOcclusion { id: *v, rects: rects.clone() });
        }
        self.sent_occlusion = desired;
    }

    /// While a dismissable surface (menu, popover, palette, modal) is open, the active page
    /// takes no input: a click outside the surface lands on the UI and only dismisses it
    /// (Obsidian PDR §6 "click outside a menu over the webpage never activates the page").
    /// Toasts, the omnibox dropdown, permission prompts and Zen do not block the page.
    fn sync_input_block(&mut self) {
        let blocking = self
            .occluders
            .keys()
            .any(|k| k.blocks_input());
        let want: Vec<ViewId> = if blocking { self.model.visible_views().into_iter().map(|(_, v, _)| v).collect() } else { Vec::new() };
        if want == self.input_blocked {
            return;
        }
        for old in self.input_blocked.iter().filter(|v| !want.contains(v)) {
            self.engine.send(EngineCommand::SetViewInputEnabled { id: *old, enabled: true });
        }
        for v in want.iter().filter(|v| !self.input_blocked.contains(v)) {
            self.engine.send(EngineCommand::SetViewInputEnabled { id: *v, enabled: false });
        }
        self.input_blocked = want;
    }

    // ---- palette ---------------------------------------------------------------------------

    fn own_entries(&self, current_window: bool) -> Vec<TabEntry> {
        let active = self.model.active_id();
        self.model
            .tabs()
            .iter()
            .map(|t| TabEntry {
                window: self.window_id,
                tab: t.id,
                title: if t.is_new_tab_page() { "New Tab".into() } else { t.title.clone() },
                url: if t.is_new_tab_page() { String::new() } else { t.url.clone() },
                current: current_window && Some(t.id) == active,
            })
            .collect()
    }

    pub(crate) fn open_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_palette_mode(PaletteMode::Commands, window, cx);
    }

    pub(crate) fn open_palette_mode(&mut self, mode: PaletteMode, window: &mut Window, cx: &mut Context<Self>) {
        if self.palette.is_some() {
            self.close_palette(window, cx);
            return;
        }
        let mut entries = self.own_entries(true);
        let me = self.window_id;
        let private = self.is_private();
        // A private window sees only its own tabs; normal windows never list private tabs.
        if !private {
            for w in cx.global::<AppState>().windows.iter() {
                if AnyWindowHandle::from(*w).window_id() == me {
                    continue;
                }
                if let Ok(bw) = w.read(cx).as_ref()
                    && !bw.is_private()
                {
                    entries.extend(bw.own_entries(false));
                }
            }
        }
        let storage = if private { None } else { cx.global::<AppState>().storage.clone() };
        let closed: Vec<(String, String)> = self
            .model
            .recently_closed()
            .iter()
            .rev()
            .take(10)
            .map(|c| (c.title.clone(), c.url.clone()))
            .collect();
        let avail = Availability {
            has_tab: self.model.active().is_some(),
            live_page: self.model.active().is_some_and(|t| is_http(&t.url)),
            can_reopen: !closed.is_empty(),
            many_tabs: self.model.tabs().len() > 1,
            layout: app::settings(cx).layout,
            split: self.model.split_shown().is_some(),
            reader: self.reader_shown(),
            reader_ok: self.model.active().is_some_and(|t| t.view.is_some() && chrome::reader::readable_url(&t.url)),
        };
        let options = PaletteOptions { mode, private, closed, avail };
        let width = crate::palette::width_for(f32::from(window.viewport_size().width), mode == PaletteMode::TabSearch, cx);
        let palette = cx.new(|cx| CommandPalette::new(entries, storage, options, width, window, cx));
        // The stack entry first (it displaces other menus), then the payload.
        let win = super::overlays::window_rect(window);
        let spec = super::shell::overlay::OpenSpec::new(
            super::shell::overlay::Kind::Palette,
            super::shell::overlay::Geometry::Fixed(super::shell::overlay::Rect::new((win.w - width) / 2.0, 80.0, width, 320.0)),
        );
        self.open_overlay(super::overlays::Surface::Palette, spec, window, cx);
        self.palette_sub = Some(cx.subscribe_in(&palette, window, Self::on_palette_event));
        self.palette = Some(palette);
        self.palette_generation = chrome::next_anim_id();
        self.focus_chrome(self.active_view());
        cx.notify();
    }

    pub(super) fn close_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The stack tears the payload down and gives focus back to where it was.
        if !self.close_surface(super::overlays::Surface::Palette, true, window, cx) && self.palette.take().is_some() {
            self.palette_sub = None;
            self.focus_content(window, cx);
            cx.notify();
        }
    }

    fn on_palette_event(
        &mut self,
        _: &Entity<CommandPalette>,
        event: &PaletteEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            PaletteEvent::Close => self.close_palette(window, cx),
            PaletteEvent::CloseTab { window: target, tab } => {
                let (target, tab) = (*target, *tab);
                if target == self.window_id {
                    self.close_tab(tab, window, cx);
                } else {
                    let handle = cx
                        .global::<AppState>()
                        .windows
                        .iter()
                        .copied()
                        .find(|w| AnyWindowHandle::from(*w).window_id() == target);
                    if let Some(h) = handle {
                        let _ = h.update(cx, |bw, window, cx| bw.close_tab(tab, window, cx));
                    }
                }
                if let Some(p) = self.palette.clone() {
                    p.update(cx, |p, cx| p.remove_tab(tab, cx));
                }
            }
            PaletteEvent::Bounds(b) => {
                if self.palette.is_some() {
                    self.occluder_measured(Occluder::Palette, chrome::physical_rect(*b, window));
                }
            }
            PaletteEvent::Run(action) => {
                let action = action.clone();
                self.close_palette(window, cx);
                self.run_palette_action(action, window, cx);
            }
        }
    }

    fn run_palette_action(&mut self, action: PaletteAction, window: &mut Window, cx: &mut Context<Self>) {
        match action {
            PaletteAction::Run(cmd) => self.run(cmd, window, cx),
            PaletteAction::ReopenClosed(0) => self.run(Cmd::ReopenTab, window, cx),
            PaletteAction::ReopenClosed(n) => {
                // The model can only pop the latest entry; older ones reopen as a fresh tab
                // at the end (the entry stays in the closed list).
                let url = self.model.recently_closed().iter().rev().nth(n).map(|c| c.url.clone());
                if let Some(url) = url {
                    let cmds = self.model.open(&url, OpenPosition::End, true).1;
                    self.send(cmds);
                    self.model_changed(window, cx);
                }
            }
            PaletteAction::OpenRoute(route) => self.open_internal(route, true, window, cx),
            PaletteAction::OpenUrl(url) => {
                let cmds = self.model.open(&url, OpenPosition::AfterActive, true).1;
                self.send(cmds);
                self.model_changed(window, cx);
            }
            PaletteAction::SwitchTab { window: target, tab } => {
                if target == self.window_id {
                    self.activate_tab_id(tab, window, cx);
                    return;
                }
                let handle = cx
                    .global::<AppState>()
                    .windows
                    .iter()
                    .copied()
                    .find(|w| AnyWindowHandle::from(*w).window_id() == target);
                if let Some(h) = handle {
                    let _ = h.update(cx, |bw, window, cx| {
                        bw.activate_tab_id(tab, window, cx);
                        window.activate_window();
                    });
                }
            }
        }
    }

    // ---- favicons ----------------------------------------------------------------------------

    /// Decode an engine favicon (RGBA) into a GPUI image. In memory only, never persisted.
    pub(super) fn set_favicon(&mut self, view: ViewId, w: u32, h: u32, rgba: &[u8], cx: &gpui::App) {
        let Some(tab) = self.model.tab_by_view(view).map(|t| t.id) else { return };
        let Some(img) = crate::favicons::render_image(w, h, rgba) else { return };
        self.favicons.insert(tab, img);
        self.remember_page_icon(tab);
        // Kept for the site (normal windows only): restored and sleeping tabs show it.
        if !self.is_private()
            && let Some(url) = self.model.tab(tab).map(|t| t.url.clone())
        {
            crate::favicons::store(cx, &url, w, h, rgba);
        }
    }

    /// Record the tab's current icon (or its absence) for the page it shows (see `page_icons`).
    pub(super) fn remember_page_icon(&mut self, tab: TabId) {
        const MAX_PAGES: usize = 64;
        let Some(url) = self.model.tab(tab).map(|t| t.url.clone()).filter(|u| !u.is_empty()) else { return };
        let icon = self.favicons.get(&tab).cloned();
        let pages = self.page_icons.entry(tab).or_default();
        if pages.len() >= MAX_PAGES && !pages.contains_key(&url) {
            pages.clear();
        }
        pages.insert(url, icon);
    }

    // ---- tab operations --------------------------------------------------------------------

    pub(super) fn duplicate_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(url) = self.model.active().filter(|t| !t.is_internal() && !t.url.is_empty()).map(|t| t.url.clone())
        else {
            return;
        };
        let cmds = self.model.open(&url, OpenPosition::AfterActive, true).1;
        self.send(cmds);
        self.model_changed(window, cx);
    }

    pub(super) fn toggle_pin(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((id, pinned)) = self.model.active().map(|t| (t.id, t.pinned)) else { return };
        if pinned {
            self.model.unpin(id);
        } else {
            self.model.pin(id);
        }
        self.model_changed(window, cx);
    }

    /// Discard every inactive, loaded tab of this window (frees renderer memory).
    pub(super) fn suspend_inactive(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<TabId> = self.model.tabs().iter().filter(|t| self.model.can_discard(t.id)).map(|t| t.id).collect();
        for id in ids {
            let cmds = self.model.discard(id);
            self.send(cmds);
            self.set_tab_audible(id, false);
        }
        cx.notify();
    }

    pub(super) fn suspend_all(&mut self, cx: &mut Context<Self>) {
        self.suspend_inactive(cx);
        let me = self.window_id;
        let others: Vec<_> = cx
            .global::<AppState>()
            .windows
            .iter()
            .copied()
            .filter(|w| AnyWindowHandle::from(*w).window_id() != me)
            .collect();
        for w in others {
            let _ = w.update(cx, |bw, _, cx| bw.suspend_inactive(cx));
        }
    }

    // ---- bookmarks -------------------------------------------------------------------------

    /// Keep the address-bar star in sync with the active page. Only http(s) pages of a
    /// persistent profile can be bookmarked.
    pub(super) fn sync_bookmark(&mut self, url: &str, cx: &mut Context<Self>) {
        let known = self.bookmark.as_ref().is_some_and(|(u, _)| u == url);
        if !known {
            self.bookmark = None;
            let storage = cx.global::<AppState>().storage.clone();
            let persistent = matches!(self.model.storage(), StorageContext::Profile(_));
            if let (true, true, Some(storage)) = (is_http(url), persistent, storage) {
                let rx = storage.is_bookmarked(url);
                let url = url.to_owned();
                cx.spawn(async move |this, cx| {
                    if let Ok(marked) = rx.recv().await {
                        let _ = this.update(cx, |this, cx| {
                            if this.model.active().map(|t| t.url.as_str()) == Some(url.as_str()) {
                                this.bookmark = Some((url, marked));
                                this.push_bookmark_state(cx);
                            }
                        });
                    }
                })
                .detach();
            }
        }
        self.push_bookmark_state(cx);
    }

    fn push_bookmark_state(&self, cx: &mut Context<Self>) {
        // The toolbar's bookmark button renders from `self.bookmark`.
        cx.notify();
    }

    /// Toggle the bookmark of the active page (add or remove).
    pub(super) fn bookmark_page(&mut self, cx: &mut Context<Self>) {
        if self.is_private() {
            return;
        }
        let Some((url, marked)) = self.bookmark.clone() else { return };
        let title = self.model.active().map(|t| t.title.clone()).unwrap_or_default();
        if let Some(storage) = cx.global::<AppState>().storage.clone() {
            if marked {
                storage.remove_bookmark_url(&url);
            } else {
                storage.add_bookmark(&title, &url);
            }
            // The star in the toolbar fills or empties: no toast.
            self.bookmark = Some((url, !marked));
            self.push_bookmark_state(cx);
        }
    }
}

// ---- tab context menu actions ----------------------------------------------------------------

impl BrowserWindow {
    pub(super) fn run_menu_item(&mut self, item: MenuItem, tab: TabId, window: &mut Window, cx: &mut Context<Self>) {
        match item {
            MenuItem::NewRight => {
                self.activate_tab_id(tab, window, cx);
                self.run(Cmd::NewTab, window, cx);
            }
            MenuItem::Reload => {
                self.activate_tab_id(tab, window, cx);
                self.run(Cmd::Reload, window, cx);
            }
            MenuItem::Duplicate => {
                if let Some(url) = self.model.tab(tab).map(|t| t.url.clone()) {
                    let cmds = self.model.open(&url, OpenPosition::AfterActive, true).1;
                    self.send(cmds);
                    self.model_changed(window, cx);
                }
            }
            MenuItem::Pin => {
                if self.model.tab(tab).is_some_and(|t| t.pinned) {
                    self.model.unpin(tab);
                } else {
                    self.model.pin(tab);
                }
                self.model_changed(window, cx);
            }
            MenuItem::Mute => self.toggle_tab_mute(tab, cx),
            MenuItem::Close => self.close_tab(tab, window, cx),
            MenuItem::CloseOthers => self.bulk_close(tab, BulkClose::Others, window, cx),
            MenuItem::CloseRight => self.bulk_close(tab, BulkClose::Right, window, cx),
            MenuItem::Split => {
                if self.model.split_shown().is_some_and(|s| s.contains(tab)) {
                    self.split_toggle(window, cx);
                } else {
                    self.split_with_tab(tab, window, cx);
                }
            }
        }
    }
}

// ---- site info -------------------------------------------------------------------------------

impl BrowserWindow {
    /// Close the site-info popover (its buttons open pages, which must not leave it behind).
    pub(crate) fn close_site_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.close_surface(super::overlays::Surface::Site, false, window, cx) && self.site_panel.take().is_some() {
            cx.notify();
        }
    }

    /// Top left corner of the site panel: under the shield button it was opened from (its right
    /// edge on the button's), else under the address bar.
    pub(super) fn site_panel_at(&self, window: &Window) -> Option<(f32, f32)> {
        let vp = window.viewport_size();
        // A shield placed low in the window (sidebar footer) has no room under it.
        let button = self.shield_anchor.get().filter(|b| self.site_from_shield && f32::from(b.bottom()) < f32::from(vp.height) / 2.0);
        let (left, bottom) = match (button, self.addr_anchor.get()) {
            (Some(b), _) => (f32::from(b.right()) - crate::site_info::PANEL_W, f32::from(b.bottom())),
            (None, Some(b)) => (f32::from(b.left()), f32::from(b.bottom())),
            (None, None) => return None,
        };
        Some((left.min(f32::from(vp.width) - crate::site_info::PANEL_W - 6.0).max(6.0), bottom + 4.0))
    }

    pub(super) fn toggle_site_info(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.close_surface(super::overlays::Surface::Site, true, window, cx) {
            return;
        }
        let Some(tab) = self.model.active().filter(|t| is_http(&t.url) || veil_core::routes::is_internal_url(&t.url)) else { return };
        let url = tab.url.clone();
        let (scheme, rest) = url.split_once("://").unwrap_or(("https", &url));
        let host_port = rest.split(['/', '?', '#']).next().unwrap_or(rest);
        let origin = format!("{scheme}://{host_port}");
        let host = crate::site_info::host_of(&origin);
        let shields_at_open = host.as_deref().filter(|_| is_http(&url)).map(|h| app::settings(cx).shields_config().for_host(h));
        let blocked = self.tab_ui.get(&tab.id).map_or(0, |u| u.blocked_requests);
        let icon = self.favicons.get(&tab.id).cloned();
        crate::tooltip::dismiss(cx);
        crate::site_info::reset_ui();
        let button = self.shield_anchor.get().filter(|_| self.site_from_shield);
        let a = button.or(self.addr_anchor.get()).map_or(super::shell::overlay::Rect::new(0.0, 0.0, 0.0, 0.0), super::overlays::rect_of);
        let (x, y) = self.site_panel_at(window).unwrap_or((a.x, a.bottom() + 4.0));
        let spec = super::shell::overlay::OpenSpec::new(
            super::shell::overlay::Kind::Popover,
            super::shell::overlay::Geometry::Fixed(super::shell::overlay::Rect::new(x, y, 0.0, 0.0)),
        )
        .trigger(super::overlays::TRIG_SITE, Some(a));
        self.open_overlay(super::overlays::Surface::Site, spec, window, cx);
        self.site_panel = Some(crate::site_info::SiteInfo {
            origin,
            secure: scheme == "https",
            private: self.is_private(),
            blocked_requests: blocked,
            shields_at_open,
            icon,
        });
        cx.notify();
    }
}

// ---- omnibox suggestions ---------------------------------------------------------------------

const OMNI_TABS: usize = 3;
const OMNI_HISTORY: usize = 6;
/// Live search suggestions shown (veil-suggest keeps up to 8 per response).
const OMNI_SUGGESTIONS: usize = 5;

pub(super) struct OmniRow {
    pub label: String,
    pub hint: String,
    /// Some: switch to this tab; None: open `url`.
    pub tab: Option<TabId>,
    pub url: String,
    /// Some(engine id): a live search suggestion of that engine (drawn with its logo).
    pub engine: Option<String>,
    /// Leading icon of the typed-text rows (what Enter does, and the other reading).
    pub icon: Option<&'static str>,
    /// Which list the row belongs to (the dropdown draws a label where the group changes).
    pub group: OmniGroup,
}

/// The lists of the omnibox dropdown, in the order they appear: the typed text's own readings,
/// open tabs, bookmarks, history, then the search engine's live suggestions.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum OmniGroup {
    Typed,
    Tab,
    Bookmark,
    History,
    Suggestion,
}

impl OmniGroup {
    /// The label drawn above the group; `None` for the typed text's rows, which need none.
    pub(crate) fn label(self) -> Option<&'static str> {
        match self {
            OmniGroup::Typed => None,
            OmniGroup::Tab => Some("Open tabs"),
            OmniGroup::Bookmark => Some("Bookmarks"),
            OmniGroup::History => Some("History"),
            OmniGroup::Suggestion => Some("Suggestions"),
        }
    }
}

const OMNI_BOOKMARKS: usize = 3;

/// A URL as the typed-text row shows it: no `https://`, no lone trailing `/`.
fn row_url(url: &str) -> String {
    let rest = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://")).unwrap_or(url);
    let rest = if url.len() != rest.len() { rest.strip_suffix('/').filter(|r| !r.contains('/')).unwrap_or(rest) } else { rest };
    rest.to_owned()
}

/// The row for one reading of the typed text: "Open github.com/x" or "Search “x” with Engine".
fn typed_row(q: &str, r: &veil_core::omnibox::Resolved, engine: &veil_core::omnibox::SearchEngine, hint: &str) -> OmniRow {
    use veil_core::omnibox::Resolved;
    let (label, icon) = match r {
        Resolved::Navigate(u) => (format!("Open {}", row_url(u)), "globe"),
        Resolved::Search(_) => (format!("Search \u{201C}{q}\u{201D} with {}", engine.name), "search"),
    };
    OmniRow { label, hint: hint.into(), tab: None, url: r.url().to_owned(), engine: None, icon: Some(icon), group: OmniGroup::Typed }
}

#[derive(Default)]
pub(super) struct Omni {
    pub query: String,
    pub rows: Vec<OmniRow>,
    pub selected: Option<usize>,
    pub generation: u64,
    pub history: Vec<(String, String)>,
    /// The profile's bookmarks (title, url), read when the dropdown opens (none in private windows).
    pub bookmarks: Vec<(String, String)>,
    /// Live suggestions from the selected engine for `query` (never in private windows).
    pub suggestions: Vec<String>,
    pub engine: Option<veil_core::omnibox::SearchEngine>,
    pub debounce: veil_suggest::Debouncer,
    /// The pending debounce + fetch; replacing or dropping it cancels the wait.
    pub suggest_task: Option<gpui::Task<()>>,
}

impl BrowserWindow {
    pub(super) fn omni_edited(&mut self, q: &str, cx: &mut Context<Self>) {
        let q = q.trim().to_owned();
        if q.is_empty() {
            self.omni_close(cx);
            return;
        }
        let opening = self.omni.is_none();
        let o = self.omni.get_or_insert_with(Omni::default);
        o.generation += 1;
        o.query = q.clone();
        o.history.clear();
        o.suggestions.clear();
        o.suggest_task = None;
        o.selected = None;
        let generation = o.generation;
        let storage = if self.is_private() { None } else { cx.global::<AppState>().storage.clone() };
        if opening && let Some(storage) = storage.clone() {
            // Bookmarks are read once per opening of the dropdown and searched locally.
            cx.spawn(async move |this, cx| {
                let list = crate::palette::all_bookmarks(storage).await;
                let _ = this.update(cx, |this, cx| {
                    if let Some(o) = this.omni.as_mut() {
                        o.bookmarks = list;
                        this.omni_recompute();
                        cx.notify();
                    }
                });
            })
            .detach();
        }
        if let (true, Some(storage)) = (q.chars().count() >= 2, storage) {
            let rx = storage.search_history(&q, OMNI_HISTORY);
            cx.spawn(async move |this, cx| {
                if let Ok(entries) = rx.recv().await {
                    let _ = this.update(cx, |this, cx| {
                        if let Some(o) = this.omni.as_mut()
                            && o.generation == generation
                        {
                            o.history = entries.into_iter().map(|e| (e.title, e.url)).collect();
                            this.omni_recompute();
                            cx.notify();
                        }
                    });
                }
            })
            .detach();
        }
        self.omni_schedule_suggestions(&q, cx);
        self.omni_recompute();
        cx.notify();
    }

    /// Debounced fetch of live suggestions. Only when the setting is on, the window is not
    /// private, and the text is a plain search (never URLs, paths or `veil://` input).
    fn omni_schedule_suggestions(&mut self, q: &str, cx: &mut Context<Self>) {
        let (enabled, engine) = {
            let s = &cx.global::<AppState>().settings;
            (s.search_suggestions, s.search_engine())
        };
        let allowed = enabled && !self.is_private() && veil_suggest::eligible(q);
        let url = engine.suggest_url(q).filter(|_| allowed);
        let Some(o) = self.omni.as_mut() else { return };
        o.engine = Some(engine);
        let ticket = o.debounce.input(std::time::Instant::now());
        let Some(url) = url else {
            o.debounce.cancel();
            return;
        };
        o.suggest_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(veil_suggest::DEBOUNCE).await;
            let go = this
                .update(cx, |this, _| this.omni.as_ref().is_some_and(|o| o.debounce.is_current(ticket)))
                .unwrap_or(false);
            if !go {
                return;
            }
            let res = cx.background_executor().spawn(async move { veil_suggest::fetch(&url) }).await;
            let _ = this.update(cx, |this, cx| {
                if let Some(o) = this.omni.as_mut()
                    && o.debounce.is_current(ticket)
                    && let Ok(list) = res
                {
                    o.suggestions = list;
                    this.omni_recompute();
                    cx.notify();
                }
            });
        }));
    }

    fn omni_recompute(&mut self) {
        let Some(o) = self.omni.as_ref() else { return };
        let q = o.query.clone();
        let mut rows: Vec<OmniRow> = Vec::new();
        // Row 0 says what Enter does with the typed text; row 1 offers the other reading
        // ("example" searches, "Open example.com" is next). Enter on row 0 = Enter on the text.
        if let Some(engine) = o.engine.clone() {
            let clean = veil_core::omnibox::clean_paste(&q);
            if veil_core::routes::Route::parse(&clean).is_some() {
                rows.push(OmniRow { label: format!("Open {clean}"), hint: String::new(), tab: None, url: clean, engine: None, icon: Some("info"), group: OmniGroup::Typed });
            } else if let Some(r) = veil_core::omnibox::resolve(&clean, &engine) {
                rows.push(typed_row(&clean, &r, &engine, ""));
                if let Some(alt) = veil_core::omnibox::alternate(&clean, &engine) {
                    let hint = if matches!(alt, veil_core::omnibox::Resolved::Search(_)) { "Shift+Enter" } else { "" };
                    rows.push(typed_row(&clean, &alt, &engine, hint));
                }
            }
        }
        let mut scored: Vec<(i32, OmniRow)> = Vec::new();
        for t in self.model.tabs().iter().filter(|t| !t.is_new_tab_page()) {
            let title = if t.title.is_empty() { t.url.clone() } else { t.title.clone() };
            let s = match (crate::fuzzy::score(&q, &title), crate::fuzzy::score(&q, &t.url)) {
                (Some(a), Some(b)) => Some(a.max(b - 6)),
                (a, b) => a.or(b.map(|b| b - 6)),
            };
            if let Some(s) = s {
                scored.push((s, OmniRow { label: title, hint: "Switch to tab".into(), tab: Some(t.id), url: t.url.clone(), engine: None, icon: None, group: OmniGroup::Tab }));
            }
        }
        scored.sort_by_key(|a| std::cmp::Reverse(a.0));
        rows.extend(scored.into_iter().take(OMNI_TABS).map(|(_, r)| r));
        let o = self.omni.as_mut().expect("checked above");
        let mut marks: Vec<(i32, OmniRow)> = Vec::new();
        for (title, url) in &o.bookmarks {
            let shown = if title.is_empty() { url.clone() } else { title.clone() };
            let s = match (crate::fuzzy::score(&q, &shown), crate::fuzzy::score(&q, url)) {
                (Some(a), Some(b)) => Some(a.max(b - 6)),
                (a, b) => a.or(b.map(|b| b - 6)),
            };
            if let Some(s) = s
                && !rows.iter().any(|r| &r.url == url)
            {
                marks.push((s, OmniRow { label: shown, hint: crate::browser_window::host_of_url(url), tab: None, url: url.clone(), engine: None, icon: None, group: OmniGroup::Bookmark }));
            }
        }
        marks.sort_by_key(|a| std::cmp::Reverse(a.0));
        rows.extend(marks.into_iter().take(OMNI_BOOKMARKS).map(|(_, r)| r));
        for (title, url) in &o.history {
            if rows.iter().any(|r| &r.url == url) {
                continue;
            }
            let label = if title.is_empty() { url.clone() } else { title.clone() };
            rows.push(OmniRow { label, hint: crate::browser_window::host_of_url(url), tab: None, url: url.clone(), engine: None, icon: None, group: OmniGroup::History });
        }
        if let Some(engine) = o.engine.clone() {
            for sug in o.suggestions.iter().filter(|s| !s.eq_ignore_ascii_case(&o.query)).take(OMNI_SUGGESTIONS) {
                // Accepting runs the search directly; the text never goes through URL resolution.
                let url = engine.search_url(sug);
                if rows.iter().any(|r| r.url == url) {
                    continue;
                }
                rows.push(OmniRow { label: sug.clone(), hint: String::new(), tab: None, url, engine: Some(engine.id.clone()), icon: None, group: OmniGroup::Suggestion });
            }
        }
        o.rows = rows;
        // Late rows (history, live suggestions) never move the highlight off what Enter does.
        o.selected = match o.selected {
            Some(i) if i < o.rows.len() => Some(i),
            _ => (!o.rows.is_empty()).then_some(0),
        };
    }

    pub(super) fn omni_close(&mut self, cx: &mut Context<Self>) {
        if self.omni.take().is_some() {
            self.set_occluder(Occluder::Omnibox, None);
            cx.notify();
        }
    }

    pub(super) fn omni_nav(&mut self, delta: i32, cx: &mut Context<Self>) {
        let Some(o) = self.omni.as_mut() else { return };
        let n = o.rows.len() as i32;
        if n == 0 {
            return;
        }
        // Row 0 is the typed text itself, so cycling through it restores what was typed.
        let cur = o.selected.map_or(0, |i| i as i32);
        o.selected = Some((cur + delta).rem_euclid(n) as usize);
        cx.notify();
    }

    /// Activate the selected suggestion. Returns false when none is selected.
    /// Enter with a row selected. `typed`: the field's text at Enter. The first row is the
    /// typed text's own reading; when the list still belongs to an older text (Enter came before
    /// the list caught up with fast typing or a paste), the caller resolves `typed` itself.
    pub(super) fn omni_accept_typed(&mut self, typed: Option<&str>, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let stale = self.omni.as_ref().is_some_and(|o| {
            o.selected == Some(0) && typed.is_some_and(|t| t.trim() != o.query.trim())
        });
        if stale {
            return false;
        }
        self.omni_accept(window, cx)
    }

    pub(super) fn omni_accept(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(row) = self.omni.as_ref().and_then(|o| o.selected.and_then(|i| o.rows.get(i))) else { return false };
        let (tab, url) = (row.tab, row.url.clone());
        self.omni_close(cx);
        match tab {
            Some(id) => self.activate_tab_id(id, window, cx),
            None => self.navigate_text(&url, window, cx),
        }
        true
    }
}

/// The two rectangles share some area.
fn overlaps(a: &PhysicalRect, b: &PhysicalRect) -> bool {
    a.x < b.x + b.width && b.x < a.x + a.width && a.y < b.y + b.height && b.y < a.y + a.height
}
