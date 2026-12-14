//! BDRS_DEMO=tray: a small test strip for the tray, at the top right under the bar: a chevron (opens the
//! Background apps card under it) and the icons that sit in the bar. Click, right-click and hover go to the apps
//! as from the bar. `BDRS_CARD_AT=right,top` (pixels) also opens the card there a moment after the start, for
//! comparing it with the C# card.

use std::cell::Cell;
use std::rc::Rc;

use windows::Win32::Foundation::RECT;

use crate::ui::{Opts, Panel, Ui, View};

const ICON: f32 = 28.0;
const H: f32 = 32.0;

struct Strip { x: i32, y: i32, scale: f32, hovered: Option<(String, RECT)> }

impl View for Strip {
    fn ui(&mut self, ui: &mut Ui) {
        let t = crate::ui::theme();
        let icons = crate::tray::icons();
        let w = 8.0 + ICON + icons.len() as f32 * ICON + 8.0;
        ui.set_size(w, H);
        ui.region(&[[0.0, 0.0, w, H]]);
        ui.c.fill_round(0.0, 0.0, w, H, H / 2.0, t.pill_bg);
        ui.c.edge_round(0.0, 0.0, w, H, H / 2.0, t.edge);
        let k = self.scale;
        let px = |x: f32, y: f32, w: f32, h: f32| RECT {
            left: self.x + (x * k) as i32, top: self.y + (y * k) as i32, right: self.x + ((x + w) * k) as i32, bottom: self.y + ((y + h) * k) as i32,
        };
        // The chevron.
        let chev = ui.hit("chevron", 8.0, 2.0, ICON, ICON);
        if chev.hovered { ui.c.fill_round(8.0, 2.0, ICON, ICON, 8.0, t.fg.alpha(0.12)); }
        let turn = if crate::tray::card_open() { "M7 14l5-5 5 5" } else { "M7 10l5 5 5-5" };
        ui.icon(turn, 8.0 + 6.0, 2.0 + 6.0, 16.0, 1.8, t.fg);
        if chev.clicked {
            let r = px(0.0, 0.0, w, H);
            crate::tray::toggle_card(r.right, r.bottom + (6.0 * k).round() as i32);
        }
        // The icons.
        let mut hovered = None;
        for (i, ic) in icons.iter().enumerate() {
            let x = 8.0 + ICON + i as f32 * ICON;
            let hit = ui.hit(("icon", &ic.key), x, 2.0, ICON, ICON);
            let r = px(x, 2.0, ICON, ICON);
            if hit.hovered {
                hovered = Some((ic.key.clone(), r));
                ui.c.fill_round(x, 2.0, ICON, ICON, 8.0, t.fg.alpha(0.12));
            }
            if let Some(img) = &ic.icon { ui.image(img, x + 6.0, 8.0, 16.0, 16.0); }
            if hit.clicked { crate::tray::click(&ic.key, 0, r); }
            if hit.right_clicked { crate::tray::click(&ic.key, 1, r); }
        }
        if hovered.as_ref().map(|h| &h.0) != self.hovered.as_ref().map(|h| &h.0) {
            if let Some((old, r)) = self.hovered.take() { crate::tray::hover(&old, false, r); }
            if let Some((new, r)) = &hovered { crate::tray::hover(new, true, *r); }
            self.hovered = hovered;
        }
    }
}

/// Open the strip (and the card, if BDRS_CARD_AT says where).
pub fn open() {
    let m = super::screens::primary().rcMonitor;
    let scale = crate::ui::scale_at(m.right - 1, m.top);
    let (x, y) = (m.right - (220.0 * scale) as i32, m.top + (52.0 * scale) as i32);
    let strip = Strip { x, y, scale, hovered: None };
    let panel = Panel::open(strip, Opts { x, y, w: 100.0, h: H, activate: false, dismiss: false, title: "BarDock tray demo".into(), ..Default::default() });
    let p = Rc::new(Cell::new(panel));
    let p2 = p.clone();
    crate::tray::on_change(move || if let Some(p) = p2.get() { p.invalidate() });
    if let Ok(at) = std::env::var("BDRS_CARD_AT") {
        let v: Vec<i32> = at.split(',').filter_map(|s| s.trim().parse().ok()).collect();
        if let [r, t] = v[..] {
            crate::ui::after(1500, move || crate::tray::toggle_card(r, t));
        }
    }
    for sc in super::screens::all() { crate::log(&format!("tray demo: screen {:?} \"{}\" primary {}", sc.id, sc.name, sc.primary)); }
    crate::log(&format!("tray demo: strip at {x},{y}, {} icons so far", crate::tray::icons().len()));
}
