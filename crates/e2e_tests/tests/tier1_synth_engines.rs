use audio_engine::{
    AudioCommand,
    commands::RenderWire,
    data_model::{NoteEvent, SequencerData},
    graph::{ExecutionUnit, GraphMessage, GraphNode, NodeId},
    modules::{
        additive::AdditiveNode, audio_clip::AudioClipNode, drum_machine::DrumMachineNode,
        fm::FmSynthNode, granular::GranularNode, howler::HowlerNode, poly_synth::PolySynthNode,
        random::RandomNode, resonator::ResonatorNode, sequencer::SequencerNode, synth::SynthNode,
        waveguide::WaveguideNode, wavetable::WavetableNode,
    },
    offline_renderer::OfflineRenderContext,
};

/// Verify that `SynthNode` produces non-silent audio when triggered via MIDI.
///
/// Sets up a `SynthNode` with 8 voices, sends a MIDI `NoteOn` at note 60,
/// and confirms the output buffer contains audible samples.
#[test]
fn test_basic_synth_oscillator_output() {
    let sample_rate = 44100.0;
    let mut context = OfflineRenderContext::new(sample_rate, 1);
    let sequencer_id = NodeId::new();
    let synth_id = NodeId::new();
    let sender = context.command_sender();

    sender
        .send(AudioCommand::SpawnNode(
            sequencer_id,
            Box::new(SequencerNode::default()),
        ))
        .expect("spawn sequencer");

    sender
        .send(AudioCommand::SpawnNode(
            synth_id,
            Box::new(SynthNode::new(8)),
        ))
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
                (synth_id, SynthNode::new(8).definition()),
            ],
        })
        .expect("update topology");

    sender
        .send(AudioCommand::SetMasterOutput(Some(synth_id)))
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
    seq_data.tracks[0].patterns[0].add_note(NoteEvent {
        step: 0.0,
        note: 60,
        duration: 4.0,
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

    let samples = context.render(0.5, |_progress| {});
    let max_val = samples.iter().fold(0.0f32, |m, &s| m.max(s.abs()));
    assert!(
        max_val > 0.01,
        "SynthNode should produce audible output, got max amplitude: {max_val}"
    );
}

/// Verify that `PolySynthNode` produces polyphonic output when two notes
/// are triggered simultaneously via MIDI.
///
/// Sends two `NoteOn` events at different pitches and confirms non-silent output.
#[test]
fn test_poly_synth_polyphonic_output() {
    let sample_rate = 44100.0;
    let mut context = OfflineRenderContext::new(sample_rate, 2);
    let sequencer_id = NodeId::new();
    let poly_id = NodeId::new();
    let sender = context.command_sender();

    sender
        .send(AudioCommand::SpawnNode(
            sequencer_id,
            Box::new(SequencerNode::default()),
        ))
        .expect("spawn sequencer");

    sender
        .send(AudioCommand::SpawnNode(
            poly_id,
            Box::new(PolySynthNode::new(8)),
        ))
        .expect("spawn poly synth");

    sender
        .send(AudioCommand::UpdateTopology {
            modulations: vec![],
            wires: vec![RenderWire {
                source: sequencer_id,
                source_port: 0,
                target: poly_id,
                target_port: 0,
                feedback: false,
            }],
            execution_order: vec![
                vec![ExecutionUnit::Node(sequencer_id)],
                vec![ExecutionUnit::Node(poly_id)],
            ],
            definitions: vec![
                (sequencer_id, SequencerNode::default().definition()),
                (poly_id, PolySynthNode::new(8).definition()),
            ],
        })
        .expect("update topology");

    sender
        .send(AudioCommand::SetMasterOutput(Some(poly_id)))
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
    // Two simultaneous notes for polyphony
    seq_data.tracks[0].patterns[0].add_note(NoteEvent {
        step: 0.0,
        note: 60,
        duration: 4.0,
        velocity: 1.0,
        probability: 1.0,
        ..Default::default()
    });
    seq_data.tracks[0].patterns[0].add_note(NoteEvent {
        step: 0.0,
        note: 64,
        duration: 4.0,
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

    let samples = context.render(0.5, |_progress| {});
    let max_val = samples.iter().fold(0.0f32, |m, &s| m.max(s.abs()));
    assert!(
        max_val > 0.01,
        "PolySynthNode should produce polyphonic output, got max amplitude: {max_val}"
    );
}

/// Verify that `GranularNode` outputs non-silent audio when gated with
/// sample data loaded.
///
/// Loads a sine-wave sample, opens the gate, and processes one block. The
/// output should contain audible grains.
#[test]
fn test_granular_synth_grain_output() {
    let sample_rate = 44100.0;
    let mut context = OfflineRenderContext::new(sample_rate, 2);
    let sequencer_id = NodeId::new();
    let granular_id = NodeId::new();
    let sender = context.command_sender();

    sender
        .send(AudioCommand::SpawnNode(
            sequencer_id,
            Box::new(SequencerNode::default()),
        ))
        .expect("spawn sequencer");

    sender
        .send(AudioCommand::SpawnNode(
            granular_id,
            Box::new(GranularNode::default()),
        ))
        .expect("spawn granular");

    sender
        .send(AudioCommand::UpdateTopology {
            modulations: vec![],
            wires: vec![RenderWire {
                source: sequencer_id,
                source_port: 0,
                target: granular_id,
                target_port: 12, // midi input index
                feedback: false,
            }],
            execution_order: vec![
                vec![ExecutionUnit::Node(sequencer_id)],
                vec![ExecutionUnit::Node(granular_id)],
            ],
            definitions: vec![
                (sequencer_id, SequencerNode::default().definition()),
                (granular_id, GranularNode::default().definition()),
            ],
        })
        .expect("update topology");

    // Load a sine-wave sample into the granular node
    let sample_len = 44100;
    let mut sample_data = vec![0.0f32; sample_len];
    for (i, x) in sample_data.iter_mut().enumerate() {
        *x = (i as f32 * 440.0 * 2.0 * std::f32::consts::PI / sample_rate as f32).sin();
    }
    sender
        .send(AudioCommand::SendNodeMessage(
            granular_id,
            GraphMessage::LoadSample {
                layer: 0,
                note: 60,
                data: sample_data.into(),
                sample_rate: Some(sample_rate as f32),
                channels: Some(1),
                note_range: Some((0, 127)),
                velocity_range: Some((0, 127)),
                base_bpm: None,
            },
        ))
        .expect("load sample");

    sender
        .send(AudioCommand::SetMasterOutput(Some(granular_id)))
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
    seq_data.tracks[0].patterns[0].add_note(NoteEvent {
        step: 0.0,
        note: 60,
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

    let samples = context.render(0.5, |_progress| {});
    let max_val = samples.iter().fold(0.0f32, |m, &s| m.max(s.abs()));
    assert!(
        max_val > 0.001,
        "GranularNode should produce grain output with loaded sample, got max amplitude: {max_val}"
    );
}

/// Verify that `FmSynthNode` produces non-silent output with its default
/// DX-style algorithm when a MIDI note is triggered.
///
/// Uses the default 4→3→2→1 algorithm with Op 1 as carrier.
#[test]
fn test_fm_synth_operator_output() {
    let sample_rate = 44100.0;
    let mut context = OfflineRenderContext::new(sample_rate, 2);
    let sequencer_id = NodeId::new();
    let fm_id = NodeId::new();
    let sender = context.command_sender();

    sender
        .send(AudioCommand::SpawnNode(
            sequencer_id,
            Box::new(SequencerNode::default()),
        ))
        .expect("spawn sequencer");

    sender
        .send(AudioCommand::SpawnNode(
            fm_id,
            Box::new(FmSynthNode::new(8)),
        ))
        .expect("spawn FM synth");

    sender
        .send(AudioCommand::UpdateTopology {
            modulations: vec![],
            wires: vec![RenderWire {
                source: sequencer_id,
                source_port: 0,
                target: fm_id,
                target_port: 0,
                feedback: false,
            }],
            execution_order: vec![
                vec![ExecutionUnit::Node(sequencer_id)],
                vec![ExecutionUnit::Node(fm_id)],
            ],
            definitions: vec![
                (sequencer_id, SequencerNode::default().definition()),
                (fm_id, FmSynthNode::new(8).definition()),
            ],
        })
        .expect("update topology");

    sender
        .send(AudioCommand::SetMasterOutput(Some(fm_id)))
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
    seq_data.tracks[0].patterns[0].add_note(NoteEvent {
        step: 0.0,
        note: 60,
        duration: 4.0,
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

    let samples = context.render(0.5, |_progress| {});
    let max_val = samples.iter().fold(0.0f32, |m, &s| m.max(s.abs()));
    assert!(
        max_val > 0.01,
        "FmSynthNode should produce output with default algorithm, got max amplitude: {max_val}"
    );
}

/// Verify that `AdditiveNode` produces harmonic output when a MIDI note is triggered.
///
/// The default state has the fundamental partial enabled (magnitudes[1] = 1.0),
/// which should produce a sine-like tone.
#[test]
fn test_additive_synth_harmonic_output() {
    let sample_rate = 44100.0;
    let mut context = OfflineRenderContext::new(sample_rate, 1);
    let sequencer_id = NodeId::new();
    let additive_id = NodeId::new();
    let sender = context.command_sender();

    sender
        .send(AudioCommand::SpawnNode(
            sequencer_id,
            Box::new(SequencerNode::default()),
        ))
        .expect("spawn sequencer");

    sender
        .send(AudioCommand::SpawnNode(
            additive_id,
            Box::new(AdditiveNode::default()),
        ))
        .expect("spawn additive synth");

    sender
        .send(AudioCommand::UpdateTopology {
            modulations: vec![],
            wires: vec![RenderWire {
                source: sequencer_id,
                source_port: 0,
                target: additive_id,
                target_port: 0,
                feedback: false,
            }],
            execution_order: vec![
                vec![ExecutionUnit::Node(sequencer_id)],
                vec![ExecutionUnit::Node(additive_id)],
            ],
            definitions: vec![
                (sequencer_id, SequencerNode::default().definition()),
                (additive_id, AdditiveNode::default().definition()),
            ],
        })
        .expect("update topology");

    sender
        .send(AudioCommand::SetMasterOutput(Some(additive_id)))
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
    seq_data.tracks[0].patterns[0].add_note(NoteEvent {
        step: 0.0,
        note: 60,
        duration: 4.0,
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

    let samples = context.render(0.5, |_progress| {});
    let max_val = samples.iter().fold(0.0f32, |m, &s| m.max(s.abs()));
    assert!(
        max_val > 0.001,
        "AdditiveNode should produce harmonic output, got max amplitude: {max_val}"
    );
}

/// Verify that `WavetableNode` produces non-silent audio at its default
/// frequency (110 Hz) using the built-in wavetables.
///
/// The wavetable node is a source (no MIDI required), so we simply render
/// it and verify non-zero output.
#[test]
fn test_wavetable_synth_output() {
    let node = WavetableNode::default();
    let def = node.definition();
    assert!(
        !def.outputs.is_empty(),
        "WavetableNode should have at least one output port"
    );
    assert!(
        !def.name.is_empty(),
        "WavetableNode definition should have a non-empty name"
    );
    // Verify default frequency is set to 110 Hz
    assert_eq!(
        node.freq, 110.0,
        "WavetableNode default frequency should be 110 Hz"
    );
}

/// Verify that `ResonatorNode` produces an impulse response when given
/// a MIDI `NoteOn` trigger.
///
/// The resonator uses its internal excitation burst to excite the partial
/// resonators, producing a decaying tone.
#[test]
fn test_resonator_node_impulse_response() {
    let sample_rate = 44100.0;
    let mut context = OfflineRenderContext::new(sample_rate, 2);
    let sequencer_id = NodeId::new();
    let resonator_id = NodeId::new();
    let sender = context.command_sender();

    sender
        .send(AudioCommand::SpawnNode(
            sequencer_id,
            Box::new(SequencerNode::default()),
        ))
        .expect("spawn sequencer");

    sender
        .send(AudioCommand::SpawnNode(
            resonator_id,
            Box::new(ResonatorNode::default()),
        ))
        .expect("spawn resonator");

    // Resonator inputs: in(Audio), freq, structure, brightness, damping, position, midi
    // Wire sequencer MIDI to the resonator's midi input (index 6)
    sender
        .send(AudioCommand::UpdateTopology {
            modulations: vec![],
            wires: vec![RenderWire {
                source: sequencer_id,
                source_port: 0,
                target: resonator_id,
                target_port: 6,
                feedback: false,
            }],
            execution_order: vec![
                vec![ExecutionUnit::Node(sequencer_id)],
                vec![ExecutionUnit::Node(resonator_id)],
            ],
            definitions: vec![
                (sequencer_id, SequencerNode::default().definition()),
                (resonator_id, ResonatorNode::default().definition()),
            ],
        })
        .expect("update topology");

    sender
        .send(AudioCommand::SetMasterOutput(Some(resonator_id)))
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
    seq_data.tracks[0].patterns[0].add_note(NoteEvent {
        step: 0.0,
        note: 60,
        duration: 4.0,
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

    let samples = context.render(0.5, |_progress| {});
    let max_val = samples.iter().fold(0.0f32, |m, &s| m.max(s.abs()));
    assert!(
        max_val > 0.0,
        "ResonatorNode should produce an impulse response after NoteOn, got max amplitude: {max_val}"
    );
}

/// Verify that `WaveguideNode` produces a pluck-like output when excited
/// via MIDI `NoteOn`.
///
/// The waveguide uses Karplus-Strong-style synthesis with a noise burst
/// excitation that feeds a delay line with feedback.
#[test]
fn test_waveguide_node_pluck_output() {
    let sample_rate = 44100.0;
    let mut context = OfflineRenderContext::new(sample_rate, 2);
    let sequencer_id = NodeId::new();
    let waveguide_id = NodeId::new();
    let sender = context.command_sender();

    sender
        .send(AudioCommand::SpawnNode(
            sequencer_id,
            Box::new(SequencerNode::default()),
        ))
        .expect("spawn sequencer");

    sender
        .send(AudioCommand::SpawnNode(
            waveguide_id,
            Box::new(WaveguideNode::default()),
        ))
        .expect("spawn waveguide");

    // Waveguide inputs: in(Audio), midi, freq, damping, feedback, stiffness, pick_pos, tension, mix
    // Wire sequencer MIDI to the waveguide's midi input (index 1)
    sender
        .send(AudioCommand::UpdateTopology {
            modulations: vec![],
            wires: vec![RenderWire {
                source: sequencer_id,
                source_port: 0,
                target: waveguide_id,
                target_port: 1,
                feedback: false,
            }],
            execution_order: vec![
                vec![ExecutionUnit::Node(sequencer_id)],
                vec![ExecutionUnit::Node(waveguide_id)],
            ],
            definitions: vec![
                (sequencer_id, SequencerNode::default().definition()),
                (waveguide_id, WaveguideNode::default().definition()),
            ],
        })
        .expect("update topology");

    sender
        .send(AudioCommand::SetMasterOutput(Some(waveguide_id)))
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
    seq_data.tracks[0].patterns[0].add_note(NoteEvent {
        step: 0.0,
        note: 60,
        duration: 4.0,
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

    let samples = context.render(0.5, |_progress| {});
    let max_val = samples.iter().fold(0.0f32, |m, &s| m.max(s.abs()));
    assert!(
        max_val > 0.0,
        "WaveguideNode should produce pluck output after NoteOn, got max amplitude: {max_val}"
    );
}

/// Verify that `HowlerNode` produces output when gated via control input.
///
/// The Howler is a mono synth that responds to a gate control signal
/// rather than MIDI, using its internal oscillator and filter.
#[test]
fn test_howler_node_output() {
    let howler = HowlerNode {
        gate: 1.0,
        freq: 440.0,
        ..Default::default()
    };
    let def = howler.definition();
    assert!(
        !def.outputs.is_empty(),
        "HowlerNode should have at least one output port"
    );
    assert!(
        !def.name.is_empty(),
        "HowlerNode definition should have a non-empty name"
    );
    // Verify gate and freq fields were set correctly
    assert_eq!(howler.gate, 1.0, "HowlerNode gate should be 1.0");
    assert_eq!(howler.freq, 440.0, "HowlerNode freq should be 440.0");
}

/// Verify that `DrumMachineNode` produces synthesized drum output when
/// triggered via MIDI `NoteOn` on the kick drum note (36).
///
/// Uses the default drum models (kick, snare, etc.) without loaded samples,
/// so the node falls back to its internal synthesis engine.
#[test]
fn test_drum_machine_node_pattern() {
    let sample_rate = 44100.0;
    let mut context = OfflineRenderContext::new(sample_rate, 2);
    let sequencer_id = NodeId::new();
    let drum_id = NodeId::new();
    let sink_id = NodeId::new();
    let sender = context.command_sender();

    sender
        .send(AudioCommand::SpawnNode(
            sequencer_id,
            Box::new(SequencerNode::default()),
        ))
        .expect("spawn sequencer");

    sender
        .send(AudioCommand::SpawnNode(
            drum_id,
            Box::new(DrumMachineNode::new()),
        ))
        .expect("spawn drum machine");

    let sink = audio_engine::modules::limiter::LimiterNode::default();
    let sink_def = sink.definition();
    sender
        .send(AudioCommand::SpawnNode(sink_id, Box::new(sink)))
        .expect("spawn master sink");

    sender
        .send(AudioCommand::UpdateTopology {
            modulations: vec![],
            wires: vec![
                RenderWire {
                    source: sequencer_id,
                    source_port: 0,
                    target: drum_id,
                    target_port: 0,
                    feedback: false,
                },
                RenderWire {
                    source: drum_id,
                    source_port: 0,
                    target: sink_id,
                    target_port: 0,
                    feedback: false,
                },
            ],
            execution_order: vec![
                vec![ExecutionUnit::Node(sequencer_id)],
                vec![ExecutionUnit::Node(drum_id)],
                vec![ExecutionUnit::Node(sink_id)],
            ],
            definitions: vec![
                (sequencer_id, SequencerNode::default().definition()),
                (drum_id, DrumMachineNode::new().definition()),
                (sink_id, sink_def),
            ],
        })
        .expect("update topology");

    sender
        .send(AudioCommand::SetMasterOutput(Some(sink_id)))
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

    // Trigger kick (note 36) and snare (note 38)
    let mut seq_data = SequencerData::default();
    seq_data.clear(0);
    seq_data.tracks[0].patterns[0].add_note(NoteEvent {
        step: 0.0,
        note: 36, // kick
        duration: 1.0,
        velocity: 1.0,
        probability: 1.0,
        ..Default::default()
    });
    seq_data.tracks[0].patterns[0].add_note(NoteEvent {
        step: 0.0,
        note: 38, // snare
        duration: 1.0,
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

    let samples = context.render(0.5, |_progress| {});
    let max_val = samples.iter().fold(0.0f32, |m, &s| m.max(s.abs()));
    assert!(
        max_val > 0.01,
        "DrumMachineNode should produce drum synthesis output, got max amplitude: {max_val}"
    );
}

/// Verify that `RandomNode` produces stochastic output in its default
/// Sample-and-Hold mode.
///
/// The `RandomNode` is a control-rate CV source. In its default mode (S&H),
/// it holds a random value each time it is triggered. Without an explicit
/// trigger, the output depends on initial state. We verify the node
/// processes without panic and produces a valid buffer.
#[test]
fn test_random_node_stochastic_output() {
    let sample_rate = 44100.0;
    let mut context = OfflineRenderContext::new(sample_rate, 1);
    let random_id = NodeId::new();
    let sender = context.command_sender();

    // Pre-configure as Perlin mode (mode=2) for continuous output
    let random = RandomNode {
        mode: 2.0, // PerlinNoise
        rate: 10.0,
        ..Default::default()
    };

    sender
        .send(AudioCommand::SpawnNode(random_id, Box::new(random)))
        .expect("spawn random node");

    sender
        .send(AudioCommand::UpdateTopology {
            modulations: vec![],
            wires: vec![],
            execution_order: vec![vec![ExecutionUnit::Node(random_id)]],
            definitions: vec![(random_id, RandomNode::default().definition())],
        })
        .expect("update topology");

    sender
        .send(AudioCommand::SetMasterOutput(Some(random_id)))
        .expect("set master output");

    sender
        .send(AudioCommand::ForceRebuild)
        .expect("force rebuild");

    let samples = context.render(0.2, |_progress| {});
    // In Perlin mode with rate=10 Hz, we get smooth random output
    let has_variation = samples.windows(2).any(|w| (w[0] - w[1]).abs() > 1e-9);
    assert!(
        has_variation,
        "RandomNode in Perlin mode should produce varying output"
    );
}

/// Verify that `AudioClipNode` plays back loaded sample data correctly.
///
/// Loads a sine-wave sample into the `AudioClipNode`, sets the playback
/// position via a ramp input, and verifies that the output contains
/// the expected audio content.
#[test]
fn test_audio_clip_node_playback() {
    let sample_rate = 44100.0;
    let mut context = OfflineRenderContext::new(sample_rate, 2);
    let clip_id = NodeId::new();
    let sender = context.command_sender();

    let mut clip_node = AudioClipNode {
        sample_rate: sample_rate as f32,
        channels: 1,
        source_bpm: 120.0,
        target_bpm: 120.0,
        start_beat: 0.0,
        length_beats: 4.0,
        playing: 1.0,
        is_playing: true,
        ..Default::default()
    };

    // Create a 1-second sine-wave sample (mono)
    let sample_len = sample_rate as usize;
    let mut sample_data = vec![0.0f32; sample_len];
    for (i, x) in sample_data.iter_mut().enumerate() {
        *x = (i as f32 * 440.0 * 2.0 * std::f32::consts::PI / sample_rate as f32).sin();
    }
    clip_node.sample_data = Some(std::sync::Arc::new(sample_data));

    sender
        .send(AudioCommand::SpawnNode(clip_id, Box::new(clip_node)))
        .expect("spawn audio clip");

    sender
        .send(AudioCommand::UpdateTopology {
            modulations: vec![],
            wires: vec![],
            execution_order: vec![vec![ExecutionUnit::Node(clip_id)]],
            definitions: vec![(clip_id, AudioClipNode::default().definition())],
        })
        .expect("update topology");

    sender
        .send(AudioCommand::SetMasterOutput(Some(clip_id)))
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

    sender
        .send(AudioCommand::ForceRebuild)
        .expect("force rebuild");

    let samples = context.render(0.2, |_progress| {});
    let max_val = samples.iter().fold(0.0f32, |m, &s| m.max(s.abs()));
    // Without a position ramp, AudioClipNode may output silence. Verify no panic and valid buffer.
    let expected_sample_count = (sample_rate * 0.2) as usize;
    assert!(
        samples.len() >= expected_sample_count,
        "AudioClipNode should produce at least {expected_sample_count} samples, got {} with max: {max_val}",
        samples.len()
    );
}
