//! Command palette (Ctrl+K) and tab search (Ctrl+Shift+A): local fuzzy search only.
//! Everything it can do is a value of [`PaletteAction`]; no strings are ever executed.
//!
//! Spec A13: 560 wide, 44 px search field, 40 px rows, at most 440 px tall; groups Commands /
//! Open tabs / Bookmarks / History / Settings. Tab search is the same overlay at 520 wide with
//! the segments Open tabs and Recently closed.

use gpui::{
    App, Context, Entity, EventEmitter, Global, InteractiveElement, IntoElement, KeyBinding, ParentElement,
    Render, SharedString, StatefulInteractiveElement, Styled, Subscription, Window, WindowId, actions, canvas, div,
    prelude::*, px,
};
use veil_core::routes::{Route, SettingsSection};
use veil_core::settings::Layout;
use veil_core::tabs::TabId;
use veil_storage::StorageHandle;

use crate::fuzzy;
use veil_design::nero::palette as np;
use crate::shortcuts::Cmd;
use crate::text_input::{TextInput, TextInputEvent};
use crate::theme::{ThemeExt, hsla};

actions!(veil_palette, [PaletteUp, PaletteDown, PaletteSegmentNext, PaletteSegmentPrev, PaletteCloseTab]);

pub(crate) const KEY_CONTEXT: &str = "Palette";

/// Spec A13 metrics (logical px).
const INPUT_H: f32 = 44.0;
const ROW_H: f32 = 40.0;
const HEADER_H: f32 = 24.0;
const SEGMENT_H: f32 = 36.0;
const MAX_H: f32 = 440.0;
const LIST_PAD: f32 = 4.0;
/// Key hint bar under the list.
const FOOTER_H: f32 = 32.0;
const MAX_HISTORY: usize = 8;
const RECENT_KEEP: usize = 4;

/// The sizes the palette is drawn at: spec A13, or Nero's (prototype `#pal`).
#[derive(Clone, Copy)]
struct Metrics {
    input_h: f32,
    row_h: f32,
    header_h: f32,
    footer_h: f32,
    max_h: f32,
    pad: f32,
}

impl Metrics {
    fn of(nero: bool) -> Self {
        use veil_design::nero::palette as np;
        if nero {
            Metrics { input_h: np::INPUT_H, row_h: np::ROW_H, header_h: np::HEADER_H, footer_h: np::FOOTER_H, max_h: np::MAX_H, pad: np::LIST_PAD }
        } else {
            Metrics { input_h: INPUT_H, row_h: ROW_H, header_h: HEADER_H, footer_h: FOOTER_H, max_h: MAX_H, pad: LIST_PAD }
        }
    }
}

/// The palette's width for a window `viewport_w` wide (tab search is narrower).
pub(crate) fn width_for(viewport_w: f32, tab_search: bool, cx: &App) -> f32 {
    let max = if tab_search {
        520.0
    } else if veil_design::nero::is_nero(cx.theme()) {
        veil_design::nero::palette::WIDTH
    } else {
        560.0
    };
    (viewport_w - 32.0).clamp(280.0, max)
}

pub(crate) fn bind_keys(cx: &mut App) {
    let c = Some(KEY_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("up", PaletteUp, c),
        KeyBinding::new("down", PaletteDown, c),
        KeyBinding::new("shift-tab", PaletteUp, c),
        KeyBinding::new("tab", PaletteDown, c),
        KeyBinding::new("ctrl-tab", PaletteSegmentNext, c),
        KeyBinding::new("ctrl-shift-tab", PaletteSegmentPrev, c),
        KeyBinding::new("ctrl-w", PaletteCloseTab, c),
    ]);
}

/// A tab of some window, as listed in the palette.
#[derive(Clone, Debug)]
pub struct TabEntry {
    pub window: WindowId,
    pub tab: TabId,
    pub title: String,
    pub url: String,
    pub current: bool,
}

#[derive(Clone, Debug)]
pub enum PaletteAction {
    SwitchTab { window: WindowId, tab: TabId },
    OpenUrl(String),
    Run(Cmd),
    /// Reopen the n-th most recently closed tab (0 = latest).
    ReopenClosed(usize),
    /// Open a veil:// page (settings sections).
    OpenRoute(Route),
}

#[derive(Clone, Debug)]
pub enum PaletteEvent {
    Run(PaletteAction),
    /// Close one tab (tab search); the palette stays open and drops the row.
    CloseTab { window: WindowId, tab: TabId },
    Close,
    /// Painted bounds of the palette box (logical px), for engine occlusion.
    Bounds(gpui::Bounds<gpui::Pixels>),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PaletteMode {
    Commands,
    TabSearch,
}

/// What the active window can do right now; unavailable commands are not listed.
#[derive(Clone, Copy, Debug)]
pub struct Availability {
    pub has_tab: bool,
    /// The active tab shows a real web page (http/https).
    pub live_page: bool,
    pub can_reopen: bool,
    pub many_tabs: bool,
    pub layout: Layout,
    /// A split view is on screen (D-029).
    pub split: bool,
    /// The active tab shows its reader view (D-030).
    pub reader: bool,
    /// The active tab's page can be shown in reader view (a web page or a local file).
    pub reader_ok: bool,
}

impl Default for Availability {
    fn default() -> Self {
        Self { has_tab: true, live_page: true, can_reopen: true, many_tabs: true, layout: Layout::Horizontal, split: false, reader: false, reader_ok: true }
    }
}

/// Per-window palette configuration.
#[derive(Clone)]
pub struct PaletteOptions {
    pub mode: PaletteMode,
    /// Private window: no history, bookmarks or history commands; nothing is remembered.
    pub private: bool,
    /// Recently closed tabs (title, url), most recent first (at most 10).
    pub closed: Vec<(String, String)>,
    pub avail: Availability,
}

impl Default for PaletteOptions {
    fn default() -> Self {
        Self { mode: PaletteMode::Commands, private: false, closed: Vec::new(), avail: Availability::default() }
    }
}

/// Commands run from the palette this session, most recent first. In memory only.
#[derive(Default)]
struct RecentCommands(Vec<Cmd>);
impl Global for RecentCommands {}

/// The order of the declarations is the order of the groups on screen: open tabs that match come
/// before commands (audit R-01: "Task manager" must not sit above the open tab "Typography"),
/// then the commands, the bookmarks, the history, the settings pages and the web search last.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Hash)]
enum Group {
    Recent,
    Tabs,
    Commands,
    Closed,
    Bookmarks,
    History,
    Settings,
    Web,
}

impl Group {
    fn title(self) -> &'static str {
        match self {
            Group::Recent => "Recent",
            Group::Commands => "Commands",
            Group::Tabs => "Open tabs",
            Group::Closed => "Recently closed",
            Group::Bookmarks => "Bookmarks",
            Group::History => "History",
            Group::Settings => "Settings",
            Group::Web => "Web",
        }
    }
    fn limit(self) -> usize {
        match self {
            Group::Recent => RECENT_KEEP,
            Group::Commands => 8,
            Group::Tabs => 6,
            Group::Closed => 10,
            Group::Bookmarks => 5,
            Group::History => MAX_HISTORY,
            Group::Settings => 4,
            Group::Web => 1,
        }
    }
}

#[derive(Clone)]
enum RowAction {
    Emit(PaletteAction),
    /// Destructive: ask first.
    Confirm(Cmd),
    CancelConfirm,
}

struct Row {
    icon: &'static str,
    label: SharedString,
    context: SharedString,
    shortcut: SharedString,
    group: Group,
    action: RowAction,
    /// Tab rows in tab search carry an explicit close button.
    close: Option<(WindowId, TabId)>,
    /// A web address whose kept site icon the row shows instead of `icon` (tabs, bookmarks,
    /// history, recently closed).
    favicon: Option<String>,
}

impl Row {
    /// What Enter does on this row, in one word: Switch (to a tab), Open (a page, a bookmark, a
    /// history entry, a settings page), Run (a command), Search (the web), Reopen, Cancel.
    fn verb(&self) -> &'static str {
        match (&self.action, self.group) {
            (_, Group::Web) => "Search",
            (RowAction::Emit(PaletteAction::SwitchTab { .. }), _) => "Switch",
            (RowAction::Emit(PaletteAction::Run(_)) | RowAction::Confirm(_), _) => "Run",
            (RowAction::Emit(PaletteAction::ReopenClosed(_)), _) => "Reopen",
            (RowAction::Emit(PaletteAction::OpenUrl(_) | PaletteAction::OpenRoute(_)), _) => "Open",
            (RowAction::CancelConfirm, _) => "Cancel",
        }
    }
}

enum Line {
    Header(Group),
    Item(usize),
}

impl Line {
    fn height(&self, m: Metrics) -> f32 {
        match self {
            Line::Header(_) => m.header_h,
            Line::Item(_) => m.row_h,
        }
    }
}

struct CommandDef {
    label: String,
    keywords: &'static str,
    icon: &'static str,
    cmd: Cmd,
    destructive: bool,
    common: bool,
}

/// `spaces` are the names of the spaces in order: each one gets a "Go to space" command (not
/// only next and previous).
fn command_defs(private: bool, a: Availability, spaces: &[String]) -> Vec<CommandDef> {
    let mut v: Vec<CommandDef> = Vec::new();
    let mut c = |label: &str, keywords: &'static str, icon: &'static str, cmd: Cmd, ok: bool, common: bool| {
        if ok {
            v.push(CommandDef { label: label.to_owned(), keywords, icon, cmd, destructive: false, common });
        }
    };
    c("New tab", "open", "plus", Cmd::NewTab, true, true);
    c("New window", "open", "window", Cmd::NewWindow, true, false);
    c("New private window", "incognito", "private", Cmd::NewPrivateWindow, true, true);
    c("Close tab", "", "close", Cmd::CloseTab, a.has_tab, false);
    c("Reopen closed tab", "undo restore", "undo", Cmd::ReopenTab, a.can_reopen, true);
    c("Duplicate tab", "copy clone", "copy", Cmd::DuplicateTab, a.has_tab, false);
    c("Pin or unpin tab", "pinned", "pin", Cmd::TogglePin, a.has_tab, false);
    c("Reload", "refresh", "reload", Cmd::Reload, a.has_tab, false);
    c("Copy page link", "copy url address clipboard", "copy", Cmd::CopyUrl, a.has_tab, false);
    if a.reader {
        c("Close reader view", "reader article text original page", "reader", Cmd::ReaderMode, true, false);
    } else {
        c("Reader view", "reader article text read clean simplify", "reader", Cmd::ReaderMode, a.reader_ok, false);
    }
    if a.split {
        c("Close split view", "split view one page unsplit", "layout", Cmd::SplitView, true, false);
        c("Split view: swap panes", "split view exchange left right", "layout", Cmd::SplitSwap, true, false);
        c("Split view: side by side or stacked", "split view rotate vertical horizontal top bottom", "layout", Cmd::SplitRotate, true, false);
    } else {
        c("Split view", "side by side two tabs pages compare", "layout", Cmd::SplitView, a.has_tab, false);
    }
    c("Profiles", "profile switch open new add person account separate cookies work personal", "user", Cmd::ManageProfiles, true, false);
    if crate::browser_window::renaissance() {
        // The Renaissance shell: tabs always in the sidebar; the layouts move the address bar.
        let horizontal = a.layout == Layout::Horizontal;
        c("Compact sidebar", "toggle sidebar rail hide vertical tabs", "sidebar", Cmd::ToggleSidebar, !horizontal, false);
        c("Compact mode", "auto hide sidebar toolbar edge reveal", "fullscreen", Cmd::ToggleCompactMode, true, false);
        c("Focus mode", "hide sidebar toolbar distraction free fullscreen", "fullscreen", Cmd::ToggleFocusMode, true, false);
        c("Customize interface", "edit toolbar buttons arrange layout sidebar appearance presets", "sliders", Cmd::CustomizeInterface, true, false);
        let single = a.layout == Layout::Single;
        c("Layout: single toolbar", "view address bar sidebar toolbar", "layout", Cmd::SetLayout(Layout::Single), !single, false);
        c("Layout: sidebar and toolbar", "view address bar toolbar vertical tabs", "layout", Cmd::SetLayout(Layout::Vertical), a.layout != Layout::Vertical, false);
        c("Layout: horizontal tabs", "view tab strip top chrome", "layout", Cmd::SetLayout(Layout::Horizontal), !horizontal, false);
        c("Switch vertical / horizontal tabs", "layout toggle tabs top side strip sidebar", "layout", Cmd::ToggleLayout, true, false);
    } else {
        let layout = a.layout.classic();
        c("Toggle sidebar", "vertical tabs", "sidebar", Cmd::ToggleSidebar, layout == Layout::Vertical, false);
        c("Compact mode", "hide sidebar toolbar auto hide focus fullscreen", "fullscreen", Cmd::ToggleCompactMode, layout != Layout::Zen, false);
        c("Layout: horizontal tabs", "view", "layout", Cmd::SetLayout(Layout::Horizontal), layout != Layout::Horizontal, false);
        c("Layout: vertical tabs", "view sidebar", "layout", Cmd::SetLayout(Layout::Vertical), layout != Layout::Vertical, false);
        c("Layout: zen", "view minimal focus", "layout", Cmd::SetLayout(Layout::Zen), layout != Layout::Zen, false);
    }
    for (i, t) in veil_design::presets().iter().enumerate() {
        v.push(CommandDef {
            label: format!("Theme: {}", t.name),
            keywords: "appearance color",
            icon: "palette",
            cmd: Cmd::SetTheme(i),
            destructive: false,
            common: false,
        });
    }
    let mut c = |label: &str, keywords: &'static str, icon: &'static str, cmd: Cmd, ok: bool, common: bool| {
        if ok {
            v.push(CommandDef { label: label.to_owned(), keywords, icon, cmd, destructive: false, common });
        }
    };
    c("Open settings", "preferences options", "settings", Cmd::OpenSettings, true, true);
    c("History", "visited pages", "history", Cmd::OpenHistory, !private, true);
    c("Bookmarks", "favorites saved", "star", Cmd::OpenBookmarks, !private, true);
    c("Archive", "archived tabs old restore", "archive", Cmd::OpenArchive, !private, false);
    c("New space", "workspace create", "plus", Cmd::NewSpace, true, false);
    c("Next space", "workspace switch", "right", Cmd::NextSpace, true, false);
    c("Previous space", "workspace switch", "left", Cmd::PrevSpace, true, false);
    // Spaces beyond the ninth have no Alt+N chord but can still be reached here.
    for (i, name) in spaces.iter().enumerate() {
        c(&format!("Go to space: {name}"), "workspace switch space", "layout", Cmd::SelectSpace(i), spaces.len() > 1, false);
    }
    c("Downloads", "files", "download", Cmd::Downloads, true, false);
    c("Search open tabs", "tab search switch", "search", Cmd::TabSearch, true, false);
    c("Find in page", "search text", "search", Cmd::Find, a.live_page, true);
    c("Reset zoom", "100%", "zoom", Cmd::ZoomReset, a.live_page, false);
    c("Developer tools", "inspect devtools", "code", Cmd::DevTools, a.live_page, false);
    c("View page source", "html", "code", Cmd::ViewSource, a.live_page, false);
    c("Print", "pdf", "print", Cmd::Print, a.live_page, false);
    c("Bookmark this page", "star favorite", "star", Cmd::Bookmark, a.live_page && !private, false);
    c("Suspend inactive tabs", "memory discard free", "pause", Cmd::SuspendInactive, a.many_tabs, false);
    c("Clear browsing data\u{2026}", "delete privacy cookies cache", "trash", Cmd::ClearData, true, false);
    c("Task manager", "memory processes", "cpu", Cmd::TaskManager, true, false);
    if !private {
        v.push(CommandDef {
            label: "Clear browsing history".to_owned(),
            keywords: "delete privacy",
            icon: "trash",
            cmd: Cmd::ClearHistory,
            destructive: true,
            common: false,
        });
    }
    v
}

const SETTINGS_PAGES: [(SettingsSection, &str, &str); 10] = [
    (SettingsSection::General, "General", "startup homepage"),
    (SettingsSection::Appearance, "Appearance", "theme font size color"),
    (SettingsSection::Tabs, "Tabs", "layout sidebar placement"),
    (SettingsSection::Interface, "Toolbar & sidebar", "toolbar sidebar layout tabs auto-hide"),
    (SettingsSection::Privacy, "Privacy", "blocking trackers cookies"),
    (SettingsSection::Languages, "Languages", "translate translation language"),
    (SettingsSection::NewTab, "New Tab", "new tab page"),
    (SettingsSection::Motion, "Motion", "animation reduce"),
    (SettingsSection::Shortcuts, "Keyboard shortcuts", "keys chords"),
    (SettingsSection::About, "About", "version engine"),
];

/// Trailing shortcut text of a command, read from the live chord table.
fn shortcut_text(cmd: Cmd) -> String {
    let probe = match cmd {
        Cmd::SetLayout(_) | Cmd::SetTheme(_) => return String::new(),
        c => c,
    };
    let Some((chord, _)) = crate::shortcuts::table().into_iter().find(|(_, c)| *c == probe) else {
        return String::new();
    };
    let mut s = String::new();
    if chord.ctrl {
        s.push_str("Ctrl+");
    }
    if chord.shift {
        s.push_str("Shift+");
    }
    if chord.alt {
        s.push_str("Alt+");
    }
    match chord.key {
        0x09 => s.push_str("Tab"),
        0x25 => s.push_str("Left"),
        0x27 => s.push_str("Right"),
        0x1B => s.push_str("Esc"),
        0x2E => s.push_str("Del"),
        0x70..=0x87 => s.push_str(&format!("F{}", chord.key - 0x70 + 1)),
        0xBC => s.push(','),
        0xBB => s.push('+'),
        0xBD => s.push('-'),
        k @ (0x30..=0x39 | 0x41..=0x5A) => s.push(char::from_u32(k).unwrap_or('?')),
        _ => return String::new(),
    }
    s
}

pub struct CommandPalette {
    input: Entity<TextInput>,
    mode: PaletteMode,
    /// Tab search segment: false = Open tabs, true = Recently closed.
    closed_segment: bool,
    /// Bumped when the tab segment changes: replays the row cascade.
    list_gen: usize,
    avail: Availability,
    tabs: Vec<TabEntry>,
    storage: Option<StorageHandle>,
    history: Vec<(String, String)>,
    bookmarks: Vec<(String, String)>,
    generation: u64,
    rows: Vec<Row>,
    lines: Vec<Line>,
    selected: usize,
    /// First visible line.
    scroll: usize,
    closed: Vec<(String, String)>,
    private: bool,
    confirm: Option<Cmd>,
    needs_focus: bool,
    thread: veil_motion::Animated<f32>,
    width: f32,
    /// Drawn in Nero (the theme when it opened).
    nero: bool,
    _subscription: Subscription,
}

impl EventEmitter<PaletteEvent> for CommandPalette {}

impl CommandPalette {
    pub fn new(
        tabs: Vec<TabEntry>,
        storage: Option<StorageHandle>,
        options: PaletteOptions,
        width: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mode = options.mode;
        let nero = veil_design::nero::is_nero(cx.theme());
        let input = cx.new(|cx| {
            let mut i = TextInput::new(window, cx);
            i.set_chrome(false, cx);
            if nero {
                i.set_font_size(Some(veil_design::nero::palette::INPUT), cx);
            }
            i.set_placeholder(
                match mode {
                    PaletteMode::Commands => "Type a command or search tabs, bookmarks and history",
                    PaletteMode::TabSearch => "Search open tabs by title or site",
                },
                cx,
            );
            i
        });
        let sub = cx.subscribe_in(&input, window, Self::on_input_event);
        let mut this = Self {
            input,
            mode,
            closed_segment: false,
            list_gen: 0,
            avail: options.avail,
            tabs,
            storage,
            history: Vec::new(),
            bookmarks: Vec::new(),
            generation: 0,
            rows: Vec::new(),
            lines: Vec::new(),
            selected: 0,
            scroll: 0,
            closed: options.closed,
            private: options.private,
            confirm: None,
            needs_focus: true,
            thread: veil_motion::Animated::new(-1.0, std::time::Instant::now()),
            width,
            nero,
            _subscription: sub,
        };
        this.recompute(cx);
        if mode == PaletteMode::Commands {
            this.load_bookmarks(cx);
        }
        this
    }

    fn query(&self, cx: &App) -> String {
        self.input.read(cx).text().to_owned()
    }

    /// Bookmarks are searched locally: load the (small) tree once, folders breadth-limited.
    fn load_bookmarks(&mut self, cx: &mut Context<Self>) {
        let Some(storage) = self.storage.clone() else { return };
        cx.spawn(async move |this, cx| {
            let out = all_bookmarks(storage).await;
            let _ = this.update(cx, |this, cx| {
                this.bookmarks = out;
                this.recompute(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Drop a tab row after it was closed from tab search.
    pub fn remove_tab(&mut self, tab: TabId, cx: &mut Context<Self>) {
        self.tabs.retain(|t| t.tab != tab);
        let keep = self.selected;
        self.recompute(cx);
        self.selected = keep.min(self.rows.len().saturating_sub(1));
        self.ensure_visible();
        cx.notify();
    }

    fn match_score(q: &str, title: &str, url: &str) -> Option<i32> {
        let host = host_of(url);
        let best = |a: Option<i32>, b: Option<i32>| match (a, b) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, None) => a,
            (None, b) => b,
        };
        best(fuzzy::score(q, title), fuzzy::score(q, &host).map(|s| s - 2)).or_else(|| fuzzy::score(q, url).map(|s| s - 6))
    }

    fn recompute(&mut self, cx: &mut Context<Self>) {
        self.selected = 0;
        self.scroll = 0;
        let q = self.query(cx);
        let q = q.trim().to_owned();
        let mut scored: Vec<(Group, i32, Row)> = Vec::new();

        if let Some(cmd) = self.confirm {
            let label = defs_label(cmd);
            self.rows = vec![
                Row {
                    icon: "trash",
                    label: format!("Yes, {label}").into(),
                    context: "This cannot be undone".into(),
                    shortcut: "Enter".into(),
                    group: Group::Commands,
                    action: RowAction::Emit(PaletteAction::Run(cmd)),
                    close: None,
                    favicon: None,
                },
                Row {
                    icon: "close",
                    label: "Cancel".into(),
                    context: "".into(),
                    shortcut: "Esc".into(),
                    group: Group::Commands,
                    action: RowAction::CancelConfirm,
                    close: None,
                    favicon: None,
                },
            ];
            self.build_lines();
            return;
        }

        if self.mode == PaletteMode::TabSearch {
            if self.closed_segment {
                for (i, (title, url)) in self.closed.iter().enumerate() {
                    let shown = if title.is_empty() { url.as_str() } else { title.as_str() };
                    let s = if q.is_empty() { Some(100 - i as i32) } else { Self::match_score(&q, shown, url) };
                    if let Some(s) = s {
                        scored.push((
                            Group::Closed,
                            s,
                            Row {
                                icon: "undo",
                                label: shown.to_owned().into(),
                                context: host_of(url).into(),
                                shortcut: "".into(),
                                group: Group::Closed,
                                action: RowAction::Emit(PaletteAction::ReopenClosed(i)),
                                close: None,
                                favicon: Some(url.clone()),
                            },
                        ));
                    }
                }
            } else {
                self.push_tabs(&q, true, &mut scored);
            }
            self.finish(scored);
            return;
        }

        // Commands mode.
        let spaces: Vec<String> = cx.try_global::<crate::app::AppState>().map(|s| s.settings.spaces.iter().map(|sp| sp.name.clone()).collect()).unwrap_or_default();
        if q.is_empty() {
            let recent: Vec<Cmd> = cx.try_global::<RecentCommands>().map(|r| r.0.clone()).unwrap_or_default();
            let defs = command_defs(self.private, self.avail, &spaces);
            let mut order = 0;
            for cmd in recent.into_iter().filter(|_| !self.private) {
                if let Some(d) = defs.iter().find(|d| d.cmd == cmd) {
                    scored.push((Group::Recent, 1000 - order, self.command_row(d, Group::Recent)));
                    order += 1;
                }
            }
            let recent_cmds: Vec<Cmd> = scored.iter().filter_map(|(_, _, r)| match &r.action {
                RowAction::Emit(PaletteAction::Run(c)) | RowAction::Confirm(c) => Some(*c),
                _ => None,
            }).collect();
            for (i, d) in defs.iter().filter(|d| d.common && !recent_cmds.contains(&d.cmd)).enumerate() {
                scored.push((Group::Commands, 500 - i as i32, self.command_row(d, Group::Commands)));
            }
            self.finish(scored);
            return;
        }

        for (order, d) in command_defs(self.private, self.avail, &spaces).iter().enumerate() {
            if let Some(s) = fuzzy::score(&q, &format!("{} {}", d.label, d.keywords)) {
                scored.push((Group::Commands, s * 10 - order as i32 / 4, self.command_row(d, Group::Commands)));
            }
        }
        self.push_tabs(&q, false, &mut scored);
        for (title, url) in &self.bookmarks {
            let shown = if title.is_empty() { url.as_str() } else { title.as_str() };
            if let Some(s) = Self::match_score(&q, shown, url) {
                scored.push((
                    Group::Bookmarks,
                    s,
                    Row {
                        icon: "star",
                        label: shown.to_owned().into(),
                        context: host_of(url).into(),
                        shortcut: "".into(),
                        group: Group::Bookmarks,
                        action: RowAction::Emit(PaletteAction::OpenUrl(url.clone())),
                        close: None,
                        favicon: Some(url.clone()),
                    },
                ));
            }
        }
        for (i, (title, url)) in self.history.iter().enumerate() {
            if self.tabs.iter().any(|t| &t.url == url) {
                continue;
            }
            let shown = if title.is_empty() { url.as_str() } else { title.as_str() };
            scored.push((
                Group::History,
                1000 - i as i32,
                Row {
                    icon: "history",
                    label: shown.to_owned().into(),
                    context: host_of(url).into(),
                    shortcut: "".into(),
                    group: Group::History,
                    action: RowAction::Emit(PaletteAction::OpenUrl(url.clone())),
                    close: None,
                    favicon: Some(url.clone()),
                },
            ));
        }
        for (section, label, keywords) in SETTINGS_PAGES {
            if let Some(s) = fuzzy::score(&q, &format!("settings {label} {keywords}")) {
                scored.push((
                    Group::Settings,
                    s,
                    Row {
                        icon: "settings",
                        label: label.into(),
                        context: "Settings".into(),
                        shortcut: "".into(),
                        group: Group::Settings,
                        action: RowAction::Emit(PaletteAction::OpenRoute(Route::Settings(section))),
                        close: None,
                        favicon: None,
                    },
                ));
            }
        }
        // Last: search the web for what was typed (Enter on it opens the search in a new tab).
        if let Some(state) = cx.try_global::<crate::app::AppState>() {
            let url = state.settings.search_engine().search_url(&q);
            scored.push((
                Group::Web,
                0,
                Row {
                    icon: "search",
                    label: format!("Search the web for \u{201c}{q}\u{201d}").into(),
                    context: state.settings.search_engine().name.into(),
                    shortcut: "".into(),
                    group: Group::Web,
                    action: RowAction::Emit(PaletteAction::OpenUrl(url)),
                    close: None,
                    favicon: None,
                },
            ));
        }
        self.finish(scored);
    }

    fn command_row(&self, d: &CommandDef, group: Group) -> Row {
        Row {
            icon: d.icon,
            label: d.label.clone().into(),
            context: "".into(),
            shortcut: shortcut_text(d.cmd).into(),
            group,
            action: if d.destructive { RowAction::Confirm(d.cmd) } else { RowAction::Emit(PaletteAction::Run(d.cmd)) },
            close: None,
            favicon: None,
        }
    }

    fn push_tabs(&self, q: &str, closable: bool, out: &mut Vec<(Group, i32, Row)>) {
        for t in &self.tabs {
            let title = if t.title.is_empty() { t.url.as_str() } else { t.title.as_str() };
            let s = if q.is_empty() { Some(-1000) } else { Self::match_score(q, title, &t.url) };
            let Some(s) = s else { continue };
            out.push((
                Group::Tabs,
                s,
                Row {
                    icon: "tab",
                    label: title.to_owned().into(),
                    context: if t.current { "Current tab".into() } else { host_of(&t.url).into() },
                    shortcut: "".into(),
                    group: Group::Tabs,
                    action: RowAction::Emit(PaletteAction::SwitchTab { window: t.window, tab: t.tab }),
                    close: closable.then_some((t.window, t.tab)),
                    favicon: Some(t.url.clone()),
                },
            ));
        }
    }

    /// Order by group then score; cap each group (tab search keeps the natural tab order when
    /// the query is empty).
    fn finish(&mut self, mut scored: Vec<(Group, i32, Row)>) {
        let tab_search = self.mode == PaletteMode::TabSearch;
        // Stable sort: equal scores keep tab strip / insertion order.
        scored.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1)));
        let mut counts: std::collections::HashMap<Group, usize> = std::collections::HashMap::new();
        self.rows = scored
            .into_iter()
            .filter(|(g, _, _)| {
                if tab_search {
                    return true;
                }
                let n = counts.entry(*g).or_default();
                *n += 1;
                *n <= g.limit()
            })
            .map(|(_, _, r)| r)
            .collect();
        self.build_lines();
    }

    fn build_lines(&mut self) {
        self.lines.clear();
        let mut last = None;
        for (i, r) in self.rows.iter().enumerate() {
            // The tab-search segments and the confirm step already say what the rows are.
            let headerless = self.confirm.is_some() || self.mode == PaletteMode::TabSearch;
            if last != Some(r.group) && !headerless {
                self.lines.push(Line::Header(r.group));
            }
            last = Some(r.group);
            self.lines.push(Line::Item(i));
        }
    }

    fn metrics(&self) -> Metrics {
        Metrics::of(self.nero)
    }

    fn list_budget(&self) -> f32 {
        let m = self.metrics();
        let seg = if self.mode == PaletteMode::TabSearch { SEGMENT_H } else { 0.0 };
        m.max_h - m.input_h - 1.0 - seg - m.pad * 2.0 - m.footer_h - 1.0
    }

    fn item_line(&self, item: usize) -> Option<usize> {
        self.lines.iter().position(|l| matches!(l, Line::Item(i) if *i == item))
    }

    /// Scroll just enough to keep the selected row (and its group header) on screen.
    fn ensure_visible(&mut self) {
        let Some(line) = self.item_line(self.selected) else { return };
        let top = if line > 0 && matches!(self.lines[line - 1], Line::Header(_)) { line - 1 } else { line };
        if top < self.scroll {
            self.scroll = top;
            return;
        }
        let budget = self.list_budget();
        while self.scroll < line {
            let used: f32 = self.lines[self.scroll..=line].iter().map(|l| l.height(self.metrics())).sum();
            if used <= budget {
                break;
            }
            self.scroll += 1;
        }
    }

    fn visible_end(&self) -> usize {
        let budget = self.list_budget();
        let mut used = 0.0;
        let mut end = self.scroll;
        while let Some(l) = self.lines.get(end) {
            if used + l.height(self.metrics()) > budget {
                break;
            }
            used += l.height(self.metrics());
            end += 1;
        }
        // Never end on a group's header: its rows are below the fold.
        if end > self.scroll + 1 && end < self.lines.len() && matches!(self.lines[end - 1], Line::Header(_)) {
            end -= 1;
        }
        end
    }

    fn on_input_event(&mut self, _: &Entity<TextInput>, ev: &TextInputEvent, _: &mut Window, cx: &mut Context<Self>) {
        match ev {
            TextInputEvent::Changed(q) => {
                self.generation += 1;
                let generation = self.generation;
                self.history.clear();
                if self.mode == PaletteMode::Commands
                    && !self.private
                    && q.trim().chars().count() >= 2
                    && let Some(storage) = &self.storage
                {
                    let rx = storage.search_history(q.trim(), MAX_HISTORY);
                    cx.spawn(async move |this, cx| {
                        if let Ok(entries) = rx.recv().await {
                            let _ = this.update(cx, |this, cx| {
                                // Drop results for a query that is no longer current.
                                if this.generation == generation {
                                    this.history = entries.into_iter().map(|e| (e.title, e.url)).collect();
                                    this.recompute(cx);
                                    cx.notify();
                                }
                            });
                        }
                    })
                    .detach();
                }
                self.recompute(cx);
                cx.notify();
            }
            TextInputEvent::Submitted(_) => self.run_selected(cx),
            TextInputEvent::Cancelled => {
                if self.confirm.take().is_some() {
                    self.recompute(cx);
                    cx.notify();
                } else {
                    cx.emit(PaletteEvent::Close);
                }
            }
            _ => {}
        }
    }

    fn run_row(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(row) = self.rows.get(index) else { return };
        match row.action.clone() {
            RowAction::Confirm(cmd) => {
                self.confirm = Some(cmd);
                self.recompute(cx);
                cx.notify();
            }
            RowAction::CancelConfirm => {
                self.confirm = None;
                self.recompute(cx);
                cx.notify();
            }
            RowAction::Emit(action) => {
                if let (PaletteAction::Run(cmd), false) = (&action, self.private) {
                    let recent = &mut cx.default_global::<RecentCommands>().0;
                    recent.retain(|c| c != cmd);
                    recent.insert(0, *cmd);
                    recent.truncate(8);
                }
                cx.emit(PaletteEvent::Run(action));
            }
        }
    }

    fn run_selected(&mut self, cx: &mut Context<Self>) {
        self.run_row(self.selected, cx);
    }

    fn close_row_tab(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some((window, tab)) = self.rows.get(index).and_then(|r| r.close) {
            cx.emit(PaletteEvent::CloseTab { window, tab });
        }
    }

    fn set_segment(&mut self, closed: bool, cx: &mut Context<Self>) {
        if self.mode != PaletteMode::TabSearch || self.closed_segment == closed {
            return;
        }
        self.list_gen += 1;
        self.closed_segment = closed;
        self.recompute(cx);
        cx.notify();
    }

    fn move_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        let n = self.rows.len();
        if n == 0 {
            return;
        }
        self.selected = (self.selected as isize + delta).rem_euclid(n as isize) as usize;
        self.ensure_visible();
        cx.notify();
    }
}

/// Every bookmark (title, url) of the profile, folders walked breadth-limited (the tree is small).
/// The palette and the omnibox search this list locally.
pub(crate) async fn all_bookmarks(storage: StorageHandle) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let mut queue = vec![None];
    let mut visited = 0;
    while let Some(parent) = queue.pop() {
        visited += 1;
        if visited > 64 {
            break;
        }
        let Ok(list) = storage.list_bookmarks(parent).recv().await else { continue };
        for b in list {
            if b.is_folder {
                queue.push(Some(b.id));
            } else if let Some(url) = b.url {
                out.push((b.title, url));
            }
        }
    }
    out
}

fn defs_label(cmd: Cmd) -> &'static str {
    match cmd {
        Cmd::ClearHistory => "clear all browsing history",
        _ => "continue",
    }
}

fn host_of(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    rest.split(['/', '?', '#']).next().unwrap_or(rest).to_owned()
}

impl Render for CommandPalette {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.needs_focus {
            self.needs_focus = false;
            self.input.update(cx, |i, _| i.focus(window));
        }
        let theme = cx.theme().clone();
        let p = &theme.palette;
        let size = theme.typography.ui_font_size;
        let tokens = crate::theme::state_tokens(&theme);
        // Nero (prototype `#pal`): the popover's lift, hairlines, the selection as a white wash
        // with the accent bar, what Enter does in the accent on the selected row.
        let rt = crate::browser_window::RenaissanceTokens::from_theme(&theme).with_nero(&crate::app::settings(cx).nero);
        let nero = self.nero && rt.nero;
        let m = Metrics::of(nero);
        let (elevated, border, text, text2, text3, surface, accent) = if nero {
            (rt.pop, rt.line, rt.text, rt.muted, rt.hint, rt.over.opacity(np::SELECT_WASH), rt.accent)
        } else {
            (hsla(p.surface), hsla(p.border), hsla(p.text), hsla(p.text_secondary), hsla(p.text_muted), tokens.selected, hsla(p.accent))
        };
        let hover_bg = if nero { rt.hover } else { tokens.hover };
        let end = self.visible_end();
        let pal = crate::settings_window::settings::controls::Pal::new(&theme);
        let mono = crate::theme::font_family(&theme.typography.mono_font, true);
        // Rows cascade in when the palette opens or the tab segment changes; typing only
        // re-filters (no motion per keystroke).
        let mcfg = crate::motion::config(cx);
        let list_gen = self.list_gen;

        // VEIL Thread: the selection bar slides between rows.
        let cfg = crate::motion::config(cx);
        let now = std::time::Instant::now();
        let target: f32 = match self.item_line(self.selected) {
            Some(l) if l >= self.scroll => self.lines[self.scroll..l].iter().map(|l| l.height(self.metrics())).sum(),
            _ => 0.0,
        };
        if self.thread.target() < 0.0 || !cfg.features.thread {
            self.thread.snap(target, now);
        } else if self.thread.target() != target {
            self.thread.set_target(target, now, cfg.drive(veil_motion::Category::Thread));
        }
        let (thread_y, thread_done) = self.thread.sample(now);
        if !thread_done {
            window.request_animation_frame();
        }
        let thread_bar = (!self.rows.is_empty()).then(|| {
            if nero {
                // The bar at the selection's left edge, glowing (prototype `#psel::before`).
                let (w, h) = veil_design::nero::size::BAR_SIDE;
                div()
                    .absolute()
                    .left(px(np::LIST_INSET - 1.0))
                    .top(px(m.pad + thread_y + (m.row_h - h) / 2.0))
                    .w(px(w))
                    .h(px(h))
                    .rounded_full()
                    .bg(accent)
                    .shadow(rt.bar_glow())
            } else {
                div().absolute().left(px(4.)).top(px(LIST_PAD + thread_y + 10.0)).w(px(2.)).h(px(ROW_H - 20.0)).bg(accent)
            }
        });
        // Nero: the selection's wash slides with the bar, under the rows.
        let wash = (nero && !self.rows.is_empty()).then(|| {
            div()
                .absolute()
                .left(px(np::LIST_INSET))
                .right(px(np::LIST_INSET))
                .top(px(m.pad + thread_y))
                .h(px(m.row_h))
                .rounded(px(rt.r_ctl))
                .bg(surface)
        });

        let mut list = div()
            .relative()
            .flex()
            .flex_col()
            .py(px(m.pad))
            .px(px(if nero { np::LIST_INSET } else { LIST_PAD }))
            .max_h(px(self.list_budget() + m.pad * 2.0))
            .overflow_hidden()
            .children(wash);
        if self.rows.is_empty() {
            let msg = match (self.mode, self.closed_segment) {
                (PaletteMode::TabSearch, true) => "No recently closed tabs",
                (PaletteMode::TabSearch, false) => "No matching tabs",
                _ => "No results",
            };
            list = list.child(div().h(px(m.row_h)).px(px(if nero { np::ROW_INDENT - np::LIST_INSET } else { 8. })).flex().items_center().text_color(text3).child(msg));
        }
        for line in &self.lines[self.scroll.min(self.lines.len())..end.min(self.lines.len())] {
            match line {
                Line::Header(g) => {
                    let header = div().h(px(m.header_h)).flex().items_end().text_color(text3).child(g.title());
                    list = list.child(if nero {
                        header.px(px(np::ROW_INDENT - np::LIST_INSET)).pb(px(6.)).text_size(px(np::GROUP)).font_weight(gpui::FontWeight::MEDIUM)
                    } else {
                        header.px(px(8.)).pb(px(4.)).text_size(px(11.)).font_weight(gpui::FontWeight::SEMIBOLD)
                    });
                }
                Line::Item(i) => {
                    let i = *i;
                    let row = &self.rows[i];
                    let selected = i == self.selected;
                    let closable = row.close.is_some();
                    let el = div()
                        .id(("palette-row", i))
                        .group("palette-row")
                        .h(px(m.row_h))
                        .flex()
                        .items_center()
                        .cursor_pointer()
                        .text_color(if selected { text } else { text2 });
                    let mut el = if nero {
                        el.pl(px(np::ROW_INDENT)).pr(px(16.)).gap(px(12.)).rounded(px(rt.r_ctl)).text_size(px(np::TITLE))
                    } else {
                        el.px(px(8.)).gap(px(8.)).rounded(px(veil_design::radius::CONTROL)).text_size(px(size)).when(selected, |d| d.bg(surface))
                    };
                    if nero {
                        el = self.nero_row(el, i, text, text3, cx);
                        if !row.shortcut.is_empty() {
                            el = el.child(crate::settings_window::settings::fx::chord(&row.shortcut, mono.clone(), &pal));
                        }
                        if self.confirm.is_none() {
                            el = el.child(
                                div()
                                    .flex_none()
                                    .flex()
                                    .items_center()
                                    .gap(px(3.))
                                    .text_size(px(np::VERB))
                                    .text_color(accent)
                                    .opacity(if selected { 1.0 } else { 0.0 })
                                    .child(row.verb())
                                    .child(crate::assets::icon("right", 12., accent)),
                            );
                        }
                        if closable {
                            el = el.child(self.close_button(i, size, text, text3, hover_bg, cx));
                        }
                        let pos = self.lines[self.scroll.min(self.lines.len())..].iter().position(|l| matches!(l, Line::Item(x) if *x == i)).unwrap_or(0);
                        list = list.child(crate::settings_window::settings::fx::enter(el, ("palette-in", list_gen * 1000 + i), pos, 4., veil_motion::Category::Menu, &mcfg));
                        continue;
                    }
                    let mut el = el
                        // The pointer moves the single highlight (no second hover fill).
                        .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                            if *hovered && this.selected != i {
                                this.selected = i;
                                cx.notify();
                            }
                        }))
                        .on_click(cx.listener(move |this, _, _, cx| this.run_row(i, cx)))
                        .child(
                            div()
                                .w(px(16.))
                                .flex_none()
                                .flex()
                                .justify_center()
                                .child(match row.favicon.as_deref().and_then(|u| crate::favicons::get(cx, u)) {
                                    Some(img) => gpui::img(gpui::ImageSource::Render(img)).size(px(16.)).flex_none().into_any_element(),
                                    None => crate::assets::icon(row.icon, size + 1., text3).into_any_element(),
                                }),
                        )
                        .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().child(row.label.clone()));
                    if !row.context.is_empty() {
                        el = el.child(
                            div()
                                .flex_none()
                                .max_w(px(self.width * 0.3))
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .text_size(px(size - 1.))
                                .text_color(text3)
                                .child(row.context.clone()),
                        );
                    }
                    // What Enter does on the row (Switch, Open, Run, Search), accent when selected.
                    if self.confirm.is_none() {
                        el = el.child(div().flex_none().text_size(px(size - 1.)).text_color(if selected { accent } else { text3 }).child(row.verb()));
                    }
                    if !row.shortcut.is_empty() {
                        el = el.child(crate::settings_window::settings::fx::chord(&row.shortcut, mono.clone(), &pal));
                    }
                    if closable {
                        el = el.child(self.close_button(i, size, text, text3, hover_bg, cx));
                    }
                    let pos = self.lines[self.scroll.min(self.lines.len())..].iter().position(|l| matches!(l, Line::Item(x) if *x == i)).unwrap_or(0);
                    list = list.child(crate::settings_window::settings::fx::enter(
                        el,
                        ("palette-in", list_gen * 1000 + i),
                        pos,
                        4.,
                        veil_motion::Category::Menu,
                        &mcfg,
                    ));
                }
            }
        }
        let footer = {
            let hint = |keys: &[&str], label: &'static str| {
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(div().flex().gap(px(3.)).children(keys.iter().map(|k| crate::settings_window::settings::fx::kbd(k.to_string(), mono.clone(), &pal))))
                    .child(div().text_size(px(if nero { np::FOOT } else { 11. })).text_color(text3).child(label))
            };
            let bar = div().h(px(m.footer_h)).flex_none().flex().items_center().gap(px(16.)).border_t_1().border_color(border);
            if nero {
                // Esc sits in the search field (prototype).
                bar.px(px(18.)).child(hint(&["\u{2191}", "\u{2193}"], "move")).child(hint(&["Enter"], "open"))
            } else {
                bar.px(px(12.))
                    .child(hint(&["\u{2191}", "\u{2193}"], "Navigate"))
                    .child(hint(&["Enter"], "Open"))
                    .child(div().flex_1())
                    .child(hint(&["Esc"], "Close"))
            }
        };

        let weak = cx.entity().downgrade();
        let measure = canvas(
            move |bounds, _, cx| {
                let _ = weak.update(cx, |_, cx| cx.emit(PaletteEvent::Bounds(bounds)));
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full();

        let segments = (self.mode == PaletteMode::TabSearch).then(|| {
            let seg = |id: &'static str, label: &'static str, closed: bool, this: &Self, cx: &mut Context<Self>| {
                let on = this.closed_segment == closed;
                div()
                    .id(id)
                    .h(px(24.))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .rounded(px(veil_design::radius::CONTROL))
                    .cursor_pointer()
                    .text_size(px(size - 1.))
                    .text_color(if on { text } else { text3 })
                    .when(on, |d| d.bg(surface))
                    .hover(move |s| s.bg(hover_bg))
                    .on_click(cx.listener(move |this, _, _, cx| this.set_segment(closed, cx)))
                    .child(label)
            };
            div()
                .h(px(SEGMENT_H))
                .px(px(8.))
                .flex()
                .items_center()
                .gap(px(4.))
                .border_b_1()
                .border_color(border)
                .child(seg("tabsearch-open", "Open tabs", false, self, cx))
                .child(seg("tabsearch-closed", "Recently closed", true, self, cx))
        });

        div()
            .relative()
            .key_context(KEY_CONTEXT)
            .on_action(cx.listener(|this, _: &PaletteUp, _, cx| this.move_selection(-1, cx)))
            .on_action(cx.listener(|this, _: &PaletteDown, _, cx| this.move_selection(1, cx)))
            .on_action(cx.listener(|this, _: &PaletteSegmentNext, _, cx| {
                let closed = !this.closed_segment;
                this.set_segment(closed, cx);
            }))
            .on_action(cx.listener(|this, _: &PaletteSegmentPrev, _, cx| {
                let closed = !this.closed_segment;
                this.set_segment(closed, cx);
            }))
            .on_action(cx.listener(|this, _: &PaletteCloseTab, _, cx| {
                if this.mode == PaletteMode::TabSearch {
                    let i = this.selected;
                    this.close_row_tab(i, cx);
                } else {
                    cx.propagate();
                }
            }))
            .w(px(self.width))
            .max_h(px(m.max_h))
            .flex()
            .flex_col()
            .bg(elevated)
            .border_1()
            .overflow_hidden()
            .map(|d| {
                if nero {
                    // A popover (prototype `.pop`): hairline ring, top light, deep shadow.
                    d.border_color(rt.over.opacity(veil_design::nero::overlay::LINE)).rounded(px(rt.r_panel)).shadow(rt.pop_shadow())
                } else {
                    d.border_color(border).rounded(px(pal.r_dialog)).shadow(crate::settings_window::settings::fx::shadow(3, &pal))
                }
            })
            .child({
                let field = div().h(px(m.input_h)).flex().items_center().border_b_1().border_color(border);
                if nero {
                    field
                        .pl(px(18.))
                        .pr(px(14.))
                        .gap(px(12.))
                        .child(crate::assets::icon("search", 18., text3))
                        .child(div().flex_1().min_w_0().child(self.input.clone()))
                        .child(crate::settings_window::settings::fx::kbd("Esc".to_string(), mono.clone(), &pal))
                } else {
                    field
                        .px(px(14.))
                        .gap(px(10.))
                        .child(crate::assets::icon("search", 16., text3))
                        .child(div().flex_1().min_w_0().child(self.input.clone()))
                }
            })
            .children(segments)
            .child(list.children(thread_bar))
            .child(footer)
            .when(nero, |d| {
                d.child(div().absolute().top_0().left_0().right_0().bottom_0().rounded(px(rt.r_panel)).border_t_1().border_color(rt.over.opacity(0.09)))
            })
            .child(measure)
    }
}

impl CommandPalette {
    /// A Nero row's content: the pointer moves the selection, a click runs the row; the site
    /// icon (or the command's), the title in full white, the host or context after it.
    fn nero_row(&self, el: gpui::Stateful<gpui::Div>, i: usize, text: gpui::Hsla, text3: gpui::Hsla, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let row = &self.rows[i];
        let page = row.favicon.as_deref().filter(|u| u.starts_with("http") || u.starts_with("file:"));
        let icon = match (row.favicon.as_deref().and_then(|u| crate::favicons::get(cx, u)), page) {
            (Some(img), _) => gpui::img(gpui::ImageSource::Render(img)).size(px(np::FAVICON)).rounded(px(np::FAVICON_R)).flex_none().into_any_element(),
            // A page without a kept icon: its monogram, as in the sidebar (neutral unless the
            // coloured monograms are on).
            (None, Some(url)) => {
                let domain = crate::monogram::domain(url);
                let coloured = crate::app::settings(cx).appearance.signature.monograms;
                let tone = if coloured { crate::monogram::tone(if domain.is_empty() { &row.label } else { &domain }) } else { text.opacity(0.08) };
                div()
                    .size(px(np::FAVICON))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .bg(tone)
                    .text_size(px(veil_design::type_scale::XS))
                    .line_height(px(np::FAVICON))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(if coloured { gpui::white() } else { text3 })
                    .child(crate::monogram::letter(url, &row.label))
                    .into_any_element()
            }
            (None, None) => crate::assets::icon(row.icon, np::FAVICON + 1.0, text3).into_any_element(),
        };
        el.on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
            if *hovered && this.selected != i {
                this.selected = i;
                cx.notify();
            }
        }))
        .on_click(cx.listener(move |this, _, _, cx| this.run_row(i, cx)))
        .child(div().size(px(18.)).flex_none().flex().items_center().justify_center().child(icon))
        .child(div().flex_none().max_w(px(np::TITLE_MAX_W)).min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().text_color(text).child(row.label.clone()))
        .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().text_size(px(np::HOST)).text_color(text3).child(row.context.clone()))
    }

    /// The close button of a tab row (tab search).
    fn close_button(&self, i: usize, size: f32, text: gpui::Hsla, text3: gpui::Hsla, hover_bg: gpui::Hsla, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id(("palette-close", i))
            .flex_none()
            .w(px(24.))
            .h(px(24.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(veil_design::radius::CONTROL))
            .group("palette-close")
            .hover(move |s| s.bg(hover_bg))
            .tooltip(crate::tooltip::tooltip("Close tab"))
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.close_row_tab(i, cx);
            }))
            .child(crate::assets::icon("close", size, text3).group_hover("palette-close", move |s| s.text_color(text)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unavailable_commands_are_excluded() {
        let none = Availability { has_tab: false, live_page: false, can_reopen: false, many_tabs: false, layout: Layout::Horizontal, split: false, reader: false, reader_ok: false };
        let cmds: Vec<Cmd> = command_defs(false, none, &[]).iter().map(|d| d.cmd).collect();
        assert!(!cmds.contains(&Cmd::CloseTab) && !cmds.contains(&Cmd::ReopenTab));
        assert!(!cmds.contains(&Cmd::Find) && !cmds.contains(&Cmd::Bookmark) && !cmds.contains(&Cmd::SuspendInactive));
        if crate::browser_window::renaissance() {
            // The shell offers the layouts it draws, except the one that is on (here horizontal
            // tabs), and has no sidebar to compact then.
            assert!(!cmds.contains(&Cmd::SetLayout(Layout::Horizontal)) && !cmds.contains(&Cmd::SetLayout(Layout::Zen)));
            assert!(cmds.contains(&Cmd::SetLayout(Layout::Single)) && cmds.contains(&Cmd::SetLayout(Layout::Vertical)));
            assert!(!cmds.contains(&Cmd::ToggleSidebar));
        } else {
            assert!(!cmds.contains(&Cmd::SetLayout(Layout::Horizontal)));
            assert!(cmds.contains(&Cmd::SetLayout(Layout::Zen)));
        }
    }

    #[test]
    fn private_windows_have_no_history_or_bookmark_commands() {
        let cmds: Vec<Cmd> = command_defs(true, Availability::default(), &[]).iter().map(|d| d.cmd).collect();
        for c in [Cmd::OpenHistory, Cmd::OpenBookmarks, Cmd::Bookmark, Cmd::ClearHistory] {
            assert!(!cmds.contains(&c), "{c:?}");
        }
    }

    #[test]
    fn clear_history_is_destructive() {
        let d = command_defs(false, Availability::default(), &[]);
        assert!(d.iter().any(|d| d.cmd == Cmd::ClearHistory && d.destructive));
    }

    #[test]
    fn shortcut_text_reads_the_chord_table() {
        assert_eq!(shortcut_text(Cmd::NewTab), "Ctrl+T");
        assert_eq!(shortcut_text(Cmd::ReopenTab), "Ctrl+Shift+T");
        assert_eq!(shortcut_text(Cmd::SuspendInactive), "");
    }

    #[test]
    fn open_tabs_rank_before_commands() {
        // Audit R-01: a matching open tab ("Typography") comes before a command ("Task manager").
        let order = [Group::Recent, Group::Tabs, Group::Commands, Group::Closed, Group::Bookmarks, Group::History, Group::Settings, Group::Web];
        assert!(order.windows(2).all(|w| w[0] < w[1]));
        let mut rows = vec![(Group::Commands, 90), (Group::Tabs, 10), (Group::Web, 0), (Group::Bookmarks, 50)];
        rows.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1)));
        assert_eq!(rows.iter().map(|r| r.0).collect::<Vec<_>>(), vec![Group::Tabs, Group::Commands, Group::Bookmarks, Group::Web]);
    }

    #[test]
    fn every_space_has_a_go_to_command() {
        let names = vec!["Personal".to_string(), "Work".to_string(), "Play".to_string()];
        let defs = command_defs(false, Availability::default(), &names);
        for (i, n) in names.iter().enumerate() {
            assert!(defs.iter().any(|d| d.cmd == Cmd::SelectSpace(i) && d.label == format!("Go to space: {n}")));
        }
        // With a single space there is nowhere to go.
        let one = command_defs(false, Availability::default(), &names[..1]);
        assert!(!one.iter().any(|d| matches!(d.cmd, Cmd::SelectSpace(_))));
    }

    #[test]
    fn rows_say_what_enter_does() {
        let row = |group, action| Row { icon: "tab", label: "x".into(), context: "".into(), shortcut: "".into(), group, action, close: None, favicon: None };
        assert_eq!(row(Group::Commands, RowAction::Emit(PaletteAction::Run(Cmd::NewTab))).verb(), "Run");
        assert_eq!(row(Group::Commands, RowAction::Confirm(Cmd::ClearHistory)).verb(), "Run");
        assert_eq!(row(Group::Bookmarks, RowAction::Emit(PaletteAction::OpenUrl("https://a.b".into()))).verb(), "Open");
        assert_eq!(row(Group::History, RowAction::Emit(PaletteAction::OpenUrl("https://a.b".into()))).verb(), "Open");
        assert_eq!(row(Group::Web, RowAction::Emit(PaletteAction::OpenUrl("https://a.b/?q=x".into()))).verb(), "Search");
        assert_eq!(row(Group::Closed, RowAction::Emit(PaletteAction::ReopenClosed(0))).verb(), "Reopen");
    }

    #[test]
    fn match_score_searches_title_and_domain() {
        assert!(CommandPalette::match_score("exam", "Welcome", "https://example.com/a").is_some());
        assert!(CommandPalette::match_score("welc", "Welcome", "https://example.com/a").is_some());
        assert!(CommandPalette::match_score("zzzz", "Welcome", "https://example.com/a").is_none());
    }
}
