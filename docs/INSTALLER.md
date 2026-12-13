# Unlisted Setup (Windows installer)

`apps/veil-installer` — one self-contained, offline `.exe` with a GPUI interface in the browser's
monochrome style (D-018), plus the uninstaller (the same binary without payload).
What it writes and why it is safe: `SECURITY.md` §7.

## Build
```
scripts/dev.ps1 cargo xtask installer            # release bundle -> dist/Unlisted-Setup-<version>-x64.exe
scripts/dev.ps1 cargo xtask installer --debug    # debug bundle   -> dist/Unlisted-Setup-<version>-x64-debug.exe (tests)
scripts/dev.ps1 cargo xtask installer --fast     # zstd level 3 instead of 19 (quick iteration)
scripts/dev.ps1 cargo xtask icon                 # regenerate assets/brand/unlisted.ico (+ unlisted-mark.svg)
```
`installer` runs `bundle` first (which also gives `Unlisted.exe` the icon and version
resource), builds `veil-installer` in release, packs `dist/<profile>/` and writes
`stub + payload + footer`. Excluded from the payload: `*.pdb`, `*.lib`, `*.exp`, `*.ilk`,
`*.log`, `CMakeLists.txt`, `archive.json`, `crash_reporter.cfg`.

## Layout
```
Unlisted-Setup.exe = [veil-installer.exe][zstd payload][64-byte footer]
footer  = payload offset u64 | payload length u64 | SHA-256 of payload | reserved | "VEILSFX1"
payload = zstd (level 19, 128 MiB long-distance window, content checksum) of
          "VEILPAK1" | version | entry count | total bytes | (path, size)* | file bytes*
```
Format code: `apps/veil-installer/src/format.rs` (shared with xtask via `#[path]`). The magics
keep the VEIL-era spelling (D-040): invisible, and a setup only ever reads its own footer.

Install folder:
```
%LOCALAPPDATA%\Programs\Unlisted\   Unlisted.exe, Unlisted.dll, libcef.dll, ..., locales\, filters\,
                                    uninstall.exe, unlisted-install.ini
```

## Flow
- **Welcome**: location (default `%LOCALAPPDATA%\Programs\Unlisted`, *Change…* opens the native
  folder picker; a picked folder not named Unlisted gets an `Unlisted` subfolder), required/available
  space, *Create a desktop shortcut* (on), *Start Unlisted when setup finishes* (on).
  An existing install (uninstall entry or default folder with marker) turns this into
  **Update / Reinstall** in place; the location is then fixed and the desktop option
  reflects whether our desktop shortcut exists.
- **Update from VEIL** (the browser's old name, up to 0.4.6; D-040): when no Unlisted install
  exists but a VEIL one does (VEIL's uninstall entry `...\Uninstall\VEIL` -> `InstallLocation`,
  else `%LOCALAPPDATA%\Programs\VEIL`; valid only with VEIL's marker `veil-install.ini`
  `product=VEIL` **and** `veil.exe`), Welcome shows **Update VEIL to Unlisted**; the location is
  fixed to the folder next to VEIL's (`...\Programs\VEIL` -> `...\Programs\Unlisted`), the desktop
  option is on when VEIL's desktop shortcut exists. The install is the normal transaction, plus:
  before the commit VEIL's folder is renamed aside (`.VEIL-replaced-<pid>` next to it; a file in
  use fails the whole install with **Close VEIL to continue**, nothing changed; any later failure
  renames it back). After Unlisted's shortcuts and entry are written: VEIL's shortcuts
  (`VEIL.lnk`, Start menu and desktop, only those pointing to VEIL's `veil.exe`) and VEIL's
  uninstall entry (only when its `InstallLocation` names that folder) are removed, a
  default-browser registration that starts VEIL's exe is re-pointed to `Unlisted.exe`
  (same ProgID, so the user's default choice survives), and the aside folder is deleted
  (warning on the Done screen if it cannot be). VEIL's browsing data
  (`%LOCALAPPDATA%\Veil\User Data`) is not touched: Unlisted moves it on its first start
  (`veil_core::data_dir`). If both Unlisted and VEIL are installed, Unlisted is updated in place
  and VEIL removed the same way.
- **Checks before anything is written**: folder valid and either empty or an Unlisted install;
  no process runs from it (nor from VEIL's folder when replacing VEIL; else **Close Unlisted /
  VEIL to continue** with *Try again*; nothing is ever terminated); free space ≥ package + 64 MB.
- **Installing**: SHA-256 verification (6 %), extraction with byte-accurate progress and the
  current file (92 %), then shortcuts + uninstall entry. Files go to a staging folder beside
  the target, which is renamed into place only when complete; an existing version is moved
  aside and deleted only after everything succeeded. *Cancel* (or the close button / Esc)
  during verification or copying rolls back to the exact previous state.
- **Done**: *Launch Unlisted* / *Close*, or "Unlisted is starting" when the start option was on.
- **Error**: specific title and message, "Nothing was changed on this PC." when the rollback
  was complete, *Try again* (not for a damaged setup file).
- **Uninstall** (Settings > Apps, or `uninstall.exe`): copies itself to
  `%TEMP%\Unlisted-uninstall-<pid>\` and restarts from there; confirm screen with
  *Also delete my browsing data* (off; deletes `%LOCALAPPDATA%\Unlisted\User Data` and, if the
  browser has not moved it yet, `%LOCALAPPDATA%\Veil\User Data`); moves the
  install folder aside first (fails as a whole if a file is in use), removes our shortcuts,
  the uninstall key, the default-browser registration (if any) and the files with progress.

Keyboard: every screen focuses its default button on entry; Tab / Shift+Tab move focus
(ring only after keyboard use), Enter / Space activate the focused button or checkbox
(GPUI keyboard click), Esc = cancel during install, back from "Close Unlisted", close otherwise.

## Measured (2026-12-09, release bundle, i3-14100F, NVMe)
| | |
|---|---|
| Bundle (payload input) | 239 files, 463.8 MB |
| Payload (zstd 19, long window) | 157.5 MB, packed in 52 s |
| `VEIL-Setup-0.1.0-x64.exe` | 164.7 MB (installer stub ~7 MB) |
| Install (verify + extract + shortcuts + entry) | 2.5 s fresh, 4.7 s update |
| Installed size | 241 files, 449 MB |
| Uninstall | < 1 s; temp copy removed a few seconds after exit |

## Test procedure (never touches the real install locations)
Environment for every test run:
```
$env:VEIL_INSTALLER_TEST_ROOT = "$env:TEMP\veil-installer-test"   # redirects everything below
$env:VEIL_DISPLAY = 'secondary'; $env:VEIL_DEBUG_NO_ACTIVATE = '1'  # 2nd monitor, no focus steal
```
With the test root set: default folder `<root>\Programs\Unlisted`, Start menu `<root>\StartMenu`,
desktop `<root>\Desktop`, profile `<root>\Unlisted\User Data` (passed to the launched browser as
`VEIL_USER_DATA`), uninstall key `...\Uninstall\Unlisted-Test`, shortcut name
`Unlisted (installer test).lnk`. VEIL's test-mode names (what VEIL Setup used): `<root>\Programs\VEIL`,
`...\Uninstall\VEIL-Test`, `VEIL (installer test).lnk`, `<root>\Veil\User Data`;
`New-VeilLegacyInstall` in `scripts/installer-test.ps1` creates such an installation.
`VEIL_DISPLAY`/`VEIL_DEBUG_NO_ACTIVATE` are honoured only in
test mode or debug builds; the launched browser honours them only if it is a debug build,
so launch tests use the `--debug` installer.

Round trip: install (with desktop shortcut) -> check files, both `.lnk` targets, the
`Unlisted-Test` key values -> launch the installed `Unlisted.exe` (sandboxed CEF via the bootstrap)
-> close it -> install again (Reinstall path) -> uninstall with data deletion -> verify the
folder, shortcuts, key, profile and the `%TEMP%\Unlisted-uninstall-*` copy are gone.
Update from VEIL: `New-VeilLegacyInstall` -> run the setup (Welcome says "Update VEIL to Unlisted")
or `--update --wait-pid <pid>` -> Unlisted installed in `<root>\Programs\Unlisted`, `<root>\Programs\VEIL`,
the VEIL shortcuts and the `VEIL-Test` key gone, `<root>\Veil\User Data` untouched.
Unit tests: `scripts/dev.ps1 cargo test -p veil-installer` (format, path safety, payload
round trip / corruption / cancel, versions, contrast, grid), `cargo test -p xtask`.

## Update mode and releases (D-021)
`Unlisted-Setup-<v>-x64.exe --update --wait-pid <pid> [--launch]` is what the browser runs after it
downloaded and verified an update (`crates/veil-update`, `apps/veil-installer/src/update_mode.rs`).
- No Welcome step. The Installing screen opens at once with **Waiting for Unlisted to close…**
  (Cancel/Esc/close work), until the browser process `<pid>` and every process running from the
  install folder (and from VEIL's folder when replacing VEIL) have exited. Timeout 90 s for the
  main process and 20 s for helpers, then the normal *Close … to continue* screen (Try again).
  Nothing is ever terminated.
- Then the ordinary transactional install into the registered install location (`find_existing`:
  uninstall entry, else the default folder, else next to a VEIL installation): verify, stage, move
  aside, commit, shortcuts and uninstall entry refreshed; cancel or failure rolls back. The desktop
  shortcut is kept iff it existed. With `--launch` the new `Unlisted.exe` is started and setup exits
  at once; if starting fails the Done screen shows the error and *Launch Unlisted*.
- An installed VEIL (<= 0.4.6) runs the same command with the setup its updater downloaded
  ("Waiting for VEIL to close…"); setup then replaces VEIL as in *Update from VEIL* above and starts
  `Unlisted.exe`, which moves the browsing data on its first start.
- Without an existing installation (e.g. a portable `dist/` build) `--update` falls back to the
  normal Welcome screen: there is nothing to update.
- The browser does the download into `%LOCALAPPDATA%\Unlisted\updates\` (VEIL: `Veil\updates\`;
  Unlisted deletes the installers left there and the folder when empty) (SHA-256 and size against
  the Ed25519-signed manifest, SECURITY.md §9); the setup itself still makes no network request.

### Release procedure (owner)
Once: `scripts/dev.ps1 cargo xtask keygen` -> private key `%APPDATA%\VEIL Release\update-signing.key`
(outside the repo, refuses to overwrite; back it up offline); the printed public key is compiled into
`crates/veil-update/src/lib.rs` (`PUBLIC_KEY`).
Key rotation (2026-12-10, 0.3.0): the original key was not available on the build machine; a new key
was generated and `PUBLIC_KEY` replaced. Copies of 0.1.0/0.2.0 trust the old key, so they cannot verify
0.3.0 and must run `VEIL-Setup-0.3.0-x64.exe` once by hand (the release notes say so); from 0.3.0 on,
updates are signed with the new key. Its private half lives only in `%APPDATA%\VEIL Release\` on that machine.
Per release: bump `[workspace.package] version`, then
```
scripts/dev.ps1 cargo xtask release [--notes notes.md] [--no-build] [--publish] [--bridge]
```
1. builds the release installer (`xtask installer`) unless `--no-build`;
2. writes `dist/release/veil-update.json` (`version`, `file`, `size`, `sha256`, `notes`, sorted keys);
3. signs the exact bytes of that file with the private key into `dist/release/veil-update.json.sig`
   (raw 64-byte Ed25519 signature, not base64) and self-verifies it with the compiled-in public key
   (refuses when the key does not match, so clients can never receive an unverifiable release);
4. prints `gh release create v<ver> --repo typemap/unlisted-releases --title "Unlisted <ver>" ... <installer> <manifest> <sig>`
   (with `--bridge` a second, identical command for `typemap/veil-releases`).
   They are only executed with `--publish` (needs `gh auth login` for an account that can write to
   the repositories). Clients pick the release up within 24 h or on Check for updates.
The asset names `veil-update.json` / `.sig` stay: VEIL clients look for exactly these.

**Rename of the releases repository (D-040) and VEIL clients.** VEIL <= 0.4.6 queries
`api.github.com/repos/typemap/veil-releases/releases/latest` and accepts asset URLs only below
`https://github.com/typemap/veil-releases/releases/download/`. After a rename GitHub still
redirects that API URL (301, WinHTTP follows it), but the answer lists every asset under the *new*
name (`.../typemap/unlisted-releases/releases/download/...`; checked 2026-12-11 on a moved public repo, `jwilm/alacritty`), so
VEIL refuses the release ("asset URL outside the releases repository") and would never update.
The signing key is unchanged, so the signature itself is not the problem. Hence a bridge: after
renaming `typemap/veil-releases` to `typemap/unlisted-releases`, create a new public, empty
`typemap/veil-releases` (this ends GitHub's redirect for that name, intended) and publish the first
Unlisted release there too (`--bridge`). VEIL finds it under its own prefix, verifies it with the
same key, downloads `Unlisted-Setup-<v>-x64.exe`, whose update mode replaces VEIL; from then on the
client is Unlisted and uses `typemap/unlisted-releases`. Later releases only need the bridge when
they should reach VEIL copies directly (otherwise those get the bridge release first, then update
again). Keep the bridge repository as long as VEIL copies may be around.
Optional manifest field `min_version`: clients older than it show "install <min> first" instead of
updating directly (add it by hand before signing if a release needs a migration step).

### Update test procedure
`VEIL_UPDATE_FEED=<dir or http://127.0.0.1:port/path>` makes the browser read `veil-update.json`,
`veil-update.json.sig` and the installer from there instead of GitHub (the signature is still
required). Installer update mode is tested with `VEIL_INSTALLER_TEST_ROOT` only (see above), e.g.
install a lower version, then run the higher setup with `--update --wait-pid <pid of a test process>`.
Unit tests: `cargo test -p veil-update` (manifest, signature, tamper, versions, hashes, cancel,
local feed and a loopback HTTP server through WinHTTP), `-p veil-installer`, `-p xtask`.

## Limits (honest)
- **Not code-signed** (no certificate): SmartScreen warns "Unknown publisher" on downloaded
  copies. No publisher is claimed anywhere.
- **No default-browser registration at install time**: the installer does not register the browser;
  the browser does it when the user asks (D-020, `veil-platform::default_browser`, SECURITY.md
  §8). The only exception is replacing VEIL: an existing registration that starts VEIL's `veil.exe`
  is rewritten to start `Unlisted.exe` (same keys, display name now Unlisted), otherwise links
  would open nothing once VEIL's files are gone. The **uninstaller removes that registration**
  (`VEILHTML` ProgID, `StartMenuInternet\VEIL`, `RegisteredApplications` value: the key names keep
  VEIL so the user's default choice survives the rename) before deleting files; in test mode
  (`VEIL_INSTALLER_TEST_ROOT`) it only touches the `...-InstallerTest` keys, never the real ones.
- Per-user only; no machine-wide (`Program Files`) install, no silent/unattended mode.
- The temporary uninstaller copy is deleted by a hidden PowerShell after exit; if
  PowerShell is blocked it remains in `%TEMP%` (Storage Sense removes it).
- Window size is fixed (640 x 480 DIP, one pane since 2026-12-10); DPI scaling is handled by GPUI with a PerMonitorV2
  manifest.
