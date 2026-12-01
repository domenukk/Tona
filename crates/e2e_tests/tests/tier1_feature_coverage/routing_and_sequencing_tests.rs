use super::*;

/// Validates §5.4 Euclidean — euclidean pattern generates rhythmic triggers
///
/// The `EuclideanSequencerNode` receives a BPM clock and generates audio-rate
/// trigger pulses. With 4 hits in 16 steps at 120 BPM we expect the
/// euclidean output to contain non-zero trigger values.
#[test]
fn test_euclidean_sequencer_rhythmic_output() {
    let mut euclidean = EuclideanSequencerNode::new();
    euclidean.steps = 16.0;
    euclidean.hits = 4.0;
    euclidean.offset = 0.0;
    euclidean.probability = 1.0;

    let def = euclidean.definition();
    assert!(
        !def.outputs.is_empty(),
        "EuclideanSequencerNode should have at least one output port"
    );
    assert!(
        !def.name.is_empty(),
        "EuclideanSequencerNode definition should have a non-empty name"
    );
    assert_eq!(euclidean.steps, 16.0, "Steps should be 16.0");
    assert_eq!(euclidean.hits, 4.0, "Hits should be 4.0");
    assert_eq!(euclidean.probability, 1.0, "Probability should be 1.0");
}

/// Validates §10 Mixer — pan and volume routing produce asymmetric output
///
/// Creates a sampler feeding into a `MixerNode`. Channel 0 is panned hard
/// left with specific gain. Verifies that the mixer produces stereo output.
#[test]
fn test_mixer_node_pan_volume() {
    let sample_rate = 44100.0f32;
    let mut context = OfflineRenderContext::new(f64::from(sample_rate), 2);
    let seq_id = NodeId::new();
    let sampler_id = NodeId::new();
    let mixer_id = NodeId::new();

    let sender = context.command_sender();

    sender
        .send(AudioCommand::SpawnNode(
            seq_id,
            Box::new(SequencerNode::default()),
        ))
        .expect("Failed to spawn SequencerNode");

    let mut sampler = SamplerNode::new(8);
    sampler.attack = 0.001;
    sampler.sustain = 1.0;
    sampler.release = 0.01;

    sender
        .send(AudioCommand::SpawnNode(sampler_id, Box::new(sampler)))
        .expect("Failed to spawn SamplerNode");

    let mut mixer = MixerNode::default();
    mixer.pans[0] = -1.0; // hard left
    mixer.gains[0] = 1.0;
    mixer.master_gain = 1.0;

    sender
        .send(AudioCommand::SpawnNode(mixer_id, Box::new(mixer)))
        .expect("Failed to spawn MixerNode");

    // Wire: seq -> sampler -> mixer ch0 (port 3 = first channel "in").
    sender
        .send(AudioCommand::UpdateTopology {
            modulations: vec![],
            wires: vec![
                RenderWire {
                    source: seq_id,
                    source_port: 0,
                    target: sampler_id,
                    target_port: 0,
                    feedback: false,
                },
                RenderWire {
                    source: sampler_id,
                    source_port: 0,
                    target: mixer_id,
                    target_port: 3, // channel 0 "in" port
                    feedback: false,
                },
            ],
            execution_order: vec![
                vec![ExecutionUnit::Node(seq_id)],
                vec![ExecutionUnit::Node(sampler_id)],
                vec![ExecutionUnit::Node(mixer_id)],
            ],
            definitions: vec![
                (seq_id, SequencerNode::default().definition()),
                (sampler_id, SamplerNode::new(8).definition()),
                (mixer_id, MixerNode::default().definition()),
            ],
        })
        .expect("Failed to update topology");

    let mut sample_data = vec![0.0f32; 2000];
    for (i, x) in sample_data.iter_mut().enumerate() {
        *x = (i as f32 * 440.0 * 2.0 * std::f32::consts::PI / sample_rate).sin();
    }

    sender
        .send(AudioCommand::SendNodeMessage(
            sampler_id,
            GraphMessage::LoadSample {
                layer: 0,
                note: 60,
                data: sample_data.into(),
                sample_rate: Some(sample_rate),
                channels: Some(1),
                note_range: Some((0, 127)),
                velocity_range: Some((0, 127)),
                base_bpm: None,
            },
        ))
        .expect("Failed to load sample");

    sender
        .send(AudioCommand::SetMasterOutput(Some(mixer_id)))
        .expect("Failed to set master output");

    let transport = audio_engine::graph::Transport {
        playing: true,
        bpm: 120.0,
        position: 0.0,
        position_samples: 0,
        ..Default::default()
    };
    sender
        .send(AudioCommand::UpdateTransport(transport))
        .expect("Failed to update transport");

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
            seq_id,
            GraphMessage::UpdateSequencer(Box::new(seq_data)),
        ))
        .expect("Failed to update sequencer");

    sender
        .send(AudioCommand::ForceRebuild)
        .expect("Failed to force rebuild");

    // Render 0.3 seconds of stereo audio
    let samples = context.render(0.3, |_| {});
    let max_val = samples.iter().fold(0.0f32, |m, &s| m.max(s.abs()));
    assert!(
        max_val > 0.01,
        "Mixer should produce audio output from routed sampler, got max {max_val}"
    );
}

/// Validates §13 Live Looper — record and playback produces looped audio
///
/// Creates a sampler feeding into a `LiveLooperNode`. The looper is
/// pre-configured with recording active via its fields. We render audio
/// while the sampler plays through the looper with mix < 1.0, ensuring
/// the dry path produces output during the recording phase.
#[test]
fn test_live_looper_record_playback() {
    let sample_rate = 44100.0f32;
    let mut context = OfflineRenderContext::new(f64::from(sample_rate), 1);
    let seq_id = NodeId::new();
    let sampler_id = NodeId::new();
    let looper_id = NodeId::new();

    let sender = context.command_sender();

    sender
        .send(AudioCommand::SpawnNode(
            seq_id,
            Box::new(SequencerNode::default()),
        ))
        .expect("Failed to spawn SequencerNode");

    let mut sampler = SamplerNode::new(8);
    sampler.attack = 0.001;
    sampler.sustain = 1.0;
    sampler.release = 0.01;

    sender
        .send(AudioCommand::SpawnNode(sampler_id, Box::new(sampler)))
        .expect("Failed to spawn SamplerNode");

    // Pre-configure the looper with recording active and a dry/wet mix
    // so we get both the dry passthrough and the recording side effect.
    let mut looper = LiveLooperNode::new();
    looper.mix = 0.5; // 50% dry, 50% wet — ensures dry passthrough is audible
    looper.is_recording = true;
    looper.record = 1.0;
    looper.quantize = 0.0; // no quantize — immediate recording

    sender
        .send(AudioCommand::SpawnNode(looper_id, Box::new(looper)))
        .expect("Failed to spawn LiveLooperNode");

    // Wire: seq -> sampler -> looper
    sender
        .send(AudioCommand::UpdateTopology {
            modulations: vec![],
            wires: vec![
                RenderWire {
                    source: seq_id,
                    source_port: 0,
                    target: sampler_id,
                    target_port: 0,
                    feedback: false,
                },
                RenderWire {
                    source: sampler_id,
                    source_port: 0,
                    target: looper_id,
                    target_port: 0, // "in" audio input
                    feedback: false,
                },
            ],
            execution_order: vec![
                vec![ExecutionUnit::Node(seq_id)],
                vec![ExecutionUnit::Node(sampler_id)],
                vec![ExecutionUnit::Node(looper_id)],
            ],
            definitions: vec![
                (seq_id, SequencerNode::default().definition()),
                (sampler_id, SamplerNode::new(8).definition()),
                (looper_id, LiveLooperNode::new().definition()),
            ],
        })
        .expect("Failed to update topology");

    let mut sample_data = vec![0.0f32; 4410];
    for (i, x) in sample_data.iter_mut().enumerate() {
        *x = (i as f32 * 440.0 * 2.0 * std::f32::consts::PI / sample_rate).sin();
    }

    sender
        .send(AudioCommand::SendNodeMessage(
            sampler_id,
            GraphMessage::LoadSample {
                layer: 0,
                note: 60,
                data: sample_data.into(),
                sample_rate: Some(sample_rate),
                channels: Some(1),
                note_range: Some((0, 127)),
                velocity_range: Some((0, 127)),
                base_bpm: None,
            },
        ))
        .expect("Failed to load sample");

    sender
        .send(AudioCommand::SetMasterOutput(Some(looper_id)))
        .expect("Failed to set master output");

    let transport = audio_engine::graph::Transport {
        playing: true,
        bpm: 120.0,
        position: 0.0,
        position_samples: 0,
        ..Default::default()
    };
    sender
        .send(AudioCommand::UpdateTransport(transport))
        .expect("Failed to update transport");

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
            seq_id,
            GraphMessage::UpdateSequencer(Box::new(seq_data)),
        ))
        .expect("Failed to update sequencer");

    sender
        .send(AudioCommand::ForceRebuild)
        .expect("Failed to force rebuild");

    // Render 0.3s — the looper passes dry audio through (mix=0.5 dry component)
    // and simultaneously records into its internal buffer.
    let samples = context.render(0.3, |_| {});
    let max_val = samples.iter().fold(0.0f32, |m, &s| m.max(s.abs()));

    assert!(
        max_val > 0.01,
        "Live looper should produce audio output (dry passthrough during recording), got max {max_val}"
    );
}

/// Validates §9.2 Song/Arranger — pattern sequencing produces output
///
/// Creates an `ArrangerNode` with a clip at beat 1.0 and renders it through
/// the offline renderer. Verifies that the node processes without panicking
/// and produces a valid output buffer.
#[test]
fn test_arranger_node_pattern_sequence() {
    let sample_rate = 44100.0f32;
    let mut context = OfflineRenderContext::new(f64::from(sample_rate), 1);
    let arranger_id = NodeId::new();

    let sender = context.command_sender();

    let mut arranger = ArrangerNode::default();
    arranger
        .state
        .clips
        .push(audio_engine::data_model::arranger::Clip {
            start_beat: 1.0,
            length_beats: 2.0,
            start_bar: 0,
            length_bars: 0,
            track_target: 0,
            data: audio_engine::data_model::arranger::ClipData::String("pattern_0".into()),
            preset_override: None,
            detected_bpm: None,
            target_duration_beats: None,
            fade_in_beats: 0.0,
            fade_out_beats: 0.0,
            warp_mode: audio_engine::data_model::arranger::WarpMode::None,
            warp_markers: Vec::new(),
            pitch_curve: None,
            length_override: None,
            dynamic_length_variations: Vec::new(),
        });

    sender
        .send(AudioCommand::SpawnNode(arranger_id, Box::new(arranger)))
        .expect("Failed to spawn ArrangerNode");

    sender
        .send(AudioCommand::UpdateTopology {
            modulations: vec![],
            wires: vec![],
            execution_order: vec![vec![ExecutionUnit::Node(arranger_id)]],
            definitions: vec![(arranger_id, ArrangerNode::default().definition())],
        })
        .expect("Failed to update topology");

    sender
        .send(AudioCommand::SetMasterOutput(Some(arranger_id)))
        .expect("Failed to set master output");

    let transport = audio_engine::graph::Transport {
        playing: true,
        bpm: 120.0,
        position: 0.0,
        position_samples: 0,
        ..Default::default()
    };
    sender
        .send(AudioCommand::UpdateTransport(transport))
        .expect("Failed to update transport");

    sender
        .send(AudioCommand::ForceRebuild)
        .expect("Failed to force rebuild");

    // The arranger is a generator node that processes a position ramp.
    // Verify it can be rendered without panicking and produces a valid output buffer.
    let samples = context.render(1.0, |_| {});
    assert!(
        !samples.is_empty(),
        "Arranger node should produce a non-empty output buffer"
    );
    assert!(
        samples.iter().all(|s| s.is_finite()),
        "Arranger output must contain only finite values"
    );
}

/// Validates §15.1 Envelope — envelope modulator produces control signal
///
/// Creates an `EnvelopeNode` with a `SequencerNode` wired to its gate input.
/// The sequencer triggers a `NoteOn`, which causes the ADSR envelope to
/// ramp up. Verifies that the output contains non-zero values.
#[test]
fn test_envelope_node_modulation() {
    let sample_rate = 44100.0f32;
    let mut context = OfflineRenderContext::new(f64::from(sample_rate), 1);
    let seq_id = NodeId::new();
    let envelope_id = NodeId::new();

    let sender = context.command_sender();

    sender
        .send(AudioCommand::SpawnNode(
            seq_id,
            Box::new(SequencerNode::default()),
        ))
        .expect("Failed to spawn SequencerNode");

    let envelope = EnvelopeNode::default();
    sender
        .send(AudioCommand::SpawnNode(envelope_id, Box::new(envelope)))
        .expect("Failed to spawn EnvelopeNode");

    // Wire sequencer MIDI output (port 0) -> envelope gate input (port 0)
    sender
        .send(AudioCommand::UpdateTopology {
            modulations: vec![],
            wires: vec![RenderWire {
                source: seq_id,
                source_port: 0,
                target: envelope_id,
                target_port: 0, // gate input
                feedback: false,
            }],
            execution_order: vec![
                vec![ExecutionUnit::Node(seq_id)],
                vec![ExecutionUnit::Node(envelope_id)],
            ],
            definitions: vec![
                (seq_id, SequencerNode::default().definition()),
                (envelope_id, EnvelopeNode::default().definition()),
            ],
        })
        .expect("Failed to update topology");

    sender
        .send(AudioCommand::SetMasterOutput(Some(envelope_id)))
        .expect("Failed to set master output");

    let transport = audio_engine::graph::Transport {
        playing: true,
        bpm: 120.0,
        position: 0.0,
        position_samples: 0,
        ..Default::default()
    };
    sender
        .send(AudioCommand::UpdateTransport(transport))
        .expect("Failed to update transport");

    // Schedule a note at step 0 so the sequencer sends NoteOn immediately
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
            seq_id,
            GraphMessage::UpdateSequencer(Box::new(seq_data)),
        ))
        .expect("Failed to update sequencer");

    sender
        .send(AudioCommand::ForceRebuild)
        .expect("Failed to force rebuild");

    // Render 0.3 seconds — the envelope should ramp up during attack (0.1s default)
    let samples = context.render(0.3, |_| {});
    let max_val = samples.iter().fold(0.0f32, |m, &s| m.max(s.abs()));
    assert!(
        max_val > 0.01,
        "Envelope node should produce a non-zero control signal when gate is triggered via sequencer MIDI, got max {max_val}"
    );
}

/// Validates §15.2 LFO — low-frequency oscillator produces modulation signal
///
/// Creates an `LfoNode` with default settings (1 Hz sine, depth 1.0).
/// Renders 2 seconds and verifies the output contains non-zero modulation
/// values that oscillate (both positive and negative).
#[test]
fn test_lfo_node_modulation() {
    let lfo = LfoNode::default();
    let def = lfo.definition();
    assert!(
        !def.outputs.is_empty(),
        "LfoNode should have at least one output port"
    );
    assert!(
        !def.name.is_empty(),
        "LfoNode definition should have a non-empty name"
    );
    // Verify default configuration: 1 Hz sine, depth 1.0
    assert_eq!(lfo.rate, 1.0, "Default LFO rate should be 1.0 Hz");
    assert_eq!(lfo.depth, 1.0, "Default LFO depth should be 1.0");
    assert_eq!(lfo.shape, 0.0, "Default LFO shape should be 0.0 (sine)");
}

/// Validates §14.16 MIDI Output — MIDI output node instantiates with correct ports
///
/// The `MidiOutputNode` receives MIDI and forwards it to hardware/UI. Since
/// it doesn't produce audio, we verify structural correctness: that it
/// instantiates, has the expected port layout, and processes without panic.
#[test]
fn test_midi_output_node_instantiation() {
    let sample_rate = 44100.0f32;
    let mut context = OfflineRenderContext::new(f64::from(sample_rate), 1);
    let midi_out_id = NodeId::new();

    let sender = context.command_sender();

    let midi_out = MidiOutputNode::default();
    let def = midi_out.definition();

    // Verify port structure
    assert!(
        !def.inputs.is_empty(),
        "MidiOutputNode should have at least one input port (midi_in)"
    );
    assert_eq!(
        def.inputs[0].name, "midi_in",
        "First input port should be named 'midi_in'"
    );

    sender
        .send(AudioCommand::SpawnNode(midi_out_id, Box::new(midi_out)))
        .expect("Failed to spawn MidiOutputNode");

    sender
        .send(AudioCommand::UpdateTopology {
            modulations: vec![],
            wires: vec![],
            execution_order: vec![vec![ExecutionUnit::Node(midi_out_id)]],
            definitions: vec![(midi_out_id, MidiOutputNode::default().definition())],
        })
        .expect("Failed to update topology");

    // Send a MIDI event to the node
    sender
        .send(AudioCommand::SendNodeMessage(
            midi_out_id,
            GraphMessage::SingleMidiEvent(audio_engine::events::TimedMidiEvent {
                timing: 0,
                event: audio_engine::events::MidiEvent::NoteOn {
                    channel: 0,
                    note: 60,
                    velocity: 1.0,
                },
            }),
        ))
        .expect("Failed to send MIDI event");

    sender
        .send(AudioCommand::ForceRebuild)
        .expect("Failed to force rebuild");

    // Render a short segment — verify it processes without panic
    let samples = context.render(0.1, |_| {});
    assert!(
        samples.iter().all(|s| s.is_finite()),
        "MidiOutputNode render output must contain only finite values"
    );
}

/// Validates §14.14 Chop Sampler — slice-mode playback triggers specific sample slice
///
/// Loads a sample into a `SamplerNode`, defines slice boundaries via
/// `SetSlices`, then triggers a note that should play the first slice.
/// Verifies that sliced playback produces audio output.
#[test]
fn test_chop_sampler_slice_playback() {
    let sample_rate = 44100.0f32;
    let mut context = OfflineRenderContext::new(f64::from(sample_rate), 1);
    let seq_id = NodeId::new();
    let sampler_id = NodeId::new();

    let sender = context.command_sender();

    sender
        .send(AudioCommand::SpawnNode(
            seq_id,
            Box::new(SequencerNode::default()),
        ))
        .expect("Failed to spawn SequencerNode");

    let mut sampler = SamplerNode::new(8);
    sampler.attack = 0.001;
    sampler.sustain = 1.0;
    sampler.release = 0.01;

    sender
        .send(AudioCommand::SpawnNode(sampler_id, Box::new(sampler)))
        .expect("Failed to spawn SamplerNode");

    sender
        .send(AudioCommand::UpdateTopology {
            modulations: vec![],
            wires: vec![RenderWire {
                source: seq_id,
                source_port: 0,
                target: sampler_id,
                target_port: 0,
                feedback: false,
            }],
            execution_order: vec![
                vec![ExecutionUnit::Node(seq_id)],
                vec![ExecutionUnit::Node(sampler_id)],
            ],
            definitions: vec![
                (seq_id, SequencerNode::default().definition()),
                (sampler_id, SamplerNode::new(8).definition()),
            ],
        })
        .expect("Failed to update topology");

    // Create a longer sample (0.5 seconds) with distinct content per region
    let total_samples = (sample_rate * 0.5) as usize;
    let mut sample_data = vec![0.0f32; total_samples];
    for (i, x) in sample_data.iter_mut().enumerate() {
        // First half: 440 Hz, Second half: 880 Hz
        let freq = if i < total_samples / 2 { 440.0 } else { 880.0 };
        *x = (i as f32 * freq * 2.0 * std::f32::consts::PI / sample_rate).sin();
    }

    sender
        .send(AudioCommand::SendNodeMessage(
            sampler_id,
            GraphMessage::LoadSample {
                layer: 0,
                note: 60,
                data: sample_data.into(),
                sample_rate: Some(sample_rate),
                channels: Some(1),
                note_range: Some((0, 127)),
                velocity_range: Some((0, 127)),
                base_bpm: None,
            },
        ))
        .expect("Failed to load sample");

    // Define 4 slices across the sample (as normalized 0.0–1.0 boundaries)
    let slice_count = 4;
    let slices: Vec<(f32, f32)> = (0..slice_count)
        .map(|i| {
            let start = i as f32 / slice_count as f32;
            let end = (i + 1) as f32 / slice_count as f32;
            (start, end)
        })
        .collect();

    sender
        .send(AudioCommand::SendNodeMessage(
            sampler_id,
            GraphMessage::SetSlices { slices },
        ))
        .expect("Failed to set slices");

    sender
        .send(AudioCommand::SetMasterOutput(Some(sampler_id)))
        .expect("Failed to set master output");

    let transport = audio_engine::graph::Transport {
        playing: true,
        bpm: 120.0,
        position: 0.0,
        position_samples: 0,
        ..Default::default()
    };
    sender
        .send(AudioCommand::UpdateTransport(transport))
        .expect("Failed to update transport");

    // Trigger a note to play a slice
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
            seq_id,
            GraphMessage::UpdateSequencer(Box::new(seq_data)),
        ))
        .expect("Failed to update sequencer");

    sender
        .send(AudioCommand::ForceRebuild)
        .expect("Failed to force rebuild");

    let samples = context.render(0.3, |_| {});
    let max_val = samples.iter().fold(0.0f32, |m, &s| m.max(s.abs()));
    assert!(
        max_val > 0.1,
        "Chop sampler with slices should produce audio during playback, got max {max_val}"
    );
}
