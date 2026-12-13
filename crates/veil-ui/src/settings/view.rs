//! The settings window view: search + categories on the left, content on the right.

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;

use gpui::{
    AnimationExt, AnyElement, App, Context, Div, Entity, EventEmitter, FocusHandle, Focusable, FontWeight,
    InteractiveElement, IntoElement, KeyDownEvent, MouseButton, MouseMoveEvent, MouseUpEvent, ParentElement, Pixels,
    Point, Render, ScrollHandle, SharedString, StatefulInteractiveElement, Styled, Subscription, Window, canvas,
    deferred, div, point, prelude::*, px, transparent_black,
};
use veil_core::settings::{
    ArchiveAfter, AutoHide, FingerprintSetting, Homepage, Layout, NewTabPlacement, PrivacyMode, Settings, Startup,
    TrackersSetting,
};

use super::controls::{
    Act, ButtonKind, Pal, PointerAct, SLIDER_W, button, error_text, heading, interactive, note, radio_row, row, segmented,
    select_menu, select_trigger, slider, stepper, toggle,
};
use super::model::{
    Category, Item, ItemInfo, apply_preset, change_policy, effective, items_in, mode_name, normalize_host,
    policy_changes, protection_status, search, section_title, section_title_ren, shortcut_rows,
    validate_homepage_url,
};
use super::theme_editor::ThemesState;
use crate::app::{self, AppState};
use crate::shortcuts::Cmd;
use crate::text_input::{TextInput, TextInputEvent};
use crate::theme::{ThemeExt, font_family};

/// Below this page width the category rail collapses into a header button (spec A7.2).
const RAIL_COLLAPSE_W: f32 = 760.0;
const MIN_FONT: u8 = 11;
const MAX_FONT: u8 = 18;
const MIN_SIDEBAR: u16 = 200;
const MAX_SIDEBAR: u16 = 420;
/// Category rail Thread slide (spec A7.3).
const THREAD_MS: u64 = 200;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Confirm {
    ClearExceptions,
    ResetAll,
}

/// Emitted when the user moves to another category (a tab-local navigation).
pub(crate) enum SettingsEvent {
    Section(veil_core::routes::SettingsSection),
}

impl EventEmitter<SettingsEvent> for SettingsView {}

pub(crate) struct SettingsView {
    /// Private window: no normal-profile history actions.
    private: bool,
    /// Measured width of the page; 0 until the first layout.
    width: Rc<Cell<f32>>,
    rail_menu: bool,
    focus: FocusHandle,
    scroll: ScrollHandle,
    search: Entity<TextInput>,
    pub(super) query: String,
    category: Category,
    exception_input: Entity<TextInput>,
    exception_error: Option<String>,
    /// Shields > Custom filters: the rule being added and why it was refused.
    filter_input: Entity<TextInput>,
    filter_error: Option<String>,
    sleep_input: Entity<TextInput>,
    sleep_error: Option<String>,
    confirm: Option<Confirm>,
    notice: Option<&'static str>,
    /// What the last preset or protection change did (shown under the preset).
    privacy_notice: Option<String>,
    /// Open select (by id), its keyboard-highlighted option and the option actions.
    select: Option<&'static str>,
    select_hi: usize,
    select_acts: Vec<Act>,
    /// Custom homepage field: shown while "Custom URL" is chosen, even before a valid address is saved.
    home_input: Entity<TextInput>,
    home_error: Option<String>,
    home_custom: bool,
    /// Sidebar width slider: focus, track left edge, and the value being dragged (committed on release).
    slider_focus: FocusHandle,
    slider_left: Rc<Cell<f32>>,
    slider_drag: Option<u16>,
    /// Scroll offset to restore per category (index into `Category::ALL`).
    scroll_memory: HashMap<usize, Point<Pixels>>,
    /// Bumped on every category change: replays the staggered entrance of the group cards.
    page_visit: usize,
    /// The setting a search just opened: lit for a moment so the eye finds it.
    flash: Option<Item>,
    /// The Motion page's detailed controls are unfolded.
    pub(super) motion_advanced: bool,
    /// Window tint picker and page-corner slider (shared with the welcome flow).
    tint: Entity<crate::onboarding::TintPicker>,
    radius: Entity<crate::onboarding::Slider>,
    reveal: Entity<crate::onboarding::Slider>,
    pub(super) themes: ThemesState,
    pub(super) look: super::appearance::AppearanceState,
    pub(super) motion: super::motion_page::MotionState,
    pub(super) profiles: super::profiles_page::ProfilesPage,
    pub(super) account: super::account_page::AccountPage,
    _subscriptions: Vec<Subscription>,
}

pub(super) fn new_input(window: &mut Window, cx: &mut Context<SettingsView>, placeholder: &'static str) -> Entity<TextInput> {
    let input = cx.new(|cx| {
        let mut i = TextInput::new(window, cx);
        i.set_placeholder(placeholder, cx);
        i
    });
    // Make the field reachable with Tab.
    let _ = input.focus_handle(cx).tab_stop(true);
    input
}

/// Applies a settings mutation through the single validated entry point.
pub(super) fn set(f: impl Fn(&mut Settings) + 'static) -> Act {
    Rc::new(move |_window, cx| {
        let before = app::settings(cx).clone();
        app::update_settings(cx, |s| f(s));
        if crate::browser_window::renaissance() && *app::settings(cx) != before {
            remember_undo(cx, before);
        }
    })
}

// ---- undo (redesign PRD phase 4) -------------------------------------------------------------

gpui::actions!(settings_page, [UndoSetting]);

/// Key context of the settings page: Ctrl+Z undoes the last change unless a text field (deeper
/// context, its own Ctrl+Z) has focus.
const PAGE_CONTEXT: &str = "SettingsPage";
/// How long a change can be undone.
const UNDO_FOR: std::time::Duration = std::time::Duration::from_secs(10);

/// The settings before the last change made with a switch or a choice on a settings page.
struct UndoSlot {
    before: Settings,
    at: std::time::Instant,
}

impl gpui::Global for UndoSlot {}

pub(crate) fn bind_keys(cx: &mut App) {
    cx.bind_keys([gpui::KeyBinding::new("ctrl-z", UndoSetting, Some(PAGE_CONTEXT))]);
}

/// Silent: the control itself shows the change (no toast per click); Ctrl+Z on the page undoes it.
fn remember_undo(cx: &mut App, before: Settings) {
    cx.set_global(UndoSlot { before, at: std::time::Instant::now() });
}

/// Restores the settings from before the last change, within [`UNDO_FOR`]. The whole settings
/// are restored, so the window is short on purpose.
fn undo_last(cx: &mut App) -> bool {
    let Some(slot) = cx.try_global::<UndoSlot>() else { return false };
    if slot.at.elapsed() > UNDO_FOR {
        return false;
    }
    let before = slot.before.clone();
    cx.remove_global::<UndoSlot>();
    app::update_settings(cx, move |s| *s = before);
    true
}

thread_local! {
    static REVEAL: std::cell::Cell<Option<Item>> = const { std::cell::Cell::new(None) };
    /// When the reveal started, and since when its offset holds.
    static REVEAL_SINCE: std::cell::Cell<Option<(std::time::Instant, std::time::Instant)>> = const { std::cell::Cell::new(None) };
}

/// The next settings page showing `item` scrolls to it (the shield panel's Filter lists).
pub(crate) fn reveal(item: Item) {
    REVEAL.set(Some(item));
}

/// "1,234".
fn group_thousands(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// A filter list's display name and what it blocks (known bundled lists), from its file name.
fn list_title(file: &str) -> (String, Option<&'static str>) {
    match file.to_ascii_lowercase().as_str() {
        "easylist.txt" => ("EasyList".into(), Some("Ads")),
        "easyprivacy.txt" => ("EasyPrivacy".into(), Some("Trackers")),
        _ => (file.strip_suffix(".txt").unwrap_or(file).to_owned(), None),
    }
}

/// Whether `item` is shown on the page of the active shell (Renaissance or classic) and,
/// for the reveal delay, only while auto-hide is on.
fn item_visible(item: Item, st: &Settings, ren: bool) -> bool {
    if !ren && item.ren_only() {
        return false;
    }
    if item == Item::RevealDelay && st.appearance.auto_hide == AutoHide::Off {
        return false;
    }
    // Nero's accent is the `[nero]` choice (NeroLook); the palette accent is for the other themes.
    let nero = st.theme.eq_ignore_ascii_case("nero");
    if (item == Item::NeroLook && !nero) || (item == Item::Accent && nero) {
        return false;
    }
    // Quiet's density is the look's `[nero] density` row (the theme's own one does not apply).
    if item == Item::Density && nero && ren {
        return false;
    }
    // The shell's typographic new tab page always shows the time.
    !(ren && item == Item::ShowClock && st.new_tab.style == veil_core::settings::NewTabStyle::Home)
}

/// The Motion page's detailed controls, folded under "Advanced" (a search shows them).
fn motion_detail(item: Item) -> bool {
    matches!(item, Item::MotionTuning | Item::MotionFeatures | Item::MotionPreview | Item::MotionIo)
}

/// Items that are a single 52 px row; everything else is a taller block.
fn is_row_item(item: Item) -> bool {
    matches!(
        item,
        Item::NeroLook
            | Item::SidebarSide
            | Item::UiFont
            | Item::Density
            | Item::Startup
            | Item::Homepage
            | Item::HomeButton
            | Item::FontSize
            | Item::ReduceMotion
            | Item::MotionAdvanced
            | Item::SidebarWidth
            | Item::LayoutMode
            | Item::PageRadius
            | Item::CompactPage
            | Item::CompactMode
            | Item::RevealDelay
            | Item::Welcome
            | Item::TabPlacement
            | Item::LastTab
            | Item::ConfirmBulk
            | Item::MiddleClick
            | Item::TabSleep
            | Item::TabArchive
            | Item::ShowClock
            | Item::NewTabStyle
            | Item::NewTabBackground
            | Item::PageBorder
            | Item::TabRows
            | Item::CustomizeInterface
            | Item::SearchSuggestions
            | Item::TranslateOffer
            | Item::TranslateEngine
            | Item::TranslateTarget
            | Item::PrivacyStatus
            | Item::PrivacyReceipt
            | Item::PrivacyPermissions
            | Item::ClearData
            | Item::SandboxStatus
    )
}

/// One setting inside a group card: inset 16 px, a hairline above every row but the first.
fn flat(p: &Pal, item: Item, first: bool, child: AnyElement) -> Div {
    if p.ren.is_some() {
        // Nero: rows sit on the page itself, split by a thin line (no boxes).
        let d = div().flex().flex_col().when(!first, |d| d.border_t_1().border_color(p.border)).child(child);
        // Quiet's window tint and classic themes are rows that unfold their editor under them.
        let row = is_row_item(item) || (matches!(item, Item::Theme | Item::FrameTint) && p.ren.is_some_and(|r| r.nero));
        return if row { d } else { d.pt(px(14.)).pb(px(16.)) };
    }
    let d = div().mx(px(16.)).flex().flex_col().when(!first, |d| d.border_t_1().border_color(p.border.opacity(0.7))).child(child);
    if is_row_item(item) { d } else { d.pt(px(14.)).pb(px(16.)) }
}

/// Group card (System Settings style): raised surface, hairline border, rows inset.
fn card(p: &Pal, rows: Vec<Div>) -> Div {
    if p.ren.is_some() {
        // A section is a run of rows between two thin lines: no fill, no frame.
        return div().flex().flex_col().border_t_1().border_b_1().border_color(p.border).children(rows);
    }
    let mut c = div()
        .flex()
        .flex_col()
        .py(px(2.))
        .rounded(px(p.r_dialog))
        .border_1()
        .border_color(p.border)
        .bg(p.elevated)
        .children(rows);
    c.style().box_shadow = Some(super::fx::shadow(1, p));
    c
}

/// Group header above a card: 13 px semibold, secondary.
fn group_title(text: &str, p: &Pal) -> Div {
    if p.ren.is_some_and(|r| r.nero) {
        // Quiet: a sentence-case header in the muted ink.
        return div().px(px(2.)).pb(px(8.)).child(crate::theme::section_label(text, p.text2));
    }
    if p.ren.is_some() {
        return div()
            .pb(px(10.))
            .text_size(px(15.))
            .line_height(px(22.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(p.text)
            .child(SharedString::from(text.to_owned()));
    }
    div()
        .px(px(4.))
        .pb(px(8.))
        .text_size(px(13.))
        .line_height(px(18.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(p.text2)
        .child(SharedString::from(text.to_owned()))
}

/// The site's chapter counter (`.chapter`, "01 / 04 · Your file"): Geist Mono 12, the number in
/// the accent, the total faint, a 22 px hairline, the label muted.
pub(crate) fn chapter(n: usize, of: usize, label: &str, p: &Pal) -> Div {
    div()
        .mb(px(14.))
        .flex()
        .items_center()
        .gap(px(8.))
        .font_family(veil_design::nero::typography::MONO_FONT)
        .text_size(px(12.))
        .line_height(px(14.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(p.text3)
        .child(div().text_color(p.accent).child(format!("{n:02}")))
        .child(format!("/ {of:02}"))
        .child(
            div()
                .ml(px(6.))
                .flex()
                .items_center()
                .gap(px(10.))
                .text_color(p.text2)
                .child(div().w(px(22.)).h(px(1.)).bg(p.text.opacity(0.15)))
                .child(SharedString::from(label.to_owned())),
        )
}

fn group(p: &Pal, title: &str, children: impl IntoIterator<Item = impl IntoElement>) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(4.))
        .child(heading(SharedString::from(title.to_owned()), p))
        .child(div().flex().flex_col().gap(px(2.)).children(children))
}

impl SettingsView {
    pub fn new(
        private: bool,
        section: veil_core::routes::SettingsSection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = new_input(window, cx, "Search settings");
        search.update(cx, |i, cx| i.set_chrome_height(if crate::browser_window::renaissance_enabled() { 32.0 } else { 34.0 }, cx));
        let exception_input = new_input(window, cx, "example.com");
        let filter_input = new_input(window, cx, "||ads.example.com^   or   example.com##.banner");
        let sleep_input = new_input(window, cx, "example.com");
        let home_input = new_input(window, cx, "https://example.com");
        let saved_home = app::settings(cx).general.homepage_url.clone();
        home_input.update(cx, |i, cx| i.set_text(&saved_home, cx));

        let (look, look_subs) = super::appearance::AppearanceState::new(window, cx);
        let mut subscriptions = look_subs;
        let (profiles, profile_subs) = super::profiles_page::ProfilesPage::new(window, cx);
        subscriptions.extend(profile_subs);
        let (account, account_subs) = super::account_page::AccountPage::new(window, cx);
        subscriptions.extend(account_subs);
        subscriptions.extend([
            cx.subscribe_in(&home_input, window, |this, _, ev: &TextInputEvent, _, cx| match ev {
                TextInputEvent::Submitted(_) => this.commit_home(cx),
                TextInputEvent::Changed(t) => {
                    this.home_error = match validate_homepage_url(t) {
                        Err(e) if !t.trim().is_empty() => Some(e.to_owned()),
                        _ => None,
                    };
                    cx.notify();
                }
                TextInputEvent::Cancelled => this.restore_home(cx),
                _ => {}
            }),
            cx.subscribe_in(&search, window, |this, _, ev: &TextInputEvent, window, cx| match ev {
                TextInputEvent::Changed(t) => {
                    this.query = t.clone();
                    this.confirm = None;
                    cx.notify();
                }
                TextInputEvent::Cancelled => this.clear_search(window, cx),
                TextInputEvent::Submitted(_) => this.open_first_result(window, cx),
                _ => {}
            }),
            cx.subscribe_in(&sleep_input, window, |this, _, ev: &TextInputEvent, _, cx| match ev {
                TextInputEvent::Submitted(_) => this.add_sleep_exception(cx),
                TextInputEvent::Changed(_) => {
                    this.sleep_error = None;
                    cx.notify();
                }
                _ => {}
            }),
            cx.subscribe_in(&exception_input, window, |this, _, ev: &TextInputEvent, _, cx| match ev {
                TextInputEvent::Submitted(_) => this.add_exception(cx),
                TextInputEvent::Changed(_) => {
                    this.exception_error = None;
                    cx.notify();
                }
                _ => {}
            }),
            cx.subscribe_in(&filter_input, window, |this, _, ev: &TextInputEvent, _, cx| match ev {
                TextInputEvent::Submitted(_) => this.add_filter(cx),
                TextInputEvent::Changed(_) => {
                    this.filter_error = None;
                    cx.notify();
                }
                _ => {}
            }),
        ]);

        let focus = cx.focus_handle();
        Self {
            private,
            width: Rc::new(Cell::new(0.0)),
            rail_menu: false,
            focus,
            scroll: ScrollHandle::new(),
            search,
            query: String::new(),
            category: Category::from_section(section),
            exception_input,
            exception_error: None,
            filter_input,
            filter_error: None,
            sleep_input,
            sleep_error: None,
            confirm: None,
            select: None,
            select_hi: 0,
            select_acts: Vec::new(),
            home_input,
            home_error: None,
            home_custom: false,
            slider_focus: cx.focus_handle().tab_stop(true),
            slider_left: Rc::new(Cell::new(0.0)),
            slider_drag: None,
            scroll_memory: HashMap::new(),
            page_visit: 0,
            flash: None,
            motion_advanced: false,
            tint: cx.new(|cx| crate::onboarding::TintPicker::new(true, cx)),
            radius: cx.new(|cx| {
                crate::onboarding::Slider::new(
                    "page-radius",
                    (0, 12, 1),
                    160.0,
                    " px",
                    Rc::new(|cx: &gpui::App| i32::from(app::settings(cx).appearance.page_radius)),
                    Rc::new(|v, cx| {
                        app::update_settings(cx, |s| s.appearance.page_radius = v.clamp(0, 12) as u8);
                    }),
                    cx,
                )
            }),
            reveal: cx.new(|cx| {
                crate::onboarding::Slider::new(
                    "reveal-delay",
                    (0, 1000, 20),
                    160.0,
                    " ms",
                    Rc::new(|cx: &gpui::App| i32::from(app::settings(cx).appearance.reveal_delay_ms)),
                    Rc::new(|v, cx| {
                        app::update_settings(cx, |s| s.appearance.reveal_delay_ms = v.clamp(0, 1000) as u16);
                    }),
                    cx,
                )
            }),
            themes: ThemesState::new(cx),
            look,
            motion: super::motion_page::MotionState::new(),
            profiles,
            account,
            notice: None,
            privacy_notice: None,
            _subscriptions: subscriptions,
        }
    }

    // ---- helpers -----------------------------------------------------------

    /// Wraps a view mutation as an activation callback.
    /// The Profiles page (or a search, which may list its items) is on screen.
    pub(super) fn showing_profiles(&self) -> bool {
        self.category == Category::Profiles || !self.query.is_empty()
    }

    pub(super) fn act(cx: &Context<Self>, f: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static) -> Act {
        let this = cx.entity().downgrade();
        Rc::new(move |window, app| {
            this.update(app, |s, cx| f(s, window, cx)).ok();
        })
    }

    fn clear_search(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.query.clear();
        self.search.update(cx, |i, cx| i.set_text("", cx));
        cx.notify();
    }

    /// Goes to the page of a search result, scrolls to the setting and lights it for a moment.
    fn open_result(&mut self, item: Item, cat: Category, window: &mut Window, cx: &mut Context<Self>) {
        self.select_category(cat, window, cx);
        reveal(item);
        self.flash = Some(item);
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(std::time::Duration::from_millis(2200)).await;
            this.update(cx, |s, cx| {
                s.flash = None;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Enter in the search field: the first match.
    fn open_first_result(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let st = app::settings(cx).clone();
        let ren = crate::browser_window::renaissance_enabled();
        let first = search(&self.query).into_iter().find_map(|(c, v)| v.into_iter().find(|i| item_visible(i.item, &st, ren)).map(|i| (c, i.item)));
        if let Some((cat, item)) = first {
            self.open_result(item, cat, window, cx);
        }
    }

    /// User-initiated category change: also a tab-local history entry.
    pub(super) fn select_category(&mut self, c: Category, window: &mut Window, cx: &mut Context<Self>) {
        let changed = self.category != c;
        self.show_category(c, window, cx);
        if changed {
            cx.emit(SettingsEvent::Section(c.section()));
        }
    }

    fn category_index(c: Category) -> usize {
        Category::ALL.iter().position(|&x| x == c).unwrap_or(0)
    }

    fn show_category(&mut self, c: Category, window: &mut Window, cx: &mut Context<Self>) {
        // Remember where the page we leave was scrolled; a page seen before is restored,
        // a new one starts at the top.
        if self.query.trim().is_empty() {
            self.scroll_memory.insert(Self::category_index(self.category), self.scroll.offset());
        }
        if self.category != c {
            self.page_visit += 1;
        }
        self.category = c;
        self.confirm = None;
        self.notice = None;
        self.privacy_notice = None;
        self.rail_menu = false;
        self.select = None;
        self.clear_search(window, cx);
        let at = self.scroll_memory.get(&Self::category_index(c)).copied().unwrap_or_else(|| point(px(0.), px(0.)));
        self.scroll.set_offset(at);
        cx.notify();
    }

    /// Enter in the custom homepage field: validate, then save through the settings path.
    fn commit_home(&mut self, cx: &mut Context<Self>) {
        let text = self.home_input.read(cx).text().to_owned();
        match validate_homepage_url(&text) {
            Ok(url) => {
                let want = url.clone();
                app::update_settings(cx, |s| {
                    s.general.homepage = Homepage::Custom;
                    s.general.homepage_url = want;
                });
                let g = &app::settings(cx).general;
                if g.homepage == Homepage::Custom && g.homepage_url == url {
                    self.home_error = None;
                    self.home_custom = false;
                } else {
                    self.home_error = Some("That address was not accepted.".into());
                }
            }
            Err(e) => self.home_error = Some(e.into()),
        }
        cx.notify();
    }

    /// Escape in the custom homepage field: back to the saved address.
    fn restore_home(&mut self, cx: &mut Context<Self>) {
        let g = app::settings(cx).general.clone();
        self.home_input.update(cx, |i, cx| i.set_text(&g.homepage_url, cx));
        self.home_error = None;
        if g.homepage != Homepage::Custom {
            self.home_custom = false;
        }
        cx.notify();
    }

    fn slider_value(&self, x: f32) -> u16 {
        let span = SLIDER_W - 2.0 - 14.0;
        let frac = ((x - self.slider_left.get() - 7.0) / span).clamp(0.0, 1.0);
        (f32::from(MIN_SIDEBAR) + frac * f32::from(MAX_SIDEBAR - MIN_SIDEBAR)).round() as u16
    }

    fn commit_sidebar_width(&mut self, w: u16, cx: &mut Context<Self>) {
        app::update_settings(cx, |s| s.appearance.sidebar_width = w);
        cx.notify();
    }

    /// Route-driven change (Back / Forward, singleton activation): no history entry.
    pub(crate) fn set_section(
        &mut self,
        section: veil_core::routes::SettingsSection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let c = Category::from_section(section);
        if c != self.category {
            self.show_category(c, window, cx);
        }
    }

    /// Ctrl+F on the Settings page: focus (and select) the settings search.
    pub(crate) fn focus_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search.update(cx, |i, cx| {
            i.focus(window);
            i.select_all_text(cx);
        });
    }


    // ---- actions with validation --------------------------------------------

    fn add_sleep_exception(&mut self, cx: &mut Context<Self>) {
        let text = self.sleep_input.read(cx).text().to_owned();
        let existing = app::settings(cx).tabs.sleep_exceptions.clone();
        match normalize_host(&text, &existing) {
            Ok(host) => {
                let h = host.clone();
                app::update_settings(cx, |s| s.tabs.sleep_exceptions.push(h));
                if app::settings(cx).tabs.sleep_exceptions.contains(&host) {
                    self.sleep_input.update(cx, |i, cx| i.set_text("", cx));
                    self.sleep_error = None;
                } else {
                    self.sleep_error = Some("That site was not accepted.".into());
                }
            }
            Err(e) => self.sleep_error = Some(e.into()),
        }
        cx.notify();
    }

    fn add_exception(&mut self, cx: &mut Context<Self>) {
        let text = self.exception_input.read(cx).text().to_owned();
        let existing = app::settings(cx).privacy.blocking_exceptions.clone();
        match normalize_host(&text, &existing) {
            Ok(host) => {
                let h = host.clone();
                app::update_settings(cx, |s| s.privacy.blocking_exceptions.push(h));
                if app::settings(cx).privacy.blocking_exceptions.contains(&host) {
                    self.exception_input.update(cx, |i, cx| i.set_text("", cx));
                    self.exception_error = None;
                } else {
                    self.exception_error = Some("That site was not accepted.".into());
                }
            }
            Err(e) => self.exception_error = Some(e.into()),
        }
        cx.notify();
    }

    /// Shields > Custom filters: adds the typed rule.
    fn add_filter(&mut self, cx: &mut Context<Self>) {
        let text = self.filter_input.read(cx).text().trim().to_owned();
        match veil_core::settings::clean_filters(std::slice::from_ref(&text)).pop() {
            None if text.is_empty() => self.filter_error = Some("Type a filter rule.".into()),
            None => self.filter_error = Some("That is a comment or too long to be a rule.".into()),
            Some(rule) if app::settings(cx).privacy.shields.custom_filters.contains(&rule) => {
                self.filter_error = Some("That rule is already in the list.".into());
            }
            Some(rule) => {
                let r = rule.clone();
                app::update_settings(cx, move |s| s.privacy.shields.custom_filters.push(r));
                if app::settings(cx).privacy.shields.custom_filters.contains(&rule) {
                    self.filter_input.update(cx, |i, cx| i.set_text("", cx));
                    self.filter_error = None;
                } else {
                    self.filter_error = Some("The list is full.".into());
                }
            }
        }
        cx.notify();
    }

    /// Applies a preset in one settings update and reports which policies it changed.
    fn set_preset(&mut self, mode: PrivacyMode, cx: &mut Context<Self>) {
        let old = effective(&app::settings(cx).privacy);
        app::update_settings(cx, |s| apply_preset(&mut s.privacy, mode));
        let now = app::settings(cx).privacy.clone();
        let changes = policy_changes(old, effective(&now));
        self.privacy_notice = Some(if changes.is_empty() {
            format!("{} applied. No protections changed.", mode_name(now.mode))
        } else {
            format!("{} applied. Changed: {}.", mode_name(now.mode), changes.join(", "))
        });
        cx.notify();
    }

    /// Changes one protection; the preset becomes Custom.
    fn set_policy(&mut self, f: impl FnOnce(&mut super::model::Policies), cx: &mut Context<Self>) {
        let old = effective(&app::settings(cx).privacy);
        app::update_settings(cx, |s| change_policy(&mut s.privacy, f));
        let now = app::settings(cx).privacy.clone();
        let changes = policy_changes(old, effective(&now));
        self.privacy_notice = Some(format!("Preset is now {}. Changed: {}.", mode_name(now.mode), changes.join(", ")));
        cx.notify();
    }

    fn reset_exceptions(&mut self, cx: &mut Context<Self>) {
        app::update_settings(cx, |s| s.privacy.blocking_exceptions.clear());
        self.confirm = None;
        self.exception_error = None;
        cx.notify();
    }

    fn reset_all(&mut self, cx: &mut Context<Self>) {
        // Resetting must not bring the first-run welcome back (D-020).
        app::update_settings(cx, |s| *s = Settings { onboarding_version: s.onboarding_version, ..Settings::default() });
        for input in [&self.exception_input, &self.sleep_input, &self.filter_input] {
            input.update(cx, |i, cx| i.set_text("", cx));
        }
        self.exception_error = None;
        self.filter_error = None;
        self.home_error = None;
        self.home_custom = false;
        self.home_input.update(cx, |i, cx| i.set_text("", cx));
        self.confirm = None;
        self.notice = Some("All settings were reset to their defaults.");
        cx.notify();
    }

    fn on_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let m = ev.keystroke.modifiers;
        if self.select.is_some() {
            let n = self.select_acts.len().max(1);
            match ev.keystroke.key.as_str() {
                "down" => self.select_hi = (self.select_hi + 1) % n,
                "up" => self.select_hi = (self.select_hi + n - 1) % n,
                "home" => self.select_hi = 0,
                "end" => self.select_hi = n - 1,
                "enter" | "space" => {
                    if let Some(act) = self.select_acts.get(self.select_hi).cloned() {
                        window.defer(cx, move |window, app| act(window, app));
                    }
                    self.select = None;
                }
                "escape" => self.select = None,
                "tab" => {
                    self.select = None;
                    cx.notify();
                    return;
                }
                _ => return,
            }
            cx.notify();
            cx.stop_propagation();
            return;
        }
        if self.slider_focus.is_focused(window) {
            let w = app::settings(cx).appearance.sidebar_width;
            let step = if m.shift { 20 } else { 4 };
            let next = match ev.keystroke.key.as_str() {
                "left" | "down" => Some(w.saturating_sub(step).max(MIN_SIDEBAR)),
                "right" | "up" => Some((w + step).min(MAX_SIDEBAR)),
                "home" => Some(MIN_SIDEBAR),
                "end" => Some(MAX_SIDEBAR),
                _ => None,
            };
            if let Some(v) = next {
                self.commit_sidebar_width(v, cx);
                cx.stop_propagation();
                return;
            }
        }
        match ev.keystroke.key.as_str() {
            "f" if m.control && !m.alt && !m.shift => {
                self.focus_search(window, cx);
                cx.stop_propagation();
            }
            "escape" if self.rail_menu => {
                self.rail_menu = false;
                cx.notify();
                cx.stop_propagation();
            }
            "tab" if !m.control && !m.alt => {
                if m.shift {
                    window.focus_prev();
                } else {
                    window.focus_next();
                }
                cx.stop_propagation();
            }
            "escape" if self.themes.editor_open() => {
                self.close_theme_editor(cx);
                cx.stop_propagation();
            }
            "escape" if self.confirm.is_some() => {
                self.confirm = None;
                cx.notify();
                cx.stop_propagation();
            }
            "escape" if !self.query.is_empty() => {
                self.clear_search(window, cx);
                cx.stop_propagation();
            }
            _ => {}
        }
    }

    // ---- rendering: chrome ---------------------------------------------------

    fn compact(&self) -> bool {
        let w = self.width.get();
        w > 0.0 && w < RAIL_COLLAPSE_W
    }

    /// Header (56): title left, search right; the category button replaces the title
    /// when the rail is collapsed.
    fn header(&self, p: &Pal, cx: &mut Context<Self>) -> Div {
        let left = if self.compact() {
            let open = self.rail_menu;
            let el = div()
                .id("category-button")
                .h(px(34.))
                .px(px(10.))
                .gap(px(8.))
                .flex()
                .items_center()
                .rounded(px(p.r_btn))
                .border_1()
                .border_color(p.border)
                .bg(if open { p.st.hover } else { p.elevated })
                .text_color(p.text)
                .font_weight(FontWeight::SEMIBOLD)
                .child(self.category.label())
                .child(crate::assets::icon("down", 12., p.text3));
            interactive(
                el,
                true,
                p,
                Self::act(cx, |this, _, cx| {
                    this.rail_menu = !this.rail_menu;
                    cx.notify();
                }),
            )
            .into_any_element()
        } else {
            div()
                .text_size(px(15.))
                .line_height(px(22.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(p.text)
                .child("Settings")
                .into_any_element()
        };
        div()
            .h(px(56.))
            .w_full()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(12.))
            .px(px(20.))
            .border_b_1()
            .border_color(p.border)
            .child(left)
            .child(div().flex_1())
            .child(div().w(px(280.)).min_w(px(120.)).flex_shrink().child(self.search.clone()))
    }

    /// Category rows. In the collapsed header menu (`menu`) there is no Thread.
    fn rail_rows(&self, p: &Pal, menu: bool, cx: &mut Context<Self>) -> Div {
        let ren = p.ren.is_some();
        let row_h: f32 = if ren { 34.0 } else { 36.0 };
        let pitch: f32 = row_h + 2.0;
        let plain = ren || menu;
        let searching = !self.query.trim().is_empty();
        let cfg = crate::motion::config(cx);
        let selected_ix = Category::ALL.iter().position(|&c| c == self.category).unwrap_or(0);
        let rows = Category::ALL.iter().enumerate().map(|(i, &cat)| {
            let selected = !searching && cat == self.category;
            let (hover, sel) = (p.st.hover, p.st.selected);
            let el = div()
                .id((if menu { "category-menu" } else { "category" }, i))
                .h(px(row_h))
                .px(px(10.))
                .gap(px(10.))
                .flex()
                .items_center()
                .rounded(px(p.r_btn))
                .border_1()
                .border_color(transparent_black())
                .text_color(if selected { p.text } else { p.text2 })
                // The selected fill is the gliding pill below (only the collapsed menu, which has
                // no pill, fills the row itself).
                .when(selected, move |d| d.font_weight(FontWeight::MEDIUM).when(plain, move |d| d.bg(sel)))
                .when(!selected, move |d| d.hover(move |s| s.bg(hover)))
                .child(
                    div()
                        .w(px(16.))
                        .flex_none()
                        .child(crate::assets::icon(cat.icon(), 16., if selected && !ren { p.accent } else if selected { p.text } else { p.text3 })),
                )
                .child(if ren { cat.nav_label() } else { cat.label() });
            interactive(el, true, p, Self::act(cx, move |this, window, cx| this.select_category(cat, window, cx)))
        });
        // The Thread: an accent bar that slides to the selected category.
        let dur = if cfg.features.thread && !cfg.duration(veil_motion::Category::Tab).is_zero() {
            std::time::Duration::from_millis(THREAD_MS)
        } else {
            std::time::Duration::ZERO
        };
        let top = move |i: f32| i * pitch + (row_h - 16.0) / 2.0;
        // Selection pill: glides with the Thread, behind the rows.
        let pill_top = move |i: f32| i * pitch;
        let pill = div().absolute().left(px(0.)).right(px(0.)).h(px(row_h)).rounded(px(p.r_btn)).bg(p.st.selected);
        let pill = match super::controls::transition("settings-pill", selected_ix as u32, dur) {
            Some((generation, from)) => {
                let (from, to) = (from as f32, selected_ix as f32);
                pill.top(px(pill_top(from)))
                    .with_animation(
                        ("settings-pill-anim", generation as usize),
                        super::controls::anim_for(veil_motion::Category::Tab, dur),
                        move |d, t| d.top(px(pill_top(from + (to - from) * t))),
                    )
                    .into_any_element()
            }
            None => pill.top(px(pill_top(selected_ix as f32))).into_any_element(),
        };
        // Nero: the site's capsule, 3 px with its glow, inside the selected row's left edge.
        let bar_w = 2.;
        let glow_on = ren && crate::app::settings(cx).nero.glow;
        let bar_glow = p.accent.opacity(if glow_on { veil_design::nero::BAR_GLOW_ALPHA } else { 0. });
        let glow = vec![gpui::BoxShadow { color: bar_glow, offset: gpui::point(px(0.), px(0.)), blur_radius: px(veil_design::nero::BAR_GLOW_BLUR), spread_radius: px(0.) }];
        let bar = div().absolute().left(px(0.)).w(px(bar_w)).h(px(16.)).rounded_full().bg(p.accent).shadow(glow);
        let bar = match super::controls::transition("settings-thread", selected_ix as u32, dur) {
            Some((generation, from)) => {
                let (from, to) = (from as f32, selected_ix as f32);
                bar.top(px(top(from)))
                    .with_animation(
                        ("settings-thread-anim", generation as usize),
                        super::controls::anim_for(veil_motion::Category::Tab, dur),
                        move |d, t| d.top(px(top(from + (to - from) * t))),
                    )
                    .into_any_element()
            }
            None => bar.top(px(top(selected_ix as f32))).into_any_element(),
        };
        div().relative().flex().flex_col().gap(px(2.)).when(!searching && !plain, |d| d.child(pill)).children(rows).when(!searching && !menu, |d| d.child(bar))
    }

    /// The category rail (208 wide, padding 12).
    fn rail(&self, p: &Pal, cx: &mut Context<Self>) -> Div {
        if p.ren.is_some() {
            return div()
                .w(px(232.))
                .h_full()
                .flex_none()
                .flex()
                .flex_col()
                .gap(px(8.))
                .p(px(12.))
                .bg(p.sidebar)
                .child(self.search.clone())
                .child(self.rail_rows(p, false, cx));
        }
        div()
            .w(px(208.))
            .h_full()
            .flex_none()
            .p(px(12.))
            .bg(p.sidebar)
            .child(self.rail_rows(p, false, cx))
    }

    fn content(&mut self, st: &Settings, p: &Pal, cx: &mut Context<Self>) -> AnyElement {
        super::controls::set_highlight(&self.query);
        let ren = p.ren.is_some();
        let quiet = p.ren.is_some_and(|r| r.nero);
        let pad = if self.compact() { 20.0 } else { 32.0 };
        let mut col = div().flex().flex_col().p(px(pad)).pb(px(160.)).w_full().max_w(px(if ren { 840. } else { 920. }));
        if self.query.trim().is_empty() {
            col = col.child(
                div()
                    .mb(px(if self.private { 8. } else if ren { 24. } else { 28. }))
                    .flex()
                    .flex_col()
                    .when(ren && !quiet, |d| d.child(chapter(Category::ALL.iter().position(|&c| c == self.category).unwrap_or(0) + 1, Category::ALL.len(), "settings", p)))
                    .child(
                        div()
                            .font_family(if quiet { veil_design::nero::typography::UI_FONT } else { crate::theme::TITLE_FONT })
                            .text_size(px(if quiet { veil_design::nero::typography::SETTINGS_TITLE } else if ren { 36. } else { 28. }))
                            .line_height(px(if quiet { 32. } else if ren { 40. } else { 34. }))
                            // Quiet: weight 500, tight line (GPUI has no negative letter spacing).
                            .font_weight(if quiet { FontWeight::MEDIUM } else { FontWeight::SEMIBOLD })
                            .text_color(p.text)
                            .child(if ren { self.category.nav_label() } else { self.category.label() }),
                    )
                    .child(div().mt(px(4.)).text_size(px(13.)).line_height(px(18.)).text_color(p.text3).child(self.category.subtitle())),
            );
            if self.private {
                col = col.child(
                    div().mb(px(16.)).child(note(
                        "Private window: these settings are shared with your profile. Nothing you browse here is saved.",
                        p,
                    )),
                );
            }
            // Consecutive items between section titles form one card.
            let mut groups: Vec<(Option<&'static str>, Vec<Div>)> = Vec::new();
            let advanced = self.motion_advanced;
            let mut items: Vec<_> = items_in(self.category).into_iter().filter(|i| item_visible(i.item, st, ren) && (advanced || !motion_detail(i.item))).collect();
            if quiet {
                // Quiet: the look first; the window tint, the palette editor and the classic theme
                // gallery (folded) last.
                items.sort_by_key(|i| match i.item {
                    Item::FrameTint => 1,
                    Item::ThemeAdvanced => 2,
                    Item::Theme => 3,
                    _ => 0,
                });
            }
            for info in items {
                let title = if ren { section_title_ren(info.item, quiet) } else { section_title(info.item) };
                if title.is_some() || groups.is_empty() {
                    groups.push((title, Vec::new()));
                }
                let mut el = self.render_item(info, st, p, cx);
                if self.flash == Some(info.item) {
                    el = div().rounded(px(p.r_btn)).bg(p.accent.opacity(0.14)).child(el).into_any_element();
                }
                if REVEAL.get() == Some(info.item) {
                    // Scrolls the page so the item is at the top (one frame later).
                    let scroll = self.scroll.clone();
                    el = div().relative().child(el).child(
                        canvas(
                            move |b, window, _| {
                                // Kept up while the page settles (opening it restores the
                                // category's own offset, the layout grows): until the offset has
                                // held on a laid-out page for 600 ms, at most 5 s.
                                let now = std::time::Instant::now();
                                let (start, since) = REVEAL_SINCE.get().unwrap_or((now, now));
                                let y = b.origin.y - scroll.bounds().origin.y - scroll.offset().y;
                                let max = scroll.max_offset().height;
                                let target = -(y - px(16.)).max(px(0.)).min(max);
                                let holds = (scroll.offset().y - target).abs() < px(1.) && max > px(0.);
                                // The 600 ms count from the last frame where it did not hold.
                                let since = if holds { since } else { now };
                                REVEAL_SINCE.set(Some((start, since)));
                                if holds && since.elapsed().as_millis() >= 600 || start.elapsed().as_secs() >= 5 {
                                    REVEAL.set(None);
                                    REVEAL_SINCE.set(None);
                                } else {
                                    if !holds {
                                        scroll.set_offset(gpui::point(px(0.), target));
                                    }
                                    // A refresh during this frame is dropped: ask for the next one.
                                    window.on_next_frame(|w, _| w.refresh());
                                }
                            },
                            |_, _, _, _| {},
                        )
                        // Pinned to the item's top-left: an absolute child without insets sits at its
                        // static position, below the item, and the page scrolled past it.
                        .absolute()
                        .top(px(0.))
                        .left(px(0.))
                        .size_full(),
                    )
                    .into_any_element();
                }
                let g = groups.last_mut().expect("pushed above");
                let first = g.1.is_empty();
                g.1.push(flat(p, info.item, first, el));
            }
            let cfg = crate::motion::config(cx);
            let visit = self.page_visit;
            for (gi, (title, rows)) in groups.into_iter().enumerate() {
                let block = div()
                    .mt(px(if gi == 0 { 0. } else if ren { 24. } else { 28. }))
                    .flex()
                    .flex_col()
                    .when_some(title, |d, t| d.child(group_title(t, p)))
                    .child(card(p, rows));
                // Renaissance: the page swaps in one piece. A staggered per-group entrance read as
                // the page opening twice on every category change.
                col = if ren {
                    col.child(block)
                } else {
                    col.child(super::fx::enter(block, ("settings-group", visit * 64 + gi), gi + 1, 8., veil_motion::Category::Menu, &cfg))
                };
            }
        } else {
            let groups: Vec<_> = search(&self.query)
                .into_iter()
                .map(|(c, v)| (c, v.into_iter().filter(|i| item_visible(i.item, st, ren)).collect::<Vec<_>>()))
                .filter(|(_, v)| !v.is_empty())
                .collect();
            if groups.is_empty() {
                let clear = Self::act(cx, |this, window, cx| this.clear_search(window, cx));
                col = col.child(
                    div()
                        .flex()
                        .flex_col()
                        .items_start()
                        .gap(px(12.))
                        .child(div().text_size(px(13.)).line_height(px(20.)).text_color(p.text2).child(SharedString::from(
                            format!("No settings match \u{2018}{}\u{2019}", self.query.trim()),
                        )))
                        .child(button("clear-search", "Clear search", ButtonKind::Normal, true, p, clear)),
                );
            }
            for (gi, (cat, infos)) in groups.into_iter().enumerate() {
                let infos_first = infos[0].item;
                let rows: Vec<Div> = infos
                    .into_iter()
                    .enumerate()
                    .map(|(ii, info)| {
                        let el = self.render_item(info, st, p, cx);
                        flat(p, info.item, ii == 0, el)
                    })
                    .collect();
                let first = infos_first;
                let open = Self::act(cx, move |this, window, cx| this.open_result(first, cat, window, cx));
                let head = div()
                    .flex()
                    .items_start()
                    .justify_between()
                    .child(group_title(cat.label(), p))
                    .child(button(("open-result", gi), "Open page", ButtonKind::Normal, true, p, open));
                col = col.child(div().mt(px(if gi == 0 { 0. } else if ren { 24. } else { 28. })).flex().flex_col().child(head).child(card(p, rows)));
            }
        }
        // Renaissance: the page swaps in one piece, no fade or rise (a second motion on top of
        // the swap read as the page opening twice).
        if ren {
            return col.into_any_element();
        }
        // Cross-fade and a small rise when the category changes.
        let cfg = crate::motion::config(cx);
        let dur = cfg.duration(veil_motion::Category::Menu);
        let page = if self.query.trim().is_empty() { Category::ALL.iter().position(|&c| c == self.category).unwrap_or(0) as u32 } else { 99 };
        match super::controls::transition("settings-page", page, dur) {
            Some((generation, _)) => {
                let travel = cfg.travel(4.0);
                col.with_animation(
                    ("settings-page-anim", generation as usize),
                    super::controls::anim_for(veil_motion::Category::Menu, dur),
                    move |d, t| d.opacity(t).mt(px(travel * (1.0 - t))),
                )
                .into_any_element()
            }
            None => col.into_any_element(),
        }
    }

    fn render_item(&mut self, info: &ItemInfo, st: &Settings, p: &Pal, cx: &mut Context<Self>) -> AnyElement {
        match info.item {
            Item::Startup => self.item_startup(st, p, cx),
            Item::Homepage => self.item_homepage(st, p, cx),
            Item::HomeButton => row(
                p,
                "Show Home button",
                Some("Adds a Home button to the toolbar."),
                toggle("home-button", st.general.show_home_button, true, p, set(|s| s.general.show_home_button = !s.general.show_home_button)),
            )
            .into_any_element(),
            Item::SidebarWidth if p.ren.is_some() => row(p, "Sidebar width", None, self.look.sidebar.clone()).into_any_element(),
            Item::SidebarWidth => self.item_sidebar_width(st, p, cx),
            Item::Accent => self.item_accent(st, p, cx),
            Item::NeroLook => self.item_nero_look(st, p, cx),
            Item::SidebarSide => self.item_sidebar_side(st, p),
            Item::UiFont => self.item_ui_font(p, cx),
            Item::Density => self.item_density(p, cx),
            Item::ThemeAdvanced => self.item_advanced(st, p, cx),
            Item::TabPlacement => {
                let cur = st.tabs.new_tab_placement;
                let opts = vec![
                    ("After the active tab".to_owned(), cur == NewTabPlacement::AfterActive, set(|s| s.tabs.new_tab_placement = NewTabPlacement::AfterActive)),
                    ("At the end".to_owned(), cur == NewTabPlacement::End, set(|s| s.tabs.new_tab_placement = NewTabPlacement::End)),
                ];
                self.select_row("tab-placement", "New tab placement", Some("Where Ctrl+T and the + button insert a tab."), opts, p, cx)
            }
            Item::LastTab => {
                let close = st.tabs.last_tab_closes_window;
                let opts = vec![
                    ("Open a new tab".to_owned(), !close, set(|s| s.tabs.last_tab_closes_window = false)),
                    ("Close the window".to_owned(), close, set(|s| s.tabs.last_tab_closes_window = true)),
                ];
                self.select_row("last-tab", "When the last tab closes", None, opts, p, cx)
            }
            Item::ConfirmBulk => row(
                p,
                "Confirm closing several tabs",
                Some("Ask before \u{201c}Close other tabs\u{201d} and \u{201c}Close tabs to the right\u{201d}."),
                toggle("confirm-bulk", st.tabs.confirm_bulk_close, true, p, set(|s| s.tabs.confirm_bulk_close = !s.tabs.confirm_bulk_close)),
            )
            .into_any_element(),
            Item::MiddleClick => row(
                p,
                "Middle click closes a tab",
                None,
                toggle("middle-click", st.tabs.middle_click_closes, true, p, set(|s| s.tabs.middle_click_closes = !s.tabs.middle_click_closes)),
            )
            .into_any_element(),
            Item::Spaces => Self::item_spaces(st, p, cx),
            Item::TabSleep => {
                let cur = st.tabs.sleep_after_min;
                let opts = [(0u16, "Never"), (5, "5 minutes"), (15, "15 minutes"), (30, "30 minutes"), (60, "1 hour"), (120, "2 hours"), (240, "4 hours")]
                    .into_iter()
                    .map(|(m, l)| (l.to_owned(), cur == m, set(move |s| s.tabs.sleep_after_min = m)))
                    .collect();
                let desc = format!(
                    "Sleeping tabs free memory and reload when you return to them. Tabs playing sound, using your camera or microphone, or holding text you typed stay awake. When memory runs low, tabs sleep after {} minutes.",
                    crate::organise::PRESSURE_SLEEP_MIN
                );
                self.select_row("tab-sleep", "Put inactive tabs to sleep after", Some(&desc), opts, p, cx)
            }
            Item::SleepExceptions => self.item_sleep_exceptions(st, p, cx),
            Item::TabArchive => {
                let cur = st.tabs.archive_after;
                let opts = [
                    (ArchiveAfter::Hours12, "12 hours"),
                    (ArchiveAfter::Hours24, "24 hours"),
                    (ArchiveAfter::Days7, "7 days"),
                    (ArchiveAfter::Days30, "30 days"),
                    (ArchiveAfter::Never, "Never"),
                ]
                .into_iter()
                .map(|(a, l)| (l.to_owned(), cur == a, set(move |s| s.tabs.archive_after = a)))
                .collect();
                self.select_row("tab-archive", "Archive unused tabs after", Some("Pinned tabs are never archived. Restore tabs from the Archive."), opts, p, cx)
            }
            Item::Theme => self.item_theme(st, p, cx),
            Item::ReduceMotion => row(
                p,
                "Reduce motion",
                Some("Turns off interface animation."),
                toggle("reduce-motion", st.appearance.reduce_motion, true, p, set(|s| s.appearance.reduce_motion = !s.appearance.reduce_motion)),
            )
            .into_any_element(),
            Item::FontSize if p.ren.is_some() => row(p, "Text size", None, self.look.text_size.clone()).into_any_element(),
            Item::FontSize => {
                let n = st.appearance.ui_font_size;
                row(
                    p,
                    "Interface text size",
                    None,
                    stepper(
                        "font-size",
                        &format!("{n} px"),
                        n > MIN_FONT,
                        n < MAX_FONT,
                        p,
                        set(|s| s.appearance.ui_font_size = s.appearance.ui_font_size.saturating_sub(1).max(MIN_FONT)),
                        set(|s| s.appearance.ui_font_size = (s.appearance.ui_font_size + 1).min(MAX_FONT)),
                    ),
                )
                .into_any_element()
            }
            Item::LayoutMode => self.item_layout(st, p, cx),
            Item::FrameTint if p.ren.is_some() => self.item_colour(st, p, cx),
            Item::FrameTint => div()
                .flex()
                .flex_col()
                .gap(px(12.))
                .child(div().text_size(px(13.)).font_weight(FontWeight::MEDIUM).text_color(p.text).child("Window colour"))
                .child(div().text_size(px(12.)).text_color(p.text3).child("Tints the frame around the page: sidebar, top band and gutters."))
                .child(self.tint.clone())
                .into_any_element(),
            Item::PageRadius => row(p, "Page corners", Some("Corner radius of the page card."), self.radius.clone()).into_any_element(),
            Item::CompactPage => row(
                p,
                "Compact page",
                Some("Removes the gutters around the page card."),
                toggle("compact-page", st.appearance.compact, true, p, set(|s| s.appearance.compact = !s.appearance.compact)),
            )
            .into_any_element(),
            Item::CompactMode => self.item_compact_mode(st, p, cx),
            Item::RevealDelay => row(
                p,
                "Reveal delay",
                Some("How long the pointer rests on the window edge before hidden parts slide in."),
                self.reveal.clone(),
            )
            .into_any_element(),
            Item::Updates => Self::item_updates(st, p, cx),
            Item::Welcome => row(
                p,
                "Welcome",
                Some("Run the first-run setup again: theme, colour, search engine, import."),
                button("show-welcome", "Show welcome again", ButtonKind::Normal, true, p, Rc::new(|_, cx| cx.defer(crate::onboarding::open))),
            )
            .into_any_element(),
            Item::DefaultEngine => self.item_default_engine(st, p),
            Item::SearchSuggestions => self.item_search_suggestions(st, p),
            Item::TranslateOffer => row(
                p,
                "Offer to translate pages",
                Some("Show the translate button in the address bar when a page is in another language."),
                toggle("translate-offer", st.translate.offer, true, p, set(|s| s.translate.offer = !s.translate.offer)),
            )
            .into_any_element(),
            Item::TranslateEngine => {
                use veil_core::settings::TranslateEngine;
                let cur = st.translate.engine;
                let opts = vec![
                    ("On this computer".to_owned(), cur == TranslateEngine::Local, set(|s| s.translate.engine = TranslateEngine::Local)),
                    ("Google Translate".to_owned(), cur == TranslateEngine::Google, set(|s| s.translate.engine = TranslateEngine::Google)),
                ];
                let desc = match cur {
                    TranslateEngine::Local => "Pages are translated by Unlisted itself; their text never leaves this computer. Each language pair needs a pack, downloaded once when you first translate it.",
                    TranslateEngine::Google => "Pages open through Google's translation servers: Google receives their address and content.",
                };
                self.select_row("translate-engine", "Translate with", Some(desc), opts, p, cx)
            }
            Item::TranslateTarget => {
                let cur = st.translate.target.clone();
                let system = crate::translate::system_language();
                let system_label = match &system {
                    Some(code) => format!("Windows ({})", veil_translate::name(code)),
                    None => "Windows (English)".to_owned(),
                };
                let mut opts = vec![(system_label, cur.is_empty(), set(|s| s.translate.target.clear()))];
                for code in veil_translate::target_languages() {
                    let c = code.to_owned();
                    opts.push((veil_translate::name(code).to_owned(), cur == code, set(move |s| s.translate.target = c.clone())));
                }
                self.select_row("translate-target", "Translate into", None, opts, p, cx)
            }
            Item::TranslatePacks => Self::item_translate_packs(p, cx),
            Item::TranslateNever => Self::item_translate_never(st, p),
            Item::PrivacyStatus => self.item_privacy_status(st, p),
            Item::PrivacyMode => self.item_privacy_mode(st, p, cx),
            Item::PrivacyPolicies => self.item_privacy_policies(st, p, cx),
            Item::Exceptions => self.item_exceptions(st, p, cx),
            Item::ShieldSites => Self::item_shield_sites(st, p),
            Item::ForgetSites => Self::item_forget_sites(st, p),
            Item::FilterLists => Self::item_filter_lists(st, p, cx),
            Item::CustomFilters => self.item_custom_filters(st, p, cx),
            Item::PrivacyReceipt => Self::item_privacy_receipt(p),
            Item::PrivacyPermissions => Self::item_site_permissions_link(p, "open-permissions-privacy"),
            Item::SecurityHttps => self.item_security_https(st, p, cx),
            Item::SandboxStatus => Self::item_sandbox(p),
            Item::ProtectedContent => Self::item_protected_content(st, p, cx),
            Item::ClearData => Self::item_clear_data(p),
            Item::CustomizeInterface => Self::link_row(
                p,
                "open-customize",
                "Customize interface",
                "Arrange the toolbar and sidebar buttons, the sidebar and the page, with a live preview.",
                "Customize\u{2026}",
                Rc::new(|_, cx| app::run_in_active_window(cx, crate::shortcuts::Cmd::CustomizeInterface)),
            ),
            Item::ShowClock => row(
                p,
                "Show clock",
                Some("Shows the time on the new tab page."),
                toggle("show-clock", st.new_tab.show_clock, true, p, set(|s| s.new_tab.show_clock = !s.new_tab.show_clock)),
            )
            .into_any_element(),
            Item::MotionPreset | Item::MotionAdvanced | Item::MotionTuning | Item::MotionFeatures | Item::MotionPreview | Item::MotionIo => {
                self.render_motion_item(info.item, st, p, cx)
            }
            Item::Signature => Self::item_signature(st, p),
            Item::TabRows => Self::item_tab_rows(st, p),
            Item::PageBorder => row(
                p,
                "Page border",
                Some(if st.appearance.compact { "Needs the gutters: turn off Compact page." } else { "A thin line around the page." }),
                toggle("page-border", st.appearance.page_border, !st.appearance.compact, p, set(|s| s.appearance.page_border = !s.appearance.page_border)),
            )
            .into_any_element(),
            Item::NewTabStyle => self.item_new_tab_style(st, p, cx),
            Item::NewTabBackground => self.item_new_tab_background(st, p, cx),
            Item::ProfileList => self.item_profile_list(p, cx),
            Item::AccountPage => self.item_account(p, cx),
            Item::ProfileNew => self.item_profile_new(p, cx),
            Item::ShortcutTable => Self::item_shortcuts(p),
            Item::AboutInfo => self.item_about(p, cx),
            Item::ResetAll => self.item_reset(p, cx),
        }
    }

    // ---- rendering: items ------------------------------------------------------

    /// A row with a select control. Options commit immediately; the menu opens below the
    /// trigger, trailing-aligned, and is driven by Up/Down/Enter/Escape while open.
    pub(super) fn select_row(
        &mut self,
        id: &'static str,
        label: &str,
        desc: Option<&str>,
        options: Vec<(String, bool, Act)>,
        p: &Pal,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let open = self.select == Some(id);
        let cur = options.iter().position(|o| o.1).unwrap_or(0);
        let value = options.get(cur).map(|o| o.0.clone()).unwrap_or_default();
        let wrapped: Vec<(String, bool, Act)> = options
            .into_iter()
            .map(|(l, sel, act)| {
                // Close the menu first; the settings write runs outside the view update so the
                // settings hooks can touch this view.
                let weak = cx.entity().downgrade();
                let a: Act = Rc::new(move |window, app| {
                    weak.update(app, |this, cx| {
                        this.select = None;
                        cx.notify();
                    })
                    .ok();
                    act(window, app);
                });
                (l, sel, a)
            })
            .collect();
        let toggle_act = Self::act(cx, move |this, _, cx| {
            if this.select == Some(id) {
                this.select = None;
            } else {
                this.select = Some(id);
                this.select_hi = cur;
            }
            cx.notify();
        });
        let mut control = div().relative().flex_none().child(select_trigger(id, &value, open, p, toggle_act));
        if open {
            self.select_acts = wrapped.iter().map(|o| o.2.clone()).collect();
            let hi = self.select_hi.min(wrapped.len().saturating_sub(1));
            let menu = deferred(select_menu(&wrapped, hi, p)).with_priority(10);
            control = control
                .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                    this.select = None;
                    cx.notify();
                }))
                .child(menu);
        }
        row(p, label, desc, control).into_any_element()
    }

    fn item_startup(&mut self, st: &Settings, p: &Pal, cx: &mut Context<Self>) -> AnyElement {
        let opts = vec![
            ("Restore previous session".to_owned(), st.startup == Startup::RestoreSession, set(|s| s.startup = Startup::RestoreSession)),
            ("Open a new tab".to_owned(), st.startup == Startup::NewTab, set(|s| s.startup = Startup::NewTab)),
        ];
        self.select_row("startup", "On startup", None, opts, p, cx)
    }

    fn item_homepage(&mut self, st: &Settings, p: &Pal, cx: &mut Context<Self>) -> AnyElement {
        let hp = st.general.homepage;
        let custom = hp == Homepage::Custom || self.home_custom;
        let weak = cx.entity().downgrade();
        let leave = |h: Homepage| -> Act {
            let weak = weak.clone();
            Rc::new(move |_, app| {
                weak.update(app, |this, cx| {
                    this.home_custom = false;
                    this.home_error = None;
                    cx.notify();
                })
                .ok();
                app::update_settings(app, |s| s.general.homepage = h);
            })
        };
        let choose_custom: Act = {
            let weak = weak.clone();
            Rc::new(move |window, app| {
                let text = weak
                    .update(app, |this, cx| {
                        this.home_custom = true;
                        this.home_input.read(cx).focus(window);
                        cx.notify();
                        this.home_input.read(cx).text().to_owned()
                    })
                    .unwrap_or_default();
                if let Ok(url) = validate_homepage_url(&text) {
                    app::update_settings(app, |s| {
                        s.general.homepage = Homepage::Custom;
                        s.general.homepage_url = url;
                    });
                }
            })
        };
        let opts = vec![
            ("New tab".to_owned(), !custom && hp == Homepage::NewTab, leave(Homepage::NewTab)),
            ("Blank page".to_owned(), !custom && hp == Homepage::Blank, leave(Homepage::Blank)),
            ("Custom URL".to_owned(), custom, choose_custom),
        ];
        let select = self.select_row("homepage", "Homepage", Some("Where the Home button goes."), opts, p, cx);
        let mut col = div().flex().flex_col().child(select);
        if custom {
            let field = div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .w(px(320.))
                .child(self.home_input.clone())
                .when_some(self.home_error.clone(), |d, e| d.child(error_text(e, p)));
            col = col.child(div().border_t_1().border_color(p.border).child(row(p, "Custom URL", None, field)));
        }
        col.into_any_element()
    }

    fn item_sidebar_width(&mut self, st: &Settings, p: &Pal, cx: &mut Context<Self>) -> AnyElement {
        let w = self.slider_drag.unwrap_or(st.appearance.sidebar_width);
        let frac = f32::from(w.saturating_sub(MIN_SIDEBAR)) / f32::from(MAX_SIDEBAR - MIN_SIDEBAR);
        let this = cx.entity().downgrade();
        let on_down: PointerAct = Rc::new(move |x, _window, app| {
            this.update(app, |s, cx| {
                s.slider_drag = Some(s.slider_value(x));
                cx.notify();
            })
            .ok();
        });
        let control = div()
            .flex()
            .items_center()
            .gap(px(12.))
            .child(slider("sidebar-width", &self.slider_focus, self.slider_left.clone(), frac, p, on_down))
            .child(
                super::controls::tnum(
                    div()
                        .w(px(48.))
                        .flex_none()
                        .flex()
                        .justify_end()
                        .text_color(p.text2)
                        .child(SharedString::from(format!("{w} px"))),
                ),
            );
        row(p, "Sidebar width", Some("Width of the vertical tab sidebar."), control).into_any_element()
    }

    fn item_layout(&mut self, st: &Settings, p: &Pal, cx: &mut Context<Self>) -> AnyElement {
        if p.ren.is_some() {
            // The Renaissance shell has one family of layouts (tabs in the sidebar); the choice is
            // where the address bar and the navigation buttons live (PRD redesign, phase 3).
            // "Page only" is auto-hide of everything: the page fills the window and the sidebar and
            // toolbar slide in from the edges (PRD phase 4: Classic / Single toolbar / Page only).
            let page_only = st.appearance.auto_hide == AutoHide::All;
            let single = st.layout == Layout::Single && !page_only;
            let horizontal = st.layout == Layout::Horizontal && !page_only;
            let opts = vec![
                ("Horizontal tabs".to_owned(), horizontal, set(|s| {
                    s.layout = Layout::Horizontal;
                    if s.appearance.auto_hide == AutoHide::All {
                        s.appearance.auto_hide = AutoHide::Auto;
                    }
                })),
                ("Sidebar and toolbar".to_owned(), !single && !horizontal && !page_only, set(|s| {
                    s.layout = Layout::Vertical;
                    if s.appearance.auto_hide == AutoHide::All {
                        s.appearance.auto_hide = AutoHide::Auto;
                    }
                })),
                ("Single toolbar".to_owned(), single, set(|s| {
                    s.layout = Layout::Single;
                    if s.appearance.auto_hide == AutoHide::All {
                        s.appearance.auto_hide = AutoHide::Auto;
                    }
                })),
                ("Page only".to_owned(), page_only, set(|s| s.appearance.auto_hide = AutoHide::All)),
            ];
            return self.select_row(
                "layout",
                "Layout",
                Some("Horizontal tabs put the tabs in a strip above the address bar, as most browsers do. Single toolbar puts the address bar and the buttons at the top of the sidebar. Page only hides everything until the pointer rests on the window edge."),
                opts,
                p,
                cx,
            );
        }
        let cur = st.layout.classic();
        let opts = vec![
            ("Vertical sidebar".to_owned(), cur == Layout::Vertical, set(|s| s.layout = Layout::Vertical)),
            ("Horizontal tabs".to_owned(), cur == Layout::Horizontal, set(|s| s.layout = Layout::Horizontal)),
            ("Zen".to_owned(), cur == Layout::Zen, set(|s| s.layout = Layout::Zen)),
        ];
        self.select_row("layout", "Tab layout", Some("Where tabs are shown."), opts, p, cx)
    }

    /// Details (redesign PRD phase 4): one switch per signature touch.
    fn item_signature(st: &Settings, p: &Pal) -> AnyElement {
        type Field = fn(&mut veil_core::settings::Signature) -> &mut bool;
        let sig = st.appearance.signature;
        let carta = st.theme == "carta";
        let rows: [(&'static str, &'static str, &'static str, bool, bool, Field); 6] = [
            ("sig-ink", "Loading line on the page edge", "Shows loading as a thin line along the top of the page.", sig.ink, true, |s| &mut s.ink),
            ("sig-monograms", "Coloured monograms", "Sites without an icon get a coloured initial instead of a grey one.", sig.monograms, true, |s| &mut s.monograms),
            ("sig-quiet", "Minimal list selection", "Hover and selection show a thin bar instead of a filled row.", sig.quiet_lists, true, |s| &mut s.quiet_lists),
            ("sig-receipt", "Blocked list in the shield", "The shield panel lists what was blocked on the site.", sig.receipt, true, |s| &mut s.receipt),
            ("sig-turn", "Space transition", "Switching spaces slides the new colours in.", sig.page_turn, true, |s| &mut s.page_turn),
            ("sig-paper", "Paper texture", if carta { "A paper grain on the frame." } else { "A paper grain on the frame of the Carta theme." }, sig.paper, carta, |s| &mut s.paper),
        ];
        let mut col = div().flex().flex_col();
        // Quiet: no row for the Carta-only paper texture (it could not be turned on here).
        let quiet = p.ren.is_some_and(|r| r.nero);
        for (i, (id, label, desc, on, enabled, field)) in rows.into_iter().filter(|r| !(quiet && !carta && r.0 == "sig-paper")).enumerate() {
            let act = set(move |s| {
                let f = field(&mut s.appearance.signature);
                *f = !*f;
            });
            col = col.child(div().when(i > 0, |d| d.border_t_1().border_color(p.border)).child(row(p, label, Some(desc), toggle(id, on, enabled, p, act))));
        }
        col.into_any_element()
    }

    /// Tab rows (redesign PRD phase 4): which side the close button is on, icons or titles only.
    /// Row height is the Density setting.
    fn item_tab_rows(st: &Settings, p: &Pal) -> AnyElement {
        let a = &st.appearance;
        let close = segmented(
            "tab-close-side",
            &["Right", "Left"],
            usize::from(a.tab_close_left),
            true,
            64.0,
            p,
            vec![set(|s| s.appearance.tab_close_left = false), set(|s| s.appearance.tab_close_left = true)],
        );
        let icons = segmented(
            "tab-icons",
            &["Icons", "Titles only"],
            usize::from(!a.tab_icons),
            true,
            92.0,
            p,
            vec![set(|s| s.appearance.tab_icons = true), set(|s| s.appearance.tab_icons = false)],
        );
        div()
            .flex()
            .flex_col()
            .child(row(p, "Close button", Some("Side of the tab row the close button sits on."), close))
            .child(div().flex().flex_col().border_t_1().border_color(p.border).child(row(p, "Tab icons", Some("Site icons in the tab rows, or titles only."), icons)))
            .into_any_element()
    }

    fn item_new_tab_style(&mut self, st: &Settings, p: &Pal, cx: &mut Context<Self>) -> AnyElement {
        use veil_core::settings::NewTabStyle;
        let cur = st.new_tab.style;
        let opts = vec![
            ("Home".to_owned(), cur == NewTabStyle::Home, set(|s| s.new_tab.style = NewTabStyle::Home)),
            ("Empty".to_owned(), cur == NewTabStyle::Empty, set(|s| s.new_tab.style = NewTabStyle::Empty)),
        ];
        self.select_row(
            "new-tab-style",
            "New tab page",
            Some("Home: the time, a search field, your Essentials and most visited sites, and what was blocked this session."),
            opts,
            p,
            cx,
        )
    }

    /// The Home page's background: today's style, one of the generated styles, the user's own
    /// picture (read where it is, never copied or sent) or none.
    fn item_new_tab_background(&mut self, st: &Settings, p: &Pal, cx: &mut Context<Self>) -> AnyElement {
        use crate::backgrounds::{self as bg, Source, Spec};
        use veil_core::settings::{NewTabStyle, NtpBackground};
        const W: f32 = 144.0;
        const H: f32 = 90.0;
        let enabled = st.new_tab.style == NewTabStyle::Home;
        let cur = if st.new_tab.show_background { st.new_tab.background } else { NtpBackground::None };
        let custom = st.new_tab.custom_background.trim().to_owned();
        let spec = |source: Source| Spec::thumbnail(source, p.surface, p.accent, p.dark, W / H);
        let thumb = |img: Option<std::sync::Arc<gpui::RenderImage>>| -> AnyElement {
            match img {
                Some(img) => gpui::img(gpui::ImageSource::Render(img)).size_full().into_any_element(),
                None => div().size_full().bg(p.surface).into_any_element(),
            }
        };
        let tile = |key: &'static str, selected: bool, body: AnyElement, label: SharedString, act: Act| {
            let el = div()
                .id(key)
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(
                    div()
                        .w(px(W + 4.))
                        .h(px(H + 4.))
                        .p(px(2.))
                        .rounded(px(veil_design::radius::PANEL))
                        .border_2()
                        .border_color(if selected { p.accent } else { transparent_black() })
                        .child(
                            div()
                                .size_full()
                                .overflow_hidden()
                                .rounded(px(veil_design::radius::CONTROL))
                                .border_1()
                                .border_color(p.border)
                                .child(body),
                        ),
                )
                .child(
                    div()
                        .px(px(4.))
                        .text_size(px(12.))
                        .font_weight(if selected { FontWeight::MEDIUM } else { FontWeight::NORMAL })
                        .text_color(if selected { p.text } else { p.text2 })
                        .child(label),
                );
            interactive(el, enabled, p, act)
        };

        let today = bg::daily();
        let mut tiles: Vec<AnyElement> = Vec::new();
        tiles.push(
            tile(
                "ntp-bg-daily",
                cur == NtpBackground::Daily,
                thumb(bg::thumbnail(&spec(Source::Generated(today)))),
                format!("Daily · {} today", today.label()).into(),
                set(|s| { s.new_tab.show_background = true; s.new_tab.background = NtpBackground::Daily; }),
            )
            .into_any_element(),
        );
        for (i, style) in bg::STYLES.into_iter().enumerate() {
            const KEYS: [&str; 5] = ["ntp-bg-aurora", "ntp-bg-waves", "ntp-bg-contours", "ntp-bg-eclipse", "ntp-bg-rings"];
            let value = style.setting();
            tiles.push(
                tile(
                    KEYS[i],
                    cur == value,
                    thumb(bg::thumbnail(&spec(Source::Generated(style)))),
                    style.label().into(),
                    set(move |s| { s.new_tab.show_background = true; s.new_tab.background = value; }),
                )
                .into_any_element(),
            );
        }
        // The user's picture: made off the UI thread (photos can be large).
        let mut picture_failed = false;
        let picture = if custom.is_empty() {
            None
        } else {
            let s = spec(Source::Picture(custom.clone().into()));
            picture_failed = bg::failed(&s);
            if bg::begin(&s) {
                let job = s.clone();
                let task = cx.background_executor().spawn(async move { bg::make(&job) });
                cx.spawn(async move |this, cx| {
                    let _ = task.await;
                    let _ = this.update(cx, |_, cx| cx.notify());
                })
                .detach();
            }
            bg::cached(&s)
        };
        let picture_body = match picture {
            Some(img) => thumb(Some(img)),
            None => div()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(6.))
                .bg(p.elevated)
                .child(crate::assets::icon("folder", 20., p.text2))
                .child(div().text_size(px(12.)).text_color(p.text2).child(if custom.is_empty() { "Choose a picture" } else { "Change picture" }))
                .into_any_element(),
        };
        let weak = cx.entity().downgrade();
        let choose: Act = Rc::new(move |_window, cx| {
            let weak = weak.clone();
            bg::choose_picture(cx, move |cx| {
                let _ = weak.update(cx, |_, cx| cx.notify());
            });
        });
        let picture_selected = cur == NtpBackground::Custom && !custom.is_empty();
        // Selecting a picture already chosen keeps it; otherwise (or when it is selected) the picker opens.
        let picture_act: Act = if !custom.is_empty() && !picture_selected {
            set(|s| { s.new_tab.show_background = true; s.new_tab.background = NtpBackground::Custom; })
        } else {
            choose
        };
        tiles.push(tile("ntp-bg-picture", picture_selected, picture_body, "Your picture".into(), picture_act).into_any_element());
        tiles.push(
            tile(
                "ntp-bg-none",
                cur == NtpBackground::None,
                thumb(None),
                "None".into(),
                set(|s| { s.new_tab.show_background = true; s.new_tab.background = NtpBackground::None; }),
            )
            .into_any_element(),
        );

        let desc: SharedString = if !enabled {
            "Shown with the Home new tab page.".into()
        } else if picture_failed && cur == NtpBackground::Custom {
            "Your picture could not be read (PNG, JPEG or WebP, up to 40 MB), so today's style is shown.".into()
        } else if picture_selected {
            format!("Your picture: {custom}. It is read from there and never leaves this computer. Select it again to change it.").into()
        } else if matches!(cur, NtpBackground::Color | NtpBackground::Gradient) {
            "A colour or gradient chosen with Customize on the new tab page. Colours, gradients and the other page options are there.".into()
        } else {
            "Drawn on this computer in your theme's colours; nothing is downloaded. Your picture stays on this computer.".into()
        };
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .py(px(8.))
            .child(heading("Background", p))
            .child(div().text_size(px(12.)).text_color(if picture_failed && cur == NtpBackground::Custom { p.danger } else { p.text2 }).child(desc))
            .child(div().flex().flex_wrap().gap(px(12.)).pt(px(4.)).children(tiles))
            .into_any_element()
    }

    fn item_compact_mode(&mut self, st: &Settings, p: &Pal, cx: &mut Context<Self>) -> AnyElement {
        let cur = st.appearance.auto_hide;
        let opts = vec![
            ("Off".to_owned(), cur == AutoHide::Off, set(|s| s.appearance.auto_hide = AutoHide::Off)),
            ("Automatic".to_owned(), cur == AutoHide::Auto, set(|s| s.appearance.auto_hide = AutoHide::Auto)),
            ("Sidebar only".to_owned(), cur == AutoHide::Sidebar, set(|s| s.appearance.auto_hide = AutoHide::Sidebar)),
            ("Sidebar and toolbar".to_owned(), cur == AutoHide::All, set(|s| s.appearance.auto_hide = AutoHide::All)),
        ];
        let ren = p.ren.is_some();
        self.select_row(
            "compact-mode",
            if ren { "Auto-hide" } else { "Compact mode" },
            Some(if ren {
                "Hide the sidebar or toolbar until the pointer rests on the window edge. Automatic hides the sidebar on screens up to 1366 px wide. Ctrl+Alt+C."
            } else {
                "Hides the sidebar and toolbar; they slide in when the pointer rests on the window edge. Automatic hides the sidebar on screens up to 1366 px wide. Ctrl+Alt+C."
            }),
            opts,
            p,
            cx,
        )
    }

    fn item_default_engine(&self, st: &Settings, p: &Pal) -> AnyElement {
        let cards = st.engines().into_iter().enumerate().map(|(i, e)| {
            let selected = st.search_engine().id == e.id;
            let id = e.id.clone();
            let strong = p.st.border_strong;
            let el = div()
                .id(("engine", i))
                .w(px(172.))
                .h(px(44.))
                .px(px(12.))
                .flex()
                .items_center()
                .gap(px(10.))
                .rounded(px(p.r_input))
                .border_1()
                .border_color(if selected { p.text } else { p.border })
                .bg(p.elevated)
                .when(!selected, move |d| d.hover(move |s| s.border_color(strong)))
                .child(crate::engine_logos::logo(&e.id, 18., if selected { p.text } else { p.text2 }))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_size(px(p.size))
                        .text_color(if selected { p.text } else { p.text2 })
                        .child(SharedString::from(e.name.clone())),
                )
                .when(selected, |d| d.child(crate::assets::icon("check", 14., p.text)));
            interactive(el, true, p, set(move |s| s.search_engine = id.clone()))
        });
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(heading("Default search engine", p))
            .child(div().flex().flex_wrap().gap(px(8.)).children(cards))
            .into_any_element()
    }

    fn item_search_suggestions(&self, st: &Settings, p: &Pal) -> AnyElement {
        let name = st.search_engine().name;
        let on = st.search_suggestions;
        let desc = format!("Sends what you type in the address bar to {name}. Never in private windows, never for web addresses.");
        row(
            p,
            "Show search suggestions",
            Some(&desc),
            toggle("search-suggestions", on, true, p, set(|s| s.search_suggestions = !s.search_suggestions)),
        )
        .into_any_element()
    }

    fn item_privacy_status(&self, st: &Settings, p: &Pal) -> AnyElement {
        div()
            .py(px(12.))
            .text_color(p.text2)
            .child(SharedString::from(protection_status(&st.privacy)))
            .into_any_element()
    }

    fn item_privacy_mode(&self, st: &Settings, p: &Pal, cx: &mut Context<Self>) -> AnyElement {
        let mode = st.privacy.mode;
        let opts = [
            (PrivacyMode::Standard, "Standard", "Blocks trackers and ads and third-party cookies, and hides your local IP from WebRTC."),
            (PrivacyMode::Strict, "Strict", "Standard, plus HTTPS-only: sites without HTTPS show a warning first. Some sites may break."),
            (PrivacyMode::Custom, "Custom", "Set each protection yourself below. Changing one protection selects Custom."),
        ];
        let rows = opts.into_iter().enumerate().map(|(i, (v, label, desc))| {
            let act = Self::act(cx, move |this, _, cx| this.set_preset(v, cx));
            radio_row(("privacy-mode", i), mode == v, label, Some(desc.into()), true, p, act)
        });
        div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(group(p, "Protection preset", rows))
            .when_some(self.privacy_notice.clone(), |d, n| d.child(note(n, p)))
            .into_any_element()
    }

    /// Shields defaults (D-033): what every site gets unless the site has its own settings
    /// (the shield panel) or Shields down. Tracker blocking off and cross-site cookies allowed
    /// are the privacy policies of the same name (they switch the preset to Custom).
    fn item_privacy_policies(&self, st: &Settings, p: &Pal, cx: &mut Context<Self>) -> AnyElement {
        let v = effective(&st.privacy);
        let sh = &st.privacy.shields;
        let webrtc = Self::act(cx, |this, _, cx| this.set_policy(|v| v.hide_webrtc_ip = !v.hide_webrtc_ip, cx));
        let trackers_sel = match st.default_trackers() {
            TrackersSetting::Off => 0,
            TrackersSetting::Standard => 1,
            TrackersSetting::Aggressive => 2,
        };
        let trackers_act = |t: TrackersSetting| Self::act(cx, move |this, _, cx| this.set_default_trackers(t, cx));
        let trackers = segmented(
            "sh-trackers",
            &["Off", "Standard", "Aggressive"],
            trackers_sel,
            true,
            84.,
            p,
            vec![trackers_act(TrackersSetting::Off), trackers_act(TrackersSetting::Standard), trackers_act(TrackersSetting::Aggressive)],
        );
        let cookies_sel = match (sh.block_all_cookies, v.third_party_cookies) {
            (true, _) => 2,
            (false, true) => 1,
            (false, false) => 0,
        };
        let cookies_act = |sel: u8| Self::act(cx, move |this, _, cx| this.set_default_cookies(sel, cx));
        let cookies = segmented(
            "sh-cookies",
            &["Allow all", "Cross-site", "Block all"],
            cookies_sel,
            true,
            84.,
            p,
            vec![cookies_act(0), cookies_act(1), cookies_act(2)],
        );
        let fp_sel = match sh.fingerprinting {
            FingerprintSetting::Off => 0,
            FingerprintSetting::Standard => 1,
            FingerprintSetting::Strict => 2,
        };
        let fp_act = |f: FingerprintSetting| set(move |s| s.privacy.shields.fingerprinting = f);
        let fingerprinting = segmented(
            "sh-fp",
            &["Off", "Standard", "Strict"],
            fp_sel,
            true,
            84.,
            p,
            vec![fp_act(FingerprintSetting::Off), fp_act(FingerprintSetting::Standard), fp_act(FingerprintSetting::Strict)],
        );
        let trackers_note = match trackers_sel {
            0 => "Nothing is blocked or hidden (a site can still turn blocking on).",
            1 => "Blocks other sites' trackers and ads and hides ad elements. Sites' own requests load.",
            _ => "Also blocks matching requests to the site's own domain. Some pages may break.",
        };
        let cookies_note = match cookies_sel {
            0 => "Sites embedded in a page can read and set their cookies.",
            1 => "Cookies of other sites embedded in a page are blocked.",
            _ => "No site can keep cookies, so signing in will not work.",
        };
        let fp_note = match fp_sel {
            0 => "Canvas, WebGL, audio and processor count read as they are.",
            1 => "Canvas, WebGL and audio readouts and the processor count vary per site and per session.",
            _ => "Standard, plus a generic graphics card name and 4 processors.",
        };
        div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(heading("Shields", p))
            .child(note("Defaults for every site. Change a single site from the shield in the toolbar.", p))
            .child(row(p, "Trackers & ads", Some(trackers_note), trackers))
            .child(row(
                p,
                "Upgrade connections to HTTPS",
                Some("Loads http:// pages over https:// and falls back when a site has no HTTPS."),
                toggle("sh-https", sh.https_upgrade, true, p, set(|s| s.privacy.shields.https_upgrade = !s.privacy.shields.https_upgrade)),
            ))
            .child(row(
                p,
                "Block scripts",
                Some("Stops JavaScript everywhere. Most sites need it: prefer turning it on per site."),
                toggle("sh-scripts", sh.block_scripts, true, p, set(|s| s.privacy.shields.block_scripts = !s.privacy.shields.block_scripts)),
            ))
            .child(row(p, "Cookies", Some(cookies_note), cookies))
            .child(row(p, "Fingerprinting", Some(fp_note), fingerprinting))
            .child(row(
                p,
                "Hide local IP address (WebRTC)",
                Some("Stops WebRTC from exposing your local network address."),
                toggle("p-webrtc", v.hide_webrtc_ip, true, p, webrtc),
            ))
            .into_any_element()
    }

    fn set_default_trackers(&mut self, t: TrackersSetting, cx: &mut Context<Self>) {
        let blocking = t != TrackersSetting::Off;
        if effective(&app::settings(cx).privacy).content_blocking != blocking {
            self.set_policy(|v| v.content_blocking = blocking, cx);
        }
        if blocking {
            app::update_settings(cx, |s| s.privacy.shields.trackers = t);
        }
        cx.notify();
    }

    /// 0 allow all, 1 block cross-site, 2 block all.
    fn set_default_cookies(&mut self, sel: u8, cx: &mut Context<Self>) {
        let cross_site = sel > 0;
        if effective(&app::settings(cx).privacy).third_party_cookies != cross_site {
            self.set_policy(|v| v.third_party_cookies = cross_site, cx);
        }
        app::update_settings(cx, |s| s.privacy.shields.block_all_cookies = sel == 2);
        cx.notify();
    }

    /// Sites with their own Shields settings (made in the shield panel), each with a reset.
    fn item_shield_sites(st: &Settings, p: &Pal) -> AnyElement {
        let sites = &st.privacy.shields.sites;
        let on = |b: bool| if b { "on" } else { "off" };
        let list = sites.iter().enumerate().map(|(i, s)| {
            let mut parts = Vec::new();
            if let Some(t) = s.trackers {
                parts.push(format!("trackers {}", format!("{t:?}").to_lowercase()));
            }
            if let Some(b) = s.https_upgrade {
                parts.push(format!("HTTPS upgrade {}", on(b)));
            }
            if let Some(b) = s.block_scripts {
                parts.push(if b { "scripts blocked".to_owned() } else { "scripts allowed".to_owned() });
            }
            if let Some(b) = s.block_all_cookies {
                parts.push(if b { "all cookies blocked".to_owned() } else { "cookies as default".to_owned() });
            }
            if let Some(f) = s.fingerprinting {
                parts.push(format!("fingerprinting {}", format!("{f:?}").to_lowercase()));
            }
            let summary = parts.join(" \u{b7} ");
            let host = s.host.clone();
            row(
                p,
                &s.host,
                Some(summary.as_str()),
                button(
                    ("reset-shield-site", i),
                    "Reset",
                    ButtonKind::Normal,
                    true,
                    p,
                    set(move |s| s.privacy.shields.sites.retain(|x| x.host != host)),
                ),
            )
        });
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(heading("Sites with their own Shields", p))
            .child(note("Changed from the shield in the toolbar. Reset returns a site to the defaults above.", p))
            .when(sites.is_empty(), |d| d.child(note("No sites.", p)))
            .children(list)
            .into_any_element()
    }

    /// "Forget me when I close this site" entries (D-034); added from the shield panel.
    fn item_forget_sites(st: &Settings, p: &Pal) -> AnyElement {
        let hosts = &st.privacy.shields.forget_sites;
        let list = hosts.iter().enumerate().map(|(i, h)| {
            let host = h.clone();
            row(
                p,
                h,
                None,
                button(
                    ("remove-forget-site", i),
                    "Remove",
                    ButtonKind::Normal,
                    true,
                    p,
                    set(move |s| s.privacy.shields.forget_sites.retain(|x| *x != host)),
                ),
            )
        });
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(heading("Forget me when I close these sites", p))
            .child(note(
                "When the last tab of one of these sites (or its subdomains) closes, Unlisted deletes its cookies and site storage. Turn it on from the shield in the toolbar.",
                p,
            ))
            .when(hosts.is_empty(), |d| d.child(note("No sites.", p)))
            .children(list)
            .into_any_element()
    }

    /// The content blocker's lists, each with a switch (D-034).
    fn item_filter_lists(st: &Settings, p: &Pal, cx: &mut Context<Self>) -> AnyElement {
        let filters = cx.global::<AppState>().filters.clone();
        let lists = filters.as_ref().map(|f| (f.list)()).unwrap_or_default();
        let disabled = &st.privacy.shields.disabled_lists;
        let rows = lists.iter().enumerate().map(|(i, l)| {
            let (title, what) = list_title(&l.name);
            let on = !disabled.contains(&l.name);
            let rules = format!("{} rules", group_thousands(l.rules));
            let desc = match (what, l.bundled) {
                (Some(w), _) => format!("{w} \u{b7} {rules}"),
                (None, true) => format!("Included with Unlisted \u{b7} {rules}"),
                (None, false) => format!("Your list \u{b7} {rules}"),
            };
            let name = l.name.clone();
            let switch = toggle(
                ("filter-list", i),
                on,
                true,
                p,
                set(move |s| {
                    let d = &mut s.privacy.shields.disabled_lists;
                    if d.contains(&name) {
                        d.retain(|x| *x != name);
                    } else {
                        d.push(name.clone());
                    }
                }),
            );
            #[cfg(feature = "ui-test-hooks")]
            let switch = div().relative().child(switch).child(crate::test_hooks::probe(format!("filter-list:{}", l.name)));
            row(p, &title, Some(desc.as_str()), switch)
        });
        let mut col = div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(heading("Filter lists", p))
            .child(note("The lists Shields use to find trackers and ads. Changes apply from the next page load.", p))
            .when(lists.is_empty(), |d| d.child(note("The lists are still loading.", p)))
            .children(rows);
        if let Some(dir) = filters.map(|f| f.user_dir) {
            let open: Act = Rc::new(move |_, _| {
                let _ = std::fs::create_dir_all(&dir);
                if let Err(e) = std::process::Command::new("explorer.exe").arg(&dir).spawn() {
                    tracing::warn!("could not start explorer: {e}");
                }
            });
            col = col.child(row(
                p,
                "Your own lists",
                Some("Put filter lists (.txt, Adblock Plus syntax) in this folder. Unlisted reads them at start and when the lists change."),
                button("open-filters-folder", "Open folder", ButtonKind::Normal, true, p, open),
            ));
        }
        col.into_any_element()
    }

    /// Rules the user types (Adblock Plus syntax), loaded as one more list (D-034).
    fn item_custom_filters(&self, st: &Settings, p: &Pal, cx: &mut Context<Self>) -> AnyElement {
        let rules = &st.privacy.shields.custom_filters;
        let list = rules.iter().enumerate().map(|(i, r)| {
            let rule = r.clone();
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .min_h(px(32.))
                .child(
                    crate::settings_window::settings::controls::tnum(div().flex_1().min_w_0().truncate().font_family(crate::theme::MONO_FONT))
                        .child(SharedString::from(r.clone())),
                )
                .child(button(
                    ("remove-filter", i),
                    "Remove",
                    ButtonKind::Normal,
                    true,
                    p,
                    set(move |s| s.privacy.shields.custom_filters.retain(|x| *x != rule)),
                ))
        });
        let add = Self::act(cx, |this, _, cx| this.add_filter(cx));
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(heading("Custom filters", p))
            .child(note(
                "One rule per line in Adblock Plus syntax: ||ads.example.com^ blocks a host, example.com##.banner hides an element, @@||example.com^ allows one.",
                p,
            ))
            .when(rules.is_empty(), |d| d.child(note("No custom filters.", p)))
            .children(list)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(div().w(px(420.)).child(self.filter_input.clone()))
                    .child(button("add-filter", "Add rule", ButtonKind::Normal, true, p, add)),
            )
            .when_some(self.filter_error.clone(), |d, e| d.child(error_text(e, p)))
            .into_any_element()
    }

    /// Installed language packs (D-036): size on disk and Remove.
    fn item_translate_packs(p: &Pal, cx: &mut Context<Self>) -> AnyElement {
        let packs = crate::translate::installed(cx);
        let total: u64 = packs.iter().map(|(_, size)| size).sum();
        let list = packs.into_iter().enumerate().map(|(i, (m, size))| {
            let label = format!("{} \u{2192} {}", veil_translate::name(&m.from), veil_translate::name(&m.to));
            let size = crate::translate::size_label(size);
            let remove: Act = Rc::new(move |_: &mut Window, cx: &mut App| crate::translate::remove(cx, m));
            row(p, &label, Some(&size), button(("remove-translate-pack", i), "Remove", ButtonKind::Normal, true, p, remove))
        });
        let available = crate::translate::local_available(cx);
        let intro = if !available {
            "This build of Unlisted cannot translate pages on this computer."
        } else if total == 0 {
            "None yet. A pack is downloaded from Mozilla's model storage the first time you translate a language pair on this computer."
        } else {
            "Used to translate pages on this computer. A removed pack is downloaded again the next time it is needed."
        };
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(heading("Language packs", p))
            .child(note(intro, p))
            .children(list)
            .when(total > 0, |d| d.child(note(format!("{} in all.", crate::translate::size_label(total)), p)))
            .into_any_element()
    }

    /// Languages and sites never offered for translation (D-036).
    fn item_translate_never(st: &Settings, p: &Pal) -> AnyElement {
        let langs = st.translate.never_languages.iter().enumerate().map(|(i, code)| {
            let c = code.clone();
            row(p, veil_translate::name(code), None, button(("remove-never-language", i), "Remove", ButtonKind::Normal, true, p, set(move |s| s.translate.never_languages.retain(|x| *x != c))))
        });
        let sites = st.translate.never_sites.iter().enumerate().map(|(i, host)| {
            let h = host.clone();
            row(p, host, None, button(("remove-never-site", i), "Remove", ButtonKind::Normal, true, p, set(move |s| s.translate.never_sites.retain(|x| *x != h))))
        });
        let empty = st.translate.never_languages.is_empty() && st.translate.never_sites.is_empty();
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(heading("Never translate", p))
            .child(note("Languages and sites added from the translate bubble. Unlisted does not offer to translate them.", p))
            .when(empty, |d| d.child(note("Nothing yet.", p)))
            .children(langs)
            .children(sites)
            .into_any_element()
    }

    fn item_sleep_exceptions(&self, st: &Settings, p: &Pal, cx: &mut Context<Self>) -> AnyElement {
        let hosts = &st.tabs.sleep_exceptions;
        let list = hosts.iter().enumerate().map(|(i, h)| {
            let host = h.clone();
            row(p, h, None, button(("remove-sleep-exception", i), "Remove", ButtonKind::Normal, true, p, set(move |s| s.tabs.sleep_exceptions.retain(|x| *x != host))))
        });
        let add = Self::act(cx, |this, _, cx| this.add_sleep_exception(cx));
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(heading("Never sleep", p))
            .child(note("Tabs on these sites are never put to sleep.", p))
            .when(hosts.is_empty(), |d| d.child(note("No sites.", p)))
            .children(list)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(div().w(px(260.)).child(self.sleep_input.clone()))
                    .child(button("add-sleep-exception", "Add site", ButtonKind::Normal, true, p, add)),
            )
            .when_some(self.sleep_error.clone(), |d, e| d.child(error_text(e, p)))
            .into_any_element()
    }

    fn item_spaces(st: &Settings, p: &Pal, cx: &mut Context<Self>) -> AnyElement {
        let _ = cx;
        let n = st.spaces.len();
        let rows = st.spaces.iter().enumerate().map(|(i, sp)| {
            let id = sp.id;
            let btn = |tag: &'static str, label: &'static str, on: bool, cmd: Cmd| {
                let a: Act = Rc::new(move |_: &mut Window, cx: &mut App| crate::app::run_in_active_window(cx, cmd));
                button((tag, i), label, ButtonKind::Normal, on, p, a)
            };
            let up: Act = Rc::new(move |_: &mut Window, cx: &mut App| crate::space_ops::move_space(cx, id, false));
            let down: Act = Rc::new(move |_: &mut Window, cx: &mut App| crate::space_ops::move_space(cx, id, true));
            let chip = match &sp.tint {
                Some(t) if !t.colors.is_empty() => {
                    let cols = t.rgb();
                    let mut d = div().w(px(28.)).h(px(14.)).rounded(px(veil_design::radius::CONTROL)).flex().overflow_hidden();
                    for c in cols.iter().take(3) {
                        d = d.child(div().flex_1().h_full().bg(gpui::rgb(((c.0 as u32) << 16) | ((c.1 as u32) << 8) | c.2 as u32)));
                    }
                    d.into_any_element()
                }
                _ => div().w(px(28.)).h(px(14.)).rounded(px(veil_design::radius::CONTROL)).border_1().border_color(p.border).into_any_element(),
            };
            let glyph = crate::space_ops::glyph(sp);
            div()
                .h(px(44.))
                .flex()
                .items_center()
                .gap(px(10.))
                .child(div().w(px(24.)).flex_none().flex().justify_center().text_color(p.text).child(crate::space_ops::mark(&glyph, 16., p.text)))
                .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().text_color(p.text).child(SharedString::from(sp.name.clone())))
                .child(chip)
                .child(button(("space-up", i), "Up", ButtonKind::Normal, i > 0, p, up))
                .child(button(("space-down", i), "Down", ButtonKind::Normal, i + 1 < n, p, down))
                .child(btn("space-edit", "Edit", true, Cmd::EditSpace(id)))
                .child(btn("space-delete", "Delete", n > 1, Cmd::DeleteSpace(id)))
        });
        div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(heading("Spaces", p))
            .child(note("Each space has its own tabs. Switch with Alt+1 to Alt+9.", p))
            .children(rows)
            .child(div().flex().pt(px(4.)).child(button("space-new", "New space", ButtonKind::Normal, true, p, Rc::new(|_: &mut Window, cx: &mut App| crate::app::run_in_active_window(cx, Cmd::NewSpace)))))
            .into_any_element()
    }

    fn item_exceptions(&self, st: &Settings, p: &Pal, cx: &mut Context<Self>) -> AnyElement {
        let hosts = &st.privacy.blocking_exceptions;
        let list = hosts.iter().enumerate().map(|(i, h)| {
            let host = h.clone();
            row(
                p,
                h,
                None,
                button(
                    ("remove-exception", i),
                    "Remove",
                    ButtonKind::Normal,
                    true,
                    p,
                    set(move |s| s.privacy.blocking_exceptions.retain(|x| *x != host)),
                ),
            )
        });
        let add = Self::act(cx, |this, _, cx| this.add_exception(cx));
        let ask_reset = Self::act(cx, |this, _, cx| {
            this.confirm = Some(Confirm::ClearExceptions);
            cx.notify();
        });
        let run_reset = Self::act(cx, |this, _, cx| this.reset_exceptions(cx));
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(heading("Shields down", p))
            .child(note("Every Shields protection is off on these sites and their subdomains.", p))
            .when(hosts.is_empty(), |d| d.child(note("No exceptions.", p)))
            .children(list)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(div().w(px(260.)).child(self.exception_input.clone()))
                    .child(button("add-exception", "Add site", ButtonKind::Normal, true, p, add)),
            )
            .when_some(self.exception_error.clone(), |d, e| d.child(error_text(e, p)))
            .when(!hosts.is_empty(), |d| {
                if self.confirm == Some(Confirm::ClearExceptions) {
                    d.child(self.confirm_box(p, "Remove every site exception? Blocking applies everywhere again.", "Remove all", run_reset, cx))
                } else {
                    d.child(div().flex().child(button("reset-exceptions", "Reset all\u{2026}", ButtonKind::Normal, true, p, ask_reset)))
                }
            })
            .into_any_element()
    }

    fn link_row(p: &Pal, id: &'static str, label: &str, desc: &str, action: &str, act: Act) -> AnyElement {
        row(p, label, Some(desc), button(id, action, ButtonKind::Normal, true, p, act)).into_any_element()
    }

    fn open_route_act(route: veil_core::routes::Route) -> Act {
        Rc::new(move |_, cx| app::open_route_in_active_window(cx, route.clone()))
    }

    /// About: update status, "Check now" and the automatic-check switch (D-021).
    fn item_updates(st: &Settings, p: &Pal, cx: &mut Context<Self>) -> AnyElement {
        use crate::updates::{self, Status};
        let status = updates::status(cx);
        let ver = updates::current_version();
        let line = match &status {
            Status::Idle => format!("Unlisted {ver}. Not checked yet in this session."),
            Status::Checking => "Checking for updates…".to_owned(),
            Status::UpToDate => format!("Unlisted {ver} is up to date."),
            Status::CheckFailed(m) => format!("Could not check for updates: {m}"),
            Status::Available(i) => format!("Unlisted {} is available.", i.version),
            Status::Downloading { info, done, total } => {
                format!("Downloading Unlisted {}… {}%", info.version, done.saturating_mul(100) / (*total).max(1))
            }
            Status::Ready(i) => format!("Unlisted {} is ready. Restart Unlisted to update.", i.version),
            Status::DownloadFailed(m) => format!("The download failed: {m}"),
        };
        let busy = matches!(status, Status::Checking | Status::Downloading { .. });
        div()
            .flex()
            .flex_col()
            .child(row(
                p,
                "Updates",
                Some(&line),
                button("check-updates", "Check now", ButtonKind::Normal, !busy, p, Rc::new(|_, cx| cx.defer(updates::check_now))),
            ))
            .child(row(
                p,
                "Check automatically",
                Some("At startup and once a day: one anonymous request to GitHub. Nothing installs without asking."),
                toggle("auto-check-updates", st.updates.auto_check, true, p, set(|s| s.updates.auto_check = !s.updates.auto_check)),
            ))
            .into_any_element()
    }

    fn item_privacy_receipt(p: &Pal) -> AnyElement {
        Self::link_row(
            p,
            "open-receipt",
            "Privacy Receipt",
            "What Unlisted blocked while you browsed.",
            "Open",
            Self::open_route_act(veil_core::routes::Route::Privacy),
        )
    }

    fn item_site_permissions_link(p: &Pal, id: &'static str) -> AnyElement {
        Self::link_row(
            p,
            id,
            "Site permissions",
            "Camera, microphone, location and other decisions per site.",
            "Open",
            Self::open_route_act(veil_core::routes::Route::Permissions),
        )
    }

    fn item_clear_data(p: &Pal) -> AnyElement {
        let act: Act = Rc::new(|_, cx| app::run_in_active_window(cx, crate::shortcuts::Cmd::ClearData));
        Self::link_row(
            p,
            "open-clear-data",
            "Clear browsing data",
            "Choose what to delete and for how long.",
            "Clear\u{2026}",
            act,
        )
    }

    fn item_security_https(&self, st: &Settings, p: &Pal, cx: &mut Context<Self>) -> AnyElement {
        let on = effective(&st.privacy).https_only;
        let act = Self::act(cx, |this, _, cx| this.set_policy(|v| v.https_only = !v.https_only, cx));
        div()
            .flex()
            .flex_col()
            .child(row(
                p,
                "HTTPS-only",
                Some("Sites without HTTPS show a warning first. Changing this selects the Custom privacy preset."),
                toggle("s-https", on, true, p, act),
            ))
            .when_some(self.privacy_notice.clone(), |d, n| d.child(note(n, p)))
            .into_any_element()
    }

    fn item_sandbox(p: &Pal) -> AnyElement {
        row(
            p,
            "Sandbox",
            Some("Unlisted does not start without the Chromium sandbox, and refuses switches that would turn it off."),
            div().text_color(p.text2).child("Enabled"),
        )
        .into_any_element()
    }

    /// Protected content (D-038): read by the engine at start, so a change offers a restart.
    fn item_protected_content(st: &Settings, p: &Pal, cx: &App) -> AnyElement {
        let on = st.privacy.protected_content;
        let running = crate::protected_content::running(cx);
        let pending = if on {
            "Restart Unlisted to turn protected content on. Streaming sites work a few minutes later, once the module has downloaded."
        } else {
            "Restart Unlisted to turn protected content off."
        };
        let restart: Act = Rc::new(|_, cx| crate::protected_content::restart(cx));
        div()
            .flex()
            .flex_col()
            .child(row(
                p,
                "Protected content (DRM)",
                Some(
                    "Needed by Netflix, Spotify, Disney+ and other streaming sites. When on, Unlisted lets Chromium \
                     download Google's Widevine module (about 60 MB with Chromium's other components: \
                     security data, speech, hyphenation) and keep them up to date, which contacts Google's \
                     servers. When off, Unlisted makes none of these connections.",
                ),
                toggle("s-protected-content", on, true, p, set(|s| s.privacy.protected_content = !s.privacy.protected_content)),
            ))
            .when(on != running, |d| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(12.))
                        .pb(px(12.))
                        .child(div().flex_1().min_w(px(0.)).child(note(pending, p)))
                        .child(div().flex_none().child(button("restart-protected-content", "Restart now", ButtonKind::Primary, true, p, restart))),
                )
            })
            .into_any_element()
    }

    fn confirm_box(&self, p: &Pal, message: &str, label: &str, run: Act, cx: &mut Context<Self>) -> Div {
        let cancel = Self::act(cx, |this, _, cx| {
            this.confirm = None;
            cx.notify();
        });
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .p(px(12.))
            .rounded(px(p.r_input))
            .border_1()
            .border_color(p.border)
            .bg(p.elevated)
            .child(div().text_color(p.text).child(SharedString::from(message.to_owned())))
            .child(
                div()
                    .flex()
                    .gap(px(8.))
                    .child(button("confirm-cancel", "Cancel", ButtonKind::Normal, true, p, cancel))
                    .child(button("confirm-run", label, ButtonKind::Danger, true, p, run)),
            )
    }

    fn item_shortcuts(p: &Pal) -> AnyElement {
        let rows = shortcut_rows().into_iter().map(|(label, chords)| {
            let keys = chords.into_iter().map(|c| {
                div()
                    .px(px(6.))
                    .h(px(20.))
                    .flex()
                    .items_center()
                    .rounded(px(p.r_btn - 2.))
                    .border_1()
                    .border_color(p.border)
                    .bg(p.elevated)
                    .text_size(px(p.size - 1.))
                    .text_color(p.text2)
                    .child(SharedString::from(c))
            });
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(16.))
                .min_h(px(28.))
                .child(div().text_color(p.text).child(label))
                .child(div().flex().flex_wrap().justify_end().gap(px(4.)).children(keys))
        });
        div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .children(rows)
            .child(div().pt(px(8.)).child(note("Shortcuts are fixed and cannot be changed yet.", p)))
            .into_any_element()
    }

    fn item_about(&self, p: &Pal, cx: &mut Context<Self>) -> AnyElement {
        let (engine, profile) = {
            let s = cx.global::<AppState>();
            (s.engine_version.clone(), s.profile.clone())
        };
        let kv = |k: &str, v: String| {
            div()
                .flex()
                .gap(px(16.))
                .child(div().w(px(80.)).flex_none().text_color(p.text3).child(SharedString::from(k.to_owned())))
                .child(div().min_w_0().text_color(p.text).child(SharedString::from(v)))
        };
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(crate::brand::mark(16., p.text))
                    .child(div().font_family(crate::theme::TITLE_FONT).text_size(px(p.size + 7.)).font_weight(FontWeight::SEMIBOLD).text_color(p.text).child("Unlisted")),
            )
            .child(kv("Version", env!("CARGO_PKG_VERSION").to_owned()))
            .child(kv("Engine", if engine.is_empty() { "Unknown".to_owned() } else { engine }))
            .child(kv("Profile", profile))
            .child(kv(
                "Privacy",
                "Unlisted sends no telemetry. Every connection the browser makes on its own is listed in docs/SECURITY.md."
                    .to_owned(),
            ))
            .into_any_element()
    }

    fn item_reset(&self, p: &Pal, cx: &mut Context<Self>) -> AnyElement {
        let ask = Self::act(cx, |this, _, cx| {
            this.confirm = Some(Confirm::ResetAll);
            this.notice = None;
            cx.notify();
        });
        let run = Self::act(cx, |this, _, cx| this.reset_all(cx));
        let body = if self.confirm == Some(Confirm::ResetAll) {
            self.confirm_box(p, "This restores every setting to its default. Your history is not affected.", "Reset", run, cx)
        } else {
            div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(div().flex().child(button("reset-all", "Reset all settings\u{2026}", ButtonKind::Normal, true, p, ask)))
                .when_some(self.notice.filter(|n| n.starts_with("All settings")), |d, n| d.child(note(n, p)))
        };
        div().flex().flex_col().gap(px(8.)).child(heading("Reset", p)).child(body).into_any_element()
    }
}

impl Focusable for SettingsView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for SettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let p = Pal::new(&theme);
        let st = app::settings(cx).clone();
        super::controls::set_motion(crate::motion::config(cx));
        let compact = self.compact();
        let content = self.content(&st, &p, cx);
        let header = self.header(&p, cx);
        let ren = p.ren.is_some();
        let rail = (!compact).then(|| self.rail(&p, cx));
        let menu = (compact && self.rail_menu).then(|| {
            div()
                .absolute()
                .top(px(52.))
                .left(px(12.))
                .w(px(232.))
                .p(px(6.))
                .rounded(px(p.r_menu))
                .border_1()
                .border_color(p.border)
                .bg(p.elevated)
                .shadow_lg()
                .occlude()
                .child(self.rail_rows(&p, true, cx))
        });
        super::controls::pump(window);
        let width = self.width.clone();
        let weak = cx.entity().downgrade();
        let measure = canvas(
            move |bounds, _, cx| {
                let w = f32::from(bounds.size.width);
                let old = width.replace(w);
                if old == 0.0 || (old < RAIL_COLLAPSE_W) != (w < RAIL_COLLAPSE_W) {
                    let _ = weak.update(cx, |_, cx| cx.notify());
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full();

        div()
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .bg(p.surface)
            .text_color(p.text)
            .font_family(font_family(&theme.typography.ui_font, false))
            .text_size(px(p.size))
            .key_context(PAGE_CONTEXT)
            .on_action(cx.listener(|_, _: &UndoSetting, _, cx| {
                undo_last(cx);
            }))
            .track_focus(&self.focus)
            .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| this.on_key(ev, window, cx)))
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                if this.slider_drag.is_some() {
                    this.slider_drag = Some(this.slider_value(f32::from(ev.position.x)));
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| {
                    if let Some(w) = this.slider_drag.take() {
                        this.commit_sidebar_width(w, cx);
                    }
                }),
            )
            .child(measure)
            .when(!ren || compact, |d| d.child(header))
            .child(
                div().flex().flex_1().min_h(px(0.)).children(rail).child(
                    div()
                        .id("settings-content")
                        .flex_1()
                        .min_w(px(0.))
                        .h_full()
                        .overflow_y_scroll()
                        .track_scroll(&self.scroll)
                        .child(div().w_full().flex().justify_center().child(content)),
                ),
            )
            .children(menu)
    }
}
