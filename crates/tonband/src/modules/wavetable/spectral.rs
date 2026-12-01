use alloc::{boxed::Box, vec};
use core::f32::consts::PI;

use num_complex::Complex;

use super::{
    FFT_NUM_BINS, MAGNITUDE_EPSILON, MORPH_CACHE_THRESHOLD, NUM_TABLES, TABLE_SIZE, WavetableNode,
};
use crate::{
    dsp::{
        hermite_interp,
        microfft_wrapper::{Fft2048, FftImpl},
    },
    fast_math::FastMathExt,
};

/// Highest harmonic bin index in a 2048-point real wavetable frame (`N/2 - 1 = 1023`).
pub(super) const MAX_SPECTRAL_HARMONICS: usize = TABLE_SIZE / 2 - 1;
/// Highest harmonic count eligible for settled 2048-point IFFT + 4-point Hermite playback.
pub(super) const SETTLED_IFFT_MAX_HARMONIC: usize = MAX_SPECTRAL_HARMONICS;
/// Harmonic energy threshold (`-100 dB`) above `f32` FFT roundoff used to detect active bandwidth.
const ACTIVE_HARMONIC_THRESHOLD: f32 = 1e-5;
/// Nyquist guard factor (`0.98 * nyquist = 0.49 * sample_rate`) for band-limited harmonic truncation.
const NYQUIST_HARMONIC_GUARD: f32 = 0.98;
/// Spectral morph threshold above which full spectral magnitude/phase interpolation is active.
const FULL_SPECTRAL_BLEND_THRESHOLD: f32 = 0.999;
/// Minimum spectral blend epsilon for settled cache invalidation.
const BLEND_CACHE_EPSILON: f32 = 1e-5;
/// Power-of-two harmonic cadence (`16`) at which the `f32` phasor recurrence renormalizes its radius.
const PHASOR_RENORM_MASK: usize = 15;
/// Newton-Raphson inverse-radius constants (`0.5 * (3.0 - r^2)`) keeping unit-circle drift `< 1e-6`.
const PHASOR_RENORM_HALF: f32 = 0.5;
const PHASOR_RENORM_THREE: f32 = 3.0;

#[derive(Clone, Copy)]
pub(super) struct WaveSampleQuery<'a> {
    pub(super) nyquist: f32,
    pub(super) morph: f32,
    pub(super) current_data: Option<&'a [f32]>,
    pub(super) table_size: usize,
    pub(super) num_tables: usize,
    pub(super) use_spectral: bool,
    pub(super) allow_settled_frame: bool,
}

pub struct Wavetables {
    pub(super) data: Box<[[f32; TABLE_SIZE]]>,
}

impl core::fmt::Debug for Wavetables {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "Wavetables(...)")
    }
}

impl Default for Wavetables {
    fn default() -> Self {
        const BUILTIN_MAX_HARMONIC: usize = TABLE_SIZE / 8;
        const SINE_RMS: f32 = core::f32::consts::FRAC_1_SQRT_2;
        const SAW_TARGET_RMS: f32 = 0.544;
        const PULSE_TARGET_RMS: f32 = 0.548;
        const VOCAL_TARGET_RMS: f32 = 0.420;
        const PULSE_DUTY: f32 = 0.36;
        const MIN_PULSE_HARMONIC_FLOOR: f32 = 0.28;
        const INV_SCHROEDER_SPAN: f32 = PI / (BUILTIN_MAX_HARMONIC as f32);

        fn synthesize_harmonic_frame(
            amps: &[f32; BUILTIN_MAX_HARMONIC],
            target_rms: f32,
            fft_buf: &mut [Complex<f32>; TABLE_SIZE],
            out_frame: &mut [f32; TABLE_SIZE],
        ) {
            fft_buf.fill(Complex::new(0.0, 0.0));
            let half_n = 0.5 * (TABLE_SIZE as f32);
            for (idx, &amp) in amps.iter().enumerate() {
                let k = idx + 1;
                let h_offset = idx as f32;
                let phi = INV_SCHROEDER_SPAN * h_offset * h_offset;
                let (sin_phi, cos_phi) = crate::fast_math::sincos_exact_f32(phi);
                let scale = half_n * amp;
                let re = scale * sin_phi;
                let im = -scale * cos_phi;
                fft_buf[k] = Complex::new(re, im);
                fft_buf[TABLE_SIZE - k] = Complex::new(re, -im);
            }
            Fft2048::inverse(fft_buf);
            let inv_n = 1.0 / (TABLE_SIZE as f32);
            let mut sum_sq = 0.0_f32;
            for (dst, c) in out_frame.iter_mut().zip(fft_buf.iter()) {
                let s = c.re;
                *dst = s;
                sum_sq += s * s;
            }
            let rms = (sum_sq * inv_n).fast_sqrt();
            if rms > MAGNITUDE_EPSILON {
                let scale = target_rms / rms;
                for s in out_frame.iter_mut() {
                    *s *= scale;
                }
            }
        }

        // Build directly on the heap via `vec!` to avoid materializing a large
        // fixed-size array on the stack:
        //   Frame 0 (0.00): Pure fundamental sine
        //   Frame 1 (0.33): Full-bandwidth 256-harmonic natural `1/k` saw (`h1..h256`)
        //   Frame 2 (0.67): Full-bandwidth formant-sculpted asymmetric pulse (`h1..h256`)
        //   Frame 3 (1.00): Full-bandwidth vocal singer's-formant spectral frame (`h1..h256`)
        let mut data = vec![[0.0; TABLE_SIZE]; NUM_TABLES].into_boxed_slice();
        let mut fft_buf = Box::new([Complex::new(0.0, 0.0); TABLE_SIZE]);
        let mut amps = [0.0_f32; BUILTIN_MAX_HARMONIC];

        // Frame 0 (`morph = 0.0`): pure fundamental sine.
        amps[0] = 1.0;
        synthesize_harmonic_frame(&amps, SINE_RMS, &mut fft_buf, &mut data[0]);

        // Frame 1 (`morph = 0.333`): full-bandwidth 256-harmonic natural `1/k` sawtooth.
        for (idx, slot) in amps.iter_mut().enumerate() {
            let k = (idx + 1) as f32;
            *slot = 1.0 / k;
        }
        synthesize_harmonic_frame(&amps, SAW_TARGET_RMS, &mut fft_buf, &mut data[1]);

        // Frame 2 (`morph = 0.667`): formant-sculpted asymmetric pulse with full-bandwidth air.
        for (idx, slot) in amps.iter_mut().enumerate() {
            let k = (idx + 1) as f32;
            let pulse_env = crate::fast_math::fast_sin(PI * k * PULSE_DUTY)
                .abs()
                .max(MIN_PULSE_HARMONIC_FLOOR);
            let d1 = (k - 10.0) * 0.20;
            let d2 = (k - 28.0) * 0.10;
            let formant_lift = 1.0 + 0.45 / (1.0 + d1 * d1) + 0.35 / (1.0 + d2 * d2);
            *slot = (pulse_env * formant_lift) / k;
        }
        synthesize_harmonic_frame(&amps, PULSE_TARGET_RMS, &mut fft_buf, &mut data[2]);

        // Frame 3 (`morph = 1.0`): vocal vowel + singer's-formant harmonic cluster (`~2.8-3.4 kHz`) + air.
        for (idx, slot) in amps.iter_mut().enumerate() {
            let k = (idx + 1) as f32;
            let d1 = (k - 3.0) * 0.625;
            let d2 = (k - 12.0) * 0.25;
            let d3 = (k - 24.0) * (1.0 / 7.5);
            let vocal_lift = 1.0
                + 1.25 / (1.0 + d1 * d1)
                + 1.65 / (1.0 + d2 * d2)
                + 0.90 / (1.0 + d3 * d3)
                + 0.85 * (k * (1.0 / 48.0)).min(3.0);
            *slot = vocal_lift / k;
        }
        synthesize_harmonic_frame(&amps, VOCAL_TARGET_RMS, &mut fft_buf, &mut data[3]);

        Self { data }
    }
}

/// Interpolates between two phase angles, taking the shorter arc.
#[must_use]
pub(super) fn lerp_phase(a: f32, b: f32, t: f32) -> f32 {
    let two_pi = 2.0 * PI;
    let diff = b - a;
    let wrapped = crate::dsp::rem_euclid_f32(diff + PI, two_pi) - PI;
    a + wrapped * t
}

/// Renders a single sample from polar `(magnitudes, phases)` spectral arrays using additive synthesis.
///
/// Kept for direct unit-test verification; the `WavetableNode` hot path uses precomputed Cartesian
/// `(cached_spec_re, cached_spec_im)` and settled IFFT frames to avoid per-sample `sincosf`.
#[cfg(test)]
#[must_use]
pub(super) fn render_spectral_sample(
    magnitudes: &[f32],
    phases: &[f32],
    phase: f32,
    max_harmonic: usize,
) -> f32 {
    let limit = max_harmonic
        .min(magnitudes.len().min(phases.len()).saturating_sub(1))
        .min(MAX_SPECTRAL_HARMONICS);
    if limit == 0 {
        return 0.0;
    }
    let theta = core::f32::consts::TAU * phase;
    let (s1, c1) = crate::fast_math::sincos_exact_f32(theta);
    let mut ck = 1.0_f32;
    let mut sk = 0.0_f32;
    let mut sample = 0.0_f32;
    for k in 1..=limit {
        let next_ck = ck * c1 - sk * s1;
        let next_sk = sk * c1 + ck * s1;
        ck = next_ck;
        sk = next_sk;
        if (k & PHASOR_RENORM_MASK) == 0 {
            let inv_r = PHASOR_RENORM_HALF * (PHASOR_RENORM_THREE - (ck * ck + sk * sk));
            ck *= inv_r;
            sk *= inv_r;
        }
        let mag = magnitudes[k];
        if mag > MAGNITUDE_EPSILON {
            let (sp, cp) = crate::fast_math::sincos_exact_f32(phases[k]);
            sample += mag * (ck * cp - sk * sp);
        }
    }
    sample
}

const NYQUIST_TAPER_MIN_LIMIT: usize = 8;
const NYQUIST_TAPER_START_NUM: usize = 7;
const NYQUIST_TAPER_START_DEN: usize = 8;

#[inline]
#[must_use]
fn nyquist_gibbs_taper(k: usize, limit: usize) -> f32 {
    if limit < NYQUIST_TAPER_MIN_LIMIT {
        return 1.0;
    }
    let taper_start = (limit * NYQUIST_TAPER_START_NUM) / NYQUIST_TAPER_START_DEN;
    if k <= taper_start {
        return 1.0;
    }
    let span = (limit - taper_start + 1) as f32;
    let pos = (k - taper_start) as f32;
    f32::midpoint(1.0, crate::fast_math::fast_cos(PI * pos / span))
}

/// Renders a band-limited sample from Cartesian Fourier series coefficients `(re_coeffs[k], im_coeffs[k])`
/// up to `max_harmonic` via pure `f32` complex phasor recurrence (`O(max_harmonic)`, zero `f64`, zero trig inside the loop).
#[must_use]
pub(super) fn render_complex_harmonics_sample(
    re_coeffs: &[f32],
    im_coeffs: &[f32],
    phase: f32,
    max_harmonic: usize,
) -> f32 {
    let limit = max_harmonic
        .min(re_coeffs.len().min(im_coeffs.len()).saturating_sub(1))
        .min(MAX_SPECTRAL_HARMONICS);
    if limit == 0 {
        return 0.0;
    }
    let theta = core::f32::consts::TAU * phase;
    let (s1, c1) = crate::fast_math::sincos_exact_f32(theta);
    let mut ck = 1.0_f32;
    let mut sk = 0.0_f32;
    let mut sample = *re_coeffs.first().unwrap_or(&0.0);
    for k in 1..=limit {
        let next_ck = ck * c1 - sk * s1;
        let next_sk = sk * c1 + ck * s1;
        ck = next_ck;
        sk = next_sk;
        if (k & PHASOR_RENORM_MASK) == 0 {
            let inv_r = PHASOR_RENORM_HALF * (PHASOR_RENORM_THREE - (ck * ck + sk * sk));
            ck *= inv_r;
            sk *= inv_r;
        }
        let re = re_coeffs[k];
        let im = im_coeffs[k];
        if re.abs() > MAGNITUDE_EPSILON || im.abs() > MAGNITUDE_EPSILON {
            let w = nyquist_gibbs_taper(k, limit);
            sample += w * (re * ck - im * sk);
        }
    }
    sample
}

#[inline]
#[must_use]
pub(super) fn compute_max_harmonic(nyquist: f32, voice_freq: f32) -> usize {
    ((nyquist * NYQUIST_HARMONIC_GUARD) / voice_freq.abs().max(1.0)).fast_floor() as usize
}

#[inline]
#[must_use]
fn sample_single_frame_hermite(frame: &[f32], phase: f32) -> f32 {
    let len = frame.len();
    if len == 0 {
        return 0.0;
    }
    let pos = phase * (len as f32);
    let idx0 = (pos as usize) % len;
    let idx1 = if idx0 + 1 >= len { 0 } else { idx0 + 1 };
    let idx_m1 = if idx0 == 0 { len - 1 } else { idx0 - 1 };
    let idx2 = if idx0 + 2 >= len {
        idx0 + 2 - len
    } else {
        idx0 + 2
    };
    let frac = pos - pos.fast_floor();
    hermite_interp(frame[idx_m1], frame[idx0], frame[idx1], frame[idx2], frac)
}

/// Maximum per-block morph excursion eligible for cached IFFT frame synthesis (excludes audio-rate morph FM).
const MAX_SLOW_MORPH_BLOCK_SPAN: f32 = 0.025;
/// Maximum harmonic-limit excursion across a slice eligible for settled IFFT playback.
const MAX_SETTLED_HARMONIC_SPAN: usize = 2;

/// Returns `true` when `morph` is static or slowly modulated (such as an LFO or envelope)
/// so refreshing the 2048-point IFFT frame at `MORPH_CACHE_THRESHOLD` amortizes cleanly.
#[inline]
#[must_use]
pub(super) fn is_param_slow_in_block(
    morph: &crate::graph::param::Param<'_>,
    frames: usize,
) -> bool {
    if morph.is_constant() || frames <= 1 {
        return true;
    }
    let m0 = morph.at(0).clamp(0.0, 1.0);
    let m_mid = morph.at(frames / 2).clamp(0.0, 1.0);
    let m_end = morph.at(frames - 1).clamp(0.0, 1.0);
    let lo = m0.min(m_mid).min(m_end);
    let hi = m0.max(m_mid).max(m_end);
    (hi - lo) <= MAX_SLOW_MORPH_BLOCK_SPAN
}

impl WavetableNode {
    /// Copies frame data into a pre-allocated complex FFT buffer, zero-padding if needed.
    pub(super) fn load_fft_buffer(buf: &mut [Complex<f32>], frame: &[f32]) {
        let fft_size = buf.len();
        let len = frame.len().min(fft_size);
        for (i, &val) in frame.iter().enumerate().take(len) {
            buf[i] = Complex::new(val, 0.0);
        }
        for item in buf.iter_mut().skip(len) {
            *item = Complex::new(0.0, 0.0);
        }
    }

    /// Runs FFT (when `run_fft` is true) and precomputes Cartesian linear coefficients and,
    /// when `need_polar` is true, polar `(cached_magnitudes, cached_phases)` and spectral
    /// `(cached_spec_re, cached_spec_im)` caches up to the active harmonic bandwidth.
    pub(super) fn finalize_spectral_cache(
        &mut self,
        morph: f32,
        t: f32,
        run_fft: bool,
        need_polar: bool,
    ) {
        if !run_fft
            && (!need_polar || self.cached_polar_valid)
            && (morph - self.cached_morph_pos).abs() < MORPH_CACHE_THRESHOLD
        {
            return;
        }
        self.cached_morph_pos = morph;
        self.settled_max_harmonic = usize::MAX;
        self.cached_polar_valid = need_polar;

        let fft_size = Fft2048::SIZE;
        let inv_fft = 1.0 / (fft_size as f32);
        let two_inv_fft = 2.0 * inv_fft;
        let half_fft = fft_size / 2;
        let max_bin = half_fft
            .min(self.cached_spec_re.len().saturating_sub(1))
            .min(self.cached_spec_im.len().saturating_sub(1))
            .min(self.cached_lin_re.len().saturating_sub(1))
            .min(self.cached_lin_im.len().saturating_sub(1));

        if run_fft {
            Fft2048::forward(&mut self.fft_buf_a);
            Fft2048::forward(&mut self.fft_buf_b);
            let mut highest_nz = 0usize;
            for k in (1..=max_bin.min(MAX_SPECTRAL_HARMONICS)).rev() {
                let a = self.fft_buf_a[k];
                let b = self.fft_buf_b[k];
                let amp_bound = (a.re.abs() + a.im.abs() + b.re.abs() + b.im.abs()) * two_inv_fft;
                if amp_bound > ACTIVE_HARMONIC_THRESHOLD {
                    highest_nz = k;
                    break;
                }
            }
            self.cached_pair_max_harmonic = highest_nz;
            let clear_start = highest_nz + 1;
            if clear_start <= max_bin {
                self.cached_lin_re[clear_start..=max_bin].fill(0.0);
                self.cached_lin_im[clear_start..=max_bin].fill(0.0);
                self.cached_spec_re[clear_start..=max_bin].fill(0.0);
                self.cached_spec_im[clear_start..=max_bin].fill(0.0);
                if clear_start < self.cached_magnitudes.len() {
                    let end = (max_bin + 1).min(self.cached_magnitudes.len());
                    self.cached_magnitudes[clear_start..end].fill(0.0);
                }
                if clear_start < self.cached_phases.len() {
                    let end = (max_bin + 1).min(self.cached_phases.len());
                    self.cached_phases[clear_start..end].fill(0.0);
                }
            }
        }

        let active_end = self.cached_pair_max_harmonic.min(max_bin);
        let one_minus_t = 1.0 - t;
        for k in 0..=active_end {
            let a = self.fft_buf_a[k];
            let b = self.fft_buf_b[k];
            let norm = if k == 0 || k == half_fft {
                inv_fft
            } else {
                two_inv_fft
            };
            self.cached_lin_re[k] = (a.re * one_minus_t + b.re * t) * norm;
            self.cached_lin_im[k] = (a.im * one_minus_t + b.im * t) * norm;
            if need_polar {
                let mag_a = libm::sqrtf(a.re * a.re + a.im * a.im) * norm;
                let mag_b = libm::sqrtf(b.re * b.re + b.im * b.im) * norm;
                let phase_a = libm::atan2f(a.im, a.re);
                let phase_b = libm::atan2f(b.im, b.re);
                let mag = mag_a * one_minus_t + mag_b * t;
                let ph = lerp_phase(phase_a, phase_b, t);
                if k < self.cached_magnitudes.len() {
                    self.cached_magnitudes[k] = mag;
                }
                if k < self.cached_phases.len() {
                    self.cached_phases[k] = ph;
                }
                if k == 0 {
                    self.cached_spec_re[0] = 0.0;
                    self.cached_spec_im[0] = 0.0;
                } else {
                    let (sp, cp) = crate::fast_math::sincos_exact_f32(ph);
                    self.cached_spec_re[k] = mag * cp;
                    self.cached_spec_im[k] = mag * sp;
                }
            }
        }
    }

    /// Refreshes the spectral morph cache for a normalized `morph` position (`[0.0, 0.999]`).
    pub(super) fn refresh_spectral_cache_for_morph(
        &mut self,
        morph: f32,
        table_size: usize,
        num_tables: usize,
        need_polar: bool,
    ) {
        if self.fft_buf_a.len() != FFT_NUM_BINS
            || self.fft_buf_b.len() != FFT_NUM_BINS
            || self.cached_lin_re.len() != FFT_NUM_BINS
            || self.cached_lin_im.len() != FFT_NUM_BINS
        {
            return;
        }
        let m = morph.clamp(0.0, 0.999);
        let custom_ptr = self
            .custom_table
            .as_ref()
            .map_or(0, |arc| alloc::sync::Arc::as_ptr(arc) as usize);
        let ptr_changed = custom_ptr != self.cached_custom_ptr;
        if !ptr_changed
            && (!need_polar || self.cached_polar_valid)
            && (m - self.cached_morph_pos).abs() < MORPH_CACHE_THRESHOLD
        {
            return;
        }
        let m_scaled = m * (num_tables - 1) as f32;
        let frame_a_idx = m_scaled as usize;
        let frame_b_idx = (frame_a_idx + 1).min(num_tables.saturating_sub(1));
        let t = m_scaled - frame_a_idx as f32;

        let need_fft = ptr_changed || self.cached_frame_pair != (frame_a_idx, frame_b_idx);
        if need_fft {
            self.cached_custom_ptr = custom_ptr;
            if ptr_changed {
                self.cached_morph_pos = -1.0;
            }
            self.cached_frame_pair = (frame_a_idx, frame_b_idx);
            if let Some(ref mf) = self.multi_frame {
                let fa = frame_a_idx.min(mf.num_frames.saturating_sub(1));
                let fb = frame_b_idx.min(mf.num_frames.saturating_sub(1));
                Self::load_fft_buffer(&mut self.fft_buf_a, &mf.frames[fa]);
                Self::load_fft_buffer(&mut self.fft_buf_b, &mf.frames[fb]);
            } else if let Some(ct) = &self.custom_table {
                let start_a = frame_a_idx * table_size;
                let start_b = frame_b_idx * table_size;
                let end_a = (start_a + table_size).min(ct.len());
                let end_b = (start_b + table_size).min(ct.len());
                Self::load_fft_buffer(&mut self.fft_buf_a, &ct[start_a..end_a]);
                Self::load_fft_buffer(&mut self.fft_buf_b, &ct[start_b..end_b]);
            } else {
                let max_t = self.tables.data.len().saturating_sub(1);
                Self::load_fft_buffer(
                    &mut self.fft_buf_a,
                    &self.tables.data[frame_a_idx.min(max_t)],
                );
                Self::load_fft_buffer(
                    &mut self.fft_buf_b,
                    &self.tables.data[frame_b_idx.min(max_t)],
                );
            }
        }
        self.finalize_spectral_cache(m, t, need_fft, need_polar);
    }

    /// Synthesizes a settled 2048-point band-limited wavetable frame via `Fft2048::inverse`
    /// whenever `(cached_morph_pos, spectral_blend, max_harmonic)` changes, using pre-allocated buffers.
    pub(super) fn refresh_settled_bandlimited_frame(&mut self, max_harmonic: usize, blend: f32) {
        let limit = max_harmonic.min(MAX_SPECTRAL_HARMONICS);
        if self.settled_max_harmonic == limit
            && (self.settled_morph_pos - self.cached_morph_pos).abs() < BLEND_CACHE_EPSILON
            && (self.settled_spectral_blend - blend).abs() < BLEND_CACHE_EPSILON
        {
            return;
        }
        if self.ifft_scratch.len() != FFT_NUM_BINS || self.settled_wave_frame.len() != TABLE_SIZE {
            return;
        }

        self.ifft_scratch.fill(Complex::new(0.0, 0.0));
        let n_f32 = FFT_NUM_BINS as f32;
        let half_n = n_f32 * 0.5;
        let one_minus_b = 1.0 - blend;

        let dc = self.cached_lin_re[0] * one_minus_b;
        self.ifft_scratch[0] = Complex::new(dc * n_f32, 0.0);

        for k in 1..=limit {
            let w = nyquist_gibbs_taper(k, limit) * half_n;
            let re = self.cached_lin_re[k] * one_minus_b + self.cached_spec_re[k] * blend;
            let im = self.cached_lin_im[k] * one_minus_b + self.cached_spec_im[k] * blend;
            self.ifft_scratch[k] = Complex::new(re * w, im * w);
            self.ifft_scratch[FFT_NUM_BINS - k] = Complex::new(re * w, -im * w);
        }

        Fft2048::inverse(&mut self.ifft_scratch);
        for (dst, src) in self
            .settled_wave_frame
            .iter_mut()
            .zip(self.ifft_scratch.iter())
        {
            *dst = src.re;
        }
        self.settled_max_harmonic = limit;
        self.settled_morph_pos = self.cached_morph_pos;
        self.settled_spectral_blend = blend;
    }

    pub(super) fn update_settled_frame_flag(
        &mut self,
        slice_cfg: &mut super::WavetableSliceConfig,
        freq_param: &crate::graph::param::Param<'_>,
        frame_range: core::ops::Range<usize>,
    ) {
        slice_cfg.allow_settled_frame = false;
        let Some(effective_blend) = slice_cfg.settled_blend else {
            return;
        };
        let base_top = self.highest_active_freq() * slice_cfg.pitch_ratio;
        let top_voice_freq = if freq_param.is_constant() || frame_range.is_empty() {
            base_top * slice_cfg.max_unison_ratio
        } else {
            let start = frame_range.start;
            let last = frame_range.end.saturating_sub(1);
            let mid = usize::midpoint(start, last);
            let f0 = (base_top + freq_param.at(start)).abs() * slice_cfg.max_unison_ratio;
            let fm = (base_top + freq_param.at(mid)).abs() * slice_cfg.max_unison_ratio;
            let f1 = (base_top + freq_param.at(last)).abs() * slice_cfg.max_unison_ratio;
            let h0 = compute_max_harmonic(slice_cfg.nyquist, f0).min(self.cached_pair_max_harmonic);
            let hm = compute_max_harmonic(slice_cfg.nyquist, fm).min(self.cached_pair_max_harmonic);
            let h1 = compute_max_harmonic(slice_cfg.nyquist, f1).min(self.cached_pair_max_harmonic);
            let h_min = h0.min(hm).min(h1);
            let h_max = h0.max(hm).max(h1);
            if h_max.saturating_sub(h_min) > MAX_SETTLED_HARMONIC_SPAN {
                return;
            }
            f0.max(fm).max(f1)
        };
        let raw_max_h = compute_max_harmonic(slice_cfg.nyquist, top_voice_freq);
        if !slice_cfg.use_spectral && raw_max_h >= self.cached_pair_max_harmonic {
            return;
        }
        let effective_h = raw_max_h.min(self.cached_pair_max_harmonic);
        if (1..=SETTLED_IFFT_MAX_HARMONIC).contains(&effective_h) {
            self.refresh_settled_bandlimited_frame(effective_h, effective_blend);
            slice_cfg.allow_settled_frame = true;
        }
    }

    pub(super) fn maybe_refresh_morph_in_slice(
        &mut self,
        m: f32,
        freq: f32,
        cfg: &super::WavetableSliceConfig,
    ) {
        if cfg.table_size == TABLE_SIZE
            && (m - self.cached_morph_pos).abs() >= MORPH_CACHE_THRESHOLD
        {
            let m_scaled = m * (cfg.num_tables.saturating_sub(1)) as f32;
            let fa = m_scaled as usize;
            let fb = (fa + 1).min(cfg.num_tables.saturating_sub(1));
            let pair_changed = self.cached_frame_pair != (fa, fb);
            let top_f = (self.highest_active_freq() * cfg.pitch_ratio).max(freq.abs())
                * cfg.max_unison_ratio;
            let raw_max_h = compute_max_harmonic(cfg.nyquist, top_f);
            if cfg.use_spectral || pair_changed || raw_max_h < self.cached_pair_max_harmonic {
                self.refresh_spectral_cache_for_morph(
                    m,
                    cfg.table_size,
                    cfg.num_tables,
                    cfg.use_spectral,
                );
                if cfg.allow_settled_frame
                    && let Some(blend) = cfg.settled_blend
                {
                    let effective_h = raw_max_h.min(self.cached_pair_max_harmonic);
                    if (cfg.use_spectral || raw_max_h < self.cached_pair_max_harmonic)
                        && (1..=SETTLED_IFFT_MAX_HARMONIC).contains(&effective_h)
                    {
                        self.refresh_settled_bandlimited_frame(effective_h, blend);
                    }
                }
            }
        }
    }

    /// Updates the spectral cache by FFT-ing two adjacent frames directly (test helper).
    #[cfg(test)]
    pub(super) fn update_spectral_cache(
        &mut self,
        morph: f32,
        frame_a: &[f32],
        frame_b: &[f32],
        t: f32,
    ) {
        if (morph - self.cached_morph_pos).abs() < MORPH_CACHE_THRESHOLD {
            return;
        }
        Self::load_fft_buffer(&mut self.fft_buf_a, frame_a);
        Self::load_fft_buffer(&mut self.fft_buf_b, frame_b);
        self.finalize_spectral_cache(morph, t, true, true);
    }

    /// Samples using hermite interpolation at the node's primary phase.
    #[cfg(test)]
    pub(crate) fn sample_linear(
        &self,
        morph: f32,
        current_data: Option<&[f32]>,
        table_size: usize,
        num_tables: usize,
    ) -> f32 {
        self.sample_linear_at_phase(self.phase, morph, current_data, table_size, num_tables)
    }

    /// Samples a single voice at `phase`, anti-aliasing harmonics above Nyquist.
    #[inline]
    pub(super) fn sample_wave_at_phase(
        &self,
        phase: f32,
        voice_freq: f32,
        q: WaveSampleQuery<'_>,
    ) -> f32 {
        if q.table_size == TABLE_SIZE {
            let max_harmonic = compute_max_harmonic(q.nyquist, voice_freq);
            if max_harmonic == 0 {
                return 0.0;
            }
            // Fast path: when linear morph is active and every non-zero harmonic in the
            // cached wavetable pair sits below Nyquist, 4-point Hermite table lookup is
            // mathematically alias-free and O(1).
            if self.cached_lin_re.is_empty()
                || (!q.use_spectral && max_harmonic >= self.cached_pair_max_harmonic)
            {
                return self.sample_linear_at_phase(
                    phase,
                    q.morph,
                    q.current_data,
                    q.table_size,
                    q.num_tables,
                );
            }
            if q.use_spectral && self.cached_spec_re.is_empty() {
                return self.sample_linear_at_phase(
                    phase,
                    q.morph,
                    q.current_data,
                    q.table_size,
                    q.num_tables,
                );
            }
            if q.allow_settled_frame
                && self.settled_max_harmonic <= max_harmonic
                && self.settled_max_harmonic <= SETTLED_IFFT_MAX_HARMONIC
                && self.settled_wave_frame.len() == TABLE_SIZE
            {
                return sample_single_frame_hermite(&self.settled_wave_frame, phase);
            }
            let effective_harmonic = max_harmonic.min(self.cached_pair_max_harmonic);
            if q.use_spectral {
                let spectral_val = render_complex_harmonics_sample(
                    &self.cached_spec_re,
                    &self.cached_spec_im,
                    phase,
                    effective_harmonic,
                );
                if self.spectral_morph_amount >= FULL_SPECTRAL_BLEND_THRESHOLD {
                    spectral_val
                } else {
                    let linear_val = if max_harmonic < self.cached_pair_max_harmonic {
                        render_complex_harmonics_sample(
                            &self.cached_lin_re,
                            &self.cached_lin_im,
                            phase,
                            effective_harmonic,
                        )
                    } else {
                        self.sample_linear_at_phase(
                            phase,
                            q.morph,
                            q.current_data,
                            q.table_size,
                            q.num_tables,
                        )
                    };
                    let blend = self.spectral_morph_amount;
                    linear_val * (1.0 - blend) + spectral_val * blend
                }
            } else if max_harmonic < self.cached_pair_max_harmonic {
                render_complex_harmonics_sample(
                    &self.cached_lin_re,
                    &self.cached_lin_im,
                    phase,
                    effective_harmonic,
                )
            } else {
                self.sample_linear_at_phase(
                    phase,
                    q.morph,
                    q.current_data,
                    q.table_size,
                    q.num_tables,
                )
            }
        } else {
            self.sample_linear_at_phase(phase, q.morph, q.current_data, q.table_size, q.num_tables)
        }
    }

    /// Samples using hermite interpolation at a given normalized phase.
    pub(super) fn sample_linear_at_phase(
        &self,
        phase: f32,
        morph: f32,
        current_data: Option<&[f32]>,
        table_size: usize,
        num_tables: usize,
    ) -> f32 {
        if table_size == 0 || num_tables == 0 {
            return 0.0;
        }
        let table_len_f = table_size as f32;
        let pos = phase * table_len_f;
        let idx0 = (pos as usize) % table_size;
        let idx1 = if idx0 + 1 >= table_size { 0 } else { idx0 + 1 };
        let idx_minus1 = if idx0 == 0 { table_size - 1 } else { idx0 - 1 };
        let idx2 = if idx0 + 2 >= table_size {
            idx0 + 2 - table_size
        } else {
            idx0 + 2
        };
        let frac = pos - pos.fast_floor();
        let m_scaled = morph * (num_tables - 1) as f32;
        let t_idx0 = m_scaled as usize;
        let t_idx1 = core::cmp::Ord::min(t_idx0 + 1, num_tables.saturating_sub(1));
        let t_frac = m_scaled - t_idx0 as f32;

        let sample_slice = |s: &[f32]| -> f32 {
            if s.is_empty() {
                return 0.0;
            }
            let l = s.len();
            hermite_interp(
                s[idx_minus1 % l],
                s[idx0 % l],
                s[idx1 % l],
                s[idx2 % l],
                frac,
            )
        };
        let (val0, val1) = if let Some(ct) = current_data {
            if ct.is_empty() {
                return 0.0;
            }
            let s0 = &ct[(t_idx0 * table_size).min(ct.len())..];
            let s1 = &ct[(t_idx1 * table_size).min(ct.len())..];
            (sample_slice(s0), sample_slice(s1))
        } else {
            let max_t = self.tables.data.len().saturating_sub(1);
            let s0 = &self.tables.data[t_idx0.min(max_t)];
            let s1 = &self.tables.data[t_idx1.min(max_t)];
            (sample_slice(s0), sample_slice(s1))
        };
        val0 + t_frac * (val1 - val0)
    }
}
