# VEIL Security

Security requirements are release blockers. VEIL makes no claim of security parity with
Chrome, Firefox or Brave.

## 1. Process isolation
| Control | Status | Notes |
|---|---|---|
| Renderer sandbox | IMPLEMENTED (verified 2026-12-08, `scripts/verify-sandbox.ps1`) | Renderers + storage service: Untrusted + restricted token. GPU: Low + restricted. Browser broker: Medium (by design). |
| Network service sandbox | OPEN (S-2) | Runs Medium, unsandboxed — Chromium's current Windows default. Evaluate enabling. |
| External extension sources | OPEN (S-1) | Chromium scans `HKLM/HKCU\Software\Google\Chrome\Extensions` for externally installed extensions. Must be disabled (Phase 3). |
| Refuse to run unsandboxed | IMPLEMENTED | Null `sandbox_info` → fatal message, exit 3. |
| Forbidden switches | IMPLEMENTED | `FORBIDDEN_SWITCHES` in `veil-cef/src/process.rs` (no-sandbox, single-process, disable-web-security, cert-ignore, remote debugging, user-data-dir, load-extension, ...). Exit 2. |
| Site isolation | UNVERIFIED | Chromium default (site-per-process) — not altered. |
| Remote debugging | IMPLEMENTED (off) | `remote_debugging_port = 0`, switches forbidden. DevTools only as local in-process window. |
| Extra Chromium switches | IMPLEMENTED | Every addition needs an entry here; a unit test (`process::tests`) checks none of VEIL's own switches is in `FORBIDDEN_SWITCHES`. `BROWSER_SWITCHES` (`veil-cef/src/state.rs`): `--disable-component-extensions-with-background-pages` (2026-12-11): Chromium's built-in extensions with a background page or service worker are not loaded. In this CEF build that is only "Gemini in Chrome" (`admccjkmockfdflocgggjfgdacdodkdf`), which no VEIL feature uses and whose service worker started an extension renderer at every launch (~20 MB, PERFORMANCE.md 2026-12-11). Nothing is weakened: no sandbox, isolation or certificate behaviour changes; the PDF viewer (no background page) is still loaded and was checked to render a PDF. Dynamic switches (D-038, `protected.rs`): `--disable-component-update` unless Protected content is on, `--disable-features=` optional-component features. |

## 2. Privileged interfaces (IPC)
* No `CefMessageRouter`, and no JavaScript binding or custom scheme that web content can
  reach. Web content has **no** path to privileged VEIL APIs. The one custom scheme and the one
  native function (page translation, D-036, below) exist only in VEIL's own hidden engine view.
* UI→engine is a typed enum (`EngineCommand`); there is no string-eval channel.
* `GetPageSource` (reader mode, D-030) returns the main frame's serialized document to the UI
  process (CEF `Frame::GetSource`: no script runs in the page, nothing is fetched again). The
  HTML is only tokenized by `veil-reader` (html5ever tokenizer, no DOM, no script, no styles,
  input capped at 4 MB) and turned into plain text; it is never rendered, stored or logged
  (the log line carries the byte count only).
* Dev-only UI test hooks (`ui-test-hooks` Cargo feature, off by default, `compile_error!` in
  release builds): when `VEIL_TEST_STATE` is set, UI structure (overlay kinds, focus owner, ids,
  pending engine menu count; no page content, URLs or typed text) is written to that local
  file. No IPC, no network, not reachable from web content.
* Content blocker storage (2026-12-11): plain `||host^` rules are kept in a compact host set
  next to adblock-rust's engine (`crates/veil-privacy/src/hosts.rs`, `split.rs`); a host-set
  hit is passed to the engine as a matched blocking rule, so exceptions, `$important`,
  `$badfilter` and redirects decide as before. Blocking decisions are unchanged (equivalence
  test over 656 748 requests from the bundled lists, 0 differences); no new network access.
  `adblock` is pinned `=0.13.6` because the split replays its token selection: before updating
  it, run `cargo test -p veil-privacy --release -- --ignored`.
* Shields (D-033) add three one-way paths into pages, none of which a page can call:
  * Element hiding: the browser process runs a fixed script in a frame
    (`Frame::ExecuteJavaScript`) that adds one constructed style sheet of
    `selector{display:none!important}` rules. Selectors come from the local filter lists only;
    ones containing `{`, `}` or `/*` are dropped and the CSS text is passed as an escaped
    string literal, so a list cannot inject script or other CSS. Generic rules need the frame's
    markup: `Frame::GetSource` as for reader mode, scanned in memory for `class`/`id` values
    only, never stored or logged.
  * Fingerprinting protection: the renderer process handler evaluates a fixed script
    (`crates/veil-cef/src/farble.js`, compiled in) in each new frame context before page
    scripts. Inputs are two numbers (a per-session seed and the strict flag); no page data
    leaves the renderer.
  * Tab activity (D-039, `crates/veil-cef/src/activity.rs`): a fixed script in each http(s)
    and file frame only adds capture-phase event listeners (media play/pause, trusted `input`,
    `visibilitychange`); it defines or replaces nothing pages can see. It sends the browser two
    bits per frame (sound playing, typed text present) in `veil.activity`, never text,
    addresses or element data. Camera / microphone use comes from Chromium.
  * The renderer learns the per-site fingerprinting levels from the `veil-fp` switch at launch
    and from `veil.fp` process messages sent by the browser process only (renderers ignore
    every other message name). Payload: the session seed and `host=level` pairs; it holds no
    URLs or browsing data. The seed is random per session, never stored or sent.
* Page translation on this computer (D-036):
  * The `veil-translate` scheme is registered in every process (standard, secure, fetch and
    CORS enabled) but has a handler only in the request context of the hidden engine view: an
    in-memory context created for it alone. Elsewhere the scheme has no handler, so a page that
    navigates to or fetches `veil-translate://...` gets an error. The handler serves only the
    five bundled engine files (`<exe>/translate/`, fixed names) and
    `models/<from>-<to>/<file>` from the language pack folder, with the key and file name
    validated (lowercase letters and `-`/`_` for the key, `[A-Za-z0-9._-]` and no leading dot
    for the file, one path segment each): no traversal, nothing else on disk.
  * The engine view loads `veil-translate://engine/engine.html` only: its request handler
    refuses every navigation and every resource request of another address, so the engine page
    and its worker cannot reach the network. No popups. Its window is a never-shown top-level
    window of VEIL's own; it closes with the last tab.
  * The renderer adds `veilEngineReply(json)` to that page's main frame only (by its URL). A
    call becomes a `veil.tr.engine` process message that only the engine view's client
    handles; a tab's client ignores it, so a page that somehow got the function could not use it.
  * In a tab, the browser process sends `veil.tr.page [op, job, payload]` (op one of `detect`,
    `collect`, `apply`, `restore`); the renderer evaluates the compiled-in
    `crates/veil-cef/src/translate_page.js` with it in the main frame's context and replies
    with `veil.tr.page.reply`. The payload is JSON built by the browser process. The script runs
    in the page's own JavaScript world, so the page can see it and influence what it collects:
    the worst a page can do is translate itself badly. Translations are written back as text
    nodes and the page's own original elements only: no markup, element or attribute from the
    translation output is ever inserted (the output is parsed into an inert `<template>`).
    Limits: 4 000 text blocks and 400 000 characters per page.
  * Page text goes from the tab's renderer to the browser process, to the engine page and back,
    in memory only: never written to disk, logged or sent anywhere.
* Future internal pages (settings, new tab if web-rendered) must use a custom scheme
  with an allow-listed, validated message set, reviewed against this document.

## 3. Transport
Certificate validation: Chromium default, never bypassed (no `on_certificate_error`
override that continues). Proxies: NOT IMPLEMENTED.
* HTTPS upgrade (Shields, D-033, on by default): a main-frame `http://` address is requested
  as `https://` (also after an `http://` redirect). Not upgraded: `localhost`, IP addresses,
  single-label names, `.local`/`.internal`, sites set to no upgrade, and, for the rest of the
  session, a site whose HTTPS failed or that redirected its own `https://` page to `http://`.
  When the upgraded load fails (any error, certificate errors included) the `http://` address
  is loaded instead: the fallback is the plain page the user asked for, never a page with a
  bypassed certificate check. With HTTPS-only mode on (Strict), Chromium's own upgrade and
  warning page apply and Shields do not upgrade.

## 4. Browser-initiated network connections
Goal: zero connections that the user did not cause. Inventory (to be verified with a
packet capture of an idle session in Phase 3):

| Source | Status |
|---|---|
| VEIL telemetry / analytics / crash upload | None exist. No `crash_reporter.cfg` is shipped (xtask removes it). |
| Chromium component updater | **Off by default** (D-038, `--disable-component-update`; measured: a fresh profile fetches nothing in 3 minutes). Only when the user turns on Settings > Privacy & security > **Protected content (DRM)** and restarts does Chromium contact Google's component update servers: Widevine CDM (about 4 minutes after start) plus Chromium's other components (CRLSet, PKI metadata, Subresource Filter, File Type Policies, SSL Error Assistant, Safety Tips, WasmTtsEngine, ActorSafetyLists, hyphenation, Zxcvbn, MEIPreload; ~62 MB on first run), then periodic update checks. Optimization hints and on-device omnibox models are turned off by feature switch. |
| Variations, Safe Browsing | Not observed — UNVERIFIED by capture (`Variations` and `Safe Browsing` folders exist in a fresh profile). |
| Search suggestions (`veil-suggest`) | IMPLEMENTED, on by default (`settings.search_suggestions`, Settings > Search > "Show search suggestions"; the user can turn it off, and the first-run last step, "You are all set", shows the same switch next to the engine choice, with the line saying what is sent). While typing in the address bar or the new-tab search box, 120 ms after the last keystroke, one HTTPS GET goes to the selected built-in engine's suggest endpoint (see below) carrying only the typed text as the query. Never sent: in private windows; for text that looks like an address (URLs, host names, IPs, `localhost`), a file path, a `scheme:` prefix, an e-mail-like word, `veil://` input, or text over 100 characters; when the setting is off. Transport: WinHTTP (shared with the updater), https only, no cookies, no authentication, no referrer, User-Agent exactly `Unlisted`, 2 s timeout, response capped at 64 KiB, strict OpenSearch JSON parse (anything else is dropped), superseded requests are discarded. Nothing is cached or stored. |
| Filter-list updates | NOT IMPLEMENTED (Phase 3; user-controlled). |
| Shields (D-033, D-034, D-037) | None. Lists are read from disk (bundled: EasyList, EasyPrivacy, uBlock filters, uBlock Privacy, AdGuard DNS filter, see `assets/filters/LICENSE.md`; the user's folder; custom rules typed in Settings), updated only with a new VEIL build; the HTTPS upgrade and its fallback only change the address of a navigation the user started; Forget me deletes local data only (cookie store and DevTools `Storage.clearDataForOrigin`, both inside the browser). |
| Suggest endpoints (only the selected engine is contacted) | DuckDuckGo `https://duckduckgo.com/ac/?q=`, Google `https://suggestqueries.google.com/complete/search?client=firefox&q=`, Bing `https://api.bing.com/osjson.aspx?query=`, Brave `https://search.brave.com/api/suggest?q=`, Startpage `https://www.startpage.com/osuggestions?q=`, Ecosia `https://ac.ecosia.org/autocomplete?q=`, Qwant `https://api.qwant.com/api/suggest/?q=`, Kagi `https://kagi.com/api/autosuggest?q=`. The engine sees the typed text and the user's IP address, as it would for a search. |
| Page translation (D-036) | Only after the user asks, in the translate bubble, for a translation whose language pack is not on the computer ("Download and translate"; the bubble names the pack and its size first). Then, for each missing model, three or four HTTPS GETs to `https://storage.googleapis.com/moz-fx-translations-data--303e-prod-translations-data/...` (Mozilla's public Firefox Translations model storage; the paths are compiled into `crates/veil-translate/catalog.json`): the gzipped model, lexical shortlist and vocabularies. WinHTTP shared with the updater, https only, no cookies, no authentication, User-Agent exactly `Unlisted-Translate`. The model is checked against the SHA-256 in the compiled-in catalog before it is used. Mozilla's storage sees the user's IP address and which language pair is downloaded; the pages translated are never sent. Translating itself makes no connection. With "Translate with: Google Translate" (not the default), Translate opens `https://translate.google.com/translate?sl=auto&tl=<lang>&u=<page address>` in the tab: Google receives the page's address and loads and translates the page, as with any visit to Google Translate. Detecting a page's language is local (`whatlang`) and makes no connection. |
| New tab photographs from Wikimedia Commons (`veil-ui/src/online_photos.rs`, D-045) | **None unless the user chooses "New photos"** as the background (the welcome, Settings > New tab page, or Customize); off by default. From then on HTTPS GETs to `https://upload.wikimedia.org/wikipedia/commons/thumb/...` only, for photographs listed in the compiled-in catalogue (`assets/photos/catalog.tsv`; no search, no list is fetched). One at a time, started when the user chooses "New photos", its topics or the light or dark mode, asks for a photograph, or opens a new tab page in a normal window, until four unseen ones are ready: at least 8 s apart, at most 12 an hour besides those asked for one by one; on an error 5 s, 10 s, 20 s, then not before the next new tab page, with waits doubling up to an hour (or what `Retry-After` says). Private windows never start one. WinHTTP shared with the updater, https only, redirects never followed, no cookies, no authentication, no referrer, User-Agent exactly `NewTabPhotos/1.0 (https://unlistd.xyz)` (the contact Wikimedia asks for; the same for everyone). An answer is kept only if it is a JPEG at least 1920 wide and at most 24 MB; it is decoded by the Rust `image` crate in the browser process. Wikimedia sees the user's IP address, which photographs are fetched and when. Copies stay in the profile's `Photos` folder (at most 40 files, 160 MB), with the list of those shown. |
| Installer / uninstaller (`VEIL-Setup-*.exe`, `uninstall.exe`) | None. Fully offline: the whole bundle is embedded; no update check, no download, no telemetry (see §7). |
| VEIL update check / download (`veil-update`, D-021) | Only when `settings.updates.auto_check` (default on) at startup and every 24 h, or on an explicit Check for updates; the installer download only after the user clicks Update. Exactly the connections in §9. |
| Unlisted account sync (`veil-account`, D-042) | **None unless the user signs in** (Settings > Account; nobody is asked to). Signed out — the default — the account code makes no connection at all. Signed in, HTTPS to `https://unlistd.xyz/mail/api/v1` only: `POST /auth/login` (address, password, optional TOTP or recovery code, device label "Unlisted browser") at sign-in; `GET`/`PUT /browser-sync` at sign-in, about 10 s after startup, when something synced changed (checked once a minute, at most one send a minute), at exit if a change is pending (the exit waits at most 2 s), and on "Sync now"; `DELETE /browser-sync` and `POST /auth/logout` at sign-out. What is sent besides the login request: the session cookie `__Host-pm_session` (set by hand, no cookie jar), `Origin: https://unlistd.xyz`, `X-Requested-With: private-mail`, User-Agent exactly `Unlisted-Browser`, and the sync blob — `UNLSYNC1` + 24-byte nonce + XChaCha20-Poly1305(zstd(JSON)), key = Argon2id(password, SHA-256("unlisted-browser-sync/v1\|" + address), 64 MiB, t=3, p=1) derived on this computer, so the server stores only ciphertext and never the key (the password reaches the server only in the login request, as for webmail). The blob holds, per category the user left on: the synced settings (not file paths, spaces, update or onboarding state, filter list file names, nor the account choices), all bookmarks with folders, history of the last 90 days (≤ 20 000 pages), and deletion records (random bookmark ids, SHA-256 of deleted history URLs, cleared time ranges). Private windows keep no history and are never included. Transport: WinHTTP (shared with the updater), certificate validation by Windows, redirects never followed (the cookie cannot reach another host), WinHTTP's own cookies and authentication off; responses capped at 8 MiB, blobs at 4 MiB. Debug builds only: `VEIL_ACCOUNT_API` (https, or http to loopback) points it at a test server. The server sees the user's IP address, the session, when syncs happen and the blob size. |

## 5. Local data
* Logs: `User Data/veil.log` (VEIL) and `engine.log` (CEF, warnings+). URLs are not
  logged at `info` level.
* Private contexts: in-memory request context, dropped when the last private view
  closes. OS artifacts (pagefile, crash dumps, DNS cache), downloads and third-party
  observers are outside VEIL's control.
* Tab archive (D-022): unpinned tabs unused for `tabs.archive_after` (default 24 h) move to
  the profile database (`archive` table: URL, title, space, times; at most 10 000 rows).
  Never for private windows. Clearing history also clears the archive (all time) or its
  rows archived in the chosen range. Archive and sleep log lines carry no URLs.
* Import from other browsers (`veil-import`, D-020), only on explicit user action:
  reads, from the user's own profile directories, Chromium-family `Bookmarks` (JSON) and
  `History` (SQLite) (Chrome, Edge, Brave, Vivaldi, Opera) and Firefox `profiles.ini` +
  `places.sqlite`. Databases are copied to a temp dir, read there and the copy is deleted;
  the source files are never written. Passwords, cookies, logins, payment data and
  extensions are never opened. Only http/https URLs are kept (history capped at the 20 000
  most recent). Nothing is sent anywhere; no network code is involved.
* New tab photographs (D-044): compiled into the browser (`assets/scenes`); showing, changing or rotating them daily makes no connection. The online ones (D-045) are in §4.
* New tab backgrounds (D-028): generated on the computer from the theme colours; nothing is
  downloaded. "Your picture" stores only the file path in settings and reads the file (PNG, JPEG,
  WebP, at most 40 MB) where it is, when the page is shown; it is not copied or sent.
* Site icons (D-037): the icon a page announced is kept per site in
  `<profile>/veil/favicons/<host>.icon` (raw pixels; the host only, never a path or URL) so tabs
  restored without loading and top-site tiles show it. Written from what pages already
  downloaded, never fetched for this; private windows never write it. Clearing history deletes
  the folder.
* New tab customization (D-035): colours and gradients are painted locally; Favourites tiles
  read the local bookmarks. The stats card's all-time count is two numbers in
  `<profile>/blocked-stats.txt` (count and start date, no sites or URLs; private windows never
  count). The field's engine button changes only which built-in engine a search typed there
  goes to, and turns suggestions off while it is not the default engine. No network request.
* Page translation (D-036): language packs are kept in `User Data\Translate Models\<from>-<to>\`
  (shared by every profile; they hold no personal data), with an `ok` marker holding the model's
  checksum; Settings > General > Language packs shows their size and removes them. The
  never-translate languages and sites are settings. Which pages were translated is not recorded.
* Reader mode (D-030): the extracted article is kept in memory for the tab while it stays on
  the same URL; nothing is written to disk. Reader typography choices are settings.
* Account (D-042), only while signed in: the sync key (Argon2id output, 32 bytes) and the
  session cookie are one generic credential of the Windows user in Credential Manager, target
  `Unlisted/account/<profile id>` (protected by Windows for that user; the password is never
  stored). `<profile>/veil/account.json` holds only the address, the last revision, sync times
  and change fingerprints. The profile database gains a random `sync_id` and a `modified` time
  per bookmark (always) and, only while signed in, deletion records: bookmark ids, SHA-256 of
  deleted history URLs (never the URL), cleared time ranges; kept 90/180 days. Signing out
  deletes the credential, `account.json` and every deletion record; bookmarks, history and
  settings stay on the computer.

## 6. Engine updates
Procedure (each Chromium security release):
1. Check https://cef-builds.spotifycdn.com/index.html and cef-rs releases for a matching `cef` crate.
2. Bump the exact pin in `Cargo.toml`, `cargo update -p cef -p cef-dll-sys`.
3. `scripts/dev.ps1 cargo xtask bundle --release`, check the sandbox (`scripts/verify-sandbox.ps1`)
   and run the unit tests and the runtime QA scripts in `scripts/`.
4. Record the versions in the release notes and the About page.
VEIL's own updates (separate from this engine pin bump): §9.

## 7. Installer (`apps/veil-installer`, details in `INSTALLER.md`)
Per-user, `asInvoker` manifest: never elevates, never writes outside the user's profile
and `HKEY_CURRENT_USER`. Makes no network connections. Never terminates processes: if VEIL
runs from the target folder it asks the user to close it.

What it writes (install):
| Where | What |
|---|---|
| `%LOCALAPPDATA%\Programs\VEIL\` (default; user may pick another folder, a `VEIL` subfolder is appended) | the bundle, `uninstall.exe` (the installer without payload), `veil-install.ini` (marker: product, version, date) |
| `%LOCALAPPDATA%\Programs\.VEIL-setup-<pid>`, `.VEIL-previous-<pid>` | transient staging / previous version during an install; removed before it finishes |
| Start menu `Programs\VEIL.lnk`; optionally `Desktop\VEIL.lnk` | Shell Link shortcuts to `veil.exe` |
| `HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\VEIL` | DisplayName, DisplayVersion, Publisher, DisplayIcon, InstallLocation, InstallDate, EstimatedSize, UninstallString, NoModify, NoRepair |

Not written by the installer: no file associations and no `StartMenuInternet`/
`RegisteredApplications` browser registration (that is done by the browser itself, only when
the user asks, see §8), no services, no scheduled tasks, no firewall rules, nothing in
`HKLM`. The uninstaller removes the §8 keys if present.

Integrity: the payload's SHA-256 (in the exe footer) is verified before anything is
written, zstd's content checksum is checked at the end of extraction, and every path in
the package index is validated (relative, no `..`, no drive letters, no ADS, no device
names) so a damaged or crafted package cannot write outside the install folder.

Uninstall deletes the install folder only if it contains `veil-install.ini` and
`veil.exe` and is not a drive root or a well-known shared folder; removes shortcuts only
when they point into that folder; deletes the uninstall key. `%LOCALAPPDATA%\Veil\User
Data` (profile) is deleted only when the user ticks "Also delete my browsing data"
(unticked by default). The uninstaller runs from a copy in `%TEMP%\VEIL-uninstall-<pid>`
so the install folder can be removed; that copy is deleted after exit by a hidden
`powershell.exe -Command "Wait-Process ...; Remove-Item ..."` (best effort).

Not code-signed: no certificate is available, so SmartScreen shows "Windows protected
your PC / Unknown publisher" for downloaded copies. The version resource names no company.

## 8. Default browser and command-line addresses (D-020)
**Registry writes** (`veil-platform::default_browser::register`, only when the user asks,
`HKEY_CURRENT_USER` only, never `HKLM`, no elevation):
| Key | Content |
|---|---|
| `Software\Classes\VEILHTML` | ProgID (`URL Protocol`, `DefaultIcon`, `shell\open\command` = `"veil.exe" --single-argument %1`) |
| `Software\Clients\StartMenuInternet\VEIL` | `DefaultIcon`, `shell\open\command` = `"veil.exe"`, `Capabilities` (name, description, icon, `URLAssociations` http/https, `FileAssociations` .htm .html .pdf, all -> `VEILHTML`) |
| `Software\RegisteredApplications` value `VEIL` | -> `Software\Clients\StartMenuInternet\VEIL\Capabilities` |

Then `SHChangeNotify(SHCNE_ASSOCCHANGED)`. Registering never makes VEIL the default: Windows
11 only lets the user choose, on its Default apps page (`ms-settings:defaultapps?registeredAppUser=VEIL`,
opened with `ShellExecuteW`). `status()` reads the current http handler from
`IApplicationAssociationRegistration` (read-only). `unregister()` deletes exactly these keys and
the value; the uninstaller calls it. Tests and the installer test mode use suffixed names
(`VEIL-Test...`, env `VEIL_PLATFORM_TEST_SUFFIX`), never the real keys.

**What a command line can do.** Once VEIL is the default browser any web page or document can
make Windows start `veil.exe <link>`; a second launch while VEIL runs is relayed by CEF's process
singleton (`on_already_running_app_relaunch`) to the running instance, which parses it with the
same code as the first launch (`veil-cef::launch`):
* Switches (`-...`) are ignored, never forwarded; the `--single-argument` form makes everything
  after it one address, so a link with spaces or quotes cannot add switches.
* Only `http`, `https`, `file` (local paths become `file://`) and allowlisted `veil://` routes
  are opened, as new foreground tabs of a normal (never private) window. `javascript:`, `data:`,
  `blob:`, `ftp:`, `view-source:`, `about:`, other schemes and plain words (which would become
  a search) are dropped; at most 32 addresses of at most 8 KiB, control characters rejected.
* The second process exits without starting a browser; the relayed command line cannot change
  the running instance's flags, profile or sandbox. Forbidden switches still abort a *first* launch.
* A relayed launch brings a window to the front (the user clicked a link). The hand-off itself
  makes no network request; opening the address is an ordinary navigation the user caused.
* Profiles (D-032): `--veil-profile=<id>` picks a profile folder. The id must be `[a-z0-9-]`
  (at most 32) and listed in `profiles.toml`, or the launch stops; it is read before
  `--single-argument` only, so a link can never choose a profile or a folder. Each profile is a
  separate Chromium root (own cookies, site data, cache, and VEIL settings and databases); no
  data is shared between profiles except the user filter lists. Opening a profile from the UI
  starts `veil.exe` locally (no network). Deleting one removes its folder after checking its
  instance lock; the first profile cannot be deleted from the UI.

## 9. Updates (`crates/veil-update`, D-021, D-040)
Installers are published to the public repository `typemap/unlisted-releases`. No credential ships
in Unlisted (none is needed to read a public repo).
Copies installed before the rename (VEIL <= 0.4.6) still query `typemap/veil-releases`: that repo is
kept as a bridge, and `xtask release --publish --bridge` publishes each Unlisted release there too
(same signing key, same manifest names), so VEIL finds the update, installs Unlisted in its place
and the data folder moves on Unlisted's first start (see docs/INSTALLER.md).

**Connections** (WinHTTP: Windows' TLS stack, certificate validation and proxy settings; cookies and
authentication disabled; no other connection exists):
1. `GET https://api.github.com/repos/typemap/unlisted-releases/releases/latest`: at startup and then at
   most every 24 h, only when `updates.auto_check` is on, or on an explicit "Check for updates".
2. `GET` of the release assets `veil-update.json` and `veil-update.json.sig` (github.com, redirected
   by GitHub to its asset CDN). Asset URLs are accepted only below
   `https://github.com/typemap/unlisted-releases/releases/download/`.
3. `GET` of the installer asset, only after the user clicked Update.

**What is sent**: the request line, `Host`, `Accept`, and the fixed header `User-Agent: Unlisted-Updater`
(no browser version, OS build, profile, install id, language or cookie). GitHub sees the user's IP
address, as any web server does. Nothing else is uploaded. With `auto_check` off Unlisted makes no
update connection at all.

**Integrity** (nothing from the network is trusted without the key):
- `veil-update.json` = `{version, file, size, sha256, notes, min_version?}`; `veil-update.json.sig` =
  raw 64-byte Ed25519 signature over the exact manifest bytes. The verifying key
  (`veil_update::PUBLIC_KEY`) is compiled into Unlisted; the signing key never enters the repository.
- Rejected: bad or missing signature, malformed fields, installer file names that are not a plain
  `.exe` name, a version that is not strictly newer (no downgrade or replay of old releases), a
  `min_version` above the running version (reported as "install X first").
- The installer is streamed to `%LOCALAPPDATA%\Unlisted\updates\<file>.part`; its length and SHA-256 are
  checked against the signed manifest, a mismatching file is deleted, only a verified file is renamed
  to `<file>`. Responses are size-capped (manifest 64 KiB, API JSON 4 MiB, installer = signed size).
- Only https URLs are fetched (plus http to loopback for the `VEIL_UPDATE_FEED` QA override, which
  still requires a valid signature); WinHTTP does not follow https to http.
- Applying: VEIL starts the downloaded setup as `--update --wait-pid <pid> --launch` and closes its
  windows (session saved). Setup waits for VEIL's processes to exit (timeout, then an error screen;
  nothing is ever terminated), installs transactionally (rollback) and starts the new VEIL.
  Residual risk: between download and launch the file sits in the user's profile, where code running
  as the same user could replace it; such code could already modify VEIL's own files.
- Authenticode: the installer is still unsigned (no certificate); VEIL relies on the Ed25519
  signature. SmartScreen warnings for manual downloads remain.

**Key handling**: `cargo xtask keygen` writes the private key (32-byte seed, hex) to
`%APPDATA%\VEIL Release\update-signing.key`, outside the repo, and refuses to overwrite it. Back it up
offline: without it no further updates can be signed for installed copies (they would need a manual
reinstall of a build carrying a new public key). A leaked key allows signing malicious updates:
rotate by publishing a release signed with the old key that embeds the new public key.
`cargo xtask release` signs and self-verifies with the compiled-in key before it prints (or, with
`--publish`, runs) `gh release create`.
