use alloc::{boxed::Box, vec::Vec};

use audio_engine_macros::audio_node;

#[cfg(feature = "std")]
use crate::io::stream_reader::{
    DEFAULT_STREAM_RING_FRAMES, SharedDiskStreamPool, StreamOpenError, open_wav_stream,
    open_wav_stream_with_pool,
};
use crate::{
    graph::{AudioBuffer, AudioBufferPool, ProcessContext},
    spooling::{SeekableStreamConsumer, StreamReadOutcome},
};

const MIN_FROZEN_GAIN: f32 = 0.0;
const MAX_FROZEN_GAIN: f32 = 2.0;
const DEFAULT_FROZEN_GAIN: f32 = 1.0;
const MONO_CHANNELS: usize = 1;
const STEREO_DOWNMIX_GAIN: f32 = 0.5;

/// Active backing storage for a [`FrozenTrackNode`].
#[derive(Debug)]
enum FrozenAudioSource {
    /// No frozen audio loaded yet.
    Empty,
    /// Full 32-bit IEEE float in-memory frozen audio buffer (interleaved).
    MemoryFloat32 { samples: Vec<f32>, channels: usize },
    /// Lock-free generation-tagged disk stream consumer (`SharedDiskStreamPool`).
    Stream(Box<SeekableStreamConsumer>),
}

/// A node that plays a pre-rendered (frozen) audio track, bypassing heavy DSP.
///
/// Supports both full-precision 32-bit float in-memory buffers and lock-free,
/// O(1)-seekable disk WAV streaming with native sample rate tracking, transport
/// seeking, and gain scaling (zero allocations and zero locks on the audio thread).
#[audio_node]
#[node(name = "FrozenTrack", doc = "docs/modules/frozen_track.md")]
#[outputs(out(Audio, required, doc = "Frozen Audio Output"))]
pub struct FrozenTrackNode {
    /// Current playback frame offset within the frozen audio source.
    pub frame_position: usize,
    /// Total number of audio frames in the loaded frozen source.
    pub total_frames: usize,
    /// Native sample rate of the frozen audio (Hz), updated on `activate` or load.
    pub sample_rate: f32,
    /// When `true`, synchronizes playback frame on `ctx.transport.position_samples` changes.
    pub sync_to_transport: bool,
    /// Output gain multiplier applied to the frozen audio (`0.0..=2.0`).
    #[parameter(default = 1.0, min = 0.0, max = 2.0, label = "Gain")]
    pub gain: f32,
    source: FrozenAudioSource,
    last_transport_samples: Option<i64>,
    last_stream_outcome: Option<StreamReadOutcome>,
}

impl Default for FrozenTrackNode {
    fn default() -> Self {
        Self::new()
    }
}

impl core::fmt::Debug for FrozenTrackNode {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("FrozenTrackNode")
            .field("frame_position", &self.frame_position)
            .field("total_frames", &self.total_frames)
            .field("sample_rate", &self.sample_rate)
            .field("gain", &self.gain)
            .field("sync_to_transport", &self.sync_to_transport)
            .finish_non_exhaustive()
    }
}

#[inline]
#[must_use]
const fn sanitize_gain(gain: f32) -> f32 {
    if gain.is_finite() {
        gain.clamp(MIN_FROZEN_GAIN, MAX_FROZEN_GAIN)
    } else {
        0.0
    }
}

#[inline]
#[must_use]
const fn sanitize_sample(sample: f32) -> f32 {
    if sample.is_finite() { sample } else { 0.0 }
}

impl FrozenTrackNode {
    /// Creates an empty `FrozenTrackNode` with default gain `1.0` and transport sync enabled.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            frame_position: 0,
            total_frames: 0,
            sample_rate: 0.0,
            sync_to_transport: true,
            gain: DEFAULT_FROZEN_GAIN,
            source: FrozenAudioSource::Empty,
            last_transport_samples: None,
            last_stream_outcome: None,
        }
    }

    /// Updates the node's native sample rate when activated in an audio graph.
    pub fn activate_impl(&mut self, sample_rate: f64, _max_frames: usize) {
        let sr = crate::fast_math::positive_f64_to_f32(sample_rate);
        if sr > 0.0 {
            self.sample_rate = sr;
        }
    }

    /// Resets playback position to frame `0` without allocating on the audio thread.
    pub fn reset_impl(&mut self) {
        self.seek(0);
    }

    /// Returns the node's active sample rate in Hz (`0.0` if neither activated nor loaded).
    #[inline]
    #[must_use]
    pub const fn sample_rate(&self) -> f32 {
        self.sample_rate
    }

    /// Returns `true` when any in-memory or streaming frozen audio is loaded.
    #[inline]
    #[must_use]
    pub const fn has_audio(&self) -> bool {
        !matches!(self.source, FrozenAudioSource::Empty)
    }

    /// Returns `true` when backed by a lock-free disk/pool stream consumer.
    #[inline]
    #[must_use]
    pub const fn is_streaming(&self) -> bool {
        matches!(self.source, FrozenAudioSource::Stream(_))
    }

    /// Returns the most recent streaming read outcome, if backed by a stream consumer.
    #[inline]
    #[must_use]
    pub const fn last_stream_outcome(&self) -> Option<StreamReadOutcome> {
        self.last_stream_outcome
    }

    /// Returns a reference to the attached [`SeekableStreamConsumer`], if streaming.
    #[must_use]
    pub fn stream_consumer(&self) -> Option<&SeekableStreamConsumer> {
        match &self.source {
            FrozenAudioSource::Stream(consumer) => Some(consumer),
            FrozenAudioSource::Empty | FrozenAudioSource::MemoryFloat32 { .. } => None,
        }
    }

    /// Returns a mutable reference to the attached [`SeekableStreamConsumer`], if streaming.
    #[must_use]
    pub fn stream_consumer_mut(&mut self) -> Option<&mut SeekableStreamConsumer> {
        match &mut self.source {
            FrozenAudioSource::Stream(consumer) => Some(consumer),
            FrozenAudioSource::Empty | FrozenAudioSource::MemoryFloat32 { .. } => None,
        }
    }

    /// Loads frozen audio from an [`AudioBuffer`] at full 32-bit float precision (no 16-bit
    /// down-quantization), preserving any sample rate already configured via `activate`.
    pub fn load_frozen_audio(&mut self, audio: &AudioBuffer) {
        let rate = self.sample_rate;
        self.load_frozen_audio_with_rate(audio, rate);
    }

    /// Loads frozen audio from an [`AudioBuffer`] at full 32-bit float precision with an
    /// explicit native sample rate (Hz).
    pub fn load_frozen_audio_with_rate(&mut self, audio: &AudioBuffer, sample_rate: f32) {
        let channels = audio.channels();
        let frames = audio.frames();
        if channels == 0 || frames == 0 {
            self.clear_source();
            if sample_rate.is_finite() && sample_rate > 0.0 {
                self.sample_rate = sample_rate;
            }
            return;
        }
        let sample_count = frames.saturating_mul(channels);
        let samples = audio.as_raw()[..sample_count.min(audio.as_raw().len())].to_vec();
        self.load_frozen_audio_f32(samples, channels, sample_rate);
    }

    /// Loads owned interleaved 32-bit float audio directly without re-encoding or quantization.
    pub fn load_frozen_audio_f32(&mut self, samples: Vec<f32>, channels: usize, sample_rate: f32) {
        if sample_rate.is_finite() && sample_rate > 0.0 {
            self.sample_rate = sample_rate;
        }
        if channels == 0 || samples.is_empty() {
            self.clear_source();
            return;
        }
        self.frame_position = 0;
        self.total_frames = samples.len() / channels;
        self.last_transport_samples = None;
        self.last_stream_outcome = None;
        self.source = FrozenAudioSource::MemoryFloat32 { samples, channels };
    }

    /// Attaches a lock-free [`SeekableStreamConsumer`] for O(1)-seekable streaming playback.
    pub fn load_stream_consumer(&mut self, consumer: SeekableStreamConsumer) {
        self.sample_rate = consumer.sample_rate() as f32;
        self.total_frames = consumer.total_frames().map_or(0, |frames| frames as usize);
        self.frame_position = 0;
        self.last_transport_samples = None;
        self.last_stream_outcome = None;
        self.source = FrozenAudioSource::Stream(Box::new(consumer));
    }

    /// Opens an uncompressed 32-bit float (or PCM) WAV file for lock-free disk-backed
    /// streaming on the global [`SharedDiskStreamPool`].
    ///
    /// # Errors
    /// Returns [`StreamOpenError`] if the WAV file cannot be opened or parsed.
    #[cfg(feature = "std")]
    pub fn load_frozen_wav_stream(
        &mut self,
        path: &std::path::Path,
    ) -> Result<(), StreamOpenError> {
        let consumer = open_wav_stream(path, DEFAULT_STREAM_RING_FRAMES)?;
        self.load_stream_consumer(consumer);
        Ok(())
    }

    /// Opens a WAV file for lock-free disk-backed streaming on an explicit [`SharedDiskStreamPool`].
    ///
    /// # Errors
    /// Returns [`StreamOpenError`] if the WAV file cannot be opened or parsed.
    #[cfg(feature = "std")]
    pub fn load_frozen_wav_stream_with_pool(
        &mut self,
        path: &std::path::Path,
        ring_frames: usize,
        pool: &SharedDiskStreamPool,
    ) -> Result<(), StreamOpenError> {
        let consumer = open_wav_stream_with_pool(path, ring_frames, pool)?;
        self.load_stream_consumer(consumer);
        Ok(())
    }

    /// Explicitly seeks playback to `frame` (real-time safe; posts an O(1) atomic seek when streaming).
    pub fn seek(&mut self, frame: usize) {
        self.frame_position = frame;
        self.last_transport_samples = None;
        if let FrozenAudioSource::Stream(consumer) = &mut self.source {
            let new_gen = consumer.seek(frame as u64);
            crate::logging::debug!(
                "FrozenTrackNode sought stream to frame {frame} (gen={new_gen})"
            );
        }
    }

    fn clear_source(&mut self) {
        self.frame_position = 0;
        self.total_frames = 0;
        self.last_transport_samples = None;
        self.last_stream_outcome = None;
        self.source = FrozenAudioSource::Empty;
    }

    fn resolve_read_frame(&mut self, ctx: &ProcessContext<'_>) -> usize {
        if self.sync_to_transport {
            let transport_samples = ctx.transport.position_samples;
            if self.last_transport_samples != Some(transport_samples) {
                self.frame_position = transport_samples.max(0) as usize;
                self.last_transport_samples = Some(transport_samples);
            }
        }
        self.frame_position
    }

    pub(crate) fn process(
        &mut self,
        _inputs: FrozenTrackNodeInputs,
        outputs: &mut FrozenTrackNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        ctx: &ProcessContext<'_>,
    ) {
        if self.sample_rate <= 0.0 {
            let sr = crate::fast_math::positive_f64_to_f32(ctx.sample_rate);
            if sr > 0.0 {
                self.sample_rate = sr;
            }
        }

        let mut out_buffer = pool.get_audio_buffer_zeroed(frames, ctx.channels);
        if !ctx.transport.playing || frames == 0 || ctx.channels == 0 {
            if !ctx.transport.playing {
                self.last_transport_samples = None;
            }
            outputs.set_out(out_buffer, pool);
            return;
        }

        let read_frame = self.resolve_read_frame(ctx);
        let dst_channels = ctx.channels;
        let gain_params = GainRenderParams {
            has_gain_automation: ctx.param_slice(Self::PARAM_IDX_GAIN).is_some(),
            static_gain: sanitize_gain(self.gain),
            base_gain: self.gain,
            ctx,
        };

        match &mut self.source {
            FrozenAudioSource::Empty => {}
            FrozenAudioSource::MemoryFloat32 { samples, channels } => {
                render_memory_f32(
                    samples,
                    *channels,
                    read_frame,
                    frames,
                    out_buffer.as_raw_mut(),
                    dst_channels,
                    gain_params,
                );
                self.frame_position = read_frame.saturating_add(frames);
            }
            FrozenAudioSource::Stream(consumer) => {
                let raw = out_buffer.as_raw_mut();
                let outcome = consumer.read_frames(read_frame as u64, raw, dst_channels);
                self.last_stream_outcome = Some(outcome);
                apply_gain_in_place(raw, frames, dst_channels, gain_params);
                self.frame_position = read_frame.saturating_add(frames);
            }
        }

        outputs.set_out(out_buffer, pool);
    }
}

#[derive(Clone, Copy)]
struct GainRenderParams<'a> {
    has_gain_automation: bool,
    static_gain: f32,
    base_gain: f32,
    ctx: &'a ProcessContext<'a>,
}

fn render_memory_f32(
    samples: &[f32],
    src_channels: usize,
    read_frame: usize,
    frames: usize,
    dst_raw: &mut [f32],
    dst_channels: usize,
    gain_params: GainRenderParams<'_>,
) {
    let total_frames = samples.len() / src_channels;
    if read_frame >= total_frames {
        return;
    }
    let active_frames = frames.min(total_frames - read_frame);

    for frame in 0..active_frames {
        let gain = if gain_params.has_gain_automation {
            sanitize_gain(gain_params.ctx.param(
                FrozenTrackNode::PARAM_IDX_GAIN,
                frame,
                gain_params.base_gain,
            ))
        } else {
            gain_params.static_gain
        };
        if gain == 0.0 {
            continue;
        }
        let src_base = (read_frame + frame) * src_channels;
        let dst_base = frame * dst_channels;
        if dst_base + dst_channels > dst_raw.len() || src_base + src_channels > samples.len() {
            break;
        }

        if src_channels == MONO_CHANNELS {
            let s = sanitize_sample(samples[src_base]) * gain;
            for ch in 0..dst_channels {
                dst_raw[dst_base + ch] = s;
            }
        } else if dst_channels == MONO_CHANNELS {
            let l = sanitize_sample(samples[src_base]);
            let r = sanitize_sample(samples[src_base + 1]);
            dst_raw[dst_base] = STEREO_DOWNMIX_GAIN * (l + r) * gain;
        } else {
            let copy_ch = src_channels.min(dst_channels);
            for ch in 0..copy_ch {
                dst_raw[dst_base + ch] = sanitize_sample(samples[src_base + ch]) * gain;
            }
        }
    }
}

fn apply_gain_in_place(
    raw: &mut [f32],
    frames: usize,
    channels: usize,
    gain_params: GainRenderParams<'_>,
) {
    if !gain_params.has_gain_automation {
        if gain_params.static_gain == 0.0 {
            raw.fill(0.0);
        } else if gain_params.static_gain != DEFAULT_FROZEN_GAIN {
            for sample in raw.iter_mut() {
                *sample = sanitize_sample(*sample) * gain_params.static_gain;
            }
        }
        return;
    }

    for frame in 0..frames {
        let gain = sanitize_gain(gain_params.ctx.param(
            FrozenTrackNode::PARAM_IDX_GAIN,
            frame,
            gain_params.base_gain,
        ));
        let base = frame * channels;
        let end = (base + channels).min(raw.len());
        for sample in &mut raw[base..end] {
            *sample = sanitize_sample(*sample) * gain;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::{DataBatch, DataValue, GraphNode, Transport};

    const TEST_SR_48K: f32 = 48_000.0;
    const TEST_SR_96K: f32 = 96_000.0;

    fn make_test_audio(frames: usize, channels: usize, value: f32) -> AudioBuffer {
        let data = alloc::vec![value; frames * channels];
        AudioBuffer::from_pooled(crate::buffer_pool::PooledBuffer::new(data), channels)
    }

    #[test]
    fn node_new_has_zero_state() {
        let node = FrozenTrackNode::new();
        assert_eq!(node.frame_position, 0);
        assert_eq!(node.total_frames, 0);
        assert_eq!(node.sample_rate(), 0.0);
        assert_eq!(node.gain, DEFAULT_FROZEN_GAIN);
        assert!(!node.has_audio());
        assert!(!node.is_streaming());
    }

    #[test]
    fn node_default_equals_new() {
        let from_new = FrozenTrackNode::new();
        let from_default = FrozenTrackNode::default();

        assert_eq!(from_new.frame_position, from_default.frame_position);
        assert_eq!(from_new.total_frames, from_default.total_frames);
        assert_eq!(from_new.sample_rate(), from_default.sample_rate());
        assert_eq!(from_new.gain, from_default.gain);
    }

    #[test]
    fn node_debug_contains_struct_name() {
        let node = FrozenTrackNode::new();
        let dbg = alloc::format!("{node:?}");
        assert!(
            dbg.contains("FrozenTrackNode"),
            "Debug output should contain struct name, got: {dbg}"
        );
    }

    #[test]
    fn load_frozen_audio_preserves_full_f32_precision_and_headroom() {
        let mut node = FrozenTrackNode::new();
        node.activate(f64::from(TEST_SR_96K), 64);
        assert_eq!(node.sample_rate(), TEST_SR_96K);

        // Include sub-16-bit-LSB values (1e-6) AND >0 dBFS float headroom (1.5)
        let samples = alloc::vec![1.0e-6_f32, -1.0e-6_f32, 1.5_f32, -1.75_f32];
        let audio = AudioBuffer::from_pooled(crate::buffer_pool::PooledBuffer::new(samples), 2);
        node.load_frozen_audio(&audio);
        assert_eq!(node.total_frames, 2);

        let mut pool = AudioBufferPool::new();
        let mut transport = Transport::default();
        transport.playing = true;
        let mut ctx = ProcessContext::new(TEST_SR_96K, 2, 0);
        ctx.transport = &transport;

        let out = node.process_buffer(DataBatch::new(alloc::vec![]), 2, &mut pool, &ctx);
        let buf = out
            .get(0)
            .and_then(DataValue::as_audio)
            .expect("audio output");
        assert_eq!(buf.as_raw()[0].to_bits(), 1.0e-6_f32.to_bits());
        assert_eq!(buf.as_raw()[1].to_bits(), (-1.0e-6_f32).to_bits());
        assert_eq!(buf.as_raw()[2].to_bits(), 1.5_f32.to_bits());
        assert_eq!(buf.as_raw()[3].to_bits(), (-1.75_f32).to_bits());
    }

    #[test]
    fn gain_scales_and_mutes_output() {
        let mut node = FrozenTrackNode::new();
        let audio = make_test_audio(16, 2, 0.8);
        node.load_frozen_audio_with_rate(&audio, TEST_SR_48K);
        assert_eq!(node.sample_rate(), TEST_SR_48K);

        let mut pool = AudioBufferPool::new();
        let mut transport = Transport::default();
        transport.playing = true;
        let mut ctx = ProcessContext::new(TEST_SR_48K, 2, 0);
        ctx.transport = &transport;

        node.gain = 0.5;
        let out_half = node.process_buffer(DataBatch::new(alloc::vec![]), 8, &mut pool, &ctx);
        let buf_half = out_half
            .get(0)
            .and_then(DataValue::as_audio)
            .expect("audio output");
        for &s in buf_half.as_raw() {
            assert!((s - 0.4).abs() < 1.0e-6, "expected 0.4, got {s}");
        }

        node.gain = 0.0;
        let out_zero = node.process_buffer(DataBatch::new(alloc::vec![]), 8, &mut pool, &ctx);
        let buf_zero = out_zero
            .get(0)
            .and_then(DataValue::as_audio)
            .expect("audio output");
        for &s in buf_zero.as_raw() {
            assert_eq!(s, 0.0, "expected silence at gain=0.0, got {s}");
        }
    }

    #[test]
    fn transport_position_jump_seeks_to_exact_frame() {
        let mut node = FrozenTrackNode::new();
        let samples: Vec<f32> = (0..64)
            .flat_map(|f| [f as f32 * 0.01, -(f as f32 * 0.01)])
            .collect();
        node.load_frozen_audio_f32(samples, 2, TEST_SR_48K);

        let mut pool = AudioBufferPool::new();
        let mut transport = Transport::default();
        transport.playing = true;
        transport.position_samples = 20;

        let mut ctx = ProcessContext::new(TEST_SR_48K, 2, 0);
        ctx.transport = &transport;

        let out = node.process_buffer(DataBatch::new(alloc::vec![]), 4, &mut pool, &ctx);
        let buf = out
            .get(0)
            .and_then(DataValue::as_audio)
            .expect("audio output");
        assert!((buf.as_raw()[0] - 0.20).abs() < 1.0e-6);
        assert!((buf.as_raw()[1] + 0.20).abs() < 1.0e-6);
        assert!((buf.as_raw()[6] - 0.23).abs() < 1.0e-6);
    }

    #[test]
    fn load_frozen_audio_resets_frame_position() {
        let mut node = FrozenTrackNode::new();
        node.frame_position = 999;
        let audio = make_test_audio(10, 1, 0.0);
        node.load_frozen_audio(&audio);
        assert_eq!(node.frame_position, 0);
    }
}
