use audio_engine::{
    data_model::MidiEvent,
    events::TimedMidiEvent,
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, Transport},
};
use clack_extensions::params::{
    HostParamsImplMainThread, HostParamsImplShared, ParamClearFlags, ParamRescanFlags,
};
use clack_host::{events::event_types::NoteExpressionEvent, prelude::ClapId};
use clack_host_node::{ClapNode, HostParamEvent, TonaRackHostMainThread, TonaRackHostShared};
use clap_sys::events::{
    CLAP_TRANSPORT_HAS_TEMPO, CLAP_TRANSPORT_HAS_TIME_SIGNATURE, CLAP_TRANSPORT_IS_LOOP_ACTIVE,
    CLAP_TRANSPORT_IS_PLAYING, CLAP_TRANSPORT_IS_RECORDING,
};

#[test]
fn test_clap_node_allocation() {
    ClapNode::new(None, None, vec![], vec![], 0, None, None).unwrap();
    // Successful construction without UB is the primary verification goal here.
}

#[test]
fn test_clap_channel_panic_avoidance() {
    let (tx, _rx) = crossbeam_channel::bounded(1);
    tx.try_send((0, 0, 0.0)).unwrap(); // fill channel

    // Node drop with full destruction_sender channel should not panic
    let (drop_tx, _drop_rx) = crossbeam_channel::bounded(1);

    // We can't easily mock StartedPluginAudioProcessor, but drop handles the Option properly.
    // Let's just create a node with these senders and verify it drops safely.
    let node = ClapNode::new(None, None, vec![], vec![], 0, Some(tx), Some(drop_tx)).unwrap();
    drop(node);
}

#[test]
fn test_host_param_events() {
    let (tx, rx) = crossbeam_channel::bounded(10);
    let shared = TonaRackHostShared::new(1, None, Some(tx));

    shared.request_flush();
    // NOLINT: the else branch panics on a missing event, so try_recv's Err is not swallowed
    if let Ok(HostParamEvent::RequestFlush(id)) = rx.try_recv() {
        assert_eq!(id, 1);
    } else {
        panic!("Missing flush event");
    }

    let mut main_thread = TonaRackHostMainThread::new(&shared);
    main_thread.rescan(ParamRescanFlags::ALL);
    // NOLINT: the else branch panics on a missing event, so try_recv's Err is not swallowed
    if let Ok(HostParamEvent::Rescan(id, flags)) = rx.try_recv() {
        assert_eq!(id, 1);
        assert_eq!(flags, ParamRescanFlags::ALL);
    } else {
        panic!("Missing rescan event");
    }

    main_thread.clear(ClapId::new(42), ParamClearFlags::ALL);
    // NOLINT: the else branch panics on a missing event, so try_recv's Err is not swallowed
    if let Ok(HostParamEvent::Clear(id, clap_id, flags)) = rx.try_recv() {
        assert_eq!(id, 1);
        assert_eq!(clap_id.get(), 42);
        assert_eq!(flags, ParamClearFlags::ALL);
    } else {
        panic!("Missing clear event");
    }
}

#[test]
fn test_clap_midi_mapping() {
    use clack_host::events::event_types::MidiEvent as ClapMidiEvent;

    let mut node = ClapNode::new(None, None, vec![], vec![], 0, None, None).unwrap();

    let mut batch = DataBatch::new(vec![]);
    let events = vec![
        TimedMidiEvent {
            timing: 10,
            event: MidiEvent::PitchBend {
                channel: 0,
                value: 0.5,
            },
        },
        TimedMidiEvent {
            timing: 20,
            event: MidiEvent::ControlChange {
                channel: 1,
                controller: 7,
                value: 0.8,
            },
        },
    ];
    let mut pool = AudioBufferPool::new();
    let mut event_buf = pool.get_midi_buffer();
    for e in events {
        event_buf.as_vec_mut().push(e);
    }
    batch.push(DataValue::Midi(event_buf));

    let transport = Transport::default();
    let mut context = audio_engine::graph::ProcessContext::new(44100.0, 2, 1000);
    context.transport = &transport;

    node.process_buffer(batch, 128, &mut pool, &context);

    let mut found_pb = false;
    let mut found_cc = false;

    for event in &node.event_buffer.as_input() {
        if let Some(midi_event) = event.as_event::<ClapMidiEvent>() {
            let data = midi_event.data();
            let status = data[0] & 0xF0;
            let channel = data[0] & 0x0F;

            if status == 0xE0 {
                assert_eq!(channel, 0);
                let value = u16::from(data[1]) | (u16::from(data[2]) << 7);
                // 0.5 -> 0.75 in 0-1 range -> 0.75 * 16383 = 12287
                assert_eq!(value, 12287);
                found_pb = true;
            } else if status == 0xB0 {
                assert_eq!(channel, 1);
                assert_eq!(data[1], 7);
                // 0.8 * 127 = 101.6 -> 101
                assert_eq!(data[2], 101);
                found_cc = true;
            }
        }
    }

    assert!(found_pb, "PitchBend event not mapped correctly");
    assert!(found_cc, "ControlChange event not mapped correctly");
}

#[test]
fn test_clap_node_latency_and_tail() {
    let mut node = ClapNode::new(None, None, vec![], vec![], 0, None, None).unwrap();

    node.handle_message(audio_engine::graph::GraphMessage::UpdateLatency(42));
    assert_eq!(node.latency_samples(), 42);

    node.handle_message(audio_engine::graph::GraphMessage::UpdateTail(100));
    assert_eq!(node.tail_samples(), 100);
}

#[test]
fn test_clap_mpe_mapping() {
    let mut node = ClapNode::new(None, None, vec![], vec![], 0, None, None).unwrap();

    let mut batch = DataBatch::new(vec![]);
    let events = vec![TimedMidiEvent {
        timing: 10,
        event: MidiEvent::NoteExpression {
            channel: 0,
            note: 60,
            expression: audio_engine::graph::NoteExpression::Volume(0.5),
        },
    }];
    let mut pool = AudioBufferPool::new();
    let mut event_buf = pool.get_midi_buffer();
    for e in events {
        event_buf.as_vec_mut().push(e);
    }
    batch.push(DataValue::Midi(event_buf));

    let transport = Transport::default();
    let mut context = audio_engine::graph::ProcessContext::new(44100.0, 2, 1000);
    context.transport = &transport;

    node.process_buffer(batch, 128, &mut pool, &context);

    let mut found_mpe = false;

    for event in &node.event_buffer.as_input() {
        if let Some(mpe_event) = event.as_event::<NoteExpressionEvent>() {
            let key = mpe_event.key();
            let channel = mpe_event.channel();

            if let (
                clack_host::events::Match::Specific(c),
                clack_host::events::Match::Specific(k),
            ) = (channel, key)
            {
                assert_eq!(c, 0);
                assert_eq!(k, 60);
                assert_eq!(mpe_event.value(), 0.5);
                found_mpe = true;
            }
        }
    }

    assert!(found_mpe, "NoteExpression event not mapped correctly");
}

#[test]
fn test_transport_context() {
    let transport = Transport {
        playing: true,
        recording: true,
        loop_enabled: true,
        bpm: 120.0,
        position: 2.0,
        loop_start: 0.0,
        loop_end: 4.0,
        time_sig_map: std::sync::Arc::from(vec![(0.0, 3, 4)]),
        ..Default::default()
    };

    let mut context = audio_engine::graph::ProcessContext::new(44100.0, 2, 128);
    context.transport = &transport;

    let clap_transport = ClapNode::create_transport_event(&context);

    let expected_flags = CLAP_TRANSPORT_HAS_TEMPO
        | CLAP_TRANSPORT_HAS_TIME_SIGNATURE
        | CLAP_TRANSPORT_IS_PLAYING
        | CLAP_TRANSPORT_IS_RECORDING
        | CLAP_TRANSPORT_IS_LOOP_ACTIVE;

    assert_eq!(clap_transport.flags & expected_flags, expected_flags);
    assert_eq!(clap_transport.tempo, 120.0);
    assert_eq!(clap_transport.tsig_num, 3);
    assert_eq!(clap_transport.tsig_denom, 4);

    let factor = 4_294_967_296.0;
    let expected_beats = (2.0 * factor) as i64; // 2.0 beats
    let expected_seconds = (2.0 * (60.0 / 120.0) * factor) as i64; // 2 beats @ 120 BPM = 1.0s
    let expected_loop_start = (0.0 * factor) as i64;
    let expected_loop_end = (4.0 * factor) as i64;

    assert_eq!(clap_transport.song_pos_beats, expected_beats);
    assert_eq!(clap_transport.song_pos_seconds, expected_seconds);
    assert_eq!(clap_transport.loop_start_beats, expected_loop_start);
    assert_eq!(clap_transport.loop_end_beats, expected_loop_end);
}

#[test]
fn test_dynamic_event_buffer_stress() {
    // Stress test the event buffer with a huge amount of MIDI events
    // to ensure dynamic resizing handles it without panicking or dropping events.

    let mut node = ClapNode::new(None, None, vec![], vec![], 0, None, None).unwrap();

    let mut pool = AudioBufferPool::new();
    let mut batch = DataBatch::new(vec![]);
    let mut event_buf = pool.get_midi_buffer();

    // Generate 10,000 NoteOn events
    let num_events: u32 = 10_000;
    for i in 0..num_events {
        event_buf.as_vec_mut().push(TimedMidiEvent {
            timing: i % 128,
            event: MidiEvent::NoteOn {
                channel: (i % 16) as u8,
                note: (i % 128) as u8,
                velocity: 100.0,
            },
        });
    }

    batch.push(DataValue::Midi(event_buf));

    let transport = Transport::default();
    let mut context = audio_engine::graph::ProcessContext::new(44100.0, 2, 128);
    context.transport = &transport;

    node.process_buffer(batch, 128, &mut pool, &context);

    // Verify all 10,000 events are in the output buffer.
    // ClapNode translates them to CLAP events and pushes to `node.event_buffer`.
    let count = node.event_buffer.as_input().len();
    assert_eq!(count, num_events);
}
