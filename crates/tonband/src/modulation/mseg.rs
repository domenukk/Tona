//! Multi-Segment Envelope Generator (MSEG) & Curve Modulator.
//!
//! Provides customizable multi-breakpoint curve envelopes with per-segment
//! Bezier tension, looping, sustain points, and DAW tempo sync.

use alloc::{vec, vec::Vec};
use core::fmt::Debug;

use serde::{Deserialize, Serialize};

use crate::fast_math::FastMathExt;

/// Breakpoint within a Multi-Segment Envelope.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct MsegPoint {
    /// Normalized time position in `[0.0, 1.0]`.
    pub time: f32,
    /// Target value at this breakpoint in `[-1.0, 1.0]`.
    pub value: f32,
    /// Curve curvature / tension in `[-1.0, 1.0]` (0.0 = linear, >0.0 = exponential, <0.0 = logarithmic).
    pub tension: f32,
}

/// Loop and sustain behavior for the MSEG modulator.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum MsegLoopMode {
    /// Plays through once from start to end and holds final value.
    #[default]
    OneShot,
    /// Loops continuously from start to end.
    ForwardLoop,
    /// Bounces back and forth between start and end.
    PingPongLoop,
    /// Holds at a designated sustain point until note-off.
    SustainHold { sustain_index: u8 },
}

/// Multi-Segment Envelope Generator modulator.
#[derive(Debug, Clone)]
pub struct CurveEnvelopeModulator {
    pub points: Vec<MsegPoint>,
    pub loop_mode: MsegLoopMode,
    pub duration_seconds: f32,
    pub is_synced: bool,
    pub sync_beats: f64,
    pub phase: f32, // [0.0, 1.0]
    pub is_forward: bool,
    pub is_active: bool,
}

impl Default for CurveEnvelopeModulator {
    fn default() -> Self {
        Self {
            points: vec![
                MsegPoint {
                    time: 0.0,
                    value: 0.0,
                    tension: 0.0,
                },
                MsegPoint {
                    time: 0.25,
                    value: 1.0,
                    tension: 0.5,
                },
                MsegPoint {
                    time: 0.75,
                    value: 0.5,
                    tension: -0.3,
                },
                MsegPoint {
                    time: 1.0,
                    value: 0.0,
                    tension: 0.0,
                },
            ],
            loop_mode: MsegLoopMode::OneShot,
            duration_seconds: 1.0,
            is_synced: false,
            sync_beats: 4.0,
            phase: 0.0,
            is_forward: true,
            is_active: false,
        }
    }
}

impl CurveEnvelopeModulator {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates an inactive MSEG modulator with zero heap allocation (`points: Vec::new()`).
    #[must_use]
    pub const fn new_unallocated() -> Self {
        Self {
            points: Vec::new(),
            loop_mode: MsegLoopMode::OneShot,
            duration_seconds: 1.0,
            is_synced: false,
            sync_beats: 4.0,
            phase: 0.0,
            is_forward: true,
            is_active: false,
        }
    }

    /// Triggers the envelope from phase 0.0.
    pub const fn trigger(&mut self) {
        self.phase = 0.0;
        self.is_forward = true;
        self.is_active = true;
    }

    /// Advances the MSEG by one audio sample and returns the interpolated output value.
    pub fn advance_sample(&mut self, sample_rate: f32, bpm: f64) -> f32 {
        self.advance_sample_f32(sample_rate, crate::fast_math::f64_to_f32_soft_free(bpm))
    }

    /// Pure-`f32` sample advance (`0` soft-float calls on Cortex-M33).
    pub fn advance_sample_f32(&mut self, sample_rate: f32, bpm: f32) -> f32 {
        const SECONDS_PER_MINUTE_F32: f32 = 60.0;
        if !self.is_active || self.points.len() < 2 {
            return self.points.first().map_or(0.0, |p| p.value);
        }

        let dur_sec = if self.is_synced {
            let sync_beats = crate::fast_math::f64_to_f32_soft_free(self.sync_beats);
            (sync_beats * SECONDS_PER_MINUTE_F32 / bpm).max(0.001)
        } else {
            self.duration_seconds.max(0.001)
        };

        let phase_step = (1.0 / (dur_sec * sample_rate)).max(0.0);

        if self.is_forward {
            self.phase += phase_step;
            if self.phase >= 1.0 {
                match self.loop_mode {
                    MsegLoopMode::OneShot => {
                        self.phase = 1.0;
                        self.is_active = false;
                    }
                    MsegLoopMode::ForwardLoop => {
                        self.phase %= 1.0;
                    }
                    MsegLoopMode::PingPongLoop => {
                        self.phase = 1.0;
                        self.is_forward = false;
                    }
                    MsegLoopMode::SustainHold { .. } => {
                        self.phase = 1.0;
                    }
                }
            }
        } else {
            self.phase -= phase_step;
            if self.phase <= 0.0 {
                self.phase = 0.0;
                self.is_forward = true;
            }
        }

        self.evaluate_at_phase(self.phase)
    }

    /// Evaluates the piecewise curved envelope at normalized phase `t in [0.0, 1.0]`.
    #[must_use]
    pub fn evaluate_at_phase(&self, t: f32) -> f32 {
        let clamped_t = t.clamp(0.0, 1.0);
        if self.points.is_empty() {
            return 0.0;
        }
        if self.points.len() == 1 || clamped_t <= self.points[0].time {
            return self.points[0].value;
        }
        if clamped_t >= self.points[self.points.len() - 1].time {
            return self.points[self.points.len() - 1].value;
        }

        // Find surrounding points [p0, p1]
        for i in 0..self.points.len() - 1 {
            let p0 = &self.points[i];
            let p1 = &self.points[i + 1];

            if clamped_t >= p0.time && clamped_t <= p1.time {
                let dt = (p1.time - p0.time).max(1e-6);
                let local_t = (clamped_t - p0.time) / dt;

                // Apply tension curve warping
                let shaped_t = if p0.tension.abs() < 1e-4 {
                    local_t
                } else if p0.tension > 0.0 {
                    // Exponential ease-in
                    let k = 1.0 + p0.tension * 4.0;
                    local_t.fast_powf(k)
                } else {
                    // Logarithmic ease-out
                    let k = 1.0 - p0.tension * 4.0;
                    1.0 - (1.0 - local_t).fast_powf(k)
                };

                return p0.value + (p1.value - p0.value) * shaped_t;
            }
        }

        self.points[self.points.len() - 1].value
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_mseg_linear_and_tension_interpolation() {
        let mut mseg = CurveEnvelopeModulator::new();
        mseg.points = vec![
            MsegPoint {
                time: 0.0,
                value: 0.0,
                tension: 0.0,
            },
            MsegPoint {
                time: 1.0,
                value: 1.0,
                tension: 0.0,
            },
        ];

        // Linear midpoint at 0.5 should be 0.5
        assert!((mseg.evaluate_at_phase(0.5) - 0.5).abs() < 1e-4);

        // Exponential tension should pull midpoint down
        mseg.points[0].tension = 0.5;
        let exp_mid = mseg.evaluate_at_phase(0.5);
        assert!(exp_mid < 0.5);

        // Logarithmic tension should push midpoint up
        mseg.points[0].tension = -0.5;
        let log_mid = mseg.evaluate_at_phase(0.5);
        assert!(log_mid > 0.5);
    }
}
