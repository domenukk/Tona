//! Spring and shimmer reverberation tank engines shared by [`super::ReverbNode`].

use alloc::{boxed::Box, vec, vec::Vec};

use super::{
    super::{
        grain_delay::{DualGrainReader, GrainGeometry, advance_grain_phase},
        shimmer::{CrossfadeTap, TAP_CROSSFADE_SECONDS, shimmer_grain_len},
    },
    fdn::{
        DEFAULT_DAMPING, DEFAULT_FEEDBACK, DEFAULT_SAMPLE_RATE, MAX_DAMPING, MAX_DECAY,
        MAX_SAFE_REVERB_INPUT, MAX_SAFE_REVERB_OUTPUT, MAX_SAFE_REVERB_TANK, MIN_DAMPING,
        MIN_DECAY, sanitize_reverb_param, sanitize_reverb_sample, sanitize_reverb_sample_rate_f32,
    },
};
use crate::fast_math::{FastMathExt, ext::MissingFloatExt};

pub const SPRING_BUFFER_SIZE: usize = if cfg!(target_os = "none") {
    8192
} else {
    192_000
};
pub const NUM_SPRINGS: usize = 3;
pub const SHIMMER_BUFFER_SIZE: usize = if cfg!(target_os = "none") {
    22050
} else {
    192_000 * 2
};

const NUM_SPRING_AP_STAGES: usize = 2;
const SPRING_AP_CAPACITY: usize = 128;
const SPRING_AP_DELAYS_44K1: [[usize; NUM_SPRING_AP_STAGES]; NUM_SPRINGS] =
    [[7, 13], [11, 19], [13, 23]];
const SPRING_AP_GAIN: f32 = -0.62;
const NORM_3: f32 = 1.224_744_9;
const DEFAULT_UNIT_HALF: f32 = 0.5;
const MIN_UNIT_PARAM: f32 = 0.0;
const MAX_UNIT_PARAM: f32 = 1.0;

/// Maximum valid reverb decay control parameter.
const MAX_SPRING_DECAY: f32 = 0.999;
/// Per-spring feedback floors at `decay = 0.0`.
const SPRING_FB_MIN: [f32; NUM_SPRINGS] = [0.055, 0.050, 0.045];
/// Per-spring feedback ceilings at `decay = 0.999` (strictly `< 1.0` for stability).
const SPRING_FB_MAX: [f32; NUM_SPRINGS] = [0.95, 0.93, 0.90];

/// Computes per-spring tank feedback gains smoothly across the full `0.0..=0.999` decay range.
#[inline]
#[must_use]
pub(super) const fn spring_feedback_amounts(decay: f32) -> [f32; NUM_SPRINGS] {
    let norm = if decay.is_finite() {
        (decay / MAX_SPRING_DECAY).clamp(0.0, 1.0)
    } else {
        0.5
    };
    [
        SPRING_FB_MIN[0] + norm * (SPRING_FB_MAX[0] - SPRING_FB_MIN[0]),
        SPRING_FB_MIN[1] + norm * (SPRING_FB_MAX[1] - SPRING_FB_MIN[1]),
        SPRING_FB_MIN[2] + norm * (SPRING_FB_MAX[2] - SPRING_FB_MIN[2]),
    ]
}

/// Longest shimmer tap delay factor (`size × sample_rate`), used for tail estimation.
pub const SHIMMER_MAX_TAP_FACTOR: f32 = 0.59;
/// Shimmer tap delays as fractions of `size × sample_rate` (early stereo pair + late stereo pair).
const SHIMMER_TAP_FACTORS: [f32; NUM_SHIMMER_TAPS] = [0.019, 0.031, 0.37, SHIMMER_MAX_TAP_FACTOR];
/// Number of diffused shimmer reverb taps.
const NUM_SHIMMER_TAPS: usize = 4;
/// Octave-layer base delay as a fraction of `size × sample_rate`.
const SHIMMER_OCTAVE_FACTOR: f32 = 0.045;
/// Pitch ratio of the shimmer layer (one octave up).
const SHIMMER_PITCH_RATIO: f32 = 2.0;
/// One-pole diffusion coefficient of each shimmer tap.
const SHIMMER_TAP_DIFFUSION: f32 = 0.5;
/// Feedback weight of the summed shimmer taps.
const SHIMMER_REVERB_FEEDBACK: f32 = 0.6;
/// Feedback weight of the octave layer.
const SHIMMER_OCTAVE_FEEDBACK: f32 = 0.4;
/// Output weight of the octave layer.
const SHIMMER_OCTAVE_OUTPUT: f32 = 0.3;

/// 3-spring dispersive reverb tank with fractional tension interpolation and
/// 2-stage Schroeder chirp allpass dispersion per spring.
#[derive(Debug, Clone)]
pub struct SpringReverb {
    pub buffers: [Vec<f32>; NUM_SPRINGS],
    pub write_cursors: [usize; NUM_SPRINGS],
    pub lp_state: [f32; NUM_SPRINGS],
    pub ap_buffers: Box<[[[f32; SPRING_AP_CAPACITY]; NUM_SPRING_AP_STAGES]; NUM_SPRINGS]>,
    pub ap_cursors: [[usize; NUM_SPRING_AP_STAGES]; NUM_SPRINGS],
}

impl Default for SpringReverb {
    fn default() -> Self {
        Self::new()
    }
}

impl SpringReverb {
    #[must_use]
    pub fn new() -> Self {
        Self {
            buffers: core::array::from_fn(|_| vec![0.0; SPRING_BUFFER_SIZE]),
            write_cursors: [0; NUM_SPRINGS],
            lp_state: [0.0; NUM_SPRINGS],
            ap_buffers: Box::new([[[0.0; SPRING_AP_CAPACITY]; NUM_SPRING_AP_STAGES]; NUM_SPRINGS]),
            ap_cursors: [[0; NUM_SPRING_AP_STAGES]; NUM_SPRINGS],
        }
    }

    #[inline]
    pub fn process(
        &mut self,
        in_l: f32,
        in_r: f32,
        tension: f32,
        damping: f32,
        decay: f32,
        sample_rate: f32,
    ) -> (f32, f32) {
        let sr = sanitize_reverb_sample_rate_f32(sample_rate);
        let sr_scale = (sr / DEFAULT_SAMPLE_RATE).clamp(0.5, 4.0);
        let tension =
            sanitize_reverb_param(tension, DEFAULT_UNIT_HALF, MIN_UNIT_PARAM, MAX_UNIT_PARAM);
        let damping = sanitize_reverb_param(damping, DEFAULT_DAMPING, MIN_DAMPING, MAX_DAMPING);
        let decay = sanitize_reverb_param(decay, DEFAULT_FEEDBACK, MIN_DECAY, MAX_DECAY);
        let clean_l = sanitize_reverb_sample(in_l, MAX_SAFE_REVERB_INPUT);
        let clean_r = sanitize_reverb_sample(in_r, MAX_SAFE_REVERB_INPUT);
        let input_mono = f32::midpoint(clean_l, clean_r);
        let base_delays = [
            0.015 + tension * 0.020,
            0.025 + tension * 0.015,
            0.037 + tension * 0.010,
        ];
        let feedback_amounts = spring_feedback_amounts(decay);
        let damp_cutoff_hz = 12_000.0 * (1.0 - 0.88 * damping.clamp(0.0, 0.999));
        let lp_coeff = (1.0
            - crate::fast_math::fast_exp(-core::f32::consts::TAU * damp_cutoff_hz / sr))
        .clamp(0.02, 0.98);
        let max_delay_f = (SPRING_BUFFER_SIZE - 2) as f32;

        for s in 0..NUM_SPRINGS {
            let delay_f = (base_delays[s] * sr).clamp(1.0, max_delay_f);
            let delay_int = MissingFloatExt::floor(delay_f) as usize;
            let frac = delay_f - (delay_int as f32);
            let wc = self.write_cursors[s];
            let idx0 = if wc >= delay_int {
                wc - delay_int
            } else {
                wc + SPRING_BUFFER_SIZE - delay_int
            };
            let idx1 = if idx0 == 0 {
                SPRING_BUFFER_SIZE - 1
            } else {
                idx0 - 1
            };
            let s0 = self.buffers[s][idx0];
            let s1 = self.buffers[s][idx1];
            let dispersed = self.disperse_spring(s, s0 + frac * (s1 - s0), sr_scale);

            let lp = self.lp_state[s] + lp_coeff * (dispersed - self.lp_state[s]);
            let filtered = sanitize_reverb_sample(lp, MAX_SAFE_REVERB_TANK);
            self.lp_state[s] = filtered;
            let next_buf = input_mono + filtered * feedback_amounts[s];
            self.buffers[s][wc] = sanitize_reverb_sample(next_buf, MAX_SAFE_REVERB_TANK);
            let next_cursor = wc + 1;
            self.write_cursors[s] = if next_cursor >= SPRING_BUFFER_SIZE {
                0
            } else {
                next_cursor
            };
        }

        let wet_l =
            (self.lp_state[0] + core::f32::consts::FRAC_1_SQRT_2 * self.lp_state[1]) / NORM_3;
        let wet_r =
            (self.lp_state[2] + core::f32::consts::FRAC_1_SQRT_2 * self.lp_state[1]) / NORM_3;
        (
            sanitize_reverb_sample(wet_l, MAX_SAFE_REVERB_OUTPUT),
            sanitize_reverb_sample(wet_r, MAX_SAFE_REVERB_OUTPUT),
        )
    }

    #[inline(always)]
    fn disperse_spring(&mut self, s: usize, mut dispersed: f32, sr_scale: f32) -> f32 {
        for (st, &ap_delay_44k1) in SPRING_AP_DELAYS_44K1[s]
            .iter()
            .enumerate()
            .take(NUM_SPRING_AP_STAGES)
        {
            let ap_len = ((ap_delay_44k1 as f32 * sr_scale).fast_round() as usize)
                .clamp(2, SPRING_AP_CAPACITY - 1);
            let ac = self.ap_cursors[s][st];
            let read_ap = if ac >= ap_len {
                ac - ap_len
            } else {
                ac + SPRING_AP_CAPACITY - ap_len
            };
            let buf_out = self.ap_buffers[s][st][read_ap];
            let v = dispersed - SPRING_AP_GAIN * buf_out;
            let y = buf_out + SPRING_AP_GAIN * v;
            self.ap_buffers[s][st][ac] = sanitize_reverb_sample(v, MAX_SAFE_REVERB_TANK);
            let next_ac = ac + 1;
            self.ap_cursors[s][st] = if next_ac >= SPRING_AP_CAPACITY {
                0
            } else {
                next_ac
            };
            dispersed = y;
        }
        dispersed
    }

    pub fn reset(&mut self) {
        for buf in &mut self.buffers {
            buf.fill(0.0);
        }
        self.write_cursors = [0; NUM_SPRINGS];
        self.lp_state = [0.0; NUM_SPRINGS];
        for spring_aps in &mut *self.ap_buffers {
            for stage in spring_aps {
                stage.fill(0.0);
            }
        }
        self.ap_cursors = [[0; NUM_SPRING_AP_STAGES]; NUM_SPRINGS];
    }
}

/// Octave-shifting shimmer reverb processor.
///
/// Shares the dual-grain octave kernel ([`DualGrainReader`]) and crossfading taps
/// ([`CrossfadeTap`]) with `ShimmerNode`, so the octave heads always read behind the
/// write head and size changes never jump a read pointer.
#[derive(Debug, Clone)]
pub struct ShimmerReverb {
    pub buffer: Vec<f32>,
    pub write_cursor: usize,
    /// Normalised grain phase of the octave layer (`[0, 1)`).
    pub phase: f32,
    pub diffusion: [f32; NUM_SHIMMER_TAPS],
    taps: [CrossfadeTap; NUM_SHIMMER_TAPS],
    grains: DualGrainReader,
}

impl Default for ShimmerReverb {
    fn default() -> Self {
        Self::new()
    }
}

impl ShimmerReverb {
    #[must_use]
    pub fn new() -> Self {
        Self {
            buffer: vec![0.0; SHIMMER_BUFFER_SIZE],
            write_cursor: 0,
            phase: 0.0,
            diffusion: [0.0; NUM_SHIMMER_TAPS],
            taps: [CrossfadeTap::new(); NUM_SHIMMER_TAPS],
            grains: DualGrainReader::new(),
        }
    }

    /// Linear-interpolated read `delay` samples behind the write head.
    #[inline]
    fn read_behind(buffer: &[f32], write_cursor: usize, delay: f32) -> f32 {
        let buf_len = buffer.len();
        let pos = crate::dsp::rem_euclid_f32(write_cursor as f32 - delay, buf_len as f32);
        let floor = pos.fast_floor();
        let idx_a = floor as usize % buf_len;
        let idx_b = (idx_a + 1) % buf_len;
        buffer[idx_a] + (pos - floor) * (buffer[idx_b] - buffer[idx_a])
    }

    #[inline]
    pub fn process(
        &mut self,
        in_l: f32,
        in_r: f32,
        size: f32,
        shimmer_amt: f32,
        sample_rate: f32,
    ) -> (f32, f32) {
        let sr = sanitize_reverb_sample_rate_f32(sample_rate);
        let size = sanitize_reverb_param(size, DEFAULT_FEEDBACK, MIN_DECAY, MAX_DECAY);
        let shimmer_amt = sanitize_reverb_param(
            shimmer_amt,
            DEFAULT_UNIT_HALF,
            MIN_UNIT_PARAM,
            MAX_UNIT_PARAM,
        );
        let buf_len = self.buffer.len();
        let clean_l = sanitize_reverb_sample(in_l, MAX_SAFE_REVERB_INPUT);
        let clean_r = sanitize_reverb_sample(in_r, MAX_SAFE_REVERB_INPUT);
        let input_mono = f32::midpoint(clean_l, clean_r);
        let max_delay = (buf_len - 1) as f32;
        let fade_step = 1.0 / (TAP_CROSSFADE_SECONDS * sr).max(1.0);
        let buffer = &self.buffer;
        let write_cursor = self.write_cursor;
        let mut reverb_sum = 0.0_f32;
        for (tap_i, &factor) in SHIMMER_TAP_FACTORS.iter().enumerate() {
            let target = (size * factor * sr).clamp(1.0, max_delay);
            let tapped = self.taps[tap_i].read(target, fade_step, |delay| {
                Self::read_behind(buffer, write_cursor, delay)
            });
            let diff_val = self.diffusion[tap_i] * SHIMMER_TAP_DIFFUSION
                + tapped * (1.0 - SHIMMER_TAP_DIFFUSION);
            let diff_val = sanitize_reverb_sample(diff_val, MAX_SAFE_REVERB_TANK);
            self.diffusion[tap_i] = diff_val;
            reverb_sum += diff_val / NUM_SHIMMER_TAPS as f32;
        }

        let grain_len = shimmer_grain_len(sr, buf_len);
        let octave = GrainGeometry {
            base_delay_samples: (size * SHIMMER_OCTAVE_FACTOR * sr).clamp(1.0, max_delay),
            pitch_ratio: SHIMMER_PITCH_RATIO,
            grain_len_samples: grain_len,
        };
        let shifted_sample = self.grains.read(buffer, write_cursor, self.phase, octave);

        let feedback = reverb_sum * SHIMMER_REVERB_FEEDBACK
            + shifted_sample * shimmer_amt * SHIMMER_OCTAVE_FEEDBACK;
        let next_buf = input_mono + feedback * size;
        self.buffer[self.write_cursor] = sanitize_reverb_sample(next_buf, MAX_SAFE_REVERB_TANK);

        let rev_l = self.diffusion[0] * 0.4 + self.diffusion[1] * 0.1 + self.diffusion[2] * 0.4
            - self.diffusion[3] * 0.1;
        let rev_r = self.diffusion[0] * 0.1 + self.diffusion[1] * 0.4 - self.diffusion[2] * 0.1
            + self.diffusion[3] * 0.4;
        let shimmer_wet = shifted_sample * shimmer_amt * SHIMMER_OCTAVE_OUTPUT;
        self.phase = advance_grain_phase(self.phase, grain_len);
        self.write_cursor = (self.write_cursor + 1) % buf_len;
        (
            sanitize_reverb_sample(rev_l + shimmer_wet, MAX_SAFE_REVERB_OUTPUT),
            sanitize_reverb_sample(rev_r + shimmer_wet, MAX_SAFE_REVERB_OUTPUT),
        )
    }

    pub fn reset(&mut self) {
        self.buffer.fill(0.0);
        self.write_cursor = 0;
        self.phase = 0.0;
        self.diffusion = [0.0; NUM_SHIMMER_TAPS];
        for tap in &mut self.taps {
            tap.reset();
        }
        self.grains.reset();
    }
}
