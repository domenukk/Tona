//! Pre-computed frequency-domain impulse responses and SIMD complex MAC for FFT convolution.
//!
//! Building a [`crate::dsp::convolution_ir::PartitionedIr`] off the audio thread lets game engines
//! swap environment acoustics
//! (tunnel, cathedral, alley, vehicle cabin) at runtime with **zero** audio-thread FFTs, **zero**
//! audio-thread allocations, and click-free equal-power crossfades sharing the existing input
//! frequency history ring buffer.

use alloc::{sync::Arc, vec::Vec};

use fast_rands::{Rand, StdRand};
use num_complex::Complex;
use wide::f32x4;

use crate::dsp::microfft_wrapper::{Fft1024, FftImpl};

/// FFT size for partitioned convolution (`1024` samples).
pub const CONV_FFT_SIZE: usize = Fft1024::SIZE;
/// Overlap-save hop / latency block size (`512` samples, `~10.67 ms` at `48 kHz`).
pub const CONV_BLOCK_SIZE: usize = CONV_FFT_SIZE / 2;
/// Maximum supported impulse response length in samples (`4096` on `no_std`, `147_456` / `~3.07 s` at `48 kHz` on `std`).
pub const MAX_IR_LEN: usize = if cfg!(any(target_os = "none", not(feature = "std"))) {
    4096
} else {
    147_456
};
/// Maximum number of `CONV_BLOCK_SIZE` frequency-domain partitions.
pub const MAX_PARTITIONS: usize = MAX_IR_LEN.div_ceil(CONV_BLOCK_SIZE);
/// Default click-free equal-power crossfade length (`2048` samples, `~42.7 ms` at `48 kHz`).
pub const DEFAULT_IR_SWAP_CROSSFADE_SAMPLES: usize = CONV_BLOCK_SIZE * 4;
const SYNTHETIC_IR_SEED: u64 = 0x51A7_1A10_C047_0001;
const RT60_LN_1000: f32 = 6.907_755_4;
/// Incommensurate early-reflection tap times (in milliseconds after pre-delay) avoiding periodic
/// comb-filter metallic ringing across the initial 48 ms reflection cluster.
const EARLY_REFLECTION_TAP_MS: [f32; 14] = [
    1.7, 3.1, 5.3, 7.9, 10.7, 13.9, 17.3, 21.1, 25.7, 29.3, 33.7, 38.9, 43.1, 47.9,
];
const TAIL_FADE_SAMPLES: usize = 32;

/// Preset acoustic space parameters for procedural zero-asset impulse response generation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RoomIrSpec {
    /// Sample rate in Hz (clamped `>= 8_000.0`).
    pub sample_rate_hz: f32,
    /// `RT60` decay time in seconds (clamped to `[0.04, 3.0]`).
    pub rt60_secs: f32,
    /// Pre-delay before early reflections in seconds (clamped to `[0.0, 0.12]`).
    pub pre_delay_secs: f32,
    /// High-frequency air/wall absorption damping in `[0.0, 0.95]`.
    pub hf_damping: f32,
    /// Early-reflection energy density weight in `[0.0, 1.0]`.
    pub early_density: f32,
    /// Deterministic PRNG seed for decorrelated reverb tails.
    pub seed: u64,
}

impl RoomIrSpec {
    /// Compact damped vehicle cabin interior (`~0.14 s` RT60).
    #[must_use]
    pub const fn vehicle_cabin(sample_rate_hz: f32) -> Self {
        Self {
            sample_rate_hz,
            rt60_secs: 0.14,
            pre_delay_secs: 0.002,
            hf_damping: 0.72,
            early_density: 0.85,
            seed: SYNTHETIC_IR_SEED ^ 0x11,
        }
    }

    /// Reflective concrete urban alley (`~0.65 s` RT60).
    #[must_use]
    pub const fn urban_alley(sample_rate_hz: f32) -> Self {
        Self {
            sample_rate_hz,
            rt60_secs: 0.65,
            pre_delay_secs: 0.014,
            hf_damping: 0.35,
            early_density: 0.65,
            seed: SYNTHETIC_IR_SEED ^ 0x22,
        }
    }

    /// Long resonant concrete tunnel (`~1.55 s` RT60).
    #[must_use]
    pub const fn concrete_tunnel(sample_rate_hz: f32) -> Self {
        Self {
            sample_rate_hz,
            rt60_secs: 1.55,
            pre_delay_secs: 0.018,
            hf_damping: 0.28,
            early_density: 0.78,
            seed: SYNTHETIC_IR_SEED ^ 0x33,
        }
    }

    /// Vast stone cathedral / atrium (`~2.6 s` RT60).
    #[must_use]
    pub const fn stone_cathedral(sample_rate_hz: f32) -> Self {
        Self {
            sample_rate_hz,
            rt60_secs: 2.6,
            pre_delay_secs: 0.032,
            hf_damping: 0.22,
            early_density: 0.55,
            seed: SYNTHETIC_IR_SEED ^ 0x44,
        }
    }
}

/// Immutable frequency-domain partitioned impulse response safe to share via [`Arc`] and swap on
/// the audio thread with zero allocations or FFTs.
#[derive(Debug, Clone)]
pub struct PartitionedIr {
    partitions: Vec<[Complex<f32>; CONV_FFT_SIZE]>,
    sample_len: usize,
}

impl PartitionedIr {
    /// Pre-computes frequency-domain FFT partitions from a mono time-domain IR off the audio thread.
    #[must_use]
    pub fn from_mono(ir: &[f32]) -> Self {
        Self::from_interleaved(ir, 1)
    }

    /// Pre-computes frequency-domain FFT partitions from interleaved multi-channel PCM (downmixing
    /// directly per partition without allocating an intermediate full-length mono buffer).
    #[must_use]
    pub fn from_interleaved(data: &[f32], channels: usize) -> Self {
        let ch = channels.max(1);
        let total_frames = data.len() / ch;
        let num_partitions = total_frames.div_ceil(CONV_BLOCK_SIZE);
        let mut partitions = Vec::with_capacity(num_partitions);
        let inv_ch = 1.0_f32 / (ch as f32);

        for p in 0..num_partitions {
            let mut block = [Complex::ZERO; CONV_FFT_SIZE];
            let frame_start = p * CONV_BLOCK_SIZE;
            let frame_end = (frame_start + CONV_BLOCK_SIZE).min(total_frames);
            for (j, frame_idx) in (frame_start..frame_end).enumerate() {
                let base = frame_idx * ch;
                let mut sum = 0.0_f32;
                for c in 0..ch {
                    let s = data[base + c];
                    if s.is_finite() {
                        sum += s;
                    }
                }
                block[j] = Complex::new(sum * inv_ch, 0.0);
            }
            Fft1024::forward(&mut block[..]);
            partitions.push(block);
        }

        Self {
            partitions,
            sample_len: total_frames,
        }
    }

    /// Synthesizes a normalized, DC-free deterministic room impulse response off the audio thread.
    ///
    /// Combines non-periodic early reflections (avoiding metallic comb-filter coloration),
    /// progressive time-varying high-frequency air/wall damping across the diffuse tail, DC mean
    /// removal, and unit-energy normalization.
    #[must_use]
    pub fn from_room_spec(spec: RoomIrSpec) -> Self {
        let sr = spec.sample_rate_hz.max(8_000.0);
        let rt60 = spec.rt60_secs.clamp(0.04, 3.0);
        let pre_delay_samples =
            ((spec.pre_delay_secs.clamp(0.0, 0.12) * sr) as usize).min(MAX_IR_LEN / 2);
        let decay_samples = ((rt60 * sr) as usize).max(64);
        let total = (pre_delay_samples + decay_samples).min(MAX_IR_LEN);
        let damp = spec.hf_damping.clamp(0.0, 0.95);
        let early_w = spec.early_density.clamp(0.0, 1.0);
        let mut rng = StdRand::with_seed(spec.seed);

        let mut ir = alloc::vec![0.0_f32; total];
        let mut lp = 0.0_f32;
        let active_len = total.saturating_sub(pre_delay_samples);
        let inv_active = if active_len > 1 {
            1.0_f32 / ((active_len - 1) as f32)
        } else {
            1.0_f32
        };
        let decay_rate = RT60_LN_1000 / (rt60 * sr);

        for (i, slot) in ir.iter_mut().enumerate().skip(pre_delay_samples) {
            let rel = (i - pre_delay_samples) as f32;
            let progress = (rel * inv_active).clamp(0.0, 1.0);
            let env = libm::expf(-decay_rate * rel);
            // Smooth 2 ms attack ramp on diffuse noise so the onset never sounds like a sharp click.
            let onset_samples = (0.002 * sr).max(1.0);
            let onset = (rel / onset_samples).min(1.0);
            // Progressive high-frequency absorption: late reflections darken naturally over time.
            let local_damp = (damp + (0.94 - damp) * (progress * progress) * 0.65).min(0.96);
            let white = ((rng.next() as u32) as f32 / (u32::MAX as f32)) * 2.0 - 1.0;
            lp = lp * local_damp + white * (1.0 - local_damp);
            *slot = lp * env * (0.25 + 0.75 * onset);
        }

        // Layer non-periodic, slightly jittered discrete early reflections (scaled with RT60).
        let time_scale = (rt60 / 0.65).clamp(0.25, 1.35);
        for (tap_idx, &tap_ms) in EARLY_REFLECTION_TAP_MS.iter().enumerate() {
            let jitter_ms = (((rng.next() as u32) as f32 / (u32::MAX as f32)) - 0.5) * 0.9;
            let offset = (((tap_ms * time_scale + jitter_ms).max(0.2) * 0.001) * sr) as usize;
            let pos = pre_delay_samples + offset;
            if pos >= total {
                continue;
            }
            let sign = if (rng.next() & 1) == 0 { 1.0_f32 } else { -1.0 };
            let amp = early_w * 0.85 * libm::expf(-decay_rate * (offset as f32))
                / (1.0 + (tap_idx as f32) * 0.14);
            ir[pos] += sign * amp;
            // Subtle 1-sample wall absorption smear on discrete reflection.
            if pos + 1 < total {
                ir[pos + 1] += sign * amp * damp * 0.45;
            }
        }

        // Remove sub-bass rumble (~65 Hz one-pole HPF) and residual DC bias, then taper final tail.
        if active_len > 0 {
            let hp_alpha = (1.0
                - crate::fast_math::fast_exp((-2.0 * core::f32::consts::PI * 65.0) / sr))
            .clamp(0.0005, 0.25);
            let mut hp_lp = 0.0_f32;
            for s in &mut ir[pre_delay_samples..] {
                hp_lp += hp_alpha * (*s - hp_lp);
                *s -= hp_lp;
            }
            let mut sum = 0.0_f32;
            for &s in &ir[pre_delay_samples..] {
                sum += s;
            }
            let mean = sum / (active_len as f32);
            for s in &mut ir[pre_delay_samples..] {
                *s -= mean;
            }
            let fade_len = TAIL_FADE_SAMPLES.min(active_len);
            let fade_start = total - fade_len;
            for k in 0..fade_len {
                let t = ((k + 1) as f32) / (fade_len as f32);
                let w = libm::cosf(t * core::f32::consts::FRAC_PI_2);
                ir[fade_start + k] *= w;
            }
        }

        // Compensate broadband energy normalization by the one-pole damping filter's passband
        // variance ratio `sqrt((1 - damp) / (1 + damp))` so heavily damped spaces (e.g. vehicle
        // cabins) stay loudness-matched without inflating low-frequency bass gain.
        let mut energy = 0.0_f32;
        for &s in &ir[pre_delay_samples..] {
            energy += s * s;
        }
        if energy > 1e-9 {
            let damp_comp = libm::sqrtf((1.0 - damp) / (1.0 + damp));
            let norm = damp_comp / libm::sqrtf(energy);
            for s in &mut ir[pre_delay_samples..] {
                *s *= norm;
            }
        }
        Self::from_mono(&ir)
    }

    /// Returns the pre-computed frequency-domain partition slice.
    #[inline]
    #[must_use]
    pub fn partitions(&self) -> &[[Complex<f32>; CONV_FFT_SIZE]] {
        &self.partitions
    }

    /// Returns the number of `CONV_BLOCK_SIZE` partitions.
    #[inline]
    #[must_use]
    pub const fn partition_count(&self) -> usize {
        self.partitions.len()
    }

    /// Returns the original mono impulse response length in samples.
    #[inline]
    #[must_use]
    pub const fn sample_len(&self) -> usize {
        self.sample_len
    }

    /// Returns `true` if the impulse response contains zero partitions.
    #[inline]
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.partitions.is_empty()
    }
}

/// Wait-free runtime IR swap message pushed into `ConvolutionNode`'s SPSC swap queue.
#[derive(Debug, Clone)]
pub struct ConvolutionSwapRequest {
    /// Pre-FFT'd target room/environment impulse response.
    pub ir: Arc<PartitionedIr>,
    /// Equal-power crossfade duration in samples (`0` performs an immediate wet swap).
    pub crossfade_samples: usize,
}

impl ConvolutionSwapRequest {
    /// Creates a swap request with [`DEFAULT_IR_SWAP_CROSSFADE_SAMPLES`].
    #[must_use]
    pub const fn new(ir: Arc<PartitionedIr>) -> Self {
        Self {
            ir,
            crossfade_samples: DEFAULT_IR_SWAP_CROSSFADE_SAMPLES,
        }
    }

    /// Overrides the equal-power crossfade duration in samples.
    #[must_use]
    pub const fn with_crossfade_samples(mut self, samples: usize) -> Self {
        self.crossfade_samples = samples;
        self
    }
}

/// Portable SIMD (`wide::f32x4`) complex multiply-accumulate: `acc[k] += input[k] * ir[k]`.
///
/// Processes 4 complex bins per iteration using `SoA` register loads, accelerating `x86_64` SSE/AVX,
/// ARM64 NEON, and `wasm32+simd128` builds with zero `unsafe`.
#[inline]
pub fn simd_complex_mac(acc: &mut [Complex<f32>], input: &[Complex<f32>], ir: &[Complex<f32>]) {
    let len = acc.len().min(input.len()).min(ir.len());
    let chunks = len / 4;
    for c in 0..chunks {
        let base = c * 4;
        let a_re = f32x4::from_array([
            input[base].re,
            input[base + 1].re,
            input[base + 2].re,
            input[base + 3].re,
        ]);
        let a_im = f32x4::from_array([
            input[base].im,
            input[base + 1].im,
            input[base + 2].im,
            input[base + 3].im,
        ]);
        let b_re = f32x4::from_array([
            ir[base].re,
            ir[base + 1].re,
            ir[base + 2].re,
            ir[base + 3].re,
        ]);
        let b_im = f32x4::from_array([
            ir[base].im,
            ir[base + 1].im,
            ir[base + 2].im,
            ir[base + 3].im,
        ]);
        let acc_re = f32x4::from_array([
            acc[base].re,
            acc[base + 1].re,
            acc[base + 2].re,
            acc[base + 3].re,
        ]);
        let acc_im = f32x4::from_array([
            acc[base].im,
            acc[base + 1].im,
            acc[base + 2].im,
            acc[base + 3].im,
        ]);
        let out_re: [f32; 4] = (acc_re + (a_re * b_re - a_im * b_im)).into();
        let out_im: [f32; 4] = (acc_im + (a_re * b_im + a_im * b_re)).into();
        for lane in 0..4 {
            acc[base + lane] = Complex::new(out_re[lane], out_im[lane]);
        }
    }
    for k in (chunks * 4)..len {
        acc[k] += input[k] * ir[k];
    }
}
