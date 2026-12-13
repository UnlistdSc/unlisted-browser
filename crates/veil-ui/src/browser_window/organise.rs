//! Applies one sleep / archive tick to this window (D-022); the selection is
//! `crate::organise::plan`.

use std::collections::HashSet;

use veil_core::routes::RouteKind;
use veil_core::settings::TabsSettings;
use veil_core::tabs::unix_now_ms;

use super::internal::InternalPage;
use super::*;

impl BrowserWindow {
    /// Puts idle background tabs to sleep and archives tabs unused for `tabs.archive_after`.
    /// `now_ms` is the tick clock. Returns (slept, archived).
    pub(crate) fn run_organise(
        &mut self,
        now_ms: i64,
        tabs: &TabsSettings,
        keep_awake: &HashSet<ViewId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (usize, usize) {
        // A closing window is going away anyway. Private windows keep no archive, and their
        // tabs do not sleep either: the engine frees a private window's in-memory storage when
        // its last view closes, so sleeping every tab would sign the user out of its sites.
        if self.closing || self.is_private() {
            return (0, 0);
        }
        let plan = crate::organise::plan(&self.model, now_ms, tabs, |v| keep_awake.contains(&v));
        let mut slept = 0;
        for id in plan.sleep {
            if self.discard_tab(id, window, cx) {
                slept += 1;
                // No address in the log (docs/SECURITY.md).
                tracing::info!("tab slept after being idle");
            }
        }
        let store = cx.global::<AppState>().storage.clone();
        let mut archived_n = 0;
        // Without a store the tabs stay open: closing them would lose them.
        if let (false, Some(store)) = (plan.archive.is_empty(), store) {
            let (archived, cmds) = self.model.archive_tabs(&plan.archive, unix_now_ms());
            archived_n = plan.archive.len();
            self.send(cmds);
            self.model_changed(window, cx);
            tracing::info!(closed = archived_n, stored = archived.len(), "idle tabs archived");
            store.archive_tabs(archived);
            // An open archive page shows them without a manual refresh.
            let pages: Vec<_> = self
                .internals
                .iter()
                .filter_map(|((_, kind), page)| match page {
                    InternalPage::Library(v, _) if *kind == RouteKind::Archive => Some(v.clone()),
                    _ => None,
                })
                .collect();
            for v in pages {
                v.update(cx, |v, cx| v.reload(cx));
            }
        }
        (slept, archived_n)
    }
}
