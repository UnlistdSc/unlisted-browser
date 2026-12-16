//! Pure settings-window logic: categories, the searchable item index, input
//! validation and shortcut presentation. No GPUI types here so it is unit-testable.

use veil_core::routes::SettingsSection;
use veil_core::settings::{PrivacyMode, PrivacySettings};
use veil_engine::KeyChord;

use crate::shortcuts::{self, Cmd};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Category {
    General,
    Profiles,
    /// The optional unlisted account (D-042): sign in, what syncs, sign out.
    Account,
    Appearance,
    /// Toolbar, sidebar, tab rows, the page frame and auto-hide.
    Interface,
    /// Tabs & Spaces.
    Layout,
    Privacy,
    Shields,
    /// Page translation (D-036).
    Languages,
    NewTab,
    Motion,
    Shortcuts,
    About,
}

impl Category {
    pub const ALL: [Category; 13] = [
        Category::General,
        Category::Appearance,
        Category::Interface,
        Category::Layout,
        Category::NewTab,
        Category::Privacy,
        Category::Shields,
        Category::Languages,
        Category::Profiles,
        Category::Account,
        Category::Motion,
        Category::Shortcuts,
        Category::About,
    ];

    pub fn section(self) -> SettingsSection {
        match self {
            Category::General => SettingsSection::General,
            Category::Profiles => SettingsSection::Profiles,
            Category::Account => SettingsSection::Account,
            Category::Appearance => SettingsSection::Appearance,
            Category::Interface => SettingsSection::Interface,
            Category::Layout => SettingsSection::Tabs,
            Category::Privacy => SettingsSection::Privacy,
            Category::Shields => SettingsSection::Shields,
            Category::Languages => SettingsSection::Languages,
            Category::NewTab => SettingsSection::NewTab,
            Category::Motion => SettingsSection::Motion,
            Category::Shortcuts => SettingsSection::Shortcuts,
            Category::About => SettingsSection::About,
        }
    }

    /// Old addresses keep working: Search moved into General, Security into Privacy.
    pub fn from_section(s: SettingsSection) -> Category {
        match s {
            SettingsSection::Search => Category::General,
            SettingsSection::Security => Category::Privacy,
            s => Category::ALL.into_iter().find(|c| c.section() == s).unwrap_or(Category::General),
        }
    }

    pub fn subtitle(self) -> &'static str {
        match self {
            Category::General => "How Unlisted starts, the Home button and where searches go.",
            Category::Profiles => "Separate cookies, history, bookmarks and settings for each person or role.",
            Category::Account => "Your settings, bookmarks and history on every computer you use. Optional.",
            Category::Appearance => "Theme, colours and text.",
            Category::Interface => "Toolbar and sidebar, tab rows, the page frame and auto-hide.",
            Category::Layout => "How tabs open, close, sleep and are grouped in spaces.",
            Category::Privacy => "Protection level, secure connections, permissions and your data.",
            Category::Shields => "Trackers, ads, fingerprinting and cookies, everywhere and per site.",
            Category::Languages => "Translating pages in other languages.",
            Category::NewTab => "The page you see in a new tab.",
            Category::Motion => "How much the interface moves, and how.",
            Category::Shortcuts => "Keys that run commands.",
            Category::About => "Version, updates and the welcome setup.",
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Category::General => "settings",
            Category::Profiles => "user",
            Category::Account => "reload",
            Category::Appearance => "palette",
            Category::Interface => "sidebar",
            Category::Layout => "layout",
            Category::Privacy => "lock",
            Category::Shields => "shield-check",
            Category::Languages => "translate",
            Category::NewTab => "plus",
            Category::Motion => "motion",
            Category::Shortcuts => "keyboard",
            Category::About => "info",
        }
    }

    pub fn nav_label(self) -> &'static str {
        match self {
            Category::Layout => "Tabs & Spaces",
            Category::NewTab => "New tab page",
            Category::Shortcuts => "Shortcuts",
            other => other.label(),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Category::General => "General",
            Category::Profiles => "Profiles",
            Category::Account => "Account",
            Category::Appearance => "Appearance",
            Category::Interface => "Toolbar & sidebar",
            Category::Layout => "Tabs",
            Category::Privacy => "Privacy & security",
            Category::Shields => "Shields",
            Category::Languages => "Languages",
            Category::NewTab => "New Tab",
            Category::Motion => "Motion",
            Category::Shortcuts => "Keyboard shortcuts",
            Category::About => "About",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Item {
    Startup,
    Homepage,
    HomeButton,
    TranslateOffer,
    TranslateEngine,
    TranslateTarget,
    TranslatePacks,
    TranslateNever,
    Theme,
    ReduceMotion,
    FontSize,
    SidebarWidth,
    LayoutMode,
    FrameTint,
    PageRadius,
    CompactPage,
    CompactMode,
    RevealDelay,
    TabPlacement,
    LastTab,
    ConfirmBulk,
    MiddleClick,
    Spaces,
    SpaceButton,
    TabSleep,
    SleepExceptions,
    TabArchive,
    DefaultEngine,
    SearchSuggestions,
    PrivacyStatus,
    PrivacyMode,
    PrivacyPolicies,
    Exceptions,
    ShieldSites,
    ForgetSites,
    FilterLists,
    CustomFilters,
    PrivacyReceipt,
    PrivacyPermissions,
    ClearData,
    SecurityHttps,
    SandboxStatus,
    ProtectedContent,
    ShowClock,
    MotionPreset,
    /// Shows or hides the detailed motion controls below it.
    MotionAdvanced,
    MotionTuning,
    MotionFeatures,
    MotionPreview,
    MotionIo,
    ShortcutTable,
    AboutInfo,
    Updates,
    Welcome,
    ResetAll,
    // Renaissance Appearance page (Phase 6B): each is a real control, shown only in that shell.
    Accent,
    /// Nero: drawn tab layouts, the four blacks and the accents.
    NeroLook,
    SidebarSide,
    UiFont,
    Density,
    ThemeAdvanced,
    // Redesign phase 4: the signature touches and the new tab page's style.
    Signature,
    NewTabStyle,
    NewTabBackground,
    TabRows,
    PageBorder,
    /// Opens the Customize Interface editor (D-031) in the active window.
    CustomizeInterface,
    /// Separate profiles (D-032): the list, and a new profile.
    ProfileList,
    ProfileNew,
    /// The whole Account page (one item: its state decides what it shows).
    AccountPage,
}

impl Item {
    /// Items of the Renaissance Appearance page that the classic page has no equivalent for.
    pub(crate) fn ren_only(self) -> bool {
        matches!(
            self,
            Item::Accent
                | Item::NeroLook
                | Item::SidebarSide
                | Item::UiFont
                | Item::Density
                | Item::ThemeAdvanced
                | Item::Signature
                | Item::NewTabStyle
                | Item::NewTabBackground
                | Item::TabRows
                | Item::PageBorder
                | Item::CustomizeInterface
        )
    }
}

pub(crate) struct ItemInfo {
    pub item: Item,
    pub category: Category,
    pub label: &'static str,
    pub keywords: &'static str,
}

const fn info(item: Item, category: Category, label: &'static str, keywords: &'static str) -> ItemInfo {
    ItemInfo { item, category, label, keywords }
}

/// Display order inside each category follows this table.
pub(crate) const ITEMS: &[ItemInfo] = &[
    // General: startup, Home, search.
    info(Item::Startup, Category::General, "On startup", "restore previous session new tab open launch"),
    info(Item::Homepage, Category::General, "Homepage", "home page new tab blank custom url address"),
    info(Item::HomeButton, Category::General, "Show Home button", "home toolbar button"),
    info(Item::DefaultEngine, Category::General, "Search engine", "default search engine duckduckgo google bing brave startpage ecosia qwant kagi address bar"),
    info(Item::SearchSuggestions, Category::General, "Show search suggestions", "autocomplete address bar typing privacy"),
    // Appearance: how it looks.
    info(Item::Theme, Category::Appearance, "Theme", "colour color palette dark light preset obsidian graphite porcelain frost midnight liquid customize custom edit editor duplicate delete import export"),
    info(Item::NeroLook, Category::Appearance, "Layout, tone and accent", "nero quiet look tab layout side top compact tone black graphite navy warm cool oled neutral accent colour unlisted lilac sage amber coral rose pearl graphite marker active tab corners density light dark mode wallpaper"),
    info(Item::Accent, Category::Appearance, "Accent", "accent colour color highlight swatch hex"),
    info(Item::FrameTint, Category::Appearance, "Window colour", "tint gradient color colour frame sidebar swatch angle intensity zen workspace space"),
    info(Item::UiFont, Category::Appearance, "Interface font", "font family typeface geist inter system custom text"),
    info(Item::FontSize, Category::Appearance, "Interface text size", "font size scale zoom text"),
    info(Item::Density, Category::Appearance, "Density", "density compact comfortable row height spacing"),
    info(Item::Signature, Category::Appearance, "Details", "signature thread ink loading bar monogram favicon icon quiet lists hover receipt shield page turn spaces paper texture grain carta"),
    info(Item::ThemeAdvanced, Category::Appearance, "Palette editor", "advanced theme editor palette tokens hex import export reset duplicate delete file"),
    // Toolbar & sidebar: where things are.
    info(Item::CustomizeInterface, Category::Interface, "Customize toolbar and sidebar", "customize interface toolbar buttons arrange drag layout editor sidebar presets show hide move reorder"),
    info(Item::LayoutMode, Category::Interface, "Layout", "single toolbar horizontal tabs vertical sidebar zen address bar"),
    info(Item::SidebarSide, Category::Interface, "Sidebar position", "sidebar left right side"),
    info(Item::SidebarWidth, Category::Interface, "Sidebar width", "vertical tabs sidebar resize wide narrow"),
    info(Item::TabRows, Category::Interface, "Tab rows", "tab row close button x left right icons favicons titles only"),
    info(Item::PageRadius, Category::Interface, "Page corners", "radius rounded corners page card round"),
    info(Item::PageBorder, Category::Interface, "Page border", "outline line border edge page card frame shape"),
    info(Item::CompactPage, Category::Interface, "Compact page", "gutters margins no frame around page card compact"),
    info(Item::CompactMode, Category::Interface, "Auto-hide", "compact mode hide sidebar toolbar auto hide reveal edge fullscreen focus"),
    info(Item::RevealDelay, Category::Interface, "Reveal delay", "compact mode hover edge delay milliseconds auto hide"),
    // Tabs & Spaces.
    info(Item::TabPlacement, Category::Layout, "New tab placement", "open position after active end last"),
    info(Item::LastTab, Category::Layout, "When the last tab closes", "close window new tab quit"),
    info(Item::ConfirmBulk, Category::Layout, "Confirm closing several tabs", "close other tabs right bulk ask"),
    info(Item::MiddleClick, Category::Layout, "Middle click closes a tab", "mouse wheel button close"),
    info(Item::Spaces, Category::Layout, "Spaces", "workspaces create edit delete reorder colour icon theme alt"),
    info(Item::SpaceButton, Category::Layout, "Show the space button", "space button initial letter tile tab strip sidebar hide"),
    info(Item::TabSleep, Category::Layout, "Put inactive tabs to sleep after", "sleep suspend discard memory inactive background minutes"),
    info(Item::SleepExceptions, Category::Layout, "Never sleep", "sleep exceptions sites hosts allow list suspend"),
    info(Item::TabArchive, Category::Layout, "Archive unused tabs after", "archive old tabs hours days never"),
    // New tab page.
    info(Item::NewTabStyle, Category::NewTab, "New tab page", "home empty clock date search essentials most visited top sites blocked trackers style"),
    info(Item::NewTabBackground, Category::NewTab, "Background", "wallpaper image picture photo aurora waves contours eclipse rings daily new tab home"),
    info(Item::ShowClock, Category::NewTab, "Show clock", "time new tab page"),
    // Privacy & security.
    info(Item::PrivacyStatus, Category::Privacy, "Protection status", "protection current state active engine"),
    info(Item::PrivacyMode, Category::Privacy, "Protection preset", "standard strict custom preset mode level"),
    info(Item::SecurityHttps, Category::Privacy, "HTTPS-only", "https secure connection upgrade warning http insecure security"),
    info(Item::SandboxStatus, Category::Privacy, "Sandbox", "process isolation chromium sandbox status security"),
    info(Item::ProtectedContent, Category::Privacy, "Protected content (DRM)", "drm widevine netflix spotify disney prime video streaming protected media component updater google"),
    info(Item::PrivacyPermissions, Category::Privacy, "Site permissions", "camera microphone location notifications allow block revoke sites security"),
    info(Item::ClearData, Category::Privacy, "Clear browsing data", "delete history cookies cache site data erase"),
    info(Item::PrivacyReceipt, Category::Privacy, "Privacy Receipt", "blocked requests trackers report unlisted://privacy"),
    // Shields.
    info(Item::PrivacyPolicies, Category::Shields, "Default Shields", "shields trackers ads adblock aggressive content blocking third-party cross-site cookies https upgrade scripts javascript fingerprinting canvas webgl audio webrtc local ip leak block global"),
    info(Item::Exceptions, Category::Shields, "Shields down", "shields down exceptions content blocking allow list hosts sites trackers origin reset"),
    info(Item::ShieldSites, Category::Shields, "Sites with their own Shields", "shields per site settings custom aggressive scripts fingerprinting reset"),
    info(Item::ForgetSites, Category::Shields, "Forget me when I close these sites", "forget me close site delete cookies storage data logout"),
    info(Item::FilterLists, Category::Shields, "Filter lists", "filter lists easylist easyprivacy adblock rules subscriptions content blocking"),
    info(Item::CustomFilters, Category::Shields, "Custom filters", "custom filters rules adblock plus syntax block hide element cosmetic own"),
    // Languages.
    info(Item::TranslateOffer, Category::Languages, "Offer to translate pages", "translate translation language foreign page offer"),
    info(Item::TranslateEngine, Category::Languages, "Translate with", "translate translation engine google bergamot local offline private computer"),
    info(Item::TranslateTarget, Category::Languages, "Translate into", "translate translation language target"),
    info(Item::TranslatePacks, Category::Languages, "Language packs", "translate translation language packs models download remove offline disk"),
    info(Item::TranslateNever, Category::Languages, "Never translate", "translate translation never languages sites exceptions"),
    // Profiles.
    info(Item::ProfileList, Category::Profiles, "Profiles", "profile person account separate logins open switch rename colour delete work personal"),
    info(Item::ProfileNew, Category::Profiles, "New profile", "add create profile person account separate"),
    // Account.
    info(Item::AccountPage, Category::Account, "Account", "account sync sign in sign out unlisted address mail email bookmarks history settings encrypted server two factor"),
    // Motion.
    info(Item::ReduceMotion, Category::Motion, "Reduce motion", "animation animations transitions accessibility turns off interface animation"),
    info(Item::MotionPreset, Category::Motion, "Motion preset", "animation off subtle minimal balanced expressive custom reduced system accessibility"),
    info(Item::MotionAdvanced, Category::Motion, "Advanced motion", "advanced speed spring features preview import export animation details"),
    info(Item::MotionTuning, Category::Motion, "Speed and feel", "speed intensity spring stiffness damping hover layout tab"),
    info(Item::MotionFeatures, Category::Motion, "Motion features", "buttons icons inputs menus tooltips tabs sidebar thread orbit ambient lens presence springs"),
    info(Item::MotionPreview, Category::Motion, "Preview", "replay demo spring curve"),
    info(Item::MotionIo, Category::Motion, "Import and export", "motion configuration toml file backup"),
    info(Item::ShortcutTable, Category::Shortcuts, "Keyboard shortcuts", "hotkeys keys bindings chords"),
    info(Item::AboutInfo, Category::About, "About Unlisted", "version engine chromium updates profile telemetry privacy statement"),
    info(Item::Updates, Category::About, "Updates", "update upgrade new version check automatic release download install"),
    info(Item::Welcome, Category::About, "Welcome", "show welcome again setup first run onboarding tour import default browser"),
    info(Item::ResetAll, Category::About, "Reset all settings", "defaults restore factory"),
];

/// Section header shown above an item when it starts a new section of its page (each page's
/// first section has none when the page title already says it).
pub(crate) fn section_title(item: Item) -> Option<&'static str> {
    Some(match item {
        // General
        Item::Startup => "Startup",
        Item::Homepage => "Home",
        Item::DefaultEngine => "Search",
        // Appearance
        Item::Theme => "Theme",
        Item::NeroLook => "Look",
        Item::Accent => "Accent colour",
        Item::FrameTint => "Window colour",
        Item::UiFont => "Text",
        Item::Signature => "Details",
        Item::ThemeAdvanced => "Advanced",
        // Toolbar & sidebar
        Item::CustomizeInterface => "Toolbar and sidebar",
        Item::TabRows => "Tabs",
        Item::PageRadius => "Page",
        Item::CompactMode => "Auto-hide",
        // Tabs & Spaces
        Item::TabPlacement => "Opening",
        Item::LastTab => "Closing",
        Item::Spaces => "Spaces",
        Item::TabSleep => "Inactive tabs",
        // Privacy & security
        Item::PrivacyStatus => "Protection",
        Item::SecurityHttps => "Security",
        Item::PrivacyPermissions => "Permissions and data",
        // Shields
        Item::PrivacyPolicies => "For every site",
        Item::Exceptions => "For single sites",
        Item::FilterLists => "Filter lists",
        // Languages
        Item::TranslateOffer => "Translation",
        // Motion
        Item::ReduceMotion => "Accessibility",
        Item::MotionPreset => "Animations",
        Item::MotionAdvanced => "Advanced",
        _ => return None,
    })
}

/// The Renaissance shell uses the same sections.
/// Section headers in the Renaissance shell. Quiet (`quiet`): the look comes first without a
/// header (the page title says it) and the window tint and the theme gallery fold into rows at the end.
pub(crate) fn section_title_ren(item: Item, quiet: bool) -> Option<&'static str> {
    match item {
        Item::NeroLook if quiet => None,
        // Quiet: the tint and the classic themes are rows of the sections before them.
        Item::Theme | Item::FrameTint if quiet => None,
        _ => section_title(item),
    }
}

/// Validates the custom homepage address; returns the trimmed URL.
pub(crate) fn validate_homepage_url(input: &str) -> Result<String, &'static str> {
    let s = input.trim();
    if s.is_empty() {
        return Err("Enter a web address.");
    }
    let Some((scheme, rest)) = s.split_once("://") else {
        return Err("The address must start with http:// or https://.");
    };
    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
        return Err("Only http:// and https:// addresses can be used.");
    }
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = host.rsplit_once('@').map_or(host, |(_, h)| h);
    if host.is_empty() || host.starts_with(':') || s.chars().any(char::is_whitespace) {
        return Err("That is not a valid address.");
    }
    Ok(s.to_owned())
}

pub(crate) fn items_in(category: Category) -> Vec<&'static ItemInfo> {
    ITEMS.iter().filter(|i| i.category == category).collect()
}

/// Items matching `query` (every whitespace-separated token must occur in the
/// label, keywords or category name), grouped by category in display order.
pub(crate) fn search(query: &str) -> Vec<(Category, Vec<&'static ItemInfo>)> {
    let tokens: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    if tokens.is_empty() {
        return Vec::new();
    }
    Category::ALL
        .iter()
        .filter_map(|&cat| {
            let hits: Vec<_> = ITEMS
                .iter()
                .filter(|i| i.category == cat)
                .filter(|i| {
                    let hay = format!("{} {} {}", i.label, i.keywords, cat.label()).to_lowercase();
                    tokens.iter().all(|t| hay.contains(t.as_str()))
                })
                .collect();
            (!hits.is_empty()).then_some((cat, hits))
        })
        .collect()
}

/// Splits `text` into (piece, matched) runs for search-result highlighting; every
/// whitespace-separated token of `query` is matched case-insensitively.
pub(crate) fn highlight_runs(text: &str, query: &str) -> Vec<(String, bool)> {
    let tokens: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    let lower: Vec<char> = text.chars().flat_map(char::to_lowercase).collect();
    let chars: Vec<char> = text.chars().collect();
    // Only highlight when lowercasing kept the character count (true for ASCII and common text).
    if tokens.is_empty() || lower.len() != chars.len() {
        return vec![(text.to_owned(), false)];
    }
    let mut mark = vec![false; chars.len()];
    for t in &tokens {
        let t: Vec<char> = t.chars().collect();
        if t.is_empty() || t.len() > lower.len() {
            continue;
        }
        for i in 0..=lower.len() - t.len() {
            if lower[i..i + t.len()] == t[..] {
                mark[i..i + t.len()].iter_mut().for_each(|m| *m = true);
            }
        }
    }
    let mut runs: Vec<(String, bool)> = Vec::new();
    for (c, m) in chars.into_iter().zip(mark) {
        match runs.last_mut() {
            Some((s, last)) if *last == m => s.push(c),
            _ => runs.push((c.to_string(), m)),
        }
    }
    runs
}

/// Reduces what the user typed (a host, or a pasted URL) to a bare lowercase host.
pub(crate) fn normalize_host(input: &str, existing: &[String]) -> Result<String, &'static str> {
    let mut s = input.trim();
    if s.is_empty() {
        return Err("Enter a site, for example example.com.");
    }
    if let Some((scheme, rest)) = s.split_once("://") {
        if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
            return Err("Only http and https sites can be added.");
        }
        s = rest;
    }
    if let Some(i) = s.find(['/', '?', '#']) {
        s = &s[..i];
    }
    if s.contains('@') {
        return Err("Enter only the site name.");
    }
    if let Some((host, port)) = s.rsplit_once(':') {
        if port.is_empty() || !port.bytes().all(|b| b.is_ascii_digit()) {
            return Err("Enter only the site name.");
        }
        s = host;
    }
    let host = s.trim_end_matches('.').to_ascii_lowercase();
    if host.is_empty() || host.len() > 253 {
        return Err("That is not a valid site name.");
    }
    let labels_ok = host.split('.').all(|l| {
        !l.is_empty() && l.len() <= 63 && !l.starts_with('-') && !l.ends_with('-') && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
    });
    if !labels_ok {
        return Err("That is not a valid site name.");
    }
    if existing.contains(&host) {
        return Err("That site is already in the list.");
    }
    Ok(host)
}

// ---- Privacy policy logic ---------------------------------------------------

/// The four independent protections the engine and content blocker consume.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Policies {
    pub https_only: bool,
    pub third_party_cookies: bool,
    pub hide_webrtc_ip: bool,
    pub content_blocking: bool,
}

/// What a mode means. Mirrors `Settings::privacy_config` / `content_blocking_enabled`.
pub(crate) fn effective(p: &PrivacySettings) -> Policies {
    match p.mode {
        PrivacyMode::Standard => Policies { https_only: false, third_party_cookies: true, hide_webrtc_ip: true, content_blocking: true },
        PrivacyMode::Strict => Policies { https_only: true, third_party_cookies: true, hide_webrtc_ip: true, content_blocking: true },
        PrivacyMode::Custom => Policies {
            https_only: p.https_only,
            third_party_cookies: p.block_third_party_cookies,
            hide_webrtc_ip: p.hide_local_ip_webrtc,
            content_blocking: p.content_blocking,
        },
    }
}

fn store(p: &mut PrivacySettings, v: Policies) {
    p.https_only = v.https_only;
    p.block_third_party_cookies = v.third_party_cookies;
    p.hide_local_ip_webrtc = v.hide_webrtc_ip;
    p.content_blocking = v.content_blocking;
}

/// Applies a preset atomically: the mode and every stored policy change together, so
/// switching to Custom later starts from what was in effect.
pub(crate) fn apply_preset(p: &mut PrivacySettings, mode: PrivacyMode) {
    let now = effective(p);
    p.mode = mode;
    let v = if mode == PrivacyMode::Custom { now } else { effective(p) };
    store(p, v);
}

/// Changes individual policies; the result is always Custom, starting from what was in effect.
pub(crate) fn change_policy(p: &mut PrivacySettings, f: impl FnOnce(&mut Policies)) {
    let mut v = effective(p);
    f(&mut v);
    store(p, v);
    p.mode = PrivacyMode::Custom;
}

/// Human-readable list of the policies that differ, e.g. "HTTPS-only on".
pub(crate) fn policy_changes(old: Policies, new: Policies) -> Vec<String> {
    let on = |b: bool| if b { "on" } else { "off" };
    let mut out = Vec::new();
    if old.https_only != new.https_only {
        out.push(format!("HTTPS-only {}", on(new.https_only)));
    }
    if old.third_party_cookies != new.third_party_cookies {
        out.push(format!("Third-party cookie blocking {}", on(new.third_party_cookies)));
    }
    if old.hide_webrtc_ip != new.hide_webrtc_ip {
        out.push(format!("WebRTC local IP hiding {}", on(new.hide_webrtc_ip)));
    }
    if old.content_blocking != new.content_blocking {
        out.push(format!("Tracker and ad blocking {}", on(new.content_blocking)));
    }
    out
}

pub(crate) fn mode_name(m: PrivacyMode) -> &'static str {
    match m {
        PrivacyMode::Standard => "Standard",
        PrivacyMode::Strict => "Strict",
        PrivacyMode::Custom => "Custom",
    }
}

/// One-line statement of what is actually in force (not a score).
pub(crate) fn protection_status(p: &PrivacySettings) -> String {
    let v = effective(p);
    let yn = |b: bool, yes: &'static str, no: &'static str| if b { yes } else { no };
    let mut s = format!(
        "{}: {} \u{b7} {} \u{b7} {} \u{b7} {}",
        mode_name(p.mode),
        yn(v.content_blocking, "trackers and ads blocked", "trackers and ads not blocked"),
        yn(v.third_party_cookies, "third-party cookies blocked", "third-party cookies allowed"),
        yn(v.hide_webrtc_ip, "local IP hidden from WebRTC", "local IP exposed to WebRTC"),
        yn(v.https_only, "HTTPS-only", "HTTPS-only off"),
    );
    let n = p.blocking_exceptions.len();
    if v.content_blocking && n > 0 {
        s.push_str(&format!(" \u{b7} {n} site exception{}", if n == 1 { "" } else { "s" }));
    }
    s
}

// ---- Keyboard shortcuts ---------------------------------------------------

/// Label for commands that have key chords. Commands without a chord (palette-only)
/// return `None`; a unit test fails if a chord in the table has no label.
fn command_label(cmd: Cmd) -> Option<&'static str> {
    Some(match cmd {
        Cmd::ToggleSidebar => "Toggle sidebar",
        Cmd::Palette => "Command palette",
        Cmd::Bookmark => "Bookmark this page",
        Cmd::OpenSettings => "Open settings",
        Cmd::OpenHistory => "History",
        Cmd::OpenBookmarks => "Bookmarks",
        Cmd::NewTab => "New tab",
        Cmd::TaskManager => "Task manager",
        Cmd::NewWindow => "New window",
        Cmd::NewPrivateWindow => "New private window",
        Cmd::CloseTab => "Close tab",
        Cmd::ReopenTab => "Reopen closed tab",
        Cmd::NextTab => "Next tab",
        Cmd::PrevTab => "Previous tab",
        Cmd::SelectTab(_) => "Go to tab 1 to 8",
        Cmd::LastTab => "Go to last tab",
        Cmd::Reload => "Reload",
        Cmd::ReloadHard => "Reload, bypassing cache",
        Cmd::Stop => "Stop loading",
        Cmd::Back => "Back",
        Cmd::Forward => "Forward",
        Cmd::DevTools => "Developer tools",
        Cmd::Print => "Print",
        Cmd::FocusAddress => "Focus address bar",
        Cmd::Find => "Find in page",
        Cmd::ZoomIn => "Zoom in",
        Cmd::ZoomOut => "Zoom out",
        Cmd::ZoomReset => "Reset zoom",
        Cmd::Fullscreen => "Full screen",
        Cmd::ViewSource => "View page source",
        Cmd::Downloads => "Downloads",
        Cmd::ClearData => "Clear browsing data",
        Cmd::FindNext => "Find next",
        Cmd::FindPrev => "Find previous",
        Cmd::SavePage => "Save page as",
        Cmd::MoveTabLeft => "Move tab left",
        Cmd::MoveTabRight => "Move tab right",
        Cmd::CloseWindow => "Close window",
        Cmd::Home => "New tab page",
        Cmd::MainMenu => "Open main menu",
        Cmd::CycleFocus => "Cycle focus: address bar, page",
        Cmd::TabSearch => "Search tabs",
        Cmd::CopyUrl => "Copy page link",
        Cmd::ToggleCompactMode => "Compact mode",
        Cmd::ToggleFocusMode => "Focus mode",
        Cmd::SplitView => "Split view",
        Cmd::ReaderMode => "Reader view",
        Cmd::CustomizeInterface => "Customize interface",
        Cmd::ManageProfiles => "Profiles",
        Cmd::SelectSpace(_) => "Go to space 1 to 9",
        Cmd::NextSpace => "Next space",
        Cmd::PrevSpace => "Previous space",
        Cmd::NewSpace => "New space",
        Cmd::OpenArchive => "Archive",
        Cmd::ToggleLayout => "Switch vertical / horizontal tabs",
        _ => return None,
    })
}

fn key_name(vk: u32) -> String {
    match vk {
        0x09 => "Tab".into(),
        0x25 => "Left".into(),
        0x27 => "Right".into(),
        0x30..=0x39 | 0x41..=0x5A => char::from_u32(vk).map(String::from).unwrap_or_default(),
        0x60 => "Num 0".into(),
        0x6B => "Num +".into(),
        0x6D => "Num -".into(),
        0x70..=0x87 => format!("F{}", vk - 0x70 + 1),
        0xBB => "+".into(),
        0xBD => "-".into(),
        0xBC => ",".into(),
        0x1B => "Esc".into(),
        0x21 => "Page Up".into(),
        0x22 => "Page Down".into(),
        0x24 => "Home".into(),
        0x2E => "Del".into(),
        other => format!("Key {other:#x}"),
    }
}

pub(crate) fn chord_label(c: KeyChord) -> String {
    let mut s = String::new();
    if c.ctrl {
        s.push_str("Ctrl+");
    }
    if c.shift {
        s.push_str("Shift+");
    }
    if c.alt {
        s.push_str("Alt+");
    }
    s.push_str(&key_name(c.key));
    s
}

/// (label, chord labels) rows built from the live shortcut table, so the list
/// can never drift from the real bindings.
pub(crate) fn shortcut_rows() -> Vec<(&'static str, Vec<String>)> {
    rows_from(shortcuts::table())
}

fn rows_from(table: Vec<(KeyChord, Cmd)>) -> Vec<(&'static str, Vec<String>)> {
    let mut rows: Vec<(Cmd, Vec<String>)> = Vec::new();
    for (chord, cmd) in table {
        let key = match cmd {
            Cmd::SelectTab(_) => Cmd::SelectTab(0),
            Cmd::SelectSpace(_) => Cmd::SelectSpace(0),
            _ => cmd,
        };
        let text = match cmd {
            Cmd::SelectTab(0) => "Ctrl+1 to 8".to_owned(),
            Cmd::SelectTab(_) => continue,
            Cmd::SelectSpace(0) => "Alt+1 to 9".to_owned(),
            Cmd::SelectSpace(_) => continue,
            _ => chord_label(chord),
        };
        match rows.iter_mut().find(|(c, _)| *c == key) {
            Some((_, v)) => v.push(text),
            None => rows.push((key, vec![text])),
        }
    }
    rows.into_iter().filter_map(|(c, v)| command_label(c).map(|l| (l, v))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_category_icon_exists() {
        for cat in Category::ALL {
            assert!(crate::assets::is_icon(cat.icon()), "{cat:?}: {}", cat.icon());
        }
    }

    #[test]
    fn every_category_has_a_route_section_and_back() {
        for c in Category::ALL {
            assert_eq!(Category::from_section(c.section()), c);
        }
        // Search and Security were merged into General and Privacy (D-037): their old
        // addresses open the page that holds them now.
        for sec in SettingsSection::ALL {
            let merged = match sec {
                SettingsSection::Search => SettingsSection::General,
                SettingsSection::Security => SettingsSection::Privacy,
                other => other,
            };
            assert_eq!(Category::from_section(sec).section(), merged);
        }
    }

    #[test]
    fn search_matches_label_keywords_and_groups() {
        let r = search("cookies");
        assert_eq!(r.iter().map(|(c, _)| *c).collect::<Vec<_>>(), vec![Category::Privacy, Category::Shields]);
        assert!(r[1].1.iter().any(|i| i.item == Item::PrivacyPolicies));
        assert!(r[1].1.iter().any(|i| i.item == Item::ForgetSites));
        let r = search("easylist");
        assert!(r.iter().any(|(c, v)| *c == Category::Shields && v.iter().any(|i| i.item == Item::FilterLists)));
        let r = search("https");
        assert!(r.iter().any(|(c, v)| *c == Category::Privacy && v.iter().any(|i| i.item == Item::SecurityHttps)));
        let r = search("sandbox");
        assert!(r.iter().any(|(c, v)| *c == Category::Privacy && v.iter().any(|i| i.item == Item::SandboxStatus)));
        assert!(search("clear browsing data").iter().any(|(_, v)| v.iter().any(|i| i.item == Item::ClearData)));
        assert!(search("privacy receipt").iter().any(|(_, v)| v.iter().any(|i| i.item == Item::PrivacyReceipt)));
        assert_eq!(search("site permissions").iter().map(|(c, _)| *c).collect::<Vec<_>>(), vec![Category::Privacy]);
        assert!(search("   ").is_empty());
        assert!(search("zzzzqq").is_empty());
    }

    #[test]
    fn search_groups_follow_category_order() {
        let r = search("tab");
        let cats: Vec<_> = r.iter().map(|(c, _)| *c).collect();
        let mut sorted = cats.clone();
        sorted.sort_by_key(|c| Category::ALL.iter().position(|x| x == c));
        assert_eq!(cats, sorted);
        assert!(cats.contains(&Category::Layout));
    }

    #[test]
    fn homepage_url_validation() {
        assert_eq!(validate_homepage_url("  https://example.org/a?b=1 "), Ok("https://example.org/a?b=1".to_owned()));
        assert_eq!(validate_homepage_url("HTTP://localhost:8080"), Ok("HTTP://localhost:8080".to_owned()));
        for bad in ["", "example.org", "javascript:alert(1)", "file:///c:/x", "https://", "https://a b.c", "ftp://x.y"] {
            assert!(validate_homepage_url(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn new_items_have_categories_and_sections() {
        assert!(!items_in(Category::Layout).is_empty());
        assert_eq!(section_title(Item::Startup), Some("Startup"));
        assert!(items_in(Category::General).iter().any(|i| i.item == Item::HomeButton));
        assert!(items_in(Category::Interface).iter().any(|i| i.item == Item::SidebarWidth));
    }

    #[test]
    fn highlight_splits_matches() {
        assert_eq!(
            highlight_runs("Reduce motion", "mot"),
            vec![("Reduce ".to_owned(), false), ("mot".to_owned(), true), ("ion".to_owned(), false)]
        );
        assert_eq!(highlight_runs("Abc", "abc"), vec![("Abc".to_owned(), true)]);
        assert_eq!(highlight_runs("Abc", ""), vec![("Abc".to_owned(), false)]);
        let r = highlight_runs("aXa", "a x");
        assert_eq!(r, vec![("aXa".to_owned(), true)]);
        assert_eq!(highlight_runs("none", "zz"), vec![("none".to_owned(), false)]);
    }

    #[test]
    fn every_category_has_items() {
        for c in Category::ALL {
            assert!(!items_in(c).is_empty(), "{c:?}");
        }
    }

    #[test]
    fn hosts() {
        let none: Vec<String> = vec![];
        assert_eq!(normalize_host("  Example.COM. ", &none).unwrap(), "example.com");
        assert_eq!(normalize_host("https://www.Example.com:8443/a/b?c#d", &none).unwrap(), "www.example.com");
        assert_eq!(normalize_host("localhost", &none).unwrap(), "localhost");
        assert!(normalize_host("", &none).is_err());
        assert!(normalize_host("bad host", &none).is_err());
        assert!(normalize_host("a..b", &none).is_err());
        assert!(normalize_host("-a.com", &none).is_err());
        assert!(normalize_host("ftp://a.com", &none).is_err());
        assert!(normalize_host("user@a.com", &none).is_err());
        assert!(normalize_host("a.com:xx", &none).is_err());
        assert!(normalize_host("example.com", &["example.com".to_owned()]).is_err());
    }

    #[test]
    fn presets_apply_atomically_and_policy_edits_set_custom() {
        let mut p = PrivacySettings::default();
        assert_eq!(effective(&p), Policies { https_only: false, third_party_cookies: true, hide_webrtc_ip: true, content_blocking: true });
        let before = effective(&p);
        apply_preset(&mut p, PrivacyMode::Strict);
        assert_eq!(p.mode, PrivacyMode::Strict);
        assert!(p.https_only && p.content_blocking);
        assert_eq!(policy_changes(before, effective(&p)), vec!["HTTPS-only on".to_owned()]);
        change_policy(&mut p, |v| v.third_party_cookies = false);
        assert_eq!(p.mode, PrivacyMode::Custom);
        // Everything else keeps the value that was in effect (Strict).
        assert!(p.https_only && p.hide_local_ip_webrtc && p.content_blocking && !p.block_third_party_cookies);
        // Custom -> Standard overwrites stored values.
        apply_preset(&mut p, PrivacyMode::Standard);
        assert!(!p.https_only && p.block_third_party_cookies);
        // Custom from Standard keeps what was in force.
        apply_preset(&mut p, PrivacyMode::Custom);
        assert_eq!(effective(&p), effective(&PrivacySettings::default()));
    }

    #[test]
    fn effective_matches_core_privacy_config() {
        let mut st = veil_core::settings::Settings::default();
        for mode in [PrivacyMode::Standard, PrivacyMode::Strict, PrivacyMode::Custom] {
            apply_preset(&mut st.privacy, mode);
            let c = st.privacy_config();
            let e = effective(&st.privacy);
            assert_eq!((c.https_only, c.block_third_party_cookies), (e.https_only, e.third_party_cookies));
            assert_eq!(st.content_blocking_enabled(), e.content_blocking);
        }
        change_policy(&mut st.privacy, |v| {
            v.https_only = true;
            v.content_blocking = false;
        });
        assert!(st.privacy_config().https_only && !st.content_blocking_enabled());
    }

    #[test]
    fn status_line_reports_actual_state() {
        let mut p = PrivacySettings::default();
        assert!(protection_status(&p).starts_with("Standard: trackers and ads blocked"));
        change_policy(&mut p, |v| v.content_blocking = false);
        let s = protection_status(&p);
        assert!(s.starts_with("Custom: trackers and ads not blocked"), "{s}");
    }

    #[test]
    fn every_bound_command_has_a_label() {
        for (chord, cmd) in shortcuts::table() {
            assert!(command_label(cmd).is_some(), "no label for {cmd:?} ({})", chord_label(chord));
            assert!(!chord_label(chord).starts_with("Key "), "unnamed key in {}", chord_label(chord));
        }
    }

    #[test]
    fn shortcut_rows_merge_and_label() {
        let rows = shortcut_rows();
        let reload = rows.iter().find(|(l, _)| *l == "Reload").expect("reload row");
        assert!(reload.1.contains(&"Ctrl+R".to_owned()) && reload.1.contains(&"F5".to_owned()));
        assert_eq!(rows.iter().filter(|(l, _)| l.starts_with("Go to tab")).count(), 1);
        let zoom = rows.iter().find(|(l, _)| *l == "Zoom in").unwrap();
        assert!(zoom.1.contains(&"Ctrl+Shift++".to_owned()));
    }
}
