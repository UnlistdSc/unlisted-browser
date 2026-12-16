# Unlisted design system: "Nero" (draft, 2026-12-11)

The values below come from an interactive HTML prototype (not part of this repository); the code's
source of truth is `crates/veil-design/src/nero.rs`, and the settings that change them live in `[nero]`
(`veil-core` settings). §13 and §14 record the later changes: the website's look (D-043) and the
quieter default ("Quiet").

History: three restrained concepts came first (A Graphite, B Editorial, C Integrated) and were dropped
as too sober. Nero replaces them, and their tokens are summarised in §9 for reference only. The aims:
black-based, for everyone, side and top tabs both first-class, rich live customization, and polished
motion.

## 1. Idea
A black object made with care, lit from above. The chrome is the window's own black, built from layers
(void, surface, raised, lifted, and recessed wells) that catch one soft light from the top edge. The user
picks a single colour of light, which marks where you are and is used nowhere else.

Signature elements:
1. **Top light.** A neutral radial light falls from above the window's top edge, slightly tinted by the
   accent (22 % accent in white, at 7 % → 2 % alpha). Raised surfaces carry a 1 px top highlight. There is
   one light source and every highlight agrees with it.
2. **The bar.** It comes from the logo's three "redaction" bars: one accent capsule marks "you are here".
   It is 3 × 16 at the left of a side tab and 18 × 3 under a top tab or a round essential. It glides with
   a spring between tabs, sweeps under the clock when the new tab page appears, and marks the selected
   palette row and the current settings section.
3. **Deal.** Switching side tabs ↔ top tabs gathers the tabs into a deck in the corner and deals them along
   the strip (and back). The page waits, then snaps once.

## 2. Colour
### Blacks (five; "Black" setting)
| Token | Navy (default, D-043) | Neutral | Warm | Cool | OLED | Use |
|---|---|---|---|---|---|---|
| `void` | #181E2A | #19191D | #1D1915 | #141A20 | #000000 | window, sidebar, tab strip, toolbar |
| `surface` | #212834 | #212124 | #25201C | #1C2228 | #000000 | our own pages (new tab, settings) |
| `raised` | #29303C | #28282C | #2D2824 | #232A2F | #0F0F11 | essentials, controls, option cards |
| `lift` | #333A46 | #323235 | #36312D | #2D3339 | #18181B | selected tab surface, popovers, palette, menus |
| `well` | #252C38 | #242428 | #292420 | #1F262B | #000000 | recessed fields (address, NTP search, segmented track) |
| `t1` | #F7F8FA | #F8F8F9 | #F9F8F8 | #F7F8F9 | #F3F3F5 | primary text |
| `t2` | #D6D9DF | #D9D9DA | #DBD8D7 | #D6D9DC | #A9A9B2 | idle tab titles, descriptions, icons |
| `t3` | #A8ABB1 | #AAAAAC | #ADAAA8 | #A8ABAE | #878791 | hints, hosts, section labels |
| `line` | white 7 % | white 7 % | ← | ← | ← | hairlines |
| `hi` | white 7.5 % | white 7.5 % | ← | ← | ← | 1 px top highlight of raised surfaces |

Contrast (WCAG), every tone (D-046): `t1` ≥ 7:1 on every layer, `t2` ≥ 5.5:1, `t3` ≥ 4.5:1, the danger
and success colours ≥ 4.5:1 on the page. Checked by the tests of `nero.rs`.

Every tone but OLED draws its pages as a card one step lighter than the frame around it (`Black::carded`), and
is dark but never near-black: the frame is at OKLCH lightness .216 to .260, about where Chrome's and Firefox's dark themes
are. Hairlines and hover washes of our own pages are mixed on the page's colour (10 % and 5 % of white).

### Accents (one at a time; "Accent" setting)
| Name | Hex | Contrast on `void` | Text on accent |
|---|---|---|---|
| Unlisted (default, D-043; the site's tint) | #80A7EA | 7.6:1 (Navy) | #0A0A0B, 8.1:1 |
| Lime | #C6F432 | 15.8:1 | #0A0A0B, 15.4:1 |
| Ember | #FF7A4D | 7.9:1 | #0A0A0B, 7.7:1 |
| Rose | #FF6B95 | 7.5:1 | #0A0A0B, 7.3:1 |
| Amber | #FFC24B | 12.6:1 | #0A0A0B |
| Mint | #43E5A8 | 12.6:1 | #0A0A0B |
| Sky | #62C6FF | 10.7:1 | #0A0A0B |
| Lilac | #B8A4FF | 9.4:1 | #0A0A0B |
| Pearl | #EDE9E2 | 16.7:1 | #0A0A0B |
| From wallpaper | Eclipse → Amber, Dune → Ember, Silk → Pearl, Contour → Mint, Nero → Lime, own photo → the nearest of the eight to its most saturated colour | | |

Accent roles, the only ones: the bar (active tab, palette selection, settings section), the focus ring
(1.5 px + 5 px at 16 %), switches in the on state, the selected option outline in pickers, the clock
sweep, the Shield meter, and the trace in the top light. Never large fills, never buttons at rest, never
icons at rest. A soft accent glow (10 px, 55 % since D-043) appears only on the bar, the only element that "emits".

## 3. Type
| Role | Font | Size / weight |
|---|---|---|
| Tab titles, menus, rows | Hanken Grotesk (bundled) | 14 / 400, active 500 (density: 13 compact, 15 roomy) |
| Address | Hanken Grotesk | 13.5; host `t1` 500, path `t3` |
| Descriptions | Hanken Grotesk | 13 / 400 |
| Settings labels | Hanken Grotesk | 14 / 500 |
| Section titles | Hanken Grotesk | 15 / 600 |
| Page title | Hanken Grotesk | 30 / 600, −0.02 em |
| Palette input / NTP search | Hanken Grotesk | 17 / 16 |
| Key hints, counters in tables | Geist Mono (bundled) | 11 / 400 |
| Clock: Grotesk (default) | Hanken Grotesk | 136 / 600, −0.045 em, tabular, top-lit gradient white → 72 % |
| Clock: Serif | Sitka Banner (Windows system) | 136 italic |
| Clock: Mono | Geist Mono | 104 |
| Clock: Stacked | Hanken Grotesk | 118 / 600, minutes as a 1.5 px outline |
| Clock: Minimal | Hanken Grotesk | 32 / 600, top-left with the date |
| Shield count | Hanken Grotesk | 44 / 600, tabular |

No uppercase labels. Labels are in sentence case.

## 4. Geometry (4 px grid)
| Element | Compact | Default | Roomy |
|---|---|---|---|
| Side tab row | 32 | 36 | 40 |
| Toolbar | 40 | 44 | 48 |
| Top tab strip | 38 | 40 | 44 |
| Sidebar width | 240 | 256 | 272 |
| Address field height | 30 | 32 | 36 |

- Icon buttons have a 32 × 32 hit area with 18 px icons. Rows and fields use 16 px icons.
- Collapsed rail: 60 wide, 38 px round essentials, 40 × 36 tab squares.
- Top tabs: width between 76 and 228, gap 4. Round essentials sit at the start and the "+" at the end.
- Essentials: three round 38 px buttons (32 in the strip). They are deliberately not Arc-style tiles.
- The page sits inset 8 px from the window edges (right and bottom; in top-tab mode also the left).
- Radius comes from one "Corners" setting r (0–20, default 12): page and popovers r, controls and tabs
  round(r × 2/3), fields r, essentials and swatches fully round.
- Palette 640 wide, input 56 high, rows 42. Shield 360 wide. Menus at least 240. Customize panel 372 wide,
  floating inside the window.

## 5. Elevation and materials
- Chrome is flat `void` plus the top light and a 3.5 % static grain (a bundled tile), which breaks banding
  on large blacks.
- The page frame has a 1 px white 6 % outline, a 1 px top highlight and a soft drop shadow drawn *around*
  the page, never over it.
- Popups (palette, Shield, menus, customize) are solid `lift` panels with a 1 px highlight, a 1 px outline
  and a two-layer shadow. They are separate windows in GPUI terms. There is no blur and no scrim over the
  web page.
- Recessed wells (address, search, segmented tracks) use an inner top shadow, which reads as cut into the
  black.

## 6. Motion
### Rule: chrome first, page last
The web page is a native view. Its rectangle never interpolates: it snaps **once**. When the chrome grows,
the page shrinks first and the chrome then fills the freed space. When the chrome shrinks, the chrome
animates first and the page then grows into the space. Nothing is drawn over the page during a
transition, nothing is blurred behind it, and no page snapshot is animated. Our own pages (new tab page,
settings) are drawn by Unlisted, so they may animate.

### Curves
| Name | Value | Use |
|---|---|---|
| glide | cubic-bezier(.22, 1, .36, 1) | entrances, moves into place |
| exit | cubic-bezier(.4, 0, 1, 1) | leaving |
| inout | cubic-bezier(.65, 0, .35, 1) | on-screen morphs, clock wipe |
| spring | damped spring ζ = 0.78, f = 1.55 Hz (≈ 2 % overshoot) | selection surface, the bar, switches, segmented knobs, tab reflow |

### Durations (ms, at 1×)
| Token | ms | Curve | Layer |
|---|---|---|---|
| hover | 120 | linear / ease-out | chrome |
| press | 70 | | chrome |
| switch knob | 300 | spring | chrome |
| tab select (surface + bar) | 380 (bar 420) | spring | chrome; page content swaps instantly |
| tab open | 260 | glide | chrome; page shows the new tab page |
| tab close | 170 (+ gap close 220) | exit | chrome |
| menu in / out | 220 / 140 | glide / exit | chrome (popup) |
| palette in / out | 220 / 140, rows stagger 14 | glide / exit | chrome (popup) |
| customize panel in / out | 320 / 140, sections stagger 26 | glide / exit | chrome (popup) |
| sidebar fold / unfold | 340 | inout, page snaps at the midpoint | chrome + one page snap |
| side ↔ top tabs (deal) | 900 | per-element inout / out, page snaps at 86 % | chrome + one page snap |
| space switch | 150 out + 300 in, stagger 12 / 28 | exit / glide | chrome; page swaps |
| new tab page entrance | 760 total: wallpaper 700, clock sweep 520, stagger 30 | glide / inout | chrome (our page) |
| clock style change | 140 out, then the sweep | | chrome (our page) |
| accent change | 400 | linear colour interpolation | chrome |
| black temperature change | 450 | linear | chrome |
| wallpaper change | 600 crossfade | linear | chrome (our page) |
| corners change | 300 | glide | chrome; page corner mask snaps |
| Shield count | 700 | ease-out | chrome |
| reload icon | 520, one turn | glide | chrome |

All transitions are interruptible: CSS-style transitions retarget from the current value, and the two
choreographies (deal and fold) are driven by one progress value that simply reverses. While one of them
runs, tab actions are ignored. Reduced motion keeps the opacity changes and removes the movement.
Only transform, opacity and colour change on large surfaces. In the prototype, the side-tab rows are
moved by position, as GPUI would draw them.

## 7. Customization (all live, no Save button)
Tabs (side / top), accent (8 + from wallpaper), wallpaper (Nero, Eclipse, Dune, Silk, Contour, your
photo), black (Neutral, Warm, Cool, OLED), clock (Grotesk, Serif, Mono, Stacked, Minimal), density
(Compact, Default, Roomy), corners (0–20), motion (Full, Reduced). The wallpapers are procedural in the
prototype. In the product they would be bundled images, generated once.

## 8. Components
- **Side tabs**: the space button on top (glyph + name), three round essentials, a "New tab" row with a
  key hint, then tabs. The active tab is a `lift` surface with the bar on its left. Hover is a 4.5 %
  white fill. The close button appears on hover and on the active tab.
- **Top tabs**: the space glyph, the round essentials, chips, then "+". The active chip is a `lift`
  surface with the bar under it.
- **Toolbar**: back, forward and reload; the address in a recessed well (lock, host, path, Shield with the
  page's count); customize, downloads and the menu. On the new tab page the address fades out, because
  the page's own search field is the field.
- **New tab page**: wallpaper, clock, date, search (DuckDuckGo), six favourites with real favicons and
  real names, one privacy line with the brand mark, and Customize. While the customize panel is open,
  the content moves aside so the preview stays visible.
- **Palette**: open tabs first, then actions with key hints, then web search. The bar
  glides to the selection, and each row says what Enter will do (Switch, Run, Search, Current tab).
- **Shield**: site, master switch, count with a meter, six real controls, "Settings for this site only",
  and a link to Shields settings. Sites without a measured count say "Not measured".
- **Settings**: navigation inside the page, a selected-section surface with the bar, a 30 px title,
  protection levels as three selectable cards (an outline glides between them), and flat rows with
  hairlines.

## 9. Superseded: Phase 1 concepts (reference only)
A Graphite (neutral #141416, Geist, no accent, sidebar 240 + toolbar 44), B Editorial (warm ink #131211,
Sitka serif masthead, vermilion mark), C Integrated (right-side control column, Segoe UI Variable). All
three were dropped as too sober.

## 10. Open points
- Hanken Grotesk ships three static weights (400, 500 and 600). The clock would look better with a light
  weight, which would have to be bundled (OFL) or replaced by Inter's variable axis.
- Sitka (Serif clock) is a Windows system font: rendering through GPUI/DirectWrite is untested.
- Light themes are not designed. The direction is black-based. (Since §14 there is a light mode.)
- Native feasibility to check in GPUI: the accent-tinted top light (one radial gradient per frame), the
  grain tile, the clock text gradient, and the popup shadows as separate DWM windows.
- Downloads, history and bookmarks views, onboarding and the tab-hover card are not designed yet.

## 11. GPUI feasibility (P1 spike)
Measured on the debug build (`gpui 0.2.2`, vendored), second monitor, 1280x820 window, window re-rendered
every frame (`VEIL_SPIKE` overlay, `ui-test-hooks` only: `browser_window/spike.rs`, driver
`scripts/perf/spike.ps1`). The window is not vsync
capped here (~175 frames/s, 5.8 ms per frame empty), so the interval shows the real cost. Release builds
are faster; treat the figures as an upper bound.

**Fonts.** Hanken Grotesk (Regular, Medium, SemiBold) and Geist Mono (Regular, Medium) are already in
`assets/fonts/{hanken-grotesk,geist}/` with their OFL files, byte-identical to the prototype's, and are
registered by `assets.rs` at startup. Use the family names `"Hanken Grotesk"` and `"Geist Mono"` with
`font_weight`. Nothing to add. Sitka (Serif clock) is a Windows system font and was not tested.

| Effect | Verdict | How | Cost (frame time delta) |
|---|---|---|---|
| Vertical accent-tinted top light | Works | `bg(linear_gradient(180., linear_color_stop(accent.opacity(.16), 0.), linear_color_stop(surface, 1.)))` on a rounded div. Exactly two stops, any angle, evaluated per pixel in the shader. | 200 cards of 380x240: +0.5 ms; one per surface: unmeasurable |
| Radial glow | Not supported (linear and slash pattern only) | A linear gradient (the prototype's light is vertical anyway), or a small pre-rendered radial image with `img()` | as one image |
| 1 px light edge on raised surfaces | Works, one limit | `border_t_1().border_color(white.opacity(.10))` on a rounded div. Borders have a width per side but a single colour, so the highlight is the top edge only, not a fade along the curve; for a fading highlight stack a 1 px high gradient quad | 200 cards: not measurable |
| Inset highlight / inset shadow | Not supported (shadows are outer only) | The top border above, or a 1 px quad inside the card | none |
| Soft shadow on popovers | Works (real Gaussian blur in the shader) | `.shadow(vec![BoxShadow { blur_radius: 40, offset y 20, spread -18 }, ..])`, several allowed. Limit: clipped to the window, so a popover leaving the window needs its own OS window | 100 popovers with 2 shadows: +1.2 ms; one popover about 0.01 ms |
| Grain (very light noise) | Works, but GPUI cannot tile | A white-noise tile (0 to 7 % alpha) as a `RenderImage` (premultiplied BGRA). Tiled by hand as a grid of `img()` (77 sprites cover 1400x800): +2.1 ms and p95 13 ms. Better: ONE image per surface, stretched (a 256 px tile is soft but invisible at this alpha) | one image: not measurable. A 1400x800 RGBA image is 4.5 MB, so keep it small and draw it only where the design has grain (NTP, raised surfaces) |
| Gradient on the clock text | Not supported (text colour is solid) | The same text drawn in N clipped bands (`overflow_hidden` rows, each showing the text offset by minus the band top), each band its own interpolated colour. 8 bands look like a true gradient at 136 px (checked in a screenshot) | one clock: +0.15 ms; 12 clocks: +2 ms. For a perfect gradient pre-render the digits to an image once per minute |
| Outlined text (Stacked clock stroke) | Not supported, not tested | Minutes in a 55 % tinted solid colour, or an SVG path | n/a |
| Animated accent, radius, black variant | Not a GPUI feature | `Animator` (`shell/motion.rs`) interpolates values per frame; interpolate the colours in the token layer | the existing frame cost |

Notes for P2:
- Everything above is plain `div` styling: no `unsafe`, no custom shader. Overlays over the page area
  still need the existing occluder mechanism, because the page is a native child window.
- Budget is not in the number of surfaces of a normal screen (tens) but in layers of large images. Do not
  stack large alpha images (4 full-window ones gave odd frame counts in the spike); one is enough.
- Re-run: `scripts/perf/spike.ps1` on a hooks build (`VEIL_SPIKE=grad|edge|shadow|text|grain|grainone`,
  `VEIL_SPIKE_N=count`).

## 12. Implementation status (P2, step 1)
In code: `veil-design/src/nero.rs` holds the four blacks (5 layers and 3 text tones each), the white
overlays, the eight accents, the density geometry, the fixed sizes, the radii (`control = round(r * 2 / 3)`),
the type scale and the motion tokens (durations, the three curves, the spring as `spring_stiffness(ms)` with
damping ratio 0.78). `nero::theme(black, accent)` is the "Nero" preset, first in `presets()`, and the
fallback theme. The shell reads `[nero]` (black, accent, corners, density) through `Tokens::with_nero` and
`theme::nero_theme`. Built so far:

| Piece | Where | Differs from the prototype |
|---|---|---|
| Toolbar, address well | `shell/view/toolbar.rs`, `address_bar.rs` (`Skin`) | The recessed well has no inset shadow (GPUI has none): a 1 px lip of light under it instead. The side tools are the arranged ones (D-031), not the prototype's three. |
| Sidebar (rows, Essentials, space, new tab, sections) | `shell/view/sidebar.rs` | The selected surface's top light is a top border (follows the corners, no fade along the curve). With "Quiet lists" on, the active row keeps the bar and its weight but no lifted surface. |
| Rail (collapsed) | `shell/view/rail.rs` | Essentials are round 36 (the prototype 38) so every rail item keeps one 40 px pitch for drag and drop. |
| Top tab strip | `shell/view/tabstrip.rs` | Tabs 32 high, 76 to 228 wide, gap 4; Essentials and pinned tabs round 32 on the raised black; the space shows its tile only (name in the tooltip and the menu). |
| Page card | `shell/view/signature.rs` | White 6 % ring and a 4 % lip under the bottom curve, drawn as borders. No deep drop shadow under the card: the gutters paint after it and the page is a native window. |
| The bar | `shell/view/bar.rs`, `shell/motion.rs` (`Glide`) | One window-level capsule on a spring (420 ms, damping 0.78) that follows the active tab across the list, the Essentials, the rail and the strip, keeps its velocity when retargeted mid-flight, and moves with its tab in the same frame when a list scrolls. Clipped by its tab's list once settled. The selection surface does not glide yet (it switches with the hover fade). |

## 13. The site look (D-043, 2026-12-13)
The browser takes the look of the project's website (unlistd.xyz), improved rather than rebuilt.
Nero stays; its defaults and a few pieces move to the site's base:

| Piece | Now | Where |
|---|---|---|
| Default black | Navy (the site's hue-218 neutrals), framed: pages darker than the chrome. Neutral, Warm, Cool and OLED stay as choices; saved settings keep theirs | `nero::Black::Navy`, `BlackVariant::Navy` |
| Default accent | Unlisted #80A7EA (the site's `--tint`); first of nine | `nero::ACCENTS[0]`, `AccentPreset::Unlisted` |
| Frame | 10 px gutter (`size::INSET`); page radius = corner setting + 4 (`radius::page`, default 14 + 4 = 18, the site's screen) | `nero.rs`, `chrome.rs`, `ntp.rs` |
| Top light | The light-and-grain image now carries the accent glow (hsl(accent hue, 70 %, 52 %) at 16 %, an ellipse at the top centre), regenerated off-thread only when the accent changes | `shell/light.rs` (`ensure`) |
| The bar | Inside its tab like the site's capsule: 3 px on the left edge of a side tab (tab height − 18), 40 % of a top tab's width (18 to 72 px) × 2 on its bottom edge; round items keep the outside bar. Glow 55 % | `shell/view/bar.rs` |
| New tab wallpaper | "Ambient" (default): the site's `.ambient` — four soft clouds, the shade, a top glow and a domain-warped halftone dot field (dots per 6 px cell), generated once per size and cached | `backgrounds/nero.rs` (`ambient_wall`) |
| New tab clock | Grotesk and Minimal clocks are light (400) | `ntp_clock.rs` |
| New tab foot | The site's dock: a frame-coloured tab rising from the bottom edge with concave 20 px corners, mono 11.5: a green dot that pings three times after the entrance then rests, "trackers blocked N", a hairline, and "customize" (opens the panel) | `shell/view/ntp.rs` (`ntp_foot`), `signature.rs` (`shell_dock_patch`) |
| Buttons on our pages | The site's buttons: 34 high, radius 10, 13 semibold. Primary = ink fill with page-colour text (hover: soft accent); normal = transparent with a 15 % ink hairline (hover: accent border, faint fill); danger = quiet red outline. Press moves 1 px down | `settings/controls.rs` (`site_button`) |
| Page headers | The site's chapter counter, Geist Mono 12: "10 / 13 —— settings" above a 36 px settings title; "01 / 04 ——" before the History, Bookmarks, Downloads and Archive titles | `settings/view.rs` (`chapter`), `library/view/frame.rs` |
| Settings rail | The selected section has the bar (3 px, with its glow) gliding between rows | `settings/view.rs` |
| Account page | Settings → Account (D-042): signed out, what it is and that nothing is sent; address + password (masked field) → "Sign in" (primary) and "Get a free address" (opens unlistd.xyz/register in a tab, only when clicked); a code step; signed in, the address, a mono "last sync" line with a status dot, the three sync switches, "Sync now", "Sign out" with "also delete the copy kept in my account"; session ended → password again; copy unreadable → "Sign in again" or "Replace the account copy" (confirmed) | `settings/account_page.rs`, `text_input.rs` (`set_masked`) |

Motion and idle: every new animation (the dock's rise and ping, the bar) runs only while it moves and
follows the motion speed and reduced motion; nothing repaints at idle. Measured on a debug build
(30 s, one core): the new tab page idles at ~2 % in both the old and the new look (the frames are the
search field's caret blink, every 530 ms, unchanged), web pages ~1 %.

## 14. Quiet (2026-12-13)
Quiet is Nero turned down: the accent marks state and does not shine, the frame is flat, labels are
plain sentence case. A cleanup pass (2026-12-13) removed the decorative parts below. Tokens live in `veil_design::nero` (design) and `NeroSettings` (settings); the shell
reads them through `shell::Tokens`. CSS px of the prototype = DIP.

| Token | Value | Where |
|---|---|---|
| Default tone | Graphite: void `#1E1E1E`, surface `#282828`, raised `#303030`, lift `#393939`, well `#2C2C2C`, t1 `#F8F8F8`, t2 `#D9D9D9`, t3 `#ABABAB`. Navy, Neutral, Warm, Cool, OLED stay; saved tones are kept | `nero::GRAPHITE`, `BlackVariant::Graphite` |
| Accents | Unlisted `#80A7EA` (default), Lilac `#B4A0FF`, Sage `#8FBFA0`, Amber `#E8B460`, Coral `#EE8A72`, Rose `#E58BB0`, Pearl `#D9D5CE`, Graphite `#9BA0A9`. Each ≥ 4.5:1 on surface and void. Old ids load: lime/mint → Sage, ember → Coral, sky → Unlisted | `nero::ACCENTS`, `AccentPreset` |
| Glow | Retired: `[nero] glow` still loads but validation forces it off; no control. No bar glow, no light from above; top lights (`hi`) are transparent and the Customize panel, its segmented knob, favourite tiles and the favourite editor have no top highlight | `NeroSettings::validated`, `Tokens::hi` |
| Overlays | line 7 %, strong line 12 %, hover 5 %, page edge 7 %, field edge 7 % (hover 12 %), focused field (address and new tab search): a 1 px neutral edge at 22 %, no halo, no glow, no key chip | `nero::overlay::FIELD_FOCUS_EDGE` |
| Page card | Hairline ring at 7 % plus a soft shadow (black 12 / 7 / 3 % rings); radius = the Corners setting (10 default; presets Sharp 4, Soft 10, Round 16); controls = radius − 3, fields ≥ 3 | `nero::radius`, `signature.rs` |
| Density | row / toolbar / strip / sidebar / font / field / inset: Compact 28/40/34/212/12/28/6, Default 32/44/40/232/13/32/8, Roomy 36/48/46/252/14/36/10 | `nero::Geometry`, `DensityMetrics` |
| Active tab | `[nero] marker`: None (the wash alone; default), Line (2 × 16 px accent line inside the row's left edge; underline on top tabs), Dot (6 px accent dot with a 2 px ring on the icon). Settings → Appearance and Customize | `TabMarker`, `bar.rs`, `sidebar.rs` |
| Labels | Section headers: sentence case, Hanken Grotesk 12.5, weight 600, muted. No uppercase, no letter spacing, no mono except keys ("Ctrl T"). No chapter counters ("settings 02 / 13", "01 / 04") above Quiet's settings and library titles. Settings page titles: 28/32, weight 500 | `theme::section_label`, `typography::SECTION_LABEL`, `SETTINGS_TITLE` |
| Motion | hover 140, tab in 200, select / bar 340, theme / accent / corners 250, wallpaper 300, new tab entrance ≤ 320 with 40–100 ms staggers and a 6 px rise. No press scale; no address shake (nothing in the omnibox refuses input except empty text) | `nero::motion`, `nero::ntp` |
| New tab page | The search field (560 × 46) and the favourites under it, centred a little above the middle; no header by default (`ClockStyle::None`; the retired `greeting` loads as None), the five clocks opt-in; no wallpaper by default; no footer text: a 30 px sliders icon button 14 px from the bottom-right corner (tooltip "Customize"). Sites without a favicon: their initial in muted ink, neutral (coloured monograms are an opt-in Details switch, default off) | `ntp.rs` (`ntp_quiet_foot`), `sidebar.rs` (`neutral_monogram`) |
| Settings › Appearance | Rows (label and short description left, control right): Mode, Tone (menu), Accent, Tab layout, Active tab, Corners, Density; then Text, Details (with a folded "Window tint" row), Advanced and a folded "Classic themes" row holding the old theme gallery | `settings/nero_look.rs`, `appearance.rs` (`item_classic_themes`, `item_colour`) |
| Light mode | `[nero] mode = "light"`. Neutral: frame `#F1F1F0`, page `#FFFFFF`, raised `#F7F7F6`, wash `#E3E3E1`, well `#EDEDEC`, ink `#171717`, muted `#555555`, faint `#616161` (darker than the prototype's `#6F6F6F` / `#A8A8A8` for 4.5:1 on the wash); Navy and Warm have their own; other tones draw the neutral. Overlays are black (7 / 12 %). The accent is darkened until it holds 4.5:1 on the page; on-accent text is white. Popovers and panels use the page white (`Tokens::pop`), shadows at a quarter. No System mode (no Windows app-theme reader in the shell). Web pages keep following Windows' own colour scheme | `nero::LIGHT*`, `light_layers`, `accent_on_light`, `theme_for`, `NeroMode` |

## 16. Online photographs (D-045, 2026-12-16)
- The first choice under Background in Customize is a card as wide as the panel (112 high) with the
  photograph showing now, its title and one line that says what happens ("Another one in each new tab",
  "Getting a photo…", "No connection: …"). Once chosen, below it: author (link) and Next photo, Change every
  (New tab, Hour, Day, Never), topics as chips (none chosen: all), the switch for the window's colours, and
  the whole collection folded, 24 at a time.
- On the new tab page one more 30 px button, an arrow, left of Customize: the next photograph.
- In the welcome and in Settings the card shows six photographs side by side (`nero_look::online_card`).
- The window's tone and accent fade to the photograph's together with it. Choosing a tone or an accent by
  hand keeps the window as it is and turns the switch off.

## 15. Scenes (D-044, 2026-12-16)
Supersedes in §14: default tone (Tide), new tab background (the scene's photograph), clock (Grotesk
shown), theme and wallpaper durations.

| Tone | `void` | `surface` | `raised` | `lift` | `well` | t1 / t2 / t3 |
|---|---|---|---|---|---|---|
| Tide (default) | #172438 | #212E42 | #29374B | #334156 | #253246 | #F6F9FC / #D3DAE3 / #A6ADB6 |
| Moss | #162821 | #21322B | #293B34 | #33453E | #25362F | #F6F9F8 / #D4DBD8 / #A8B0AD |
| Dusk | #2F1E27 | #392831 | #42303A | #4C3A44 | #3D2C35 | #FAF7F9 / #DFD6DB / #B2AAAE |
| Ember | #302017 | #3A2A22 | #43322A | #4D3C33 | #3E2E25 | #FAF8F6 / #DFD7D4 / #B2AAA7 |

| Scene | Tone | Accent | Mode |
|---|---|---|---|
| Ridge, Cape | Tide | Unlisted, Amber | dark |
| Lake, Aurora | Moss | Sage | dark |
| Dusk, Summit | Dusk | Coral, Rose | dark |
| Canyon | Ember | Coral | dark |
| Night | Navy | Unlisted | dark |
| Shade | Graphite | Pearl | dark |
| Snow / Shore / Sand | Tide / Moss / Ember | Unlisted / Sage / Coral | light |

- The photograph carries the colour; the interface around it stays flat and quiet. No blur, no
  glass: what sits on a photo (field, tiles, the Customize button) has its own solid surface.
- New tab page: the clock, the field and the favourites share one middle with the address field above
  them, and the visible block is centred in the height. The clock is one solid colour, without AM / PM
  (it pushed the digits off the middle). Names under the favourites are plain text with a soft shadow
  on photographs; the Add tile has none. The field says "Search the web": the address field's sentence
  is not repeated. The space tile shows only with two spaces or more.
- Photographs are made at the page's own physical pixels and painted one to one; tiles likewise.
- Photo tiles: corners 7, a 2 px accent ring 2 px outside when chosen, the name in white over a black
  shade at the bottom. Tones are dots split between the tone's tint and its window colour.
- Titles use the interface's family (Hanken Grotesk) everywhere; Inter is no longer used for them.
- An off switch has a visible track (text colour at 12 %, edge 18 %).

| Motion | ms | Curve | Notes |
|---|---|---|---|
| tone, accent or mode change | 320 | glide | every window colour; sliders answer at once |
| background change | 520 | inout | crossfade; the old one stays until the new one is ready |
| welcome: the photograph makes room | 520 | glide | reverses from where it is |
| welcome: first photograph settles | 1100 | glide | 4 % larger to its size; only there |

New tabs do not zoom: they open many times a day. With reduced motion all of these are immediate.

## 16. Dark, not black (D-046, 2026-12-16)
- Tones: the values in §2 and §15. The generated wallpapers (Nero, Dune, Silk, Eclipse, Contours) are drawn on the
  tone's page colour; in Light on Tide's.
- The space button is off by default (`tabs.space_button`, Settings > Tabs & Spaces).
- List pages (History, Bookmarks, Downloads, Privacy): one frame. Title 22 at x 24; rail 232 as in Settings, rows 34,
  the chosen one filled with the accent line at its left edge; content at most 840 wide. An empty list shows a 28 px
  glyph, one sentence and one hint in the middle (`library_window::empty_page`).
- Menus: rows 30. A menu opened from a button never covers it: it takes the room on the larger side and scrolls.
  Rows that cannot do anything on the present page are left out of the main menu.
- The shield's panel opens under the shield when opened from it, under the address bar when opened from the lock.
- A heading never repeats the heading above it: an item draws its own only in search results.
- Error pages say what happened and what to try; the engine's code is the small print.
