//! Reader mode (D-030): the active tab's article as plain text with adjustable typography.
//!
//! The page's current document comes from the engine (`GetPageSource`: the live DOM is
//! serialized, nothing is fetched again) and `veil_reader::extract` runs off the UI thread. A
//! page is checked once it finishes loading in the active tab, so the toolbar offers the reader
//! button only when an article was found; F9, Ctrl+Alt+R and the command bar ask again at any
//! time (a page that builds its text late). While reader view is shown the tab's engine view is
//! hidden and this native page takes its place; the button again, F9, "Show original page" or
//! a navigation return to the page. Text only: images, video, links and layout are left out.

use gpui::ScrollHandle;
use veil_core::settings::{ReaderFont, ReaderSettings, ReaderTheme, ReaderWidth};
use veil_reader::{Article, Block};

use super::*;

/// What is known about one tab's page.
pub(in crate::browser_window) struct ReaderDoc {
    /// The tab's URL when the document was asked for; another URL drops the entry.
    url: String,
    /// `None` until the answer arrives, or when the page has no article.
    article: Option<Rc<Article>>,
    pending: bool,
    /// Show the reader as soon as the pending answer has an article.
    open_when_ready: bool,
    shown: bool,
    /// Ignores a late answer to an earlier request.
    seq: u64,
    scroll: ScrollHandle,
}

/// Reader page colours.
struct Paper {
    bg: Hsla,
    text: Hsla,
    text2: Hsla,
    line: Hsla,
    code: Hsla,
}

fn paper(theme: ReaderTheme, dark_ui: bool) -> Paper {
    let dark = match theme {
        ReaderTheme::Auto => dark_ui,
        ReaderTheme::Dark => true,
        ReaderTheme::Light | ReaderTheme::Sepia => false,
    };
    let (bg, text, text2) = match (theme, dark) {
        (ReaderTheme::Sepia, _) => (0xF4ECD8, 0x3B2F21, 0x6E5E49),
        (_, true) => (0x1C1C1E, 0xE6E4DF, 0xA3A09A),
        (_, false) => (0xFBFBF8, 0x1F1F1F, 0x5F5E5A),
    };
    let text: Hsla = gpui::rgb(text).into();
    Paper { bg: gpui::rgb(bg).into(), text, text2: gpui::rgb(text2).into(), line: text.opacity(0.14), code: text.opacity(0.06) }
}

/// Web pages and local files (a saved page) can be read; internal pages cannot.
pub(in crate::browser_window) fn readable_url(url: &str) -> bool {
    is_http(url) || url.get(..7).is_some_and(|s| s.eq_ignore_ascii_case("file://"))
}

fn column_width(w: ReaderWidth) -> f32 {
    match w {
        ReaderWidth::Narrow => 560.0,
        ReaderWidth::Medium => 680.0,
        ReaderWidth::Wide => 820.0,
    }
}

fn host_of(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host = authority.rsplit('@').next().unwrap_or_default();
    let host = if host.starts_with('[') { host } else { host.split(':').next().unwrap_or_default() };
    host.trim_start_matches("www.").to_owned()
}

impl BrowserWindow {
    fn reader_doc(&self) -> Option<&ReaderDoc> {
        let t = self.model.active()?;
        self.reader.get(&t.id).filter(|d| d.url == t.url)
    }

    /// The active tab shows its reader view.
    pub(in crate::browser_window) fn reader_shown(&self) -> bool {
        self.model.active().is_some_and(|t| t.view.is_some() && !t.crashed && t.load_error.is_none())
            && self.reader_doc().is_some_and(|d| d.shown && d.article.is_some())
    }

    #[cfg(feature = "ui-test-hooks")]
    pub(in crate::browser_window) fn reader_test_state(&self, window: &Window, cx: &App) -> serde_json::Value {
        let d = self.reader_doc();
        let s = app::settings(cx).reader;
        serde_json::json!({
            "settings": format!("{}/{:?}/{:?}/{:?}", s.size, s.font, s.width, s.theme),
            "shown": self.reader_shown(),
            "available": self.reader_available(),
            "pending": d.is_some_and(|d| d.pending),
            "blocks": d.and_then(|d| d.article.as_ref()).map(|a| a.blocks.len()),
            "title": d.and_then(|d| d.article.as_ref()).map(|a| a.title.clone()),
            "scroll_y": d.map(|d| -f32::from(d.scroll.offset().y)),
            "focused": self.reader_focus.is_focused(window),
        })
    }

    /// An article was found on the active page (the toolbar button is offered).
    pub(in crate::browser_window) fn reader_available(&self) -> bool {
        self.reader_doc().is_some_and(|d| d.article.is_some())
    }

    /// F9 / Ctrl+Alt+R / the toolbar button / the command bar.
    pub(in crate::browser_window) fn reader_toggle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(t) = self.model.active() else { return };
        let (id, url, view) = (t.id, t.url.clone(), t.view);
        if let Some(d) = self.reader.get_mut(&id).filter(|d| d.url == url) {
            if d.shown {
                d.shown = false;
                self.refresh(window, cx);
                self.focus_user(Region::Content, window, cx);
                return;
            }
            if d.pending {
                d.open_when_ready = true;
                return;
            }
            if d.article.is_some() {
                d.shown = true;
                d.scroll.set_offset(gpui::point(px(0.), px(0.)));
                self.reader_opened(window, cx);
                return;
            }
        }
        if view.is_none() || !readable_url(&url) {
            crate::toast::show(cx, "Reader view works on web pages only", crate::toast::ToastKind::Info, None);
            return;
        }
        self.reader_request(id, true);
    }

    /// Asks the engine for the tab's document.
    fn reader_request(&mut self, tab: TabId, open: bool) {
        let Some(t) = self.model.tab(tab) else { return };
        let Some(view) = t.view else { return };
        self.reader_seq += 1;
        self.reader.insert(
            tab,
            ReaderDoc {
                url: t.url.clone(),
                article: None,
                pending: true,
                open_when_ready: open,
                shown: false,
                seq: self.reader_seq,
                scroll: ScrollHandle::new(),
            },
        );
        self.engine.send(EngineCommand::GetPageSource(view));
    }

    /// After a page finished loading in the active tab, or another tab became active: check
    /// once whether the page has an article (local work only: the engine serializes the page
    /// it already has, the extraction runs in the background).
    pub(in crate::browser_window) fn reader_probe(&mut self) {
        let Some(t) = self.model.active() else { return };
        if t.loading || t.crashed || t.load_error.is_some() || t.view.is_none() || !readable_url(&t.url) {
            return;
        }
        if self.reader.get(&t.id).is_some_and(|d| d.url == t.url) {
            return;
        }
        let id = t.id;
        self.reader_request(id, false);
    }

    /// Drops entries of closed tabs and of tabs that moved to another page (which also ends
    /// their reader view).
    pub(in crate::browser_window) fn reader_retain(&mut self) {
        let model = &self.model;
        self.reader.retain(|id, d| model.tab(*id).is_some_and(|t| t.url == d.url));
    }

    /// `PageSource`: extract in the background, then show or remember the result.
    pub(in crate::browser_window) fn on_page_source(
        &mut self,
        view: ViewId,
        url: &str,
        html: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.model.tab_by_view(view).map(|t| t.id) else { return };
        let Some(d) = self.reader.get_mut(&tab).filter(|d| d.pending) else { return };
        if d.url != url {
            // The page moved on between the request and the answer.
            let open = d.open_when_ready;
            self.reader.remove(&tab);
            if open {
                crate::toast::show(cx, "The page changed; try reader view again", crate::toast::ToastKind::Info, None);
            }
            return;
        }
        let seq = d.seq;
        cx.spawn_in(window, async move |this, cx| {
            let article = cx.background_executor().spawn(async move { veil_reader::extract(&html) }).await;
            let _ = this.update_in(cx, |this, window, cx| this.reader_ready(tab, seq, article, window, cx));
        })
        .detach();
    }

    fn reader_ready(&mut self, tab: TabId, seq: u64, article: Option<Article>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = self.reader.get_mut(&tab).filter(|d| d.seq == seq) else { return };
        d.pending = false;
        let found = article.is_some();
        d.article = article.map(Rc::new);
        let open = std::mem::take(&mut d.open_when_ready);
        if open && found && self.model.active_id() == Some(tab) {
            d.shown = true;
            self.reader_opened(window, cx);
        } else if open && !found {
            crate::toast::show(cx, "No article found on this page", crate::toast::ToastKind::Info, None);
        }
        cx.notify();
    }

    fn reader_opened(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.refresh(window, cx);
        self.focus_user(Region::Content, window, cx);
    }

    /// Keyboard focus for the reader page (scrolling keys).
    pub(in crate::browser_window) fn reader_focus_now(&mut self, window: &mut Window) {
        if let Some(v) = self.model.active().and_then(|t| t.view) {
            self.engine.send(EngineCommand::Blur(v));
        }
        crate::platform::focus_window(self.hwnd);
        window.focus(&self.reader_focus);
    }

    fn reader_set(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut ReaderSettings)) {
        app::update_settings(cx, |s| f(&mut s.reader));
        cx.notify();
    }

    fn reader_scroll_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = self.reader_doc() else { return };
        let page = f32::from(window.viewport_size().height) * 0.85;
        let line = 48.0;
        let k = &ev.keystroke;
        if k.modifiers.control || k.modifiers.alt || k.modifiers.platform {
            return;
        }
        let delta = match k.key.as_str() {
            "down" => line,
            "up" => -line,
            "pagedown" => page,
            "pageup" => -page,
            "space" if k.modifiers.shift => -page,
            "space" => page,
            "home" => f32::MIN,
            "end" => f32::MAX,
            _ => return,
        };
        let max = f32::from(d.scroll.max_offset().height);
        let y = (-f32::from(d.scroll.offset().y) + delta).clamp(0.0, max.max(0.0));
        d.scroll.set_offset(gpui::point(px(0.), px(-y)));
        cx.stop_propagation();
        cx.notify();
    }

    /// The reader page (the active tab's `Page::Reader`).
    pub(in crate::browser_window) fn render_reader(&mut self, c: &Colors, cx: &mut Context<Self>) -> AnyElement {
        let Some(d) = self.reader_doc() else { return native_page(c).into_any_element() };
        let Some(article) = d.article.clone() else { return native_page(c).into_any_element() };
        let scroll = d.scroll.clone();
        let host = host_of(&d.url);
        let s = app::settings(cx).reader;
        let p = paper(s.theme, c.dark);
        let ui_font = super::super::shell::ui_font(&cx.theme().typography.ui_font);
        let body_font: SharedString = match s.font {
            ReaderFont::Serif => "Georgia".into(),
            ReaderFont::Sans => ui_font.clone(),
        };
        let size = f32::from(s.size);

        let bar = self.reader_bar(&s, &p, &ui_font, cx);
        let mut col = div().w_full().max_w(px(column_width(s.width))).flex().flex_col().text_color(p.text).font_family(body_font.clone());

        // Header: site, title, byline and reading time.
        let site = article.site_name.clone().unwrap_or(host);
        if !site.is_empty() {
            col = col.child(div().font_family(ui_font.clone()).text_size(px(13.0)).text_color(p.text2).mb(px(10.0)).child(site));
        }
        if !article.title.is_empty() {
            col = col.child(
                div()
                    .text_size(px((size * 1.75).round()))
                    .line_height(relative(1.2))
                    .font_weight(FontWeight::BOLD)
                    .mb(px(12.0))
                    .child(article.title.clone()),
            );
        }
        let minutes = article.minutes();
        let mut meta = format!("{minutes} min read");
        if let Some(by) = &article.byline {
            meta = format!("{by} \u{00b7} {meta}");
        }
        col = col.child(
            div()
                .font_family(ui_font.clone())
                .text_size(px(13.0))
                .text_color(p.text2)
                .pb(px(20.0))
                .mb(px(24.0))
                .border_b_1()
                .border_color(p.line)
                .child(meta),
        );

        // Body.
        let mut number = 0usize;
        for b in article.blocks.iter() {
            if !matches!(b, Block::ListItem { ordered: true, .. }) {
                number = 0;
            }
            let el = match b {
                Block::Heading { level, text } => {
                    let scale = match level {
                        1 => 1.5,
                        2 => 1.3,
                        3 => 1.15,
                        _ => 1.0,
                    };
                    div()
                        .text_size(px((size * scale).round()))
                        .line_height(relative(1.3))
                        .font_weight(FontWeight::BOLD)
                        .mt(px(size * 0.8))
                        .mb(px(size * 0.5))
                        .child(text.clone())
                }
                Block::Paragraph(text) => {
                    div().text_size(px(size)).line_height(relative(1.65)).mb(px(size * 0.9)).child(text.clone())
                }
                Block::ListItem { ordered, text } => {
                    let marker: SharedString = if *ordered {
                        number += 1;
                        format!("{number}.").into()
                    } else {
                        "\u{2022}".into()
                    };
                    div()
                        .flex()
                        .text_size(px(size))
                        .line_height(relative(1.6))
                        .mb(px(size * 0.35))
                        .child(div().w(px(size * 1.6)).flex_none().text_color(p.text2).child(marker))
                        .child(div().flex_1().min_w_0().child(text.clone()))
                }
                Block::Quote(text) => div()
                    .text_size(px(size))
                    .line_height(relative(1.6))
                    .italic()
                    .text_color(p.text2)
                    .border_l_2()
                    .border_color(p.line)
                    .pl(px(size))
                    .mb(px(size * 0.9))
                    .child(text.clone()),
                Block::Code(text) => div()
                    .font_family(c.mono.clone())
                    .text_size(px((size * 0.8).round()))
                    .line_height(relative(1.5))
                    .bg(p.code)
                    .rounded(px(6.0))
                    .p(px(12.0))
                    .mb(px(size * 0.9))
                    .child(text.clone()),
            };
            col = col.child(el);
        }

        // What reader view leaves out, and the way back.
        col = col.child(
            div()
                .mt(px(32.0))
                .pt(px(16.0))
                .border_t_1()
                .border_color(p.line)
                .flex()
                .items_center()
                .gap(px(12.0))
                .font_family(ui_font.clone())
                .text_size(px(13.0))
                .text_color(p.text2)
                .child(div().flex_1().child("Reader view shows the page's text only: images, videos, links and layout are left out."))
                .child(reader_pill("reader-original", "Show original page".into(), false, &p, cx.listener(|this, _, window, cx| this.reader_toggle(window, cx)))),
        );

        div()
            .id("reader-page")
            .absolute()
            .inset_0()
            .bg(p.bg)
            .flex()
            .flex_col()
            .track_focus(&self.reader_focus)
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| this.reader_scroll_key(ev, window, cx)))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, _| this.reader_focus_now(window)))
            .child(bar)
            .child(
                div()
                    .id("reader-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&scroll)
                    .child(div().w_full().flex().justify_center().px(px(32.0)).pt(px(16.0)).pb(px(96.0)).child(col)),
            )
            .into_any_element()
    }

    /// Typography controls: smaller / larger text, typeface, column width, colours, exit.
    fn reader_bar(&self, s: &ReaderSettings, p: &Paper, ui_font: &SharedString, cx: &mut Context<Self>) -> Div {
        let size = s.size;
        let smaller = reader_pill(
            "reader-smaller",
            "A\u{2212}".into(),
            false,
            p,
            cx.listener(move |this, _, _, cx| this.reader_set(cx, |r| r.size = size.saturating_sub(1).max(*ReaderSettings::SIZES.start()))),
        )
        .when(size <= *ReaderSettings::SIZES.start(), |d| d.opacity(0.4));
        let larger = reader_pill(
            "reader-larger",
            "A+".into(),
            false,
            p,
            cx.listener(move |this, _, _, cx| this.reader_set(cx, |r| r.size = (size + 1).min(*ReaderSettings::SIZES.end()))),
        )
        .when(size >= *ReaderSettings::SIZES.end(), |d| d.opacity(0.4));
        let font = |f: ReaderFont, label: &'static str, id: &'static str| {
            reader_pill(id, label.into(), s.font == f, p, cx.listener(move |this, _, _, cx| this.reader_set(cx, |r| r.font = f)))
        };
        let width = |w: ReaderWidth, label: &'static str, id: &'static str| {
            reader_pill(id, label.into(), s.width == w, p, cx.listener(move |this, _, _, cx| this.reader_set(cx, |r| r.width = w)))
        };
        let theme = |t: ReaderTheme, label: &'static str, id: &'static str| {
            reader_pill(id, label.into(), s.theme == t, p, cx.listener(move |this, _, _, cx| this.reader_set(cx, |r| r.theme = t)))
        };
        let sep = || div().w(px(1.0)).h(px(16.0)).mx(px(6.0)).bg(p.line);
        div()
            .flex_none()
            .h(px(44.0))
            .w_full()
            .flex()
            .items_center()
            .justify_center()
            .gap(px(2.0))
            .px(px(12.0))
            .border_b_1()
            .border_color(p.line)
            .font_family(ui_font.clone())
            .text_size(px(12.0))
            .text_color(p.text2)
            .child(smaller)
            .child(div().w(px(28.0)).text_center().child(format!("{size}")))
            .child(larger)
            .child(sep())
            .child(font(ReaderFont::Serif, "Serif", "reader-serif"))
            .child(font(ReaderFont::Sans, "Sans", "reader-sans"))
            .child(sep())
            .child(width(ReaderWidth::Narrow, "Narrow", "reader-narrow"))
            .child(width(ReaderWidth::Medium, "Medium", "reader-medium"))
            .child(width(ReaderWidth::Wide, "Wide", "reader-wide"))
            .child(sep())
            .child(theme(ReaderTheme::Auto, "Auto", "reader-auto"))
            .child(theme(ReaderTheme::Light, "Light", "reader-light"))
            .child(theme(ReaderTheme::Sepia, "Sepia", "reader-sepia"))
            .child(theme(ReaderTheme::Dark, "Dark", "reader-dark"))
            .child(sep())
            .child(reader_pill("reader-close", "Close reader".into(), false, p, cx.listener(|this, _, window, cx| this.reader_toggle(window, cx))))
    }
}

fn reader_pill(
    id: &'static str,
    label: SharedString,
    on: bool,
    p: &Paper,
    click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let hover = p.text.opacity(0.08);
    div()
        .id(id)
        .flex_none()
        .h(px(28.0))
        .px(px(10.0))
        .flex()
        .items_center()
        .rounded(px(6.0))
        .cursor_pointer()
        .when(on, |d| d.bg(p.text.opacity(0.10)).text_color(p.text))
        .hover(move |d| d.bg(hover))
        .on_click(click)
        .child(label)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_follows_the_browser_and_sepia_stays_light() {
        let light = paper(ReaderTheme::Auto, false);
        let dark = paper(ReaderTheme::Auto, true);
        assert!(light.bg.l > 0.9 && dark.bg.l < 0.2);
        assert!(paper(ReaderTheme::Sepia, true).bg.l > 0.8);
        assert_eq!(host_of("https://www.example.org/a"), "example.org");
        assert!(column_width(ReaderWidth::Narrow) < column_width(ReaderWidth::Wide));
    }
}
