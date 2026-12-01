use alloc::{boxed::Box, vec, vec::Vec};

use audio_engine_macros::audio_node;

use crate::{
    dsp::microfft_wrapper::{Complex, Fft4096, FftImpl},
    graph::{AudioBufferExt, AudioBufferPool, ProcessContext},
};

/// Number of FIR taps. Must be odd for Type I linear-phase filter.
/// 2047 taps gives ~21.3 ms latency at 48 kHz and resolves narrow low/mid bells down to 100 Hz.
pub const FIR_TAPS: usize = 2047;
/// Centre tap index (`(FIR_TAPS - 1) / 2 = 1023`).
pub const FIR_CENTRE: usize = (FIR_TAPS - 1) / 2;
/// SIMD vector width for folded Type-I symmetric FIR dot products.
#[cfg(feature = "simd")]
const FOLDED_SIMD_WIDTH: usize = 8;
/// Zero-padded folded tap count (`1024 = 128 * 8`) for tail-free unrolled SIMD loops.
#[cfg(feature = "simd")]
const FOLDED_PADDED_LEN: usize = (FIR_CENTRE + FOLDED_SIMD_WIDTH - 1) & !(FOLDED_SIMD_WIDTH - 1);
/// Number of `f32x8` vectors covering the `1023` symmetric tap pairs (`128`).
#[cfg(feature = "simd")]
const FOLDED_VEC_COUNT: usize = FOLDED_PADDED_LEN / FOLDED_SIMD_WIDTH;
/// Maximum frame chunk processed per 8-phase aligned SIMD pass.
#[cfg(feature = "simd")]
const MAX_SIMD_CHUNK: usize = 512;
/// Number of historical samples preceding a chunk (`FIR_TAPS - 1 = 2046`).
#[cfg(feature = "simd")]
const LIN_HIST_PREFIX: usize = FIR_TAPS - 1;
/// Linearized block history + chunk buffer length (`2046 + 512 + 8 = 2566`).
#[cfg(feature = "simd")]
const LIN_BUF_LEN: usize = LIN_HIST_PREFIX + MAX_SIMD_CHUNK + FOLDED_SIMD_WIDTH;
/// Length in `f32x8` vectors of each alignment phase slice (`320`).
#[cfg(feature = "simd")]
const PHASE_VEC_LEN: usize = (LIN_HIST_PREFIX + MAX_SIMD_CHUNK) / FOLDED_SIMD_WIDTH + 1;
/// Double-mirrored delay ring length (`2 * FIR_TAPS`) providing branch-free contiguous windows.
const MIRROR_HISTORY_LEN: usize = FIR_TAPS * 2;
/// Gain threshold (dB) within which all 4 bands are considered flat (`0.0 dB`).
const FLAT_GAIN_TOL_DB: f32 = 1.0e-4;
/// FFT grid size used for frequency-sampling the 4-band cascade magnitude response.
const KERNEL_FFT_SIZE: usize = 4096;
/// Butterworth shelf Q (`1 / sqrt(2)`), matching [`EqNode`](super::eq::EqNode).
const SHELF_Q: f64 = core::f64::consts::FRAC_1_SQRT_2;
/// Maximum supported channels for pre-allocated history buffers.
const MAX_CHANNELS: usize = 16;
/// Number of raw control parameters that configure the 4 EQ bands.
const EQ_PARAM_COUNT: usize = 10;

#[cfg(feature = "simd")]
struct SimdChannelPhaseScratch {
    lin_fwd: Vec<f32>,
    lin_rev: Vec<f32>,
    fwd_phases: [Vec<wide::f32x8>; FOLDED_SIMD_WIDTH],
    rev_phases: [Vec<wide::f32x8>; FOLDED_SIMD_WIDTH],
}

#[cfg(feature = "simd")]
impl SimdChannelPhaseScratch {
    fn new() -> Self {
        Self {
            lin_fwd: vec![0.0; LIN_BUF_LEN],
            lin_rev: vec![0.0; LIN_BUF_LEN],
            fwd_phases: core::array::from_fn(|_| vec![wide::f32x8::ZERO; PHASE_VEC_LEN]),
            rev_phases: core::array::from_fn(|_| vec![wide::f32x8::ZERO; PHASE_VEC_LEN]),
        }
    }

    #[inline]
    fn prepare(
        &mut self,
        fwd_hist: &mut [f32],
        rev_hist: &mut [f32],
        wp_ref: &mut usize,
        chunk_len: usize,
    ) {
        let wp0 = *wp_ref;
        self.lin_fwd[..LIN_HIST_PREFIX]
            .copy_from_slice(&fwd_hist[wp0 + 1..wp0 + 1 + LIN_HIST_PREFIX]);
        let total_lin = LIN_HIST_PREFIX + chunk_len;
        self.lin_fwd[total_lin..total_lin + FOLDED_SIMD_WIDTH].fill(0.0);
        for k in 0..total_lin {
            self.lin_rev[k] = self.lin_fwd[total_lin - 1 - k];
        }
        self.lin_rev[total_lin..total_lin + FOLDED_SIMD_WIDTH].fill(0.0);
        for p in 0..FOLDED_SIMD_WIDTH {
            // SAFETY: `p + total_lin <= 7 + 2558 = 2565 < LIN_BUF_LEN (2566)` and
            // `total_lin <= 2558 < PHASE_VEC_LEN * 8 (2560)`.
            unsafe {
                core::ptr::copy_nonoverlapping(
                    self.lin_fwd.as_ptr().add(p),
                    self.fwd_phases[p].as_mut_ptr().cast::<f32>(),
                    total_lin,
                );
                core::ptr::copy_nonoverlapping(
                    self.lin_rev.as_ptr().add(p),
                    self.rev_phases[p].as_mut_ptr().cast::<f32>(),
                    total_lin,
                );
            }
        }
        let mut wp = wp0;
        for i in 0..chunk_len {
            let s = self.lin_fwd[LIN_HIST_PREFIX + i];
            let rp = FIR_TAPS - 1 - wp;
            fwd_hist[wp] = s;
            fwd_hist[wp + FIR_TAPS] = s;
            rev_hist[rp] = s;
            rev_hist[rp + FIR_TAPS] = s;
            wp = if wp + 1 >= FIR_TAPS { 0 } else { wp + 1 };
        }
        *wp_ref = wp;
    }
}

#[cfg(feature = "simd")]
struct SimdBlockScratch {
    left: SimdChannelPhaseScratch,
    right: SimdChannelPhaseScratch,
    mono_win: [Vec<wide::f32x8>; 2],
}

#[cfg(feature = "simd")]
impl SimdBlockScratch {
    fn new_boxed() -> Box<Self> {
        Box::new(Self {
            left: SimdChannelPhaseScratch::new(),
            right: SimdChannelPhaseScratch::new(),
            mono_win: core::array::from_fn(|_| vec![wide::f32x8::ZERO; FOLDED_VEC_COUNT]),
        })
    }
}

/// Grouped parameters for the 4-band linear-phase EQ.
#[derive(Debug, Clone, Copy, PartialEq)]
struct EqBandParams {
    low_freq: f32,
    low_gain_db: f32,
    peak1_freq: f32,
    peak1_gain_db: f32,
    peak1_q: f32,
    peak2_freq: f32,
    peak2_gain_db: f32,
    peak2_q: f32,
    high_freq: f32,
    high_gain_db: f32,
}

impl EqBandParams {
    /// Interpret a raw parameter snapshot (in control-input order).
    const fn from_snapshot(p: &[f32; EQ_PARAM_COUNT]) -> Self {
        Self {
            low_freq: p[0],
            low_gain_db: p[1],
            peak1_freq: p[2],
            peak1_gain_db: p[3],
            peak1_q: p[4],
            peak2_freq: p[5],
            peak2_gain_db: p[6],
            peak2_q: p[7],
            high_freq: p[8],
            high_gain_db: p[9],
        }
    }

    #[inline]
    #[must_use]
    const fn is_flat(self) -> bool {
        self.low_gain_db.abs() <= FLAT_GAIN_TOL_DB
            && self.peak1_gain_db.abs() <= FLAT_GAIN_TOL_DB
            && self.peak2_gain_db.abs() <= FLAT_GAIN_TOL_DB
            && self.high_gain_db.abs() <= FLAT_GAIN_TOL_DB
    }

    /// Flatten back to a raw parameter snapshot (in control-input order).
    #[cfg(test)]
    const fn to_snapshot(self) -> [f32; EQ_PARAM_COUNT] {
        [
            self.low_freq,
            self.low_gain_db,
            self.peak1_freq,
            self.peak1_gain_db,
            self.peak1_q,
            self.peak2_freq,
            self.peak2_gain_db,
            self.peak2_q,
            self.high_freq,
            self.high_gain_db,
        ]
    }
}

/// A linear-phase 4-band parametric equalizer for mastering.
///
/// Uses Type-I symmetric FIR filters so group delay is constant across all frequencies
/// (`FIR_CENTRE = 1023` samples), accelerated via dual mirrored contiguous history buffers
/// and folded `f32x8` SIMD dot products with a pure-delay fast path at `0.0 dB`.
#[audio_node]
#[node(
    name = "LinearPhaseEq",
    doc = "docs/modules/linear_phase_eq.md",
    bypassable
)]
#[inputs(
    r#in(Audio, required, doc = "Audio In"),
    low_freq(Control, default = 100.0, min = 20.0, max = 1000.0, unit = "Hz",
             label = "Low Shelf Freq", doc = "Low Shelf Freq"),
    low_gain(Control, default = 0.0, min = -24.0, max = 24.0, unit = "dB",
             label = "Low Shelf Gain", doc = "Low Shelf Gain"),
    peak1_freq(Control, default = 500.0, min = 100.0, max = 5000.0, unit = "Hz",
               label = "Peak 1 Freq", doc = "Peak 1 Freq"),
    peak1_gain(Control, default = 0.0, min = -24.0, max = 24.0, unit = "dB",
               label = "Peak 1 Gain", doc = "Peak 1 Gain"),
    peak1_q(Control, default = 1.0, min = 0.1, max = 10.0,
            label = "Peak 1 Q", doc = "Peak 1 Q"),
    peak2_freq(Control, default = 2000.0, min = 500.0, max = 10000.0, unit = "Hz",
               label = "Peak 2 Freq", doc = "Peak 2 Freq"),
    peak2_gain(Control, default = 0.0, min = -24.0, max = 24.0, unit = "dB",
               label = "Peak 2 Gain", doc = "Peak 2 Gain"),
    peak2_q(Control, default = 1.0, min = 0.1, max = 10.0,
            label = "Peak 2 Q", doc = "Peak 2 Q"),
    high_freq(Control, default = 5000.0, min = 1000.0, max = 20000.0, unit = "Hz",
              label = "High Shelf Freq", doc = "High Shelf Freq"),
    high_gain(Control, default = 0.0, min = -24.0, max = 24.0, unit = "dB",
              label = "High Shelf Gain", doc = "High Shelf Gain")
)]
#[outputs(out(Audio, required, doc = "Audio Out"))]
pub struct LinearPhaseEqNode {
    /// The combined FIR kernel for all 4 bands.
    kernel: Box<[f32; FIR_TAPS]>,
    /// Previous FIR kernel for smooth crossfading across parameter changes.
    prev_kernel: Box<[f32; FIR_TAPS]>,
    /// Packed `f32x8` vectors for `kernel[0..FIR_CENTRE]` (padded with `0.0` at index `1023`).
    #[cfg(feature = "simd")]
    folded_kernel: Vec<wide::f32x8>,
    /// Packed `f32x8` vectors for `prev_kernel[0..FIR_CENTRE]` during crossfades.
    #[cfg(feature = "simd")]
    prev_folded_kernel: Vec<wide::f32x8>,
    /// Pre-allocated scratch for blended `f32x8` kernel vectors during crossfades.
    #[cfg(feature = "simd")]
    blended_folded_scratch: Vec<wide::f32x8>,
    /// Pre-allocated 8-phase aligned block scratch for zero-alloc SIMD convolution.
    #[cfg(feature = "simd")]
    simd_scratch: Box<SimdBlockScratch>,
    /// Whether the active kernel is a flat unity impulse (`0 dB` across all 4 bands).
    is_flat: bool,
    /// Whether `prev_kernel` was a flat unity impulse.
    prev_is_flat: bool,
    /// Crossfade progress in `[0.0, 1.0]` when kernel changes after initialization.
    xfade_pos: f32,
    kernel_initialized: bool,
    /// Per-channel forward mirrored history buffers (`2 * FIR_TAPS` floats per channel).
    history: Vec<Vec<f32>>,
    /// Per-channel reverse mirrored history buffers (`2 * FIR_TAPS` floats per channel).
    rev_history: Vec<Vec<f32>>,
    /// Per-channel write position in `0..FIR_TAPS`.
    write_pos: Vec<usize>,
    /// Cached parameter snapshot used to detect when recalculation is needed.
    cached_params: [f32; EQ_PARAM_COUNT],
    /// Cached sample rate.
    cached_sample_rate: f32,
    /// Pre-allocated 4096-point FFT scratch buffer for zero-allocation kernel rebuilds.
    fft_scratch: Vec<Complex<f32>>,
}

impl core::fmt::Debug for LinearPhaseEqNode {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("LinearPhaseEqNode")
            .field("low_freq", &self.low_freq)
            .field("low_gain", &self.low_gain)
            .field("peak1_freq", &self.peak1_freq)
            .field("peak1_gain", &self.peak1_gain)
            .field("peak1_q", &self.peak1_q)
            .field("peak2_freq", &self.peak2_freq)
            .field("peak2_gain", &self.peak2_gain)
            .field("peak2_q", &self.peak2_q)
            .field("high_freq", &self.high_freq)
            .field("high_gain", &self.high_gain)
            .finish_non_exhaustive()
    }
}

impl Default for LinearPhaseEqNode {
    fn default() -> Self {
        let mut kernel = Box::new([0.0f32; FIR_TAPS]);
        kernel[FIR_CENTRE] = 1.0;
        let prev_kernel = kernel.clone();
        Self {
            low_freq: 100.0,
            low_gain: 0.0,
            peak1_freq: 500.0,
            peak1_gain: 0.0,
            peak1_q: 1.0,
            peak2_freq: 2000.0,
            peak2_gain: 0.0,
            peak2_q: 1.0,
            high_freq: 5000.0,
            high_gain: 0.0,
            kernel,
            prev_kernel,
            #[cfg(feature = "simd")]
            folded_kernel: vec![wide::f32x8::ZERO; FOLDED_VEC_COUNT],
            #[cfg(feature = "simd")]
            prev_folded_kernel: vec![wide::f32x8::ZERO; FOLDED_VEC_COUNT],
            #[cfg(feature = "simd")]
            blended_folded_scratch: vec![wide::f32x8::ZERO; FOLDED_VEC_COUNT],
            #[cfg(feature = "simd")]
            simd_scratch: SimdBlockScratch::new_boxed(),
            is_flat: true,
            prev_is_flat: true,
            xfade_pos: 1.0,
            kernel_initialized: false,
            history: (0..MAX_CHANNELS)
                .map(|_| vec![0.0; MIRROR_HISTORY_LEN])
                .collect(),
            rev_history: (0..MAX_CHANNELS)
                .map(|_| vec![0.0; MIRROR_HISTORY_LEN])
                .collect(),
            write_pos: vec![0; MAX_CHANNELS],
            cached_params: [0.0; EQ_PARAM_COUNT],
            cached_sample_rate: 0.0,
            fft_scratch: vec![Complex::new(0.0, 0.0); KERNEL_FFT_SIZE],
        }
    }
}

impl LinearPhaseEqNode {
    /// Number of FIR taps (`2047`).
    pub const FIR_TAPS: usize = FIR_TAPS;
    /// Centre tap index (`1023`).
    pub const FIR_CENTRE: usize = FIR_CENTRE;

    #[must_use]
    pub const fn active_voices_impl(&self) -> u32 {
        0
    }

    #[must_use]
    pub const fn latency_samples_impl(&self) -> u32 {
        FIR_CENTRE as u32
    }

    #[must_use]
    pub const fn tail_samples_impl(&self) -> u32 {
        FIR_TAPS as u32
    }

    pub fn reset_impl(&mut self) {
        for hist in &mut self.history {
            hist.fill(0.0);
        }
        for rev in &mut self.rev_history {
            rev.fill(0.0);
        }
        self.write_pos.fill(0);
        self.xfade_pos = 1.0;
        self.kernel_initialized = false;
    }

    pub const fn poll_status_impl(&mut self) -> Option<crate::status::StatusUpdate> {
        None
    }

    pub fn handle_message_impl(&mut self, _message: crate::graph::GraphMessage) {}

    /// Evaluate the exact magnitude response `|H_b(e^{j w})|` of a single Cytomic SVF / RBJ
    /// biquad EQ section at `freq_hz` (`ftype`: `0` = low shelf, `1` = peaking bell, `2` = high shelf).
    #[inline]
    fn eval_band_magnitude(
        freq_hz: f64,
        fc: f32,
        gain_db: f32,
        q: f32,
        ftype: usize,
        sr: f64,
    ) -> f64 {
        if gain_db.abs() <= 1e-4 {
            return 1.0;
        }
        let gain_lin = f64::from(crate::fast_math::db_to_linear(gain_db)).max(1e-12);
        if freq_hz <= 0.0 {
            return if ftype == 0 { gain_lin } else { 1.0 };
        }
        let nyquist = sr * 0.5;
        if freq_hz >= nyquist {
            return if ftype == 2 { gain_lin } else { 1.0 };
        }
        let max_fc = (sr * 0.49).max(1.0);
        let fc_clamped = if fc.is_finite() {
            f64::from(fc).clamp(1.0, max_fc)
        } else {
            max_fc
        };
        let a = libm::sqrt(gain_lin);
        let g_base = crate::fast_math::fast_tan_for_filter_f64(fc_clamped, 1.0 / sr);
        let g_max = crate::fast_math::fast_tan_for_filter_f64(max_fc, 1.0 / sr);
        let q_clamped = f64::from(q.max(0.05));

        let (g, k, m0, m1, m2) = match ftype {
            0 => {
                let g = (g_base / libm::sqrt(a)).min(g_max);
                let k = 1.0 / q_clamped;
                (g, k, 1.0, k * (a - 1.0), gain_lin - 1.0)
            }
            1 => {
                let g = g_base.min(g_max);
                let k = 1.0 / (q_clamped * a);
                (g, k, 1.0, k * (gain_lin - 1.0), 0.0)
            }
            _ => {
                let g = (g_base * libm::sqrt(a)).min(g_max);
                let k = 1.0 / q_clamped;
                (g, k, gain_lin, k * a * (1.0 - a), 1.0 - gain_lin)
            }
        };

        let tan_half_w = crate::fast_math::fast_tan_for_filter_f64(freq_hz, 1.0 / sr);
        let omega = tan_half_w / g.max(1e-12);
        let om2 = omega * omega;
        let re_num = m0 * (1.0 - om2) + m2;
        let im_num = (m0 * k + m1) * omega;
        let den_re = 1.0 - om2;
        let den_im = k * omega;
        let num_sq = re_num * re_num + im_num * im_num;
        let den_sq = (den_re * den_re + den_im * den_im).max(1e-30);
        libm::sqrt(num_sq / den_sq)
    }

    /// Evaluate the 4-band cascade magnitude response `prod_{b=1}^4 |H_b(e^{j w})|` at `freq_hz`.
    #[inline]
    fn eval_cascade_magnitude(params: EqBandParams, freq_hz: f64, sr: f64) -> f64 {
        let m0 = Self::eval_band_magnitude(
            freq_hz,
            params.low_freq,
            params.low_gain_db,
            SHELF_Q as f32,
            0,
            sr,
        );
        let m1 = Self::eval_band_magnitude(
            freq_hz,
            params.peak1_freq,
            params.peak1_gain_db,
            params.peak1_q,
            1,
            sr,
        );
        let m2 = Self::eval_band_magnitude(
            freq_hz,
            params.peak2_freq,
            params.peak2_gain_db,
            params.peak2_q,
            1,
            sr,
        );
        let m3 = Self::eval_band_magnitude(
            freq_hz,
            params.high_freq,
            params.high_gain_db,
            SHELF_Q as f32,
            2,
            sr,
        );
        m0 * m1 * m2 * m3
    }

    /// Calibrate a windowed symmetric kernel at `fc_hz` using a zero-DC Hann-windowed cosine
    /// basis so narrow peaking bands hit their exact target magnitude at `fc_hz` without shifting DC.
    fn calibrate_peak_at_freq(kernel: &mut [f32; FIR_TAPS], fc_hz: f64, target_mag: f64, sr: f64) {
        if fc_hz <= 0.0 || fc_hz >= sr * 0.49 {
            return;
        }
        let omega_c = core::f64::consts::TAU * fc_hz / sr;
        let centre_f = FIR_CENTRE as f64;
        let mut actual_fc = f64::from(kernel[FIR_CENTRE]);
        let mut dc_sum_w = 1.0_f64;
        let mut cos_dc = 1.0_f64;

        for d in 1..=FIR_CENTRE {
            let df = d as f64;
            let w = 0.5 + 0.5 * libm::cos(core::f64::consts::PI * df / centre_f);
            let c = libm::cos(omega_c * df);
            actual_fc += 2.0 * f64::from(kernel[FIR_CENTRE + d]) * c;
            dc_sum_w += 2.0 * w;
            cos_dc += 2.0 * w * c;
        }

        let err = target_mag - actual_fc;
        if err.abs() <= 1e-6 {
            return;
        }

        let alpha_dc = cos_dc / dc_sum_w.max(1e-12);
        let basis_0 = 1.0 - alpha_dc;
        let mut basis_at_fc = basis_0;
        for d in 1..=FIR_CENTRE {
            let df = d as f64;
            let w = 0.5 + 0.5 * libm::cos(core::f64::consts::PI * df / centre_f);
            let c = libm::cos(omega_c * df);
            basis_at_fc += 2.0 * w * (c - alpha_dc) * c;
        }

        if basis_at_fc.abs() <= 1e-6 {
            return;
        }
        let scale = err / basis_at_fc;
        kernel[FIR_CENTRE] += (scale * basis_0) as f32;
        for d in 1..=FIR_CENTRE {
            let df = d as f64;
            let w = 0.5 + 0.5 * libm::cos(core::f64::consts::PI * df / centre_f);
            let c = libm::cos(omega_c * df);
            let delta = (scale * w * (c - alpha_dc)) as f32;
            kernel[FIR_CENTRE - d] += delta;
            kernel[FIR_CENTRE + d] += delta;
        }
    }

    /// Build the composite symmetric linear-phase FIR kernel by frequency-sampling the exact
    /// 4-band RBJ/Cytomic biquad cascade magnitude response on a 4096-point FFT grid, shifting
    /// to `FIR_CENTRE`, and applying a symmetric Hann window (without DC re-normalization).
    #[cfg(test)]
    fn build_kernel(params: EqBandParams, sample_rate: f32) -> [f32; FIR_TAPS] {
        let mut scratch = vec![Complex::new(0.0_f32, 0.0_f32); KERNEL_FFT_SIZE];
        let mut kernel = [0.0f32; FIR_TAPS];
        Self::build_kernel_into(params, sample_rate, &mut scratch, &mut kernel);
        kernel
    }

    fn build_kernel_into(
        params: EqBandParams,
        sample_rate: f32,
        fft_buf: &mut [Complex<f32>],
        kernel: &mut [f32; FIR_TAPS],
    ) {
        kernel.fill(0.0);
        if params.is_flat() {
            kernel[FIR_CENTRE] = 1.0;
            return;
        }

        let sr = f64::from(sample_rate.max(1000.0));
        let half_fft = KERNEL_FFT_SIZE / 2;
        if fft_buf.len() < KERNEL_FFT_SIZE {
            kernel[FIR_CENTRE] = 1.0;
            return;
        }
        let fft_slice = &mut fft_buf[..KERNEL_FFT_SIZE];

        for k in 0..=half_fft {
            let freq_hz = (k as f64) * sr / (KERNEL_FFT_SIZE as f64);
            let mag = Self::eval_cascade_magnitude(params, freq_hz, sr) as f32;
            fft_slice[k] = Complex::new(mag, 0.0);
            if k > 0 && k < half_fft {
                fft_slice[KERNEL_FFT_SIZE - k] = Complex::new(mag, 0.0);
            }
        }

        Fft4096::inverse(fft_slice);

        let centre_f = FIR_CENTRE as f64;
        kernel[FIR_CENTRE] = fft_slice[0].re;
        for d in 1..=FIR_CENTRE {
            let w = (0.5 + 0.5 * libm::cos(core::f64::consts::PI * (d as f64) / centre_f)) as f32;
            let tap = fft_slice[d].re * w;
            kernel[FIR_CENTRE - d] = tap;
            kernel[FIR_CENTRE + d] = tap;
        }

        if params.peak1_gain_db.abs() > 0.01 {
            let f1 = f64::from(params.peak1_freq);
            let target1 = Self::eval_cascade_magnitude(params, f1, sr);
            Self::calibrate_peak_at_freq(kernel, f1, target1, sr);
        }
        if params.peak2_gain_db.abs() > 0.01 {
            let f2 = f64::from(params.peak2_freq);
            let target2 = Self::eval_cascade_magnitude(params, f2, sr);
            Self::calibrate_peak_at_freq(kernel, f2, target2, sr);
        }
    }

    fn eq_params_changed(&self, params: &[f32; EQ_PARAM_COUNT], sample_rate: f32) -> bool {
        if (self.cached_sample_rate - sample_rate).abs() > 0.01 {
            return true;
        }
        for (cached, param) in self.cached_params.iter().zip(params.iter()) {
            if (cached - param).abs() > 0.001 {
                return true;
            }
        }
        false
    }

    #[cfg(feature = "simd")]
    fn pack_folded_kernel(kernel: &[f32; FIR_TAPS], out: &mut [wide::f32x8]) {
        if out.len() < FOLDED_VEC_COUNT {
            return;
        }
        let mut padded = [0.0_f32; FOLDED_PADDED_LEN];
        padded[..FIR_CENTRE].copy_from_slice(&kernel[..FIR_CENTRE]);
        // SAFETY: `out.len() >= 128` (`1024` `f32`s) and `wide::f32x8` has higher alignment than `f32`.
        unsafe {
            core::ptr::copy_nonoverlapping(
                padded.as_ptr(),
                out.as_mut_ptr().cast::<f32>(),
                FOLDED_PADDED_LEN,
            );
        }
    }

    /// Push one input sample into both mirrored history rings and return the `FIR_CENTRE`-delayed sample.
    #[inline(always)]
    const fn delay_sample_only(
        sample: f32,
        fwd_hist: &mut [f32],
        rev_hist: &mut [f32],
        write_pos: &mut usize,
    ) -> f32 {
        let wp = *write_pos;
        let rp = FIR_TAPS - 1 - wp;
        fwd_hist[wp] = sample;
        fwd_hist[wp + FIR_TAPS] = sample;
        rev_hist[rp] = sample;
        rev_hist[rp + FIR_TAPS] = sample;
        let delayed = fwd_hist[wp + 1 + FIR_CENTRE];
        *write_pos = if wp + 1 >= FIR_TAPS { 0 } else { wp + 1 };
        delayed
    }

    #[cfg(feature = "simd")]
    #[inline]
    fn convolve_folded_mono_simd(
        sample: f32,
        centre_tap: f32,
        hk: &[wide::f32x8],
        win: &mut [Vec<wide::f32x8>; 2],
        fwd_hist: &mut [f32],
        rev_hist: &mut [f32],
        write_pos: &mut usize,
    ) -> f32 {
        let wp = *write_pos;
        let rp = FIR_TAPS - 1 - wp;
        if fwd_hist.len() < MIRROR_HISTORY_LEN
            || rev_hist.len() < MIRROR_HISTORY_LEN
            || hk.len() < FOLDED_VEC_COUNT
        {
            return sample;
        }
        fwd_hist[wp] = sample;
        fwd_hist[wp + FIR_TAPS] = sample;
        rev_hist[rp] = sample;
        rev_hist[rp + FIR_TAPS] = sample;
        let fb = wp + 1;
        let [a_vec, b_vec] = win;
        let a_v = a_vec.as_mut_slice();
        let b_v = b_vec.as_mut_slice();
        if a_v.len() < FOLDED_VEC_COUNT || b_v.len() < FOLDED_VEC_COUNT {
            return sample;
        }
        // SAFETY: `rp + 1024 <= 3070 < 4094`, `fb + 1024 <= 3071 < 4094`, and `a_v`/`b_v` hold `>= 128` `f32x8`s.
        unsafe {
            core::ptr::copy_nonoverlapping(
                rev_hist.as_ptr().add(rp),
                a_v.as_mut_ptr().cast::<f32>(),
                FOLDED_PADDED_LEN,
            );
            core::ptr::copy_nonoverlapping(
                fwd_hist.as_ptr().add(fb),
                b_v.as_mut_ptr().cast::<f32>(),
                FOLDED_PADDED_LEN,
            );
        }

        let mut acc0 = wide::f32x8::ZERO;
        let mut acc1 = wide::f32x8::ZERO;
        let mut acc2 = wide::f32x8::ZERO;
        let mut acc3 = wide::f32x8::ZERO;
        let mut v = 0;
        while v < FOLDED_VEC_COUNT {
            acc0 += hk[v] * (a_v[v] + b_v[v]);
            acc1 += hk[v + 1] * (a_v[v + 1] + b_v[v + 1]);
            acc2 += hk[v + 2] * (a_v[v + 2] + b_v[v + 2]);
            acc3 += hk[v + 3] * (a_v[v + 3] + b_v[v + 3]);
            v += 4;
        }

        let centre_sample = fwd_hist[fb + FIR_CENTRE];
        *write_pos = if wp + 1 >= FIR_TAPS { 0 } else { wp + 1 };
        centre_tap * centre_sample + ((acc0 + acc1) + (acc2 + acc3)).reduce_add()
    }

    #[cfg(all(feature = "simd", target_arch = "x86_64"))]
    #[inline(always)]
    fn folded_dot_stereo_vec(
        hk: &[wide::f32x8],
        rl: &[wide::f32x8],
        fl: &[wide::f32x8],
        rr: &[wide::f32x8],
        fr: &[wide::f32x8],
    ) -> (f32, f32) {
        if hk.len() < FOLDED_VEC_COUNT
            || rl.len() < FOLDED_VEC_COUNT
            || fl.len() < FOLDED_VEC_COUNT
            || rr.len() < FOLDED_VEC_COUNT
            || fr.len() < FOLDED_VEC_COUNT
        {
            return (0.0, 0.0);
        }
        // SAFETY: All 5 slices hold at least `128` `f32x8`s (`4096` bytes) and SSE2 is baseline on `x86_64`.
        unsafe {
            use core::arch::x86_64::{_mm_add_ps, _mm_setzero_ps, _mm_storeu_ps};
            let mut acc_l0 = _mm_setzero_ps();
            let mut acc_l1 = _mm_setzero_ps();
            let mut acc_r0 = _mm_setzero_ps();
            let mut acc_r1 = _mm_setzero_ps();
            core::arch::asm!(
                "2:",
                "movups {h0}, [{hp} + {idx}]",
                "movups {h1}, [{hp} + {idx} + 16]",
                "movups {t0}, [{rl} + {idx}]",
                "movups {t1}, [{fl} + {idx}]",
                "addps {t0}, {t1}",
                "mulps {t0}, {h0}",
                "addps {l0}, {t0}",
                "movups {t0}, [{rl} + {idx} + 16]",
                "movups {t1}, [{fl} + {idx} + 16]",
                "addps {t0}, {t1}",
                "mulps {t0}, {h1}",
                "addps {l1}, {t0}",
                "movups {t0}, [{rr} + {idx}]",
                "movups {t1}, [{fr} + {idx}]",
                "addps {t0}, {t1}",
                "mulps {t0}, {h0}",
                "addps {r0}, {t0}",
                "movups {t0}, [{rr} + {idx} + 16]",
                "movups {t1}, [{fr} + {idx} + 16]",
                "addps {t0}, {t1}",
                "mulps {t0}, {h1}",
                "addps {r1}, {t0}",
                "add {idx}, 32",
                "cmp {idx}, 4096",
                "jb 2b",
                hp = in(reg) hk.as_ptr().cast::<f32>(),
                rl = in(reg) rl.as_ptr().cast::<f32>(),
                fl = in(reg) fl.as_ptr().cast::<f32>(),
                rr = in(reg) rr.as_ptr().cast::<f32>(),
                fr = in(reg) fr.as_ptr().cast::<f32>(),
                idx = inout(reg) 0_usize => _,
                l0 = inout(xmm_reg) acc_l0,
                l1 = inout(xmm_reg) acc_l1,
                r0 = inout(xmm_reg) acc_r0,
                r1 = inout(xmm_reg) acc_r1,
                h0 = out(xmm_reg) _,
                h1 = out(xmm_reg) _,
                t0 = out(xmm_reg) _,
                t1 = out(xmm_reg) _,
                options(nostack, readonly),
            );
            let mut lanes_l = [0.0_f32; 4];
            let mut lanes_r = [0.0_f32; 4];
            _mm_storeu_ps(lanes_l.as_mut_ptr(), _mm_add_ps(acc_l0, acc_l1));
            _mm_storeu_ps(lanes_r.as_mut_ptr(), _mm_add_ps(acc_r0, acc_r1));
            (
                (lanes_l[0] + lanes_l[2]) + (lanes_l[1] + lanes_l[3]),
                (lanes_r[0] + lanes_r[2]) + (lanes_r[1] + lanes_r[3]),
            )
        }
    }

    #[cfg(all(feature = "simd", not(target_arch = "x86_64")))]
    #[inline(always)]
    fn folded_dot_stereo_vec(
        hk: &[wide::f32x8],
        rl: &[wide::f32x8],
        fl: &[wide::f32x8],
        rr: &[wide::f32x8],
        fr: &[wide::f32x8],
    ) -> (f32, f32) {
        let (mut l0, mut l1, mut l2, mut l3) = (
            wide::f32x8::ZERO,
            wide::f32x8::ZERO,
            wide::f32x8::ZERO,
            wide::f32x8::ZERO,
        );
        let (mut r0, mut r1, mut r2, mut r3) = (
            wide::f32x8::ZERO,
            wide::f32x8::ZERO,
            wide::f32x8::ZERO,
            wide::f32x8::ZERO,
        );
        let mut v = 0_usize;
        while v < FOLDED_VEC_COUNT {
            let (h0, h1, h2, h3) = (hk[v], hk[v + 1], hk[v + 2], hk[v + 3]);
            l0 += h0 * (rl[v] + fl[v]);
            l1 += h1 * (rl[v + 1] + fl[v + 1]);
            l2 += h2 * (rl[v + 2] + fl[v + 2]);
            l3 += h3 * (rl[v + 3] + fl[v + 3]);
            r0 += h0 * (rr[v] + fr[v]);
            r1 += h1 * (rr[v + 1] + fr[v + 1]);
            r2 += h2 * (rr[v + 2] + fr[v + 2]);
            r3 += h3 * (rr[v + 3] + fr[v + 3]);
            v += 4;
        }
        (
            ((l0 + l1) + (l2 + l3)).reduce_add(),
            ((r0 + r1) + (r2 + r3)).reduce_add(),
        )
    }

    #[cfg(feature = "simd")]
    #[inline]
    fn process_steady_stereo_simd(&mut self, raw: &mut [f32], frames: usize, channels: usize) {
        let centre_tap = self.kernel[FIR_CENTRE];
        let hk = self.folded_kernel.as_slice();
        let scratch = &mut *self.simd_scratch;
        let ([fwd_l, fwd_r, ..], [rev_l, rev_r, ..], [wp_l_ref, wp_r_ref, ..]) = (
            self.history.as_mut_slice(),
            self.rev_history.as_mut_slice(),
            self.write_pos.as_mut_slice(),
        ) else {
            return;
        };
        if fwd_l.len() < MIRROR_HISTORY_LEN
            || fwd_r.len() < MIRROR_HISTORY_LEN
            || rev_l.len() < MIRROR_HISTORY_LEN
            || rev_r.len() < MIRROR_HISTORY_LEN
            || hk.len() < FOLDED_VEC_COUNT
        {
            return;
        }

        let mut chunk_start = 0_usize;
        while chunk_start < frames {
            let chunk_len = (frames - chunk_start).min(MAX_SIMD_CHUNK);
            let mut valid_len = 0_usize;
            for i in 0..chunk_len {
                let base = (chunk_start + i) * channels;
                if base + 1 >= raw.len() {
                    break;
                }
                scratch.left.lin_fwd[LIN_HIST_PREFIX + i] = raw[base];
                scratch.right.lin_fwd[LIN_HIST_PREFIX + i] = raw[base + 1];
                valid_len += 1;
            }
            if valid_len == 0 {
                break;
            }
            scratch.left.prepare(fwd_l, rev_l, wp_l_ref, valid_len);
            scratch.right.prepare(fwd_r, rev_r, wp_r_ref, valid_len);
            let lin_l = scratch.left.lin_fwd.as_slice();
            let lin_r = scratch.right.lin_fwd.as_slice();

            for i in 0..valid_len {
                let ri = valid_len - 1 - i;
                let (pf, qf) = (i & 7, i >> 3);
                let (pr, qr) = (ri & 7, ri >> 3);
                let (dot_l, dot_r) = Self::folded_dot_stereo_vec(
                    hk,
                    &scratch.left.rev_phases[pr][qr..],
                    &scratch.left.fwd_phases[pf][qf..],
                    &scratch.right.rev_phases[pr][qr..],
                    &scratch.right.fwd_phases[pf][qf..],
                );
                let base = (chunk_start + i) * channels;
                raw[base] = centre_tap * lin_l[i + FIR_CENTRE] + dot_l;
                raw[base + 1] = centre_tap * lin_r[i + FIR_CENTRE] + dot_r;
            }
            chunk_start += valid_len;
        }
    }

    #[cfg(not(feature = "simd"))]
    #[inline]
    fn convolve_folded_scalar(
        sample: f32,
        centre_tap: f32,
        folded_taps: &[f32],
        fwd_hist: &mut [f32],
        rev_hist: &mut [f32],
        write_pos: &mut usize,
    ) -> f32 {
        let wp = *write_pos;
        let rp = FIR_TAPS - 1 - wp;
        fwd_hist[wp] = sample;
        fwd_hist[wp + FIR_TAPS] = sample;
        rev_hist[rp] = sample;
        rev_hist[rp + FIR_TAPS] = sample;
        let fwd_base = wp + 1;
        let mut acc = centre_tap * fwd_hist[fwd_base + FIR_CENTRE];
        for (j, &h) in folded_taps.iter().enumerate().take(FIR_CENTRE) {
            acc += h * (rev_hist[rp + j] + fwd_hist[fwd_base + j]);
        }
        *write_pos = if wp + 1 >= FIR_TAPS { 0 } else { wp + 1 };
        acc
    }

    fn update_kernel_if_needed(&mut self, params: &[f32; EQ_PARAM_COUNT], sample_rate: f32) {
        if !self.eq_params_changed(params, sample_rate) {
            return;
        }
        if self.fft_scratch.len() < KERNEL_FFT_SIZE {
            self.fft_scratch
                .resize(KERNEL_FFT_SIZE, Complex::new(0.0, 0.0));
        }
        let band_params = EqBandParams::from_snapshot(params);
        let new_is_flat = band_params.is_flat();
        if self.kernel_initialized {
            core::mem::swap(&mut self.prev_kernel, &mut self.kernel);
            Self::build_kernel_into(
                band_params,
                sample_rate,
                &mut self.fft_scratch,
                &mut self.kernel,
            );
            self.prev_is_flat = self.is_flat;
            #[cfg(feature = "simd")]
            self.prev_folded_kernel.copy_from_slice(&self.folded_kernel);
            self.xfade_pos = if self.prev_is_flat && new_is_flat {
                1.0
            } else {
                0.0
            };
        } else {
            Self::build_kernel_into(
                band_params,
                sample_rate,
                &mut self.fft_scratch,
                &mut self.kernel,
            );
            self.prev_kernel.copy_from_slice(&*self.kernel);
            self.prev_is_flat = new_is_flat;
            self.xfade_pos = 1.0;
            self.kernel_initialized = true;
        }
        self.is_flat = new_is_flat;
        #[cfg(feature = "simd")]
        {
            Self::pack_folded_kernel(&self.kernel, &mut self.folded_kernel);
            if self.xfade_pos >= 1.0 {
                self.prev_folded_kernel.copy_from_slice(&self.folded_kernel);
            }
        }
        self.cached_params = *params;
        self.cached_sample_rate = sample_rate;
    }

    fn process_fallback_block(
        &mut self,
        raw: &mut [f32],
        frames: usize,
        channels: usize,
        safe_channels: usize,
        sample_rate: f32,
    ) {
        let xfade_step = 1.0 / (0.0025 * sample_rate.max(1000.0)).max(16.0);
        for i in 0..frames {
            let blend = self.xfade_pos;
            if self.xfade_pos < 1.0 {
                self.xfade_pos = (self.xfade_pos + xfade_step).min(1.0);
            }
            #[cfg(feature = "simd")]
            if blend >= 1.0 {
                let centre_tap = self.kernel[FIR_CENTRE];
                for ch in 0..safe_channels {
                    let idx = i * channels + ch;
                    if idx < raw.len() {
                        raw[idx] = Self::convolve_folded_mono_simd(
                            raw[idx],
                            centre_tap,
                            &self.folded_kernel,
                            &mut self.simd_scratch.mono_win,
                            &mut self.history[ch],
                            &mut self.rev_history[ch],
                            &mut self.write_pos[ch],
                        );
                    }
                }
            } else {
                let inv_v = wide::f32x8::splat(1.0 - blend);
                let blend_v = wide::f32x8::splat(blend);
                for v in 0..FOLDED_VEC_COUNT {
                    self.blended_folded_scratch[v] =
                        self.prev_folded_kernel[v] * inv_v + self.folded_kernel[v] * blend_v;
                }
                let centre_tap =
                    self.prev_kernel[FIR_CENTRE] * (1.0 - blend) + self.kernel[FIR_CENTRE] * blend;
                for ch in 0..safe_channels {
                    let idx = i * channels + ch;
                    if idx < raw.len() {
                        raw[idx] = Self::convolve_folded_mono_simd(
                            raw[idx],
                            centre_tap,
                            &self.blended_folded_scratch,
                            &mut self.simd_scratch.mono_win,
                            &mut self.history[ch],
                            &mut self.rev_history[ch],
                            &mut self.write_pos[ch],
                        );
                    }
                }
            }
            #[cfg(not(feature = "simd"))]
            if blend >= 1.0 {
                let centre_tap = self.kernel[FIR_CENTRE];
                let folded_taps = &self.kernel[..FIR_CENTRE];
                for ch in 0..safe_channels {
                    let idx = i * channels + ch;
                    if idx < raw.len() {
                        raw[idx] = Self::convolve_folded_scalar(
                            raw[idx],
                            centre_tap,
                            folded_taps,
                            &mut self.history[ch],
                            &mut self.rev_history[ch],
                            &mut self.write_pos[ch],
                        );
                    }
                }
            } else {
                let mut blended = [0.0_f32; FIR_CENTRE];
                for (t, slot) in blended.iter_mut().enumerate() {
                    *slot = self.prev_kernel[t] * (1.0 - blend) + self.kernel[t] * blend;
                }
                let centre_tap =
                    self.prev_kernel[FIR_CENTRE] * (1.0 - blend) + self.kernel[FIR_CENTRE] * blend;
                for ch in 0..safe_channels {
                    let idx = i * channels + ch;
                    if idx < raw.len() {
                        raw[idx] = Self::convolve_folded_scalar(
                            raw[idx],
                            centre_tap,
                            &blended,
                            &mut self.history[ch],
                            &mut self.rev_history[ch],
                            &mut self.write_pos[ch],
                        );
                    }
                }
            }
        }
    }

    pub(crate) fn process(
        &mut self,
        inputs: LinearPhaseEqNodeInputs,
        outputs: &mut LinearPhaseEqNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let _guard = crate::dsp::ScopedFlushDenormal::new();
        let channels = context.channels;
        let sample_rate = context.sample_rate as f32;

        let mut audio_in = inputs.r#in.unwrap_or_zeroed(frames, channels, pool);
        if frames == 0 {
            outputs.set_out(audio_in, pool);
            return;
        }

        let params = [
            inputs.low_freq.base(),
            inputs.low_gain.base(),
            inputs.peak1_freq.base(),
            inputs.peak1_gain.base(),
            inputs.peak1_q.base(),
            inputs.peak2_freq.base(),
            inputs.peak2_gain.base(),
            inputs.peak2_q.base(),
            inputs.high_freq.base(),
            inputs.high_gain.base(),
        ];
        self.update_kernel_if_needed(&params, sample_rate);

        let safe_channels = channels.min(MAX_CHANNELS);
        while self.history.len() < safe_channels {
            self.history.push(vec![0.0; MIRROR_HISTORY_LEN]);
            self.rev_history.push(vec![0.0; MIRROR_HISTORY_LEN]);
            self.write_pos.push(0);
        }

        let raw = audio_in.as_raw_mut();

        if self.is_flat && (self.xfade_pos >= 1.0 || self.prev_is_flat) {
            self.xfade_pos = 1.0;
            for i in 0..frames {
                for ch in 0..safe_channels {
                    let idx = i * channels + ch;
                    if idx < raw.len() {
                        raw[idx] = Self::delay_sample_only(
                            raw[idx],
                            &mut self.history[ch],
                            &mut self.rev_history[ch],
                            &mut self.write_pos[ch],
                        );
                    }
                }
            }
            outputs.set_out(audio_in, pool);
            return;
        }

        #[cfg(feature = "simd")]
        if self.xfade_pos >= 1.0 && safe_channels == 2 && channels >= 2 {
            self.process_steady_stereo_simd(raw, frames, channels);
            outputs.set_out(audio_in, pool);
            return;
        }

        self.process_fallback_block(raw, frames, channels, safe_channels, sample_rate);
        outputs.set_out(audio_in, pool);
    }
}

#[cfg(test)]
mod tests;
