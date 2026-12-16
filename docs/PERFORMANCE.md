# VEIL Performance

## Methodology (fixed — results are only comparable if this is followed)
* Measure the **whole process tree** of `veil.exe` (browser, renderers, GPU, network,
  utility). Tool: `scripts/measure.ps1` (Phase 4) using `Get-Process` private bytes
  (`PrivateMemorySize64`) and private working set (perf counter
  `\Process(*)\Working Set - Private`), summed over the tree.
* Settle 30 s after the last navigation, take 5 samples 2 s apart, report the median.
* Never trim working sets before measuring. Same pages, window size (1280×820) and
  machine for Chrome/Brave comparisons.
* Idle CPU: total process-tree CPU time delta over 60 s idle.

## Reference machine
Intel i3-14100F, 32 GB RAM, RTX 5060, Windows 11 Pro 26300, 100 % scaling.

## Results
| Scenario | Private bytes | Private WS | Idle CPU | Date | Build |
|---|---|---|---|---|---|
| 1 tab example.com (static), Phase 0 shell | 307.5 MB | 128.0 MB | 3.7 % of one core (browser 3.4 %, GPU 0.2 %) | 2026-12-08 | debug (deps opt-level 2) |
| 2 tabs: Wikipedia (animated dot) + example.com | 336.5 MB | 162.7 MB | 35–47 % (page CSS animation: renderer+GPU) | 2026-12-08 | debug |
| 1 tab example.com, Renaissance shell (redesign phase 5), 3 runs | 286.6–292.8 MB | 108–115 MB | 1.38–4.82 % | 2026-12-10 | release (`measure.ps1 -Exe`) |
| 1 tab example.com, classic chrome, same build, 3 runs | 285.9–289.2 MB | 107–109 MB | 1.22–4.84 % | 2026-12-10 | release |

0.8.0 as released (installed copy, fresh profile, 2026-12-16, 3 runs, idle over 30 s): new tab only, 4 processes,
225–229 MB private bytes, 81–82 MB private working set, idle 0.36–0.83 %; one tab example.com, 6 processes,
298–300 MB, 119–121 MB, idle 0.36–0.78 %. Window on screen 481–508 ms after the start (5.8 s the first time after
installing). Requests blocked on www.corriere.it, 22 s, consent banner untouched: 20, 21, 21.

Notes: the remaining ~2–3 % idle on a static page is GPUI's VSyncProvider invalidating
windows every vblank (fixed 2026-12-11, below), not Chromium. Release idle CPU is bimodal (≈ 1.3 % or ≈ 4.7 %
per run) in both UIs.

## Design rules
* No polling loops; GPUI blocks in `GetMessageW`, CEF in its own loop.
* Background tabs: hidden child HWND + `was_hidden(true)`.
* Engine events coalesced at the source (progress ≥5 % steps).

## 2026-12-11 — idle frame clock (`vendor/gpui/VEIL_PATCHES.md`)
Release build, same test profile (welcome + new tab, no web page), 20 s settle, 30 s idle,
process-tree CPU time; old build vs patched build, alternated:

| Build | Idle CPU (run 1 / run 2) | Private bytes |
|---|---|---|
| before (dist 2026-12-10) | 2.92 % / 2.60 % | 214–216 MB |
| after (GPUI frame clock sleeps when idle) | 0.73 % / 0.83 % | 214 MB |

Per thread after the fix: VSyncProvider 0 ms and GPUI UI thread 0 ms over 30 s; what remains
is Chromium (StackSamplingProfiler, thread-pool workers, GPU process).

Content blocker cost, measured alone (release, `ContentBlocker::from_lists`, private bytes
above a 0.7 MB baseline): EasyList 4.0 MB, EasyPrivacy 2.9 MB, uBlock filters 2.7 MB,
uBlock privacy 0.3 MB, AdGuard DNS 8.4 MB; all five 17.5 MB (190 ms build). The rest of the
~150 MB browser process is Chromium + GPUI/D3D and needs a heap profile to split further
(done: "memory attribution and reductions" below).

## 2026-12-11 — tab sleep (D-039)
Debug build, three minimal local pages: sleeping two background tabs closed their renderer
processes (9 → 6 VEIL processes) and freed ~61 MB of private bytes (357 → 296 MB), about 30 MB
per page even for a page with one heading; real sites usually hold far more. Under memory
pressure (Windows memory load ≥ 85 %) tabs sleep after 5 minutes instead of the setting. The
keep-awake script costs one listener set per frame and sends a message only when the frame's
state changes.

## 2026-12-11 — memory attribution and reductions
**Setup.** Release build (base = `7211663`), fresh profile per run (first run: welcome tab +
new tab page, no web page), window 1280×820 on the second monitor, 20 s settle, median of 3
samples 2 s apart, process tree filtered by parent pid from the launched `veil.exe`. "Private
bytes" = `PrivateUsage` (commit charge); "resident" = pages in the working set that are private
to the process (`QueryWorkingSetEx`: valid and not shared), i.e. the RAM really used.
Tools (one-off, not in the repo): a `VirtualQueryEx` + `QueryWorkingSetEx` walker that
splits committed memory into image / mapped / private, classifies private allocations (NT heap
segments by signature, thread stacks by guard page, PartitionAlloc pools by their 32 GB
reservations) and lists per-module writable image pages, heaps and thread names; Chromium's own
memory-infra dump (`--trace-config-file` with `disabled-by-default-memory-infra` and
`--trace-startup-format=json`, measurement runs only); the `alloc-stats` feature of
`veil-desktop` (below); a small D3D11 program that creates a device the way GPUI does.

**Process tree at rest (base, 4 runs):** total 239.8–243.4 MB = browser 133.6–136.6, GPU
65.4–67.0, extension renderer 19.0–21.9, network 13.1–13.3, storage 8.1–8.2.

**Browser process** (≈ 135 MB private bytes, of which only ≈ 60 MB resident):

| Item | Private bytes (MB) | Resident (MB) | How measured |
|---|---|---|---|
| NVIDIA D3D11 user-mode driver, loaded for GPUI's device | ≈ 49 | ≈ 8–10 | Writable image pages of `nvwgf2umx.dll` 25.7 + `nvppex.dll` 3.7 + `nvgpucomp64.dll` 3.4 MB (charged at load, ≈ 2.5 MB touched), write-combined driver memory 9.2–11 MB (≈ 2 resident), driver heap ≈ 5 MB. Cross-check: a bare process creating one D3D11 device on this GPU goes 1.8 → 49.7–51.8 MB (5 runs); the same with WARP 2.5 MB. Device flags (single-threaded, no driver threading) change < 1 MB. |
| Content blocker (adblock-rust, 5 bundled lists) | 18 | 16 | A/B with an empty `filters` folder: browser 133.6/136.6 → 117.2/117.0 MB. `alloc-stats`: 16.57 MB live on the loader thread; the engine is one 16.08 MB FlatBuffer (a serialize/deserialize round trip gives the same 16.57 MB). Since the compact host set (Reductions below): 8.44 MB. |
| Chromium heap (PartitionAlloc) | 11–17 | ≈ 9 | memory-infra `malloc/partitions` 16.9 MB (11.8 MB allocated); PartitionAlloc pools 10.8–11.7 MB committed in the VM walk. Chrome-runtime services (History, Login Data, Web Data, commerce and segmentation databases exist in the profile). |
| Native commit never touched, owner unknown | 18–24 | < 1 | A 32 MB reservation with 17.7–18.8 MB committed and a 16.7 MB one with 4.4–5.5 MB committed. Not Rust (`alloc-stats`), present without filter lists, absent from the bare D3D11 program and from the GPU process. Costs commit charge only. |
| Windows heap, non-Rust (system DLLs, DirectWrite, DComp, driver, SQLite) | ≈ 16 | ≈ 15 | NT heap segments 17.9–18.7 MB committed minus ≈ 2 MB of small Rust blocks. |
| Rust, everything except the content blocker | 7.35 | ≈ 7 | `alloc-stats`. Of which the new-tab background bitmap 4.81 MB (5 043 200 B from `veil_ui::backgrounds::make`, 1280 px wide BGRA, made through a transient 15.1 MB `[f32; 3]` buffer) and GPUI's element arena 1 MB; the rest (UI, settings, storage, fonts) ≈ 1.5 MB. |
| Writable image pages of other modules | 5.4 | ≈ 3 | `libcef.dll` 2.9 MB, the others < 0.4 MB each. |
| Thread stacks (78 threads) | 3.1 | 1.7 | Guard-page regions. Thread names: 16 `ThreadPoolForegroundWorker`, 36 unnamed (GPUI thread pool, driver, OS), Chromium singletons, `VSyncProvider`, `veil-storage`. |

**GPU process** (65–67 MB private, ≈ 16 MB resident): the same NVIDIA driver ≈ 45–49 MB
(writable image pages 32.7 MB, write-combined 10.4 MB), Chromium heap 10.4 MB (memory-infra:
PartitionAlloc 5.4 + Windows heap 5.0), PartitionAlloc pools 4.4 MB, stacks 0.9 MB. With a web
page open it grows to 84–86 MB.

**Extension renderer** (19–22 MB): Chromium's built-in component extension "Gemini in Chrome"
(`admccjkmockfdflocgggjfgdacdodkdf`, a service worker; listed in `Secure Preferences`,
"Extension Renderer" in memory-infra), started at every launch; its worker idles out after
about 30 s. **Network service** 13 MB (memory-infra: 6.4 MB heap), **storage service** 8 MB:
Chromium defaults.

**Peak at start-up**: the browser process peaks at 222–224 MB while the filter lists are parsed
(stand-alone, the engine build needs ≈ 59 MB above its result for a moment; 38 MB since the
compact host set).

### Reductions (implemented)
| Change | Before | After | Runs |
|---|---|---|---|
| `--disable-component-extensions-with-background-pages` (`BROWSER_SWITCHES`, SECURITY.md §1): Gemini in Chrome no longer loads; the PDF viewer is unaffected (a PDF renders) | tree 239.8 / 242.6 / 243.4 / 242.0 / 243.5 / 241.6 MB, 6 processes | 222.1 / 222.4 / 219.7 / 222.1 MB, 5 processes | 6 / 4 |
| Filter lists handed to the parser by value (`ContentBlocker::reload_owned`): one copy less of the 11 MB of list text while parsing | browser peak 222.4 / 222.6 / 224.1 / 222.9 MB | 194.9 / 213.0 / 210.8 / 213.4 MB | 4 / 4 |
| Compact host set (`veil-privacy/src/hosts.rs`, `split.rs`): plain `\|\|host^` rules (217 184 unique hosts, mostly AdGuard DNS) leave the adblock-rust engine for a front-coded sorted set of reversed host names (3.07 MB); the engine keeps every other rule. Details below | rules live 16.57 MB; build peak 58.9 MB; build 174 / 176 / 176 ms; `check` 4.6–4.8 µs | 8.44 MB (−8.13 MB); 38.4 MB; 226 / 227 / 230 ms; 4.9–5.1 µs (spread between runs of the same build ≈ ±0.4 µs) | 3 / 3 |

With a PDF open (same profile): renderers 126 → 102 MB. The steady-state browser process is
unchanged by both (131.6–135.7 MB).

**Compact host set — same decisions.** Measured stand-alone (release, counting allocator, the
5 bundled lists, 10.58 MB of text; `check` over 10 000 requests, rounds after the first; the
browser itself was not re-measured). A request whose host (or a parent domain, on label
boundaries as adblock-rust anchors `||`) is in the set is treated as matched by a blocking rule
and goes through `Engine::check_network_request_subset`, so `@@` exceptions, `$important` and
`$redirect`/`$removeparam`/`$csp` still come from the engine; every other request is checked as
before. Rules named by any `$badfilter`, rules with options, punycode, non-ASCII or a leading or
trailing dot stay in the engine. adblock-rust files every rule under one token, chosen by
counting tokens across the list; taking rules out would change other rules' choices and so
whether long URLs (more than 255 tokens) still find them. VEIL therefore replays that choice
(`split.rs`, which is why `adblock` is pinned `=0.13.6`) and, where a removed host's token is
also used by a remaining rule, leaves a never-matching stand-in rule with that token
(21 955 stand-ins). Equivalence (`crates/veil-privacy/src/equivalence.rs`): the old engine and
the new one on a corpus built from the lists themselves (each host, subdomains, look-alike
non-matching hosts, ports, `ws`, trailing dots, upper case, user info, URLs of more than 255
tokens, the URLs and `domain=` pages of every other network rule, cosmetic pages and generic
class/id queries): 656 748 requests (471 616 blocked, 409 720 through the host set), 36 630
cosmetic pages, 420 class/id queries: 0 differences in block, matched filter, exception,
important, redirect or rewritten URL, nor in `check`/`cosmetic`/`hidden_selectors`
(`cargo test -p veil-privacy --release -- --ignored`; a 1/23 sample runs in the normal suite).
A first version without the replay saved 9 MB (7.54 MB live) but differed on 11 requests
(e.g. `https://cx1hit.zerkalo.io/`): rejected. adblock-rust's serialized engine is the same
16 MB FlatBuffer, so (de)serializing gains nothing. Cost: engine build ≈ +50 ms on the loader
thread.

`alloc-stats` (feature of `veil-desktop`, off by default, never shipped): counts live Rust heap
bytes per thread class and logs them to `veil.log` every 5 s; with `VEIL_ALLOC_TRACE=<file>` it
also writes every allocation ≥ 1 MiB with a backtrace (copy the matching `veil.pdb` next to the
DLL). Build: `cargo build -p veil-desktop --lib --release --features alloc-stats`, then replace
`veil.dll` in a copy of `dist/release`.

### Measured, not changed (trade-offs, for a decision)
| Option | Gain | Cost |
|---|---|---|
| GPUI on WARP (software D3D11) instead of the GPU driver | ≈ 48 MB private bytes, ≈ 8 MB resident in the browser process | UI drawn on the CPU (more CPU per frame, slower animations); `vendor/gpui` patch |
| Disable Chromium's spare renderer (`SpareRendererForSitePerProcess`) | ≈ 15 MB once a page has been opened (renderers 32–35 → 18 MB, 2+2 runs, local page) | the next navigation to a new site starts its renderer on demand (slower first paint) |
| New-tab background drawn at half resolution and scaled by the GPU; full-size background cache 16 → 2 (`veil-ui/src/backgrounds.rs`) | ≈ 3.6 MB at rest; today up to 16 cached bitmaps of 5–11 MB each | slightly softer grain. **Implemented 2026-12-11** for Aurora, Rings and light-theme Eclipse (see "new tab backgrounds" below) |
| Network service in the browser process | ≈ 8–10 MB | loses the network stack's process isolation; against S-2 (sandboxing it) |
| Turning off Chrome-runtime features (commerce, media router, translate, autofill server, …) | no measurable change | the commerce set made the browser exit at start: do not touch |
| `--disable-gpu-early-init` | none: the GPU process still starts at once | — |

## 2026-12-11 — new tab backgrounds (`veil-ui/src/backgrounds.rs`)
**Changes.** (1) Aurora, Rings and Eclipse on light themes are made at half width and half
height (a quarter of the pixels) and stretched by GPUI's bilinear sampler when painted; Waves,
Contours and dark-theme Eclipse keep their full size, because their 1–2 px lines and 1 px stars
come out twice as wide and blurred (side-by-side crops from the ignored test
`write_half_size_comparison`, 1920 px bitmap shown 2400 px wide: Aurora, Rings, light Eclipse
differ by ≤ 3 levels at the 99th percentile and look the same; Waves 55–69, Contours 26–31,
dark Eclipse visibly fewer and softer stars). The clock veil and the grain are computed per
bitmap pixel as before. The user's picture and the settings thumbnails are never reduced.
(2) The cache keeps the last 2 page images (LRU) instead of 16 images of every kind;
thumbnails have their own LRU of 16 (≈ 90 KB each). Each window holds the image it shows, so
the cache dropping it never blanks a page or makes it again. (3) An image a window stops
showing is removed from that window's GPU sprite atlas (`Window::drop_image` on the next frame):
GPUI kept every background ever painted there until the window closed.

**Setup.** Debug build with `ui-test-hooks` + `alloc-stats`, before = HEAD `0fdf869`, after =
the change, same machine; fresh profile, `veil://newtab` with Aurora, dark theme, window
1280×820 on the second monitor, 25 s settle, median of 3 samples 2 s apart. "Worst case" =
9 window sizes across both size buckets and several aspect ratios, then all five styles and
Daily through the Customize dialog at two sizes (6 s each), dialog closed, back to 1280×820,
25 s settle. Browser process only (`PrivateMemorySize64`); Rust = `alloc-stats` live heap;
GPU = `\GPU Process Memory(pid_*)\Dedicated Usage` of the browser process. 2 runs each.

| Phase | Browser private (MB) | Rust heap (MB) | GPU dedicated (MB) |
|---|---|---|---|
| at rest, before | 170.0 / 170.9 | 28.61 / 28.61 | 62.4 / 66.8 |
| at rest, after | 137.7 / 136.6 | 21.61 / 21.61 | 49.6 / 49.6 |
| worst case, before | 322.7 / 332.3 | 91.37 / 89.75 | 148.4 / 153.5 |
| worst case, after | 150.6 / 157.4 | 25.36 / 24.45 | 53.6 / 57.6 |

At rest the Rust drop (7.0 MB) matches two cached Aurora bitmaps, the start-up size and
1280×820 (2 × 4.8 MB before, 2 × 1.2 MB after). The browser's private bytes fall more than
the Rust heap; the rest is most likely the D3D11 driver's memory for the atlas textures (each
1280 px or 1920 px bitmap had a texture of its own); not attributed further. Release numbers
not taken (the release build opens on the primary monitor and takes the focus).

**Look and behaviour (same builds, live).** Every style, dark (Inchiostro) and light (Carta),
window 1900×1050 (1920 px bucket, page ≈ 1670 px wide), before/after screenshots compared
pixel by pixel below the clock: Waves, Contours and dark Eclipse identical (difference 0);
Aurora, Rings and light Eclipse within 3–10 levels at the 99th percentile, no banding, blocks,
jagged edges or atlas bleeding at the page corners in 2× crops. Resizing across the size
buckets keeps the old image stretched until the new one is ready (no plain frame in 30 captures
150 ms apart, before and after); a theme change shows the plain page colour until the new image
is ready, as before (7 plain captures before, 1 after: the half-size image is made faster).
Thumbnails are still made on the UI thread when missing (unchanged; 192 px wide).
