//! Synthesized kick (`KickSynth`), tom (`TomSynth`), and handclap (`ClapSynth`) drum voices.

use super::{
    CLAP_TONE_TILT_HZ, apply_drum_tone_tilt, clamp_sample_rate, one_pole_lp_coeff, soft_clip_cubic,
};
use crate::{
    data_model::Waveform,
    dsp::{
        biquad::{BiquadCoeffs, Df2tBiquadState},
        envelope::LiteEnvelope,
        noise::LiteNoise,
        oscillator::LiteOscillator,
    },
    fast_math::FastMathExt,
};

// --- Kick constants ---
const KICK_BASE_FREQ: f32 = 36.0;
const KICK_FREQ_RANGE: f32 = 38.0;
const KICK_MIN_DECAY: f32 = 0.18;
const KICK_DECAY_RANGE: f32 = 0.82;
const KICK_PITCH_ENV_ATTACK: f32 = 0.001;
const KICK_PITCH_ENV_DECAY: f32 = 0.085;
const KICK_CLICK_ENV_ATTACK: f32 = 0.0008;
const KICK_CLICK_ENV_DECAY: f32 = 0.018;
const KICK_PITCH_MOD_DEPTH: f32 = 7.5;
const KICK_PUNCH_SWEEP_BASE: f32 = 0.65;
const KICK_PUNCH_SWEEP_BOOST: f32 = 5.5;
const KICK_BODY_DRIVE_BASE: f32 = 1.20;
const KICK_BODY_DRIVE_SNAP: f32 = 0.16;
const KICK_SAT_HEADROOM_SCALE: f32 = 0.86;
const KICK_CLICK_BASE_AMP: f32 = 0.18;
const KICK_CLICK_SNAP_AMP: f32 = 0.56;
const KICK_BEATER_DECAY_S: f32 = 0.003_0;
const KICK_BEATER_FREQ_HZ: f32 = 2_950.0;
const KICK_BEATER_BASE_AMP: f32 = 0.065;
const KICK_BEATER_SNAP_AMP: f32 = 0.22;
const KICK_KNOCK_HARMONIC_MULT: f32 = 4.0;
const KICK_KNOCK_PHASE_OFFSET: f32 = 0.12;
const KICK_KNOCK_SNAP_AMP: f32 = 0.30;
const KICK_OUTPUT_GAIN: f32 = 0.96;
/// Click-transient noise low-pass cutoff (Hz) keeping the 2.2-3.8 kHz beater click punchy yet click-free.
const KICK_CLICK_LP_CUTOFF: f32 = 3_400.0;
/// Sub-infrasonic DC-blocking high-pass cutoff (Hz) preserving >= 40 Hz sub weight.
const KICK_DC_HP_CUTOFF_HZ: f32 = 18.0;
const KICK_AMP_RISE_TAU_S: f32 = 0.000_55;
const KICK_PITCH_RISE_TAU_S: f32 = 0.000_45;
const KICK_CLICK_RISE_TAU_S: f32 = 0.000_38;
const KICK_DECAY_LN_001: f32 = -6.907_755;
/// Convex club-body hold blend (`1 - (1 - x)^3`) sustaining the `25..100 ms` sub fundamental
/// with authentic 909 chest weight without extending total tail duration or raising peak clip level.
const KICK_BODY_HOLD_BLEND: f32 = 0.85;
const KICK_CUBIC_HOLD_THREE: f32 = 3.0;
const HANN_HALF: f32 = 0.5;
const HANN_NORM_HALF_CYCLE: f32 = 0.5;
const KICK_SOFT_CLIP_SLOPE: f32 = 1.35;
const KICK_SOFT_CLIP_MAX: f32 = 64.0;

#[inline]
#[must_use]
fn kick_soft_clip(x: f32) -> f32 {
    if !x.is_finite() {
        return ZERO_GAIN;
    }
    let u = (x * KICK_SOFT_CLIP_SLOPE).clamp(-KICK_SOFT_CLIP_MAX, KICK_SOFT_CLIP_MAX);
    u / libm::sqrtf(UNITY_GAIN + u * u)
}

// --- Tom constants ---
const TOM_BASE_FREQ: f32 = 68.0;
const TOM_FREQ_RANGE: f32 = 175.0;
const TOM_MIN_DECAY: f32 = 0.095;
const TOM_DECAY_RANGE: f32 = 0.72;
const TOM_AMP_ATTACK_SEC: f32 = 0.001;
const TOM_PITCH_ENV_ATTACK: f32 = 0.001;
const TOM_PITCH_ENV_DECAY: f32 = 0.032;
const TOM_PITCH_MOD_DEPTH: f32 = 0.26;
/// Single-pole frequency (`1850 / sqrt(2^(1/2) - 1)`) giving a 2-pole `-3 dB` knee at `1.85 kHz`
/// while rolling off `> 6 kHz` white-noise slap spikes at `-12 dB/oct`.
const TOM_SLAP_LP_HZ: f32 = 2_875.0;
const TOM_SLAP_HP_HZ: f32 = 180.0;
const TOM_DEFAULT_SNAP: f32 = 0.35;
const TOM_DEFAULT_TONE: f32 = 0.5;
const TOM_SHELL_MODE_RATIO: f32 = 1.52;
const TOM_KNOCK_MODE_RATIO: f32 = 2.85;
const TOM_KNOCK_INIT_PHASE: f32 = 0.08;
const TOM_CAVITY_H2_PHASE_OFFSET: f32 = 0.12;
const TOM_SAT_DRIVE: f32 = 1.18;
const TOM_OUTPUT_GAIN: f32 = 0.72;

// --- Clap constants ---
const CLAP_MIN_PITCH: f32 = 0.1;
const CLAP_ENV_ATTACK_SEC: f32 = 0.001;
const CLAP_FILTER_BASE_FREQ: f32 = 1_350.0;
const CLAP_FILTER_MIN_HZ: f32 = 750.0;
const CLAP_FILTER_MAX_HZ: f32 = 2_800.0;
const CLAP_FILTER_Q: f32 = 0.62;
const CLAP_FILTER_UPDATE_TOL_HZ: f32 = 0.01;
const CLAP_LP_CUTOFF_HZ: f32 = 11_200.0;
const CLAP_OUTPUT_GAIN: f32 = 0.74;
const CLAP_BURST_1_END_SEC: f32 = 0.010;
const CLAP_BURST_2_END_SEC: f32 = 0.020;
const CLAP_TAIL_ONSET_SEC: f32 = 0.031;
const CLAP_BURST_DECAY_RATE: f32 = -115.0;
const CLAP_BURST_1_PEAK: f32 = 1.20;
const CLAP_BURST_2_PEAK: f32 = 1.08;
const CLAP_BURST_3_PEAK: f32 = 0.98;
const CLAP_TAIL_START_LEVEL: f32 = 0.65;
const CLAP_DECAY_KNEE: f32 = 0.22;
const CLAP_SHORT_MIN_TAIL_SEC: f32 = 0.028;
const CLAP_LONG_KNEE_SEC: f32 = 0.409;
const CLAP_LONG_SLOPE_SEC: f32 = 0.36;
const CLAP_PALM_END_SEC: f32 = 0.022;
const CLAP_PALM_FREQ_HZ: f32 = 215.0;
const CLAP_PALM_DECAY_INV: f32 = 45.0;
const CLAP_PALM_GAIN: f32 = 0.20;
const CLAP_SAT_DRIVE: f32 = 1.38;
const CHOKE_START_EPS: f32 = 1.0e-12;
const ZERO_GAIN: f32 = 0.0;
const UNITY_GAIN: f32 = 1.0;

/// Smooth cosine choke-retirement window (`1.0` during normal playback, `1.0 -> 0.0` during
/// `LiteEnvelope::force_release_fast`, reaching exact `0.0` on the `EnvelopeState::Idle` sample)
/// so stateful post-envelope DC-blocker / resonator / tilt filters never emit a 1-sample step
/// click when `DrumMachineNode` retires an idle choked voice.
#[inline]
#[must_use]
fn choke_retirement_gain(was_fade_out: bool, fade_start_level: f32, post_amp: f32) -> f32 {
    if !was_fade_out {
        return UNITY_GAIN;
    }
    if fade_start_level > CHOKE_START_EPS {
        (post_amp / fade_start_level).clamp(ZERO_GAIN, UNITY_GAIN)
    } else {
        ZERO_GAIN
    }
}

#[derive(Debug, Clone, Copy)]
struct KickSmoothEnvs {
    amp_rise_rem: f32,
    amp_decay: f32,
    pitch_rise_rem: f32,
    pitch_decay: f32,
    click_rise_rem: f32,
    click_decay: f32,
    beater_decay: f32,
    beater_phase: f32,
    amp_rise_coef: f32,
    amp_decay_coef: f32,
    pitch_rise_coef: f32,
    pitch_decay_coef: f32,
    click_rise_coef: f32,
    click_decay_coef: f32,
    beater_decay_coef: f32,
    beater_phase_inc: f32,
}

impl KickSmoothEnvs {
    #[inline]
    #[must_use]
    fn new(sample_rate: f32) -> Self {
        Self {
            amp_rise_rem: ZERO_GAIN,
            amp_decay: ZERO_GAIN,
            pitch_rise_rem: ZERO_GAIN,
            pitch_decay: ZERO_GAIN,
            click_rise_rem: ZERO_GAIN,
            click_decay: ZERO_GAIN,
            beater_decay: ZERO_GAIN,
            beater_phase: ZERO_GAIN,
            amp_rise_coef: crate::fast_math::fast_exp(
                -UNITY_GAIN / (KICK_AMP_RISE_TAU_S * sample_rate),
            ),
            amp_decay_coef: UNITY_GAIN,
            pitch_rise_coef: crate::fast_math::fast_exp(
                -UNITY_GAIN / (KICK_PITCH_RISE_TAU_S * sample_rate),
            ),
            pitch_decay_coef: UNITY_GAIN,
            click_rise_coef: crate::fast_math::fast_exp(
                -UNITY_GAIN / (KICK_CLICK_RISE_TAU_S * sample_rate),
            ),
            click_decay_coef: crate::fast_math::fast_exp(
                KICK_DECAY_LN_001 / (KICK_CLICK_ENV_DECAY * sample_rate),
            ),
            beater_decay_coef: crate::fast_math::fast_exp(
                -UNITY_GAIN / (KICK_BEATER_DECAY_S * sample_rate),
            ),
            beater_phase_inc: KICK_BEATER_FREQ_HZ / sample_rate,
        }
    }

    #[inline]
    const fn trigger(&mut self) {
        self.amp_rise_rem = UNITY_GAIN;
        self.amp_decay = UNITY_GAIN;
        self.pitch_rise_rem = UNITY_GAIN;
        self.pitch_decay = UNITY_GAIN;
        self.click_rise_rem = UNITY_GAIN;
        self.click_decay = UNITY_GAIN;
        self.beater_decay = UNITY_GAIN;
        self.beater_phase = ZERO_GAIN;
    }

    #[inline]
    fn update_decay_rates(&mut self, amp_decay_s: f32, pitch_decay_s: f32, sample_rate: f32) {
        self.amp_decay_coef =
            crate::fast_math::fast_exp(KICK_DECAY_LN_001 / (amp_decay_s * sample_rate));
        self.pitch_decay_coef =
            crate::fast_math::fast_exp(KICK_DECAY_LN_001 / (pitch_decay_s * sample_rate));
    }

    #[inline]
    fn step(&mut self) -> (f32, f32, f32, f32) {
        self.amp_rise_rem *= self.amp_rise_coef;
        self.amp_decay *= self.amp_decay_coef;
        self.pitch_rise_rem *= self.pitch_rise_coef;
        self.pitch_decay *= self.pitch_decay_coef;
        self.click_rise_rem *= self.click_rise_coef;
        self.click_decay *= self.click_decay_coef;
        self.beater_decay *= self.beater_decay_coef;
        self.beater_phase += self.beater_phase_inc;
        if self.beater_phase >= UNITY_GAIN {
            self.beater_phase -= UNITY_GAIN;
        }
        let ar = UNITY_GAIN - self.amp_rise_rem;
        let pr = UNITY_GAIN - self.pitch_rise_rem;
        let cr = UNITY_GAIN - self.click_rise_rem;
        let beater_ping =
            crate::fast_math::fast_sin_norm(self.beater_phase) * cr * cr * self.beater_decay;
        let d = self.amp_decay;
        let hold_curve = d * (KICK_CUBIC_HOLD_THREE - d * (KICK_CUBIC_HOLD_THREE - d));
        let shaped_decay = d + KICK_BODY_HOLD_BLEND * (hold_curve - d);
        (
            ar * ar * shaped_decay,
            pr * pr * self.pitch_decay,
            cr * cr * self.click_decay,
            beater_ping,
        )
    }
}

#[derive(Debug, Clone)]
pub struct KickSynth {
    pub sample_rate: f32,
    pub sample_rate_inv: f32,
    pub osc: LiteOscillator,
    pub amp_env: LiteEnvelope,
    pub pitch_env: LiteEnvelope,
    pub click_env: LiteEnvelope,
    pub noise: LiteNoise,
    smooth_envs: KickSmoothEnvs,
    last_decay_rate: f32,
    /// Four-pole low-pass states for the click-noise transient.
    click_lp_state: f32,
    click_lp2_state: f32,
    click_lp3_state: f32,
    click_lp4_state: f32,
    /// Cached one-pole low-pass coefficient for `click_lp_state`.
    click_lp_a: f32,
    /// One-pole infrasonic tracker used to subtract pitch-sweep DC offset.
    dc_lp_state: f32,
    dc_lp_a: f32,
}

impl KickSynth {
    #[inline]
    #[must_use]
    pub fn new(sample_rate: f32) -> Self {
        let sample_rate = clamp_sample_rate(sample_rate);
        Self {
            sample_rate,
            sample_rate_inv: 1.0 / sample_rate,
            osc: LiteOscillator::default(),
            amp_env: LiteEnvelope::default(),
            pitch_env: LiteEnvelope::default(),
            click_env: LiteEnvelope::default(),
            noise: LiteNoise::default(),
            smooth_envs: KickSmoothEnvs::new(sample_rate),
            last_decay_rate: -1.0,
            click_lp_state: 0.0,
            click_lp2_state: 0.0,
            click_lp3_state: 0.0,
            click_lp4_state: 0.0,
            click_lp_a: one_pole_lp_coeff(KICK_CLICK_LP_CUTOFF, sample_rate),
            dc_lp_state: 0.0,
            dc_lp_a: one_pole_lp_coeff(KICK_DC_HP_CUTOFF_HZ, sample_rate),
        }
    }

    #[inline]
    pub fn trigger(&mut self) {
        if self.amp_env.is_idle() {
            self.osc.phase = 0.0;
            self.click_lp_state = 0.0;
            self.click_lp2_state = 0.0;
            self.click_lp3_state = 0.0;
            self.click_lp4_state = 0.0;
            self.dc_lp_state = 0.0;
        }
        self.smooth_envs.trigger();
        self.amp_env.trigger();
        self.pitch_env.trigger();
        self.click_env.trigger();
        self.pitch_env.set_params(
            KICK_PITCH_ENV_ATTACK,
            KICK_PITCH_ENV_DECAY,
            0.0,
            KICK_PITCH_ENV_DECAY,
            self.sample_rate,
        );
        self.click_env.set_params(
            KICK_CLICK_ENV_ATTACK,
            KICK_CLICK_ENV_DECAY,
            0.0,
            KICK_CLICK_ENV_DECAY,
            self.sample_rate,
        );
    }

    #[inline]
    pub fn process(&mut self, pitch: f32, decay: f32, master: f32, fine: f32, snap: f32) -> f32 {
        self.process_with_tone(pitch, decay, master, fine, snap, 0.5)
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
        let base_freq = KICK_BASE_FREQ + pitch * KICK_FREQ_RANGE;
        let final_freq = base_freq * master * fine;
        let decay_rate = KICK_MIN_DECAY + decay * KICK_DECAY_RANGE;

        if (decay_rate - self.last_decay_rate).abs() > f32::EPSILON {
            self.amp_env
                .set_params(0.001, decay_rate, 0.0, decay_rate, self.sample_rate);
            let pitch_decay =
                (KICK_PITCH_ENV_DECAY * (0.38 + 1.45 * decay)).clamp(0.022, KICK_PITCH_ENV_DECAY);
            self.pitch_env.set_params(
                KICK_PITCH_ENV_ATTACK,
                pitch_decay,
                0.0,
                pitch_decay,
                self.sample_rate,
            );
            self.smooth_envs
                .update_decay_rates(decay_rate, pitch_decay, self.sample_rate);
            self.last_decay_rate = decay_rate;
        }

        let was_fade_out = self.amp_env.is_fade_out;
        let _legacy_amp = self.amp_env.process();
        let _legacy_pitch = self.pitch_env.process();
        let _legacy_click = self.click_env.process();
        if self.amp_env.is_idle() {
            return ZERO_GAIN;
        }
        let choke_gain = if was_fade_out {
            HANN_HALF
                * (UNITY_GAIN
                    + crate::fast_math::fast_cos_norm(
                        self.amp_env.fade_phase * HANN_NORM_HALF_CYCLE,
                    ))
        } else {
            UNITY_GAIN
        };
        let (raw_amp, pitch_mod, click_amp, beater_ping) = self.smooth_envs.step();
        let amp = raw_amp * choke_gain;
        let snap_clamped = snap.clamp(0.0, 1.0);
        let beater_fast = click_amp * click_amp;

        let slow_weight = (0.18 + 0.54 * decay).clamp(0.18, 0.45);
        let sweep = pitch_mod * slow_w_lerp(pitch_mod, slow_weight);
        let fast_punch_sweep =
            beater_fast * (KICK_PUNCH_SWEEP_BASE + KICK_PUNCH_SWEEP_BOOST * snap_clamped);
        let current_freq = final_freq * (1.0 + sweep * KICK_PITCH_MOD_DEPTH + fast_punch_sweep);
        let inc = current_freq * self.sample_rate_inv;
        let osc_val = self.osc.process_sample(inc, Waveform::Sine);
        let tone_scale = 0.35 + 1.30 * tone.clamp(0.0, 1.0);
        let body_h2 =
            (crate::fast_math::fast_sin_norm(self.osc.phase * 2.0) * 0.25 * (0.35 + 0.65 * amp)
                + crate::fast_math::fast_sin_norm(self.osc.phase * 3.0) * 0.14 * pitch_mod)
                * tone_scale;

        let raw_noise = self.noise.process_sample();
        let click_amp_scale = KICK_CLICK_BASE_AMP + KICK_CLICK_SNAP_AMP * snap_clamped;
        let harmonic_knock = crate::fast_math::fast_sin_norm(
            self.osc.phase * KICK_KNOCK_HARMONIC_MULT + KICK_KNOCK_PHASE_OFFSET,
        ) * beater_fast
            * KICK_KNOCK_SNAP_AMP
            * snap_clamped;
        let beater_amp_scale = KICK_BEATER_BASE_AMP + KICK_BEATER_SNAP_AMP * snap_clamped;
        let click_exciter = raw_noise * click_amp * click_amp_scale
            + harmonic_knock
            + beater_ping * beater_amp_scale;
        self.click_lp_state += self.click_lp_a * (click_exciter - self.click_lp_state);
        self.click_lp2_state += self.click_lp_a * (self.click_lp_state - self.click_lp2_state);
        self.click_lp3_state += self.click_lp_a * (self.click_lp2_state - self.click_lp3_state);
        self.click_lp4_state += self.click_lp_a * (self.click_lp3_state - self.click_lp4_state);
        let click_transient = self.click_lp4_state;

        let body_drive = KICK_BODY_DRIVE_BASE + KICK_BODY_DRIVE_SNAP * snap_clamped;
        let sat_body = kick_soft_clip(osc_val * body_drive + body_h2);
        let combined = kick_soft_clip(sat_body * KICK_SAT_HEADROOM_SCALE + click_transient);
        let shaped = combined * amp * KICK_OUTPUT_GAIN;
        self.dc_lp_state += self.dc_lp_a * (shaped - self.dc_lp_state);
        (shaped - self.dc_lp_state) * choke_gain
    }
}

#[inline]
#[must_use]
fn slow_w_lerp(pitch_mod: f32, slow_weight: f32) -> f32 {
    slow_weight + pitch_mod * (UNITY_GAIN - slow_weight)
}

#[derive(Debug, Clone)]
pub struct TomSynth {
    pub sample_rate: f32,
    pub sample_rate_inv: f32,
    pub osc: LiteOscillator,
    pub mode_osc: LiteOscillator,
    pub knock_osc: LiteOscillator,
    pub noise: LiteNoise,
    pub amp_env: LiteEnvelope,
    pub pitch_env: LiteEnvelope,
    last_decay_rate: f32,
    slap_lp_state: f32,
    slap_lp2_state: f32,
    slap_hp_state: f32,
    slap_lp_coeff: f32,
    slap_hp_coeff: f32,
}

impl TomSynth {
    #[inline]
    #[must_use]
    pub fn new(sample_rate: f32) -> Self {
        let sample_rate = clamp_sample_rate(sample_rate);
        let mut knock_osc = LiteOscillator::default();
        knock_osc.phase = TOM_KNOCK_INIT_PHASE;
        Self {
            sample_rate,
            sample_rate_inv: 1.0 / sample_rate,
            osc: LiteOscillator::default(),
            mode_osc: LiteOscillator::default(),
            knock_osc,
            noise: LiteNoise::default(),
            amp_env: LiteEnvelope::default(),
            pitch_env: LiteEnvelope::default(),
            last_decay_rate: -1.0,
            slap_lp_state: 0.0,
            slap_lp2_state: 0.0,
            slap_hp_state: 0.0,
            slap_lp_coeff: one_pole_lp_coeff(TOM_SLAP_LP_HZ, sample_rate),
            slap_hp_coeff: one_pole_lp_coeff(TOM_SLAP_HP_HZ, sample_rate),
        }
    }

    #[inline]
    pub fn trigger(&mut self) {
        if self.amp_env.is_idle() {
            self.osc.phase = 0.0;
            self.mode_osc.phase = 0.0;
            self.knock_osc.phase = TOM_KNOCK_INIT_PHASE;
            self.slap_lp_state = 0.0;
            self.slap_lp2_state = 0.0;
            self.slap_hp_state = 0.0;
        }
        self.amp_env.trigger();
        self.pitch_env.trigger();
        self.pitch_env.set_params(
            TOM_PITCH_ENV_ATTACK,
            TOM_PITCH_ENV_DECAY,
            0.0,
            TOM_PITCH_ENV_DECAY,
            self.sample_rate,
        );
    }

    #[inline]
    pub fn process(&mut self, pitch: f32, decay: f32, master: f32, fine: f32) -> f32 {
        self.process_with_tone(
            pitch,
            decay,
            master,
            fine,
            TOM_DEFAULT_SNAP,
            TOM_DEFAULT_TONE,
        )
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
        let base_freq = TOM_BASE_FREQ + pitch * TOM_FREQ_RANGE;
        let final_freq = base_freq * master * fine;
        let decay_rate = TOM_MIN_DECAY + decay.clamp(0.0, 1.0) * TOM_DECAY_RANGE;

        if (decay_rate - self.last_decay_rate).abs() > f32::EPSILON {
            self.amp_env.set_params(
                TOM_AMP_ATTACK_SEC,
                decay_rate,
                0.0,
                decay_rate,
                self.sample_rate,
            );
            self.last_decay_rate = decay_rate;
        }

        let amp = self.amp_env.process();
        let pitch_mod = self.pitch_env.process();
        let strike_env = pitch_mod * pitch_mod;
        let slap_env = pitch_mod.fast_sqrt();
        let wood_env = 0.10 * amp + 0.90 * slap_env;
        let tone_clamped = tone.clamp(0.0, 1.0);
        let snap_clamped = snap.clamp(0.0, 1.0);

        let current_freq = final_freq * (1.0 + pitch_mod * TOM_PITCH_MOD_DEPTH);
        let inc = current_freq * self.sample_rate_inv;
        let osc_val = self.osc.process_sample(inc, Waveform::Sine);
        let tone_scale = 0.40 + 0.45 * tone_clamped;
        let cavity_h2 =
            crate::fast_math::fast_sin_norm(self.osc.phase * 2.0 + TOM_CAVITY_H2_PHASE_OFFSET)
                * (0.20 * wood_env)
                * tone_scale;
        let shell_mode = self
            .mode_osc
            .process_sample(inc * TOM_SHELL_MODE_RATIO, Waveform::Sine)
            * (0.16 * strike_env)
            * tone_scale;
        let stick_knock = self
            .knock_osc
            .process_sample(inc * TOM_KNOCK_MODE_RATIO, Waveform::Sine)
            * (0.12 * snap_clamped)
            * strike_env;
        let slap_noise = self.noise.process_sample();
        self.slap_lp_state += self.slap_lp_coeff * (slap_noise - self.slap_lp_state);
        self.slap_lp2_state += self.slap_lp_coeff * (self.slap_lp_state - self.slap_lp2_state);
        self.slap_hp_state += self.slap_hp_coeff * (self.slap_lp2_state - self.slap_hp_state);
        let band_slap = self.slap_lp2_state - self.slap_hp_state;
        let skin_slap = band_slap * (0.18 * amp + 0.82 * slap_env) * (0.52 + 0.64 * snap_clamped);
        let raw_tom = osc_val * 0.74 + cavity_h2 + shell_mode + stick_knock + skin_slap;
        let sat_tom = soft_clip_cubic(raw_tom * TOM_SAT_DRIVE);

        sat_tom * amp * TOM_OUTPUT_GAIN
    }
}

#[derive(Debug, Clone)]
pub struct ClapSynth {
    pub sample_rate: f32,
    pub sample_rate_inv: f32,
    pub noise: LiteNoise,
    pub amp_env: LiteEnvelope,
    pub filter: Df2tBiquadState,
    pub time: f32,
    cached_coeffs: BiquadCoeffs,
    last_filter_freq: f32,
    last_decay_mult: f32,
    lp_state: f32,
    lp_coeff: f32,
    tone_lp: f32,
    choke_gain: f32,
}

impl ClapSynth {
    #[inline]
    #[must_use]
    pub fn new(sample_rate: f32) -> Self {
        let sample_rate = clamp_sample_rate(sample_rate);
        Self {
            sample_rate,
            sample_rate_inv: 1.0 / sample_rate,
            noise: LiteNoise::default(),
            amp_env: LiteEnvelope::default(),
            filter: Df2tBiquadState::new(),
            time: 0.0,
            cached_coeffs: BiquadCoeffs::default(),
            last_filter_freq: -1.0,
            last_decay_mult: -1.0,
            lp_state: 0.0,
            lp_coeff: one_pole_lp_coeff(CLAP_LP_CUTOFF_HZ, sample_rate),
            tone_lp: 0.0,
            choke_gain: UNITY_GAIN,
        }
    }

    #[inline]
    pub const fn trigger(&mut self) {
        self.amp_env.trigger();
        self.time = 0.0;
        self.tone_lp = 0.0;
        self.choke_gain = UNITY_GAIN;
    }

    #[inline]
    pub fn process_with_tone(
        &mut self,
        pitch: f32,
        decay: f32,
        master: f32,
        fine: f32,
        tone: f32,
    ) -> f32 {
        let raw = self.process(pitch, decay, master, fine);
        apply_drum_tone_tilt(
            raw,
            tone,
            self.sample_rate,
            CLAP_TONE_TILT_HZ,
            &mut self.tone_lp,
        ) * self.choke_gain
    }

    #[inline]
    pub fn process(&mut self, pitch: f32, decay: f32, master: f32, fine: f32) -> f32 {
        let final_pitch = (pitch * 2.0 * master * fine).max(CLAP_MIN_PITCH);
        let d = decay.clamp(0.0, 1.0);
        let tail_decay_s = if d <= CLAP_DECAY_KNEE {
            (d * 2.0 - CLAP_TAIL_ONSET_SEC).max(CLAP_SHORT_MIN_TAIL_SEC)
        } else {
            CLAP_LONG_KNEE_SEC + (d - CLAP_DECAY_KNEE) * CLAP_LONG_SLOPE_SEC
        };
        self.time += self.sample_rate_inv;

        if (tail_decay_s - self.last_decay_mult).abs() > f32::EPSILON {
            self.amp_env.set_params(
                CLAP_ENV_ATTACK_SEC,
                tail_decay_s,
                0.0,
                tail_decay_s,
                self.sample_rate,
            );
            self.last_decay_mult = tail_decay_s;
        }
        let was_fade_out = self.amp_env.is_fade_out;
        let fade_start = self.amp_env.fade_start_level;
        let base_amp = if self.time < CLAP_TAIL_ONSET_SEC
            && !was_fade_out
            && self.amp_env.state != crate::dsp::envelope::EnvelopeState::Attack
        {
            self.amp_env.current_level
        } else {
            self.amp_env.process()
        };
        self.choke_gain = choke_retirement_gain(was_fade_out, fade_start, base_amp);

        let burst_env = if self.time < CLAP_BURST_1_END_SEC {
            CLAP_BURST_1_PEAK * (self.time * CLAP_BURST_DECAY_RATE).fast_exp() * base_amp
        } else if self.time < CLAP_BURST_2_END_SEC {
            let local_t = self.time - CLAP_BURST_1_END_SEC;
            CLAP_BURST_2_PEAK * (local_t * CLAP_BURST_DECAY_RATE).fast_exp() * base_amp
        } else if self.time < CLAP_TAIL_ONSET_SEC {
            let local_t = self.time - CLAP_BURST_2_END_SEC;
            CLAP_BURST_3_PEAK * (local_t * CLAP_BURST_DECAY_RATE).fast_exp() * base_amp
        } else {
            CLAP_TAIL_START_LEVEL * base_amp
        };

        let palm_thump = if self.time < CLAP_PALM_END_SEC {
            crate::fast_math::fast_sin_norm(self.time * CLAP_PALM_FREQ_HZ)
                * (1.0 - self.time * CLAP_PALM_DECAY_INV)
                * CLAP_PALM_GAIN
                * base_amp
        } else {
            0.0
        };
        let n = self.noise.process_sample() * burst_env;
        let filter_freq =
            (CLAP_FILTER_BASE_FREQ * final_pitch).clamp(CLAP_FILTER_MIN_HZ, CLAP_FILTER_MAX_HZ);
        if (filter_freq - self.last_filter_freq).abs() > CLAP_FILTER_UPDATE_TOL_HZ {
            self.cached_coeffs =
                BiquadCoeffs::bandpass(self.sample_rate, filter_freq, CLAP_FILTER_Q);
            self.last_filter_freq = filter_freq;
        }
        let filtered = self.filter.process(n, &self.cached_coeffs) + palm_thump;
        self.lp_state += self.lp_coeff * (filtered - self.lp_state);
        soft_clip_cubic(self.lp_state * CLAP_SAT_DRIVE) * CLAP_OUTPUT_GAIN * self.choke_gain
    }
}
