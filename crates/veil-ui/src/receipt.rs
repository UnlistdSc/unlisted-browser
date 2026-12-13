//! Privacy Receipt (spec A9.9) — `veil://privacy`.
//!
//! * [`record`] is called by the browser window for every `EngineEvent::RequestsBlocked`
//!   with the page URL of the view (first party). Memory only: nothing is persisted, nothing
//!   leaves the process. Normal and private records live in separate logs and a window only
//!   ever reads the log of its own mode.
//! * Bounded: the latest [`MAX_EVENTS`] events plus capped aggregates ([`MAX_HOSTS`] hosts,
//!   [`MAX_SITES`] sites). Past the caps the counts stay exact in the totals and the overflow
//!   is shown as "other hosts"; sites past the cap simply have no per-site view.
//! * Only hosts are stored, never full URLs.
//! * [`ReceiptView::new`] is the page entity the shell embeds for `Route::Privacy`.

use std::collections::{HashMap, VecDeque};
use std::rc::Rc;

use gpui::{
    App, Context, Div, FocusHandle, Focusable, FontWeight, Global, InteractiveElement, IntoElement, ParentElement, Render,
    SharedString, StatefulInteractiveElement, Styled, Subscription, Window, div, prelude::*, px,
};
use veil_core::routes::{Route, SettingsSection};
use veil_engine::{BlockedItem, ResourceKind};

use crate::app;
use crate::platform;
use crate::settings_window::settings::controls::{
    Act, ButtonKind, Pal, button, heading, interactive, label_small, note, tnum,
};
use crate::theme::{ThemeExt, font_family};

const MAX_EVENTS: usize = 2000;
const MAX_HOSTS: usize = 1000;
const MAX_SITES: usize = 500;
/// Rows shown in the page (the log itself keeps [`MAX_EVENTS`]).
const SHOW_EVENTS: usize = 200;
const SHOW_HOSTS: usize = 25;
const SHOW_SITES: usize = 100;
const UNKNOWN_SITE: &str = "unknown";

// ---- store -----------------------------------------------------------------------------------

#[derive(Default, Clone)]
struct Agg {
    total: u64,
    kinds: HashMap<ResourceKind, u64>,
    hosts: HashMap<String, u64>,
    /// Blocked requests whose host was not tracked because [`MAX_HOSTS`] was reached.
    other_hosts: u64,
}

impl Agg {
    fn add(&mut self, host: &str, kind: ResourceKind) {
        self.total += 1;
        *self.kinds.entry(kind).or_default() += 1;
        if self.hosts.contains_key(host) || self.hosts.len() < MAX_HOSTS {
            *self.hosts.entry(host.to_owned()).or_default() += 1;
        } else {
            self.other_hosts += 1;
        }
    }

    /// Kinds with a non-zero count, most blocked first (ties by label).
    fn kinds_sorted(&self) -> Vec<(ResourceKind, u64)> {
        let mut v: Vec<_> = self.kinds.iter().map(|(k, n)| (*k, *n)).collect();
        v.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| kind_label(a.0).cmp(kind_label(b.0))));
        v
    }

    fn hosts_sorted(&self) -> Vec<(&str, u64)> {
        let mut v: Vec<_> = self.hosts.iter().map(|(h, n)| (h.as_str(), *n)).collect();
        v.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
        v
    }
}

#[derive(Clone)]
struct Event {
    time: (u32, u32, u32),
    kind: ResourceKind,
    host: String,
    site: String,
}

/// One privacy mode's record.
#[derive(Default)]
struct Log {
    events: VecDeque<Event>,
    all: Agg,
    sites: HashMap<String, Agg>,
}

impl Log {
    fn record(&mut self, site: &str, time: (u32, u32, u32), items: &[BlockedItem]) {
        for it in items {
            self.all.add(&it.host, it.kind);
            if self.sites.contains_key(site) || self.sites.len() < MAX_SITES {
                self.sites.entry(site.to_owned()).or_default().add(&it.host, it.kind);
            }
            self.events.push_back(Event { time, kind: it.kind, host: it.host.clone(), site: site.to_owned() });
            if self.events.len() > MAX_EVENTS {
                self.events.pop_front();
            }
        }
    }

    fn agg(&self, scope: &Scope) -> Option<&Agg> {
        match scope {
            Scope::Session => Some(&self.all),
            Scope::Site(s) => self.sites.get(s),
        }
    }

    /// Latest events first, at most `limit`, plus how many events of the scope the log holds.
    fn recent(&self, scope: &Scope, limit: usize) -> (Vec<&Event>, usize) {
        let matches = |e: &&Event| match scope {
            Scope::Session => true,
            Scope::Site(s) => e.site == *s,
        };
        let held = self.events.iter().filter(matches).count();
        (self.events.iter().rev().filter(matches).take(limit).collect(), held)
    }

    /// Sites with blocked requests, most blocked first.
    fn sites_sorted(&self) -> Vec<(&str, u64)> {
        let mut v: Vec<_> = self.sites.iter().map(|(s, a)| (s.as_str(), a.total)).collect();
        v.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
        v
    }
}

#[derive(Default)]
struct ReceiptStore {
    normal: Log,
    private: Log,
    /// "View receipt" from a shield popover: (private, site host). Consumed by the first
    /// receipt page of that mode.
    request: Option<(bool, String)>,
}

impl Global for ReceiptStore {}

impl ReceiptStore {
    fn log(&self, private: bool) -> &Log {
        if private { &self.private } else { &self.normal }
    }
}

fn ensure(cx: &mut App) {
    if !cx.has_global::<ReceiptStore>() {
        cx.set_global(ReceiptStore::default());
    }
}

/// Site (first party) of a page URL: its host, or "unknown" when there is none.
fn site_of(page_url: &str) -> String {
    crate::site_info::host_of(page_url).filter(|h| h != "about").unwrap_or_else(|| UNKNOWN_SITE.to_owned())
}

/// Records blocked requests of one view. `page_url` is the view's current top-level URL.
pub(crate) fn record(cx: &mut App, private: bool, page_url: &str, items: &[BlockedItem]) {
    if items.is_empty() {
        return;
    }
    ensure(cx);
    if !private {
        crate::blocked_stats::add(cx, items.len() as u64);
    }
    let site = site_of(page_url);
    let time = platform::local_time();
    cx.update_global::<ReceiptStore, _>(|s, _| {
        let log = if private { &mut s.private } else { &mut s.normal };
        log.record(&site, time, items);
    });
}

/// Shield popover "View receipt": open the receipt tab scoped to the site of `page_url`.
pub(crate) fn open_for_site(cx: &mut App, private: bool, page_url: &str) {
    ensure(cx);
    let site = site_of(page_url);
    cx.update_global::<ReceiptStore, _>(|s, _| s.request = Some((private, site)));
    app::open_route_in_active_window(cx, Route::Privacy);
}

/// The receipt at the end of the shield panel (redesign PRD phase 4, touch 6).
pub(crate) struct SiteReceipt {
    /// Blocked hosts of the site, most blocked first.
    pub lines: Vec<(String, u64)>,
    /// Hosts not listed (past `limit`, or past the host cap) and their requests.
    pub rest_hosts: usize,
    pub rest: u64,
    pub total: u64,
}

/// What was blocked on the site of `page_url` in this session (memory only), or `None`.
pub(crate) fn site_receipt(cx: &App, private: bool, page_url: &str, limit: usize) -> Option<SiteReceipt> {
    let store = cx.try_global::<ReceiptStore>()?;
    let agg = store.log(private).sites.get(&site_of(page_url))?;
    let sorted = agg.hosts_sorted();
    let lines: Vec<(String, u64)> = sorted.iter().take(limit).map(|(h, n)| ((*h).to_owned(), *n)).collect();
    let rest_hosts = sorted.len().saturating_sub(limit) + usize::from(agg.other_hosts > 0);
    let rest = sorted.iter().skip(limit).map(|(_, n)| n).sum::<u64>() + agg.other_hosts;
    Some(SiteReceipt { lines, rest_hosts, rest, total: agg.total })
}

/// Requests blocked since VEIL started in this privacy mode, and on how many sites.
#[allow(dead_code)] // for the full statistics in the Shield (the new tab page shows only the count)
pub(crate) fn session_totals(cx: &App, private: bool) -> (u64, usize) {
    cx.try_global::<ReceiptStore>().map_or((0, 0), |s| {
        let log = s.log(private);
        (log.all.total, log.sites.len())
    })
}

/// Menu entry: opening the page without a site drops a stale scope request.
pub(crate) fn forget_scope_request(cx: &mut App) {
    if cx.has_global::<ReceiptStore>() {
        cx.global_mut::<ReceiptStore>().request = None;
    }
}

/// Clears the receipt of one privacy mode (e.g. when the last private window closes).
pub(crate) fn clear(cx: &mut App, private: bool) {
    if !cx.has_global::<ReceiptStore>() {
        return;
    }
    cx.update_global::<ReceiptStore, _>(|s, _| {
        if private {
            s.private = Log::default();
        } else {
            s.normal = Log::default();
        }
    });
}

fn kind_label(k: ResourceKind) -> &'static str {
    match k {
        ResourceKind::Document => "Page",
        ResourceKind::Subdocument => "Frame",
        ResourceKind::Stylesheet => "Stylesheet",
        ResourceKind::Script => "Script",
        ResourceKind::Image => "Image",
        ResourceKind::Font => "Font",
        ResourceKind::Media => "Media",
        ResourceKind::Xhr => "XHR",
        ResourceKind::Fetch => "Fetch",
        ResourceKind::Ping => "Ping",
        ResourceKind::WebSocket => "WebSocket",
        ResourceKind::Other => "Other",
    }
}

fn requests(n: u64) -> String {
    if n == 1 { "1 request blocked".into() } else { format!("{n} requests blocked") }
}

// ---- view ------------------------------------------------------------------------------------

#[derive(Clone, PartialEq, Eq, Debug)]
enum Scope {
    Session,
    Site(String),
}

pub(crate) struct ReceiptView {
    focus: FocusHandle,
    private: bool,
    scope: Scope,
    _sub: Subscription,
}

impl ReceiptView {
    pub(crate) fn new(private: bool, _window: &mut Window, cx: &mut Context<Self>) -> Self {
        ensure(cx);
        // Re-render when something is recorded; also picks up scope requests.
        let sub = cx.observe_global::<ReceiptStore>(|this, cx| {
            this.take_request(cx);
            cx.notify();
        });
        let mut this = Self { focus: cx.focus_handle(), private, scope: Scope::Session, _sub: sub };
        this.take_request(cx);
        this
    }

    fn take_request(&mut self, cx: &mut Context<Self>) {
        let mine = cx.global::<ReceiptStore>().request.as_ref().is_some_and(|(p, _)| *p == self.private);
        if !mine {
            return;
        }
        if let Some((_, site)) = cx.global_mut::<ReceiptStore>().request.take() {
            self.scope = Scope::Site(site);
        }
    }

    fn act(cx: &Context<Self>, f: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static) -> Act {
        let this = cx.entity().downgrade();
        Rc::new(move |window, app| {
            this.update(app, |s, cx| f(s, window, cx)).ok();
        })
    }

    fn rail_item(id: impl Into<gpui::ElementId>, label: &str, count: u64, selected: bool, p: &Pal, act: Act) -> gpui::Stateful<Div> {
        let (hover, sel) = (p.st.hover, p.st.selected);
        let el = div()
            .id(id)
            .h(px(36.))
            .px(px(8.))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .rounded(px(p.r_btn))
            .border_1()
            .border_color(gpui::transparent_black())
            .text_color(if selected { p.text } else { p.text2 })
            .when(selected, move |d| d.bg(sel).font_weight(FontWeight::MEDIUM))
            .when(!selected, move |d| d.hover(move |s| s.bg(hover)))
            .child(div().min_w_0().truncate().child(SharedString::from(label.to_owned())))
            .child(tnum(div().text_size(px(12.)).text_color(p.text3).child(SharedString::from(count.to_string()))));
        interactive(el, true, p, act)
    }

    fn header(&self, p: &Pal, empty: bool, cx: &mut Context<Self>) -> Div {
        let private = self.private;
        let settings = Self::act(cx, |_, _, cx| app::open_route_in_active_window(cx, Route::Settings(SettingsSection::Privacy)));
        let clear_act = Self::act(cx, move |this, _, cx| {
            this.scope = Scope::Session;
            clear(cx, private);
        });
        div()
            .h(px(56.))
            .w_full()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(12.))
            .px(px(24.))
            .border_b_1()
            .border_color(p.border)
            .child(div().font_family(crate::theme::TITLE_FONT).text_size(px(20.)).line_height(px(26.)).font_weight(gpui::FontWeight::SEMIBOLD).text_color(p.text).child("Privacy"))
            .child(div().flex_1())
            .child(button("receipt-settings", "Protection settings", ButtonKind::Normal, true, p, settings))
            .child(button("receipt-clear", "Clear receipt", ButtonKind::Normal, !empty, p, clear_act))
    }

    fn rail(&self, p: &Pal, store: &ReceiptStore, cx: &Context<Self>) -> gpui::Stateful<Div> {
        let log = store.log(self.private);
        let mut rail = div()
            .id("receipt-rail")
            .w(px(208.))
            .flex_none()
            .h_full()
            .flex()
            .flex_col()
            .gap(px(2.))
            .p(px(12.))
            .overflow_y_scroll()
            .bg(p.sidebar);
        let all = Self::act(cx, |this, _, cx| {
            this.scope = Scope::Session;
            cx.notify();
        });
        rail = rail.child(Self::rail_item("receipt-scope-session", "This session", log.all.total, self.scope == Scope::Session, p, all));
        let mut sites: Vec<(String, u64)> = log.sites_sorted().into_iter().take(SHOW_SITES).map(|(s, n)| (s.to_owned(), n)).collect();
        // A site opened from the shield with nothing blocked yet stays selectable.
        if let Scope::Site(s) = &self.scope
            && !sites.iter().any(|(h, _)| h == s)
        {
            sites.insert(0, (s.clone(), 0));
        }
        if !sites.is_empty() {
            rail = rail.child(div().px(px(8.)).pt(px(12.)).pb(px(4.)).child(label_small("Sites", p)));
        }
        for (i, (site, n)) in sites.into_iter().enumerate() {
            let selected = self.scope == Scope::Site(site.clone());
            let target = site.clone();
            let act = Self::act(cx, move |this, _, cx| {
                this.scope = Scope::Site(target.clone());
                cx.notify();
            });
            rail = rail.child(Self::rail_item(("receipt-scope-site", i), &site, n, selected, p, act));
        }
        rail
    }

    fn content(&self, p: &Pal, store: &ReceiptStore, cx: &App) -> gpui::Stateful<Div> {
        let log = store.log(self.private);
        let st = app::settings(cx);
        let mut col = div().id("receipt-content").w_full().flex().flex_col().gap(px(16.)).pb(px(24.));

        if !st.content_blocking_enabled() {
            col = col.child(note("Content blocking is turned off in settings, so new requests are not being blocked.", p));
        } else if let Scope::Site(site) = &self.scope
            && st.privacy.blocking_exceptions.iter().any(|e| e.eq_ignore_ascii_case(site))
        {
            col = col.child(note("Content blocking is turned off for this site.", p));
        }
        col = col.child(note(
            if self.private {
                "Kept in memory for private windows only. Nothing is saved, and it is gone when the last private window closes."
            } else {
                "Kept in memory only. Nothing is saved, and it is gone when Unlisted closes."
            },
            p,
        ));

        let scope_name = match &self.scope {
            Scope::Session => "this session".to_owned(),
            Scope::Site(s) => s.clone(),
        };
        let Some(agg) = log.agg(&self.scope).filter(|a| a.total > 0) else {
            let title = match &self.scope {
                Scope::Session => "Nothing has been blocked this session".to_owned(),
                Scope::Site(s) => format!("Nothing has been blocked on {s} this session"),
            };
            return col.child(crate::library_window::empty_line("shield", &title, p));
        };

        col = col.child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(heading(SharedString::from(requests(agg.total)), p))
                .child(note(SharedString::from(format!("Scope: {scope_name}")), p)),
        );

        // Count rows inside a card: label, a share-of-total bar, the count.
        let total = agg.total.max(1) as f32;
        let ren = crate::browser_window::renaissance_enabled();
        let count_row = |label: &str, n: u64| {
            div()
                .h(px(36.))
                .mx(px(14.))
                .flex()
                .items_center()
                .gap(px(12.))
                .border_t_1()
                .border_color(p.border)
                .child(div().flex_1().min_w_0().truncate().child(SharedString::from(label.to_owned())))
                .when(!ren, |d| {
                    d.child(
                        div()
                            .w(px(72.))
                            .h(px(4.))
                            .flex_none()
                            .rounded_full()
                            .bg(p.st.border_strong)
                            .child(div().h_full().w(px(72. * (n as f32 / total).clamp(0.02, 1.))).rounded_full().bg(p.accent)),
                    )
                })
                .child(tnum(div().w(px(48.)).flex_none().flex().justify_end().text_color(p.text2).child(SharedString::from(n.to_string()))))
        };
        let card = |d: Div| {
            if ren {
                return d;
            }
            let mut c = d.py(px(2.)).rounded(px(p.r_dialog)).border_1().border_color(p.border).bg(p.elevated).overflow_hidden();
            c.style().box_shadow = Some(crate::settings_window::settings::fx::shadow(1, p));
            c
        };

        let mut by_kind = div().flex().flex_col();
        for (k, n) in agg.kinds_sorted() {
            by_kind = by_kind.child(count_row(kind_label(k), n));
        }
        col = col.child(div().flex().flex_col().child(div().px(px(4.)).pb(px(8.)).child(label_small("By type", p))).child(card(by_kind)));

        let hosts = agg.hosts_sorted();
        let mut by_host = div().flex().flex_col();
        for (h, n) in hosts.iter().take(SHOW_HOSTS) {
            by_host = by_host.child(count_row(h, *n));
        }
        let hidden_hosts = hosts.len().saturating_sub(SHOW_HOSTS);
        if hidden_hosts > 0 {
            by_host = by_host.child(div().mx(px(14.)).py(px(8.)).border_t_1().border_color(p.border).child(note(format!("and {hidden_hosts} more hosts"), p)));
        }
        if agg.other_hosts > 0 {
            by_host = by_host.child(count_row("Other hosts (not tracked individually)", agg.other_hosts));
        }
        col = col.child(div().flex().flex_col().child(div().px(px(4.)).pb(px(8.)).child(label_small("By blocked host", p))).child(card(by_host)));

        let (events, held) = log.recent(&self.scope, SHOW_EVENTS);
        let cell = |w: Option<f32>| {
            let d = div().min_w_0().truncate();
            match w {
                Some(w) => d.w(px(w)).flex_none(),
                None => d.flex_1(),
            }
        };
        let mut recent = div().flex().flex_col().child(div().px(px(8.)).pb(px(4.)).child(label_small("Recent", p)));
        recent = recent.child(
            div()
                .h(px(28.))
                .px(px(8.))
                .flex()
                .items_center()
                .gap(px(12.))
                .text_size(px(12.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(p.text3)
                .border_b_1()
                .border_color(p.border)
                .child(cell(Some(64.)).child("Time"))
                .child(cell(Some(88.)).child("Type"))
                .child(cell(None).child("Blocked host"))
                .child(cell(Some(200.)).child("Site")),
        );
        for e in events {
            let (h, m, s) = e.time;
            recent = recent.child(
                div()
                    .h(px(28.))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(tnum(cell(Some(64.)).text_color(p.text3).child(SharedString::from(format!("{h:02}:{m:02}:{s:02}")))))
                    .child(cell(Some(88.)).text_color(p.text2).child(kind_label(e.kind)))
                    .child(cell(None).child(SharedString::from(e.host.clone())))
                    .child(cell(Some(200.)).text_color(p.text2).child(SharedString::from(e.site.clone()))),
            );
        }
        if held > SHOW_EVENTS || agg.total as usize > held {
            recent = recent.child(div().px(px(8.)).pt(px(4.)).child(note(
                format!("Showing the latest {} of {} requests blocked.", held.min(SHOW_EVENTS), agg.total),
                p,
            )));
        }
        col.child(recent)
    }
}

impl Focusable for ReceiptView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for ReceiptView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let p = crate::library_window::pal(&theme);
        let (rail, content, empty) = {
            let store = cx.global::<ReceiptStore>();
            let empty = store.log(self.private).all.total == 0;
            (self.rail(&p, store, cx), self.content(&p, store, cx), empty)
        };
        let body = div().flex_1().min_w_0().min_h(px(0.)).flex().justify_center().child(
            div().id("receipt-scroll").w_full().max_w(px(960.)).h_full().flex().flex_col().px(px(32.)).pt(px(16.)).overflow_y_scroll().child(content),
        );
        div()
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .bg(p.surface)
            .text_color(p.text)
            .font_family(font_family(&theme.typography.ui_font, false))
            .text_size(px(p.size))
            .track_focus(&self.focus)
            .child(self.header(&p, empty, cx))
            .child(div().flex_1().min_h(px(0.)).flex().child(rail).child(body))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(host: &str, kind: ResourceKind) -> BlockedItem {
        BlockedItem { host: host.into(), kind }
    }

    #[test]
    fn aggregates_by_kind_host_and_site() {
        let mut log = Log::default();
        log.record("a.com", (1, 2, 3), &[item("t.net", ResourceKind::Script), item("t.net", ResourceKind::Image)]);
        log.record("b.com", (1, 2, 4), &[item("t.net", ResourceKind::Script), item("x.org", ResourceKind::Xhr)]);
        assert_eq!(log.all.total, 4);
        assert_eq!(log.all.hosts["t.net"], 3);
        assert_eq!(log.all.kinds_sorted()[0], (ResourceKind::Script, 2));
        assert_eq!(log.agg(&Scope::Site("a.com".into())).unwrap().total, 2);
        assert!(log.agg(&Scope::Site("c.com".into())).is_none());
        let (recent, held) = log.recent(&Scope::Site("b.com".into()), 10);
        assert_eq!((recent.len(), held), (2, 2));
        // Newest first.
        assert_eq!(recent[0].host, "x.org");
        assert_eq!(log.sites_sorted().len(), 2);
    }

    #[test]
    fn events_are_bounded_but_totals_stay_exact() {
        let mut log = Log::default();
        let batch: Vec<_> = (0..500).map(|_| item("t.net", ResourceKind::Image)).collect();
        for _ in 0..5 {
            log.record("a.com", (0, 0, 0), &batch);
        }
        assert_eq!(log.events.len(), MAX_EVENTS);
        assert_eq!(log.all.total, 2500);
    }

    #[test]
    fn host_and_site_caps_overflow_honestly() {
        let mut log = Log::default();
        for i in 0..(MAX_HOSTS + 5) {
            log.record("a.com", (0, 0, 0), &[item(&format!("h{i}.net"), ResourceKind::Script)]);
        }
        assert_eq!(log.all.hosts.len(), MAX_HOSTS);
        assert_eq!(log.all.other_hosts, 5);
        assert_eq!(log.all.total, (MAX_HOSTS + 5) as u64);
        for i in 0..(MAX_SITES + 3) {
            log.record(&format!("s{i}.com"), (0, 0, 0), &[item("t.net", ResourceKind::Script)]);
        }
        assert_eq!(log.sites.len(), MAX_SITES);
    }

    #[test]
    fn normal_and_private_are_separate() {
        let mut s = ReceiptStore::default();
        s.private.record("a.com", (0, 0, 0), &[item("t.net", ResourceKind::Script)]);
        assert_eq!(s.log(true).all.total, 1);
        assert_eq!(s.log(false).all.total, 0);
    }

    #[test]
    fn site_names() {
        assert_eq!(site_of("https://www.Example.com:8080/a?b"), "www.example.com");
        assert_eq!(site_of(""), UNKNOWN_SITE);
        assert_eq!(site_of("about:blank"), UNKNOWN_SITE);
        assert_eq!(requests(1), "1 request blocked");
        assert_eq!(requests(12), "12 requests blocked");
    }
}
