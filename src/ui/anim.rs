//! Animation helpers, as BarDock's Anim.cs and WPF's easing functions.

use std::time::{Duration, Instant};

/// A value that eases towards its target every frame (critically damped, no overshoot). Anim.cs's Smooth.
#[derive(Clone, Copy, Debug)]
pub struct Smooth { pub value: f32, pub target: f32, pub speed: f32 }

impl Smooth {
    pub fn new(v: f32, speed: f32) -> Smooth { Smooth { value: v, target: v, speed } }
    /// Advance by dt seconds; true while still moving.
    pub fn step(&mut self, dt: f32) -> bool {
        let d = self.target - self.value;
        if d.abs() < 0.01 { self.value = self.target; return false; }
        self.value += d * (1.0 - (-dt * self.speed).exp());
        true
    }
    pub fn snap(&mut self) { self.value = self.target; }
}

/// WPF's easing functions (EaseOut unless named otherwise).
#[allow(dead_code)] // every easing BarDock uses somewhere
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ease { Linear, QuadOut, QuadInOut, CubicOut, CubicIn, CubicInOut, SineInOut, QuinticOut, BackOut(f32) }

impl Ease {
    pub fn at(self, t: f32) -> f32 {
        let t = t.clamp(0.0, 1.0);
        match self {
            Ease::Linear => t,
            Ease::QuadOut => 1.0 - (1.0 - t) * (1.0 - t),
            Ease::QuadInOut => if t < 0.5 { 2.0 * t * t } else { 1.0 - (-2.0 * t + 2.0).powi(2) / 2.0 },
            Ease::CubicOut => 1.0 - (1.0 - t).powi(3),
            Ease::CubicIn => t * t * t,
            Ease::CubicInOut => if t < 0.5 { 4.0 * t * t * t } else { 1.0 - (-2.0 * t + 2.0).powi(3) / 2.0 },
            Ease::SineInOut => -((std::f32::consts::PI * t).cos() - 1.0) / 2.0,
            Ease::QuinticOut => 1.0 - (1.0 - t).powi(5),
            // WPF BackEase (EaseOut) with Amplitude a.
            Ease::BackOut(a) => { let u = 1.0 - t; 1.0 - (u * u * u - u * a * (std::f32::consts::PI * u).sin()) }
        }
    }
}

/// A value animated from where it is to a target over a fixed time (a WPF DoubleAnimation with an easing).
/// Setting a new target starts from the current value, as WPF does with a From-less animation.
#[derive(Clone, Copy, Debug)]
pub struct Tween { from: f32, pub target: f32, start: Instant, dur: Duration, pub ease: Ease }

impl Tween {
    pub fn new(v: f32) -> Tween { Tween { from: v, target: v, start: Instant::now(), dur: Duration::ZERO, ease: Ease::CubicOut } }
    pub fn to(&mut self, target: f32, ms: u32, ease: Ease) {
        if (target - self.target).abs() < 1e-6 { return; }
        self.from = self.value();
        self.target = target;
        self.start = Instant::now();
        self.dur = Duration::from_millis(ms as u64);
        self.ease = ease;
    }
    pub fn set(&mut self, v: f32) { self.from = v; self.target = v; self.dur = Duration::ZERO; }
    pub fn value(&self) -> f32 {
        if self.dur.is_zero() { return self.target; }
        let t = self.start.elapsed().as_secs_f32() / self.dur.as_secs_f32();
        if t >= 1.0 { self.target } else { self.from + (self.target - self.from) * self.ease.at(t) }
    }
    pub fn moving(&self) -> bool { !self.dur.is_zero() && self.start.elapsed() < self.dur }
}
