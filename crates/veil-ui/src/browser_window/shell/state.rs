//! Per-window view state of the Renaissance shell (owned by the shell views).
//!
//! Layout state that only the shell reads lives here instead of on `BrowserWindow`, so shell
//! work does not touch the window controller.

use std::cell::Cell;
use std::rc::Rc;

use veil_core::interface::{Arrangement, Tool};

/// View state of one window's shell.
#[derive(Default)]
pub(crate) struct ShellState {
    /// Focus mode (Ctrl+Shift+F): sidebar and toolbar hidden, the page fills the window.
    pub focus_mode: bool,
    /// Single toolbar: the address bar is being edited in the floating command bar.
    pub command_open: bool,
    /// Sequence of back / forward presses (long-press timers compare against it).
    pub nav_seq: u64,
    /// This frame's tokens (for the drag ghost and indicator, which have no theme to ask).
    pub tokens: Option<super::tokens::Tokens>,
    /// Width of the toolbar's right cluster as last measured (the omnibox stays clear of it).
    pub right_w: Rc<Cell<f32>>,
    /// Width of the toolbar's left cluster (the arranged start tools) as last measured.
    pub left_w: Rc<Cell<f32>>,
    /// Horizontal tabs: width of the room the tab strip may use (tabs, scroll buttons and the new
    /// tab button), as last measured.
    pub strip_w: Rc<Cell<f32>>,
    /// Horizontal tabs: the (active tab, tab count) the strip last scrolled to, so the active tab
    /// is brought into view once per change and never fights the wheel.
    pub strip_revealed: Option<(Option<veil_core::tabs::TabId>, usize)>,
    /// Customize Interface editor (D-031), while it is open.
    pub customize: Option<Customize>,
    /// Keyboard focus of the editor panel (created when it first opens).
    pub customize_focus: Option<gpui::FocusHandle>,
    /// When the editor last opened: a page focus answer that arrives just after is the late
    /// echo of the menu or command bar that opened it, not a click into the page.
    pub customize_opened: Option<std::time::Instant>,
    /// Bounds of named editor elements, for the test hooks (written at paint, read by tests).
    #[cfg(feature = "ui-test-hooks")]
    pub probes: Rc<std::cell::RefCell<std::collections::HashMap<gpui::SharedString, gpui::Bounds<gpui::Pixels>>>>,
    /// Sidebar on the right: width the toolbar leaves free for the window controls floating over
    /// the sidebar. `None`: the controls sit in the toolbar.
    pub caption_gap: Option<f32>,
    /// Ink loading bar of the active tab.
    pub ink: Ink,
    /// The bar (Nero): the accent capsule that follows the active tab.
    pub bar: Rc<std::cell::RefCell<super::motion::BarState>>,
    /// The new tab page (Nero) of this window.
    pub ntp: NtpState,
    /// Side <-> top tabs while the deal plays (or has just played and the setting is on its way).
    pub deal: Option<Deal>,
    /// Where the sidebar drew its tabs, New tab row and space button last frame (padding boxes,
    /// written at prepaint): where the deal picks its cards up.
    pub deal_rects: Rc<std::cell::RefCell<std::collections::HashMap<DealKey, gpui::Bounds<gpui::Pixels>>>>,
    /// This frame's toolbar fade while the deal plays: (opacity, vertical offset).
    pub toolbar_fade: Option<(f32, f32)>,
}

/// The things the deal moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum DealKey {
    Tab(veil_core::tabs::TabId),
    NewTab,
    Space,
}

/// The deal (Nero signature 3): one reversible progress value, 0 = tabs in the sidebar,
/// 1 = tabs on top. Pressing again mid-way reverses it from where it is.
pub(crate) struct Deal {
    pub p: f32,
    /// +1 towards the top, -1 towards the sidebar.
    pub dir: f32,
    pub last: std::time::Instant,
    /// The sidebar's rectangles (border boxes, `[x, y, w, h]`), as last drawn.
    pub side: std::collections::HashMap<DealKey, [f32; 4]>,
    /// Reached an end: the layout setting is being written; the chrome shows that layout.
    pub done: Option<veil_core::settings::Layout>,
}

/// Per-window state of the new tab page: its entrance, the clock style change, the favourite
/// being edited.
#[derive(Default)]
pub(crate) struct NtpState {
    /// The tab whose page entrance plays (or played) and when it started; cleared when another
    /// kind of page shows, so coming back plays it again.
    pub entrance: Option<(veil_core::tabs::TabId, std::time::Instant)>,
    /// The newest tab whose new tab page has been on screen: a later one is a new tab, which
    /// may bring another online photograph (D-045).
    pub greeted: Option<veil_core::tabs::TabId>,
    /// The page of this size is being prepared for the next online photograph.
    pub preparing: bool,
    /// The panel shows every online photograph, and how far the list is unfolded.
    pub all_photos: bool,
    pub photos_shown: usize,
    /// When the background shown now appeared, and the one it replaces while they cross.
    pub wall_at: Option<std::time::Instant>,
    pub wall_from: Option<super::NtpBg>,
    /// A background is being made for this window.
    pub making: bool,
    /// The clock style drawn last, and while a change plays, the style it left and when.
    pub clock: Option<veil_core::settings::ClockStyle>,
    pub clock_change: Option<(veil_core::settings::ClockStyle, std::time::Instant)>,
    /// The favourite editor (add or edit), while open.
    pub edit: Option<FavEdit>,
    /// The Customize panel's slide: (open, where it started 0..1, when).
    pub panel: Option<(bool, f32, std::time::Instant)>,
    /// Segmented controls' knobs: key -> (where the knob started, the option it goes to, when).
    pub knobs: std::collections::HashMap<&'static str, (f32, usize, std::time::Instant)>,
    /// The panel's sliders (corners, custom accent hue): their track as last laid out, and the
    /// one being dragged (read by the window-level mouse listeners).
    pub tracks: Rc<std::cell::RefCell<std::collections::HashMap<&'static str, gpui::Bounds<gpui::Pixels>>>>,
    pub dragging: Rc<std::cell::Cell<Option<&'static str>>>,
    /// The panel's "More backgrounds" is unfolded.
    pub more_backgrounds: bool,
    /// Where the dock's body was laid out this frame (window DIP), for the patch that joins it
    /// to the frame across the page's hairline ring; `None` when no dock is shown.
    pub dock: Rc<std::cell::Cell<Option<gpui::Bounds<gpui::Pixels>>>>,
}

/// The favourite editor: a bookmark at the top of the bookmarks (`id`, or a new one).
pub(crate) struct FavEdit {
    pub id: Option<i64>,
    pub name: gpui::Entity<crate::text_input::TextInput>,
    pub url: gpui::Entity<crate::text_input::TextInput>,
    /// Why Save did nothing (an address that is not a web address).
    pub error: Option<&'static str>,
    pub _subs: Vec<gpui::Subscription>,
}

/// The Customize Interface editor of one window (D-031). Every edit is applied to the settings
/// at once (live preview in every window); `before` is what Cancel restores.
pub(crate) struct Customize {
    pub before: Arrangement,
    pub undo: Vec<Arrangement>,
    pub redo: Vec<Arrangement>,
    pub section: Section,
    /// The tool whose options the panel shows.
    pub selected: Option<Tool>,
}

/// Pages of the editor panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Section {
    Toolbar,
    Sidebar,
    Page,
    Presets,
}

impl Section {
    pub const ALL: [Section; 4] = [Section::Toolbar, Section::Sidebar, Section::Page, Section::Presets];

    pub fn label(self) -> &'static str {
        match self {
            Section::Toolbar => "Toolbar",
            Section::Sidebar => "Sidebar",
            Section::Page => "Tabs and page",
            Section::Presets => "Presets",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Section::Toolbar => "toolbar",
            Section::Sidebar => "sidebar",
            Section::Page => "page",
            Section::Presets => "presets",
        }
    }
}

/// Ink loading bar state (PRD phase 4, touch 2). `seq` names one load: its animated values
/// start fresh, so a new load never inherits the last one's drying.
#[derive(Default)]
pub(crate) struct Ink {
    pub tab: Option<veil_core::tabs::TabId>,
    pub loading: bool,
    pub seq: u64,
    /// A bar is on screen (loading, drying or fading).
    pub live: bool,
}
