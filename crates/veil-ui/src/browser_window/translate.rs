//! Page translation (D-036), window side: the per-tab offer, the address-bar button and the
//! translate bubble.
//!
//! When a web page finishes loading (and "Offer to translate" is on) the engine reads its
//! declared language and a text sample (`DetectLanguage`); `veil_translate::detect` decides the
//! language here. A page in another language than the target gets the 文A button in the address
//! field; the bubble shows the two languages, what a translation needs (a language pack to
//! download, or Google receiving the address) and runs it. Translating on this computer goes
//! through `TranslatePage`, Google through its web proxy in the same tab.

use std::rc::Rc;

use gpui::{AnyElement, App, InteractiveElement, IntoElement, ParentElement, SharedString, Styled, Window, canvas, div, px};
use veil_core::settings::TranslateEngine;
use veil_engine::{EngineCommand, EngineEvent, TranslateStatus};

use super::overlays::{self, Surface};
use super::shell::overlay::{Geometry, Kind, OpenSpec, Rect};
use super::*;
use crate::settings_window::settings::controls::{Act, ButtonKind, Pal, button, note, segmented};
use crate::theme::ThemeExt;
use crate::translate::{self as tr, Pack};

/// What the tab's translation is doing.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum TrStatus {
    /// Offered (or shown in the original again).
    Offer,
    /// Waiting for a language pack download.
    Downloading,
    Working { done: usize, total: usize },
    Translated,
    Failed(String),
}

/// A page in another language (D-036).
#[derive(Clone, Debug)]
pub(crate) struct TabTranslate {
    pub view: ViewId,
    pub url: String,
    pub from: String,
    pub to: String,
    pub status: TrStatus,
}

/// Bubble width.
const BUBBLE_W: f32 = 340.0;

#[derive(Clone, Copy)]
enum TrAction {
    Translate,
    ShowOriginal,
    CancelDownload,
    NeverLanguage,
    NeverSite,
    Settings,
    Close,
}

impl BrowserWindow {
    /// Translation events; true when the event is consumed.
    pub(super) fn translate_event(&mut self, event: &EngineEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match event {
            EngineEvent::LoadingStateChanged { id, loading: true, .. } => {
                // A new document: its translation (if any) is gone.
                if let Some(tab) = self.model.tab_by_view(*id).map(|t| t.id)
                    && self.translate.remove(&tab).is_some()
                {
                    if self.model.active_id() == Some(tab) {
                        self.close_translate(window, cx);
                    }
                    cx.notify();
                }
                false
            }
            EngineEvent::LoadingStateChanged { id, loading: false, .. } => {
                let st = app::settings(cx);
                let usable = st.translate.offer && (st.translate.engine == TranslateEngine::Google || tr::local_available(cx));
                if usable
                    && let Some(t) = self.model.tab_by_view(*id).filter(|t| is_http(&t.url))
                    && !self.translate.contains_key(&t.id)
                {
                    self.engine.send(EngineCommand::DetectLanguage(*id));
                }
                false
            }
            EngineEvent::PageLanguage { id, url, declared, sample } => {
                self.on_page_language(*id, url, declared, sample, cx);
                true
            }
            EngineEvent::TranslateStatus { id, status } => {
                let Some(tab) = self.model.tab_by_view(*id).map(|t| t.id) else { return true };
                if let Some(e) = self.translate.get_mut(&tab) {
                    e.status = match status {
                        TranslateStatus::Working { done, total } => TrStatus::Working { done: *done, total: *total },
                        TranslateStatus::Done => TrStatus::Translated,
                        TranslateStatus::Original => TrStatus::Offer,
                        TranslateStatus::Empty => TrStatus::Failed("There is no text to translate on this page.".into()),
                        TranslateStatus::Failed(why) => TrStatus::Failed(why.clone()),
                    };
                    cx.notify();
                }
                true
            }
            _ => false,
        }
    }

    fn on_page_language(&mut self, view: ViewId, url: &str, declared: &str, sample: &str, cx: &mut Context<Self>) {
        let Some(tab) = self.model.tab_by_view(view).filter(|t| t.url == url).map(|t| t.id) else { return };
        if self.translate.contains_key(&tab) {
            return;
        }
        let st = app::settings(cx).clone();
        let Some(from) = veil_translate::detect(Some(declared).filter(|d| !d.is_empty()), sample) else { return };
        let to = tr::target(&st);
        if from == to || st.translate.never_languages.contains(&from) {
            return;
        }
        if crate::site_info::host_of(url).is_some_and(|h| st.translate.site_excluded(&h)) {
            return;
        }
        // On this computer only languages with a route; Google takes any.
        if st.translate.engine == TranslateEngine::Local && Pack::new(&from, &to).is_none() {
            return;
        }
        tracing::debug!(target: "veil_ui::translate", ?view, from, to, "page in another language");
        self.translate.insert(tab, TabTranslate { view, url: url.to_owned(), from, to, status: TrStatus::Offer });
        cx.notify();
    }

    /// The address-bar button's state for the active tab (called while rendering).
    pub(super) fn sync_translate_button(&mut self, cx: &mut Context<Self>) {
        let state = self
            .model
            .active()
            .filter(|t| t.route.is_none() && t.load_error.is_none())
            .and_then(|t| self.translate.get(&t.id).filter(|e| e.url == t.url))
            .map(|e| matches!(e.status, TrStatus::Translated | TrStatus::Working { .. }));
        self.address.update(cx, |a, cx| a.set_translate(state, cx));
    }

    fn active_translate(&self) -> Option<(TabId, TabTranslate)> {
        let t = self.model.active()?;
        self.translate.get(&t.id).filter(|e| e.url == t.url).map(|e| (t.id, e.clone()))
    }

    pub(super) fn toggle_translate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.close_surface(Surface::Translate, true, window, cx) {
            return;
        }
        if self.active_translate().is_none() {
            return;
        }
        crate::tooltip::dismiss(cx);
        let anchor = self.address.read(cx).translate_anchor.get().or(self.addr_anchor.get());
        let a = anchor.map_or(Rect::new(0.0, 0.0, 0.0, 0.0), overlays::rect_of);
        let left = (a.right() - BUBBLE_W).max(4.0);
        let spec = OpenSpec::new(Kind::Popover, Geometry::Fixed(Rect::new(left, a.bottom() + 6.0, 0.0, 0.0)))
            .trigger(overlays::TRIG_TRANSLATE, Some(a));
        self.open_overlay(Surface::Translate, spec, window, cx);
        self.translate_open = true;
        cx.notify();
    }

    fn close_translate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.close_surface(Surface::Translate, false, window, cx) && std::mem::take(&mut self.translate_open) {
            cx.notify();
        }
    }

    fn translate_action(&mut self, action: TrAction, window: &mut Window, cx: &mut Context<Self>) {
        let Some((tab, e)) = self.active_translate() else {
            self.close_translate(window, cx);
            return;
        };
        let set_status = |this: &mut Self, s: TrStatus| {
            if let Some(e) = this.translate.get_mut(&tab) {
                e.status = s;
            }
        };
        match action {
            TrAction::Translate => {
                if app::settings(cx).translate.engine == TranslateEngine::Google {
                    // The proxy page is a new document: the tab's offer ends with it.
                    let url = tr::google_url(&e.url, &e.to);
                    self.close_translate(window, cx);
                    let cmds = self.model.navigate_active(&url);
                    self.send(cmds);
                    self.model_changed(window, cx);
                    return;
                }
                let Some(pack) = Pack::new(&e.from, &e.to) else { return };
                let (missing, _) = pack.missing(cx);
                if missing.is_empty() {
                    self.engine.send(EngineCommand::TranslatePage { id: e.view, models: pack.engine_models() });
                    set_status(self, TrStatus::Working { done: 0, total: 0 });
                } else {
                    tr::download(cx, &pack);
                    set_status(self, TrStatus::Downloading);
                }
            }
            TrAction::ShowOriginal => {
                self.engine.send(EngineCommand::ShowOriginal(e.view));
                set_status(self, TrStatus::Offer);
            }
            TrAction::CancelDownload => {
                if let Some(pack) = Pack::new(&e.from, &e.to) {
                    tr::cancel_download(cx, &pack.key());
                }
                set_status(self, TrStatus::Offer);
            }
            TrAction::NeverLanguage => {
                let lang = e.from.clone();
                app::update_settings(cx, move |s| {
                    if !s.translate.never_languages.contains(&lang) {
                        s.translate.never_languages.push(lang);
                    }
                });
                self.translate.retain(|_, t| t.from != e.from || t.status != TrStatus::Offer);
                self.close_translate(window, cx);
            }
            TrAction::NeverSite => {
                if let Some(host) = crate::site_info::host_of(&e.url) {
                    let h = host.clone();
                    app::update_settings(cx, move |s| s.translate.never_sites.push(h));
                }
                if e.status == TrStatus::Offer {
                    self.translate.remove(&tab);
                }
                self.close_translate(window, cx);
            }
            TrAction::Settings => {
                self.close_translate(window, cx);
                self.run(Cmd::OpenSettings, window, cx);
            }
            TrAction::Close => self.close_translate(window, cx),
        }
        cx.notify();
    }

    /// A language pack download ended (`crate::translate::download`).
    pub(crate) fn translate_pack_ready(&mut self, key: &str, ok: bool, cx: &mut Context<Self>) {
        let mut start = Vec::new();
        for e in self.translate.values_mut().filter(|e| e.status == TrStatus::Downloading) {
            let Some(pack) = Pack::new(&e.from, &e.to).filter(|p| p.key() == key) else { continue };
            if ok {
                e.status = TrStatus::Working { done: 0, total: 0 };
                start.push(EngineCommand::TranslatePage { id: e.view, models: pack.engine_models() });
            } else {
                e.status = match tr::download_error(cx, key) {
                    Some(why) => TrStatus::Failed(format!("The language pack could not be downloaded: {why}")),
                    None => TrStatus::Offer,
                };
            }
        }
        self.send(start);
        cx.notify();
    }

    /// Test state: the active tab's translation and the address-bar button (window px).
    #[cfg(feature = "ui-test-hooks")]
    pub(super) fn translate_test_state(&self, cx: &App) -> serde_json::Value {
        let e = self.active_translate().map(|(_, e)| e);
        let button = self.address.read(cx).translate_anchor.get().map(|b| {
            vec![f32::from(b.origin.x), f32::from(b.origin.y), f32::from(b.size.width), f32::from(b.size.height)]
        });
        serde_json::json!({
            "from": e.as_ref().map(|e| e.from.clone()),
            "to": e.as_ref().map(|e| e.to.clone()),
            "status": e.as_ref().map(|e| format!("{:?}", e.status)),
            "button": button,
            "bubble": self.translate_open,
            "local": tr::local_available(cx),
        })
    }

    /// `el` with a shell test probe over it (nothing without test hooks).
    fn tr_probed(&self, name: &'static str, el: impl IntoElement) -> AnyElement {
        div().relative().flex_none().child(el).children(self.probe(name)).into_any_element()
    }

    fn tr_act(cx: &mut Context<Self>, action: TrAction) -> Act {
        let weak = cx.entity().downgrade();
        Rc::new(move |window: &mut Window, cx: &mut App| {
            let _ = weak.update(cx, |this, cx| this.translate_action(action, window, cx));
        })
    }

    /// The bubble, under the translate button.
    pub(super) fn translate_overlay(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.translate_open {
            return None;
        }
        let (_, e) = self.active_translate()?;
        let theme = cx.theme().clone();
        let p = Pal::new(&theme);
        let surface = crate::theme::hsla(theme.palette.surface);
        let st = app::settings(cx).clone();
        let google = st.translate.engine == TranslateEngine::Google;
        let (from_name, to_name) = (veil_translate::name(&e.from), veil_translate::name(&e.to));
        let pack = Pack::new(&e.from, &e.to);
        let key = pack.as_ref().map(Pack::key).unwrap_or_default();

        let anchor = self.address.read(cx).translate_anchor.get().or(self.addr_anchor.get());
        let (top, left) = anchor.map_or((60.0, 200.0), |b| (f32::from(b.bottom()) + 6.0, (f32::from(b.right()) - BUBBLE_W).max(4.0)));

        // Header: what this is and a close button.
        let close = div()
            .id("translate-close")
            .size(px(24.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(p.r_btn))
            .hover(|s| s.bg(p.st.hover))
            .cursor_pointer()
            .child(crate::assets::icon("close", 14., p.text2))
            .on_click({
                let a = Self::tr_act(cx, TrAction::Close);
                move |_, window, cx| a(window, cx)
            });
        let header = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(crate::assets::icon("translate", 16., p.text))
            .child(div().flex_1().font_weight(gpui::FontWeight::SEMIBOLD).child("Translate this page"))
            .child(close);

        // The two languages: the page as it was, the page translated.
        let showing_translation = matches!(e.status, TrStatus::Translated | TrStatus::Working { .. } | TrStatus::Downloading);
        let tabs = segmented(
            "translate-tabs",
            &[from_name, to_name],
            usize::from(showing_translation),
            !matches!(e.status, TrStatus::Downloading),
            (BUBBLE_W - 32.0 - 4.0) / 2.0,
            &p,
            vec![
                Self::tr_act(cx, if showing_translation { TrAction::ShowOriginal } else { TrAction::Close }),
                Self::tr_act(cx, if showing_translation { TrAction::Close } else { TrAction::Translate }),
            ],
        );

        // What happens, and the one action that does it.
        let progress = |f: f32| {
            div()
                .w_full()
                .h(px(4.))
                .rounded_full()
                .bg(p.border)
                .child(div().h_full().rounded_full().bg(p.accent).w(gpui::relative(f.clamp(0.02, 1.0))))
        };
        let mut body = div().flex().flex_col().gap(px(10.));
        match &e.status {
            TrStatus::Offer if google => {
                body = body
                    .child(note("Google Translate opens this page through Google's servers: Google receives its address and content.", &p))
                    .child(self.tr_probed("translate-go", button("translate-go", "Translate with Google", ButtonKind::Primary, true, &p, Self::tr_act(cx, TrAction::Translate))));
            }
            TrStatus::Offer => {
                let (missing, size) = pack.as_ref().map(|pk| pk.missing(cx)).unwrap_or_default();
                if missing.is_empty() {
                    body = body
                        .child(note("Translated on this computer: the page's text does not leave it.", &p))
                        .child(self.tr_probed("translate-go", button("translate-go", "Translate", ButtonKind::Primary, true, &p, Self::tr_act(cx, TrAction::Translate))));
                } else {
                    let names: Vec<String> =
                        missing.iter().map(|m| format!("{} \u{2192} {}", veil_translate::name(&m.from), veil_translate::name(&m.to))).collect();
                    let what = if names.len() == 1 { "language pack" } else { "language packs" };
                    body = body
                        .child(note(
                            format!(
                                "Needs the {} {what} (about {}). Unlisted downloads it once from Mozilla's model storage; then pages are translated on this computer and their text does not leave it.",
                                names.join(" and "),
                                tr::size_label(size)
                            ),
                            &p,
                        ))
                        .child(self.tr_probed("translate-go", button("translate-go", "Download and translate", ButtonKind::Primary, true, &p, Self::tr_act(cx, TrAction::Translate))));
                }
            }
            TrStatus::Downloading => {
                let f = tr::downloading(cx, &key).unwrap_or(0.0);
                body = body
                    .child(div().text_color(p.text2).child(SharedString::from(format!("Downloading the language pack\u{2026} {:.0}%", f * 100.0))))
                    .child(progress(f))
                    .child(button("translate-cancel", "Cancel", ButtonKind::Normal, true, &p, Self::tr_act(cx, TrAction::CancelDownload)));
            }
            TrStatus::Working { done, total } => {
                let f = if *total > 0 { *done as f32 / *total as f32 } else { 0.0 };
                let label = if *total > 0 { format!("Translating\u{2026} {done} of {total}") } else { "Starting the translation\u{2026}".to_owned() };
                body = body
                    .child(div().text_color(p.text2).child(SharedString::from(label)))
                    .child(progress(f))
                    .child(self.tr_probed("translate-original", button("translate-original", "Show original", ButtonKind::Normal, true, &p, Self::tr_act(cx, TrAction::ShowOriginal))));
            }
            TrStatus::Translated => {
                body = body
                    .child(note(format!("Translated from {from_name} to {to_name} on this computer."), &p))
                    .child(self.tr_probed("translate-original", button("translate-original", "Show original", ButtonKind::Normal, true, &p, Self::tr_act(cx, TrAction::ShowOriginal))));
            }
            TrStatus::Failed(why) => {
                body = body
                    .child(div().text_color(p.danger).child(SharedString::from(why.clone())))
                    .child(self.tr_probed("translate-go", button("translate-go", "Try again", ButtonKind::Normal, true, &p, Self::tr_act(cx, TrAction::Translate))));
            }
        }

        // Never-translate choices and the settings.
        let link = |id: &'static str, label: String, act: Act| {
            let hover = p.st.hover;
            div()
                .id(id)
                .px(px(8.))
                .py(px(4.))
                .rounded(px(p.r_btn))
                .text_size(px(veil_design::type_scale::SM))
                .text_color(p.text2)
                .cursor_pointer()
                .hover(move |s| s.bg(hover))
                .child(SharedString::from(label))
                .on_click(move |_, window, cx| act(window, cx))
        };
        let host = crate::site_info::host_of(&e.url).unwrap_or_default();
        let footer = div()
            .flex()
            .flex_wrap()
            .gap(px(4.))
            .pt(px(8.))
            .border_t_1()
            .border_color(p.border)
            .child(self.tr_probed("translate-never-language", link("translate-never-language", format!("Never translate {from_name}"), Self::tr_act(cx, TrAction::NeverLanguage))))
            .child(self.tr_probed("translate-never-site", link("translate-never-site", format!("Never translate {host}"), Self::tr_act(cx, TrAction::NeverSite))))
            .child(link("translate-settings", "Settings".to_owned(), Self::tr_act(cx, TrAction::Settings)));

        let weak = cx.entity().downgrade();
        let measure = canvas(move |bounds, _, cx| overlays::report_overlay(&weak, Surface::Translate, bounds, cx), |_, _, _, _| {})
            .absolute()
            .size_full()
            .top_0()
            .left_0();
        let dark = theme.appearance == veil_design::Appearance::Dark;
        let shadow = gpui::BoxShadow {
            color: gpui::black().opacity(if dark { 0.35 } else { 0.14 }),
            offset: gpui::point(px(0.), px(2.)),
            blur_radius: px(8.),
            spread_radius: px(0.),
        };
        let panel = div()
            .id("translate-bubble")
            .relative()
            .w(px(BUBBLE_W))
            .flex()
            .flex_col()
            .gap(px(14.))
            .p(px(16.))
            .rounded(px(veil_design::renaissance::metrics::RADIUS_LG))
            .border_1()
            .border_color(p.border)
            .shadow(vec![shadow])
            .bg(surface)
            .text_size(px(p.size))
            .text_color(p.text)
            .occlude()
            .child(header)
            .child(self.tr_probed("translate-tabs", tabs))
            .child(body)
            .child(footer)
            .child(measure);
        Some(div().absolute().top(px(top)).left(px(left)).child(panel).into_any_element())
    }
}
