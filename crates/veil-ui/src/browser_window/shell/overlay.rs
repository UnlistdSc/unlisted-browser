//! Overlay stack (Renaissance Phase 3 foundation; see docs/renaissance/STATUS.md R2/R3/R7).
//!
//! Pure model, no GPUI: one explicit stack per window that owns every transient surface
//! (menus, submenus, popovers, palette, dialogs). Wired into `BrowserWindow` by
//! `browser_window/overlays.rs`.
//!
//! Rules (PDR section 5):
//! - At most one live non-modal root (menu / popover / palette) above the top dialog. Opening
//!   another one closes the previous one together with its submenus.
//! - A dialog is modal: it owns focus, everything below it is inert, an outside press is
//!   `Blocked`.
//! - Every transition is interruptible. `close` puts an entry in `Closing`: still rendered, but
//!   not hit-testable, not an occluder and not the focus owner. The caller's animation end calls
//!   `finished`, which only removes an entry that is still `Closing` (stale events are ignored).
//! - Closing an entry yields its `focus_return` token so the caller can restore focus.
// A complete state machine with unit tests; part of its API is exercised only by the tests.
#![allow(dead_code)]


/// Gap between an anchor and the surface opened next to it (logical px).
pub(crate) const ANCHOR_GAP: f32 = 4.0;
/// Minimum distance between a surface and the window bounds (logical px).
pub(crate) const EDGE_MARGIN: f32 = 8.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct OverlayId(pub u64);

/// Identity of the control that opens an overlay (caller supplied), so the same control toggles it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Trigger(pub u64);

/// Rectangle in logical pixels.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub(crate) struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub(crate) const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }
    pub(crate) fn right(&self) -> f32 {
        self.x + self.w
    }
    pub(crate) fn bottom(&self) -> f32 {
        self.y + self.h
    }
    /// Half-open containment: left/top edges inside, right/bottom edges outside.
    pub(crate) fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.right() && y >= self.y && y < self.bottom()
    }
    pub(crate) fn intersects(&self, o: &Rect) -> bool {
        self.x < o.right() && o.x < self.right() && self.y < o.bottom() && o.y < self.bottom()
    }
    /// `self` lies inside `outer` shrunk by `margin` on every side.
    pub(crate) fn is_inside(&self, outer: &Rect, margin: f32) -> bool {
        self.x >= outer.x + margin - 0.001
            && self.y >= outer.y + margin - 0.001
            && self.right() <= outer.right() - margin + 0.001
            && self.bottom() <= outer.bottom() - margin + 0.001
    }
    /// Shrink to the available area when larger than it, then shift to lie inside `bounds`
    /// minus `margin`. Bounds smaller than the margins degrade to a zero-size rect, no panic.
    pub(crate) fn clamp_into(&self, bounds: &Rect, margin: f32) -> Rect {
        let avail_w = (bounds.w - 2.0 * margin).max(0.0);
        let avail_h = (bounds.h - 2.0 * margin).max(0.0);
        let w = self.w.min(avail_w);
        let h = self.h.min(avail_h);
        let min_x = bounds.x + margin.min(bounds.w / 2.0);
        let min_y = bounds.y + margin.min(bounds.h / 2.0);
        let max_x = (min_x + avail_w - w).max(min_x);
        let max_y = (min_y + avail_h - h).max(min_y);
        Rect { x: self.x.clamp(min_x, max_x), y: self.y.clamp(min_y, max_y), w, h }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Placement {
    /// Below the anchor, right edges aligned (default for toolbar menus). Flips above / left-aligned.
    BelowEnd,
    /// Below the anchor, left edges aligned. Flips above / right-aligned.
    BelowStart,
    /// At a point (the anchor's x/y; its size is ignored), e.g. a context menu. Flips left / up.
    AtPoint,
    /// To the right of the anchor, tops aligned (submenus). Flips to the left.
    RightOf,
}

/// The least height worth shrinking a surface to beside its button.
const MIN_ROOM: f32 = 160.0;

/// Position a `size` surface next to `anchor` inside `bounds`: preferred side, flip on collision,
/// then clamp with `EDGE_MARGIN`. A surface larger than the bounds is shrunk to fit; one opened
/// from a button that fits neither below nor above it takes the room of the larger side, so it
/// never covers the button (its list scrolls).
pub(crate) fn place(anchor: Rect, size: (f32, f32), bounds: Rect, pref: Placement) -> Rect {
    let (w, mut h) = size;
    let lo_x = bounds.x + EDGE_MARGIN;
    let hi_x = bounds.right() - EDGE_MARGIN;
    let lo_y = bounds.y + EDGE_MARGIN;
    let hi_y = bounds.bottom() - EDGE_MARGIN;
    if matches!(pref, Placement::BelowEnd | Placement::BelowStart) {
        let room = (hi_y - anchor.bottom() - ANCHOR_GAP).max(anchor.y - ANCHOR_GAP - lo_y);
        if h > room && room >= MIN_ROOM {
            h = room;
        }
    }
    // Vertical for "below the anchor": flip above when it does not fit below and above fits
    // (or simply has more room).
    let below_y = || {
        let y = anchor.bottom() + ANCHOR_GAP;
        if y + h <= hi_y {
            return y;
        }
        let above = anchor.y - ANCHOR_GAP - h;
        let room_below = hi_y - y;
        let room_above = anchor.y - ANCHOR_GAP - lo_y;
        if above >= lo_y || room_above > room_below { above } else { y }
    };
    let (x, y) = match pref {
        Placement::BelowEnd => {
            let mut x = anchor.right() - w;
            if x < lo_x {
                x = anchor.x;
            }
            (x, below_y())
        }
        Placement::BelowStart => {
            let mut x = anchor.x;
            if x + w > hi_x {
                x = anchor.right() - w;
            }
            (x, below_y())
        }
        Placement::AtPoint => {
            let x = if anchor.x + w > hi_x { anchor.x - w } else { anchor.x };
            let y = if anchor.y + h > hi_y { anchor.y - h } else { anchor.y };
            (x, y)
        }
        Placement::RightOf => {
            let x = if anchor.right() + w > hi_x { anchor.x - w } else { anchor.right() };
            (x, anchor.y)
        }
    };
    Rect::new(x, y, w, h).clamp_into(&bounds, EDGE_MARGIN)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Menu { parent: Option<OverlayId> },
    Popover,
    Palette,
    Dialog,
}

impl Kind {
    pub(crate) fn is_modal(&self) -> bool {
        matches!(self, Kind::Dialog)
    }
    fn parent(&self) -> Option<OverlayId> {
        match self {
            Kind::Menu { parent } => *parent,
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Phase {
    Opening,
    Open,
    Closing,
}

/// Where an overlay goes. `Anchored` is re-evaluated on `reposition`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Geometry {
    Fixed(Rect),
    Anchored { anchor: Rect, size: (f32, f32), pref: Placement },
}

/// Everything `open` needs besides the payload.
#[derive(Clone, Debug)]
pub(crate) struct OpenSpec<F> {
    pub kind: Kind,
    pub geometry: Geometry,
    /// The control that opened it; opening again with the same trigger toggles / reverses.
    pub trigger: Option<Trigger>,
    /// Where the trigger is on screen: a press there while the overlay is open closes it (and is
    /// consumed) instead of dismissing and re-opening it.
    pub trigger_rect: Option<Rect>,
    /// Focus target to restore when the overlay closes.
    pub focus_return: Option<F>,
}

impl<F> OpenSpec<F> {
    pub(crate) fn new(kind: Kind, geometry: Geometry) -> Self {
        Self { kind, geometry, trigger: None, trigger_rect: None, focus_return: None }
    }
    pub(crate) fn trigger(mut self, t: Trigger, rect: Option<Rect>) -> Self {
        self.trigger = Some(t);
        self.trigger_rect = rect;
        self
    }
    pub(crate) fn focus_return(mut self, f: F) -> Self {
        self.focus_return = Some(f);
        self
    }
}

/// One stack entry. Read-only for callers (use the stack's methods to change it).
#[derive(Clone, Debug)]
pub(crate) struct Overlay<T, F> {
    pub id: OverlayId,
    pub kind: Kind,
    pub phase: Phase,
    pub rect: Rect,
    pub payload: T,
    pub trigger: Option<Trigger>,
    pub trigger_rect: Option<Rect>,
    pub focus_return: Option<F>,
    geometry: Geometry,
    epoch: u32,
}

impl<T, F> Overlay<T, F> {
    pub(crate) fn is_live(&self) -> bool {
        self.phase != Phase::Closing
    }
    /// Per-entry counter bumped on every phase change; pair with `finished_if`.
    pub(crate) fn epoch(&self) -> u32 {
        self.epoch
    }
}

/// An entry (plus the descendants closed with it) that left the live set.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Closed<F> {
    pub id: OverlayId,
    /// Submenus closed together with `id`, deepest (top-most) first.
    pub descendants: Vec<OverlayId>,
    /// Focus token of `id` itself. Feed `descendants` to the focus model first, then `id`.
    pub focus_return: Option<F>,
}

impl<F> Closed<F> {
    /// Every closed id, deepest first, `id` last.
    pub(crate) fn ids(&self) -> Vec<OverlayId> {
        let mut v = self.descendants.clone();
        v.push(self.id);
        v
    }
}

/// Result of `open`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Opened<F> {
    pub id: OverlayId,
    /// An entry that was still `Closing` was reversed (same id) instead of stacking a second one.
    pub reversed: bool,
    /// Entries this open displaced (previous non-modal root, sibling submenus, ...).
    pub displaced: Vec<Closed<F>>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum PointerOutcome<F> {
    /// The press landed on this entry; the caller routes it to the surface.
    Inside(OverlayId),
    /// Non-modal entries were dismissed. `consume`: the press must not reach what is beneath.
    Dismissed { closed: Vec<Closed<F>>, consume: bool },
    /// A dialog is open and the press was outside it: swallow, nothing closes.
    Blocked,
    /// No overlay involved; the press goes through.
    Pass,
}

impl<F> PointerOutcome<F> {
    /// The press must not reach what is beneath the overlays.
    pub(crate) fn consumed(&self) -> bool {
        match self {
            PointerOutcome::Inside(_) | PointerOutcome::Blocked => true,
            PointerOutcome::Dismissed { consume, .. } => *consume,
            PointerOutcome::Pass => false,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Toggled<F> {
    Opened(Opened<F>),
    Closed(Closed<F>),
}

#[derive(Debug)]
pub(crate) struct OverlayStack<T, F> {
    /// Z-order, bottom first.
    entries: Vec<Overlay<T, F>>,
    next_id: u64,
    bounds: Rect,
}

impl<T, F> OverlayStack<T, F> {
    pub(crate) fn new(bounds: Rect) -> Self {
        Self { entries: Vec::new(), next_id: 1, bounds }
    }

    // ---- queries -----------------------------------------------------------------------------

    pub(crate) fn bounds(&self) -> Rect {
        self.bounds
    }
    /// All entries including `Closing` ones.
    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }
    pub(crate) fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
    pub(crate) fn live_count(&self) -> usize {
        self.entries.iter().filter(|e| e.is_live()).count()
    }
    pub(crate) fn get(&self, id: OverlayId) -> Option<&Overlay<T, F>> {
        self.entries.iter().find(|e| e.id == id)
    }
    pub(crate) fn payload_mut(&mut self, id: OverlayId) -> Option<&mut T> {
        self.entries.iter_mut().find(|e| e.id == id).map(|e| &mut e.payload)
    }
    pub(crate) fn rect(&self, id: OverlayId) -> Option<Rect> {
        self.get(id).map(|e| e.rect)
    }
    /// Everything to render, bottom to top: Opening, Open and Closing.
    pub(crate) fn visible(&self) -> impl Iterator<Item = &Overlay<T, F>> {
        self.entries.iter()
    }
    /// Top-most live entry (the one Escape closes).
    pub(crate) fn top(&self) -> Option<OverlayId> {
        self.entries.iter().rev().find(|e| e.is_live()).map(|e| e.id)
    }
    /// Who owns keyboard focus: the top live entry. A dialog traps focus because nothing live
    /// can be above it except non-modal surfaces opened from it.
    pub(crate) fn focus_owner(&self) -> Option<OverlayId> {
        self.top()
    }
    /// Index of the top live dialog: entries below it are inert.
    fn dialog_floor(&self) -> Option<usize> {
        self.entries.iter().rposition(|e| e.is_live() && e.kind.is_modal())
    }
    fn is_hit_testable_at(&self, idx: usize) -> bool {
        self.entries[idx].is_live() && self.dialog_floor().is_none_or(|f| idx >= f)
    }
    pub(crate) fn is_hit_testable(&self, id: OverlayId) -> bool {
        self.idx(id).is_some_and(|i| self.is_hit_testable_at(i))
    }
    /// A live dialog exists (focus trap, outside press blocked).
    pub(crate) fn has_modal(&self) -> bool {
        self.dialog_floor().is_some()
    }
    /// Rects the page's native view must be cut out around: every live entry. `Closing` entries
    /// are excluded so the page is interactive again the moment a surface starts closing; inert
    /// entries below a dialog are included (they are still painted).
    pub(crate) fn occlusion(&self) -> Vec<Rect> {
        self.entries.iter().filter(|e| e.is_live()).map(|e| e.rect).collect()
    }
    /// The page must not receive pointer input while anything live is open.
    pub(crate) fn blocks_page_input(&self) -> bool {
        self.entries.iter().any(Overlay::is_live)
    }
    pub(crate) fn is_open_trigger(&self, t: Trigger) -> bool {
        self.entries.iter().any(|e| e.is_live() && e.trigger == Some(t))
    }
    pub(crate) fn is_open_kind(&self, pred: impl Fn(&Kind) -> bool) -> bool {
        self.entries.iter().any(|e| e.is_live() && pred(&e.kind))
    }

    // ---- transitions -------------------------------------------------------------------------

    fn idx(&self, id: OverlayId) -> Option<usize> {
        self.entries.iter().position(|e| e.id == id)
    }

    fn resolve(&self, g: Geometry) -> Rect {
        match g {
            Geometry::Fixed(r) => r.clamp_into(&self.bounds, EDGE_MARGIN),
            Geometry::Anchored { anchor, size, pref } => place(anchor, size, self.bounds, pref),
        }
    }

    /// Live descendants of `root` (submenus, any depth), deepest (top-most) first.
    fn descendants_of(&self, root: OverlayId) -> Vec<OverlayId> {
        let mut found: Vec<OverlayId> = vec![root];
        loop {
            let before = found.len();
            for e in &self.entries {
                if e.is_live() && !found.contains(&e.id) && e.kind.parent().is_some_and(|p| found.contains(&p)) {
                    found.push(e.id);
                }
            }
            if found.len() == before {
                break;
            }
        }
        found.remove(0);
        found.sort_by_key(|id| std::cmp::Reverse(self.idx(*id)));
        found
    }

    fn set_closing(&mut self, id: OverlayId) -> Option<Closed<F>>
    where
        F: Clone,
    {
        let idx = self.idx(id)?;
        if !self.entries[idx].is_live() {
            return None;
        }
        let descendants = self.descendants_of(id);
        for d in &descendants {
            if let Some(i) = self.idx(*d) {
                self.entries[i].phase = Phase::Closing;
                self.entries[i].epoch += 1;
            }
        }
        let e = &mut self.entries[idx];
        e.phase = Phase::Closing;
        e.epoch += 1;
        Some(Closed { id, descendants, focus_return: e.focus_return.clone() })
    }

    /// Live non-modal entries above the top dialog (all of them when there is no dialog).
    fn live_non_modal_above_dialog(&self) -> Vec<OverlayId> {
        let floor = self.dialog_floor().map_or(0, |f| f + 1);
        self.entries[floor..].iter().filter(|e| e.is_live() && !e.kind.is_modal()).map(|e| e.id).collect()
    }

    /// Close every id in `ids` that is still live. Parents go first so their submenus fold into
    /// `descendants` instead of being reported twice.
    fn close_many(&mut self, ids: &[OverlayId]) -> Vec<Closed<F>>
    where
        F: Clone,
    {
        let mut ordered: Vec<OverlayId> = ids.to_vec();
        ordered.sort_by_key(|id| self.idx(*id));
        ordered.into_iter().filter_map(|id| self.set_closing(id)).collect()
    }

    /// Entries that must close because a `kind` entry is opening (never `keep`).
    fn displace_for(&mut self, kind: &Kind, keep: Option<OverlayId>) -> Vec<Closed<F>>
    where
        F: Clone,
    {
        let victims: Vec<OverlayId> = match kind {
            // Submenu: only its siblings (same parent) go.
            Kind::Menu { parent: Some(p) } => self
                .entries
                .iter()
                .filter(|e| e.is_live() && e.kind.parent() == Some(*p) && Some(e.id) != keep)
                .map(|e| e.id)
                .collect(),
            // Roots and dialogs: every live non-modal entry above the top dialog.
            _ => self.live_non_modal_above_dialog().into_iter().filter(|id| Some(*id) != keep).collect(),
        };
        self.close_many(&victims)
    }

    /// Open an overlay. See the module docs for stacking rules.
    pub(crate) fn open(&mut self, spec: OpenSpec<F>, payload: T) -> Opened<F>
    where
        F: Clone,
    {
        let rect = self.resolve(spec.geometry);
        let OpenSpec { kind, geometry, trigger, trigger_rect, focus_return } = spec;

        // Same trigger already present: reuse that entry (reverse a Closing one, keep a live one).
        if let Some(t) = trigger
            && let Some(idx) = self.entries.iter().position(|e| e.trigger == Some(t))
        {
            let reversed = !self.entries[idx].is_live();
            let id = self.entries[idx].id;
            let mut e = self.entries.remove(idx);
            if reversed {
                e.phase = Phase::Opening;
                e.epoch += 1;
                e.rect = rect;
                e.geometry = geometry;
                e.payload = payload;
                if focus_return.is_some() {
                    e.focus_return = focus_return;
                }
                e.trigger_rect = trigger_rect;
            }
            self.entries.push(e);
            let displaced = if reversed { self.displace_for(&kind, Some(id)) } else { Vec::new() };
            return Opened { id, reversed, displaced };
        }

        let kind = match kind {
            // A submenu whose parent is gone is a root menu.
            Kind::Menu { parent: Some(p) } if !self.get(p).is_some_and(Overlay::is_live) => Kind::Menu { parent: None },
            k => k,
        };
        let displaced = self.displace_for(&kind, None);
        let id = OverlayId(self.next_id);
        self.next_id += 1;
        self.entries.push(Overlay {
            id,
            kind,
            phase: Phase::Opening,
            rect,
            payload,
            trigger,
            trigger_rect,
            focus_return,
            geometry,
            epoch: 0,
        });
        Opened { id, reversed: false, displaced }
    }

    /// Close an entry and its submenus. `None` when unknown or already closing.
    pub(crate) fn close(&mut self, id: OverlayId) -> Option<Closed<F>>
    where
        F: Clone,
    {
        self.set_closing(id)
    }

    /// Trigger activated from the keyboard (or a click not routed through `pointer_down`):
    /// closes the trigger's live overlay, otherwise opens (or reverses) it.
    pub(crate) fn toggle(&mut self, spec: OpenSpec<F>, payload: T) -> Toggled<F>
    where
        F: Clone,
    {
        if let Some(t) = spec.trigger
            && let Some(id) = self.entries.iter().find(|e| e.is_live() && e.trigger == Some(t)).map(|e| e.id)
            && let Some(c) = self.set_closing(id)
        {
            return Toggled::Closed(c);
        }
        Toggled::Opened(self.open(spec, payload))
    }

    /// The caller's open animation ended: Opening -> Open. Ignored in any other phase.
    pub(crate) fn opened(&mut self, id: OverlayId) -> bool {
        match self.entries.iter_mut().find(|e| e.id == id) {
            Some(e) if e.phase == Phase::Opening => {
                e.phase = Phase::Open;
                e.epoch += 1;
                true
            }
            _ => false,
        }
    }

    /// The caller's close animation ended: removes a `Closing` entry. Unknown ids and entries
    /// re-opened meanwhile are ignored (stale event guard). Returns whether it removed one.
    pub(crate) fn finished(&mut self, id: OverlayId) -> bool {
        match self.idx(id) {
            Some(i) if self.entries[i].phase == Phase::Closing => {
                self.entries.remove(i);
                true
            }
            _ => false,
        }
    }

    /// Like `finished`, but also ignored when the entry changed phase since `epoch` was read
    /// (close, reopen, close again while the first close's event is still in flight).
    pub(crate) fn finished_if(&mut self, id: OverlayId, epoch: u32) -> bool {
        match self.get(id) {
            Some(e) if e.epoch == epoch => self.finished(id),
            _ => false,
        }
    }

    /// Escape: closes the top-most live entry only (a submenu before its parent).
    pub(crate) fn escape(&mut self) -> Option<Closed<F>>
    where
        F: Clone,
    {
        let id = self.top()?;
        self.set_closing(id)
    }

    /// A pointer press at `(x, y)` in window logical pixels.
    pub(crate) fn pointer_down(&mut self, x: f32, y: f32) -> PointerOutcome<F>
    where
        F: Clone,
    {
        let floor = self.dialog_floor().unwrap_or(0);
        for i in (floor..self.entries.len()).rev() {
            if self.entries[i].is_live() && self.entries[i].rect.contains(x, y) {
                return PointerOutcome::Inside(self.entries[i].id);
            }
        }
        // A press on the trigger of an open root closes it and is swallowed, so the control does
        // not re-open it. Either way outside presses dismiss every non-modal entry.
        let victims = self.live_non_modal_above_dialog();
        let on_trigger = self.entries[floor..]
            .iter()
            .any(|e| e.is_live() && e.kind.parent().is_none() && e.trigger_rect.is_some_and(|r| r.contains(x, y)));
        if !victims.is_empty() {
            let closed = self.close_many(&victims);
            let consume = on_trigger || !closed.is_empty();
            return PointerOutcome::Dismissed { closed, consume };
        }
        if self.has_modal() { PointerOutcome::Blocked } else { PointerOutcome::Pass }
    }

    /// Content size changed (a submenu replaced the list): place the entry again. Phase is kept.
    pub(crate) fn set_geometry(&mut self, id: OverlayId, geometry: Geometry) -> Option<Rect> {
        let rect = self.resolve(geometry);
        let e = self.entries.iter_mut().find(|e| e.id == id)?;
        e.geometry = geometry;
        e.rect = rect;
        Some(rect)
    }

    /// A surface whose size comes from layout (popover, palette, dialog) reports where it was
    /// actually drawn. The measured rect is used as is (it already is on screen) and replaces
    /// the placeholder given at `open`. Returns whether the rect changed.
    pub(crate) fn set_measured(&mut self, id: OverlayId, rect: Rect) -> bool {
        match self.entries.iter_mut().find(|e| e.id == id) {
            Some(e) if e.rect != rect => {
                e.rect = rect;
                e.geometry = Geometry::Fixed(rect);
                true
            }
            _ => false,
        }
    }

    /// Window resized / moved to another monitor: re-place anchored entries, re-clamp fixed ones.
    pub(crate) fn reposition(&mut self, bounds: Rect) {
        self.bounds = bounds;
        for e in &mut self.entries {
            e.rect = match e.geometry {
                Geometry::Fixed(r) => r.clamp_into(&bounds, EDGE_MARGIN),
                Geometry::Anchored { anchor, size, pref } => place(anchor, size, bounds, pref),
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type Stack = OverlayStack<&'static str, &'static str>;

    const WIN: Rect = Rect::new(0.0, 0.0, 1000.0, 700.0);
    const SZ: (f32, f32) = (200.0, 300.0);

    fn stack() -> Stack {
        OverlayStack::new(WIN)
    }
    fn fixed(x: f32, y: f32, w: f32, h: f32) -> Geometry {
        Geometry::Fixed(Rect::new(x, y, w, h))
    }
    fn menu(g: Geometry) -> OpenSpec<&'static str> {
        OpenSpec::new(Kind::Menu { parent: None }, g)
    }
    fn submenu(parent: OverlayId, g: Geometry) -> OpenSpec<&'static str> {
        OpenSpec::new(Kind::Menu { parent: Some(parent) }, g)
    }
    fn dialog() -> OpenSpec<&'static str> {
        OpenSpec::new(Kind::Dialog, fixed(300.0, 200.0, 400.0, 300.0))
    }
    fn live_ids(s: &Stack) -> Vec<OverlayId> {
        s.visible().filter(|e| e.is_live()).map(|e| e.id).collect()
    }
    fn finish_all(s: &mut Stack) {
        let ids: Vec<_> = s.visible().filter(|e| e.phase == Phase::Closing).map(|e| e.id).collect();
        for id in ids {
            s.finished(id);
        }
    }

    // ---- stacking ----------------------------------------------------------------------------

    #[test]
    fn twenty_open_close_cycles_leave_nothing() {
        let mut s = stack();
        for i in 0..20 {
            let id = s.open(menu(fixed(100.0, 100.0, 200.0, 300.0)), "m").id;
            assert!(s.opened(id));
            assert_eq!(s.close(id).unwrap().id, id);
            assert!(s.finished(id), "cycle {i}");
            assert!(s.is_empty());
        }
        assert!(s.occlusion().is_empty());
        assert!(!s.blocks_page_input());
        assert_eq!(s.top(), None);
    }

    #[test]
    fn ids_are_monotonic_and_never_reused() {
        let mut s = stack();
        let a = s.open(menu(fixed(0.0, 0.0, 50.0, 50.0)), "a").id;
        s.close(a);
        s.finished(a);
        let b = s.open(menu(fixed(0.0, 0.0, 50.0, 50.0)), "b").id;
        assert!(b > a);
    }

    #[test]
    fn repeated_right_click_never_leaves_two_live() {
        let mut s = stack();
        let mut last = None;
        for i in 0..30 {
            let g = Geometry::Anchored { anchor: Rect::new(400.0 + i as f32, 300.0, 0.0, 0.0), size: (180.0, 220.0), pref: Placement::AtPoint };
            let o = s.open(menu(g), "page");
            assert_eq!(s.live_count(), 1, "after open {i}");
            if let Some(prev) = last {
                assert!(o.displaced.iter().any(|c| c.id == prev));
            }
            last = Some(o.id);
            assert_eq!(s.occlusion().len(), 1);
            if i % 3 == 0 {
                finish_all(&mut s);
            }
        }
        finish_all(&mut s);
        assert_eq!(s.len(), 1);
    }

    #[test]
    fn opening_non_modal_root_closes_other_kinds_and_their_submenus() {
        let mut s = stack();
        let m = s.open(menu(fixed(10.0, 10.0, 200.0, 200.0)), "m").id;
        let sub = s.open(submenu(m, fixed(210.0, 10.0, 200.0, 200.0)), "sub").id;
        let o = s.open(OpenSpec::new(Kind::Palette, fixed(300.0, 50.0, 400.0, 300.0)), "pal");
        assert_eq!(s.live_count(), 1);
        assert_eq!(o.displaced.len(), 1);
        assert_eq!(o.displaced[0].id, m);
        assert_eq!(o.displaced[0].descendants, vec![sub]);
        assert_eq!(s.top(), Some(o.id));
    }

    #[test]
    fn closing_a_parent_closes_all_descendants() {
        let mut s = stack();
        let m = s.open(menu(fixed(10.0, 10.0, 200.0, 200.0)), "m").id;
        let sub = s.open(submenu(m, fixed(210.0, 10.0, 200.0, 200.0)), "sub").id;
        let subsub = s.open(submenu(sub, fixed(410.0, 10.0, 200.0, 200.0)), "ss").id;
        assert_eq!(s.live_count(), 3);
        let c = s.close(m).unwrap();
        assert_eq!(c.descendants, vec![subsub, sub], "deepest first");
        assert_eq!(c.ids(), vec![subsub, sub, m]);
        assert_eq!(s.live_count(), 0);
    }

    #[test]
    fn sibling_submenus_replace_each_other_but_not_the_parent() {
        let mut s = stack();
        let m = s.open(menu(fixed(10.0, 10.0, 200.0, 200.0)), "m").id;
        let a = s.open(submenu(m, fixed(210.0, 10.0, 100.0, 100.0)), "a").id;
        let b = s.open(submenu(m, fixed(210.0, 60.0, 100.0, 100.0)), "b");
        assert_eq!(b.displaced.len(), 1);
        assert_eq!(b.displaced[0].id, a);
        assert_eq!(live_ids(&s), vec![m, b.id]);
    }

    #[test]
    fn submenu_with_dead_parent_becomes_root() {
        let mut s = stack();
        let m = s.open(menu(fixed(10.0, 10.0, 100.0, 100.0)), "m").id;
        s.close(m);
        s.finished(m);
        let x = s.open(submenu(m, fixed(10.0, 10.0, 100.0, 100.0)), "x").id;
        assert_eq!(s.get(x).unwrap().kind, Kind::Menu { parent: None });
    }

    // ---- trigger toggle / reverse ------------------------------------------------------------

    #[test]
    fn trigger_toggle_closes_instead_of_reopening() {
        let mut s = stack();
        let spec = || menu(fixed(10.0, 10.0, 100.0, 100.0)).trigger(Trigger(7), None);
        let Toggled::Opened(o) = s.toggle(spec(), "m") else { panic!() };
        assert!(s.is_open_trigger(Trigger(7)));
        let Toggled::Closed(c) = s.toggle(spec(), "m") else { panic!() };
        assert_eq!(c.id, o.id);
        assert!(!s.is_open_trigger(Trigger(7)));
        // A third press while Closing reverses the same entry.
        let Toggled::Opened(o3) = s.toggle(spec(), "m") else { panic!() };
        assert_eq!(o3.id, o.id);
        assert!(o3.reversed);
        assert_eq!(s.len(), 1);
    }

    #[test]
    fn open_with_live_trigger_is_idempotent() {
        let mut s = stack();
        let spec = || menu(fixed(10.0, 10.0, 100.0, 100.0)).trigger(Trigger(1), None);
        let a = s.open(spec(), "m");
        let b = s.open(spec(), "m");
        assert_eq!(a.id, b.id);
        assert!(!b.reversed);
        assert_eq!(s.len(), 1);
    }

    #[test]
    fn pointer_down_on_trigger_closes_and_consumes() {
        let mut s = stack();
        let btn = Rect::new(900.0, 10.0, 30.0, 30.0);
        s.open(menu(fixed(700.0, 44.0, 200.0, 300.0)).trigger(Trigger(3), Some(btn)), "m");
        match s.pointer_down(910.0, 20.0) {
            PointerOutcome::Dismissed { closed, consume } => {
                assert!(consume);
                assert_eq!(closed.len(), 1);
            }
            o => panic!("{o:?}"),
        }
        assert_eq!(s.live_count(), 0);
    }

    #[test]
    fn reverse_during_closing_reuses_the_id_and_stale_finished_is_ignored() {
        let mut s = stack();
        let spec = |x| menu(fixed(x, 10.0, 100.0, 100.0)).trigger(Trigger(1), None);
        let id = s.open(spec(10.0), "m").id;
        s.opened(id);
        s.close(id);
        let epoch_closing = s.get(id).unwrap().epoch();
        let o = s.open(spec(20.0), "m2");
        assert!(o.reversed);
        assert_eq!(o.id, id);
        assert_eq!(s.get(id).unwrap().phase, Phase::Opening);
        assert_eq!(s.get(id).unwrap().payload, "m2");
        // The close animation's end event arrives late: nothing happens.
        assert!(!s.finished(id));
        assert!(!s.finished_if(id, epoch_closing));
        assert_eq!(s.live_count(), 1);
        assert!(s.is_hit_testable(id));
    }

    #[test]
    fn finished_if_ignores_event_from_an_earlier_close() {
        let mut s = stack();
        let spec = || menu(fixed(10.0, 10.0, 100.0, 100.0)).trigger(Trigger(1), None);
        let id = s.open(spec(), "m").id;
        s.close(id);
        let first = s.get(id).unwrap().epoch();
        s.open(spec(), "m");
        s.close(id);
        assert!(!s.finished_if(id, first), "stale epoch");
        assert!(s.finished_if(id, s.get(id).unwrap().epoch()));
    }

    #[test]
    fn finished_on_unknown_or_open_entry_is_ignored() {
        let mut s = stack();
        assert!(!s.finished(OverlayId(99)));
        let id = s.open(menu(fixed(10.0, 10.0, 100.0, 100.0)), "m").id;
        assert!(!s.finished(id));
        s.opened(id);
        assert!(!s.finished(id));
        assert_eq!(s.live_count(), 1);
        assert!(!s.opened(OverlayId(99)));
    }

    // ---- closing entries ---------------------------------------------------------------------

    #[test]
    fn closing_entry_is_rendered_but_not_hit_testable_occluding_or_focus_owner() {
        let mut s = stack();
        let id = s.open(menu(fixed(100.0, 100.0, 200.0, 200.0)), "m").id;
        s.close(id);
        assert_eq!(s.visible().count(), 1);
        assert_eq!(s.visible().next().unwrap().phase, Phase::Closing);
        assert!(!s.is_hit_testable(id));
        assert!(s.occlusion().is_empty());
        assert_eq!(s.focus_owner(), None);
        assert!(!s.blocks_page_input());
        assert!(matches!(s.pointer_down(150.0, 150.0), PointerOutcome::Pass));
        assert!(s.escape().is_none());
        assert!(s.close(id).is_none(), "double close is a no-op");
    }

    // ---- escape ------------------------------------------------------------------------------

    #[test]
    fn escape_closes_submenu_then_parent_then_nothing() {
        let mut s = stack();
        let m = s.open(menu(fixed(10.0, 10.0, 200.0, 200.0)), "m").id;
        let sub = s.open(submenu(m, fixed(210.0, 10.0, 200.0, 200.0)), "sub").id;
        assert_eq!(s.escape().unwrap().id, sub);
        assert_eq!(s.top(), Some(m));
        assert_eq!(s.focus_owner(), Some(m));
        assert_eq!(s.escape().unwrap().id, m);
        assert!(s.escape().is_none());
    }

    #[test]
    fn escape_closes_only_the_top_level() {
        let mut s = stack();
        s.open(dialog(), "d");
        let m = s.open(menu(fixed(320.0, 220.0, 100.0, 100.0)), "m").id;
        assert_eq!(s.escape().unwrap().id, m);
        assert!(s.has_modal(), "dialog survives the first Escape");
        assert!(s.escape().is_some());
        assert!(!s.has_modal());
    }

    // ---- dialog ------------------------------------------------------------------------------

    #[test]
    fn dialog_traps_focus_blocks_outside_clicks_and_escape_closes_it() {
        let mut s = stack();
        let d = s.open(dialog().focus_return("trigger"), "d").id;
        s.opened(d);
        assert_eq!(s.focus_owner(), Some(d));
        assert!(s.has_modal());
        assert!(s.blocks_page_input());
        assert!(matches!(s.pointer_down(10.0, 10.0), PointerOutcome::Blocked));
        assert!(s.pointer_down(10.0, 10.0).consumed());
        assert_eq!(s.live_count(), 1, "outside click does not close a dialog");
        assert!(matches!(s.pointer_down(400.0, 300.0), PointerOutcome::Inside(i) if i == d));
        let c = s.escape().unwrap();
        assert_eq!((c.id, c.focus_return), (d, Some("trigger")));
        assert!(!s.has_modal());
        assert!(!s.blocks_page_input());
    }

    #[test]
    fn everything_below_a_dialog_is_inert() {
        let mut s = stack();
        let d1 = s.open(dialog(), "d1").id;
        let d2 = s.open(OpenSpec::new(Kind::Dialog, fixed(350.0, 250.0, 300.0, 200.0)), "d2").id;
        assert!(!s.is_hit_testable(d1));
        assert!(s.is_hit_testable(d2));
        assert_eq!(s.focus_owner(), Some(d2));
        // A press on d1's visible part (outside d2) is blocked, not routed to d1.
        assert!(matches!(s.pointer_down(310.0, 210.0), PointerOutcome::Blocked));
        s.close(d2);
        assert!(s.is_hit_testable(d1));
        assert_eq!(s.focus_owner(), Some(d1));
    }

    #[test]
    fn opening_a_dialog_dismisses_open_menus() {
        let mut s = stack();
        let m = s.open(menu(fixed(10.0, 10.0, 100.0, 100.0)), "m").id;
        let d = s.open(dialog(), "d");
        assert_eq!(d.displaced.len(), 1);
        assert_eq!(d.displaced[0].id, m);
        assert_eq!(live_ids(&s), vec![d.id]);
    }

    #[test]
    fn menu_over_dialog_is_dismissed_by_outside_click_but_dialog_stays() {
        let mut s = stack();
        let d = s.open(dialog(), "d").id;
        s.open(menu(fixed(320.0, 220.0, 100.0, 100.0)), "m");
        match s.pointer_down(900.0, 600.0) {
            PointerOutcome::Dismissed { closed, consume } => {
                assert!(consume);
                assert_eq!(closed.len(), 1);
            }
            o => panic!("{o:?}"),
        }
        assert_eq!(live_ids(&s), vec![d]);
        // A new menu replaces only non-modal entries, never the dialog.
        s.open(menu(fixed(320.0, 220.0, 100.0, 100.0)), "m2");
        assert_eq!(s.live_count(), 2);
    }

    // ---- pointer -----------------------------------------------------------------------------

    #[test]
    fn pointer_inside_outside_and_pass() {
        let mut s = stack();
        assert!(matches!(s.pointer_down(5.0, 5.0), PointerOutcome::Pass));
        assert!(!s.pointer_down(5.0, 5.0).consumed());
        let m = s.open(menu(fixed(100.0, 100.0, 200.0, 200.0)), "m").id;
        assert!(matches!(s.pointer_down(150.0, 150.0), PointerOutcome::Inside(i) if i == m));
        assert!(matches!(s.pointer_down(300.0, 150.0), PointerOutcome::Dismissed { .. }), "right edge is outside");
        assert_eq!(s.live_count(), 0);
    }

    #[test]
    fn pointer_on_parent_with_submenu_open_is_inside_parent() {
        let mut s = stack();
        let m = s.open(menu(fixed(100.0, 100.0, 200.0, 200.0)), "m").id;
        let sub = s.open(submenu(m, fixed(300.0, 100.0, 200.0, 200.0)), "s").id;
        assert!(matches!(s.pointer_down(150.0, 150.0), PointerOutcome::Inside(i) if i == m));
        assert!(matches!(s.pointer_down(350.0, 150.0), PointerOutcome::Inside(i) if i == sub));
        assert_eq!(s.live_count(), 2);
    }

    #[test]
    fn outside_press_dismisses_menu_with_submenus_and_returns_focus_token() {
        let mut s = stack();
        let m = s.open(menu(fixed(100.0, 100.0, 200.0, 200.0)).focus_return("btn"), "m").id;
        let sub = s.open(submenu(m, fixed(300.0, 100.0, 100.0, 100.0)), "s").id;
        let PointerOutcome::Dismissed { closed, consume } = s.pointer_down(800.0, 600.0) else { panic!() };
        assert!(consume);
        assert_eq!(closed, vec![Closed { id: m, descendants: vec![sub], focus_return: Some("btn") }]);
    }

    // ---- focus return ------------------------------------------------------------------------

    #[test]
    fn every_closed_entry_yields_its_focus_return() {
        let mut s = stack();
        let a = s.open(menu(fixed(10.0, 10.0, 100.0, 100.0)).focus_return("a"), "a").id;
        let b = s.open(OpenSpec::new(Kind::Popover, fixed(300.0, 10.0, 100.0, 100.0)).focus_return("b"), "b");
        assert_eq!(b.displaced[0].id, a);
        assert_eq!(b.displaced[0].focus_return, Some("a"));
        assert_eq!(s.escape().unwrap().focus_return, Some("b"));
    }

    // ---- placement ---------------------------------------------------------------------------

    #[test]
    fn place_default_below_end_right_aligned() {
        let r = place(Rect::new(800.0, 10.0, 30.0, 30.0), SZ, WIN, Placement::BelowEnd);
        assert_eq!(r, Rect::new(630.0, 44.0, 200.0, 300.0));
    }

    #[test]
    fn place_flips_above_at_bottom_edge() {
        let r = place(Rect::new(800.0, 650.0, 30.0, 30.0), SZ, WIN, Placement::BelowEnd);
        assert_eq!(r.bottom(), 650.0 - ANCHOR_GAP);
        assert!(r.is_inside(&WIN, EDGE_MARGIN));
    }

    #[test]
    fn place_flips_horizontally_at_left_and_right_edges() {
        let r = place(Rect::new(20.0, 10.0, 30.0, 30.0), SZ, WIN, Placement::BelowEnd);
        assert_eq!(r.x, 20.0, "left-aligned instead of running off the left edge");
        let r = place(Rect::new(960.0, 10.0, 30.0, 30.0), SZ, WIN, Placement::BelowStart);
        assert_eq!(r.right(), 990.0, "right-aligned instead of running off the right edge");
    }

    #[test]
    fn place_at_point_flips_left_and_up_at_corner() {
        let r = place(Rect::new(990.0, 690.0, 0.0, 0.0), SZ, WIN, Placement::AtPoint);
        assert_eq!((r.right(), r.bottom()), (990.0, 690.0));
        let r = place(Rect::new(100.0, 100.0, 0.0, 0.0), SZ, WIN, Placement::AtPoint);
        assert_eq!((r.x, r.y), (100.0, 100.0));
    }

    #[test]
    fn place_right_of_flips_left() {
        let r = place(Rect::new(100.0, 100.0, 200.0, 30.0), SZ, WIN, Placement::RightOf);
        assert_eq!((r.x, r.y), (300.0, 100.0));
        let r = place(Rect::new(700.0, 100.0, 200.0, 30.0), SZ, WIN, Placement::RightOf);
        assert_eq!(r.right(), 700.0);
    }

    #[test]
    fn place_clamps_at_all_four_edges_and_corners() {
        for (ax, ay) in [(0.0, 300.0), (990.0, 300.0), (500.0, 0.0), (500.0, 690.0), (0.0, 0.0), (995.0, 695.0)] {
            for pref in [Placement::BelowEnd, Placement::BelowStart, Placement::AtPoint, Placement::RightOf] {
                let r = place(Rect::new(ax, ay, 10.0, 10.0), (300.0, 400.0), WIN, pref);
                assert!(r.is_inside(&WIN, EDGE_MARGIN), "{pref:?} at ({ax},{ay}) -> {r:?}");
            }
        }
        let r = place(Rect::new(-50.0, -50.0, 0.0, 0.0), (100.0, 100.0), WIN, Placement::AtPoint);
        assert_eq!((r.x, r.y), (8.0, 8.0));
        let r = place(Rect::new(2000.0, 2000.0, 0.0, 0.0), (100.0, 100.0), WIN, Placement::AtPoint);
        assert_eq!((r.right(), r.bottom()), (992.0, 692.0));
    }

    #[test]
    fn place_in_window_smaller_than_menu_shrinks_to_fit() {
        let small = Rect::new(0.0, 0.0, 150.0, 120.0);
        for pref in [Placement::BelowEnd, Placement::BelowStart, Placement::AtPoint, Placement::RightOf] {
            let r = place(Rect::new(100.0, 50.0, 20.0, 20.0), SZ, small, pref);
            assert!(r.is_inside(&small, EDGE_MARGIN), "{pref:?}: {r:?}");
            assert_eq!((r.x, r.y, r.w, r.h), (8.0, 8.0, 134.0, 104.0));
        }
        let tiny = Rect::new(0.0, 0.0, 10.0, 10.0);
        let r = place(Rect::new(0.0, 0.0, 5.0, 5.0), SZ, tiny, Placement::BelowEnd);
        assert!(r.w == 0.0 && r.h == 0.0, "degenerate bounds do not panic");
    }

    #[test]
    fn a_menu_too_tall_for_its_side_never_covers_its_button() {
        for pref in [Placement::BelowEnd, Placement::BelowStart] {
            let button = Rect::new(800.0, 40.0, 30.0, 30.0);
            let r = place(button, (264.0, 5000.0), WIN, pref);
            assert!(r.y >= button.bottom() && r.is_inside(&WIN, EDGE_MARGIN) && r.h < 5000.0, "{pref:?}: {r:?}");
            let low = Rect::new(800.0, WIN.h - 60.0, 30.0, 30.0);
            let r = place(low, (264.0, 5000.0), WIN, pref);
            assert!(r.bottom() <= low.y && r.is_inside(&WIN, EDGE_MARGIN), "{pref:?}: {r:?}");
        }
    }

    #[test]
    fn open_places_anchored_entries() {
        let mut s = stack();
        let g = Geometry::Anchored { anchor: Rect::new(970.0, 10.0, 20.0, 30.0), size: SZ, pref: Placement::BelowEnd };
        let id = s.open(menu(g), "m").id;
        let r = s.rect(id).unwrap();
        assert!(r.is_inside(&WIN, EDGE_MARGIN));
        assert_eq!(r.right(), 990.0);
    }

    #[test]
    fn reposition_after_resize_replaces_and_reclamps_everything() {
        let mut s = stack();
        let anchor = Rect::new(900.0, 10.0, 30.0, 30.0);
        let g = Geometry::Anchored { anchor, size: SZ, pref: Placement::BelowEnd };
        let anchored = s.open(menu(g), "m").id;
        let d = s.open(dialog(), "d").id;
        let fixed_menu = s.open(menu(fixed(600.0, 400.0, 300.0, 200.0)), "m2").id;
        let small = Rect::new(0.0, 0.0, 500.0, 350.0);
        s.reposition(small);
        assert_eq!(s.bounds(), small);
        for id in [anchored, d, fixed_menu] {
            let r = s.rect(id).unwrap();
            assert!(r.is_inside(&small, EDGE_MARGIN), "{id:?}: {r:?}");
        }
        // Growing back re-places the anchored entry from its anchor, not from the shrunken rect.
        s.reposition(WIN);
        assert_eq!(s.rect(anchored).unwrap(), place(anchor, SZ, WIN, Placement::BelowEnd));
    }

    #[test]
    fn reposition_moves_occlusion_and_hit_test() {
        let mut s = stack();
        let id = s.open(menu(fixed(900.0, 600.0, 200.0, 200.0)), "m").id;
        s.reposition(Rect::new(0.0, 0.0, 800.0, 500.0));
        let r = s.rect(id).unwrap();
        assert_eq!(s.occlusion(), vec![r]);
        assert!(matches!(s.pointer_down(r.x + 1.0, r.y + 1.0), PointerOutcome::Inside(_)));
    }

    #[test]
    fn is_open_kind_and_payload_mut() {
        let mut s = stack();
        let id = s.open(OpenSpec::new(Kind::Palette, fixed(100.0, 50.0, 400.0, 300.0)), "p").id;
        assert!(s.is_open_kind(|k| matches!(k, Kind::Palette)));
        assert!(!s.is_open_kind(|k| matches!(k, Kind::Dialog)));
        *s.payload_mut(id).unwrap() = "q";
        assert_eq!(s.get(id).unwrap().payload, "q");
    }

    #[test]
    fn rect_helpers() {
        let a = Rect::new(0.0, 0.0, 10.0, 10.0);
        assert!(a.contains(0.0, 0.0) && !a.contains(10.0, 5.0));
        assert!(a.intersects(&Rect::new(9.0, 9.0, 5.0, 5.0)));
        assert!(!a.intersects(&Rect::new(10.0, 0.0, 5.0, 5.0)));
    }

    #[test]
    fn set_geometry_replaces_placement_without_touching_the_phase() {
        let mut s = stack();
        let g = Geometry::Anchored { anchor: Rect::new(900.0, 600.0, 0.0, 0.0), size: (200.0, 100.0), pref: Placement::AtPoint };
        let id = s.open(menu(g), "m").id;
        let small = s.rect(id).unwrap();
        let g2 = Geometry::Anchored { anchor: Rect::new(900.0, 600.0, 0.0, 0.0), size: (200.0, 300.0), pref: Placement::AtPoint };
        let big = s.set_geometry(id, g2).unwrap();
        assert!(big.h > small.h && big.is_inside(&WIN, EDGE_MARGIN), "{big:?}");
        assert_eq!(s.get(id).unwrap().phase, Phase::Opening);
        s.reposition(Rect::new(0.0, 0.0, 800.0, 500.0));
        assert!(s.rect(id).unwrap().is_inside(&Rect::new(0.0, 0.0, 800.0, 500.0), EDGE_MARGIN));
    }

    #[test]
    fn measured_rect_is_what_pointer_hit_testing_uses() {
        let mut s = stack();
        let id = s.open(OpenSpec::new(Kind::Popover, fixed(0.0, 0.0, 0.0, 0.0)), "site").id;
        assert!(matches!(s.pointer_down(150.0, 150.0), PointerOutcome::Dismissed { .. }), "placeholder rect is empty");
        let id2 = s.open(OpenSpec::new(Kind::Popover, fixed(0.0, 0.0, 0.0, 0.0)), "site").id;
        assert!(id2 > id);
        assert!(s.set_measured(id2, Rect::new(100.0, 100.0, 200.0, 120.0)));
        assert!(!s.set_measured(id2, Rect::new(100.0, 100.0, 200.0, 120.0)), "unchanged");
        assert_eq!(s.pointer_down(150.0, 150.0), PointerOutcome::Inside(id2));
    }
}
