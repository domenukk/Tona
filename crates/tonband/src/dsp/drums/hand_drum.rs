//! Hand-drum physical-model synthesizer (`#conga` and `#bongo`) for `DrumMachine`.
//!
//! Models open, slap, and palm strokes on a tensioned calfskin head over a tuned
//! stave shell (`220-480 Hz` fundamental, zero tom-style pitch sweep, and a crisp
//! `850-2400 Hz` skin-slap transient).

use super::{clamp_sample_rate, one_pole_lp_coeff};
use crate::{
    data_model::Waveform,
    dsp::{envelope::LiteEnvelope, noise::LiteNoise, oscillator::LiteOscillator},
};

const CONGA_BASE_FREQ: f32 = 235.0;
const CONGA_FREQ_RANGE: f32 = 155.0;
const CONGA_MIN_DECAY: f32 = 0.055;
const CONGA_DECAY_RANGE: f32 = 0.235;

const BONGO_BASE_FREQ: f32 = 310.0;
const BONGO_FREQ_RANGE: f32 = 165.0;
const BONGO_MIN_DECAY: f32 = 0.040;
const BONGO_DECAY_RANGE: f32 = 0.165;

const HAND_DRUM_AMP_ATTACK_SEC: f32 = 0.001;
const HAND_DRUM_SLAP_ATTACK_SEC: f32 = 0.000_8;
const HAND_DRUM_SLAP_DECAY: f32 = 0.014;
/// Single-pole frequency for the cascaded 2-pole calfskin slap low-pass filter, keeping a crisp
/// `2.55 kHz` `-3 dB` palm-slap knee while rolling off `> 6 kHz` white-noise spikes at `-12 dB/oct`.
const HAND_DRUM_SLAP_LP_HZ: f32 = 3_950.0;
const HAND_DRUM_SLAP_HP_HZ: f32 = 820.0;
const HAND_DRUM_MIN_FREQ_HZ: f32 = 210.0;
const HAND_DRUM_MAX_FREQ_HZ: f32 = 560.0;
const HAND_DRUM_MAX_PITCH: f32 = 1.5;
const HAND_DRUM_CAVITY_MODE_RATIO: f32 = 1.58;
const HAND_DRUM_RIM_MODE_RATIO: f32 = 2.14;
const HAND_DRUM_RIM_INIT_PHASE: f32 = 0.10;
const HAND_DRUM_FUND_GAIN: f32 = 0.82;
const HAND_DRUM_CAVITY_BASE_GAIN: f32 = 0.22;
const HAND_DRUM_CAVITY_TONE_GAIN: f32 = 0.28;
const HAND_DRUM_CAVITY_AMP_WEIGHT: f32 = 0.35;
const HAND_DRUM_CAVITY_SLAP_WEIGHT: f32 = 0.65;
const HAND_DRUM_RIM_BASE_GAIN: f32 = 0.14;
const HAND_DRUM_RIM_SNAP_GAIN: f32 = 0.22;
const HAND_DRUM_SLAP_BASE_GAIN: f32 = 0.42;
const HAND_DRUM_SLAP_SNAP_GAIN: f32 = 0.58;
/// `C^∞` algebraic skin-saturation drive matching the linear warmth of `1.5 * 1.16` without any
/// hard `|x| = 1` second-derivative clamp corner on accented slaps.
const HAND_DRUM_SAT_DRIVE: f32 = 1.72;
const HAND_DRUM_OUTPUT_GAIN: f32 = 0.74;

/// Tuned hand-drum voice (`Conga` or `Bongo`).
#[derive(Debug, Clone)]
pub struct HandDrumSynth {
    pub sample_rate: f32,
    pub sample_rate_inv: f32,
    pub is_bongo: bool,
    pub osc: LiteOscillator,
    pub mode_osc: LiteOscillator,
    pub rim_osc: LiteOscillator,
    pub noise: LiteNoise,
    pub amp_env: LiteEnvelope,
    pub slap_env: LiteEnvelope,
    last_decay_rate: f32,
    slap_lp_state: f32,
    slap_lp2_state: f32,
    slap_hp_state: f32,
    slap_lp_coeff: f32,
    slap_hp_coeff: f32,
}

impl HandDrumSynth {
    #[inline]
    #[must_use]
    pub fn new(sample_rate: f32, is_bongo: bool) -> Self {
        let sample_rate = clamp_sample_rate(sample_rate);
        let mut rim_osc = LiteOscillator::default();
        rim_osc.phase = HAND_DRUM_RIM_INIT_PHASE;
        Self {
            sample_rate,
            sample_rate_inv: 1.0 / sample_rate,
            is_bongo,
            osc: LiteOscillator::default(),
            mode_osc: LiteOscillator::default(),
            rim_osc,
            noise: LiteNoise::default(),
            amp_env: LiteEnvelope::default(),
            slap_env: LiteEnvelope::default(),
            last_decay_rate: -1.0,
            slap_lp_state: 0.0,
            slap_lp2_state: 0.0,
            slap_hp_state: 0.0,
            slap_lp_coeff: one_pole_lp_coeff(HAND_DRUM_SLAP_LP_HZ, sample_rate),
            slap_hp_coeff: one_pole_lp_coeff(HAND_DRUM_SLAP_HP_HZ, sample_rate),
        }
    }

    #[inline]
    pub fn trigger(&mut self) {
        if self.amp_env.is_idle() {
            self.osc.phase = 0.0;
            self.mode_osc.phase = 0.0;
            self.rim_osc.phase = HAND_DRUM_RIM_INIT_PHASE;
            self.slap_lp_state = 0.0;
            self.slap_lp2_state = 0.0;
            self.slap_hp_state = 0.0;
        }
        self.amp_env.trigger();
        self.slap_env.trigger();
        self.slap_env.set_params(
            HAND_DRUM_SLAP_ATTACK_SEC,
            HAND_DRUM_SLAP_DECAY,
            0.0,
            HAND_DRUM_SLAP_DECAY,
            self.sample_rate,
        );
    }

    #[inline]
    pub fn process_with_tone(
        &mut self,
        pitch: f32,
        decay: f32,
        master: f32,
        fine: f32,
        snap: f32,
        tone: f32,
    ) -> f32 {
        let pitch_clamped = pitch.clamp(0.0, HAND_DRUM_MAX_PITCH);
        let (base_freq, min_decay, decay_range) = if self.is_bongo {
            (
                BONGO_BASE_FREQ + pitch_clamped * BONGO_FREQ_RANGE,
                BONGO_MIN_DECAY,
                BONGO_DECAY_RANGE,
            )
        } else {
            (
                CONGA_BASE_FREQ + pitch_clamped * CONGA_FREQ_RANGE,
                CONGA_MIN_DECAY,
                CONGA_DECAY_RANGE,
            )
        };
        let final_freq =
            (base_freq * master * fine).clamp(HAND_DRUM_MIN_FREQ_HZ, HAND_DRUM_MAX_FREQ_HZ);
        let decay_rate = min_decay + decay.clamp(0.0, 1.0) * decay_range;

        if (decay_rate - self.last_decay_rate).abs() > f32::EPSILON {
            self.amp_env.set_params(
                HAND_DRUM_AMP_ATTACK_SEC,
                decay_rate,
                0.0,
                decay_rate,
                self.sample_rate,
            );
            self.last_decay_rate = decay_rate;
        }

        let amp = self.amp_env.process();
        let slap = self.slap_env.process();
        let tone_clamped = tone.clamp(0.0, 1.0);
        let snap_clamped = snap.clamp(0.0, 1.0);

        // Stationary membrane fundamental (no pitch sweep) + phase-continuous 1.58x/2.14x modes
        let inc = final_freq * self.sample_rate_inv;
        let head_fundamental = self.osc.process_sample(inc, Waveform::Sine);
        let cavity_mode = self
            .mode_osc
            .process_sample(inc * HAND_DRUM_CAVITY_MODE_RATIO, Waveform::Sine)
            * (HAND_DRUM_CAVITY_BASE_GAIN + HAND_DRUM_CAVITY_TONE_GAIN * tone_clamped)
            * (HAND_DRUM_CAVITY_AMP_WEIGHT * amp + HAND_DRUM_CAVITY_SLAP_WEIGHT * slap);
        let rim_overtone = self
            .rim_osc
            .process_sample(inc * HAND_DRUM_RIM_MODE_RATIO, Waveform::Sine)
            * (HAND_DRUM_RIM_BASE_GAIN + HAND_DRUM_RIM_SNAP_GAIN * snap_clamped)
            * slap;

        // Smooth 2-pole band-passed (820-2550 Hz) calfskin palm/fingertip slap burst
        let raw_noise = self.noise.process_sample();
        self.slap_lp_state += self.slap_lp_coeff * (raw_noise - self.slap_lp_state);
        self.slap_lp2_state += self.slap_lp_coeff * (self.slap_lp_state - self.slap_lp2_state);
        self.slap_hp_state += self.slap_hp_coeff * (self.slap_lp2_state - self.slap_hp_state);
        let skin_slap = (self.slap_lp2_state - self.slap_hp_state)
            * slap
            * (HAND_DRUM_SLAP_BASE_GAIN + HAND_DRUM_SLAP_SNAP_GAIN * snap_clamped);

        let raw = head_fundamental * HAND_DRUM_FUND_GAIN + cavity_mode + rim_overtone + skin_slap;
        let driven = raw * HAND_DRUM_SAT_DRIVE;
        let sat = driven / libm::sqrtf(1.0 + driven * driven);
        sat * amp * HAND_DRUM_OUTPUT_GAIN
    }
}
