//! One frame of the dock (Dock.cs's Frame): the slide, the magnify bump (or the wave, lift or spring), bounces, the
//! drag, then where every piece goes, on whole pixels as WPF's layout rounding puts it. And how each piece is drawn.

use std::collections::HashMap;
use std::f32::consts::PI;
use std::rc::Rc;
use std::time::Instant;

use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct2D::ID2D1RenderTarget;

use super::signals::Progress;
use super::{folder, Dock, Kind, Piece, BOTTOM_MARGIN, GAP, MAX_SCALE, PAD, SIDE_PAD};
use crate::compdock::Sprite;
use crate::gfx::{Canvas, Icon, Text, Weight};
use crate::theme::Theme;
use crate::ui;

/// Room around a badge for its shadow (pixels).
const BADGE_PAD: i32 = 3;

/// What drawing a piece needs besides the piece.
struct Res<'a> { icons: &'a HashMap<String, Rc<Icon>>, texts: &'a HashMap<String, Text>, t: &'a Theme, scale: f32 }

impl Dock {
    /// Advance by `dt` seconds and show the result; true while anything still moves.
    pub(super) fn frame(&mut self, dt: f32) -> bool {
        let st = ui::settings();
        let s = self.s;
        let mut moving = self.slide.step(dt);
        if if self.fan_open { self.fan_u < 1.0 } else { self.fan_u > 0.0 } {
            let mut u = (self.fan_u + if self.fan_open { dt / super::fan::OPEN_SEC } else { -dt / super::fan::CLOSE_SEC }).clamp(0.0, 1.0);
            // The folder opens first and the files leave it from 0.22 on. Their icons come from another thread: the
            // fan waits there a moment for them, so the files rise together, not one by one after it has opened.
            if self.fan_open && self.fan.iter().any(|f| f.waiting) && self.fan_since.elapsed().as_millis() < super::fan::ICON_WAIT_MS { u = u.min(0.2); }
            self.fan_u = u;
            moving = true;
        }
        // A Grid or List panel opens its stack's folder the same way the fan does.
        let lid_open = self.view.is_some() && self.lid_stack.is_some() && self.lid_stack.as_deref() == self.view.as_ref().map(|v| v.0.as_str());
        if if lid_open { self.lid_u < 1.0 } else { self.lid_u > 0.0 } {
            self.lid_u = (self.lid_u + if lid_open { dt / super::fan::OPEN_SEC } else { -dt / super::fan::CLOSE_SEC }).clamp(0.0, 1.0);
            moving = true;
        }
        if !lid_open && self.lid_u <= 0.0 { self.lid_stack = None; }
        // A stack's folder opens with its fan or panel; shut otherwise.
        let (fs, fu, ls, lu) = (self.fan_stack.clone(), self.fan_u, self.lid_stack.clone(), self.lid_u);
        for it in self.items.iter_mut().filter(|i| i.kind == Kind::Stack) {
            it.open = if fs.as_deref() == Some(it.key.as_str()) { fu } else if ls.as_deref() == Some(it.key.as_str()) { lu } else { 0.0 };
        }

        let win_w = self.win_w;
        let win_h = self.win_h;
        let panel_h = s + 2.0 * PAD;
        let slide_y = self.slide.value * (panel_h + BOTTOM_MARGIN + 6.0);
        let panel_bottom = win_h - BOTTOM_MARGIN + slide_y;

        // Base layout (no magnification) to find where the mouse is relative to each icon.
        let base_w = self.base_width();
        let mut x = win_w / 2.0 - base_w / 2.0 + SIDE_PAD;
        for it in self.items.iter_mut() {
            let w = if it.kind == Kind::Separator { 1.0 + 2.0 * GAP } else { s };
            it.center = x + w / 2.0;
            x += w + GAP;
        }

        // Magnification: a smooth bump around the mouse. While a preview or a menu is open the icon under it stays
        // magnified.
        let center_of = |k: &Option<String>| k.as_ref().and_then(|k| self.items.iter().find(|i| &i.key == k)).map(|i| i.center);
        let mut mouse_x = self.mouse.map(|m| m.0).or_else(|| center_of(if self.preview_item.is_some() { &self.preview_item } else { &self.menu_item }));
        // While a stack's fan is open, keep the dock still: the stack stays magnified unless the mouse is on the dock
        // itself. (Between the fan's files the window is see-through, so the mouse "leaves" it there; that mustn't
        // shrink the stack either.)
        if self.fan_open && self.mouse.map(|m| m.1 < panel_bottom - panel_h - 4.0).unwrap_or(true) {
            mouse_x = center_of(&self.fan_stack).or(mouse_x);
        }
        let near = mouse_x.is_some() && self.slide.value < 0.5;
        let hovering = near && st.dock_magnify;
        // With magnify off the icons keep their size; instead a gentle wave follows the mouse. Or "lift" (only the
        // icon under the mouse rises) or "springy" (it grows a little, overshoots and settles).
        let wave = near && !st.dock_magnify && self.drag.is_none();
        let motion = st.dock_motion.as_str();
        let mx = mouse_x.unwrap_or(f32::NAN);
        for it in self.items.iter_mut() {
            let (mut target, mut rise, mut spring) = (1.0, 0.0, 1.0);
            if it.kind != Kind::Separator {
                let d = (mx - it.center).abs();
                if hovering {
                    let range = s * 2.6;
                    if d < range { target = 1.0 + (MAX_SCALE - 1.0) * (d / range * PI / 2.0).cos(); }
                } else if wave {
                    let under = d <= (s + GAP) / 2.0;
                    if motion == "lift" { rise = if under { s * 0.24 } else { 0.0 }; }
                    else if motion == "springy" { spring = if under { 1.2 } else { 1.0 }; }
                    else {
                        let r = d / (s * 1.05);
                        rise = s * 0.2 * (-r * r).exp();
                        if rise < 0.3 { rise = 0.0; }
                    }
                }
            }
            it.scale.target = target;
            moving |= it.scale.step(dt);
            it.rise.target = rise;
            moving |= it.rise.step(dt);
            // A lightly damped spring, so it bounces past its size once before settling.
            let h = dt.min(1.0 / 30.0);
            it.spring_v += (260.0 * (spring - it.spring) - 13.0 * it.spring_v) * h;
            it.spring += it.spring_v * h;
            if (spring - it.spring).abs() < 0.001 && it.spring_v.abs() < 0.01 { it.spring = spring; it.spring_v = 0.0; } else { moving = true; }
        }

        // Room for folders about to be dropped as a stack.
        self.drop_gap.target = if self.drop_stack_at >= 0 { s + GAP } else { 0.0 };
        moving |= self.drop_gap.step(dt);
        let mut gap_before = usize::MAX;
        if self.drop_gap.value > 0.01 {
            if self.drop_stack_at >= 0 { self.last_gap_at = self.drop_stack_at as usize; }
            gap_before = self.last_gap_at.min(self.items.len().saturating_sub(1));
        }
        let gap = self.drop_gap.value;

        // Real layout with magnified sizes, centred.
        let mut total = 2.0 * SIDE_PAD - GAP + gap;
        for it in &self.items { total += if it.kind == Kind::Separator { 1.0 + 2.0 * GAP } else { s * it.scale.value } + GAP; }
        let panel_x = (win_w / 2.0 - total / 2.0).round();
        let panel_top = panel_bottom - panel_h;
        self.panel_top = panel_top;

        let sc = self.scale;
        let p = |v: f32| (v * sc).round();
        let mut low: Vec<Sprite<Piece>> = Vec::new(); // tiles and dots (z 0)
        let mut stacks: Vec<Sprite<Piece>> = Vec::new(); // stacks' folders (z 3)
        let mut deco: Vec<Sprite<Piece>> = Vec::new(); // progress, attention dots, badges (z 5 and 6)
        let mut badges: Vec<Sprite<Piece>> = Vec::new();
        let mut top: Vec<Sprite<Piece>> = Vec::new(); // the dragged icon (z 50), then the label (z 100)
        let signals = super::signals::running();
        let now = Instant::now();
        let sliding = self.drag.is_some() || self.slide_until.map(|t| now < t).unwrap_or(false);
        if sliding { moving = true; }
        let line_h = p(panel_h - 20.0) as i32;
        x = panel_x + SIDE_PAD;
        let (drag, drag_x) = (self.drag.clone(), self.drag_x);
        let mut gap_x = f32::NAN;
        for (ii, it) in self.items.iter_mut().enumerate() {
            if ii == gap_before { gap_x = x; x += gap; }
            if it.kind == Kind::Separator {
                it.x = x;
                it.size = 1.0 + 2.0 * GAP;
                low.push(Sprite::at(Piece::Sep(line_h), p(x + GAP), p(panel_top + 10.0), p(1.0).max(1.0) as i32, line_h));
                x += 1.0 + 2.0 * GAP + GAP;
                continue;
            }
            let size = s * it.scale.value;
            let mut bounce: f32 = 0.0;
            if let Some(b) = it.bounce_start {
                let bt = (now - b).as_secs_f32();
                if bt < 1.6 { bounce = (bt * PI * 2.5).sin().abs() * s * 0.4 * (1.0 - bt / 1.6); moving = true; }
            }
            // Asking for attention: three tall hops, each a little lower.
            if let Some(a) = it.attn_start {
                let at = (now - a).as_secs_f32();
                if at < 1.5 { bounce = bounce.max((at * PI * 2.0).sin().abs() * s * 0.6 * (1.0 - at / 2.2)); moving = true; }
            }
            it.x = x;
            it.size = size;
            // Icons slide to their new places while one is dragged (and just after it's dropped).
            let dragged = drag.as_deref() == Some(it.key.as_str());
            let (mut draw_x, mut lift) = (x, 0.0);
            if dragged {
                draw_x = drag_x - size / 2.0;
                lift = s * 0.18;
                it.draw_x.value = draw_x;
                it.draw_x.target = draw_x;
            } else if sliding && it.placed {
                it.draw_x.target = x;
                if it.draw_x.step(dt) { moving = true; }
                draw_x = it.draw_x.value;
            } else {
                it.draw_x.value = x;
                it.draw_x.target = x;
            }
            it.placed = true;
            // The springy motion draws the icon bigger around its middle without moving its neighbours.
            let drawn = size * it.spring;
            let left = draw_x - (drawn - size) / 2.0;
            let tile_top = panel_bottom - PAD - drawn - bounce - lift - it.rise.value;
            it.tile = (left, tile_top, drawn);
            let px = p(drawn) as i32;
            let piece = match it.kind {
                Kind::Stack => match (&it.newest, &it.icon) {
                    (Some(_), Some(k)) => Piece::Newest(k.clone(), px),
                    _ => Piece::Folder(it.glyph, px, (it.open * 1000.0).round() as u16),
                },
                _ => match &it.icon {
                    Some(k) => Piece::Icon(k.clone(), px),
                    None => Piece::Letter(it.name.chars().next().map(|c| c.to_uppercase().next().unwrap_or(c)).unwrap_or('?'), px),
                },
            };
            let mut sp = Sprite::at(piece, p(left), p(tile_top), px, px);
            if dragged { sp.opacity = 0.9; top.push(sp); }
            else if it.kind == Kind::Stack { stacks.push(sp); }
            else { low.push(sp); }
            if signals && it.kind == Kind::App {
                // The progress bar and attention dot, laid out on a 52-unit icon and scaled with it.
                let k = drawn / 52.0;
                let op = if dragged { 0.9 } else { 1.0 };
                let (kind, v) = it.prog;
                if kind != Progress::None {
                    let (tx, ty) = (left + 6.0 * k, tile_top + 42.0 * k);
                    let (tw, th) = (p(40.0 * k) as i32, p(5.0 * k) as i32);
                    let mut t = Sprite::at(Piece::ProgTrack(tw, th), p(tx), p(ty), tw, th);
                    t.opacity = op;
                    deco.push(t);
                    let (fx, fw) = if kind == Progress::Indeterminate {
                        // No amount known: a short piece slides back and forth.
                        let ph = ((now - it.prog_since).as_secs_f32() / 0.9) % 2.0;
                        let u = if ph < 1.0 { ph } else { 2.0 - ph };
                        moving = true;
                        (26.0 * u, 14.0)
                    } else { (0.0, (40.0 * v).max(3.0)) };
                    let fw = p(fw * k) as i32;
                    let mut f = Sprite::at(Piece::ProgFill(kind, fw, th), p(tx + fx * k), p(ty), fw, th);
                    f.opacity = op;
                    deco.push(f);
                }
                if it.attention {
                    let ax = if it.badge.is_some() { -4.0 } else { 42.0 };
                    let d = p(14.0 * k) as i32;
                    let mut a = Sprite::at(Piece::Attn(d), p(left + ax * k), p(tile_top - 4.0 * k), d, d);
                    a.opacity = op;
                    deco.push(a);
                }
                // The badge: its middle where the icon's top-right corner is, at the picture's own size in screen
                // pixels and on whole pixels, as the taskbar shows it.
                if let Some(i) = it.badge.and_then(|b| self.icons.get(&format!("badge:{b}")).map(|i| (b, i))) {
                    let (bw, bh) = pixel_size(i.1);
                    let (cx, cy) = (left + drawn * 47.0 / 52.0, tile_top + drawn * 5.0 / 52.0);
                    let (bx, by) = ((cx * sc - bw as f32 / 2.0).round(), (cy * sc - bh as f32 / 2.0).round());
                    let mut b = Sprite::at(Piece::Badge(i.0, bw as i32, bh as i32), bx - BADGE_PAD as f32, by - BADGE_PAD as f32, bw as i32 + 2 * BADGE_PAD, bh as i32 + 2 * BADGE_PAD);
                    b.opacity = op;
                    badges.push(b);
                }
            }
            if it.running {
                let d = p(4.0) as i32;
                low.push(Sprite::at(Piece::Dot(it.front), p(draw_x + size / 2.0 - 2.0), p(panel_bottom - 5.0), d, d));
            }
            x += size + GAP;
        }

        // The name label above the hovered icon (or above the icon files are being dragged onto, so you can see
        // where they'll go).
        let hk = self.drop_item.as_ref().or(self.hover.as_ref());
        let hi = hk.and_then(|k| self.items.iter().find(|i| &i.key == k));
        let on_drop = hi.is_some() && hk == self.drop_item.as_ref();
        let mut show_label = hi.is_some() && self.drag.is_none() && self.slide.value < 0.5
            && (on_drop || (!self.fan_open && !self.menu_open && self.preview.is_none()));
        let mut label_rect = None;
        if self.drop_stack_at >= 0 && !gap_x.is_nan() {
            // "Keep “Documents” in the Dock", over the gap that opened for it.
            let text = format!("Keep {} in the Dock", self.drop_stack_name);
            let g = ui::gfx();
            let t = self.texts.entry(text.clone()).or_insert_with(|| g.text_ideal(&text, 12.5, Weight::Semibold));
            let (lw, lh) = (t.width.ceil() + 22.0, t.height.ceil() + 11.0);
            let lx = (gap_x + gap / 2.0 - GAP / 2.0 - lw / 2.0).round();
            let ly = (panel_bottom - PAD - s - 12.0 - lh).round();
            top.push(Sprite::at(Piece::Label(text), p(lx), p(ly), p(lw) as i32, p(lh) as i32));
            label_rect = Some((p(lx) as i32, p(ly) as i32, p(lw) as i32, p(lh) as i32));
            show_label = false;
        }
        if let (true, Some(hi)) = (show_label, hi) {
            let name = hi.name.clone();
            let (hx, hs, hr) = (hi.x, hi.size, hi.rise.value);
            let g = ui::gfx();
            let t = self.texts.entry(name.clone()).or_insert_with(|| g.text_ideal(&name, 12.5, Weight::Semibold));
            // Sized as WPF lays it out: the text's box rounded up to whole pixels, then padding and border.
            let lw = t.width.ceil() + 22.0;
            let lh = t.height.ceil() + 11.0;
            let lx = (hx + hs / 2.0 - lw / 2.0).round();
            let ly = (panel_bottom - PAD - hs - hr - 12.0 - lh).round();
            top.push(Sprite::at(Piece::Label(name), p(lx), p(ly), p(lw) as i32, p(lh) as i32));
            label_rect = Some((p(lx) as i32, p(ly) as i32, p(lw) as i32, p(lh) as i32));
        }

        let mut sprites = low;
        sprites.append(&mut stacks);
        let mut fan_region = Vec::new();
        moving |= self.fan_sprites(panel_bottom, &mut sprites, &mut fan_region);
        sprites.append(&mut deco);
        sprites.append(&mut badges);
        sprites.append(&mut top);

        // Where the panel is on screen (for the edge reveal and the overlap test); blur behind it.
        let wr = self.win;
        let (ppx, ppy, ppw, pph) = (p(panel_x), p(panel_top), p(total), p(panel_h));
        if self.slide.target < 0.5 || self.panel_px.right == self.panel_px.left {
            self.panel_px = RECT { left: wr.left + ppx as i32, top: wr.top + p(win_h - BOTTOM_MARGIN - panel_h) as i32, right: wr.left + (ppx + ppw) as i32, bottom: wr.top + p(win_h - BOTTOM_MARGIN) as i32 };
        }
        let radius = (s * 0.42).round();
        let g = ui::gfx();
        let t = ui::theme();
        if st.blur {
            let shapes: Vec<(f32, f32, f32, f32, f32)> = if ppy < p(win_h) { vec![(ppx, ppy, ppw, pph, p(radius))] } else { vec![] };
            g.set_blur(&mut self.surface, &shapes);
        }
        // The window takes the mouse where something shows (WPF passes clicks through see-through pixels). Windows
        // also draws only inside this region, so the attention dots and badges that stick out past a magnified
        // icon's square are in it too.
        let mut region = vec![RECT { left: ppx as i32, top: ppy as i32, right: (ppx + ppw) as i32, bottom: (ppy + pph) as i32 }];
        for sp in sprites.iter() {
            if matches!(sp.look, Piece::Icon(..) | Piece::Letter(..) | Piece::Folder(..) | Piece::Newest(..) | Piece::Attn(..) | Piece::Badge(..)) {
                region.push(RECT { left: sp.x as i32, top: sp.y as i32, right: sp.x as i32 + sp.w, bottom: sp.y as i32 + sp.h });
            }
        }
        if let Some((lx, ly, lw, lh)) = label_rect { region.push(RECT { left: lx, top: ly, right: lx + lw, bottom: ly + lh }); }
        region.append(&mut fan_region);
        self.comp.set_region(&region);

        let res = Res { icons: &self.icons, texts: &self.texts, t: &t, scale: sc };
        let _ = self.comp.panel_look(&g, pph as i32, p(radius) as i32, t.dock_bg, t.edge);
        let r = self.comp.apply(&g, Some((ppx, ppy, ppw, pph)), &sprites, &mut |look, c, rt, w, h| paint(&res, look, c, rt, w, h));
        if let Err(e) = r { crate::log(&format!("dock frame failed: {e:?}")); }
        moving
    }
}

/// Draw one piece into its surface (w × h pixels).
fn paint(r: &Res, look: &Piece, c: &Canvas, rt: &ID2D1RenderTarget, w: i32, h: i32) {
    let (wf, hf) = (w as f32, h as f32);
    match look {
        Piece::Icon(k, _) => if let Some(i) = r.icons.get(k) { c.bitmap(i, 0.0, 0.0, wf, hf); },
        Piece::Letter(ch, _) => {
            // No icon: a rounded tile in the accent with the first letter, white and bold, filling it but for a margin.
            let s = wf / r.scale; // the tile in DIPs
            c.offset(0.0, 0.0, r.scale, || {
                c.fill_round(0.0, 0.0, s, s, s * 0.23, r.t.accent);
                let g = ui::gfx();
                let t = g.text_ideal(&ch.to_string(), 20.0, Weight::Bold);
                let inner = s - 2.0 * s * 0.22;
                let k = (inner / t.width.max(1.0)).min(inner / t.height.max(1.0));
                c.offset(s / 2.0 - t.width * k / 2.0, s / 2.0 - t.height * k / 2.0, k, || c.text(&t, 0.0, 0.0, crate::gfx::Rgba(255, 255, 255, 255)));
            });
        }
        Piece::Folder(glyph, _, open) => folder::draw(&ui::gfx(), c, rt, 0.0, 0.0, wf, *glyph, *open as f32 / 1000.0),
        Piece::Newest(k, _) => folder::newest(c, rt, 0.0, 0.0, wf, r.icons.get(k).map(|i| &**i)),
        Piece::Sep(_) => c.fill_rect(0.0, 0.0, wf, hf, r.t.line),
        Piece::Dot(front) => c.fill_ellipse(wf / 2.0, hf / 2.0, wf / 2.0, hf / 2.0, if *front { r.t.accent } else { r.t.fg.alpha(0.75) }),
        Piece::ProgTrack(..) => {
            // The empty part shows on dark icons too.
            let r2 = hf / 2.0;
            c.fill_round(0.0, 0.0, wf, hf, r2, crate::gfx::Rgba(0, 0, 0, 140));
            let t = 0.75 * hf / 5.0;
            // SAFETY: `rt` is the live render target this piece is painted on; the rect and brush are locals.
            unsafe {
                let rr = windows::Win32::Graphics::Direct2D::D2D1_ROUNDED_RECT {
                    rect: windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F { left: t / 2.0, top: t / 2.0, right: wf - t / 2.0, bottom: hf - t / 2.0 },
                    radiusX: (r2 - t / 2.0).max(0.0), radiusY: (r2 - t / 2.0).max(0.0),
                };
                let b = rt.CreateSolidColorBrush(&crate::gfx::Rgba(255, 255, 255, 120).d2d(), None);
                if let Ok(b) = b { rt.DrawRoundedRectangle(&rr, &b, t, None); }
            }
        }
        Piece::ProgFill(kind, ..) => {
            let col = match kind { Progress::Error => crate::gfx::Rgba(0xEF, 0x44, 0x44, 255), Progress::Paused => crate::gfx::Rgba(0xFA, 0xCC, 0x15, 255), _ => crate::gfx::Rgba(255, 255, 255, 255) };
            c.fill_round(0.0, 0.0, wf, hf, (hf / 2.0).min(wf / 2.0), col);
        }
        Piece::Attn(_) => {
            // Amber, ringed in the dock's colour so it stands off the icon.
            let t = 2.0 * wf / 14.0;
            let bg = r.t.dock_bg;
            c.fill_ellipse(wf / 2.0, hf / 2.0, wf / 2.0, hf / 2.0, crate::gfx::Rgba(0xF5, 0x9E, 0x0B, 255));
            c.stroke_ellipse(wf / 2.0, hf / 2.0, wf / 2.0 - t / 2.0, hf / 2.0 - t / 2.0, t, crate::gfx::Rgba(bg.0, bg.1, bg.2, 255));
        }
        Piece::Badge(id, bw, bh) => {
            if let Some(i) = r.icons.get(&format!("badge:{id}")) { badge(c, rt, i, *bw, *bh, r.scale); }
        }
        Piece::Smooth(inner) => paint(r, inner, c, rt, w, h),
        Piece::FanLabel(text, hovered) => {
            let Some(t) = r.texts.get(&format!("fan:{text}")) else { return };
            c.offset(0.0, 0.0, r.scale, || super::fan::paint_label(c, t, wf / r.scale, hf / r.scale, *hovered));
        }
        Piece::Label(name) => {
            let Some(t) = r.texts.get(name) else { return };
            let (lw, lh) = (wf / r.scale, hf / r.scale);
            c.offset(0.0, 0.0, r.scale, || {
                c.fill_round(0.0, 0.0, lw, lh, 7.0, r.t.tooltip);
                c.edge_round(0.0, 0.0, lw, lh, 7.0, r.t.edge);
                c.text_on(t, 11.0, 5.0, r.t.fg, r.t.tooltip);
            });
        }
    }
}

/// A badge at its own pixel size with WPF's DropShadowEffect (blur 3, depth 1, 315°, opacity 0.4) under it.
fn badge(c: &Canvas, rt: &ID2D1RenderTarget, icon: &Icon, w: i32, h: i32, scale: f32) {
    use windows::core::Interface;
    use windows::Win32::Graphics::Direct2D::Common::*;
    use windows::Win32::Graphics::Direct2D::*;
    let pad = BADGE_PAD as f32;
    let shadow = || -> Option<()> {
        // SAFETY: `rt` is the live render target being drawn on, and the layer, bitmap and effect are made from it
        // here and alive to the end. Each SetValue gets bytes of its property's exact type: one f32, then four.
        unsafe {
            let dc: ID2D1DeviceContext = rt.cast().ok()?;
            let size = D2D_SIZE_F { width: w as f32, height: h as f32 };
            let layer = rt.CreateCompatibleRenderTarget(Some(&size), None, None, D2D1_COMPATIBLE_RENDER_TARGET_OPTIONS_NONE).ok()?;
            layer.BeginDraw();
            layer.Clear(Some(&D2D1_COLOR_F::default()));
            let bmp = layer.CreateBitmapFromWicBitmap(icon.source(), None).ok()?;
            layer.DrawBitmap(&bmp, None, 1.0, D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR, None);
            layer.EndDraw(None, None).ok()?;
            let img: ID2D1Image = layer.GetBitmap().ok()?.cast().ok()?;
            let fx = dc.CreateEffect(&CLSID_D2D1Shadow).ok()?;
            fx.SetInput(0, &img, true);
            // WPF's blur radius is about three standard deviations; its depth and radius are in DIPs.
            let sd: f32 = scale; // a 3-DIP radius: 1 DIP of standard deviation
            let _ = fx.SetValue(D2D1_SHADOW_PROP_BLUR_STANDARD_DEVIATION.0 as u32, D2D1_PROPERTY_TYPE_FLOAT, &sd.to_le_bytes());
            let col: [f32; 4] = [0.0, 0.0, 0.0, 0.4];
            let bytes: Vec<u8> = col.iter().flat_map(|f| f.to_le_bytes()).collect();
            let _ = fx.SetValue(D2D1_SHADOW_PROP_COLOR.0 as u32, D2D1_PROPERTY_TYPE_VECTOR4, &bytes);
            let d = std::f32::consts::FRAC_1_SQRT_2 * scale;
            dc.DrawImage(&fx.GetOutput().ok()?, Some(&D2D_POINT_2F { x: pad + d, y: pad + d }), None, D2D1_INTERPOLATION_MODE_LINEAR, D2D1_COMPOSITE_MODE_SOURCE_OVER);
            dc.DrawImage(&img, Some(&D2D_POINT_2F { x: pad, y: pad }), None, D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR, D2D1_COMPOSITE_MODE_SOURCE_OVER);
            Some(())
        }
    };
    if shadow().is_none() { c.bitmap(icon, pad, pad, w as f32, h as f32); }
}

/// A picture's size in pixels.
fn pixel_size(i: &Icon) -> (u32, u32) {
    let (mut w, mut h) = (16u32, 16u32);
    // SAFETY: the icon's WIC source is alive while `i` is borrowed; GetSize writes two u32 locals.
    unsafe { let _ = i.source().GetSize(&mut w, &mut h); }
    (w, h)
}
