//! One browser window: tab strip, toolbar, viewport and native pages.

mod anim;
mod chrome;
mod downloads_bubble;
mod features;
mod internal;
mod modal;
mod organise;
mod overlays;
mod pending_views;
mod popup;
#[cfg(feature = "ui-test-hooks")]
mod spike;
mod shell;

/// Starts making the Nero light and grain image off the UI thread (startup).
pub(crate) fn prewarm_light(cx: &mut gpui::App) {
    shell::light::prewarm(cx);
}
/// Renaissance shell switch and tokens for surfaces outside the browser window (Phase 4).
pub(crate) use shell::enabled as renaissance_enabled;
pub(crate) use shell::tokens::Tokens as RenaissanceTokens;
#[cfg(feature = "ui-test-hooks")]
mod test_state;
mod translate;

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use gpui::prelude::*;

use gpui::{
    AnyWindowHandle, Context, Entity, FocusHandle, Focusable, ScrollHandle, SharedString, Subscription, Task, Window,
    WindowId,
};
use veil_core::omnibox;
use veil_core::routes::{Route, SettingsSection};
use veil_core::settings::Layout;
use veil_core::tabs::{BulkClose, LoadErrorInfo, OpenPosition, Tab, TabId, TabModel};
use veil_engine::{
    EngineCommand, EngineEvent, EngineHandle, NativeWindow, OpenDisposition, Permission, PhysicalRect,
    StorageContext, ViewId,
};
use veil_storage::WindowSnapshot;

use crate::address_bar::{AddressBar, AddressBarEvent};
use crate::palette::{CommandPalette, PaletteMode};
use crate::app::{self, AppState};
use crate::platform;
use crate::shortcuts::{self, Cmd};
use shell::focus::Region;
use crate::text_input::{TextInput, TextInputEvent};
const ZOOM_STEP: f64 = 0.5;
const ZOOM_LIMIT: f64 = 3.8;

pub(crate) enum WindowInit {
    NewTab,
    Urls(Vec<String>),
    Restore(WindowSnapshot),
    /// A private window with a fresh in-memory storage context.
    Private,
    /// A private window opened with these URLs ("Open link in private window").
    PrivateUrls(Vec<String>),
}

static PRIVATE_SEQ: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1);

#[derive(Default)]
struct TabUi {
    zoom: f64,
    find_open: bool,
    find_text: String,
    find_count: i32,
    find_ordinal: i32,
    /// A new find session got its one "find next" to select the first match (Chromium
    /// reports the count of a new session without an active match).
    find_primed: bool,
    blocked: Vec<Permission>,
    /// Sound of the tab is off (`SetAudioMuted`); kept across a new view (sleep, crash).
    muted: bool,
    /// The tab's current view plays sound (`EngineEvent::AudioStateChanged`, D-039). Only
    /// meaningful while the tab has a view; reset whenever the view goes or changes.
    audible: bool,
    blocked_requests: u32,
    /// Finished loading in the background and not looked at since (tab strip dot).
    unread: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum MenuItem {
    NewRight,
    Reload,
    Duplicate,
    Pin,
    Mute,
    Close,
    CloseOthers,
    CloseRight,
    /// Split view: this tab beside the active one, or (on a tab of the shown pair) back to one page.
    Split,
}

enum Page {
    /// A live engine view: the viewport stays transparent.
    Live,
    NewTab,
    /// A native internal page other than the new tab page.
    Internal(Route),
    Error(LoadErrorInfo),
    Crashed,
    Blank,
    /// Reader view of the active tab (D-030): the engine view is hidden.
    Reader,
}

/// Layers that can cover part of the engine view and therefore must be reported to the engine
/// (`SetOcclusion`), because clicks over a view go to the page. Dismissable surfaces (menus,
/// popovers, palette, dialogs) are owned by the overlay stack; their entries here are written by
/// `sync_overlay_state` only and just block page input (the page is disabled while one is open).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Occluder {
    /// Mirrors of the overlay stack (`overlays::sync_overlay_state`); they block page input.
    Popup,
    SiteInfo,
    Downloads,
    Palette,
    Modal,
    Toast,
    Omnibox,
    Prompt,
    Zen,
    /// Compact mode: the revealed sidebar / top band / top bar floating above the page.
    Reveal,
    /// Single toolbar: the floating command bar (the address bar while it is edited).
    Command,
    /// The Customize Interface panel (D-031).
    Customize,
    /// The card beside the Downloads button after a download started or finished.
    Peek,
}

impl Occluder {
    /// Dismissable surfaces: while one is open the page takes no input (PDR section 6).
    fn blocks_input(self) -> bool {
        matches!(self, Self::Popup | Self::SiteInfo | Self::Downloads | Self::Palette | Self::Modal)
    }
}

pub struct BrowserWindow {
    engine: Arc<dyn EngineHandle>,
    hwnd: isize,
    window_id: WindowId,
    model: TabModel,
    viewport: Rc<Cell<PhysicalRect>>,
    address: Entity<AddressBar>,
    ntp_input: Entity<TextInput>,
    find_input: Entity<TextInput>,
    tab_ui: HashMap<TabId, TabUi>,
    /// Embedded internal pages, one per (tab, page kind).
    internals: HashMap<(TabId, veil_core::routes::RouteKind), internal::InternalPage>,
    /// What the viewport showed at the last refresh (focus follows changes).
    last_shown: (Option<TabId>, Option<Route>),
    /// Bounds of the visible main-menu button (anchor for Alt+F / click).
    menu_anchor: Rc<Cell<Option<gpui::Bounds<gpui::Pixels>>>>,
    /// Downloads button bounds (a press there is not "outside" the downloads panel).
    downloads_anchor: Rc<Cell<Option<gpui::Bounds<gpui::Pixels>>>>,
    /// The toolbar profile avatar (D-032): the profile menu opens under it.
    profile_anchor: Rc<Cell<Option<gpui::Bounds<gpui::Pixels>>>>,
    /// Bounds of the Back / Forward buttons (history menus open below them).
    nav_anchor: Rc<Cell<[Option<gpui::Bounds<gpui::Pixels>>; 2]>>,
    /// Back (true) / forward history list requested, waiting for the engine answer.
    pending_history: Option<(bool, gpui::Point<gpui::Pixels>)>,
    /// Back/forward long press in flight: (is_back, sequence).
    nav_press: Option<(bool, u64)>,
    /// A long press already opened the history menu; swallow the click that follows.
    nav_long_fired: bool,
    popup: Option<popup::Popup>,
    /// A just-closed menu fading out (non-interactive; never an occluder).
    popup_ghost: Option<popup::PopupGhost>,
    devtools: Option<popup::DevToolsState>,
    devtools_w: f32,
    splitter_drag: bool,
    site_panel: Option<crate::site_info::SiteInfo>,
    omni: Option<features::Omni>,
    closing_tabs: Vec<(TabId, SharedString, usize)>,
    strip_hovered: bool,
    strip_freeze: Option<f32>,
    strip_n: usize,
    strip_anim_until: Option<std::time::Instant>,
    last_tab_w: f32,
    anim_ready: bool,
    favicons: HashMap<TabId, Arc<gpui::RenderImage>>,
    /// Icon URL the page last announced per tab: a different one drops the old image, so Back
    /// to a page without (or with a failing) favicon never keeps the previous site's icon.
    favicon_urls: HashMap<TabId, Option<String>>,
    /// Icon last shown per tab and page URL (None = page has no icon). Back/Forward restores
    /// from the back-forward cache without any favicon event, so the icon is restored from here.
    page_icons: HashMap<TabId, HashMap<String, Option<Arc<gpui::RenderImage>>>>,
    downloads_open: bool,
    prompt_pending: bool,
    /// The pointer left the window (onto the page's child window or off it) and the hover
    /// reset was posted; re-armed by the next real move inside. See `clear_stale_hover`.
    hover_reset_sent: bool,
    /// Strip tab under the pointer (its fill is painted by the strip).
    hover_tab: Option<TabId>,
    /// Sidebar selection indicator: the tab it last pointed at, and whether this frame's
    /// active row leaves its fill to the gliding indicator.
    glide_tab: Option<TabId>,
    glide_row: bool,
    /// The address field has focus (drives its focus widening).
    addr_focused: bool,
    /// Bounds of the toolbar address bar (anchors the suggestions and site panel).
    addr_anchor: Rc<Cell<Option<gpui::Bounds<gpui::Pixels>>>>,
    /// The toolbar's shield button, and whether the site panel was opened from it.
    shield_anchor: Rc<Cell<Option<gpui::Bounds<gpui::Pixels>>>>,
    site_from_shield: bool,
    applied_material: Option<crate::material::Effective>,
    tab_filter: Entity<TextInput>,
    tab_scroll: ScrollHandle,
    /// Vertical tab list (sidebar list and collapsed rail): tracked for drag auto-scroll.
    list_scroll: ScrollHandle,
    /// Compact mode (NAV-05): reveal state of the hidden parts.
    compact: chrome::organise::Compact,
    /// Compact mode: what the last frame hid (shared by the classic chrome and the shell).
    compact_fr: chrome::organise::CompactFrame,
    /// `appearance.auto_hide` resolved for this window's display (refreshed every frame).
    auto_hide: veil_core::settings::AutoHide,
    /// Tab drag and drop (TAB-01).
    drag: chrome::organise::DragState,
    /// Sidebar sections and folders (rename in progress).
    side: chrome::sidebar::SideState,
    sidebar_collapsed: bool,
    /// The rail is what is on screen (set by `sidebar()` from the animated width, read by the
    /// band in the same frame).
    rail_shown: bool,
    /// User-resized sidebar width (this window only); `None` = default.
    sidebar_user_w: Option<f32>,
    sidebar_drag: bool,
    /// The split-view divider is being dragged.
    split_drag: bool,
    /// Reader mode (D-030): per tab, what is known about its page.
    reader: HashMap<TabId, chrome::reader::ReaderDoc>,
    reader_seq: u64,
    reader_focus: FocusHandle,
    /// Site panel anchored under the shield (distance from the right edge) instead of the lock.
    sidebar_w: veil_motion::Animated<f32>,
    /// While true the viewport canvas does not report bounds (sidebar animation in flight).
    viewport_frozen: Rc<Cell<bool>>,
    /// While the sidebar collapses: how far (DIP) the card still has to grow to the left; the
    /// engine view is sized to the final card at once (`viewport_element`).
    viewport_lead: Rc<Cell<f32>>,
    /// The collapsing sidebar is on the right: the lead extends the viewport's right edge.
    viewport_lead_right: Rc<Cell<bool>>,
    /// `appearance.sidebar_right` as of the last frame (the shell mirrors its layout).
    sidebar_right: bool,
    /// Frame tint image for the current tint and window size (D-020, `chrome::apply_tint`).
    tint_cache: Option<(chrome::TintKey, Arc<gpui::RenderImage>, Rc<crate::tint::TintSpec>)>,
    palette: Option<Entity<CommandPalette>>,
    palette_generation: u64,
    palette_sub: Option<Subscription>,
    modal: Option<modal::Modal>,
    /// Tooltip bookkeeping: an overlay was open / which element had focus at the last render.
    tip_overlay: bool,
    tip_focus: Option<FocusHandle>,
    modal_focus: FocusHandle,
    modal_cancel: FocusHandle,
    modal_generation: u64,
    modal_focus_sub: Option<Subscription>,
    zen_revealed: bool,
    zen_hovered: bool,
    zen_generation: u64,
    zen_hide_task: Option<Task<()>>,
    zen_leaving: bool,
    zen_leave_task: Option<Task<()>>,
    /// The new-tab clock is shown (setting on, NTP visible, window active).
    clock_wanted: bool,
    clock_task: Option<Task<()>>,
    address_focused: bool,
    /// The Quiet Start search field has focus (it shares the omnibox suggestions).
    ntp_focused: bool,
    /// Bounds of the Quiet Start search field (anchor of its suggestions).
    ntp_anchor: Rc<Cell<Option<gpui::Bounds<gpui::Pixels>>>>,
    /// The Home new tab page's most visited sites (one per host) and when they were read.
    ntp_sites: Vec<shell::NtpSite>,

    /// The background last painted (kept while another size is made).
    ntp_bg: Option<shell::NtpBg>,
    ntp_sites_at: Option<std::time::Instant>,
    ntp_sites_loading: bool,
    /// Top-level bookmarks, for the tiles' Favourites mode (D-035).
    ntp_favorites: Vec<shell::NtpSite>,
    /// The Home page's Customize dialog (D-035): its section while open.
    ntp_dialog: Option<shell::NtpSection>,
    ntp_dialog_focus: gpui::FocusHandle,
    /// The search field's engine menu is open.
    ntp_engine_menu: bool,
    /// Page translation per tab (D-036) and whether the translate bubble is open.
    translate: HashMap<TabId, translate::TabTranslate>,
    translate_open: bool,
    find_focused: bool,
    occluders: HashMap<Occluder, PhysicalRect>,
    sent_occlusion: Vec<(ViewId, Vec<PhysicalRect>)>,
    /// Views created by this window that have not drawn yet: their page area is covered
    /// (`pending_views`). Interior mutability: `send` takes `&self`.
    views_pending: std::cell::RefCell<pending_views::PendingViews>,
    /// Repaints when the cover of the active view ends.
    view_pending_task: Option<(std::time::Instant, Task<()>)>,
    /// View whose input is disabled while a dismissable overlay is open (see `sync_input_block`).
    input_blocked: Vec<ViewId>,
    /// Bookmark state of the active page: `(url, bookmarked)`.
    bookmark: Option<(String, bool)>,
    focus_handle: FocusHandle,
    page_fullscreen: bool,
    /// View we hid because its tab shows a native error/crash page.
    error_hidden: Option<ViewId>,
    last_active: Option<TabId>,
    last_title: SharedString,
    /// Every transient surface (menus, popovers, palette, dialogs): the single source of truth
    /// for occlusion / input blocking / Escape / outside presses (`overlays.rs`).
    overlays: overlays::Stack,
    /// Which region owns keyboard focus and the rules for moving it.
    focus: shell::focus::FocusModel,
    closing: bool,
    close_ready: bool,
    closing_snapshot: Option<WindowSnapshot>,
    pending_close: HashSet<ViewId>,
    /// Renaissance shell: per-window animated values and hover state (shell/motion.rs).
    shell_anim: shell::motion::Animator,
    /// Frame intervals and sampled animation values for the test dump (hooks builds only).
    #[cfg(feature = "ui-test-hooks")]
    frame_probe: test_state::FrameProbe,    /// Renaissance shell view state owned by the shell views (shell/state.rs).
    shell: shell::state::ShellState,
    /// Renaissance sidebar: the active tab the list was last scrolled to (scroll into view once per change).
    shell_scrolled_to: Option<TabId>,
    _subscriptions: Vec<Subscription>,
}

/// The Renaissance shell renders this process's windows (`VEIL_UI=renaissance`).
pub(crate) fn renaissance() -> bool {
    shell::enabled()
}

/// Ctrl+Enter in the address bar: a bare word becomes `https://www.<word>.com`.
fn ctrl_enter_text(text: &str) -> String {
    let t = text.trim();
    if !t.is_empty() && !t.contains(|c: char| c.is_whitespace() || matches!(c, '.' | '/' | ':' | '?' | '#')) {
        format!("https://www.{t}.com")
    } else {
        t.to_owned()
    }
}

fn is_http(url: &str) -> bool {
    url.starts_with("https://") || url.starts_with("http://")
}

fn round_zoom(level: f64) -> f64 {
    ((level / ZOOM_STEP).round() * ZOOM_STEP).clamp(-ZOOM_LIMIT, ZOOM_LIMIT)
}

fn zoom_percent(level: f64) -> i64 {
    (1.2f64.powf(level) * 100.0).round() as i64
}

fn permission_name(p: Permission) -> &'static str {
    match p {
        Permission::Camera => "camera",
        Permission::Microphone => "microphone",
        Permission::ScreenCapture => "screen capture",
        Permission::Geolocation => "location",
        Permission::Notifications => "notifications",
        Permission::ClipboardRead => "clipboard",
        Permission::Midi => "MIDI",
        Permission::LocalFonts => "fonts",
        Permission::StorageAccess => "storage access",
        Permission::PointerLock => "pointer lock",
        Permission::KeyboardLock => "keyboard lock",
        Permission::WindowManagement => "window management",
        Permission::FileSystemAccess => "file access",
        Permission::LocalNetwork => "local network",
        Permission::Sensors => "sensors",
        Permission::ProtectedMedia => "protected media",
        Permission::Downloads => "downloads",
        Permission::IdleDetection => "idle detection",
        Permission::Other(_) => "other",
    }
}

fn tab_title(tab: &Tab) -> SharedString {
    if !tab.title.is_empty() {
        return tab.title.clone().into();
    }
    if tab.is_new_tab_page() || tab.url.is_empty() {
        return "New Tab".into();
    }
    tab.url.trim_start_matches("https://").trim_start_matches("http://").to_owned().into()
}

pub(crate) fn host_of_url(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    rest.split(['/', '?', '#']).next().unwrap_or(rest).to_owned()
}

fn error_copy(code: i32) -> &'static str {
    match code {
        -299..=-200 => "Your connection to this site isn't private",
        -105 | -137 | -102 | -118 | -7 => "Site can't be reached",
        -106 => "You're offline",
        _ => "This page couldn't load",
    }
}

/// What happened and what to try, for a person (the engine's own code stays below in small print).
fn error_help(code: i32, host: &str) -> String {
    match code {
        -299..=-200 => format!("The certificate of {host} is not valid, so someone could read or change what you send. Try again later, and don't enter passwords here."),
        -105 | -137 => format!("No site answers at {host}. Check the address for a typing mistake."),
        -106 => "Check your network or Wi-Fi, then try again.".to_owned(),
        -102 => format!("{host} refused the connection. It may be down for a moment."),
        -118 | -7 => format!("{host} took too long to answer. It may be busy, or your connection slow."),
        -310 => format!("{host} keeps sending the page in a circle. Clearing its cookies often helps."),
        -100 | -101 | -324 => format!("{host} closed the connection before the page arrived."),
        _ => "Something went wrong while loading it. Trying again often helps.".to_owned(),
    }
}

impl BrowserWindow {
    pub(crate) fn new(init: WindowInit, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (engine, view_ids, profile) = {
            let s = cx.global::<AppState>();
            (s.engine.clone(), s.view_ids.clone(), s.profile.clone())
        };
        let hwnd = platform::hwnd_of(window);
        let storage = if matches!(init, WindowInit::Private | WindowInit::PrivateUrls(_)) {
            StorageContext::Private(PRIVATE_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
        } else {
            StorageContext::Profile(profile)
        };
        let rect = PhysicalRect::default();
        let parent = NativeWindow(hwnd);
        let mut cmds = Vec::new();
        let model = match init {
            WindowInit::NewTab | WindowInit::Private => {
                let mut m = TabModel::new(parent, rect, storage, view_ids);
                cmds.extend(m.open_new_tab(true).1);
                m
            }
            WindowInit::Urls(urls) | WindowInit::PrivateUrls(urls) => {
                let mut m = TabModel::new(parent, rect, storage, view_ids);
                for (i, u) in urls.iter().enumerate() {
                    cmds.extend(m.open(u, OpenPosition::End, i == 0).1);
                }
                m
            }
            WindowInit::Restore(snap) => {
                let space_ids: Vec<u32> = app::settings(cx).spaces.iter().map(|s| s.id).collect();
                let mut m = TabModel::restore_in_spaces(&snap, parent, rect, storage, view_ids, &space_ids, veil_core::tabs::unix_now_ms());
                cmds.extend(m.activate_index(snap.active));
                m
            }
        };
        let mut views_pending = pending_views::PendingViews::default();
        for c in cmds {
            views_pending.command(&c, std::time::Instant::now());
            engine.send(c);
        }

        let address = cx.new(|cx| AddressBar::new(window, cx));
        let ntp_input = cx.new(|cx| {
            let mut i = TextInput::new(window, cx);
            i.set_select_all_on_focus(true);
            i.set_placeholder("Search or enter address", cx);
            // The Quiet Start field draws its own 52 high frame.
            i.set_chrome(false, cx);
            i
        });
        let find_input = cx.new(|cx| {
            let mut i = TextInput::new(window, cx);
            i.set_placeholder("Find in page", cx);
            i.set_select_all_on_focus(true);
            i
        });
        let tab_filter = cx.new(|cx| {
            let mut i = TextInput::new(window, cx);
            i.set_placeholder("Filter tabs", cx);
            i
        });
        let subscriptions = vec![
            cx.subscribe_in(&tab_filter, window, Self::on_filter_event),
            cx.subscribe_in(&address, window, Self::on_address_event),
            cx.subscribe_in(&ntp_input, window, Self::on_ntp_event),
            cx.subscribe_in(&find_input, window, Self::on_find_event),
            // Window (de)activation hides tooltips (spec A3).
            cx.observe_window_activation(window, |_, _, cx| crate::tooltip::dismiss(cx)),
            // Resize / move: open menus re-place and clamp inside the new bounds.
            cx.observe_window_bounds(window, |this, window, cx| this.overlay_window_changed(window, cx)),
        ];

        // Closing the window first closes every browser cleanly.
        let weak = cx.entity().downgrade();
        window.on_window_should_close(cx, move |_window, cx| {
            weak.update(cx, |bw, cx| bw.request_close(cx)).unwrap_or(true)
        });

        let window_id = AnyWindowHandle::window_id(&window.window_handle());
        let mut this = Self {
            engine,
            hwnd,
            window_id,
            model,
            viewport: Rc::new(Cell::new(PhysicalRect::default())),
            address,
            ntp_input,
            find_input,
            tab_ui: HashMap::new(),
            internals: HashMap::new(),
            last_shown: (None, None),
            menu_anchor: Rc::new(Cell::new(None)),
            downloads_anchor: Rc::new(Cell::new(None)),
            profile_anchor: Rc::new(Cell::new(None)),
            nav_anchor: Rc::new(Cell::new([None; 2])),
            pending_history: None,
            nav_press: None,
            nav_long_fired: false,
            popup: None,
            popup_ghost: None,
            devtools: None,
            devtools_w: 0.0,
            splitter_drag: false,
            site_panel: None,
            omni: None,
            closing_tabs: Vec::new(),
            strip_hovered: false,
            strip_freeze: None,
            strip_n: 0,
            strip_anim_until: None,
            last_tab_w: 0.0,
            anim_ready: false,
            favicons: HashMap::new(),
            favicon_urls: HashMap::new(),
            page_icons: HashMap::new(),
            downloads_open: false,
            prompt_pending: false,
            hover_reset_sent: false,
            hover_tab: None,
            glide_tab: None,
            glide_row: false,
            addr_focused: false,
            addr_anchor: Rc::new(Cell::new(None)),
            shield_anchor: Rc::new(Cell::new(None)),
            site_from_shield: false,
            applied_material: None,
            tab_filter,
            tab_scroll: ScrollHandle::new(),
            list_scroll: ScrollHandle::new(),
            compact: chrome::organise::Compact::new(),
            compact_fr: chrome::organise::CompactFrame::default(),
            auto_hide: veil_core::settings::AutoHide::Off,
            drag: chrome::organise::DragState::default(),
            side: chrome::sidebar::SideState::default(),
            sidebar_collapsed: false,
            rail_shown: false,
            sidebar_user_w: None,
            sidebar_drag: false,
            split_drag: false,
            reader: HashMap::new(),
            reader_seq: 0,
            reader_focus: cx.focus_handle(),
            sidebar_w: veil_motion::Animated::new(-1.0, std::time::Instant::now()),
            viewport_frozen: Rc::new(Cell::new(false)),
            viewport_lead: Rc::new(Cell::new(0.0)),
            viewport_lead_right: Rc::new(Cell::new(false)),
            sidebar_right: false,
            tint_cache: None,
            palette: None,
            palette_generation: 0,
            palette_sub: None,
            modal: None,
            tip_overlay: false,
            tip_focus: None,
            modal_focus: cx.focus_handle(),
            modal_cancel: cx.focus_handle(),
            modal_generation: 0,
            modal_focus_sub: None,
            zen_revealed: false,
            zen_hovered: false,
            zen_generation: 0,
            zen_hide_task: None,
            zen_leaving: false,
            zen_leave_task: None,
            clock_wanted: false,
            clock_task: None,
            address_focused: false,
            ntp_focused: false,
            ntp_anchor: Rc::new(Cell::new(None)),
            ntp_sites: Vec::new(),

            ntp_bg: None,
            ntp_sites_at: None,
            ntp_sites_loading: false,
            ntp_favorites: Vec::new(),
            ntp_dialog: None,
            ntp_dialog_focus: cx.focus_handle(),
            ntp_engine_menu: false,
            translate: HashMap::new(),
            translate_open: false,
            find_focused: false,
            occluders: HashMap::new(),
            sent_occlusion: Vec::new(),
            views_pending: std::cell::RefCell::new(views_pending),
            view_pending_task: None,
            input_blocked: Vec::new(),
            bookmark: None,
            focus_handle: cx.focus_handle(),
            page_fullscreen: false,
            error_hidden: None,
            last_active: None,
            last_title: SharedString::default(),
            overlays: overlays::Stack::new(overlays::window_rect(window)),
            focus: shell::focus::FocusModel::new(),
            closing: false,
            close_ready: false,
            closing_snapshot: None,
            pending_close: HashSet::new(),
            shell_anim: shell::motion::Animator::default(),
            #[cfg(feature = "ui-test-hooks")]
            frame_probe: test_state::FrameProbe::new(),            shell: shell::state::ShellState::default(),
            shell_scrolled_to: None,
            _subscriptions: subscriptions,
        };
        this.refresh(window, cx);
        // Visual QA aid (debug builds only): open the palette at startup.
        if cfg!(debug_assertions) && std::env::var_os("VEIL_DEBUG_OPEN_PALETTE").is_some() {
            cx.defer_in(window, |this, window, cx| this.open_palette(window, cx));
        }
        if cfg!(debug_assertions) && std::env::var_os("VEIL_DEBUG_TAB_MENU").is_some() {
            cx.spawn_in(window, async move |this, cx| {
                cx.background_executor().timer(std::time::Duration::from_secs(5)).await;
                let _ = this.update_in(cx, |this, window, cx| {
                    if let Some(id) = this.model.active_id() {
                        this.open_tab_menu(id, gpui::point(gpui::px(60.0), gpui::px(40.0)), window, cx);
                    }
                });
            })
            .detach();
        }
        this
    }

    // ---- queries ---------------------------------------------------------------------------

    pub(crate) fn owns(&self, view: ViewId) -> bool {
        self.pending_close.contains(&view) || self.model.tab_by_view(view).is_some()
    }

    pub(crate) fn is_private(&self) -> bool {
        matches!(self.model.storage(), StorageContext::Private(_))
    }

    /// Read-only tab model (task manager and other read-only callers).
    pub(crate) fn tab_model(&self) -> &TabModel {
        &self.model
    }

    /// Discards a tab's engine view if the model allows it (never the active
    /// tab; see `TabModel::can_discard`). Returns whether it was discarded.
    pub(crate) fn discard_tab(&mut self, tab: veil_core::tabs::TabId, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.model.can_discard(tab) {
            return false;
        }
        let cmds = self.model.discard(tab);
        self.send(cmds);
        self.set_tab_audible(tab, false);
        self.model_changed(window, cx);
        true
    }

    // ---- tab sound ---------------------------------------------------------------------------

    /// Whether the tab's sound can be switched now: unmuting always (a view created later
    /// gets the state, see `ViewCreated`), muting a tab that has a view.
    pub(crate) fn can_toggle_mute(&self, tab: veil_core::tabs::TabId) -> bool {
        let muted = self.tab_ui.get(&tab).is_some_and(|u| u.muted);
        muted || self.model.tab(tab).is_some_and(|t| t.view.is_some())
    }

    /// Mutes / unmutes the tab (tab menu, the sound button of a tab row).
    pub(crate) fn toggle_tab_mute(&mut self, tab: veil_core::tabs::TabId, cx: &mut Context<Self>) {
        if !self.can_toggle_mute(tab) {
            return;
        }
        let view = self.model.tab(tab).and_then(|t| t.view);
        let ui = self.tab_ui.entry(tab).or_default();
        ui.muted = !ui.muted;
        if let Some(view) = view {
            self.engine.send(EngineCommand::SetAudioMuted { id: view, muted: ui.muted });
        }
        cx.notify();
    }

    /// Records whether the tab's view plays sound. Returns whether it changed.
    fn set_tab_audible(&mut self, tab: veil_core::tabs::TabId, audible: bool) -> bool {
        match self.tab_ui.get_mut(&tab) {
            Some(ui) if ui.audible != audible => {
                ui.audible = audible;
                true
            }
            None if audible => {
                self.tab_ui.entry(tab).or_default().audible = true;
                true
            }
            _ => false,
        }
    }

    pub(crate) fn is_closing(&self) -> bool {
        self.closing
    }

    pub(crate) fn session_snapshot(&self, include_closing: bool) -> Option<WindowSnapshot> {
        let snap = if self.closing {
            if !include_closing {
                return None;
            }
            self.closing_snapshot.clone()
        } else {
            self.model.snapshot()
        };
        snap.filter(|s| !s.tabs.is_empty())
    }

    /// The visible engine view (none while a native page is shown).
    fn active_view(&self) -> Option<ViewId> {
        self.model.active().filter(|t| !t.is_internal()).and_then(|t| t.view)
    }

    fn page(&self) -> Page {
        let Some(t) = self.model.active() else { return Page::Blank };
        if let Some(r) = &t.route {
            return if r.is_new_tab() { Page::NewTab } else { Page::Internal(r.clone()) };
        }
        if t.crashed {
            Page::Crashed
        } else if let Some(e) = t.load_error.clone() {
            Page::Error(e)
        } else if t.view.is_some() && self.reader_shown() {
            Page::Reader
        } else if t.view.is_some() {
            Page::Live
        } else if t.is_new_tab_page() {
            Page::NewTab
        } else {
            Page::Blank
        }
    }

    /// The active page's rectangle: its pane while a split view is shown, else the page card.
    fn page_rect(&self) -> PhysicalRect {
        match (self.model.split_shown(), self.model.active_id()) {
            (Some(_), Some(id)) => self.model.bounds_for(id),
            _ => self.viewport.get(),
        }
    }

    fn send(&self, cmds: Vec<EngineCommand>) {
        for c in cmds {
            self.views_pending.borrow_mut().command(&c, std::time::Instant::now());
            self.engine.send(c);
        }
    }

    /// True while the active page is a live view that has not drawn yet (`pending_views`): the
    /// page area is covered. Schedules a repaint for when the cover ends.
    fn active_view_cover(&mut self, cx: &mut Context<Self>) -> bool {
        let now = std::time::Instant::now();
        self.views_pending.get_mut().prune(now);
        let Some(until) = self.active_view().and_then(|v| self.views_pending.get_mut().cover_until(v, now)) else {
            self.view_pending_task = None;
            return false;
        };
        if self.view_pending_task.as_ref().is_none_or(|(at, _)| *at != until) {
            let task = cx.spawn(async move |this, cx| {
                cx.background_executor().timer(until.saturating_duration_since(std::time::Instant::now())).await;
                let _ = this.update(cx, |_, cx| cx.notify());
            });
            self.view_pending_task = Some((until, task));
        }
        true
    }

    // ---- state sync ------------------------------------------------------------------------

    /// Re-derive everything that mirrors the tab model: address bar, window title, view
    /// visibility for native pages, per-tab find state. Call after any model change.
    fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let split_cmds = self.model.split_validate();
        self.send(split_cmds);
        let ids: HashSet<TabId> = self.model.tabs().iter().map(|t| t.id).collect();
        self.tab_ui.retain(|id, _| ids.contains(id));
        self.reader_retain();
        // Closing the welcome tab completes the flow, like finishing or skipping it.
        let welcome_closed = self.internals.keys().any(|(id, k)| *k == veil_core::routes::RouteKind::Welcome && !ids.contains(id));
        self.internals.retain(|(id, _), _| ids.contains(id));
        if welcome_closed {
            crate::onboarding::mark_done(cx);
        }

        let (url, title, active_id) = match self.model.active() {
            Some(t) => (
                if t.is_new_tab_page() { String::new() } else { t.url.clone() },
                tab_title(t),
                Some(t.id),
            ),
            None => (String::new(), SharedString::default(), None),
        };
        let hide = matches!(self.page(), Page::Error(_) | Page::Crashed);
        self.sync_bookmark(&url, cx);
        self.address.update(cx, |a, cx| {
            a.set_url(&url, cx);
            a.set_indicator_hidden(hide, cx);
        });

        // With several profiles the title names this window's profile (taskbar, Alt+Tab; D-032).
        let app_name = if crate::profiles::list(cx).len() > 1 {
            format!("Unlisted ({})", crate::profiles::current(cx).name)
        } else {
            "Unlisted".to_owned()
        };
        let window_title: SharedString = if title.is_empty() { app_name.into() } else { format!("{title} - {app_name}").into() };
        if window_title != self.last_title {
            window.set_window_title(&window_title);
            self.last_title = window_title;
        }

        if active_id != self.last_active {
            self.last_active = active_id;
            let text = active_id.and_then(|id| self.tab_ui.get(&id)).map(|u| u.find_text.clone()).unwrap_or_default();
            self.find_input.update(cx, |i, cx| i.set_text(&text, cx));
            if matches!(self.page(), Page::NewTab) {
                self.focus_request_async(Region::NewTabField, window, cx);
            }
            // (The shell's strip keeps the active tab in view itself, in its own tab order.)
            if let Some(i) = self.model.active_index().filter(|_| !shell::enabled()) {
                self.tab_scroll.scroll_to_item(i);
            }
        }

        // Internal pages: create the embedded view lazily; focus it when it appears.
        self.ensure_internal(window, cx);
        let shown = (active_id, self.model.active().and_then(|t| t.route.clone()));
        if shown != self.last_shown {
            let route_changed = shown.1 != self.last_shown.1;
            self.last_shown = shown.clone();
            match &shown.1 {
                Some(r) if r.is_new_tab() => {
                    if route_changed {
                        self.focus_request_async(Region::NewTabField, window, cx);
                    }
                }
                Some(_) => self.focus_request_async(Region::Internal, window, cx),
                None => {}
            }
        }

        // Native error / crash / reader pages replace the (hidden) view.
        let active_view = self.active_view();
        let want_hidden = match self.page() {
            Page::Error(_) | Page::Crashed | Page::Reader => active_view,
            _ => None,
        };
        if self.error_hidden != want_hidden {
            // Shown again when it is still on screen: the active tab's, or a split pane's.
            let on_screen = |v: ViewId| Some(v) == active_view || self.model.visible_views().iter().any(|(_, w, _)| *w == v);
            if let Some(old) = self.error_hidden.filter(|old| on_screen(*old)) {
                self.engine.send(EngineCommand::SetVisible { id: old, visible: true });
            }
            if let Some(new) = want_hidden {
                self.engine.send(EngineCommand::SetVisible { id: new, visible: false });
            }
            self.error_hidden = want_hidden;
        }
        self.reader_probe();
        self.favicons.retain(|id, _| self.model.tab(*id).is_some());
        self.favicon_urls.retain(|id, _| self.model.tab(*id).is_some());
        self.page_icons.retain(|id, _| self.model.tab(*id).is_some());
        self.sync_occlusion();
        cx.notify();
    }

    fn model_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The site panel belongs to the page it was opened on.
        if let Some(origin) = self.site_panel.as_ref().map(|i| i.origin.clone()) {
            let same = self.model.active().is_some_and(|t| {
                t.url == origin || t.url.strip_prefix(origin.as_str()).is_some_and(|r| r.starts_with(['/', '?', '#']))
            });
            if !same {
                self.close_site_panel(window, cx);
            }
        }
        self.refresh(window, cx);
        app::mark_session_dirty(cx);
    }

    fn on_viewport(&mut self, rect: PhysicalRect) {
        let cmds = self.model.set_viewport(rect);
        self.send(cmds);
        self.sync_occlusion();
    }

    // ---- focus -----------------------------------------------------------------------------

    /// Move keyboard focus from web content to the browser chrome.
    fn focus_chrome(&self, view: Option<ViewId>) {
        if let Some(id) = view {
            self.engine.send(EngineCommand::Blur(id));
        }
        platform::focus_window(self.hwnd);
    }

    /// The user (or a command) sends focus to the page / the native page of the tab.
    fn focus_content(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let d = self.focus.user(Region::Content);
        self.apply_focus_decision(d, true, window, cx);
    }

    /// Side effect of "content has focus": the engine view, or the native page's own field.
    fn focus_content_now(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.page(), Page::Reader) {
            self.reader_focus_now(window);
            return;
        }
        window.blur();
        match self.active_view() {
            Some(v) => self.engine.send(EngineCommand::Focus(v)),
            None => match self.page() {
                Page::NewTab => self.perform_focus_region(Region::NewTabField, window, cx),
                Page::Internal(_) => self.perform_focus_region(Region::Internal, window, cx),
                _ => {}
            },
        }
    }

    /// Focus (and select) the address bar, revealing it first when the layout hides it (Zen).
    /// The new tab page has its own search field: the shell's Home style outside private
    /// windows, and the classic chrome.
    fn ntp_has_field(&self, cx: &gpui::App) -> bool {
        !shell::enabled()
            || (app::settings(cx).new_tab.style == veil_core::settings::NewTabStyle::Home && !self.is_private())
    }

    fn focus_address(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if app::settings(cx).layout == Layout::Zen {
            self.zen_show(cx);
        }
        // Compact mode: bring back the part that hosts the address bar.
        self.compact_reveal_for_address(cx);
        // Vertical needs no other reveal: a collapsed sidebar moves the address bar to the top band.
        self.focus_user(Region::Omnibox, window, cx);
        cx.notify();
    }

    /// F6: address bar -> page content -> address bar. (The sidebar joins the cycle once it
    /// owns a focus handle.)
    fn cycle_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.overlays.is_empty() {
            return;
        }
        if self.address.read(cx).is_focused(window, cx) {
            self.focus_content(window, cx);
        } else {
            self.focus_address(window, cx);
        }
    }

    // ---- commands --------------------------------------------------------------------------

    pub(crate) fn run(&mut self, cmd: Cmd, window: &mut Window, cx: &mut Context<Self>) {
        tracing::debug!(?cmd, "command");
        if self.closing {
            return;
        }
        // A modal blocks every other command (spec A3).
        if self.modal.is_some() && cmd != Cmd::ClearData {
            // Escape is bound to Stop; with a modal open it closes the modal and nothing else.
            if cmd == Cmd::Stop {
                self.modal_escape(window, cx);
            }
            return;
        }
        let prev_view = self.active_view();
        if cmd == Cmd::Stop && self.drag_cancel(window, cx) {
            return;
        }
        match cmd {
            Cmd::NewTab => {
                let pos = app::settings(cx).tabs.new_tab_placement.into();
                let cmds = self.model.open_new_tab_at(pos, true).1;
                self.send(cmds);
                self.model_changed(window, cx);
                if shell::enabled() && self.ntp_has_field(cx) {
                    // Home page: typing goes to its search field (D-027).
                    self.focus_user(Region::NewTabField, window, cx);
                } else {
                    self.focus_address(window, cx);
                }
            }
            Cmd::NewWindow => app::open_browser_window(cx, WindowInit::NewTab),
            Cmd::NewPrivateWindow => app::open_browser_window(cx, WindowInit::Private),
            Cmd::CloseTab => {
                if let Some(id) = self.model.active_id() {
                    self.close_tab(id, window, cx);
                }
            }
            Cmd::ReopenTab => {
                if let Some((_, cmds)) = self.model.reopen_closed() {
                    self.send(cmds);
                    self.model_changed(window, cx);
                }
            }
            Cmd::NextTab | Cmd::PrevTab => {
                let n = self.model.tabs().len();
                if let (Some(i), true) = (self.model.active_index(), n > 1) {
                    let j = if cmd == Cmd::NextTab { (i + 1) % n } else { (i + n - 1) % n };
                    self.activate_index(j, window, cx);
                }
            }
            Cmd::SelectTab(i) => self.activate_index(i, window, cx),
            Cmd::LastTab => {
                let n = self.model.tabs().len();
                if n > 0 {
                    self.activate_index(n - 1, window, cx);
                }
            }
            Cmd::Reload | Cmd::ReloadHard if self.model.active().is_some_and(Tab::is_internal) => self.reload_internal(cx),
            Cmd::Reload | Cmd::ReloadHard => {
                let cmds = self.model.reload(cmd == Cmd::ReloadHard);
                self.send(cmds);
                self.model_changed(window, cx);
            }
            Cmd::Stop => {
                // Escape order (spec A13, B2): 1 the top-most overlay (menu, popover, palette,
                // dialog), 2 find, 3 window fullscreen (F11), 4 page fullscreen (the page keeps
                // Escape: nothing else happens), 5 the omnibox (closes suggestions only),
                // 6 zen / compact reveal, 7 NTP dialogs, Customize and focus mode, 8 stop
                // loading. Escape never closes the browser.
                if self.overlay_escape(window, cx) {
                    return;
                }
                if self.model.active_id().and_then(|id| self.tab_ui.get(&id)).is_some_and(|u| u.find_open) {
                    self.close_find(window, cx);
                    return;
                }
                if window.is_fullscreen() && !self.page_fullscreen {
                    window.toggle_fullscreen();
                    return;
                }
                // A page in fullscreen (video) keeps Escape: the page exits fullscreen itself, the
                // chrome must not also leave focus mode or stop the load.
                if self.page_fullscreen {
                    return;
                }
                // Escape in the omnibox (focused or showing suggestions) belongs to the omnibox:
                // it closes the suggestions and nothing else, focus mode stays.
                let omni_active = self.address_focused || self.omni.is_some();
                self.omni_close(cx);
                if self.zen_revealed {
                    self.zen_hide(cx);
                }
                if self.compact.want.is_some() {
                    self.compact_hide_now(cx);
                }
                if omni_active {
                    return;
                }
                if self.shell_escape(window, cx) || self.welcome_escape(window, cx) {
                    return;
                }
                let cmds = self.model.stop();
                self.send(cmds);
            }
            Cmd::Back | Cmd::Forward => {
                let cmds = if cmd == Cmd::Back { self.model.go_back() } else { self.model.go_forward() };
                self.send(cmds);
                self.model_changed(window, cx);
                self.focus_chrome_if_native(prev_view);
            }
            Cmd::DevTools => self.toggle_devtools(window, cx),
            Cmd::ViewSource => {
                if let Some(url) = self.model.active().filter(|t| is_http(&t.url)).map(|t| format!("view-source:{}", t.url)) {
                    let cmds = self.model.open(&url, OpenPosition::AfterActive, true).1;
                    self.send(cmds);
                    self.model_changed(window, cx);
                }
            }
            Cmd::Print => {
                if let Some(v) = prev_view {
                    self.engine.send(EngineCommand::Print(v));
                }
            }
            Cmd::FocusAddress => self.focus_address(window, cx),
            Cmd::CycleFocus => self.cycle_focus(window, cx),
            Cmd::TabSearch => self.open_palette_mode(PaletteMode::TabSearch, window, cx),
            Cmd::Find => {
                if !self.focus_internal_search(window, cx) {
                    self.open_find(window, cx);
                }
            }
            Cmd::ZoomIn => self.zoom_by(ZOOM_STEP, cx),
            Cmd::ZoomOut => self.zoom_by(-ZOOM_STEP, cx),
            Cmd::ZoomReset => self.set_zoom(0.0, cx),
            Cmd::Fullscreen => window.toggle_fullscreen(),
            Cmd::ToggleSidebar => self.toggle_sidebar(cx),
            Cmd::ToggleCompactMode => self.toggle_compact_mode(cx),
            Cmd::ToggleFocusMode => self.shell_toggle_focus_mode(cx),
            Cmd::SplitView => self.split_toggle(window, cx),
            Cmd::SplitSwap => self.split_swap(window, cx),
            Cmd::SplitRotate => self.split_rotate(window, cx),
            Cmd::ReaderMode => self.reader_toggle(window, cx),
            Cmd::CustomizeInterface => self.customize_open(window, cx),
            Cmd::ManageProfiles => {
                self.open_internal(veil_core::routes::Route::Settings(veil_core::routes::SettingsSection::Profiles), true, window, cx)
            }
            Cmd::CopyUrl => self.copy_page_url(cx),
            Cmd::Palette => self.open_palette(window, cx),
            Cmd::Bookmark => self.bookmark_page(cx),
            Cmd::DuplicateTab => self.duplicate_tab(window, cx),
            Cmd::TogglePin => self.toggle_pin(window, cx),
            Cmd::SuspendInactive => self.suspend_all(cx),
            Cmd::ClearHistory => {
                if let Some(s) = cx.global::<AppState>().storage.clone() {
                    s.clear_history();
                }
            }
            Cmd::OpenSettings => self.open_internal(Route::Settings(SettingsSection::General), false, window, cx),
            Cmd::ClearData => self.open_clear_data(window, cx),
            Cmd::Downloads => self.open_internal(Route::Downloads, true, window, cx),
            Cmd::SavePage => {
                if let Some(v) = prev_view {
                    self.engine.send(EngineCommand::SavePage(v));
                }
            }
            Cmd::FindNext | Cmd::FindPrev => {
                let forward = cmd == Cmd::FindNext;
                let open = self.model.active_id().and_then(|id| self.tab_ui.get(&id)).is_some_and(|u| u.find_open);
                if open {
                    self.find_step(forward);
                } else if let (Some(id), Some(v)) = (self.model.active_id(), prev_view) {
                    self.open_find(window, cx);
                    let text = self.tab_ui.get(&id).map(|u| u.find_text.clone()).unwrap_or_default();
                    if !text.is_empty() {
                        self.engine.send(EngineCommand::Find { id: v, text, forward, match_case: false, find_next: false });
                    }
                }
            }
            Cmd::MoveTabLeft | Cmd::MoveTabRight => {
                if let (Some(id), Some(i)) = (self.model.active_id(), self.model.active_index()) {
                    let n = self.model.tabs().len();
                    let to = if cmd == Cmd::MoveTabLeft { i.saturating_sub(1) } else { (i + 1).min(n - 1) };
                    if to != i {
                        self.model.move_tab(id, to);
                        self.model_changed(window, cx);
                    }
                }
            }
            Cmd::CloseWindow => self.close_window(window, cx),
            Cmd::Home => self.go_home(window, cx),
            Cmd::MainMenu => {
                if app::settings(cx).layout == Layout::Zen {
                    // Vertical keeps the menu button in the top band, collapsed or not.
                    self.zen_show(cx);
                }
                self.compact_reveal_for_address(cx);
                self.open_main_menu(window, cx);
            }
            Cmd::TaskManager => crate::task_manager::open(cx),
            Cmd::OpenHistory => self.open_internal(Route::History, true, window, cx),
            Cmd::OpenBookmarks => self.open_internal(Route::Bookmarks, true, window, cx),
            Cmd::OpenArchive => self.open_internal(Route::Archive, true, window, cx),
            Cmd::SelectSpace(_)
            | Cmd::NextSpace
            | Cmd::PrevSpace
            | Cmd::NewSpace
            | Cmd::EditSpace(_)
            | Cmd::DeleteSpace(_)
            | Cmd::MoveSpace(..) => self.run_space_cmd(cmd, window, cx),
            Cmd::SetLayout(l) => {
                if shell::enabled() {
                    // Side <-> top tabs play the deal.
                    self.shell_set_layout(l, cx);
                } else {
                    app::update_settings(cx, |s| s.layout = l);
                }
            }
            Cmd::ToggleLayout => {
                if shell::enabled() {
                    self.shell_toggle_layout(cx);
                } else {
                    let l = if app::settings(cx).layout.classic() == Layout::Horizontal { Layout::Vertical } else { Layout::Horizontal };
                    app::update_settings(cx, |s| s.layout = l);
                }
            }
            Cmd::SetTheme(i) => {
                if let Some(t) = veil_design::presets().get(i) {
                    let name = t.name.to_lowercase();
                    app::update_settings(cx, |s| s.theme = name);
                }
            }
        }
    }

    /// Home button / Alt+Home: opens `general.homepage` in the current tab.
    fn go_home(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use veil_core::settings::Homepage;
        let g = app::settings(cx).general.clone();
        let url = match g.homepage {
            Homepage::NewTab => veil_core::tabs::NEW_TAB_URL.to_owned(),
            Homepage::Blank => "about:blank".to_owned(),
            Homepage::Custom if is_http(&g.homepage_url) => g.homepage_url,
            Homepage::Custom => veil_core::tabs::NEW_TAB_URL.to_owned(),
        };
        if self.model.active().is_some_and(|t| t.url == url && !t.loading) && url == veil_core::tabs::NEW_TAB_URL {
            self.focus_user(Region::NewTabField, window, cx);
            return;
        }
        let prev = self.active_view();
        let cmds = self.model.navigate_active(&url);
        self.send(cmds);
        self.model_changed(window, cx);
        if self.active_view().is_some() {
            self.focus_content(window, cx);
        } else {
            self.focus_chrome_if_native(prev);
        }
    }

    fn activate_index(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        // The shell counts tabs as its sidebar shows them (Essentials first, then the space's
        // pinned tree and today's tabs), so the new tab page's numbered Essentials match.
        let id = if shell::enabled() { self.visible_tabs().get(index).map(|(id, _)| *id) } else { self.model.tabs().get(index).map(|t| t.id) };
        let Some(id) = id else { return };
        self.activate_tab_id(id, window, cx);
    }

    fn activate_tab_id(&mut self, id: TabId, window: &mut Window, cx: &mut Context<Self>) {
        self.close_popup(window, cx, false);
        if self.devtools.as_ref().is_some_and(|d| Some(d.view) != self.model.tab(id).and_then(|t| t.view)) {
            self.close_devtools(cx);
        }
        let prev = self.active_view();
        let cmds = self.model.activate(id);
        if cmds.is_empty() && self.model.active_id() == Some(id) {
            return;
        }
        self.send(cmds);
        window.blur();
        self.model_changed(window, cx);
        self.focus_chrome_if_native(prev);
    }

    /// After switching to a tab without a view, the old view still owns Win32 focus.
    fn focus_chrome_if_native(&self, prev: Option<ViewId>) {
        if self.active_view().is_none() {
            self.focus_chrome(prev);
        }
    }

    fn close_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.start_closing(cx);
        if self.close_ready {
            window.remove_window();
        }
    }

    fn close_tab(&mut self, id: TabId, window: &mut Window, cx: &mut Context<Self>) {
        if self.model.tabs().len() <= 1 {
            if app::settings(cx).tabs.last_tab_closes_window {
                self.close_window(window, cx);
                return;
            }
            // Default: the last tab becomes a new tab page instead of closing the window.
            let prev = self.active_view();
            let before = self.model.active().map(|t| t.id);
            let cmds = self.model.close_keep_one(id);
            // Closing an internal page sends the engine nothing, but the tab is another one.
            if !cmds.is_empty() || self.model.active().map(|t| t.id) != before {
                self.send(cmds);
                self.model_changed(window, cx);
                self.focus_chrome_if_native(prev);
            }
            return;
        }
        let prev = self.active_view();
        if let Some(idx) = self.model.tabs().iter().position(|t| t.id == id)
            && idx >= self.model.pinned_count()
            && app::settings(cx).layout == Layout::Horizontal
        {
            let title = self.model.tab(id).map(tab_title).unwrap_or_default();
            self.closing_tabs.push((id, title, idx));
            if self.strip_hovered && self.strip_freeze.is_none() {
                // Chrome-style: keep widths while the pointer stays in the strip.
                self.strip_freeze = Some(self.last_tab_w);
            }
        }
        let cmds = self.model.close(id);
        self.send(cmds);
        self.model_changed(window, cx);
        self.focus_chrome_if_native(prev);
    }

    fn zoom_by(&mut self, delta: f64, cx: &mut Context<Self>) {
        let Some(id) = self.model.active_id() else { return };
        let cur = self.tab_ui.get(&id).map_or(0.0, |u| u.zoom);
        self.set_zoom(cur + delta, cx);
    }

    fn set_zoom(&mut self, level: f64, cx: &mut Context<Self>) {
        let (Some(id), Some(view)) = (self.model.active_id(), self.active_view()) else { return };
        let level = round_zoom(level);
        self.tab_ui.entry(id).or_default().zoom = level;
        self.engine.send(EngineCommand::SetZoom { id: view, level });
        cx.notify();
    }

    // ---- find ------------------------------------------------------------------------------

    fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(id), Some(view)) = (self.model.active_id(), self.active_view()) else { return };
        let ui = self.tab_ui.entry(id).or_default();
        ui.find_open = true;
        let text = ui.find_text.clone();
        self.focus_chrome(Some(view));
        self.find_input.update(cx, |i, cx| {
            i.set_text(&text, cx);
            i.focus(window);
            i.select_all_text(cx);
        });
        cx.notify();
    }

    fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.model.active_id() else { return };
        if let Some(ui) = self.tab_ui.get_mut(&id) {
            ui.find_open = false;
            ui.find_count = 0;
            ui.find_ordinal = 0;
        }
        if let Some(v) = self.active_view() {
            self.engine.send(EngineCommand::StopFinding { id: v, clear_selection: true });
        }
        self.focus_content(window, cx);
        cx.notify();
    }

    fn find_text_changed(&mut self, text: &str, cx: &mut Context<Self>) {
        let Some(id) = self.model.active_id() else { return };
        let ui = self.tab_ui.entry(id).or_default();
        ui.find_text = text.to_owned();
        ui.find_count = 0;
        ui.find_ordinal = 0;
        ui.find_primed = false;
        if let Some(v) = self.active_view() {
            self.engine.send(if text.is_empty() {
                EngineCommand::StopFinding { id: v, clear_selection: true }
            } else {
                EngineCommand::Find { id: v, text: text.to_owned(), forward: true, match_case: false, find_next: false }
            });
        }
        cx.notify();
    }

    fn find_step(&mut self, forward: bool) {
        let (Some(id), Some(v)) = (self.model.active_id(), self.active_view()) else { return };
        let text = self.tab_ui.get(&id).map(|u| u.find_text.clone()).unwrap_or_default();
        if !text.is_empty() {
            self.engine.send(EngineCommand::Find { id: v, text, forward, match_case: false, find_next: true });
        }
    }

    // ---- navigation from text fields -------------------------------------------------------

    fn navigate_text(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        // Quotes or `<>` around an address and line breaks are not part of it.
        let text = &omnibox::clean_paste(text);
        // Typed `veil://` addresses open internal pages (never reachable from web content).
        if let Some(route) = Route::parse(text) {
            return self.open_typed_route(route, window, cx);
        }
        let engine = cx.global::<AppState>().settings.search_engine();
        let Some(resolved) = omnibox::resolve(text, &engine) else { return };
        let cmds = self.model.navigate_active(resolved.url());
        self.send(cmds);
        self.model_changed(window, cx);
        self.focus_content(window, cx);
    }

    /// Alt+Enter: resolve `text` and open it in a new foreground tab after the active one.
    fn open_text_in_new_tab(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let text = omnibox::clean_paste(text);
        let url = match Route::parse(&text) {
            Some(_) => text,
            None => {
                let engine = cx.global::<AppState>().settings.search_engine();
                let Some(r) = omnibox::resolve(&text, &engine) else { return };
                r.url().to_owned()
            }
        };
        let cmds = self.model.open(&url, OpenPosition::AfterActive, true).1;
        self.send(cmds);
        self.model_changed(window, cx);
        self.focus_content(window, cx);
    }

    fn on_address_event(
        &mut self,
        _: &Entity<AddressBar>,
        event: &AddressBarEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            AddressBarEvent::Submit(text) => {
                if !self.omni_accept_typed(Some(text), window, cx) {
                    self.omni_close(cx);
                    self.navigate_text(text, window, cx);
                }
            }
            AddressBarEvent::SubmitWith(text, m) => {
                self.omni_close(cx);
                match m {
                    crate::text_input::SubmitMod::Ctrl => {
                        let t = ctrl_enter_text(text);
                        self.navigate_text(&t, window, cx);
                    }
                    crate::text_input::SubmitMod::Alt => self.open_text_in_new_tab(text, window, cx),
                }
            }
            AddressBarEvent::ForceSearch(text) => {
                self.omni_close(cx);
                let engine = cx.global::<AppState>().settings.search_engine();
                if let Some(r) = omnibox::force_search(text, &engine) {
                    self.navigate_text(r.url(), window, cx);
                }
            }
            AddressBarEvent::PasteAndGo(text) => {
                self.omni_close(cx);
                self.navigate_text(text, window, cx);
            }
            AddressBarEvent::ContextMenu(pos) => self.open_address_menu(*pos, window, cx),
            AddressBarEvent::LockClicked => {
                self.site_from_shield = false;
                self.toggle_site_info(window, cx);
            }
            AddressBarEvent::TranslateClicked => self.toggle_translate(window, cx),
            AddressBarEvent::Edited(q) => {
                self.focus.set_omnibox_editing(self.address_focused);
                self.omni_edited(q, cx)
            }
            AddressBarEvent::Nav(d) => self.omni_nav(*d, cx),
            AddressBarEvent::Dismissed => {
                // First Escape closes the suggestions only; the next one restores the committed
                // URL (the blur resets the draft) and returns focus to the page.
                let suggestions = self.address_focused && self.omni.as_ref().is_some_and(|o| !o.rows.is_empty());
                self.omni_close(cx);
                if !suggestions {
                    window.blur();
                    self.focus_content(window, cx);
                }
            }
            AddressBarEvent::Focused => {
                self.address_focused = true;
                self.text_field_focused(Region::Omnibox);
                self.focus.set_omnibox_editing(false);
            }
            AddressBarEvent::Blurred => {
                self.address_focused = false;
                self.focus.set_omnibox_editing(false);
                // Deferred so a click on a suggestion row is handled first.
                cx.defer_in(window, |this, _, cx| this.omni_close(cx));
                self.zen_maybe_hide(cx);
            }
        }
    }

    fn on_ntp_event(&mut self, _: &Entity<TextInput>, event: &TextInputEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            TextInputEvent::Submitted(text) => {
                if self.omni_accept_typed(Some(text), window, cx) {
                    self.ntp_input.update(cx, |i, cx| i.set_text("", cx));
                    return;
                }
                self.omni_close(cx);
                let text = text.clone();
                self.ntp_input.update(cx, |i, cx| i.set_text("", cx));
                // Another engine chosen in the field (D-035): searches go to it.
                match self.ntp_other_engine(cx).and_then(|e| omnibox::resolve(&omnibox::clean_paste(&text), &e)) {
                    Some(r) if Route::parse(&text).is_none() => self.navigate_text(r.url(), window, cx),
                    _ => self.navigate_text(&text, window, cx),
                }
            }
            TextInputEvent::SubmittedWith(text, m) => {
                self.omni_close(cx);
                let text = text.clone();
                self.ntp_input.update(cx, |i, cx| i.set_text("", cx));
                match m {
                    crate::text_input::SubmitMod::Ctrl => self.navigate_text(&ctrl_enter_text(&text), window, cx),
                    crate::text_input::SubmitMod::Alt => self.open_text_in_new_tab(&text, window, cx),
                }
            }
            TextInputEvent::SubmittedReverse(text) => {
                self.omni_close(cx);
                let engine = self.ntp_other_engine(cx).unwrap_or_else(|| cx.global::<AppState>().settings.search_engine());
                let target = omnibox::force_search(text, &engine);
                self.ntp_input.update(cx, |i, cx| i.set_text("", cx));
                if let Some(r) = target {
                    self.navigate_text(r.url(), window, cx);
                }
            }
            // Suggestions come from the default engine: none while the field uses another one.
            TextInputEvent::Changed(t) if self.ntp_focused && self.ntp_other_engine(cx).is_none() => self.omni_edited(t, cx),
            TextInputEvent::Cancelled => self.omni_close(cx),
            TextInputEvent::Focused => {
                self.ntp_focused = true;
                self.text_field_focused(Region::NewTabField);
            }
            TextInputEvent::Blurred => {
                self.ntp_focused = false;
                // Deferred so a click on a suggestion row is handled first.
                cx.defer_in(window, |this, _, cx| this.omni_close(cx));
            }
            _ => {}
        }
    }

    fn on_find_event(&mut self, _: &Entity<TextInput>, event: &TextInputEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            TextInputEvent::Changed(t) => self.find_text_changed(t, cx),
            TextInputEvent::Submitted(_) => self.find_step(true),
            TextInputEvent::SubmittedReverse(_) => self.find_step(false),
            TextInputEvent::SubmittedWith(..) => {}
            TextInputEvent::Cancelled => self.close_find(window, cx),
            TextInputEvent::Focused => {
                self.find_focused = true;
                self.text_field_focused(Region::Find);
            }
            TextInputEvent::Blurred => {
                self.find_focused = false;
                self.zen_maybe_hide(cx);
            }
        }
    }

    fn on_filter_event(&mut self, _: &Entity<TextInput>, event: &TextInputEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            TextInputEvent::Changed(_) => cx.notify(),
            TextInputEvent::Cancelled => {
                self.tab_filter.update(cx, |i, cx| i.set_text("", cx));
                self.focus_content(window, cx);
            }
            _ => {}
        }
    }

    // ---- engine events ---------------------------------------------------------------------

    pub(crate) fn on_engine_event(&mut self, event: EngineEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.views_pending.get_mut().event(&event, std::time::Instant::now()) {
            cx.notify();
        }
        if self.translate_event(&event, window, cx) {
            return;
        }
        match &event {
            EngineEvent::ContextMenuRequested { id, menu, info } => {
                self.on_context_menu(*id, *menu, info, window, cx);
                return;
            }
            EngineEvent::NavigationHistory { id, entries, current } => {
                self.on_navigation_history(*id, entries, *current, window, cx);
                return;
            }
            EngineEvent::PageSource { id, url, html } => {
                self.on_page_source(*id, url, html.clone(), window, cx);
                return;
            }
            EngineEvent::DevToolsClosed { id } => {
                if self.devtools.as_ref().is_some_and(|d| d.view == *id) {
                    self.devtools = None;
                    cx.notify();
                }
                return;
            }
            EngineEvent::ViewCreated(v) => {
                crate::permission_prompt::set_view_private(cx, *v, self.is_private());
                // A new view (first load, wake from sleep, after a crash) starts silent and
                // with sound on: a muted tab stays muted.
                if let Some(tid) = self.model.tab_by_view(*v).map(|t| t.id) {
                    let changed = self.set_tab_audible(tid, false);
                    if self.tab_ui.get(&tid).is_some_and(|u| u.muted) {
                        tracing::info!(view = ?v, "new view of a muted tab: sound off");
                        self.engine.send(EngineCommand::SetAudioMuted { id: *v, muted: true });
                    }
                    if changed {
                        cx.notify();
                    }
                }
            }
            EngineEvent::ViewClosed(v) => {
                crate::permission_prompt::view_closed(cx, *v);
                if let Some(tid) = self.model.tab_by_view(*v).map(|t| t.id)
                    && self.set_tab_audible(tid, false)
                {
                    cx.notify();
                }
            }
            EngineEvent::AudioStateChanged { id, audible } => {
                if let Some(tid) = self.model.tab_by_view(*id).map(|t| t.id)
                    && self.set_tab_audible(tid, *audible)
                {
                    cx.notify();
                }
            }
            EngineEvent::FaviconUrlChanged { id, url } => {
                if let Some(tab) = self.model.tab_by_view(*id).map(|t| t.id)
                    && self.favicon_urls.insert(tab, url.clone()).is_some_and(|old| old != *url)
                {
                    self.favicons.remove(&tab);
                    self.remember_page_icon(tab);
                    cx.notify();
                }
            }
            EngineEvent::AddressChanged { id, url } => {
                if let Some(tab) = self.model.tab_by_view(*id).map(|t| t.id)
                    && let Some(icon) = self.page_icons.get(&tab).and_then(|m| m.get(url)).cloned()
                {
                    match icon {
                        Some(img) => self.favicons.insert(tab, img),
                        None => self.favicons.remove(&tab),
                    };
                }
            }
            EngineEvent::FaviconImage { id, width, height, rgba } => {
                self.set_favicon(*id, *width, *height, rgba, cx);
                cx.notify();
                return;
            }
            _ => {}
        }
        match &event {
            EngineEvent::ViewClosed(v) if self.pending_close.remove(v) => {
                if self.pending_close.is_empty() {
                    self.finish_close(window, cx);
                }
                return;
            }
            EngineEvent::ContentFocused(view) => {
                tracing::debug!("content focused");
                // Reader view hides the page: a late focus answer for it (an overlay closing
                // gave the page focus a moment before the reader opened) goes back to the reader.
                if matches!(self.page(), Page::Reader) && self.active_view() == Some(*view) {
                    if self.overlays.live_count() == 0 {
                        self.reader_focus_now(window);
                    }
                    return;
                }
                if self.overlays.live_count() == 0 && self.customize_content_focused(window, cx) {
                    return;
                }
                // A click into the other pane of a split brings it forward.
                if self.overlays.live_count() == 0 {
                    self.split_focus_view(*view, window, cx);
                }
                // The page took focus. While an overlay is open it keeps focus however late
                // this arrives (no timer: the stack decides). Otherwise this is a real click on
                // the page, which also ends an omnibox edit.
                if self.overlays.live_count() == 0 {
                    if self.focus.content_focused_by_engine().is_none() {
                        let _ = self.focus.user(Region::Content);
                    }
                    window.blur();
                }
                return;
            }
            EngineEvent::Shortcut { chord, .. } => {
                tracing::debug!(?chord, "engine shortcut");
                if let Some(cmd) = shortcuts::command_for(*chord) {
                    self.run(cmd, window, cx);
                }
                return;
            }
            // A page can never open an internal address.
            EngineEvent::OpenUrl { url, .. } if veil_core::routes::is_internal_url(url) => return,
            EngineEvent::OpenUrl { url, disposition, .. } => {
                match disposition {
                    // Private windows keep popups as tabs of the same window (same context).
                    OpenDisposition::NewWindow if !self.is_private() => app::open_browser_window(cx, WindowInit::Urls(vec![url.clone()])),
                    d => {
                        let foreground = matches!(d, OpenDisposition::ForegroundTab | OpenDisposition::NewWindow);
                        let cmds = self.model.open(url, OpenPosition::AfterActive, foreground).1;
                        self.send(cmds);
                        self.model_changed(window, cx);
                    }
                }
                return;
            }
            EngineEvent::BlockedRequests { id, count } => {
                tracing::debug!(?id, count, "blocked requests");
                if let Some(tid) = self.model.tab_by_view(*id).map(|t| t.id) {
                    self.tab_ui.entry(tid).or_default().blocked_requests = *count;
                    cx.notify();
                }
            }
            EngineEvent::RequestsBlocked { id, items } => {
                if let Some(url) = self.model.tab_by_view(*id).map(|t| t.url.clone()) {
                    crate::receipt::record(cx, self.is_private(), &url, items);
                }
            }
            EngineEvent::FullscreenChanged { fullscreen, .. } => {
                self.page_fullscreen = *fullscreen;
                cx.notify();
                return;
            }
            EngineEvent::FindResult { id, count, active_ordinal, final_update } => {
                if let Some(tid) = self.model.tab_by_view(*id).map(|t| t.id) {
                    let ui = self.tab_ui.entry(tid).or_default();
                    if *count >= 0 {
                        ui.find_count = *count;
                    }
                    if *active_ordinal > 0 || *count == 0 {
                        ui.find_ordinal = *active_ordinal;
                    }
                    // Matches but none active: select the first one, once per query.
                    let prime = *final_update && ui.find_count > 0 && ui.find_ordinal <= 0 && !ui.find_primed && ui.find_open;
                    if prime {
                        ui.find_primed = true;
                        let text = ui.find_text.clone();
                        self.engine.send(EngineCommand::Find { id: *id, text, forward: true, match_case: false, find_next: true });
                    }
                    cx.notify();
                }
                return;
            }
            EngineEvent::PermissionBlocked { id, permissions, .. } => {
                if let Some(tid) = self.model.tab_by_view(*id).map(|t| t.id) {
                    let ui = self.tab_ui.entry(tid).or_default();
                    for p in permissions {
                        if !ui.blocked.contains(p) {
                            ui.blocked.push(*p);
                        }
                    }
                    cx.notify();
                }
                return;
            }
            EngineEvent::LoadingStateChanged { id, loading: true, .. } => {
                let tid = self.model.tab_by_view(*id).map(|t| t.id);
                if let Some(ui) = tid.and_then(|t| self.tab_ui.get_mut(&t)) {
                    // The count restarts with the page: the engine sends `BlockedRequests {0}` on
                    // a main-frame navigation. Zeroing it here as well raced with the first blocks
                    // of the new page (and with later loads inside it), so the panel showed 0
                    // while the log counted 14.
                    ui.blocked.clear();
                }
            }
            EngineEvent::RendererTerminated { id, reason } => {
                tracing::warn!(?id, ?reason, "renderer terminated");
                if let Some(tid) = self.model.tab_by_view(*id).map(|t| t.id) {
                    self.set_tab_audible(tid, false);
                }
            }
            EngineEvent::LoadError { id, code, .. } => {
                tracing::info!(?id, code, "load error");
            }
            _ => {}
        }

        // A page that finishes loading behind another tab is marked unread.
        if let EngineEvent::LoadingStateChanged { id, loading: false, .. } = &event
            && let Some(tid) = self.model.tab_by_view(*id).map(|t| t.id)
            && self.model.active_id() != Some(tid)
        {
            self.tab_ui.entry(tid).or_default().unread = true;
        }
        let changed = self.model.apply_event(&event);

        // History (non-private profiles, http(s) only).
        if matches!(self.model.storage(), StorageContext::Profile(_)) {
            let storage = cx.global::<AppState>().storage.clone();
            if let Some(storage) = storage {
                match &event {
                    EngineEvent::LoadingStateChanged { id, loading: false, .. } => {
                        if let Some(t) = self.model.tab_by_view(*id).filter(|t| is_http(&t.url)) {
                            storage.record_visit(&t.url, &t.title);
                        }
                    }
                    EngineEvent::TitleChanged { id, .. } => {
                        if let Some(t) = self.model.tab_by_view(*id).filter(|t| is_http(&t.url) && !t.title.is_empty()) {
                            storage.update_title(&t.url, &t.title);
                        }
                    }
                    _ => {}
                }
            }
        }

        if changed {
            self.model_changed(window, cx);
        }
    }

    // ---- closing ---------------------------------------------------------------------------

    /// `on_window_should_close` hook: true only once the window may be destroyed.
    fn request_close(&mut self, cx: &mut Context<Self>) -> bool {
        self.start_closing(cx);
        self.close_ready
    }

    fn start_closing(&mut self, cx: &mut Context<Self>) {
        if self.closing {
            return;
        }
        self.closing = true;
        if let Some(p) = self.popup.take()
            && let Some(page) = p.page
        {
            self.engine.send(EngineCommand::ContextMenuAction { menu: page.menu, action: veil_engine::ContextMenuAction::Dismiss });
        }
        // Snapshot BEFORE any view closes: this is what the next launch restores.
        self.closing_snapshot = self.model.snapshot().filter(|s| !s.tabs.is_empty());
        let me = self.window_id;
        let private = self.is_private();
        let (others_live, normal_others_live) = {
            let state = cx.global::<AppState>();
            let live: Vec<_> = state
                .windows
                .iter()
                .filter(|w| AnyWindowHandle::from(**w).window_id() != me)
                .filter_map(|w| w.read(cx).ok())
                .filter(|bw| !bw.is_closing())
                .collect();
            (!live.is_empty(), live.iter().any(|bw| !bw.is_private()))
        };
        if !private && !normal_others_live {
            // Last normal window: persist the session now (private windows are never part of
            // it), even if a private window keeps the application running.
            let mut snaps = app::collect_snapshots(cx, true, Some(me));
            snaps.extend(self.closing_snapshot.clone());
            app::save_session(cx, snaps);
        }
        if !others_live {
            // Last window: close everything, quit on AllViewsClosed.
            cx.global_mut::<AppState>().quitting = true;
            self.engine.send(EngineCommand::CloseAll);
        } else {
            let views: Vec<ViewId> = self.model.tabs().iter().filter_map(|t| t.view).collect();
            for v in &views {
                self.engine.send(EngineCommand::CloseView(*v));
            }
            self.pending_close = views.into_iter().collect();
            if self.pending_close.is_empty() {
                self.close_ready = true;
                self.unregister(cx);
                app::mark_session_dirty(cx);
            }
        }
        cx.notify();
    }

    fn finish_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_ready = true;
        self.unregister(cx);
        app::mark_session_dirty(cx);
        window.remove_window();
    }

    fn unregister(&self, cx: &mut Context<Self>) {
        #[cfg(feature = "ui-test-hooks")]
        crate::test_hooks::forget(&self.test_key());
        let me = self.window_id;
        cx.global_mut::<AppState>().windows.retain(|w| AnyWindowHandle::from(*w).window_id() != me);
        // The private Privacy Receipt is memory-only and ends with the last private window.
        if self.is_private() {
            let windows = cx.global::<AppState>().windows.clone();
            let other_private = windows.iter().any(|w| w.read(cx).is_ok_and(|bw| bw.is_private()));
            if !other_private {
                crate::receipt::clear(cx, true);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ctrl_enter_wraps_bare_words_only() {
        assert_eq!(ctrl_enter_text("example"), "https://www.example.com");
        assert_eq!(ctrl_enter_text("  example "), "https://www.example.com");
        assert_eq!(ctrl_enter_text("a.b"), "a.b");
        assert_eq!(ctrl_enter_text("two words"), "two words");
    }

    #[test]
    fn zoom_math() {
        assert_eq!(zoom_percent(0.0), 100);
        assert_eq!(zoom_percent(0.5), 110);
        assert_eq!(zoom_percent(-0.5), 91);
        assert_eq!(round_zoom(9.0), ZOOM_LIMIT);
        assert_eq!(round_zoom(-9.0), -ZOOM_LIMIT);
        assert_eq!(round_zoom(0.6), 0.5);
    }

    #[test]
    fn error_classes() {
        assert_eq!(error_copy(-202), "Your connection to this site isn't private");
        assert_eq!(error_copy(-299), "Your connection to this site isn't private");
        assert_eq!(error_copy(-105), "Site can't be reached");
        assert_eq!(error_copy(-137), "Site can't be reached");
        assert_eq!(error_copy(-106), "You're offline");
        assert_eq!(error_copy(-7), "Site can't be reached");
        assert_eq!(error_copy(-2), "This page couldn't load");
        for code in [-2, -7, -100, -102, -105, -106, -202, -310] {
            let t = error_help(code, "example.com");
            assert!(t.ends_with('.') && !t.contains("ERR_"), "{t}");
        }
    }
}
