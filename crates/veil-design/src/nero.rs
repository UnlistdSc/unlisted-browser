//! "Nero" design tokens (docs/DESIGN_SYSTEM.md).
//!
//! A black object lit from above: five layers of black in four temperatures, one accent that
//! marks "you are here", geometry per density, one corner setting, and the motion tokens
//! (durations and curves). Pure data: no GPUI. The shell (`veil-ui` browser_window/shell)
//! turns these into render colours; views never use literals.

use crate::{Appearance, Color, Density as ThemeDensity, FontChoice, Material, MaterialKind, Metrics, Motion, Palette, Theme, Typography};

// ---- colour -----------------------------------------------------------------------------------

/// Temperature of the blacks ("Black" / "Tone" setting).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum Black {
    /// Quiet's neutral greys (Quiet, tone "neutral"): a dark grey frame
    /// around a lighter page card.
    Graphite,
    /// The site's navy (unlistd.xyz): a lighter navy frame around a darker screen.
    Navy,
    Neutral,
    Warm,
    Cool,
    Oled,
    /// The four colours of the main palette (docs/DESIGN_SYSTEM.md §2, "Scenes"): deep tints of
    /// one lightness ladder, made in OKLCH so they weigh the same next to a photograph.
    #[default]
    Tide,
    Moss,
    Dusk,
    Ember,
}

impl Black {
    pub const ALL: [Black; 10] = [
        Black::Tide,
        Black::Moss,
        Black::Dusk,
        Black::Ember,
        Black::Graphite,
        Black::Navy,
        Black::Neutral,
        Black::Warm,
        Black::Cool,
        Black::Oled,
    ];

    /// The temperature draws its pages as a card lighter than its frame.
    pub const fn carded(self) -> bool {
        matches!(self, Black::Graphite | Black::Tide | Black::Moss | Black::Dusk | Black::Ember)
    }

    /// The temperature draws its own pages darker than its frame (the site's screen in its frame).
    pub const fn framed(self) -> bool {
        matches!(self, Black::Navy)
    }

    pub const fn name(self) -> &'static str {
        match self {
            Black::Graphite => "Graphite",
            Black::Navy => "Navy",
            Black::Neutral => "Neutral",
            Black::Warm => "Warm",
            Black::Cool => "Cool",
            Black::Oled => "OLED",
            Black::Tide => "Tide",
            Black::Moss => "Moss",
            Black::Dusk => "Dusk",
            Black::Ember => "Ember",
        }
    }
}

/// The five layers of black and the three text tones of one temperature.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layers {
    /// Window, sidebar, tab strip, toolbar.
    pub void: Color,
    /// Our own pages (new tab page, settings).
    pub surface: Color,
    /// Essentials, controls, option cards.
    pub raised: Color,
    /// The selected tab, popovers, palette, menus.
    pub lift: Color,
    /// Recessed fields: address, search, segmented tracks.
    pub well: Color,
    /// Primary text.
    pub t1: Color,
    /// Idle tab titles, descriptions, icons.
    pub t2: Color,
    /// Hints, hosts, section labels (>= 4.7:1 on `lift`).
    pub t3: Color,
}

const fn c(v: u32) -> Color {
    Color::from_rgb_u32(v)
}

/// The site's palette (hue 218): `void` is its frame `hsl(218 30% 8.4%)`, `surface` its screen
/// `hsl(218 28% 5%)` (darker than the frame: our pages are the screen the frame holds), text its
/// ink, muted and faint (faint lifted to 4.7:1 on `lift`).
pub const NAVY: Layers = Layers {
    void: c(0x0F141C),
    surface: c(0x090C10),
    raised: c(0x161C26),
    lift: c(0x1E2531),
    well: c(0x0A0E14),
    t1: c(0xE9ECF1),
    t2: c(0xAAB1BE),
    t3: c(0x8790A0),
};

/// Quiet's greys (prototype v3 tone "neutral"): frame `#131313`, page card `#1C1C1C` (our pages
/// are lighter than the frame, the opposite of Navy), raised `#232323`, selected `#2A2A2A`, the
/// well a touch darker than raised. Muted text is lifted from the prototype's `#959595` and faint
/// from its `#626262`, so faint reads at 4.5:1 on the selected row and stays a step below muted.
pub const GRAPHITE: Layers = Layers {
    void: c(0x131313),
    surface: c(0x1C1C1C),
    raised: c(0x232323),
    lift: c(0x2A2A2A),
    well: c(0x202020),
    t1: c(0xEDEDED),
    t2: c(0xA3A3A3),
    t3: c(0x919191),
};

pub const NEUTRAL: Layers = Layers {
    void: c(0x060607),
    surface: c(0x0C0C0E),
    raised: c(0x141417),
    lift: c(0x1B1B1F),
    well: c(0x020203),
    t1: c(0xF3F3F5),
    t2: c(0xA9A9B2),
    t3: c(0x878791),
};

pub const WARM: Layers = Layers {
    void: c(0x080706),
    surface: c(0x0E0C0B),
    raised: c(0x171412),
    lift: c(0x1F1B18),
    well: c(0x030202),
    t1: c(0xF5F1EB),
    t2: c(0xB1AAA1),
    t3: c(0x8D867C),
};

pub const COOL: Layers = Layers {
    void: c(0x05070A),
    surface: c(0x0A0D11),
    raised: c(0x12161C),
    lift: c(0x191E25),
    well: c(0x020304),
    t1: c(0xF0F3F7),
    t2: c(0xA4ACB7),
    t3: c(0x828A96),
};

pub const OLED: Layers = Layers {
    void: c(0x000000),
    surface: c(0x000000),
    raised: c(0x0F0F11),
    lift: c(0x18181B),
    well: c(0x000000),
    t1: c(0xF3F3F5),
    t2: c(0xA9A9B2),
    t3: c(0x878791),
};

// The main palette. Each colour keeps the same OKLCH lightness per layer (frame .205, page .242,
// well .256, raised .272, selected .302, text .968 / .79 / .70) and changes only hue and chroma:
// Tide 258, Moss 168, Dusk 345, Ember 48. Faint text reads at 4.5:1 on every layer.

/// Deep sea blue, around the brand's own tint (#80A7EA). The default.
pub const TIDE: Layers = Layers {
    void: c(0x0C1728),
    surface: c(0x142032),
    raised: c(0x1A273A),
    lift: c(0x202F44),
    well: c(0x172335),
    t1: c(0xF2F5F8),
    t2: c(0xB2BBC8),
    t3: c(0x969FAD),
};

/// Forest green.
pub const MOSS: Layers = Layers {
    void: c(0x0C1B15),
    surface: c(0x14231D),
    raised: c(0x1B2B25),
    lift: c(0x20332C),
    well: c(0x172721),
    t1: c(0xF2F5F4),
    t2: c(0xB3BDB9),
    t3: c(0x96A19D),
};

/// Wine, the sky after sunset.
pub const DUSK: Layers = Layers {
    void: c(0x20121A),
    surface: c(0x291B23),
    raised: c(0x31222A),
    lift: c(0x392832),
    well: c(0x2C1E26),
    t1: c(0xF6F3F5),
    t2: c(0xC2B7BD),
    t3: c(0xA69BA1),
};

/// Burnt earth.
pub const EMBER: Layers = Layers {
    void: c(0x20140E),
    surface: c(0x291D17),
    raised: c(0x31241D),
    lift: c(0x392B23),
    well: c(0x2C201A),
    t1: c(0xF6F4F3),
    t2: c(0xC1B8B4),
    t3: c(0xA69C97),
};

pub const fn layers(b: Black) -> Layers {
    match b {
        Black::Graphite => GRAPHITE,
        Black::Navy => NAVY,
        Black::Neutral => NEUTRAL,
        Black::Warm => WARM,
        Black::Cool => COOL,
        Black::Oled => OLED,
        Black::Tide => TIDE,
        Black::Moss => MOSS,
        Black::Dusk => DUSK,
        Black::Ember => EMBER,
    }
}

/// Overlays (alpha 0..1; white over the dark tones, black over Light): hairlines, hover and press
/// washes, the 1 px top light of raised surfaces (other themes in the shell; the Nero theme, Quiet,
/// has no light from above: its raised surfaces carry a full hairline instead).
pub mod overlay {
    /// Hairlines (`line`).
    pub const LINE: f32 = 0.07;
    /// Stronger hairline (`line2`): hovered field edges, menu outlines.
    pub const LINE_STRONG: f32 = 0.12;
    /// 1 px top highlight of raised surfaces (`hi`).
    pub const HI: f32 = 0.075;
    /// The selected tab's top highlight.
    pub const HI_SELECTED: f32 = 0.085;
    /// Hover wash of rows and tabs.
    pub const HOVER: f32 = 0.05;
    /// Hover wash of icon buttons.
    pub const HOVER_BUTTON: f32 = 0.06;
    /// Press wash.
    pub const PRESS: f32 = 0.07;
    /// The page frame's outline.
    pub const PAGE_EDGE: f32 = 0.07;
    /// The address field's edge at rest / hovered.
    pub const FIELD_EDGE: f32 = 0.07;
    pub const FIELD_EDGE_HOVER: f32 = 0.12;
    /// Quiet: a search or address field's 1 px neutral edge while editing (no halo, no glow).
    pub const FIELD_FOCUS_EDGE: f32 = 0.22;
    /// The page card's soft shadow: three 1 px rings of black under the hairline, fading out.
    pub const PAGE_SHADOW: [f32; 3] = [0.12, 0.07, 0.03];
    /// Key hint chip fill.
    pub const KBD: f32 = 0.045;
}

/// One accent ("Accent" setting): marks state, never a large fill.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Accent {
    pub id: &'static str,
    pub name: &'static str,
    pub color: Color,
}

/// The eight accents of Quiet, in picker order (prototype v3 `ACC`). "Unlisted" is the site's
/// tint `hsl(218 72% 71%)` and the default.
pub const ACCENTS: [Accent; 8] = [
    Accent { id: "unlisted", name: "Unlisted", color: c(0x80A7EA) },
    Accent { id: "lilac", name: "Lilac", color: c(0xB4A0FF) },
    Accent { id: "sage", name: "Sage", color: c(0x8FBFA0) },
    Accent { id: "amber", name: "Amber", color: c(0xE8B460) },
    Accent { id: "coral", name: "Coral", color: c(0xEE8A72) },
    Accent { id: "rose", name: "Rose", color: c(0xE58BB0) },
    Accent { id: "pearl", name: "Pearl", color: c(0xD9D5CE) },
    Accent { id: "graphite", name: "Graphite", color: c(0x8A8F98) },
];

pub const DEFAULT_ACCENT: Accent = ACCENTS[0];

/// Text on an accent fill (>= 4.5:1 on every accent).
pub const ON_ACCENT: Color = c(0x0A0A0B);
/// Destructive actions and errors only.
pub const DANGER: Color = c(0xFF6B6B);
/// Real confirmed success only.
pub const SUCCESS: Color = c(0x43E5A8);
/// Glow of the bar: the accent at this alpha, blurred [`BAR_GLOW_BLUR`] px.
pub const BAR_GLOW_ALPHA: f32 = 0.55;
pub const BAR_GLOW_BLUR: f32 = 10.0;
/// Soft focus halo: the accent at this alpha, [`FOCUS_HALO`] px wide.
pub const FOCUS_HALO_ALPHA: f32 = 0.14;
pub const FOCUS_HALO: f32 = 3.0;

/// `over` composited over the opaque `base` at `alpha` (0..1).
pub fn blend(base: Color, over: Color, alpha: f32) -> Color {
    let a = alpha.clamp(0.0, 1.0);
    let ch = |b: u8, o: u8| (f32::from(b) + (f32::from(o) - f32::from(b)) * a).round() as u8;
    Color::rgb(ch(base.r, over.r), ch(base.g, over.g), ch(base.b, over.b))
}

const WHITE: Color = Color::rgb(0xFF, 0xFF, 0xFF);

// ---- geometry ---------------------------------------------------------------------------------

/// Density ("Density" setting).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum Density {
    Compact,
    #[default]
    Default,
    Roomy,
}

impl Density {
    /// The theme model's density levels map one to one.
    pub const fn from_theme(d: ThemeDensity) -> Self {
        match d {
            ThemeDensity::Compact => Density::Compact,
            ThemeDensity::Comfortable => Density::Default,
            ThemeDensity::Spacious => Density::Roomy,
        }
    }
}

/// Sizes that follow the density, in DIP.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Geometry {
    /// Side tab row.
    pub row: f32,
    /// Toolbar (and the window controls' height).
    pub toolbar: f32,
    /// Top tab strip.
    pub strip: f32,
    /// Sidebar width.
    pub sidebar: f32,
    /// Tab titles and rows.
    pub font: f32,
    /// Address field height.
    pub field: f32,
    /// Gap between the page card and the frame's edges (Quiet: 6 / 8 / 10).
    pub inset: f32,
}

pub const fn geometry(d: Density) -> Geometry {
    match d {
        Density::Compact => Geometry { row: 28.0, toolbar: 40.0, strip: 34.0, sidebar: 212.0, font: 12.0, field: 28.0, inset: 6.0 },
        Density::Default => Geometry { row: 32.0, toolbar: 44.0, strip: 40.0, sidebar: 232.0, font: 13.0, field: 32.0, inset: 8.0 },
        Density::Roomy => Geometry { row: 36.0, toolbar: 48.0, strip: 46.0, sidebar: 252.0, font: 14.0, field: 36.0, inset: 10.0 },
    }
}

/// Fixed sizes (all densities).
pub mod size {
    /// Collapsed rail width.
    pub const RAIL: f32 = 60.0;
    /// Gap between the page and the window edges at the default density (right and bottom; in
    /// top-tab mode also left). The density's own is `Geometry::inset`.
    pub const INSET: f32 = 8.0;
    /// Icon button hit area and its glyph.
    pub const BUTTON: f32 = 32.0;
    pub const BUTTON_ICON: f32 = 18.0;
    /// Icons in rows and fields.
    pub const ICON: f32 = 16.0;
    pub const ICON_SMALL: f32 = 12.0;
    /// Native caption button width.
    pub const CAPTION_W: f32 = 46.0;
    /// Horizontal padding of the sidebar's sections.
    pub const SIDE_PAD: f32 = 8.0;
    /// Gap between side tab rows / top tabs.
    pub const ROW_GAP: f32 = 2.0;
    pub const TAB_GAP: f32 = 4.0;
    /// Round essentials: in the sidebar and in the top strip.
    pub const ESSENTIAL: f32 = 38.0;
    pub const ESSENTIAL_GAP: f32 = 8.0;
    /// Top tabs: height inside the strip, width range.
    pub const TOP_TAB_H: f32 = 32.0;
    pub const TOP_TAB_MIN_W: f32 = 76.0;
    pub const TOP_TAB_MAX_W: f32 = 228.0;
    /// Rail items (tabs as squares) and their gap.
    pub const RAIL_ITEM_W: f32 = 40.0;
    pub const RAIL_ITEM_H: f32 = 36.0;
    pub const RAIL_GAP: f32 = 4.0;
    /// The space glyph tile.
    pub const SPACE_GLYPH: f32 = 22.0;
    pub const SPACE_GLYPH_RADIUS: f32 = 7.0;
    /// Close button of a tab and its glyph.
    pub const CLOSE: f32 = 24.0;
    pub const CLOSE_ICON: f32 = 13.0;
    /// The bar: beside a side tab (w x h) and under a top tab or a round essential.
    pub const BAR_SIDE: (f32, f32) = (2.0, 16.0);
    pub const BAR_UNDER: (f32, f32) = (18.0, 2.0);
    /// Widest the bar under a top tab grows (40 % of the tab).
    pub const BAR_UNDER_MAX_W: f32 = 72.0;
    /// Space above and below the bar inside a side tab.
    pub const BAR_SIDE_INSET: f32 = 7.0;
    /// Distance of the bar from the tab's edge (left of a side tab, below a top tab).
    pub const BAR_SIDE_GAP: f32 = 5.0;
    pub const BAR_UNDER_GAP: f32 = 1.0;
    /// The Dot marker: its size and the ring of the selected wash around it.
    pub const MARKER_DOT: f32 = 6.0;
    pub const MARKER_DOT_RING: f32 = 2.0;
}

/// Corner radii from the one "Corners" setting `r` (0..=20).
pub mod radius {
    /// Quiet's "soft" corners: page card 10, rows and fields 7 (presets: sharp 4, round 16).
    pub const DEFAULT: f32 = 10.0;
    pub const SHARP: f32 = 4.0;
    pub const ROUND: f32 = 16.0;
    pub const MAX: f32 = 20.0;
    /// The key-hint chip ("Ctrl T"): fixed, it does not follow the corner setting.
    pub const KBD: f32 = 4.0;

    pub fn clamp(r: f32) -> f32 {
        if r.is_finite() { r.clamp(0.0, MAX) } else { DEFAULT }
    }
    /// Page, popovers, panels.
    pub fn panel(r: f32) -> f32 {
        clamp(r)
    }
    /// Controls and tabs: round(r x 2/3).
    pub fn control(r: f32) -> f32 {
        (clamp(r) * 2.0 / 3.0).round()
    }
    /// Fields (address, search): the rows' radius (Quiet `--r-s`), at least 3.
    pub fn field(r: f32) -> f32 {
        control(r).max(3.0)
    }
    /// The page card inside the frame: the setting itself (Quiet `--r`).
    pub fn page(r: f32) -> f32 {
        clamp(r)
    }
}

/// Type tokens. The family names are the one place to switch fonts.
pub mod typography {
    /// Interface face (bundled, registered by `veil-ui/src/assets.rs`).
    pub const UI_FONT: &str = "Hanken Grotesk";
    /// Key hints and counters (bundled).
    pub const MONO_FONT: &str = "Geist Mono";
    /// Address field text.
    pub const ADDRESS: f32 = 13.5;
    pub const DESCRIPTION: f32 = 13.0;
    pub const SECTION_TITLE: f32 = 15.0;
    pub const PAGE_TITLE: f32 = 30.0;
    pub const KBD: f32 = 11.0;
    pub const LABEL: f32 = 12.0;
    /// Quiet's section headers: sentence case in the interface face, weight 600, muted.
    pub const SECTION_LABEL: f32 = 12.5;
    /// The settings page title (weight 500).
    pub const SETTINGS_TITLE: f32 = 28.0;
}

/// The command palette (prototype `#pal`).
pub mod palette {
    /// Width (the window permitting) and distance below the page's top edge.
    pub const WIDTH: f32 = 640.0;
    pub const TOP: f32 = 48.0;
    /// Tallest it grows.
    pub const MAX_H: f32 = 480.0;
    /// The search field: height and text.
    pub const INPUT_H: f32 = 56.0;
    pub const INPUT: f32 = 17.0;
    /// Rows, group labels and the key hint bar.
    pub const ROW_H: f32 = 42.0;
    pub const HEADER_H: f32 = 30.0;
    pub const FOOTER_H: f32 = 38.0;
    /// Space above and below the rows; inset of the rows and the selection from the sides.
    pub const LIST_PAD: f32 = 6.0;
    pub const LIST_INSET: f32 = 8.0;
    /// A row's text starts this far into it.
    pub const ROW_INDENT: f32 = 22.0;
    /// Text: title, host, what Enter does, group label, key hints.
    pub const TITLE: f32 = 14.0;
    pub const HOST: f32 = 13.0;
    pub const VERB: f32 = 12.5;
    pub const GROUP: f32 = 12.0;
    pub const FOOT: f32 = 12.0;
    /// The site icon and its corners.
    pub const FAVICON: f32 = 16.0;
    pub const FAVICON_R: f32 = 3.0;
    /// The selected row's wash (white over the popover).
    pub const SELECT_WASH: f32 = 0.065;
    /// A title is cut at this width so the host stays readable.
    pub const TITLE_MAX_W: f32 = 330.0;
}

/// The new tab page and its Customize panel (prototype `#ntp`, `#custom`).
pub mod ntp {
    /// Windows' serif display face for the Serif clock (Georgia where it is missing).
    pub const SERIF_FONT: &str = "Sitka Banner";
    /// The big clock per style: Grotesk and Serif, Mono, Stacked (two lines).
    pub const CLOCK: f32 = 136.0;
    pub const CLOCK_MONO: f32 = 104.0;
    pub const CLOCK_STACKED: f32 = 118.0;
    /// Stacked line height as a fraction of its size.
    pub const STACKED_LINE: f32 = 0.86;
    /// The Minimal clock (top left) and its date.
    pub const MINI_CLOCK: f32 = 32.0;
    pub const MINI_DATE: f32 = 14.0;
    /// "AM" / "PM" beside the big clock.
    pub const SUFFIX: f32 = 20.0;
    pub const DATE: f32 = 16.0;
    pub const SEARCH: f32 = 14.0;
    /// Quiet: the Customize button this far from the page's bottom-right corner, and its size.
    pub const CUSTOMIZE_INSET: f32 = 14.0;
    pub const CUSTOMIZE_BUTTON: f32 = 30.0;
    pub const FAVORITE: f32 = 12.5;
    pub const FOOT: f32 = 13.0;
    /// Customize panel: title, section titles, options, clock samples and their names, the
    /// names on wallpaper thumbnails, the footer and the corner value.
    pub const PANEL_TITLE: f32 = 15.0;
    pub const PANEL_SECTION: f32 = 12.5;
    pub const PANEL_OPTION: f32 = 13.0;
    pub const PANEL_CLOCK: f32 = 17.0;
    pub const PANEL_CLOCK_MONO: f32 = 15.0;
    pub const PANEL_CLOCK_MINI: f32 = 12.0;
    pub const PANEL_CLOCK_NAME: f32 = 10.5;
    pub const PANEL_THUMB: f32 = 11.5;
    pub const PANEL_FOOT: f32 = 12.5;
    pub const PANEL_VALUE: f32 = 12.0;

    /// Layout (DIP).
    pub const DATE_GAP: f32 = 2.0;
    /// More of it under the Serif clock, whose 3, 4, 5, 7 and 9 reach below the line.
    pub const SERIF_DROP: f32 = 18.0;
    pub const SEARCH_GAP: f32 = 34.0;
    pub const SEARCH_W: f32 = 560.0;
    pub const SEARCH_H: f32 = 46.0;
    pub const FAVS_GAP: f32 = 26.0;
    pub const FAV_W: f32 = 84.0;
    pub const FAV_TILE: f32 = 56.0;
    pub const FAV_ICON: f32 = 24.0;
    pub const FAV_SPACING: f32 = 14.0;
    /// Room kept under the centred column (the footer).
    pub const BOTTOM: f32 = 20.0;
    /// The clock sweep (the bar under the clock): width, gap under the digits.
    pub const SWEEP_W: f32 = 44.0;
    pub const SWEEP_GAP: f32 = 14.0;
    /// Customize panel: width, distance from the page edges, and how far the page's column
    /// moves aside while it is open.
    pub const PANEL_W: f32 = 372.0;
    pub const PANEL_MARGIN: f32 = 10.0;
    pub const PANEL_SHIFT: f32 = 190.0;

    /// Entrance timeline (ms at 1x): wallpaper fade-in, clock wipe (and the sweep 120 ms
    /// longer), the rise of the parts below and its delays.
    /// Quiet: the whole entrance plays within about 320 ms (a row of six favourites).
    pub const WALL_IN: u64 = 300;
    pub const WIPE: u64 = 300;
    pub const SWEEP_TAIL: u64 = 60;
    pub const WIPE_DELAY: u64 = 20;
    pub const RISE: u64 = 220;
    pub const DATE_DELAY: u64 = 40;
    pub const SEARCH_DELAY: u64 = 50;
    pub const FAVS_DELAY: u64 = 60;
    pub const FAV_STAGGER: u64 = 6;
    pub const FOOT_DELAY: u64 = 100;
    /// Clock style change: the old one leaves in 140 ms, the new one wipes in.
    pub const CLOCK_OUT: u64 = 120;
    /// How far the rising parts travel (DIP): a small rise.
    pub const RISE_Y: f32 = 6.0;
    /// The dock (the site's `.dock`): height, the radius of its top corners and of the concave
    /// corners it grows out of the frame with, its mono text, and the blocked dot's ping (each
    /// ping in ms and how many play after the entrance before the dot rests).
    pub const DOCK_H: f32 = 34.0;
    pub const DOCK_R: f32 = 20.0;
    pub const DOCK_TEXT: f32 = 11.5;
    pub const PING: u64 = 2400;
    pub const PINGS: u32 = 3;
}

// ---- motion -----------------------------------------------------------------------------------

/// Durations (ms at 1x) and curves. "Chrome first, page last": the web page's rect never
/// interpolates, it snaps once.
pub mod motion {
    use crate::Easing;

    /// Entrances, moves into place.
    pub const GLIDE: Easing = Easing { x1: 0.22, y1: 1.0, x2: 0.36, y2: 1.0 };
    /// Leaving.
    pub const EXIT: Easing = Easing { x1: 0.4, y1: 0.0, x2: 1.0, y2: 1.0 };
    /// On-screen morphs (sidebar fold, deal, clock wipe).
    pub const INOUT: Easing = Easing { x1: 0.65, y1: 0.0, x2: 0.35, y2: 1.0 };

    /// The spring of the selection surface, the bar, switches and tab reflow: damping ratio and
    /// the number of oscillation cycles over the token's duration (the prototype's CSS
    /// `linear()` curve: zeta 0.78, 1.55 cycles over the duration, about 2 % overshoot).
    pub const SPRING_ZETA: f32 = 0.78;
    pub const SPRING_CYCLES: f32 = 1.55;

    /// Stiffness (unit mass, 1/s^2) of the spring that plays out over `ms`.
    pub fn spring_stiffness(ms: u64) -> f32 {
        let secs = (ms.max(1) as f32) / 1000.0;
        let w = 2.0 * std::f32::consts::PI * SPRING_CYCLES / secs;
        w * w
    }

    // Quiet (Search's quieter timings): 140 ms hovers, tab moves on a ~340 ms spring, short
    // entrances, 250 ms cross-fades.
    pub const HOVER: u64 = 140;
    pub const PRESS: u64 = 70;
    pub const SWITCH: u64 = 300;
    /// Tab select: the selection surface; the bar travels a little longer.
    pub const SELECT: u64 = 340;
    pub const BAR: u64 = 340;
    pub const TAB_IN: u64 = 200;
    pub const TAB_OUT: u64 = 170;
    pub const TAB_GAP_CLOSE: u64 = 220;
    pub const MENU_IN: u64 = 220;
    pub const MENU_OUT: u64 = 140;
    pub const PALETTE_IN: u64 = 220;
    pub const PALETTE_OUT: u64 = 140;
    pub const PANEL_IN: u64 = 320;
    pub const PANEL_OUT: u64 = 140;
    /// Sidebar fold / unfold; the page snaps at the midpoint.
    pub const SIDEBAR: u64 = 340;
    /// Side <-> top tabs ("deal"); the page snaps at 86 %.
    pub const DEAL: u64 = 900;
    /// Space switch: the old tabs leave (each 12 ms after the one before), then the new ones
    /// come in (each 28 ms after the one before, the first `SPACE_STAGGER_MAX` staggered).
    pub const SPACE_OUT: u64 = 150;
    pub const SPACE_IN: u64 = 300;
    pub const SPACE_STAGGER_OUT: u64 = 12;
    pub const SPACE_STAGGER_IN: u64 = 28;
    pub const SPACE_STAGGER_MAX: u64 = 10;
    pub const NTP: u64 = 320;
    pub const THEME: u64 = 320;
    pub const ACCENT: u64 = 250;
    /// One background crossing into the next.
    pub const WALLPAPER: u64 = 520;
    pub const CORNERS: u64 = 250;
    pub const COUNT: u64 = 700;
}

// ---- light ------------------------------------------------------------------------------------

/// Quiet's Light mode (prototype v3 `data-mode="light"`): frame `#F1F1F0`, page card `#FFFFFF`,
/// raised `#F7F7F6`, selected wash `#E3E3E1`, ink `#171717`. Muted and faint are darker than the
/// prototype's (`#6F6F6F`, `#A8A8A8`) so faint still reads at 4.5:1 on the frame and the pages.
/// Overlays flip to black (hairlines 7 % / 12 %, hover 5 %).
pub const LIGHT: Layers = Layers {
    void: c(0xF1F1F0),
    surface: c(0xFFFFFF),
    raised: c(0xF7F7F6),
    lift: c(0xE3E3E1),
    well: c(0xEDEDEC),
    t1: c(0x171717),
    t2: c(0x555555),
    t3: c(0x616161),
};

/// Light Navy (prototype `[data-mode="light"][data-tone="navy"]`).
pub const LIGHT_NAVY: Layers = Layers {
    void: c(0xEDF0F5),
    surface: c(0xFFFFFF),
    raised: c(0xF5F7FA),
    lift: c(0xDCE2EB),
    well: c(0xE8ECF2),
    t1: c(0x141A24),
    t2: c(0x4A5363),
    t3: c(0x5A6372),
};

/// Light Warm (prototype `[data-mode="light"][data-tone="warm"]`).
pub const LIGHT_WARM: Layers = Layers {
    void: c(0xF3F0EB),
    surface: c(0xFFFEFC),
    raised: c(0xF8F5F1),
    lift: c(0xE4DED6),
    well: c(0xEEEAE4),
    t1: c(0x1C1915),
    t2: c(0x544C43),
    t3: c(0x655C52),
};

/// Light Tide.
pub const LIGHT_TIDE: Layers = Layers {
    void: c(0xEAF0F8),
    surface: c(0xFDFDFF),
    raised: c(0xF4F7FC),
    lift: c(0xD7E0EF),
    well: c(0xE2E9F3),
    t1: c(0x121B29),
    t2: c(0x445163),
    t3: c(0x536073),
};

/// Light Moss.
pub const LIGHT_MOSS: Layers = Layers {
    void: c(0xEAF1EE),
    surface: c(0xFDFEFD),
    raised: c(0xF4F8F6),
    lift: c(0xD7E3DE),
    well: c(0xE2EBE7),
    t1: c(0x121E19),
    t2: c(0x45544D),
    t3: c(0x54635D),
};

/// Light Dusk.
pub const LIGHT_DUSK: Layers = Layers {
    void: c(0xF4EDF0),
    surface: c(0xFEFDFE),
    raised: c(0xFAF5F7),
    lift: c(0xE8DCE2),
    well: c(0xEEE6EA),
    t1: c(0x22171D),
    t2: c(0x5A4B53),
    t3: c(0x695A62),
};

/// Light Ember.
pub const LIGHT_EMBER: Layers = Layers {
    void: c(0xF4EEEB),
    surface: c(0xFEFDFD),
    raised: c(0xF9F6F4),
    lift: c(0xE7DDD8),
    well: c(0xEEE7E3),
    t1: c(0x221814),
    t2: c(0x594D47),
    t3: c(0x695C55),
};

/// The Light layers of a tone: the main palette, Navy and Warm keep their temperature, the others
/// are neutral.
pub const fn light_layers(b: Black) -> Layers {
    match b {
        Black::Navy => LIGHT_NAVY,
        Black::Warm => LIGHT_WARM,
        Black::Tide => LIGHT_TIDE,
        Black::Moss => LIGHT_MOSS,
        Black::Dusk => LIGHT_DUSK,
        Black::Ember => LIGHT_EMBER,
        _ => LIGHT,
    }
}

/// Destructive actions and confirmed success on Light (the dark tones' are too pale on white).
pub const DANGER_LIGHT: Color = c(0xC23A3A);
pub const SUCCESS_LIGHT: Color = c(0x1F7A50);

/// The accent as Light draws it: darkened toward black until it holds 4.5:1 on `page` (the
/// presets are pale tints made for the dark tones; on white they would not read).
pub fn accent_on_light(accent: Color, page: Color) -> Color {
    const BLACK: Color = Color::rgb(0, 0, 0);
    let mut a = 0.0;
    let mut out = accent;
    while out.contrast_ratio(page) < 4.5 && a < 1.0 {
        a += 0.02;
        out = blend(accent, BLACK, a);
    }
    out
}

// ---- theme ------------------------------------------------------------------------------------

/// The Nero theme for a temperature and an accent (Dark). The theme model carries the base layers;
/// `raised`, `lift` and `well` are `elevated`, `selected` and `field`.
pub fn theme(black: Black, accent: Color) -> Theme {
    theme_for(black, accent, false)
}

/// The Nero theme in Dark or Light (Quiet's mode setting). Light uses the tone's Light layers,
/// black overlays, an accent darkened to read on white and white text on it.
pub fn theme_for(black: Black, accent: Color, light: bool) -> Theme {
    let l = if light { light_layers(black) } else { layers(black) };
    let g = geometry(Density::Default);
    let ink = if light { Color::rgb(0, 0, 0) } else { WHITE };
    let on = |a: f32| blend(l.void, ink, a);
    let accent = if light { accent_on_light(accent, l.surface) } else { accent };
    let accent_text = if light && WHITE.contrast_ratio(accent) >= 4.5 { WHITE } else { ON_ACCENT };
    Theme {
        // One name for every temperature: the theme setting stays "nero" and the black and the
        // accent are settings of their own (`[nero]`).
        name: "Nero".to_owned(),
        appearance: if light { Appearance::Light } else { Appearance::Dark },
        palette: Palette {
            window_bg: l.void,
            sidebar: l.void,
            surface: l.surface,
            elevated: l.raised,
            border: on(overlay::LINE),
            text: l.t1,
            text_secondary: l.t2,
            text_muted: l.t3,
            accent,
            accent_text,
            danger: if light { DANGER_LIGHT } else { DANGER },
            focus_ring: accent,
            selection: accent.with_alpha(0x38),
            hover: Some(on(overlay::HOVER)),
            pressed: Some(on(overlay::PRESS)),
            selected: Some(l.lift),
            border_strong: Some(on(overlay::LINE_STRONG)),
            success: Some(if light { SUCCESS_LIGHT } else { SUCCESS }),
            toolbar: Some(l.void),
            field: Some(l.well),
        },
        metrics: Metrics {
            radius_sm: radius::control(radius::DEFAULT),
            radius_md: radius::control(radius::DEFAULT),
            radius_lg: radius::panel(radius::DEFAULT),
            border_opacity: 1.0,
            toolbar_height: g.toolbar,
            tab_height: g.row,
            sidebar_width: g.sidebar,
            density: ThemeDensity::Comfortable,
        },
        // Hanken Grotesk everywhere, URLs included (the prototype); Geist Mono only for key hints.
        typography: Typography { ui_font: FontChoice::HankenGrotesk, mono_font: FontChoice::HankenGrotesk, ui_font_size: 13.0 },
        motion: Motion::default(),
        material: Material { kind: MaterialKind::Solid, glass_intensity: 0.0, blur: 0.0 },
    }
}

/// Nero, the default theme: the default tone (Tide) and the default accent.
pub fn nero() -> Theme {
    theme(Black::Tide, DEFAULT_ACCENT.color)
}

/// The theme is one of the Nero themes (its extra tokens apply).
pub fn is_nero(t: &Theme) -> bool {
    t.name.eq_ignore_ascii_case("Nero")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_contrast_in_every_temperature() {
        for b in Black::ALL {
            let l = layers(b);
            // The carded tones have lighter layers and quieter muted text: AA rather than AAA.
            let t2_min = if b.carded() { 5.5 } else { 7.0 };
            let t3_min = if b.carded() { 4.5 } else { 4.7 };
            for (n, bg) in [("void", l.void), ("surface", l.surface), ("raised", l.raised), ("lift", l.lift)] {
                assert!(l.t1.contrast_ratio(bg) >= 12.0, "{b:?} t1 on {n}");
                assert!(l.t2.contrast_ratio(bg) >= t2_min, "{b:?} t2 on {n}");
                assert!(l.t3.contrast_ratio(bg) >= t3_min, "{b:?} t3 on {n}: {:.2}", l.t3.contrast_ratio(bg));
            }
        }
    }

    #[test]
    fn graphite_keeps_the_quiet_greys() {
        let l = layers(Black::Graphite);
        assert_eq!((l.void, l.surface, l.raised, l.lift), (c(0x131313), c(0x1C1C1C), c(0x232323), c(0x2A2A2A)));
        // Pages lighter than the frame (not framed like Navy).
        assert!(!Black::Graphite.framed());
        assert!(l.surface.relative_luminance() > l.void.relative_luminance());
        // Faint text holds 4.5:1 on the selected row, muted sits clearly above it.
        assert!(l.t3.contrast_ratio(l.lift) >= 4.5);
        assert!(l.t2.contrast_ratio(l.lift) > l.t3.contrast_ratio(l.lift) + 1.0);
        assert!(l.t1.contrast_ratio(l.lift) >= 12.0);
        assert_eq!(nero().palette.window_bg, layers(Black::default()).void);
    }

    #[test]
    fn light_mode_reads_on_every_layer() {
        for b in Black::ALL {
            let l = light_layers(b);
            for (name, bg) in [("void", l.void), ("surface", l.surface), ("raised", l.raised), ("lift", l.lift), ("well", l.well)] {
                assert!(l.t1.contrast_ratio(bg) >= 12.0, "{b:?} t1 on {name}");
                assert!(l.t3.contrast_ratio(bg) >= 4.5, "{b:?} t3 on {name}");
                assert!(l.t2.contrast_ratio(bg) > l.t3.contrast_ratio(bg), "{b:?} t2 on {name}");
            }
            // The page card is the lightest layer, the selected wash the darkest.
            assert!(l.surface.relative_luminance() > l.raised.relative_luminance());
            assert!(l.raised.relative_luminance() > l.void.relative_luminance());
            assert!(l.void.relative_luminance() > l.lift.relative_luminance());
        }
        assert_eq!((LIGHT.void, LIGHT.surface, LIGHT.raised, LIGHT.lift, LIGHT.t1), (c(0xF1F1F0), c(0xFFFFFF), c(0xF7F7F6), c(0xE3E3E1), c(0x171717)));
        for a in ACCENTS {
            let t = theme_for(Black::Graphite, a.color, true);
            assert_eq!(t.appearance, Appearance::Light);
            assert!(is_nero(&t));
            let p = &t.palette;
            assert!(p.accent.contrast_ratio(p.surface) >= 4.5, "{}", a.id);
            assert!(p.accent_text.contrast_ratio(p.accent) >= 4.5, "{}", a.id);
            assert!(p.danger.contrast_ratio(p.surface) >= 4.5);
        }
        assert_eq!(theme(Black::Graphite, DEFAULT_ACCENT.color).appearance, Appearance::Dark);
    }

    #[test]
    fn layers_step_up_from_the_well() {
        for b in Black::ALL {
            let l = layers(b);
            let y = |c: Color| c.relative_luminance();
            if b.framed() {
                // The screen (our pages) is darker than the frame, the well sits between.
                assert!(y(l.surface) <= y(l.well) && y(l.well) < y(l.void), "{b:?}");
                assert!(y(l.void) < y(l.raised) && y(l.raised) < y(l.lift), "{b:?}");
            } else if b.carded() {
                // The page card is lighter than the frame; the well sits between it and raised.
                assert!(y(l.void) < y(l.surface) && y(l.surface) < y(l.well) && y(l.well) < y(l.raised), "{b:?}");
                assert!(y(l.raised) < y(l.lift), "{b:?}");
            } else {
                assert!(y(l.well) <= y(l.void) && y(l.void) <= y(l.surface), "{b:?}");
                assert!(y(l.surface) < y(l.raised) && y(l.raised) < y(l.lift), "{b:?}");
            }
        }
    }

    #[test]
    fn accents_read_on_black_and_carry_dark_text() {
        for a in ACCENTS {
            for b in Black::ALL {
                let l = layers(b);
                // The accent marks state (the active tab's line, focus, toggles), never text on
                // large fills: AA on the frame and on our pages, 3:1 (UI component) on lift.
                assert!(a.color.contrast_ratio(l.surface) >= 4.5, "{} on {b:?}", a.name);
                assert!(a.color.contrast_ratio(l.void) >= 4.5, "{} on the frame of {b:?}", a.name);
                assert!(a.color.contrast_ratio(l.lift) >= 3.0, "{} on lift {b:?}", a.name);
            }
            assert!(ON_ACCENT.contrast_ratio(a.color) >= 4.5, "text on {}", a.name);
        }
        assert_eq!(DEFAULT_ACCENT.id, "unlisted");
    }

    #[test]
    fn radii_follow_one_setting() {
        assert_eq!((radius::panel(10.0), radius::control(10.0), radius::field(10.0), radius::page(10.0)), (10.0, 7.0, 7.0, 10.0));
        assert_eq!((radius::control(radius::SHARP), radius::control(radius::ROUND)), (3.0, 11.0));
        assert_eq!(radius::control(0.0), 0.0);
        assert_eq!(radius::panel(99.0), radius::MAX);
        assert_eq!(radius::panel(f32::NAN), radius::DEFAULT);
    }

    #[test]
    fn geometry_is_on_the_grid_and_grows_with_density() {
        let (c, d, r) = (geometry(Density::Compact), geometry(Density::Default), geometry(Density::Roomy));
        for g in [c, d, r] {
            for v in [g.row, g.toolbar, g.sidebar] {
                assert_eq!(v % 4.0, 0.0, "{v}");
            }
        }
        assert!(c.row < d.row && d.row < r.row && c.toolbar < d.toolbar && d.toolbar < r.toolbar);
        // Quiet: 28 / 32 / 36 rows, the page 6 / 8 / 10 from the frame, a 232 sidebar.
        assert_eq!((c.row, d.row, r.row, c.inset, d.inset, r.inset, d.sidebar), (28.0, 32.0, 36.0, 6.0, 8.0, 10.0, 232.0));
        assert_eq!(Density::from_theme(ThemeDensity::Comfortable), Density::Default);
    }

    #[test]
    fn spring_plays_out_over_its_duration() {
        // 1.55 cycles over 340 ms: about 4.6 Hz.
        let k = motion::spring_stiffness(motion::SELECT);
        let hz = k.sqrt() / (2.0 * std::f32::consts::PI);
        assert!((hz - 4.56).abs() < 0.05, "{hz}");
        assert_eq!((motion::HOVER, motion::TAB_IN, motion::SIDEBAR), (140, 200, 340));
        assert_eq!((motion::THEME, motion::WALLPAPER), (320, 520));
        const { assert!(ntp::FAVS_DELAY + 6 * ntp::FAV_STAGGER + ntp::RISE <= 320) };
        assert!(motion::GLIDE.apply(0.5) > 0.8, "glide front-loads its travel");
        assert!(motion::EXIT.apply(0.5) < 0.5);
    }

    #[test]
    fn nero_theme_is_valid_and_dark() {
        for b in Black::ALL {
            let t = theme(b, ACCENTS[3].color);
            assert!(t.is_dark() && is_nero(&t));
            assert_eq!(Theme::from_toml(&t.to_toml().unwrap()).unwrap(), t.clone().validate());
            assert_eq!(t.palette.selected, Some(layers(b).lift));
        }
        assert_eq!(nero().name, "Nero");
        assert!(!is_nero(&crate::inchiostro()));
    }
}
