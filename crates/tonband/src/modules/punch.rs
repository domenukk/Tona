use alloc::vec::Vec;

use crate::{
    dsp::smoother::ParameterSmoother,
    fast_math::{FastMathExt, ext::MissingFloatExt},
    graph::{AudioBufferPool, ProcessContext},
};

/// Sub-block frame count for SVF coefficient recomputation when cutoff/resonance modulate.
const GLIDE_SUBBLOCK_FRAMES: usize = 8;
/// Denormal flush floor for single-precision SVF and envelope states.
const PUNCH_DENORMAL_FLOOR: f32 = 1.0e-20;
/// Settled state epsilon permitting silent-input fast-path skip.
const PUNCH_SETTLED_EPSILON: f32 = 1.0e-9;
/// Minimum envelope denominator for normalized transient ratio computation.
const MIN_FAST_ENV_LEVEL: f32 = 1.0e-10;
/// Milliseconds-to-seconds scale factor.
const MS_TO_SECS: f32 = 0.001;

/// Internal state for SVF filter.
#[derive(Debug, Default, Clone, Copy)]
pub struct SvfState {
    /// First integrator state.
    pub ic1eq: f32,
    /// Second integrator state.
    pub ic2eq: f32,
}

/// Envelope detector state for transient detection.
#[derive(Debug, Clone, Copy)]
pub struct EnvelopeDetector {
    /// Current envelope level.
    level: f32,
    /// Attack coefficient (fast follower).
    attack_coeff: f32,
    /// Release coefficient (slow follower).
    release_coeff: f32,
}

impl Default for EnvelopeDetector {
    fn default() -> Self {
        Self {
            level: 0.0,
            attack_coeff: 0.0,
            release_coeff: 0.0,
        }
    }
}

impl EnvelopeDetector {
    /// Create a new envelope detector with given time constants.
    fn new(attack_ms: f32, release_ms: f32, sample_rate: f32) -> Self {
        Self {
            level: 0.0,
            attack_coeff: Self::time_to_coeff(attack_ms, sample_rate),
            release_coeff: Self::time_to_coeff(release_ms, sample_rate),
        }
    }

    /// Convert time in ms to one-pole filter coefficient.
    #[inline]
    fn time_to_coeff(time_ms: f32, sample_rate: f32) -> f32 {
        if !time_ms.is_finite() || time_ms <= 0.0 || !sample_rate.is_finite() || sample_rate <= 0.0
        {
            return 1.0;
        }
        let samples = time_ms * MS_TO_SECS * sample_rate;
        if samples < 1.0 {
            return 1.0;
        }
        1.0 - MissingFloatExt::exp(-core::f32::consts::TAU / samples)
    }

    /// Update coefficients from parameters.
    fn update_coefficients(&mut self, attack_ms: f32, release_ms: f32, sample_rate: f32) {
        self.attack_coeff = Self::time_to_coeff(attack_ms, sample_rate);
        self.release_coeff = Self::time_to_coeff(release_ms, sample_rate);
    }

    /// Process one sample and return the envelope level.
    #[inline]
    fn process(&mut self, input: f32) -> f32 {
        if !self.level.is_finite() {
            self.level = 0.0;
        }
        let abs_in = if input.is_finite() { input.abs() } else { 0.0 };
        let coeff = if abs_in > self.level {
            self.attack_coeff
        } else {
            self.release_coeff
        };
        self.level += coeff * (abs_in - self.level);
        if !self.level.is_finite() || self.level < PUNCH_DENORMAL_FLOOR {
            self.level = 0.0;
        }
        self.level
    }

    /// Reset envelope state to zero.
    pub const fn reset(&mut self) {
        self.level = 0.0;
    }
}

use audio_engine_macros::audio_node;

/// OP-1 style Punch effect: Transient shaper with SVF lowpass and saturation.
///
/// Features:
/// - **Transient enhancement**: envelope detection separates attack from sustain
/// - **Attack boost**: amplifies the transient portion of the signal
/// - **Sustain control**: adjusts the sustain level independently
/// - **Envelope shaping**: configurable attack and release times for the envelope detector
/// - **SVF tonal filter**: existing lowpass with drive for tonal shaping
/// - **Mix control**: dry/wet blend for parallel processing
#[derive(Debug)]
#[audio_node]
#[node(name = "Punch", doc = "docs/modules/punch.md")]
#[inputs(r#in(Audio, required, doc = "Audio Input"))]
#[outputs(out(Audio, required, doc = "Processed Output"))]
pub struct PunchNode {
    #[parameter(
        default = 1000.0,
        min = 20.0,
        max = 20000.0,
        label = "Cutoff",
        unit = "Hz"
    )]
    pub cutoff: f32,
    #[parameter(default = 0.707, min = 0.1, max = 10.0, label = "Resonance")]
    pub res: f32,
    #[parameter(default = 0.0, min = 0.0, max = 10.0, label = "Drive")]
    pub drive: f32,
    #[parameter(default = 1.0, min = 0.0, max = 2.0, label = "Out Gain")]
    pub out_gain: f32,
    #[parameter(
        default = 0.0,
        min = 0.0,
        max = 20.0,
        label = "Attack Boost",
        unit = "dB"
    )]
    pub attack_boost: f32,
    #[parameter(default = 1.0, min = 0.0, max = 2.0, label = "Sustain")]
    pub sustain: f32,
    #[parameter(
        default = 5.0,
        min = 0.1,
        max = 100.0,
        label = "Env Attack",
        unit = "ms"
    )]
    pub env_attack_ms: f32,
    #[parameter(
        default = 50.0,
        min = 1.0,
        max = 500.0,
        label = "Env Release",
        unit = "ms"
    )]
    pub env_release_ms: f32,
    #[parameter(default = 1.0, min = 0.0, max = 1.0, label = "Mix")]
    pub mix: f32,
    /// SVF filter state per channel.
    pub state: Vec<SvfState>,
    /// Envelope detector per channel (fast - for transient detection).
    pub fast_env: Vec<EnvelopeDetector>,
    /// Envelope detector per channel (slow - for sustain level).
    pub slow_env: Vec<EnvelopeDetector>,
    /// Current sample rate.
    pub sample_rate: f32,
    /// Smoothed cutoff parameter.
    smooth_cutoff: ParameterSmoother,
    /// Smoothed drive parameter.
    smooth_drive: ParameterSmoother,
    /// Smoothed mix parameter.
    smooth_mix: ParameterSmoother,
    /// Smoothed attack boost parameter.
    smooth_attack_boost: ParameterSmoother,
    /// Smoothed sustain parameter.
    smooth_sustain: ParameterSmoother,
    /// Smoothed output gain parameter.
    smooth_out_gain: ParameterSmoother,
    /// Cached `(env_attack_ms, env_release_ms, sample_rate)` for envelope detector coefficients.
    cached_env_params: (f32, f32, f32),
    /// True once smoothers have snapped to initial block-0 targets.
    pub smoother_initialized: bool,
}

/// Smoothing time in seconds for parameter changes.
const PARAM_SMOOTH_S: f32 = 0.005;
/// Minimum smoother time constant in seconds avoiding division by zero.
const MIN_SMOOTHER_TIME_CONSTANT_S: f32 = 1.0e-6;
/// Minimum sample rate floor in Hz avoiding division by zero.
const MIN_SAMPLE_RATE_HZ: f32 = 1.0;

/// Computes one-pole parameter smoother alpha purely in `f32` without `f64` round-trips.
#[inline]
#[must_use]
fn smoother_alpha_f32(time_constant_s: f32, sample_rate_hz: f32) -> f32 {
    let tc = if time_constant_s.is_finite() {
        time_constant_s.max(MIN_SMOOTHER_TIME_CONSTANT_S)
    } else {
        PARAM_SMOOTH_S
    };
    let sr = if sample_rate_hz.is_finite() {
        sample_rate_hz.max(MIN_SAMPLE_RATE_HZ)
    } else {
        crate::constants::DEFAULT_SAMPLE_RATE
    };
    1.0 - libm::expf(-1.0 / (tc * sr))
}

/// Retunes `smoother` to a new `f32` alpha while preserving its current and target values.
#[inline]
fn retune_smoother_f32(smoother: &mut ParameterSmoother, alpha: f32) {
    let (cur, tgt) = (smoother.current, smoother.target);
    *smoother = ParameterSmoother::new(cur, alpha);
    smoother.set_target(tgt);
}

impl Default for PunchNode {
    fn default() -> Self {
        let sr = crate::constants::DEFAULT_SAMPLE_RATE;
        let alpha = smoother_alpha_f32(PARAM_SMOOTH_S, sr);
        Self {
            cutoff: 1000.0,
            res: 0.707,
            drive: 0.0,
            out_gain: 1.0,
            attack_boost: 0.0,
            sustain: 1.0,
            env_attack_ms: 5.0,
            env_release_ms: 50.0,
            mix: 1.0,
            state: Vec::new(),
            fast_env: Vec::new(),
            slow_env: Vec::new(),
            sample_rate: sr,
            smooth_cutoff: ParameterSmoother::new(1000.0, alpha),
            smooth_drive: ParameterSmoother::new(0.0, alpha),
            smooth_mix: ParameterSmoother::new(1.0, alpha),
            smooth_attack_boost: ParameterSmoother::new(0.0, alpha),
            smooth_sustain: ParameterSmoother::new(1.0, alpha),
            smooth_out_gain: ParameterSmoother::new(1.0, alpha),
            cached_env_params: (0.0, 0.0, 0.0),
            smoother_initialized: false,
        }
    }
}

impl PunchNode {
    pub fn activate_impl(&mut self, sample_rate: f64, _max_frames: usize) {
        let sr = crate::fast_math::sample_rate_f32(sample_rate).max(MIN_SAMPLE_RATE_HZ);
        let max_channels = 8;
        if self.state.len() < max_channels {
            self.state.resize(max_channels, SvfState::default());
            self.fast_env.resize_with(max_channels, || {
                EnvelopeDetector::new(self.env_attack_ms, self.env_release_ms * 0.5, sr)
            });
            self.slow_env.resize_with(max_channels, || {
                EnvelopeDetector::new(self.env_attack_ms * 5.0, self.env_release_ms * 2.0, sr)
            });
            self.cached_env_params = (self.env_attack_ms, self.env_release_ms, sr);
        }
    }
    /// Returns the current status (always None for this module).
    pub const fn poll_status_impl(&mut self) -> Option<crate::status::StatusUpdate> {
        None
    }

    /// Returns the number of active voices (always 0 for this effect).
    #[must_use]
    pub const fn active_voices_impl(&self) -> u32 {
        0
    }

    /// Returns MIDI output events (always None for this effect).
    pub const fn get_midi_output_impl(&mut self) -> Option<Vec<crate::events::TimedMidiEvent>> {
        None
    }

    /// Handle incoming graph messages.
    pub fn handle_message_impl(&mut self, _message: crate::graph::GraphMessage) {}

    pub fn set_parameter_impl(&mut self, name: &str, value: crate::graph::DataValue) {
        if let Some(v) = value.as_control().filter(|v| v.is_finite()) {
            match name {
                Self::PARAM_MIX => self.smooth_mix.set_target(v),
                Self::PARAM_ATTACK_BOOST => self.smooth_attack_boost.set_target(v),
                Self::PARAM_SUSTAIN => self.smooth_sustain.set_target(v),
                Self::PARAM_OUT_GAIN => self.smooth_out_gain.set_target(v),
                _ => {}
            }
        }
    }

    /// Returns the latency in samples (0 for this effect).
    #[must_use]
    pub const fn latency_samples_impl(&self) -> u32 {
        0
    }

    /// Convert dB to linear gain.
    #[inline]
    fn db_to_linear(db: f32) -> f32 {
        if !db.is_finite() || db.abs() < 0.001 {
            return 1.0;
        }
        (db * core::f32::consts::LN_10 / 20.0).fast_exp()
    }

    /// Ensure per-channel state vectors are sized correctly.
    fn ensure_channel_state(&mut self, channels: usize, sample_rate: f32) {
        if self.state.len() < channels {
            self.state.resize(channels, SvfState::default());
        }
        if self.fast_env.len() != channels {
            self.fast_env.resize_with(channels, || {
                EnvelopeDetector::new(self.env_attack_ms, self.env_release_ms * 0.5, sample_rate)
            });
            self.cached_env_params = (0.0, 0.0, 0.0);
        }
        if self.slow_env.len() != channels {
            self.slow_env.resize_with(channels, || {
                EnvelopeDetector::new(
                    self.env_attack_ms * 5.0,
                    self.env_release_ms * 2.0,
                    sample_rate,
                )
            });
            self.cached_env_params = (0.0, 0.0, 0.0);
        }
    }

    #[inline]
    #[must_use]
    fn calc_svf_lp_coeffs(fc: f32, res_val: f32, inv_sr: f32) -> (f32, f32, f32) {
        let g = crate::fast_math::fast_tan_for_filter(fc, inv_sr);
        let k = 1.0 / res_val;
        let a1 = 1.0 / (1.0 + g * (g + k));
        let a2 = g * a1;
        let a3 = g * a2;
        (a1, a2, a3)
    }

    pub(crate) fn process(
        &mut self,
        inputs: PunchNodeInputs,
        outputs: &mut PunchNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let _denormal_guard = crate::dsp::ScopedFlushDenormal::new();
        let channels = context.channels;
        let new_sr = crate::fast_math::sample_rate_f32(context.sample_rate).max(MIN_SAMPLE_RATE_HZ);

        if (new_sr - self.sample_rate).abs() > 1.0 {
            let alpha = smoother_alpha_f32(PARAM_SMOOTH_S, new_sr);
            retune_smoother_f32(&mut self.smooth_cutoff, alpha);
            retune_smoother_f32(&mut self.smooth_drive, alpha);
            retune_smoother_f32(&mut self.smooth_mix, alpha);
            retune_smoother_f32(&mut self.smooth_attack_boost, alpha);
            retune_smoother_f32(&mut self.smooth_sustain, alpha);
            retune_smoother_f32(&mut self.smooth_out_gain, alpha);
        }
        self.sample_rate = new_sr;

        self.cutoff = context.param(Self::PARAM_IDX_CUTOFF, 0, self.cutoff);
        self.res = context.param(Self::PARAM_IDX_RES, 0, self.res);
        self.drive = context.param(Self::PARAM_IDX_DRIVE, 0, self.drive);
        self.out_gain = context.param(Self::PARAM_IDX_OUT_GAIN, 0, self.out_gain);
        self.attack_boost = context.param(Self::PARAM_IDX_ATTACK_BOOST, 0, self.attack_boost);
        self.sustain = context.param(Self::PARAM_IDX_SUSTAIN, 0, self.sustain);
        self.env_attack_ms = context.param(Self::PARAM_IDX_ENV_ATTACK_MS, 0, self.env_attack_ms);
        self.env_release_ms = context.param(Self::PARAM_IDX_ENV_RELEASE_MS, 0, self.env_release_ms);
        self.mix = context.param(Self::PARAM_IDX_MIX, 0, self.mix);

        if self.smoother_initialized {
            self.smooth_cutoff.set_target(self.cutoff);
            self.smooth_drive.set_target(self.drive);
            self.smooth_mix.set_target(self.mix);
            self.smooth_attack_boost.set_target(self.attack_boost);
            self.smooth_sustain.set_target(self.sustain);
            self.smooth_out_gain.set_target(self.out_gain);
        } else {
            self.smooth_cutoff.set_immediate(self.cutoff);
            self.smooth_drive.set_immediate(self.drive);
            self.smooth_mix.set_immediate(self.mix);
            self.smooth_attack_boost.set_immediate(self.attack_boost);
            self.smooth_sustain.set_immediate(self.sustain);
            self.smooth_out_gain.set_immediate(self.out_gain);
            self.smoother_initialized = true;
        }

        self.ensure_channel_state(channels, self.sample_rate);

        if self.cached_env_params != (self.env_attack_ms, self.env_release_ms, self.sample_rate) {
            for env in &mut self.fast_env {
                env.update_coefficients(
                    self.env_attack_ms,
                    self.env_release_ms * 0.5,
                    self.sample_rate,
                );
            }
            for env in &mut self.slow_env {
                env.update_coefficients(
                    self.env_attack_ms * 5.0,
                    self.env_release_ms * 2.0,
                    self.sample_rate,
                );
            }
            self.cached_env_params = (self.env_attack_ms, self.env_release_ms, self.sample_rate);
        }

        let input_is_silent = inputs
            .r#in
            .as_ref()
            .is_none_or(|b| b.is_silent() || b.gain() == 0.0);
        if input_is_silent
            && self.state.iter().take(channels).all(|s| {
                s.ic1eq.abs() < PUNCH_SETTLED_EPSILON && s.ic2eq.abs() < PUNCH_SETTLED_EPSILON
            })
            && self
                .fast_env
                .iter()
                .take(channels)
                .all(|e| e.level < PUNCH_SETTLED_EPSILON)
            && self
                .slow_env
                .iter()
                .take(channels)
                .all(|e| e.level < PUNCH_SETTLED_EPSILON)
        {
            self.state[..channels].fill(SvfState::default());
            for env in self.fast_env.iter_mut().take(channels) {
                env.reset();
            }
            for env in self.slow_env.iter_mut().take(channels) {
                env.reset();
            }
            self.smooth_cutoff.advance_n(frames);
            self.smooth_drive.advance_n(frames);
            self.smooth_mix.advance_n(frames);
            self.smooth_attack_boost.advance_n(frames);
            self.smooth_sustain.advance_n(frames);
            self.smooth_out_gain.advance_n(frames);
            if let Some(mut b) = inputs.r#in {
                if !b.is_silent() {
                    b.make_silent();
                }
                b.ensure_size(frames, channels);
                outputs.set_out(b, pool);
            } else {
                outputs.set_out(pool.get_audio_buffer_zeroed(frames, channels), pool);
            }
            return;
        }

        let mut audio_in = if let Some(b) = inputs.r#in {
            let mut cloned = b.clone_with_pool(pool);
            pool.return_audio_buffer(b);
            cloned.bake_gain();
            cloned.ensure_size(frames, channels);
            cloned
        } else {
            pool.get_audio_buffer_zeroed(frames, channels)
        };

        let raw = audio_in.as_raw_mut();
        let nyquist = self.sample_rate * 0.45;
        let inv_sr = 1.0 / self.sample_rate;
        let has_cutoff_slice = context.param_slice(Self::PARAM_IDX_CUTOFF).is_some();
        let has_drive_slice = context.param_slice(Self::PARAM_IDX_DRIVE).is_some();
        let svf_modulated = has_cutoff_slice || context.param_slice(Self::PARAM_IDX_RES).is_some();
        let cutoff_ramping = (self.smooth_cutoff.current - self.smooth_cutoff.target).abs() > 1e-4;
        let has_out_gain_slice = context.param_slice(Self::PARAM_IDX_OUT_GAIN).is_some();

        let clamp_fc_res = |raw_fc: f32, raw_res: f32| -> (f32, f32) {
            let fc = if nyquist < 20.0 {
                nyquist
            } else if raw_fc.is_finite() {
                raw_fc.clamp(20.0, nyquist)
            } else {
                1000.0_f32.clamp(20.0, nyquist)
            };
            let res_val = if raw_res.is_finite() {
                raw_res.clamp(0.1, 10.0)
            } else {
                0.707
            };
            (fc, res_val)
        };

        let init_raw_fc = if has_cutoff_slice {
            self.cutoff
        } else {
            self.smooth_cutoff.current
        };
        let (init_fc, init_res) = clamp_fc_res(init_raw_fc, self.res);
        let (mut a1, mut a2, mut a3) = Self::calc_svf_lp_coeffs(init_fc, init_res, inv_sr);

        for i in 0..frames {
            let smoothed_fc = self.smooth_cutoff.process();
            if (svf_modulated || cutoff_ramping) && (i & (GLIDE_SUBBLOCK_FRAMES - 1)) == 0 {
                let raw_fc = if has_cutoff_slice {
                    context.param(Self::PARAM_IDX_CUTOFF, i, self.cutoff)
                } else {
                    smoothed_fc
                };
                let raw_res = context.param(Self::PARAM_IDX_RES, i, self.res);
                let (fc, res_val) = clamp_fc_res(raw_fc, raw_res);
                (a1, a2, a3) = Self::calc_svf_lp_coeffs(fc, res_val, inv_sr);
            }

            let smoothed_drive = self.smooth_drive.process();
            let raw_drive = if has_drive_slice {
                context.param(Self::PARAM_IDX_DRIVE, i, self.drive)
            } else {
                smoothed_drive
            };
            let input_gain = 1.0
                + if raw_drive.is_finite() {
                    raw_drive
                } else {
                    0.0
                };
            let smoothed_out_gain = self.smooth_out_gain.process();
            let raw_out_gain = if has_out_gain_slice {
                context.param(Self::PARAM_IDX_OUT_GAIN, i, self.out_gain)
            } else {
                smoothed_out_gain
            };
            let out_gain = if raw_out_gain.is_finite() {
                raw_out_gain
            } else {
                1.0
            };

            let mix = self.smooth_mix.process();
            let attack_boost_db = self.smooth_attack_boost.process();
            let sustain_level = self.smooth_sustain.process();
            let attack_gain = Self::db_to_linear(attack_boost_db);

            for ch in 0..channels {
                let idx = i * channels + ch;
                if idx >= raw.len() {
                    continue;
                }

                let dry_sample = raw[idx];
                if !dry_sample.is_finite() {
                    raw[idx] = 0.0;
                    continue;
                }

                let fast_level = self.fast_env[ch].process(dry_sample);
                let slow_level = self.slow_env[ch].process(dry_sample);
                let transient_amount = (fast_level - slow_level).max(0.0);

                let transient_gain = if fast_level > MIN_FAST_ENV_LEVEL {
                    let ratio = (transient_amount / fast_level).clamp(0.0, 1.0);
                    let boost = 1.0 + ratio * (attack_gain - 1.0);
                    boost * sustain_level
                } else {
                    sustain_level
                };

                let shaped = dry_sample * transient_gain;
                let saturated_in = crate::fast_math::fast_tanh(shaped * input_gain);

                let state = &mut self.state[ch];
                if !state.ic1eq.is_finite() || !state.ic2eq.is_finite() {
                    *state = SvfState::default();
                }
                let v3 = saturated_in - state.ic2eq;
                let v1 = a1 * state.ic1eq + a2 * v3;
                let v2 = state.ic2eq + a2 * state.ic1eq + a3 * v3;
                let ic1 = 2.0 * v1 - state.ic1eq;
                let ic2 = 2.0 * v2 - state.ic2eq;
                state.ic1eq = if !ic1.is_finite() || ic1.abs() < PUNCH_DENORMAL_FLOOR {
                    0.0
                } else {
                    ic1
                };
                state.ic2eq = if !ic2.is_finite() || ic2.abs() < PUNCH_DENORMAL_FLOOR {
                    0.0
                } else {
                    ic2
                };

                let lp_out = if v2.is_finite() { v2 } else { 0.0 };
                let wet = lp_out * out_gain;

                let mixed = dry_sample * (1.0 - mix) + wet * mix;
                raw[idx] = if mixed.is_finite() { mixed } else { 0.0 };
            }
        }

        outputs.set_out(audio_in, pool);
    }

    /// Resets the SVF filter states, fast/slow envelope followers, and parameter smoothers while preserving parameters.
    pub fn reset_impl(&mut self) {
        self.state.fill(SvfState::default());
        for env in &mut self.fast_env {
            env.reset();
        }
        for env in &mut self.slow_env {
            env.reset();
        }
        self.smooth_mix.set_immediate(self.mix);
        self.smooth_attack_boost.set_immediate(self.attack_boost);
        self.smooth_sustain.set_immediate(self.sustain);
        self.smooth_out_gain.set_immediate(self.out_gain);
        self.smoother_initialized = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_punch_default_values() {
        let node = PunchNode::default();
        assert!((node.cutoff - 1000.0).abs() < f32::EPSILON);
        assert!((node.res - 0.707).abs() < 0.001);
        assert!(node.drive.abs() < f32::EPSILON);
        assert!((node.out_gain - 1.0).abs() < f32::EPSILON);
        assert!(node.attack_boost.abs() < f32::EPSILON);
        assert!((node.sustain - 1.0).abs() < f32::EPSILON);
        assert!((node.env_attack_ms - 5.0).abs() < f32::EPSILON);
        assert!((node.env_release_ms - 50.0).abs() < f32::EPSILON);
        assert!((node.mix - 1.0).abs() < f32::EPSILON);
        assert_eq!(node.state.len(), 0);
        assert_eq!(node.fast_env.len(), 0);
        assert_eq!(node.slow_env.len(), 0);
        assert!((node.sample_rate - 44100.0).abs() < f32::EPSILON);
    }

    #[test]
    fn test_svf_state_default() {
        let state = SvfState::default();
        assert!(state.ic1eq.abs() < f32::EPSILON);
        assert!(state.ic2eq.abs() < f32::EPSILON);
    }

    #[test]
    fn test_svf_state_clone() {
        let state = SvfState {
            ic1eq: 0.5,
            ic2eq: -0.3,
        };

        let cloned = state;
        assert!((cloned.ic1eq - 0.5).abs() < f32::EPSILON);
        assert!((cloned.ic2eq - (-0.3)).abs() < f32::EPSILON);
    }

    #[test]
    fn test_svf_coefficient_g_positive() {
        let fc = 1000.0_f32;
        let sr = 44100.0_f32;
        let g = crate::fast_math::fast_tan_for_filter(fc, 1.0 / sr);
        assert!(g > 0.0, "SVF g coefficient should be positive, got {g}");
    }

    #[test]
    fn test_svf_coefficient_k_inversely_proportional_to_res() {
        let low_res = 0.5_f32;
        let high_res = 5.0_f32;
        let k_low = 1.0 / low_res;
        let k_high = 1.0 / high_res;
        assert!(k_low > k_high, "k should decrease with higher resonance");
    }

    #[test]
    fn test_svf_a1_positive() {
        let fc = 1000.0_f32;
        let sr = 44100.0_f32;
        let g = crate::fast_math::fast_tan_for_filter(fc, 1.0 / sr);
        let k = 1.0 / 0.707_f32;
        let a1 = 1.0 / (1.0 + g * (g + k));
        assert!(a1 > 0.0, "a1 should be positive, got {a1}");
        assert!(a1 < 1.0, "a1 should be less than 1.0, got {a1}");
    }

    #[test]
    fn test_punch_poll_status_returns_none() {
        let mut node = PunchNode::default();
        assert!(node.poll_status_impl().is_none());
    }

    #[test]
    fn test_punch_active_voices_is_zero() {
        let node = PunchNode::default();
        assert_eq!(node.active_voices_impl(), 0);
    }

    #[test]
    fn test_punch_latency_is_zero() {
        let node = PunchNode::default();
        assert_eq!(node.latency_samples_impl(), 0);
    }

    #[test]
    fn test_punch_get_midi_output_returns_none() {
        let mut node = PunchNode::default();
        assert!(node.get_midi_output_impl().is_none());
    }

    // --- New tests for enhanced features ---

    #[test]
    fn test_envelope_detector_follows_rising_signal() {
        let sr = 44100.0;
        let mut env = EnvelopeDetector::new(1.0, 50.0, sr);

        // Feed increasing signal - envelope should follow
        for i in 0..1000 {
            let input = (i as f32) / 1000.0;
            env.process(input);
        }
        assert!(
            env.level > 0.5,
            "Envelope should follow rising signal, got {}",
            env.level
        );
    }

    #[test]
    fn test_envelope_detector_slow_release() {
        let sr = 44100.0;
        let mut env = EnvelopeDetector::new(0.1, 100.0, sr);

        // Feed a loud burst then silence
        for _ in 0..100 {
            env.process(1.0);
        }
        let peak_level = env.level;
        assert!(peak_level > 0.9, "Should reach near 1.0, got {peak_level}");

        // Now feed silence - release should be slow
        for _ in 0..441 {
            // ~10ms at 44100
            env.process(0.0);
        }
        assert!(
            env.level > 0.3,
            "Release should be slow, level after 10ms should still be high, got {}",
            env.level
        );
    }

    #[test]
    fn test_envelope_detector_reset() {
        let sr = 44100.0;
        let mut env = EnvelopeDetector::new(1.0, 50.0, sr);
        for _ in 0..100 {
            env.process(1.0);
        }
        assert!(env.level > 0.5);
        env.reset();
        assert!(
            env.level.abs() < f32::EPSILON,
            "Reset should zero the level"
        );
    }

    #[test]
    fn test_transient_detection_logic() {
        // Simulate the transient detection: fast env > slow env during attack
        let sr = 44100.0;
        let mut fast = EnvelopeDetector::new(0.5, 20.0, sr);
        let mut slow = EnvelopeDetector::new(5.0, 100.0, sr);

        // Steady state first
        for _ in 0..4410 {
            fast.process(0.1);
            slow.process(0.1);
        }

        // Now a sudden transient
        let fast_before = fast.level;
        let slow_before = slow.level;
        for _ in 0..10 {
            fast.process(1.0);
            slow.process(1.0);
        }

        let transient = (fast.level - slow.level).max(0.0);
        assert!(
            transient > 0.0,
            "Fast env should react faster than slow env during transient. \
             Fast went {fast_before}->{}, Slow went {slow_before}->{}",
            fast.level,
            slow.level
        );
    }

    #[test]
    fn test_db_to_linear_zero_db() {
        let linear = PunchNode::db_to_linear(0.0);
        assert!(
            (linear - 1.0).abs() < 0.01,
            "0 dB should be ~1.0 linear, got {linear}"
        );
    }

    #[test]
    fn test_db_to_linear_positive() {
        let linear = PunchNode::db_to_linear(6.0);
        assert!(
            (linear - 2.0).abs() < 0.1,
            "+6 dB should be ~2.0 linear, got {linear}"
        );
    }

    #[test]
    fn test_db_to_linear_negative() {
        let linear = PunchNode::db_to_linear(-6.0);
        assert!(
            (linear - 0.5).abs() < 0.05,
            "-6 dB should be ~0.5 linear, got {linear}"
        );
    }

    #[test]
    fn test_mix_dry_wet_blend() {
        // Mix = 0 should give fully dry
        let dry = 0.8_f32;
        let wet = 0.2_f32;
        let mix_0 = dry * (1.0 - 0.0) + wet * 0.0;
        assert!((mix_0 - dry).abs() < 1e-6, "Mix=0 should be dry");

        // Mix = 1 should give fully wet
        let mix_1 = dry * (1.0 - 1.0) + wet * 1.0;
        assert!((mix_1 - wet).abs() < 1e-6, "Mix=1 should be wet");

        // Mix = 0.5 should be average
        let mix_half = dry * (1.0 - 0.5) + wet * 0.5;
        let expected = f32::midpoint(dry, wet);
        assert!(
            (mix_half - expected).abs() < 1e-6,
            "Mix=0.5 should be average"
        );
    }

    #[test]
    fn test_ensure_channel_state_resizes() {
        let mut node = PunchNode::default();
        assert_eq!(node.state.len(), 0);
        assert_eq!(node.fast_env.len(), 0);
        assert_eq!(node.slow_env.len(), 0);

        node.activate_impl(44100.0, 512);
        assert_eq!(node.state.len(), 8);
        assert_eq!(node.fast_env.len(), 8);
        assert_eq!(node.slow_env.len(), 8);

        // Check that envelope detectors were initialized with proper coefficients
        assert!(node.fast_env[0].attack_coeff > 0.0);
        assert!(node.fast_env[0].release_coeff > 0.0);
    }

    #[test]
    fn test_time_to_coeff_valid_range() {
        let coeff = EnvelopeDetector::time_to_coeff(5.0, 44100.0);
        assert!(
            coeff > 0.0 && coeff < 1.0,
            "Coefficient should be in (0,1), got {coeff}"
        );

        // Shorter time = faster = larger coefficient
        let coeff_fast = EnvelopeDetector::time_to_coeff(1.0, 44100.0);
        let coeff_slow = EnvelopeDetector::time_to_coeff(100.0, 44100.0);
        assert!(
            coeff_fast > coeff_slow,
            "Shorter time should give larger coefficient"
        );
    }

    #[test]
    fn test_nan_detection() {
        let val = f64::NAN;
        assert!(val.is_nan());
        // The process function replaces NaN with 0.0
        let output = if val.is_nan() { 0.0_f32 } else { val as f32 };
        assert!(output.abs() < f32::EPSILON);
    }

    #[test]
    fn test_smoothed_param_converges() {
        let mut param = ParameterSmoother::new_with_time_constant(0.0, 0.005, 44100.0);
        param.set_target(1.0);
        for _ in 0..4410 {
            param.process();
        }
        assert!(
            (param.current - 1.0).abs() < 0.001,
            "Should converge to 1.0, got {}",
            param.current
        );
    }

    #[test]
    fn test_punch_reset_clears_svf_envelopes_and_smoothers() {
        use crate::graph::{DataBatch, DataValue, GraphNode};

        const FRAMES: usize = 32;
        const CHANNELS: usize = 1;
        const SAMPLE_RATE: f32 = 44100.0;
        const CUTOFF_HZ: f32 = 800.0;
        const RES_VAL: f32 = 1.2;
        const DRIVE_VAL: f32 = 0.4;
        const OUT_GAIN_VAL: f32 = 1.0;
        const ATTACK_BOOST_DB: f32 = 6.0;
        const SUSTAIN_VAL: f32 = 0.8;
        const ENV_ATTACK_MS: f32 = 5.0;
        const ENV_RELEASE_MS: f32 = 50.0;
        const MIX_VAL: f32 = 1.0;
        const SIGNAL_VAL: f32 = 0.7;

        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext::new(SAMPLE_RATE, CHANNELS, 0);

        let build_batch = |pool: &mut AudioBufferPool| {
            let mut in_buf = pool.get_audio_buffer_zeroed(FRAMES, CHANNELS);
            in_buf.as_raw_mut().fill(SIGNAL_VAL);
            DataBatch::new(alloc::vec![DataValue::Audio(in_buf)])
        };

        let mut node = PunchNode {
            cutoff: CUTOFF_HZ,
            res: RES_VAL,
            drive: DRIVE_VAL,
            out_gain: OUT_GAIN_VAL,
            attack_boost: ATTACK_BOOST_DB,
            sustain: SUSTAIN_VAL,
            env_attack_ms: ENV_ATTACK_MS,
            env_release_ms: ENV_RELEASE_MS,
            mix: MIX_VAL,
            ..PunchNode::default()
        };
        let dirty_batch = build_batch(&mut pool);
        let dirty_out = node.process_buffer(dirty_batch, FRAMES, &mut pool, &ctx);
        assert_ne!(dirty_out.len(), 0);
        assert!(node.state[0].ic1eq.abs() > 1e-6 || node.state[0].ic2eq.abs() > 1e-6);
        assert!(node.fast_env[0].level > 0.0);

        node.reset();

        assert!(
            node.state
                .iter()
                .all(|s| s.ic1eq.abs() < f32::EPSILON && s.ic2eq.abs() < f32::EPSILON)
        );
        assert!(node.fast_env.iter().all(|e| e.level.abs() < f32::EPSILON));
        assert!(node.slow_env.iter().all(|e| e.level.abs() < f32::EPSILON));
        assert!((node.cutoff - CUTOFF_HZ).abs() < f32::EPSILON);
        assert!((node.attack_boost - ATTACK_BOOST_DB).abs() < f32::EPSILON);

        let mut fresh = PunchNode {
            cutoff: CUTOFF_HZ,
            res: RES_VAL,
            drive: DRIVE_VAL,
            out_gain: OUT_GAIN_VAL,
            attack_boost: ATTACK_BOOST_DB,
            sustain: SUSTAIN_VAL,
            env_attack_ms: ENV_ATTACK_MS,
            env_release_ms: ENV_RELEASE_MS,
            mix: MIX_VAL,
            ..PunchNode::default()
        };
        fresh.reset();

        let out_reset = node.process_buffer(build_batch(&mut pool), FRAMES, &mut pool, &ctx);
        let out_fresh = fresh.process_buffer(build_batch(&mut pool), FRAMES, &mut pool, &ctx);

        let Some(DataValue::Audio(buf_reset)) = out_reset.get(0) else {
            panic!("Expected audio output after reset");
        };
        let Some(DataValue::Audio(buf_fresh)) = out_fresh.get(0) else {
            panic!("Expected audio output from fresh node");
        };
        for (&a, &b) in buf_reset.as_raw().iter().zip(buf_fresh.as_raw().iter()) {
            assert!(
                (a - b).abs() < 1e-6,
                "PunchNode mismatch after reset: {a} vs {b}"
            );
        }
    }
}
