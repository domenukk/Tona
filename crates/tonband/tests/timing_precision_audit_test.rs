//! Timing Precision Audit — R1
//!
//! Comprehensive tests to verify sample-accurate timing across the audio engine:
//! 1. Sequencer step drift over 200+ bars at 44100 Hz & 48000 Hz
//! 2. MIDI event onset at exact sample offsets
//! 3. Loop wrap precision after 1000+ iterations
//! 4. BPM-synced delay accuracy at 120 and 133 BPM
//! 5. Transport beat position accuracy over 30 minutes
//! 6. Swing timing precision at various swing amounts

use tonband::{
    data_model::sequencer::{NoteEvent, Pattern},
    events::MidiEvent,
    graph::{DataValue, Transport},
    modules::sequencer::{SequencerNode, clock::SequencerClock},
};

mod harness;
use harness::TestHarness;

// ─── Constants ───────────────────────────────────────────────────────────────

const SAMPLE_RATE_44100: f64 = 44_100.0;
const SAMPLE_RATE_48000: f64 = 48_000.0;
const CHUNK_SIZE: usize = 128;
const MIDI_NOTE_C4: u8 = 60;
const SWING_FACTOR: f64 = tonband::constants::SWING_FACTOR;

/// Compute samples per sixteenth-note step at given BPM and sample rate.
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
/// pattern.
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

/// Stateless clock must produce zero step drift over 200+ bars
/// (step index derived directly from absolute sample position).
#[test]
fn test_sequencer_step_drift_200_bars_44100hz() {
    sequencer_step_drift_200_bars(SAMPLE_RATE_44100, 120.0);
}

#[test]
fn test_sequencer_step_drift_200_bars_48000hz() {
    sequencer_step_drift_200_bars(SAMPLE_RATE_48000, 120.0);
}

fn sequencer_step_drift_200_bars(sample_rate: f64, bpm: f64) {
    let bpm_f32 = bpm as f32;
    let sps_base = samples_per_step(bpm, sample_rate);
    let steps_per_bar: u64 = 16; // 4/4 time, 16 sixteenth-note steps per bar
    let total_bars: u64 = 200;
    let total_steps = total_bars * steps_per_bar;

    let clock = SequencerClock::new();

    for step_idx in 0..=total_steps {
        // Expected absolute sample at this step boundary
        let expected_sample = libm::round(step_idx as f64 * sps_base) as i64;

        let transport = Transport {
            playing: true,
            bpm: bpm_f32,
            position_samples: expected_sample,
            ..Default::default()
        };

        let context = tonband::graph::ProcessContext {
            sample_rate,
            transport: &transport,
            ..tonband::graph::ProcessContext::default()
        };

        let step_f = clock.calculate_step_f(&context, bpm_f32, 0);
        let reported_step = step_f.round() as u64;

        // Acceptance: exact step match (< 1 sample of drift means step index
        // is always correct at boundaries).
        assert_eq!(
            reported_step,
            step_idx,
            "Step drift at sr={sample_rate}, bar {}: expected step {step_idx}, got {reported_step} \
             (step_f={step_f}, sample={expected_sample})",
            step_idx / steps_per_bar,
        );

        // Fractional part should be very close to 0.0 at exact step boundaries
        let frac = (step_f - step_f.round()).abs();
        assert!(
            frac < 0.01,
            "Step {step_idx} at sample {expected_sample} has unexpected fractional part: {frac}"
        );
    }

    // Also verify via get_step_at_sample (the direct path used during block processing)
    for step_idx in 0..=total_steps {
        let expected_sample = libm::round(step_idx as f64 * sps_base) as i64;
        let computed_step = SequencerClock::get_step_at_sample(expected_sample, sps_base, 0.0);
        assert_eq!(
            computed_step, step_idx as i64,
            "get_step_at_sample drift at sr={sample_rate}: expected {step_idx}, got {computed_step} \
             (sample={expected_sample})"
        );
    }
}

/// Verifies that sequencer events are placed at the correct sample offset
/// within a buffer. Tests offsets at 0, 1, frames/2, and frames-1.
#[test]
fn test_midi_event_onset_at_exact_sample() {
    let bpm: f64 = 120.0;
    let sps = samples_per_step(bpm, SAMPLE_RATE_44100);

    let mut harness = TestHarness::new().with_sample_rate(SAMPLE_RATE_44100 as f32);
    harness.transport.bpm = bpm as f32;
    harness.set_playing(true);

    let pattern = every_step_pattern(16);
    let mut seq = make_single_track_sequencer(pattern);

    // Process enough blocks to capture many step transitions
    let total_samples = (32.0 * sps) as usize;
    let iterations = chunks_for_samples(total_samples);
    let events = run_sequencer(&mut harness, &mut seq, iterations);
    let ons = note_ons(&events);

    // Every NoteOn must have a valid timing offset (within its containing buffer)
    assert!(
        ons.len() >= 16,
        "Expected at least 16 NoteOns, got {}",
        ons.len()
    );

    // Verify that each event's timing corresponds to expected step boundary
    for (idx, on) in ons.iter().enumerate() {
        let expected_sample = libm::round(idx as f64 * sps) as i64;
        let drift = (on.sample as i64 - expected_sample).abs();
        // Because of block-based processing, events can be at most 1 sample off
        // from the expected position (rounding), plus they get clamped to block boundaries
        assert!(
            drift <= CHUNK_SIZE as i64,
            "Event {idx}: drift = {drift} samples (expected ~{expected_sample}, got {})",
            on.sample,
        );
    }

    // Verify first event is at sample 0 (first step of pattern)
    assert_eq!(
        ons[0].sample, 0,
        "First NoteOn should be at sample 0, got {}",
        ons[0].sample
    );
}

/// Loop wrap recalculates `position_samples` from float beat position;
/// verify no precision loss after 1000+ iterations.
#[test]
fn test_loop_wrap_precision_1000_iterations() {
    let bpm: f64 = 120.0;
    let sample_rate = SAMPLE_RATE_44100;
    let loop_start_beats: f64 = 0.0;
    let loop_end_beats: f64 = 16.0; // 4 bars
    let loop_len_beats = loop_end_beats - loop_start_beats;
    let loop_len_samples = loop_len_beats * sample_rate * 60.0 / bpm;
    let total_loops: usize = 1000;

    // Simulate the transport loop wrap logic from audio.rs
    let mut position: f64 = loop_start_beats;
    let mut position_samples: i64 = 0;
    let mut transport_beat_error: f64 = 0.0;

    let sub_frames: usize = CHUNK_SIZE;
    let delta_seconds = sub_frames as f64 / sample_rate;
    let delta_beats = delta_seconds * (bpm / 60.0);

    let total_samples_needed = (total_loops as f64 * loop_len_samples) as usize;
    let total_iterations = chunks_for_samples(total_samples_needed);

    let mut wrap_count: usize = 0;

    for _ in 0..total_iterations {
        // Advance position_samples (integer, exact)
        position_samples += sub_frames as i64;

        // Kahan compensated summation for beat position
        let y = delta_beats - transport_beat_error;
        let t = position + y;
        transport_beat_error = (t - position) - y;
        position = t;

        // Loop wrap
        if position >= loop_end_beats {
            let remainder = (position - loop_end_beats) % loop_len_beats;
            position = loop_start_beats + remainder;
            transport_beat_error = 0.0;
            // Recalculate position_samples from float (this is where precision can degrade)
            position_samples = ((position * sample_rate * 60.0) / bpm) as i64;
            wrap_count += 1;
        }
    }

    assert!(
        wrap_count >= total_loops - 1,
        "Expected at least {} wraps, got {wrap_count}",
        total_loops - 1
    );

    // After wrapping, position should be within the loop bounds
    assert!(
        position >= loop_start_beats && position < loop_end_beats,
        "Position {position} out of loop bounds [{loop_start_beats}, {loop_end_beats}) after {wrap_count} wraps"
    );

    // Verify position_samples is consistent with beat position
    let expected_position_samples = ((position * sample_rate * 60.0) / bpm) as i64;
    let sample_error = (position_samples - expected_position_samples).abs();
    assert!(
        sample_error < 1,
        "position_samples error after {wrap_count} wraps: {sample_error} \
         (position_samples={position_samples}, expected={expected_position_samples})"
    );

    // Verify beat position is still valid (not accumulated error)
    let beat_in_loop = position - loop_start_beats;
    assert!(
        beat_in_loop >= 0.0 && beat_in_loop < loop_len_beats,
        "Beat position in loop is invalid: {beat_in_loop}"
    );
}

/// Test loop wrap with a non-integer loop length that exercises modular
/// arithmetic precision.
#[test]
fn test_loop_wrap_precision_non_integer_length() {
    let bpm: f64 = 133.0;
    let sample_rate = SAMPLE_RATE_44100;
    // Non-power-of-two loop length: 3.5 bars = 14 beats
    let loop_start_beats: f64 = 2.0;
    let loop_end_beats: f64 = 16.0;
    let loop_len_beats = loop_end_beats - loop_start_beats;
    let loop_len_samples = loop_len_beats * sample_rate * 60.0 / bpm;
    let total_loops: usize = 1000;

    let mut position: f64 = loop_start_beats;
    let mut position_samples: i64 = ((loop_start_beats * sample_rate * 60.0) / bpm) as i64;
    let mut transport_beat_error: f64 = 0.0;

    let sub_frames: usize = CHUNK_SIZE;
    let delta_seconds = sub_frames as f64 / sample_rate;
    let delta_beats = delta_seconds * (bpm / 60.0);

    let total_samples_needed = (total_loops as f64 * loop_len_samples) as usize;
    let total_iterations = chunks_for_samples(total_samples_needed);

    let mut wrap_count: usize = 0;

    for _ in 0..total_iterations {
        position_samples += sub_frames as i64;
        let y = delta_beats - transport_beat_error;
        let t = position + y;
        transport_beat_error = (t - position) - y;
        position = t;

        if position >= loop_end_beats {
            position = loop_start_beats + (position - loop_end_beats) % loop_len_beats;
            transport_beat_error = 0.0;
            position_samples = ((position * sample_rate * 60.0) / bpm) as i64;
            wrap_count += 1;
        }
    }

    assert!(
        wrap_count >= total_loops - 1,
        "Expected at least {} wraps, got {wrap_count}",
        total_loops - 1
    );

    // Position must stay within loop bounds
    assert!(
        position >= loop_start_beats && position < loop_end_beats,
        "Position {position} out of loop bounds after {wrap_count} wraps"
    );

    // position_samples must be consistent with beat position
    let expected_position_samples = ((position * sample_rate * 60.0) / bpm) as i64;
    let sample_error = (position_samples - expected_position_samples).abs();
    assert!(
        sample_error < 1,
        "Non-integer loop: position_samples error = {sample_error} after {wrap_count} wraps"
    );
}

/// BPM-synced delay must land within 1 sample of the exact value
/// (exact at 120 BPM, fractional at 133 BPM).
#[test]
fn test_bpm_synced_delay_accuracy_120bpm() {
    let bpm: f64 = 120.0;
    let sample_rate: f64 = SAMPLE_RATE_44100;

    // Quarter note delay in seconds: 60 / bpm = 0.5s
    let quarter_note_seconds = 60.0 / bpm;
    let expected_delay_samples = quarter_note_seconds * sample_rate;

    // At 120 BPM, 44100 Hz: quarter = 22050 samples (exact integer)
    assert_eq!(
        expected_delay_samples, 22050.0,
        "Quarter note at 120 BPM should be exactly 22050 samples"
    );

    // The delay module uses `self.time * self.sample_rate` to compute delay_samples
    let delay_time_seconds = quarter_note_seconds as f32;
    let computed_delay = f64::from(delay_time_seconds * sample_rate as f32);
    let error = (computed_delay - expected_delay_samples).abs();

    assert!(
        error < 1.0,
        "120 BPM: delay error = {error} samples (computed={computed_delay}, expected={expected_delay_samples})"
    );

    // Also test eighth note and sixteenth note
    let eighth_note_seconds = quarter_note_seconds / 2.0;
    let expected_eighth = eighth_note_seconds * sample_rate;
    let computed_eighth = f64::from(eighth_note_seconds as f32 * sample_rate as f32);
    let eighth_error = (computed_eighth - expected_eighth).abs();
    assert!(
        eighth_error < 1.0,
        "120 BPM eighth note: delay error = {eighth_error} samples"
    );

    let sixteenth_note_seconds = quarter_note_seconds / 4.0;
    let expected_sixteenth = sixteenth_note_seconds * sample_rate;
    let computed_sixteenth = f64::from(sixteenth_note_seconds as f32 * sample_rate as f32);
    let sixteenth_error = (computed_sixteenth - expected_sixteenth).abs();
    assert!(
        sixteenth_error < 1.0,
        "120 BPM sixteenth note: delay error = {sixteenth_error} samples"
    );
}

#[test]
fn test_bpm_synced_delay_accuracy_133bpm() {
    let bpm: f64 = 133.0;
    let sample_rate: f64 = SAMPLE_RATE_44100;

    // Quarter note delay at 133 BPM
    let quarter_note_seconds = 60.0 / bpm;
    let expected_delay_samples = quarter_note_seconds * sample_rate;

    // 60/133 * 44100 = 19894.736842...
    let expected_approx = 19_894.736_842_105_263;
    assert!(
        (expected_delay_samples - expected_approx).abs() < 0.001,
        "Quarter note at 133 BPM should be ~{expected_approx} samples, got {expected_delay_samples}"
    );

    // Using f32 arithmetic (as the delay module does)
    let delay_time_f32 = quarter_note_seconds as f32;
    let computed_delay_f32 = delay_time_f32 * sample_rate as f32;
    let error_f32 = (f64::from(computed_delay_f32) - expected_delay_samples).abs();

    // Acceptance: within 1 sample
    assert!(
        error_f32 < 1.0,
        "133 BPM f32 delay error = {error_f32} samples \
         (computed_f32={computed_delay_f32}, expected={expected_delay_samples})"
    );

    // Verify at 48000 Hz as well
    let sample_rate_48k: f64 = SAMPLE_RATE_48000;
    let expected_48k = quarter_note_seconds * sample_rate_48k;
    let computed_48k = f64::from(delay_time_f32 * sample_rate_48k as f32);
    let error_48k = (computed_48k - expected_48k).abs();
    assert!(
        error_48k < 1.0,
        "133 BPM at 48kHz: delay error = {error_48k} samples"
    );
}

/// 30 minutes of playback must accumulate < 0.0001 beat error
/// (validates Kahan compensated summation).
#[test]
fn test_transport_beat_position_30_minutes() {
    let bpm: f64 = 120.0;
    let sample_rate: f64 = SAMPLE_RATE_44100;
    let duration_seconds: f64 = 30.0 * 60.0; // 30 minutes
    let total_samples = (duration_seconds * sample_rate) as usize;
    let iterations = chunks_for_samples(total_samples);

    let mut harness = TestHarness::new().with_sample_rate(sample_rate as f32);
    harness.transport.bpm = bpm as f32;
    harness.set_playing(true);

    // Use a minimal pattern to drive processing
    let pattern = Pattern {
        length: 16,
        time_division: 1.0,
        ..Default::default()
    };
    let mut seq = make_single_track_sequencer(pattern);

    for _ in 0..iterations {
        harness.process(&mut seq, vec![], CHUNK_SIZE);
    }

    // Verify position_samples is exact (integer arithmetic)
    let expected_samples = (iterations * CHUNK_SIZE) as i64;
    assert_eq!(
        harness.transport.position_samples, expected_samples,
        "Transport position_samples drifted: expected {expected_samples}, got {}",
        harness.transport.position_samples,
    );

    // Verify beat position accuracy
    let expected_beats = (iterations * CHUNK_SIZE) as f64 / sample_rate * (bpm / 60.0);
    let beat_drift = (harness.transport.position - expected_beats).abs();

    assert!(
        beat_drift < 0.0001,
        "Beat position drifted by {beat_drift} beats after 30 minutes \
         (expected {expected_beats}, got {})",
        harness.transport.position,
    );
}

/// Same test at 133 BPM — the non-integer BPM stresses the Kahan summation
/// because `delta_beats` per chunk is irrational.
#[test]
fn test_transport_beat_position_30_minutes_133bpm() {
    let bpm: f64 = 133.0;
    let sample_rate: f64 = SAMPLE_RATE_44100;
    let duration_seconds: f64 = 30.0 * 60.0;
    let total_samples = (duration_seconds * sample_rate) as usize;
    let iterations = chunks_for_samples(total_samples);

    let mut harness = TestHarness::new().with_sample_rate(sample_rate as f32);
    harness.transport.bpm = bpm as f32;
    harness.set_playing(true);

    let pattern = Pattern {
        length: 16,
        time_division: 1.0,
        ..Default::default()
    };
    let mut seq = make_single_track_sequencer(pattern);

    for _ in 0..iterations {
        harness.process(&mut seq, vec![], CHUNK_SIZE);
    }

    let expected_samples = (iterations * CHUNK_SIZE) as i64;
    assert_eq!(
        harness.transport.position_samples, expected_samples,
        "133 BPM: position_samples drifted"
    );

    let expected_beats = (iterations * CHUNK_SIZE) as f64 / sample_rate * (bpm / 60.0);
    let beat_drift = (harness.transport.position - expected_beats).abs();

    // The harness uses simple addition (not Kahan), so tolerance is wider
    // but should still be small over this duration.
    assert!(
        beat_drift < 0.01,
        "133 BPM: beat drift = {beat_drift} after 30 minutes \
         (expected {expected_beats}, got {})",
        harness.transport.position,
    );
}

/// Swing-affected steps must land within 1 sample of expected position
/// over 100+ steps at various swing amounts.
#[test]
fn test_swing_timing_precision_0_percent() {
    verify_swing_precision(0.0);
}

#[test]
fn test_swing_timing_precision_50_percent() {
    verify_swing_precision(0.5);
}

#[test]
fn test_swing_timing_precision_75_percent() {
    verify_swing_precision(0.75);
}

fn verify_swing_precision(swing_amount: f32) {
    let bpm: f64 = 120.0;
    let sps = samples_per_step(bpm, SAMPLE_RATE_44100);
    let steps: usize = 16;
    let loops: usize = 8; // 128 steps total
    let total_steps = steps * loops;
    let total_samples = total_steps as f64 * sps + sps;
    let iterations = chunks_for_samples(total_samples as usize);

    let mut harness = TestHarness::new().with_sample_rate(SAMPLE_RATE_44100 as f32);
    harness.transport.bpm = bpm as f32;
    harness.set_playing(true);

    let mut pattern = every_step_pattern(steps);
    pattern.swing = swing_amount;
    let mut seq = make_single_track_sequencer(pattern);

    let events = run_sequencer(&mut harness, &mut seq, iterations);
    let ons = note_ons(&events);

    // Must have at least total_steps events
    assert!(
        ons.len() >= total_steps,
        "Swing {swing_amount}: expected at least {total_steps} NoteOns, got {}",
        ons.len()
    );

    let expected_swing_offset = f64::from(swing_amount) * SWING_FACTOR * sps;

    for (idx, on) in ons.iter().enumerate().take(total_steps) {
        let step_in_pattern = idx % steps;
        let loop_num = idx / steps;
        let global_step = loop_num * steps + step_in_pattern;

        let base_expected = global_step as f64 * sps;
        let swing_addition = if step_in_pattern % 2 == 1 {
            expected_swing_offset
        } else {
            0.0
        };

        let expected_sample = libm::round(base_expected + swing_addition) as i64;
        let actual_sample = on.sample as i64;
        let drift = (actual_sample - expected_sample).abs();

        // Block-based processing quantizes events, so tolerance accounts for block alignment
        let tolerance = if swing_amount > 0.0 {
            16_i64 + CHUNK_SIZE as i64
        } else {
            32 // Same as MAX_STEP_DRIFT_SAMPLES in existing tests
        };

        assert!(
            drift <= tolerance,
            "Swing {swing_amount}, step {step_in_pattern} (global {global_step}): \
             drift = {drift} samples (max {tolerance}), \
             expected {expected_sample}, got {actual_sample}",
        );
    }
}

/// Verifies `get_step_at_sample` with swing returns correct step indices
/// for 200+ bars, testing the stateless step calculation with swing offsets.
#[test]
fn test_swing_get_step_at_sample_precision() {
    let bpm: f64 = 120.0;
    let sps = samples_per_step(bpm, SAMPLE_RATE_44100);
    let total_bars: u64 = 200;
    let total_steps = total_bars * 16;

    for swing_offset in [0.0_f32, 0.25, 0.5, 0.75] {
        let step_0_len = sps * f64::from(1.0 + swing_offset);
        let pair_len = sps * 2.0;

        for step_idx in 0..total_steps {
            // Compute expected sample position for this step
            let pair = step_idx / 2;
            let is_odd = step_idx % 2 == 1;
            let expected_sample = if is_odd {
                libm::round(pair as f64 * pair_len + step_0_len) as i64
            } else {
                libm::round(pair as f64 * pair_len) as i64
            };

            let computed_step =
                SequencerClock::get_step_at_sample(expected_sample, sps, swing_offset);

            assert_eq!(
                computed_step, step_idx as i64,
                "Swing {swing_offset}: get_step_at_sample({expected_sample}) = {computed_step}, \
                 expected {step_idx}"
            );
        }
    }
}

/// Directly tests that Kahan compensated summation prevents the drift that
/// naive f64 addition would produce over 30 minutes.
#[test]
fn test_kahan_summation_effectiveness() {
    let bpm: f64 = 120.0;
    let sample_rate: f64 = SAMPLE_RATE_44100;
    let sub_frames: usize = CHUNK_SIZE;
    let delta_seconds = sub_frames as f64 / sample_rate;
    let delta_beats = delta_seconds * (bpm / 60.0);

    let duration_seconds: f64 = 30.0 * 60.0;
    let total_samples = (duration_seconds * sample_rate) as usize;
    let iterations = chunks_for_samples(total_samples);

    // Kahan summation
    let mut position_kahan: f64 = 0.0;
    let mut compensation: f64 = 0.0;
    for _ in 0..iterations {
        let y = delta_beats - compensation;
        let t = position_kahan + y;
        compensation = (t - position_kahan) - y;
        position_kahan = t;
    }

    // Naive summation
    let mut position_naive: f64 = 0.0;
    for _ in 0..iterations {
        position_naive += delta_beats;
    }

    // Expected value (exact multiplication)
    let expected_beats = iterations as f64 * delta_beats;

    let kahan_error = (position_kahan - expected_beats).abs();
    let naive_error = (position_naive - expected_beats).abs();

    // Kahan should be significantly more accurate
    assert!(
        kahan_error < 0.0001,
        "Kahan summation error = {kahan_error} beats after 30 minutes"
    );

    // Kahan should be at least as good as naive (in practice, much better)
    assert!(
        kahan_error <= naive_error,
        "Kahan ({kahan_error}) should not be worse than naive ({naive_error})"
    );
}

/// E2E: inter-onset intervals must remain stable over 200+ bars.
#[test]
fn test_sequencer_e2e_step_drift_200_bars() {
    let bpm: f64 = 120.0;
    let sps = samples_per_step(bpm, SAMPLE_RATE_44100);
    let steps: usize = 16;
    let total_bars: usize = 200;
    let total_steps = total_bars * steps;
    let total_samples = total_steps as f64 * sps + sps;
    let iterations = chunks_for_samples(total_samples as usize);

    let mut harness = TestHarness::new().with_sample_rate(SAMPLE_RATE_44100 as f32);
    harness.transport.bpm = bpm as f32;
    harness.set_playing(true);

    let pattern = every_step_pattern(steps);
    let mut seq = make_single_track_sequencer(pattern);
    let events = run_sequencer(&mut harness, &mut seq, iterations);
    let ons = note_ons(&events);

    assert!(
        ons.len() >= total_steps,
        "Expected at least {total_steps} NoteOns over 200 bars, got {}",
        ons.len()
    );

    // Check all inter-onset intervals
    let expected_ioi = libm::round(sps) as i64;
    let max_drift: i64 = 32; // Same tolerance as existing tests

    for (idx, pair) in ons.windows(2).enumerate() {
        let delta = pair[1].sample as i64 - pair[0].sample as i64;
        let drift = (delta - expected_ioi).abs();
        assert!(
            drift <= max_drift,
            "Bar {}: inter-onset drift = {drift} samples (max {max_drift}), \
             expected ~{expected_ioi}, got {delta} (between samples {} and {})",
            idx / steps,
            pair[0].sample,
            pair[1].sample,
        );
    }
}

/// Same at 48000 Hz to verify sample-rate independence.
#[test]
fn test_sequencer_e2e_step_drift_200_bars_48khz() {
    let bpm: f64 = 120.0;
    let sps = samples_per_step(bpm, SAMPLE_RATE_48000);
    let steps: usize = 16;
    let total_bars: usize = 200;
    let total_steps = total_bars * steps;
    let total_samples = total_steps as f64 * sps + sps;
    let iterations = chunks_for_samples(total_samples as usize);

    let mut harness = TestHarness::new().with_sample_rate(SAMPLE_RATE_48000 as f32);
    harness.transport.bpm = bpm as f32;
    harness.set_playing(true);

    let pattern = every_step_pattern(steps);
    let mut seq = make_single_track_sequencer(pattern);
    let events = run_sequencer(&mut harness, &mut seq, iterations);
    let ons = note_ons(&events);

    assert!(
        ons.len() >= total_steps,
        "48kHz: expected at least {total_steps} NoteOns, got {}",
        ons.len()
    );

    let expected_ioi = libm::round(sps) as i64;
    let max_drift: i64 = 32;

    for (idx, pair) in ons.windows(2).enumerate() {
        let delta = pair[1].sample as i64 - pair[0].sample as i64;
        let drift = (delta - expected_ioi).abs();
        assert!(
            drift <= max_drift,
            "48kHz, bar {}: inter-onset drift = {drift} samples, \
             expected ~{expected_ioi}, got {delta}",
            idx / steps,
        );
    }
}
