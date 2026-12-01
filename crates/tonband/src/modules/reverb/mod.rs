//! Multi-mode stereo reverberation module (`FDN`, `Spring`, `Shimmer`, `Plate`, `Gated`).
//!
//! Includes 4-stage series Schroeder allpass input diffusion, 8-line Householder FDN
//! with quadrature LFO fractional delay modulation, exact sample-rate-invariant `rt60`
//! per-line loop gains, zero-allocation room `size` scaling, 8-tap asymmetric stereo
//! early reflections (`er_level`), dispersive allpass `SpringReverb`, write-safe dual-grain
//! octave `ShimmerReverb`, bright studio `Plate`, and 1980s nonlinear `Gated` drum reverb.

mod early;
mod fdn;
mod modes;
mod render;
mod state;
#[cfg(test)]
mod tests;

use alloc::{vec, vec::Vec};

use audio_engine_macros::audio_node;
pub use early::{
    ER_TAP_TIMES_L_MS, ER_TAP_TIMES_R_MS, EarlyReflectionOffsets, GATED_BASE_DECAY_HOLD_SECS,
    GATED_CLOSE_SECS, GATED_MAX_RT60_HOLD_SECS, GATED_MIN_RT60_HOLD_SECS,
    GATED_SPAN_DECAY_HOLD_SECS, GATED_TRIGGER_THRESHOLD, GatedReverbEnvelope, NUM_ER_TAPS,
    compute_gated_hold_seconds,
};
pub use fdn::{
    ALLPASS_DIFFUSION_GAIN, DEFAULT_DAMPING, DEFAULT_ER_LEVEL, DEFAULT_FEEDBACK,
    DEFAULT_HIGH_DAMPING_HZ, DEFAULT_LOW_RT60_MULT, DEFAULT_MOD_DEPTH_SAMPLES, DEFAULT_MOD_RATE_HZ,
    DEFAULT_REVERB_SAMPLE_RATE_HZ, DEFAULT_RT60_SECONDS, DEFAULT_SIZE, DIFFUSER_BASE_SIZES,
    FDN_BASE_SIZES, FDN_LFO_RATE_MULTS, FdnReverb, GATED_ALLPASS_GAIN, GATED_SIZE_SCALE,
    LOW_CROSSOVER_HZ, MAX_BUFFER_SCALE, MAX_DAMPING, MAX_DECAY, MAX_ER_LEVEL, MAX_HIGH_DAMPING_HZ,
    MAX_LOW_RT60_MULT, MAX_MOD_DEPTH_SAMPLES, MAX_MOD_RATE_HZ, MAX_REVERB_SAMPLE_RATE_HZ,
    MAX_RT60_SECONDS, MAX_SAFE_REVERB_INPUT, MAX_SAFE_REVERB_OUTPUT, MAX_SAFE_REVERB_TANK,
    MAX_SIZE, MAX_SR_SCALE, MIN_DAMPING, MIN_DECAY, MIN_ER_LEVEL, MIN_HIGH_DAMPING_HZ,
    MIN_LOW_RT60_MULT, MIN_MOD_DEPTH_SAMPLES, MIN_MOD_RATE_HZ, MIN_REVERB_SAMPLE_RATE_HZ,
    MIN_RT60_SECONDS, MIN_SIZE, NUM_FDN_LINES, NUM_INPUT_DIFFUSERS, PLATE_ALLPASS_GAIN,
    PLATE_HF_SHEEN_MULT, PLATE_SIZE_SCALE, RT60_ACTIVE_THRESHOLD_SECONDS, SchroederAllpass,
    compute_rt60_line_gain, sanitize_reverb_param, sanitize_reverb_sample,
    sanitize_reverb_sample_rate_f32, sanitize_reverb_sample_rate_f64, wp_index,
};
pub use modes::{
    NUM_SPRINGS, SHIMMER_BUFFER_SIZE, SHIMMER_MAX_TAP_FACTOR, SPRING_BUFFER_SIZE, ShimmerReverb,
    SpringReverb,
};
pub use state::{
    PARAM_DAMPING, PARAM_DECAY, PARAM_ER_LEVEL, PARAM_HIGH_DAMPING_HZ, PARAM_LOW_RT60_MULT,
    PARAM_MIX, PARAM_MOD_DEPTH, PARAM_MOD_RATE, PARAM_MODE, PARAM_PRE_DELAY, PARAM_RT60,
    PARAM_SEND_LEVEL, PARAM_SHIMMER, PARAM_SIZE, PARAM_TENSION, PARAM_WIDTH, ReverbMode,
    ReverbParam, ReverbState,
};

use self::early::{
    GATED_BASE_ER_BLEND, GATED_CLOSED_TANK_FEEDBACK, GATED_CLUSTER_GAIN, GATED_EXTRA_ER_BLEND,
    GATED_OPEN_TANK_FEEDBACK,
};
use crate::{
    fast_math::FastMathExt,
    graph::{AudioBufferPool, ProcessContext},
};

const DEFAULT_SAMPLE_RATE: f32 = DEFAULT_REVERB_SAMPLE_RATE_HZ;
/// Power-of-two pre-delay and early-reflection ring size (`65,536` hosted, `32,768` bare-metal).
pub const PRE_DELAY_SIZE: usize = if cfg!(target_os = "none") {
    32_768
} else {
    65_536
};
const PRE_DELAY_MASK: usize = PRE_DELAY_SIZE - 1;
pub(crate) const MS_TO_SECONDS: f32 = 0.001;
const DEFAULT_MIX: f32 = 0.3;
const DEFAULT_SEND_LEVEL: f32 = 1.0;
pub(crate) const MIN_UNIT_PARAM: f32 = 0.0;
pub(crate) const MAX_UNIT_PARAM: f32 = 1.0;
pub(crate) const MIN_PRE_DELAY_MS: f32 = 0.0;
pub(crate) const MAX_PRE_DELAY_MS: f32 = 200.0;
pub(crate) const MIN_WIDTH: f32 = 0.0;
pub(crate) const MAX_WIDTH: f32 = 2.0;
pub(crate) const MIN_MODE: f32 = 0.0;
pub(crate) const MAX_MODE: f32 = 4.0;
pub(crate) const HALF_SCALE: f32 = 0.5;
const EARLY_SIDE_GAIN: f32 = 0.03;
const WET_HP_CUTOFF_HZ: f32 = 175.0;
/// Slightly higher wet high-pass cutoff (Hz) keeping studio plate tails crisp and mud-free.
const PLATE_WET_HP_CUTOFF_HZ: f32 = 185.0;
/// Subtle immediate diffuse studio plate onset tap gain for instant attack sheen.
const PLATE_IMMEDIATE_ONSET_GAIN: f32 = 0.14;
/// Built-in early plate dispersion cluster level giving immediate dense studio plate build-up.
const PLATE_BASE_ER_GAIN: f32 = 0.18;
/// Lush chorus-like tank modulation depth multiplier for [`ReverbMode::Plate`].
const PLATE_MOD_DEPTH_MULT: f32 = 1.25;
const STEREO_PREDELAY_OFFSET_SAMPLES_44K1: f32 = 11.0;
/// Time constant in seconds of the `send_level` ramp.
const SEND_LEVEL_SMOOTH_SECONDS: f32 = 0.012;
/// Time constant in seconds for `mix`, `decay`, `damping`, and `er_level` smoothers (~2.26 ms).
const PARAM_SMOOTH_SECONDS: f32 = 0.002_26;
/// Peak output floor below which the silence gate may engage once `silent_tail_remaining` expires.
const TAIL_GATE_FLOOR: f32 = 1.0e-5;
/// Input magnitude threshold above which the reverb tail hold counter stays armed.
const INPUT_ACTIVE_FLOOR: f32 = 1.0e-9;
/// Threshold below which `er_level` skips the 8-tap early-reflection read entirely.
const ER_BYPASS_EPSILON: f32 = 1.0e-6;
/// Sentinel feedback value used during `reset_impl()` to invalidate `FdnReverb`'s cache.
const FDN_CACHE_INVALID_SENTINEL: f32 = -10.0;
/// Sentinel sample-rate value used during `reset_impl()` so `FdnReverb::set_sample_rate` refreshes.
const FDN_SR_INVALID_SENTINEL: f32 = -1.0;

/// Stereo reverberation node.
#[audio_node]
#[node(
    name = "Reverb",
    doc = "docs/modules/reverb.md",
    bypassable,
    manual_state
)]
#[inputs(
    r#in(Audio, required, doc = "Stereo Input"),
    mix(Control, default = 0.3, min = 0.0, max = 1.0, doc = "Mix (0-1)"),
    decay(Control, default = 0.5, min = 0.0, max = 0.999, doc = "Decay (0-1)"),
    damping(Control, default = 0.5, min = 0.0, max = 0.999, doc = "Damping (0-1)"),
    pre_delay(
        Control,
        default = 20.0,
        min = 0.0,
        max = 200.0,
        unit = "ms",
        doc = "Pre-Delay (ms)"
    ),
    width(Control, default = 1.0, min = 0.0, max = 2.0, doc = "Width (0-2)"),
    mode(
        Control,
        enum_type = ReverbMode,
        default = 0.0,
        doc = "Reverb Mode (0: Fdn, 1: Spring, 2: Shimmer, 3: Plate, 4: Gated)"
    ),
    tension(Control, default = 0.5, min = 0.0, max = 1.0, doc = "Spring tension"),
    shimmer(Control, default = 0.5, min = 0.0, max = 1.0, doc = "Shimmer amount"),
    send_level(
        Control,
        default = 1.0,
        min = 0.0,
        max = 1.0,
        doc = "Output/send level (0-1). 1.0 = unity/neutral."
    ),
    mod_rate(
        Control,
        default = 0.35,
        min = 0.0,
        max = 10.0,
        unit = "Hz",
        doc = "FDN LFO modulation rate in Hz"
    ),
    mod_depth(
        Control,
        default = 1.8,
        min = 0.0,
        max = 32.0,
        unit = "samples",
        doc = "FDN LFO fractional delay modulation depth in samples"
    ),
    low_rt60_mult(
        Control,
        default = 1.0,
        min = 0.2,
        max = 4.0,
        doc = "Low-frequency (< 250 Hz) RT60 decay time multiplier"
    ),
    high_damping_hz(
        Control,
        default = 6800.0,
        min = 500.0,
        max = 20000.0,
        unit = "Hz",
        doc = "High-frequency damping crossover cutoff in Hz"
    ),
    rt60(
        Control,
        default = 0.0,
        min = 0.0,
        max = 30.0,
        unit = "s",
        doc = "Physical RT60 decay time in seconds (0 = use decay)"
    ),
    size(
        Control,
        default = 1.0,
        min = 0.25,
        max = 2.0,
        doc = "Room/tank delay-line size multiplier (0.25-2.0)"
    ),
    er_level(
        Control,
        default = 0.0,
        min = 0.0,
        max = 1.0,
        doc = "Discrete multi-tap stereo early-reflection blend level (0-1)"
    )
)]
#[outputs(out(Audio, required, doc = "Stereo Output"))]
#[derive(Debug)]
pub struct ReverbNode {
    pub mix: f32,
    pub decay: f32,
    pub damping: f32,
    pub pre_delay: f32,
    pub width: f32,
    pub mode: f32,
    pub tension: f32,
    pub shimmer: f32,
    pub send_level: f32,
    pub mod_rate: f32,
    pub mod_depth: f32,
    pub low_rt60_mult: f32,
    pub high_damping_hz: f32,
    /// Physical RT60 decay time in seconds (`<= 0.01` leaves legacy `decay` untouched).
    pub rt60: f32,
    /// Room/tank delay-length size multiplier (`0.25..=2.0`, default `1.0`).
    pub size: f32,
    /// Discrete multi-tap stereo early-reflection level (`0.0..=1.0`, default `0.0`).
    pub er_level: f32,
    pub fdn: alloc::boxed::Box<FdnReverb>,
    pub spring: SpringReverb,
    pub shimmer_dsp: ShimmerReverb,
    pub pre_delay_l: Vec<f32>,
    pub pre_delay_r: Vec<f32>,
    pub pre_delay_write: usize,
    pub wet_hp_prev_in_l: f32,
    pub wet_hp_prev_out_l: f32,
    pub wet_hp_prev_in_r: f32,
    pub wet_hp_prev_out_r: f32,
    pub sample_rate: f32,
    pub mix_smoother: crate::dsp::ParameterSmoother,
    pub decay_smoother: crate::dsp::ParameterSmoother,
    pub damping_smoother: crate::dsp::ParameterSmoother,
    /// Per-sample smoother preventing level clicks when automating `er_level`.
    pub er_level_smoother: crate::dsp::ParameterSmoother,
    pub silent_tail_remaining: usize,
    /// Per-sample ramp of `send_level` so automation never steps the output gain.
    pub send_level_smoother: crate::dsp::ParameterSmoother,
    /// Peak of the last silent-input block; gate engages once below `TAIL_GATE_FLOOR`.
    pub tail_peak: f32,
    /// Whether smoothers have been snapped on the opening audio block since creation or `reset()`.
    pub smoother_initialized: bool,
}

impl Default for ReverbNode {
    fn default() -> Self {
        Self {
            mix: DEFAULT_MIX,
            decay: DEFAULT_FEEDBACK,
            damping: DEFAULT_DAMPING,
            pre_delay: 20.0,
            width: 1.0,
            mode: 0.0,
            tension: HALF_SCALE,
            shimmer: HALF_SCALE,
            send_level: DEFAULT_SEND_LEVEL,
            mod_rate: DEFAULT_MOD_RATE_HZ,
            mod_depth: DEFAULT_MOD_DEPTH_SAMPLES,
            low_rt60_mult: DEFAULT_LOW_RT60_MULT,
            high_damping_hz: DEFAULT_HIGH_DAMPING_HZ,
            rt60: DEFAULT_RT60_SECONDS,
            size: DEFAULT_SIZE,
            er_level: DEFAULT_ER_LEVEL,
            fdn: alloc::boxed::Box::new(FdnReverb::new()),
            spring: SpringReverb::new(),
            shimmer_dsp: ShimmerReverb::new(),
            pre_delay_l: vec![0.0; PRE_DELAY_SIZE],
            pre_delay_r: vec![0.0; PRE_DELAY_SIZE],
            pre_delay_write: 0,
            wet_hp_prev_in_l: 0.0,
            wet_hp_prev_out_l: 0.0,
            wet_hp_prev_in_r: 0.0,
            wet_hp_prev_out_r: 0.0,
            sample_rate: DEFAULT_SAMPLE_RATE,
            mix_smoother: crate::dsp::ParameterSmoother::new_with_time_constant_f32(
                DEFAULT_MIX,
                PARAM_SMOOTH_SECONDS,
                DEFAULT_SAMPLE_RATE,
            ),
            decay_smoother: crate::dsp::ParameterSmoother::new_with_time_constant_f32(
                DEFAULT_FEEDBACK,
                PARAM_SMOOTH_SECONDS,
                DEFAULT_SAMPLE_RATE,
            ),
            damping_smoother: crate::dsp::ParameterSmoother::new_with_time_constant_f32(
                DEFAULT_DAMPING,
                PARAM_SMOOTH_SECONDS,
                DEFAULT_SAMPLE_RATE,
            ),
            er_level_smoother: crate::dsp::ParameterSmoother::new_with_time_constant_f32(
                DEFAULT_ER_LEVEL,
                PARAM_SMOOTH_SECONDS,
                DEFAULT_SAMPLE_RATE,
            ),
            silent_tail_remaining: 0,
            send_level_smoother: crate::dsp::ParameterSmoother::new_with_time_constant_f32(
                DEFAULT_SEND_LEVEL,
                SEND_LEVEL_SMOOTH_SECONDS,
                DEFAULT_SAMPLE_RATE,
            ),
            tail_peak: f32::MAX,
            smoother_initialized: false,
        }
    }
}

/// Precomputed block/frame constants for [`ReverbNode::process_frame`].
#[derive(Clone, Copy)]
pub(crate) struct ReverbFrameConfig {
    pre_delay_samples: usize,
    stereo_offset: usize,
    hp_pole: f32,
    mix: f32,
    decay: f32,
    er_level: f32,
    rt60: f32,
    er_offsets: EarlyReflectionOffsets,
    damping: Option<f32>,
    width: Option<f32>,
    tension: Option<f32>,
    shimmer: Option<f32>,
    mode: ReverbMode,
    sample_rate: f32,
}

impl ReverbFrameConfig {
    #[cfg(test)]
    #[inline(always)]
    #[must_use]
    pub(crate) fn new(
        pre_delay_samples: usize,
        (mix, decay): (f32, f32),
        mode: ReverbMode,
        sample_rate: f32,
    ) -> Self {
        Self::with_spatial(
            pre_delay_samples,
            (mix, decay),
            (0.0, 1.0, 0.0),
            mode,
            sample_rate,
        )
    }

    #[inline(always)]
    #[must_use]
    pub(crate) fn with_spatial(
        pre_delay_samples: usize,
        (mix, decay): (f32, f32),
        (rt60, size, er_level): (f32, f32, f32),
        mode: ReverbMode,
        sample_rate: f32,
    ) -> Self {
        let sr_safe = sanitize_reverb_sample_rate_f32(sample_rate);
        let stereo_offset =
            (((STEREO_PREDELAY_OFFSET_SAMPLES_44K1 * sr_safe) / DEFAULT_SAMPLE_RATE).fast_round()
                as usize)
                .max(1);
        let hp_hz = if mode == ReverbMode::Plate {
            PLATE_WET_HP_CUTOFF_HZ
        } else {
            WET_HP_CUTOFF_HZ
        };
        let hp_pole = crate::fast_math::fast_exp(-core::f32::consts::TAU * hp_hz / sr_safe)
            .clamp(0.85, 0.999);
        let er_offsets =
            EarlyReflectionOffsets::compute(pre_delay_samples, size, sr_safe, PRE_DELAY_SIZE);
        Self {
            pre_delay_samples,
            stereo_offset,
            hp_pole,
            mix,
            decay,
            er_level,
            rt60,
            er_offsets,
            damping: None,
            width: None,
            tension: None,
            shimmer: None,
            mode,
            sample_rate: sr_safe,
        }
    }
}

#[inline(always)]
#[must_use]
fn blend_mid_side(
    in_l: f32,
    in_r: f32,
    wet_l: f32,
    wet_r: f32,
    early_side: f32,
    width: f32,
    mix: f32,
) -> (f32, f32) {
    let mid = f32::midpoint(wet_l, wet_r);
    let side = ((wet_l - wet_r) * HALF_SCALE + early_side) * width;
    let dry = 1.0 - mix;
    (
        in_l * dry + (mid + side) * mix,
        in_r * dry + (mid - side) * mix,
    )
}

impl ReverbNode {
    fn update_smoother_sample_rate(&mut self, sample_rate: f32) {
        self.mix_smoother
            .set_alpha_from_time_constant_f32(PARAM_SMOOTH_SECONDS, sample_rate);
        self.decay_smoother
            .set_alpha_from_time_constant_f32(PARAM_SMOOTH_SECONDS, sample_rate);
        self.damping_smoother
            .set_alpha_from_time_constant_f32(PARAM_SMOOTH_SECONDS, sample_rate);
        self.er_level_smoother
            .set_alpha_from_time_constant_f32(PARAM_SMOOTH_SECONDS, sample_rate);
        self.send_level_smoother
            .set_alpha_from_time_constant_f32(SEND_LEVEL_SMOOTH_SECONDS, sample_rate);
    }

    #[inline]
    pub(crate) const fn snap_smoothers_immediate(&mut self) {
        let mix = sanitize_reverb_param(self.mix, DEFAULT_MIX, MIN_UNIT_PARAM, MAX_UNIT_PARAM);
        let dec = sanitize_reverb_param(self.decay, DEFAULT_FEEDBACK, MIN_DECAY, MAX_DECAY);
        let damp = sanitize_reverb_param(self.damping, DEFAULT_DAMPING, MIN_DAMPING, MAX_DAMPING);
        let er = sanitize_reverb_param(self.er_level, DEFAULT_ER_LEVEL, MIN_ER_LEVEL, MAX_ER_LEVEL);
        let send = sanitize_reverb_param(self.send_level, DEFAULT_SEND_LEVEL, 0.0, MAX_UNIT_PARAM);
        self.mix_smoother.set_immediate(mix);
        self.decay_smoother.set_immediate(dec);
        self.damping_smoother.set_immediate(damp);
        self.er_level_smoother.set_immediate(er);
        self.send_level_smoother.set_immediate(send);
    }

    pub fn activate_impl(&mut self, sample_rate: f64, _max_frames: usize) {
        let sr_f32 = sanitize_reverb_sample_rate_f64(sample_rate);
        self.sample_rate = sr_f32;
        self.fdn.set_sample_rate(sr_f32);
        self.update_smoother_sample_rate(sr_f32);
    }

    #[inline]
    pub(crate) fn sync_fdn_params(&mut self) {
        let mode = self.mode_enum();
        let (size_scale, ap_gain, sheen) = mode.fdn_voicing();
        self.fdn.set_mode_voicing(size_scale, ap_gain, sheen);
        self.fdn.set_size(self.size);
        self.fdn.set_feedback(self.decay);
        self.fdn.set_damping(self.damping);
        self.fdn.set_mod_rate(self.mod_rate);
        let eff_depth = if mode == ReverbMode::Plate {
            (self.mod_depth * PLATE_MOD_DEPTH_MULT).min(MAX_MOD_DEPTH_SAMPLES)
        } else {
            self.mod_depth
        };
        self.fdn.set_mod_depth(eff_depth);
        self.fdn.set_low_rt60_mult(self.low_rt60_mult);
        self.fdn.set_high_damping_hz(self.high_damping_hz);
        let fdn_rt60 = if mode == ReverbMode::Gated {
            0.0
        } else {
            self.rt60
        };
        self.fdn.set_rt60(fdn_rt60);
    }

    pub const fn poll_status_impl(&mut self) -> Option<crate::status::StatusUpdate> {
        None
    }

    #[must_use]
    pub const fn active_voices_impl(&self) -> u32 {
        0
    }

    pub const fn get_midi_output_impl(&mut self) -> Option<Vec<crate::events::TimedMidiEvent>> {
        None
    }

    #[must_use]
    pub const fn latency_samples_impl(&self) -> u32 {
        0
    }

    pub fn reset_impl(&mut self) {
        self.sample_rate = sanitize_reverb_sample_rate_f32(self.sample_rate);
        self.fdn.reset();
        self.fdn.feedback = FDN_CACHE_INVALID_SENTINEL;
        self.fdn.sample_rate = FDN_SR_INVALID_SENTINEL;
        self.sync_fdn_params();
        self.fdn.set_sample_rate(self.sample_rate);
        self.spring.reset();
        self.shimmer_dsp.reset();
        self.pre_delay_l.fill(0.0);
        self.pre_delay_r.fill(0.0);
        self.pre_delay_write = 0;
        (self.wet_hp_prev_in_l, self.wet_hp_prev_out_l) = (0.0, 0.0);
        (self.wet_hp_prev_in_r, self.wet_hp_prev_out_r) = (0.0, 0.0);
        self.snap_smoothers_immediate();
        self.smoother_initialized = false;
        self.silent_tail_remaining = 0;
        self.tail_peak = f32::MAX;
    }

    pub fn set_sample_position(&mut self, frame_offset: usize) {
        let sr = sanitize_reverb_sample_rate_f32(self.fdn.sample_rate);
        let mod_rate = sanitize_reverb_param(
            self.fdn.mod_rate,
            DEFAULT_MOD_RATE_HZ,
            MIN_MOD_RATE_HZ,
            MAX_MOD_RATE_HZ,
        );
        let sr_scale = crate::fast_math::SampleRatePhaseScale::from_sample_rate(sr);
        let frames_u64 = frame_offset as u64;
        let line_step_u64 = u64::MAX / (NUM_FDN_LINES as u64) + 1;
        for (i, phase) in self.fdn.lfo_phases.iter_mut().enumerate() {
            let init_u64 = line_step_u64.wrapping_mul(i as u64);
            let inc_u64 = sr_scale.hz_to_inc_u64(mod_rate * FDN_LFO_RATE_MULTS[i]);
            let total_u64 = init_u64.wrapping_add(inc_u64.wrapping_mul(frames_u64));
            *phase = crate::fast_math::phase_u64_to_unit_f32(total_u64) * core::f32::consts::TAU;
        }
    }

    #[inline(always)]
    fn push_pre_delay(
        &mut self,
        in_l: f32,
        in_r: f32,
        pre_delay_samples: usize,
        r_extra_offset: usize,
    ) -> ((f32, f32), usize) {
        let wp = self.pre_delay_write;
        self.pre_delay_l[wp] = in_l;
        self.pre_delay_r[wp] = in_r;
        let clamped_l = pre_delay_samples.min(PRE_DELAY_MASK);
        let clamped_r = clamped_l.saturating_add(r_extra_offset).min(PRE_DELAY_MASK);
        let read_pos = wp.wrapping_sub(clamped_l) & PRE_DELAY_MASK;
        let read_pos_r = wp.wrapping_sub(clamped_r) & PRE_DELAY_MASK;
        let delayed = (self.pre_delay_l[read_pos], self.pre_delay_r[read_pos_r]);
        self.pre_delay_write = (wp + 1) & PRE_DELAY_MASK;
        (delayed, wp)
    }

    #[inline(always)]
    fn step_wet_hp(&mut self, pd_l: f32, pd_r: f32, hp_pole: f32) -> (f32, f32) {
        let hp_l = pd_l - self.wet_hp_prev_in_l + hp_pole * self.wet_hp_prev_out_l;
        (self.wet_hp_prev_in_l, self.wet_hp_prev_out_l) = (pd_l, hp_l);
        let hp_r = pd_r - self.wet_hp_prev_in_r + hp_pole * self.wet_hp_prev_out_r;
        (self.wet_hp_prev_in_r, self.wet_hp_prev_out_r) = (pd_r, hp_r);
        (hp_l, hp_r)
    }

    #[inline(always)]
    fn process_gated_frame(
        &mut self,
        (in_l, in_r): (f32, f32),
        cfg: ReverbFrameConfig,
        width: f32,
        er_amt: f32,
    ) -> (f32, f32) {
        let ((pd_l, pd_r), wp) =
            self.push_pre_delay(in_l, in_r, cfg.pre_delay_samples, cfg.stereo_offset);
        let gate = self
            .fdn
            .gate_env
            .step(pd_l, pd_r, cfg.rt60, cfg.decay, cfg.sample_rate);
        let tank_fb = if gate > 0.0 {
            GATED_OPEN_TANK_FEEDBACK
        } else {
            GATED_CLOSED_TANK_FEEDBACK
        };
        self.fdn.set_rt60(0.0);
        self.fdn.set_feedback(tank_fb);
        let (hp_l, hp_r) = self.step_wet_hp(pd_l, pd_r, cfg.hp_pole);
        let (fdn_l, fdn_r) = self.fdn.process(hp_l, hp_r);
        let (er_l, er_r) =
            cfg.er_offsets
                .sample(&self.pre_delay_l, &self.pre_delay_r, wp, PRE_DELAY_MASK);
        let er_gain = GATED_BASE_ER_BLEND + GATED_EXTRA_ER_BLEND * er_amt;
        let scale = gate * GATED_CLUSTER_GAIN;
        let early_side = (hp_l - hp_r) * EARLY_SIDE_GAIN * gate;
        blend_mid_side(
            in_l,
            in_r,
            (fdn_l + er_l * er_gain) * scale,
            (fdn_r + er_r * er_gain) * scale,
            early_side,
            width,
            cfg.mix,
        )
    }

    #[inline(always)]
    pub(crate) fn process_frame(
        &mut self,
        in_l: f32,
        in_r: f32,
        cfg: ReverbFrameConfig,
    ) -> (f32, f32) {
        let in_l = sanitize_reverb_sample(in_l, MAX_SAFE_REVERB_INPUT);
        let in_r = sanitize_reverb_sample(in_r, MAX_SAFE_REVERB_INPUT);
        let mix = cfg.mix;
        if mix == 0.0 {
            return (in_l, in_r);
        }

        let width = cfg.width.unwrap_or(self.width).clamp(MIN_WIDTH, MAX_WIDTH);
        let er_amt = cfg.er_level.clamp(MIN_ER_LEVEL, MAX_ER_LEVEL);
        let (out_l, out_r) = match cfg.mode {
            ReverbMode::Fdn | ReverbMode::Plate => {
                let ((pd_l, pd_r), wp) =
                    self.push_pre_delay(in_l, in_r, cfg.pre_delay_samples, cfg.stereo_offset);
                let (hp_l, hp_r) = self.step_wet_hp(pd_l, pd_r, cfg.hp_pole);
                let (mut rev_l, mut rev_r) = self.fdn.process(hp_l, hp_r);
                let plate_er = if cfg.mode == ReverbMode::Plate {
                    rev_l += hp_l * PLATE_IMMEDIATE_ONSET_GAIN;
                    rev_r += hp_r * PLATE_IMMEDIATE_ONSET_GAIN;
                    (PLATE_BASE_ER_GAIN + er_amt * (1.0 - PLATE_BASE_ER_GAIN)).min(MAX_ER_LEVEL)
                } else {
                    er_amt
                };
                if plate_er > ER_BYPASS_EPSILON {
                    let (er_l, er_r) = cfg.er_offsets.sample(
                        &self.pre_delay_l,
                        &self.pre_delay_r,
                        wp,
                        PRE_DELAY_MASK,
                    );
                    rev_l += er_l * plate_er;
                    rev_r += er_r * plate_er;
                }
                let early_side = (hp_l - hp_r) * EARLY_SIDE_GAIN;
                blend_mid_side(in_l, in_r, rev_l, rev_r, early_side, width, mix)
            }
            ReverbMode::Gated => self.process_gated_frame((in_l, in_r), cfg, width, er_amt),
            ReverbMode::Spring => {
                let ((pd_l, pd_r), wp) = self.push_pre_delay(in_l, in_r, cfg.pre_delay_samples, 0);
                let t = cfg.tension.unwrap_or(self.tension).clamp(0.0, 1.0);
                let d = cfg.damping.unwrap_or(self.damping).clamp(0.0, MAX_DAMPING);
                let dec = cfg.decay.clamp(0.05, MAX_DECAY);
                let (mut rev_l, mut rev_r) =
                    self.spring.process(pd_l, pd_r, t, d, dec, cfg.sample_rate);
                if er_amt > ER_BYPASS_EPSILON {
                    let (er_l, er_r) = cfg.er_offsets.sample(
                        &self.pre_delay_l,
                        &self.pre_delay_r,
                        wp,
                        PRE_DELAY_MASK,
                    );
                    rev_l += er_l * er_amt;
                    rev_r += er_r * er_amt;
                }
                blend_mid_side(in_l, in_r, rev_l, rev_r, 0.0, width, mix)
            }
            ReverbMode::Shimmer => {
                let ((pd_l, pd_r), wp) = self.push_pre_delay(in_l, in_r, cfg.pre_delay_samples, 0);
                let d = cfg.decay.clamp(0.1, MAX_DECAY);
                let s = cfg.shimmer.unwrap_or(self.shimmer).clamp(0.0, 1.0);
                let (mut rev_l, mut rev_r) =
                    self.shimmer_dsp.process(pd_l, pd_r, d, s, cfg.sample_rate);
                if er_amt > ER_BYPASS_EPSILON {
                    let (er_l, er_r) = cfg.er_offsets.sample(
                        &self.pre_delay_l,
                        &self.pre_delay_r,
                        wp,
                        PRE_DELAY_MASK,
                    );
                    rev_l += er_l * er_amt;
                    rev_r += er_r * er_amt;
                }
                blend_mid_side(in_l, in_r, rev_l, rev_r, 0.0, width, mix)
            }
        };
        (
            sanitize_reverb_sample(out_l, MAX_SAFE_REVERB_OUTPUT),
            sanitize_reverb_sample(out_r, MAX_SAFE_REVERB_OUTPUT),
        )
    }

    #[inline]
    pub(crate) const fn sanitize_param(value: f32, fallback: f32) -> f32 {
        if value.is_finite() { value } else { fallback }
    }

    #[inline]
    const fn resolve_param(
        slot: &mut f32,
        param: &crate::graph::Param<'_>,
        fallback: f32,
        min: f32,
        max: f32,
    ) -> f32 {
        let clean = Self::sanitize_param(param.base(), fallback).clamp(min, max);
        if !param.is_modulated() {
            *slot = clean;
        }
        clean
    }

    #[inline]
    const fn sync_param_slot(
        slot: &mut f32,
        param: &crate::graph::Param<'_>,
        fallback: f32,
        min: f32,
        max: f32,
    ) {
        if !param.is_modulated() {
            *slot = Self::sanitize_param(param.base(), fallback).clamp(min, max);
        }
    }

    fn prepare_block_params_and_smoothers(
        &mut self,
        inputs: &ReverbNodeInputs,
        sample_rate: f64,
        frames: usize,
    ) -> (usize, ReverbMode, (f32, f32, f32)) {
        let sr_f32 = sanitize_reverb_sample_rate_f64(sample_rate);
        if !self.sample_rate.is_finite()
            || !(MIN_REVERB_SAMPLE_RATE_HZ..=MAX_REVERB_SAMPLE_RATE_HZ).contains(&self.sample_rate)
            || (sr_f32 - self.sample_rate).abs() > f32::EPSILON
            || !self.smoother_initialized
        {
            self.sample_rate = sr_f32;
            self.update_smoother_sample_rate(sr_f32);
        }
        self.fdn.set_sample_rate(self.sample_rate);

        let d = ReverbState::default();
        let rp = Self::resolve_param;
        let mix = rp(&mut self.mix, &inputs.mix, d.mix, 0.0, MAX_UNIT_PARAM);
        let decay = rp(
            &mut self.decay,
            &inputs.decay,
            d.decay,
            MIN_DECAY,
            MAX_DECAY,
        );
        let damping = rp(
            &mut self.damping,
            &inputs.damping,
            d.damping,
            MIN_DAMPING,
            MAX_DAMPING,
        );
        let pre_delay = rp(
            &mut self.pre_delay,
            &inputs.pre_delay,
            d.pre_delay,
            MIN_PRE_DELAY_MS,
            MAX_PRE_DELAY_MS,
        );
        Self::sync_param_slot(
            &mut self.width,
            &inputs.width,
            d.width,
            MIN_WIDTH,
            MAX_WIDTH,
        );
        let raw_mode = rp(&mut self.mode, &inputs.mode, d.mode, MIN_MODE, MAX_MODE);
        let mode = ReverbMode::from(raw_mode);
        Self::sync_param_slot(&mut self.tension, &inputs.tension, d.tension, 0.0, 1.0);
        Self::sync_param_slot(&mut self.shimmer, &inputs.shimmer, d.shimmer, 0.0, 1.0);
        let send_level = rp(
            &mut self.send_level,
            &inputs.send_level,
            d.send_level,
            0.0,
            1.0,
        );
        let mod_rate = rp(
            &mut self.mod_rate,
            &inputs.mod_rate,
            d.mod_rate,
            MIN_MOD_RATE_HZ,
            MAX_MOD_RATE_HZ,
        );
        let mod_depth = rp(
            &mut self.mod_depth,
            &inputs.mod_depth,
            d.mod_depth,
            MIN_MOD_DEPTH_SAMPLES,
            MAX_MOD_DEPTH_SAMPLES,
        );
        let low_mult = rp(
            &mut self.low_rt60_mult,
            &inputs.low_rt60_mult,
            d.low_rt60_mult,
            MIN_LOW_RT60_MULT,
            MAX_LOW_RT60_MULT,
        );
        let high_hz = rp(
            &mut self.high_damping_hz,
            &inputs.high_damping_hz,
            d.high_damping_hz,
            MIN_HIGH_DAMPING_HZ,
            MAX_HIGH_DAMPING_HZ,
        );
        let rt60 = rp(
            &mut self.rt60,
            &inputs.rt60,
            d.rt60,
            MIN_RT60_SECONDS,
            MAX_RT60_SECONDS,
        );
        let size = rp(&mut self.size, &inputs.size, d.size, MIN_SIZE, MAX_SIZE);
        let er_level = rp(
            &mut self.er_level,
            &inputs.er_level,
            d.er_level,
            MIN_ER_LEVEL,
            MAX_ER_LEVEL,
        );

        self.configure_fdn_block(
            mode,
            (decay, damping, mod_rate, mod_depth),
            (low_mult, high_hz, rt60, size),
        );
        self.apply_block_smoother_targets((mix, decay, damping, er_level, send_level), frames);
        let pd_samples =
            ((pre_delay * MS_TO_SECONDS * self.sample_rate) as usize).min(PRE_DELAY_MASK);
        (pd_samples, mode, (rt60, size, er_level))
    }

    #[inline]
    fn configure_fdn_block(
        &mut self,
        mode: ReverbMode,
        (decay, damping, mod_rate, mod_depth): (f32, f32, f32, f32),
        (low_mult, high_hz, rt60, size): (f32, f32, f32, f32),
    ) {
        let (size_scale, ap_gain, sheen) = mode.fdn_voicing();
        self.fdn.set_mode_voicing(size_scale, ap_gain, sheen);
        self.fdn.set_size(size);
        self.fdn.set_feedback(decay);
        self.fdn.set_damping(damping);
        self.fdn.set_mod_rate(mod_rate);
        let eff_depth = if mode == ReverbMode::Plate {
            (mod_depth * PLATE_MOD_DEPTH_MULT).min(MAX_MOD_DEPTH_SAMPLES)
        } else {
            mod_depth
        };
        self.fdn.set_mod_depth(eff_depth);
        self.fdn.set_low_rt60_mult(low_mult);
        self.fdn.set_high_damping_hz(high_hz);
        self.fdn
            .set_rt60(if mode == ReverbMode::Gated { 0.0 } else { rt60 });
        if !self.smoother_initialized {
            self.fdn.sync_geometry_immediate();
        }
    }

    #[inline]
    const fn apply_block_smoother_targets(
        &mut self,
        (mix, decay, damping, er_level, send): (f32, f32, f32, f32, f32),
        frames: usize,
    ) {
        if self.smoother_initialized {
            self.mix_smoother.set_target(mix);
            self.decay_smoother.set_target(decay);
            self.damping_smoother.set_target(damping);
            self.er_level_smoother.set_target(er_level);
            self.send_level_smoother.set_target(send);
        } else {
            self.mix_smoother.set_immediate(mix);
            self.decay_smoother.set_immediate(decay);
            self.damping_smoother.set_immediate(damping);
            self.er_level_smoother.set_immediate(er_level);
            self.send_level_smoother.set_immediate(send);
            if frames > 0 {
                self.smoother_initialized = true;
            }
        }
    }

    pub(crate) fn process(
        &mut self,
        mut inputs: ReverbNodeInputs,
        outputs: &mut ReverbNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let _guard = crate::dsp::ScopedFlushDenormal::new();
        let (pre_delay_samples, mode, spatial) =
            self.prepare_block_params_and_smoothers(&inputs, context.sample_rate, frames);

        let mut output = pool.get_audio_buffer_zeroed(frames, context.channels);
        let out_channels = output.channels;
        let mut in_buf = inputs.r#in.take();
        if let Some(ref mut buf) = in_buf {
            buf.bake_gain();
        }
        let (in_raw, in_channels, available_frames) = if let Some(ref buf) = in_buf {
            let ch = buf.channels;
            let raw = buf.as_raw();
            (raw, ch, raw.len() / ch.max(1))
        } else {
            (&[][..], 0, 0)
        };
        let input_active = in_raw
            .iter()
            .any(|&s| s.is_finite() && s.abs() > INPUT_ACTIVE_FLOOR);
        if input_active {
            self.silent_tail_remaining = (self.tail_samples_impl() as usize).max(frames * 4);
            self.tail_peak = f32::MAX;
        } else if self.silent_tail_remaining == 0 && self.tail_peak < TAIL_GATE_FLOOR {
            self.snap_smoothers_immediate();
            if let Some(buf) = in_buf {
                pool.return_audio_buffer(buf);
            }
            outputs.set_out(output, pool);
            return;
        } else {
            self.silent_tail_remaining = self.silent_tail_remaining.saturating_sub(frames);
        }

        let base_cfg = ReverbFrameConfig::with_spatial(
            pre_delay_samples,
            (self.mix, self.decay),
            spatial,
            mode,
            self.sample_rate,
        );
        let out_raw = output.as_raw_mut();
        let fdn_params_constant = inputs.mix.is_constant()
            && inputs.decay.is_constant()
            && inputs.damping.is_constant()
            && inputs.pre_delay.is_constant()
            && inputs.width.is_constant()
            && inputs.mod_rate.is_constant()
            && inputs.mod_depth.is_constant()
            && inputs.low_rt60_mult.is_constant()
            && inputs.high_damping_hz.is_constant()
            && inputs.rt60.is_constant()
            && inputs.size.is_constant()
            && inputs.er_level.is_constant();

        if matches!(mode, ReverbMode::Fdn | ReverbMode::Plate)
            && fdn_params_constant
            && out_channels == 2
            && in_channels == 2
            && available_frames >= frames
            && out_raw.len() >= frames * 2
            && context.budget_start_time.is_none()
        {
            self.process_fdn_stereo_fast_path(in_raw, out_raw, frames, base_cfg);
        } else {
            self.process_general_frames(
                (in_raw, in_channels, available_frames),
                (out_raw, out_channels),
                frames,
                base_cfg,
                &inputs,
                context,
            );
        }

        if let Some(buf) = in_buf {
            pool.return_audio_buffer(buf);
        }
        if !input_active {
            self.tail_peak = output
                .as_raw()
                .iter()
                .fold(0.0_f32, |acc, s| acc.max(s.abs()));
        }
        self.apply_send_level(
            output.as_raw_mut(),
            frames,
            out_channels,
            &inputs.send_level,
        );
        outputs.set_out(output, pool);
    }
}
