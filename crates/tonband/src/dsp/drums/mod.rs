//! Synthesized drum voice models and shared analog saturation/tilt helpers.
//!
//! Includes deterministic hit-to-hit component drift (`analog_drift`) for
//! `DrumMachineNode` and discrete drum circuits.

use crate::dsp::envelope::LiteEnvelope;

pub mod cymbals;
pub mod hand_drum;
pub mod hat;
pub mod kick_tom_clap;
pub mod shaker_tambourine;
pub mod snare;

pub use cymbals::{CowbellSynth, CrashSynth, RideSynth};
pub use hand_drum::HandDrumSynth;
pub use hat::HatSynth;
pub use kick_tom_clap::{ClapSynth, KickSynth, TomSynth};
pub use shaker_tambourine::{ShakerGuiroSynth, TambourineSynth};
pub use snare::SnareSynth;

/// Minimum valid sample rate for drum synths (Hz).
const MIN_SAMPLE_RATE: f32 = 1.0;

/// Clamps a sample rate to a safe minimum, guarding against zero, negative, or NaN values.
#[inline]
#[must_use]
pub(crate) fn clamp_sample_rate(sample_rate: f32) -> f32 {
    if sample_rate.is_finite() && sample_rate > 0.0 {
        sample_rate
    } else {
        MIN_SAMPLE_RATE
    }
}

/// Smooth polynomial soft-clipping saturation (`1.5 * (x - x^3 / 3)` clamped to `[-1.0, 1.0]`).
#[inline]
#[must_use]
pub(crate) fn soft_clip_cubic(x: f32) -> f32 {
    let x_clamped = x.clamp(-1.0, 1.0);
    1.5 * (x_clamped - (x_clamped * x_clamped * x_clamped) * 0.333_333_34)
}

/// Computes the coefficient for a one-pole low-pass filter (`y += a * (x - y)`).
#[inline]
#[must_use]
pub(crate) fn one_pole_lp_coeff(cutoff_hz: f32, sample_rate: f32) -> f32 {
    let sample_rate = clamp_sample_rate(sample_rate);
    (1.0 - crate::fast_math::fast_exp(-core::f32::consts::TAU * cutoff_hz / sample_rate))
        .clamp(0.0, 1.0)
}

/// Reference sample rate (Hz) at which discrete unit-variance white noise PSD is calibrated.
pub(crate) const NOISE_PSD_REF_SAMPLE_RATE: f32 = 44_100.0;
const MIN_NOISE_PSD_SR_SCALE: f32 = 1.0;
const MAX_NOISE_PSD_SR_SCALE: f32 = 2.0;

/// Scales white-noise excitation by `sqrt(sr / 44.1 kHz)` above `44.1 kHz` (`1.0` at `<= 44.1 kHz`).
#[inline]
#[must_use]
pub(crate) fn white_noise_psd_scale(sample_rate: f32) -> f32 {
    if sample_rate <= NOISE_PSD_REF_SAMPLE_RATE {
        MIN_NOISE_PSD_SR_SCALE
    } else {
        libm::sqrtf(sample_rate / NOISE_PSD_REF_SAMPLE_RATE)
            .clamp(MIN_NOISE_PSD_SR_SCALE, MAX_NOISE_PSD_SR_SCALE)
    }
}

const DEFAULT_DRUM_TONE: f32 = 0.5;
const TONE_NEUTRAL_EPS: f32 = 1.0e-6;
const MIN_TONE_TILT_SR_HZ: f32 = 8_000.0;
const MIN_TONE_ALPHA: f32 = 0.02;
const MAX_TONE_ALPHA: f32 = 0.65;
const TONE_DARK_HP_CUT: f32 = 0.85;
const TONE_DARK_LP_BOOST: f32 = 0.25;
const TONE_BRIGHT_HP_BOOST: f32 = 0.95;
const TONE_BRIGHT_LP_CUT: f32 = 0.45;
pub(crate) const CLAP_TONE_TILT_HZ: f32 = 1_800.0;

/// Zero-allocation one-pole spectral tilt for drum voices whose legacy baseline is `tone = 0.5`.
/// Returns `raw` untouched (0-ULP bit-identical) whenever `(tone - 0.5).abs() <= 1e-6`.
#[inline]
pub(crate) fn apply_drum_tone_tilt(
    raw: f32,
    tone: f32,
    sample_rate: f32,
    pivot_hz: f32,
    tone_lp: &mut f32,
) -> f32 {
    if !tone.is_finite() || (tone - DEFAULT_DRUM_TONE).abs() <= TONE_NEUTRAL_EPS {
        return raw;
    }
    if !raw.is_finite() {
        *tone_lp = 0.0;
        return 0.0;
    }
    let tilt = (tone.clamp(0.0, 1.0) - DEFAULT_DRUM_TONE) * 2.0;
    let sr = sample_rate.max(MIN_TONE_TILT_SR_HZ);
    let alpha = (core::f32::consts::TAU * pivot_hz / sr).clamp(MIN_TONE_ALPHA, MAX_TONE_ALPHA);
    if !tone_lp.is_finite() {
        *tone_lp = 0.0;
    }
    *tone_lp += alpha * (raw - *tone_lp);
    let hp = raw - *tone_lp;
    if tilt < 0.0 {
        raw + tilt * TONE_DARK_HP_CUT * hp - tilt * TONE_DARK_LP_BOOST * *tone_lp
    } else {
        raw + tilt * TONE_BRIGHT_HP_BOOST * hp - tilt * TONE_BRIGHT_LP_CUT * *tone_lp
    }
}

const DRIFT_PITCH_TOLERANCE: f32 = 0.015;
const DRIFT_DECAY_TOLERANCE: f32 = 0.050;
const DRIFT_TONE_TOLERANCE: f32 = 0.030;
const DRIFT_GAIN_DB_TOLERANCE: f32 = 0.35;
const SPLITMIX_GAMMA: u64 = 0x9E37_79B9_7F4A_7C15;
const SPLITMIX_MUL_A: u64 = 0xBF58_476D_1CE4_E5B9;
const SPLITMIX_MUL_B: u64 = 0x94D0_49BB_1331_11EB;
const USER_SEED_STREAM: u64 = 7;
const U24_MASK: u64 = 0x00FF_FFFF;
const U24_BIPOLAR_SCALE: f32 = 2.0 / 16_777_215.0;

/// Bounded per-hit analog component tolerance multipliers scaled by `analog_drift` (`0.0..=1.0`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DrumHitDriftFactors {
    /// Multiplicative pitch tolerance (`1.0 ± 1.5%` at `analog_drift = 1.0`).
    pub pitch_mult: f32,
    /// Multiplicative decay tolerance (`1.0 ± 5.0%` at `analog_drift = 1.0`).
    pub decay_mult: f32,
    /// Multiplicative tone/cutoff tolerance (`1.0 ± 3.0%` at `analog_drift = 1.0`).
    pub tone_mult: f32,
    /// Multiplicative linear amplitude tolerance (`±0.35 dB` at `analog_drift = 1.0`).
    pub gain_mult: f32,
    /// Deterministic per-hit PRNG seed offset (`0` when `analog_drift == 0.0`).
    pub seed_offset: u32,
}

impl DrumHitDriftFactors {
    /// Exact neutral identity (`analog_drift = 0.0`).
    pub const UNITY: Self = Self {
        pitch_mult: 1.0,
        decay_mult: 1.0,
        tone_mult: 1.0,
        gain_mult: 1.0,
        seed_offset: 0,
    };
}

impl Default for DrumHitDriftFactors {
    fn default() -> Self {
        Self::UNITY
    }
}

#[inline]
#[must_use]
const fn splitmix64_mix(seed: u64, stream: u64) -> u64 {
    let mut z = seed.wrapping_add(stream.wrapping_mul(SPLITMIX_GAMMA));
    z = (z ^ (z >> 30)).wrapping_mul(SPLITMIX_MUL_A);
    z = (z ^ (z >> 27)).wrapping_mul(SPLITMIX_MUL_B);
    z ^ (z >> 31)
}

#[inline]
#[must_use]
const fn splitmix64_bipolar(seed: u64, stream: u64) -> f32 {
    let raw = ((splitmix64_mix(seed, stream) >> 40) & U24_MASK) as u32;
    (raw as f32) * U24_BIPOLAR_SCALE - 1.0
}

/// Seeded variant of [`compute_drum_hit_drift`]. When `user_seed == 0`, produces 0-ULP
/// identical drift factors to [`compute_drum_hit_drift`].
#[inline]
#[must_use]
pub fn compute_drum_hit_drift_seeded(
    lane_id: u32,
    user_seed: u32,
    hit_counter: &mut u32,
    analog_drift: f32,
) -> DrumHitDriftFactors {
    let drift = if analog_drift.is_finite() {
        analog_drift.clamp(0.0, 1.0)
    } else {
        0.0
    };
    if drift <= 0.0 {
        return DrumHitDriftFactors::UNITY;
    }
    *hit_counter = hit_counter.wrapping_add(1);
    let base_seed = ((u64::from(lane_id)) << 32) | u64::from(*hit_counter);
    let seed = if user_seed == 0 {
        base_seed
    } else {
        base_seed ^ splitmix64_mix(u64::from(user_seed), USER_SEED_STREAM)
    };
    let u_pitch = splitmix64_bipolar(seed, 1);
    let u_decay = splitmix64_bipolar(seed, 2);
    let u_tone = splitmix64_bipolar(seed, 3);
    let u_gain = splitmix64_bipolar(seed, 4);
    let seed_offset = (splitmix64_mix(seed, 5) as u32) | 1;
    DrumHitDriftFactors {
        pitch_mult: 1.0 + DRIFT_PITCH_TOLERANCE * drift * u_pitch,
        decay_mult: 1.0 + DRIFT_DECAY_TOLERANCE * drift * u_decay,
        tone_mult: 1.0 + DRIFT_TONE_TOLERANCE * drift * u_tone,
        gain_mult: crate::fast_math::db_to_linear(DRIFT_GAIN_DB_TOLERANCE * drift * u_gain),
        seed_offset,
    }
}

/// Advances `hit_counter` when `analog_drift > 0.0` and returns deterministic bounded
/// component tolerances (`pitch ±1.5%`, `decay ±5.0%`, `tone/cutoff ±3.0%`, `gain ±0.35 dB`).
///
/// At `analog_drift <= 0.0`, returns [`DrumHitDriftFactors::UNITY`] without mutating `hit_counter`.
#[inline]
#[must_use]
pub fn compute_drum_hit_drift(
    lane_id: u32,
    hit_counter: &mut u32,
    analog_drift: f32,
) -> DrumHitDriftFactors {
    compute_drum_hit_drift_seeded(lane_id, 0, hit_counter, analog_drift)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DrumModel {
    Kick = 0,
    Snare = 1,
    ClosedHat = 2,
    OpenHat = 3,
    Clap = 4,
    Crash = 5,
    Ride = 6,
    Cowbell = 7,
    Tom = 8,
    Conga = 9,
    Bongo = 10,
    Shaker = 11,
    Guiro = 12,
    Tambourine = 13,
}

impl DrumModel {
    /// Total number of synthesized drum models (`0..=13`).
    pub const COUNT: usize = 14;

    /// Ordered list of all 14 synthesized drum models.
    pub const ALL: [Self; Self::COUNT] = [
        Self::Kick,
        Self::Snare,
        Self::ClosedHat,
        Self::OpenHat,
        Self::Clap,
        Self::Crash,
        Self::Ride,
        Self::Cowbell,
        Self::Tom,
        Self::Conga,
        Self::Bongo,
        Self::Shaker,
        Self::Guiro,
        Self::Tambourine,
    ];

    /// Canonical identifier of this drum model.
    #[inline]
    #[must_use]
    pub const fn tag(self) -> &'static str {
        match self {
            Self::Kick => "kick",
            Self::Snare => "snare",
            Self::ClosedHat => "hat_closed",
            Self::OpenHat => "hat_open",
            Self::Clap => "clap",
            Self::Crash => "crash",
            Self::Ride => "ride",
            Self::Cowbell => "cowbell",
            Self::Tom => "tom",
            Self::Conga => "conga",
            Self::Bongo => "bongo",
            Self::Shaker => "shaker",
            Self::Guiro => "guiro",
            Self::Tambourine => "tambourine",
        }
    }

    #[inline]
    #[must_use]
    pub const fn from_f32(val: f32) -> Self {
        match (val + 0.5) as u8 {
            1 => Self::Snare,
            2 => Self::ClosedHat,
            3 => Self::OpenHat,
            4 => Self::Clap,
            5 => Self::Crash,
            6 => Self::Ride,
            7 => Self::Cowbell,
            8 => Self::Tom,
            9 => Self::Conga,
            10 => Self::Bongo,
            11 => Self::Shaker,
            12 => Self::Guiro,
            13 => Self::Tambourine,
            _ => Self::Kick,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct DrumPadDefaults {
    pub model: DrumModel,
    pub pitch: f32,
    pub decay: f32,
}

impl DrumPadDefaults {
    #[must_use]
    const fn new(model: DrumModel, pitch: f32, decay: f32) -> Self {
        Self {
            model,
            pitch,
            decay,
        }
    }
}

pub const DEFAULT_PADS: [DrumPadDefaults; 16] = [
    DrumPadDefaults::new(DrumModel::Kick, 0.5, 0.5),
    DrumPadDefaults::new(DrumModel::Snare, 0.5, 0.5),
    DrumPadDefaults::new(DrumModel::ClosedHat, 0.5, 0.5),
    DrumPadDefaults::new(DrumModel::OpenHat, 0.5, 0.5),
    DrumPadDefaults::new(DrumModel::Clap, 0.5, 0.5),
    DrumPadDefaults::new(DrumModel::Crash, 0.5, 0.5),
    DrumPadDefaults::new(DrumModel::Ride, 0.5, 0.5),
    DrumPadDefaults::new(DrumModel::Cowbell, 0.5, 0.5),
    DrumPadDefaults::new(DrumModel::Tom, 0.85, 0.5),
    DrumPadDefaults::new(DrumModel::Tom, 0.55, 0.5),
    DrumPadDefaults::new(DrumModel::Tom, 0.28, 0.5),
    DrumPadDefaults::new(DrumModel::Conga, 0.55, 0.5),
    DrumPadDefaults::new(DrumModel::Bongo, 0.62, 0.45),
    DrumPadDefaults::new(DrumModel::Shaker, 0.50, 0.5),
    DrumPadDefaults::new(DrumModel::Tambourine, 0.65, 0.45),
    DrumPadDefaults::new(DrumModel::Guiro, 0.50, 0.5),
];

#[derive(Debug, Clone)]
pub enum DrumVoice {
    Kick(KickSynth),
    Snare(SnareSynth),
    Hat(HatSynth),
    Tom(TomSynth),
    HandDrum(HandDrumSynth),
    Clap(ClapSynth),
    Crash(CrashSynth),
    Ride(RideSynth),
    Cowbell(CowbellSynth),
    ShakerGuiro(ShakerGuiroSynth),
    Tambourine(TambourineSynth),
}

impl DrumVoice {
    #[inline]
    #[must_use]
    pub fn new(model: DrumModel, sample_rate: f32) -> Self {
        match model {
            DrumModel::Kick => Self::Kick(KickSynth::new(sample_rate)),
            DrumModel::Snare => Self::Snare(SnareSynth::new(sample_rate)),
            DrumModel::ClosedHat => Self::Hat(HatSynth::new(sample_rate, true)),
            DrumModel::OpenHat => Self::Hat(HatSynth::new(sample_rate, false)),
            DrumModel::Clap => Self::Clap(ClapSynth::new(sample_rate)),
            DrumModel::Crash => Self::Crash(CrashSynth::new(sample_rate)),
            DrumModel::Ride => Self::Ride(RideSynth::new(sample_rate)),
            DrumModel::Cowbell => Self::Cowbell(CowbellSynth::new(sample_rate)),
            DrumModel::Tom => Self::Tom(TomSynth::new(sample_rate)),
            DrumModel::Conga => Self::HandDrum(HandDrumSynth::new(sample_rate, false)),
            DrumModel::Bongo => Self::HandDrum(HandDrumSynth::new(sample_rate, true)),
            DrumModel::Shaker => Self::ShakerGuiro(ShakerGuiroSynth::new(sample_rate, false)),
            DrumModel::Guiro => Self::ShakerGuiro(ShakerGuiroSynth::new(sample_rate, true)),
            DrumModel::Tambourine => Self::Tambourine(TambourineSynth::new(sample_rate)),
        }
    }

    #[inline]
    pub const fn set_noise_seed(&mut self, seed: u32) {
        match self {
            Self::Kick(s) => s.noise.set_seed(seed),
            Self::Snare(s) => s.noise.set_seed(seed),
            Self::Hat(s) => s.noise.set_seed(seed),
            Self::Tom(s) => s.noise.set_seed(seed),
            Self::HandDrum(s) => s.noise.set_seed(seed),
            Self::Clap(s) => s.noise.set_seed(seed),
            Self::Crash(s) => s.noise.set_seed(seed),
            Self::Ride(s) => s.noise.set_seed(seed),
            Self::Cowbell(s) => s.noise.set_seed(seed),
            Self::ShakerGuiro(s) => s.noise.set_seed(seed),
            Self::Tambourine(s) => s.noise.set_seed(seed),
        }
    }

    #[inline]
    pub fn trigger(&mut self) {
        match self {
            Self::Kick(s) => s.trigger(),
            Self::Snare(s) => s.trigger(),
            Self::Hat(s) => s.trigger(),
            Self::Tom(s) => s.trigger(),
            Self::HandDrum(s) => s.trigger(),
            Self::Clap(s) => s.trigger(),
            Self::Crash(s) => s.trigger(),
            Self::Ride(s) => s.trigger(),
            Self::Cowbell(s) => s.trigger(),
            Self::ShakerGuiro(s) => s.trigger(),
            Self::Tambourine(s) => s.trigger(),
        }
    }

    #[inline]
    pub fn process(
        &mut self,
        pitch: f32,
        decay: f32,
        master_factor: f32,
        fine_factor: f32,
        snap: f32,
        tone: f32,
    ) -> f32 {
        match self {
            Self::Kick(s) => {
                s.process_with_tone(pitch, decay, master_factor, fine_factor, snap, tone)
            }
            Self::Snare(s) => s.process(pitch, decay, master_factor, fine_factor, snap, tone),
            Self::Hat(s) => s.process_with_tone(pitch, decay, snap, tone),
            Self::Tom(s) => {
                s.process_with_tone(pitch, decay, master_factor, fine_factor, snap, tone)
            }
            Self::HandDrum(s) => {
                s.process_with_tone(pitch, decay, master_factor, fine_factor, snap, tone)
            }
            Self::Clap(s) => s.process_with_tone(pitch, decay, master_factor, fine_factor, tone),
            Self::Crash(s) => s.process_with_tone(pitch, decay, master_factor, fine_factor, tone),
            Self::Ride(s) => s.process_with_tone(pitch, decay, master_factor, fine_factor, tone),
            Self::Cowbell(s) => s.process_with_tone(pitch, decay, master_factor, fine_factor, tone),
            Self::ShakerGuiro(s) => {
                s.process_with_tone((pitch, decay, master_factor, fine_factor, snap, tone))
            }
            Self::Tambourine(s) => {
                s.process_with_tone((pitch, decay, master_factor, fine_factor, snap, tone))
            }
        }
    }

    #[inline]
    #[must_use]
    pub const fn amp_env(&self) -> &LiteEnvelope {
        match self {
            Self::Kick(s) => &s.amp_env,
            Self::Snare(s) => &s.amp_env,
            Self::Hat(s) => &s.amp_env,
            Self::Tom(s) => &s.amp_env,
            Self::HandDrum(s) => &s.amp_env,
            Self::Clap(s) => &s.amp_env,
            Self::Crash(s) => &s.amp_env,
            Self::Ride(s) => &s.amp_env,
            Self::Cowbell(s) => &s.amp_env,
            Self::ShakerGuiro(s) => &s.amp_env,
            Self::Tambourine(s) => &s.amp_env,
        }
    }

    #[inline]
    #[must_use]
    pub const fn is_idle(&self) -> bool {
        self.amp_env().is_idle()
    }

    /// Chokes the voice with the envelope's 10 ms fast fade instead of cutting mid-sample.
    #[inline]
    pub fn choke(&mut self, sample_rate: f32) {
        match self {
            Self::Kick(s) => s.amp_env.force_release_fast(sample_rate),
            Self::Snare(s) => {
                s.amp_env.force_release_fast(sample_rate);
                s.noise_env.force_release_fast(sample_rate);
                s.pitch_env.force_release_fast(sample_rate);
            }
            Self::Hat(s) => s.amp_env.force_release_fast(sample_rate),
            Self::Tom(s) => s.amp_env.force_release_fast(sample_rate),
            Self::HandDrum(s) => s.amp_env.force_release_fast(sample_rate),
            Self::Clap(s) => s.amp_env.force_release_fast(sample_rate),
            Self::Crash(s) => s.amp_env.force_release_fast(sample_rate),
            Self::Ride(s) => s.amp_env.force_release_fast(sample_rate),
            Self::Cowbell(s) => s.amp_env.force_release_fast(sample_rate),
            Self::ShakerGuiro(s) => s.amp_env.force_release_fast(sample_rate),
            Self::Tambourine(s) => {
                s.amp_env.force_release_fast(sample_rate);
                s.frame_env.force_release_fast(sample_rate);
            }
        }
    }
}

#[cfg(test)]
mod tests;
