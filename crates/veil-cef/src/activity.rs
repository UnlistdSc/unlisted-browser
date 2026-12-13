//! Page activity that must keep a tab awake (D-039): sound playing, typed text in a form,
//! camera or microphone in use. The UI never puts such a tab to sleep, since sleeping
//! (discarding) a tab reloads it from its address and loses all three.
//!
//! * **Sound and typed text** come from a small script installed in every http(s) and file
//!   frame before page scripts run ([`install_hook`]). It only listens: capture-phase
//!   listeners on `window` for media events (`playing`, `pause`, `ended`, `emptied`,
//!   `volumechange`) and trusted `input` events, plus `visibilitychange`. Nothing is added
//!   to or changed on any web-visible object, so pages cannot detect it. The frame reports
//!   its state as bits ([`AUDIBLE`], [`TYPED`]) in a [`MSG_ACTIVITY`] message when it
//!   changes. Not seen: Web Audio, media elements that are not in the document, media
//!   inside shadow trees (their events do not leave the shadow root).
//! * The browser side ORs the bits of all frames of a view. A frame's bits are dropped when
//!   it starts a new document or is detached, and all of a view's when its renderer ends.
//! * **Camera and microphone** come from Chromium (`on_media_access_change`).
//!
//! Only state changes reach the UI (`EngineEvent::{AudioStateChanged, TypedInputChanged,
//! MediaCaptureChanged}`). No addresses or text leave the renderer.

use std::cell::RefCell;
use std::collections::HashMap;

use cef::*;
use veil_engine::{EngineEvent, ViewId};

use crate::engine::Shared;

/// Renderer → browser: the frame's activity bits changed. Argument 0: bits (int).
pub(crate) const MSG_ACTIVITY: &str = "veil.activity";
/// A media element of the frame is playing sound.
pub(crate) const AUDIBLE: u32 = 1;
/// A form field or editable area of the frame holds text the user typed.
pub(crate) const TYPED: u32 = 2;

/// Calls `notify(bits)` whenever the frame's bits change. `media` holds only elements that
/// are playing; `fields` only edited fields that still hold text (at most 64).
const HOOK_JS: &str = r#"(function (notify) {
  'use strict';
  const AUDIBLE = 1, TYPED = 2;
  const media = new Set();
  const fields = new Set();
  let sent = 0;
  const skip = new Set(['button', 'submit', 'reset', 'image', 'hidden', 'checkbox', 'radio', 'range', 'color']);
  const hasText = (el) => {
    if (!el.isConnected) return false;
    if (el.isContentEditable) return (el.textContent || '').trim() !== '';
    return typeof el.value === 'string' && el.value !== '';
  };
  const editable = (el) => {
    if (!el || el.nodeType !== 1) return null;
    const tag = el.localName;
    if (tag === 'textarea') return el;
    if (tag === 'input') return skip.has((el.type || '').toLowerCase()) ? null : el;
    if (el.isContentEditable) {
      let root = el;
      while (root.parentElement && root.parentElement.isContentEditable) root = root.parentElement;
      return root;
    }
    return null;
  };
  const audible = (m) => !m.paused && !m.ended && !m.muted && m.volume > 0;
  const report = () => {
    let bits = 0;
    for (const m of media) {
      if (m.paused || m.ended) media.delete(m);
      else if (audible(m)) bits |= AUDIBLE;
    }
    for (const f of fields) {
      if (hasText(f)) bits |= TYPED; else fields.delete(f);
    }
    if (bits !== sent) { sent = bits; try { notify(bits); } catch (e) {} }
  };
  const onMedia = (e) => {
    const m = e.target;
    if (!m || typeof m.paused !== 'boolean') return;
    if (!m.paused && !m.ended) media.add(m); else media.delete(m);
    report();
  };
  for (const t of ['playing', 'pause', 'ended', 'emptied', 'volumechange']) {
    window.addEventListener(t, onMedia, { capture: true, passive: true });
  }
  window.addEventListener('input', (e) => {
    if (!e.isTrusted) return;
    const path = typeof e.composedPath === 'function' ? e.composedPath() : [];
    const el = editable(path[0] || e.target);
    if (!el) return;
    if (fields.size < 64 || fields.has(el)) fields.add(el);
    report();
  }, { capture: true, passive: true });
  document.addEventListener('visibilitychange', report, { capture: true, passive: true });
})"#;

/// Renderer side: installs the hook in an http(s) or file frame.
pub(crate) fn install_hook(frame: &Frame, context: &mut V8Context) {
    let url = crate::filter::userfree(frame.url());
    if !(url.starts_with("http") || url.starts_with("file:")) {
        return;
    }
    let mut retval = None;
    let mut exception = None;
    let ok = context.eval(Some(&CefString::from(HOOK_JS)), Some(&CefString::from("")), 0, Some(&mut retval), Some(&mut exception));
    let Some(installer) = retval.filter(|v| ok == 1 && v.is_function() == 1) else {
        tracing::warn!(target: "veil_cef::activity", "activity hook did not compile");
        return;
    };
    let mut handler = ActivityNotify::new();
    let Some(notify) = v8_value_create_function(Some(&CefString::from("notify")), Some(&mut handler)) else { return };
    let _ = installer.execute_function(None, Some(&[Some(notify)]));
}

wrap_v8_handler! {
    struct ActivityNotify {}

    impl V8Handler {
        fn execute(
            &self,
            _name: Option<&CefString>,
            _object: Option<&mut V8Value>,
            arguments: Option<&[Option<V8Value>]>,
            _retval: Option<&mut Option<V8Value>>,
            _exception: Option<&mut CefString>,
        ) -> ::std::os::raw::c_int {
            let bits = arguments
                .and_then(|a| a.first())
                .and_then(|v| v.as_ref())
                .filter(|v| v.is_int() == 1 || v.is_uint() == 1)
                .map(|v| v.int_value())
                .unwrap_or(0);
            let Some(frame) = v8_context_get_current_context().and_then(|c| c.frame()) else { return 1 };
            if let Some(mut msg) = process_message_create(Some(&CefString::from(MSG_ACTIVITY))) {
                if let Some(args) = msg.argument_list() {
                    args.set_int(0, bits & (AUDIBLE | TYPED) as i32);
                }
                frame.send_process_message(ProcessId::BROWSER, Some(&mut msg));
            }
            1
        }
    }
}

// ---- browser side (CEF UI thread) ----

/// Activity bits per frame of one view.
#[derive(Default)]
struct ViewActivity {
    frames: HashMap<String, u32>,
    capturing: bool,
}

impl ViewActivity {
    fn bits(&self) -> u32 {
        self.frames.values().fold(0, |a, b| a | b)
    }
}

thread_local! {
    static VIEWS: RefCell<HashMap<ViewId, ViewActivity>> = RefCell::new(HashMap::new());
}

/// Emits the events for the bits that differ between `before` and `after`.
fn emit_changes(shared: &Shared, id: ViewId, before: u32, after: u32) {
    let changed = before ^ after;
    if changed != 0 {
        tracing::debug!(target: "veil_cef::activity", view = ?id, audible = after & AUDIBLE != 0, typed = after & TYPED != 0, "page activity");
    }
    if changed & AUDIBLE != 0 {
        shared.emit(EngineEvent::AudioStateChanged { id, audible: after & AUDIBLE != 0 });
    }
    if changed & TYPED != 0 {
        shared.emit(EngineEvent::TypedInputChanged { id, typed: after & TYPED != 0 });
    }
}

/// Applies `f` to the view's frame map and emits what changed in the view's bits.
fn update(shared: &Shared, id: ViewId, f: impl FnOnce(&mut HashMap<String, u32>)) {
    let (before, after) = VIEWS.with_borrow_mut(|views| {
        let v = views.entry(id).or_default();
        let before = v.bits();
        f(&mut v.frames);
        let after = v.bits();
        if after == 0 && !v.capturing {
            views.remove(&id);
        }
        (before, after)
    });
    emit_changes(shared, id, before, after);
}

/// A [`MSG_ACTIVITY`] from one of the view's frames.
pub(crate) fn on_message(shared: &Shared, id: ViewId, frame: &Frame, message: &ProcessMessage) {
    let bits = message.argument_list().map_or(0, |a| a.int(0)) as u32 & (AUDIBLE | TYPED);
    let key = crate::filter::userfree(frame.identifier());
    update(shared, id, |frames| {
        if bits == 0 {
            frames.remove(&key);
        } else {
            frames.insert(key, bits);
        }
    });
}

/// The frame starts a new document or goes away: its old document's state no longer counts.
pub(crate) fn frame_reset(shared: &Shared, id: ViewId, frame: &Frame) {
    let key = crate::filter::userfree(frame.identifier());
    let known = VIEWS.with_borrow(|views| views.get(&id).is_some_and(|v| v.frames.contains_key(&key)));
    if known {
        update(shared, id, |frames| {
            frames.remove(&key);
        });
    }
}

/// The view's renderer ended or the view closed: nothing of its pages counts any more.
pub(crate) fn view_reset(shared: &Shared, id: ViewId, emit: bool) {
    let old = VIEWS.with_borrow_mut(|views| views.remove(&id));
    if let (true, Some(old)) = (emit, old) {
        emit_changes(shared, id, old.bits(), 0);
        if old.capturing {
            shared.emit(EngineEvent::MediaCaptureChanged { id, capturing: false });
        }
    }
}

/// Chromium's camera / microphone access state for the view.
pub(crate) fn media_access(shared: &Shared, id: ViewId, capturing: bool) {
    let changed = VIEWS.with_borrow_mut(|views| {
        let v = views.entry(id).or_default();
        let changed = v.capturing != capturing;
        v.capturing = capturing;
        if !capturing && v.bits() == 0 {
            views.remove(&id);
        }
        changed
    });
    if changed {
        tracing::debug!(target: "veil_cef::activity", view = ?id, capturing, "media capture");
        shared.emit(EngineEvent::MediaCaptureChanged { id, capturing });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn view_bits_are_the_union_of_its_frames() {
        let mut v = ViewActivity::default();
        assert_eq!(v.bits(), 0);
        v.frames.insert("1".into(), AUDIBLE);
        v.frames.insert("2".into(), TYPED);
        assert_eq!(v.bits(), AUDIBLE | TYPED);
        v.frames.remove("1");
        assert_eq!(v.bits(), TYPED);
    }

    #[test]
    fn hook_only_listens() {
        // The hook must not replace or define anything a page can see.
        for banned in ["defineProperty", "Proxy", "prototype", "window.veil", "globalThis."] {
            assert!(!HOOK_JS.contains(banned), "{banned}");
        }
    }
}
