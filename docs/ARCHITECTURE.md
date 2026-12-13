# VEIL Architecture

## 1. Process model

```
veil.exe  (= CEF bootstrap.exe, unmodified)
  │  creates the Windows sandbox broker, loads veil.dll, calls RunWinMain()
  ├─ browser process  ── veil.dll: GPUI (main thread) + CEF (own UI thread)
  ├─ renderer processes (sandboxed)  ── veil.dll → execute_process() → exit
  ├─ GPU process                     ── veil.dll → execute_process() → exit
  └─ network / storage / utility     ── veil.dll → execute_process() → exit
```

* Windows sandboxing uses CEF's **bootstrap model** (since CEF 134 `cef_sandbox.lib` is
  gone): the application is a DLL with the same base name as the executable. The
  bootstrap validates the DLL and hands it a `sandbox_info` pointer. A null pointer
  means "not launched via bootstrap" and VEIL refuses to start.
* `RunWinMain` → `veil_cef::run()` → `execute_process()` (subprocess? return) →
  forbidden-switch check → `initialize()` → GPUI loop → `shutdown()`.

## 2. Threads

| Thread | Owns | Talks to others via |
|---|---|---|
| Main (GPUI) | all GPUI entities, top-level HWND, tab model | `CefEngine::send(EngineCommand)` |
| CEF UI | every CEF object (`Browser`, `RequestContext`), browser child HWNDs | `EngineEvent` channel → GPUI task |
| CEF IO / others | Chromium internals | — |

CEF runs with `multi_threaded_message_loop = true` (recommended on Windows). The
GPUI loop blocks in `GetMessageW`; no polling anywhere.

Commands: pushed onto a mutex-guarded queue, a single `DrainTask` is posted to the
CEF UI thread (coalesced via an atomic flag) and applies them in order. Commands
received before `on_context_initialized` wait in the queue.

Events: unbounded `async_channel` (D-006). Backends coalesce high-frequency
events (progress ≥5 % steps) at the source.

## 3. Window composition (D-003)

```
┌ VEIL top-level HWND (GPUI, WS_EX_NOREDIRECTIONBITMAP) ───────────────┐
│ DirectComposition visual (topmost=true, premultiplied alpha)          │
│   GPUI paints chrome; viewport region left fully transparent          │
│ ┌ CEF browser child HWND (one per tab, only the active one visible) ┐ │
│ │ Chromium GPU-composited content, sandboxed renderer               │ │
│ └───────────────────────────────────────────────────────────────────┘ │
└───────────────────────────────────────────────────────────────────────┘
```

* GPUI's DComp target is created with `topmost = true`, so GPUI content composites
  **over** child windows. Transparent pixels reveal the CEF child below. This lets
  VEIL draw rounded viewport corners and overlays (command palette, menus) above
  web content without a second top-level window.
* Hit-testing is per-HWND and unaffected by DComp: clicks over the viewport go to
  CEF. Interactive overlays above the viewport must therefore clip the child
  (`SetWindowRgn`) or temporarily disable it — see `ui` guidelines.
* Viewport bounds are measured in GPUI `canvas` prepaint, converted to physical
  pixels with the window scale factor and sent as `SetBounds` only when changed.
* Background tabs: child HWND hidden + `was_hidden(true)` (Chromium throttles timers
  and rendering).

Rejected alternative: off-screen rendering (OSR) with shared D3D11 textures. It
requires a GPUI fork to import external textures, and re-implementing IME,
accessibility (UIA tree), drag-and-drop, cursor and popup-widget handling that
windowed mode gets natively. Reconsider only if overlay needs exceed what DComp
layering allows.

## 4. Focus

* Clicking web content: Chromium takes Win32 focus; `ContentFocused` event.
* Clicking chrome: UI calls `SetFocus(top-level)` and sends `Blur(view)`.
* Browser shortcuts while content is focused: CEF `on_pre_key_event` checks a
  UI-registered chord set and emits `EngineEvent::Shortcut` (the page never sees it).

## 5. Crates and dependency direction

```
apps/veil-desktop ─┬─> veil-ui ──> veil-design
                   │      └──────> veil-core ──> veil-engine (contract, no deps)
                   └─> veil-cef ──────────────> veil-engine
veil-core ──> veil-storage, veil-profiles, veil-privacy (no UI, no CEF types)
```

* `veil-engine`: ids, `EngineCommand`, `EngineEvent`, `EngineHandle`. No platform or
  engine types. `#![forbid(unsafe_code)]`. The contract between UI and engine: changes here are
  architectural changes.
* `veil-cef`: the only crate that names CEF types.
* `veil-ui` must not depend on `veil-cef` (only on `veil-engine`), keeping a Servo
  backend possible.
* Crates are created when they get real code, not before.

## 6. Storage

* Root: `%LOCALAPPDATA%\Veil\User Data` (override `VEIL_USER_DATA` for tests).
* `Default/` — global request context (Settings.cache_path) of the running profile.
* Profiles (D-032): one per process. The first profile's root is the base folder; others are
  `Profiles/<id>/` with the same layout, each its own CEF `root_cache_path` (own process
  singleton). `profiles.toml` in the base lists them (`veil-core/src/profiles.rs`).
* Shields (D-033): `ShieldsConfig` (engine contract) from `Settings::shields_config()`; the
  backend keeps it in `Shared` (`veil-cef/src/shields.rs`: HTTPS upgrade, content settings,
  element hiding; `farble.rs`/`farble.js`: renderer-side fingerprinting protection, configured
  by the `veil-fp` switch and `veil.fp` process messages). Forget me (D-034): the UI tracks
  which listed sites are open (`veil-ui/src/forget.rs`) and sends `ForgetSite`; the backend
  deletes their cookies and site storage (`veil-cef/src/forget.rs`). Filter lists: loaded by
  `apps/veil-desktop` from the bundled and user folders minus the lists turned off, plus the
  custom rules; reloaded when those settings change.
* Private browsing: `RequestContext` with empty `cache_path` (in-memory). Released
  when its last view closes.
* VEIL's own data (history, bookmarks, sessions): SQLite (WAL) per profile in
  `root/<profile>/veil/` — Phase 1.

## 7. Close/shutdown sequence

1. Window close → `on_window_should_close` → `CloseAll`, return false.
2. Per view: `close_browser(false)` → unload handlers → `do_close` returns true and
   posts `DestroyWindow(browser hwnd)` (returning false would WM_CLOSE the whole
   VEIL window) → `on_before_close` → `ViewClosed`.
3. Last view closed → `AllViewsClosed` → `cx.quit()` → GPUI loop returns →
   `cef::shutdown()` on the main thread → subprocesses exit.
