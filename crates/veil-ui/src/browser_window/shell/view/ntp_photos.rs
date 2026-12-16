//! The online photographs in the Customize panel (D-045): the card that turns them on and, once
//! on, how often they change, which topics, the next one, whether the window takes their
//! colours, who took the one showing, and the whole collection to pick from.

use gpui::{AnyElement, Context, Div, FontWeight, InteractiveElement, ParentElement, SharedString, StatefulInteractiveElement, Styled, div, linear_color_stop, linear_gradient, prelude::*, px};
use veil_core::photos::{self, PhotoEvery, Topic};
use veil_core::settings::{NtpBackground, Settings};
use veil_design::nero::ntp as k;

use super::super::tokens::Tokens;
use super::ntp_customize::{BODY_W, WALL_GAP, WALL_H, border_w, edit, set_background};
use super::primitives::{act, focusable};
use crate::backgrounds::{self as bg, Source, Spec};
use crate::browser_window::BrowserWindow;
use crate::online_photos::{self as online, Status};

const CARD_H: f32 = 112.0;
/// Tiles of the collection shown at first and added by each "Show more".
const PAGE: usize = 24;

impl BrowserWindow {
    /// The card and, when chosen, its options.
    pub(super) fn ntp_cz_online(&mut self, st: &Settings, t: &Tokens, speed: f32, moving: &mut bool, cx: &mut Context<Self>) -> Div {
        let on = st.new_tab.show_background && st.new_tab.background == NtpBackground::Online;
        let r = t.r_ctl + 2.0;
        // The photograph showing (or shown last), from its full copy: the small one is too coarse here.
        let source = online::current_file().map_or_else(|| Source::Photo(bg::photo_of_day(st.nero.mode).id), Source::Picture);
        let image = self.ntp_wall_image(&Spec::tile(source, BODY_W - 3.0, CARD_H - 3.0), cx);
        let status = online::status(cx);
        let line: SharedString = match (on, status) {
            (false, _) => format!("{} photos from Wikimedia Commons", photos::all().len()).into(),
            (true, Status::Loading(_)) => "Getting a photo…".into(),
            (true, Status::Offline) => "No connection: showing the ones already here".into(),
            (true, Status::Waiting) => "Wikimedia is busy: showing the ones already here".into(),
            (true, Status::Ready) => match st.new_tab.photo_every {
                PhotoEvery::Tab => "Another one in each new tab".into(),
                PhotoEvery::Hour => "Another one every hour".into(),
                PhotoEvery::Day => "Another one every day".into(),
                PhotoEvery::Never => "Stays until you change it".into(),
            },
        };
        let card = div()
            .id("ntp-wall-online")
            .relative()
            .size_full()
            .rounded(px(r))
            .bg(if image.is_some() { gpui::transparent_black() } else { t.raised })
            .children(image.map(|img| gpui::img(gpui::ImageSource::Render(img)).absolute().top_0().left_0().size_full().rounded(px(r))))
            .child(div().absolute().left_0().right_0().bottom_0().h(px(72.0)).rounded_b(px(r)).bg(linear_gradient(180.0,
                linear_color_stop(gpui::black().opacity(0.0), 0.0),
                linear_color_stop(gpui::black().opacity(0.66), 0.8),
            )))
            .child(
                div()
                    .absolute()
                    .left(px(12.0))
                    .right(px(12.0))
                    .bottom(px(9.0))
                    .flex()
                    .flex_col()
                    .text_color(gpui::white())
                    .child(div().text_size(px(k::PANEL_OPTION)).font_weight(FontWeight::SEMIBOLD).child("New photos"))
                    .child(div().text_size(px(k::PANEL_THUMB)).text_color(gpui::white().opacity(0.82)).child(line)),
            )
            .children(self.probe("ntp-wall-online"));
        let card = border_w(self.ntp_choice(card, t, edit(|s| set_background(s, NtpBackground::Online)), cx), 1.5)
            .border_color(if on { t.accent } else { gpui::transparent_black() });
        let card = div()
            .relative()
            .h(px(CARD_H))
            .when(on, |d| d.child(div().absolute().top(px(-4.0)).left(px(-4.0)).right(px(-4.0)).bottom(px(-4.0)).rounded(px(r + 4.0)).border_4().border_color(t.accent.opacity(0.16))))
            .child(card);
        let col = div().flex().flex_col().child(card);
        if on { col.child(self.ntp_online_options(st, t, speed, moving, cx)) } else { col }
    }

    fn ntp_online_options(&mut self, st: &Settings, t: &Tokens, speed: f32, moving: &mut bool, cx: &mut Context<Self>) -> Div {
        let nt = &st.new_tab;
        let caption = |text: &'static str| div().mt(px(14.0)).mb(px(6.0)).text_size(px(k::PANEL_THUMB)).text_color(t.hint).child(text);

        // Who took it (the link opens its page), and the next one.
        let credit = online::current().map(|p| {
            let (page, author) = (p.page(), p.author);
            self.ntp_link("ntp-photo-credit", format!("Photo by {author}"), t, move |this, window, cx| this.open_url_tab(&page, window, cx), cx)
        });
        let next = div()
            .id("ntp-photo-next-panel")
            .relative()
            .flex_none()
            .h(px(28.0))
            .px(px(11.0))
            .flex()
            .items_center()
            .gap(px(6.0))
            .rounded(px(t.r_ctl))
            .bg(t.raised)
            .hover(|s| s.bg(t.lift))
            .text_size(px(k::PANEL_OPTION))
            .text_color(t.text)
            .child("Next photo")
            .child(crate::assets::icon("forward", 13.0, t.muted))
            .children(self.probe("ntp-photo-next-panel"));
        let next = focusable(next, t, act(cx, |_, _, cx| cx.defer(online::next_photo)));
        let line = div().mt(px(10.0)).flex().items_center().justify_between().gap(px(8.0)).child(div().ml(px(-6.0)).flex_1().min_w_0().overflow_hidden().whitespace_nowrap().children(credit)).child(next);

        let options = PhotoEvery::ALL.iter().map(|&e| (SharedString::from(e.label()), edit(move |s| s.new_tab.photo_every = e))).collect();
        let at = PhotoEvery::ALL.iter().position(|&e| e == nt.photo_every);
        let every = self.ntp_seg("ntp-photo-every", options, at, t, speed, moving, cx);

        // Topics: none chosen means all.
        let mut chips = div().flex().flex_wrap().gap(px(6.0));
        let all = nt.photo_topics.is_empty();
        chips = chips.child(self.ntp_chip("ntp-topic-all".into(), "All", all, t, edit(|s| s.new_tab.photo_topics.clear()), cx));
        for topic in Topic::ALL {
            let on = nt.photo_topics.contains(&topic);
            let toggle = edit(move |s| {
                let list = &mut s.new_tab.photo_topics;
                if !on {
                    list.push(topic);
                } else {
                    list.retain(|x| *x != topic);
                }
                if list.len() == Topic::ALL.len() {
                    list.clear();
                }
            });
            chips = chips.child(self.ntp_chip(format!("ntp-topic-{}", topic.label().to_ascii_lowercase()), topic.label(), on, t, toggle, cx));
        }

        let follow = self.ntp_switch("ntp-photo-colors", nt.photo_colors, t, edit(|s| if s.new_tab.photo_colors { online::own_colors(s) } else { s.new_tab.photo_colors = true }), cx);
        let follow = Self::ntp_row("Window takes the photo's colours", follow, t).mt(px(8.0));

        let unfolded = self.shell.ntp.all_photos;
        let shown: Vec<_> = photos::all().iter().filter(|p| all || nt.photo_topics.contains(&p.topic)).collect();
        let browse = self.ntp_fold("ntp-photo-browse", unfolded, format!("Choose from all {}", shown.len()), t, |this| {
            this.shell.ntp.all_photos = !this.shell.ntp.all_photos;
            this.shell.ntp.photos_shown = 0;
        }, cx);

        let mut col = div().flex().flex_col().child(line).child(caption("Change every")).child(every).child(caption("Topics")).child(chips).child(follow).child(div().flex().child(browse));
        if unfolded {
            let n = self.shell.ntp.photos_shown.max(PAGE).min(shown.len());
            let w = (BODY_W - 2.0 * WALL_GAP) / 3.0;
            let loading = match online::status(cx) {
                Status::Loading(id) => id,
                _ => None,
            };
            let now = online::current().map(|p| p.id);
            let mut grid = div().mt(px(8.0)).flex().flex_wrap().gap(px(WALL_GAP));
            for p in &shown[..n] {
                let image = self.ntp_wall_image(&Spec::tile(Source::Small(p.id), w - 3.0, WALL_H - 3.0), cx);
                grid = grid.child(self.ntp_photo_tile(p, image, now == Some(p.id), loading == Some(p.id), w, t, cx));
            }
            col = col.child(grid);
            if n < shown.len() {
                let more = self.ntp_link("ntp-photo-more", format!("Show more ({} left)", shown.len() - n), t, move |this, _, cx| {
                    this.shell.ntp.photos_shown = n + PAGE;
                    cx.notify();
                }, cx);
                col = col.child(div().mt(px(8.0)).flex().justify_center().child(more));
            }
        }
        col
    }

    /// One of the collection: a click shows it and keeps it.
    #[allow(clippy::too_many_arguments)]
    fn ntp_photo_tile(&mut self, p: &'static photos::Photo, image: Option<std::sync::Arc<gpui::RenderImage>>, on: bool, loading: bool, w: f32, t: &Tokens, cx: &mut Context<Self>) -> Div {
        let r = t.r_ctl + 2.0;
        let id = format!("ntp-photo-{}", p.id);
        let tile = div()
            .id(SharedString::from(id.clone()))
            .relative()
            .size_full()
            .rounded(px(r))
            .bg(if image.is_some() { gpui::transparent_black() } else { t.raised })
            .children(image.map(|img| gpui::img(gpui::ImageSource::Render(img)).absolute().top_0().left_0().size_full().rounded(px(r))))
            .when(loading, |d| {
                d.child(
                    div().absolute().inset_0().rounded(px(r)).bg(gpui::black().opacity(0.55)).flex().items_center().justify_center().text_size(px(k::PANEL_THUMB)).text_color(gpui::white()).child("Loading…"),
                )
            })
            .tooltip(crate::tooltip::tooltip(format!("{}, by {}", p.topic.label(), p.author)))
            .children(self.probe(id));
        let tile = focusable(tile, t, act(cx, move |_, _, cx| cx.defer(move |cx| online::pick(cx, p.id))));
        div()
            .relative()
            .w(px(w))
            .h(px(WALL_H))
            .when(on, |d| d.child(div().absolute().top(px(-4.0)).left(px(-4.0)).right(px(-4.0)).bottom(px(-4.0)).rounded(px(r + 4.0)).border_4().border_color(t.accent.opacity(0.16))))
            .child(border_w(tile, 1.5).border_color(if on { t.accent } else { gpui::transparent_black() }))
    }

    /// A choice that can be on or off among others.
    fn ntp_chip(&mut self, id: String, label: &'static str, on: bool, t: &Tokens, f: super::ntp_customize::Edit, cx: &mut Context<Self>) -> AnyElement {
        let el = div()
            .id(SharedString::from(id.clone()))
            .relative()
            .h(px(26.0))
            .px(px(10.0))
            .flex()
            .items_center()
            .rounded(px(t.r_ctl))
            .text_size(px(k::PANEL_OPTION))
            .bg(if on { t.lift } else { gpui::transparent_black() })
            .text_color(if on { t.text } else { t.muted })
            .hover(|s| s.text_color(t.text))
            .child(label)
            .children(self.probe(id));
        border_w(self.ntp_choice(el, t, f, cx), 1.0).border_color(if on { t.over.opacity(0.28) } else { t.over.opacity(0.1) }).into_any_element()
    }
}
