//! Circular-membrane modal + dual-shell + dual-stage SR-invariant wire-rattle snare (`SnareSynth`).
//!
//! Combines the `(0,1)` batter fundamental, lower `0.72x` resonant shell air mode, true circular-
//! membrane Bessel `(1,1) = 1.5933 * f0` and `(2,1) = 2.1355 * f0` inharmonic overtones, crisp
//! woody stick/rim crack, and sample-rate-invariant dual-stage snare strainer wire rattle.

use super::{
    NOISE_PSD_REF_SAMPLE_RATE, clamp_sample_rate, one_pole_lp_coeff, soft_clip_cubic,
    white_noise_psd_scale,
};
use crate::{
    data_model::Waveform,
    dsp::{envelope::LiteEnvelope, noise::LiteNoise, oscillator::LiteOscillator},
};

const SNARE_BASE_FREQ: f32 = 105.0;
const SNARE_FREQ_RANGE: f32 = 175.0;
const SNARE_DECAY_KNEE: f32 = 0.24;
const SNARE_TONE_MIN_DECAY: f32 = 0.020;
const SNARE_TONE_SHORT_SLOPE: f32 = 1.38;
const SNARE_TONE_KNEE_DECAY: f32 = SNARE_TONE_MIN_DECAY + SNARE_TONE_SHORT_SLOPE * SNARE_DECAY_KNEE;
const SNARE_TONE_LONG_SLOPE: f32 = 0.12;
const SNARE_NOISE_MIN_DECAY: f32 = 0.022;
const SNARE_NOISE_SHORT_SLOPE: f32 = 1.88;
const SNARE_NOISE_KNEE_DECAY: f32 =
    SNARE_NOISE_MIN_DECAY + SNARE_NOISE_SHORT_SLOPE * SNARE_DECAY_KNEE;
const SNARE_NOISE_LONG_SLOPE: f32 = 0.18;
const SNARE_PITCH_ATTACK_SEC: f32 = 0.001;
const SNARE_PITCH_DECAY_SEC: f32 = 0.032;
const SNARE_PITCH_DROP_DEPTH: f32 = 1.45;
const SNARE_TONE_MIX: f32 = 0.74;
const SNARE_BODY_FREQ_RATIO: f32 = 0.72;
const SNARE_BODY_MIX: f32 = 0.44;
/// Exact Bessel zero ratios $j_{1,1}/j_{0,1}$ and $j_{2,1}/j_{0,1}$ of a circular drum membrane.
const SNARE_MODE_11_RATIO: f32 = 1.593_34;
const SNARE_MODE_21_RATIO: f32 = 2.135_55;
const SNARE_MODE_11_MIX: f32 = 0.24;
const SNARE_MODE_21_MIX: f32 = 0.14;
const SNARE_RIM_CRACK_MIX: f32 = 0.30;
const SNARE_WIRE_SLAP_BOOST: f32 = 0.42;
const SNARE_NOISE_MIX: f32 = 0.90;
const SNARE_OUTPUT_GAIN: f32 = 0.72;
/// Base snare wire noise low-pass cutoff (Hz) at `snap = 0.0, tone = 0.5`.
const SNARE_NOISE_LP_CUTOFF: f32 = 5_800.0;
/// Additional wire-noise low-pass sizzle span (Hz) opened by `snap` (`0.0..=1.0`).
const SNARE_NOISE_LP_SNAP_SPAN_HZ: f32 = 5_600.0;
/// Additional wire-noise low-pass air span (Hz) opened when `tone > 0.5`.
const SNARE_NOISE_LP_TONE_SPAN_HZ: f32 = 3_600.0;
const SNARE_NOISE_NYQUIST_FRAC: f32 = 0.44;
const SNARE_LP_UPDATE_TOL_HZ: f32 = 2.0;
const NEUTRAL_TONE: f32 = 0.5;
/// Snare wire noise high-pass cutoff (Hz) keeping 130–240 Hz shell body clean and phase-coherent.
const SNARE_NOISE_HP_CUTOFF: f32 = 680.0;
/// Rim/stick transient high-pass cutoff (Hz) for crisp 2.2–5.5 kHz attack crack.
const SNARE_CRACK_HP_CUTOFF: f32 = 2_150.0;

#[derive(Debug, Clone)]
pub struct SnareSynth {
    pub sample_rate: f32,
    pub sample_rate_inv: f32,
    pub tone_osc: LiteOscillator,
    pub body_osc: LiteOscillator,
    pub mode11_osc: LiteOscillator,
    pub mode21_osc: LiteOscillator,
    pub amp_env: LiteEnvelope,
    pub noise_env: LiteEnvelope,
    pub pitch_env: LiteEnvelope,
    pub noise: LiteNoise,
    last_decay_param: f32,
    last_noise_lp_hz: f32,
    noise_lp_state: f32,
    noise_lp2_state: f32,
    noise_hp_state: f32,
    crack_hp_state: f32,
    noise_lp_a: f32,
    noise_hp_a: f32,
    crack_hp_a: f32,
    noise_sr_scale: f32,
}

impl SnareSynth {
    #[inline]
    #[must_use]
    pub fn new(sample_rate: f32) -> Self {
        let sample_rate = clamp_sample_rate(sample_rate);
        Self {
            sample_rate,
            sample_rate_inv: 1.0 / sample_rate,
            tone_osc: LiteOscillator::default(),
            body_osc: LiteOscillator::default(),
            mode11_osc: LiteOscillator::default(),
            mode21_osc: LiteOscillator::default(),
            amp_env: LiteEnvelope::default(),
            noise_env: LiteEnvelope::default(),
            pitch_env: LiteEnvelope::default(),
            noise: LiteNoise::default(),
            last_decay_param: -1.0,
            last_noise_lp_hz: SNARE_NOISE_LP_CUTOFF,
            noise_lp_state: 0.0,
            noise_lp2_state: 0.0,
            noise_hp_state: 0.0,
            crack_hp_state: 0.0,
            noise_lp_a: one_pole_lp_coeff(SNARE_NOISE_LP_CUTOFF, sample_rate),
            noise_hp_a: one_pole_lp_coeff(SNARE_NOISE_HP_CUTOFF, sample_rate),
            crack_hp_a: one_pole_lp_coeff(SNARE_CRACK_HP_CUTOFF, sample_rate),
            noise_sr_scale: white_noise_psd_scale(sample_rate),
        }
    }

    #[inline]
    pub fn trigger(&mut self) {
        if self.amp_env.is_idle() {
            self.tone_osc.phase = 0.0;
            self.body_osc.phase = 0.0;
            self.mode11_osc.phase = 0.12;
            self.mode21_osc.phase = 0.27;
        }
        self.amp_env.trigger();
        self.noise_env.trigger();
        self.pitch_env.trigger();
        self.pitch_env.set_params(
            SNARE_PITCH_ATTACK_SEC,
            SNARE_PITCH_DECAY_SEC,
            0.0,
            SNARE_PITCH_DECAY_SEC,
            self.sample_rate,
        );
    }

    #[inline]
    /// `snap` (`0.0..1.0`) controls dual-stage wire rattle level, stick crack, and top sizzle.
    /// `tone` (`0.0..1.0`) controls shell/membrane modal ring and upper presence.
    pub fn process(
        &mut self,
        pitch: f32,
        decay: f32,
        master: f32,
        fine: f32,
        snap: f32,
        tone_param: f32,
    ) -> f32 {
        let base_freq = SNARE_BASE_FREQ + pitch * SNARE_FREQ_RANGE;
        let final_freq = base_freq * master * fine;
        let d = decay.clamp(0.0, 1.0);
        let snap_clamped = snap.clamp(0.0, 1.0);
        let tone_clamped = tone_param.clamp(0.0, 1.0);

        if (d - self.last_decay_param).abs() > f32::EPSILON {
            let (tone_decay, noise_decay) = if d <= SNARE_DECAY_KNEE {
                (
                    SNARE_TONE_MIN_DECAY + SNARE_TONE_SHORT_SLOPE * d,
                    SNARE_NOISE_MIN_DECAY + SNARE_NOISE_SHORT_SLOPE * d,
                )
            } else {
                let over = d - SNARE_DECAY_KNEE;
                (
                    SNARE_TONE_KNEE_DECAY + SNARE_TONE_LONG_SLOPE * over,
                    SNARE_NOISE_KNEE_DECAY + SNARE_NOISE_LONG_SLOPE * over,
                )
            };
            self.amp_env
                .set_params(0.001, tone_decay, 0.0, tone_decay, self.sample_rate);
            self.noise_env
                .set_params(0.001, noise_decay, 0.0, noise_decay, self.sample_rate);
            self.last_decay_param = d;
        }

        let target_lp_hz = (SNARE_NOISE_LP_CUTOFF
            + SNARE_NOISE_LP_SNAP_SPAN_HZ * snap_clamped
            + SNARE_NOISE_LP_TONE_SPAN_HZ * (tone_clamped - NEUTRAL_TONE).max(0.0))
        .min((self.sample_rate * SNARE_NOISE_NYQUIST_FRAC).max(SNARE_NOISE_HP_CUTOFF));
        if (target_lp_hz - self.last_noise_lp_hz).abs() > SNARE_LP_UPDATE_TOL_HZ {
            self.noise_lp_a = one_pole_lp_coeff(target_lp_hz, self.sample_rate);
            self.last_noise_lp_hz = target_lp_hz;
        }

        let tone_amp = self.amp_env.process();
        let noise_amp = self.noise_env.process();
        let pitch_mod = self.pitch_env.process();
        let attack_snap = pitch_mod * pitch_mod;

        // Batter head tension sweep settles cleanly onto true modal ratios for natural ring.
        let mod_freq = final_freq * (1.0 + attack_snap * SNARE_PITCH_DROP_DEPTH);
        let overtone_freq = final_freq * (1.0 + attack_snap * 0.45);
        let max_modal_inc = SNARE_NOISE_NYQUIST_FRAC;
        let f0_inc = (mod_freq * self.sample_rate_inv).min(max_modal_inc);
        let body_inc = (mod_freq * SNARE_BODY_FREQ_RATIO * self.sample_rate_inv).min(max_modal_inc);
        let m11_inc =
            (overtone_freq * SNARE_MODE_11_RATIO * self.sample_rate_inv).min(max_modal_inc);
        let m21_inc =
            (overtone_freq * SNARE_MODE_21_RATIO * self.sample_rate_inv).min(max_modal_inc);

        let tone_val = self.tone_osc.process_sample(f0_inc, Waveform::Sine);
        let body_val = self.body_osc.process_sample(body_inc, Waveform::Triangle);
        let mode11_val = self.mode11_osc.process_sample(m11_inc, Waveform::Sine);
        let mode21_val = self.mode21_osc.process_sample(m21_inc, Waveform::Sine);
        let wood_knock =
            crate::fast_math::fast_sin_norm(self.tone_osc.phase * 2.0 + 0.15) * attack_snap * 0.28;

        // Sample-rate-invariant PSD scaling keeps wire brightness identical at 44.1 / 48 / 96 kHz.
        let raw_n = self.noise.process_sample();
        let scaled_n = if self.sample_rate <= NOISE_PSD_REF_SAMPLE_RATE {
            raw_n
        } else {
            raw_n * self.noise_sr_scale
        };
        self.noise_lp_state += self.noise_lp_a * (scaled_n - self.noise_lp_state);
        self.noise_lp2_state += self.noise_lp_a * (self.noise_lp_state - self.noise_lp2_state);
        self.noise_hp_state += self.noise_hp_a * (self.noise_lp2_state - self.noise_hp_state);
        let wire_noise = self.noise_lp2_state - self.noise_hp_state;

        // Fast 2.2-5.5 kHz stick/rim impact crack on initial strike (~6 ms).
        self.crack_hp_state += self.crack_hp_a * (self.noise_lp_state - self.crack_hp_state);
        let rim_crack = (self.noise_lp_state - self.crack_hp_state)
            * attack_snap
            * pitch_mod
            * SNARE_RIM_CRACK_MIX
            * snap_clamped;

        // Upper Bessel membrane modes emphasize lively studio ring and brighten with `tone`.
        let tone_scale = 0.70 + 0.90 * tone_clamped;
        let ring_scale = 0.55 + 0.95 * tone_clamped;
        let modal_ring = (mode11_val * SNARE_MODE_11_MIX + mode21_val * SNARE_MODE_21_MIX)
            * ring_scale
            * libm::sqrtf(tone_amp.max(0.0));
        let shell_mix = (tone_val * SNARE_TONE_MIX * tone_scale
            + body_val * SNARE_BODY_MIX * tone_scale
            + wood_knock)
            * tone_amp
            + modal_ring * tone_amp;

        // Dual-stage snare strainer: immediate bottom-head wire slap + sympathetic decaying rattle.
        let dual_wire_env = noise_amp * (1.0 + SNARE_WIRE_SLAP_BOOST * attack_snap * snap_clamped);
        let noise_scale = if snap_clamped <= 1.0e-4 {
            0.0
        } else {
            0.46 + 0.86 * snap_clamped
        };
        let wire_mix = wire_noise * dual_wire_env * SNARE_NOISE_MIX * noise_scale + rim_crack;

        soft_clip_cubic(shell_mix * 1.14 + wire_mix) * SNARE_OUTPUT_GAIN
    }
}
