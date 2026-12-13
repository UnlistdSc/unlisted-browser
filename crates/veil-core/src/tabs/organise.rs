//! Organisation of the tab model (D-022): spaces, Essentials, pinned folders, sleep and
//! archive selection. Pure: every clock is passed in, commands are returned.
//!
//! Layout of the flat `tabs` vec (kept consistent after every operation so the index-based
//! APIs keep working): Essentials first, then pinned tabs (in pinned-tree order), then the
//! other ("today") tabs. A space shows the Essentials plus its own tabs.

use super::*;
use crate::folders::{valid_folder_color, DropTarget, MoveError, PinnedNode, MAX_FOLDER_DEPTH, MAX_FOLDER_NAME};
use std::time::Duration;
use veil_storage::ArchivedTab;

/// A restored/created folder name: trimmed, no control characters, bounded.
fn clean_name(name: &str) -> String {
    name.trim().chars().filter(|c| !c.is_control()).take(MAX_FOLDER_NAME).collect()
}

/// Lower-cased host without scheme/port; exception entries are normalised the same way.
fn host_matches(url: &str, exception: &str) -> bool {
    let e = exception.trim().trim_start_matches("*.").trim_start_matches('.').trim_end_matches('.').to_ascii_lowercase();
    if e.is_empty() {
        return false;
    }
    let Ok(u) = Url::parse(url) else { return false };
    let Some(host) = u.host_str() else { return false };
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    host == e || host.ends_with(&format!(".{e}"))
}

impl TabModel {
    // ---- accessors ----

    /// Space shown by this window.
    pub fn active_space(&self) -> u32 {
        self.active_space
    }

    /// True when the tab is shown in the active space (own tab or Essentials).
    pub fn is_visible(&self, id: TabId) -> bool {
        self.tab(id).is_some_and(|t| t.essential || t.space == self.active_space)
    }

    /// Essentials tabs in display order.
    pub fn essentials(&self) -> Vec<TabId> {
        self.tabs.iter().filter(|t| t.essential).map(|t| t.id).collect()
    }

    /// Pinned and unpinned tabs of `space` (no Essentials), in flat order.
    pub fn tabs_in_space(&self, space: u32) -> Vec<TabId> {
        self.tabs.iter().filter(|t| !t.essential && t.space == space).map(|t| t.id).collect()
    }

    /// The "today" list of `space`: its unpinned tabs.
    pub fn today_tabs(&self, space: u32) -> Vec<TabId> {
        self.tabs.iter().filter(|t| !t.essential && !t.pinned && t.space == space).map(|t| t.id).collect()
    }

    pub fn folders(&self) -> &[Folder] {
        &self.folders
    }

    pub fn folder(&self, id: FolderId) -> Option<&Folder> {
        self.folders.iter().find(|f| f.id == id)
    }

    fn folder_mut(&mut self, id: FolderId) -> Option<&mut Folder> {
        self.folders.iter_mut().find(|f| f.id == id)
    }

    /// Nesting depth of a folder: 1 at root level.
    pub fn folder_depth(&self, id: FolderId) -> usize {
        let mut depth = 0;
        let mut cur = Some(id);
        while let Some(c) = cur {
            depth += 1;
            if depth > MAX_FOLDER_DEPTH + self.folders.len() {
                break; // corrupt cycle guard
            }
            cur = self.folder(c).and_then(|f| f.parent);
        }
        depth
    }

    /// 1 for a folder without sub-folders.
    fn folder_height(&self, id: FolderId) -> usize {
        1 + self.folders.iter().filter(|f| f.parent == Some(id)).map(|f| self.folder_height(f.id)).max().unwrap_or(0)
    }

    fn is_descendant(&self, folder: FolderId, ancestor: FolderId) -> bool {
        let mut cur = self.folder(folder).and_then(|f| f.parent);
        let mut guard = 0;
        while let Some(c) = cur {
            if c == ancestor {
                return true;
            }
            guard += 1;
            if guard > self.folders.len() {
                break;
            }
            cur = self.folder(c).and_then(|f| f.parent);
        }
        false
    }

    /// The pinned section of `space` as a tree (folders and pinned tabs in order).
    pub fn pinned_tree(&self, space: u32) -> Vec<PinnedNode> {
        self.build_tree(space, None, 0)
    }

    fn build_tree(&self, space: u32, parent: Option<FolderId>, depth: usize) -> Vec<PinnedNode> {
        if depth > MAX_FOLDER_DEPTH {
            return Vec::new();
        }
        self.sibling_items(space, parent)
            .into_iter()
            .map(|i| match i {
                DragItem::Tab(t) => PinnedNode::Tab(t),
                DragItem::Folder(f) => PinnedNode::Folder(f, self.build_tree(space, Some(f), depth + 1)),
            })
            .collect()
    }

    /// Items of the pinned order that are direct children of `(space, parent)`.
    fn sibling_items(&self, space: u32, parent: Option<FolderId>) -> Vec<DragItem> {
        self.pin_order
            .iter()
            .copied()
            .filter(|i| match i {
                DragItem::Tab(t) => self.tab(*t).is_some_and(|t| t.pinned && t.space == space && t.folder == parent),
                DragItem::Folder(f) => self.folder(*f).is_some_and(|f| f.space == space && f.parent == parent),
            })
            .collect()
    }

    // ---- flat order maintenance ----

    /// Re-establishes the flat order: Essentials, pinned (pinned-tree order), others.
    pub(super) fn resync_flat(&mut self) {
        let order: HashMap<TabId, usize> = self
            .pin_order
            .iter()
            .enumerate()
            .filter_map(|(i, it)| if let DragItem::Tab(t) = it { Some((*t, i)) } else { None })
            .collect();
        let (mut ess, mut pin, mut rest) = (Vec::new(), Vec::new(), Vec::new());
        for t in std::mem::take(&mut self.tabs) {
            match group_of(&t) {
                0 => ess.push(t),
                1 => pin.push(t),
                _ => rest.push(t),
            }
        }
        pin.sort_by_key(|t| order.get(&t.id).copied().unwrap_or(usize::MAX));
        self.tabs = ess;
        self.tabs.extend(pin);
        self.tabs.extend(rest);
    }

    /// After a flat-vec reorder of pinned tab `id`: move it in the pinned order right before
    /// the pinned tab that now follows it (or to the end).
    pub(super) fn sync_pin_order_from_flat(&mut self, id: TabId) {
        let Some(idx) = self.index_of(id) else { return };
        let next = self.tabs[idx + 1..].iter().find(|t| t.pinned).map(|t| DragItem::Tab(t.id));
        self.pin_order.retain(|i| *i != DragItem::Tab(id));
        let pos = next.and_then(|n| self.pin_order.iter().position(|i| *i == n)).unwrap_or(self.pin_order.len());
        self.pin_order.insert(pos, DragItem::Tab(id));
    }

    /// Inserts `item` (already absent from the order) as child `index` of `(space, parent)`.
    fn insert_pin(&mut self, item: DragItem, space: u32, parent: Option<FolderId>, index: usize) {
        let sibs = self.sibling_items(space, parent);
        let pos = match sibs.get(index) {
            Some(next) => self.pin_order.iter().position(|i| i == next),
            None => sibs.last().and_then(|l| self.pin_order.iter().position(|i| i == l)).map(|p| p + 1),
        }
        .unwrap_or(self.pin_order.len());
        self.pin_order.insert(pos, item);
    }

    /// Rebuilds `pin_order` so it holds exactly the pinned tabs and folders (restore).
    pub(super) fn normalize_pin_order(&mut self) {
        let mut seen = std::collections::HashSet::new();
        let tab_ok = |m: &Self, i: &DragItem| match i {
            DragItem::Tab(t) => m.tab(*t).is_some_and(|t| t.pinned),
            DragItem::Folder(f) => m.folder(*f).is_some(),
        };
        let mut order: Vec<DragItem> = std::mem::take(&mut self.pin_order);
        order.retain(|i| tab_ok(self, i) && seen.insert(*i));
        for t in self.tabs.iter().filter(|t| t.pinned) {
            if seen.insert(DragItem::Tab(t.id)) {
                order.push(DragItem::Tab(t.id));
            }
        }
        for f in &self.folders {
            if seen.insert(DragItem::Folder(f.id)) {
                order.push(DragItem::Folder(f.id));
            }
        }
        self.pin_order = order;
        self.resync_flat();
    }

    // ---- spaces ----

    /// Shows `space`: reselects its last active tab (else its most recently used tab); an
    /// empty space gets a new tab page. Returns the engine commands of the switch.
    pub fn set_active_space(&mut self, space: u32, now_ms: i64) -> Vec<EngineCommand> {
        if space == 0 || (space == self.active_space && self.active().is_some_and(|t| t.essential || t.space == space)) {
            return Vec::new();
        }
        self.active_space = space;
        let shown = |t: &Tab| t.essential || t.space == space;
        let remembered = self.space_last.get(&space).copied().filter(|id| self.tab(*id).is_some_and(shown));
        let target = remembered.or_else(|| {
            self.tabs.iter().filter(|t| !t.essential && t.space == space).max_by_key(|t| t.last_active_ms).map(|t| t.id)
        });
        match target {
            Some(id) => self.activate_at(id, now_ms),
            None => {
                let (id, cmds) = self.open_route(Route::NewTab, OpenPosition::End, true);
                if let Some(t) = self.tabs.iter_mut().find(|t| t.id == id) {
                    t.last_active_ms = now_ms;
                }
                cmds
            }
        }
    }

    /// Moves a tab into `space` (a pinned tab leaves its folder and becomes a root-level
    /// pinned tab of the new space, an unpinned tab goes to the end of its today list).
    /// An active tab drags the window's active space along. False for unknown/Essentials tabs.
    pub fn move_tab_to_space(&mut self, id: TabId, space: u32) -> bool {
        let Some(t) = self.tab(id) else { return false };
        if space == 0 || t.essential {
            return false;
        }
        let target = if t.pinned {
            DropTarget::Pinned { space, parent: None, index: usize::MAX }
        } else {
            DropTarget::Today { space, index: usize::MAX }
        };
        self.move_item(DragItem::Tab(id), target).is_ok()
    }

    /// Adds or removes a tab from the Essentials grid (off: first slot of today in the
    /// active space). Returns false for unknown tabs.
    pub fn set_essential(&mut self, id: TabId, on: bool) -> bool {
        let Some(t) = self.tab(id) else { return false };
        if t.essential == on {
            return true;
        }
        let target =
            if on { DropTarget::Essentials { index: usize::MAX } } else { DropTarget::Today { space: self.active_space, index: 0 } };
        self.move_item(DragItem::Tab(id), target).is_ok()
    }

    /// Deletes a space from the model. Its tabs and folders are NOT closed: they move to
    /// `fallback` (closing a user's tabs because a list entry vanished would lose data).
    /// Essentials are unaffected. The window switches to `fallback` when it showed `space`.
    pub fn remove_space(&mut self, space: u32, fallback: u32) {
        if space == fallback || fallback == 0 {
            return;
        }
        for t in self.tabs.iter_mut().filter(|t| !t.essential && t.space == space) {
            t.space = fallback;
        }
        for f in self.folders.iter_mut().filter(|f| f.space == space) {
            f.space = fallback;
        }
        if self.active_space == space {
            self.active_space = fallback;
        }
        if let Some(last) = self.space_last.remove(&space) {
            self.space_last.entry(fallback).or_insert(last);
        }
    }

    // ---- folders ----

    /// Creates a folder (appended last among its siblings). `None` when the parent is
    /// unknown, in another space, or the folder would exceed [`MAX_FOLDER_DEPTH`].
    pub fn create_folder(&mut self, space: u32, parent: Option<FolderId>, name: &str) -> Option<FolderId> {
        if space == 0 {
            return None;
        }
        if let Some(p) = parent {
            let pf = self.folder(p)?;
            if pf.space != space || self.folder_depth(p) + 1 > MAX_FOLDER_DEPTH {
                return None;
            }
        }
        let id = FolderId(self.next_folder);
        self.next_folder += 1;
        self.folders.push(Folder { id, space, parent, name: clean_name(name), icon: String::new(), color: String::new(), collapsed: false });
        self.pin_order.push(DragItem::Folder(id));
        Some(id)
    }

    pub fn rename_folder(&mut self, id: FolderId, name: &str) -> bool {
        let n = clean_name(name);
        self.folder_mut(id).map(|f| f.name = n).is_some()
    }

    /// Short glyph or emoji (at most 16 characters); empty = default icon.
    pub fn set_folder_icon(&mut self, id: FolderId, icon: &str) -> bool {
        let icon: String = icon.trim().chars().filter(|c| !c.is_control()).take(16).collect();
        self.folder_mut(id).map(|f| f.icon = icon).is_some()
    }

    /// `#RRGGBB` or empty; anything else is refused (false).
    pub fn set_folder_color(&mut self, id: FolderId, color: &str) -> bool {
        if !valid_folder_color(color) {
            return false;
        }
        let c = color.to_ascii_uppercase();
        self.folder_mut(id).map(|f| f.color = c).is_some()
    }

    pub fn set_folder_collapsed(&mut self, id: FolderId, collapsed: bool) -> bool {
        self.folder_mut(id).map(|f| f.collapsed = collapsed).is_some()
    }

    pub fn toggle_folder_collapsed(&mut self, id: FolderId) -> bool {
        self.folder_mut(id).map(|f| f.collapsed = !f.collapsed).is_some()
    }

    /// Deletes a folder, keeping its content: tabs and sub-folders take its place in the
    /// parent (same order).
    pub fn delete_folder(&mut self, id: FolderId) -> bool {
        let Some(parent) = self.folder(id).map(|f| f.parent) else { return false };
        let children: Vec<DragItem> = self
            .pin_order
            .iter()
            .copied()
            .filter(|i| match i {
                DragItem::Tab(t) => self.tab(*t).is_some_and(|t| t.folder == Some(id)),
                DragItem::Folder(f) => self.folder(*f).is_some_and(|f| f.parent == Some(id)),
            })
            .collect();
        for c in &children {
            match c {
                DragItem::Tab(t) => {
                    if let Some(t) = self.tabs.iter_mut().find(|x| x.id == *t) {
                        t.folder = parent;
                    }
                }
                DragItem::Folder(f) => {
                    if let Some(f) = self.folder_mut(*f) {
                        f.parent = parent;
                    }
                }
            }
        }
        let mut order = Vec::with_capacity(self.pin_order.len());
        for i in std::mem::take(&mut self.pin_order) {
            if i == DragItem::Folder(id) {
                order.extend(children.iter().copied());
            } else if !children.contains(&i) {
                order.push(i);
            }
        }
        self.pin_order = order;
        self.folders.retain(|f| f.id != id);
        self.resync_flat();
        true
    }

    // ---- drag and drop ----

    /// The one drag-and-drop move: reorder, pin/unpin, Essentials on/off, into/out of
    /// folders, between spaces. Validates first; on `Err` nothing changed.
    ///
    /// * Tabs go anywhere. Dropping into a folder pins the tab; dropping on Today unpins it;
    ///   Essentials clears pinned/folder. The tab takes the target space.
    /// * Folders only go into a pinned section (their tabs and sub-folders follow, also
    ///   into another space). A folder cannot enter itself or a descendant (`Cycle`), and
    ///   the deepest sub-folder may not exceed depth 5 (`TooDeep`).
    /// * A moved active tab keeps its view; the window's active space follows it.
    pub fn move_item(&mut self, item: DragItem, target: DropTarget) -> Result<(), MoveError> {
        match item {
            DragItem::Tab(id) => self.move_tab_item(id, target),
            DragItem::Folder(id) => self.move_folder_item(id, target),
        }
    }

    fn check_parent(&self, space: u32, parent: Option<FolderId>) -> Result<(), MoveError> {
        if space == 0 {
            return Err(MoveError::UnknownTarget);
        }
        match parent {
            Some(p) if self.folder(p).is_none_or(|f| f.space != space) => Err(MoveError::UnknownTarget),
            _ => Ok(()),
        }
    }

    fn move_folder_item(&mut self, id: FolderId, target: DropTarget) -> Result<(), MoveError> {
        if self.folder(id).is_none() {
            return Err(MoveError::UnknownItem);
        }
        let DropTarget::Pinned { space, parent, index } = target else { return Err(MoveError::FolderNotAllowedHere) };
        self.check_parent(space, parent)?;
        if let Some(p) = parent {
            if p == id || self.is_descendant(p, id) {
                return Err(MoveError::Cycle);
            }
            if self.folder_depth(p) + self.folder_height(id) > MAX_FOLDER_DEPTH {
                return Err(MoveError::TooDeep);
            }
        } else if self.folder_height(id) > MAX_FOLDER_DEPTH {
            return Err(MoveError::TooDeep);
        }
        // Everything inside moves along.
        let old_space = self.folder(id).map(|f| f.space).unwrap_or(space);
        let mut inside = vec![id];
        let mut i = 0;
        while i < inside.len() {
            let cur = inside[i];
            inside.extend(self.folders.iter().filter(|f| f.parent == Some(cur)).map(|f| f.id));
            i += 1;
        }
        if old_space != space {
            for f in self.folders.iter_mut().filter(|f| inside.contains(&f.id)) {
                f.space = space;
            }
            for t in self.tabs.iter_mut().filter(|t| t.folder.is_some_and(|f| inside.contains(&f))) {
                t.space = space;
            }
            if self.active_tab_in_folders(&inside) {
                self.active_space = space;
            }
        }
        if let Some(f) = self.folder_mut(id) {
            f.parent = parent;
        }
        self.pin_order.retain(|i| *i != DragItem::Folder(id));
        self.insert_pin(DragItem::Folder(id), space, parent, index);
        self.resync_flat();
        Ok(())
    }

    fn active_tab_in_folders(&self, folders: &[FolderId]) -> bool {
        self.active().is_some_and(|t| t.folder.is_some_and(|f| folders.contains(&f)))
    }

    fn move_tab_item(&mut self, id: TabId, target: DropTarget) -> Result<(), MoveError> {
        let Some(idx) = self.index_of(id) else { return Err(MoveError::UnknownItem) };
        if let DropTarget::Pinned { space, parent, .. } = target {
            self.check_parent(space, parent)?;
        }
        if matches!(target, DropTarget::Today { space: 0, .. }) {
            return Err(MoveError::UnknownTarget);
        }
        let mut tab = self.tabs.remove(idx);
        self.pin_order.retain(|i| *i != DragItem::Tab(id));
        let is_active = self.active == Some(id);
        match target {
            DropTarget::Essentials { index } => {
                tab.pinned = false;
                tab.essential = true;
                tab.folder = None;
                let at = self.clamp_index(index, 0, false);
                self.tabs.insert(at, tab);
            }
            DropTarget::Pinned { space, parent, index } => {
                tab.pinned = true;
                tab.essential = false;
                tab.folder = parent;
                tab.space = space;
                self.tabs.push(tab);
                self.insert_pin(DragItem::Tab(id), space, parent, index);
                self.resync_flat();
                if is_active {
                    self.active_space = space;
                }
            }
            DropTarget::Today { space, index } => {
                tab.pinned = false;
                tab.essential = false;
                tab.folder = None;
                tab.space = space;
                let today: Vec<usize> =
                    self.tabs.iter().enumerate().filter(|(_, t)| group_of(t) == 2 && t.space == space).map(|(i, _)| i).collect();
                let at = match today.get(index) {
                    Some(i) => *i,
                    None => today.last().map_or(self.tabs.len(), |l| l + 1),
                };
                self.tabs.insert(at, tab);
                if is_active {
                    self.active_space = space;
                }
            }
        }
        Ok(())
    }

    // ---- sleep and archive ----

    /// Background tabs to put to sleep (discard): idle for at least `after_min` minutes
    /// (0 = never). Never the active tab, tabs without a live background view (already
    /// discarded/unloaded/crashed/loading), tabs on an excepted host (subdomains included)
    /// and tabs for which `keep_awake` says so (sound, camera or microphone, typed text; D-039).
    pub fn sleep_candidates(
        &self,
        now_ms: i64,
        after_min: u16,
        exceptions: &[String],
        keep_awake: impl Fn(TabId) -> bool,
    ) -> Vec<TabId> {
        if after_min == 0 {
            return Vec::new();
        }
        let idle_ms = i64::from(after_min) * 60_000;
        self.tabs
            .iter()
            .filter(|t| {
                self.active != Some(t.id)
                    && t.view.is_some()
                    && t.lifecycle == Lifecycle::Background
                    && !t.loading
                    && now_ms.saturating_sub(t.last_active_ms) >= idle_ms
                    && !exceptions.iter().any(|e| host_matches(&t.url, e))
                    && !keep_awake(t.id)
            })
            .map(|t| t.id)
            .collect()
    }

    /// Tabs to archive: unpinned, non-Essentials, not active, idle for `after`. Always empty
    /// in a private window (private tabs are never archived).
    pub fn archive_candidates(&self, now_ms: i64, after: Duration) -> Vec<TabId> {
        if matches!(self.storage, StorageContext::Private(_)) {
            return Vec::new();
        }
        let idle_ms = i64::try_from(after.as_millis()).unwrap_or(i64::MAX);
        self.tabs
            .iter()
            .filter(|t| {
                !t.pinned
                    && !t.essential
                    && self.active != Some(t.id)
                    && t.last_active_ms > 0
                    && now_ms.saturating_sub(t.last_active_ms) >= idle_ms
            })
            .map(|t| t.id)
            .collect()
    }

    /// Closes `ids` without adding them to recently closed and returns what to store in the
    /// archive (blank new tab pages are closed but not archived). Refuses (skips) pinned,
    /// Essentials and the active tab, and does nothing at all in a private window.
    pub fn archive_tabs(&mut self, ids: &[TabId], now_ms: i64) -> (Vec<ArchivedTab>, Vec<EngineCommand>) {
        if matches!(self.storage, StorageContext::Private(_)) {
            return (Vec::new(), Vec::new());
        }
        let (mut archived, mut cmds) = (Vec::new(), Vec::new());
        for id in ids {
            let Some(t) = self.tab(*id) else { continue };
            if t.pinned || t.essential || self.active == Some(*id) {
                continue;
            }
            if !t.is_new_tab_page() && !t.url.is_empty() && t.url != "about:blank" {
                archived.push(ArchivedTab {
                    id: 0,
                    url: t.url.clone(),
                    title: t.title.clone(),
                    space: t.space,
                    archived_ms: now_ms,
                    last_active_ms: t.last_active_ms,
                });
            }
            cmds.extend(self.close_inner(*id, false));
        }
        (archived, cmds)
    }

    // ---- persistence helpers ----

    pub(super) fn snapshot_parts(&self) -> (Vec<FolderSnapshot>, Vec<PinnedItemSnapshot>) {
        let folders = self
            .folders
            .iter()
            .map(|f| FolderSnapshot {
                id: f.id.0,
                space: f.space,
                parent: f.parent.map(|p| p.0),
                name: f.name.clone(),
                icon: f.icon.clone(),
                color: f.color.clone(),
                collapsed: f.collapsed,
            })
            .collect();
        let order = self
            .pin_order
            .iter()
            .filter_map(|i| match i {
                DragItem::Tab(t) => self.index_of(*t).map(PinnedItemSnapshot::Tab),
                DragItem::Folder(f) => Some(PinnedItemSnapshot::Folder(f.0)),
            })
            .collect();
        (folders, order)
    }

    /// Loads folders from a snapshot, repairing anything inconsistent (unknown space ->
    /// `first_space`, dangling/cyclic/too deep parents -> root).
    pub(super) fn load_folders(&mut self, folders: &[FolderSnapshot], valid_space: &dyn Fn(u32) -> bool, first_space: u32) {
        for f in folders {
            if f.id == 0 || self.folder(FolderId(f.id)).is_some() {
                continue;
            }
            self.folders.push(Folder {
                id: FolderId(f.id),
                space: if valid_space(f.space) { f.space } else { first_space },
                parent: f.parent.map(FolderId),
                name: clean_name(&f.name),
                icon: f.icon.trim().chars().filter(|c| !c.is_control()).take(16).collect(),
                color: if valid_folder_color(&f.color) { f.color.to_ascii_uppercase() } else { String::new() },
                collapsed: f.collapsed,
            });
        }
        self.next_folder = self.folders.iter().map(|f| f.id.0).max().map_or(1, |m| m + 1);
        let ids: Vec<FolderId> = self.folders.iter().map(|f| f.id).collect();
        for id in ids {
            let Some(parent) = self.folder(id).and_then(|f| f.parent) else { continue };
            let ok = self.folder(parent).is_some_and(|p| p.space == self.folder(id).map_or(0, |f| f.space))
                && !self.is_descendant(parent, id)
                && parent != id
                && self.folder_depth(id) <= MAX_FOLDER_DEPTH;
            if let (false, Some(f)) = (ok, self.folder_mut(id)) {
                f.parent = None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU64;

    const DAY: i64 = 86_400_000;

    fn model_with(storage: StorageContext) -> TabModel {
        TabModel::new(NativeWindow(1), PhysicalRect { x: 0, y: 80, width: 800, height: 600 }, storage, Arc::new(AtomicU64::new(100)))
    }
    fn model() -> TabModel {
        model_with(StorageContext::Profile("default".into()))
    }
    /// Lazy (unloaded) tab in the active space.
    fn lazy(m: &mut TabModel, url: &str) -> TabId {
        m.open_lazy(url, "", false)
    }
    fn today(m: &TabModel, space: u32) -> Vec<TabId> {
        m.today_tabs(space)
    }
    fn tree_ids(nodes: &[PinnedNode]) -> Vec<String> {
        nodes
            .iter()
            .map(|n| match n {
                PinnedNode::Tab(t) => format!("t{}", t.0),
                PinnedNode::Folder(f, ch) => format!("f{}[{}]", f.0, tree_ids(ch).join(",")),
            })
            .collect()
    }
    fn assert_flat_consistent(m: &TabModel) {
        let groups: Vec<u8> = m.tabs().iter().map(group_of).collect();
        assert!(groups.windows(2).all(|w| w[0] <= w[1]), "flat order broken: {groups:?}");
        for t in m.tabs() {
            assert!(!(t.pinned && t.essential));
            assert!(t.folder.is_none() || t.pinned);
            assert_eq!(m.pin_order.contains(&DragItem::Tab(t.id)), t.pinned);
        }
        for f in m.folders() {
            assert_eq!(m.pin_order.iter().filter(|i| **i == DragItem::Folder(f.id)).count(), 1);
        }
    }

    #[test]
    fn open_puts_tab_in_active_space() {
        let mut m = model();
        let (a, _) = m.open("https://a/", OpenPosition::End, true);
        assert_eq!(m.tab(a).unwrap().space, 1);
        m.set_active_space(2, 1_000);
        let (b, _) = m.open("https://b/", OpenPosition::End, true);
        assert_eq!(m.tab(b).unwrap().space, 2);
        assert!(m.tab(b).unwrap().last_active_ms > 0);
    }

    #[test]
    fn space_switch_remembers_last_tab_and_opens_new_tab_page() {
        let mut m = model();
        let (a1, _) = m.open("https://a1/", OpenPosition::End, true);
        let (a2, _) = m.open("https://a2/", OpenPosition::End, true);
        m.activate(a1);
        // empty space 2: new tab page appears and becomes active
        let cmds = m.set_active_space(2, 5_000);
        assert_eq!(m.active_space(), 2);
        assert!(cmds.iter().any(|c| matches!(c, EngineCommand::SetVisible { visible: false, .. })));
        let n = m.active_id().unwrap();
        assert!(m.tab(n).unwrap().is_new_tab_page() && m.tab(n).unwrap().space == 2);
        assert_eq!(m.tab(n).unwrap().last_active_ms, 5_000);
        // back to space 1 reselects a1 (the last selected there), not a2
        m.set_active_space(1, 6_000);
        assert_eq!(m.active_id(), Some(a1));
        m.activate(a2);
        m.set_active_space(2, 7_000);
        assert_eq!(m.active_id(), Some(n));
        m.set_active_space(1, 8_000);
        assert_eq!(m.active_id(), Some(a2));
        // same space again: nothing to do; invalid id ignored
        assert!(m.set_active_space(1, 9_000).is_empty());
        assert!(m.set_active_space(0, 9_000).is_empty());
        assert_eq!(m.tabs_in_space(1), vec![a1, a2]);
    }

    #[test]
    fn activating_a_tab_of_another_space_switches_space_but_essentials_do_not() {
        let mut m = model();
        let (a, _) = m.open("https://a/", OpenPosition::End, true);
        m.set_active_space(2, 1);
        let (b, _) = m.open("https://b/", OpenPosition::End, true);
        assert!(m.set_essential(a, true));
        m.activate(a); // essential: visible in space 2, space unchanged
        assert_eq!(m.active_space(), 2);
        assert!(m.is_visible(a) && m.is_visible(b));
        // space 1's last selected tab is now an Essentials tab: it is reselected
        m.set_active_space(1, 2);
        assert_eq!((m.active_id(), m.active_space()), (Some(a), 1));
        // a space without own tabs gets a new tab page (Essentials do not count)
        m.set_active_space(3, 3);
        assert!(m.active().unwrap().is_new_tab_page() && m.active().unwrap().space == 3);
        m.activate(b);
        assert_eq!(m.active_space(), 2);
    }

    #[test]
    fn closing_active_prefers_a_tab_of_the_same_space() {
        let mut m = model();
        let (a, _) = m.open("https://a/", OpenPosition::End, true);
        m.set_active_space(2, 1);
        let (b1, _) = m.open("https://b1/", OpenPosition::End, true);
        let (b2, _) = m.open("https://b2/", OpenPosition::End, true);
        m.activate(b1);
        m.close(b1);
        assert_eq!(m.active_id(), Some(b2));
        let ntp = m.today_tabs(2)[0];
        m.close(b2);
        assert_eq!(m.active_id(), Some(ntp)); // left neighbour of the same space
        m.close(ntp);
        // nothing left in space 2: falls back to any tab
        assert_eq!(m.active_id(), Some(a));
        assert_eq!(m.active_space(), 1);
    }

    #[test]
    fn move_tab_to_space_and_remove_space() {
        let mut m = model();
        let (a, _) = m.open("https://a/", OpenPosition::End, true);
        let (b, _) = m.open("https://b/", OpenPosition::End, false);
        assert!(m.move_tab_to_space(b, 3));
        assert_eq!(m.tabs_in_space(3), vec![b]);
        assert_eq!(m.tabs_in_space(1), vec![a]);
        // moving the active tab drags the window along, view untouched
        assert!(m.move_tab_to_space(a, 3));
        assert_eq!(m.active_space(), 3);
        assert_eq!(m.tabs_in_space(3), vec![b, a]);
        // pinned tab in a folder: leaves the folder, stays pinned in the new space
        let f = m.create_folder(3, None, "F").unwrap();
        m.move_item(DragItem::Tab(b), DropTarget::Pinned { space: 3, parent: Some(f), index: 0 }).unwrap();
        assert!(m.move_tab_to_space(b, 4));
        let t = m.tab(b).unwrap();
        assert!(t.pinned && t.folder.is_none() && t.space == 4);
        assert_eq!(tree_ids(&m.pinned_tree(4)), vec![format!("t{}", b.0)]);
        // essentials cannot be moved; unknown tab/space 0 refused
        m.set_essential(a, true);
        assert!(!m.move_tab_to_space(a, 1));
        assert!(!m.move_tab_to_space(TabId(999), 1));
        assert!(!m.move_tab_to_space(b, 0));
        // remove space 4: its tabs move to the fallback
        m.remove_space(4, 3);
        assert_eq!(m.tab(b).unwrap().space, 3);
        m.set_active_space(4, 1);
        m.remove_space(4, 1);
        assert_eq!(m.active_space(), 1);
        m.remove_space(1, 1); // no-op
        assert_flat_consistent(&m);
    }

    #[test]
    fn essentials_toggle_and_order() {
        let mut m = model();
        let a = lazy(&mut m, "https://a/");
        let b = lazy(&mut m, "https://b/");
        let c = lazy(&mut m, "https://c/");
        assert!(m.set_essential(c, true));
        assert!(m.set_essential(a, true));
        assert_eq!(m.essentials(), vec![c, a]); // appended
        assert_eq!(m.tabs()[0].id, c);
        assert_eq!(m.tabs()[2].id, b);
        m.move_item(DragItem::Tab(a), DropTarget::Essentials { index: 0 }).unwrap();
        assert_eq!(m.essentials(), vec![a, c]);
        // essential: not in today, not pinned, not in any space list
        assert!(today(&m, 1) == vec![b] && m.tabs_in_space(1) == vec![b]);
        assert!(m.pinned_tree(1).is_empty());
        assert!(m.set_essential(a, false));
        assert_eq!(today(&m, 1)[0], a);
        assert!(!m.set_essential(TabId(77), true));
        assert_flat_consistent(&m);
    }

    #[test]
    fn pin_unpin_keep_working_with_essentials() {
        let mut m = model();
        let a = lazy(&mut m, "https://a/");
        let b = lazy(&mut m, "https://b/");
        let c = lazy(&mut m, "https://c/");
        m.set_essential(a, true);
        m.pin(c);
        assert_eq!(m.pinned_count(), 1);
        assert_eq!(m.tabs().iter().map(|t| t.id).collect::<Vec<_>>(), vec![a, c, b]);
        m.pin(a); // essential -> pinned
        assert!(m.tab(a).unwrap().pinned && !m.tab(a).unwrap().essential);
        m.unpin(c);
        assert_eq!(m.tabs().iter().map(|t| t.id).collect::<Vec<_>>(), vec![a, c, b]);
        m.unpin(a);
        assert_eq!(m.pinned_count(), 0);
        assert_flat_consistent(&m);
        // essential unpin -> normal tab
        m.set_essential(b, true);
        m.unpin(b);
        assert!(!m.tab(b).unwrap().essential);
        assert_flat_consistent(&m);
    }

    #[test]
    fn move_tab_reorders_pinned_tree() {
        let mut m = model();
        let a = lazy(&mut m, "https://a/");
        let b = lazy(&mut m, "https://b/");
        let c = lazy(&mut m, "https://c/");
        for t in [a, b, c] {
            m.pin(t);
        }
        m.move_tab(c, 0);
        assert_eq!(tree_ids(&m.pinned_tree(1)), vec![format!("t{}", c.0), format!("t{}", a.0), format!("t{}", b.0)]);
        m.move_tab(c, 99); // clamped inside the pinned group
        assert_eq!(m.tabs()[2].id, c);
        assert_flat_consistent(&m);
    }

    #[test]
    fn folder_crud() {
        let mut m = model();
        let a = lazy(&mut m, "https://a/");
        let b = lazy(&mut m, "https://b/");
        let f = m.create_folder(1, None, "  Work\u{7} ").unwrap();
        assert_eq!(m.folder(f).unwrap().name, "Work");
        assert!(m.rename_folder(f, "Projects"));
        assert!(m.set_folder_color(f, "#abcdef"));
        assert_eq!(m.folder(f).unwrap().color, "#ABCDEF");
        assert!(!m.set_folder_color(f, "red") && !m.set_folder_color(f, "#12345") && !m.set_folder_color(f, "#12345g"));
        assert!(m.set_folder_color(f, ""));
        assert!(m.set_folder_icon(f, "📁"));
        assert!(m.toggle_folder_collapsed(f) && m.folder(f).unwrap().collapsed);
        assert!(m.set_folder_collapsed(f, false));
        assert!(!m.rename_folder(FolderId(99), "x"));
        let sub = m.create_folder(1, Some(f), "Sub").unwrap();
        m.move_item(DragItem::Tab(a), DropTarget::Pinned { space: 1, parent: Some(f), index: 0 }).unwrap();
        m.move_item(DragItem::Tab(b), DropTarget::Pinned { space: 1, parent: Some(sub), index: 0 }).unwrap();
        assert_eq!(tree_ids(&m.pinned_tree(1)), vec![format!("f{}[t{},f{}[t{}]]", f.0, a.0, sub.0, b.0)]);
        // deleting keeps the tabs; they and the sub-folder take the folder's place
        assert!(m.delete_folder(f));
        assert_eq!(tree_ids(&m.pinned_tree(1)), vec![format!("t{}", a.0), format!("f{}[t{}]", sub.0, b.0)]);
        assert!(m.tab(a).unwrap().pinned && m.tab(a).unwrap().folder.is_none());
        assert!(!m.delete_folder(f));
        assert!(m.delete_folder(sub));
        assert_eq!(m.pinned_tree(1).len(), 2);
        assert!(m.folders().is_empty());
        // wrong parents
        assert!(m.create_folder(1, Some(FolderId(42)), "x").is_none());
        let g = m.create_folder(1, None, "g").unwrap();
        assert!(m.create_folder(2, Some(g), "x").is_none());
        assert!(m.create_folder(0, None, "x").is_none());
        assert_flat_consistent(&m);
    }

    #[test]
    fn move_item_matrix() {
        let mut m = model();
        let a = lazy(&mut m, "https://a/");
        let b = lazy(&mut m, "https://b/");
        let c = lazy(&mut m, "https://c/");
        let d = lazy(&mut m, "https://d/");
        // today -> pinned root (pin), with index
        m.move_item(DragItem::Tab(a), DropTarget::Pinned { space: 1, parent: None, index: 0 }).unwrap();
        m.move_item(DragItem::Tab(b), DropTarget::Pinned { space: 1, parent: None, index: 0 }).unwrap();
        assert_eq!(tree_ids(&m.pinned_tree(1)), vec![format!("t{}", b.0), format!("t{}", a.0)]);
        assert_eq!(m.tabs().iter().map(|t| t.id).collect::<Vec<_>>(), vec![b, a, c, d]);
        // reorder within pinned (index counted without the dragged item)
        m.move_item(DragItem::Tab(b), DropTarget::Pinned { space: 1, parent: None, index: 1 }).unwrap();
        assert_eq!(tree_ids(&m.pinned_tree(1)), vec![format!("t{}", a.0), format!("t{}", b.0)]);
        // pinned -> today (unpin) at index
        m.move_item(DragItem::Tab(a), DropTarget::Today { space: 1, index: 1 }).unwrap();
        assert!(!m.tab(a).unwrap().pinned);
        assert_eq!(today(&m, 1), vec![c, a, d]);
        // reorder in today to the end and front
        m.move_item(DragItem::Tab(c), DropTarget::Today { space: 1, index: 99 }).unwrap();
        assert_eq!(today(&m, 1), vec![a, d, c]);
        m.move_item(DragItem::Tab(c), DropTarget::Today { space: 1, index: 0 }).unwrap();
        assert_eq!(today(&m, 1), vec![c, a, d]);
        // today -> essentials, essentials -> pinned folder, folder -> essentials
        m.move_item(DragItem::Tab(d), DropTarget::Essentials { index: 0 }).unwrap();
        assert_eq!(m.essentials(), vec![d]);
        let f = m.create_folder(1, None, "F").unwrap();
        m.move_item(DragItem::Tab(d), DropTarget::Pinned { space: 1, parent: Some(f), index: 0 }).unwrap();
        assert!(m.essentials().is_empty() && m.tab(d).unwrap().folder == Some(f));
        m.move_item(DragItem::Tab(d), DropTarget::Essentials { index: 0 }).unwrap();
        assert!(m.tab(d).unwrap().folder.is_none() && m.tab(d).unwrap().essential);
        // folder reorder among tabs at root
        m.move_item(DragItem::Folder(f), DropTarget::Pinned { space: 1, parent: None, index: 0 }).unwrap();
        assert_eq!(tree_ids(&m.pinned_tree(1)), vec![format!("f{}[]", f.0), format!("t{}", b.0)]);
        // across spaces
        m.move_item(DragItem::Tab(b), DropTarget::Pinned { space: 2, parent: None, index: 0 }).unwrap();
        assert_eq!(m.tab(b).unwrap().space, 2);
        assert_eq!(m.pinned_tree(2).len(), 1);
        // refusals leave state intact
        let before = m.tabs().iter().map(|t| (t.id, t.space, t.pinned, t.folder)).collect::<Vec<_>>();
        assert_eq!(m.move_item(DragItem::Tab(TabId(99)), DropTarget::Essentials { index: 0 }), Err(MoveError::UnknownItem));
        assert_eq!(m.move_item(DragItem::Folder(FolderId(99)), DropTarget::Pinned { space: 1, parent: None, index: 0 }), Err(MoveError::UnknownItem));
        assert_eq!(
            m.move_item(DragItem::Tab(c), DropTarget::Pinned { space: 1, parent: Some(FolderId(99)), index: 0 }),
            Err(MoveError::UnknownTarget)
        );
        assert_eq!(
            m.move_item(DragItem::Tab(c), DropTarget::Pinned { space: 2, parent: Some(f), index: 0 }),
            Err(MoveError::UnknownTarget),
            "folder lives in space 1"
        );
        assert_eq!(m.move_item(DragItem::Folder(f), DropTarget::Essentials { index: 0 }), Err(MoveError::FolderNotAllowedHere));
        assert_eq!(m.move_item(DragItem::Folder(f), DropTarget::Today { space: 1, index: 0 }), Err(MoveError::FolderNotAllowedHere));
        assert_eq!(before, m.tabs().iter().map(|t| (t.id, t.space, t.pinned, t.folder)).collect::<Vec<_>>());
        assert_flat_consistent(&m);
    }

    #[test]
    fn move_item_refuses_cycles_and_depth() {
        let mut m = model();
        let f1 = m.create_folder(1, None, "1").unwrap();
        let f2 = m.create_folder(1, Some(f1), "2").unwrap();
        let f3 = m.create_folder(1, Some(f2), "3").unwrap();
        let f4 = m.create_folder(1, Some(f3), "4").unwrap();
        let f5 = m.create_folder(1, Some(f4), "5").unwrap();
        assert_eq!(m.folder_depth(f5), 5);
        assert!(m.create_folder(1, Some(f5), "6").is_none(), "depth 6 refused");
        // cycles
        let into = |p| DropTarget::Pinned { space: 1, parent: Some(p), index: 0 };
        assert_eq!(m.move_item(DragItem::Folder(f1), into(f1)), Err(MoveError::Cycle));
        assert_eq!(m.move_item(DragItem::Folder(f1), into(f3)), Err(MoveError::Cycle));
        assert_eq!(m.move_item(DragItem::Folder(f2), into(f5)), Err(MoveError::Cycle));
        // depth: a tab fits in the deepest folder, a folder with a sub-folder does not
        let t = lazy(&mut m, "https://t/");
        m.move_item(DragItem::Tab(t), into(f5)).unwrap();
        let g = m.create_folder(1, None, "g").unwrap();
        assert_eq!(m.move_item(DragItem::Folder(g), into(f5)), Err(MoveError::TooDeep));
        let h = m.create_folder(1, Some(g), "h").unwrap();
        assert_eq!(m.move_item(DragItem::Folder(g), into(f4)), Err(MoveError::TooDeep)); // g(h) under depth-4 -> 6
        assert_eq!(m.move_item(DragItem::Folder(h), into(f4)), Ok(())); // single folder at depth 5
        assert_eq!(m.folder_depth(h), 5);
        m.move_item(DragItem::Folder(g), into(f3)).unwrap(); // g alone at depth 4
        assert_eq!(m.folder_depth(g), 4);
        // moving a deep subtree to root and to another space moves everything along
        m.move_item(DragItem::Folder(f1), DropTarget::Pinned { space: 2, parent: None, index: 0 }).unwrap();
        assert!(m.folders().iter().filter(|f| f.id != g).all(|f| f.space == 2));
        assert_eq!(m.tab(t).unwrap().space, 2);
        assert_flat_consistent(&m);
    }

    #[test]
    fn moving_active_tab_keeps_it_active_and_follows_space() {
        let mut m = model();
        let (a, _) = m.open("https://a/", OpenPosition::End, true);
        m.move_item(DragItem::Tab(a), DropTarget::Today { space: 5, index: 0 }).unwrap();
        assert_eq!(m.active_id(), Some(a));
        assert_eq!(m.active_space(), 5);
        m.move_item(DragItem::Tab(a), DropTarget::Essentials { index: 0 }).unwrap();
        assert_eq!(m.active_space(), 5); // essentials: space unchanged
    }

    #[test]
    fn sleep_candidate_rules() {
        let mut m = model();
        let (a, _) = m.open("https://a.example/", OpenPosition::End, true);
        let (b, _) = m.open("https://b.example/", OpenPosition::End, false);
        let (c, _) = m.open("https://sub.keep.example/x", OpenPosition::End, false);
        let (d, _) = m.open("https://d.example/", OpenPosition::End, false);
        let (e, _) = m.open("https://e.example/", OpenPosition::End, false);
        let lazy_tab = lazy(&mut m, "https://lazy.example/");
        let pinned = m.open("https://pin.example/", OpenPosition::End, false).0;
        m.pin(pinned);
        for t in m.tabs.iter_mut() {
            t.last_active_ms = 1_000;
        }
        // loading tabs are not discardable: finish loading
        for id in [b, c, d, e, pinned] {
            let v = m.tab(id).unwrap().view.unwrap();
            m.apply_event(&EngineEvent::LoadingStateChanged { id: v, loading: false, can_go_back: false, can_go_forward: false });
        }
        let now = 1_000 + 31 * 60_000;
        let ex = vec!["keep.example".to_string()];
        let none = |_: TabId| false;
        let got = m.sleep_candidates(now, 30, &ex, |id| id == d);
        assert!(!got.contains(&a), "active");
        assert!(!got.contains(&c), "excepted subdomain");
        assert!(!got.contains(&d), "audible");
        assert!(!got.contains(&lazy_tab), "unloaded");
        assert_eq!(got, vec![pinned, b, e]);
        // not idle long enough / disabled
        assert!(m.sleep_candidates(1_000 + 29 * 60_000, 30, &ex, none).is_empty());
        assert!(m.sleep_candidates(now, 0, &ex, none).is_empty());
        // discarded tabs are not offered again
        m.discard(b);
        assert!(!m.sleep_candidates(now, 30, &ex, none).contains(&b));
        // exception matching is exact on label boundaries
        assert!(m.sleep_candidates(now, 30, &["eep.example".to_string()], none).contains(&c));
        assert!(!m.sleep_candidates(now, 30, &["*.Keep.Example.".to_string()], none).contains(&c));
    }

    #[test]
    fn archive_candidate_rules_and_archiving() {
        let mut m = model();
        let (a, _) = m.open("https://a/", OpenPosition::End, true); // active
        let (b, _) = m.open("https://b/", OpenPosition::End, false);
        let c = lazy(&mut m, "https://c/"); // never loaded
        let p = lazy(&mut m, "https://p/");
        m.pin(p);
        let e = lazy(&mut m, "https://e/");
        m.set_essential(e, true);
        let fresh = lazy(&mut m, "https://fresh/");
        let (ntp, _) = m.open_new_tab(false);
        for t in m.tabs.iter_mut() {
            t.last_active_ms = 1_000;
        }
        m.tabs.iter_mut().find(|t| t.id == fresh).unwrap().last_active_ms = 1_000 + 23 * 3_600_000;
        m.tabs.iter_mut().find(|t| t.id == b).unwrap().title = "B page".into();
        let now = 1_000 + 25 * 3_600_000;
        let day = Duration::from_secs(24 * 3600);
        assert_eq!(m.archive_candidates(now, day), vec![ntp, b, c]);
        assert!(m.archive_candidates(now, Duration::from_secs(30 * 24 * 3600)).is_empty());
        // unknown activity time (0) is never archived
        m.tabs.iter_mut().find(|t| t.id == c).unwrap().last_active_ms = 0;
        assert_eq!(m.archive_candidates(now, day), vec![ntp, b]);
        // archiving closes without recently-closed; skips protected tabs; blank pages are not stored
        let (arch, cmds) = m.archive_tabs(&[b, ntp, p, e, a, TabId(404)], now);
        assert_eq!(arch.len(), 1);
        assert_eq!((arch[0].url.as_str(), arch[0].title.as_str(), arch[0].space), ("https://b/", "B page", 1));
        assert_eq!((arch[0].archived_ms, arch[0].last_active_ms), (now, 1_000));
        assert!(cmds.iter().any(|c| matches!(c, EngineCommand::CloseView(_))));
        assert!(m.recently_closed().is_empty());
        assert!(m.tab(b).is_none() && m.tab(ntp).is_none());
        assert!(m.tab(p).is_some() && m.tab(e).is_some() && m.tab(a).is_some());
        assert_flat_consistent(&m);
    }

    #[test]
    fn private_windows_never_archive() {
        let mut m = model_with(StorageContext::Private(7));
        m.open("https://a/", OpenPosition::End, true);
        let (b, _) = m.open("https://b/", OpenPosition::End, false);
        for t in m.tabs.iter_mut() {
            t.last_active_ms = 1;
        }
        assert!(m.archive_candidates(i64::MAX / 2, Duration::from_secs(1)).is_empty());
        let (arch, cmds) = m.archive_tabs(&[b], i64::MAX / 2);
        assert!(arch.is_empty() && cmds.is_empty() && m.tab(b).is_some());
        assert!(m.snapshot().is_none());
    }

    #[test]
    fn leaving_a_tab_stamps_it_so_long_active_tabs_do_not_archive_at_once() {
        let mut m = model();
        let (a, _) = m.open("https://a/", OpenPosition::End, true);
        let (b, _) = m.open("https://b/", OpenPosition::End, false);
        m.tabs.iter_mut().for_each(|t| t.last_active_ms = 1);
        let now = 10 * DAY;
        m.activate_at(b, now);
        assert_eq!(m.tab(a).unwrap().last_active_ms, now);
        assert_eq!(m.tab(b).unwrap().last_active_ms, now);
        assert!(m.archive_candidates(now + 1000, Duration::from_secs(24 * 3600)).is_empty());
    }

    #[test]
    fn bulk_close_stays_in_the_space() {
        let mut m = model();
        let (a, _) = m.open("https://a/", OpenPosition::End, true);
        let (a2, _) = m.open("https://a2/", OpenPosition::End, false);
        m.set_active_space(2, 1);
        let (b, _) = m.open("https://b/", OpenPosition::End, true);
        let e = lazy(&mut m, "https://e/");
        m.set_essential(e, true);
        let ntp = m.today_tabs(2)[0]; // the new tab page that opened with space 2
        assert_eq!(m.bulk_close_targets(b, BulkClose::Others), vec![ntp]);
        m.set_active_space(1, 2);
        assert_eq!(m.bulk_close_targets(a, BulkClose::Others), vec![a2]);
    }

    #[test]
    fn snapshot_round_trip() {
        let mut m = model();
        let (a, _) = m.open("https://a/", OpenPosition::End, true);
        let b = lazy(&mut m, "https://b/");
        let c = lazy(&mut m, "https://c/");
        let d = lazy(&mut m, "https://d/");
        m.set_active_space(2, 5);
        let e = lazy(&mut m, "https://e/");
        m.set_active_space(1, 6);
        let f = m.create_folder(1, None, "Work").unwrap();
        let sub = m.create_folder(1, Some(f), "Sub").unwrap();
        m.set_folder_color(sub, "#336699");
        m.set_folder_collapsed(sub, true);
        m.move_item(DragItem::Tab(c), DropTarget::Pinned { space: 1, parent: Some(sub), index: 0 }).unwrap();
        m.move_item(DragItem::Tab(b), DropTarget::Pinned { space: 1, parent: Some(f), index: 0 }).unwrap();
        m.move_item(DragItem::Tab(d), DropTarget::Pinned { space: 1, parent: None, index: 0 }).unwrap();
        m.set_essential(e, true);
        m.tabs.iter_mut().find(|t| t.id == a).unwrap().last_active_ms = 12_345;
        let snap = m.snapshot().unwrap();
        assert_eq!(snap.active_space, 1);
        let mut store = veil_storage::ProfileStore::open_in_memory().unwrap();
        store.save_session(&veil_storage::SessionSnapshot::new(vec![snap.clone()])).unwrap();
        let back = store.load_session().unwrap().unwrap();
        let r = TabModel::restore_in_spaces(&back.windows[0], NativeWindow(2), m.viewport(), m.storage().clone(), Arc::new(AtomicU64::new(1)), &[1, 2], 99);
        // identical structure (ids are re-allocated in snapshot order = same here)
        let mut again = r.snapshot().unwrap();
        again.active = snap.active; // nothing is active until the caller activates
        assert_eq!(again, snap);
        fn urls(m: &TabModel, nodes: &[PinnedNode]) -> Vec<String> {
            nodes
                .iter()
                .map(|n| match n {
                    PinnedNode::Tab(t) => m.tab(*t).unwrap().url.clone(),
                    PinnedNode::Folder(f, ch) => format!("f{}[{}]", f.0, urls(m, ch).join(",")),
                })
                .collect()
        }
        assert_eq!(urls(&r, &r.pinned_tree(1)), urls(&m, &m.pinned_tree(1)));
        assert_eq!(r.folder(sub).unwrap().color, "#336699");
        assert!(r.folder(sub).unwrap().collapsed);
        assert_eq!(r.essentials().len(), 1);
        assert_eq!(r.tabs().iter().find(|t| t.url == "https://a/").unwrap().last_active_ms, 12_345);
        assert_eq!(r.active_space(), 1);
        assert_flat_consistent(&r);
        // new folders after a restore never reuse ids
        let mut r = r;
        let g = r.create_folder(1, None, "new").unwrap();
        assert!(g.0 > sub.0);
    }

    #[test]
    fn restore_v1_session_maps_pinned_to_essentials() {
        // What a v1 JSON session deserializes to (see veil-storage session tests): the new
        // fields are zero/empty, in particular `active_space == 0`.
        use veil_storage::{TabSnapshot as T, WindowSnapshot as W};
        let s = veil_storage::SessionSnapshot {
            version: 1,
            windows: vec![W {
                tabs: vec![
                    T { url: "https://p/".into(), title: "P".into(), pinned: true, ..Default::default() },
                    T { url: "https://n/".into(), title: "N".into(), ..Default::default() },
                ],
                active: 1,
                ..Default::default()
            }],
        };
        let mut r = TabModel::restore_in_spaces(
            &s.windows[0],
            NativeWindow(1),
            PhysicalRect { x: 0, y: 0, width: 10, height: 10 },
            StorageContext::Profile("default".into()),
            Arc::new(AtomicU64::new(1)),
            &[7, 8],
            5_000,
        );
        let p = &r.tabs()[0];
        assert!(p.essential && !p.pinned, "v1 pinned (shown as icon grid) become Essentials");
        let n = &r.tabs()[1];
        assert!(!n.essential && !n.pinned);
        assert_eq!((p.space, n.space), (7, 7), "everything lands in the first space");
        assert_eq!((p.last_active_ms, n.last_active_ms), (5_000, 5_000), "nothing archives on upgrade");
        assert_eq!(r.active_space(), 7);
        assert!(r.folders().is_empty());
        r.activate_index(s.windows[0].active);
        assert_eq!(r.active().unwrap().url, "https://n/");
        assert_flat_consistent(&r);
    }

    #[test]
    fn restore_repairs_inconsistent_v2_data() {
        use veil_storage::{FolderSnapshot as F, PinnedItemSnapshot as P, TabSnapshot as T, WindowSnapshot as W};
        let w = W {
            tabs: vec![
                T { url: "https://a/".into(), pinned: true, space: 9, folder: Some(1), last_active_ms: 3, ..Default::default() },
                T { url: "https://b/".into(), pinned: true, essential: true, space: 2, folder: Some(5), ..Default::default() },
                T { url: "https://c/".into(), pinned: false, space: 2, folder: Some(1), last_active_ms: 4, ..Default::default() },
            ],
            active: 0,
            active_space: 2,
            folders: vec![
                F { id: 1, space: 2, parent: Some(2), name: "x".into(), color: "bogus".into(), ..Default::default() },
                F { id: 2, space: 2, parent: Some(1), ..Default::default() }, // cycle with 1
                F { id: 3, space: 2, parent: Some(77), ..Default::default() }, // dangling
                F { id: 1, ..Default::default() }, // duplicate id
                F { id: 0, ..Default::default() },
            ],
            pinned_order: vec![P::Tab(9), P::Folder(404), P::Tab(0), P::Tab(0)],
        };
        let r = TabModel::restore_in_spaces(&w, NativeWindow(1), PhysicalRect { x: 0, y: 0, width: 1, height: 1 }, StorageContext::Profile("d".into()), Arc::new(AtomicU64::new(1)), &[2, 3], 50);
        assert_eq!(r.folders().len(), 3);
        assert!(r.folders().iter().all(|f| r.folder_depth(f.id) <= MAX_FOLDER_DEPTH));
        assert_eq!(r.folder(FolderId(1)).unwrap().color, "");
        assert!(r.folder(FolderId(3)).unwrap().parent.is_none());
        let a = r.tabs().iter().find(|t| t.url == "https://a/").unwrap();
        assert_eq!(a.space, 2, "unknown space -> first");
        assert!(a.pinned && a.folder == Some(FolderId(1)));
        let b = r.tabs().iter().find(|t| t.url == "https://b/").unwrap();
        assert!(b.essential && !b.pinned && b.folder.is_none(), "essential wins over pinned");
        let c = r.tabs().iter().find(|t| t.url == "https://c/").unwrap();
        assert!(c.folder.is_none(), "unpinned tab cannot be in a folder");
        assert_eq!(c.last_active_ms, 4);
        assert_eq!(b.last_active_ms, 50);
        assert_flat_consistent(&r);
    }
}
