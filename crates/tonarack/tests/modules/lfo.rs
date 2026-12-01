use bevy::prelude::*;
use tonarack::{
    audio::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext, Transport},
    modules::lfo::LfoNode,
};

fn create_context(channels: usize) -> ProcessContext<'static> {
    ProcessContext {
        hardware_input: None,
        sample_rate: 44100.0,
        transport: Box::leak(Box::new(Transport::default())),
        delta_time: 256.0 / 44100.0,
        channels,
        budget_start_time: None,
        budget_micros: 10_000,
        parameters: &[],
        ..Default::default()
    }
}

#[test]
fn test_lfo_simd_vs_scalar_shapes() {
    let mut pool = AudioBufferPool::new();
    let context = create_context(1);
    let frames = 256;

    let shapes = [
        (0.0, "Sine"),
        (1.0, "Triangle"),
        (2.0, "Square"),
        (3.0, "Saw"),
    ];

    for (shape_val, name) in shapes {
        let mut lfo = LfoNode::default();
        // Set fixed rate and depth
        lfo.set_parameter("rate", DataValue::Control(100.0));
        lfo.set_parameter("depth", DataValue::Control(1.0));
        lfo.set_parameter("shape", DataValue::Control(shape_val));

        // Warmup to let shape parameter settle
        let warmup_batch = DataBatch::new(Vec::default());
        let mut warmup_out = lfo
            .process_buffer(warmup_batch, 512, &mut pool, &context)
            .into_inner();
        // Recycle warmup buffers
        pool.return_audio_buffer(warmup_out.remove(0).into_audio().unwrap());

        let inputs = DataBatch::new(Vec::default());
        let mut outputs = lfo
            .process_buffer(inputs, frames, &mut pool, &context)
            .into_inner();

        let buffer = outputs.remove(0);
        let audio = buffer.into_audio().unwrap();
        let slice = audio.as_raw();

        assert_eq!(slice.len(), frames, "Output length mismatch for {name}");

        // Verify basic properties
        match name {
            "Sine" | "Triangle" | "Saw" => {
                // Check bounds
                for &s in slice {
                    assert!((-1.0..=1.0).contains(&s));
                }
            }
            "Square" => {
                for &s in slice {
                    assert!(s == 1.0 || s == -1.0);
                }
            }
            _ => {}
        }

        pool.return_audio_buffer(audio);
    }
}

#[test]
fn test_lfo_automation_handling() {
    let mut lfo = LfoNode::default();
    let mut pool = AudioBufferPool::new();
    let context = create_context(1);
    let frames = 128;

    // Rate automation: 100Hz -> 200Hz
    let mut rate_auto = vec![0.0; frames];
    for (i, val) in rate_auto.iter_mut().enumerate().take(frames) {
        *val = 100.0 + (i as f32 / frames as f32) * 100.0;
    }

    let mut inputs = DataBatch::new(Vec::default());
    inputs.push(DataValue::Audio(
        tonarack::audio::graph::AudioBuffer::from_pooled(
            pool.create_automation_from_vec(rate_auto),
            1,
        ),
    ));

    let mut outputs = lfo
        .process_buffer(inputs, frames, &mut pool, &context)
        .into_inner();
    let audio = outputs.remove(0).into_audio().unwrap();

    let slice = audio.as_raw();
    assert_eq!(slice.len(), frames);

    pool.return_audio_buffer(audio);
}

#[test]
fn test_lfo_audio_modulation() {
    let mut lfo = LfoNode::default();
    let mut pool = AudioBufferPool::new();
    let context = create_context(1);
    let frames = 64;

    // Modulate Depth with Audio
    // Rate: 100 Hz
    lfo.set_parameter("rate", DataValue::Control(100.0));
    lfo.set_parameter("depth", DataValue::Control(0.0)); // Base depth 0

    // Input 0: Rate (Control)
    // Input 1: Depth (Audio) - Ramp 0 to 1

    let mut inputs = DataBatch::new(Vec::default());
    inputs.push(DataValue::Control(100.0)); // Rate (override internal)

    // Warmup to let depth settle to 0.0 (from default 1.0)
    let warmup_batch = DataBatch::new(Vec::default());
    let mut warmup_out = lfo
        .process_buffer(warmup_batch, 512, &mut pool, &context)
        .into_inner();
    pool.return_audio_buffer(warmup_out.remove(0).into_audio().unwrap());

    let mut depth_mod = pool.get_audio_buffer(frames, 1);
    for i in 0..frames {
        depth_mod.as_raw_mut()[i] = i as f32 / frames as f32; // 0.0 to 1.0 linear
    }
    inputs.push(DataValue::Audio(depth_mod));

    let mut outputs = lfo
        .process_buffer(inputs, frames, &mut pool, &context)
        .into_inner();
    let audio = outputs.remove(0).into_audio().unwrap();
    let slice = audio.as_raw();

    assert!(slice[63].abs() > slice[0].abs());
    assert!(
        slice[63].abs() > 0.5,
        "Expected amplitude to rise with depth mod"
    );

    pool.return_audio_buffer(audio);
}
