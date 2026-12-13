# VEIL patches to gpui 0.2.2

This directory is gpui 0.2.2 exactly as published on crates.io (commit "Vendor gpui 0.2.2
unmodified"), wired in through `[patch.crates-io]` in the workspace `Cargo.toml`. Every
change is listed here and marked `VEIL patch` in the source. To move to a newer gpui:
re-vendor it, re-apply these patches (or drop the ones upstream fixed), keep the version in
the workspace pin and here in step.

## P-1: idle frame clock (2026-12-11)

**Problem.** On Windows the `VSyncProvider` thread called `RedrawWindow` on every window at
every vblank; each window then found nothing to draw. Idle VEIL used about 2.5 % of one core
(per thread, 20 s idle: VSyncProvider 234 ms, UI thread 219 ms).

**Change.**
- `src/frame_wake.rs` (new): process-wide idle-frame count, `wake()`, `frame_done(busy)`,
  `sleep_while_idle(timeout)` (Mutex + Condvar, no `unsafe`), with a unit test.
- `src/window.rs`: `wake()` when a view is invalidated, a window is set dirty, a window is
  created, or a next-frame callback is queued (`on_next_frame`, hence
  `request_animation_frame`). The request-frame callback reports whether the frame drew,
  presented or ran callbacks (`frame_done`).
- `src/platform/windows/platform.rs`: after 8 idle frames the vsync thread sleeps until
  `wake()`, waking once a second only to check for a lost GPU device (no redraw).
- `src/platform/windows/events.rs`: `wake()` on mouse, keyboard, IME and window-state
  messages (never `WM_PAINT` / `WM_TIMER`), so hover and the "present for 1 s after input"
  rule keep working.

**Result** (release, same profile, 30 s idle after 20 s settle, two runs each): 2.92 / 2.60 %
before, 0.73 / 0.83 % after; VSyncProvider and the UI thread at 0 ms. The rest is Chromium.

**Test.** `frame_wake` unit test (run standalone: gpui is not a workspace member, so
`cargo test -p gpui` refuses). Runtime: tab switches repaint at once, NTP clock updates.
