use tonband::{
    data_model::{NoteEvent, Pattern},
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext, Transport},
    modules::{poly_synth::PolySynthNode, sequencer::SequencerNode},
};

fn create_context(bpm: f32) -> ProcessContext<'static> {
    ProcessContext {
        active_take: None,
        parameters: &[],
        param_slices: &tonband::graph::context::EMPTY_PARAM_SLICES,
        hardware_input: None,
        sample_rate: 44_100.0,
        channels: 2,
        transport: Box::leak(Box::new(Transport {
            playing: true,
            bpm,
            position: 0.0,
            position_samples: 0,
            ..Transport::default()
        })),
        delta_time: 0.0,
        #[cfg(any(feature = "std", target_arch = "wasm32"))]
        budget_start_time: None,
        visualizer_config: tonband::graph::context::VisualizerConfig::default(),
        realtime_safety_checks: false,
        budget_micros: 0,
        parameter_registry: &[],
        ..ProcessContext::default()
    }
}

#[test]
fn test_repro_sequencer_polysynth_glitch() {
    // 1. Setup Sequencer
    let mut sequencer = SequencerNode {
        track_count: 1,
        default_steps: 16,
        ..SequencerNode::default()
    };

    // Add a note with NaN velocity
    let mut pattern = Pattern::default();
    pattern.add_note(NoteEvent {
        condition: tonband::data_model::TrigCondition::default(),
        step: 0.0,
        note: 60,
        note_index: 0,
        velocity: f32::NAN,
        duration: 2.0,
        probability: 1.0,
        nudge: 0.0,
        ratchet: 1,
        ..Default::default()
    });
    sequencer.sequence_data.tracks[0].patterns[0] = pattern;

    // 2. Setup PolySynth
    let mut synth = PolySynthNode::new(8);

    let mut pool = AudioBufferPool::new();
    let context = create_context(120.0);

    let frames = 256;
    let total_blocks = 2000;

    // Simulate stressful conditions
    for i in 0..total_blocks {
        let mut t = context.transport.clone();
        // NOLINT: `frames` is a small fixed block size that always fits in i64; 0 is a safe fallback.
        t.position_samples += i64::try_from(frames).unwrap_or(0);
        let context = ProcessContext {
            active_take: None,
            transport: &t,
            ..context
        };

        // Randomize budget to force breaking early occasionally (if budget was enabled)
        // Since we can't easily mock Instant, we rely on voice limits or logic.

        // Run Sequencer
        let seq_inputs = DataBatch::new(Vec::new());
        let mut seq_out = sequencer.process_buffer(seq_inputs, frames, &mut pool, &context);

        // Pass MIDI to Synth
        let midi_data = seq_out.remove(0);

        // Modulate Gain wildly to check for stability
        let gain = if i % 10 == 0 { 2.0 } else { 0.5 };

        let synth_inputs = DataBatch::new(vec![midi_data, DataValue::Control(gain)]);

        let synth_out = synth.process_buffer(synth_inputs, frames, &mut pool, &context);

        // Check Output
        if let DataValue::Audio(buf) = &synth_out[0] {
            let raw = buf.as_raw();
            for (idx, &sample) in raw.iter().enumerate() {
                if !sample.is_finite() {
                    println!("Sequencer state: {sequencer:?}");
                    panic!("Found non-finite sample at block {i}, index {idx}: {sample}");
                }

                assert!(
                    sample.abs() <= 100.0,
                    "Found extremely loud sample at block {i}, index {idx}: {sample}"
                );
            }
        }

        pool.return_data_batch(seq_out);
        pool.return_data_batch(synth_out);
    }
}
