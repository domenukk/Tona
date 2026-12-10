//! Harmonic partial synthesis and rendering for [`super::AdditiveNode`].

use super::{
    ActivePartial, AdditiveNode, AdditiveNodeInputs, AdditiveNodeOutputsWriter, BINS,
    MAX_ADDITIVE_VOICES, MAX_PARTIALS, MAX_POLY_PARTIALS,
    midi::{
        MAX_PERC_ATTACK_SAMPLES, MIN_PERC_ATTACK_SAMPLES, PERC_ATTACK_S, tonewheel_initial_phases,
    },
};
use crate::{
    fast_math::FastMathExt,
    graph::{AudioBufferPool, ProcessContext},
};

/// Sample-rate-invariant parameter/partial smoothing time constant (`~0.90 ms`, `alpha=0.025 @ 44.1 kHz`).
const ADDITIVE_SMOOTH_TAU_S: f32 = 0.000_90;
/// Gentle polyphonic voice-count headroom smoothing time constant (`~18 ms`) preventing chord-change gain steps.
const VOICE_NORM_SMOOTH_TAU_S: f32 = 0.018_00;
/// Sample-rate-invariant tonewheel key-percussion decay time constant (`145 ms`).
const PERCUSSION_DECAY_TAU_S: f32 = 0.145;
/// Relative tonewheel percussion boost on harmonic 3 (`2 2/3'`) and harmonic 2 (`4'`).
const PERC_EVEN_BIN: usize = 2;
const PERC_ODD_BIN: usize = 3;
const PERC_H3_GAIN: f32 = 0.62;
const PERC_H2_GAIN: f32 = 0.24;
const PARTIAL_MAG_EPS: f32 = 1.0e-6;
const MAX_ADDITIVE_GAIN: f32 = 4.0;
const MAX_PITCH_OFFSET_ST: f32 = 48.0;
const PHASOR_RENORM_HALF: f32 = 0.5;
const PHASOR_RENORM_THREE: f32 = 3.0;

#[inline]
#[must_use]
fn unit_phasor_sin_cos(angle_rad: f32) -> (f32, f32) {
    let (s, c) = crate::fast_math::sincos_exact_f32(angle_rad);
    let r2 = s * s + c * c;
    if r2 > 0.0 {
        let inv_r = PHASOR_RENORM_HALF * (PHASOR_RENORM_THREE - r2);
        (s * inv_r, c * inv_r)
    } else {
        (0.0, 1.0)
    }
}

#[inline]
#[must_use]
const fn sanitize_clamped(value: f32, lo: f32, hi: f32, fallback: f32) -> f32 {
    if value.is_finite() {
        value.clamp(lo, hi)
    } else {
        fallback
    }
}

#[inline]
#[must_use]
fn sr_smooth_alpha(sample_rate: f32) -> f32 {
    (1.0 - libm::expf(-1.0 / (ADDITIVE_SMOOTH_TAU_S * sample_rate.max(1.0)))).clamp(1.0e-4, 0.5)
}

impl AdditiveNode {
    fn collect_active_partials(
        &self,
        active_partials: &mut [ActivePartial],
        min_voice_freq: f32,
        nyquist: f32,
    ) -> (usize, f32) {
        let mut num_active = 0usize;
        let mut sum_sq = 0.0_f32;
        let max_slots = active_partials.len();
        let perc = sanitize_clamped(self.percussion, 0.0, 1.0, 0.0);
        let inharm = sanitize_clamped(self.inharmonicity, 0.0, 1.0, 0.0);
        for j in 1..BINS.min(self.magnitudes.len()) {
            if num_active >= max_slots {
                break;
            }
            let raw_target = self.magnitudes[j];
            let target_mag = if raw_target.is_finite() {
                raw_target.max(0.0)
            } else {
                0.0
            };
            let raw_cur = self
                .smoothed_magnitudes
                .get(j)
                .copied()
                .unwrap_or(target_mag);
            let cur_mag = if raw_cur.is_finite() { raw_cur } else { 0.0 };
            let is_perc_bin = perc > PARTIAL_MAG_EPS && matches!(j, PERC_EVEN_BIN | PERC_ODD_BIN);
            if !is_perc_bin && target_mag <= PARTIAL_MAG_EPS && cur_mag <= PARTIAL_MAG_EPS {
                continue;
            }
            let j_f32 = j as f32;
            let harmonic_ratio = j_f32 * (1.0 + inharm * (j_f32 - 1.0));
            sum_sq += target_mag * target_mag;
            if harmonic_ratio * min_voice_freq >= nyquist {
                continue;
            }
            active_partials[num_active] = ActivePartial {
                bin: j,
                mag: target_mag,
                harmonic_ratio,
            };
            num_active += 1;
        }
        (num_active, 0.5 / sum_sq.max(1.0).fast_sqrt())
    }

    fn step_high_partials_scalar(
        &mut self,
        high_partials: &[ActivePartial],
        latest_freq: f32,
        latest_amp: f32,
        partial_gains: &[(f32, f32)],
        (sample_rate, smooth_alpha): (f32, f32),
        chan_count: usize,
    ) -> (f32, f32) {
        const ADDITIVE_NYQUIST_GUARD_RATIO: f32 = 0.49;
        if high_partials.is_empty() {
            return (0.0, 0.0);
        }
        let two_pi = core::f32::consts::TAU;
        let inv_sr = 1.0 / sample_rate;
        let nyquist = sample_rate * ADDITIVE_NYQUIST_GUARD_RATIO;
        let spread = sanitize_clamped(self.spread, 0.0, 1.0, 0.0);
        let shimmer = sanitize_clamped(self.shimmer, 0.0, 1.0, 0.0);
        let blur = sanitize_clamped(self.blur, 0.0, 1.0, 0.0);
        let (mut sl, mut sr) = (0.0_f32, 0.0_f32);
        for p in high_partials {
            if p.bin < self.smoothed_magnitudes.len() {
                if !self.smoothed_magnitudes[p.bin].is_finite() {
                    self.smoothed_magnitudes[p.bin] = p.mag;
                }
                self.smoothed_magnitudes[p.bin] +=
                    smooth_alpha * (p.mag - self.smoothed_magnitudes[p.bin]);
            }
            if latest_amp <= 0.0 {
                continue;
            }
            let f_h = p.harmonic_ratio * latest_freq;
            if !f_h.is_finite() || f_h <= 0.0 || f_h >= nyquist {
                continue;
            }
            let base_ph = if self.phases[p.bin].is_finite() {
                self.phases[p.bin]
            } else {
                0.0
            };
            let next_ph = base_ph + two_pi * f_h * inv_sr;
            let ph = if next_ph >= two_pi {
                crate::dsp::rem_euclid_f32(next_ph, two_pi)
            } else {
                next_ph
            };
            self.phases[p.bin] = ph;
            let jit = if blur > 0.0 {
                (blur * 0.3)
                    * crate::fast_math::fast_sin(self.mod_phase * 2.3 + (p.bin as f32) * 1.7)
            } else {
                0.0
            };
            let shim = if shimmer > 0.0 {
                (1.0 - shimmer * 0.5)
                    + (shimmer * 0.5)
                        * crate::fast_math::fast_sin(self.mod_phase * 0.7 + (p.bin as f32) * 0.7)
            } else {
                1.0
            };
            let sm_mag = self
                .smoothed_magnitudes
                .get(p.bin)
                .copied()
                .unwrap_or(p.mag);
            let val = sm_mag * shim * latest_amp * crate::fast_math::fast_sin(ph + jit);
            if spread > 0.0 && chan_count >= 2 {
                let (gl, gr) = partial_gains.get(p.bin).copied().unwrap_or((1.0, 1.0));
                sl += val * gl;
                sr += val * gr;
            } else {
                sl += val;
                sr += val;
            }
        }
        (sl, sr)
    }
}

struct LowPartialsBank {
    mags_settled: bool,
    has_blur: bool,
    blur: f32,
    shimmer: f32,
    percussion: f32,
    smooth_alpha: f32,
    spread_stereo: bool,
    inv_sr: f32,
    nyquist: f32,
    active_voice_len: usize,
    active_voices: [usize; MAX_ADDITIVE_VOICES],
    sm_mags: [f32; MAX_POLY_PARTIALS],
    v_sin: [[f32; MAX_POLY_PARTIALS]; MAX_ADDITIVE_VOICES],
    v_cos: [[f32; MAX_POLY_PARTIALS]; MAX_ADDITIVE_VOICES],
    v_rot_sin: [[f32; MAX_POLY_PARTIALS]; MAX_ADDITIVE_VOICES],
    v_rot_cos: [[f32; MAX_POLY_PARTIALS]; MAX_ADDITIVE_VOICES],
    v_inc: [[f32; MAX_POLY_PARTIALS]; MAX_ADDITIVE_VOICES],
    v_ph: [[f32; MAX_POLY_PARTIALS]; MAX_ADDITIVE_VOICES],
    v_steps: [u32; MAX_ADDITIVE_VOICES],
}

impl LowPartialsBank {
    fn new(
        node: &AdditiveNode,
        low_active: &[ActivePartial],
        voice_freqs: &[f32; MAX_ADDITIVE_VOICES],
        sample_rate: f32,
        chan_count: usize,
    ) -> Self {
        let blur = sanitize_clamped(node.blur, 0.0, 1.0, 0.0);
        let has_blur = blur > 0.0;
        let (inv_sr, nyquist) = (1.0 / sample_rate, sample_rate * 0.49);
        let (mut sm_mags, mut mags_settled) = ([0.0_f32; MAX_POLY_PARTIALS], true);
        for (k, p) in low_active.iter().enumerate() {
            let raw_sm = node
                .smoothed_magnitudes
                .get(p.bin)
                .copied()
                .unwrap_or(p.mag);
            let cur_sm = if raw_sm.is_finite() { raw_sm } else { p.mag };
            sm_mags[k] = cur_sm;
            mags_settled &= (p.mag - cur_sm).abs() <= PARTIAL_MAG_EPS;
        }
        let mut active_voices = [0usize; MAX_ADDITIVE_VOICES];
        let mut active_voice_len = 0usize;
        for (v_idx, voice) in node.voices.iter().enumerate() {
            if voice.active {
                active_voices[active_voice_len] = v_idx;
                active_voice_len += 1;
            }
        }
        let mut bank = Self {
            mags_settled,
            has_blur,
            blur,
            shimmer: sanitize_clamped(node.shimmer, 0.0, 1.0, 0.0),
            percussion: sanitize_clamped(node.percussion, 0.0, 1.0, 0.0),
            smooth_alpha: sr_smooth_alpha(sample_rate),
            spread_stereo: sanitize_clamped(node.spread, 0.0, 1.0, 0.0) > 0.0 && chan_count >= 2,
            inv_sr,
            nyquist,
            active_voice_len,
            active_voices,
            sm_mags,
            v_sin: [[0.0; MAX_POLY_PARTIALS]; MAX_ADDITIVE_VOICES],
            v_cos: [[1.0; MAX_POLY_PARTIALS]; MAX_ADDITIVE_VOICES],
            v_rot_sin: [[0.0; MAX_POLY_PARTIALS]; MAX_ADDITIVE_VOICES],
            v_rot_cos: [[1.0; MAX_POLY_PARTIALS]; MAX_ADDITIVE_VOICES],
            v_inc: [[0.0; MAX_POLY_PARTIALS]; MAX_ADDITIVE_VOICES],
            v_ph: [[0.0; MAX_POLY_PARTIALS]; MAX_ADDITIVE_VOICES],
            v_steps: [0; MAX_ADDITIVE_VOICES],
        };
        for &v_idx in &bank.active_voices[..bank.active_voice_len] {
            let v_freq = voice_freqs[v_idx];
            for (k, p) in low_active.iter().enumerate() {
                let raw_ph = node.voices[v_idx].phases[p.bin];
                let ph0 = if raw_ph.is_finite() { raw_ph } else { 0.0 };
                bank.v_ph[v_idx][k] = ph0;
                let f_h = p.harmonic_ratio * v_freq;
                if f_h.is_finite() && f_h > 0.0 && f_h < nyquist {
                    let step_rad = core::f32::consts::TAU * f_h * inv_sr;
                    bank.v_inc[v_idx][k] = step_rad;
                    if !has_blur {
                        let (s0, c0) = unit_phasor_sin_cos(ph0);
                        let (si, ci) = unit_phasor_sin_cos(step_rad);
                        bank.v_sin[v_idx][k] = s0;
                        bank.v_cos[v_idx][k] = c0;
                        bank.v_rot_sin[v_idx][k] = si;
                        bank.v_rot_cos[v_idx][k] = ci;
                    }
                }
            }
        }
        bank
    }

    fn retarget_voice(
        &mut self,
        v_idx: usize,
        v_freq: f32,
        init_phases: &[f32; MAX_POLY_PARTIALS + 1],
        low_active: &[ActivePartial],
    ) {
        self.v_steps[v_idx] = 0;
        for (k, p) in low_active.iter().enumerate() {
            let ph0 = init_phases[p.bin];
            self.v_ph[v_idx][k] = ph0;
            let f_h = p.harmonic_ratio * v_freq;
            if f_h.is_finite() && f_h > 0.0 && f_h < self.nyquist {
                let step_rad = core::f32::consts::TAU * f_h * self.inv_sr;
                self.v_inc[v_idx][k] = step_rad;
                if !self.has_blur {
                    let (s0, c0) = unit_phasor_sin_cos(ph0);
                    let (si, ci) = unit_phasor_sin_cos(step_rad);
                    self.v_sin[v_idx][k] = s0;
                    self.v_cos[v_idx][k] = c0;
                    self.v_rot_sin[v_idx][k] = si;
                    self.v_rot_cos[v_idx][k] = ci;
                }
            } else {
                self.v_sin[v_idx][k] = 0.0;
                self.v_cos[v_idx][k] = 1.0;
                self.v_inc[v_idx][k] = 0.0;
                self.v_rot_sin[v_idx][k] = 0.0;
                self.v_rot_cos[v_idx][k] = 1.0;
            }
        }
    }

    #[inline]
    fn step_sample(
        &mut self,
        low_active: &[ActivePartial],
        partial_gains: &[(f32, f32)],
        voice_amps: &[f32; MAX_ADDITIVE_VOICES],
        voice_perc: &[f32; MAX_ADDITIVE_VOICES],
        mod_phase: f32,
    ) -> (f32, f32) {
        const TAU: f32 = core::f32::consts::TAU;
        let low_len = low_active.len();
        if low_len == 0 {
            return (0.0, 0.0);
        }
        if !self.mags_settled {
            for (k, p) in low_active.iter().enumerate() {
                self.sm_mags[k] += self.smooth_alpha * (p.mag - self.sm_mags[k]);
            }
        }
        let mut sum_s = [0.0_f32; MAX_POLY_PARTIALS];
        let mut perc_s = [0.0_f32; MAX_POLY_PARTIALS];
        let has_perc = self.percussion > 0.0;
        if self.has_blur {
            let mut blur_jits = [0.0_f32; MAX_POLY_PARTIALS];
            for (k, p) in low_active.iter().enumerate() {
                if p.bin > 1 {
                    blur_jits[k] = (self.blur * 0.3)
                        * crate::fast_math::fast_sin(mod_phase * 2.3 + (p.bin as f32) * 1.7);
                }
            }
            for &v_idx in &self.active_voices[..self.active_voice_len] {
                let v_amp = voice_amps[v_idx];
                if v_amp <= 0.0 {
                    continue;
                }
                self.v_steps[v_idx] += 1;
                let v_p_amp = v_amp * voice_perc[v_idx];
                let ph_row = &mut self.v_ph[v_idx][..low_len];
                let inc_row = &self.v_inc[v_idx][..low_len];
                for k in 0..low_len {
                    if inc_row[k] <= 0.0 {
                        continue;
                    }
                    let mut ph = ph_row[k] + inc_row[k];
                    if ph >= TAU {
                        ph -= TAU;
                    }
                    ph_row[k] = ph;
                    let osc_s = crate::fast_math::fast_sin(ph + blur_jits[k]);
                    sum_s[k] = v_amp.fast_mul_add(osc_s, sum_s[k]);
                    if has_perc {
                        perc_s[k] = v_p_amp.fast_mul_add(osc_s, perc_s[k]);
                    }
                }
            }
        } else {
            for &v_idx in &self.active_voices[..self.active_voice_len] {
                let v_amp = voice_amps[v_idx];
                if v_amp <= 0.0 {
                    continue;
                }
                self.v_steps[v_idx] += 1;
                let s_row = &mut self.v_sin[v_idx][..low_len];
                let c_row = &mut self.v_cos[v_idx][..low_len];
                let si_row = &self.v_rot_sin[v_idx][..low_len];
                let ci_row = &self.v_rot_cos[v_idx][..low_len];
                if has_perc {
                    let v_p_amp = v_amp * voice_perc[v_idx];
                    for k in 0..low_len {
                        let (s, c, si, ci) = (s_row[k], c_row[k], si_row[k], ci_row[k]);
                        let next_s = s.fast_mul_add(ci, c * si);
                        let next_c = c.fast_mul_add(ci, -(s * si));
                        s_row[k] = next_s;
                        c_row[k] = next_c;
                        sum_s[k] = v_amp.fast_mul_add(next_s, sum_s[k]);
                        perc_s[k] = v_p_amp.fast_mul_add(next_s, perc_s[k]);
                    }
                } else {
                    for k in 0..low_len {
                        let (s, c, si, ci) = (s_row[k], c_row[k], si_row[k], ci_row[k]);
                        let next_s = s.fast_mul_add(ci, c * si);
                        let next_c = c.fast_mul_add(ci, -(s * si));
                        s_row[k] = next_s;
                        c_row[k] = next_c;
                        sum_s[k] = v_amp.fast_mul_add(next_s, sum_s[k]);
                    }
                }
            }
        }
        let (mut acc_l, mut acc_r) = (0.0_f32, 0.0_f32);
        let has_shimmer = self.shimmer > 0.0;
        for (k, p) in low_active.iter().enumerate() {
            let shim_mod = if has_shimmer && p.bin > 1 {
                (1.0 - self.shimmer * 0.5)
                    + (self.shimmer * 0.5)
                        * crate::fast_math::fast_sin(mod_phase * 0.7 + (p.bin as f32) * 0.7)
            } else {
                1.0
            };
            let perc_weight = if !has_perc {
                0.0
            } else if p.bin == PERC_ODD_BIN {
                self.percussion * PERC_H3_GAIN
            } else if p.bin == PERC_EVEN_BIN {
                self.percussion * PERC_H2_GAIN
            } else {
                0.0
            };
            let val = self.sm_mags[k] * shim_mod * sum_s[k] + perc_weight * perc_s[k];
            if self.spread_stereo && p.bin > 1 {
                let (gl, gr) = partial_gains.get(p.bin).copied().unwrap_or((1.0, 1.0));
                acc_l = val.fast_mul_add(gl, acc_l);
                acc_r = val.fast_mul_add(gr, acc_r);
            } else {
                acc_l += val;
                acc_r += val;
            }
        }
        (acc_l, acc_r)
    }

    fn commit(&self, node: &mut AdditiveNode, low_active: &[ActivePartial]) {
        const TAU: f32 = core::f32::consts::TAU;
        for &v_idx in &self.active_voices[..self.active_voice_len] {
            if self.v_steps[v_idx] == 0 {
                continue;
            }
            let steps_f = self.v_steps[v_idx] as f32;
            let voice = &mut node.voices[v_idx];
            for (k, p) in low_active.iter().enumerate() {
                if self.v_inc[v_idx][k] > 0.0 {
                    voice.phases[p.bin] = if self.has_blur {
                        self.v_ph[v_idx][k]
                    } else {
                        crate::dsp::rem_euclid_f32(
                            voice.phases[p.bin] + steps_f * self.v_inc[v_idx][k],
                            TAU,
                        )
                    };
                }
            }
        }
        for (k, p) in low_active.iter().enumerate() {
            if p.bin < node.smoothed_magnitudes.len() {
                node.smoothed_magnitudes[p.bin] = self.sm_mags[k];
            }
        }
    }
}

impl AdditiveNode {
    fn populate_spread_gains(
        partial_gains: &mut [(f32, f32)],
        active: &[ActivePartial],
        spread: f32,
        chan_count: usize,
    ) {
        const SPREAD_SIDE_SCALE: f32 = 1.68;
        const SPREAD_BASE_WEIGHT: f32 = 0.68;
        const SPREAD_HIGH_WEIGHT: f32 = 0.32;
        const MAX_PARTIAL_SIDE: f32 = 0.96;
        partial_gains.fill((1.0_f32, 1.0_f32));
        if spread > 0.0 && chan_count >= 2 {
            let gains_len = partial_gains.len();
            let span = (MAX_PARTIALS.saturating_sub(2).max(1)) as f32;
            for p in active.iter().filter(|p| p.bin > 1 && p.bin < gains_len) {
                let sign = if p.bin % 2 == 0 { 1.0 } else { -1.0 };
                let norm_h = (((p.bin - 2) as f32) / span).clamp(0.0, 1.0);
                let side = (spread
                    * SPREAD_SIDE_SCALE
                    * (SPREAD_BASE_WEIGHT + SPREAD_HIGH_WEIGHT * norm_h))
                    .min(MAX_PARTIAL_SIDE)
                    * sign;
                partial_gains[p.bin] = (1.0 + side, 1.0 - side);
            }
        }
    }

    fn sync_spectral_params(&mut self, mix_in: Option<f32>, blur_in: Option<f32>) {
        if let Some(mix) = mix_in.filter(|v| v.is_finite()) {
            self.mix = mix.clamp(0.0, 1.0);
        } else if !self.mix.is_finite() {
            self.mix = 1.0;
        }
        if let Some(blur) = blur_in.filter(|v| v.is_finite()) {
            self.blur = blur.clamp(0.0, 1.0);
        } else if !self.blur.is_finite() {
            self.blur = 0.0;
        }
        self.gain = sanitize_clamped(self.gain, 0.0, MAX_ADDITIVE_GAIN, 1.0);
        if !self.freq.is_finite() || self.freq <= 0.0 {
            self.freq = crate::constants::DEFAULT_REFERENCE_FREQUENCY;
        }
        if !self.smoothed_gain.is_finite() {
            self.smoothed_gain = self.gain;
        }
        if !self.smoothed_mix.is_finite() {
            self.smoothed_mix = self.mix;
        }
        if !self.smoothed_voice_norm.is_finite() {
            self.smoothed_voice_norm = 1.0;
        }
        if !self.mod_phase.is_finite() || self.mod_phase < 0.0 {
            self.mod_phase = 0.0;
        }
        let spec = (self.fund, self.partials_count, self.tilt, self.even_odd);
        if spec
            != (
                self.prev_fund,
                self.prev_partials_count,
                self.prev_tilt,
                self.prev_even_odd,
            )
        {
            self.recompute_magnitudes();
            (
                self.prev_fund,
                self.prev_partials_count,
                self.prev_tilt,
                self.prev_even_odd,
            ) = spec;
        }
    }

    fn render_active_slice(
        &mut self,
        raw: &mut [f32],
        (frames, chan_count): (usize, usize),
        sample_rate: f32,
        active: &[ActivePartial],
        rms_norm: f32,
        target_voice_norm: f32,
    ) {
        const MOD_PHASE_PERIOD: f32 = 10.0 * core::f32::consts::TAU;
        let smooth_alpha = sr_smooth_alpha(sample_rate);
        let voice_norm_alpha = (1.0
            - libm::expf(-1.0 / (VOICE_NORM_SMOOTH_TAU_S * sample_rate.max(1.0))))
        .clamp(1.0e-4, 0.5);
        let perc_decay = libm::expf(-1.0 / (PERCUSSION_DECAY_TAU_S * sample_rate.max(1.0)));
        let perc_atk_samples = ((PERC_ATTACK_S * sample_rate.max(1.0)).fast_round() as u16)
            .clamp(MIN_PERC_ATTACK_SAMPLES, MAX_PERC_ATTACK_SAMPLES);
        let (target_gain, target_mix) = (self.gain, self.mix);
        let safe_pitch =
            sanitize_clamped(self.pitch, -MAX_PITCH_OFFSET_ST, MAX_PITCH_OFFSET_ST, 0.0);
        let pitch_ratio = if safe_pitch.abs() > f32::EPSILON {
            crate::fast_math::semitone_ratio(safe_pitch)
        } else {
            1.0
        };
        let mut partial_gains = core::mem::take(&mut self.partial_gains_scratch);
        Self::populate_spread_gains(
            &mut partial_gains,
            active,
            sanitize_clamped(self.spread, 0.0, 1.0, 0.0),
            chan_count,
        );
        let mut voice_freqs: [f32; MAX_ADDITIVE_VOICES] =
            core::array::from_fn(|v_idx| self.voices[v_idx].freq * pitch_ratio);
        let low_count = active
            .partition_point(|p| p.bin <= MAX_POLY_PARTIALS)
            .min(MAX_POLY_PARTIALS);
        let (low_active, high_active) = active.split_at(low_count);
        let mut low_bank =
            LowPartialsBank::new(self, low_active, &voice_freqs, sample_rate, chan_count);
        let mod_inc = core::f32::consts::TAU * low_bank.inv_sr;

        for i in 0..frames {
            self.mod_phase += mod_inc;
            if self.mod_phase >= MOD_PHASE_PERIOD {
                self.mod_phase = crate::dsp::rem_euclid_f32(self.mod_phase, MOD_PHASE_PERIOD);
            }
            self.smoothed_gain += smooth_alpha * (target_gain - self.smoothed_gain);
            self.smoothed_mix += smooth_alpha * (target_mix - self.smoothed_mix);

            let (voice_amps, voice_perc, sum_env) = self.step_voice_envelopes(
                (perc_decay, perc_atk_samples, pitch_ratio),
                &mut voice_freqs,
                &mut low_bank,
                low_active,
            );
            let env_voice_norm = 1.0 / sum_env.max(1.0).fast_sqrt();
            let inst_voice_norm = if sum_env > 1.0 {
                env_voice_norm
            } else {
                target_voice_norm
            };
            self.smoothed_voice_norm +=
                voice_norm_alpha * (inst_voice_norm - self.smoothed_voice_norm);

            let (low_l, low_r) = low_bank.step_sample(
                low_active,
                &partial_gains,
                &voice_amps,
                &voice_perc,
                self.mod_phase,
            );
            let (hi_l, hi_r) = self.step_high_partials_scalar(
                high_active,
                voice_freqs[self.latest_voice_idx],
                voice_amps[self.latest_voice_idx],
                &partial_gains,
                (sample_rate, smooth_alpha),
                chan_count,
            );
            let scale =
                self.smoothed_mix * self.smoothed_gain * rms_norm * self.smoothed_voice_norm;
            let raw_l = (low_l + hi_l) * scale;
            let sample_l = if raw_l.is_finite() { raw_l } else { 0.0 };
            if chan_count == 2 {
                let raw_r = (low_r + hi_r) * scale;
                raw[i * 2] = sample_l;
                raw[i * 2 + 1] = if raw_r.is_finite() { raw_r } else { 0.0 };
            } else {
                raw[i * chan_count..(i + 1) * chan_count].fill(sample_l);
            }
        }

        low_bank.commit(self, low_active);
        self.partial_gains_scratch = partial_gains;
        let copy_bins = (MAX_POLY_PARTIALS + 1).min(self.phases.len());
        self.phases[..copy_bins]
            .copy_from_slice(&self.voices[self.latest_voice_idx].phases[..copy_bins]);
        self.sync_mirrored_voice_state();
    }

    #[inline]
    fn step_voice_envelopes(
        &mut self,
        (perc_decay, perc_atk_samples, pitch_ratio): (f32, u16, f32),
        voice_freqs: &mut [f32; MAX_ADDITIVE_VOICES],
        low_bank: &mut LowPartialsBank,
        low_active: &[ActivePartial],
    ) -> ([f32; MAX_ADDITIVE_VOICES], [f32; MAX_ADDITIVE_VOICES], f32) {
        let mut voice_amps = [0.0_f32; MAX_ADDITIVE_VOICES];
        let mut voice_perc = [0.0_f32; MAX_ADDITIVE_VOICES];
        let mut sum_env = 0.0_f32;
        for (v_idx, voice) in self.voices.iter_mut().enumerate() {
            if !voice.active {
                continue;
            }
            if voice.steal_fade_rem > 0 {
                voice.steal_fade_level = (voice.steal_fade_level - voice.steal_fade_step).max(0.0);
                voice.steal_fade_rem -= 1;
                sum_env += voice.steal_fade_level;
                voice_amps[v_idx] = voice.steal_fade_level;
                voice_perc[v_idx] = voice.perc_env;
                voice.perc_env *= perc_decay;
                if voice.steal_fade_rem == 0 {
                    (voice.freq, voice.velocity) = (voice.pending_freq, voice.pending_velocity);
                    voice.phases = tonewheel_initial_phases(v_idx);
                    voice.env.current_level = 0.0;
                    voice.env.trigger();
                    if voice.pending_release {
                        voice.env.release();
                        voice.pending_release = false;
                    }
                    voice.perc_env = 0.0;
                    voice.perc_attack_rem = perc_atk_samples;
                    voice.perc_attack_step = 1.0 / f32::from(perc_atk_samples.max(1));
                    let new_vf = voice.freq * pitch_ratio;
                    voice_freqs[v_idx] = new_vf;
                    low_bank.retarget_voice(v_idx, new_vf, &voice.phases, low_active);
                }
            } else {
                let env_amp = voice.env.process();
                if voice.env.is_idle() && voice.env.current_level <= PARTIAL_MAG_EPS {
                    voice.active = false;
                    voice.perc_env = 0.0;
                    voice.perc_attack_rem = 0;
                } else {
                    sum_env += env_amp;
                    voice_amps[v_idx] = env_amp * voice.velocity;
                    if voice.perc_attack_rem > 0 {
                        voice.perc_env = (voice.perc_env + voice.perc_attack_step).min(1.0);
                        voice.perc_attack_rem -= 1;
                        voice_perc[v_idx] = voice.perc_env;
                    } else {
                        voice_perc[v_idx] = voice.perc_env;
                        voice.perc_env *= perc_decay;
                    }
                }
            }
        }
        (voice_amps, voice_perc, sum_env)
    }

    fn advance_idle_phases(
        &mut self,
        active: &[ActivePartial],
        frames: usize,
        base_freq: f32,
        inv_sr: f32,
    ) {
        const TAU: f32 = core::f32::consts::TAU;
        let frame_scale = (frames as f32) * TAU * base_freq * inv_sr;
        for p in active {
            let cur_ph = if self.phases[p.bin].is_finite() {
                self.phases[p.bin]
            } else {
                0.0
            };
            let step = frame_scale * p.harmonic_ratio;
            let ph = if step.is_finite() {
                cur_ph + step
            } else {
                cur_ph
            };
            self.phases[p.bin] = if ph >= TAU {
                crate::dsp::rem_euclid_f32(ph, TAU)
            } else {
                ph
            };
        }
    }

    #[must_use]
    fn resolve_voice_norm_and_min_freq(
        &self,
        pitch_ratio: f32,
        base_freq: f32,
    ) -> (usize, f32, f32) {
        const MIN_STEAL_WEIGHT: f32 = 0.10;
        const MIN_RELEASE_WEIGHT: f32 = 0.05;
        let mut active_voice_count = 0usize;
        let mut effective_voices = 0.0_f32;
        let mut min_voice_freq = f32::MAX;
        for v in &*self.voices {
            if v.active
                && (v.steal_fade_rem > 0
                    || !v.env.is_idle()
                    || v.env.current_level > PARTIAL_MAG_EPS)
            {
                active_voice_count += 1;
                effective_voices += if v.steal_fade_rem > 0 {
                    v.steal_fade_level.clamp(MIN_STEAL_WEIGHT, 1.0)
                } else if v.env.state == crate::dsp::EnvelopeState::Release {
                    v.env.current_level.clamp(MIN_RELEASE_WEIGHT, 1.0)
                } else {
                    1.0
                };
                let f = if v.steal_fade_rem > 0 {
                    v.freq.min(v.pending_freq)
                } else {
                    v.freq
                };
                min_voice_freq = min_voice_freq.min(f * pitch_ratio);
            }
        }
        let target_voice_norm = if active_voice_count > 1 {
            1.0 / effective_voices.max(1.0).fast_sqrt()
        } else {
            1.0
        };
        let effective_min_freq = if min_voice_freq < f32::MAX {
            min_voice_freq
        } else {
            base_freq
        };
        (active_voice_count, target_voice_norm, effective_min_freq)
    }

    pub(crate) fn process(
        &mut self,
        inputs: AdditiveNodeInputs,
        outputs: &mut AdditiveNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        const ADDITIVE_NYQUIST_GUARD_RATIO: f32 = 0.49;
        let _guard = crate::dsp::ScopedFlushDenormal::new();
        let sample_rate = crate::fast_math::sample_rate_f32(context.sample_rate).max(1.0);
        let mut audio_out = pool.get_audio_buffer(frames, context.channels);

        if let Some(events) = inputs.midi {
            for &ev in events.as_vec() {
                self.handle_midi_event_impl(ev);
            }
            pool.return_midi_buffer(events);
        }
        self.sync_spectral_params(inputs.mix, inputs.blur);

        let mut block_midi = core::mem::take(&mut self.block_midi_scratch);
        self.partition_pending_midi(frames, &mut block_midi);
        self.sync_legacy_env_and_params(!block_midi.is_empty(), sample_rate);

        let inv_sr = 1.0 / sample_rate;
        let nyquist = sample_rate * ADDITIVE_NYQUIST_GUARD_RATIO;
        let safe_pitch =
            sanitize_clamped(self.pitch, -MAX_PITCH_OFFSET_ST, MAX_PITCH_OFFSET_ST, 0.0);
        let pitch_ratio = if safe_pitch.abs() > f32::EPSILON {
            crate::fast_math::semitone_ratio(safe_pitch)
        } else {
            1.0
        };
        if self.phases.len() < BINS {
            self.phases.resize(BINS, 0.0);
        }

        let chan_count = audio_out.channels.max(1);
        let mut active_partials = core::mem::take(&mut self.active_partials_scratch);
        let mut any_rendered_active = false;

        for slice in crate::dsp::sub_block_slicer::SubBlockSlicer::new(&block_midi, frames) {
            let was_idle = self.active_sounding_voice_count() == 0
                && self.env.state == crate::dsp::EnvelopeState::Idle;
            if !slice.events_at_start.is_empty() {
                self.dispatch_midi_slice(slice.events_at_start, sample_rate);
            }
            if slice.is_empty() {
                continue;
            }
            let base_freq = self.freq * pitch_ratio;
            let (active_voice_count, target_voice_norm, effective_min_freq) =
                self.resolve_voice_norm_and_min_freq(pitch_ratio, base_freq);
            if !self.smoother_initialized {
                (
                    self.smoothed_gain,
                    self.smoothed_mix,
                    self.smoothed_voice_norm,
                ) = (self.gain, self.mix, target_voice_norm);
                let copy_len = self.smoothed_magnitudes.len().min(self.magnitudes.len());
                self.smoothed_magnitudes[..copy_len].copy_from_slice(&self.magnitudes[..copy_len]);
                self.smoother_initialized = true;
            } else if was_idle && active_voice_count > 0 {
                self.smoothed_voice_norm = target_voice_norm;
            }

            let (num_active, rms_norm) =
                self.collect_active_partials(&mut active_partials, effective_min_freq, nyquist);
            let active = &active_partials[..num_active];
            let sample_start = slice.start_frame * chan_count;
            let sample_end = slice.end_frame * chan_count;

            if active_voice_count == 0 {
                self.advance_idle_phases(active, slice.len(), base_freq, inv_sr);
                if any_rendered_active {
                    let raw = audio_out.as_raw_mut();
                    let clamp_end = sample_end.min(raw.len());
                    if sample_start < clamp_end {
                        raw[sample_start..clamp_end].fill(0.0);
                    }
                }
            } else {
                if !any_rendered_active {
                    if sample_start > 0 {
                        let raw = audio_out.as_raw_mut();
                        let clamp_prefix = sample_start.min(raw.len());
                        raw[..clamp_prefix].fill(0.0);
                    }
                    any_rendered_active = true;
                }
                let raw = audio_out.as_raw_mut();
                let clamp_end = sample_end.min(raw.len());
                if sample_start < clamp_end {
                    let slice_frames = (clamp_end - sample_start) / chan_count;
                    self.render_active_slice(
                        &mut raw[sample_start..clamp_end],
                        (slice_frames, chan_count),
                        sample_rate,
                        active,
                        rms_norm,
                        target_voice_norm,
                    );
                }
            }
        }

        if !any_rendered_active {
            audio_out.make_silent();
        }
        self.active_partials_scratch = active_partials;
        self.block_midi_scratch = block_midi;
        outputs.set_out(audio_out, pool);
    }
}
