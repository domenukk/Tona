//! FM algorithm routing matrices and modulation calculations.

use audio_engine_macros::ParamEnum;

use super::operators::{FmSynthOperator, FmSynthVoice, FmVoiceParams};
use crate::fast_math::FastMathExt;

/// 4-operator FM routing algorithm selector (`0..=7`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, ParamEnum)]
#[repr(u8)]
pub enum FmAlgorithm {
    /// `4 -> 3 -> 2 -> 1` (Serial 4-op cascade).
    #[default]
    #[param_enum(tag = "cascade", aliases = ["stack", "serial", "4_3_2_1", "4op", "feedback"])]
    Cascade = 0,
    /// `(4 + 3) -> 2 -> 1` (Branched dual-modulator bell/metallic stack).
    #[param_enum(tag = "bell", aliases = ["branched", "dual_mod", "inharmonic"])]
    Bell = 1,
    /// `4 -> (3 + 2) -> 1` (Y-split parallel modulator stack).
    #[param_enum(tag = "split", aliases = ["y_split", "parallel_mod", "3op"])]
    Split = 2,
    /// `(4 -> 3) + (2 -> 1)` (Dual 2-op pairs).
    #[param_enum(tag = "dual_pair", aliases = ["pairs", "epiano", "dx_epiano", "two_by_two", "2op", "dual"])]
    DualPair = 3,
    /// `(4 -> 3 -> 2) + 1` (3-op stack + fundamental carrier).
    #[param_enum(tag = "stack_plus_sub", aliases = ["three_plus_one", "stack_sub"])]
    StackPlusSub = 4,
    /// `(4 -> 3) + 2 + 1` (1 modulated pair + 2 additive carriers).
    #[param_enum(tag = "pair_plus_two", aliases = ["organ_bell"])]
    PairPlusTwo = 5,
    /// `4 + 3 + 2 + 1` (4 parallel additive sine carriers).
    #[param_enum(tag = "additive", aliases = ["parallel", "drawbars", "organ", "carriers"])]
    Additive = 6,
    /// `4 -> (3 + 2 + 1)` (Single modulator driving 3 parallel carriers).
    #[param_enum(tag = "fanout", aliases = ["brass", "broad", "pad"])]
    Fanout = 7,
}

/// Global LFO waveform selector for [`super::FmSynthNode`] (`0..=3`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, ParamEnum)]
#[repr(u8)]
pub enum FmLfoShape {
    /// Bipolar rising sawtooth wave.
    #[param_enum(tag = "saw", aliases = ["sawtooth", "ramp"])]
    Saw = 0,
    /// Bipolar square wave.
    #[param_enum(tag = "square", aliases = ["sq", "pulse", "rect"])]
    Square = 1,
    /// Bipolar triangle wave.
    #[param_enum(tag = "triangle", aliases = ["tri"])]
    Triangle = 2,
    /// Bipolar sine wave (default `3.0`).
    #[default]
    #[param_enum(tag = "sine", aliases = ["sin"])]
    Sine = 3,
}

/// Global LFO modulation destination for [`super::FmSynthNode`] (`0..=2`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, ParamEnum)]
#[repr(u8)]
pub enum FmLfoDest {
    /// Pitch vibrato modulation.
    #[default]
    #[param_enum(tag = "pitch", aliases = ["freq", "vibrato"])]
    Pitch = 0,
    /// Amplitude tremolo modulation.
    #[param_enum(tag = "amp", aliases = ["amplitude", "gain", "tremolo", "volume"])]
    Amp = 1,
    /// Voice SVF cutoff modulation.
    #[param_enum(tag = "filter", aliases = ["cutoff", "vcf"])]
    Filter = 2,
}

/// `FM_ALGORITHMS` constant.
pub const FM_ALGORITHMS: [[[f32; 4]; 4]; 8] = [
    [
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
        [0.0; 4],
    ], // 0: 4->3->2->1
    [
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 1.0],
        [0.0; 4],
        [0.0; 4],
    ], // 1: (4+3)->2->1
    [
        [0.0, 1.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
        [0.0, 0.0, 0.0, 1.0],
        [0.0; 4],
    ], // 2: 4->(3+2)->1
    [
        [0.0, 1.0, 0.0, 0.0],
        [0.0; 4],
        [0.0, 0.0, 0.0, 1.0],
        [0.0; 4],
    ], // 3: (4->3) + (2->1) canonical DualPair
    [
        [0.0; 4],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
        [0.0; 4],
    ], // 4: 4->3->2, 1
    [[0.0; 4], [0.0; 4], [0.0, 0.0, 0.0, 1.0], [0.0; 4]], // 5: 4->3, 2, 1
    [[0.0; 4], [0.0; 4], [0.0; 4], [0.0; 4]],             // 6: 4, 3, 2, 1
    [
        [0.0, 0.0, 0.0, 1.0],
        [0.0, 0.0, 0.0, 1.0],
        [0.0, 0.0, 0.0, 1.0],
        [0.0; 4],
    ], // 7: 4->(3, 2, 1)
];

/// `FM_CARRIERS` constant.
pub const FM_CARRIERS: [[bool; 4]; 8] = [
    [true, false, false, false],
    [true, false, false, false],
    [true, false, false, false],
    [true, false, true, false],
    [true, true, false, false],
    [true, true, true, false],
    [true, true, true, true],
    [true, true, true, false],
];

/// Audible Nyquist guard ratio (`f_op >= 0.49 * sample_rate` is muted).
pub const FM_OP_NYQUIST_GUARD_RATIO: f32 = 0.49;
/// Maximum normalized phase increment per 2x-oversampled substep (`0.49 / 2.0 = 0.245`).
pub(super) const FM_SUBSTEP_MAX_PHASE_INC: f32 = FM_OP_NYQUIST_GUARD_RATIO * 0.5;
/// Reciprocal of [`FM_SUBSTEP_MAX_PHASE_INC`] for branchless self-feedback Nyquist tapering.
pub(super) const FM_INV_SUBSTEP_MAX_PHASE_INC: f32 = 1.0 / FM_SUBSTEP_MAX_PHASE_INC;
/// Substep normalized frequency (`0.22` = `0.44 * sr`) at which Carson phase modulation tapers to `0.0`.
pub(super) const FM_CARSON_HEADROOM_PHASE_INC: f32 = 0.22;
/// Reciprocal of [`FM_CARSON_HEADROOM_PHASE_INC`] for branchless Carson headroom scaling.
pub(super) const FM_INV_CARSON_HEADROOM_PHASE_INC: f32 = 1.0 / FM_CARSON_HEADROOM_PHASE_INC;
/// One-pole `2x`-substep phase-modulation low-pass coefficient (`~0.18 * sr` corner, 100% periodic at `f0`).
pub(super) const FM_PHASE_MOD_LP_ALPHA: f32 = 0.45;
/// Boxcar average weight (`1/4`) for 4-substep (`[1, 1, 1, 1] / 4`) anti-hunting self-feedback.
pub(super) const FM_SELF_FB_QUARTER_WEIGHT: f32 = 0.25;
/// Knee at which `fm_depth` transitions $C^1$-smoothly from `1:1` linear phase cycles to `1 + ln(d)`.
pub const FM_DEPTH_UNITY_KNEE: f32 = 1.0;
/// Default input values for `[carrier_1, carrier_2, carrier_3, carrier_4]`.
pub const DEFAULT_CARRIER_INPUTS: [f32; 4] = [1.0, 0.0, 0.0, 0.0];

const CARRIER_OVERRIDE_EPSILON: f32 = 1.0e-6;
const EXACT_INT_RATIO_EPSILON: f32 = 1.0e-6;
const MAX_EXACT_INT_RATIO_F32: f32 = 16_777_216.0;

/// Maps user `fm_depth` (`0.0..=10.0`) to peak phase-modulation cycles (`1.0 cycle = 2π rad`).
///
/// - For `0.0 <= fm_depth <= 1.0`, the mapping is exact `1:1` identity (`d` cycles = `2π d` rad),
///   preserving backward compatibility across all `0.0..=1.0` patches and the `1.0` default.
/// - For `fm_depth > 1.0`, the mapping extends $C^1$-continuously as `1.0 + ln(fm_depth)`
///   (matching value `1.0` and unit slope `1.0` at `fm_depth = 1.0`), mapping `2.0 -> 1.693` cycles,
///   `3.0 -> 2.099` cycles, `8.0 -> 3.079` cycles, and `10.0 -> 3.303` cycles (`20.75 rad`)
///   so upper-range values produce musical aggressive FM timbres instead of `62.8 rad` foldover noise.
#[inline]
#[must_use]
pub fn map_fm_depth_to_phase_cycles(fm_depth: f32) -> f32 {
    if !(fm_depth > 0.0 && fm_depth.is_finite()) {
        0.0
    } else if fm_depth <= FM_DEPTH_UNITY_KNEE {
        fm_depth
    } else {
        FM_DEPTH_UNITY_KNEE + libm::logf(fm_depth)
    }
}

/// Resolves continuous `[0.0, 1.0]` carrier mix weights and active carrier flags for the
/// selected algorithm, honoring continuous user weights (e.g. `carrier_2 = 0.84` or `0.30`)
/// as well as explicit `0.0` mutes (`carrier_1 = 0.0`).
#[inline]
#[must_use]
pub(super) fn resolve_continuous_carrier_gains(
    algo_idx: usize,
    carrier_inputs: [f32; 4],
    carrier_explicit: [bool; 4],
) -> ([f32; 4], [bool; 4]) {
    let algo_carriers = FM_CARRIERS.get(algo_idx).copied().unwrap_or(FM_CARRIERS[0]);
    let mut gains = [0.0_f32; 4];
    let mut active = [false; 4];
    for k in 0..4 {
        let raw = if carrier_inputs[k].is_finite() {
            carrier_inputs[k].clamp(0.0, 1.0)
        } else {
            0.0
        };
        let is_overridden = carrier_explicit[k]
            || (raw - DEFAULT_CARRIER_INPUTS[k]).abs() > CARRIER_OVERRIDE_EPSILON;
        let g = if is_overridden {
            raw
        } else if algo_carriers[k] {
            1.0
        } else {
            0.0
        };
        gains[k] = g;
        active[k] = g > super::OP_LEVEL_ACTIVE_EPSILON;
    }
    (gains, active)
}

/// Computes `u64` fixed-point and `f32` normalized substep phase increments for all 4 operators,
/// locking exact integer-ratio operators (`offset == 0.0`) via `base_inc_u64.wrapping_mul(ratio_int)`
/// so harmonic phase relationships never drift over arbitrary sustain durations.
#[inline]
#[must_use]
pub(super) fn compute_operator_phase_incs_u64(
    base_freq_hz: f32,
    inv_2x_sample_rate: f32,
    ratios: [f32; 4],
    offsets: [f32; 4],
) -> ([u64; 4], [f32; 4]) {
    let base_norm = base_freq_hz * inv_2x_sample_rate;
    let base_inc_u64 = if base_norm > 0.0 && base_norm.is_finite() {
        crate::fast_math::unit_f32_to_phase_u64(base_norm)
    } else {
        0
    };
    let mut incs_u64 = [0_u64; 4];
    let mut incs_f32 = [0.0_f32; 4];
    for k in 0..4 {
        let r = ratios[k];
        let off = offsets[k];
        let norm_k = (base_freq_hz * r + off) * inv_2x_sample_rate;
        incs_f32[k] = norm_k;
        let rounded_r = crate::fast_math::round_f32(r);
        if off.abs() <= EXACT_INT_RATIO_EPSILON
            && (0.0..=MAX_EXACT_INT_RATIO_F32).contains(&r)
            && (r - rounded_r).abs() <= EXACT_INT_RATIO_EPSILON
        {
            incs_u64[k] = base_inc_u64.wrapping_mul(u64::from(rounded_r as u32));
        } else if norm_k.is_finite() {
            incs_u64[k] = crate::fast_math::unit_f32_to_phase_u64(norm_k);
        }
    }
    (incs_u64, incs_f32)
}

/// Compute the active 4×4 modulation matrix and carrier mask from the selected algorithm plus manual offsets.
#[must_use]
pub fn calculate_modulation_matrix(
    algo_idx: usize,
    feedback: f32,
    offsets: &[[f32; 4]; 4],
    carrier_overrides: [bool; 4],
) -> Option<([[f32; 4]; 4], [bool; 4])> {
    if algo_idx >= FM_ALGORITHMS.len() {
        return None;
    }
    let base = FM_ALGORITHMS[algo_idx];
    let algo_carriers = FM_CARRIERS[algo_idx];
    let carriers = [
        carrier_overrides[0] || algo_carriers[0],
        carrier_overrides[1] || algo_carriers[1],
        carrier_overrides[2] || algo_carriers[2],
        carrier_overrides[3] || algo_carriers[3],
    ];
    let mut matrix = [[0.0; 4]; 4];
    for row in 0..4 {
        for col in 0..4 {
            matrix[row][col] = base[row][col] + offsets[row][col];
        }
    }
    matrix[3][3] += feedback;
    Some((matrix, carriers))
}

#[inline(always)]
fn advance_operator_phase(phase: &mut f32, phase_inc: f32) {
    let next_p = *phase + phase_inc;
    *phase = if (1.0..2.0).contains(&next_p) {
        next_p - 1.0
    } else if (0.0..1.0).contains(&next_p) {
        next_p
    } else {
        let frac = next_p - next_p.fast_floor();
        if frac >= 1.0 || frac.is_nan() {
            0.0
        } else {
            frac
        }
    };
}

/// Process a single FM operator for one substep.
#[inline(always)]
pub fn process_single_op(
    op: &mut FmSynthOperator,
    mat: [f32; 4],
    fb: [f32; 4],
    phase_inc: f32,
    cross_mod: f32,
    voice_fm_depth: f32,
    env_val: f32,
) -> f32 {
    if op.level <= 0.0 || (env_val <= 0.0 && op.env.is_idle()) {
        return 0.0;
    }
    if phase_inc.abs() >= FM_SUBSTEP_MAX_PHASE_INC {
        advance_operator_phase(&mut op.osc.phase, phase_inc);
        return 0.0;
    }
    let amp = env_val * op.level;
    if amp <= 0.0 {
        advance_operator_phase(&mut op.osc.phase, phase_inc);
        return 0.0;
    }

    let mod_sum = fb[0] * mat[0] + fb[1] * mat[1] + fb[2] * mat[2] + fb[3] * mat[3];
    let p = op.osc.phase + mod_sum * voice_fm_depth + cross_mod;
    let val = crate::fast_math::fast_sin_norm(p);
    let out = val * amp;

    advance_operator_phase(&mut op.osc.phase, phase_inc);
    out
}

#[inline(always)]
#[must_use]
const fn build_op_feedback_inputs(
    cross_fb: [f32; 4],
    self_fb_1: [f32; 4],
    self_fb_2: [f32; 4],
    self_idx: usize,
) -> [f32; 4] {
    let mut row_fb = cross_fb;
    row_fb[self_idx] = f32::midpoint(self_fb_1[self_idx], self_fb_2[self_idx]);
    row_fb
}

/// Computes all 4 FM operator outputs for a single 2x oversampling sub-step in reverse
/// topological order (`3 -> 2 -> 1 -> 0`) so upper-triangular modulators feed forward with zero lag.
#[inline(always)]
pub fn compute_all_operators_substep(
    voice: &mut FmSynthVoice,
    params: &FmVoiceParams,
    phase_incs: &[f32; 4],
    cross_mod: &[f32; 4],
    voice_fm_depth: f32,
    env_vals: &[f32; 4],
) -> [f32; 4] {
    let cross_fb = voice.cross_feedback;
    let fb1 = voice.feedback_storage;
    let fb2 = voice.feedback_prev;
    let m = params.matrix;
    let mut out = [0.0_f32; 4];
    for op_idx in (0..4).rev() {
        let mut row_fb = build_op_feedback_inputs(cross_fb, fb1, fb2, op_idx);
        row_fb[(op_idx + 1)..4].copy_from_slice(&out[(op_idx + 1)..4]);
        out[op_idx] = process_single_op(
            &mut voice.operators[op_idx],
            m[op_idx],
            row_fb,
            phase_incs[op_idx],
            cross_mod[op_idx],
            voice_fm_depth,
            env_vals[op_idx],
        );
    }
    out
}
