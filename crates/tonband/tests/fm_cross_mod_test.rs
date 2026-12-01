#![cfg(feature = "all_modules")]

use std::vec;

use tonband::{
    events::{MidiEvent, TimedMidiEvent},
    graph::GraphNode,
    modules::fm::FmSynthNode,
};

mod harness;
use harness::TestHarness;

#[test]
fn test_fm_cross_modulation() {
    let mut harness = TestHarness::new()
        .with_sample_rate(44_100.0)
        .with_channels(1); // Mono is easier to analyze
    harness.set_playing(true);

    // 1. Render with cross_mod_depth = 0
    let samples_no_cross = render_two_notes(&mut harness, 0.0);

    // 2. Render with cross_mod_depth = 1.0
    let samples_with_cross = render_two_notes(&mut harness, 1.0);

    // Compare samples. They should be different.
    let mut max_diff = 0.0f32;
    for i in 0..samples_no_cross.len() {
        let diff = (samples_no_cross[i] - samples_with_cross[i]).abs();
        if diff > max_diff {
            max_diff = diff;
        }
    }

    assert!(
        max_diff > 0.01,
        "Cross modulation did not change the sound significantly. Max diff: {max_diff}"
    );
}

fn render_two_notes(harness: &mut TestHarness, cross_mod_depth: f32) -> vec::Vec<f32> {
    let mut fm_node = FmSynthNode::new(16);

    // Configure FM params.
    // Algorithm 6 has all carriers, no internal FM
    fm_node.set_parameter("algo", harness.create_control(6.0));
    fm_node.set_parameter("cross_mod_depth", harness.create_control(cross_mod_depth));

    // Set operator levels
    fm_node.set_parameter("op1_level", harness.create_control(0.5));
    fm_node.set_parameter("op2_level", harness.create_control(0.5));

    // Ensure sustain is high
    fm_node.set_parameter("op1_sustain", harness.create_control(1.0));
    fm_node.set_parameter("op2_sustain", harness.create_control(1.0));
    fm_node.set_parameter("op1_decay", harness.create_control(0.0));
    fm_node.set_parameter("op2_decay", harness.create_control(0.0));

    // Trigger Note 60 on Channel 0
    let mut midi_buf = harness.create_midi();
    midi_buf.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 1.0,
        },
    });

    // Trigger Note 67 on Channel 1 at the same time
    midi_buf.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 1,
            note: 67,
            velocity: 1.0,
        },
    });

    let mut samples = vec::Vec::new();
    let frames = 512;
    let num_blocks = 10;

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

        samples.extend_from_slice(&block_samples);
    }

    samples
}
