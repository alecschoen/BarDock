//! BarDock's Glass look, dark (Theme.cs), with blur on.
#![allow(dead_code)]
use crate::gfx::Rgba;

pub const FG: Rgba = Rgba(0xF2, 0xF2, 0xF4, 255);
pub const SUB: Rgba = Rgba(255, 255, 255, 150);
pub const LINE: Rgba = Rgba(255, 255, 255, 36);
pub const EDGE: Rgba = Rgba(255, 255, 255, 28);
pub const PILL_BG: Rgba = Rgba(36, 36, 42, 150);
pub const DOCK_BG: Rgba = Rgba(36, 36, 42, 120);
pub const DIM: Rgba = Rgba(255, 255, 255, 90);
pub const ACCENT: Rgba = Rgba(0x3B, 0x82, 0xF6, 255);

pub const SEARCH: &str = "M21 21L16.66 16.66M3 11A8 8 0 1 0 19 11A8 8 0 1 0 3 11Z";
pub const BELL: &str = "M10.268 21A2 2 0 0 0 13.732 21M3.262 15.326A1 1 0 0 0 4 17L20 17A1 1 0 0 0 20.74 15.327C19.41 13.956 18 12.499 18 8A6 6 0 0 0 6 8C6 12.499 4.589 13.956 3.262 15.326";
pub const ETHERNET: &str = "M10 8L10 9M14 8L14 9M18 8L18 9M19 17A2 2 0 0 0 17.235 18.059L16.765 18.941A2 2 0 0 1 15 20L9 20A2 2 0 0 1 7.235 18.941L6.765 18.059A2 2 0 0 0 5 17L4 17A2 2 0 0 1 2 15L2 6A2 2 0 0 1 4 4L20 4A2 2 0 0 1 22 6L22 15A2 2 0 0 1 20 17ZM6 8L6 9";
pub const VOLUME: &str = "M11 4.702A0.705 0.705 0 0 0 9.797 4.204L6.413 7.587A1.4 1.4 0 0 1 5.416 8L3 8A1 1 0 0 0 2 9L2 15A1 1 0 0 0 3 16L5.416 16A1.4 1.4 0 0 1 6.413 16.413L9.796 19.797A0.705 0.705 0 0 0 11 19.298ZM16 9A5 5 0 0 1 16 15";
pub const VOLUME_LOUD: &str = "M11 4.702A0.705 0.705 0 0 0 9.797 4.204L6.413 7.587A1.4 1.4 0 0 1 5.416 8L3 8A1 1 0 0 0 2 9L2 15A1 1 0 0 0 3 16L5.416 16A1.4 1.4 0 0 1 6.413 16.413L9.796 19.797A0.705 0.705 0 0 0 11 19.298ZM16 9A5 5 0 0 1 16 15M19.364 18.364A9 9 0 0 0 19.364 5.636";
pub const MUTE: &str = "M11 4.702A0.7 0.7 0 0 0 9.797 4.204L6.413 7.587A1.4 1.4 0 0 1 5.416 8L3 8A1 1 0 0 0 2 9L2 15A1 1 0 0 0 3 16L5.416 16A1.4 1.4 0 0 1 6.413 16.413L9.796 19.797A0.7 0.7 0 0 0 11 19.298ZM16.5 14.5L21.5 9.5M16.5 9.5L21.5 14.5";
pub const SLIDERS: &str = "M14 17L5 17M19 7L10 7M14 17A3 3 0 1 0 20 17A3 3 0 1 0 14 17ZM4 7A3 3 0 1 0 10 7A3 3 0 1 0 4 7Z";
pub const CHEVRON_UP: &str = "M18 15L12 9L6 15";
pub const DOWNLOAD: &str = "M12 5L12 19M19 12L12 19L5 12";

// ───────────────────────── Theme.cs ─────────────────────────

/// Colours and icons. Two looks, each light or dark: Glass (graphite or frosted white, a fine edge and rounder
/// cards) and Classic (the look before 0.13, matching mockup D4).
#[derive(Clone, Copy, PartialEq)]
pub struct Theme {
    pub fg: Rgba,
    pub sub: Rgba,
    pub line: Rgba,
    pub pill_bg: Rgba,
    pub bar_bg: Rgba,
    pub dock_bg: Rgba,
    pub accent: Rgba,
    pub dim: Rgba,
    pub tooltip: Rgba,
    /// The fine line around the pills, the island, the dock and cards (separators use `line`).
    pub edge: Rgba,
    /// Menus and cards.
    pub card_bg: Rgba,
    pub card_radius: f64,
    pub glass: bool,
}

/// Color.FromArgb(a, r, g, b) as an Rgba.
const fn argb(a: u8, r: u8, g: u8, b: u8) -> Rgba { Rgba(r, g, b, a) }
/// Color.FromRgb(r, g, b) as an Rgba.
const fn rgb(r: u8, g: u8, b: u8) -> Rgba { Rgba(r, g, b, 255) }

impl Theme {
    pub fn new(s: &crate::settings::Settings) -> Theme {
        let dark = s.dark();
        let blur = s.blur;
        let a = |on: u8, off: u8| if blur { on } else { off };
        // Your colour, Windows' accent, or one taken from the wallpaper (Settings → Look).
        let accent = crate::accent::resolve(s, Theme::parse(&s.accent, rgb(0x3B, 0x82, 0xF6)));
        let mut t = if dark {
            Theme {
                fg: rgb(0xF5, 0xF5, 0xF7),
                sub: argb(150, 255, 255, 255),
                line: argb(36, 255, 255, 255),
                pill_bg: argb(a(160, 225), 30, 30, 40),
                bar_bg: argb(a(220, 240), 26, 26, 34),
                dock_bg: argb(a(130, 220), 40, 40, 52),
                accent,
                dim: argb(90, 255, 255, 255),
                tooltip: argb(235, 30, 30, 40),
                edge: Rgba(0, 0, 0, 0),
                card_bg: argb(a(205, 245), 32, 32, 42),
                card_radius: 12.0,
                glass: false,
            }
        } else {
            Theme {
                fg: rgb(0x11, 0x18, 0x27),
                sub: argb(140, 0, 0, 0),
                line: argb(31, 0, 0, 0),
                pill_bg: argb(a(190, 235), 248, 248, 252),
                bar_bg: argb(a(235, 245), 240, 240, 246),
                dock_bg: argb(a(120, 220), 255, 255, 255),
                accent,
                dim: argb(77, 0, 0, 0),
                tooltip: argb(240, 248, 248, 252),
                edge: Rgba(0, 0, 0, 0),
                card_bg: argb(a(220, 248), 250, 250, 253),
                card_radius: 12.0,
                glass: false,
            }
        };
        t.edge = t.line;
        t.glass = s.glass_look();
        if !t.glass { return t; }

        // Glass: one neutral tone for every surface, see-through enough that the blurred colours behind show (the
        // mockup's blur also brightened them, which Windows' blur doesn't), and a softer edge. The bar's pills and the
        // dock are more see-through than Classic's (they sit over the wallpaper); cards keep the main text at 5:1
        // contrast even over a white page behind.
        t.card_radius = 18.0;
        if dark {
            t.fg = rgb(0xF2, 0xF2, 0xF4);
            t.edge = argb(28, 255, 255, 255);
            t.pill_bg = argb(a(150, 240), 36, 36, 42);
            t.bar_bg = argb(a(175, 242), 36, 36, 42);
            t.dock_bg = argb(a(120, 235), 36, 36, 42);
            t.card_bg = argb(a(175, 245), 36, 36, 42);
            t.tooltip = argb(240, 36, 36, 42);
        } else {
            t.fg = rgb(0x1C, 0x1C, 0x22);
            t.edge = argb(22, 0, 0, 0);
            // A little less see-through than the dark glass: dark text has to stay readable over bright wallpapers.
            t.pill_bg = argb(a(175, 240), 246, 246, 248);
            t.bar_bg = argb(a(200, 245), 246, 246, 248);
            t.dock_bg = argb(a(130, 235), 246, 246, 248);
            t.card_bg = argb(a(195, 248), 248, 248, 250);
            t.tooltip = argb(242, 248, 248, 250);
        }
        t
    }

    /// A colour as WPF's ColorConverter reads it, or `fallback` if it can't.
    pub fn parse(hex: &str, fallback: Rgba) -> Rgba { Theme::try_parse(hex).unwrap_or(fallback) }

    /// WPF's ColorConverter for the hex forms: #RGB, #ARGB, #RRGGBB, #AARRGGBB (surrounding white space ignored,
    /// either case). Named colours ("Red") and sc# aren't supported: None, as for anything else it can't read.
    pub fn try_parse(s: &str) -> Option<Rgba> {
        let h = s.trim().strip_prefix('#')?;
        if !h.chars().all(|c| c.is_ascii_hexdigit()) { return None; }
        let n = |i: usize| u8::from_str_radix(&h[i..i + 1], 16).unwrap();
        let b = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).unwrap();
        match h.len() {
            3 => Some(rgb(n(0) * 17, n(1) * 17, n(2) * 17)),
            4 => Some(argb(n(0) * 17, n(1) * 17, n(2) * 17, n(3) * 17)),
            6 => Some(rgb(b(0), b(2), b(4))),
            8 => Some(argb(b(0), b(2), b(4), b(6))),
            _ => None,
        }
    }

    pub fn lerp(a: Rgba, b: Rgba, t: f64) -> Rgba {
        let t = t.clamp(0.0, 1.0);
        let m = |x: u8, y: u8| (x as f64 + (y as f64 - x as f64) * t).round_ties_even() as u8;
        argb(m(a.3, b.3), m(a.0, b.0), m(a.1, b.1), m(a.2, b.2))
    }

    pub fn with_alpha(c: Rgba, factor: f64) -> Rgba {
        argb((c.3 as f64 * factor.clamp(0.0, 1.0)).round_ties_even() as u8, c.0, c.1, c.2)
    }
}

/// Line icons on a 24×24 grid, from Lucide 1.91 (see LUCIDE_LICENSE): Icons in Theme.cs. Its WPF element builders (Line,
/// Outline, Fill, StartDots, Battery) are here as the numbers they draw with.
/// Lucide's licence (ISC, and MIT for its icons that came from Feather) asks for its notice in every copy, and
/// updates only bring the exe, so the notice is kept in the exe.
#[used]
pub static LUCIDE_LICENSE: &str = include_str!("../res/lucide-license.txt");

pub mod icons_data {
    use crate::gfx::Rgba;

    pub const WIFI: &str = "M2 8.82A15 15 0 0 1 22 8.82M5 12.859A10 10 0 0 1 19 12.859M8.5 16.429A5 5 0 0 1 15.5 16.429";
    pub const WIFI_DOT: &str = "M11 20A1 1 0 1 0 13 20A1 1 0 1 0 11 20Z";
    pub const ETHERNET: &str = "M10 8L10 9M14 8L14 9M18 8L18 9M19 17A2 2 0 0 0 17.235 18.059L16.765 18.941A2 2 0 0 1 15 20L9 20A2 2 0 0 1 7.235 18.941L6.765 18.059A2 2 0 0 0 5 17L4 17A2 2 0 0 1 2 15L2 6A2 2 0 0 1 4 4L20 4A2 2 0 0 1 22 6L22 15A2 2 0 0 1 20 17ZM6 8L6 9";
    pub const OFFLINE: &str = "M12 20L12.01 20M8.5 16.429A5 5 0 0 1 15.5 16.429M5 12.859A10 10 0 0 1 10.17 10.169M19 12.859A10 10 0 0 0 16.993 11.336M2 8.82A15 15 0 0 1 6.177 6.177M22 8.82A15 15 0 0 0 10.712 5.056M2 2L22 22";
    pub const VOLUME: &str = "M11 4.702A0.705 0.705 0 0 0 9.797 4.204L6.413 7.587A1.4 1.4 0 0 1 5.416 8L3 8A1 1 0 0 0 2 9L2 15A1 1 0 0 0 3 16L5.416 16A1.4 1.4 0 0 1 6.413 16.413L9.796 19.797A0.705 0.705 0 0 0 11 19.298ZM16 9A5 5 0 0 1 16 15";
    pub const VOLUME_LOUD: &str = "M11 4.702A0.705 0.705 0 0 0 9.797 4.204L6.413 7.587A1.4 1.4 0 0 1 5.416 8L3 8A1 1 0 0 0 2 9L2 15A1 1 0 0 0 3 16L5.416 16A1.4 1.4 0 0 1 6.413 16.413L9.796 19.797A0.705 0.705 0 0 0 11 19.298ZM16 9A5 5 0 0 1 16 15M19.364 18.364A9 9 0 0 0 19.364 5.636";
    pub const MUTE: &str = "M11 4.702A0.7 0.7 0 0 0 9.797 4.204L6.413 7.587A1.4 1.4 0 0 1 5.416 8L3 8A1 1 0 0 0 2 9L2 15A1 1 0 0 0 3 16L5.416 16A1.4 1.4 0 0 1 6.413 16.413L9.796 19.797A0.7 0.7 0 0 0 11 19.298ZM16.5 14.5L21.5 9.5M16.5 9.5L21.5 14.5";
    // Where the sound goes, when it isn't the speakers.
    pub const HEADPHONES: &str = "M3 14L6 14A2 2 0 0 1 8 16L8 19A2 2 0 0 1 6 21L5 21A2 2 0 0 1 3 19L3 12A9 9 0 0 1 21 12L21 19A2 2 0 0 1 19 21L18 21A2 2 0 0 1 16 19L16 16A2 2 0 0 1 18 14L21 14";
    pub const HEADSET: &str = "M3 11L6 11A2 2 0 0 1 8 13L8 16A2 2 0 0 1 6 18L5 18A2 2 0 0 1 3 16ZM3 11A9 9 0 1 1 21 11M21 11L21 16A2 2 0 0 1 19 18L18 18A2 2 0 0 1 16 16L16 13A2 2 0 0 1 18 11ZM21 16L21 18A4 4 0 0 1 17 22L12 22";
    pub const EARBUDS: &str = "M18 3A4 4 90 0 0 14 7L14 19A2 2 90 0 0 18 19L18 11A5 5 90 0 0 21.75 9.307A1 1 90 0 0 22 8.646L22 5.354A1 1 90 0 0 21.75 4.693A5 5 90 0 0 18 3M6 3A4 4 0 0 1 10 7L10 19A2 2 0 0 1 6 19L6 11A5 5 0 0 1 2.25 9.307A1 1 0 0 1 2 8.646L2 5.354A1 1 0 0 1 2.25 4.693A5 5 0 0 1 6 3";
    pub const BT_SPEAKER: &str = "M6 2L18 2A2 2 0 0 1 20 4L20 20A2 2 0 0 1 18 22L6 22A2 2 0 0 1 4 20L4 4A2 2 0 0 1 6 2ZM12 6L12.01 6M8 14A4 4 0 1 0 16 14A4 4 0 1 0 8 14ZM12 14L12.01 14";
    pub const SCREEN: &str = "M5.5 20L8 20M17 9L17.01 9M14 4L20 4A2 2 0 0 1 22 6L22 18A2 2 0 0 1 20 20L14 20A2 2 0 0 1 12 18L12 6A2 2 0 0 1 14 4ZM8 6L4 6A2 2 0 0 0 2 8L2 14A2 2 0 0 0 4 16L8 16M16 15A1 1 0 1 0 18 15A1 1 0 1 0 16 15Z";
    /// Drawn across a device to say it's muted.
    pub const SLASH: &str = " M3.5 3.5l17 17";
    pub const SEARCH: &str = "M21 21L16.66 16.66M3 11A8 8 0 1 0 19 11A8 8 0 1 0 3 11Z";
    pub const BELL: &str = "M10.268 21A2 2 0 0 0 13.732 21M3.262 15.326A1 1 0 0 0 4 17L20 17A1 1 0 0 0 20.74 15.327C19.41 13.956 18 12.499 18 8A6 6 0 0 0 6 8C6 12.499 4.589 13.956 3.262 15.326";
    pub const MUSIC: &str = "M21 16L21 3A1 1 0 0 0 19.72 2.04L9.72 4.957A1 1 0 0 0 9 5.917L9 19M15 16A3 3 0 1 0 21 16A3 3 0 1 0 15 16ZM3 19A3 3 0 1 0 9 19A3 3 0 1 0 3 19Z";
    pub const PREV: &str = "M20 4v16L9 12z M5 4h2.5v16H5z";
    pub const NEXT: &str = "M4 4v16l11-8z M16.5 4H19v16h-2.5z";
    pub const PLAY: &str = "M7 4v16l13-8z";
    pub const PAUSE: &str = "M6 4h4v16H6z M14 4h4v16h-4z";
    pub const FOLDER: &str = "M20 20A2 2 0 0 0 22 18L22 8A2 2 0 0 0 20 6L12.1 6A2 2 0 0 1 10.41 5.1L9.6 3.9A2 2 0 0 0 7.93 3L4 3A2 2 0 0 0 2 5L2 18A2 2 0 0 0 4 20Z";
    pub const TRASH: &str = "M10 11L10 17M14 11L14 17M19 6L19 20A2 2 0 0 1 17 22L7 22A2 2 0 0 1 5 20L5 6M3 6L21 6M8 6L8 4A2 2 0 0 1 10 2L14 2A2 2 0 0 1 16 4L16 6";
    pub const GRID: &str = "M4 3L9 3A1 1 0 0 1 10 4L10 9A1 1 0 0 1 9 10L4 10A1 1 0 0 1 3 9L3 4A1 1 0 0 1 4 3ZM15 3L20 3A1 1 0 0 1 21 4L21 9A1 1 0 0 1 20 10L15 10A1 1 0 0 1 14 9L14 4A1 1 0 0 1 15 3ZM15 14L20 14A1 1 0 0 1 21 15L21 20A1 1 0 0 1 20 21L15 21A1 1 0 0 1 14 20L14 15A1 1 0 0 1 15 14ZM4 14L9 14A1 1 0 0 1 10 15L10 20A1 1 0 0 1 9 21L4 21A1 1 0 0 1 3 20L3 15A1 1 0 0 1 4 14Z";

    /// The grid every drawing is on: an icon drawn at `size` is scaled by size / GRID_SIZE (so all icons line up).
    pub const GRID_SIZE: f64 = 24.0;
    /// The stroke width of a line icon (Icons.Line / Outline), in screen units.
    pub const LINE_THICKNESS: f64 = 1.6;

    /// A circle as path data, for icon drawings.
    pub fn dot(cx: f64, cy: f64, r: f64) -> String {
        format!("M{} {}a{} {} 0 1 0 {} 0a{} {} 0 1 0 {} 0", cx - r, cy, r, r, 2.0 * r, r, r, -2.0 * r)
    }

    /// The four-dot Start button in a `size` square: the dots' radius and centres.
    pub fn start_dots(size: f64) -> (f64, [(f64, f64); 4]) {
        let (r, a, b) = (size * 0.15, size * 0.25, size * 0.75);
        (r, [(a, a), (b, a), (a, b), (b, b)])
    }

    /// The battery outline (Icons.Battery), 25×13: a 22×12 body (corner 3.5, 1.2 stroke in the text colour at 0.9
    /// opacity, left-aligned, centred vertically), a 2×4 nub at the right (0.5 in from the edge, corners 0,1,1,0,
    /// the text colour at 0.6), and a 7.5 high fill 2.5 in from the left with 1.8 corners.
    pub const BATTERY_W: f64 = 25.0;
    pub const BATTERY_H: f64 = 13.0;
    pub const BATTERY_BODY: (f64, f64) = (22.0, 12.0);
    pub const BATTERY_BODY_RADIUS: f64 = 3.5;
    pub const BATTERY_BODY_STROKE: f64 = 1.2;
    pub const BATTERY_BODY_OPACITY: f64 = 0.9;
    pub const BATTERY_NUB: (f64, f64) = (2.0, 4.0);
    pub const BATTERY_NUB_RIGHT_MARGIN: f64 = 0.5;
    pub const BATTERY_NUB_OPACITY: f64 = 0.6;
    pub const BATTERY_FILL_LEFT: f64 = 2.5;
    pub const BATTERY_FILL_H: f64 = 7.5;
    pub const BATTERY_FILL_RADIUS: f64 = 1.8;
    pub const BATTERY_LOW: Rgba = Rgba(0xEF, 0x44, 0x44, 255);
    pub const BATTERY_CHARGING: Rgba = Rgba(0x22, 0xC5, 0x5E, 255);

    /// The fill's width for `percent`, and its colour: red when low (20% or less, not charging), green while
    /// charging, None for the text colour.
    pub fn battery_fill(percent: i32, charging: bool) -> (f64, Option<Rgba>) {
        let w = f64::max(1.5, 17.0 * percent.clamp(0, 100) as f64 / 100.0);
        let low = percent <= 20 && !charging;
        (w, if low { Some(BATTERY_LOW) } else if charging { Some(BATTERY_CHARGING) } else { None })
    }
}
