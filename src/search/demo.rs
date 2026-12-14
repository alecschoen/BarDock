//! BDRS_DEMO=edit: the text box (ui/edit.rs) in a test card. BDRS_DEMO=search: the search box.
//! BDRS_DEMO=start: BarDock's Start menu; start-launcher: its launcher.

use crate::gfx::Rgba;
use crate::ui::edit::{self, Edit, EditStyle, Frame};
use crate::ui::{BlurShape, Opts, Panel, Ui, View};

struct EditDemo { a: Edit, b: Edit, c: Edit, log: String }

impl View for EditDemo {
    fn ui(&mut self, ui: &mut Ui) {
        let t = crate::ui::theme();
        let (m, w, h) = (20.0, 420.0, 220.0);
        ui.blur(&[BlurShape::round(m, m, w, h, 16.0)]);
        ui.c.fill_round(m, m, w, h, 16.0, t.card_bg);
        ui.c.edge_round(m, m, w, h, 16.0, t.edge);
        ui.c.ground(Some(t.card_bg));
        if ui.st.focus.is_none() { self.a.focus(ui, "a"); }
        let st = EditStyle { size: 20.0, hint: Some("Search apps, files and settings".into()), hint_dx: 1.0, ..EditStyle::new(&t) };
        let r = self.a.ui(ui, "a", m + 52.0, m, w - 70.0, 56.0, &st);
        if r.changed { self.log = format!("changed: {}", self.a.text()); ui.redraw(); }
        if r.enter { self.log = format!("enter: {}", self.a.text()); ui.redraw(); }
        let ctrl = Rgba(255, 255, 255, 20);
        let (fx, fy, fw, fh) = (m + 20.0, m + 80.0, 220.0, 30.0);
        edit::frame(ui, Frame::Wpf { bg: ctrl, border: t.line }, fx, fy, fw, fh, edit::has_focus(ui, "b"), ui.st.mouse.map(|p| p.0 >= fx && p.0 < fx + fw && p.1 >= fy && p.1 < fy + fh).unwrap_or(false));
        let st2 = EditStyle { size: 12.5, ..EditStyle::new(&t) };
        self.b.ui(ui, "b", fx + 7.0, fy + 1.0, fw - 14.0, fh - 2.0, &st2);
        let (gx, gy) = (m + 20.0, m + 125.0);
        edit::frame(ui, Frame::Round { r: 7.0, bg: ctrl, border: t.line, focus: t.accent }, gx, gy, 260.0, 30.0, edit::has_focus(ui, "c"), false);
        let st3 = EditStyle { size: 12.5, hint: Some("City or town".into()), hint_dx: 1.0, ..EditStyle::new(&t) };
        self.c.ui(ui, "c", gx + 7.0, gy + 1.0, 246.0, 28.0, &st3);
        let log = self.log.clone();
        ui.label(&log, m + 20.0, m + 175.0, &crate::gfx::TextStyle { size: 12.0, ..Default::default() }, t.sub);
        if ui.key(0x1B) { ui.close(); }
    }
}

/// The demo BDRS_DEMO asks for.
pub fn demo(which: &str) {
    match which {
        "search" => super::toggle(),
        w if w.starts_with("search:") => super::open_with(&w[7..]),
        "start" | "start-launcher" => {
            // As if the bar's Start button (top left of the main screen, 24 DIPs square at 10, 8 on the floating bar) was clicked.
            let s = crate::ui::scale_at(1, 1);
            let px = |v: f32| (v * s).round() as i32;
            let button = windows::Win32::Foundation::RECT { left: px(10.0), top: px(8.0), right: px(36.0), bottom: px(32.0) };
            if which == "start" { super::start_menu(button) } else { super::start_launcher() }
        }
        _ => {
            let s = crate::ui::scale_at(100, 100);
            Panel::open(
                EditDemo { a: Edit::new(""), b: Edit::new("192.168.1.40"), c: Edit::new(""), log: String::new() },
                Opts { x: (600.0 * s) as i32, y: (200.0 * s) as i32, w: 460.0, h: 260.0, activate: true, dismiss: false, ..Default::default() },
            );
        }
    }
}
