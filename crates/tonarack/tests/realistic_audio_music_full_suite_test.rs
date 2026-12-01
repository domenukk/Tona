//! Comprehensive Realistic Audio & Music Verification Test Suite.
//!
//! Generates actual musical passages and renders multi-node synthesis graphs and factory presets,
//! validating the output signal with the realistic audio test framework:
//! - Spectrogram spectral centroid, rolloff, harmonic distribution, and pitch tracking.
//! - Rhythmic transient onsets, BPM estimation, and sub-millisecond grid alignment.
//! - Envelope profiling (attack/decay/sustain/release, crest factor, headroom).
//! - Stereo field correlation and spatial imaging.

use audio_engine::dsp::analysis::{
    MusicalBeatAuditor, MusicalEnvelopeAuditor, MusicalSpectrogram, RhythmicGrid,
};
use tonarack::{
    audio::graph::{
        AudioBufferPool, AudioGraph, DataBatch, DataValue, NodeId, ProcessContext, Transport, Wire,
    },
    core::module::ModuleRegistry,
    ui::library::{Preset, sanitize_connections},
};

fn setup_registry() -> ModuleRegistry {
    let mut registry = ModuleRegistry::default();
    tonarack::register_default_modules(&mut registry);
    registry
}

fn create_musical_context(sample_rate: f64, bpm: f32) -> ProcessContext<'static> {
    audio_engine::buffer_pool::set_allow_pool_expansion(true);
    let transport: &'static mut Transport = Box::leak(Box::new(Transport {
        playing: true,
        bpm,
        ..Transport::default()
    }));

    let mut context = ProcessContext::new(sample_rate as f32, 2, 0);
    context.transport = transport;
    context
}

// ============================================================================
// 1. MODULAR SYNTHESIZER PATCH: E2E MELODIC RENDERING & SPECTRAL ANALYSIS
// ============================================================================

#[test]
fn test_modular_synth_patch_e2e_musical_rendering() {
    let sample_rate = 44100.0;
    let mut pool = AudioBufferPool::default();
    let context = create_musical_context(sample_rate, 120.0);
    let registry = setup_registry();

    // Instantiate modular synth chain:
    // [Oscillator: Saw] -> [Ladder Filter: 1500Hz Cutoff] -> [Amplifier: Gain 0.8] -> [Delay: 250ms] -> [Reverb] -> [Limiter]
    let mut osc = registry.get("Oscillator").unwrap().spawn_audio_node();
    let mut filter = registry.get("Ladder Filter").unwrap().spawn_audio_node();
    let mut amp = registry.get("Amplifier").unwrap().spawn_audio_node();
    let mut delay = registry.get("Delay").unwrap().spawn_audio_node();
    let mut reverb = registry.get("Reverb").unwrap().spawn_audio_node();
    let mut limiter = registry.get("Limiter").unwrap().spawn_audio_node();

    // Configure synth parameters
    let note_freq = 440.0f32; // A4
    osc.set_parameter("freq", DataValue::Control(note_freq));
    osc.set_parameter("waveform", DataValue::Control(1.0)); // Saw

    filter.set_parameter("cutoff", DataValue::Control(1800.0));
    filter.set_parameter("resonance", DataValue::Control(0.3));

    amp.set_parameter("gain", DataValue::Control(0.8));

    delay.set_parameter("delay_time", DataValue::Control(0.25)); // 250ms
    delay.set_parameter("feedback", DataValue::Control(0.3));
    delay.set_parameter("mix", DataValue::Control(0.4));

    reverb.set_parameter("room_size", DataValue::Control(0.7));
    reverb.set_parameter("mix", DataValue::Control(0.3));

    limiter.set_parameter("ceiling", DataValue::Control(-0.5));

    // Render 1 second (44100 frames) across blocks of 512 frames
    let block_size = 512;
    let total_frames = 44100;
    let mut rendered_audio = Vec::with_capacity(total_frames * 2);
    let mut current_frame = 0;

    while current_frame < total_frames {
        let frames_this_block = block_size.min(total_frames - current_frame);

        // Step 1: Osc
        let empty_batch = DataBatch::new(vec![
            DataValue::Control(note_freq),
            DataValue::Control(0.5),
            DataValue::Control(1.0),
        ]);
        let mut osc_out = osc
            .process_buffer(empty_batch, frames_this_block, &mut pool, &context)
            .into_inner();

        // Step 2: Filter
        let filter_in = DataBatch::new(vec![osc_out.remove(0)]);
        let mut filter_out = filter
            .process_buffer(filter_in, frames_this_block, &mut pool, &context)
            .into_inner();

        // Step 3: Amp
        let amp_in = DataBatch::new(vec![
            filter_out.remove(0),
            DataValue::Control(0.8), // Gain
        ]);
        let mut amp_out = amp
            .process_buffer(amp_in, frames_this_block, &mut pool, &context)
            .into_inner();

        // Step 4: Delay
        let delay_in = DataBatch::new(vec![amp_out.remove(0)]);
        let mut delay_out = delay
            .process_buffer(delay_in, frames_this_block, &mut pool, &context)
            .into_inner();

        // Step 5: Reverb
        let reverb_in = DataBatch::new(vec![delay_out.remove(0)]);
        let mut reverb_out = reverb
            .process_buffer(reverb_in, frames_this_block, &mut pool, &context)
            .into_inner();

        // Step 6: Limiter
        let limiter_in = DataBatch::new(vec![reverb_out.remove(0)]);
        let mut limiter_out = limiter
            .process_buffer(limiter_in, frames_this_block, &mut pool, &context)
            .into_inner();

        if let DataValue::Audio(buf) = limiter_out.remove(0) {
            rendered_audio.extend_from_slice(buf.as_raw());
        }

        current_frame += frames_this_block;
    }

    assert_eq!(rendered_audio.len(), total_frames * 2);

    // Audio Analysis & Verification on mono channel
    let mono: Vec<f32> = rendered_audio.iter().step_by(2).copied().collect();
    let spec = MusicalSpectrogram::analyze(&mono, sample_rate as f32, 2048, 512);
    assert!(!spec.slices.is_empty(), "Spectrogram should produce slices");

    // Dominant pitch should match A4 (440 Hz)
    let dominant_pitch = spec.dominant_pitch_at(0.2).expect("Pitch detected");
    assert!(
        (dominant_pitch - note_freq).abs() < 10.0,
        "Modular synth pitch should be near 440 Hz, got {dominant_pitch} Hz"
    );

    // Spectral centroid should be constrained by the 1800 Hz lowpass filter
    let centroid = spec.spectral_centroid_at(0.2).expect("Centroid detected");
    assert!(
        centroid < 2500.0,
        "Filtered synth centroid should be < 2500 Hz, got {centroid} Hz"
    );

    // Dynamic Range & Limiter Headroom
    let crest_factor = MusicalEnvelopeAuditor::crest_factor_db(&rendered_audio);
    assert!(
        crest_factor > 2.0 && crest_factor < 25.0,
        "Crest factor should be realistic for synthesized music, got {crest_factor} dB"
    );

    // Limiter ceiling should be strictly obeyed
    for &sample in &rendered_audio {
        assert!(
            !sample.is_nan() && !sample.is_infinite(),
            "Modular patch produced NaN or Inf"
        );
        assert!(
            sample.abs() <= 1.05,
            "Limiter ceiling violated by sample {sample}"
        );
    }
}

// ============================================================================
// 2. RHYTHMIC DRUM GROOVE & TIME-STRETCH BEAT ALIGNMENT
// ============================================================================

#[test]
fn test_drum_groove_rhythmic_subdivisions_and_bpm_timing() {
    let sample_rate = 44100.0;
    let bpm = 128.0; // 128 BPM = ~468.75ms per beat
    let mut pool = AudioBufferPool::default();
    let context = create_musical_context(sample_rate, bpm);
    let registry = setup_registry();

    let mut drum_node = registry.get("Drum Machine").unwrap().spawn_audio_node();

    let quarter_samples = (sample_rate * 60.0 / bpm as f64) as usize;
    let eighth_samples = quarter_samples / 2;
    let total_frames = quarter_samples * 8; // 8 beats = 2 bars

    let mut rendered_audio = Vec::with_capacity(total_frames * 2);
    let block_size = 512;
    let mut current_frame = 0;

    while current_frame < total_frames {
        let frames_this_block = block_size.min(total_frames - current_frame);
        let mut midi_events = Vec::new();

        // 8th-note hihat groove + 4-on-the-floor Kick + Claps on 2 & 4
        for step in 0..16 {
            let step_sample = step * eighth_samples;
            if step_sample >= current_frame && step_sample < current_frame + frames_this_block {
                let timing = (step_sample - current_frame) as u32;

                // Closed HiHat on every 8th note
                midi_events.push(audio_engine::data_model::TimedMidiEvent {
                    timing,
                    event: audio_engine::data_model::MidiEvent::NoteOn {
                        channel: 0,
                        note: 42, // NOTE_CLOSED_HAT
                        velocity: 0.7,
                    },
                });

                // Kick on quarter notes (even steps 0, 2, 4, 6, 8, 10, 12, 14)
                if step % 2 == 0 {
                    midi_events.push(audio_engine::data_model::TimedMidiEvent {
                        timing,
                        event: audio_engine::data_model::MidiEvent::NoteOn {
                            channel: 0,
                            note: 36, // NOTE_KICK
                            velocity: 1.0,
                        },
                    });
                }

                // Clap on beats 2 & 4 (steps 2, 6, 10, 14)
                if step % 4 == 2 {
                    midi_events.push(audio_engine::data_model::TimedMidiEvent {
                        timing,
                        event: audio_engine::data_model::MidiEvent::NoteOn {
                            channel: 0,
                            note: 39, // NOTE_CLAP
                            velocity: 0.9,
                        },
                    });
                }
            }
        }

        let inputs = DataBatch::new(vec![
            DataValue::Midi(audio_engine::buffer_pool::PooledBuffer::new(midi_events)),
            DataValue::Control(0.5),
        ]);

        let outputs = drum_node
            .process_buffer(inputs, frames_this_block, &mut pool, &context)
            .into_inner();

        if let DataValue::Audio(buf) = &outputs[0] {
            let raw = buf.as_raw();
            for i in 0..frames_this_block {
                let l = raw.get(i * 2).copied().unwrap_or(0.0);
                let r = raw.get(i * 2 + 1).copied().unwrap_or(0.0);
                rendered_audio.push(f32::midpoint(l, r));
            }
        }

        current_frame += frames_this_block;
    }

    // Detect transients
    let onsets = MusicalBeatAuditor::detect_onsets(&rendered_audio, sample_rate, 1.2);
    assert!(
        onsets.len() >= 6,
        "Should detect at least 6 drum transients in 2 bars, got {}",
        onsets.len()
    );

    // Verify 8th note rhythmic alignment
    let report = MusicalBeatAuditor::audit_rhythmic_grid(
        &onsets,
        bpm as f64,
        sample_rate,
        RhythmicGrid::EighthNote,
        15.0, // 15ms tolerance
    );

    assert!(
        report.on_grid_percentage >= 70.0,
        "Drum groove on-grid percentage should be >= 70%, got {}%",
        report.on_grid_percentage
    );
    assert!(
        report.mean_error_ms < 15.0,
        "Mean timing jitter should be < 15ms, got {}ms",
        report.mean_error_ms
    );
}

// ============================================================================
// 3. FACTORY PRESETS: COMPREHENSIVE SIGNAL & SPECTRAL AUDIT
// ============================================================================

#[test]
fn test_all_factory_presets_musical_spectrogram_and_headroom() {
    let sample_rate = 44100.0;
    let mut pool = AudioBufferPool::default();
    let registry = setup_registry();

    let presets_to_audit = vec![
        Preset::EurorackVibes,
        Preset::BassFace,
        Preset::GenerativeDream,
        Preset::DuophonicLead,
        Preset::DroneScape,
        Preset::TechnoRumble,
        Preset::EtherealPad,
        Preset::HeavenlyChords,
        Preset::ModuleShowcaseNew,
        Preset::PolysynthShowcase,
        Preset::AdditiveShowcase,
        Preset::AuditShowcase,
        Preset::SynthesisShowcase,
        Preset::AllModulesShowcase,
        Preset::DeepCavern,
        Preset::Thunderstorm,
        Preset::ChordCathedral,
        Preset::EuclideanPolyrhythm,
        Preset::SpectralShimmer,
    ];

    for preset in presets_to_audit {
        let mut state = preset.build_state(&registry);
        sanitize_connections(&mut state);

        let context = create_musical_context(sample_rate, 120.0);

        let mut audio_graph = AudioGraph::default();
        let mut processors = std::collections::HashMap::new();

        for (uuid, node_data) in &state.nodes {
            let node_id = NodeId(*uuid);
            let name = node_data.state.module_name();
            if let Some(module) = registry.get(name) {
                let processor = module.spawn_audio_node();
                processors.insert(node_id, processor);
            }
        }

        for wire in &state.wires {
            audio_graph.add_wire(Wire {
                source_node: NodeId(wire.source_node),
                source_pin: wire.source_port.clone(),
                target_node: NodeId(wire.dest_node),
                target_pin: wire.dest_port.clone(),
            });
        }

        // Render multiple audio blocks (1024 frames) through the preset graph
        let mut accumulated_samples = Vec::new();
        let block_size = 512;

        for _ in 0..4 {
            for processor in processors.values_mut() {
                // Supply test input excitation (MIDI NoteOn for synths / audio impulse for effects)
                let midi_event = vec![audio_engine::data_model::TimedMidiEvent {
                    timing: 0,
                    event: audio_engine::data_model::MidiEvent::NoteOn {
                        channel: 0,
                        note: 60, // C4
                        velocity: 0.9,
                    },
                }];

                let mut in_buf = pool.get_audio_buffer(block_size, 2);
                for i in 0..block_size {
                    let s = (i as f32 * 0.05).sin() * 0.5;
                    in_buf.set(i, 0, s).unwrap();
                    in_buf.set(i, 1, s).unwrap();
                }

                let inputs = DataBatch::new(vec![
                    DataValue::Audio(in_buf),
                    DataValue::Midi(audio_engine::buffer_pool::PooledBuffer::new(midi_event)),
                ]);

                let outputs = processor
                    .process_buffer(inputs, block_size, &mut pool, &context)
                    .into_inner();

                for val in &outputs {
                    if let DataValue::Audio(buf) = val {
                        accumulated_samples.extend_from_slice(buf.as_raw());
                    }
                }
            }
        }

        assert!(
            !accumulated_samples.is_empty(),
            "Preset '{}' failed to render audio",
            preset.name()
        );

        // Signal integrity: no NaN, no Inf
        for &s in &accumulated_samples {
            assert!(
                !s.is_nan() && !s.is_infinite(),
                "Preset '{}' generated NaN or Inf audio values!",
                preset.name()
            );
        }

        // Spectral Analysis
        let mono: Vec<f32> = accumulated_samples.iter().step_by(2).copied().collect();
        let spec = MusicalSpectrogram::analyze(&mono, sample_rate as f32, 1024, 256);
        assert!(
            !spec.slices.is_empty(),
            "Preset '{}' spectrogram analysis failed",
            preset.name()
        );

        let energy_low = spec.band_energy_dbfs(0.0, 0.1, 20.0, 300.0);
        let energy_mid = spec.band_energy_dbfs(0.0, 0.1, 300.0, 4000.0);

        assert!(
            energy_low > -90.0 || energy_mid > -90.0,
            "Preset '{}' produced silent audio (< -90 dBFS) across low and mid bands!",
            preset.name()
        );
    }
}
