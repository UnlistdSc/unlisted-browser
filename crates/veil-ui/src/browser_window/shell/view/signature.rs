//! Signature touches drawn by the shell around the page card (redesign PRD phase 4, D-025):
//! the thread that ties the active tab to the card, the ink loading bar on the card's top edge
//! and the page-turn wipe of a space switch. Each is one idea, a few quads per frame, and can be
//! turned off in Settings → Appearance → Details.

use gpui::{Context, Div, Hsla, ParentElement, Styled, div, px};
use veil_design::nero as n;

use super::super::motion::Timing;
use super::super::tokens::Tokens;
use crate::app;
use crate::browser_window::BrowserWindow;

/// The page card in window DIP.
#[derive(Clone, Copy)]
pub(super) struct Card {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    pub radius: f32,
}

impl BrowserWindow {
    /// The ink loading bar: 2 px on the card's top edge, as long as the engine's progress; when
    /// the load ends it runs to full width, dries from the accent to the border colour (400 ms)
    /// and fades. The progress is never fabricated.
    pub(super) fn shell_ink(&mut self, card: Card, t: &Tokens, cx: &mut Context<Self>) -> Option<Div> {
        if !app::settings(cx).appearance.signature.ink {
            self.shell.ink.live = false;
            return None;
        }
        let (tab, loading, progress) = self
            .model
            .active()
            .map_or((None, false, 0.0), |tab| (Some(tab.id), tab.loading && !tab.is_new_tab_page(), tab.progress as f32));
        let ink = &mut self.shell.ink;
        if ink.tab != tab {
            // Another tab: its own load, or nothing (a finished load never dries on a switch).
            ink.tab = tab;
            ink.seq += 1;
            ink.live = loading;
        } else if loading && !ink.loading {
            ink.seq += 1;
            ink.live = true;
        }
        ink.loading = loading;
        if !ink.live {
            return None;
        }
        let seq = ink.seq;
        let target = if loading { progress.clamp(0.05, 1.0) } else { 1.0 };
        let w = self.shell_anim.value(("ink-w", seq), target, 0.0, Timing::INK);
        let dry = self.shell_anim.value(("ink-dry", seq), if loading { 0.0 } else { 1.0 }, 0.0, Timing::DRY);
        let shown = loading || dry < 0.999;
        let op = self.shell_anim.value(("ink-o", seq), if shown { 1.0 } else { 0.0 }, 1.0, Timing::FADE);
        if !shown && op < 0.01 {
            self.shell.ink.live = false;
            return None;
        }
        let colour = Tokens::mix(t.accent, t.divider, dry);
        let span = (card.right - card.left).max(0.0);
        Some(
            div()
                .absolute()
                .left(px(card.left))
                .top(px((card.top - 2.0).max(0.0)))
                .w(px(span * w.clamp(0.0, 1.0)))
                .h(px(2.0))
                .opacity(op)
                .bg(colour),
        )
    }

    /// Page shape (PRD phase 4 customisation): a 1 px border just outside the card, following its
    /// corners. The page's own window covers the inside.
    ///
    /// Nero: a white hairline at 6 % and, 1 px lower, a fainter lip along the bottom curve (the
    /// prototype's `0 0 0 1px` ring and `0 1px 0` shadow). GPUI draws them as borders, never as
    /// shadows: a shadow also fills under its element, which would tint the drawn new tab page.
    /// With `outline` (the Customize "Outline" option) the Nero ring is the stronger line.
    pub(super) fn shell_page_border(card: Card, outline: bool, t: &Tokens) -> Div {
        let radius = if card.radius > 0.5 { card.radius + 1.0 } else { 0.0 };
        let (w, h) = (card.right - card.left + 2.0, card.bottom - card.top + 2.0);
        let ring = div().absolute().left(px(card.left - 1.0)).top(px(card.top - 1.0)).w(px(w)).h(px(h)).rounded(px(radius)).border_1();
        if t.nero {
            // Quiet: the 7 % hairline and, outside it, a very soft shadow (prototype `0 0 0 1px
            // var(--line), 0 1px 6px rgb(0 0 0 / .12)`) as three fading 1 px rings: a GPUI shadow
            // would also fill under the card and tint the drawn new tab page. Children sit inside
            // the ring's border, so ring `i` starts `i + 2` px out from there.
            let edge = if outline { n::overlay::LINE_STRONG } else { n::overlay::PAGE_EDGE };
            let mut ring = ring.border_color(t.over.opacity(edge));
            for (i, a) in n::overlay::PAGE_SHADOW.into_iter().enumerate() {
                let o = i as f32 + 2.0;
                let r = if radius > 0.5 { radius + o - 1.0 } else { 0.0 };
                ring = ring.child(
                    div()
                        .absolute()
                        .left(px(-o))
                        .top(px(-o))
                        .w(px(w + 2.0 * (o - 1.0)))
                        .h(px(h + 2.0 * (o - 1.0)))
                        .rounded(px(r))
                        .border_1()
                        .border_color(gpui::black().opacity(a)),
                );
            }
            ring
        } else {
            ring.border_color(t.divider)
        }
    }


    /// The page turn (touch 7): after a space switch the old frame colour covers the frame and
    /// recedes in the direction of the spaces' order (220 ms). Only colour, only the frame: the
    /// page card keeps its rect and its content.
    pub(super) fn shell_page_turn(&self, card: Card, vw: f32, vh: f32, t: &Tokens, cx: &Context<Self>) -> Option<Div> {
        let (p, dir, colour) = self.page_turn(cx)?;
        if same_colour(colour, t.canvas) {
            return None;
        }
        // The sheet still covers [a, b) of the window's width.
        let w = (1.0 - p) * vw;
        let (a, b) = if dir >= 0.0 { (0.0, w) } else { (vw - w, vw) };
        // The frame is the window minus the card: four bands.
        let bands = [
            (0.0, vw, 0.0, card.top),
            (0.0, vw, card.bottom, vh),
            (0.0, card.left, card.top, card.bottom),
            (card.right, vw, card.top, card.bottom),
        ];
        let mut sheet = div().absolute().inset_0();
        for (l, r, top, bottom) in bands {
            let (l, r) = (l.max(a), r.min(b));
            if r - l < 0.5 || bottom - top < 0.5 {
                continue;
            }
            sheet = sheet.child(div().absolute().left(px(l)).top(px(top)).w(px(r - l)).h(px(bottom - top)).bg(colour));
        }
        Some(sheet)
    }
}

fn same_colour(a: Hsla, b: Hsla) -> bool {
    let (a, b) = (a.to_rgb(), b.to_rgb());
    (a.r - b.r).abs() < 0.004 && (a.g - b.g).abs() < 0.004 && (a.b - b.b).abs() < 0.004
}

impl BrowserWindow {
    /// Joins the new tab page's dock to the frame: the page's hairline ring (and its lip) runs
    /// just outside the card's bottom edge, under the dock; this covers that stretch with the
    /// frame's colour, so the dock grows out of the frame as on the site. Reads where the dock was
    /// laid out this frame (prepaint runs before this paint) and forgets it.
    pub(super) fn shell_dock_patch(&self, t: &Tokens) -> impl gpui::IntoElement + use<> {
        let cell = self.shell.ntp.dock.clone();
        let colour = t.canvas;
        gpui::canvas(
            |_, _, _| {},
            move |_, _, window, _| {
                let Some(b) = cell.take() else { return };
                let r = gpui::Bounds::new(gpui::point(b.origin.x, b.origin.y + b.size.height), gpui::size(b.size.width, px(3.0)));
                window.paint_quad(gpui::fill(r, colour));
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    }
}
