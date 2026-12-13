//! Window-level modals: the hosted "Clear browsing data" dialog and the bulk tab-close
//! confirmation. Layout and rendering live in `chrome.rs` (`modal_overlay`).

use super::*;
use super::overlays::{self, Surface};
use super::shell::overlay::{Geometry, Kind, OpenSpec};
use crate::clear_data::{ClearDataEvent, ClearDataModal};

pub(super) enum Modal {
    ClearData { view: Entity<ClearDataModal>, _sub: Subscription },
    ConfirmClose { anchor: TabId, scope: Option<BulkClose>, ids: Vec<TabId> },
}

impl BrowserWindow {
    /// Everything transient that would float above or beside a modal goes away first: tooltips,
    /// suggestions, and (by opening the dialog on the stack) every menu / popover / palette.
    fn dismiss_transients(&mut self, cx: &mut Context<Self>) {
        crate::tooltip::dismiss(cx);
        self.omni_close(cx);
    }

    pub(super) fn show_modal(&mut self, modal: Modal, window: &mut Window, cx: &mut Context<Self>) {
        self.dismiss_transients(cx);
        let spec = OpenSpec::new(Kind::Dialog, Geometry::Fixed(overlays::window_rect(window)));
        self.open_overlay(Surface::Modal, spec, window, cx);
        self.modal = Some(modal);
        self.modal_generation = chrome::next_anim_id();
        // Focus trap: whenever focus leaves the modal subtree it is pulled back in.
        self.modal_focus_sub = Some(cx.on_focus_out(&self.modal_focus, window, |this, _, window, cx| {
            if this.modal.is_some() {
                cx.defer_in(window, |this, window, cx| {
                    if this.modal.is_some() && !this.modal_focus.contains_focused(window, cx) {
                        this.focus_modal(window);
                    }
                });
            }
        }));
        self.focus_modal(window);
        cx.notify();
    }

    /// Focus the dialog's default control.
    fn focus_modal(&self, window: &mut Window) {
        match &self.modal {
            Some(Modal::ConfirmClose { .. }) => window.focus(&self.modal_cancel),
            Some(_) => window.focus(&self.modal_focus),
            None => {}
        }
    }

    pub(super) fn close_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_surface(Surface::Modal, true, window, cx);
    }

    /// Ctrl+Shift+Delete and the main-menu item. Private windows hand their private context.
    pub(super) fn open_clear_data(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.modal.is_some() {
            return;
        }
        let storage = self.model.storage().clone();
        let private = self.is_private();
        let view = cx.new(|cx| ClearDataModal::new(storage, private, cx));
        let sub = cx.subscribe_in(&view, window, |this, _, ev: &ClearDataEvent, window, cx| match ev {
            ClearDataEvent::Closed => this.close_modal(window, cx),
        });
        self.show_modal(Modal::ClearData { view, _sub: sub }, window, cx);
    }

    /// "Close other tabs" / "Close tabs to the right": pinned tabs are excluded; with
    /// `tabs.confirm_bulk_close` the exact count is confirmed first.
    pub(super) fn bulk_close(&mut self, anchor: TabId, scope: BulkClose, window: &mut Window, cx: &mut Context<Self>) {
        let ids = self.model.bulk_close_targets(anchor, scope);
        if ids.is_empty() {
            return;
        }
        if app::settings(cx).tabs.confirm_bulk_close {
            self.show_modal(Modal::ConfirmClose { anchor, scope: Some(scope), ids }, window, cx);
        } else {
            self.perform_bulk_close(anchor, &ids, window, cx);
        }
    }

    pub(super) fn perform_bulk_close(&mut self, anchor: TabId, ids: &[TabId], window: &mut Window, cx: &mut Context<Self>) {
        let prev = self.active_view();
        let cmds = self.model.close_many(ids);
        self.send(cmds);
        self.activate_tab_id(anchor, window, cx);
        self.model_changed(window, cx);
        self.focus_chrome_if_native(prev);
    }

    /// Confirm button of the bulk-close dialog.
    pub(super) fn confirm_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Modal::ConfirmClose { anchor, ids, scope }) = self.modal.take() else { return };
        self.close_surface(Surface::Modal, true, window, cx);
        // Tabs may have closed while the dialog was open: only close what still exists.
        let ids: Vec<TabId> = ids.into_iter().filter(|id| self.model.tab(*id).is_some()).collect();
        if scope.is_none() {
            // "Clear" (sidebar): a fresh new tab takes over when the active tab goes.
            self.perform_clear(&ids, window, cx);
        } else if self.model.tab(anchor).is_some() {
            self.perform_bulk_close(anchor, &ids, window, cx);
        }
        cx.notify();
    }
}
