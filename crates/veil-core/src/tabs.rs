//! Window tab model with lifecycle. A pure state machine: user intents become
//! [`EngineCommand`]s (returned, never sent) and [`EngineEvent`]s are applied.
//!
//! Lifecycle notes: `Frozen` is reserved. CEF 158 exposes no page-freeze API, so
//! hidden views (`Background`) only get `SetVisible{false}`, which lets Chromium
//! throttle them; nothing is frozen. `Discarded` really releases the view.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};
use url::Url;
use crate::folders::{DragItem, Folder, FolderId};
use crate::routes::{self, Route};
use veil_engine::{CreateView, EngineCommand, EngineEvent, NativeWindow, PhysicalRect, StorageContext, ViewId};
use veil_storage::{FolderSnapshot, PinnedItemSnapshot, TabSnapshot, WindowSnapshot};

mod organise;
mod split;

pub use split::{SPLIT_MIN_RATIO, Split, pane_rects};

pub const RECENTLY_CLOSED_LIMIT: usize = 25;

/// URL of the native new-tab page. It is rendered by the UI; no engine view
/// exists for it until the user navigates somewhere.
pub const NEW_TAB_URL: &str = "unlisted://newtab";

/// Upper bound of tab-level back/forward entries kept per tab.
const NAV_LIMIT: usize = 100;

/// Stable model id, distinct from [`ViewId`] (a tab gets a new view after discard).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TabId(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lifecycle {
    /// No engine view exists yet (lazy / restored tab).
    Unloaded,
    Loading,
    Active,
    /// Has a hidden view (throttled by Chromium, not frozen).
    Background,
    /// Reserved; see module docs.
    Frozen,
    /// View closed to save memory; url/title kept; activation recreates the view.
    Discarded,
    Crashed,
    Closed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenPosition {
    AfterActive,
    End,
}

impl From<crate::settings::NewTabPlacement> for OpenPosition {
    fn from(p: crate::settings::NewTabPlacement) -> Self {
        match p {
            crate::settings::NewTabPlacement::AfterActive => Self::AfterActive,
            crate::settings::NewTabPlacement::End => Self::End,
        }
    }
}

/// Which tabs a bulk close targets relative to its anchor tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BulkClose {
    Others,
    Right,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LoadErrorInfo {
    pub code: i32,
    pub text: String,
    pub url: String,
}

#[derive(Clone, Debug)]
pub struct Tab {
    pub id: TabId,
    pub view: Option<ViewId>,
    pub url: String,
    pub title: String,
    pub favicon_url: Option<String>,
    pub lifecycle: Lifecycle,
    /// In the pinned section of its space (never together with `essential`).
    pub pinned: bool,
    /// Space id (`SpaceDef::id`) the tab belongs to. Meaningless for Essentials (visible everywhere).
    pub space: u32,
    /// In the window's Essentials grid, visible in every space (D-022).
    pub essential: bool,
    /// Containing folder; only pinned tabs can be in a folder.
    pub folder: Option<FolderId>,
    /// Unix ms the tab was last selected (stamped on activation and when it is left).
    pub last_active_ms: i64,
    pub loading: bool,
    pub progress: f64,
    pub can_go_back: bool,
    pub can_go_forward: bool,
    pub last_active: Instant,
    pub crashed: bool,
    pub load_error: Option<LoadErrorInfo>,
    /// `Some` while the tab shows an internal (native) page. The engine view, if any,
    /// is then parked: hidden, kept only so Back can return to the web page.
    pub route: Option<Route>,
    /// Tab-level history entries outside the engine's own history; see [`NavEntry`].
    nav_back: Vec<NavEntry>,
    nav_fwd: Vec<NavEntry>,
    /// The engine's own back/forward availability for the tab's view.
    engine_back: bool,
    engine_fwd: bool,
    /// Loading flag of a parked view (restored when the page is shown again).
    parked_loading: bool,
    /// An engine history navigation is in flight (do not treat it as a new navigation).
    hist_nav: bool,
}

/// One tab-level history entry.
///
/// The engine only knows its own page history. A tab can also show native pages
/// (settings, history, ...). Entries stitch both worlds: `nav_back` / `nav_fwd` hold
/// everything outside the engine's history, the engine's history covers the
/// run of web pages that is currently shown. At most one `Web` entry is `live`
/// (its view still exists, parked); the others are snapshots of the last URL and
/// get a fresh view (fresh engine history) when navigated to.
#[derive(Clone, Debug, PartialEq)]
enum NavEntry {
    Internal(Route),
    Web { url: String, title: String, live: bool },
}

impl Tab {
    /// True for the natively rendered new tab page (no engine view).
    pub fn is_new_tab_page(&self) -> bool {
        self.route.as_ref().is_some_and(Route::is_new_tab)
    }

    /// True while the tab shows any native internal page.
    pub fn is_internal(&self) -> bool {
        self.route.is_some()
    }

    fn live_entry_mut(&mut self) -> Option<&mut NavEntry> {
        self.nav_back
            .iter_mut()
            .chain(self.nav_fwd.iter_mut())
            .find(|e| matches!(e, NavEntry::Web { live: true, .. }))
    }

    fn current_entry(&self) -> NavEntry {
        match &self.route {
            Some(r) => NavEntry::Internal(r.clone()),
            None => NavEntry::Web { url: self.url.clone(), title: self.title.clone(), live: self.view.is_some() },
        }
    }

    /// Re-derives `can_go_back` / `can_go_forward` from engine and tab-level history.
    fn sync_flags(&mut self) {
        if self.route.is_some() {
            self.can_go_back = !self.nav_back.is_empty();
            self.can_go_forward = !self.nav_fwd.is_empty();
        } else {
            self.can_go_back = self.engine_back || !self.nav_back.is_empty();
            self.can_go_forward = self.engine_fwd || !self.nav_fwd.is_empty();
        }
    }

    fn set_internal(&mut self, route: Route) {
        self.url = route.url();
        self.title = route.title().into();
        self.route = Some(route);
        self.loading = false;
        self.progress = 0.0;
        self.load_error = None;
    }

    fn new(id: TabId, url: &str, title: &str, pinned: bool) -> Self {
        let route = Route::parse(url);
        let (url, title) = match &route {
            // Internal pages have fixed titles (an old session may hold "Welcome to VEIL").
            Some(r) => (r.url(), r.title().to_owned()),
            None => (url.to_owned(), title.to_owned()),
        };
        Tab {
            id,
            view: None,
            url,
            title,
            favicon_url: None,
            lifecycle: Lifecycle::Unloaded,
            pinned,
            space: 0,
            essential: false,
            folder: None,
            last_active_ms: 0,
            loading: false,
            progress: 0.0,
            can_go_back: false,
            can_go_forward: false,
            last_active: Instant::now(),
            crashed: false,
            load_error: None,
            route,
            nav_back: Vec::new(),
            nav_fwd: Vec::new(),
            engine_back: false,
            engine_fwd: false,
            parked_loading: false,
            hist_nav: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClosedTab {
    pub url: String,
    pub title: String,
    pub index: usize,
    pub pinned: bool,
    pub space: u32,
    pub essential: bool,
}

pub struct TabModel {
    tabs: Vec<Tab>,
    active: Option<TabId>,
    parent: NativeWindow,
    viewport: PhysicalRect,
    storage: StorageContext,
    view_ids: Arc<AtomicU64>,
    next_tab: u64,
    recently_closed: VecDeque<ClosedTab>,
    /// Space shown by this window (`SpaceDef::id`).
    active_space: u32,
    /// Last selected tab per space.
    space_last: HashMap<u32, TabId>,
    folders: Vec<Folder>,
    next_folder: u64,
    /// Every pinned tab and folder once, in one global order; siblings (same space and
    /// parent) are ordered by their relative position here.
    pin_order: Vec<DragItem>,
    /// The split-view pair (D-029), shown while one of its tabs is active.
    split: Option<Split>,
    /// Physical pixels between the split panes.
    split_gap: i32,
    /// Orientation and divider of the last pair, reused by the next one.
    split_last: Option<(bool, f32)>,
}

/// Id of the default (first) space until the UI tells the model otherwise.
pub const DEFAULT_SPACE: u32 = 1;

/// Unix milliseconds now.
pub fn unix_now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

/// Flat-order group of a tab: Essentials, then pinned, then everything else.
fn group_of(t: &Tab) -> u8 {
    if t.essential {
        0
    } else if t.pinned {
        1
    } else {
        2
    }
}

fn set<T: PartialEq>(slot: &mut T, v: T) -> bool {
    if *slot != v {
        *slot = v;
        true
    } else {
        false
    }
}

impl TabModel {
    /// `view_ids` must be shared by every window so [`ViewId`]s are globally unique.
    pub fn new(parent: NativeWindow, viewport: PhysicalRect, storage: StorageContext, view_ids: Arc<AtomicU64>) -> Self {
        Self {
            tabs: Vec::new(),
            active: None,
            parent,
            viewport,
            storage,
            view_ids,
            next_tab: 1,
            recently_closed: VecDeque::new(),
            active_space: DEFAULT_SPACE,
            space_last: HashMap::new(),
            folders: Vec::new(),
            next_folder: 1,
            pin_order: Vec::new(),
            split: None,
            split_gap: 8,
            split_last: None,
        }
    }

    // ---- accessors ----

    pub fn tabs(&self) -> &[Tab] {
        &self.tabs
    }
    pub fn tab(&self, id: TabId) -> Option<&Tab> {
        self.tabs.iter().find(|t| t.id == id)
    }
    pub fn active_id(&self) -> Option<TabId> {
        self.active
    }
    pub fn active(&self) -> Option<&Tab> {
        self.active.and_then(|id| self.tab(id))
    }
    pub fn active_index(&self) -> Option<usize> {
        self.active.and_then(|id| self.index_of(id))
    }
    pub fn tab_by_view(&self, view: ViewId) -> Option<&Tab> {
        self.tabs.iter().find(|t| t.view == Some(view))
    }
    pub fn viewport(&self) -> PhysicalRect {
        self.viewport
    }
    pub fn storage(&self) -> &StorageContext {
        &self.storage
    }
    pub fn recently_closed(&self) -> &VecDeque<ClosedTab> {
        &self.recently_closed
    }
    pub fn pinned_count(&self) -> usize {
        self.tabs.iter().filter(|t| t.pinned).count()
    }

    fn index_of(&self, id: TabId) -> Option<usize> {
        self.tabs.iter().position(|t| t.id == id)
    }

    fn alloc_tab(&mut self) -> TabId {
        let id = TabId(self.next_tab);
        self.next_tab += 1;
        id
    }

    fn alloc_view(&self) -> ViewId {
        ViewId(self.view_ids.fetch_add(1, Ordering::Relaxed))
    }

    /// Re-derives lifecycle for a tab that owns a view.
    fn recompute(&mut self, id: TabId) {
        let is_active = self.active == Some(id);
        if let Some(t) = self.tabs.iter_mut().find(|t| t.id == id) {
            if t.view.is_none() {
                return;
            }
            if t.route.is_some() {
                // Parked view behind a native page.
                t.lifecycle = if is_active { Lifecycle::Active } else { Lifecycle::Background };
                return;
            }
            t.lifecycle = if t.crashed {
                Lifecycle::Crashed
            } else if is_active {
                if t.loading {
                    Lifecycle::Loading
                } else {
                    Lifecycle::Active
                }
            } else {
                Lifecycle::Background
            };
        }
    }

    fn create_view_cmd(&self, view: ViewId, url: &str, visible: bool, bounds: PhysicalRect) -> EngineCommand {
        let url = if url.is_empty() { "about:blank" } else { url };
        EngineCommand::CreateView(CreateView {
            id: view,
            parent: self.parent,
            bounds,
            url: url.into(),
            visible,
            storage: self.storage.clone(),
        })
    }

    /// Clamps an insertion index into the group (0 essential, 1 pinned, 2 other) of the tab.
    fn clamp_index(&self, wanted: usize, group: u8, excluding_self: bool) -> usize {
        let cnt = |g: u8| self.tabs.iter().filter(|t| group_of(t) == g).count() - usize::from(excluding_self && group == g);
        let (e, p) = (cnt(0), cnt(1));
        let len = self.tabs.len() - usize::from(excluding_self);
        match group {
            0 => wanted.min(e),
            1 => wanted.clamp(e, e + p),
            _ => wanted.clamp(e + p, len),
        }
    }

    /// New tab in the active space, stamped "selected now" so it never archives at once.
    fn fresh_tab(&self, id: TabId, url: &str, title: &str, pinned: bool) -> Tab {
        let mut t = Tab::new(id, url, title, pinned);
        t.space = self.active_space;
        t.last_active_ms = unix_now_ms();
        t
    }

    // ---- intents ----

    /// Opens a tab with a live view. Returns the new tab id and commands.
    pub fn open(&mut self, url: &str, pos: OpenPosition, activate: bool) -> (TabId, Vec<EngineCommand>) {
        if let Some(route) = Route::parse(url) {
            return self.open_route(route, pos, activate);
        }
        let id = self.alloc_tab();
        let wanted = match pos {
            OpenPosition::AfterActive => self.active_index().map_or(self.tabs.len(), |i| i + 1),
            OpenPosition::End => self.tabs.len(),
        };
        let at = self.clamp_index(wanted, 2, false);
        self.tabs.insert(at, self.fresh_tab(id, url, "", false));
        let mut cmds = Vec::new();
        if activate || self.active.is_none() {
            cmds.extend(self.activate(id));
        } else {
            let view = self.alloc_view();
            let cmd = self.create_view_cmd(view, url, false, self.viewport);
            if let Some(t) = self.tabs.iter_mut().find(|t| t.id == id) {
                t.view = Some(view);
                t.loading = true;
            }
            cmds.push(cmd);
            self.recompute(id);
        }
        (id, cmds)
    }

    /// Opens a native new-tab-page tab (no engine view, no command besides
    /// hiding the previously active view when `activate`).
    pub fn open_new_tab(&mut self, activate: bool) -> (TabId, Vec<EngineCommand>) {
        self.open_new_tab_at(OpenPosition::AfterActive, activate)
    }

    /// Like [`Self::open_new_tab`] with an explicit placement (`tabs.new_tab_placement`).
    /// A pinned active tab never receives the tab inside the pinned group.
    pub fn open_new_tab_at(&mut self, pos: OpenPosition, activate: bool) -> (TabId, Vec<EngineCommand>) {
        self.open_route(Route::NewTab, pos, activate)
    }

    /// Tabs a bulk close would remove: never the anchor, never pinned tabs.
    pub fn bulk_close_targets(&self, anchor: TabId, scope: BulkClose) -> Vec<TabId> {
        let Some(idx) = self.index_of(anchor) else { return Vec::new() };
        // Only the anchor's space: tabs of other spaces are never bulk-closed.
        let a = &self.tabs[idx];
        let space = if a.essential { self.active_space } else { a.space };
        self.tabs
            .iter()
            .enumerate()
            .filter(|(i, t)| {
                t.id != anchor && !t.pinned && !t.essential && t.space == space && (scope == BulkClose::Others || *i > idx)
            })
            .map(|(_, t)| t.id)
            .collect()
    }

    /// Closes several tabs; the active tab (when among them) hands over like [`Self::close`].
    pub fn close_many(&mut self, ids: &[TabId]) -> Vec<EngineCommand> {
        ids.iter().flat_map(|id| self.close(*id)).collect()
    }

    /// Closes `id`. When it is the only tab, it is replaced by a new tab page instead of leaving
    /// the model empty (`tabs.last_tab_closes_window == false`). A lone new tab page is left as is.
    pub fn close_keep_one(&mut self, id: TabId) -> Vec<EngineCommand> {
        if self.tabs.len() == 1 && self.index_of(id).is_some() {
            if self.tabs[0].is_new_tab_page() {
                return Vec::new();
            }
            let mut cmds = self.close(id);
            cmds.extend(self.open_new_tab(true).1);
            return cmds;
        }
        self.close(id)
    }

    /// Opens a native internal page in a new tab (no engine view).
    pub fn open_route(&mut self, route: Route, pos: OpenPosition, activate: bool) -> (TabId, Vec<EngineCommand>) {
        let id = self.alloc_tab();
        let wanted = match pos {
            OpenPosition::AfterActive => self.active_index().map_or(self.tabs.len(), |i| i + 1),
            OpenPosition::End => self.tabs.len(),
        };
        let at = self.clamp_index(wanted, 2, false);
        self.tabs.insert(at, self.fresh_tab(id, &route.url(), route.title(), false));
        let cmds = if activate || self.active.is_none() { self.activate(id) } else { vec![] };
        (id, cmds)
    }

    /// First tab of the same page kind (singleton lookup for Settings, History, ...).
    pub fn find_kind(&self, kind: routes::RouteKind) -> Option<TabId> {
        self.tabs.iter().find(|t| t.route.as_ref().is_some_and(|r| r.kind() == kind)).map(|t| t.id)
    }

    /// Adds an `Unloaded` tab without any engine command (session restore).
    pub fn open_lazy(&mut self, url: &str, title: &str, pinned: bool) -> TabId {
        let id = self.alloc_tab();
        let at = self.clamp_index(if pinned { usize::MAX } else { self.tabs.len() }, if pinned { 1 } else { 2 }, false);
        self.tabs.insert(at, self.fresh_tab(id, url, title, pinned));
        if pinned {
            self.pin_order.push(DragItem::Tab(id));
        }
        id
    }

    pub fn activate(&mut self, id: TabId) -> Vec<EngineCommand> {
        self.activate_at(id, unix_now_ms())
    }

    /// [`Self::activate`] with an explicit clock. Selecting a tab of another space switches
    /// the window to that space (Essentials keep the current space).
    pub fn activate_at(&mut self, id: TabId, now_ms: i64) -> Vec<EngineCommand> {
        let Some(idx) = self.index_of(id) else { return vec![] };
        let native = self.tabs[idx].route.is_some();
        if self.active == Some(id) && (self.tabs[idx].view.is_some() || native) {
            return vec![];
        }
        let mut cmds = Vec::new();
        let prev = self.active.filter(|p| *p != id);
        // Moving between the two panes of the pair hides nothing; leaving the pair hides both.
        let pair = self.split.filter(|s| prev.is_some_and(|p| s.contains(p)));
        let within_pair = pair.is_some_and(|s| s.contains(id));
        if !within_pair {
            let leaving: Vec<TabId> = match pair {
                Some(s) => vec![s.first, s.second],
                None => prev.into_iter().collect(),
            };
            for t in leaving {
                if let Some(v) = self.tab(t).and_then(|t| t.view) {
                    cmds.push(EngineCommand::SetVisible { id: v, visible: false });
                }
            }
        }
        self.active = Some(id);
        cmds.extend(self.show_partner(id));
        if let Some(p) = prev.and_then(|p| self.tabs.iter_mut().find(|t| t.id == p)) {
            p.last_active_ms = now_ms; // it was in use until now
        }
        self.tabs[idx].last_active_ms = now_ms;
        if !self.tabs[idx].essential {
            self.active_space = self.tabs[idx].space;
        }
        self.space_last.insert(self.active_space, id);
        let view = match self.tabs[idx].view {
            _ if native => {
                // Native page (a parked view stays hidden): nothing to create or focus.
                self.tabs[idx].last_active = Instant::now();
                if let Some(p) = prev {
                    self.recompute(p);
                }
                self.recompute(id);
                return cmds;
            }
            Some(v) => {
                cmds.push(EngineCommand::SetBounds { id: v, bounds: self.bounds_for(id) });
                cmds.push(EngineCommand::SetVisible { id: v, visible: true });
                v
            }
            None => {
                let v = self.alloc_view();
                let url = self.tabs[idx].url.clone();
                cmds.push(self.create_view_cmd(v, &url, true, self.bounds_for(id)));
                let t = &mut self.tabs[idx];
                t.view = Some(v);
                t.loading = true;
                t.progress = 0.0;
                t.crashed = false;
                t.load_error = None;
                v
            }
        };
        cmds.push(EngineCommand::Focus(view));
        self.tabs[idx].last_active = Instant::now();
        if let Some(p) = prev {
            self.recompute(p);
        }
        self.recompute(id);
        cmds
    }

    pub fn close(&mut self, id: TabId) -> Vec<EngineCommand> {
        self.close_inner(id, true)
    }

    /// Removes a tab; `remember` puts it into the recently-closed list (archiving does not).
    fn close_inner(&mut self, id: TabId, remember: bool) -> Vec<EngineCommand> {
        let Some(idx) = self.index_of(id) else { return vec![] };
        let was_shown = self.split_shown().is_some();
        let partner = self.split_forget(id);
        let tab = self.tabs.remove(idx);
        self.pin_order.retain(|i| *i != DragItem::Tab(id));
        self.space_last.retain(|_, t| *t != id);
        let mut cmds = Vec::new();
        if let Some(v) = tab.view {
            cmds.push(EngineCommand::CloseView(v));
        }
        if remember {
            self.recently_closed.push_back(ClosedTab {
                url: tab.url,
                title: tab.title,
                index: idx,
                pinned: tab.pinned,
                space: tab.space,
                essential: tab.essential,
            });
            while self.recently_closed.len() > RECENTLY_CLOSED_LIMIT {
                self.recently_closed.pop_front();
            }
        }
        if self.active == Some(id)
            && let Some(p) = partner.filter(|_| was_shown)
        {
            // The other pane takes the page area and the focus.
            self.active = None;
            cmds.extend(self.activate(p));
        } else if self.active == Some(id) {
            self.active = None;
            // Neighbour in the visible space (right first, then left), else any neighbour.
            let visible = |t: &Tab| t.essential || t.space == self.active_space;
            let next = (idx..self.tabs.len())
                .chain((0..idx).rev())
                .find(|i| visible(&self.tabs[*i]))
                .or_else(|| if idx < self.tabs.len() { Some(idx) } else { idx.checked_sub(1) })
                .map(|i| self.tabs[i].id);
            if let Some(n) = next {
                cmds.extend(self.activate(n));
            }
        } else if was_shown && partner.is_some() {
            // The other pane closed: the active tab fills the page area.
            cmds.extend(self.layout_cmds());
        }
        cmds
    }

    /// Closed tabs, most recently closed first. Indices match [`Self::reopen_closed_at`].
    pub fn closed_tabs(&self) -> Vec<ClosedTab> {
        self.recently_closed.iter().rev().cloned().collect()
    }

    /// Reopens the most recently closed tab and activates it.
    pub fn reopen_closed(&mut self) -> Option<(TabId, Vec<EngineCommand>)> {
        self.reopen_closed_at(0)
    }

    /// Reopens entry `index` of [`Self::closed_tabs`] (0 = most recent), restoring
    /// its url, title, pinned state and position, removes it from the list and
    /// activates it. Page history is not kept by the model, so only the last URL is restored.
    pub fn reopen_closed_at(&mut self, index: usize) -> Option<(TabId, Vec<EngineCommand>)> {
        let pos = self.recently_closed.len().checked_sub(1)?.checked_sub(index)?;
        let c = self.recently_closed.remove(pos)?;
        let id = self.alloc_tab();
        let group = if c.essential { 0 } else if c.pinned { 1 } else { 2 };
        let at = self.clamp_index(c.index, group, false);
        let mut tab = self.fresh_tab(id, &c.url, &c.title, c.pinned);
        tab.essential = c.essential;
        // The tab returns to its own space (the UI validates it against the settings).
        tab.space = if c.essential { self.active_space } else { c.space };
        self.tabs.insert(at, tab);
        if c.pinned {
            self.pin_order.push(DragItem::Tab(id));
        }
        let cmds = self.activate(id);
        Some((id, cmds))
    }

    /// Moves a tab; the index is clamped to the tab's group (essential, pinned, other).
    /// A pinned tab is also reordered inside the pinned tree (see `move_item` for the
    /// folder-aware move).
    pub fn move_tab(&mut self, id: TabId, new_index: usize) {
        let Some(idx) = self.index_of(id) else { return };
        let at = self.clamp_index(new_index, group_of(&self.tabs[idx]), true);
        let t = self.tabs.remove(idx);
        let pinned = t.pinned;
        self.tabs.insert(at, t);
        if pinned {
            self.sync_pin_order_from_flat(id);
        }
    }

    /// Pins a tab into the root of its space (an Essentials tab becomes a pinned tab).
    pub fn pin(&mut self, id: TabId) {
        let Some(idx) = self.index_of(id) else { return };
        if self.tabs[idx].pinned {
            return;
        }
        let space = if self.tabs[idx].essential { self.active_space } else { self.tabs[idx].space };
        let t = &mut self.tabs[idx];
        t.pinned = true;
        t.essential = false;
        t.space = space;
        t.folder = None;
        self.pin_order.push(DragItem::Tab(id));
        self.resync_flat();
    }

    /// Makes a pinned or Essentials tab a normal tab (first slot of the normal group).
    pub fn unpin(&mut self, id: TabId) {
        let Some(idx) = self.index_of(id) else { return };
        if !self.tabs[idx].pinned && !self.tabs[idx].essential {
            return;
        }
        let was_essential = self.tabs[idx].essential;
        let mut t = self.tabs.remove(idx);
        t.pinned = false;
        t.essential = false;
        t.folder = None;
        if was_essential {
            t.space = self.active_space;
        }
        self.pin_order.retain(|i| *i != DragItem::Tab(id));
        let at = self.clamp_index(0, 2, false);
        self.tabs.insert(at, t);
    }

    /// Closes the parked view of a tab that shows a native page; its web entry
    /// becomes a snapshot (Back recreates the page with a fresh engine history).
    fn release_parked(&mut self, idx: usize) -> Vec<EngineCommand> {
        let t = &mut self.tabs[idx];
        if t.route.is_none() {
            return vec![];
        }
        let Some(v) = t.view.take() else { return vec![] };
        if let Some(NavEntry::Web { live, .. }) = t.live_entry_mut() {
            *live = false;
        }
        t.engine_back = false;
        t.engine_fwd = false;
        vec![EngineCommand::CloseView(v)]
    }

    /// Closes the parked view when no tab-level entry refers to it any more.
    fn prune_parked(&mut self, idx: usize) -> Vec<EngineCommand> {
        let t = &mut self.tabs[idx];
        if t.route.is_some() && t.view.is_some() && t.live_entry_mut().is_none() {
            let v = t.view.take().expect("checked");
            t.engine_back = false;
            t.engine_fwd = false;
            return vec![EngineCommand::CloseView(v)];
        }
        vec![]
    }

    pub fn can_discard(&self, id: TabId) -> bool {
        let on_screen = self.split_shown().is_some_and(|s| s.contains(id));
        self.tab(id).is_some_and(|t| t.view.is_some() && !t.loading && self.active != Some(id) && !on_screen)
    }

    /// Closes the tab's view but keeps the tab. Refuses active or loading tabs.
    pub fn discard(&mut self, id: TabId) -> Vec<EngineCommand> {
        if !self.can_discard(id) {
            return vec![];
        }
        if let Some(idx) = self.index_of(id).filter(|i| self.tabs[*i].route.is_some()) {
            return self.release_parked(idx);
        }
        let Some(t) = self.tabs.iter_mut().find(|t| t.id == id) else { return vec![] };
        let Some(view) = t.view.take() else { return vec![] };
        t.lifecycle = Lifecycle::Discarded;
        t.loading = false;
        t.progress = 0.0;
        t.crashed = false;
        t.engine_back = false;
        t.engine_fwd = false;
        t.sync_flags();
        vec![EngineCommand::CloseView(view)]
    }

    /// The visible engine view (none while a native page is shown).
    fn active_view(&self) -> Option<ViewId> {
        self.active().filter(|t| t.route.is_none()).and_then(|t| t.view)
    }

    pub fn navigate_active(&mut self, url: &str) -> Vec<EngineCommand> {
        let Some(aid) = self.active else {
            return self.open(url, OpenPosition::End, true).1;
        };
        if let Some(route) = Route::parse(url) {
            return self.navigate_route(aid, route);
        }
        let Some(idx) = self.index_of(aid) else { return vec![] };
        let mut cmds = Vec::new();
        if self.tabs[idx].route.is_some() {
            // Native page -> web: the current page becomes a tab-level entry, the
            // tab gets its (fresh) engine view. Same tab id.
            let entry = self.tabs[idx].current_entry();
            let t = &mut self.tabs[idx];
            push_limited(&mut t.nav_back, entry);
            t.nav_fwd.clear();
            cmds.extend(self.prune_parked(idx));
            // A remaining parked page in the back stack becomes a snapshot.
            cmds.extend(self.release_parked(idx));
            let v = self.alloc_view();
            cmds.push(self.create_view_cmd(v, url, true, self.bounds_for(aid)));
            let t = &mut self.tabs[idx];
            t.route = None;
            t.url = url.into();
            t.title = String::new();
            t.view = Some(v);
            t.loading = true;
            t.progress = 0.0;
            t.crashed = false;
            t.load_error = None;
            t.favicon_url = None;
            t.last_active = Instant::now();
            t.sync_flags();
            self.recompute(aid);
            cmds.push(EngineCommand::Focus(v));
            return cmds;
        }
        let Some(v) = self.active_view() else {
            // Discarded web tab: create the view.
            let v = self.alloc_view();
            let cmd = self.create_view_cmd(v, url, true, self.bounds_for(aid));
            if let Some(t) = self.tabs.iter_mut().find(|t| t.id == aid) {
                t.url = url.into();
                t.view = Some(v);
                t.loading = true;
                t.progress = 0.0;
                t.crashed = false;
                t.load_error = None;
                t.last_active = Instant::now();
                t.nav_fwd.clear();
                t.sync_flags();
            }
            self.recompute(aid);
            return vec![cmd, EngineCommand::Focus(v)];
        };
        if let Some(t) = self.tabs.iter_mut().find(|t| t.id == aid) {
            t.url = url.into();
            t.load_error = None;
            // A new navigation discards tab-level forward entries.
            t.nav_fwd.clear();
            t.sync_flags();
        }
        vec![EngineCommand::Navigate { id: v, url: url.into() }]
    }

    /// Shows `route` in tab `id` (tab-local navigation: the previous page becomes a
    /// back entry, forward entries are dropped). A web page's view is parked, hidden.
    pub fn navigate_route(&mut self, id: TabId, route: Route) -> Vec<EngineCommand> {
        let Some(idx) = self.index_of(id) else { return vec![] };
        if self.tabs[idx].route.as_ref() == Some(&route) {
            return vec![];
        }
        let mut cmds = Vec::new();
        let entry = self.tabs[idx].current_entry();
        let was_web_view = self.tabs[idx].route.is_none().then_some(self.tabs[idx].view).flatten();
        if let Some(v) = was_web_view {
            cmds.push(EngineCommand::SetVisible { id: v, visible: false });
        }
        let t = &mut self.tabs[idx];
        t.parked_loading = t.loading;
        push_limited(&mut t.nav_back, entry);
        t.nav_fwd.clear();
        t.set_internal(route);
        t.sync_flags();
        cmds.extend(self.prune_parked(idx));
        self.recompute(id);
        cmds
    }

    /// Replaces the shown internal page without adding a history entry (used when the
    /// page itself reports a state change that should not be navigable, e.g. a redirect).
    pub fn replace_route(&mut self, id: TabId, route: Route) {
        if let Some(t) = self.tabs.iter_mut().find(|t| t.id == id && t.route.is_some()) {
            t.set_internal(route);
        }
    }

    fn clear_active_error(&mut self) {
        let aid = self.active;
        if let Some(t) = self.tabs.iter_mut().find(|t| Some(t.id) == aid) {
            t.load_error = None;
        }
    }

    pub fn go_back(&mut self) -> Vec<EngineCommand> {
        self.step(true)
    }

    pub fn go_forward(&mut self) -> Vec<EngineCommand> {
        self.step(false)
    }

    /// Back / forward across engine history and tab-level entries.
    fn step(&mut self, back: bool) -> Vec<EngineCommand> {
        self.clear_active_error();
        let Some(idx) = self.active.and_then(|a| self.index_of(a)) else { return vec![] };
        // Inside a run of web pages the engine's own history goes first.
        if let (None, Some(v)) = (&self.tabs[idx].route, self.tabs[idx].view) {
            let t = &mut self.tabs[idx];
            let stack_empty = if back { t.nav_back.is_empty() } else { t.nav_fwd.is_empty() };
            // Without tab-level entries the engine is asked even when it has not said yet.
            if stack_empty || if back { t.engine_back } else { t.engine_fwd } {
                t.hist_nav = true;
                return vec![if back { EngineCommand::GoBack(v) } else { EngineCommand::GoForward(v) }];
            }
        }
        let pane = self.bounds_for(self.tabs[idx].id);
        let t = &mut self.tabs[idx];
        let Some(entry) = (if back { t.nav_back.pop() } else { t.nav_fwd.pop() }) else { return vec![] };
        let cur = t.current_entry();
        let mut cmds = Vec::new();
        // Leaving a live web page parks its view; the entry we push records that.
        if t.route.is_none()
            && let Some(v) = t.view
        {
            cmds.push(EngineCommand::SetVisible { id: v, visible: false });
            t.parked_loading = t.loading;
        }
        if back {
            push_limited(&mut t.nav_fwd, cur);
        } else {
            push_limited(&mut t.nav_back, cur);
        }
        match entry {
            NavEntry::Internal(r) => {
                t.set_internal(r);
            }
            NavEntry::Web { url, title, live: true } if t.view.is_some() => {
                t.route = None;
                t.url = url;
                t.title = title;
                t.loading = t.parked_loading;
                t.hist_nav = false;
                if let Some(v) = t.view {
                    cmds.push(EngineCommand::SetBounds { id: v, bounds: pane });
                    cmds.push(EngineCommand::SetVisible { id: v, visible: true });
                    cmds.push(EngineCommand::Focus(v));
                }
            }
            NavEntry::Web { url, title, .. } => {
                // Snapshot: free the parked view of another entry, then create a new one.
                cmds.extend(self.release_parked(idx));
                let v = self.alloc_view();
                let bounds = self.bounds_for(self.tabs[idx].id);
                cmds.push(self.create_view_cmd(v, &url, true, bounds));
                let t = &mut self.tabs[idx];
                t.route = None;
                t.url = url;
                t.title = title;
                t.view = Some(v);
                t.loading = true;
                t.progress = 0.0;
                t.crashed = false;
                t.engine_back = false;
                t.engine_fwd = false;
                t.hist_nav = false;
                cmds.push(EngineCommand::Focus(v));
            }
        }
        let t = &mut self.tabs[idx];
        t.sync_flags();
        let id = t.id;
        cmds.extend(self.prune_parked(idx));
        self.recompute(id);
        cmds
    }

    /// Reloads the active tab; also the recovery path after a renderer crash.
    pub fn reload(&mut self, ignore_cache: bool) -> Vec<EngineCommand> {
        let (Some(aid), Some(v)) = (self.active, self.active_view()) else { return vec![] };
        if let Some(t) = self.tabs.iter_mut().find(|t| t.id == aid) {
            t.crashed = false;
            t.load_error = None;
        }
        self.recompute(aid);
        vec![EngineCommand::Reload { id: v, ignore_cache }]
    }

    pub fn stop(&self) -> Vec<EngineCommand> {
        self.active_view().map(|id| vec![EngineCommand::Stop(id)]).unwrap_or_default()
    }

    pub fn set_viewport(&mut self, rect: PhysicalRect) -> Vec<EngineCommand> {
        self.viewport = rect;
        self.layout_cmds()
    }

    /// Closes every view and empties the model (not added to recently closed).
    pub fn close_all(&mut self) -> Vec<EngineCommand> {
        let had_views = self.tabs.iter().any(|t| t.view.is_some());
        self.tabs.clear();
        self.active = None;
        self.split = None;
        self.folders.clear();
        self.pin_order.clear();
        self.space_last.clear();
        if had_views {
            vec![EngineCommand::CloseAll]
        } else {
            vec![]
        }
    }

    // ---- events ----

    /// Applies an engine event. Returns true when the model changed.
    /// Events for unknown views (closed or discarded) are ignored.
    pub fn apply_event(&mut self, e: &EngineEvent) -> bool {
        let Some(view) = event_view(e) else { return false };
        let Some(id) = self.tab_by_view(view).map(|t| t.id) else { return false };
        let Some(t) = self.tabs.iter_mut().find(|t| t.id == id) else { return false };
        if t.route.is_some() {
            return Self::apply_parked_event(t, e);
        }
        let mut changed = false;
        match e {
            EngineEvent::AddressChanged { url, .. } => {
                // Web content can never make a tab claim an internal address.
                if routes::is_internal_url(url) {
                    return false;
                }
                // A navigation the page started itself drops tab-level forward entries.
                if !t.hist_nav && !t.nav_fwd.is_empty() && normalize_url(url) != normalize_url(&t.url) {
                    t.nav_fwd.clear();
                    t.sync_flags();
                    changed = true;
                }
                // load_error is kept: Chromium loads its error page right after LoadError.
                changed |= set(&mut t.url, url.clone());
            }
            EngineEvent::TitleChanged { title, .. } => changed |= set(&mut t.title, title.clone()),
            EngineEvent::FaviconUrlChanged { url, .. } => changed |= set(&mut t.favicon_url, url.clone()),
            EngineEvent::LoadingStateChanged { loading, can_go_back, can_go_forward, .. } => {
                if *loading {
                    changed |= set(&mut t.crashed, false);
                    if !t.loading {
                        changed |= set(&mut t.progress, 0.0);
                    }
                } else {
                    changed |= set(&mut t.progress, 1.0);
                    // A finished load of a different URL than the failed one means the
                    // user moved on; the error no longer applies.
                    let stale = t.load_error.as_ref().is_some_and(|e| normalize_url(&e.url) != normalize_url(&t.url));
                    if stale {
                        t.load_error = None;
                        changed = true;
                    }
                }
                changed |= set(&mut t.loading, *loading);
                if !*loading {
                    t.hist_nav = false;
                }
                t.engine_back = *can_go_back;
                t.engine_fwd = *can_go_forward;
                let (b, f) = (t.can_go_back, t.can_go_forward);
                t.sync_flags();
                changed |= (b, f) != (t.can_go_back, t.can_go_forward);
            }
            EngineEvent::LoadProgress { progress, .. } => changed |= set(&mut t.progress, progress.clamp(0.0, 1.0)),
            EngineEvent::LoadError { code, text, url, .. } => {
                changed |= set(&mut t.load_error, Some(LoadErrorInfo { code: *code, text: text.clone(), url: url.clone() }));
            }
            EngineEvent::RendererTerminated { .. } => {
                changed |= set(&mut t.crashed, true);
                changed |= set(&mut t.loading, false);
            }
            EngineEvent::ViewClosed(_) => {
                // The engine closed a view we still track (not via close/discard):
                // keep the tab and let activation recreate the view.
                t.view = None;
                t.engine_back = false;
                t.engine_fwd = false;
                t.sync_flags();
                t.loading = false;
                t.lifecycle = Lifecycle::Discarded;
                return true;
            }
            _ => return false,
        }
        let before = self.tab(id).map(|t| t.lifecycle);
        self.recompute(id);
        changed || before != self.tab(id).map(|t| t.lifecycle)
    }

    /// Events of a view that is parked behind a native page: only bookkeeping.
    fn apply_parked_event(t: &mut Tab, e: &EngineEvent) -> bool {
        match e {
            EngineEvent::AddressChanged { url, .. } if !routes::is_internal_url(url) => {
                if let Some(NavEntry::Web { url: u, .. }) = t.live_entry_mut() {
                    *u = url.clone();
                }
                false
            }
            EngineEvent::TitleChanged { title, .. } => {
                if let Some(NavEntry::Web { title: tt, .. }) = t.live_entry_mut() {
                    *tt = title.clone();
                }
                false
            }
            EngineEvent::LoadingStateChanged { loading, can_go_back, can_go_forward, .. } => {
                t.parked_loading = *loading;
                t.engine_back = *can_go_back;
                t.engine_fwd = *can_go_forward;
                false
            }
            EngineEvent::RendererTerminated { .. } => {
                t.crashed = true;
                t.parked_loading = false;
                false
            }
            EngineEvent::ViewClosed(_) => {
                t.view = None;
                t.engine_back = false;
                t.engine_fwd = false;
                if let Some(NavEntry::Web { live, .. }) = t.live_entry_mut() {
                    *live = false;
                }
                true
            }
            _ => false,
        }
    }

    // ---- analysis / persistence ----

    /// Groups of tabs with the same URL ignoring the fragment.
    pub fn find_duplicates(&self) -> Vec<Vec<TabId>> {
        let mut groups: Vec<(String, Vec<TabId>)> = Vec::new();
        for t in &self.tabs {
            if t.url.is_empty() || t.url == "about:blank" || t.route.is_some() {
                continue;
            }
            let key = normalize_url(&t.url);
            match groups.iter_mut().find(|(k, _)| *k == key) {
                Some((_, v)) => v.push(t.id),
                None => groups.push((key, vec![t.id])),
            }
        }
        groups.into_iter().map(|(_, v)| v).filter(|v| v.len() > 1).collect()
    }

    /// `None` for private storage: private sessions are never persisted.
    pub fn snapshot(&self) -> Option<WindowSnapshot> {
        if matches!(self.storage, StorageContext::Private(_)) {
            return None;
        }
        let (folders, pinned_order) = self.snapshot_parts();
        Some(WindowSnapshot {
            tabs: self
                .tabs
                .iter()
                .map(|t| TabSnapshot {
                    url: t.url.clone(),
                    title: t.title.clone(),
                    pinned: t.pinned,
                    space: t.space,
                    essential: t.essential,
                    folder: t.folder.map(|f| f.0),
                    last_active_ms: t.last_active_ms,
                })
                .collect(),
            active: self.active_index().unwrap_or(0),
            active_space: self.active_space,
            folders,
            pinned_order,
        })
    }

    /// Builds a model of `Unloaded` tabs with the default space list (`[DEFAULT_SPACE]`);
    /// see [`Self::restore_in_spaces`]. The caller then activates the saved active tab
    /// (`activate_index(snapshot.active)`), creating just one view.
    pub fn restore(
        snapshot: &WindowSnapshot,
        parent: NativeWindow,
        viewport: PhysicalRect,
        storage: StorageContext,
        view_ids: Arc<AtomicU64>,
    ) -> TabModel {
        Self::restore_in_spaces(snapshot, parent, viewport, storage, view_ids, &[DEFAULT_SPACE], unix_now_ms())
    }

    /// Like [`Self::restore`] with the configured space ids (first = default space) and the
    /// clock. Tolerates v1 and damaged snapshots:
    /// * a window without `active_space` is a v1 window: every tab goes to the first space
    ///   and v1 *pinned* tabs (the UI showed them as the icon grid) become Essentials;
    /// * unknown spaces, folders, cyclic/too deep parents are repaired to the first space or
    ///   the root; `last_active_ms == 0` becomes `now_ms` (nothing archives on upgrade).
    ///
    /// Snapshots written by [`Self::snapshot`] keep their flat order, so `snapshot.active`
    /// stays a valid index.
    pub fn restore_in_spaces(
        snapshot: &WindowSnapshot,
        parent: NativeWindow,
        viewport: PhysicalRect,
        storage: StorageContext,
        view_ids: Arc<AtomicU64>,
        spaces: &[u32],
        now_ms: i64,
    ) -> TabModel {
        let mut m = TabModel::new(parent, viewport, storage, view_ids);
        let first = spaces.iter().copied().find(|s| *s != 0).unwrap_or(DEFAULT_SPACE);
        let valid = |s: u32| s != 0 && (spaces.is_empty() || spaces.contains(&s));
        let legacy = snapshot.active_space == 0;
        m.active_space = if valid(snapshot.active_space) { snapshot.active_space } else { first };
        m.load_folders(&snapshot.folders, &valid, first);
        let mut ids = Vec::with_capacity(snapshot.tabs.len());
        for t in &snapshot.tabs {
            let id = m.alloc_tab();
            let essential = if legacy { t.pinned } else { t.essential };
            let pinned = !legacy && t.pinned && !essential;
            let mut tab = Tab::new(id, &t.url, &t.title, pinned);
            tab.essential = essential;
            tab.space = if valid(t.space) { t.space } else { first };
            tab.folder = t
                .folder
                .map(FolderId)
                .filter(|f| pinned && m.folder(*f).is_some_and(|f| f.space == tab.space));
            tab.last_active_ms = if t.last_active_ms > 0 { t.last_active_ms } else { now_ms };
            m.tabs.push(tab);
            ids.push(id);
        }
        m.pin_order = snapshot
            .pinned_order
            .iter()
            .filter_map(|i| match i {
                PinnedItemSnapshot::Tab(n) => ids.get(*n).map(|id| DragItem::Tab(*id)),
                PinnedItemSnapshot::Folder(f) => Some(DragItem::Folder(FolderId(*f))),
            })
            .collect();
        m.normalize_pin_order();
        m
    }

    pub fn activate_index(&mut self, index: usize) -> Vec<EngineCommand> {
        match self.tabs.get(index.min(self.tabs.len().saturating_sub(1))).map(|t| t.id) {
            Some(id) => self.activate(id),
            None => vec![],
        }
    }
}

fn push_limited(stack: &mut Vec<NavEntry>, e: NavEntry) {
    stack.push(e);
    if stack.len() > NAV_LIMIT {
        stack.remove(0);
    }
}

fn event_view(e: &EngineEvent) -> Option<ViewId> {
    use EngineEvent::*;
    match e {
        AddressChanged { id, .. }
        | TitleChanged { id, .. }
        | FaviconUrlChanged { id, .. }
        | LoadingStateChanged { id, .. }
        | LoadProgress { id, .. }
        | LoadError { id, .. }
        | RendererTerminated { id, .. } => Some(*id),
        ViewClosed(id) => Some(*id),
        _ => None,
    }
}

fn normalize_url(u: &str) -> String {
    match Url::parse(u) {
        Ok(mut p) => {
            p.set_fragment(None);
            p.into()
        }
        Err(_) => u.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use veil_engine::RendererTermination;

    fn model_with(storage: StorageContext) -> TabModel {
        TabModel::new(
            NativeWindow(1),
            PhysicalRect { x: 0, y: 80, width: 800, height: 600 },
            storage,
            Arc::new(AtomicU64::new(100)),
        )
    }
    fn model() -> TabModel {
        model_with(StorageContext::Profile("default".into()))
    }
    fn creates(c: &[EngineCommand]) -> usize {
        c.iter().filter(|c| matches!(c, EngineCommand::CreateView(_))).count()
    }
    fn urls(m: &TabModel) -> Vec<String> {
        m.tabs().iter().map(|t| t.url.clone()).collect()
    }

    #[test]
    fn open_activates_and_hides_previous() {
        let mut m = model();
        let (a, c) = m.open("https://a/", OpenPosition::End, true);
        assert_eq!(creates(&c), 1);
        assert!(matches!(c.last(), Some(EngineCommand::Focus(_))));
        let va = m.tab(a).unwrap().view.unwrap();
        let (b, c) = m.open("https://b/", OpenPosition::AfterActive, true);
        assert!(matches!(c[0], EngineCommand::SetVisible { id, visible: false } if id == va));
        assert_eq!(m.active_id(), Some(b));
        assert_eq!(m.tab(a).unwrap().lifecycle, Lifecycle::Background);
        assert_eq!(m.tab(b).unwrap().lifecycle, Lifecycle::Loading);
    }

    #[test]
    fn background_open_is_hidden() {
        let mut m = model();
        m.open("https://a/", OpenPosition::End, true);
        let (b, c) = m.open("https://b/", OpenPosition::End, false);
        match &c[..] {
            [EngineCommand::CreateView(cv)] => assert!(!cv.visible),
            other => panic!("{other:?}"),
        }
        assert_eq!(m.tab(b).unwrap().lifecycle, Lifecycle::Background);
        assert_ne!(m.active_id(), Some(b));
    }

    #[test]
    fn new_tab_placement_after_active_vs_end() {
        use crate::settings::NewTabPlacement;
        let mut m = model();
        let (a, _) = m.open("https://a/", OpenPosition::End, true);
        m.open("https://b/", OpenPosition::End, false);
        m.open("https://c/", OpenPosition::End, false);
        let (n, _) = m.open_new_tab_at(NewTabPlacement::AfterActive.into(), true);
        assert_eq!(m.tabs().iter().position(|t| t.id == n), Some(1));
        let (e, _) = m.open_new_tab_at(NewTabPlacement::End.into(), true);
        assert_eq!(m.tabs().iter().position(|t| t.id == e), Some(4));
        assert_eq!(m.active_id(), Some(e));
        assert_eq!(m.tabs()[0].id, a);
    }

    #[test]
    fn new_tab_after_pinned_active_lands_in_first_normal_slot() {
        let mut m = model();
        let (a, _) = m.open("https://a/", OpenPosition::End, true);
        m.open("https://b/", OpenPosition::End, false);
        m.pin(a);
        m.activate(a);
        let (n, _) = m.open_new_tab(true);
        assert_eq!(m.tabs().iter().position(|t| t.id == n), Some(1));
    }

    #[test]
    fn bulk_close_targets_exclude_pinned_and_anchor() {
        let mut m = model();
        let ids: Vec<TabId> = (0..6).map(|i| m.open(&format!("https://t{i}/"), OpenPosition::End, i == 0).0).collect();
        m.pin(ids[0]);
        m.pin(ids[1]);
        // order: 0 1 (pinned) 2 3 4 5; anchor = 3
        assert_eq!(m.bulk_close_targets(ids[3], BulkClose::Others), vec![ids[2], ids[4], ids[5]]);
        assert_eq!(m.bulk_close_targets(ids[3], BulkClose::Right), vec![ids[4], ids[5]]);
        assert!(m.bulk_close_targets(ids[5], BulkClose::Right).is_empty());
        let targets = m.bulk_close_targets(ids[3], BulkClose::Others);
        m.activate(ids[3]);
        m.close_many(&targets);
        assert_eq!(m.tabs().len(), 3);
        assert_eq!(m.active_id(), Some(ids[3]));
    }

    #[test]
    fn closing_last_tab_keeps_a_new_tab_page() {
        let mut m = model();
        let (a, _) = m.open("https://a/", OpenPosition::End, true);
        let cmds = m.close_keep_one(a);
        assert!(cmds.iter().any(|c| matches!(c, EngineCommand::CloseView(_))));
        assert_eq!(m.tabs().len(), 1);
        assert!(m.active().unwrap().is_new_tab_page());
        // A lone new tab page stays put (nothing to replace it with).
        let only = m.active_id().unwrap();
        assert!(m.close_keep_one(only).is_empty());
        assert_eq!(m.active_id(), Some(only));
        // With several tabs it behaves like close.
        let (b, _) = m.open("https://b/", OpenPosition::End, true);
        m.close_keep_one(b);
        assert_eq!(m.tabs().len(), 1);
    }

    #[test]
    fn view_ids_unique_across_windows() {
        let ids = Arc::new(AtomicU64::new(1));
        let mk = || TabModel::new(NativeWindow(1), PhysicalRect::default(), StorageContext::Profile("p".into()), ids.clone());
        let (mut a, mut b) = (mk(), mk());
        let (ta, _) = a.open("https://a/", OpenPosition::End, true);
        let (tb, _) = b.open("https://b/", OpenPosition::End, true);
        assert_ne!(a.tab(ta).unwrap().view, b.tab(tb).unwrap().view);
    }

    #[test]
    fn lazy_restore_creates_exactly_one_view() {
        let snap = WindowSnapshot {
            tabs: (0..5)
                .map(|i| TabSnapshot {
                    url: format!("https://t{i}/"),
                    title: format!("T{i}"),
                    pinned: i == 0,
                    space: 1,
                    last_active_ms: 1_000,
                    ..Default::default()
                })
                .collect(),
            active: 3,
            active_space: 1,
            pinned_order: vec![veil_storage::PinnedItemSnapshot::Tab(0)],
            ..Default::default()
        };
        let mut m = TabModel::restore(
            &snap,
            NativeWindow(1),
            PhysicalRect { x: 0, y: 0, width: 10, height: 10 },
            StorageContext::Profile("p".into()),
            Arc::new(AtomicU64::new(1)),
        );
        assert!(m.tabs().iter().all(|t| t.lifecycle == Lifecycle::Unloaded && t.view.is_none()));
        let c = m.activate_index(snap.active);
        assert_eq!(creates(&c), 1);
        match &c[0] {
            EngineCommand::CreateView(cv) => {
                assert_eq!(cv.url, "https://t3/");
                assert!(cv.visible);
            }
            o => panic!("{o:?}"),
        }
        assert_eq!(m.tabs().iter().filter(|t| t.view.is_some()).count(), 1);
        assert_eq!(m.active_index(), Some(3));
        // Selecting the tab stamps it; everything else round-trips unchanged.
        let mut expected = snap.clone();
        expected.tabs[3].last_active_ms = m.tabs()[3].last_active_ms;
        assert!(expected.tabs[3].last_active_ms > 1_000);
        assert_eq!(m.snapshot().unwrap(), expected);
    }

    #[test]
    fn close_active_picks_right_then_left() {
        let mut m = model();
        let ids: Vec<TabId> = (0..4).map(|i| m.open(&format!("https://{i}/"), OpenPosition::End, true).0).collect();
        m.activate(ids[1]);
        m.close(ids[1]);
        assert_eq!(m.active_id(), Some(ids[2]));
        m.activate(ids[3]);
        m.close(ids[3]);
        assert_eq!(m.active_id(), Some(ids[2]));
        m.close(ids[2]);
        assert_eq!(m.active_id(), Some(ids[0]));
        let c = m.close(ids[0]);
        assert_eq!(m.active_id(), None);
        assert!(matches!(c[0], EngineCommand::CloseView(_)));
        assert!(m.tabs().is_empty());
    }

    #[test]
    fn close_inactive_keeps_active() {
        let mut m = model();
        let (a, _) = m.open("https://a/", OpenPosition::End, true);
        let (b, _) = m.open("https://b/", OpenPosition::End, true);
        let c = m.close(a);
        assert_eq!(c.len(), 1);
        assert_eq!(m.active_id(), Some(b));
    }

    #[test]
    fn pinned_invariant() {
        let mut m = model();
        let (a, _) = m.open("https://a/", OpenPosition::End, true);
        let (b, _) = m.open("https://b/", OpenPosition::End, true);
        let (c, _) = m.open("https://c/", OpenPosition::End, true);
        m.pin(c);
        assert_eq!(urls(&m), ["https://c/", "https://a/", "https://b/"]);
        m.pin(b);
        assert_eq!(urls(&m), ["https://c/", "https://b/", "https://a/"]);
        m.move_tab(a, 0);
        assert_eq!(m.tabs()[2].id, a, "unpinned cannot enter pinned group");
        m.move_tab(c, 5);
        assert_eq!(m.tabs()[1].id, c, "pinned cannot leave pinned group");
        m.activate(c);
        let (n, _) = m.open("https://n/", OpenPosition::AfterActive, false);
        assert_eq!(m.tabs().iter().position(|t| t.id == n), Some(2));
        m.unpin(c);
        assert_eq!(m.tabs()[1].id, c);
        assert_eq!(m.pinned_count(), 1);
        let l = m.open_lazy("https://p/", "", true);
        assert_eq!(m.tabs()[1].id, l);
        let first_unpinned = m.tabs().iter().position(|t| !t.pinned).unwrap();
        assert!(m.tabs()[first_unpinned..].iter().all(|t| !t.pinned));
    }

    #[test]
    fn discard_rules() {
        let mut m = model();
        let (a, _) = m.open("https://a/", OpenPosition::End, true);
        let (b, _) = m.open("https://b/", OpenPosition::End, true);
        assert!(m.discard(b).is_empty(), "active");
        assert!(m.discard(a).is_empty(), "loading");
        let va = m.tab(a).unwrap().view.unwrap();
        m.apply_event(&EngineEvent::LoadingStateChanged { id: va, loading: false, can_go_back: false, can_go_forward: false });
        let c = m.discard(a);
        assert!(matches!(c[..], [EngineCommand::CloseView(v)] if v == va));
        let t = m.tab(a).unwrap();
        assert_eq!((t.lifecycle, t.view), (Lifecycle::Discarded, None));
        assert!(m.discard(a).is_empty());
        // late ViewClosed ignored
        assert!(!m.apply_event(&EngineEvent::ViewClosed(va)));
        // reactivation recreates a new view
        let c = m.activate(a);
        assert_eq!(creates(&c), 1);
        assert_ne!(m.tab(a).unwrap().view, Some(va));
    }

    #[test]
    fn recently_closed_bound_and_reopen() {
        let mut m = model();
        for i in 0..30 {
            let (id, _) = m.open(&format!("https://{i}/"), OpenPosition::End, true);
            m.close(id);
        }
        assert_eq!(m.recently_closed().len(), RECENTLY_CLOSED_LIMIT);
        assert_eq!(m.recently_closed().front().unwrap().url, "https://5/");
        let (id, c) = m.reopen_closed().unwrap();
        assert_eq!(creates(&c), 1);
        assert_eq!(m.tab(id).unwrap().url, "https://29/");
        assert_eq!(m.active_id(), Some(id));
        assert_eq!(m.recently_closed().len(), RECENTLY_CLOSED_LIMIT - 1);
        let mut empty = model();
        assert!(empty.reopen_closed().is_none());
    }

    #[test]
    fn unknown_view_events_ignored() {
        let mut m = model();
        m.open("https://a/", OpenPosition::End, true);
        let ghost = ViewId(9999);
        assert!(!m.apply_event(&EngineEvent::TitleChanged { id: ghost, title: "x".into() }));
        assert!(!m.apply_event(&EngineEvent::RendererTerminated { id: ghost, reason: RendererTermination::Crashed }));
        assert!(!m.apply_event(&EngineEvent::ViewClosed(ghost)));
        assert!(!m.apply_event(&EngineEvent::AllViewsClosed));
    }

    #[test]
    fn events_update_state() {
        let mut m = model();
        let (a, _) = m.open("https://a/", OpenPosition::End, true);
        let v = m.tab(a).unwrap().view.unwrap();
        assert!(m.apply_event(&EngineEvent::TitleChanged { id: v, title: "A".into() }));
        assert!(!m.apply_event(&EngineEvent::TitleChanged { id: v, title: "A".into() }));
        assert!(m.apply_event(&EngineEvent::FaviconUrlChanged { id: v, url: Some("https://a/f.ico".into()) }));
        assert!(m.apply_event(&EngineEvent::LoadError { id: v, code: -105, text: "DNS".into(), url: "https://a/".into() }));
        assert_eq!(m.tab(a).unwrap().load_error.as_ref().unwrap().code, -105);
        m.apply_event(&EngineEvent::AddressChanged { id: v, url: "https://a/".into() });
        assert!(m.tab(a).unwrap().load_error.is_some(), "address change keeps the error");
        m.apply_event(&EngineEvent::LoadingStateChanged { id: v, loading: true, can_go_back: false, can_go_forward: false });
        assert!(m.tab(a).unwrap().load_error.is_some(), "loading start keeps the error");
        m.apply_event(&EngineEvent::LoadingStateChanged { id: v, loading: false, can_go_back: false, can_go_forward: false });
        assert!(m.tab(a).unwrap().load_error.is_some(), "error page for the failed url keeps the error");
        // navigating elsewhere and finishing clears it
        m.navigate_active("https://a/2");
        assert!(m.tab(a).unwrap().load_error.is_none());
        m.apply_event(&EngineEvent::LoadError { id: v, code: -105, text: "DNS".into(), url: "https://a/2".into() });
        m.apply_event(&EngineEvent::AddressChanged { id: v, url: "https://other/".into() });
        m.apply_event(&EngineEvent::LoadingStateChanged { id: v, loading: false, can_go_back: false, can_go_forward: false });
        assert!(m.tab(a).unwrap().load_error.is_none(), "finished load of a different url clears the error");
        for f in [TabModel::go_back, TabModel::go_forward] {
            m.apply_event(&EngineEvent::LoadError { id: v, code: -1, text: "x".into(), url: "https://other/".into() });
            f(&mut m);
            assert!(m.tab(a).unwrap().load_error.is_none());
        }
        m.apply_event(&EngineEvent::LoadError { id: v, code: -1, text: "x".into(), url: "https://other/".into() });
        m.reload(false);
        assert!(m.tab(a).unwrap().load_error.is_none());
        assert!(m.apply_event(&EngineEvent::LoadProgress { id: v, progress: 0.5 }));
        assert!(m.apply_event(&EngineEvent::LoadingStateChanged { id: v, loading: false, can_go_back: true, can_go_forward: false }));
        let t = m.tab(a).unwrap();
        assert_eq!((t.lifecycle, t.can_go_back, t.progress), (Lifecycle::Active, true, 1.0));
    }

    #[test]
    fn crash_then_reload() {
        let mut m = model();
        let (a, _) = m.open("https://a/", OpenPosition::End, true);
        let v = m.tab(a).unwrap().view.unwrap();
        assert!(m.apply_event(&EngineEvent::RendererTerminated { id: v, reason: RendererTermination::Crashed }));
        let t = m.tab(a).unwrap();
        assert_eq!((t.lifecycle, t.crashed, t.view), (Lifecycle::Crashed, true, Some(v)));
        let c = m.reload(false);
        assert!(matches!(c[..], [EngineCommand::Reload { id, ignore_cache: false }] if id == v));
        assert!(!m.tab(a).unwrap().crashed);
        assert!(m.apply_event(&EngineEvent::LoadingStateChanged { id: v, loading: true, can_go_back: false, can_go_forward: false }));
        assert_eq!(m.tab(a).unwrap().lifecycle, Lifecycle::Loading);
    }

    #[test]
    fn viewport_and_nav_commands() {
        let mut m = model();
        assert!(m.set_viewport(PhysicalRect::default()).is_empty());
        let (a, _) = m.open("https://a/", OpenPosition::End, true);
        m.open("https://b/", OpenPosition::End, false);
        let r = PhysicalRect { x: 1, y: 2, width: 3, height: 4 };
        let c = m.set_viewport(r);
        assert!(matches!(c[..], [EngineCommand::SetBounds { bounds, .. }] if bounds == r));
        assert_eq!(m.go_back().len(), 1);
        assert_eq!(m.go_forward().len(), 1);
        assert_eq!(m.stop().len(), 1);
        let c = m.navigate_active("https://z/");
        assert!(matches!(&c[..], [EngineCommand::Navigate { .. }]));
        assert_eq!(m.tab(a).unwrap().url, "https://z/");
        // switching tabs shows the view with current bounds
        let b = m.tabs()[1].id;
        let c = m.activate(b);
        assert!(c.iter().any(|c| matches!(c, EngineCommand::SetBounds { bounds, .. } if *bounds == r)));
    }

    #[test]
    fn duplicates_ignore_fragment() {
        let mut m = model();
        m.open_lazy("https://a.com/x#one", "", false);
        m.open_lazy("https://a.com/x#two", "", false);
        m.open_lazy("https://b.com/", "", false);
        m.open_lazy("about:blank", "", false);
        m.open_lazy("about:blank", "", false);
        let d = m.find_duplicates();
        assert_eq!(d.len(), 1);
        assert_eq!(d[0].len(), 2);
    }

    #[test]
    fn private_never_snapshots() {
        let mut m = model_with(StorageContext::Private(1));
        m.open("https://a/", OpenPosition::End, true);
        assert!(m.snapshot().is_none());
    }

    #[test]
    fn close_all_emits_close_all() {
        let mut m = model();
        assert!(m.close_all().is_empty());
        m.open("https://a/", OpenPosition::End, true);
        assert!(matches!(m.close_all()[..], [EngineCommand::CloseAll]));
        assert!(m.tabs().is_empty() && m.active_id().is_none());
    }

    #[test]
    fn unexpected_view_closed_marks_discarded() {
        let mut m = model();
        let (a, _) = m.open("https://a/", OpenPosition::End, true);
        let v = m.tab(a).unwrap().view.unwrap();
        assert!(m.apply_event(&EngineEvent::ViewClosed(v)));
        assert_eq!(m.tab(a).unwrap().lifecycle, Lifecycle::Discarded);
        assert_eq!(creates(&m.activate(a)), 1);
    }

    #[test]
    fn new_tab_page_has_no_view() {
        let mut m = model();
        let (a, _) = m.open("https://a/", OpenPosition::End, true);
        let va = m.tab(a).unwrap().view.unwrap();
        let (n, c) = m.open_new_tab(true);
        assert_eq!(creates(&c), 0);
        assert!(matches!(c[..], [EngineCommand::SetVisible { id, visible: false }] if id == va));
        let t = m.tab(n).unwrap();
        assert!(t.is_new_tab_page());
        assert_eq!((t.view, t.lifecycle, t.title.as_str()), (None, Lifecycle::Unloaded, "New Tab"));
        assert_eq!(m.active_id(), Some(n));
        assert!(m.activate(n).is_empty());
        // switching away and back never creates a view
        m.activate(a);
        assert_eq!(creates(&m.activate(n)), 0);
    }

    #[test]
    fn navigate_from_new_tab_creates_one_view() {
        let mut m = model();
        let (n, _) = m.open_new_tab(true);
        let c = m.navigate_active("https://x/");
        assert_eq!(creates(&c), 1);
        match &c[..] {
            [EngineCommand::CreateView(cv), EngineCommand::Focus(f)] => {
                assert_eq!(cv.url, "https://x/");
                assert!(cv.visible);
                assert_eq!(cv.id, *f);
            }
            o => panic!("{o:?}"),
        }
        let t = m.tab(n).unwrap();
        assert!(!t.is_new_tab_page() && t.view.is_some());
        assert_eq!(t.lifecycle, Lifecycle::Loading);
        assert_eq!(creates(&m.navigate_active("https://y/")), 0);
    }

    #[test]
    fn closing_new_tab_emits_no_close_view() {
        let mut m = model();
        let (n, _) = m.open_new_tab(true);
        assert!(m.close(n).is_empty());
    }

    #[test]
    fn new_tab_snapshot_round_trip() {
        let mut m = model();
        m.open("https://a/", OpenPosition::End, true);
        m.open_new_tab(true);
        let snap = m.snapshot().unwrap();
        assert_eq!(snap.tabs[1].url, NEW_TAB_URL);
        let mut r = TabModel::restore(
            &snap,
            NativeWindow(1),
            PhysicalRect::default(),
            StorageContext::Profile("p".into()),
            Arc::new(AtomicU64::new(1)),
        );
        assert!(r.tabs()[1].is_new_tab_page());
        assert_eq!(creates(&r.activate_index(snap.active)), 0);
    }

    #[test]
    fn reopen_closed_at_picks_entry() {
        let mut m = model();
        let (keep, _) = m.open("https://keep/", OpenPosition::End, true);
        let mut ids = Vec::new();
        for i in 0..3 {
            ids.push(m.open(&format!("https://{i}/"), OpenPosition::End, true).0);
        }
        m.pin(ids[1]);
        for id in &ids {
            m.close(*id);
        }
        let list = m.closed_tabs();
        assert_eq!(list.iter().map(|c| c.url.as_str()).collect::<Vec<_>>(), ["https://2/", "https://1/", "https://0/"]);
        assert!(m.reopen_closed_at(3).is_none());
        let (id, c) = m.reopen_closed_at(1).unwrap();
        assert_eq!(creates(&c), 1);
        let t = m.tab(id).unwrap();
        assert_eq!(t.url, "https://1/");
        assert!(t.pinned);
        assert_eq!(m.tabs()[0].id, id, "pinned tab goes to the pinned group");
        assert_eq!(m.active_id(), Some(id));
        assert_eq!(m.closed_tabs().len(), 2);
        assert!(m.closed_tabs().iter().all(|c| c.url != "https://1/"));
        assert!(m.tab(keep).is_some());
        assert_eq!(m.reopen_closed().unwrap().0, m.active_id().unwrap());
        assert_eq!(m.closed_tabs().len(), 1);
    }

    // ---- internal pages ----

    fn loading_done(m: &mut TabModel, id: TabId, back: bool, fwd: bool) {
        let v = m.tab(id).unwrap().view.unwrap();
        m.apply_event(&EngineEvent::LoadingStateChanged { id: v, loading: false, can_go_back: back, can_go_forward: fwd });
    }
    fn cmd_kinds(c: &[EngineCommand]) -> Vec<&'static str> {
        c.iter()
            .map(|c| match c {
                EngineCommand::CreateView(_) => "create",
                EngineCommand::CloseView(_) => "close",
                EngineCommand::SetVisible { visible: true, .. } => "show",
                EngineCommand::SetVisible { visible: false, .. } => "hide",
                EngineCommand::GoBack(_) => "back",
                EngineCommand::GoForward(_) => "fwd",
                EngineCommand::Navigate { .. } => "navigate",
                EngineCommand::Focus(_) => "focus",
                EngineCommand::SetBounds { .. } => "bounds",
                _ => "other",
            })
            .collect()
    }

    #[test]
    fn internal_tab_has_no_view_and_restores_route() {
        let mut m = model();
        let (a, c) = m.open("unlisted://settings/privacy", OpenPosition::End, true);
        assert!(c.is_empty());
        let t = m.tab(a).unwrap();
        assert!(t.view.is_none() && t.is_internal());
        assert_eq!(t.url, "unlisted://settings/privacy");
        assert_eq!(t.title, "Settings");
        let snap = m.snapshot().unwrap();
        assert_eq!(snap.tabs[0].url, "unlisted://settings/privacy");
        let mut r = TabModel::restore(
            &snap,
            NativeWindow(1),
            PhysicalRect::default(),
            StorageContext::Profile("p".into()),
            Arc::new(AtomicU64::new(1)),
        );
        let c = r.activate_index(0);
        assert_eq!(creates(&c), 0);
        assert!(r.active().unwrap().is_internal());
    }

    #[test]
    fn find_kind_is_singleton_lookup() {
        let mut m = model();
        let (s, _) = m.open_route(Route::parse("unlisted://settings").unwrap(), OpenPosition::End, true);
        m.open("https://a/", OpenPosition::End, true);
        assert_eq!(m.find_kind(routes::RouteKind::Settings), Some(s));
        assert_eq!(m.find_kind(routes::RouteKind::History), None);
    }

    #[test]
    fn web_to_internal_parks_view_and_back_returns() {
        let mut m = model();
        let (a, _) = m.open("https://a/", OpenPosition::End, true);
        let v = m.tab(a).unwrap().view.unwrap();
        loading_done(&mut m, a, false, false);
        let c = m.navigate_route(a, Route::Settings(routes::SettingsSection::General));
        assert_eq!(cmd_kinds(&c), ["hide"]);
        let t = m.tab(a).unwrap();
        assert!(t.is_internal() && t.view == Some(v) && t.can_go_back && !t.can_go_forward);
        // Events of the parked view must not change what the tab shows.
        m.apply_event(&EngineEvent::AddressChanged { id: v, url: "https://a/x".into() });
        m.apply_event(&EngineEvent::TitleChanged { id: v, title: "A".into() });
        assert_eq!(m.tab(a).unwrap().url, "unlisted://settings");
        // Reload / stop / viewport never touch the hidden view.
        assert!(m.reload(false).is_empty() && m.stop().is_empty());
        assert!(m.set_viewport(PhysicalRect { x: 0, y: 0, width: 5, height: 5 }).is_empty());
        let c = m.go_back();
        assert_eq!(cmd_kinds(&c), ["bounds", "show", "focus"]);
        let t = m.tab(a).unwrap();
        assert!(!t.is_internal());
        assert_eq!(t.url, "https://a/x");
        assert_eq!(t.title, "A");
        assert!(t.can_go_forward);
        // Forward goes to the settings page again, hiding the view.
        let c = m.go_forward();
        assert_eq!(cmd_kinds(&c), ["hide"]);
        assert!(m.active().unwrap().is_internal());
    }

    #[test]
    fn internal_to_web_creates_view_and_back_returns_to_internal() {
        let mut m = model();
        let (a, _) = m.open_new_tab(true);
        assert!(!m.tab(a).unwrap().can_go_back);
        let c = m.navigate_active("https://b/");
        assert_eq!(cmd_kinds(&c), ["create", "focus"]);
        let t = m.tab(a).unwrap();
        assert!(!t.is_internal() && t.view.is_some() && t.can_go_back);
        loading_done(&mut m, a, false, false);
        assert!(m.tab(a).unwrap().can_go_back, "native entry before the page");
        let c = m.go_back();
        assert_eq!(cmd_kinds(&c), ["hide"]);
        let t = m.tab(a).unwrap();
        assert!(t.is_new_tab_page() && t.can_go_forward);
        let c = m.go_forward();
        assert_eq!(cmd_kinds(&c), ["bounds", "show", "focus"]);
        assert_eq!(m.tab(a).unwrap().url, "https://b/");
    }

    #[test]
    fn engine_history_goes_before_tab_entries() {
        let mut m = model();
        let (a, _) = m.open_new_tab(true);
        m.navigate_active("https://b/");
        loading_done(&mut m, a, true, false);
        assert_eq!(cmd_kinds(&m.go_back()), ["back"]);
        loading_done(&mut m, a, false, true);
        // Engine at its first page: the next Back leaves the web run.
        assert_eq!(cmd_kinds(&m.go_back()), ["hide"]);
        assert!(m.active().unwrap().is_new_tab_page());
        // Forward: the page again, then the engine's own forward entry.
        assert_eq!(cmd_kinds(&m.go_forward()), ["bounds", "show", "focus"]);
        assert_eq!(cmd_kinds(&m.go_forward()), ["fwd"]);
    }

    #[test]
    fn web_internal_web_stitches_with_snapshots() {
        let mut m = model();
        let (a, _) = m.open("https://one/", OpenPosition::End, true);
        let v1 = m.tab(a).unwrap().view.unwrap();
        loading_done(&mut m, a, false, false);
        m.navigate_route(a, Route::History);
        let c = m.navigate_active("https://two/");
        assert_eq!(cmd_kinds(&c), ["close", "create", "focus"]);
        assert!(matches!(c[0], EngineCommand::CloseView(v) if v == v1));
        loading_done(&mut m, a, false, false);
        assert_eq!(cmd_kinds(&m.go_back()), ["hide"]);
        assert_eq!(m.active().unwrap().url, "unlisted://history");
        let v2 = m.active().unwrap().view.unwrap();
        // "one" only has a snapshot: new view; the parked view of "two" is closed.
        let c = m.go_back();
        assert_eq!(cmd_kinds(&c), ["close", "create", "focus"]);
        assert!(matches!(c[0], EngineCommand::CloseView(v) if v == v2));
        assert_eq!(m.active().unwrap().url, "https://one/");
        assert_eq!(cmd_kinds(&m.go_forward()), ["hide"]);
        assert_eq!(cmd_kinds(&m.go_forward()), ["close", "create", "focus"]);
        assert_eq!(m.active().unwrap().url, "https://two/");
        assert_eq!(m.tabs().iter().filter(|t| t.view.is_some()).count(), 1);
    }

    #[test]
    fn internal_navigation_clears_forward_and_closes_orphan_view() {
        let mut m = model();
        let (a, _) = m.open("https://one/", OpenPosition::End, true);
        m.navigate_route(a, Route::History);
        assert_eq!(cmd_kinds(&m.go_back()), ["bounds", "show", "focus"]);
        // Forward holds the history page; a new web navigation drops it.
        loading_done(&mut m, a, false, false);
        let c = m.navigate_active("https://two/");
        assert_eq!(cmd_kinds(&c), ["navigate"]);
        assert!(!m.tab(a).unwrap().can_go_forward);
        // Web -> internal -> internal: still one parked view, kept for Back.
        m.navigate_route(a, Route::Downloads);
        let c = m.navigate_route(a, Route::Bookmarks);
        assert!(c.is_empty());
        assert_eq!(m.tabs().iter().filter(|t| t.view.is_some()).count(), 1);
        assert_eq!(cmd_kinds(&m.go_back()), [] as [&str; 0]);
        assert_eq!(m.active().unwrap().url, "unlisted://downloads");
    }

    #[test]
    fn new_internal_page_after_back_drops_parked_view_in_forward() {
        let mut m = model();
        let (a, _) = m.open("https://one/", OpenPosition::End, true);
        m.navigate_route(a, Route::History);
        m.navigate_route(a, Route::Downloads);
        m.go_back();
        m.go_back(); // web page again; forward = [history, downloads]
        m.navigate_route(a, Route::Bookmarks);
        // Web page is in the back stack, still parked.
        assert_eq!(m.tabs().iter().filter(|t| t.view.is_some()).count(), 1);
        m.go_back();
        assert!(!m.active().unwrap().is_internal());
    }

    #[test]
    fn web_content_cannot_claim_internal_addresses() {
        let mut m = model();
        let (a, _) = m.open("https://one/", OpenPosition::End, true);
        let v = m.tab(a).unwrap().view.unwrap();
        m.apply_event(&EngineEvent::AddressChanged { id: v, url: "unlisted://settings".into() });
        assert_eq!(m.tab(a).unwrap().url, "https://one/");
        assert!(!m.tab(a).unwrap().is_internal());
    }

    #[test]
    fn closing_a_parked_tab_closes_its_view_and_discard_demotes() {
        let mut m = model();
        let (a, _) = m.open("https://one/", OpenPosition::End, true);
        let v = m.tab(a).unwrap().view.unwrap();
        let (b, _) = m.open_new_tab(true);
        m.navigate_route(a, Route::History);
        assert!(m.can_discard(a));
        let c = m.discard(a);
        assert!(matches!(c[..], [EngineCommand::CloseView(x)] if x == v));
        assert!(m.tab(a).unwrap().view.is_none());
        m.activate(a);
        let c = m.go_back();
        assert_eq!(cmd_kinds(&c), ["create", "focus"]);
        let c = m.close(a);
        assert!(matches!(c[0], EngineCommand::CloseView(_)));
        let _ = b;
    }
}
