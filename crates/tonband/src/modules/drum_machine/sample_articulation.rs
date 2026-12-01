//! Multi-velocity sample layering, equal-power velocity crossfades, and
//! deterministic Round-Robin articulation for `DrumMachineNode` and `SamplerNode`.

use alloc::{sync::Arc, vec::Vec};

use serde::{Deserialize, Serialize};

use crate::{
    dsp::{
        sinc_interp::MipMappedSampleBuffer,
        velocity_matrix::{EvaluatedVelocityMod, VelocityMatrix},
    },
    fast_math::FastMathExt,
};

/// Maximum number of simultaneous crossfaded velocity layers triggered by a single hit.
pub const MAX_TRIGGERED_DRUM_LAYERS: usize = 4;

/// Maximum number of independent round-robin groups per drum pad.
pub const MAX_RR_GROUPS: usize = 8;

const SEMITONES_PER_OCTAVE_F32: f32 = 12.0;
const MIN_EXP2_OCTAVES: f32 = -126.0;
const MAX_EXP2_OCTAVES: f32 = 126.0;
const IEEE_F32_EXP_BIAS: i32 = 127;
const IEEE_F32_MANT_BITS: u32 = 23;
const EXP_POLY_C2: f32 = 0.5;
const EXP_POLY_C3: f32 = 1.0 / 6.0;
const EXP_POLY_C4: f32 = 1.0 / 24.0;
const EXP_POLY_C5: f32 = 1.0 / 120.0;
const EXP_POLY_C6: f32 = 1.0 / 720.0;
const SIN_POLY_C3: f32 = -1.0 / 6.0;
const SIN_POLY_C5: f32 = 1.0 / 120.0;
const SIN_POLY_C7: f32 = -1.0 / 5_040.0;
const SIN_POLY_C9: f32 = 1.0 / 362_880.0;
const COS_POLY_C2: f32 = -0.5;
const COS_POLY_C4: f32 = 1.0 / 24.0;
const COS_POLY_C6: f32 = -1.0 / 720.0;
const COS_POLY_C8: f32 = 1.0 / 40_320.0;
const HALF_UNIT: f32 = 0.5;
const EDGE_FADE_IN_SECS: f32 = 0.0015;
const EDGE_FADE_OUT_SECS: f32 = 0.003;
const MAX_EDGE_FADE_FRAC: f32 = 0.25;
const MAX_DRUM_PLAYBACK_RATE: f32 = 64.0;
const Q32_FRAC_TO_Q24_SHIFT: u32 = 8;
const Q24_INV_SCALE: f32 = 1.0 / 16_777_216.0;
const MAX_Q32_DRUM_FRAMES: usize = (u32::MAX - 1) as usize;
const LP_BYPASS_CUTOFF_HZ: f32 = 19_500.0;
const SINC_RATE_THRESHOLD: f32 = 1.0001;
const MIN_EDGE_FADE_LEN_FRAMES: usize = 512;
const COMP_ACTIVE_EPS: f32 = 1.0e-3;
const COMP_DRIVE_SCALE: f32 = 2.0;
const COMP_PARAM_SMOOTH_HZ: f32 = 30.0;

/// Pure single-precision `2^octaves` accurate to `< 2e-7` relative error (`~1.5 ULP`, `< 0.0004` cents)
/// with zero `f64`, zero `libm` calls, and zero Cortex-M33 soft-float routines.
///
/// Maps `NaN` to `1.0`, `-Inf` to `0.0`, and saturates `+Inf` to finite `2^126`.
#[inline]
#[must_use]
pub(crate) fn exp2_exact_f32(octaves: f32) -> f32 {
    if octaves.is_nan() {
        return 1.0;
    }
    if octaves <= MIN_EXP2_OCTAVES {
        return if octaves.is_infinite() {
            0.0
        } else {
            f32::from_bits(
                ((IEEE_F32_EXP_BIAS + (MIN_EXP2_OCTAVES as i32)) as u32) << IEEE_F32_MANT_BITS,
            )
        };
    }
    let clamped = octaves.min(MAX_EXP2_OCTAVES);
    let k = if clamped >= 0.0 {
        (clamped + HALF_UNIT) as i32
    } else {
        (clamped - HALF_UNIT) as i32
    };
    let frac = clamped - (k as f32);
    let u = frac * core::f32::consts::LN_2;
    let poly = 1.0
        + u * (1.0
            + u * (EXP_POLY_C2
                + u * (EXP_POLY_C3 + u * (EXP_POLY_C4 + u * (EXP_POLY_C5 + u * EXP_POLY_C6)))));
    let scale = f32::from_bits(((IEEE_F32_EXP_BIAS + k) as u32) << IEEE_F32_MANT_BITS);
    scale * poly
}

/// Pure single-precision `2^(semitones / 12.0)` pitch ratio (`< 5e-7` relative error,
/// `3.92e-7` max across `[-120, +120]` semitones, `0` soft-float).
#[inline]
#[must_use]
pub(crate) fn exact_semitone_ratio_f32(semitones: f32) -> f32 {
    if semitones.is_nan() {
        return 1.0;
    }
    exp2_exact_f32(semitones / SEMITONES_PER_OCTAVE_F32)
}

#[inline]
#[must_use]
fn sin_octant_f32(u: f32) -> f32 {
    let u2 = u * u;
    u * (1.0 + u2 * (SIN_POLY_C3 + u2 * (SIN_POLY_C5 + u2 * (SIN_POLY_C7 + u2 * SIN_POLY_C9))))
}

#[inline]
#[must_use]
fn cos_octant_f32(u: f32) -> f32 {
    let u2 = u * u;
    1.0 + u2 * (COS_POLY_C2 + u2 * (COS_POLY_C4 + u2 * (COS_POLY_C6 + u2 * COS_POLY_C8)))
}

/// Pure-`f32` `sin(t * pi / 2)` for `t in [0.0, 1.0]` (`<= 1 ULP`, `0` `libm::sinf`/`f64`).
#[inline]
#[must_use]
fn quarter_turn_sin_f32(t: f32) -> f32 {
    let tc = t.clamp(0.0, 1.0);
    if tc <= HALF_UNIT {
        sin_octant_f32(tc * core::f32::consts::FRAC_PI_2)
    } else {
        cos_octant_f32((1.0 - tc) * core::f32::consts::FRAC_PI_2)
    }
}

/// Pure-`f32` `cos(t * pi / 2)` for `t in [0.0, 1.0]` (`<= 1 ULP`, `0` `libm::cosf`/`f64`).
#[inline]
#[must_use]
fn quarter_turn_cos_f32(t: f32) -> f32 {
    let tc = t.clamp(0.0, 1.0);
    if tc <= HALF_UNIT {
        cos_octant_f32(tc * core::f32::consts::FRAC_PI_2)
    } else {
        sin_octant_f32((1.0 - tc) * core::f32::consts::FRAC_PI_2)
    }
}

/// Round-robin sample selection mode.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum RoundRobinMode {
    /// Deterministic sequential cycle (`0, 1, ..., seq_length - 1, 0, ...`).
    #[default]
    Cycle = 0,
    /// Uniform pseudo-random selection across `0..seq_length`.
    Random = 1,
    /// Uniform pseudo-random selection guaranteed never to repeat the immediately
    /// preceding index when `seq_length >= 2`.
    RandomNoRepeat = 2,
}

impl RoundRobinMode {
    /// Converts a raw integer into a [`RoundRobinMode`].
    #[inline]
    #[must_use]
    pub const fn from_u8(val: u8) -> Self {
        match val {
            1 => Self::Random,
            2 => Self::RandomNoRepeat,
            _ => Self::Cycle,
        }
    }

    /// Converts a control float into a [`RoundRobinMode`].
    #[inline]
    #[must_use]
    pub const fn from_f32(val: f32) -> Self {
        if val >= 1.5 {
            Self::RandomNoRepeat
        } else if val >= 0.5 {
            Self::Random
        } else {
            Self::Cycle
        }
    }
}

/// Advances a 32-bit Xorshift PRNG state and returns the new non-zero state.
#[inline]
pub const fn xorshift32(state: &mut u32) -> u32 {
    let mut x = if *state == 0 { 0x9E37_79B9 } else { *state };
    x ^= x << 13;
    x ^= x >> 17;
    x ^= x << 5;
    *state = x;
    x
}

/// Selects the next 0-indexed round-robin variation index in `0..seq_length`
/// without heap allocation or rejection-sampling loops.
#[inline]
pub fn select_round_robin(
    mode: RoundRobinMode,
    seq_length: u8,
    rr_counter: &mut u8,
    last_rr_idx: &mut u8,
    rng_state: &mut u32,
) -> u8 {
    if seq_length <= 1 {
        *rr_counter = 0;
        *last_rr_idx = 0;
        return 0;
    }

    match mode {
        RoundRobinMode::Cycle => {
            let idx = *rr_counter % seq_length;
            *rr_counter = rr_counter.wrapping_add(1) % seq_length;
            *last_rr_idx = idx;
            idx
        }
        RoundRobinMode::Random => {
            let r = xorshift32(rng_state);
            let idx = (r % u32::from(seq_length)) as u8;
            *last_rr_idx = idx;
            idx
        }
        RoundRobinMode::RandomNoRepeat => {
            let r = xorshift32(rng_state);
            let idx = if *last_rr_idx < seq_length {
                let offset = 1 + (r % u32::from(seq_length - 1)) as u8;
                (*last_rr_idx + offset) % seq_length
            } else {
                (r % u32::from(seq_length)) as u8
            };
            *last_rr_idx = idx;
            idx
        }
    }
}

/// Computes the equal-power (`cos`/`sin`) velocity crossfade weight in `[0.0, 1.0]`.
///
/// Evaluates the weight for a zone or layer spanning `[vel_low, vel_high]` with crossfade widths
/// `vel_xfade_low` (fade-in at bottom of zone) and `vel_xfade_high` (fade-out at top of zone).
/// When two adjacent zones overlap over `[a, b]` such that the lower zone has
/// `vel_high = b, vel_xfade_high = b - a` and the upper zone has
/// `vel_low = a, vel_xfade_low = b - a`, their weights `w_1 = cos(t * pi / 2)`
/// and `w_2 = sin(t * pi / 2)` satisfy `w_1^2 + w_2^2 = 1.0`.
#[inline]
#[must_use]
pub fn compute_velocity_xfade_weight(
    velocity_u8: u8,
    vel_low: u8,
    vel_high: u8,
    vel_xfade_low: u8,
    vel_xfade_high: u8,
) -> f32 {
    if velocity_u8 < vel_low || velocity_u8 > vel_high {
        return 0.0;
    }

    let mut weight = 1.0_f32;

    if vel_xfade_low > 0 {
        let fade_end = vel_low.saturating_add(vel_xfade_low);
        if velocity_u8 < fade_end {
            let t = f32::from(velocity_u8 - vel_low) / f32::from(vel_xfade_low);
            weight *= quarter_turn_sin_f32(t);
        }
    }

    if vel_xfade_high > 0 {
        let fade_start = vel_high.saturating_sub(vel_xfade_high);
        if velocity_u8 > fade_start {
            let t = f32::from(velocity_u8 - fade_start) / f32::from(vel_xfade_high);
            weight *= quarter_turn_cos_f32(t);
        }
    }

    weight
}

/// A single sample layer within a drum pad articulation (supporting velocity zones
/// and round-robin variations).
#[derive(Debug, Clone)]
pub struct DrumSampleLayer {
    /// Raw mono audio samples for this layer.
    pub samples: Arc<Vec<f32>>,
    /// Optional pre-filtered bandlimited MIP-map pyramid for alias-free upward pitch shifting.
    pub mip_map: Option<Arc<MipMappedSampleBuffer>>,
    /// Minimum MIDI velocity (`1..=127`).
    pub vel_low: u8,
    /// Maximum MIDI velocity (`1..=127`).
    pub vel_high: u8,
    /// Equal-power fade-in width in MIDI velocity steps at the bottom of the zone.
    pub vel_xfade_low: u8,
    /// Equal-power fade-out width in MIDI velocity steps at the top of the zone.
    pub vel_xfade_high: u8,
    /// Round-robin group index (`0..MAX_RR_GROUPS`).
    pub rr_group: u8,
    /// 0-indexed position within the round-robin sequence (`0..seq_length`).
    pub seq_position: u8,
    /// Total length of the round-robin sequence (`1` = no RR).
    pub seq_length: u8,
    /// Linear layer trim gain.
    pub gain: f32,
    /// Layer pitch offset in semitones.
    pub tune_semitones: f32,
}

impl DrumSampleLayer {
    /// Creates a full-velocity single-sample layer (`vel 1..=127`, `seq_length = 1`).
    #[must_use]
    pub fn new_full_range(samples: Arc<Vec<f32>>) -> Self {
        let mip_map = if samples.is_empty() {
            None
        } else {
            Some(Arc::new(MipMappedSampleBuffer::from_mono(&samples)))
        };
        Self {
            samples,
            mip_map,
            vel_low: 1,
            vel_high: 127,
            vel_xfade_low: 0,
            vel_xfade_high: 0,
            rr_group: 0,
            seq_position: 0,
            seq_length: 1,
            gain: 1.0,
            tune_semitones: 0.0,
        }
    }
}

/// Articulation result for a single triggered layer on a drum pad hit.
#[derive(Debug, Clone, Copy)]
pub struct TriggeredDrumLayer {
    /// Index into `DrumPadArticulation::layers`.
    pub layer_idx: usize,
    /// Equal-power velocity crossfade weight in `[0.0, 1.0]`.
    pub xfade_weight: f32,
    /// Evaluated velocity amplitude gain from `VelocityMatrix`.
    pub amp_gain: f32,
    /// Per-hit lowpass filter cutoff in Hz (`vel_to_cutoff_st` applied).
    pub lp_cutoff_hz: f32,
    /// Per-hit decay multiplier (`1.0` at nominal velocity).
    pub decay_mult: f32,
    /// Normalized sample start offset (`0.0` on hard hits, deeper into sample on soft ghost notes).
    pub sample_start_offset: f32,
    /// Selected round-robin variation index (`0..seq_length`).
    pub seq_position: u8,
}

/// Fixed-capacity stack collection of layers triggered by a single drum pad hit.
#[derive(Debug, Clone, Copy)]
pub struct TriggeredDrumLayers {
    items: [TriggeredDrumLayer; MAX_TRIGGERED_DRUM_LAYERS],
    len: usize,
}

impl TriggeredDrumLayers {
    /// Returns the slice of triggered layers.
    #[inline]
    #[must_use]
    pub fn as_slice(&self) -> &[TriggeredDrumLayer] {
        &self.items[..self.len]
    }

    /// Returns the number of triggered layers.
    #[inline]
    #[must_use]
    pub const fn len(&self) -> usize {
        self.len
    }

    /// Returns `true` if no layers matched.
    #[inline]
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }
}

/// Per-pad multi-velocity and round-robin sample articulation state.
#[derive(Debug, Clone)]
pub struct DrumPadArticulation {
    /// Sample layers assigned to this pad.
    pub layers: Vec<DrumSampleLayer>,
    /// Round-robin selection mode.
    pub rr_mode: RoundRobinMode,
    /// Per-group sequential counter (`0..MAX_RR_GROUPS`).
    pub rr_counter: [u8; MAX_RR_GROUPS],
    /// Per-group last played variation index (`u8::MAX` if none yet).
    pub last_rr_idx: [u8; MAX_RR_GROUPS],
    /// Velocity modulation matrix for this pad.
    pub velocity_matrix: VelocityMatrix,
    /// Velocity-to-decay scaling (`[-1.0, 1.0]`, positive = longer decay on hard hits).
    pub vel_to_decay: f32,
    /// Base lowpass filter cutoff in Hz before velocity modulation.
    pub base_lp_cutoff_hz: f32,
    /// Source sample rate in Hz for samples loaded on this pad (`0.0` = match engine rate).
    pub sample_rate: f32,
}

impl Default for DrumPadArticulation {
    fn default() -> Self {
        Self {
            layers: Vec::new(),
            rr_mode: RoundRobinMode::Cycle,
            rr_counter: [0; MAX_RR_GROUPS],
            last_rr_idx: [u8::MAX; MAX_RR_GROUPS],
            velocity_matrix: VelocityMatrix::default_sampler_or_drum(),
            vel_to_decay: 0.25,
            base_lp_cutoff_hz: 14000.0,
            sample_rate: 0.0,
        }
    }
}

impl DrumPadArticulation {
    /// Evaluates velocity modulation for a normalized/MIDI velocity value.
    #[inline]
    #[must_use]
    pub fn evaluate_velocity(&self, velocity: f32) -> EvaluatedVelocityMod {
        self.velocity_matrix.evaluate_midi_velocity(velocity)
    }

    /// Selects and triggers all matching velocity-crossfade and round-robin layers
    /// for a drum hit at `velocity` (accepts either `[0.0, 1.0]` or `1..=127`).
    pub fn trigger_layers(&mut self, velocity: f32, rng_state: &mut u32) -> TriggeredDrumLayers {
        let vel_norm = if velocity > 2.0 {
            (velocity * (1.0 / 127.0)).clamp(0.0, 1.0)
        } else {
            velocity.clamp(0.0, 1.0)
        };
        let vel_u8 = (vel_norm * 127.0).fast_round().clamp(1.0, 127.0) as u8;
        let vel_mod = self.velocity_matrix.evaluate_normalized(vel_norm, 0.5);

        let cutoff_ratio = crate::fast_math::semitone_ratio(vel_mod.cutoff_offset_st);
        let lp_cutoff_hz = (self.base_lp_cutoff_hz * cutoff_ratio).clamp(80.0, 20000.0);
        let decay_mult =
            (1.0 + self.vel_to_decay * (vel_mod.shaped_velocity - 0.5) * 0.8).clamp(0.25, 2.5);

        // Determine which RR groups have matching velocity layers and advance each active group once.
        let mut selected_rr = [u8::MAX; MAX_RR_GROUPS];
        for layer in &self.layers {
            if vel_u8 >= layer.vel_low && vel_u8 <= layer.vel_high {
                let grp = (layer.rr_group as usize).min(MAX_RR_GROUPS - 1);
                if selected_rr[grp] == u8::MAX {
                    let seq_len = layer.seq_length.max(1);
                    selected_rr[grp] = select_round_robin(
                        self.rr_mode,
                        seq_len,
                        &mut self.rr_counter[grp],
                        &mut self.last_rr_idx[grp],
                        rng_state,
                    );
                }
            }
        }

        let dummy = TriggeredDrumLayer {
            layer_idx: 0,
            xfade_weight: 0.0,
            amp_gain: 0.0,
            lp_cutoff_hz: 20000.0,
            decay_mult: 1.0,
            sample_start_offset: 0.0,
            seq_position: 0,
        };
        let mut out = TriggeredDrumLayers {
            items: [dummy; MAX_TRIGGERED_DRUM_LAYERS],
            len: 0,
        };

        for (layer_idx, layer) in self.layers.iter().enumerate() {
            if out.len >= MAX_TRIGGERED_DRUM_LAYERS {
                break;
            }
            if vel_u8 < layer.vel_low || vel_u8 > layer.vel_high {
                continue;
            }
            let grp = (layer.rr_group as usize).min(MAX_RR_GROUPS - 1);
            let target_seq = selected_rr[grp];
            if layer.seq_length > 1 && layer.seq_position != target_seq {
                continue;
            }
            let xfade_weight = compute_velocity_xfade_weight(
                vel_u8,
                layer.vel_low,
                layer.vel_high,
                layer.vel_xfade_low,
                layer.vel_xfade_high,
            );
            if xfade_weight <= 1e-6 {
                continue;
            }
            out.items[out.len] = TriggeredDrumLayer {
                layer_idx,
                xfade_weight,
                amp_gain: vel_mod.amp_gain * layer.gain,
                lp_cutoff_hz,
                decay_mult,
                sample_start_offset: vel_mod.sample_start_offset,
                seq_position: layer.seq_position,
            };
            out.len += 1;
        }

        out
    }
}

impl super::ActiveDrumSample {
    /// Starts a 10 ms raised-cosine fast release fade-out (`F5.4`).
    #[inline]
    pub fn begin_fade_out(&mut self, sample_rate: f32) {
        if !self.fading {
            self.fading = true;
            let fade_samples =
                (crate::constants::FAST_RELEASE_TIME * sample_rate.max(1.0)).max(1.0);
            self.fade_step = 1.0 / fade_samples;
        }
    }

    /// Reads the authoritative Q0.32 fractional playhead offset, resyncing from `self.frac_pos`
    /// if an external caller modified `self.frac_pos` directly (`0` soft-float calls).
    #[inline]
    #[must_use]
    pub(crate) const fn frac_pos_q32_synced(&self) -> u32 {
        if self.frac_pos.to_bits() == self.synced_frac_bits {
            self.frac_pos_q32
        } else {
            let raw = crate::fast_math::f64_to_u64_q32_32_soft_free(self.frac_pos);
            let max_q32 = u32::MAX as u64;
            if raw > max_q32 { u32::MAX } else { raw as u32 }
        }
    }

    /// Stores the updated integer frame and Q0.32 fractional playhead while mirroring `frac_pos`
    /// (`0` soft-float calls).
    #[inline]
    pub(crate) const fn set_playhead_q32(&mut self, frame: usize, frac_q32: u32) {
        self.start_pos = frame;
        self.frac_pos_q32 = frac_q32;
        let mirrored = crate::fast_math::u64_q32_32_to_f64_soft_free(frac_q32 as u64);
        self.frac_pos = mirrored;
        self.synced_frac_bits = mirrored.to_bits();
    }
}

#[inline]
#[must_use]
fn mono_frame_sample(
    sample_slice: &[f32],
    frame_idx: usize,
    src_channels: usize,
    inv_ch: f32,
) -> f32 {
    match src_channels {
        1 => sample_slice[frame_idx],
        2 => {
            let base = frame_idx * 2;
            HALF_UNIT * (sample_slice[base] + sample_slice[base + 1])
        }
        other => {
            let base = frame_idx * other;
            let mut sum = 0.0_f32;
            for c in 0..other {
                sum += sample_slice[base + c];
            }
            sum * inv_ch
        }
    }
}

/// Renders `out_frames` of a triggered drum sample with bandlimited Kaiser-sinc (`rate > 1.0001`)
/// or 4-point Hermite interpolation (`rate <= 1.0001`), exact one-pole velocity LPF (`F5.13`),
/// raised-cosine slice start/end fades (`F5.5`), and 10 ms choke/steal fade-out (`F5.4`).
pub(crate) struct DrumSampleRenderParams<'a> {
    pub sample_data: &'a [f32],
    pub src_channels: usize,
    pub end_pos: usize,
    pub rate: f32,
    pub engine_sr: f32,
    pub comp: f32,
    pub start_frame: usize,
    pub out_frames: usize,
    pub channels: usize,
}

#[derive(Clone, Copy)]
struct EdgeFadeSpec {
    apply_edge_fades: bool,
    slice_start_q32: u64,
    end_q32: u64,
    fade_in_q32: u64,
    fade_out_q32: u64,
    fade_in_end_q32: u64,
    fade_out_start_q32: u64,
    inv_fade_in: f32,
    inv_fade_out: f32,
}

impl EdgeFadeSpec {
    #[inline]
    #[must_use]
    fn from_slice_bounds(
        slice_start_pos: usize,
        end_pos: usize,
        total_frames: usize,
        engine_sr: f32,
        safe_rate: f32,
    ) -> Self {
        let safe_end = end_pos.min(MAX_Q32_DRUM_FRAMES);
        let safe_slice_start = slice_start_pos.min(safe_end);
        let slice_len = safe_end.saturating_sub(safe_slice_start) as f32;
        let fade_in_samples =
            (EDGE_FADE_IN_SECS * engine_sr * safe_rate).min(slice_len * MAX_EDGE_FADE_FRAC);
        let fade_out_samples =
            (EDGE_FADE_OUT_SECS * engine_sr * safe_rate).min(slice_len * MAX_EDGE_FADE_FRAC);
        let apply_edge_fades = safe_slice_start > 0
            || end_pos < total_frames
            || total_frames >= MIN_EDGE_FADE_LEN_FRAMES;
        let slice_start_q32 = (safe_slice_start as u64) << crate::fast_math::Q32_SHIFT;
        let end_q32 = (safe_end as u64) << crate::fast_math::Q32_SHIFT;
        let fade_in_q32 = if apply_edge_fades && fade_in_samples > 1.0 {
            crate::fast_math::f32_to_u64_q32_32_soft_free(fade_in_samples)
        } else {
            0
        };
        let fade_out_q32 = if apply_edge_fades && fade_out_samples > 1.0 {
            crate::fast_math::f32_to_u64_q32_32_soft_free(fade_out_samples)
        } else {
            0
        };
        Self {
            apply_edge_fades,
            slice_start_q32,
            end_q32,
            fade_in_q32,
            fade_out_q32,
            fade_in_end_q32: slice_start_q32.saturating_add(fade_in_q32),
            fade_out_start_q32: end_q32.saturating_sub(fade_out_q32),
            inv_fade_in: if fade_in_q32 > 0 {
                1.0 / fade_in_samples
            } else {
                0.0
            },
            inv_fade_out: if fade_out_q32 > 0 {
                1.0 / fade_out_samples
            } else {
                0.0
            },
        }
    }

    #[inline(always)]
    fn step_env_gain(&self, pos_q32: u64, sample: &mut super::ActiveDrumSample) -> f32 {
        let mut env_gain = 1.0_f32;
        if self.apply_edge_fades {
            if self.fade_in_q32 > 0 && pos_q32 < self.fade_in_end_q32 {
                let dist_q32 = pos_q32.saturating_sub(self.slice_start_q32);
                let t = (crate::fast_math::u64_q32_32_to_f32_soft_free(dist_q32)
                    * self.inv_fade_in)
                    .clamp(0.0, 1.0);
                env_gain *=
                    HALF_UNIT * (1.0 - crate::fast_math::fast_cos(core::f32::consts::PI * t));
            }
            if self.fade_out_q32 > 0 && pos_q32 > self.fade_out_start_q32 {
                let dist_q32 = self.end_q32.saturating_sub(pos_q32);
                let t = (crate::fast_math::u64_q32_32_to_f32_soft_free(dist_q32)
                    * self.inv_fade_out)
                    .clamp(0.0, 1.0);
                env_gain *=
                    HALF_UNIT * (1.0 - crate::fast_math::fast_cos(core::f32::consts::PI * t));
            }
        }
        if sample.fading {
            let g = sample.fade_gain.clamp(0.0, 1.0);
            env_gain *= HALF_UNIT * (1.0 - crate::fast_math::fast_cos(core::f32::consts::PI * g));
            sample.fade_gain = (sample.fade_gain - sample.fade_step).max(0.0);
        }
        env_gain
    }
}

#[inline(always)]
#[must_use]
fn interpolate_drum_sample_frame(
    sample_slice: &[f32],
    (idx0, end_pos, src_channels): (usize, usize, usize),
    frac: f32,
    inv_src_ch: f32,
    (use_sinc, sinc_tier, safe_rate): (bool, usize, f32),
) -> f32 {
    if use_sinc {
        match src_channels {
            1 => crate::dsp::sinc_interp::sinc_interp_bandlimited_mono_with_tier(
                sample_slice,
                idx0,
                frac,
                sinc_tier,
            ),
            2 => {
                let (l, r) = crate::dsp::sinc_interp::sinc_interp_bandlimited_stereo_with_tier(
                    sample_slice,
                    idx0,
                    frac,
                    sinc_tier,
                );
                HALF_UNIT * (l + r)
            }
            other => {
                let mut sum = 0.0_f32;
                for c in 0..other {
                    sum += crate::dsp::sinc_interp::sinc_interp_bandlimited_strided(
                        sample_slice,
                        idx0,
                        frac,
                        other,
                        c,
                        safe_rate,
                    );
                }
                sum * inv_src_ch
            }
        }
    } else {
        let max_idx = (end_pos - 1) as isize;
        let base = idx0 as isize;
        let s0 = mono_frame_sample(
            sample_slice,
            (base - 1).clamp(0, max_idx) as usize,
            src_channels,
            inv_src_ch,
        );
        let s1 = mono_frame_sample(sample_slice, idx0, src_channels, inv_src_ch);
        let s2 = mono_frame_sample(
            sample_slice,
            (base + 1).clamp(0, max_idx) as usize,
            src_channels,
            inv_src_ch,
        );
        let s3 = mono_frame_sample(
            sample_slice,
            (base + 2).clamp(0, max_idx) as usize,
            src_channels,
            inv_src_ch,
        );
        crate::dsp::hermite_interp(s0, s1, s2, s3, frac)
    }
}

pub(crate) fn render_drum_sample_frames(
    sample: &mut super::ActiveDrumSample,
    params: &DrumSampleRenderParams<'_>,
    out_raw: &mut [f32],
) {
    let src_channels = params.src_channels.max(1);
    let total_frames = params.sample_data.len() / src_channels;
    let end_pos = params.end_pos.min(total_frames);
    if end_pos == 0 || sample.start_pos >= end_pos {
        sample.set_playhead_q32(end_pos, 0);
        return;
    }
    let safe_rate = if params.rate.is_finite() && params.rate > 0.0 {
        params.rate.min(MAX_DRUM_PLAYBACK_RATE)
    } else {
        0.0
    };
    let engine_sr = if params.engine_sr.is_finite() && params.engine_sr > 0.0 {
        params.engine_sr
    } else {
        crate::constants::DEFAULT_SAMPLE_RATE
    };
    let use_lp = sample.lp_cutoff_hz < LP_BYPASS_CUTOFF_HZ;
    let alpha = if use_lp {
        crate::dsp::drums::one_pole_lp_coeff(sample.lp_cutoff_hz, engine_sr)
    } else {
        1.0
    };
    let inv_src_ch = 1.0_f32 / (src_channels as f32);
    let sample_slice = &params.sample_data[..end_pos * src_channels];
    let fades = EdgeFadeSpec::from_slice_bounds(
        sample.slice_start_pos,
        end_pos,
        total_frames,
        engine_sr,
        safe_rate,
    );
    let use_sinc = safe_rate > SINC_RATE_THRESHOLD;
    let sinc_tier = if use_sinc {
        crate::dsp::sinc_interp::select_bandlimited_sinc_tier(safe_rate)
    } else {
        0
    };
    let safe_end = end_pos.min(MAX_Q32_DRUM_FRAMES);
    let init_frame = sample.start_pos.min(safe_end);
    let mut pos_q32 = ((init_frame as u64) << crate::fast_math::Q32_SHIFT)
        | u64::from(sample.frac_pos_q32_synced());
    let step_q32 = crate::fast_math::f32_to_u64_q32_32_soft_free(safe_rate);
    let target_comp = params.comp.clamp(0.0, 1.0);
    let comp_smooth_a = crate::dsp::drums::one_pole_lp_coeff(COMP_PARAM_SMOOTH_HZ, engine_sr);

    for i in 0..params.out_frames {
        if (sample.fading && sample.fade_gain <= 0.0) || pos_q32 >= fades.end_q32 {
            sample.set_playhead_q32(end_pos, 0);
            return;
        }
        let idx0 = ((pos_q32 >> crate::fast_math::Q32_SHIFT) as usize).min(end_pos - 1);
        let frac = ((pos_q32 as u32) >> Q32_FRAC_TO_Q24_SHIFT) as f32 * Q24_INV_SCALE;
        let val = interpolate_drum_sample_frame(
            sample_slice,
            (idx0, end_pos, src_channels),
            frac,
            inv_src_ch,
            (use_sinc, sinc_tier, safe_rate),
        );
        sample.lp_state += alpha * (val - sample.lp_state);
        let filtered = if use_lp { sample.lp_state } else { val };
        let env_gain = fades.step_env_gain(pos_q32, sample);
        let scaled = filtered * sample.velocity * env_gain;
        sample.comp_smooth += comp_smooth_a * (target_comp - sample.comp_smooth);
        let comp = sample.comp_smooth;
        let out_s = if comp > COMP_ACTIVE_EPS {
            super::render::smooth_pad_saturate(scaled * (1.0 + comp * COMP_DRIVE_SCALE))
        } else {
            scaled
        };
        let start_idx = (params.start_frame + i) * params.channels;
        for ch in 0..params.channels {
            if start_idx + ch < out_raw.len() {
                out_raw[start_idx + ch] += out_s;
            }
        }
        pos_q32 = pos_q32.saturating_add(step_q32);
    }

    if (sample.fading && sample.fade_gain <= 0.0) || pos_q32 >= fades.end_q32 {
        sample.set_playhead_q32(end_pos, 0);
    } else {
        let final_frame = ((pos_q32 >> crate::fast_math::Q32_SHIFT) as usize).min(end_pos);
        sample.set_playhead_q32(final_frame, pos_q32 as u32);
    }
}
