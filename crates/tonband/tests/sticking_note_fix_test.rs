#[cfg(feature = "super-nodes")]
use tonband::modules::sampler::SamplerNode;
use tonband::{
    events::{MidiEvent, TimedMidiEvent},
    graph::{DataValue, GraphMessage, GraphNode},
    modules::poly_synth::PolySynthNode,
};

mod harness;
use harness::TestHarness;

#[test]
#[cfg(feature = "super-nodes")]
fn test_sampler_note_on_velocity_zero_release() {
    let mut harness = TestHarness::new();
    harness.channels = 1;
    let mut sampler = SamplerNode::new(8);

    // Load a sample
    sampler.handle_message(GraphMessage::LoadSample {
        layer: 0,
        data: vec![1.0; 1000].into(),
        sample_rate: Some(44_100.0),
        channels: Some(1),
        note: 60,
        note_range: Some((0, 127)),
        velocity_range: Some((0, 127)),
        base_bpm: None,
    });

    // Instant attack/release for testing
    sampler.attack = 0.0;
    sampler.release = 0.1; // 100ms release
    sampler.sustain = 1.0;

    let inputs1 = vec![DataValue::Midi(tonband::AudioBufferPool::midi_from(vec![
        TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 60,
                velocity: 1.0,
            },
        },
    ]))];

    let outputs = {
        let batch = tonband::graph::DataBatch::new(inputs1);
        let ctx = tonband::graph::ProcessContext {
            active_take: None,
            budget_start_time: None,
            precision: tonband::graph::context::ProcessingPrecision::F32,
            sample_rate: harness.sample_rate,
            transport: &harness.transport,
            delta_time: harness.delta_time,
            channels: harness.channels,
            node_id: tonband::graph::NodeId::default(),
            status_queue: None,
            ipc_status_queue: None,
            auto_bypass_active: false,
            budget_micros: u64::MAX,
            hardware_input: None,
            param_slices: &tonband::graph::context::EMPTY_PARAM_SLICES,
            parameters: &[],
            parameter_registry: &[],
            visualizer_config: tonband::graph::context::VisualizerConfig::default(),
            realtime_safety_checks: false,
            subsystem_mask: tonband::graph::RenderSubsystemMask::LIVE_ALL,
        };
        tonband::graph::GraphNode::process_buffer(&mut sampler, batch, 100, &mut harness.pool, &ctx)
            .into_inner()
    };
    let max_amp = TestHarness::max_amplitude(&outputs[0]);
    println!("Max amplitude: {max_amp}");
    assert!(max_amp > 0.7);

    // 2. Note On with Velocity 0 (Should act as Note Off)
    let inputs2 = vec![DataValue::Midi(tonband::AudioBufferPool::midi_from(vec![
        TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 60,
                velocity: 0.0,
            },
        },
    ]))];

    let inputs = inputs2;
    {
        let batch = tonband::graph::DataBatch::new(inputs);
        let ctx = tonband::graph::ProcessContext {
            active_take: None,
            budget_start_time: None,
            precision: tonband::graph::context::ProcessingPrecision::F32,
            sample_rate: harness.sample_rate,
            transport: &harness.transport,
            delta_time: harness.delta_time,
            channels: harness.channels,
            node_id: tonband::graph::NodeId::default(),
            status_queue: None,
            ipc_status_queue: None,
            auto_bypass_active: false,
            budget_micros: u64::MAX,
            hardware_input: None,
            param_slices: &tonband::graph::context::EMPTY_PARAM_SLICES,
            parameters: &[],
            parameter_registry: &[],
            visualizer_config: tonband::graph::context::VisualizerConfig::default(),
            realtime_safety_checks: false,
            subsystem_mask: tonband::graph::RenderSubsystemMask::LIVE_ALL,
        };
        drop(
            tonband::graph::GraphNode::process_buffer(
                &mut sampler,
                batch,
                128,
                &mut harness.pool,
                &ctx,
            )
            .into_inner(),
        );
    };
    for _ in 1..40 {
        let empty_inputs = vec![];
        {
            let batch = tonband::graph::DataBatch::new(empty_inputs);
            let ctx = tonband::graph::ProcessContext {
                active_take: None,
                budget_start_time: None,
                precision: tonband::graph::context::ProcessingPrecision::F32,
                sample_rate: harness.sample_rate,
                transport: &harness.transport,
                delta_time: harness.delta_time,
                channels: harness.channels,
                node_id: tonband::graph::NodeId::default(),
                status_queue: None,
                ipc_status_queue: None,
                auto_bypass_active: false,
                budget_micros: u64::MAX,
                hardware_input: None,
                param_slices: &tonband::graph::context::EMPTY_PARAM_SLICES,
                parameters: &[],
                parameter_registry: &[],
                visualizer_config: tonband::graph::context::VisualizerConfig::default(),
                realtime_safety_checks: false,
                subsystem_mask: tonband::graph::RenderSubsystemMask::LIVE_ALL,
            };
            drop(
                tonband::graph::GraphNode::process_buffer(
                    &mut sampler,
                    batch,
                    128,
                    &mut harness.pool,
                    &ctx,
                )
                .into_inner(),
            );
        };
    }

    // Process another buffer, should be silent now
    let inputs3 = vec![DataValue::Control(0.0)]; // Dummy input, no MIDI
    let outputs = {
        let batch = tonband::graph::DataBatch::new(inputs3);
        let ctx = tonband::graph::ProcessContext {
            active_take: None,
            budget_start_time: None,
            precision: tonband::graph::context::ProcessingPrecision::F32,
            sample_rate: harness.sample_rate,
            transport: &harness.transport,
            delta_time: harness.delta_time,
            channels: harness.channels,
            node_id: tonband::graph::NodeId::default(),
            status_queue: None,
            ipc_status_queue: None,
            auto_bypass_active: false,
            budget_micros: u64::MAX,
            hardware_input: None,
            param_slices: &tonband::graph::context::EMPTY_PARAM_SLICES,
            parameters: &[],
            parameter_registry: &[],
            visualizer_config: tonband::graph::context::VisualizerConfig::default(),
            realtime_safety_checks: false,
            subsystem_mask: tonband::graph::RenderSubsystemMask::LIVE_ALL,
        };
        tonband::graph::GraphNode::process_buffer(&mut sampler, batch, 100, &mut harness.pool, &ctx)
            .into_inner()
    };

    // Should be silent now
    assert!(
        TestHarness::max_amplitude(&outputs[0]) < 0.001,
        "Expected silence after NoteOn(v=0) and release time, got {}",
        TestHarness::max_amplitude(&outputs[0])
    );
}

#[test]
fn test_poly_synth_note_off_release() {
    let mut harness = TestHarness::new().with_sample_rate(44_100.0);
    harness.channels = 1;
    let mut synth = PolySynthNode::new(8);

    // Note On
    let mut midi_on = harness.pool.get_midi_buffer();
    midi_on.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 1.0,
        },
    });

    let outputs = harness.process(&mut synth, vec![DataValue::Midi(midi_on)], 100);
    assert!(TestHarness::max_amplitude(&outputs[0]) > 0.0);

    // Note Off
    let mut midi_off = harness.pool.get_midi_buffer();
    midi_off.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOff {
            channel: 0,
            note: 60,
            velocity: 0.0,
        },
    });
    harness.process(&mut synth, vec![DataValue::Midi(midi_off)], 100);

    // Process long tail (1 sec / 44100 frames)
    let outputs = harness.process(&mut synth, vec![], 44_100);
    let data = TestHarness::get_audio_data(&outputs[0]);
    let tail_max = data[40_000..].iter().fold(0.0f32, |a, &b| a.max(b.abs()));
    assert!(
        tail_max < 0.001,
        "Expected silence after NoteOff, got {tail_max}"
    );
}

#[test]
fn test_poly_synth_polyphony_summing() {
    let mut harness = TestHarness::new().with_sample_rate(44_100.0);
    harness.channels = 1;
    let mut synth = PolySynthNode::new(8);

    // Trigger two notes with same patch
    let events = vec![
        TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 60,
                velocity: 1.0,
            },
        },
        TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 64,
                velocity: 1.0,
            },
        },
    ];

    let mut midi_buf = harness.pool.get_midi_buffer();
    midi_buf.as_vec_mut().extend(events);
    let inputs = vec![DataValue::Midi(midi_buf), DataValue::Control(1.0)];
    let outputs = {
        let batch = tonband::graph::DataBatch::new(inputs);
        let ctx = tonband::graph::ProcessContext {
            active_take: None,
            budget_start_time: None,
            precision: tonband::graph::context::ProcessingPrecision::F32,
            sample_rate: harness.sample_rate,
            transport: &harness.transport,
            delta_time: harness.delta_time,
            channels: harness.channels,
            node_id: tonband::graph::NodeId::default(),
            status_queue: None,
            ipc_status_queue: None,
            auto_bypass_active: false,
            budget_micros: u64::MAX,
            hardware_input: None,
            param_slices: &tonband::graph::context::EMPTY_PARAM_SLICES,
            parameters: &[],
            parameter_registry: &[],
            visualizer_config: tonband::graph::context::VisualizerConfig::default(),
            realtime_safety_checks: false,
            subsystem_mask: tonband::graph::RenderSubsystemMask::LIVE_ALL,
        };
        tonband::graph::GraphNode::process_buffer(&mut synth, batch, 100, &mut harness.pool, &ctx)
            .into_inner()
    };
    let amp_both = TestHarness::max_amplitude(&outputs[0]);

    // Reset and trigger only one note
    let mut synth_single = PolySynthNode::new(8);
    let events_single = vec![TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 1.0,
        },
    }];
    let mut midi_buf = harness.pool.get_midi_buffer();
    midi_buf.as_vec_mut().extend(events_single);
    let inputs_single = vec![DataValue::Midi(midi_buf), DataValue::Control(1.0)];
    let outputs_single = {
        let batch = tonband::graph::DataBatch::new(inputs_single);
        let ctx = tonband::graph::ProcessContext {
            active_take: None,
            budget_start_time: None,
            precision: tonband::graph::context::ProcessingPrecision::F32,
            sample_rate: harness.sample_rate,
            transport: &harness.transport,
            delta_time: harness.delta_time,
            channels: harness.channels,
            node_id: tonband::graph::NodeId::default(),
            status_queue: None,
            ipc_status_queue: None,
            auto_bypass_active: false,
            budget_micros: u64::MAX,
            hardware_input: None,
            param_slices: &tonband::graph::context::EMPTY_PARAM_SLICES,
            parameters: &[],
            parameter_registry: &[],
            visualizer_config: tonband::graph::context::VisualizerConfig::default(),
            realtime_safety_checks: false,
            subsystem_mask: tonband::graph::RenderSubsystemMask::LIVE_ALL,
        };
        tonband::graph::GraphNode::process_buffer(
            &mut synth_single,
            batch,
            100,
            &mut harness.pool,
            &ctx,
        )
        .into_inner()
    };
    let amp_single = TestHarness::max_amplitude(&outputs_single[0]);

    // Two notes should have higher amplitude than one note (summing)
    assert!(
        amp_both > amp_single * 1.1,
        "Expected summing to increase amplitude. Both: {amp_both}, Single: {amp_single}"
    );
}
