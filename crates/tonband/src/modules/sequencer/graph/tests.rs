use alloc::sync::Arc;

use crate::{
    events::{MidiEvent, TimedMidiEvent},
    graph::GraphMessage,
    modules::sequencer::{clock::SequencerClock, commands::SequencerCommand, node::SequencerNode},
};

/// Helper to create a `SequencerNode` with a specific track count.
fn make_test_node(track_count: usize) -> SequencerNode {
    let mut node = SequencerNode::new();
    node.track_count = track_count;
    node.sequence_data.resize_tracks(track_count);
    node.per_track_events.truncate(track_count);
    node.per_track_cv_events.truncate(track_count);
    node.per_track_step.resize(track_count, 0);
    node.per_track_ping_pong_rev.resize(track_count, false);
    node.per_track_step_offset.resize(track_count, 0);
    node.per_track_step_direction.resize(track_count, 1);
    node.engine.track_cycle_count.resize(track_count, 0);
    node.current_cv.resize(track_count, (0.0, 0.0));
    node.cv1_lanes
        .resize(track_count, crate::data_model::AutomationLane::default());
    node.cv2_lanes
        .resize(track_count, crate::data_model::AutomationLane::default());
    node.ensure_track_capacity();
    node
}

// --- handle_midi_event_impl tests ---

#[test]
fn test_handle_midi_event_pushes_to_pending() {
    let mut node = make_test_node(2);
    let event = TimedMidiEvent {
        timing: 42,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 0.8,
        },
    };

    node.handle_midi_event_impl(event);

    assert_eq!(node.pending_midi.len(), 1);
    assert_eq!(node.pending_midi[0].timing, 42);
    match node.pending_midi[0].event {
        MidiEvent::NoteOn { note, velocity, .. } => {
            assert_eq!(note, 60);
            assert!((velocity - 0.8).abs() < 0.001);
        }
        _ => panic!("Expected NoteOn event"),
    }
}

#[test]
fn test_handle_midi_event_accumulates_multiple_events() {
    let mut node = make_test_node(2);

    for i in 0..5 {
        node.handle_midi_event_impl(TimedMidiEvent {
            timing: i,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 60 + i as u8,
                velocity: 0.5,
            },
        });
    }

    assert_eq!(node.pending_midi.len(), 5);
}

// --- handle_message_impl tests ---

#[test]
fn test_handle_message_set_recording() {
    let mut node = make_test_node(2);
    assert!(!node.recorder.recording_enabled);

    node.handle_message_impl(GraphMessage::SetRecording(true));
    assert!(node.recorder.recording_enabled);

    node.handle_message_impl(GraphMessage::SetRecording(false));
    assert!(!node.recorder.recording_enabled);
}

#[test]
fn test_handle_message_set_active_track_valid() {
    let mut node = make_test_node(4);
    assert_eq!(node.active_track_index, 0);

    node.handle_message_impl(GraphMessage::SetActiveTrack(2));
    assert_eq!(node.active_track_index, 2);
}

#[test]
fn test_handle_message_set_active_track_out_of_bounds_no_change() {
    let mut node = make_test_node(4);
    node.active_track_index = 1;

    node.handle_message_impl(GraphMessage::SetActiveTrack(99));
    assert_eq!(
        node.active_track_index, 1,
        "Should not change for out-of-bounds index"
    );
}

#[test]
fn test_handle_message_set_pattern_valid() {
    let mut node = make_test_node(2);
    assert_eq!(node.current_pattern_index, 0);

    node.handle_message_impl(GraphMessage::SetPattern(2));
    assert_eq!(node.current_pattern_index, 2);

    node.handle_message_impl(GraphMessage::SetPattern(8));
    assert_eq!(node.current_pattern_index, 8);

    node.handle_message_impl(GraphMessage::SetPattern(
        crate::data_model::PATTERNS_PER_TRACK - 1,
    ));
    assert_eq!(
        node.current_pattern_index,
        crate::data_model::PATTERNS_PER_TRACK - 1
    );
}

#[test]
fn test_handle_message_set_pattern_out_of_range_no_change() {
    let mut node = make_test_node(2);
    node.current_pattern_index = 1;

    node.handle_message_impl(GraphMessage::SetPattern(
        crate::data_model::PATTERNS_PER_TRACK,
    ));
    assert_eq!(
        node.current_pattern_index, 1,
        "Pattern should not change for index >= PATTERNS_PER_TRACK"
    );
}

#[test]
fn test_set_pattern_08_preserved_across_first_block_and_reset() {
    use crate::{
        data_model::NoteEvent,
        graph::{AudioBufferPool, DataBatch, DataValue, ProcessContext, Transport},
    };

    const TARGET_PATTERN_IDX: usize = 8;
    const TARGET_TRACK_IDX: usize = 1;
    const EXPECTED_MIDI_NOTE: u8 = 64;

    crate::buffer_pool::set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let mut seq = SequencerNode::default();
    seq.sequence_data.tracks[TARGET_TRACK_IDX].patterns[TARGET_PATTERN_IDX].add_note(NoteEvent {
        step: 0.0,
        note: EXPECTED_MIDI_NOTE,
        velocity: 1.0,
        duration: 0.85,
        trigger: true,
        probability: 1.0,
        ..Default::default()
    });
    seq.handle_message_impl(GraphMessage::SetActiveTrack(TARGET_TRACK_IDX));
    seq.handle_message_impl(GraphMessage::SetPattern(TARGET_PATTERN_IDX));

    let transport = Transport {
        playing: true,
        bpm: 120.0,
        position: 0.0,
        position_samples: 0,
        ..Default::default()
    };
    let ctx = ProcessContext {
        transport: &transport,
        sample_rate: 44_100.0,
        ..Default::default()
    };
    let out = seq.process_buffer_impl(DataBatch::default(), 64, &mut pool, &ctx);
    assert_eq!(seq.current_pattern_index, TARGET_PATTERN_IDX);
    assert_eq!(seq.active_track_index, TARGET_TRACK_IDX);
    let Some(DataValue::Midi(track_midi)) = out.get(TARGET_TRACK_IDX) else {
        panic!("Track {TARGET_TRACK_IDX} must emit MIDI on P08 step 0");
    };
    assert!(
        track_midi.as_vec().iter().any(|ev| matches!(
            ev.event,
            MidiEvent::NoteOn {
                note: EXPECTED_MIDI_NOTE,
                ..
            }
        )),
        "Track {TARGET_TRACK_IDX} P08 NoteOn must fire on first block without macro clobber"
    );
    out.return_to_pool(&mut pool);

    seq.reset_impl();
    seq.handle_message_impl(GraphMessage::SetPattern(TARGET_PATTERN_IDX));
    let out_after_reset = seq.process_buffer_impl(DataBatch::default(), 64, &mut pool, &ctx);
    assert_eq!(seq.current_pattern_index, TARGET_PATTERN_IDX);
    out_after_reset.return_to_pool(&mut pool);
    crate::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_handle_message_trigger_pad() {
    let mut node = make_test_node(2);
    assert_eq!(node.pending_midi.len(), 0);

    node.handle_message_impl(GraphMessage::TriggerPad(0));

    assert_eq!(node.pending_midi.len(), 1);
    match node.pending_midi[0].event {
        MidiEvent::NoteOn { note, velocity, .. } => {
            assert_eq!(note, 36);
            assert!((velocity - 0.8).abs() < 0.01);
        }
        _ => panic!("Expected NoteOn from TriggerPad"),
    }
}

#[test]
fn test_handle_message_release_pad() {
    let mut node = make_test_node(2);

    node.handle_message_impl(GraphMessage::ReleasePad(3));

    assert_eq!(node.pending_midi.len(), 1);
    match node.pending_midi[0].event {
        MidiEvent::NoteOff { note, velocity, .. } => {
            assert_eq!(note, 39);
            assert_eq!(velocity, 0.0);
        }
        _ => panic!("Expected NoteOff from ReleasePad"),
    }
}

#[test]
fn test_handle_message_trigger_note() {
    let mut node = make_test_node(2);

    node.handle_message_impl(GraphMessage::TriggerNote {
        note: 72,
        velocity: 0.6,
    });

    assert_eq!(node.pending_midi.len(), 1);
    match node.pending_midi[0].event {
        MidiEvent::NoteOn { note, velocity, .. } => {
            assert_eq!(note, 72);
            assert!((velocity - 0.6).abs() < 0.01);
        }
        _ => panic!("Expected NoteOn from TriggerNote"),
    }
}

#[test]
fn test_handle_message_release_note() {
    let mut node = make_test_node(2);

    node.handle_message_impl(GraphMessage::ReleaseNote { note: 72 });

    assert_eq!(node.pending_midi.len(), 1);
    match node.pending_midi[0].event {
        MidiEvent::NoteOff { note, velocity, .. } => {
            assert_eq!(note, 72);
            assert_eq!(velocity, 0.0);
        }
        _ => panic!("Expected NoteOff from ReleaseNote"),
    }
}

// --- SequencerCommand tests via Custom message ---

#[test]
fn test_command_set_track_count() {
    let mut node = make_test_node(4);
    let cmd = SequencerCommand::SetTrackCount(8);
    node.handle_message_impl(GraphMessage::Custom(Arc::new(cmd)));
    assert_eq!(node.sequence_data.tracks.len(), 8);
    assert_eq!(node.track_count, 8);
}

#[test]
fn test_command_set_global_length() {
    let mut node = make_test_node(2);
    let cmd = SequencerCommand::SetGlobalLength(64);
    node.handle_message_impl(GraphMessage::Custom(Arc::new(cmd)));
    for track in &node.sequence_data.tracks {
        for pattern in &track.patterns {
            assert_eq!(pattern.length, 64);
        }
    }
}

#[test]
fn test_command_set_groove_amount() {
    let mut node = make_test_node(2);
    let cmd = SequencerCommand::SetGrooveAmount(0.75);
    node.handle_message_impl(GraphMessage::Custom(Arc::new(cmd)));
    assert!((node.sequence_data.groove_amount - 0.75).abs() < 0.001);
}

#[test]
fn test_command_set_track_mute() {
    let mut node = make_test_node(4);
    assert!(!node.sequence_data.tracks[1].muted);

    let cmd = SequencerCommand::SetTrackMute(1, true);
    node.handle_message_impl(GraphMessage::Custom(Arc::new(cmd)));
    assert!(node.sequence_data.tracks[1].muted);

    let cmd = SequencerCommand::SetTrackMute(1, false);
    node.handle_message_impl(GraphMessage::Custom(Arc::new(cmd)));
    assert!(!node.sequence_data.tracks[1].muted);
}

#[test]
fn test_command_set_track_solo() {
    let mut node = make_test_node(4);
    assert!(!node.sequence_data.tracks[2].soloed);

    let cmd = SequencerCommand::SetTrackSolo(2, true);
    node.handle_message_impl(GraphMessage::Custom(Arc::new(cmd)));
    assert!(node.sequence_data.tracks[2].soloed);
}

#[test]
fn test_command_set_track_mute_out_of_bounds_no_panic() {
    let mut node = make_test_node(2);
    let cmd = SequencerCommand::SetTrackMute(999, true);
    node.handle_message_impl(GraphMessage::Custom(Arc::new(cmd)));
}

#[test]
fn test_command_set_preview_mode() {
    let mut node = make_test_node(2);
    assert!(!node.preview_mode);

    let cmd = SequencerCommand::SetPreviewMode(true);
    node.handle_message_impl(GraphMessage::Custom(Arc::new(cmd)));
    assert!(node.preview_mode);
}

#[test]
fn test_command_set_playback_direction() {
    let mut node = make_test_node(2);
    let cmd =
        SequencerCommand::SetPlaybackDirection(0, crate::data_model::PlaybackDirection::Backward);
    node.handle_message_impl(GraphMessage::Custom(Arc::new(cmd)));

    let pattern = &node.sequence_data.tracks[0].patterns[node.current_pattern_index];
    assert_eq!(
        pattern.playback_direction,
        crate::data_model::PlaybackDirection::Backward
    );
}

#[test]
fn test_command_set_track_swing() {
    let mut node = make_test_node(4);
    assert!(node.sequence_data.tracks[1].swing.is_none());

    let cmd = SequencerCommand::SetTrackSwing(1, Some(0.5));
    node.handle_message_impl(GraphMessage::Custom(Arc::new(cmd)));
    assert_eq!(node.sequence_data.tracks[1].swing, Some(0.5));

    let cmd = SequencerCommand::SetTrackSwing(1, None);
    node.handle_message_impl(GraphMessage::Custom(Arc::new(cmd)));
    assert!(node.sequence_data.tracks[1].swing.is_none());
}

// --- initialize_process_buffers tests ---

#[test]
fn test_initialize_process_buffers_sizes_match_track_count() {
    let mut node = make_test_node(4);
    let (events, cv_events) = node.initialize_process_buffers();
    assert_eq!(events.len(), 4);
    assert_eq!(cv_events.len(), 4);
    for e in &events {
        assert_eq!(e.len(), 0);
    }
    for c in &cv_events {
        assert_eq!(c.len(), 0);
    }
}

#[test]
fn test_initialize_process_buffers_clears_previous_events() {
    let mut node = make_test_node(2);
    node.per_track_events = vec![
        vec![TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 60,
                velocity: 0.5,
            },
        }],
        vec![],
    ];

    let (events, _cv_events) = node.initialize_process_buffers();
    assert_eq!(events[0].len(), 0);
}

#[test]
fn test_initialize_process_buffers_grows_cv_buffers() {
    let mut node = make_test_node(4);
    node.current_cv.clear();
    node.cv1_lanes.clear();
    node.cv2_lanes.clear();

    let (_events, _cv_events) = node.initialize_process_buffers();

    assert!(node.current_cv.len() >= 4);
    assert!(node.cv1_lanes.len() >= 4);
    assert!(node.cv2_lanes.len() >= 4);
}

const LOOP_TEST_SAMPLE_RATE: f64 = 44_100.0;
const LOOP_TEST_PATTERN_STEPS: usize = 16;
const LOOP_TEST_LOOPS: i64 = 6;
const LOOP_TEST_TRACKS: usize = 16;
const LOOP_TEST_BPMS: [f32; 8] = [60.0, 90.0, 93.0, 120.0, 137.0, 150.0, 200.0, 300.0];
const LOOP_TEST_BLOCK_SIZES: [usize; 4] = [64, 128, 256, 1024];

/// Plays a pattern with a single note on step 0 for at least
/// `LOOP_TEST_LOOPS` loops (whole blocks, so the window may run past the
/// last loop start) and returns the absolute sample of every emitted
/// `NoteOn` plus the number of rendered samples.
fn render_step0_note_on_samples(bpm: f32, frames: usize) -> (alloc::vec::Vec<i64>, i64) {
    use crate::{
        data_model::NoteEvent,
        events::TimedCvEvent,
        graph::{ProcessContext, Transport},
        modules::sequencer::graph::ProcessPlaybackContext,
    };

    let samples_per_beat = LOOP_TEST_SAMPLE_RATE * 60.0 / f64::from(bpm);
    let samples_per_step = samples_per_beat / 4.0;

    let mut seq = SequencerNode::default();
    seq.sequence_data.set_global_length(LOOP_TEST_PATTERN_STEPS);
    seq.sequence_data.tracks[0].patterns[0]
        .notes
        .push(NoteEvent {
            step: 0.0,
            note: 60,
            velocity: 1.0,
            duration: 0.25,
            ..Default::default()
        });

    let mut per_track_events: alloc::vec::Vec<alloc::vec::Vec<TimedMidiEvent>> =
        alloc::vec![alloc::vec::Vec::new(); LOOP_TEST_TRACKS];
    let mut per_track_cv_events: alloc::vec::Vec<alloc::vec::Vec<TimedCvEvent>> =
        alloc::vec![alloc::vec::Vec::new(); LOOP_TEST_TRACKS];
    let length_overrides = alloc::vec![None; LOOP_TEST_TRACKS];
    let transport = Transport {
        playing: true,
        bpm,
        ..Default::default()
    };

    let pattern_steps = i64::try_from(LOOP_TEST_PATTERN_STEPS).expect("pattern steps fit i64");
    let total_samples =
        SequencerClock::step_start_sample(pattern_steps * LOOP_TEST_LOOPS, samples_per_step);
    let block_len = i64::try_from(frames).expect("block size fits i64");
    let mut note_on_samples = alloc::vec::Vec::new();
    let mut position_samples: i64 = 0;
    while position_samples < total_samples {
        per_track_events.iter_mut().for_each(alloc::vec::Vec::clear);
        per_track_cv_events
            .iter_mut()
            .for_each(alloc::vec::Vec::clear);

        seq.process_active_playback(ProcessPlaybackContext {
            start_abs_sample: position_samples,
            end_abs_sample: position_samples + block_len - 1,
            frames,
            samples_per_beat_q64: crate::fast_math::f64_to_i128_q64_soft_free(samples_per_beat),
            samples_per_step_base_q64: crate::fast_math::f64_to_i128_q64_soft_free(
                samples_per_step,
            ),
            length_overrides: &length_overrides,
            per_track_events: &mut per_track_events,
            per_track_cv_events: &mut per_track_cv_events,
            context: &ProcessContext {
                transport: &transport,
                sample_rate: LOOP_TEST_SAMPLE_RATE,
                ..Default::default()
            },
        });
        seq.engine
            .update_active_notes(frames, &mut per_track_events);

        for event in &per_track_events[0] {
            if let MidiEvent::NoteOn { velocity, .. } = event.event
                && velocity > 0.0
            {
                assert!(
                    (event.timing as usize) < frames,
                    "NoteOn timing {} outside a {frames}-frame block",
                    event.timing
                );
                note_on_samples.push(position_samples + i64::from(event.timing));
            }
        }
        position_samples += block_len;
    }
    (note_on_samples, position_samples)
}

/// Every pattern loop starting inside the rendered window must emit
/// exactly one step-0 `NoteOn`, at the first sample of that loop, for any
/// BPM and audio block size.
#[test]
fn test_sequencer_emits_step0_note_on_every_loop_at_exact_sample() {
    let pattern_steps = i64::try_from(LOOP_TEST_PATTERN_STEPS).expect("pattern steps fit i64");
    for bpm in LOOP_TEST_BPMS {
        let samples_per_step = LOOP_TEST_SAMPLE_RATE * 60.0 / f64::from(bpm) / 4.0;
        for frames in LOOP_TEST_BLOCK_SIZES {
            let (note_ons, rendered_samples) = render_step0_note_on_samples(bpm, frames);
            let expected: alloc::vec::Vec<i64> = (0..1024)
                .map(|loop_idx| {
                    SequencerClock::step_start_sample(loop_idx * pattern_steps, samples_per_step)
                })
                .take_while(|&start| start < rendered_samples)
                .collect();
            assert!(
                expected.len() >= usize::try_from(LOOP_TEST_LOOPS).expect("loops fit usize"),
                "rendered window too short at {bpm} BPM"
            );
            assert_eq!(
                note_ons, expected,
                "step-0 NoteOn samples at {bpm} BPM with {frames}-frame blocks"
            );
        }
    }
}

/// Test: Does the sequencer correctly restart note emission after a transport
/// backward jump (e.g. seeking back to sample 0)?
#[test]
fn test_sequencer_emits_notes_after_transport_reset() {
    use crate::{
        data_model::NoteEvent,
        events::{MidiEvent, TimedMidiEvent},
        graph::{ProcessContext, Transport},
        modules::sequencer::graph::ProcessPlaybackContext,
    };

    let bpm = 120.0f32;
    let sample_rate = 44100.0f64;
    let samples_per_beat = sample_rate * 60.0 / bpm as f64;
    let samples_per_step = samples_per_beat / 4.0;

    let mut seq = SequencerNode::default();
    seq.sequence_data.set_global_length(16);
    seq.sequence_data.tracks[0].patterns[0]
        .notes
        .push(NoteEvent {
            step: 0.0,
            note: 60,
            velocity: 1.0,
            duration: 0.25,
            ..Default::default()
        });

    let frames = 64usize;
    let mut per_track_events: alloc::vec::Vec<alloc::vec::Vec<TimedMidiEvent>> =
        alloc::vec![alloc::vec::Vec::new(); 16];
    let mut per_track_cv_events: alloc::vec::Vec<alloc::vec::Vec<crate::events::TimedCvEvent>> =
        alloc::vec![alloc::vec::Vec::new(); 16];
    let length_overrides = alloc::vec![None; 16];
    let transport = Transport {
        playing: true,
        bpm,
        position: 0.0,
        position_samples: 0,
        ..Default::default()
    };

    let pattern_samples = (16.0 * samples_per_step) as i64;

    // Phase 1: Process one full pattern loop to advance internal state
    let mut position_samples: i64 = 0;
    while position_samples < pattern_samples {
        for events in &mut per_track_events {
            events.clear();
        }
        for events in &mut per_track_cv_events {
            events.clear();
        }

        let ctx = ProcessPlaybackContext {
            start_abs_sample: position_samples,
            end_abs_sample: position_samples + frames as i64 - 1,
            frames,
            samples_per_beat_q64: crate::fast_math::f64_to_i128_q64_soft_free(samples_per_beat),
            samples_per_step_base_q64: crate::fast_math::f64_to_i128_q64_soft_free(
                samples_per_step,
            ),
            length_overrides: &length_overrides,
            per_track_events: &mut per_track_events,
            per_track_cv_events: &mut per_track_cv_events,
            context: &ProcessContext {
                transport: &transport,
                sample_rate,
                ..Default::default()
            },
        };
        seq.process_active_playback(ctx);
        seq.engine
            .update_active_notes(frames, &mut per_track_events);
        position_samples += frames as i64;
    }

    // Phase 2: Reset transport to 0 (backward jump) and verify notes emit
    let mut note_ons_after_reset = alloc::vec::Vec::new();
    position_samples = 0;
    while position_samples < pattern_samples {
        for events in &mut per_track_events {
            events.clear();
        }
        for events in &mut per_track_cv_events {
            events.clear();
        }

        let ctx = ProcessPlaybackContext {
            start_abs_sample: position_samples,
            end_abs_sample: position_samples + frames as i64 - 1,
            frames,
            samples_per_beat_q64: crate::fast_math::f64_to_i128_q64_soft_free(samples_per_beat),
            samples_per_step_base_q64: crate::fast_math::f64_to_i128_q64_soft_free(
                samples_per_step,
            ),
            length_overrides: &length_overrides,
            per_track_events: &mut per_track_events,
            per_track_cv_events: &mut per_track_cv_events,
            context: &ProcessContext {
                transport: &transport,
                sample_rate,
                ..Default::default()
            },
        };
        seq.process_active_playback(ctx);
        seq.engine
            .update_active_notes(frames, &mut per_track_events);

        for event in &per_track_events[0] {
            if let MidiEvent::NoteOn { velocity, .. } = event.event
                && velocity > 0.0
            {
                note_ons_after_reset.push(position_samples);
            }
        }
        position_samples += frames as i64;
    }

    assert!(
        !note_ons_after_reset.is_empty(),
        "Expected NoteOn events after transport backward jump, got none"
    );
}

#[test]
fn test_pattern_switch_preserves_per_track_note_offs_across_initialize_process_buffers() {
    use crate::{
        data_model::{NoteEvent, SequencerState},
        graph::{AudioBufferPool, DataBatch, DataValue, ProcessContext, Transport},
    };

    crate::buffer_pool::set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let mut seq = SequencerNode::default();
    seq.sequence_data.set_global_length(16);

    // Add a 4-note chord on Track 2, Pattern 0, step 0 with long duration (8 steps)
    for &note in &[57u8, 64, 72, 76] {
        seq.sequence_data.tracks[2].patterns[0]
            .notes
            .push(NoteEvent {
                step: 0.0,
                note,
                velocity: 0.8,
                duration: 8.0,
                trigger: true,
                ..Default::default()
            });
    }

    let transport = Transport {
        playing: true,
        bpm: 120.0,
        position: 0.0,
        position_samples: 0,
        ..Default::default()
    };
    let ctx = ProcessContext {
        transport: &transport,
        sample_rate: 44_100.0,
        ..Default::default()
    };

    // Block 0: trigger the 4-note chord on Track 2
    let out0 = seq.process_buffer_impl(DataBatch::default(), 64, &mut pool, &ctx);
    out0.return_to_pool(&mut pool);
    assert_eq!(
        seq.engine.active_notes.len(),
        4,
        "All 4 chord voices on Track 2 must be active before pattern switch"
    );

    // Switch from Pattern 0 to Pattern 1 via SequencerState message
    let mut next_state = SequencerState {
        sequencer_data: seq.sequence_data.clone(),
        current_pattern_index: 1,
        active_track_index: 0,
        ..Default::default()
    };
    next_state.current_pattern_index = 1;
    seq.handle_message_impl(GraphMessage::Custom(Arc::new(next_state)));

    assert!(
        seq.pending_midi.is_empty(),
        "Pattern switch must not leak Track 2 MPE NoteOffs into pending_midi (Track 0)"
    );

    // Block 1: process next audio block and verify Track 2 receives all 4 NoteOffs
    let transport1 = Transport {
        playing: true,
        bpm: 120.0,
        position: 64.0 / 22_050.0,
        position_samples: 64,
        ..Default::default()
    };
    let ctx1 = ProcessContext {
        transport: &transport1,
        sample_rate: 44_100.0,
        ..Default::default()
    };
    let out1 = seq.process_buffer_impl(DataBatch::default(), 64, &mut pool, &ctx1);
    let Some(DataValue::Midi(track2_midi)) = out1.get(2) else {
        panic!("Track 2 must emit a MIDI buffer containing flushed NoteOff events");
    };
    let note_offs: alloc::vec::Vec<u8> = track2_midi
        .as_vec()
        .iter()
        .filter_map(|ev| match ev.event {
            MidiEvent::NoteOff { note, .. } => Some(note),
            _ => None,
        })
        .collect();
    assert_eq!(
        note_offs,
        alloc::vec![57, 64, 72, 76],
        "Track 2 must receive all 4 flushed NoteOff events on the block following pattern switch"
    );
    out1.return_to_pool(&mut pool);
    crate::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_note_trigger_emits_note_on_before_param_locks_and_resets_slide() {
    use crate::{
        data_model::{NoteEvent, SequencerData},
        modules::sequencer::engine::{SequencerEngine, TriggerContext},
    };

    let mut engine = SequencerEngine::new();
    let mut data = SequencerData::default();
    data.resize_tracks(1);

    // Step 0: note with cutoff, resonance, and slide lock
    let mut step0_note = NoteEvent {
        step: 0.0,
        note: 60,
        velocity: 0.8,
        duration: 1.0,
        trigger: true,
        ..Default::default()
    };
    step0_note.parameter_locks.push(("cutoff".into(), 0.75));
    step0_note.parameter_locks.push(("resonance".into(), 0.65));
    step0_note.parameter_locks.push(("slide".into(), 0.5));
    data.tracks[0].patterns[0].add_note(step0_note);

    // Step 1: note with NO slide lock (must reset CC 65 and CC 5 to 0.0)
    let step1_note = NoteEvent {
        step: 1.0,
        note: 64,
        velocity: 0.8,
        duration: 1.0,
        trigger: true,
        ..Default::default()
    };
    data.tracks[0].patterns[0].add_note(step1_note);

    let mut per_track_events = alloc::vec![alloc::vec![]];
    let mut per_track_cv_events = alloc::vec![alloc::vec![]];
    let mut ctx0 = TriggerContext {
        data: &data,
        track_idx: 0,
        pattern_index: 0,
        step: 0,
        frame_idx: 0,
        samples_per_step: 1000.0,
        swing: 0.0,
        humanize: 0.0,
        transpose: 0,
        velocity_multiplier: 1.0,
        active_harmony: None,
        per_track_events: &mut per_track_events,
        per_track_cv_events: &mut per_track_cv_events,
    };
    engine.trigger_step_notes_for_track(&mut ctx0);

    let first_event = per_track_events[0]
        .first()
        .expect("step 0 must emit events");
    assert!(
        matches!(first_event.event, MidiEvent::NoteOn { note: 60, .. }),
        "NoteOn must be emitted BEFORE parameter lock CCs so MPE channel voices exist, got {first_event:?}"
    );

    // Trigger step 1 (no slide lock) and verify CC 65 = 0.0 and CC 5 = 0.0 are emitted
    per_track_events[0].clear();
    let mut ctx1 = TriggerContext {
        data: &data,
        track_idx: 0,
        pattern_index: 0,
        step: 1,
        frame_idx: 0,
        samples_per_step: 1000.0,
        swing: 0.0,
        humanize: 0.0,
        transpose: 0,
        velocity_multiplier: 1.0,
        active_harmony: None,
        per_track_events: &mut per_track_events,
        per_track_cv_events: &mut per_track_cv_events,
    };
    engine.trigger_step_notes_for_track(&mut ctx1);

    let has_cc65_off = per_track_events[0].iter().any(|e| {
        matches!(
            e.event,
            MidiEvent::ControlChange {
                controller: SequencerEngine::CC_PORTAMENTO_SWITCH,
                value,
                ..
            } if value.abs() < 1e-6
        )
    });
    let has_cc5_off = per_track_events[0].iter().any(|e| {
        matches!(
            e.event,
            MidiEvent::ControlChange {
                controller: SequencerEngine::CC_PORTAMENTO_TIME,
                value,
                ..
            } if value.abs() < 1e-6
        )
    });
    assert!(
        has_cc65_off,
        "Non-slide step after slide step must emit CC 65 = 0.0"
    );
    assert!(
        has_cc5_off,
        "Non-slide step after slide step must emit CC 5 = 0.0"
    );
}

#[test]
fn test_commands_and_data_ops_with_asymmetric_pattern_lengths_never_panic() {
    use crate::data_model::{DrumPattern, NoteEvent, Pattern, PlaybackDirection};

    const EXTENDED_SCENE_SLOT: usize = 19;
    const SHORT_TRACK_IDX: usize = 1;
    const SENTINEL_NOTE: u8 = 77;

    let mut node = make_test_node(8);
    node.sequence_data.tracks[0]
        .patterns
        .resize(EXTENDED_SCENE_SLOT + 1, Pattern::default());
    node.sequence_data.tracks[0]
        .fill_patterns
        .resize(EXTENDED_SCENE_SLOT + 1, Pattern::default());
    assert_eq!(
        node.sequence_data.tracks[SHORT_TRACK_IDX].patterns.len(),
        16
    );

    let last_short_slot = node.sequence_data.tracks[SHORT_TRACK_IDX].patterns.len() - 1;
    node.sequence_data.tracks[SHORT_TRACK_IDX].patterns[last_short_slot].add_note(NoteEvent {
        step: 0.0,
        note: SENTINEL_NOTE,
        velocity: 0.9,
        duration: 1.0,
        trigger: true,
        ..Default::default()
    });

    node.handle_message_impl(GraphMessage::SetPattern(EXTENDED_SCENE_SLOT));
    assert_eq!(node.current_pattern_index, EXTENDED_SCENE_SLOT);

    for cmd in [
        SequencerCommand::RecordAutomation(SHORT_TRACK_IDX, "cutoff".into(), 0.42),
        SequencerCommand::GenerateEuclidean(SHORT_TRACK_IDX),
        SequencerCommand::MutatePattern(SHORT_TRACK_IDX, 1.0),
        SequencerCommand::SetPlaybackDirection(SHORT_TRACK_IDX, PlaybackDirection::Backward),
        SequencerCommand::AuditionStep(SHORT_TRACK_IDX, 0),
        SequencerCommand::StopAudition(SHORT_TRACK_IDX, 0),
    ] {
        node.handle_message_impl(GraphMessage::Custom(Arc::new(cmd)));
    }

    node.sequence_data.fill_mode = true;
    node.handle_message_impl(GraphMessage::Custom(Arc::new(
        SequencerCommand::RecordAutomation(SHORT_TRACK_IDX, "resonance".into(), 0.65),
    )));
    node.handle_message_impl(GraphMessage::Custom(Arc::new(
        SequencerCommand::AuditionStep(SHORT_TRACK_IDX, 0),
    )));
    node.sequence_data.fill_mode = false;

    let mut step_notes = alloc::vec::Vec::new();
    node.sequence_data
        .get_notes_at_step(SHORT_TRACK_IDX, 0, EXTENDED_SCENE_SLOT, &mut step_notes);
    assert_eq!(step_notes.len(), 0);

    let mut rng = fast_rands::StdRand::with_seed(12345);
    node.sequence_data.randomize(EXTENDED_SCENE_SLOT, &mut rng);
    node.sequence_data
        .load_preset(EXTENDED_SCENE_SLOT, DrumPattern::Techno, &mut rng);
    node.sequence_data.clear(EXTENDED_SCENE_SLOT);

    assert_eq!(
        node.sequence_data.tracks[SHORT_TRACK_IDX].patterns[last_short_slot]
            .notes
            .first()
            .map(|n| n.note),
        Some(SENTINEL_NOTE),
        "Out-of-range Scene 20 edits must not overwrite shorter track's last pattern slot"
    );
}

#[test]
fn test_serde_roundtrip_activate_preallocates_and_runs_rt_zero_alloc() {
    use crate::{
        data_model::NoteEvent,
        graph::{AudioBufferPool, DataValue, GraphNode, ProcessContext, Transport},
    };

    const TRACKS: usize = 4;
    const SR_HZ: f64 = 48_000.0;
    const BPM: f32 = 120.0;
    const FRAMES: usize = 64;
    const SWING_GROOVE: f32 = 0.65;
    const NOTE_C4: u8 = 60;
    const NOTE_E4: u8 = 64;
    const STEP1_SAMPLE: i64 = 6_000;

    let mut orig = make_test_node(TRACKS);
    orig.groove_amount = SWING_GROOVE;
    orig.sequence_data.groove_amount = SWING_GROOVE;
    let mut step0_note = NoteEvent {
        step: 0.0,
        note: NOTE_C4,
        velocity: 0.9,
        duration: 0.8,
        cv1: 0.25,
        cv2: 0.75,
        trigger: true,
        ..NoteEvent::default()
    };
    step0_note.parameter_locks.push(("cutoff".into(), 0.35));
    orig.sequence_data.tracks[0].patterns[0].add_note(step0_note);
    orig.sequence_data.tracks[0].patterns[0].add_note(NoteEvent {
        step: 1.0,
        note: NOTE_E4,
        velocity: 0.9,
        duration: 0.8,
        cv1: 0.6,
        cv2: 0.4,
        trigger: true,
        ..NoteEvent::default()
    });

    let json = serde_json::to_string(&orig).expect("SequencerNode must serialize");
    let mut restored: SequencerNode =
        serde_json::from_str(&json).expect("SequencerNode must deserialize");
    GraphNode::activate(&mut restored, SR_HZ, FRAMES);

    assert!(restored.pending_midi.capacity() > 0);
    assert_eq!(restored.per_track_events.len(), TRACKS);
    assert!(restored.per_track_events.iter().all(|v| v.capacity() > 0));
    assert_eq!(restored.per_track_cv_events.len(), TRACKS);
    assert!(
        restored
            .per_track_cv_events
            .iter()
            .all(|v| v.capacity() > 0)
    );
    assert!(restored.cv1_lanes.iter().all(|l| l.points.capacity() > 0));
    assert!(restored.cv2_lanes.iter().all(|l| l.points.capacity() > 0));
    assert_eq!(restored.length_overrides_scratch.len(), TRACKS);
    assert_eq!(restored.pattern_overrides_scratch.len(), TRACKS);
    assert_eq!(restored.last_pattern_overrides.len(), TRACKS);
    assert_eq!(restored.per_track_last_abs_step.len(), TRACKS);
    assert_eq!(restored.per_track_last_time_div_bits.len(), TRACKS);
    assert!(restored.engine.scratch_notes.capacity() > 0);
    assert!(restored.engine.deferred_events.capacity() > 0);
    assert!(restored.engine.deferred_cv_events.capacity() > 0);
    assert!(restored.engine.active_notes.capacity() > 0);
    assert!(restored.engine.active_slides.capacity() > 0);
    assert!(restored.recorder.recording_notes.capacity() > 0);

    let snapshot = |n: &SequencerNode| {
        (
            n.per_track_events
                .iter()
                .map(|v| (v.capacity(), v.as_ptr() as usize))
                .collect::<alloc::vec::Vec<_>>(),
            (
                n.engine.scratch_notes.capacity(),
                n.engine.scratch_notes.as_ptr() as usize,
            ),
            (
                n.engine.deferred_events.capacity(),
                n.engine.deferred_events.as_ptr() as usize,
            ),
            (
                n.engine.deferred_cv_events.capacity(),
                n.engine.deferred_cv_events.as_ptr() as usize,
            ),
        )
    };
    let before = snapshot(&restored);

    crate::buffer_pool::set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let mut transport = Transport {
        playing: true,
        bpm: BPM,
        ..Transport::default()
    };
    {
        let warm_in = pool.get_data_batch(0);
        let c_warm = ProcessContext {
            transport: &transport,
            sample_rate: SR_HZ,
            ..ProcessContext::default()
        };
        orig.process_buffer_impl(warm_in, FRAMES, &mut pool, &c_warm)
            .return_to_pool(&mut pool);
    }
    crate::buffer_pool::set_allow_pool_expansion(false);

    let mut fired_step0 = false;
    for pos_samples in [0_i64, STEP1_SAMPLE] {
        transport.position_samples = pos_samples;
        let ctx = ProcessContext {
            transport: &transport,
            sample_rate: SR_HZ,
            ..ProcessContext::default()
        };
        let out = {
            #[cfg(feature = "std")]
            let _rt_guard = crate::safety::RealTimeGuard::new();
            let seq_in = pool.get_data_batch(0);
            restored.process_buffer_impl(seq_in, FRAMES, &mut pool, &ctx)
        };
        if pos_samples == 0
            && let Some(DataValue::Midi(midi)) = out.get(0)
        {
            fired_step0 = midi
                .as_vec()
                .iter()
                .any(|ev| matches!(ev.event, MidiEvent::NoteOn { note: NOTE_C4, .. }));
        }
        {
            #[cfg(feature = "std")]
            let _rt_guard = crate::safety::RealTimeGuard::new();
            out.return_to_pool(&mut pool);
        }
    }
    assert!(
        fired_step0,
        "deserialized + activated node must fire NoteOn inside RealTimeGuard"
    );
    assert_eq!(snapshot(&restored), before);
}

#[test]
fn test_length_and_pattern_overrides_respect_silent_gain_and_non_finite_samples() {
    use crate::{
        buffer_pool::PooledBuffer,
        graph::{AudioBuffer, AudioBufferPool, DataBatch, DataValue},
        modules::clip_launcher::CLIP_STOPPED_CV,
    };

    const TRACKS: usize = 4;
    const PORT_OFFSET: usize = 11;
    const CHANNELS_MONO: usize = 1;
    const FRAMES: usize = 4;
    const HALF_GAIN: f32 = 0.5;
    const STOPPED_PAT: i32 = -1;

    let make_buf = |raw_val: f32, silent: bool, gain: f32| -> AudioBuffer {
        let mut buf = AudioBuffer::from_pooled(
            PooledBuffer::new(alloc::vec![raw_val; FRAMES]),
            CHANNELS_MONO,
        );
        buf.silent = silent;
        buf.set_gain(gain);
        buf
    };

    let mut node = make_test_node(TRACKS);
    let mut pool = AudioBufferPool::new();
    let total_inputs = PORT_OFFSET + TRACKS * 2;
    let mut batch = DataBatch::with_capacity_and_pool(total_inputs, &mut pool);
    for _ in 0..total_inputs {
        batch.push_with_pool(DataValue::None, &mut pool);
    }

    for (idx, val) in [
        (PORT_OFFSET, DataValue::Audio(make_buf(12.0, true, 1.0))),
        (
            PORT_OFFSET + 1,
            DataValue::Audio(make_buf(16.0, false, HALF_GAIN)),
        ),
        (
            PORT_OFFSET + 2,
            DataValue::Audio(make_buf(f32::INFINITY, false, 1.0)),
        ),
        (
            PORT_OFFSET + 3,
            DataValue::Audio(make_buf(f32::NAN, false, 1.0)),
        ),
        (
            PORT_OFFSET + TRACKS,
            DataValue::Audio(make_buf(CLIP_STOPPED_CV, true, 1.0)),
        ),
        (
            PORT_OFFSET + TRACKS + 1,
            DataValue::Audio(make_buf(6.0, false, HALF_GAIN)),
        ),
        (
            PORT_OFFSET + TRACKS + 2,
            DataValue::Audio(make_buf(-200.0, false, HALF_GAIN)),
        ),
        (
            PORT_OFFSET + TRACKS + 3,
            DataValue::Control(f32::NEG_INFINITY),
        ),
    ] {
        // Assign directly into the batch slice so DataBatch::set's pre-sanitizer does not
        // mask non-finite NaN/+-Inf handling inside resolve_{length,pattern}_overrides.
        batch.0.as_vec_mut()[idx] = val;
    }

    let mut length_overrides = alloc::vec::Vec::new();
    node.resolve_length_overrides(&batch, &mut length_overrides);
    node.resolve_pattern_overrides(&batch);
    assert_eq!(length_overrides, alloc::vec![Some(0), Some(8), None, None]);
    assert_eq!(
        *node.pattern_overrides_scratch,
        alloc::vec![Some(0), Some(3), Some(STOPPED_PAT), None]
    );

    for non_finite in [f32::INFINITY, f32::NAN] {
        batch.0.as_vec_mut()[PORT_OFFSET + TRACKS + 3] = DataValue::Control(non_finite);
        node.resolve_pattern_overrides(&batch);
        assert_eq!(node.pattern_overrides_scratch[3], None);
    }
    batch.return_to_pool(&mut pool);
}
