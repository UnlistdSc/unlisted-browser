//! The deal (Nero signature 3, prototype `drawMorph`): tabs in the sidebar <-> tabs on
//! top, driven by one reversible progress value (0 = side, 1 = top). The tabs gather into a deck
//! in the corner, then are dealt along the strip row one after the other; the Essentials rise
//! into the row; the space button shrinks to its tile; the toolbar fades out and back in. The
//! page snaps to its new place once, at [`SNAP`], when the chrome has made room. Pressing again
//! mid-way reverses the deal from where it is.
//!
//! How: while the deal plays, the chrome under it is the real layout of the side the progress is
//! on (the sidebar before [`SNAP`], the strip after) with its tabs hidden but laid out; cards
//! drawn over the window stand in for them. The cards start from where the sidebar drew its
//! items (measured at prepaint, [`BrowserWindow::deal_probe`]) and land where the strip will draw
//! them ([`tabstrip::targets`], the strip's own layout rules), so nothing jumps at either end.

use std::collections::HashMap;
use std::time::Instant;

use gpui::{
    AnyElement, BoxShadow, Context, Div, FontWeight, IntoElement, ParentElement, SharedString, Styled, Window, canvas, div,
    point, prelude::*, px, transparent_black,
};
use veil_core::settings::{AutoHide, Layout};
use veil_core::tabs::TabId;
use veil_design::nero as n;
use veil_design::renaissance::metrics as m;

use super::super::state::{Deal, DealKey};
use super::super::tokens::Tokens;
use super::bar::Host;
use super::sidebar::{ESS_ICON, SLOT, kbd_hint, selected_surface, space_tile, top_light};
use super::tabstrip;
use crate::app;
use crate::browser_window::chrome::fit_text;
use crate::browser_window::chrome::sidebar::Group;
use crate::browser_window::{BrowserWindow, tab_title};

/// The page snaps to its new place here (and the chrome under the cards changes side).
pub(super) const SNAP: f32 = 0.86;
/// The deck in the corner: its left edge, its widest card and the offset of the cards in it.
const DECK_X: f32 = 8.0;
const DECK_W: f32 = 196.0;
const DECK_STEP: f32 = 1.5;
/// The longest step of one frame (a stalled frame does not jump the deal).
const MAX_STEP_MS: f32 = 48.0;
/// Narrower cards show their icon only, centred.
const NARROW: f32 = 64.0;
/// The card look at full strength: the drop shadow's opacity, offset and blur.
const CARD_SHADOW: f32 = 0.55;
const CARD_SHADOW_Y: f32 = 6.0;
const CARD_SHADOW_BLUR: f32 = 14.0;
/// How far the toolbar comes down from as it fades back in.
const BAR_DROP: f32 = 6.0;
/// A finished deal waits this long for its layout setting before letting go.
const SETTLE_MS: u128 = 500;
/// Inner gaps of a card (as the rows and the top tabs): padding left, icon-title gap.
const CARD_PAD_L: f32 = 8.0;
const CARD_GAP: f32 = 10.0;
const SPACE_PAD_L: f32 = 3.0;
const SPACE_GAP: f32 = 9.0;

// ---- curves and paths (pure) ------------------------------------------------------------------------

/// Progress of `p` through `[a, b]`, clamped.
pub(super) fn seg(p: f32, a: f32, b: f32) -> f32 {
    if b <= a {
        return if p >= b { 1.0 } else { 0.0 };
    }
    ((p - a) / (b - a)).clamp(0.0, 1.0)
}

/// The prototype's `ease.inout` (cubic) and `ease.out` (quartic).
pub(super) fn inout(t: f32) -> f32 {
    if t < 0.5 { 4.0 * t * t * t } else { 1.0 - (-2.0 * t + 2.0).powi(3) / 2.0 }
}

pub(super) fn out(t: f32) -> f32 {
    1.0 - (1.0 - t).powi(4)
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn lerp_r(a: [f32; 4], b: [f32; 4], t: f32) -> [f32; 4] {
    [lerp(a[0], b[0], t), lerp(a[1], b[1], t), lerp(a[2], b[2], t), lerp(a[3], b[3], t)]
}

/// Which corner of the strip row the deck is in: the sidebar's side. On the right it ends where
/// the strip's room ends (`Right(x)`: that edge), clear of the window controls.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Deck {
    Left,
    Right(f32),
}

impl Deck {
    /// The deck of a window `vw` wide whose sidebar is on the right or not.
    fn of(right: bool, vw: f32) -> Self {
        if right { Deck::Right(vw - 3.0 * m::CAPTION_W - DECK_X) } else { Deck::Left }
    }
}

/// Where the `k`-th card waits in the deck on its way to `b`, coming from `a`.
pub(super) fn dock(k: usize, a: [f32; 4], b: [f32; 4], deck: Deck) -> [f32; 4] {
    let w = a[2].min(b[2]).min(DECK_W);
    let x = match deck {
        Deck::Left => DECK_X,
        Deck::Right(end) => end - w,
    };
    [x, b[1] + (k.min(3) as f32) * DECK_STEP, w, b[3]]
}

/// The `k`-th dealt card at `p`, from `a` (sidebar) to `b` (strip): its rectangle, how far it is
/// dealt (0 still in the deck or before, 1 in place) and its card look (0..1).
pub(super) fn dealt(p: f32, k: usize, a: [f32; 4], b: [f32; 4], deck: Deck) -> ([f32; 4], f32, f32) {
    let kf = k as f32;
    let gather_at = (0.02 * kf).min(0.2);
    let g = inout(seg(p, gather_at, gather_at + 0.28));
    let deal_at = (0.30 + 0.035 * kf).min(0.80);
    let dl = out(seg(p, deal_at, (0.56 + 0.035 * kf).min(0.84).max(deal_at + 0.04)));
    let d = dock(k, a, b, deck);
    let r = if dl > 0.0 { [lerp(d[0], b[0], dl), lerp(d[1], b[1], dl), lerp(d[2], b[2], dl), b[3]] } else { lerp_r(a, d, g) };
    let look = seg(p, gather_at, gather_at + 0.14).min(1.0 - seg(dl, 0.55, 1.0));
    (r, dl, look)
}

/// The `i`-th Essential at `p`: it waits in place, then rises into the strip row.
pub(super) fn risen(p: f32, i: usize, a: [f32; 4], b: [f32; 4]) -> ([f32; 4], f32) {
    let at = (0.46 + 0.03 * i as f32).min(0.56);
    let t = inout(seg(p, at, (at + 0.30).min(0.84)));
    (lerp_r(a, b, t), t)
}

/// The toolbar while the deal plays: (opacity, vertical offset). It leaves with the sidebar and
/// comes back once the page has snapped.
pub(super) fn toolbar_fade(p: f32) -> (f32, f32) {
    if p < SNAP {
        (1.0 - seg(p, 0.0, 0.18), 0.0)
    } else {
        let o = seg(p, SNAP, 1.0);
        (o, -BAR_DROP * (1.0 - o))
    }
}

/// One frame of the deal, as the layout sees it.
pub(super) enum DealFrame {
    /// No deal: the layout setting rules.
    Off,
    /// Under way at this progress.
    Live(f32),
    /// Over: this layout shows while its setting is being written.
    Settling(Layout),
}

impl DealFrame {
    /// The layout to draw this frame (`setting`: the layout setting).
    pub(super) fn layout(&self, setting: Layout) -> Layout {
        match *self {
            DealFrame::Off => setting,
            DealFrame::Live(p) => {
                if p >= SNAP {
                    Layout::Horizontal
                } else {
                    Layout::Vertical
                }
            }
            DealFrame::Settling(l) => l,
        }
    }
}

/// A padding box (what a probe inside a 2 px focus border measures) as its border box.
fn border_box(b: gpui::Bounds<gpui::Pixels>) -> [f32; 4] {
    let f = |p: gpui::Pixels| f32::from(p);
    [f(b.origin.x) - 2.0, f(b.origin.y) - 2.0, f(b.size.width) + 4.0, f(b.size.height) + 4.0]
}

// ---- commands -----------------------------------------------------------------------------------

impl BrowserWindow {
    /// The layout the tabs are in or on their way to.
    pub(in crate::browser_window) fn shell_layout_target(&self, cx: &gpui::App) -> Layout {
        match &self.shell.deal {
            Some(Deal { done: Some(l), .. }) => *l,
            Some(d) if d.dir > 0.0 => Layout::Horizontal,
            Some(_) => Layout::Vertical,
            None => app::settings(cx).layout,
        }
    }

    /// Alt+T: side tabs <-> top tabs (from any sidebar layout to top tabs and back).
    pub(in crate::browser_window) fn shell_toggle_layout(&mut self, cx: &mut Context<Self>) {
        let to = if self.shell_layout_target(cx) == Layout::Horizontal { Layout::Vertical } else { Layout::Horizontal };
        self.shell_set_layout(to, cx);
    }

    /// A layout change: between side and top tabs it plays the deal (and reverses one under way);
    /// any other change, or reduced motion, applies at once.
    pub(in crate::browser_window) fn shell_set_layout(&mut self, l: Layout, cx: &mut Context<Self>) {
        if let Some(d) = self.shell.deal.as_mut().filter(|d| d.done.is_none()) {
            match l {
                Layout::Horizontal => d.dir = 1.0,
                Layout::Vertical => d.dir = -1.0,
                other => {
                    self.shell.deal = None;
                    self.shell.toolbar_fade = None;
                    app::update_settings(cx, |s| s.layout = other);
                }
            }
            cx.notify();
            return;
        }
        let from = self.shell_layout_target(cx);
        if from == l {
            return;
        }
        let between = matches!((from, l), (Layout::Vertical, Layout::Horizontal) | (Layout::Horizontal, Layout::Vertical));
        if between && self.deal_possible(cx) {
            let top = from == Layout::Horizontal;
            self.shell.deal = Some(Deal {
                p: if top { 1.0 } else { 0.0 },
                dir: if top { -1.0 } else { 1.0 },
                last: Instant::now(),
                side: HashMap::new(),
                done: None,
            });
            cx.notify();
            return;
        }
        self.shell.deal = None;
        app::update_settings(cx, |s| s.layout = l);
    }

    /// The deal plays when there is motion and both ends are the standard chrome: the full
    /// sidebar, on either side (not the rail, not hidden), and the strip.
    fn deal_possible(&self, cx: &gpui::App) -> bool {
        crate::motion::nero_speed(cx) > 0.01
            && self.auto_hide == AutoHide::Off
            && !self.shell.focus_mode
            && !self.page_fullscreen
            && !self.sidebar_collapsed
            && !self.customizing()
    }

    /// The deal is under way (its cards stand in for the tabs).
    pub(super) fn deal_live(&self) -> bool {
        self.shell.deal.as_ref().is_some_and(|d| d.done.is_none())
    }

    /// The sidebar's opacity while the deal plays (its tools leave with the tabs).
    pub(super) fn deal_side_fade(&self) -> Option<f32> {
        self.shell.deal.as_ref().filter(|d| d.done.is_none()).map(|d| 1.0 - seg(d.p, 0.0, 0.15))
    }

    /// Probe for a sidebar item: where the deal picks it up.
    pub(super) fn deal_probe(&self, key: DealKey) -> impl IntoElement + use<> {
        let map = self.shell.deal_rects.clone();
        canvas(
            move |b, _, _| {
                map.borrow_mut().insert(key, b);
            },
            |_, _, _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    }

    /// Advances the deal (call once per frame, before the chrome is built).
    pub(super) fn deal_frame(&mut self, window: &mut Window, cx: &mut Context<Self>) -> DealFrame {
        // Last frame's sidebar, if it was drawn (taken every frame so the map stays small).
        let side = std::mem::take(&mut *self.shell.deal_rects.borrow_mut());
        let setting = app::settings(cx).layout;
        let Some(d) = self.shell.deal.as_mut() else {
            self.shell.toolbar_fade = None;
            return DealFrame::Off;
        };
        if let Some(l) = d.done {
            if setting == l || d.last.elapsed().as_millis() > SETTLE_MS {
                self.shell.deal = None;
                return DealFrame::Off;
            }
            window.request_animation_frame();
            return DealFrame::Settling(l);
        }
        for (k, b) in side {
            d.side.insert(k, border_box(b));
        }
        let now = Instant::now();
        let dt = (now.saturating_duration_since(d.last).as_secs_f32() * 1000.0).min(MAX_STEP_MS);
        d.last = now;
        let dur = (n::motion::DEAL as f32 / crate::motion::nero_speed(cx).max(0.05)).max(1.0);
        d.p = (d.p + d.dir * dt / dur).clamp(0.0, 1.0);
        if (d.dir > 0.0 && d.p >= 1.0) || (d.dir < 0.0 && d.p <= 0.0) {
            let l = if d.p >= 1.0 { Layout::Horizontal } else { Layout::Vertical };
            self.shell.toolbar_fade = None;
            if setting == l {
                self.shell.deal = None;
                return DealFrame::Off;
            }
            d.done = Some(l);
            cx.defer(move |cx| {
                app::update_settings(cx, |s| s.layout = l);
            });
            window.request_animation_frame();
            return DealFrame::Settling(l);
        }
        let p = d.p;
        self.shell.toolbar_fade = Some(toolbar_fade(p));
        window.request_animation_frame();
        DealFrame::Live(p)
    }

    // ---- the cards ----------------------------------------------------------------------------------

    /// The cards over the chrome at `p` in a window `vw` wide. Add it after the chrome, before
    /// the bar (the active card carries the bar's probe).
    pub(super) fn deal_overlay(&mut self, p: f32, vw: f32, t: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        let vis = self.visible_tabs();
        let compact = vis.iter().filter(|(_, g)| *g != Group::Today).count();
        let normal = vis.len() - compact;
        let active = self.model.active_id();
        let active_ix = active.and_then(|a| vis.iter().position(|(id, _)| *id == a));
        let tg = tabstrip::targets(vw, t.geo.strip, compact, normal, active_ix, self.shell_space_shown(cx));
        // The strip starts where the cards land: no width glide, the room already known.
        self.strip_n = vis.len();
        self.last_tab_w = tg.tab_w;
        self.strip_anim_until = None;
        self.shell.strip_w.set(tg.avail);
        #[cfg(feature = "ui-test-hooks")]
        {
            let mut probes = self.shell.probes.borrow_mut();
            for (i, r) in tg.tabs.iter().enumerate() {
                let b = gpui::Bounds::new(point(px(r[0] + 2.0), px(r[1] + 2.0)), gpui::size(px(r[2] - 4.0), px(r[3] - 4.0)));
                probes.insert(format!("deal-b-{i}").into(), b);
            }
            probes.insert("deal-p".into(), gpui::Bounds::new(point(px(p), px(0.0)), gpui::size(px(0.0), px(0.0))));
        }
        let side = self.shell.deal.as_ref().map(|d| d.side.clone()).unwrap_or_default();
        // The deck gathers in the corner on the sidebar's side.
        let deck = Deck::of(app::settings(cx).appearance.sidebar_right, vw);

        let mut layer = div().id("shell-deal").absolute().top_0().left_0().size_full().occlude();
        // The space button shrinks to its tile in place.
        let b = tg.space;
        let a = side.get(&DealKey::Space).copied().unwrap_or(b);
        let ts = inout(seg(p, 0.0, 0.25));
        if self.shell_space_shown(cx) {
            layer = layer.child(self.deal_space(lerp_r(a, b, ts), ts, 1.0 - seg(p, 0.0, 0.12), t, cx));
        }
        // The Essentials rise into the row.
        let mut ess_i = 0;
        for ((id, g), b) in vis.iter().zip(&tg.tabs) {
            if *g != Group::Essential {
                continue;
            }
            let a = side.get(&DealKey::Tab(*id)).copied().unwrap_or(*b);
            let (r, te) = risen(p, ess_i, a, *b);
            ess_i += 1;
            let icon = lerp(ESS_ICON, n::size::ICON, te);
            let host = if p < 0.5 { Host::Essentials } else { Host::Strip };
            layer = layer.children(self.deal_tab(*id, r, 1.0, icon, true, host, t, cx));
        }
        // The other tabs and the New tab item: the deck, then the deal; the first on top.
        let mut cards: Vec<AnyElement> = Vec::new();
        let mut k = 0;
        for ((id, g), b) in vis.iter().zip(&tg.tabs) {
            if *g == Group::Essential {
                continue;
            }
            let a = side.get(&DealKey::Tab(*id)).copied().unwrap_or_else(|| dock(k, *b, *b, deck));
            let (r, dl, look) = dealt(p, k, a, *b, deck);
            // Pinned tabs are round on the raised black in the strip.
            let round = *g != Group::Today && r[2] < NARROW;
            let look = if *g != Group::Today { look.max(dl) } else { look };
            let host = if p < 0.5 { Host::List } else { Host::Strip };
            cards.extend(self.deal_tab(*id, r, look, n::size::ICON, round, host, t, cx));
            k += 1;
        }
        let b = tg.new_tab;
        let a = side.get(&DealKey::NewTab).copied().unwrap_or_else(|| dock(k, b, b, deck));
        let (r, _, look) = dealt(p, k, a, b, deck);
        cards.push(self.deal_new_tab(r, look, 1.0 - seg(p, 0.0, 0.2), p, t));
        cards.reverse();
        layer.children(cards).into_any_element()
    }

    /// The card look: the raised black with its top light and a drop shadow, `look` strong.
    fn deal_card(r: [f32; 4], radius: f32, look: f32, active: bool, t: &Tokens) -> Div {
        let el = div()
            .absolute()
            .left(px(r[0]))
            .top(px(r[1]))
            .w(px(r[2]))
            .h(px(r[3]))
            .border_2()
            .border_color(transparent_black())
            .rounded(px(radius))
            .flex()
            .items_center()
            .overflow_hidden()
            .whitespace_nowrap();
        if active {
            return selected_surface(el, t, radius);
        }
        if look < 0.001 {
            return el;
        }
        let shadow = BoxShadow {
            color: gpui::black().opacity(CARD_SHADOW * look),
            offset: point(px(0.0), px(CARD_SHADOW_Y * look)),
            blur_radius: px(CARD_SHADOW_BLUR),
            spread_radius: px(0.0),
        };
        el.bg(t.raised.opacity(look)).shadow(vec![shadow]).child(top_light(t.hi.opacity(look), radius, 2.0))
    }

    /// A tab's card: icon and title, or the icon alone when narrow or `round`.
    #[allow(clippy::too_many_arguments)]
    fn deal_tab(&self, id: TabId, r: [f32; 4], look: f32, icon: f32, round: bool, host: Host, t: &Tokens, cx: &mut Context<Self>) -> Option<AnyElement> {
        let tab = self.model.tab(id)?.clone();
        let active = self.model.active_id() == Some(id);
        let narrow = round || r[2] < NARROW;
        let radius = if round { r[2].min(r[3]) / 2.0 } else { t.r_ctl };
        let dim = if super::sidebar::sleeping(&tab) { super::sidebar::SLEEP_OPACITY } else { 1.0 };
        let glyph = div().flex_none().opacity(dim).child(self.shell_tab_icon(&tab, icon, t, cx));
        let mut el = Self::deal_card(r, radius, look, active, t);
        if narrow {
            el = el.justify_center().child(glyph);
        } else {
            let weight = if active { FontWeight::MEDIUM } else { FontWeight::NORMAL };
            let text_w = r[2] - 4.0 - CARD_PAD_L - icon - CARD_GAP - SLOT - CARD_GAP;
            let shown = fit_text(cx, &tab_title(&tab), weight, t.row_font(), text_w.max(0.0));
            el = el
                .pl(px(CARD_PAD_L))
                .gap(px(CARD_GAP))
                .text_size(px(t.row_font()))
                .font_weight(weight)
                .text_color(if active { t.text } else { t.muted })
                .child(glyph)
                .child(div().flex_1().min_w_0().overflow_hidden().opacity(dim).child(shown));
        }
        if active {
            el = el.child(self.bar_probe(id, host));
        }
        Some(el.into_any_element())
    }

    /// The New tab item: the sidebar row (plus, label, key hint) folding into the strip's plus.
    fn deal_new_tab(&self, r: [f32; 4], look: f32, label: f32, p: f32, t: &Tokens) -> AnyElement {
        let fg = Tokens::mix(t.hint, t.muted, p);
        let el = Self::deal_card(r, t.r_ctl, look, false, t);
        if r[2] < NARROW {
            return el.justify_center().child(crate::assets::icon("plus", n::size::BUTTON_ICON, fg)).into_any_element();
        }
        el.pl(px(CARD_PAD_L))
            .pr(px(6.0))
            .gap(px(CARD_GAP))
            .text_size(px(t.row_font()))
            .text_color(fg)
            .child(div().size(px(n::size::ICON)).flex_none().flex().items_center().justify_center().child(crate::assets::icon("plus", m::ICON, fg)))
            .child(div().flex_1().min_w_0().overflow_hidden().opacity(label).child("New tab"))
            .child(div().opacity(label).child(kbd_hint("Ctrl T", t)))
            .into_any_element()
    }

    /// The space button: tile, name and chevron, shrinking to the tile (`ts`: how far).
    fn deal_space(&self, r: [f32; 4], ts: f32, label: f32, t: &Tokens, cx: &gpui::App) -> AnyElement {
        let spaces = &app::settings(cx).spaces;
        let active = self.model.active_space();
        let Some(sp) = spaces.iter().find(|s| s.id == active).or(spaces.first()) else {
            return div().into_any_element();
        };
        let glyph = crate::space_ops::glyph(sp);
        let name: SharedString = sp.name.clone().into();
        let centred = (m::BUTTON - 4.0 - n::size::SPACE_GLYPH) / 2.0;
        div()
            .absolute()
            .left(px(r[0]))
            .top(px(r[1]))
            .w(px(r[2]))
            .h(px(r[3]))
            .border_2()
            .border_color(transparent_black())
            .rounded(px(t.r_ctl))
            .flex()
            .items_center()
            .gap(px(SPACE_GAP))
            .pl(px(lerp(SPACE_PAD_L, centred, ts)))
            .overflow_hidden()
            .whitespace_nowrap()
            .text_size(px(t.row_font()))
            .text_color(t.text)
            .child(space_tile(&glyph, t))
            .child(div().min_w_0().overflow_hidden().font_weight(FontWeight::SEMIBOLD).opacity(label).child(name))
            .child(div().flex_none().opacity(label).child(crate::assets::icon("down", m::ICON_SMALL, t.hint)))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: [f32; 4] = [8.0, 140.0, 216.0, 36.0];
    const B: [f32; 4] = [400.0, 4.0, 224.0, 32.0];

    #[test]
    fn cards_start_in_the_sidebar_and_end_in_the_strip() {
        for k in 0..12 {
            let (r0, dl0, look0) = dealt(0.0, k, A, B, Deck::Left);
            assert_eq!(r0, A);
            assert_eq!((dl0, look0), (0.0, 0.0));
            let (r1, dl1, look1) = dealt(1.0, k, A, B, Deck::Left);
            assert_eq!(r1, B);
            assert_eq!((dl1, look1), (1.0, 0.0));
        }
    }

    #[test]
    fn the_deck_gathers_before_the_deal_and_the_first_card_leaves_first() {
        // Mid-way through: every card is in the deck or on its way out of it, none still in the
        // sidebar; the first card is further along than the next.
        let (r0, dl0, look0) = dealt(0.33, 0, A, B, Deck::Left);
        let (_, dl1, _) = dealt(0.33, 1, A, B, Deck::Left);
        assert!(dl0 > dl1);
        assert!(look0 > 0.5, "a card while dealt looks like a card");
        assert!(r0[0] > DECK_X && r0[0] < B[0]);
        // The fourth card has reached the deck and waits there.
        let (r3, dl3, _) = dealt(0.40, 3, A, B, Deck::Left);
        assert_eq!(dl3, 0.0);
        assert!(r3.iter().zip(dock(3, A, B, Deck::Left)).all(|(a, b)| (a - b).abs() < 1e-3));
        // The deck is in the strip row, the cards a little apart.
        assert_eq!(dock(0, A, B, Deck::Left)[1], B[1]);
        assert_eq!(dock(5, A, B, Deck::Left)[1], B[1] + 3.0 * DECK_STEP);
    }

    #[test]
    fn everything_is_in_place_before_the_page_snaps() {
        for k in 0..30 {
            let (r, dl, _) = dealt(SNAP, k, A, B, Deck::Left);
            assert_eq!(dl, 1.0, "card {k}");
            assert_eq!(r, B);
        }
        for i in 0..8 {
            assert_eq!(risen(SNAP, i, A, B).1, 1.0, "essential {i}");
            assert_eq!(risen(0.45, i, A, B).0, A);
        }
    }

    #[test]
    fn a_right_sidebar_gathers_its_deck_in_the_right_corner() {
        // Mirrored: a card from a right sidebar waits at the end of the strip's room, clear of
        // the window controls, and still starts and ends where it is drawn.
        let vw = 1456.0;
        let deck = Deck::of(true, vw);
        let a = [1240.0, 140.0, 200.0, 36.0];
        let d = dock(0, a, B, deck);
        assert_eq!(d[0] + d[2], vw - 3.0 * m::CAPTION_W - DECK_X);
        assert_eq!(d[1], B[1]);
        let (r3, dl3, _) = dealt(0.40, 3, a, B, deck);
        assert_eq!(dl3, 0.0);
        assert!(r3[0] > vw / 2.0, "the deck is on the right");
        assert_eq!(dealt(0.0, 2, a, B, deck).0, a);
        assert_eq!(dealt(1.0, 2, a, B, deck).0, B);
        assert_eq!(Deck::of(false, vw), Deck::Left);
    }

    #[test]
    fn the_toolbar_leaves_then_comes_back_down() {
        assert_eq!(toolbar_fade(0.0), (1.0, 0.0));
        assert_eq!(toolbar_fade(0.5), (0.0, 0.0));
        assert_eq!(toolbar_fade(SNAP), (0.0, -BAR_DROP));
        assert_eq!(toolbar_fade(1.0), (1.0, 0.0));
    }

    #[test]
    fn the_layout_under_the_cards_changes_at_the_snap() {
        assert_eq!(DealFrame::Live(0.5).layout(Layout::Vertical), Layout::Vertical);
        assert_eq!(DealFrame::Live(SNAP).layout(Layout::Vertical), Layout::Horizontal);
        assert_eq!(DealFrame::Live(0.2).layout(Layout::Horizontal), Layout::Vertical);
        assert_eq!(DealFrame::Off.layout(Layout::Single), Layout::Single);
        assert_eq!(DealFrame::Settling(Layout::Horizontal).layout(Layout::Vertical), Layout::Horizontal);
    }

    #[test]
    fn curves_run_from_zero_to_one() {
        for f in [inout, out] {
            assert_eq!(f(0.0), 0.0);
            assert!((f(1.0) - 1.0).abs() < 1e-6);
            assert!(f(0.25) < f(0.5) && f(0.5) < f(0.75));
        }
        assert_eq!(seg(0.5, 0.6, 0.6), 0.0);
        assert_eq!(seg(0.7, 0.6, 0.6), 1.0);
    }
}
