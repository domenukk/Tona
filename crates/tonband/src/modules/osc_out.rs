//! Zero-allocation real-time Open Sound Control (`OSC 1.0`) sink node.
//!
//! [`OscOutNode`] decimates incoming `Audio` or `Control` signals at a configurable rate
//! (`rate` Hz, default `120.0 Hz`) with change hysteresis (`epsilon`, default `0.001`) and
//! pushes compact 32-byte [`crate::io::external_worker::ExternalSignalEvent`] packets into a lock-free [`rtrb::Producer`]
//! drained by `crate::io::external_worker::ExternalIoWorker`.

use alloc::string::{String, ToString};

use audio_engine_macros::audio_node;
use rtrb::Producer;

use crate::{
    graph::{AudioBufferPool, DataValue, NodeSubsystemRole, ProcessContext, SendProducer},
    io::external_worker::ExternalSignalEvent,
};

/// Real-time Open Sound Control (`OSC 1.0`) sink and inline passthrough tap.
#[derive(Debug)]
#[audio_node]
#[node(
    name = "OscOut",
    doc = "docs/modules/osc_out.md",
    leading = "source",
    manual_state,
    cannot_cluster
)]
#[inputs(
    r#in(
        Audio,
        Control,
        doc = "Primary audio or control signal to transmit via OSC and pass through."
    ),
    arg2(
        Control,
        Audio,
        min = -10000.0,
        max = 10000.0,
        default = 0.0,
        doc = "Optional second OSC float argument."
    ),
    arg3(
        Control,
        Audio,
        min = -10000.0,
        max = 10000.0,
        default = 0.0,
        doc = "Optional third OSC float argument."
    ),
    arg4(
        Control,
        Audio,
        min = -10000.0,
        max = 10000.0,
        default = 0.0,
        doc = "Optional fourth OSC float argument."
    ),
    rate(
        Control,
        min = 1.0,
        max = 1000.0,
        default = 120.0,
        unit = "Hz",
        doc = "Maximum OSC packet transmission rate in Hz."
    ),
    epsilon(
        Control,
        min = 0.0,
        max = 1.0,
        default = 0.001,
        doc = "Change hysteresis threshold below which redundant OSC packets are suppressed."
    ),
    arg_count(
        Control,
        min = 1.0,
        max = 4.0,
        default = 1.0,
        integer,
        doc = "Number of float arguments per OSC message (1 to 4)."
    )
)]
#[outputs(out(Audio, required, doc = "Zero-latency audio passthrough."))]
pub struct OscOutNode {
    /// Lock-free SPSC ring buffer producer connected to `crate::io::external_worker::ExternalIoWorker`.
    pub producer: Option<SendProducer<ExternalSignalEvent>>,
    /// Registered endpoint index in [`crate::io::external_worker::ExternalEndpointRegistry`].
    pub endpoint_id: u16,
    /// Destination UDP `host:port` (e.g. `"127.0.0.1:9000"`).
    pub target_addr: String,
    /// OSC address pattern (e.g. `"/vibe/signal"`).
    pub address_pattern: String,
    /// Optional second float argument baseline.
    pub arg2: f32,
    /// Optional third float argument baseline.
    pub arg3: f32,
    /// Optional fourth float argument baseline.
    pub arg4: f32,
    /// Maximum packet transmission rate in Hz.
    pub rate: f32,
    /// Change hysteresis threshold.
    pub epsilon: f32,
    /// Number of float arguments per OSC packet (`1..=4`).
    pub arg_count: f32,
    /// Manual node bypass flag.
    pub is_bypassed: bool,
    /// Fractional sample accumulator for decimation cadence.
    sample_accum: f64,
    /// Total samples processed since reset.
    samples_processed: u64,
    /// Previously transmitted payload values (initialized to `f32::NAN` so first tick always sends).
    last_sent_values: [f32; 4],
    /// Total OSC events emitted into the ring buffer.
    emitted_packets: u64,
}

// SAFETY: `producer` is only mutated via `&mut self` on the audio thread.
unsafe impl Sync for OscOutNode {}

impl Default for OscOutNode {
    fn default() -> Self {
        Self::new(0, None)
    }
}

impl OscOutNode {
    /// Creates a new `OscOutNode` with `endpoint_id` and an optional lock-free producer.
    #[must_use]
    pub fn new(endpoint_id: u16, producer: Option<Producer<ExternalSignalEvent>>) -> Self {
        Self {
            producer: producer.map(SendProducer),
            endpoint_id,
            target_addr: String::from("127.0.0.1:9000"),
            address_pattern: String::from("/vibe/signal"),
            arg2: 0.0,
            arg3: 0.0,
            arg4: 0.0,
            rate: 120.0,
            epsilon: 0.001,
            arg_count: 1.0,
            is_bypassed: false,
            sample_accum: 0.0,
            samples_processed: 0,
            last_sent_values: [f32::NAN; 4],
            emitted_packets: 0,
        }
    }

    /// Attaches or replaces the lock-free `rtrb::Producer<ExternalSignalEvent>`.
    pub fn set_producer(&mut self, producer: Option<Producer<ExternalSignalEvent>>) {
        self.producer = producer.map(SendProducer);
    }

    /// Returns the total number of OSC events pushed since construction or `reset()`.
    #[must_use]
    pub const fn emitted_packets(&self) -> u64 {
        self.emitted_packets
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
        self.last_sent_values = [f32::NAN; 4];
        self.emitted_packets = 0;
    }

    pub fn set_string_parameter_impl(&mut self, name: &str, value: &str) {
        match name {
            "target" | "host" | "dest" | "target_addr" => {
                self.target_addr = value.to_string();
            }
            "address" | "addr" | "path" | "pattern" | "address_pattern" => {
                self.address_pattern = value.to_string();
            }
            _ => {}
        }
    }

    pub(crate) fn process(
        &mut self,
        inputs: OscOutNodeInputs,
        outputs: &mut OscOutNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let rate = inputs.rate.base().clamp(1.0, 1000.0);
        let epsilon = inputs.epsilon.base().clamp(0.0, 1.0);
        let arg_count = inputs.arg_count.base().clamp(1.0, 4.0) as u8;

        // Extract primary signal scalar (peak/control) and passthrough audio buffer
        let (primary_val, out_buf) = match inputs.r#in {
            Some(DataValue::Audio(buf)) => {
                let val = if buf.is_silent() || buf.as_raw().is_empty() {
                    0.0
                } else {
                    let raw = buf.as_raw();
                    let gain = buf.gain;
                    // Use last frame sample (or peak) for responsive control/envelope tracking
                    raw[0] * gain
                };
                (val, buf)
            }
            Some(DataValue::Control(v)) => {
                let mut buf = pool.get_audio_buffer_zeroed(frames, context.channels.max(1));
                buf.as_raw_mut().fill(v);
                (v, buf)
            }
            Some(other) => {
                other.recycle(pool);
                (
                    0.0,
                    pool.get_audio_buffer_zeroed(frames, context.channels.max(1)),
                )
            }
            None => (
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
            let candidate = [
                primary_val,
                inputs.arg2.at(last_idx),
                inputs.arg3.at(last_idx),
                inputs.arg4.at(last_idx),
            ];
            let count_usize = usize::from(arg_count);
            let mut changed = self.last_sent_values[0].is_nan();
            if !changed {
                for (&cand, &prev) in candidate[..count_usize]
                    .iter()
                    .zip(&self.last_sent_values[..count_usize])
                {
                    if (cand - prev).abs() >= epsilon {
                        changed = true;
                        break;
                    }
                }
            }
            if changed {
                self.last_sent_values = candidate;
                self.emitted_packets = self.emitted_packets.wrapping_add(1);
                if let Some(prod) = self.producer.as_mut() {
                    let ev = ExternalSignalEvent::osc_float(
                        self.samples_processed,
                        self.endpoint_id,
                        arg_count,
                        candidate,
                    );
                    let _pushed =
                        crate::io::external_worker::try_push_external_signal(&mut prod.0, ev);
                }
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

    const DEFAULT_TARGET_ADDR: &str = "127.0.0.1:9000";
    const CUSTOM_TARGET_ADDR: &str = "192.168.1.10:8000";
    const DEFAULT_ADDR_PATTERN: &str = "/vibe/signal";
    const CUSTOM_ADDR_PATTERN: &str = "/synth/cutoff";
    const DEFAULT_RATE_HZ: f32 = 120.0;
    const DEFAULT_EPSILON: f32 = 0.001;
    const DEFAULT_ARG_COUNT: f32 = 1.0;
    const TEST_ARG2: f32 = 1.5;
    const TEST_ARG3: f32 = -2.5;
    const TEST_ARG4: f32 = 42.0;
    const TEST_RATE_HZ: f32 = 250.0;
    const TEST_EPSILON: f32 = 0.05;
    const TEST_ARG_COUNT: f32 = 4.0;
    const RING_CAPACITY: usize = 16;
    const TEST_ENDPOINT_ID: u16 = 9;
    const PROC_RATE_HZ: f32 = 100.0;
    const PROC_EPSILON: f32 = 0.01;
    const PROC_ARG_COUNT: f32 = 2.0;
    const PROC_ARG_COUNT_U8: u8 = 2;
    const PROC_ARG2: f32 = 0.75;
    const PROC_SAMPLE_RATE: f32 = 10_000.0;
    const PROC_CHANNELS: usize = 2;
    const PROC_FRAMES: usize = 128;
    const PRIMARY_SAMPLE: f32 = 0.4;
    const SUB_EPSILON_SAMPLE: f32 = 0.405;
    const TOLERANCE: f32 = 1e-6;

    #[test]
    fn test_osc_out_default_construction_and_parameters() {
        let mut node = OscOutNode::default();
        assert_eq!(node.endpoint_id, 0);
        assert_eq!(node.target_addr, DEFAULT_TARGET_ADDR);
        assert_eq!(node.address_pattern, DEFAULT_ADDR_PATTERN);
        assert!((node.rate - DEFAULT_RATE_HZ).abs() < f32::EPSILON);
        assert!((node.epsilon - DEFAULT_EPSILON).abs() < f32::EPSILON);
        assert!((node.arg_count - DEFAULT_ARG_COUNT).abs() < f32::EPSILON);
        assert_eq!(node.emitted_packets(), 0);
        assert_eq!(node.subsystem_role(), NodeSubsystemRole::ExternalSignalSink);
        assert_eq!(node.latency_samples(), 0);
        assert_eq!(node.active_voices(), 0);
        assert!(!node.is_bypassed());

        node.set_bypass(true);
        assert!(node.is_bypassed());
        node.set_bypass(false);
        assert!(!node.is_bypassed());

        node.set_parameter("arg2", DataValue::Control(TEST_ARG2));
        node.set_parameter("arg3", DataValue::Control(TEST_ARG3));
        node.set_parameter("arg4", DataValue::Control(TEST_ARG4));
        node.set_parameter("rate", DataValue::Control(TEST_RATE_HZ));
        node.set_parameter("epsilon", DataValue::Control(TEST_EPSILON));
        node.set_parameter("arg_count", DataValue::Control(TEST_ARG_COUNT));
        node.set_string_parameter_impl("target", CUSTOM_TARGET_ADDR);
        node.set_string_parameter_impl("address", CUSTOM_ADDR_PATTERN);

        assert_eq!(
            node.get_parameter("arg2"),
            Some(DataValue::Control(TEST_ARG2))
        );
        assert_eq!(
            node.get_parameter("arg3"),
            Some(DataValue::Control(TEST_ARG3))
        );
        assert_eq!(
            node.get_parameter("arg4"),
            Some(DataValue::Control(TEST_ARG4))
        );
        assert_eq!(
            node.get_parameter("rate"),
            Some(DataValue::Control(TEST_RATE_HZ))
        );
        assert_eq!(
            node.get_parameter("epsilon"),
            Some(DataValue::Control(TEST_EPSILON))
        );
        assert_eq!(
            node.get_parameter("arg_count"),
            Some(DataValue::Control(TEST_ARG_COUNT))
        );
        assert_eq!(node.target_addr, CUSTOM_TARGET_ADDR);
        assert_eq!(node.address_pattern, CUSTOM_ADDR_PATTERN);

        let def = node.definition();
        assert_eq!(def.name, OscOutNode::NODE_NAME);
        assert_ne!(node.parameters().len(), 0);
    }

    #[test]
    fn test_osc_out_process_buffer_and_reset() {
        let (prod, mut cons) = RingBuffer::<ExternalSignalEvent>::new(RING_CAPACITY);
        let mut node = OscOutNode::new(TEST_ENDPOINT_ID, Some(prod));
        node.set_parameter("rate", DataValue::Control(PROC_RATE_HZ));
        node.set_parameter("epsilon", DataValue::Control(PROC_EPSILON));
        node.set_parameter("arg_count", DataValue::Control(PROC_ARG_COUNT));
        node.set_parameter("arg2", DataValue::Control(PROC_ARG2));

        let mut pool = AudioBufferPool::new();
        let context = ProcessContext::new(PROC_SAMPLE_RATE, PROC_CHANNELS, 0);

        let mut in_buf = pool.get_audio_buffer_zeroed(PROC_FRAMES, PROC_CHANNELS);
        in_buf.as_raw_mut().fill(PRIMARY_SAMPLE);
        let mut inputs = DataBatch::default();
        inputs.push(DataValue::Audio(in_buf));

        let outputs = node.process_buffer(inputs, PROC_FRAMES, &mut pool, &context);
        assert_eq!(outputs.len(), 1);
        let out_audio = outputs[0].as_audio().expect("Expected audio passthrough");
        assert!((out_audio.as_raw()[0] - PRIMARY_SAMPLE).abs() < TOLERANCE);
        assert_eq!(node.emitted_packets(), 1);

        let ev = cons.pop().expect("Expected OSC event in ring buffer");
        assert_eq!(ev.signal_kind, ExternalSignalKind::OscFloat as u8);
        assert_eq!(ev.endpoint_id, TEST_ENDPOINT_ID);
        assert_eq!(ev.channel, PROC_ARG_COUNT_U8);
        assert_eq!(ev.sample_frame, PROC_FRAMES as u64);
        assert!((ev.values[0] - PRIMARY_SAMPLE).abs() < TOLERANCE);
        assert!((ev.values[1] - PROC_ARG2).abs() < TOLERANCE);

        // Changes smaller than epsilon should be suppressed.
        let mut sub_epsilon_inputs = DataBatch::default();
        sub_epsilon_inputs.push(DataValue::Control(SUB_EPSILON_SAMPLE));
        let suppressed_out =
            node.process_buffer(sub_epsilon_inputs, PROC_FRAMES, &mut pool, &context);
        assert_eq!(suppressed_out.len(), 1);
        assert_eq!(node.emitted_packets(), 1);
        assert_eq!(cons.pop(), Err(rtrb::PopError::Empty));

        // Reset clears hysteresis history and packet counter so next block transmits.
        node.reset();
        assert_eq!(node.emitted_packets(), 0);

        let mut post_reset_inputs = DataBatch::default();
        post_reset_inputs.push(DataValue::Control(SUB_EPSILON_SAMPLE));
        let reset_out = node.process_buffer(post_reset_inputs, PROC_FRAMES, &mut pool, &context);
        assert_eq!(reset_out.len(), 1);
        assert_eq!(node.emitted_packets(), 1);
        let resent = cons
            .pop()
            .expect("Expected OSC event after reset clears hysteresis state");
        assert_eq!(resent.endpoint_id, TEST_ENDPOINT_ID);
    }
}
