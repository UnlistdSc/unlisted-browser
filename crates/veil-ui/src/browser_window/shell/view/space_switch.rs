//! The space switch in the shell (Nero, prototype `switchSpace`): the space's tabs
//! leave one after the other (sliding away from the target space beside the sidebar, up in the
//! strip), the model switches, and the new space's tabs come in from the other side, staggered.
//! The Essentials are in every space and stay. Timing lives in `chrome/spaces.rs` (the switch's
//! state, shared with the classic chrome); this is how the shell draws it.

use gpui::{AnyElement, IntoElement, ParentElement, Styled, div, px};
use veil_design::nero::motion as nm;

use crate::browser_window::BrowserWindow;

/// How far a tab slides: beside the sidebar, and up or down in the strip.
const SLIDE_SIDE: f32 = 18.0;
const SLIDE_TOP: f32 = 6.0;

/// Progress of `ms` through `[a, b]`, clamped.
fn seg(ms: f32, a: f32, b: f32) -> f32 {
    if b <= a {
        return if ms >= b { 1.0 } else { 0.0 };
    }
    ((ms - a) / (b - a)).clamp(0.0, 1.0)
}

/// The `k`-th tab of the list `ms` into a leg of the switch (`leaving`: the old space's tabs, else
/// the new one's), `dir` +1 towards a later space, `side`: the sidebar (else the strip), at
/// motion `speed`: its offset `(dx, dy)` and opacity.
pub(super) fn item(leaving: bool, ms: f32, k: usize, dir: f32, side: bool, speed: f32) -> (f32, f32, f32) {
    let speed = speed.max(0.05);
    let k = k.min(nm::SPACE_STAGGER_MAX as usize) as f32;
    if leaving {
        let at = k * nm::SPACE_STAGGER_OUT as f32 / speed;
        let t = nm::EXIT.apply(seg(ms, at, at + nm::SPACE_OUT as f32 / speed));
        if side { (-SLIDE_SIDE * dir * t, 0.0, 1.0 - t) } else { (0.0, -SLIDE_TOP * t, 1.0 - t) }
    } else {
        let at = k * nm::SPACE_STAGGER_IN as f32 / speed;
        let t = nm::GLIDE.apply(seg(ms, at, at + nm::SPACE_IN as f32 / speed));
        if side { (SLIDE_SIDE * dir * (1.0 - t), 0.0, t) } else { (0.0, SLIDE_TOP * (1.0 - t), t) }
    }
}

/// One frame of a space switch, as the shell's tab lists draw it.
#[derive(Clone, Copy)]
pub(super) struct SpaceMotion {
    leaving: bool,
    ms: f32,
    dir: f32,
    speed: f32,
}

impl SpaceMotion {
    /// The old space's tabs are on their way out (no selection bar on them).
    pub(super) fn leaving(self) -> bool {
        self.leaving
    }

    /// The `k`-th tab of a list (`side`: the sidebar, else the strip), moved and faded.
    pub(super) fn place(self, el: AnyElement, k: usize, side: bool) -> AnyElement {
        let (dx, dy, o) = item(self.leaving, self.ms, k, self.dir, side, self.speed);
        let wrap = div().relative().flex_none().flex().flex_col().left(px(dx)).top(px(dy)).opacity(o);
        if side { wrap.w_full() } else { wrap }.child(el).into_any_element()
    }
}

impl BrowserWindow {
    /// The space switch under way, if any, for the shell's tab lists (none under reduced
    /// motion: the switch is instant).
    pub(super) fn space_motion(&self, cx: &gpui::Context<Self>) -> Option<SpaceMotion> {
        let speed = crate::motion::nero_speed(cx);
        if speed <= 0.01 {
            return None;
        }
        let (leaving, ms, dir) = self.space_list_motion(cx)?;
        Some(SpaceMotion { leaving, ms, dir, speed })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_tabs_leave_away_from_the_target_and_new_ones_come_from_it() {
        // Towards a later space, beside the sidebar: out to the left, in from the right.
        let (dx, dy, o) = item(true, 0.0, 0, 1.0, true, 1.0);
        assert!(dx.abs() < 1e-3 && dy == 0.0 && (o - 1.0).abs() < 1e-3);
        let (dx, _, o) = item(true, 150.0, 0, 1.0, true, 1.0);
        assert!((dx + SLIDE_SIDE).abs() < 1e-3 && o.abs() < 1e-3);
        let (dx, _, o) = item(false, 0.0, 0, 1.0, true, 1.0);
        assert!((dx - SLIDE_SIDE).abs() < 1e-3 && o.abs() < 1e-3);
        let (dx, _, o) = item(false, 300.0, 0, 1.0, true, 1.0);
        assert!(dx.abs() < 1e-3 && (o - 1.0).abs() < 1e-3);
        // Towards an earlier space the other way round; the strip moves up, then in from below.
        assert!(item(true, 75.0, 0, -1.0, true, 1.0).0 > 0.0);
        let (dx, dy, _) = item(true, 75.0, 0, 1.0, false, 1.0);
        assert!(dx == 0.0 && dy < 0.0);
        assert!(item(false, 75.0, 0, 1.0, false, 1.0).1 > 0.0);
    }

    #[test]
    fn tabs_are_staggered_and_the_stagger_is_capped() {
        // The second tab starts coming in 28 ms after the first.
        assert!(item(false, 28.0, 1, 1.0, true, 1.0).2 < 1e-3);
        assert!(item(false, 28.0, 0, 1.0, true, 1.0).2 > 0.0);
        // Far down the list every tab waits as long as the tenth.
        assert_eq!(item(false, 290.0, 40, 1.0, true, 1.0), item(false, 290.0, 10, 1.0, true, 1.0));
        // Everything has arrived when the switch ends.
        let end = (nm::SPACE_IN + nm::SPACE_STAGGER_IN * nm::SPACE_STAGGER_MAX) as f32;
        assert!((item(false, end, 40, 1.0, true, 1.0).2 - 1.0).abs() < 1e-3);
        // Slower motion stretches it.
        assert!(item(false, 150.0, 0, 1.0, true, 0.5).2 < item(false, 150.0, 0, 1.0, true, 1.0).2);
    }
}
