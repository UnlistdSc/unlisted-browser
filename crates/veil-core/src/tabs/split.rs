//! Split view (D-029): two tabs of a window shown side by side (or stacked) in the page area.
//!
//! A window has at most one pair. The pair stays while the window lives and is shown whenever
//! one of its tabs is the active tab; the other one is then visible too, in its own pane. Any
//! other tab shows alone. Closing either tab, or "Close split", ends the pair. The pair is not
//! written to the session (it lasts for the session of the window).

use veil_engine::{EngineCommand, PhysicalRect, ViewId};

use super::{TabId, TabModel};

/// Smallest share of the page area a pane keeps.
pub const SPLIT_MIN_RATIO: f32 = 0.2;
/// Narrowest pane in physical pixels (when the page area allows it).
const PANE_MIN: i32 = 160;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Split {
    /// Left (or top) pane.
    pub first: TabId,
    /// Right (or bottom) pane.
    pub second: TabId,
    /// Top / bottom instead of left / right.
    pub stacked: bool,
    /// Share of the first pane, `SPLIT_MIN_RATIO..=1 - SPLIT_MIN_RATIO`.
    pub ratio: f32,
}

impl Split {
    pub fn contains(&self, id: TabId) -> bool {
        self.first == id || self.second == id
    }

    /// The other tab of the pair.
    pub fn partner(&self, id: TabId) -> Option<TabId> {
        if self.first == id {
            Some(self.second)
        } else if self.second == id {
            Some(self.first)
        } else {
            None
        }
    }
}

/// The two pane rectangles of `area` with a `gap` between them.
pub fn pane_rects(area: PhysicalRect, stacked: bool, ratio: f32, gap: i32) -> (PhysicalRect, PhysicalRect) {
    let ratio = ratio.clamp(SPLIT_MIN_RATIO, 1.0 - SPLIT_MIN_RATIO);
    let total = if stacked { area.height } else { area.width };
    let avail = (total - gap).max(0);
    let min = PANE_MIN.min(avail / 2);
    let a = ((avail as f32 * ratio).round() as i32).clamp(min, avail - min);
    let b = avail - a;
    if stacked {
        (
            PhysicalRect { x: area.x, y: area.y, width: area.width, height: a },
            PhysicalRect { x: area.x, y: area.y + a + gap, width: area.width, height: b },
        )
    } else {
        (
            PhysicalRect { x: area.x, y: area.y, width: a, height: area.height },
            PhysicalRect { x: area.x + a + gap, y: area.y, width: b, height: area.height },
        )
    }
}

impl TabModel {
    /// The window's pair, shown or not.
    pub fn split(&self) -> Option<Split> {
        self.split
    }

    /// The pair when it is on screen (one of its tabs is active).
    pub fn split_shown(&self) -> Option<Split> {
        self.split.filter(|s| self.active.is_some_and(|a| s.contains(a)))
    }

    /// Pixels between the panes (the UI sets it from its scale).
    pub fn split_gap(&self) -> i32 {
        self.split_gap
    }

    /// Where tab `id`'s view goes: its pane while the pair is shown, else the page area.
    pub fn bounds_for(&self, id: TabId) -> PhysicalRect {
        match self.split_shown() {
            Some(s) if s.contains(id) => {
                let (a, b) = pane_rects(self.viewport, s.stacked, s.ratio, self.split_gap);
                if s.first == id { a } else { b }
            }
            _ => self.viewport,
        }
    }

    /// Live engine views on screen with their rectangles: the active one, plus the partner
    /// while the pair is shown. Native pages have none.
    pub fn visible_views(&self) -> Vec<(TabId, ViewId, PhysicalRect)> {
        let mut ids: Vec<TabId> = self.active.into_iter().collect();
        if let Some(p) = self.split_shown().zip(self.active).and_then(|(s, a)| s.partner(a)) {
            ids.push(p);
        }
        ids.into_iter()
            .filter_map(|id| {
                let t = self.tab(id)?;
                let v = t.view.filter(|_| t.route.is_none())?;
                Some((id, v, self.bounds_for(id)))
            })
            .collect()
    }

    /// Bounds of every live view on screen (after a layout change).
    pub(super) fn layout_cmds(&self) -> Vec<EngineCommand> {
        self.visible_views().into_iter().map(|(_, id, bounds)| EngineCommand::SetBounds { id, bounds }).collect()
    }

    /// Shows the partner of the newly active pair member: its view in its pane, created when
    /// the tab has none (a lazy or slept tab), without taking focus.
    pub(super) fn show_partner(&mut self, active: TabId) -> Vec<EngineCommand> {
        let Some(partner) = self.split_shown().and_then(|s| s.partner(active)) else { return vec![] };
        let Some(idx) = self.index_of(partner) else { return vec![] };
        if self.tabs[idx].route.is_some() {
            return vec![]; // a native page: the UI draws it (or its placeholder) in the pane
        }
        let bounds = self.bounds_for(partner);
        match self.tabs[idx].view {
            Some(v) => vec![EngineCommand::SetBounds { id: v, bounds }, EngineCommand::SetVisible { id: v, visible: true }],
            None => {
                let v = self.alloc_view();
                let url = self.tabs[idx].url.clone();
                let cmd = self.create_view_cmd(v, &url, true, bounds);
                let t = &mut self.tabs[idx];
                t.view = Some(v);
                t.loading = true;
                t.progress = 0.0;
                t.crashed = false;
                t.load_error = None;
                self.recompute(partner);
                vec![cmd]
            }
        }
    }

    /// Shows the active tab beside `other` (the active tab keeps the first pane). Both must be
    /// visible in the current space; a previous pair ends.
    pub fn split_with(&mut self, other: TabId) -> Vec<EngineCommand> {
        let Some(active) = self.active else { return vec![] };
        let space = self.active_space;
        let visible = |m: &Self, id: TabId| m.tab(id).is_some_and(|t| t.essential || t.space == space);
        if other == active || !visible(self, other) {
            return vec![];
        }
        let mut cmds = self.unsplit();
        let (stacked, ratio) = self.split_last.unwrap_or((false, 0.5));
        self.split = Some(Split { first: active, second: other, stacked, ratio });
        cmds.extend(self.show_partner(active));
        cmds.extend(self.layout_cmds());
        cmds
    }

    /// Ends the pair: the active tab fills the page area, the other one is hidden.
    pub fn unsplit(&mut self) -> Vec<EngineCommand> {
        let shown = self.split_shown();
        let Some(s) = self.split.take() else { return vec![] };
        self.split_last = Some((s.stacked, s.ratio));
        let mut cmds = Vec::new();
        if let Some(p) = shown.zip(self.active).and_then(|(s, a)| s.partner(a))
            && let Some(v) = self.tab(p).and_then(|t| t.view)
        {
            cmds.push(EngineCommand::SetVisible { id: v, visible: false });
        }
        cmds.extend(self.layout_cmds());
        cmds
    }

    /// Moves the divider (`ratio` = share of the first pane).
    pub fn set_split_ratio(&mut self, ratio: f32) -> Vec<EngineCommand> {
        let Some(s) = self.split.as_mut() else { return vec![] };
        let r = ratio.clamp(SPLIT_MIN_RATIO, 1.0 - SPLIT_MIN_RATIO);
        if (s.ratio - r).abs() < f32::EPSILON {
            return vec![];
        }
        s.ratio = r;
        self.layout_cmds()
    }

    /// Side by side or stacked.
    pub fn set_split_stacked(&mut self, stacked: bool) -> Vec<EngineCommand> {
        let Some(s) = self.split.as_mut() else { return vec![] };
        if s.stacked == stacked {
            return vec![];
        }
        s.stacked = stacked;
        self.layout_cmds()
    }

    /// Exchanges the panes.
    pub fn swap_split(&mut self) -> Vec<EngineCommand> {
        let Some(s) = self.split.as_mut() else { return vec![] };
        std::mem::swap(&mut s.first, &mut s.second);
        s.ratio = 1.0 - s.ratio;
        self.layout_cmds()
    }

    pub fn set_split_gap(&mut self, gap: i32) -> Vec<EngineCommand> {
        let gap = gap.max(0);
        if gap == self.split_gap {
            return vec![];
        }
        self.split_gap = gap;
        if self.split_shown().is_some() { self.layout_cmds() } else { vec![] }
    }

    /// Ends a pair that no longer fits together (a tab was moved to another space or is gone).
    /// Call after model changes; returns the commands of the change, usually none.
    pub fn split_validate(&mut self) -> Vec<EngineCommand> {
        let Some(s) = self.split else { return vec![] };
        let space_of = |m: &Self, id: TabId| m.tab(id).map(|t| (t.essential, t.space));
        let ok = match (space_of(self, s.first), space_of(self, s.second)) {
            (Some((ea, sa)), Some((eb, sb))) => ea || eb || sa == sb,
            _ => false,
        };
        if ok { vec![] } else { self.unsplit() }
    }

    /// A tab of the pair is going away: the pair ends. Returns the partner.
    pub(super) fn split_forget(&mut self, id: TabId) -> Option<TabId> {
        let s = self.split.filter(|s| s.contains(id))?;
        self.split = None;
        self.split_last = Some((s.stacked, s.ratio));
        s.partner(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tabs::OpenPosition;
    use std::sync::Arc;
    use std::sync::atomic::AtomicU64;
    use veil_engine::{NativeWindow, StorageContext};

    const AREA: PhysicalRect = PhysicalRect { x: 100, y: 50, width: 1000, height: 600 };

    fn model() -> TabModel {
        TabModel::new(NativeWindow(1), AREA, StorageContext::Profile("t".into()), Arc::new(AtomicU64::new(1)))
    }

    fn view(m: &TabModel, id: TabId) -> ViewId {
        m.tab(id).and_then(|t| t.view).unwrap()
    }
    fn shows(c: &[EngineCommand], v: ViewId) -> bool {
        c.iter().any(|c| matches!(c, EngineCommand::SetVisible { id, visible: true } if *id == v))
    }
    fn hides(c: &[EngineCommand], v: ViewId) -> bool {
        c.iter().any(|c| matches!(c, EngineCommand::SetVisible { id, visible: false } if *id == v))
    }
    fn placed(c: &[EngineCommand], v: ViewId, r: PhysicalRect) -> bool {
        c.iter().any(|c| matches!(c, EngineCommand::SetBounds { id, bounds } if *id == v && *bounds == r))
    }

    #[test]
    fn panes_share_the_area() {
        let (a, b) = pane_rects(AREA, false, 0.5, 10);
        assert_eq!((a.x, a.width, b.x, b.width), (100, 495, 605, 495));
        assert_eq!((a.height, b.height), (600, 600));
        let (a, b) = pane_rects(AREA, true, 0.25, 10);
        assert_eq!((a.y, a.height, b.y, b.height), (50, 160, 220, 430));
        // Clamped to the minimum share and pane size.
        let (a, _) = pane_rects(AREA, false, 0.0, 10);
        assert_eq!(a.width, 198);
        let tiny = PhysicalRect { x: 0, y: 0, width: 100, height: 10 };
        let (a, b) = pane_rects(tiny, false, 0.5, 10);
        assert_eq!(a.width + b.width + 10, 100);
    }

    #[test]
    fn a_pair_is_shown_together_and_alone_otherwise() {
        let mut m = model();
        let (a, _) = m.open("https://a.example/", OpenPosition::End, true);
        let (b, _) = m.open("https://b.example/", OpenPosition::End, false);
        let (c, _) = m.open("https://c.example/", OpenPosition::End, false);
        m.activate(a);
        let cmds = m.split_with(b);
        let (pa, pb) = pane_rects(AREA, false, 0.5, m.split_gap());
        assert!(shows(&cmds, view(&m, b)));
        assert!(placed(&cmds, view(&m, a), pa));
        assert!(placed(&cmds, view(&m, b), pb));
        assert_eq!(m.visible_views().len(), 2);
        assert!(!m.can_discard(b), "a visible pane never sleeps");

        // Focus moves to the other pane: nothing is hidden.
        let cmds = m.activate(b);
        assert!(!cmds.iter().any(|c| matches!(c, EngineCommand::SetVisible { visible: false, .. })));
        assert_eq!(m.split_shown().map(|s| s.first), Some(a));

        // Another tab shows alone; both panes are hidden; the pair stays.
        let cmds = m.activate(c);
        for id in [a, b] {
            assert!(hides(&cmds, view(&m, id)));
        }
        assert!(placed(&cmds, view(&m, c), AREA));
        assert!(m.split().is_some() && m.split_shown().is_none());

        // Back to a pane: both return.
        let cmds = m.activate(a);
        assert!(shows(&cmds, view(&m, b)));
        assert!(placed(&cmds, view(&m, b), pb));
    }

    #[test]
    fn layout_changes_and_ending_the_pair() {
        let mut m = model();
        let (a, _) = m.open("https://a.example/", OpenPosition::End, true);
        let (b, _) = m.open("https://b.example/", OpenPosition::End, false);
        m.split_with(b);
        let cmds = m.set_split_ratio(0.7);
        assert_eq!(cmds.len(), 2);
        assert!(m.set_split_ratio(0.7).is_empty());
        assert_eq!(m.set_split_ratio(0.99).len(), 2);
        assert_eq!(m.split().unwrap().ratio, 1.0 - SPLIT_MIN_RATIO);
        m.set_split_stacked(true);
        m.swap_split();
        let s = m.split().unwrap();
        assert_eq!((s.first, s.second, s.stacked), (b, a, true));
        let cmds = m.unsplit();
        assert!(hides(&cmds, view(&m, b)));
        assert!(placed(&cmds, view(&m, a), AREA));
        // A new pair remembers the last layout.
        m.split_with(b);
        assert!(m.split().unwrap().stacked);
    }

    #[test]
    fn closing_a_pane_ends_the_pair() {
        let mut m = model();
        let (a, _) = m.open("https://a.example/", OpenPosition::End, true);
        let (b, _) = m.open("https://b.example/", OpenPosition::End, false);
        m.open("https://c.example/", OpenPosition::End, false);
        m.split_with(b);
        // Closing the active pane: the other pane takes the whole area and the focus.
        let vb = view(&m, b);
        let cmds = m.close(a);
        assert_eq!(m.active_id(), Some(b));
        assert!(m.split().is_none());
        assert!(placed(&cmds, vb, AREA));
        // Closing the other pane: the active one fills the area.
        let (d, _) = m.open("https://d.example/", OpenPosition::End, false);
        m.split_with(d);
        let cmds = m.close(d);
        assert!(m.split().is_none());
        assert!(placed(&cmds, vb, AREA));
    }

    #[test]
    fn moving_a_pane_to_another_space_ends_the_pair() {
        let mut m = model();
        let (a, _) = m.open("https://a.example/", OpenPosition::End, true);
        let (b, _) = m.open("https://b.example/", OpenPosition::End, false);
        m.split_with(b);
        assert!(m.split_validate().is_empty());
        if let Some(t) = m.tabs.iter_mut().find(|t| t.id == b) {
            t.space = 7;
        }
        let cmds = m.split_validate();
        assert!(m.split().is_none());
        assert!(hides(&cmds, view(&m, b)) && placed(&cmds, view(&m, a), AREA));
    }

    #[test]
    fn lazy_partners_get_a_view_and_other_spaces_are_refused() {
        let mut m = model();
        let (a, _) = m.open("https://a.example/", OpenPosition::End, true);
        let lazy = m.open_lazy("https://lazy.example/", "Lazy", false);
        let cmds = m.split_with(lazy);
        assert!(cmds.iter().any(|c| matches!(c, EngineCommand::CreateView(cv) if cv.visible && cv.url == "https://lazy.example/")));
        assert!(m.tab(lazy).unwrap().view.is_some());
        m.unsplit();
        if let Some(t) = m.tabs.iter_mut().find(|t| t.id == lazy) {
            t.space = 99;
        }
        assert!(m.split_with(lazy).is_empty() && m.split().is_none());
        assert!(m.split_with(a).is_empty());
    }
}
