//! Zero-allocation real-time Shared-Memory IPC sink node.
//!
//! [`ShmSinkNode`] extracts stereo/multi-channel audio snapshots and control parameters
//! and pushes compact 32-byte [`crate::io::external_worker::ExternalSignalEvent`] packets into a lock-free [`rtrb::Producer`]
//! drained by `crate::io::external_worker::ExternalIoWorker` into `crate::shm::ShmRingBuffer`.

use alloc::string::{String, ToString};

use audio_engine_macros::audio_node;
use rtrb::Producer;

use crate::{
    graph::{AudioBufferPool, DataValue, NodeSubsystemRole, ProcessContext, SendProducer},
    io::external_worker::ExternalSignalEvent,
};

/// Real-time Shared-Memory IPC sink and zero-latency audio passthrough tap.
#[derive(Debug)]
#[audio_node]
#[node(
    name = "ShmOut",
    doc = "docs/modules/shm_out.md",
    manual_state,
    cannot_cluster
)]
#[inputs(
    r#in(
        Audio,
        Control,
        doc = "Primary audio or control signal written to shared memory and passed through."
    ),
    aux1(
        Control,
        Audio,
        min = -10000.0,
        max = 10000.0,
        default = 0.0,
        doc = "Optional auxiliary control/audio value packed into channel 2."
    ),
    aux2(
        Control,
        Audio,
        min = -10000.0,
        max = 10000.0,
        default = 0.0,
        doc = "Optional auxiliary control/audio value packed into channel 3."
    ),
    channels(
        Control,
        min = 1.0,
        max = 4.0,
        default = 2.0,
        integer,
        doc = "Number of active IPC channels (1 to 4)."
    ),
    rate(
        Control,
        min = 1.0,
        max = 1000.0,
        default = 240.0,
        unit = "Hz",
        doc = "Shared-memory frame update rate in Hz (1 to 1000 Hz)."
    )
)]
#[outputs(out(Audio, required, doc = "Zero-latency audio passthrough."))]
pub struct ShmSinkNode {
    /// Lock-free SPSC ring buffer producer connected to `crate::io::external_worker::ExternalIoWorker`.
    pub producer: Option<SendProducer<ExternalSignalEvent>>,
    /// Registered endpoint index in [`crate::io::external_worker::ExternalEndpointRegistry`].
    pub endpoint_id: u16,
    /// Shared-memory segment name hint (e.g. `"/tona_shm_0"`).
    pub shm_name: String,
    /// Auxiliary channel 2 value.
    pub aux1: f32,
    /// Auxiliary channel 3 value.
    pub aux2: f32,
    /// Number of active IPC channels (`1..=4`).
    pub channels: f32,
    /// Update rate in Hz (`1.0..=1000.0`).
    pub rate: f32,
    /// Manual node bypass flag.
    pub is_bypassed: bool,
    /// Fractional sample accumulator for IPC frame cadence.
    sample_accum: f64,
    /// Total samples processed since reset.
    samples_processed: u64,
    /// Total SHM frame events emitted into the ring buffer.
    emitted_frames: u64,
}

// SAFETY: `producer` is only mutated via `&mut self` on the audio thread.
unsafe impl Sync for ShmSinkNode {}

impl Default for ShmSinkNode {
    fn default() -> Self {
        Self::new(0, None)
    }
}

impl ShmSinkNode {
    /// Creates a new `ShmSinkNode` with `endpoint_id` and an optional lock-free producer.
    #[must_use]
    pub fn new(endpoint_id: u16, producer: Option<Producer<ExternalSignalEvent>>) -> Self {
        Self {
            producer: producer.map(SendProducer),
            endpoint_id,
            shm_name: String::from("/tona_shm_0"),
            aux1: 0.0,
            aux2: 0.0,
            channels: 2.0,
            rate: 240.0,
            is_bypassed: false,
            sample_accum: 0.0,
            samples_processed: 0,
            emitted_frames: 0,
        }
    }

    /// Attaches or replaces the lock-free `rtrb::Producer<ExternalSignalEvent>`.
    pub fn set_producer(&mut self, producer: Option<Producer<ExternalSignalEvent>>) {
        self.producer = producer.map(SendProducer);
    }

    /// Returns the total number of SHM frames pushed since construction or `reset()`.
    #[must_use]
    pub const fn emitted_frames(&self) -> u64 {
        self.emitted_frames
    }

    #[must_use]
    pub const fn subsystem_role_impl(&self) -> NodeSubsystemRole {
        NodeSubsystemRole::ExternalSignalSink
    }

    #[must_use]
    pub const fn is_bypassed_impl(&self) -> bool {
        self.is_bypassed
    }

    pub const fn set_bypass_impl(&mut self, bypass: bool) {
        self.is_bypassed = bypass;
    }

    pub const fn poll_status_impl(&mut self) -> Option<crate::status::StatusUpdate> {
        None
    }

    #[must_use]
    pub const fn active_voices_impl(&self) -> u32 {
        0
    }

    pub const fn get_midi_output_impl(
        &mut self,
    ) -> Option<alloc::vec::Vec<crate::events::TimedMidiEvent>> {
        None
    }

    pub fn handle_message_impl(&mut self, _message: crate::graph::GraphMessage) {}

    #[must_use]
    pub const fn latency_samples_impl(&self) -> u32 {
        0
    }

    pub const fn reset_impl(&mut self) {
        self.sample_accum = 0.0;
        self.samples_processed = 0;
        self.emitted_frames = 0;
    }

    pub fn set_string_parameter_impl(&mut self, name: &str, value: &str) {
        match name {
            "name" | "path" | "shm_path" | "segment" => {
                self.shm_name = value.to_string();
            }
            _ => {}
        }
    }

    pub(crate) fn process(
        &mut self,
        inputs: ShmSinkNodeInputs,
        outputs: &mut ShmSinkNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let rate = inputs.rate.base().clamp(1.0, 1000.0);
        let ch_count = inputs.channels.base().clamp(1.0, 4.0) as u8;

        let (val_l, val_r, out_buf) = match inputs.r#in {
            Some(DataValue::Audio(buf)) => {
                let (l, r) = if buf.is_silent() || buf.as_raw().is_empty() {
                    (0.0, 0.0)
                } else {
                    let raw = buf.as_raw();
                    let gain = buf.gain;
                    let ch = buf.channels().max(1);
                    let l = raw[0] * gain;
                    let r = if ch > 1 && raw.len() > 1 {
                        raw[1] * gain
                    } else {
                        l
                    };
                    (l, r)
                };
                (l, r, buf)
            }
            Some(DataValue::Control(v)) => {
                let mut buf = pool.get_audio_buffer_zeroed(frames, context.channels.max(1));
                buf.as_raw_mut().fill(v);
                (v, v, buf)
            }
            Some(other) => {
                other.recycle(pool);
                (
                    0.0,
                    0.0,
                    pool.get_audio_buffer_zeroed(frames, context.channels.max(1)),
                )
            }
            None => (
                0.0,
                0.0,
                pool.get_audio_buffer_zeroed(frames, context.channels.max(1)),
            ),
        };

        let sr = context.sample_rate.max(1.0);
        let samples_per_tick = (sr / f64::from(rate)).max(1.0);
        self.sample_accum += frames as f64;
        self.samples_processed = self.samples_processed.wrapping_add(frames as u64);

        if self.sample_accum >= samples_per_tick {
            self.sample_accum %= samples_per_tick;
            let last_idx = frames.saturating_sub(1);
            let payload = [
                val_l,
                val_r,
                inputs.aux1.at(last_idx),
                inputs.aux2.at(last_idx),
            ];
            self.emitted_frames = self.emitted_frames.wrapping_add(1);
            if let Some(prod) = self.producer.as_mut() {
                let ev = ExternalSignalEvent::shm_frame(
                    self.samples_processed,
                    self.endpoint_id,
                    ch_count,
                    payload,
                );
                let _pushed = crate::io::external_worker::try_push_external_signal(&mut prod.0, ev);
            }
        }

        outputs.set_out(out_buf, pool);
    }
}

#[cfg(test)]
mod tests {
    use rtrb::RingBuffer;

    use super::*;
    use crate::{
        graph::{DataBatch, GraphNode},
        io::external_worker::ExternalSignalKind,
    };

    const DEFAULT_SHM_NAME: &str = "/tona_shm_0";
    const CUSTOM_SHM_NAME: &str = "/tona_custom_shm";
    const DEFAULT_AUX: f32 = 0.0;
    const DEFAULT_CHANNELS: f32 = 2.0;
    const DEFAULT_RATE_HZ: f32 = 240.0;
    const TEST_AUX1: f32 = 0.3;
    const TEST_AUX2: f32 = -0.7;
    const TEST_CHANNELS: f32 = 4.0;
    const TEST_CHANNELS_U8: u8 = 4;
    const TEST_RATE_HZ: f32 = 500.0;
    const RING_CAPACITY: usize = 16;
    const TEST_ENDPOINT_ID: u16 = 3;
    const PROC_RATE_HZ: f32 = 100.0;
    const PROC_AUX1: f32 = 0.6;
    const PROC_AUX2: f32 = -0.4;
    const PROC_SAMPLE_RATE: f32 = 10_000.0;
    const PROC_CHANNELS: usize = 2;
    const PROC_FRAMES: usize = 128;
    const SAMPLE_LEFT: f32 = 0.2;
    const SAMPLE_RIGHT: f32 = 0.8;
    const CTRL_INPUT_VAL: f32 = 0.5;
    const TOLERANCE: f32 = 1e-6;

    #[test]
    fn test_shm_sink_default_construction_and_parameters() {
        let mut node = ShmSinkNode::default();
        assert_eq!(node.endpoint_id, 0);
        assert_eq!(node.shm_name, DEFAULT_SHM_NAME);
        assert!((node.aux1 - DEFAULT_AUX).abs() < f32::EPSILON);
        assert!((node.aux2 - DEFAULT_AUX).abs() < f32::EPSILON);
        assert!((node.channels - DEFAULT_CHANNELS).abs() < f32::EPSILON);
        assert!((node.rate - DEFAULT_RATE_HZ).abs() < f32::EPSILON);
        assert_eq!(node.emitted_frames(), 0);
        assert_eq!(node.subsystem_role(), NodeSubsystemRole::ExternalSignalSink);
        assert_eq!(node.latency_samples(), 0);
        assert_eq!(node.active_voices(), 0);
        assert!(!node.is_bypassed());

        node.set_bypass(true);
        assert!(node.is_bypassed());
        node.set_bypass(false);
        assert!(!node.is_bypassed());

        node.set_parameter("aux1", DataValue::Control(TEST_AUX1));
        node.set_parameter("aux2", DataValue::Control(TEST_AUX2));
        node.set_parameter("channels", DataValue::Control(TEST_CHANNELS));
        node.set_parameter("rate", DataValue::Control(TEST_RATE_HZ));
        node.set_string_parameter_impl("name", CUSTOM_SHM_NAME);

        assert_eq!(
            node.get_parameter("aux1"),
            Some(DataValue::Control(TEST_AUX1))
        );
        assert_eq!(
            node.get_parameter("aux2"),
            Some(DataValue::Control(TEST_AUX2))
        );
        assert_eq!(
            node.get_parameter("channels"),
            Some(DataValue::Control(TEST_CHANNELS))
        );
        assert_eq!(
            node.get_parameter("rate"),
            Some(DataValue::Control(TEST_RATE_HZ))
        );
        assert_eq!(node.shm_name, CUSTOM_SHM_NAME);

        let def = node.definition();
        assert_eq!(def.name, ShmSinkNode::NODE_NAME);
        assert_ne!(node.parameters().len(), 0);
    }

    #[test]
    fn test_shm_sink_process_buffer_and_reset() {
        let (prod, mut cons) = RingBuffer::<ExternalSignalEvent>::new(RING_CAPACITY);
        let mut node = ShmSinkNode::new(TEST_ENDPOINT_ID, Some(prod));
        node.set_parameter("channels", DataValue::Control(TEST_CHANNELS));
        node.set_parameter("rate", DataValue::Control(PROC_RATE_HZ));
        node.set_parameter("aux1", DataValue::Control(PROC_AUX1));
        node.set_parameter("aux2", DataValue::Control(PROC_AUX2));

        let mut pool = AudioBufferPool::new();
        let context = ProcessContext::new(PROC_SAMPLE_RATE, PROC_CHANNELS, 0);

        let mut in_buf = pool.get_audio_buffer_zeroed(PROC_FRAMES, PROC_CHANNELS);
        in_buf.as_raw_mut()[0] = SAMPLE_LEFT;
        in_buf.as_raw_mut()[1] = SAMPLE_RIGHT;
        let mut inputs = DataBatch::default();
        inputs.push(DataValue::Audio(in_buf));

        let outputs = node.process_buffer(inputs, PROC_FRAMES, &mut pool, &context);
        assert_eq!(outputs.len(), 1);
        let out_audio = outputs[0].as_audio().expect("Expected audio passthrough");
        assert!((out_audio.as_raw()[0] - SAMPLE_LEFT).abs() < TOLERANCE);
        assert!((out_audio.as_raw()[1] - SAMPLE_RIGHT).abs() < TOLERANCE);
        assert_eq!(node.emitted_frames(), 1);

        let ev = cons.pop().expect("Expected SHM frame event in ring buffer");
        assert_eq!(ev.signal_kind, ExternalSignalKind::ShmFrame as u8);
        assert_eq!(ev.endpoint_id, TEST_ENDPOINT_ID);
        assert_eq!(ev.channel, TEST_CHANNELS_U8);
        assert_eq!(ev.sample_frame, PROC_FRAMES as u64);
        assert!((ev.values[0] - SAMPLE_LEFT).abs() < TOLERANCE);
        assert!((ev.values[1] - SAMPLE_RIGHT).abs() < TOLERANCE);
        assert!((ev.values[2] - PROC_AUX1).abs() < TOLERANCE);
        assert!((ev.values[3] - PROC_AUX2).abs() < TOLERANCE);

        node.reset();
        assert_eq!(node.emitted_frames(), 0);

        let mut ctrl_inputs = DataBatch::default();
        ctrl_inputs.push(DataValue::Control(CTRL_INPUT_VAL));
        let ctrl_outputs = node.process_buffer(ctrl_inputs, PROC_FRAMES, &mut pool, &context);
        let ctrl_audio = ctrl_outputs[0]
            .as_audio()
            .expect("Expected audio output from control input");
        assert!((ctrl_audio.as_raw()[0] - CTRL_INPUT_VAL).abs() < TOLERANCE);
        assert_eq!(node.emitted_frames(), 1);

        let ev2 = cons.pop().expect("Expected SHM frame event after reset");
        assert_eq!(ev2.sample_frame, PROC_FRAMES as u64);
        assert!((ev2.values[0] - CTRL_INPUT_VAL).abs() < TOLERANCE);
        assert!((ev2.values[1] - CTRL_INPUT_VAL).abs() < TOLERANCE);
    }
}
