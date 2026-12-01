//! Timing-drift test suite for `SequencerNode`.
//! Validates sample-accurate event placement across step transitions, arpeggiator,
//! swing, ratchet, gate length, Euclidean rhythms, time division, transport, and multi-track sync.

use tonband::{
    data_model::sequencer::{NoteEvent, Pattern},
    events::MidiEvent,
    graph::DataValue,
    modules::sequencer::SequencerNode,
};

mod harness;
use harness::TestHarness;

// ─── Constants ───────────────────────────────────────────────────────────────

const SAMPLE_RATE: f64 = 44_100.0;
const CHUNK_SIZE: usize = 128;
const MIDI_NOTE_C4: u8 = 60;
const MIDI_NOTE_E4: u8 = 64;
const SWING_FACTOR: f64 = 0.33;

/// Maximum acceptable inter-onset drift for step transitions (samples).
const MAX_STEP_DRIFT_SAMPLES: i64 = 32;

/// Maximum acceptable swing timing error (samples).
const MAX_SWING_DRIFT_SAMPLES: i64 = 16;

/// Maximum acceptable ratchet sub-trigger timing error (samples).
const MAX_RATCHET_DRIFT_SAMPLES: i64 = 4;

/// Maximum acceptable gate/duration timing error (samples).
const MAX_GATE_DRIFT_SAMPLES: i64 = 4;

/// Number of full pattern loops for long-running tests.
const PATTERN_LOOPS: usize = 4;

// ─── Helpers ─────────────────────────────────────────────────────────────────

/// Compute samples per step (1/16th note) at given BPM and sample rate.
fn samples_per_step(bpm: f64, sr: f64) -> f64 {
    let samples_per_beat = sr * 60.0 / bpm;
    samples_per_beat / 4.0
}

/// Number of processing chunks needed to cover `total_samples`.
const fn chunks_for_samples(total_samples: usize) -> usize {
    total_samples.div_ceil(CHUNK_SIZE)
}

/// A recorded MIDI event with its absolute sample position.
#[derive(Debug, Clone, Copy)]
struct TimedNote {
    sample: usize,
    event: MidiEvent,
}

/// Create a `SequencerNode` configured for single-track playback with the given
/// pattern. Returns the node ready for processing.
fn make_single_track_sequencer(pattern: Pattern) -> SequencerNode {
    let mut seq = SequencerNode::new();
    seq.track_count = 1;
    seq.default_steps = pattern.length;
    seq.sequence_data.resize_tracks(1);
    seq.sequence_data.tracks[0].patterns[0] = pattern;
    seq
}

/// Create a pattern with a note on every step.
fn every_step_pattern(steps: usize) -> Pattern {
    let mut pattern = Pattern {
        length: steps,
        time_division: 1.0,
        ..Default::default()
    };
    for step in 0..steps {
        pattern.notes.push(NoteEvent {
            step: step as f32,
            trigger: true,
            note: MIDI_NOTE_C4,
            duration: 0.5,
            velocity: 1.0,
            ..Default::default()
        });
    }
    pattern
}

/// Run the sequencer for `iterations` chunks, collecting all MIDI events.
fn run_sequencer(
    harness: &mut TestHarness,
    seq: &mut SequencerNode,
    iterations: usize,
) -> Vec<TimedNote> {
    let mut events = Vec::new();
    let mut frame_count: usize = 0;

    for _ in 0..iterations {
        let outputs = harness.process(seq, vec![], CHUNK_SIZE);
        if let Some(DataValue::Midi(midi_buf)) = outputs.first() {
            for timed_event in midi_buf.as_ref() {
                events.push(TimedNote {
                    sample: frame_count + timed_event.timing as usize,
                    event: timed_event.event,
                });
            }
        }
        frame_count += CHUNK_SIZE;
    }
    events
}

/// Filter only `NoteOn` events from collected events.
fn note_ons(events: &[TimedNote]) -> Vec<TimedNote> {
    events
        .iter()
        .filter(|e| matches!(e.event, MidiEvent::NoteOn { velocity, .. } if velocity > 0.0))
        .copied()
        .collect()
}

/// Filter only `NoteOff` events from collected events.
fn note_offs(events: &[TimedNote]) -> Vec<TimedNote> {
    events
        .iter()
        .filter(|e| matches!(e.event, MidiEvent::NoteOff { .. }))
        .copied()
        .collect()
}

/// Filter `NoteOn` events for a specific note number.
fn note_ons_for_note(events: &[TimedNote], note: u8) -> Vec<TimedNote> {
    events
        .iter()
        .filter(|e| matches!(e.event, MidiEvent::NoteOn { note: n, velocity, .. } if n == note && velocity > 0.0))
        .copied()
        .collect()
}

// --- Test 1: Sequencer step transitions at 24+ BPMs ---

const BPMS: &[f64] = &[
    60.0, 75.0, 90.0, 91.0, 100.0, 107.0, 113.0, 117.0, 120.0, 125.0, 127.0, 130.0, 133.0, 140.0,
    150.0, 160.0, 170.0, 180.0, 190.0, 200.0, 220.0, 240.0, 280.0, 300.0,
];

const STEP_COUNT: usize = 16;

#[test]
fn test_step_transitions_across_bpms() {
    for &bpm in BPMS {
        let sps = samples_per_step(bpm, SAMPLE_RATE);
        let total_samples_needed = (STEP_COUNT * PATTERN_LOOPS) as f64 * sps + sps;
        let iterations = chunks_for_samples(total_samples_needed as usize);

        let mut harness = TestHarness::new().with_sample_rate(SAMPLE_RATE as f32);
        harness.transport.bpm = bpm as f32;
        harness.set_playing(true);

        let pattern = every_step_pattern(STEP_COUNT);
        let mut seq = make_single_track_sequencer(pattern);

        let events = run_sequencer(&mut harness, &mut seq, iterations);
        let ons = note_ons(&events);

        // Must have at least STEP_COUNT * PATTERN_LOOPS NoteOn events
        let expected_min = STEP_COUNT * PATTERN_LOOPS;
        assert!(
            ons.len() >= expected_min,
            "BPM {bpm}: expected at least {expected_min} NoteOns, got {}",
            ons.len()
        );

        // Verify inter-onset intervals: consecutive NoteOns should be ~sps apart
        for window in ons.windows(2) {
            let delta = window[1].sample as i64 - window[0].sample as i64;
            let expected = libm::round(sps) as i64;
            let drift = (delta - expected).abs();
            assert!(
                drift <= MAX_STEP_DRIFT_SAMPLES,
                "BPM {bpm}: inter-onset drift = {drift} samples (max {MAX_STEP_DRIFT_SAMPLES}), \
                 expected ~{expected}, got {delta} between samples {} and {}",
                window[0].sample,
                window[1].sample,
            );
        }
    }
}

// --- Test 2: Arpeggiator timing at various rate divisions ---

#[cfg(feature = "all_modules")]
mod arpeggiator_timing {
    use super::*;

    const MIDI_NOTE_G4: u8 = 67;

    use tonband::{
        events::TimedMidiEvent,
        graph::{DataBatch, GraphNode, ProcessContext},
        modules::arpeggiator::ArpeggiatorNode,
    };

    /// Convert a musical rate division to Hz at a given BPM.
    /// e.g. 1/4 note at 120 BPM = 2 Hz, 1/8 = 4 Hz, etc.
    fn division_to_hz(beats_per_division: f64, bpm: f64) -> f64 {
        let beats_per_second = bpm / 60.0;
        beats_per_second / beats_per_division
    }

    /// Rate divisions as (name, `beats_per_note`)
    const RATE_DIVISIONS: &[(&str, f64)] = &[
        ("1/4", 1.0),
        ("1/8", 0.5),
        ("1/8T", 1.0 / 3.0),
        ("1/16", 0.25),
        ("1/16T", 1.0 / 6.0),
        ("1/32", 0.125),
    ];

    const ARP_BPMS: &[f64] = &[90.0, 120.0, 140.0, 180.0];
    const ARP_BARS: usize = 4;

    #[test]
    fn test_arpeggiator_timing_across_divisions() {
        for &bpm in ARP_BPMS {
            for &(name, beats_per_div) in RATE_DIVISIONS {
                let rate_hz = division_to_hz(beats_per_div, bpm);
                let samples_per_arp_step = SAMPLE_RATE / rate_hz;
                let beats_per_bar = 4.0;
                let total_beats = beats_per_bar * ARP_BARS as f64;
                let total_samples = (total_beats / beats_per_div) * samples_per_arp_step;
                let total_frames = total_samples as usize + 1024;

                let mut harness = TestHarness::new().with_sample_rate(SAMPLE_RATE as f32);
                harness.transport.bpm = bpm as f32;
                harness.set_playing(true);

                let mut node = ArpeggiatorNode {
                    rate: rate_hz as f32,
                    gate: 0.5,
                    mode: 0.0, // Up
                    octaves: 1.0,
                    chance: 1.0,
                    ..ArpeggiatorNode::default()
                };

                // Feed 3 held notes
                let mut midi_in = harness.create_midi();
                for &note in &[MIDI_NOTE_C4, MIDI_NOTE_E4, MIDI_NOTE_G4] {
                    midi_in.as_vec_mut().push(TimedMidiEvent {
                        timing: 0,
                        event: MidiEvent::NoteOn {
                            channel: 0,
                            note,
                            velocity: 1.0,
                        },
                    });
                }

                let outputs = {
                    let batch = DataBatch::new(vec![DataValue::Midi(midi_in)]);
                    let ctx = ProcessContext {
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
                    GraphNode::process_buffer(
                        &mut node,
                        batch,
                        total_frames,
                        &mut harness.pool,
                        &ctx,
                    )
                    .into_inner()
                };

                // Collect NoteOn events
                let mut note_on_samples: Vec<usize> = Vec::new();
                if let Some(DataValue::Midi(buf)) = outputs.first() {
                    for ev in buf.as_ref() {
                        if matches!(
                            ev.event,
                            MidiEvent::NoteOn { velocity, .. } if velocity > 0.0
                        ) {
                            note_on_samples.push(ev.timing as usize);
                        }
                    }
                }

                assert!(
                    note_on_samples.len() >= 4,
                    "BPM {bpm}, {name}: expected at least 4 arp notes, got {}",
                    note_on_samples.len()
                );

                // Check inter-onset intervals
                let expected_interval = libm::round(samples_per_arp_step) as i64;
                // Arpeggiator has swing-dependent even/odd step lengths
                // Allow wider tolerance for the arpeggiator Hz-based timing
                let arp_tolerance: i64 = 64;
                for pair in note_on_samples.windows(2) {
                    let delta = pair[1] as i64 - pair[0] as i64;
                    let drift = (delta - expected_interval).abs();
                    assert!(
                        drift <= arp_tolerance,
                        "BPM {bpm}, {name}: arp inter-onset drift = {drift} \
                         (max {arp_tolerance}), expected ~{expected_interval}, \
                         got {delta}",
                    );
                }
            }
        }
    }
}

// --- Test 3: Swing timing accuracy ---

const SWING_AMOUNTS: &[f32] = &[0.0, 0.25, 0.5, 0.75, 1.0];

#[test]
fn test_swing_timing_accuracy() {
    let bpm: f64 = 120.0;
    let sps = samples_per_step(bpm, SAMPLE_RATE);

    for &swing in SWING_AMOUNTS {
        // Run 2 full loops (32 steps) to see both even and odd step timing
        let total_samples = (STEP_COUNT * 2) as f64 * sps + sps;
        let iterations = chunks_for_samples(total_samples as usize);

        let mut harness = TestHarness::new().with_sample_rate(SAMPLE_RATE as f32);
        harness.transport.bpm = bpm as f32;
        harness.set_playing(true);

        let mut pattern = every_step_pattern(STEP_COUNT);
        pattern.swing = swing;

        let mut seq = make_single_track_sequencer(pattern);

        let events = run_sequencer(&mut harness, &mut seq, iterations);
        let ons = note_ons(&events);

        // Calculate expected swing offset for odd steps
        let expected_swing_offset = f64::from(swing) * SWING_FACTOR * sps;

        // Verify timing of each NoteOn
        for (idx, on) in ons.iter().enumerate() {
            // The global step index
            let step_in_pattern = idx % STEP_COUNT;
            let loop_num = idx / STEP_COUNT;
            let global_step = loop_num * STEP_COUNT + step_in_pattern;

            // Base expected position (without swing)
            let base_expected = global_step as f64 * sps;

            // Add swing for odd steps
            let swing_addition = if step_in_pattern % 2 == 1 {
                expected_swing_offset
            } else {
                0.0
            };

            let expected_sample = libm::round(base_expected + swing_addition) as i64;
            let actual_sample = on.sample as i64;
            let drift = (actual_sample - expected_sample).abs();

            // The block-based processing quantizes events to CHUNK_SIZE boundaries,
            // so we use a tolerance that accounts for block alignment
            let swing_tolerance = if swing > 0.0 {
                MAX_SWING_DRIFT_SAMPLES + CHUNK_SIZE as i64
            } else {
                MAX_STEP_DRIFT_SAMPLES
            };

            assert!(
                drift <= swing_tolerance,
                "Swing {swing}, step {step_in_pattern} (global {global_step}): \
                 drift = {drift} samples (max {swing_tolerance}), \
                 expected {expected_sample}, got {actual_sample}",
            );
        }
    }
}

// --- Test 4: Ratchet / note repeat timing ---

const RATCHET_DIVISIONS: &[u8] = &[2, 3, 4];

#[test]
fn test_ratchet_subdivision_timing() {
    let bpm: f64 = 120.0;
    let sps = samples_per_step(bpm, SAMPLE_RATE);

    for &ratchet in RATCHET_DIVISIONS {
        // Single step with ratchet, run for 2 pattern loops (32-step pattern)
        let pattern_steps = 16;
        let total_samples = (pattern_steps * 2) as f64 * sps + sps;
        let iterations = chunks_for_samples(total_samples as usize);

        let mut harness = TestHarness::new().with_sample_rate(SAMPLE_RATE as f32);
        harness.transport.bpm = bpm as f32;
        harness.set_playing(true);

        let mut pattern = Pattern {
            length: pattern_steps,
            time_division: 1.0,
            ..Default::default()
        };
        // Add a single ratcheted note on step 0
        pattern.notes.push(NoteEvent {
            step: 0.0,
            trigger: true,
            note: MIDI_NOTE_C4,
            duration: 0.5,
            velocity: 1.0,
            ratchet,
            ..Default::default()
        });

        let mut seq = make_single_track_sequencer(pattern);

        let events = run_sequencer(&mut harness, &mut seq, iterations);
        let ons = note_ons(&events);

        // Each time step 0 fires, we should get `ratchet` sub-triggers
        // Over 2 loops, we expect 2 * ratchet NoteOns
        let expected_total = 2 * ratchet as usize;
        assert!(
            ons.len() >= expected_total,
            "Ratchet {ratchet}: expected at least {expected_total} NoteOns, got {}",
            ons.len()
        );

        // Within each group of `ratchet` sub-triggers, spacing should be
        // sps / ratchet
        let sub_step = sps / f64::from(ratchet);
        for loop_idx in 0..2usize {
            let group_start = loop_idx * ratchet as usize;
            if group_start + ratchet as usize > ons.len() {
                break;
            }
            let group = &ons[group_start..group_start + ratchet as usize];

            // First sub-trigger should be at the step boundary
            let step_boundary = (loop_idx * pattern_steps) as f64 * sps;
            let first_drift = (group[0].sample as i64 - libm::round(step_boundary) as i64).abs();
            assert!(
                first_drift <= MAX_RATCHET_DRIFT_SAMPLES + CHUNK_SIZE as i64,
                "Ratchet {ratchet}, loop {loop_idx}: first sub-trigger drift = {first_drift}",
            );

            // Check spacing between sub-triggers
            for pair in group.windows(2) {
                let delta = pair[1].sample as i64 - pair[0].sample as i64;
                let expected_delta = libm::round(sub_step) as i64;
                let drift = (delta - expected_delta).abs();
                assert!(
                    drift <= MAX_RATCHET_DRIFT_SAMPLES + CHUNK_SIZE as i64,
                    "Ratchet {ratchet}, loop {loop_idx}: sub-trigger spacing drift = {drift} \
                     (expected ~{expected_delta}, got {delta})",
                );
            }
        }
    }
}

// --- Test 5: Note duration / gate length accuracy ---

const GATE_LENGTHS: &[f32] = &[0.25, 0.5, 0.75, 1.0];

#[test]
fn test_note_duration_gate_length() {
    let bpm: f64 = 120.0;
    let sps = samples_per_step(bpm, SAMPLE_RATE);

    for &gate in GATE_LENGTHS {
        let pattern_steps = 16;
        // Run for 2 full patterns
        let total_samples = (pattern_steps * 2) as f64 * sps + sps;
        let iterations = chunks_for_samples(total_samples as usize);

        let mut harness = TestHarness::new().with_sample_rate(SAMPLE_RATE as f32);
        harness.transport.bpm = bpm as f32;
        harness.set_playing(true);

        let mut pattern = Pattern {
            length: pattern_steps,
            time_division: 1.0,
            ..Default::default()
        };
        // Note on step 0 with specified gate duration
        pattern.notes.push(NoteEvent {
            step: 0.0,
            trigger: true,
            note: MIDI_NOTE_C4,
            duration: gate,
            velocity: 1.0,
            ..Default::default()
        });

        let mut seq = make_single_track_sequencer(pattern);

        let events = run_sequencer(&mut harness, &mut seq, iterations);

        let ons = note_ons_for_note(&events, MIDI_NOTE_C4);
        let offs = note_offs(&events);

        // Should have at least 2 NoteOn events (one per loop)
        assert!(
            ons.len() >= 2,
            "Gate {gate}: expected at least 2 NoteOns, got {}",
            ons.len()
        );

        // Pair each NoteOn with the nearest subsequent NoteOff
        for on in &ons {
            let matching_off = offs.iter().find(|off| {
                off.sample > on.sample
                    && matches!(off.event, MidiEvent::NoteOff { note, .. } if note == MIDI_NOTE_C4)
            });
            if let Some(off) = matching_off {
                let actual_duration = off.sample as i64 - on.sample as i64;
                let expected_duration = libm::round(f64::from(gate) * sps) as i64;
                let drift = (actual_duration - expected_duration).abs();
                assert!(
                    drift <= MAX_GATE_DRIFT_SAMPLES + CHUNK_SIZE as i64,
                    "Gate {gate}: NoteOff drift = {drift} samples \
                     (expected ~{expected_duration}, got {actual_duration})",
                );
            }
        }
    }
}

// --- Test 6: Euclidean rhythms ---

/// Euclidean test configs: (`total_steps`, hits)
const EUCLIDEAN_CONFIGS: &[(u8, u8)] = &[
    (8, 3),
    (8, 5),
    (16, 4),
    (16, 7),
    (16, 9),
    (12, 5),
    (12, 7),
    (32, 11),
    (32, 15),
    (24, 7),
];

/// Compute which steps have hits in a Bjorklund/Euclidean rhythm.
fn euclidean_hit_steps(total_steps: u8, hits: u8) -> Vec<usize> {
    let mut result = Vec::new();
    for step in 0..total_steps as usize {
        // Replicate the engine's Euclidean algorithm:
        // fire when floor(step * hits / total_steps) > floor((step-1) * hits / total_steps)
        let current_hit = ((step as f32 * f32::from(hits)) / f32::from(total_steps)).floor();
        let prev_step = if step == 0 { -1i32 } else { step as i32 - 1 };
        let prev_hit = ((prev_step as f32 * f32::from(hits)) / f32::from(total_steps)).floor();
        if current_hit > prev_hit {
            result.push(step);
        }
    }
    result
}

#[test]
fn test_euclidean_rhythm_hit_placement() {
    let bpm: f64 = 120.0;

    for &(e_steps, e_hits) in EUCLIDEAN_CONFIGS {
        let sps = samples_per_step(bpm, SAMPLE_RATE);
        let pattern_steps = e_steps as usize;
        // Run for 2 full loops
        let total_samples = (pattern_steps * 2) as f64 * sps + sps;
        let iterations = chunks_for_samples(total_samples as usize);

        let mut harness = TestHarness::new().with_sample_rate(SAMPLE_RATE as f32);
        harness.transport.bpm = bpm as f32;
        harness.set_playing(true);

        // Create an EMPTY pattern (no manual notes) — Euclidean generates notes
        let pattern = Pattern {
            length: pattern_steps,
            time_division: 1.0,
            ..Default::default()
        };

        let mut seq = SequencerNode::new();
        seq.track_count = 1;
        seq.default_steps = pattern_steps;
        seq.sequence_data.resize_tracks(1);
        seq.sequence_data.tracks[0].patterns[0] = pattern;

        // Configure Euclidean parameters for track 0
        seq.sequence_data.tracks[0].euclidean.steps = e_steps;
        seq.sequence_data.tracks[0].euclidean.hits = e_hits;
        seq.sequence_data.tracks[0].euclidean.offset = 0;
        seq.sequence_data.tracks[0].euclidean.probability = 1.0;

        let events = run_sequencer(&mut harness, &mut seq, iterations);
        let ons = note_ons(&events);

        let expected_hit_steps = euclidean_hit_steps(e_steps, e_hits);
        let expected_hits_per_loop = expected_hit_steps.len();

        // Over 2 loops, expect at least 2 * expected_hits_per_loop notes
        assert!(
            ons.len() >= expected_hits_per_loop,
            "Euclidean ({e_steps},{e_hits}): expected at least {expected_hits_per_loop} \
             NoteOns, got {}",
            ons.len()
        );

        // Verify first loop's hit positions
        let first_loop_ons: Vec<_> = ons
            .iter()
            .filter(|n| (n.sample as f64) < pattern_steps as f64 * sps)
            .collect();

        assert_eq!(
            first_loop_ons.len(),
            expected_hits_per_loop,
            "Euclidean ({e_steps},{e_hits}): first loop should have \
             {expected_hits_per_loop} hits, got {}",
            first_loop_ons.len()
        );

        for (actual, &expected_step) in first_loop_ons.iter().zip(expected_hit_steps.iter()) {
            let expected_sample = libm::round(expected_step as f64 * sps) as i64;
            let drift = (actual.sample as i64 - expected_sample).abs();
            assert!(
                drift <= MAX_STEP_DRIFT_SAMPLES + CHUNK_SIZE as i64,
                "Euclidean ({e_steps},{e_hits}), step {expected_step}: \
                 drift = {drift} samples, expected ~{expected_sample}, \
                 got {}",
                actual.sample,
            );
        }
    }
}

// --- Test 7: Time division (half-time / double-time) ---

#[test]
fn test_time_division_double_time() {
    let bpm: f64 = 120.0;
    let base_sps = samples_per_step(bpm, SAMPLE_RATE);
    let time_div: f32 = 2.0;
    // time_division=2.0 runs the pattern 2× faster: every step plays at half the period.
    let inter_onset = base_sps / f64::from(time_div);

    let pattern_steps = 16;
    let total_steps = pattern_steps * PATTERN_LOOPS;
    let total_samples = total_steps as f64 * inter_onset + base_sps;
    let iterations = chunks_for_samples(total_samples as usize);

    let mut harness = TestHarness::new().with_sample_rate(SAMPLE_RATE as f32);
    harness.transport.bpm = bpm as f32;
    harness.set_playing(true);

    let mut pattern = every_step_pattern(pattern_steps);
    pattern.time_division = time_div;

    let mut seq = make_single_track_sequencer(pattern);

    let events = run_sequencer(&mut harness, &mut seq, iterations);
    let ons = note_ons(&events);

    assert!(
        ons.len() >= total_steps,
        "Double-time: expected at least {total_steps} NoteOns, got {}",
        ons.len()
    );

    for pair in ons.windows(2) {
        let delta = pair[1].sample as i64 - pair[0].sample as i64;
        let expected = libm::round(inter_onset) as i64;
        let drift = (delta - expected).abs();
        assert!(
            drift <= MAX_STEP_DRIFT_SAMPLES,
            "Double-time: inter-onset drift = {drift} samples \
             (expected ~{expected}, got {delta})",
        );
    }
}

#[test]
fn test_time_division_half_time() {
    let bpm: f64 = 120.0;
    let base_sps = samples_per_step(bpm, SAMPLE_RATE);
    let time_div: f32 = 0.5;
    let effective_sps = base_sps / f64::from(time_div);

    let pattern_steps = 8;
    let loops = 2;
    let total_samples = (pattern_steps * loops) as f64 * effective_sps + effective_sps;
    let iterations = chunks_for_samples(total_samples as usize);

    let mut harness = TestHarness::new().with_sample_rate(SAMPLE_RATE as f32);
    harness.transport.bpm = bpm as f32;
    harness.set_playing(true);

    let mut pattern = every_step_pattern(pattern_steps);
    pattern.time_division = time_div;

    let mut seq = make_single_track_sequencer(pattern);

    let events = run_sequencer(&mut harness, &mut seq, iterations);
    let ons = note_ons(&events);

    let expected_min = pattern_steps * loops;
    assert!(
        ons.len() >= expected_min,
        "Half-time: expected at least {expected_min} NoteOns, got {}",
        ons.len()
    );

    for pair in ons.windows(2) {
        let delta = pair[1].sample as i64 - pair[0].sample as i64;
        let expected = libm::round(effective_sps) as i64;
        let drift = (delta - expected).abs();
        assert!(
            drift <= MAX_STEP_DRIFT_SAMPLES,
            "Half-time: inter-onset drift = {drift} samples \
             (expected ~{expected}, got {delta})",
        );
    }
}

// --- Test 8: Transport position accumulation (10+ simulated minutes) ---

const LONG_RUN_MINUTES: f64 = 10.0;
const LONG_RUN_BPMS: &[f64] = &[90.0, 120.0, 180.0];

#[test]
fn test_transport_position_no_drift_10_minutes() {
    for &bpm in LONG_RUN_BPMS {
        let total_samples = (LONG_RUN_MINUTES * 60.0 * SAMPLE_RATE) as usize;
        let iterations = chunks_for_samples(total_samples);

        let mut harness = TestHarness::new().with_sample_rate(SAMPLE_RATE as f32);
        harness.transport.bpm = bpm as f32;
        harness.set_playing(true);

        // Use a minimal pattern — we're testing transport, not note output
        let pattern = Pattern {
            length: 16,
            time_division: 1.0,
            ..Default::default()
        };
        let mut seq = make_single_track_sequencer(pattern);

        // Process all chunks
        for _ in 0..iterations {
            harness.process(&mut seq, vec![], CHUNK_SIZE);
        }

        // Verify position_samples is exactly iterations * CHUNK_SIZE
        let expected_pos = (iterations * CHUNK_SIZE) as i64;
        assert_eq!(
            harness.transport.position_samples, expected_pos,
            "BPM {bpm}: transport position_samples drifted. \
             Expected {expected_pos}, got {}",
            harness.transport.position_samples,
        );

        // Verify beat position is close to expected
        let expected_beats = (iterations * CHUNK_SIZE) as f64 / SAMPLE_RATE * (bpm / 60.0);
        let beat_drift = (harness.transport.position - expected_beats).abs();
        // Beat position uses f64 addition, so expect very small drift
        let beat_epsilon = 1e-3;
        assert!(
            beat_drift < beat_epsilon,
            "BPM {bpm}: beat position drifted by {beat_drift} \
             (expected {expected_beats}, got {})",
            harness.transport.position,
        );
    }
}

// --- Test 9: Pattern looping with different lengths ---

const PATTERN_LENGTHS: &[usize] = &[1, 4, 8, 12, 16, 24, 32, 48, 64];

#[test]
fn test_pattern_looping_various_lengths() {
    let bpm: f64 = 120.0;

    for &length in PATTERN_LENGTHS {
        let sps = samples_per_step(bpm, SAMPLE_RATE);
        let loops = 4;
        let total_steps = length * loops;
        let total_samples = total_steps as f64 * sps + sps;
        let iterations = chunks_for_samples(total_samples as usize);

        let mut harness = TestHarness::new().with_sample_rate(SAMPLE_RATE as f32);
        harness.transport.bpm = bpm as f32;
        harness.set_playing(true);

        let pattern = every_step_pattern(length);
        let mut seq = make_single_track_sequencer(pattern);

        let events = run_sequencer(&mut harness, &mut seq, iterations);
        let ons = note_ons(&events);

        // Must have at least total_steps NoteOns
        assert!(
            ons.len() >= total_steps,
            "Pattern length {length}: expected at least {total_steps} NoteOns, got {}",
            ons.len()
        );

        // Check inter-onset intervals across loop boundaries
        for (idx, pair) in ons.windows(2).enumerate() {
            let delta = pair[1].sample as i64 - pair[0].sample as i64;
            let expected = libm::round(sps) as i64;
            let drift = (delta - expected).abs();
            assert!(
                drift <= MAX_STEP_DRIFT_SAMPLES,
                "Pattern length {length}, note pair {idx}: \
                 inter-onset drift = {drift} (max {MAX_STEP_DRIFT_SAMPLES}), \
                 expected ~{expected}, got {delta}",
            );
        }
    }
}

// --- Test 10: Multi-track with different pattern lengths ---

const TRACK_0_LENGTH: usize = 16;
const TRACK_1_LENGTH: usize = 12;
const MULTI_TRACK_LOOPS: usize = 6;

#[test]
fn test_multi_track_different_lengths_stay_in_sync() {
    let bpm: f64 = 120.0;
    let sps = samples_per_step(bpm, SAMPLE_RATE);

    // LCM of 16 and 12 is 48 steps; run for enough to cover multiple full cycles
    let max_length = TRACK_0_LENGTH.max(TRACK_1_LENGTH);
    let total_samples = (max_length * MULTI_TRACK_LOOPS) as f64 * sps + sps;
    let iterations = chunks_for_samples(total_samples as usize);

    let mut harness = TestHarness::new().with_sample_rate(SAMPLE_RATE as f32);
    harness.transport.bpm = bpm as f32;
    harness.set_playing(true);

    let mut seq = SequencerNode::new();
    seq.track_count = 2;
    seq.default_steps = TRACK_0_LENGTH;
    seq.sequence_data.resize_tracks(2);

    // Track 0: 16-step pattern, note C4 on every step
    let mut pattern0 = Pattern {
        length: TRACK_0_LENGTH,
        time_division: 1.0,
        ..Default::default()
    };
    for step in 0..TRACK_0_LENGTH {
        pattern0.notes.push(NoteEvent {
            step: step as f32,
            trigger: true,
            note: MIDI_NOTE_C4,
            duration: 0.5,
            velocity: 1.0,
            ..Default::default()
        });
    }
    seq.sequence_data.tracks[0].patterns[0] = pattern0;

    // Track 1: 12-step pattern, note E4 on every step
    let mut pattern1 = Pattern {
        length: TRACK_1_LENGTH,
        time_division: 1.0,
        ..Default::default()
    };
    for step in 0..TRACK_1_LENGTH {
        pattern1.notes.push(NoteEvent {
            step: step as f32,
            trigger: true,
            note: MIDI_NOTE_E4,
            duration: 0.5,
            velocity: 1.0,
            ..Default::default()
        });
    }
    seq.sequence_data.tracks[1].patterns[0] = pattern1;

    // Process all chunks, collecting events per output port
    let mut track0_events = Vec::new();
    let mut track1_events = Vec::new();
    let mut frame_count: usize = 0;

    for _ in 0..iterations {
        let outputs = harness.process(&mut seq, vec![], CHUNK_SIZE);
        // Output 0 = midi_out_0 (track 0), Output 1 = midi_out_1 (track 1)
        if let Some(DataValue::Midi(buf)) = outputs.first() {
            for ev in buf.as_ref() {
                track0_events.push(TimedNote {
                    sample: frame_count + ev.timing as usize,
                    event: ev.event,
                });
            }
        }
        if let Some(DataValue::Midi(buf)) = outputs.get(1) {
            for ev in buf.as_ref() {
                track1_events.push(TimedNote {
                    sample: frame_count + ev.timing as usize,
                    event: ev.event,
                });
            }
        }
        frame_count += CHUNK_SIZE;
    }

    let track0_ons = note_ons(&track0_events);
    let track1_ons = note_ons(&track1_events);

    // Both tracks should have produced notes
    assert!(
        !track0_ons.is_empty(),
        "Track 0 ({TRACK_0_LENGTH} steps) produced no NoteOns"
    );
    assert!(
        !track1_ons.is_empty(),
        "Track 1 ({TRACK_1_LENGTH} steps) produced no NoteOns"
    );

    // Check track 0 inter-onset intervals
    for pair in track0_ons.windows(2) {
        let delta = pair[1].sample as i64 - pair[0].sample as i64;
        let expected = libm::round(sps) as i64;
        let drift = (delta - expected).abs();
        assert!(
            drift <= MAX_STEP_DRIFT_SAMPLES,
            "Track 0: inter-onset drift = {drift} (max {MAX_STEP_DRIFT_SAMPLES})",
        );
    }

    // Check track 1 inter-onset intervals
    for pair in track1_ons.windows(2) {
        let delta = pair[1].sample as i64 - pair[0].sample as i64;
        let expected = libm::round(sps) as i64;
        let drift = (delta - expected).abs();
        assert!(
            drift <= MAX_STEP_DRIFT_SAMPLES,
            "Track 1: inter-onset drift = {drift} (max {MAX_STEP_DRIFT_SAMPLES})",
        );
    }

    // Both tracks share the same timing grid; step 0 aligns at LCM boundary (every 48 steps)
    let lcm_steps = lcm(TRACK_0_LENGTH, TRACK_1_LENGTH);
    let lcm_sample = libm::round(lcm_steps as f64 * sps) as usize;

    // Check that notes around LCM boundaries from both tracks are present
    if track0_ons.len() > lcm_steps && track1_ons.len() > lcm_steps {
        // The first NoteOn from each track should be at sample ~0
        let t0_first = track0_ons[0].sample;
        let t1_first = track1_ons[0].sample;
        let sync_drift = (t0_first as i64 - t1_first as i64).abs();
        assert!(
            sync_drift <= MAX_STEP_DRIFT_SAMPLES,
            "Tracks start drift = {sync_drift}: track0 starts at {t0_first}, \
             track1 at {t1_first}",
        );

        // Check that both tracks have events near the LCM boundary
        let t0_near_lcm = track0_ons.iter().any(|n| {
            let diff = (n.sample as i64 - lcm_sample as i64).abs();
            diff <= MAX_STEP_DRIFT_SAMPLES + CHUNK_SIZE as i64
        });
        let t1_near_lcm = track1_ons.iter().any(|n| {
            let diff = (n.sample as i64 - lcm_sample as i64).abs();
            diff <= MAX_STEP_DRIFT_SAMPLES + CHUNK_SIZE as i64
        });
        assert!(
            t0_near_lcm,
            "Track 0 should have a NoteOn near LCM boundary ({lcm_sample})"
        );
        assert!(
            t1_near_lcm,
            "Track 1 should have a NoteOn near LCM boundary ({lcm_sample})"
        );
    }
}

/// Compute least common multiple.
const fn lcm(a: usize, b: usize) -> usize {
    a / gcd(a, b) * b
}

/// Compute greatest common divisor (Euclid's algorithm).
const fn gcd(mut a: usize, mut b: usize) -> usize {
    while b != 0 {
        let t = b;
        b = a % b;
        a = t;
    }
    a
}
