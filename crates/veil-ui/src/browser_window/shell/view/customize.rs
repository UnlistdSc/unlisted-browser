//! Customize Interface (D-031): the arranged tools of the toolbar and the sidebar footer, and
//! the visual layout editor of the Renaissance shell.
//!
//! Opened from the main menu or the command bar. While it is open the toolbar's two tool groups
//! and the sidebar footer are outlined and take dragged buttons (a click selects one instead of
//! running it), the sidebar edge persists its width, and a panel over the bottom of the page
//! holds the same arrangement as rows of chips (drag them, or click one for its options), the
//! sidebar and page options and the presets. Every change goes to the settings at once, so the
//! real interface is the preview, in every window. Undo / Redo step through this session's
//! changes, Reset applies the default arrangement, Cancel restores the arrangement the editor
//! opened with, Save (or Escape) keeps the changes. The menu button and the address field are
//! not tools: they are always shown.

use gpui::{
    AnyElement, App, Context, Div, ElementId, Entity, FontWeight, InteractiveElement, IntoElement, KeyDownEvent, MouseButton, ParentElement,
    Pixels, Point, Render, SharedString, Stateful, StatefulInteractiveElement, Styled, Window, canvas, div, prelude::*, px,
};
use veil_core::interface::{Arrangement, Preset, Tool, Zone};
use veil_core::settings::{AutoHide, Layout};
use veil_design::renaissance::metrics as m;

use super::super::focus::Region;
use super::super::motion::Timing;
use super::super::state::{Customize, Section};
use super::super::tokens::Tokens;
use super::primitives::{Glyph, act, element_id, focusable};
use crate::app;
use crate::browser_window::chrome::{Colors, float_frame, physical_rect};
use crate::browser_window::{BrowserWindow, Occluder};
use crate::shortcuts::Cmd;

/// Smallest address field in the single toolbar's second row.
const SINGLE_OMNIBOX_MIN: f32 = 140.0;
/// Widest editor panel.
const PANEL_MAX_W: f32 = 860.0;
/// Sidebar width range the editor offers (the `appearance.sidebar_width` range).
pub(super) const WIDTH_RANGE: (f32, f32) = super::super::CUSTOMIZE_WIDTH;
const WIDTH_STEP: u16 = 8;

/// The icon of a tool.
fn glyph(tool: Tool) -> &'static str {
    match tool {
        Tool::Back => "back",
        Tool::Forward => "forward",
        Tool::Reload => "reload",
        Tool::Home => "home",
        Tool::NewTab => "plus",
        Tool::CommandBar => "search",
        Tool::SiteProtection => "shield",
        Tool::Reader => "reader",
        Tool::SplitView => "layout",
        Tool::Bookmark => "star",
        Tool::Bookmarks => "bookmark",
        Tool::History => "history",
        Tool::Downloads => "download",
        Tool::Settings => "settings",
        Tool::FocusMode => "fullscreen",
        Tool::DevTools => "code",
        Tool::Profile => "user",
    }
}

fn tool_index(tool: Tool) -> u64 {
    Tool::ALL.iter().position(|t| *t == tool).unwrap_or(0) as u64
}

fn zone_key(z: Zone) -> &'static str {
    match z {
        Zone::Start => "start",
        Zone::End => "end",
        Zone::Sidebar => "sidebar",
    }
}

/// Row names in the panel: the single toolbar puts both toolbar groups in the sidebar.
fn zone_label(z: Zone, single: bool) -> &'static str {
    match (z, single) {
        (Zone::Start, true) => "Sidebar, top row",
        (Zone::End, true) => "Beside the address",
        _ => z.label(),
    }
}

/// What may be worth knowing about a tool before placing it.
fn tool_note(tool: Tool) -> Option<&'static str> {
    match tool {
        Tool::Reader => Some("Appears only on pages with an article."),
        Tool::Bookmark | Tool::Bookmarks | Tool::History => Some("Not shown in private windows."),
        Tool::SiteProtection => Some("Opens the site's protection panel; nothing about protection changes."),
        Tool::Profile => Some("Shows which profile this window belongs to and opens the profile menu."),
        _ => None,
    }
}

/// Drag payload of a tool (GPUI drag and drop).
#[derive(Clone, Copy)]
pub(super) struct ToolDrag(Tool);

/// The chip under the pointer while a tool is dragged.
struct ToolGhost {
    tool: Tool,
    t: Tokens,
}

impl Render for ToolGhost {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let t = &self.t;
        div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .h(px(28.0))
            .px(px(8.0))
            .rounded(px(m::RADIUS))
            .bg(t.surface)
            .border_1()
            .border_color(t.accent)
            .text_size(px(t.small()))
            .text_color(t.text)
            .child(crate::assets::icon(glyph(self.tool), 14.0, t.text))
            .child(self.tool.label())
    }
}

fn ghost(t: Tokens) -> impl Fn(&ToolDrag, Point<Pixels>, &mut Window, &mut App) -> Entity<ToolGhost> + 'static {
    move |d, _, _, cx| cx.new(|_| ToolGhost { tool: d.0, t })
}

type Edit = fn(&mut Arrangement);

impl BrowserWindow {
    // ---- the arranged tools -----------------------------------------------------------------

    /// One tool group (`vertical`: the collapsed sidebar's column). While the editor is open
    /// the group is outlined, its buttons select instead of running and take dropped tools.
    pub(super) fn shell_zone(&mut self, zone: Zone, vertical: bool, t: &Tokens, cx: &mut Context<Self>) -> Div {
        let tools: Vec<Tool> = app::settings(cx).interface.zone(zone).to_vec();
        let mut d = div().relative().flex().flex_none().items_center().gap(px(2.0));
        if vertical {
            d = d.flex_col();
        }
        let Some(selected) = self.shell.customize.as_ref().map(|c| c.selected) else {
            let items: Vec<AnyElement> = tools.into_iter().filter_map(|tool| self.shell_tool(tool, t, cx)).collect();
            return d.children(items);
        };
        let accent = t.accent;
        let items: Vec<AnyElement> =
            tools.iter().enumerate().map(|(i, tool)| self.shell_tool_edit(*tool, zone, i, selected == Some(*tool), t, cx)).collect();
        let empty = items.is_empty();
        d.p(px(2.0))
            .rounded(px(m::RADIUS + 2.0))
            .border_1()
            .border_dashed()
            .border_color(accent.opacity(0.8))
            .min_w(px(m::BUTTON + 6.0))
            .min_h(px(m::BUTTON + 6.0))
            .justify_center()
            .children(items)
            .when(empty, |d| d.child(crate::assets::icon("plus", 12.0, accent.opacity(0.8))))
            .on_drop(cx.listener(move |this, d: &ToolDrag, _, cx| this.customize_place(d.0, Some(zone), None, cx)))
            .drag_over::<ToolDrag>(move |s, _, _, _| s.bg(accent.opacity(0.14)))
            .children(self.probe(format!("zone:{}", zone_key(zone))))
    }

    /// Reload, turning into stop while the page loads (cross-fade through the animator).
    fn shell_reload_button(&mut self, t: &Tokens, cx: &mut Context<Self>) -> Stateful<Div> {
        let loading = self.model.active().is_some_and(|tab| tab.loading);
        let has_view = self.active_view().is_some();
        let swap = self.shell_anim.value(("reload-icon", 0), f32::from(loading), f32::from(loading), Timing::HOVER);
        self.shell_button(
            ("reload", 0),
            m::BUTTON,
            has_view,
            if loading { "Stop" } else { "Reload  Ctrl+R" },
            t,
            move |fg| {
                div()
                    .relative()
                    .size(px(veil_design::nero::size::BUTTON_ICON))
                    .child(div().absolute().inset_0().opacity(1.0 - swap).child(crate::assets::icon("reload", veil_design::nero::size::BUTTON_ICON, fg)))
                    .child(div().absolute().inset_0().opacity(swap).child(crate::assets::icon("close", veil_design::nero::size::BUTTON_ICON, fg)))
                    .into_any_element()
            },
            act(cx, move |this, window, cx| this.run(if loading { Cmd::Stop } else { Cmd::Reload }, window, cx)),
            cx,
        )
    }

    /// A tool's working button, `None` when it does not apply here (reader view without an
    /// article; history and bookmarks in a private window).
    fn shell_tool(&mut self, tool: Tool, t: &Tokens, cx: &mut Context<Self>) -> Option<AnyElement> {
        let private = self.is_private();
        let key = ("tool", tool_index(tool));
        let simple = |this: &mut Self, enabled: bool, tip: &'static str, cmd: Cmd, cx: &mut Context<Self>| {
            this.shell_icon_button(key, Glyph::Svg(glyph(tool)), enabled, tip, t, act(cx, move |this, window, cx| this.run(cmd, window, cx)), cx)
        };
        let el = match tool {
            Tool::Back | Tool::Forward => {
                let back = tool == Tool::Back;
                let (b, f) = self.model.active().map(|x| (x.can_go_back, x.can_go_forward)).unwrap_or_default();
                self.shell_nav_button(if back { "back" } else { "forward" }, back, if back { b } else { f }, t, cx)
            }
            Tool::Reload => self.shell_reload_button(t, cx),
            Tool::Home => simple(self, true, "Home  Alt+Home", Cmd::Home, cx),
            Tool::NewTab => simple(self, true, "New tab  Ctrl+T", Cmd::NewTab, cx),
            Tool::CommandBar => simple(self, true, "Command bar  Ctrl+K", Cmd::Palette, cx),
            Tool::SiteProtection => {
                // Only http(s) and veil:// pages have a site panel. Web pages show the Shields
                // state (up / down) and how many requests were blocked (D-033).
                let tab = self.model.active();
                let web = tab.is_some_and(|tab| tab.url.starts_with("https://") || tab.url.starts_with("http://"));
                let has_panel = web || tab.is_some_and(|tab| veil_core::routes::is_internal_url(&tab.url));
                let host = tab.filter(|_| web).and_then(|tab| crate::site_info::host_of(&tab.url));
                let down = host.as_deref().is_some_and(|h| app::settings(cx).shields_down(h));
                let blocked = tab.and_then(|tab| self.tab_ui.get(&tab.id)).map_or(0, |u| u.blocked_requests);
                let (glyph, tip) = match (web, down) {
                    (false, _) => ("shield", "Site protection".to_owned()),
                    (true, true) => ("shield-slash", "Shields are down for this site".to_owned()),
                    (true, false) if blocked == 1 => ("shield-check", "Shields are up \u{b7} 1 request blocked".to_owned()),
                    (true, false) => ("shield-check", format!("Shields are up \u{b7} {blocked} requests blocked")),
                };
                let badge = (web && !down && blocked > 0).then(|| if blocked > 99 { "99+".to_owned() } else { blocked.to_string() });
                let (accent, accent_text) = (t.accent, t.accent_text);
                let action = act(cx, |this, window, cx| {
                    this.site_from_shield = true;
                    this.toggle_site_info(window, cx);
                });
                let anchor = self.shield_anchor.clone();
                self.shell_button(
                    key,
                    m::BUTTON,
                    has_panel,
                    tip,
                    t,
                    move |fg| {
                        div()
                            .relative()
                            .size_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(Glyph::Svg(glyph).element(veil_design::nero::size::BUTTON_ICON, fg))
                            .when_some(badge, |d, b| {
                                d.child(
                                    div()
                                        .absolute()
                                        .top(px(-3.))
                                        .right(px(-5.))
                                        .min_w(px(14.))
                                        .h(px(14.))
                                        .px(px(2.))
                                        .rounded_full()
                                        .bg(accent)
                                        .text_color(accent_text)
                                        .text_size(px(veil_design::type_scale::XS))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .child(b),
                                )
                            })
                            .into_any_element()
                    },
                    action,
                    cx,
                )
                .child(canvas(move |bounds, _, _| anchor.set(Some(bounds)), |_, _, _, _| {}).absolute().top_0().left_0().size_full())
            }
            Tool::Reader => {
                // Offered only when the page has an article (D-030).
                let shown = self.reader_shown();
                if !shown && !self.reader_available() {
                    return None;
                }
                let tip = if shown { "Close reader view  F9" } else { "Reader view  F9" };
                simple(self, true, tip, Cmd::ReaderMode, cx).when(shown, |d| d.bg(t.text.opacity(0.10)))
            }
            Tool::SplitView => {
                let on = self.model.split_shown().is_some();
                let tip = if on { "Close split view  Ctrl+Alt+S" } else { "Split view  Ctrl+Alt+S" };
                let has_tab = self.model.active().is_some();
                simple(self, has_tab, tip, Cmd::SplitView, cx).when(on, |d| d.bg(t.text.opacity(0.10)))
            }
            Tool::Bookmark => {
                let marked = self.bookmark.as_ref().is_some_and(|b| b.1);
                let ok = !private && self.bookmark.is_some();
                let tip = if marked { "Remove bookmark  Ctrl+D" } else { "Bookmark this page  Ctrl+D" };
                let g = if marked { "star-fill" } else { "star" };
                self.shell_icon_button(key, Glyph::Svg(g), ok, tip, t, act(cx, |this, window, cx| this.run(Cmd::Bookmark, window, cx)), cx)
            }
            Tool::Bookmarks if private => return None,
            Tool::Bookmarks => simple(self, true, "Bookmarks  Ctrl+Shift+O", Cmd::OpenBookmarks, cx),
            Tool::History if private => return None,
            Tool::History => simple(self, true, "History  Ctrl+H", Cmd::OpenHistory, cx),
            Tool::Downloads => {
                // Opens the downloads bubble (Ctrl+J still opens the full page).
                let anchor = self.downloads_anchor.clone();
                let (n, f) = crate::downloads::activity(cx, private);
                let unseen = n == 0 && !self.downloads_open && crate::downloads::has_unseen(cx);
                let accent = t.accent;
                self.shell_button(
                    key,
                    m::BUTTON,
                    true,
                    "Downloads",
                    t,
                    move |fg| crate::browser_window::downloads_bubble::glyph(fg, veil_design::nero::size::BUTTON_ICON, n, f, unseen, accent),
                    act(cx, |this, window, cx| this.toggle_downloads(window, cx)),
                    cx,
                )
                .child(canvas(move |bounds, _, _| anchor.set(Some(bounds)), |_, _, _, _| {}).absolute().top_0().left_0().size_full())
            }
            Tool::Settings => simple(self, true, "Settings  Ctrl+,", Cmd::OpenSettings, cx),
            Tool::FocusMode => simple(self, true, "Focus mode  Ctrl+Shift+F", Cmd::ToggleFocusMode, cx),
            Tool::DevTools => {
                let live = self.active_view().is_some();
                simple(self, live, "Developer tools  F12", Cmd::DevTools, cx)
            }
            Tool::Profile => {
                let profile = crate::profiles::current(cx);
                let tip = format!("Profile: {}", profile.name);
                let text = t.small();
                let anchor = self.profile_anchor.clone();
                self.shell_button(
                    key,
                    m::BUTTON,
                    true,
                    tip,
                    t,
                    move |_| crate::profiles::avatar(&profile, 20.0, text).into_any_element(),
                    act(cx, |this, window, cx| this.open_profile_menu(window, cx)),
                    cx,
                )
                .child(canvas(move |bounds, _, _| anchor.set(Some(bounds)), |_, _, _, _| {}).absolute().top_0().left_0().size_full())
            }
        };
        Some(el.children(self.probe(format!("tool:{}", tool.key()))).into_any_element())
    }

    /// A tool while the editor is open: click selects it, drag moves it, a dropped tool takes
    /// its place.
    fn shell_tool_edit(&mut self, tool: Tool, zone: Zone, ix: usize, selected: bool, t: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        let accent = t.accent;
        let hover = t.hover;
        let fg = if selected { t.text } else { t.muted };
        let el = div()
            .id(element_id(("tool-edit", tool_index(tool))))
            .relative()
            .size(px(m::BUTTON))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(m::RADIUS))
            .when(selected, |d| d.bg(accent.opacity(0.20)))
            .when(!selected, |d| d.hover(move |s| s.bg(hover)))
            .tooltip(crate::tooltip::tooltip(format!("{}: drag to move, click for options", tool.label())))
            .child(crate::assets::icon(glyph(tool), m::ICON, fg));
        focusable(el, t, act(cx, move |this, _, cx| this.customize_select(Some(tool), cx)))
            .cursor_grab()
            .on_drag(ToolDrag(tool), ghost(*t))
            .on_drop(cx.listener(move |this, d: &ToolDrag, _, cx| this.customize_place(d.0, Some(zone), Some(ix), cx)))
            .drag_over::<ToolDrag>(move |s, _, _, _| s.bg(accent.opacity(0.30)))
            .children(self.probe(format!("bar:{}", tool.key())))
            .into_any_element()
    }

    /// Narrowest sidebar that holds the single toolbar: the top row (start tools, a drag gap,
    /// the window controls) and the second row (address field, end tools, menu).
    pub(super) fn single_min_width(cx: &App) -> f32 {
        let i = &app::settings(cx).interface;
        let group = |n: usize| n as f32 * m::BUTTON + n.saturating_sub(1) as f32 * 2.0;
        let top = 4.0 + group(i.toolbar_start.len()) + 16.0 + 3.0 * m::CAPTION_W;
        let second = super::sidebar::PAD + SINGLE_OMNIBOX_MIN + 4.0 + group(i.toolbar_end.len() + 1) + 4.0;
        top.max(second)
    }

    /// Test hooks: the bounds of a named element of the editor or the toolbar (a no-op without
    /// the `ui-test-hooks` feature). The element must be `relative`.
    pub(crate) fn probe(&self, name: impl Into<SharedString>) -> Option<AnyElement> {
        #[cfg(feature = "ui-test-hooks")]
        {
            let map = self.shell.probes.clone();
            let name: SharedString = name.into();
            Some(
                canvas(
                    move |b, _, _| {
                        map.borrow_mut().insert(name.clone(), b);
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .into_any_element(),
            )
        }
        #[cfg(not(feature = "ui-test-hooks"))]
        {
            let _ = name;
            None
        }
    }

    // ---- editor state ------------------------------------------------------------------------

    pub(in crate::browser_window) fn customizing(&self) -> bool {
        self.shell.customize.is_some()
    }

    /// Main menu / command bar: opens the editor (or focuses it again).
    pub(in crate::browser_window) fn customize_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        tracing::debug!(open = self.shell.customize.is_some(), "interface editor: open");
        if !super::super::enabled() {
            return;
        }
        if self.shell.customize.is_none() {
            self.shell.focus_mode = false;
            self.compact_hide_now(cx);
            self.set_occluder(Occluder::Reveal, None);
            // The editor shows (and the edge drag sets) the saved width, not this window's own.
            self.sidebar_user_w = None;
            self.sidebar_collapsed = false;
            self.shell.customize =
                Some(Customize { before: Arrangement::of(app::settings(cx)), undo: Vec::new(), redo: Vec::new(), section: Section::Toolbar, selected: None });
        }
        self.shell.customize_opened = Some(std::time::Instant::now());
        self.customize_focus_now(window, cx);
        cx.notify();
    }

    /// The page reported focus. Just after the editor opened that is the late answer to the
    /// closing menu or command bar giving focus back: the panel takes it again. Later it is a
    /// click into the page, which keeps it (the page stays usable while the editor is open).
    pub(in crate::browser_window) fn customize_content_focused(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let echo = self.customizing() && self.shell.customize_opened.is_some_and(|t| t.elapsed() < std::time::Duration::from_millis(600));
        if echo {
            self.customize_focus_now(window, cx);
        }
        echo
    }

    /// Save (`keep`) or Cancel (restores the arrangement the editor opened with).
    pub(in crate::browser_window) fn customize_close(&mut self, keep: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(c) = self.shell.customize.take() else { return };
        tracing::debug!(keep, "interface editor closed");
        if !keep {
            app::update_settings(cx, |s| c.before.apply(s));
            self.sidebar_user_w = None;
        }
        self.set_occluder(Occluder::Customize, None);
        self.focus_user(Region::Content, window, cx);
        cx.notify();
    }

    fn customize_focus_now(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(v) = self.active_view() {
            self.engine.send(veil_engine::EngineCommand::Blur(v));
        }
        crate::platform::focus_window(self.hwnd);
        let h = self.shell.customize_focus.get_or_insert_with(|| cx.focus_handle()).clone();
        window.focus(&h);
    }

    /// Applies one edit to the settings (live in every window) and records it for Undo.
    pub(in crate::browser_window) fn customize_edit(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Arrangement)) {
        let cur = Arrangement::of(app::settings(cx));
        let mut next = cur.clone();
        f(&mut next);
        if next == cur {
            return;
        }
        let after = Arrangement::of(&app::update_settings(cx, |s| next.apply(s)));
        if after == cur {
            return;
        }
        if let Some(c) = self.shell.customize.as_mut() {
            c.undo.push(cur);
            c.redo.clear();
        }
        self.sidebar_user_w = None;
        cx.notify();
    }

    /// Undo (`redo == false`) or Redo.
    fn customize_step(&mut self, redo: bool, cx: &mut Context<Self>) {
        let cur = Arrangement::of(app::settings(cx));
        let Some(c) = self.shell.customize.as_mut() else { return };
        let (from, to) = if redo { (&mut c.redo, &mut c.undo) } else { (&mut c.undo, &mut c.redo) };
        let Some(prev) = from.pop() else { return };
        to.push(cur);
        app::update_settings(cx, |s| prev.apply(s));
        self.sidebar_user_w = None;
        cx.notify();
    }

    fn customize_select(&mut self, tool: Option<Tool>, cx: &mut Context<Self>) {
        if let Some(c) = self.shell.customize.as_mut() {
            c.selected = tool;
            if tool.is_some() {
                c.section = Section::Toolbar;
            }
        }
        cx.notify();
    }

    fn customize_section(&mut self, s: Section, cx: &mut Context<Self>) {
        if let Some(c) = self.shell.customize.as_mut() {
            c.section = s;
        }
        cx.notify();
    }

    /// Moves `tool` to `zone` (`None`: hides it) at `index` (`None`: the end), and selects it.
    fn customize_place(&mut self, tool: Tool, zone: Option<Zone>, index: Option<usize>, cx: &mut Context<Self>) {
        self.customize_edit(cx, |a| a.interface.place(tool, zone, index));
        if let Some(c) = self.shell.customize.as_mut() {
            c.selected = Some(tool);
            c.section = Section::Toolbar;
        }
        cx.notify();
    }

    fn customize_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let k = &ev.keystroke;
        let ctrl = k.modifiers.control && !k.modifiers.alt;
        match k.key.as_str() {
            "z" if ctrl => {
                cx.stop_propagation();
                self.customize_step(k.modifiers.shift, cx);
            }
            "y" if ctrl => {
                cx.stop_propagation();
                self.customize_step(true, cx);
            }
            "enter" if ctrl => {
                cx.stop_propagation();
                self.customize_close(true, window, cx);
            }
            _ => {}
        }
    }

    #[cfg(feature = "ui-test-hooks")]
    pub(in crate::browser_window) fn customize_test_state(&self, window: &Window, cx: &App) -> serde_json::Value {
        let s = app::settings(cx);
        let keys = |v: &[Tool]| v.iter().map(|t| t.key()).collect::<Vec<_>>();
        let rects: serde_json::Map<String, serde_json::Value> = self
            .shell
            .probes
            .borrow()
            .iter()
            .map(|(k, b)| {
                let v = serde_json::json!([f32::from(b.origin.x), f32::from(b.origin.y), f32::from(b.size.width), f32::from(b.size.height)]);
                (k.to_string(), v)
            })
            .collect();
        let c = self.shell.customize.as_ref();
        serde_json::json!({
            "open": c.is_some(),
            "focused": self.shell.customize_focus.as_ref().is_some_and(|h| h.contains_focused(window, cx)),
            "section": c.map(|c| c.section.key()),
            "selected": c.and_then(|c| c.selected).map(Tool::key),
            "undo": c.map_or(0, |c| c.undo.len()),
            "redo": c.map_or(0, |c| c.redo.len()),
            "start": keys(&s.interface.toolbar_start),
            "end": keys(&s.interface.toolbar_end),
            "sidebar": keys(&s.interface.sidebar_tools),
            "hidden": keys(&s.interface.hidden()),
            "layout": format!("{:?}", s.layout),
            "width": s.appearance.sidebar_width,
            "right": s.appearance.sidebar_right,
            "auto_hide": format!("{:?}", s.appearance.auto_hide),
            "compact": s.appearance.compact,
            "radius": s.appearance.page_radius,
            "tab_icons": s.appearance.tab_icons,
            "preset": Preset::matching(&Arrangement::of(s)).map(Preset::label),
            "rects": rects,
        })
    }

    // ---- the panel ---------------------------------------------------------------------------

    /// The editor panel over the bottom of the page area (`left`, `width`: the page area;
    /// `bottom`: distance from the window's bottom edge). `None` while the editor is closed.
    pub(super) fn shell_customize_panel(&mut self, left: f32, width: f32, bottom: f32, c: &Colors, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (section, selected, can_undo, can_redo) = {
            let z = self.shell.customize.as_ref()?;
            (z.section, z.selected, !z.undo.is_empty(), !z.redo.is_empty())
        };
        let t = c.rt;
        let arr = Arrangement::of(app::settings(cx));
        let w = (width - 24.0).min(PANEL_MAX_W).max(320.0_f32.min(width));
        let x = left + ((width - w) / 2.0).max(0.0);
        let focus = self.shell.customize_focus.get_or_insert_with(|| cx.focus_handle()).clone();

        // Header: title, Undo / Redo, Reset, Cancel, Save.
        let title = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .child(div().font_weight(FontWeight::SEMIBOLD).child("Customize interface"))
            .child(
                div()
                    .text_size(px(t.small()))
                    .text_color(t.muted)
                    .child("Changes show at once. Save keeps them; Cancel puts back the layout you started with."),
            );
        let undo = self.cz_icon("cz-undo", "undo", can_undo, "Undo  Ctrl+Z", &t, |this, _, cx| this.customize_step(false, cx), cx);
        let redo = self.cz_icon("cz-redo", "redo", can_redo, "Redo  Ctrl+Y", &t, |this, _, cx| this.customize_step(true, cx), cx);
        let is_default = Preset::matching(&arr) == Some(Preset::Standard);
        let reset = self.cz_pill("cz-reset", "Reset", false, !is_default, &t, |this, _, cx| this.customize_edit(cx, |a| *a = Arrangement::default()), cx);
        let cancel = self.cz_pill("cz-cancel", "Cancel", false, true, &t, |this, window, cx| this.customize_close(false, window, cx), cx);
        let save = self.cz_primary("cz-save", "Save", &t, |this, window, cx| this.customize_close(true, window, cx), cx);
        let header = div()
            .flex()
            .items_center()
            .gap(px(4.0))
            .child(title)
            .child(undo)
            .child(redo)
            .child(div().w(px(1.0)).h(px(16.0)).mx(px(4.0)).bg(t.divider))
            .child(reset)
            .child(cancel)
            .child(save);

        let mut tabs = div().flex().gap(px(2.0)).pb(px(8.0)).border_b_1().border_color(t.divider);
        for s in Section::ALL {
            tabs = tabs.child(self.cz_pill(&format!("tab:{}", s.key()), s.label(), s == section, true, &t, move |this, _, cx| this.customize_section(s, cx), cx));
        }

        let body = match section {
            Section::Toolbar => self.cz_toolbar(&arr, selected, &t, cx),
            Section::Sidebar => self.cz_sidebar(&arr, &t, cx),
            Section::Page => self.cz_page(&arr, &t, cx),
            Section::Presets => self.cz_presets(&arr, &t, cx),
        };

        let weak = cx.entity().downgrade();
        let measure = canvas(
            move |bounds, window, cx| {
                let rect = physical_rect(bounds, window);
                let _ = weak.update(cx, |bw, _| bw.occluder_measured(Occluder::Customize, rect));
            },
            |_, _, _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();
        let panel = float_frame(div().id("customize-panel"), c, veil_design::radius::PANEL)
            .absolute()
            .left(px(x))
            .bottom(px(bottom))
            .w(px(w))
            .flex()
            .flex_col()
            .gap(px(10.0))
            .p(px(14.0))
            .text_size(px(t.body()))
            .text_color(t.text)
            .occlude()
            .track_focus(&focus)
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| this.customize_key(ev, window, cx)))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.customize_focus_now(window, cx)))
            .child(header)
            .child(tabs)
            .child(body)
            .child(measure)
            .children(self.probe("panel"));
        Some(panel.into_any_element())
    }

    /// Toolbar page: one row of chips per group, the tools not shown, and the selected tool's
    /// options.
    fn cz_toolbar(&mut self, arr: &Arrangement, selected: Option<Tool>, t: &Tokens, cx: &mut Context<Self>) -> Div {
        let single = arr.single();
        let mut rows = div().flex().flex_col().gap(px(6.0));
        for z in Zone::ALL {
            rows = rows.child(self.cz_row(Some(z), arr.interface.zone(z).to_vec(), selected, single, t, cx));
        }
        rows = rows.child(self.cz_row(None, arr.interface.hidden(), selected, single, t, cx));
        let footer = match selected {
            Some(tool) => self.cz_tool_options(tool, arr, t, cx),
            None => div().text_size(px(t.small())).text_color(t.muted).child(
                "Drag buttons between the rows, or onto the toolbar and the sidebar footer themselves. Click one for its options. \
                 The address field and the menu are always shown.",
            ),
        };
        rows.child(div().pt(px(6.0)).border_t_1().border_color(t.divider).child(footer))
    }

    fn cz_row(&mut self, zone: Option<Zone>, tools: Vec<Tool>, selected: Option<Tool>, single: bool, t: &Tokens, cx: &mut Context<Self>) -> Div {
        let accent = t.accent;
        let label = zone.map_or("Not shown", |z| zone_label(z, single));
        let key = zone.map_or("hidden", zone_key);
        let empty = tools.is_empty();
        let mut chips = div()
            .relative()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(4.0))
            .min_h(px(36.0))
            .p(px(3.0))
            .rounded(px(m::RADIUS))
            .border_1()
            .border_color(if zone.is_some() { t.divider } else { gpui::transparent_black() })
            .when(zone.is_some(), |d| d.border_dashed())
            .on_drop(cx.listener(move |this, d: &ToolDrag, _, cx| this.customize_place(d.0, zone, None, cx)))
            .drag_over::<ToolDrag>(move |s, _, _, _| s.bg(accent.opacity(0.10)));
        for (i, tool) in tools.into_iter().enumerate() {
            chips = chips.child(self.cz_chip(tool, zone, i, selected == Some(tool), t, cx));
        }
        if zone == Some(Zone::End) {
            // The menu button always ends the toolbar.
            chips = chips.child(
                div()
                    .h(px(28.0))
                    .px(px(8.0))
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(6.0))
                    .rounded(px(m::RADIUS))
                    .text_size(px(t.small()))
                    .text_color(t.muted)
                    .id("cz-menu-fixed")
                    .tooltip(crate::tooltip::tooltip("The menu is always shown"))
                    .child(crate::assets::icon("more", 14.0, t.muted))
                    .child("Menu")
                    .child(crate::assets::icon("lock", 12.0, t.muted)),
            );
        } else if empty {
            let text = if zone.is_some() { "Drop buttons here" } else { "Every button is shown" };
            chips = chips.child(div().px(px(6.0)).text_size(px(t.small())).text_color(t.disabled).child(text));
        }
        chips = chips.children(self.probe(format!("row:{key}")));
        div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(div().w(px(132.0)).flex_none().text_size(px(t.small())).text_color(t.muted).child(label))
            .child(chips)
    }

    fn cz_chip(&mut self, tool: Tool, zone: Option<Zone>, ix: usize, selected: bool, t: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        let accent = t.accent;
        let hover = t.hover;
        let el = div()
            .id(ElementId::Name(format!("chip:{}", tool.key()).into()))
            .relative()
            .h(px(28.0))
            .px(px(8.0))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.0))
            .rounded(px(m::RADIUS))
            .text_size(px(t.small()))
            .text_color(t.text)
            .child(crate::assets::icon(glyph(tool), 14.0, t.text))
            .child(tool.label());
        focusable(el, t, act(cx, move |this, _, cx| this.customize_select(Some(tool), cx)))
            .border_color(if selected { accent } else { t.divider })
            .bg(if selected { accent.opacity(0.14) } else { t.surface })
            .when(!selected, |d| d.hover(move |s| s.bg(hover)))
            .cursor_grab()
            .on_drag(ToolDrag(tool), ghost(*t))
            .on_drop(cx.listener(move |this, d: &ToolDrag, _, cx| this.customize_place(d.0, zone, Some(ix), cx)))
            .drag_over::<ToolDrag>(move |s, _, _, _| s.bg(accent.opacity(0.24)))
            .children(self.probe(format!("chip:{}", tool.key())))
            .into_any_element()
    }

    /// The selected tool: move it within its group, to another group, or hide it.
    fn cz_tool_options(&mut self, tool: Tool, arr: &Arrangement, t: &Tokens, cx: &mut Context<Self>) -> Div {
        let place = arr.interface.find(tool);
        let first = place.is_some_and(|(_, i)| i == 0);
        let last = place.is_some_and(|(z, i)| i + 1 == arr.interface.zone(z).len());
        let earlier = self.cz_pill("opt:earlier", "Move left", false, place.is_some() && !first, t, move |this, _, cx| {
            this.customize_edit(cx, |a| {
                a.interface.shift(tool, false);
            })
        }, cx);
        let later = self.cz_pill("opt:later", "Move right", false, place.is_some() && !last, t, move |this, _, cx| {
            this.customize_edit(cx, |a| {
                a.interface.shift(tool, true);
            })
        }, cx);
        let mut d = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(4.0))
            .child(div().pr(px(6.0)).font_weight(FontWeight::MEDIUM).child(tool.label()))
            .child(earlier)
            .child(later)
            .child(div().w(px(1.0)).h(px(16.0)).mx(px(4.0)).bg(t.divider));
        for z in Zone::ALL {
            let on = place.is_some_and(|(pz, _)| pz == z);
            d = d.child(self.cz_pill(&format!("opt:to-{}", zone_key(z)), zone_label(z, arr.single()), on, true, t, move |this, _, cx| {
                this.customize_place(tool, Some(z), None, cx)
            }, cx));
        }
        d = d.child(self.cz_pill("opt:hide", "Not shown", place.is_none(), true, t, move |this, _, cx| this.customize_place(tool, None, None, cx), cx));
        if let Some(note) = tool_note(tool) {
            d = d.child(div().w_full().text_size(px(t.small())).text_color(t.muted).child(note));
        }
        d
    }

    /// Sidebar page: layout, side, width and when it hides.
    fn cz_sidebar(&mut self, arr: &Arrangement, t: &Tokens, cx: &mut Context<Self>) -> Div {
        let single = arr.single();
        let horizontal = arr.layout == Layout::Horizontal;
        let layout = vec![
            self.cz_set("opt:layout-horizontal", "Tabs on top", horizontal, true, t, |a| a.layout = Layout::Horizontal, cx),
            self.cz_set("opt:layout-toolbar", "Sidebar and toolbar", !single && !horizontal, true, t, |a| a.layout = Layout::Vertical, cx),
            self.cz_set("opt:layout-single", "Toolbar in the sidebar", single, true, t, |a| a.layout = Layout::Single, cx),
        ];
        let side = vec![
            self.cz_set("opt:side-left", "Left", !arr.sidebar_right, true, t, |a| a.sidebar_right = false, cx),
            self.cz_set("opt:side-right", "Right", arr.sidebar_right, true, t, |a| a.sidebar_right = true, cx),
        ];
        let w = arr.sidebar_width;
        let (lo, hi) = (WIDTH_RANGE.0 as u16, WIDTH_RANGE.1 as u16);
        let default_w = Arrangement::default().sidebar_width;
        let width = vec![
            self.cz_set("opt:narrower", "\u{2212}", false, w > lo, t, |a| a.sidebar_width = a.sidebar_width.saturating_sub(WIDTH_STEP), cx),
            div().w(px(64.0)).text_center().text_size(px(t.small())).child(format!("{w} px")).into_any_element(),
            self.cz_set("opt:wider", "+", false, w < hi, t, |a| a.sidebar_width += WIDTH_STEP, cx),
            self.cz_set("opt:width-default", "Default", false, w != default_w, t, |a| a.sidebar_width = Arrangement::default().sidebar_width, cx),
        ];
        let hide = vec![
            self.cz_set("opt:hide-off", "Never", arr.auto_hide == AutoHide::Off, true, t, |a| a.auto_hide = AutoHide::Off, cx),
            self.cz_set("opt:hide-auto", "On small screens", arr.auto_hide == AutoHide::Auto, true, t, |a| a.auto_hide = AutoHide::Auto, cx),
            self.cz_set("opt:hide-sidebar", "Until pointed at", arr.auto_hide == AutoHide::Sidebar, true, t, |a| a.auto_hide = AutoHide::Sidebar, cx),
            self.cz_set("opt:hide-all", "With the toolbar", arr.auto_hide == AutoHide::All, true, t, |a| a.auto_hide = AutoHide::All, cx),
        ];
        div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(cz_option("Layout", layout, None, t))
            .child(cz_option("Side", side, None, t))
            .child(cz_option("Width", width, Some("Or drag the sidebar's edge."), t))
            .child(cz_option("Hide the sidebar", hide, Some("Hiding starts when the editor closes; point at the window edge to bring it back."), t))
    }

    /// Tabs and page: tab rows and the page card.
    fn cz_page(&mut self, arr: &Arrangement, t: &Tokens, cx: &mut Context<Self>) -> Div {
        let icons = vec![
            self.cz_set("opt:icons-on", "Show", arr.tab_icons, true, t, |a| a.tab_icons = true, cx),
            self.cz_set("opt:icons-off", "Hide", !arr.tab_icons, true, t, |a| a.tab_icons = false, cx),
        ];
        let close = vec![
            self.cz_set("opt:close-right", "Right", !arr.tab_close_left, true, t, |a| a.tab_close_left = false, cx),
            self.cz_set("opt:close-left", "Left", arr.tab_close_left, true, t, |a| a.tab_close_left = true, cx),
        ];
        let frame = vec![
            self.cz_set("opt:framed", "Framed", !arr.compact, true, t, |a| a.compact = false, cx),
            self.cz_set("opt:edge", "Edge to edge", arr.compact, true, t, |a| a.compact = true, cx),
        ];
        let framed = !arr.compact;
        let r = arr.page_radius;
        let corners = vec![
            self.cz_set("opt:radius-0", "Square", r == 0, framed, t, |a| a.page_radius = 0, cx),
            self.cz_set("opt:radius-4", "Small", r == 4, framed, t, |a| a.page_radius = 4, cx),
            self.cz_set("opt:radius-8", "Medium", r == 8, framed, t, |a| a.page_radius = 8, cx),
            self.cz_set("opt:radius-12", "Large", r == 12, framed, t, |a| a.page_radius = 12, cx),
        ];
        let outline = vec![
            self.cz_set("opt:outline-off", "Off", !arr.page_border, framed, t, |a| a.page_border = false, cx),
            self.cz_set("opt:outline-on", "On", arr.page_border, framed, t, |a| a.page_border = true, cx),
        ];
        let note = (!framed).then_some("Corners and outline apply to the framed page.");
        div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(cz_option("Site icons in tabs", icons, None, t))
            .child(cz_option("Tab close button", close, None, t))
            .child(cz_option("Page", frame, None, t))
            .child(cz_option("Page corners", corners, note, t))
            .child(cz_option("Page outline", outline, None, t))
    }

    /// Presets: starting points for the whole arrangement.
    fn cz_presets(&mut self, arr: &Arrangement, t: &Tokens, cx: &mut Context<Self>) -> Div {
        let current = Preset::matching(arr);
        let mut cards = div().flex().gap(px(8.0));
        for p in Preset::ALL {
            let on = current == Some(p);
            let hover = t.hover;
            let card = div()
                .id(ElementId::Name(format!("preset:{}", p.label()).into()))
                .relative()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .p(px(10.0))
                .rounded(px(m::RADIUS_LG))
                .child(div().font_weight(FontWeight::MEDIUM).child(p.label()))
                .child(div().text_size(px(t.small())).text_color(t.muted).child(p.description()));
            let card = focusable(card, t, act(cx, move |this, _, cx| this.customize_edit(cx, |a| *a = p.arrangement())))
                .border_color(if on { t.accent } else { t.divider })
                .when(on, |d| d.bg(t.accent.opacity(0.08)))
                .when(!on, |d| d.hover(move |s| s.bg(hover)))
                .children(self.probe(format!("preset:{}", p.label())));
            cards = cards.child(card);
        }
        div().flex().flex_col().gap(px(8.0)).child(cards).child(
            div()
                .text_size(px(t.small()))
                .text_color(t.muted)
                .child("A preset is a starting point: everything stays editable, and Undo takes it back. Presets change the layout only."),
        )
    }

    // ---- panel controls ----------------------------------------------------------------------

    /// A text button; `on`: the current choice.
    #[allow(clippy::too_many_arguments)]
    fn cz_pill(
        &mut self,
        id: &str,
        label: impl Into<SharedString>,
        on: bool,
        enabled: bool,
        t: &Tokens,
        f: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let id: SharedString = SharedString::from(id.to_owned());
        let base = div()
            .id(ElementId::Name(id.clone()))
            .relative()
            .h(px(28.0))
            .px(px(10.0))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .rounded(px(m::RADIUS))
            .border_2()
            .border_color(gpui::transparent_black())
            .text_size(px(t.small()))
            .when(on, |d| d.bg(t.selected).text_color(t.text).font_weight(FontWeight::MEDIUM))
            .when(!on, |d| d.text_color(if enabled { t.text } else { t.disabled }))
            .child(label.into())
            .children(self.probe(id));
        if !enabled {
            return base;
        }
        let hover = t.hover;
        focusable(base, t, act(cx, f)).when(!on, |d| d.hover(move |s| s.bg(hover)))
    }

    /// An option pill that applies `edit` to the arrangement.
    #[allow(clippy::too_many_arguments)]
    fn cz_set(&mut self, id: &str, label: &'static str, on: bool, enabled: bool, t: &Tokens, edit: Edit, cx: &mut Context<Self>) -> AnyElement {
        self.cz_pill(id, label, on, enabled, t, move |this, _, cx| this.customize_edit(cx, edit), cx).into_any_element()
    }

    fn cz_primary(&mut self, id: &str, label: &'static str, t: &Tokens, f: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static, cx: &mut Context<Self>) -> Stateful<Div> {
        let (bg, fg) = (t.accent, t.accent_text);
        // `on`: no hover of its own (GPUI allows one per element).
        self.cz_pill(id, label, true, true, t, f, cx).bg(bg).text_color(fg).font_weight(FontWeight::MEDIUM).hover(move |s| s.bg(bg.opacity(0.88)))
    }

    #[allow(clippy::too_many_arguments)]
    fn cz_icon(
        &mut self,
        id: &'static str,
        icon: &'static str,
        enabled: bool,
        tip: &'static str,
        t: &Tokens,
        f: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        self.shell_icon_button((id, 0), Glyph::Svg(icon), enabled, tip, t, act(cx, f), cx).children(self.probe(id))
    }
}

/// One option row: a label, its choices and an optional note.
fn cz_option(label: &'static str, controls: Vec<AnyElement>, note: Option<&'static str>, t: &Tokens) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(8.0))
        .child(div().w(px(132.0)).flex_none().text_size(px(t.small())).text_color(t.muted).child(label))
        .child(div().flex().flex_wrap().items_center().gap(px(2.0)).children(controls))
        .children(note.map(|n| div().flex_1().min_w_0().text_size(px(t.small())).text_color(t.muted).child(n)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_tool_has_a_registered_icon() {
        for tool in Tool::ALL {
            assert!(crate::assets::is_icon(glyph(tool)), "{tool:?}");
        }
        assert!(crate::assets::is_icon("redo"));
    }

    #[test]
    fn the_single_toolbar_minimum_holds_both_rows() {
        // The default arrangement keeps the previous minimum (navigation, gap, window controls).
        let group = |n: usize| n as f32 * m::BUTTON + n.saturating_sub(1) as f32 * 2.0;
        let top = 4.0 + group(3) + 16.0 + 3.0 * m::CAPTION_W;
        let second = super::super::sidebar::PAD + SINGLE_OMNIBOX_MIN + 4.0 + group(3) + 4.0;
        assert!(second <= top + 0.5, "default end tools fit the old width");
    }
}
