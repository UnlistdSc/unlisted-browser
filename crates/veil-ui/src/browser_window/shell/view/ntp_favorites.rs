//! The new tab page's row of favourites (Nero, prototype `#favs`).
//!
//! Favourites are the bookmarks at the top of the bookmarks (not in a folder), so they are the
//! same everywhere the bookmarks are, and nothing new is stored. With "Most visited" chosen
//! (Customize), the sites visited most fill the rest of the row. A favourite is added with the
//! last tile, edited or removed from the "…" on its tile, and reordered by dragging it onto
//! another favourite. Removing never deletes the bookmark: it moves into the "Other bookmarks"
//! folder (made when missing). A most visited site leaves the row with the × on its tile
//! (`new_tab.hidden_sites`). Names are the bookmark's title, else a short name taken from a page
//! title of the site (`site_name`), the domain only as a last resort. Icons are the sites' own
//! favicons as kept by `favicons`, or the site's monogram when none was seen yet.

use gpui::{
    AnyElement, App, AppContext, Context, Div, Entity, FontWeight, InteractiveElement, IntoElement, KeyDownEvent, MouseButton, ParentElement,
    Pixels, Point, Render, SharedString, StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder, px,
};
use veil_core::settings::{NTP_TILES_PER_ROW, TopSites};
use veil_design::nero::ntp as k;

use super::super::NtpSite;
use super::super::state::FavEdit;
use super::super::tokens::Tokens;
use super::ntp::{distinct_sites, rise, risen};
use super::primitives::{act, element_id, focusable};
use crate::app::{self, AppState};
use crate::browser_window::BrowserWindow;
use crate::text_input::{TextInput, TextInputEvent};

/// The folder a favourite moves to when it is removed from the new tab page (never deleted).
pub(super) const OTHER_BOOKMARKS: &str = "Other bookmarks";

/// A short readable name of a site from the title of one of its pages: the whole title when
/// short; else the part of it that names the site ("GitHub - rust-lang/rust" -> "GitHub",
/// "Typography - Wikipedia" -> "Wikipedia", "font-variant-numeric - CSS | MDN" -> "MDN");
/// `None` when nothing short fits (the caller falls back to the domain, `tile_label`).
pub(super) fn site_name(url: &str, title: &str) -> Option<String> {
    const SHORT: usize = 24;
    const PART: usize = 20;
    let title = title.trim();
    if title.is_empty() || title.contains("://") {
        return None;
    }
    let marked = [" - ", " | ", " — ", " – ", " · ", " : "].iter().fold(title.to_owned(), |s, sep| s.replace(sep, "\u{1f}"));
    let parts: Vec<&str> = marked.split('\u{1f}').map(str::trim).filter(|p| !p.is_empty()).collect();
    if parts.len() <= 1 {
        return (title.chars().count() <= SHORT).then(|| title.to_owned());
    }
    // A part that is (part of) the host's name.
    let host = crate::monogram::domain(url).to_ascii_lowercase();
    let squash = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase();
    let labels: Vec<&str> = host.split('.').filter(|l| l.len() >= 3 && *l != "www" && *l != "com" && *l != "org" && *l != "net").collect();
    if let Some(p) = parts.iter().find(|p| {
        let s = squash(p);
        s.len() >= 2 && p.chars().count() <= PART && labels.iter().any(|l| s.contains(l) || l.contains(s.as_str()))
    }) {
        return Some((*p).to_owned());
    }
    // Site names usually trail the page's own title.
    parts.last().filter(|p| p.chars().count() <= PART).map(|p| (*p).to_owned())
}

/// Names of well-known sites whose domain does not say them ("news.ycombinator.com" is Hacker
/// News), for a favourite added before any of its pages was visited. Compiled in: nothing is
/// looked up.
const WELL_KNOWN: [(&str, &str); 40] = [
    ("news.ycombinator.com", "Hacker News"),
    ("developer.mozilla.org", "MDN"),
    ("mail.google.com", "Gmail"),
    ("maps.google.com", "Google Maps"),
    ("drive.google.com", "Google Drive"),
    ("docs.google.com", "Google Docs"),
    ("calendar.google.com", "Google Calendar"),
    ("google.com", "Google"),
    ("youtube.com", "YouTube"),
    ("youtu.be", "YouTube"),
    ("github.com", "GitHub"),
    ("gitlab.com", "GitLab"),
    ("wikipedia.org", "Wikipedia"),
    ("theverge.com", "The Verge"),
    ("reddit.com", "Reddit"),
    ("x.com", "X"),
    ("twitter.com", "X"),
    ("stackoverflow.com", "Stack Overflow"),
    ("linkedin.com", "LinkedIn"),
    ("duckduckgo.com", "DuckDuckGo"),
    ("arstechnica.com", "Ars Technica"),
    ("theguardian.com", "The Guardian"),
    ("nytimes.com", "New York Times"),
    ("bbc.co.uk", "BBC"),
    ("bbc.com", "BBC"),
    ("outlook.live.com", "Outlook"),
    ("proton.me", "Proton"),
    ("chatgpt.com", "ChatGPT"),
    ("claude.ai", "Claude"),
    ("whatsapp.com", "WhatsApp"),
    ("instagram.com", "Instagram"),
    ("facebook.com", "Facebook"),
    ("netflix.com", "Netflix"),
    ("spotify.com", "Spotify"),
    ("twitch.tv", "Twitch"),
    ("figma.com", "Figma"),
    ("notion.so", "Notion"),
    ("docs.rs", "Docs.rs"),
    ("crates.io", "crates.io"),
    ("rust-lang.org", "Rust"),
];

/// The name of a well-known site (the most specific entry that matches the host).
fn well_known(host: &str) -> Option<&'static str> {
    let host = host.trim_start_matches("www.").to_ascii_lowercase();
    WELL_KNOWN
        .iter()
        .filter(|(d, _)| host == *d || host.strip_suffix(d).is_some_and(|rest| rest.ends_with('.')))
        .max_by_key(|(d, _)| d.len())
        .map(|(_, name)| *name)
}

/// Label under a tile when no title gives one: a well-known site's name, else the site's name
/// from its domain, without `www.` and the top-level domain, capitalised.
pub(super) fn tile_label(url: &str) -> String {
    let host = crate::monogram::domain(url);
    if let Some(name) = well_known(&host) {
        return name.to_owned();
    }
    // An address (127.0.0.1, [::1]) or a single-label host (localhost) is its own name.
    if host.parse::<std::net::IpAddr>().is_ok() || host.starts_with('[') {
        return host;
    }
    let name = host.rsplit_once('.').map_or(host.as_str(), |(n, _)| n);
    let name = name.rsplit('.').next().unwrap_or(name);
    let mut c = name.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => host.clone(),
    }
}

/// The tiles shown: the favourites, then (Most visited) the sites visited most that are not
/// favourites and not removed, up to `limit` tiles with one slot kept for the Add tile.
pub(super) fn row_sites(favorites: &[NtpSite], visited: &[NtpSite], mode: TopSites, hidden: impl Fn(&str) -> bool, limit: usize) -> Vec<NtpSite> {
    let room = limit.saturating_sub(1);
    let mut out: Vec<NtpSite> = favorites.iter().take(room).cloned().collect();
    if mode == TopSites::Frequent && out.len() < room {
        let skip: Vec<String> = out.iter().map(|s| crate::monogram::domain(&s.url)).collect();
        let rows: Vec<(String, String)> =
            visited.iter().filter(|s| !hidden(&crate::monogram::domain(&s.url))).map(|s| (s.url.clone(), s.title.clone())).collect();
        out.extend(distinct_sites(&rows, &skip, room - out.len()));
    }
    out
}

/// Where a favourite dropped on the one at `target_pos` goes among the top-level bookmarks:
/// its place (the dragged one takes the target's position, the target moves aside).
pub(super) fn drop_position(target_pos: i64) -> i64 {
    target_pos.max(0)
}

/// Drag payload of a favourite: its bookmark id.
#[derive(Clone)]
pub(super) struct FavDrag {
    id: i64,
    icon: Option<std::sync::Arc<gpui::RenderImage>>,
    url: String,
    title: String,
    coloured: bool,
    t: Tokens,
}

/// The tile under the pointer while a favourite is dragged.
struct FavGhost(FavDrag);

impl Render for FavGhost {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let d = &self.0;
        let t = &d.t;
        div()
            .size(px(k::FAV_TILE))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(t.r_ctl + 6.0))
            .bg(t.lift)
            .border_1()
            .border_color(t.accent)
            .shadow(t.lift_shadow())
            .child(fav_icon(d.icon.clone(), &d.url, &d.title, d.coloured, t))
    }
}

/// A site's icon on its tile: the favicon, else the coloured monogram (`signature.monograms`) or
/// the neutral one (its initial in muted ink straight on the raised tile).
fn fav_icon(icon: Option<std::sync::Arc<gpui::RenderImage>>, url: &str, title: &str, coloured: bool, t: &Tokens) -> AnyElement {
    match icon {
        Some(img) => gpui::img(gpui::ImageSource::Render(img)).size(px(k::FAV_ICON)).into_any_element(),
        None if coloured => super::sidebar::monogram_tile(url, title, k::FAV_ICON).into_any_element(),
        None => super::sidebar::neutral_monogram(url, title, k::FAV_ICON + 4.0, gpui::transparent_black(), t).into_any_element(),
    }
}

/// How the names under the tiles are drawn.
#[derive(Clone, Copy)]
pub(super) struct Names {
    pub fg: gpui::Hsla,
    pub muted: gpui::Hsla,
    /// On a photograph: full strength, with a soft shadow of the opposite shade.
    pub photo: bool,
}

impl Names {
    /// One name, `hv` (0..1) hovered.
    fn draw(self, name: SharedString, hv: f32) -> Div {
        let line = |colour: gpui::Hsla| div().w_full().px(px(2.0)).text_center().truncate().text_size(px(k::FAVORITE)).text_color(colour).child(name.clone());
        let shade = if self.fg.l > 0.5 { gpui::black() } else { gpui::white() };
        // Light text takes a soft dark halo; dark text only a light edge, or it would look blurred.
        let under: &[(f32, f32, f32)] = if self.fg.l > 0.5 { &[(0.0, 1.0, 0.45), (0.0, 2.0, 0.20), (1.0, 1.0, 0.16), (-1.0, 1.0, 0.16)] } else { &[(0.0, 1.0, 0.35)] };
        div()
            .relative()
            .w_full()
            .when(self.photo, |d| {
                d.children(under.iter().map(|&(x, y, a)| div().absolute().left(px(x)).right(px(-x)).top(px(y)).child(line(shade.opacity(a)))))
            })
            .child(line(if self.photo { self.fg } else { Tokens::mix(self.muted, self.fg, hv) }))
    }
}

impl BrowserWindow {
    /// The row of favourites (and most visited sites), rising into place `ms` into the entrance.
    pub(super) fn ntp_favs(&mut self, t: &Tokens, names: Names, ms: f32, cx: &mut Context<Self>) -> AnyElement {
        let nt = app::settings(cx).new_tab.clone();
        let rows = usize::from(nt.top_site_rows.clamp(1, 2));
        let limit = NTP_TILES_PER_ROW * rows;
        let sites = row_sites(&self.ntp_favorites, &self.ntp_sites, nt.top_sites, |h| nt.site_hidden(h), limit);
        let mut row = div()
            .flex()
            .flex_wrap()
            .justify_center()
            .gap(px(k::FAV_SPACING))
            .max_w(px(k::FAV_W * NTP_TILES_PER_ROW as f32 + k::FAV_SPACING * (NTP_TILES_PER_ROW - 1) as f32 + 1.0));
        let n = sites.len();
        for (i, site) in sites.into_iter().enumerate() {
            let tile = self.ntp_fav_tile(i, &site, names, t, cx);
            row = row.child(risen(div().child(tile), rise(ms, k::FAVS_DELAY + k::FAV_STAGGER * i as u64)));
        }
        let add = self.ntp_add_tile(t, cx);
        row = row.child(risen(div().child(add), rise(ms, k::FAVS_DELAY + k::FAV_STAGGER * n as u64)));
        row.into_any_element()
    }

    /// The face of a tile (56 px, raised; lifted while hovered) with `icon` in it. Quiet: a flat
    /// raised tile with a hairline, the hover a lighter fill (no shadow, no rise, no top light).
    fn ntp_fav_face(hv: f32, icon: AnyElement, t: &Tokens) -> Div {
        let r = t.r_ctl + 6.0;
        if t.nero {
            return div()
                .relative()
                .size(px(k::FAV_TILE))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(r))
                .bg(Tokens::mix(t.raised, t.lift, hv))
                .border_1()
                .border_color(t.line)
                .child(icon);
        }
        div()
            .relative()
            .top(px(-3.0 * hv))
            .size(px(k::FAV_TILE))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(r))
            .bg(Tokens::mix(t.raised.opacity(0.92), t.lift, hv))
            .border_1()
            .border_color(t.over.opacity(0.035 + 0.015 * hv))
            .shadow(vec![gpui::BoxShadow {
                color: gpui::black().opacity((0.9 + 0.05 * hv) * if t.dark { 1.0 } else { 0.2 }),
                offset: gpui::point(px(0.0), px(8.0 + 6.0 * hv)),
                blur_radius: px(20.0 + 4.0 * hv),
                spread_radius: px(-8.0 - 2.0 * hv),
            }])
            .child(super::sidebar::top_light(t.over.opacity(0.09 + 0.04 * hv), r, 1.0))
            .child(icon)
    }

    /// One favourite or most visited site.
    fn ntp_fav_tile(&mut self, i: usize, site: &NtpSite, names: Names, t: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        let key = ("ntp-fav", i as u64);
        let hv = self.shell_anim.hover(key);
        let icon = self.ntp_site_icon(&site.url, cx);
        // The bookmark's own title (unless it is only the domain-made name), else a name from a
        // page title of the site, the domain last.
        let own = site.title.trim();
        let label: SharedString = if site.bookmark.is_some() && !own.is_empty() && own != tile_label(&site.url) {
            own.to_owned().into()
        } else {
            // A well-known site by its name: its last page may have been anything ("x at DuckDuckGo").
            well_known(&crate::monogram::domain(&site.url))
                .map(str::to_owned)
                .or_else(|| site_name(&site.url, own))
                .or_else(|| self.ntp_known_name(&site.url))
                .unwrap_or_else(|| tile_label(&site.url))
                .into()
        };
        // The control on the face's corner: "…" (edit) on a favourite, × on a most visited site.
        let ctl_id = format!("ntp-fav-ctl-{i}");
        let (glyph, tip) = if site.bookmark.is_some() { ("more", "Edit favourite") } else { ("close", "Remove from the new tab page") };
        let ctl = div()
            .id(SharedString::from(ctl_id.clone()))
            .absolute()
            .top(px(-6.0))
            .right(px(-6.0))
            .size(px(22.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .bg(t.lift)
            .border_1()
            .border_color(t.line)
            .opacity(hv.max(0.001))
            .tooltip(crate::tooltip::tooltip(tip))
            .child(crate::assets::icon(glyph, 12.0, t.text))
            .children(self.probe(ctl_id));
        let ctl = match site.bookmark {
            Some((id, _)) => {
                let (url, title) = (site.url.clone(), site.title.clone());
                focusable(ctl, t, act(cx, move |this, window, cx| this.ntp_fav_edit_open(Some(id), &title, &url, window, cx)))
            }
            None => {
                let host = crate::monogram::domain(&site.url);
                focusable(
                    ctl,
                    t,
                    act(cx, move |_, _, cx| {
                        let host = host.strip_prefix("www.").unwrap_or(&host).to_owned();
                        app::update_settings(cx, move |s| s.new_tab.hidden_sites.push(host.clone()));
                        cx.notify();
                    }),
                )
            }
        }
        .rounded_full();
        let face = Self::ntp_fav_face(hv, fav_icon(icon.clone(), &site.url, &site.title, app::settings(cx).appearance.signature.monograms, t), t).child(ctl);
        let mut tile = div()
            .id(element_id(key))
            .relative()
            .w(px(k::FAV_W))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(9.0))
            .pt(px(6.0))
            .pb(px(4.0))
            .rounded(px(t.r_ctl))
            .cursor_pointer()
            .child(face)
            .child(names.draw(label, hv))
            .children(self.probe(format!("ntp-fav-{i}")));
        if let Some((id, pos)) = site.bookmark {
            let accent = t.accent;
            let drag = FavDrag { id, icon, url: site.url.clone(), title: site.title.clone(), coloured: app::settings(cx).appearance.signature.monograms, t: *t };
            tile = tile
                .on_drag(drag, |d: &FavDrag, _: Point<Pixels>, _: &mut Window, cx: &mut App| -> Entity<FavGhost> { cx.new(|_| FavGhost(d.clone())) })
                .drag_over::<FavDrag>(move |s, _, _, _| s.bg(accent.opacity(0.10)))
                .on_drop(cx.listener(move |this, d: &FavDrag, _, cx| this.ntp_fav_move(d.id, id, pos, cx)));
        }
        let tile = self.shell_hover(tile, key, cx);
        let url = site.url.clone();
        focusable(tile, t, act(cx, move |this, window, cx| this.navigate_text(&url, window, cx))).into_any_element()
    }

    /// The last tile: adds a favourite.
    fn ntp_add_tile(&mut self, t: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        let key = ("ntp-fav-add", 0);
        let hv = self.shell_anim.hover(key);
        let face = Self::ntp_fav_face(hv, crate::assets::icon("plus", 20.0, Tokens::mix(t.muted, t.text, hv)).into_any_element(), t);
        let tile = div()
            .id(element_id(key))
            .relative()
            .w(px(k::FAV_W))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(9.0))
            .pt(px(6.0))
            .pb(px(4.0))
            .rounded(px(t.r_ctl))
            .cursor_pointer()
            .child(face)
            .children(self.probe("ntp-fav-add"));
        let tile = self.shell_hover(tile, key, cx).tooltip(crate::tooltip::tooltip("Add a favourite"));
        focusable(tile, t, act(cx, |this, window, cx| this.ntp_fav_edit_open(None, "", "", window, cx))).into_any_element()
    }

    /// Moves favourite `id` to the place of favourite `target` (its bookmark position `pos`).
    fn ntp_fav_move(&mut self, id: i64, target: i64, pos: i64, cx: &mut Context<Self>) {
        if id == target {
            return;
        }
        let Some(storage) = cx.global::<AppState>().storage.clone() else { return };
        // Shown at once; the bookmarks are read again right after the move.
        if let (Some(from), Some(to)) = (
            self.ntp_favorites.iter().position(|s| s.bookmark.is_some_and(|(b, _)| b == id)),
            self.ntp_favorites.iter().position(|s| s.bookmark.is_some_and(|(b, _)| b == target)),
        ) {
            let s = self.ntp_favorites.remove(from);
            self.ntp_favorites.insert(to, s);
        }
        storage.move_bookmark(id, None, drop_position(pos));
        self.ntp_sites_at = None;
        self.ntp_refresh_sites(cx);
        cx.notify();
    }

    /// Opens the favourite editor: `id` an existing favourite, `None` a new one.
    fn ntp_fav_edit_open(&mut self, id: Option<i64>, title: &str, url: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.omni_close(cx);
        self.ntp_engine_menu = false;
        let field = |text: &str, placeholder: &'static str, window: &mut Window, cx: &mut Context<Self>| {
            let text = text.to_owned();
            cx.new(|cx| {
                let mut i = TextInput::new(window, cx);
                i.set_placeholder(placeholder, cx);
                i.set_select_all_on_focus(true);
                i.set_chrome(false, cx);
                i.set_text(&text, cx);
                i
            })
        };
        let name = field(title, "Name", window, cx);
        let address = field(url, "Address", window, cx);
        let on_event = |this: &mut Self, _: &Entity<TextInput>, ev: &TextInputEvent, _: &mut Window, cx: &mut Context<Self>| match ev {
            TextInputEvent::Submitted(_) | TextInputEvent::SubmittedReverse(_) | TextInputEvent::SubmittedWith(..) => this.ntp_fav_save(cx),
            TextInputEvent::Cancelled => this.ntp_fav_close(cx),
            _ => {}
        };
        let subs = vec![cx.subscribe_in(&name, window, on_event), cx.subscribe_in(&address, window, on_event)];
        (if id.is_some() { &name } else { &address }).read(cx).focus(window);
        self.shell.ntp.edit = Some(FavEdit { id, name, url: address, error: None, _subs: subs });
        cx.notify();
    }

    fn ntp_fav_close(&mut self, cx: &mut Context<Self>) {
        if self.shell.ntp.edit.take().is_some() {
            cx.notify();
        }
    }

    /// Saves the editor: a web address is required; the name defaults to the site's.
    fn ntp_fav_save(&mut self, cx: &mut Context<Self>) {
        let Some(edit) = &self.shell.ntp.edit else { return };
        let typed = edit.url.read(cx).text().trim().to_owned();
        let engine = app::settings(cx).search_engine();
        let url = match veil_core::omnibox::resolve(&typed, &engine) {
            Some(veil_core::omnibox::Resolved::Navigate(u)) if u.starts_with("https://") || u.starts_with("http://") => u,
            _ => {
                if let Some(e) = &mut self.shell.ntp.edit {
                    e.error = Some("Enter a web address, such as example.com.");
                }
                cx.notify();
                return;
            }
        };
        let name = edit.name.read(cx).text().trim().to_owned();
        let name = if name.is_empty() { self.ntp_known_name(&url).unwrap_or_else(|| tile_label(&url)) } else { name };
        let id = edit.id;
        if let Some(storage) = cx.global::<AppState>().storage.clone() {
            match id {
                Some(id) => storage.update_bookmark(id, &name, Some(url)),
                None => storage.add_bookmark_in(None, &name, &url),
            }
        }
        self.shell.ntp.edit = None;
        self.ntp_sites_at = None;
        self.ntp_refresh_sites(cx);
        cx.notify();
    }

    fn ntp_fav_remove(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.shell.ntp.edit.as_ref().and_then(|e| e.id) else { return };
        self.ntp_favorites.retain(|s| s.bookmark.is_none_or(|(b, _)| b != id));
        self.shell.ntp.edit = None;
        cx.notify();
        let Some(storage) = cx.global::<AppState>().storage.clone() else { return };
        // Out of the favourites, still a bookmark: into "Other bookmarks" (made when missing).
        // The storage worker runs requests in order, so the list read after `add_folder` has it.
        cx.spawn(async move |this, cx| {
            let find = |top: Vec<veil_storage::Bookmark>| top.into_iter().find(|b| b.is_folder && b.title == OTHER_BOOKMARKS).map(|b| b.id);
            let mut folder = find(storage.list_bookmarks(None).recv().await.unwrap_or_default());
            if folder.is_none() {
                storage.add_folder(None, OTHER_BOOKMARKS);
                folder = find(storage.list_bookmarks(None).recv().await.unwrap_or_default());
            }
            if let Some(f) = folder {
                storage.move_bookmark(id, Some(f), i64::MAX);
            }
            let _ = this.update(cx, |this, cx| {
                this.ntp_sites_at = None;
                this.ntp_refresh_sites(cx);
            });
        })
        .detach();
    }

    /// A short name for a site from the title of an open tab or a visited page on it.
    fn ntp_known_name(&self, url: &str) -> Option<String> {
        let host = crate::monogram::domain(url);
        let open = self.model.tabs().iter().map(|t| (t.url.as_str(), t.title.as_str()));
        let visited = self.ntp_sites.iter().map(|s| (s.url.as_str(), s.title.as_str()));
        open.chain(visited).filter(|(u, _)| crate::monogram::domain(u) == host).find_map(|(u, title)| site_name(u, title))
    }

    /// The editor card over the page, while open.
    pub(super) fn ntp_fav_editor(&mut self, t: &Tokens, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let edit = self.shell.ntp.edit.as_ref()?;
        let (name, url, error, existing) = (edit.name.clone(), edit.url.clone(), edit.error, edit.id.is_some());
        let field = |label: &'static str, input: Entity<TextInput>, focused: bool| {
            div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(div().text_size(px(k::PANEL_SECTION)).text_color(t.hint).child(label))
                .child(
                    div()
                        .h(px(t.geo.field + 4.0))
                        .flex()
                        .items_center()
                        .px(px(10.0))
                        .rounded(px(t.r_field.min(10.0)))
                        .bg(t.well)
                        .border_1()
                        .border_color(if focused { t.accent } else { t.line })
                        .text_size(px(k::PANEL_OPTION))
                        .text_color(t.text)
                        .child(input),
                )
        };
        let name_focused = name.read(cx).is_focused(window);
        let url_focused = url.read(cx).is_focused(window);
        let button = |this: &mut Self, id: &'static str, label: &'static str, primary: bool, f: fn(&mut Self, &mut Context<Self>), cx: &mut Context<Self>| {
            let el = div()
                .id(id)
                .relative()
                .h(px(32.0))
                .px(px(14.0))
                .flex()
                .items_center()
                .rounded(px(t.r_ctl))
                .text_size(px(k::PANEL_OPTION))
                .font_weight(FontWeight::MEDIUM)
                .when(primary, |d| d.bg(t.accent).text_color(t.accent_text))
                .when(!primary, |d| d.bg(t.raised).text_color(t.text).hover(|s| s.bg(t.lift)))
                .child(label)
                .children(this.probe(id));
            focusable(el, t, act(cx, move |this, _, cx| f(this, cx)))
        };
        let mut buttons = div().flex().items_center().gap(px(8.0));
        if existing {
            buttons = buttons.child(button(self, "ntp-fav-remove", "Remove", false, Self::ntp_fav_remove, cx));
        }
        buttons = buttons
            .child(div().flex_1())
            .child(button(self, "ntp-fav-cancel", "Cancel", false, Self::ntp_fav_close, cx))
            .child(button(self, "ntp-fav-save", if existing { "Save" } else { "Add" }, true, Self::ntp_fav_save, cx));
        let card = div()
            .id("ntp-fav-editor")
            .relative()
            .w(px(360.0))
            .flex()
            .flex_col()
            .gap(px(14.0))
            .p(px(20.0))
            .rounded(px(t.r_panel))
            .bg(t.pop)
            .border_1()
            .border_color(t.over.opacity(0.07))
            .shadow(t.pop_shadow())
            .when(!t.nero, |d| d.child(super::sidebar::top_light(t.over.opacity(0.09), t.r_panel, 1.0)))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                if ev.keystroke.key == "escape" {
                    cx.stop_propagation();
                    this.ntp_fav_close(cx);
                }
            }))
            .child(
                div()
                    .text_size(px(k::PANEL_TITLE))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(t.text)
                    .child(if existing { "Edit favourite" } else { "Add a favourite" }),
            )
            .child(field("Name", name, name_focused))
            .child(field("Address", url, url_focused))
            .children(error.map(|e| div().text_size(px(k::PANEL_SECTION)).text_color(t.danger).child(e)))
            .child(
                div()
                    .text_size(px(k::PANEL_SECTION))
                    .text_color(t.hint)
                    .child(if existing {
                        "Favourites are the bookmarks at the top of your bookmarks. Remove moves this one to Other bookmarks: it stays a bookmark."
                    } else {
                        "Favourites are the bookmarks at the top of your bookmarks."
                    }),
            )
            .child(buttons)
            .children(self.probe("ntp-fav-editor-card"));
        Some(
            div()
                .id("ntp-fav-backdrop")
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .bg(gpui::black().opacity(0.32))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        this.ntp_fav_close(cx);
                    }),
                )
                .child(card)
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn site(url: &str, bookmark: Option<(i64, i64)>) -> NtpSite {
        NtpSite { url: url.into(), title: String::new(), bookmark }
    }

    #[test]
    fn labels() {
        // Well-known sites by name, the most specific entry first; others from the domain.
        assert_eq!(tile_label("https://news.ycombinator.com/"), "Hacker News");
        assert_eq!(tile_label("https://www.youtube.com/watch?v=1"), "YouTube");
        assert_eq!(tile_label("https://mail.google.com/"), "Gmail");
        assert_eq!(tile_label("https://www.google.com/"), "Google");
        assert_eq!(tile_label("https://notx.com/"), "Notx");
        assert_eq!(tile_label("https://www.example.org/"), "Example");
        assert_eq!(tile_label("http://127.0.0.1:8080/"), "127.0.0.1");
        // Names from page titles (the audit's "Ycombinator" becomes "Hacker News").
        assert_eq!(site_name("https://news.ycombinator.com/", "Hacker News").as_deref(), Some("Hacker News"));
        assert_eq!(site_name("https://github.com/rust-lang/rust", "GitHub - rust-lang/rust: Empowering everyone").as_deref(), Some("GitHub"));
        assert_eq!(site_name("https://en.wikipedia.org/wiki/Typography", "Typography - Wikipedia").as_deref(), Some("Wikipedia"));
        assert_eq!(site_name("https://developer.mozilla.org/x", "font-variant-numeric - CSS | MDN").as_deref(), Some("MDN"));
        assert_eq!(site_name("https://www.theverge.com/", "The Verge").as_deref(), Some("The Verge"));
        // Nothing short: the domain is the last resort.
        assert_eq!(site_name("https://doc.rust-lang.org/book/", "The Rust Programming Language Book Edition"), None);
        assert_eq!(site_name("https://a.com/", ""), None);
        assert_eq!(site_name("https://a.com/", "https://a.com/"), None);
    }

    #[test]
    fn favourites_first_then_most_visited() {
        let favs = vec![site("https://a.com/", Some((1, 0))), site("https://b.com/", Some((2, 2)))];
        let visited = vec![site("https://www.a.com/", None), site("https://c.com/", None), site("https://d.com/", None), site("https://e.com/", None)];
        let hidden = |h: &str| h == "d.com";
        let row = row_sites(&favs, &visited, TopSites::Frequent, hidden, 5);
        // One slot stays for the Add tile; a.com is a favourite already, d.com was removed.
        assert_eq!(row.iter().map(|s| s.url.as_str()).collect::<Vec<_>>(), vec!["https://a.com/", "https://b.com/", "https://c.com/", "https://e.com/"]);
        // Favourites only.
        assert_eq!(row_sites(&favs, &visited, TopSites::Favorites, hidden, 8).len(), 2);
        // A full row of favourites still leaves the Add tile its slot.
        let many: Vec<NtpSite> = (0..10).map(|i| site(&format!("https://s{i}.com/"), Some((i, i)))).collect();
        assert_eq!(row_sites(&many, &visited, TopSites::Frequent, hidden, 8).len(), 7);
        assert_eq!(drop_position(3), 3);
    }
}
