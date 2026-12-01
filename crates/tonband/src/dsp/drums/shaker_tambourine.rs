//! Dedicated auxiliary percussion synthesizers (`Shaker`, `Guiro`, and `Tambourine`) for `DrumMachine`.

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

const COMMON_BOUNDS: (f32, f32, f32, f32, f32) = (0.44, 2.0, 1.5, 0.5, 400.0); // (nyq_frac, tol_hz, max_p, half, min_hz)
const MASTER_FINE_RANGE: (f32, f32) = (0.5, 2.0);
const SHAKER_TIMING: (f32, f32, f32) = (0.0055, 0.038, 0.145);
const SHAKER_SHELL: (f32, f32, f32, f32, f32) = (2_800.0, 3_700.0, 1.42, 2.1, 2.6);
const SHAKER_MOD: (f32, f32, f32, f32) = (58.0, 36.0, 0.74, 0.26);
const SHAKER_MIX: (f32, f32, f32, f32) = (0.72, 0.56, 1.45, 0.68);
const SHAKER_PITCH: (f32, f32) = (0.84, 0.32);
const GUIRO_TIMING: (f32, f32, f32) = (0.002, 0.085, 0.285);
const GUIRO_BODY: (f32, f32, f32, f32, f32) = (1_100.0, 2_700.0, 0.62, 4.2, 3.4);
const GUIRO_RATCHET: (f32, f32, f32) = (38.0, 30.0, 20.0);
const GUIRO_COMB: (f32, f32, f32, f32) = (0.16, 0.84, 0.72, 0.48);
const GUIRO_MIX: (f32, f32, f32, f32) = (1.15, 0.78, 2.15, 1.48);
const GUIRO_PITCH: (f32, f32) = (0.80, 0.40);
const GUIRO_INIT_PHASE: f32 = 0.25;
const TAMB_TIMING: (f32, f32, f32, f32) = (0.001_8, 0.11, 0.36, 0.014);
const TAMB_ONSET_RAMP_INV_S: f32 = 1.0 / 0.001_8;
const TAMB_JINGLE_FREQS_HZ: [f32; 4] = [5_550.0, 6_920.0, 8_780.0, 11_240.0];
const TAMB_PITCH_TONE: (f32, f32, f32, f32) = (0.82, 0.36, 0.88, 0.24);
const TAMB_HP_LP: (f32, f32, f32, f32, f32) = (3_600.0, 2_900.0, 0.80, 5_500.0, 8_500.0);
const TAMB_REBOUND: (f32, f32, f32, f32) = (0.024, 92.0, 0.38, 0.24);
const TAMB_MIX: (f32, f32, f32, f32) = (0.16, 0.06, 0.34, 0.28);
const TAMB_POST_LP: (f32, f32) = (7_000.0, 4_000.0);
const TAMB_MISC: (f32, f32, f32, f32, f32, f32) = (230.0, 0.52, 0.26, 1.32, 0.17, 0.75);

#[inline]
fn step_psd_noise(noise: &mut LiteNoise, sr: f32, sr_scale: f32) -> f32 {
    let raw = noise.process_sample();
    if sr <= NOISE_PSD_REF_SAMPLE_RATE {
        raw
    } else {
        raw * sr_scale
    }
}

#[inline]
fn sync_decay(
    env: &mut LiteEnvelope,
    last: &mut f32,
    (atk, min_d, span): (f32, f32, f32),
    dec: f32,
    sr: f32,
) -> f32 {
    let rate = min_d + dec.clamp(0.0, 1.0) * span;
    if (rate - *last).abs() > f32::EPSILON {
        env.set_params(atk, rate, 0.0, rate, sr);
        *last = rate;
    }
    env.process()
}

pub(super) type PercStepArgs = (f32, f32, f32, f32, f32, f32);

/// Dual-resonator shaker (`is_guiro = false`) and grooved gourd guiro (`is_guiro = true`) voice.
#[derive(Debug, Clone)]
pub struct ShakerGuiroSynth {
    pub sample_rate: f32,
    pub sample_rate_inv: f32,
    pub is_guiro: bool,
    pub noise: LiteNoise,
    pub amp_env: LiteEnvelope,
    filters: [Df2tBiquadState; 2],
    coeffs: [BiquadCoeffs; 2],
    last_hz: f32,
    last_decay: f32,
    mod_phase: f32,
    noise_sr_scale: f32,
}

impl ShakerGuiroSynth {
    #[must_use]
    pub fn new(sample_rate: f32, is_guiro: bool) -> Self {
        let sr = clamp_sample_rate(sample_rate);
        let spec = if is_guiro { GUIRO_BODY } else { SHAKER_SHELL };
        let nyq = (sr * COMMON_BOUNDS.0).max(COMMON_BOUNDS.4);
        let f0 = (spec.0 + spec.1 * COMMON_BOUNDS.3).clamp(COMMON_BOUNDS.4, nyq);
        let f1 = (f0 * spec.2).clamp(COMMON_BOUNDS.4, nyq);
        Self {
            sample_rate: sr,
            sample_rate_inv: 1.0 / sr,
            is_guiro,
            noise: LiteNoise::default(),
            amp_env: LiteEnvelope::default(),
            filters: [Df2tBiquadState::new(), Df2tBiquadState::new()],
            coeffs: [
                BiquadCoeffs::bandpass(sr, f0, spec.3),
                BiquadCoeffs::bandpass(sr, f1, spec.4),
            ],
            last_hz: f0,
            last_decay: -1.0,
            mod_phase: 0.0,
            noise_sr_scale: white_noise_psd_scale(sr),
        }
    }

    #[inline]
    pub const fn trigger(&mut self) {
        if self.amp_env.is_idle() {
            self.mod_phase = if self.is_guiro { GUIRO_INIT_PHASE } else { 0.0 };
        }
        self.amp_env.trigger();
    }

    #[inline]
    pub(super) fn process_with_tone(
        &mut self,
        (pitch, decay, master, fine, snap, tone): PercStepArgs,
    ) -> f32 {
        let (timing, spec, p_cfg) = if self.is_guiro {
            (GUIRO_TIMING, GUIRO_BODY, GUIRO_PITCH)
        } else {
            (SHAKER_TIMING, SHAKER_SHELL, SHAKER_PITCH)
        };
        let amp = sync_decay(
            &mut self.amp_env,
            &mut self.last_decay,
            timing,
            decay,
            self.sample_rate,
        );
        let pitch_c = pitch.clamp(0.0, COMMON_BOUNDS.2);
        let (tone_c, snap_c) = (tone.clamp(0.0, 1.0), snap.clamp(0.0, 1.0));
        let mf = (master * fine).clamp(MASTER_FINE_RANGE.0, MASTER_FINE_RANGE.1);
        let p_scale = (p_cfg.0 + pitch_c * p_cfg.1) * mf;
        let nyq = (self.sample_rate * COMMON_BOUNDS.0).max(COMMON_BOUNDS.4);
        let f0 = ((spec.0 + spec.1 * tone_c) * p_scale).clamp(COMMON_BOUNDS.4, nyq);
        if (f0 - self.last_hz).abs() > COMMON_BOUNDS.1 {
            let f1 = (f0 * spec.2).clamp(COMMON_BOUNDS.4, nyq);
            self.coeffs = [
                BiquadCoeffs::bandpass(self.sample_rate, f0, spec.3),
                BiquadCoeffs::bandpass(self.sample_rate, f1, spec.4),
            ];
            self.last_hz = f0;
        }
        let mod_hz = if self.is_guiro {
            (GUIRO_RATCHET.0 + GUIRO_RATCHET.1 * pitch_c + GUIRO_RATCHET.2 * snap_c) * mf
        } else {
            (SHAKER_MOD.0 + SHAKER_MOD.1 * snap_c) * p_scale
        };
        self.mod_phase += mod_hz * self.sample_rate_inv;
        self.mod_phase -= crate::fast_math::ieee754::fast_floorf(self.mod_phase);
        let mod_sin = crate::fast_math::fast_sin_norm(self.mod_phase);
        let n = step_psd_noise(&mut self.noise, self.sample_rate, self.noise_sr_scale);
        let half = COMMON_BOUNDS.3;
        if self.is_guiro {
            let u = half + half * mod_sin;
            let u2 = u * u;
            let exc = (n * GUIRO_COMB.2 + mod_sin * GUIRO_COMB.3)
                * (GUIRO_COMB.0 + GUIRO_COMB.1 * (u2 * u2));
            let reson = self.filters[0].process(exc, &self.coeffs[0]) * GUIRO_MIX.0
                + self.filters[1].process(exc, &self.coeffs[1])
                    * GUIRO_MIX.1
                    * (1.2 - half * tone_c);
            soft_clip_cubic(reson * GUIRO_MIX.2) * amp * GUIRO_MIX.3
        } else {
            let grain_env = SHAKER_MOD.2 + SHAKER_MOD.3 * (half + half * mod_sin);
            let shell = self.filters[0].process(n, &self.coeffs[0])
                * (SHAKER_MIX.0 * (1.15 - 0.35 * tone_c))
                + self.filters[1].process(n, &self.coeffs[1])
                    * (SHAKER_MIX.1 * (0.65 + 0.70 * tone_c));
            soft_clip_cubic(shell * SHAKER_MIX.2) * amp * grain_env * SHAKER_MIX.3
        }
    }
}

/// Wooden-frame + paired metallic jingle tambourine synthesizer (`DrumModel::Tambourine = 13`).
#[derive(Debug, Clone)]
pub struct TambourineSynth {
    pub sample_rate: f32,
    pub sample_rate_inv: f32,
    pub noise: LiteNoise,
    pub amp_env: LiteEnvelope,
    pub frame_env: LiteEnvelope,
    frame_osc: LiteOscillator,
    jingle_oscs: [LiteOscillator; 4],
    hp_filter: Df2tBiquadState,
    hp_coeffs: BiquadCoeffs,
    last_hp_hz: f32,
    lp_state: f32,
    lp_coeff: f32,
    last_lp_hz: f32,
    post_lp1_state: f32,
    post_lp2_state: f32,
    post_lp_coeff: f32,
    last_post_lp_hz: f32,
    last_decay: f32,
    time: f32,
    noise_sr_scale: f32,
}

impl TambourineSynth {
    #[must_use]
    pub fn new(sample_rate: f32) -> Self {
        let sr = clamp_sample_rate(sample_rate);
        let nyq = (sr * COMMON_BOUNDS.0).max(COMMON_BOUNDS.4);
        let hp_hz = (TAMB_HP_LP.0 + TAMB_HP_LP.1 * COMMON_BOUNDS.3).min(nyq);
        let lp_hz = (TAMB_HP_LP.3 + TAMB_HP_LP.4 * COMMON_BOUNDS.3).min(nyq);
        let post_lp_hz = (TAMB_POST_LP.0 + TAMB_POST_LP.1 * COMMON_BOUNDS.3).min(nyq);
        Self {
            sample_rate: sr,
            sample_rate_inv: 1.0 / sr,
            noise: LiteNoise::default(),
            amp_env: LiteEnvelope::default(),
            frame_env: LiteEnvelope::default(),
            frame_osc: LiteOscillator::default(),
            jingle_oscs: core::array::from_fn(|i| LiteOscillator {
                phase: (i as f32) * TAMB_MISC.4,
                ..Default::default()
            }),
            hp_filter: Df2tBiquadState::new(),
            hp_coeffs: BiquadCoeffs::highpass(sr, hp_hz, TAMB_HP_LP.2),
            last_hp_hz: hp_hz,
            lp_state: 0.0,
            lp_coeff: one_pole_lp_coeff(lp_hz, sr),
            last_lp_hz: lp_hz,
            post_lp1_state: 0.0,
            post_lp2_state: 0.0,
            post_lp_coeff: one_pole_lp_coeff(post_lp_hz, sr),
            last_post_lp_hz: post_lp_hz,
            last_decay: -1.0,
            time: 0.0,
            noise_sr_scale: white_noise_psd_scale(sr),
        }
    }

    #[inline]
    pub fn trigger(&mut self) {
        if self.amp_env.is_idle() {
            self.frame_osc.phase = 0.0;
            self.hp_filter = Df2tBiquadState::new();
            self.lp_state = 0.0;
            self.post_lp1_state = 0.0;
            self.post_lp2_state = 0.0;
        }
        self.amp_env.trigger();
        self.frame_env.trigger();
        let fd = TAMB_TIMING.3;
        self.frame_env
            .set_params(TAMB_TIMING.0, fd, 0.0, fd, self.sample_rate);
        self.time = 0.0;
    }

    #[inline]
    pub(super) fn process_with_tone(
        &mut self,
        (pitch, decay, master, fine, snap, tone): PercStepArgs,
    ) -> f32 {
        let t_cfg = (TAMB_TIMING.0, TAMB_TIMING.1, TAMB_TIMING.2);
        let amp = sync_decay(
            &mut self.amp_env,
            &mut self.last_decay,
            t_cfg,
            decay,
            self.sample_rate,
        );
        let (tone_c, snap_c) = (tone.clamp(0.0, 1.0), snap.clamp(0.0, 1.0));
        let mf = (master * fine).clamp(MASTER_FINE_RANGE.0, MASTER_FINE_RANGE.1);
        let p_scale =
            (TAMB_PITCH_TONE.0 + pitch.clamp(0.0, COMMON_BOUNDS.2) * TAMB_PITCH_TONE.1) * mf;
        let nyq = (self.sample_rate * COMMON_BOUNDS.0).max(COMMON_BOUNDS.4);

        let hp_hz =
            (TAMB_HP_LP.0 + TAMB_HP_LP.1 * tone_c).clamp(COMMON_BOUNDS.4, nyq * TAMB_MISC.5);
        if (hp_hz - self.last_hp_hz).abs() > COMMON_BOUNDS.1 {
            self.hp_coeffs = BiquadCoeffs::highpass(self.sample_rate, hp_hz, TAMB_HP_LP.2);
            self.last_hp_hz = hp_hz;
        }
        let lp_hz = (TAMB_HP_LP.3 + TAMB_HP_LP.4 * tone_c).clamp(COMMON_BOUNDS.4, nyq);
        if (lp_hz - self.last_lp_hz).abs() > COMMON_BOUNDS.1 {
            self.lp_coeff = one_pole_lp_coeff(lp_hz, self.sample_rate);
            self.last_lp_hz = lp_hz;
        }

        let frame_inc = (TAMB_MISC.0 * p_scale).min(nyq) * self.sample_rate_inv;
        let wood = self.frame_osc.process_sample(frame_inc, Waveform::Sine)
            * self.frame_env.process()
            * TAMB_MIX.2;
        let j_scale = p_scale * (TAMB_PITCH_TONE.2 + TAMB_PITCH_TONE.3 * tone_c);
        let j: [f32; 4] = core::array::from_fn(|idx| {
            let hz = (TAMB_JINGLE_FREQS_HZ[idx] * j_scale).min(nyq);
            self.jingle_oscs[idx].process_sample(hz * self.sample_rate_inv, Waveform::Sine)
        });
        let jingle_metal =
            (j[0] + j[1] + j[2] + j[3]) * TAMB_MIX.0 + (j[0] * j[1] + j[2] * j[3]) * TAMB_MIX.1;
        let onset_u = (self.time * TAMB_ONSET_RAMP_INV_S).clamp(0.0, 1.0);
        let onset_ramp = onset_u * onset_u * (3.0 - 2.0 * onset_u);
        let dt = (self.time - TAMB_REBOUND.0) * TAMB_REBOUND.1;
        self.time += self.sample_rate_inv;
        let rebound =
            1.0 + (TAMB_REBOUND.2 + TAMB_REBOUND.3 * snap_c) * crate::fast_math::fast_exp(-dt * dt);
        let n = step_psd_noise(&mut self.noise, self.sample_rate, self.noise_sr_scale);
        let jingle_raw = (jingle_metal + n * (TAMB_MISC.1 + TAMB_MISC.2 * tone_c)) * amp * rebound;
        let hp_out = self.hp_filter.process(jingle_raw, &self.hp_coeffs);
        self.lp_state += self.lp_coeff * (hp_out - self.lp_state);
        let sat = soft_clip_cubic((self.lp_state + wood) * TAMB_MISC.3) * TAMB_MIX.3 * onset_ramp;
        let post_lp_hz = (TAMB_POST_LP.0 + TAMB_POST_LP.1 * tone_c).clamp(COMMON_BOUNDS.4, nyq);
        if (post_lp_hz - self.last_post_lp_hz).abs() > COMMON_BOUNDS.1 {
            self.post_lp_coeff = one_pole_lp_coeff(post_lp_hz, self.sample_rate);
            self.last_post_lp_hz = post_lp_hz;
        }
        self.post_lp1_state += self.post_lp_coeff * (sat - self.post_lp1_state);
        self.post_lp2_state += self.post_lp_coeff * (self.post_lp1_state - self.post_lp2_state);
        self.post_lp2_state
    }
}
