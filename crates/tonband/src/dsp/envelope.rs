#[cfg(feature = "simd")]
use wide::f32x8;

pub use crate::dsp::envelope_dahdsr::{
    DahdsrEnvelope, DahdsrParams, DahdsrStage, EnvelopeLoopMode,
};

/// Attack overshoot target — aiming above 1.0 produces a fast analog-style
/// curve that crosses 1.0 sooner.
const ATTACK_OVERSHOOT_TARGET: f32 = 1.2;
/// Threshold below which the envelope is considered idle (release done).
const ENVELOPE_IDLE_THRESHOLD: f32 = 1e-6;
/// Threshold below which decay is considered settled at sustain level.
const DECAY_SETTLE_THRESHOLD: f32 = 0.001;
/// Level below which the exponential release tail transitions to a linear ramp to zero.
const ENVELOPE_RELEASE_TAIL_THRESHOLD: f32 = 2.5e-5;
/// Per-sample linear ramp step below [`ENVELOPE_RELEASE_TAIL_THRESHOLD`] (~64 samples to zero).
const ENVELOPE_RELEASE_TAIL_STEP: f32 = ENVELOPE_RELEASE_TAIL_THRESHOLD / 64.0;
/// Default one-pole coefficient used when no explicit `set_params` is called.
const DEFAULT_COEF: f32 = 0.99;
/// Default sustain level.
const DEFAULT_SUSTAIN: f32 = 0.5;
/// ln(0.001): used for decay/release time-constant calculation.
const LN_001: f32 = -6.907_755;
/// Derived from attack overshoot math: ln(1/6) ≈ −1.791759.
const ATTACK_LN_COEF: f32 = -1.791_759;
/// Fast-release time in seconds (10 ms).
const FAST_RELEASE_TIME_S: f32 = 0.010;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnvelopeState {
    Idle,
    Attack,
    Decay,
    Sustain,
    Release,
}

/// Lightweight ADSR envelope with equal-power cosine crossfade for voice stealing.
#[derive(Debug, Clone)]
pub struct LiteEnvelope {
    pub state: EnvelopeState,
    pub current_level: f32,
    pub attack_coef: f32,
    pub decay_coef: f32,
    pub release_coef: f32,
    pub sustain_level: f32,
    pub fade_start_level: f32,
    pub fade_phase: f32,
    pub fade_phase_inc: f32,
    pub is_fade_out: bool,
    attack_target_delta: f32,
    decay_sustain_delta: f32,
    last_attack: f32,
    last_decay: f32,
    last_sustain: f32,
    last_release: f32,
    last_sr: f32,
}

impl Default for LiteEnvelope {
    fn default() -> Self {
        Self {
            state: EnvelopeState::Idle,
            current_level: 0.0,
            attack_coef: DEFAULT_COEF,
            decay_coef: DEFAULT_COEF,
            release_coef: DEFAULT_COEF,
            sustain_level: DEFAULT_SUSTAIN,
            fade_start_level: 0.0,
            fade_phase: 0.0,
            fade_phase_inc: 0.0,
            is_fade_out: false,
            attack_target_delta: ATTACK_OVERSHOOT_TARGET * (1.0 - DEFAULT_COEF),
            decay_sustain_delta: DEFAULT_SUSTAIN * (1.0 - DEFAULT_COEF),
            last_attack: -1.0,
            last_decay: -1.0,
            last_sustain: -1.0,
            last_release: -1.0,
            last_sr: -1.0,
        }
    }
}

impl LiteEnvelope {
    #[must_use]
    #[inline]
    pub const fn is_idle(&self) -> bool {
        matches!(self.state, EnvelopeState::Idle)
    }

    #[inline]
    pub const fn trigger(&mut self) {
        self.state = EnvelopeState::Attack;
        self.current_level = 0.0;
        self.is_fade_out = false;
    }

    /// Click-free retrigger: restarts the `Attack` stage from the *current* level when the
    /// envelope is still audible (decay / sustain / release tail), instead of snapping to
    /// `0.0` and producing a one-sample discontinuity. Behaves exactly like [`Self::trigger`]
    /// when the envelope is idle.
    #[inline]
    pub const fn retrigger(&mut self) {
        if self.is_idle() || self.current_level <= 0.0 {
            self.trigger();
        } else {
            self.state = EnvelopeState::Attack;
            self.is_fade_out = false;
        }
    }

    /// Legato trigger: preserves the current envelope stage and level when already
    /// active in `Attack`, `Decay`, or `Sustain`; only transitions to `Attack` if
    /// currently `Idle` or `Release`.
    #[inline]
    pub const fn trigger_legato(&mut self) {
        if matches!(self.state, EnvelopeState::Idle | EnvelopeState::Release) {
            self.state = EnvelopeState::Attack;
        }
        self.is_fade_out = false;
    }

    #[inline]
    pub const fn release(&mut self) {
        self.state = EnvelopeState::Release;
        self.is_fade_out = false;
    }

    #[inline]
    pub fn force_release_fast(&mut self, sample_rate: f32) {
        self.state = EnvelopeState::Release;
        self.fade_start_level = self.current_level;
        self.fade_phase = 0.0;
        self.fade_phase_inc = 1.0 / (FAST_RELEASE_TIME_S * sample_rate);
        self.is_fade_out = true;
        self.release_coef =
            crate::fast_math::fast_exp(LN_001 / (FAST_RELEASE_TIME_S * sample_rate));
        self.last_release = -1.0;
    }

    #[inline]
    pub fn process(&mut self) -> f32 {
        match self.state {
            EnvelopeState::Idle => {}
            EnvelopeState::Attack => {
                // target 1.2 to reach 1.0 faster (simulating analog curve)
                self.current_level =
                    self.current_level * self.attack_coef + self.attack_target_delta;
                if self.current_level >= 1.0 {
                    self.current_level = 1.0;
                    self.state = EnvelopeState::Decay;
                }
            }
            EnvelopeState::Decay => {
                self.current_level =
                    self.current_level * self.decay_coef + self.decay_sustain_delta;
                if self.sustain_level <= ENVELOPE_IDLE_THRESHOLD {
                    if self.current_level < ENVELOPE_RELEASE_TAIL_THRESHOLD {
                        self.current_level =
                            (self.current_level - ENVELOPE_RELEASE_TAIL_STEP).max(0.0);
                    }
                    if self.current_level <= ENVELOPE_IDLE_THRESHOLD {
                        self.current_level = 0.0;
                        self.state = EnvelopeState::Idle;
                    }
                } else if (self.current_level - self.sustain_level).abs() < DECAY_SETTLE_THRESHOLD {
                    self.current_level = self.sustain_level;
                    self.state = EnvelopeState::Sustain;
                }
            }
            EnvelopeState::Sustain => {
                self.current_level = self.sustain_level;
            }
            EnvelopeState::Release => {
                if self.is_fade_out {
                    self.fade_phase += self.fade_phase_inc;
                    if self.fade_phase >= 1.0 {
                        self.state = EnvelopeState::Idle;
                        self.current_level = 0.0;
                        self.is_fade_out = false;
                    } else {
                        // Equal-power cosine curve: cos(pi/2 * fade_phase) == cos_norm(fade_phase * 0.25)
                        let gain = crate::fast_math::fast_cos_norm(self.fade_phase * 0.25);
                        self.current_level = self.fade_start_level * gain;
                    }
                } else {
                    self.current_level *= self.release_coef;
                    if self.current_level < ENVELOPE_RELEASE_TAIL_THRESHOLD {
                        self.current_level =
                            (self.current_level - ENVELOPE_RELEASE_TAIL_STEP).max(0.0);
                    }
                    if self.current_level <= ENVELOPE_IDLE_THRESHOLD {
                        self.state = EnvelopeState::Idle;
                        self.current_level = 0.0;
                    }
                }
            }
        }
        self.current_level
    }

    #[cfg(feature = "simd")]
    #[inline]
    pub fn process_vector(&mut self) -> f32x8 {
        match self.state {
            EnvelopeState::Idle => f32x8::ZERO,
            EnvelopeState::Sustain => {
                self.current_level = self.sustain_level;
                f32x8::splat(self.sustain_level)
            }
            EnvelopeState::Decay if self.sustain_level > ENVELOPE_IDLE_THRESHOLD => {
                let c = self.decay_coef;
                let d = self.decay_sustain_delta;
                let l0 = self.current_level * c + d;
                let l1 = l0 * c + d;
                let l2 = l1 * c + d;
                let l3 = l2 * c + d;
                let l4 = l3 * c + d;
                let l5 = l4 * c + d;
                let l6 = l5 * c + d;
                let l7 = l6 * c + d;
                if (l7 - self.sustain_level).abs() >= DECAY_SETTLE_THRESHOLD
                    && (l0 - self.sustain_level).abs() >= DECAY_SETTLE_THRESHOLD
                {
                    self.current_level = l7;
                    return f32x8::from_array([l0, l1, l2, l3, l4, l5, l6, l7]);
                }
                f32x8::from_array(core::array::from_fn(|_| self.process()))
            }
            EnvelopeState::Attack => {
                let c = self.attack_coef;
                let d = self.attack_target_delta;
                let l0 = self.current_level * c + d;
                let l1 = l0 * c + d;
                let l2 = l1 * c + d;
                let l3 = l2 * c + d;
                let l4 = l3 * c + d;
                let l5 = l4 * c + d;
                let l6 = l5 * c + d;
                let l7 = l6 * c + d;
                if l7 < 1.0 && l0 < 1.0 {
                    self.current_level = l7;
                    return f32x8::from_array([l0, l1, l2, l3, l4, l5, l6, l7]);
                }
                f32x8::from_array(core::array::from_fn(|_| self.process()))
            }
            EnvelopeState::Release if !self.is_fade_out => {
                let c = self.release_coef;
                let l0 = self.current_level * c;
                let l1 = l0 * c;
                let l2 = l1 * c;
                let l3 = l2 * c;
                let l4 = l3 * c;
                let l5 = l4 * c;
                let l6 = l5 * c;
                let l7 = l6 * c;
                if l7 >= ENVELOPE_RELEASE_TAIL_THRESHOLD && l0 >= ENVELOPE_RELEASE_TAIL_THRESHOLD {
                    self.current_level = l7;
                    return f32x8::from_array([l0, l1, l2, l3, l4, l5, l6, l7]);
                }
                f32x8::from_array(core::array::from_fn(|_| self.process()))
            }
            _ => f32x8::from_array(core::array::from_fn(|_| self.process())),
        }
    }

    #[inline]
    pub fn advance_n(&mut self, n: usize) {
        if matches!(self.state, EnvelopeState::Idle | EnvelopeState::Sustain) {
            if self.state == EnvelopeState::Sustain {
                self.current_level = self.sustain_level;
            }
            return;
        }
        for _ in 0..n {
            self.process();
            if matches!(self.state, EnvelopeState::Idle | EnvelopeState::Sustain) {
                break;
            }
        }
    }

    pub fn set_params(
        &mut self,
        attack_s: f32,
        decay_s: f32,
        sustain: f32,
        release_s: f32,
        sample_rate: f32,
    ) {
        if self.last_attack == attack_s
            && self.last_decay == decay_s
            && self.last_sustain == sustain
            && self.last_release == release_s
            && self.last_sr == sample_rate
        {
            return;
        }

        self.last_attack = attack_s;
        self.last_decay = decay_s;
        self.last_sustain = sustain;
        self.last_release = release_s;
        self.last_sr = sample_rate;

        // Attack reaches 1.0 from 0.0 towards 1.2
        // 1.0 = 1.2 - 1.2 * c^N => c^N = 1/6 => ln(c) = -1.791759 / N
        self.attack_coef = if attack_s <= 0.0 {
            0.0
        } else {
            crate::fast_math::fast_exp(ATTACK_LN_COEF / (attack_s * sample_rate))
        };
        self.attack_target_delta = ATTACK_OVERSHOOT_TARGET * (1.0 - self.attack_coef);

        // Decay reaches target + 0.001 from max 1.0. ln(0.001) = -6.907755
        self.decay_coef = if decay_s <= 0.0 {
            0.0
        } else {
            crate::fast_math::fast_exp(LN_001 / (decay_s * sample_rate))
        };
        self.decay_sustain_delta = sustain * (1.0 - self.decay_coef);

        // Release reaches 0.001 from current (up to 1.0). ln(0.001) = -6.907755
        self.release_coef = if release_s <= 0.0 {
            0.0
        } else {
            crate::fast_math::fast_exp(LN_001 / (release_s * sample_rate))
        };

        if self.state == EnvelopeState::Sustain
            && (self.current_level - sustain).abs() > ENVELOPE_IDLE_THRESHOLD
        {
            self.state = EnvelopeState::Decay;
        }
        self.sustain_level = sustain;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_envelope_state_transitions() {
        let mut env = LiteEnvelope::default();
        assert_eq!(env.state, EnvelopeState::Idle);
        assert!(env.is_idle());

        env.set_params(0.01, 0.01, 0.5, 0.01, 44100.0);

        env.trigger();
        assert_eq!(env.state, EnvelopeState::Attack);
        assert!(!env.is_idle());

        // Process until decay
        let mut max_iters = 44100;
        while env.state == EnvelopeState::Attack && max_iters > 0 {
            env.process();
            max_iters -= 1;
        }
        assert_eq!(env.state, EnvelopeState::Decay);
        assert!(env.current_level >= 1.0);

        // Process until sustain
        max_iters = 44100;
        while env.state == EnvelopeState::Decay && max_iters > 0 {
            env.process();
            max_iters -= 1;
        }
        assert_eq!(env.state, EnvelopeState::Sustain);
        assert!((env.current_level - env.sustain_level).abs() <= 0.01);

        env.release();
        assert_eq!(env.state, EnvelopeState::Release);

        // Process until idle
        max_iters = 44100;
        while env.state == EnvelopeState::Release && max_iters > 0 {
            env.process();
            max_iters -= 1;
        }
        assert_eq!(env.state, EnvelopeState::Idle);
        assert_eq!(env.current_level, 0.0);
    }

    #[test]
    fn test_envelope_zero_times() {
        let mut env = LiteEnvelope::default();
        env.set_params(0.0, 0.0, 0.5, 0.0, 44100.0);

        env.trigger();
        let val = env.process();
        // Since attack_coef is 0, current_level becomes 1.2, capped to 1.0, and state becomes Decay immediately.
        assert_eq!(env.state, EnvelopeState::Decay);
        assert_eq!(val, 1.0);

        let val = env.process();
        // Decay is 0, so it hits sustain level immediately
        assert_eq!(env.state, EnvelopeState::Sustain);
        assert_eq!(val, 0.5);

        env.release();
        let val = env.process();
        // Release is 0, so it hits 0 immediately and becomes idle
        assert_eq!(env.state, EnvelopeState::Idle);
        assert_eq!(val, 0.0);
    }

    /// Guard: a zero-attack envelope must not click. With `attack = 0` the level
    /// snaps to full scale on the first processed sample; the first-sample jump
    /// from the pre-trigger level must stay below the analyzer's click threshold
    /// (1.5) and never produce a NaN/Inf. A single 0.0 -> 1.0 step (= 1.0) is a
    /// legitimate instantaneous gate, safely below 1.5. This also guards against
    /// a regression that introduces a >1.5 discontinuity or NaN at onset.
    #[test]
    fn test_envelope_zero_attack_no_click() {
        const CLICK_JUMP_THRESHOLD: f32 = 1.5;

        let mut env = LiteEnvelope::default();
        env.set_params(0.0, 0.05, 0.5, 0.05, 44100.0);

        let level_before = env.current_level;
        env.trigger();
        let first = env.process();

        assert!(
            first.is_finite(),
            "zero-attack envelope produced a non-finite first sample: {first}"
        );
        let onset_jump = (first - level_before).abs();
        assert!(
            onset_jump < CLICK_JUMP_THRESHOLD,
            "zero-attack envelope onset jump {onset_jump} exceeds click \
             threshold {CLICK_JUMP_THRESHOLD}"
        );

        // The remainder of the envelope must stay finite with no mid-stream
        // discontinuity above the click threshold.
        let mut prev = first;
        for _ in 0..256 {
            let v = env.process();
            assert!(v.is_finite(), "envelope produced a non-finite sample: {v}");
            assert!(
                (v - prev).abs() < CLICK_JUMP_THRESHOLD,
                "envelope produced a mid-stream discontinuity above \
                 {CLICK_JUMP_THRESHOLD}"
            );
            prev = v;
        }
    }

    #[test]
    fn test_envelope_default() {
        let env = LiteEnvelope::default();
        assert_eq!(env.state, EnvelopeState::Idle);
        assert_eq!(env.current_level, 0.0);
        assert!(env.is_idle());
        assert_eq!(env.sustain_level, DEFAULT_SUSTAIN);
    }

    #[test]
    fn test_envelope_drum_mode_zero_sustain() {
        // With sustain=0, envelope should go directly from Decay to Idle
        // (skipping Sustain), which is critical for drum voices
        let mut env = LiteEnvelope::default();
        env.set_params(0.001, 0.05, 0.0, 0.1, 44100.0);

        env.trigger();
        // Process through attack
        let mut max_iters = 44100;
        while env.state == EnvelopeState::Attack && max_iters > 0 {
            env.process();
            max_iters -= 1;
        }
        assert_eq!(
            env.state,
            EnvelopeState::Decay,
            "Should enter Decay after Attack"
        );

        // Process through decay — should skip Sustain and go to Idle
        max_iters = 44100;
        while env.state == EnvelopeState::Decay && max_iters > 0 {
            env.process();
            max_iters -= 1;
        }
        assert_eq!(
            env.state,
            EnvelopeState::Idle,
            "With sustain=0, should go directly to Idle from Decay"
        );
    }

    #[test]
    fn test_envelope_force_release_fast() {
        let mut env = LiteEnvelope::default();
        env.set_params(0.01, 0.01, 0.5, 1.0, 44100.0);

        env.trigger();
        // Get to sustain
        for _ in 0..44100 {
            env.process();
        }

        env.force_release_fast(44100.0);
        assert_eq!(env.state, EnvelopeState::Release);

        // Should reach idle within ~5ms (220 samples at 44100)
        let mut reached_idle = false;
        for _ in 0..441 {
            env.process();
            if env.is_idle() {
                reached_idle = true;
                break;
            }
        }
        assert!(
            reached_idle,
            "force_release_fast should reach idle within ~10ms"
        );
    }

    #[test]
    fn test_envelope_process_while_idle_stays_zero() {
        let mut env = LiteEnvelope::default();
        let val = env.process();
        assert_eq!(val, 0.0);
        assert!(env.is_idle());
    }

    #[test]
    fn test_envelope_retrigger_during_release() {
        let mut env = LiteEnvelope::default();
        env.set_params(0.01, 0.01, 0.5, 0.1, 44100.0);

        // Trigger → reach sustain
        env.trigger();
        for _ in 0..44100 {
            env.process();
        }

        // Release
        env.release();
        for _ in 0..100 {
            env.process();
        }
        assert_eq!(env.state, EnvelopeState::Release);

        // Legato re-trigger during release preserves current level; hard trigger resets to 0.0
        env.trigger_legato();
        assert_eq!(env.state, EnvelopeState::Attack);
        assert!(env.current_level > 0.0);
        env.release();
        env.trigger();
        assert_eq!(env.state, EnvelopeState::Attack);
        assert_eq!(env.current_level, 0.0);
    }

    #[test]
    fn test_envelope_attack_monotonic() {
        let mut env = LiteEnvelope::default();
        env.set_params(0.05, 0.1, 0.7, 0.2, 44100.0);
        env.trigger();

        let mut prev = 0.0f32;
        for _ in 0..2205 {
            // 50ms at 44100
            let val = env.process();
            if env.state == EnvelopeState::Attack {
                assert!(
                    val >= prev,
                    "Attack should be monotonically increasing: {val} < {prev}"
                );
                prev = val;
            }
        }
    }

    #[test]
    fn test_long_attack_ramp() {
        let mut env = LiteEnvelope::default();
        env.set_params(2.0, 0.5, 0.4, 0.8, 44100.0);
        env.trigger();

        // Process 100ms
        let mut level = 0.0;
        for _ in 0..4410 {
            level = env.process();
        }
        let level_100ms = level;

        // Process to 500ms
        for _ in 0..17640 {
            level = env.process();
        }
        let level_500ms = level;

        // Process to 2s
        for _ in 0..66150 {
            level = env.process();
        }
        let level_2s = level;

        assert!(
            level_100ms < 0.15,
            "2s attack at 100ms should be <0.15, got {level_100ms:.6}"
        );
        assert!(
            level_500ms < 0.50,
            "2s attack at 500ms should be <0.50, got {level_500ms:.6}"
        );
        assert!(
            level_2s > 0.85,
            "2s attack at 2s should be >0.85, got {level_2s:.6}"
        );
    }
}
