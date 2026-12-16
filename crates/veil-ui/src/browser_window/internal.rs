//! Internal pages as real tabs (spec A7): Settings, History, Downloads and Bookmarks are
//! native views embedded in the viewport of a tab. No engine view exists for them.
//!
//! * One page entity per (tab, page kind), created lazily when the tab first shows it and
//!   dropped when the tab closes (so scroll/search survive a trip to a web page and back).
//! * Singleton per window: opening a page that already has a tab activates that tab.
//! * Category changes inside Settings are tab-local history entries (`TabModel::navigate_route`).

use gpui::{AnyElement, App, FocusHandle};
use veil_core::routes::{Route, RouteKind, SettingsSection};

use super::*;
use crate::library_window::library::{LibraryEvent, LibraryView};
use crate::library_window::LibraryPage;
use crate::receipt::ReceiptView;
use crate::settings_window::settings::{SettingsEvent, SettingsView};
use crate::site_permissions::PermissionsView;

pub(super) enum InternalPage {
    Settings(Entity<SettingsView>, #[allow(dead_code)] Subscription),
    Library(Entity<LibraryView>, #[allow(dead_code)] Subscription),
    Receipt(Entity<ReceiptView>),
    Permissions(Entity<PermissionsView>),
    Welcome(Entity<crate::onboarding::Onboarding>, #[allow(dead_code)] Subscription),
}

impl InternalPage {
    pub(super) fn element(&self) -> AnyElement {
        match self {
            InternalPage::Settings(v, _) => v.clone().into_any_element(),
            InternalPage::Library(v, _) => v.clone().into_any_element(),
            InternalPage::Receipt(v) => v.clone().into_any_element(),
            InternalPage::Permissions(v) => v.clone().into_any_element(),
            InternalPage::Welcome(v, _) => v.clone().into_any_element(),
        }
    }

    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match self {
            InternalPage::Settings(v, _) => v.read(cx).focus_handle(cx),
            InternalPage::Library(v, _) => v.read(cx).focus_handle(cx),
            InternalPage::Receipt(v) => v.read(cx).focus_handle(cx),
            InternalPage::Permissions(v) => v.read(cx).focus_handle(cx),
            InternalPage::Welcome(v, _) => v.read(cx).focus_handle(cx),
        }
    }
}

fn library_page(route: &Route) -> Option<LibraryPage> {
    match route {
        Route::History => Some(LibraryPage::History),
        Route::Downloads => Some(LibraryPage::Downloads),
        Route::Bookmarks => Some(LibraryPage::Bookmarks),
        Route::Archive => Some(LibraryPage::Archive),
        _ => None,
    }
}

impl BrowserWindow {
    pub(super) fn active_page(&self) -> Option<&InternalPage> {
        let t = self.model.active()?;
        self.internals.get(&(t.id, t.route.as_ref()?.kind()))
    }

    /// Creates the embedded page of the active tab on first use and keeps it in sync with the
    /// tab's route (category changes by Back / Forward).
    pub(super) fn ensure_internal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((id, route)) = self.model.active().and_then(|t| t.route.clone().map(|r| (t.id, r))) else { return };
        let key = (id, route.kind());
        let private = self.is_private();
        match &route {
            Route::Settings(section) => {
                if let Some(InternalPage::Settings(v, _)) = self.internals.get(&key) {
                    let v = v.clone();
                    v.update(cx, |v, cx| v.set_section(*section, window, cx));
                    return;
                }
                let section = *section;
                let view = cx.new(|cx| SettingsView::new(private, section, window, cx));
                let sub = cx.subscribe_in(&view, window, move |this, _, ev: &SettingsEvent, window, cx| {
                    let SettingsEvent::Section(s) = ev;
                    this.settings_section_changed(id, *s, window, cx);
                });
                self.internals.insert(key, InternalPage::Settings(view, sub));
            }
            Route::History | Route::Downloads | Route::Bookmarks | Route::Archive => {
                if self.internals.contains_key(&key) {
                    return;
                }
                let Some(page) = library_page(&route) else { return };
                let view = cx.new(|cx| LibraryView::new(page, private, window, cx));
                let sub = cx.subscribe_in(&view, window, move |this, _, ev: &LibraryEvent, window, cx| {
                    match ev {
                        LibraryEvent::OpenUrl(url) => this.library_open_url(id, url, window, cx),
                        LibraryEvent::OpenUrlNewTab(url) => this.library_open_new_tab(url, true, window, cx),
                        LibraryEvent::OpenUrlBackgroundTab(url) => this.library_open_new_tab(url, false, window, cx),
                    }
                });
                self.internals.insert(key, InternalPage::Library(view, sub));
            }
            Route::Privacy => {
                self.internals.entry(key).or_insert_with(|| InternalPage::Receipt(cx.new(|cx| ReceiptView::new(private, window, cx))));
            }
            Route::Permissions => {
                self.internals
                    .entry(key)
                    .or_insert_with(|| InternalPage::Permissions(cx.new(|cx| PermissionsView::new(private, window, cx))));
            }
            Route::Welcome => {
                if self.internals.contains_key(&key) {
                    return;
                }
                let view = cx.new(|cx| crate::onboarding::Onboarding::new(window, cx));
                let sub = cx.subscribe_in(&view, window, move |this, _, ev: &crate::onboarding::OnboardingEvent, window, cx| match ev {
                    crate::onboarding::OnboardingEvent::Done => {
                        if this.model.tab(id).is_some() {
                            this.close_tab(id, window, cx);
                        }
                    }
                });
                self.internals.insert(key, InternalPage::Welcome(view, sub));
            }
            Route::NewTab | Route::NotFound(_) => {}
        }
    }

    fn settings_section_changed(&mut self, tab: TabId, section: SettingsSection, window: &mut Window, cx: &mut Context<Self>) {
        if !self.model.tab(tab).is_some_and(|t| matches!(t.route, Some(Route::Settings(_)))) {
            return;
        }
        let cmds = self.model.navigate_route(tab, Route::Settings(section));
        self.send(cmds);
        self.model_changed(window, cx);
    }

    /// A history / bookmark row was activated: navigate the hosting tab (Back returns here).
    fn library_open_url(&mut self, tab: TabId, url: &str, window: &mut Window, cx: &mut Context<Self>) {
        // Only addresses from the profile store; never an internal route.
        if !is_http(url) || self.model.tab(tab).is_none() {
            return;
        }
        if self.model.active_id() != Some(tab) {
            self.activate_tab_id(tab, window, cx);
        }
        let cmds = self.model.navigate_active(url);
        self.send(cmds);
        self.model_changed(window, cx);
    }

    /// A web address from one of our pages (Settings → Account's "Get a free address"): a new
    /// tab in front, placed like New Tab. Only `http(s)` addresses.
    pub(crate) fn open_url_tab(&mut self, url: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.library_open_new_tab(url, true, window, cx);
    }

    /// "Open in new tab" from a library page: a web tab placed like New Tab (`tabs.new_tab_placement`);
    /// `activate == false` keeps the library tab in front (middle click).
    fn library_open_new_tab(&mut self, url: &str, activate: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.closing || !is_http(url) {
            return;
        }
        let pos = app::settings(cx).tabs.new_tab_placement.into();
        let prev = self.active_view();
        let cmds = self.model.open(url, pos, activate).1;
        self.send(cmds);
        self.model_changed(window, cx);
        if activate {
            self.focus_chrome_if_native(prev);
        }
    }

    /// Focus the embedded page of the active tab (next render).
    pub(super) fn focus_internal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let handle = self.active_page().map(|p| p.focus_handle(cx));
        if let Some(h) = handle {
            window.focus(&h);
        }
    }

    /// Opens an internal page with singleton semantics (menus, shortcuts, gear): activate the
    /// existing tab of that kind in this window, else create a foreground tab after the active
    /// one. `explicit_section`: also navigate an existing tab to `route`'s subsection.
    pub(crate) fn open_internal(&mut self, route: Route, explicit_section: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.closing {
            return;
        }
        let kind = route.kind();
        let singleton = !matches!(kind, RouteKind::NewTab | RouteKind::NotFound);
        if let Some(id) = self.model.find_kind(kind).filter(|_| singleton) {
            self.activate_tab_id(id, window, cx);
            let same = self.model.tab(id).and_then(|t| t.route.as_ref()) == Some(&route);
            if explicit_section && !same {
                let prev = self.active_view();
                let cmds = self.model.navigate_route(id, route);
                self.send(cmds);
                self.model_changed(window, cx);
                self.focus_chrome_if_native(prev);
            }
            self.focus_user(Region::Internal, window, cx);
            cx.notify();
            return;
        }
        let prev = self.active_view();
        self.close_popup(window, cx, false);
        let cmds = self.model.open_route(route, OpenPosition::AfterActive, true).1;
        self.send(cmds);
        self.model_changed(window, cx);
        self.focus_chrome_if_native(prev);
    }

    /// A `veil://` address typed into the address bar (or the new tab field).
    pub(super) fn open_typed_route(&mut self, route: Route, window: &mut Window, cx: &mut Context<Self>) {
        let kind = route.kind();
        let singleton = !matches!(kind, RouteKind::NewTab | RouteKind::NotFound);
        let elsewhere = self.model.find_kind(kind).is_some_and(|id| Some(id) != self.model.active_id());
        let Some(active) = self.model.active_id().filter(|_| !(singleton && elsewhere)) else {
            return self.open_internal(route, true, window, cx);
        };
        let prev = self.active_view();
        let cmds = self.model.navigate_route(active, route);
        self.send(cmds);
        self.model_changed(window, cx);
        self.focus_chrome_if_native(prev);
        self.focus_content(window, cx);
    }

    /// Ctrl+F: on a Settings / History page it focuses the page's own search.
    pub(super) fn focus_internal_search(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match self.active_page() {
            Some(InternalPage::Settings(v, _)) => {
                let v = v.clone();
                v.update(cx, |v, cx| v.focus_search(window, cx));
                true
            }
            Some(InternalPage::Library(v, _)) => {
                let v = v.clone();
                v.update(cx, |v, cx| v.focus_search(window, cx));
                true
            }
            Some(InternalPage::Receipt(_) | InternalPage::Permissions(_) | InternalPage::Welcome(..)) | None => false,
        }
    }

    /// Escape on the welcome page is the page's. Returns whether there is one.
    pub(super) fn welcome_escape(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(InternalPage::Welcome(v, _)) = self.active_page() else { return false };
        let v = v.clone();
        v.update(cx, |v, cx| v.escape(window, cx));
        true
    }

    /// Ctrl+R on a library page refreshes its data without touching search or scroll.
    pub(super) fn reload_internal(&mut self, cx: &mut Context<Self>) {
        if let Some(InternalPage::Library(v, _)) = self.active_page() {
            let v = v.clone();
            v.update(cx, |v, cx| v.reload(cx));
        }
    }
}
