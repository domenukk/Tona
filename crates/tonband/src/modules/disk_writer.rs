use alloc::{sync::Arc, vec::Vec};
use core::sync::atomic::{AtomicBool, AtomicUsize};

use rtrb::Producer;

use crate::{
    buffer_pool::AudioBufferPool,
    engine::input_capture::RecorderTimingState,
    graph::{ProcessContext, RecordMode},
};

/// Gate threshold above which recording activates on the control input port.
const RECORD_GATE_THRESHOLD: f32 = 0.5;

/// Byte size of one `f32` PCM sample written to the ring buffer.
const BYTES_PER_F32_SAMPLE: usize = core::mem::size_of::<f32>();

const PARAM_MAX_SAMPLES: &str = "max_samples";
const PARAM_IS_RECORDING: &str = "is_recording";
const PARAM_RECORDED_SAMPLES: &str = "recorded_samples";
const PARAM_HW_OUTPUT_LATENCY_FRAMES: &str = "hw_output_latency_frames";
const PARAM_HW_INPUT_LATENCY_FRAMES: &str = "hw_input_latency_frames";
const PARAM_HW_ROUNDTRIP_LATENCY_SAMPLES: &str = "hw_roundtrip_latency_samples";
const PARAM_STARTUP_DISCARD_FRAMES: &str = "startup_discard_frames";

/// Metrics for the disk writer, shared with the UI.
pub struct DiskWriterMetrics {
    /// Total bytes written to disk.
    pub bytes_written: AtomicUsize,
    /// Whether recording is currently active.
    pub is_recording: AtomicBool,
}

impl core::fmt::Debug for DiskWriterMetrics {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("DiskWriterMetrics")
            .field(
                "bytes_written",
                &self
                    .bytes_written
                    .load(core::sync::atomic::Ordering::Relaxed),
            )
            .field(
                "is_recording",
                &self
                    .is_recording
                    .load(core::sync::atomic::Ordering::Relaxed),
            )
            .finish()
    }
}

use audio_engine_macros::audio_node;

/// A node that writes audio data to a lock-free ring buffer for disk streaming.
#[audio_node]
#[node(
    name = "DiskWriter",
    doc = "docs/modules/disk_writer.md",
    manual_default
)]
#[inputs(
    r#in(Audio, required, doc = "Audio input to record."),
    record(Control, default = 0.0, doc = "Gate to record (1.0 = recording).")
)]
#[outputs(out(Audio, required, doc = "Pass-through audio output."))]
pub struct DiskWriterNode {
    /// Gate to record.
    pub record: f32,
    /// Buffer for resampling during bounce.
    pub resample_buffer: crate::graph::SendProducer<f32>,
    /// Current write index for bouncing.
    pub bounce_write_idx: usize,
    /// Whether bouncing is currently active.
    pub is_bouncing: bool,
    /// Duration of the bounce in samples.
    pub bounce_duration_samples: Option<usize>,
    /// Target pad for the bounce.
    pub bounce_target_pad: Option<u8>,
    /// Producer half of the lock-free ring buffer.
    producer: crate::graph::SendProducer<f32>,
    /// Target sample rate (expected to match engine).
    sample_rate: f32,
    /// Currently recording flag (set by control port).
    pub is_recording: bool,
    /// Maximum samples to record (None = infinite).
    pub max_samples: Option<usize>,
    /// Samples recorded so far in the current session.
    pub recorded_samples: usize,
    /// Metrics for UI polling.
    pub metrics: Arc<DiskWriterMetrics>,
    /// Flag to signal file rotation to the background worker.
    needs_rotation: bool,
    /// Current recording mode (free, punch-in, or loop).
    pub record_mode: RecordMode,
    /// Zero-allocation latency compensation, startup discard, and punch/loop timing state.
    timing: RecorderTimingState,
}

// SAFETY: producer and resample_buffer mutated only via &mut self in process(); no interior mutability exposed.
unsafe impl Sync for DiskWriterNode {}

impl core::fmt::Debug for DiskWriterNode {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("DiskWriterNode")
            .field("sample_rate", &self.sample_rate)
            .field("is_recording", &self.is_recording)
            .field("timing", &self.timing)
            .finish_non_exhaustive()
    }
}

fn handle_recording_controls(node: &mut DiskWriterNode, record_input: f32) {
    if record_input > RECORD_GATE_THRESHOLD && !node.is_recording {
        if let Some(max) = node.max_samples
            && node.recorded_samples >= max
        {
            return;
        }
        node.is_recording = true;
        node.recorded_samples = 0;
        node.timing.begin_session();
        node.metrics
            .is_recording
            .store(true, core::sync::atomic::Ordering::Relaxed);
        node.metrics
            .bytes_written
            .store(0, core::sync::atomic::Ordering::Relaxed);
    } else if record_input <= RECORD_GATE_THRESHOLD {
        if node.is_recording {
            node.is_recording = false;
            node.timing.end_session();
            node.metrics
                .is_recording
                .store(false, core::sync::atomic::Ordering::Relaxed);
        }
        node.recorded_samples = 0;
    }

    if let Some(max) = node.max_samples {
        crate::logging::debug!(
            "handle_recording_controls: recorded={} max={} is_recording={}",
            node.recorded_samples,
            max,
            node.is_recording
        );
        if node.recorded_samples >= max && node.is_recording {
            crate::logging::debug!(
                "Auto-stopping! recorded_samples={} max={}",
                node.recorded_samples,
                max
            );
            node.is_recording = false;
            node.timing.end_session();
            node.metrics
                .is_recording
                .store(false, core::sync::atomic::Ordering::Relaxed);
        }
    }
}

fn handle_bouncing(node: &mut DiskWriterNode, data: &[f32], frames: usize, channels: usize) {
    if node.is_bouncing {
        let frames_to_write = if let Some(dur) = node.bounce_duration_samples
            && node.bounce_write_idx + frames > dur
        {
            dur.saturating_sub(node.bounce_write_idx)
        } else {
            frames
        };

        for i in 0..frames_to_write {
            let offset = i * channels;
            let mut sum = 0.0;
            for c in 0..channels {
                if offset + c < data.len() {
                    let s = data[offset + c];
                    if s.is_finite() {
                        sum += s;
                    }
                }
            }
            let ch_f32 = channels as f32;
            let mono = sum / ch_f32;
            let sanitized = if mono.is_finite() { mono } else { 0.0 };
            if let Err(e) = node.resample_buffer.0.push(sanitized) {
                crate::logging::debug!("DiskWriter resample buffer full: {e:?}");
            }
            node.bounce_write_idx += 1;
        }

        if let Some(dur) = node.bounce_duration_samples
            && node.bounce_write_idx >= dur
        {
            node.is_bouncing = false;
        }
    }
}

impl DiskWriterNode {
    /// Create a new `DiskWriterNode` with the provided producer.
    #[must_use]
    pub fn new(producer: Producer<f32>, bounce_buffer: Producer<f32>) -> Self {
        Self {
            record: 0.0,
            producer: crate::graph::SendProducer(producer),
            sample_rate: crate::constants::DEFAULT_SAMPLE_RATE,
            is_recording: false,
            max_samples: None,
            recorded_samples: 0,
            resample_buffer: crate::graph::SendProducer(bounce_buffer),
            bounce_write_idx: 0,
            is_bouncing: false,
            bounce_duration_samples: None,
            bounce_target_pad: None,
            metrics: Arc::new(DiskWriterMetrics {
                bytes_written: AtomicUsize::new(0),
                is_recording: AtomicBool::new(false),
            }),
            needs_rotation: false,
            record_mode: RecordMode::default(),
            timing: RecorderTimingState::default(),
        }
    }

    /// Configures separate hardware playback and capture latencies in frames for round-trip
    /// recording compensation.
    pub const fn set_hw_latency_frames(&mut self, output_frames: u64, input_frames: u64) {
        self.timing
            .set_hw_latency_frames(output_frames, input_frames);
    }

    /// Configures combined hardware round-trip latency in samples.
    pub const fn set_hw_roundtrip_latency_samples(&mut self, total_samples: u64) {
        self.timing.set_hw_roundtrip_latency_samples(total_samples);
    }

    /// Returns total configured hardware round-trip latency in samples.
    #[must_use]
    pub const fn hw_roundtrip_latency_samples(&self) -> u64 {
        self.timing.hw_roundtrip_latency_samples()
    }

    /// Configures bounded take-start invalid capture frames to discard.
    pub const fn set_startup_discard_frames(
        &mut self,
        raw_discard: u64,
        capture_buffer_frames: u64,
    ) {
        self.timing
            .set_startup_discard_frames(raw_discard, capture_buffer_frames);
    }

    /// Returns the compensated timeline start sample of the active or most recent take.
    #[must_use]
    pub const fn last_recorded_timeline_start(&self) -> Option<u64> {
        self.timing.last_recorded_timeline_start
    }

    /// Returns a read-only view of the node's recording timing state.
    #[must_use]
    pub const fn timing_state(&self) -> &RecorderTimingState {
        &self.timing
    }

    pub fn set_parameter_impl(&mut self, name: &str, value: crate::graph::DataValue) {
        crate::logging::debug!("set_parameter_impl called with {name} {value:?}");
        let crate::graph::DataValue::Control(v) = value else {
            return;
        };
        if !v.is_finite() {
            return;
        }
        match name {
            PARAM_MAX_SAMPLES => {
                if v > 0.0 {
                    self.max_samples = Some(v as usize);
                } else {
                    self.max_samples = None;
                }
            }
            PARAM_HW_OUTPUT_LATENCY_FRAMES => {
                self.timing.hw_output_latency_frames = v.max(0.0) as u64;
            }
            PARAM_HW_INPUT_LATENCY_FRAMES => {
                self.timing.hw_input_latency_frames = v.max(0.0) as u64;
            }
            PARAM_HW_ROUNDTRIP_LATENCY_SAMPLES => {
                self.timing
                    .set_hw_roundtrip_latency_samples(v.max(0.0) as u64);
            }
            PARAM_STARTUP_DISCARD_FRAMES => {
                self.timing.set_startup_discard_frames(v.max(0.0) as u64, 0);
            }
            _ => {}
        }
    }

    pub fn get_parameter_impl(&self, name: &str) -> Option<crate::graph::DataValue> {
        match name {
            PARAM_IS_RECORDING => Some(crate::graph::DataValue::Control(if self.is_recording {
                1.0
            } else {
                0.0
            })),
            PARAM_RECORDED_SAMPLES => Some(crate::graph::DataValue::Control(
                self.recorded_samples as f32,
            )),
            PARAM_HW_OUTPUT_LATENCY_FRAMES => Some(crate::graph::DataValue::Control(
                self.timing.hw_output_latency_frames as f32,
            )),
            PARAM_HW_INPUT_LATENCY_FRAMES => Some(crate::graph::DataValue::Control(
                self.timing.hw_input_latency_frames as f32,
            )),
            PARAM_HW_ROUNDTRIP_LATENCY_SAMPLES => Some(crate::graph::DataValue::Control(
                self.timing.hw_roundtrip_latency_samples() as f32,
            )),
            PARAM_STARTUP_DISCARD_FRAMES => Some(crate::graph::DataValue::Control(
                self.timing.startup_discard_remaining as f32,
            )),
            _ => None,
        }
    }

    pub fn poll_status_impl(&mut self) -> Option<crate::status::StatusUpdate> {
        let bytes = self
            .metrics
            .bytes_written
            .load(core::sync::atomic::Ordering::Relaxed);
        let is_recording = self
            .metrics
            .is_recording
            .load(core::sync::atomic::Ordering::Relaxed);

        Some(crate::status::StatusUpdate::DiskWriterStatus {
            node_id: crate::graph::NodeId::new(), // Overwritten by engine
            bytes_written: bytes as u64,
            is_recording,
        })
    }

    pub const fn active_voices_impl(&self) -> u32 {
        0
    }

    pub const fn get_midi_output_impl(&mut self) -> Option<Vec<crate::events::TimedMidiEvent>> {
        None
    }

    pub fn handle_message_impl(&mut self, message: crate::graph::GraphMessage) {
        match message {
            crate::graph::GraphMessage::StartBouncing {
                duration_samples,
                target_pad,
            } => {
                self.is_bouncing = true;
                self.bounce_duration_samples = duration_samples;
                self.bounce_target_pad = target_pad;
                self.bounce_write_idx = 0;
            }
            crate::graph::GraphMessage::StopBouncing => {
                self.is_bouncing = false;
            }
            crate::graph::GraphMessage::DiskWriterRotateFile => {
                self.needs_rotation = true;
            }
            crate::graph::GraphMessage::SetRecordMode(mode) => {
                self.record_mode = mode;
                self.timing.loop_take_separator_pending = false;
            }
            message => {
                crate::logging::error!("[DiskWriterNode] Unexpected message: {message:?}");
            }
        }
    }

    pub const fn latency_samples_impl(&self) -> u32 {
        0
    }

    /// Writes a full-frame `NaN` take separator into the lock-free producer ring buffer.
    fn write_nan_separator(&mut self, channels: usize) -> bool {
        if channels == 0 {
            return false;
        }
        if self.producer.0.slots() >= channels
            && let Ok(mut chunk) = self.producer.0.write_chunk_uninit(channels)
        {
            let (slice1, slice2) = chunk.as_mut_slices();
            for dst in slice1.iter_mut() {
                dst.write(f32::NAN);
            }
            for dst in slice2.iter_mut() {
                dst.write(f32::NAN);
            }
            // SAFETY: All elements in the chunk have been initialized with NaN to mark a take boundary.
            unsafe { chunk.commit_all() };
            return true;
        }
        false
    }

    /// Writes a contiguous slice of interleaved PCM samples into the ring buffer if space suffices.
    fn write_audio_slice(&mut self, slice: &[f32]) -> bool {
        let to_write = slice.len();
        if to_write == 0 {
            return false;
        }
        if self.producer.0.slots() >= to_write
            && let Ok(mut chunk) = self.producer.0.write_chunk_uninit(to_write)
        {
            let (slice1, slice2) = chunk.as_mut_slices();
            let len1 = slice1.len();

            for (dst, &src) in slice1.iter_mut().zip(&slice[..len1]) {
                dst.write(if src.is_finite() { src } else { 0.0 });
            }
            for (dst, &src) in slice2.iter_mut().zip(&slice[len1..]) {
                dst.write(if src.is_finite() { src } else { 0.0 });
            }
            // SAFETY: Every element of `slice1` and `slice2` has been initialized via `MaybeUninit::write`.
            unsafe { chunk.commit_all() };
            self.recorded_samples += to_write;

            let bytes = to_write * BYTES_PER_F32_SAMPLE;
            self.metrics
                .bytes_written
                .fetch_add(bytes, core::sync::atomic::Ordering::Relaxed);
            return true;
        }
        false
    }

    fn record_block_timed(
        &mut self,
        data: &[f32],
        frames: usize,
        channels: usize,
        context: &ProcessContext<'_>,
    ) {
        if channels == 0 || frames == 0 {
            return;
        }
        let segments = self.timing.segments_for_block(
            self.record_mode,
            frames,
            context.transport,
            context.sample_rate,
        );
        for seg in segments {
            let seg_frames = seg.frame_len();
            if seg_frames == 0 {
                continue;
            }
            let start_sample = seg.buffer_frame_offset.saturating_mul(channels);
            if start_sample >= data.len() {
                continue;
            }
            let max_avail_samples = data.len() - start_sample;
            let requested_samples = seg_frames.saturating_mul(channels).min(max_avail_samples);
            let to_write = if let Some(max) = self.max_samples {
                let remaining = max.saturating_sub(self.recorded_samples);
                if remaining == 0 {
                    self.is_recording = false;
                    self.timing.end_session();
                    self.metrics
                        .is_recording
                        .store(false, core::sync::atomic::Ordering::Relaxed);
                    break;
                }
                requested_samples.min(remaining)
            } else {
                requested_samples
            };
            if to_write == 0 {
                continue;
            }

            if self.needs_rotation || self.timing.loop_take_separator_pending {
                if self.write_nan_separator(channels) {
                    self.needs_rotation = false;
                    self.timing.loop_take_separator_pending = false;
                } else {
                    // Retain pending separator flags until the ring buffer has capacity for the
                    // full-frame separator so new-take samples never merge into the prior take.
                    break;
                }
            }

            if !self.timing.take_active {
                self.timing.last_recorded_timeline_start = Some(seg.timeline_start);
                self.timing.take_active = true;
            }

            let wrote = self.write_audio_slice(&data[start_sample..start_sample + to_write]);
            if wrote
                && let Some(max) = self.max_samples
                && self.recorded_samples >= max
            {
                self.is_recording = false;
                self.timing.end_session();
                self.metrics
                    .is_recording
                    .store(false, core::sync::atomic::Ordering::Relaxed);
                break;
            }

            if seg.sealed_take_boundary {
                if matches!(self.record_mode, RecordMode::LoopRecord { .. }) {
                    self.timing.loop_take_separator_pending = true;
                }
                self.timing.take_active = false;
            }
        }
    }

    pub(crate) fn process(
        &mut self,
        inputs: DiskWriterNodeInputs,
        outputs: &mut DiskWriterNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let channels = context.channels;
        self.sample_rate = context.sample_rate as f32;

        let mut audio_buf = if let Some(b) = inputs.r#in {
            b
        } else {
            pool.get_audio_buffer_zeroed(frames, channels)
        };

        if audio_buf.frames() != frames || audio_buf.channels() != channels {
            audio_buf.resize(frames, channels, 0.0);
        }
        audio_buf.bake_gain();

        // Control signals (record gate)
        let record_input = inputs.record.base();
        handle_recording_controls(self, record_input);

        // Bounce logic
        handle_bouncing(self, audio_buf.as_raw(), frames, channels);

        if self.is_recording {
            self.record_block_timed(audio_buf.as_raw(), frames, channels, context);
        }

        outputs.set_out(audio_buf, pool);
    }
}

#[cfg(test)]
mod tests {
    use rtrb::RingBuffer;

    use super::*;
    use crate::{
        GraphNode,
        graph::{DataBatch, DataValue},
    };

    #[test]
    fn test_disk_writer_buffering() {
        // Create a small ring buffer for testing
        let (producer, mut consumer) = RingBuffer::new(1024);
        let (bounce_p, _bounce_c) = RingBuffer::new(1024);
        let mut node = DiskWriterNode::new(producer, bounce_p);

        // Create dummy pool and context
        let mut pool = crate::AudioBufferPool::new();
        let context = crate::graph::ProcessContext::new(48000.0, 2, 0);

        // Create a dummy batch of audio data
        let mut batch = DataBatch::new(Vec::default());
        let mut audio_buf = pool.get_audio_buffer(128, 2);

        let raw = audio_buf.as_raw_mut();
        // Fill buffer with a simple repeating pattern
        for i in 0..128 {
            raw[i * 2] = (i as f32) * 0.1;
            raw[i * 2 + 1] = (i as f32) * -0.1; // Stereo differentiation
        }

        batch.push(crate::graph::DataValue::Audio(audio_buf));
        batch.push(crate::graph::DataValue::Control(1.0));

        // Process the buffer
        node.process_buffer(batch, 128, &mut pool, &context);

        // Verify that the producer wrote data to the consumer
        assert_eq!(consumer.slots(), 256); // 128 frames * 2 channels = 256 samples written

        // Verify metrics
        assert_eq!(
            node.metrics
                .bytes_written
                .load(core::sync::atomic::Ordering::Relaxed),
            1024
        );
        assert!(
            node.metrics
                .is_recording
                .load(core::sync::atomic::Ordering::Relaxed)
        );

        // Read back the data and verify values
        let mut read_buf = vec![0.0f32; 256];
        for item in read_buf.iter_mut().take(256) {
            *item = consumer.pop().unwrap();
        }

        // Verify interleaving was correct (L, R, L, R...)
        for i in 0..128 {
            assert_eq!(read_buf[i * 2], (i as f32) * 0.1); // Left channel
            assert_eq!(read_buf[i * 2 + 1], (i as f32) * -0.1); // Right channel
        }
    }

    #[test]
    fn test_disk_writer_not_recording() {
        let (producer, consumer) = RingBuffer::new(1024);
        let (bounce_buffer, _bounce_c) = RingBuffer::new(1024);
        let mut node = DiskWriterNode::new(producer, bounce_buffer);

        let mut pool = crate::AudioBufferPool::new();
        let context = crate::graph::ProcessContext::new(48000.0, 2, 0);

        let mut batch = DataBatch::new(Vec::default());
        let mut audio_buf = pool.get_audio_buffer(128, 2);

        // Fill buffer
        for i in 0..128 {
            audio_buf.as_raw_mut()[i * 2] = (i as f32) * 0.1;
            audio_buf.as_raw_mut()[i * 2 + 1] = (i as f32) * -0.1;
        }

        batch.push(crate::graph::DataValue::Audio(audio_buf));
        batch.push(crate::graph::DataValue::Control(0.0)); // < 0.5 means NOT recording

        let out_batch = node.process_buffer(batch, 128, &mut pool, &context);

        // Verify no data was written to the consumer
        assert_eq!(consumer.slots(), 0);

        // Verify pass-through still works
        assert_eq!(out_batch.len(), 1);
        if let DataValue::Audio(out_buf) = out_batch.get(0).unwrap() {
            for i in 0..128 {
                assert_eq!(out_buf.as_raw()[i * 2], (i as f32) * 0.1);
                assert_eq!(out_buf.as_raw()[i * 2 + 1], (i as f32) * -0.1);
            }
        } else {
            panic!("Expected Audio output");
        }
    }

    #[test]
    fn test_disk_writer_buffer_full() {
        // Create a tiny ring buffer (only holds 4 samples)
        let (producer, consumer) = RingBuffer::new(4);
        let (bounce_buffer, _bounce_d) = RingBuffer::new(1024);
        let mut node = DiskWriterNode::new(producer, bounce_buffer);

        let mut pool = crate::AudioBufferPool::new();
        let context = crate::graph::ProcessContext::new(48000.0, 2, 0);

        let mut batch = DataBatch::new(Vec::default());
        // 128 frames * 2 channels = 256 samples (way bigger than 4)
        let mut audio_buf = pool.get_audio_buffer(128, 2);

        for i in 0..128 {
            audio_buf.as_raw_mut()[i * 2] = i as f32;
            audio_buf.as_raw_mut()[i * 2 + 1] = -(i as f32);
        }

        batch.push(crate::graph::DataValue::Audio(audio_buf));
        batch.push(crate::graph::DataValue::Control(1.0)); // Recording

        let out_batch = node.process_buffer(batch, 128, &mut pool, &context);

        // Verify that no data was pushed because there wasn't enough space for the whole block
        // (Our logic checks: if self.producer.0.slots() >= to_write)
        assert_eq!(consumer.slots(), 0);

        // But pass-through should still contain the entire original block
        assert_eq!(out_batch.len(), 1);
        if let DataValue::Audio(out_buf) = out_batch.get(0).unwrap() {
            for i in 0..128 {
                assert_eq!(out_buf.as_raw()[i * 2], i as f32);
                assert_eq!(out_buf.as_raw()[i * 2 + 1], -(i as f32));
            }
        } else {
            panic!("Expected Audio output");
        }
    }

    /// Helper: create a `ProcessContext` with a specific `bar_beat` value.
    fn context_at_beat(bar_beat: f64) -> crate::graph::ProcessContext<'static> {
        let mut ctx = crate::graph::ProcessContext::new(48000.0, 2, 0);
        // SAFETY: we leak a transport for a test-only static lifetime context
        let transport = Box::leak(Box::new(crate::graph::Transport {
            bar_beat,
            ..Default::default()
        }));
        ctx.transport = transport;
        ctx
    }

    #[test]
    fn test_free_record_mode_default() {
        // FreeRecord is the default — existing behaviour must still work.
        let (producer, consumer) = RingBuffer::new(1024);
        let (bounce_p, _bc) = RingBuffer::new(1024);
        let mut node = DiskWriterNode::new(producer, bounce_p);
        assert_eq!(node.record_mode, RecordMode::FreeRecord);

        let mut pool = crate::AudioBufferPool::new();
        let context = context_at_beat(5.0);

        // Start recording
        let mut batch = DataBatch::new(Vec::default());
        let mut audio_buf = pool.get_audio_buffer(64, 2);
        audio_buf.as_raw_mut().fill(0.42);
        batch.push(DataValue::Audio(audio_buf));
        batch.push(DataValue::Control(1.0));

        let mut out = node.process_buffer(batch, 64, &mut pool, &context);
        // Free mode should record regardless of beat position
        assert_eq!(consumer.slots(), 128); // 64 frames * 2 ch
        out.clear(&mut pool);
    }

    #[test]
    fn test_punch_in_mode() {
        let (producer, consumer) = RingBuffer::new(4096);
        let (bounce_p, _bc) = RingBuffer::new(1024);
        let mut node = DiskWriterNode::new(producer, bounce_p);
        node.handle_message(crate::graph::GraphMessage::SetRecordMode(
            RecordMode::PunchIn {
                start: 4.0,
                end: 8.0,
            },
        ));

        let mut pool = crate::AudioBufferPool::new();

        // Process at beat 2.0 — outside punch region, should NOT record
        let ctx_before = context_at_beat(2.0);
        let mut batch = DataBatch::new(Vec::default());
        let mut audio_buf = pool.get_audio_buffer(64, 2);
        audio_buf.as_raw_mut().fill(1.0);
        batch.push(DataValue::Audio(audio_buf));
        batch.push(DataValue::Control(1.0));
        let mut out = node.process_buffer(batch, 64, &mut pool, &ctx_before);
        assert_eq!(consumer.slots(), 0, "Should not record before punch-in");
        out.clear(&mut pool);

        // Process at beat 5.0 — inside punch region, should record
        let ctx_inside = context_at_beat(5.0);
        let mut batch = DataBatch::new(Vec::default());
        let mut audio_buf = pool.get_audio_buffer(64, 2);
        audio_buf.as_raw_mut().fill(0.5);
        batch.push(DataValue::Audio(audio_buf));
        batch.push(DataValue::Control(1.0));
        let mut out = node.process_buffer(batch, 64, &mut pool, &ctx_inside);
        assert_eq!(consumer.slots(), 128, "Should record inside punch region");
        out.clear(&mut pool);

        // Process at beat 9.0 — after punch-out, should NOT record more
        let ctx_after = context_at_beat(9.0);
        let mut batch = DataBatch::new(Vec::default());
        let mut audio_buf = pool.get_audio_buffer(64, 2);
        audio_buf.as_raw_mut().fill(0.3);
        batch.push(DataValue::Audio(audio_buf));
        batch.push(DataValue::Control(1.0));
        let mut out = node.process_buffer(batch, 64, &mut pool, &ctx_after);
        assert_eq!(consumer.slots(), 128, "Should NOT record after punch-out");
        out.clear(&mut pool);
    }

    #[test]
    fn test_loop_record_mode_nan_separator() {
        let (producer, mut consumer) = RingBuffer::new(4096);
        let (bounce_p, _bc) = RingBuffer::new(1024);
        let mut node = DiskWriterNode::new(producer, bounce_p);
        node.handle_message(crate::graph::GraphMessage::SetRecordMode(
            RecordMode::LoopRecord {
                start: 4.0,
                end: 8.0,
            },
        ));

        let mut pool = crate::AudioBufferPool::new();

        // Take 1: inside loop region
        let ctx_in = context_at_beat(5.0);
        let mut batch = DataBatch::new(Vec::default());
        let mut audio_buf = pool.get_audio_buffer(32, 2);
        audio_buf.as_raw_mut().fill(0.7);
        batch.push(DataValue::Audio(audio_buf));
        batch.push(DataValue::Control(1.0));
        let mut out = node.process_buffer(batch, 32, &mut pool, &ctx_in);
        assert_eq!(consumer.slots(), 64); // 32*2 = 64
        out.clear(&mut pool);

        // Move outside the loop region to trigger separator pending
        let ctx_out = context_at_beat(9.0);
        let mut batch = DataBatch::new(Vec::default());
        let mut audio_buf = pool.get_audio_buffer(32, 2);
        audio_buf.as_raw_mut().fill(0.1);
        batch.push(DataValue::Audio(audio_buf));
        batch.push(DataValue::Control(1.0));
        let mut out = node.process_buffer(batch, 32, &mut pool, &ctx_out);
        // Nothing should be written (outside region)
        assert_eq!(consumer.slots(), 64);
        out.clear(&mut pool);

        // Take 2: back inside the loop region — should get NaN separator + audio
        let ctx_in2 = context_at_beat(4.5);
        let mut batch = DataBatch::new(Vec::default());
        let mut audio_buf = pool.get_audio_buffer(32, 2);
        audio_buf.as_raw_mut().fill(0.9);
        batch.push(DataValue::Audio(audio_buf));
        batch.push(DataValue::Control(1.0));
        let mut out = node.process_buffer(batch, 32, &mut pool, &ctx_in2);
        // Should have: 64 (take1) + 2 (NaN sep) + 64 (take2) = 130
        assert_eq!(consumer.slots(), 130);
        out.clear(&mut pool);

        // Verify NaN separator is present between takes
        // Drain first 64 audio samples
        for _ in 0..64 {
            let v = consumer.pop().unwrap();
            assert!(!v.is_nan(), "First take should not contain NaN");
        }
        // Next 2 values should be NaN (separator for 2 channels)
        for _ in 0..2 {
            let v = consumer.pop().unwrap();
            assert!(v.is_nan(), "Expected NaN separator between takes");
        }
        // Remaining 64 should be audio
        for _ in 0..64 {
            let v = consumer.pop().unwrap();
            assert!(!v.is_nan(), "Second take should not contain NaN");
        }
    }
}
