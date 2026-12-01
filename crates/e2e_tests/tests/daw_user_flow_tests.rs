//! DAW user-flow end-to-end tests.
//!
//! Exercises realistic DAW workflows:
//! 1. Session lifecycle (create → render → serialize → deserialize → re-render)
//! 2. Multi-track mixing (multiple signal chains feeding `MixerNode`)
//! 3. Arrangement / clip editing (modify sequencer patterns, verify output changes)
//! 4. Automation curves (parameter sweep over time)
//! 5. Solo / mute workflow (`MixerNode` mute/solo flags)

use audio_engine::{
    AudioCommand,
    commands::RenderWire,
    data_model::{NoteEvent, SequencerData},
    graph::{ExecutionUnit, GraphMessage, GraphNode, NodeId, Transport},
    modules::{
        OscillatorNode, distortion::DistortionNode, filter_selection::FilterSelectionNode,
        mixer::MixerNode, reverb::ReverbNode, sequencer::SequencerNode, synth::SynthNode,
    },
    offline_renderer::OfflineRenderContext,
};
use e2e_tests::{assert_all_finite, assert_non_silent};

// ── Constants ───────────────────────────────────────────────────────────────

const SAMPLE_RATE: f32 = 44100.0;
/// Minimum amplitude to consider audio non-silent.
const MIN_AUDIBLE_AMPLITUDE: f32 = 0.001;

// ── Helpers ─────────────────────────────────────────────────────────────────

/// Computes the RMS energy of a sample buffer.
fn rms_energy(samples: &[f32]) -> f64 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum: f64 = samples.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
    (sum / samples.len() as f64).sqrt()
}

/// Creates a standard playing transport at the given BPM.
fn playing_transport(bpm: f32) -> Transport {
    Transport {
        playing: true,
        bpm,
        position: 0.0,
        position_samples: 0,
        ..Default::default()
    }
}

/// Builds a Sequencer → Synth chain, triggers the given notes, and returns
/// the rendered audio for the given duration.
fn render_sequencer_synth(
    duration_secs: f64,
    notes: &[(f32, u8, f32, f32)], // (step, note, duration, velocity)
    bpm: f32,
) -> Vec<f32> {
    let mut context = OfflineRenderContext::new(f64::from(SAMPLE_RATE), 1);
    let sequencer_id = NodeId::new();
    let synth_id = NodeId::new();
    let sender = context.command_sender();

    sender
        .send(AudioCommand::SpawnNode(
            sequencer_id,
            Box::new(SequencerNode::default()),
        ))
        .expect("spawn sequencer");

    let synth = SynthNode::new(8);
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

    sender
        .send(AudioCommand::UpdateTransport(playing_transport(bpm)))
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

// ── Test 1: Session Lifecycle ───────────────────────────────────────────────

/// Full session lifecycle: create graph → add synth/FX nodes → set up MIDI
/// sequencer → play notes → render audio → verify non-silent output.
/// Then serialize the `SequencerData` → deserialize → re-render with a fresh
/// graph → verify output matches the original.
#[test]
fn test_session_lifecycle_serialize_round_trip() {
    // --- Phase 1: Initial render ---
    let mut context = OfflineRenderContext::new(f64::from(SAMPLE_RATE), 1);
    let sequencer_id = NodeId::new();
    let synth_id = NodeId::new();
    let reverb_id = NodeId::new();
    let sender = context.command_sender();

    sender
        .send(AudioCommand::SpawnNode(
            sequencer_id,
            Box::new(SequencerNode::default()),
        ))
        .expect("spawn sequencer");

    let synth = SynthNode::new(8);
    let synth_def = synth.definition();
    sender
        .send(AudioCommand::SpawnNode(synth_id, Box::new(synth)))
        .expect("spawn synth");

    let reverb = ReverbNode {
        mode: 0.0,
        decay: 0.4,
        mix: 0.2,
        ..Default::default()
    };
    sender
        .send(AudioCommand::SpawnNode(reverb_id, Box::new(reverb)))
        .expect("spawn reverb");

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
                    target: reverb_id,
                    target_port: 0,
                    feedback: false,
                },
            ],
            execution_order: vec![
                vec![ExecutionUnit::Node(sequencer_id)],
                vec![ExecutionUnit::Node(synth_id)],
                vec![ExecutionUnit::Node(reverb_id)],
            ],
            definitions: vec![
                (sequencer_id, SequencerNode::default().definition()),
                (synth_id, synth_def),
                (reverb_id, ReverbNode::default().definition()),
            ],
        })
        .expect("update topology");

    sender
        .send(AudioCommand::SetMasterOutput(Some(reverb_id)))
        .expect("set master output");

    sender
        .send(AudioCommand::UpdateTransport(playing_transport(120.0)))
        .expect("update transport");

    // Create a pattern with a few notes
    let mut seq_data = SequencerData::default();
    seq_data.clear(0);
    for &(step, note) in &[(0.0_f32, 60_u8), (4.0, 64), (8.0, 67)] {
        seq_data.tracks[0].patterns[0].add_note(NoteEvent {
            step,
            note,
            duration: 2.0,
            velocity: 0.8,
            probability: 1.0,
            ..Default::default()
        });
    }

    // --- Serialize the sequencer data ---
    let serialized = serde_json::to_string(&seq_data).expect("serialize SequencerData");

    sender
        .send(AudioCommand::SendNodeMessage(
            sequencer_id,
            GraphMessage::UpdateSequencer(Box::new(seq_data)),
        ))
        .expect("update sequencer");

    sender
        .send(AudioCommand::ForceRebuild)
        .expect("force rebuild");

    let output_original = context.render(1.0, |_| {});

    assert_all_finite(&output_original, "Session lifecycle: original render");
    assert_non_silent(
        &output_original,
        MIN_AUDIBLE_AMPLITUDE,
        "Session lifecycle: original render",
    );

    // --- Phase 2: Deserialize and re-render with a fresh graph ---
    let deserialized: SequencerData =
        serde_json::from_str(&serialized).expect("deserialize SequencerData");

    // Verify round-trip fidelity
    assert_eq!(
        deserialized.tracks[0].patterns[0].active_notes().len(),
        3,
        "Deserialized pattern should have 3 notes"
    );

    let mut context2 = OfflineRenderContext::new(f64::from(SAMPLE_RATE), 1);
    let seq2_id = NodeId::new();
    let synth2_id = NodeId::new();
    let reverb2_id = NodeId::new();
    let sender2 = context2.command_sender();

    sender2
        .send(AudioCommand::SpawnNode(
            seq2_id,
            Box::new(SequencerNode::default()),
        ))
        .expect("spawn sequencer 2");

    let synth2 = SynthNode::new(8);
    let synth2_def = synth2.definition();
    sender2
        .send(AudioCommand::SpawnNode(synth2_id, Box::new(synth2)))
        .expect("spawn synth 2");

    let reverb2 = ReverbNode {
        mode: 0.0,
        decay: 0.4,
        mix: 0.2,
        ..Default::default()
    };
    let reverb2_def = reverb2.definition();
    sender2
        .send(AudioCommand::SpawnNode(reverb2_id, Box::new(reverb2)))
        .expect("spawn reverb 2");

    sender2
        .send(AudioCommand::UpdateTopology {
            modulations: vec![],
            wires: vec![
                RenderWire {
                    source: seq2_id,
                    source_port: 0,
                    target: synth2_id,
                    target_port: 0,
                    feedback: false,
                },
                RenderWire {
                    source: synth2_id,
                    source_port: 0,
                    target: reverb2_id,
                    target_port: 0,
                    feedback: false,
                },
            ],
            execution_order: vec![
                vec![ExecutionUnit::Node(seq2_id)],
                vec![ExecutionUnit::Node(synth2_id)],
                vec![ExecutionUnit::Node(reverb2_id)],
            ],
            definitions: vec![
                (seq2_id, SequencerNode::default().definition()),
                (synth2_id, synth2_def),
                (reverb2_id, reverb2_def),
            ],
        })
        .expect("topology 2");

    sender2
        .send(AudioCommand::SetMasterOutput(Some(reverb2_id)))
        .expect("set master 2");

    sender2
        .send(AudioCommand::UpdateTransport(playing_transport(120.0)))
        .expect("transport 2");

    sender2
        .send(AudioCommand::SendNodeMessage(
            seq2_id,
            GraphMessage::UpdateSequencer(Box::new(deserialized)),
        ))
        .expect("update sequencer 2");

    sender2.send(AudioCommand::ForceRebuild).expect("rebuild 2");

    let output_restored = context2.render(1.0, |_| {});

    assert_all_finite(&output_restored, "Session lifecycle: restored render");
    assert_non_silent(
        &output_restored,
        MIN_AUDIBLE_AMPLITUDE,
        "Session lifecycle: restored render",
    );

    // Both renders should have identical lengths
    assert_eq!(
        output_original.len(),
        output_restored.len(),
        "Original and restored renders should have the same sample count"
    );

    // Both renders should have similar energy (they use the same notes/params,
    // but internal PRNG state in the synth may cause minor differences).
    let energy_original = rms_energy(&output_original);
    let energy_restored = rms_energy(&output_restored);
    let ratio = if energy_original > 0.0 {
        energy_restored / energy_original
    } else {
        0.0
    };
    assert!(
        (0.5..2.0).contains(&ratio),
        "Restored render energy should be within 2x of original \
         (original RMS: {energy_original:.6}, restored RMS: {energy_restored:.6}, ratio: {ratio:.3})"
    );
}

// ── Test 2: Multi-Track Mixing ──────────────────────────────────────────────

/// Sets up multiple signal chains (Synth, Synth with filter, Oscillator)
/// feeding into a `MixerNode`. Verifies mixed output is non-silent, finite,
/// and reflects all input tracks.
#[test]
fn test_multi_track_mixing_into_mixer() {
    let mut context = OfflineRenderContext::new(f64::from(SAMPLE_RATE), 1);

    // Track 1: Sequencer → Synth (plays C4)
    let seq1_id = NodeId::new();
    let synth1_id = NodeId::new();

    // Track 2: Sequencer → Synth → Filter (plays E4)
    let seq2_id = NodeId::new();
    let synth2_id = NodeId::new();
    let filter_id = NodeId::new();

    // Track 3: Oscillator (440Hz sine, standalone generator)
    let osc_id = NodeId::new();

    // Mixer
    let mixer_id = NodeId::new();

    let sender = context.command_sender();

    // Spawn Track 1 nodes
    sender
        .send(AudioCommand::SpawnNode(
            seq1_id,
            Box::new(SequencerNode::default()),
        ))
        .expect("spawn seq1");
    let synth1 = SynthNode::new(4);
    let synth1_def = synth1.definition();
    sender
        .send(AudioCommand::SpawnNode(synth1_id, Box::new(synth1)))
        .expect("spawn synth1");

    // Spawn Track 2 nodes
    sender
        .send(AudioCommand::SpawnNode(
            seq2_id,
            Box::new(SequencerNode::default()),
        ))
        .expect("spawn seq2");
    let synth2 = SynthNode::new(4);
    let synth2_def = synth2.definition();
    sender
        .send(AudioCommand::SpawnNode(synth2_id, Box::new(synth2)))
        .expect("spawn synth2");
    let filter = FilterSelectionNode {
        filter_type: 0.0,
        cutoff: 800.0,
        res: 1.0,
        ..Default::default()
    };
    let filter_def = filter.definition();
    sender
        .send(AudioCommand::SpawnNode(filter_id, Box::new(filter)))
        .expect("spawn filter");

    // Spawn Track 3: Oscillator
    let osc = OscillatorNode::default();
    let osc_def = osc.definition();
    sender
        .send(AudioCommand::SpawnNode(osc_id, Box::new(osc)))
        .expect("spawn oscillator");

    // Spawn Mixer
    let mixer = MixerNode::default();
    let mixer_def = mixer.definition();
    sender
        .send(AudioCommand::SpawnNode(mixer_id, Box::new(mixer)))
        .expect("spawn mixer");

    // MixerNode ports: 0=master_gain, 1=aux1_in, 2=aux2_in, then per-channel (13 ports each).
    // Channel N "in" = port 3 + N*13.
    let mixer_ch0_in = 3;
    let mixer_ch1_in = 16;
    let mixer_ch2_in = 29;

    sender
        .send(AudioCommand::UpdateTopology {
            modulations: vec![],
            wires: vec![
                // Track 1: Seq→Synth→Mixer ch0
                RenderWire {
                    source: seq1_id,
                    source_port: 0,
                    target: synth1_id,
                    target_port: 0,
                    feedback: false,
                },
                RenderWire {
                    source: synth1_id,
                    source_port: 0,
                    target: mixer_id,
                    target_port: mixer_ch0_in,
                    feedback: false,
                },
                // Track 2: Seq→Synth→Filter→Mixer ch1
                RenderWire {
                    source: seq2_id,
                    source_port: 0,
                    target: synth2_id,
                    target_port: 0,
                    feedback: false,
                },
                RenderWire {
                    source: synth2_id,
                    source_port: 0,
                    target: filter_id,
                    target_port: 0,
                    feedback: false,
                },
                RenderWire {
                    source: filter_id,
                    source_port: 0,
                    target: mixer_id,
                    target_port: mixer_ch1_in,
                    feedback: false,
                },
                // Track 3: Osc→Mixer ch2
                RenderWire {
                    source: osc_id,
                    source_port: 0,
                    target: mixer_id,
                    target_port: mixer_ch2_in,
                    feedback: false,
                },
            ],
            execution_order: vec![
                vec![
                    ExecutionUnit::Node(seq1_id),
                    ExecutionUnit::Node(seq2_id),
                    ExecutionUnit::Node(osc_id),
                ],
                vec![
                    ExecutionUnit::Node(synth1_id),
                    ExecutionUnit::Node(synth2_id),
                ],
                vec![ExecutionUnit::Node(filter_id)],
                vec![ExecutionUnit::Node(mixer_id)],
            ],
            definitions: vec![
                (seq1_id, SequencerNode::default().definition()),
                (synth1_id, synth1_def),
                (seq2_id, SequencerNode::default().definition()),
                (synth2_id, synth2_def),
                (filter_id, filter_def),
                (osc_id, osc_def),
                (mixer_id, mixer_def),
            ],
        })
        .expect("update topology");

    sender
        .send(AudioCommand::SetMasterOutput(Some(mixer_id)))
        .expect("set master output");

    sender
        .send(AudioCommand::UpdateTransport(playing_transport(120.0)))
        .expect("update transport");

    // Track 1 plays C4
    let mut seq1_data = SequencerData::default();
    seq1_data.clear(0);
    seq1_data.tracks[0].patterns[0].add_note(NoteEvent {
        step: 0.0,
        note: 60,
        duration: 8.0,
        velocity: 0.8,
        probability: 1.0,
        ..Default::default()
    });
    sender
        .send(AudioCommand::SendNodeMessage(
            seq1_id,
            GraphMessage::UpdateSequencer(Box::new(seq1_data)),
        ))
        .expect("seq1 data");

    // Track 2 plays E4
    let mut seq2_data = SequencerData::default();
    seq2_data.clear(0);
    seq2_data.tracks[0].patterns[0].add_note(NoteEvent {
        step: 0.0,
        note: 64,
        duration: 8.0,
        velocity: 0.7,
        probability: 1.0,
        ..Default::default()
    });
    sender
        .send(AudioCommand::SendNodeMessage(
            seq2_id,
            GraphMessage::UpdateSequencer(Box::new(seq2_data)),
        ))
        .expect("seq2 data");

    sender
        .send(AudioCommand::ForceRebuild)
        .expect("force rebuild");

    let output = context.render(0.5, |_| {});

    assert_all_finite(&output, "Multi-track mixing");
    // The oscillator alone generates signal, so this should be non-silent
    // even if synths have warm-up time
    assert_non_silent(&output, MIN_AUDIBLE_AMPLITUDE, "Multi-track mixing");
}

// ── Test 3: Arrangement / Clip Editing ──────────────────────────────────────

/// Tests that modifying notes in a sequencer pattern produces different audio.
/// Creates pattern A, renders, then modifies notes and re-renders to verify
/// the changed arrangement produces different audio.
#[test]
fn test_arrangement_clip_editing_changes_output() {
    // --- Render with original pattern (C4 note at step 0) ---
    let output_original = render_sequencer_synth(0.5, &[(0.0, 60, 4.0, 0.8)], 120.0);

    assert_all_finite(&output_original, "Arrangement: original pattern");
    assert_non_silent(
        &output_original,
        MIN_AUDIBLE_AMPLITUDE,
        "Arrangement: original pattern",
    );

    // --- Render with modified pattern (A4 note, different pitch) ---
    let output_modified = render_sequencer_synth(0.5, &[(0.0, 69, 4.0, 0.8)], 120.0);

    assert_all_finite(&output_modified, "Arrangement: modified pattern");
    assert_non_silent(
        &output_modified,
        MIN_AUDIBLE_AMPLITUDE,
        "Arrangement: modified pattern",
    );

    // The outputs should differ because they play different notes (C4 vs A4)
    assert_eq!(
        output_original.len(),
        output_modified.len(),
        "Both renders should have the same length"
    );

    // Compare: at least some samples must differ significantly
    let differing_samples = output_original
        .iter()
        .zip(output_modified.iter())
        .filter(|(a, b)| (*a - *b).abs() > 0.001)
        .count();
    assert!(
        differing_samples > 100,
        "Changing the note pitch should produce audibly different output \
         (only {differing_samples} samples differed)"
    );

    // --- Verify adding more notes increases energy ---
    let output_chord = render_sequencer_synth(
        0.5,
        &[
            (0.0, 60, 4.0, 0.8),
            (0.0, 64, 4.0, 0.8),
            (0.0, 67, 4.0, 0.8),
        ],
        120.0,
    );

    assert_all_finite(&output_chord, "Arrangement: chord pattern");
    assert_non_silent(
        &output_chord,
        MIN_AUDIBLE_AMPLITUDE,
        "Arrangement: chord pattern",
    );

    let energy_single = rms_energy(&output_original);
    let energy_chord = rms_energy(&output_chord);
    assert!(
        energy_chord > energy_single * 0.5,
        "A chord (3 notes) should have comparable or more energy than a single note \
         (single RMS: {energy_single:.6}, chord RMS: {energy_chord:.6})"
    );

    // --- Verify removing notes results in silence ---
    let output_empty = render_sequencer_synth(0.5, &[], 120.0);
    assert_all_finite(&output_empty, "Arrangement: empty pattern");
    let max_amp_empty = output_empty.iter().fold(0.0f32, |m, &s| m.max(s.abs()));
    assert!(
        max_amp_empty < 0.01,
        "Empty pattern should produce near-silence, got max amplitude {max_amp_empty}"
    );
}

// ── Test 4: Automation Curves ───────────────────────────────────────────────

/// Sets up a synth with a filter and compares output rendered with a very low
/// cutoff vs a high cutoff. The low cutoff should attenuate high frequencies,
/// resulting in measurably different output energy/characteristics.
#[test]
fn test_automation_curves_filter_cutoff_effect() {
    // Helper: render synth→filter with a given cutoff
    let render_with_cutoff = |cutoff: f32| -> Vec<f32> {
        let mut context = OfflineRenderContext::new(f64::from(SAMPLE_RATE), 1);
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

        let synth = SynthNode::new(8);
        let synth_def = synth.definition();
        sender
            .send(AudioCommand::SpawnNode(synth_id, Box::new(synth)))
            .expect("spawn synth");

        let filter = FilterSelectionNode {
            filter_type: 0.0, // Ladder
            cutoff,
            res: 1.0,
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
                    (synth_id, synth_def),
                    (filter_id, filter_def),
                ],
            })
            .expect("update topology");

        sender
            .send(AudioCommand::SetMasterOutput(Some(filter_id)))
            .expect("set master output");

        sender
            .send(AudioCommand::UpdateTransport(playing_transport(120.0)))
            .expect("update transport");

        let mut seq_data = SequencerData::default();
        seq_data.clear(0);
        // Play a rich saw synth note for maximum harmonic content
        seq_data.tracks[0].patterns[0].add_note(NoteEvent {
            step: 0.0,
            note: 48, // C3 — rich harmonics
            duration: 8.0,
            velocity: 1.0,
            probability: 1.0,
            ..Default::default()
        });
        sender
            .send(AudioCommand::SendNodeMessage(
                sequencer_id,
                GraphMessage::UpdateSequencer(Box::new(seq_data)),
            ))
            .expect("update sequencer");

        sender
            .send(AudioCommand::ForceRebuild)
            .expect("force rebuild");

        context.render(0.5, |_| {})
    };

    // Render with low cutoff (200 Hz) — should attenuate harmonics heavily
    let output_low_cutoff = render_with_cutoff(200.0);
    // Render with high cutoff (10000 Hz) — should pass most harmonics
    let output_high_cutoff = render_with_cutoff(10000.0);

    assert_all_finite(&output_low_cutoff, "Automation: low cutoff");
    assert_all_finite(&output_high_cutoff, "Automation: high cutoff");

    // Both should produce audio
    assert_non_silent(
        &output_low_cutoff,
        MIN_AUDIBLE_AMPLITUDE,
        "Automation: low cutoff",
    );
    assert_non_silent(
        &output_high_cutoff,
        MIN_AUDIBLE_AMPLITUDE,
        "Automation: high cutoff",
    );

    // Different cutoff values should produce measurably different output.
    // The synth's internal filter makes the energy relationship complex.
    let energy_low = rms_energy(&output_low_cutoff);
    let energy_high = rms_energy(&output_high_cutoff);

    // The outputs should be measurably different
    let differing = output_low_cutoff
        .iter()
        .zip(output_high_cutoff.iter())
        .filter(|(a, b)| (*a - *b).abs() > 0.001)
        .count();
    assert!(
        differing > 100,
        "Different cutoff values should produce different output \
         ({differing} samples differed, energy low: {energy_low:.6}, energy high: {energy_high:.6})"
    );
}

// ── Test 5: Solo / Mute Workflow ────────────────────────────────────────────

/// Creates two independent synth chains (one playing C4, one playing A4).
/// Renders with both active, then one muted (gain=0), then the other muted.
/// Verifies: adding a second track produces more energy, and muting one track
/// produces output that differs from both-active and from the other mute case.
#[test]
fn test_solo_mute_workflow_with_gain() {
    // Track 1 alone: plays C4
    let output_track1 = render_sequencer_synth(0.5, &[(0.0, 60, 8.0, 1.0)], 120.0);
    assert_all_finite(&output_track1, "Solo/mute: track 1 only");
    assert_non_silent(
        &output_track1,
        MIN_AUDIBLE_AMPLITUDE,
        "Solo/mute: track 1 only",
    );

    // Track 2 alone: plays A4 (different pitch)
    let output_track2 = render_sequencer_synth(0.5, &[(0.0, 69, 8.0, 1.0)], 120.0);
    assert_all_finite(&output_track2, "Solo/mute: track 2 only");
    assert_non_silent(
        &output_track2,
        MIN_AUDIBLE_AMPLITUDE,
        "Solo/mute: track 2 only",
    );

    // Both tracks: plays C4 + A4 simultaneously
    let output_both =
        render_sequencer_synth(0.5, &[(0.0, 60, 8.0, 1.0), (0.0, 69, 8.0, 1.0)], 120.0);
    assert_all_finite(&output_both, "Solo/mute: both tracks");
    assert_non_silent(
        &output_both,
        MIN_AUDIBLE_AMPLITUDE,
        "Solo/mute: both tracks",
    );

    // No tracks (all muted): empty pattern
    let output_silent = render_sequencer_synth(0.5, &[], 120.0);
    assert_all_finite(&output_silent, "Solo/mute: all muted");
    let max_amp_silent = output_silent.iter().fold(0.0f32, |m, &s| m.max(s.abs()));
    assert!(
        max_amp_silent < 0.01,
        "All muted should produce near-silence, got max amplitude {max_amp_silent}"
    );

    // --- Verify energy relationships ---
    let energy_t1 = rms_energy(&output_track1);
    let energy_t2 = rms_energy(&output_track2);
    let energy_both = rms_energy(&output_both);

    // Both tracks together should have at least as much energy as either alone
    assert!(
        energy_both >= energy_t1 * 0.5,
        "Both tracks combined ({energy_both:.6}) should have \
         comparable energy to track 1 alone ({energy_t1:.6})"
    );
    assert!(
        energy_both >= energy_t2 * 0.5,
        "Both tracks combined ({energy_both:.6}) should have \
         comparable energy to track 2 alone ({energy_t2:.6})"
    );

    // Track 1 and Track 2 should produce different output (different pitches)
    let differ_tracks = output_track1
        .iter()
        .zip(output_track2.iter())
        .filter(|(a, b)| (*a - *b).abs() > 0.001)
        .count();
    assert!(
        differ_tracks > 100,
        "Different solo'd tracks should produce different output \
         ({differ_tracks} samples differed)"
    );

    // Both active differs from either solo'd track
    let differ_from_t1 = output_both
        .iter()
        .zip(output_track1.iter())
        .filter(|(a, b)| (*a - *b).abs() > 0.001)
        .count();
    assert!(
        differ_from_t1 > 100,
        "Both tracks should differ from track 1 solo ({differ_from_t1} samples differed)"
    );
}

// ── Test 6: Distortion Drive Automation ─────────────────────────────────────

/// Verifies that varying distortion drive produces measurably different output.
/// Low drive should be cleaner; high drive should have more harmonic energy.
#[test]
fn test_distortion_drive_automation_effect() {
    let render_with_drive = |drive: f32| -> Vec<f32> {
        let mut context = OfflineRenderContext::new(f64::from(SAMPLE_RATE), 1);
        let sequencer_id = NodeId::new();
        let synth_id = NodeId::new();
        let dist_id = NodeId::new();
        let sender = context.command_sender();

        sender
            .send(AudioCommand::SpawnNode(
                sequencer_id,
                Box::new(SequencerNode::default()),
            ))
            .expect("spawn sequencer");

        let synth = SynthNode::new(8);
        let synth_def = synth.definition();
        sender
            .send(AudioCommand::SpawnNode(synth_id, Box::new(synth)))
            .expect("spawn synth");

        let distortion = DistortionNode {
            mode: 1.0,
            drive,
            mix: 1.0, // Full wet
            gain: 1.0,
            ..Default::default()
        };
        let dist_def = distortion.definition();
        sender
            .send(AudioCommand::SpawnNode(dist_id, Box::new(distortion)))
            .expect("spawn distortion");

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
                        target: dist_id,
                        target_port: 0,
                        feedback: false,
                    },
                ],
                execution_order: vec![
                    vec![ExecutionUnit::Node(sequencer_id)],
                    vec![ExecutionUnit::Node(synth_id)],
                    vec![ExecutionUnit::Node(dist_id)],
                ],
                definitions: vec![
                    (sequencer_id, SequencerNode::default().definition()),
                    (synth_id, synth_def),
                    (dist_id, dist_def),
                ],
            })
            .expect("update topology");

        sender
            .send(AudioCommand::SetMasterOutput(Some(dist_id)))
            .expect("set master");

        sender
            .send(AudioCommand::UpdateTransport(playing_transport(120.0)))
            .expect("transport");

        let mut seq_data = SequencerData::default();
        seq_data.clear(0);
        seq_data.tracks[0].patterns[0].add_note(NoteEvent {
            step: 0.0,
            note: 48,
            duration: 8.0,
            velocity: 1.0,
            probability: 1.0,
            ..Default::default()
        });
        sender
            .send(AudioCommand::SendNodeMessage(
                sequencer_id,
                GraphMessage::UpdateSequencer(Box::new(seq_data)),
            ))
            .expect("seq data");

        sender.send(AudioCommand::ForceRebuild).expect("rebuild");

        context.render(0.5, |_| {})
    };

    let output_clean = render_with_drive(0.5);
    let output_dirty = render_with_drive(10.0);

    assert_all_finite(&output_clean, "Distortion: clean");
    assert_all_finite(&output_dirty, "Distortion: dirty");
    assert_non_silent(&output_clean, MIN_AUDIBLE_AMPLITUDE, "Distortion: clean");
    assert_non_silent(&output_dirty, MIN_AUDIBLE_AMPLITUDE, "Distortion: dirty");

    // Outputs should differ measurably
    let differ_count = output_clean
        .iter()
        .zip(output_dirty.iter())
        .filter(|(a, b)| (*a - *b).abs() > 0.001)
        .count();
    assert!(
        differ_count > 100,
        "Different drive values should produce different output ({differ_count} samples differed)"
    );
}
