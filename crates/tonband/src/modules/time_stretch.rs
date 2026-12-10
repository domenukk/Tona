//! Real-time audio time-stretching and pitch-shifting node using phase vocoder DSP.

use alloc::{vec, vec::Vec};

use audio_engine_macros::audio_node;

use crate::{
    dsp::{
        ScopedFlushDenormal,
        microfft_wrapper::{Fft2048, FftImpl},
        time_stretch::{
            DEFAULT_CEPSTRAL_QUEFRENCY_DIVISOR, DEFAULT_TRANSIENT_SENSITIVITY, ElastiqueStretch,
            StereoBlockBuffers,
        },
    },
    fast_math::FastMathExt,
    graph::{AudioBufferExt, AudioBufferPool, ProcessContext},
};

const DEFAULT_TIME_RATIO: f32 = 1.0;
const MIN_NODE_TIME_RATIO: f32 = 0.1;
const MAX_NODE_TIME_RATIO: f32 = 10.0;
const DEFAULT_PITCH_SEMITONES: f32 = 0.0;
const MIN_PITCH_SEMITONES: f32 = -24.0;
const MAX_PITCH_SEMITONES: f32 = 24.0;
const DEFAULT_MODE: f32 = 0.0;
const MIN_MODE: f32 = 0.0;
const MAX_MODE: f32 = 2.0;
const DEFAULT_GRAIN_SIZE_MS: f32 = 50.0;
const MIN_GRAIN_SIZE_MS: f32 = 5.0;
const MAX_GRAIN_SIZE_MS: f32 = 200.0;
const DEFAULT_FORMANT_PRESERVE: f32 = 0.0;
const MAX_NODE_CHANNELS: usize = 16;
const DEFAULT_SCRATCH_FRAMES: usize = 8192;
const STREAMING_HOP_FRAMES: usize = 512;
const TEXTURE_MAX_CEPSTRAL_DIVISOR: f32 = 56.0;
const TEXTURE_MIN_CEPSTRAL_DIVISOR: f32 = 12.0;

/// High-quality time stretch and pitch shift processing node.
///
/// Supports Beat-Sync, Complex (Phase Vocoder), and Formant-Preserving Texture modes,
/// with pitch shifting from -24.0 to +24.0 semitones.
#[audio_node]
#[node(name = "TimeStretch", doc = "docs/modules/time_stretch.md", bypassable)]
#[inputs(
    r#in(Audio, required, doc = "Input Audio Stream"),
    time_ratio(
        Control,
        Audio,
        default = 1.0,
        min = 0.1,
        max = 10.0,
        label = "Time Ratio",
        doc = "Time ratio / speed multiplier (1.0 = normal speed, 2.0 = half speed)"
    ),
    pitch(
        Control,
        Audio,
        default = 0.0,
        min = -24.0,
        max = 24.0,
        label = "Pitch",
        unit = "st",
        doc = "Pitch shift in semitones (-24 to +24)"
    ),
    mode(
        Control,
        default = 0.0,
        min = 0.0,
        max = 2.0,
        integer,
        label = "Mode",
        doc = "0: Beat-Sync, 1: Complex, 2: Texture"
    ),
    grain_size(
        Control,
        default = 50.0,
        min = 5.0,
        max = 200.0,
        label = "Grain Size",
        unit = "ms",
        doc = "Grain size for Texture mode"
    ),
    formant_preserve(
        Control,
        default = 0.0,
        min = 0.0,
        max = 1.0,
        integer,
        label = "Formant Preserve",
        doc = "Formant preservation (0: off, 1: on)"
    ),
    transient_sensitivity(
        Control,
        default = 0.5,
        min = 0.0,
        max = 1.0,
        label = "Transient Sensitivity",
        doc = "Transient locking sensitivity"
    )
)]
#[outputs(out(Audio, required, doc = "Stretched Output"))]
#[derive(Debug)]
pub struct TimeStretchNode {
    /// Time stretch ratio multiplier (1.0 = 100% normal speed).
    pub time_ratio: f32,
    /// Pitch shift in semitones.
    pub pitch: f32,
    /// Operating mode (0: Beat-Sync, 1: Complex, 2: Texture).
    pub mode: f32,
    /// Grain size in milliseconds for Texture mode.
    pub grain_size: f32,
    /// Formant preservation flag / blend (0.0: off, 1.0: on).
    pub formant_preserve: f32,
    /// Transient locking sensitivity in [0.0, 1.0].
    pub transient_sensitivity: f32,

    stretchers: Vec<ElastiqueStretch<Fft2048>>,
    in_scratch: Vec<f32>,
    out_scratch: Vec<f32>,
    in_scratch_r: Vec<f32>,
    out_scratch_r: Vec<f32>,
}

impl Default for TimeStretchNode {
    fn default() -> Self {
        Self::new()
    }
}

#[inline]
const fn sanitize_param(val: f32, default: f32, min: f32, max: f32) -> f32 {
    if val.is_finite() {
        val.clamp(min, max)
    } else {
        default
    }
}

impl TimeStretchNode {
    /// Creates a new `TimeStretchNode` with pre-allocated DSP stretchers and buffers.
    #[must_use]
    pub fn new() -> Self {
        let mut stretchers = Vec::with_capacity(MAX_NODE_CHANNELS);
        for _ in 0..MAX_NODE_CHANNELS {
            stretchers.push(ElastiqueStretch::<Fft2048>::new_streaming(
                STREAMING_HOP_FRAMES,
            ));
        }
        Self {
            time_ratio: DEFAULT_TIME_RATIO,
            pitch: DEFAULT_PITCH_SEMITONES,
            mode: DEFAULT_MODE,
            grain_size: DEFAULT_GRAIN_SIZE_MS,
            formant_preserve: DEFAULT_FORMANT_PRESERVE,
            transient_sensitivity: DEFAULT_TRANSIENT_SENSITIVITY,
            stretchers,
            in_scratch: vec![0.0; DEFAULT_SCRATCH_FRAMES],
            out_scratch: vec![0.0; DEFAULT_SCRATCH_FRAMES],
            in_scratch_r: vec![0.0; DEFAULT_SCRATCH_FRAMES],
            out_scratch_r: vec![0.0; DEFAULT_SCRATCH_FRAMES],
        }
    }

    /// Pre-allocates scratch buffers for `max_frames` so `process()` never allocates.
    pub fn activate_impl(&mut self, _sample_rate: f64, max_frames: usize) {
        let needed = max_frames.max(DEFAULT_SCRATCH_FRAMES);
        if self.in_scratch.len() < needed {
            self.in_scratch.resize(needed, 0.0);
        }
        if self.out_scratch.len() < needed {
            self.out_scratch.resize(needed, 0.0);
        }
        if self.in_scratch_r.len() < needed {
            self.in_scratch_r.resize(needed, 0.0);
        }
        if self.out_scratch_r.len() < needed {
            self.out_scratch_r.resize(needed, 0.0);
        }
    }

    /// Returns the Plugin Delay Compensation (PDC) latency in samples.
    #[must_use]
    pub fn latency_samples_impl(&self) -> u32 {
        self.stretchers
            .first()
            .map_or(Fft2048::SIZE as u32, |s| s.latency_samples() as u32)
    }

    /// Resets all internal phase vocoder stretch states.
    pub fn reset_impl(&mut self) {
        for s in &mut self.stretchers {
            s.reset();
        }
        self.in_scratch.fill(0.0);
        self.out_scratch.fill(0.0);
        self.in_scratch_r.fill(0.0);
        self.out_scratch_r.fill(0.0);
    }

    pub(crate) fn process(
        &mut self,
        inputs: TimeStretchNodeInputs,
        outputs: &mut TimeStretchNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let _denormal_guard = ScopedFlushDenormal::new();

        let audio_in = inputs.r#in.unwrap_or_zeroed(frames, context.channels, pool);

        if frames == 0 {
            outputs.set_out(audio_in, pool);
            return;
        }

        self.time_ratio = sanitize_param(
            inputs.time_ratio.base(),
            DEFAULT_TIME_RATIO,
            MIN_NODE_TIME_RATIO,
            MAX_NODE_TIME_RATIO,
        );
        self.pitch = sanitize_param(
            inputs.pitch.base(),
            DEFAULT_PITCH_SEMITONES,
            MIN_PITCH_SEMITONES,
            MAX_PITCH_SEMITONES,
        );
        self.mode = sanitize_param(inputs.mode.base(), DEFAULT_MODE, MIN_MODE, MAX_MODE);
        self.grain_size = sanitize_param(
            inputs.grain_size.base(),
            DEFAULT_GRAIN_SIZE_MS,
            MIN_GRAIN_SIZE_MS,
            MAX_GRAIN_SIZE_MS,
        );
        self.formant_preserve = sanitize_param(
            inputs.formant_preserve.base(),
            DEFAULT_FORMANT_PRESERVE,
            0.0,
            1.0,
        );
        self.transient_sensitivity = sanitize_param(
            inputs.transient_sensitivity.base(),
            DEFAULT_TRANSIENT_SENSITIVITY,
            0.0,
            1.0,
        );

        let pitch_ratio = crate::fast_math::semitone_ratio(self.pitch);
        let mode_int = self.mode.fast_round() as u8;
        let (preserve_formants, effective_transient_sens, cepstral_divisor) = match mode_int {
            1 => (
                self.formant_preserve > 0.5,
                self.transient_sensitivity,
                DEFAULT_CEPSTRAL_QUEFRENCY_DIVISOR,
            ),
            2 => {
                let norm_grain = ((self.grain_size - MIN_GRAIN_SIZE_MS)
                    / (MAX_GRAIN_SIZE_MS - MIN_GRAIN_SIZE_MS))
                    .clamp(0.0, 1.0);
                let raw_div = (TEXTURE_MAX_CEPSTRAL_DIVISOR
                    - (TEXTURE_MAX_CEPSTRAL_DIVISOR - TEXTURE_MIN_CEPSTRAL_DIVISOR) * norm_grain)
                    .fast_round() as usize;
                let tex_div = if raw_div == DEFAULT_CEPSTRAL_QUEFRENCY_DIVISOR {
                    DEFAULT_CEPSTRAL_QUEFRENCY_DIVISOR + 1
                } else {
                    raw_div
                };
                (
                    true,
                    (self.transient_sensitivity * 0.5).clamp(0.0, 1.0),
                    tex_div,
                )
            }
            _ => (
                self.formant_preserve > 0.5,
                (0.5 + 0.5 * self.transient_sensitivity).clamp(0.0, 1.0),
                DEFAULT_CEPSTRAL_QUEFRENCY_DIVISOR,
            ),
        };

        let channels = context.channels.max(1).min(self.stretchers.len());
        let valid_frames = frames
            .min(self.in_scratch.len())
            .min(self.out_scratch.len())
            .min(self.in_scratch_r.len())
            .min(self.out_scratch_r.len());

        for stretcher in self.stretchers.iter_mut().take(channels) {
            stretcher.transient_sensitivity = effective_transient_sens;
            stretcher.cepstral_quefrency_divisor = cepstral_divisor;
        }

        let in_raw = audio_in.as_raw();
        let mut out_buf = pool.get_audio_buffer_zeroed(frames, channels);
        let out_raw = out_buf.as_raw_mut();

        let mut ch = 0;
        while ch + 1 < channels {
            for i in 0..valid_frames {
                let base = i * channels + ch;
                let s_l = if base < in_raw.len() {
                    in_raw[base]
                } else {
                    0.0
                };
                let s_r = if base + 1 < in_raw.len() {
                    in_raw[base + 1]
                } else {
                    0.0
                };
                self.in_scratch[i] = if s_l.is_finite() { s_l } else { 0.0 };
                self.in_scratch_r[i] = if s_r.is_finite() { s_r } else { 0.0 };
            }

            let (left_part, right_part) = self.stretchers.split_at_mut(ch + 1);
            left_part[ch].process_stereo_block(
                &mut right_part[0],
                StereoBlockBuffers {
                    left_in: &self.in_scratch[..valid_frames],
                    right_in: &self.in_scratch_r[..valid_frames],
                    left_out: &mut self.out_scratch[..valid_frames],
                    right_out: &mut self.out_scratch_r[..valid_frames],
                },
                self.time_ratio,
                pitch_ratio,
                preserve_formants,
            );

            for i in 0..valid_frames {
                let base = i * channels + ch;
                if base + 1 < out_raw.len() {
                    let out_l = self.out_scratch[i];
                    let out_r = self.out_scratch_r[i];
                    out_raw[base] = if out_l.is_finite() { out_l } else { 0.0 };
                    out_raw[base + 1] = if out_r.is_finite() { out_r } else { 0.0 };
                }
            }
            ch += 2;
        }

        if ch < channels {
            for (i, slot) in self.in_scratch.iter_mut().enumerate().take(valid_frames) {
                let idx = i * channels + ch;
                let s = if idx < in_raw.len() { in_raw[idx] } else { 0.0 };
                *slot = if s.is_finite() { s } else { 0.0 };
            }

            self.stretchers[ch].process_block(
                &self.in_scratch[..valid_frames],
                &mut self.out_scratch[..valid_frames],
                self.time_ratio,
                pitch_ratio,
                preserve_formants,
            );

            for (i, &out_s) in self.out_scratch.iter().enumerate().take(valid_frames) {
                let idx = i * channels + ch;
                if idx < out_raw.len() {
                    out_raw[idx] = if out_s.is_finite() { out_s } else { 0.0 };
                }
            }
        }

        pool.return_audio_buffer(audio_in);
        outputs.set_out(out_buf, pool);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode};

    const SAMPLE_RATE: f64 = 44100.0;
    const FRAMES: usize = 256;

    #[test]
    fn test_time_stretch_default() {
        let node = TimeStretchNode::default();
        assert_eq!(node.time_ratio, 1.0);
        assert_eq!(node.pitch, 0.0);
        assert_eq!(node.mode, 0.0);
        assert_eq!(node.grain_size, 50.0);
        assert_eq!(node.formant_preserve, 0.0);
        assert_eq!(node.transient_sensitivity, 0.5);
    }

    #[test]
    fn test_time_stretch_new_equals_default() {
        let a = TimeStretchNode::new();
        let b = TimeStretchNode::default();
        assert_eq!(a.time_ratio, b.time_ratio);
        assert_eq!(a.pitch, b.pitch);
        assert_eq!(a.mode, b.mode);
    }

    #[test]
    fn test_time_stretch_process_audio() {
        let mut node = TimeStretchNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = crate::test_utils::make_context(2, SAMPLE_RATE);

        let in_buf = crate::test_utils::sine_buffer(&mut pool, 440.0, FRAMES, SAMPLE_RATE);
        let batch = DataBatch::new(alloc::vec![
            DataValue::Audio(in_buf),
            DataValue::Control(1.5), // time_ratio
            DataValue::Control(2.0), // pitch shift +2 st
            DataValue::Control(1.0), // Complex mode
            DataValue::Control(50.0),
            DataValue::Control(1.0), // formant_preserve on
            DataValue::Control(0.5),
        ]);

        let out = node.process_buffer(batch, FRAMES, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected audio output buffer");
        };

        assert_eq!(out_buf.frames(), FRAMES);
        assert_eq!(out_buf.channels(), 2);
    }

    #[test]
    fn test_time_stretch_silence_passthrough() {
        let mut node = TimeStretchNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = crate::test_utils::make_context(1, SAMPLE_RATE);

        let in_buf = pool.get_audio_buffer_zeroed(FRAMES, 1);
        let batch = DataBatch::new(alloc::vec![
            DataValue::Audio(in_buf),
            DataValue::Control(1.0),
            DataValue::Control(0.0),
            DataValue::Control(0.0),
            DataValue::Control(50.0),
            DataValue::Control(0.0),
            DataValue::Control(0.5),
        ]);

        let out = node.process_buffer(batch, FRAMES, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected audio output buffer");
        };

        let max_abs = out_buf
            .as_raw()
            .iter()
            .fold(0.0_f32, |acc, &s| acc.max(s.abs()));
        assert!(
            max_abs < 1e-5,
            "Silent input should yield near-silent output, got max_abs={max_abs}"
        );
    }

    #[test]
    fn test_time_stretch_reset_clears_buffers() {
        let mut node = TimeStretchNode::default();
        node.in_scratch.fill(1.0);
        node.out_scratch.fill(1.0);
        node.in_scratch_r.fill(1.0);
        node.out_scratch_r.fill(1.0);
        node.reset_impl();
        assert!(node.in_scratch.iter().all(|&s| s == 0.0));
        assert!(node.out_scratch.iter().all(|&s| s == 0.0));
        assert!(node.in_scratch_r.iter().all(|&s| s == 0.0));
        assert!(node.out_scratch_r.iter().all(|&s| s == 0.0));
    }

    #[test]
    fn test_time_stretch_stereo_phase_locking_and_modes() {
        let mut pool = AudioBufferPool::new();
        let ctx = crate::test_utils::make_context(2, SAMPLE_RATE);

        let mut run_config = |mode: f32, grain_ms: f32, sens: f32| -> Vec<f32> {
            let mut node = TimeStretchNode::new();
            node.activate_impl(SAMPLE_RATE, FRAMES);
            let mut rendered = Vec::with_capacity(FRAMES * 2 * 24);
            for block in 0..24 {
                let mut in_buf = pool.get_audio_buffer_zeroed(FRAMES, 2);
                let raw = in_buf.as_raw_mut();
                for f in 0..FRAMES {
                    let idx = block * FRAMES + f;
                    let t = (idx as f32) / (SAMPLE_RATE as f32);
                    let ph = core::f32::consts::TAU * 440.0 * t;
                    let burst = if idx == 2600 { 0.85 } else { 0.0 };
                    raw[f * 2] = 0.5 * ph.sin() + 0.25 * (ph * 3.0).sin() + burst;
                    raw[f * 2 + 1] = 0.45 * (ph + 0.6).sin() + 0.2 * (ph * 3.0 + 0.6).sin() + burst;
                }
                let batch = DataBatch::new(alloc::vec![
                    DataValue::Audio(in_buf),
                    DataValue::Control(1.6),
                    DataValue::Control(0.0),
                    DataValue::Control(mode),
                    DataValue::Control(grain_ms),
                    DataValue::Control(0.0),
                    DataValue::Control(sens),
                ]);
                let out = node.process_buffer(batch, FRAMES, &mut pool, &ctx);
                let Some(DataValue::Audio(out_buf)) = out.get(0) else {
                    panic!("Expected stereo output");
                };
                rendered.extend_from_slice(out_buf.as_raw());
            }
            rendered
        };

        let beat_sync = run_config(0.0, 50.0, 0.95);
        let complex_low_sens = run_config(1.0, 50.0, 0.05);
        let texture_fine = run_config(2.0, 15.0, 0.5);
        let texture_coarse = run_config(2.0, 185.0, 0.5);

        // Verify steady-state stereo L/R quadrature phase lock (`cos(0.6) ≈ 0.8253`) after 2048-sample PDC.
        let mut dot = 0.0_f64;
        let mut el = 0.0_f64;
        let mut er = 0.0_f64;
        for frame in 3200..5800 {
            let l = f64::from(complex_low_sens[frame * 2]);
            let r = f64::from(complex_low_sens[frame * 2 + 1]);
            dot += l * r;
            el += l * l;
            er += r * r;
        }
        let corr = dot / (el * er).sqrt();
        assert!(
            (corr - 0.6_f64.cos()).abs() <= 0.08,
            "Stereo L/R phase correlation drifted: got {corr:.3}, expected {:.3}",
            0.6_f64.cos()
        );

        // Verify modes, transient_sensitivity, and Texture grain_size actively alter DSP output.
        let diff_sens: f32 = beat_sync
            .iter()
            .zip(complex_low_sens.iter())
            .map(|(a, b)| (a - b).abs())
            .sum();
        let diff_mode: f32 = complex_low_sens
            .iter()
            .zip(texture_fine.iter())
            .map(|(a, b)| (a - b).abs())
            .sum();
        let diff_grain: f32 = texture_fine
            .iter()
            .zip(texture_coarse.iter())
            .map(|(a, b)| (a - b).abs())
            .sum();
        assert!(
            diff_sens > 1.0e-2,
            "transient_sensitivity had no effect: diff={diff_sens}"
        );
        assert!(
            diff_mode > 1.0e-1,
            "Texture mode vs Complex mode had no effect: diff={diff_mode}"
        );
        assert!(
            diff_grain > 1.0e-2,
            "Texture grain_size had no effect: diff={diff_grain}"
        );
    }
}
