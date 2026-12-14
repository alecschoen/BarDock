//! BDRS_DEMO=panel: a test card for the UI layer (glass, hover, a switch, opening animation).
//! BDRS_DEMO=menu: the menu (menu.rs), with the bar's right-click menu in it and a submenu.

use crate::gfx::{Rgba, TextStyle};

use super::{BlurShape, Ease, Opts, Panel, Ui, View, Visual};

struct Demo { on: bool }

impl View for Demo {
    fn ui(&mut self, ui: &mut Ui) {
        let (m, w, h, r) = (20.0, 260.0, 160.0, 18.0);
        let open = ui.tween("open", 0.0, 1.0, 220, Ease::CubicOut);
        ui.visual(Visual { scale: 0.9 + 0.1 * open, cx: m + w / 2.0, cy: m, opacity: open, ..Default::default() });
        ui.set_size(w + 2.0 * m, h + 2.0 * m);
        ui.blur(&[BlurShape::round(m, m, w, h, r)]);
        ui.region(&[[m, m, w, h]]);
        ui.c.fill_round(m, m, w, h, r, Rgba(36, 36, 42, 175));
        ui.c.edge_round(m, m, w, h, r, Rgba(255, 255, 255, 28));
        let fg = Rgba(0xF2, 0xF2, 0xF4, 255);
        for (i, name) in ["Wi-Fi", "Bluetooth", "Focus"].iter().enumerate() {
            let y = m + 5.0 + i as f32 * 30.0;
            let hit = ui.hit(("row", i), m + 5.0, y, w - 10.0, 28.0);
            if hit.hovered { ui.c.fill_round(m + 5.0, y, w - 10.0, 28.0, 7.0, fg.alpha(0.13)); }
            ui.icon(crate::theme_icon(i), m + 13.0, y + 5.0, 18.0, 1.6, fg);
            ui.label_mid(name, m + 41.0, y, 28.0, &TextStyle::default(), fg);
            if i == 2 {
                ui.switch("sw", m + w - 46.0, y + 6.0, self.on, Rgba(0x3B, 0x82, 0xF6, 255), fg.alpha(0.25));
                if hit.clicked { self.on = !self.on; ui.redraw(); }
            } else if hit.clicked { ui.close(); }
        }
        if ui.key(0x1B) { ui.close(); }
    }
}

/// The demo BDRS_DEMO asks for.
pub fn open() {
    match std::env::var("BDRS_DEMO").as_deref() {
        Ok("menu") => open_menu(),
        Ok("tray") => crate::shell::demo::open(),
        Ok("cc") => crate::cc::demo(),
        Ok("settings") => crate::prefs::demo(),
        Ok(d) if d.starts_with("search") || d.starts_with("edit") || d.starts_with("start") => crate::search::demo(d),
        _ => open_panel(),
    }
}

/// The bar's right-click menu (App.BuildMenu), as the C# BarDock 0.16 shows it in the test VM, and a submenu.
pub fn open_menu() {
    use super::menu::{draw_logo, icons, At, Menu};
    let mut m = Menu::with_width(288.0);
    m.header_pic(30.0, 30.0, |c, x, y| draw_logo(c, x, y, 30.0), "BarDock", "Top bar and dock · 0.16");
    m.separator();
    m.toggle("Start with Windows", Some(icons::BOOT), false, |on| crate::log(&format!("demo menu: start with Windows {on}")));
    m.toggle("Magnify dock icons", Some(icons::MAGNIFY), true, |on| crate::log(&format!("demo menu: magnify {on}")));
    m.heading("Hide the dock");
    for (key, label) in [("dodge", "When a window covers it"), ("always", "Always (push to the bottom edge)"), ("never", "Never")] {
        m.choice(label, key == "dodge", move || crate::log(&format!("demo menu: hide {key}")));
    }
    m.toggle("Background apps in the bar", Some(icons::TRAY), true, |on| crate::log(&format!("demo menu: tray {on}")));
    m.separator();
    m.item("Settings…", Some(icons::GEAR), || crate::log("demo menu: settings"));
    m.item("Restart BarDock", Some(icons::RESTART), || crate::log("demo menu: restart"));
    m.separator();
    m.item("Quit BarDock", Some(icons::POWER), || crate::log("demo menu: quit")).note("Brings back the Windows taskbar");
    m.separator();
    m.sub("More", Some(icons::PLUS), |sub| {
        sub.heading("Dock size");
        for (i, size) in ["Small", "Medium", "Large"].into_iter().enumerate() {
            sub.choice(size, i == 1, move || crate::log(&format!("demo menu: size {size}")));
        }
        sub.separator();
        sub.item("Copy", Some(icons::COPY), || crate::log("demo menu: copy")).key("Ctrl+C");
        sub.item("Not now", Some(icons::PIN), || ()).enabled(false);
        sub.item("Remove", Some(icons::TRASH), || crate::log("demo menu: remove")).danger();
    });
    let s = super::scale_at(700, 300);
    let h = m.open((700.0 * s) as i32, (300.0 * s) as i32, At::Below);
    h.on_closed(|| crate::log("demo menu: closed"));
}

pub fn open_panel() {
    let s = super::scale_at(100, 100);
    Panel::open(Demo { on: false }, Opts { x: (700.0 * s) as i32, y: (300.0 * s) as i32, w: 300.0, h: 200.0, activate: true, dismiss: false, ..Default::default() });
}
