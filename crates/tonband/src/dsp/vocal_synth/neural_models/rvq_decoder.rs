//! Pure-Rust residual vector quantization (RVQ) `.safetensors` speech vocoder decoder.
//!
//! Loads `speech_vocoder.rvq.{q}.weight`, `speech_vocoder.upsample_conv.weight`, and optional
//! `speech_vocoder.upsample_conv.bias` tensors without requiring an external sibling workspace.

use alloc::{format, vec, vec::Vec};
use core::f32::consts::TAU;
use std::path::Path;

use super::svs::ops::{parse_safetensors_views, read_safetensors_bytes};

const MAX_RVQ_CODEBOOKS: usize = 32;
const FRAME_SAMPLES_16KHZ: usize = 320;
const SR_16KHZ_F32: f32 = 16_000.0;
const SPEECH_FUNDAMENTAL_HZ: f32 = 220.0;

/// In-process RVQ neural speech codec decoder (`speech_vocoder.safetensors`).
#[derive(Debug, Clone)]
pub(super) struct AudioSpeechDecoder {
    /// Output waveform sample rate (`24_000 Hz`).
    pub sample_rate_hz: u32,
    /// Samples synthesized per discrete codec frame (`480` = 20 ms at 24 kHz).
    pub upsample_stride: usize,
    /// Primary (level-0) codebook embedding table `[vocab_size, latent_dim]`.
    pub codebook: Vec<f32>,
    /// Multi-level RVQ codebook tables `[num_quantizers][vocab_size * latent_dim]`.
    pub rvq_codebooks: Vec<Vec<f32>>,
    /// Transposed convolution projection weights `[upsample_stride, latent_dim]`.
    pub upsample_conv_weight: Vec<f32>,
    /// Transposed convolution projection bias `[upsample_stride]`.
    pub upsample_conv_bias: Vec<f32>,
    /// Latent embedding dimension (`latent_dim`).
    pub latent_dim: usize,
}

impl AudioSpeechDecoder {
    /// Loads an [`AudioSpeechDecoder`] from a `.safetensors` checkpoint path.
    #[must_use]
    pub fn load_from_path(
        path: &Path,
        sample_rate_hz: u32,
        vocab_size: usize,
        latent_dim: usize,
        upsample_stride: usize,
    ) -> Option<Self> {
        if vocab_size == 0 || latent_dim == 0 || upsample_stride == 0 {
            return None;
        }
        let raw_bytes = read_safetensors_bytes(path)?;
        let (tensors, _raw_fp) = parse_safetensors_views(&raw_bytes)?;
        let expected_cb_len = vocab_size.checked_mul(latent_dim)?;
        let expected_conv_w = upsample_stride.checked_mul(latent_dim)?;

        let mut rvq_codebooks = Vec::new();
        for q_idx in 0..MAX_RVQ_CODEBOOKS {
            let key = format!("speech_vocoder.rvq.{q_idx}.weight");
            let Some(tensor) = tensors.get(&key) else {
                break;
            };
            if tensor.len() != expected_cb_len {
                crate::logging::debug!(
                    "RVQ codebook {key} length {} != expected {expected_cb_len}",
                    tensor.len()
                );
                return None;
            }
            rvq_codebooks.push(tensor.to_vec());
        }
        let codebook = rvq_codebooks.first()?.clone();

        let conv_weight = tensors.get("speech_vocoder.upsample_conv.weight")?;
        if conv_weight.len() != expected_conv_w {
            return None;
        }
        let upsample_conv_weight = conv_weight.to_vec();
        let upsample_conv_bias = match tensors.get("speech_vocoder.upsample_conv.bias") {
            Some(bias) if bias.len() == upsample_stride => bias.to_vec(),
            Some(_) => return None,
            None => vec![0.0_f32; upsample_stride],
        };

        Some(Self {
            sample_rate_hz: sample_rate_hz.max(1),
            upsample_stride,
            codebook,
            rvq_codebooks,
            upsample_conv_weight,
            upsample_conv_bias,
            latent_dim,
        })
    }

    /// Quantizes `16,000 Hz` mono `f32` PCM into multi-level RVQ token frames.
    #[must_use]
    pub fn encode_pcm_to_rvq_tokens(&self, pcm_16khz: &[f32], max_tokens: usize) -> Vec<Vec<u32>> {
        if pcm_16khz.is_empty() || max_tokens == 0 {
            return Vec::new();
        }
        let d = self.latent_dim.max(1);
        let vocab = self.codebook.len().checked_div(d).map_or(1, |v| v.max(1));
        let num_q = self.rvq_codebooks.len().max(1);
        let mut frames_out = Vec::with_capacity(
            pcm_16khz
                .len()
                .div_ceil(FRAME_SAMPLES_16KHZ)
                .min(max_tokens),
        );
        let mut residual = vec![0.0_f32; d];
        for (frame_idx, chunk) in pcm_16khz
            .chunks(FRAME_SAMPLES_16KHZ)
            .take(max_tokens)
            .enumerate()
        {
            let chunk_len_f = chunk.len().max(1) as f32;
            for (h, feat) in residual.iter_mut().enumerate() {
                let harmonic = (h + 1) as f32;
                let mut corr = 0.0_f32;
                for (s, &sample) in chunk.iter().enumerate() {
                    let sample_pos = frame_idx * FRAME_SAMPLES_16KHZ + s;
                    let phase = (sample_pos as f32) / SR_16KHZ_F32;
                    corr += sample * libm::sinf(TAU * SPEECH_FUNDAMENTAL_HZ * harmonic * phase);
                }
                *feat = (2.0_f32 * corr) / chunk_len_f;
            }
            let mut frame_codes = Vec::with_capacity(num_q);
            for q_idx in 0..num_q {
                let cb = match self.rvq_codebooks.get(q_idx) {
                    Some(book) => book,
                    None => &self.codebook,
                };
                let mut best_row = 0usize;
                let mut best_dist = f32::INFINITY;
                for row_idx in 0..vocab {
                    let Some(code_row) = cb.get(row_idx * d..(row_idx + 1) * d) else {
                        break;
                    };
                    let dist: f32 = residual
                        .iter()
                        .zip(code_row.iter())
                        .map(|(&a, &b)| {
                            let diff = a - b;
                            diff * diff
                        })
                        .sum();
                    if dist < best_dist {
                        best_dist = dist;
                        best_row = row_idx;
                    }
                }
                if let Some(chosen_row) = cb.get(best_row * d..(best_row + 1) * d) {
                    for (res_val, &c_val) in residual.iter_mut().zip(chosen_row.iter()) {
                        *res_val -= c_val;
                    }
                }
                frame_codes.push(best_row as u32);
            }
            frames_out.push(frame_codes);
        }
        frames_out
    }

    /// Synthesizes mono `f32` PCM from multi-codebook RVQ token frames.
    #[must_use]
    pub fn synthesize_rvq_tokens(&self, rvq_frames: &[Vec<u32>]) -> Vec<f32> {
        let d = self.latent_dim.max(1);
        let stride = self.upsample_stride.max(1);
        if self.upsample_conv_weight.len() != stride.saturating_mul(d) {
            return Vec::new();
        }
        let vocab = self.codebook.len().checked_div(d).map_or(1, |v| v.max(1));
        let mut pcm = Vec::with_capacity(rvq_frames.len().saturating_mul(stride));
        let mut summed_latent = vec![0.0_f32; d];
        for frame_codes in rvq_frames {
            summed_latent.fill(0.0);
            for (q_idx, &tok) in frame_codes.iter().enumerate() {
                let cb = match self.rvq_codebooks.get(q_idx) {
                    Some(book) => book,
                    None => &self.codebook,
                };
                let row_idx = (tok as usize) % vocab;
                if let Some(row) = cb.get(row_idx * d..(row_idx + 1) * d) {
                    for (acc, &v) in summed_latent.iter_mut().zip(row.iter()) {
                        *acc += v;
                    }
                }
            }
            for s in 0..stride {
                let Some(w_row) = self.upsample_conv_weight.get(s * d..(s + 1) * d) else {
                    break;
                };
                let mut acc = self.upsample_conv_bias.get(s).copied().unwrap_or(0.0_f32);
                for (&w, &x) in w_row.iter().zip(summed_latent.iter()) {
                    acc += w * x;
                }
                pcm.push(acc.clamp(-1.0_f32, 1.0_f32));
            }
        }
        pcm
    }
}
