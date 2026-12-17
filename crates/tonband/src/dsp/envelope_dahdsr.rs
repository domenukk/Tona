#[cfg(feature = "simd")]
use wide::f32x8;

use crate::fast_math::ext::MissingFloatExt;

/// Threshold below which a release stage is considered completely silent.
const ENVELOPE_IDLE_THRESHOLD: f32 = 1e-5;
/// Epsilon for stage completion (`stage_progress >= 1.0 - 1e-6`) to avoid 1-sample float drift.
const STAGE_COMPLETE_EPS: f32 = 1.0 - 1e-6;
/// Fast-release voice-stealing crossfade time in seconds (10 ms).
const FAST_RELEASE_TIME_S: f32 = 0.010;
/// Maximum tension curve magnitude clamp to avoid division-by-zero in rational shaping.
const MAX_TENSION_CURVE: f32 = 1.0;
/// Denominator scaling factor in `k_c = 2c / (1 - 0.95|c|)`.
const TENSION_DENOM_SCALE: f32 = 0.95;
/// Default analog RC-discharge concave tension curve (`phi(0.5) = 0.1386`, `-17.2 dB` at half-time).
pub const DEFAULT_RC_DECAY_RELEASE_CURVE: f32 = -0.75;

#[cfg(feature = "simd")]
const SIMD_LANE_OFFSETS: [f32; 8] = [1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0];

/// Stage of a [`DahdsrEnvelope`].
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DahdsrStage {
    #[default]
    Idle = 0,
    Delay = 1,
    Attack = 2,
    Hold = 3,
    Decay = 4,
    Sustain = 5,
    Release = 6,
    FastRelease = 7,
}

/// Looping behavior of a [`DahdsrEnvelope`] while gated on.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EnvelopeLoopMode {
    #[default]
    OneShot = 0,
    LoopAttackDecay = 1,
    LoopAttackHoldDecay = 2,
}

impl EnvelopeLoopMode {
    #[inline]
    #[must_use]
    pub const fn from_u8(val: u8) -> Self {
        match val {
            1 => Self::LoopAttackDecay,
            2 => Self::LoopAttackHoldDecay,
            _ => Self::OneShot,
        }
    }
}

/// Parameter configuration for [`DahdsrEnvelope`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DahdsrParams {
    pub delay_s: f32,
    pub attack_s: f32,
    pub hold_s: f32,
    pub decay_s: f32,
    pub sustain_level: f32,
    pub release_s: f32,
    pub attack_curve: f32,
    pub decay_curve: f32,
    pub release_curve: f32,
    pub loop_mode: EnvelopeLoopMode,
}

impl Default for DahdsrParams {
    #[inline]
    fn default() -> Self {
        Self {
            delay_s: 0.0,
            attack_s: 0.005,
            hold_s: 0.0,
            decay_s: 0.100,
            sustain_level: 0.7,
            release_s: 0.150,
            attack_curve: 0.0,
            decay_curve: DEFAULT_RC_DECAY_RELEASE_CURVE,
            release_curve: DEFAULT_RC_DECAY_RELEASE_CURVE,
            loop_mode: EnvelopeLoopMode::OneShot,
        }
    }
}

/// Precomputes the rational tension coefficient `k_c` from normalized curve `c` in `[-1.0, 1.0]`.
///
/// - `c = 0.0 => k_c = 0.0` (exact linear slope `phi(tau) = tau`)
/// - `c > 0.0 => k_c = 2c / (1 - 0.95c) > 0` (convex / fast initial rise)
/// - `c < 0.0 => k_c = -p / (1 + p)` in `(-1, 0)` where `p = 2|c| / (1 - 0.95|c|)` (concave / exponential punch)
#[inline]
#[must_use]
pub fn compute_tension_k(curve: f32) -> f32 {
    let c = curve.clamp(-MAX_TENSION_CURVE, MAX_TENSION_CURVE);
    if c.abs() < 1e-6 {
        return 0.0;
    }
    let abs_c = c.abs();
    let p = (2.0 * abs_c) / (1.0 - TENSION_DENOM_SCALE * abs_c);
    if c > 0.0 { p } else { -p / (1.0 + p) }
}

/// Evaluates the rational tension transfer function `phi(tau, c) = tau * (1 + k_c) / (1 + k_c * tau)`
/// using a precomputed coefficient `k_c` from [`compute_tension_k`].
#[inline]
#[must_use]
pub fn shape_tension_with_k(tau: f32, k_c: f32) -> f32 {
    let t = tau.clamp(0.0, 1.0);
    (t * (1.0 + k_c)) / (1.0 + k_c * t)
}

/// Evaluates the rational tension transfer function `phi(tau, c)` directly for `tau` in `[0, 1]`
/// and `c` in `[-1, 1]`.
#[inline]
#[must_use]
pub fn eval_tension_curve(tau: f32, curve: f32) -> f32 {
    let k_c = compute_tension_k(curve);
    shape_tension_with_k(tau, k_c)
}

/// Variable-slope 6-stage DAHDSR (Delay, Attack, Hold, Decay, Sustain, Release) envelope
/// generator with rational slope tension shaping, loop modes, and `f32x8` SIMD vectorization.
#[derive(Debug, Clone)]
pub struct DahdsrEnvelope {
    pub stage: DahdsrStage,
    pub current_level: f32,
    pub sustain_level: f32,
    pub loop_mode: EnvelopeLoopMode,

    stage_progress: f32,
    stage_start_level: f32,
    delay_samples: u32,
    delay_remaining: u32,
    hold_samples: u32,
    hold_remaining: u32,

    attack_inc: f32,
    decay_inc: f32,
    release_inc: f32,
    fast_release_inc: f32,

    attack_k: f32,
    decay_k: f32,
    release_k: f32,

    last_params: DahdsrParams,
    last_sr: f32,
}

impl Default for DahdsrEnvelope {
    fn default() -> Self {
        let default_params = DahdsrParams::default();
        let mut env = Self {
            stage: DahdsrStage::Idle,
            current_level: 0.0,
            sustain_level: default_params.sustain_level,
            loop_mode: EnvelopeLoopMode::OneShot,
            stage_progress: 0.0,
            stage_start_level: 0.0,
            delay_samples: 0,
            delay_remaining: 0,
            hold_samples: 0,
            hold_remaining: 0,
            attack_inc: 0.005,
            decay_inc: 0.0005,
            release_inc: 0.0005,
            fast_release_inc: 1.0 / (FAST_RELEASE_TIME_S * 44100.0),
            attack_k: compute_tension_k(default_params.attack_curve),
            decay_k: compute_tension_k(default_params.decay_curve),
            release_k: compute_tension_k(default_params.release_curve),
            last_params: default_params,
            last_sr: -1.0,
        };
        env.set_dahdsr_params(default_params, 44100.0);
        env
    }
}

impl DahdsrEnvelope {
    #[inline]
    #[must_use]
    pub const fn is_idle(&self) -> bool {
        matches!(self.stage, DahdsrStage::Idle)
    }

    /// Triggers the envelope from the beginning (`Delay` if `delay_samples > 0`, else `Attack`),
    /// starting smoothly from `self.current_level` to avoid retrigger clicks.
    #[inline]
    pub fn trigger(&mut self) {
        self.stage_start_level = if self.stage == DahdsrStage::Idle {
            0.0
        } else {
            self.current_level
        };
        self.stage_progress = 0.0;
        if self.delay_samples > 0 {
            self.delay_remaining = self.delay_samples;
            self.stage = DahdsrStage::Delay;
        } else {
            self.stage = DahdsrStage::Attack;
        }
    }

    /// Retriggers the envelope from an inherited level (e.g. when stealing an active voice),
    /// preserving both `current_level` and `stage_start_level` so the new attack ramps smoothly
    /// from `inherited_level` to `1.0` without a one-sample drop to zero.
    #[inline]
    pub const fn retrigger_from_level(&mut self, inherited_level: f32) {
        let level = inherited_level.clamp(0.0, 1.0);
        self.current_level = level;
        self.stage_start_level = level;
        self.stage_progress = 0.0;
        if self.delay_samples > 0 {
            self.delay_remaining = self.delay_samples;
            self.stage = DahdsrStage::Delay;
        } else {
            self.stage = DahdsrStage::Attack;
        }
    }

    /// Triggers the envelope in single-trigger legato mode: if already active in an
    /// pre-release stage (`Delay`, `Attack`, `Hold`, `Decay`, `Sustain`), preserves
    /// the current envelope stage and level without retriggering.
    #[inline]
    pub fn trigger_legato(&mut self) {
        if matches!(
            self.stage,
            DahdsrStage::Idle | DahdsrStage::Release | DahdsrStage::FastRelease
        ) {
            self.trigger();
        }
    }

    /// Releases the envelope from its current level into [`DahdsrStage::Release`].
    #[inline]
    pub const fn release(&mut self) {
        if !matches!(self.stage, DahdsrStage::Idle | DahdsrStage::FastRelease) {
            self.stage_start_level = self.current_level;
            self.stage_progress = 0.0;
            self.stage = DahdsrStage::Release;
        }
    }

    /// Forces a 10 ms equal-power cosine fade-out for click-free voice stealing.
    #[inline]
    pub fn force_release_fast(&mut self, sample_rate: f32) {
        let sr = sample_rate.max(1.0);
        self.stage_start_level = self.current_level;
        self.stage_progress = 0.0;
        self.fast_release_inc = 1.0 / (FAST_RELEASE_TIME_S * sr);
        self.stage = DahdsrStage::FastRelease;
    }

    /// Configures traditional 4-stage ADSR parameters with default curves (`0.0` attack,
    /// `-0.5` decay/release) for drop-in compatibility with [`crate::dsp::envelope::LiteEnvelope`].
    #[inline]
    pub fn set_params(
        &mut self,
        attack_s: f32,
        decay_s: f32,
        sustain: f32,
        release_s: f32,
        sample_rate: f32,
    ) {
        let params = DahdsrParams {
            delay_s: self.last_params.delay_s,
            attack_s,
            hold_s: self.last_params.hold_s,
            decay_s,
            sustain_level: sustain,
            release_s,
            attack_curve: self.last_params.attack_curve,
            decay_curve: self.last_params.decay_curve,
            release_curve: self.last_params.release_curve,
            loop_mode: self.last_params.loop_mode,
        };
        self.set_dahdsr_params(params, sample_rate);
    }

    /// Updates the 6 DAHDSR stage times and sustain level while preserving curves and loop mode.
    #[inline]
    pub fn set_stages(
        &mut self,
        (delay_s, hold_s): (f32, f32),
        (attack_s, decay_s, sustain, release_s): (f32, f32, f32, f32),
        sample_rate: f32,
    ) {
        let params = DahdsrParams {
            delay_s,
            attack_s,
            hold_s,
            decay_s,
            sustain_level: sustain,
            release_s,
            attack_curve: self.last_params.attack_curve,
            decay_curve: self.last_params.decay_curve,
            release_curve: self.last_params.release_curve,
            loop_mode: self.last_params.loop_mode,
        };
        self.set_dahdsr_params(params, sample_rate);
    }

    /// Sets the envelope loop mode (`OneShot`, `LoopAttackDecay`, `LoopAttackHoldDecay`).
    #[inline]
    pub const fn set_loop_mode(&mut self, loop_mode: EnvelopeLoopMode) {
        self.loop_mode = loop_mode;
        self.last_params.loop_mode = loop_mode;
    }

    /// Updates the slope tension curves (`[-1.0, 1.0]`) for Attack, Decay, and Release.
    #[inline]
    pub fn set_curves(&mut self, attack_curve: f32, decay_curve: f32, release_curve: f32) {
        if (self.last_params.attack_curve - attack_curve).abs() > 1e-6 {
            self.last_params.attack_curve = attack_curve;
            self.attack_k = compute_tension_k(attack_curve);
        }
        if (self.last_params.decay_curve - decay_curve).abs() > 1e-6 {
            self.last_params.decay_curve = decay_curve;
            self.decay_k = compute_tension_k(decay_curve);
        }
        if (self.last_params.release_curve - release_curve).abs() > 1e-6 {
            self.last_params.release_curve = release_curve;
            self.release_k = compute_tension_k(release_curve);
        }
    }

    /// Configures the full 6-stage DAHDSR parameters, slope tension curves, and loop mode.
    pub fn set_dahdsr_params(&mut self, params: DahdsrParams, sample_rate: f32) {
        let sr = sample_rate.max(1.0);
        if self.last_params == params && (self.last_sr - sr).abs() < 1e-3 {
            return;
        }
        self.last_params = params;
        self.last_sr = sr;

        self.delay_samples = MissingFloatExt::round(params.delay_s.max(0.0) * sr) as u32;
        self.hold_samples = (params.hold_s.max(0.0) * sr).round() as u32;
        let new_sustain = params.sustain_level.clamp(0.0, 1.0);
        if matches!(self.stage, DahdsrStage::Decay | DahdsrStage::Sustain)
            && (self.sustain_level - new_sustain).abs() > ENVELOPE_IDLE_THRESHOLD
        {
            self.stage_start_level = self.current_level;
            self.stage_progress = 0.0;
            self.stage = DahdsrStage::Decay;
        }
        self.sustain_level = new_sustain;
        self.loop_mode = params.loop_mode;

        self.attack_inc = if params.attack_s <= 0.0 {
            1.0
        } else {
            1.0 / (params.attack_s * sr).max(1.0)
        };
        self.decay_inc = if params.decay_s <= 0.0 {
            1.0
        } else {
            1.0 / (params.decay_s * sr).max(1.0)
        };
        self.release_inc = if params.release_s <= 0.0 {
            1.0
        } else {
            1.0 / (params.release_s * sr).max(1.0)
        };
        self.fast_release_inc = 1.0 / (FAST_RELEASE_TIME_S * sr);

        self.attack_k = compute_tension_k(params.attack_curve);
        self.decay_k = compute_tension_k(params.decay_curve);
        self.release_k = compute_tension_k(params.release_curve);
    }

    #[inline]
    const fn transition_after_attack(&mut self) {
        self.current_level = 1.0;
        self.stage_progress = 0.0;
        let use_hold =
            self.hold_samples > 0 && !matches!(self.loop_mode, EnvelopeLoopMode::LoopAttackDecay);
        if use_hold {
            self.hold_remaining = self.hold_samples;
            self.stage = DahdsrStage::Hold;
        } else {
            self.stage_start_level = 1.0;
            self.stage = DahdsrStage::Decay;
        }
    }

    #[inline]
    const fn transition_after_decay(&mut self) {
        self.current_level = self.sustain_level;
        self.stage_progress = 0.0;
        match self.loop_mode {
            EnvelopeLoopMode::OneShot => {
                self.stage = DahdsrStage::Sustain;
            }
            EnvelopeLoopMode::LoopAttackDecay | EnvelopeLoopMode::LoopAttackHoldDecay => {
                self.stage_start_level = self.sustain_level;
                self.stage = DahdsrStage::Attack;
            }
        }
    }

    /// Advances the envelope by 1 sample and returns the current output level in `[0.0, 1.0]`.
    #[inline]
    pub fn process(&mut self) -> f32 {
        match self.stage {
            DahdsrStage::Idle => {
                self.current_level = 0.0;
            }
            DahdsrStage::Delay => {
                if self.delay_remaining > 0 {
                    self.delay_remaining -= 1;
                    if self.delay_remaining == 0 {
                        self.stage = DahdsrStage::Attack;
                        self.stage_progress = 0.0;
                    }
                } else {
                    self.stage = DahdsrStage::Attack;
                    self.stage_progress = 0.0;
                }
            }
            DahdsrStage::Attack => {
                self.stage_progress += self.attack_inc;
                if self.stage_progress >= STAGE_COMPLETE_EPS {
                    self.transition_after_attack();
                } else {
                    let shaped = shape_tension_with_k(self.stage_progress, self.attack_k);
                    self.current_level =
                        self.stage_start_level + (1.0 - self.stage_start_level) * shaped;
                }
            }
            DahdsrStage::Hold => {
                self.current_level = 1.0;
                if self.hold_remaining > 0 {
                    self.hold_remaining -= 1;
                    if self.hold_remaining == 0 {
                        self.stage_start_level = 1.0;
                        self.stage_progress = 0.0;
                        self.stage = DahdsrStage::Decay;
                    }
                } else {
                    self.stage_start_level = 1.0;
                    self.stage_progress = 0.0;
                    self.stage = DahdsrStage::Decay;
                }
            }
            DahdsrStage::Decay => {
                self.stage_progress += self.decay_inc;
                if self.stage_progress >= STAGE_COMPLETE_EPS {
                    self.transition_after_decay();
                } else {
                    let shaped = shape_tension_with_k(1.0 - self.stage_progress, self.decay_k);
                    self.current_level =
                        self.sustain_level + (self.stage_start_level - self.sustain_level) * shaped;
                }
            }
            DahdsrStage::Sustain => {
                self.current_level = self.sustain_level;
            }
            DahdsrStage::Release => {
                if self.stage_start_level <= ENVELOPE_IDLE_THRESHOLD {
                    self.current_level = 0.0;
                    self.stage = DahdsrStage::Idle;
                } else {
                    self.stage_progress += self.release_inc;
                    if self.stage_progress >= STAGE_COMPLETE_EPS {
                        self.current_level = 0.0;
                        self.stage = DahdsrStage::Idle;
                    } else {
                        let shaped =
                            shape_tension_with_k(1.0 - self.stage_progress, self.release_k);
                        self.current_level = self.stage_start_level * shaped;
                        if self.current_level <= ENVELOPE_IDLE_THRESHOLD {
                            self.current_level = 0.0;
                            self.stage = DahdsrStage::Idle;
                        }
                    }
                }
            }
            DahdsrStage::FastRelease => {
                self.stage_progress += self.fast_release_inc;
                if self.stage_progress >= STAGE_COMPLETE_EPS {
                    self.current_level = 0.0;
                    self.stage = DahdsrStage::Idle;
                } else {
                    let gain = crate::fast_math::fast_cos_norm(self.stage_progress * 0.25);
                    self.current_level = self.stage_start_level * gain;
                }
            }
        }
        self.current_level
    }

    /// Evaluates 8 consecutive envelope samples using `f32x8` SIMD vectorization when
    /// all 8 samples lie within a single continuous stage, falling back to scalar transitions
    /// on stage boundaries.
    #[cfg(feature = "simd")]
    #[inline]
    pub fn process_f32x8(&mut self) -> f32x8 {
        match self.stage {
            DahdsrStage::Idle => f32x8::ZERO,
            DahdsrStage::Sustain => {
                self.current_level = self.sustain_level;
                f32x8::splat(self.sustain_level)
            }
            DahdsrStage::Attack
                if self.stage_progress + 8.0 * self.attack_inc < STAGE_COMPLETE_EPS =>
            {
                let offsets = f32x8::from_array(SIMD_LANE_OFFSETS);
                let tau =
                    f32x8::splat(self.stage_progress) + offsets * f32x8::splat(self.attack_inc);
                self.stage_progress += 8.0 * self.attack_inc;
                let k = f32x8::splat(self.attack_k);
                let shaped = (tau * (f32x8::ONE + k)) / (f32x8::ONE + k * tau);
                let start = f32x8::splat(self.stage_start_level);
                let span = f32x8::splat(1.0 - self.stage_start_level);
                let out = start + span * shaped;
                self.current_level = out.as_array()[7];
                out
            }
            DahdsrStage::Decay
                if self.stage_progress + 8.0 * self.decay_inc < STAGE_COMPLETE_EPS =>
            {
                let offsets = f32x8::from_array(SIMD_LANE_OFFSETS);
                let tau =
                    f32x8::splat(self.stage_progress) + offsets * f32x8::splat(self.decay_inc);
                self.stage_progress += 8.0 * self.decay_inc;
                let inv_tau = f32x8::ONE - tau;
                let k = f32x8::splat(self.decay_k);
                let shaped = (inv_tau * (f32x8::ONE + k)) / (f32x8::ONE + k * inv_tau);
                let sus = f32x8::splat(self.sustain_level);
                let span = f32x8::splat(self.stage_start_level - self.sustain_level);
                let out = sus + span * shaped;
                self.current_level = out.as_array()[7];
                out
            }
            DahdsrStage::Release
                if self.stage_start_level > ENVELOPE_IDLE_THRESHOLD
                    && self.stage_progress + 8.0 * self.release_inc < STAGE_COMPLETE_EPS =>
            {
                let offsets = f32x8::from_array(SIMD_LANE_OFFSETS);
                let tau =
                    f32x8::splat(self.stage_progress) + offsets * f32x8::splat(self.release_inc);
                self.stage_progress += 8.0 * self.release_inc;
                let inv_tau = f32x8::ONE - tau;
                let k = f32x8::splat(self.release_k);
                let shaped = (inv_tau * (f32x8::ONE + k)) / (f32x8::ONE + k * inv_tau);
                let out = f32x8::splat(self.stage_start_level) * shaped;
                let last_val = out.as_array()[7];
                self.current_level = last_val;
                if last_val <= ENVELOPE_IDLE_THRESHOLD {
                    self.current_level = 0.0;
                    self.stage = DahdsrStage::Idle;
                }
                out
            }
            _ => {
                let mut out = [0.0; 8];
                for sample in &mut out {
                    *sample = self.process();
                }
                f32x8::from_array(out)
            }
        }
    }

    /// Alias for [`Self::process_f32x8`] matching [`crate::dsp::envelope::LiteEnvelope::process_vector`].
    #[cfg(feature = "simd")]
    #[inline]
    pub fn process_vector(&mut self) -> f32x8 {
        self.process_f32x8()
    }

    /// Advances the envelope by 8 samples and returns the exact midpoint of sample 0 and sample 7,
    /// avoiding 6 redundant intermediate rational divisions when only the sub-block midpoint is used.
    #[inline]
    pub fn process_subblock_8_midpoint(&mut self) -> f32 {
        match self.stage {
            DahdsrStage::Idle => 0.0,
            DahdsrStage::Sustain => {
                self.current_level = self.sustain_level;
                self.sustain_level
            }
            DahdsrStage::Attack
                if self.stage_progress + 8.0 * self.attack_inc < STAGE_COMPLETE_EPS =>
            {
                let tau0 = self.stage_progress + self.attack_inc;
                let tau7 = self.stage_progress + 8.0 * self.attack_inc;
                self.stage_progress = tau7;
                let k = self.attack_k;
                let one_plus_k = 1.0 + k;
                let shaped0 = (tau0 * one_plus_k) / (1.0 + k * tau0);
                let shaped7 = (tau7 * one_plus_k) / (1.0 + k * tau7);
                let span = 1.0 - self.stage_start_level;
                let out0 = self.stage_start_level + span * shaped0;
                let out7 = self.stage_start_level + span * shaped7;
                self.current_level = out7;
                f32::midpoint(out0, out7)
            }
            DahdsrStage::Decay
                if self.stage_progress + 8.0 * self.decay_inc < STAGE_COMPLETE_EPS =>
            {
                let tau0 = self.stage_progress + self.decay_inc;
                let tau7 = self.stage_progress + 8.0 * self.decay_inc;
                self.stage_progress = tau7;
                let inv0 = 1.0 - tau0;
                let inv7 = 1.0 - tau7;
                let k = self.decay_k;
                let one_plus_k = 1.0 + k;
                let shaped0 = (inv0 * one_plus_k) / (1.0 + k * inv0);
                let shaped7 = (inv7 * one_plus_k) / (1.0 + k * inv7);
                let span = self.stage_start_level - self.sustain_level;
                let out0 = self.sustain_level + span * shaped0;
                let out7 = self.sustain_level + span * shaped7;
                self.current_level = out7;
                f32::midpoint(out0, out7)
            }
            DahdsrStage::Release
                if self.stage_start_level > ENVELOPE_IDLE_THRESHOLD
                    && self.stage_progress + 8.0 * self.release_inc < STAGE_COMPLETE_EPS =>
            {
                let tau0 = self.stage_progress + self.release_inc;
                let tau7 = self.stage_progress + 8.0 * self.release_inc;
                self.stage_progress = tau7;
                let inv0 = 1.0 - tau0;
                let inv7 = 1.0 - tau7;
                let k = self.release_k;
                let one_plus_k = 1.0 + k;
                let out0 = self.stage_start_level * ((inv0 * one_plus_k) / (1.0 + k * inv0));
                let out7 = self.stage_start_level * ((inv7 * one_plus_k) / (1.0 + k * inv7));
                self.current_level = out7;
                if out7 <= ENVELOPE_IDLE_THRESHOLD {
                    self.current_level = 0.0;
                    self.stage = DahdsrStage::Idle;
                }
                f32::midpoint(out0, out7)
            }
            _ => {
                let first = self.process();
                for _ in 1..7 {
                    self.process();
                }
                let last = self.process();
                f32::midpoint(first, last)
            }
        }
    }

    /// Advances the envelope state by `n` samples.
    #[inline]
    pub fn advance_n(&mut self, n: usize) {
        if matches!(self.stage, DahdsrStage::Idle | DahdsrStage::Sustain) {
            if self.stage == DahdsrStage::Sustain {
                self.current_level = self.sustain_level;
            }
            return;
        }
        for _ in 0..n {
            self.process();
            if matches!(self.stage, DahdsrStage::Idle | DahdsrStage::Sustain) {
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_dahdsr_delay_hold_and_tension_curves() {
        // 1. Verify rational tension curve midpoint properties at tau = 0.5:
        let mid_linear = eval_tension_curve(0.5, 0.0);
        let mid_concave = eval_tension_curve(0.5, -0.8);
        let mid_convex = eval_tension_curve(0.5, 0.8);

        assert!(
            (mid_linear - 0.5).abs() <= 1e-6,
            "Linear tension curve at tau=0.5 should be 0.5, got {mid_linear}"
        );
        assert!(
            mid_concave < 0.25,
            "Concave tension curve (c=-0.8) at tau=0.5 should be < 0.25, got {mid_concave}"
        );
        assert!(
            mid_convex > 0.75,
            "Convex tension curve (c=+0.8) at tau=0.5 should be > 0.75, got {mid_convex}"
        );

        // 2. Verify exact sample counts for Delay and Hold stages:
        let sr = 1000.0;
        let mut env = DahdsrEnvelope::default();
        env.set_dahdsr_params(
            DahdsrParams {
                delay_s: 0.015,  // 15 samples
                attack_s: 0.020, // 20 samples
                hold_s: 0.012,   // 12 samples
                decay_s: 0.030,  // 30 samples
                sustain_level: 0.4,
                release_s: 0.025, // 25 samples
                attack_curve: 0.0,
                decay_curve: 0.0,
                release_curve: 0.0,
                loop_mode: EnvelopeLoopMode::OneShot,
            },
            sr,
        );

        env.trigger();
        assert_eq!(env.stage, DahdsrStage::Delay);

        let mut delay_count = 0;
        while env.stage == DahdsrStage::Delay {
            let v = env.process();
            assert_eq!(v, 0.0);
            delay_count += 1;
        }
        assert_eq!(delay_count, 15, "Delay stage must last exactly 15 samples");
        assert_eq!(env.stage, DahdsrStage::Attack);

        let mut attack_count = 0;
        while env.stage == DahdsrStage::Attack {
            env.process();
            attack_count += 1;
        }
        assert_eq!(
            attack_count, 20,
            "Attack stage must last exactly 20 samples"
        );
        assert_eq!(env.stage, DahdsrStage::Hold);
        assert!((env.current_level - 1.0).abs() < 1e-6);

        let mut hold_count = 0;
        while env.stage == DahdsrStage::Hold {
            let v = env.process();
            assert!((v - 1.0).abs() < 1e-6);
            hold_count += 1;
        }
        assert_eq!(hold_count, 12, "Hold stage must last exactly 12 samples");
        assert_eq!(env.stage, DahdsrStage::Decay);
    }

    #[test]
    fn test_dahdsr_loop_ad_and_ahdsr_modes() {
        let sr = 48_000.0;
        let mut env = DahdsrEnvelope::default();
        env.set_dahdsr_params(
            DahdsrParams {
                delay_s: 0.0,
                attack_s: 0.050, // 50 ms = 2400 samples
                hold_s: 0.025,   // ignored in LoopAttackDecay
                decay_s: 0.050,  // 50 ms = 2400 samples
                sustain_level: 0.0,
                release_s: 0.050,
                attack_curve: 0.0,
                decay_curve: 0.0,
                release_curve: 0.0,
                loop_mode: EnvelopeLoopMode::LoopAttackDecay,
            },
            sr,
        );

        env.trigger();
        let mut peak_count = 0usize;
        let mut prev_stage = env.stage;
        for _ in 0..(sr as usize) {
            env.process();
            if prev_stage == DahdsrStage::Attack && env.stage == DahdsrStage::Decay {
                peak_count += 1;
            }
            prev_stage = env.stage;
        }
        assert_eq!(
            peak_count, 10,
            "1.0s gate with 50ms attack + 50ms decay in LoopAttackDecay must produce exactly 10 peaks"
        );

        // Also verify LoopAttackHoldDecay includes the 25ms hold (125ms period -> 8 peaks in 1.0s)
        let mut env_ahd = DahdsrEnvelope::default();
        env_ahd.set_dahdsr_params(
            DahdsrParams {
                delay_s: 0.0,
                attack_s: 0.050,
                hold_s: 0.025,
                decay_s: 0.050,
                sustain_level: 0.0,
                release_s: 0.050,
                attack_curve: 0.0,
                decay_curve: 0.0,
                release_curve: 0.0,
                loop_mode: EnvelopeLoopMode::LoopAttackHoldDecay,
            },
            sr,
        );
        env_ahd.trigger();
        let mut ahd_peaks = 0usize;
        let mut prev = env_ahd.stage;
        for _ in 0..(sr as usize) {
            env_ahd.process();
            if prev == DahdsrStage::Attack && env_ahd.stage == DahdsrStage::Hold {
                ahd_peaks += 1;
            }
            prev = env_ahd.stage;
        }
        assert_eq!(ahd_peaks, 8);
    }

    #[test]
    fn test_dahdsr_curve_shaping_concavity_and_monotonicity() {
        for &c in &[-0.95_f32, -0.8, -0.4, 0.0, 0.4, 0.8, 0.95] {
            let mut prev = 0.0_f32;
            for step in 0..=100 {
                let tau = (step as f32) * 0.01;
                let y = eval_tension_curve(tau, c);
                assert!(
                    y >= prev - 1e-6,
                    "Curve c={c} must be monotonically non-decreasing: tau={tau}, y={y} < prev={prev}"
                );
                prev = y;
            }
            assert!((eval_tension_curve(0.0, c) - 0.0).abs() < 1e-6);
            assert!((eval_tension_curve(1.0, c) - 1.0).abs() < 1e-6);
        }
        assert!(eval_tension_curve(0.5, -0.8) < 0.25);
        assert!(eval_tension_curve(0.5, 0.8) > 0.75);
    }

    #[test]
    fn test_dahdsr_default_decay_release_curves_match_rc_exponential() {
        const SAMPLE_RATE_HZ: f32 = 48_000.0;
        const STAGE_DURATION_S: f32 = 0.100;
        const HALF_STAGE_SAMPLES: usize = 2_400;
        const RC_HALF_TIME_MAX_LEVEL: f32 = 0.16;
        const RC_HALF_TIME_MIN_LEVEL: f32 = 0.08;

        let defaults = DahdsrParams::default();
        let mid_decay_shape = eval_tension_curve(0.5, defaults.decay_curve);
        let mid_release_shape = eval_tension_curve(0.5, defaults.release_curve);
        assert!(
            (RC_HALF_TIME_MIN_LEVEL..=RC_HALF_TIME_MAX_LEVEL).contains(&mid_decay_shape),
            "Default decay_curve ({}) must produce RC-exponential midpoint in [{RC_HALF_TIME_MIN_LEVEL}, {RC_HALF_TIME_MAX_LEVEL}], got {mid_decay_shape}",
            defaults.decay_curve
        );
        assert!(
            (RC_HALF_TIME_MIN_LEVEL..=RC_HALF_TIME_MAX_LEVEL).contains(&mid_release_shape),
            "Default release_curve ({}) must produce RC-exponential midpoint in [{RC_HALF_TIME_MIN_LEVEL}, {RC_HALF_TIME_MAX_LEVEL}], got {mid_release_shape}",
            defaults.release_curve
        );

        let mut env = DahdsrEnvelope::default();
        env.set_params(0.0, STAGE_DURATION_S, 0.0, STAGE_DURATION_S, SAMPLE_RATE_HZ);
        env.trigger();
        // First sample completes 0s attack -> 1.0, then enters Decay
        assert!(env.process().is_finite());
        for _ in 0..HALF_STAGE_SAMPLES {
            assert!(env.process().is_finite());
        }
        assert!(
            env.current_level <= RC_HALF_TIME_MAX_LEVEL,
            "DahdsrEnvelope::default() decay midpoint must be RC-exponential (<= {RC_HALF_TIME_MAX_LEVEL}), got {}",
            env.current_level
        );
    }
}
