//! Focus-visible (PDR §10.1): the focus ring is shown after keyboard navigation (Tab, F6),
//! not after a pointer click. A pointer press anywhere in a VEIL window hides it again.
//! Focus itself is unchanged; only the ring's visibility depends on the last input kind.

use std::sync::atomic::{AtomicBool, Ordering};

use gpui::{Hsla, KeyDownEvent};

static KEYBOARD: AtomicBool = AtomicBool::new(false);

/// True when the last navigation input was the keyboard.
pub(crate) fn keyboard() -> bool {
    KEYBOARD.load(Ordering::Relaxed)
}

/// Called from a window's key-down capture handler.
pub(crate) fn note_key(ev: &KeyDownEvent) {
    if matches!(ev.keystroke.key.as_str(), "tab" | "f6") {
        KEYBOARD.store(true, Ordering::Relaxed);
    }
}

/// Called by the actions bound to Tab: a key with a binding never reaches the key-down handlers.
pub(crate) fn note_navigation() {
    KEYBOARD.store(true, Ordering::Relaxed);
}

/// Called from a window's mouse-down capture handler.
pub(crate) fn note_pointer() {
    KEYBOARD.store(false, Ordering::Relaxed);
}

/// Edge of a focused text field: the ring after keyboard navigation, else the quieter edge.
pub(crate) fn field_edge(ring: Hsla, quiet: Hsla) -> Hsla {
    if keyboard() { ring } else { quiet }
}
