//! 2048-point STFT Phase Vocoder with Laroche & Dolson Identity Phase Locking (`Complex` mode).
//!
//! Uses a pre-allocated 2048-point radix-2 Cooley-Tukey FFT (`PV_HOP_SIZE = 512`, $4\times$ overlap),
//! spectral-peak region-of-influence phase locking, and spectral-flux transient phase resets.

use alloc::{vec, vec::Vec};

use crate::{
    fast_math::ext::MissingFloatExt,
    modules::warp::{WarpKernel, complex_pro::apply_formant_preservation_to_spectrum},
};

/// STFT FFT frame size in samples.
pub const PV_FFT_SIZE: usize = 2048;
/// STFT synthesis hop size in samples ($4\times$ overlap).
pub const PV_HOP_SIZE: usize = 512;
/// Number of non-negative frequency bins ($N / 2 + 1$).
pub const PV_NUM_BINS: usize = PV_FFT_SIZE / 2 + 1;

const PV_RING_SIZE: usize = 65536;
const PV_RING_MASK: usize = PV_RING_SIZE - 1;
const MAX_SUB_CHUNK: usize = 4096;

/// Spectral flux ratio threshold for percussive transient phase reset.
const TRANSIENT_FLUX_RATIO: f32 = 2.5;
const MIN_TRANSIENT_FLUX: f32 = 2.0;
const FLUX_AVG_DECAY: f32 = 0.85;

const MIN_TIME_RATIO: f32 = 0.1;
const MAX_TIME_RATIO: f32 = 10.0;
const MIN_PITCH_RATIO: f32 = 0.125;
const MAX_PITCH_RATIO: f32 = 8.0;

/// Wraps an angle in radians into the principal branch `[-\pi, +\pi)`.
#[inline]
#[must_use]
pub fn wrap_phase_pi(angle: f32) -> f32 {
    let tau = core::f32::consts::TAU;
    let pi = core::f32::consts::PI;
    MissingFloatExt::rem_euclid(angle + pi, tau) - pi
}

/// Complex polyphonic phase vocoder warp kernel with Identity Phase Locking (IPL) and peak tracking.
#[derive(Debug, Clone)]
pub struct ComplexPolyphonicPhaseVocoderKernel {
    pub window: Vec<f32>,
    pub bit_rev: Vec<usize>,
    pub twiddle_re: Vec<f32>,
    pub twiddle_im: Vec<f32>,
    pub input_ring: Vec<f32>,
    pub input_write: usize,
    pub total_input_written: usize,
    pub ana_pos: f64,
    pub synth_accum: Vec<f32>,
    pub window_sq_accum: Vec<f32>,
    pub synth_write: usize,
    pub stretched_ring: Vec<f32>,
    pub stretched_write: usize,
    pub total_stretched_written: usize,
    pub resampler_read_pos: f64,
    pub fft_re: Vec<f32>,
    pub fft_im: Vec<f32>,
    pub mag: Vec<f32>,
    pub prev_mag: Vec<f32>,
    pub ana_phase: Vec<f32>,
    pub prev_ana_phase: Vec<f32>,
    pub syn_phase: Vec<f32>,
    pub synth_mag: Vec<f32>,
    pub spectral_env: Vec<f32>,
    pub env_scratch: Vec<f32>,
    pub peak_bins: Vec<usize>,
    pub flux_avg: f32,
    pub is_first_frame: bool,
    pub formant_preserve_amount: f32,
    pub enable_texture_floor: bool,
    pub tones_mode: bool,
}

impl Default for ComplexPolyphonicPhaseVocoderKernel {
    fn default() -> Self {
        Self::new()
    }
}

/// Zero-allocation in-place 2048-point radix-2 Cooley-Tukey FFT/IFFT shared with cepstral liftering.
pub(crate) fn run_radix2_fft_2048(
    fft_re: &mut [f32],
    fft_im: &mut [f32],
    bit_rev: &[usize],
    twiddle_re: &[f32],
    twiddle_im: &[f32],
    inverse: bool,
) {
    for (i, &j) in bit_rev.iter().enumerate().take(PV_FFT_SIZE) {
        if i < j {
            fft_re.swap(i, j);
            fft_im.swap(i, j);
        }
    }
    let sign = if inverse { -1.0f32 } else { 1.0f32 };
    let mut len = 2usize;
    while len <= PV_FFT_SIZE {
        let half = len / 2;
        let step = PV_FFT_SIZE / len;
        let mut base = 0usize;
        while base < PV_FFT_SIZE {
            for k in 0..half {
                let tw_idx = k * step;
                let w_re = twiddle_re[tw_idx];
                let w_im = twiddle_im[tw_idx] * sign;
                let even_idx = base + k;
                let odd_idx = even_idx + half;
                let o_re = fft_re[odd_idx];
                let o_im = fft_im[odd_idx];
                let t_re = w_re * o_re - w_im * o_im;
                let t_im = w_re * o_im + w_im * o_re;
                let e_re = fft_re[even_idx];
                let e_im = fft_im[even_idx];
                fft_re[even_idx] = e_re + t_re;
                fft_im[even_idx] = e_im + t_im;
                fft_re[odd_idx] = e_re - t_re;
                fft_im[odd_idx] = e_im - t_im;
            }
            base += len;
        }
        len <<= 1;
    }
    if inverse {
        let inv_n = 1.0 / (PV_FFT_SIZE as f32);
        for i in 0..PV_FFT_SIZE {
            fft_re[i] *= inv_n;
            fft_im[i] *= inv_n;
        }
    }
}

#[inline]
fn sample_ring_at(ring: &[f32], total_written: usize, abs_idx: isize) -> f32 {
    if total_written == 0 {
        return 0.0;
    }
    let max_idx = (total_written - 1) as isize;
    let min_idx = (total_written.saturating_sub(PV_RING_SIZE)) as isize;
    ring[(abs_idx.clamp(min_idx, max_idx) as usize) & PV_RING_MASK]
}

#[inline]
fn hermite_read_ring(ring: &[f32], total_written: usize, pos: f64) -> f32 {
    let floor_pos = libm::floor(pos);
    let frac = (pos - floor_pos) as f32;
    let idx1 = floor_pos as isize;
    let y0 = sample_ring_at(ring, total_written, idx1 - 1);
    let y1 = sample_ring_at(ring, total_written, idx1);
    let y2 = sample_ring_at(ring, total_written, idx1 + 1);
    let y3 = sample_ring_at(ring, total_written, idx1 + 2);
    let c0 = y1;
    let c1 = 0.5 * (y2 - y0);
    let c2 = y0 - 2.5 * y1 + 2.0 * y2 - 0.5 * y3;
    let c3 = 0.5 * (y3 - y0) + 1.5 * (y1 - y2);
    ((c3 * frac + c2) * frac + c1) * frac + c0
}

impl ComplexPolyphonicPhaseVocoderKernel {
    /// Creates a new pre-allocated 2048-point `ComplexPolyphonicPhaseVocoderKernel`.
    #[must_use]
    pub fn new() -> Self {
        let mut window = vec![0.0f32; PV_FFT_SIZE];
        for (n, w) in window.iter_mut().enumerate() {
            let theta = (n as f32) / (PV_FFT_SIZE as f32);
            *w = 0.5 - 0.5 * libm::cosf(core::f32::consts::TAU * theta);
        }
        let bits = PV_FFT_SIZE.trailing_zeros() as usize;
        let mut bit_rev = vec![0usize; PV_FFT_SIZE];
        for (i, slot) in bit_rev.iter_mut().enumerate() {
            *slot = i.reverse_bits() >> (usize::BITS as usize - bits);
        }
        let half = PV_FFT_SIZE / 2;
        let mut twiddle_re = vec![0.0f32; half];
        let mut twiddle_im = vec![0.0f32; half];
        for k in 0..half {
            let angle = -core::f32::consts::TAU * (k as f32) / (PV_FFT_SIZE as f32);
            twiddle_re[k] = libm::cosf(angle);
            twiddle_im[k] = libm::sinf(angle);
        }

        Self {
            window,
            bit_rev,
            twiddle_re,
            twiddle_im,
            input_ring: vec![0.0; PV_RING_SIZE],
            input_write: 0,
            total_input_written: 0,
            ana_pos: 0.0,
            synth_accum: vec![0.0; PV_RING_SIZE],
            window_sq_accum: vec![0.0; PV_RING_SIZE],
            synth_write: 0,
            stretched_ring: vec![0.0; PV_RING_SIZE],
            stretched_write: 0,
            total_stretched_written: 0,
            resampler_read_pos: 0.0,
            fft_re: vec![0.0; PV_FFT_SIZE],
            fft_im: vec![0.0; PV_FFT_SIZE],
            mag: vec![0.0; PV_NUM_BINS],
            prev_mag: vec![0.0; PV_NUM_BINS],
            ana_phase: vec![0.0; PV_NUM_BINS],
            prev_ana_phase: vec![0.0; PV_NUM_BINS],
            syn_phase: vec![0.0; PV_NUM_BINS],
            synth_mag: vec![0.0; PV_NUM_BINS],
            spectral_env: vec![0.0; PV_NUM_BINS],
            env_scratch: vec![0.0; PV_NUM_BINS],
            peak_bins: Vec::with_capacity(PV_NUM_BINS),
            flux_avg: 0.0,
            is_first_frame: true,
            formant_preserve_amount: 1.0,
            enable_texture_floor: false,
            tones_mode: false,
        }
    }

    #[inline]
    fn hermite_read_input(&self, pos: f64) -> f32 {
        hermite_read_ring(&self.input_ring, self.total_input_written, pos)
    }

    #[inline]
    fn hermite_read_stretched(&self, pos: f64) -> f32 {
        hermite_read_ring(&self.stretched_ring, self.total_stretched_written, pos)
    }

    /// Executes an in-place 2048-point radix-2 Cooley-Tukey FFT or IFFT with zero heap allocations.
    fn run_fft_2048(&mut self, inverse: bool) {
        run_radix2_fft_2048(
            &mut self.fft_re,
            &mut self.fft_im,
            &self.bit_rev,
            &self.twiddle_re,
            &self.twiddle_im,
            inverse,
        );
    }

    /// Processes a single 2048-sample STFT frame with Laroche & Dolson Identity Phase Locking.
    fn process_stft_frame(&mut self, analysis_hop: f64, pitch_ratio: f32, formant_preserve: bool) {
        let ha = (analysis_hop as f32).max(1.0);
        let hs = PV_HOP_SIZE as f32;
        let omega_bin = core::f32::consts::TAU / (PV_FFT_SIZE as f32);

        for n in 0..PV_FFT_SIZE {
            let sample_pos = self.ana_pos + (n as f64);
            self.fft_re[n] = self.hermite_read_input(sample_pos) * self.window[n];
            self.fft_im[n] = 0.0;
        }

        self.run_fft_2048(false);

        let mut spectral_flux = 0.0f32;
        for k in 0..PV_NUM_BINS {
            let re = self.fft_re[k];
            let im = self.fft_im[k];
            let m = libm::hypotf(re, im);
            let p = libm::atan2f(im, re);
            self.mag[k] = m;
            self.ana_phase[k] = p;
            let diff = m - self.prev_mag[k];
            if diff > 0.0 {
                spectral_flux += diff;
            }
        }

        let is_transient = !self.tones_mode
            && !self.is_first_frame
            && spectral_flux > self.flux_avg * TRANSIENT_FLUX_RATIO
            && spectral_flux > MIN_TRANSIENT_FLUX;
        self.flux_avg = FLUX_AVG_DECAY * self.flux_avg + (1.0 - FLUX_AVG_DECAY) * spectral_flux;

        if self.is_first_frame || is_transient {
            self.syn_phase.copy_from_slice(&self.ana_phase);
            self.is_first_frame = false;
        } else {
            self.peak_bins.clear();
            for k in 1..(PV_NUM_BINS - 1) {
                if self.mag[k] > self.mag[k - 1] && self.mag[k] >= self.mag[k + 1] {
                    self.peak_bins.push(k);
                }
            }

            if self.peak_bins.is_empty() {
                for k in 0..PV_NUM_BINS {
                    let expected = omega_bin * (k as f32) * ha;
                    let delta =
                        wrap_phase_pi(self.ana_phase[k] - self.prev_ana_phase[k] - expected);
                    let true_freq = omega_bin * (k as f32) + delta / ha;
                    self.syn_phase[k] = wrap_phase_pi(self.syn_phase[k] + true_freq * hs);
                }
            } else {
                let num_peaks = self.peak_bins.len();
                for p_idx in 0..num_peaks {
                    let k_peak = self.peak_bins[p_idx];
                    let k_left = if p_idx == 0 {
                        0
                    } else {
                        usize::midpoint(self.peak_bins[p_idx - 1], k_peak) + 1
                    };
                    let k_right = if p_idx + 1 == num_peaks {
                        PV_NUM_BINS - 1
                    } else {
                        usize::midpoint(k_peak, self.peak_bins[p_idx + 1])
                    };

                    let expected = omega_bin * (k_peak as f32) * ha;
                    let delta = wrap_phase_pi(
                        self.ana_phase[k_peak] - self.prev_ana_phase[k_peak] - expected,
                    );
                    let true_freq = omega_bin * (k_peak as f32) + delta / ha;
                    let peak_syn_phase = wrap_phase_pi(self.syn_phase[k_peak] + true_freq * hs);
                    let peak_ana_phase = self.ana_phase[k_peak];

                    // Laroche & Dolson Identity Phase Locking across region of influence
                    for m in k_left..=k_right {
                        if self.enable_texture_floor && m.abs_diff(k_peak) > 2 {
                            self.syn_phase[m] =
                                wrap_phase_pi(self.syn_phase[m] + omega_bin * (m as f32) * hs);
                        } else {
                            self.syn_phase[m] = wrap_phase_pi(
                                peak_syn_phase + (self.ana_phase[m] - peak_ana_phase),
                            );
                        }
                    }
                }
            }
        }

        self.prev_ana_phase.copy_from_slice(&self.ana_phase);
        self.prev_mag.copy_from_slice(&self.mag);

        if formant_preserve && (pitch_ratio - 1.0).abs() > 1e-3 {
            let bit_rev = &self.bit_rev;
            let tw_re = &self.twiddle_re;
            let tw_im = &self.twiddle_im;
            crate::modules::warp::complex_pro::extract_cepstral_spectral_envelope_with_fft(
                &self.mag,
                &mut self.spectral_env,
                &mut self.env_scratch,
                &mut self.fft_re,
                &mut self.fft_im,
                |re, im, inverse| run_radix2_fft_2048(re, im, bit_rev, tw_re, tw_im, inverse),
            );
            apply_formant_preservation_to_spectrum(
                &self.mag,
                &self.spectral_env,
                &mut self.synth_mag,
                pitch_ratio,
                self.formant_preserve_amount,
                self.enable_texture_floor,
            );
        } else {
            self.synth_mag.copy_from_slice(&self.mag);
        }

        for k in 0..PV_NUM_BINS {
            let m = self.synth_mag[k];
            let p = self.syn_phase[k];
            self.fft_re[k] = m * libm::cosf(p);
            self.fft_im[k] = m * libm::sinf(p);
        }
        for k in 1..(PV_NUM_BINS - 1) {
            let mirror = PV_FFT_SIZE - k;
            self.fft_re[mirror] = self.fft_re[k];
            self.fft_im[mirror] = -self.fft_im[k];
        }

        self.run_fft_2048(true);

        for n in 0..PV_FFT_SIZE {
            let pos = (self.synth_write + n) & PV_RING_MASK;
            let w = self.window[n];
            self.synth_accum[pos] += self.fft_re[n] * w;
            self.window_sq_accum[pos] += w * w;
        }

        for n in 0..PV_HOP_SIZE {
            let pos = (self.synth_write + n) & PV_RING_MASK;
            let norm = self.window_sq_accum[pos].max(0.15);
            let sample = self.synth_accum[pos] / norm;
            self.synth_accum[pos] = 0.0;
            self.window_sq_accum[pos] = 0.0;

            self.stretched_ring[self.stretched_write] =
                if sample.is_finite() { sample } else { 0.0 };
            self.stretched_write = (self.stretched_write + 1) & PV_RING_MASK;
            self.total_stretched_written += 1;
        }

        self.synth_write = (self.synth_write + PV_HOP_SIZE) & PV_RING_MASK;
        self.ana_pos += analysis_hop;
    }

    fn process_sub_chunk(
        &mut self,
        input: &[f32],
        output: &mut [f32],
        time_ratio: f32,
        pitch_ratio: f32,
        formant_preserve: bool,
    ) {
        let len = output.len();
        if len == 0 {
            return;
        }

        for &sample in input {
            let s = if sample.is_finite() { sample } else { 0.0 };
            self.input_ring[self.input_write] = s;
            self.input_write = (self.input_write + 1) & PV_RING_MASK;
            self.total_input_written += 1;
        }

        let time_ratio = time_ratio.clamp(MIN_TIME_RATIO, MAX_TIME_RATIO);
        let pitch_ratio = pitch_ratio.clamp(MIN_PITCH_RATIO, MAX_PITCH_RATIO);
        let stft_stretch = (time_ratio * pitch_ratio).clamp(0.05, 32.0);
        let analysis_hop = (PV_HOP_SIZE as f64) / f64::from(stft_stretch);

        let needed_stretched =
            (self.resampler_read_pos + (len as f64) * f64::from(pitch_ratio) + 8.0) as usize;
        while self.total_stretched_written < needed_stretched {
            let max_ana_start = self.total_input_written.saturating_sub(PV_FFT_SIZE) as f64;
            if self.ana_pos > max_ana_start {
                self.ana_pos = max_ana_start;
            }
            self.process_stft_frame(analysis_hop, pitch_ratio, formant_preserve);
        }

        let max_stretched = self.total_stretched_written.saturating_sub(3).max(1) as f64;
        for out_slot in output.iter_mut() {
            *out_slot = self.hermite_read_stretched(self.resampler_read_pos);
            self.resampler_read_pos =
                (self.resampler_read_pos + f64::from(pitch_ratio)).min(max_stretched);
        }
    }
}

impl WarpKernel for ComplexPolyphonicPhaseVocoderKernel {
    fn reset(&mut self) {
        self.input_ring.fill(0.0);
        self.input_write = 0;
        self.total_input_written = 0;
        self.ana_pos = 0.0;
        self.synth_accum.fill(0.0);
        self.window_sq_accum.fill(0.0);
        self.synth_write = 0;
        self.stretched_ring.fill(0.0);
        self.stretched_write = 0;
        self.total_stretched_written = 0;
        self.resampler_read_pos = 0.0;
        self.prev_mag.fill(0.0);
        self.prev_ana_phase.fill(0.0);
        self.syn_phase.fill(0.0);
        self.peak_bins.clear();
        self.flux_avg = 0.0;
        self.is_first_frame = true;
    }

    fn process_block(
        &mut self,
        input: &[f32],
        output: &mut [f32],
        (time_ratio_start, time_ratio_end): (f32, f32),
        (pitch_ratio_start, pitch_ratio_end): (f32, f32),
        formant_preserve: bool,
    ) {
        let total_len = output.len();
        if total_len == 0 {
            return;
        }
        let mut offset = 0;
        while offset < total_len {
            let chunk_len = (total_len - offset).min(MAX_SUB_CHUNK);
            let in_start = (offset * input.len()) / total_len;
            let in_end =
                (((offset + chunk_len) * input.len()).div_ceil(total_len)).min(input.len());
            let in_slice = if in_start < in_end {
                &input[in_start..in_end]
            } else {
                &[]
            };
            let t_mid = (offset as f32 + 0.5 * chunk_len as f32) / (total_len as f32);
            let avg_tr = time_ratio_start + t_mid * (time_ratio_end - time_ratio_start);
            let avg_pr = pitch_ratio_start + t_mid * (pitch_ratio_end - pitch_ratio_start);

            self.process_sub_chunk(
                in_slice,
                &mut output[offset..(offset + chunk_len)],
                avg_tr,
                avg_pr,
                formant_preserve,
            );
            offset += chunk_len;
        }
    }
}
