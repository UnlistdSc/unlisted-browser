//! Views whose native window has not drawn yet.
//!
//! The viewport of a live page is left unpainted so the engine's child window shows through it.
//! A view the engine is still creating has no window yet, and a fresh window stays empty until
//! its first commit has been composited: for that time nothing covers the page area and the
//! desktop shows through it (a new tab page turning into a site, a link opened in a new tab, a
//! sleeping tab woken). The window paints a plain page there until the view has drawn.
//!
//! The engine reports no first paint. Measured (example.com, debug build): the window is empty
//! from creation until about 20 ms after the main frame committed (`AddressChanged`), then shows
//! the engine's background and the page. The cover therefore stays until [`COMMIT_GRACE`] after
//! the commit, until the load ends or fails, and never longer than [`MAX`].

use std::collections::HashMap;
use std::time::{Duration, Instant};

use veil_engine::{EngineCommand, EngineEvent, ViewId};

/// Longest time a view's page area is covered (a view whose events never reach this window).
pub(super) const MAX: Duration = Duration::from_secs(3);
/// Cover time after the main frame committed: the engine composites its first frame by then.
pub(super) const COMMIT_GRACE: Duration = Duration::from_millis(100);

#[derive(Clone, Copy)]
struct Pending {
    since: Instant,
    committed: Option<Instant>,
}

#[derive(Default)]
pub(super) struct PendingViews(HashMap<ViewId, Pending>);

impl PendingViews {
    /// A command this window sends: a created view is covered until it has drawn.
    pub(super) fn command(&mut self, cmd: &EngineCommand, now: Instant) {
        if let EngineCommand::CreateView(cv) = cmd {
            self.0.insert(cv.id, Pending { since: now, committed: None });
        }
    }

    /// An engine event; true when the cover of a view may have changed (repaint).
    pub(super) fn event(&mut self, event: &EngineEvent, now: Instant) -> bool {
        match event {
            EngineEvent::AddressChanged { id, .. } => match self.0.get_mut(id) {
                Some(p) if p.committed.is_none() => {
                    p.committed = Some(now);
                    true
                }
                _ => false,
            },
            EngineEvent::LoadingStateChanged { id, loading: false, .. }
            | EngineEvent::LoadError { id, .. }
            | EngineEvent::RendererTerminated { id, .. }
            | EngineEvent::ViewClosed(id) => self.0.remove(id).is_some(),
            _ => false,
        }
    }

    /// When the cover of `view` ends (`None`: not covered).
    pub(super) fn cover_until(&self, view: ViewId, now: Instant) -> Option<Instant> {
        let p = self.0.get(&view)?;
        let end = match p.committed {
            Some(c) => (c + COMMIT_GRACE).min(p.since + MAX),
            None => p.since + MAX,
        };
        (end > now).then_some(end)
    }

    /// Forgets views whose cover has ended.
    pub(super) fn prune(&mut self, now: Instant) {
        self.0.retain(|_, p| {
            let end = p.committed.map_or(p.since + MAX, |c| (c + COMMIT_GRACE).min(p.since + MAX));
            end > now
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use veil_engine::{CreateView, NativeWindow, PhysicalRect, StorageContext};

    fn create(id: ViewId) -> EngineCommand {
        EngineCommand::CreateView(CreateView {
            id,
            parent: NativeWindow(0),
            bounds: PhysicalRect::default(),
            url: "https://example.com/".into(),
            visible: true,
            storage: StorageContext::Profile("Default".into()),
        })
    }

    #[test]
    fn covered_from_creation_until_shortly_after_commit() {
        let v = ViewId(7);
        let t0 = Instant::now();
        let mut p = PendingViews::default();
        assert_eq!(p.cover_until(v, t0), None);
        p.command(&create(v), t0);
        // No commit yet: covered up to the cap.
        assert_eq!(p.cover_until(v, t0 + Duration::from_millis(500)), Some(t0 + MAX));
        let tc = t0 + Duration::from_millis(40);
        assert!(p.event(&EngineEvent::AddressChanged { id: v, url: "https://example.com/".into() }, tc));
        assert_eq!(p.cover_until(v, tc), Some(tc + COMMIT_GRACE));
        // A later commit (redirect, in-page) does not extend it.
        assert!(!p.event(&EngineEvent::AddressChanged { id: v, url: "https://example.com/x".into() }, tc + COMMIT_GRACE / 2));
        assert_eq!(p.cover_until(v, tc + COMMIT_GRACE), None);
        p.prune(tc + COMMIT_GRACE);
        assert!(p.0.is_empty());
    }

    #[test]
    fn load_end_or_failure_ends_the_cover_and_the_cap_holds() {
        let (a, b, c) = (ViewId(1), ViewId(2), ViewId(3));
        let t0 = Instant::now();
        let mut p = PendingViews::default();
        for v in [a, b, c] {
            p.command(&create(v), t0);
        }
        assert!(p.event(&EngineEvent::LoadingStateChanged { id: a, loading: false, can_go_back: false, can_go_forward: false }, t0));
        assert!(p.event(&EngineEvent::LoadError { id: b, code: -105, text: String::new(), url: String::new() }, t0));
        assert_eq!(p.cover_until(a, t0), None);
        assert_eq!(p.cover_until(b, t0), None);
        // Never reported: uncovered once the cap passed.
        assert_eq!(p.cover_until(c, t0 + MAX), None);
        // Unrelated views and commands are ignored.
        assert!(!p.event(&EngineEvent::ViewCreated(ViewId(9)), t0));
        p.command(&EngineCommand::Reload { id: c, ignore_cache: false }, t0);
        assert_eq!(p.0.len(), 1);
    }
}
