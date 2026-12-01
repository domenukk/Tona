//! Deterministic per-voice-slot and trigger-index analog component slop (`slop: 0.0..=1.0`).
//!
//! Uses pure-integer `SplitMix64` bit-mixing (`no_std`, zero heap allocation, zero OS RNG) so
//! multi-voice chords and sequential notes exhibit bounded analog tolerances while remaining
//! 100% repeatable across runs and `reset()`.

/// Maximum pitch offset in cents at `slop = 1.0` (`±4.0 cents`).
pub const MAX_SLOP_PITCH_CENTS: f32 = 4.0;
/// Maximum multiplicative filter cutoff tolerance at `slop = 1.0` (`±4.0%`).
pub const MAX_SLOP_CUTOFF_FRAC: f32 = 0.04;
/// Maximum multiplicative envelope decay/release tolerance at `slop = 1.0` (`±6.0%`).
pub const MAX_SLOP_ENV_FRAC: f32 = 0.06;

const INV_CENTS_PER_OCTAVE: f32 = 1.0 / 1_200.0;
const SPLITMIX_GAMMA: u64 = 0x9E37_79B9_7F4A_7C15;
const SPLITMIX_MUL_A: u64 = 0xBF58_476D_1CE4_E5B9;
const SPLITMIX_MUL_B: u64 = 0x94D0_49BB_1331_11EB;
const U24_MASK: u64 = 0x00FF_FFFF;
const U24_BIPOLAR_SCALE: f32 = 2.0 / 16_777_215.0;

#[inline]
#[must_use]
const fn splitmix64_bipolar(seed: u64, stream: u64) -> f32 {
    let mut z = seed.wrapping_add(stream.wrapping_mul(SPLITMIX_GAMMA));
    z = (z ^ (z >> 30)).wrapping_mul(SPLITMIX_MUL_A);
    z = (z ^ (z >> 27)).wrapping_mul(SPLITMIX_MUL_B);
    z ^= z >> 31;
    let raw = ((z >> 40) & U24_MASK) as u32;
    (raw as f32) * U24_BIPOLAR_SCALE - 1.0
}

/// Deterministic bipolar unit hashes (`[-1.0, 1.0]`) seeded per voice slot and note trigger index.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VoiceSlopSeeds {
    pub unit_pitch: f32,
    pub unit_cutoff: f32,
    pub unit_env: f32,
}

impl Default for VoiceSlopSeeds {
    fn default() -> Self {
        Self::ZERO
    }
}

impl VoiceSlopSeeds {
    /// Neutral zero offsets (`slop = 0.0` identity).
    pub const ZERO: Self = Self {
        unit_pitch: 0.0,
        unit_cutoff: 0.0,
        unit_env: 0.0,
    };

    /// Computes deterministic bipolar hashes from `(slot_idx, trigger_idx)`.
    #[inline]
    #[must_use]
    pub const fn from_slot_and_trigger(slot_idx: u32, trigger_idx: u32) -> Self {
        let seed = ((slot_idx as u64) << 32) | (trigger_idx as u64);
        Self {
            unit_pitch: splitmix64_bipolar(seed, 1),
            unit_cutoff: splitmix64_bipolar(seed, 2),
            unit_env: splitmix64_bipolar(seed, 3),
        }
    }

    /// Frequency ratio `2^(cents / 1200)` (`1.0` when `slop <= 0.0`, up to `±4.0 cents` at `1.0`).
    #[inline]
    #[must_use]
    pub fn pitch_ratio(self, slop: f32) -> f32 {
        if !slop.is_finite() || slop <= 0.0 {
            return 1.0;
        }
        let cents = slop.clamp(0.0, 1.0) * MAX_SLOP_PITCH_CENTS * self.unit_pitch;
        crate::fast_math::exp2_exact_f32(cents * INV_CENTS_PER_OCTAVE)
    }

    /// Filter cutoff multiplier (`1.0` when `slop <= 0.0`, up to `±4.0%` at `1.0`).
    #[inline]
    #[must_use]
    pub const fn cutoff_mult(self, slop: f32) -> f32 {
        if !slop.is_finite() || slop <= 0.0 {
            return 1.0;
        }
        let s = if slop > 1.0 { 1.0 } else { slop };
        1.0 + s * MAX_SLOP_CUTOFF_FRAC * self.unit_cutoff
    }

    /// Envelope decay/release multiplier (`1.0` when `slop <= 0.0`, up to `±6.0%` at `1.0`).
    #[inline]
    #[must_use]
    pub const fn env_mult(self, slop: f32) -> f32 {
        if !slop.is_finite() || slop <= 0.0 {
            return 1.0;
        }
        let s = if slop > 1.0 { 1.0 } else { slop };
        1.0 + s * MAX_SLOP_ENV_FRAC * self.unit_env
    }
}
