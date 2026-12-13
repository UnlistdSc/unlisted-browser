//! Focus owner (Renaissance Phase 3 foundation; see docs/renaissance/STATUS.md R1/R5/R6/R7).
//!
//! Pure model, no GPUI: which region owns keyboard focus (web content, omnibox, sidebar,
//! overlay, dialog) and the explicit transitions between them. Wired into `BrowserWindow` by
//! `browser_window/overlays.rs`.
//!
//! Two kinds of focus changes:
//! - user intent (`user`): a click or shortcut. Always wins and bumps the intent sequence.
//! - asynchronous requests (`request_async`, `content_focused_by_engine`, `tab_closed`): engine
//!   events and tab side effects. Granted only if the user did not act since the request was
//!   made and nothing that must keep focus (an overlay, a dialog, an omnibox being edited) owns
//!   it. This replaces the 600 ms "ignore page focus after a menu opened" heuristic and the
//!   single overwritable `pending_focus` slot.
//!
//! Every transition returns a `FocusDecision`; the caller performs the side effects (engine
//! focus / blur, GPUI focus handles) outside render.
// A complete state machine with unit tests; part of its API is exercised only by the tests.
#![allow(dead_code)]


use super::overlay::OverlayId;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Region {
    Content,
    Omnibox,
    Sidebar,
    NewTabField,
    /// The find-in-page field.
    Find,
    Internal,
    Overlay(OverlayId),
    Dialog(OverlayId),
}

impl Region {
    fn overlay_id(&self) -> Option<OverlayId> {
        match self {
            Region::Overlay(id) | Region::Dialog(id) => Some(*id),
            _ => None,
        }
    }
    fn is_overlay(&self) -> bool {
        self.overlay_id().is_some()
    }
}

/// Monotonic user-intent counter. Capture `FocusModel::seq()` when starting async work and pass
/// it as `since` when the result arrives.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Default)]
pub(crate) struct Seq(pub u64);

/// What the caller must do to make reality match the model.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct FocusDecision {
    /// Focus now belongs here.
    pub region: Region,
    /// Native web content had focus and must release it (engine blur).
    pub blur_content: bool,
    /// A GPUI element (omnibox, sidebar, overlay, dialog, ...) must take keyboard focus. False
    /// for `Content`: the caller focuses the page through the engine instead.
    pub focus_chrome: bool,
    /// The region changed; false means "nothing to do".
    pub changed: bool,
}

#[derive(Clone, Copy, Debug)]
struct OverlayRec {
    id: OverlayId,
    /// Region that had focus when the overlay opened.
    prev: Region,
}

#[derive(Debug)]
pub(crate) struct FocusModel {
    region: Region,
    seq: Seq,
    omnibox_editing: bool,
    overlays: Vec<OverlayRec>,
}

impl Default for FocusModel {
    fn default() -> Self {
        Self::new()
    }
}

impl FocusModel {
    pub(crate) fn new() -> Self {
        Self { region: Region::Content, seq: Seq(0), omnibox_editing: false, overlays: Vec::new() }
    }

    pub(crate) fn region(&self) -> Region {
        self.region
    }
    pub(crate) fn seq(&self) -> Seq {
        self.seq
    }
    pub(crate) fn omnibox_editing(&self) -> bool {
        self.omnibox_editing
    }
    /// The omnibox has uncommitted user text: async requests must not move focus away from it.
    pub(crate) fn set_omnibox_editing(&mut self, editing: bool) {
        self.omnibox_editing = editing;
    }

    fn move_to(&mut self, to: Region) -> FocusDecision {
        let from = self.region;
        self.region = to;
        FocusDecision {
            region: to,
            blur_content: from == Region::Content && to != Region::Content,
            focus_chrome: to != Region::Content,
            changed: from != to,
        }
    }

    fn stay(&self) -> FocusDecision {
        FocusDecision { region: self.region, blur_content: false, focus_chrome: false, changed: false }
    }

    /// Click or shortcut: always wins. The caller closes overlays it dismissed (call this before
    /// `overlay_closed` so the closing overlay does not restore focus first).
    pub(crate) fn user(&mut self, region: Region) -> FocusDecision {
        self.seq.0 += 1;
        if region != Region::Omnibox {
            self.omnibox_editing = false;
        }
        self.move_to(region)
    }

    /// Engine event / tab side effect asking for `region`. `None` = refused; `Some` = granted
    /// (possibly unchanged).
    pub(crate) fn request_async(&mut self, region: Region, since: Seq) -> Option<FocusDecision> {
        if self.seq > since || self.region.is_overlay() || (self.region == Region::Omnibox && self.omnibox_editing) {
            return None;
        }
        // An async request can never target an overlay it does not own.
        if region.is_overlay() {
            return None;
        }
        Some(self.move_to(region))
    }

    /// The page reports that it took focus (click inside, `focus()` from script).
    pub(crate) fn content_focused_by_engine(&mut self) -> Option<FocusDecision> {
        if self.region.is_overlay() || (self.region == Region::Omnibox && self.omnibox_editing) {
            return None;
        }
        Some(self.move_to(Region::Content))
    }

    /// A tab closed and another became active: focus follows to the content unless something
    /// that must keep focus owns it.
    pub(crate) fn tab_closed(&mut self) -> FocusDecision {
        if self.region.is_overlay() || (self.region == Region::Omnibox && self.omnibox_editing) {
            return self.stay();
        }
        self.move_to(Region::Content)
    }

    /// An overlay opened: it owns focus (a dialog traps it). Returns the focus move.
    pub(crate) fn overlay_opened(&mut self, id: OverlayId, modal: bool) -> FocusDecision {
        self.overlays.retain(|o| o.id != id);
        self.overlays.push(OverlayRec { id, prev: self.region });
        self.move_to(if modal { Region::Dialog(id) } else { Region::Overlay(id) })
    }

    /// An overlay closed. If it owned focus, focus goes to `restore` when that still exists
    /// (`restore_exists`), otherwise to the region focused before the overlay opened (an overlay
    /// that is itself gone is skipped), otherwise to the content. If something else owns focus
    /// already (the user clicked elsewhere), nothing moves. For a chain of submenus close the
    /// deepest first.
    pub(crate) fn overlay_closed(&mut self, id: OverlayId, restore: Option<Region>, restore_exists: bool) -> FocusDecision {
        let Some(pos) = self.overlays.iter().position(|o| o.id == id) else {
            return self.stay();
        };
        let rec = self.overlays.remove(pos);
        if self.region.overlay_id() != Some(id) {
            // Not the owner: just unlink it from the chain so later restores skip it.
            for o in &mut self.overlays {
                if o.prev.overlay_id() == Some(id) {
                    o.prev = rec.prev;
                }
            }
            return self.stay();
        }
        let live = |r: Region, overlays: &[OverlayRec]| match r.overlay_id() {
            Some(oid) => overlays.iter().any(|o| o.id == oid),
            None => true,
        };
        let target = match restore {
            Some(r) if restore_exists && live(r, &self.overlays) => r,
            _ if live(rec.prev, &self.overlays) => rec.prev,
            _ => Region::Content,
        };
        self.move_to(target)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn o(n: u64) -> OverlayId {
        OverlayId(n)
    }

    #[test]
    fn user_intent_always_wins_and_bumps_seq() {
        let mut f = FocusModel::new();
        let s0 = f.seq();
        let d = f.user(Region::Omnibox);
        assert_eq!(d, FocusDecision { region: Region::Omnibox, blur_content: true, focus_chrome: true, changed: true });
        assert!(f.seq() > s0);
        let d = f.user(Region::Content);
        assert_eq!(d, FocusDecision { region: Region::Content, blur_content: false, focus_chrome: false, changed: true });
        assert!(!f.user(Region::Content).changed, "same region: no-op decision");
    }

    #[test]
    fn async_request_granted_when_idle() {
        let mut f = FocusModel::new();
        let since = f.seq();
        let d = f.request_async(Region::NewTabField, since).unwrap();
        assert_eq!(d.region, Region::NewTabField);
        assert!(d.blur_content && d.focus_chrome);
        assert_eq!(f.region(), Region::NewTabField);
        assert_eq!(f.seq(), since, "async requests are not user intent");
    }

    #[test]
    fn async_request_refused_after_user_intent() {
        let mut f = FocusModel::new();
        let since = f.seq(); // a new tab starts loading; it will ask for the NTP field later
        f.user(Region::Sidebar); // user clicks the sidebar meanwhile
        assert!(f.request_async(Region::NewTabField, since).is_none());
        assert_eq!(f.region(), Region::Sidebar);
        // A request made after the click is fine.
        let since2 = f.seq();
        assert!(f.request_async(Region::NewTabField, since2).is_some());
    }

    #[test]
    fn async_request_refused_while_overlay_or_dialog_owns_focus() {
        let mut f = FocusModel::new();
        f.overlay_opened(o(1), false);
        let since = f.seq();
        assert!(f.request_async(Region::Content, since).is_none());
        assert!(f.request_async(Region::Internal, since).is_none());
        assert_eq!(f.region(), Region::Overlay(o(1)));
        f.overlay_closed(o(1), None, false);
        f.overlay_opened(o(2), true);
        assert!(f.request_async(Region::NewTabField, f.seq()).is_none());
        assert_eq!(f.region(), Region::Dialog(o(2)));
    }

    #[test]
    fn async_request_refused_while_omnibox_is_being_edited() {
        let mut f = FocusModel::new();
        f.user(Region::Omnibox);
        f.set_omnibox_editing(true);
        assert!(f.request_async(Region::Content, f.seq()).is_none());
        assert!(f.content_focused_by_engine().is_none());
        assert!(f.request_async(Region::Content, f.seq()).is_none());
        f.set_omnibox_editing(false);
        assert!(f.request_async(Region::Content, f.seq()).is_some());
    }

    #[test]
    fn omnibox_focused_but_not_edited_can_be_replaced_by_async_request() {
        let mut f = FocusModel::new();
        f.user(Region::Omnibox);
        let d = f.request_async(Region::Content, f.seq()).unwrap();
        assert_eq!(d.region, Region::Content);
        assert!(!d.blur_content && !d.focus_chrome);
    }

    #[test]
    fn async_request_cannot_target_an_overlay() {
        let mut f = FocusModel::new();
        assert!(f.request_async(Region::Overlay(o(1)), f.seq()).is_none());
        assert!(f.request_async(Region::Dialog(o(1)), f.seq()).is_none());
    }

    #[test]
    fn page_focus_while_page_menu_open_is_refused_without_a_timer() {
        // R7: engine focus event right after / long after the menu opened is handled the same.
        let mut f = FocusModel::new();
        f.user(Region::Content);
        f.overlay_opened(o(1), false);
        assert!(f.content_focused_by_engine().is_none(), "fast renderer");
        assert!(f.content_focused_by_engine().is_none(), "slow renderer, any delay later");
        assert_eq!(f.region(), Region::Overlay(o(1)));
        // Menu closes (user picked an item): focus returns to Content, later page focus is a no-op.
        let d = f.overlay_closed(o(1), None, false);
        assert_eq!(d.region, Region::Content);
        assert!(!f.content_focused_by_engine().unwrap().changed);
    }

    #[test]
    fn content_focused_by_engine_moves_focus_when_free() {
        let mut f = FocusModel::new();
        f.user(Region::Sidebar);
        let d = f.content_focused_by_engine().unwrap();
        assert_eq!(d.region, Region::Content);
        assert!(d.changed && !d.focus_chrome);
    }

    #[test]
    fn overlay_open_blurs_content_and_takes_chrome_focus() {
        let mut f = FocusModel::new();
        let d = f.overlay_opened(o(1), false);
        assert_eq!(d, FocusDecision { region: Region::Overlay(o(1)), blur_content: true, focus_chrome: true, changed: true });
        let d = f.overlay_opened(o(2), true);
        assert_eq!(d.region, Region::Dialog(o(2)));
        assert!(!d.blur_content, "content already blurred by the first overlay");
    }

    #[test]
    fn close_restores_focus_to_the_trigger_when_it_exists() {
        let mut f = FocusModel::new();
        f.user(Region::Content);
        f.overlay_opened(o(1), false);
        let d = f.overlay_closed(o(1), Some(Region::Sidebar), true);
        assert_eq!(d.region, Region::Sidebar);
        assert!(d.focus_chrome && !d.blur_content);
        assert_eq!(f.region(), Region::Sidebar);
    }

    #[test]
    fn close_falls_back_when_the_trigger_is_gone() {
        let mut f = FocusModel::new();
        f.user(Region::Omnibox);
        f.overlay_opened(o(1), false);
        // Trigger vanished: back to what had focus before the overlay.
        let d = f.overlay_closed(o(1), Some(Region::Sidebar), false);
        assert_eq!(d.region, Region::Omnibox);

        // No token and nothing before: content.
        let mut f = FocusModel::new();
        f.overlay_opened(o(1), false);
        assert_eq!(f.overlay_closed(o(1), None, false).region, Region::Content);
    }

    #[test]
    fn dialog_close_restores_trigger_else_content() {
        let mut f = FocusModel::new();
        f.user(Region::Sidebar);
        f.overlay_opened(o(1), true);
        assert_eq!(f.overlay_closed(o(1), Some(Region::Sidebar), true).region, Region::Sidebar);
        f.overlay_opened(o(2), true);
        // The sidebar item that opened the dialog disappeared and the focus before it is real.
        assert_eq!(f.overlay_closed(o(2), Some(Region::Internal), false).region, Region::Sidebar);
    }

    #[test]
    fn submenu_close_returns_to_parent_then_trigger() {
        let mut f = FocusModel::new();
        f.user(Region::Sidebar);
        f.overlay_opened(o(1), false);
        f.overlay_opened(o(2), false);
        assert_eq!(f.overlay_closed(o(2), None, false).region, Region::Overlay(o(1)));
        assert_eq!(f.overlay_closed(o(1), Some(Region::Sidebar), true).region, Region::Sidebar);
    }

    #[test]
    fn closing_parent_first_then_submenu_still_lands_sensibly() {
        let mut f = FocusModel::new();
        f.user(Region::Omnibox);
        f.overlay_opened(o(1), false);
        f.overlay_opened(o(2), false);
        assert!(!f.overlay_closed(o(1), None, false).changed, "parent is not the owner");
        assert_eq!(f.overlay_closed(o(2), None, false).region, Region::Omnibox, "dead parent skipped");
    }

    #[test]
    fn closing_an_overlay_the_user_already_left_does_not_steal_focus() {
        let mut f = FocusModel::new();
        f.overlay_opened(o(1), false);
        f.user(Region::Content); // click on the page dismissed the menu
        let d = f.overlay_closed(o(1), Some(Region::Sidebar), true);
        assert!(!d.changed);
        assert_eq!(f.region(), Region::Content);
    }

    #[test]
    fn closing_unknown_overlay_is_ignored() {
        let mut f = FocusModel::new();
        f.user(Region::Sidebar);
        let d = f.overlay_closed(o(42), Some(Region::Content), true);
        assert!(!d.changed);
        assert_eq!(f.region(), Region::Sidebar);
    }

    #[test]
    fn twenty_open_close_cycles_leave_focus_where_it_started() {
        let mut f = FocusModel::new();
        f.user(Region::Omnibox);
        for i in 1..=20 {
            f.overlay_opened(o(i), i % 2 == 0);
            f.overlay_closed(o(i), Some(Region::Omnibox), true);
            assert_eq!(f.region(), Region::Omnibox);
        }
        assert!(f.overlays.is_empty());
    }

    #[test]
    fn tab_closed_moves_focus_to_content_unless_protected() {
        let mut f = FocusModel::new();
        f.user(Region::Sidebar);
        let d = f.tab_closed();
        assert_eq!(d.region, Region::Content);
        assert!(!d.focus_chrome);

        f.overlay_opened(o(1), false);
        assert!(!f.tab_closed().changed);
        assert_eq!(f.region(), Region::Overlay(o(1)));

        let mut f = FocusModel::new();
        f.user(Region::Omnibox);
        f.set_omnibox_editing(true);
        assert!(!f.tab_closed().changed);
        assert_eq!(f.region(), Region::Omnibox);
    }

    #[test]
    fn user_moving_away_clears_omnibox_editing() {
        let mut f = FocusModel::new();
        f.user(Region::Omnibox);
        f.set_omnibox_editing(true);
        f.user(Region::Content);
        assert!(!f.omnibox_editing());
        assert!(f.request_async(Region::NewTabField, f.seq()).is_some());
    }

    #[test]
    fn find_field_is_a_chrome_region_like_the_omnibox() {
        let mut f = FocusModel::new();
        let d = f.user(Region::Find);
        assert_eq!(d, FocusDecision { region: Region::Find, blur_content: true, focus_chrome: true, changed: true });
        // A tab side effect may take focus away from the find field (it is not being edited).
        assert!(f.request_async(Region::Content, f.seq()).is_some());
        // Overlay opened over the find field restores it on close.
        f.user(Region::Find);
        f.overlay_opened(o(1), false);
        assert_eq!(f.overlay_closed(o(1), None, false).region, Region::Find);
    }

    #[test]
    fn displaced_menu_does_not_steal_the_restore_target_of_its_replacement() {
        // Opening B while A is open: B takes focus first, A is then closed (not the owner any
        // more) and B still restores to the region that had focus before A.
        let mut f = FocusModel::new();
        f.user(Region::Omnibox);
        f.overlay_opened(o(1), false);
        f.overlay_opened(o(2), false);
        assert!(!f.overlay_closed(o(1), None, false).changed);
        assert_eq!(f.overlay_closed(o(2), None, false).region, Region::Omnibox);
    }
}
