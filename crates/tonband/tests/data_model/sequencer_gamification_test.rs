use std::sync::Arc;

use tonband::{
    data_model::{NoteEvent, PlaybackDirection, SequencerData},
    graph::{AudioBufferPool, DataBatch, GraphMessage, GraphNode, ProcessContext},
    modules::sequencer::{SequencerCommand, SequencerNode},
};

#[test]
fn test_sequencer_drunk_direction() {
    let mut pool = AudioBufferPool::new();
    let mut node = SequencerNode::default();

    let mut data = SequencerData::default();
    data.tracks[0].patterns[0].playback_direction = PlaybackDirection::Drunk;
    data.tracks[0].patterns[0].length = 16;

    node.sequence_data = data;
    node.track_count = 1;

    let mut transport = tonband::graph::Transport {
        bpm: 120.0,
        playing: true,
        ..Default::default()
    };

    let frames = 500;

    let mut step_changes = Vec::new();

    node.clock.reset();

    let start_step = node.per_track_step[0];
    let mut current_step_recorded = start_step;

    for _ in 0..200 {
        let inputs = DataBatch::new(Vec::default());
        let context = ProcessContext {
            active_take: None,
            parameters: &[],
            param_slices: &tonband::graph::context::EMPTY_PARAM_SLICES,
            hardware_input: None,
            sample_rate: 44_100.0,
            transport: &transport,
            ..Default::default()
        };
        node.process_buffer(inputs, frames, &mut pool, &context);
        transport.position_samples += frames as i64;

        let s = node.per_track_step[0];
        if s != current_step_recorded {
            let diff = (s as i64) - (current_step_recorded as i64);
            let adjusted_diff = if diff > 8 {
                diff - 16
            } else if diff < -8 {
                diff + 16
            } else {
                diff
            };
            step_changes.push(adjusted_diff.abs());
            current_step_recorded = s;
        }
    }

    assert!(!step_changes.is_empty(), "Drunk walk should have moved.");
    for change in step_changes {
        assert_eq!(change, 1, "Drunk walk should only move by 1 step exactly.");
    }
}

#[test]
fn test_sequencer_mutate_pattern() {
    let mut node = SequencerNode::default();
    let mut data = SequencerData::default();
    let ref_note = NoteEvent {
        step: 0.0,
        note: 60,
        velocity: 0.5,
        ..Default::default()
    };

    data.tracks[0].patterns[0].notes.push(ref_note.clone());
    node.handle_message(GraphMessage::UpdateSequencer(Box::new(data)));

    // Send mutate command with 1.0 (100% chance to mutate)
    node.handle_message(GraphMessage::Custom(Arc::new(
        SequencerCommand::MutatePattern(0, 1.0),
    )));

    let new_note = node.sequence_data.tracks[0].patterns[0].notes[0].clone();

    // Mutate alters velocity, nudge, or note index.
    // We can just verify it is not perfectly identical to the ref_note.
    let changed = new_note.note_index != ref_note.note_index
        || (new_note.velocity - ref_note.velocity).abs() > 0.01
        || new_note.nudge != ref_note.nudge;

    assert!(
        changed,
        "Mutation should have altered the original pattern notes."
    );
}

#[test]
fn test_sequencer_step_action_jump() {
    let mut pool = AudioBufferPool::new();
    let mut node = SequencerNode::default();

    let mut data = SequencerData::default();
    data.tracks[0].patterns[0].length = 16;
    data.tracks[0].patterns[0].notes.push(NoteEvent {
        step: 0.0,
        note: 60,
        trigger: true,
        jump_target: Some(5), // Jump relatively by +5 steps when evaluating this step
        action_probability: 1.0,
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
    let frames = 1000;

    // Simulate Step 0 which should trigger the NoteOn and the step action
    let mut t = context.transport.clone();
    t.position_samples = 0;
    let context = ProcessContext {
        active_take: None,
        transport: &t,
        ..context
    };
    let inputs = DataBatch::new(Vec::default());
    node.process_buffer(inputs, frames, &mut pool, &context);

    // Evaluate per-track offsets. The jump action alters the tracking state.
    assert_eq!(
        node.per_track_step_offset[0], 5,
        "Jump step action should offset tracking by 5."
    );

    // Simulate Step 1 (Effective Step will include offset)
    node.clock.reset();
    let mut t = context.transport.clone();
    t.position_samples = (1.1 * samples_per_step) as i64;
    let context = ProcessContext {
        active_take: None,
        transport: &t,
        ..context
    };
    let inputs = DataBatch::new(Vec::default());
    node.process_buffer(inputs, frames, &mut pool, &context);

    // Normally step is 1, but with offset 5, it should be 6
    assert_eq!(
        node.per_track_step[0], 6,
        "Next step evaluated should be offset by jump target."
    );
}

#[test]
fn test_sequencer_step_action_reverse() {
    let mut pool = AudioBufferPool::new();
    let mut node = SequencerNode::default();

    let mut data = SequencerData::default();
    data.tracks[0].patterns[0].length = 16;
    data.tracks[0].patterns[0].notes.push(NoteEvent {
        step: 2.0,
        note: 60,
        trigger: true,
        reverse_playback: true, // Will reverse playhead direction exactly at step 2
        action_probability: 1.0,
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
    let frames = 1000;

    // Simulate Step 0
    let mut t = context.transport.clone();
    t.position_samples = 0;
    let context = ProcessContext {
        active_take: None,
        transport: &t,
        ..context
    };
    let inputs = DataBatch::new(Vec::default());
    node.process_buffer(inputs, frames, &mut pool, &context);

    // Simulate Step 1
    node.clock.reset();
    let mut t = context.transport.clone();
    t.position_samples = (1.1 * samples_per_step) as i64;
    let context = ProcessContext {
        active_take: None,
        transport: &t,
        ..context
    };
    let inputs = DataBatch::new(Vec::default());
    node.process_buffer(inputs, frames, &mut pool, &context);

    // Evaluate step 2 -> Triggers Note Event, which applies reverse
    node.clock.reset();
    let mut t = context.transport.clone();
    t.position_samples = (2.1 * samples_per_step) as i64;
    let context = ProcessContext {
        active_take: None,
        transport: &t,
        ..context
    };
    let inputs = DataBatch::new(Vec::default());
    node.process_buffer(inputs, frames, &mut pool, &context);

    // Direction should be inverted to -1
    assert_eq!(
        node.per_track_step_direction[0], -1,
        "Reverse Step action should invert play direction."
    );

    // Step 3 (Abs Step 3, normally 3, but direction is inverted, so it steps backwards relative to anchor point)
    node.clock.reset();
    let mut t = context.transport.clone();
    t.position_samples = (3.1 * samples_per_step) as i64;
    let context = ProcessContext {
        active_take: None,
        transport: &t,
        ..context
    };
    let inputs = DataBatch::new(Vec::default());
    node.process_buffer(inputs, frames, &mut pool, &context);

    // Should go backwards from step 2 -> 1
    let expected_step = 1;
    assert_eq!(
        node.per_track_step[0], expected_step,
        "Since playhead reversed, abs step 3 results in a backward descent."
    );
}
