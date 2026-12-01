//! Session clip play modes and the clip-local playhead (sampler UX §10.2).
//!
//! The playhead is a pure function of the elapsed clip time, so it is
//! sample-accurate, allocation-free and `no_std`-friendly for the audio thread.

use serde::{Deserialize, Serialize};

/// A Ping-Pong cycle is the loop played forward, then backward.
const PING_PONG_LEGS_I64: i64 = 2;

/// How a session clip plays its loop region.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[repr(u8)]
pub enum ClipPlayMode {
    /// Plays the loop region once, then the clip stops.
    OneShot = 0,
    /// Repeats the loop region forward.
    #[default]
    Loop = 1,
    /// Plays the loop region forward, then backward, and repeats.
    PingPong = 2,
}

/// Which way the clip playhead moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipPlayDirection {
    Forward,
    Reverse,
}

/// Clip-local playhead state.
#[derive(Debug, Clone, Copy)]
pub enum ClipPosition {
    /// `offset_beats` is measured from the loop start (`0..=loop length`).
    Playing {
        offset_beats: f64,
        direction: ClipPlayDirection,
    },
    /// A One-Shot clip has played its loop region once.
    Finished,
}

impl PartialEq for ClipPosition {
    fn eq(&self, other: &Self) -> bool {
        match (*self, *other) {
            (Self::Finished, Self::Finished) => true,
            (
                Self::Playing {
                    offset_beats: a,
                    direction: da,
                },
                Self::Playing {
                    offset_beats: b,
                    direction: db,
                },
            ) => da == db && crate::fast_math::f64_eq_soft_free(a, b),
            _ => false,
        }
    }
}

impl ClipPlayMode {
    /// All modes in `play_mode` parameter order. Values 0 and 1 keep the
    /// meaning of the former boolean `looping` parameter (off / on).
    pub const ALL: [Self; 3] = [Self::OneShot, Self::Loop, Self::PingPong];

    /// The `play_mode` parameter value of this mode.
    #[must_use]
    pub const fn index(self) -> u8 {
        self as u8
    }

    /// The mode for a `play_mode` parameter value; `None` if it names no mode.
    #[must_use]
    pub fn from_param(value: f32) -> Option<Self> {
        if !value.is_finite() || value < 0.0 {
            return None;
        }
        Self::ALL.get(libm::roundf(value) as usize).copied()
    }

    /// Cycle length in Q31.32 beats (`None` for One-Shot; `0` soft-float).
    #[must_use]
    pub const fn cycle_beats_q32(self, loop_len_q32: i64) -> Option<i64> {
        match self {
            Self::OneShot => None,
            Self::Loop => Some(loop_len_q32),
            Self::PingPong => Some(loop_len_q32.saturating_mul(PING_PONG_LEGS_I64)),
        }
    }

    /// Beats after which the playhead repeats; `None` for One-Shot.
    #[must_use]
    pub const fn cycle_beats(self, loop_len_beats: f64) -> Option<f64> {
        match self {
            Self::OneShot => None,
            Self::Loop => Some(loop_len_beats),
            Self::PingPong => {
                let len_q32 = crate::fast_math::f64_to_i64_q32_32_soft_free(loop_len_beats);
                Some(crate::fast_math::i64_q32_32_to_f64_soft_free(
                    len_q32.saturating_mul(PING_PONG_LEGS_I64),
                ))
            }
        }
    }

    /// Returns `true` when a One-Shot clip has completed its loop region (`0` soft-float).
    #[inline]
    #[must_use]
    pub const fn is_finished_q32(self, elapsed_q32: i64, loop_len_q32: i64) -> bool {
        matches!(self, Self::OneShot) && loop_len_q32 > 0 && elapsed_q32 >= loop_len_q32
    }

    /// Computes clip-local playhead from signed Q31.32 elapsed and loop lengths (`0` soft-float).
    #[must_use]
    pub fn position_q32(self, elapsed_q32: i64, loop_len_q32: i64) -> ClipPosition {
        let elapsed = elapsed_q32.max(0);
        let forward = |offset_q32: i64| ClipPosition::Playing {
            offset_beats: crate::fast_math::i64_q32_32_to_f64_soft_free(offset_q32),
            direction: ClipPlayDirection::Forward,
        };
        if loop_len_q32 <= 0 {
            return forward(0);
        }
        match self {
            Self::OneShot if elapsed < loop_len_q32 => forward(elapsed),
            Self::OneShot => ClipPosition::Finished,
            Self::Loop => forward(elapsed % loop_len_q32),
            Self::PingPong => {
                let cycle_q32 = loop_len_q32.saturating_mul(PING_PONG_LEGS_I64);
                let phase = elapsed % cycle_q32;
                if phase < loop_len_q32 {
                    forward(phase)
                } else {
                    ClipPosition::Playing {
                        offset_beats: crate::fast_math::i64_q32_32_to_f64_soft_free(
                            cycle_q32 - phase,
                        ),
                        direction: ClipPlayDirection::Reverse,
                    }
                }
            }
        }
    }

    /// The playhead after `elapsed_beats` of playback over a loop region
    /// `loop_len_beats` long. Ping-Pong turns around exactly at the loop end
    /// (offset = length, reverse) and at the loop start (offset 0, forward).
    #[must_use]
    pub fn position(self, elapsed_beats: f64, loop_len_beats: f64) -> ClipPosition {
        self.position_q32(
            crate::fast_math::f64_to_i64_q32_32_soft_free(elapsed_beats),
            crate::fast_math::f64_to_i64_q32_32_soft_free(loop_len_beats),
        )
    }
}
