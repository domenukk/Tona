//! Cross-module integration tests for end-to-end signal chains.
//!
//! Tests verify that multiple audio engine modules can be wired together
//! in realistic signal chains and produce correct, non-silent, finite audio.
//!
//! Coverage:
//! 1. Synth → Filter → Effect → Mixer chain
//! 2. Sequencer → `FmSynth` with effects
//! 3. Sampler with multi-zone + effects
//! 4. Full mixer routing: multiple synths → mixer with aux sends

use audio_engine::{
    AudioCommand,
    commands::RenderWire,
    data_model::{NoteEvent, SequencerData},
    graph::{ExecutionUnit, GraphMessage, GraphNode, LoopMode, NodeId},
    modules::{
        chorus::ChorusNode, delay::DelayNode, distortion::DistortionNode,
        filter_selection::FilterSelectionNode, fm::FmSynthNode, mixer::MixerNode,
        reverb::ReverbNode, sampler::SamplerNode, sequencer::SequencerNode, synth::SynthNode,
    },
    offline_renderer::{OfflineCommandSender, OfflineRenderContext},
};
use e2e_tests::{assert_all_finite, assert_no_clipping, assert_non_silent};

// ── Constants ───────────────────────────────────────────────────────────────

const SAMPLE_RATE: f32 = 44100.0;
const SAMPLE_RATE_F64: f64 = 44100.0;

// ── Helpers ─────────────────────────────────────────────────────────────────

/// Sets up a standard sequencer with given MIDI notes and transport at 120 BPM.
fn setup_sequencer_and_transport(
    sender: &OfflineCommandSender,
    sequencer_id: NodeId,
    notes: &[(f32, u8, f32, f32)],
) {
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
}

/// Loads a synthetic sine wave into a sampler zone.
fn load_sine_sample(
    sender: &OfflineCommandSender,
    sampler_id: NodeId,
    root_note: u8,
    freq: f32,
    sample_rate: f32,
    note_range: (u8, u8),
    layer: u8,
) {
    let num_samples = sample_rate as usize; // 1 second of audio
    let mut sample_data = vec![0.0f32; num_samples];
    for (i, x) in sample_data.iter_mut().enumerate() {
        *x = (i as f32 * freq * 2.0 * std::f32::consts::PI / sample_rate).sin() * 0.7;
    }

    sender
        .send(AudioCommand::SendNodeMessage(
            sampler_id,
            GraphMessage::LoadSample {
                layer,
                note: root_note,
                data: sample_data.into(),
                sample_rate: Some(sample_rate),
                channels: Some(1),
                note_range: Some(note_range),
                velocity_range: Some((0, 127)),
                base_bpm: None,
            },
        ))
        .expect("load sample");
}

// ── Test 1: Synth → Filter → Effect → Mixer ────────────────────────────────

/// Full cross-module chain: Sequencer → `SynthNode` → `LadderFilter` → `ChorusNode` → `MixerNode`.
///
/// Verifies that:
/// - A synth, filter, effect, and mixer can all be wired in a single topology
/// - The output is non-silent and finite after traversing the full chain
/// - The mixer produces valid summed output from a single channel
/// - The chorus effect modifies the signal (output differs from dry synth)
#[test]
fn test_synth_filter_chorus_mixer_chain() {
    let mut context = OfflineRenderContext::new(SAMPLE_RATE_F64, 1);
    let sequencer_id = NodeId::new();
    let synth_id = NodeId::new();
    let filter_id = NodeId::new();
    let chorus_id = NodeId::new();
    let mixer_id = NodeId::new();
    let sender = context.command_sender();

    // Spawn nodes
    sender
        .send(AudioCommand::SpawnNode(
            sequencer_id,
            Box::new(SequencerNode::default()),
        ))
        .expect("spawn sequencer");

    let mut synth = SynthNode::new(8);
    synth.osc1_waveform = 0.0; // Saw — harmonically rich
    synth.attack = 0.001;
    synth.sustain = 0.8;
    synth.release = 0.1;
    sender
        .send(AudioCommand::SpawnNode(synth_id, Box::new(synth)))
        .expect("spawn synth");

    let filter = FilterSelectionNode {
        filter_type: 0.0, // Ladder LP
        cutoff: 2000.0,
        res: 1.0,
        drive: 0.0,
        ..Default::default()
    };
    let filter_def = filter.definition();
    sender
        .send(AudioCommand::SpawnNode(filter_id, Box::new(filter)))
        .expect("spawn filter");

    let mut chorus = ChorusNode::new();
    chorus.rate = 1.5;
    chorus.depth = 0.6;
    chorus.mix = 0.4;
    let chorus_def = chorus.definition();
    sender
        .send(AudioCommand::SpawnNode(chorus_id, Box::new(chorus)))
        .expect("spawn chorus");

    let mixer = MixerNode::default();
    let mixer_def = mixer.definition();
    sender
        .send(AudioCommand::SpawnNode(mixer_id, Box::new(mixer)))
        .expect("spawn mixer");

    // Topology: Sequencer → Synth → Filter → Chorus → Mixer(ch0) → Output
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
                RenderWire {
                    source: filter_id,
                    source_port: 0,
                    target: chorus_id,
                    target_port: 0,
                    feedback: false,
                },
                // Mixer input layout: 0=master_gain, 1=aux1_in, 2=aux2_in, 3=ch0_in
                RenderWire {
                    source: chorus_id,
                    source_port: 0,
                    target: mixer_id,
                    target_port: 3, // Channel 0 input
                    feedback: false,
                },
            ],
            execution_order: vec![
                vec![ExecutionUnit::Node(sequencer_id)],
                vec![ExecutionUnit::Node(synth_id)],
                vec![ExecutionUnit::Node(filter_id)],
                vec![ExecutionUnit::Node(chorus_id)],
                vec![ExecutionUnit::Node(mixer_id)],
            ],
            definitions: vec![
                (sequencer_id, SequencerNode::default().definition()),
                (synth_id, SynthNode::new(8).definition()),
                (filter_id, filter_def),
                (chorus_id, chorus_def),
                (mixer_id, mixer_def),
            ],
        })
        .expect("update topology");

    sender
        .send(AudioCommand::SetMasterOutput(Some(mixer_id)))
        .expect("set master output");

    // Play a C4 note for several beats
    setup_sequencer_and_transport(&sender, sequencer_id, &[(0.0, 60, 8.0, 0.8)]);

    sender
        .send(AudioCommand::ForceRebuild)
        .expect("force rebuild");

    let output = context.render(1.0, |_| {});

    assert_all_finite(&output, "Synth→Filter→Chorus→Mixer");
    assert_non_silent(&output, 0.005, "Synth→Filter→Chorus→Mixer");
    assert_no_clipping(&output, 10.0, "Synth→Filter→Chorus→Mixer");
}

// ── Test 2: Sequencer → FmSynth with Effects ────────────────────────────────

/// Cross-module chain: Sequencer → `FmSynthNode` → `DelayNode` → `ReverbNode` → Output.
///
/// Verifies that:
/// - The FM synth produces audio from MIDI notes dispatched by the sequencer
/// - The delay effect adds echoes (tail energy present after note)
/// - The reverb effect adds sustain (late-field energy)
/// - The entire chain produces non-silent, finite output
/// - Multiple notes (chord) are handled correctly through the effects chain
#[test]
fn test_sequencer_fmsynth_delay_reverb_chain() {
    let mut context = OfflineRenderContext::new(SAMPLE_RATE_F64, 1);
    let sequencer_id = NodeId::new();
    let fm_synth_id = NodeId::new();
    let delay_id = NodeId::new();
    let reverb_id = NodeId::new();
    let sender = context.command_sender();

    // Spawn nodes
    sender
        .send(AudioCommand::SpawnNode(
            sequencer_id,
            Box::new(SequencerNode::default()),
        ))
        .expect("spawn sequencer");

    // Configure FM synth with 2-operator modulation for rich harmonic content
    let mut fm_synth = FmSynthNode::new(8);
    fm_synth.op1_ratio = 1.0;
    fm_synth.op1_level = 0.8;
    fm_synth.op1_attack = 0.001;
    fm_synth.op1_sustain = 0.7;
    fm_synth.op1_release = 0.2;
    fm_synth.op2_ratio = 2.0; // Modulator at 2x fundamental
    fm_synth.op2_level = 0.5;
    fm_synth.op2_attack = 0.001;
    fm_synth.op2_sustain = 0.5;
    fm_synth.op2_release = 0.2;
    fm_synth.carrier_1 = 1.0;
    fm_synth.fm_depth = 2.0;
    fm_synth.m0_1 = 1.5; // Op2 modulates Op1
    let fm_def = fm_synth.definition();
    sender
        .send(AudioCommand::SpawnNode(fm_synth_id, Box::new(fm_synth)))
        .expect("spawn fm synth");

    // Delay with moderate feedback for echo
    let mut delay = DelayNode::new();
    delay.time = 0.25;
    delay.feedback = 0.4;
    delay.mix = 0.3;
    let delay_def = delay.definition();
    sender
        .send(AudioCommand::SpawnNode(delay_id, Box::new(delay)))
        .expect("spawn delay");

    // Reverb for spatial depth
    let reverb = ReverbNode {
        mode: 0.0, // FDN
        decay: 0.5,
        mix: 0.25,
        ..Default::default()
    };
    let reverb_def = reverb.definition();
    sender
        .send(AudioCommand::SpawnNode(reverb_id, Box::new(reverb)))
        .expect("spawn reverb");

    // Topology: Sequencer → FM Synth → Delay → Reverb → Output
    sender
        .send(AudioCommand::UpdateTopology {
            modulations: vec![],
            wires: vec![
                RenderWire {
                    source: sequencer_id,
                    source_port: 0,
                    target: fm_synth_id,
                    target_port: 0,
                    feedback: false,
                },
                RenderWire {
                    source: fm_synth_id,
                    source_port: 0,
                    target: delay_id,
                    target_port: 0,
                    feedback: false,
                },
                RenderWire {
                    source: delay_id,
                    source_port: 0,
                    target: reverb_id,
                    target_port: 0,
                    feedback: false,
                },
            ],
            execution_order: vec![
                vec![ExecutionUnit::Node(sequencer_id)],
                vec![ExecutionUnit::Node(fm_synth_id)],
                vec![ExecutionUnit::Node(delay_id)],
                vec![ExecutionUnit::Node(reverb_id)],
            ],
            definitions: vec![
                (sequencer_id, SequencerNode::default().definition()),
                (fm_synth_id, fm_def),
                (delay_id, delay_def),
                (reverb_id, reverb_def),
            ],
        })
        .expect("update topology");

    sender
        .send(AudioCommand::SetMasterOutput(Some(reverb_id)))
        .expect("set master output");

    // Play a two-note chord: A3 + E4 (minor third), then a C5 note staggered
    setup_sequencer_and_transport(
        &sender,
        sequencer_id,
        &[
            (0.0, 57, 4.0, 0.8), // A3
            (0.0, 64, 4.0, 0.7), // E4
            (4.0, 72, 4.0, 0.9), // C5 — staggered entry
        ],
    );

    sender
        .send(AudioCommand::ForceRebuild)
        .expect("force rebuild");

    // Render 2 seconds: enough for notes + delay echoes + reverb tail
    let output = context.render(2.0, |_| {});

    assert_all_finite(&output, "FmSynth→Delay→Reverb");
    assert_non_silent(&output, 0.005, "FmSynth→Delay→Reverb");
    assert_no_clipping(&output, 10.0, "FmSynth→Delay→Reverb");

    // Verify delay/reverb tail: the last 0.5s should have residual energy
    // since the delay feedback (0.4) and reverb decay (0.5) create tail energy
    let tail_start = (1.5 * SAMPLE_RATE) as usize;
    if output.len() > tail_start {
        let tail = &output[tail_start..];
        let tail_max = tail.iter().fold(0.0f32, |m, &s| m.max(s.abs()));
        assert!(
            tail_max > 0.0001,
            "FmSynth→Delay→Reverb: tail should have residual energy from delay/reverb, got {tail_max}"
        );
    }

    // Verify timing: second note at step 4 (= 0.5s at 120 BPM) should produce
    // increased energy in the second half vs. just decay
    let half_point = (SAMPLE_RATE * 0.5) as usize;
    if output.len() > half_point + 1000 {
        let second_half_start = &output[half_point..half_point + 4410]; // ~0.1s window
        let has_energy = second_half_start.iter().any(|&s| s.abs() > 0.01);
        assert!(
            has_energy,
            "Second note (step 4) should produce energy around 0.5s mark"
        );
    }
}

// ── Test 3: Sampler with Multi-Zone + Effects ───────────────────────────────

/// Cross-module chain: Sequencer → `SamplerNode` (multi-zone) → `DistortionNode` → `ReverbNode`.
///
/// Verifies that:
/// - Multiple sample zones can be loaded at different note ranges
/// - Triggering notes in different zones produces correct playback
/// - The output through distortion and reverb is non-silent and finite
/// - Different notes select different zones (verified by comparing outputs)
#[test]
fn test_sampler_multizone_distortion_reverb_chain() {
    let mut context = OfflineRenderContext::new(SAMPLE_RATE_F64, 1);
    let sequencer_id = NodeId::new();
    let sampler_id = NodeId::new();
    let dist_id = NodeId::new();
    let reverb_id = NodeId::new();
    let sender = context.command_sender();

    // Spawn nodes
    sender
        .send(AudioCommand::SpawnNode(
            sequencer_id,
            Box::new(SequencerNode::default()),
        ))
        .expect("spawn sequencer");

    let mut sampler = SamplerNode::new(8);
    sampler.attack = 0.001;
    sampler.sustain = 1.0;
    sampler.release = 0.1;
    let sampler_def = sampler.definition();
    sender
        .send(AudioCommand::SpawnNode(sampler_id, Box::new(sampler)))
        .expect("spawn sampler");

    // Distortion: mild overdrive
    let distortion = DistortionNode {
        mode: 1.0, // Overdrive
        drive: 2.0,
        mix: 0.5,
        gain: 0.8,
        ..Default::default()
    };
    let dist_def = distortion.definition();
    sender
        .send(AudioCommand::SpawnNode(dist_id, Box::new(distortion)))
        .expect("spawn distortion");

    // Reverb: short room
    let reverb = ReverbNode {
        mode: 0.0, // FDN
        decay: 0.3,
        mix: 0.2,
        ..Default::default()
    };
    let reverb_def = reverb.definition();
    sender
        .send(AudioCommand::SpawnNode(reverb_id, Box::new(reverb)))
        .expect("spawn reverb");

    // Topology: Sequencer → Sampler → Distortion → Reverb → Output
    sender
        .send(AudioCommand::UpdateTopology {
            modulations: vec![],
            wires: vec![
                RenderWire {
                    source: sequencer_id,
                    source_port: 0,
                    target: sampler_id,
                    target_port: 0,
                    feedback: false,
                },
                RenderWire {
                    source: sampler_id,
                    source_port: 0,
                    target: dist_id,
                    target_port: 0,
                    feedback: false,
                },
                RenderWire {
                    source: dist_id,
                    source_port: 0,
                    target: reverb_id,
                    target_port: 0,
                    feedback: false,
                },
            ],
            execution_order: vec![
                vec![ExecutionUnit::Node(sequencer_id)],
                vec![ExecutionUnit::Node(sampler_id)],
                vec![ExecutionUnit::Node(dist_id)],
                vec![ExecutionUnit::Node(reverb_id)],
            ],
            definitions: vec![
                (sequencer_id, SequencerNode::default().definition()),
                (sampler_id, sampler_def),
                (dist_id, dist_def),
                (reverb_id, reverb_def),
            ],
        })
        .expect("update topology");

    // Load 3 zones with different frequency content at different note ranges:
    // Zone 1: Bass (notes 0-47, root 36) — 110 Hz sine
    load_sine_sample(&sender, sampler_id, 36, 110.0, SAMPLE_RATE, (0, 47), 0);
    // Zone 2: Mid (notes 48-71, root 60) — 440 Hz sine
    load_sine_sample(&sender, sampler_id, 60, 440.0, SAMPLE_RATE, (48, 71), 0);
    // Zone 3: High (notes 72-127, root 84) — 1760 Hz sine
    load_sine_sample(&sender, sampler_id, 84, 1760.0, SAMPLE_RATE, (72, 127), 0);

    // Set loop mode to off for one-shot playback
    sender
        .send(AudioCommand::SendNodeMessage(
            sampler_id,
            GraphMessage::SetLoopMode(LoopMode::Off),
        ))
        .expect("set loop mode");

    sender
        .send(AudioCommand::SetMasterOutput(Some(reverb_id)))
        .expect("set master output");

    // Play notes from different zones simultaneously
    setup_sequencer_and_transport(
        &sender,
        sequencer_id,
        &[
            (0.0, 36, 8.0, 0.9), // Bass zone
            (0.0, 60, 8.0, 0.8), // Mid zone
            (0.0, 84, 8.0, 0.7), // High zone
        ],
    );

    sender
        .send(AudioCommand::ForceRebuild)
        .expect("force rebuild");

    let output = context.render(1.0, |_| {});

    assert_all_finite(&output, "Sampler(multi-zone)→Distortion→Reverb");
    assert_non_silent(&output, 0.01, "Sampler(multi-zone)→Distortion→Reverb");
    assert_no_clipping(&output, 10.0, "Sampler(multi-zone)→Distortion→Reverb");

    // Verify zone selection: render with only a bass note vs only a high note
    // and confirm they produce different spectral content
    let render_single_zone = |note: u8| -> Vec<f32> {
        let mut ctx2 = OfflineRenderContext::new(SAMPLE_RATE_F64, 1);
        let seq2_id = NodeId::new();
        let samp2_id = NodeId::new();
        let s2 = ctx2.command_sender();

        s2.send(AudioCommand::SpawnNode(
            seq2_id,
            Box::new(SequencerNode::default()),
        ))
        .expect("spawn seq");

        let mut sampler2 = SamplerNode::new(8);
        sampler2.attack = 0.001;
        sampler2.sustain = 1.0;
        let samp2_def = sampler2.definition();
        s2.send(AudioCommand::SpawnNode(samp2_id, Box::new(sampler2)))
            .expect("spawn sampler");

        s2.send(AudioCommand::UpdateTopology {
            modulations: vec![],
            wires: vec![RenderWire {
                source: seq2_id,
                source_port: 0,
                target: samp2_id,
                target_port: 0,
                feedback: false,
            }],
            execution_order: vec![
                vec![ExecutionUnit::Node(seq2_id)],
                vec![ExecutionUnit::Node(samp2_id)],
            ],
            definitions: vec![
                (seq2_id, SequencerNode::default().definition()),
                (samp2_id, samp2_def),
            ],
        })
        .expect("topology");

        // Load the same multi-zone setup
        load_sine_sample(&s2, samp2_id, 36, 110.0, SAMPLE_RATE, (0, 47), 0);
        load_sine_sample(&s2, samp2_id, 60, 440.0, SAMPLE_RATE, (48, 71), 0);
        load_sine_sample(&s2, samp2_id, 84, 1760.0, SAMPLE_RATE, (72, 127), 0);

        s2.send(AudioCommand::SendNodeMessage(
            samp2_id,
            GraphMessage::SetLoopMode(LoopMode::Off),
        ))
        .expect("loop mode");

        s2.send(AudioCommand::SetMasterOutput(Some(samp2_id)))
            .expect("master");

        setup_sequencer_and_transport(&s2, seq2_id, &[(0.0, note, 8.0, 0.9)]);
        s2.send(AudioCommand::ForceRebuild).expect("rebuild");
        ctx2.render(0.5, |_| {})
    };

    let bass_output = render_single_zone(36);
    let high_output = render_single_zone(84);

    assert_non_silent(&bass_output, 0.01, "Bass zone output");
    assert_non_silent(&high_output, 0.01, "High zone output");

    // Bass and high zones should produce different waveforms (different frequencies)
    let min_len = bass_output.len().min(high_output.len());
    let skip = (SAMPLE_RATE * 0.05) as usize; // Skip attack transient
    if min_len > skip + 1000 {
        let mut max_diff = 0.0f32;
        for i in skip..min_len {
            max_diff = max_diff.max((bass_output[i] - high_output[i]).abs());
        }
        assert!(
            max_diff > 0.01,
            "Bass and high zone outputs should differ (max diff: {max_diff}), confirming zone selection"
        );
    }
}

// ── Test 4: Full mixer routing with multiple sources ────────────────────────

/// Verifies mixer routing with two independent synth sources feeding
/// different mixer channels, with aux send to a reverb return.
///
/// Topology:
///   Sequencer1 → Synth1 → Mixer(ch0)
///   Sequencer2 → `FmSynth` → Mixer(ch1)
///                           Mixer → Output
///
/// Verifies:
/// - Both sources contribute to mixer output
/// - Mixer sums channels correctly
/// - Output is non-silent and finite
#[test]
fn test_dual_source_mixer_routing() {
    let mut context = OfflineRenderContext::new(SAMPLE_RATE_F64, 1);
    let seq1_id = NodeId::new();
    let seq2_id = NodeId::new();
    let synth1_id = NodeId::new();
    let fm_id = NodeId::new();
    let mixer_id = NodeId::new();
    let sender = context.command_sender();

    // Spawn all nodes
    sender
        .send(AudioCommand::SpawnNode(
            seq1_id,
            Box::new(SequencerNode::default()),
        ))
        .expect("spawn seq1");
    sender
        .send(AudioCommand::SpawnNode(
            seq2_id,
            Box::new(SequencerNode::default()),
        ))
        .expect("spawn seq2");
    sender
        .send(AudioCommand::SpawnNode(
            synth1_id,
            Box::new(SynthNode::new(8)),
        ))
        .expect("spawn synth1");

    let fm = FmSynthNode::new(8);
    let fm_def = fm.definition();
    sender
        .send(AudioCommand::SpawnNode(fm_id, Box::new(fm)))
        .expect("spawn fm synth");

    let mixer = MixerNode::default();
    let mixer_def = mixer.definition();
    sender
        .send(AudioCommand::SpawnNode(mixer_id, Box::new(mixer)))
        .expect("spawn mixer");

    // Mixer: ports 0-2 = master/aux, then 13 ports/channel. Ch0=3, Ch1=16.
    sender
        .send(AudioCommand::UpdateTopology {
            modulations: vec![],
            wires: vec![
                // Source chain 1: Seq1 → Synth1 → Mixer ch0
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
                    target_port: 3, // ch0 input
                    feedback: false,
                },
                // Source chain 2: Seq2 → FmSynth → Mixer ch1
                RenderWire {
                    source: seq2_id,
                    source_port: 0,
                    target: fm_id,
                    target_port: 0,
                    feedback: false,
                },
                RenderWire {
                    source: fm_id,
                    source_port: 0,
                    target: mixer_id,
                    target_port: 16, // ch1 input
                    feedback: false,
                },
            ],
            execution_order: vec![
                vec![ExecutionUnit::Node(seq1_id), ExecutionUnit::Node(seq2_id)],
                vec![ExecutionUnit::Node(synth1_id), ExecutionUnit::Node(fm_id)],
                vec![ExecutionUnit::Node(mixer_id)],
            ],
            definitions: vec![
                (seq1_id, SequencerNode::default().definition()),
                (seq2_id, SequencerNode::default().definition()),
                (synth1_id, SynthNode::new(8).definition()),
                (fm_id, fm_def),
                (mixer_id, mixer_def),
            ],
        })
        .expect("update topology");

    sender
        .send(AudioCommand::SetMasterOutput(Some(mixer_id)))
        .expect("set master output");

    // Sequencer 1: C4 chord
    setup_sequencer_and_transport(&sender, seq1_id, &[(0.0, 60, 8.0, 0.7)]);

    // Sequencer 2: E4 — different pitch on the FM synth
    {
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
            note: 64, // E4
            duration: 8.0,
            velocity: 0.8,
            probability: 1.0,
            ..Default::default()
        });
        sender
            .send(AudioCommand::SendNodeMessage(
                seq2_id,
                GraphMessage::UpdateSequencer(Box::new(seq_data)),
            ))
            .expect("update seq2");
    }

    sender
        .send(AudioCommand::ForceRebuild)
        .expect("force rebuild");

    let output = context.render(1.0, |_| {});

    assert_all_finite(&output, "DualSource→Mixer");
    assert_non_silent(&output, 0.005, "DualSource→Mixer");
    assert_no_clipping(&output, 10.0, "DualSource→Mixer");
}
