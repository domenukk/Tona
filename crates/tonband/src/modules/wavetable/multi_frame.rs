use alloc::{vec, vec::Vec};
use core::f32::consts::PI;

use num_complex::Complex;
use serde::{Deserialize, Serialize};

use super::{MAGNITUDE_EPSILON, TABLE_SIZE};
use crate::dsp::microfft_wrapper::{Fft2048, FftImpl};

/// Supported window types for wavetable frame extraction.
#[repr(u8)]
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
    Default,
    audio_engine_macros::ParamEnum,
)]
pub enum WindowFunction {
    #[param_enum(tag = "rect", aliases = ["rectangular", "none", "boxcar"])]
    Rect = 0,
    #[default]
    #[param_enum(tag = "hann", aliases = ["hanning"])]
    Hann = 1,
    #[param_enum(tag = "blackman")]
    Blackman = 2,
    #[param_enum(tag = "hamming")]
    Hamming = 3,
}

/// Backwards-compatible alias for [`WindowFunction`].
pub type WavetableWindow = WindowFunction;

impl WindowFunction {
    #[must_use]
    pub const fn from_f32(val: f32) -> Self {
        // `f32::round` is not `const` (nor available in `no_std`); adding 0.5
        // before the saturating cast rounds half-up for the non-negative
        // selector range, and negative/NaN inputs saturate to 0 either way.
        match (val + 0.5) as u32 {
            0 => Self::Rect,
            2 => Self::Blackman,
            3 => Self::Hamming,
            _ => Self::Hann,
        }
    }

    #[must_use]
    pub const fn to_f32(self) -> f32 {
        match self {
            Self::Rect => 0.0,
            Self::Hann => 1.0,
            Self::Blackman => 2.0,
            Self::Hamming => 3.0,
        }
    }
}

/// A loaded multi-frame wavetable (e.g., from a WAV file or synthesized buffer).
/// Supports single-cycle multi-frame wavetables.
#[derive(Clone, Debug)]
pub struct MultiFrameWavetable {
    /// Raw sample data, laid out as frames × `frame_size`.
    pub frames: Vec<Vec<f32>>,
    /// Number of samples per frame (single cycle).
    pub frame_size: usize,
    /// Number of frames in this wavetable.
    pub num_frames: usize,
}

impl MultiFrameWavetable {
    /// Creates a multi-frame wavetable from raw sample data.
    /// The data is split into frames of `frame_size` samples each.
    /// Any trailing samples that don't fill a complete frame are discarded.
    #[must_use]
    pub fn from_raw_samples(data: &[f32], frame_size: usize) -> Self {
        let frame_size = if frame_size == 0 {
            TABLE_SIZE
        } else {
            frame_size
        };
        let num_frames = data.len() / frame_size;
        let num_frames = if num_frames == 0 { 1 } else { num_frames };
        let mut frames = Vec::with_capacity(num_frames);
        for i in 0..num_frames {
            let start = i * frame_size;
            let end = start + frame_size;
            if end <= data.len() {
                frames.push(data[start..end].to_vec());
            } else {
                // Partial last frame: pad with zeros.
                let mut frame = vec![0.0; frame_size];
                let available = data.len() - start;
                frame[..available].copy_from_slice(&data[start..]);
                frames.push(frame);
            }
        }
        Self {
            frames,
            frame_size,
            num_frames,
        }
    }

    /// Slices raw PCM audio data into pitch-synchronous, windowed, phase-normalized wavetable frames.
    /// Slices into `frame_size` single cycles, computes FFT frames via `Fft2048`,
    /// normalizes fundamental phases, and scales peak/fundamental energy.
    #[must_use]
    pub fn from_sample(
        data: &[f32],
        frame_size: usize,
        window: WavetableWindow,
        normalize_phase: bool,
    ) -> Self {
        let frame_size = if frame_size == 0 {
            TABLE_SIZE
        } else {
            frame_size
        };
        if data.is_empty() {
            return Self {
                frames: vec![vec![0.0; frame_size]],
                frame_size,
                num_frames: 1,
            };
        }

        let num_target_frames = data.len() / frame_size;
        let num_frames = if num_target_frames == 0 {
            1
        } else {
            num_target_frames
        };
        let mut frames = Vec::with_capacity(num_frames);
        let mut fft_buf = vec![Complex::new(0.0, 0.0); TABLE_SIZE];
        let n_minus_1 = (frame_size.saturating_sub(1)).max(1) as f32;
        let window_weights: Vec<f32> = (0..frame_size)
            .map(|n| {
                let phase_n = 2.0 * PI * n as f32 / n_minus_1;
                match window {
                    WavetableWindow::Hann => 0.5 * (1.0 - crate::fast_math::cos_exact_f32(phase_n)),
                    WavetableWindow::Blackman => {
                        0.42 - 0.5 * crate::fast_math::cos_exact_f32(phase_n)
                            + 0.08 * crate::fast_math::cos_exact_f32(2.0 * phase_n)
                    }
                    WavetableWindow::Hamming => {
                        0.54 - 0.46 * crate::fast_math::cos_exact_f32(phase_n)
                    }
                    WavetableWindow::Rect => 1.0,
                }
            })
            .collect();

        for f_idx in 0..num_frames {
            let start = f_idx * frame_size;
            let end = (start + frame_size).min(data.len());
            let chunk_len = end.saturating_sub(start);
            if chunk_len == 0 {
                break;
            }

            let mut frame = vec![0.0f32; frame_size];
            frame[..chunk_len].copy_from_slice(&data[start..start + chunk_len]);

            for (val, &w) in frame.iter_mut().zip(&window_weights) {
                *val *= w;
            }

            if normalize_phase && frame_size == TABLE_SIZE {
                for (j, c) in fft_buf.iter_mut().enumerate() {
                    *c = Complex::new(frame[j], 0.0);
                }
                Fft2048::forward(&mut fft_buf);

                let mut max_mag = 0.0f32;
                let mut k_fund = 1;
                for (k, c) in fft_buf
                    .iter()
                    .enumerate()
                    .take(64.min(TABLE_SIZE / 2) + 1)
                    .skip(1)
                {
                    let mag = libm::sqrtf(c.re * c.re + c.im * c.im);
                    if mag > max_mag {
                        max_mag = mag;
                        k_fund = k;
                    }
                }

                if max_mag > MAGNITUDE_EPSILON {
                    let phi_fund = libm::atan2f(fft_buf[k_fund].im, fft_buf[k_fund].re);
                    for k in 0..=(TABLE_SIZE / 2) {
                        let shift = -phi_fund * (k as f32 / k_fund as f32);
                        let (sin_s, cos_s) = crate::fast_math::sincos_exact_f32(shift);
                        let re = fft_buf[k].re * cos_s - fft_buf[k].im * sin_s;
                        let im = fft_buf[k].re * sin_s + fft_buf[k].im * cos_s;
                        fft_buf[k] = Complex::new(re, im);
                        if k > 0 && k < TABLE_SIZE / 2 {
                            fft_buf[TABLE_SIZE - k] = Complex::new(re, -im);
                        }
                    }
                    Fft2048::inverse(&mut fft_buf);
                    let scale = 1.0 / (TABLE_SIZE as f32);
                    for j in 0..frame_size {
                        frame[j] = fft_buf[j].re * scale;
                    }
                }
            }

            let mut peak = 0.0f32;
            for &s in &frame {
                let abs_s = s.abs();
                if abs_s > peak {
                    peak = abs_s;
                }
            }
            if peak > 1e-4 {
                let inv_peak = 1.0 / peak;
                for s in &mut frame {
                    *s *= inv_peak;
                }
            }

            frames.push(frame);
        }

        Self {
            num_frames: frames.len(),
            frame_size,
            frames,
        }
    }

    /// Flattens all single-cycle frames into a continuous 1D sample buffer.
    #[must_use]
    pub fn to_flattened_samples(&self) -> Vec<f32> {
        let mut out = Vec::with_capacity(self.frames.len() * self.frame_size);
        for f in &self.frames {
            out.extend_from_slice(f);
        }
        out
    }
}
