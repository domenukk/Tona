use std::sync::Arc;

use tonband::{
    data_model::{NoteEvent, Pattern, SequencerData, SequencerState, TrigCondition},
    graph::{DataValue, GraphMessage, GraphNode},
    modules::sequencer::SequencerNode,
};

use crate::harness::TestHarness;

#[test]
fn test_sequencer_basic_advancement() {
    let mut harness = TestHarness::new().with_sample_rate(44_100.0);
    harness.set_playing(true);

    let mut sequencer = SequencerNode::default();

    // 1 step = 44_100 * 60 / 120 / 4 = 5512.5 samples.
    // Process 6000 samples to definitely cross into step 1.
    let inputs = vec![DataValue::Audio(harness.pool.get_audio_buffer(6000, 1))];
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
                &mut sequencer,
                batch,
                6000,
                &mut harness.pool,
                &ctx,
            )
            .into_inner(),
        );
    };

    // Should have advanced to step 1
    assert_eq!(sequencer.current_step, 1);
}

#[test]
fn test_sequencer_note_triggering() {
    let mut harness = TestHarness::new().with_sample_rate(44_100.0);
    harness.set_playing(true);

    let mut sequencer = SequencerNode {
        track_count: 1,
        default_steps: 16,
        ..SequencerNode::default()
    };

    // Add a note at step 0
    let mut p = Pattern::default();
    p.add_note(NoteEvent {
        condition: TrigCondition::default(),
        step: 0.0,
        note: 60,
        note_index: 0,
        velocity: 1.0,
        duration: 1.0,
        probability: 1.0,
        nudge: 0.0,
        ratchet: 1,
        ..Default::default()
    });

    let mut data = SequencerData::default();
    data.tracks[0].patterns[0] = p;

    sequencer.handle_message(GraphMessage::Custom(Arc::new(SequencerState {
        sequencer_data: data,
        ..SequencerState::default()
    })));

    // Process a few samples
    let inputs = vec![DataValue::Audio(harness.pool.get_audio_buffer(10, 1))];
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
        tonband::graph::GraphNode::process_buffer(
            &mut sequencer,
            batch,
            10,
            &mut harness.pool,
            &ctx,
        )
        .into_inner()
    };

    // Should see MIDI Note On in outputs
    let midi_out = outputs[0].as_midi();
    assert!(
        !midi_out.unwrap().as_vec().is_empty(),
        "Should have triggered a note"
    );
}

#[test]
fn test_swing_timing() {
    let mut harness = TestHarness::new().with_sample_rate(44_100.0);
    harness.set_playing(true);

    let mut sequencer = SequencerNode {
        track_count: 1,
        default_steps: 16,
        ..SequencerNode::default()
    };
    sequencer.sequence_data.tracks[0].patterns[0].swing = 0.5;

    // Add notes at step 0 and 1
    let mut p = Pattern::default();
    p.add_note(NoteEvent {
        condition: TrigCondition::default(),
        step: 0.0,
        note: 60,
        note_index: 0,
        velocity: 1.0,
        duration: 1.0,
        probability: 1.0,
        nudge: 0.0,
        ratchet: 1,
        ..Default::default()
    });
    p.add_note(NoteEvent {
        condition: TrigCondition::default(),
        step: 1.0,
        note: 62,
        note_index: 0,
        velocity: 1.0,
        duration: 1.0,
        probability: 1.0,
        nudge: 0.0,
        ratchet: 1,
        ..Default::default()
    });

    p.swing = 0.5;
    let mut data = SequencerData::default();
    data.tracks[0].patterns[0] = p;

    sequencer.handle_message(GraphMessage::Custom(Arc::new(SequencerState {
        sequencer_data: data,
        ..SequencerState::default()
    })));

    // Process step 0 and 1 separately
    let samples_per_16th = (44_100.0f64 * 60.0 / 120.0) / 4.0;
    let step_frames = samples_per_16th.round() as usize;

    let outputs0 = {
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
        tonband::graph::GraphNode::process_buffer(
            &mut sequencer,
            batch,
            step_frames,
            &mut harness.pool,
            &ctx,
        )
        .into_inner()
    };
    // Advance transport to the next step's sample range
    harness.transport.position_samples += step_frames as i64;
    let outputs1 = {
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
        tonband::graph::GraphNode::process_buffer(
            &mut sequencer,
            batch,
            step_frames,
            &mut harness.pool,
            &ctx,
        )
        .into_inner()
    };

    let mut note_ons = Vec::new();
    std::println!("swing debug: outputs0={outputs0:?}, outputs1={outputs1:?}");
    if let Some(m) = outputs0[0].as_midi() {
        for e in m.iter() {
            if matches!(e.event, tonband::events::MidiEvent::NoteOn { .. }) {
                note_ons.push(e.timing);
            }
        }
    }
    if let Some(m) = outputs1[0].as_midi() {
        for e in m.iter() {
            if matches!(e.event, tonband::events::MidiEvent::NoteOn { .. }) {
                note_ons.push(e.timing + step_frames as u32);
            }
        }
    }

    // Ensure we got at least 2 events
    assert!(note_ons.len() >= 2);

    // Exact calculation
    let samples_per_16th = (44_100.0 * 60.0 / 120.0) / 4.0;
    let expected_strict_1 = samples_per_16th as u32;
    let actual_1 = note_ons[1];

    // With swing, step 0 is longer. So step 1 starts LATER.
    assert!(
        actual_1 > expected_strict_1,
        "Step 1 should be delayed by swing. Expected > {expected_strict_1}, Got {actual_1}"
    );
}

#[test]
fn test_sequencer_song_mode() {
    let mut harness = TestHarness::new().with_sample_rate(44_100.0);
    harness.set_playing(true);

    let mut sequencer = SequencerNode {
        track_count: 1,
        default_steps: 4,
        song_mode: true,
        song_sequence: vec![0, 1],
        ..SequencerNode::default()
    };

    // Pattern 0: Note 60 at step 0
    let mut p0 = Pattern::default();
    p0.add_note(NoteEvent {
        condition: TrigCondition::default(),
        step: 0.0,
        note: 60,
        note_index: 0,
        velocity: 1.0,
        duration: 1.0,
        probability: 1.0,
        nudge: 0.0,
        ratchet: 1,
        ..Default::default()
    });
    p0.length = 4;

    // Pattern 1: Note 62 at step 0
    let mut p1 = Pattern::default();
    p1.add_note(NoteEvent {
        condition: TrigCondition::default(),
        step: 0.0,
        note: 62,
        note_index: 0,
        velocity: 1.0,
        duration: 1.0,
        probability: 1.0,
        nudge: 0.0,
        ratchet: 1,
        ..Default::default()
    });
    p1.length = 4;

    let mut data = SequencerData::default();
    data.tracks[0].patterns[0] = p0;
    data.tracks[0].patterns[1] = p1;

    sequencer.handle_message(GraphMessage::Custom(Arc::new(SequencerState {
        sequencer_data: data,
        song_mode: true,
        song_sequence: vec![0, 1],
        ..SequencerState::default()
    })));

    // Process first pattern in step blocks (4 steps)
    let samples_per_16th = (44_100.0f64 * 60.0 / 120.0) / 4.0;
    let step_frames = samples_per_16th.round() as usize;

    let mut note60 = false;
    let mut note62 = false;
    for _ in 0..4 {
        let outputs = harness.process(&mut sequencer, vec![], step_frames);
        if outputs[0].as_midi().is_some_and(|m| {
            m.iter()
                .any(|e| matches!(e.event, tonband::events::MidiEvent::NoteOn { note: 60, .. }))
        }) {
            note60 = true;
        }
        if outputs[0].as_midi().is_some_and(|m| {
            m.iter()
                .any(|e| matches!(e.event, tonband::events::MidiEvent::NoteOn { note: 62, .. }))
        }) {
            note62 = true;
        }
    }
    assert!(note60, "Should have triggered note 60 from pattern 0");

    // Process next pattern just in case, tho note 62 might have triggered already
    let outputs2 = harness.process(&mut sequencer, vec![], 100);
    if outputs2[0].as_midi().is_some_and(|m| {
        m.iter()
            .any(|e| matches!(e.event, tonband::events::MidiEvent::NoteOn { note: 62, .. }))
    }) {
        note62 = true;
    }

    assert!(
        note62,
        "Should have triggered note 62 from pattern 1 after song transition"
    );
}

#[test]
fn test_sequencer_active_note_off() {
    let mut harness = TestHarness::new().with_sample_rate(44_100.0);
    harness.set_playing(true);

    let mut sequencer = SequencerNode {
        track_count: 1,
        default_steps: 16,
        ..SequencerNode::default()
    };

    // Note with duration 0.5 steps
    let mut p = Pattern::default();
    p.add_note(NoteEvent {
        condition: TrigCondition::default(),
        step: 0.0,
        note: 60,
        note_index: 0,
        velocity: 1.0,
        duration: 0.5,
        probability: 1.0,
        nudge: 0.0,
        ratchet: 1,
        ..Default::default()
    });

    let mut data = SequencerData::default();
    data.tracks[0].patterns[0] = p;

    sequencer.handle_message(GraphMessage::Custom(Arc::new(SequencerState {
        sequencer_data: data,
        ..SequencerState::default()
    })));

    let inputs = vec![DataValue::Audio(harness.pool.get_audio_buffer(3000, 1))];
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
        tonband::graph::GraphNode::process_buffer(
            &mut sequencer,
            batch,
            3000,
            &mut harness.pool,
            &ctx,
        )
        .into_inner()
    };

    // Should have Note On (at start) and Note Off (at 2756)
    let midi_out = outputs[0].as_midi();

    let evs = midi_out.unwrap().as_vec();
    let note_ons = evs
        .iter()
        .filter(|e| matches!(e.event, tonband::events::MidiEvent::NoteOn { .. }))
        .count();
    let note_offs = evs
        .iter()
        .filter(|e| matches!(e.event, tonband::events::MidiEvent::NoteOff { .. }))
        .count();

    assert_eq!(note_ons, 1, "Should have 1 Note On");
    assert_eq!(note_offs, 1, "Should have 1 Note Off");
}
