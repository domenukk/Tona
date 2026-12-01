//! Continuous 6-oscillator inharmonic metallic hi-hat synthesizer (`ClosedHat` & `OpenHat`).

use super::{
    NOISE_PSD_REF_SAMPLE_RATE, clamp_sample_rate, one_pole_lp_coeff, soft_clip_cubic,
    white_noise_psd_scale,
};
use crate::{
    data_model::Waveform,
    dsp::{
        biquad::{BiquadCoeffs, Df2tBiquadState},
        envelope::LiteEnvelope,
        noise::LiteNoise,
        oscillator::LiteOscillator,
    },
};

const HAT_CLOSED_MIN_DECAY: f32 = 0.080;
const HAT_CLOSED_DECAY_RANGE: f32 = 0.780;
const HAT_OPEN_MIN_DECAY: f32 = 0.115;
const HAT_OPEN_DECAY_RANGE: f32 = 0.920;
const HAT_ATTACK_SEC: f32 = 0.001_5;
const HAT_CLOSED_OUTPUT_GAIN: f32 = 0.435;
const HAT_OPEN_OUTPUT_GAIN: f32 = 0.395;

pub(crate) const HAT_METALLIC_BASE_FREQ: f32 = 1950.0;
pub(crate) const HAT_INHARM_RATIOS: [f32; 6] = [1.0, 1.26, 1.42, 1.68, 1.94, 2.32];
pub(crate) const HAT_METALLIC_MIX: f32 = 0.24;
pub(crate) const HAT_NOISE_MIX: f32 = 0.72;

const HAT_HP_BASE_HZ: f32 = 1_350.0;
const HAT_HP_TONE_SPAN_HZ: f32 = 3_850.0;
const HAT_HP_PITCH_SPAN_HZ: f32 = 1_350.0;
const HAT_HP_MIN_HZ: f32 = 1_100.0;
const HAT_HP_MAX_HZ: f32 = 6_400.0;
const HAT_HP_Q: f32 = 0.707;
const HAT_HP_UPDATE_TOL_HZ: f32 = 1.0;

const HAT_LP_MIN_HZ: f32 = 3_300.0;
const HAT_LP_LINEAR_SPAN_HZ: f32 = 3_100.0;
const HAT_LP_QUINTIC_SPAN_HZ: f32 = 8_000.0;
const HAT_LP_PITCH_AIR_CEIL_HZ: f32 = 16_500.0;
const HAT_NYQUIST_CEIL_FRAC: f32 = 0.46;
const HAT_LP_UPDATE_TOL_HZ: f32 = 2.0;

const HAT_AIR_SHELF_CUTOFF_HZ: f32 = 6_400.0;
const HAT_AIR_SHELF_TOP_HZ: f32 = 15_500.0;
const HAT_AIR_SHELF_TONE_GAIN: f32 = 0.25;
const HAT_AIR_SHELF_PITCH_GAIN: f32 = 1.30;

const HAT_PITCH_CENTER: f32 = 0.5;
const HAT_BRIGHT_PITCH_FLOOR: f32 = 0.44;
const HAT_BRIGHT_PITCH_INV_SPAN: f32 = 1.0 / (1.0 - HAT_BRIGHT_PITCH_FLOOR);
const HAT_PITCH_MAX: f32 = 1.2;
const HAT_OSC_PITCH_BASE: f32 = 0.78;
const HAT_OSC_PITCH_SPAN: f32 = 0.44;
const HAT_OSC_TONE_BASE: f32 = 0.86;
const HAT_OSC_TONE_SPAN: f32 = 0.30;
const HAT_OSC_SQUARE_DRIVE: f32 = 1.65;
const HAT_SUM_OSC_GAIN: f32 = 0.14;
const HAT_RM_OSC_GAIN: f32 = 0.09;
const HAT_CROSS_RM_WEIGHT: f32 = 0.45;

const HAT_METALLIC_TONE_BASE: f32 = 0.48;
const HAT_METALLIC_TONE_SPAN: f32 = 0.72;
const HAT_NOISE_TONE_BASE: f32 = 0.94;
const HAT_NOISE_TONE_SPAN: f32 = 0.18;
const HAT_SNAP_BASE: f32 = 0.90;
const HAT_SNAP_SPAN: f32 = 0.30;
const HAT_LEVEL_COMP_BASE: f32 = 1.05;
const HAT_LEVEL_COMP_TONE: f32 = 0.44;
const HAT_SAT_DRIVE: f32 = 3.05;
const HAT_POST_LP_BASE_HZ: f32 = 6_250.0;
const HAT_POST_LP_TONE_SPAN_HZ: f32 = 4_650.0;
const HAT_POST_LP_BRIGHT_SPAN_HZ: f32 = 7_500.0;
const OSC_INIT_PHASE_STEP: f32 = 0.1;
const DEFAULT_TONE: f32 = 0.5;

/// Continuous 6-oscillator inharmonic metallic hi-hat synthesizer (`ClosedHat` and `OpenHat`).
///
/// Sweeps `tone` (`0.0..=1.0`) smoothly and monotonically across a 6-oscillator bronze cluster,
/// continuous high-pass filter, two-pole top band-limit filter, and `6.4–15 kHz` air shelf
/// with zero regime discontinuities.
#[derive(Debug, Clone)]
pub struct HatSynth {
    pub sample_rate: f32,
    pub sample_rate_inv: f32,
    pub is_closed: bool,
    pub noise: LiteNoise,
    pub oscs: [LiteOscillator; 6],
    pub metallic_incs: [f32; 6],
    pub amp_env: LiteEnvelope,
    pub filter: Df2tBiquadState,
    pub time: f32,
    cached_coeffs: BiquadCoeffs,
    last_decay_rate: f32,
    last_filter_freq: f32,
    /// Two-pole low-pass band-limiting states for smooth bronze cymbal shaping (`3.3..16.5 kHz`).
    lp_state: f32,
    lp2_state: f32,
    lp_coeff: f32,
    last_lp_cutoff_hz: f32,
    /// `6.4–15 kHz` shimmer air-shelf states.
    air_lp_state: f32,
    air_top_state: f32,
    air_lp_coeff: f32,
    air_top_coeff: f32,
    post_lp1_state: f32,
    post_lp2_state: f32,
    post_lp_coeff: f32,
    last_post_lp_hz: f32,
    /// Cached `sqrt(sr / 44100)` white-noise PSD scale factor for `sr > 44.1 kHz`.
    noise_sr_scale: f32,
}

impl HatSynth {
    #[must_use]
    pub fn new(sample_rate: f32, is_closed: bool) -> Self {
        let sample_rate = clamp_sample_rate(sample_rate);
        let sample_rate_inv = 1.0 / sample_rate;
        let mut metallic_incs = [0.0; 6];
        for (i, slot) in metallic_incs.iter_mut().enumerate() {
            *slot = (HAT_METALLIC_BASE_FREQ * HAT_INHARM_RATIOS[i]) * sample_rate_inv;
        }
        let init_hp_hz = HAT_HP_BASE_HZ + HAT_HP_TONE_SPAN_HZ * DEFAULT_TONE;
        let init_lp_hz = compute_hat_lp_cutoff_hz(HAT_PITCH_CENTER, DEFAULT_TONE, sample_rate);
        let air_top_hz =
            HAT_AIR_SHELF_TOP_HZ.min((sample_rate * HAT_NYQUIST_CEIL_FRAC).max(HAT_LP_MIN_HZ));
        let init_post_hz =
            (HAT_POST_LP_BASE_HZ + HAT_POST_LP_TONE_SPAN_HZ * DEFAULT_TONE).min(air_top_hz);
        Self {
            sample_rate,
            sample_rate_inv,
            is_closed,
            noise: LiteNoise::default(),
            oscs: core::array::from_fn(|i| LiteOscillator {
                phase: i as f32 * OSC_INIT_PHASE_STEP,
                ..Default::default()
            }),
            metallic_incs,
            amp_env: LiteEnvelope::default(),
            filter: Df2tBiquadState::new(),
            time: 0.0,
            cached_coeffs: BiquadCoeffs::highpass(sample_rate, init_hp_hz, HAT_HP_Q),
            last_decay_rate: -1.0,
            last_filter_freq: init_hp_hz,
            lp_state: 0.0,
            lp2_state: 0.0,
            lp_coeff: one_pole_lp_coeff(init_lp_hz, sample_rate),
            last_lp_cutoff_hz: init_lp_hz,
            air_lp_state: 0.0,
            air_top_state: 0.0,
            air_lp_coeff: one_pole_lp_coeff(HAT_AIR_SHELF_CUTOFF_HZ, sample_rate),
            air_top_coeff: one_pole_lp_coeff(air_top_hz, sample_rate),
            post_lp1_state: 0.0,
            post_lp2_state: 0.0,
            post_lp_coeff: one_pole_lp_coeff(init_post_hz, sample_rate),
            last_post_lp_hz: init_post_hz,
            noise_sr_scale: white_noise_psd_scale(sample_rate),
        }
    }

    #[inline]
    pub const fn trigger(&mut self) {
        self.amp_env.trigger();
        self.time = 0.0;
    }

    #[inline]
    pub fn process(&mut self, pitch: f32, decay: f32) -> f32 {
        self.process_with_tone(pitch, decay, 0.0, DEFAULT_TONE)
    }

    #[inline]
    pub fn process_with_tone(&mut self, pitch: f32, decay: f32, snap: f32, tone: f32) -> f32 {
        let clamped_decay = decay.clamp(0.0, 1.0);
        let tone_clamped = tone.clamp(0.0, 1.0);
        let pitch_clamped = pitch.clamp(0.0, HAT_PITCH_MAX);
        self.time += self.sample_rate_inv;

        let decay_rate = if self.is_closed {
            HAT_CLOSED_MIN_DECAY + clamped_decay * HAT_CLOSED_DECAY_RANGE
        } else {
            HAT_OPEN_MIN_DECAY + clamped_decay * HAT_OPEN_DECAY_RANGE
        };
        if (decay_rate - self.last_decay_rate).abs() > f32::EPSILON {
            self.amp_env.set_params(
                HAT_ATTACK_SEC,
                decay_rate,
                0.0,
                decay_rate,
                self.sample_rate,
            );
            self.last_decay_rate = decay_rate;
        }

        let nyq_ceil = (self.sample_rate * HAT_NYQUIST_CEIL_FRAC).max(HAT_HP_MIN_HZ + 100.0);
        let hp_freq = (HAT_HP_BASE_HZ
            + HAT_HP_TONE_SPAN_HZ * tone_clamped
            + HAT_HP_PITCH_SPAN_HZ * (pitch_clamped - HAT_PITCH_CENTER))
            .clamp(HAT_HP_MIN_HZ, HAT_HP_MAX_HZ.min(nyq_ceil * 0.65));
        if (hp_freq - self.last_filter_freq).abs() > HAT_HP_UPDATE_TOL_HZ {
            self.cached_coeffs = BiquadCoeffs::highpass(self.sample_rate, hp_freq, HAT_HP_Q);
            self.last_filter_freq = hp_freq;
        }

        let amp = self.amp_env.process();
        let osc_scale = (HAT_OSC_PITCH_BASE + pitch_clamped * HAT_OSC_PITCH_SPAN)
            * (HAT_OSC_TONE_BASE + tone_clamped * HAT_OSC_TONE_SPAN);
        let mut s = [0.0_f32; 6];
        for (i, sample) in s.iter_mut().enumerate() {
            let wf = if i % 2 == 0 {
                Waveform::Triangle
            } else {
                Waveform::Sine
            };
            let raw_osc = self.oscs[i].process_sample(self.metallic_incs[i] * osc_scale, wf);
            *sample = soft_clip_cubic(raw_osc * HAT_OSC_SQUARE_DRIVE);
        }
        let sum_osc = s[0] + s[1] + s[2] + s[3] + s[4] + s[5];
        let rm_osc = (s[0] * s[1])
            + (s[2] * s[3])
            + (s[4] * s[5])
            + (s[1] * s[4] + s[0] * s[5]) * HAT_CROSS_RM_WEIGHT;
        let metallic_cluster = sum_osc * HAT_SUM_OSC_GAIN + rm_osc * HAT_RM_OSC_GAIN;

        let metallic_mix =
            HAT_METALLIC_MIX * (HAT_METALLIC_TONE_BASE + HAT_METALLIC_TONE_SPAN * tone_clamped);
        let snap_scale = HAT_SNAP_BASE + HAT_SNAP_SPAN * snap.clamp(0.0, 1.0);
        let noise_mix =
            HAT_NOISE_MIX * (HAT_NOISE_TONE_BASE + HAT_NOISE_TONE_SPAN * tone_clamped) * snap_scale;

        let raw_n = self.noise.process_sample();
        let n = if self.sample_rate <= NOISE_PSD_REF_SAMPLE_RATE {
            raw_n
        } else {
            raw_n * self.noise_sr_scale
        };
        let raw_hat = (n * noise_mix + metallic_cluster * metallic_mix) * amp;
        let f_out = self.filter.process(raw_hat, &self.cached_coeffs);

        let lp_cutoff_hz = compute_hat_lp_cutoff_hz(pitch_clamped, tone_clamped, self.sample_rate);
        if (lp_cutoff_hz - self.last_lp_cutoff_hz).abs() > HAT_LP_UPDATE_TOL_HZ {
            self.lp_coeff = one_pole_lp_coeff(lp_cutoff_hz, self.sample_rate);
            self.last_lp_cutoff_hz = lp_cutoff_hz;
        }
        self.lp_state += self.lp_coeff * (f_out - self.lp_state);
        self.lp2_state += self.lp_coeff * (self.lp_state - self.lp2_state);

        // Continuous 6.4-15.5 kHz shimmer air shelf extracted from the high-passed metallic excitation.
        self.air_lp_state += self.air_lp_coeff * (f_out - self.air_lp_state);
        let air_hi = f_out - self.air_lp_state;
        self.air_top_state += self.air_top_coeff * (air_hi - self.air_top_state);
        let bright_pitch = compute_hat_bright_pitch(pitch_clamped);
        let tone_cubed = tone_clamped * tone_clamped * tone_clamped;
        let air_gain =
            HAT_AIR_SHELF_TONE_GAIN * tone_cubed + HAT_AIR_SHELF_PITCH_GAIN * bright_pitch;
        let shaped = (self.lp2_state + self.air_top_state * air_gain)
            * (HAT_LEVEL_COMP_BASE + HAT_LEVEL_COMP_TONE * tone_clamped);

        let out_gain = if self.is_closed {
            HAT_CLOSED_OUTPUT_GAIN
        } else {
            HAT_OPEN_OUTPUT_GAIN
        };
        let sat = soft_clip_cubic(shaped * HAT_SAT_DRIVE) * out_gain;
        let post_hz = (HAT_POST_LP_BASE_HZ
            + HAT_POST_LP_TONE_SPAN_HZ * tone_clamped
            + HAT_POST_LP_BRIGHT_SPAN_HZ * bright_pitch)
            .clamp(HAT_LP_MIN_HZ, nyq_ceil);
        if (post_hz - self.last_post_lp_hz).abs() > HAT_LP_UPDATE_TOL_HZ {
            self.post_lp_coeff = one_pole_lp_coeff(post_hz, self.sample_rate);
            self.last_post_lp_hz = post_hz;
        }
        self.post_lp1_state += self.post_lp_coeff * (sat - self.post_lp1_state);
        self.post_lp2_state += self.post_lp_coeff * (self.post_lp1_state - self.post_lp2_state);
        self.post_lp2_state
    }
}

#[inline]
#[must_use]
fn compute_hat_bright_pitch(pitch: f32) -> f32 {
    let u = ((pitch - HAT_BRIGHT_PITCH_FLOOR) * HAT_BRIGHT_PITCH_INV_SPAN).clamp(0.0, 1.0);
    u * u
}

#[inline]
#[must_use]
fn compute_hat_lp_cutoff_hz(pitch: f32, tone: f32, sample_rate: f32) -> f32 {
    let t2 = tone * tone;
    let t5 = t2 * t2 * tone;
    let tone_lp_hz = HAT_LP_MIN_HZ + HAT_LP_LINEAR_SPAN_HZ * tone + HAT_LP_QUINTIC_SPAN_HZ * t5;
    let bright_pitch = compute_hat_bright_pitch(pitch);
    let air_span = (HAT_LP_PITCH_AIR_CEIL_HZ - tone_lp_hz).max(0.0);
    let nyq_ceil = (sample_rate * HAT_NYQUIST_CEIL_FRAC).max(HAT_LP_MIN_HZ);
    (tone_lp_hz + bright_pitch * air_span).clamp(HAT_LP_MIN_HZ, nyq_ceil)
}
