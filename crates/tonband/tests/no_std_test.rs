#![cfg(feature = "super-nodes")]

extern crate alloc;
use tonband::{
    events::{MidiEvent, TimedMidiEvent},
    graph::{AudioBufferPool, DataBatch, DataValue, GraphMessage, GraphNode, ProcessContext},
    modules::sampler::SamplerNode,
};

#[test]
fn test_sampler_no_std_logic() {
    // 1. Setup
    let mut pool = AudioBufferPool::new();
    let mut node = SamplerNode {
        attack: 0.01,
        decay: 0.1,
        sustain: 1.0,
        release: 0.1,
        cutoff: 1.0,
        resonance: 0.0,
        ..SamplerNode::new(8)
    };

    let context = ProcessContext {
        active_take: None,
        precision: tonband::graph::context::ProcessingPrecision::F32,
        parameters: &[],
        hardware_input: None,
        sample_rate: 44_100.0,
        transport: &tonband::graph::Transport::default(),
        delta_time: 1.0 / 44_100.0,
        channels: 2,
        visualizer_config: tonband::graph::context::VisualizerConfig::default(),
        budget_micros: 0,
        parameter_registry: &[],
        node_id: tonband::graph::NodeId::new(),
        status_queue: None,
        ipc_status_queue: None,
        auto_bypass_active: false,
        budget_start_time: None,
        param_slices: &tonband::graph::context::EMPTY_PARAM_SLICES,
        realtime_safety_checks: false,
        subsystem_mask: tonband::graph::RenderSubsystemMask::LIVE_ALL,
    };

    // 2. Load Sample Data (Simple Sawtooth for visibility)
    let sample_data = vec![1.0, 0.5, 0.0, -0.5, -1.0, -0.5, 0.0, 0.5]; // 8 samples
    node.handle_message(GraphMessage::LoadSample {
        layer: 0,
        note: 60,
        data: sample_data.into(),
        sample_rate: None,
        channels: None,
        note_range: Some((0, 127)),
        velocity_range: Some((0, 127)),
        base_bpm: None,
    });

    let mut inputs = DataBatch::new(Vec::default());
    let mut midi = pool.get_midi_buffer();
    midi.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 1.0,
        },
    });

    inputs.push(DataValue::Midi(midi));
    // Fill the rest with defaults so resolve_input finds them
    inputs.push(DataValue::Control(0.0)); // 1: pitch
    inputs.push(DataValue::Control(1.0)); // 2: cutoff
    inputs.push(DataValue::Control(0.0)); // 3: resonance
    inputs.push(DataValue::Control(0.0)); // 4: record_in
    inputs.push(DataValue::Control(1.0)); // 5: speed

    // 4. Process (First Block)
    // We expect the sample to start playing.
    let frames = 4;
    let mut outputs = node.process_buffer(inputs, frames, &mut pool, &context);

    // 5. Verify Output
    let out_val = outputs.pop_audio_or_zeroed(&mut pool, frames, 2);
    let out_buf = out_val.as_audio().unwrap();

    let raw = out_buf.as_raw();
    // Check samples after envelope    // Index 4 and 5 (Sample 2 in buffer)
    // Envelope might still be Opening, but should be significant.
    assert!(!out_buf.is_silent(), "First block should not be silent");
    assert!((raw[0] - raw[1]).abs() < 1e-6, "Stereo should be balanced");

    // 6. Process (Second Block)
    let inputs_2 = DataBatch::new(Vec::default()); // No trigger
    let mut outputs_2 = node.process_buffer(inputs_2, frames, &mut pool, &context);
    let out_val_2 = outputs_2.pop_audio_or_zeroed(&mut pool, frames, 2);
    let out_buf_2 = out_val_2.as_audio().unwrap();
    let raw_2 = out_buf_2.as_raw();

    // Sample 4 should be significant (some interpolation/filter residual is okay)
    assert!(
        raw_2[0].abs() > 1e-6,
        "Sample 4 (Left) should have some volume, got {}",
        raw_2[0]
    );
    assert!(
        (raw_2[0] - raw_2[1]).abs() < 0.1,
        "Stereo should be roughly balanced"
    );

    // 7. Process (Third Block) - Immediately after 8-sample one-shot ends (frames 8..12)
    // Only low-level decaying filter tail remains (< 0.01 / -40dBFS).
    let inputs_3 = DataBatch::new(Vec::default());
    let mut outputs_3 = node.process_buffer(inputs_3, frames, &mut pool, &context);
    let out_val_3 = outputs_3.pop_audio_or_zeroed(&mut pool, frames, 2);
    let out_buf_3 = out_val_3.as_audio().unwrap();
    assert!(
        out_buf_3.is_silent() || out_buf_3.as_raw().iter().all(|&x| x.abs() < 0.01),
        "Immediate block after sample end should only have decaying filter tail"
    );

    // 8. Drain 100ms release envelope
    let drain_frames = 5000;
    let inputs_drain = DataBatch::new(Vec::default());
    let drain_out = node.process_buffer(inputs_drain, drain_frames, &mut pool, &context);
    assert_eq!(drain_out.len(), 1);
    drain_out.return_to_pool(&mut pool);

    // 9. Subsequent block after full release must be fully silent
    let inputs_final = DataBatch::new(Vec::default());
    let mut outputs_final = node.process_buffer(inputs_final, frames, &mut pool, &context);
    let out_val_final = outputs_final.pop_audio_or_zeroed(&mut pool, frames, 2);
    let out_buf_final = out_val_final.as_audio().unwrap();
    assert!(
        out_buf_final.is_silent() || out_buf_final.as_raw().iter().all(|&x| x == 0.0),
        "Should be fully silent after release envelope finishes"
    );
}
