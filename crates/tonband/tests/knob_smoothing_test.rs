use tonband::{
    events::{MidiEvent, TimedMidiEvent},
    graph::{AudioBufferPool, DataBatch, DataValue, GraphMessage, GraphNode, ProcessContext},
    modules::synth::SynthNode,
};

#[test]
fn test_knob_smoothing() {
    let mut synth = SynthNode::new(8);
    let sample_rate = 44_100.0;
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext {
        active_take: None,
        parameters: &[],
        param_slices: &tonband::graph::context::EMPTY_PARAM_SLICES,
        hardware_input: None,
        sample_rate,
        channels: 1,
        transport: &tonband::graph::Transport::default(),
        delta_time: 0.0,
        budget_start_time: None,
        visualizer_config: tonband::graph::context::VisualizerConfig::default(),
        realtime_safety_checks: false,
        budget_micros: 0,
        parameter_registry: &[],
        ..ProcessContext::default()
    };

    // 1. Play a note
    let note_on = TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 0.8,
        },
    };
    synth.handle_message(GraphMessage::MidiEvent(vec![note_on]));

    // 2. Render some silence/initial sound to stabilize
    let frames = 128;
    let inputs = DataBatch::new(Vec::new());
    synth.process_buffer(inputs, frames, &mut pool, &context);

    // 3. Rapidly change cutoff while rendering
    let mut samples_with_sweeps = Vec::new();
    for i in 0i16..10 {
        // Change cutoff abruptly to simulate a fast knob move
        let target_cutoff = 1000.0 - (f32::from(i) * 100.0);
        synth.set_parameter("cutoff", DataValue::Control(target_cutoff));

        let inputs = DataBatch::new(Vec::new());
        let output = synth.process_buffer(inputs, frames, &mut pool, &context);
        if let Some(DataValue::Audio(buf)) = output.first() {
            samples_with_sweeps.extend_from_slice(buf.as_raw());
        }
    }

    // Check for large discontinuities.
    let mut max_diff: f32 = 0.0;
    for window in samples_with_sweeps.windows(2) {
        let diff = (window[1] - window[0]).abs();
        if diff > max_diff {
            max_diff = diff;
        }
    }

    println!("Max discontinuity with smoothing: {max_diff}");

    // Assert it's reasonably small (smoothing should prevent large jumps)
    assert!(
        max_diff < 0.2,
        "Detected a click! Max discontinuity was {max_diff}"
    );
}
