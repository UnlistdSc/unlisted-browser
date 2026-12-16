//! New tab page inside the page card.
//!
//! Home style (the default since 0.4.1, D-027; Nero since D-041, prototype
//! prototype `#ntp`): the wallpaper (Nero's five, the older generated styles, a plain
//! colour or gradient, or the user's own picture), the clock in one of five styles with the date,
//! a search field (the same field and suggestions as the classic new tab page), a row of
//! favourites, and at the bottom a quiet line with what the content blocker stopped on this
//! profile and the Customize button. Opening the page plays its entrance: the wallpaper fades
//! in, the clock is wiped in from the left with the bar sweeping under it, the rest rises into
//! place. The Empty style shows only the optional clock; private windows show what private
//! browsing does and does not do.

use std::sync::Arc;
use std::time::Instant;

use gpui::{
    AnyElement, Context, Div, FontWeight, InteractiveElement, IntoElement, KeyDownEvent, ParentElement, RenderImage, SharedString,
    StatefulInteractiveElement, Styled, Window, canvas, div, prelude::FluentBuilder, px,
};
use veil_core::settings::{ClockFormat, ClockStyle, NewTabStyle, NtpBackground};
use veil_design::nero::motion as nm;
use veil_design::nero::ntp as k;
use veil_design::renaissance::metrics as m;
use veil_design::type_scale as ts;

use super::super::NtpSite;
use super::super::tokens::Tokens;
use super::ntp_clock;
use super::ntp_customize as nc;
use super::primitives::{act, element_id, focusable};
use crate::app::{self, AppState};
use crate::browser_window::BrowserWindow;
use crate::theme::ThemeExt;

/// History rows read to find distinct sites for the tiles.
const NTP_HISTORY_ROWS: usize = 120;
/// How long the most visited list is reused before it is read again.
const NTP_SITES_TTL: std::time::Duration = std::time::Duration::from_secs(30);
/// When the entrance is over (ms at 1x): the last of up to 16 favourites has risen.
const ENTRANCE_END: f32 = (k::FAVS_DELAY + k::FAV_STAGGER * 16 + k::RISE) as f32;

const WEEKDAYS: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
const MONTHS: [&str; 12] =
    ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];

/// "Thursday 10 December".
pub(crate) fn date_line(weekday: u32, day: u32, month: u32) -> String {
    let wd = WEEKDAYS.get(weekday as usize).copied().unwrap_or("");
    let mo = MONTHS.get(month.saturating_sub(1) as usize).copied().unwrap_or("");
    format!("{wd} {day} {mo}")
}

pub(super) fn group_thousands(n: u64) -> String {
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

/// `https://www.example.com:8443/a?b` -> `https://www.example.com:8443/`.
fn site_root(url: &str) -> Option<String> {
    let (scheme, rest) = url.split_once("://")?;
    let host = rest.split(['/', '?', '#']).next().filter(|h| !h.is_empty())?;
    Some(format!("{scheme}://{host}/"))
}

/// One tile per site, most visited first, skipping sites already shown.
pub(super) fn distinct_sites(entries: &[(String, String)], skip_hosts: &[String], limit: usize) -> Vec<NtpSite> {
    let mut seen: Vec<String> = skip_hosts.to_vec();
    let mut out = Vec::new();
    for (url, title) in entries {
        let host = crate::monogram::domain(url);
        if host.is_empty() || seen.contains(&host) {
            continue;
        }
        let Some(root) = site_root(url) else { continue };
        seen.push(host);
        out.push(NtpSite { url: root, title: title.clone(), bookmark: None });
        if out.len() == limit {
            break;
        }
    }
    out
}

/// The time as the clock shows it: "09:05", or "9:05" and "AM" with a 12-hour clock.
pub(crate) fn clock_text(h: u32, mi: u32, h24: bool) -> (String, Option<&'static str>) {
    if h24 {
        return (format!("{h:02}:{mi:02}"), None);
    }
    let h12 = match h % 12 {
        0 => 12,
        x => x,
    };
    (format!("{h12}:{mi:02}"), Some(if h < 12 { "AM" } else { "PM" }))
}

thread_local! {
    /// Windows' 24-hour setting and when it was read (read again after a minute).
    static CLOCK_24: std::cell::Cell<Option<(std::time::Instant, bool)>> = const { std::cell::Cell::new(None) };
}

fn uses_24h(format: ClockFormat) -> bool {
    match format {
        ClockFormat::H12 => false,
        ClockFormat::H24 => true,
        ClockFormat::Auto => CLOCK_24.with(|c| match c.get() {
            Some((at, v)) if at.elapsed() < std::time::Duration::from_secs(60) => v,
            _ => {
                let v = crate::platform::clock_24h();
                c.set(Some((std::time::Instant::now(), v)));
                v
            }
        }),
    }
}

/// Where this frame is in a timeline that started `at` (ms at 1x; infinite with motion off).
pub(super) fn elapsed(at: Instant, speed: f32) -> f32 {
    if speed > 0.0 { at.elapsed().as_secs_f32() * 1000.0 * speed } else { f32::INFINITY }
}

/// Progress (0..1) of a step `dur` ms long that starts `delay` ms into a timeline at `ms`.
pub(super) fn step(ms: f32, delay: u64, dur: u64) -> f32 {
    ((ms - delay as f32) / dur.max(1) as f32).clamp(0.0, 1.0)
}

/// Opacity and downward offset of a part rising into place `delay` ms into the entrance.
pub(super) fn rise(ms: f32, delay: u64) -> (f32, f32) {
    let e = nm::GLIDE.apply(step(ms, delay, k::RISE));
    (e, k::RISE_Y * (1.0 - e))
}

/// `el` at its place in the rise.
pub(super) fn risen<E: Styled>(el: E, (o, dy): (f32, f32)) -> E {
    if o >= 0.999 { el } else { el.relative().top(px(dy)).opacity(o) }
}

/// The wipe (0..1) and the sweep (x across, opacity) of a clock revealed `ms` into a timeline
/// whose wipe starts at `delay`.
fn wipe_and_sweep(ms: f32, delay: u64) -> (f32, Option<(f32, f32)>) {
    let wipe = nm::INOUT.apply(step(ms, delay, k::WIPE));
    let q = step(ms, delay, k::WIPE + k::SWEEP_TAIL);
    if q <= 0.0 || q >= 1.0 {
        return (wipe, None);
    }
    // Prototype keyframes on the eased time: fade in over 15 %, travel until 85 %, fade out.
    let e = nm::INOUT.apply(q);
    let x = (e / 0.85).min(1.0);
    let alpha = if e < 0.15 {
        e / 0.15
    } else if e < 0.85 {
        1.0
    } else {
        (1.0 - e) / 0.15
    };
    (wipe, Some((x, alpha.clamp(0.0, 1.0))))
}

impl BrowserWindow {
    pub(in crate::browser_window) fn shell_ntp(&mut self, window: &Window, cx: &mut Context<Self>) -> Div {
        let t = self.shell.tokens.unwrap_or_else(|| Tokens::from_theme(cx.theme()));
        let sf = window.scale_factor().max(0.5);
        let vp = self.page_rect();
        let win = window.viewport_size();
        // Card size in DIP (the engine rect once measured, an estimate before).
        let card_h = if vp.height > 1 { vp.height as f32 / sf } else { f32::from(win.height) - m::TOOLBAR_H - t.geo.inset };
        let page = div().absolute().inset_0().flex().flex_col().bg(t.surface).text_size(px(t.body())).text_color(t.text);
        if self.is_private() {
            // Honest disclosure of what a private window does and does not do.
            let top = (card_h * 0.36 - 20.0).max(16.0);
            return page.items_center().pt(px(top)).child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(12.0))
                    .child(div().text_size(px(t.body())).text_color(t.muted).child("Private window"))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap(px(4.0))
                            .text_size(px(t.small()))
                            .text_color(t.muted)
                            .child("History, cookies and site data are discarded when this window closes.")
                            .child("Downloaded files are kept. Sites and networks can still see your activity."),
                    ),
            );
        }
        let st = app::settings(cx).clone();
        let nt = st.new_tab.clone();
        if nt.style == NewTabStyle::Empty {
            // No background on this style: the Home one is let go.
            self.ntp_set_bg(None, window);
            let top = (card_h * 0.36 - 20.0).max(16.0);
            let mut column = div().flex().flex_col().items_center();
            if self.clock_wanted {
                let (h, mi, _) = crate::platform::local_time();
                column = column.child(
                    div()
                        .font_family(crate::theme::TITLE_FONT)
                        .text_size(px(ts::XL))
                        .line_height(px(34.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(t.muted)
                        .child(format!("{h:02}:{mi:02}")),
                );
            }
            return page.items_center().pt(px(top)).child(column);
        }

        // Home.
        self.ntp_refresh_sites(cx);
        if st.online_photos() {
            self.ntp_greet_photo(window, cx);
        }
        let speed = crate::motion::nero_speed(cx);
        let now = Instant::now();
        let started = match (self.shell.ntp.entrance, self.model.active_id()) {
            (Some((id, at)), Some(cur)) if id == cur => at,
            (_, Some(cur)) => {
                self.shell.ntp.entrance = Some((cur, now));
                now
            }
            _ => now,
        };
        let ms = elapsed(started, speed);
        let mut moving = ms < ENTRANCE_END;

        let mut page = page.overflow_hidden();
        let dark = cx.theme().appearance == veil_design::Appearance::Dark;
        let card_w = if vp.width > 1 { vp.width as f32 / sf } else { (f32::from(win.width) - 260.0).max(320.0) };
        let radius = {
            let r = if st.appearance.page_radius == 8 { veil_design::nero::radius::page(st.nero.radius_popover()) } else { f32::from(st.appearance.page_radius) };
            if st.appearance.compact { 0.0 } else { r }
        };
        // Text drawn straight on the background (clock, date, labels) and what is behind it.
        let (mut fg, mut fg_muted, mut behind) = (t.text, t.muted, t.surface);
        let mut contrast = |c: gpui::Hsla| {
            behind = c;
            if nc::is_light(c) {
                (fg, fg_muted) = (gpui::rgb(0x1b1b1f).into(), gpui::rgb(0x3c3c44).into());
            } else {
                (fg, fg_muted) = (gpui::white(), gpui::white().opacity(0.8));
            }
        };
        let plain = nt.background_shown() && matches!(nt.background, NtpBackground::Color | NtpBackground::Gradient);
        if plain {
            self.ntp_set_bg(None, window);
            if nt.background == NtpBackground::Color {
                let c = nc::hex(&nt.color);
                contrast(c);
                page = page.child(div().absolute().inset_0().rounded(px(radius)).bg(c));
            } else {
                let (a, _, _) = nc::GRADIENTS[usize::from(nt.gradient).min(nc::GRADIENTS.len() - 1)];
                contrast(gpui::rgb(a).into());
                page = page.child(div().absolute().inset_0().rounded(px(radius)).bg(nc::gradient(nt.gradient)));
            }
        }
        let image = if nt.background_shown() && !plain { self.ntp_background(&st, &t, dark, card_w, card_h, sf, window, cx) } else { None };
        if !nt.background_shown() {
            self.ntp_set_bg(None, window);
        }
        // Nero's wallpapers are dark whatever the theme: light text on them.
        if !dark && matches!(nt.background, NtpBackground::Nero | NtpBackground::Eclipse | NtpBackground::Dune | NtpBackground::Silk | NtpBackground::Contours)
            && image.is_some()
        {
            contrast(gpui::black());
        }
        // A photograph decides by what it shows behind the text.
        let photo = image.as_ref().and_then(|(_, ink)| *ink);
        if let Some(dark_ink) = photo {
            contrast(if dark_ink { gpui::white() } else { gpui::black() });
        }
        // The background fades in with the page, or from when it was ready; one that replaces
        // another crosses into it.
        let since = self.shell.ntp.wall_at.map_or(f32::INFINITY, |at| elapsed(at, speed));
        let crossing = self.shell.ntp.wall_from.is_some() && since < nm::WALLPAPER as f32;
        if !crossing && let Some((_, old)) = self.shell.ntp.wall_from.take() {
            self.ntp_drop_image(old, window);
        }
        let wall = if crossing { nm::INOUT.apply(step(since, 0, nm::WALLPAPER)) } else { nm::GLIDE.apply(step(ms.min(since), 0, k::WALL_IN)) };
        moving |= crossing || wall < 0.999;
        let layer = |img: Arc<RenderImage>, alpha: f32| {
            div().absolute().inset_0().opacity(alpha).child(
                canvas(
                    |_, _, _| {},
                    move |bounds, _, window, _| {
                        // Painted 2 px past the card and clipped to it: the image's outermost
                        // texels (where atlas sampling can bleed) stay outside. The corners stay
                        // concentric with the card's.
                        // Whole physical pixels, so a photograph made for this size is painted
                        // one to one.
                        let sf = window.scale_factor().max(0.5);
                        let e = px((2.0 * sf).ceil() / sf);
                        let big = gpui::Bounds::new(
                            gpui::point(bounds.origin.x - e, bounds.origin.y - e),
                            gpui::size(bounds.size.width + e * 2.0, bounds.size.height + e * 2.0),
                        );
                        let corners = gpui::Corners::all(if radius > 0.0 { px(radius) + e } else { px(0.0) });
                        window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
                            let _ = window.paint_image(big, corners, img.clone(), 0, false);
                        });
                    },
                )
                .absolute()
                .inset_0(),
            )
        };
        if crossing && let Some((_, old)) = &self.shell.ntp.wall_from {
            // Under an image the old one stays whole; with nothing to come it fades out.
            page = page.child(layer(old.clone(), if image.is_some() { 1.0 } else { 1.0 - wall }));
        }
        if let Some((img, _)) = image {
            page = page.child(layer(img, wall));
        }

        // The clock: a style change plays the old style out, then wipes the new one in.
        let style = st.nero.clock;
        if let Some(prev) = self.shell.ntp.clock
            && prev != style
        {
            self.shell.ntp.clock_change = (speed > 0.0).then_some((prev, now));
        }
        self.shell.ntp.clock = Some(style);
        let change = self.shell.ntp.clock_change.map(|(prev, at)| (prev, elapsed(at, speed)));
        if change.is_some_and(|(_, c)| c >= (k::CLOCK_OUT + k::WIPE + k::SWEEP_TAIL) as f32) {
            self.shell.ntp.clock_change = None;
        }
        let change = self.shell.ntp.clock_change.and(change);
        moving |= change.is_some();
        // (style shown, its opacity and offset while leaving, wipe, sweep)
        let (shown, leave, wipe, sweep) = match change {
            Some((prev, c)) if c < k::CLOCK_OUT as f32 => {
                let e = nm::EXIT.apply(step(c, 0, k::CLOCK_OUT));
                (prev, Some((1.0 - e, -8.0 * e)), 1.0, None)
            }
            Some((_, c)) => {
                let (w, s) = wipe_and_sweep(c, k::CLOCK_OUT);
                (style, None, w, s)
            }
            None => {
                let (w, s) = wipe_and_sweep(ms, k::WIPE_DELAY);
                (style, None, w, s)
            }
        };
        let (h, mi, _) = crate::platform::local_time();
        let (wd, day, month) = crate::platform::local_date();
        let (time, _) = clock_text(h, mi, uses_24h(nt.clock_format));
        let (hours, minutes) = time.split_once(':').map_or((time.clone(), String::new()), |(a, b)| (a.to_owned(), b.to_owned()));
        let date = date_line(wd, day, month);
        let ink = ntp_clock::Ink { fg, page: behind };
        let show_clock = nt.home_clock;

        // The centred column. While the Customize panel is open it moves aside.
        // Aside as far as a narrow page allows: the panel may cover it, the edge never cuts it.
        let room = ((card_w - k::SEARCH_W) / 2.0 - 24.0).clamp(0.0, k::PANEL_SHIFT);
        let shift = self.ntp_panel_shift(speed, &mut moving) * room / k::PANEL_SHIFT;
        let mut column = div()
            .absolute()
            .top_0()
            .bottom_0()
            .left(px(-shift))
            .right(px(shift))
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .px(px(32.0))
            .pb(px(k::BOTTOM));
        let mut first = true;
        let mut gap = |g: f32| {
            let v = if first { 0.0 } else { g };
            first = false;
            v
        };
        if show_clock && !matches!(shown, ClockStyle::Minimal | ClockStyle::None) {
            let clock = ntp_clock::big(shown, &hours, &minutes, ink, wipe, sweep, &t);
            let clock = match leave {
                Some((o, dy)) => clock.relative().top(px(dy)).opacity(o),
                None => clock,
            };
            column = column.child(div().mt(px(gap(0.0))).child(clock.children(self.probe("ntp-clock"))));
            let drop = if shown == ClockStyle::Serif { k::SERIF_DROP } else { 0.0 };
            column = column.child(risen(
                div().mt(px(k::DATE_GAP + drop)).font_family(veil_design::nero::typography::UI_FONT).text_size(px(k::DATE)).text_color(fg_muted).child(date.clone()),
                rise(ms, k::DATE_DELAY),
            ));
        }
        if nt.show_search {
            let g = gap(k::SEARCH_GAP);
            column = column.child(risen(div().w_full().flex().justify_center().mt(px(g)).child(self.ntp_search_field(&t, window, cx)), rise(ms, k::SEARCH_DELAY)));
        }
        if nt.show_top_sites {
            let g = gap(k::FAVS_GAP);
            column = column.child(div().mt(px(g)).child(self.ntp_favs(&t, super::ntp_favorites::Names { fg, muted: fg_muted, photo: photo.is_some() }, ms, cx)));
        }
        page = page.child(column);
        if show_clock && shown == ClockStyle::Minimal {
            let (o, dy) = match leave {
                Some(l) => l,
                None => {
                    let e = nm::GLIDE.apply(step(change.map_or(ms - k::WIPE_DELAY as f32, |(_, c)| c - k::CLOCK_OUT as f32), 0, 320));
                    (e, -6.0 * (1.0 - e))
                }
            };
            page = page.child(div().absolute().left(px(28.0)).top(px(22.0 + dy)).opacity(o).child(ntp_clock::mini(&time, &date, ink, fg_muted)));
        }
        page = page.child(self.ntp_foot(&t, fg_muted, fg, &nt, photo.is_some(), ms, &mut moving, cx));
        if let Some(editor) = self.ntp_fav_editor(&t, window, cx) {
            page = page.child(editor);
        }
        if let Some(panel) = self.ntp_panel(&t, window, cx) {
            page = page.child(panel);
        }
        if moving {
            window.request_animation_frame();
        }
        page
    }

    /// The background image to paint and, for a photograph, whether text on it is dark; `None`
    /// when the page has none or the first one is being made (the one before stays meanwhile).
    #[allow(clippy::too_many_arguments)]
    fn ntp_background(
        &mut self,
        st: &veil_core::settings::Settings,
        t: &Tokens,
        dark: bool,
        card_w: f32,
        card_h: f32,
        sf: f32,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<(Arc<RenderImage>, Option<bool>)> {
        use crate::backgrounds::{self as bg, Source, Spec};
        let Some(source) = bg::source_of(st) else {
            self.ntp_set_bg(None, window);
            return None;
        };
        // While one theme fades into another the drawn backgrounds wait for its final colours. A
        // photograph does not depend on them: it crosses in along with the window.
        if crate::theme::fading(cx)
            && !source.photographic()
            && let Some((s, img)) = &self.ntp_bg
        {
            return Some((img.clone(), bg::dark_ink(s)));
        }
        let width = if card_w * sf > 1500.0 { 1920 } else { 1280 };
        // A photograph at the page's own pixels, with what is painted past its edges.
        let past = 2.0 * (2.0 * sf).ceil();
        let online = st.online_photos();
        let mut spec = if source.photographic() {
            let (w, h) = ((card_w * sf + past).round() as u32, (card_h * sf + past).round() as u32);
            if online {
                crate::online_photos::note_page(w, h);
            }
            Spec::photo(source, w, h)
        } else {
            Spec::new(source, t.surface, t.accent, dark, card_w / card_h.max(1.0), width)
        };
        if matches!(spec.source, Source::Picture(_)) && bg::failed(&spec) {
            // The picture could not be read: today's style instead (a bundled photograph in the
            // place of an online one).
            spec = if online {
                Spec { source: Source::Photo(bg::photo_of_day(st.nero.mode).id), ..spec }
            } else {
                Spec::new(Source::Generated(bg::daily()), t.surface, t.accent, dark, card_w / card_h.max(1.0), width)
            };
        }
        // The image this window shows already: the cache keeps only the last two page images
        // (another window's sizes may have pushed this one out).
        if let Some((s, img)) = &self.ntp_bg
            && *s == spec
        {
            let shown = (img.clone(), bg::dark_ink(s));
            if online && st.new_tab.photo_every == veil_core::photos::PhotoEvery::Tab {
                self.ntp_prepare_next(&spec, cx);
            }
            return Some(shown);
        }
        if let Some(img) = bg::cached(&spec) {
            let ink = bg::dark_ink(&spec);
            self.ntp_set_bg(Some((spec, img.clone())), window);
            return Some((img, ink));
        }
        // While the window is being resized one size is made at a time: the next is for the size
        // the page has when this one is done.
        let resizing = self.shell.ntp.making && self.ntp_bg.as_ref().is_some_and(|(s, _)| s.same_look(&spec));
        if !resizing && bg::begin(&spec) {
            self.shell.ntp.making = true;
            let job = spec.clone();
            let task = cx.background_executor().spawn(async move { bg::make(&job) });
            cx.spawn(async move |this, cx| {
                let _ = task.await;
                let _ = this.update(cx, |this, cx| {
                    this.shell.ntp.making = false;
                    cx.notify();
                });
            })
            .detach();
        }
        // Until it is ready the one before stays: another size of it, stretched, or another
        // background, which then crosses into the new one.
        self.ntp_bg.as_ref().map(|(s, img)| (img.clone(), bg::dark_ink(s)))
    }

    /// Online photographs: the first time a tab shows this page it may bring the next one
    /// (`online_photos::opened`), which then comes in with the page instead of crossing over the
    /// one before.
    fn ntp_greet_photo(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(tab) = self.model.active_id() else { return };
        if self.shell.ntp.entrance.is_some_and(|(id, _)| id == tab) {
            return;
        }
        let new_tab = self.shell.ntp.greeted.is_none_or(|last| tab > last);
        if new_tab {
            self.shell.ntp.greeted = Some(tab);
        }
        let before = crate::online_photos::current_file();
        crate::online_photos::opened(cx, new_tab);
        if crate::online_photos::current_file() != before {
            for old in [self.ntp_bg.take(), self.shell.ntp.wall_from.take()].into_iter().flatten() {
                self.ntp_drop_image(old.1, window);
            }
        }
    }

    /// Makes the page image of the photograph after this one while the page is still, so the
    /// next new tab opens on it at once.
    fn ntp_prepare_next(&mut self, shown: &crate::backgrounds::Spec, cx: &mut Context<Self>) {
        use crate::backgrounds::{self as bg, Source, Spec};
        if self.shell.ntp.preparing {
            return;
        }
        self.shell.ntp.preparing = true;
        let shown = shown.clone();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(std::time::Duration::from_millis(900)).await;
            let job = cx.update(|cx| {
                let file = crate::online_photos::upcoming_file(cx)?;
                let spec = Spec { source: Source::Picture(file), ..shown };
                bg::begin(&spec).then_some(spec)
            });
            if let Ok(Some(spec)) = job {
                cx.background_executor().spawn(async move { bg::make(&spec) }).await;
            }
            let _ = this.update(cx, |this, _| this.shell.ntp.preparing = false);
        })
        .detach();
    }

    /// Keeps `next` as the background this window shows. The image it replaces leaves this
    /// window's GPU texture atlas once this frame is drawn (GPUI keeps every image it painted
    /// there until told otherwise); a later paint uploads it again if needed.
    fn ntp_set_bg(&mut self, next: Option<super::super::NtpBg>, window: &Window) {
        let old = std::mem::replace(&mut self.ntp_bg, next);
        let same = match (&old, &self.ntp_bg) {
            (None, None) => return,
            (Some((a, _)), Some((b, _))) => a.same_look(b),
            _ => false,
        };
        if !same {
            // Another background: it fades in, crossing with the old one.
            self.shell.ntp.wall_at = Some(Instant::now());
            if let Some((_, older)) = std::mem::replace(&mut self.shell.ntp.wall_from, old) {
                self.ntp_drop_image(older, window);
            }
        } else if let Some((_, old)) = old {
            self.ntp_drop_image(old, window);
        }
    }

    /// Frees an image's place in the window's texture atlas after this frame, unless it is (or
    /// is again) one of the two on the page.
    fn ntp_drop_image(&self, old: Arc<RenderImage>, window: &Window) {
        let shown = |b: &Option<super::super::NtpBg>| b.as_ref().is_some_and(|(_, img)| Arc::ptr_eq(img, &old));
        if shown(&self.ntp_bg) || shown(&self.shell.ntp.wall_from) {
            return;
        }
        window.on_next_frame(move |window, _| {
            let _ = window.drop_image(old);
        });
    }

    /// Reads the most visited sites and the favourites (the bookmarks at the top of the
    /// bookmarks) again when older than `NTP_SITES_TTL` or after a change.
    pub(super) fn ntp_refresh_sites(&mut self, cx: &mut Context<Self>) {
        if self.ntp_sites_loading || self.ntp_sites_at.is_some_and(|at| at.elapsed() < NTP_SITES_TTL) {
            return;
        }
        let Some(storage) = cx.global::<AppState>().storage.clone() else { return };
        self.ntp_sites_loading = true;
        let most = storage.most_visited(NTP_HISTORY_ROWS);
        let marks = storage.list_bookmarks(None);
        cx.spawn(async move |this, cx| {
            let entries = most.recv().await.unwrap_or_default();
            let marks = marks.recv().await.unwrap_or_default();
            let _ = this.update(cx, |this, cx| {
                this.ntp_favorites = marks
                    .into_iter()
                    .filter(|b| !b.is_folder)
                    .filter_map(|b| b.url.map(|url| NtpSite { url, title: b.title, bookmark: Some((b.id, b.position)) }))
                    .filter(|s| s.url.starts_with("https://") || s.url.starts_with("http://"))
                    .collect();
                let rows: Vec<(String, String)> = entries.into_iter().map(|e| (e.url, e.title)).collect();
                this.ntp_sites = distinct_sites(&rows, &[], NTP_HISTORY_ROWS);
                this.ntp_sites_at = Some(std::time::Instant::now());
                this.ntp_sites_loading = false;
                cx.notify();
            });
        })
        .detach();
    }

    /// The search field: the classic new tab field (same suggestions, Enter, Alt+Enter,
    /// Shift+Enter) as Nero's recessed well.
    fn ntp_search_field(&mut self, t: &Tokens, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let keyboard = crate::focus_visible::keyboard();
        let focused = self.ntp_input.read(cx).is_focused(window);
        let anchor = self.ntp_anchor.clone();
        let engine = self.ntp_other_engine(cx).unwrap_or_else(|| app::settings(cx).search_engine()).name;
        // Quiet: short, so the address field's sentence is not on the screen twice.
        let hint = if t.nero { "Search the web".to_owned() } else { format!("Search {engine} or type an address") };
        self.ntp_input.update(cx, |i, cx| {
            i.set_placeholder_if_changed(&hint, cx);
            i.set_font_size(Some(k::SEARCH), cx);
        });
        let key = ("ntp-field", 0);
        let hv = self.shell_anim.hover(key);
        let quiet = t.nero;
        // Quiet: the rows' radius plus 4, raised fill, a hairline (stronger under the pointer);
        // while editing a 1 px stronger neutral edge. No halo, no drop shadow.
        let r = if quiet { t.r_ctl + 4.0 } else { t.r_field };
        let edge = match (focused, quiet) {
            (true, true) => t.over.opacity(veil_design::nero::overlay::FIELD_FOCUS_EDGE),
            (true, false) => t.accent,
            (false, _) => t.over.opacity(0.07 + 0.05 * hv),
        };
        let mut rings = Vec::new();
        if quiet {
            // No halo and no lip: Quiet's field is its edge alone.
        } else if focused {
            // Halo while editing (prototype `0 0 0 5px var(--a-soft)`), wider for the keyboard.
            let w = if keyboard { 6.0 } else { 5.0 };
            let o = -(1.0 + w);
            rings.push(div().absolute().left(px(o)).right(px(o)).top(px(o)).bottom(px(o)).rounded(px(r + w)).border_5().border_color(t.accent.opacity(0.16)));
        } else {
            // The lip of light under the well.
            rings.push(div().absolute().left(px(-1.0)).right(px(-1.0)).top(px(0.0)).bottom(px(-2.0)).rounded(px(r)).border_b_1().border_color(t.over.opacity(0.06)));
        }
        let field = div()
            .id("ntp-field")
            .relative()
            .w_full()
            .max_w(px(k::SEARCH_W))
            .h(px(k::SEARCH_H))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(if quiet { 10.0 } else { 12.0 }))
            .pl(px(if quiet { 16.0 } else { 18.0 }))
            .pr(px(10.0))
            .rounded(px(r))
            .bg(if quiet { if focused { t.surface } else { t.raised } } else { t.well.opacity(0.88) })
            .border_1()
            .border_color(edge)
            .when(!quiet, |d| {
                d.shadow(vec![gpui::BoxShadow {
                    color: gpui::black().opacity(0.9),
                    offset: gpui::point(px(0.0), px(20.0)),
                    blur_radius: px(40.0),
                    spread_radius: px(-18.0),
                }])
            })
            .children(rings)
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                let m = &ev.keystroke.modifiers;
                match ev.keystroke.key.as_str() {
                    "down" => this.omni_nav(1, cx),
                    "up" => this.omni_nav(-1, cx),
                    // Ctrl+Shift+V: paste and go, as in the address bar.
                    "v" if m.control && m.shift && !m.alt => {
                        cx.stop_propagation();
                        let text = cx.read_from_clipboard().and_then(|i| i.text()).map(|t| veil_core::omnibox::clean_paste(&t));
                        if let Some(text) = text.filter(|t| !t.is_empty()) {
                            this.omni_close(cx);
                            this.ntp_input.update(cx, |i, cx| i.set_text("", cx));
                            this.navigate_text(&text, window, cx);
                        }
                    }
                    _ => {}
                }
            }))
            .child(canvas(move |bounds, _, _| anchor.set(Some(bounds)), |_, _, _, _| {}).absolute().top_0().left_0().size_full())
            .children(self.probe("ntp-field"))
            .child(self.ntp_engine_button(t, cx))
            .child(div().flex_1().min_w_0().text_color(t.text).child(self.ntp_input.clone()))
            .when(!quiet, |d| d.child(super::sidebar::kbd_hint("Enter", t)))
            .children(self.ntp_engine_menu(t, cx));
        self.shell_hover(field, key, cx).into_any_element()
    }

    /// The engine the search field uses when it is not the default one (D-035).
    pub(in crate::browser_window) fn ntp_other_engine(&self, cx: &gpui::App) -> Option<veil_core::omnibox::SearchEngine> {
        let st = app::settings(cx);
        let default = st.search_engine();
        let id = st.new_tab.field_engine(&default.id);
        if id == default.id {
            return None;
        }
        st.engines().into_iter().find(|e| e.id == id)
    }

    /// The field's engine logo, or with more than one engine offered, a button with it that
    /// opens the list of them.
    fn ntp_engine_button(&mut self, t: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        let st = app::settings(cx);
        let default = st.search_engine().id;
        let offered = st.new_tab.offered_engines(&default);
        let current = st.new_tab.field_engine(&default);
        let logo: AnyElement = match crate::engine_logos::body(&current) {
            Some(_) => crate::engine_logos::logo(&current, 18.0, t.text).into_any_element(),
            None => crate::assets::icon("search", 18.0, t.muted).into_any_element(),
        };
        if offered.len() < 2 {
            return div().size(px(18.0)).flex_none().flex().items_center().justify_center().child(logo).into_any_element();
        }
        let name = st.engines().into_iter().find(|e| e.id == current).map_or(current.clone(), |e| e.name);
        let open = self.ntp_engine_menu;
        let el = div()
            .id("ntp-engine")
            .relative()
            .h(px(32.0))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(4.0))
            .px(px(6.0))
            .ml(px(-8.0))
            .rounded(px(t.r_ctl))
            .when(open, |d| d.bg(t.hover))
            .hover(|s| s.bg(t.hover))
            .tooltip(crate::tooltip::tooltip(format!("Search with {name}")))
            .child(logo)
            .child(crate::assets::icon("down", 12.0, t.muted))
            .children(self.probe("ntp-engine"));
        focusable(
            el,
            t,
            act(cx, |this, _, cx| {
                this.ntp_engine_menu = !this.ntp_engine_menu;
                this.omni_close(cx);
                cx.notify();
            }),
        )
        .into_any_element()
    }

    /// The list of engines under the search field, while open.
    fn ntp_engine_menu(&mut self, t: &Tokens, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.ntp_engine_menu {
            return None;
        }
        let st = app::settings(cx).clone();
        let default = st.search_engine().id;
        let current = st.new_tab.field_engine(&default);
        let engines = st.engines();
        let mut list = div()
            .id("ntp-engine-menu")
            .absolute()
            .top(px(k::SEARCH_H + 6.0))
            .left(px(0.0))
            .w(px(240.0))
            .flex()
            .flex_col()
            .p(px(6.0))
            .rounded(px(t.r_panel))
            .bg(t.pop)
            .border_1()
            .border_color(t.line)
            .shadow(vec![gpui::BoxShadow {
                color: gpui::black().opacity(if t.dark { 0.65 } else { 0.16 }),
                offset: gpui::point(px(0.0), px(24.0)),
                blur_radius: px(60.0),
                spread_radius: px(0.0),
            }])
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.ntp_engine_menu = false;
                cx.notify();
            }));
        for (i, id) in st.new_tab.offered_engines(&default).into_iter().enumerate() {
            let Some(engine) = engines.iter().find(|e| e.id == id) else { continue };
            let on = id == current;
            let logo: AnyElement = match crate::engine_logos::body(&id) {
                Some(_) => crate::engine_logos::logo(&id, 16.0, t.text).into_any_element(),
                None => crate::assets::icon("search", 16.0, t.muted).into_any_element(),
            };
            let probe_id = format!("ntp-engine-{i}");
            let row = div()
                .id(SharedString::from(probe_id.clone()))
                .relative()
                .h(px(34.0))
                .flex()
                .items_center()
                .gap(px(10.0))
                .px(px(8.0))
                .rounded(px(t.r_ctl))
                .when(on, |d| d.bg(t.selected))
                .when(!on, |d| d.hover(|s| s.bg(t.hover)))
                .child(div().size(px(18.0)).flex().items_center().justify_center().child(logo))
                .child(div().flex_1().text_size(px(ts::BASE)).text_color(t.text).child(engine.name.clone()))
                .when(id == default, |d| d.child(div().text_size(px(ts::XS)).text_color(t.muted).child("Default")))
                .children(self.probe(probe_id));
            let pick = id.clone();
            list = list.child(focusable(
                row,
                t,
                act(cx, move |this, window, cx| {
                    let pick = pick.clone();
                    app::update_settings(cx, move |s| s.new_tab.search_engine = pick.clone());
                    this.ntp_engine_menu = false;
                    this.ntp_input.read(cx).focus(window);
                    cx.notify();
                }),
            ));
        }
        Some(gpui::deferred(list).with_priority(2).into_any_element())
    }

    /// The icon of an open (or recently shown) page on that site, else the one kept for it.
    pub(super) fn ntp_site_icon(&self, url: &str, cx: &gpui::App) -> Option<std::sync::Arc<gpui::RenderImage>> {
        let host = crate::monogram::domain(url);
        self.page_icons
            .values()
            .flat_map(|pages| pages.iter())
            .find(|(u, icon)| icon.is_some() && crate::monogram::domain(u) == host)
            .and_then(|(_, icon)| icon.clone())
            .or_else(|| crate::favicons::get(cx, url))
    }

    /// The dock (the site's `.dock`): a tab of the frame's colour rising from the bottom edge of
    /// the page, with concave corners, holding what the content blocker stopped on this profile
    /// (all-time count of normal windows; the full statistics are in the Shield) and the
    /// Customize link. It rises with the rest of the entrance; its dot pings a few times, then
    /// rests (no idle repaint).
    #[allow(clippy::too_many_arguments)]
    fn ntp_foot(&mut self, t: &Tokens, _muted: gpui::Hsla, _fg: gpui::Hsla, nt: &veil_core::settings::NewTabSettings, photo: bool, ms: f32, moving: &mut bool, cx: &mut Context<Self>) -> AnyElement {
        let (o, dy) = rise(ms, k::FOOT_DELAY);
        if t.nero {
            return self.ntp_quiet_foot(t, photo, (o, dy), cx);
        }
        let mono = veil_design::nero::typography::MONO_FONT;
        let frame = t.canvas;
        let mut body = div()
            .relative()
            .h(px(k::DOCK_H))
            .flex()
            .items_center()
            .gap(px(12.0))
            .px(px(16.0))
            .rounded_tl(px(k::DOCK_R))
            .rounded_tr(px(k::DOCK_R))
            .bg(frame)
            .font_family(mono)
            .text_size(px(k::DOCK_TEXT))
            .font_weight(FontWeight::MEDIUM)
            .text_color(t.muted);
        let panel_open = self.ntp_dialog.is_some() || self.shell.ntp.panel.is_some();
        if nt.show_stats {
            let (total, _) = crate::blocked_stats::totals(cx);
            let green: gpui::Hsla = gpui::hsla(145.0 / 360.0, 0.55, 0.55, 1.0);
            // The ping: a ring that grows from the dot and fades (2.4 s), three times after the
            // entrance, then a still 3 px halo.
            let p = (ms - k::FOOT_DELAY as f32) / k::PING as f32;
            let ping = (p >= 0.0 && p < k::PINGS as f32).then(|| p.fract());
            if ping.is_some() {
                *moving = true;
            }
            let halo = match ping {
                Some(q) => {
                    let e = veil_design::nero::motion::GLIDE.apply((q / 0.7).min(1.0));
                    (7.0 * e, 0.55 * (1.0 - e))
                }
                None => (3.0, 0.15),
            };
            let dot = div().size(px(6.0)).flex_none().rounded_full().bg(green).shadow(vec![gpui::BoxShadow {
                color: green.opacity(halo.1),
                offset: gpui::point(px(0.0), px(0.0)),
                blur_radius: px(0.0),
                spread_radius: px(halo.0),
            }]);
            body = body.child(
                div()
                    .relative()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(dot)
                    .child(if total == 1 { "tracker blocked" } else { "trackers blocked" })
                    .child(div().text_color(t.text).child(group_thousands(total)))
                    .children(self.probe("ntp-blocked")),
            );
            // The separator goes with the link (faded while the panel is open).
            body = body.child(div().w(px(1.0)).h(px(12.0)).bg(t.over.opacity(if panel_open { 0.0 } else { 0.15 })));
        }
        body = body.child(self.ntp_customize_pill(t, panel_open, cx));
        // Where the body is, for the window-level patch over the page's ring (`shell_dock_patch`).
        let cell = self.shell.ntp.dock.clone();
        body = body.child(canvas(move |bounds, _, _| cell.set(Some(bounds)), |_, _, _, _| {}).absolute().top_0().left_0().size_full());
        let corner = |i: u8| div().relative().size(px(k::DOCK_R)).flex_none().child(crate::browser_window::chrome::corner_mask(i, frame, k::DOCK_R, None));
        let dock = div().flex().items_end().child(corner(3)).child(body).child(corner(2));
        div()
            .absolute()
            .left_0()
            .right_0()
            .bottom(px(-dy * 1.6))
            .opacity(o)
            .flex()
            .justify_center()
            .child(dock)
            .into_any_element()
    }

    /// Quiet's Customize button: a small sliders icon in the page's bottom-right corner, muted,
    /// ink under the pointer, with the tooltip "Customize". On a photograph it sits on its own
    /// raised tile, so it reads on any picture. With online photographs a second one beside it
    /// brings the next. Nothing else at the bottom of the page.
    fn ntp_quiet_foot(&mut self, t: &Tokens, photo: bool, (o, _dy): (f32, f32), cx: &mut Context<Self>) -> AnyElement {
        let panel_open = self.ntp_dialog.is_some() || self.shell.ntp.panel.is_some();
        let mut row = div().absolute().right(px(k::CUSTOMIZE_INSET)).bottom(px(k::CUSTOMIZE_INSET)).opacity(o).flex().gap(px(6.0));
        if panel_open {
            return row.into_any_element();
        }
        if app::settings(cx).online_photos() {
            let tip: SharedString = match crate::online_photos::current() {
                Some(p) => format!("Next photo (this one is by {})", p.author).into(),
                None => "Next photo".into(),
            };
            let button = self.ntp_foot_button(("ntp-photo-next", 0), "forward", tip, t, photo, cx);
            row = row.child(focusable(button, t, act(cx, |_, _, cx| cx.defer(crate::online_photos::next_photo))));
        }
        let button = self.ntp_foot_button(("ntp-customize", 0), "sliders", "Customize".into(), t, photo, cx);
        row.child(focusable(button, t, act(cx, |this, window, cx| this.ntp_dialog_open(window, cx)))).into_any_element()
    }

    fn ntp_foot_button(&mut self, key: (&'static str, u64), icon: &'static str, tip: SharedString, t: &Tokens, photo: bool, cx: &mut Context<Self>) -> gpui::Stateful<Div> {
        let hv = self.shell_anim.hover(key);
        let button = div()
            .id(element_id(key))
            .relative()
            .size(px(k::CUSTOMIZE_BUTTON))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(t.r_ctl))
            .map(|d| if photo { d.bg(Tokens::mix(t.raised, t.lift, hv)).border_1().border_color(t.line) } else { d.bg(t.over.opacity(0.06 * hv)) })
            .cursor_pointer()
            .tooltip(crate::tooltip::tooltip(tip))
            .child(crate::assets::icon(icon, 16.0, Tokens::mix(if photo { t.muted } else { t.hint }, t.text, hv)))
            .children(self.probe(key.0));
        self.shell_hover(button, key, cx)
    }

    /// The dock's Customize link: muted, ink under the pointer (the site's `.dock-link`); opens
    /// the Customize panel (faded out while the panel is open).
    fn ntp_customize_pill(&mut self, t: &Tokens, hidden: bool, cx: &mut Context<Self>) -> AnyElement {
        let key = ("ntp-customize", 0);
        let hv = self.shell_anim.hover(key);
        let pill = div()
            .id(element_id(key))
            .relative()
            .h(px(24.0))
            .flex()
            .items_center()
            .gap(px(7.0))
            .px(px(4.0))
            .rounded(px(6.0))
            .cursor_pointer()
            .text_color(Tokens::mix(t.muted, t.text, hv))
            .child(crate::assets::icon("sliders", 13.0, Tokens::mix(t.muted, t.text, hv)))
            .child("customize")
            .children(self.probe("ntp-customize"));
        let pill = self.shell_hover(pill, key, cx);
        if hidden {
            return pill.opacity(0.0).into_any_element();
        }
        focusable(pill, t, act(cx, |this, window, cx| this.ntp_dialog_open(window, cx))).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn home_helpers() {
        assert_eq!(date_line(4, 10, 12), "Thursday 10 December");
        assert_eq!(clock_text(9, 5, true), ("09:05".to_string(), None));
        assert_eq!(clock_text(0, 5, false), ("12:05".to_string(), Some("AM")));
        assert_eq!(clock_text(12, 0, false), ("12:00".to_string(), Some("PM")));
        assert_eq!(clock_text(23, 59, false), ("11:59".to_string(), Some("PM")));
        assert_eq!(group_thousands(1_000_000), "1,000,000");
        assert_eq!(site_root("https://www.example.com:8443/a?b").as_deref(), Some("https://www.example.com:8443/"));
        assert_eq!(site_root("about:blank"), None);
        let rows: Vec<(String, String)> = [
            ("https://www.a.com/x", "A x"),
            ("https://a.com/y", "A y"),
            ("https://b.org/", "B"),
            ("https://c.net/", "C"),
        ]
        .iter()
        .map(|(u, t)| (u.to_string(), t.to_string()))
        .collect();
        let sites = distinct_sites(&rows, &["b.org".to_string()], 8);
        assert_eq!(sites.iter().map(|s| s.url.as_str()).collect::<Vec<_>>(), vec!["https://www.a.com/", "https://c.net/"]);
        assert_eq!(distinct_sites(&rows, &[], 1).len(), 1);
    }

    #[test]
    fn entrance_timeline() {
        // Before its delay a part is hidden and lowered; after it, in place.
        let (o, dy) = rise(0.0, k::DATE_DELAY);
        assert!(o < 1e-3 && (dy - k::RISE_Y).abs() < 1e-2);
        let (o, dy) = rise((k::DATE_DELAY + k::RISE) as f32, k::DATE_DELAY);
        assert!((o - 1.0).abs() < 1e-3 && dy.abs() < 1e-3);
        // Motion off: everything is in place at once.
        assert_eq!(rise(f32::INFINITY, k::FOOT_DELAY).0, 1.0);
        // The wipe starts after its delay and ends revealed; the sweep shows only meanwhile.
        let (w, s) = wipe_and_sweep(0.0, k::WIPE_DELAY);
        assert!(w < 1e-3 && s.is_none());
        let (w, s) = wipe_and_sweep((k::WIPE_DELAY + k::WIPE / 2) as f32, k::WIPE_DELAY);
        assert!(w > 0.2 && w < 0.8);
        let (x, a) = s.expect("sweeping");
        assert!(x > 0.2 && x < 0.9 && a > 0.9);
        let (w, s) = wipe_and_sweep(f32::INFINITY, k::WIPE_DELAY);
        assert!((w - 1.0).abs() < 1e-3 && s.is_none());
    }
}
