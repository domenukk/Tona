#![cfg(feature = "all_modules")]

mod harness;

use harness::TestHarness;
use tonband::{graph::GraphNode, modules::*};

// A helper to run a basic DSP test on a node
fn test_node_basic<N: GraphNode>(node: &mut N) {
    let mut harness = TestHarness::new().with_channels(2);

    // Fill with a sine wave
    let mut buf_data = vec![0.0; 1024]; // 512 frames * 2 channels
    for i in 0..512 {
        let val = (i as f32 * 0.1).sin();
        buf_data[i * 2] = val;
        buf_data[i * 2 + 1] = val;
    }
    let audio_input = harness.create_audio(&buf_data, 2);

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![audio_input]);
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
        tonband::graph::GraphNode::process_buffer(node, batch, 512, &mut harness.pool, &ctx)
            .into_inner()
    };

    if !outputs.is_empty() {
        let out_data = TestHarness::get_audio_data(&outputs[0]);
        // Ensure it doesn't output NaN
        for &s in &out_data {
            assert!(!s.is_nan(), "Node output NaN!");
        }
    }
}

#[test]
fn test_effects_processor() {
    let mut node = effects_processor::EffectsNode::default();
    test_node_basic(&mut node);
}

#[test]
fn test_frozen_track() {
    let mut node = frozen_track::FrozenTrackNode::default();
    test_node_basic(&mut node);
}

#[test]
fn test_live_looper() {
    let mut node = live_looper::LiveLooperNode::default();
    test_node_basic(&mut node);
}

#[test]
fn test_midi_cc() {
    let mut node = midi_cc::MidiCCNode::default();
    test_node_basic(&mut node);
}

#[test]
fn test_midi_utilities() {
    let mut node = midi_utilities::NoteToFrequencyNode::default();
    test_node_basic(&mut node);
}

#[test]
fn test_mod_effect() {
    let mut node = mod_effect::ModEffectNode::default();
    test_node_basic(&mut node);
}

#[test]
fn test_multiband_compressor() {
    let mut node = multiband_compressor::MultibandCompressorNode::default();
    test_node_basic(&mut node);
}

#[test]
fn test_noise_gate() {
    let mut node = noise_gate::NoiseGateNode::default();
    test_node_basic(&mut node);
}

#[test]
fn test_noise() {
    let mut node = noise::NoiseNode::default();
    test_node_basic(&mut node);
}

#[test]
fn test_oscillator() {
    let mut node = oscillator::OscillatorNode::default();
    test_node_basic(&mut node);
}

#[test]
fn test_output() {
    let mut node = output::OutputNode::default();
    test_node_basic(&mut node);
}

#[test]
fn test_oversample() {
    let mut node = oversample::OversampleNode::new_with_factor(
        Box::new(tonband::modules::amplifier::AmplifierNode::default()),
        oversample::OversampleFactor::X2,
    );
    test_node_basic(&mut node);
}

#[test]
fn test_phaser() {
    let mut node = phaser::PhaserNode::default();
    test_node_basic(&mut node);
}

#[test]
fn test_pitch_shifter() {
    let mut node = pitch_shifter::PitchShifterNode::default();
    test_node_basic(&mut node);
}

#[test]
fn test_spatial_ambisonics() {
    let mut node = spatial::AmbisonicsEncodeNode::default();
    test_node_basic(&mut node);
}

#[test]
fn test_spatial_atmos() {
    let mut node = spatial::AtmosNode::default();
    test_node_basic(&mut node);
}

#[test]
fn test_track_bus() {
    let mut node = track_bus::TrackBusNode::default();
    test_node_basic(&mut node);
}

#[test]
fn test_voice_combiner() {
    let mut node = voice_combiner::VoiceCombinerNode::default();
    test_node_basic(&mut node);
}
