//! Real-time audio time-stretching and pitch-shifting node using phase vocoder DSP.

use alloc::{vec, vec::Vec};

use audio_engine_macros::audio_node;

use crate::{
    dsp::{
        ScopedFlushDenormal,
        microfft_wrapper::{Fft2048, FftImpl},
        time_stretch::ElastiqueStretch,
    },
    fast_math::FastMathExt,
    graph::{AudioBufferExt, AudioBufferPool, ProcessContext},
};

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
}

impl Default for TimeStretchNode {
    fn default() -> Self {
        Self::new()
    }
}

impl TimeStretchNode {
    /// Creates a new `TimeStretchNode` with pre-allocated DSP stretchers and buffers.
    #[must_use]
    pub fn new() -> Self {
        let max_channels = 16;
        let mut stretchers = Vec::with_capacity(max_channels);
        for _ in 0..max_channels {
            stretchers.push(ElastiqueStretch::<Fft2048>::new_streaming(512));
        }
        let max_block = 8192;
        Self {
            time_ratio: 1.0,
            pitch: 0.0,
            mode: 0.0,
            grain_size: 50.0,
            formant_preserve: 0.0,
            transient_sensitivity: 0.5,
            stretchers,
            in_scratch: vec![0.0; max_block],
            out_scratch: vec![0.0; max_block],
        }
    }

    /// Pre-allocates scratch buffers for `max_frames` so `process()` never allocates.
    pub fn activate_impl(&mut self, _sample_rate: f64, max_frames: usize) {
        let needed = max_frames.max(8192);
        if self.in_scratch.len() < needed {
            self.in_scratch.resize(needed, 0.0);
        }
        if self.out_scratch.len() < needed {
            self.out_scratch.resize(needed, 0.0);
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

        self.time_ratio = inputs.time_ratio.base().clamp(0.1, 10.0);
        self.pitch = inputs.pitch.base().clamp(-24.0, 24.0);
        self.mode = inputs.mode.base().clamp(0.0, 2.0);
        self.grain_size = inputs.grain_size.base().clamp(5.0, 200.0);
        self.formant_preserve = inputs.formant_preserve.base().clamp(0.0, 1.0);
        self.transient_sensitivity = inputs.transient_sensitivity.base().clamp(0.0, 1.0);

        let pitch_ratio = crate::fast_math::semitone_ratio(self.pitch);

        let mode_int = self.mode.fast_round() as u8;
        let preserve_formants = match mode_int {
            1 => self.formant_preserve > 0.5,
            2 => true,
            _ => false,
        };

        let channels = context.channels.max(1).min(self.stretchers.len());
        let valid_frames = frames
            .min(self.in_scratch.len())
            .min(self.out_scratch.len());

        let in_raw = audio_in.as_raw();
        let mut out_buf = pool.get_audio_buffer_zeroed(frames, channels);
        let out_raw = out_buf.as_raw_mut();

        for (ch, stretcher) in self.stretchers.iter_mut().enumerate().take(channels) {
            for (i, slot) in self.in_scratch.iter_mut().enumerate().take(valid_frames) {
                let idx = i * channels + ch;
                let s = in_raw.get(idx).copied().unwrap_or(0.0);
                *slot = if s.is_finite() { s } else { 0.0 };
            }

            stretcher.process_block(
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
        node.reset_impl();
        assert!(node.in_scratch.iter().all(|&s| s == 0.0));
        assert!(node.out_scratch.iter().all(|&s| s == 0.0));
    }
}
