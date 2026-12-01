//! Zero-allocation real-time Art-Net DMX512 lighting sink node.
//!
//! [`DmxOutNode`] maps incoming `Audio` or `Control` signals in `[0.0, 1.0]` to `1..=4`
//! contiguous DMX512 channels starting at 1-based `channel` (`1..=512`) in `universe`,
//! decimates updates at `rate` Hz (default `44.0 Hz`, the DMX512 physical maximum), and
//! pushes compact 32-byte [`crate::io::external_worker::ExternalSignalEvent`] packets into a lock-free [`rtrb::Producer`]
//! drained by `crate::io::external_worker::ExternalIoWorker`.

use alloc::string::{String, ToString};

use audio_engine_macros::audio_node;
use rtrb::Producer;

use crate::{
    graph::{AudioBufferPool, DataValue, NodeSubsystemRole, ProcessContext, SendProducer},
    io::external_worker::ExternalSignalEvent,
};

/// Real-time Art-Net (`OpOutput` `0x5000`) DMX512 lighting sink and passthrough tap.
#[derive(Debug)]
#[audio_node]
#[node(
    name = "DmxOut",
    doc = "docs/modules/dmx_out.md",
    manual_state,
    cannot_cluster
)]
#[inputs(
    r#in(
        Audio,
        Control,
        doc = "Primary [0.0, 1.0] audio or control signal mapped to DMX slot channel."
    ),
    ch2(
        Control,
        Audio,
        min = 0.0,
        max = 1.0,
        default = 0.0,
        doc = "Optional [0.0, 1.0] control/audio signal mapped to DMX slot channel + 1."
    ),
    ch3(
        Control,
        Audio,
        min = 0.0,
        max = 1.0,
        default = 0.0,
        doc = "Optional [0.0, 1.0] control/audio signal mapped to DMX slot channel + 2."
    ),
    ch4(
        Control,
        Audio,
        min = 0.0,
        max = 1.0,
        default = 0.0,
        doc = "Optional [0.0, 1.0] control/audio signal mapped to DMX slot channel + 3."
    ),
    universe(
        Control,
        min = 0.0,
        max = 32767.0,
        default = 0.0,
        doc = "Art-Net universe index (0 to 32767)."
    ),
    channel(
        Control,
        min = 1.0,
        max = 512.0,
        default = 1.0,
        integer,
        doc = "Starting 1-based DMX512 slot index (1 to 512)."
    ),
    slot_count(
        Control,
        min = 1.0,
        max = 4.0,
        default = 1.0,
        integer,
        doc = "Number of contiguous DMX slots driven by this node (1 to 4)."
    ),
    rate(
        Control,
        min = 1.0,
        max = 44.0,
        default = 44.0,
        unit = "Hz",
        doc = "Maximum Art-Net DMX512 refresh rate in Hz (1 to 44 Hz)."
    )
)]
#[outputs(out(Audio, required, doc = "Zero-latency audio passthrough."))]
pub struct DmxOutNode {
    /// Lock-free SPSC ring buffer producer connected to `crate::io::external_worker::ExternalIoWorker`.
    pub producer: Option<SendProducer<ExternalSignalEvent>>,
    /// Registered endpoint index in [`crate::io::external_worker::ExternalEndpointRegistry`].
    pub endpoint_id: u16,
    /// Destination Art-Net UDP `host:port` (default `"127.0.0.1:6454"`).
    pub target_addr: String,
    /// Second DMX slot normalized value (`0.0..=1.0`).
    pub ch2: f32,
    /// Third DMX slot normalized value (`0.0..=1.0`).
    pub ch3: f32,
    /// Fourth DMX slot normalized value (`0.0..=1.0`).
    pub ch4: f32,
    /// Art-Net universe index (`0..=32767`).
    pub universe: f32,
    /// Starting 1-based DMX512 channel (`1..=512`).
    pub channel: f32,
    /// Number of contiguous DMX slots driven (`1..=4`).
    pub slot_count: f32,
    /// Maximum refresh rate in Hz (`1.0..=44.0`).
    pub rate: f32,
    /// Manual node bypass flag.
    pub is_bypassed: bool,
    /// Fractional sample accumulator for DMX refresh cadence.
    sample_accum: f64,
    /// Total samples processed since reset.
    samples_processed: u64,
    /// Previously transmitted 8-bit DMX slot values (`0..=255`, or `u16::MAX` before first frame).
    last_sent_bytes: [u16; 4],
    /// Total DMX events emitted into the ring buffer.
    emitted_packets: u64,
}

// SAFETY: `producer` is only mutated via `&mut self` on the audio thread.
unsafe impl Sync for DmxOutNode {}

impl Default for DmxOutNode {
    fn default() -> Self {
        Self::new(0, None)
    }
}

impl DmxOutNode {
    /// Creates a new `DmxOutNode` with `endpoint_id` and an optional lock-free producer.
    #[must_use]
    pub fn new(endpoint_id: u16, producer: Option<Producer<ExternalSignalEvent>>) -> Self {
        Self {
            producer: producer.map(SendProducer),
            endpoint_id,
            target_addr: String::from("127.0.0.1:6454"),
            ch2: 0.0,
            ch3: 0.0,
            ch4: 0.0,
            universe: 0.0,
            channel: 1.0,
            slot_count: 1.0,
            rate: 44.0,
            is_bypassed: false,
            sample_accum: 0.0,
            samples_processed: 0,
            last_sent_bytes: [u16::MAX; 4],
            emitted_packets: 0,
        }
    }

    /// Attaches or replaces the lock-free `rtrb::Producer<ExternalSignalEvent>`.
    pub fn set_producer(&mut self, producer: Option<Producer<ExternalSignalEvent>>) {
        self.producer = producer.map(SendProducer);
    }

    /// Returns the total number of DMX events pushed since construction or `reset()`.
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
        self.last_sent_bytes = [u16::MAX; 4];
        self.emitted_packets = 0;
    }

    pub fn set_string_parameter_impl(&mut self, name: &str, value: &str) {
        match name {
            "target" | "host" | "dest" | "target_addr" => {
                self.target_addr = value.to_string();
            }
            _ => {}
        }
    }

    pub(crate) fn process(
        &mut self,
        inputs: DmxOutNodeInputs,
        outputs: &mut DmxOutNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let rate = inputs.rate.base().clamp(1.0, 44.0);
        let start_channel = inputs.channel.base().clamp(1.0, 512.0) as u32;
        let slot_count = inputs.slot_count.base().clamp(1.0, 4.0) as u8;
        let universe = inputs.universe.base().clamp(0.0, 32767.0);

        let (primary_val, out_buf) = match inputs.r#in {
            Some(DataValue::Audio(buf)) => {
                let val = if buf.is_silent() || buf.as_raw().is_empty() {
                    0.0
                } else {
                    (buf.as_raw()[0] * buf.gain).abs().clamp(0.0, 1.0)
                };
                (val, buf)
            }
            Some(DataValue::Control(v)) => {
                let clamped = v.clamp(0.0, 1.0);
                let mut buf = pool.get_audio_buffer_zeroed(frames, context.channels.max(1));
                buf.as_raw_mut().fill(clamped);
                (clamped, buf)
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
                primary_val.clamp(0.0, 1.0),
                inputs.ch2.at(last_idx).clamp(0.0, 1.0),
                inputs.ch3.at(last_idx).clamp(0.0, 1.0),
                inputs.ch4.at(last_idx).clamp(0.0, 1.0),
            ];
            let mut candidate_bytes = [0u16; 4];
            let mut changed = false;
            let count_usize = usize::from(slot_count);
            for i in 0..count_usize {
                let b = u16::from((candidate[i] * 255.0 + 0.5) as u8);
                candidate_bytes[i] = b;
                if b != self.last_sent_bytes[i] {
                    changed = true;
                }
            }
            if changed {
                self.last_sent_bytes = candidate_bytes;
                self.emitted_packets = self.emitted_packets.wrapping_add(1);
                if let Some(prod) = self.producer.as_mut() {
                    let universe_u32 = (universe as u32) & 0x7FFF;
                    let packed_param = (universe_u32 << 16) | (start_channel & 0xFFFF);
                    let ev = ExternalSignalEvent::dmx_channels(
                        self.samples_processed,
                        self.endpoint_id,
                        slot_count,
                        packed_param,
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

    const DEFAULT_TARGET_ADDR: &str = "127.0.0.1:6454";
    const CUSTOM_TARGET_ADDR: &str = "10.0.0.50:6454";
    const DEFAULT_UNIVERSE: f32 = 0.0;
    const DEFAULT_CHANNEL: f32 = 1.0;
    const DEFAULT_SLOT_COUNT: f32 = 1.0;
    const DEFAULT_RATE_HZ: f32 = 44.0;
    const TEST_UNIVERSE: f32 = 3.0;
    const TEST_CHANNEL: f32 = 17.0;
    const TEST_SLOT_COUNT: f32 = 4.0;
    const TEST_RATE_HZ: f32 = 30.0;
    const TEST_CH2: f32 = 0.25;
    const TEST_CH3: f32 = 0.5;
    const TEST_CH4: f32 = 0.75;
    const RING_CAPACITY: usize = 16;
    const TEST_ENDPOINT_ID: u16 = 5;
    const PROC_UNIVERSE: f32 = 2.0;
    const PROC_UNIVERSE_U32: u32 = 2;
    const PROC_CHANNEL: f32 = 10.0;
    const PROC_CHANNEL_U32: u32 = 10;
    const PROC_SLOT_COUNT: f32 = 3.0;
    const PROC_SLOT_COUNT_U8: u8 = 3;
    const PROC_SAMPLE_RATE: f32 = 4_400.0;
    const PROC_CHANNELS: usize = 2;
    const PROC_FRAMES: usize = 128;
    const PRIMARY_SAMPLE: f32 = 0.25;
    const CH3_FULL: f32 = 1.0;
    const UNIVERSE_SHIFT_BITS: u32 = 16;
    const CHANNEL_MASK: u32 = 0xFFFF;
    const TOLERANCE: f32 = 1e-6;

    #[test]
    fn test_dmx_out_default_construction_and_parameters() {
        let mut node = DmxOutNode::default();
        assert_eq!(node.endpoint_id, 0);
        assert_eq!(node.target_addr, DEFAULT_TARGET_ADDR);
        assert!((node.universe - DEFAULT_UNIVERSE).abs() < f32::EPSILON);
        assert!((node.channel - DEFAULT_CHANNEL).abs() < f32::EPSILON);
        assert!((node.slot_count - DEFAULT_SLOT_COUNT).abs() < f32::EPSILON);
        assert!((node.rate - DEFAULT_RATE_HZ).abs() < f32::EPSILON);
        assert_eq!(node.emitted_packets(), 0);
        assert_eq!(node.subsystem_role(), NodeSubsystemRole::ExternalSignalSink);
        assert_eq!(node.latency_samples(), 0);
        assert_eq!(node.active_voices(), 0);
        assert!(!node.is_bypassed());

        node.set_bypass(true);
        assert!(node.is_bypassed());
        node.set_bypass(false);
        assert!(!node.is_bypassed());

        node.set_parameter("universe", DataValue::Control(TEST_UNIVERSE));
        node.set_parameter("channel", DataValue::Control(TEST_CHANNEL));
        node.set_parameter("slot_count", DataValue::Control(TEST_SLOT_COUNT));
        node.set_parameter("rate", DataValue::Control(TEST_RATE_HZ));
        node.set_parameter("ch2", DataValue::Control(TEST_CH2));
        node.set_parameter("ch3", DataValue::Control(TEST_CH3));
        node.set_parameter("ch4", DataValue::Control(TEST_CH4));
        node.set_string_parameter_impl("target", CUSTOM_TARGET_ADDR);

        assert_eq!(
            node.get_parameter("universe"),
            Some(DataValue::Control(TEST_UNIVERSE))
        );
        assert_eq!(
            node.get_parameter("channel"),
            Some(DataValue::Control(TEST_CHANNEL))
        );
        assert_eq!(
            node.get_parameter("slot_count"),
            Some(DataValue::Control(TEST_SLOT_COUNT))
        );
        assert_eq!(
            node.get_parameter("rate"),
            Some(DataValue::Control(TEST_RATE_HZ))
        );
        assert_eq!(
            node.get_parameter("ch2"),
            Some(DataValue::Control(TEST_CH2))
        );
        assert_eq!(
            node.get_parameter("ch3"),
            Some(DataValue::Control(TEST_CH3))
        );
        assert_eq!(
            node.get_parameter("ch4"),
            Some(DataValue::Control(TEST_CH4))
        );
        assert_eq!(node.target_addr, CUSTOM_TARGET_ADDR);

        let def = node.definition();
        assert_eq!(def.name, DmxOutNode::NODE_NAME);
        assert_ne!(node.parameters().len(), 0);
    }

    #[test]
    fn test_dmx_out_process_buffer_and_reset() {
        let (prod, mut cons) = RingBuffer::<ExternalSignalEvent>::new(RING_CAPACITY);
        let mut node = DmxOutNode::new(TEST_ENDPOINT_ID, Some(prod));
        node.set_parameter("universe", DataValue::Control(PROC_UNIVERSE));
        node.set_parameter("channel", DataValue::Control(PROC_CHANNEL));
        node.set_parameter("slot_count", DataValue::Control(PROC_SLOT_COUNT));
        node.set_parameter("rate", DataValue::Control(DEFAULT_RATE_HZ));
        node.set_parameter("ch2", DataValue::Control(TEST_CH3));
        node.set_parameter("ch3", DataValue::Control(CH3_FULL));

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

        let ev = cons.pop().expect("Expected DMX event in ring buffer");
        assert_eq!(ev.signal_kind, ExternalSignalKind::DmxChannel as u8);
        assert_eq!(ev.endpoint_id, TEST_ENDPOINT_ID);
        assert_eq!(ev.channel, PROC_SLOT_COUNT_U8);
        assert_eq!(ev.param_id >> UNIVERSE_SHIFT_BITS, PROC_UNIVERSE_U32);
        assert_eq!(ev.param_id & CHANNEL_MASK, PROC_CHANNEL_U32);
        assert_eq!(ev.sample_frame, PROC_FRAMES as u64);
        assert!((ev.values[0] - PRIMARY_SAMPLE).abs() < TOLERANCE);
        assert!((ev.values[1] - TEST_CH3).abs() < TOLERANCE);
        assert!((ev.values[2] - CH3_FULL).abs() < TOLERANCE);

        // Unchanged DMX byte values should be deduplicated on the next tick.
        let mut same_inputs = DataBatch::default();
        same_inputs.push(DataValue::Control(PRIMARY_SAMPLE));
        let dedup_out = node.process_buffer(same_inputs, PROC_FRAMES, &mut pool, &context);
        assert_eq!(dedup_out.len(), 1);
        assert_eq!(node.emitted_packets(), 1);
        assert_eq!(cons.pop(), Err(rtrb::PopError::Empty));

        // Reset clears counters and deduplication state so the next tick sends again.
        node.reset();
        assert_eq!(node.emitted_packets(), 0);

        let mut post_reset_inputs = DataBatch::default();
        post_reset_inputs.push(DataValue::Control(PRIMARY_SAMPLE));
        let reset_out = node.process_buffer(post_reset_inputs, PROC_FRAMES, &mut pool, &context);
        assert_eq!(reset_out.len(), 1);
        assert_eq!(node.emitted_packets(), 1);
        let resent = cons
            .pop()
            .expect("Expected DMX event after reset clears deduplication state");
        assert_eq!(resent.endpoint_id, TEST_ENDPOINT_ID);
    }
}
