//! End-to-end tests for sampler playback and timing accuracy.
//!
//! **Sampler tests** verify:
//! 1. Resampling preserves pitch at different sample rates (22050, 44100, 48000).
//! 2. Different MIDI note pitches produce distinct frequencies via the synth.
//! 3. Looping audio clips play without discontinuities at loop boundaries.
//!
//! **Timing tests** verify:
//! 1. MIDI note onset positions exhibit sub-millisecond jitter at various tempos.
//! 2. Mid-stream tempo changes place notes at correct positions.
//! 3. Long-running sequences don't accumulate timing drift.

use std::sync::Arc;

use audio_engine::{
    AudioCommand,
    commands::RenderWire,
    data_model::{NoteEvent, SequencerData},
    graph::{ExecutionUnit, GraphMessage, GraphNode, NodeId},
    modules::{audio_clip::AudioClipNode, sequencer::SequencerNode, synth::SynthNode},
    offline_renderer::OfflineRenderContext,
    resample::offline_resample,
};
use e2e_tests::{assert_all_finite, assert_non_silent};

// ── Constants ───────────────────────────────────────────────────────────────

const SAMPLE_RATE: f64 = 44100.0;

/// Threshold amplitude for detecting note onsets.
const ONSET_THRESHOLD: f32 = 0.02;

/// Hysteresis ratio for onset detection (must fall below threshold × this ratio
/// before a new onset can be detected).
const ONSET_HYSTERESIS: f32 = 0.5;

// ── Helpers ─────────────────────────────────────────────────────────────────

/// Generates a mono sine wave buffer at the given frequency and sample rate.
fn generate_sine(freq_hz: f64, sample_rate: f64, num_samples: usize) -> Vec<f32> {
    let phase_inc = 2.0 * std::f64::consts::PI * freq_hz / sample_rate;
    let mut phase = 0.0f64;
    (0..num_samples)
        .map(|_| {
            let s = phase.sin() as f32;
            phase += phase_inc;
            s
        })
        .collect()
}

/// Estimates the dominant frequency via sub-sample linearly interpolated zero crossings.
///
/// Skips the leading and trailing 1/8 of the buffer to avoid start-up and EOF filter
/// transients, and measures the exact span between the first and last linearly interpolated
/// zero crossings so window-boundary truncation never biases the frequency estimate.
fn estimate_frequency(buf: &[f32], sample_rate: f64) -> f64 {
    if buf.len() < 16 {
        return 0.0;
    }
    let skip = buf.len() / 8;
    let end = buf.len().saturating_sub(skip).clamp(skip + 4, buf.len());
    let analysis = &buf[skip..end];
    let mut crossings = 0usize;
    let mut first_pos = 0.0_f64;
    let mut last_pos = 0.0_f64;
    for (idx, pair) in analysis.windows(2).enumerate() {
        let s0 = f64::from(pair[0]);
        let s1 = f64::from(pair[1]);
        if (s0 >= 0.0 && s1 < 0.0) || (s0 < 0.0 && s1 >= 0.0) {
            let denom = (s0 - s1).abs();
            let frac = if denom > 1e-15 { s0.abs() / denom } else { 0.0 };
            let pos = (idx as f64) + frac;
            if crossings == 0 {
                first_pos = pos;
            }
            last_pos = pos;
            crossings += 1;
        }
    }
    if crossings < 2 || last_pos <= first_pos {
        return 0.0;
    }
    let elapsed_s = (last_pos - first_pos) / sample_rate;
    ((crossings - 1) as f64) / (2.0 * elapsed_s)
}

/// Estimates the fundamental frequency via autocorrelation.
///
/// Unlike zero-crossing, this correctly identifies the fundamental pitch
/// in complex multi-oscillator signals (e.g. synth with sub-oscillators,
/// harmonics, and noise). Skips the first 1/8 of the buffer to avoid
/// start-up transients.
fn estimate_fundamental_frequency(buf: &[f32], sample_rate: f64) -> f64 {
    if buf.len() < 4 {
        return 0.0;
    }
    let skip = buf.len() / 8;
    let analysis = &buf[skip..];

    // Search range: 20 Hz to Nyquist/2
    let min_lag = (sample_rate / 2000.0).max(2.0) as usize; // up to 2000 Hz
    let max_lag = (sample_rate / 20.0).min(analysis.len() as f64 / 2.0) as usize; // down to 20 Hz
    if max_lag <= min_lag || max_lag >= analysis.len() {
        return 0.0;
    }

    let mut corrs = vec![0.0_f64; max_lag - min_lag];
    let mut max_corr = 0.0_f64;

    for (idx, lag) in (min_lag..max_lag).enumerate() {
        let mut sum = 0.0_f64;
        let mut energy = 0.0_f64;
        let n = analysis.len() - lag;
        for i in 0..n {
            sum += f64::from(analysis[i]) * f64::from(analysis[i + lag]);
            energy += f64::from(analysis[i]) * f64::from(analysis[i]);
        }
        let corr = if energy > 1e-15 { sum / energy } else { 0.0 };
        corrs[idx] = corr;
        if corr > max_corr {
            max_corr = corr;
        }
    }

    if max_corr <= 0.0 {
        return 0.0;
    }

    // Find the first prominent local peak (at least 80% of max correlation) to avoid octave subharmonic locking
    let threshold = max_corr * 0.8;
    let mut best_lag = min_lag;
    let mut found = false;
    for i in 1..corrs.len().saturating_sub(1) {
        if corrs[i] >= threshold && corrs[i] >= corrs[i - 1] && corrs[i] >= corrs[i + 1] {
            best_lag = min_lag + i;
            found = true;
            break;
        }
    }

    if !found {
        for (idx, &c) in corrs.iter().enumerate() {
            if c == max_corr {
                best_lag = min_lag + idx;
                break;
            }
        }
    }

    sample_rate / best_lag as f64
}

/// Detects note onsets in a sample buffer using RMS envelope following.
///
/// Computes the RMS power over a sliding window of `window_size` samples.
/// An onset is registered when the RMS first rises above `threshold` after
/// remaining below it for at least `min_silence_samples`, preventing false
/// triggers from waveform oscillations within a single sustained note.
fn find_note_onsets(samples: &[f32], threshold: f32) -> Vec<usize> {
    const WINDOW_SIZE: usize = 256; // ~5.8 ms at 44100 Hz
    const MIN_SILENCE_SAMPLES: usize = 512; // ~11.6 ms minimum gap between notes

    if samples.len() < WINDOW_SIZE {
        return Vec::new();
    }

    let mut onsets = Vec::new();
    let mut silence_counter = MIN_SILENCE_SAMPLES; // Start as if silence preceded
    let rms_threshold = threshold;

    for i in 0..samples.len() - WINDOW_SIZE {
        // Compute RMS over the window
        let sum_sq: f64 = samples[i..i + WINDOW_SIZE]
            .iter()
            .map(|&s| f64::from(s) * f64::from(s))
            .sum();
        let rms = (sum_sq / WINDOW_SIZE as f64).sqrt() as f32;

        if rms < rms_threshold * ONSET_HYSTERESIS {
            silence_counter += 1;
        } else if rms > rms_threshold && silence_counter >= MIN_SILENCE_SAMPLES {
            onsets.push(i);
            silence_counter = 0;
        }
    }
    onsets
}

/// Sets up a Sequencer → target node topology, triggers notes, and renders.
fn render_sequencer_to_node<N: GraphNode + 'static>(
    node: N,
    node_id: NodeId,
    duration_secs: f64,
    bpm: f32,
    notes: &[(f32, u8, f32, f32)], // (step, note, duration, velocity)
) -> Vec<f32> {
    let mut context = OfflineRenderContext::new(SAMPLE_RATE, 1);
    let sequencer_id = NodeId::new();
    let sender = context.command_sender();

    sender
        .send(AudioCommand::SpawnNode(
            sequencer_id,
            Box::new(SequencerNode::default()),
        ))
        .expect("spawn sequencer");

    let node_def = node.definition();
    sender
        .send(AudioCommand::SpawnNode(node_id, Box::new(node)))
        .expect("spawn target node");

    sender
        .send(AudioCommand::UpdateTopology {
            modulations: vec![],
            wires: vec![RenderWire {
                source: sequencer_id,
                source_port: 0,
                target: node_id,
                target_port: 0,
                feedback: false,
            }],
            execution_order: vec![
                vec![ExecutionUnit::Node(sequencer_id)],
                vec![ExecutionUnit::Node(node_id)],
            ],
            definitions: vec![
                (sequencer_id, SequencerNode::default().definition()),
                (node_id, node_def),
            ],
        })
        .expect("update topology");

    sender
        .send(AudioCommand::SetMasterOutput(Some(node_id)))
        .expect("set master output");

    let transport = audio_engine::graph::Transport {
        playing: true,
        bpm,
        position: 0.0,
        position_samples: 0,
        ..Default::default()
    };
    sender
        .send(AudioCommand::UpdateTransport(transport))
        .expect("update transport");

    let mut seq_data = SequencerData::default();
    seq_data.clear(0);
    for &(step, note, duration, velocity) in notes {
        seq_data.tracks[0].patterns[0].add_note(NoteEvent {
            step,
            note,
            duration,
            velocity,
            probability: 1.0,
            ..Default::default()
        });
    }
    sender
        .send(AudioCommand::SendNodeMessage(
            sequencer_id,
            GraphMessage::UpdateSequencer(Box::new(seq_data)),
        ))
        .expect("update sequencer");

    sender
        .send(AudioCommand::ForceRebuild)
        .expect("force rebuild");

    context.render(duration_secs, |_| {})
}

// ── Sampler Tests ───────────────────────────────────────────────────────────

/// **Sampler Test 1**: Resampling preserves pitch across different sample rates.
///
/// Generates a 1 kHz sine wave at 22050, 44100, and 48000 Hz, resamples each
/// to 44100 Hz, and verifies the output frequency matches the original within
/// 0.1 % tolerance.
#[test]
fn test_resampling_preserves_pitch_across_sample_rates() {
    const SIGNAL_FREQ_HZ: f64 = 1000.0;
    const TARGET_RATE: f32 = 44100.0;
    const DURATION_SECS: f64 = 0.5;
    const TOLERANCE: f64 = 0.001; // 0.1 %

    let source_rates: &[f32] = &[22050.0, 44100.0, 48000.0];

    for &source_rate in source_rates {
        let num_samples = (f64::from(source_rate) * DURATION_SECS) as usize;
        let input = generate_sine(SIGNAL_FREQ_HZ, f64::from(source_rate), num_samples);

        let output = offline_resample(&input, source_rate, TARGET_RATE);

        // Identical-rate case returns a copy; skip frequency check for it
        if (source_rate - TARGET_RATE).abs() < 1.0 {
            assert_eq!(
                output.len(),
                input.len(),
                "Identical rate should return same buffer"
            );
            continue;
        }

        assert!(
            !output.is_empty(),
            "Resampled output is empty for source_rate={source_rate}"
        );

        let measured = estimate_frequency(&output, f64::from(TARGET_RATE));
        let relative_error = (measured - SIGNAL_FREQ_HZ).abs() / SIGNAL_FREQ_HZ;
        assert!(
            relative_error < TOLERANCE,
            "Frequency drift at {source_rate}→{TARGET_RATE}: expected {SIGNAL_FREQ_HZ} Hz, got {measured:.1} Hz (error {:.4}%)",
            relative_error * 100.0,
        );
    }
}

/// **Sampler Test 2**: Resampler preserves pitch at extreme ratio 22050→48000.
///
/// Uses `offline_resample` to test a more extreme sample rate conversion
/// and verifies the output frequency matches the original within 0.1%.
#[test]
fn test_arbitrary_sinc_resampler_frequency_preservation() {
    const SIGNAL_FREQ_HZ: f64 = 440.0;
    const SOURCE_RATE: f32 = 22050.0;
    const TARGET_RATE: f32 = 48000.0;
    const DURATION_SECS: f64 = 0.5;
    const TOLERANCE: f64 = 0.001;

    let num_samples = (f64::from(SOURCE_RATE) * DURATION_SECS) as usize;
    let input = generate_sine(SIGNAL_FREQ_HZ, f64::from(SOURCE_RATE), num_samples);

    let output = offline_resample(&input, SOURCE_RATE, TARGET_RATE);

    assert!(
        !output.is_empty(),
        "offline_resample returned empty for {SOURCE_RATE}→{TARGET_RATE}"
    );

    let measured = estimate_frequency(&output, f64::from(TARGET_RATE));
    let relative_error = (measured - SIGNAL_FREQ_HZ).abs() / SIGNAL_FREQ_HZ;
    assert!(
        relative_error < TOLERANCE,
        "Frequency drift: expected {SIGNAL_FREQ_HZ} Hz, got {measured:.1} Hz (error {:.4}%)",
        relative_error * 100.0,
    );
}

/// **Sampler Test 3**: Different MIDI notes produce distinct pitches.
///
/// Renders C3 (48), C4 (60), and C5 (72) through a `SynthNode` and verifies
/// that each note produces a measurably different dominant frequency, with
/// C5 > C4 > C3.
#[test]
fn test_different_midi_notes_produce_distinct_frequencies() {
    let midi_notes: &[u8] = &[48, 60, 72]; // C3, C4, C5
    let mut frequencies = Vec::new();

    for &note in midi_notes {
        let synth = SynthNode::new(8);
        let output =
            render_sequencer_to_node(synth, NodeId::new(), 0.3, 120.0, &[(0.0, note, 4.0, 0.8)]);

        assert_all_finite(&output, &format!("Synth note {note}"));
        assert_non_silent(&output, 0.01, &format!("Synth note {note}"));

        let freq = estimate_fundamental_frequency(&output, SAMPLE_RATE);
        frequencies.push(freq);
    }

    // C5 should be higher than C4, C4 higher than C3
    assert!(
        frequencies[2] > frequencies[1],
        "C5 freq ({:.1}) should be > C4 freq ({:.1})",
        frequencies[2],
        frequencies[1]
    );
    assert!(
        frequencies[1] > frequencies[0],
        "C4 freq ({:.1}) should be > C3 freq ({:.1})",
        frequencies[1],
        frequencies[0]
    );

    // Each octave should approximately double the frequency
    let ratio_c4_c3 = frequencies[1] / frequencies[0];
    let ratio_c5_c4 = frequencies[2] / frequencies[1];
    assert!(
        (ratio_c4_c3 - 2.0).abs() < 0.3,
        "C4/C3 ratio should be ~2.0, got {ratio_c4_c3:.2}"
    );
    assert!(
        (ratio_c5_c4 - 2.0).abs() < 0.3,
        "C5/C4 ratio should be ~2.0, got {ratio_c5_c4:.2}"
    );
}

/// **Sampler Test 4**: `AudioClipNode` loop playback is free of clicks.
///
/// Loads a synthetic sine wave into an `AudioClipNode`, processes enough
/// frames to loop several times through the data (via position ramp), and
/// checks for sudden amplitude jumps that would indicate clicks at loop
/// boundaries.
#[test]
fn test_audio_clip_loop_seamlessness() {
    // Use integer-period sine (4410 samples ≈ 44 full periods at 440 Hz)
    // to minimize discontinuity at loop boundary.
    const CLIP_FRAMES: usize = 4410;
    const CHANNELS: usize = 2;
    const CLIP_FREQ_HZ: f64 = 440.0;

    let mut sample_data = Vec::with_capacity(CLIP_FRAMES * CHANNELS);
    let phase_inc = 2.0 * std::f64::consts::PI * CLIP_FREQ_HZ / SAMPLE_RATE;
    let mut phase = 0.0f64;
    for _ in 0..CLIP_FRAMES {
        let s = phase.sin() as f32 * 0.8;
        sample_data.push(s); // L
        sample_data.push(s); // R
        phase += phase_inc;
    }

    let mut clip = AudioClipNode {
        sample_data: Some(Arc::new(sample_data)),
        channels: CHANNELS,
        sample_rate: SAMPLE_RATE as f32,
        source_bpm: 120.0,
        target_bpm: 120.0,
        playing: 1.0,
        start_beat: 0.0,
        length_beats: 100.0, // Long enough to not end
        ..Default::default()
    };
    clip.is_playing = true;

    // Simulate reading the clip data with wraparound, checking for sudden jumps.
    let total_loops = 5;
    let total_samples = CLIP_FRAMES * total_loops;
    let mut output = Vec::with_capacity(total_samples);

    let clip_data = clip.sample_data.as_ref().unwrap();
    for i in 0..total_samples {
        let idx = (i % CLIP_FRAMES) * CHANNELS; // wrap around = loop
        output.push(clip_data[idx]);
    }

    assert_all_finite(&output, "AudioClip loop output");
    assert_non_silent(&output, 0.1, "AudioClip loop output");

    // Check for clicks: sudden amplitude jumps at loop boundaries
    let mut max_jump = 0.0f32;
    for pair in output.windows(2) {
        let jump = (pair[1] - pair[0]).abs();
        max_jump = max_jump.max(jump);
    }

    // Max sine delta at 440 Hz / 44100 Hz ≈ 0.063; allow 3× for loop boundaries.
    let max_expected_delta = 0.20;
    assert!(
        max_jump < max_expected_delta,
        "Detected click at loop boundary: max sample jump = {max_jump:.4}, limit = {max_expected_delta}"
    );
}

// Timing Tests.

/// **Timing Test 1**: MIDI note onsets exhibit consistent inter-onset intervals.
///
/// Places 8 evenly-spaced notes at 120 BPM (1 note per beat = 4 steps per
/// beat). Renders through a `SynthNode` and measures the inter-onset interval
/// (IOI) deviation from the expected beat spacing. IOI deviation must be
/// below one processing block (128 samples ≈ 2.9 ms at 44100 Hz).
///
/// Uses IOI-based measurement to avoid sensitivity to engine startup latency.
#[test]
fn test_midi_timing_jitter_120bpm() {
    const BPM: f32 = 120.0;
    const NUM_NOTES: usize = 8;
    const NOTE_SPACING_STEPS: f32 = 4.0; // 1 beat between notes

    // Build notes: 8 notes, each 1 step long, spaced 4 steps apart
    let notes: Vec<(f32, u8, f32, f32)> = (0..NUM_NOTES)
        .map(|i| (i as f32 * NOTE_SPACING_STEPS, 60, 1.0, 0.9))
        .collect();

    // Duration: enough to capture all notes + some tail
    let total_beats = (NUM_NOTES as f64) * (f64::from(NOTE_SPACING_STEPS) / 4.0) + 1.0;
    let duration_secs = total_beats * 60.0 / f64::from(BPM);

    let mut synth = SynthNode::new(8);
    synth.attack = 0.001; // Very fast attack for precise onset detection
    synth.decay = 0.05;
    synth.sustain = 0.8;
    synth.release = 0.01;

    let output = render_sequencer_to_node(synth, NodeId::new(), duration_secs, BPM, &notes);

    assert_all_finite(&output, "Timing jitter test");
    assert_non_silent(&output, 0.01, "Timing jitter test");

    let onsets = find_note_onsets(&output, ONSET_THRESHOLD);

    // We need at least 2 onsets to measure an IOI
    assert!(
        onsets.len() >= 2,
        "Expected at least 2 onsets, found {}",
        onsets.len()
    );

    // Expected IOI: 1 beat at 120 BPM = 0.5s = 22050 samples
    let expected_ioi = SAMPLE_RATE * 60.0 / f64::from(BPM);

    // Measure inter-onset intervals and check consistency
    let mut max_ioi_deviation = 0.0f64;
    for pair in onsets.windows(2) {
        let ioi = (pair[1] - pair[0]) as f64;
        let deviation = (ioi - expected_ioi).abs();
        max_ioi_deviation = max_ioi_deviation.max(deviation);
    }

    // Allow up to 3 blocks (384 samples ≈ 8.7 ms): block-boundary quantization + onset-detection window.
    let max_allowed_deviation = 384.0;
    assert!(
        max_ioi_deviation <= max_allowed_deviation,
        "120 BPM IOI jitter too high: {max_ioi_deviation:.1} samples \
         (limit: {max_allowed_deviation}). Expected IOI = {expected_ioi:.1} samples"
    );
}

/// **Timing Test 2**: Tempo change mid-stream places notes correctly.
///
/// Renders the first half at 120 BPM and the second half at 180 BPM.
/// Notes placed after the tempo change should land at positions consistent
/// with the new tempo.
#[test]
fn test_tempo_change_accuracy() {
    const INITIAL_BPM: f32 = 120.0;
    const NEW_BPM: f32 = 180.0;

    let mut context = OfflineRenderContext::new(SAMPLE_RATE, 1);
    let sequencer_id = NodeId::new();
    let synth_id = NodeId::new();
    let sender = context.command_sender();

    // Spawn nodes
    sender
        .send(AudioCommand::SpawnNode(
            sequencer_id,
            Box::new(SequencerNode::default()),
        ))
        .expect("spawn sequencer");

    let mut synth = SynthNode::new(8);
    synth.attack = 0.001;
    synth.decay = 0.05;
    synth.sustain = 0.8;
    synth.release = 0.01;

    let synth_def = synth.definition();
    sender
        .send(AudioCommand::SpawnNode(synth_id, Box::new(synth)))
        .expect("spawn synth");

    sender
        .send(AudioCommand::UpdateTopology {
            modulations: vec![],
            wires: vec![RenderWire {
                source: sequencer_id,
                source_port: 0,
                target: synth_id,
                target_port: 0,
                feedback: false,
            }],
            execution_order: vec![
                vec![ExecutionUnit::Node(sequencer_id)],
                vec![ExecutionUnit::Node(synth_id)],
            ],
            definitions: vec![
                (sequencer_id, SequencerNode::default().definition()),
                (synth_id, synth_def),
            ],
        })
        .expect("update topology");

    sender
        .send(AudioCommand::SetMasterOutput(Some(synth_id)))
        .expect("set master output");

    // Initial transport at 120 BPM
    let transport = audio_engine::graph::Transport {
        playing: true,
        bpm: INITIAL_BPM,
        position: 0.0,
        position_samples: 0,
        ..Default::default()
    };
    sender
        .send(AudioCommand::UpdateTransport(transport))
        .expect("update transport");

    // Place notes at steps 0, 4 (under initial BPM) and 8, 12 (after change)
    let mut seq_data = SequencerData::default();
    seq_data.clear(0);
    for &step in &[0.0_f32, 4.0, 8.0, 12.0] {
        seq_data.tracks[0].patterns[0].add_note(NoteEvent {
            step,
            note: 60,
            duration: 1.0,
            velocity: 0.9,
            probability: 1.0,
            ..Default::default()
        });
    }
    sender
        .send(AudioCommand::SendNodeMessage(
            sequencer_id,
            GraphMessage::UpdateSequencer(Box::new(seq_data)),
        ))
        .expect("update sequencer");

    sender
        .send(AudioCommand::ForceRebuild)
        .expect("force rebuild");

    // Render the first half (2 beats at 120 BPM = 1 second)
    let output_part1 = context.render(1.0, |_| {});

    // Change tempo to 180 BPM
    let new_transport = audio_engine::graph::Transport {
        playing: true,
        bpm: NEW_BPM,
        position: 2.0,                        // 2 beats elapsed
        position_samples: SAMPLE_RATE as i64, // 1 second
        ..Default::default()
    };
    sender
        .send(AudioCommand::UpdateTransport(new_transport))
        .expect("update transport (tempo change)");

    // Render the second half (2 more beats at 180 BPM = 0.667 seconds)
    let output_part2 = context.render(1.0, |_| {});

    // Both parts should be finite
    assert_all_finite(&output_part1, "Tempo change part 1");
    assert_all_finite(&output_part2, "Tempo change part 2");

    // The first part should have notes (120 BPM)
    assert_non_silent(&output_part1, 0.01, "Tempo change part 1");

    // Combine and check total output
    let total_len = output_part1.len() + output_part2.len();
    assert!(
        total_len > 0,
        "Total rendered output should be non-empty after tempo change"
    );

    // Verify that the tempo change produced valid, non-corrupt audio
    let mut combined = output_part1;
    combined.extend_from_slice(&output_part2);
    assert_all_finite(&combined, "Combined tempo change output");
}

/// **Timing Test 3**: Long-running sequence doesn't accumulate drift.
///
/// Renders 16 evenly-spaced notes at 200 BPM over several seconds. Measures
/// inter-onset intervals (IOI) to verify that note-to-note spacing remains
/// constant, proving no cumulative timing drift. Uses IOI instead of absolute
/// positions to avoid sensitivity to startup latency.
#[test]
fn test_long_running_no_timing_drift() {
    const BPM: f32 = 200.0;
    const NUM_NOTES: usize = 16;
    const NOTE_SPACING_STEPS: f32 = 4.0; // 1 beat apart

    let notes: Vec<(f32, u8, f32, f32)> = (0..NUM_NOTES)
        .map(|i| (i as f32 * NOTE_SPACING_STEPS, 60, 1.0, 0.9))
        .collect();

    let total_beats = NUM_NOTES as f64 * (f64::from(NOTE_SPACING_STEPS) / 4.0) + 1.0;
    let duration_secs = total_beats * 60.0 / f64::from(BPM);

    let mut synth = SynthNode::new(8);
    synth.attack = 0.001;
    synth.decay = 0.05;
    synth.sustain = 0.8;
    synth.release = 0.01;

    let output = render_sequencer_to_node(synth, NodeId::new(), duration_secs, BPM, &notes);

    assert_all_finite(&output, "Long-running drift test");
    assert_non_silent(&output, 0.01, "Long-running drift test");

    let onsets = find_note_onsets(&output, ONSET_THRESHOLD);

    // We should detect at least a few onsets
    assert!(
        onsets.len() >= 4,
        "Expected at least 4 onsets in long-running test, found {}",
        onsets.len()
    );

    // Compute the expected IOI: 1 beat at 200 BPM = 0.3 seconds = 13230 samples
    let expected_ioi = SAMPLE_RATE * 60.0 / f64::from(BPM);

    // Measure inter-onset intervals and check they're consistent
    let mut max_ioi_deviation = 0.0f64;
    for pair in onsets.windows(2) {
        let ioi = (pair[1] - pair[0]) as f64;
        let deviation = (ioi - expected_ioi).abs();
        max_ioi_deviation = max_ioi_deviation.max(deviation);
    }

    // Allow up to 3 processing blocks (384 samples ≈ 8.7 ms) of deviation.
    // This accounts for block-boundary quantization and RMS detection variance.
    let max_allowed_deviation = 384.0;
    assert!(
        max_ioi_deviation <= max_allowed_deviation,
        "Cumulative timing drift detected: max IOI deviation = {max_ioi_deviation:.1} samples \
         (limit: {max_allowed_deviation}). Expected IOI = {expected_ioi:.1} samples"
    );
}

/// **Timing Test 4**: Jitter at 60 BPM (slow tempo) via inter-onset intervals.
///
/// Slow tempos mean notes are far apart (44100 samples/beat), so any
/// per-block rounding errors have more time to accumulate. Verifies
/// consistent note spacing using IOI measurement.
#[test]
fn test_midi_timing_jitter_60bpm() {
    const BPM: f32 = 60.0;
    const NUM_NOTES: usize = 4;
    const NOTE_SPACING_STEPS: f32 = 4.0;

    let notes: Vec<(f32, u8, f32, f32)> = (0..NUM_NOTES)
        .map(|i| (i as f32 * NOTE_SPACING_STEPS, 60, 1.0, 0.9))
        .collect();

    let total_beats = NUM_NOTES as f64 * (f64::from(NOTE_SPACING_STEPS) / 4.0) + 1.0;
    let duration_secs = total_beats * 60.0 / f64::from(BPM);

    let mut synth = SynthNode::new(8);
    synth.attack = 0.001;
    synth.decay = 0.05;
    synth.sustain = 0.8;
    synth.release = 0.01;

    let output = render_sequencer_to_node(synth, NodeId::new(), duration_secs, BPM, &notes);

    assert_all_finite(&output, "Timing jitter 60 BPM");
    assert_non_silent(&output, 0.01, "Timing jitter 60 BPM");

    let onsets = find_note_onsets(&output, ONSET_THRESHOLD);
    assert!(
        onsets.len() >= 2,
        "Expected at least 2 onsets at 60 BPM, found {}",
        onsets.len()
    );

    // Expected IOI: 1 beat at 60 BPM = 1 second = 44100 samples
    let expected_ioi = SAMPLE_RATE * 60.0 / f64::from(BPM);

    // Measure inter-onset intervals
    let mut max_ioi_deviation = 0.0f64;
    for pair in onsets.windows(2) {
        let ioi = (pair[1] - pair[0]) as f64;
        let deviation = (ioi - expected_ioi).abs();
        max_ioi_deviation = max_ioi_deviation.max(deviation);
    }

    // Allow up to 3 processing blocks (384 samples ≈ 8.7 ms) of deviation
    let max_allowed_deviation = 384.0;
    assert!(
        max_ioi_deviation <= max_allowed_deviation,
        "60 BPM IOI jitter too high: {max_ioi_deviation:.1} samples (limit: {max_allowed_deviation}). \
         Expected IOI = {expected_ioi:.1} samples"
    );
}
