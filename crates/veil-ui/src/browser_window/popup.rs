//! Page context menu (D-016), main menu and docked DevTools.

use gpui::{App, ClipboardItem, Hsla, Pixels, Point};
use veil_engine::{ContextMenuAction, ContextMenuId, ContextMenuInfo};

use super::chrome::sidebar::{FOLDER_COLORS, OrgAct, parse_color};
use super::*;
use crate::text_input::EditOp;
use veil_core::folders::FolderId;
use super::overlays::{self, Surface, TRIG_MAIN_MENU, TRIG_PROFILE};
use super::shell::overlay::{Geometry, Kind, OpenSpec, OverlayId, Placement, Rect, Trigger};

#[derive(Clone, Debug)]
pub(super) enum MAct {
    Engine(ContextMenuAction),
    OpenTab(String),
    OpenWindow(String),
    OpenPrivate(String),
    CopyText(String, &'static str),
    /// Open text in a new tab (URL or search, via the omnibox resolver).
    Open(String),
    SavePage,
    /// Tab context menu entry for a specific tab.
    Tab(MenuItem, TabId),
    /// Address-bar editing command (selection restored from `Popup::addr_sel`).
    Addr(EditOp),
    /// Navigate to the clipboard text (address-bar "Paste and go / search").
    AddrPasteGo(String),
    /// Jump in the back/forward list of a view.
    History(ViewId, i32),
    Cmd(Cmd),
    Downloads,
    Archive,
    About,
    PrivacyReceipt,
    /// Inline zoom row (no activation; handled by the row's own controls).
    Zoom,
    /// Sidebar organisation (folders, Essentials, spaces).
    Org(OrgAct),
    /// Open a profile in its own process (D-032).
    OpenProfile(String),
    /// Settings → Profiles.
    ManageProfiles,
    /// A submenu: replaces the list; its first row goes back.
    Sub(Vec<MItem>),
    Back,
}

#[derive(Clone, Debug)]
pub(super) struct MItem {
    pub label: String,
    pub hint: &'static str,
    pub enabled: bool,
    pub sep_before: bool,
    pub act: MAct,
    pub bold: bool,
    /// A colour dot before the label (folder colours).
    pub dot: Option<Hsla>,
    pub checked: bool,
}

pub(super) struct PageCtx {
    pub menu: ContextMenuId,
    /// View-relative physical point of the click (for Inspect).
    pub point: (i32, i32),
}

/// Snapshot of a closed menu for its exit fade.
pub(super) struct PopupGhost {
    pub pos: Point<Pixels>,
    pub items: Vec<MItem>,
    pub selected: Option<usize>,
    pub width: f32,
    pub generation: u64,
    /// The stack entry that is closing; the ghost is painted until `finished`.
    pub overlay: OverlayId,
}

impl Popup {
    pub(super) fn ghost(&self) -> PopupGhost {
        PopupGhost {
            pos: self.pos,
            items: self.items.clone(),
            selected: self.selected,
            width: self.width,
            generation: super::chrome::next_anim_id(),
            overlay: self.overlay,
        }
    }
}

pub(super) struct Popup {
    pub pos: Point<Pixels>,
    pub items: Vec<MItem>,
    /// Highlighted row: none when opened with the pointer; follows hover and arrow keys
    /// (one highlight at a time).
    pub selected: Option<usize>,
    pub focus: FocusHandle,
    pub generation: u64,
    pub page: Option<PageCtx>,
    /// The stack entry that owns this menu's lifecycle and placement.
    pub overlay: OverlayId,
    /// Address-bar menu: the selection to restore when the field regains focus.
    pub addr_sel: Option<std::ops::Range<usize>>,
    pub width: f32,
    /// Where the menu was asked to open (submenus re-fit around it) and on which side.
    pub anchor: Rect,
    pub pref: Placement,
    /// Lists left behind by submenus.
    pub back: Vec<Vec<MItem>>,
    /// Scroll position, when the window is too low for the whole list.
    pub scroll: gpui::ScrollHandle,
}

pub(super) struct DevToolsState {
    pub view: ViewId,
    pub shown: bool,
    pub last: PhysicalRect,
    pub inspect: Option<(i32, i32)>,
}

fn item(label: impl Into<String>, hint: &'static str, enabled: bool, act: MAct) -> MItem {
    MItem { label: label.into(), hint, enabled, sep_before: false, act, bold: false, dot: None, checked: false }
}

fn sep(mut i: MItem) -> MItem {
    i.sep_before = true;
    i
}

/// Remove well-known tracking parameters from a URL (pure; query and fragment only).
pub(super) fn clean_link(url: &str) -> String {
    const EXACT: [&str; 10] =
        ["fbclid", "gclid", "dclid", "msclkid", "mc_eid", "igshid", "yclid", "_hsenc", "_hsmkt", "ref_src"];
    let (base, frag) = match url.split_once('#') {
        Some((b, f)) => (b, Some(f)),
        None => (url, None),
    };
    let Some((path, query)) = base.split_once('?') else { return url.to_owned() };
    let kept: Vec<&str> = query
        .split('&')
        .filter(|kv| {
            let name = kv.split('=').next().unwrap_or("").to_ascii_lowercase();
            !(name.starts_with("utm_") || EXACT.contains(&name.as_str()))
        })
        .filter(|kv| !kv.is_empty())
        .collect();
    let mut out = path.to_owned();
    if !kept.is_empty() {
        out.push('?');
        out.push_str(&kept.join("&"));
    }
    if let Some(f) = frag {
        out.push('#');
        out.push_str(f);
    }
    out
}

/// Does a selection look like a URL or host name (single token, dotted, alphabetic TLD)?
pub(super) fn looks_like_url(s: &str) -> bool {
    if s.is_empty() || s.len() > 2048 || s.chars().any(char::is_whitespace) {
        return false;
    }
    if s.starts_with("http://") || s.starts_with("https://") {
        return true;
    }
    let host = s.split(['/', '?', '#']).next().unwrap_or("");
    let host = host.rsplit_once('@').map_or(host, |(_, h)| h);
    let host = host.split(':').next().unwrap_or("");
    let mut labels = host.split('.');
    let (Some(first), Some(_)) = (labels.next(), host.split('.').nth(1)) else { return false };
    let tld = host.rsplit('.').next().unwrap_or("");
    !first.is_empty()
        && tld.len() >= 2
        && tld.chars().all(|c| c.is_ascii_alphabetic())
        && host.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
}

/// Back (`back`) or forward entries of a navigation list, nearest first, at most 12.
fn history_items(view: ViewId, entries: &[veil_engine::HistoryEntry], current: usize, back: bool) -> Vec<MItem> {
    const MAX: usize = 15;
    let pick: Vec<usize> = if back {
        (0..current.min(entries.len())).rev().take(MAX).collect()
    } else {
        (current.saturating_add(1)..entries.len()).take(MAX).collect()
    };
    pick.into_iter()
        .map(|i| {
            let e = &entries[i];
            let label = if e.title.trim().is_empty() { e.url.as_str() } else { e.title.as_str() };
            item(clip(label, 40), "", true, MAct::History(view, i as i32 - current as i32))
        })
        .collect()
}

fn clip(text: &str, max: usize) -> String {
    let t: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if t.chars().count() > max {
        format!("{}\u{2026}", t.chars().take(max).collect::<String>())
    } else {
        t
    }
}

impl BrowserWindow {
    // ---- building ---------------------------------------------------------------------------

    fn page_items(info: &ContextMenuInfo, engine_name: &str) -> Vec<MItem> {
        use ContextMenuAction as A;
        let mut groups: Vec<Vec<MItem>> = Vec::new();

        if info.is_editable {
            let mut g = Vec::new();
            if !info.misspelled_word.is_empty() {
                for (i, sug) in info.suggestions.iter().take(5).enumerate() {
                    let mut it = item(sug.clone(), "", true, MAct::Engine(A::ReplaceMisspelling(i as u8)));
                    it.bold = true;
                    g.push(it);
                }
                g.push(item("Add to dictionary", "", true, MAct::Engine(A::AddToDictionary)));
                groups.push(std::mem::take(&mut g));
            }
            groups.push(vec![
                item("Undo", "Ctrl+Z", info.can_undo, MAct::Engine(A::Undo)),
                item("Redo", "Ctrl+Shift+Z", info.can_redo, MAct::Engine(A::Redo)),
            ]);
            groups.push(vec![
                item("Cut", "Ctrl+X", info.can_cut, MAct::Engine(A::Cut)),
                item("Copy", "Ctrl+C", info.can_copy, MAct::Engine(A::Copy)),
                item("Paste", "Ctrl+V", info.can_paste, MAct::Engine(A::Paste)),
                item("Paste as plain text", "Ctrl+Shift+V", info.can_paste, MAct::Engine(A::PasteAsPlainText)),
                item("Delete", "", info.can_delete, MAct::Engine(A::Delete)),
            ]);
            groups.push(vec![item("Select all", "Ctrl+A", info.can_select_all, MAct::Engine(A::SelectAll))]);
        } else if !info.selection_text.is_empty() {
            let mut g = vec![
                item("Copy", "Ctrl+C", true, MAct::Engine(A::Copy)),
                item(
                    format!("Search {engine_name} for \u{201C}{}\u{201D}", clip(&info.selection_text, 24)),
                    "",
                    true,
                    MAct::Open(info.selection_text.clone()),
                ),
            ];
            let sel = info.selection_text.trim();
            if looks_like_url(sel) {
                g.insert(1, item(format!("Go to {}", clip(sel, 28)), "", true, MAct::Open(sel.to_owned())));
            }
            groups.push(g);
        }

        if let Some(link) = &info.link_url {
            let clean = clean_link(link);
            let mut g = vec![
                item("Open link in new tab", "", true, MAct::OpenTab(link.clone())),
                item("Open link in new window", "", true, MAct::OpenWindow(link.clone())),
                item("Open link in private window", "", true, MAct::OpenPrivate(link.clone())),
            ];
            groups.push(std::mem::take(&mut g));
            g.push(item("Copy link address", "", true, MAct::CopyText(link.clone(), "Link copied")));
            if clean != *link {
                g.push(item("Copy clean link", "", true, MAct::CopyText(clean, "Clean link copied")));
            }
            g.push(item("Save link as\u{2026}", "", true, MAct::Engine(A::SaveLinkOrMedia)));
            groups.push(g);
        }
        if let (true, Some(img)) = (info.is_image, &info.media_url) {
            groups.push(vec![
                item("Open image in new tab", "", true, MAct::OpenTab(img.clone())),
                item("Save image as\u{2026}", "", true, MAct::Engine(A::SaveLinkOrMedia)),
                item("Copy image", "", true, MAct::Engine(A::CopyImage)),
                item("Copy image address", "", true, MAct::CopyText(img.clone(), "Image address copied")),
            ]);
        }
        if !info.is_editable && info.link_url.is_none() && !(info.is_image && info.media_url.is_some()) {
            if info.selection_text.is_empty() {
                groups.push(vec![
                    item("Back", "Alt+Left", info.can_go_back, MAct::Engine(A::Back)),
                    item("Forward", "Alt+Right", info.can_go_forward, MAct::Engine(A::Forward)),
                    item("Reload", "Ctrl+R", true, MAct::Engine(A::Reload)),
                ]);
                groups.push(vec![
                    item("Save as\u{2026}", "Ctrl+S", true, MAct::SavePage),
                    item("Print\u{2026}", "Ctrl+P", true, MAct::Engine(A::Print)),
                ]);
                groups.push(vec![item("View page source", "Ctrl+U", true, MAct::Engine(A::ViewSource))]);
            } else {
                groups.push(vec![item("Print\u{2026}", "Ctrl+P", true, MAct::Engine(A::Print))]);
            }
        }
        groups.push(vec![item("Inspect", "Ctrl+Shift+I", true, MAct::Engine(A::Inspect))]);

        let mut v = Vec::new();
        for g in groups.into_iter().filter(|g| !g.is_empty()) {
            for (i, mut it) in g.into_iter().enumerate() {
                it.sep_before = i == 0 && !v.is_empty();
                v.push(it);
            }
        }
        v
    }

    fn main_items(&self, horizontal: bool) -> Vec<MItem> {
        let live = self.active_view().is_some();
        let has_url = self.model.active().is_some_and(|t| !t.is_new_tab_page() && !t.url.is_empty());
        let private = self.is_private();
        let mut v = vec![
            item("New tab", "Ctrl+T", true, MAct::Cmd(Cmd::NewTab)),
            item("New window", "Ctrl+N", true, MAct::Cmd(Cmd::NewWindow)),
            item("New private window", "Ctrl+Shift+N", true, MAct::Cmd(Cmd::NewPrivateWindow)),
            sep(item("History", "Ctrl+H", true, MAct::Cmd(Cmd::OpenHistory))),
            item("Downloads", "Ctrl+J", true, MAct::Downloads),
            item("Bookmarks", "Ctrl+Shift+O", !private, MAct::Cmd(Cmd::OpenBookmarks)),
            item("Archive", "", !private, MAct::Archive),
            item("Clear browsing data\u{2026}", "Ctrl+Shift+Del", true, MAct::Cmd(Cmd::ClearData)),
            sep(item("Zoom", "", live, MAct::Zoom)),
            item("Find\u{2026}", "Ctrl+F", live, MAct::Cmd(Cmd::Find)),
            item("Print\u{2026}", "Ctrl+P", live, MAct::Cmd(Cmd::Print)),
            item("Save page as\u{2026}", "Ctrl+S", live, MAct::SavePage),
            item("Copy page link", "Ctrl+Shift+C", has_url, MAct::Cmd(Cmd::CopyUrl)),
            sep(item("Developer tools", "F12", live, MAct::Cmd(Cmd::DevTools))),
            item("Task manager", "Shift+Esc", true, MAct::Cmd(Cmd::TaskManager)),
            item("Privacy receipt", "", true, MAct::PrivacyReceipt),
            item("Profiles\u{2026}", "", true, MAct::ManageProfiles),
            sep(item("Compact mode", "Ctrl+Alt+C", true, MAct::Cmd(Cmd::ToggleCompactMode))),
            item("Settings", "Ctrl+,", true, MAct::Cmd(Cmd::OpenSettings)),
            item("About Unlisted", "", true, MAct::About),
        ];
        // The Renaissance shell has a compact sidebar and a focus mode instead of auto-hide compact.
        if super::shell::enabled()
            && let Some(at) = v.iter().position(|i| matches!(i.act, MAct::Cmd(Cmd::ToggleCompactMode)))
        {
            v[at] = sep(item("Compact sidebar", "Ctrl+Shift+S", true, MAct::Cmd(Cmd::ToggleSidebar)));
            v.insert(at + 1, item("Focus mode", "Ctrl+Shift+F", true, MAct::Cmd(Cmd::ToggleFocusMode)));
            v.insert(at + 2, item("Customize interface\u{2026}", "", true, MAct::Cmd(Cmd::CustomizeInterface)));
            // Tabs on top: there is no sidebar to make compact.
            if horizontal {
                v.remove(at);
                v[at].sep_before = true;
            }
        }
        // Our own pages have nothing to zoom, find in, print or save: those rows are left out
        // rather than shown grey.
        if !live {
            v.retain(|i| !matches!(i.act, MAct::Zoom | MAct::SavePage | MAct::Cmd(Cmd::Find | Cmd::Print | Cmd::DevTools)) && (i.enabled || !matches!(i.act, MAct::Cmd(Cmd::CopyUrl))));
            if let Some(first) = v.iter_mut().find(|i| matches!(i.act, MAct::Cmd(Cmd::CopyUrl | Cmd::TaskManager))) {
                first.sep_before = true;
            }
        }
        v
    }

    /// The profile menu (D-032): every profile (this one checked; another opens in its own
    /// windows), then the profiles page.
    fn profile_items(cx: &mut App) -> Vec<MItem> {
        let _ = crate::profiles::refresh(cx);
        let current = crate::profiles::current_id(cx);
        let mut v: Vec<MItem> = crate::profiles::list(cx)
            .into_iter()
            .map(|p| {
                let open = p.id != current && crate::profiles::is_open(cx, &p.id);
                let mut it = item(p.name.clone(), if open { "Open" } else { "" }, true, MAct::OpenProfile(p.id.clone()));
                it.dot = Some(crate::profiles::color(p.color));
                it.checked = p.id == current;
                it
            })
            .collect();
        v.push(sep(item("Add or manage profiles\u{2026}", "", true, MAct::ManageProfiles)));
        v
    }

    pub(super) fn open_profile_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.overlays.is_open_trigger(TRIG_PROFILE) {
            self.close_popup(window, cx, true);
            return;
        }
        let items = Self::profile_items(cx);
        match self.profile_anchor.get() {
            Some(b) => {
                let anchor = overlays::rect_of(b);
                self.show_popup_geo(anchor, Placement::BelowEnd, POPUP_WIDTH, Some((TRIG_PROFILE, Some(anchor))), items, None, window, cx);
            }
            None => {
                let m = window.mouse_position();
                self.show_popup(gpui::point(m.x - gpui::px(220.0), m.y + gpui::px(14.0)), items, None, window, cx);
            }
        }
    }

    fn tab_items(&self, tab: TabId, cx: &App) -> Vec<MItem> {
        let Some(t) = self.model.tab(tab) else { return Vec::new() };
        // Pinned tabs are excluded; with nothing eligible the item is disabled (spec A6).
        let others = self.model.bulk_close_targets(tab, BulkClose::Others);
        let right = self.model.bulk_close_targets(tab, BulkClose::Right);
        let muted = self.tab_ui.get(&tab).is_some_and(|u| u.muted);
        let real = !t.is_internal();
        let a = |m: MenuItem| MAct::Tab(m, tab);
        let mut v = vec![
            item("New tab to the right", "", true, a(MenuItem::NewRight)),
            sep(item("Reload", "Ctrl+R", real, a(MenuItem::Reload))),
            item("Duplicate", "", real && !t.url.is_empty(), a(MenuItem::Duplicate)),
            item(if t.pinned { "Unpin tab" } else { "Pin tab" }, "", true, a(MenuItem::Pin)),
            item(
                if t.essential { "Remove from Essentials" } else { "Add to Essentials" },
                "",
                true,
                MAct::Org(OrgAct::ToggleEssential(tab)),
            ),
            item(if muted { "Unmute tab" } else { "Mute tab" }, "", self.can_toggle_mute(tab), a(MenuItem::Mute)),
            {
                let in_pair = self.model.split_shown().is_some_and(|s| s.contains(tab));
                let active = self.model.active_id() == Some(tab);
                let label = if in_pair { "Close split view" } else { "Split view with current tab" };
                sep(item(label, if in_pair { "Ctrl+Alt+S" } else { "" }, in_pair || !active, a(MenuItem::Split)))
            },
            sep(item("Close", "Ctrl+W", true, a(MenuItem::Close))),
            item("Close other tabs", "", !others.is_empty(), a(MenuItem::CloseOthers)),
            item("Close tabs to the right", "", !right.is_empty(), a(MenuItem::CloseRight)),
            sep(item("Reopen closed tab", "Ctrl+Shift+T", !self.model.recently_closed().is_empty(), MAct::Cmd(Cmd::ReopenTab))),
        ];
        // Placement: only for tabs of a space (Essentials belong to none).
        if !t.essential {
            let mut place: Vec<MItem> = Vec::new();
            let folders = self.folder_list();
            if !folders.is_empty() || t.folder.is_some() {
                let mut sub = vec![item("Back", "\u{2039}", true, MAct::Back)];
                if t.folder.is_some() {
                    sub.push(sep(item("Top level", "", true, MAct::Org(OrgAct::PinRoot(tab)))));
                }
                for (i, (f, depth)) in folders.iter().enumerate() {
                    let Some(fo) = self.model.folder(*f) else { continue };
                    let name = if fo.name.is_empty() { "Untitled" } else { fo.name.as_str() };
                    let label = format!("{}{}", "\u{2003}".repeat(depth - 1), name);
                    let mut it = item(label, "", t.folder != Some(*f), MAct::Org(OrgAct::MoveToFolder(tab, *f)));
                    it.checked = t.folder == Some(*f);
                    it.dot = parse_color(&fo.color);
                    if i == 0 && t.folder.is_none() {
                        it.sep_before = true;
                    }
                    sub.push(it);
                }
                place.push(sep(item("Move to folder", "\u{25B8}", true, MAct::Sub(sub))));
            }
            let spaces = &app::settings(cx).spaces;
            if spaces.len() > 1 {
                let mut sub = vec![item("Back", "\u{2039}", true, MAct::Back)];
                for (i, sp) in spaces.iter().filter(|sp| sp.id != t.space).enumerate() {
                    let it = item(sp.name.clone(), "", true, MAct::Org(OrgAct::MoveToSpace(tab, sp.id)));
                    sub.push(if i == 0 { sep(it) } else { it });
                }
                let it = item("Move to space", "\u{25B8}", true, MAct::Sub(sub));
                place.push(if place.is_empty() { sep(it) } else { it });
            }
            // Right after Pin / Essentials / Mute (before the Close group).
            let at = v.iter().position(|i| i.label == "Close").unwrap_or(v.len());
            for (k, it) in place.into_iter().enumerate() {
                v.insert(at + k, it);
            }
            if let Some(c) = v.iter_mut().find(|i| i.label == "Close") {
                c.sep_before = true;
            }
        }
        v
    }

    fn folder_items(&self, fid: FolderId) -> Vec<MItem> {
        let Some(f) = self.model.folder(fid) else { return Vec::new() };
        let mut colors = vec![item("Back", "\u{2039}", true, MAct::Back)];
        let mut none = item("No colour", "", true, MAct::Org(OrgAct::FolderColor(fid, String::new())));
        none.checked = f.color.is_empty();
        none.sep_before = true;
        colors.push(none);
        for (name, hex) in FOLDER_COLORS {
            let mut it = item(name, "", true, MAct::Org(OrgAct::FolderColor(fid, hex.to_owned())));
            it.dot = parse_color(hex);
            it.checked = f.color.eq_ignore_ascii_case(hex);
            colors.push(it);
        }
        let mut colour = item("Colour", "\u{25B8}", true, MAct::Sub(colors));
        colour.dot = parse_color(&f.color);
        vec![
            item("New folder inside", "", self.can_nest_in(fid), MAct::Org(OrgAct::NewFolder(Some(fid)))),
            item("Rename", "F2", true, MAct::Org(OrgAct::RenameFolder(fid))),
            colour,
            sep(item("Delete folder", "", true, MAct::Org(OrgAct::DeleteFolder(fid)))),
        ]
    }

    fn strip_items(&self, layout: Layout) -> Vec<MItem> {
        let mut v = vec![
            item("New tab", "Ctrl+T", true, MAct::Cmd(Cmd::NewTab)),
        ];
        // Folders live in the sidebar: horizontal tabs have none.
        let strip = super::shell::enabled() && layout == Layout::Horizontal;
        if (layout.has_sidebar() || super::shell::enabled()) && !strip && !self.sidebar_collapsed {
            v.push(item("New folder", "", true, MAct::Org(OrgAct::NewFolder(None))));
        }
        v.push(item("Reopen closed tab", "Ctrl+Shift+T", !self.model.recently_closed().is_empty(), MAct::Cmd(Cmd::ReopenTab)));
        // The shell draws horizontal tabs, the sidebar and the single toolbar.
        if super::shell::enabled() {
            let mut rest = Vec::new();
            if strip {
                rest.push(item("Use vertical tabs", "", true, MAct::Cmd(Cmd::SetLayout(Layout::Vertical))));
            } else {
                rest.push(item("Use horizontal tabs", "", true, MAct::Cmd(Cmd::SetLayout(Layout::Horizontal))));
                rest.push(if layout == Layout::Single {
                    item("Use a separate toolbar", "", true, MAct::Cmd(Cmd::SetLayout(Layout::Vertical)))
                } else {
                    item("Use single toolbar", "", true, MAct::Cmd(Cmd::SetLayout(Layout::Single)))
                });
            }
            for (i, it) in rest.into_iter().enumerate() {
                v.push(if i == 0 { sep(it) } else { it });
            }
            return v;
        }
        let layout = layout.classic();
        let layouts = [
            (Layout::Vertical, "Use vertical tabs"),
            (Layout::Horizontal, "Use horizontal tabs"),
            (Layout::Zen, "Use Zen layout"),
        ];
        for (i, (l, label)) in layouts.into_iter().filter(|(l, _)| *l != layout).enumerate() {
            let it = item(label, "", true, MAct::Cmd(Cmd::SetLayout(l)));
            v.push(if i == 0 { sep(it) } else { it });
        }
        v
    }

    // ---- open / close -----------------------------------------------------------------------

    pub(super) fn on_context_menu(
        &mut self,
        view: ViewId,
        menu: ContextMenuId,
        info: &ContextMenuInfo,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A previous page menu is answered (Dismiss) before the new one takes over.
        self.close_popup(window, cx, false);
        tracing::debug!(?view, ?menu, active = ?self.active_view(), "page context menu requested");
        if self.closing || self.active_view() != Some(view) {
            self.engine.send(EngineCommand::ContextMenuAction { menu, action: ContextMenuAction::Dismiss });
            return;
        }
        let engine = cx.global::<AppState>().settings.search_engine();
        let items = Self::page_items(info, &engine.name);
        let vp = self.viewport.get();
        let sf = window.scale_factor().max(0.5);
        let pos = gpui::point(gpui::px((vp.x + info.x) as f32 / sf), gpui::px((vp.y + info.y) as f32 / sf));
        let ctx = PageCtx { menu, point: (info.x, info.y) };
        self.show_popup(pos, items, Some(ctx), window, cx);
    }

    pub(super) fn open_main_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Second click on the menu button closes it (same idempotent close path).
        if self.overlays.is_open_trigger(TRIG_MAIN_MENU) {
            self.close_popup(window, cx, true);
            return;
        }
        let items = self.main_items(app::settings(cx).layout == veil_core::settings::Layout::Horizontal);
        // Anchored under the menu button (right-aligned) when it has been laid out.
        match self.menu_anchor.get() {
            Some(b) => {
                let anchor = overlays::rect_of(b);
                self.show_popup_geo(anchor, Placement::BelowEnd, POPUP_WIDTH, Some((TRIG_MAIN_MENU, Some(anchor))), items, None, window, cx);
            }
            None => {
                let m = window.mouse_position();
                let pos = gpui::point(m.x - gpui::px(220.0), m.y + gpui::px(14.0));
                self.show_popup(pos, items, None, window, cx);
            }
        }
    }

    pub(super) fn open_tab_menu(&mut self, tab: TabId, pos: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        if self.closing {
            return;
        }
        let items = self.tab_items(tab, cx);
        if items.is_empty() {
            return;
        }
        self.close_popup(window, cx, false);
        self.show_popup(pos, items, None, window, cx);
    }

    pub(super) fn open_folder_menu(&mut self, folder: FolderId, pos: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        if self.closing {
            return;
        }
        let items = self.folder_items(folder);
        if items.is_empty() {
            return;
        }
        self.close_popup(window, cx, false);
        self.show_popup(pos, items, None, window, cx);
    }

    /// Right click on empty tab-strip / sidebar space.
    pub(super) fn open_strip_menu(&mut self, pos: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        if self.closing {
            return;
        }
        self.close_popup(window, cx, false);
        let items = self.strip_items(app::settings(cx).layout);
        self.show_popup(pos, items, None, window, cx);
    }

    /// Ask the engine for the back/forward list; the menu opens when it answers.
    pub(super) fn request_history_menu(&mut self, back: bool, pos: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(t) = self.model.active().filter(|t| !t.is_internal()) else { return };
        let (view, possible) = (t.view, if back { t.can_go_back } else { t.can_go_forward });
        let Some(view) = view.filter(|_| possible) else { return };
        self.pending_history = Some((back, pos));
        self.engine.send(EngineCommand::GetNavigationHistory(view));
        cx.notify();
    }

    pub(super) fn on_navigation_history(
        &mut self,
        view: ViewId,
        entries: &[veil_engine::HistoryEntry],
        current: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((back, pos)) = self.pending_history.take() else { return };
        if self.closing || self.active_view() != Some(view) {
            return;
        }
        let items = history_items(view, entries, current, back);
        if items.is_empty() {
            return;
        }
        self.close_popup(window, cx, false);
        // Leading edge of the button, just below it; 280 wide.
        match self.nav_anchor.get()[usize::from(!back)] {
            Some(b) => self.show_popup_geo(overlays::rect_of(b), Placement::BelowStart, HISTORY_WIDTH, None, items, None, window, cx),
            None => self.show_popup_geo(
                Rect::new(f32::from(pos.x), f32::from(pos.y), 0.0, 0.0),
                Placement::AtPoint,
                HISTORY_WIDTH,
                None,
                items,
                None,
                window,
                cx,
            ),
        }
    }

    /// Right click on the address field: edit commands on the draft.
    pub(super) fn open_address_menu(&mut self, pos: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        if self.closing {
            return;
        }
        self.close_popup(window, cx, false);
        let (text, sel, can_undo) = self.address.read(cx).edit_state(cx);
        self.address.update(cx, |a, cx| {
            a.set_hold_draft(true, window, cx);
            a.show_raw_text(cx);
        });
        let clip = cx
            .read_from_clipboard()
            .and_then(|c| c.text())
            .map(|t| omnibox::clean_paste(&t))
            .filter(|t| !t.is_empty());
        let has_sel = !sel.is_empty();
        let mut items = vec![
            item("Undo", "Ctrl+Z", can_undo, MAct::Addr(EditOp::Undo)),
            sep(item("Cut", "Ctrl+X", has_sel, MAct::Addr(EditOp::Cut))),
            item("Copy", "Ctrl+C", has_sel, MAct::Addr(EditOp::Copy)),
            item("Paste", "Ctrl+V", clip.is_some(), MAct::Addr(EditOp::Paste)),
        ];
        if let Some(c) = &clip {
            let engine = app::settings(cx).search_engine();
            let label = match omnibox::resolve(c, &engine) {
                _ if veil_core::routes::Route::parse(c).is_some() => "Paste and go",
                Some(omnibox::Resolved::Navigate(_)) => "Paste and go",
                _ => "Paste and search",
            };
            items.push(item(label, "Ctrl+Shift+V", true, MAct::AddrPasteGo(c.clone())));
        }
        items.push(item("Delete", "", has_sel, MAct::Addr(EditOp::Delete)));
        items.push(sep(item("Select all", "Ctrl+A", !text.is_empty() && sel != (0..text.len()), MAct::Addr(EditOp::SelectAll))));
        self.show_popup(pos, items, None, window, cx);
        if let Some(p) = self.popup.as_mut() {
            p.addr_sel = Some(sel);
        }
    }

    /// Height of a menu: rows + padding + border + separators (1 DIP line with 4 DIP margins).
    pub(super) fn menu_height(items: &[MItem]) -> f32 {
        let (row, pad) = overlays::menu_metrics();
        items.len() as f32 * row + 2.0 * (pad + 1.0) + items.iter().filter(|i| i.sep_before).count() as f32 * 9.0
    }

    /// Enter a submenu (or leave it with `None`).
    fn popup_nav(&mut self, into: Option<Vec<MItem>>, cx: &mut Context<Self>) {
        let Some(p) = self.popup.as_mut() else { return };
        match into {
            Some(items) => {
                let cur = std::mem::replace(&mut p.items, items);
                p.back.push(cur);
                p.selected = Some(0);
            }
            None => {
                let Some(prev) = p.back.pop() else { return };
                p.items = prev;
                p.selected = None;
            }
        }
        // The list changed size: the stack places it again around the same anchor.
        let geo = Geometry::Anchored { anchor: p.anchor, size: (p.width, Self::menu_height(&p.items)), pref: p.pref };
        let id = p.overlay;
        self.overlays.set_geometry(id, geo);
        self.sync_popup_rect();
        cx.notify();
    }

    pub(super) fn popup_back(&mut self, cx: &mut Context<Self>) -> bool {
        if self.popup.as_ref().is_some_and(|p| !p.back.is_empty()) {
            self.popup_nav(None, cx);
            return true;
        }
        false
    }

    /// Open a menu at a point (context menus).
    fn show_popup(
        &mut self,
        pos: Point<Pixels>,
        items: Vec<MItem>,
        page: Option<PageCtx>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let anchor = Rect::new(f32::from(pos.x), f32::from(pos.y), 0.0, 0.0);
        self.show_popup_geo(anchor, Placement::AtPoint, POPUP_WIDTH, None, items, page, window, cx);
    }

    /// Open a menu next to `anchor`. The stack opens it (displacing and answering any previous
    /// menu), places and clamps it, and owns its lifecycle; `self.popup` is only its payload.
    #[allow(clippy::too_many_arguments)]
    fn show_popup_geo(
        &mut self,
        anchor: Rect,
        pref: Placement,
        width: f32,
        trigger: Option<(Trigger, Option<Rect>)>,
        items: Vec<MItem>,
        page: Option<PageCtx>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let geo = Geometry::Anchored { anchor, size: (width, Self::menu_height(&items)), pref };
        let mut spec = OpenSpec::new(Kind::Menu { parent: None }, geo);
        if let Some((t, r)) = trigger {
            spec = spec.trigger(t, r);
        }
        // Displaced menus are answered and torn down inside; the new payload goes in afterwards.
        let id = self.open_overlay(Surface::Popup, spec, window, cx);
        self.popup_ghost = None;
        let rect = self.overlays.rect(id).unwrap_or(anchor);
        let focus = cx.focus_handle();
        self.popup = Some(Popup {
            pos: gpui::point(gpui::px(rect.x), gpui::px(rect.y)),
            items,
            selected: None,
            focus: focus.clone(),
            generation: chrome::next_anim_id(),
            page,
            overlay: id,
            addr_sel: None,
            width: rect.w,
            anchor,
            pref,
            back: Vec::new(),
            scroll: gpui::ScrollHandle::new(),
        });
        window.focus(&focus);
        cx.notify();
    }

    /// Close the menu (Escape, outside press, replace, focus loss all end up in the stack's close
    /// path). A page menu's engine callback is resolved exactly once: CEF shows no further context
    /// menu for the view while one is pending (root cause of "right-click works once", UI_AUDIT
    /// U-001). The teardown (`overlays::teardown_surface`) answers it with Dismiss unless a menu
    /// item already answered with its own action.
    pub(super) fn close_popup(&mut self, window: &mut Window, cx: &mut Context<Self>, refocus: bool) {
        tracing::debug!(refocus, "popup close requested");
        self.close_surface(Surface::Popup, refocus, window, cx);
    }

    pub(super) fn answer_page(&self, page: &Option<PageCtx>, action: ContextMenuAction) {
        if let Some(p) = page {
            self.engine.send(EngineCommand::ContextMenuAction { menu: p.menu, action });
        }
    }

    pub(super) fn popup_move(&mut self, delta: isize, cx: &mut Context<Self>) {
        let Some(p) = &self.popup else { return };
        let n = p.items.len() as isize;
        // Nothing highlighted yet: Down starts at the first row, Up at the last.
        let mut i = p.selected.map_or(if delta > 0 { -1 } else { n }, |s| s as isize);
        for _ in 0..n {
            i = (i + delta).rem_euclid(n.max(1));
            if p.items.get(i as usize).is_some_and(|x| x.enabled) {
                break;
            }
        }
        if let Some(p) = &mut self.popup {
            p.selected = p.items.get(i as usize).is_some_and(|x| x.enabled).then_some(i as usize);
            // Separators are children of the list too.
            if let Some(s) = p.selected {
                p.scroll.scroll_to_item(s + p.items[..=s].iter().filter(|x| x.sep_before).count());
            }
        }
        cx.notify();
    }

    /// Pointer over a row: it becomes the single highlight.
    pub(super) fn popup_hover(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(p) = &mut self.popup
            && p.selected != Some(index)
            && p.items.get(index).is_some_and(|x| x.enabled)
        {
            p.selected = Some(index);
            cx.notify();
        }
    }

    pub(super) fn popup_activate(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(it) = self.popup.as_ref().and_then(|p| p.items.get(index).cloned()) else { return };
        if !it.enabled {
            return;
        }
        if matches!(it.act, MAct::Zoom) {
            self.run(Cmd::ZoomReset, window, cx);
            return;
        }
        match it.act {
            MAct::Sub(items) => return self.popup_nav(Some(items), cx),
            MAct::Back => return self.popup_nav(None, cx),
            _ => {}
        }
        // The payload leaves first (this item answers the page menu itself, once); the stack then
        // closes the entry without a second answer.
        let Some(popup) = self.popup.take() else { return };
        self.popup_ghost = Some(popup.ghost());
        let address_cmd = matches!(it.act, MAct::Addr(_) | MAct::AddrPasteGo(_));
        // An address-menu command hands focus back to the field itself (with its old selection).
        self.close_surface(Surface::Popup, !address_cmd, window, cx);
        if address_cmd {
            self.run_address_action(it.act, popup.addr_sel, window, cx);
            cx.notify();
            return;
        }
        let page = popup.page;
        match it.act {
            MAct::Engine(a) => {
                self.answer_page(&page, a);
                if a == ContextMenuAction::Inspect {
                    let point = page.as_ref().map(|p| p.point);
                    self.open_devtools(point, window, cx);
                }
            }
            act => {
                self.answer_page(&page, ContextMenuAction::Dismiss);
                self.run_ui_action(act, window, cx);
            }
        }
    }

    /// Address-bar menu command: the field regains focus with its old selection.
    fn run_address_action(&mut self, act: MAct, sel: Option<std::ops::Range<usize>>, window: &mut Window, cx: &mut Context<Self>) {
        match act {
            MAct::Addr(op) => {
                let sel = sel.unwrap_or(0..0);
                self.address.update(cx, |a, cx| {
                    a.apply_edit(Some(op), sel, window, cx);
                    a.set_hold_draft(false, window, cx);
                });
            }
            MAct::AddrPasteGo(text) => {
                self.address.update(cx, |a, cx| a.set_hold_draft(false, window, cx));
                self.omni_close(cx);
                self.navigate_text(&text, window, cx);
            }
            _ => {}
        }
    }

    fn run_ui_action(&mut self, act: MAct, window: &mut Window, cx: &mut Context<Self>) {
        match act {
            // Web content can never open an internal page.
            MAct::OpenTab(url) | MAct::OpenWindow(url) | MAct::OpenPrivate(url)
                if veil_core::routes::is_internal_url(&url) => {}
            MAct::OpenTab(url) => {
                let cmds = self.model.open(&url, OpenPosition::AfterActive, false).1;
                self.send(cmds);
                self.model_changed(window, cx);
            }
            MAct::OpenWindow(url) => app::open_browser_window(cx, WindowInit::Urls(vec![url])),
            MAct::OpenPrivate(url) => app::open_browser_window(cx, WindowInit::PrivateUrls(vec![url])),
            MAct::CopyText(text, toast) => {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                crate::toast::show(cx, toast, crate::toast::ToastKind::Success, None);
            }
            MAct::SavePage => {
                if let Some(v) = self.active_view() {
                    self.engine.send(EngineCommand::SavePage(v));
                }
            }
            MAct::Open(q) => {
                let engine = cx.global::<AppState>().settings.search_engine();
                if let Some(r) = omnibox::resolve(&q, &engine) {
                    let cmds = self.model.open(r.url(), OpenPosition::AfterActive, true).1;
                    self.send(cmds);
                    self.model_changed(window, cx);
                }
            }
            MAct::Cmd(c) => self.run(c, window, cx),
            MAct::Tab(m, tab) => self.run_menu_item(m, tab, window, cx),
            MAct::Org(o) => self.run_org(o, window, cx),
            MAct::History(view, offset) => self.engine.send(EngineCommand::GoToHistoryOffset { id: view, offset }),
            MAct::Downloads => self.run(Cmd::Downloads, window, cx),
            MAct::PrivacyReceipt => {
                crate::receipt::forget_scope_request(cx);
                self.open_internal(Route::Privacy, false, window, cx)
            }
            MAct::Archive => self.open_internal(Route::Archive, true, window, cx),
            MAct::About => self.open_internal(Route::Settings(SettingsSection::About), true, window, cx),
            MAct::OpenProfile(id) => {
                if let Err(e) = crate::profiles::open(cx, &id) {
                    crate::toast::show(cx, e, crate::toast::ToastKind::Error, None);
                }
            }
            MAct::ManageProfiles => self.run(Cmd::ManageProfiles, window, cx),
            MAct::Engine(_) | MAct::Zoom | MAct::Addr(_) | MAct::AddrPasteGo(_) | MAct::Sub(_) | MAct::Back => {}
        }
    }

    // ---- DevTools (docked) --------------------------------------------------------------------

    pub(super) fn toggle_devtools(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.devtools.is_some() {
            self.close_devtools(cx);
        } else {
            self.open_devtools(None, window, cx);
        }
    }

    pub(super) fn open_devtools(&mut self, inspect: Option<(i32, i32)>, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(view) = self.active_view() else { return };
        if let Some(d) = self.devtools.as_mut() {
            // Already open: re-inspect at the point.
            if d.view == view {
                d.inspect = inspect;
                d.shown = false;
                cx.notify();
                return;
            }
        }
        self.devtools = Some(DevToolsState { view, shown: false, last: PhysicalRect::default(), inspect });
        cx.notify();
    }

    pub(super) fn close_devtools(&mut self, cx: &mut Context<Self>) {
        if let Some(d) = self.devtools.take() {
            self.engine.send(EngineCommand::CloseDevTools(d.view));
            cx.notify();
        }
    }

    /// The panel placeholder was measured (physical client px).
    pub(super) fn devtools_measured(&mut self, rect: PhysicalRect) {
        let Some(d) = self.devtools.as_mut() else { return };
        if rect.width <= 0 || rect.height <= 0 {
            return;
        }
        if !d.shown {
            d.shown = true;
            d.last = rect;
            let inspect = d.inspect.take();
            self.engine.send(EngineCommand::ShowDevToolsDocked {
                id: d.view,
                parent: NativeWindow(self.hwnd),
                bounds: rect,
                inspect,
            });
        } else if d.last != rect {
            d.last = rect;
            self.engine.send(EngineCommand::SetDevToolsBounds { id: d.view, bounds: rect });
        }
    }

    pub(super) fn devtools_width(&self, window: &Window) -> f32 {
        let total = f32::from(window.viewport_size().width);
        let w = if self.devtools_w > 0.0 { self.devtools_w } else { total * 0.4 };
        w.clamp(320.0_f32.min(total * 0.7), (total * 0.7).max(320.0))
    }
}

pub(super) const POPUP_WIDTH: f32 = 264.0;
const HISTORY_WIDTH: f32 = 280.0;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_tracking_params() {
        assert_eq!(clean_link("https://a.com/p?utm_source=x&id=7&fbclid=abc#top"), "https://a.com/p?id=7#top");
        assert_eq!(clean_link("https://a.com/p?utm_medium=x&gclid=1"), "https://a.com/p");
        assert_eq!(clean_link("https://a.com/p?UTM_Campaign=z&q=rust"), "https://a.com/p?q=rust");
        assert_eq!(clean_link("https://a.com/p?msclkid=1&dclid=2&mc_eid=3&igshid=4&yclid=5&_hsenc=6&_hsmkt=7&ref_src=8"), "https://a.com/p");
        assert_eq!(clean_link("https://a.com/p"), "https://a.com/p");
        assert_eq!(clean_link("https://a.com/p?keep=1#frag"), "https://a.com/p?keep=1#frag");
    }

    #[test]
    fn history_lists_are_nearest_first_and_capped() {
        let entries: Vec<veil_engine::HistoryEntry> = (0..30)
            .map(|i| veil_engine::HistoryEntry { title: if i == 3 { String::new() } else { format!("t{i}") }, url: format!("https://e/{i}") })
            .collect();
        let v = ViewId(1);
        let back = history_items(v, &entries, 20, true);
        assert_eq!(back.len(), 15);
        assert_eq!(back[0].label, "t19");
        assert!(matches!(back[0].act, MAct::History(_, -1)));
        assert!(matches!(back[14].act, MAct::History(_, -15)));
        let fwd = history_items(v, &entries, 25, false);
        assert_eq!(fwd.len(), 4);
        assert!(matches!(fwd[0].act, MAct::History(_, 1)));
        assert_eq!(history_items(v, &entries, 0, true).len(), 0);
        assert_eq!(history_items(v, &entries, 29, false).len(), 0);
        let untitled = history_items(v, &entries, 4, true);
        assert_eq!(untitled[0].label, "https://e/3");
    }

    #[test]
    fn url_like_selection() {
        assert!(looks_like_url("https://example.com/x"));
        assert!(looks_like_url("example.com"));
        assert!(looks_like_url("sub.example.co.uk/path?q=1"));
        assert!(!looks_like_url("hello world"));
        assert!(!looks_like_url("example"));
        assert!(!looks_like_url("1.2"));
        assert!(!looks_like_url(""));
    }
}
