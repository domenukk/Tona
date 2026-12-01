use audio_engine::offline_renderer::OfflineRenderContext;
use tonarack::{
    audio::persistence::{extract_export_data, rehydrate_graph_from_export_data},
    core::module::ModuleRegistry,
    ui::library::Preset,
};

const SAMPLE_RATE: f64 = 44100.0;
const CHANNELS: usize = 2;
const RENDER_TIME_INIT: f64 = 0.1;
const RENDER_TIME_PLAYBACK: f64 = 2.0;
const MIDI_NOTE_C3: u8 = 48;
const MIDI_VELOCITY: f32 = 0.8;
const MIN_EXPECTED_AMP: f32 = 0.0001;
const MAX_EXPECTED_AMP: f32 = 2.0;

#[test]
fn verify_benchmarking_parallel_preset_fidelity() {
    let mut registry = ModuleRegistry::default();
    tonarack::register_default_modules(&mut registry);

    let preset = Preset::BenchmarkingParallel;
    println!("Testing preset: {}", preset.name());
    let state = preset.build_state(&registry);

    // Verify structural validity and required port fulfillment
    match tonarack::ui::library::validate_preset_state(&state, &registry) {
        Ok(()) => println!("Preset validation passed successfully."),
        Err(err) => panic!("Preset validation failed: {err}"),
    }

    // Verify node connectivity specifically for BenchmarkingParallel
    let mut has_sequencer = false;
    let mut has_note_to_freq = false;
    let mut osc_count = 0;
    let mut has_mixer = false;
    let mut has_output = false;
    let mut has_midi = false;

    for node in state.nodes.values() {
        match node.state.module_name() {
            "Universal Sequencer" => has_sequencer = true,
            "Note to Freq" => has_note_to_freq = true,
            "Oscillator" => osc_count += 1,
            "Mixer" => has_mixer = true,
            "Output" => has_output = true,
            "Midi Input" => has_midi = true,
            _ => {}
        }
    }

    assert!(
        has_midi || has_sequencer,
        "Neither Midi Input nor Universal Sequencer node found"
    );
    assert!(has_note_to_freq, "Note to Freq node is missing");
    assert_eq!(osc_count, 10, "Expected exactly 10 Oscillator nodes");
    assert!(has_mixer, "Mixer node is missing");
    assert!(has_output, "Output node is missing");

    let mut context = OfflineRenderContext::new(SAMPLE_RATE, CHANNELS);
    context.state.transport.position = 0.0;
    context.state.transport.position_samples = 0;
    let sender = context.command_sender();

    let export_data = extract_export_data(&state, &registry);
    let Some(master_node) = rehydrate_graph_from_export_data(&export_data, &registry, &sender)
    else {
        panic!("Failed to rehydrate graph for BenchmarkingParallel");
    };

    if let Err(err) = sender.send(tonarack::audio::backend::AudioCommand::SetMasterOutput(
        Some(audio_engine::NodeId(master_node.0)),
    )) {
        panic!("Failed to send SetMasterOutput command: {err:?}");
    }

    // Send custom states
    for (uuid, node_data) in &state.nodes {
        if let Some(node_state) = node_data
            .state
            .as_any()
            .downcast_ref::<audio_engine::modules::mixer::MixerState>()
            && let Err(err) = sender.send(tonarack::audio::backend::AudioCommand::SendNodeMessage(
                audio_engine::NodeId(*uuid),
                audio_engine::graph::GraphMessage::Custom(std::sync::Arc::new(node_state.clone())),
            ))
        {
            panic!("Failed to send MixerState message: {err:?}");
        }
    }

    let mut midi_input_node = None;
    for node in &export_data.nodes {
        if node.module_name == "Midi Input" || node.module_name == "Keyboard Input" {
            midi_input_node = Some(audio_engine::NodeId(node.uuid));
            break;
        }
    }
    // Fallback to Universal Sequencer if no dedicated MIDI input
    if midi_input_node.is_none() {
        for node in &export_data.nodes {
            if node.module_name == "Universal Sequencer" {
                midi_input_node = Some(audio_engine::NodeId(node.uuid));
                break;
            }
        }
    }

    let Some(sequencer_id) = midi_input_node else {
        panic!("No MIDI-capable node found in export data");
    };

    // Let the topology and setup commands be processed
    context.render(RENDER_TIME_INIT, |_| {});

    // Test Playback
    context.state.transport.playing = true;

    let note_on = audio_engine::events::TimedMidiEvent {
        timing: 0,
        event: audio_engine::events::MidiEvent::NoteOn {
            channel: 0,
            note: MIDI_NOTE_C3,
            velocity: MIDI_VELOCITY,
        },
    };

    if let Err(err) = sender.send(tonarack::audio::backend::AudioCommand::SendNodeMessage(
        sequencer_id,
        audio_engine::graph::GraphMessage::MidiEvent(vec![note_on]),
    )) {
        panic!("Failed to send MidiEvent message: {err:?}");
    }

    let playback_samples = context.render(RENDER_TIME_PLAYBACK, |_| {});

    let mut max_playback_val = 0.0f32;
    for &sample in &playback_samples {
        assert!(
            sample.is_finite(),
            "NaN or Infinity found during playback test of BenchmarkingParallel"
        );
        max_playback_val = max_playback_val.max(sample.abs());
    }

    println!("Max playback val: {max_playback_val}");
    assert!(
        max_playback_val > MIN_EXPECTED_AMP,
        "BenchmarkingParallel did not produce any audio during playback! Max val: {max_playback_val}",
    );
    assert!(
        max_playback_val < MAX_EXPECTED_AMP,
        "BenchmarkingParallel is clipping excessively! Max val: {max_playback_val}",
    );
}
