# VEIL motion system

`crates/veil-motion` is pure Rust (no GPUI/CEF). `crates/veil-ui/src/motion.rs` is the thin GPUI adapter.

## Principles
- Everything is a function of **elapsed time** (closed-form springs, bezier easing), never per-frame
  integration: results are frame-rate independent.
- **No idle work.** Frames are requested (`window.request_animation_frame()`) only while an
  `Animated` value is in flight or a one-shot `with_animation` runs. Settled values return
  exactly their target and stop requesting frames.
- Reduced motion (Windows "Show animations" off, or Appearance > reduce motion): no translation or
  scale (`intensity` = 0), opacity-only, every duration <= 90 ms, no springs, no overshoot, no
  signature effects.

## API (veil-motion)
- Tokens (ms): Instant 50, Micro 90, Fast 120, Standard 180, Smooth 240, Layout 300, Signature 380,
  Cinematic 500.
- `Easing::{Linear, EaseOut, EaseIn, EaseInOut, Emphasized, Bezier(..)}.apply(t)`.
- `Spring::new(stiffness, damping_ratio).at(x0, v0, t) -> (x, v)` (under / critical / over damped).
- `Animated<T: Lerp>`: `set_target(target, now, Drive)` retargets mid-flight preserving spring velocity;
  `sample(now) -> (value, done)`; `is_animating()`; `snap()`.
- `MotionConfig::resolve(&MotionSettings, os_reduced)`: per-`Category` durations
  (Hover/Button/Menu/Tab/Sidebar/Layout/Theme/Signature), `drive(cat)` (Instant / Timed / Spring),
  `travel(px)`, feature flags. Presets: Off (all zero), Minimal (x0.7, no springs/signature,
  intensity .5), Balanced, Expressive (layout/signature x1.25, bouncier spring), Custom (fields).

## Adapter (veil-ui)
`motion::refresh(cx, &settings.motion, reduce_motion)` is called from `app::apply_theme` (startup and
every theme/settings change); `motion::config(cx)` reads the app-global.

## Applied so far
- **VEIL Thread**: the 2 px accent line under the active tab (horizontal) slides/resizes with a
  retargetable spring; vertical shows a static left-edge accent on the active row.
- **Sidebar collapse**: spring-driven width. The engine view is resized **once**, after the animation
  settles (`viewport_frozen`), never per frame.
- Palette / tab menu / zen overlay / downloads popover: opacity + small intensity-scaled translate.

## Not done yet
Tab create/close width animation, hover-bg interpolation (GPUI `hover()` is instant), refresh/stop
cross-fade, address-bar focus expansion, loading-bar easing, Fold transition for Zen.
