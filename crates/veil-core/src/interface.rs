//! Interface arrangement (D-031): which controls the toolbar and the sidebar footer show, in
//! what order, the layout presets, and the snapshot the Customize Interface editor undoes,
//! redoes and cancels to.
//!
//! Every tool runs a command the browser already has; the menu button and the address field
//! are not tools and are always shown, so a configuration can never lock the user out of the
//! browser's controls. Presets change layout and looks only, never privacy or security
//! settings.

use serde::{Deserialize, Deserializer, Serialize};

use crate::settings::{AutoHide, Layout, Settings};

/// A control the toolbar or the sidebar footer can hold.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Tool {
    Back,
    Forward,
    Reload,
    Home,
    NewTab,
    CommandBar,
    SiteProtection,
    /// Shown only while the page has an article (or reader view is open).
    Reader,
    SplitView,
    /// Bookmark or unbookmark the page.
    Bookmark,
    /// The bookmarks page.
    Bookmarks,
    History,
    Downloads,
    Settings,
    FocusMode,
    DevTools,
    /// The profile avatar: which profile this window belongs to, and the profile menu (D-032).
    Profile,
}

impl Tool {
    pub const ALL: [Tool; 17] = [
        Tool::Back,
        Tool::Forward,
        Tool::Reload,
        Tool::Home,
        Tool::NewTab,
        Tool::CommandBar,
        Tool::SiteProtection,
        Tool::Reader,
        Tool::SplitView,
        Tool::Bookmark,
        Tool::Bookmarks,
        Tool::History,
        Tool::Downloads,
        Tool::Settings,
        Tool::FocusMode,
        Tool::DevTools,
        Tool::Profile,
    ];

    /// Settings-file name (kebab case, as serde writes it).
    pub fn key(self) -> &'static str {
        match self {
            Tool::Back => "back",
            Tool::Forward => "forward",
            Tool::Reload => "reload",
            Tool::Home => "home",
            Tool::NewTab => "new-tab",
            Tool::CommandBar => "command-bar",
            Tool::SiteProtection => "site-protection",
            Tool::Reader => "reader",
            Tool::SplitView => "split-view",
            Tool::Bookmark => "bookmark",
            Tool::Bookmarks => "bookmarks",
            Tool::History => "history",
            Tool::Downloads => "downloads",
            Tool::Settings => "settings",
            Tool::FocusMode => "focus-mode",
            Tool::DevTools => "dev-tools",
            Tool::Profile => "profile",
        }
    }

    pub fn from_key(key: &str) -> Option<Tool> {
        Tool::ALL.into_iter().find(|t| t.key() == key)
    }

    /// Name shown in the editor.
    pub fn label(self) -> &'static str {
        match self {
            Tool::Back => "Back",
            Tool::Forward => "Forward",
            Tool::Reload => "Reload",
            Tool::Home => "Home",
            Tool::NewTab => "New tab",
            Tool::CommandBar => "Command bar",
            Tool::SiteProtection => "Site protection",
            Tool::Reader => "Reader view",
            Tool::SplitView => "Split view",
            Tool::Bookmark => "Bookmark page",
            Tool::Bookmarks => "Bookmarks",
            Tool::History => "History",
            Tool::Downloads => "Downloads",
            Tool::Settings => "Settings",
            Tool::FocusMode => "Focus mode",
            Tool::DevTools => "Developer tools",
            Tool::Profile => "Profile",
        }
    }
}

/// Where a tool can be placed. A tool in no zone is not shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Zone {
    /// Toolbar, left of the address field (single toolbar: the top row).
    Start,
    /// Toolbar, right of the address field, before the menu button.
    End,
    /// Sidebar footer (a column in the collapsed sidebar).
    Sidebar,
}

impl Zone {
    pub const ALL: [Zone; 3] = [Zone::Start, Zone::End, Zone::Sidebar];

    pub fn label(self) -> &'static str {
        match self {
            Zone::Start => "Toolbar, left",
            Zone::End => "Toolbar, right",
            Zone::Sidebar => "Sidebar footer",
        }
    }
}

/// Unknown names (a newer version's tools) are dropped instead of failing the whole file.
fn tool_list<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Tool>, D::Error> {
    let names = Vec::<String>::deserialize(d)?;
    Ok(names.iter().filter_map(|n| Tool::from_key(n)).collect())
}

/// The arranged tools of the toolbar and the sidebar footer (settings `[interface]`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct InterfaceSettings {
    #[serde(deserialize_with = "tool_list")]
    pub toolbar_start: Vec<Tool>,
    #[serde(deserialize_with = "tool_list")]
    pub toolbar_end: Vec<Tool>,
    #[serde(deserialize_with = "tool_list")]
    pub sidebar_tools: Vec<Tool>,
}

impl Default for InterfaceSettings {
    /// Navigation left; reader, protection and downloads right (Nero shows the downloads button
    /// in the toolbar, with a quiet progress while something downloads); history and settings
    /// in the sidebar footer; the profile avatar last (D-032), so a window always says which
    /// profile it belongs to. Saved arrangements are untouched.
    fn default() -> Self {
        Self {
            toolbar_start: vec![Tool::Back, Tool::Forward, Tool::Reload],
            toolbar_end: vec![Tool::Reader, Tool::SiteProtection, Tool::Downloads, Tool::Profile],
            sidebar_tools: vec![Tool::History, Tool::Settings],
        }
    }
}

impl InterfaceSettings {
    pub fn zone(&self, z: Zone) -> &[Tool] {
        match z {
            Zone::Start => &self.toolbar_start,
            Zone::End => &self.toolbar_end,
            Zone::Sidebar => &self.sidebar_tools,
        }
    }

    fn zone_mut(&mut self, z: Zone) -> &mut Vec<Tool> {
        match z {
            Zone::Start => &mut self.toolbar_start,
            Zone::End => &mut self.toolbar_end,
            Zone::Sidebar => &mut self.sidebar_tools,
        }
    }

    /// The zone and position of `tool`, `None` when it is not shown.
    pub fn find(&self, tool: Tool) -> Option<(Zone, usize)> {
        Zone::ALL.into_iter().find_map(|z| self.zone(z).iter().position(|t| *t == tool).map(|i| (z, i)))
    }

    /// Tools that are not shown, in their natural order.
    pub fn hidden(&self) -> Vec<Tool> {
        Tool::ALL.into_iter().filter(|t| self.find(*t).is_none()).collect()
    }

    /// Moves `tool` to `to` (`None`: hides it) at `index` (clamped; `None`: at the end). Moving
    /// within a zone takes the target's place: after it when moving right, before it when moving
    /// left (the index is the target's position before the move).
    pub fn place(&mut self, tool: Tool, to: Option<Zone>, index: Option<usize>) {
        for z in Zone::ALL {
            self.zone_mut(z).retain(|t| *t != tool);
        }
        if let Some(z) = to {
            let list = self.zone_mut(z);
            let at = index.unwrap_or(list.len()).min(list.len());
            list.insert(at, tool);
        }
    }

    /// One place towards the start (`forward == false`) or the end of its zone. `false` when it
    /// is hidden or already at that end.
    pub fn shift(&mut self, tool: Tool, forward: bool) -> bool {
        let Some((z, i)) = self.find(tool) else { return false };
        let list = self.zone_mut(z);
        let j = if forward { i + 1 } else { i.wrapping_sub(1) };
        if j >= list.len() {
            return false;
        }
        list.swap(i, j);
        true
    }

    /// Each tool at most once (its first place wins).
    pub fn validated(mut self) -> Self {
        let mut seen: Vec<Tool> = Vec::new();
        for z in Zone::ALL {
            self.zone_mut(z).retain(|t| {
                let dup = seen.contains(t);
                seen.push(*t);
                !dup
            });
        }
        self
    }
}

/// Everything the Customize Interface editor changes: the snapshot it undoes, redoes, resets
/// and cancels to. Only layout and looks; never privacy, security or content settings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Arrangement {
    pub interface: InterfaceSettings,
    pub layout: Layout,
    pub sidebar_right: bool,
    pub sidebar_width: u16,
    pub auto_hide: AutoHide,
    pub tab_icons: bool,
    pub tab_close_left: bool,
    pub compact: bool,
    pub page_radius: u8,
    pub page_border: bool,
}

impl Default for Arrangement {
    fn default() -> Self {
        Self::of(&Settings::default())
    }
}

impl Arrangement {
    pub fn of(s: &Settings) -> Self {
        let a = &s.appearance;
        Self {
            interface: s.interface.clone(),
            layout: s.layout,
            sidebar_right: a.sidebar_right,
            sidebar_width: a.sidebar_width,
            auto_hide: a.auto_hide,
            tab_icons: a.tab_icons,
            tab_close_left: a.tab_close_left,
            compact: a.compact,
            page_radius: a.page_radius,
            page_border: a.page_border,
        }
    }

    pub fn apply(&self, s: &mut Settings) {
        s.interface = self.interface.clone();
        s.layout = self.layout;
        let a = &mut s.appearance;
        a.sidebar_right = self.sidebar_right;
        a.sidebar_width = self.sidebar_width;
        a.auto_hide = self.auto_hide;
        a.tab_icons = self.tab_icons;
        a.tab_close_left = self.tab_close_left;
        a.compact = self.compact;
        a.page_radius = self.page_radius;
        a.page_border = self.page_border;
    }

    /// The toolbar lives in the sidebar (the single toolbar layout).
    pub fn single(&self) -> bool {
        self.layout == Layout::Single
    }
}

/// Starting points for the whole arrangement. Applying one is a normal, undoable edit and
/// everything stays editable afterwards.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Preset {
    Standard,
    Minimal,
    Productive,
    Protection,
}

impl Preset {
    pub const ALL: [Preset; 4] = [Preset::Standard, Preset::Minimal, Preset::Productive, Preset::Protection];

    pub fn label(self) -> &'static str {
        match self {
            Preset::Standard => "Standard",
            Preset::Minimal => "Minimal",
            Preset::Productive => "Productive",
            Preset::Protection => "Protection first",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Preset::Standard => "Unlisted's own layout: sidebar, toolbar and framed page.",
            Preset::Minimal => "One toolbar in the sidebar, few buttons, the page edge to edge.",
            Preset::Productive => "Wider sidebar; command bar, split view and reader at hand.",
            Preset::Protection => "Site protection and bookmarks next to the address. Layout only: protection settings do not change.",
        }
    }

    pub fn arrangement(self) -> Arrangement {
        let base = Arrangement::default();
        match self {
            Preset::Standard => base,
            Preset::Minimal => Arrangement {
                interface: InterfaceSettings {
                    toolbar_start: vec![Tool::Back, Tool::Forward, Tool::Reload],
                    toolbar_end: Vec::new(),
                    sidebar_tools: vec![Tool::Settings],
                },
                layout: Layout::Single,
                compact: true,
                page_border: false,
                ..base
            },
            Preset::Productive => Arrangement {
                interface: InterfaceSettings {
                    toolbar_start: vec![Tool::Back, Tool::Forward, Tool::Reload],
                    toolbar_end: vec![Tool::CommandBar, Tool::SplitView, Tool::Reader, Tool::SiteProtection, Tool::Profile],
                    sidebar_tools: vec![Tool::Bookmarks, Tool::History, Tool::Downloads, Tool::Settings],
                },
                layout: Layout::Vertical,
                sidebar_width: 260,
                auto_hide: AutoHide::Off,
                ..base
            },
            Preset::Protection => Arrangement {
                interface: InterfaceSettings {
                    toolbar_start: vec![Tool::Back, Tool::Forward, Tool::Reload, Tool::Home],
                    toolbar_end: vec![Tool::Reader, Tool::Bookmark, Tool::SiteProtection, Tool::Profile],
                    sidebar_tools: vec![Tool::Downloads, Tool::History, Tool::Settings],
                },
                layout: Layout::Vertical,
                auto_hide: AutoHide::Off,
                ..base
            },
        }
    }

    /// The preset `a` is exactly, if any. The layout is part of the match: horizontal tabs, the
    /// sidebar and the single toolbar are three different shells.
    pub fn matching(a: &Arrangement) -> Option<Preset> {
        Preset::ALL.into_iter().find(|p| p.arrangement() == *a)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::PrivacyMode;

    #[test]
    fn default_is_the_pre_customize_layout() {
        let i = InterfaceSettings::default();
        assert_eq!(i.find(Tool::Back), Some((Zone::Start, 0)));
        assert_eq!(i.find(Tool::SiteProtection), Some((Zone::End, 1)));
        assert_eq!(i.find(Tool::Settings), Some((Zone::Sidebar, 1)));
        assert_eq!(i.hidden().len(), Tool::ALL.len() - 9);
        assert_eq!(i.find(Tool::Downloads), Some((Zone::End, 2)));
        assert_eq!(i.find(Tool::Profile), Some((Zone::End, 3)));
        assert!(!i.hidden().contains(&Tool::Reader));
    }

    #[test]
    fn place_moves_hides_and_takes_the_targets_place() {
        let mut i = InterfaceSettings::default();
        // Into another zone, before a tool.
        i.place(Tool::Home, Some(Zone::Start), Some(3));
        assert_eq!(i.toolbar_start, vec![Tool::Back, Tool::Forward, Tool::Reload, Tool::Home]);
        // Within a zone, rightwards: after the target (index of the target before the move).
        i.place(Tool::Back, Some(Zone::Start), Some(2));
        assert_eq!(i.toolbar_start, vec![Tool::Forward, Tool::Reload, Tool::Back, Tool::Home]);
        // Leftwards: before it.
        i.place(Tool::Home, Some(Zone::Start), Some(0));
        assert_eq!(i.toolbar_start, vec![Tool::Home, Tool::Forward, Tool::Reload, Tool::Back]);
        // Across zones, out of range clamps to the end.
        i.place(Tool::Settings, Some(Zone::End), Some(99));
        assert_eq!(i.toolbar_end, vec![Tool::Reader, Tool::SiteProtection, Tool::Downloads, Tool::Profile, Tool::Settings]);
        assert_eq!(i.sidebar_tools, vec![Tool::History]);
        // Hide.
        i.place(Tool::Reader, None, None);
        assert_eq!(i.find(Tool::Reader), None);
        assert!(i.hidden().contains(&Tool::Reader));
    }

    #[test]
    fn shift_stays_inside_its_zone() {
        let mut i = InterfaceSettings::default();
        assert!(!i.shift(Tool::Back, false));
        assert!(i.shift(Tool::Back, true));
        assert_eq!(i.toolbar_start, vec![Tool::Forward, Tool::Back, Tool::Reload]);
        assert!(!i.shift(Tool::Settings, true));
        assert!(!i.shift(Tool::Home, true), "hidden tools do not move");
    }

    #[test]
    fn duplicates_and_unknown_names_are_dropped() {
        let text = "[interface]\ntoolbar_start = [\"back\", \"teleport\", \"back\"]\ntoolbar_end = [\"back\", \"home\"]\n";
        let s: Settings = toml::from_str(text).unwrap();
        let s = s.validated();
        assert_eq!(s.interface.toolbar_start, vec![Tool::Back]);
        assert_eq!(s.interface.toolbar_end, vec![Tool::Home]);
        // A missing key keeps its default.
        assert_eq!(s.interface.sidebar_tools, InterfaceSettings::default().sidebar_tools);
        // Round trip.
        let back: Settings = toml::from_str(&toml::to_string(&s).unwrap()).unwrap();
        assert_eq!(back.interface, s.interface);
    }

    #[test]
    fn presets_change_layout_only_and_are_recognised() {
        for p in Preset::ALL {
            let mut s = Settings::default();
            s.privacy.mode = PrivacyMode::Strict;
            s.privacy.content_blocking = false;
            let before = s.clone();
            p.arrangement().apply(&mut s);
            let s = s.validated();
            assert_eq!(s.privacy, before.privacy, "{p:?} touched privacy");
            assert_eq!(s.theme, before.theme);
            assert_eq!(Arrangement::of(&s), p.arrangement(), "{p:?} survives validation");
            assert_eq!(Preset::matching(&Arrangement::of(&s)), Some(p));
        }
        let mut odd = Arrangement::default();
        odd.interface.place(Tool::Home, Some(Zone::End), None);
        assert_eq!(Preset::matching(&odd), None);
        // Horizontal tabs (the default layout) are the Standard preset; the same arrangement
        // with the sidebar is a layout of its own, not Standard.
        assert_eq!(Preset::matching(&Arrangement::default()), Some(Preset::Standard));
        assert_eq!(Preset::matching(&Arrangement { layout: Layout::Vertical, ..Arrangement::default() }), None);
        assert_eq!(Preset::matching(&Arrangement { layout: Layout::Horizontal, ..Arrangement::default() }), Some(Preset::Standard));
    }
}
