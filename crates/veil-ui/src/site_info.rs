//! Shields panel (the address-bar lock and the toolbar shield open it), D-033 / D-034.
//!
//! Laid out like Brave's Shields: the site and a large Shields switch, what was blocked on the
//! page (the list of blocked hosts unfolds under it), "Advanced controls" (trackers & ads, HTTPS
//! upgrade, scripts, fingerprinting, cookies and "Forget me when I close this site"), the Filter
//! lists and Global settings buttons, then the connection and the site's permissions.
//!
//! Embedding: build a [`SiteInfo`] when the panel opens (and call [`reset_ui`]) and render
//! `site_info::panel(info, on_reload, measure, max_h, cx)` inside an anchored overlay. Every
//! setting goes through `app::update_settings`, `permission_prompt` or the callbacks given here;
//! only which drop-down or list is unfolded lives in this module. The caller closes the panel
//! (outside click / Esc).

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, InteractiveElement, IntoElement, ParentElement, RenderImage, SharedString,
    StatefulInteractiveElement, Styled, Window, div, px,
};
use veil_design::type_scale as ts;

use crate::app;
use crate::permission_prompt;
use crate::settings_window::settings::controls::{Act, ButtonKind, Pal, button, heading, interactive, note, row, toggle};
use crate::theme::ThemeExt;

/// State captured when the panel opens.
#[derive(Clone)]
pub(crate) struct SiteInfo {
    /// e.g. `https://example.com` (scheme, host, optional port).
    pub origin: String,
    /// Page was loaded over https.
    pub secure: bool,
    pub private: bool,
    pub blocked_requests: u32,
    /// The site's Shields when the panel opened (a change asks for a reload).
    pub shields_at_open: Option<veil_engine::SiteShields>,
    /// The page's icon, when it has one.
    pub icon: Option<Arc<RenderImage>>,
}

/// Panel width.
pub(crate) const PANEL_W: f32 = 400.0;
/// Width of the drop-down buttons of the advanced controls.
const SELECT_W: f32 = 150.0;
/// Hosts listed when the blocked list is unfolded.
const LIST_LINES: usize = 12;

/// A drop-down of the advanced controls.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Select {
    Trackers,
    Fingerprinting,
    Cookies,
}

/// What is unfolded in the panel (reset each time it opens).
#[derive(Clone, Copy)]
struct PanelUi {
    select: Option<Select>,
    list: bool,
    /// The technical details (connection, permissions, receipt) are unfolded.
    details: bool,
}

thread_local! {
    static UI: Cell<PanelUi> = const { Cell::new(PanelUi { select: None, list: false, details: false }) };
}

/// Folds every drop-down and the blocked list (the panel is opening).
pub(crate) fn reset_ui() {
    UI.set(PanelUi { select: None, list: false, details: false });
}

/// Whether the blocked list is unfolded, and which drop-down is (test state).
#[cfg(feature = "ui-test-hooks")]
pub(crate) fn unfolded() -> (bool, Option<&'static str>) {
    let u = UI.get();
    let select = u.select.map(|s| match s {
        Select::Trackers => "trackers",
        Select::Fingerprinting => "fingerprinting",
        Select::Cookies => "cookies",
    });
    (u.list, select)
}

fn ui_act(f: impl Fn(&mut PanelUi) + 'static) -> Act {
    Rc::new(move |w, _cx| {
        let mut u = UI.get();
        f(&mut u);
        UI.set(u);
        w.refresh();
    })
}

/// An element with a test probe over it (dev test hooks only).
fn probed(name: &'static str, el: impl IntoElement) -> AnyElement {
    div().relative().flex_none().child(el).child(probe_overlay(name)).into_any_element()
}

/// A probe filling its (relative) parent; nothing without test hooks.
fn probe_overlay(name: &'static str) -> AnyElement {
    #[cfg(feature = "ui-test-hooks")]
    return crate::test_hooks::probe(name);
    #[cfg(not(feature = "ui-test-hooks"))]
    {
        let _ = name;
        div().into_any_element()
    }
}

/// Changes the site's own Shields entry; values equal to the defaults are stored as "default"
/// so later changes of the defaults still reach the site.
fn edit_site(cx: &mut App, host: &str, f: impl FnOnce(&mut veil_engine::SiteShields) + 'static) {
    use veil_core::settings::{FingerprintSetting, SiteShieldsSetting, TrackersSetting};
    use veil_engine::{CookiePolicy, FingerprintLevel, TrackerLevel};
    let host = host.to_owned();
    app::update_settings(cx, move |s| {
        let mut v = s.shields_config().for_host(&host);
        f(&mut v);
        let defaults = s.shields_config().defaults;
        let sh = &s.privacy.shields;
        let entry = SiteShieldsSetting {
            host: host.clone(),
            trackers: (v.trackers != defaults.trackers).then_some(match v.trackers {
                TrackerLevel::Off => TrackersSetting::Off,
                TrackerLevel::Standard => TrackersSetting::Standard,
                TrackerLevel::Aggressive => TrackersSetting::Aggressive,
            }),
            https_upgrade: (v.https_upgrade != sh.https_upgrade).then_some(v.https_upgrade),
            block_scripts: (v.block_scripts != sh.block_scripts).then_some(v.block_scripts),
            block_all_cookies: ((v.cookies == CookiePolicy::BlockAll) != sh.block_all_cookies).then_some(v.cookies == CookiePolicy::BlockAll),
            fingerprinting: (v.fingerprinting != defaults.fingerprinting).then_some(match v.fingerprinting {
                FingerprintLevel::Off => FingerprintSetting::Off,
                FingerprintLevel::Standard => FingerprintSetting::Standard,
                FingerprintLevel::Strict => FingerprintSetting::Strict,
            }),
        };
        let sites = &mut s.privacy.shields.sites;
        sites.retain(|e| !e.host.eq_ignore_ascii_case(&host));
        if !entry.is_empty() {
            sites.push(entry);
        }
    });
}

/// The large Shields switch of the header.
fn big_toggle(on: bool, p: &Pal, act: Act) -> gpui::Stateful<gpui::Div> {
    let knob = div().size(px(22.)).rounded_full().bg(if on { p.accent_text } else { gpui::white() }).shadow(vec![gpui::BoxShadow {
        color: gpui::black().opacity(0.25),
        offset: gpui::point(px(0.), px(1.)),
        blur_radius: px(3.),
        spread_radius: px(0.),
    }]);
    let track = div()
        .w(px(50.))
        .h(px(28.))
        .px(px(3.))
        .rounded_full()
        .flex()
        .items_center()
        .when(on, |d| d.justify_end())
        .bg(if on { p.accent } else { p.text3.opacity(0.45) })
        .child(knob);
    let wrap = div().id("shields-master").p(px(1.)).rounded_full().border_1().border_color(gpui::transparent_black()).child(track);
    interactive(wrap, true, p, act)
}

/// A drop-down button of the advanced controls.
fn select_button(id: &'static str, value: &str, open: bool, p: &Pal, act: Act) -> gpui::Stateful<gpui::Div> {
    let hover = p.st.hover;
    let el = div()
        .id(id)
        .w(px(SELECT_W))
        .h(px(28.))
        .px(px(10.))
        .gap(px(6.))
        .flex()
        .items_center()
        .justify_between()
        .rounded(px(p.r_input))
        .border_1()
        .border_color(if open { p.st.border_strong } else { p.border })
        .bg(p.elevated)
        .text_color(p.text)
        .hover(move |s| s.bg(hover))
        .child(div().min_w_0().truncate().child(SharedString::from(value.to_owned())))
        .child(crate::assets::icon(if open { "up" } else { "down" }, 12., p.text3));
    interactive(el, true, p, act)
}

/// The choices of an unfolded drop-down, under its row: label, what it does, a check on the
/// current one. Choosing folds the list.
fn select_options(options: Vec<(&'static str, &'static str, bool, Act)>, p: &Pal) -> gpui::Div {
    const PROBES: [&str; 3] = ["shields-option-0", "shields-option-1", "shields-option-2"];
    let mut list = div().flex().flex_col().gap(px(2.)).ml(px(26.)).p(px(4.)).rounded(px(p.r_input)).border_1().border_color(p.border);
    for (i, (label, what, selected, act)) in options.into_iter().enumerate() {
        let hover = p.st.hover;
        let choose: Act = Rc::new(move |w, cx| {
            act(w, cx);
            let mut u = UI.get();
            u.select = None;
            UI.set(u);
            w.refresh();
        });
        let el = div()
            .id(("shields-option", i))
            .w_full()
            .flex()
            .items_start()
            .gap(px(8.))
            .px(px(8.))
            .py(px(6.))
            .rounded(px(p.r_btn))
            .hover(move |s| s.bg(hover))
            .when(selected, |d| d.bg(p.st.selected))
            .child(div().w(px(14.)).pt(px(2.)).flex_none().when(selected, |d| d.child(crate::assets::icon("check", 14., p.accent))))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(div().text_color(p.text).child(label))
                    .child(div().text_size(px(ts::SM)).text_color(p.text3).child(what)),
            );
        let el = interactive(el, true, p, choose);
        list = list.child(match PROBES.get(i) {
            Some(name) => div().w_full().relative().child(el).child(probe_overlay(name)).into_any_element(),
            None => el.into_any_element(),
        });
    }
    list
}

/// A row of the advanced controls: icon, label, control.
fn control_row(icon: &'static str, label: impl Into<SharedString>, control: AnyElement, p: &Pal) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .gap(px(10.))
        .min_h(px(36.))
        .child(crate::assets::icon(icon, 16., p.text2))
        .child(div().flex_1().min_w_0().text_color(p.text).child(label.into()))
        .child(control)
}

/// A quiet text button of the footer: no box until hovered.
fn link_button(id: &'static str, label: &'static str, p: &Pal, act: Act) -> gpui::Stateful<gpui::Div> {
    let hover = p.st.hover;
    let el = div()
        .id(id)
        .h(px(28.))
        .px(px(8.))
        .flex()
        .items_center()
        .rounded(px(p.r_btn))
        .text_size(px(ts::SM))
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(p.text)
        .hover(move |s| s.bg(hover))
        .child(label);
    interactive(el, true, p, act)
}

/// The Shields part of the panel (D-033, D-034).
fn shields_section(info: &SiteInfo, host: &str, on_reload: &Act, p: &Pal, cx: &mut App) -> gpui::Div {
    let st = app::settings(cx).clone();
    let up = !has_exception(&st.privacy.blocking_exceptions, host) && !st.shields_down(host);
    let now = st.shields_config().for_host(host);
    let ui = UI.get();

    let toggle_act: Act = {
        let h = host.to_owned();
        Rc::new(move |_w, cx| {
            let h = h.clone();
            app::update_settings(cx, move |s| {
                let down = s.shields_down(&h);
                let list = &mut s.privacy.blocking_exceptions;
                if down {
                    // Lift every exception covering the site (its own or a parent domain's).
                    list.retain(|e| !(h == *e || h.ends_with(&format!(".{e}"))));
                } else {
                    list.push(h.clone());
                }
            });
        })
    };

    // Header: the site, Shields up or down, the large switch.
    let tile = div()
        .size(px(36.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(p.r_input))
        .bg(p.text.opacity(0.06))
        .child(match &info.icon {
            Some(img) => gpui::img(gpui::ImageSource::Render(img.clone())).size(px(20.)).into_any_element(),
            None => crate::assets::icon("globe", 18., p.text2).into_any_element(),
        });
    // The state is words, not a colour: neutral either way (the switch carries the accent).
    let state_line = div()
        .text_size(px(ts::SM))
        .text_color(p.text3)
        .child(if up { "Protection is on for this site" } else { "Protection is off for this site" });
    let header = div()
        .flex()
        .items_center()
        .gap(px(12.))
        .child(tile)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    div()
                        .text_size(px(ts::MD))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(p.text)
                        .truncate()
                        .child(SharedString::from(host.to_owned())),
                )
                .child(state_line),
        )
        .child(probed("shields-master", big_toggle(up, p, toggle_act)));
    let mut col = div().flex().flex_col().gap(px(12.)).child(header);

    // What was blocked on the page; the list of blocked hosts unfolds under it.
    let count = info.blocked_requests;
    let summary = if up {
        let label = if count == 1 { "tracker, ad or other item blocked on this page" } else { "trackers, ads and other items blocked on this page" };
        let el = div()
            .id("shields-count")
            .flex()
            .items_center()
            .gap(px(12.))
            .px(px(12.))
            .py(px(10.))
            .rounded(px(p.r_input))
            .bg(p.st.hover)
            .child(
                crate::settings_window::settings::controls::tnum(div())
                    .text_size(px(ts::XL))
                    .line_height(px(32.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(p.text)
                    .child(SharedString::from(count.to_string())),
            )
            .child(div().flex_1().min_w_0().text_color(p.text2).child(label))
            .child(crate::assets::icon(if ui.list { "down" } else { "right" }, 14., p.text3));
        div().relative().child(interactive(el, true, p, ui_act(|u| u.list = !u.list))).child(probe_overlay("shields-count")).into_any_element()
    } else {
        div()
            .px(px(12.))
            .py(px(10.))
            .rounded(px(p.r_input))
            .bg(p.text.opacity(0.05))
            .text_color(p.text2)
            .child(SharedString::from(format!(
                "Nothing is blocked or hidden on {host}. If the site works now, keep Shields down; otherwise turn them up again."
            )))
            .into_any_element()
    };
    col = col.child(summary);
    if up && ui.list {
        col = col.child(
            receipt_block(info, LIST_LINES, p, cx).unwrap_or_else(|| div().child(note("Nothing has been blocked on this site in this session.", p))),
        );
    }

    // A change applies from the next load: the Reload button sits right under the summary.
    if info.shields_at_open.is_some_and(|open| open != now) {
        col = col.child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .px(px(10.))
                .py(px(6.))
                .rounded(px(p.r_input))
                .bg(p.st.hover)
                .child(note("Reload the page to apply the changes.", p))
                .child(probed(
                    "shields-reload",
                    button("site-info-reload", "Reload", ButtonKind::Primary, true, p, {
                        let r = on_reload.clone();
                        Rc::new(move |w, cx| r(w, cx))
                    }),
                )),
        );
    }

    if up {
        let open = st.privacy.shields.panel_controls;
        let disclosure = div()
            .id("shields-controls")
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .min_h(px(28.))
            .cursor_pointer()
            .text_color(p.text)
            .child(div().font_weight(gpui::FontWeight::SEMIBOLD).child("Advanced controls"))
            .child(crate::assets::icon(if open { "up" } else { "down" }, 14., p.text3))
            .on_click(|_, _w, cx| {
                app::update_settings(cx, |s| s.privacy.shields.panel_controls = !s.privacy.shields.panel_controls);
            });
        col = col
            .child(div().h(px(1.)).bg(p.border))
            .child(div().relative().child(disclosure).child(probe_overlay("shields-controls")));
        if open {
            col = col.child(advanced_controls(host, now, ui, count, &st, p));
        } else {
            return col;
        }
    } else {
        return col;
    }

    // Under the open controls: filter lists and the Shields settings.
    let filters: Act = Rc::new(|_w, cx| {
        close_popover(cx);
        crate::settings_window::settings::reveal_filter_lists();
        app::open_route_in_active_window(cx, veil_core::routes::Route::Settings(veil_core::routes::SettingsSection::Shields));
    });
    let global: Act = Rc::new(|_w, cx| {
        close_popover(cx);
        app::open_route_in_active_window(cx, veil_core::routes::Route::Settings(veil_core::routes::SettingsSection::Shields));
    });
    // Footer: what the controls above apply to, and the way to the global settings.
    col = col.child(
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .child(div().min_w_0().text_size(px(ts::SM)).text_color(p.text3).child("Settings for this site only"))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .gap(px(2.))
                    .child(div().relative().child(link_button("shields-filters", "Filter lists", p, filters)).child(probe_overlay("shields-filters")))
                    .child(div().relative().child(link_button("shields-global", "Shields settings", p, global)).child(probe_overlay("shields-global"))),
            ),
    );
    col
}

/// Trackers & ads, HTTPS upgrade, scripts, fingerprinting, cookies and "Forget me".
fn advanced_controls(host: &str, now: veil_engine::SiteShields, ui: PanelUi, count: u32, st: &veil_core::settings::Settings, p: &Pal) -> gpui::Div {
    use veil_engine::{CookiePolicy, FingerprintLevel, TrackerLevel};
    let site_act = |f: fn(&mut veil_engine::SiteShields)| -> Act {
        let h = host.to_owned();
        Rc::new(move |_w, cx| edit_site(cx, &h, f))
    };
    let opener = |which: Select| ui_act(move |u| u.select = if u.select == Some(which) { None } else { Some(which) });
    let mut col = div().flex().flex_col().gap(px(2.));

    // Trackers & ads, with the count that unfolds the blocked list.
    let trackers_value = match now.trackers {
        TrackerLevel::Off => "Off",
        TrackerLevel::Standard => "Standard",
        TrackerLevel::Aggressive => "Aggressive",
    };
    let chip = div()
        .id("shields-list")
        .flex()
        .items_center()
        .gap(px(2.))
        .px(px(6.))
        .h(px(22.))
        .rounded_full()
        .bg(p.text.opacity(0.06))
        .text_size(px(ts::SM))
        .text_color(p.text2)
        .child(SharedString::from(count.to_string()))
        .child(crate::assets::icon("right", 10., p.text3));
    let chip = probed("shields-list", interactive(chip, true, p, ui_act(|u| u.list = !u.list)));
    let open = ui.select == Some(Select::Trackers);
    col = col.child(control_row(
        "shield",
        "Trackers & ads",
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(chip)
            .child(probed("shields-trackers", select_button("shields-trackers", trackers_value, open, p, opener(Select::Trackers))))
            .into_any_element(),
        p,
    ));
    if open {
        col = col.child(select_options(
            vec![
                ("Off", "Nothing is blocked or hidden", now.trackers == TrackerLevel::Off, site_act(|v| v.trackers = TrackerLevel::Off)),
                (
                    "Standard",
                    "Other sites' trackers and ads",
                    now.trackers == TrackerLevel::Standard,
                    site_act(|v| v.trackers = TrackerLevel::Standard),
                ),
                (
                    "Aggressive",
                    "The site's own trackers too; pages may break",
                    now.trackers == TrackerLevel::Aggressive,
                    site_act(|v| v.trackers = TrackerLevel::Aggressive),
                ),
            ],
            p,
        ));
    }

    col = col.child(control_row(
        "lock",
        "Upgrade connections to HTTPS",
        probed("shields-https", toggle("shields-https", now.https_upgrade, true, p, site_act(|v| v.https_upgrade = !v.https_upgrade))),
        p,
    ));
    col = col.child(control_row(
        "code",
        "Block scripts",
        probed("shields-scripts", toggle("shields-scripts", now.block_scripts, true, p, site_act(|v| v.block_scripts = !v.block_scripts))),
        p,
    ));

    let fp_value = match now.fingerprinting {
        FingerprintLevel::Off => "Off",
        FingerprintLevel::Standard => "Standard",
        FingerprintLevel::Strict => "Strict",
    };
    let open = ui.select == Some(Select::Fingerprinting);
    col = col.child(control_row(
        "fingerprint",
        "Block fingerprinting",
        probed("shields-fp", select_button("shields-fp", fp_value, open, p, opener(Select::Fingerprinting))),
        p,
    ));
    if open {
        col = col.child(select_options(
            vec![
                (
                    "Off",
                    "Sites read the real values",
                    now.fingerprinting == FingerprintLevel::Off,
                    site_act(|v| v.fingerprinting = FingerprintLevel::Off),
                ),
                (
                    "Standard",
                    "Noise in canvas, WebGL and audio readings",
                    now.fingerprinting == FingerprintLevel::Standard,
                    site_act(|v| v.fingerprinting = FingerprintLevel::Standard),
                ),
                (
                    "Strict",
                    "Also hides graphics details; pages may break",
                    now.fingerprinting == FingerprintLevel::Strict,
                    site_act(|v| v.fingerprinting = FingerprintLevel::Strict),
                ),
            ],
            p,
        ));
    }

    // Cookies: the cross-site policy of Settings, or every cookie blocked on this site.
    let cross_site = st.privacy_config().block_third_party_cookies;
    let (base, base_what) =
        if cross_site { ("Block cross-site", "Other sites' cookies are blocked here") } else { ("Allow all", "Cross-site cookies are allowed in Settings") };
    let all = now.cookies == CookiePolicy::BlockAll;
    let open = ui.select == Some(Select::Cookies);
    col = col.child(control_row(
        "cookie",
        "Cookies",
        probed("shields-cookies", select_button("shields-cookies", if all { "Block all" } else { base }, open, p, opener(Select::Cookies))),
        p,
    ));
    if open {
        col = col.child(select_options(
            vec![
                (base, base_what, !all, site_act(|v| v.cookies = CookiePolicy::BlockCrossSite)),
                ("Block all", "The site's own cookies too; sign-ins stop working", all, site_act(|v| v.cookies = CookiePolicy::BlockAll)),
            ],
            p,
        ));
    }

    // Forget me when I close this site (D-034): the entry covers the site and its subdomains.
    let forget = st.forgets(host);
    let forget_act: Act = {
        let entry = veil_core::settings::forget_host(host);
        let h = host.to_owned();
        Rc::new(move |_w, cx| {
            let (entry, h) = (entry.clone(), h.clone());
            app::update_settings(cx, move |s| {
                if s.forgets(&h) {
                    // Every entry covering the site (its own or a parent domain's).
                    s.privacy.shields.forget_sites.retain(|e| !(h == *e || h.ends_with(&format!(".{e}"))));
                } else {
                    s.privacy.shields.forget_sites.push(entry);
                }
            });
            crate::forget::schedule(cx);
        })
    };
    col = col.child(control_row(
        "broom",
        "Forget me when I close this site",
        probed("shields-forget", toggle("shields-forget", forget, true, p, forget_act)),
        p,
    ));
    if forget {
        col = col.child(div().ml(px(26.)).child(note("Its cookies and site storage are deleted when its last tab closes.", p)));
    }

    if st.site_shields(host).is_some() {
        let h = host.to_owned();
        col = col.child(div().pt(px(6.)).flex().justify_end().child(probed(
            "shields-reset",
            button(
                "shields-reset",
                "Use default settings",
                ButtonKind::Normal,
                true,
                p,
                Rc::new(move |_w, cx| {
                    let h = h.clone();
                    app::update_settings(cx, move |s| s.privacy.shields.sites.retain(|e| !e.host.eq_ignore_ascii_case(&h)));
                }),
            ),
        )));
    }
    col
}

/// Host part of an origin or URL, lowercase, without port; `None` for opaque origins.
pub(crate) fn host_of(origin: &str) -> Option<String> {
    let rest = origin.split_once("://").map_or(origin, |(_, r)| r);
    let authority = rest.split(['/', '?', '#']).next()?;
    let authority = authority.rsplit('@').next()?;
    let host = if let Some(stripped) = authority.strip_prefix('[') {
        stripped.split(']').next()?
    } else {
        authority.split(':').next()?
    };
    let host = host.trim().trim_end_matches('.').to_lowercase();
    (!host.is_empty()).then_some(host)
}

fn has_exception(list: &[String], host: &str) -> bool {
    list.iter().any(|h| h.eq_ignore_ascii_case(host))
}

/// Close the popover in every browser window once the button's page is opening. Deferred: the
/// button runs inside the window's own event dispatch.
fn close_popover(cx: &mut App) {
    cx.defer(|cx| {
        let windows = cx.global::<app::AppState>().windows.clone();
        for w in windows {
            let _ = w.update(cx, |bw, window, cx| bw.close_site_panel(window, cx));
        }
    });
}

/// Callback for the Reload button.
pub(crate) type ReloadFn = Box<dyn Fn(&mut Window, &mut App)>;

/// The panel. `on_reload` is called by the Reload button.
pub(crate) fn panel(info: SiteInfo, on_reload: ReloadFn, measure: AnyElement, max_h: f32, cx: &mut App) -> AnyElement {
    let theme = cx.theme().clone();
    let p = Pal::new(&theme);
    let tokens = crate::browser_window::RenaissanceTokens::from_theme(&theme).with_nero(&app::settings(cx).nero);
    let host = host_of(&info.origin);
    let on_reload: Act = Rc::from(on_reload);

    // The browser's own pages: not a website, so no connection, blocking or permission controls.
    if veil_core::routes::is_internal_url(&info.origin) {
        let col = div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .w(px(320.))
            .p(px(16.))
            .map(|d| frame(d, &tokens))
            .text_size(px(p.size))
            .text_color(p.text)
            .child(div().font_weight(gpui::FontWeight::SEMIBOLD).child("Built-in page"))
            .child(note("This page is part of Unlisted. It is not a website and takes no site permissions.", &p))
            .child(measure);
        return animate(col, cx);
    }

    let mut col = div().flex().flex_col().gap(px(14.)).p(px(16.));
    if let Some(host) = host.as_deref() {
        col = col.child(shields_section(&info, host, &on_reload, &p, cx));
    }

    // The connection: a glyph in the status colour, the verdict and its caveat.
    let (tone, glyph, verdict, caveat) = if info.secure {
        (p.st.success, "lock", "Connection is encrypted", "Encryption doesn't mean the site is trustworthy.")
    } else {
        (p.danger, "warning", "Connection is not encrypted", "Others on the network may be able to read or change what you send.")
    };
    let connection = div()
        .flex()
        .items_start()
        .gap(px(10.))
        .child(div().pt(px(1.)).child(crate::assets::icon(glyph, 16., tone)))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .min_w_0()
                .child(div().font_weight(gpui::FontWeight::MEDIUM).text_color(p.text).child(verdict))
                .child(note(caveat, &p)),
        );
    // An unencrypted connection is always said; the rest is technical detail, folded.
    let ui = UI.get();
    col = col.child(div().h(px(1.)).bg(p.border));
    let mut connection = Some(connection);
    if !info.secure
        && let Some(c) = connection.take()
    {
        col = col.child(c).child(div().h(px(1.)).bg(p.border));
    }
    let disclosure = div()
        .id("site-details")
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .min_h(px(28.))
        .cursor_pointer()
        .text_color(p.text)
        .child(div().font_weight(gpui::FontWeight::MEDIUM).child("Technical details"))
        .child(crate::assets::icon(if ui.details { "up" } else { "down" }, 14., p.text3))
        .on_click(|_, w, _| {
            let mut u = UI.get();
            u.details = !u.details;
            UI.set(u);
            w.refresh();
        });
    col = col.child(div().relative().child(disclosure).child(probe_overlay("site-details")));
    if ui.details {
    if let Some(c) = connection.take() {
        col = col.child(c);
    }

    // Remembered decisions for this origin (profile store; private windows: memory only).
    let origin_key = permission_prompt::model::norm(&info.origin);
    let remembered: Vec<_> =
        permission_prompt::decisions(cx, info.private).into_iter().filter(|d| d.origin == origin_key).collect();
    if !remembered.is_empty() {
        let mut list = div().flex().flex_col().gap(px(2.)).child(heading("Permissions for this site", &p));
        for (i, d) in remembered.iter().enumerate() {
            let (origin, perm, private) = (info.origin.clone(), d.permission, info.private);
            list = list.child(row(
                &p,
                permission_prompt::permission_title(perm),
                Some(if d.allow { "Allowed" } else { "Blocked" }),
                button(
                    ("site-info-revoke", i),
                    "Reset",
                    ButtonKind::Normal,
                    true,
                    &p,
                    Rc::new(move |_w, cx| permission_prompt::forget(cx, private, &origin, perm)),
                ),
            ));
        }
        list = list.child(note(
            "Reset applies to future requests. Reload the page to end a permission it already has.",
            &p,
        ));
        col = col.child(list);
    }

    let private = info.private;
    let page = info.origin.clone();
    col = col.child(
        div()
            .flex()
            .flex_wrap()
            .justify_end()
            .gap(px(8.))
            .child(button(
                "site-info-receipt",
                "View receipt",
                ButtonKind::Normal,
                true,
                &p,
                Rc::new(move |_w, cx| {
                    close_popover(cx);
                    crate::receipt::open_for_site(cx, private, &page)
                }),
            ))
            .child(button(
                "site-info-permissions",
                "Site permissions",
                ButtonKind::Normal,
                true,
                &p,
                Rc::new(|_w, cx| {
                    close_popover(cx);
                    crate::app::open_route_in_active_window(cx, veil_core::routes::Route::Permissions)
                }),
            )),
    );
    }

    // Zero-cost bounds probe: sized by the panel itself so the occlusion rect is exact.
    // Scrolls inside the window when it is taller than the space under the address bar.
    let outer = div()
        .flex()
        .flex_col()
        .w(px(PANEL_W))
        .max_h(px(max_h.max(160.)))
        .map(|d| frame(d, &tokens))
        .text_size(px(p.size))
        .text_color(p.text)
        .child(div().id("site-info-scroll").flex_shrink().min_h_0().overflow_y_scroll().child(col))
        .child(measure);
    animate(outer, cx)
}

/// The receipt (redesign PRD phase 4, touch 6): the style of the Privacy Receipt in a few
/// lines. Mono, dashed rules, the site's blocked hosts and the total of this session. `None`
/// when nothing was blocked on the site.
fn receipt_block(info: &SiteInfo, lines: usize, p: &Pal, cx: &App) -> Option<gpui::Div> {
    let r = crate::receipt::site_receipt(cx, info.private, &info.origin, lines)?;
    let host = host_of(&info.origin).unwrap_or_default();
    // Quiet: a plain list in the interface face (no mono, no dashed rules, sentence case).
    let quiet = p.ren.is_some_and(|r| r.nero);
    let line = |left: SharedString, right: String, strong: bool| {
        div()
            .flex()
            .items_baseline()
            .gap(px(8.))
            .child(div().flex_none().max_w(px(240.)).truncate().child(left))
            // Dot leader: the gap between a host and its count.
            .child(div().flex_1().min_w(px(8.)).h(px(1.)).when(!quiet, |d| d.border_b_1().border_dashed().border_color(p.border)))
            .child(crate::settings_window::settings::controls::tnum(div().flex_none().child(right)))
            .when(strong, |d| d.font_weight(gpui::FontWeight::SEMIBOLD).text_color(p.text))
    };
    let mut block = div()
        .flex()
        .flex_col()
        .gap(px(4.))
        .pt(px(10.))
        .pb(px(8.))
        .border_t_1()
        .border_b_1()
        .when(!quiet, |d| d.border_dashed())
        .border_color(p.border)
        .when(!quiet, |d| d.font_family(crate::theme::MONO_FONT))
        .text_size(px(ts::SM))
        .text_color(p.text2)
        .child(div().text_size(px(ts::XS)).text_color(p.text3).child(SharedString::from(if quiet { format!("Blocked on {host}") } else { format!("BLOCKED ON {}", host.to_uppercase()) })));
    for (h, n) in r.lines {
        block = block.child(line(h.into(), n.to_string(), false));
    }
    if r.rest_hosts > 0 {
        let label = if r.rest_hosts == 1 { "1 more host".to_owned() } else { format!("{} more hosts", r.rest_hosts) };
        block = block.child(line(label.into(), r.rest.to_string(), false));
    }
    block = block.child(div().mt(px(4.)).pt(px(6.)).border_t_1().when(!quiet, |d| d.border_dashed()).border_color(p.border).child(line(
        if quiet { "Total".into() } else { "TOTAL".into() },
        r.total.to_string(),
        true,
    )));
    Some(block.child(div().text_size(px(ts::XS)).text_color(p.text3).child("This session; kept in memory only.")))
}

/// Container look: the shared floating surface (`nero_pop`).
fn frame(d: gpui::Div, t: &crate::browser_window::RenaissanceTokens) -> gpui::Div {
    crate::nero_pop::surface(d, t)
}

/// The shared opening: opacity and a small rise in 140 to 180 ms, opacity only when reduced.
fn animate(col: gpui::Div, cx: &App) -> AnyElement {
    crate::nero_pop::enter(col, "site-info-open", cx)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosts_from_origins() {
        assert_eq!(host_of("https://Example.com").as_deref(), Some("example.com"));
        assert_eq!(host_of("https://example.com:8443/path?q=1").as_deref(), Some("example.com"));
        assert_eq!(host_of("http://user@a.b.c./x").as_deref(), Some("a.b.c"));
        assert_eq!(host_of("https://[::1]:80/").as_deref(), Some("::1"));
        assert_eq!(host_of("about:blank").as_deref(), Some("about"));
        assert_eq!(host_of(""), None);
    }

    #[test]
    fn exception_lookup_ignores_case() {
        assert!(has_exception(&["Example.com".into()], "example.com"));
        assert!(!has_exception(&["example.com".into()], "a.example.com"));
    }
}
