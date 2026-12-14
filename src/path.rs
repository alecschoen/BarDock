//! A small SVG path parser: BarDock's line icons are SVG path strings on a 24×24 grid.
//! They become Direct2D path geometries (device independent, so they're made once).

use windows::core::Result;
use windows::Foundation::Numerics::Matrix3x2;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;

fn tokens(d: &str) -> Vec<Tok> {
    let mut out = Vec::new();
    let b = d.as_bytes();
    let mut i = 0;
    while i < b.len() {
        let c = b[i] as char;
        if c.is_ascii_alphabetic() {
            out.push(Tok::Cmd(c));
            i += 1;
        } else if c == '-' || c == '+' || c == '.' || c.is_ascii_digit() {
            let start = i;
            let mut seen_dot = false;
            let mut seen_e = false;
            if c == '-' || c == '+' { i += 1; }
            while i < b.len() {
                let ch = b[i] as char;
                if ch.is_ascii_digit() { i += 1; }
                else if ch == '.' && !seen_dot && !seen_e { seen_dot = true; i += 1; }
                else if (ch == 'e' || ch == 'E') && !seen_e { seen_e = true; i += 1; if i < b.len() && (b[i] == b'-' || b[i] == b'+') { i += 1; } }
                else { break; }
            }
            out.push(Tok::Num(d[start..i].parse().unwrap_or(0.0)));
        } else {
            i += 1;
        }
    }
    out
}

#[derive(Clone, Copy)]
enum Tok { Cmd(char), Num(f32) }

/// Parse <paramref name="d"/> into a geometry, scaled by `scale` (24 → icon size).
pub fn geometry(factory: &ID2D1Factory1, d: &str, scale: f32) -> Result<ID2D1Geometry> {
    // SAFETY: `factory` is a live Direct2D factory the caller holds; the new geometry is owned here.
    let path = unsafe { factory.CreatePathGeometry()? };
    // SAFETY: `path` was made just above and hasn't been opened yet.
    let sink = unsafe { path.Open()? };
    let toks = tokens(d);
    let mut i = 0;
    let (mut cx, mut cy) = (0f32, 0f32);
    let (mut sx, mut sy) = (0f32, 0f32);
    let mut open = false;
    let mut cmd = 'M';
    let p = |x: f32, y: f32| D2D_POINT_2F { x: x * scale, y: y * scale };
    let num = |i: &mut usize| -> Option<f32> {
        if let Some(Tok::Num(v)) = toks.get(*i) { *i += 1; Some(*v) } else { None }
    };
    // SAFETY: `sink` is the open sink of `path`, used only on this thread and closed at the end; every segment passed is a local struct (a figure command out of order only puts the sink in an error state that Close reports).
    unsafe {
        while i < toks.len() {
            if let Tok::Cmd(c) = toks[i] { cmd = c; i += 1; }
            match cmd {
                'M' | 'm' => {
                    let (Some(x), Some(y)) = (num(&mut i), num(&mut i)) else { break };
                    if open { sink.EndFigure(D2D1_FIGURE_END_OPEN); }
                    if cmd == 'm' { cx += x; cy += y; } else { cx = x; cy = y; }
                    sx = cx; sy = cy;
                    sink.BeginFigure(p(cx, cy), D2D1_FIGURE_BEGIN_FILLED);
                    open = true;
                    // Further pairs are line-tos.
                    cmd = if cmd == 'm' { 'l' } else { 'L' };
                }
                'L' | 'l' => {
                    let (Some(x), Some(y)) = (num(&mut i), num(&mut i)) else { break };
                    if cmd == 'l' { cx += x; cy += y; } else { cx = x; cy = y; }
                    sink.AddLine(p(cx, cy));
                }
                'H' | 'h' => {
                    let Some(x) = num(&mut i) else { break };
                    if cmd == 'h' { cx += x; } else { cx = x; }
                    sink.AddLine(p(cx, cy));
                }
                'V' | 'v' => {
                    let Some(y) = num(&mut i) else { break };
                    if cmd == 'v' { cy += y; } else { cy = y; }
                    sink.AddLine(p(cx, cy));
                }
                'C' | 'c' => {
                    let v: Vec<f32> = (0..6).filter_map(|_| num(&mut i)).collect();
                    if v.len() < 6 { break; }
                    let (ox, oy) = if cmd == 'c' { (cx, cy) } else { (0.0, 0.0) };
                    sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                        point1: p(ox + v[0], oy + v[1]), point2: p(ox + v[2], oy + v[3]), point3: p(ox + v[4], oy + v[5]),
                    });
                    cx = ox + v[4]; cy = oy + v[5];
                }
                'A' | 'a' => {
                    let v: Vec<f32> = (0..7).filter_map(|_| num(&mut i)).collect();
                    if v.len() < 7 { break; }
                    let (x, y) = if cmd == 'a' { (cx + v[5], cy + v[6]) } else { (v[5], v[6]) };
                    sink.AddArc(&D2D1_ARC_SEGMENT {
                        point: p(x, y),
                        size: D2D_SIZE_F { width: v[0] * scale, height: v[1] * scale },
                        rotationAngle: v[2],
                        sweepDirection: if v[4] != 0.0 { D2D1_SWEEP_DIRECTION_CLOCKWISE } else { D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE },
                        arcSize: if v[3] != 0.0 { D2D1_ARC_SIZE_LARGE } else { D2D1_ARC_SIZE_SMALL },
                    });
                    cx = x; cy = y;
                }
                'Z' | 'z' => {
                    if open { sink.EndFigure(D2D1_FIGURE_END_CLOSED); open = false; }
                    cx = sx; cy = sy;
                    // A command letter must follow.
                    if let Some(Tok::Num(_)) = toks.get(i) { i += 1; }
                }
                _ => { i += 1; }
            }
        }
        if open { sink.EndFigure(D2D1_FIGURE_END_OPEN); }
        sink.Close()?;
    }
    Ok(path.into())
}

pub fn translate(x: f32, y: f32) -> Matrix3x2 { Matrix3x2 { M11: 1.0, M12: 0.0, M21: 0.0, M22: 1.0, M31: x, M32: y } }

pub fn transform(m11: f32, m12: f32, m21: f32, m22: f32, x: f32, y: f32) -> Matrix3x2 { Matrix3x2 { M11: m11, M12: m12, M21: m21, M22: m22, M31: x, M32: y } }
