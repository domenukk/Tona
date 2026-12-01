#![cfg(feature = "all_nodes")]
#[cfg(test)]
mod tests {
    use std::{fs::File, io::Write};

    use bevy::prelude::*;
    use tonarack::{
        audio::graph::NodeId,
        core::{
            module::ModuleRegistry,
            state::{NodeData, NodeMetadata, TonaRackState, WireData},
        },
    };

    // Helper functions (re-implemented for generation)
    fn add_node(
        state: &mut TonaRackState,
        registry: &ModuleRegistry,
        name: &str,
        pos: Vec2,
        id_override: Option<NodeId>,
    ) -> NodeId {
        if let Some(module) = registry.get(name) {
            let id = id_override.unwrap_or_else(|| NodeId(uuid::Uuid::new_v4()));
            state.nodes.insert(
                id.0,
                NodeData {
                    name: None,
                    group_id: None,
                    state: module.default_state(),
                    position: pos,
                    metadata: NodeMetadata::new(),
                },
            );
            id
        } else {
            panic!("Module {name} not found");
        }
    }

    fn add_wire(
        state: &mut TonaRackState,
        src: NodeId,
        src_port: &str,
        dst: NodeId,
        dst_port: &str,
        color: Color,
    ) {
        state.wires.push(WireData {
            source_node: src.0,
            source_port: src_port.to_string(),
            dest_node: dst.0,
            dest_port: dst_port.to_string(),
            color: LinearRgba::from(color),
        });
    }

    fn create_registry() -> ModuleRegistry {
        let mut registry = ModuleRegistry::default();
        registry.register::<tonarack::modules::universal_sequencer::UniversalSequencerModule>();
        registry.register::<tonarack::modules::drum_machine::DrumMachineModule>();
        registry.register::<tonarack::modules::midi_utilities::NoteToFrequencyModule>();
        registry.register::<tonarack::modules::wavetable::WavetableModule>();
        registry.register::<tonarack::modules::envelope::EnvelopeModule>();
        registry.register::<tonarack::modules::ladder_filter::LadderFilterModule>();
        registry.register::<tonarack::modules::lfo::LfoModule>();
        registry.register::<tonarack::modules::amplifier::AmplifierModule>();
        registry.register::<tonarack::modules::effects::EffectsModule>();
        registry.register::<tonarack::modules::poly_synth::PolySynthModule>();
        registry.register::<tonarack::modules::mod_effect::ModEffectModule>();
        registry.register::<tonarack::modules::reverb::ReverbModule>();
        registry.register::<tonarack::modules::mixer::MixerModule>();
        registry.register::<tonarack::modules::compressor::CompressorModule>();
        registry.register::<tonarack::modules::limiter::LimiterModule>();
        registry.register::<tonarack::modules::visualizer::VisualizerModule>();
        registry.register::<tonarack::modules::output::OutputModule>();
        registry.register::<tonarack::modules::midi_input::MidiInputModule>();
        registry.register::<tonarack::modules::amplifier::AmplifierModule>();
        registry
    }

    #[test]
    fn generate_eurorack_preset() {
        let registry = create_registry();
        let mut state = TonaRackState::new_default();
        let temp_dir = tempfile::tempdir().expect("create temp dir for generate_eurorack_preset");
        let presets_dir = temp_dir.path();

        let row1 = 0.0;
        let row2 = 255.0;
        let row3 = 575.0;

        // --- NODES ---

        let id_seq = add_node(
            &mut state,
            &registry,
            "Universal Sequencer",
            Vec2::new(0.0, row1),
            None,
        );
        let id_drums = add_node(
            &mut state,
            &registry,
            "Drum Machine",
            Vec2::new(530.0, 10.0),
            None,
        );

        let id_env_filter = add_node(
            &mut state,
            &registry,
            "Envelope",
            Vec2::new(1005.0, -10.0),
            None,
        );
        let id_env_amp = add_node(
            &mut state,
            &registry,
            "Envelope",
            Vec2::new(1510.0, -10.0),
            None,
        );

        let id_lfo_bass = add_node(&mut state, &registry, "LFO", Vec2::new(0.0, row2), None);
        let id_n2f = add_node(
            &mut state,
            &registry,
            "Note to Freq",
            Vec2::new(530.0, 315.0),
            None,
        );
        let id_wt = add_node(
            &mut state,
            &registry,
            "Wavetable",
            Vec2::new(1005.0, 215.0),
            None,
        );
        let id_ladder = add_node(
            &mut state,
            &registry,
            "Ladder Filter",
            Vec2::new(1510.0, 215.0),
            None,
        );
        let id_dist = add_node(
            &mut state,
            &registry,
            "EffectsProcessor",
            Vec2::new(1855.0, 245.0),
            None,
        );
        let id_bass_vca = add_node(
            &mut state,
            &registry,
            "Amplifier",
            Vec2::new(2240.0, 245.0),
            None,
        );

        let id_poly = add_node(
            &mut state,
            &registry,
            "Poly Synth",
            Vec2::new(0.0, row3),
            None,
        );
        let id_chorus = add_node(
            &mut state,
            &registry,
            "ModEffect",
            Vec2::new(530.0, 540.0),
            None,
        );
        let id_reverb = add_node(
            &mut state,
            &registry,
            "Reverb",
            Vec2::new(1005.0, 640.0),
            None,
        );

        let id_mixer = add_node(
            &mut state,
            &registry,
            "Mixer",
            Vec2::new(1510.0, 465.0),
            None,
        );
        let id_comp = add_node(
            &mut state,
            &registry,
            "Compressor",
            Vec2::new(1855.0, 490.0),
            None,
        );
        let id_limiter = add_node(
            &mut state,
            &registry,
            "Limiter",
            Vec2::new(2240.0, 490.0),
            None,
        );
        let id_vis = add_node(
            &mut state,
            &registry,
            "Visualizer",
            Vec2::new(1855.0, 0.0),
            None,
        );
        let id_out = add_node(
            &mut state,
            &registry,
            "Output",
            Vec2::new(2240.0, 10.0),
            None,
        );

        // --- PARAMETERS ---

        if let Some(s) = state.nodes.get_mut(&id_wt.0).and_then(|n| {
            n.state
                .as_any_mut()
                .downcast_mut::<tonarack::modules::wavetable::WavetableState>()
        }) {
            s.morph = 0.2;
        }
        if let Some(s) = state.nodes.get_mut(&id_ladder.0).and_then(|n| {
            n.state
                .as_any_mut()
                .downcast_mut::<tonarack::modules::ladder_filter::LadderFilterState>()
        }) {
            s.cutoff = 400.0;
            s.resonance = 0.4;
            s.drive = 2.0;
        }
        if let Some(s) = state.nodes.get_mut(&id_dist.0).and_then(|n| {
            n.state
                .as_any_mut()
                .downcast_mut::<tonarack::modules::effects::EffectsState>()
        }) {
            s.drive = 0.5;
        }
        if let Some(s) = state.nodes.get_mut(&id_lfo_bass.0).and_then(|n| {
            n.state
                .as_any_mut()
                .downcast_mut::<audio_engine::modules::lfo::LfoState>()
        }) {
            s.rate = 0.3;
            s.shape = 0.0;
        }
        if let Some(s) = state.nodes.get_mut(&id_env_amp.0).and_then(|n| {
            n.state
                .as_any_mut()
                .downcast_mut::<audio_engine::modules::envelope::EnvelopeState>()
        }) {
            s.attack = 0.02;
            s.decay = 0.2;
            s.sustain = 0.6;
            s.release = 0.1;
        }
        if let Some(s) = state.nodes.get_mut(&id_env_filter.0).and_then(|n| {
            n.state
                .as_any_mut()
                .downcast_mut::<audio_engine::modules::envelope::EnvelopeState>()
        }) {
            s.attack = 0.05;
            s.decay = 0.4;
            s.sustain = 0.0;
            s.release = 0.1;
        }

        if let Some(s) = state.nodes.get_mut(&id_chorus.0).and_then(|n| {
            n.state
                .as_any_mut()
                .downcast_mut::<tonarack::modules::mod_effect::ModEffectState>()
        }) {
            s.depth = 0.7;
            s.rate = 1.2;
            s.mix = 0.5;
        }
        if let Some(s) = state.nodes.get_mut(&id_reverb.0).and_then(|n| {
            n.state
                .as_any_mut()
                .downcast_mut::<tonarack::modules::reverb::ReverbState>()
        }) {
            s.decay = 0.85;
            s.mix = 0.4;
        }
        if let Some(s) = state.nodes.get_mut(&id_poly.0).and_then(|n| {
            n.state
                .as_any_mut()
                .downcast_mut::<tonarack::modules::poly_synth::PolySynthState>()
        }) {
            s.channel_map[0] = Some(tonarack::modules::poly_synth::PolySynthPatch::Pad);
        }

        if let Some(s) = state.nodes.get_mut(&id_seq.0).and_then(|n| {
            n.state
                .as_any_mut()
                .downcast_mut::<tonarack::core::data_model::SequencerState>()
        }) {
            s.sequencer_data.resize_tracks(11);
            let tracks = &mut s.sequencer_data.tracks;
            for track in tracks.iter_mut() {
                for pat in &mut track.patterns {
                    pat.length = 16;
                }
                for pat in &mut track.fill_patterns {
                    pat.length = 16;
                }
            }

            // Track 0 (midi_drums_0): Kick (36), Snare (38), Hat (42)
            if let Some(track) = tracks.get_mut(0) {
                for i in (0..16).step_by(4) {
                    track.patterns[0].add_note(tonarack::core::data_model::NoteEvent {
                        step: i as f32,
                        note: 36,
                        note_index: 36,
                        duration: 0.1,
                        velocity: 0.9,
                        ..Default::default()
                    });
                }
                for i in (2..16).step_by(4) {
                    track.patterns[0].add_note(tonarack::core::data_model::NoteEvent {
                        step: i as f32,
                        note: 42,
                        note_index: 42,
                        duration: 0.1,
                        velocity: 0.7,
                        ..Default::default()
                    });
                }
                for &step in &[4.0, 12.0] {
                    track.patterns[0].add_note(tonarack::core::data_model::NoteEvent {
                        step,
                        note: 38,
                        note_index: 38,
                        duration: 0.1,
                        velocity: 0.9,
                        ..Default::default()
                    });
                }
            }

            // Track 8 (midi_synth_0): Bass notes
            let bass_notes = [45, 45, 43, 43, 41, 41, 40, 40];
            if let Some(track) = tracks.get_mut(8) {
                for (i, &note) in bass_notes.iter().enumerate() {
                    track.patterns[0].add_note(tonarack::core::data_model::NoteEvent {
                        step: (i * 2) as f32,
                        note: note as u8,
                        note_index: note,
                        duration: 0.3,
                        velocity: 0.8,
                        ..Default::default()
                    });
                }
            }

            // Track 9 (midi_synth_1): Lead / Pad notes
            if let Some(track) = tracks.get_mut(9) {
                for &(step, note) in &[(0.0, 69), (3.0, 72), (6.0, 76), (10.0, 72)] {
                    track.patterns[0].add_note(tonarack::core::data_model::NoteEvent {
                        step,
                        note: note as u8,
                        note_index: note,
                        duration: 0.5,
                        velocity: 0.6,
                        ..Default::default()
                    });
                }
            }

            // Track 10 (midi_synth_2): Filter envelope gate triggers
            if let Some(track) = tracks.get_mut(10) {
                for (i, &note) in bass_notes.iter().enumerate() {
                    track.patterns[0].add_note(tonarack::core::data_model::NoteEvent {
                        step: (i * 2) as f32,
                        note: note as u8,
                        note_index: note,
                        duration: 0.3,
                        velocity: 0.8,
                        ..Default::default()
                    });
                }
            }
        }

        // --- WIRING (strictly 1 cable per input port and 1 cable per output port) ---
        let red = Color::srgb(1.0, 0.3, 0.3);
        let green = Color::srgb(0.3, 1.0, 0.3);
        let blue = Color::srgb(0.3, 0.3, 1.0);
        let yellow = Color::srgb(0.9, 0.9, 0.3);

        // Drum chain -> Mixer:in0
        add_wire(&mut state, id_seq, "midi_drums_0", id_drums, "midi", red);
        add_wire(&mut state, id_drums, "out", id_mixer, "in0", green);

        // Bass chain -> Mixer:in1
        add_wire(&mut state, id_seq, "midi_synth_0", id_n2f, "in", red);
        add_wire(&mut state, id_n2f, "out", id_wt, "freq", yellow);
        add_wire(&mut state, id_n2f, "gate", id_env_amp, "gate", blue);
        add_wire(
            &mut state,
            id_seq,
            "midi_synth_2",
            id_env_filter,
            "gate",
            red,
        );

        add_wire(&mut state, id_wt, "out", id_ladder, "in", green);
        add_wire(&mut state, id_ladder, "out", id_dist, "in", green);
        add_wire(&mut state, id_dist, "out", id_bass_vca, "in_signal", green);
        add_wire(&mut state, id_bass_vca, "out", id_mixer, "in1", green);

        add_wire(&mut state, id_env_amp, "out", id_bass_vca, "gain", blue);
        add_wire(&mut state, id_env_filter, "out", id_ladder, "cutoff", blue);
        add_wire(&mut state, id_lfo_bass, "out", id_wt, "morph", blue);

        // Lead/Pad chain -> Mixer:in2
        add_wire(&mut state, id_seq, "midi_synth_1", id_poly, "in", red);
        add_wire(&mut state, id_poly, "out", id_chorus, "in", green);
        add_wire(&mut state, id_chorus, "out", id_reverb, "in", green);
        add_wire(&mut state, id_reverb, "out", id_mixer, "in2", green);

        // Master chain
        add_wire(&mut state, id_mixer, "out", id_comp, "in_signal", green);
        add_wire(&mut state, id_comp, "out", id_limiter, "in", green);
        add_wire(&mut state, id_limiter, "out", id_vis, "in", green);
        add_wire(&mut state, id_vis, "out", id_out, "in", green);

        // --- EXPORT ---
        // Write via serde_json::Value to get sorted keys (matching check_json_fmt.py)
        let value: serde_json::Value = serde_json::to_value(&state).unwrap();
        let json = serde_json::to_string_pretty(&value).unwrap();
        let path = presets_dir.join("eurorack_vibes.json");
        let mut file = File::create(&path).unwrap();
        file.write_all(json.as_bytes()).unwrap();
        file.write_all(b"\n").unwrap();

        let roundtrip_str = std::fs::read_to_string(&path).unwrap();
        let roundtrip = TonaRackState::from_json_with_registry(&roundtrip_str, &registry)
            .expect("Generated Eurorack Vibes preset must deserialize via ModuleRegistry");
        assert_eq!(roundtrip.nodes.len(), state.nodes.len());

        // Verify the generated file exists and is not empty
        let metadata = std::fs::metadata(&path).expect("Generated preset file should exist");
        assert!(
            metadata.len() > 0,
            "Generated preset file should not be empty"
        );
    }
}
