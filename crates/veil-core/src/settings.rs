//! User settings (TOML). Every field has a default so unknown or missing keys
//! never fail loading; an unparseable file is preserved as `settings.toml.bad`.

use crate::omnibox::{builtin_engines, SearchEngine};
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Startup {
    #[default]
    RestoreSession,
    NewTab,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Layout {
    /// Obsidian PDR Â§9: horizontal tabs + workspace sidebar is the default for NEW profiles.
    /// Profiles created before keep their layout (see `Settings::load_for_profile`).
    #[default]
    Horizontal,
    Vertical,
    Zen,
    /// Single toolbar (redesign PRD, phase 3): back / forward / reload, the address bar and the
    /// window controls sit at the top of the sidebar and the toolbar row is gone. Renaissance
    /// shell only; the classic chrome draws it as `Vertical`.
    Single,
}

impl Layout {
    /// Tabs in a vertical sidebar.
    pub fn has_sidebar(self) -> bool {
        matches!(self, Layout::Vertical | Layout::Single)
    }

    /// The layout the classic chrome draws (it has no single toolbar).
    pub fn classic(self) -> Layout {
        if self == Layout::Single { Layout::Vertical } else { self }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PrivacyMode {
    /// Balanced protection and compatibility.
    #[default]
    Standard,
    /// HTTPS-only + every protection on; some sites may break.
    Strict,
    /// Individual protections as configured below.
    Custom,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DohMode {
    #[default]
    Off,
    Automatic,
    Secure,
}

/// Privacy settings. In `Standard`/`Strict` mode the individual toggles are
/// ignored and the mode's fixed policy applies (see [`Settings::privacy_config`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PrivacySettings {
    pub mode: PrivacyMode,
    pub https_only: bool,
    pub block_third_party_cookies: bool,
    pub hide_local_ip_webrtc: bool,
    pub content_blocking: bool,
    /// Hosts where content blocking is disabled (lowercase, no scheme).
    pub blocking_exceptions: Vec<String>,
    pub doh_mode: DohMode,
    /// DoH server template (https URL). Empty = DoH off (no provider is assumed).
    pub doh_template: String,
    /// Shields (D-033): default protections and per-site changes. `blocking_exceptions` is
    /// the list of sites with Shields down.
    pub shields: ShieldsSettings,
    /// Protected content (DRM, D-038): lets Chromium download and update the Widevine module
    /// from Google (its component updater). Off by default; applied at the next start.
    pub protected_content: bool,
}

/// Tracker and ad blocking strength. In the defaults, `Off` is the same as content blocking off.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TrackersSetting {
    Off,
    #[default]
    Standard,
    Aggressive,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FingerprintSetting {
    Off,
    #[default]
    Standard,
    Strict,
}

/// Default Shields. Third-party cookie blocking is the privacy policy of the same name.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ShieldsSettings {
    pub trackers: TrackersSetting,
    pub https_upgrade: bool,
    pub block_scripts: bool,
    /// Block every cookie, first-party ones included.
    pub block_all_cookies: bool,
    pub fingerprinting: FingerprintSetting,
    /// Per-site changes to the defaults (at most [`MAX_SHIELD_SITES`]).
    pub sites: Vec<SiteShieldsSetting>,
    /// The shield panel shows the per-site controls (remembered between panels).
    pub panel_controls: bool,
    /// "Forget me when I close this site": hosts (with their subdomains) whose cookies and
    /// site storage are deleted when their last tab closes (at most [`MAX_SHIELD_SITES`]).
    pub forget_sites: Vec<String>,
    /// File names of the filter lists that are turned off (bundled or the user's own).
    pub disabled_lists: Vec<String>,
    /// The user's own filter rules (Adblock Plus syntax), one per entry, at most
    /// [`MAX_CUSTOM_FILTERS`].
    pub custom_filters: Vec<String>,
}

impl Default for ShieldsSettings {
    fn default() -> Self {
        Self {
            trackers: TrackersSetting::Standard,
            https_upgrade: true,
            block_scripts: false,
            block_all_cookies: false,
            fingerprinting: FingerprintSetting::Standard,
            sites: Vec::new(),
            panel_controls: false,
            forget_sites: Vec::new(),
            disabled_lists: Vec::new(),
            custom_filters: Vec::new(),
        }
    }
}

/// Most sites with their own Shields settings.
pub const MAX_SHIELD_SITES: usize = 2000;
/// Most custom filter rules, and the longest rule.
pub const MAX_CUSTOM_FILTERS: usize = 2000;
pub const MAX_FILTER_LEN: usize = 2048;
/// Most filter lists that can be turned off (names longer than 128 bytes are dropped).
const MAX_DISABLED_LISTS: usize = 64;

/// The host "Forget me" stores for a page's host: without a leading `www.`, so the entry covers
/// the site and its subdomains.
pub fn forget_host(host: &str) -> String {
    let h = host.trim().trim_end_matches('.').to_ascii_lowercase();
    match h.strip_prefix("www.") {
        Some(rest) if rest.contains('.') => rest.to_owned(),
        _ => h,
    }
}

/// Custom filter rules as stored: trimmed, one line each, no comments or blanks, not too long,
/// first copy of each kept, at most [`MAX_CUSTOM_FILTERS`].
pub fn clean_filters(rules: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for r in rules.iter().flat_map(|r| r.lines()) {
        let r = r.trim();
        if r.is_empty() || r.starts_with('!') || r.starts_with('[') || r.len() > MAX_FILTER_LEN || out.iter().any(|o| o == r) {
            continue;
        }
        out.push(r.to_owned());
        if out.len() == MAX_CUSTOM_FILTERS {
            break;
        }
    }
    out
}

/// One site's changes to the default Shields (`None`: as the defaults). The entry covers the
/// host and its subdomains.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SiteShieldsSetting {
    pub host: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trackers: Option<TrackersSetting>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub https_upgrade: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub block_scripts: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub block_all_cookies: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fingerprinting: Option<FingerprintSetting>,
}

impl SiteShieldsSetting {
    pub fn is_empty(&self) -> bool {
        self.trackers.is_none()
            && self.https_upgrade.is_none()
            && self.block_scripts.is_none()
            && self.block_all_cookies.is_none()
            && self.fingerprinting.is_none()
    }
}

impl Default for PrivacySettings {
    fn default() -> Self {
        Self {
            mode: PrivacyMode::Standard,
            https_only: false,
            block_third_party_cookies: true,
            hide_local_ip_webrtc: true,
            content_blocking: true,
            blocking_exceptions: Vec::new(),
            doh_mode: DohMode::Off,
            doh_template: String::new(),
            shields: ShieldsSettings::default(),
            protected_content: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppearanceSettings {
    /// Disable all interface animation (also honoured: theme motion setting).
    pub reduce_motion: bool,
    /// Base UI font size in px, 11..=18.
    pub ui_font_size: u8,
    /// Vertical sidebar width in DIP, 200..=420 (spec A2 default 236).
    pub sidebar_width: u16,
    /// Zen-style tint of the window frame (sidebar, top band, gutters). D-020.
    pub tint: FrameTint,
    /// Corner radius of the page card in the vertical layout, 0..=16 DIP.
    pub page_radius: u8,
    /// Compact page: no gutters around the page card (vertical layout).
    pub compact: bool,
    /// Compact mode (PRD NAV-05, D-022): the interface hides and slides back in when the
    /// pointer rests on the window edge for `reveal_delay_ms`. Toggled with Ctrl+Alt+C.
    pub auto_hide: AutoHide,
    /// Hover delay before a hidden sidebar/toolbar reveals, 0..=1000 ms.
    pub reveal_delay_ms: u16,
    /// Vertical sidebar on the right edge of the window instead of the left.
    pub sidebar_right: bool,
    /// The redesign's signature touches (PRD phase 4), each one can be turned off.
    pub signature: Signature,
    /// Tab rows (shell): the close button on the left instead of the right.
    pub tab_close_left: bool,
    /// Tab rows (shell): show the site icons (off: titles only).
    pub tab_icons: bool,
    /// A 1 px line around the page card (needs the gutters, so not with `compact`).
    pub page_border: bool,
}

/// Signature touches of the redesign (PRD phase 4, D-025). Renaissance shell only; every one
/// is a single idea, cheap to draw, and can be turned off. (The old `grain` key is ignored on
/// load: the paper texture replaces it.)
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Signature {
    /// The loading bar runs along the card's top edge and dries to the border colour.
    pub ink: bool,
    /// Sites without a favicon show their initial in the title face on a colour derived from
    /// the domain (the same site always gets the same colour). Off (the default since the
    /// Quiet cleanup): the initial in muted ink on a neutral tile.
    pub monograms: bool,
    /// Hover and selection in lists are a 2 px bar and a weight change, not a filled shape.
    pub quiet_lists: bool,
    /// The shield panel ends with a receipt of what was blocked on the site.
    pub receipt: bool,
    /// Switching spaces wipes the frame colour across in the direction of the spaces' order.
    pub page_turn: bool,
    /// Paper texture on the frame of the Carta palette (never on dark palettes).
    pub paper: bool,
}

impl Default for Signature {
    fn default() -> Self {
        Self { ink: true, monograms: false, quiet_lists: false, receipt: true, page_turn: true, paper: true }
    }
}

/// What compact mode hides (D-022).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AutoHide {
    Off,
    /// Vertical: the sidebar only (the top band stays). Horizontal: the top bar.
    Sidebar,
    /// Vertical: sidebar and top band. Horizontal: the top bar.
    All,
    /// `Sidebar` on displays at most [`AutoHide::SMALL_SCREEN`] DIP wide, else `Off`: the
    /// default of new profiles (redesign PRD, phase 3: compact by default on small screens).
    /// Profiles that saved a choice keep it.
    #[default]
    Auto,
}

impl AutoHide {
    /// Widest display (DIP) on which `Auto` hides the sidebar.
    pub const SMALL_SCREEN: f32 = 1366.0;

    /// What is hidden on a display `display_width` DIP wide.
    pub fn resolve(self, display_width: f32) -> AutoHide {
        match self {
            AutoHide::Auto if display_width <= Self::SMALL_SCREEN + 0.5 => AutoHide::Sidebar,
            AutoHide::Auto => AutoHide::Off,
            m => m,
        }
    }
}

impl Default for AppearanceSettings {
    fn default() -> Self {
        // Obsidian PDR Â§9: sidebar 208 DIP default.
        Self {
            reduce_motion: false,
            ui_font_size: 13,
            sidebar_width: 208,
            tint: FrameTint::default(),
            page_radius: 8,
            compact: false,
            auto_hide: AutoHide::Auto,
            reveal_delay_ms: 120,
            sidebar_right: false,
            signature: Signature::default(),
            tab_close_left: false,
            tab_icons: true,
            page_border: false,
        }
    }
}

/// Automatic updates (D-021): signed releases from the public releases repository.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UpdateSettings {
    /// Check at startup and every 24 h (one anonymous request to the releases feed). When a
    /// newer version exists VEIL asks before downloading; nothing installs on its own.
    pub auto_check: bool,
    /// A version the user chose to skip ("Skip this version"); empty = none.
    pub skipped_version: String,
}

impl Default for UpdateSettings {
    fn default() -> Self {
        Self { auto_check: true, skipped_version: String::new() }
    }
}

/// Optional Unlisted account (D-042): which categories go to the account, end-to-end
/// encrypted. Nothing is sent unless the profile is signed in (the sign-in itself is not a
/// setting: it lives in Windows Credential Manager and `account.json`). This section is never
/// synced itself: each device chooses.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AccountSettings {
    pub sync_settings: bool,
    pub sync_bookmarks: bool,
    /// The last 90 days, at most 20 000 pages. Private windows keep no history.
    pub sync_history: bool,
}

impl Default for AccountSettings {
    fn default() -> Self {
        Self { sync_settings: true, sync_bookmarks: true, sync_history: true }
    }
}

impl AccountSettings {
    /// At least one category is synced.
    pub fn any(&self) -> bool {
        self.sync_settings || self.sync_bookmarks || self.sync_history
    }
}

/// Reader mode typography (D-030).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ReaderSettings {
    pub font: ReaderFont,
    /// Body text size in px, `ReaderSettings::SIZES`.
    pub size: u8,
    pub width: ReaderWidth,
    pub theme: ReaderTheme,
}

impl ReaderSettings {
    pub const SIZES: std::ops::RangeInclusive<u8> = 14..=26;
}

impl Default for ReaderSettings {
    fn default() -> Self {
        Self { font: ReaderFont::Serif, size: 19, width: ReaderWidth::Medium, theme: ReaderTheme::Auto }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ReaderFont {
    #[default]
    Serif,
    Sans,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ReaderWidth {
    Narrow,
    #[default]
    Medium,
    Wide,
}

/// `Auto` follows the browser's light or dark theme.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ReaderTheme {
    #[default]
    Auto,
    Light,
    Sepia,
    Dark,
}

/// Colour laid over the theme's frame colour. No colours = the theme's own frame.
/// One colour = a flat tint, two or three = a linear gradient along `angle`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FrameTint {
    /// `#RRGGBB`, at most 3; invalid entries are dropped by validation.
    pub colors: Vec<String>,
    /// Gradient direction in degrees, 0..360, CSS convention (0 = towards the top, 90 = towards
    /// the right, 135 = top-left to bottom-right).
    pub angle: u16,
    /// Strength of the tint over the frame colour, 0..=100 (%).
    pub intensity: u8,
}

impl Default for FrameTint {
    fn default() -> Self {
        Self { colors: Vec::new(), angle: 135, intensity: 60 }
    }
}

impl FrameTint {
    pub const MAX_COLORS: usize = 3;

    /// Parses `#RRGGBB` (case-insensitive) into (r, g, b).
    pub fn parse(hex: &str) -> Option<(u8, u8, u8)> {
        let h = hex.trim().strip_prefix('#')?;
        if h.len() != 6 || !h.chars().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        let v = u32::from_str_radix(h, 16).ok()?;
        Some(((v >> 16) as u8, (v >> 8) as u8, v as u8))
    }

    /// Valid colours, in order.
    pub fn rgb(&self) -> Vec<(u8, u8, u8)> {
        self.colors.iter().filter_map(|c| Self::parse(c)).take(Self::MAX_COLORS).collect()
    }

    fn validated(mut self) -> Self {
        self.colors = self
            .colors
            .iter()
            .filter_map(|c| Self::parse(c).map(|(r, g, b)| format!("#{r:02X}{g:02X}{b:02X}")))
            .take(Self::MAX_COLORS)
            .collect();
        self.angle %= 360;
        self.intensity = self.intensity.min(100);
        self
    }
}

/// What the Home button / Alt+Home opens (spec A8.1).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Homepage {
    #[default]
    NewTab,
    Blank,
    Custom,
}

/// General page (spec A8.1). Every field has a consumer in the shell.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GeneralSettings {
    pub homepage: Homepage,
    /// http(s) URL used when `homepage == Custom`; invalid values are cleared.
    pub homepage_url: String,
    pub show_home_button: bool,
}

impl Default for GeneralSettings {
    fn default() -> Self {
        Self { homepage: Homepage::NewTab, homepage_url: String::new(), show_home_button: false }
    }
}

/// Where Ctrl+T / "+" inserts the new tab (spec A8.3).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NewTabPlacement {
    #[default]
    AfterActive,
    End,
}

/// Tabs page (spec A8.3). Every field has a consumer in the shell.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TabsSettings {
    pub new_tab_placement: NewTabPlacement,
    /// Closing the last tab closes the window (default: opens a new tab, spec A4.5).
    pub last_tab_closes_window: bool,
    /// Confirm "Close other tabs" / "Close tabs to the right" (spec A6).
    pub confirm_bulk_close: bool,
    /// Middle click on a tab closes it.
    pub middle_click_closes: bool,
    /// Put tabs to sleep (release their renderer) after this many minutes in the background
    /// (PRD TAB-08, D-022). 0 = never; otherwise 5..=1440. Pinned and playing tabs included,
    /// the active tab and hosts in `sleep_exceptions` never.
    pub sleep_after_min: u16,
    /// Hosts whose tabs never sleep (lower-case, no scheme).
    pub sleep_exceptions: Vec<String>,
    /// Move unpinned tabs to the archive after this long without being selected (PRD TAB-02,
    /// D-022). Archived tabs are searchable and restorable from the archive.
    pub archive_after: ArchiveAfter,
    /// Show the current space's button in the tab strip or sidebar (D-046; off by default: spaces
    /// switch with Alt+1 to Alt+9, Ctrl+K and from Settings).
    pub space_button: bool,
}

/// Inactivity before an unpinned tab is archived (D-022).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ArchiveAfter {
    Never,
    #[serde(rename = "12h")]
    Hours12,
    #[default]
    #[serde(rename = "24h")]
    Hours24,
    #[serde(rename = "7d")]
    Days7,
    #[serde(rename = "30d")]
    Days30,
}

impl ArchiveAfter {
    /// The inactivity threshold, `None` for never.
    pub fn duration(self) -> Option<std::time::Duration> {
        const H: u64 = 3600;
        Some(std::time::Duration::from_secs(match self {
            Self::Never => return None,
            Self::Hours12 => 12 * H,
            Self::Hours24 => 24 * H,
            Self::Days7 => 7 * 24 * H,
            Self::Days30 => 30 * 24 * H,
        }))
    }
}

/// A space (PRD SPC-01, D-022): a named set of tabs with its own look. Every window shows one
/// space at a time; tabs belong to exactly one space. `None` overrides inherit the global value.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SpaceDef {
    /// Stable id, unique, never 0.
    pub id: u32,
    /// 1..=40 characters.
    pub name: String,
    /// An icon name of the space icon set (veil-ui `assets::SPACE_ICONS`, at most 24 chars);
    /// empty or unknown = the first letter of the name. Emoji from 0.3 and earlier are mapped
    /// to their icon on load (`SpaceDef::migrate_icon`).
    pub icon: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tint: Option<FrameTint>,
    /// Theme id override.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub theme: Option<String>,
}

impl Default for SpaceDef {
    fn default() -> Self {
        Self { id: 1, name: "Personal".into(), icon: String::new(), tint: None, theme: None }
    }
}

impl SpaceDef {
    pub const MAX_NAME: usize = 40;
    pub const MAX_ICON: usize = 24;

    /// Space icons were emoji (until 0.3); the redesign uses one SVG icon set. Maps each of
    /// the former curated emoji to its icon name; any other value is kept as it is.
    pub fn migrate_icon(icon: &str) -> String {
        const MAP: [(&str, &str); 24] = [
            ("\u{1F3E0}", "house"),
            ("\u{1F4BC}", "briefcase"),
            ("\u{1F393}", "graduation-cap"),
            ("\u{1F6D2}", "shopping-cart"),
            ("\u{1F3AE}", "game-controller"),
            ("\u{1F3B5}", "music-notes"),
            ("\u{1F3AC}", "film-slate"),
            ("\u{1F4DA}", "books"),
            ("\u{1F4A1}", "lightbulb"),
            ("\u{1F527}", "wrench"),
            ("\u{1F4B0}", "coins"),
            ("\u{1F9EA}", "flask"),
            ("\u{1F3A8}", "palette"),
            ("\u{1F4F0}", "newspaper"),
            ("\u{1F512}", "lock"),
            ("\u{2B50}", "star"),
            ("\u{1F331}", "plant"),
            ("\u{1F525}", "fire"),
            ("\u{1F30D}", "globe-hemisphere-west"),
            ("\u{1F4F7}", "camera"),
            ("\u{1F373}", "cooking-pot"),
            ("\u{1F431}", "cat"),
            ("\u{1F680}", "rocket"),
            ("\u{1F9E0}", "brain"),
        ];
        MAP.iter().find(|(e, _)| *e == icon).map_or_else(|| icon.to_owned(), |(_, n)| (*n).to_owned())
    }
}

impl Default for TabsSettings {
    fn default() -> Self {
        Self {
            new_tab_placement: NewTabPlacement::AfterActive,
            last_tab_closes_window: false,
            confirm_bulk_close: true,
            middle_click_closes: true,
            sleep_after_min: 30,
            sleep_exceptions: Vec::new(),
            archive_after: ArchiveAfter::default(),
            space_button: false,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MotionPreset {
    Off,
    Minimal,
    #[default]
    Balanced,
    Expressive,
    Custom,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MotionQuality {
    Low,
    Medium,
    High,
    #[default]
    Adaptive,
}

/// Independent motion feature switches (Motion Studio). Only consulted in
/// `MotionPreset::Custom`; other presets imply fixed values (see veil-motion).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MotionFeatures {
    pub buttons: bool,
    pub icons: bool,
    pub inputs: bool,
    pub menus: bool,
    pub tooltips: bool,
    pub tabs: bool,
    pub sidebar: bool,
    pub layout: bool,
    pub theme: bool,
    pub downloads: bool,
    pub springs: bool,
    pub flow: bool,
    pub fold: bool,
    pub lens: bool,
    pub thread: bool,
    pub awake: bool,
    pub morph: bool,
    pub presence: bool,
    pub ambient: bool,
    pub orbit: bool,
}

impl Default for MotionFeatures {
    fn default() -> Self {
        Self {
            buttons: true,
            icons: true,
            inputs: true,
            menus: true,
            tooltips: true,
            tabs: true,
            sidebar: true,
            layout: true,
            theme: true,
            downloads: true,
            springs: true,
            flow: true,
            fold: true,
            lens: false,
            thread: true,
            awake: true,
            morph: true,
            presence: false,
            ambient: false,
            orbit: false,
        }
    }
}

/// Motion Studio settings. Numeric fields are clamped by `Settings::validated`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MotionSettings {
    pub preset: MotionPreset,
    /// Also honour the Windows "Show animations" setting (reduced motion).
    pub follow_system_reduced_motion: bool,
    /// Global speed, 0.0..=1.5 (0 = no animation; 1 = design speed; 1.5 = 50 % faster).
    pub speed: f32,
    /// Movement amplitude multiplier 0.0..=1.0 (translations, scale deltas).
    pub intensity: f32,
    /// Spring stiffness 50..=600 and damping ratio 0.5..=1.2 (1 = critical, no overshoot).
    pub spring_stiffness: f32,
    pub spring_damping: f32,
    /// Per-category speed multipliers 0.5..=2.0.
    pub hover_speed: f32,
    pub menu_speed: f32,
    pub layout_speed: f32,
    pub tab_speed: f32,
    pub quality: MotionQuality,
    pub features: MotionFeatures,
}

impl Default for MotionSettings {
    fn default() -> Self {
        Self {
            // Calm by default (redesign PRD): opacity only, hover 80 / menu 120 / sidebar 200 ms.
            preset: MotionPreset::Minimal,
            follow_system_reduced_motion: true,
            speed: 1.0,
            intensity: 1.0,
            spring_stiffness: 320.0,
            spring_damping: 0.9,
            hover_speed: 1.0,
            menu_speed: 1.0,
            layout_speed: 1.0,
            tab_speed: 1.0,
            quality: MotionQuality::Adaptive,
            features: MotionFeatures::default(),
        }
    }
}

impl Eq for MotionSettings {}

fn clamp_or(v: f32, lo: f32, hi: f32, default: f32) -> f32 {
    if v.is_finite() { v.clamp(lo, hi) } else { default }
}

/// Maximum size of an imported motion configuration (declarative TOML only).
pub const MAX_MOTION_TOML: usize = 16 * 1024;

impl MotionSettings {
    /// Serializes for export (TOML, `[motion]`-less flat table).
    pub fn to_toml(&self) -> String {
        toml::to_string(self).unwrap_or_default()
    }

    /// Parses an imported configuration: data only, size-capped, every value clamped.
    pub fn from_toml(text: &str) -> Result<MotionSettings, String> {
        if text.len() > MAX_MOTION_TOML {
            return Err("The file is too large to be a motion configuration.".into());
        }
        toml::from_str::<MotionSettings>(text).map(|m| m.validated()).map_err(|e| format!("Not a valid motion configuration: {e}"))
    }

    fn validated(mut self) -> Self {
        let d = MotionSettings::default();
        self.speed = clamp_or(self.speed, 0.0, 1.5, d.speed);
        self.intensity = clamp_or(self.intensity, 0.0, 1.0, d.intensity);
        self.spring_stiffness = clamp_or(self.spring_stiffness, 50.0, 600.0, d.spring_stiffness);
        self.spring_damping = clamp_or(self.spring_damping, 0.5, 1.2, d.spring_damping);
        self.hover_speed = clamp_or(self.hover_speed, 0.5, 2.0, 1.0);
        self.menu_speed = clamp_or(self.menu_speed, 0.5, 2.0, 1.0);
        self.layout_speed = clamp_or(self.layout_speed, 0.5, 2.0, 1.0);
        self.tab_speed = clamp_or(self.tab_speed, 0.5, 2.0, 1.0);
        self
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NewTabSettings {
    /// Classic chrome, and the shell's `Empty` style: show the time.
    pub show_clock: bool,
    /// What the Renaissance shell's new tab page shows (PRD phase 4, D-027).
    pub style: NewTabStyle,
    /// Home style: the background (D-028). Generated ones are drawn on this computer from the
    /// theme's colours; nothing is downloaded. (0.4.1's `wallpaper` key is ignored on load.)
    pub background: NtpBackground,
    /// `Custom`: a picture file chosen by the user (read from where it is; never uploaded).
    pub custom_background: String,
    /// `Photo`: the bundled photograph shown, one of `scenes::SCENES`.
    pub photo: String,
    /// `Online`: the topics shown (none: all), when the photograph changes, and whether the
    /// window's tone and accent follow it.
    pub photo_topics: Vec<crate::photos::Topic>,
    pub photo_every: crate::photos::PhotoEvery,
    pub photo_colors: bool,
    /// Home style, Customize dialog (D-035): show the background at all (the choice is kept).
    pub show_background: bool,
    /// `Color`: the plain colour, `#rrggbb`.
    pub color: String,
    /// `Gradient`: one of the `NTP_GRADIENTS` built-in gradients.
    pub gradient: u8,
    /// The search field.
    pub show_search: bool,
    /// Engines offered by the search field's engine button (built-in ids); the default engine
    /// is always offered. Empty: the button shows only the default engine.
    pub search_engines: Vec<String>,
    /// The engine the field searches with (unknown or not offered: the default engine).
    pub search_engine: String,
    /// The site tiles.
    pub show_top_sites: bool,
    pub top_sites: TopSites,
    /// Rows of tiles (1 or 2, `NTP_TILES_PER_ROW` each).
    pub top_site_rows: u8,
    /// Hosts removed from the tiles by the user.
    pub hidden_sites: Vec<String>,
    /// Home style: the time and date.
    pub home_clock: bool,
    pub clock_format: ClockFormat,
    /// The card with what the content blocker stopped.
    pub show_stats: bool,
}

/// Built-in gradients of the Home new tab page (`NewTabSettings::gradient`).
pub const NTP_GRADIENTS: u8 = 8;
/// Tiles in one row of the Home new tab page.
pub const NTP_TILES_PER_ROW: usize = 8;
const MAX_HIDDEN_SITES: usize = 200;

impl Default for NewTabSettings {
    fn default() -> Self {
        Self {
            show_clock: false,
            style: NewTabStyle::Home,
            // The default scene's photograph. Profiles that saved a choice keep it.
            background: NtpBackground::Photo,
            custom_background: String::new(),
            photo: crate::scenes::DEFAULT.id.into(),
            photo_topics: Vec::new(),
            photo_every: crate::photos::PhotoEvery::default(),
            photo_colors: true,
            show_background: true,
            color: "#24304a".into(),
            gradient: 0,
            show_search: true,
            search_engines: Vec::new(),
            search_engine: String::new(),
            show_top_sites: true,
            top_sites: TopSites::Frequent,
            top_site_rows: 1,
            hidden_sites: Vec::new(),
            home_clock: true,
            clock_format: ClockFormat::Auto,
            show_stats: true,
        }
    }
}

impl NewTabSettings {
    fn validated(mut self) -> Self {
        let d = NewTabSettings::default();
        if !valid_hex_color(&self.color) {
            self.color = d.color;
        }
        self.color.make_ascii_lowercase();
        if crate::scenes::by_id(&self.photo).is_none() {
            self.photo = d.photo;
        }
        let mut topics = Vec::new();
        for t in std::mem::take(&mut self.photo_topics) {
            if !topics.contains(&t) {
                topics.push(t);
            }
        }
        self.photo_topics = topics;
        if self.gradient >= NTP_GRADIENTS {
            self.gradient = 0;
        }
        self.top_site_rows = self.top_site_rows.clamp(1, 2);
        let engines = builtin_engines();
        let mut seen = Vec::new();
        for id in std::mem::take(&mut self.search_engines) {
            if engines.iter().any(|e| e.id == id) && !seen.contains(&id) {
                seen.push(id);
            }
        }
        self.search_engines = seen;
        if !self.search_engine.is_empty() && !engines.iter().any(|e| e.id == self.search_engine) {
            self.search_engine.clear();
        }
        let mut hidden = normalize_hosts(&self.hidden_sites);
        hidden.truncate(MAX_HIDDEN_SITES);
        self.hidden_sites = hidden;
        self
    }

    /// The background shows on the Home page.
    pub fn background_shown(&self) -> bool {
        self.show_background && self.background != NtpBackground::None
    }

    /// The engines the field's engine button offers: the default first, then the chosen ones.
    pub fn offered_engines(&self, default_engine: &str) -> Vec<String> {
        let mut out = vec![default_engine.to_owned()];
        out.extend(self.search_engines.iter().filter(|e| *e != default_engine).cloned());
        out
    }

    /// The engine the field searches with: `search_engine` when offered, else the default.
    pub fn field_engine(&self, default_engine: &str) -> String {
        let offered = self.offered_engines(default_engine);
        if offered.contains(&self.search_engine) { self.search_engine.clone() } else { default_engine.to_owned() }
    }

    /// `host` (or a parent of it) was removed from the tiles.
    pub fn site_hidden(&self, host: &str) -> bool {
        let host = host.strip_prefix("www.").unwrap_or(host);
        self.hidden_sites.iter().any(|h| host == h || host.ends_with(&format!(".{h}")))
    }
}

/// `#rrggbb`.
pub fn valid_hex_color(s: &str) -> bool {
    s.len() == 7 && s.starts_with('#') && s[1..].chars().all(|c| c.is_ascii_hexdigit())
}

/// What the Home page's tiles show (D-035).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TopSites {
    /// The Essentials, then the most visited sites.
    #[default]
    Frequent,
    /// The bookmarks at the top of the bookmarks tree.
    Favorites,
}

/// Which service translates pages (D-036).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TranslateEngine {
    /// Bergamot on this computer, with language packs downloaded on request: the page's
    /// text never leaves the computer.
    #[default]
    Local,
    /// Google Translate's web proxy: the page's address goes to Google, which loads and
    /// translates it.
    Google,
}

/// Page translation (D-036).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TranslateSettings {
    /// Show the translate button when a page is in another language.
    pub offer: bool,
    pub engine: TranslateEngine,
    /// The language pages are translated into (a translation-model code such as "it" or
    /// "zh_hant"); empty = Windows' display language.
    pub target: String,
    /// Languages never offered for translation.
    pub never_languages: Vec<String>,
    /// Sites (hosts) never offered for translation.
    pub never_sites: Vec<String>,
}

impl Default for TranslateSettings {
    fn default() -> Self {
        Self { offer: true, engine: TranslateEngine::Local, target: String::new(), never_languages: Vec::new(), never_sites: Vec::new() }
    }
}

impl TranslateSettings {
    pub const MAX_ENTRIES: usize = 200;

    fn validated(mut self) -> Self {
        let code_ok = |c: &String| (2..=8).contains(&c.len()) && c.chars().all(|ch| ch.is_ascii_lowercase() || ch == '_');
        if !code_ok(&self.target) {
            self.target.clear();
        }
        self.never_languages.retain(code_ok);
        self.never_languages.sort();
        self.never_languages.dedup();
        self.never_languages.truncate(Self::MAX_ENTRIES);
        self.never_sites = normalize_hosts(&self.never_sites);
        self.never_sites.truncate(Self::MAX_ENTRIES);
        self
    }

    /// Whether `host` (or a parent domain of it) is on the never-translate list.
    pub fn site_excluded(&self, host: &str) -> bool {
        self.never_sites.iter().any(|s| host == s || host.strip_suffix(s.as_str()).is_some_and(|r| r.ends_with('.')))
    }
}

/// The Home page clock (D-035).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ClockFormat {
    /// As Windows' regional settings say.
    #[default]
    Auto,
    #[serde(rename = "12h")]
    H12,
    #[serde(rename = "24h")]
    H24,
}

impl NtpBackground {
    /// The accent "from wallpaper" takes for a built-in wallpaper (prototype `WALLS`); `None`
    /// for pictures and plain backgrounds (the UI extracts or falls back to the default accent).
    pub fn accent_hint(self) -> Option<AccentPreset> {
        match self {
            Self::Ambient => Some(AccentPreset::Unlisted),
            Self::Nero => Some(AccentPreset::Sage),
            Self::Eclipse => Some(AccentPreset::Amber),
            Self::Dune => Some(AccentPreset::Coral),
            Self::Silk => Some(AccentPreset::Pearl),
            Self::Contours => Some(AccentPreset::Sage),
            _ => None,
        }
    }
}

/// The Home new tab page's background (D-028).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NtpBackground {
    /// One of the generated styles, a different one each day.
    #[default]
    Daily,
    Aurora,
    Waves,
    Contours,
    Eclipse,
    Rings,
    /// The unlistd.xyz site's ambient background: navy clouds in the accent hue and halftone dots.
    Ambient,
    /// Nero's wallpapers (docs/DESIGN_SYSTEM.md). Until the wallpaper pipeline draws them
    /// they show as the nearest generated style (`backgrounds::source`).
    Nero,
    Dune,
    Silk,
    /// One of the bundled photographs (`photo`, see `scenes`).
    Photo,
    /// A bundled photograph that changes every day.
    #[serde(rename = "photo-daily")]
    PhotoDaily,
    /// Photographs from Wikimedia Commons that change by themselves (`photos`, D-045). The only
    /// background that goes to the network, and only once chosen.
    Online,
    /// The user's own picture (`custom_background`: a file, ideally inside the profile folder).
    Custom,
    /// The plain page colour.
    None,
    /// A plain colour of the user's choice (`color`, D-035).
    Color,
    /// One of the built-in gradients (`gradient`, D-035).
    Gradient,
}

/// The "Nero" look (docs/DESIGN_SYSTEM.md): the choices the
/// Customize panel offers. Values are the HTML prototype's.
/// Wallpaper lives in `new_tab.background` (+ `custom_background` for the user's photo), the
/// tab layout in `Settings::layout`, motion speed in `motion.speed` and reduced motion in
/// `appearance.reduce_motion`; this struct holds the rest. Profiles saved before Nero have no
/// `[nero]` table and load with these defaults, keeping everything else they chose.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NeroSettings {
    /// Which black the window is built on.
    pub black: BlackVariant,
    /// How the accent colour is chosen.
    pub accent_mode: AccentMode,
    /// `AccentMode::Preset`: one of the eight presets.
    pub accent: AccentPreset,
    /// `AccentMode::Custom`: `#rrggbb`.
    pub accent_custom: String,
    /// Corner radius of popovers and the page card in DIP, 0..=20 (Quiet default 10).
    /// Controls (`radius_control`) and fields (`radius_field`) derive from it.
    pub radius: u8,
    pub density: Density,
    pub clock: ClockStyle,
    /// How the active tab is marked (Quiet): a 2 px accent line, a 6 px accent dot on its icon,
    /// or only its wash.
    pub marker: TabMarker,
    /// Retired: the accent's glow (Nero) around the active tab's line and the light from above
    /// on the frame. Still read from saved profiles; always off after validation (the accent
    /// marks state, it does not shine).
    pub glow: bool,
    /// Dark or Light (Quiet). There is no "System": the shell has no Windows app-theme reader.
    pub mode: NeroMode,
}

impl NeroSettings {
    pub const RADIUS_MAX: u8 = 20;
    pub const RADIUS_DEFAULT: u8 = 10;
    /// The Corners presets (Quiet): sharp, soft (the default) and round.
    pub const RADIUS_PRESETS: [(u8, &'static str); 3] = [(4, "Sharp"), (10, "Soft"), (16, "Round")];

    fn validated(mut self) -> Self {
        let d = NeroSettings::default();
        self.radius = self.radius.min(Self::RADIUS_MAX);
        self.glow = false;
        if !valid_hex_color(&self.accent_custom) {
            self.accent_custom = d.accent_custom;
        }
        self.accent_custom.make_ascii_lowercase();
        self
    }

    /// Corner radius of popovers, menus and the page card (`--rp` / `--rpage`), DIP.
    pub fn radius_popover(&self) -> f32 {
        f32::from(self.radius.min(Self::RADIUS_MAX))
    }

    /// Corner radius of controls, rows and buttons (`--rc` = 2/3 of the radius, at least 2).
    pub fn radius_control(&self) -> f32 {
        (f32::from(self.radius.min(Self::RADIUS_MAX)) * 2.0 / 3.0).round().max(2.0)
    }

    /// Corner radius of the address field and search fields (Quiet `--r-s`: the controls'
    /// radius, at least 3).
    pub fn radius_field(&self) -> f32 {
        self.radius_control().max(3.0)
    }

    /// The accent as `#rrggbb`, or `None` for `FromWallpaper` (the UI extracts it from the
    /// wallpaper and falls back to the default preset until that is known).
    pub fn accent_hex(&self) -> Option<String> {
        match self.accent_mode {
            AccentMode::Preset => Some(self.accent.hex().to_owned()),
            AccentMode::Custom if valid_hex_color(&self.accent_custom) => Some(self.accent_custom.to_ascii_lowercase()),
            AccentMode::Custom => Some(AccentPreset::default().hex().to_owned()),
            AccentMode::FromWallpaper => None,
        }
    }
}

impl Default for NeroSettings {
    fn default() -> Self {
        Self {
            black: BlackVariant::Tide,
            accent_mode: AccentMode::Preset,
            accent: AccentPreset::Unlisted,
            accent_custom: AccentPreset::Unlisted.hex().into(),
            radius: Self::RADIUS_DEFAULT,
            density: Density::Regular,
            clock: ClockStyle::Grotesk,
            glow: false,
            marker: TabMarker::None,
            mode: NeroMode::Dark,
        }
    }
}

/// Quiet's mode: the dark tones or their Light counterparts (prototype v3 `data-mode`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NeroMode {
    #[default]
    Dark,
    Light,
}

impl NeroMode {
    pub const ALL: [NeroMode; 2] = [Self::Dark, Self::Light];

    pub fn label(self) -> &'static str {
        match self {
            Self::Dark => "Dark",
            Self::Light => "Light",
        }
    }
}

/// The active tab's marker (Quiet, prototype v3 `data-marker`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TabMarker {
    /// The selected wash alone (the default).
    #[default]
    None,
    /// A 2 px accent line inside the row's left edge (under a top tab: the underline).
    Line,
    /// A 6 px accent dot on the icon's bottom-right corner.
    Dot,
}

impl TabMarker {
    pub const ALL: [TabMarker; 3] = [Self::None, Self::Line, Self::Dot];

    pub fn label(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::Line => "Line",
            Self::Dot => "Dot",
        }
    }
}

/// The window tones: the main palette (Tide, the default for new profiles, Moss, Dusk, Ember),
/// Graphite (Quiet's neutral greys, default in 0.7.x), Navy (the unlistd.xyz site's, default in 0.7) and the four of the v2 prototype
/// `THEMES`. Saved profiles keep the black they chose (every saved `[nero]` table names it).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BlackVariant {
    Graphite,
    Navy,
    Neutral,
    Warm,
    Cool,
    Oled,
    /// The main palette (Scenes): deep blue (the default), green, wine and earth.
    #[default]
    Tide,
    Moss,
    Dusk,
    Ember,
}

/// One surface/text colour set, `#rrggbb` (prototype `THEMES`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BlackPalette {
    /// The window behind everything (`--void`).
    pub void: &'static str,
    /// The page card / content surface (`--surf`).
    pub surf: &'static str,
    /// Raised controls (`--raised`).
    pub raised: &'static str,
    /// Popovers, selection (`--lift`).
    pub lift: &'static str,
    /// Inset fields (`--well`).
    pub well: &'static str,
    /// Primary, secondary and tertiary text.
    pub t1: &'static str,
    pub t2: &'static str,
    pub t3: &'static str,
}

impl BlackVariant {
    /// In picker order: the main palette first, then the greys and blacks.
    pub const ALL: [BlackVariant; 10] =
        [Self::Tide, Self::Moss, Self::Dusk, Self::Ember, Self::Graphite, Self::Navy, Self::Neutral, Self::Warm, Self::Cool, Self::Oled];
    /// The tones Light mode has: the main palette, neutral, navy and warm. The other dark tones
    /// draw Light's neutral.
    pub const LIGHT: [BlackVariant; 7] = [Self::Tide, Self::Moss, Self::Dusk, Self::Ember, Self::Graphite, Self::Navy, Self::Warm];

    /// The Light tone this tone draws (`LIGHT`).
    pub fn light_family(self) -> Self {
        match self {
            Self::Neutral | Self::Cool | Self::Oled => Self::Graphite,
            own => own,
        }
    }

    /// The tones offered in a mode.
    pub fn offered(mode: NeroMode) -> &'static [BlackVariant] {
        match mode {
            NeroMode::Dark => &Self::ALL,
            NeroMode::Light => &Self::LIGHT,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Graphite => "Graphite",
            Self::Navy => "Navy",
            Self::Neutral => "Neutral",
            Self::Warm => "Warm",
            Self::Cool => "Cool",
            Self::Oled => "OLED",
            Self::Tide => "Tide",
            Self::Moss => "Moss",
            Self::Dusk => "Dusk",
            Self::Ember => "Ember",
        }
    }

    pub fn palette(self) -> BlackPalette {
        match self {
            Self::Graphite => BlackPalette { void: "#1e1e1e", surf: "#282828", raised: "#303030", lift: "#393939", well: "#2c2c2c", t1: "#f8f8f8", t2: "#d9d9d9", t3: "#ababab" },
            // void = the site's --frame hsl(218 30% 8.4%), surf = its --bg hsl(218 28% 5%).
            Self::Navy => BlackPalette { void: "#181e2a", surf: "#212834", raised: "#29303c", lift: "#333a46", well: "#252c38", t1: "#f7f8fa", t2: "#d6d9df", t3: "#a8abb1" },
            Self::Neutral => BlackPalette { void: "#19191d", surf: "#212124", raised: "#28282c", lift: "#323235", well: "#242428", t1: "#f8f8f9", t2: "#d9d9da", t3: "#aaaaac" },
            Self::Warm => BlackPalette { void: "#1d1915", surf: "#25201c", raised: "#2d2824", lift: "#36312d", well: "#292420", t1: "#f9f8f8", t2: "#dbd8d7", t3: "#adaaa8" },
            Self::Cool => BlackPalette { void: "#141a20", surf: "#1c2228", raised: "#232a2f", lift: "#2d3339", well: "#1f262b", t1: "#f7f8f9", t2: "#d6d9dc", t3: "#a8abae" },
            Self::Oled => BlackPalette { void: "#000000", surf: "#000000", raised: "#0f0f11", lift: "#18181b", well: "#000000", t1: "#f3f3f5", t2: "#a9a9b2", t3: "#878791" },
            Self::Tide => BlackPalette { void: "#172438", surf: "#212e42", raised: "#29374b", lift: "#334156", well: "#253246", t1: "#f6f9fc", t2: "#d3dae3", t3: "#a6adb6" },
            Self::Moss => BlackPalette { void: "#162821", surf: "#21322b", raised: "#293b34", lift: "#33453e", well: "#25362f", t1: "#f6f9f8", t2: "#d4dbd8", t3: "#a8b0ad" },
            Self::Dusk => BlackPalette { void: "#2f1e27", surf: "#392831", raised: "#42303a", lift: "#4c3a44", well: "#3d2c35", t1: "#faf7f9", t2: "#dfd6db", t3: "#b2aaae" },
            Self::Ember => BlackPalette { void: "#302017", surf: "#3a2a22", raised: "#43322a", lift: "#4d3c33", well: "#3e2e25", t1: "#faf8f6", t2: "#dfd7d4", t3: "#b2aaa7" },
        }
    }

    /// The Light layers of this tone (`veil_design::nero::light_layers`).
    pub fn light_palette(self) -> BlackPalette {
        match self.light_family() {
            Self::Navy => BlackPalette { void: "#edf0f5", surf: "#ffffff", raised: "#f5f7fa", lift: "#dce2eb", well: "#e8ecf2", t1: "#141a24", t2: "#4a5363", t3: "#5a6372" },
            Self::Warm => BlackPalette { void: "#f3f0eb", surf: "#fffefc", raised: "#f8f5f1", lift: "#e4ded6", well: "#eeeae4", t1: "#1c1915", t2: "#544c43", t3: "#655c52" },
            Self::Tide => BlackPalette { void: "#eaf0f8", surf: "#fdfdff", raised: "#f4f7fc", lift: "#d7e0ef", well: "#e2e9f3", t1: "#121b29", t2: "#445163", t3: "#536073" },
            Self::Moss => BlackPalette { void: "#eaf1ee", surf: "#fdfefd", raised: "#f4f8f6", lift: "#d7e3de", well: "#e2ebe7", t1: "#121e19", t2: "#45544d", t3: "#54635d" },
            Self::Dusk => BlackPalette { void: "#f4edf0", surf: "#fefdfe", raised: "#faf5f7", lift: "#e8dce2", well: "#eee6ea", t1: "#22171d", t2: "#5a4b53", t3: "#695a62" },
            Self::Ember => BlackPalette { void: "#f4eeeb", surf: "#fefdfd", raised: "#f9f6f4", lift: "#e7ddd8", well: "#eee7e3", t1: "#221814", t2: "#594d47", t3: "#695c55" },
            _ => BlackPalette { void: "#f1f1f0", surf: "#ffffff", raised: "#f7f7f6", lift: "#e3e3e1", well: "#ededec", t1: "#171717", t2: "#555555", t3: "#616161" },
        }
    }

    /// Whether this tone's chip is the chosen one in `mode` (Light groups the tones it lacks
    /// under Graphite).
    pub fn chosen(self, saved: BlackVariant, mode: NeroMode) -> bool {
        match mode {
            NeroMode::Dark => self == saved,
            NeroMode::Light => self == saved.light_family(),
        }
    }
}

/// How the accent is chosen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccentMode {
    /// One of [`AccentPreset`].
    #[default]
    Preset,
    /// `NeroSettings::accent_custom`.
    Custom,
    /// Taken from the wallpaper (built-in wallpapers: [`NtpBackground::accent_hint`]; a user
    /// photo: extracted by the UI).
    FromWallpaper,
}

/// The accent presets of Quiet (DESIGN_SYSTEM.md §14), in picker order: Unlisted (the
/// unlistd.xyz site's tint, default) and seven quieter tints. Ids of earlier presets still load:
/// Lime and Mint as Sage, Ember as Coral, Sky as Unlisted (the nearest of the new ones); Rose,
/// Amber, Lilac and Pearl keep their ids with the new, softer colours.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AccentPreset {
    #[default]
    #[serde(alias = "sky")]
    Unlisted,
    Lilac,
    #[serde(alias = "lime", alias = "mint")]
    Sage,
    Amber,
    #[serde(alias = "ember")]
    Coral,
    Rose,
    Pearl,
    Graphite,
}

impl AccentPreset {
    pub const ALL: [AccentPreset; 8] =
        [Self::Unlisted, Self::Lilac, Self::Sage, Self::Amber, Self::Coral, Self::Rose, Self::Pearl, Self::Graphite];

    pub fn label(self) -> &'static str {
        match self {
            Self::Unlisted => "Unlisted",
            Self::Lilac => "Lilac",
            Self::Sage => "Sage",
            Self::Amber => "Amber",
            Self::Coral => "Coral",
            Self::Rose => "Rose",
            Self::Pearl => "Pearl",
            Self::Graphite => "Graphite",
        }
    }

    /// `#rrggbb`, lower case.
    pub fn hex(self) -> &'static str {
        match self {
            Self::Unlisted => "#80a7ea",
            Self::Lilac => "#b4a0ff",
            Self::Sage => "#8fbfa0",
            Self::Amber => "#e8b460",
            Self::Coral => "#ee8a72",
            Self::Rose => "#e58bb0",
            Self::Pearl => "#d9d5ce",
            Self::Graphite => "#9ba0a9",
        }
    }
}

/// Interface density (prototype `DENS`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Density {
    Compact,
    /// The prototype's "default".
    #[default]
    #[serde(alias = "default")]
    Regular,
    /// Shown as "Roomy" in the prototype.
    Comfortable,
}

/// Row and bar heights of a density, DIP (prototype `DENS`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DensityMetrics {
    /// Sidebar tab row.
    pub row: u16,
    /// Toolbar height.
    pub bar: u16,
    /// Horizontal tab strip height.
    pub strip: u16,
    /// Sidebar width.
    pub side: u16,
    /// Interface font size.
    pub font: u16,
    /// Address field height.
    pub field: u16,
    /// Gap between the page card and the frame (Quiet).
    pub inset: u16,
}

impl Density {
    pub const ALL: [Density; 3] = [Self::Compact, Self::Regular, Self::Comfortable];

    pub fn label(self) -> &'static str {
        match self {
            Self::Compact => "Compact",
            Self::Regular => "Default",
            Self::Comfortable => "Roomy",
        }
    }

    pub fn metrics(self) -> DensityMetrics {
        match self {
            Self::Compact => DensityMetrics { row: 28, bar: 40, strip: 34, side: 212, font: 12, field: 28, inset: 6 },
            Self::Regular => DensityMetrics { row: 32, bar: 44, strip: 40, side: 232, font: 13, field: 32, inset: 8 },
            Self::Comfortable => DensityMetrics { row: 36, bar: 48, strip: 46, side: 252, font: 14, field: 36, inset: 10 },
        }
    }
}

/// The header of the new tab page: nothing (the default: the search field and the favourites
/// alone) or one of the five clock styles (prototype v2 `CLOCKS`). Saved profiles keep the clock
/// they named; the retired greeting (`greeting`) loads as `None`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ClockStyle {
    /// No header.
    #[default]
    #[serde(alias = "greeting")]
    None,
    Grotesk,
    Serif,
    Mono,
    Stacked,
    /// A small clock instead of the big one.
    Minimal,
}

impl ClockStyle {
    pub const ALL: [ClockStyle; 6] = [Self::None, Self::Grotesk, Self::Serif, Self::Mono, Self::Stacked, Self::Minimal];

    pub fn label(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::Grotesk => "Grotesk",
            Self::Serif => "Serif",
            Self::Mono => "Mono",
            Self::Stacked => "Stacked",
            Self::Minimal => "Minimal",
        }
    }
}

/// The Renaissance new tab page (PRD phase 4; Home since 0.4.1, D-027).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NewTabStyle {
    /// Clock and date, a search field, tiles of the Essentials and the most visited sites,
    /// what was blocked this session, on the optional background. Replaces the 0.4.0
    /// Typographic style (its stored name still loads as Home).
    #[default]
    #[serde(alias = "typographic")]
    Home,
    /// Nothing but the optional clock.
    Empty,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub startup: Startup,
    /// Built-in search engine id; unknown ids fall back to the default engine.
    /// (A legacy `custom_search_engines` key in old files is ignored on load.)
    pub search_engine: String,
    /// Fetch live search suggestions from the selected engine while typing in the address
    /// bar (sends the typed text to that engine; never in private windows).
    pub search_suggestions: bool,
    pub layout: Layout,
    pub theme: String,
    pub appearance: AppearanceSettings,
    pub privacy: PrivacySettings,
    pub new_tab: NewTabSettings,
    pub motion: MotionSettings,
    pub general: GeneralSettings,
    pub tabs: TabsSettings,
    pub updates: UpdateSettings,
    /// Optional account sync (D-042): which categories go to the account when signed in.
    pub account: AccountSettings,
    pub reader: ReaderSettings,
    /// Page translation (D-036).
    pub translate: TranslateSettings,
    /// Toolbar and sidebar-footer tools (D-031, Customize Interface).
    pub interface: crate::interface::InterfaceSettings,
    /// The Nero look: black, accent, radius, density, clock.
    pub nero: NeroSettings,
    /// Spaces in sidebar order (D-022); never empty after validation.
    pub spaces: Vec<SpaceDef>,
    /// Last welcome flow version the user finished or skipped; the flow shows while this is
    /// below `Settings::ONBOARDING_VERSION` (also for existing profiles, once).
    pub onboarding_version: u8,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            startup: Startup::default(),
            search_engine: SearchEngine::DEFAULT_ID.into(),
            search_suggestions: true,
            layout: Layout::default(),
            // Spec v2 A8.2: Graphite is the default preset.
            // D-041: new profiles start on Nero (existing ones keep the theme they saved).
            theme: "nero".into(),
            appearance: AppearanceSettings::default(),
            privacy: PrivacySettings::default(),
            new_tab: NewTabSettings::default(),
            motion: MotionSettings::default(),
            general: GeneralSettings::default(),
            tabs: TabsSettings::default(),
            onboarding_version: 0,
            updates: UpdateSettings::default(),
            account: AccountSettings::default(),
            reader: ReaderSettings::default(),
            translate: TranslateSettings::default(),
            interface: crate::interface::InterfaceSettings::default(),
            nero: NeroSettings::default(),
            spaces: vec![SpaceDef::default()],
        }
    }
}

/// Unique non-zero ids, trimmed names (defaulted when empty), bounded icons, validated tints;
/// at least one space.
fn validate_spaces(spaces: Vec<SpaceDef>) -> Vec<SpaceDef> {
    let mut out: Vec<SpaceDef> = Vec::with_capacity(spaces.len());
    for mut sp in spaces {
        if sp.id == 0 || out.iter().any(|o| o.id == sp.id) {
            tracing::warn!(id = sp.id, "ignoring space with an invalid or duplicate id");
            continue;
        }
        let name: String = sp.name.trim().chars().filter(|c| !c.is_control()).take(SpaceDef::MAX_NAME).collect();
        sp.name = if name.trim().is_empty() { format!("Space {}", out.len() + 1) } else { name.trim().to_owned() };
        let icon = SpaceDef::migrate_icon(sp.icon.trim());
        sp.icon = icon.chars().filter(|c| !c.is_control()).take(SpaceDef::MAX_ICON).collect();
        sp.tint = sp.tint.map(FrameTint::validated);
        if sp.theme.as_deref().is_some_and(|t| t.trim().is_empty()) {
            sp.theme = None;
        }
        out.push(sp);
    }
    if out.is_empty() {
        out.push(SpaceDef::default());
    }
    out
}

impl Settings {
    /// The effective accent as `#rrggbb` for the Nero look: the preset or custom colour, or for
    /// `FromWallpaper` the built-in wallpaper's hint; `None` when it must come from a picture
    /// (UI extracts it, falling back to the default preset).
    pub fn nero_accent_hex(&self) -> Option<String> {
        match self.nero.accent_mode {
            AccentMode::FromWallpaper => match self.scene() {
                Some(scene) => Some(scene.accent.hex().to_owned()),
                None => self.new_tab.background.accent_hint().map(|a| a.hex().to_owned()),
            },
            _ => self.nero.accent_hex(),
        }
    }

    /// Motion speed multiplier of the whole interface from the settings: 0 when the user's
    /// "Reduce motion" is on, else `motion.speed` (0.0..=1.5, 1 = design speed). Durations are
    /// divided by it. Windows' "Show animations" is not known here: the UI's
    /// `motion::nero_speed` adds it, and follows the user changing it while the browser runs.
    pub fn nero_motion_speed(&self) -> f32 {
        if self.appearance.reduce_motion { 0.0 } else { self.motion.speed }
    }

    /// The space with this id, else the first one.
    pub fn space(&self, id: u32) -> &SpaceDef {
        self.spaces.iter().find(|s| s.id == id).unwrap_or(&self.spaces[0])
    }

    /// An id not used by any space.
    pub fn next_space_id(&self) -> u32 {
        self.spaces.iter().map(|s| s.id).max().unwrap_or(0).saturating_add(1).max(1)
    }
}

fn normalize_hosts(hosts: &[String]) -> Vec<String> {
    let mut out: Vec<String> = hosts
        .iter()
        .map(|h| h.trim().trim_end_matches('.').to_ascii_lowercase())
        .filter(|h| {
            !h.is_empty()
                && h.len() <= 253
                && h.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.')
        })
        .collect();
    out.sort();
    out.dedup();
    out
}

/// Valid hosts, one entry per host, entries that change something, at most
/// [`MAX_SHIELD_SITES`].
fn validate_shield_sites(sites: Vec<SiteShieldsSetting>) -> Vec<SiteShieldsSetting> {
    let mut out: Vec<SiteShieldsSetting> = Vec::new();
    for mut s in sites {
        let Some(host) = normalize_hosts(std::slice::from_ref(&s.host)).pop() else { continue };
        s.host = host;
        if s.is_empty() || out.iter().any(|o| o.host == s.host) {
            continue;
        }
        out.push(s);
        if out.len() == MAX_SHIELD_SITES {
            break;
        }
    }
    out
}

fn valid_doh_template(t: &str) -> bool {
    url::Url::parse(&t.replace("{?dns}", "")).is_ok_and(|u| u.scheme() == "https" && u.host_str().is_some())
}

impl Settings {
    /// Current welcome flow version (bump to show a reworked flow once more).
    /// 2: the short five-step flow (redesign PRD), shown once more to existing profiles.
    pub const ONBOARDING_VERSION: u8 = 2;

    pub fn needs_onboarding(&self) -> bool {
        self.onboarding_version < Self::ONBOARDING_VERSION
    }

    /// One-time changes for profiles saved by older versions, keyed by the welcome version
    /// they finished. Before version 2 the motion default was Balanced (springs, travel);
    /// the calm Minimal is the default now, and a profile still on the old default moves to
    /// it. Finishing or skipping the welcome records version 2, so a later choice of
    /// Balanced sticks.
    fn migrated(mut self) -> Self {
        if self.onboarding_version < 2 && self.motion.preset == MotionPreset::Balanced {
            self.motion.preset = MotionPreset::Minimal;
        }
        self
    }

    /// Falls back to the default engine when the selected id is unknown, and clamps the rest.
    pub fn validated(mut self) -> Self {
        if !builtin_engines().iter().any(|e| e.id == self.search_engine) {
            self.search_engine = SearchEngine::DEFAULT_ID.into();
        }
        if self.theme.trim().is_empty() {
            self.theme = Settings::default().theme;
        }
        self.appearance.ui_font_size = self.appearance.ui_font_size.clamp(11, 18);
        self.appearance.sidebar_width = self.appearance.sidebar_width.clamp(200, 420);
        self.appearance.page_radius = self.appearance.page_radius.min(12);
        self.appearance.tint = std::mem::take(&mut self.appearance.tint).validated();
        self.appearance.reveal_delay_ms = self.appearance.reveal_delay_ms.min(1000);
        self.reader.size = self.reader.size.clamp(*ReaderSettings::SIZES.start(), *ReaderSettings::SIZES.end());
        self.interface = std::mem::take(&mut self.interface).validated();
        self.new_tab = std::mem::take(&mut self.new_tab).validated();
        self.translate = std::mem::take(&mut self.translate).validated();
        self.nero = std::mem::take(&mut self.nero).validated();

        if self.tabs.sleep_after_min != 0 {
            self.tabs.sleep_after_min = self.tabs.sleep_after_min.clamp(5, 1440);
        }
        self.tabs.sleep_exceptions = normalize_hosts(&self.tabs.sleep_exceptions);
        self.spaces = validate_spaces(std::mem::take(&mut self.spaces));
        let url = self.general.homepage_url.trim();
        let valid = url::Url::parse(url).is_ok_and(|u| matches!(u.scheme(), "http" | "https"));
        if !valid {
            self.general.homepage_url.clear();
            if self.general.homepage == Homepage::Custom {
                self.general.homepage = Homepage::NewTab;
            }
        }
        self.motion = self.motion.validated();
        self.privacy.blocking_exceptions = normalize_hosts(&self.privacy.blocking_exceptions);
        self.privacy.shields.sites = validate_shield_sites(std::mem::take(&mut self.privacy.shields.sites));
        let sh = &mut self.privacy.shields;
        sh.forget_sites = normalize_hosts(&sh.forget_sites);
        sh.forget_sites.truncate(MAX_SHIELD_SITES);
        sh.disabled_lists.retain(|n| !n.is_empty() && n.len() <= 128 && !n.contains(['/', '\\', ':']) && n != "." && n != "..");
        sh.disabled_lists.sort();
        sh.disabled_lists.dedup();
        sh.disabled_lists.truncate(MAX_DISABLED_LISTS);
        sh.custom_filters = clean_filters(&sh.custom_filters);
        if !self.privacy.doh_template.is_empty() && !valid_doh_template(&self.privacy.doh_template) {
            tracing::warn!("ignoring invalid DoH template");
            self.privacy.doh_template.clear();
        }
        if self.privacy.doh_template.is_empty() {
            self.privacy.doh_mode = DohMode::Off;
        }
        self
    }

    /// The engine-level privacy policy implied by these settings. Single source
    /// of truth for what each privacy mode means.
    pub fn privacy_config(&self) -> veil_engine::PrivacyConfig {
        use veil_engine::{DnsOverHttps, PrivacyConfig, WebRtcIpPolicy};
        let p = &self.privacy;
        let doh = match p.doh_mode {
            DohMode::Off => DnsOverHttps::Off,
            DohMode::Automatic => DnsOverHttps::Automatic { template: p.doh_template.clone() },
            DohMode::Secure => DnsOverHttps::Secure { template: p.doh_template.clone() },
        };
        let (https_only, cookies, hide_ip) = match p.mode {
            PrivacyMode::Standard => (false, true, true),
            PrivacyMode::Strict => (true, true, true),
            PrivacyMode::Custom => (p.https_only, p.block_third_party_cookies, p.hide_local_ip_webrtc),
        };
        PrivacyConfig {
            https_only,
            block_third_party_cookies: cookies,
            webrtc_ip_policy: if hide_ip { WebRtcIpPolicy::DefaultPublicInterfaceOnly } else { WebRtcIpPolicy::Default },
            dns_over_https: doh,
        }
    }

    /// Whether network content blocking is on (always on in Standard/Strict).
    pub fn content_blocking_enabled(&self) -> bool {
        self.privacy.mode != PrivacyMode::Custom || self.privacy.content_blocking
    }

    /// The default tracker blocking in force: `Off` when content blocking is off.
    pub fn default_trackers(&self) -> TrackersSetting {
        match self.privacy.shields.trackers {
            _ if !self.content_blocking_enabled() => TrackersSetting::Off,
            TrackersSetting::Off => TrackersSetting::Off,
            t => t,
        }
    }

    /// The site's own Shields entry (exact host).
    pub fn site_shields(&self, host: &str) -> Option<&SiteShieldsSetting> {
        self.privacy.shields.sites.iter().find(|s| s.host.eq_ignore_ascii_case(host))
    }

    /// Whether "Forget me when I close this site" covers `host` (its entry or a parent's).
    pub fn forgets(&self, host: &str) -> bool {
        let host = host.to_ascii_lowercase();
        self.privacy.shields.forget_sites.iter().any(|e| host == *e || host.ends_with(&format!(".{e}")))
    }

    /// Whether Shields are down on `host` (an exception for it or a parent domain).
    pub fn shields_down(&self, host: &str) -> bool {
        let host = host.to_ascii_lowercase();
        self.privacy.blocking_exceptions.iter().any(|e| host == *e || host.ends_with(&format!(".{e}")))
    }

    /// Every site's protections, for the engine (D-033). Single source of truth for what the
    /// Shields settings mean.
    pub fn shields_config(&self) -> veil_engine::ShieldsConfig {
        use veil_engine::{CookiePolicy, FingerprintLevel, ShieldsConfig, SiteShields, TrackerLevel};
        let sh = &self.privacy.shields;
        let cross_site = self.privacy_config().block_third_party_cookies;
        let trackers = |t: TrackersSetting| match t {
            TrackersSetting::Off => TrackerLevel::Off,
            TrackersSetting::Standard => TrackerLevel::Standard,
            TrackersSetting::Aggressive => TrackerLevel::Aggressive,
        };
        let cookies = |all: bool| match (all, cross_site) {
            (true, _) => CookiePolicy::BlockAll,
            (false, true) => CookiePolicy::BlockCrossSite,
            (false, false) => CookiePolicy::AllowAll,
        };
        let fp = |f: FingerprintSetting| match f {
            FingerprintSetting::Off => FingerprintLevel::Off,
            FingerprintSetting::Standard => FingerprintLevel::Standard,
            FingerprintSetting::Strict => FingerprintLevel::Strict,
        };
        let defaults = SiteShields {
            trackers: trackers(self.default_trackers()),
            https_upgrade: sh.https_upgrade,
            block_scripts: sh.block_scripts,
            cookies: cookies(sh.block_all_cookies),
            fingerprinting: fp(sh.fingerprinting),
        };
        let mut sites: Vec<(String, SiteShields)> = sh
            .sites
            .iter()
            .filter(|s| !self.shields_down(&s.host))
            .map(|s| {
                let v = SiteShields {
                    trackers: s.trackers.map_or(defaults.trackers, trackers),
                    https_upgrade: s.https_upgrade.unwrap_or(defaults.https_upgrade),
                    block_scripts: s.block_scripts.unwrap_or(defaults.block_scripts),
                    cookies: s.block_all_cookies.map_or(defaults.cookies, cookies),
                    fingerprinting: s.fingerprinting.map_or(defaults.fingerprinting, fp),
                };
                (s.host.clone(), v)
            })
            .collect();
        let down = SiteShields { cookies: cookies(false), ..SiteShields::DOWN };
        sites.extend(self.privacy.blocking_exceptions.iter().map(|h| (h.clone(), down)));
        ShieldsConfig { defaults, sites }
    }

    /// The built-in engines.
    pub fn engines(&self) -> Vec<SearchEngine> {
        builtin_engines()
    }

    /// The selected engine (default engine when the id is unknown).
    pub fn search_engine(&self) -> SearchEngine {
        let engines = self.engines();
        engines
            .iter()
            .find(|e| e.id == self.search_engine)
            .or_else(|| engines.iter().find(|e| e.id == SearchEngine::DEFAULT_ID))
            .cloned()
            .expect("builtin default engine exists")
    }

    /// Missing file -> defaults. Parse error -> defaults, the bad file is kept
    /// as `<name>.bad`.
    /// Load the profile's settings. A profile that already existed without a settings file
    /// (`existing_profile`: its data predates this launch) keeps the layout it was using, the
    /// pre-Obsidian defaults (vertical tabs, Graphite theme), instead of switching; the
    /// choice is saved so it sticks.
    pub fn load_for_profile(path: &Path, existing_profile: bool) -> Settings {
        if existing_profile && !path.exists() {
            let mut s = Settings { layout: Layout::Vertical, theme: "graphite".into(), ..Settings::default() };
            s.appearance.sidebar_width = 236;
            if let Err(e) = s.save(path) {
                tracing::warn!("cannot save settings {}: {e}", path.display());
            }
            return s;
        }
        Self::load(path)
    }

    pub fn load(path: &Path) -> Settings {
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Settings::default(),
            Err(e) => {
                tracing::warn!("cannot read settings {}: {e}", path.display());
                return Settings::default();
            }
        };
        match toml::from_str::<Settings>(&text) {
            Ok(s) => s.migrated().validated(),
            Err(e) => {
                tracing::warn!("settings {} unparseable ({e}); using defaults", path.display());
                let mut bad = path.as_os_str().to_owned();
                bad.push(".bad");
                if let Err(e) = std::fs::rename(path, PathBuf::from(bad)) {
                    tracing::warn!("could not preserve bad settings file: {e}");
                }
                Settings::default()
            }
        }
    }

    /// Atomic save: write a temp file in the same directory, then rename over.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let text = toml::to_string_pretty(self).map_err(std::io::Error::other)?;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let mut tmp = path.as_os_str().to_owned();
        tmp.push(".tmp");
        let tmp = PathBuf::from(tmp);
        {
            let mut f = std::fs::File::create(&tmp)?;
            f.write_all(text.as_bytes())?;
            f.sync_all()?;
        }
        std::fs::rename(&tmp, path).inspect_err(|_| {
            let _ = std::fs::remove_file(&tmp);
        })
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn account_section_defaults_and_round_trip() {
        let s = super::Settings::default();
        assert!(s.account.sync_settings && s.account.sync_bookmarks && s.account.sync_history && s.account.any());
        // Profiles saved before D-042 have no [account] table and load with the defaults.
        let old: super::Settings = toml::from_str("theme = \"nero\"\n").unwrap();
        assert_eq!(old.account, super::AccountSettings::default());
        let mut s = super::Settings::default();
        s.account.sync_history = false;
        let text = toml::to_string_pretty(&s).unwrap();
        assert!(text.contains("[account]"));
        let back: super::Settings = toml::from_str(&text).unwrap();
        assert_eq!(back.validated().account, s.account);
        let none = super::AccountSettings { sync_settings: false, sync_bookmarks: false, sync_history: false };
        assert!(!none.any());
    }

    #[test]
    fn organisation_settings_validation() {
        let mut s = Settings::default();
        assert_eq!(s.spaces.len(), 1);
        assert_eq!(s.tabs.archive_after, ArchiveAfter::Hours24);
        assert!(!s.tabs.space_button, "the space button is asked for, never there by itself");
        s.spaces = vec![
            SpaceDef { id: 0, ..SpaceDef::default() },
            SpaceDef { id: 3, name: "  Work\u{7}  ".into(), icon: "x".repeat(40), ..SpaceDef::default() },
            SpaceDef { id: 3, name: "dup".into(), ..SpaceDef::default() },
            SpaceDef { id: 7, name: "   ".into(), theme: Some(" ".into()), ..SpaceDef::default() },
        ];
        s.tabs.sleep_after_min = 2;
        s.appearance.reveal_delay_ms = 5000;
        let v = s.validated();
        assert_eq!(v.spaces.iter().map(|s| s.id).collect::<Vec<_>>(), vec![3, 7]);
        assert_eq!(v.spaces[0].name, "Work");
        assert_eq!(v.spaces[0].icon.chars().count(), SpaceDef::MAX_ICON);
        assert_eq!(v.spaces[1].name, "Space 2");
        assert_eq!(v.spaces[1].theme, None);
        assert_eq!(v.tabs.sleep_after_min, 5);
        assert_eq!(v.appearance.reveal_delay_ms, 1000);
        assert_eq!(v.next_space_id(), 8);
        assert_eq!(v.space(42).id, 3);
        let empty = Settings { spaces: Vec::new(), ..Settings::default() }.validated();
        assert_eq!(empty.spaces, vec![SpaceDef::default()]);
        // TOML round trip, including the renamed archive values and absent overrides.
        let text = toml::to_string(&v).unwrap();
        assert!(text.contains("archive_after = \"24h\""));
        let back: Settings = toml::from_str(&text).unwrap();
        assert_eq!(back.spaces, v.spaces);
        let off: Settings = toml::from_str("[tabs]\narchive_after = \"never\"\n").unwrap();
        assert_eq!(off.tabs.archive_after.duration(), None);
    }

    #[test]
    fn space_emoji_become_icon_names() {
        let s = Settings {
            spaces: vec![
                SpaceDef { id: 1, name: "Work".into(), icon: "\u{1F4BC}".into(), ..SpaceDef::default() },
                SpaceDef { id: 2, name: "World".into(), icon: "\u{1F30D}".into(), ..SpaceDef::default() },
                SpaceDef { id: 3, name: "Odd".into(), icon: "\u{1F984}".into(), ..SpaceDef::default() },
            ],
            ..Settings::default()
        }
        .validated();
        assert_eq!(s.spaces[0].icon, "briefcase");
        assert_eq!(s.spaces[1].icon, "globe-hemisphere-west");
        // Not one of the former curated emoji: kept; the UI shows the initial for it.
        assert_eq!(s.spaces[2].icon, "\u{1F984}");
    }

    #[test]
    fn calm_motion_default_and_one_time_migration() {
        assert_eq!(Settings::default().motion.preset, MotionPreset::Minimal);
        let dir = std::env::temp_dir().join(format!("veil-motion-migration-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.toml");
        // A profile from 0.3 and earlier: finished welcome v1, still on the old default.
        let mut old = Settings { onboarding_version: 1, ..Settings::default() };
        old.motion.preset = MotionPreset::Balanced;
        old.save(&path).unwrap();
        assert_eq!(Settings::load(&path).motion.preset, MotionPreset::Minimal);
        // Another deliberate choice is kept.
        old.motion.preset = MotionPreset::Expressive;
        old.save(&path).unwrap();
        assert_eq!(Settings::load(&path).motion.preset, MotionPreset::Expressive);
        // After the new welcome, Balanced is a choice and sticks.
        let chosen = Settings { onboarding_version: Settings::ONBOARDING_VERSION, motion: MotionSettings { preset: MotionPreset::Balanced, ..MotionSettings::default() }, ..Settings::default() };
        chosen.save(&path).unwrap();
        assert_eq!(Settings::load(&path).motion.preset, MotionPreset::Balanced);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn single_toolbar_and_auto_compact() {
        // New profiles: compact only on small displays; an explicit choice is kept everywhere.
        let d = Settings::default().appearance.auto_hide;
        assert_eq!(d, AutoHide::Auto);
        assert_eq!(d.resolve(1366.0), AutoHide::Sidebar);
        assert_eq!(d.resolve(1280.0), AutoHide::Sidebar);
        assert_eq!(d.resolve(1920.0), AutoHide::Off);
        assert_eq!(AutoHide::Off.resolve(1024.0), AutoHide::Off);
        assert_eq!(AutoHide::All.resolve(2560.0), AutoHide::All);
        let saved: Settings = toml::from_str("[appearance]\nauto_hide = 'off'\n").unwrap();
        assert_eq!(saved.appearance.auto_hide, AutoHide::Off);
        let round = toml::to_string(&Settings { layout: Layout::Single, ..Settings::default() }).unwrap();
        let back: Settings = toml::from_str(&round).unwrap();
        assert_eq!((back.layout, back.appearance.auto_hide), (Layout::Single, AutoHide::Auto));
        assert!(Layout::Single.has_sidebar() && Layout::Vertical.has_sidebar() && !Layout::Horizontal.has_sidebar());
        assert_eq!(Layout::Single.classic(), Layout::Vertical);
        assert_eq!(Layout::Zen.classic(), Layout::Zen);
    }

    #[test]
    fn nero_defaults_match_the_prototype() {
        let s = Settings::default();
        assert_eq!(s.nero.black, BlackVariant::Tide);
        assert_eq!((s.nero.marker, s.nero.glow), (TabMarker::None, false));
        let dot: Settings = toml::from_str("[nero]\nmarker = 'dot'\n").unwrap();
        assert_eq!(dot.nero.marker, TabMarker::Dot);
        assert_eq!((s.nero.radius, s.nero.density, s.nero.clock), (10, Density::Regular, ClockStyle::Grotesk));
        // The retired greeting loads as the default (no header); the retired glow is forced off;
        // a saved marker is kept.
        let old: Settings = toml::from_str("[nero]\nclock = 'greeting'\nglow = true\nmarker = 'line'\n").unwrap();
        let old = old.validated();
        assert_eq!((old.nero.clock, old.nero.glow, old.nero.marker), (ClockStyle::None, false, TabMarker::Line));
        // Monograms: neutral by default, a saved choice is kept.
        assert!(!s.appearance.signature.monograms);
        let coloured: Settings = toml::from_str("[appearance.signature]\nmonograms = true\n").unwrap();
        assert!(coloured.appearance.signature.monograms);
        assert_eq!(s.nero_accent_hex().as_deref(), Some("#80a7ea"));
        assert_eq!((s.new_tab.background, s.new_tab.photo.as_str()), (NtpBackground::Photo, "ridge"));
        // Saved header and wallpaper choices are kept.
        let saved: Settings = toml::from_str("[nero]\nclock = 'grotesk'\n[new_tab]\nbackground = 'ambient'\n").unwrap();
        assert_eq!((saved.nero.clock, saved.new_tab.background), (ClockStyle::Grotesk, NtpBackground::Ambient));
        assert_eq!(s.nero_motion_speed(), 1.0);
        assert_eq!((s.nero.radius_popover(), s.nero.radius_control(), s.nero.radius_field()), (10.0, 7.0, 7.0));
        assert_eq!((Density::Regular.metrics().row, Density::Regular.metrics().side, Density::Regular.metrics().inset), (32, 232, 8));
        assert_eq!(BlackVariant::Oled.palette().void, "#000000");
        assert_eq!(AccentPreset::ALL.len(), 8);
    }

    #[test]
    fn nero_round_trip_and_validation() {
        let mut s = Settings::default();
        s.nero = NeroSettings {
            black: BlackVariant::Warm,
            accent_mode: AccentMode::Custom,
            accent: AccentPreset::Coral,
            accent_custom: "#AABBCC".into(),
            radius: 4,
            density: Density::Comfortable,
            clock: ClockStyle::Stacked,
            glow: true,
            marker: TabMarker::Dot,
            mode: NeroMode::Light,
        };
        s.new_tab.background = NtpBackground::Silk;
        let back: Settings = toml::from_str(&toml::to_string(&s).unwrap()).unwrap();
        assert_eq!(back, s);
        let v = back.validated();
        assert_eq!(v.nero_accent_hex().as_deref(), Some("#aabbcc"));
        assert_eq!(v.nero.radius_control(), 3.0);
        let bad: Settings =
            toml::from_str("[nero]\nradius = 200\naccent_custom = 'red'\naccent_mode = 'custom'\ndensity = 'default'\n").unwrap();
        let bad = bad.validated();
        assert_eq!(bad.nero.radius, 20);
        assert_eq!(bad.nero.density, Density::Regular);
        assert_eq!(bad.nero_accent_hex().as_deref(), Some("#80a7ea"));
        assert!(toml::from_str::<Settings>("[nero]\nblack = 'purple'\n").is_err());
        let light: Settings = toml::from_str("[nero]\nmode = 'light'\n").unwrap();
        assert_eq!(light.validated().nero.mode, NeroMode::Light);
        assert_eq!(Settings::default().nero.mode, NeroMode::Dark);
        // The tones Light lacks are drawn (and chosen) as Graphite.
        assert_eq!(BlackVariant::offered(NeroMode::Light), &BlackVariant::LIGHT);
        assert!(BlackVariant::Graphite.chosen(BlackVariant::Oled, NeroMode::Light));
        assert!(!BlackVariant::Graphite.chosen(BlackVariant::Oled, NeroMode::Dark));
        assert_eq!(BlackVariant::Cool.light_palette(), BlackVariant::Graphite.light_palette());
    }

    #[test]
    fn old_accent_ids_and_saved_tones_still_load() {
        // Accents that left the picker load as their nearest Quiet preset.
        for (id, want) in [("lime", AccentPreset::Sage), ("mint", AccentPreset::Sage), ("ember", AccentPreset::Coral), ("sky", AccentPreset::Unlisted)] {
            let s: Settings = toml::from_str(&format!("[nero]\naccent = '{id}'\n")).unwrap();
            assert_eq!(s.validated().nero.accent, want, "{id}");
        }
        let lime: Settings = toml::from_str("[nero]\nblack = 'navy'\naccent_mode = 'preset'\naccent = 'lime'\nradius = 14\n").unwrap();
        let lime = lime.validated();
        assert_eq!(lime.nero.accent, AccentPreset::Sage);
        assert_eq!(lime.nero_accent_hex().as_deref(), Some("#8fbfa0"));
        // A saved tone is kept; a profile that never saved one gets the new default.
        assert_eq!(lime.nero.black, BlackVariant::Navy);
        let fresh: Settings = toml::from_str("[nero]\nradius = 10\n").unwrap();
        assert_eq!(fresh.nero.black, BlackVariant::Tide);
        // Saving writes the new ids.
        assert!(toml::to_string(&lime).unwrap().contains("accent = \"sage\""));
    }

    #[test]
    fn pre_nero_profile_keeps_its_choices() {
        let old: Settings = toml::from_str(
            "layout = 'vertical'\ntheme = 'graphite'\n[new_tab]\nbackground = 'rings'\n[appearance]\npage_radius = 5\n",
        )
        .unwrap();
        let old = old.validated();
        assert_eq!((old.layout, old.theme.as_str(), old.new_tab.background), (Layout::Vertical, "graphite", NtpBackground::Rings));
        assert_eq!(old.appearance.page_radius, 5);
        assert_eq!(old.nero, NeroSettings::default());
        // A saved Daily choice stays Daily; the new default only applies to unsaved ones.
        let daily: Settings = toml::from_str("[new_tab]\nbackground = 'daily'\n").unwrap();
        assert_eq!(daily.new_tab.background, NtpBackground::Daily);
        // From wallpaper: built-ins hint, pictures need the UI.
        let mut s = Settings::default();
        s.nero.accent_mode = AccentMode::FromWallpaper;
        s.new_tab.background = NtpBackground::Ambient;
        assert_eq!(s.nero_accent_hex().as_deref(), Some("#80a7ea"));
        s.new_tab.background = NtpBackground::Eclipse;
        assert_eq!(s.nero_accent_hex().as_deref(), Some("#e8b460"));
        s.new_tab.background = NtpBackground::Custom;
        assert_eq!(s.nero_accent_hex(), None);
        s.appearance.reduce_motion = true;
        assert_eq!(s.nero_motion_speed(), 0.0);
    }

    #[test]
    fn translate_settings_are_validated() {
        let mut s = Settings::default();
        assert!(s.translate.offer);
        s.translate.target = "IT; x".into();
        s.translate.never_languages = vec!["de".into(), "de".into(), "Bad!".into(), "zh_hant".into()];
        s.translate.never_sites = vec!["Example.COM".into(), "bad host".into()];
        let v = s.validated();
        assert_eq!(v.translate.target, "");
        assert_eq!(v.translate.never_languages, vec!["de".to_string(), "zh_hant".to_string()]);
        assert_eq!(v.translate.never_sites, vec!["example.com".to_string()]);
        assert!(v.translate.site_excluded("news.example.com"));
        assert!(!v.translate.site_excluded("badexample.com"));
        let parsed: Settings = toml::from_str("[translate]\nengine = \"google\"\n").unwrap();
        assert_eq!(parsed.translate.engine, TranslateEngine::Google);
        assert!(parsed.translate.offer);
    }

    #[test]
    fn new_tab_customization_is_validated() {
        let d = Settings::default().new_tab;
        assert!(d.show_background && d.show_search && d.show_top_sites && d.home_clock && d.show_stats);
        assert_eq!((d.top_sites, d.top_site_rows, d.clock_format), (TopSites::Frequent, 1, ClockFormat::Auto));
        let s: Settings = toml::from_str(
            "[new_tab]\nbackground = 'gradient'\ngradient = 99\ncolor = '#ABCDEF'\ntop_site_rows = 7\nclock_format = '12h'\n\
             top_sites = 'favorites'\nsearch_engines = ['google', 'nope', 'google', 'bing']\nsearch_engine = 'nope'\n\
             hidden_sites = ['Example.com', 'bad host', 'example.com']\n",
        )
        .unwrap();
        let nt = s.validated().new_tab;
        assert_eq!((nt.background, nt.gradient, nt.color.as_str()), (NtpBackground::Gradient, 0, "#abcdef"));
        assert_eq!((nt.top_site_rows, nt.clock_format, nt.top_sites), (2, ClockFormat::H12, TopSites::Favorites));
        assert_eq!(nt.search_engines, vec!["google".to_string(), "bing".to_string()]);
        assert_eq!(nt.search_engine, "");
        assert_eq!(nt.hidden_sites, vec!["example.com".to_string()]);
        assert!(nt.site_hidden("www.example.com") && nt.site_hidden("a.example.com") && !nt.site_hidden("notexample.com"));
        assert_eq!(nt.offered_engines("duckduckgo"), vec!["duckduckgo", "google", "bing"]);
        let mut nt = nt;
        assert_eq!(nt.field_engine("duckduckgo"), "duckduckgo");
        nt.search_engine = "bing".into();
        assert_eq!(nt.field_engine("duckduckgo"), "bing");
        nt.search_engines.clear();
        assert_eq!(nt.field_engine("duckduckgo"), "duckduckgo");
        let bad: Settings = toml::from_str("[new_tab]\ncolor = 'red'\n").unwrap();
        assert_eq!(bad.validated().new_tab.color, NewTabSettings::default().color);
        nt.show_background = false;
        assert!(!nt.background_shown());
    }

    #[test]
    fn signature_touches_and_new_tab_style() {
        // Every touch but the coloured monograms is on by default; a profile can turn one off; the old grain key is ignored.
        let d = Settings::default();
        assert_eq!(d.appearance.signature, Signature::default());
        assert!(d.appearance.signature.ink && d.appearance.signature.paper);
        assert_eq!(d.new_tab.style, NewTabStyle::Home);
        let saved: Settings =
            toml::from_str("[appearance]\ngrain = 40\n[appearance.signature]\nthread = false\nink = false\n[new_tab]\nstyle = 'empty'\n").unwrap();
        // `thread` (removed in 0.4.1, D-027) is ignored like `grain`.
        assert!(!saved.appearance.signature.ink && !saved.appearance.signature.monograms);
        assert_eq!(saved.new_tab.style, NewTabStyle::Empty);
        // 0.4.0's Typographic page loads as Home; the background is on unless turned off.
        let old: Settings = toml::from_str("[new_tab]\nstyle = 'typographic'\n").unwrap();
        assert_eq!(old.new_tab.style, NewTabStyle::Home);
        assert_eq!(old.new_tab.background, NtpBackground::Photo);
        // An unknown photograph (a later version's) shows the default one.
        let odd: Settings = toml::from_str("[new_tab]\nphoto = 'mars'\n").unwrap();
        assert_eq!(odd.validated().new_tab.photo, "ridge");
        let picked: Settings =
            toml::from_str("[new_tab]\nwallpaper = false\nbackground = 'custom'\ncustom_background = 'C:/p.jpg'\n").unwrap();
        assert_eq!((picked.new_tab.background, picked.new_tab.custom_background.as_str()), (NtpBackground::Custom, "C:/p.jpg"));
        assert!(toml::to_string(&old).unwrap().contains("style = \"home\""));
    }

    #[test]
    fn frame_tint_validation_and_onboarding() {
        let mut s = Settings::default();
        assert!(s.needs_onboarding());
        s.appearance.tint = FrameTint { colors: vec!["#ff8800".into(), "nope".into(), "#00AAFF".into(), "#111111".into(), "#222222".into()], angle: 450, intensity: 250 };
        s.appearance.page_radius = 40;
        s.onboarding_version = Settings::ONBOARDING_VERSION;
        let v = s.validated();
        assert_eq!(v.appearance.tint.colors, vec!["#FF8800", "#00AAFF", "#111111"]);
        assert_eq!(v.appearance.tint.angle, 90);
        assert_eq!(v.appearance.tint.intensity, 100);
        assert_eq!(v.appearance.page_radius, 12);
        assert!(!v.needs_onboarding());
        // Profiles written before D-020 have none of these keys and keep working.
        let old: Settings = toml::from_str("theme = 'graphite'
[appearance]
sidebar_width = 240
").unwrap();
        assert_eq!(old.appearance.page_radius, 8);
        assert!(old.appearance.tint.colors.is_empty());
        assert!(old.needs_onboarding());
    }

    use super::*;

    #[test]
    fn missing_file_is_default() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(Settings::load(&d.path().join("settings.toml")), Settings::default());
    }

    #[test]
    fn new_profile_horizontal_existing_profile_keeps_vertical() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("settings.toml");
        assert_eq!(Settings::load_for_profile(&p, false).layout, Layout::Horizontal);
        assert_eq!(Settings::load_for_profile(&p, false).theme, "nero");
        assert!(!p.exists(), "a new profile writes nothing until a change");
        assert_eq!(Settings::load_for_profile(&p, true).layout, Layout::Vertical);
        assert_eq!(Settings::load(&p).layout, Layout::Vertical, "the legacy choice is saved");
        assert_eq!(Settings::load(&p).theme, "graphite");
        // A saved choice always wins.
        let s = Settings { layout: Layout::Zen, ..Default::default() };
        s.save(&p).unwrap();
        assert_eq!(Settings::load_for_profile(&p, true).layout, Layout::Zen);
    }

    #[test]
    fn round_trip_and_atomic() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("sub").join("settings.toml");
        let s = Settings {
            startup: Startup::NewTab,
            search_engine: "brave".into(),
            layout: Layout::Vertical,
            theme: "paper".into(),
            search_suggestions: false,
            ..Default::default()
        };
        s.save(&p).unwrap();
        s.save(&p).unwrap();
        assert_eq!(Settings::load(&p), s);
        assert!(!d.path().join("sub").join("settings.toml.tmp").exists());
    }

    #[test]
    fn partial_and_unknown_fields() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("settings.toml");
        std::fs::write(&p, "layout = \"zen\"\nfuture_key = 1\n[future_table]\na = 2\n").unwrap();
        let s = Settings::load(&p);
        assert_eq!(s.layout, Layout::Zen);
        assert_eq!(s.search_engine, "duckduckgo");
        assert_eq!(s.startup, Startup::RestoreSession);
    }

    #[test]
    fn bad_file_kept() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("settings.toml");
        std::fs::write(&p, "layout = [[[").unwrap();
        assert_eq!(Settings::load(&p), Settings::default());
        assert!(d.path().join("settings.toml.bad").exists());
        assert!(!p.exists());
    }

    #[test]
    fn unknown_engine_falls_back() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("settings.toml");
        std::fs::write(&p, "search_engine = \"nope\"\n").unwrap();
        let s = Settings::load(&p);
        assert_eq!(s.search_engine, "duckduckgo");
        assert_eq!(s.search_engine().id, "duckduckgo");
    }

    #[test]
    fn legacy_custom_engines_key_is_ignored() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("settings.toml");
        std::fs::write(
            &p,
            "search_engine = \"mine\"\n[[custom_search_engines]]\nid = \"mine\"\nname = \"M\"\ntemplate = \"https://m.example/?q={query}\"\n",
        )
        .unwrap();
        let s = Settings::load(&p);
        assert_eq!(s.search_engine, "duckduckgo");
        assert!(s.search_suggestions, "defaults for missing keys");
        // Saving drops the legacy key.
        s.save(&p).unwrap();
        assert!(!std::fs::read_to_string(&p).unwrap().contains("custom_search_engines"));
    }

    #[test]
    fn removed_engine_ids_fall_back() {
        let s = Settings { search_engine: "mojeek".into(), ..Settings::default() }.validated();
        assert_eq!(s.search_engine().id, "duckduckgo");
        let s = Settings { search_engine: "kagi".into(), ..Settings::default() }.validated();
        assert_eq!(s.search_engine().id, "kagi");
    }

    #[test]
    fn search_suggestions_default_on_and_round_trips() {
        assert!(Settings::default().search_suggestions);
        let s: Settings = toml::from_str("search_suggestions = false\n").unwrap();
        assert!(!s.search_suggestions);
    }

    #[test]
    fn privacy_modes_map_to_engine_config() {
        let mut st = Settings::default();
        let c = st.privacy_config();
        assert!(!c.https_only && c.block_third_party_cookies);
        st.privacy.mode = PrivacyMode::Strict;
        assert!(st.privacy_config().https_only);
        st.privacy.mode = PrivacyMode::Custom;
        st.privacy.block_third_party_cookies = false;
        st.privacy.content_blocking = false;
        assert!(!st.privacy_config().block_third_party_cookies);
        assert!(!st.content_blocking_enabled());
        st.privacy.mode = PrivacyMode::Standard;
        assert!(st.content_blocking_enabled(), "standard mode always blocks");
    }

    #[test]
    fn forget_sites_and_filter_lists_are_validated() {
        assert_eq!(forget_host("WWW.Example.com."), "example.com");
        assert_eq!(forget_host("www.localhost"), "www.localhost");
        assert_eq!(forget_host("shop.example.com"), "shop.example.com");
        let mut st = Settings::default();
        st.privacy.shields.forget_sites = vec!["Example.com".into(), "bad host".into(), "example.com".into()];
        st.privacy.shields.disabled_lists = vec!["easylist.txt".into(), "../x.txt".into(), String::new(), "easylist.txt".into()];
        st.privacy.shields.custom_filters =
            vec!["  ||ads.example^ ".into(), "! comment".into(), "a##.b\nc##.d".into(), "||ads.example^".into(), "x".repeat(MAX_FILTER_LEN + 1)];
        let st = st.validated();
        assert_eq!(st.privacy.shields.forget_sites, ["example.com"]);
        assert_eq!(st.privacy.shields.disabled_lists, ["easylist.txt"]);
        assert_eq!(st.privacy.shields.custom_filters, ["||ads.example^", "a##.b", "c##.d"]);
        assert!(st.forgets("example.com") && st.forgets("www.example.com") && !st.forgets("notexample.com"));
        let toml = toml::to_string(&st).unwrap();
        let back: Settings = toml::from_str(&toml).unwrap();
        assert_eq!(back.privacy.shields, st.privacy.shields);
    }

    #[test]
    fn shields_config_resolves_defaults_sites_and_shields_down() {
        use veil_engine::{CookiePolicy, FingerprintLevel, SiteShields, TrackerLevel};
        let mut st = Settings::default();
        let c = st.shields_config();
        assert_eq!(c.defaults, SiteShields::default(), "defaults match the engine's");
        assert!(c.sites.is_empty());

        st.privacy.shields.sites = vec![
            SiteShieldsSetting { host: " News.Example ".into(), trackers: Some(TrackersSetting::Aggressive), ..Default::default() },
            SiteShieldsSetting { host: "news.example".into(), block_scripts: Some(true), ..Default::default() },
            SiteShieldsSetting { host: "empty.example".into(), ..Default::default() },
            SiteShieldsSetting { host: "bad host".into(), block_scripts: Some(true), ..Default::default() },
            SiteShieldsSetting { host: "shop.example".into(), block_all_cookies: Some(true), fingerprinting: Some(FingerprintSetting::Off), ..Default::default() },
            SiteShieldsSetting { host: "www.down.example".into(), block_scripts: Some(true), ..Default::default() },
        ];
        st.privacy.blocking_exceptions = vec!["down.example".into()];
        let st = st.validated();
        let hosts: Vec<_> = st.privacy.shields.sites.iter().map(|s| s.host.as_str()).collect();
        assert_eq!(hosts, ["news.example", "shop.example", "www.down.example"], "first entry per host wins; empty and invalid dropped");
        let c = st.shields_config();
        assert_eq!(c.for_host("a.news.example").trackers, TrackerLevel::Aggressive);
        assert!(!c.for_host("news.example").block_scripts);
        let shop = c.for_host("shop.example");
        assert_eq!((shop.cookies, shop.fingerprinting, shop.trackers), (CookiePolicy::BlockAll, FingerprintLevel::Off, TrackerLevel::Standard));
        let down = c.for_host("www.down.example");
        assert_eq!((down.trackers, down.https_upgrade, down.fingerprinting), (TrackerLevel::Off, false, FingerprintLevel::Off), "Shields down beats the subdomain entry");
        assert!(st.shields_down("www.down.example") && !st.shields_down("notdown.example"));

        // Content blocking off = trackers off by default (site entries still apply).
        let mut off = st.clone();
        off.privacy.mode = PrivacyMode::Custom;
        off.privacy.content_blocking = false;
        off.privacy.block_third_party_cookies = false;
        let c = off.shields_config();
        assert_eq!(c.defaults.trackers, TrackerLevel::Off);
        assert_eq!(c.defaults.cookies, CookiePolicy::AllowAll);
        assert_eq!(c.for_host("news.example").trackers, TrackerLevel::Aggressive);
    }

    #[test]
    fn privacy_inputs_are_validated() {
        let mut st = Settings::default();
        st.privacy.blocking_exceptions = vec!["  Example.COM. ".into(), "bad host!".into(), "example.com".into()];
        st.privacy.doh_template = "http://insecure.test/dns-query".into();
        st.privacy.doh_mode = DohMode::Secure;
        st.appearance.ui_font_size = 99;
        let v = st.validated();
        assert_eq!(v.privacy.blocking_exceptions, vec!["example.com".to_string()]);
        assert_eq!(v.privacy.doh_mode, DohMode::Off);
        assert_eq!(v.appearance.ui_font_size, 18);
    }

    #[test]
    fn motion_values_are_clamped() {
        let mut st = Settings::default();
        st.motion.speed = 9.0;
        st.motion.spring_damping = f32::NAN;
        st.motion.tab_speed = 0.0;
        let v = st.validated();
        assert_eq!(v.motion.speed, 1.5);
        assert_eq!(v.motion.spring_damping, MotionSettings::default().spring_damping);
        assert_eq!(v.motion.tab_speed, 0.5);
        let t = toml::to_string(&v).unwrap();
        assert!(t.contains("[motion]"));
    }

    #[test]
    fn motion_toml_round_trip_and_clamp() {
        let mut m = MotionSettings { preset: MotionPreset::Custom, ..Default::default() };
        m.features.lens = true;
        let back = MotionSettings::from_toml(&m.to_toml()).unwrap();
        assert_eq!(back, m);
        let bad = MotionSettings::from_toml("speed = 50.0").unwrap();
        assert_eq!(bad.speed, 1.5);
        assert!(MotionSettings::from_toml("speed = \"fast\"").is_err());
        assert!(MotionSettings::from_toml(&"#".repeat(MAX_MOTION_TOML + 1)).is_err());
    }

    #[test]
    fn homepage_url_validated() {
        let mut s = Settings::default();
        s.general.homepage = Homepage::Custom;
        s.general.homepage_url = "javascript:alert(1)".into();
        let v = s.validated();
        assert_eq!(v.general.homepage, Homepage::NewTab);
        assert!(v.general.homepage_url.is_empty());
        let mut s = Settings::default();
        s.general.homepage = Homepage::Custom;
        s.general.homepage_url = "https://example.org/".into();
        assert_eq!(s.validated().general.homepage, Homepage::Custom);
    }

}
