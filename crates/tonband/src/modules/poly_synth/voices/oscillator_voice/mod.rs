#[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
use wide::f32x8;

use super::super::patch::PolySynthPatch;
#[cfg(test)]
use super::super::voice::Voice;
use crate::fast_math::FastMathExt;

pub(crate) mod filter;
mod piano_strings;
pub mod render;
mod sax_reed;
pub(crate) mod slop;
pub(crate) mod sub_oscillators;
pub(crate) mod sync_fm;
mod upright_strings;
mod waveforms;

pub use filter::{OversampleGateState, PolySynthFilterType, VoiceOversampler2x, VoiceSvfState};
pub use slop::VoiceSlopSeeds;
pub use sub_oscillators::UnisonMode;
pub use sync_fm::HardSyncState;

/// Drive applied to the filtered voice signal before the soft-clip waveshaper.
/// Kept gentle (`1.25`) so post-filter saturation warms the tone without regenerating
/// harsh odd harmonics above the low-pass filter cutoff.
pub(super) const VOICE_SATURATION_DRIVE: f32 = 1.25;

/// Linear makeup gain applied after the drive + soft-clip stage.
pub(super) const VOICE_SATURATION_MAKEUP: f32 = 0.84;

/// Gentle post-filter saturation drive for warm/acoustic patches so SVF low-pass remains clean.
pub(super) const ACOUSTIC_SATURATION_DRIVE: f32 = 1.15;

/// Linear makeup gain for warm/acoustic patches.
pub(super) const ACOUSTIC_SATURATION_MAKEUP: f32 = 0.88;

/// Input scaling into the per-voice soft-clip waveshaper (compensated on the way out).
///
/// [`crate::dsp::soft_clip`] is linear only up to `0.9`, but a single filtered oscillator
/// already peaks near `1.0`, so driving it in at unity squashed the top of every cycle and
/// added a `-14 dB` third harmonic plus odd partials up to the 29th on a plain sine (a
/// buzzy, "digital crackle" on every chord). Halving the input keeps a full-scale voice
/// (`|x| * drive <= 1.8`) inside the linear region; only resonant SVF overshoots are tamed.
pub(super) const VOICE_SATURATION_INPUT_HEADROOM: f32 = 0.5;

/// Reciprocal of [`VOICE_SATURATION_INPUT_HEADROOM`] restoring unity gain in the linear region.
pub(super) const VOICE_SATURATION_OUTPUT_COMPENSATION: f32 = 1.0 / VOICE_SATURATION_INPUT_HEADROOM;

/// Input scaling into the soft-clip waveshaper for `PolySynthPatch::Pulse` so zero-DC asymmetric
/// PWM (`±1.98` peak at extreme duty cycles) stays inside the `0.9` linear region without DC rectification.
pub(super) const PULSE_SATURATION_INPUT_HEADROOM: f32 = 0.35;
pub(super) const PULSE_SATURATION_OUTPUT_COMPENSATION: f32 = 1.0 / PULSE_SATURATION_INPUT_HEADROOM;

/// Period modulus (in fundamental cycles) for unwrapped continuous phase `cont_phase`.
const CONT_PHASE_MODULUS_F32: f32 = 2048.0;

/// Phase (in Q11.53 fixed-point cycles) of every oscillator of a freshly constructed voice.
const NOTE_ON_PHASE_Q53: u64 = 0;

/// Pivot pitch (C4, MIDI 60) of filter and amp-decay keyboard tracking: notes here are unscaled.
const KEYTRACK_REFERENCE_HZ: f32 = 261.625_55;

/// Ratio grid (steps per unit ratio) on which `cont_phase * ratio` is periodic modulo the wrap.
pub(super) const DYADIC_RATIO_STEPS: f32 = CONT_PHASE_MODULUS_F32;

/// Number of samples per 8-sample sub-block (both SIMD and scalar `embedded-dsp`).
pub(super) const SUBBLOCK_SAMPLES: usize = 8;

#[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
pub(super) const SIMD_BLOCK_SAMPLES: usize = SUBBLOCK_SAMPLES;

const Q53_FRAC_TO_24BIT_SHIFT: u32 = 29;
const Q53_FRAC_24BIT_MASK: u64 = 0x00FF_FFFF;
const INV_24BIT_SCALE: f32 = 1.0 / 16_777_216.0;
const Q53_HI_SCALE_F32: f32 = 1.0 / 2_097_152.0;
const Q53_LO_SCALE_F32: f32 = 1.0 / 35_184_372_088_832.0;

/// Rounds a partial or detune ratio to the nearest multiple of `1 / CONT_PHASE_MODULUS`.
///
/// `cont_phase` wraps every `2048` cycles; `cont_phase * ratio` only stays
/// continuous across that wrap when `ratio * 2048` is an integer. Any other ratio
/// clicks once per wrap (every ~1 s at C7, ~8 s at C4). Rounding moves a ratio by at most
/// `0.5 / 2048` (under 0.5 cent for every partial).
pub(super) const fn dyadic_ratio(ratio: f32) -> f32 {
    ((ratio * DYADIC_RATIO_STEPS + 0.5) as i32) as f32 / DYADIC_RATIO_STEPS
}

/// Converts a finite `f32` cycle count or cycle increment into branchless Q11.53 fixed-point `u64`.
///
/// Top 11 bits encode cycle index `0..2048` and bottom 53 bits encode fractional cycle phase via
/// IEEE-754 bit extraction (`0` `f64`, `0` `floor`, `0` `__aeabi_*` calls).
#[inline(always)]
#[must_use]
pub const fn cycles_f32_to_q11_53(cycles: f32) -> u64 {
    const F32_SIGN_BIT: u32 = 0x8000_0000;
    const F32_EXP_MASK: u32 = 0xFF;
    const F32_MANTISSA_BITS: u32 = 23;
    const F32_MANTISSA_MASK: u32 = 0x007F_FFFF;
    const F32_IMPLICIT_ONE: u32 = 0x0080_0000;
    const F32_Q53_EXP_BIAS: i32 = 150 - 53;

    let bits = cycles.to_bits();
    let exp = ((bits >> F32_MANTISSA_BITS) & F32_EXP_MASK) as i32;
    if exp == 0 || exp == (F32_EXP_MASK as i32) {
        return 0;
    }
    let mant = ((bits & F32_MANTISSA_MASK) | F32_IMPLICIT_ONE) as u64;
    let shift = exp - F32_Q53_EXP_BIAS;
    let mag = if shift >= 64 {
        0
    } else if shift >= 0 {
        mant << (shift as u32)
    } else if shift > -64 {
        let rshift = (-shift) as u32;
        (mant + (1_u64 << (rshift - 1))) >> rshift
    } else {
        0
    };
    if (bits & F32_SIGN_BIT) != 0 {
        mag.wrapping_neg()
    } else {
        mag
    }
}

/// Converts a finite `f64` cycle offset into Q11.53 fixed-point `u64` via IEEE-754 bit extraction
/// (`0` Cortex-M33 `__aeabi_d*` soft-float calls).
#[inline(always)]
#[must_use]
pub const fn cycles_f64_to_q11_53(cycles: f64) -> u64 {
    const F64_SIGN_BIT: u64 = 1_u64 << 63;
    const F64_EXP_SHIFT: u32 = 52;
    const F64_EXP_MASK: u64 = 0x7FF;
    const F64_MANT_MASK: u64 = 0x000F_FFFF_FFFF_FFFF;
    const F64_IMPLICIT_ONE: u64 = 0x0010_0000_0000_0000;
    const F64_Q53_EXP_BIAS: i32 = 1075 - 53;

    let bits = cycles.to_bits();
    let exp = ((bits >> F64_EXP_SHIFT) & F64_EXP_MASK) as i32;
    if exp == 0 || exp == (F64_EXP_MASK as i32) {
        return 0;
    }
    let mant = (bits & F64_MANT_MASK) | F64_IMPLICIT_ONE;
    let shift = exp - F64_Q53_EXP_BIAS;
    let mag = if shift >= 64 {
        0
    } else if shift >= 0 {
        mant << (shift as u32)
    } else if shift > -64 {
        let rshift = (-shift) as u32;
        (mant + (1_u64 << (rshift - 1))) >> rshift
    } else {
        0
    };
    if (bits & F64_SIGN_BIT) != 0 {
        mag.wrapping_neg()
    } else {
        mag
    }
}

/// Extracts the `[0.0, 1.0)` fractional cycle of Q11.53 `phase` with full 24-bit `f32` mantissa
/// precision even near cycle `2048` (`0` `f64`, `0` `floor`).
#[inline(always)]
#[must_use]
pub(super) const fn cont_phase_frac_f32(phase: u64) -> f32 {
    (((phase >> Q53_FRAC_TO_24BIT_SHIFT) & Q53_FRAC_24BIT_MASK) as u32) as f32 * INV_24BIT_SCALE
}

/// Converts Q11.53 `phase` into uncentered `[0.0, 2048.0)` `f32` cycles for unit tests.
#[cfg(test)]
#[inline(always)]
#[must_use]
pub(super) const fn uncentered_cont_phase_f32(phase: u64) -> f32 {
    let hi = ((phase >> 32) as u32) as f32 * Q53_HI_SCALE_F32;
    let lo = (((phase as u32) >> 8) & 0x00FF_FFFF) as f32 * Q53_LO_SCALE_F32;
    hi + lo
}

/// Returns `phase` as this sample's `[0.0, 2048.0)` oscillator phase, then advances by `increment`.
#[cfg(test)]
pub(super) const fn advance_cont_phase(phase: &mut u64, increment: f32) -> f32 {
    let current = uncentered_cont_phase_f32(*phase);
    *phase = phase.wrapping_add(cycles_f32_to_q11_53(increment));
    current
}

/// Centers Q11.53 `[0, 2048)` phase into `[-1024.0, 1024.0)` via two's-complement `i32` + `u32`
/// decomposition so dyadic (`k / 2048`) partials retain full mantissa precision across the
/// `2048 -> 0` wrap boundary with zero `f64` and zero `__aeabi_l2f` calls.
#[inline(always)]
#[must_use]
pub(super) const fn centered_cont_phase_f32(phase: u64) -> f32 {
    let hi = ((phase >> 32) as i32) as f32 * Q53_HI_SCALE_F32;
    let lo = (((phase as u32) >> 8) & 0x00FF_FFFF) as f32 * Q53_LO_SCALE_F32;
    hi + lo
}

/// Returns `(cont_phase_f32, exact_frac_f32)` for this sample, then advances Q11.53 `phase`.
#[inline(always)]
pub(super) const fn advance_cont_phase_q53(phase: &mut u64, increment: f32) -> (f32, f32) {
    let cont = centered_cont_phase_f32(*phase);
    let frac = cont_phase_frac_f32(*phase);
    *phase = phase.wrapping_add(cycles_f32_to_q11_53(increment));
    (cont, frac)
}

/// Legacy `f64` helper retained strictly under `#[cfg(all(test, feature = "simd", not(feature = "embedded-dsp")))]` for `piano_strings` unit tests.
#[cfg(all(test, feature = "simd", not(feature = "embedded-dsp")))]
#[inline(always)]
pub(super) fn advance_cont_phase_precise(phase: &mut f64, increment: f64) -> (f32, f32) {
    let q53 = cycles_f64_to_q11_53(*phase);
    let cont = centered_cont_phase_f32(q53);
    let frac = cont_phase_frac_f32(q53);
    let next = *phase + increment;
    *phase = next - libm::floor(next * (1.0 / 2048.0)) * 2048.0;
    (cont, frac)
}

/// Advances Q11.53 `phase` across an 8-sample scalar sub-block, returning `(cont_phases, wrapped_frac_phases)`
/// with full 24-bit fractional precision and zero `f64`.
#[cfg(any(test, feature = "embedded-dsp", not(feature = "simd")))]
#[inline(always)]
pub(super) fn advance_cont_phase_scalar_block_8(
    phase: &mut u64,
    increment: f32,
) -> ([f32; SUBBLOCK_SAMPLES], [f32; SUBBLOCK_SAMPLES]) {
    let c0 = centered_cont_phase_f32(*phase);
    let f0 = cont_phase_frac_f32(*phase);
    let mut cont = [0.0_f32; SUBBLOCK_SAMPLES];
    let mut frac = [0.0_f32; SUBBLOCK_SAMPLES];
    for lane in 0..SUBBLOCK_SAMPLES {
        let step = (lane as f32) * increment;
        cont[lane] = c0 + step;
        let raw_f = f0 + step;
        frac[lane] = if (0.0..1.0).contains(&raw_f) {
            raw_f
        } else if (1.0..2.0).contains(&raw_f) {
            raw_f - 1.0
        } else {
            raw_f - raw_f.fast_floor()
        };
    }
    *phase = phase.wrapping_add(cycles_f32_to_q11_53(increment).wrapping_shl(3));
    (cont, frac)
}

/// Sample offsets of the SIMD lanes within one 8-sample block.
#[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
const SIMD_LANE_OFFSETS: [f32; SIMD_BLOCK_SAMPLES] = [0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0];

/// Returns `(cont_phases, wrapped_frac_phases)` for the next 8-sample block, preserving Q11.53
/// fractional precision in `wrapped_frac_phases` without `CONT_PHASE_MODULUS` mantissa loss.
#[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
#[inline(always)]
pub(super) fn advance_cont_phase_block_q53(phase: &mut u64, increment: f32) -> (f32x8, f32x8) {
    let step_vec = f32x8::from_array(SIMD_LANE_OFFSETS) * f32x8::splat(increment);
    let cont = f32x8::splat(centered_cont_phase_f32(*phase)) + step_vec;
    let frac0 = cont_phase_frac_f32(*phase);
    let raw_frac = f32x8::splat(frac0) + step_vec;
    let frac = raw_frac - crate::fast_math::fast_floor_f32x8(raw_frac);
    *phase = phase.wrapping_add(cycles_f32_to_q11_53(increment).wrapping_shl(3));
    (cont, frac)
}

/// Legacy `f64` block helper retained strictly under `#[cfg(test)]` for `piano_strings` unit tests.
#[cfg(all(test, feature = "simd", not(feature = "embedded-dsp")))]
#[inline(always)]
pub(super) fn advance_cont_phase_block_precise(phase: &mut f64, increment: f32) -> (f32x8, f32x8) {
    let mut q53 = cycles_f64_to_q11_53(*phase);
    let out = advance_cont_phase_block_q53(&mut q53, increment);
    let next = *phase + f64::from(increment) * (SIMD_BLOCK_SAMPLES as f64);
    *phase = next - libm::floor(next * (1.0 / 2048.0)) * 2048.0;
    out
}

/// Vibrato depths at or below this are treated as off (inaudible, saves the per-sample math).
const VIBRATO_MIN_DEPTH_SEMITONES: f32 = 1e-4;
/// Scales note frequency into a per-pitch vibrato phase seed (decorrelates chord voices).
const VIBRATO_PHASE_SEED_SCALE: f32 = 0.0173;
/// Default decay/release tension curve matching `LiteEnvelope`'s exponential slope.
const DEFAULT_AMP_DECAY_RELEASE_CURVE: f32 = -0.5;
/// Epsilon for detecting non-default amplitude envelope tension curves.
const AMP_CURVE_DEFAULT_EPSILON: f32 = 1e-4;

// Physical Modeling Inharmonic Multipliers & Constants
pub(super) const GUITAR_R2: f32 = dyadic_ratio(2.0008);
pub(super) const GUITAR_R3: f32 = dyadic_ratio(3.0027);
pub(super) const GUITAR_R4: f32 = dyadic_ratio(4.0064);
pub(super) const GUITAR_R5: f32 = dyadic_ratio(5.0125);
pub(super) const GUITAR_R6: f32 = dyadic_ratio(6.0216);
pub(super) const GUITAR_R7: f32 = dyadic_ratio(7.0343);

/// A subtractive/physical-modeling synthesis voice with independent Amp, Filter (DAHDSR), and Pitch envelopes.
#[derive(Debug)]
pub struct OscillatorVoice {
    pub phase: f32,
    /// Branchless Q11.53 fixed-point continuous phase (top 11 bits = cycle `0..2048`, bottom 53 bits = fractional cycle).
    pub cont_phase: u64,
    pub base_phase_inc: f32,
    pub phase_inc: f32,
    pub velocity: f32,
    pub waveform: PolySynthPatch, // reusing enum for shape
    // ADSR
    pub envelope: crate::dsp::envelope::LiteEnvelope,
    pub amp_curve_envelope: crate::dsp::envelope_dahdsr::DahdsrEnvelope,
    // Params
    pub attack: f32,
    pub hold: f32,
    pub decay: f32,
    pub sustain: f32,
    pub release: f32,
    pub attack_curve: f32,
    pub decay_curve: f32,
    pub release_curve: f32,
    pub filter_attack: f32,
    pub filter_hold: f32,
    pub has_custom_filter_hold: bool,
    pub filter_decay: f32,
    pub filter_sustain: f32,
    pub filter_release: f32,
    pub has_custom_filter_adsr: bool,
    pub filter_attack_curve: f32,
    pub filter_decay_curve: f32,
    pub filter_release_curve: f32,
    pub filter_env_amount: f32,
    pub filter_keytrack: f32,
    /// Amp-decay keyboard tracking exponent `k`: decay time scales by `(f / C4)^-k`.
    pub decay_keytrack: f32,
    pub filter_type: PolySynthFilterType,
    pub velocity_matrix: crate::dsp::velocity_matrix::VelocityMatrix,
    pub vel_mod: crate::dsp::velocity_matrix::EvaluatedVelocityMod,
    pub pitch_attack: f32,
    pub pitch_decay: f32,
    pub pitch_sustain: f32,
    pub pitch_release: f32,
    pub pitch_env_amount: f32,
    pub timbre: f32,
    pub mpe_timbre: f32,
    pub filter_envelope: crate::dsp::envelope_dahdsr::DahdsrEnvelope,
    pub pitch_envelope: crate::dsp::envelope::LiteEnvelope,
    pub is_fast_release: bool,
    pub unison: f32,
    pub unison_mode: UnisonMode,
    pub pressure: f32,
    pub timbre_smoother: crate::graph::GraphParameterSmoother,
    pub unison_smoother: crate::graph::GraphParameterSmoother,
    pub pressure_smoother: crate::graph::GraphParameterSmoother,
    pub sample_rate_inv: f32,
    pub trigger_abs_sample: i64,
    // Dual Osc
    pub waveform_secondary: Option<PolySynthPatch>,
    pub osc_mix: f32,
    pub osc_detune: f32,
    pub osc_mix_smoother: crate::graph::GraphParameterSmoother,
    pub osc_detune_smoother: crate::graph::GraphParameterSmoother,
    /// Free-running phases of the secondary oscillator and the unison copies.
    pub(crate) sub_phases: sub_oscillators::SubOscillatorPhases,
    // Filter & Color
    pub color: f32,
    pub cutoff: f32,
    pub resonance: f32,
    pub svf_state: VoiceSvfState,
    /// Right-channel filter state used when true stereo unison (`unison > 0 && spread > 0`) is active.
    pub svf_state_r: VoiceSvfState,
    /// Previous pre-filter input sample (`x[n-1]`) used to DC-prime 2× polyphase transitions (Left/Mono).
    pub prev_filter_input: f32,
    /// Previous pre-filter input sample (`x_r[n-1]`) used to DC-prime 2× polyphase transitions (Right).
    pub prev_filter_input_r: f32,
    /// Previous post-filter saturated output sample (`y[n-1]`) for click-free DC priming (Left/Mono).
    pub prev_filter_output: f32,
    /// Previous post-filter saturated output sample (`y_r[n-1]`) for click-free DC priming (Right).
    pub prev_filter_output_r: f32,
    /// Active 1×/2× oversampling gate state for hysteresis and 8-sample transition crossfading.
    pub oversample_gate_state: OversampleGateState,
    /// Zero-allocation 16th-order Cauer elliptic half-band 2× oversampler state (Left/Mono).
    pub oversampler_l: VoiceOversampler2x,
    /// Zero-allocation 16th-order Cauer elliptic half-band 2× oversampler state (Right, stereo unison).
    pub oversampler_r: VoiceOversampler2x,
    // MPE Routing
    /// The `mpe_bend_range`.
    pub mpe_bend_range: f32,
    /// `_pressure_to_gain` module.
    pub mod_pressure_to_gain: f32,
    /// `_pressure_to_cutoff` module.
    pub mod_pressure_to_cutoff: f32,
    /// `_timbre_to_cutoff` module.
    pub mod_timbre_to_cutoff: f32,
    /// The `cutoff_idx`.
    pub cutoff_idx: Option<usize>,
    pub cutoff_queried: bool,
    /// Glide value (portamento) rate (0.0 to 1.0).
    pub glide: f32,
    /// Target phase increment to glide toward.
    pub target_phase_inc: f32,
    /// Per-note MPE pitch-bend ratio (multiplicative, `1.0` = no bend).
    pub pitch_bend_ratio: f32,
    /// Pitch vibrato rate in Hz (`0.0` = off).
    pub vibrato_rate: f32,
    /// Pitch vibrato peak deviation in semitones (`0.0` = off).
    pub vibrato_depth: f32,
    /// Vibrato fade-in time after note onset in seconds.
    pub vibrato_delay: f32,
    /// Physical-model pitch tension/scoop drift depth (`0.0` = off, `1.0` = default).
    pub pitch_drift: f32,
    /// Stereo spread (`0.0..=1.0`) scaling per-voice stereo unison pan angles.
    pub stereo_spread: f32,
    /// Per-voice deterministic analog component slop (`0.0..=1.0`).
    pub slop: f32,
    /// Seeded bipolar slop tolerances for this voice slot and note trigger.
    pub slop_seeds: VoiceSlopSeeds,
    /// `PolyBLEP` hard oscillator sync depth (`0.0..=1.0`).
    pub osc_sync: f32,
    /// Master/slave phase and 2-sample `PolyBLEP` state for `osc_sync`.
    pub sync_state: HardSyncState,
    /// Linear sinusoidal cross-modulation FM depth (`0.0..=1.0`).
    pub fm_amount: f32,
    /// Fixed-size onset partial weight and 8-sample multiplicative decay cache for `#piano`.
    piano_cache: piano_strings::PianoPartialCache,
}
impl OscillatorVoice {
    #[inline]
    #[must_use]
    fn triggered_lite_env() -> crate::dsp::envelope::LiteEnvelope {
        let mut e = crate::dsp::envelope::LiteEnvelope::default();
        e.trigger();
        e
    }

    #[inline]
    #[must_use]
    fn triggered_dahdsr_env() -> crate::dsp::envelope_dahdsr::DahdsrEnvelope {
        let mut e = crate::dsp::envelope_dahdsr::DahdsrEnvelope::default();
        e.trigger();
        e
    }

    /// Creates a new `OscillatorVoice`.
    #[must_use]
    pub fn new(patch: PolySynthPatch, freq: f32, velocity: f32, sample_rate: f32) -> Self {
        let sample_rate_inv = 1.0 / sample_rate;
        let phase_inc = freq * sample_rate_inv;
        let velocity_matrix = crate::dsp::velocity_matrix::VelocityMatrix::default_synth();
        let vel_mod = velocity_matrix.evaluate_midi_velocity(velocity);
        Self {
            phase: 0.0,
            cont_phase: NOTE_ON_PHASE_Q53,
            base_phase_inc: phase_inc,
            phase_inc,
            velocity,
            waveform: patch,
            envelope: Self::triggered_lite_env(),
            amp_curve_envelope: Self::triggered_dahdsr_env(),
            attack: patch.default_attack(),
            hold: 0.0,
            decay: patch.default_decay(),
            sustain: patch.default_sustain(),
            release: patch.default_release(),
            attack_curve: 0.0,
            decay_curve: DEFAULT_AMP_DECAY_RELEASE_CURVE,
            release_curve: DEFAULT_AMP_DECAY_RELEASE_CURVE,
            filter_attack: 0.1,
            filter_hold: 0.0,
            has_custom_filter_hold: false,
            filter_decay: 0.2,
            filter_sustain: 0.8,
            filter_release: 0.5,
            has_custom_filter_adsr: false,
            filter_attack_curve: 0.0,
            filter_decay_curve: -3.5,
            filter_release_curve: -3.5,
            filter_env_amount: 0.0,
            filter_keytrack: 0.5,
            decay_keytrack: 0.0,
            filter_type: PolySynthFilterType::SvfLp,
            velocity_matrix,
            vel_mod,
            pitch_attack: crate::modules::poly_synth::state::DEFAULT_PITCH_ATTACK_SECS,
            pitch_decay: 0.1,
            pitch_sustain: 0.0,
            pitch_release: 0.1,
            pitch_env_amount: 0.0,
            timbre: 0.0,
            mpe_timbre: 0.0,
            unison: 0.0,
            unison_mode: UnisonMode::effective(patch, UnisonMode::VintageEnsemble),
            pressure: 0.0,
            filter_envelope: Self::triggered_dahdsr_env(),
            pitch_envelope: Self::triggered_lite_env(),
            is_fast_release: false,
            timbre_smoother: crate::graph::GraphParameterSmoother::new(0.0),
            unison_smoother: crate::graph::GraphParameterSmoother::new(0.0),
            pressure_smoother: crate::graph::GraphParameterSmoother::new(0.0),
            sample_rate_inv,
            trigger_abs_sample: 0,
            color: 0.0,
            cutoff: patch.default_acoustic_cutoff(),
            resonance: 0.0,
            waveform_secondary: None,
            osc_mix: 0.0,
            osc_detune: 0.0,
            osc_mix_smoother: crate::graph::GraphParameterSmoother::new(0.0),
            osc_detune_smoother: crate::graph::GraphParameterSmoother::new(0.0),
            sub_phases: sub_oscillators::SubOscillatorPhases::new(phase_inc, NOTE_ON_PHASE_Q53),
            svf_state: VoiceSvfState::default(),
            svf_state_r: VoiceSvfState::default(),
            prev_filter_input: 0.0,
            prev_filter_input_r: 0.0,
            prev_filter_output: 0.0,
            prev_filter_output_r: 0.0,
            oversample_gate_state: OversampleGateState::Uninitialized,
            oversampler_l: VoiceOversampler2x::new(),
            oversampler_r: VoiceOversampler2x::new(),
            mpe_bend_range: 48.0,
            mod_pressure_to_gain: 0.0,
            mod_pressure_to_cutoff: 0.0,
            mod_timbre_to_cutoff: 0.0,
            cutoff_idx: None,
            cutoff_queried: false,
            glide: 0.0,
            target_phase_inc: phase_inc,
            pitch_bend_ratio: 1.0,
            vibrato_rate: 0.0,
            vibrato_depth: 0.0,
            vibrato_delay: 0.0,
            pitch_drift: 1.0,
            stereo_spread: 1.0,
            slop: 0.0,
            slop_seeds: VoiceSlopSeeds::ZERO,
            osc_sync: 0.0,
            sync_state: HardSyncState::default(),
            fm_amount: 0.0,
            piano_cache: piano_strings::PianoPartialCache::default(),
        }
    }

    /// Seeds deterministic per-voice-slot and note-trigger-index analog tolerances (`slop`).
    #[inline]
    pub const fn apply_slop_seed(&mut self, slot_idx: u32, trigger_idx: u32) {
        self.slop_seeds = VoiceSlopSeeds::from_slot_and_trigger(slot_idx, trigger_idx);
    }

    /// Returns the active unison voicing (`#supersaw` automatically selects [`UnisonMode::FestivalSupersaw`]).
    #[inline]
    #[must_use]
    pub const fn effective_unison_mode(&self) -> UnisonMode {
        UnisonMode::effective(self.waveform, self.unison_mode)
    }

    /// Rescales voice pitch increments and rate-dependent DSP state on a live sample-rate hot-swap.
    pub(crate) fn rescale_sample_rate(&mut self, old_sr: f32, new_sr: f32) {
        if !(old_sr > 0.0 && old_sr.is_finite() && new_sr > 0.0 && new_sr.is_finite()) {
            return;
        }
        let inc_ratio = old_sr / new_sr;
        self.base_phase_inc *= inc_ratio;
        self.phase_inc *= inc_ratio;
        self.target_phase_inc *= inc_ratio;
        self.sample_rate_inv = new_sr.recip();
        self.setup_envelopes(new_sr);
        self.timbre_smoother.set_sample_rate(new_sr);
        self.unison_smoother.set_sample_rate(new_sr);
        self.pressure_smoother.set_sample_rate(new_sr);
        self.osc_mix_smoother.set_sample_rate(new_sr);
        self.osc_detune_smoother.set_sample_rate(new_sr);
        self.piano_cache.invalidate_age();
        if self.oversample_gate_state == OversampleGateState::Rate2x {
            self.oversampler_l
                .prime_dc(self.prev_filter_input, self.prev_filter_output);
            self.oversampler_r
                .prime_dc(self.prev_filter_input_r, self.prev_filter_output_r);
        }
    }

    /// Starts the main oscillator at `phase` cycles and restarts the secondary and the unison
    /// copies around it, so a zero-detune secondary keeps doubling the main oscillator in phase.
    pub fn set_start_phase(&mut self, phase: f64) {
        self.cont_phase = cycles_f64_to_q11_53(phase);
        self.phase = cont_phase_frac_f32(self.cont_phase);
        self.sub_phases =
            sub_oscillators::SubOscillatorPhases::new(self.phase_inc, self.cont_phase);
        self.sync_state.reset(self.phase);
        self.piano_cache.invalidate_age();
    }

    /// Starts the main oscillator at fractional cycle `phase_u64 / 2^64` (Q0.64) and restarts the
    /// secondary and unison copies around it without any `f64` or `fmod` soft-float calls.
    pub fn set_start_phase_u64(&mut self, phase_u64: u64) {
        self.set_start_phase_with_trigger_u64(phase_u64, 0);
    }

    /// Starts the main oscillator at fractional cycle `phase_u64 / 2^64` (Q0.64) and decorrelates
    /// unison/supersaw sub-oscillator relative phases using `trigger_seed`.
    pub fn set_start_phase_with_trigger_u64(&mut self, phase_u64: u64, trigger_seed: u64) {
        const Q64_TO_Q53_SHIFT: u32 = 11;
        self.cont_phase = phase_u64 >> Q64_TO_Q53_SHIFT;
        self.phase = cont_phase_frac_f32(self.cont_phase);
        self.sub_phases = sub_oscillators::SubOscillatorPhases::new_with_trigger(
            self.phase_inc,
            self.cont_phase,
            trigger_seed,
        );
        self.sync_state.reset(self.phase);
        self.piano_cache.invalidate_age();
    }

    /// Whether explicit non-default amplitude tension curves (`attack_curve`, `decay_curve`,
    /// `release_curve`) or an AHDSR `hold` stage are active on this voice.
    #[inline]
    #[must_use]
    pub(crate) fn has_custom_amp_curve(&self) -> bool {
        self.hold > 0.0
            || self.attack_curve.abs() > AMP_CURVE_DEFAULT_EPSILON
            || (self.decay_curve - DEFAULT_AMP_DECAY_RELEASE_CURVE).abs()
                > AMP_CURVE_DEFAULT_EPSILON
            || (self.release_curve - DEFAULT_AMP_DECAY_RELEASE_CURVE).abs()
                > AMP_CURVE_DEFAULT_EPSILON
    }

    /// Amp-decay multiplier `(f / C4)^-decay_keytrack` from the voice's unmodulated pitch, so
    /// vibrato and bends never wobble the decay time. Exactly `1.0` while tracking is off.
    fn decay_keytrack_scale(&self, sample_rate: f32) -> f32 {
        let note_hz = self.base_phase_inc * sample_rate;
        if self.decay_keytrack > 0.0 && note_hz > 0.0 {
            libm::powf(note_hz / KEYTRACK_REFERENCE_HZ, -self.decay_keytrack)
        } else {
            1.0
        }
    }

    /// Configures amplitude, filter, and pitch envelope parameters.
    pub(crate) fn setup_envelopes(&mut self, sample_rate: f32) {
        let is_acoustic_resonator = matches!(
            self.waveform,
            PolySynthPatch::Piano
                | PolySynthPatch::Guitar
                | PolySynthPatch::TinePiano
                | PolySynthPatch::Vibes
                | PolySynthPatch::UprightBass
        );
        let is_sustained_ensemble = matches!(
            self.waveform,
            PolySynthPatch::Horns
                | PolySynthPatch::Sax
                | PolySynthPatch::Accordion
                | PolySynthPatch::Strings
        );
        let env_slop = self.slop_seeds.env_mult(self.slop);
        let untracked_decay = if is_acoustic_resonator {
            (self.decay * 2.4).max(0.55)
        } else {
            self.decay
        };
        let effective_decay = untracked_decay * self.decay_keytrack_scale(sample_rate) * env_slop;
        let effective_sustain = if is_acoustic_resonator {
            if self.sustain <= 0.35 {
                (self.sustain * 0.16).min(0.05)
            } else {
                self.sustain * 0.45
            }
        } else {
            self.sustain
        };
        let release_time = if self.is_fast_release {
            crate::constants::FAST_RELEASE_TIME
        } else if is_acoustic_resonator {
            (self.release * 1.15).max(0.07) * env_slop
        } else if is_sustained_ensemble {
            (self.release * 1.15).max(0.09) * env_slop
        } else {
            self.release * env_slop
        };
        let scaled_attack = self.attack * self.vel_mod.attack_mult;
        let scaled_release = release_time * self.vel_mod.release_mult;
        self.envelope.set_params(
            scaled_attack,
            effective_decay,
            effective_sustain,
            scaled_release,
            sample_rate,
        );
        if self.has_custom_amp_curve() {
            self.amp_curve_envelope.set_curves(
                self.attack_curve,
                self.decay_curve,
                self.release_curve,
            );
            self.amp_curve_envelope.set_stages(
                (0.0, self.hold),
                (
                    scaled_attack,
                    effective_decay,
                    effective_sustain,
                    scaled_release,
                ),
                sample_rate,
            );
        }
        self.setup_modulation_envelopes(
            sample_rate,
            env_slop,
            (effective_decay, effective_sustain, scaled_release),
        );
    }

    #[inline]
    fn setup_modulation_envelopes(
        &mut self,
        sample_rate: f32,
        env_slop: f32,
        (effective_decay, effective_sustain, scaled_release): (f32, f32, f32),
    ) {
        let filter_release_time = if self.is_fast_release {
            crate::constants::FAST_RELEASE_TIME
        } else if self.has_custom_filter_adsr {
            self.filter_release * self.vel_mod.release_mult * env_slop
        } else {
            scaled_release
        };
        let (f_attack, f_decay, f_sustain) = if self.has_custom_filter_adsr {
            (
                self.filter_attack,
                self.filter_decay * env_slop,
                self.filter_sustain,
            )
        } else {
            (self.attack, effective_decay, effective_sustain)
        };
        let f_hold = if self.has_custom_filter_hold {
            self.filter_hold
        } else if self.has_custom_filter_adsr {
            0.0
        } else {
            self.hold
        };
        self.filter_envelope.set_curves(
            self.filter_attack_curve,
            self.filter_decay_curve,
            self.filter_release_curve,
        );
        self.filter_envelope.set_stages(
            (0.0, f_hold),
            (
                f_attack * self.vel_mod.attack_mult,
                f_decay,
                f_sustain,
                filter_release_time,
            ),
            sample_rate,
        );

        let pitch_release_time = if self.is_fast_release {
            crate::constants::FAST_RELEASE_TIME
        } else {
            self.pitch_release * env_slop
        };
        self.pitch_envelope.set_params(
            self.pitch_attack,
            self.pitch_decay * env_slop,
            self.pitch_sustain,
            pitch_release_time,
            sample_rate,
        );
    }

    /// Computes the combined MPE and filter-envelope cutoff modulation offset for a given filter envelope level.
    /// Supports continuous semitone modulation (`-96.0..=96.0`) and Hz offset modulation (`|x| > 96.0`).
    #[inline]
    pub(super) fn compute_mpe_cutoff_mod_for_level(
        &self,
        filter_env_level: f32,
        pressure: f32,
        timbre: f32,
    ) -> f32 {
        const FILTER_ENV_MAX_SEMITONES: f32 = 96.0;
        const INV_SEMITONES_PER_OCTAVE: f32 = 1.0 / 12.0;
        const MPE_CUTOFF_MOD_QUARTER_SCALE: f32 = 0.25;
        const MIN_HZ_ENV_CUTOFF_REF: f32 = 200.0;
        const MAX_NORM_HZ_ENV_MOD: f32 = 2.0;
        const MPE_SEMITONE_THRESHOLD: f32 = 2.0;

        let abs_amt = self.filter_env_amount.abs();
        let env_term = if abs_amt <= 1.0e-7 || filter_env_level.abs() <= 1.0e-7 {
            0.0
        } else {
            let vel_env_scale = ((0.45 + 0.65 * self.velocity.clamp(0.0, 1.2))
                * self.vel_mod.filter_env_scale.max(0.5))
            .clamp(0.25, 1.05);
            if abs_amt <= FILTER_ENV_MAX_SEMITONES {
                let semitones = filter_env_level * self.filter_env_amount * vel_env_scale;
                ((semitones * INV_SEMITONES_PER_OCTAVE).fast_exp2() - 1.0)
                    * MPE_CUTOFF_MOD_QUARTER_SCALE
            } else {
                let norm_env_amount = (self.filter_env_amount * MPE_CUTOFF_MOD_QUARTER_SCALE
                    / self.cutoff.max(MIN_HZ_ENV_CUTOFF_REF))
                .clamp(-MAX_NORM_HZ_ENV_MOD, MAX_NORM_HZ_ENV_MOD);
                filter_env_level * norm_env_amount * vel_env_scale
            }
        };
        let pressure_term = if self.mod_pressure_to_cutoff.abs() > MPE_SEMITONE_THRESHOLD {
            (((pressure * self.mod_pressure_to_cutoff) * INV_SEMITONES_PER_OCTAVE).fast_exp2()
                - 1.0)
                * MPE_CUTOFF_MOD_QUARTER_SCALE
        } else {
            pressure * self.mod_pressure_to_cutoff
        };
        let timbre_term = if self.mod_timbre_to_cutoff.abs() > MPE_SEMITONE_THRESHOLD {
            (((timbre * self.mod_timbre_to_cutoff) * INV_SEMITONES_PER_OCTAVE).fast_exp2() - 1.0)
                * MPE_CUTOFF_MOD_QUARTER_SCALE
        } else {
            timbre * self.mod_timbre_to_cutoff
        };
        pressure_term + timbre_term + env_term
    }

    #[inline]
    pub(crate) fn compute_mpe_cutoff_mod(&self, pressure: f32, timbre: f32) -> f32 {
        self.compute_mpe_cutoff_mod_for_level(self.filter_envelope.current_level, pressure, timbre)
    }

    /// Returns the voice's current effective filter cutoff frequency in Hz at `note_age_sec`.
    #[inline]
    #[must_use]
    pub fn current_effective_cutoff(&self, note_age_sec: f32) -> f32 {
        let mpe = self.compute_mpe_cutoff_mod(self.pressure, self.timbre + self.mpe_timbre);
        self.effective_cutoff(mpe, 1.0, note_age_sec)
    }

    /// Computes the velocity-sensitive effective timbre in `[0.0, 1.0]`.
    /// For acoustic and ensemble patches, note velocity dynamically drives harmonic
    /// excitation, FM bite, and transient pluck/strike intensity so soft ghost notes
    /// play warm and round while hard accents bark with rich overtones.
    #[inline]
    pub(crate) fn effective_timbre(&self, current_timbre: f32) -> f32 {
        let is_expressive = matches!(
            self.waveform,
            PolySynthPatch::Piano
                | PolySynthPatch::Guitar
                | PolySynthPatch::TinePiano
                | PolySynthPatch::Vibes
                | PolySynthPatch::UprightBass
                | PolySynthPatch::Pluck
                | PolySynthPatch::Horns
                | PolySynthPatch::Sax
                | PolySynthPatch::Accordion
                | PolySynthPatch::Strings
                | PolySynthPatch::Pad
        );
        if is_expressive {
            let v = self.velocity.clamp(0.0, 1.2);
            let vel_drive = (v * v * 0.68 + v * 0.32).clamp(0.0, 1.25);
            let base = if current_timbre > 0.001 {
                current_timbre
            } else {
                0.45
            };
            (base * (0.28 + 0.88 * vel_drive) + 0.18 * (vel_drive - 0.5)).clamp(0.0, 1.0)
        } else {
            current_timbre
        }
    }

    /// Computes the natural acoustic instantaneous frequency ratio for physical-modeling
    /// patches (string tension pitch drop on plucked/struck notes, lip/bellows scoop and
    /// smooth delayed vibrato on sustained notes). Integrating this into `cont_phase`
    /// via `effective_phase_inc` avoids 8-sample SIMD block phase discontinuities.
    #[cfg(test)]
    #[inline]
    pub(crate) fn acoustic_pitch_ratio(patch: PolySynthPatch, note_age_sec: f32) -> f32 {
        Self::acoustic_pitch_ratio_scaled(patch, note_age_sec, KEYTRACK_REFERENCE_HZ, 1.0, 1.0)
    }

    /// Computes the register-, velocity-, and `pitch_drift`-scaled acoustic pitch ratio (`ML.28`).
    ///
    /// Full depth at or below `C4` (`261.63 Hz`), tapering smoothly in the upper registers so
    /// high melodic notes (`F5`..`C6`) stay in tune (`< 4 cents` after 30 ms at `F5`, `<= 3 cents`
    /// at `C6`), and `pitch_drift: 0.0` yields `1.0` (exact `#sine` pitch tracking).
    #[inline]
    pub(crate) fn acoustic_pitch_ratio_scaled(
        patch: PolySynthPatch,
        note_age_sec: f32,
        freq_hz: f32,
        velocity: f32,
        pitch_drift: f32,
    ) -> f32 {
        #[inline]
        fn env_decay(age: f32, rate: f32) -> f32 {
            let x = (age * rate).max(0.0);
            let u = 1.0 / (1.0 + 0.5 * x + 0.12 * x * x);
            u * u
        }
        let drift = pitch_drift.clamp(0.0, 1.0);
        if drift <= 0.0 {
            return 1.0;
        }
        let raw_delta = match patch {
            PolySynthPatch::Guitar => {
                let drop = 0.0042 * env_decay(note_age_sec, 42.0);
                let vib_env = 1.0 - env_decay(note_age_sec, 6.0);
                let vib = crate::fast_math::fast_sin_norm(note_age_sec * 5.0) * 0.0024 * vib_env;
                drop + vib
            }
            PolySynthPatch::Pluck => 0.0018 * env_decay(note_age_sec, 48.0),
            PolySynthPatch::UprightBass => {
                let drop = 0.0028 * env_decay(note_age_sec, 40.0);
                let vib_env = 1.0 - env_decay(note_age_sec, 5.5);
                let vib = crate::fast_math::fast_sin_norm(note_age_sec * 4.5) * 0.0014 * vib_env;
                drop + vib
            }
            PolySynthPatch::TinePiano => {
                let drop = 0.0016 * env_decay(note_age_sec, 48.0);
                let vib_env = 1.0 - env_decay(note_age_sec, 6.0);
                let vib = crate::fast_math::fast_sin_norm(note_age_sec * 4.8) * 0.0015 * vib_env;
                drop + vib
            }
            PolySynthPatch::Vibes => {
                let drop = 0.0014 * env_decay(note_age_sec, 52.0);
                let vib_env = 1.0 - env_decay(note_age_sec, 6.5);
                let vib = crate::fast_math::fast_sin_norm(note_age_sec * 5.2) * 0.0014 * vib_env;
                drop + vib
            }
            PolySynthPatch::Piano => 0.0015 * env_decay(note_age_sec, 56.0),
            PolySynthPatch::Horns => {
                let scoop = -0.0095 * env_decay(note_age_sec, 28.0);
                let vib_env = 1.0 - env_decay(note_age_sec, 4.5);
                let vib = crate::fast_math::fast_sin_norm(note_age_sec * 5.1) * 0.0068 * vib_env;
                scoop + vib
            }
            PolySynthPatch::Sax | PolySynthPatch::Accordion => {
                let scoop = -0.0018 * env_decay(note_age_sec, 38.0);
                let vib_env = 1.0 - env_decay(note_age_sec, 5.0);
                let vib = crate::fast_math::fast_sin_norm(note_age_sec * 5.1) * 0.0032 * vib_env;
                scoop + vib
            }
            PolySynthPatch::Strings => {
                let bow_scoop = -0.0014 * env_decay(note_age_sec, 32.0);
                let vib_env = 1.0 - env_decay(note_age_sec, 3.8);
                let vib = crate::fast_math::fast_sin_norm(note_age_sec * 5.3) * 0.0022 * vib_env;
                bow_scoop + vib
            }
            _ => return 1.0,
        };
        let reg_scale = if freq_hz <= KEYTRACK_REFERENCE_HZ {
            1.0
        } else {
            let over_c4 = (freq_hz / KEYTRACK_REFERENCE_HZ) - 1.0;
            1.0 / (1.0 + 0.55 * over_c4 * over_c4)
        };
        let vel_scale = 0.35 + 0.65 * velocity.clamp(0.0, 1.0);
        1.0 + raw_delta * reg_scale * vel_scale * drift
    }

    #[inline]
    pub(crate) fn voice_acoustic_pitch_ratio(&self, note_age_sec: f32) -> f32 {
        match self.waveform {
            PolySynthPatch::Jump => {
                return 1.0 + 1.8 * (1.0 - waveforms::partial_decay(note_age_sec, 9.0));
            }
            PolySynthPatch::PlaceWater => {
                return 1.0 + 0.9 * (1.0 - waveforms::partial_decay(note_age_sec, 14.0));
            }
            PolySynthPatch::PlaceWall => {
                return 1.0 + 0.5 * waveforms::partial_decay(note_age_sec, 22.0);
            }
            PolySynthPatch::Guitar
            | PolySynthPatch::Pluck
            | PolySynthPatch::UprightBass
            | PolySynthPatch::TinePiano
            | PolySynthPatch::Vibes
            | PolySynthPatch::Piano
            | PolySynthPatch::Horns
            | PolySynthPatch::Sax
            | PolySynthPatch::Accordion
            | PolySynthPatch::Strings => {}
            _ => return 1.0,
        }
        if self.pitch_drift <= 0.0 {
            return 1.0;
        }
        let freq_hz = (self.base_phase_inc / self.sample_rate_inv.max(1e-6)).max(20.0);
        Self::acoustic_pitch_ratio_scaled(
            self.waveform,
            note_age_sec,
            freq_hz,
            self.velocity,
            self.pitch_drift,
        )
    }

    /// Computes the user pitch-vibrato frequency ratio at `note_age_sec`.
    ///
    /// The vibrato restarts with every note (like a player's), fades in over `vibrato_delay`
    /// with a smoothstep so held notes bloom instead of wobbling from the first cycle, and each
    /// pitch gets its own phase offset so ensemble chords shimmer instead of beating in unison.
    #[inline]
    pub(crate) fn vibrato_ratio(&self, note_age_sec: f32) -> f32 {
        if self.vibrato_depth <= VIBRATO_MIN_DEPTH_SEMITONES || self.vibrato_rate <= 0.0 {
            return 1.0;
        }
        let fade = if self.vibrato_delay > 0.0 {
            let x = (note_age_sec / self.vibrato_delay).clamp(0.0, 1.0);
            x * x * (3.0 - 2.0 * x)
        } else {
            1.0
        };
        let freq_hz = self.base_phase_inc / self.sample_rate_inv.max(1e-6);
        let seed_raw = freq_hz * VIBRATO_PHASE_SEED_SCALE;
        let phase_offset = seed_raw - seed_raw.fast_floor();
        let wobble =
            crate::fast_math::fast_sin_norm(note_age_sec * self.vibrato_rate + phase_offset);
        crate::fast_math::semitone_ratio(self.vibrato_depth * fade * wobble)
    }

    #[inline]
    fn compute_patch_cutoff_contour(&self, freq_hz: f32, v_curve: f32, note_age_sec: f32) -> f32 {
        match self.waveform {
            PolySynthPatch::Piano
            | PolySynthPatch::Guitar
            | PolySynthPatch::TinePiano
            | PolySynthPatch::Vibes
            | PolySynthPatch::UprightBass
            | PolySynthPatch::Pluck => {
                let key_track = (freq_hz * (1.0 / 220.0)).fast_sqrt().clamp(0.84, 1.65);
                let vel_scale = 0.42 + 0.74 * v_curve;
                let x_fast = (note_age_sec * 16.0).max(0.0);
                let u_fast = 1.0 / (1.0 + 0.5 * x_fast + 0.12 * x_fast * x_fast);
                let pluck_snap = u_fast * u_fast;
                let x_body = (note_age_sec * 1.9).max(0.0);
                let u_body = 1.0 / (1.0 + 0.5 * x_body + 0.12 * x_body * x_body);
                let body_warmth = u_body * u_body;
                vel_scale * key_track * (0.68 + 0.22 * body_warmth + 0.45 * pluck_snap)
            }
            PolySynthPatch::Horns
            | PolySynthPatch::Sax
            | PolySynthPatch::Accordion
            | PolySynthPatch::Strings => {
                let key_track = (freq_hz * (1.0 / 220.0)).fast_sqrt().clamp(0.84, 1.65);
                let note_seed = (freq_hz * 0.0173) - (freq_hz * 0.0173).fast_floor();
                let vel_scale = 0.44 + 0.72 * v_curve;
                let x_atk = (note_age_sec * 14.0).max(0.0);
                let u_atk = 1.0 / (1.0 + 0.5 * x_atk + 0.12 * x_atk * x_atk);
                let swell = 1.0 - u_atk * u_atk;
                let x_warm = (note_age_sec * 1.6).max(0.0);
                let u_warm = 1.0 / (1.0 + 0.5 * x_warm + 0.12 * x_warm * x_warm);
                let settle = 0.78 + 0.22 * (u_warm * u_warm);
                let shimmer_rate = 4.9 + 0.5 * note_seed;
                let shimmer = 1.0
                    + 0.05
                        * crate::fast_math::fast_sin_norm(note_age_sec * shimmer_rate + note_seed);
                vel_scale * key_track * (0.58 + 0.34 * swell) * settle * shimmer
            }
            PolySynthPatch::Pad => {
                let note_seed = (freq_hz * 0.0173) - (freq_hz * 0.0173).fast_floor();
                let vel_scale = 0.58 + 0.44 * v_curve;
                let x_atk = (note_age_sec * 3.5).max(0.0);
                let u_atk = 1.0 / (1.0 + 0.5 * x_atk + 0.12 * x_atk * x_atk);
                let bloom = 0.74 + 0.26 * (1.0 - u_atk * u_atk);
                let drift = 1.0
                    + 0.04
                        * crate::fast_math::fast_sin_norm(
                            note_age_sec * (0.42 + 0.12 * note_seed) + note_seed,
                        );
                let kt = if self.filter_keytrack > 0.0 && freq_hz > 1.0 {
                    let kt_octaves = (freq_hz * (1.0 / KEYTRACK_REFERENCE_HZ)).fast_log2()
                        * self.filter_keytrack;
                    kt_octaves.fast_exp2().clamp(0.125, 8.0)
                } else {
                    1.0
                };
                vel_scale * bloom * drift * kt
            }
            _ => {
                const HALF_KEYTRACK: f32 = 0.5;
                const KEYTRACK_EPS: f32 = 1.0e-5;
                let vel_scale = 0.58 + 0.48 * v_curve;
                if (self.filter_keytrack - HALF_KEYTRACK).abs() <= KEYTRACK_EPS && freq_hz > 1.0 {
                    vel_scale
                        * (freq_hz * (1.0 / KEYTRACK_REFERENCE_HZ))
                            .fast_sqrt()
                            .clamp(0.125, 8.0)
                } else if self.filter_keytrack > 0.0 && freq_hz > 1.0 {
                    let kt_octaves = (freq_hz * (1.0 / KEYTRACK_REFERENCE_HZ)).fast_log2()
                        * self.filter_keytrack;
                    vel_scale * kt_octaves.fast_exp2().clamp(0.125, 8.0)
                } else {
                    vel_scale
                }
            }
        }
    }

    /// Computes the effective cutoff frequency after MPE modulation, velocity brightness,
    /// positive key-tracking, deterministic `slop`, and natural acoustic filter contour.
    #[inline]
    pub(super) fn effective_cutoff(
        &self,
        mpe_cutoff_mod: f32,
        cutoff_auto: f32,
        note_age_sec: f32,
    ) -> f32 {
        const UNITY_BEND_EPS: f32 = 1.0e-7;
        let eff_inc = if self.phase_inc > 0.0 {
            if (self.pitch_bend_ratio - 1.0).abs() <= UNITY_BEND_EPS {
                self.phase_inc
            } else {
                self.phase_inc / self.pitch_bend_ratio.max(1e-4)
            }
        } else {
            self.base_phase_inc
        };
        let freq_hz = eff_inc / self.sample_rate_inv.max(1e-6);
        let is_acoustic = matches!(
            self.waveform,
            PolySynthPatch::Piano
                | PolySynthPatch::Guitar
                | PolySynthPatch::TinePiano
                | PolySynthPatch::Vibes
                | PolySynthPatch::UprightBass
                | PolySynthPatch::Pluck
                | PolySynthPatch::Horns
                | PolySynthPatch::Sax
                | PolySynthPatch::Accordion
                | PolySynthPatch::Strings
        );
        let v = self.velocity.clamp(0.0, 1.2);
        let v_curve = v * v * 0.65 + v * 0.35;
        let acoustic_contour = self.compute_patch_cutoff_contour(freq_hz, v_curve, note_age_sec);
        let slop_fc_mult = self.slop_seeds.cutoff_mult(self.slop);
        let raw_fc = self.cutoff
            * slop_fc_mult
            * crate::fast_math::semitone_ratio(self.vel_mod.cutoff_offset_st)
            * cutoff_auto
            * acoustic_contour
            * (1.0 + mpe_cutoff_mod * 4.0);
        let min_fc = if is_acoustic {
            let min_harmonic_mult = 3.2 + 3.4 * v.clamp(0.0, 1.0);
            let default_fc = self.waveform.default_acoustic_cutoff().max(400.0);
            let ceiling_fc = self.cutoff.clamp(
                crate::constants::MIN_CUTOFF_HZ,
                crate::constants::MAX_CUTOFF_HZ,
            );
            let open_floor =
                (freq_hz * min_harmonic_mult).clamp(crate::constants::MIN_CUTOFF_HZ, ceiling_fc);
            if self.cutoff < default_fc {
                let cutoff_ratio = (self.cutoff / default_fc).clamp(0.15, 1.0);
                (open_floor * cutoff_ratio).clamp(crate::constants::MIN_CUTOFF_HZ, ceiling_fc)
            } else {
                open_floor
            }
        } else {
            crate::constants::MIN_CUTOFF_HZ
        };
        raw_fc.clamp(min_fc, crate::constants::MAX_CUTOFF_HZ)
    }
}

#[cfg(test)]
mod tests;
