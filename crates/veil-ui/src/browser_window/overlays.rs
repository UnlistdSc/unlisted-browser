//! Overlay stack and focus model wired into the window (Renaissance Phase 3, docs/renaissance/
//! STATUS.md R1-R3, R5-R7).
//!
//! One `OverlayStack` and one `FocusModel` per `BrowserWindow` own every transient surface (page
//! context menu, tab/main/address/history menus, site panel, downloads popover, spaces popover,
//! command palette, modal dialogs). The old per-surface fields (`popup`, `site_panel`,
//! `downloads_open`, `palette`, `modal`, the spaces pop) are only the surfaces' *payload*; whether
//! a surface is open, closing or gone is decided here, and everything derived from it comes out
//! of `sync_overlay_state`:
//!
//! - page input is disabled while any live entry exists (so a press outside lands on the UI and
//!   dismisses; no hole is cut into the page, which keeps rounded corners and scrims intact),
//! - tooltips are suppressed while any entry exists,
//! - Escape closes the top-most live entry (`overlay_escape`),
//! - presses outside the top surfaces dismiss them and are consumed (`overlay_pointer_down`),
//! - closing entries stay in the stack for the exit animation but are neither hit-testable nor
//!   occluders nor focus owners; the animation end (`finished_if`) removes them.
//!
//! Focus side effects (`window.focus`, engine focus / blur, Win32 focus) run from event handlers
//! or `cx.defer_in`, never from `render`.

use std::time::Duration;

use gpui::{App, Bounds, MouseButton, MouseDownEvent, Pixels};
use veil_motion::{Category, Easing};

use super::shell::focus::{FocusDecision, Region};
use super::shell::overlay::{Closed, Geometry, Kind, OpenSpec, OverlayId, OverlayStack, PointerOutcome, Rect, Trigger};
use super::*;
use crate::motion;

/// Which payload field backs a stack entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Surface {
    /// `BrowserWindow::popup` (page context menu, main menu, tab menu, address menu, history).
    Popup,
    /// `BrowserWindow::site_panel`.
    Site,
    /// `BrowserWindow::translate_open` (the translate bubble, D-036).
    Translate,
    /// `BrowserWindow::downloads_open`.
    Downloads,
    /// The spaces popover (state in `chrome/spaces/popover.rs`).
    Spaces,
    /// `BrowserWindow::palette`.
    Palette,
    /// `BrowserWindow::modal`.
    Modal,
}

impl Surface {
    fn kind(self) -> Kind {
        match self {
            Surface::Popup => Kind::Menu { parent: None },
            Surface::Site | Surface::Translate | Surface::Downloads | Surface::Spaces => Kind::Popover,
            Surface::Palette => Kind::Palette,
            Surface::Modal => Kind::Dialog,
        }
    }
}

pub(super) type Stack = OverlayStack<Surface, Region>;

/// Controls that open (and therefore toggle) a surface.
pub(super) const TRIG_MAIN_MENU: Trigger = Trigger(1);
pub(super) const TRIG_DOWNLOADS: Trigger = Trigger(2);
pub(super) const TRIG_SITE: Trigger = Trigger(3);
pub(super) const TRIG_SPACES: Trigger = Trigger(4);
pub(super) const TRIG_PROFILE: Trigger = Trigger(5);
pub(super) const TRIG_TRANSLATE: Trigger = Trigger(6);

pub(super) fn rect_of(b: Bounds<Pixels>) -> Rect {
    Rect::new(f32::from(b.origin.x), f32::from(b.origin.y), f32::from(b.size.width), f32::from(b.size.height))
}

pub(super) fn window_rect(window: &Window) -> Rect {
    let s = window.viewport_size();
    Rect::new(0.0, 0.0, f32::from(s.width), f32::from(s.height))
}

/// A surface reports where it was drawn (prepaint canvas).
pub(super) fn report_overlay(weak: &gpui::WeakEntity<BrowserWindow>, surface: Surface, bounds: Bounds<Pixels>, cx: &mut App) {
    let rect = rect_of(bounds);
    let _ = weak.update(cx, |bw, _| bw.overlay_measured(surface, rect));
}

/// Menu in / out duration: Renaissance 140 / 110 ms, classic from the motion config; zero when
/// motion is off, capped by the config when reduced.
fn menu_duration(cx: &App, enter: bool) -> Duration {
    if super::shell::enabled() {
        // Nero: 160 ms in, 140 ms out, scaled by the Motion speed (zero when reduced).
        return if enter { crate::nero_pop::open_duration(cx) } else { crate::nero_pop::close_duration(cx) };
    }
    let cfg = motion::config(cx);
    if enter { cfg.duration(Category::Menu) } else { cfg.exit_duration(Category::Menu) }
}

pub(super) fn menu_out(cx: &App) -> Duration {
    menu_duration(cx, false)
}

/// One-shot menu animation (`None` when motion is off).
pub(super) fn menu_animation(cx: &App, enter: bool) -> Option<gpui::Animation> {
    let d = menu_duration(cx, enter);
    let easing = if enter { Easing::Enter } else { Easing::Exit };
    (!d.is_zero()).then(|| gpui::Animation::new(d).with_easing(move |t| easing.apply(t)))
}

/// Row height and container padding of menus (Renaissance: 28 / 4).
pub(super) fn menu_metrics() -> (f32, f32) {
    if super::shell::enabled() {
        (crate::nero_pop::ROW_H, crate::nero_pop::PAD)
    } else {
        (chrome::MENU_ROW, chrome::MENU_PAD)
    }
}

impl BrowserWindow {
    // ---- queries ---------------------------------------------------------------------------

    /// The live (open or opening) entry of a surface.
    pub(super) fn overlay_live(&self, surface: Surface) -> Option<OverlayId> {
        self.overlays.visible().filter(|e| e.is_live() && e.payload == surface).map(|e| e.id).last()
    }

    pub(super) fn overlay_is_open(&self, surface: Surface) -> bool {
        self.overlay_live(surface).is_some()
    }

    // ---- open / close ----------------------------------------------------------------------

    /// Open a surface: stack entry, focus ownership, displaced entries torn down. The caller sets
    /// the surface's payload field afterwards. Returns the entry id.
    pub(super) fn open_overlay(
        &mut self,
        surface: Surface,
        spec: OpenSpec<Region>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> OverlayId {
        let bounds = window_rect(window);
        if self.overlays.bounds() != bounds {
            self.overlays.reposition(bounds);
        }
        let opened = self.overlays.open(spec, surface);
        let id = opened.id;
        // The new entry owns focus first; the displaced ones then only unlink from the chain
        // (they are not the owner any more), so their focus-return never fights the new surface.
        let d = self.focus.overlay_opened(id, surface.kind().is_modal());
        self.apply_focus_decision(d, true, window, cx);
        for closed in opened.displaced {
            self.overlay_closed(closed, false, window, cx);
        }
        // Opening -> Open when the open animation is over (no timer is a source of truth: the
        // phase only informs the dump and hit rules, `opened` ignores anything but Opening).
        let d = menu_duration(cx, true);
        if d.is_zero() {
            self.overlays.opened(id);
        } else {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(d).await;
                let _ = this.update(cx, |this, _| {
                    this.overlays.opened(id);
                });
            })
            .detach();
        }
        self.sync_overlay_state(cx);
        id
    }

    /// Close the live entry of `surface`. `restore_focus`: give focus back to where it was.
    pub(super) fn close_surface(&mut self, surface: Surface, restore_focus: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(id) = self.overlay_live(surface) else { return false };
        let Some(closed) = self.overlays.close(id) else { return false };
        self.overlay_closed(closed, restore_focus, window, cx);
        true
    }

    /// Everything that follows an entry (and its submenus) leaving the live set.
    fn overlay_closed(&mut self, closed: Closed<Region>, restore_focus: bool, window: &mut Window, cx: &mut Context<Self>) {
        for id in closed.ids() {
            let Some(surface) = self.overlays.get(id).map(|e| e.payload) else { continue };
            self.teardown_surface(surface, window, cx);
            let ret = (id == closed.id).then_some(closed.focus_return).flatten();
            let d = self.focus.overlay_closed(id, ret, ret.is_some());
            if restore_focus && d.changed {
                self.apply_focus_decision(d, false, window, cx);
            }
            self.overlay_schedule_finish(id, surface, cx);
        }
        self.sync_overlay_state(cx);
        cx.notify();
    }

    /// Drop the payload of a surface that left the live set. Idempotent: a caller that already
    /// took the payload (a menu item that answers the page menu itself) is not answered twice.
    fn teardown_surface(&mut self, surface: Surface, window: &mut Window, cx: &mut Context<Self>) {
        match surface {
            Surface::Popup => {
                if let Some(p) = self.popup.take() {
                    self.popup_ghost = Some(p.ghost());
                    self.answer_page(&p.page, veil_engine::ContextMenuAction::Dismiss);
                    self.address.update(cx, |a, cx| a.set_hold_draft(false, window, cx));
                }
            }
            Surface::Site => self.site_panel = None,
            Surface::Translate => self.translate_open = false,
            Surface::Downloads => {
                self.downloads_open = false;
                // What finished while the bubble was open has been seen.
                crate::downloads::mark_seen(cx);
            }
            Surface::Spaces => self.space_pop_clear(cx),
            Surface::Palette => {
                self.palette = None;
                self.palette_sub = None;
            }
            Surface::Modal => {
                self.modal = None;
                self.modal_focus_sub = None;
            }
        }
    }

    /// Exit animation end: remove the entry. Menus fade out (their ghost is painted until then);
    /// everything else leaves at once.
    fn overlay_schedule_finish(&mut self, id: OverlayId, surface: Surface, cx: &mut Context<Self>) {
        let ghost = surface == Surface::Popup && self.popup_ghost.as_ref().is_some_and(|g| g.overlay == id);
        let d = if ghost { menu_out(cx) } else { Duration::ZERO };
        let Some(epoch) = self.overlays.get(id).map(|e| e.epoch()) else { return };
        if d.is_zero() {
            self.overlay_remove(id, epoch);
            return;
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(d).await;
            let _ = this.update(cx, |this, cx| {
                if this.overlay_remove(id, epoch) {
                    this.sync_overlay_state(cx);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn overlay_remove(&mut self, id: OverlayId, epoch: u32) -> bool {
        if !self.overlays.finished_if(id, epoch) {
            return false;
        }
        if self.popup_ghost.as_ref().is_some_and(|g| g.overlay == id) {
            self.popup_ghost = None;
        }
        true
    }

    /// A measured size of a surface laid out by GPUI.
    pub(super) fn overlay_measured(&mut self, surface: Surface, rect: Rect) {
        if let Some(id) = self.overlay_live(surface) {
            self.overlays.set_measured(id, rect);
        }
    }

    /// Window resized or moved: menus re-place (and clamp) inside the new bounds.
    pub(super) fn overlay_window_changed(&mut self, window: &Window, cx: &mut Context<Self>) {
        let bounds = window_rect(window);
        if self.overlays.bounds() == bounds {
            return;
        }
        self.overlays.reposition(bounds);
        self.sync_popup_rect();
        cx.notify();
    }

    /// The popup is drawn where the stack placed it.
    pub(super) fn sync_popup_rect(&mut self) {
        let Some(p) = self.popup.as_mut() else { return };
        if let Some(r) = self.overlays.rect(p.overlay) {
            p.pos = gpui::point(gpui::px(r.x), gpui::px(r.y));
            p.width = r.w;
        }
    }

    // ---- Escape and outside presses ---------------------------------------------------------

    /// Escape: the top-most live entry closes, nothing else. A dialog decides for itself (the
    /// clear-data dialog can refuse while it works). Returns whether Escape was consumed.
    pub(super) fn overlay_escape(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(top) = self.overlays.top() else { return false };
        match self.overlays.get(top).map(|e| e.payload) {
            Some(Surface::Modal) => self.modal_escape(window, cx),
            Some(_) => {
                if let Some(closed) = self.overlays.escape() {
                    self.overlay_closed(closed, true, window, cx);
                }
            }
            None => return false,
        }
        true
    }

    /// A mouse press anywhere in the window, before any element sees it. Returns whether it was
    /// consumed (a dismissing press must not reach the control beneath).
    pub(super) fn overlay_pointer_down(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.overlays.live_count() == 0 {
            return false;
        }
        let outcome = self.overlays.pointer_down(f32::from(ev.position.x), f32::from(ev.position.y));
        match outcome {
            PointerOutcome::Dismissed { closed, consume } => {
                for c in closed {
                    self.overlay_closed(c, true, window, cx);
                }
                press_consumed(consume, ev.button)
            }
            PointerOutcome::Blocked => true,
            PointerOutcome::Inside(_) | PointerOutcome::Pass => false,
        }
    }

    // ---- derived state -----------------------------------------------------------------------

    /// The one place the stack turns into side effects: page input block and occlusion (through
    /// the blocking occluder mirrors), tooltip suppression. Called after every transition.
    pub(super) fn sync_overlay_state(&mut self, cx: &mut Context<Self>) {
        let suppress = !self.overlays.is_empty();
        if suppress != self.tip_overlay {
            self.tip_overlay = suppress;
            crate::tooltip::set_suppressed(cx, suppress);
        }
        // Live entries only: a closing menu neither blocks the page nor occludes it. The rect is
        // the stack's (logical px, scale 1): blocking surfaces never cut a hole, they disable
        // the page, so only their presence matters to `sync_input_block`.
        let mut want: [Option<PhysicalRect>; 5] = [None; 5];
        for e in self.overlays.visible().filter(|e| e.is_live()) {
            let slot = match e.payload {
                Surface::Popup | Surface::Spaces => 0,
                Surface::Site | Surface::Translate => 1,
                Surface::Downloads => 2,
                Surface::Palette => 3,
                Surface::Modal => 4,
            };
            want[slot] = Some(PhysicalRect {
                x: e.rect.x as i32,
                y: e.rect.y as i32,
                width: (e.rect.w as i32).max(1),
                height: (e.rect.h as i32).max(1),
            });
        }
        let keys = [Occluder::Popup, Occluder::SiteInfo, Occluder::Downloads, Occluder::Palette, Occluder::Modal];
        for (key, rect) in keys.into_iter().zip(want) {
            self.set_occluder(key, rect);
        }
        self.sync_occlusion();
    }

    /// Downloads button: toggles the popover.
    pub(super) fn toggle_downloads(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.close_surface(Surface::Downloads, true, window, cx) {
            return;
        }
        let anchor = self.downloads_anchor.get().map_or(Rect::new(0.0, 0.0, 0.0, 0.0), rect_of);
        let spec = OpenSpec::new(Kind::Popover, Geometry::Fixed(Rect::new(anchor.x, anchor.bottom() + 4.0, 0.0, 0.0)))
            .trigger(TRIG_DOWNLOADS, Some(anchor));
        self.open_overlay(Surface::Downloads, spec, window, cx);
        self.downloads_open = true;
        crate::downloads::mark_seen(cx);
        crate::downloads::dismiss_peek(cx);
        cx.notify();
    }

    fn side_input_focused(&self, window: &Window, cx: &App) -> bool {
        self.side.rename.as_ref().is_some_and(|r| r.input.read(cx).is_focused(window))
    }

    // ---- focus -------------------------------------------------------------------------------

    /// Make reality match a focus decision. `force`: run the side effect even when the region
    /// did not change (Ctrl+L on a focused omnibox selects it again).
    pub(super) fn apply_focus_decision(&mut self, d: FocusDecision, force: bool, window: &mut Window, cx: &mut Context<Self>) {
        // A forced move away from the content always blurs the page, even when the model believed
        // it was elsewhere already (the engine ignores a repeated blur).
        if (d.blur_content || (force && d.region != Region::Content))
            && let Some(v) = self.active_view()
        {
            self.engine.send(EngineCommand::Blur(v));
        }
        if d.focus_chrome {
            platform::focus_window(self.hwnd);
        }
        if d.changed || force {
            self.perform_focus_region(d.region, window, cx);
        }
    }

    /// The GPUI / engine side of "this region has focus now".
    pub(super) fn perform_focus_region(&mut self, region: Region, window: &mut Window, cx: &mut Context<Self>) {
        if self.closing {
            return;
        }
        match region {
            Region::Content => self.focus_content_now(window, cx),
            Region::Omnibox => self.address.update(cx, |a, cx| a.focus(window, cx)),
            Region::NewTabField => {
                if matches!(self.page(), Page::NewTab) {
                    if !self.ntp_has_field(cx) {
                        // Empty style and private windows have no field: the address bar is it.
                        self.address.update(cx, |a, cx| a.focus(window, cx));
                    } else {
                        let handle = self.ntp_input.read(cx).focus_handle(cx);
                        window.focus(&handle);
                    }
                }
            }
            Region::Find => self.find_input.update(cx, |i, _| i.focus(window)),
            Region::Internal => {
                if matches!(self.page(), Page::Internal(_)) {
                    self.focus_internal(window, cx);
                }
            }
            Region::Sidebar => window.focus(&self.focus_handle),
            Region::Overlay(_) | Region::Dialog(_) => {}
        }
    }

    /// User intent (click, shortcut): always wins.
    pub(super) fn focus_user(&mut self, region: Region, window: &mut Window, cx: &mut Context<Self>) {
        let d = self.focus.user(region);
        self.apply_focus_decision(d, true, window, cx);
    }

    /// Engine event / tab side effect: granted only when the user did not act since the request
    /// and nothing that must keep focus owns it. Runs after the current update.
    pub(super) fn focus_request_async(&mut self, region: Region, window: &mut Window, cx: &mut Context<Self>) {
        let since = self.focus.seq();
        cx.defer_in(window, move |this, window, cx| {
            if let Some(d) = this.focus.request_async(region, since) {
                this.apply_focus_decision(d, true, window, cx);
            }
        });
    }

    /// Which chrome text field has GPUI focus, as a focus region.
    fn focused_text_region(&self, window: &Window, cx: &App) -> Option<Region> {
        if self.address.read(cx).is_focused(window, cx) {
            Some(Region::Omnibox)
        } else if self.ntp_input.read(cx).is_focused(window) {
            Some(Region::NewTabField)
        } else if self.find_input.read(cx).is_focused(window) {
            Some(Region::Find)
        } else if self.tab_filter.read(cx).is_focused(window) || self.side_input_focused(window, cx) {
            Some(Region::Sidebar)
        } else {
            None
        }
    }

    /// A press landed in the chrome and no overlay consumed it. Only a press that put a text
    /// field in focus takes keyboard focus from the page; buttons (reload, back) leave it alone.
    pub(super) fn chrome_pointer_down(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.overlay_pointer_down(ev, window, cx) {
            cx.stop_propagation();
            return;
        }
        // The field takes focus while this event is dispatched; look afterwards.
        cx.defer_in(window, |this, window, cx| {
            if this.overlays.live_count() > 0 {
                return;
            }
            if let Some(region) = this.focused_text_region(window, cx)
                && this.focus.region() != region
            {
                let d = this.focus.user(region);
                this.apply_focus_decision(d, false, window, cx);
            }
        });
    }

    /// A chrome text field took GPUI focus (click, Tab, programmatic). The model and the OS must
    /// follow: the page releases focus and the window takes Win32 keyboard focus, or keys (Ctrl+V,
    /// typing) keep going to the page's child HWND. The root press listener above cannot do this
    /// for fields inside an `.occlude()` container (the shell omnibox): occluded presses never
    /// reach it. A no-op when the model already agrees or an overlay owns focus.
    pub(super) fn text_field_focused(&mut self, region: Region) {
        let current = self.focus.region();
        let same = current == region
            || (super::shell::enabled() && region == Region::Omnibox && current == Region::NewTabField && matches!(self.page(), Page::NewTab));
        if same || self.overlays.live_count() > 0 {
            return;
        }
        let d = self.focus.user(region);
        if d.blur_content
            && let Some(v) = self.active_view()
        {
            self.engine.send(EngineCommand::Blur(v));
        }
        if d.focus_chrome {
            platform::focus_window(self.hwnd);
        }
    }

    /// Modal dialogs: Escape is the dialog's own business.
    pub(super) fn modal_escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match &self.modal {
            Some(modal::Modal::ClearData { view, .. }) => {
                let view = view.clone();
                view.update(cx, |m, cx| m.request_close(cx));
            }
            Some(_) => self.close_modal(window, cx),
            None => {}
        }
    }

    // ---- test hooks --------------------------------------------------------------------------

    #[cfg(feature = "ui-test-hooks")]
    pub(super) fn overlay_phase_name(p: super::shell::overlay::Phase) -> &'static str {
        match p {
            super::shell::overlay::Phase::Opening => "opening",
            super::shell::overlay::Phase::Open => "open",
            super::shell::overlay::Phase::Closing => "closing",
        }
    }
}

/// Whether a press that dismissed overlays is swallowed. Only the primary button is: it must not
/// also activate the control beneath (a click on the trigger would re-open what it just closed).
/// A secondary press (right-click) closes the old surface and then reaches its target in the same
/// event, so a context menu on another element opens at once instead of needing a second click.
fn press_consumed(consume: bool, button: MouseButton) -> bool {
    consume && button == MouseButton::Left
}

#[cfg(test)]
mod press_tests {
    use super::*;

    #[test]
    fn dismissing_left_press_is_consumed_right_and_middle_pass_through() {
        assert!(press_consumed(true, MouseButton::Left));
        assert!(!press_consumed(true, MouseButton::Right));
        assert!(!press_consumed(true, MouseButton::Middle));
        assert!(!press_consumed(false, MouseButton::Left));
    }
}
