//! Library pages (History, Downloads, Bookmarks) as embedded internal pages (spec A7.2, A9.2-A9.4).
//!
//! Frame: header 56 (title, search, page actions), rail, content (max 960, flat rows).
//! The pages are separate files; this one holds the shared state, data loading, keyboard
//! handling and the frame.

mod archive;
mod bookmarks;
mod dl_page;
mod frame;
mod history;

use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use gpui::{
    App, ClipboardItem, Context, Entity, EventEmitter, FocusHandle, Focusable, InteractiveElement,
    IntoElement, KeyDownEvent, ParentElement, Pixels, Point, Render, SharedString, Styled,
    Subscription, Task, UniformListScrollHandle, Window, div, prelude::*, px,
};
use veil_engine::StorageContext;
use veil_storage::{ArchivedTab, Bookmark, HistoryEntry, StorageHandle};

use super::model::{
    ArchiveRow, HistoryFilter, HistoryRow, build_rows, filter_entries, offset_from_clock, step_archive_selection, step_selection,
};
use crate::app::AppState;
use crate::clear_data::{ClearDataEvent, ClearDataModal};
use crate::library_window::LibraryPage;
use crate::platform;
use crate::settings_window::settings::controls::{Act, note};
use crate::text_input::{TextInput, TextInputEvent};
use crate::theme::{ThemeExt, font_family};

const LIMIT: usize = 2000;
/// Search debounce (spec: at most 80 ms).
const DEBOUNCE: Duration = Duration::from_millis(80);
const UNAVAILABLE: &str = "History and bookmarks are unavailable: the profile store could not be opened.";
const PRIVATE_HISTORY: &str = "Private windows don't save history, so there is nothing to show here.";
const PRIVATE_ARCHIVE: &str = "Private windows don't archive tabs, so there is nothing to show here.";
const PRIVATE_BOOKMARKS: &str = "Bookmarks aren't available in private windows.";

pub(super) fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

/// Local UTC offset in minutes, derived from the local and UTC wall clocks now.
pub(super) fn local_offset_minutes() -> i32 {
    let (h, m, s) = platform::local_time();
    let local = i64::from(h * 3600 + m * 60 + s);
    let utc = (now_ms() / 1000).rem_euclid(86_400);
    offset_from_clock(local, utc)
}

pub(super) fn storage(cx: &App) -> Option<StorageHandle> {
    cx.global::<AppState>().storage.clone()
}

/// Emitted to the hosting browser tab.
#[allow(clippy::enum_variant_names)]
pub(crate) enum LibraryEvent {
    /// Open this address in the tab that shows the page.
    OpenUrl(String),
    /// Open this address in a new foreground tab (placement per `tabs.new_tab_placement`).
    OpenUrlNewTab(String),
    /// Same, but the page keeps the foreground (middle click).
    OpenUrlBackgroundTab(String),
}

impl EventEmitter<LibraryEvent> for LibraryView {}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum DlFilter {
    All,
    Active,
    Completed,
    Failed,
}

/// Question shown as a bar under the header before something destructive runs.
pub(super) enum Confirm {
    ClearDownloads,
    ClearArchive,
    DeleteFile(veil_engine::DownloadId, std::path::PathBuf, String),
    DeleteFolder(i64, String),
}

pub(super) struct MenuItem {
    pub label: SharedString,
    pub danger: bool,
    pub enabled: bool,
    /// Some(on) for a choice row: a check icon when on, an empty slot otherwise.
    pub checked: Option<bool>,
    pub act: Act,
}

pub(super) struct Menu {
    pub pos: Point<Pixels>,
    pub items: Vec<MenuItem>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Dialog {
    AddBookmark,
    NewFolder,
    /// Edit the bookmark or folder in `dlg_target`.
    Edit,
    /// Move `dlg_target` to the folder picked in `dlg_folder`.
    Move,
}

pub(crate) struct LibraryView {
    pub(super) page: LibraryPage,
    /// Hosted by a private window: no history, no bookmarks.
    pub(super) private: bool,
    pub(super) focus: FocusHandle,
    pub(super) search: Entity<TextInput>,
    pub(super) query: String,
    debounce: Option<Task<()>>,

    pub(super) menu: Option<Menu>,
    pub(super) confirm: Option<Confirm>,
    /// Inline error of the last file/folder action.
    pub(super) notice: Option<String>,
    pub(super) clear_modal: Option<(Entity<ClearDataModal>, Subscription)>,
    pub(super) dialog: Option<Dialog>,
    pub(super) dlg_focus: FocusHandle,
    pub(super) dlg_name: Entity<TextInput>,
    pub(super) dlg_url: Entity<TextInput>,
    pub(super) dlg_error: Option<&'static str>,
    /// Folder picked in the dialog (None = top level).
    pub(super) dlg_folder: Option<i64>,
    /// Item being edited / moved.
    pub(super) dlg_target: Option<Bookmark>,
    /// Viewport below 760 px: the rail is collapsed into a header button (spec A7.2).
    pub(super) narrow: bool,

    // history
    hist_gen: u64,
    /// Row entrance: generation and start of the last list build that animates (a reload
    /// after the user's own edit does not).
    pub(super) rows_anim: (u64, Option<std::time::Instant>),
    quiet_reload: bool,
    /// Rows playing their exit before the storage write that removes them.
    pub(super) leaving: HashMap<String, std::time::Instant>,
    pub(super) hist_entries: Vec<HistoryEntry>,
    pub(super) hist_filter: HistoryFilter,
    pub(super) rows: Vec<HistoryRow>,
    pub(super) hist_loaded: bool,
    pub(super) hist_failed: bool,
    pub(super) hist_cursor: Option<usize>,
    pub(super) selected: HashSet<String>,
    pub(super) anchor: Option<usize>,
    pub(super) hist_scroll: UniformListScrollHandle,

    // archive
    ar_gen: u64,
    pub(super) ar_entries: Vec<ArchivedTab>,
    pub(super) ar_rows: Vec<ArchiveRow>,
    pub(super) ar_loaded: bool,
    pub(super) ar_cursor: Option<usize>,
    pub(super) ar_scroll: UniformListScrollHandle,

    // downloads
    pub(super) dl_filter: DlFilter,
    /// Cached "file still exists" answers: id -> (exists, checked at).
    pub(super) exists: HashMap<u32, (bool, Instant)>,
    /// Keyboard / pointer cursor row (download id); its actions stay visible.
    pub(super) dl_cursor: Option<u32>,

    // bookmarks
    bm_gen: u64,
    /// Every bookmark and folder of the profile.
    pub(super) all_bm: Vec<Bookmark>,
    pub(super) cur: Option<i64>,
    pub(super) expanded: HashSet<i64>,
    pub(super) bm_loaded: bool,
    pub(super) bm_failed: bool,
    /// Rows currently shown: (item, folder path shown in search results).
    pub(super) bm_view: Vec<(Bookmark, Option<String>)>,
    pub(super) bm_sel: Option<usize>,
    pub(super) bm_scroll: UniformListScrollHandle,

    _subs: Vec<Subscription>,
}

impl LibraryView {
    pub fn new(page: LibraryPage, private: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let placeholder = match page {
            LibraryPage::History => "Search history",
            LibraryPage::Downloads => "Search downloads",
            LibraryPage::Bookmarks => "Search bookmarks",
            LibraryPage::Archive => "Search archived tabs",
        };
        let search = Self::input(window, cx, placeholder);
        let dlg_name = Self::input(window, cx, "Name");
        let dlg_url = Self::input(window, cx, "Address");
        let subs = vec![
            cx.subscribe_in(&search, window, |this, _, ev: &TextInputEvent, window, cx| match ev {
                TextInputEvent::Changed(t) => {
                    if this.query != *t {
                        this.query = t.clone();
                        this.on_query_changed(cx);
                    }
                }
                TextInputEvent::Submitted(_) => {
                    if this.page == LibraryPage::History && this.hist_cursor.is_none() {
                        this.hist_cursor = step_selection(&this.rows, None, true);
                    }
                    if this.page == LibraryPage::Archive && this.ar_cursor.is_none() {
                        this.ar_cursor = step_archive_selection(&this.ar_rows, None, true);
                    }
                    this.open_selected(window, cx);
                }
                TextInputEvent::Cancelled => this.clear_search(cx),
                _ => {}
            }),
            cx.subscribe_in(&dlg_name, window, |this, _, ev: &TextInputEvent, window, cx| match ev {
                TextInputEvent::Submitted(_) => this.submit_dialog(window, cx),
                TextInputEvent::Cancelled => this.close_dialog(window, cx),
                _ => {}
            }),
            cx.subscribe_in(&dlg_url, window, |this, _, ev: &TextInputEvent, window, cx| match ev {
                TextInputEvent::Submitted(_) => this.submit_dialog(window, cx),
                TextInputEvent::Cancelled => this.close_dialog(window, cx),
                _ => {}
            }),
        ];
        let mut this = Self {
            page,
            private,
            focus: cx.focus_handle(),
            search,
            query: String::new(),
            debounce: None,
            menu: None,
            confirm: None,
            notice: None,
            clear_modal: None,
            dialog: None,
            dlg_focus: cx.focus_handle(),
            dlg_name,
            dlg_url,
            dlg_error: None,
            dlg_folder: None,
            dlg_target: None,
            narrow: false,
            hist_gen: 0,
            hist_entries: Vec::new(),
            hist_filter: HistoryFilter::All,
            rows: Vec::new(),
            hist_loaded: false,
            hist_failed: false,
            hist_cursor: None,
            rows_anim: (0, None),
            quiet_reload: false,
            leaving: HashMap::new(),
            selected: HashSet::new(),
            anchor: None,
            hist_scroll: UniformListScrollHandle::new(),
            ar_gen: 0,
            ar_entries: Vec::new(),
            ar_rows: Vec::new(),
            ar_loaded: false,
            ar_cursor: None,
            ar_scroll: UniformListScrollHandle::new(),
            dl_filter: DlFilter::All,
            exists: HashMap::new(),
            dl_cursor: None,
            bm_gen: 0,
            all_bm: Vec::new(),
            cur: None,
            expanded: HashSet::new(),
            bm_loaded: false,
            bm_failed: false,
            bm_view: Vec::new(),
            bm_sel: None,
            bm_scroll: UniformListScrollHandle::new(),
            _subs: subs,
        };
        this.reload(cx);
        this.search.update(cx, |i, cx| i.set_chrome_height(34.0, cx));
        this
    }

    /// Refreshes the lists (Ctrl+R) without resetting search or scroll.
    pub(crate) fn reload(&mut self, cx: &mut Context<Self>) {
        match self.page {
            LibraryPage::History => self.reload_history(cx),
            LibraryPage::Bookmarks => self.reload_bookmarks(cx),
            LibraryPage::Downloads => cx.notify(),
            LibraryPage::Archive => self.reload_archive(cx),
        }
    }

    /// Ctrl+F focuses the page search.
    pub(crate) fn focus_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.private || self.page == LibraryPage::Downloads {
            self.search.update(cx, |i, cx| {
                i.focus(window);
                i.select_all_text(cx);
            });
        }
    }

    pub(super) fn input(window: &mut Window, cx: &mut Context<Self>, placeholder: &'static str) -> Entity<TextInput> {
        let input = cx.new(|cx| {
            let mut i = TextInput::new(window, cx);
            i.set_placeholder(placeholder, cx);
            i
        });
        let _ = input.focus_handle(cx).tab_stop(true);
        input
    }

    pub(super) fn act(cx: &Context<Self>, f: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static) -> Act {
        let this = cx.entity().downgrade();
        Rc::new(move |window, app| {
            this.update(app, |s, cx| f(s, window, cx)).ok();
        })
    }

    // ---- search -------------------------------------------------------------------

    fn on_query_changed(&mut self, cx: &mut Context<Self>) {
        self.menu = None;
        match self.page {
            LibraryPage::History => {
                self.debounce = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(DEBOUNCE).await;
                    this.update(cx, |this, cx| this.reload_history(cx)).ok();
                }));
            }
            LibraryPage::Archive => {
                self.debounce = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(DEBOUNCE).await;
                    this.update(cx, |this, cx| this.reload_archive(cx)).ok();
                }));
            }
            _ => {
                self.bm_sel = None;
                cx.notify();
            }
        }
    }

    fn clear_search(&mut self, cx: &mut Context<Self>) {
        self.search.update(cx, |i, cx| i.set_text("", cx));
        if !self.query.is_empty() {
            self.query.clear();
            self.debounce = None;
            self.on_query_changed(cx);
        }
    }

    // ---- data ---------------------------------------------------------------------

    /// Loads history (search is done by the store); results of superseded requests are dropped.
    pub(super) fn reload_history(&mut self, cx: &mut Context<Self>) {
        self.hist_gen += 1;
        let generation = self.hist_gen;
        let Some(store) = storage(cx).filter(|_| !self.private) else {
            return;
        };
        let q = self.query.trim().to_owned();
        let rx = if q.is_empty() { store.recent_history(LIMIT) } else { store.search_history(&q, LIMIT) };
        cx.spawn(async move |this, cx| {
            let result = rx.recv().await;
            this.update(cx, |this, cx| {
                if this.hist_gen != generation {
                    return;
                }
                match result {
                    Ok(list) => {
                        this.hist_entries = list;
                        this.hist_failed = false;
                    }
                    Err(_) => this.hist_failed = true,
                }
                this.hist_loaded = true;
                this.rebuild_history();
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Applies the rail filter to the loaded entries and rebuilds the rows.
    pub(super) fn rebuild_history(&mut self) {
        let (now, off) = (now_ms(), local_offset_minutes());
        let list = filter_entries(&self.hist_entries, self.hist_filter, now, off);
        self.rows = build_rows(&list, now, off);
        if !std::mem::take(&mut self.quiet_reload) {
            self.rows_anim = (self.rows_anim.0 + 1, Some(std::time::Instant::now()));
        }
        self.leaving.retain(|u, _| self.rows.iter().any(|r| r.url() == Some(u.as_str())));
        let present: HashSet<&str> = self.rows.iter().filter_map(|r| r.url()).collect();
        self.selected.retain(|u| present.contains(u.as_str()));
        self.hist_cursor = None;
        self.anchor = None;
    }

    /// Loads every bookmark and folder (breadth first).
    pub(super) fn reload_bookmarks(&mut self, cx: &mut Context<Self>) {
        self.bm_gen += 1;
        let generation = self.bm_gen;
        let Some(store) = storage(cx).filter(|_| !self.private) else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let mut all: Vec<Bookmark> = Vec::new();
            let mut queue: Vec<Option<i64>> = vec![None];
            let mut ok = true;
            while let Some(parent) = queue.pop() {
                match store.list_bookmarks(parent).recv().await {
                    Ok(list) => {
                        queue.extend(list.iter().filter(|b| b.is_folder).map(|b| Some(b.id)));
                        all.extend(list);
                    }
                    Err(_) => {
                        ok = false;
                        break;
                    }
                }
                if all.len() > 100_000 {
                    break;
                }
            }
            this.update(cx, |this, cx| {
                if this.bm_gen != generation {
                    return;
                }
                this.bm_failed = !ok;
                if ok {
                    this.all_bm = all;
                    // A deleted current folder falls back to the root.
                    if this.cur.is_some_and(|id| !this.all_bm.iter().any(|b| b.id == id)) {
                        this.cur = None;
                    }
                }
                this.bm_loaded = true;
                this.bm_sel = None;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Runs a fire-and-forget write, waits for it to be flushed, then reloads the page data.
    pub(super) fn write(&mut self, cx: &mut Context<Self>, op: impl FnOnce(&StorageHandle)) {
        let Some(store) = storage(cx) else { return };
        self.quiet_reload = true;
        op(&store);
        let rx = store.flush();
        cx.spawn(async move |this, cx| {
            let _ = rx.recv().await;
            this.update(cx, |this, cx| this.reload(cx)).ok();
        })
        .detach();
    }

    // ---- shared actions -------------------------------------------------------------

    pub(super) fn open_url(&self, url: &str, cx: &mut Context<Self>) {
        cx.emit(LibraryEvent::OpenUrl(url.to_owned()));
    }

    pub(super) fn open_url_new_tab(&self, url: &str, activate: bool, cx: &mut Context<Self>) {
        let url = url.to_owned();
        cx.emit(if activate { LibraryEvent::OpenUrlNewTab(url) } else { LibraryEvent::OpenUrlBackgroundTab(url) });
    }

    pub(super) fn copy(&self, text: &str, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text.to_owned()));
    }

    pub(super) fn open_menu(&mut self, pos: Point<Pixels>, items: Vec<MenuItem>, cx: &mut Context<Self>) {
        self.menu = Some(Menu { pos, items });
        cx.notify();
    }

    pub(super) fn close_menu(&mut self, cx: &mut Context<Self>) {
        if self.menu.take().is_some() {
            cx.notify();
        }
    }

    fn open_selected(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        match self.page {
            LibraryPage::History => {
                if let Some(url) = self.hist_cursor.and_then(|i| self.rows.get(i)).and_then(|r| r.url()).map(str::to_owned) {
                    self.open_url(&url, cx);
                }
            }
            LibraryPage::Bookmarks => {
                if let Some(b) = self.bm_sel.and_then(|i| self.bm_view.get(i)).map(|(b, _)| b.clone()) {
                    self.activate_bookmark(&b, cx);
                }
            }
            LibraryPage::Archive => {
                if let Some(ix) = self.ar_cursor {
                    self.restore_row(ix, true, cx);
                }
            }
            LibraryPage::Downloads => {
                let Some(it) = self.dl_cursor.and_then(|id| self.dl_shown(cx).into_iter().find(|i| i.id.0 == id)) else { return };
                let present = self.exists.get(&it.id.0).is_none_or(|(e, _)| *e);
                if it.state == veil_engine::DownloadState::Complete && present && !it.dangerous {
                    if !crate::downloads::open_file(&it.location) {
                        self.notice = Some("The file could not be opened.".into());
                    }
                    cx.notify();
                }
            }
        }
    }

    pub(super) fn show_clear_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.clear_modal.is_some() {
            return;
        }
        let storage = StorageContext::Profile(cx.global::<AppState>().profile.clone());
        let private = self.private;
        let modal = cx.new(|cx| ClearDataModal::new(storage, private, cx));
        let sub = cx.subscribe_in(&modal, window, |this, _, _: &ClearDataEvent, window, cx| {
            this.clear_modal = None;
            window.focus(&this.focus);
            // Whatever was cleared may be on this page.
            this.reload(cx);
            cx.notify();
        });
        self.clear_modal = Some((modal, sub));
        self.menu = None;
        cx.notify();
    }

    fn typing(&self, window: &Window, cx: &App) -> bool {
        self.search.read(cx).is_focused(window)
            || self.dlg_name.read(cx).is_focused(window)
            || self.dlg_url.read(cx).is_focused(window)
    }

    fn dismiss_transient(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.menu.is_some() {
            self.menu = None;
        } else if self.dialog.is_some() {
            self.close_dialog(window, cx);
        } else if self.confirm.is_some() {
            self.confirm = None;
        } else if self.notice.is_some() {
            self.notice = None;
        } else if !self.selected.is_empty() {
            self.selected.clear();
        } else if !self.query.is_empty() {
            self.clear_search(cx);
        } else {
            return false;
        }
        window.focus(&self.focus);
        cx.notify();
        true
    }

    fn move_cursor(&mut self, down: bool, cx: &mut Context<Self>) {
        match self.page {
            LibraryPage::History => {
                if let Some(i) = step_selection(&self.rows, self.hist_cursor, down) {
                    self.hist_cursor = Some(i);
                    self.hist_scroll.scroll_to_item(i, gpui::ScrollStrategy::Center);
                }
            }
            LibraryPage::Bookmarks => {
                if self.bm_view.is_empty() {
                    return;
                }
                let last = self.bm_view.len() - 1;
                let next = match (self.bm_sel, down) {
                    (None, true) => 0,
                    (None, false) => last,
                    (Some(i), true) => (i + 1).min(last),
                    (Some(i), false) => i.saturating_sub(1),
                };
                self.bm_sel = Some(next);
                self.bm_scroll.scroll_to_item(next, gpui::ScrollStrategy::Center);
            }
            LibraryPage::Archive => {
                if let Some(i) = step_archive_selection(&self.ar_rows, self.ar_cursor, down) {
                    self.ar_cursor = Some(i);
                    self.ar_scroll.scroll_to_item(i, gpui::ScrollStrategy::Center);
                }
            }
            LibraryPage::Downloads => {
                let ids: Vec<u32> = self.dl_shown(cx).iter().map(|i| i.id.0).collect();
                if ids.is_empty() {
                    return;
                }
                let at = self.dl_cursor.and_then(|c| ids.iter().position(|&i| i == c));
                let next = match (at, down) {
                    (None, true) => 0,
                    (None, false) => ids.len() - 1,
                    (Some(i), true) => (i + 1).min(ids.len() - 1),
                    (Some(i), false) => i.saturating_sub(1),
                };
                self.dl_cursor = Some(ids[next]);
            }
        }
        cx.notify();
    }

    fn on_capture_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let m = ev.keystroke.modifiers;
        match ev.keystroke.key.as_str() {
            "f" if m.control && !m.alt && !m.shift => {
                self.focus_search(window, cx);
                cx.stop_propagation();
            }
            "tab" if !m.control && !m.alt => {
                if m.shift {
                    window.focus_prev();
                } else {
                    window.focus_next();
                }
                // A dialog keeps focus inside itself.
                if self.dialog.is_some() && !self.dlg_focus.contains_focused(window, cx) {
                    if self.dialog == Some(Dialog::Move) {
                        window.focus(&self.dlg_focus);
                    } else {
                        self.dlg_name.read(cx).focus(window);
                    }
                }
                cx.stop_propagation();
            }
            key @ ("up" | "down")
                if matches!(self.dialog, Some(Dialog::Move | Dialog::AddBookmark))
                    && !m.control
                    && !m.alt
                    && !self.typing(window, cx) =>
            {
                self.step_picker(key == "down", cx);
                cx.stop_propagation();
            }
            "enter" if self.dialog == Some(Dialog::Move) && self.dlg_focus.is_focused(window) => {
                self.submit_dialog(window, cx);
                cx.stop_propagation();
            }
            "escape" if self.clear_modal.is_none() && self.dismiss_transient(window, cx) => cx.stop_propagation(),
            _ => {}
        }
    }

    fn on_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.clear_modal.is_some() || self.dialog.is_some() {
            return;
        }
        let typing = self.typing(window, cx);
        let m = ev.keystroke.modifiers;
        match ev.keystroke.key.as_str() {
            "down" => self.move_cursor(true, cx),
            "up" => self.move_cursor(false, cx),
            "enter" if !typing => self.open_selected(window, cx),
            "a" if m.control && !typing && self.page == LibraryPage::History => self.select_all_filtered(cx),
            "space" if !typing && self.page == LibraryPage::History => {
                if let Some(i) = self.hist_cursor {
                    self.toggle_row(i, false, cx);
                }
            }
            "delete" if !typing => match self.page {
                LibraryPage::History => {
                    if !self.selected.is_empty() {
                        self.delete_selected(cx);
                    } else if let Some(i) = self.hist_cursor {
                        self.remove_history_row(i, cx);
                    }
                }
                LibraryPage::Bookmarks => {
                    if let Some(i) = self.bm_sel {
                        self.remove_bookmark_row(i, cx);
                    }
                }
                LibraryPage::Archive => {
                    if let Some(i) = self.ar_cursor {
                        self.delete_archive_row(i, cx);
                    }
                }
                LibraryPage::Downloads => {}
            },
            "backspace" if !typing && self.page == LibraryPage::Bookmarks => self.go_up(cx),
            _ => return,
        }
        cx.stop_propagation();
    }
}

impl Focusable for LibraryView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for LibraryView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let p = crate::library_window::pal(&theme);
        let available = cx.global::<AppState>().storage.is_some();

        let blocked_page = match self.page {
            LibraryPage::Downloads => false,
            LibraryPage::History | LibraryPage::Bookmarks | LibraryPage::Archive => self.private || !available,
        };
        self.narrow = window.viewport_size().width < px(760.) && !blocked_page;
        frame::NARROW.with(|n| n.set(self.narrow));

        let mut root = div()
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .bg(p.surface)
            .text_color(p.text)
            .font_family(font_family(&theme.typography.ui_font, false))
            .text_size(px(p.size))
            .track_focus(&self.focus)
            .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| this.on_capture_key(ev, window, cx)))
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| this.on_key(ev, window, cx)))
            .child(self.header(&p, cx));

        let blocked = match self.page {
            LibraryPage::Downloads => None,
            LibraryPage::History if self.private => Some(PRIVATE_HISTORY),
            LibraryPage::Bookmarks if self.private => Some(PRIVATE_BOOKMARKS),
            LibraryPage::Archive if self.private => Some(PRIVATE_ARCHIVE),
            _ if !available => Some(UNAVAILABLE),
            _ => None,
        };
        if let Some(text) = blocked {
            root = root.child(div().p(px(24.)).child(note(text, &p)));
        } else {
            if let Some(bar) = self.banner(&p, cx) {
                root = root.child(bar);
            }
            let (rail, content) = match self.page {
                LibraryPage::History => (self.history_rail(&p, cx), self.history_content(&p, cx)),
                LibraryPage::Downloads => (self.downloads_rail(&p, cx), self.downloads_content(&p, cx)),
                LibraryPage::Bookmarks => (self.bookmarks_rail(&p, cx), self.bookmarks_content(&p, cx)),
                LibraryPage::Archive => (Self::rail_shell(&p, 0.), self.archive_content(&p, cx)),
            };
            let body = div().flex_1().min_h(px(0.)).flex();
            // The archive has no categories: no rail.
            let railless = self.narrow || self.page == LibraryPage::Archive;
            root = root.child(if railless { body.child(content) } else { body.child(rail).child(content) });
        }

        if let Some(menu) = self.menu.take() {
            let el = self.menu_overlay(&menu, &p, cx);
            self.menu = Some(menu);
            root = root.child(el);
        }
        if let Some(d) = self.dialog {
            root = root.child(self.dialog_overlay(d, &p, window, cx));
        }
        if let Some((modal, _)) = &self.clear_modal {
            root = root.child(div().absolute().top_0().left_0().size_full().child(modal.clone()));
        }
        root
    }
}
