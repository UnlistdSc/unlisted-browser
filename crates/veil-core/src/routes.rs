//! Internal `unlisted://` routes: a typed allowlist (spec A7.1). The old scheme `veil://` (the
//! browser was called VEIL until 2026-12-11, D-040) is still accepted, so bookmarks, history and
//! sessions that hold it keep working; every address the browser produces uses [`SCHEME`].
//!
//! Only routes listed here ever render a native page. Everything else under
//! the scheme becomes [`Route::NotFound`]. Parsing is pure: no filesystem paths,
//! no script evaluation, no query handling. Web content must never be able to
//! navigate to these routes; callers only parse text the user typed or
//! that the browser itself produced (session restore, menus).

/// Scheme of internal pages.
pub const SCHEME: &str = "unlisted://";
/// Scheme of internal pages before the rename (D-040); parsed, never produced.
pub const LEGACY_SCHEME: &str = "veil://";

/// The rest of `text` after an internal scheme (either spelling, any case).
fn strip_scheme(text: &str) -> Option<&str> {
    [SCHEME, LEGACY_SCHEME]
        .iter()
        .find(|s| text.get(..s.len()).is_some_and(|p| p.eq_ignore_ascii_case(s)))
        .map(|s| &text[s.len()..])
}

/// Sections of the Settings page that exist in the current settings view.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SettingsSection {
    General,
    Appearance,
    /// Tab layout (horizontal / vertical / zen).
    Tabs,
    Search,
    Privacy,
    /// Shields defaults, per-site Shields, "Forget me" sites and filter lists (D-033, D-034).
    Shields,
    Security,
    NewTab,
    Motion,
    Shortcuts,
    /// Separate profiles (D-032).
    Profiles,
    /// Optional sign-in with an unlisted address and encrypted sync (D-0xx).
    Account,
    About,
    /// Toolbar, sidebar, tab rows, page frame and auto-hide (split from Appearance).
    Interface,
    /// Page translation (D-036).
    Languages,
}

impl SettingsSection {
    pub const ALL: [SettingsSection; 15] = [
        SettingsSection::Interface,
        SettingsSection::Languages,
        SettingsSection::General,
        SettingsSection::Profiles,
        SettingsSection::Account,
        SettingsSection::Appearance,
        SettingsSection::Tabs,
        SettingsSection::Search,
        SettingsSection::Privacy,
        SettingsSection::Shields,
        SettingsSection::Security,
        SettingsSection::NewTab,
        SettingsSection::Motion,
        SettingsSection::Shortcuts,
        SettingsSection::About,
    ];

    /// Path segment after `unlisted://settings/`.
    pub fn slug(self) -> &'static str {
        match self {
            SettingsSection::General => "general",
            SettingsSection::Appearance => "appearance",
            SettingsSection::Tabs => "tabs",
            SettingsSection::Search => "search",
            SettingsSection::Privacy => "privacy",
            SettingsSection::Shields => "shields",
            SettingsSection::Security => "security",
            SettingsSection::NewTab => "newtab",
            SettingsSection::Motion => "motion",
            SettingsSection::Shortcuts => "shortcuts",
            SettingsSection::Profiles => "profiles",
            SettingsSection::Account => "account",
            SettingsSection::About => "about",
            SettingsSection::Interface => "interface",
            SettingsSection::Languages => "languages",
        }
    }

    fn from_slug(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.slug() == s)
    }
}

/// One internal page.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Route {
    NewTab,
    Settings(SettingsSection),
    History,
    Downloads,
    Bookmarks,
    /// Privacy Receipt (spec A9.9): what was blocked this session.
    Privacy,
    /// Site permissions manager (spec A8.5 / A9.7): remembered per-site decisions.
    Permissions,
    /// Archived tabs (D-022, PRD TAB-02): searchable, restorable.
    Archive,
    /// The first-run setup (D-020), shown in a tab of the browser window.
    Welcome,
    /// Unknown internal address; holds a sanitised copy for display.
    NotFound(String),
}

/// Pages of which one tab per window is kept (singleton, spec A7.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RouteKind {
    NewTab,
    Settings,
    History,
    Downloads,
    Bookmarks,
    Privacy,
    Permissions,
    Archive,
    Welcome,
    NotFound,
}

impl Route {
    pub fn kind(&self) -> RouteKind {
        match self {
            Route::NewTab => RouteKind::NewTab,
            Route::Settings(_) => RouteKind::Settings,
            Route::History => RouteKind::History,
            Route::Downloads => RouteKind::Downloads,
            Route::Bookmarks => RouteKind::Bookmarks,
            Route::Privacy => RouteKind::Privacy,
            Route::Permissions => RouteKind::Permissions,
            Route::Archive => RouteKind::Archive,
            Route::Welcome => RouteKind::Welcome,
            Route::NotFound(_) => RouteKind::NotFound,
        }
    }

    /// Canonical address shown in the address bar and stored in sessions.
    pub fn url(&self) -> String {
        match self {
            Route::NewTab => format!("{SCHEME}newtab"),
            Route::Settings(SettingsSection::General) => format!("{SCHEME}settings"),
            Route::Settings(s) => format!("{SCHEME}settings/{}", s.slug()),
            Route::History => format!("{SCHEME}history"),
            Route::Downloads => format!("{SCHEME}downloads"),
            Route::Bookmarks => format!("{SCHEME}bookmarks"),
            Route::Privacy => format!("{SCHEME}privacy"),
            Route::Permissions => format!("{SCHEME}permissions"),
            Route::Archive => format!("{SCHEME}archive"),
            Route::Welcome => format!("{SCHEME}welcome"),
            Route::NotFound(p) => format!("{SCHEME}{p}"),
        }
    }

    pub fn title(&self) -> &'static str {
        match self {
            Route::NewTab => "New Tab",
            Route::Settings(_) => "Settings",
            Route::History => "History",
            Route::Downloads => "Downloads",
            Route::Bookmarks => "Bookmarks",
            Route::Privacy => "Privacy",
            Route::Permissions => "Site permissions",
            Route::Archive => "Archive",
            Route::Welcome => "Welcome to Unlisted",
            Route::NotFound(_) => "Page not found",
        }
    }

    pub fn is_new_tab(&self) -> bool {
        matches!(self, Route::NewTab)
    }

    /// Parses an address. `None` when `text` is not an internal address at all (the caller
    /// treats it as web input). Any `unlisted://` or `veil://` address yields a route.
    pub fn parse(text: &str) -> Option<Route> {
        let t = text.trim();
        let rest = strip_scheme(t)?;
        // Query and fragment are not part of any route.
        let path = rest.split(['?', '#']).next().unwrap_or("");
        let path = path.trim_matches('/').to_ascii_lowercase();
        let valid = path.len() <= 64 && path.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '/'));
        if !valid {
            return Some(Route::NotFound(sanitize(&path)));
        }
        let parts: Vec<&str> = path.split('/').collect();
        let route = match parts.as_slice() {
            ["newtab"] => Route::NewTab,
            ["settings"] => Route::Settings(SettingsSection::General),
            ["settings", s] => match SettingsSection::from_slug(s) {
                Some(s) => Route::Settings(s),
                None => Route::NotFound(path.clone()),
            },
            ["about"] => Route::Settings(SettingsSection::About),
            ["history"] => Route::History,
            ["downloads"] => Route::Downloads,
            ["bookmarks"] => Route::Bookmarks,
            ["privacy"] => Route::Privacy,
            ["permissions"] => Route::Permissions,
            ["archive"] => Route::Archive,
            ["welcome"] => Route::Welcome,
            _ => Route::NotFound(path.clone()),
        };
        Some(route)
    }
}

/// True for any internal address (`unlisted://` or the old `veil://`), valid or not.
pub fn is_internal_url(url: &str) -> bool {
    strip_scheme(url).is_some()
}

fn sanitize(path: &str) -> String {
    path.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '/')).take(64).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> Route {
        Route::parse(s).unwrap()
    }

    #[test]
    fn known_routes_round_trip() {
        for r in [
            Route::NewTab,
            Route::History,
            Route::Downloads,
            Route::Bookmarks,
            Route::Archive,
            Route::Welcome,
            Route::Settings(SettingsSection::General),
            Route::Settings(SettingsSection::Privacy),
            Route::Settings(SettingsSection::Tabs),
            Route::Settings(SettingsSection::About),
        ] {
            assert_eq!(p(&r.url()), r);
        }
    }

    #[test]
    fn canonical_urls() {
        assert_eq!(Route::Settings(SettingsSection::General).url(), "unlisted://settings");
        assert_eq!(Route::Settings(SettingsSection::Appearance).url(), "unlisted://settings/appearance");
        assert_eq!(p("unlisted://settings/general"), Route::Settings(SettingsSection::General));
        assert_eq!(p("unlisted://about"), Route::Settings(SettingsSection::About));
    }

    #[test]
    fn security_section_route() {
        let r = Route::Settings(SettingsSection::Security);
        assert_eq!(r.url(), "unlisted://settings/security");
        assert_eq!(p("unlisted://settings/security"), r);
        assert_eq!(SettingsSection::Security.slug(), "security");
    }

    #[test]
    fn parsing_is_forgiving_about_case_slashes_query() {
        assert_eq!(p("  VEIL://Settings/Privacy/  "), Route::Settings(SettingsSection::Privacy));
        assert_eq!(p("unlisted://history?q=x#top"), Route::History);
        assert_eq!(p("unlisted://history/"), Route::History);
    }

    #[test]
    fn web_and_other_schemes_are_not_internal() {
        for s in ["https://veil.example/", "http://settings", "chrome://settings", "about:blank", "veil:/settings", "", "veil"] {
            assert!(Route::parse(s).is_none(), "{s}");
            assert!(!is_internal_url(s), "{s}");
        }
        assert!(is_internal_url("VEIL://anything"));
    }

    #[test]
    fn unknown_routes_are_not_found() {
        // Settings pages that the view does not have must not exist.
        for s in ["unlisted://settings/network", "unlisted://settings/extensions", "unlisted://nope", "unlisted://", "unlisted://settings/privacy/x", "unlisted://extensions"] {
            assert!(matches!(p(s), Route::NotFound(_)), "{s}");
        }
        assert_eq!(p("unlisted://nope").url(), "unlisted://nope");
    }

    #[test]
    fn hostile_input_is_sanitised() {
        let r = p("unlisted://<script>alert(1)</script>");
        assert!(matches!(&r, Route::NotFound(s) if !s.contains('<') && !s.contains('(')));
        let long = format!("unlisted://{}", "a".repeat(500));
        assert!(matches!(&p(&long), Route::NotFound(s) if s.len() <= 64));
        assert!(matches!(p("unlisted://../etc/passwd"), Route::NotFound(_)));
        assert!(matches!(p("unlisted://c:\\windows"), Route::NotFound(_)));
    }

    #[test]
    fn kinds_group_sections() {
        assert_eq!(p("unlisted://settings/motion").kind(), p("unlisted://settings").kind());
        assert_ne!(p("unlisted://history").kind(), p("unlisted://downloads").kind());
    }

    #[test]
    fn old_veil_addresses_still_open_and_come_out_as_unlisted() {
        assert_eq!(p("veil://settings/privacy"), Route::Settings(SettingsSection::Privacy));
        assert_eq!(p("VEIL://history"), Route::History);
        assert_eq!(p("veil://newtab").url(), "unlisted://newtab");
        assert!(is_internal_url("veil://welcome") && is_internal_url("UNLISTED://welcome"));
        assert!(!is_internal_url("https://unlisted.example/") && !is_internal_url("unlisted:"));
    }
}
