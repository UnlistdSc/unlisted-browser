//! Address bar: a `TextInput` with compact URL presentation and a security indicator.

use gpui::{
    Context, Entity, InteractiveElement, StatefulInteractiveElement, KeyDownEvent, EventEmitter, IntoElement, ParentElement, Render, Styled, Subscription, Window,
    div, prelude::*, px,
};

use crate::text_input::{DisplaySegment, EditOp, SubmitMod, TextInput, TextInputEvent, TextTone};
use crate::theme::{ThemeExt, hsla};

/// Site-info button inside the field.
const BUTTON: f32 = 26.0;
/// Address bar height and corner radius (shell reference: 34, radius 9).
const OMNIBOX_H: f32 = 34.0;
const OMNIBOX_RADIUS: f32 = veil_design::radius::CONTROL;
/// Leading icon size inside the field.
const ICON: f32 = 14.0;

/// Look override used by the Renaissance shell (docs/renaissance/DESIGN.md): field height,
/// radius, fill and the focus ring colour. `None` keeps the classic look.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Skin {
    pub height: f32,
    pub radius: f32,
    /// At rest.
    pub fill: gpui::Hsla,
    /// Under the pointer (not focused).
    pub hover_fill: gpui::Hsla,
    /// While editing: the field lifts to the page's colour.
    pub focus_fill: gpui::Hsla,
    /// Hairline edge at rest.
    pub rest_edge: gpui::Hsla,
    /// Edge while editing.
    pub ring: gpui::Hsla,
    /// Ring width: 1 for pointer focus, 2 for keyboard focus.
    pub ring_w: f32,
    /// Shadow under the field while editing (strength).
    pub shadow: f32,
    /// Edge under the pointer (not focused).
    pub hover_edge: gpui::Hsla,
    /// A 1 px light just under the field (a recessed well catches the top light on its lower
    /// lip); transparent for none.
    pub lip: gpui::Hsla,
    /// Soft halo around the ring while editing (the accent, faint); transparent for none.
    pub halo: gpui::Hsla,
    /// Unfocused display: host and path (path quieter) instead of the host alone.
    pub show_path: bool,
    /// Text size (logical px); 0 follows the theme.
    pub text_size: f32,
}

gpui::actions!(veil_address_bar, [PasteAndGo]);

const KEY_CONTEXT: &str = "AddressBar";

pub(crate) fn bind_keys(cx: &mut gpui::App) {
    cx.bind_keys([gpui::KeyBinding::new("ctrl-shift-v", PasteAndGo, Some(KEY_CONTEXT))]);
}

#[derive(Clone, Debug, PartialEq)]
pub enum AddressBarEvent {
    /// Raw user text; resolution to a URL / search happens elsewhere.
    Submit(String),
    /// Ctrl+Enter / Alt+Enter.
    SubmitWith(String, SubmitMod),
    /// Shift+Enter: search for the text, whatever it looks like.
    ForceSearch(String),
    /// Ctrl+Shift+V: the cleaned clipboard text, to open (or search) at once.
    PasteAndGo(String),
    /// Right click on the field (window coordinates).
    ContextMenu(gpui::Point<gpui::Pixels>),
    /// Escape pressed in the field.
    Dismissed,
    /// The user edited the draft text (focused editing only).
    Edited(String),
    /// The lock / "Not secure" indicator was clicked.
    LockClicked,
    /// The translate button was clicked (D-036).
    TranslateClicked,
    /// Up (-1) / Down (+1) pressed while editing (suggestion navigation).
    Nav(i32),
    Focused,
    Blurred,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SiteKind {
    Secure,
    NotSecure,
    /// A `veil://` page: nothing to inspect, no certificate claim.
    Internal,
    /// Empty / about: / error pages.
    Other,
}

pub struct AddressBar {
    input: Entity<TextInput>,
    url: String,
    editing: bool,
    /// A context menu holds the draft: losing focus must not reset the field.
    hold_draft: bool,
    hide_indicator: bool,
    skin: Option<Skin>,
    /// Ctrl+Shift+V waiting for a clipboard another process holds.
    paste_go_task: Option<gpui::Task<()>>,
    focus_t: veil_motion::Animated<f32>,
    /// The translate button (D-036): `Some(translated)` while the page is in another language.
    translate: Option<bool>,
    /// Where the translate button was drawn (the bubble hangs from it).
    pub(crate) translate_anchor: std::rc::Rc<std::cell::Cell<Option<gpui::Bounds<gpui::Pixels>>>>,
    placeholder: String,
    _subscription: Subscription,
}

impl EventEmitter<AddressBarEvent> for AddressBar {}

/// Split a URL into display segments: https scheme hidden, host emphasised, rest secondary.
pub fn compact_url(url: &str) -> Vec<DisplaySegment> {
    let seg = |t: &str, tone| DisplaySegment { text: t.to_owned(), tone };
    let Some((scheme, rest)) = url.split_once("://") else {
        return vec![seg(url, TextTone::Primary)];
    };
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(end);
    // Anything before '@' is userinfo: never hide it (spoofing), but do not emphasise it.
    let (userinfo, host) = match authority.rfind('@') {
        Some(i) => authority.split_at(i + 1),
        None => ("", authority),
    };
    let mut out = Vec::new();
    if !scheme.eq_ignore_ascii_case("https") {
        out.push(seg(&format!("{scheme}://"), TextTone::Secondary));
    }
    if !userinfo.is_empty() {
        out.push(seg(userinfo, TextTone::Secondary));
    }
    out.push(seg(host, TextTone::Primary));
    if tail != "/" {
        out.push(seg(tail, TextTone::Secondary));
    }
    out
}

/// Renaissance unfocused display: the readable host only (no scheme, no `www.`, no path). URLs
/// with userinfo (a spoofing vector) and non-web schemes keep the full compact presentation.
fn host_only(url: &str) -> Option<Vec<DisplaySegment>> {
    let (scheme, rest) = url.split_once("://")?;
    if !(scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http")) {
        return None;
    }
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..end];
    if authority.is_empty() || authority.contains('@') {
        return None;
    }
    let host = authority.strip_prefix("www.").unwrap_or(authority);
    Some(vec![DisplaySegment { text: host.to_owned(), tone: TextTone::Primary }])
}

/// Nero unfocused display: the readable host (no https scheme, no `www.`) and then the path in
/// the quieter tone. Same fallbacks as [`host_only`]; an http page keeps its scheme visible.
fn host_and_path(url: &str) -> Option<Vec<DisplaySegment>> {
    let (scheme, rest) = url.split_once("://")?;
    let https = scheme.eq_ignore_ascii_case("https");
    if !(https || scheme.eq_ignore_ascii_case("http")) {
        return None;
    }
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(end);
    if authority.is_empty() || authority.contains('@') {
        return None;
    }
    let host = authority.strip_prefix("www.").unwrap_or(authority);
    let seg = |t: &str, tone| DisplaySegment { text: t.to_owned(), tone };
    let mut out = Vec::new();
    if !https {
        out.push(seg("http://", TextTone::Secondary));
    }
    out.push(seg(host, TextTone::Primary));
    if !tail.is_empty() && tail != "/" {
        out.push(seg(tail, TextTone::Secondary));
    }
    Some(out)
}

fn site_kind(url: &str) -> SiteKind {
    let lower = url.get(..8).unwrap_or(url).to_ascii_lowercase();
    if lower.starts_with("https://") {
        SiteKind::Secure
    } else if lower.starts_with("http://") {
        SiteKind::NotSecure
    } else if veil_core::routes::is_internal_url(url) {
        SiteKind::Internal
    } else {
        SiteKind::Other
    }
}

impl AddressBar {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| {
            let mut i = TextInput::new(window, cx);
            i.set_chrome(false, cx);
            i.set_mono(true, cx);
            i.set_select_all_on_focus(true);
            i.set_placeholder("Search or enter address", cx);
            i.set_paste_filter(veil_core::omnibox::clean_paste);
            i
        });
        let subscription = cx.subscribe_in(&input, window, Self::on_input_event);
        Self { input, url: String::new(), editing: false, hold_draft: false, hide_indicator: false, skin: None, paste_go_task: None,
            focus_t: veil_motion::Animated::new(0.0, std::time::Instant::now()),
            translate: None,
            translate_anchor: std::rc::Rc::new(std::cell::Cell::new(None)),
            placeholder: "Search or enter address".to_owned(),
            _subscription: subscription,
        }
    }

    /// The empty field's hint (names the search engine); changes only when it differs.
    pub(crate) fn set_placeholder_text(&mut self, text: &str, cx: &mut Context<Self>) {
        if self.placeholder != text {
            self.placeholder = text.to_owned();
            let t = self.placeholder.clone();
            self.input.update(cx, |i, cx| i.set_placeholder(t, cx));
        }
    }

    /// Hide the lock / \"Not secure\" indicator (e.g. while a native error page is shown).
    pub fn set_indicator_hidden(&mut self, hidden: bool, cx: &mut Context<Self>) {
        if self.hide_indicator != hidden {
            self.hide_indicator = hidden;
            cx.notify();
        }
    }

    /// Show the translate button (`Some(translated)`) or hide it; notifies only on change.
    pub(crate) fn set_translate(&mut self, state: Option<bool>, cx: &mut Context<Self>) {
        if self.translate != state {
            self.translate = state;
            if state.is_none() {
                self.translate_anchor.set(None);
            }
            cx.notify();
        }
    }

    /// Renaissance shell look (see `Skin`); notifies only on change.
    pub(crate) fn set_skin(&mut self, skin: Option<Skin>, cx: &mut Context<Self>) {
        if self.skin != skin {
            self.skin = skin;
            let size = skin.map(|s| s.text_size).filter(|s| *s > 0.0);
            self.input.update(cx, |i, cx| i.set_font_size(size, cx));
            if !self.editing {
                self.sync_input(cx);
            }
            cx.notify();
        }
    }

    /// Set the current page URL. While the user is editing, the draft is left alone and the
    /// new URL is applied when editing ends.
    pub fn set_url(&mut self, url: &str, cx: &mut Context<Self>) {
        self.url = url.to_owned();
        if !self.editing {
            self.sync_input(cx);
        }
        cx.notify();
    }

    /// Focus the field and select its whole text.
    pub fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |i, cx| {
            i.focus(window);
            i.select_all_text(cx);
        });
    }

    pub fn is_focused(&self, window: &Window, cx: &gpui::App) -> bool {
        self.input.read(cx).is_focused(window)
    }

    /// Current text, selection and undo availability (for the context menu).
    pub fn edit_state(&self, cx: &gpui::App) -> (String, std::ops::Range<usize>, bool) {
        let i = self.input.read(cx);
        (i.text().to_owned(), i.selection(), i.can_undo())
    }

    /// Keep (or release) the draft while a context menu has focus.
    pub fn set_hold_draft(&mut self, hold: bool, window: &Window, cx: &mut Context<Self>) {
        if self.hold_draft == hold {
            return;
        }
        self.hold_draft = hold;
        if !hold && !self.input.read(cx).is_focused(window) {
            self.editing = false;
            self.sync_input(cx);
            cx.notify();
        }
    }

    /// Show the full draft text even though the field is not focused (menu open).
    pub fn show_raw_text(&mut self, cx: &mut Context<Self>) {
        self.input.update(cx, |i, cx| i.set_unfocused_display(None, cx));
    }

    /// Re-focus after a menu, restoring `selection`, then apply `op` (if any).
    pub fn apply_edit(
        &mut self,
        op: Option<EditOp>,
        selection: std::ops::Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.editing = true;
        self.input.update(cx, |i, cx| {
            i.set_selection(selection, cx);
            if let Some(op) = op {
                i.edit_op(op, window, cx);
            }
            i.focus_keep_selection(window);
        });
        cx.notify();
    }

    /// Ctrl+Shift+V: put the cleaned clipboard text in the field and open (or search) it.
    fn paste_and_go(&mut self, item: gpui::ClipboardItem, window: &mut Window, cx: &mut Context<Self>) {
        let Some(text) = item.text() else { return };
        let text = veil_core::omnibox::clean_paste(&text);
        if text.is_empty() {
            return;
        }
        self.input.update(cx, |i, cx| i.set_text(&text, cx));
        cx.emit(AddressBarEvent::PasteAndGo(text));
        window.blur();
    }

    fn sync_input(&mut self, cx: &mut Context<Self>) {
        let url = self.url.clone();
        let skin = self.skin;
        self.input.update(cx, |i, cx| {
            i.set_text(&url, cx);
            i.set_unfocused_display(
                (!url.is_empty()).then(|| match skin {
                    Some(s) if s.show_path => host_and_path(&url).unwrap_or_else(|| compact_url(&url)),
                    Some(_) => host_only(&url).unwrap_or_else(|| compact_url(&url)),
                    None => compact_url(&url),
                }),
                cx,
            );
        });
    }

    fn on_input_event(
        &mut self,
        _: &Entity<TextInput>,
        event: &TextInputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            TextInputEvent::Focused => {
                self.editing = true;
                cx.emit(AddressBarEvent::Focused);
            }
            TextInputEvent::Blurred => {
                if !self.hold_draft {
                    self.editing = false;
                    self.sync_input(cx);
                }
                cx.emit(AddressBarEvent::Blurred);
            }
            TextInputEvent::Submitted(text) => {
                cx.emit(AddressBarEvent::Submit(text.clone()));
                window.blur();
            }
            TextInputEvent::Cancelled => {
                // The window decides: first Escape closes suggestions, the next restores the
                // committed URL (blur) and returns focus to the page.
                cx.emit(AddressBarEvent::Dismissed);
            }
            TextInputEvent::Changed(t) => {
                if self.editing {
                    cx.emit(AddressBarEvent::Edited(t.clone()));
                }
            }
            TextInputEvent::SubmittedReverse(text) => {
                cx.emit(AddressBarEvent::ForceSearch(text.clone()));
                window.blur();
            }
            TextInputEvent::SubmittedWith(text, m) => {
                cx.emit(AddressBarEvent::SubmitWith(text.clone(), *m));
                window.blur();
            }
        }
        cx.notify();
    }
}

impl Render for AddressBar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let focused = self.input.read(cx).is_focused(window);
        let cfg = crate::motion::config(cx);
        let now = std::time::Instant::now();
        let t = f32::from(focused);
        if self.focus_t.target() != t {
            self.focus_t.set_target(t, now, cfg.drive(veil_motion::Category::Hover));
        }
        if !self.focus_t.sample(now).1 {
            window.request_animation_frame();
        }
        let ft = self.focus_t.sample(now).0.clamp(0.0, 1.0);
        let p = &theme.palette;
        let tokens = crate::theme::state_tokens(&theme);
        // No edge at rest: the field is a quiet fill. Focus brings in a hairline edge (the
        // focus ring colour only after keyboard navigation).
        let edge = crate::focus_visible::field_edge(hsla(p.focus_ring), tokens.border_strong);
        let (edge, fill, height, radius, button, ring_w) = match self.skin {
            Some(s) => (s.ring, s.fill.blend(s.focus_fill.opacity(ft)), s.height, s.radius, 24.0, s.ring_w),
            None => (edge, hsla(p.field.unwrap_or(p.elevated)), OMNIBOX_H, OMNIBOX_RADIUS, BUTTON, 1.0),
        };
        let rest_edge = self.skin.map_or(gpui::transparent_black(), |s| s.rest_edge);
        let border_color = mix(rest_edge, edge, ft);
        let hover_fill = self.skin.filter(|_| !focused).map(|s| s.hover_fill);
        let hover_edge = self.skin.filter(|_| !focused && ft < 0.01).map(|s| s.hover_edge);
        let shadow = self.skin.map_or(0.0, |s| s.shadow) * ft;
        // Lip (at rest) and halo (while editing): hard-edged rings around the field, drawn as
        // borders of absolute children (placed inside the field's own border, `bw` wide).
        let bw = if ring_w > 1.5 { 2.0 } else { 1.0 };
        let mut rings: Vec<gpui::Div> = Vec::new();
        let mut shadows = Vec::new();
        if let Some(s) = self.skin {
            if s.lip.a > 0.0 && ft < 0.999 {
                // The field's outline moved 1 px down: only its bottom curve shows under the field.
                let lip = div().absolute().left(px(-bw)).right(px(-bw)).top(px(1. - bw)).bottom(px(-1. - bw)).rounded(px(radius));
                rings.push(lip.border_b_1().border_color(s.lip.opacity(s.lip.a * (1.0 - ft))));
            }
            if s.halo.a > 0.0 && ft > 0.001 {
                let w = veil_design::nero::FOCUS_HALO;
                let o = -bw - w;
                let halo = div().absolute().left(px(o)).right(px(o)).top(px(o)).bottom(px(o)).rounded(px(radius + w));
                rings.push(halo.border_3().border_color(s.halo.opacity(s.halo.a * ft))); // FOCUS_HALO wide
            }
        }
        if shadow > 0.01 {
            shadows.push(gpui::BoxShadow { color: gpui::black().opacity(shadow), offset: gpui::point(px(0.), px(2.)), blur_radius: px(10.), spread_radius: px(0.) });
        }

        // Leading site-info button: the single site-info entry point. Only real http(s)
        // pages have a panel; other pages show a static icon in the same slot so the text
        // never shifts.
        let ring = hsla(p.focus_ring);
        let (hover_bg, hover_fg) = (tokens.hover, hsla(p.text));
        let muted = hsla(p.text_muted);
        let kind = if self.hide_indicator { SiteKind::Other } else { site_kind(&self.url) };
        let (icon, icon_color, tip) = match kind {
            SiteKind::Secure => ("lock", muted, "Site information"),
            SiteKind::NotSecure => ("warning", hsla(p.danger), "Not secure  Site information"),
            SiteKind::Internal => ("info", muted, "Built-in page"),
            SiteKind::Other => ("search", muted, ""),
        };
        let site = div()
            .id("site-info")
            .flex_none()
            .w(px(button))
            .h(px(button))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(veil_design::radius::CONTROL))
            .border_1()
            .border_color(gpui::transparent_black())
            .text_color(icon_color)
            .child(crate::assets::icon(icon, ICON, icon_color));
        let site = if matches!(kind, SiteKind::Secure | SiteKind::NotSecure) {
            site.tab_index(0)
                .cursor_pointer()
                .tooltip(crate::tooltip::tooltip(tip))
                .hover(move |s| s.bg(hover_bg).text_color(hover_fg))
                .when(crate::focus_visible::keyboard(), |d| d.focus(move |s| s.border_color(ring)))
                .on_click(cx.listener(|_, _, _, cx| cx.emit(AddressBarEvent::LockClicked)))
                .on_key_down(cx.listener(|_, ev: &KeyDownEvent, _, cx| {
                    if matches!(ev.keystroke.key.as_str(), "enter" | "space") {
                        cx.stop_propagation();
                        cx.emit(AddressBarEvent::LockClicked);
                    }
                }))
                .into_any_element()
        } else if tip.is_empty() {
            site.into_any_element()
        } else {
            site.tooltip(crate::tooltip::tooltip(tip)).into_any_element()
        };

        div()
            .key_context(KEY_CONTEXT)
            .on_action(cx.listener(|this, _: &PasteAndGo, window, cx| {
                if let Some(item) = cx.read_from_clipboard() {
                    this.paste_go_task = None;
                    this.paste_and_go(item, window, cx);
                    return;
                }
                // Clipboard held by another process: retry briefly (see TextInput::paste).
                this.paste_go_task = Some(cx.spawn_in(window, async move |this, cx| {
                    for _ in 0..20 {
                        cx.background_executor().timer(std::time::Duration::from_millis(25)).await;
                        let done = this
                            .update_in(cx, |this, window, cx| match cx.read_from_clipboard() {
                                Some(item) => {
                                    this.paste_and_go(item, window, cx);
                                    true
                                }
                                None => false,
                            })
                            .unwrap_or(true);
                        if done {
                            return;
                        }
                    }
                }));
            }))
            .flex()
            .items_center()
            .gap(px(4.))
            .h(px(height))
            .w_full()
            .pl(px(4.))
            .pr(px(10.))
            .rounded(px(radius))
            .bg(fill)
            .when(!shadows.is_empty(), |d| d.shadow(shadows))
            .when(ring_w > 1.5, |d| d.border_2())
            .when(ring_w <= 1.5, |d| d.border_1())
            .border_color(border_color)
            // One hover style (GPUI allows a single one per element): fill and edge together.
            .when(hover_fill.is_some() || hover_edge.is_some(), |d| {
                d.hover(move |s| {
                    let s = match hover_fill {
                        Some(h) => s.bg(h),
                        None => s,
                    };
                    match hover_edge {
                        Some(e) => s.border_color(e),
                        None => s,
                    }
                })
            })
            .on_key_down(cx.listener(|_, ev: &KeyDownEvent, _, cx| match ev.keystroke.key.as_str() {
                "down" => cx.emit(AddressBarEvent::Nav(1)),
                "up" => cx.emit(AddressBarEvent::Nav(-1)),
                _ => {}
            }))
            .children(rings)
            .child(site)
            .child(
                div()
                    .id("address-field")
                    .flex_1()
                    .min_w_0()
                    .on_mouse_down(
                        gpui::MouseButton::Right,
                        cx.listener(|this, ev: &gpui::MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            if !this.input.read(cx).is_focused(window) {
                                this.focus(window, cx);
                            }
                            cx.emit(AddressBarEvent::ContextMenu(ev.position));
                        }),
                    )
                    .child(self.input.clone()),
            )
            .children(self.translate.filter(|_| !focused).map(|translated| {
                let fg = if translated { hsla(p.accent) } else { muted };
                let tip = if translated { "This page is translated" } else { "Translate this page" };
                let anchor = self.translate_anchor.clone();
                div()
                    .id("translate-button")
                    .relative()
                    .flex_none()
                    .w(px(button))
                    .h(px(button))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(veil_design::radius::CONTROL))
                    .border_1()
                    .border_color(gpui::transparent_black())
                    .tab_index(0)
                    .cursor_pointer()
                    .tooltip(crate::tooltip::tooltip(tip))
                    .hover(move |s| s.bg(hover_bg))
                    .when(crate::focus_visible::keyboard(), |d| d.focus(move |s| s.border_color(ring)))
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(AddressBarEvent::TranslateClicked)))
                    .on_key_down(cx.listener(|_, ev: &KeyDownEvent, _, cx| {
                        if matches!(ev.keystroke.key.as_str(), "enter" | "space") {
                            cx.stop_propagation();
                            cx.emit(AddressBarEvent::TranslateClicked);
                        }
                    }))
                    .child(crate::assets::icon("translate", ICON + 2.0, fg))
                    .child(
                        gpui::canvas(move |bounds, _, _| anchor.set(Some(bounds)), |_, _, _, _| {})
                            .absolute()
                            .top_0()
                            .left_0()
                            .size_full(),
                    )
                    .into_any_element()
            }))
    }
}

/// `a` to `b` by `t`, transparency included (`Hsla::blend` keeps `a`'s alpha).
fn mix(a: gpui::Hsla, b: gpui::Hsla, t: f32) -> gpui::Hsla {
    let (a, b): (gpui::Rgba, gpui::Rgba) = (a.into(), b.into());
    let l = |x: f32, y: f32| x + (y - x) * t;
    gpui::Rgba { r: l(a.r, b.r), g: l(a.g, b.g), b: l(a.b, b.b), a: l(a.a, b.a) }.into()
}

/// Byte range of the first case-insensitive occurrence of `query` in `label` (the part of a
/// suggestion that matches what was typed), if any.
pub(crate) fn match_range(label: &str, query: &str) -> Option<std::ops::Range<usize>> {
    let q: Vec<char> = query.trim().chars().collect();
    if q.is_empty() {
        return None;
    }
    let same = |a: char, b: char| a == b || a.to_lowercase().eq(b.to_lowercase());
    for (start, _) in label.char_indices() {
        let mut it = label[start..].char_indices();
        let mut end = start;
        let mut ok = true;
        for &qc in &q {
            match it.next() {
                Some((off, lc)) if same(lc, qc) => end = start + off + lc.len_utf8(),
                _ => {
                    ok = false;
                    break;
                }
            }
        }
        if ok {
            return Some(start..end);
        }
    }
    None
}

/// A suggestion label with the part matching the typed text emphasised.
pub(crate) fn emphasised_label(label: &str, query: &str, strong: gpui::Hsla, dim: gpui::Hsla) -> gpui::Div {
    let row = div().flex().flex_1().min_w_0().overflow_hidden().whitespace_nowrap();
    match match_range(label, query) {
        Some(r) => row
            .child(div().text_color(dim).child(gpui::SharedString::from(label[..r.start].to_owned())))
            .child(div().text_color(strong).font_weight(gpui::FontWeight::SEMIBOLD).child(gpui::SharedString::from(label[r.clone()].to_owned())))
            .child(div().text_color(dim).child(gpui::SharedString::from(label[r.end..].to_owned()))),
        None => row.child(div().child(gpui::SharedString::from(label.to_owned()))),
    }
}

#[cfg(test)]
mod suggestion_tests {
    use super::match_range;

    #[test]
    fn matched_part() {
        assert_eq!(match_range("rustdesk", "rust"), Some(0..4));
        assert_eq!(match_range("My Rust lang", "rust"), Some(3..7));
        assert_eq!(match_range("Ünï café", "CAFÉ"), Some(6..11));
        assert_eq!(match_range("abc", "xyz"), None);
        assert_eq!(match_range("abc", "  "), None);
        assert_eq!(match_range("ab", "abc"), None);
    }
}

#[cfg(test)]
mod host_only_tests {
    use super::host_only;

    fn text(url: &str) -> Option<String> {
        host_only(url).map(|v| v.into_iter().map(|s| s.text).collect())
    }

    #[test]
    fn host_without_scheme_www_and_path() {
        assert_eq!(text("https://www.example.com/a/b?c#d").as_deref(), Some("example.com"));
        assert_eq!(text("http://localhost:8080/x").as_deref(), Some("localhost:8080"));
        assert_eq!(text("https://en.wikipedia.org/wiki/Typography").as_deref(), Some("en.wikipedia.org"));
    }

    #[test]
    fn userinfo_and_other_schemes_keep_the_full_form() {
        assert_eq!(text("https://paypal.com@evil.example/"), None);
        assert_eq!(text("unlisted://settings/general"), None);
        assert_eq!(text("file:///C:/a.html"), None);
        assert_eq!(text("not a url"), None);
    }
}
