//! The Control Center's modules (ControlCenterModules.cs): what each is called, the order they come in by
//! default, which the user has moved or hidden, and the tiles' sizes in the grid.

use crate::settings::Settings;
use crate::theme::icons_data as ic;
use crate::ui::menu::icons as mi;

pub const BLUETOOTH_ICON: &str = "M7 7L17 17L12 22L12 2L17 7L7 17";
pub const AIRPLANE_ICON: &str = "M17.8 19.2L16 11L19.5 7.5C21 6 21.5 4 21 3C20 2.5 18 3 16.5 4.5L13 8L4.8 6.2C4.3 6.1 3.9 6.3 3.7 6.7L3.4 7.2C3.2 7.7 3.3 8.2 3.7 8.5L9 12L7 15L4 15L3 16L6 18L8 21L9 20L9 17L12 15L15.5 20.3C15.8 20.7 16.3 20.8 16.8 20.6L17.3 20.4C17.7 20.1 17.9 19.7 17.8 19.2";
pub const MOON_ICON: &str = "M20.985 12.486A9 9 0 1 1 11.512 3.014C11.917 2.992 12.129 3.474 11.914 3.817A6 6 0 0 0 20.182 12.085C20.526 11.87 21.007 12.081 20.985 12.486";
pub const CONTRAST_ICON: &str = "M12 3a9 9 0 1 0 0 18a9 9 0 1 0 0-18zM12 3v18";
pub const CONTRAST_FILL: &str = "M12 3a9 9 0 0 1 0 18z";
pub const NIGHT_ICON: &str = "M12 3v3M4.9 7.9l2.1 2.1M19.1 7.9l-2.1 2.1M2 18h20M7 18a5 5 0 0 1 10 0";
pub const SUN_ICON: &str = "M8 12A4 4 0 1 0 16 12A4 4 0 1 0 8 12ZM12 2L12 4M12 20L12 22M4.93 4.93L6.34 6.34M17.66 17.66L19.07 19.07M2 12L4 12M20 12L22 12M6.34 17.66L4.93 19.07M19.07 4.93L17.66 6.34";
pub const LOW_POWER_ICON: &str = super::battery::LEAF_ICON;
pub const BATTERY_ICON: &str = "M22 14L22 10M4 6L16 6A2 2 0 0 1 18 8L18 16A2 2 0 0 1 16 18L4 18A2 2 0 0 1 2 16L2 8A2 2 0 0 1 4 6Z";
pub const WIFI_ICON: &str = "M12 20L12.01 20M2 8.82A15 15 0 0 1 22 8.82M5 12.859A10 10 0 0 1 19 12.859M8.5 16.429A5 5 0 0 1 15.5 16.429";

pub struct Module { pub id: &'static str, pub name: &'static str, pub icon: &'static str }

pub const ALL: [Module; 12] = [
    Module { id: "wifi", name: "Wi-Fi", icon: WIFI_ICON },
    Module { id: "bluetooth", name: "Bluetooth", icon: BLUETOOTH_ICON },
    Module { id: "airplane", name: "Airplane mode", icon: AIRPLANE_ICON },
    Module { id: "dnd", name: "Do not disturb", icon: MOON_ICON },
    Module { id: "dark", name: "Dark mode", icon: CONTRAST_ICON },
    Module { id: "night", name: "Night light", icon: NIGHT_ICON },
    Module { id: "display", name: "Display", icon: SUN_ICON },
    Module { id: "sound", name: "Sound", icon: ic::VOLUME_LOUD },
    Module { id: "media", name: "Now playing", icon: ic::MUSIC },
    Module { id: "battery", name: "Battery", icon: BATTERY_ICON },
    Module { id: "power", name: "Low power mode", icon: LOW_POWER_ICON },
    Module { id: "settings", name: "Settings", icon: mi::GEAR },
];

pub fn find(id: &str) -> Option<&'static Module> { ALL.iter().find(|m| m.id == id) }
pub fn name(id: &str) -> &str { find(id).map(|m| m.name).unwrap_or(id) }

/// Every module in the user's order: any the saved order doesn't know go where they'd be by default.
pub fn order(s: &Settings) -> Vec<String> {
    let known: Vec<String> = ALL.iter().map(|m| m.id.to_string()).collect();
    let mut order: Vec<String> = Vec::new();
    for id in s.control_center_order.as_ref().unwrap_or(&known) {
        if known.contains(id) && !order.contains(id) { order.push(id.clone()); }
    }
    for i in 0..known.len() {
        if order.contains(&known[i]) { continue; }
        let at = if i == 0 { 0 } else { order.iter().position(|x| *x == known[i - 1]).map(|p| p as i64 + 1).unwrap_or(0) };
        let at = (at.max(0) as usize).min(order.len());
        order.insert(at, known[i].clone());
    }
    order
}

pub fn shown(s: &Settings, id: &str) -> bool { !s.control_center_hidden.iter().any(|x| x == id) }

/// The modules to show, in order.
pub fn visible(s: &Settings) -> Vec<String> { order(s).into_iter().filter(|id| shown(s, id)).collect() }

/// A tile's size in the grid: columns (1 to 4) and rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Size { pub cols: i32, pub rows: i32 }

pub const COLUMNS: i32 = 4;

/// The widths a tile comes in: switches small or medium, the sliders and Now playing medium to full.
pub fn widths(id: &str) -> &'static [i32] { if matches!(id, "display" | "sound" | "media") { &[2, 3, 4] } else { &[1, 2] } }

pub fn is_switch(id: &str) -> bool { matches!(id, "wifi" | "bluetooth" | "airplane" | "dnd" | "dark" | "night" | "power") }

/// How tall a tile can be at a width: Now playing up to 3 rows, a switch 2 rows at M (2×2).
pub fn max_rows(id: &str, cols: i32) -> i32 {
    if id == "media" { if cols >= 4 { 3 } else { 2 } } else if is_switch(id) && cols == 2 { 2 } else { 1 }
}

pub fn default_size(id: &str) -> Size {
    if matches!(id, "display" | "sound" | "media") { Size { cols: 4, rows: 1 } } else { Size { cols: 2, rows: 1 } }
}

pub fn size_of(s: &Settings, id: &str) -> Size {
    if let Some(v) = s.control_center_sizes.get(id) {
        let mut it = v.split('x');
        if let (Some(a), Some(b), None) = (it.next(), it.next(), it.next()) {
            if let (Ok(c), Ok(r)) = (a.parse::<i32>(), b.parse::<i32>()) {
                if widths(id).contains(&c) { return Size { cols: c, rows: r.clamp(1, max_rows(id, c)) }; }
            }
        }
    }
    default_size(id)
}

pub fn set_size(s: &mut Settings, id: &str, z: Size) {
    if z == default_size(id) { s.control_center_sizes.shift_remove(id); }
    else { s.control_center_sizes.insert(id.to_string(), format!("{}x{}", z.cols, z.rows)); }
}

/// The tile starts a new row instead of going into room left on the row before.
pub fn new_row(s: &Settings, id: &str) -> bool { s.control_center_new_row.iter().any(|x| x == id) }

pub fn set_new_row(s: &mut Settings, id: &str, on: bool) {
    s.control_center_new_row.retain(|x| x != id);
    if on { s.control_center_new_row.push(id.to_string()); }
}

/// S, M, L or XL, as Edit mode names the widths.
pub fn width_name(cols: i32) -> &'static str { match cols { 1 => "S", 2 => "M", 3 => "L", _ => "XL" } }
