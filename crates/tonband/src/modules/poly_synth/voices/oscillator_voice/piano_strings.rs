//! Struck stiff-string piano voice shared by the scalar and SIMD waveform generators.
//!
//! Fitted to the University of Iowa MIS Steinway recordings (C1 to C6 at pp, mf and ff):
//! - partials follow the stiff-string stretch `n sqrt((1 + B n^2) / (1 + B))`, `B = 0.00031`,
//!   rounded onto the dyadic ratio grid so a held note never clicks at the phase wrap;
//! - the hammer strikes 1/8.43 of the speaking length, which notches the partials near H8-H9;
//! - the felt hammer is a third-order low-pass whose corner climbs five octaves per unit of
//!   hardness (`timbre`, which follows velocity) and sinks toward the treble;
//! - the soundboard radiates bass fundamentals weakly (fourth-order high-pass at 194 Hz), so low
//!   notes speak through their upper partials;
//! - every partial decays exponentially, longest in the bass (T60 about 14 s at C2, 8 s at C4,
//!   4 s at C6) and slightly faster for upper partials;
//! - a second unison string sits a fraction of a cent sharp on the lowest partials (slow beats);
//! - a short felt-on-string knock marks the strike.

#[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
use wide::f32x8;

use super::{DYADIC_RATIO_STEPS, dyadic_ratio};
use crate::fast_math::FastMathExt;

/// Partials synthesized per string.
const PIANO_PARTIALS: usize = 20;

/// Stretched partial ratios (inharmonicity `B = 0.00031`) on the dyadic grid.
const PIANO_RATIOS: [f32; PIANO_PARTIALS] = [
    dyadic_ratio(1.0),
    dyadic_ratio(2.000_929),
    dyadic_ratio(3.003_717),
    dyadic_ratio(4.009_286),
    dyadic_ratio(5.018_56),
    dyadic_ratio(6.032_452),
    dyadic_ratio(7.051_872),
    dyadic_ratio(8.077_718),
    dyadic_ratio(9.110_882),
    dyadic_ratio(10.152_244),
    dyadic_ratio(11.202_67),
    dyadic_ratio(12.263_015),
    dyadic_ratio(13.334_121),
    dyadic_ratio(14.416_814),
    dyadic_ratio(15.511_904),
    dyadic_ratio(16.620_184),
    dyadic_ratio(17.742_433),
    dyadic_ratio(18.879_41),
    dyadic_ratio(20.031_853),
    dyadic_ratio(21.200_487),
];

/// String excitation per partial: the strike-point comb `0.39 + 0.61 |sin(pi n / 8.43)|` times
/// the struck-string tilt `n^-1.44`.
const PIANO_STRING_WEIGHTS: [f32; PIANO_PARTIALS] = [
    0.612_10, 0.296_22, 0.192_93, 0.135_58, 0.095_96, 0.065_91, 0.042_47, 0.024_40, 0.021_91,
    0.026_39, 0.028_14, 0.027_43, 0.024_75, 0.020_66, 0.015_79, 0.010_74, 0.007_13, 0.009_99,
    0.011_91, 0.012_74,
];

/// Relative decay rate per partial (`n^0.15`): upper partials fade slightly faster.
const PIANO_DECAY_PARTIAL_SCALES: [f32; PIANO_PARTIALS] = [
    1.0, 1.1096, 1.1791, 1.2311, 1.2731, 1.3083, 1.3390, 1.3660, 1.3904, 1.4125, 1.4329, 1.4517,
    1.4692, 1.4857, 1.5011, 1.5157, 1.5296, 1.5427, 1.5553, 1.5673,
];

/// Partials doubled by the second unison string.
const PIANO_UNISON_PARTIALS: usize = 6;

/// Second-string ratios: partial `n` sits one dyadic step per partial number (`n / 2048`, 0.85
/// cent) above the first string, so it beats at `n f0 / 2048` Hz (0.13 Hz per partial at middle C,
/// 0.5 Hz at C6) and stays on the dyadic grid.
const PIANO_UNISON_RATIOS: [f32; PIANO_UNISON_PARTIALS] = {
    let mut ratios = [0.0; PIANO_UNISON_PARTIALS];
    let mut index = 0;
    while index < PIANO_UNISON_PARTIALS {
        let partial_number = (index + 1) as f32;
        ratios[index] = dyadic_ratio(PIANO_RATIOS[index] + partial_number / DYADIC_RATIO_STEPS);
        index += 1;
    }
    ratios
};

/// Share of the second unison string on the doubled partials (beats dip by about 6 dB).
const PIANO_UNISON_MIX: f32 = 0.25;

/// Reference pitch (middle C) of the pitch-dependent hammer and decay laws, in Hz.
const PIANO_REFERENCE_HZ: f32 = 261.63;

/// Felt-hammer low-pass corner at middle C and mezzo-forte hardness, in Hz.
const PIANO_HAMMER_CORNER_HZ: f32 = 1_044.0;

/// Exponent of the hammer corner over pitch: treble strikes are darker relative to their pitch.
const PIANO_HAMMER_PITCH_EXPONENT: f32 = -0.62;

/// Octaves the hammer corner climbs per unit of hardness.
const PIANO_HAMMER_OCTAVES_PER_HARDNESS: f32 = 5.06;

/// Hardness at which the hammer corner sits at its reference value (a mezzo-forte strike).
const PIANO_HAMMER_REFERENCE_HARDNESS: f32 = 0.27;

/// Partials above this multiple of the hammer corner are over 70 dB down and are skipped.
const PIANO_HAMMER_AUDIBLE_SPAN: f32 = 16.0;

/// Soundboard radiation high-pass corner (fourth order), in Hz.
const PIANO_SOUNDBOARD_CORNER_HZ: f32 = 194.0;

/// Amplitude decay rate of the fundamental at middle C, in nepers per second (T60 about 7.7 s).
const PIANO_DECAY_RATE_AT_REFERENCE: f32 = 0.9;

/// Exponent of the decay rate over pitch: bass notes ring longer than treble notes.
const PIANO_DECAY_PITCH_EXPONENT: f32 = 0.45;

/// Highest normalized partial frequency synthesized; partials above it are dropped (no aliasing).
const PIANO_ALIAS_GUARD_NORM: f32 = 0.45;

/// RMS of the summed string partials at the onset, independent of pitch and hardness.
const PIANO_OUTPUT_SCALE: f32 = 0.42;

/// Hammer knock frequency, in Hz.
const PIANO_KNOCK_HZ: f32 = 1_150.0;

/// Hammer knock decay rate, in nepers per second (about 14 ms).
const PIANO_KNOCK_DECAY_RATE: f32 = 70.0;

/// Hammer knock level at zero hardness, relative to the string output.
const PIANO_KNOCK_SOFT_LEVEL: f32 = 0.025;

/// Additional hammer knock level per unit of hardness.
const PIANO_KNOCK_LEVEL_PER_HARDNESS: f32 = 0.09;

/// String energies below this are treated as silent (avoids dividing by zero).
const PIANO_MIN_ENERGY: f32 = 1e-12;

/// Instantaneous partial amplitudes of one struck note, shared by both generators.
struct PianoPartials {
    /// Amplitude of each first-string partial; zero from `count` on.
    weights: [f32; PIANO_PARTIALS],
    /// Number of synthesized partials (below the hammer span and the alias guard).
    count: usize,
    /// Knock amplitude at this instant.
    knock_level: f32,
    /// Knock frequency relative to the fundamental.
    knock_ratio: f32,
}

impl PianoPartials {
    /// Amplitude of the second string's copy of partial `index`.
    fn unison_weight(&self, index: usize) -> f32 {
        self.weights[index] * PIANO_UNISON_MIX
    }

    /// Amplitude of the first string's partial `index` (reduced where a second string doubles it).
    fn first_string_weight(&self, index: usize) -> f32 {
        if index < PIANO_UNISON_PARTIALS {
            self.weights[index] * (1.0 - PIANO_UNISON_MIX)
        } else {
            self.weights[index]
        }
    }
}

/// Computes the partial amplitudes of a note with fundamental `dt` (f0 / `sample_rate`) at
/// `note_age_sec`.
fn piano_partials(timbre: f32, dt: f32, note_age_sec: f32, sample_rate: f32) -> PianoPartials {
    let hardness = timbre.clamp(0.0, 1.0);
    let fundamental_hz = dt * sample_rate;
    let pitch = fundamental_hz / PIANO_REFERENCE_HZ;
    let hardness_octaves =
        PIANO_HAMMER_OCTAVES_PER_HARDNESS * (hardness - PIANO_HAMMER_REFERENCE_HARDNESS);
    let hammer_corner_hz = PIANO_HAMMER_CORNER_HZ
        * pitch.fast_powf(PIANO_HAMMER_PITCH_EXPONENT)
        * hardness_octaves.fast_exp2();
    let audible_limit_hz = hammer_corner_hz * PIANO_HAMMER_AUDIBLE_SPAN;
    let decay_rate = PIANO_DECAY_RATE_AT_REFERENCE * pitch.fast_powf(PIANO_DECAY_PITCH_EXPONENT);

    let mut weights = [0.0; PIANO_PARTIALS];
    let mut energy = 0.0;
    let mut count = 0;
    for (index, ratio) in PIANO_RATIOS.iter().enumerate() {
        let partial_hz = ratio * fundamental_hz;
        let is_fundamental = index == 0;
        if ratio * dt >= PIANO_ALIAS_GUARD_NORM
            || (partial_hz >= audible_limit_hz && !is_fundamental)
        {
            break;
        }
        let amplitude = PIANO_STRING_WEIGHTS[index]
            * hammer_response(partial_hz / hammer_corner_hz)
            * soundboard_response(partial_hz / PIANO_SOUNDBOARD_CORNER_HZ);
        energy += amplitude * amplitude;
        let decay = (-decay_rate * PIANO_DECAY_PARTIAL_SCALES[index] * note_age_sec).fast_exp();
        weights[index] = amplitude * decay;
        count = index + 1;
    }
    let normalization = if energy > PIANO_MIN_ENERGY {
        PIANO_OUTPUT_SCALE / energy.fast_sqrt()
    } else {
        0.0
    };
    for weight in &mut weights[..count] {
        *weight *= normalization;
    }

    let knock_ratio = dyadic_ratio(PIANO_KNOCK_HZ / fundamental_hz);
    let knock_level = if PIANO_KNOCK_HZ < PIANO_ALIAS_GUARD_NORM * sample_rate {
        PIANO_KNOCK_LEVEL_PER_HARDNESS.fast_mul_add(hardness, PIANO_KNOCK_SOFT_LEVEL)
            * (-PIANO_KNOCK_DECAY_RATE * note_age_sec).fast_exp()
    } else {
        0.0
    };
    PianoPartials {
        weights,
        count,
        knock_level,
        knock_ratio,
    }
}

/// Third-order felt-hammer low-pass magnitude at `x` = partial frequency / hammer corner.
#[inline]
fn hammer_response(x: f32) -> f32 {
    1.0 / (x * x).fast_mul_add(x, 1.0)
}

/// Fourth-order soundboard radiation high-pass magnitude at `x` = frequency / soundboard corner.
#[inline]
fn soundboard_response(x: f32) -> f32 {
    let x4 = (x * x) * (x * x);
    x4 / (1.0 + x4)
}

const UNSET_CACHE_BITS: u32 = u32::MAX;
const MIN_AUDIBLE_KNOCK_LEVEL: f32 = 1.0e-6;
#[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
const INVALID_AGE_SAMPLES: i64 = -1;
#[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
const SIMD_LANES: usize = 8;
#[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
const SIMD_STEP_I64: i64 = SIMD_LANES as i64;
#[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
const SIMD_STEP_F32: f32 = SIMD_LANES as f32;
#[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
const MAX_SIMD_CHUNKS: usize = 4;
#[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
const MAX_PACKED_TERMS: usize = MAX_SIMD_CHUNKS * SIMD_LANES;
#[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
const RECURRENCE_RESYNC_SUBBLOCKS: u8 = 8;
const HALF_DYADIC_MODULUS: f32 = DYADIC_RATIO_STEPS * 0.5;
#[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
const MAX_FINITE_CONT_PHASE: f32 = 1.0e6;
#[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
const WEIGHT_RESYNC_SAMPLE_MASK: i64 = 511;
#[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
const MIN_AUDIBLE_PARTIAL_WEIGHT: f32 = 1.5e-5;
#[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
const CONT_PHASE_CONTINUITY_TOL: f32 = 2.0e-3;
#[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
const HALF_STEP_SCALE: f32 = 0.5;
#[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
const REINSCH_K_SCALE: f32 = -4.0;

/// Per-voice fixed-size cache of normalized onset string partial weights, pre-packed `f32x8`
/// partial chunks, and conditioned Reinsch 2nd-order recurrence states (`0` heap allocations).
#[derive(Debug, Clone)]
pub struct PianoPartialCache {
    dt_bits: u32,
    timbre_bits: u32,
    sr_bits: u32,
    count: usize,
    decay_rate: f32,
    onset_weights: [f32; PIANO_PARTIALS],
    onset_knock_level: f32,
    #[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
    n_simd_chunks: usize,
    #[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
    active_simd_chunks: usize,
    #[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
    chunk_ratios: [f32x8; MAX_SIMD_CHUNKS],
    #[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
    chunk_guard_ratios: [f32x8; MAX_SIMD_CHUNKS],
    #[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
    chunk_onset_w: [f32x8; MAX_SIMD_CHUNKS],
    #[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
    chunk_decay_rates: [[f32; SIMD_LANES]; MAX_SIMD_CHUNKS],
    #[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
    chunk_cur_w: [f32x8; MAX_SIMD_CHUNKS],
    #[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
    chunk_decay_step_8: [f32x8; MAX_SIMD_CHUNKS],
    #[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
    chunk_s_cur: [f32x8; MAX_SIMD_CHUNKS],
    #[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
    chunk_d_cur: [f32x8; MAX_SIMD_CHUNKS],
    #[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
    chunk_k_step: [f32x8; MAX_SIMD_CHUNKS],
    #[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
    cur_knock_level: f32,
    #[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
    knock_decay_step_8: f32,
    #[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
    knock_lane_ramp: f32x8,
    #[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
    cached_dp_bits: u32,
    #[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
    expected_p0: f32,
    #[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
    steps_until_resync: u8,
    #[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
    expected_next_age_samples: i64,
}

impl Default for PianoPartialCache {
    fn default() -> Self {
        Self {
            dt_bits: UNSET_CACHE_BITS,
            timbre_bits: UNSET_CACHE_BITS,
            sr_bits: UNSET_CACHE_BITS,
            count: 0,
            decay_rate: 0.0,
            onset_weights: [0.0; PIANO_PARTIALS],
            onset_knock_level: 0.0,
            #[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
            n_simd_chunks: 0,
            #[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
            active_simd_chunks: 0,
            #[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
            chunk_ratios: [f32x8::ZERO; MAX_SIMD_CHUNKS],
            #[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
            chunk_guard_ratios: [f32x8::ZERO; MAX_SIMD_CHUNKS],
            #[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
            chunk_onset_w: [f32x8::ZERO; MAX_SIMD_CHUNKS],
            #[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
            chunk_decay_rates: [[0.0; SIMD_LANES]; MAX_SIMD_CHUNKS],
            #[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
            chunk_cur_w: [f32x8::ZERO; MAX_SIMD_CHUNKS],
            #[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
            chunk_decay_step_8: [f32x8::ONE; MAX_SIMD_CHUNKS],
            #[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
            chunk_s_cur: [f32x8::ZERO; MAX_SIMD_CHUNKS],
            #[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
            chunk_d_cur: [f32x8::ZERO; MAX_SIMD_CHUNKS],
            #[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
            chunk_k_step: [f32x8::ZERO; MAX_SIMD_CHUNKS],
            #[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
            cur_knock_level: 0.0,
            #[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
            knock_decay_step_8: 1.0,
            #[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
            knock_lane_ramp: f32x8::ONE,
            #[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
            cached_dp_bits: UNSET_CACHE_BITS,
            #[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
            expected_p0: 0.0,
            #[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
            steps_until_resync: 0,
            #[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
            expected_next_age_samples: INVALID_AGE_SAMPLES,
        }
    }
}

impl PianoPartialCache {
    #[inline]
    pub const fn invalidate_age(&mut self) {
        self.dt_bits = UNSET_CACHE_BITS;
        #[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
        {
            self.cached_dp_bits = UNSET_CACHE_BITS;
            self.steps_until_resync = 0;
            self.expected_next_age_samples = INVALID_AGE_SAMPLES;
        }
    }

    fn ensure_onset_cached(&mut self, nominal_dt: f32, timbre: f32, sample_rate: f32) {
        let dt_bits = nominal_dt.to_bits();
        let timbre_bits = timbre.to_bits();
        let sr_bits = sample_rate.to_bits();
        if dt_bits == self.dt_bits && timbre_bits == self.timbre_bits && sr_bits == self.sr_bits {
            return;
        }
        let hardness = timbre.clamp(0.0, 1.0);
        let fundamental_hz = nominal_dt * sample_rate;
        let pitch = fundamental_hz / PIANO_REFERENCE_HZ;
        let hardness_octaves =
            PIANO_HAMMER_OCTAVES_PER_HARDNESS * (hardness - PIANO_HAMMER_REFERENCE_HARDNESS);
        let hammer_corner_hz = PIANO_HAMMER_CORNER_HZ
            * pitch.fast_powf(PIANO_HAMMER_PITCH_EXPONENT)
            * hardness_octaves.fast_exp2();
        let audible_limit_hz = hammer_corner_hz * PIANO_HAMMER_AUDIBLE_SPAN;
        let decay_rate =
            PIANO_DECAY_RATE_AT_REFERENCE * pitch.fast_powf(PIANO_DECAY_PITCH_EXPONENT);

        let mut weights = [0.0_f32; PIANO_PARTIALS];
        let mut energy = 0.0_f32;
        let mut count = 0_usize;
        for (index, &ratio) in PIANO_RATIOS.iter().enumerate() {
            let partial_hz = ratio * fundamental_hz;
            let is_fundamental = index == 0;
            if ratio * nominal_dt >= PIANO_ALIAS_GUARD_NORM
                || (partial_hz >= audible_limit_hz && !is_fundamental)
            {
                break;
            }
            let amplitude = PIANO_STRING_WEIGHTS[index]
                * hammer_response(partial_hz / hammer_corner_hz)
                * soundboard_response(partial_hz / PIANO_SOUNDBOARD_CORNER_HZ);
            energy += amplitude * amplitude;
            weights[index] = amplitude;
            count = index + 1;
        }
        let normalization = if energy > PIANO_MIN_ENERGY {
            PIANO_OUTPUT_SCALE / energy.fast_sqrt()
        } else {
            0.0
        };
        for weight in &mut weights[..count] {
            *weight *= normalization;
        }
        self.onset_weights = weights;
        self.count = count;
        self.decay_rate = decay_rate;
        self.onset_knock_level = if PIANO_KNOCK_HZ < PIANO_ALIAS_GUARD_NORM * sample_rate {
            PIANO_KNOCK_LEVEL_PER_HARDNESS.fast_mul_add(hardness, PIANO_KNOCK_SOFT_LEVEL)
        } else {
            0.0
        };
        #[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
        self.populate_simd_chunks(sample_rate);
        self.dt_bits = dt_bits;
        self.timbre_bits = timbre_bits;
        self.sr_bits = sr_bits;
    }

    #[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
    fn populate_simd_chunks(&mut self, sample_rate: f32) {
        let mut ratios = [0.0_f32; MAX_PACKED_TERMS];
        let mut guard_ratios = [0.0_f32; MAX_PACKED_TERMS];
        let mut onset_w = [0.0_f32; MAX_PACKED_TERMS];
        let mut rates = [0.0_f32; MAX_PACKED_TERMS];
        let mut steps_8 = [0.0_f32; MAX_PACKED_TERMS];
        let inv_sr_8 = SIMD_STEP_F32 / sample_rate;
        let mut n = 0_usize;

        for index in 0..self.count {
            let base_w = self.onset_weights[index];
            let rate = self.decay_rate * PIANO_DECAY_PARTIAL_SCALES[index];
            let step = (-rate * inv_sr_8).fast_exp();
            let main_r = PIANO_RATIOS[index];
            if index < PIANO_UNISON_PARTIALS {
                let w1 = base_w * (1.0 - PIANO_UNISON_MIX);
                if w1 > MIN_AUDIBLE_PARTIAL_WEIGHT {
                    ratios[n] = main_r;
                    guard_ratios[n] = main_r;
                    onset_w[n] = w1;
                    rates[n] = rate;
                    steps_8[n] = step;
                    n += 1;
                }
                let uw = base_w * PIANO_UNISON_MIX;
                if uw > MIN_AUDIBLE_PARTIAL_WEIGHT {
                    ratios[n] = PIANO_UNISON_RATIOS[index];
                    guard_ratios[n] = main_r;
                    onset_w[n] = uw;
                    rates[n] = rate;
                    steps_8[n] = step;
                    n += 1;
                }
            } else if base_w > MIN_AUDIBLE_PARTIAL_WEIGHT {
                ratios[n] = main_r;
                guard_ratios[n] = main_r;
                onset_w[n] = base_w;
                rates[n] = rate;
                steps_8[n] = step;
                n += 1;
            }
        }

        let n_chunks = n.div_ceil(SIMD_LANES);
        for c in 0..MAX_SIMD_CHUNKS {
            let b = c * SIMD_LANES;
            self.chunk_ratios[c] = f32x8::from_array(core::array::from_fn(|l| ratios[b + l]));
            self.chunk_guard_ratios[c] =
                f32x8::from_array(core::array::from_fn(|l| guard_ratios[b + l]));
            self.chunk_onset_w[c] = f32x8::from_array(core::array::from_fn(|l| onset_w[b + l]));
            self.chunk_decay_rates[c] = core::array::from_fn(|l| rates[b + l]);
            self.chunk_decay_step_8[c] =
                f32x8::from_array(core::array::from_fn(|l| steps_8[b + l]));
        }
        self.n_simd_chunks = n_chunks;
        self.active_simd_chunks = n_chunks;
        self.knock_decay_step_8 = (-PIANO_KNOCK_DECAY_RATE * inv_sr_8).fast_exp();
        let inv_sr = 1.0 / sample_rate;
        self.knock_lane_ramp = f32x8::from_array(core::array::from_fn(|l| {
            (-PIANO_KNOCK_DECAY_RATE * (l as f32) * inv_sr).fast_exp()
        }));
        self.cached_dp_bits = UNSET_CACHE_BITS;
        self.steps_until_resync = 0;
        self.expected_next_age_samples = INVALID_AGE_SAMPLES;
    }

    #[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
    #[inline]
    fn sync_simd_age(&mut self, rel_abs_sample: i64, sample_rate: f32) -> bool {
        let clamped_age = rel_abs_sample.max(0);
        let contiguous = clamped_age == self.expected_next_age_samples;
        if contiguous && (clamped_age & WEIGHT_RESYNC_SAMPLE_MASK) != 0 {
            return true;
        }
        if clamped_age == 0 {
            for c in 0..self.n_simd_chunks {
                self.chunk_cur_w[c] = self.chunk_onset_w[c];
            }
            self.active_simd_chunks = self.n_simd_chunks;
            self.cur_knock_level = self.onset_knock_level;
        } else {
            let note_age_sec = (clamped_age as f32) / sample_rate;
            let min_w = f32x8::splat(MIN_AUDIBLE_PARTIAL_WEIGHT);
            let mut active = 0_usize;
            for c in 0..self.n_simd_chunks {
                let rates = self.chunk_decay_rates[c];
                let dec_vec = f32x8::from_array(rates.map(|r| (-r * note_age_sec).fast_exp()));
                let cur = self.chunk_onset_w[c] * dec_vec;
                self.chunk_cur_w[c] = cur;
                if cur.simd_gt(min_w).any() {
                    active = c + 1;
                }
            }
            self.active_simd_chunks = active;
            self.cur_knock_level =
                self.onset_knock_level * (-PIANO_KNOCK_DECAY_RATE * note_age_sec).fast_exp();
        }
        contiguous
    }

    #[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
    #[inline]
    fn advance_simd_step(&mut self, rel_abs_sample: i64, next_p0: f32) {
        for c in 0..self.active_simd_chunks {
            self.chunk_cur_w[c] *= self.chunk_decay_step_8[c];
        }
        if self.cur_knock_level > 0.0 {
            self.cur_knock_level *= self.knock_decay_step_8;
        }
        self.steps_until_resync = self.steps_until_resync.saturating_sub(1);
        self.expected_p0 = next_p0;
        self.expected_next_age_samples = rel_abs_sample.max(0) + SIMD_STEP_I64;
    }
}

/// One piano sample using cached onset partial weights on [`OscillatorVoice`].
#[inline]
pub(super) fn piano_scalar_cached(
    cache: &mut PianoPartialCache,
    cont_phase: f32,
    timbre: f32,
    nominal_dt: f32,
    dt: f32,
    note_age_sec: f32,
    sample_rate: f32,
) -> f32 {
    use crate::fast_math::fast_sin_norm;

    let key_dt = if nominal_dt > 0.0 { nominal_dt } else { dt };
    cache.ensure_onset_cached(key_dt, timbre, sample_rate);
    let centered_phase = if cont_phase >= HALF_DYADIC_MODULUS {
        cont_phase - DYADIC_RATIO_STEPS
    } else {
        cont_phase
    };

    let mut first_string = 0.0_f32;
    let mut second_string = 0.0_f32;
    for index in 0..cache.count {
        if PIANO_RATIOS[index] * dt >= PIANO_ALIAS_GUARD_NORM {
            break;
        }
        let dec = (-cache.decay_rate * PIANO_DECAY_PARTIAL_SCALES[index] * note_age_sec).fast_exp();
        let w = cache.onset_weights[index] * dec;
        let w1 = if index < PIANO_UNISON_PARTIALS {
            w * (1.0 - PIANO_UNISON_MIX)
        } else {
            w
        };
        first_string += w1 * fast_sin_norm(centered_phase * PIANO_RATIOS[index]);
        if index < PIANO_UNISON_PARTIALS {
            let w2 = w * PIANO_UNISON_MIX;
            second_string += w2 * fast_sin_norm(centered_phase * PIANO_UNISON_RATIOS[index]);
        }
    }
    let knock_lvl = cache.onset_knock_level * (-PIANO_KNOCK_DECAY_RATE * note_age_sec).fast_exp();
    let knock = if knock_lvl > MIN_AUDIBLE_KNOCK_LEVEL {
        let knock_ratio = dyadic_ratio(PIANO_KNOCK_HZ / (dt * sample_rate));
        knock_lvl * fast_sin_norm(centered_phase * knock_ratio)
    } else {
        0.0
    };
    first_string + second_string + knock
}

/// Fast `sin(2π * base_phase * ratio)` for finite phases `|base_phase * ratio| < 4_194_304.0`
/// (guaranteed for `cont_phases in [-1024, 2056)` times `PIANO_RATIOS <= 22` or `knock_ratio`).
/// Fuses `base_phase * ratio + 0.25` into one FMA, rounds via IEEE-754 `1.5 * 2^23` magic addition
/// without float-to-int conversions, and folds `TAU` into a 7th-order minimax polynomial (`< 6.8e-7`).
#[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
#[inline(always)]
#[must_use]
fn trig_shifted_norm_f32x8(turns: f32x8, phase_shift: f32x8) -> f32x8 {
    const QUARTER_TURN: f32x8 = f32x8::from_array([0.25; 8]);
    const ROUND_MAGIC: f32x8 = f32x8::from_array([12_582_912.0; 8]);
    const S1: f32x8 = f32x8::from_array([6.283_164; 8]);
    const S3: f32x8 = f32x8::from_array([-41.337_13; 8]);
    const S5: f32x8 = f32x8::from_array([81.340_42; 8]);
    const S7: f32x8 = f32x8::from_array([-70.990_906; 8]);

    let q = turns + phase_shift;
    let n = (q + ROUND_MAGIC) - ROUND_MAGIC;
    let w = (q - n).abs() - QUARTER_TURN;
    let w2 = w * w;
    let p_hi = w2.mul_add(S7, S5);
    let p_mid = w2.mul_add(p_hi, S3);
    w * w2.mul_add(p_mid, S1)
}

/// Reduces 8 `f32x8` partial accumulators into 1 `f32x8` vector of 8 sample sums via
/// `f32x4` half-folding and two hardware 4x4 SIMD transposes.
#[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
#[inline(always)]
#[must_use]
fn hsum_8_f32x8(vecs: [f32x8; SIMD_LANES]) -> f32x8 {
    use wide::f32x4;
    let fold = |v: f32x8| -> f32x4 {
        let [lo, hi]: [f32x4; 2] = bytemuck::cast(v);
        lo + hi
    };
    let [a0, a1, a2, a3] =
        f32x4::transpose([fold(vecs[0]), fold(vecs[1]), fold(vecs[2]), fold(vecs[3])]);
    let [b0, b1, b2, b3] =
        f32x4::transpose([fold(vecs[4]), fold(vecs[5]), fold(vecs[6]), fold(vecs[7])]);
    let sum_lo = (a0 + a1) + (a2 + a3);
    let sum_hi = (b0 + b1) + (b2 + b3);
    bytemuck::cast([sum_lo, sum_hi])
}

/// Eight piano samples evaluating 8 partials per `f32x8` chunk via conditioned Reinsch
/// 2nd-order difference recurrence (`d += k_step * s; s += d` with `k_step = -4 sin^2(π Δp r)`),
/// carried across up to 8 sub-blocks (`64` samples) before exact phase re-seeding.
#[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
#[inline]
pub(super) fn piano_simd_cached(
    cache: &mut PianoPartialCache,
    cont_phases: f32x8,
    timbre: f32,
    nominal_dt: f32,
    dt: f32,
    rel_abs_sample: i64,
    sample_rate: f32,
) -> f32x8 {
    const SIN_SHIFT: f32x8 = f32x8::from_array([0.25; SIMD_LANES]);

    let key_dt = if nominal_dt > 0.0 { nominal_dt } else { dt };
    cache.ensure_onset_cached(key_dt, timbre, sample_rate);
    let age_contiguous = cache.sync_simd_age(rel_abs_sample, sample_rate);

    let finite = cont_phases
        .abs()
        .simd_lt(f32x8::splat(MAX_FINITE_CONT_PHASE))
        & cont_phases;
    let p_raw = finite.to_array();
    let shift = if p_raw[0] >= HALF_DYADIC_MODULUS {
        DYADIC_RATIO_STEPS
    } else {
        0.0
    };
    let centered_phases = finite - f32x8::splat(shift);
    let p0_f32 = p_raw[0] - shift;
    let dp_f32 = if p_raw[SIMD_LANES - 1] > p_raw[0] {
        dt
    } else {
        0.0
    };
    let next_p0 = SIMD_STEP_F32.fast_mul_add(dp_f32, p0_f32);

    if cache.active_simd_chunks == 0 && cache.cur_knock_level <= MIN_AUDIBLE_KNOCK_LEVEL {
        cache.advance_simd_step(rel_abs_sample, next_p0);
        return f32x8::ZERO;
    }

    let dp_bits = dp_f32.to_bits();
    if dp_bits != cache.cached_dp_bits {
        let half_dp = f32x8::splat(HALF_STEP_SCALE * dp_f32);
        let k_scale = f32x8::splat(REINSCH_K_SCALE);
        for c in 0..cache.n_simd_chunks {
            let hs = trig_shifted_norm_f32x8(half_dp * cache.chunk_ratios[c], SIN_SHIFT);
            cache.chunk_k_step[c] = k_scale * hs * hs;
        }
        cache.cached_dp_bits = dp_bits;
        cache.steps_until_resync = 0;
    }

    if !age_contiguous
        || cache.steps_until_resync == 0
        || (p0_f32 - cache.expected_p0).abs() > CONT_PHASE_CONTINUITY_TOL
    {
        let (p0_vec, dp_vec) = (f32x8::splat(p0_f32), f32x8::splat(dp_f32));
        for c in 0..cache.active_simd_chunks {
            let (r_vec, k_step) = (cache.chunk_ratios[c], cache.chunk_k_step[c]);
            let s0 = trig_shifted_norm_f32x8(p0_vec * r_vec, SIN_SHIFT);
            let s1 = trig_shifted_norm_f32x8(p0_vec.mul_add(r_vec, dp_vec * r_vec), SIN_SHIFT);
            cache.chunk_s_cur[c] = s0;
            cache.chunk_d_cur[c] = (s1 - s0) - k_step * s0;
        }
        cache.steps_until_resync = RECURRENCE_RESYNC_SUBBLOCKS;
    }

    let mut sums = [f32x8::ZERO; SIMD_LANES];
    let (dt_vec, alias_vec) = (f32x8::splat(dt), f32x8::splat(PIANO_ALIAS_GUARD_NORM));
    let min_w_vec = f32x8::splat(MIN_AUDIBLE_PARTIAL_WEIGHT);
    for c in 0..cache.active_simd_chunks {
        let raw_w = cache.chunk_cur_w[c];
        let mask =
            (cache.chunk_guard_ratios[c] * dt_vec).simd_lt(alias_vec) & raw_w.simd_gt(min_w_vec);
        let (w_vec, k_step) = (mask & raw_w, cache.chunk_k_step[c]);
        let (mut s_cur, mut d_cur) = (cache.chunk_s_cur[c], cache.chunk_d_cur[c]);
        for slot in &mut sums {
            *slot = s_cur.mul_add(w_vec, *slot);
            d_cur = k_step.mul_add(s_cur, d_cur);
            s_cur += d_cur;
        }
        (cache.chunk_s_cur[c], cache.chunk_d_cur[c]) = (s_cur, d_cur);
    }

    let mut out = hsum_8_f32x8(sums);
    if cache.cur_knock_level > MIN_AUDIBLE_KNOCK_LEVEL {
        let knock_ratio = dyadic_ratio(PIANO_KNOCK_HZ / (dt * sample_rate));
        out += trig_shifted_norm_f32x8(centered_phases * f32x8::splat(knock_ratio), SIN_SHIFT)
            * (f32x8::splat(cache.cur_knock_level) * cache.knock_lane_ramp);
    }
    cache.advance_simd_step(rel_abs_sample, next_p0);
    out
}

/// One piano sample at the continuous (unwrapped) phase `cont_phase`.
#[inline]
pub(super) fn piano_scalar(
    cont_phase: f32,
    timbre: f32,
    dt: f32,
    note_age_sec: f32,
    sample_rate: f32,
) -> f32 {
    use crate::fast_math::fast_sin_norm;

    let partials = piano_partials(timbre, dt, note_age_sec, sample_rate);
    let first_string: f32 = (0..partials.count)
        .map(|index| {
            partials.first_string_weight(index) * fast_sin_norm(cont_phase * PIANO_RATIOS[index])
        })
        .sum();
    let second_string: f32 = (0..partials.count.min(PIANO_UNISON_PARTIALS))
        .map(|index| {
            partials.unison_weight(index) * fast_sin_norm(cont_phase * PIANO_UNISON_RATIOS[index])
        })
        .sum();
    let knock = partials.knock_level * fast_sin_norm(cont_phase * partials.knock_ratio);
    first_string + second_string + knock
}

/// Eight piano samples at the continuous (unwrapped) phases `cont_phases`.
#[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
#[inline]
pub(super) fn piano_simd(
    cont_phases: f32x8,
    timbre: f32,
    dt: f32,
    note_age_sec: f32,
    sample_rate: f32,
) -> f32x8 {
    use crate::fast_math::fast_sin_norm_f32x8;

    let partials = piano_partials(timbre, dt, note_age_sec, sample_rate);
    let first_string = (0..partials.count).fold(f32x8::splat(0.0), |acc, index| {
        acc + fast_sin_norm_f32x8(cont_phases * f32x8::splat(PIANO_RATIOS[index]))
            * f32x8::splat(partials.first_string_weight(index))
    });
    let both_strings =
        (0..partials.count.min(PIANO_UNISON_PARTIALS)).fold(first_string, |acc, index| {
            acc + fast_sin_norm_f32x8(cont_phases * f32x8::splat(PIANO_UNISON_RATIOS[index]))
                * f32x8::splat(partials.unison_weight(index))
        });
    both_strings
        + fast_sin_norm_f32x8(cont_phases * f32x8::splat(partials.knock_ratio))
            * f32x8::splat(partials.knock_level)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_RATE_HZ: f32 = 48_000.0;
    const C2_HZ: f32 = 65.41;
    const C4_HZ: f32 = 261.63;
    const C6_HZ: f32 = 1_046.5;
    const C8_HZ: f32 = 4_186.0;
    const SOFT: f32 = 0.12;
    const MEZZO: f32 = 0.27;
    const HARD: f32 = 0.53;
    const ONSET_SEC: f32 = 0.0;
    /// Pitch-tracking T60 targets (seconds) and the tolerated ratio either way.
    const T60_TOLERANCE_RATIO: f32 = 1.6;
    const T60_SECONDS_PER_NEPER: f32 = 6.908;

    fn onset(note_hz: f32, hardness: f32) -> PianoPartials {
        piano_partials(
            hardness,
            note_hz / SAMPLE_RATE_HZ,
            ONSET_SEC,
            SAMPLE_RATE_HZ,
        )
    }

    /// Energy above the fourth partial relative to the total.
    fn upper_share(partials: &PianoPartials) -> f32 {
        let total: f32 = partials.weights.iter().map(|w| w * w).sum();
        let upper: f32 = partials.weights[4..].iter().map(|w| w * w).sum();
        upper / total
    }

    /// Engine rates the voice must sound identical at.
    const OTHER_SAMPLE_RATES_HZ: [f32; 2] = [44_100.0, 96_000.0];
    /// Largest partial-amplitude difference tolerated between sample rates.
    const RATE_INVARIANCE_TOLERANCE: f32 = 1e-4;

    #[test]
    fn spectrum_is_independent_of_the_sample_rate() {
        for note_hz in [C2_HZ, C4_HZ] {
            let reference = onset(note_hz, MEZZO);
            for sample_rate_hz in OTHER_SAMPLE_RATES_HZ {
                let other =
                    piano_partials(MEZZO, note_hz / sample_rate_hz, ONSET_SEC, sample_rate_hz);
                assert_eq!(
                    other.count, reference.count,
                    "partial count of {note_hz} Hz at {sample_rate_hz} Hz"
                );
                for (index, (expected, actual)) in reference
                    .weights
                    .iter()
                    .zip(other.weights.iter())
                    .enumerate()
                {
                    assert!(
                        (expected - actual).abs() < RATE_INVARIANCE_TOLERANCE,
                        "partial {index} of {note_hz} Hz at {sample_rate_hz} Hz: {actual} vs \
                         {expected}"
                    );
                }
                assert!(
                    (other.knock_ratio * note_hz - reference.knock_ratio * note_hz).abs()
                        < RATE_INVARIANCE_TOLERANCE * note_hz,
                    "the hammer knock keeps its pitch at {sample_rate_hz} Hz"
                );
            }
        }
    }

    #[test]
    fn bass_notes_speak_through_their_upper_partials() {
        let c2 = onset(C2_HZ, MEZZO);
        let loudest = c2.weights.iter().copied().fold(0.0, f32::max);
        assert!(
            c2.weights[0] < 0.25 * loudest,
            "the soundboard must leave the C2 fundamental weak: {:?}",
            c2.weights
        );
        let c4 = onset(C4_HZ, MEZZO);
        assert!(
            c4.weights[0] >= c4.weights.iter().copied().fold(0.0, f32::max),
            "middle C is led by its fundamental: {:?}",
            c4.weights
        );
    }

    #[test]
    fn harder_strikes_are_brighter_at_equal_level() {
        let soft = onset(C4_HZ, SOFT);
        let hard = onset(C4_HZ, HARD);
        assert!(
            upper_share(&hard) > 4.0 * upper_share(&soft),
            "hardness must open the hammer: soft {}, hard {}",
            upper_share(&soft),
            upper_share(&hard)
        );
        let rms = |p: &PianoPartials| p.weights.iter().map(|w| w * w).sum::<f32>().sqrt();
        assert!(
            (rms(&soft) - rms(&hard)).abs() < 1e-3,
            "velocity loudness belongs to the amp, not the string spectrum"
        );
    }

    #[test]
    fn bass_rings_longer_than_treble() {
        let t60 = |note_hz: f32| {
            let pitch = note_hz / PIANO_REFERENCE_HZ;
            T60_SECONDS_PER_NEPER
                / (PIANO_DECAY_RATE_AT_REFERENCE * pitch.powf(PIANO_DECAY_PITCH_EXPONENT))
        };
        for (note_hz, target_sec) in [(C2_HZ, 16.0), (C4_HZ, 5.5), (C6_HZ, 4.0)] {
            let model = t60(note_hz);
            assert!(
                model < target_sec * T60_TOLERANCE_RATIO
                    && model > target_sec / T60_TOLERANCE_RATIO,
                "T60 at {note_hz} Hz: model {model} s, reference {target_sec} s"
            );
        }
        let early = onset(C4_HZ, MEZZO);
        let late = piano_partials(MEZZO, C4_HZ / SAMPLE_RATE_HZ, 2.0, SAMPLE_RATE_HZ);
        assert!(
            late.weights[6] / early.weights[6] < late.weights[0] / early.weights[0],
            "upper partials fade faster than the fundamental"
        );
    }

    #[test]
    fn partials_stay_below_the_alias_guard_and_the_top_note_keeps_its_fundamental() {
        let c6 = onset(C6_HZ, HARD);
        assert!(
            (0..c6.count)
                .all(|index| PIANO_RATIOS[index] * C6_HZ / SAMPLE_RATE_HZ < PIANO_ALIAS_GUARD_NORM),
            "every synthesized partial must stay below the alias guard"
        );
        let c8 = onset(C8_HZ, MEZZO);
        assert!(
            c8.count >= 1 && c8.weights[0] > 0.0,
            "C8 must still sound its fundamental"
        );
    }

    #[test]
    fn struck_note_starts_silent_and_never_clips() {
        let dt = C4_HZ / SAMPLE_RATE_HZ;
        assert!(
            piano_scalar(0.0, HARD, dt, ONSET_SEC, SAMPLE_RATE_HZ).abs() < 1e-3,
            "strings start at rest"
        );
        let peak = (0..2_000)
            .map(|step| {
                let note_age_sec = step as f32 / SAMPLE_RATE_HZ;
                piano_scalar(step as f32 * dt, HARD, dt, note_age_sec, SAMPLE_RATE_HZ).abs()
            })
            .fold(0.0, f32::max);
        assert!(
            peak < 1.0,
            "struck chord tone must stay below full scale: {peak}"
        );
    }

    #[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
    #[test]
    fn simd_cached_recurrence_matches_scalar_across_wrap_and_drift() {
        use super::super::{advance_cont_phase_block_precise, advance_cont_phase_precise};

        let nominal_dt = C4_HZ / SAMPLE_RATE_HZ;
        let mut simd_cache = PianoPartialCache::default();
        let mut scal_cache = PianoPartialCache::default();
        let mut phase_simd = 2047.65_f64;
        let mut phase_scal = phase_simd;
        let mut max_err = 0.0_f32;

        for blk in 0..160_i64 {
            let rel_sample = blk * 8;
            let drift = if blk < 24 {
                1.0 + 0.0012 * (1.0 / (1.0 + blk as f32 * 0.25))
            } else {
                1.0
            };
            let dt = nominal_dt * drift;
            let (cont_vec, _) = advance_cont_phase_block_precise(&mut phase_simd, dt);
            let y_simd = piano_simd_cached(
                &mut simd_cache,
                cont_vec,
                HARD,
                nominal_dt,
                dt,
                rel_sample,
                SAMPLE_RATE_HZ,
            )
            .to_array();

            for (lane, &ys) in y_simd.iter().enumerate() {
                let age_sec = ((rel_sample + lane as i64) as f32) / SAMPLE_RATE_HZ;
                let (cont_scal, _) = advance_cont_phase_precise(&mut phase_scal, f64::from(dt));
                let yr = piano_scalar_cached(
                    &mut scal_cache,
                    cont_scal,
                    HARD,
                    nominal_dt,
                    dt,
                    age_sec,
                    SAMPLE_RATE_HZ,
                );
                max_err = max_err.max((ys - yr).abs());
            }
        }
        assert!(
            max_err < 1.0e-3,
            "piano_simd_cached recurrence vs scalar max_err={max_err:e} >= 1e-3"
        );
    }
}
