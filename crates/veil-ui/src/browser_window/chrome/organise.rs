//! Organisation (D-022): compact mode (NAV-05) and tab drag and drop (TAB-01).
//!
//! Compact mode hides the sidebar / top band / top bar. A hidden part comes back as an overlay
//! floating above the page (the page never reflows) when the pointer rests on a thin hot strip
//! at the window edge for `appearance.reveal_delay_ms`. The page is a child window, so the
//! overlay is reported to the engine as an occluder (`Occluder::Reveal`).
//!
//! Tab drag and drop is a small state machine owned by the window: a press on a tab becomes a
//! drag after 4 DIP, the drop target is derived from the *natural* (undisplaced) layout of the
//! tabs, displaced tabs are only moved visually (springs), and the tab model is changed once,
//! on release (`TabModel::move_item`). Targets: the Essentials grid, the pinned tree (root or
//! inside a folder, also dropping onto a folder row), today, and space icons.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::{Duration, Instant};

use gpui::{DispatchPhase, MouseMoveEvent, MouseUpEvent, size};
use veil_core::settings::{AutoHide, Layout};
use veil_core::folders::{DragItem, DropTarget, FolderId, MAX_FOLDER_DEPTH, PinnedNode};
use veil_motion::{Animated, Category};

use super::sidebar::{self, Group, SideRow};
use super::*;

/// Hot strip thickness (DIP) when the page has no gutters to hide it in.
pub(in crate::browser_window) const HOT: f32 = 5.0;
/// Pause before a revealed part retreats once the pointer left it.
const HIDE_GRACE: Duration = Duration::from_millis(260);
/// Movement before a press becomes a drag.
const DRAG_THRESHOLD: f32 = 4.0;
/// Distance from a list edge in which dragging scrolls it.
const EDGE: f32 = 32.0;
const GRID_GAP: f32 = 6.0;
pub(in crate::browser_window) const LIST_GAP: f32 = 2.0;
const RAIL_PITCH: f32 = 40.0;
const RAIL_CELL: f32 = 36.0;
/// Height of the Essentials region when it is empty and shown as a drop zone:
/// padding 4 + one cell + separator block 13.
pub(in crate::browser_window) const ZONE_H: f32 = 4.0 + CELL_H + 13.0;

fn f(p: Pixels) -> f32 {
    f32::from(p)
}

fn rect(x: f32, y: f32, w: f32, h: f32) -> Bounds<Pixels> {
    Bounds::new(gpui::point(px(x), px(y)), size(px(w), px(h)))
}

// ---- compact mode ------------------------------------------------------------------------------

/// The part of the interface compact mode can bring back.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(in crate::browser_window) enum Part {
    /// Vertical layout: the sidebar.
    Side,
    /// Vertical layout: the top band. Horizontal layout: the tab strip and toolbar.
    Top,
}

pub(in crate::browser_window) struct Compact {
    side: Animated<f32>,
    top: Animated<f32>,
    /// The part that is (becoming) visible.
    pub want: Option<Part>,
    dwell: Option<(Part, Task<()>)>,
    hide: Option<Task<()>>,
    /// The pointer is on the revealed overlay.
    over: bool,
    /// The pointer rests on this part's hot strip (the overlay slides in under it).
    hot_in: Option<Part>,
    /// Revealed from the keyboard: stays until the pointer visits it or Escape.
    pinned: bool,
}

impl Compact {
    pub(in crate::browser_window) fn new() -> Self {
        let now = Instant::now();
        Self {
            side: Animated::new(0.0, now),
            top: Animated::new(0.0, now),
            want: None,
            dwell: None,
            hide: None,
            over: false,
            hot_in: None,
            pinned: false,
        }
    }
}

/// What compact mode changes in this frame's layout.
#[derive(Clone, Copy, Default)]
pub(in crate::browser_window) struct CompactFrame {
    /// Vertical: the sidebar is out of the layout.
    pub side_hidden: bool,
    /// Vertical: the top band is out of the layout too (`AutoHide::All`).
    pub band_hidden: bool,
    /// Horizontal: strip and toolbar are out of the layout.
    pub top_hidden: bool,
    pub side_p: f32,
    pub top_p: f32,
    /// The overlay is in the element tree (sliding, shown, or about to be focused).
    pub side_live: bool,
    pub top_live: bool,
}

/// Last non-Off mode, so Ctrl+Alt+C returns to what the user had.
static LAST_MODE: AtomicU8 = AtomicU8::new(2);

fn mode_code(m: AutoHide) -> u8 {
    match m {
        AutoHide::Off => 0,
        AutoHide::Sidebar | AutoHide::Auto => 1,
        AutoHide::All => 2,
    }
}

/// The mode Ctrl+Alt+C switches to.
pub(in crate::browser_window) fn toggled(current: AutoHide) -> AutoHide {
    if current != AutoHide::Off {
        LAST_MODE.store(mode_code(current), Ordering::Relaxed);
        return AutoHide::Off;
    }
    match LAST_MODE.load(Ordering::Relaxed) {
        1 => AutoHide::Sidebar,
        _ => AutoHide::All,
    }
}

/// A transparent hit area on a window edge: pointer rest here reveals `part`.
pub(in crate::browser_window) fn hot_edge(
    id: &'static str,
    part: Part,
    vertical_edge: bool,
    top: f32,
    thickness: f32,
    cx: &mut Context<BrowserWindow>,
) -> Stateful<Div> {
    let el = div().id(id).absolute().on_hover(cx.listener(move |this, h: &bool, _, cx| this.compact_hot(part, *h, cx)));
    if vertical_edge {
        el.left_0().top(px(top)).bottom_0().w(px(thickness))
    } else {
        el.top_0().left_0().right_0().h(px(thickness))
    }
}

impl BrowserWindow {
    /// Resolve compact mode for this frame: which parts are out of the layout and how far the
    /// overlays have slid in. Call once per render, before the layout is built.
    /// `mode` is resolved (never `Auto`): see [`BrowserWindow::resolve_auto_hide`]. The
    /// Renaissance shell passes `Vertical` (its only layout family) and its focus mode as `All`.
    pub(in crate::browser_window) fn compact_frame(&mut self, layout: Layout, mode: AutoHide, window: &mut Window, cx: &mut Context<Self>) -> CompactFrame {
        let on = !self.page_fullscreen && mode != AutoHide::Off;
        let mut fr = CompactFrame::default();
        match (on, layout) {
            (true, Layout::Vertical | Layout::Single) => {
                fr.side_hidden = true;
                fr.band_hidden = mode == AutoHide::All;
            }
            (true, Layout::Horizontal) => fr.top_hidden = true,
            _ => {}
        }
        let can = |p: Part| match p {
            Part::Side => fr.side_hidden,
            Part::Top => fr.band_hidden || fr.top_hidden,
        };
        if self.compact.want.is_some_and(|p| !can(p)) {
            self.compact.want = None;
            self.compact.over = false;
            self.compact.pinned = false;
        }
        if self.compact.dwell.as_ref().is_some_and(|(p, _)| !can(*p)) {
            self.compact.dwell = None;
        }
        let now = motion::now();
        let cfg = motion::config(cx);
        let slide = |a: &mut Animated<f32>, part: Part| -> (f32, bool) {
            let target = if self.compact.want == Some(part) && can(part) { 1.0 } else { 0.0 };
            if a.target() != target {
                let drive = if target > 0.0 { cfg.drive(Category::Sidebar) } else { cfg.exit_drive(Category::Sidebar) };
                a.set_target(target, now, drive);
            }
            a.sample(now)
        };
        let (side_p, side_done) = slide(&mut self.compact.side, Part::Side);
        let (top_p, top_done) = slide(&mut self.compact.top, Part::Top);
        if !(side_done && top_done) {
            motion::keep_animating(window);
        }
        fr.side_p = side_p;
        fr.top_p = top_p;
        fr.side_live = fr.side_hidden && (side_p > 0.0 || self.compact.want == Some(Part::Side));
        fr.top_live = (fr.band_hidden || fr.top_hidden) && (top_p > 0.0 || self.compact.want == Some(Part::Top));
        self.compact_fr = fr;
        fr
    }

    /// The compact mode of this window this frame: `appearance.auto_hide` with `Auto` resolved
    /// against the width of the display the window is on (PRD phase 3: compact by default on
    /// screens up to 1366 DIP).
    pub(in crate::browser_window) fn resolve_auto_hide(&self, window: &Window, cx: &App) -> AutoHide {
        let w = window.display(cx).map_or(f32::INFINITY, |d| f32::from(d.bounds().size.width));
        app::settings(cx).appearance.auto_hide.resolve(w)
    }

    /// The overlay that is reported to the engine: while a part is wanted its current slide
    /// rectangle (the hole follows the paint, never exceeds it); while it retreats nothing, so
    /// the hole can never be larger than what is painted.
    pub(in crate::browser_window) fn compact_occlusion(&mut self, fr: &CompactFrame, window: &Window, side_top: f32, side_w: f32, top_h: f32) {
        let vp = window.viewport_size();
        let (vw, vh) = (f(vp.width), f(vp.height));
        let r = match self.compact.want {
            Some(Part::Side) if fr.side_hidden => {
                // The floating panel: inset from the window edges, sliding in from beyond the
                // left edge (the visible part is what covers the page).
                let left = INSET - (1.0 - fr.side_p) * (side_w + INSET);
                let x = left.max(0.0);
                let top = side_top + INSET;
                Some(rect(x, top, (left + side_w - x).max(0.0), (vh - top - INSET).max(0.0)))
            }
            Some(Part::Top) if fr.band_hidden || fr.top_hidden => Some(rect(0.0, 0.0, vw, top_h * fr.top_p)),
            _ => None,
        };
        self.set_occluder(Occluder::Reveal, r.map(|b| physical_rect(b, window)));
    }

    fn compact_busy(&self, part: Part, cx: &App) -> bool {
        if self.popup.is_some()
            || self.palette.is_some()
            || self.modal.is_some()
            || self.site_panel.is_some()
            || self.downloads_open
            || self.sidebar_drag
            || self.splitter_drag
            || self.side.rename.is_some()
            || self.drag.press.is_some()
            || self.drag.active.is_some()
            || cx.has_active_drag()
        {
            return true;
        }
        part == Part::Top && (self.address_focused || self.find_focused || self.omni.is_some() || self.prompt_pending)
    }

    pub(in crate::browser_window) fn compact_reveal(&mut self, part: Part, cx: &mut Context<Self>) {
        self.compact.dwell = None;
        self.compact.hide = None;
        if self.compact.want != Some(part) {
            // One part at a time: the other retreats at once, so the address bar and the
            // tabs are never on screen twice.
            let other = if part == Part::Side { &mut self.compact.top } else { &mut self.compact.side };
            other.snap(0.0, motion::now());
            self.compact.want = Some(part);
            cx.notify();
        }
    }

    /// Reveal `part` now (keyboard) and keep it until the pointer has been on it or Escape.
    pub(in crate::browser_window) fn compact_reveal_pinned(&mut self, part: Part, cx: &mut Context<Self>) {
        self.compact.pinned = !self.compact_busy(part, cx);
        self.compact_reveal(part, cx);
    }

    pub(in crate::browser_window) fn compact_hide_now(&mut self, cx: &mut Context<Self>) {
        self.compact.dwell = None;
        self.compact.hide = None;
        self.compact.pinned = false;
        self.compact.over = false;
        if self.compact.want.take().is_some() {
            cx.notify();
        }
    }

    /// The pointer entered or left a hot strip.
    pub(in crate::browser_window) fn compact_hot(&mut self, part: Part, inside: bool, cx: &mut Context<Self>) {
        if inside {
            self.compact.hot_in = Some(part);
        } else if self.compact.hot_in == Some(part) {
            self.compact.hot_in = None;
        }
        if !inside {
            if self.compact.dwell.as_ref().is_some_and(|(p, _)| *p == part) {
                self.compact.dwell = None;
            }
            return;
        }
        if self.compact.want == Some(part) {
            self.compact.hide = None;
            return;
        }
        if self.compact.dwell.as_ref().is_some_and(|(p, _)| *p == part) || self.compact_busy(part, cx) {
            return;
        }
        let delay = Duration::from_millis(u64::from(app::settings(cx).appearance.reveal_delay_ms));
        if delay.is_zero() {
            self.compact_reveal(part, cx);
            return;
        }
        let task = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(delay).await;
            let _ = this.update(cx, |this, cx| {
                if this.compact.dwell.as_ref().is_some_and(|(p, _)| *p == part) {
                    this.compact_reveal(part, cx);
                }
            });
        });
        self.compact.dwell = Some((part, task));
    }

    /// The pointer entered or left the revealed overlay.
    pub(in crate::browser_window) fn compact_over(&mut self, part: Part, inside: bool, cx: &mut Context<Self>) {
        if self.compact.want != Some(part) {
            return;
        }
        self.compact.over = inside;
        if inside {
            self.compact.hide = None;
            self.compact.pinned = false;
        } else {
            self.compact_schedule_hide(part, cx);
        }
    }

    fn compact_schedule_hide(&mut self, part: Part, cx: &mut Context<Self>) {
        if self.compact.hide.is_some() || self.compact.pinned {
            return;
        }
        self.compact.hide = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(HIDE_GRACE).await;
            let _ = this.update(cx, |this, cx| {
                this.compact.hide = None;
                if this.compact.want == Some(part)
                    && !this.compact.over
                    && this.compact.hot_in != Some(part)
                    && !this.compact.pinned
                    && !this.compact_busy(part, cx)
                {
                    this.compact.want = None;
                    cx.notify();
                }
            });
        }));
    }

    /// Called from render: a blocker (menu, focus, drag) that kept a part open has gone and the
    /// pointer is not on it.
    pub(in crate::browser_window) fn compact_tick(&mut self, cx: &mut Context<Self>) {
        if let Some(part) = self.compact.want
            && !self.compact.over
            && self.compact.hot_in != Some(part)
            && !self.compact.pinned
            && self.compact.dwell.is_none()
            && !self.compact_busy(part, cx)
        {
            self.compact_schedule_hide(part, cx);
        }
    }

    #[cfg(feature = "ui-test-hooks")]
    pub(in crate::browser_window) fn compact_test_state(&self) -> serde_json::Value {
        serde_json::json!({
            "revealed": self.compact.want.map(|p| format!("{p:?}")),
            "over": self.compact.over,
            "pinned": self.compact.pinned,
            "dwell": self.compact.dwell.as_ref().map(|(p, _)| format!("{p:?}")),
        })
    }

    #[cfg(feature = "ui-test-hooks")]
    pub(in crate::browser_window) fn drag_test_state(&self) -> serde_json::Value {
        serde_json::json!({
            "pressed": self.drag.press.is_some(),
            "active": self.drag.active.as_ref().map(|d| format!("{:?}", d.item)),
            "target": self.drag.active.as_ref().and_then(|d| d.target).map(|t| serde_json::json!({"kind": format!("{:?}", t.kind), "slot": t.slot, "into": t.into.map(|f| f.0)})),
            "settling": self.drag.settle.is_some(),
            "zone": self.drag.zone_open,        })
    }

    /// Hot edges (hit areas) and the revealed overlays of compact mode, as root children above
    /// the page. The page itself is never resized by a reveal.
    pub(in crate::browser_window) fn compact_layers(
        &mut self,
        mut root: Div,
        layout: Layout,
        cf: &CompactFrame,
        c: &Colors,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        // Gutters double as hot strips; with a flush page a real strip of HOT DIP is carved.
        let hot = if c.compact || layout == Layout::Horizontal { HOT } else { INSET };
        let band_h = BAND_H;
        let side_top = if cf.band_hidden { 0.0 } else { band_h };
        match layout {
            Layout::Vertical => {
                if cf.side_hidden {
                    let top = if cf.band_hidden { hot } else { band_h };
                    root = root.child(hot_edge("hot-left", Part::Side, true, top, hot, cx));
                }
                if cf.band_hidden {
                    root = root.child(hot_edge("hot-top", Part::Top, false, 0.0, hot, cx));
                }
            }
            Layout::Horizontal if cf.top_hidden => {
                root = root.child(hot_edge("hot-top", Part::Top, false, 0.0, hot, cx));
            }
            _ => {}
        }
        let full_w = self
            .sidebar_user_w
            .unwrap_or_else(|| f32::from(app::settings(cx).appearance.sidebar_width))
            .clamp(SIDEBAR_MIN, SIDEBAR_MAX);
        let top_h = if layout == Layout::Horizontal { STRIP_H + c.toolbar_h } else { band_h };
        if cf.side_live {
            // Zen's floating panel: inset from the window edges, rounded, a 1 DIP ring and a soft
            // shadow. It slides in from beyond the left edge. The fill is the frame colour, or on
            // a tint the tint sampled at the panel (a rounded panel cannot clip the window-wide
            // gradient image); always opaque, because it floats above the page.
            let left = INSET - (1.0 - cf.side_p) * (full_w + INSET);
            let top = side_top + INSET;
            let vh = f(window.viewport_size().height);
            let mut fill = match &c.tint {
                Some((_, spec)) => {
                    let vs = window.viewport_size();
                    spec.at(left + full_w / 2.0, top + (vh - top) / 2.0, f(vs.width), f(vs.height))
                }
                None => c.frame,
            };
            fill.a = 1.0;
            let content = self.sidebar_content(full_w, false, true, c, window, cx);
            let radius = veil_design::radius::PANEL;
            let shadow = gpui::BoxShadow {
                color: gpui::black().opacity(0.34),
                offset: gpui::point(px(0.), px(8.)),
                blur_radius: px(28.),
                spread_radius: px(0.),
            };
            let ring = div().absolute().top_0().left_0().size_full().rounded(px(radius)).border_1().border_color(c.card_ring);
            let el = div()
                .id("side-overlay")
                .absolute()
                .left(px(left))
                .top(px(top))
                .bottom(px(INSET))
                .w(px(full_w))
                .rounded(px(radius))
                .bg(fill)
                .shadow(vec![shadow])
                .overflow_hidden()
                .occlude()
                .on_hover(cx.listener(|this, h: &bool, _, cx| this.compact_over(Part::Side, *h, cx)))
                .child(content)
                .child(ring);
            root = root.child(el);
        }
        if cf.top_live {
            let dy = -(1.0 - cf.top_p) * top_h;
            let inner: AnyElement = if layout == Layout::Horizontal {
                let toolbar = self.toolbar_row(c, cx).children(self.progress_bar(c));
                div()
                    .flex()
                    .flex_col()
                    .child(self.titlebar_horizontal(window, c, cx))
                    .child(toolbar)
                    .into_any_element()
            } else {
                self.vertical_band(window, c, cx).into_any_element()
            };
            let edge = div().absolute().bottom_0().left_0().right_0().h(px(1.)).bg(c.border);
            let el = div()
                .id("top-overlay")
                .absolute()
                .left_0()
                .right_0()
                .top(px(dy))
                .h(px(top_h))
                .occlude()
                .on_hover(cx.listener(|this, h: &bool, _, cx| this.compact_over(Part::Top, *h, cx)))
                .child(inner)
                .child(edge);
            root = root.child(el);
        }
        // The address field (and its anchors) only exist while its host is on screen.
        if (cf.band_hidden || cf.top_hidden) && !cf.top_live {
            self.addr_anchor.set(None);
        }
        self.compact_occlusion(cf, window, side_top, full_w, top_h);
        root
    }

    /// The vertical sidebar is out of the layout (compact mode, as of the last frame).
    pub(in crate::browser_window) fn compact_sidebar_hidden(&self) -> bool {
        self.compact_fr.side_hidden && !self.page_fullscreen
    }

    /// Ctrl+Shift+S while the sidebar is hidden: open the drawer (kept until Escape, the
    /// pointer, or the same command again) or close it.
    pub(in crate::browser_window) fn compact_toggle_side(&mut self, cx: &mut Context<Self>) {
        if self.compact.want == Some(Part::Side) {
            self.compact_hide_now(cx);
        } else {
            self.compact_reveal_pinned(Part::Side, cx);
        }
    }

    /// Ctrl+Alt+C.
    pub(in crate::browser_window) fn toggle_compact_mode(&mut self, cx: &mut Context<Self>) {
        let next = toggled(self.auto_hide);
        app::update_settings(cx, |s| s.appearance.auto_hide = next);
        self.compact_hide_now(cx);
    }

    /// The address bar is about to be focused: bring its host back first.
    pub(in crate::browser_window) fn compact_reveal_for_address(&mut self, cx: &mut Context<Self>) {
        let fr = self.compact_fr;
        if !self.page_fullscreen && (fr.band_hidden || fr.top_hidden) {
            self.compact_reveal(Part::Top, cx);
        }
    }
}

// ---- drag and drop -----------------------------------------------------------------------------

/// Which tab UI is on screen (set by whichever renders tabs each frame).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(in crate::browser_window) enum Mode {
    /// Expanded sidebar: Essentials grid, pinned tree, today list.
    Side,
    /// Collapsed rail: one column of cells, reorder only.
    Rail,
    /// Horizontal strip.
    Strip,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(in crate::browser_window) enum DropKind {
    /// A place in the model: `TabModel::move_item`.
    Model(DropTarget),
    /// A space icon (drop on a space).
    Space(u32),
}

/// Where a dragged item would land, and how to preview it.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(in crate::browser_window) struct Drop {
    pub kind: DropKind,
    /// Slot among the other items of the list it lands in (Side list: among the other rows;
    /// grid: among the other Essentials; rail and strip: among the other tabs).
    pub slot: usize,
    pub group: Group,
    /// Dropping onto this folder (highlight instead of a gap).
    pub into: Option<FolderId>,
    /// Indent level of the gap.
    pub depth: usize,
}

struct Press {
    item: DragItem,
    at: gpui::Point<Pixels>,
    grab: gpui::Point<Pixels>,
    size: gpui::Size<Pixels>,
}

pub(in crate::browser_window) struct Drag {
    item: DragItem,
    mode: Mode,
    group: Group,
    grab: gpui::Point<Pixels>,
    size: gpui::Size<Pixels>,
    pos: gpui::Point<Pixels>,
    target: Option<Drop>,
    last_scroll: Instant,
}

struct Settle {
    item: DragItem,
    from: Bounds<Pixels>,
    /// Where it lands the frame after the drop (the model has changed, the geometry has not
    /// been measured yet); later frames use the measured rectangle.
    fallback: Bounds<Pixels>,
    p: Animated<f32>,
    frames: u32,
}

/// Visual consequences of the current drop target.
#[derive(Default)]
pub(in crate::browser_window) struct Preview {
    offs: HashMap<DragItem, (f32, f32)>,
    new_tab_dy: f32,
    sep_dy: f32,
    sep_hidden: bool,
    clear_dy: f32,
    gap: Option<Bounds<Pixels>>,
    /// The folder row that receives the drop (where it is drawn now).
    into: Option<Bounds<Pixels>>,
}

/// The floating copy of the dragged item: what it is, where, and whether it is drawn as a cell.
pub(in crate::browser_window) struct GhostView {
    pub item: DragItem,
    pub rect: Bounds<Pixels>,
    pub mode: Mode,
    pub cell: bool,
}

/// The drop indicator: the clip surface it lives on, the mark inside it (window space), and
/// whether the mark is a folder receiving the drop.
pub(in crate::browser_window) struct GapView {
    pub clip: Bounds<Pixels>,
    pub mark: Bounds<Pixels>,
    pub into: bool,
}

/// Window-space probes written during prepaint.
#[derive(Default)]
pub(in crate::browser_window) struct DragGeo {
    pub grid: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub region: Rc<Cell<Option<Bounds<Pixels>>>>,
}

/// Geometry of the tab UI that is on screen this frame. The classic values are the default; the
/// Renaissance shell sets its own every frame, so one drop / preview implementation serves both.
#[derive(Clone, Copy)]
pub(in crate::browser_window) struct Metrics {
    /// Essentials grid: columns, gap, cell height, left padding, top padding, space below it.
    pub cols: usize,
    pub grid_gap: f32,
    pub cell_h: f32,
    pub grid_pad_x: f32,
    pub grid_pad_top: f32,
    pub grid_tail: f32,
    /// List rows: distance between two rows, row height, offset of the first row from the top of
    /// the scrolled list, left padding, height between the last pinned and the first today row,
    /// indent of a folder level (0: the gap is always full width).
    pub pitch: f32,
    pub row_h: f32,
    pub list_top: f32,
    pub row_pad_x: f32,
    pub sep_h: f32,
    pub indent: f32,
    /// Rail: distance between two cells, cell size, offset of the first from the list top, and
    /// the extra space at each group boundary.
    pub rail_pitch: f32,
    pub rail_cell: f32,
    pub rail_top: f32,
    pub rail_sep: f32,
    /// Strip: height of a tab, width of a compact (Essential / pinned) tab, and how far above the
    /// tabs a drag still counts as being over the strip.
    pub strip_h: f32,
    pub strip_pin_w: f32,
    pub strip_slack: f32,
}

impl Default for Metrics {
    fn default() -> Self {
        Self {
            cols: 3,
            grid_gap: GRID_GAP,
            cell_h: CELL_H,
            grid_pad_x: 8.0,
            grid_pad_top: 4.0,
            grid_tail: 13.0,
            pitch: sidebar::PITCH,
            row_h: ROW_H,
            list_top: 6.0,
            row_pad_x: 8.0,
            sep_h: sidebar::CLEAR_H,
            indent: sidebar::INDENT,
            rail_pitch: RAIL_PITCH,
            rail_cell: RAIL_CELL,
            rail_top: 8.0,
            rail_sep: 0.0,
            strip_h: TAB_H,
            strip_pin_w: TAB_PIN_W,
            strip_slack: STRIP_H - TAB_H,
        }
    }
}

impl Metrics {
    fn grid_rows(&self, n: usize) -> usize {
        n.div_ceil(self.cols)
    }

    /// Height of the Essentials region for `n` cells.
    fn region_h(&self, n: usize) -> f32 {
        if n == 0 {
            return 0.0;
        }
        let r = self.grid_rows(n) as f32;
        self.grid_pad_top + r * self.cell_h + (r - 1.0) * self.grid_gap + self.grid_tail
    }
}

type SpaceZones = Rc<RefCell<Vec<(u32, Bounds<Pixels>)>>>;

pub(in crate::browser_window) type RectMap = Rc<RefCell<HashMap<DragItem, Bounds<Pixels>>>>;

#[derive(Default)]
pub(in crate::browser_window) struct DragState {
    press: Option<Press>,
    pub active: Option<Drag>,
    settle: Option<Settle>,
    pub preview: Preview,
    pub geo: DragGeo,
    /// Mode of the tab UI rendered this frame.
    pub mode_now: Option<Mode>,
    pub cell_w: f32,
    pub row_w: f32,
    /// Strip tabs of this frame: id, left (content space), width.
    pub strip_items: Vec<(TabId, f32, f32)>,    /// The Essentials region is shown as a drop zone (nothing in it yet).
    pub zone_open: bool,
    /// Visible rows of the pinned tree and today list of this frame, in order.
    pub rows: Vec<SideRow>,
    /// Natural rectangle of each row slot (measured in prepaint, cleared every frame).
    pub rects: RectMap,
    /// The Clear separator row.
    pub sep: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// Space icons that accept a drop (registered by the space switcher every frame).
    space_zones: SpaceZones,
    /// Geometry of the tab UI rendered this frame.
    pub metrics: Metrics,
}

/// Number of centres before `p`: the slot a dragged item takes among the others.
pub(in crate::browser_window) fn slot_by_centers(centers: &[f32], p: f32) -> usize {
    centers.iter().filter(|c| **c < p).count()
}

/// Slot among grid cells (x, y, w, h) in reading order: a cell is before the pointer when it
/// lies on a row above it, or on its row and its centre is left of it.
pub(in crate::browser_window) fn slot_in_grid(cells: &[(f32, f32, f32, f32)], p: (f32, f32)) -> usize {
    cells
        .iter()
        .filter(|(x, y, w, h)| {
            let below = *y + *h < p.1;
            let same_row = p.1 >= *y && p.1 <= *y + *h;
            below || (same_row && *x + *w / 2.0 < p.0)
        })
        .count()
}

/// Offsets of the strip tabs when the dragged one sits in `slot` (among the others) with a
/// gap of `gap_w`: per tab the shift from its natural left, and the gap's left.
pub(in crate::browser_window) fn strip_layout(
    items: &[(TabId, f32, f32)],
    dragged: TabId,
    slot: usize,
    gap_w: f32,
) -> (HashMap<TabId, f32>, f32) {
    let others: Vec<&(TabId, f32, f32)> = items.iter().filter(|i| i.0 != dragged).collect();
    let mut x = items.first().map_or(TAB_LEAD, |i| i.1);
    let mut gap_left = x;
    let mut offs = HashMap::new();
    for (k, it) in others.iter().enumerate() {
        if k == slot {
            gap_left = x;
            x += gap_w;
        }
        offs.insert(it.0, x - it.1);
        x += it.2;
    }
    if slot >= others.len() {
        gap_left = x;
    }
    (offs, gap_left)
}

/// The group a strip drop lands in. The slots `0..=e` belong to Essentials, `e..=e+p` to the
/// pinned tabs, the rest to today; a slot on a boundary belongs to both neighbours and takes
/// the one nearest to where the tab came from (so crossing a boundary changes the group, and
/// standing on the boundary of its own group keeps it).
pub(in crate::browser_window) fn strip_dest_group(slot: usize, ess: usize, pinned: usize, src: Group) -> Group {
    let ranges = [(Group::Essential, 0, ess), (Group::Pinned, ess, ess + pinned), (Group::Today, ess + pinned, usize::MAX)];
    let order = |g: Group| ranges.iter().position(|r| r.0 == g).unwrap_or(0) as isize;
    ranges
        .iter()
        .filter(|(_, lo, hi)| slot >= *lo && slot <= *hi)
        .min_by_key(|(g, _, _)| (order(*g) - order(src)).abs())
        .map_or(src, |r| r.0)
}

/// Index range of `group` among the other tabs: the slots a tab of that group can take.
pub(in crate::browser_window) fn group_slots(others: &[(TabId, Group)], group: Group) -> (usize, usize) {
    let start = others.iter().filter(|(_, g)| *g < group).count();
    let n = others.iter().filter(|(_, g)| *g == group).count();
    (start, start + n)
}

/// Container and index (among its siblings, `exclude` not counted) of `item` in the pinned tree.
pub(in crate::browser_window) fn find_pos(
    nodes: &[PinnedNode],
    parent: Option<FolderId>,
    item: DragItem,
    exclude: DragItem,
) -> Option<(Option<FolderId>, usize)> {
    let mut idx = 0;
    for n in nodes {
        let key = match n {
            PinnedNode::Tab(t) => DragItem::Tab(*t),
            PinnedNode::Folder(f, _) => DragItem::Folder(*f),
        };
        if key == item {
            return Some((parent, idx));
        }
        if key != exclude {
            idx += 1;
        }
        if let PinnedNode::Folder(f, kids) = n
            && let Some(r) = find_pos(kids, Some(*f), item, exclude)
        {
            return Some(r);
        }
    }
    None
}

pub(in crate::browser_window) fn probe(cell: &Rc<Cell<Option<Bounds<Pixels>>>>) -> impl IntoElement {
    let cell = cell.clone();
    canvas(move |b, _, _| cell.set(Some(b)), |_, _, _, _| {}).absolute().top_0().left_0().size_full()
}

/// Measures the natural rectangle of a tree row slot.
pub(in crate::browser_window) fn probe_item(map: &RectMap, key: DragItem) -> impl IntoElement {
    let map = map.clone();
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

/// Window-level mouse listeners of the drag state machine. Registered every frame; they do
/// nothing unless a press or drag is in progress.
pub(in crate::browser_window) fn drag_controller(cx: &mut Context<BrowserWindow>) -> impl IntoElement {
    let weak = cx.entity().downgrade();
    canvas(
        |_, _, _| {},
        move |_, _, window, _| {
            let w1 = weak.clone();
            window.on_mouse_event(move |ev: &MouseMoveEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture {
                    let _ = w1.update(cx, |bw, cx| bw.drag_mouse_move(ev, window, cx));
                }
            });
            let w2 = weak.clone();
            window.on_mouse_event(move |ev: &MouseUpEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture && ev.button == MouseButton::Left {
                    let _ = w2.update(cx, |bw, cx| bw.drag_mouse_up(window, cx));
                }
            });
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

impl BrowserWindow {
    // ---- geometry of the natural layout --------------------------------------------------------

    fn side_cell_rect(&self, i: usize) -> Option<Bounds<Pixels>> {
        let g = self.drag.geo.grid.get()?;
        let cw = self.drag.cell_w;
        let m = &self.drag.metrics;
        Some(rect(
            f(g.origin.x) + m.grid_pad_x + (i % m.cols) as f32 * (cw + m.grid_gap),
            f(g.origin.y) + m.grid_pad_top + (i / m.cols) as f32 * (m.cell_h + m.grid_gap),
            cw,
            m.cell_h,
        ))
    }

    /// Top-left of the first row of the list (scroll applied).
    fn list_origin(&self) -> (f32, f32) {
        let b = self.list_scroll.bounds();
        let o = self.list_scroll.offset();
        (f(b.origin.x) + f(o.x), f(b.origin.y) + f(o.y))
    }

    fn rail_rect(&self, i: usize) -> Bounds<Pixels> {
        let b = self.list_scroll.bounds();
        let (_, y) = self.list_origin();
        let m = &self.drag.metrics;
        let seps = if m.rail_sep > 0.0 {
            let vis = self.visible_tabs();
            (1..=i.min(vis.len().saturating_sub(1))).filter(|k| vis[*k].1 != vis[*k - 1].1).count() as f32
        } else {
            0.0
        };
        rect(f(b.origin.x) + (f(b.size.width) - m.rail_cell) / 2.0, y + m.rail_top + i as f32 * m.rail_pitch + seps * m.rail_sep, m.rail_cell, m.rail_cell)
    }

    fn strip_rect(&self, id: TabId) -> Option<Bounds<Pixels>> {
        let b = self.tab_scroll.bounds();
        let o = self.tab_scroll.offset();
        let (_, left, w) = *self.drag.strip_items.iter().find(|i| i.0 == id)?;
        Some(rect(f(b.origin.x) + f(o.x) + left, f(b.origin.y), w, self.drag.metrics.strip_h))
    }

    fn tab_group(&self, id: TabId) -> Group {
        match self.model.tab(id) {
            Some(t) if t.essential => Group::Essential,
            Some(t) if t.pinned => Group::Pinned,
            _ => Group::Today,
        }
    }

    fn item_group(&self, item: DragItem) -> Group {
        match item {
            DragItem::Tab(t) => self.tab_group(t),
            DragItem::Folder(_) => Group::Pinned,
        }
    }

    /// Where an item sits in the current (undisplaced) layout.
    fn item_rect(&self, mode: Mode, item: DragItem) -> Option<Bounds<Pixels>> {
        match (mode, item) {
            (Mode::Side, DragItem::Tab(id)) if self.tab_group(id) == Group::Essential => {
                let i = self.model.essentials().iter().position(|t| *t == id)?;
                self.side_cell_rect(i)
            }
            (Mode::Side, _) => self.drag.rects.borrow().get(&item).copied(),
            (Mode::Rail, DragItem::Tab(id)) => {
                let i = self.visible_tabs().iter().position(|(t, _)| *t == id)?;
                Some(self.rail_rect(i))
            }
            (Mode::Strip, DragItem::Tab(id)) => self.strip_rect(id),
            _ => None,
        }
    }

    // ---- gesture -------------------------------------------------------------------------------

    fn drag_allowed(&self, cx: &App) -> bool {
        !(self.closing
            || self.page_fullscreen
            || self.popup.is_some()
            || self.palette.is_some()
            || self.modal.is_some()
            || self.sidebar_drag
            || self.splitter_drag
            || self.side.rename.is_some()
            || cx.has_active_drag())
    }

    pub(in crate::browser_window) fn drag_cancel_press(&mut self) {
        self.drag.press = None;
    }

    /// Left press on a tab or folder row. Does not consume the event: clicks, middle click and
    /// the close button keep working; a drag starts only after the pointer moved 4 DIP.
    pub(in crate::browser_window) fn item_press(&mut self, item: DragItem, pos: gpui::Point<Pixels>, cx: &mut Context<Self>) {
        self.drag.press = None;
        let Some(mode) = self.drag.mode_now else { return };
        if !self.drag_allowed(cx) || self.drag.active.is_some() {
            return;
        }
        if mode == Mode::Side && !self.tab_filter.read(cx).text().trim().is_empty() {
            return;
        }
        let Some(r) = self.item_rect(mode, item) else { return };
        if matches!(item, DragItem::Tab(_)) {
            // The close button sits in the last 30 DIP of rows and strip tabs.
            let wide = match mode {
                Mode::Strip => f(r.size.width) > self.drag.metrics.strip_pin_w + 1.0,
                Mode::Side => f(r.size.width) > self.drag.metrics.cell_h * 2.0,
                Mode::Rail => false,
            };
            if wide && f(pos.x) > f(r.right()) - 30.0 {
                return;
            }
        }
        self.drag.press = Some(Press { item, at: pos, grab: pos - r.origin, size: r.size });
    }

    pub(in crate::browser_window) fn drag_mouse_move(&mut self, ev: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        // The off-screen hover-reset moves the window posts to itself (`platform::post_pointer_outside`,
        // x = -10000, no button) say nothing about the button: they must not end a drag.
        if ev.pressed_button.is_none() && f32::from(ev.position.x) < -1000.0 {
            return;
        }
        let left = ev.pressed_button == Some(MouseButton::Left);
        if let Some(p) = &self.drag.press {
            if !left {
                self.drag.press = None;
            } else if self.drag.active.is_none() {
                let (dx, dy) = (f(ev.position.x - p.at.x), f(ev.position.y - p.at.y));
                if dx.hypot(dy) >= DRAG_THRESHOLD {
                    self.drag_begin(ev.position, window, cx);
                }
            }
        }
        if self.drag.active.is_some() {
            if !left {
                // The button was released where we got no event (capture lost).
                self.drag_finish(false, window, cx);
                return;
            }
            if let Some(d) = &mut self.drag.active {
                d.pos = ev.position;
            }
            self.drag_retarget();
            cx.notify();
        }
    }

    pub(in crate::browser_window) fn drag_mouse_up(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.drag.press = None;
        if self.drag.active.is_some() {
            let commit = self.drag.active.as_ref().is_some_and(|d| d.target.is_some());
            self.drag_finish(commit, window, cx);
        }
    }

    fn drag_begin(&mut self, pos: gpui::Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.drag.press.take() else { return };
        let Some(mode) = self.drag.mode_now else { return };
        if !self.drag_allowed(cx) {
            return;
        }
        self.drag.active = Some(Drag {
            item: p.item,
            mode,
            group: self.item_group(p.item),
            grab: p.grab,
            size: p.size,
            pos,
            target: None,
            last_scroll: Instant::now(),
        });
        self.drag.settle = None;
        self.compact.hide = None;
        crate::tooltip::dismiss(cx);
        // Chrome-style: the dragged tab becomes the active one.
        if let DragItem::Tab(id) = p.item
            && self.model.active_id() != Some(id)
        {
            self.activate_tab_id(id, window, cx);
        }
        self.drag_retarget();
        cx.notify();
    }

    /// Esc: drop the drag without moving anything. Returns whether there was one.
    pub(in crate::browser_window) fn drag_cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.drag.press = None;
        if self.drag.active.is_none() {
            return false;
        }
        self.drag_finish(false, window, cx);
        true
    }

    fn drag_finish(&mut self, commit: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = self.drag.active.take() else { return };
        let ghost = self.ghost_rect(&d, window);
        let mut fallback = self.drag.preview.gap.or(self.drag.preview.into).unwrap_or(ghost);
        let mut applied = false;
        if commit && let Some(t) = d.target {
            applied = self.drag_apply(&d, t, window, cx);
        }
        if !applied {
            fallback = self.item_rect(d.mode, d.item).unwrap_or(ghost);
        }
        let cfg = motion::config(cx);
        let mut p = Animated::new(0.0, motion::now());
        p.set_target(1.0, motion::now(), cfg.drive(Category::Tab));
        self.drag.settle = Some(Settle { item: d.item, from: ghost, fallback, p, frames: 0 });
        if applied {
            // The layout already is the preview: displaced rows have nothing left to travel.
            self.drag_forget_offsets();
            self.drag.preview = Preview::default();
        }
        cx.notify();
    }

    fn drag_apply(&mut self, d: &Drag, t: Drop, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match t.kind {
            DropKind::Space(s) => self.drag_drop_on_space(d.item, s, window, cx),
            DropKind::Model(target) => {
                if self.model.move_item(d.item, target).is_err() {
                    return false;
                }
                if let DropTarget::Pinned { parent: Some(f), .. } = target {
                    self.model.set_folder_collapsed(f, false);
                }
                self.model_changed(window, cx);
                true
            }
        }
    }

    // ---- the space-drop API (used by the space switcher, chrome/spaces.rs) ---------------------

    /// Moves a dragged tab or folder into `space` (a tab loses its folder and lands last in its
    /// pinned or today list there; Essentials cannot move). Returns whether the model changed.
    pub(in crate::browser_window) fn drag_drop_on_space(&mut self, item: DragItem, space: u32, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let ok = match item {
            DragItem::Tab(id) => self.model.move_tab_to_space(id, space),
            DragItem::Folder(f) => self
                .model
                .move_item(DragItem::Folder(f), DropTarget::Pinned { space, parent: None, index: usize::MAX })
                .is_ok(),
        };
        if ok {
            self.model_changed(window, cx);
        }
        ok
    }


    fn drag_forget_offsets(&self) {
        for t in self.model.tabs() {
            anim::forget(&format!("dragx:{}", item_key(DragItem::Tab(t.id))));
            anim::forget(&format!("dragy:{}", item_key(DragItem::Tab(t.id))));
        }
        for fo in self.model.folders() {
            anim::forget(&format!("dragx:{}", item_key(DragItem::Folder(fo.id))));
            anim::forget(&format!("dragy:{}", item_key(DragItem::Folder(fo.id))));
        }
        for k in ["drag:new", "drag:sep", "drag:clear", "drag:gx", "drag:gy"] {
            anim::forget(k);
        }
    }

    // ---- target --------------------------------------------------------------------------------

    /// The drop target for the pointer, from the natural layout of the other items.
    fn drop_for(&self, d: &Drag) -> Option<Drop> {
        let p = (f(d.pos.x), f(d.pos.y));
        if let Some((s, _)) = self.drag.space_zones.borrow().iter().find(|(_, b)| b.contains(&d.pos)) {
            return Some(Drop { kind: DropKind::Space(*s), slot: 0, group: d.group, into: None, depth: 0 });
        }
        match d.mode {
            Mode::Side => self.drop_side(d, p),
            Mode::Rail | Mode::Strip => self.drop_flat(d, p),
        }
    }

    fn drop_flat(&self, d: &Drag, p: (f32, f32)) -> Option<Drop> {
        let DragItem::Tab(src) = d.item else { return None };
        let (px_, py_) = p;
        let vis = self.visible_tabs();
        let others: Vec<(TabId, Group)> = vis.iter().copied().filter(|(id, _)| *id != src).collect();
        let src_nat = vis.iter().position(|(id, _)| *id == src).unwrap_or(0);
        let slot = match d.mode {
            Mode::Rail => {
                let region = self.drag.geo.region.get()?;
                let lb = self.list_scroll.bounds();
                if px_ < f(region.left()) || px_ > f(region.right()) || py_ < f(lb.top()) - 8.0 || py_ > f(region.bottom()) {
                    return None;
                }
                let centers: Vec<f32> = (0..others.len())
                    .map(|k| {
                        let nat = if k >= src_nat { k + 1 } else { k };
                        let r = self.rail_rect(nat);
                        f(r.origin.y) + f(r.size.height) / 2.0
                    })
                    .collect();
                slot_by_centers(&centers, py_)
            }
            Mode::Strip => {
                let b = self.tab_scroll.bounds();
                if px_ < f(b.left()) - 6.0 || px_ > f(b.right()) + 6.0 || py_ < f(b.top()) - self.drag.metrics.strip_slack || py_ > f(b.bottom()) + 14.0 {
                    return None;
                }
                let o = self.tab_scroll.offset();
                let centers: Vec<f32> = self
                    .drag
                    .strip_items
                    .iter()
                    .filter(|i| i.0 != src)
                    .map(|i| f(b.origin.x) + f(o.x) + i.1 + i.2 / 2.0)
                    .collect();
                slot_by_centers(&centers, px_)
            }
            Mode::Side => return None,
        };
        let ess = others.iter().filter(|(_, g)| *g == Group::Essential).count();
        let pinned = others.iter().filter(|(_, g)| *g == Group::Pinned).count();
        // The rail only reorders; the strip moves a tab across the group boundaries.
        let group = if d.mode == Mode::Rail { d.group } else { strip_dest_group(slot, ess, pinned, d.group) };
        let (lo, hi) = group_slots(&others, group);
        let slot = slot.clamp(lo, hi);
        let space = self.model.active_space();
        let local = slot - lo;
        let target = match group {
            Group::Essential => DropTarget::Essentials { index: local },
            Group::Today => DropTarget::Today { space, index: local },
            Group::Pinned => {
                let pinned_ids: Vec<TabId> = others.iter().filter(|(_, g)| *g == Group::Pinned).map(|(t, _)| *t).collect();
                match pinned_ids.get(local) {
                    Some(next) => {
                        let tree = self.model.pinned_tree(space);
                        match find_pos(&tree, None, DragItem::Tab(*next), d.item) {
                            Some((parent, index)) => DropTarget::Pinned { space, parent, index },
                            None => DropTarget::Pinned { space, parent: None, index: usize::MAX },
                        }
                    }
                    None => DropTarget::Pinned { space, parent: None, index: usize::MAX },
                }
            }
        };
        Some(Drop { kind: DropKind::Model(target), slot, group, into: None, depth: 0 })
    }

    fn folder_height(&self, id: FolderId) -> usize {
        1 + self
            .model
            .folders()
            .iter()
            .filter(|f| f.parent == Some(id))
            .map(|f| self.folder_height(f.id))
            .max()
            .unwrap_or(0)
    }

    /// A dragged folder fits under `parent` (nesting limit); tabs always fit.
    fn fits_under(&self, item: DragItem, parent: Option<FolderId>) -> bool {
        match item {
            DragItem::Tab(_) => true,
            DragItem::Folder(f) => {
                let base = parent.map_or(0, |p| self.model.folder_depth(p));
                base + self.folder_height(f) <= MAX_FOLDER_DEPTH
            }
        }
    }

    /// `row` is inside the dragged folder (it travels with it).
    fn row_inside(&self, row: &SideRow, src: DragItem) -> bool {
        let DragItem::Folder(s) = src else { return false };
        let mut cur = row.parent;
        let mut guard = 0;
        while let Some(c) = cur {
            if c == s {
                return true;
            }
            guard += 1;
            if guard > 16 {
                break;
            }
            cur = self.model.folder(c).and_then(|f| f.parent);
        }
        false
    }

    fn drop_side(&self, d: &Drag, p: (f32, f32)) -> Option<Drop> {
        let (px_, py_) = p;
        let region = self.drag.geo.region.get()?;
        let grid = self.drag.geo.grid.get();
        let top = grid.map_or(f(region.top()), |g| f(g.top()));
        if px_ < f(region.left()) || px_ > f(region.right()) || py_ < top || py_ > f(region.bottom()) {
            return None;
        }
        let list_top = f(region.top());
        let into_grid = grid.is_some_and(|g| py_ < (f(g.bottom()) + list_top) / 2.0);
        if into_grid {
            // Essentials take tabs only.
            let DragItem::Tab(src) = d.item else { return None };
            let ess = self.model.essentials();
            let others: Vec<TabId> = ess.iter().copied().filter(|t| *t != src).collect();
            let src_i = ess.iter().position(|t| *t == src);
            let cells: Vec<(f32, f32, f32, f32)> = (0..others.len())
                .filter_map(|k| {
                    let nat = if src_i.is_some_and(|i| k >= i) { k + 1 } else { k };
                    self.side_cell_rect(nat).map(|r| (f(r.origin.x), f(r.origin.y), f(r.size.width), f(r.size.height)))
                })
                .collect();
            let slot = if grid.is_some() { slot_in_grid(&cells, (px_, py_)) } else { 0 };
            let slot = slot.min(others.len());
            return Some(Drop {
                kind: DropKind::Model(DropTarget::Essentials { index: slot }),
                slot,
                group: Group::Essential,
                into: None,
                depth: 0,
            });
        }
        self.drop_list(d, py_)
    }

    /// Drop in the pinned tree / today list.
    fn drop_list(&self, d: &Drag, py: f32) -> Option<Drop> {
        let space = self.model.active_space();
        let sep = self.drag.sep.get()?;
        let rects = self.drag.rects.borrow();
        let others: Vec<&SideRow> = self.drag.rows.iter().filter(|r| r.key != d.item && !self.row_inside(r, d.item)).collect();
        let n_pinned = others.iter().filter(|r| r.group == Group::Pinned).count();
        let src_is_folder = matches!(d.item, DragItem::Folder(_));
        let lb = self.list_scroll.bounds();
        let below_list = py > f(lb.bottom());
        let half = LIST_GAP / 2.0;

        // Index among siblings: rows of the same container before position `k`.
        let sibling_index = |k: usize| -> usize {
            let r = others[k];
            others[..k].iter().filter(|o| o.parent == r.parent && o.group == r.group).count()
        };
        let make = |k: usize, after: bool| -> Option<Drop> {
            let r = others[k];
            let idx = sibling_index(k) + usize::from(after);
            let target = match r.group {
                Group::Today => DropTarget::Today { space, index: idx },
                _ => {
                    if !self.fits_under(d.item, r.parent) {
                        return None;
                    }
                    DropTarget::Pinned { space, parent: r.parent, index: idx }
                }
            };
            Some(Drop { kind: DropKind::Model(target), slot: k + usize::from(after), group: r.group, into: None, depth: r.depth })
        };
        let pinned_end = || Drop {
            kind: DropKind::Model(DropTarget::Pinned { space, parent: None, index: usize::MAX }),
            slot: n_pinned,
            group: Group::Pinned,
            into: None,
            depth: 0,
        };
        let today_at = |index: usize, slot: usize| -> Drop {
            if src_is_folder {
                return pinned_end();
            }
            Drop { kind: DropKind::Model(DropTarget::Today { space, index }), slot, group: Group::Today, into: None, depth: 0 }
        };

        if !below_list {
            for (k, r) in others.iter().enumerate() {
                let Some(b) = rects.get(&r.key) else { continue };
                if py < f(b.top()) - half || py >= f(b.bottom()) + half {
                    continue;
                }
                let frac = ((py - f(b.top())) / f(b.size.height).max(1.0)).clamp(0.0, 1.0);
                return match r.key {
                    DragItem::Folder(fid) => {
                        let can_into = self.fits_under(d.item, Some(fid));
                        let open = self.model.folder(fid).is_some_and(|fo| !fo.collapsed);
                        if frac < 0.25 || (!can_into && frac < 0.5) {
                            make(k, false)
                        } else if !can_into {
                            make(k, true)
                        } else if open {
                            // First child: the gap opens right under the folder row.
                            Some(Drop {
                                kind: DropKind::Model(DropTarget::Pinned { space, parent: Some(fid), index: 0 }),
                                slot: k + 1,
                                group: Group::Pinned,
                                into: None,
                                depth: r.depth + 1,
                            })
                        } else if frac > 0.75 {
                            make(k, true)
                        } else {
                            Some(Drop {
                                kind: DropKind::Model(DropTarget::Pinned { space, parent: Some(fid), index: usize::MAX }),
                                slot: k,
                                group: Group::Pinned,
                                into: Some(fid),
                                depth: r.depth + 1,
                            })
                        }
                    }
                    DragItem::Tab(_) => make(k, frac >= 0.5),
                };
            }
        }
        // Not on a row: padding, separator, or below the list.
        if !below_list && py < f(sep.top()) {
            let first = others.iter().position(|r| r.group == Group::Pinned);
            let first_top = first.and_then(|k| rects.get(&others[k].key)).map(|b| f(b.top()));
            return match (first, first_top) {
                (Some(k), Some(t)) if py < t => make(k, false),
                _ => Some(pinned_end()),
            };
        }
        if !below_list && py <= f(sep.bottom()) {
            let upper = py < f(sep.top()) + f(sep.size.height) / 2.0;
            return Some(if upper { pinned_end() } else { today_at(0, n_pinned) });
        }
        let n_today = others.iter().filter(|r| r.group == Group::Today).count();
        Some(today_at(n_today, others.len()))
    }

    fn drag_retarget(&mut self) {
        let Some(d) = &self.drag.active else { return };
        let t = self.drop_for(d);
        if let Some(d) = &mut self.drag.active {
            d.target = t;
        }
    }

    // ---- per-frame ----------------------------------------------------------------------------

    /// Start of render: auto-scroll, target refresh, preview and drop-zone state.
    pub(in crate::browser_window) fn drag_frame(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dragging_into_empty = self.drag.active.as_ref().is_some_and(|d| {
            d.mode == Mode::Side && d.group != Group::Essential && matches!(d.item, DragItem::Tab(_))
        });
        self.drag.zone_open = dragging_into_empty && self.model.essentials().is_empty();
        if self.drag.active.is_none() {
            // A finished drop settles; a cancelled one lets the displaced rows travel home.
            let mut done = false;
            if let Some(s) = &mut self.drag.settle {
                s.frames += 1;
                let (_, fin) = s.p.sample(motion::now());
                if !fin {
                    motion::keep_animating(window);
                }
                done = fin;
            }
            if done {
                self.drag.settle = None;
                self.drag_forget_offsets();
            }
            if self.drag.settle.is_none() {
                self.drag.preview = Preview::default();
            } else if self.drag.preview.gap.is_some() || !self.drag.preview.offs.is_empty() {
                // Cancelled: every offset targets zero.
                for v in self.drag.preview.offs.values_mut() {
                    *v = (0.0, 0.0);
                }
                self.drag.preview.new_tab_dy = 0.0;
                self.drag.preview.sep_dy = 0.0;
                self.drag.preview.clear_dy = 0.0;
                self.drag.preview.sep_hidden = false;
                self.drag.preview.gap = None;
                self.drag.preview.into = None;
            }
        } else {
            self.drag_autoscroll(window);
            self.drag_retarget();
            if let Some(d) = &self.drag.active {
                self.drag.preview = match (d.target, d.mode) {
                    (Some(t), _) if matches!(t.kind, DropKind::Space(_)) => Preview::default(),
                    (Some(t), Mode::Side) => self.preview_side(d, t),
                    (Some(t), Mode::Rail) => self.preview_rail(d, t),
                    (Some(t), Mode::Strip) => self.preview_strip(d, t),
                    (None, _) => Preview::default(),
                };
            }
        }
        // Geometry is measured again in this frame's prepaint.
        self.drag.rects.borrow_mut().clear();
        self.drag.space_zones.borrow_mut().clear();
        self.drag.sep.set(None);
        let _ = cx;
    }

    fn drag_autoscroll(&mut self, window: &mut Window) {
        let Some(d) = &mut self.drag.active else { return };
        let (handle, vertical) = match d.mode {
            Mode::Side | Mode::Rail => (&self.list_scroll, true),
            Mode::Strip => (&self.tab_scroll, false),
        };
        let b = handle.bounds();
        if f(b.size.width) <= 0.0 || f(b.size.height) <= 0.0 {
            return;
        }
        let (pos, lo, hi, cross, clo, chi) = if vertical {
            (f(d.pos.y), f(b.top()), f(b.bottom()), f(d.pos.x), f(b.left()) - 60.0, f(b.right()) + 60.0)
        } else {
            (f(d.pos.x), f(b.left()), f(b.right()), f(d.pos.y), f(b.top()) - 40.0, f(b.bottom()) + 40.0)
        };
        let now = Instant::now();
        let dt = now.saturating_duration_since(d.last_scroll).as_secs_f32().min(0.05);
        d.last_scroll = now;
        if cross < clo || cross > chi {
            return;
        }
        let v = if pos < lo + EDGE {
            -((lo + EDGE - pos) / EDGE).clamp(0.0, 1.0)
        } else if pos > hi - EDGE {
            ((pos - (hi - EDGE)) / EDGE).clamp(0.0, 1.0)
        } else {
            0.0
        };
        if v == 0.0 {
            return;
        }
        let step = v * v.abs() * 720.0 * dt + v * 120.0 * dt;
        let max = handle.max_offset();
        let o = handle.offset();
        let new = if vertical {
            gpui::point(o.x, px((f(o.y) - step).clamp(-f(max.height), 0.0)))
        } else {
            gpui::point(px((f(o.x) - step).clamp(-f(max.width), 0.0)), o.y)
        };
        if new != o {
            handle.set_offset(new);
        }
        window.request_animation_frame();
    }

    // ---- previews ------------------------------------------------------------------------------

    fn preview_side(&self, d: &Drag, t: Drop) -> Preview {
        let cw = self.drag.cell_w;
        let m = self.drag.metrics;
        let mut pv = Preview::default();
        let ess = self.model.essentials();
        let src_tab = if let DragItem::Tab(id) = d.item { Some(id) } else { None };

        // Essentials grid.
        let grid_others: Vec<TabId> = ess.iter().copied().filter(|i| Some(*i) != src_tab).collect();
        let gk = (t.group == Group::Essential).then_some(t.slot);
        let prev_idx = |k: usize, gap: Option<usize>| match gap {
            Some(g) if k >= g => k + 1,
            _ => k,
        };
        let grid_prev_len = grid_others.len() + usize::from(gk.is_some());
        let grid_dy = if self.drag.zone_open { 0.0 } else { m.region_h(grid_prev_len) - m.region_h(ess.len()) };
        for (k, id) in grid_others.iter().enumerate() {
            let nat = ess.iter().position(|x| x == id).unwrap_or(k);
            let prev = prev_idx(k, gk);
            let dx = ((prev % m.cols) as f32 - (nat % m.cols) as f32) * (cw + m.grid_gap);
            let dy = ((prev / m.cols) as f32 - (nat / m.cols) as f32) * (m.cell_h + m.grid_gap);
            pv.offs.insert(DragItem::Tab(*id), (dx, dy));
        }
        if !self.drag.zone_open && !ess.is_empty() && grid_prev_len > 0 {
            pv.sep_dy = (m.grid_rows(grid_prev_len) as f32 - m.grid_rows(ess.len()) as f32) * (m.cell_h + m.grid_gap);
        }
        pv.sep_hidden = !self.drag.zone_open && !ess.is_empty() && grid_prev_len == 0;

        // The list: rows after the hole move up, rows after the gap move down.
        let all = &self.drag.rows;
        let keep: Vec<(usize, &SideRow)> =
            all.iter().enumerate().filter(|(_, r)| r.key != d.item && !self.row_inside(r, d.item)).collect();
        let gap_in_list = t.group != Group::Essential && t.into.is_none();
        let slot = t.slot;
        for (k, (nat, r)) in keep.iter().enumerate() {
            let new = k + usize::from(gap_in_list && k >= slot);
            pv.offs.insert(r.key, (0.0, (new as f32 - *nat as f32) * m.pitch + grid_dy));
        }
        let n_new = keep.len() + usize::from(gap_in_list);
        pv.new_tab_dy = (n_new as f32 - all.len() as f32) * m.pitch + grid_dy;
        let pin_nat = all.iter().filter(|r| r.group == Group::Pinned).count();
        let pin_others = keep.iter().filter(|(_, r)| r.group == Group::Pinned).count();
        let pin_new = pin_others + usize::from(gap_in_list && t.group == Group::Pinned);
        pv.clear_dy = (pin_new as f32 - pin_nat as f32) * m.pitch + grid_dy;

        let (lx, ly) = self.list_origin();
        let row_x = lx + m.row_pad_x;
        let row_w = self.drag.row_w;
        pv.gap = match t.group {
            Group::Essential => self.side_cell_rect(t.slot),
            _ if gap_in_list => {
                let y0 = ly + m.list_top;
                let y = if t.group == Group::Pinned {
                    y0 + slot as f32 * m.pitch
                } else {
                    y0 + pin_others as f32 * m.pitch + m.sep_h + (slot - pin_others.min(slot)) as f32 * m.pitch
                };
                let ind = t.depth as f32 * m.indent;
                Some(rect(row_x + ind, y + grid_dy, row_w - ind, m.row_h))
            }
            _ => None,
        };
        if let Some(fid) = t.into
            && let Some(b) = self.drag.rects.borrow().get(&DragItem::Folder(fid))
        {
            let dy = pv.offs.get(&DragItem::Folder(fid)).map_or(0.0, |o| o.1);
            pv.into = Some(rect(f(b.origin.x), f(b.origin.y) + dy, f(b.size.width), f(b.size.height)));
        }
        pv
    }

    fn preview_rail(&self, d: &Drag, t: Drop) -> Preview {
        let DragItem::Tab(src) = d.item else { return Preview::default() };
        let ids: Vec<TabId> = self.visible_tabs().iter().map(|(x, _)| *x).collect();
        let mut pv = Preview::default();
        let mut k = 0;
        for (nat, id) in ids.iter().enumerate() {
            if *id == src {
                continue;
            }
            let prev = if k >= t.slot { k + 1 } else { k };
            pv.offs.insert(DragItem::Tab(*id), (0.0, (prev as f32 - nat as f32) * self.drag.metrics.rail_pitch));
            k += 1;
        }
        pv.gap = Some(self.rail_rect(t.slot));
        pv
    }

    fn preview_strip(&self, d: &Drag, t: Drop) -> Preview {
        let DragItem::Tab(src) = d.item else { return Preview::default() };
        let gap_w = if t.group != Group::Today { self.drag.metrics.strip_pin_w } else { self.last_tab_w.max(TAB_MIN_W) };
        let (offs, gap_left) = strip_layout(&self.drag.strip_items, src, t.slot, gap_w);
        let b = self.tab_scroll.bounds();
        let o = self.tab_scroll.offset();
        Preview {
            offs: offs.into_iter().map(|(k, v)| (DragItem::Tab(k), (v, 0.0))).collect(),
            gap: Some(rect(f(b.origin.x) + f(o.x) + gap_left, f(b.origin.y), gap_w, self.drag.metrics.strip_h)),
            ..Default::default()
        }
    }

    // ---- rendering helpers ---------------------------------------------------------------------

    pub(in crate::browser_window) fn drag_active(&self) -> bool {
        self.drag.active.is_some()
    }

    pub(in crate::browser_window) fn drag_settling(&self) -> bool {
        self.drag.settle.is_some()
    }

    pub(in crate::browser_window) fn drag_hidden(&self, item: DragItem) -> bool {
        self.drag.active.as_ref().is_some_and(|d| d.item == item) || self.drag.settle.as_ref().is_some_and(|s| s.item == item)
    }

    /// Animated displacement of an item during a drag (springs; zero when nothing is dragged).
    pub(in crate::browser_window) fn drag_offset(&self, item: DragItem) -> (f32, f32) {
        if self.drag.active.is_none() && self.drag.settle.is_none() {
            return (0.0, 0.0);
        }
        let (tx, ty) = self.drag.preview.offs.get(&item).copied().unwrap_or((0.0, 0.0));
        let k = item_key(item);
        (anim::reorder(&format!("dragx:{k}"), tx, tx), anim::reorder(&format!("dragy:{k}"), ty, ty))
    }

    /// Displacement of the "New tab" row.
    pub(in crate::browser_window) fn drag_offset_new_tab(&self) -> f32 {
        if self.drag.active.is_none() && self.drag.settle.is_none() {
            return 0.0;
        }
        anim::reorder("drag:new", self.drag.preview.new_tab_dy, self.drag.preview.new_tab_dy)
    }

    /// Displacement of the Clear separator.
    pub(in crate::browser_window) fn drag_offset_clear(&self) -> f32 {
        if self.drag.active.is_none() && self.drag.settle.is_none() {
            return 0.0;
        }
        anim::reorder("drag:clear", self.drag.preview.clear_dy, self.drag.preview.clear_dy)
    }

    /// Displacement of the separator under Essentials.
    pub(in crate::browser_window) fn drag_offset_sep(&self) -> (f32, bool) {
        if self.drag.active.is_none() && self.drag.settle.is_none() {
            return (0.0, false);
        }
        (anim::reorder("drag:sep", self.drag.preview.sep_dy, self.drag.preview.sep_dy), self.drag.preview.sep_hidden)
    }

    /// Positions an element in the drag preview: displaced, and invisible while it is the
    /// dragged item (its ghost or the settle animation stands in).
    pub(in crate::browser_window) fn drag_decorate(&self, el: Stateful<Div>, item: DragItem) -> Stateful<Div> {
        if self.drag.active.is_none() && self.drag.settle.is_none() {
            return el;
        }
        let (dx, dy) = self.drag_offset(item);
        let hidden = self.drag_hidden(item);
        el.relative().top(px(dy)).left(px(dx)).when(hidden, |d| d.opacity(0.0))
    }

    /// The rectangle the ghost occupies (pointer follows the grab point; one axis is locked
    /// where the list only scrolls that way).
    fn ghost_rect(&self, d: &Drag, window: &Window) -> Bounds<Pixels> {
        let (w, h) = (f(d.size.width), f(d.size.height));
        let (mut x, mut y) = (f(d.pos.x) - f(d.grab.x), f(d.pos.y) - f(d.grab.y));
        if let Some(home) = self.item_rect(d.mode, d.item) {
            match d.mode {
                Mode::Strip => y = f(home.origin.y),
                Mode::Rail => x = f(home.origin.x),
                Mode::Side if d.group != Group::Essential && !matches!(d.target.map(|t| t.depth), Some(n) if n > 0) => {
                    x = f(home.origin.x)
                }
                Mode::Side => {}
            }
        }
        let vp = window.viewport_size();
        x = x.clamp(0.0, (f(vp.width) - w).max(0.0));
        y = y.clamp(0.0, (f(vp.height) - h).max(0.0));
        rect(x, y, w, h)
    }

    /// Where the floating copy of the dragged item is (also the settle animation after a drop).
    pub(in crate::browser_window) fn ghost_view(&self, window: &Window) -> Option<GhostView> {
        let (item, rect, mode, cell) = if let Some(d) = &self.drag.active {
            let mut r = self.ghost_rect(d, window);
            let mut as_cell = d.group == Group::Essential;
            // Between Essentials and the list the ghost takes the shape of its destination,
            // centred on the pointer.
            if let (Mode::Side, Some(t)) = (d.mode, d.target)
                && (t.group == Group::Essential) != as_cell
                && matches!(t.kind, DropKind::Model(_))
            {
                as_cell = t.group == Group::Essential;
                let (w, h) = if as_cell { (self.drag.cell_w, self.drag.metrics.cell_h) } else { (self.drag.row_w, self.drag.metrics.row_h) };
                let vp = window.viewport_size();
                let x = (f(d.pos.x) - w / 2.0).clamp(0.0, (f(vp.width) - w).max(0.0));
                let y = (f(d.pos.y) - h / 2.0).clamp(0.0, (f(vp.height) - h).max(0.0));
                r = rect(x, y, w, h);
            }
            (d.item, r, d.mode, as_cell || d.mode == Mode::Rail)
        } else if let Some(s) = &self.drag.settle {
            let mut p = s.p;
            let (t, _) = p.sample(motion::now());
            let mode = self.drag.mode_now.unwrap_or(Mode::Side);
            let to = if s.frames > 1 { self.item_rect(mode, s.item).unwrap_or(s.fallback) } else { s.fallback };
            let l = |a: f32, b: f32| a + (b - a) * t;
            let r = rect(
                l(f(s.from.origin.x), f(to.origin.x)),
                l(f(s.from.origin.y), f(to.origin.y)),
                l(f(s.from.size.width), f(to.size.width)),
                l(f(s.from.size.height), f(to.size.height)),
            );
            let cell = match s.item {
                DragItem::Tab(id) => self.tab_group(id) == Group::Essential || mode == Mode::Rail,
                DragItem::Folder(_) => false,
            };
            (s.item, r, mode, cell)
        } else {
            return None;
        };
        Some(GhostView { item, rect, mode, cell })
    }

    /// The floating copy of the dragged item (also the settle animation after a drop).
    pub(in crate::browser_window) fn drag_ghost(&self, window: &Window, c: &Colors, cx: &App) -> Option<AnyElement> {
        let g = self.ghost_view(window)?;
        if crate::browser_window::shell::enabled() {
            return self.shell_drag_ghost(&g, cx);
        }
        let GhostView { item, rect: r, mode, cell } = g;
        let strip = mode == Mode::Strip;
        let (icon, title): (AnyElement, SharedString) = match item {
            DragItem::Tab(id) => {
                let tab = self.model.tab(id)?;
                (self.tab_icon(tab, false, c), tab_title(tab))
            }
            DragItem::Folder(fid) => {
                let fo = self.model.folder(fid)?;
                let tint = sidebar::parse_color(&fo.color);
                let name = if tint.is_some() { "folder-fill" } else { "folder" };
                (crate::assets::icon(name, 16.0, tint.unwrap_or(c.text2)).into_any_element(), SharedString::from(fo.name.clone()))
            }
        };
        let cell = cell && !matches!(item, DragItem::Folder(_));
        let shown = fit_text(cx, &title, FontWeight::MEDIUM, c.size, f(r.size.width) - 16.0 - 10.0 - 10.0 - 8.0);
        let body = div()
            .absolute()
            .left(r.origin.x)
            .top(r.origin.y)
            .w(r.size.width)
            .h(r.size.height)
            .flex()
            .items_center()
            .when(cell, |d| d.justify_center())
            .when(!cell, |d| d.gap(px(10.)).pl(px(10.)).pr(px(6.)))
            .when(strip, |d| d.rounded_t(px(TAB_RADIUS)).bg(c.toolbar).border_b_0())
            .when(!strip, |d| d.rounded(px(ROW_RADIUS)).bg(c.elevated))
            .border_1()
            .border_color(c.st.border_strong)
            .text_size(px(c.size))
            .text_color(c.text)
            .child(icon)
            .when(!cell, |d| d.child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().child(shown)));
        Some(body.into_any_element())
    }

    /// The drop indicator's geometry (unanimated): the slot the dragged item takes, or the folder
    /// that receives it, and the surface it is clipped to.
    pub(in crate::browser_window) fn gap_view(&self) -> Option<GapView> {
        let d = self.drag.active.as_ref()?;
        let t = d.target?;
        let clip = match d.mode {
            Mode::Side => {
                let region = self.drag.geo.region.get()?;
                let top = self.drag.geo.grid.get().map_or(f(region.top()), |g| f(g.top()));
                rect(f(region.left()), top, f(region.size.width), (f(region.bottom()) - top).max(0.0))
            }
            Mode::Rail => {
                let region = self.drag.geo.region.get()?;
                let lb = self.list_scroll.bounds();
                rect(f(region.left()), f(lb.top()), f(region.size.width), (f(region.bottom()) - f(lb.top())).max(0.0))
            }
            Mode::Strip => self.tab_scroll.bounds(),
        };
        if let Some(b) = self.drag.preview.into.filter(|_| t.into.is_some()) {
            return Some(GapView { clip, mark: b, into: true });
        }
        Some(GapView { clip, mark: self.drag.preview.gap?, into: false })
    }

    /// Target displacement of an item in the drag preview, or `None` when it has none (nothing is
    /// dragged, or the drop already changed the layout). Unanimated: the caller animates.
    pub(in crate::browser_window) fn drag_preview_offset(&self, item: DragItem) -> Option<(f32, f32)> {
        if self.drag.active.is_some() {
            return Some(self.drag.preview.offs.get(&item).copied().unwrap_or((0.0, 0.0)));
        }
        if self.drag.settle.is_some() {
            return self.drag.preview.offs.get(&item).copied();
        }
        None
    }

    /// Target displacement of the divider under Essentials: (dy, hidden), and of the divider
    /// between the pinned tree and today.
    pub(in crate::browser_window) fn drag_preview_dividers(&self) -> Option<(f32, bool, f32)> {
        (self.drag.active.is_some() || self.drag.settle.is_some())
            .then_some((self.drag.preview.sep_dy, self.drag.preview.sep_hidden, self.drag.preview.clear_dy))
    }

    /// The drop indicator: the slot the dragged item takes (or the folder that receives it),
    /// clipped to the surface it lives on.
    pub(in crate::browser_window) fn drag_indicator(&self, c: &Colors) -> Option<AnyElement> {
        if crate::browser_window::shell::enabled() {
            let g = self.gap_view()?;
            return self.shell_drag_indicator(&g);
        }
        let d = self.drag.active.as_ref()?;
        let t = d.target?;
        let clip = match d.mode {
            Mode::Side => {
                let region = self.drag.geo.region.get()?;
                let top = self.drag.geo.grid.get().map_or(f(region.top()), |g| f(g.top()));
                rect(f(region.left()), top, f(region.size.width), (f(region.bottom()) - top).max(0.0))
            }
            Mode::Rail => {
                let region = self.drag.geo.region.get()?;
                let lb = self.list_scroll.bounds();
                rect(f(region.left()), f(lb.top()), f(region.size.width), (f(region.bottom()) - f(lb.top())).max(0.0))
            }
            Mode::Strip => self.tab_scroll.bounds(),
        };
        let radius = if d.mode == Mode::Strip { TAB_RADIUS } else { ROW_RADIUS };
        let paint = |x: f32, y: f32, w: f32, h: f32, strong: bool| {
            div()
                .absolute()
                .left(px(x - f(clip.origin.x)))
                .top(px(y - f(clip.origin.y)))
                .w(px(w))
                .h(px(h))
                .rounded(px(radius))
                .bg(c.accent.opacity(if strong { 0.16 } else { 0.10 }))
                .border_1()
                .border_color(c.accent.opacity(if strong { 0.75 } else { 0.55 }))
        };
        let el = if let Some(b) = self.drag.preview.into.filter(|_| t.into.is_some()) {
            // The folder row itself lights up.
            paint(f(b.origin.x), f(b.origin.y), f(b.size.width), f(b.size.height), true)
        } else {
            let gap = self.drag.preview.gap?;
            // Slides between slots; the first frame appears in place.
            let x = anim::reorder("drag:gx", f(gap.origin.x), f(gap.origin.x));
            let y = anim::reorder("drag:gy", f(gap.origin.y), f(gap.origin.y));
            paint(x, y, f(gap.size.width), f(gap.size.height), false)
        };
        // Clip with a mask element so the indicator never paints outside its surface.
        Some(
            div()
                .absolute()
                .left(clip.origin.x)
                .top(clip.origin.y)
                .w(clip.size.width)
                .h(clip.size.height)
                .overflow_hidden()
                .child(el)
                .into_any_element(),
        )
    }

    /// Transparent full-window layer while dragging: nothing underneath reacts to the pointer.
    pub(in crate::browser_window) fn drag_shield(&self) -> Option<AnyElement> {
        self.drag.active.as_ref()?;
        Some(div().id("drag-shield").absolute().top_0().left_0().size_full().occlude().cursor_move().into_any_element())
    }
}

/// Stable key of an item for animation names.
fn item_key(item: DragItem) -> String {
    match item {
        DragItem::Tab(t) => format!("t{}", t.0),
        DragItem::Folder(f) => format!("f{}", f.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slot_counts_centres_before_pointer() {
        let c = [10.0, 50.0, 90.0];
        assert_eq!(slot_by_centers(&c, 0.0), 0);
        assert_eq!(slot_by_centers(&c, 60.0), 2);
        assert_eq!(slot_by_centers(&c, 500.0), 3);
        assert_eq!(slot_by_centers(&[], 5.0), 0);
    }

    #[test]
    fn grid_slot_uses_reading_order() {
        // Two rows of three 40x40 cells with 6 gaps.
        let cells: Vec<(f32, f32, f32, f32)> =
            (0..5).map(|i| (8.0 + (i % 3) as f32 * 46.0, 4.0 + (i / 3) as f32 * 46.0, 40.0, 40.0)).collect();
        assert_eq!(slot_in_grid(&cells, (0.0, 0.0)), 0);
        // Right half of the first cell: after it.
        assert_eq!(slot_in_grid(&cells, (40.0, 20.0)), 1);
        // End of the first row.
        assert_eq!(slot_in_grid(&cells, (200.0, 20.0)), 3);
        // Second row, before its first cell's centre.
        assert_eq!(slot_in_grid(&cells, (10.0, 60.0)), 3);
        // Below everything.
        assert_eq!(slot_in_grid(&cells, (10.0, 400.0)), 5);
    }

    #[test]
    fn region_heights() {
        assert_eq!(Metrics::default().region_h(0), 0.0);
        assert_eq!(Metrics::default().region_h(1), ZONE_H);
        assert_eq!(Metrics::default().region_h(3), ZONE_H);
        assert_eq!(Metrics::default().region_h(4), ZONE_H + CELL_H + GRID_GAP);
    }

    #[test]
    fn strip_layout_opens_a_gap() {
        let a = TabId(1);
        let b = TabId(2);
        let c = TabId(3);
        let items = [(a, 10.0, 100.0), (b, 110.0, 100.0), (c, 210.0, 100.0)];
        // Drag `a` to the end: b and c move left by its width, the gap sits after c.
        let (offs, gap) = strip_layout(&items, a, 2, 100.0);
        assert_eq!(offs[&b], -100.0);
        assert_eq!(offs[&c], -100.0);
        assert_eq!(gap, 210.0);
        // Drag `c` to the front: a and b move right.
        let (offs, gap) = strip_layout(&items, c, 0, 100.0);
        assert_eq!(gap, 10.0);
        assert_eq!(offs[&a], 100.0);
        assert_eq!(offs[&b], 100.0);
        // Dropped where it was: nothing moves.
        let (offs, _) = strip_layout(&items, b, 1, 100.0);
        assert_eq!(offs[&a], 0.0);
        assert_eq!(offs[&c], 0.0);
    }

    #[test]
    fn strip_group_rule() {
        use Group::*;
        // 2 Essentials, 3 pinned, rest today.
        assert_eq!(strip_dest_group(0, 2, 3, Today), Essential);
        assert_eq!(strip_dest_group(1, 2, 3, Pinned), Essential);
        assert_eq!(strip_dest_group(3, 2, 3, Today), Pinned);
        // Boundary slots keep the source group when it touches them.
        assert_eq!(strip_dest_group(2, 2, 3, Essential), Essential);
        assert_eq!(strip_dest_group(2, 2, 3, Pinned), Pinned);
        assert_eq!(strip_dest_group(2, 2, 3, Today), Pinned);
        assert_eq!(strip_dest_group(5, 2, 3, Pinned), Pinned);
        assert_eq!(strip_dest_group(5, 2, 3, Today), Today);
        assert_eq!(strip_dest_group(5, 2, 3, Essential), Pinned);
        assert_eq!(strip_dest_group(9, 2, 3, Pinned), Today);
        // Empty groups: a slot at 0 with nothing pinned or essential is today.
        assert_eq!(strip_dest_group(0, 0, 0, Today), Today);
    }

    #[test]
    fn group_slot_ranges() {
        use Group::*;
        let o = [(TabId(1), Essential), (TabId(2), Pinned), (TabId(3), Pinned), (TabId(4), Today)];
        assert_eq!(group_slots(&o, Essential), (0, 1));
        assert_eq!(group_slots(&o, Pinned), (1, 3));
        assert_eq!(group_slots(&o, Today), (3, 4));
    }

    #[test]
    fn tree_position_skips_the_dragged_item() {
        use PinnedNode::*;
        let (a, b, c, d) = (TabId(1), TabId(2), TabId(3), TabId(4));
        let f = FolderId(9);
        let tree = vec![Tab(a), Folder(f, vec![Tab(b), Tab(c)]), Tab(d)];
        // Plain positions.
        assert_eq!(find_pos(&tree, None, DragItem::Tab(d), DragItem::Tab(TabId(99))), Some((None, 2)));
        assert_eq!(find_pos(&tree, None, DragItem::Tab(c), DragItem::Tab(TabId(99))), Some((Some(f), 1)));
        // With `a` being dragged, the folder is first and `d` second.
        assert_eq!(find_pos(&tree, None, DragItem::Folder(f), DragItem::Tab(a)), Some((None, 0)));
        assert_eq!(find_pos(&tree, None, DragItem::Tab(d), DragItem::Tab(a)), Some((None, 1)));
        // Dragging b inside the folder: c becomes the first child.
        assert_eq!(find_pos(&tree, None, DragItem::Tab(c), DragItem::Tab(b)), Some((Some(f), 0)));
        assert_eq!(find_pos(&tree, None, DragItem::Tab(TabId(77)), DragItem::Tab(a)), None);
    }

    #[test]
    fn compact_toggle_remembers_the_last_mode() {
        assert_eq!(toggled(AutoHide::Sidebar), AutoHide::Off);
        assert_eq!(toggled(AutoHide::Off), AutoHide::Sidebar);
        assert_eq!(toggled(AutoHide::All), AutoHide::Off);
        assert_eq!(toggled(AutoHide::Off), AutoHide::All);
    }
}
