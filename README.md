# Unlisted

Unlisted is a web browser for Windows 11 x64 with privacy settings on by default. Pages are
rendered by Chromium, embedded through CEF (Chromium Embedded Framework). Everything around the
page (tabs, address bar, menus, settings, the new tab page) is native code written in Rust with
GPUI, the UI framework from the Zed editor. This repository holds the source of version 0.8.1.

The browser was called VEIL until 0.4.6. Crate names (`veil-*`), environment variables
(`VEIL_*`) and a few file formats still use the old name. Internal pages moved from `veil://` to
`unlisted://`; old bookmarks and sessions still open.

## Download

Installers are published at https://github.com/typemap/unlisted-releases/releases. The setup file
is `Unlisted-Setup-<version>-x64.exe`. It installs for the current Windows user only, needs no
administrator rights and downloads nothing during install.

The installer is not code-signed. Windows SmartScreen will say "Windows protected your PC" and
"Unknown publisher". Choose "More info", then "Run anyway". Updates are verified with an Ed25519
signature instead (see "Updates" below).

## What it does

### Privacy defaults

- No telemetry, analytics or crash upload. Every connection the browser makes on its own is
  listed below and in `docs/SECURITY.md`.
- Chromium's sandbox stays on. The browser refuses to start without it, and refuses switches
  such as `--no-sandbox`, `--disable-web-security` or remote debugging (`FORBIDDEN_SWITCHES` in
  `crates/veil-cef/src/process.rs`).
- Chromium's component updater is off by default, so a fresh profile downloads nothing from
  Google. It is turned on only together with protected content (DRM), see below.
- HTTPS-only mode, DNS over HTTPS, third-party cookie blocking and WebRTC IP protection, grouped
  in Standard and Strict presets or set one by one.
- Private windows (Ctrl+Shift+N) use an in-memory request context and are separate from each
  other.
- Search suggestions go only to the selected engine (DuckDuckGo by default), carry only the typed
  text, and are never sent from private windows or for text that looks like an address or a
  file path. They can be turned off.

### Blocker and Shields

- Ads and trackers are blocked with adblock-rust and five bundled lists: EasyList, EasyPrivacy,
  uBlock filters, uBlock filters Privacy and the AdGuard DNS filter. Lists can be switched off,
  your own list files can be added to a folder, and custom rules can be typed in Settings.
- Network rules and element hiding (`##`) are applied. Scriptlets and procedural filters are not
  run, so YouTube's video ads, for example, are not blocked.
- The lists are updated only with a new browser build. The browser never fetches them.
- Shields is a per-site panel behind the shield icon in the address bar: trackers and ads (off,
  standard, aggressive), HTTPS upgrade, block scripts, fingerprinting protection (off, standard,
  strict), cookies, and "Forget me when I close this site". One switch turns all of it off for a
  site that breaks.
- The HTTPS upgrade loads `http://` addresses as `https://` and falls back to `http://` for the
  rest of the session if HTTPS fails. Certificate errors are never bypassed.
- The Privacy Receipt (`unlisted://privacy`) lists what was blocked on which site. It is kept in
  memory only and stores host names, not full addresses.

### Fingerprinting protection

A fixed script runs in each frame before page scripts. It adds a small deterministic variation to
canvas readouts (`toDataURL`, `toBlob`, `getImageData`, OffscreenCanvas), WebGL `readPixels` and
audio data, seeded by a random per-session seed and the site's host. `hardwareConcurrency` reports
a value between 2 and the real count. Strict mode also reports a generic WebGL vendor and renderer
and 4 processors. Not covered: workers, fonts, screen and the user agent string.

### Forget me

Sites on the Forget me list lose their cookies and site storage (all storage types, through
DevTools `Storage.clearDataForOrigin`) when their last tab closes. A check 3 seconds after start
also clears listed sites that are not open, which covers quitting with the site still open.

### Tabs and windows

- Tabs at the side (left or right) or on top. The sidebar collapses to a rail, and compact mode
  hides the sidebar and toolbar until the pointer reaches the edge, down to a window that shows
  only the page.
- Spaces keep groups of tabs apart (Alt+1..9). Essentials stay visible in every space. Pinned
  tabs can go in folders.
- Tab sleep: background tabs unused for 30 minutes (configurable) release their renderer and
  reload when selected. Tabs playing sound, using the camera or microphone, or holding typed text
  stay awake. When Windows memory load reaches 85 %, the threshold drops to 5 minutes.
- Archive: unpinned tabs not selected for a day (configurable) are closed and kept in
  `unlisted://archive`, searchable by title and address.
- Split view (Ctrl+Alt+S): two tabs side by side or stacked, with a draggable divider.
- Command bar (Ctrl+K): commands, open tabs, bookmarks, history and settings.
- Separate profiles, each with its own cookies, history, bookmarks and settings. Each profile is
  its own process and Chromium root folder, so several can be open at once.

### Reader mode

Ctrl+Alt+R (or F9) shows an article as plain text. The page's current document is read with CEF
`Frame::GetSource` and parsed in `crates/veil-reader` with the html5ever tokenizer. Nothing is
fetched again or sent anywhere. Text only: no images, video or tables.

### Translation

Pages are translated on the computer with Bergamot, the engine used by Firefox Translations. A
language pack is downloaded from Mozilla's public model storage the first time it is needed, after
the browser asks, and checked against a SHA-256 compiled into the browser. Languages without a
direct model go through English. Google Translate can be chosen instead in Settings; Google then
receives the page address.

### Look

Twelve bundled photographs, each with a window tone, an accent and a mode that go with it. Everything
can also be set on its own: dark and light modes, ten tones, accents, corner radius, density, five
clock styles, backgrounds drawn on the computer, a picture of your own, a theme editor and animation
settings (including none).

"New photos" shows another photograph in each new tab, every hour or every day, from a list of 633
CC0 photographs on Wikimedia Commons (`assets/photos/catalog.tsv`) in nine topics. It is off until you
choose it, because these are downloaded: Wikimedia then sees your IP address and which photographs are
fetched. Private windows never download any. With any other background nothing is downloaded for the
new tab page.

### Account sync (optional)

Signing in is optional and nobody is asked to. Signed out, the account code makes no connection.

You can sign in with an Unlisted mail address (`name@unlistd.xyz`; the mail service is
https://github.com/typemap/unlisted-mail) to keep settings, bookmarks and history (last 90 days,
at most 20 000 pages) in the account. Each category can be switched off.

How it works (`crates/veil-account`, D-042 in `docs/DECISIONS.md`):

- At sign-in a 32-byte key is derived on the computer with Argon2id (64 MiB, t=3, p=1) from the
  password and the address.
- The synced data is compressed with zstd and encrypted with XChaCha20-Poly1305. The server
  stores only this blob.
- The key and the session cookie are kept in Windows Credential Manager. The password is not
  stored.
- Syncs happen at sign-in, about 10 s after startup, at most once a minute when something
  changed, at exit, and on "Sync now".

What the server sees: the address, the password during the login request (as for webmail), the
IP address, the session, when syncs happen and the size of the blob. It cannot read the synced
data. If the password is reset through account recovery, the old copy can no longer be decrypted;
the browser then offers to replace it with the data on the computer.

### Also included

History and bookmarks (Ctrl+H, Ctrl+D), downloads (Ctrl+J), find in page (Ctrl+F), a task manager
with memory and CPU per browser process (Shift+Esc), clearing browsing data (Ctrl+Shift+Del), site
permissions with a prompt you answer once or remember, Chromium's developer tools docked in the
window, and a first-run setup page.

## Known limits

- H.264 and AAC do not play. This CEF build has no proprietary codecs. Sites that offer VP9 or
  AV1 (YouTube, for example) work; sites that serve only MP4 video do not.
- Protected content (DRM, Widevine) is off by default. Turning it on in Settings > Privacy &
  security lets Chromium's component updater contact Google (about 62 MB of components on first
  run). Netflix has not been tested.
- Windows 11 x64 only. Other platforms are not built or tested.
- The installer is not code-signed.
- No extensions, no password manager, no form autofill.
- The interface is in English only.
- Import from other browsers (bookmarks and history only) and default-browser registration exist
  but are not finished.
- Screen readers and display scaling above 100 % have not been tested properly.
- Reader text cannot be selected or copied.
- Translation covers the main frame only, and not text a page adds after it was translated.

## Connections the browser makes on its own

From `docs/SECURITY.md`, sections 4 and 9. Nothing else is sent.

| What | When | Where |
|---|---|---|
| Update check | At startup and every 24 h if "check for updates" is on (default), or on request | `api.github.com/repos/typemap/unlisted-releases/releases/latest`, then the manifest and signature assets on github.com |
| Update download | Only after you click Update | the installer asset of the same release |
| Search suggestions | While typing, if on (default) | the selected engine's suggest endpoint only |
| Translation packs | Only after you ask for a translation whose pack is missing | `storage.googleapis.com` (Mozilla's Firefox Translations models) |
| Google Translate | Only if chosen instead of on-device translation | `translate.google.com`, with the page address |
| New tab photographs | Only once "New photos" is chosen as the background, when a new tab opens or you ask for another one | `upload.wikimedia.org` |
| Account sync | Only while signed in | `https://unlistd.xyz/mail/api/v1` |
| Chromium components | Only with protected content (DRM) turned on | Google's component update servers |

Update, suggestion, translation and photograph requests go through WinHTTP with a fixed User-Agent
(`Unlisted-Updater`, `Unlisted`, `Unlisted-Translate`, `NewTabPhotos`), no cookies and no identifiers. Account
requests (`Unlisted-Browser`) carry only the session cookie, set by hand, and never follow
redirects. The installer and uninstaller make no connections at all.

## Building from source

### Requirements

- Windows 11 x64.
- Rust stable with the MSVC target (`x86_64-pc-windows-msvc`). The workspace uses edition 2024.
  0.8.1 was built with Rust 1.100.1. There is no `rust-toolchain` file.
- Visual Studio 2022 Build Tools with the "Desktop development with C++" workload, including
  "C++ CMake tools for Windows" (`scripts/dev.ps1` uses the CMake and Ninja that come with it).
- A Windows SDK (installed with the workload; `rc.exe` is used to brand the executable).
- About 400 MB of disk for the CEF distribution, plus several GB for `target/`.

Pinned versions: `cef =158.1.0` (CEF 158.0.7, Chromium 158.0.8127.108), `gpui =0.2.2` and
`adblock =0.13.6`. GPUI is vendored in `vendor/gpui` with a few patches, listed in
`vendor/gpui/VEIL_PATCHES.md`.

### CEF

You do not download CEF by hand. On the first build the `cef-dll-sys` build script fetches the
minimal CEF binary distribution for the pinned version from https://cef-builds.spotifycdn.com and
extracts it into `CEF_PATH`. `scripts/dev.ps1` sets `CEF_PATH` to `%LOCALAPPDATA%\veil-dev\cef`
unless it is already set, so the download happens once per CEF version and is shared between
checkouts.

### Commands

Run every cargo command through `scripts/dev.ps1`. It loads the MSVC environment
(`vcvars64.bat`), puts Visual Studio's CMake and Ninja on `PATH` and sets `CEF_PATH`.

```powershell
scripts/dev.ps1 cargo check --workspace
scripts/dev.ps1 cargo xtask bundle             # debug build, assembled in dist/debug/
scripts/dev.ps1 cargo xtask bundle --release   # release build in dist/release/
scripts/dev.ps1 cargo xtask installer          # dist/Unlisted-Setup-<version>-x64.exe
scripts/dev.ps1 cargo test -p veil-core        # tests, per crate
```

Then start `dist/debug/Unlisted.exe`.

Always start the browser from `dist/`, never from `target/`. `Unlisted.exe` is CEF's
`bootstrap.exe` with the Unlisted icon and version resource. It creates the Windows sandbox and
loads `Unlisted.dll`, which holds all the browser code. Started any other way, the sandbox is
missing and the browser exits.

`cargo xtask installer` builds a release bundle first. `--debug` packs the debug bundle and
`--fast` uses zstd level 3 instead of 19. Details are in `docs/INSTALLER.md`.

In PowerShell, quote `--` when passing arguments through:
`scripts/dev.ps1 cargo clippy -p veil-ui '--' '-D' 'warnings'`.

### Test scripts

`scripts/` also contains runtime QA drivers (`shields-qa.ps1`, `translate-qa.ps1`,
`reader-qa.ps1` and others). Most need a debug build with the `ui-test-hooks` feature; see the
header of `scripts/veil-test.ps1`. They start an isolated test instance with its own profile and
post input only to that instance's windows. `scripts/verify-sandbox.ps1` checks the integrity
level and token of every running browser process. `scripts/measure.ps1` measures memory and CPU of
the process tree as described in `docs/PERFORMANCE.md`.

## Repository layout

```
apps/veil-desktop      Unlisted.dll entry point (RunWinMain), data folder paths, filter list loading
apps/veil-installer    GPUI setup and uninstaller, per-user and offline, SHA-256 checked zstd payload
crates/veil-engine     UI <-> engine contract: EngineCommand, EngineEvent, ids; no CEF types
crates/veil-cef        CEF backend: handlers, views, request filter, Shields, fingerprinting, Forget me
crates/veil-core       Pure model: tabs, routes, omnibox, settings schema, profiles, interface layout
crates/veil-ui         GPUI interface: windows, sidebar and toolbar, settings, library, downloads, NTP
crates/veil-design     Design tokens, themes and presets (data only)
crates/veil-motion     Springs, easing and animation tokens
crates/veil-privacy    Content blocker on adblock-rust, plus a compact host set for plain host rules
crates/veil-storage    SQLite worker: history, bookmarks, sessions, archive, site permissions
crates/veil-reader     Reader mode article extraction (html5ever tokenizer, no DOM)
crates/veil-translate  Translation model catalog, language detection, verified pack download
crates/veil-suggest    Search suggestion requests and parsing
crates/veil-import     Bookmark and history import from Chromium-family browsers and Firefox
crates/veil-platform   Windows default-browser registration (HKCU only)
crates/veil-update     Update check, download and Ed25519 verification over WinHTTP
crates/veil-account    Optional account sign-in and end-to-end encrypted sync
xtask/                 cargo xtask: bundle, installer, icon, keygen, release
vendor/gpui            GPUI 0.2.2 with local patches
assets/                Filter lists, fonts, icons, brand mark, Bergamot translation engine
tests/fixtures/        Local HTML pages used by the QA scripts
scripts/               Dev environment, QA drivers, measurement and sandbox checks
docs/                  Architecture, decisions, security, installer, performance, design notes
```

`docs/ARCHITECTURE.md` covers the process model, threads and window composition (CEF browsers are
child HWNDs under GPUI's DirectComposition surface). `docs/DECISIONS.md` records why things are
the way they are, numbered D-001 to D-043. `docs/SECURITY.md` is the security inventory.

## Updates

The browser checks `typemap/unlisted-releases` on GitHub at startup and every 24 hours, unless the
check is turned off in Settings > About. It asks before downloading anything.

Each release carries `veil-update.json` (version, file name, size, SHA-256, notes) and
`veil-update.json.sig`, a raw Ed25519 signature over the exact manifest bytes. The verifying key
is compiled into the browser (`PUBLIC_KEY` in `crates/veil-update/src/lib.rs`). The browser
rejects:

- a missing or bad signature,
- a version that is not strictly newer (no downgrade or replay),
- asset URLs outside `https://github.com/typemap/unlisted-releases/releases/download/`,
- an installer whose size or SHA-256 differs from the signed manifest.

The verified installer is then started in update mode (`--update --wait-pid <pid> --launch`). It
waits for the browser to exit, installs with rollback on failure and starts the new version. It
never terminates processes.

The private signing key is not in this repository. `cargo xtask keygen` creates one outside the
repository, and `cargo xtask release` signs a release and checks the signature against the
compiled-in public key before publishing. A build with a different public key will not accept
official updates, and installed official builds will not accept updates signed with another key.

`typemap/veil-releases` still receives each release, so copies installed under the old name can
update.

## Licence

The project's own code is under the Mozilla Public License 2.0, see `LICENSE`. "Unlisted" and the
logo are not covered by it: if you distribute a modified build, give it another name and icon.

Third-party components keep their own licences:

| Component | Licence | Where |
|---|---|---|
| Chromium and CEF | BSD-style (Chromium bundles many more third-party licences) | downloaded at build time, not in this repository |
| GPUI 0.2.2 (vendored) | Apache-2.0 | `vendor/gpui/LICENSE-APACHE` |
| Bergamot Translator 0.4.9 | MPL-2.0 | `assets/translate/LICENSE.md` |
| EasyList, EasyPrivacy | GPL-3.0 or CC BY-SA 3.0 | `assets/filters/LICENSE.md` |
| uBlock filters, uBlock filters Privacy, AdGuard DNS filter | GPL-3.0 | `assets/filters/LICENSE.md` |
| Inter, Geist, Geist Mono, Hanken Grotesk, IBM Plex Mono | SIL Open Font License 1.1 | `OFL.txt` in each `assets/fonts/` folder |
| New tab photographs | CC0 1.0 | `assets/scenes/LICENSE.md`, `assets/photos/README.md` |
| Phosphor icons | MIT | `assets/icons/phosphor/LICENSE` |
| Rust crates | their own licences | see `Cargo.lock` |
