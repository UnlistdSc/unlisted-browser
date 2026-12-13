//! The bar (Nero signature, docs/DESIGN_SYSTEM.md): the accent capsule beside the active side
//! tab or rail button and under the active top tab or Essential. There is one per window and it
//! travels on a spring from tab to tab, also across places (an Essential to a list row, the
//! sidebar to the rail), and fast changes retarget it mid-flight without a jump.
//!
//! How: the active tab's element carries a probe that records its bounds and its clip at
//! prepaint ([`BrowserWindow::bar_probe`]); the bar itself is a window-level canvas drawn over
//! the chrome ([`BrowserWindow::shell_bar`]) whose paint, which runs after every prepaint of the
//! same frame, reads them. So the bar is never a frame late when a list scrolls, and it is
//! clipped like its tab (a row scrolled out of the list hides it) except while it travels, when
//! it may cross from one place to another.

use std::time::Instant;

use gpui::{App, Bounds, ContentMask, Corners, IntoElement, Styled, canvas, fill, point, px, size};
use veil_core::tabs::TabId;
use veil_design::nero as n;

use super::super::motion::{BarTarget, bar_spring};
use super::super::tokens::Tokens;
use crate::browser_window::BrowserWindow;

/// The places that show tabs, each with its bar orientation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Host {
    /// A sidebar row (pinned or today): beside it.
    List,
    /// A round Essential in the sidebar: under it.
    Essentials,
    /// A rail button: beside it.
    Rail,
    /// A top tab or round Essential of the strip: under it.
    Strip,
}

impl Host {
    fn side(self) -> bool {
        matches!(self, Host::List | Host::Rail)
    }
}

/// The bar's rectangle `[x, y, w, h]` for an element whose padding box is `b` (its 2 px focus
/// border around it). As on the site (`.mb-bar::before`, `.notch-bar`): inside the selected
/// surface, on its left edge with [`n::size::BAR_SIDE_INSET`] above and below (side), or on its
/// bottom edge across 40 % of its width (under). A round element (an Essential, a rail square)
/// keeps a short bar outside it: beside it (side) or just below it (under).
pub(super) fn bar_rect(b: [f32; 4], side: bool) -> [f32; 4] {
    let [x, y, w, h] = [b[0] - 2.0, b[1] - 2.0, b[2] + 4.0, b[3] + 4.0];
    let compact = b[2] < 2.0 * b[3];
    match (side, compact) {
        (true, true) => {
            let (bw, bh) = n::size::BAR_SIDE;
            [x - n::size::BAR_SIDE_GAP, y + (h - bh) / 2.0, bw, bh]
        }
        (true, false) => {
            let bh = (b[3] - 2.0 * n::size::BAR_SIDE_INSET).max(10.0);
            [b[0], b[1] + (b[3] - bh) / 2.0, n::size::BAR_SIDE.0, bh]
        }
        (false, true) => {
            let (bw, bh) = n::size::BAR_UNDER;
            [x + (w - bw) / 2.0, y + h + n::size::BAR_UNDER_GAP, bw, bh]
        }
        (false, false) => {
            let bw = (b[2] * 0.4).clamp(n::size::BAR_UNDER.0, n::size::BAR_UNDER_MAX_W);
            let bh = n::size::BAR_UNDER.1;
            [b[0] + (b[2] - bw) / 2.0, b[1] + b[3] - bh, bw, bh]
        }
    }
}

impl BrowserWindow {
    /// Probe for the active tab's element in `host`: where the bar goes this frame.
    /// Only the Line marker (`[nero] marker`) has a bar; with Dot or None the probe records
    /// nothing and the bar leaves.
    pub(super) fn bar_probe(&self, tab: TabId, host: Host) -> impl IntoElement + use<> {
        let cell = self.shell.bar.clone();
        let line = self.shell.tokens.is_none_or(|t| t.marker == veil_core::settings::TabMarker::Line);
        canvas(
            move |bounds, window, _| {
                if !line {
                    return;
                }
                let mask = window.content_mask().bounds;
                cell.borrow_mut().target = Some(BarTarget { key: tab.0 * 4 + host as u64, side: host.side(), bounds, mask });
            },
            |_, _, _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    }

    /// Forget last frame's target (call before the chrome is built: no probe, no bar).
    pub(super) fn bar_begin_frame(&self) {
        self.shell.bar.borrow_mut().target = None;
    }

    /// The bar over the chrome (one per window): add it after the chrome, before the overlays.
    pub(super) fn shell_bar(&self, t: &Tokens, cx: &App) -> impl IntoElement + use<> {
        let cell = self.shell.bar.clone();
        let speed = crate::motion::nero_speed(cx);
        let spring = bar_spring(speed);
        let (accent, glow) = (t.accent, t.bar_glow());
        #[cfg(feature = "ui-test-hooks")]
        let probes = self.shell.probes.clone();
        canvas(
            |_, _, _| {},
            move |_, _, window, _| {
                let mut bar = cell.borrow_mut();
                let Some(target) = bar.target.take() else {
                    #[cfg(feature = "ui-test-hooks")]
                    if bar.glide.key().is_some() {
                        bar.lost += 1;
                        let n = bar.lost as f32;
                        probes.borrow_mut().insert("bar-lost".into(), Bounds::new(point(px(0.0), px(0.0)), size(px(n), px(0.0))));
                    }
                    bar.glide.clear();
                    bar.mask = None;
                    bar.travel_mask = None;
                    return;
                };
                let f = |p: gpui::Pixels| f32::from(p);
                let b = target.bounds;
                let rect = bar_rect([f(b.origin.x), f(b.origin.y), f(b.size.width), f(b.size.height)], target.side);
                // A new journey may cross from one clip to another: it is clipped by both.
                if bar.glide.key().is_some_and(|k| k != target.key) {
                    let from = bar.travel_mask.filter(|_| bar.glide.moving()).or(bar.mask).unwrap_or(target.mask);
                    bar.travel_mask = Some(from.union(&target.mask));
                }
                let [x, y, w, h] = bar.glide.step(target.key, rect, Instant::now(), spring);
                let moving = bar.glide.moving();
                let mask = if moving { bar.travel_mask.unwrap_or(target.mask) } else { target.mask };
                bar.mask = Some(target.mask);
                if !moving {
                    bar.travel_mask = None;
                }
                drop(bar);
                let bounds = Bounds::new(point(px(x), px(y)), size(px(w), px(h)));
                let radii = Corners::all(px(w.min(h) / 2.0));
                window.with_content_mask(Some(ContentMask { bounds: mask }), |window| {
                    window.paint_shadows(bounds, radii, &glow);
                    window.paint_quad(fill(bounds, accent).corner_radii(radii));
                });
                #[cfg(feature = "ui-test-hooks")]
                {
                    let lost = cell.borrow().lost as f32;
                    let mut p = probes.borrow_mut();
                    p.insert("bar".into(), bounds);
                    p.insert("bar-lost".into(), Bounds::new(point(px(0.0), px(0.0)), size(px(lost), px(0.0))));
                }
                if moving {
                    window.request_animation_frame();
                }
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bar_sits_beside_side_tabs_and_under_top_tabs() {
        // A 240 x 36 row at (8, 100): padding box (10, 102, 236, 32).
        // Inside its left edge, 7 px from the top and the bottom (Quiet: 2 px wide).
        let side = bar_rect([10.0, 102.0, 236.0, 32.0], true);
        assert_eq!(side, [10.0, 109.0, 2.0, 18.0]);
        // A 228 x 32 top tab at (100, 4): centred on its bottom edge, 40 % wide up to 72.
        let under = bar_rect([102.0, 6.0, 224.0, 28.0], false);
        assert_eq!(under, [102.0 + (224.0 - 72.0) / 2.0, 32.0, 72.0, 2.0]);
        assert_eq!(bar_rect([102.0, 6.0, 100.0, 28.0], false)[2], 40.0);
        // A round Essential (36 x 36): a short bar just below it; a rail square: beside it.
        assert_eq!(bar_rect([2.0, 2.0, 36.0, 36.0], false), [11.0, 41.0, 18.0, 2.0]);
        assert_eq!(bar_rect([10.0, 10.0, 40.0, 36.0], true)[0], 3.0);
    }
}
