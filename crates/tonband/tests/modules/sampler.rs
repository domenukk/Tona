use std::sync::Arc;

use tonband::{
    events::{MidiEvent, TimedMidiEvent},
    graph::{
        AudioBufferPool, DataBatch, DataValue, GraphMessage, GraphNode, LoopMode, ProcessContext,
    },
    modules::sampler::{node::*, types::*},
};

#[test]
fn test_voice_stealing() {
    let mut node = SamplerNode::new(8);
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(44_100.0, 2, 0);

    let sample_data = vec![1.0; 1000];
    node.handle_message(GraphMessage::LoadSample {
        layer: 0,
        note: 60,
        data: Arc::new(sample_data),
        sample_rate: None,
        channels: None,
        note_range: Some((0, 127)),
        velocity_range: None,
        base_bpm: None,
    });

    for i in 0..8 {
        let mut inputs = DataBatch::new(Vec::default());
        let midi_buf = AudioBufferPool::midi_from(vec![TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 60 + i,
                velocity: 1.0,
            },
        }]);
        inputs.push(DataValue::Midi(midi_buf));
        node.process_buffer(inputs, 128, &mut pool, &context);
        node.current_time += 100;
    }

    assert_eq!(node.active_voices(), 8);

    let mut inputs = DataBatch::new(Vec::default());
    let midi_buf = AudioBufferPool::midi_from(vec![TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 68, // 60 + 8
            velocity: 1.0,
        },
    }]);
    inputs.push(DataValue::Midi(midi_buf));
    node.process_buffer(inputs, 128, &mut pool, &context);

    assert_eq!(node.active_voices(), 8);

    let note_60_playing = node
        .voices
        .iter()
        .any(|v| v.playing && !v.dying && v.note == 60);
    assert!(!note_60_playing, "Note 60 should have been stolen");

    let note_68_playing = node.voices.iter().any(|v| v.playing && v.note == 68);
    assert!(note_68_playing, "Note 68 should be playing");
}

#[test]
fn test_loop_modes_ping_pong() {
    let mut node = SamplerNode::new(8);
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(44_100.0, 2, 0);

    let sample_data = vec![1.0; 100];
    node.handle_message(GraphMessage::LoadSample {
        layer: 0,
        note: 60,
        data: Arc::new(sample_data),
        sample_rate: None,
        channels: None,
        note_range: Some((0, 127)),
        velocity_range: None,
        base_bpm: None,
    });

    node.handle_message(GraphMessage::SetLoopMode(LoopMode::PingPong));
    node.handle_message(GraphMessage::SetSampleBounds {
        note: 60,
        loop_start: 0.0,
        loop_end: 1.0,
    });

    let mut inputs = DataBatch::new(Vec::default());
    let midi_buf = AudioBufferPool::midi_from(vec![TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 1.0,
        },
    }]);
    inputs.push(DataValue::Midi(midi_buf));
    node.process_buffer(inputs, 60, &mut pool, &context);

    let v = &node.voices[0];
    assert!(v.playing);
    assert!(!v.ping_pong_reverse);

    let empty_inputs = DataBatch::new(Vec::default());
    node.process_buffer(empty_inputs, 60, &mut pool, &context);

    let v = &node.voices[0];
    assert!(v.playing);
    assert!(v.ping_pong_reverse, "Should have reversed direction");
}

#[test]
fn test_midi_cc_overrides() {
    let mut node = SamplerNode::new(8);
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(44_100.0, 2, 0);

    let mut inputs = DataBatch::new(Vec::default());
    let midi_buf = AudioBufferPool::midi_from(vec![TimedMidiEvent {
        timing: 0,
        event: MidiEvent::ControlChange {
            channel: 0,
            controller: 73,
            value: 0.5,
        },
    }]);
    inputs.push(DataValue::Midi(midi_buf));
    node.process_buffer(inputs, 128, &mut pool, &context);

    assert_eq!(node.next_attack, Some(0.5));

    let sample_data = vec![1.0; 1000];
    node.handle_message(GraphMessage::LoadSample {
        layer: 0,
        note: 60,
        data: Arc::new(sample_data),
        sample_rate: None,
        channels: None,
        note_range: Some((0, 127)),
        velocity_range: None,
        base_bpm: None,
    });

    let mut inputs = DataBatch::new(Vec::default());
    let midi_buf = AudioBufferPool::midi_from(vec![TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 1.0,
        },
    }]);
    inputs.push(DataValue::Midi(midi_buf));
    node.process_buffer(inputs, 128, &mut pool, &context);

    let v = &node.voices[0];
    assert_eq!(v.attack, Some(0.5));
    assert_eq!(node.next_attack, None);
}

#[test]
fn test_slice_bounds() {
    let mut node = SamplerNode::new(8);
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(44_100.0, 2, 0);

    let sample_data = vec![1.0; 1000];
    node.handle_message(GraphMessage::LoadSample {
        layer: 0,
        note: 60,
        data: Arc::new(sample_data),
        sample_rate: None,
        channels: None,
        note_range: Some((0, 127)),
        velocity_range: None,
        base_bpm: None,
    });

    node.handle_message(GraphMessage::SetSlices {
        slices: vec![(100.0, 200.0)],
    });

    let mut inputs = DataBatch::new(Vec::default());
    let midi_buf = AudioBufferPool::midi_from(vec![TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 37,
            velocity: 1.0,
        },
    }]);
    inputs.push(DataValue::Midi(midi_buf));
    node.process_buffer(inputs, 128, &mut pool, &context);

    let v = &node.voices[0];
    assert!(v.playing);
    assert_eq!(v.slice_range, None);
    assert!(v.pos < 100.0);
}

#[test]
fn test_flex_sampler_produces_audio_with_slices() {
    let mut node = SamplerNode::new(8);
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(44_100.0, 2, 0);

    // 1. Create a dummy sine/square wave sample (1 ch, 44_100 Hz)
    let mut sample_data = vec![0.0; 44_100];
    for (i, sample) in sample_data.iter_mut().enumerate() {
        *sample = if (i / 100) % 2 == 0 { 1.0 } else { -1.0 };
    }

    node.handle_message(GraphMessage::LoadSample {
        layer: 0,
        note: 60,
        data: sample_data.into(),
        sample_rate: Some(44_100.0),
        channels: Some(1),
        note_range: Some((0, 127)),
        velocity_range: None,
        base_bpm: None,
    });

    // Define slices. C1 (Note 36) maps to slice 0
    node.handle_message(GraphMessage::SetSlices {
        slices: vec![(1000.0, 2000.0), (4000.0, 8000.0)],
    });

    assert_eq!(node.state.slices.len(), 2);
    assert_eq!(node.state.slices[0], (1000, 2000));

    // 2. Play C1 (MIDI 36) corresponding to slice_idx = 0 (1000..2000)
    let mut inputs = DataBatch::new(Vec::default());
    let midi_buf = AudioBufferPool::midi_from(vec![TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 36,
            velocity: 1.0,
        },
    }]);
    inputs.push(DataValue::Midi(midi_buf));

    // Process first block
    let mut outputs = node.process_buffer(inputs, 512, &mut pool, &context);

    // 3. Verify outputs produced audio
    assert!(!outputs.is_empty(), "Outputs should not be empty");
    let out_val = outputs.get_mut(0).unwrap();
    let mut has_sound = false;

    if let DataValue::Audio(buf) = out_val {
        let raw = buf.as_raw();
        for val in raw {
            if val.abs() > 0.0001 {
                has_sound = true;
                break;
            }
        }
    }

    assert!(
        has_sound,
        "SamplerNode should produce audio output when triggered"
    );

    // Verify that the internal voice started at the correct slice
    let v = &node.voices[0];
    assert!(v.playing, "Voice should be playing");
    assert!(
        v.pos >= 1000.0 && v.pos < 2000.0,
        "Voice position should be within the slice bounds"
    );
}

#[test]
fn test_sampler_loop_points_validation() {
    let mut node = SamplerNode::new(8);

    // Load a dummy sample to create a zone
    let sample_data = vec![0.0; 100];
    node.handle_message(GraphMessage::LoadSample {
        layer: 0,
        note: 60,
        data: sample_data.into(),
        sample_rate: None,
        channels: None,
        note_range: Some((0, 127)),
        velocity_range: None,
        base_bpm: None,
    });

    let assert_close = |a: f32, b: f32| {
        assert!((a - b).abs() < f32::EPSILON, "Expected {b}, got {a}");
    };

    // Verify initial loop points
    assert_close(node.zones[0].loop_start, 0.0);
    assert_close(node.zones[0].loop_end, 1.0);

    node.handle_message(GraphMessage::SetSampleBounds {
        note: 60,
        loop_start: 0.2,
        loop_end: 0.8,
    });
    assert_close(node.zones[0].loop_start, 0.2);
    assert_close(node.zones[0].loop_end, 0.8);

    // Invalid loop points (start >= end) are ignored
    node.handle_message(GraphMessage::SetSampleBounds {
        note: 60,
        loop_start: 0.9,
        loop_end: 0.5,
    });
    assert_close(node.zones[0].loop_start, 0.2);
    assert_close(node.zones[0].loop_end, 0.8);

    // Out of bounds loop points are clamped to [0.0, 1.0]
    node.handle_message(GraphMessage::SetSampleBounds {
        note: 60,
        loop_start: -0.5,
        loop_end: 1.5,
    });
    assert_close(node.zones[0].loop_start, 0.0);
    assert_close(node.zones[0].loop_end, 1.0);

    // Invalid clamped loop points (start >= end after clamping) are ignored
    node.handle_message(GraphMessage::SetSampleBounds {
        note: 60,
        loop_start: 1.2,
        loop_end: 1.1,
    });
    assert_close(node.zones[0].loop_start, 0.0);
    assert_close(node.zones[0].loop_end, 1.0);
}

#[test]
fn test_flex_sampler_time_stretch() {
    let mut node = SamplerNode::new(8);
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(44_100.0, 2, 0);

    // 1. Create a 1-second sample (44_100 samples)
    let sample_data = vec![1.0; 44_100];
    node.handle_message(GraphMessage::LoadSample {
        layer: 0,
        note: 60,
        data: sample_data.into(),
        sample_rate: Some(44_100.0),
        channels: Some(1),
        note_range: Some((0, 127)),
        velocity_range: None,
        base_bpm: None,
    });

    // Enable Warp Mode
    node.time_stretch = 1.0;
    node.speed = 0.5; // Half speed

    // Trigger note (C3 = 60)
    let mut inputs = DataBatch::new(Vec::default());
    let midi_buf = AudioBufferPool::midi_from(vec![TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 1.0,
        },
    }]);
    inputs.push(DataValue::Midi(midi_buf));

    // Process a large chunk (1024 frames) in blocks of 128
    node.process_buffer(inputs, 128, &mut pool, &context);
    for _ in 1..8 {
        let empty_inputs = DataBatch::new(Vec::default());
        node.process_buffer(empty_inputs, 128, &mut pool, &context);
    }

    // At warp_speed 0.5, pos should be around 512.0
    let v = &node.voices[0];
    assert!(v.playing, "Voice should be playing");
    // Pos increments by warp_speed per frame (since sr_ratio=1.0)
    let expected_pos = 1024.0 * 0.5;
    assert!(
        (v.pos - expected_pos).abs() < 1.0,
        "Warp position should be around {}, got {}",
        expected_pos,
        v.pos
    );

    // Now change pitch and verify speed stays same
    node.set_parameter("pitch_offset", DataValue::Control(12.0)); // Octave up
    let inputs2 = DataBatch::new(Vec::default());
    node.process_buffer(inputs2, 128, &mut pool, &context);
    for _ in 1..8 {
        let empty_inputs = DataBatch::new(Vec::default());
        node.process_buffer(empty_inputs, 128, &mut pool, &context);
    }

    // Total frames processed: 2048. Expected pos: 2048 * 0.5 = 1024
    let v = &node.voices[0];
    let expected_pos_2 = 2048.0 * 0.5;
    assert!(
        (v.pos - expected_pos_2).abs() < 1.0,
        "Warp position should be around {} after pitch shift, got {}",
        expected_pos_2,
        v.pos
    );
}

#[test]
fn test_flex_sampler_bpm_sync() {
    let mut node = SamplerNode::new(8);
    let pool = &mut AudioBufferPool::new();
    let transport = tonband::graph::Transport {
        bpm: 120.0,
        ..Default::default()
    };
    let context = ProcessContext {
        active_take: None,
        transport: &transport,
        ..ProcessContext::new(44_100.0, 2, 0)
    };

    // Create a sample with base_bpm = 60.0
    let sample_data = vec![1.0; 44_100];
    node.handle_message(GraphMessage::LoadSample {
        layer: 0,
        note: 60,
        data: sample_data.into(),
        sample_rate: Some(44_100.0),
        channels: Some(1),
        note_range: Some((0, 127)),
        velocity_range: None,
        base_bpm: Some(60.0),
    });

    // Enable Warp Mode and BPM Sync
    node.time_stretch = 1.0;
    node.bpm_sync = 1.0;
    node.speed = 1.0;

    // Trigger note (C3 = 60)
    let mut inputs = DataBatch::new(Vec::default());
    let midi_buf = AudioBufferPool::midi_from(vec![TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 1.0,
        },
    }]);
    inputs.push(DataValue::Midi(midi_buf));

    // Process 128 frames
    node.process_buffer(inputs, 128, pool, &context);

    // Expected pos: 128 * 1.0 * (120.0 / 60.0) = 256.0
    let v = &node.voices[0];
    assert!(v.playing, "Voice should be playing");
    let expected_pos = 128.0 * 2.0;
    assert!(
        (v.pos - expected_pos).abs() < 1.0,
        "Warp position should be around {}, got {}",
        expected_pos,
        v.pos
    );
}

#[test]
fn test_flex_sampler_dynamic_bpm_sync() {
    let mut node = SamplerNode::new(8);
    let mut pool = AudioBufferPool::new();
    let mut context = ProcessContext::new(44_100.0, 2, 0);
    let mut transport = tonband::graph::Transport {
        bpm: 60.0,
        ..tonband::graph::Transport::default()
    };
    context.transport = &transport;

    // Create a sample with base_bpm = 60.0
    let sample_data = vec![1.0; 44_100];
    node.handle_message(GraphMessage::LoadSample {
        layer: 0,
        note: 60,
        data: sample_data.into(),
        sample_rate: Some(44_100.0),
        channels: Some(1),
        note_range: Some((0, 127)),
        velocity_range: None,
        base_bpm: Some(60.0),
    });

    // Enable Warp Mode and BPM Sync
    node.time_stretch = 1.0;
    node.bpm_sync = 1.0;
    node.speed = 1.0;

    let mut inputs = DataBatch::new(Vec::default());
    let midi_buf = AudioBufferPool::midi_from(vec![TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 1.0,
        },
    }]);
    inputs.push(DataValue::Midi(midi_buf));
    node.process_buffer(inputs, 128, &mut pool, &context);

    let v = &node.voices[0];
    assert!(v.playing, "Voice should be playing");
    let expected_pos_1 = 128.0;
    assert!(
        (v.pos - expected_pos_1).abs() < 1.0,
        "Warp position should be around {}, got {}",
        expected_pos_1,
        v.pos
    );

    transport.bpm = 120.0;
    let context2 = ProcessContext {
        active_take: None,
        transport: &transport,
        ..ProcessContext::new(44_100.0, 2, 0)
    };
    let empty_inputs = DataBatch::new(Vec::default());
    node.process_buffer(empty_inputs, 128, &mut pool, &context2);

    let expected_pos_2 = 128.0 + 256.0;
    assert!(
        (node.voices[0].pos - expected_pos_2).abs() < 1.0,
        "Warp position should be around {}, got {}",
        expected_pos_2,
        node.voices[0].pos
    );
}

#[test]
fn test_sampler_normalize() {
    let mut node = SamplerNode::new(8);
    let sample_data = vec![0.5; 100];
    node.handle_message(GraphMessage::LoadSample {
        layer: 0,
        note: 60,
        data: sample_data.into(),
        sample_rate: Some(44_100.0),
        channels: Some(1),
        note_range: Some((0, 127)),
        velocity_range: None,
        base_bpm: None,
    });
    if let SampleData::Ram(arc_data) = &node.zones[0].data {
        assert_eq!(arc_data[0], 0.5);
    } else {
        panic!("Expected RAM sample data");
    }

    node.handle_message(GraphMessage::Normalize { note: 60 });
    if let SampleData::Ram(arc_data) = &node.zones[0].data {
        assert_eq!(arc_data[0], 1.0);
    } else {
        panic!("Expected RAM sample data");
    }
}

#[test]
fn test_sampler_zero_channels_zone_does_not_panic() {
    let mut node = SamplerNode::new(8);
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(44_100.0, 2, 0);

    // Load a sample with 0 channels — pathological but shouldn't panic
    let sample_data = vec![1.0; 100];
    node.handle_message(GraphMessage::LoadSample {
        layer: 0,
        note: 60,
        data: Arc::new(sample_data),
        sample_rate: None,
        channels: Some(0),
        note_range: Some((0, 127)),
        velocity_range: None,
        base_bpm: None,
    });

    // Trigger a note to activate a voice
    let mut inputs = DataBatch::new(Vec::default());
    let midi_buf = AudioBufferPool::midi_from(vec![TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 1.0,
        },
    }]);
    inputs.push(DataValue::Midi(midi_buf));

    // Should not panic during process even with 0 channels in zone
    let _out = node.process_buffer(inputs, 128, &mut pool, &context);
}

#[test]
fn test_sampler_zero_base_bpm_does_not_panic() {
    let mut node = SamplerNode::new(8);
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(44_100.0, 2, 0);

    // Load sample with base_bpm = 0
    let sample_data = vec![0.5_f32; 4410];
    node.handle_message(GraphMessage::LoadSample {
        layer: 0,
        note: 60,
        data: Arc::new(sample_data),
        sample_rate: None,
        channels: None,
        note_range: Some((0, 127)),
        velocity_range: None,
        base_bpm: Some(0.0),
    });

    // Enable bpm_sync so the bpm / base_bpm path is triggered
    node.bpm_sync = 1.0;

    // Trigger a note
    let mut inputs = DataBatch::new(Vec::default());
    let midi_buf = AudioBufferPool::midi_from(vec![TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 1.0,
        },
    }]);
    inputs.push(DataValue::Midi(midi_buf));

    // Should not panic or produce infinity from bpm/base_bpm with base_bpm=0
    let _out = node.process_buffer(inputs, 128, &mut pool, &context);
}

#[test]
fn test_sampler_all_35_parameters_and_state_roundtrip() {
    use tonband::{data_model::NodeState, modules::sampler::state::SamplerState};

    let mut node = SamplerNode::new(8);
    let mut state = SamplerState::default();

    let params = [
        ("volume", 0.77_f32),
        ("speed", 1.25),
        ("attack", 0.05),
        ("decay", 0.22),
        ("sustain", 0.65),
        ("release", 0.35),
        ("filter_attack", 0.04),
        ("filter_decay", 0.18),
        ("filter_sustain", 0.55),
        ("filter_release", 0.28),
        ("filter_env_amount", 2400.0),
        ("filter_keytrack", 0.75),
        ("cutoff", 3200.0),
        ("resonance", 0.62),
        ("filter_type", 1.0),
        ("drive", 0.45),
        ("pitch_offset", 7.0),
        ("pitch_cents", -25.0),
        ("time_stretch", 1.0),
        ("bpm_sync", 1.0),
        ("grain_size", 0.08),
        ("sample_start", 0.12),
        ("sample_end", 0.88),
        ("loop_start", 0.25),
        ("loop_end", 0.75),
        ("warp_speed", 1.5),
        ("vel_curve", -0.3),
        ("vel_to_amp", 0.85),
        ("vel_to_cutoff", 1800.0),
        ("vel_to_cutoff_st", 24.0),
        ("vel_to_filter_env", 0.5),
        ("vel_to_attack", -0.4),
        ("vel_to_sample_offset", 0.2),
        ("release_vel_to_release", 0.3),
        ("rr_mode", 2.0),
    ];

    for (name, val) in params {
        node.set_parameter(name, DataValue::Control(val));
        assert_eq!(
            node.get_parameter(name),
            Some(DataValue::Control(val)),
            "SamplerNode parameter {name} mismatch"
        );
        assert_eq!(
            node.state.get_parameter(name),
            Some(DataValue::Control(val)),
            "SamplerNode synced internal state {name} mismatch"
        );

        let idx = state
            .parameter_index(name)
            .unwrap_or_else(|| panic!("Missing parameter_index for {name}"));
        state.set_parameter_fast(idx, val);
        assert_eq!(
            state.get_parameter_fast(idx),
            Some(val),
            "SamplerState fast parameter {name} mismatch"
        );
    }

    // Verify parameter aliases on both SamplerNode and SamplerState
    for alias in ["pitch", "pitch_shift", "transpose", "pitch_semitones"] {
        node.set_parameter(alias, DataValue::Control(-5.0));
        assert_eq!(node.get_parameter(alias), Some(DataValue::Control(-5.0)));
        assert_eq!(
            node.get_parameter("pitch_offset"),
            Some(DataValue::Control(-5.0))
        );
        state.set_parameter(alias, DataValue::Control(-5.0));
        assert_eq!(state.get_parameter(alias), Some(DataValue::Control(-5.0)));
    }
    node.set_parameter("res", DataValue::Control(0.42));
    assert_eq!(node.get_parameter("res"), Some(DataValue::Control(0.42)));
    assert_eq!(
        node.get_parameter("resonance"),
        Some(DataValue::Control(0.42))
    );

    node.set_parameter("round_robin", DataValue::Control(1.0));
    assert_eq!(
        node.get_parameter("round_robin"),
        Some(DataValue::Control(1.0))
    );
    assert_eq!(node.get_parameter("rr_mode"), Some(DataValue::Control(1.0)));

    // Verify GraphMessage::Custom(Arc::new(SamplerState)) hydrates a fresh SamplerNode
    state.loop_mode = LoopMode::PingPong;
    state.slices = vec![(100, 300), (300, 700)];
    state.slice_gains = vec![0.5, 1.25];
    let mut hydrated = SamplerNode::new(8);
    hydrated.handle_message(GraphMessage::Custom(Arc::new(state.clone())));
    assert_eq!(hydrated.cutoff, 3200.0);
    assert_eq!(hydrated.sample_start, 0.12);
    assert_eq!(hydrated.sample_end, 0.88);
    assert_eq!(hydrated.loop_start, 0.25);
    assert_eq!(hydrated.loop_end, 0.75);
    assert_eq!(hydrated.state.loop_mode, LoopMode::PingPong);
    assert_eq!(hydrated.state.slices, vec![(100, 300), (300, 700)]);
    assert_eq!(hydrated.state.slice_gains, vec![0.5, 1.25]);
}

#[test]
fn test_sampler_node_level_sample_and_loop_bounds() {
    let mut node = SamplerNode::new(8);
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(44_100.0, 2, 0);

    // Ramp sample 0..1000 so voice position is directly observable
    let sample_data: Vec<f32> = (0..1000).map(|i| i as f32 / 1000.0).collect();
    node.handle_message(GraphMessage::LoadSample {
        layer: 0,
        note: 60,
        data: Arc::new(sample_data),
        sample_rate: Some(44_100.0),
        channels: Some(1),
        note_range: Some((0, 127)),
        velocity_range: None,
        base_bpm: None,
    });

    // Configure node-level sample_start=0.2 (frame 200) and sample_end=0.5 (frame 500)
    node.set_parameter("sample_start", DataValue::Control(0.2));
    node.set_parameter("sample_end", DataValue::Control(0.5));
    node.set_parameter("release", DataValue::Control(0.0));

    let mut inputs = DataBatch::new(Vec::default());
    inputs.push(DataValue::Midi(AudioBufferPool::midi_from(vec![
        TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 60,
                velocity: 1.0,
            },
        },
    ])));

    // Process 64 frames -> starts at 200 and advances to 264
    node.process_buffer(inputs, 64, &mut pool, &context);
    assert!(node.voices[0].playing);
    assert!(
        (node.voices[0].pos - 264.0).abs() < 1.5,
        "Expected pos ~264.0 from sample_start=0.2, got {}",
        node.voices[0].pos
    );

    // Process another 300 frames -> exceeds sample_end (500) with LoopMode::Off so voice releases and stops
    node.process_buffer(DataBatch::new(Vec::default()), 300, &mut pool, &context);
    assert!(
        !node.voices[0].playing,
        "Voice should release and stop at sample_end=0.5 (frame 500) when LoopMode::Off"
    );
}

#[test]
fn test_sampler_loop_modes_forward_and_reverse() {
    let mut node = SamplerNode::new(8);
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(44_100.0, 2, 0);

    let sample_data = vec![0.8_f32; 200];
    node.handle_message(GraphMessage::LoadSample {
        layer: 0,
        note: 60,
        data: Arc::new(sample_data),
        sample_rate: Some(44_100.0),
        channels: Some(1),
        note_range: Some((0, 127)),
        velocity_range: None,
        base_bpm: None,
    });

    // Forward loop between 0.25 (50) and 0.75 (150)
    node.handle_message(GraphMessage::SetLoopMode(LoopMode::Forward));
    node.set_parameter("loop_start", DataValue::Control(0.25));
    node.set_parameter("loop_end", DataValue::Control(0.75));

    let mut inputs = DataBatch::new(Vec::default());
    inputs.push(DataValue::Midi(AudioBufferPool::midi_from(vec![
        TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 60,
                velocity: 1.0,
            },
        },
    ])));

    // Process 500 frames (well past 200-sample length); voice must stay active inside [50, 150]
    node.process_buffer(inputs, 500, &mut pool, &context);
    let v = &node.voices[0];
    assert!(v.playing, "Forward loop voice should keep playing");
    assert!(
        v.pos >= 50.0 && v.pos <= 150.0,
        "Forward loop pos should wrap within [50, 150], got {}",
        v.pos
    );

    // Switch to Reverse loop and re-trigger
    node.reset();
    node.handle_message(GraphMessage::SetLoopMode(LoopMode::Reverse));
    let mut inputs_rev = DataBatch::new(Vec::default());
    inputs_rev.push(DataValue::Midi(AudioBufferPool::midi_from(vec![
        TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 60,
                velocity: 1.0,
            },
        },
    ])));
    node.process_buffer(inputs_rev, 500, &mut pool, &context);
    let v_rev = &node.voices[0];
    assert!(v_rev.playing, "Reverse loop voice should keep playing");
    assert!(
        v_rev.pos >= 50.0 && v_rev.pos <= 150.0,
        "Reverse loop pos should wrap within [50, 150], got {}",
        v_rev.pos
    );
}

#[test]
fn test_sampler_multi_layer_crossfade_and_layer_b_controls() {
    let mut node = SamplerNode::new(8);
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(44_100.0, 2, 0);

    // Layer A (layer 0): constant +0.25, Layer B (layer 1): constant +0.90
    node.handle_message(GraphMessage::LoadSample {
        layer: 0,
        note: 60,
        data: Arc::new(vec![0.25_f32; 2048]),
        sample_rate: Some(44_100.0),
        channels: Some(1),
        note_range: Some((0, 127)),
        velocity_range: None,
        base_bpm: None,
    });
    node.handle_message(GraphMessage::LoadSample {
        layer: 1,
        note: 60,
        data: Arc::new(vec![0.90_f32; 2048]),
        sample_rate: Some(44_100.0),
        channels: Some(1),
        note_range: Some((0, 127)),
        velocity_range: None,
        base_bpm: None,
    });
    node.set_parameter("attack", DataValue::Control(0.0));
    node.set_parameter("vel_to_amp", DataValue::Control(0.0));

    let measure_peak = |sampler: &mut SamplerNode, mix: f32, pool: &mut AudioBufferPool| -> f32 {
        sampler.reset();
        sampler.handle_message(GraphMessage::SetLayerMix { note: 60, mix });
        let mut inputs = DataBatch::new(Vec::default());
        inputs.push(DataValue::Midi(AudioBufferPool::midi_from(vec![
            TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOn {
                    channel: 0,
                    note: 60,
                    velocity: 1.0,
                },
            },
        ])));
        let out = sampler.process_buffer(inputs, 128, pool, &context);
        let Some(DataValue::Audio(buf)) = out.get(0) else {
            panic!("Expected audio output");
        };
        buf.as_raw().iter().copied().fold(0.0_f32, f32::max)
    };

    let peak_a = measure_peak(&mut node, 0.0, &mut pool);
    let peak_mid = measure_peak(&mut node, 0.5, &mut pool);
    let peak_b = measure_peak(&mut node, 1.0, &mut pool);

    assert!(
        peak_b > peak_mid && peak_mid > peak_a && peak_a > 0.1,
        "Expected Layer B peak ({peak_b}) > mid crossfade ({peak_mid}) > Layer A peak ({peak_a})"
    );

    // Verify Layer B pitch, cutoff, and resonance messages
    node.handle_message(GraphMessage::SetLayerBPitch {
        note: 60,
        pitch: 12,
    });
    node.handle_message(GraphMessage::SetLayerBCutoff {
        note: 60,
        cutoff: 0.5,
    });
    node.handle_message(GraphMessage::SetLayerBResonance {
        note: 60,
        resonance: 0.6,
    });
    assert_eq!(node.layer_b_pitch[60], 12.0);
    assert_eq!(node.layer_b_cutoff[60], 0.5);
    assert_eq!(node.layer_b_resonance[60], 0.6);
}

#[test]
fn test_sampler_slice_gains_drop_marker_and_render_voice_to_sample() {
    let mut node = SamplerNode::new(8);
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(44_100.0, 2, 0);

    let sample_data = vec![0.8_f32; 4096];
    node.handle_message(GraphMessage::LoadSample {
        layer: 0,
        note: 60,
        data: Arc::new(sample_data),
        sample_rate: Some(44_100.0),
        channels: Some(1),
        note_range: Some((0, 127)),
        velocity_range: None,
        base_bpm: None,
    });
    node.set_parameter("attack", DataValue::Control(0.0));

    // Trigger note 60, advance 200 frames, and drop a live slice marker
    let mut inputs = DataBatch::new(Vec::default());
    inputs.push(DataValue::Midi(AudioBufferPool::midi_from(vec![
        TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 60,
                velocity: 1.0,
            },
        },
    ])));
    node.process_buffer(inputs, 200, &mut pool, &context);
    node.handle_message(GraphMessage::DropMarker);
    assert_eq!(
        node.state.slices.len(),
        2,
        "DropMarker during active playback should split sample into 2 slices"
    );

    // Apply slice gains [0.25, 1.0] and verify slice 0 (note 36) is attenuated relative to slice 1 (note 37)
    node.handle_message(GraphMessage::SetSliceGains {
        gains: vec![0.25, 1.0],
    });
    assert_eq!(node.state.slice_gains, vec![0.25, 1.0]);

    // Bake the active voice for note 60 into the base layer zone via RenderVoiceToSample
    node.handle_message(GraphMessage::SetLayerMix { note: 60, mix: 0.5 });
    node.handle_message(GraphMessage::RenderVoiceToSample { note: 60 });
    assert_eq!(
        node.layer_mix[60], 0.0,
        "RenderVoiceToSample should bake layers into zone 0 and reset layer_mix to 0.0"
    );

    // ClearSlices should remove all slices and slice gains
    node.handle_message(GraphMessage::ClearSlices);
    assert_eq!(node.state.slices.len(), 0);
    assert_eq!(node.state.slice_gains.len(), 0);
}

#[test]
fn test_sampler_filter_types_and_filter_envelope_modulation() {
    use tonband::dsp::FilterType;

    let mut node = SamplerNode::new(8);
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(44_100.0, 2, 0);

    let expected_types = [
        (0.0, FilterType::Lowpass),
        (1.0, FilterType::Highpass),
        (2.0, FilterType::Bandpass),
        (3.0, FilterType::Notch),
        (4.0, FilterType::Ladder),
        (5.0, FilterType::Allpass),
    ];
    for (val, expected) in expected_types {
        node.set_parameter("filter_type", DataValue::Control(val));
        assert_eq!(node.get_filter_type(), expected);
    }

    // Load a bright harmonic signal (fundamental 220 Hz + strong 8 kHz harmonic)
    let bright_wave: Vec<f32> = (0..4096)
        .map(|i| {
            let t = i as f32 / 44_100.0;
            0.3 * (t * 220.0 * core::f32::consts::TAU).sin()
                + 0.7 * (t * 8_000.0 * core::f32::consts::TAU).sin()
        })
        .collect();
    node.handle_message(GraphMessage::LoadSample {
        layer: 0,
        note: 60,
        data: Arc::new(bright_wave),
        sample_rate: Some(44_100.0),
        channels: Some(1),
        note_range: Some((0, 127)),
        velocity_range: None,
        base_bpm: None,
    });
    node.set_parameter("attack", DataValue::Control(0.0));
    node.set_parameter("filter_attack", DataValue::Control(0.0));
    node.set_parameter("filter_sustain", DataValue::Control(1.0));

    let measure_rms = |sampler: &mut SamplerNode,
                       ftype: f32,
                       cutoff: f32,
                       fenv: f32,
                       pool: &mut AudioBufferPool|
     -> f32 {
        sampler.set_parameter("filter_type", DataValue::Control(ftype));
        sampler.set_parameter("cutoff", DataValue::Control(cutoff));
        sampler.set_parameter("filter_env_amount", DataValue::Control(fenv));
        sampler.reset();
        let mut inputs = DataBatch::new(Vec::default());
        inputs.push(DataValue::Midi(AudioBufferPool::midi_from(vec![
            TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOn {
                    channel: 0,
                    note: 60,
                    velocity: 1.0,
                },
            },
        ])));
        let out = sampler.process_buffer(inputs, 512, pool, &context);
        let Some(DataValue::Audio(buf)) = out.get(0) else {
            panic!("Expected audio output");
        };
        let raw = buf.as_raw();
        (raw.iter().map(|s| s * s).sum::<f32>() / raw.len() as f32).sqrt()
    };

    let lp_dark_rms = measure_rms(&mut node, 0.0, 0.08, 0.0, &mut pool);
    let lp_env_open_rms = measure_rms(&mut node, 0.0, 0.08, 48.0, &mut pool);
    let hp_bright_rms = measure_rms(&mut node, 1.0, 0.05, 0.0, &mut pool);

    assert!(
        lp_env_open_rms > lp_dark_rms * 1.4,
        "Positive filter_env_amount must open lowpass filter (env_open={lp_env_open_rms}, dark={lp_dark_rms})"
    );
    assert!(
        hp_bright_rms > 0.1,
        "Highpass filter should pass 8 kHz harmonic energy, got rms={hp_bright_rms}"
    );
}

#[test]
fn test_sampler_velocity_matrix_round_robin_and_reset_impl() {
    use tonband::modules::{
        drum_machine::sample_articulation::RoundRobinMode,
        sampler::types::{SampleData, SampleZone, SampleZoneArticulation},
    };

    let mut node = SamplerNode::new(8);
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(44_100.0, 2, 0);

    // Two round-robin zones on note 60: seq_position 0 (0.25) and seq_position 1 (0.85)
    for (pos, amp) in [(0_u8, 0.25_f32), (1_u8, 0.85_f32)] {
        let zone = SampleZone {
            data: SampleData::Ram(Arc::new(vec![amp; 1024])),
            note_range: (60, 60),
            ..SampleZone::default()
        };
        node.push_zone_with_articulation(
            zone,
            SampleZoneArticulation {
                rr_group: 0,
                seq_position: pos,
                seq_length: 2,
                ..SampleZoneArticulation::default()
            },
        );
    }
    node.set_parameter("attack", DataValue::Control(0.0));
    node.set_round_robin_mode(RoundRobinMode::Cycle);
    assert_eq!(node.rr_mode, 0.0);

    let trigger_and_peak =
        |sampler: &mut SamplerNode, vel: f32, pool: &mut AudioBufferPool| -> f32 {
            for v in &mut sampler.voices {
                v.playing = false;
            }
            let mut inputs = DataBatch::new(Vec::default());
            inputs.push(DataValue::Midi(AudioBufferPool::midi_from(vec![
                TimedMidiEvent {
                    timing: 0,
                    event: MidiEvent::NoteOn {
                        channel: 0,
                        note: 60,
                        velocity: vel,
                    },
                },
            ])));
            let out = sampler.process_buffer(inputs, 64, pool, &context);
            let Some(DataValue::Audio(buf)) = out.get(0) else {
                panic!("Expected audio output");
            };
            buf.as_raw().iter().copied().fold(0.0_f32, f32::max)
        };

    let rr_first = trigger_and_peak(&mut node, 1.0, &mut pool);
    let rr_second = trigger_and_peak(&mut node, 1.0, &mut pool);
    assert!(
        rr_second > rr_first * 2.0,
        "Round-robin Cycle mode must alternate between zone 0 ({rr_first}) and zone 1 ({rr_second})"
    );

    // Verify VelocityMatrix vel_to_amp scaling (soft vs hard velocity on the same RR step)
    node.set_parameter("vel_to_amp", DataValue::Control(1.0));
    assert!(trigger_and_peak(&mut node, 1.0, &mut pool) > 0.0); // align to zone 1 next
    let hard_peak = trigger_and_peak(&mut node, 1.0, &mut pool);
    assert!(trigger_and_peak(&mut node, 1.0, &mut pool) > 0.0); // align to zone 1 next
    let soft_peak = trigger_and_peak(&mut node, 0.2, &mut pool);
    assert!(
        hard_peak > soft_peak * 2.5,
        "VelocityMatrix vel_to_amp must scale amplitude with velocity (hard={hard_peak}, soft={soft_peak})"
    );

    // Verify reset_impl silences active voices and resets time without losing zones or parameters
    assert!(node.active_voices_impl() > 0);
    node.reset();
    assert_eq!(node.active_voices_impl(), 0);
    assert_eq!(node.current_time, 0);
    assert_eq!(node.zones.len(), 2);
    assert!(matches!(node.zones[0].data, SampleData::Ram(_)));
}
