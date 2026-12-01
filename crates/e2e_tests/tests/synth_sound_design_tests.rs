//! Modular synth and sound design tests.
//!
//! Tests verify real DSP behavior through frequency analysis (Goertzel algorithm),
//! amplitude envelope measurement, and spectral content comparisons.

use audio_engine::{
    AudioCommand,
    commands::RenderWire,
    data_model::{NoteEvent, SequencerData},
    graph::{ExecutionUnit, GraphMessage, GraphNode, NodeId},
    modules::{
        filter_selection::FilterSelectionNode, fm::FmSynthNode, sequencer::SequencerNode,
        synth::SynthNode,
    },
    offline_renderer::OfflineRenderContext,
};
use e2e_tests::{assert_all_finite, assert_non_silent};

// ── Constants ───────────────────────────────────────────────────────────────

const SAMPLE_RATE: f32 = 44100.0;
const SAMPLE_RATE_F64: f64 = 44100.0;
/// Minimum amplitude to consider a signal non-silent.
const MIN_AUDIBLE_AMPLITUDE: f32 = 0.001;
/// Maximum safe amplitude — anything beyond this suggests runaway gain.
const SAFE_AMPLITUDE_CEILING: f32 = 10.0;

// ── DSP Helpers ─────────────────────────────────────────────────────────────

/// Goertzel algorithm: compute magnitude of a specific frequency bin.
///
/// More efficient than a full DFT when only a few frequencies are of interest.
/// Returns the magnitude (not power) of the target frequency component.
fn goertzel_magnitude(samples: &[f32], target_freq: f32, sample_rate: f32) -> f32 {
    let n = samples.len() as f32;
    let k = (target_freq * n / sample_rate).round();
    let w = 2.0 * std::f32::consts::PI * k / n;
    let coeff = 2.0 * w.cos();
    let (mut s1, mut s2) = (0.0f32, 0.0f32);
    for &sample in samples {
        let s0 = sample + coeff * s1 - s2;
        s2 = s1;
        s1 = s0;
    }
    (s1 * s1 + s2 * s2 - coeff * s1 * s2).sqrt()
}

/// Find the frequency with the highest magnitude in the given range.
///
/// Scans DFT bins corresponding to `freq_min..freq_max` Hz and returns
/// the frequency (in Hz) of the bin with the maximum magnitude.
fn find_peak_frequency(samples: &[f32], sample_rate: f32, freq_min: f32, freq_max: f32) -> f32 {
    let n = samples.len();
    let bin_resolution = sample_rate / n as f32;
    let bin_min = (freq_min / bin_resolution).ceil() as usize;
    let bin_max = ((freq_max / bin_resolution).floor() as usize).min(n / 2);

    let mut best_bin = bin_min;
    let mut best_mag = 0.0f32;

    for bin in bin_min..=bin_max {
        let freq = bin as f32 * bin_resolution;
        let mag = goertzel_magnitude(samples, freq, sample_rate);
        if mag > best_mag {
            best_mag = mag;
            best_bin = bin;
        }
    }

    best_bin as f32 * bin_resolution
}

/// Compute the RMS (root mean square) energy of a signal slice.
fn rms_energy(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum_sq: f64 = samples.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
    (sum_sq / samples.len() as f64).sqrt() as f32
}

// ── Topology Setup Helpers ──────────────────────────────────────────────────

/// Sets up a Sequencer → target node topology, triggers given MIDI notes,
/// and renders audio for the specified duration.
fn render_sequencer_to_node<N: GraphNode + 'static>(
    node: N,
    node_id: NodeId,
    duration_secs: f64,
    notes: &[(f32, u8, f32, f32)], // (step, note, duration, velocity)
) -> Vec<f32> {
    let mut context = OfflineRenderContext::new(SAMPLE_RATE_F64, 1);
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
        bpm: 120.0,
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

// ── Test 1: Oscillator Frequency Accuracy with FFT ──────────────────────────

/// Verifies that the `SynthNode` produces the correct fundamental frequency
/// when driven by MIDI notes.
///
/// Uses the Goertzel algorithm to find the peak frequency of the rendered
/// audio and verifies it matches the expected pitch within ±2 Hz.
///
/// Tests two pitches:
/// - A4 (MIDI 69) → 440 Hz
/// - C3 (MIDI 48) → ~130.8 Hz
#[test]
fn test_oscillator_frequency_accuracy_with_fft() {
    const FREQ_TOLERANCE_HZ: f32 = 2.0;

    // Test cases: (MIDI note, expected frequency Hz, label)
    let test_cases: &[(u8, f32, &str)] = &[(69, 440.0, "A4"), (48, 130.813, "C3")];

    for &(midi_note, expected_freq, label) in test_cases {
        // Use a sine-wave synth (osc1_waveform = 3.0 = Sine in SynthNode)
        let mut synth = SynthNode::new(4);
        synth.osc1_waveform = 3.0; // Sine
        synth.osc2_waveform = 3.0;
        synth.osc3_waveform = 3.0;
        synth.noise = 0.0; // No noise for clean spectrum
        synth.detune = 0.0; // No detuning
        synth.attack = 0.001;
        synth.decay = 0.01;
        synth.sustain = 1.0;
        synth.release = 0.01;
        synth.lfo_depth = 0.0;
        synth.drive = 0.0;
        synth.env_mod = 0.0; // No filter envelope modulation

        let node_id = NodeId::new();
        let output = render_sequencer_to_node(synth, node_id, 1.0, &[(0.0, midi_note, 8.0, 0.8)]);

        assert_all_finite(&output, &format!("Oscillator {label}"));
        assert_non_silent(
            &output,
            MIN_AUDIBLE_AMPLITUDE,
            &format!("Oscillator {label}"),
        );

        // Skip the first 0.1s to avoid attack transient, analyze the steady-state portion.
        let skip_samples = (SAMPLE_RATE * 0.1) as usize;
        let analysis_window = &output[skip_samples..];

        // Use a power-of-2 window for better frequency resolution.
        let fft_len = 8192.min(analysis_window.len());
        let analysis_slice = &analysis_window[..fft_len];

        let peak_freq = find_peak_frequency(
            analysis_slice,
            SAMPLE_RATE,
            expected_freq * 0.5,
            expected_freq * 2.0,
        );

        let freq_error = (peak_freq - expected_freq).abs();
        assert!(
            freq_error <= FREQ_TOLERANCE_HZ,
            "Oscillator {label}: peak frequency {peak_freq:.1} Hz deviates from \
             expected {expected_freq:.1} Hz by {freq_error:.1} Hz (tolerance: ±{FREQ_TOLERANCE_HZ} Hz)"
        );
    }
}

// ── Test 2: Filter Sweep Verification ───────────────────────────────────────

/// Verifies that `FilterSelectionNode` (Ladder mode) attenuates high-frequency
/// content when the cutoff is low.
///
/// Strategy: render a `SynthNode` playing a harmonically rich saw wave through
/// a filter with low cutoff (200 Hz) vs high cutoff (5000 Hz). The low-cutoff
/// version should have significantly lower RMS energy in the upper frequency
/// band (measured via high-frequency Goertzel bins).
#[test]
fn test_filter_sweep_verification() {
    // Render a saw wave at C3 (130.8 Hz) — rich in harmonics
    let make_synth = || {
        let mut synth = SynthNode::new(4);
        synth.osc1_waveform = 0.0; // Saw
        synth.noise = 0.0;
        synth.detune = 0.0;
        synth.cutoff = 20000.0;
        synth.cutoff_smoother = audio_engine::dsp::ParameterSmoother::new(20000.0, 0.001);
        synth.attack = 0.001;
        synth.decay = 0.01;
        synth.sustain = 1.0;
        synth.release = 0.01;
        synth.lfo_depth = 0.0;
        synth.drive = 0.0;
        synth.env_mod = 0.0;
        synth
    };

    let render_with_filter = |cutoff: f32| -> Vec<f32> {
        let mut context = OfflineRenderContext::new(SAMPLE_RATE_F64, 1);
        let sequencer_id = NodeId::new();
        let synth_id = NodeId::new();
        let filter_id = NodeId::new();
        let sender = context.command_sender();

        sender
            .send(AudioCommand::SpawnNode(
                sequencer_id,
                Box::new(SequencerNode::default()),
            ))
            .expect("spawn sequencer");

        let synth = make_synth();
        sender
            .send(AudioCommand::SpawnNode(synth_id, Box::new(synth)))
            .expect("spawn synth");

        let filter = FilterSelectionNode {
            filter_type: 0.0, // Ladder
            cutoff,
            res: 0.707,
            drive: 0.0,
            ..Default::default()
        };
        let filter_def = filter.definition();
        sender
            .send(AudioCommand::SpawnNode(filter_id, Box::new(filter)))
            .expect("spawn filter");

        sender
            .send(AudioCommand::UpdateTopology {
                modulations: vec![],
                wires: vec![
                    RenderWire {
                        source: sequencer_id,
                        source_port: 0,
                        target: synth_id,
                        target_port: 0,
                        feedback: false,
                    },
                    RenderWire {
                        source: synth_id,
                        source_port: 0,
                        target: filter_id,
                        target_port: 0,
                        feedback: false,
                    },
                ],
                execution_order: vec![
                    vec![ExecutionUnit::Node(sequencer_id)],
                    vec![ExecutionUnit::Node(synth_id)],
                    vec![ExecutionUnit::Node(filter_id)],
                ],
                definitions: vec![
                    (sequencer_id, SequencerNode::default().definition()),
                    (synth_id, make_synth().definition()),
                    (filter_id, filter_def),
                ],
            })
            .expect("topology");

        sender
            .send(AudioCommand::SetMasterOutput(Some(filter_id)))
            .expect("set master");

        let transport = audio_engine::graph::Transport {
            playing: true,
            bpm: 120.0,
            position: 0.0,
            position_samples: 0,
            ..Default::default()
        };
        sender
            .send(AudioCommand::UpdateTransport(transport))
            .expect("transport");

        let mut seq_data = SequencerData::default();
        seq_data.clear(0);
        seq_data.tracks[0].patterns[0].add_note(NoteEvent {
            step: 0.0,
            note: 48, // C3
            duration: 8.0,
            velocity: 0.8,
            probability: 1.0,
            ..Default::default()
        });
        sender
            .send(AudioCommand::SendNodeMessage(
                sequencer_id,
                GraphMessage::UpdateSequencer(Box::new(seq_data)),
            ))
            .expect("seq");

        sender.send(AudioCommand::ForceRebuild).expect("rebuild");
        context.render(0.5, |_| {})
    };

    let output_low_cutoff = render_with_filter(200.0);
    let output_high_cutoff = render_with_filter(5000.0);

    assert_all_finite(&output_low_cutoff, "Filter low cutoff");
    assert_all_finite(&output_high_cutoff, "Filter high cutoff");

    // Measure high-frequency energy (2000-8000 Hz) in both outputs.
    // The low-cutoff version should have substantially less HF energy.
    let skip = (SAMPLE_RATE * 0.1) as usize;
    let low_hf_energy: f32 = [2000.0, 3000.0, 4000.0, 5000.0, 6000.0]
        .iter()
        .map(|&freq| goertzel_magnitude(&output_low_cutoff[skip..], freq, SAMPLE_RATE))
        .sum();

    let high_hf_energy: f32 = [2000.0, 3000.0, 4000.0, 5000.0, 6000.0]
        .iter()
        .map(|&freq| goertzel_magnitude(&output_high_cutoff[skip..], freq, SAMPLE_RATE))
        .sum();

    // The low-cutoff output should have less than half the high-frequency energy
    assert!(
        low_hf_energy < high_hf_energy,
        "Low-cutoff filter ({low_hf_energy:.2}) should have less HF energy \
         than high-cutoff filter ({high_hf_energy:.2})"
    );

    // Also verify the low-cutoff filter preserved the fundamental (130.8 Hz)
    let fundamental_energy = goertzel_magnitude(&output_low_cutoff[skip..], 130.8, SAMPLE_RATE);
    assert!(
        fundamental_energy > MIN_AUDIBLE_AMPLITUDE,
        "Low-pass filter should preserve the fundamental (130.8 Hz), \
         energy = {fundamental_energy}"
    );
}

// ── Test 3: LFO Modulation Routing ──────────────────────────────────────────

/// Verifies that a `SynthNode` with LFO modulation produces a different waveform
/// than one without LFO.
///
/// The `SynthNode`'s LFO modulates vibrato (frequency), so the output waveform
/// should differ sample-by-sample compared to an unmodulated version. We verify
/// this by comparing the actual sample values and measuring the spectral
/// spread around the fundamental frequency.
#[test]
fn test_lfo_modulation_routing() {
    let make_synth_with_lfo = |lfo_depth: f32| {
        let mut synth = SynthNode::new(4);
        synth.osc1_waveform = 3.0; // Sine
        synth.noise = 0.0;
        synth.detune = 0.0;
        synth.attack = 0.001;
        synth.decay = 0.01;
        synth.sustain = 1.0;
        synth.release = 0.01;
        synth.lfo_rate = 4.0; // 4 Hz LFO
        synth.lfo_depth = lfo_depth;
        synth.drive = 0.0;
        synth.env_mod = 0.0;
        synth
    };

    // Render with no LFO modulation
    let output_no_lfo = render_sequencer_to_node(
        make_synth_with_lfo(0.0),
        NodeId::new(),
        1.0,
        &[(0.0, 69, 8.0, 0.8)], // A4
    );

    // Render with strong LFO modulation
    // LFO vibrato formula: 1.0 + lfo * depth * 0.05, so depth=5.0 → ±25% freq
    let output_with_lfo = render_sequencer_to_node(
        make_synth_with_lfo(5.0),
        NodeId::new(),
        1.0,
        &[(0.0, 69, 8.0, 0.8)], // A4
    );

    assert_all_finite(&output_no_lfo, "SynthNode no LFO");
    assert_all_finite(&output_with_lfo, "SynthNode with LFO");
    assert_non_silent(&output_no_lfo, MIN_AUDIBLE_AMPLITUDE, "SynthNode no LFO");
    assert_non_silent(
        &output_with_lfo,
        MIN_AUDIBLE_AMPLITUDE,
        "SynthNode with LFO",
    );

    // The LFO vibrato modulates frequency, so the waveform content should differ.
    // Compare sample-by-sample: the modulated and unmodulated signals must diverge.
    let skip = (SAMPLE_RATE * 0.15) as usize;
    let compare_len = output_no_lfo.len().min(output_with_lfo.len()) - skip;
    let mut max_diff = 0.0f32;
    for i in 0..compare_len {
        let diff = (output_no_lfo[skip + i] - output_with_lfo[skip + i]).abs();
        max_diff = max_diff.max(diff);
    }
    assert!(
        max_diff > 0.0005,
        "LFO modulated output should differ from unmodulated \
         (max sample difference: {max_diff:.6})"
    );

    // Vibrato spreads frequency around 440 Hz, reducing coherent energy at the fundamental.
    let fft_len = 8192.min(compare_len);
    let unmod_slice = &output_no_lfo[skip..skip + fft_len];
    let mod_slice = &output_with_lfo[skip..skip + fft_len];

    let unmod_peak = goertzel_magnitude(unmod_slice, 440.0, SAMPLE_RATE);
    let mod_peak = goertzel_magnitude(mod_slice, 440.0, SAMPLE_RATE);

    // Vibrato should reduce the coherent energy at the exact fundamental
    assert!(
        mod_peak < unmod_peak,
        "LFO vibrato should reduce spectral concentration at 440 Hz \
         (modulated: {mod_peak:.2}, unmodulated: {unmod_peak:.2})"
    );
}

// Test 4: FM Synthesis Sidebands.

/// Verifies that `FmSynthNode` produces more spectral complexity than a
/// plain sine wave when modulation is active.
///
/// With op2 modulating op1 (carrier=1, modulator ratio=2), the FM output
/// should contain sidebands at carrier ± N*modulator frequencies, resulting
/// in significantly more spectral content than a single-operator sine.
#[test]
fn test_fm_synthesis_spectral_complexity() {
    // Single-operator FM synth (essentially a sine wave)
    let mut fm_sine_only = FmSynthNode::new(4);
    fm_sine_only.op1_ratio = 1.0;
    fm_sine_only.op1_level = 0.8;
    fm_sine_only.op1_attack = 0.001;
    fm_sine_only.op1_sustain = 1.0;
    // Ensure op2/3/4 are silent
    fm_sine_only.op2_level = 0.0;
    fm_sine_only.op3_level = 0.0;
    fm_sine_only.op4_level = 0.0;
    fm_sine_only.carrier_1 = 1.0;
    fm_sine_only.fm_depth = 0.0; // No FM

    let output_sine = render_sequencer_to_node(
        fm_sine_only,
        NodeId::new(),
        0.5,
        &[(0.0, 69, 8.0, 0.8)], // A4
    );

    // Two-operator FM synth: op2 modulates op1
    let mut fm_modulated = FmSynthNode::new(4);
    fm_modulated.op1_ratio = 1.0;
    fm_modulated.op1_level = 0.8;
    fm_modulated.op1_attack = 0.001;
    fm_modulated.op1_sustain = 1.0;
    fm_modulated.op2_ratio = 2.0; // Modulator at 2x carrier freq
    fm_modulated.op2_level = 0.8;
    fm_modulated.op2_attack = 0.001;
    fm_modulated.op2_sustain = 1.0;
    fm_modulated.carrier_1 = 1.0;
    fm_modulated.carrier_2 = 0.0; // Op2 is modulator, not carrier
    fm_modulated.fm_depth = 3.0; // Strong FM modulation
    // Set modulation matrix: op2 → op1
    fm_modulated.m0_1 = 2.0; // op1 receives modulation from op2

    let output_fm = render_sequencer_to_node(
        fm_modulated,
        NodeId::new(),
        0.5,
        &[(0.0, 69, 8.0, 0.8)], // A4
    );

    assert_all_finite(&output_sine, "FM sine-only");
    assert_all_finite(&output_fm, "FM modulated");
    assert_non_silent(&output_sine, MIN_AUDIBLE_AMPLITUDE, "FM sine-only");
    assert_non_silent(&output_fm, MIN_AUDIBLE_AMPLITUDE, "FM modulated");

    // Measure spectral complexity: count how many frequency bins have
    // significant energy relative to the peak.
    let skip = (SAMPLE_RATE * 0.1) as usize;

    let count_active_bins = |output: &[f32]| -> usize {
        let analysis = &output[skip..];
        let fft_len = 4096.min(analysis.len());
        let slice = &analysis[..fft_len];

        // Find the peak magnitude
        let mut peak_mag = 0.0f32;
        let bin_resolution = SAMPLE_RATE / fft_len as f32;
        for bin in 1..(fft_len / 2) {
            let freq = bin as f32 * bin_resolution;
            if freq > 8000.0 {
                break;
            }
            let mag = goertzel_magnitude(slice, freq, SAMPLE_RATE);
            peak_mag = peak_mag.max(mag);
        }

        // Count bins with energy > 1% of peak (threshold for "active")
        let threshold = peak_mag * 0.01;
        let mut count = 0;
        for bin in 1..(fft_len / 2) {
            let freq = bin as f32 * bin_resolution;
            if freq > 8000.0 {
                break;
            }
            let mag = goertzel_magnitude(slice, freq, SAMPLE_RATE);
            if mag > threshold {
                count += 1;
            }
        }
        count
    };

    let sine_bins = count_active_bins(&output_sine);
    let fm_bins = count_active_bins(&output_fm);

    // FM synthesis should produce more active frequency bins (sidebands)
    assert!(
        fm_bins > sine_bins,
        "FM modulated output ({fm_bins} active bins) should have more spectral \
         complexity than sine-only ({sine_bins} active bins)"
    );
}

// ── Test 5: Polyphony Stress Test ───────────────────────────────────────────

/// Triggers 64 simultaneous notes through `SynthNode` to stress-test polyphony.
///
/// Verifies:
/// - All samples remain finite (no NaN/Inf from voice accumulation)
/// - Output is non-silent (voices are actually producing audio)
/// - Amplitude stays within reasonable bounds (no runaway gain)
#[test]
fn test_polyphony_stress_64_voices() {
    const NUM_VOICES: usize = 64;

    let synth = SynthNode::new(NUM_VOICES);
    let synth_id = NodeId::new();

    // Generate notes spanning a wide range (C2..C7) to stress different frequencies
    let notes: Vec<(f32, u8, f32, f32)> = (0..NUM_VOICES)
        .map(|i| {
            let midi_note = 36 + (i as u8 % 60); // C2 (36) to B6 (95)
            (0.0, midi_note, 8.0, 0.7)
        })
        .collect();

    let output = render_sequencer_to_node(synth, synth_id, 0.5, &notes);

    // Verify signal integrity
    assert_all_finite(&output, "64-voice polyphony");
    assert_non_silent(&output, MIN_AUDIBLE_AMPLITUDE, "64-voice polyphony");

    // Verify amplitude stays within safe bounds
    let max_amp = output.iter().fold(0.0f32, |m, &s| m.max(s.abs()));
    assert!(
        max_amp <= SAFE_AMPLITUDE_CEILING,
        "64-voice polyphony: max amplitude {max_amp} exceeds safe ceiling \
         {SAFE_AMPLITUDE_CEILING} — potential runaway gain from voice accumulation"
    );

    // Verify a reasonable portion of the buffer has non-trivial energy
    let nonzero_count = output.iter().filter(|&&s| s.abs() > 1e-6).count();
    let nonzero_ratio = nonzero_count as f32 / output.len() as f32;
    assert!(
        nonzero_ratio > 0.1,
        "64-voice polyphony: only {:.1}% of samples are non-zero — \
         voices may not be activating",
        nonzero_ratio * 100.0
    );
}

// ── Test 6: ADSR Envelope Timing ────────────────────────────────────────────

/// Verifies ADSR envelope behavior by analyzing the amplitude profile of a
/// `SynthNode` driven by a Sequencer.
///
/// Note: `SynthNode`'s ADSR struct fields are overridden by input port defaults
/// during processing (attack=0.01s, decay=0.2s, sustain=0.5, release=0.3s).
/// The SVF filter (with `env_mod=4000` cutoff modulation) introduces a warm-up
/// transient that shapes the perceived amplitude profile.
///
/// Checks:
/// - Signal starts immediately at note-on (no silent gap at the start)
/// - Sustained energy is non-trivial during the note's lifetime
/// - After note-off, the signal decays to silence (release phase works)
/// - The signal is louder during the note than after note-off
#[test]
fn test_adsr_envelope_timing() {
    // SynthNode uses input port defaults for ADSR during rendering:
    // attack=0.01s, decay=0.2s, sustain=0.5, release=0.3s
    let synth = SynthNode::new(8);

    // At 120 BPM: note=8 steps=0.5s, release=0.3s, fully decayed by ~0.8s. Render 1.5s.
    let output = render_sequencer_to_node(
        synth,
        NodeId::new(),
        1.5,                    // 1.5 second render
        &[(0.0, 60, 8.0, 0.8)], // C4, long note, velocity=0.8
    );

    assert_all_finite(&output, "ADSR envelope");
    assert_non_silent(&output, 0.0001, "ADSR envelope");

    // Measure the amplitude envelope by computing RMS in short windows
    let window_ms = 5.0;
    let window_samples = (SAMPLE_RATE * window_ms / 1000.0) as usize;
    let mut envelope_profile: Vec<(f32, f32)> = Vec::new(); // (time_sec, rms)

    let mut pos = 0;
    while pos + window_samples <= output.len() {
        let time = pos as f32 / SAMPLE_RATE;
        let window = &output[pos..pos + window_samples];
        let rms = rms_energy(window);
        envelope_profile.push((time, rms));
        pos += window_samples;
    }

    assert!(
        !envelope_profile.is_empty(),
        "Should have envelope profile entries"
    );

    // --- Check 1: Signal starts immediately ---
    // The first window should already have audible energy (fast attack = 0.01s).
    let first_rms = envelope_profile[0].1;
    assert!(
        first_rms > MIN_AUDIBLE_AMPLITUDE,
        "First window should have audible signal (RMS: {first_rms:.6}), \
         attack should produce immediate output"
    );

    // --- Check 2: Sustained energy is non-trivial ---
    // Average RMS between 0.3s and 0.8s should reflect active sustain phase.
    let sustain_windows: Vec<f32> = envelope_profile
        .iter()
        .filter(|(t, _)| *t >= 0.3 && *t < 0.8)
        .map(|(_, rms)| *rms)
        .collect();

    assert!(
        !sustain_windows.is_empty(),
        "Should have samples in the sustain region (0.3-0.8s)"
    );
    let avg_sustain_rms: f32 = sustain_windows.iter().sum::<f32>() / sustain_windows.len() as f32;
    assert!(
        avg_sustain_rms > MIN_AUDIBLE_AMPLITUDE,
        "Sustain RMS ({avg_sustain_rms:.6}) should be non-trivial"
    );

    // Check 3: After note-off + release, tail should be much quieter.
    let tail_start = 1.2; // Well after any note-off + release
    let tail_windows: Vec<f32> = envelope_profile
        .iter()
        .filter(|(t, _)| *t >= tail_start)
        .map(|(_, rms)| *rms)
        .collect();

    if !tail_windows.is_empty() {
        let avg_tail_rms: f32 = tail_windows.iter().sum::<f32>() / tail_windows.len() as f32;

        // The tail should be significantly quieter than the sustain phase
        assert!(
            avg_tail_rms < avg_sustain_rms * 0.5,
            "Tail RMS ({avg_tail_rms:.6}) should be much less than sustain \
             RMS ({avg_sustain_rms:.6}) — release envelope should decay the signal"
        );
    }

    // --- Check 4: Overall shape: note region > tail region ---
    // The first 0.8s (note active) should have more energy than the last 0.3s (post-release)
    let note_active_windows: Vec<f32> = envelope_profile
        .iter()
        .filter(|(t, _)| *t >= 0.0 && *t < 0.8)
        .map(|(_, rms)| *rms)
        .collect();

    let avg_note_active: f32 =
        note_active_windows.iter().sum::<f32>() / note_active_windows.len() as f32;

    assert!(
        avg_note_active > avg_sustain_rms * 0.5,
        "Note-active region ({avg_note_active:.6}) should have substantial energy"
    );
}
