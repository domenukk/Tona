#![cfg(feature = "all_modules")]

use std::vec;

use tonband::{
    events::{MidiEvent, TimedMidiEvent},
    graph::GraphNode,
    modules::fm::FmSynthNode,
    pitch_detection::{DEFAULT_YIN_THRESHOLD, detect_pitch_yin},
};

mod harness;
use harness::TestHarness;

fn get_rms(samples: &[f32]) -> f32 {
    let sum_sq: f32 = samples.iter().map(|&x| x * x).sum();
    if samples.is_empty() {
        0.0
    } else {
        (sum_sq / samples.len() as f32).sqrt()
    }
}

fn play_note_and_get_samples(
    harness: &mut TestHarness,
    note: u8,
    fm_depth: f32,
    ratio_op2: f32,
    algo: f32,
) -> vec::Vec<f32> {
    let mut fm_node = FmSynthNode::new(16);

    // Configure FM params.
    fm_node.set_parameter("algo", harness.create_control(algo));
    fm_node.set_parameter("fm_depth", harness.create_control(fm_depth));
    fm_node.set_parameter("op2_ratio", harness.create_control(ratio_op2));
    fm_node.set_parameter("op1_ratio", harness.create_control(1.0));

    // Ensure all decay/sustain are high so note holds
    fm_node.set_parameter("op1_decay", harness.create_control(1.0));
    fm_node.set_parameter("op1_sustain", harness.create_control(1.0));
    fm_node.set_parameter("op2_decay", harness.create_control(1.0));
    fm_node.set_parameter("op2_sustain", harness.create_control(1.0));

    // Op2 level so it actually modulates
    fm_node.set_parameter("op2_level", harness.create_control(1.0));

    // LFO depth 0 to avoid vibrato changing pitch
    fm_node.set_parameter("lfo_depth", harness.create_control(0.0));

    // Filter fully open
    fm_node.set_parameter("cutoff", harness.create_control(20_000.0));

    // Note On
    let mut midi_buf = harness.create_midi();
    midi_buf.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note,
            velocity: 1.0,
        },
    });

    let mut samples = vec::Vec::new();
    let frames = 512;
    let num_blocks = (44_100.0 * 1.5 / frames as f32) as usize; // 1.5 seconds

    for i in 0..num_blocks {
        let inputs = if i == 0 {
            vec![tonband::graph::DataValue::Midi(
                midi_buf.clone_midi_with_pool(&mut harness.pool),
            )]
        } else {
            vec![tonband::graph::DataValue::Midi(harness.create_midi())]
        };

        let output = {
            let batch = tonband::graph::DataBatch::new(inputs);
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
            tonband::graph::GraphNode::process_buffer(
                &mut fm_node,
                batch,
                frames,
                &mut harness.pool,
                &ctx,
            )
            .into_inner()
        };
        let block_samples = TestHarness::get_audio_data(&output[0]);
        // Interleaved stereo, get left channel
        for i in 0..frames {
            samples.push(block_samples[i * 2]);
        }
    }

    samples
}

#[test]
fn test_fm_fidelity_pitch_and_modulation() {
    let mut harness = TestHarness::new()
        .with_sample_rate(44_100.0)
        .with_channels(2);
    harness.set_playing(true);

    let note = 69; // A4 = 440Hz

    // 1. Pure Sine wave (fm_depth = 0.0)
    let samples_pure = play_note_and_get_samples(&mut harness, note, 0.0, 1.0, 0.0);

    // Analyze the second half to avoid attack envelope
    let pitch_pure = detect_pitch_yin(
        &samples_pure[22050..],
        44_100.0,
        20.0,
        2000.0,
        DEFAULT_YIN_THRESHOLD,
    );

    assert!(pitch_pure.is_some(), "Should detect pitch for pure FM note");
    let detected_freq = pitch_pure.unwrap();
    let expected_freq = 440.0;
    assert!(
        (detected_freq - expected_freq).abs() < 2.0,
        "Expected ~440Hz, got {detected_freq}"
    );

    // 2. Modulated FM wave
    let samples_mod = play_note_and_get_samples(&mut harness, note, 2.0, 2.0, 0.0);

    let mut max_diff = 0.0f32;
    for i in 0..samples_pure.len() {
        let diff = (samples_pure[i] - samples_mod[i]).abs();
        if diff > max_diff {
            max_diff = diff;
        }
    }

    assert!(
        max_diff > 0.1,
        "FM Modulation did not change the sound significantly. Max diff: {max_diff}"
    );

    let rms_mod = get_rms(&samples_mod[22050..]);
    assert!(
        rms_mod > 0.01,
        "Modulated sound is too quiet or silent. RMS: {rms_mod}"
    );
}
