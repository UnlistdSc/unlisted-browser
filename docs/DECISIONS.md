# Architecture Decision Record

Format: ID · decision · why · consequences. Older entries say VEIL, the browser's name before
D-040. Some entries refer to internal planning documents that are not part of this repository.

### D-001 · Rendering engine: CEF 158 via cef-rs, pinned `=158.1.0`
Why: production Chromium with maintained Rust bindings (tauri-apps/cef-rs), generated
from CEF headers per release. Exact pin because CEF binaries, the C++ wrapper and the
bindings must match. Updates follow `docs/SECURITY.md#engine-updates`.

### D-002 · UI toolkit: GPUI `=0.2.2` (crates.io)
Why: native GPU (DirectX 11 + DirectComposition on Windows), retained entity model,
DirectWrite text, IME via platform input handler, proven by Zed. Exact pin: GPUI has
no API stability. It exposes `HasWindowHandle` on `Window` and `WindowControlArea`
for custom titlebars. Risk: no stock widget library (text input, lists are ours).
Fallback evaluated: Slint (would be adopted only if GPUI+CEF integration fails).

### D-003 · Embedding: windowed child HWND, not off-screen rendering
Why: keeps Chromium's sandboxed GPU compositing path (no CPU framebuffer copies), native
IME, UIA accessibility, drag-and-drop, cursors, select popups and touch. GPUI's DComp
target is `topmost=true` with premultiplied alpha and clears to transparent, so GPUI can
draw over web content while leaving the viewport transparent. OSR+shared textures would
need a GPUI fork and re-implementing input/accessibility. See ARCHITECTURE §3.

### D-004 · Message loop: CEF `multi_threaded_message_loop`
Why: CEF's recommended Windows mode; GPUI keeps its own `GetMessageW` loop untouched,
no polling/pumping glue. Consequence: strict thread ownership (ARCHITECTURE §2), all
CEF calls marshalled to the CEF UI thread.

### D-005 · Sandbox: CEF bootstrap executable + `veil.dll`
Why: only supported Windows sandbox path in current CEF. `veil.exe` is the stock
`bootstrap.exe`; VEIL refuses to start if `sandbox_info` is null or a forbidden switch
is present. Consequence: exe icon/version resources must be patched into the bootstrap
copy at packaging time (Phase 6); code signing must cover both exe and dll.

### D-006 · Engine→UI event channel is unbounded
Why: a bounded channel forces either dropping lifecycle events (`ViewClosed`) or
blocking the CEF UI thread on the GPUI thread (deadlock risk). Backpressure is applied
at the source by coalescing high-frequency events. Command queue is drained in one
posted task per batch.

### D-007 · Browser style: CEF "Alloy" runtime style for embedded views
Why: VEIL draws all chrome natively; Chrome-style browsers bring their own Chrome UI
(tab strip, bubbles, dialogs) which conflicts with ours. Consequence: permission
prompts, downloads UI, JS dialogs, context menus, auth dialogs are VEIL's job
(each via its CEF handler).

### D-008 · Tab close via `do_close → true` + `DestroyWindow(browser hwnd)`
Why: for child-window browsers, returning false from DoClose sends WM_CLOSE to the
*top-level* window, closing the whole VEIL window. Destroying only the browser's own
HWND completes the close and fires `on_before_close`.

### D-009 · Popups
`target=_blank`, middle-click, `NEW_WINDOW` → cancelled and re-opened as VEIL tabs
(opener link not preserved). Scripted `window.open` with features (`NEW_POPUP`, OAuth
flows) → native CEF popup window owned by the VEIL window, with a client that forwards
no events, preserving `window.opener`.

### D-010 · Content blocking via an engine-agnostic `RequestFilter`
`veil-engine` defines `RequestFilter` (sync, `Send + Sync`, called on engine IO threads).
`veil-privacy` implements it with adblock-rust; `veil-cef` only calls it from
`on_before_resource_load`. Top-level documents are never filtered. Filter lists are local
files; fetching updates is a separate, user-controlled feature (no background traffic).

### D-011 · Native new-tab page, no engine view
The NTP (`veil://newtab`) is drawn by GPUI. Opening a new tab costs no renderer process;
the first navigation creates the view (`TabModel::navigate_active`). Never stored in history.

### D-012 · Default-deny permissions (Phase 1), prompt flow later
`PermissionHandler` denies every media/permission request immediately and reports
`PermissionBlocked`. Per-site grants + prompts are a later contract extension.

### D-013 · Privacy prefs as typed `PrivacyConfig`
HTTPS-only, third-party cookie blocking, WebRTC IP policy and DoH travel as
`EngineCommand::SetPrivacy`, applied to every request context (global, profiles, private).

### D-014 · Downloads: the UI decides every path, nothing opens automatically
`DownloadRequested` → UI answers `StartDownload{path}` / `CancelDownload`. The engine never
picks a path, never shows its own dialog, never opens a file. Files keep Chromium's
Mark-of-the-Web/quarantine handling (verified at runtime). Download list is
in-memory per process (no download history persisted in private windows; normal-profile
persistence is a later storage feature).

### D-015 · Permission prompts
`PermissionRequested{request}` is held by the engine until `RespondPermission` or
`PermissionRequestDismissed`. The UI answers from a per-profile/origin decision when one
exists, otherwise prompts. Private windows never persist decisions. Until the prompt UI
lands, every request is denied (D-012 behaviour unchanged).

### D-016 · Page context menu and docked DevTools are VEIL-native
CEF's native context menu does not show in this embedding. The engine keeps
the `RunContextMenuCallback`, emits `ContextMenuRequested` (what is under the pointer),
and the UI draws a GPUI menu and answers once with `ContextMenuAction`. Link and selection
actions (open in tab, copy URL, search) are done by the UI. DevTools open docked inside the
window, as a child HWND managed like a view (`ShowDevToolsDocked`/`SetDevToolsBounds`).

## D-017 — Site permission decisions are VEIL's, not Chromium content settings (2026-12-08)
Remembered per-site decisions (allow/block per origin and permission) live in the profile
SQLite store (`site_permissions`, schema v2); private windows keep them in memory only. The UI
answers `PermissionRequested` from that table before showing a prompt, so the engine never
needs Chromium's content-settings prefs (which CEF exposes only as opaque dictionaries).
Consequence: an active grant is not revoked in the running page; the permissions page says a reload
is needed (spec A8.5 allows this). The Privacy Receipt gets `RequestsBlocked` (host + resource
kind, never the URL) and keeps it in memory for the session only (spec A9.9).

## D-018 — Reference board for the horizontal shell (2026-12-09)
A reference board defines the tab strip and toolbar: pure monochrome (no accent, no
gradients or glow), Inter for the interface (12.5 px tabs, 13 px URL, 500 for the active tab),
strip 46, tab 196 x 34 radius 9, toolbar 52, address bar 34 high / at most 640 wide / radius 9,
outline icons 16 px with a 1.6 stroke. Palette (Obsidian): #000000 toolbar + active tab,
#161616 strip + address bar, #202020 hover, #2E2E2E separators, #3A3A3A inactive favicons,
#8C8C8C inactive titles, #7A7A7A secondary text, #FFFFFF active text.
- The active tab is a black slab with outer fillets painted by the strip *under* the tab
  contents (hover fill, separators, then the slab), so the slab always sits above a hovered
  neighbour. Separators hide next to the active and hovered tab.
- Tab states implemented: active, hover (× appears), unread (6 px dot in place of the ×:
  a page that finished loading while its tab was in the background, cleared when viewed).
  The "group" state (55% white underline) is NOT shown: VEIL has no tab groups yet, and a
  state without a real feature would break the "no control without implementation" rule.
- The page sits flush under the toolbar in the horizontal layout (no 8 DIP inset frame).
- The bookmark star moved from inside the address bar to the toolbar (bookmark icon); the
  shield button was removed (the lock in the address bar is the one site-information entry).
- Inter (SIL OFL 1.1, `assets/fonts/inter/OFL.txt`) and the icon set are embedded in the
  binary (`veil-ui/src/assets.rs`); nothing is fetched at runtime. (Since D-023 the default
  faces are Hanken Grotesk, Newsreader and IBM Plex Mono.)
- Not reproducible on Windows: the 14 px window radius (DWM rounds top-level windows itself)
  and the macOS traffic lights (Windows caption buttons stay).
- `#7A7A7A` on `#202020` is 3.8:1 (AA for UI/large text, below 4.5 for body text); kept because
  the board fixes it.

## D-019 — Vertical layout follows the Zen Browser model (2026-12-09)
The vertical layout is rebuilt on the Zen pattern; the horizontal layout keeps D-018.
- One continuous frame colour (the darkest of window/sidebar/toolbar) carries the sidebar,
  a 40 DIP top band and 8 DIP gutters; the page floats in it as a card with 10 DIP corners
  and a 1 DIP ring painted on the gutter, never over the page.
- Nothing may be painted *behind* the card: GPUI composites above the engine's child window,
  so a fill under the viewport hides the live page (regression caught by screenshot).
- Expanded sidebar: header (toggle, back/forward/reload), address field, Essentials grid
  (pinned tabs, 3 per row), tab rows (36 DIP, radius 10, active = elevated surface), Zen-style
  "New tab" row, footer with Settings. Collapsed (44 DIP rail): the address field and nav
  buttons move into the top band, so Ctrl+L and the main menu no longer expand the sidebar.
- Omnibox list, site info and permission prompts anchor to wherever the address field is.
- Internal pages share one header: 56 DIP bar, 15 px semibold title (Settings, Library,
  Privacy, Site permissions).

## D-020 — First-run welcome, frame tint, import, default browser (2026-12-09)
A Zen-style first-run flow letting the user pick look, tint gradient,
customisations, search engine, import data from another browser and set VEIL as default.
- **Welcome flow** (`veil-ui/src/onboarding/`): shown inside the first window while
  `settings.onboarding_version < Settings::ONBOARDING_VERSION` (existing profiles see it
  once too). Every choice applies live; Skip is always available and also completes it.
- **Frame tint** (`appearance.tint`): 0 colours = theme frame; 1 = flat tint; 2–3 = linear
  gradient at `angle`, laid over the frame at `intensity` %. Only the frame (sidebar, band,
  gutters) is tinted: never painted behind the page card (GPUI composites above the
  engine's child window). Supersedes D-018's "no gradients" for users who choose one; the
  default stays monochrome. Also `appearance.page_radius` (0–16) and `appearance.compact`.
- **Import** (`veil-import`, leaf crate): bookmarks and history only, read from local
  profile files of Chrome/Edge/Brave/Vivaldi/Opera/Firefox (copied first when locked).
  Never passwords, cookies or payment data. Written by `StorageHandle::import` into an
  "Imported from …" folder, one transaction.
- **Default browser** (`veil-platform::default_browser`): per-user HKCU registration
  (StartMenuInternet, Capabilities, RegisteredApplications, ProgIDs) done when the user asks,
  then Windows' Default apps page opens (Windows 11 lets only the user choose). Requires
  VEIL to open URLs it is handed: `EngineEvent::ExternalOpen` for the launch command line and
  for a second launch relayed to the running instance. The uninstaller removes the keys.

## D-021 — Automatic updates from a public releases repository (2026-12-09)
Signed installers are published to the public repo `typemap/veil-releases` (since D-040
`typemap/unlisted-releases`; no credential ever ships in VEIL). Behaviour:
check at startup and every 24 h (`updates.auto_check`, default on, switchable), ask before
downloading, install on the user's confirmation and restart.
- One anonymous HTTPS GET to the GitHub Releases API of `typemap/veil-releases` per check
  (generic User-Agent, no identifiers); the download comes from the release asset URL.
  Documented in `docs/SECURITY.md` as a browser-initiated connection.
- Integrity: each release carries a manifest (version, file, size, SHA-256) signed with an
  Ed25519 key; the public key is compiled into VEIL, the private key never enters the repo.
  VEIL refuses anything whose signature or hash does not match, or whose version is not
  newer. Unsigned-by-Authenticode remains documented (no certificate yet).
- Apply: VEIL starts the verified setup in update mode (waits for VEIL to exit, updates the
  existing per-user install transactionally — the installer's rollback applies — then
  relaunches VEIL) and quits.
- Publishing: `cargo xtask release` builds, signs and uploads with `gh` (run by the maintainer).

## D-022 — Product spec "Aura"; Organisation phase first (2026-12-09)
A product spec ("Aura", not published) guides the feature work. The name stays VEIL for now (a
rename happens later in one step), zero telemetry (the spec's opt-in telemetry is dropped:
no data is ever sent; the only browser-initiated connections stay those in SECURITY.md).
Architecture stays Rust + CEF + GPUI (one UI on every platform instead of the spec's native
UI per platform). First block after D-020/21: Organisation (tabs, spaces, navigation).
- Spaces (`Settings::spaces`, `SpaceDef`): global list with name, icon, optional tint and
  theme overrides. Each window shows one space; each tab belongs to one space (stored in the
  session). Essentials (favourite icon grid) are per window and visible in every space;
  pinned tabs and folders belong to a space; "today" tabs are the unpinned tabs of the space.
- Shortcuts: spaces switch with Alt+1..9 (deviation from the spec's Ctrl+1..9, which stays
  "select tab" as in every Windows browser) and with a horizontal two-finger swipe on the
  sidebar. Compact mode (`appearance.auto_hide`) toggles with Ctrl+Alt+C; copy URL is
  Ctrl+Shift+C with a 1.5 s toast.
- Archive: unpinned tabs not selected for `tabs.archive_after` (default 24 h) move to a
  per-profile archive (SQLite, searchable by title and URL) and can be restored. Inactivity
  counts from the time this version first restores a tab, so nothing is archived on upgrade.
  Private windows never archive.
- Sleep: background tabs are discarded after `tabs.sleep_after_min` (default 30, 0 = never)
  except the active tab, tabs playing audio and hosts in `tabs.sleep_exceptions`.
- Space profiles (SPC-02, separate cookies/logins per space) come in a later step: the
  engine already supports named profiles (`StorageContext::Profile`), the tab model still
  has one storage context per window.

## D-023 — Redesign phase 2: one design system (2026-12-10)
From the redesign spec (plain, no decoration for its own sake, Zen principles, phase 2). Choices left open by the spec:
Hanken Grotesk (not Atkinson Hyperlegible Next) for the interface, Newsreader (not Source
Serif 4) for titles.
- Faces, all SIL OFL 1.1, static instances from Google Fonts, embedded (`veil-ui/src/assets.rs`,
  `assets/fonts/{hanken-grotesk,newsreader,ibm-plex-mono}` with `OFL.txt`): Hanken Grotesk
  400/500/600 is the default `FontChoice` of every preset; Newsreader 500/600 only for titles of
  20 and 28 px; IBM Plex Mono 400 for URLs (the address bar's text, not its placeholder) and
  key chips. Geist, Inter, System and Custom stay selectable in the theme editor. The installer
  uses Hanken Grotesk + Newsreader instead of Inter.
- Palettes: Carta (light), Inchiostro (dark), Ardesia (dark), values from the spec, the other
  tokens derived and held to WCAG AA by a test. Inchiostro is the default for new profiles;
  existing profiles keep their theme. The welcome shows only these three.
- Type scale 11/12/13/15/20/28 (`veil_design::type_scale`); radii 2 (controls), 6 (panels),
  0..=12 page card, default 8 (`veil_design::radius`; `appearance.page_radius` is clamped to
  12, the old default 10 stays valid). Circles and hairline tracks keep `rounded_full`.
  Theme files keep `metrics.radius_*` for compatibility; the interface no longer reads them.
- Gradients only for the user's frame tint and the colour picker; shadows black and only on
  floating surfaces; no tinted icon tiles, no decorative rings.

## D-024 — Redesign phase 3: layout (2026-12-10)
From the redesign spec, phase 3. Choices left open by the spec:
- "Single toolbar" is a third `Layout` value (`single`), offered only by the Renaissance shell;
  the shell offers Vertical ("Sidebar and toolbar") and Single, classic keeps Vertical and
  Horizontal and maps Single to Vertical. The window controls go in the sidebar's first row
  with the navigation buttons, so the page gains the whole toolbar row.
- The address field and the command bar are one control: focusing it in Single floats it
  over the page (centred, ≤ 720 px); no second omnibox.
- One compact implementation (the classic machine in `chrome/organise.rs`) drives classic,
  the shell and focus mode (= "hide all"). `AutoHide::Auto` hides only the sidebar, on
  displays ≤ 1366 px wide; it is the default of new profiles, existing profiles keep their
  value (serde reads the stored one).
- Spaces keep Alt+1..9 (D-022), not Ctrl+1..9 from the spec: Ctrl+1..9 stays tab selection.

## D-025 — Redesign phase 4: signature touches and customisation (2026-12-10)
From the redesign spec, phase 4. Choices left open by the spec:
- The eight touches are shell-only settings under `appearance.signature`, all on by default;
  the new tab page's style is `new_tab.style` (Typographic default, Empty).
- The ink bar dries and then fades: a permanent line would exist only after a load.
- The page turn wipes only the frame, never the card, and replaces the space colour crossfade.
- The paper texture is generated at start (fixed seed) instead of a photographed scan: no asset
  licence, no file, the same tile everywhere. It replaces the film grain, whose setting is gone.
- Ctrl+1..8 follow the sidebar order in the shell (Essentials first), so the numbered
  Essentials of the new tab page are true shortcuts; the classic chrome keeps model order.
- "Page only" is auto-hide `All`, not a new layout value.
- Settings undo restores the whole settings snapshot taken before the last switch or choice,
  for 10 s only.
- Split view is out of this cycle: it needs `veil-engine` contract changes (non-goal).

## D-026 — Look review: Inter and a bold dark default (2026-12-10)
After phase 4 the look was judged not modern enough and the type hard to like, so Inter and a
dark, bold style replace the phase 2 faces and the ink-blue/ochre default:
- One face everywhere: every preset's `ui_font` and `mono_font` are `FontChoice::Inter`; the
  title face is Inter too, set SemiBold. Newsreader is removed (files and embedding); Hanken
  Grotesk and IBM Plex Mono stay embedded as theme-editor choices. The installer uses Inter.
- Inchiostro (default) becomes deep black #0B0B0C, surface #141416, text #F4F4F5, accent lime
  #C6F432 with black text on it, danger #FF6B6B; the AA test of D-023 still holds.
- Type is larger and heavier: a 56 px display step joins the type scale for the new tab clock;
  page titles are 28 SemiBold in the shell; the new tab date is Medium.
- The other presets keep their palettes (Carta is the light companion).

## D-027 — 0.4.1 feedback: rounded controls, Home new tab page, per-step skip (2026-12-10)
Review of 0.4.0 (rough edges in the UI, the address field's outline, an empty new tab page,
skipping one welcome step skipped them all):
- Radii: controls 2 → 6 px, panels 6 → 10 px; the address field is 32 px high with 10 px
  corners and no outline on pointer focus (keyboard focus keeps the ring). Literals in the UI
  now name the tokens.
- The thread (phase 4 touch 1) is removed: its stub beside the active tab and the line on the
  card's edge read as rendering bugs. The stored key is ignored.
- New tab: the Home style replaces Typographic (its stored name loads as Home). A background
  generated on the computer from the theme's colours (glowing rings, a veil behind the text;
  `new_tab.wallpaper`), the clock, a real search field (the classic field: same suggestions,
  Enter, Alt+Enter, Shift+Enter, Ctrl+Shift+V) that takes focus on a new tab, tiles of the
  Essentials and the most visited sites (one per host, from local history; icons only from pages
  shown in this window, else the monogram), and a "this session" card with what was blocked.
  No image or icon is fetched. Bandwidth or time "saved" are not shown: VEIL does not measure them.
- Welcome: middle steps offer "Skip this step" (next step, choices already made stay);
  "Skip setup" (everything) only on the welcome screen and via Escape with confirmation.

## D-028 — Richer Home new tab page: background gallery, recent pages, Customize (2026-12-10)
Review of 0.4.1: the Home page was too empty and the backgrounds too plain.
- Backgrounds (`veil-ui/src/backgrounds.rs`): five styles generated on the computer from the
  theme's page colour and accent: Aurora (soft colour fields with curtains), Waves (silk lines),
  Contours (topographic map), Eclipse (a lit planet rim under stars) and Rings (0.4.1's). The
  default, Daily, shows a different style each day. "Your picture" shows a PNG, JPEG or WebP
  file chosen by the user (read where it is, at most 40 MB, cropped to fill; unreadable files
  fall back to today's style and the settings say so). "None" keeps the plain page.
  Every image gets a soft veil behind the clock so the time stays legible. Images are made off
  the UI thread and cached (16 entries); the page shows the previous size, or plain colour,
  meanwhile. Settings: `new_tab.background` (`daily`, the five styles, `custom`, `none`) and
  `new_tab.custom_background` (path); the old `wallpaper` key is ignored.
- Layout: the content is centred a little above the middle when there is room. Below the
  tiles, "Jump back in" lists the latest distinct web pages from local history (up to 5, as many
  as fit; click opens) beside the session card. A Customize button (bottom right) opens
  Settings → New tab, where the background is chosen from a gallery of thumbnails.
- Still no network: nothing is downloaded for backgrounds, tiles or icons.

## D-029 — Split view (2026-12-10)
First item of the "NEXUS" feature brief (priorities: split view, reader mode, interface editor,
separate profiles).
- Model (`veil-core/src/tabs/split.rs`): one pair per window (`Split { first, second, stacked,
  ratio }`), shown whenever one of its tabs is active; any other tab shows alone and the pair
  stays for the session (not written to the session file). The model places both engine views
  (`pane_rects`, an 8 DIP gap), creates a view for a lazy or slept partner, never sleeps a
  visible pane, and ends the pair when a pane closes (the other takes the card and the focus) or
  when the tabs end up in different spaces (`split_validate`).
- UI (`veil-ui/src/browser_window/chrome/split.rs`): Ctrl+Alt+S toggles (beside the most
  recently used tab of the space, or a new tab page), the tab menu "Split view with current tab" /
  "Close split view", the command bar (open, close, swap panes, side by side or stacked). The gap
  is the divider: drag to resize (20-80 %), double click for 50/50. The focused pane has an
  accent outline; a click into the other page focuses it. A native page (settings, new tab) in
  the focused pane is drawn in its pane; in the other pane a card names it (click to show).
- Occlusion and input blocking now apply to every view on screen.
- Not implemented: synchronised scrolling (the engine contract has no script/scroll channel; no
  control is shown), keeping the pair across restarts, a pair marker in the sidebar.

## D-030 — Reader mode (2026-12-10)
Second item of the NEXUS brief.
- Engine contract: `EngineCommand::GetPageSource(ViewId)` → `EngineEvent::PageSource { id, url,
  html }`. veil-cef answers with CEF `Frame::GetSource` (a `StringVisitor` on the UI thread): the
  live DOM, serialized; no network request, no script in the page.
- Extraction (`crates/veil-reader`, pure): html5ever's tokenizer (no tree builder, no DOM), a
  reduced Readability: boilerplate subtrees dropped (script, style, nav, footer, aside, form,
  hidden / aria-hidden / display:none, class or id that say sidebar, comment, share, related…),
  optional end tags closed (p, li, dt/dd, tr, td), every paragraph scores its containers (commas,
  length, class/id weight, link density), the best container plus siblings scoring at least 20 %
  of it become the article. Output: title (h1 when it matches og:title or <title>, else those),
  byline (byline/author element, else meta author), site name, blocks (headings, paragraphs,
  list items, quotes, code), word count. Fewer than 280 characters of text = no article.
- UI (`veil-ui/src/browser_window/chrome/reader.rs`): when a page finishes loading in the
  active tab (http, https or a local file), its document is checked once in the background;
  the toolbar shows the reader button only if an article was found. F9, Ctrl+Alt+R and the
  command bar ("Reader view") ask again at any time and say so when there is no article. Reader
  view hides the tab's engine view and draws a native page: size 14-26 px, Serif (Georgia) or
  Sans (the UI face), Narrow / Medium / Wide column, Auto / Light / Sepia / Dark; the choices are
  settings (`[reader]`). Keyboard scrolling (arrows, Page Up/Down, Space, Home, End). The
  button, F9, "Close reader", "Show original page" or any navigation return to the page.
- Limits, stated in the reader page itself: text only (no images, video, links, tables'
  layout); reader text cannot be selected or copied (GPUI text is not selectable yet); reader
  sizes follow the user's choice, not the chrome type scale.

## D-031 — Customize Interface (2026-12-10)
Third item of the NEXUS brief ("Visual layout editor", "Customize Interface", presets).
- Model (`veil-core/src/interface.rs`, pure): 16 tools, each an existing command (back, forward,
  reload, home, new tab, command bar, site protection, reader view, split view, bookmark page,
  bookmarks, history, downloads, settings, focus mode, developer tools), placed in three groups:
  toolbar left of the address field, toolbar right of it, sidebar footer; a tool in no group is
  not shown. Settings `[interface]` (`toolbar_start`, `toolbar_end`, `sidebar_tools`); unknown
  names are dropped and duplicates removed on load, so a newer file never resets the settings.
  The default is the layout before D-031. The menu button and the address field are not tools:
  they are always shown, so no arrangement can hide the way to every other control.
- `Arrangement`: what the editor changes (the tool groups, layout, sidebar side, width and
  auto-hide, tab icons and close button side, framed / edge-to-edge page, corners, outline).
  Presets (Standard, Minimal, Productive, Protection first) are whole arrangements: layout and
  looks only, never privacy, security, theme or content settings (unit test), and editable after.
- Editor (`veil-ui/src/browser_window/shell/view/customize.rs`, Renaissance shell only): opened
  from the main menu, the command bar or Settings > Appearance. A panel over the bottom of the
  page (an occluder: the page stays usable around it) has four pages: Toolbar (a row of chips
  per group and one for tools not shown; drag chips between rows, or click one for Move left /
  right, a group, Not shown), Sidebar (layout, side, width, when it hides), Tabs and page, and
  Presets. While it is open the toolbar groups and the sidebar footer are outlined, their
  buttons select instead of running and take dropped tools (GPUI drag and drop, also between the
  panel and the toolbar), the sidebar edge sets the saved width (200-420), and auto-hide is
  suspended. Every change is written to the settings at once, so the real interface in every
  window is the preview. Undo / Redo (Ctrl+Z, Ctrl+Y) step through the session's changes; Reset
  applies the default arrangement; Cancel restores the arrangement the editor opened with; Save,
  Ctrl+Enter or Escape keep the changes.
- The single toolbar's sidebar grows to hold its two rows when more tools are placed there.
- Not done here (stated, not simulated): per-space layouts (spaces keep their own theme and
  window colour from D-022), the sidebar's own header and new tab row are not movable, the
  classic chrome (`VEIL_UI=classic`) has no editor, configuration export / import.

## D-032 — Separate profiles (2026-12-10)
Fourth item of the NEXUS brief (independent profiles: separate cookies, history, bookmarks and
settings).
- One profile per process. The UI keeps one settings and storage state per process (read in
  over a hundred places), so a profile is a whole VEIL instance, not a per-window context.
  Every profile has its own Chromium root folder, hence its own process singleton: several
  profiles can be open at once, and a second launch of a profile is relayed to its own instance
  (D-020 unchanged). The engine's per-view `StorageContext::Profile` is not used for this.
- Folders under the user-data base: the first profile (`default`, named "Main") is the base
  itself, exactly as before, so nothing is migrated; every other profile is
  `Profiles/<id>/` with the same layout (cookies and site data in `Default/`, VEIL's settings,
  history, bookmarks, sessions, archive, themes in `Default/veil/`). `profiles.toml` in the base
  lists id, name (1-40 characters, unique ignoring case) and colour (8 swatches, white initial
  at least 3:1); at most 16. Ids are `profile-<n>`, `[a-z0-9-]`, never reused while a folder
  of that name exists. Every change re-reads the file first and writes it atomically. User
  filter lists (`filters/`) stay shared.
- Launch: `veil.exe --veil-profile=<id>` (ignored after `--single-argument`, so a link cannot
  choose a profile). An invalid or unlisted id stops the launch with a message (exit code 6);
  VEIL never opens a guessed folder. No switch = the first profile, so shortcuts, the default
  browser registration and updates behave as before.
- A running profile holds `veil-instance.lock` (opened unshared). Delete is refused for the
  first profile, the caller's own and any profile whose lock is held; the folder is renamed
  aside before the entry is removed (a failed rename keeps everything), then removed on a
  background thread; leftovers are swept at the next start.
- UI: a Profile tool (D-031 tool list) shows the profile's initial on its colour, last in the
  default toolbar and in the Productive and Protection presets; it opens a menu of the profiles
  (this one checked, the others open in their own windows) and "Add or manage profiles…". The
  main menu has "Profiles…", the command bar "Profiles". Settings > Profiles lists them (open,
  edit name and colour, delete with confirmation; "Open in another window" refreshes every
  1.5 s while the page is shown) and creates one (it opens at once, with the welcome setup).
  With more than one profile the window title ends in "VEIL (<name>)".
- Not done (stated, not simulated): a profile per space (spec SPC-02; a space still belongs to
  the window's profile), per-profile desktop shortcuts and taskbar identity, moving tabs between
  profiles, importing from one profile into another, sync. Updating while two profiles are open:
  setup waits for every VEIL process, so the other profile must be closed (setup reports VEIL as
  running after 90 s); the restarted browser opens the first profile.

## D-033 — Shields (2026-12-10)
A Brave-Shields-like protection panel per site, built in, with a built-in ad blocker.
- Model: `veil-engine` gains `SiteShields { trackers: Off|Standard|Aggressive, https_upgrade,
  block_scripts, cookies: AllowAll|BlockCrossSite|BlockAll, fingerprinting: Off|Standard|Strict }`
  and `ShieldsConfig { defaults, sites }` (host entries cover subdomains, longest match wins),
  sent with `EngineCommand::SetShields`. `Settings::shields_config()` is the single source:
  defaults from `privacy.shields`, per-site entries from `privacy.shields.sites` (fields left
  `None` follow the defaults), Shields down = the existing `blocking_exceptions` list (all
  protections off, beats a subdomain's own entry). Tracker blocking off and cross-site cookies
  allowed stay the existing privacy policies (content blocking, third-party cookies), so the
  presets keep their meaning; the Shields selects in Settings write through to them.
- Trackers & ads: adblock-rust as before, now per page level. Standard lets the page's own
  site load matching requests (`!is_third_party`; an unknown first party counts as third
  party); Aggressive blocks them too. Element hiding: site-specific and generic `##` rules
  (generic class/id rules from the frame's markup at load end; `$generichide` honoured, e.g.
  EasyList's own exception for localhost). Scriptlets and procedural filters are not run (the
  uBlock resources are GPL and not bundled).
- HTTPS upgrade: main-frame `http://` loads go to `https://`, with a session fallback to
  `http://` when HTTPS fails (see SECURITY §3).
- Scripts and cookies: Chromium content settings (JAVASCRIPT, COOKIES = BLOCK) for the origin
  of each main-frame navigation, set just before it starts on every storage context and reset
  when no longer needed; with scripts blocked, script requests on the page are also cancelled
  at the network level (so third-party frames' script files are covered). A per-site "allow
  all cookies" is not offered: Chromium scopes cookie settings by the cookie's site, not the
  page, so it could not be honoured.
- Fingerprinting (renderer, `farble.js`): canvas (`toDataURL`, `toBlob`, `getImageData`,
  OffscreenCanvas), WebGL `readPixels` and audio (`getChannelData`, `copyFromChannel`,
  `getFloatFrequencyData`) get a small deterministic variation seeded by a random session
  seed and the site's host; `hardwareConcurrency` reads 2..real. Strict adds a generic WebGL
  vendor/renderer and 4 processors. Wrapped functions keep native-looking `toString`. Not
  covered: workers, fonts, screen, user agent.
- UI: the toolbar shield shows the state (shield with a check / struck through) and a badge with
  the page's blocked count; its panel has the Shields up/down switch, the receipt, "Advanced
  controls" (remembered) with the five per-site controls, "Use default settings", and a
  Reload prompt after a change (changes apply from the next load). Settings > Privacy: Shields
  defaults, Shields down list, sites with their own Shields (reset each).
- Runtime-verified by `scripts/shields-qa.ps1` (Z1-Z13).

## D-034 — Shields panel like Brave's, Forget me, filter lists (2026-12-10)
The Shields panel follows Brave's menu and its controls.
- Panel (`veil-ui/src/site_info.rs`), top to bottom: site icon, host, "Shields are UP / DOWN for
  this site" and a large switch; the page's blocked count, which unfolds the list of blocked
  hosts; "Advanced controls" (remembered) with icon rows: Trackers & ads (count chip + drop-down
  Off / Standard / Aggressive), Upgrade connections to HTTPS, Block scripts, Block
  fingerprinting (drop-down), Cookies (drop-down: the cross-site policy of Settings or Block all),
  Forget me when I close this site; Filter lists and Global settings buttons; the hint to turn
  Shields down; then the connection and the site's permissions. Drop-downs unfold inside the
  panel (no menu outside its occlusion rect). Unlike Brave, the fingerprinting row has no list:
  VEIL does not record fingerprinting attempts, so it shows none.
- Forget me (`privacy.shields.forget_sites`, the page host without `www.`, covers subdomains):
  the UI checks after every tab change which listed sites are still open in normal windows
  (`veil-ui/src/forget.rs`) and sends `EngineCommand::ForgetSite { storage, host, origins }`
  for each one that closed. The engine (`veil-cef/src/forget.rs`) deletes the cookies whose
  domain is the site, a subdomain or a parent domain (cookie visitor with delete) and runs
  DevTools `Storage.clearDataForOrigin` (all storage types) for `http(s)://host`, `www.` and
  every origin the UI saw open, through any live view of the context (queued until one exists).
  The first check (3 s after start) forgets listed sites that are not open, which covers VEIL
  quitting with a site open; with session restore the site's tabs come back and are forgotten
  when closed. Private windows are skipped (their data dies with them).
- Filter lists: the host loads the bundled lists and `<user data>/filters/*.txt` except
  `privacy.shields.disabled_lists`, plus `privacy.shields.custom_filters` (one rule per entry,
  at most 2000, 2048 bytes each) as one more list, again on a background thread whenever those
  settings change (a newer load overtakes an older one). Settings > Shields (new section; the
  Shields items moved there from Privacy) lists every list with its rule count and a switch,
  "Open folder" for the user's lists, and the custom filters (add / remove). The panel's Filter
  lists button opens that page scrolled to the lists.
- Runtime-verified by `scripts/shields-qa.ps1` (Z1-Z20).

## D-035 — New tab page customization like Brave's (2026-12-10)
The new tab page gets a Customize dialog modelled on Brave's.
- The Customize button of the Home page opens a dialog over the page
  (`veil-ui/src/browser_window/shell/view/ntp_customize.rs`): sections Background, Search, Top
  sites, Clock, Cards on the left, their options on the right. Every change goes to the settings
  at once, so the page behind is the preview. Escape (through `shell_escape`, the window's Stop
  path), the close button or a click outside closes it.
- Settings (`new_tab`): `show_background` (the choice is kept while hidden), two new
  backgrounds `color` (`#rrggbb`, twelve swatches offered) and `gradient` (one of
  `NTP_GRADIENTS` = 8 built-in gradients, painted with GPUI's linear gradient; the design gate
  allows gradients in this file only for this user-chosen background), `show_search`,
  `search_engines` (engines offered by the field's engine button, the default engine always
  included) and `search_engine` (the field's engine), `show_top_sites`, `top_sites`
  (Frequent: Essentials then most visited; Favorites: top-level bookmarks), `top_site_rows`
  (1-2), `hidden_sites` (hosts removed with the tile's ×, "Restore all" in the dialog),
  `home_clock`, `clock_format` (Automatic from Windows' `sShortTime`, 12-hour, 24-hour),
  `show_stats`, `show_recent`. All validated in `NewTabSettings::validated`.
- Text drawn on a plain colour or gradient takes dark or white ink from the colour's
  lightness.
- Search field engine: with a non-default engine chosen, Enter and Shift+Enter search there and
  no suggestions are shown (they come from the default engine, D-020).
- Stats card: requests blocked in normal windows since the count started, kept in
  `<profile>/blocked-stats.txt` (`total=` and `since=` only, written at most every 5 s, off the
  UI thread; `veil-ui/src/blocked_stats.rs`), the time saved as an estimate at 50 ms per blocked
  request (labelled "estimate"), and this session's count. Private windows never count. "Reset"
  in the Cards section deletes the file. Brave's bandwidth figure is not shown: VEIL cannot
  know the size of a request it never made.
- Not done: Brave's news feed and sponsored images (no network content on the new tab page).
- Runtime-verified by `scripts/ntp-qa.ps1` (N1-N10).

## D-036 — Page translation, on this computer by default (2026-12-10)
Translation works like Brave's, with a choice: VEIL translates on the computer by default, with
Google Translate as an option.
- Engine: Bergamot (the Firefox Translations engine), npm `@browsermt/bergamot-translator`
  0.4.9 (MPL-2.0), bundled unmodified in `assets/translate/` (worker, wasm, `translator-worker.js`;
  `assets/translate/LICENSE.md` with their SHA-256) and copied to `<exe>/translate/` by
  `xtask bundle`. Verified inside VEIL's sandboxed renderer with today's Mozilla models (the
  2022 wasm loads the 2026 `base-memory` models; English to Italian, `scripts/translate-qa.ps1`).
- Models: Mozilla's public Firefox Translations registry. `scripts/translate-catalog.ps1`
  turns its `models.json` into the compiled-in `crates/veil-translate/catalog.json` (one model
  per direction, "Release Desktop" before "Release"; 113 models). Languages without a direct
  model go through English (two models, Bergamot pivoting). A pack is downloaded only when the
  user asks for a translation that needs it ("Download and translate", the bubble names it and
  its size), gunzipped, the model checked against the catalog's SHA-256, kept in
  `User Data\Translate Models\<from>-<to>\` (shared by profiles), listed with its size and
  removable in Settings > General.
- `crates/veil-translate` (no UI, no engine): catalog, `plan` (direct or via English),
  language names, `normalize` (BCP 47 to model codes), `detect` (`whatlang` on a text sample,
  the page's `lang` when the text is unclear or for traditional Chinese), verified download.
- Engine side (`veil-cef/src/translate.rs`): a hidden engine view (Alloy, child of a never-shown
  window of VEIL's) loads `veil-translate://engine/engine.html` in an in-memory request context
  of its own, the only context with a handler for the scheme; it can load nothing else. The page
  drives Bergamot's web worker; jobs run one at a time, a newer job for a tab drops the older
  one, texts go in batches of 16 and each batch is written into the page as it arrives. The view
  starts on the first translation and closes with the last tab (CEF must not shut down with it
  open).
- Page side: `translate_page.js` (compiled in) runs in the tab's main frame through VEIL's
  renderer handler: `detect` (declared language and up to 4 000 characters of text), `collect`
  (text blocks; a block of inline-only content is sent as HTML with numbered inline elements),
  `apply` (text nodes, and the page's original inline elements rebuilt around the translated
  text, so links keep their listeners), `restore`. Skipped: scripts, styles, code, form fields,
  `translate="no"`, `.notranslate`, editable content.
- UI: after a web page loads (setting "Offer to translate pages", default on) the page's
  language is detected; when it is not the target language (default: Windows' display
  language, not the regional format), not on the never lists and translatable, the 文A button
  shows in the address field (accent colour while translated). Its bubble: the two languages as
  tabs, what Translate needs and does, progress for the download and the translation, Show
  original, Never translate <language>, Never translate <site>, Settings. Settings > General >
  Translation: offer, Translate with (On this computer / Google Translate), Translate into
  (Windows or any target language), Language packs, Never translate lists.
- Google Translate (option): Translate opens Google's translation proxy for the page's address in
  the same tab; the bubble says Google receives the address and content.
- Not done: translating frames other than the main frame, text added after the translation
  (pages that load more content), automatic translation without asking, translating selected
  text. Detection and offer run for the main frame only.
- Runtime-verified by `scripts/translate-qa.ps1` (T1-T6).

## D-037 — Chrome polish after review: downloads bubble, welcome tab, settings order, more lists (2026-12-10)
Changes after a review of 0.4.5.
- **Downloads.** There are no toasts for downloads, bookmarks or undo. A download that starts or
  finishes shows a small card next to the Downloads button for 4.5 s; clicking it opens the
  bubble. The Downloads button opens a bubble anchored to it, not the page. The bubble lists
  recent downloads with progress, pause/resume, cancel, open and show in folder. It has "Open
  folder" and "Show all downloads" (the page); Ctrl+J still opens the page. The button shows
  progress while downloading and a dot for unseen downloads.
  Files: `browser_window/downloads_bubble.rs`, `downloads/api.rs`.
- **Welcome.** The first-run flow is the `veil://welcome` page in a tab of the browser window,
  not a separate window. Finishing, skipping or closing the tab marks it done.
- **New tab page.** "Jump back in" is removed, together with its setting. The stats card is one
  row.
- **Address bar.** The field is a pill with a filled background. A bigger fill and an accent
  ring show focus. The placeholder names the search engine. Enter uses the typed text when the
  suggestion list is stale (`omni_accept_typed`).
- **Settings.** The order is General (startup, home, search), Appearance, Toolbar & sidebar,
  Tabs & Spaces, New tab page, Privacy & security, Shields, Languages, Profiles, Motion,
  Shortcuts and About. The Search and Security pages were merged into General and Privacy.
  Sections are titled cards. Motion Studio's shortcut card was removed from Appearance.
- **Site icons.** These are kept per site on disk (`favicons.rs`) so lazily restored tabs and
  top sites show them (SECURITY §5).
- **Ad blocking.** Measured with adblock.turtlecute.org:
  - EasyList and EasyPrivacy alone: 64 % (83/130).
  - Adding the uBlock filters, uBlock Privacy and the AdGuard DNS filter (all GPL-3.0, bundled
    data, 10.8 MB in total): 89 % (116/130).
  - Parsing on the background thread rose from 0.1 s to 0.45 s.
  - Still missed: scriptlet-based ads (YouTube video ads), some first-party hosts of large
    platforms (TikTok and Yandex ad APIs, a few Yahoo hosts) and the tester's dynamic-ad
    cosmetic test.

## D-038 — Protected content (DRM) is opt-in; Chromium's component updater runs only then (2026-12-11)
Found: Chromium's component updater runs in this CEF build. A fresh profile downloaded
Widevine, OptimizationHints, OnDeviceHeadSuggestModel, Subresource Filter and other components
from Google within minutes. SECURITY.md claimed it was absent. Chosen: everything off by
default; Widevine only after the user agrees.

Measured (release, `scripts`-style runs on the second monitor, local test page over
`http://localhost`; `file://` pages never get Widevine):
- `--disable-component-update`: a fresh profile fetched nothing in 3 minutes. A Widevine
  downloaded earlier is then **not registered** (`requestMediaKeySystemAccess` →
  `NotSupportedError`), so "updater off, keep Widevine" is not possible.
- Updater on: Widevine works (VP9 / WebM configuration). H.264 and AAC are not available at all
  in this CEF build (`canPlayType` empty), independent of DRM.

Decision:
- **Setting** `privacy.protected_content` (default off), Settings > Privacy & security >
  Protected content (DRM). Read once at start (`apps/veil-desktop` reads the profile's
  settings before CEF starts); a change shows "Restart now", which starts VEIL again with
  `--veil-wait-pid=<pid>` (the new process waits up to 30 s for the old one, so CEF's process
  singleton does not swallow it) and closes the windows through the normal path (session
  restored).
- **Off**: `--disable-component-update` (no component downloads). Renderers get
  `--veil-drm-off`; a Proxy around `Navigator.prototype.requestMediaKeySystemAccess` reports
  Widevine requests (`veil.drm` → `EngineEvent::ProtectedContentRequested`). The page still gets
  Chromium's own answer. The UI shows a toast with a "Settings" action, at most once per site
  per session (many pages probe DRM without playing anything).
- **On**: the component updater runs, with optional features off
  (`veil-cef/src/protected.rs` `OPTIONAL_FEATURES`: optimization guide / hints, on-device
  omnibox models, segmentation). Measured over 10 minutes on a fresh profile: OptimizationHints
  and OnDeviceHeadSuggestModel no longer arrive; Widevine arrives about 4 minutes after start;
  the rest still arrives (~62 MB crx cache in all): CRLSet, PKI metadata, Subresource Filter,
  File Type Policies, SSL Error Assistant, Safety Tips, WasmTtsEngine (23 MB), ActorSafetyLists,
  hyphenation, Zxcvbn, MEIPreload. Trimming those needs their feature names verified (open).
- Files: `veil-cef/src/protected.rs`, `engine.rs` (switches), `farble.rs` (hook), `client.rs`
  (message), `win.rs` (`wait_for_exit`), `process.rs` (`--veil-wait-pid`);
  `veil-ui/src/protected_content.rs`, Settings item `ProtectedContent`.
- Runtime check (release, second monitor, fresh profile, local Widevine test page): off → page
  gets `NotSupportedError`, toast "Protected video is off." with Settings → Settings > Privacy &
  security; switch on → "Restart now" → old process exits (~9 s), new one starts with
  `--veil-wait-pid`, logs "component updater on", restores the session; Widevine arrives ~3 min
  later and the test page gets `DRM:ok` without another restart. Netflix itself not tried.
- Fixed on the way (pre-existing): `toast::bounds` clipped the page at the bottom right while the
  Renaissance shell draws toasts bottom-centre (black hole at the right, toast possibly under
  the page over web content). Bounds now follow the same placement as `render`.

## D-039 — Tab sleep keeps busy pages awake and reacts to memory pressure (2026-12-11)
Context: sleeping a tab (D-022) discards it: the renderer goes away and the page reloads from
its address on return, losing playback, calls and typed text. The "audible tabs stay awake"
rule existed in the UI but no engine ever sent `AudioStateChanged` (CEF's AudioHandler takes the
audio away from the speakers, so it cannot be used to observe), so music and video tabs slept
after 30 minutes. Camera / microphone and typed text were not considered at all. And the only
trigger was the idle timer, however low memory was.

Decision:
- **Engine contract**: `AudioStateChanged` is now sent; new `MediaCaptureChanged { capturing }`
  and `TypedInputChanged { typed }`. Only changes are sent; no addresses or text.
- **Sound and typed text** (`veil-cef/src/activity.rs`): a fixed script in every http(s) and file
  frame, before page scripts, that only listens (capture-phase listeners on `window` for
  `playing`/`pause`/`ended`/`emptied`/`volumechange`, trusted `input`, and `visibilitychange`).
  It replaces nothing a page can see (unlike the DRM Proxy, D-038), so it is not detectable and
  adds no fingerprint. Audible = a media element playing, not muted, volume > 0. Typed = an
  edited text field / textarea / contenteditable that still holds text (re-checked on input and
  when the page is hidden; buttons, checkboxes and the like do not count). The frame sends its
  bits in `veil.activity`; the browser ORs all frames of a view and drops a frame's bits when it
  starts a new document or is detached, and a view's when its renderer ends.
- **Camera / microphone**: `DisplayHandler::on_media_access_change`.
- **UI** (`veil-ui/src/organise.rs`): a view with any of the three neither sleeps nor archives.
- **Memory pressure**: each tick reads Windows' memory load (`GlobalMemoryStatusEx`); at
  ≥ 85 % the sleep threshold becomes 5 minutes (a shorter setting stays, "Never" stays never;
  exceptions and the keep-awake rules still apply). No new setting; the Settings description
  says so.
- **Private windows** still never sleep tabs: the engine frees a private window's in-memory
  storage when its last view closes, so sleeping every tab would sign the user out.
- Default threshold stays 30 minutes (Edge: 2 hours; waking reloads the page, so shorter would
  cost the user scroll positions and page state more often).

Not covered (PARTIAL): Web Audio (games, some players), media elements never put in the
document (`new Audio()`), media inside shadow trees; a typed search box keeps its tab awake until
it is emptied or the page navigates (conservative). A visible "sleeping" style in the tab list
and an audible icon are open.

Runtime check (debug + `ui-test-hooks`, second monitor, local test pages, fake capture device):
tabs Audio (playing), Form (10 characters typed), Mic (microphone allowed), Plain a, Plain b
(active); clock skewed 60 min: the tick slept only Plain a; after emptying the form the next tick
slept Form too. Memory pressure (`VEIL_TEST_MEMORY_LOAD=90`, setting 60 min, clock skewed 10 min):
both idle background tabs slept, VEIL processes 9 → 6, private bytes 357 → 296 MB (about 30 MB per
minimal page, debug build); clicking a sleeping tab reloads it.

## D-040 — The browser is renamed Unlisted (2026-12-11)
Decision: VEIL becomes **Unlisted**. Scope:
- Everything users see says Unlisted: window titles, pages, installer, Start menu, app icon
  (new mark: three offset bars, cream on near-black), README, GitHub repositories.
- Internal pages use `unlisted://` (`veil-core/src/routes.rs` `SCHEME`); the old `veil://` is
  still parsed (`LEGACY_SCHEME`), so bookmarks, history and restored sessions keep working, and
  is rewritten to `unlisted://` when a tab opens it. Internal page titles are always the
  route's own (an old session may hold "Welcome to VEIL").
- User data moves once, automatically, from `%LOCALAPPDATA%\Veil` to `%LOCALAPPDATA%\Unlisted`.
- Internal code names stay for now (crates `veil-*`, `VEIL_*` environment variables, the
  repository folder): nobody outside the code sees them; renaming them is a separate change.
- Files: `Unlisted.exe`, `Unlisted.dll`, `Unlisted-Setup-<ver>-x64.exe`, install folder
  `Programs\Unlisted`. Setup run over a VEIL install replaces it in one rollback-safe step
  (files, shortcuts, uninstall entry, default-browser registration). The default-browser
  registry names stay `VEIL`/`VEILHTML`: Windows ties the user's choice to them.
- Data move (`veil-core/src/data_dir.rs`): once at startup; if an old instance holds the folder
  or the move fails, the old folder is used for that session and the move is retried at the
  next start; if both folders exist the new one wins and the old one is left alone;
  `VEIL_USER_DATA` skips it.
- Updates: the client reads `typemap/unlisted-releases`. `typemap/veil-releases` is NOT renamed
  (a GitHub redirect would hand VEIL asset URLs it refuses): it stays as a bridge and
  `xtask release --publish --bridge` publishes each release to both repos, so installed VEIL
  copies update to Unlisted. Same signing key and manifest names.
- User agents: `Unlisted-Updater`, `Unlisted` (suggestions), `Unlisted-Translate`.

## D-041 — "Nero" is the design language of Unlisted (2026-12-11)
Decision: after three sober concepts (Graphite / Editorial / Integrated) were dropped, "Nero"
(`docs/DESIGN_SYSTEM.md`, from an HTML prototype not kept here) is the design: black-based,
for everyone, rich purposeful motion, vertical AND horizontal tabs as equals, deep live
customization (black variant, accent incl. from wallpaper, wallpapers incl. own photo, radius,
density, clock style, motion speed). Signature: "the bar", one accent capsule on a spring that marks
the active tab (and selection elsewhere), with a soft accent glow.
- Tokens: `veil-design/src/nero.rs`; shell tokens `shell/tokens.rs` (`with_nero`); settings
  `[nero]` in `veil-core/src/settings.rs`. Nero is the first preset and the fallback theme.
- The Phase-2 design gate (`assets::tests::gate_two_design_system`) now enforces Nero rules: the
  bar glow is the one NAMED coloured-shadow exception and radii come from `veil_design::nero`.
- Chrome animates, the page (native HWND) resizes in one step. Reduced motion (user setting or
  Windows "Show animations") makes every Nero animation instant (`motion::nero_speed`).


## D-042 — Optional account sign-in with end-to-end encrypted sync (2026-12-13)
Decision: a user who CHOOSES to can sign in with an unlisted mail address (`name@unlistd.xyz`
or the other free domains; a bare name means `@unlistd.xyz`) to keep the profile's settings,
bookmarks and history in the account. Nobody is asked to sign in; signed out, the browser makes no
new connection.
- Server: the unlisted mail API (`https://unlistd.xyz/mail/api/v1`): `/auth/login` (+ TOTP or
  recovery code), `/auth/logout`, `/auth/session`, and the new `/browser-sync` (GET → `{revision,
  updatedAt, data}` / 404; PUT `{baseRevision, data}` → `{revision}` / 409 with `revision`; DELETE;
  blob ≤ 4 MiB). Client rules mirror the desktop mail app: session cookie by hand, `Origin` +
  `X-Requested-With: private-mail`, never follow redirects, problem bodies, `Retry-After`.
- Transport: `veil_update::winhttp::request` (new general form of the updater's WinHTTP code: any
  method, caller's headers/body, redirect policy NEVER, raw response headers) instead of a new HTTP
  stack; TLS validation stays with Windows. Debug-only `VEIL_ACCOUNT_API` for a loopback server.
- Crypto (`veil-account/src/crypto.rs`): key = Argon2id(password, SHA-256("unlisted-browser-sync/v1|"
  + lower-case address), 64 MiB, t=3, p=1, 32 bytes) at sign-in; blob = `UNLSYNC1` + 24-byte nonce +
  XChaCha20-Poly1305(zstd(JSON)), AAD = magic + address. Key and cookie in Windows Credential Manager
  (`Unlisted/account/<profile id>`), never the password; `account.json` holds only non-secret state.
  A copy that does not decrypt (password changed through recovery) is a distinct problem: sign in
  again with the current password, or replace the account copy with this device's data.
- Payload v1 (`payload.rs`), each section only when synced: settings (all user choices except
  `settings_sync::LOCAL_ONLY`: account choices, spaces, onboarding, picture path, skipped update,
  filter-list file names), bookmarks with folders, history (90 days, ≤ 20 000 pages). A device that
  does not sync a category carries the account's section over unchanged. A newer payload version
  stops syncing instead of being overwritten.
- Merge (pure, tested): settings last writer wins on the time the synced settings last changed;
  bookmarks union by a stable random `sync_id` (new column, set by a trigger) with later `modified`
  winning, tombstones for deletions (cascade to unchanged children, changed ones move to the top),
  duplicates (same URL in the same folder, same folder name in the same parent) folded into the
  oldest; history union by URL (later visit, larger count — counts are not added, so repeated syncs
  never inflate them) minus deletion records (SHA-256 of the URL, never the URL) and cleared ranges.
  Deletion records exist only while signed in (`sync_meta.tracking`) and are erased at sign-out.
- Schedule: pull + merge at sign-in and ~10 s after startup; local changes checked once a minute
  (`sync_stamp`, one cheap query) and sent at most once a minute; push at exit with a 2 s bounded
  wait; "Sync now". 409 → read, merge, retry (×4); offline → backoff 30 s … 15 min; 401 → stop and ask
  to sign in again.
- UI service `veil-ui/src/account.rs` (status, sign_in, submit_second_factor, cancel_sign_in,
  sign_out, sync_now, replace_server_copy, observe); the page and sign-in dialog are
  `settings/account_page.rs`.

## D-043 — Nero takes the website's base: Navy, the Unlisted accent, the dock (2026-12-13)
Decision: the browser takes the look of the project's website as its base, improved rather than
rebuilt. Nero stays the design language (D-041); its defaults move to the site's (`DESIGN_SYSTEM.md` §13).
- Defaults: black Navy (new, first; pages darker than the frame like the site's screen), accent
  Unlisted #80A7EA (new, first), new tab background Ambient (new), corners 14 (page radius 18).
  The old blacks, accents and wallpapers stay as choices; saved settings load unchanged.
- The bar sits inside its tab (side: left edge; top: bottom edge, 40 % wide), glow 55 %; the top
  light carries an accent glow. Our pages use the site's buttons and chapter counters; the new tab
  page's foot is the site's dock ("trackers blocked N", "customize").
- Design gate (`assets::tests::gate_two_design_system`): two more NAMED coloured shadows, the dock's
  ping ring (`shell/view/ntp.rs`) and the settings rail's copy of the bar glow (`settings/view.rs`).
- Settings → Account is the page for D-042; "Get a free address" opens the site's register page in
  a tab only when clicked.

## D-044 — Scenes: one choice sets the whole look (2026-12-16)
The browser needed a stronger visual side out of the box: a main palette, a set of photographs and
revised animations.
- A **scene** (`veil_core::scenes`) is a photograph plus the window tone, the accent and the mode
  that go with it. Twelve: nine dark, three light. The first, Ridge, is the look of a new profile.
  Each part can still be changed alone afterwards. Saved looks of existing profiles are kept.
- **Palette**: four deep tones lead the list, made in OKLCH at the same lightness steps: Tide
  (default), Moss, Dusk, Ember, each with a light version. Graphite and the older ones stay.
- **Photographs** are bundled (12 files up to 3840 x 2400, about 16 MB), never downloaded: the new tab page keeps
  making no connection. Only photographs published on Unsplash before 5 June 2017 are used, because
  those are CC0; the later Unsplash licence forbids collecting photographs into a similar service, which
  a wallpaper picker could be argued to be. Sources and dates: `assets/scenes/LICENSE.md`.
- **Text on photographs**: the image is measured where the clock and the small text sit and darkened
  (or lightened) there by just what is missing: 3:1 behind the clock, 4.5:1 behind the rest. A test runs
  every scene. The flat 25 % wash over the user's own photo is gone.
- The **welcome** is the photograph over the whole page; it moves aside for the choices. Order: look,
  tabs, import, search and default browser. One main button per step, always at the same place.
- The generated backgrounds are under "More backgrounds" in Customize; Settings lists the scenes.
- Review of the first version: the photographs looked soft, the names under the favourites and the
  page's centring were wrong, the space tile ("P") repeated the profile. Photographs are now
  resampled with Lanczos (`fast_image_resize`) to the exact pixels they cover; Ridge and Dusk are other,
  sharper photographs and Cape replaces Above.
- Design gate: named exception for the black shade under white text on photographs
  (`nero_look.rs`, `onboarding/view.rs`).

## D-045 — Photographs that change by themselves, from Wikimedia Commons (2026-12-16)
Twelve photographs become familiar quickly: more choice, and another one without doing anything.
- **Source**: Unsplash's API rules forbid wallpaper apps that replicate it and Pexels' forbid wallpaper
  apps; both need a secret key, which a public program cannot keep. Wikimedia Commons needs no key and
  has free licences. Only CC0 photographs are used (published there from Unsplash before June 2017).
- **A catalogue picked by hand, not a live search**: searching at run time brought people, insects and
  telescope pictures among the landscapes, and the search API is often "too busy". The candidates (about
  1,200) were collected with the API, looked at one by one, and 633 kept, all wider than 3840 px, in nine
  topics, each with its tone, accent and brightness. The list and 288 x 180 copies are compiled in
  (4.3 MB); the photographs are downloaded. New ones come with new versions.
- **Rotation** (`veil_core::photos::Rotation`): four unseen ones are kept ready, the next page image is
  made ahead, so a new tab opens on it at once. None comes back before all were shown; then the half
  shown longest ago is fetched again. Past 12 downloads an hour, or offline, the kept copies go round.
- **Off until chosen** (no unsolicited request), in the welcome, Settings or Customize. A dark window
  skips the brightest photographs, a light one the darkest. The window follows the photograph's colours
  unless the user picks their own.

## D-046 — Dark, not black; the space button off; one frame for our pages (2026-12-16)
The dark tones read as black on most screens, and the interface had a number of small faults. Aim: a dark palette
that is not too dark and fits a browser.
- **Tones**: all but OLED are remade in OKLCH, one ladder per family (frame .260 / page .300 / selected .372 for the
  main palette; .236 / .276 / .346 for Navy and Graphite; .216 / .248 / .318 for Neutral, Warm and Cool). A first
  try at .300 / .348 / .424 was taken back as too light. Names and saved choices stay; OLED is for who wants black.
  Navy is no longer darker inside than outside.
- **Wallpapers** made by the browser are drawn on the tone instead of on fixed near-black.
- **Space button**: the rule "shown when there are two spaces" showed an initial that
  looked like a second profile picture. Now a setting, off. Spaces switch with Alt+1 to Alt+9, Ctrl+K and from Settings.
- **Interface errors fixed**: see DESIGN_SYSTEM §16.
