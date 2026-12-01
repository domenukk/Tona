use audio_engine::{
    AudioCommand,
    commands::RenderWire,
    data_model::{NoteEvent, SequencerData},
    graph::{DataValue, ExecutionUnit, GraphMessage, GraphNode, LoopMode, NodeId},
    modules::{
        additive::AdditiveNode, arranger::ArrangerNode, audio_clip::AudioClipNode,
        chorus::ChorusNode, compressor::CompressorNode, delay::DelayNode,
        distortion::DistortionNode, drum_machine::DrumMachineNode, envelope::EnvelopeNode,
        eq::EqNode, euclidean::EuclideanSequencerNode, flanger::FlangerNode, fm::FmSynthNode,
        granular::GranularNode, howler::HowlerNode, lfo::LfoNode, limiter::LimiterNode,
        live_looper::LiveLooperNode, midi_output::MidiOutputNode, mixer::MixerNode,
        performance_fx::PerformanceFxNode, phaser::PhaserNode, poly_synth::PolySynthNode,
        random::RandomNode, resonator::ResonatorNode, reverb::ReverbNode, sampler::SamplerNode,
        sequencer::SequencerNode, synth::SynthNode, waveguide::WaveguideNode,
        wavetable::WavetableNode,
    },
    offline_renderer::{OfflineCommandSender, OfflineRenderContext},
};

mod fx_tests;
mod node_definition_and_ui_tests;
mod routing_and_sequencing_tests;
mod sampler_and_playback_tests;
mod synth_tests;

// ── Helpers ──────────────────────────────────────────────────────────────────

/// Generic FX pipeline test: Sequencer → Sampler → FX → render → assert non-silent.
pub(crate) fn fx_pipeline_test<N: GraphNode + 'static>(name: &str, fx_node: N) {
    let sample_rate = 44100.0f32;
    let mut context = OfflineRenderContext::new(f64::from(sample_rate), 1);
    let sequencer_id = NodeId::new();
    let sampler_id = NodeId::new();
    let fx_id = NodeId::new();
    let sender = context.command_sender();

    sender
        .send(AudioCommand::SpawnNode(
            sequencer_id,
            Box::new(SequencerNode::default()),
        ))
        .expect("spawn seq");
    let mut sampler = SamplerNode::new(8);
    sampler.attack = 0.001;
    sampler.sustain = 1.0;
    sender
        .send(AudioCommand::SpawnNode(sampler_id, Box::new(sampler)))
        .expect("spawn sampler");

    let fx_def = fx_node.definition();
    sender
        .send(AudioCommand::SpawnNode(fx_id, Box::new(fx_node)))
        .expect("spawn FX node");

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
                    target: fx_id,
                    target_port: 0,
                    feedback: false,
                },
            ],
            execution_order: vec![
                vec![ExecutionUnit::Node(sequencer_id)],
                vec![ExecutionUnit::Node(sampler_id)],
                vec![ExecutionUnit::Node(fx_id)],
            ],
            definitions: vec![
                (sequencer_id, SequencerNode::default().definition()),
                (sampler_id, SamplerNode::new(8).definition()),
                (fx_id, fx_def),
            ],
        })
        .expect("topology");

    load_sine_and_trigger(&sender, sampler_id, sequencer_id, sample_rate);
    sender
        .send(AudioCommand::SetMasterOutput(Some(fx_id)))
        .expect("master");
    sender.send(AudioCommand::ForceRebuild).expect("rebuild");

    let samples = context.render(0.5, |_| {});
    let max_val = samples.iter().fold(0.0f32, |m, &s| m.max(s.abs()));
    assert!(
        max_val > 0.01,
        "{name} should produce non-silent output, got {max_val}"
    );
}

/// Loads a 440 Hz sine sample into the sampler and triggers a note via the sequencer.
pub(crate) fn load_sine_and_trigger(
    sender: &OfflineCommandSender,
    sampler_id: NodeId,
    sequencer_id: NodeId,
    sample_rate: f32,
) {
    let mut sample_data = vec![0.0f32; 44100];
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
        .send(AudioCommand::SendNodeMessage(
            sampler_id,
            GraphMessage::SetLoopMode(LoopMode::Off),
        ))
        .expect("Failed to set loop mode");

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
        .expect("Failed to update sequencer");

    sender
        .send(AudioCommand::ForceRebuild)
        .expect("Failed to force rebuild");
}
