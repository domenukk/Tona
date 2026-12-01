use audio_engine::offline_renderer::OfflineRenderContext;
use serde::Deserialize;
use tonarack::{
    audio::persistence::{extract_export_data, rehydrate_graph_from_export_data},
    core::module::ModuleRegistry,
    ui::library::Preset,
};

#[derive(Debug, Deserialize)]
struct AnalyzeAudioReport {
    defects: Vec<String>,
    advisories: Vec<String>,
    top_octave_excess_db: Option<f64>,
    hf_spur_count: Option<usize>,
}

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct LegacyAudioToMidiState {
    threshold: f32,
    min_freq: f32,
    max_freq: f32,
}

#[typetag::serde(name = "Audio To Midi")]
impl audio_engine::data_model::NodeState for LegacyAudioToMidiState {
    fn as_any(&self) -> &dyn core::any::Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn core::any::Any {
        self
    }

    fn clone_box(&self) -> Box<dyn audio_engine::data_model::NodeState> {
        Box::new(self.clone())
    }

    fn module_name(&self) -> &'static str {
        "Audio To Midi"
    }

    fn parameter_index(&self, _name: &str) -> Option<u32> {
        None
    }

    fn as_raw(&self) -> *const core::ffi::c_void {
        core::ptr::from_ref::<Self>(self).cast::<core::ffi::c_void>()
    }

    fn as_raw_mut(&mut self) -> *mut core::ffi::c_void {
        core::ptr::from_mut::<Self>(self).cast::<core::ffi::c_void>()
    }
}

#[test]
fn test_preset_audio_fidelity() {
    let mut registry = ModuleRegistry::default();
    tonarack::register_default_modules(&mut registry);

    for &preset in Preset::ALL_PRESETS {
        if preset == Preset::Empty {
            continue;
        }
        println!("Testing preset: {}", preset.name());
        let state = preset.build_state(&registry);
        if state.nodes.is_empty() {
            println!("Skipping state-only preset: {}", preset.name());
            continue;
        }
        let mut context = OfflineRenderContext::new(44100.0, 2);
        // Explicitly seed the transport position so automation starts at 0.0
        context.state.transport.position = 0.0;
        context.state.transport.position_samples = 0;
        let sender = context.command_sender();

        let export_data = extract_export_data(&state, &registry);
        let master_node = rehydrate_graph_from_export_data(&export_data, &registry, &sender);
        assert!(
            master_node.is_some(),
            "Preset '{}' failed to compile topology or find Output node!",
            preset.name()
        );

        sender
            .send(tonarack::audio::backend::AudioCommand::SetMasterOutput(
                master_node.map(|id| audio_engine::NodeId(id.0)),
            ))
            .unwrap();

        // Send custom states in deterministic UUID order because extract_export_data doesn't capture them
        let mut sorted_nodes: Vec<_> = state.nodes.iter().collect();
        sorted_nodes.sort_by_key(|(uuid, _)| *uuid);
        for (uuid, node_data) in sorted_nodes {
            macro_rules! try_send_state {
                ($t:ty, $name:expr) => {
                    if let Some(node_state) = node_data.state.as_any().downcast_ref::<$t>() {
                        sender
                            .send(tonarack::audio::backend::AudioCommand::SendNodeMessage(
                                audio_engine::NodeId(*uuid),
                                audio_engine::graph::GraphMessage::Custom(std::sync::Arc::new(
                                    node_state.clone(),
                                )),
                            ))
                            .unwrap();
                    }
                };
            }

            try_send_state!(audio_engine::modules::mixer::MixerState, "MixerState");
            try_send_state!(audio_engine::data_model::SequencerState, "SequencerState");
            try_send_state!(
                audio_engine::modules::drum_machine::DrumMachineState,
                "DrumMachineState"
            );
            try_send_state!(audio_engine::modules::synth::SynthState, "SynthState");
            try_send_state!(audio_engine::modules::WavetableState, "WavetableState");
            try_send_state!(
                audio_engine::modules::poly_synth::PolySynthState,
                "PolySynthState"
            );
            try_send_state!(audio_engine::modules::sampler::SamplerState, "SamplerState");
            try_send_state!(
                audio_engine::modules::live_looper::LiveLooperState,
                "LiveLooperState"
            );
        }

        let mut midi_input_node = None;
        for node in &export_data.nodes {
            if node.module_name == "Midi Input" || node.module_name == "Keyboard Input" {
                midi_input_node = Some(audio_engine::NodeId(node.uuid));
                break;
            }
        }

        // Fallback: If there's no MIDI input, just send the test notes directly to an instrument
        if midi_input_node.is_none() {
            for node in &export_data.nodes {
                if matches!(
                    node.module_name.as_str(),
                    "Poly Synth"
                        | "Synth"
                        | "SynthState"
                        | "Sampler"
                        | "Granular Sampler"
                        | "Drum Machine"
                        | "FM"
                        | "Note to Freq"
                        | "Wavetable"
                        | "Additive"
                ) {
                    midi_input_node = Some(audio_engine::NodeId(node.uuid));
                    break;
                }
            }
        }

        // Let the topology and setup commands be processed
        context.render(0.1, |_| {});

        // Test Silence
        context.state.transport.playing = false;
        let silence_samples = context.render(0.1, |_| {});

        let mut max_silence_val = 0.0f32;
        for &sample in &silence_samples {
            assert!(
                sample.is_finite(),
                "NaN or Infinity found during silence test of {}",
                preset.name()
            );
            max_silence_val = max_silence_val.max(sample.abs());
        }

        // List of presets that are expected to keep playing indefinitely (drones, generative patches without transport sync)
        let is_drone = preset.name().contains("Showcase")
            || matches!(
                preset,
                Preset::DroneScape
                    | Preset::GenerativeDream
                    | Preset::CaveSoundscape
                    | Preset::NoiseIndustrial
                    | Preset::EtherealPad
                    | Preset::EurorackVibes
                    | Preset::TechnoRumble
                    | Preset::GlitchGarden
                    | Preset::TonbandTapeSaturated
                    | Preset::Benchmarking
                    | Preset::BenchmarkingParallel
                    | Preset::BundledInstruments
                    | Preset::PremiumInstruments
                    | Preset::EffectsExtended
                    | Preset::DuophonicLead
                    | Preset::HeavenlyChords
                    | Preset::LightRain
                    | Preset::Thunderstorm
                    | Preset::HowlingWinds
                    | Preset::ChordCathedral // Reverb + Chorus chain has >5s decay tail
                    | Preset::DeepCavern // Delay + Reverb on deep bass has >5s decay tail
                    | Preset::EuclideanPolyrhythm // Euclidean Sequencers generate triggers autonomously; validated by profiling
                    | Preset::PhysicalResonance // Waveguide + Resonator + Delay + Reverb has long resonance tail
                    | Preset::RobotVoice // Vocoder + Reverb chain
                    | Preset::SpectralShimmer // Spectral + Chorus + Reverb chain
                    | Preset::LivePerformance // LiveLooper sustains audio
            );

        // Assert it's complete silence (allow tiny float fuzz for some presets that might have noise floor from effects, but usually should be exactly 0.0)
        if !is_drone {
            assert!(
                max_silence_val < 1e-6,
                "Preset {} produced audio when transport was stopped! Max val: {}",
                preset.name(),
                max_silence_val
            );
        }

        // Test Playback
        context.state.transport.playing = true;

        if let Some(midi_id) = midi_input_node {
            let note_on = audio_engine::events::TimedMidiEvent {
                timing: 0,
                event: audio_engine::events::MidiEvent::NoteOn {
                    channel: 0,
                    note: 48, // C3
                    velocity: 0.8,
                },
            };
            sender
                .send(tonarack::audio::backend::AudioCommand::SendNodeMessage(
                    midi_id,
                    audio_engine::graph::GraphMessage::MidiEvent(vec![note_on]),
                ))
                .unwrap();
        }

        let render_time = if matches!(
            preset,
            Preset::GenerativeDream
                | Preset::CaveSoundscape
                | Preset::GlitchGarden
                | Preset::DroneScape
        ) {
            5.0
        } else {
            2.0
        };

        let playback_samples = context.render(render_time, |_| {});

        let mut max_playback_val = 0.0f32;
        if preset == tonarack::ui::library::Preset::Empty {
            continue;
        }
        for &sample in &playback_samples {
            assert!(
                sample.is_finite(),
                "NaN or Infinity found during playback test of {}",
                preset.name()
            );
            max_playback_val = max_playback_val.max(sample.abs());
        }

        // Verify it doesn't clip excessively
        assert!(
            max_playback_val < 2.0,
            "Preset {} is clipping excessively! Max val: {}",
            preset.name(),
            max_playback_val
        );

        // Every non-empty preset must produce audible output during playback.
        assert!(
            max_playback_val > 0.0001,
            "Preset {} did not produce any audio during playback! Max val: {}",
            preset.name(),
            max_playback_val
        );

        // Test Silence After Playback
        context.state.transport.playing = false;

        // Send NoteOff so envelopes can release
        if let Some(midi_id) = midi_input_node {
            let note_off = audio_engine::events::TimedMidiEvent {
                timing: 0,
                event: audio_engine::events::MidiEvent::NoteOff {
                    channel: 0,
                    note: 48, // C3
                    velocity: 0.0,
                },
            };
            sender
                .send(tonarack::audio::backend::AudioCommand::SendNodeMessage(
                    midi_id,
                    audio_engine::graph::GraphMessage::MidiEvent(vec![note_off]),
                ))
                .unwrap();
        }

        // Render 5 seconds of silence to allow for decay/reverb tails
        context.render(5.0, |_| {});

        // Render another 0.1s to check for complete silence
        let post_decay_samples = context.render(0.1, |_| {});
        let mut max_post_silence_val = 0.0f32;
        for &sample in &post_decay_samples {
            max_post_silence_val = max_post_silence_val.max(sample.abs());
        }

        if !is_drone {
            assert!(
                max_post_silence_val < 1e-5,
                "Preset {} did not decay! Max post-decay val: {}",
                preset.name(),
                max_post_silence_val
            );
        }
    }
}

#[test]
fn test_automation_audio_fidelity() {
    use audio_engine::{
        data_model::{
            AutomationLane, AutomationPoint, CurveType,
            arranger::{AutomationCurve, ParameterId},
        },
        offline_renderer::OfflineRenderContext,
    };
    use tonarack::{
        audio::persistence::{extract_export_data, rehydrate_graph_from_export_data},
        core::module::ModuleRegistry,
    };

    let mut registry = ModuleRegistry::default();
    tonarack::register_default_modules(&mut registry);

    let mut state = tonarack::core::state::TonaRackState::new_default();
    let osc_id = uuid::Uuid::new_v4();
    state.nodes.insert(
        osc_id,
        tonarack::core::state::NodeData {
            name: None,
            state: Box::new(audio_engine::modules::oscillator::OscillatorState::default()),
            position: bevy::math::Vec2::ZERO,
            metadata: tonarack::core::state::NodeMetadata::new(),
            group_id: None,
        },
    );
    let amp_id = uuid::Uuid::new_v4();
    state.nodes.insert(
        amp_id,
        tonarack::core::state::NodeData {
            name: None,
            state: Box::new(audio_engine::modules::amplifier::AmplifierState::default()),
            position: bevy::math::Vec2::ZERO,
            metadata: tonarack::core::state::NodeMetadata::new(),
            group_id: None,
        },
    );
    let output_id = uuid::Uuid::new_v4();
    state.nodes.insert(
        output_id,
        tonarack::core::state::NodeData {
            name: None,
            state: Box::new(audio_engine::modules::output::OutputState::default()),
            position: bevy::math::Vec2::ZERO,
            metadata: tonarack::core::state::NodeMetadata::new(),
            group_id: None,
        },
    );
    state.wires.push(tonarack::core::state::WireData {
        source_node: osc_id,
        source_port: "out".to_string(),
        dest_node: amp_id,
        dest_port: "in_signal".to_string(),
        color: bevy::color::LinearRgba::WHITE,
    });
    state.wires.push(tonarack::core::state::WireData {
        source_node: amp_id,
        source_port: "out".to_string(),
        dest_node: output_id,
        dest_port: "in".to_string(),
        color: bevy::color::LinearRgba::WHITE,
    });

    let mut context = OfflineRenderContext::new(44100.0, 2);
    // Explicitly seed the transport position so automation starts at 0.0
    context.state.transport.position = 0.0;
    context.state.transport.position_samples = 0;
    let sender = context.command_sender();

    let export_data = extract_export_data(&state, &registry);
    let master_node = rehydrate_graph_from_export_data(&export_data, &registry, &sender);

    sender
        .send(audio_engine::commands::AudioCommand::SetMasterOutput(
            master_node.map(|id| audio_engine::NodeId(id.0)),
        ))
        .unwrap();

    let amp_id = audio_engine::NodeId(amp_id);

    let curve = AutomationCurve {
        node_target: amp_id,
        target_param: ParameterId::Custom("pan".into()),
        lane: AutomationLane {
            points: vec![
                AutomationPoint {
                    position_beats: 0.0,
                    value: -1.0, // Hard Left
                    curve: CurveType::Linear,
                },
                AutomationPoint {
                    position_beats: 1.0,
                    value: 1.0, // Hard Right
                    curve: CurveType::Linear,
                },
            ],
            loop_start_idx: None,
            loop_end_idx: None,
        },
    };

    sender
        .send(audio_engine::commands::AudioCommand::UpdateAutomation(
            vec![curve],
        ))
        .unwrap();
    context.state.transport.playing = true;
    context.state.transport.bpm = 120.0;

    // Let the first block process UpdateAutomation and settle near beat 0.0 (pan = -1.0)
    context.render(0.01, |_| {});

    let init_samples = context.render(0.02, |_| {});
    let mut init_left = 0.0f32;
    let mut init_right = 0.0f32;
    for i in (0..init_samples.len()).step_by(2) {
        init_left = init_left.max(init_samples[i].abs());
        init_right = init_right.max(init_samples[i + 1].abs());
    }

    // Render past beat 1.0 (0.5s at 120 BPM)
    context.render(0.55, |_| {});

    let late_samples = context.render(0.05, |_| {});
    let mut late_left = 0.0f32;
    let mut late_right = 0.0f32;
    println!("LATE LENGTH: {}", late_samples.len());
    for i in (0..late_samples.len()).step_by(2) {
        late_left = late_left.max(late_samples[i].abs());
        late_right = late_right.max(late_samples[i + 1].abs());
    }

    println!("init_left={init_left}, init_right={init_right}");
    assert!(
        init_left > init_right * 1.5,
        "Expected Left channel to be louder initially"
    );
    assert!(
        late_right > late_left * 1.5,
        "Expected Right channel to be louder later"
    );

    // Test parameter overriding
    sender
        .send(audio_engine::commands::AudioCommand::SetParameterOverride {
            node_id: amp_id,
            param_name: "pan".into(),
            active: true,
        })
        .unwrap();

    sender
        .send(audio_engine::commands::AudioCommand::UpdateParam(
            amp_id,
            "pan".into(),
            -1.0, // Back to left
        ))
        .unwrap();

    // Let the 5 ms pan smoother slew smoothly from +1.0 (Hard Right) to -1.0 (Hard Left)
    let slew_samples = context.render(0.02, |_| {});
    let mut max_slew_step_l = 0.0f32;
    let mut max_slew_step_r = 0.0f32;
    for i in (2..slew_samples.len()).step_by(2) {
        max_slew_step_l = max_slew_step_l.max((slew_samples[i] - slew_samples[i - 2]).abs());
        max_slew_step_r = max_slew_step_r.max((slew_samples[i + 1] - slew_samples[i - 1]).abs());
    }
    assert!(
        max_slew_step_l < 0.25 && max_slew_step_r < 0.25,
        "Pan override transition must slew smoothly without step clicks (step_l={max_slew_step_l}, step_r={max_slew_step_r})"
    );

    let overridden_samples = context.render(0.1, |_| {});
    let mut over_left = 0.0f32;
    let mut over_right = 0.0f32;
    for i in (0..overridden_samples.len()).step_by(2) {
        over_left = over_left.max(overridden_samples[i].abs());
        over_right = over_right.max(overridden_samples[i + 1].abs());
    }

    println!("over_left={over_left}, over_right={over_right}");
    assert!(
        over_left > over_right * 1.5,
        "Expected Left channel to be louder after parameter override"
    );
}

#[test]
fn test_all_43_presets_audio_analysis_and_dsp_load_benchmark() {
    let mut registry = ModuleRegistry::default();
    tonarack::register_default_modules(&mut registry);

    let target_root = std::env::var_os("CARGO_TARGET_DIR").map_or_else(
        || std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target"),
        std::path::PathBuf::from,
    );
    let wav_dir_buf = target_root.join("tona_presets_wav");
    let wav_dir = wav_dir_buf.as_path();
    std::fs::create_dir_all(wav_dir).expect("Failed to create target/tona_presets_wav");

    println!(
        "\n{:<26} | {:>5} | {:>5} | {:>9} | {:>9} | {:>7} | {:>8} | {:>6} | {:>8} | {:>8} | {:>6}",
        "Preset",
        "Nodes",
        "Wires",
        "Peak dBFS",
        "RMS dBFS",
        "Crest",
        "DC Off",
        "Corr",
        "MaxStep",
        "Avg µs",
        "CPU %"
    );
    println!("{}", "-".repeat(124));

    let block_frames = 1024usize;
    let channels = 2usize;
    let sample_rate = 44100.0f64;
    let budget_us = (block_frames as f64 / sample_rate) * 1_000_000.0; // ~23,219.95 µs
    let total_blocks = 130usize; // ~3.02 seconds at 44.1 kHz

    for &preset in Preset::ALL_PRESETS {
        if preset == Preset::Empty {
            continue;
        }
        let state = preset.build_state(&registry);
        assert!(
            !state.nodes.is_empty(),
            "Preset '{}' has 0 nodes",
            preset.name()
        );

        audio_engine::buffer_pool::clear_global_pool();
        let mut context = OfflineRenderContext::new(sample_rate, channels);
        context.state.transport.playing = true;
        context.state.transport.bpm = 120.0;
        context.state.transport.position = 0.0;
        context.state.transport.position_samples = 0;
        let sender = context.command_sender();

        let export_data = extract_export_data(&state, &registry);
        let master_node = rehydrate_graph_from_export_data(&export_data, &registry, &sender);
        assert!(
            master_node.is_some(),
            "Preset '{}' failed to compile topology",
            preset.name()
        );
        sender
            .send(tonarack::audio::backend::AudioCommand::SetMasterOutput(
                master_node.map(|id| audio_engine::NodeId(id.0)),
            ))
            .unwrap();

        let mut sorted_nodes: Vec<_> = state.nodes.iter().collect();
        sorted_nodes.sort_by_key(|(uuid, _)| *uuid);
        for (uuid, node_data) in sorted_nodes {
            macro_rules! try_send_state {
                ($t:ty) => {
                    if let Some(node_state) = node_data.state.as_any().downcast_ref::<$t>() {
                        sender
                            .send(tonarack::audio::backend::AudioCommand::SendNodeMessage(
                                audio_engine::NodeId(*uuid),
                                audio_engine::graph::GraphMessage::Custom(std::sync::Arc::new(
                                    node_state.clone(),
                                )),
                            ))
                            .unwrap();
                    }
                };
            }
            try_send_state!(audio_engine::modules::mixer::MixerState);
            try_send_state!(audio_engine::data_model::SequencerState);
            try_send_state!(audio_engine::modules::drum_machine::DrumMachineState);
            try_send_state!(audio_engine::modules::synth::SynthState);
            try_send_state!(audio_engine::modules::WavetableState);
            try_send_state!(audio_engine::modules::poly_synth::PolySynthState);
            try_send_state!(audio_engine::modules::sampler::SamplerState);
            try_send_state!(audio_engine::modules::live_looper::LiveLooperState);
            try_send_state!(audio_engine::modules::tonalang::TonalangState);
        }

        // Send a single clean MIDI trigger note to any MIDI-capable input/instrument so non-sequenced synth presets play
        for node in &export_data.nodes {
            if matches!(
                node.module_name.as_str(),
                "Midi Input"
                    | "Keyboard Input"
                    | "Poly Synth"
                    | "Synth"
                    | "Sampler"
                    | "Granular Sampler"
                    | "Drum Machine"
                    | "Note to Freq"
                    | "Wavetable"
                    | "Additive"
                    | "Modal Synth"
                    | "Karplus-Strong"
                    | "Resonator"
                    | "Chordifier"
                    | "Arpeggiator"
                    | "FM"
            ) {
                let note_on = audio_engine::events::TimedMidiEvent {
                    timing: 0,
                    event: audio_engine::events::MidiEvent::NoteOn {
                        channel: 0,
                        note: 60,
                        velocity: 0.78,
                    },
                };
                sender
                    .send(tonarack::audio::backend::AudioCommand::SendNodeMessage(
                        audio_engine::NodeId(node.uuid),
                        audio_engine::graph::GraphMessage::MidiEvent(vec![note_on]),
                    ))
                    .unwrap();
            }
        }

        let rx = sender.receiver();
        let mut chunk = vec![0.0f32; block_frames * channels];
        let mut all_samples = Vec::with_capacity(total_blocks * block_frames * channels);
        let mut block_times_us = Vec::with_capacity(total_blocks);

        for _ in 0..total_blocks {
            chunk.fill(0.0);
            let t0 = std::time::Instant::now();
            context.state.process(&mut chunk, None, &rx);
            let elapsed_us = t0.elapsed().as_secs_f64() * 1_000_000.0;
            block_times_us.push(elapsed_us);
            all_samples.extend_from_slice(&chunk);
        }

        let total_frames = all_samples.len() / 2;
        let mut peak = 0.0f32;
        let mut sum_sq = 0.0f64;
        let mut sum_l = 0.0f64;
        let mut sum_r = 0.0f64;
        let mut sum_lr = 0.0f64;
        let mut sum_l2 = 0.0f64;
        let mut sum_r2 = 0.0f64;
        let mut max_step = 0.0f32;
        let mut prev_l = 0.0f32;
        let mut prev_r = 0.0f32;

        for f in 0..total_frames {
            let l = all_samples[f * 2];
            let r = all_samples[f * 2 + 1];
            assert!(
                l.is_finite() && r.is_finite(),
                "Non-finite sample in preset '{}'",
                preset.name()
            );
            peak = peak.max(l.abs()).max(r.abs());
            let fl = f64::from(l);
            let fr = f64::from(r);
            sum_sq += f64::midpoint(fl * fl, fr * fr);
            sum_l += fl;
            sum_r += fr;
            sum_lr += fl * fr;
            sum_l2 += fl * fl;
            sum_r2 += fr * fr;
            if f > 0 {
                max_step = max_step.max((l - prev_l).abs()).max((r - prev_r).abs());
            }
            prev_l = l;
            prev_r = r;
        }

        let rms = (sum_sq / total_frames as f64).sqrt() as f32;
        let peak_dbfs = if peak > 1e-9 {
            20.0 * peak.log10()
        } else {
            -120.0
        };
        let rms_dbfs = if rms > 1e-9 {
            20.0 * rms.log10()
        } else {
            -120.0
        };
        let crest_db = (peak_dbfs - rms_dbfs).max(0.0);
        let dc_offset = ((sum_l.abs().max(sum_r.abs())) / total_frames as f64) as f32;
        let denom = (sum_l2 * sum_r2).sqrt();
        let corr = if denom > 1e-12 {
            (sum_lr / denom).clamp(-1.0, 1.0)
        } else {
            1.0
        };
        // Skip block 0 command-processing spike when computing steady-state DSP block average
        let avg_us =
            block_times_us[1..].iter().sum::<f64>() / (block_times_us.len() - 1).max(1) as f64;
        let cpu_pct = (avg_us / budget_us) * 100.0;

        let slug = preset.name().to_ascii_lowercase().replace([' ', '/'], "_");
        let wav_path = wav_dir.join(format!("{slug}.wav"));
        let file = std::fs::File::create(&wav_path).expect("Failed to create WAV file");
        let mut writer = audio_engine::io::WavWriter::new(
            file,
            sample_rate as u32,
            channels as u16,
            audio_engine::io::DitherType::None,
            audio_engine::io::BitDepth::Float32,
        )
        .expect("Failed to create WavWriter");
        writer
            .write_samples(&all_samples)
            .expect("Failed to write WAV samples");
        writer.finalize().expect("Failed to finalize WAV");

        println!(
            "{:<26} | {:>5} | {:>5} | {:>8.2}dB | {:>8.2}dB | {:>6.1}dB | {:>8.5} | {:>+6.2} | {:>8.4} | {:>7.1}µs | {:>5.1}%",
            preset.name(),
            state.nodes.len(),
            state.wires.len(),
            peak_dbfs,
            rms_dbfs,
            crest_db,
            dc_offset,
            corr,
            max_step,
            avg_us,
            cpu_pct
        );

        assert!(
            peak > 0.0001,
            "Preset '{}' rendered silence (peak={peak})",
            preset.name()
        );
        assert!(
            peak <= 2.0,
            "Preset '{}' clipped excessively (peak={peak:.3}, {peak_dbfs:.2} dBFS)",
            preset.name()
        );
        assert!(
            dc_offset < 0.25,
            "Preset '{}' has excessive DC offset ({dc_offset:.4})",
            preset.name()
        );

        let script_path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/analyze_audio.py");
        let python_bin = if cfg!(windows) { "python" } else { "python3" };
        let output = std::process::Command::new(python_bin)
            .arg(&script_path)
            .arg(&wav_path)
            .arg("--json")
            .output()
            .expect("Failed to execute scripts/analyze_audio.py");
        let report: AnalyzeAudioReport = serde_json::from_slice(&output.stdout)
            .expect("Failed to parse AnalyzeAudioReport JSON");
        assert!(
            report.defects.is_empty(),
            "Preset '{}' failed audio quality audit (top_octave_excess_db={:?}, hf_spur_count={:?}): defects={:?}, advisories={:?}",
            preset.name(),
            report.top_octave_excess_db,
            report.hf_spur_count,
            report.defects,
            report.advisories
        );
    }
}
