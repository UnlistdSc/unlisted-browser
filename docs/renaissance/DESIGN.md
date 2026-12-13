# Renaissance — shell design spec (Phase 1)

Tokens: `veil_design::renaissance` (palette, metrics, typography, motion). Render colours:
`shell::tokens::Tokens::new(dark)`. Never hard-code a colour or size in a view.

## Principles
One chrome surface (`canvas`) around one page card. Personality from proportion, rhythm and restraint:
no gradients, glow, glass, shadows on chrome, nested cards, pills, badges, uppercase labels or decorative icons.
Every control on screen has a real implementation; anything else is not drawn.

## Standard mode (window ≥ 900 px wide)
```
┌──────────────┬──────────────────────────────────────────────────────────┐
│ ▣ Personal ▾ ⧉│  ‹  ›  ↻   [ 🔒 example.com                    ]  ◈  ⋯ │ _ □ ✕ │  ← 40 px, canvas
│ + New tab     │┌────────────────────────────────────────────────────────┐ │
│               ││                                                        │ │
│ [ess][ess]    ││                    page card                           │ │
│ Pinned        ││           (radius 8, 6 px from right/bottom)           │ │
│ ▸ row         ││                                                        │ │
│ ───────────── ││                                                        │ │
│ ▌row (active) ││                                                        │ │
│  row          ││                                                        │ │
│               ││                                                        │ │
│ ⤓  ☰  ⚙       │└────────────────────────────────────────────────────────┘ │
└──────────────┴──────────────────────────────────────────────────────────┘
  232 px (drag 180–320)
```
- Window background = `canvas` everywhere outside the card. Sidebar and toolbar have no fill of their own and
  no divider between them: they are the same surface.
- Page card: left edge flush with the sidebar's right edge, top flush with the toolbar's bottom, 6 px (INSET)
  from the window's right and bottom edges, radius 8 (corner masks in `canvas`). No border, no shadow.
- Sidebar (top → bottom, horizontal padding 8, rows full width minus padding):
  1. Header, 40 px, aligned with the toolbar: space button (16 px space icon/emoji or initial, name 13/500,
     12 px chevron) opening the existing spaces menu; right: collapse button (sidebar icon, 28 px) = Ctrl+Shift+S.
     Empty header area is a window drag region (`.occlude()` + `WindowControlArea::Drag`), never over buttons.
  2. "New tab" row, 32 px: plus icon (muted) + "New tab" 13/400 `muted`; hover → `hover` fill, text `text`.
  3. Essentials (only if any): favicon tiles, 4 per row, 40×36, radius 6, `surface` fill; active tile `selected`.
  4. Pinned (only if any): label row 24 px "Pinned" 11/500 `muted`, then rows; folders as existing tree.
  5. Divider (1 px `divider`, 8 px vertical margin) only between two non-empty sections.
  6. Today tabs: rows.
  7. Bottom bar, 40 px: Downloads, History, Settings icon buttons (28 px, `muted` icons) left-aligned, gap 2.
     Each runs the existing command (Ctrl+J / Ctrl+H / Ctrl+,). Nothing else.
- Tab row, 32 px, radius 6, padding 0 8, gap 8: favicon 16 (letter tile fallback as today), title 13/400
  `text` truncated with ellipsis, right slot 20 px. States:
  - idle: no fill; hover: `hover` (80 ms); pressed: `pressed`; active: `selected` fill, title 13/500, and a
    2×14 px `text` bar 2 px inside the row's left edge (indicator is not colour-only).
  - loading: favicon replaced by a 12 px ring spinner in `muted` (only while `tab.loading`).
  - muted (TabUi.muted): 12 px speaker-off icon before the close slot. No audible indicator (not implemented).
  - close: 20 px button, `muted` × icon; visible on hover, keyboard focus, and for the active row; click closes.
  - middle-click closes if `tabs.middle_click_closes`. Right-click opens the existing tab menu.
  - Selecting a tab keeps it scrolled into view (existing `list_scroll`).
- Toolbar, 40 px, right of the sidebar: padding left 4, items vertically centred.
  `‹` `›` `↻/✕` 28 px icon buttons gap 2 (disabled = `disabled` colour, no hover, not clickable when
  can_go_back/forward is false; reload becomes stop while loading) · 8 px · omnibox (flex 1, max width 720,
  left-aligned) · 8 px · shield button · menu button (⋯) · 8 px ·
  caption buttons (46×40, native glyphs from "Segoe Fluent Icons": E921 min, E922 max / E923 restore,
  E8BB close; close hover #C42B1C with white glyph; others hover `hover`).
- Omnibox: 28 px, radius 6, fill `surface`, no border. Unfocused: 14 px lock/info/warning icon in `muted`
  (existing security state) + readable host (no scheme, no `www.`) 13/400 `text`, rest of the URL hidden.
  Focused: full URL selected (existing AddressBar behaviour), 1 px inset ring `focus` at 40 % alpha. Ctrl+L,
  Enter, Escape, suggestions: unchanged existing AddressBar entity — only its container is new.
- Shield button: shield icon `muted`; opens the existing site panel. No badge, no counter on the button.

## Compact mode (`sidebar_collapsed`)
Sidebar becomes a 44 px rail: space button (28 px, initial/emoji), + new tab, essentials + pinned + today as
28 px favicon buttons centred, active one with `selected` fill and the 2×14 bar at the rail's left edge,
bottom tools as icons. Every rail button has a tooltip (existing tooltip helper) with the full title.
Transition 200 ms ease-in-out on the width (Animator `Timing::LAYOUT`); labels fade out in the first 60 % on
collapse and fade in during the last 40 % on expand. Page rect follows D-R5 (resize once).

## New tab page (inside the card)
Card fill `surface`. One search field, width min(560, 70 % card), 40 px, radius 8, fill `canvas`, centred
horizontally at 36 % of the card height; placeholder "Search or enter address" `muted` 14/400; shares the
omnibox suggestions (existing `ntp_input`). Clock only if `new_tab.show_clock` (existing), 13/400 `muted`
above the field. No wordmark, cards, feeds or tips.

## Focus ring
Keyboard focus (existing `focus_visible::keyboard()`): 2 px `focus` ring, offset 0, radius of the element.
Never shown for pointer focus.

## Type
`Segoe UI Variable Text` (fallback `Segoe UI`), 13 body, 12 secondary, 11 labels, weights 400/500.

## Phase 1 review (2026-12-09)
- Visual direction kept: extend it to the whole application (Phases 2–4).
- New tab page: the search field lives **only in the page**. While the NTP is shown, the toolbar omnibox is
  empty with no placeholder and no icon; Ctrl+L and Ctrl+T focus the page field.
- Omnibox **centred** in the toolbar: max width 720, centred on the toolbar's own width; when the side
  clusters would overlap it, it shrinks (min 240) and stays between them (8 px gaps).

## Focus mode (Phase 2, Ctrl+Shift+F, `ShellState::focus_mode`)
Sidebar and toolbar leave the layout; the card keeps its 6 px inset on all four sides (the canvas frame is
the affordance and the window drag area). Pointer on the top 6 px edge for 250 ms (Animator-driven reveal,
not a timer as state) slides the toolbar down over the page as an overlay (occluder) with caption buttons;
leaving it hides it. Ctrl+Shift+F or Escape (when nothing else is open) exits. Distinct from F11 fullscreen.
The main menu lists "Focus mode Ctrl+Shift+F" and "Compact sidebar Ctrl+Shift+S" in the shell instead of
the classic "Compact mode Ctrl+Alt+C".

## Phase 6 — customisation (2026-12-09: like Zen Browser and more; every detail should be the user's choice)
- Every surface takes its colours from the active theme through `shell::tokens::Tokens::from_theme(&Theme)`; fixed tokens remain only as the "Renaissance" presets (the new default).
- Frame tint (Zen workspace gradient): 1–3 colours, angle, intensity, per space (`SpaceDef.tint`) or global (`appearance.tint`), plus `appearance.grain` texture. Painted on the frame (sidebar, toolbar band, gutters) only, never on the page.
- Layout freedom: sidebar left/right (`appearance.sidebar_right`), width, compact mode / auto-hide, page radius, gutters.
- Text: UI font, size, density. Motion: Motion Studio + reduce motion.
- Advanced: the theme editor edits every palette token; import/export/reset.
- Appearance page: preset gallery with real mini previews, Zen-like gradient picker (colour field with up to 3 draggable dots), accent swatches + custom hex, live apply.
