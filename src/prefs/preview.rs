//! SettingsWindow.RenderPreview: a small bar and dock drawn from the settings as they are now, over a warm
//! wallpaper. Click a part to go to its settings; point at the dock to try magnify (or the motion picked instead).

use crate::gfx::{Rgba, Weight};
use crate::settings::{PinnedApp, Settings};
use crate::theme::Theme;
use crate::ui::motion::{self, Level};
use crate::ui::Ui;

use super::draw;
use super::window::{ease, grow, snap, ts, Pal, SettingsView, BW, BX};
use crate::win::GetLocalTime;

const PY: f32 = 56.0;
const PH: f32 = 200.0;
const RADIUS: f32 = 12.0;

impl SettingsView {
    pub(super) fn preview(&mut self, ui: &mut Ui, s: &Settings, p: &Pal) {
        let c = ui.c;
        let live = matches!(self.mode, super::window::Mode::Settings);
        let light = !s.dark();
        let accent = p.accent;
        let a = |r: u8, g: u8, b: u8, al: u8| Rgba(r, g, b, al);
        let mut fg = if light { a(0x11, 0x18, 0x27, 255) } else { a(0xF5, 0xF5, 0xF7, 255) };
        let dim = if light { a(0x11, 0x18, 0x27, 0x66) } else { a(0xF5, 0xF5, 0xF7, 0x80) };
        let mut bar_bg = if light { a(240, 240, 246, if s.blur { 225 } else { 255 }) } else { a(26, 26, 34, if s.blur { 210 } else { 255 }) };
        let mut dock_bg = if light { a(255, 255, 255, if s.blur { 130 } else { 255 }) } else { a(40, 40, 52, if s.blur { 140 } else { 255 }) };
        let mut line = if light { a(0, 0, 0, 31) } else { a(255, 255, 255, 36) };
        if s.glass_look() {
            let gl = if light { (246, 246, 248) } else { (36, 36, 42) };
            fg = if light { a(0x1C, 0x1C, 0x22, 255) } else { a(0xF2, 0xF2, 0xF4, 255) };
            bar_bg = a(gl.0, gl.1, gl.2, if s.blur { if light { 200 } else { 176 } } else { 255 });
            dock_bg = a(gl.0, gl.1, gl.2, if s.blur { if light { 130 } else { 120 } } else { 255 });
            line = if light { a(0, 0, 0, 22) } else { a(255, 255, 255, 28) };
        }

        // ── where everything goes (in the preview's own coordinates, then offset by BX, PY) ──
        let (x0, y0) = (BX, PY);
        let size = (s.dock_icon_size as f32 * 0.55).round();
        let dock_bottom = if s.hide_taskbar { 8.0 } else { 26.0 };
        let level = motion::current();

        // The dock's slots: pinned apps (up to 6), then a divider, Downloads and up to 3 stacks.
        struct Slot { icon: Option<String>, letter: bool, folder: Option<Option<&'static str>>, margin_l: f32 }
        let mut slots: Vec<Slot> = Vec::new();
        let pins: Vec<&PinnedApp> = s.pinned.iter().filter(|p| !p.stack).take(6).collect();
        for (i, pin) in pins.iter().enumerate() {
            slots.push(Slot { icon: Some(pin.path.clone()), letter: true, folder: None, margin_l: if i == 0 { 0.0 } else { 3.0 } });
        }
        let divider_after = slots.len();
        slots.push(Slot { icon: None, letter: false, folder: Some(Some(draw::DOWNLOAD)), margin_l: if divider_after == 0 { 0.0 } else { 3.0 } });
        for st in s.stacks.iter().take(3) {
            slots.push(Slot { icon: None, letter: false, folder: Some(draw::glyph_for(&st.path)), margin_l: 3.0 });
        }

        // Magnify (or the motion picked instead): each slot's width, scale and lift, animated toward where the
        // pointer is. `over` is worked out from last frame's layout.
        let over = self.pv_over;
        let n = slots.len();
        let mut widths = Vec::with_capacity(n);
        let mut scales = Vec::with_capacity(n);
        let mut lifts = Vec::with_capacity(n);
        let animate = level != Level::Off;
        for i in 0..n {
            let dist = if over < 0 { 99 } else { (i as i32 - over).abs() };
            let (mut k, mut lift) = (1.0f32, 0.0f32);
            if s.dock_magnify { k = match dist { 0 => 1.5, 1 => 1.22, _ => 1.0 }; }
            else if s.dock_motion == "springy" { k = if dist == 0 { 1.15 } else { 1.0 }; }
            else if s.dock_motion == "lift" { lift = if dist == 0 { 0.2 } else { 0.0 }; }
            else { lift = match dist { 0 => 0.2, 1 => 0.07, _ => 0.0 }; }
            let ms = if animate { 150.0 } else { 0.0 };
            let lift_ms = if !animate { 0.0 } else if s.dock_motion == "springy" { 260.0 } else { 180.0 };
            widths.push(self.tw(ui, ("pv_w", i), (size * k).round(), ms, ease));
            scales.push(self.tw(ui, ("pv_k", i), k, ms, ease));
            lifts.push(self.tw(ui, ("pv_lift", i), -size * lift, lift_ms, grow));
        }

        let icons_w: f32 = slots.iter().zip(&widths).map(|(sl, w)| sl.margin_l + w + 3.0).sum::<f32>() + 13.0;
        let icons_h = (size + 5.0).max(size * 0.9 + 6.0);
        let radius = (size * 0.42).round() + 4.0;
        let ring_w = icons_w + 20.0 + 2.0 + 4.0;
        let ring_h = icons_h + 8.0 + 2.0 + 4.0;
        let ring_x = ((BW - ring_w) / 2.0).round();
        let hidden = if s.dock_hide == "always" { size * 0.85 + dock_bottom } else { 0.0 };

        // ── what the pointer is on (the topmost part wins: corners, tray, bar, dock) ──
        let mut hover: Option<&'static str> = None;
        let mut over_ring = false;
        let mut go: Option<&str> = None;
        if live {
            let zone_h = 70f32.max(size * 1.6 + dock_bottom + 16.0);
            let dock_y = self.pv_dock_y;
            let ring_y = PH - (dock_bottom - 2.0) - ring_h + dock_y;
            if s.show_dock {
                let z = self.hit(ui, "pv_zone", x0, y0 + PH - zone_h, BW, zone_h);
                let r = self.hit(ui, "pv_ring", x0 + ring_x, y0 + ring_y, ring_w, ring_h);
                // The ring sits on top of the zone, so the pointer is on the dock when either has it.
                if z.hovered || r.hovered { hover = Some("dock"); }
                if r.hovered { over_ring = true; }
                if r.clicked { go = Some("dock"); }
            }
            let b = self.hit(ui, "pv_bar", x0 + 6.0, y0 + 6.0, BW - 12.0, 24.0);
            if b.hovered { hover = Some("bar"); over_ring = false; }
            if b.clicked { go = Some("bar"); }
            if s.tray {
                let (tx, ty, tw, th) = self.pv_tray;
                let t = self.hit(ui, "pv_tray", x0 + tx, y0 + ty, tw, th);
                if t.hovered { hover = Some("tray"); }
                if t.clicked { go = Some("tray"); }
            }
            for (k, (right, bottom)) in [(false, false), (true, false), (false, true), (true, true)].into_iter().enumerate() {
                let (cx, cy) = (if right { BW - 22.0 } else { 0.0 }, if bottom { PH - 22.0 } else { 0.0 });
                let h = self.hit(ui, ("pv_corner", k), x0 + cx, y0 + cy, 22.0, 22.0);
                if h.hovered { hover = Some("screens"); self.pv_corner = (right, bottom); over_ring = false; }
                if h.clicked { go = Some("screens"); }
            }
            if hover != Some("dock") { over_ring = false; }
        }
        self.pv_hover = hover;
        if let Some(sec) = go.and_then(|g| super::pages::SECTIONS.iter().position(|x| x.id == g)) {
            self.pending_nav = Some(sec);
        }
        // The dock that hides always comes up while the pointer is on it, and goes down again after.
        let up = hover == Some("dock");
        let target = if up { 0.0 } else { hidden };
        let (ms, curve): (f32, fn(f32) -> f32) = match level {
            Level::Off => (0.0, ease),
            Level::Full => (360.0, if up { grow } else { ease }),
            Level::Reduced => (200.0, ease),
        };
        let dock_y = self.tw(ui, "pv_slide", target, ms, curve);
        self.pv_dock_y = dock_y;

        // Which icon the pointer is nearest, for next frame's magnify.
        let mut slot_x = Vec::with_capacity(n);
        {
            let mut x = ring_x + 2.0 + 1.0 + 10.0;
            for (i, sl) in slots.iter().enumerate() {
                if i == divider_after { x += 13.0; }
                x += sl.margin_l;
                slot_x.push(x);
                x += widths[i] + 3.0;
            }
        }
        // Ask for the pointer only while it's on the dock, so moving along the icons draws again.
        let new_over = match (over_ring, if over_ring { ui.mouse() } else { None }) {
            (true, Some((mx, _))) => (0..n).min_by(|&a, &b| {
                let da = (mx - (x0 + slot_x[a] + widths[a] / 2.0)).abs();
                let db = (mx - (x0 + slot_x[b] + widths[b] / 2.0)).abs();
                da.partial_cmp(&db).unwrap()
            }).map_or(-1, |i| i as i32),
            _ => -1,
        };
        if new_over != self.pv_over { self.pv_over = new_over; ui.redraw(); }

        let focus = self.pv_hover.or(if live { match super::pages::SECTIONS[self.section].id { "bar" => Some("bar"), "dock" => Some("dock"), "tray" => Some("tray"), "screens" => Some("screens"), _ => None } } else { None });

        // ── drawing ──
        let me: *mut SettingsView = self;
        let up_ui: *mut Ui = ui;
        c.layer(Some((x0, y0, BW, PH, RADIUS)), 1.0, || {
            // SAFETY: the closure runs now, and nothing else uses these meanwhile.
            let (me, ui) = unsafe { (&mut *me, &mut *up_ui) };
            c.offset(x0, y0, 1.0, || {
                // A wallpaper: a warm sky with a few soft shapes, so the glass has something to show.
                draw::linear_box(c, (0.0, 0.0, BW, PH), 0.0, (0.4, 0.0), (0.6, 1.0), &[
                    (0.0, a(0xF0, 0xB4, 0x89, 255)), (0.38, a(0xE3, 0x9A, 0x6C, 255)), (0.70, a(0xB8, 0x6A, 0x58, 255)), (1.0, a(0x6E, 0x40, 0x48, 255)),
                ]);
                // Shapes seen through the glass are softened, as BarDock's blur does.
                let soft = if s.blur { 2.0 } else { 0.0 };
                draw::soft_circle(c, -40.0 + 110.0, 40.0 + 110.0, 110.0, soft, a(0x5B, 0x8D, 0xEF, (0.75f32 * 255.0).round() as u8));
                draw::soft_circle(c, BW - 60.0 - 80.0, -50.0 + 80.0, 80.0, soft, a(0xF7, 0xD7, 0x74, (0.8f32 * 255.0).round() as u8));
                draw::soft_circle(c, BW + 40.0 - 90.0, PH + 70.0 - 90.0, 90.0, soft, a(0x3F, 0xB3, 0x9A, (0.7f32 * 255.0).round() as u8));

                // The Windows taskbar, if it's kept.
                if !s.hide_taskbar { c.fill_rect(0.0, PH - 18.0, BW, 18.0, a(20, 24, 33, 235)); }

                // The dock.
                if s.show_dock {
                    let ry = PH - (dock_bottom - 2.0) - ring_h + dock_y;
                    let (dx, dy, dw, dh) = (ring_x + 2.0, ry + 2.0, ring_w - 4.0, ring_h - 4.0);
                    c.fill_round(dx + 1.0, dy + 1.0, dw - 2.0, dh - 2.0, radius - 0.5, dock_bg);
                    c.stroke_round(dx, dy, dw, dh, radius + 0.5, 1.0, line);
                    if focus == Some("dock") { c.stroke_round(ring_x, ry, ring_w, ring_h, radius + 3.0, 2.0, accent); }
                    let bottom = dy + 1.0 + 5.0 + icons_h; // the icons' row's bottom
                    // The divider before Downloads.
                    let dvx = slot_x[divider_after] - slots[divider_after].margin_l - 13.0 + 6.0;
                    c.fill_rect(dvx, bottom - (size * 0.1 + 6.0) - size * 0.8, 1.0, size * 0.8, line);
                    for (i, sl) in slots.iter().enumerate() {
                        let (k, lift) = (scales[i], lifts[i]);
                        let cx = slot_x[i] + widths[i] / 2.0;
                        let ib = bottom - 5.0; // the icon's bottom (the dot is under it)
                        let sz = size * k;
                        let (ix, iy) = (cx - sz / 2.0, ib - sz + lift);
                        if let Some(glyph) = sl.folder {
                            draw::folder(c, ix, iy, sz, glyph);
                        } else if let Some(img) = sl.icon.as_deref().and_then(|path| me.icon(ui, path)) {
                            ui.image(&img, ix, iy, sz, sz);
                        } else if sl.letter {
                            c.fill_round(ix, iy, sz, sz, size * 0.22 * k, accent);
                        }
                        if i == 0 && !pins.is_empty() { c.fill_ellipse(cx, ib + 2.0 + 1.5, 1.5, 1.5, accent); }
                    }
                }

                // The bar: inside the screen with a little room around it and rounded ends.
                c.fill_round(8.0, 8.0, BW - 16.0, 20.0, 7.0, bar_bg);
                if focus == Some("bar") { c.stroke_round(6.0, 6.0, BW - 12.0, 24.0, 9.0, 2.0, accent); }
                let (dr, dots) = crate::theme::icons_data::start_dots(11.0);
                for (dxx, dyy) in dots { c.fill_ellipse(18.0 + dxx as f32, 12.5 + dyy as f32, dr as f32, dr as f32, fg); }
                if s.show_window_title {
                    let t = ui.text("File Explorer", &ts(11.0, Weight::Semibold));
                    c.text(&t, 39.0, 8.0 + snap(ui, (20.0 - t.height.round()) / 2.0), fg);
                }
                let now = GetLocalTime();
                let time = if s.use_24_hour { format!("{:02}:{:02}", now.wHour, now.wMinute) }
                    else { format!("{}:{:02}", if now.wHour % 12 == 0 { 12 } else { now.wHour % 12 }, now.wMinute) };
                let t = ui.text(&time, &ts(11.0, Weight::Normal));
                let tx = BW - 18.0 - t.width;
                c.text(&t, tx, 8.0 + snap(ui, (20.0 - t.height.round()) / 2.0), fg);
                if s.tray {
                    let (tw, th) = (37.0 + 8.0 + 3.0, 9.0 + 4.0 + 3.0);
                    let (bx, by) = (tx - 6.0 - tw, 8.0 + (20.0 - th) / 2.0);
                    me.pv_tray = (bx, by, tw, th);
                    for (k, col) in [dim, dim, accent].into_iter().enumerate() {
                        c.fill_round(bx + 1.5 + 4.0 + k as f32 * 14.0, by + 1.5 + 2.0, 9.0, 9.0, 3.0, col);
                    }
                    if focus == Some("tray") { c.stroke_round(bx, by, tw, th, 5.75, 1.5, accent); }
                }

                // The screen's corners glow where a hot corner is set.
                if live {
                    for (k, (right, bottom)) in [(false, false), (true, false), (false, true), (true, true)].into_iter().enumerate() {
                        let set = match k { 0 => &s.corner_top_left, 1 => &s.corner_top_right, 2 => &s.corner_bottom_left, _ => &s.corner_bottom_right };
                        let on = focus == Some("screens") && set != "none";
                        let op = me.tw(ui, ("pv_glow", k), if on { 1.0 } else { 0.0 }, if level == Level::Off { 0.0 } else { 150.0 }, ease);
                        if op <= 0.001 { continue; }
                        let (sx, sy) = (if right { BW - 22.0 } else { 0.0 }, if bottom { PH - 22.0 } else { 0.0 });
                        let (cx, cy) = (if right { BW } else { 0.0 }, if bottom { PH } else { 0.0 });
                        draw::radial(c, (sx, sy, 22.0, 22.0), cx, cy, 22.0, &[
                            (0.0, Theme::with_alpha(accent, 0.85 * op as f64)), (0.75, Theme::with_alpha(accent, 0.0)),
                        ]);
                    }
                }

                // A fine edge round the screen.
                c.stroke_round(0.0, 0.0, BW, PH, RADIUS + 0.5, 1.0, if light { a(0, 0, 0, 40) } else { a(255, 255, 255, 46) });

                // The label that says where a click goes.
                if let Some(h) = me.pv_hover {
                    let any = [&s.corner_top_left, &s.corner_top_right, &s.corner_bottom_left, &s.corner_bottom_right].iter().any(|c| *c != "none");
                    let text = match h {
                        "tray" => "Background apps ›",
                        "dock" => "Dock settings ›",
                        "screens" => if any { "Screens & corners ›" } else { "Hot corners are off ›" },
                        _ => "Top bar settings ›",
                    };
                    let t = ui.text(text, &ts(11.0, Weight::Normal));
                    let (w, hh) = (t.width + 18.0, t.height.round() + 6.0);
                    let (cx, cy) = match h {
                        "tray" => (BW - 50.0 - w, 36.0),
                        "dock" => (((BW - w) / 2.0).round(), PH - (dock_bottom + size * 1.5 + 22.0) - hh),
                        "screens" => {
                            let (right, bottom) = me.pv_corner;
                            (if right { BW - 26.0 - w } else { 26.0 }, if bottom { PH - 10.0 - hh } else { 36.0 })
                        }
                        _ => (12.0, 36.0),
                    };
                    c.fill_round(cx, cy, w, hh, 10.0, a(20, 20, 26, 217));
                    c.text(&t, cx + 9.0, cy + 3.0, Rgba(255, 255, 255, 255));
                }
            });
        });
    }
}
