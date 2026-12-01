//! Integration tests for Wave 5 Track 5B:
//! - `no_std` allocation-free MPE v1.1 RPN state machine, Appendix B stealing & `MpeVoiceRouter`
//! - Lock-free `HardwareMidiIngress` timestamp-to-sample conversion & full message preservation
//! - End-to-end `MidiOutputNode` -> `rtrb` -> `ExternalIoWorker` -> `MidiOutputSink` (`Loopback` + Unix raw fd)
//! - `AudioThreadState` external `MidiClockSync` (`0xF8` 24 PPQN BPM lock + `Start`/`Continue`/`Stop`)
//! - `AudioThreadState` unified soft-takeover `MidiLearnState` (`PickupCross` & `ValueScaling`)

use rtrb::RingBuffer;
use tonband::{
    AudioBufferPool, AudioCommand, AudioThreadState, DataBatch, DataValue, GraphNode, MidiEvent,
    MidiOutputNode, NodeId, ProcessContext, TimedMidiEvent,
    commands::MidiParameterMapping,
    data_model::arranger::{ParameterId, StandardParameter},
    events::{
        CC, DEFAULT_MANAGER_PITCH_BEND_SEMITONES, DEFAULT_MEMBER_PITCH_BEND_SEMITONES,
        MIDI_CC_DATA_ENTRY_LSB, MIDI_CC_DATA_ENTRY_MSB, MIDI_CC_RPN_LSB, MIDI_CC_RPN_MSB,
        MidiBinding, MidiMessage, MpeAllocationResult, MpeStateChange, MpeVoiceRouter,
        MpeZoneConfig, MpeZoneKind, MpeZoneState,
    },
    graph::{NodeDefinition, Transport},
    hw::midi::{
        HardwareMidiIngress, LoopbackMidiSink, TimestampedRawMidi, midi_message_byte_len,
        timestamp_us_to_block_frame_offset,
    },
    io::external_worker::{
        ExternalEndpointConfig, ExternalEndpointRegistry, ExternalIoWorker, ExternalSignalEvent,
    },
    midi_learn::{MidiMapping, MidiTakeoverMode},
    queues::CommandReceiver,
};

const TEST_SAMPLE_RATE: f64 = 48_000.0;
const TEST_BLOCK_FRAMES: usize = 128;
const TEST_CHANNELS: usize = 2;
const TARGET_SLAVE_BPM: f64 = 132.0;
const MIDI_CLOCKS_PER_QUARTER_NOTE: f64 = 24.0;
const SECONDS_PER_MINUTE: f64 = 60.0;
const MICROSECONDS_PER_SECOND: f64 = 1_000_000.0;

struct EmptyCommandReceiver;

impl CommandReceiver for EmptyCommandReceiver {
    fn try_receive(&self) -> Option<AudioCommand> {
        None
    }
}

#[derive(Debug)]
struct ParamTrackingNode {
    cutoff: f32,
    gain: f32,
}

impl ParamTrackingNode {
    const fn new(cutoff: f32, gain: f32) -> Self {
        Self { cutoff, gain }
    }
}

impl GraphNode for ParamTrackingNode {
    tonband::impl_graph_node_as_any!();

    fn definition(&self) -> NodeDefinition {
        NodeDefinition {
            name: String::from("ParamTrackingNode"),
            inputs: Vec::new(),
            outputs: Vec::new(),
        }
    }

    fn set_parameter(&mut self, name: &str, value: DataValue) {
        if let DataValue::Control(v) = value {
            match name {
                "cutoff" => self.cutoff = v,
                "gain" => self.gain = v,
                _ => {}
            }
        }
    }

    fn get_parameter(&self, name: &str) -> Option<DataValue> {
        match name {
            "cutoff" => Some(DataValue::Control(self.cutoff)),
            "gain" => Some(DataValue::Control(self.gain)),
            _ => None,
        }
    }

    fn process_buffer(
        &mut self,
        inputs: DataBatch,
        _frames: usize,
        _pool: &mut AudioBufferPool,
        _context: &ProcessContext,
    ) -> DataBatch {
        inputs
    }
}

const fn cc_bytes(channel: u8, controller: u8, value: u8) -> [u8; 3] {
    [0xB0 | (channel & 0x0F), controller & 0x7F, value & 0x7F]
}

#[test]
fn test_mpe_v11_rpn_zone_stealing_bend_range_and_router() {
    let mut state = MpeZoneState::new();

    // Configure Lower Zone on ch 0 with 7 member channels (1..=7)
    assert_eq!(state.feed_raw(&cc_bytes(0, MIDI_CC_RPN_MSB, 0)), None);
    assert_eq!(state.feed_raw(&cc_bytes(0, MIDI_CC_RPN_LSB, 6)), None);
    assert_eq!(
        state.feed_raw(&cc_bytes(0, MIDI_CC_DATA_ENTRY_MSB, 7)),
        Some(MpeStateChange::ZoneConfigured {
            zone: MpeZoneKind::Lower,
            member_count: 7,
        })
    );
    let lower_initial = state.lower().expect("lower zone configured");
    assert_eq!(lower_initial.manager_channel, 0);
    assert_eq!(lower_initial.member_count, 7);
    assert_eq!(lower_initial.member_channel_range(), 1..=7);
    assert_eq!(
        lower_initial.manager_pitch_bend_range,
        DEFAULT_MANAGER_PITCH_BEND_SEMITONES
    );
    assert_eq!(
        lower_initial.member_pitch_bend_range,
        DEFAULT_MEMBER_PITCH_BEND_SEMITONES
    );

    // Configure Upper Zone on ch 15 with 10 member channels (5..=14)
    // Appendix B channel stealing must shrink Lower Zone to 1..=4 (member_count == 4)!
    assert_eq!(state.feed_raw(&cc_bytes(15, MIDI_CC_RPN_MSB, 0)), None);
    assert_eq!(state.feed_raw(&cc_bytes(15, MIDI_CC_RPN_LSB, 6)), None);
    assert_eq!(
        state.feed_raw(&cc_bytes(15, MIDI_CC_DATA_ENTRY_MSB, 10)),
        Some(MpeStateChange::ZoneConfigured {
            zone: MpeZoneKind::Upper,
            member_count: 10,
        })
    );
    let lower_shrunk = state.lower().expect("lower zone shrunk, not deleted");
    let upper = state.upper().expect("upper zone configured");
    assert_eq!(lower_shrunk.member_count, 4);
    assert_eq!(lower_shrunk.member_channel_range(), 1..=4);
    assert_eq!(upper.manager_channel, 15);
    assert_eq!(upper.member_count, 10);
    assert_eq!(upper.member_channel_range(), 5..=14);
    assert_eq!(
        state.zone_for_channel(4).map(MpeZoneConfig::kind),
        Some(MpeZoneKind::Lower)
    );
    assert_eq!(
        state.zone_for_channel(5).map(MpeZoneConfig::kind),
        Some(MpeZoneKind::Upper)
    );

    // RPN #0 sets independent Manager vs Member pitch bend ranges (including cents via CC#38)
    assert_eq!(state.feed_raw(&cc_bytes(0, MIDI_CC_RPN_MSB, 0)), None);
    assert_eq!(state.feed_raw(&cc_bytes(0, MIDI_CC_RPN_LSB, 0)), None);
    assert_eq!(
        state.feed_raw(&cc_bytes(0, MIDI_CC_DATA_ENTRY_MSB, 5)),
        Some(MpeStateChange::PitchBendRangeUpdated {
            zone: MpeZoneKind::Lower,
            channel: 0,
            semitones: 5.0,
        })
    );
    assert_eq!(
        state.feed_raw(&cc_bytes(0, MIDI_CC_DATA_ENTRY_LSB, 25)),
        Some(MpeStateChange::PitchBendRangeUpdated {
            zone: MpeZoneKind::Lower,
            channel: 0,
            semitones: 5.25,
        })
    );

    assert_eq!(state.feed_raw(&cc_bytes(2, MIDI_CC_RPN_MSB, 0)), None);
    assert_eq!(state.feed_raw(&cc_bytes(2, MIDI_CC_RPN_LSB, 0)), None);
    assert_eq!(
        state.feed_raw(&cc_bytes(2, MIDI_CC_DATA_ENTRY_MSB, 24)),
        Some(MpeStateChange::PitchBendRangeUpdated {
            zone: MpeZoneKind::Lower,
            channel: 2,
            semitones: 24.0,
        })
    );

    assert!((state.pitch_bend_semitones_for_channel(0) - 5.25).abs() < 1e-5);
    assert!((state.pitch_bend_semitones_for_channel(1) - 24.0).abs() < 1e-5);
    assert!((state.pitch_bend_semitones_for_channel(4) - 24.0).abs() < 1e-5);
    assert!((state.pitch_bend_semitones_for_channel(5) - 48.0).abs() < 1e-5);
    assert!((state.pitch_bend_semitones_for_channel(15) - 2.0).abs() < 1e-5);

    // MpeVoiceRouter: pre-NoteOn reset triplet, oldest-voice stealing, and 0x90 vel=0 release
    let router_zone = MpeZoneConfig::new(MpeZoneKind::Lower, 3).expect("valid 3-member zone");
    let mut router = MpeVoiceRouter::new(router_zone);

    let first = router.route_raw(&[0x90, 60, 110]).expect("route note 60");
    let MpeAllocationResult::NoteOn {
        channel: ch1,
        reset_triplet: triplet1,
        stolen_note: None,
        ..
    } = first
    else {
        panic!("expected non-stolen NoteOn, got {first:?}");
    };
    assert_eq!(ch1, 1);
    assert_eq!(
        triplet1.raw_messages(),
        ([0xE1, 0x00, 0x40], [0xD1, 0x00], [0xB1, 74, 0x00])
    );
    let mut expanded = [MidiEvent::INIT; 4];
    let emitted_count = first.emit_into(&mut expanded);
    assert_eq!(emitted_count, 4);
    assert_eq!(
        expanded[0],
        MidiEvent::PitchBend {
            channel: 1,
            value: 0.0
        }
    );
    assert_eq!(
        expanded[1],
        MidiEvent::ChannelPressure {
            channel: 1,
            pressure: 0.0,
        }
    );
    assert_eq!(
        expanded[2],
        MidiEvent::ControlChange {
            channel: 1,
            controller: 74,
            value: 0.0,
        }
    );
    assert!(matches!(
        expanded[3],
        MidiEvent::NoteOn {
            channel: 1,
            note: 60,
            ..
        }
    ));

    let second = router.route_raw(&[0x90, 64, 100]).expect("route note 64");
    let third = router.route_raw(&[0x90, 67, 100]).expect("route note 67");
    assert!(matches!(
        second,
        MpeAllocationResult::NoteOn {
            channel: 2,
            stolen_note: None,
            ..
        }
    ));
    assert!(matches!(
        third,
        MpeAllocationResult::NoteOn {
            channel: 3,
            stolen_note: None,
            ..
        }
    ));

    // Exhaustion: 4th note steals oldest voice (pitch 60 on ch 1)
    let fourth = router.route_raw(&[0x90, 72, 100]).expect("route note 72");
    assert!(matches!(
        fourth,
        MpeAllocationResult::NoteOn {
            channel: 1,
            stolen_note: Some(60),
            ..
        }
    ));
    assert_eq!(router.total_active_voices(), 3);

    // 0x90 with velocity == 0 MUST release channel load without leaking!
    for (pitch, expected_ch) in [(72_u8, 1_u8), (64_u8, 2_u8), (67_u8, 3_u8)] {
        let released = router
            .route_raw(&[0x90, pitch, 0])
            .expect("vel-0 NoteOff must route");
        assert!(
            matches!(
                released,
                MpeAllocationResult::NoteOff {
                    channel,
                    was_tracked: true,
                    ..
                } if channel == expected_ch
            ),
            "expected tracked release on channel {expected_ch} for pitch {pitch}, got {released:?}"
        );
        assert_eq!(router.channel_load(expected_ch), 0);
    }
    assert_eq!(router.total_active_voices(), 0);
}

#[test]
fn test_hardware_midi_ingress_timestamp_offsets_and_full_message_preservation() {
    let block_start_us: u64 = 10_000_000;
    let block_frames: usize = 256;
    let (mut producer, mut ingress) = HardwareMidiIngress::new(128);

    // Push messages at exact 500 us increments (= 24 frames @ 48 kHz)
    assert_eq!(
        producer.push(TimestampedRawMidi {
            timestamp_us: block_start_us,
            len: 1,
            bytes: [0xF8, 0, 0],
        }),
        Ok(())
    );
    assert_eq!(
        producer.push(TimestampedRawMidi {
            timestamp_us: block_start_us + 500,
            len: 1,
            bytes: [0xFA, 0, 0],
        }),
        Ok(())
    );
    assert_eq!(
        producer.push(TimestampedRawMidi {
            timestamp_us: block_start_us + 1_000,
            len: 2,
            bytes: [0xC2, 42, 0],
        }),
        Ok(())
    );
    assert_eq!(
        producer.push(TimestampedRawMidi {
            timestamp_us: block_start_us + 1_500,
            len: 2,
            bytes: [0xD3, 100, 0],
        }),
        Ok(())
    );
    assert_eq!(
        producer.push(TimestampedRawMidi {
            timestamp_us: block_start_us + 2_000,
            len: 3,
            bytes: [0xA4, 64, 88],
        }),
        Ok(())
    );
    assert_eq!(
        producer.push(TimestampedRawMidi {
            timestamp_us: block_start_us + 2_500,
            len: 2,
            bytes: [0xF1, 0x24, 0],
        }),
        Ok(())
    );
    assert_eq!(
        producer.push(TimestampedRawMidi {
            timestamp_us: block_start_us + 3_000,
            len: 3,
            bytes: [0xF2, 0x05, 0x02],
        }),
        Ok(())
    );
    assert_eq!(
        producer.push_bytes(
            block_start_us + 3_500,
            &[0xF0, 0x7D, 0x11, 0x22, 0x33, 0xF7]
        ),
        Ok(2)
    );
    assert_eq!(
        producer.push(TimestampedRawMidi {
            timestamp_us: block_start_us + 4_000,
            len: 1,
            bytes: [0xFC, 0, 0],
        }),
        Ok(())
    );

    let mut messages = Vec::new();
    let drained = ingress.drain_messages(
        block_start_us,
        TEST_SAMPLE_RATE,
        block_frames,
        &mut messages,
    );
    assert_eq!(drained, 9);
    assert_eq!(messages.len(), 9);

    let expected_offsets: [u32; 9] = [0, 24, 48, 72, 96, 120, 144, 168, 192];
    for (idx, expected) in expected_offsets.iter().enumerate() {
        assert_eq!(
            messages[idx].timing, *expected,
            "message {idx} timing mismatch"
        );
        assert_eq!(
            timestamp_us_to_block_frame_offset(
                messages[idx].timestamp_us,
                block_start_us,
                TEST_SAMPLE_RATE,
                block_frames
            ) as u32,
            *expected
        );
    }

    assert_eq!(messages[0].message, MidiMessage::Clock);
    assert_eq!(messages[1].message, MidiMessage::Start);
    assert_eq!(
        messages[2].message,
        MidiMessage::ProgramChange {
            channel: 2,
            program: 42,
        }
    );
    assert_eq!(
        messages[3].message,
        MidiMessage::ChannelPressure {
            channel: 3,
            pressure: 100,
        }
    );
    assert_eq!(
        messages[4].message,
        MidiMessage::PolyPressure {
            channel: 4,
            note: 64,
            pressure: 88,
        }
    );
    assert_eq!(messages[5].message, MidiMessage::MidiTimeCode(0x24));
    assert_eq!(
        messages[6].message,
        MidiMessage::SongPositionPointer((0x02 << 7) | 0x05)
    );
    match &messages[7].message {
        MidiMessage::SysEx(payload) => {
            assert_eq!(payload.as_slice(), &[0x7D, 0x11, 0x22, 0x33]);
        }
        other => panic!("expected SysEx message at index 7, got {other:?}"),
    }
    assert_eq!(messages[8].message, MidiMessage::Stop);
}

#[test]
fn test_midi_output_node_to_external_io_worker_loopback_exact_wire_lengths() {
    let mut registry = ExternalEndpointRegistry::new();
    let midi_ep = registry.register(ExternalEndpointConfig::MidiPort {
        port_name: String::from("virtual-hw-midi-out"),
    });
    let (prod, cons) = RingBuffer::<ExternalSignalEvent>::new(256);

    let mut midi_node = MidiOutputNode::new(midi_ep, Some(prod));
    let (loopback_sink, capture) = LoopbackMidiSink::with_capture("virtual-hw-midi-out");
    let mut worker =
        ExternalIoWorker::new(cons, registry).with_midi_output_sink(Box::new(loopback_sink));
    assert_eq!(worker.midi_output_port_name(), Some("virtual-hw-midi-out"));

    let mut pool = AudioBufferPool::new();
    pool.ensure_warm(TEST_BLOCK_FRAMES);
    let transport = Transport::default();
    let ctx = ProcessContext {
        sample_rate: TEST_SAMPLE_RATE,
        channels: TEST_CHANNELS,
        transport: &transport,
        ..ProcessContext::default()
    };

    let events_to_send = [
        MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 1.0,
        },
        MidiEvent::NoteOff {
            channel: 0,
            note: 60,
            velocity: 0.0,
        },
        MidiEvent::ControlChange {
            channel: 1,
            controller: 74,
            value: 0.5,
        },
        MidiEvent::PitchBend {
            channel: 2,
            value: 0.0,
        },
        MidiEvent::ProgramChange {
            channel: 3,
            program: 19,
        },
        MidiEvent::ChannelPressure {
            channel: 4,
            pressure: 1.0,
        },
        MidiEvent::PolyPressure {
            channel: 5,
            note: 62,
            pressure: 0.5,
        },
        MidiEvent::Clock,
        MidiEvent::Start,
        MidiEvent::Continue,
        MidiEvent::Stop,
        MidiEvent::MidiTimeCode { msg: 0x3A },
        MidiEvent::SongPositionPointer { value: 0x0184 },
        MidiEvent::SongSelect { song: 9 },
    ];

    let mut batch = pool.get_data_batch(1);
    let mut midi_buf = pool.get_midi_buffer();
    for (idx, event) in events_to_send.iter().enumerate() {
        midi_buf.as_vec_mut().push(TimedMidiEvent {
            timing: idx as u32,
            event: *event,
        });
    }
    batch.push(DataValue::Midi(midi_buf));

    midi_node
        .process_buffer(batch, TEST_BLOCK_FRAMES, &mut pool, &ctx)
        .return_to_pool(&mut pool);
    assert_eq!(midi_node.dropped_events(), 0);

    // Also transmit a multi-chunk SysEx frame over the same 32-byte ring buffer!
    let sysex_frame = [0xF0_u8, 0x7E, 0x7F, 0x06, 0x01, 0xF7];
    assert!(midi_node.push_sysex(128, &sysex_frame));

    let drained = worker.drain_pending();
    assert!(drained >= events_to_send.len() + 2);

    let captured = capture.drain_messages();
    let expected: Vec<Vec<u8>> = vec![
        vec![0x90, 60, 127],                      // 3 bytes: NoteOn
        vec![0x80, 60, 0],                        // 3 bytes: NoteOff
        vec![0xB1, 74, 64],                       // 3 bytes: CC
        vec![0xE2, 0x00, 0x40],                   // 3 bytes: PitchBend center
        vec![0xC3, 19],                           // 2 bytes: ProgramChange
        vec![0xD4, 127],                          // 2 bytes: ChannelPressure
        vec![0xA5, 62, 64],                       // 3 bytes: PolyPressure
        vec![0xF8],                               // 1 byte: Clock
        vec![0xFA],                               // 1 byte: Start
        vec![0xFB],                               // 1 byte: Continue
        vec![0xFC],                               // 1 byte: Stop
        vec![0xF1, 0x3A],                         // 2 bytes: MTC Quarter Frame
        vec![0xF2, 0x04, 0x03],                   // 3 bytes: SongPositionPointer
        vec![0xF3, 9],                            // 2 bytes: SongSelect
        vec![0xF0, 0x7E, 0x7F, 0x06, 0x01, 0xF7], // 6 bytes: SysEx
    ];

    assert_eq!(captured, expected);
    for msg in &captured[..events_to_send.len()] {
        assert_eq!(msg.len(), midi_message_byte_len(msg[0]));
    }
    assert_eq!(worker.stats().midi_events_sent, expected.len() as u64);
}

#[cfg(unix)]
#[test]
fn test_external_io_worker_raw_unix_midi_sink_pipe() {
    use std::{io::Read, os::fd::FromRawFd};

    use tonband::hw::midi::RawUnixMidiOutputSink;

    let mut fds = [0_i32; 2];
    // SAFETY: `fds` is a valid 2-element stack buffer for `libc::pipe`.
    let rc = unsafe { libc::pipe(fds.as_mut_ptr()) };
    assert_eq!(rc, 0);
    // SAFETY: `fds[0]` and `fds[1]` are freshly created descriptors owned solely by this test.
    let (mut reader, writer) = unsafe {
        (
            std::fs::File::from_raw_fd(fds[0]),
            std::fs::File::from_raw_fd(fds[1]),
        )
    };

    let mut registry = ExternalEndpointRegistry::new();
    let midi_ep = registry.register(ExternalEndpointConfig::MidiPort {
        port_name: String::from("/dev/snd/midiC0D0"),
    });
    let (mut prod, cons) = RingBuffer::<ExternalSignalEvent>::new(32);
    let unix_sink = RawUnixMidiOutputSink::from_file("/dev/snd/midiC0D0", writer);
    let mut worker =
        ExternalIoWorker::new(cons, registry).with_midi_output_sink(Box::new(unix_sink));

    assert!(
        prod.push(ExternalSignalEvent::midi_short(0, midi_ep, 0, 0xFA, 0, 0))
            .is_ok()
    );
    assert!(
        prod.push(ExternalSignalEvent::midi_short(10, midi_ep, 0, 0xF8, 0, 0))
            .is_ok()
    );
    assert!(
        prod.push(ExternalSignalEvent::midi_short(20, midi_ep, 0, 0xD0, 77, 0))
            .is_ok()
    );
    assert!(
        prod.push(ExternalSignalEvent::midi_short(
            30, midi_ep, 0, 0x90, 64, 112
        ))
        .is_ok()
    );
    assert_eq!(worker.drain_pending(), 4);
    assert_eq!(worker.stats().midi_events_sent, 4);
    drop(worker);

    let mut wire = Vec::new();
    let read_len = reader.read_to_end(&mut wire).expect("read Unix MIDI pipe");
    assert_eq!(read_len, 7);
    assert_eq!(wire, vec![0xFA, 0xF8, 0xD0, 77, 0x90, 64, 112]);
}

#[test]
fn test_audio_thread_state_external_midi_clock_slave_bpm_lock_and_transport() {
    let mut state = AudioThreadState::new(TEST_CHANNELS, TEST_SAMPLE_RATE);
    state.realtime_safety_checks = false;
    state.transport.bpm = 120.0;
    state.transport.playing = false;

    let cmd_rx = EmptyCommandReceiver;
    let mut out_buf = vec![0.0_f32; TEST_BLOCK_FRAMES * TEST_CHANNELS];
    let target_node = NodeId::new();

    // When slave sync is disabled, Start/Clock must NOT mutate transport.playing or transport.bpm
    state.inject_midi_event_in_place(
        target_node,
        TimedMidiEvent {
            timing: 0,
            event: MidiEvent::Start,
        },
    );
    state.process(&mut out_buf, None, &cmd_rx);
    assert!(!state.transport.playing);
    assert!((state.transport.bpm - 120.0).abs() < 1e-4);

    // Enable external MIDI clock slave sync
    state.set_midi_clock_slave_enabled(true);
    assert!(state.midi_clock_slave_enabled);

    // Start -> playing = true, position = 0
    state.inject_midi_event_in_place(
        target_node,
        TimedMidiEvent {
            timing: 0,
            event: MidiEvent::Start,
        },
    );
    state.process(&mut out_buf, None, &cmd_rx);
    assert!(state.transport.playing);

    // Feed 24 PPQN Clock ticks at exactly 132.0 BPM via HardwareMidiIngress -> AudioThreadState
    let (mut midi_prod, mut midi_ingress) = HardwareMidiIngress::new(128);
    let tick_interval_samples =
        (TEST_SAMPLE_RATE * SECONDS_PER_MINUTE) / (TARGET_SLAVE_BPM * MIDI_CLOCKS_PER_QUARTER_NOTE);
    let mut tick_idx: u64 = 0;
    let total_blocks: usize = 300; // 300 * 128 = 38,400 samples (~0.8s, ~42 ticks @ 132 BPM)

    for block_idx in 0..total_blocks {
        let block_start_sample = (block_idx * TEST_BLOCK_FRAMES) as f64;
        let block_end_sample = block_start_sample + TEST_BLOCK_FRAMES as f64;
        let block_start_us =
            ((block_start_sample / TEST_SAMPLE_RATE) * MICROSECONDS_PER_SECOND).round() as u64;

        loop {
            let next_tick_sample = (tick_idx as f64) * tick_interval_samples;
            if next_tick_sample >= block_end_sample {
                break;
            }
            let tick_us =
                ((next_tick_sample / TEST_SAMPLE_RATE) * MICROSECONDS_PER_SECOND).round() as u64;
            assert_eq!(
                midi_prod.push(TimestampedRawMidi::short(tick_us, 0xF8, 0, 0)),
                Ok(())
            );
            tick_idx += 1;
        }

        let ingested_count = state.ingest_hardware_midi_block(
            &mut midi_ingress,
            block_start_us,
            TEST_BLOCK_FRAMES,
            target_node,
        );
        assert!(ingested_count <= TEST_BLOCK_FRAMES);
        state.process(&mut out_buf, None, &cmd_rx);
    }

    assert!(
        (f64::from(state.transport.bpm) - TARGET_SLAVE_BPM).abs() <= 0.5,
        "Expected transport.bpm to converge to {TARGET_SLAVE_BPM} ± 0.5 BPM, got {}",
        state.transport.bpm
    );

    // Stop -> playing = false; Continue -> playing = true
    state.inject_midi_event_in_place(
        target_node,
        TimedMidiEvent {
            timing: 0,
            event: MidiEvent::Stop,
        },
    );
    state.process(&mut out_buf, None, &cmd_rx);
    assert!(!state.transport.playing);

    state.inject_midi_event_in_place(
        target_node,
        TimedMidiEvent {
            timing: 0,
            event: MidiEvent::Continue,
        },
    );
    state.process(&mut out_buf, None, &cmd_rx);
    assert!(state.transport.playing);
}

#[test]
fn test_audio_thread_state_soft_takeover_pickup_cross_value_scaling_and_legacy_mappings() {
    let mut state = AudioThreadState::new(TEST_CHANNELS, TEST_SAMPLE_RATE);
    state.realtime_safety_checks = false;

    let node_id = NodeId::new();
    let rebuild = state.handle_command(AudioCommand::SpawnNode(
        node_id,
        Box::new(ParamTrackingNode::new(0.8, 0.5)),
    ));
    assert!(rebuild);

    // Map CC#74 in PickupCross mode with software cutoff at 0.8
    let pickup_mapping = MidiMapping::new(Some(0), 74, node_id, String::from("cutoff"))
        .with_takeover((0.0, 1.0), 0.8, MidiTakeoverMode::PickupCross);
    assert!(state.midi_learn_state.add_mapping(pickup_mapping));

    // Also map CC#7 via legacy AudioCommand::AddMidiMapping to verify 100% compatibility
    let legacy_rebuild = state.handle_command(AudioCommand::AddMidiMapping {
        binding: MidiBinding::CC(CC {
            channel: 0,
            controller: 7,
        }),
        mapping: MidiParameterMapping {
            target_node: node_id,
            target_param: ParameterId::Standard(StandardParameter::Gain),
            min_val: 0.0,
            max_val: 2.0,
        },
    });
    assert!(!legacy_rebuild);

    let cmd_rx = EmptyCommandReceiver;
    let mut out_buf = vec![0.0_f32; TEST_BLOCK_FRAMES * TEST_CHANNELS];

    let read_node_params = |st: &AudioThreadState| -> (f32, f32) {
        let dense = st.node_id_to_dense[&node_id];
        let node = st.nodes[dense]
            .as_ref()
            .and_then(|n| n.as_any().downcast_ref::<ParamTrackingNode>())
            .expect("ParamTrackingNode present");
        (node.cutoff, node.gain)
    };

    // Send CC#74 values 0.1, 0.3, 0.5 -> must NOT jump software cutoff away from 0.8!
    for cc_val in [0.1_f32, 0.3_f32, 0.5_f32] {
        state.inject_midi_event_in_place(
            node_id,
            TimedMidiEvent {
                timing: 0,
                event: MidiEvent::ControlChange {
                    channel: 0,
                    controller: 74,
                    value: cc_val,
                },
            },
        );
        state.process(&mut out_buf, None, &cmd_rx);
        let (cutoff, _) = read_node_params(&state);
        assert!(
            (cutoff - 0.8).abs() < 1e-5,
            "PickupCross must hold cutoff at 0.8 before crossing (got {cutoff} at CC {cc_val})"
        );
        assert_eq!(
            state
                .midi_learn_state
                .is_mapping_latched(&node_id, "cutoff"),
            Some(false)
        );
    }

    // Cross 0.85 -> latches pickup and updates live node parameter!
    state.inject_midi_event_in_place(
        node_id,
        TimedMidiEvent {
            timing: 0,
            event: MidiEvent::ControlChange {
                channel: 0,
                controller: 74,
                value: 0.85,
            },
        },
    );
    state.process(&mut out_buf, None, &cmd_rx);
    let (cutoff_latched, _) = read_node_params(&state);
    assert_eq!(
        state
            .midi_learn_state
            .is_mapping_latched(&node_id, "cutoff"),
        Some(true)
    );
    assert!(
        (cutoff_latched - (108.0 / 127.0)).abs() < 1e-4,
        "Expected latched cutoff ~0.8504, got {cutoff_latched}"
    );

    // Subsequent CC moves smoothly track now that pickup is latched
    state.inject_midi_event_in_place(
        node_id,
        TimedMidiEvent {
            timing: 0,
            event: MidiEvent::ControlChange {
                channel: 0,
                controller: 74,
                value: 0.40,
            },
        },
    );
    state.process(&mut out_buf, None, &cmd_rx);
    let (cutoff_tracked, _) = read_node_params(&state);
    assert!(
        (cutoff_tracked - (51.0 / 127.0)).abs() < 1e-4,
        "Expected tracked cutoff ~0.4016, got {cutoff_tracked}"
    );

    // Software edit via AudioThreadState::set_parameter must notify MidiLearnState and unlatch!
    assert!(state.set_parameter(node_id, "cutoff", 0.90));
    assert_eq!(
        state
            .midi_learn_state
            .is_mapping_latched(&node_id, "cutoff"),
        Some(false)
    );
    state.inject_midi_event_in_place(
        node_id,
        TimedMidiEvent {
            timing: 0,
            event: MidiEvent::ControlChange {
                channel: 0,
                controller: 74,
                value: 0.45,
            },
        },
    );
    state.process(&mut out_buf, None, &cmd_rx);
    let (cutoff_after_sw_edit, _) = read_node_params(&state);
    assert!(
        (cutoff_after_sw_edit - 0.90).abs() < 1e-5,
        "Software edit must re-arm PickupCross and ignore uncrossed CC 0.45 (got {cutoff_after_sw_edit})"
    );

    // Verify legacy midi_mappings CC#7 -> Gain still operates cleanly
    state.inject_midi_event_in_place(
        node_id,
        TimedMidiEvent {
            timing: 0,
            event: MidiEvent::ControlChange {
                channel: 0,
                controller: 7,
                value: 0.75,
            },
        },
    );
    state.process(&mut out_buf, None, &cmd_rx);
    let (_, gain_legacy) = read_node_params(&state);
    assert!(
        (gain_legacy - 1.5).abs() < 1e-5,
        "Expected legacy midi_mappings gain = 1.5, got {gain_legacy}"
    );

    // Verify ValueScaling takeover scales smoothly without jumping
    let node_b = NodeId::new();
    let rebuild_b = state.handle_command(AudioCommand::SpawnNode(
        node_b,
        Box::new(ParamTrackingNode::new(0.8, 0.5)),
    ));
    assert!(rebuild_b);
    let scaling_mapping = MidiMapping::new(Some(0), 75, node_b, String::from("cutoff"))
        .with_takeover((0.0, 1.0), 0.8, MidiTakeoverMode::ValueScaling);
    assert!(state.midi_learn_state.add_mapping(scaling_mapping));

    // Anchor at 0.2 -> first sample anchors without jumping away from 0.8
    state.inject_midi_event_in_place(
        node_b,
        TimedMidiEvent {
            timing: 0,
            event: MidiEvent::ControlChange {
                channel: 0,
                controller: 75,
                value: 0.2,
            },
        },
    );
    state.process(&mut out_buf, None, &cmd_rx);
    let dense_b = state.node_id_to_dense[&node_b];
    let cutoff_anchor = state.nodes[dense_b]
        .as_ref()
        .and_then(|n| n.as_any().downcast_ref::<ParamTrackingNode>())
        .expect("node_b present")
        .cutoff;
    assert!((cutoff_anchor - 0.8).abs() < 1e-5);

    // Move upward from 0.2 to 0.6 -> scales smoothly above 0.8 toward 1.0 (not jumping down to 0.6!)
    state.inject_midi_event_in_place(
        node_b,
        TimedMidiEvent {
            timing: 0,
            event: MidiEvent::ControlChange {
                channel: 0,
                controller: 75,
                value: 0.6,
            },
        },
    );
    state.process(&mut out_buf, None, &cmd_rx);
    let cutoff_scaled = state.nodes[dense_b]
        .as_ref()
        .and_then(|n| n.as_any().downcast_ref::<ParamTrackingNode>())
        .expect("node_b present")
        .cutoff;
    assert!(
        cutoff_scaled > 0.85 && cutoff_scaled < 0.95,
        "Expected ValueScaling to smoothly advance from 0.8 toward 1.0 (~0.90), got {cutoff_scaled}"
    );
}
