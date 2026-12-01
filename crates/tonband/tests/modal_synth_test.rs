#![cfg(feature = "all_modules")]
mod harness;

use harness::TestHarness;
use tonband::{
    graph::{DataBatch, DataValue, GraphNode},
    modules::modal_synth::ModalSynthNode,
};

const SAMPLE_RATE: f32 = 44_100.0;

#[test]
fn test_modal_synth_impulse_produces_tail() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(2);

    let mut node = ModalSynthNode::default();
    node.set_parameter("material", harness.create_control(0.0)); // Metal
    node.set_parameter("damping", harness.create_control(0.7));
    node.set_parameter("mix", harness.create_control(1.0));
    node.set_parameter("freq", harness.create_control(440.0));

    let frames = 4096;
    let mut input_data = vec![0.0f32; frames * 2];
    input_data[0] = 1.0;
    input_data[1] = 1.0;

    let inputs = vec![harness.create_audio(&input_data, 2)];
    let outputs = harness.process(&mut node, inputs, frames);

    let out_data = TestHarness::get_audio_data(&outputs[0]);
    let max_amp = out_data.iter().fold(0.0f32, |a, &s| a.max(s.abs()));
    assert!(
        max_amp > 1e-4,
        "Modal synth should produce sound on impulse, max_amp: {max_amp}"
    );
}

#[test]
fn test_modal_synth_midi_note_on_produces_sound() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(2);

    let mut node = ModalSynthNode::default();
    node.set_parameter("mix", harness.create_control(1.0));
    node.set_parameter("damping", harness.create_control(0.8));

    let frames = 512;

    // Send MIDI NoteOn via process_buffer.
    let audio_in = harness.create_audio(&vec![0.0; frames * 2], 2);
    let midi_events = vec![tonband::events::TimedMidiEvent {
        timing: 0,
        event: tonband::events::MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 1.0,
        },
    }];
    let midi_value = DataValue::Midi(tonband::buffer_pool::PooledBuffer::new(midi_events));

    let batch = DataBatch::new(vec![audio_in, midi_value]);
    let ctx = tonband::graph::ProcessContext {
        active_take: None,
        budget_start_time: None,
        precision: tonband::graph::context::ProcessingPrecision::F32,
        sample_rate: harness.sample_rate,
        transport: &harness.transport,
        delta_time: harness.delta_time,
        channels: harness.channels,
        node_id: tonband::graph::NodeId::default(),
        status_queue: None,
        ipc_status_queue: None,
        auto_bypass_active: false,
        budget_micros: u64::MAX,
        hardware_input: None,
        param_slices: &tonband::graph::context::EMPTY_PARAM_SLICES,
        parameters: &[],
        parameter_registry: &[],
        visualizer_config: tonband::graph::context::VisualizerConfig::default(),
        realtime_safety_checks: false,
        subsystem_mask: tonband::graph::RenderSubsystemMask::LIVE_ALL,
    };
    let outputs = node
        .process_buffer(batch, frames, &mut harness.pool, &ctx)
        .into_inner();
    let out_data = TestHarness::get_audio_data(&outputs[0]);
    let max_amp = out_data.iter().fold(0.0f32, |a, &s| a.max(s.abs()));
    assert!(
        max_amp > 0.0,
        "ModalSynth should produce sound after MIDI NoteOn. Max amp: {max_amp}"
    );
}

#[test]
fn test_modal_synth_silence_in_silence_out() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = ModalSynthNode::default();
    node.set_parameter("mix", harness.create_control(1.0));

    let frames = 256;
    let input_data = vec![0.0f32; frames];

    let inputs = vec![harness.create_audio(&input_data, 1)];
    let outputs = harness.process(&mut node, inputs, frames);
    let out_data = TestHarness::get_audio_data(&outputs[0]);
    for (i, &val) in out_data.iter().enumerate() {
        assert!(
            val.abs() < 1e-6,
            "Silence in → silence out, got {val} at {i}"
        );
    }
}

#[test]
fn test_modal_synth_material_metal_vs_wood() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let frames = 4096;
    let mut input_data = vec![0.0f32; frames];
    input_data[0] = 1.0;

    // Metal
    let mut node_metal = ModalSynthNode::default();
    node_metal.set_parameter("material", harness.create_control(0.0));
    node_metal.set_parameter("mix", harness.create_control(1.0));
    let metal_audio = harness.create_audio(&input_data, 1);
    let out_metal = harness.process(&mut node_metal, vec![metal_audio], frames);
    let data_metal = TestHarness::get_audio_data(&out_metal[0]);

    // Wood
    let mut node_wood = ModalSynthNode::default();
    node_wood.set_parameter("material", harness.create_control(1.0));
    node_wood.set_parameter("mix", harness.create_control(1.0));
    let wood_audio = harness.create_audio(&input_data, 1);
    let out_wood = harness.process(&mut node_wood, vec![wood_audio], frames);
    let data_wood = TestHarness::get_audio_data(&out_wood[0]);

    let diff: f32 = data_metal
        .iter()
        .zip(data_wood.iter())
        .map(|(a, b)| (a - b).abs())
        .sum();
    assert!(
        diff > 1e-3,
        "Metal and wood should sound different, diff: {diff}"
    );
}

#[test]
fn test_modal_synth_brightness_effect() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let frames = 4096;
    let mut input_data = vec![0.0f32; frames];
    input_data[0] = 1.0;

    let mut node_dark = ModalSynthNode::default();
    node_dark.set_parameter("brightness", harness.create_control(0.0));
    node_dark.set_parameter("mix", harness.create_control(1.0));
    let dark_audio = harness.create_audio(&input_data, 1);
    let out_dark = harness.process(&mut node_dark, vec![dark_audio], frames);
    let data_dark = TestHarness::get_audio_data(&out_dark[0]);

    let mut node_bright = ModalSynthNode::default();
    node_bright.set_parameter("brightness", harness.create_control(1.0));
    node_bright.set_parameter("mix", harness.create_control(1.0));
    let bright_audio = harness.create_audio(&input_data, 1);
    let out_bright = harness.process(&mut node_bright, vec![bright_audio], frames);
    let data_bright = TestHarness::get_audio_data(&out_bright[0]);

    let differs = data_dark
        .iter()
        .zip(data_bright.iter())
        .any(|(a, b)| (a - b).abs() > 1e-6);
    assert!(differs, "Brightness should affect the output");
}

#[test]
fn test_modal_synth_output_always_finite() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(2);

    let mut node = ModalSynthNode::default();
    node.set_parameter("damping", harness.create_control(0.99));
    node.set_parameter("mix", harness.create_control(1.0));

    // Process multiple blocks.
    for block in 0..5 {
        let frames = 1024;
        let mut input_data = vec![0.0f32; frames * 2];
        if block == 0 {
            input_data[0] = 1.0;
            input_data[1] = 1.0;
        }
        let inputs = vec![harness.create_audio(&input_data, 2)];
        let outputs = harness.process(&mut node, inputs, frames);
        let data = TestHarness::get_audio_data(&outputs[0]);
        for (i, &s) in data.iter().enumerate() {
            assert!(s.is_finite(), "Block {block} sample {i} is not finite: {s}");
        }
    }
}

#[test]
fn test_modal_synth_dry_wet_mix() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = ModalSynthNode::default();
    node.set_parameter("mix", harness.create_control(0.0)); // All dry

    let frames = 256;
    let input_data: Vec<f32> = (0..frames).map(|i| (i as f32 * 0.1).sin() * 0.5).collect();

    let inputs = vec![harness.create_audio(&input_data, 1)];
    let outputs = harness.process(&mut node, inputs, frames);
    let data = TestHarness::get_audio_data(&outputs[0]);

    for (i, (&out, &inp)) in data.iter().zip(input_data.iter()).enumerate() {
        assert!(
            (out - inp).abs() < 1e-5,
            "Mix=0 should produce dry signal at {i}: got {out}, expected {inp}"
        );
    }
}

#[test]
fn test_modal_synth_all_materials_produce_sound() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    for mat_val in 0..4 {
        let mut node = ModalSynthNode::default();
        node.set_parameter("material", harness.create_control(mat_val as f32));
        node.set_parameter("mix", harness.create_control(1.0));

        let frames = 2048;
        let mut input_data = vec![0.0f32; frames];
        input_data[0] = 1.0;

        let inputs = vec![harness.create_audio(&input_data, 1)];
        let outputs = harness.process(&mut node, inputs, frames);
        let data = TestHarness::get_audio_data(&outputs[0]);
        let max_amp = data.iter().fold(0.0f32, |a, &s| a.max(s.abs()));

        assert!(
            max_amp > 1e-4,
            "Material {mat_val} should produce sound, max_amp: {max_amp}"
        );
    }
}
