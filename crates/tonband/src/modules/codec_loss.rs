use alloc::boxed::Box;
use core::f32::consts::PI;

use audio_engine_macros::audio_node;
use num_complex::Complex;

use crate::{
    buffer_pool::AudioBufferPool,
    dsp::microfft_wrapper::{Fft1024, FftImpl},
    fast_math::ext::MissingFloatExt,
    graph::ProcessContext,
};

pub const FFT_SIZE: usize = 1024;
pub const HOP_SIZE: usize = 512;
pub const NUM_BARK_BANDS: usize = 25;
/// Deterministic initial PRNG seed for [`CodecLossNode`] packet-loss drops.
pub const DEFAULT_CODEC_LOSS_RNG_SEED: u32 = 0xC0DE_C105;

/// Bark band edge frequencies in Hz (Zwicker critical bands).
pub const BARK_EDGES: [f32; 26] = [
    0.0, 100.0, 200.0, 300.0, 400.0, 510.0, 630.0, 770.0, 920.0, 1080.0, 1270.0, 1480.0, 1720.0,
    2000.0, 2320.0, 2700.0, 3150.0, 3700.0, 4400.0, 5300.0, 6400.0, 7700.0, 9500.0, 12000.0,
    15500.0, 22050.0,
];

/// Bark band center frequencies in Hz.
pub const BARK_CENTERS: [f32; 25] = [
    50.0, 150.0, 250.0, 350.0, 450.0, 570.0, 700.0, 840.0, 1000.0, 1170.0, 1370.0, 1600.0, 1850.0,
    2150.0, 2500.0, 2900.0, 3400.0, 4000.0, 4800.0, 5800.0, 7000.0, 8500.0, 10500.0, 13500.0,
    18500.0,
];

/// Absolute Threshold of Hearing (ATH) formula in dB SPL.
#[inline]
#[must_use]
pub fn ath_db(freq_hz: f32) -> f32 {
    let f_khz = (freq_hz.max(20.0) * 0.001).clamp(0.02, 22.0);
    let term1 = 3.64 * MissingFloatExt::powf(f_khz, -0.8);
    let term2 = -6.5 * (-0.6 * (f_khz - 3.3) * (f_khz - 3.3)).exp();
    let term3 = 0.001 * (f_khz * f_khz * f_khz * f_khz);
    term1 + term2 + term3
}

/// Simple fast PRNG for packet loss stochastic drops.
#[inline]
fn codec_prng(state: &mut u32) -> f32 {
    let mut x = *state;
    x ^= x << 13;
    x ^= x >> 17;
    x ^= x << 5;
    *state = x;
    (x as f32) * (1.0 / 4_294_967_295.0)
}

/// Lossy Psychoacoustic Codec & MDCT/FFT Masking Simulator.
///
/// Emulates vintage MP3, AAC, and low-bitrate streaming degradation with Bark-scale
/// psychoacoustic masking, high-frequency cutoff band-zeroing, spectral quantization,
/// and stochastic packet drops.
#[derive(Debug)]
#[audio_node]
#[node(name = "CodecLoss", doc = "docs/modules/codec_loss.md", effect)]
#[inputs(
    r#in(Audio, required, doc = "Audio input"),
    bitrate(
        Audio,
        Control,
        default = 64.0,
        min = 8.0,
        max = 320.0,
        doc = "Target codec bitrate in kbps"
    ),
    masking(
        Audio,
        Control,
        default = 0.5,
        min = 0.0,
        max = 1.0,
        doc = "Psychoacoustic masking threshold depth"
    ),
    packet_loss(
        Audio,
        Control,
        default = 0.0,
        min = 0.0,
        max = 1.0,
        doc = "Stochastic packet frame drop rate"
    ),
    bandwidth(
        Audio,
        Control,
        default = 1.0,
        min = 0.1,
        max = 1.0,
        doc = "High frequency bandwidth cutoff scale"
    )
)]
#[outputs(out(Audio, required, doc = "Codec degraded audio output"))]
pub struct CodecLossNode {
    pub input_fifo: Box<[[f32; FFT_SIZE]; 2]>,
    pub output_fifo: Box<[[f32; FFT_SIZE]; 2]>,
    pub window: Box<[f32; FFT_SIZE]>,
    fft_scratch: Box<[Complex<f32>; FFT_SIZE]>,
    pub fifo_pos: usize,
    pub rng_state: u32,
    pub sample_rate: f32,
}

impl Default for CodecLossNode {
    fn default() -> Self {
        let mut window = Box::new([0.0; FFT_SIZE]);
        for (i, w) in window.iter_mut().enumerate() {
            // Square-root Hann / Sine window for exact 50% overlap-add reconstruction
            *w = libm::sinf((i as f32 + 0.5) * (PI / FFT_SIZE as f32));
        }

        Self {
            bitrate: 64.0,
            masking: 0.5,
            packet_loss: 0.0,
            bandwidth: 1.0,
            input_fifo: Box::new([[0.0; FFT_SIZE]; 2]),
            output_fifo: Box::new([[0.0; FFT_SIZE]; 2]),
            window,
            fft_scratch: Box::new([Complex::new(0.0, 0.0); FFT_SIZE]),
            fifo_pos: 0,
            rng_state: DEFAULT_CODEC_LOSS_RNG_SEED,
            sample_rate: crate::constants::DEFAULT_SAMPLE_RATE,
        }
    }
}

impl CodecLossNode {
    pub fn reset_impl(&mut self) {
        self.input_fifo[0].fill(0.0);
        self.input_fifo[1].fill(0.0);
        self.output_fifo[0].fill(0.0);
        self.output_fifo[1].fill(0.0);
        self.fft_scratch.fill(Complex::new(0.0, 0.0));
        self.fifo_pos = 0;
        self.rng_state = DEFAULT_CODEC_LOSS_RNG_SEED;
    }

    pub fn activate_impl(&mut self, sr: f64, _frames: usize) {
        self.sample_rate = sr as f32;
        self.reset_impl();
    }

    /// Process a single 1024-point FFT spectral block for a given channel.
    fn process_spectral_frame(
        &mut self,
        ch: usize,
        bitrate_kbps: f32,
        masking_amount: f32,
        packet_loss_rate: f32,
        bw_scale: f32,
        sr: f32,
    ) {
        // Stochastic packet loss frame drop
        if packet_loss_rate > 0.0 {
            let r = codec_prng(&mut self.rng_state);
            if r < packet_loss_rate {
                // Drop frame: silence the output window contribution
                return;
            }
        }

        // 1. Window input
        for (n, c) in self.fft_scratch.iter_mut().enumerate() {
            let x = self.input_fifo[ch][n];
            let clean_x = if x.is_finite() { x } else { 0.0 };
            *c = Complex::new(clean_x * self.window[n], 0.0);
        }

        // 2. Forward FFT
        Fft1024::forward(&mut self.fft_scratch[..]);

        // 3. Compute bin frequencies and energy per Bark critical band
        let bin_hz = sr / FFT_SIZE as f32;
        let mut bark_energy = [0.0f32; NUM_BARK_BANDS];
        let mut bark_masking_thresh = [0.0f32; NUM_BARK_BANDS];

        let half_bins = FFT_SIZE / 2;

        for (k, c) in self.fft_scratch.iter().enumerate().take(half_bins + 1) {
            let freq = k as f32 * bin_hz;
            let mag_sq = c.norm_sqr();

            // Locate Bark band index
            let mut band_idx = NUM_BARK_BANDS - 1;
            for b in 0..NUM_BARK_BANDS {
                if freq < BARK_EDGES[b + 1] {
                    band_idx = b;
                    break;
                }
            }
            bark_energy[band_idx] += mag_sq;
        }

        // 4. Compute Masking Thresholds with Bark inter-band spreading & ATH
        for b in 0..NUM_BARK_BANDS {
            let center_freq = BARK_CENTERS[b];
            let ath_level_db = ath_db(center_freq);
            // Convert ATH dB SPL to linear scale referenced to digital full scale (-90 dB base)
            let ath_lin = libm::powf(10.0f32, (ath_level_db - 80.0) / 10.0).max(1e-9);

            // Self-masking tone ratio (~ -14.5 dB for tonal components in MP3)
            let self_mask = bark_energy[b] * 0.035;

            bark_masking_thresh[b] = ath_lin.max(self_mask);
        }

        // Inter-band spreading function (masking spread from neighboring louder bands)
        for (i, &e) in bark_energy.iter().enumerate().take(NUM_BARK_BANDS) {
            if e > 1e-8 {
                for (j, thresh) in bark_masking_thresh
                    .iter_mut()
                    .enumerate()
                    .take(NUM_BARK_BANDS)
                {
                    if i != j {
                        let delta_bark = (j as f32 - i as f32).abs();
                        // Decay: 25 dB/Bark upwards, 10 dB/Bark downwards
                        let decay_db = if j > i {
                            25.0 * delta_bark
                        } else {
                            10.0 * delta_bark
                        };
                        let spread_factor = libm::powf(10.0f32, -decay_db / 10.0);
                        let spread_mask = e * spread_factor * 0.02;
                        if spread_mask > *thresh {
                            *thresh = spread_mask;
                        }
                    }
                }
            }
        }

        // 5. High-frequency bandwidth cutoff mapping from bitrate
        // 16 kbps -> 6.5 kHz, 32 kbps -> 9.5 kHz, 64 kbps -> 13.5 kHz, 128 kbps -> 17.5 kHz, 320 kbps -> 21 kHz
        let raw_cutoff_hz = if bitrate_kbps <= 16.0 {
            6500.0
        } else if bitrate_kbps <= 32.0 {
            9500.0
        } else if bitrate_kbps <= 64.0 {
            13500.0
        } else if bitrate_kbps <= 128.0 {
            17500.0
        } else {
            21500.0
        };
        let cutoff_hz = (raw_cutoff_hz * bw_scale.clamp(0.1, 1.0)).min(sr * 0.49);

        // Bit budget per Bark band step-size scaling
        // Lower bitrate -> coarser quantization step
        let quant_scale: f32 = libm::sqrtf(320.0_f32 / bitrate_kbps.clamp(8.0, 320.0));

        // 6. Spectral processing: Apply Bark thresholding, HF zeroing, and quantization
        for k in 0..=half_bins {
            let freq = k as f32 * bin_hz;

            // Strict high-frequency cutoff zeroing
            if freq > cutoff_hz {
                self.fft_scratch[k] = Complex::new(0.0, 0.0);
                if k > 0 && k < half_bins {
                    self.fft_scratch[FFT_SIZE - k] = Complex::new(0.0, 0.0);
                }
                continue;
            }

            // Find Bark band
            let mut band_idx = NUM_BARK_BANDS - 1;
            for b in 0..NUM_BARK_BANDS {
                if freq < BARK_EDGES[b + 1] {
                    band_idx = b;
                    break;
                }
            }

            let thresh = bark_masking_thresh[band_idx] * masking_amount;
            let bin_mag_sq = self.fft_scratch[k].norm_sqr();

            if bin_mag_sq < thresh && masking_amount > 0.01 {
                // Psychoacoustic elimination of masked bin (spectral hole cutting)
                self.fft_scratch[k] = Complex::new(0.0, 0.0);
            } else if quant_scale > 1.2 {
                // Bitrate quantizer
                let step = (0.005_f32 * quant_scale).clamp(0.001, 0.2);
                let re = (self.fft_scratch[k].re / step).round() * step;
                let im = (self.fft_scratch[k].im / step).round() * step;
                self.fft_scratch[k] = Complex::new(re, im);
            }

            // Enforce conjugate symmetry for real signal
            if k > 0 && k < half_bins {
                self.fft_scratch[FFT_SIZE - k] = self.fft_scratch[k].conj();
            }
        }

        // 7. Inverse FFT
        Fft1024::inverse(&mut self.fft_scratch[..]);

        // 8. Synthesis windowing and Overlap-Add into output FIFO
        for (n, c) in self.fft_scratch.iter().enumerate() {
            self.output_fifo[ch][n] += c.re * self.window[n];
        }
    }

    pub(crate) fn process(
        &mut self,
        inputs: CodecLossNodeInputs,
        outputs: &mut CodecLossNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let _guard = crate::dsp::ScopedFlushDenormal::new();
        let in_buf = inputs.r#in;
        let channels = in_buf
            .as_ref()
            .map_or_else(|| context.channels.max(1), |b| b.channels());
        if context.sample_rate > 0.0 && (self.sample_rate - context.sample_rate as f32).abs() > 0.1
        {
            self.sample_rate = context.sample_rate as f32;
        }
        let sr = self.sample_rate.max(1000.0);

        let bitrate_val = inputs.bitrate.base().clamp(8.0, 320.0);
        let masking_val = inputs.masking.base().clamp(0.0, 1.0);
        let packet_loss_val = inputs.packet_loss.base().clamp(0.0, 1.0);
        let bw_val = inputs.bandwidth.base().clamp(0.1, 1.0);

        let mut out_buffer = pool.get_audio_buffer_zeroed(frames, channels);
        let raw_out = out_buffer.as_raw_mut();

        if let Some(mut in_audio) = in_buf {
            in_audio.bake_gain();
            let raw_in = in_audio.as_raw();

            for i in 0..frames {
                for ch in 0..channels.min(2) {
                    let sample = raw_in[i * channels + ch];
                    self.input_fifo[ch][self.fifo_pos] = sample;

                    // Read from output FIFO
                    let out_sample = self.output_fifo[ch][0];
                    raw_out[i * channels + ch] = out_sample;

                    // Shift output FIFO left by 1
                    for n in 0..(FFT_SIZE - 1) {
                        self.output_fifo[ch][n] = self.output_fifo[ch][n + 1];
                    }
                    self.output_fifo[ch][FFT_SIZE - 1] = 0.0;
                }

                // Advance FIFO index
                self.fifo_pos += 1;

                // When we have accumulated a full HOP_SIZE (512 samples)
                if self.fifo_pos >= HOP_SIZE {
                    for ch in 0..channels.min(2) {
                        self.process_spectral_frame(
                            ch,
                            bitrate_val,
                            masking_val,
                            packet_loss_val,
                            bw_val,
                            sr,
                        );

                        // Shift input FIFO by HOP_SIZE
                        for n in 0..(FFT_SIZE - HOP_SIZE) {
                            self.input_fifo[ch][n] = self.input_fifo[ch][n + HOP_SIZE];
                        }
                        self.input_fifo[ch][(FFT_SIZE - HOP_SIZE)..FFT_SIZE].fill(0.0);
                    }
                    self.fifo_pos = 0;
                }
            }
            pool.return_audio_buffer(in_audio);
        }

        outputs.set_out(out_buffer, pool);
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec::Vec;

    use super::*;
    use crate::graph::{DataBatch, DataValue, GraphNode};

    #[test]
    fn test_codec_loss_bitrate_reduction_removes_high_frequencies() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let mut node = CodecLossNode::default();
        let mut pool = AudioBufferPool::new();
        let sr = 44100.0f32;
        let context = ProcessContext {
            sample_rate: sr as f64,
            channels: 1,
            ..Default::default()
        };

        // Generate combined signal: 1000 Hz tone + 14000 Hz tone
        let block_size = 512;
        let total_blocks = 16; // ~185 ms
        let total_samples = block_size * total_blocks;

        let mut out_samples = Vec::with_capacity(total_samples);

        for block_idx in 0..total_blocks {
            let mut in_buf = pool.get_audio_buffer(block_size, 1);
            let raw = in_buf.as_raw_mut();
            for (i, s) in raw.iter_mut().enumerate().take(block_size) {
                let sample_idx = block_idx * block_size + i;
                let t = sample_idx as f32 / sr;
                let s_1k = (2.0 * PI * 1000.0 * t).sin() * 0.5;
                let s_14k = (2.0 * PI * 14000.0 * t).sin() * 0.5;
                *s = s_1k + s_14k;
            }

            let inputs = DataBatch::new(vec![
                DataValue::Audio(in_buf),
                DataValue::Control(32.0), // 32 kbps (cutoff ~9.5 kHz)
                DataValue::Control(0.8),  // masking = 0.8
                DataValue::Control(0.0),  // packet_loss = 0.0
                DataValue::Control(1.0),  // bandwidth = 1.0
            ]);

            let outputs = node.process_buffer(inputs, block_size, &mut pool, &context);
            let DataValue::Audio(out_buf) = &outputs[0] else {
                panic!("Expected audio output");
            };

            out_samples.extend_from_slice(out_buf.as_raw());
        }

        // Measure steady-state power of 1 kHz and 14 kHz via discrete Goertzel / correlation
        let steady_state = &out_samples[(HOP_SIZE * 2)..];
        assert!(steady_state.len() >= 2048);

        let mut cos_1k = 0.0f32;
        let mut sin_1k = 0.0f32;
        let mut cos_14k = 0.0f32;
        let mut sin_14k = 0.0f32;

        let n_samples = steady_state.len() as f32;
        for (i, &s) in steady_state.iter().enumerate() {
            let t = i as f32 / sr;
            let w_1k = 2.0 * PI * 1000.0 * t;
            let w_14k = 2.0 * PI * 14000.0 * t;
            cos_1k += s * w_1k.cos();
            sin_1k += s * w_1k.sin();
            cos_14k += s * w_14k.cos();
            sin_14k += s * w_14k.sin();
        }

        let power_1k = cos_1k.hypot(sin_1k) / n_samples;
        let power_14k = cos_14k.hypot(sin_14k) / n_samples;

        // 1 kHz fundamental (input amplitude 0.5) should be strongly preserved (exact coeff ~0.125)
        assert!(
            power_1k > 0.10,
            "1 kHz fundamental should be preserved, got {power_1k}"
        );

        // 14 kHz should be attenuated by > 40 dB relative to 1 kHz (< 0.01x ratio)
        let ratio = power_14k / power_1k;
        assert!(
            ratio < 0.01,
            "14 kHz above 32 kbps cutoff should drop by >40 dB, got ratio {ratio}"
        );

        crate::buffer_pool::set_allow_pool_expansion(false);
    }
}
