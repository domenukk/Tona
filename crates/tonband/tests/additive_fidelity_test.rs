#![cfg(all(feature = "std", feature = "time-stretch"))]

use tonband::{
    events::{MidiEvent, TimedMidiEvent},
    graph::DataValue,
    modules::additive::AdditiveNode,
};

mod harness;
use harness::TestHarness;

fn count_zero_crossings(data: &[f32], channels: usize) -> usize {
    if data.is_empty() {
        return 0;
    }
    let mut crossings = 0;
    let mut prev = data[0];
    for i in (channels..data.len()).step_by(channels) {
        let current = data[i];
        if ((prev < 0.0 && current >= 0.0) || (prev > 0.0 && current <= 0.0))
            && (prev != 0.0 || current != 0.0)
        {
            crossings += 1;
        }
        prev = current;
    }
    crossings
}

fn calculate_mse(data1: &[f32], data2: &[f32]) -> f32 {
    let len = data1.len().min(data2.len());
    if len == 0 {
        return 0.0;
    }
    let mut sum_sq_diff = 0.0;
    for i in 0..len {
        let diff = data1[i] - data2[i];
        sum_sq_diff += diff * diff;
    }
    sum_sq_diff / len as f32
}

#[test]
fn test_additive_harmonics_and_frequency() {
    let sample_rate = 44_100.0;
    let mut harness = TestHarness::new()
        .with_sample_rate(sample_rate)
        .with_channels(1);

    let mut additive_pure = AdditiveNode::default();
    additive_pure.partials_count = 1.0;
    additive_pure.attack = 0.001; // Fast attack
    additive_pure.release = 0.1;

    let mut additive_complex = AdditiveNode::default();
    additive_complex.partials_count = 10.0;
    additive_complex.attack = 0.001;
    additive_complex.release = 0.1;
    additive_complex.tilt = 1.0;
    additive_complex.recompute_magnitudes();

    // Both get the same note: A4 (440Hz)
    let mut midi_buf_pure = harness.create_midi();
    midi_buf_pure.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 69, // A4
            velocity: 1.0,
        },
    });

    let mut midi_buf_complex = harness.create_midi();
    midi_buf_complex.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 69,
            velocity: 1.0,
        },
    });

    let frames = 44_100; // 1 second of audio

    // AdditiveNode inputs: midi, mix, blur
    let out_pure = {
        let batch = tonband::graph::DataBatch::new(vec![
            DataValue::Midi(midi_buf_pure),
            DataValue::Control(1.0), // mix
            DataValue::Control(0.0), // blur
        ]);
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
            &mut additive_pure,
            batch,
            frames,
            &mut harness.pool,
            &ctx,
        )
        .into_inner()
    };

    let out_complex = {
        let batch = tonband::graph::DataBatch::new(vec![
            DataValue::Midi(midi_buf_complex),
            DataValue::Control(1.0), // mix
            DataValue::Control(0.0), // blur
        ]);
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
            &mut additive_complex,
            batch,
            frames,
            &mut harness.pool,
            &ctx,
        )
        .into_inner()
    };

    let audio_pure = TestHarness::get_audio_data(&out_pure[0]);
    let audio_complex = TestHarness::get_audio_data(&out_complex[0]);

    let zc_pure = count_zero_crossings(&audio_pure, 1);

    // AdditiveNode correctly generates a 440Hz wave, which over 1 second gives ~880 zero crossings.
    assert!(
        zc_pure > 870 && zc_pure < 890,
        "Expected ~880 zero crossings for a 440Hz signal, got {zc_pure}"
    );

    // The complex waveform should differ significantly from the pure sine
    let mse = calculate_mse(&audio_pure, &audio_complex);
    assert!(
        mse > 0.000_001,
        "Expected significant difference between pure sine and complex wave, got MSE: {mse}"
    );
}
