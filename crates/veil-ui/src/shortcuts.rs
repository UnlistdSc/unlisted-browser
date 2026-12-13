//! Browser commands, their GPUI key bindings and the engine-level chords that
//! reach us while web content has keyboard focus.

use gpui::{App, KeyBinding, actions};
use veil_core::settings::Layout;
use veil_engine::KeyChord;

pub(crate) const KEY_CONTEXT: &str = "Browser";

/// Every user-invokable browser command. GPUI actions (chrome focused) and
/// engine shortcuts (page focused) both map onto this enum.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cmd {
    NewTab,
    NewWindow,
    NewPrivateWindow,
    CloseTab,
    ReopenTab,
    NextTab,
    PrevTab,
    /// Zero-based tab index.
    SelectTab(usize),
    LastTab,
    Reload,
    ReloadHard,
    Stop,
    Back,
    Forward,
    DevTools,
    Print,
    FocusAddress,
    Find,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    Fullscreen,
    ToggleSidebar,
    Palette,
    Bookmark,
    DuplicateTab,
    TogglePin,
    SuspendInactive,
    ClearHistory,
    OpenSettings,
    TaskManager,
    ViewSource,
    OpenHistory,
    OpenBookmarks,
    Downloads,
    ClearData,
    FindNext,
    FindPrev,
    SavePage,
    MoveTabLeft,
    MoveTabRight,
    CloseWindow,
    /// Alt+Home: the new tab page.
    Home,
    MainMenu,
    /// F6: address bar and page content in turn.
    CycleFocus,
    /// Ctrl+Shift+A: search open and recently closed tabs.
    TabSearch,
    /// Ctrl+Shift+C: copy the active tab's address (NAV-06).
    CopyUrl,
    /// Ctrl+Alt+C: compact mode on / off (NAV-05).
    ToggleCompactMode,
    /// Ctrl+Shift+F: Renaissance focus mode (sidebar and toolbar hidden, page only).
    ToggleFocusMode,
    /// Ctrl+Alt+S: split view on / off (D-029).
    SplitView,
    /// Split view: exchange the panes.
    SplitSwap,
    /// Split view: side by side <-> stacked.
    SplitRotate,
    /// F9 / Ctrl+Alt+R: reader view on / off (D-030).
    ReaderMode,
    /// The Customize Interface editor (D-031; Renaissance shell).
    CustomizeInterface,
    /// Settings → Profiles (D-032).
    ManageProfiles,
    /// Zero-based space index (Alt+1..9, SPC-01).
    SelectSpace(usize),
    NextSpace,
    PrevSpace,
    NewSpace,
    /// Opens `veil://archive`.
    OpenArchive,
    /// Space switcher menu entries (by space id): edit, delete (confirm), move one place
    /// (`true` = towards the end).
    EditSpace(u32),
    DeleteSpace(u32),
    MoveSpace(u32, bool),
    SetLayout(Layout),
    /// Alt+T: tabs in the sidebar <-> tabs on top (the Nero "deal", reversible mid-way).
    ToggleLayout,
    /// Index into `veil_design::presets()`.
    SetTheme(usize),
}

actions!(
    veil,
    [
        NewTab,
        NewWindow,
        NewPrivateWindow,
        CloseTab,
        ReopenTab,
        NextTab,
        PrevTab,
        Tab1,
        Tab2,
        Tab3,
        Tab4,
        Tab5,
        Tab6,
        Tab7,
        Tab8,
        LastTab,
        Reload,
        ReloadHard,
        Stop,
        GoBack,
        GoForward,
        DevTools,
        Print,
        FocusAddress,
        Find,
        ZoomIn,
        ZoomOut,
        ZoomReset,
        ToggleFullscreen,
        ToggleSidebar,
        OpenPalette,
        BookmarkPage,
        OpenSettings,
        TaskManager,
        ViewSource,
        OpenHistory,
        OpenBookmarks,
        OpenDownloads,
        ClearData,
        FindNext,
        FindPrev,
        SavePage,
        MoveTabLeft,
        MoveTabRight,
        CloseWindow,
        GoHome,
        OpenMainMenu,
        FocusNext,
        FocusPrev,
        CycleFocus,
        OpenTabSearch,
        CopyUrl,
        ToggleCompactMode,
        ToggleFocusMode,
        ToggleSplitView,
        ToggleReaderMode,
        ToggleLayout,
        Space1,
        Space2,
        Space3,
        Space4,
        Space5,
        Space6,
        Space7,
        Space8,
        Space9,
    ]
);

// Windows virtual-key codes.
const VK_TAB: u32 = 0x09;
const VK_LEFT: u32 = 0x25;
const VK_RIGHT: u32 = 0x27;
const VK_0: u32 = 0x30;
const VK_NUMPAD0: u32 = 0x60;
const VK_ADD: u32 = 0x6B;
const VK_SUBTRACT: u32 = 0x6D;
const VK_F5: u32 = 0x74;
const VK_F6: u32 = 0x75;
const VK_F9: u32 = 0x78;
const VK_F11: u32 = 0x7A;
const VK_F12: u32 = 0x7B;
const VK_OEM_PLUS: u32 = 0xBB;
const VK_OEM_MINUS: u32 = 0xBD;
const VK_OEM_COMMA: u32 = 0xBC;
const VK_ESCAPE: u32 = 0x1B;
const VK_A: u32 = 0x41;
const VK_C: u32 = 0x43;
const VK_U: u32 = 0x55;
const VK_I: u32 = 0x49;
const VK_H: u32 = 0x48;
const VK_O: u32 = 0x4F;
const VK_D: u32 = 0x44;
const VK_K: u32 = 0x4B;
const VK_S: u32 = 0x53;
const VK_F: u32 = 0x46;
const VK_L: u32 = 0x4C;
const VK_N: u32 = 0x4E;
const VK_P: u32 = 0x50;
const VK_R: u32 = 0x52;
const VK_T: u32 = 0x54;
const VK_W: u32 = 0x57;
const VK_PRIOR: u32 = 0x21;
const VK_NEXT: u32 = 0x22;
const VK_HOME: u32 = 0x24;
const VK_DELETE: u32 = 0x2E;
const VK_J: u32 = 0x4A;
const VK_G: u32 = 0x47;
const VK_E: u32 = 0x45;
const VK_F3: u32 = 0x72;
const VK_F10: u32 = 0x79;

fn chord(key: u32, ctrl: bool, shift: bool, alt: bool) -> KeyChord {
    KeyChord { key, ctrl, shift, alt }
}

/// The complete chord table. Escape is deliberately absent: pages own it.
pub fn table() -> Vec<(KeyChord, Cmd)> {
    let mut t = vec![
        (chord(VK_T, true, false, false), Cmd::NewTab),
        (chord(VK_N, true, false, false), Cmd::NewWindow),
        (chord(VK_N, true, true, false), Cmd::NewPrivateWindow),
        (chord(VK_W, true, false, false), Cmd::CloseTab),
        (chord(VK_T, true, true, false), Cmd::ReopenTab),
        (chord(VK_TAB, true, false, false), Cmd::NextTab),
        (chord(VK_TAB, true, true, false), Cmd::PrevTab),
        (chord(VK_R, true, false, false), Cmd::Reload),
        (chord(VK_F5, false, false, false), Cmd::Reload),
        (chord(VK_R, true, true, false), Cmd::ReloadHard),
        (chord(VK_F5, false, true, false), Cmd::ReloadHard),
        (chord(VK_F5, true, false, false), Cmd::ReloadHard),
        (chord(VK_LEFT, false, false, true), Cmd::Back),
        (chord(VK_RIGHT, false, false, true), Cmd::Forward),
        (chord(VK_F12, false, false, false), Cmd::DevTools),
        (chord(VK_P, true, false, false), Cmd::Print),
        (chord(VK_L, true, false, false), Cmd::FocusAddress),
        (chord(VK_F6, false, false, false), Cmd::CycleFocus),
        (chord(VK_D, false, false, true), Cmd::FocusAddress),
        (chord(VK_F, true, false, false), Cmd::Find),
        (chord(VK_OEM_PLUS, true, false, false), Cmd::ZoomIn),
        (chord(VK_OEM_PLUS, true, true, false), Cmd::ZoomIn),
        (chord(VK_ADD, true, false, false), Cmd::ZoomIn),
        (chord(VK_OEM_MINUS, true, false, false), Cmd::ZoomOut),
        (chord(VK_SUBTRACT, true, false, false), Cmd::ZoomOut),
        (chord(VK_0, true, false, false), Cmd::ZoomReset),
        (chord(VK_NUMPAD0, true, false, false), Cmd::ZoomReset),
        (chord(VK_F11, false, false, false), Cmd::Fullscreen),
        (chord(VK_S, true, true, false), Cmd::ToggleSidebar),
        (chord(VK_K, true, false, false), Cmd::Palette),
        (chord(VK_A, true, true, false), Cmd::TabSearch),
        (chord(VK_C, true, true, false), Cmd::CopyUrl),
        (chord(VK_C, true, false, true), Cmd::ToggleCompactMode),
        (chord(VK_F, true, true, false), Cmd::ToggleFocusMode),
        (chord(VK_S, true, false, true), Cmd::SplitView),
        (chord(VK_F9, false, false, false), Cmd::ReaderMode),
        (chord(VK_R, true, false, true), Cmd::ReaderMode),
        (chord(VK_D, true, false, false), Cmd::Bookmark),
        (chord(VK_OEM_COMMA, true, false, false), Cmd::OpenSettings),
        (chord(VK_ESCAPE, false, true, false), Cmd::TaskManager),
        (chord(VK_U, true, false, false), Cmd::ViewSource),
        (chord(VK_I, true, true, false), Cmd::DevTools),
        (chord(VK_H, true, false, false), Cmd::OpenHistory),
        (chord(VK_O, true, true, false), Cmd::OpenBookmarks),
        (chord(VK_J, true, false, false), Cmd::Downloads),
        (chord(VK_DELETE, true, true, false), Cmd::ClearData),
        (chord(VK_F3, false, false, false), Cmd::FindNext),
        (chord(VK_G, true, false, false), Cmd::FindNext),
        (chord(VK_F3, false, true, false), Cmd::FindPrev),
        (chord(VK_G, true, true, false), Cmd::FindPrev),
        (chord(VK_S, true, false, false), Cmd::SavePage),
        (chord(VK_NEXT, true, false, false), Cmd::NextTab),
        (chord(VK_PRIOR, true, false, false), Cmd::PrevTab),
        (chord(VK_NEXT, true, true, false), Cmd::MoveTabRight),
        (chord(VK_PRIOR, true, true, false), Cmd::MoveTabLeft),
        (chord(VK_W, true, true, false), Cmd::CloseWindow),
        (chord(VK_HOME, false, false, true), Cmd::Home),
        (chord(VK_F, false, false, true), Cmd::MainMenu),
        (chord(VK_E, false, false, true), Cmd::MainMenu),
        (chord(VK_F10, false, false, false), Cmd::MainMenu),
        (chord(VK_T, false, false, true), Cmd::ToggleLayout),
    ];
    for n in 1..=8u32 {
        t.push((chord(VK_0 + n, true, false, false), Cmd::SelectTab(n as usize - 1)));
    }
    t.push((chord(VK_0 + 9, true, false, false), Cmd::LastTab));
    // Alt+1..9: spaces (also captured while the page has focus).
    for n in 1..=9u32 {
        t.push((chord(VK_0 + n, false, false, true), Cmd::SelectSpace(n as usize - 1)));
    }
    t
}

pub fn command_for(c: KeyChord) -> Option<Cmd> {
    table().into_iter().find(|(k, _)| *k == c).map(|(_, cmd)| cmd)
}

pub fn engine_chords() -> Vec<KeyChord> {
    table().into_iter().map(|(k, _)| k).collect()
}

pub(crate) fn bind_keys(cx: &mut App) {
    let c = Some(KEY_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("ctrl-t", NewTab, c),
        KeyBinding::new("ctrl-n", NewWindow, c),
        KeyBinding::new("ctrl-shift-n", NewPrivateWindow, c),
        KeyBinding::new("ctrl-w", CloseTab, c),
        KeyBinding::new("ctrl-shift-t", ReopenTab, c),
        KeyBinding::new("ctrl-tab", NextTab, c),
        KeyBinding::new("ctrl-shift-tab", PrevTab, c),
        KeyBinding::new("ctrl-1", Tab1, c),
        KeyBinding::new("ctrl-2", Tab2, c),
        KeyBinding::new("ctrl-3", Tab3, c),
        KeyBinding::new("ctrl-4", Tab4, c),
        KeyBinding::new("ctrl-5", Tab5, c),
        KeyBinding::new("ctrl-6", Tab6, c),
        KeyBinding::new("ctrl-7", Tab7, c),
        KeyBinding::new("ctrl-8", Tab8, c),
        KeyBinding::new("ctrl-9", LastTab, c),
        KeyBinding::new("ctrl-r", Reload, c),
        KeyBinding::new("f5", Reload, c),
        KeyBinding::new("ctrl-shift-r", ReloadHard, c),
        KeyBinding::new("shift-f5", ReloadHard, c),
        KeyBinding::new("ctrl-f5", ReloadHard, c),
        KeyBinding::new("escape", Stop, c),
        KeyBinding::new("alt-left", GoBack, c),
        KeyBinding::new("alt-right", GoForward, c),
        KeyBinding::new("f12", DevTools, c),
        KeyBinding::new("ctrl-p", Print, c),
        KeyBinding::new("ctrl-l", FocusAddress, c),
        KeyBinding::new("f6", CycleFocus, c),
        KeyBinding::new("alt-d", FocusAddress, c),
        KeyBinding::new("ctrl-f", Find, c),
        KeyBinding::new("ctrl-=", ZoomIn, c),
        KeyBinding::new("ctrl-+", ZoomIn, c),
        KeyBinding::new("ctrl-shift-=", ZoomIn, c),
        KeyBinding::new("ctrl--", ZoomOut, c),
        KeyBinding::new("ctrl-0", ZoomReset, c),
        KeyBinding::new("f11", ToggleFullscreen, c),
        KeyBinding::new("ctrl-shift-s", ToggleSidebar, c),
        KeyBinding::new("ctrl-k", OpenPalette, c),
        KeyBinding::new("ctrl-shift-a", OpenTabSearch, c),
        KeyBinding::new("ctrl-shift-c", CopyUrl, c),
        KeyBinding::new("ctrl-alt-c", ToggleCompactMode, c),
        KeyBinding::new("ctrl-shift-f", ToggleFocusMode, c),
        KeyBinding::new("ctrl-alt-s", ToggleSplitView, c),
        KeyBinding::new("f9", ToggleReaderMode, c),
        KeyBinding::new("ctrl-alt-r", ToggleReaderMode, c),
        KeyBinding::new("ctrl-d", BookmarkPage, c),
        KeyBinding::new("ctrl-,", OpenSettings, c),
        KeyBinding::new("shift-escape", TaskManager, c),
        KeyBinding::new("ctrl-u", ViewSource, c),
        KeyBinding::new("ctrl-shift-i", DevTools, c),
        KeyBinding::new("ctrl-h", OpenHistory, c),
        KeyBinding::new("ctrl-shift-o", OpenBookmarks, c),
        KeyBinding::new("ctrl-j", OpenDownloads, c),
        KeyBinding::new("ctrl-shift-delete", ClearData, c),
        KeyBinding::new("f3", FindNext, c),
        KeyBinding::new("ctrl-g", FindNext, c),
        KeyBinding::new("shift-f3", FindPrev, c),
        KeyBinding::new("ctrl-shift-g", FindPrev, c),
        KeyBinding::new("ctrl-s", SavePage, c),
        KeyBinding::new("ctrl-pagedown", NextTab, c),
        KeyBinding::new("ctrl-pageup", PrevTab, c),
        KeyBinding::new("ctrl-shift-pagedown", MoveTabRight, c),
        KeyBinding::new("ctrl-shift-pageup", MoveTabLeft, c),
        KeyBinding::new("ctrl-shift-w", CloseWindow, c),
        KeyBinding::new("alt-home", GoHome, c),
        KeyBinding::new("alt-f", OpenMainMenu, c),
        KeyBinding::new("alt-e", OpenMainMenu, c),
        KeyBinding::new("f10", OpenMainMenu, c),
        KeyBinding::new("alt-t", ToggleLayout, c),
        KeyBinding::new("alt-1", Space1, c),
        KeyBinding::new("alt-2", Space2, c),
        KeyBinding::new("alt-3", Space3, c),
        KeyBinding::new("alt-4", Space4, c),
        KeyBinding::new("alt-5", Space5, c),
        KeyBinding::new("alt-6", Space6, c),
        KeyBinding::new("alt-7", Space7, c),
        KeyBinding::new("alt-8", Space8, c),
        KeyBinding::new("alt-9", Space9, c),
        KeyBinding::new("tab", FocusNext, c),
        KeyBinding::new("shift-tab", FocusPrev, c),
    ]);
    // These two are routed to the active browser window here rather than in the window's own
    // action table.
    cx.on_action(|_: &CycleFocus, cx| crate::app::run_in_active_window(cx, Cmd::CycleFocus));
    cx.on_action(|_: &OpenTabSearch, cx| crate::app::run_in_active_window(cx, Cmd::TabSearch));
    macro_rules! space_action {
        ($($a:ident => $i:expr),*) => {$(
            cx.on_action(|_: &$a, cx| crate::app::run_in_active_window(cx, Cmd::SelectSpace($i)));
        )*};
    }
    space_action!(Space1 => 0, Space2 => 1, Space3 => 2, Space4 => 3, Space5 => 4, Space6 => 5, Space7 => 6, Space8 => 7, Space9 => 8);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chords_are_unique() {
        let t = table();
        for (i, (a, _)) in t.iter().enumerate() {
            assert!(t[i + 1..].iter().all(|(b, _)| a != b), "duplicate chord {a:?}");
        }
    }

    #[test]
    fn lookup() {
        assert_eq!(command_for(chord(VK_T, true, true, false)), Some(Cmd::ReopenTab));
        assert_eq!(command_for(chord(0x33, true, false, false)), Some(Cmd::SelectTab(2)));
        assert_eq!(command_for(chord(0x39, true, false, false)), Some(Cmd::LastTab));
        assert_eq!(command_for(chord(0x32, false, false, true)), Some(Cmd::SelectSpace(1)));
        assert_eq!(command_for(chord(VK_T, false, false, true)), Some(Cmd::ToggleLayout));
        assert_eq!(command_for(chord(0x1B, false, false, false)), None);
    }
}
