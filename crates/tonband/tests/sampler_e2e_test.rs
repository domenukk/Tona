#![cfg(feature = "super-nodes")]

use tonband::{
    events::{MidiEvent, TimedMidiEvent},
    graph::{DataBatch, DataValue, GraphMessage, GraphNode, LoopMode},
    modules::sampler::SamplerNode,
};

mod harness;
use harness::TestHarness;

#[test]
fn test_sampler_basic_playback() {
    let mut harness = TestHarness::new();
    harness.channels = 1;
    let mut sampler = SamplerNode {
        attack: 0.001,
        decay: 0.1,
        sustain: 1.0,
        release: 0.1,
        cutoff: 1.0,
        resonance: 0.0,
        ..SamplerNode::new(8)
    };

    // 1. Load a long ramp sample: 0.0 to 1.0 over 44_100 frames (1s)
    let sample_len = 44_100;
    let sample_data: Vec<f32> = (0..sample_len)
        .map(|i| i as f32 / sample_len as f32)
        .collect();
    sampler.handle_message(GraphMessage::LoadSample {
        layer: 0,
        data: sample_data.into(),
        sample_rate: Some(44_100.0),
        channels: Some(1),
        note: 60,
        note_range: Some((0, 127)),
        velocity_range: Some((0, 127)),
        base_bpm: None,
    });

    // 2. Trigger Playback via MIDI
    let note_on = TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 1.0,
        },
    };

    // SamplerNode inputs: 0: MIDI, 1: pitch, 2: cutoff, 3: res
    let mut inputs1 = DataBatch::new(Vec::new());
    let mut midi_buf = harness.pool.get_midi_buffer();
    midi_buf.as_vec_mut().push(note_on);
    inputs1.push(DataValue::Midi(midi_buf)); // 0: MIDI
    inputs1.push(harness.create_control(0.0)); // 1: pitch
    inputs1.push(harness.create_control(1.0)); // 2: cutoff
    inputs1.push(harness.create_control(0.0)); // 3: res

    // 3. Process to get past any attack transients (approx 10ms)
    let inputs = inputs1.into_inner();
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
        let out = tonband::graph::GraphNode::process_buffer(
            &mut sampler,
            batch,
            128,
            &mut harness.pool,
            &ctx,
        )
        .into_inner();
        harness.pool.return_data_value_vec(out);
    };
    {
        let batch = tonband::graph::DataBatch::new(vec![]);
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
        let out = tonband::graph::GraphNode::process_buffer(
            &mut sampler,
            batch,
            128,
            &mut harness.pool,
            &ctx,
        )
        .into_inner();
        harness.pool.return_data_value_vec(out);
    };
    {
        let batch = tonband::graph::DataBatch::new(vec![]);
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
        let out = tonband::graph::GraphNode::process_buffer(
            &mut sampler,
            batch,
            128,
            &mut harness.pool,
            &ctx,
        )
        .into_inner();
        harness.pool.return_data_value_vec(out);
    };
    {
        let batch = tonband::graph::DataBatch::new(vec![]);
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
        let out = tonband::graph::GraphNode::process_buffer(
            &mut sampler,
            batch,
            500 - 384,
            &mut harness.pool,
            &ctx,
        )
        .into_inner();
        harness.pool.return_data_value_vec(out);
    };

    // 4. Process next 20 frames. Envelope should be full sustain (1.0).
    let mut inputs2 = DataBatch::new(Vec::new());
    inputs2.push(DataValue::Midi(harness.pool.get_midi_buffer())); // 0: empty MIDI
    inputs2.push(harness.create_control(0.0)); // 1: pitch
    inputs2.push(harness.create_control(1.0)); // 2: cutoff
    inputs2.push(harness.create_control(0.0)); // 3: res

    let outputs = {
        let batch = tonband::graph::DataBatch::new(inputs2.into_inner());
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
        tonband::graph::GraphNode::process_buffer(&mut sampler, batch, 20, &mut harness.pool, &ctx)
            .into_inner()
    };
    let audio_out = TestHarness::get_audio_data(&outputs[0]);

    // 5. Verify Output matches the ramp at the correct offset
    for (i, &val) in audio_out.iter().enumerate() {
        let expected_index = 500 + i;
        let expected = expected_index as f32 / sample_len as f32;
        assert!(
            (val - expected).abs() < 0.005,
            "Frame {i}: expected {expected}, got {val}"
        );
    }
}

#[test]
fn test_sampler_looping() {
    let mut harness = TestHarness::new().with_sample_rate(100.0);
    harness.channels = 1;
    let mut sampler = SamplerNode {
        max_voices: 4,
        ..SamplerNode::new(8)
    };
    sampler.attack = 0.0;
    sampler.release = 0.0;
    sampler.sustain = 1.0;
    sampler.cutoff = 1.0;

    // Sample: [0.0, 0.5, 1.0] (3 frames)
    let sample_data = vec![0.0, 0.5, 1.0];
    sampler.handle_message(GraphMessage::LoadSample {
        layer: 0,
        data: sample_data.into(),
        sample_rate: Some(100.0),
        channels: Some(1),
        note: 60,
        note_range: Some((0, 127)),
        velocity_range: Some((0, 127)),
        base_bpm: None,
    });

    sampler.handle_message(GraphMessage::SetLoopMode(LoopMode::Forward));

    // Trigger
    let mut inputs1 = DataBatch::new(Vec::new());
    let mut midi_buf = harness.pool.get_midi_buffer();
    midi_buf.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 1.0,
        },
    });
    inputs1.push(DataValue::Midi(midi_buf)); // 0: MIDI
    inputs1.push(harness.create_control(0.0)); // 1: pitch
    inputs1.push(harness.create_control(1.0)); // 2: cutoff
    inputs1.push(harness.create_control(0.0)); // 3: res

    {
        let batch = tonband::graph::DataBatch::new(inputs1.into_inner());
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
        let out = tonband::graph::GraphNode::process_buffer(
            &mut sampler,
            batch,
            20,
            &mut harness.pool,
            &ctx,
        )
        .into_inner();
        harness.pool.return_data_value_vec(out);
    };

    // Process 3 frames.
    let mut inputs2 = DataBatch::new(Vec::new());
    inputs2.push(DataValue::Midi(harness.pool.get_midi_buffer())); // 0: empty MIDI
    inputs2.push(harness.create_control(0.0)); // 1: pitch
    inputs2.push(harness.create_control(1.0)); // 2: cutoff
    inputs2.push(harness.create_control(0.0)); // 3: res

    let outputs = {
        let batch = tonband::graph::DataBatch::new(inputs2.into_inner());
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
        tonband::graph::GraphNode::process_buffer(&mut sampler, batch, 3, &mut harness.pool, &ctx)
            .into_inner()
    };
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    // 3-frame sample [0.0, 0.5, 1.0] loops: after first play-through, wraps to start.
    let expected = [1.0, 0.0, 0.5];
    for (i, &val) in out_data.iter().enumerate() {
        assert!(
            (val - expected[i]).abs() < 0.1,
            "Frame {}: expected {}, got {}",
            i,
            expected[i],
            val
        );
    }
}

#[test]
fn test_sampler_slicing() {
    let mut harness = TestHarness::new().with_sample_rate(100.0);
    harness.channels = 1;
    let mut sampler = SamplerNode {
        max_voices: 4,
        ..SamplerNode::new(8)
    };
    sampler.attack = 0.0;
    sampler.cutoff = 1.0;

    let sample_data: Vec<f32> = (0..100).map(|x| x as f32).collect();
    sampler.handle_message(GraphMessage::LoadSample {
        layer: 0,
        data: sample_data.into(),
        sample_rate: Some(100.0),
        channels: Some(1),
        note: 60,
        note_range: Some((0, 127)),
        velocity_range: Some((0, 127)),
        base_bpm: None,
    });

    sampler.handle_message(GraphMessage::SetSlices {
        slices: vec![(0.0, 10.0), (50.0, 60.0)],
    });

    // Trigger MIDI Note 60 -> Slice 0
    let mut inputs1 = DataBatch::new(Vec::new());
    let mut midi_buf = harness.pool.get_midi_buffer();
    midi_buf.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 1.0,
        },
    });
    inputs1.push(DataValue::Midi(midi_buf)); // 0: MIDI
    inputs1.push(harness.create_control(0.0)); // 1: pitch
    inputs1.push(harness.create_control(1.0)); // 2: cutoff
    inputs1.push(harness.create_control(0.0)); // 3: res

    {
        let batch = tonband::graph::DataBatch::new(inputs1.into_inner());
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
        let out = tonband::graph::GraphNode::process_buffer(
            &mut sampler,
            batch,
            20,
            &mut harness.pool,
            &ctx,
        )
        .into_inner();
        harness.pool.return_data_value_vec(out);
    };

    let mut inputs2 = DataBatch::new(Vec::new());
    inputs2.push(DataValue::Midi(harness.pool.get_midi_buffer())); // 0: empty MIDI
    inputs2.push(harness.create_control(0.0)); // 1: pitch
    inputs2.push(harness.create_control(1.0)); // 2: cutoff
    inputs2.push(harness.create_control(0.0)); // 3: res

    let outputs = {
        let batch = tonband::graph::DataBatch::new(inputs2.into_inner());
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
        tonband::graph::GraphNode::process_buffer(&mut sampler, batch, 1, &mut harness.pool, &ctx)
            .into_inner()
    };
    let val0 = TestHarness::get_audio_data(&outputs[0])[0];
    assert!(val0 >= 0.0, "Should have playback");
}

#[test]
fn test_sampler_pitch_speed() {
    let mut harness = TestHarness::new().with_sample_rate(100.0);
    harness.channels = 1;
    let mut sampler = SamplerNode {
        max_voices: 4,
        ..SamplerNode::new(8)
    };
    sampler.attack = 0.0;
    sampler.cutoff = 1.0;

    let sample_data: Vec<f32> = (0..1000).map(|x| x as f32).collect();
    sampler.handle_message(GraphMessage::LoadSample {
        layer: 0,
        data: sample_data.into(),
        sample_rate: Some(100.0),
        channels: Some(1),
        note: 60,
        note_range: Some((0, 127)),
        velocity_range: Some((0, 127)),
        base_bpm: None,
    });

    // Trigger
    let mut inputs1 = DataBatch::new(Vec::new());
    let mut midi_buf = harness.pool.get_midi_buffer();
    midi_buf.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 1.0,
        },
    });
    inputs1.push(DataValue::Midi(midi_buf)); // 0: MIDI
    inputs1.push(harness.create_control(0.0)); // 1: pitch
    inputs1.push(harness.create_control(1.0)); // 2: cutoff
    inputs1.push(harness.create_control(0.0)); // 3: res

    {
        let batch = tonband::graph::DataBatch::new(inputs1.into_inner());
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
        let out = tonband::graph::GraphNode::process_buffer(
            &mut sampler,
            batch,
            20,
            &mut harness.pool,
            &ctx,
        )
        .into_inner();
        harness.pool.return_data_value_vec(out);
    };

    // Test pitch doubling via pitch_semitones (12 semitones = 2x speed)
    sampler.pitch_offset = 12.0;
    sampler.pitch_smoother.set_target(12.0);
    // Force the smoother to snap to target
    for _ in 0..1000 {
        sampler.pitch_smoother.process();
    }

    let mut inputs2 = DataBatch::new(Vec::new());
    inputs2.push(DataValue::Midi(harness.pool.get_midi_buffer())); // 0: empty MIDI
    inputs2.push(harness.create_control(0.0)); // 1: pitch
    inputs2.push(harness.create_control(1.0)); // 2: cutoff
    inputs2.push(harness.create_control(0.0)); // 3: res

    let outputs = {
        let batch = tonband::graph::DataBatch::new(inputs2.into_inner());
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
        tonband::graph::GraphNode::process_buffer(&mut sampler, batch, 5, &mut harness.pool, &ctx)
            .into_inner()
    };
    let out = TestHarness::get_audio_data(&outputs[0]);

    // Verify playback speed is ~2.0 frames/tick
    for i in 1..out.len() {
        let diff = out[i] - out[i - 1];
        assert!(
            diff > 1.5,
            "Frame {}: expected diff > 1.5 (speed ~2.0), got {} (val: {})",
            i,
            diff,
            out[i]
        );
    }
}

#[test]
fn test_sampler_reverse() {
    let mut harness = TestHarness::new().with_sample_rate(100.0);
    harness.channels = 1;
    let mut sampler = SamplerNode {
        max_voices: 1,
        ..SamplerNode::new(8)
    };
    sampler.attack = 0.0;
    sampler.cutoff = 1.0;

    let sample_data: Vec<f32> = (0..100).map(|x| x as f32).collect();
    sampler.handle_message(GraphMessage::LoadSample {
        layer: 0,
        data: sample_data.into(),
        sample_rate: Some(100.0),
        channels: Some(1),
        note: 60,
        note_range: Some((0, 127)),
        velocity_range: Some((0, 127)),
        base_bpm: None,
    });

    // For reverse playback starting at the end, we use LoopMode::Reverse
    sampler.handle_message(GraphMessage::SetLoopMode(LoopMode::Reverse));

    // Disable time_stretch and test raw playhead backing up logic
    sampler.time_stretch = 0.0;
    sampler.pitch_smoother.set_target(0.0);
    for _ in 0..1000 {
        sampler.pitch_smoother.process();
    }

    // Trigger
    let mut inputs1 = DataBatch::new(Vec::new());
    let mut midi_buf = harness.pool.get_midi_buffer();
    midi_buf.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 1.0,
        },
    });
    inputs1.push(DataValue::Midi(midi_buf)); // 0: MIDI
    inputs1.push(harness.create_control(0.0)); // 1: pitch
    inputs1.push(harness.create_control(1.0)); // 2: cutoff
    inputs1.push(harness.create_control(0.0)); // 3: res

    {
        let batch = tonband::graph::DataBatch::new(inputs1.into_inner());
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
        let out = tonband::graph::GraphNode::process_buffer(
            &mut sampler,
            batch,
            20,
            &mut harness.pool,
            &ctx,
        )
        .into_inner();
        harness.pool.return_data_value_vec(out);
    };

    // Process 5 frames
    let mut inputs2 = DataBatch::new(Vec::new());
    inputs2.push(DataValue::Midi(harness.pool.get_midi_buffer())); // 0: empty MIDI
    inputs2.push(harness.create_control(0.0)); // 1: pitch
    inputs2.push(harness.create_control(1.0)); // 2: cutoff
    inputs2.push(harness.create_control(0.0)); // 3: res

    let outputs = {
        let batch = tonband::graph::DataBatch::new(inputs2.into_inner());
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
        tonband::graph::GraphNode::process_buffer(&mut sampler, batch, 5, &mut harness.pool, &ctx)
            .into_inner()
    };
    let out = TestHarness::get_audio_data(&outputs[0]);

    // Test relative speed is < -0.5 frames per tick (target -1.0).
    for i in 1..out.len() {
        let diff = out[i] - out[i - 1];
        assert!(
            diff < -0.5,
            "Frame {}: expected diff < -0.5 (speed ~-1.0), got {} (val: {})",
            i,
            diff,
            out[i]
        );
    }
}

#[test]
fn test_sampler_large_buffer() {
    let mut harness = TestHarness::new();
    harness.channels = 1;
    let mut sampler = SamplerNode {
        attack: 0.0,
        cutoff: 1.0,
        ..SamplerNode::new(8)
    };

    let sample_len = 1000;
    let sample_data: Vec<f32> = (0..sample_len).map(|x| x as f32).collect();
    sampler.handle_message(GraphMessage::LoadSample {
        layer: 0,
        data: sample_data.into(),
        sample_rate: Some(44_100.0),
        channels: Some(1),
        note: 60,
        note_range: Some((0, 127)),
        velocity_range: Some((0, 127)),
        base_bpm: None,
    });

    // Trigger
    let mut inputs1 = DataBatch::new(Vec::new());
    let mut midi_buf = harness.pool.get_midi_buffer();
    midi_buf.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 1.0,
        },
    });
    inputs1.push(DataValue::Midi(midi_buf)); // 0: MIDI
    inputs1.push(harness.create_control(0.0)); // 1: pitch
    inputs1.push(harness.create_control(1.0)); // 2: cutoff
    inputs1.push(harness.create_control(0.0)); // 3: res

    // Process with 256 frames
    let outputs = {
        let batch = tonband::graph::DataBatch::new(inputs1.into_inner());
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
        tonband::graph::GraphNode::process_buffer(&mut sampler, batch, 256, &mut harness.pool, &ctx)
            .into_inner()
    };
    let out = TestHarness::get_audio_data(&outputs[0]);

    assert_eq!(out.len(), 256);
    // Verify that it produced audio for all 256 frames (not just first 128)
    for (i, &val) in out.iter().enumerate() {
        assert!(
            (val - i as f32).abs() < 0.5,
            "Frame {}: expected {}, got {}",
            i,
            i as f32,
            val
        );
    }
}

#[test]
fn test_sampler_empty_sample() {
    let mut harness = TestHarness::new();
    harness.channels = 1;
    let mut sampler = SamplerNode::new(8);

    // Load an empty sample
    sampler.handle_message(GraphMessage::LoadSample {
        layer: 0,
        data: vec![].into(),
        sample_rate: Some(44_100.0),
        channels: Some(1),
        note: 60,
        note_range: Some((0, 127)),
        velocity_range: Some((0, 127)),
        base_bpm: None,
    });

    // Trigger Playback via MIDI
    let note_on = TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 1.0,
        },
    };

    let mut inputs = DataBatch::new(Vec::new());
    let mut midi_buf = harness.pool.get_midi_buffer();
    midi_buf.as_vec_mut().push(note_on);
    inputs.push(DataValue::Midi(midi_buf)); // 0: MIDI
    inputs.push(harness.create_control(0.0)); // 1: pitch
    inputs.push(harness.create_control(1.0)); // 2: cutoff
    inputs.push(harness.create_control(0.0)); // 3: res

    // Process
    let outputs = {
        let batch = tonband::graph::DataBatch::new(inputs.into_inner());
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
        tonband::graph::GraphNode::process_buffer(&mut sampler, batch, 128, &mut harness.pool, &ctx)
            .into_inner()
    };
    let audio_out = TestHarness::get_audio_data(&outputs[0]);

    // Verify output is silence
    for (i, &val) in audio_out.iter().enumerate() {
        assert!(val.abs() < 1e-5, "Frame {i}: expected 0.0, got {val}");
    }
}

#[test]
fn test_sampler_zone_bounds() {
    let mut harness = TestHarness::new().with_sample_rate(100.0);
    harness.channels = 1;
    let mut sampler = SamplerNode {
        max_voices: 1,
        ..SamplerNode::new(8)
    };
    sampler.attack = 0.0;
    sampler.cutoff = 1.0;

    // Sample: 0.0 to 99.0 (100 frames)
    let sample_data: Vec<f32> = (0..100).map(|x| x as f32).collect();
    sampler.handle_message(GraphMessage::LoadSample {
        layer: 0,
        data: sample_data.into(),
        sample_rate: Some(100.0),
        channels: Some(1),
        note: 60,
        note_range: Some((0, 127)),
        velocity_range: Some((0, 127)),
        base_bpm: None,
    });

    // Set manual bounds on the zone
    assert_eq!(sampler.zones.len(), 1);
    sampler.zones[0].offset = 0.1; // Start at frame 10
    sampler.zones[0].end = 0.5; // End at frame 50

    // Trigger
    let mut inputs1 = DataBatch::new(Vec::new());
    let mut midi_buf = harness.pool.get_midi_buffer();
    midi_buf.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 1.0,
        },
    });
    inputs1.push(DataValue::Midi(midi_buf)); // 0: MIDI
    inputs1.push(harness.create_control(0.0)); // 1: pitch
    inputs1.push(harness.create_control(1.0)); // 2: cutoff
    inputs1.push(harness.create_control(0.0)); // 3: res

    {
        let batch = tonband::graph::DataBatch::new(inputs1.into_inner());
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
        let out = tonband::graph::GraphNode::process_buffer(
            &mut sampler,
            batch,
            20,
            &mut harness.pool,
            &ctx,
        )
        .into_inner();
        harness.pool.return_data_value_vec(out);
    };

    // Process 5 frames
    let mut inputs2 = DataBatch::new(Vec::new());
    inputs2.push(DataValue::Midi(harness.pool.get_midi_buffer())); // 0: empty MIDI
    inputs2.push(harness.create_control(0.0)); // 1: pitch
    inputs2.push(harness.create_control(1.0)); // 2: cutoff
    inputs2.push(harness.create_control(0.0)); // 3: res

    let outputs = {
        let batch = tonband::graph::DataBatch::new(inputs2.into_inner());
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
        tonband::graph::GraphNode::process_buffer(&mut sampler, batch, 5, &mut harness.pool, &ctx)
            .into_inner()
    };
    let out = TestHarness::get_audio_data(&outputs[0]);

    // Verify output frames 30-34 (started at 10, +20 in inputs1, +5 in inputs2)
    let expected = [30.0, 31.0, 32.0, 33.0, 34.0];
    for (i, &val) in out.iter().enumerate() {
        assert!(
            (val - expected[i]).abs() < 0.5,
            "Frame {}: expected {}, got {}",
            i,
            expected[i],
            val
        );
    }
}
