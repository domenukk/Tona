use alloc::{
    string::{String, ToString},
    vec::Vec,
};

use audio_engine_macros::audio_node;
use rtrb::Producer;
use serde::{Deserialize, Serialize};

use crate::{
    events::{MidiEvent, TimedMidiEvent},
    graph::{AudioBufferPool, DataValue, NoteExpression, ProcessContext, SendProducer},
    io::external_worker::{ExternalSignalEvent, push_midi_sysex_events, try_push_external_signal},
};

const MIDI_STATUS_NOTE_OFF: u8 = 0x80;
const MIDI_STATUS_NOTE_ON: u8 = 0x90;
const MIDI_STATUS_POLY_PRESSURE: u8 = 0xA0;
const MIDI_STATUS_CONTROL_CHANGE: u8 = 0xB0;
const MIDI_STATUS_PROGRAM_CHANGE: u8 = 0xC0;
const MIDI_STATUS_CHANNEL_PRESSURE: u8 = 0xD0;
const MIDI_STATUS_PITCH_BEND: u8 = 0xE0;
const MIDI_STATUS_MTC_QUARTER_FRAME: u8 = 0xF1;
const MIDI_STATUS_SONG_POSITION_POINTER: u8 = 0xF2;
const MIDI_STATUS_SONG_SELECT: u8 = 0xF3;
const MIDI_STATUS_CLOCK: u8 = 0xF8;
const MIDI_STATUS_START: u8 = 0xFA;
const MIDI_STATUS_CONTINUE: u8 = 0xFB;
const MIDI_STATUS_STOP: u8 = 0xFC;

const MIDI_CHANNEL_MASK: u8 = 0x0F;
const MIDI_DATA_MASK: u8 = 0x7F;
const MIDI_DATA_SCALE_F32: f32 = 127.0;
const MIDI_ROUND_HALF_F32: f32 = 0.5;
const MIDI_PITCH_BEND_CENTER_F32: f32 = 8192.0;
const MIDI_PITCH_BEND_MAX_F32: f32 = 16383.0;
const MIDI_CC_MOD_WHEEL: u8 = 1;
const MIDI_CC_VOLUME: u8 = 7;
const MIDI_CC_PAN: u8 = 10;
const MIDI_CC_EXPRESSION: u8 = 11;
const MIDI_CC_TIMBRE: u8 = 74;
const NOTE_EXPR_MAX_VOLUME_F32: f32 = 4.0;
const MPE_DEFAULT_TUNING_RANGE_SEMITONES: f32 = 48.0;
const DEFAULT_MIDI_OUTPUT_PORT_NAME: &str = "default";
const DEFAULT_MIDI_EVENT_CAPACITY: usize = 64;

/// `MidiOutputNode` struct.
#[derive(Debug)]
#[audio_node]
#[node(
    name = "Midi Output",
    doc = "docs/modules/midi_output.md",
    manual_state
)]
#[inputs(midi_in(
    Midi,
    Control,
    Audio,
    required,
    doc = "MIDI input to send to hardware/UI"
))]
pub struct MidiOutputNode {
    /// Accumulated MIDI events when no lock-free `producer` is attached.
    pub events: Vec<TimedMidiEvent>,
    /// Optional lock-free SPSC ring buffer producer to `crate::io::external_worker::ExternalIoWorker`.
    pub producer: Option<SendProducer<ExternalSignalEvent>>,
    /// Registered endpoint index in [`crate::io::external_worker::ExternalEndpointRegistry`].
    pub endpoint_id: u16,
    /// Target MIDI port name.
    pub port_name: String,
    /// Default MIDI channel (`0..=15`) for continuous Control/Audio CC conversion.
    pub midi_channel: u8,
    /// Default MIDI CC number (`0..=127`) for continuous Control/Audio CC conversion.
    pub cc_number: u8,
    /// Last transmitted 7-bit CC value (`0..=127`, or `u8::MAX` before first sample) for hysteresis.
    last_cc_byte: u8,
    /// Cumulative events dropped when the lock-free output ring buffer was full.
    dropped_events: u64,
    /// Whether MIDI output is manually bypassed.
    pub is_bypassed: bool,
}

// SAFETY: `producer` is only mutated via `&mut self` on the audio thread.
unsafe impl Sync for MidiOutputNode {}

impl Default for MidiOutputNode {
    fn default() -> Self {
        Self {
            events: Vec::with_capacity(DEFAULT_MIDI_EVENT_CAPACITY),
            producer: None,
            endpoint_id: 0,
            port_name: String::from(DEFAULT_MIDI_OUTPUT_PORT_NAME),
            midi_channel: 0,
            cc_number: MIDI_CC_TIMBRE,
            last_cc_byte: u8::MAX,
            dropped_events: 0,
            is_bypassed: false,
        }
    }
}

impl MidiOutputNode {
    /// Creates a `MidiOutputNode` bound to `endpoint_id` and an optional lock-free producer.
    #[must_use]
    pub fn new(endpoint_id: u16, producer: Option<Producer<ExternalSignalEvent>>) -> Self {
        Self {
            producer: producer.map(SendProducer),
            endpoint_id,
            ..Self::default()
        }
    }

    /// Attaches or replaces the lock-free `rtrb::Producer<ExternalSignalEvent>`.
    pub fn set_producer(&mut self, producer: Option<Producer<ExternalSignalEvent>>) {
        self.producer = producer.map(SendProducer);
    }

    /// Returns the cumulative count of events dropped due to a full external output ring buffer.
    #[inline]
    #[must_use]
    pub const fn dropped_events(&self) -> u64 {
        self.dropped_events
    }

    /// Enqueues a complete raw MIDI `SysEx` frame (`0xF0 ... 0xF7`) onto the lock-free output ring.
    ///
    /// Returns `false` if bypassed, detached from a producer, or if insufficient ring capacity remains.
    pub fn push_sysex(&mut self, sample_frame: u64, sysex_bytes: &[u8]) -> bool {
        if self.is_bypassed {
            return false;
        }
        let Some(prod) = self.producer.as_mut() else {
            return false;
        };
        let pushed =
            push_midi_sysex_events(&mut prod.0, sample_frame, self.endpoint_id, sysex_bytes);
        if !pushed {
            self.dropped_events = self.dropped_events.saturating_add(1);
        }
        pushed
    }

    #[must_use]
    pub const fn subsystem_role_impl(&self) -> crate::graph::NodeSubsystemRole {
        crate::graph::NodeSubsystemRole::ExternalSignalSink
    }

    #[must_use]
    pub const fn is_bypassed_impl(&self) -> bool {
        self.is_bypassed
    }

    pub const fn set_bypass_impl(&mut self, bypass: bool) {
        self.is_bypassed = bypass;
    }

    pub fn set_string_parameter_impl(&mut self, name: &str, value: &str) {
        if matches!(name, "port" | "device" | "target" | "name") {
            self.port_name = value.to_string();
        }
    }

    pub fn set_parameter_impl(&mut self, name: &str, value: DataValue) {
        if let Some(v) = value.as_control() {
            match name {
                "channel" | "ch" | "midi_channel" => {
                    self.midi_channel = (libm::roundf(v) as i32).clamp(0, 15) as u8;
                }
                "cc_number" | "cc" | "cc_num" | "controller" => {
                    self.cc_number = (libm::roundf(v) as i32).clamp(0, 127) as u8;
                }
                _ => {}
            }
        }
    }

    #[must_use]
    pub fn get_parameter_impl(&self, name: &str) -> Option<DataValue> {
        match name {
            "channel" | "ch" | "midi_channel" => {
                Some(DataValue::Control(f32::from(self.midi_channel)))
            }
            "cc_number" | "cc" | "cc_num" | "controller" => {
                Some(DataValue::Control(f32::from(self.cc_number)))
            }
            _ => None,
        }
    }

    #[inline]
    fn encode_unit_to_midi7(value: f32) -> u8 {
        ((value.clamp(0.0, 1.0) * MIDI_DATA_SCALE_F32 + MIDI_ROUND_HALF_F32) as u8) & MIDI_DATA_MASK
    }

    #[inline]
    fn encode_bipolar_to_pitch_bend14(value: f32) -> (u8, u8) {
        let bend14 = libm::roundf((value.clamp(-1.0, 1.0) + 1.0) * MIDI_PITCH_BEND_CENTER_F32)
            .clamp(0.0, MIDI_PITCH_BEND_MAX_F32) as u16;
        let lsb = (bend14 & u16::from(MIDI_DATA_MASK)) as u8;
        let msb = ((bend14 >> 7) & u16::from(MIDI_DATA_MASK)) as u8;
        (lsb, msb)
    }

    /// Exhaustively encodes every [`MidiEvent`] variant into `(channel, status, data1, data2)`
    /// for transmission over the lock-free external MIDI ring buffer with zero dropped variants.
    #[inline]
    #[must_use]
    pub fn encode_midi_short(ev: &MidiEvent) -> (u8, u8, u8, u8) {
        match *ev {
            MidiEvent::NoteOn {
                channel,
                note,
                velocity,
            } => {
                let ch = channel & MIDI_CHANNEL_MASK;
                (
                    ch,
                    MIDI_STATUS_NOTE_ON | ch,
                    note & MIDI_DATA_MASK,
                    Self::encode_unit_to_midi7(velocity),
                )
            }
            MidiEvent::NoteOff {
                channel,
                note,
                velocity,
            } => {
                let ch = channel & MIDI_CHANNEL_MASK;
                (
                    ch,
                    MIDI_STATUS_NOTE_OFF | ch,
                    note & MIDI_DATA_MASK,
                    Self::encode_unit_to_midi7(velocity),
                )
            }
            MidiEvent::ControlChange {
                channel,
                controller,
                value,
            } => {
                let ch = channel & MIDI_CHANNEL_MASK;
                (
                    ch,
                    MIDI_STATUS_CONTROL_CHANGE | ch,
                    controller & MIDI_DATA_MASK,
                    Self::encode_unit_to_midi7(value),
                )
            }
            MidiEvent::PolyPressure {
                channel,
                note,
                pressure,
            } => {
                let ch = channel & MIDI_CHANNEL_MASK;
                (
                    ch,
                    MIDI_STATUS_POLY_PRESSURE | ch,
                    note & MIDI_DATA_MASK,
                    Self::encode_unit_to_midi7(pressure),
                )
            }
            MidiEvent::ChannelPressure { channel, pressure } => {
                let ch = channel & MIDI_CHANNEL_MASK;
                (
                    ch,
                    MIDI_STATUS_CHANNEL_PRESSURE | ch,
                    Self::encode_unit_to_midi7(pressure),
                    0,
                )
            }
            MidiEvent::PitchBend { channel, value } => {
                let ch = channel & MIDI_CHANNEL_MASK;
                let (lsb, msb) = Self::encode_bipolar_to_pitch_bend14(value);
                (ch, MIDI_STATUS_PITCH_BEND | ch, lsb, msb)
            }
            MidiEvent::ProgramChange { channel, program } => {
                let ch = channel & MIDI_CHANNEL_MASK;
                (
                    ch,
                    MIDI_STATUS_PROGRAM_CHANGE | ch,
                    program & MIDI_DATA_MASK,
                    0,
                )
            }
            MidiEvent::Clock => (0, MIDI_STATUS_CLOCK, 0, 0),
            MidiEvent::Start => (0, MIDI_STATUS_START, 0, 0),
            MidiEvent::Continue => (0, MIDI_STATUS_CONTINUE, 0, 0),
            MidiEvent::Stop => (0, MIDI_STATUS_STOP, 0, 0),
            MidiEvent::MidiTimeCode { msg } => {
                (0, MIDI_STATUS_MTC_QUARTER_FRAME, msg & MIDI_DATA_MASK, 0)
            }
            MidiEvent::SongPositionPointer { value } => (
                0,
                MIDI_STATUS_SONG_POSITION_POINTER,
                (value & u16::from(MIDI_DATA_MASK)) as u8,
                ((value >> 7) & u16::from(MIDI_DATA_MASK)) as u8,
            ),
            MidiEvent::SongSelect { song } => {
                (0, MIDI_STATUS_SONG_SELECT, song & MIDI_DATA_MASK, 0)
            }
            MidiEvent::NoteExpression {
                channel,
                note,
                expression,
            } => {
                let ch = channel & MIDI_CHANNEL_MASK;
                match expression {
                    NoteExpression::Volume(v) => (
                        ch,
                        MIDI_STATUS_CONTROL_CHANGE | ch,
                        MIDI_CC_VOLUME,
                        Self::encode_unit_to_midi7((v as f32) / NOTE_EXPR_MAX_VOLUME_F32),
                    ),
                    NoteExpression::Pan(v) => (
                        ch,
                        MIDI_STATUS_CONTROL_CHANGE | ch,
                        MIDI_CC_PAN,
                        Self::encode_unit_to_midi7(v as f32),
                    ),
                    NoteExpression::Tuning(semitones) => {
                        let (lsb, msb) = Self::encode_bipolar_to_pitch_bend14(
                            (semitones as f32) / MPE_DEFAULT_TUNING_RANGE_SEMITONES,
                        );
                        (ch, MIDI_STATUS_PITCH_BEND | ch, lsb, msb)
                    }
                    NoteExpression::Vibrato(v) => (
                        ch,
                        MIDI_STATUS_CONTROL_CHANGE | ch,
                        MIDI_CC_MOD_WHEEL,
                        Self::encode_unit_to_midi7(v as f32),
                    ),
                    NoteExpression::Expression(v) => (
                        ch,
                        MIDI_STATUS_CONTROL_CHANGE | ch,
                        MIDI_CC_EXPRESSION,
                        Self::encode_unit_to_midi7(v as f32),
                    ),
                    NoteExpression::Brightness(v) => (
                        ch,
                        MIDI_STATUS_CONTROL_CHANGE | ch,
                        MIDI_CC_TIMBRE,
                        Self::encode_unit_to_midi7(v as f32),
                    ),
                    NoteExpression::Pressure(v) => (
                        ch,
                        MIDI_STATUS_POLY_PRESSURE | ch,
                        note & MIDI_DATA_MASK,
                        Self::encode_unit_to_midi7(v as f32),
                    ),
                }
            }
        }
    }

    pub(crate) fn process(
        &mut self,
        inputs: MidiOutputNodeInputs,
        _outputs: &mut MidiOutputNodeOutputsWriter,
        _frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        if self.events.capacity() == 0 {
            self.events = pool.get_midi_buffer().into_inner();
        }
        let base_frame = context.transport.position_samples.max(0) as u64;
        match inputs.midi_in {
            Some(DataValue::Midi(buf)) => {
                if !self.is_bypassed {
                    if let Some(prod) = self.producer.as_mut() {
                        for timed in buf.as_vec() {
                            let (ch, status, d1, d2) = Self::encode_midi_short(&timed.event);
                            let ev = ExternalSignalEvent::midi_short(
                                base_frame.wrapping_add(u64::from(timed.timing)),
                                self.endpoint_id,
                                ch,
                                status,
                                d1,
                                d2,
                            );
                            if !try_push_external_signal(&mut prod.0, ev) {
                                self.dropped_events = self.dropped_events.saturating_add(1);
                            }
                        }
                    } else {
                        self.events.extend_from_slice(buf.as_vec());
                    }
                }
                pool.return_midi_buffer(buf);
            }
            Some(DataValue::Control(v)) => {
                if !self.is_bypassed {
                    self.emit_cc_if_changed(base_frame, v);
                }
            }
            Some(DataValue::Audio(buf)) => {
                if !self.is_bypassed && !buf.is_silent() && !buf.as_raw().is_empty() {
                    let v = (buf.as_raw()[0] * buf.gain).clamp(0.0, 1.0);
                    self.emit_cc_if_changed(base_frame, v);
                }
                buf.recycle(pool);
            }
            Some(other) => {
                other.recycle(pool);
            }
            None => {}
        }
    }

    fn emit_cc_if_changed(&mut self, sample_frame: u64, value: f32) {
        let clamped = value.clamp(0.0, 1.0);
        let cc_byte = Self::encode_unit_to_midi7(clamped);
        if cc_byte != self.last_cc_byte {
            self.last_cc_byte = cc_byte;
            let ch = self.midi_channel & MIDI_CHANNEL_MASK;
            let cc = self.cc_number & MIDI_DATA_MASK;
            if let Some(prod) = self.producer.as_mut() {
                let ev = ExternalSignalEvent::midi_short(
                    sample_frame,
                    self.endpoint_id,
                    ch,
                    MIDI_STATUS_CONTROL_CHANGE | ch,
                    cc,
                    cc_byte,
                );
                if !try_push_external_signal(&mut prod.0, ev) {
                    self.dropped_events = self.dropped_events.saturating_add(1);
                }
            } else {
                self.events.push(TimedMidiEvent {
                    timing: 0,
                    event: MidiEvent::ControlChange {
                        channel: ch,
                        controller: cc,
                        value: clamped,
                    },
                });
            }
        }
    }

    pub fn get_midi_output_impl(&mut self) -> Option<Vec<TimedMidiEvent>> {
        if self.events.is_empty() {
            None
        } else {
            Some(core::mem::take(&mut self.events))
        }
    }

    pub const fn poll_status_impl(&mut self) -> Option<crate::status::StatusUpdate> {
        None
    }

    #[must_use]
    pub const fn active_voices_impl(&self) -> u32 {
        0
    }

    pub fn handle_message_impl(&mut self, _message: crate::graph::GraphMessage) {}
}

/// `MidiOutputState` struct.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct MidiOutputState;

crate::impl_node_state!(MidiOutputState, "MidiOutput", {
    fn parameter_index(&self, _name: &str) -> Option<u32> {
        None
    }
    fn set_parameter(&mut self, _name: &str, _value: crate::graph::DataValue) {}
    fn get_parameter(&self, _name: &str) -> Option<crate::graph::DataValue> {
        None
    }
});

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        events::{MidiEvent, TimedMidiEvent},
        graph::{AudioBufferPool, DataValue, GraphNode, ProcessContext},
    };

    #[test]
    fn test_midi_output_process() {
        let mut node = MidiOutputNode::default();
        let mut pool = AudioBufferPool::new();
        let context = ProcessContext {
            channels: 1,
            ..ProcessContext::default()
        };

        let mut batch = pool.get_data_batch(1);
        let mut midi_buffer = pool.get_midi_buffer();
        let midi_event = TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 60,
                velocity: 1.0,
            },
        };
        midi_buffer.as_vec_mut().push(midi_event);
        batch.push(DataValue::Midi(midi_buffer));

        node.process_buffer(batch, 128, &mut pool, &context);

        assert_eq!(node.events.len(), 1);

        let retrieved = node.get_midi_output_impl().unwrap();
        assert_eq!(retrieved.len(), 1);

        assert!(node.get_midi_output_impl().is_none());
    }

    #[test]
    fn test_midi_output_multiple_events_accumulate() {
        let mut node = MidiOutputNode::default();
        let mut pool = AudioBufferPool::new();
        let context = ProcessContext::default();

        // First batch with 2 events
        let mut batch1 = pool.get_data_batch(1);
        let mut midi1 = pool.get_midi_buffer();
        midi1.as_vec_mut().push(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 60,
                velocity: 1.0,
            },
        });
        midi1.as_vec_mut().push(TimedMidiEvent {
            timing: 10,
            event: MidiEvent::NoteOff {
                channel: 0,
                note: 60,
                velocity: 0.0,
            },
        });
        batch1.push(DataValue::Midi(midi1));
        node.process_buffer(batch1, 128, &mut pool, &context);

        // Second batch with 1 event
        let mut batch2 = pool.get_data_batch(1);
        let mut midi2 = pool.get_midi_buffer();
        midi2.as_vec_mut().push(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 1,
                note: 64,
                velocity: 0.5,
            },
        });
        batch2.push(DataValue::Midi(midi2));
        node.process_buffer(batch2, 128, &mut pool, &context);

        // Should have accumulated 3 events total
        let events = node.get_midi_output_impl().unwrap();
        assert_eq!(events.len(), 3);
    }

    #[test]
    fn test_midi_output_no_input_produces_empty() {
        let mut node = MidiOutputNode::default();
        assert_eq!(node.events.len(), 0);
        assert!(node.get_midi_output_impl().is_none());
    }

    #[test]
    fn test_midi_output_active_voices_zero() {
        let node = MidiOutputNode::default();
        assert_eq!(node.active_voices_impl(), 0);
    }

    #[test]
    fn test_midi_output_state_has_no_parameters() {
        use crate::data_model::NodeState;
        let state = MidiOutputState;
        assert!(state.get_parameter("anything").is_none());
        assert!(state.parameter_index("anything").is_none());
    }

    #[test]
    fn test_realtime_guard_zero_alloc_midi_arp_and_sequencer() {
        use crate::{
            graph::GraphNode,
            modules::{arpeggiator::ArpeggiatorNode, sequencer::SequencerNode},
        };

        let mut midi_out = MidiOutputNode::default();
        let mut arp = ArpeggiatorNode::default();
        let mut seq = SequencerNode::default();
        let mut pool = AudioBufferPool::new();
        pool.ensure_warm(128);
        let context = ProcessContext::default();

        for iter in 0..4u8 {
            // Queue a 16-note polyphonic chord outside the RT block (as command handlers do)
            for chord_idx in 0..16u8 {
                arp.handle_midi_event(TimedMidiEvent {
                    timing: u32::from(chord_idx),
                    event: MidiEvent::NoteOn {
                        channel: 0,
                        note: 48 + iter + chord_idx,
                        velocity: 0.8,
                    },
                });
                seq.handle_midi_event(TimedMidiEvent {
                    timing: u32::from(chord_idx),
                    event: MidiEvent::NoteOn {
                        channel: 0,
                        note: 36 + iter + chord_idx,
                        velocity: 0.9,
                    },
                });
            }

            let arp_inputs = pool.get_data_batch(0);
            let mut seq_inputs = pool.get_data_batch(1);
            let mut seq_in_midi = pool.get_midi_buffer();
            for chord_idx in 0..16u8 {
                seq_in_midi.as_vec_mut().push(TimedMidiEvent {
                    timing: u32::from(chord_idx),
                    event: MidiEvent::NoteOn {
                        channel: 0,
                        note: 60 + iter + chord_idx,
                        velocity: 0.85,
                    },
                });
            }
            seq_inputs.push(DataValue::Midi(seq_in_midi));

            let mut midi_in_batch = pool.get_data_batch(1);
            let mut midi_buf = pool.get_midi_buffer();
            for chord_idx in 0..16u8 {
                midi_buf.as_vec_mut().push(TimedMidiEvent {
                    timing: u32::from(chord_idx),
                    event: MidiEvent::NoteOn {
                        channel: 0,
                        note: 72 + iter + chord_idx,
                        velocity: 0.7,
                    },
                });
            }
            midi_in_batch.push(DataValue::Midi(midi_buf));

            // Execute inside RealTimeGuard: any heap alloc/dealloc will panic
            let (arp_out, seq_out, midi_out_batch) = {
                #[cfg(feature = "std")]
                let _guard = crate::safety::RealTimeGuard::new();
                let a = arp.process_buffer(arp_inputs, 64, &mut pool, &context);
                let s = seq.process_buffer(seq_inputs, 64, &mut pool, &context);
                let m = midi_out.process_buffer(midi_in_batch, 64, &mut pool, &context);
                (a, s, m)
            };

            arp_out.return_to_pool(&mut pool);
            seq_out.return_to_pool(&mut pool);
            midi_out_batch.return_to_pool(&mut pool);

            if let Some(events) = midi_out.get_midi_output_impl() {
                assert_eq!(events.len(), 16);
                pool.return_midi_buffer(crate::buffer_pool::PooledBuffer::new(events));
            }
        }
    }

    #[test]
    fn test_audio_engine_full_graph_zero_alloc_declick_and_throughput() {
        // Host defaults (`oversample = 1.0`) disperse septic-BLEP droop-compensated sawtooth
        // resets through four 2x half-band IIR filters (`~0.554 < 0.60`); `embedded-dsp` runs
        // `LadderFilter` and `Limiter` at `1x` base rate (`oversample = 0.0`), preserving full
        // Nyquist slope (`~0.61 < 0.68`).
        const MAX_VOICE_STEAL_CHORD_DELTA: f32 =
            if cfg!(any(target_os = "none", feature = "embedded-dsp")) {
                0.68
            } else {
                0.60
            };
        use crate::{
            buffer_pool::TEST_MUTEX,
            graph::GraphNode,
            modules::{
                arpeggiator::ArpeggiatorNode, delay::DelayNode, ladder_filter::LadderFilterNode,
                limiter::LimiterNode, poly_synth::PolySynthNode, reverb::ReverbNode,
                sequencer::SequencerNode, synth::SynthNode,
            },
        };

        let _lock = TEST_MUTEX.lock();
        let mut pool = AudioBufferPool::new();
        pool.ensure_warm(128);
        pool.set_expansion_policy(false);

        let mut seq = SequencerNode::default();
        let mut arp = ArpeggiatorNode::default();
        let mut poly = PolySynthNode::new(4);
        let mut synth = SynthNode::new(1);
        let mut filter = LadderFilterNode::default();
        let mut delay = DelayNode::dry();
        let mut reverb = ReverbNode::default();
        let mut limiter = LimiterNode::default();
        let mut midi_out = MidiOutputNode::default();

        let frames = 256usize;
        let mut transport = crate::graph::Transport {
            playing: true,
            bpm: 128.0,
            ..Default::default()
        };

        // Warm up 2 blocks outside the timed loop so internal node delay lines are active
        for warm_idx in 0..2u8 {
            let ctx = ProcessContext {
                sample_rate: 44_100.0,
                channels: 2,
                transport: &transport,
                ..Default::default()
            };
            poly.handle_midi_event(TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOn {
                    channel: 0,
                    note: 60 + warm_idx,
                    velocity: 0.8,
                },
            });
            synth.handle_midi_event(TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOn {
                    channel: 0,
                    note: 48 + warm_idx,
                    velocity: 0.8,
                },
            });
            let s_out = seq.process_buffer(pool.get_data_batch(0), frames, &mut pool, &ctx);
            s_out.return_to_pool(&mut pool);
            let a_out = arp.process_buffer(pool.get_data_batch(0), frames, &mut pool, &ctx);
            a_out.return_to_pool(&mut pool);
            let p_out = poly.process_buffer(pool.get_data_batch(0), frames, &mut pool, &ctx);
            let sy_out = synth.process_buffer(pool.get_data_batch(0), frames, &mut pool, &ctx);
            sy_out.return_to_pool(&mut pool);
            let f_out = filter.process_buffer(p_out, frames, &mut pool, &ctx);
            let d_out = delay.process_buffer(f_out, frames, &mut pool, &ctx);
            let r_out = reverb.process_buffer(d_out, frames, &mut pool, &ctx);
            let l_out = limiter.process_buffer(r_out, frames, &mut pool, &ctx);
            l_out.return_to_pool(&mut pool);
            let m_out = midi_out.process_buffer(pool.get_data_batch(0), frames, &mut pool, &ctx);
            m_out.return_to_pool(&mut pool);
            if let Some(ev) = midi_out.get_midi_output_impl() {
                pool.return_midi_buffer(crate::buffer_pool::PooledBuffer::new(ev));
            }
            transport.position_samples += frames as i64;
        }

        let exhaust_before = pool.exhaustion_count();
        let leak_before = pool.leak_count();
        let in_flight_before = pool.in_flight_count();
        let mut in_flight_after_first_block = in_flight_before;

        let mut prev_sample_l = 0.0f32;
        let mut max_delta = 0.0f32;
        let mut peak_abs = 0.0f32;
        #[cfg(feature = "std")]
        let mut block_durations_us: alloc::vec::Vec<u64> = alloc::vec::Vec::with_capacity(128);

        for block in 0..128usize {
            // Queue a 6-note chord every 8 blocks to exercise in-place voice stealing on 4-voice PolySynth
            if block % 8 == 0 {
                let base_note = 48 + ((block / 8) as u8 % 12);
                for chord_step in [0u8, 3, 7, 10, 14, 17] {
                    let ev = TimedMidiEvent {
                        timing: u32::from(chord_step),
                        event: MidiEvent::NoteOn {
                            channel: 0,
                            note: base_note + chord_step,
                            velocity: 0.75,
                        },
                    };
                    poly.handle_midi_event(ev);
                    arp.handle_midi_event(ev);
                    seq.handle_midi_event(ev);
                }
            }

            let ctx = ProcessContext {
                sample_rate: 44_100.0,
                channels: 2,
                transport: &transport,
                ..Default::default()
            };

            let seq_in = pool.get_data_batch(0);
            let arp_in = pool.get_data_batch(0);
            let poly_in = pool.get_data_batch(0);
            let synth_in = pool.get_data_batch(0);
            let mut midi_in_batch = pool.get_data_batch(1);
            let mut midi_buf = pool.get_midi_buffer();
            midi_buf.as_vec_mut().push(TimedMidiEvent {
                timing: 0,
                event: MidiEvent::ControlChange {
                    channel: 0,
                    controller: 74,
                    value: (block as f32 / 128.0).clamp(0.0, 1.0),
                },
            });
            midi_in_batch.push(DataValue::Midi(midi_buf));

            #[cfg(feature = "std")]
            let t0 = crate::instant_now();

            // Execute entire multi-node DSP block inside RealTimeGuard (0 heap allocs/deallocs allowed)
            let (s_out, a_out, sy_out, l_out, m_out) = {
                #[cfg(feature = "std")]
                let _guard = crate::safety::RealTimeGuard::new();

                let s_out = seq.process_buffer(seq_in, frames, &mut pool, &ctx);
                let a_out = arp.process_buffer(arp_in, frames, &mut pool, &ctx);
                let p_out = poly.process_buffer(poly_in, frames, &mut pool, &ctx);
                let sy_out = synth.process_buffer(synth_in, frames, &mut pool, &ctx);
                let f_out = filter.process_buffer(p_out, frames, &mut pool, &ctx);
                let d_out = delay.process_buffer(f_out, frames, &mut pool, &ctx);
                let r_out = reverb.process_buffer(d_out, frames, &mut pool, &ctx);
                let l_out = limiter.process_buffer(r_out, frames, &mut pool, &ctx);
                let m_out = midi_out.process_buffer(midi_in_batch, frames, &mut pool, &ctx);
                (s_out, a_out, sy_out, l_out, m_out)
            };

            #[cfg(feature = "std")]
            {
                let elapsed_us = crate::instant_elapsed_us(t0);
                block_durations_us.push(elapsed_us);
            }

            if let Some(DataValue::Audio(audio)) = l_out.first() {
                let raw = audio.as_raw();
                for frame in raw.as_chunks::<2>().0 {
                    let l = frame[0];
                    let r = frame[1];
                    assert!(l.is_finite() && r.is_finite(), "Non-finite sample detected");
                    let abs_l = l.abs();
                    if abs_l > peak_abs {
                        peak_abs = abs_l;
                    }
                    if block > 0 {
                        let delta = (l - prev_sample_l).abs();
                        if delta > max_delta {
                            max_delta = delta;
                        }
                    }
                    prev_sample_l = l;
                }
            }

            s_out.return_to_pool(&mut pool);
            a_out.return_to_pool(&mut pool);
            sy_out.return_to_pool(&mut pool);
            l_out.return_to_pool(&mut pool);
            m_out.return_to_pool(&mut pool);

            if let Some(events) = midi_out.get_midi_output_impl() {
                pool.return_midi_buffer(crate::buffer_pool::PooledBuffer::new(events));
            }
            if block == 0 {
                in_flight_after_first_block = pool.in_flight_count();
            }

            transport.position_samples += frames as i64;
            transport.position =
                transport.position_samples as f64 / (44_100.0 * 60.0 / f64::from(transport.bpm));
        }

        let exhaust_after = pool.exhaustion_count();
        let leak_after = pool.leak_count();
        let in_flight_after = pool.in_flight_count();
        assert_eq!(
            exhaust_after, exhaust_before,
            "Zero pool exhaustions allowed during steady-state RT processing"
        );
        assert_eq!(
            leak_after, leak_before,
            "Zero buffer pool leaks allowed during steady-state RT processing"
        );
        assert!(
            in_flight_after <= in_flight_before && in_flight_after == in_flight_after_first_block,
            "All checked-out buffers must be returned to the pool during steady-state RT processing (before={in_flight_before}, block0={in_flight_after_first_block}, after={in_flight_after})"
        );
        assert!(
            peak_abs > 0.01 && peak_abs <= 1.05,
            "Expected clean bounded audio output, got peak_abs={peak_abs}"
        );
        assert!(
            max_delta < MAX_VOICE_STEAL_CHORD_DELTA,
            "Click/discontinuity detected during voice stealing: max_delta={max_delta}"
        );

        #[cfg(feature = "std")]
        if !block_durations_us.is_empty() {
            block_durations_us.sort_unstable();
            let avg_us: u64 =
                block_durations_us.iter().copied().sum::<u64>() / block_durations_us.len() as u64;
            let p99_us = block_durations_us[(block_durations_us.len() * 99) / 100];
            // 256 frames @ 44.1 kHz = 5,805 us real-time budget
            assert!(
                avg_us < 2_500,
                "Average 256-frame block time ({avg_us} us) should be well below the 5,805 us RT budget (p99={p99_us} us)"
            );
        }
    }

    #[test]
    fn test_all_groovebox_generators_zero_alloc_under_realtime_guard() {
        #[cfg(feature = "all_modules")]
        use crate::modules::dj_remix_deck::DjRemixDeckNode;
        #[cfg(feature = "fundsp-drums")]
        use crate::modules::drum_machine::DrumMachineNode;
        use crate::{
            graph::{GraphMessage, GraphNode},
            modules::{
                additive::AdditiveNode, chordifier::ChordifierNode, howler::HowlerNode,
                mixer::MixerNode, resonator::ResonatorNode, waveguide::WaveguideNode,
                wavetable::WavetableNode,
            },
        };

        let _lock = crate::buffer_pool::TEST_MUTEX.lock();
        let mut pool = AudioBufferPool::new();
        pool.ensure_warm(128);
        pool.set_expansion_policy(false);

        let mut wavetable = WavetableNode::default();
        let mut resonator = ResonatorNode::default();
        let mut waveguide = WaveguideNode::default();
        let mut howler = HowlerNode::default();
        let mut additive = AdditiveNode::default();
        #[cfg(feature = "fundsp-drums")]
        let mut drums = DrumMachineNode::default();
        #[cfg(feature = "all_modules")]
        let mut dj_deck = DjRemixDeckNode::default();
        let mut chordifier = ChordifierNode::default();
        let mut mixer = MixerNode::default();

        let frames = 128usize;
        let transport = crate::graph::Transport {
            playing: true,
            bpm: 120.0,
            ..Default::default()
        };
        let ctx = ProcessContext {
            sample_rate: 44_100.0,
            channels: 2,
            transport: &transport,
            ..Default::default()
        };

        for block in 0..8u8 {
            let note = 48 + (block % 12);
            let ev_on = TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOn {
                    channel: 0,
                    note,
                    velocity: 0.85,
                },
            };
            let ev_off = TimedMidiEvent {
                timing: 64,
                event: MidiEvent::NoteOff {
                    channel: 0,
                    note,
                    velocity: 0.0,
                },
            };

            let wt_in = pool.get_data_batch(0);
            let res_in = pool.get_data_batch(0);
            let wg_in = pool.get_data_batch(0);
            let hwl_in = pool.get_data_batch(0);
            let mut add_midi = pool.get_midi_buffer().into_inner();
            add_midi.push(ev_on);
            add_midi.push(ev_off);
            #[cfg(feature = "fundsp-drums")]
            let drum_midi = {
                let mut m = pool.get_midi_buffer().into_inner();
                m.push(TimedMidiEvent {
                    timing: 0,
                    event: MidiEvent::NoteOn {
                        channel: 0,
                        note: 36 + (block % 4),
                        velocity: 0.9,
                    },
                });
                m
            };
            #[cfg(feature = "all_modules")]
            let dj_midi = {
                let mut m = pool.get_midi_buffer().into_inner();
                m.push(ev_on);
                m
            };

            let mut chord_in = pool.get_data_batch(2);
            let mut chord_midi = pool.get_midi_buffer();
            chord_midi.as_vec_mut().push(ev_on);
            chord_midi.as_vec_mut().push(ev_off);
            chord_in.push(DataValue::Midi(chord_midi));
            chord_in.push(DataValue::Control(1.0));

            let add_in = pool.get_data_batch(0);
            #[cfg(feature = "fundsp-drums")]
            let drum_in = pool.get_data_batch(0);
            #[cfg(feature = "all_modules")]
            let dj_in = pool.get_data_batch(0);

            #[cfg(feature = "fundsp-drums")]
            let drum_out;
            #[cfg(feature = "all_modules")]
            let dj_out;
            let (res_out, wg_out, hwl_out, add_out, chord_out, mix_out) = {
                #[cfg(feature = "std")]
                let _guard = crate::safety::RealTimeGuard::new();

                wavetable.handle_midi_event(ev_on);
                wavetable.handle_midi_event(ev_off);
                resonator.handle_midi_event(ev_on);
                waveguide.handle_midi_event(ev_on);
                howler.handle_midi_event(ev_on);
                additive.handle_message(GraphMessage::MidiEvent(add_midi));
                #[cfg(feature = "fundsp-drums")]
                drums.handle_message(GraphMessage::MidiEvent(drum_midi));
                #[cfg(feature = "all_modules")]
                dj_deck.handle_message(GraphMessage::MidiEvent(dj_midi));

                let wt_out = wavetable.process_buffer(wt_in, frames, &mut pool, &ctx);
                let res_out = resonator.process_buffer(res_in, frames, &mut pool, &ctx);
                let wg_out = waveguide.process_buffer(wg_in, frames, &mut pool, &ctx);
                let hwl_out = howler.process_buffer(hwl_in, frames, &mut pool, &ctx);
                let add_out = additive.process_buffer(add_in, frames, &mut pool, &ctx);
                #[cfg(feature = "fundsp-drums")]
                {
                    drum_out = drums.process_buffer(drum_in, frames, &mut pool, &ctx);
                }
                #[cfg(feature = "all_modules")]
                {
                    dj_out = dj_deck.process_buffer(dj_in, frames, &mut pool, &ctx);
                }
                let chord_out = chordifier.process_buffer(chord_in, frames, &mut pool, &ctx);
                let mix_out = mixer.process_buffer(wt_out, frames, &mut pool, &ctx);

                (res_out, wg_out, hwl_out, add_out, chord_out, mix_out)
            };

            res_out.return_to_pool(&mut pool);
            wg_out.return_to_pool(&mut pool);
            hwl_out.return_to_pool(&mut pool);
            add_out.return_to_pool(&mut pool);
            #[cfg(feature = "fundsp-drums")]
            drum_out.return_to_pool(&mut pool);
            #[cfg(feature = "all_modules")]
            dj_out.return_to_pool(&mut pool);
            chord_out.return_to_pool(&mut pool);
            mix_out.return_to_pool(&mut pool);
        }
    }
}
