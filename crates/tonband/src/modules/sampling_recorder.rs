use alloc::sync::Arc;
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use audio_engine_macros::audio_node;

use crate::{
    buffer_pool::AudioBufferPool,
    engine::input_capture::RecorderTimingState,
    graph::{ProcessContext, RecordMode},
};

/// Byte size of one `f32` PCM sample written to the ring buffer.
const BYTES_PER_F32_SAMPLE: usize = core::mem::size_of::<f32>();

/// States for the sampling recorder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecorderState {
    Idle,
    Armed,
    Recording,
}

/// `RecorderMetrics` struct.
pub struct RecorderMetrics {
    /// The `bytes_written`.
    pub bytes_written: AtomicUsize,
    /// The `is_recording`.
    pub is_recording: AtomicBool,
}

impl core::fmt::Debug for RecorderMetrics {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("RecorderMetrics")
            .field("bytes_written", &self.bytes_written.load(Ordering::Relaxed))
            .field("is_recording", &self.is_recording.load(Ordering::Relaxed))
            .finish()
    }
}

#[derive(Debug)]
#[audio_node]
#[node(
    name = "SamplingRecorder",
    doc = "docs/modules/sampling_recorder.md",
    manual_default
)]
#[inputs(
    r#in(Audio, required, doc = "Audio input to record."),
    control(
        Control,
        doc = "Control signal (0=Idle, 1=Arm, 2=Force Start, 3=Stop)."
    ),
    threshold(Control, default = 0.01, min = 0.0, max = 1.0, doc = "Threshold"),
    max_samples(
        Control,
        default = 0.0,
        min = 0.0,
        max = 1000000000.0,
        doc = "Max Samples"
    )
)]
#[outputs(out(Audio, required, doc = "Pass-through audio output."))]
/// `SamplingRecorderNode` struct.
pub struct SamplingRecorderNode {
    producer: crate::graph::SendProducer<f32>,
    state: RecorderState,
    /// The `threshold`.
    pub threshold: f32,
    /// The `max_samples`.
    pub max_samples: f32,
    recorded_samples: usize,
    sample_rate: f32,
    /// The `metrics`.
    pub metrics: Arc<RecorderMetrics>,
    /// Current recording mode (free, punch-in, or loop).
    pub record_mode: RecordMode,
    /// Zero-allocation latency compensation, startup discard, and punch/loop timing state.
    timing: RecorderTimingState,
}

// SAFETY: producer mutated only via &mut self in record_data(); no interior mutability exposed.
unsafe impl Sync for SamplingRecorderNode {}

impl SamplingRecorderNode {
    /// `new(producer` function.
    #[must_use]
    pub fn new(producer: rtrb::Producer<f32>) -> Self {
        Self {
            producer: crate::graph::SendProducer(producer),
            state: RecorderState::Idle,
            threshold: 0.01,
            max_samples: 0.0,
            recorded_samples: 0,
            sample_rate: crate::constants::DEFAULT_SAMPLE_RATE,
            metrics: Arc::new(RecorderMetrics {
                bytes_written: AtomicUsize::new(0),
                is_recording: AtomicBool::new(false),
            }),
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

    /// Returns a read-only view of the recorder's timing state.
    #[must_use]
    pub const fn timing_state(&self) -> &RecorderTimingState {
        &self.timing
    }

    /// `arm(&mut` function.
    pub fn arm(&mut self) {
        self.state = RecorderState::Armed;
        self.metrics.is_recording.store(false, Ordering::Relaxed);
    }

    /// `disarm(&mut` function.
    pub fn disarm(&mut self) {
        self.state = RecorderState::Idle;
        self.timing.end_session();
        self.metrics.is_recording.store(false, Ordering::Relaxed);
    }

    /// `force_start(&mut` function.
    pub fn force_start(&mut self) {
        self.state = RecorderState::Recording;
        self.recorded_samples = 0;
        self.timing.begin_session();
        self.metrics.is_recording.store(true, Ordering::Relaxed);
        self.metrics.bytes_written.store(0, Ordering::Relaxed);
    }

    /// `stop(&mut` function.
    pub fn stop(&mut self) {
        self.state = RecorderState::Idle;
        self.timing.end_session();
        self.metrics.is_recording.store(false, Ordering::Relaxed);
    }

    pub fn handle_message_impl(&mut self, message: crate::graph::GraphMessage) {
        match message {
            crate::graph::GraphMessage::RecordArm => self.arm(),
            crate::graph::GraphMessage::RecordDisarm => self.disarm(),
            crate::graph::GraphMessage::RecordStart => self.force_start(),
            crate::graph::GraphMessage::RecordStop => self.stop(),
            crate::graph::GraphMessage::SetRecordMode(mode) => {
                self.record_mode = mode;
                self.timing.loop_take_separator_pending = false;
            }
            message => {
                crate::logging::error!("[SamplingRecorderNode] Unexpected message: {message:?}");
            }
        }
    }

    pub fn poll_status_impl(&mut self) -> Option<crate::status::StatusUpdate> {
        let bytes = self.metrics.bytes_written.load(Ordering::Relaxed);
        let is_recording = self.metrics.is_recording.load(Ordering::Relaxed);

        Some(crate::status::StatusUpdate::DiskWriterStatus {
            node_id: crate::graph::NodeId::new(), // Overwritten by engine
            bytes_written: bytes as u64,
            is_recording,
        })
    }

    pub(crate) fn process(
        &mut self,
        inputs: SamplingRecorderNodeInputs,
        outputs: &mut SamplingRecorderNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let channels = context.channels;
        self.sample_rate = crate::fast_math::sample_rate_f32(context.sample_rate);
        self.threshold = inputs.threshold.base();
        self.max_samples = inputs.max_samples.base();

        if let Some(ctrl) = inputs.control
            && ctrl >= 0.0
        {
            let ctrl_idx = ctrl as usize;
            match ctrl_idx {
                0 => self.disarm(),
                1 => self.arm(),
                2 => self.force_start(),
                3 => self.stop(),
                _ => {}
            }
        }

        if let Some(audio_buf) = inputs.r#in {
            let data = audio_buf.as_raw();

            // State Machine Logic
            match self.state {
                RecorderState::Armed => {
                    let max_peak = data.iter().map(|x| x.abs()).fold(0.0f32, f32::max);
                    if max_peak >= self.threshold {
                        self.force_start();
                        self.record_data_gated(data, frames, channels, context);
                    }
                }
                RecorderState::Recording => {
                    self.record_data_gated(data, frames, channels, context);
                }
                RecorderState::Idle => {}
            }

            outputs.set_out(audio_buf.clone_with_pool(pool), pool);
        } else {
            outputs.set_out(pool.get_audio_buffer_zeroed(frames, channels), pool);
        }
    }
}

impl SamplingRecorderNode {
    /// Gate recording through sample-accurate timing (round-trip latency compensation, startup
    /// discard, and intra-block punch-in/loop splitting) with zero RT heap allocations.
    fn record_data_gated(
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
            let to_write = if self.max_samples > 0.0 {
                let cap = self.max_samples as usize;
                let remaining = cap.saturating_sub(self.recorded_samples);
                if remaining == 0 {
                    self.stop();
                    break;
                }
                requested_samples.min(remaining)
            } else {
                requested_samples
            };
            if to_write == 0 {
                continue;
            }

            if self.timing.loop_take_separator_pending {
                self.write_nan_separator(channels);
                self.timing.loop_take_separator_pending = false;
            }

            if !self.timing.take_active {
                self.timing.last_recorded_timeline_start = Some(seg.timeline_start);
                self.timing.take_active = true;
            }

            self.write_audio_slice(&data[start_sample..start_sample + to_write]);

            if seg.sealed_take_boundary {
                if matches!(self.record_mode, RecordMode::LoopRecord { .. }) {
                    self.timing.loop_take_separator_pending = true;
                }
                self.timing.take_active = false;
            }

            if self.max_samples > 0.0 && self.recorded_samples >= self.max_samples as usize {
                self.stop();
                break;
            }
        }
    }

    /// Write a single frame of NaN values as a take separator.
    fn write_nan_separator(&mut self, channels: usize) {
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
            // SAFETY: All elements have been initialized with NaN.
            unsafe { chunk.commit_all() };
        }
    }

    fn write_audio_slice(&mut self, slice: &[f32]) {
        let to_write = slice.len();
        if to_write == 0 {
            return;
        }
        if self.producer.0.slots() >= to_write
            && let Ok(mut chunk) = self.producer.0.write_chunk_uninit(to_write)
        {
            let (slice1, slice2) = chunk.as_mut_slices();
            let len1 = slice1.len();

            for (dst, src) in slice1.iter_mut().zip(&slice[..len1]) {
                dst.write(*src);
            }
            for (dst, src) in slice2.iter_mut().zip(&slice[len1..]) {
                dst.write(*src);
            }

            // SAFETY: The chunk data has been fully initialized via `MaybeUninit::write`
            // in the preceding loops before committing it to the ring buffer.
            unsafe { chunk.commit_all() };
            self.recorded_samples += to_write;

            let bytes = to_write * BYTES_PER_F32_SAMPLE;
            self.metrics
                .bytes_written
                .fetch_add(bytes, Ordering::Relaxed);
        }
    }
}

#[cfg(test)]
mod tests {
    use alloc::boxed::Box;

    use rtrb::RingBuffer;

    use super::*;
    use crate::{
        GraphNode,
        graph::{DataBatch, DataValue},
    };

    #[test]
    fn test_sampling_recorder_flow() {
        let (producer, consumer) = RingBuffer::new(1024);
        let mut node = SamplingRecorderNode::new(producer);

        let mut pool = AudioBufferPool::new();
        let context = ProcessContext::new(48000.0, 2, 0);

        // 1. Idle State (Should not record)
        let mut batch = DataBatch::new(vec![]);
        let mut audio_buf = pool.get_audio_buffer(128, 2);
        audio_buf.as_raw_mut().fill(1.0); // High energy
        batch.push(DataValue::Audio(audio_buf));

        let mut out_batch = node.process_buffer(batch, 128, &mut pool, &context);
        assert_eq!(consumer.slots(), 0);
        out_batch.clear(&mut pool);

        // 2. Armed State (Wait for threshold)
        node.arm();
        assert_eq!(node.state, RecorderState::Armed);

        // Send low energy (below default 0.01)
        let mut batch = DataBatch::new(vec![]);
        let mut audio_buf = pool.get_audio_buffer(128, 2);
        audio_buf.as_raw_mut().fill(0.005);
        batch.push(DataValue::Audio(audio_buf));

        let mut out_batch = node.process_buffer(batch, 128, &mut pool, &context);
        assert_eq!(consumer.slots(), 0);
        assert_eq!(node.state, RecorderState::Armed);
        out_batch.clear(&mut pool);

        // Send high energy (above default 0.01)
        let mut batch = DataBatch::new(vec![]);
        let mut audio_buf = pool.get_audio_buffer(128, 2);
        audio_buf.as_raw_mut().fill(0.5);
        batch.push(DataValue::Audio(audio_buf));

        let mut out_batch = node.process_buffer(batch, 128, &mut pool, &context);
        assert_eq!(node.state, RecorderState::Recording);
        assert_eq!(consumer.slots(), 256); // 128 * 2
        out_batch.clear(&mut pool);
    }

    #[test]
    fn test_recording_to_stop() {
        let (producer, consumer) = RingBuffer::new(1024);
        let mut node = SamplingRecorderNode::new(producer);
        let mut pool = AudioBufferPool::new();
        let context = ProcessContext::new(48000.0, 2, 0);

        // Start recording immediately
        node.handle_message(crate::graph::GraphMessage::RecordStart);
        assert_eq!(node.state, RecorderState::Recording);

        // Process audio
        let mut batch = DataBatch::new(vec![]);
        let mut audio_buf = pool.get_audio_buffer(128, 2);
        audio_buf.as_raw_mut().fill(0.5);
        batch.push(DataValue::Audio(audio_buf));

        let mut out_batch = node.process_buffer(batch, 128, &mut pool, &context);
        assert_eq!(consumer.slots(), 256);
        out_batch.clear(&mut pool);

        // Stop recording
        node.handle_message(crate::graph::GraphMessage::RecordStop);
        assert_eq!(node.state, RecorderState::Idle);

        // Process more audio (should not record)
        let mut batch = DataBatch::new(vec![]);
        let mut audio_buf = pool.get_audio_buffer(128, 2);
        audio_buf.as_raw_mut().fill(0.5);
        batch.push(DataValue::Audio(audio_buf));

        let mut out_batch = node.process_buffer(batch, 128, &mut pool, &context);
        assert_eq!(consumer.slots(), 256); // Still 256 from previous write, no new slots!
        out_batch.clear(&mut pool);
    }

    #[test]
    fn test_max_samples_limit() {
        let (producer, consumer) = RingBuffer::new(1024);
        let mut node = SamplingRecorderNode::new(producer);
        let mut pool = AudioBufferPool::new();
        let context = ProcessContext::new(48000.0, 2, 0);

        // Set max samples to 256 (128 stereo frames)
        node.max_samples = 256.0;

        // Start recording
        node.handle_message(crate::graph::GraphMessage::RecordStart);
        assert_eq!(node.state, RecorderState::Recording);

        // Process 128 frames (256 samples)
        let mut batch = DataBatch::new(vec![]);
        let mut audio_buf = pool.get_audio_buffer(128, 2);
        audio_buf.as_raw_mut().fill(0.5);
        batch.push(DataValue::Audio(audio_buf));

        let mut out_batch = node.process_buffer(batch, 128, &mut pool, &context);
        assert_eq!(consumer.slots(), 256);
        out_batch.clear(&mut pool);

        // Node should have stopped automatically
        assert_eq!(node.state, RecorderState::Idle);

        // Process more audio
        let mut batch = DataBatch::new(vec![]);
        let mut audio_buf = pool.get_audio_buffer(128, 2);
        audio_buf.as_raw_mut().fill(0.5);
        batch.push(DataValue::Audio(audio_buf));

        let mut out_batch = node.process_buffer(batch, 128, &mut pool, &context);
        assert_eq!(consumer.slots(), 256); // No new slots
        out_batch.clear(&mut pool);
    }

    /// Helper: create a `ProcessContext` with a specific `bar_beat` value.
    fn context_at_beat(bar_beat: f64) -> ProcessContext<'static> {
        let mut ctx = ProcessContext::new(48000.0, 2, 0);
        let transport = Box::leak(Box::new(crate::graph::Transport {
            bar_beat,
            ..Default::default()
        }));
        ctx.transport = transport;
        ctx
    }

    #[test]
    fn test_sampling_recorder_punch_in() {
        let (producer, consumer) = RingBuffer::new(4096);
        let mut node = SamplingRecorderNode::new(producer);
        node.handle_message(crate::graph::GraphMessage::SetRecordMode(
            RecordMode::PunchIn {
                start: 2.0,
                end: 6.0,
            },
        ));
        node.handle_message(crate::graph::GraphMessage::RecordStart);

        let mut pool = AudioBufferPool::new();

        // Outside punch region — should not record
        let ctx_out = context_at_beat(1.0);
        let mut batch = DataBatch::new(vec![]);
        let mut audio_buf = pool.get_audio_buffer(64, 2);
        audio_buf.as_raw_mut().fill(0.5);
        batch.push(DataValue::Audio(audio_buf));
        let mut out = node.process_buffer(batch, 64, &mut pool, &ctx_out);
        assert_eq!(consumer.slots(), 0, "Should not record before punch-in");
        out.clear(&mut pool);

        // Inside punch region — should record
        let ctx_in = context_at_beat(3.0);
        let mut batch = DataBatch::new(vec![]);
        let mut audio_buf = pool.get_audio_buffer(64, 2);
        audio_buf.as_raw_mut().fill(0.5);
        batch.push(DataValue::Audio(audio_buf));
        let mut out = node.process_buffer(batch, 64, &mut pool, &ctx_in);
        assert_eq!(consumer.slots(), 128, "Should record inside punch region");
        out.clear(&mut pool);

        // After punch region — should not record
        let ctx_after = context_at_beat(7.0);
        let mut batch = DataBatch::new(vec![]);
        let mut audio_buf = pool.get_audio_buffer(64, 2);
        audio_buf.as_raw_mut().fill(0.5);
        batch.push(DataValue::Audio(audio_buf));
        let mut out = node.process_buffer(batch, 64, &mut pool, &ctx_after);
        assert_eq!(consumer.slots(), 128, "Should not record after punch-out");
        out.clear(&mut pool);
    }

    #[test]
    fn test_sampling_recorder_loop_record() {
        let (producer, mut consumer) = RingBuffer::new(4096);
        let mut node = SamplingRecorderNode::new(producer);
        node.handle_message(crate::graph::GraphMessage::SetRecordMode(
            RecordMode::LoopRecord {
                start: 4.0,
                end: 8.0,
            },
        ));
        node.handle_message(crate::graph::GraphMessage::RecordStart);

        let mut pool = AudioBufferPool::new();

        // Take 1: inside region
        let ctx_in = context_at_beat(5.0);
        let mut batch = DataBatch::new(vec![]);
        let mut audio_buf = pool.get_audio_buffer(32, 2);
        audio_buf.as_raw_mut().fill(0.3);
        batch.push(DataValue::Audio(audio_buf));
        let mut out = node.process_buffer(batch, 32, &mut pool, &ctx_in);
        assert_eq!(consumer.slots(), 64);
        out.clear(&mut pool);

        // Outside region
        let ctx_out = context_at_beat(9.0);
        let mut batch = DataBatch::new(vec![]);
        let mut audio_buf = pool.get_audio_buffer(32, 2);
        audio_buf.as_raw_mut().fill(0.1);
        batch.push(DataValue::Audio(audio_buf));
        let mut out = node.process_buffer(batch, 32, &mut pool, &ctx_out);
        assert_eq!(consumer.slots(), 64, "Should not record outside loop");
        out.clear(&mut pool);

        // Take 2: re-enter region — should get NaN separator + audio
        let ctx_in2 = context_at_beat(4.5);
        let mut batch = DataBatch::new(vec![]);
        let mut audio_buf = pool.get_audio_buffer(32, 2);
        audio_buf.as_raw_mut().fill(0.8);
        batch.push(DataValue::Audio(audio_buf));
        let mut out = node.process_buffer(batch, 32, &mut pool, &ctx_in2);
        // 64 (take1) + 2 (NaN sep, 2ch) + 64 (take2) = 130
        assert_eq!(consumer.slots(), 130);
        out.clear(&mut pool);

        // Verify NaN separator
        for _ in 0..64 {
            assert!(!consumer.pop().unwrap().is_nan());
        }
        for _ in 0..2 {
            assert!(consumer.pop().unwrap().is_nan(), "Expected NaN separator");
        }
        for _ in 0..64 {
            assert!(!consumer.pop().unwrap().is_nan());
        }
    }
}
