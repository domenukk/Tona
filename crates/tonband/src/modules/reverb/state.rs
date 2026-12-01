//! State, mode, parameter, message handling, and tail calculation for [`super::ReverbNode`].

use serde::{Deserialize, Serialize};

use super::{
    HALF_SCALE, MAX_MODE, MAX_PRE_DELAY_MS, MAX_UNIT_PARAM, MAX_WIDTH, MIN_MODE, MIN_PRE_DELAY_MS,
    MIN_UNIT_PARAM, MIN_WIDTH, MS_TO_SECONDS, ReverbNode,
    early::{GATED_CLOSE_SECS, GATED_TAIL_MARGIN_SECS, compute_gated_hold_seconds},
    fdn::{
        ALLPASS_DIFFUSION_GAIN, DEFAULT_DAMPING, DEFAULT_ER_LEVEL, DEFAULT_FEEDBACK,
        DEFAULT_HIGH_DAMPING_HZ, DEFAULT_LOW_RT60_MULT, DEFAULT_MOD_DEPTH_SAMPLES,
        DEFAULT_MOD_RATE_HZ, DEFAULT_RT60_SECONDS, DEFAULT_SIZE, GATED_ALLPASS_GAIN,
        GATED_SIZE_SCALE, MAX_DAMPING, MAX_DECAY, MAX_ER_LEVEL, MAX_HIGH_DAMPING_HZ,
        MAX_LOW_RT60_MULT, MAX_MOD_DEPTH_SAMPLES, MAX_MOD_RATE_HZ, MAX_RT60_SECONDS, MAX_SIZE,
        MIN_DAMPING, MIN_DECAY, MIN_ER_LEVEL, MIN_HIGH_DAMPING_HZ, MIN_LOW_RT60_MULT,
        MIN_MOD_DEPTH_SAMPLES, MIN_MOD_RATE_HZ, MIN_RT60_SECONDS, MIN_SIZE, PLATE_ALLPASS_GAIN,
        PLATE_HF_SHEEN_MULT, PLATE_SIZE_SCALE, RT60_ACTIVE_THRESHOLD_SECONDS,
        sanitize_reverb_param, sanitize_reverb_sample_rate_f32,
    },
    modes::{SHIMMER_BUFFER_SIZE, SHIMMER_MAX_TAP_FACTOR},
};
use crate::{fast_math::FastMathExt, graph::DataValue};

/// Canonical parameter name constants for `ReverbNode` and `ReverbState`.
pub const PARAM_MIX: &str = "mix";
pub const PARAM_DECAY: &str = "decay";
pub const PARAM_DAMPING: &str = "damping";
pub const PARAM_PRE_DELAY: &str = "pre_delay";
pub const PARAM_WIDTH: &str = "width";
pub const PARAM_MODE: &str = "mode";
pub const PARAM_TENSION: &str = "tension";
pub const PARAM_SHIMMER: &str = "shimmer";
pub const PARAM_SEND_LEVEL: &str = "send_level";
pub const PARAM_MOD_RATE: &str = "mod_rate";
pub const PARAM_MOD_DEPTH: &str = "mod_depth";
pub const PARAM_LOW_RT60_MULT: &str = "low_rt60_mult";
pub const PARAM_HIGH_DAMPING_HZ: &str = "high_damping_hz";
/// Physical RT60 decay duration in seconds (`<= 0.01` leaves legacy `decay` active).
pub const PARAM_RT60: &str = "rt60";
/// Room/tank delay-length scaling parameter (`0.25..=2.0`, default `1.0`).
pub const PARAM_SIZE: &str = "size";
/// Discrete multi-tap stereo early-reflection blend parameter (`0.0..=1.0`, default `0.0`).
pub const PARAM_ER_LEVEL: &str = "er_level";

/// Natural log of `1000` (`ln(10^3)`) used to estimate `-60 dB` feedback loop trip counts.
const LN_1000_F32: f32 = 6.907_755_4;
/// Upper safety cap on estimated loop decay trip count.
const MAX_DECAY_TRIPS: u32 = 10_000;
/// Upper safety cap on `rt60 * sample_rate` sample conversion.
const MAX_RT60_TAIL_SAMPLES_F32: f32 = 1.0e9;
/// Additional safety span (seconds) covering the longest early reflection (`48 ms` * `1.35`).
const ER_MAX_TAIL_SECS: f32 = 0.065;
/// Tail hold multiplier (`~ -81 dB`) ensuring `rt60` tails decay naturally into the noise floor before gating.
const RT60_TAIL_HOLD_MULTIPLIER: f32 = 1.35;

/// Serializable parameter state for [`ReverbNode`].
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ReverbState {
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
    /// Physical RT60 decay duration in seconds (`0.0` = disabled / use `decay`).
    pub rt60: f32,
    /// Room/tank delay scale (`0.25..=2.0`, default `1.0`).
    pub size: f32,
    /// Discrete multi-tap stereo early-reflection blend (`0.0..=1.0`, default `0.0`).
    pub er_level: f32,
}

impl Default for ReverbState {
    fn default() -> Self {
        Self {
            mix: 0.3,
            decay: DEFAULT_FEEDBACK,
            damping: DEFAULT_DAMPING,
            pre_delay: 20.0,
            width: 1.0,
            mode: 0.0,
            tension: 0.5,
            shimmer: 0.5,
            send_level: 1.0,
            mod_rate: DEFAULT_MOD_RATE_HZ,
            mod_depth: DEFAULT_MOD_DEPTH_SAMPLES,
            low_rt60_mult: DEFAULT_LOW_RT60_MULT,
            high_damping_hz: DEFAULT_HIGH_DAMPING_HZ,
            rt60: DEFAULT_RT60_SECONDS,
            size: DEFAULT_SIZE,
            er_level: DEFAULT_ER_LEVEL,
        }
    }
}

/// Strongly-typed reverb mode selector (`#hall | #spring | #shimmer | #plate | #gated`).
#[repr(u8)]
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
    Default,
    audio_engine_macros::ParamEnum,
)]
pub enum ReverbMode {
    /// Modulated 8-line Householder FDN hall/room reverberator (`#hall`).
    #[default]
    #[param_enum(tag = "hall", aliases = ["fdn", "room", "chamber", "cathedral", "normal"])]
    Fdn = 0,
    /// 3-spring dispersive chirp reverberator (`#spring`).
    #[param_enum(tag = "spring")]
    Spring = 1,
    /// Dual-grain octave-up shimmer reverberator (`#shimmer`).
    #[param_enum(tag = "shimmer")]
    Shimmer = 2,
    /// High-density, bright, immediate-onset studio plate reverberator (`#plate`).
    #[param_enum(tag = "plate")]
    Plate = 3,
    /// 1980s nonlinear input-triggered hold-and-gate drum reverberator (`#gated`).
    #[param_enum(tag = "gated", aliases = ["gate"])]
    Gated = 4,
}

impl ReverbMode {
    /// Returns `(size_scale, allpass_gain, hf_sheen_mult)` for FDN-backed modes.
    #[inline]
    #[must_use]
    pub const fn fdn_voicing(self) -> (f32, f32, f32) {
        match self {
            Self::Plate => (PLATE_SIZE_SCALE, PLATE_ALLPASS_GAIN, PLATE_HF_SHEEN_MULT),
            Self::Gated => (GATED_SIZE_SCALE, GATED_ALLPASS_GAIN, 1.0),
            Self::Fdn | Self::Spring | Self::Shimmer => (1.0, ALLPASS_DIFFUSION_GAIN, 1.0),
        }
    }
}

impl From<f32> for ReverbMode {
    fn from(v: f32) -> Self {
        <Self as crate::graph::ParamEnum>::from_param(v)
    }
}

/// Parameters for the Reverb module.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReverbParam {
    Mix = 0,
    Decay = 1,
    Damping = 2,
    PreDelay = 3,
    Width = 4,
    ModRate = 5,
    ModDepth = 6,
    LowRt60Mult = 7,
    HighDampingHz = 8,
    Rt60 = 9,
    Size = 10,
    ErLevel = 11,
}

crate::impl_node_state!(
    ReverbState,
    "Reverb",
    params {
        mix,
        decay,
        damping,
        pre_delay,
        width,
        mode,
        tension,
        shimmer,
        send_level,
        mod_rate,
        mod_depth,
        low_rt60_mult,
        high_damping_hz,
        rt60,
        size,
        er_level
    }
);

#[inline]
fn count_decay_trips(feedback_gain: f32) -> u32 {
    if feedback_gain <= 0.001 {
        return 1;
    }
    if feedback_gain >= 1.0 {
        return MAX_DECAY_TRIPS;
    }
    let trips =
        crate::fast_math::ceil_f32(-LN_1000_F32 / crate::fast_math::ln_exact_f32(feedback_gain));
    if trips.is_finite() && trips > 0.0 {
        (trips as u32).min(MAX_DECAY_TRIPS)
    } else {
        MAX_DECAY_TRIPS
    }
}

impl ReverbNode {
    /// Sets a named parameter on `ReverbNode`, returning `true` when recognized and finite.
    pub fn set_parameter_impl(&mut self, name: &str, val: DataValue) -> bool {
        let Some(value) = val.as_control().filter(|v| v.is_finite()) else {
            return false;
        };
        match name {
            PARAM_MIX => self.mix = value.clamp(MIN_UNIT_PARAM, MAX_UNIT_PARAM),
            PARAM_DECAY => self.decay = value.clamp(MIN_DECAY, MAX_DECAY),
            PARAM_DAMPING => self.damping = value.clamp(MIN_DAMPING, MAX_DAMPING),
            PARAM_PRE_DELAY => self.pre_delay = value.clamp(MIN_PRE_DELAY_MS, MAX_PRE_DELAY_MS),
            PARAM_WIDTH => self.width = value.clamp(MIN_WIDTH, MAX_WIDTH),
            PARAM_MODE => self.mode = value.fast_round().clamp(MIN_MODE, MAX_MODE),
            PARAM_TENSION => self.tension = value.clamp(MIN_UNIT_PARAM, MAX_UNIT_PARAM),
            PARAM_SHIMMER => self.shimmer = value.clamp(MIN_UNIT_PARAM, MAX_UNIT_PARAM),
            PARAM_SEND_LEVEL => self.send_level = value.clamp(MIN_UNIT_PARAM, MAX_UNIT_PARAM),
            PARAM_MOD_RATE => self.mod_rate = value.clamp(MIN_MOD_RATE_HZ, MAX_MOD_RATE_HZ),
            PARAM_MOD_DEPTH => {
                self.mod_depth = value.clamp(MIN_MOD_DEPTH_SAMPLES, MAX_MOD_DEPTH_SAMPLES);
            }
            PARAM_LOW_RT60_MULT => {
                self.low_rt60_mult = value.clamp(MIN_LOW_RT60_MULT, MAX_LOW_RT60_MULT);
            }
            PARAM_HIGH_DAMPING_HZ => {
                self.high_damping_hz = value.clamp(MIN_HIGH_DAMPING_HZ, MAX_HIGH_DAMPING_HZ);
            }
            PARAM_RT60 => self.rt60 = value.clamp(MIN_RT60_SECONDS, MAX_RT60_SECONDS),
            PARAM_SIZE => self.size = value.clamp(MIN_SIZE, MAX_SIZE),
            PARAM_ER_LEVEL => self.er_level = value.clamp(MIN_ER_LEVEL, MAX_ER_LEVEL),
            other => {
                crate::logging::warn!(
                    "Unknown parameter in ReverbNode::set_parameter_impl: {other}"
                );
                return false;
            }
        }
        self.sync_fdn_params();
        if !self.smoother_initialized {
            self.fdn.sync_geometry_immediate();
            self.snap_smoothers_immediate();
        }
        true
    }

    /// Reads the current control value of `name`, if defined.
    #[must_use]
    pub fn get_parameter_impl(&self, name: &str) -> Option<DataValue> {
        let v = match name {
            PARAM_MIX => Some(self.mix),
            PARAM_DECAY => Some(self.decay),
            PARAM_DAMPING => Some(self.damping),
            PARAM_PRE_DELAY => Some(self.pre_delay),
            PARAM_WIDTH => Some(self.width),
            PARAM_MODE => Some(self.mode),
            PARAM_TENSION => Some(self.tension),
            PARAM_SHIMMER => Some(self.shimmer),
            PARAM_SEND_LEVEL => Some(self.send_level),
            PARAM_MOD_RATE => Some(self.mod_rate),
            PARAM_MOD_DEPTH => Some(self.mod_depth),
            PARAM_LOW_RT60_MULT => Some(self.low_rt60_mult),
            PARAM_HIGH_DAMPING_HZ => Some(self.high_damping_hz),
            PARAM_RT60 => Some(self.rt60),
            PARAM_SIZE => Some(self.size),
            PARAM_ER_LEVEL => Some(self.er_level),
            _ => None,
        };
        v.map(DataValue::Control)
    }

    /// Applies sanitized [`ReverbState`] custom graph messages without clicking mid-stream.
    pub fn handle_message_impl(&mut self, message: crate::graph::GraphMessage) {
        if let crate::graph::GraphMessage::Custom(state_any) = message
            && let Some(s) = state_any.as_any().downcast_ref::<ReverbState>()
        {
            let d = ReverbState::default();
            let sp = sanitize_reverb_param;
            self.mix = sp(s.mix, d.mix, MIN_UNIT_PARAM, MAX_UNIT_PARAM);
            self.decay = sp(s.decay, d.decay, MIN_DECAY, MAX_DECAY);
            self.damping = sp(s.damping, d.damping, MIN_DAMPING, MAX_DAMPING);
            self.pre_delay = sp(s.pre_delay, d.pre_delay, MIN_PRE_DELAY_MS, MAX_PRE_DELAY_MS);
            self.width = sp(s.width, d.width, MIN_WIDTH, MAX_WIDTH);
            self.mode = Self::sanitize_param(s.mode, d.mode)
                .fast_round()
                .clamp(MIN_MODE, MAX_MODE);
            self.tension = sp(s.tension, d.tension, MIN_UNIT_PARAM, MAX_UNIT_PARAM);
            self.shimmer = sp(s.shimmer, d.shimmer, MIN_UNIT_PARAM, MAX_UNIT_PARAM);
            self.send_level = sp(s.send_level, d.send_level, MIN_UNIT_PARAM, MAX_UNIT_PARAM);
            self.mod_rate = sp(s.mod_rate, d.mod_rate, MIN_MOD_RATE_HZ, MAX_MOD_RATE_HZ);
            self.mod_depth = sp(
                s.mod_depth,
                d.mod_depth,
                MIN_MOD_DEPTH_SAMPLES,
                MAX_MOD_DEPTH_SAMPLES,
            );
            self.low_rt60_mult = sp(
                s.low_rt60_mult,
                d.low_rt60_mult,
                MIN_LOW_RT60_MULT,
                MAX_LOW_RT60_MULT,
            );
            self.high_damping_hz = sp(
                s.high_damping_hz,
                d.high_damping_hz,
                MIN_HIGH_DAMPING_HZ,
                MAX_HIGH_DAMPING_HZ,
            );
            self.rt60 = sp(s.rt60, d.rt60, MIN_RT60_SECONDS, MAX_RT60_SECONDS);
            self.size = sp(s.size, d.size, MIN_SIZE, MAX_SIZE);
            self.er_level = sp(s.er_level, d.er_level, MIN_ER_LEVEL, MAX_ER_LEVEL);
            self.sync_fdn_params();
            if self.smoother_initialized {
                self.mix_smoother.set_target(self.mix);
                self.decay_smoother.set_target(self.decay);
                self.damping_smoother.set_target(self.damping);
                self.er_level_smoother.set_target(self.er_level);
                self.send_level_smoother.set_target(self.send_level);
            } else {
                self.fdn.sync_geometry_immediate();
                self.snap_smoothers_immediate();
            }
        }
    }

    /// Returns the number of samples the reverb tail continues producing output after input stops.
    #[must_use]
    pub fn tail_samples_impl(&self) -> u32 {
        let sp = sanitize_reverb_param;
        let sr = sanitize_reverb_sample_rate_f32(self.sample_rate);
        let pd_ms = sp(self.pre_delay, 0.0, MIN_PRE_DELAY_MS, MAX_PRE_DELAY_MS);
        let pre_delay_samples = (pd_ms * MS_TO_SECONDS * sr) as u32;
        let mode = self.mode_enum();
        let er_extra = if sp(self.er_level, 0.0, MIN_ER_LEVEL, MAX_ER_LEVEL) > 0.0
            || mode == ReverbMode::Plate
        {
            (ER_MAX_TAIL_SECS * sr) as u32
        } else {
            0
        };
        let base_tail = match mode {
            ReverbMode::Fdn | ReverbMode::Plate => self.fdn_or_plate_tail(sr, pre_delay_samples),
            ReverbMode::Gated => {
                let rt60 = sp(self.rt60, 0.0, MIN_RT60_SECONDS, MAX_RT60_SECONDS);
                let dec = sp(self.decay, DEFAULT_FEEDBACK, MIN_DECAY, MAX_DECAY);
                let hold = compute_gated_hold_seconds(rt60, dec);
                let gate_samples = ((hold + GATED_CLOSE_SECS + GATED_TAIL_MARGIN_SECS) * sr) as u32;
                pre_delay_samples.saturating_add(gate_samples)
            }
            ReverbMode::Spring => {
                let tension = sp(self.tension, HALF_SCALE, MIN_UNIT_PARAM, MAX_UNIT_PARAM);
                let delay_samples = ((0.037 + tension * 0.020) * sr) as u32;
                if delay_samples == 0 {
                    0
                } else {
                    let dec = sp(self.decay, DEFAULT_FEEDBACK, 0.05, MAX_DECAY);
                    let max_fb = super::modes::spring_feedback_amounts(dec)[0];
                    pre_delay_samples
                        .saturating_add(delay_samples.saturating_mul(count_decay_trips(max_fb)))
                }
            }
            ReverbMode::Shimmer => {
                let sz = sp(self.decay, DEFAULT_FEEDBACK, MIN_DECAY, MAX_DECAY);
                let shimmer_amt = sp(self.shimmer, HALF_SCALE, MIN_UNIT_PARAM, MAX_UNIT_PARAM);
                let fb_gain = (sz * (0.6 + shimmer_amt * 0.4)).min(MAX_DECAY);
                if fb_gain <= 0.0 {
                    SHIMMER_BUFFER_SIZE as u32
                } else {
                    let grain_samples = (0.055 * sr) as u32;
                    let tap_len = ((sz * SHIMMER_MAX_TAP_FACTOR * sr) as u32)
                        .max(grain_samples)
                        .max(1);
                    pre_delay_samples
                        .saturating_add(tap_len.saturating_mul(count_decay_trips(fb_gain)))
                }
            }
        };
        base_tail.saturating_add(er_extra)
    }

    fn fdn_or_plate_tail(&self, sr: f32, pre_delay_samples: u32) -> u32 {
        let sp = sanitize_reverb_param;
        let max_delay_len = self.fdn.max_delay_len() as u32;
        let diffuser_samples: u32 = self
            .fdn
            .diffusers_l
            .iter()
            .map(|d| d.active_len as u32)
            .sum();
        let low_mult = sp(
            self.fdn.low_rt60_mult,
            DEFAULT_LOW_RT60_MULT,
            MIN_LOW_RT60_MULT,
            MAX_LOW_RT60_MULT,
        )
        .max(1.0);
        let rt60 = sp(self.rt60, 0.0, MIN_RT60_SECONDS, MAX_RT60_SECONDS);
        let tank_tail = if rt60 > RT60_ACTIVE_THRESHOLD_SECONDS {
            ((rt60 * RT60_TAIL_HOLD_MULTIPLIER * low_mult * sr).min(MAX_RT60_TAIL_SAMPLES_F32)
                as u32)
                .max(max_delay_len)
        } else {
            let fb_base = sp(self.fdn.feedback, DEFAULT_FEEDBACK, 0.0, MAX_DECAY);
            let fb = if fb_base > 0.0 && low_mult > 1.0 {
                libm::powf(fb_base, 1.0 / low_mult).min(0.999_5)
            } else {
                fb_base
            };
            if fb <= 0.0 {
                max_delay_len
            } else {
                max_delay_len.saturating_mul(count_decay_trips(fb))
            }
        };
        pre_delay_samples
            .saturating_add(diffuser_samples)
            .saturating_add(tank_tail)
    }
}
