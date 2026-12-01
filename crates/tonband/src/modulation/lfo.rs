//! Dynamic Low Frequency Oscillator (LFO) Modulation Generator.
//!
//! Provides syncable, poly-waveform modulation with DAW metric subdivision sync,
//! free-running Hz modes, and phase re-triggering.

use core::fmt::Debug;

use serde::{Deserialize, Serialize};

use crate::fast_math::trig::fast_sin;

/// LFO periodic waveform shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum LfoWaveform {
    /// Pure sinusoidal modulation.
    #[default]
    Sine,
    /// Linear ramp triangle.
    Triangle,
    /// Ascending sawtooth.
    SawUp,
    /// Descending sawtooth.
    SawDown,
    /// Bipolar square wave.
    Square,
    /// Stepped random sample and hold.
    SampleAndHold,
}

/// DAW musical beat sync subdivisions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SyncSubdivision {
    ThirtySecond = 0,
    Sixteenth = 1,
    Eighth = 2,
    Quarter = 3,
    Half = 4,
    OneBar = 5,
    TwoBars = 6,
    FourBars = 7,
    EightBars = 8,
}

/// Default time-signature numerator (`4/4`).
const DEFAULT_TIME_SIG_NUMERATOR: u16 = 4;
/// Default time-signature denominator (`4/4`).
const DEFAULT_TIME_SIG_DENOMINATOR: u16 = 4;
/// Quarter notes per whole note used to convert denominator to beat units.
const QUARTER_NOTES_PER_WHOLE_F64: f64 = 4.0;
/// Quarter notes per whole note in `f32` (`0` soft-float).
const QUARTER_NOTES_PER_WHOLE_F32: f32 = 4.0;

impl SyncSubdivision {
    /// Converts subdivision to length in quarter-note beats using a `4/4` time signature.
    #[must_use]
    pub const fn to_beats(self) -> f64 {
        self.to_beats_with_time_sig(DEFAULT_TIME_SIG_NUMERATOR, DEFAULT_TIME_SIG_DENOMINATOR)
    }

    /// Converts subdivision to length in quarter-note beats respecting `numerator/denominator`.
    ///
    /// Bar-based subdivisions (`OneBar`..`EightBars`) scale by `numerator * 4.0 / denominator`
    /// so `OneBar` equals `3.0` beats in `3/4`, `5.0` beats in `5/4`, and `3.5` beats in `7/8`.
    #[must_use]
    pub const fn to_beats_with_time_sig(self, numerator: u16, denominator: u16) -> f64 {
        let num = if numerator == 0 {
            DEFAULT_TIME_SIG_NUMERATOR
        } else {
            numerator
        } as f64;
        let den = if denominator == 0 {
            DEFAULT_TIME_SIG_DENOMINATOR
        } else {
            denominator
        } as f64;
        let bar_beats = num * QUARTER_NOTES_PER_WHOLE_F64 / den;
        match self {
            Self::ThirtySecond => 0.125,
            Self::Sixteenth => 0.25,
            Self::Eighth => 0.5,
            Self::Quarter => 1.0,
            Self::Half => 2.0,
            Self::OneBar => bar_beats,
            Self::TwoBars => bar_beats * 2.0,
            Self::FourBars => bar_beats * 4.0,
            Self::EightBars => bar_beats * 8.0,
        }
    }

    /// Converts subdivision to length in quarter-note beats as `f32` (`0` soft-float).
    #[must_use]
    pub const fn to_beats_f32(self) -> f32 {
        self.to_beats_f32_with_time_sig(DEFAULT_TIME_SIG_NUMERATOR, DEFAULT_TIME_SIG_DENOMINATOR)
    }

    /// Converts subdivision to length in quarter-note beats as `f32` respecting `numerator/denominator`.
    #[must_use]
    pub const fn to_beats_f32_with_time_sig(self, numerator: u16, denominator: u16) -> f32 {
        let num = if numerator == 0 {
            DEFAULT_TIME_SIG_NUMERATOR
        } else {
            numerator
        } as f32;
        let den = if denominator == 0 {
            DEFAULT_TIME_SIG_DENOMINATOR
        } else {
            denominator
        } as f32;
        let bar_beats = num * QUARTER_NOTES_PER_WHOLE_F32 / den;
        match self {
            Self::ThirtySecond => 0.125,
            Self::Sixteenth => 0.25,
            Self::Eighth => 0.5,
            Self::Quarter => 1.0,
            Self::Half => 2.0,
            Self::OneBar => bar_beats,
            Self::TwoBars => bar_beats * 2.0,
            Self::FourBars => bar_beats * 4.0,
            Self::EightBars => bar_beats * 8.0,
        }
    }
}

/// Low Frequency Oscillator state and generator.
#[derive(Debug, Clone)]
pub struct LfoModulator {
    pub waveform: LfoWaveform,
    pub is_synced: bool,
    pub sync_rate: SyncSubdivision,
    pub free_frequency_hz: f32,
    pub phase: f32, // [0.0, 1.0)
    pub current_output: f32,
    sample_and_hold_val: f32,
    rng_state: u64,
}

impl Default for LfoModulator {
    fn default() -> Self {
        Self {
            waveform: LfoWaveform::Sine,
            is_synced: true,
            sync_rate: SyncSubdivision::Quarter,
            free_frequency_hz: 2.0,
            phase: 0.0,
            current_output: 0.0,
            sample_and_hold_val: 0.0,
            rng_state: 0x9E37_79B9_7F4A_7C15,
        }
    }
}

impl LfoModulator {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Resets LFO phase to 0.0 on note-on trigger.
    pub fn retrigger(&mut self) {
        self.phase = 0.0;
        self.sample_and_hold_val = self.next_random();
    }

    /// Advances the LFO phase by one audio sample and returns the current output in `[-1.0, 1.0]`.
    pub fn advance_sample(&mut self, sample_rate: f32, bpm: f64) -> f32 {
        self.advance_sample_f32(sample_rate, crate::fast_math::f64_to_f32_soft_free(bpm))
    }

    /// Pure-`f32` sample advance (`0` soft-float calls on Cortex-M33) assuming `4/4`.
    pub fn advance_sample_f32(&mut self, sample_rate: f32, bpm: f32) -> f32 {
        self.advance_sample_f32_with_time_sig(
            sample_rate,
            bpm,
            DEFAULT_TIME_SIG_NUMERATOR,
            DEFAULT_TIME_SIG_DENOMINATOR,
        )
    }

    /// Pure-`f32` sample advance respecting the active `numerator/denominator` time signature.
    pub fn advance_sample_f32_with_time_sig(
        &mut self,
        sample_rate: f32,
        bpm: f32,
        numerator: u16,
        denominator: u16,
    ) -> f32 {
        const SECONDS_PER_MINUTE_F32: f32 = 60.0;
        let freq = if self.is_synced {
            let beats_per_cycle = self
                .sync_rate
                .to_beats_f32_with_time_sig(numerator, denominator);
            (bpm / SECONDS_PER_MINUTE_F32) / beats_per_cycle
        } else {
            self.free_frequency_hz
        };

        let phase_inc = (freq / sample_rate).max(0.0);
        let prev_phase = self.phase;
        self.phase = (self.phase + phase_inc) % 1.0;

        if self.phase < prev_phase {
            self.sample_and_hold_val = self.next_random();
        }

        self.current_output = match self.waveform {
            LfoWaveform::Sine => fast_sin(self.phase * core::f32::consts::TAU),
            LfoWaveform::Triangle => {
                if self.phase < 0.5 {
                    4.0 * self.phase - 1.0
                } else {
                    3.0 - 4.0 * self.phase
                }
            }
            LfoWaveform::SawUp => 2.0 * self.phase - 1.0,
            LfoWaveform::SawDown => 1.0 - 2.0 * self.phase,
            LfoWaveform::Square => {
                if self.phase < 0.5 {
                    1.0
                } else {
                    -1.0
                }
            }
            LfoWaveform::SampleAndHold => self.sample_and_hold_val,
        };

        self.current_output
    }

    fn next_random(&mut self) -> f32 {
        self.rng_state ^= self.rng_state << 13;
        self.rng_state ^= self.rng_state >> 7;
        self.rng_state ^= self.rng_state << 17;
        let normalized = (self.rng_state & 0xFFFF_FFFF) as f32 / 4_294_967_295.0;
        normalized * 2.0 - 1.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_lfo_sine_waveform_generation() {
        let mut lfo = LfoModulator::new();
        lfo.is_synced = false;
        lfo.free_frequency_hz = 100.0;
        lfo.waveform = LfoWaveform::Sine;
        lfo.retrigger();

        let sample_rate = 1000.0;
        let mut min_val = 1.0f32;
        let mut max_val = -1.0f32;

        for _ in 0..10 {
            let val = lfo.advance_sample(sample_rate, 120.0);
            min_val = min_val.min(val);
            max_val = max_val.max(val);
        }

        assert!(min_val >= -1.0);
        assert!(max_val <= 1.0);
    }
}
