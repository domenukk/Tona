//! Parameter smoothing regression test.
//!
//! Applies rapid parameter step changes to a `SynthNode` and verifies
//! that the internal smoothing prevents step discontinuities in the
//! rendered audio output.

#![cfg(any(feature = "all_modules", feature = "aot-exports"))]

use tonband::{
    events::{MidiEvent, TimedMidiEvent},
    graph::{AudioBufferPool, DataBatch, DataValue, GraphMessage, GraphNode, ProcessContext},
    modules::synth::SynthNode,
};

/// Apply rapid cutoff parameter step changes (200 → 2000 Hz alternating) to a
/// `SynthNode` playing a sustained note and verify that the maximum
/// sample-to-sample discontinuity stays below a threshold.
///
/// This is a direct extension of `knob_smoothing_test.rs` with a tighter loop
/// and more transitions to exercise the `GraphParameterSmoother`.
#[test]
fn test_parameter_smoothing_no_step_artifact() {
    let sample_rate = 48000.0_f32;
    let mut synth = SynthNode::new(8);
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext {
        active_take: None,
        parameters: &[],
        param_slices: &tonband::graph::context::EMPTY_PARAM_SLICES,
        hardware_input: None,
        sample_rate: f64::from(sample_rate),
        channels: 2,
        transport: &tonband::graph::Transport::default(),
        delta_time: 0.0,
        budget_start_time: None,
        visualizer_config: tonband::graph::context::VisualizerConfig::default(),
        realtime_safety_checks: false,
        budget_micros: 0,
        parameter_registry: &[],
        ..ProcessContext::default()
    };

    // Play a note to produce continuous audio.
    let note_on = TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 0.8,
        },
    };
    synth.handle_message(GraphMessage::MidiEvent(vec![note_on]));

    // Let the synth stabilise for a few blocks.
    let frames = 128;
    for _ in 0..10 {
        let inputs = DataBatch::new(Vec::new());
        synth.process_buffer(inputs, frames, &mut pool, &context);
    }

    // Apply rapid alternating cutoff changes and collect output.
    let mut all_samples: Vec<f32> = Vec::new();
    for step in 0..40_i32 {
        let cutoff = if step % 2 == 0 { 2000.0 } else { 200.0 };
        synth.set_parameter("cutoff", DataValue::Control(cutoff));

        let inputs = DataBatch::new(Vec::new());
        let output = synth.process_buffer(inputs, frames, &mut pool, &context);
        if let Some(DataValue::Audio(buf)) = output.first() {
            all_samples.extend_from_slice(buf.as_raw());
        }
    }

    // Measure maximum sample-to-sample discontinuity.
    let max_diff = all_samples
        .windows(2)
        .map(|w| (w[1] - w[0]).abs())
        .fold(0.0_f32, f32::max);

    println!(
        "Parameter smoothing test: max_diff = {max_diff:.6}, \
         total samples = {}",
        all_samples.len()
    );

    // Threshold matches the existing `knob_smoothing_test.rs` at 0.2 —
    // parameter smoothing should keep transitions gradual.
    assert!(
        max_diff < 0.2,
        "Parameter step produced audible artifact: max_diff = {max_diff:.6} \
         (threshold = 0.2)"
    );
}
