//! Frame timing for the 50,000-row register scroll (gate check 1).
//!
//! The app scrolls the register itself, one step per frame, and records the interval between
//! consecutive frames as GPUI presents them. Two phases: a steady fling (what a person does with
//! a touchpad), then jumps to random rows across the whole register (deep offsets, cold rows).

use serde::Serialize;
use std::time::{Duration, Instant};

pub const FLING_FRAMES: usize = 1200;
/// Pixels per frame in the fling: 40 px at 60 Hz is 2,400 px/s, a brisk touchpad scroll.
pub const FLING_STEP_PX: f32 = 40.0;
pub const JUMP_FRAMES: usize = 300;
/// Frames ignored at the start of each phase (first-use shader and glyph work).
const WARMUP: usize = 10;

#[derive(Debug, Default)]
pub struct Recorder {
    last: Option<Instant>,
    pub fling: Vec<Duration>,
    pub jumps: Vec<Duration>,
    pub frame: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Fling,
    Jumps,
    Done,
}

impl Recorder {
    pub fn phase(&self) -> Phase {
        if self.frame < FLING_FRAMES {
            Phase::Fling
        } else if self.frame < FLING_FRAMES + JUMP_FRAMES {
            Phase::Jumps
        } else {
            Phase::Done
        }
    }

    /// Call once per presented frame.
    pub fn tick(&mut self, now: Instant) {
        if let Some(prev) = self.last {
            let dt = now - prev;
            match self.phase() {
                Phase::Fling if self.frame > WARMUP => self.fling.push(dt),
                Phase::Jumps if self.frame > FLING_FRAMES + WARMUP => self.jumps.push(dt),
                _ => {}
            }
        }
        self.last = Some(now);
        self.frame += 1;
    }
}

#[derive(Debug, Serialize, PartialEq)]
pub struct Stats {
    pub frames: usize,
    pub mean_ms: f64,
    pub p50_ms: f64,
    pub p95_ms: f64,
    pub p99_ms: f64,
    pub max_ms: f64,
    /// Frames longer than 1.5 refresh intervals at 60 Hz (25 ms): a visible hitch.
    pub over_25ms: usize,
    pub fps: f64,
}

pub fn stats(samples: &[Duration]) -> Stats {
    let mut ms: Vec<f64> = samples.iter().map(|d| d.as_secs_f64() * 1000.0).collect();
    ms.sort_by(f64::total_cmp);
    let pct = |p: f64| -> f64 {
        if ms.is_empty() {
            return 0.0;
        }
        let i = ((p / 100.0) * (ms.len() - 1) as f64).round() as usize;
        ms[i.min(ms.len() - 1)]
    };
    let total: f64 = ms.iter().sum();
    let mean = if ms.is_empty() {
        0.0
    } else {
        total / ms.len() as f64
    };
    Stats {
        frames: ms.len(),
        mean_ms: round2(mean),
        p50_ms: round2(pct(50.0)),
        p95_ms: round2(pct(95.0)),
        p99_ms: round2(pct(99.0)),
        max_ms: round2(ms.last().copied().unwrap_or(0.0)),
        over_25ms: ms.iter().filter(|&&m| m > 25.0).count(),
        fps: if mean > 0.0 {
            round2(1000.0 / mean)
        } else {
            0.0
        },
    }
}

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}
