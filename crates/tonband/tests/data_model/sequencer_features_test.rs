use tonband::{
    data_model::{NoteEvent, PlaybackDirection, Scale, SequencerData, TrigCondition},
    events::MidiEvent,
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext},
    modules::sequencer::SequencerNode,
};

#[test]
fn test_sequencer_probability() {
    let mut pool = AudioBufferPool::new();
    let mut node = SequencerNode::default();

    let mut data = SequencerData::default();
    data.tracks[0].patterns[0].notes.push(NoteEvent {
        step: 0.0,
        note: 60,
        velocity: 1.0,
        probability: 0.0, // Never fire
        ..Default::default()
    });
    data.tracks[0].patterns[0].notes.push(NoteEvent {
        step: 1.0,
        note: 61,
        velocity: 1.0,
        probability: 1.0, // Always fire
        ..Default::default()
    });
    node.sequence_data = data;
    node.track_count = 1;

    let context = ProcessContext {
        active_take: None,
        parameters: &[],
        param_slices: &tonband::graph::context::EMPTY_PARAM_SLICES,
        hardware_input: None,
        sample_rate: 44_100.0,
        transport: &tonband::graph::Transport {
            bpm: 120.0,
            playing: true,
            ..Default::default()
        },
        ..Default::default()
    };

    // Process first step (Step 0)
    let samples_per_step = (44_100.0 * 60.0 / 120.0) / 4.0;
    let frames = samples_per_step as usize;

    let inputs = DataBatch::new(Vec::default());
    let outputs = node.process_buffer(inputs, frames, &mut pool, &context);

    // Check Step 0 (Probability 0.0)
    if let DataValue::Midi(buf) = &outputs[0] {
        let events = buf.as_vec();
        assert!(
            events.is_empty(),
            "Step 0 should NOT have triggered any notes (prob 0.0)"
        );
    }

    // Process second step (Step 1)
    let inputs = DataBatch::new(Vec::default());
    let outputs = node.process_buffer(inputs, frames, &mut pool, &context);

    // Check Step 1 (Probability 1.0)
    if let DataValue::Midi(buf) = &outputs[0] {
        let events = buf.as_vec();
        assert!(
            !events.is_empty(),
            "Step 1 SHOULD have triggered a note (prob 1.0)"
        );
        assert_eq!(
            events[0].event,
            MidiEvent::NoteOn {
                note: 61,
                velocity: 1.0,
                channel: 1
            }
        );
    }
}

#[test]
fn test_sequencer_ratchet() {
    let mut pool = AudioBufferPool::new();
    let mut node = SequencerNode::default();

    let mut data = SequencerData::default();
    data.tracks[0].patterns[0].notes.push(NoteEvent {
        step: 0.0,
        note: 60,
        velocity: 1.0,
        ratchet: 4, // 4 triggers
        ..Default::default()
    });
    node.sequence_data = data;
    node.track_count = 1;

    let context = ProcessContext {
        active_take: None,
        parameters: &[],
        param_slices: &tonband::graph::context::EMPTY_PARAM_SLICES,
        hardware_input: None,
        sample_rate: 44_100.0,
        transport: &tonband::graph::Transport {
            bpm: 120.0,
            playing: true,
            ..Default::default()
        },
        ..Default::default()
    };

    let samples_per_step = (44_100.0 * 60.0 / 120.0) / 4.0;
    let frames = samples_per_step as usize;

    let inputs = DataBatch::new(Vec::default());
    let outputs = node.process_buffer(inputs, frames, &mut pool, &context);

    if let DataValue::Midi(buf) = &outputs[0] {
        let events = buf.as_vec();
        // Should have 4 NoteOn events
        let note_on_count = events
            .iter()
            .filter(|e| matches!(e.event, MidiEvent::NoteOn { .. }))
            .count();
        assert_eq!(note_on_count, 4, "Should have triggered 4 ratcheted notes");
    }
}

#[test]
fn test_sequencer_directions() {
    let mut pool = AudioBufferPool::new();
    let mut node = SequencerNode::default();

    let mut data = SequencerData::default();
    // Track 0: Forward
    data.tracks[0].patterns[0].playback_direction = PlaybackDirection::Forward;
    data.tracks[0].patterns[0].length = 4;
    // Track 1: Backward
    data.tracks[1].patterns[0].playback_direction = PlaybackDirection::Backward;
    data.tracks[1].patterns[0].length = 4;

    node.sequence_data = data;
    node.track_count = 2;

    let context = ProcessContext {
        active_take: None,
        parameters: &[],
        param_slices: &tonband::graph::context::EMPTY_PARAM_SLICES,
        hardware_input: None,
        sample_rate: 48_000.0,
        transport: &tonband::graph::Transport {
            bpm: 120.0,
            playing: true,
            ..Default::default()
        },
        ..Default::default()
    };

    let samples_per_step = (48_000.0 * 60.0 / 120.0) / 4.0;
    let frames = 1000;

    // Step 0
    let mut t = context.transport.clone();
    t.position_samples = 0;
    let context = ProcessContext {
        active_take: None,
        transport: &t,
        ..context
    };
    let inputs = DataBatch::new(Vec::default());
    node.process_buffer(inputs, 100, &mut pool, &context);
    assert_eq!(node.per_track_step[0], 0);
    assert_eq!(node.per_track_step[1], 3); // Backward start at length-1

    // Step 1
    let mut t = context.transport.clone();
    t.position_samples = samples_per_step as i64;
    let context = ProcessContext {
        active_take: None,
        transport: &t,
        ..context
    };
    node.clock.reset();
    let inputs = DataBatch::new(Vec::default());
    node.process_buffer(inputs, frames, &mut pool, &context);
    assert_eq!(node.per_track_step[0], 1);
    assert_eq!(node.per_track_step[1], 2);
}

#[test]
fn test_sequencer_time_division() {
    let mut pool = AudioBufferPool::new();
    let mut node = SequencerNode::default();

    let mut data = SequencerData::default();
    // Track 0: Half speed
    data.tracks[0].patterns[0].time_division = 0.5;
    data.tracks[0].patterns[0].length = 4;

    node.sequence_data = data;
    node.track_count = 1;

    let context = ProcessContext {
        active_take: None,
        parameters: &[],
        param_slices: &tonband::graph::context::EMPTY_PARAM_SLICES,
        hardware_input: None,
        sample_rate: 48_000.0,
        transport: &tonband::graph::Transport {
            bpm: 120.0,
            playing: true,
            ..Default::default()
        },
        ..Default::default()
    };

    let samples_per_step = (48_000.0 * 60.0 / 120.0) / 4.0;
    let frames = 1000;

    // Abs Step 0
    let mut t = context.transport.clone();
    t.position_samples = 0;
    let context = ProcessContext {
        active_take: None,
        transport: &t,
        ..context
    };
    let inputs = DataBatch::new(Vec::default());
    node.process_buffer(inputs, frames, &mut pool, &context);
    assert_eq!(node.per_track_step[0], 0);

    // Abs Step 1 (Effective Step 0.5 -> still 0)
    let mut t = context.transport.clone();
    t.position_samples = samples_per_step as i64;
    let context = ProcessContext {
        active_take: None,
        transport: &t,
        ..context
    };
    node.clock.reset();
    let inputs = DataBatch::new(Vec::default());
    node.process_buffer(inputs, 100, &mut pool, &context);
    assert_eq!(node.per_track_step[0], 0);

    // Abs Step 2 (Effective Step 1.0 -> 1)
    let mut t = context.transport.clone();
    t.position_samples = (2.0 * samples_per_step) as i64;
    let context = ProcessContext {
        active_take: None,
        transport: &t,
        ..context
    };
    node.clock.reset();
    let inputs = DataBatch::new(Vec::default());
    node.process_buffer(inputs, frames, &mut pool, &context);
    assert_eq!(node.per_track_step[0], 1);
}

#[test]
fn test_sequencer_swing() {
    let mut pool = AudioBufferPool::new();
    let mut node = SequencerNode::default();

    let mut data = SequencerData {
        groove_amount: 1.0,
        ..SequencerData::default()
    };
    // Track 0: Full swing
    data.tracks[0].patterns[0].swing = 1.0;
    data.tracks[0].patterns[0].notes.push(NoteEvent {
        step: 0.0,
        note: 60,
        ..Default::default()
    });
    data.tracks[0].patterns[0].notes.push(NoteEvent {
        step: 1.0, // Should be swung (delayed)
        note: 61,
        ..Default::default()
    });
    node.sequence_data = data;
    node.track_count = 1;

    let context = ProcessContext {
        active_take: None,
        parameters: &[],
        param_slices: &tonband::graph::context::EMPTY_PARAM_SLICES,
        hardware_input: None,
        sample_rate: 44_100.0,
        transport: &tonband::graph::Transport {
            bpm: 120.0,
            playing: true,
            ..Default::default()
        },
        ..Default::default()
    };

    let samples_per_step = (44_100.0 * 60.0 / 120.0) / 4.0;
    let frames = samples_per_step as usize;

    // Process 2 steps in a single block to avoid boundary issues
    let inputs = DataBatch::new(Vec::default());
    let outputs = node.process_buffer(inputs, 2 * frames, &mut pool, &context);
    if let DataValue::Midi(buf) = &outputs[0] {
        let events = buf.as_vec();
        // Filter for NoteOn events
        let note_ons: Vec<_> = events
            .iter()
            .filter(|e| matches!(e.event, tonband::events::MidiEvent::NoteOn { .. }))
            .collect();

        assert!(
            note_ons.len() >= 2,
            "Should have triggered at least 2 notes"
        );
        assert_eq!(note_ons[0].timing, 0, "Step 0 should trigger at 0");

        let expected_strict_1 = frames as u32;
        assert!(
            note_ons[1].timing > expected_strict_1,
            "Step 1 should be delayed by swing. Expected > {}, Got {}",
            expected_strict_1,
            note_ons[1].timing
        );
    }
}

#[test]
fn test_sequencer_offset() {
    let mut pool = AudioBufferPool::new();
    let mut node = SequencerNode::default();

    let mut data = SequencerData::default();
    // Track 0: Start at step 2
    data.tracks[0].patterns[0].offset = 2;
    data.tracks[0].patterns[0].length = 4;

    node.sequence_data = data;
    node.track_count = 1;

    let context = ProcessContext {
        active_take: None,
        parameters: &[],
        param_slices: &tonband::graph::context::EMPTY_PARAM_SLICES,
        hardware_input: None,
        sample_rate: 44_100.0,
        transport: &tonband::graph::Transport {
            bpm: 120.0,
            playing: true,
            ..Default::default()
        },
        ..Default::default()
    };

    let samples_per_step = (44_100.0 * 60.0 / 120.0) / 4.0;
    let frames = samples_per_step as usize;

    // First trigger should be step 2
    let inputs = DataBatch::new(Vec::default());
    node.process_buffer(inputs, frames, &mut pool, &context);
    assert_eq!(node.per_track_step[0], 2);
}

#[test]
fn test_sequencer_nudge() {
    let mut pool = AudioBufferPool::new();
    let mut node = SequencerNode::default();

    let mut data = SequencerData::default();
    // Track 0: Note with 0.5 nudge (half step forward)
    data.tracks[0].patterns[0].notes.push(NoteEvent {
        step: 0.0,
        note: 60,
        nudge: 0.5,
        ..Default::default()
    });
    node.sequence_data = data;
    node.track_count = 1;

    let context = ProcessContext {
        active_take: None,
        parameters: &[],
        param_slices: &tonband::graph::context::EMPTY_PARAM_SLICES,
        hardware_input: None,
        sample_rate: 44_100.0,
        transport: &tonband::graph::Transport {
            bpm: 120.0,
            playing: true,
            ..Default::default()
        },
        ..Default::default()
    };

    let samples_per_step = (44_100.0 * 60.0 / 120.0) / 4.0;
    let frames = samples_per_step as usize;

    let inputs = DataBatch::new(Vec::default());
    let outputs = node.process_buffer(inputs, frames, &mut pool, &context);
    if let DataValue::Midi(buf) = &outputs[0] {
        let events = buf.as_vec();
        // 0.5 nudge adds 0.5 * samples_per_step to the timing
        let expected_timing = (0.5 * samples_per_step) as u32;
        assert_eq!(
            events[0].timing, expected_timing,
            "Nudge should shift timing by 0.5 steps"
        );
    }
}

#[test]
fn test_sequencer_humanize() {
    let mut pool = AudioBufferPool::new();
    let mut node = SequencerNode::default();

    let mut data = SequencerData::default();
    // Track 0: Pattern with humanization
    data.tracks[0].patterns[0].humanize = 1.0;
    data.tracks[0].patterns[0].notes.push(NoteEvent {
        step: 0.0,
        note: 60,
        nudge: 0.1, // Nudge forward so negative humanization doesn't clamp to 0
        ..Default::default()
    });
    node.sequence_data = data;
    node.track_count = 1;

    let context = ProcessContext {
        active_take: None,
        parameters: &[],
        param_slices: &tonband::graph::context::EMPTY_PARAM_SLICES,
        hardware_input: None,
        sample_rate: 44_100.0,
        transport: &tonband::graph::Transport {
            bpm: 120.0,
            playing: true,
            ..Default::default()
        },
        ..Default::default()
    };

    let samples_per_step = (44_100.0 * 60.0 / 120.0) / 4.0;
    let frames = samples_per_step as usize;

    let inputs = DataBatch::new(Vec::default());
    let outputs = node.process_buffer(inputs, frames, &mut pool, &context);
    if let DataValue::Midi(buf) = &outputs[0] {
        let events = buf.as_vec();
        // Straight timing would be (0.1 * samples_per_step)
        let straight_timing = (0.1 * samples_per_step) as u32;
        assert!(
            events[0].timing != straight_timing,
            "Humanization should shift timing away from straight timing"
        );
    }
}

#[test]
fn test_sequencer_note_off_logic() {
    let mut pool = AudioBufferPool::new();
    let mut node = SequencerNode::default();

    let mut data = SequencerData::default();
    // Note with 0.5 step duration
    data.tracks[0].patterns[0].notes.push(NoteEvent {
        step: 0.0,
        note: 60,
        duration: 0.5,
        ..Default::default()
    });
    node.sequence_data = data;
    node.track_count = 1;

    let context = ProcessContext {
        active_take: None,
        parameters: &[],
        param_slices: &tonband::graph::context::EMPTY_PARAM_SLICES,
        hardware_input: None,
        sample_rate: 44_100.0,
        transport: &tonband::graph::Transport {
            bpm: 120.0,
            playing: true,
            ..Default::default()
        },
        ..Default::default()
    };

    let samples_per_step = (44_100.0 * 60.0 / 120.0) / 4.0;
    let frames = samples_per_step as usize;

    // Process first buffer (triggers NoteOn)
    let inputs = DataBatch::new(Vec::default());
    let outputs = node.process_buffer(inputs, frames, &mut pool, &context);
    if let DataValue::Midi(buf) = &outputs[0] {
        let events = buf.as_vec();
        assert!(
            events
                .iter()
                .any(|e| matches!(e.event, MidiEvent::NoteOn { .. })),
            "Should trigger NoteOn"
        );

        // At 0.5 duration, NoteOff should be at half-way through the first step
        let expected_off_timing = (0.5 * samples_per_step) as u32;
        assert!(
            events
                .iter()
                .any(|e| matches!(e.event, MidiEvent::NoteOff { .. })
                    && e.timing == expected_off_timing),
            "Should trigger NoteOff at 0.5 duration"
        );
    }
}

#[test]
fn test_sequencer_ping_pong_cycle() {
    let mut pool = AudioBufferPool::new();
    let mut node = SequencerNode::default();

    let mut data = SequencerData::default();
    data.tracks[0].patterns[0].playback_direction = PlaybackDirection::PingPong;
    data.tracks[0].patterns[0].length = 3;

    node.sequence_data = data;
    node.track_count = 1;

    let context = ProcessContext {
        active_take: None,
        parameters: &[],
        param_slices: &tonband::graph::context::EMPTY_PARAM_SLICES,
        hardware_input: None,
        sample_rate: 44_100.0,
        transport: &tonband::graph::Transport {
            bpm: 120.0,
            playing: true,
            ..Default::default()
        },
        ..Default::default()
    };

    let frames = 1000; // Small fixed frame count for step transitions

    let expected_steps = [0, 1, 2, 1, 0, 1, 2];

    for (i, &expected) in expected_steps.iter().enumerate() {
        // Mocking the transport to advance exactly 1 step each time
        let samples_per_step = (44_100.0 * 60.0 / 120.0) / 4.0;
        let mut t = context.transport.clone();
        t.position_samples = (i as f64 * samples_per_step + 0.5) as i64;
        let context = ProcessContext {
            active_take: None,
            transport: &t,
            ..context
        };

        let inputs = DataBatch::new(Vec::default());
        node.process_buffer(inputs, frames, &mut pool, &context);
        assert_eq!(
            node.per_track_step[0], expected,
            "PingPong should match expected sequence at step {i}"
        );
        // Clear clock state for mock transport jump
        node.clock.reset();
    }
}

#[test]
fn test_sequencer_random_distribution() {
    let mut pool = AudioBufferPool::new();
    let mut node = SequencerNode::default();

    let mut data = SequencerData::default();
    data.tracks[0].patterns[0].playback_direction = PlaybackDirection::Random;
    data.tracks[0].patterns[0].length = 16;

    node.sequence_data = data;
    node.track_count = 1;

    let context = ProcessContext {
        active_take: None,
        parameters: &[],
        param_slices: &tonband::graph::context::EMPTY_PARAM_SLICES,
        hardware_input: None,
        sample_rate: 44_100.0,
        transport: &tonband::graph::Transport {
            bpm: 120.0,
            playing: true,
            ..Default::default()
        },
        ..Default::default()
    };

    let samples_per_step = (44_100.0 * 60.0 / 120.0) / 4.0;
    let frames = 1000;

    let mut steps_seen = std::collections::BTreeSet::new();

    for i in 0..100 {
        let mut t = context.transport.clone();
        t.position_samples = (f64::from(i) * samples_per_step) as i64;
        let context = ProcessContext {
            active_take: None,
            transport: &t,
            ..context
        };
        let inputs = DataBatch::new(Vec::default());
        node.process_buffer(inputs, frames, &mut pool, &context);
        steps_seen.insert(node.per_track_step[0]);
        node.clock.reset();
    }

    // Statistical check: with 100 tries on 16 steps, we should see most of them
    assert!(
        steps_seen.len() > 8,
        "Random playback should visit multiple steps (saw {})",
        steps_seen.len()
    );
}

#[test]
fn test_sequencer_trig_conditions() {
    let mut pool = AudioBufferPool::new();
    let mut node = SequencerNode::default();

    let mut data = SequencerData::default();
    // Cycle 1:2 (triggers every other cycle, starting with 1st)
    data.tracks[0].patterns[0].notes.push(NoteEvent {
        step: 0.0,
        condition: TrigCondition::Cycle(1, 2),
        ..Default::default()
    });
    // First (triggers only on 1st loop)
    data.tracks[1].patterns[0].notes.push(NoteEvent {
        step: 0.0,
        condition: TrigCondition::First,
        ..Default::default()
    });
    // Pre (triggers if previous fired - in this case we'll test it across steps)
    data.tracks[2].patterns[0].notes.push(NoteEvent {
        step: 0.0,
        note: 60,
        ..Default::default()
    });
    data.tracks[2].patterns[0].notes.push(NoteEvent {
        step: 1.0,
        note: 61,
        condition: TrigCondition::Pre,
        ..Default::default()
    });

    data.tracks[0].patterns[0].length = 1;
    data.tracks[1].patterns[0].length = 1;
    data.tracks[2].patterns[0].length = 2;

    node.sequence_data = data;
    node.track_count = 3;

    let context = ProcessContext {
        active_take: None,
        parameters: &[],
        param_slices: &tonband::graph::context::EMPTY_PARAM_SLICES,
        hardware_input: None,
        sample_rate: 44_100.0,
        transport: &tonband::graph::Transport {
            bpm: 120.0,
            playing: true,
            ..Default::default()
        },
        ..Default::default()
    };

    let samples_per_step = (44_100.0 * 60.0 / 120.0) / 4.0;
    let frames = 100; // Small buffer for precise step checks

    // --- Cycle 0 (First Loop) ---
    let inputs = DataBatch::new(Vec::default());
    let outputs = node.process_buffer(inputs, frames, &mut pool, &context);
    // Cycle 1:2 should fire
    if let DataValue::Midi(buf) = &outputs[0] {
        assert_ne!(buf.as_vec().len(), 0);
    }
    // First should fire
    if let DataValue::Midi(buf) = &outputs[1] {
        assert_ne!(buf.as_vec().len(), 0);
    }
    // Pre logic: Step 0 fires
    if let DataValue::Midi(buf) = &outputs[2] {
        let event = &buf.as_vec()[0].event;
        if let MidiEvent::NoteOn { note, velocity, .. } = event {
            assert_eq!(*note, 60);
            assert_eq!(*velocity, 0.8);
        } else {
            panic!("Expected NoteOn event");
        }
    }

    // --- Cycle 0, Step 1 ---
    let mut t = context.transport.clone();
    t.position_samples = (1.1 * samples_per_step) as i64;
    let context = ProcessContext {
        active_take: None,
        transport: &t,
        ..context
    };
    node.clock.reset();
    let inputs = DataBatch::new(Vec::default());
    let outputs = node.process_buffer(inputs, frames, &mut pool, &context);
    // Pre logic: Step 1 should fire because step 0 fired
    if let DataValue::Midi(buf) = &outputs[2] {
        assert!(
            !buf.as_vec().is_empty(),
            "Step 1 should fire for Pre condition"
        );
        let event = &buf.as_vec()[0].event;
        if let MidiEvent::NoteOn { note, velocity, .. } = event {
            assert_eq!(*note, 61);
            assert_eq!(*velocity, 0.8);
        } else {
            panic!("Expected NoteOn event");
        }
    }

    let mut t = context.transport.clone();
    t.position_samples = (1.1 * samples_per_step) as i64;
    let context = ProcessContext {
        active_take: None,
        transport: &t,
        ..context
    };
    node.clock.reset(); // Reset to jump
    let inputs = DataBatch::new(Vec::default());
    let outputs = node.process_buffer(inputs, frames, &mut pool, &context);
    // Cycle 1:2 should NOT fire
    if let DataValue::Midi(buf) = &outputs[0] {
        assert_eq!(buf.as_vec().len(), 0);
    }
    // First should NOT fire
    if let DataValue::Midi(buf) = &outputs[1] {
        assert_eq!(buf.as_vec().len(), 0);
    }
}

#[test]
fn test_sequencer_scale_quantization() {
    let mut pool = AudioBufferPool::new();
    let mut node = SequencerNode::default();

    let mut data = SequencerData {
        scale: Scale::Major, // Major: 0, 2, 4, 5, 7, 9, 11
        root_note: 60,       // C
        ..Default::default()
    };

    // Index 0 -> C (60)
    data.tracks[0].patterns[0].notes.push(NoteEvent {
        step: 0.0,
        note_index: 0,
        ..Default::default()
    });
    // Index 2 -> E (64)
    data.tracks[0].patterns[0].notes.push(NoteEvent {
        step: 1.0,
        note_index: 2,
        ..Default::default()
    });
    // Index 7 -> C (72) - one octave up
    data.tracks[0].patterns[0].notes.push(NoteEvent {
        step: 2.0,
        note_index: 7,
        ..Default::default()
    });

    node.sequence_data = data;
    node.track_count = 1;

    let context = ProcessContext {
        active_take: None,
        parameters: &[],
        param_slices: &tonband::graph::context::EMPTY_PARAM_SLICES,
        hardware_input: None,
        sample_rate: 44_100.0,
        transport: &tonband::graph::Transport {
            bpm: 120.0,
            playing: true,
            ..Default::default()
        },
        ..Default::default()
    };

    let frames = 1000;
    let samples_per_step = (44_100.0 * 60.0 / 120.0) / 4.0;

    // Step 0 -> 60
    let mut t = context.transport.clone();
    t.position_samples = 0;
    let context = ProcessContext {
        active_take: None,
        transport: &t,
        ..context
    };
    let inputs = DataBatch::new(Vec::default());
    let outputs = node.process_buffer(inputs, frames, &mut pool, &context);
    if let DataValue::Midi(buf) = &outputs[0] {
        assert_eq!(
            buf.as_vec()[0].event,
            MidiEvent::NoteOn {
                note: 60,
                velocity: 0.8,
                channel: 1
            }
        );
    }

    // Step 1 -> 64
    let mut t = context.transport.clone();
    t.position_samples = (1.1 * samples_per_step) as i64;
    let context = ProcessContext {
        active_take: None,
        transport: &t,
        ..context
    };
    node.clock.reset();
    let inputs = DataBatch::new(Vec::default());
    let outputs = node.process_buffer(inputs, frames, &mut pool, &context);
    if let DataValue::Midi(buf) = &outputs[0] {
        assert_eq!(
            buf.as_vec()[0].event,
            MidiEvent::NoteOn {
                note: 64,
                velocity: 0.8,
                channel: 2
            }
        );
    }

    // Step 2 -> 72
    let mut t = context.transport.clone();
    t.position_samples = (2.1 * samples_per_step) as i64;
    let context = ProcessContext {
        active_take: None,
        transport: &t,
        ..context
    };
    node.clock.reset();
    let inputs = DataBatch::new(Vec::default());
    let outputs = node.process_buffer(inputs, frames, &mut pool, &context);
    if let DataValue::Midi(buf) = &outputs[0] {
        assert_eq!(
            buf.as_vec()[0].event,
            MidiEvent::NoteOn {
                note: 72,
                velocity: 0.8,
                channel: 3
            }
        );
    }
}

#[test]
fn test_sequencer_transpose_and_velocity() {
    let mut pool = AudioBufferPool::new();
    let mut node = SequencerNode::default();

    let mut data = SequencerData::default();
    data.tracks[0].patterns[0].notes.push(NoteEvent {
        step: 0.0,
        note: 60,
        velocity: 1.0,
        ..Default::default()
    });
    // Pattern modifiers
    data.tracks[0].patterns[0].transpose = 2; // +2 semitones
    data.tracks[0].patterns[0].velocity_multiplier = 0.5;

    node.sequence_data = data;
    node.track_count = 1;

    let context = ProcessContext {
        active_take: None,
        parameters: &[],
        param_slices: &tonband::graph::context::EMPTY_PARAM_SLICES,
        hardware_input: None,
        sample_rate: 44_100.0,
        transport: &tonband::graph::Transport {
            bpm: 120.0,
            playing: true,
            ..Default::default()
        },
        ..Default::default()
    };

    let frames = 1000;
    let inputs = DataBatch::new(Vec::default());
    let outputs = node.process_buffer(inputs, frames, &mut pool, &context);

    if let DataValue::Midi(buf) = &outputs[0] {
        let events = buf.as_vec();
        assert_eq!(
            events[0].event,
            MidiEvent::NoteOn {
                note: 62,
                velocity: 0.5,
                channel: 1
            }
        );
    }
}
