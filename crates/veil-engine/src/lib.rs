//! VEIL engine contract.
//!
//! The UI never touches engine objects. It sends [`EngineCommand`]s through an
//! [`EngineHandle`] and receives [`EngineEvent`]s on a channel. An engine backend
//! (today: `veil-cef`) owns every engine object on its own thread(s).
//!
//! This keeps thread ownership explicit (CEF objects live only on the CEF UI
//! thread; GPUI entities live only on the main thread) and keeps a future Servo
//! backend possible without rewriting the interface.
//!
//! Changes here are architectural changes: both the UI and the engine side depend on them.

#![forbid(unsafe_code)]

use std::fmt;

/// Identifies one browsing view (one tab's web contents). Assigned by the UI,
/// never reused within a process lifetime.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ViewId(pub u64);

impl fmt::Debug for ViewId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "View#{}", self.0)
    }
}

/// Native parent window handle (HWND on Windows) as an integer, so this crate
/// stays free of platform types.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct NativeWindow(pub isize);

/// Rectangle in *physical* pixels, relative to the parent window's client area.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PhysicalRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl PhysicalRect {
    pub fn is_empty(&self) -> bool {
        self.width <= 0 || self.height <= 0
    }
}

/// Storage context a view belongs to. Profiles isolate storage; private contexts
/// are in-memory and discarded when their last view closes.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum StorageContext {
    /// A persistent profile, identified by its directory name under the user-data root.
    Profile(String),
    /// An ephemeral in-memory context. Views sharing the same id share cookies.
    Private(u32),
}

#[derive(Clone, Debug)]
pub struct CreateView {
    pub id: ViewId,
    pub parent: NativeWindow,
    pub bounds: PhysicalRect,
    pub url: String,
    pub visible: bool,
    pub storage: StorageContext,
}

/// Commands from the UI to the engine. Every command is a typed, validated
/// action; there is no string-eval path.
#[derive(Clone, Debug)]
pub enum EngineCommand {
    CreateView(CreateView),
    Navigate { id: ViewId, url: String },
    GoBack(ViewId),
    GoForward(ViewId),
    Reload { id: ViewId, ignore_cache: bool },
    Stop(ViewId),
    SetBounds { id: ViewId, bounds: PhysicalRect },
    SetVisible { id: ViewId, visible: bool },
    /// Give keyboard focus to the web contents.
    Focus(ViewId),
    /// Remove keyboard focus from the web contents (UI takes focus).
    Blur(ViewId),
    /// Zoom level, Chromium scale (0.0 = 100%, each step ~= 20%).
    SetZoom { id: ViewId, level: f64 },
    Find { id: ViewId, text: String, forward: bool, match_case: bool, find_next: bool },
    StopFinding { id: ViewId, clear_selection: bool },
    ShowDevTools(ViewId),
    /// Show DevTools for `id` docked inside the VEIL window as a child of `parent`
    /// at `bounds` (physical px, client coordinates of `parent`). Re-sending updates
    /// the bounds. `inspect` selects the element at that view-relative point.
    ShowDevToolsDocked { id: ViewId, parent: NativeWindow, bounds: PhysicalRect, inspect: Option<(i32, i32)> },
    /// Move/resize a docked DevTools panel.
    SetDevToolsBounds { id: ViewId, bounds: PhysicalRect },
    CloseDevTools(ViewId),
    /// Ask for the back/forward list (`NavigationHistory` answers).
    GetNavigationHistory(ViewId),
    /// Jump `offset` entries in the back/forward list (negative = back).
    GoToHistoryOffset { id: ViewId, offset: i32 },
    /// "Save page as…" (native dialog of the engine; the page is saved locally only).
    SavePage(ViewId),
    /// Ask for the main frame's current document as HTML (reader mode, D-030).
    /// The engine serializes the live DOM; nothing is fetched again. Answered by
    /// `PageSource`, at most once; no answer if the view is gone.
    GetPageSource(ViewId),
    /// Clear engine-held browsing data of one storage context. Answered by
    /// `BrowsingDataCleared` with the same `request`.
    ClearBrowsingData { storage: StorageContext, spec: ClearDataSpec, request: u64 },
    /// "Forget me when I close this site" (D-034): deletes the cookies of `host`, its
    /// subdomains and its parent domains, and the site storage of `https://host`, `http://host`,
    /// their `www.` form and `origins` (`scheme://host[:port]` the UI saw open) in `storage`.
    /// Storage needs a live view of the context: without one it is cleared when the next view
    /// of the context is created.
    ForgetSite { storage: StorageContext, host: String, origins: Vec<String> },
    /// Page translation (D-036): read a text sample and the declared language of the main
    /// frame's document. Answered by `PageLanguage` (no answer for a page without a body).
    DetectLanguage(ViewId),
    /// Translate the main frame's document on this computer with `models` (one, or two through
    /// English, in order), installed under the engine's models folder. The text is read from
    /// the page, translated by the hidden translation engine view and written back in place,
    /// in parts. Progress and the end come as `TranslateStatus`.
    TranslatePage { id: ViewId, models: Vec<TranslationModel> },
    /// Put the original text back (after `TranslatePage`).
    ShowOriginal(ViewId),
    /// Answer a `ContextMenuRequested`. Must be sent exactly once per menu.
    ContextMenuAction { menu: ContextMenuId, action: ContextMenuAction },
    Print(ViewId),
    SetAudioMuted { id: ViewId, muted: bool },
    CloseView(ViewId),
    /// Close every view and report [`EngineEvent::AllViewsClosed`].
    CloseAll,
    /// Replace the set of browser shortcuts intercepted while web content has
    /// focus (reported as [`EngineEvent::Shortcut`]; the page never sees them).
    SetShortcuts(Vec<KeyChord>),
    /// Answer a `DownloadRequested`: write to `path` (absolute; the UI picks a
    /// unique name in the downloads folder or asks the user).
    StartDownload { download: DownloadId, path: String },
    PauseDownload(DownloadId),
    ResumeDownload(DownloadId),
    /// Cancels a requested or running download (partial file removed by the engine).
    CancelDownload(DownloadId),
    /// Answer a `PermissionRequested`. `allow == false` denies all requested permissions.
    RespondPermission { request: PermissionRequestId, allow: bool },
    /// Apply privacy configuration to all existing and future storage contexts.
    SetPrivacy(PrivacyConfig),
    /// Shields (D-033): per-site protections, resolved by the UI from its settings. Applies to
    /// every storage context and every page from its next load (open pages: after a reload).
    SetShields(ShieldsConfig),
    /// Rectangles (physical px, relative to the view's own origin) where UI
    /// overlays sit above this view. The engine stops the view from receiving
    /// input there (window region on Windows) so the overlay gets the clicks.
    /// An empty list restores the full view.
    SetOcclusion { id: ViewId, rects: Vec<PhysicalRect> },
    /// While a transient UI surface (menu, popover, palette, modal) is open the view takes no
    /// mouse/keyboard input at all: a click outside the menu over the page reaches the UI
    /// (which dismisses the menu) instead of activating the page (Obsidian PDR §6).
    SetViewInputEnabled { id: ViewId, enabled: bool },
}

/// Coarse view lifecycle reported by the engine (the tab model layers its own
/// richer lifecycle -- Unloaded/Frozen/Discarded -- on top of this).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RendererTermination {
    Abnormal,
    Killed,
    Crashed,
    OutOfMemory,
    Other,
}

/// Browser-level keyboard shortcuts intercepted while web content has focus.
/// The engine only reports them; the UI decides what they do.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct KeyChord {
    pub key: u32, // Windows virtual-key code
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenDisposition {
    ForegroundTab,
    BackgroundTab,
    NewWindow,
}

/// Website permission kinds the engine can report. Engine-specific kinds that
/// have no mapping are reported as `Other` with the backend's raw value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Permission {
    Camera,
    Microphone,
    ScreenCapture,
    Geolocation,
    Notifications,
    ClipboardRead,
    Midi,
    LocalFonts,
    StorageAccess,
    PointerLock,
    KeyboardLock,
    WindowManagement,
    FileSystemAccess,
    LocalNetwork,
    Sensors,
    ProtectedMedia,
    Downloads,
    IdleDetection,
    Other(u32),
}

#[derive(Clone, Debug)]
pub enum EngineEvent {
    ViewCreated(ViewId),
    AddressChanged { id: ViewId, url: String },
    TitleChanged { id: ViewId, title: String },
    FaviconUrlChanged { id: ViewId, url: Option<String> },
    /// Decoded favicon for the view's current page (requested by the engine after
    /// `FaviconUrlChanged`; largest available ≤ 64×64 px, straight (non-premultiplied) RGBA8).
    /// Private contexts: delivered in memory only; the UI must never persist it.
    FaviconImage { id: ViewId, width: u32, height: u32, rgba: std::sync::Arc<[u8]> },
    LoadingStateChanged { id: ViewId, loading: bool, can_go_back: bool, can_go_forward: bool },
    LoadProgress { id: ViewId, progress: f64 },
    LoadError { id: ViewId, code: i32, text: String, url: String },
    StatusMessage { id: ViewId, text: Option<String> },
    FullscreenChanged { id: ViewId, fullscreen: bool },
    FindResult { id: ViewId, count: i32, active_ordinal: i32, final_update: bool },
    /// A page asked to open a URL in a new tab/window (target=_blank, middle click).
    OpenUrl { opener: ViewId, url: String, disposition: OpenDisposition },
    /// Web content had focus and the user pressed a browser shortcut.
    Shortcut { id: ViewId, chord: KeyChord },
    /// The web contents took keyboard focus (e.g. user clicked into the page).
    ContentFocused(ViewId),
    /// A media element of the page (any frame) started or stopped playing sound: playing,
    /// not muted, volume above zero. Web Audio is not seen. Reported only on change.
    AudioStateChanged { id: ViewId, audible: bool },
    /// The page started or stopped using the camera or microphone.
    MediaCaptureChanged { id: ViewId, capturing: bool },
    /// The page (any frame) holds text the user typed into a form field or editable area
    /// that is still there; `false` once the fields are empty again or a new document
    /// loads. Checked on input and when the page is hidden.
    TypedInputChanged { id: ViewId, typed: bool },
    /// A site requested permissions and the engine denied them (default-deny
    /// policy; the per-site prompt flow is a future contract extension).
    PermissionBlocked { id: ViewId, origin: String, permissions: Vec<Permission> },
    /// Running count of requests blocked by the [`RequestFilter`] for the
    /// view's current page (reset on main-frame navigation). Coalesced.
    BlockedRequests { id: ViewId, count: u32 },
    /// Details of requests the [`RequestFilter`] blocked, for the Privacy Receipt (spec A9.9).
    /// Host and resource kind only, never the full URL. Coalesced (at most ~2/s per view).
    RequestsBlocked { id: ViewId, items: Vec<BlockedItem> },

    // --- Downloads (D-014). The engine never chooses a path or opens a file. ---
    /// A download wants to start. Nothing is written until the UI answers with
    /// `StartDownload` (absolute target path) or `CancelDownload`.
    DownloadRequested { download: DownloadId, view: Option<ViewId>, url: String, suggested_name: String, mime: String, total_bytes: Option<u64> },
    /// Progress/state change (coalesced: at most ~4/s per download plus every state change).
    DownloadUpdated { download: DownloadId, state: DownloadState, received_bytes: u64, total_bytes: Option<u64>, bytes_per_sec: u64, path: Option<String> },

    // --- Page context menu (D-016). The engine shows no native menu. ---
    ContextMenuRequested { id: ViewId, menu: ContextMenuId, info: Box<ContextMenuInfo> },
    /// Docked DevTools were closed (by the user inside DevTools or because the view closed).
    DevToolsClosed { id: ViewId },
    /// Answer to `ClearBrowsingData`. `failed` names categories that could not be cleared
    /// (or not for the requested time range); empty = everything requested was cleared.
    BrowsingDataCleared { request: u64, failed: Vec<String> },
    /// Answer to `GetNavigationHistory`. `current` indexes `entries`.
    NavigationHistory { id: ViewId, entries: Vec<HistoryEntry>, current: usize },
    /// Answer to `GetPageSource`: the main frame's URL and serialized document.
    PageSource { id: ViewId, url: String, html: String },
    /// Answer to `DetectLanguage`: the document's `lang` attribute (may be empty) and up to
    /// 4000 characters of its visible text, for language detection on this computer.
    PageLanguage { id: ViewId, url: String, declared: String, sample: String },
    /// Page translation progress (D-036).
    TranslateStatus { id: ViewId, status: TranslateStatus },

    // --- Permission prompts (D-015). ---
    /// A site asks for permissions. The engine holds the request until
    /// `RespondPermission` or until it is cancelled (`PermissionRequestDismissed`).
    PermissionRequested { request: PermissionRequestId, id: ViewId, origin: String, permissions: Vec<Permission> },
    /// The request went away (navigation, tab closed, page withdrew it).
    PermissionRequestDismissed { request: PermissionRequestId },
    RendererTerminated { id: ViewId, reason: RendererTermination },
    ViewClosed(ViewId),
    AllViewsClosed,
    /// URLs handed to VEIL from outside (command line of this launch, or of a second launch
    /// relayed to the running instance; D-020). Validated by the engine: http(s), file and
    /// veil:// only. Opened by the UI in new tabs of the most recent window.
    ExternalOpen { urls: Vec<String> },
    /// A page asked for Widevine (`navigator.requestMediaKeySystemAccess`) while protected
    /// content is off (D-038), so it was told the key system is not supported. `host` is the
    /// top-level page's host. Sent at most once per frame script context, so it can repeat;
    /// the UI deduplicates and decides whether to mention it.
    ProtectedContentRequested { id: ViewId, host: String },
}

// ---------------------------------------------------------------------------
// Privacy hooks (Phase 3)
// ---------------------------------------------------------------------------

/// Resource type of a network request, as far as the engine can tell.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ResourceKind {
    Document,
    Subdocument,
    Stylesheet,
    Script,
    Image,
    Font,
    Media,
    Xhr,
    Fetch,
    Ping,
    WebSocket,
    Other,
}

/// A network request about to be issued by web content.
#[derive(Clone, Copy, Debug)]
pub struct RequestInfo<'a> {
    pub url: &'a str,
    /// URL of the top-level document (first party), if known.
    pub first_party_url: Option<&'a str>,
    pub kind: ResourceKind,
    /// The page's tracker protection (D-033). `Off` is never passed (nothing is checked);
    /// `Standard` lets requests to the page's own site through.
    pub level: TrackerLevel,
}

/// One translation model for `TranslatePage`: its folder under the models folder (`en-it`),
/// languages and file names in load order (model, lexicon, vocabularies).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TranslationModel {
    pub key: String,
    pub from: String,
    pub to: String,
    pub files: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TranslateStatus {
    /// `done` of `total` text blocks translated and written back.
    Working { done: usize, total: usize },
    Done,
    /// The page has no text to translate.
    Empty,
    Failed(String),
    /// `ShowOriginal` put the original text back.
    Original,
}

/// One blocked request as reported to the UI: the request's host (no path, no query).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BlockedItem {
    pub host: String,
    pub kind: ResourceKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FilterDecision {
    Allow,
    Block,
}

/// Request filter consulted by the engine for every subresource and subframe
/// request (never for the top-level document the user navigated to).
/// Called on engine IO threads: must be fast, non-blocking and thread-safe.
pub trait RequestFilter: Send + Sync + 'static {
    fn check(&self, request: &RequestInfo<'_>) -> FilterDecision;

    /// Element-hiding rules for a page (cosmetic filtering, D-033): CSS selectors specific to
    /// `url` plus generic ones that are not class or id selectors. `None` when cosmetic
    /// filtering does not apply to the page.
    fn cosmetic(&self, url: &str) -> Option<Cosmetic> {
        let _ = url;
        None
    }

    /// Generic hiding selectors matching the class names and ids used in the page's `html`,
    /// minus the page's `exceptions` (from [`Cosmetic::exceptions`]).
    fn hidden_selectors(&self, html: &str, exceptions: &[String]) -> Vec<String> {
        let _ = (html, exceptions);
        Vec::new()
    }
}

/// Element-hiding rules for one page.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Cosmetic {
    /// Selectors to hide (`display: none !important`).
    pub hide: Vec<String>,
    /// Class and id selectors excepted on this page (pass back to `hidden_selectors`).
    pub exceptions: Vec<String>,
    /// A `$generichide` exception: do not look up generic class and id rules.
    pub generichide: bool,
}

// ---- Shields (D-033) ------------------------------------------------------------------------

/// Tracker and ad blocking strength for a site.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TrackerLevel {
    /// Nothing is blocked or hidden.
    Off,
    /// Third-party trackers and ads are blocked, and ads are hidden; requests to the site's own
    /// domain are allowed (fewer broken sites).
    #[default]
    Standard,
    /// Also blocks matching requests to the site's own domain.
    Aggressive,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum CookiePolicy {
    AllowAll,
    /// Cookies of other sites embedded in the page are blocked.
    #[default]
    BlockCrossSite,
    /// No cookies at all, the site's own included.
    BlockAll,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum FingerprintLevel {
    Off,
    /// Canvas, WebGL and audio readouts get a small per-site, per-session variation and the
    /// processor count is varied: a stable identifier across sites cannot be built from them.
    #[default]
    Standard,
    /// Standard plus generic graphics card names and fixed hardware values.
    Strict,
}

/// The protections in force on one site.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SiteShields {
    pub trackers: TrackerLevel,
    /// Load `http://` pages of the site over `https://`, back to `http://` when the site has no
    /// working HTTPS.
    pub https_upgrade: bool,
    pub block_scripts: bool,
    pub cookies: CookiePolicy,
    pub fingerprinting: FingerprintLevel,
}

impl Default for SiteShields {
    fn default() -> Self {
        Self {
            trackers: TrackerLevel::Standard,
            https_upgrade: true,
            block_scripts: false,
            cookies: CookiePolicy::BlockCrossSite,
            fingerprinting: FingerprintLevel::Standard,
        }
    }
}

impl SiteShields {
    /// Shields down: every protection off for the site (cross-site cookies stay blocked: that is
    /// the browser-wide setting).
    pub const DOWN: SiteShields = SiteShields {
        trackers: TrackerLevel::Off,
        https_upgrade: false,
        block_scripts: false,
        cookies: CookiePolicy::BlockCrossSite,
        fingerprinting: FingerprintLevel::Off,
    };
}

/// Every site's protections: defaults plus per-host entries. An entry applies to its host and
/// that host's subdomains; the longest matching entry wins.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ShieldsConfig {
    pub defaults: SiteShields,
    /// (lowercase host without port, protections).
    pub sites: Vec<(String, SiteShields)>,
}

impl ShieldsConfig {
    /// The protections for `host` (lowercase, no port).
    pub fn for_host(&self, host: &str) -> SiteShields {
        let host = host.trim_end_matches('.');
        let mut best: Option<(usize, SiteShields)> = None;
        for (h, s) in &self.sites {
            let matches = host == h || host.strip_suffix(h.as_str()).is_some_and(|rest| rest.ends_with('.'));
            if matches && best.is_none_or(|(len, _)| h.len() > len) {
                best = Some((h.len(), *s));
            }
        }
        best.map_or(self.defaults, |(_, s)| s)
    }

    /// The protections for the page at `url` (defaults when it has no host).
    pub fn for_url(&self, url: &str) -> SiteShields {
        url_host(url).map_or(self.defaults, |h| self.for_host(&h))
    }
}

/// Lowercase host of an absolute URL: no scheme, userinfo, port, path or query.
pub fn url_host(url: &str) -> Option<String> {
    let rest = url.split_once("://")?.1;
    let auth = rest.split(['/', '?', '#']).next()?;
    let auth = auth.rsplit('@').next()?;
    let host = if let Some(v6) = auth.strip_prefix('[') { v6.split(']').next()? } else { auth.split(':').next()? };
    let host = host.trim_end_matches('.');
    (!host.is_empty()).then(|| host.to_ascii_lowercase())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum WebRtcIpPolicy {
    /// Chromium default: may expose local interface addresses.
    Default,
    /// Only the default public interface; no local addresses (recommended).
    #[default]
    DefaultPublicInterfaceOnly,
    /// Only proxied UDP/TCP (breaks most WebRTC unless a proxy is used).
    DisableNonProxiedUdp,
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub enum DnsOverHttps {
    /// Use the system resolver.
    #[default]
    Off,
    /// DoH with fallback to the system resolver.
    Automatic { template: String },
    /// DoH only; resolution fails if the DoH server is unreachable.
    Secure { template: String },
}

/// Browser-level privacy configuration applied to every storage context.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PrivacyConfig {
    /// Upgrade navigations to HTTPS and show an interstitial before plain HTTP.
    pub https_only: bool,
    pub block_third_party_cookies: bool,
    pub webrtc_ip_policy: WebRtcIpPolicy,
    pub dns_over_https: DnsOverHttps,
}

impl Default for PrivacyConfig {
    fn default() -> Self {
        Self {
            https_only: false,
            block_third_party_cookies: true,
            webrtc_ip_policy: WebRtcIpPolicy::DefaultPublicInterfaceOnly,
            dns_over_https: DnsOverHttps::Off,
        }
    }
}

/// Engine-assigned id of an open page context menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ContextMenuId(pub u64);

/// Page-level actions the engine performs for a context menu. Link/image/selection
/// actions that the UI can do itself (open in tab, copy URL, search) are not here:
/// the UI answers `Dismiss` and performs them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContextMenuAction {
    Dismiss,
    Back,
    Forward,
    Reload,
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    Delete,
    SelectAll,
    Print,
    ViewSource,
    /// Open docked DevTools inspecting the element under the menu point (the UI
    /// follows up with `ShowDevToolsDocked { inspect: Some(point) }`).
    Inspect,
    /// Download the media/link URL of the menu (`DownloadRequested` follows).
    SaveLinkOrMedia,
    /// Paste without formatting (Ctrl+Shift+V).
    PasteAsPlainText,
    /// Copy the image under the pointer (pixels) to the clipboard.
    CopyImage,
    /// Replace the misspelled word with `ContextMenuInfo::suggestions[i]`.
    ReplaceMisspelling(u8),
    /// Add the misspelled word to the custom dictionary.
    AddToDictionary,
}

/// Engine-side data of "Clear browsing data" (spec A9.10). History and download
/// records live in veil-storage and are cleared there by the UI.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ClearDataSpec {
    /// Only data created at or after this Unix time (ms). `None` = all time.
    pub since_unix_ms: Option<i64>,
    /// Cookies and site storage (may sign the user out).
    pub cookies_and_site_data: bool,
    /// HTTP cache.
    pub cache: bool,
    /// Site permission decisions stored by the engine.
    pub site_permissions: bool,
}

/// One entry of a view's back/forward list.
#[derive(Clone, Debug)]
pub struct HistoryEntry {
    pub title: String,
    pub url: String,
}

/// What was under the pointer when the page context menu was requested.
#[derive(Clone, Debug, Default)]
pub struct ContextMenuInfo {
    /// View-relative physical px.
    pub x: i32,
    pub y: i32,
    pub page_url: String,
    pub link_url: Option<String>,
    /// Image/video/audio source URL.
    pub media_url: Option<String>,
    pub is_image: bool,
    pub selection_text: String,
    pub is_editable: bool,
    pub can_undo: bool,
    pub can_redo: bool,
    pub can_cut: bool,
    pub can_copy: bool,
    pub can_paste: bool,
    pub can_delete: bool,
    pub can_select_all: bool,
    pub can_go_back: bool,
    pub can_go_forward: bool,
    /// Misspelled word under the pointer (editable fields), empty otherwise.
    pub misspelled_word: String,
    /// Spelling suggestions for `misspelled_word` (at most 5).
    pub suggestions: Vec<String>,
    /// Image alt/title text.
    pub title_text: String,
    /// Visible text of the link under the pointer.
    pub link_text: String,
}

/// Engine-assigned download id, unique per process lifetime.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DownloadId(pub u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DownloadState {
    InProgress,
    Paused,
    Complete,
    Cancelled,
    /// Network/disk error or blocked by the engine's safety checks.
    Interrupted,
}

/// Engine-assigned id of a pending permission prompt.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PermissionRequestId(pub u64);

/// Handle used by the UI to talk to the engine. Cheap to clone, `Send + Sync`.
pub trait EngineHandle: Send + Sync + 'static {
    fn send(&self, command: EngineCommand);
}

/// Channel pair returned by an engine backend at startup.
pub type EventReceiver = async_channel::Receiver<EngineEvent>;
pub type EventSender = async_channel::Sender<EngineEvent>;

/// Event queue. Deliberately unbounded (see DECISIONS.md D-006): the engine thread
/// must never block on the UI thread (deadlock risk) and lifecycle events must
/// never be dropped. Backpressure is applied at the source instead: backends
/// coalesce high-frequency events (progress, status) before sending.
pub fn event_channel() -> (EventSender, EventReceiver) {
    async_channel::unbounded()
}

#[cfg(test)]
mod shields_tests {
    use super::*;

    #[test]
    fn longest_matching_site_wins() {
        let aggressive = SiteShields { trackers: TrackerLevel::Aggressive, ..SiteShields::default() };
        let cfg = ShieldsConfig {
            defaults: SiteShields::default(),
            sites: vec![("example.com".into(), SiteShields::DOWN), ("news.example.com".into(), aggressive)],
        };
        assert_eq!(cfg.for_host("example.com"), SiteShields::DOWN);
        assert_eq!(cfg.for_host("www.example.com"), SiteShields::DOWN);
        assert_eq!(cfg.for_host("a.news.example.com"), aggressive);
        assert_eq!(cfg.for_host("notexample.com"), SiteShields::default());
        assert_eq!(cfg.for_url("https://News.Example.com:8443/x?y"), aggressive);
        assert_eq!(cfg.for_url("about:blank"), SiteShields::default());
    }

    #[test]
    fn hosts_of_urls() {
        assert_eq!(url_host("https://Ads.Example.COM:8080/a/b?q=1#x").as_deref(), Some("ads.example.com"));
        assert_eq!(url_host("http://u:p@t.net/x").as_deref(), Some("t.net"));
        assert_eq!(url_host("https://[::1]:80/").as_deref(), Some("::1"));
        assert_eq!(url_host("data:text/plain,hi"), None);
    }
}

/// Command-line switch of a VEIL restart (D-038): `--veil-wait-pid=<pid>` makes the new browser
/// process wait (at most ~30 s) for the old one to exit before its engine starts.
pub const WAIT_PID_SWITCH: &str = "--veil-wait-pid";
