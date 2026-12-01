#![cfg(feature = "super-nodes")]

use std::f32::consts::PI;

use tonband::{
    events::{MidiEvent, TimedMidiEvent},
    graph::{DataBatch, DataValue, GraphMessage, GraphNode},
    modules::sampler::SamplerNode,
};

mod harness;
use harness::TestHarness;

/// Helper to generate a sine wave sample
fn generate_sine(freq: f32, sample_rate: f32, duration_secs: f32) -> Vec<f32> {
    let num_samples = (sample_rate * duration_secs) as usize;
    (0..num_samples)
        .map(|i| {
            let t = i as f32 / sample_rate;
            (2.0 * PI * freq * t).sin()
        })
        .collect()
}

/// Helper to compute Mean Squared Error (MSE) between two buffers
fn compute_mse(actual: &[f32], expected: &[f32]) -> f32 {
    let len = actual.len().min(expected.len());
    let mut sum = 0.0;
    for i in 0..len {
        let diff = actual[i] - expected[i];
        sum += diff * diff;
    }
    sum / len as f32
}

#[test]
fn test_sampler_fidelity_and_pitch_shifting() {
    let sample_rate = 44_100.0;
    let mut harness = TestHarness::new().with_sample_rate(sample_rate);
    harness.channels = 1;

    // We want the sampler to have no attack, decay, etc to get raw playback
    let mut sampler = SamplerNode {
        attack: 0.0,
        decay: 0.0,
        sustain: 1.0,
        release: 0.0,
        cutoff: 1.0,
        max_voices: 4,
        time_stretch: 0.0, // Repitch mode
        ..SamplerNode::new(8)
    };

    // 1. Generate a 440 Hz sine wave for 1 second
    let base_freq = 440.0;
    let base_note = 69; // A4
    let sample_data = generate_sine(base_freq, sample_rate, 1.0);

    sampler.handle_message(GraphMessage::LoadSample {
        layer: 0,
        data: sample_data.into(),
        sample_rate: Some(sample_rate),
        channels: Some(1),
        note: base_note,
        note_range: Some((0, 127)),
        velocity_range: Some((0, 127)),
        base_bpm: None,
    });

    // A helper closure to test playing a specific note
    let mut test_note = |note: u8, expected_freq: f32, tolerance_mse: f32| {
        // Trigger the note and process 1024 frames.
        let mut inputs = DataBatch::new(Vec::new());
        let mut midi_buf = harness.pool.get_midi_buffer();
        midi_buf.as_vec_mut().push(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note,
                velocity: 1.0,
            },
        });
        inputs.push(DataValue::Midi(midi_buf)); // 0: MIDI
        inputs.push(harness.create_control(0.0)); // 1: pitch offset
        inputs.push(harness.create_control(1.0)); // 2: cutoff
        inputs.push(harness.create_control(0.0)); // 3: res
        inputs.push(harness.create_audio(&[0.0], 1)); // 4: record_in
        inputs.push(harness.create_control(1.0)); // 5: volume
        inputs.push(harness.create_control(1.0)); // 6: speed

        // Let's run a few frames first to let envelope and smooters settle if needed
        // But attack is 0, so it should be instantaneous

        let outputs = {
            let batch = tonband::graph::DataBatch::new(inputs.into_inner());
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
                &mut sampler,
                batch,
                1024,
                &mut harness.pool,
                &ctx,
            )
            .into_inner()
        };
        let audio_out = TestHarness::get_audio_data(&outputs[0]);

        // Stop the note so the voice releases
        let mut release_inputs = DataBatch::new(Vec::new());
        let mut release_midi_buf = harness.pool.get_midi_buffer();
        release_midi_buf.as_vec_mut().push(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOff {
                channel: 0,
                note,
                velocity: 0.0,
            },
        });
        release_inputs.push(DataValue::Midi(release_midi_buf));
        release_inputs.push(harness.create_control(0.0)); // 1: pitch offset
        release_inputs.push(harness.create_control(1.0)); // 2: cutoff
        release_inputs.push(harness.create_control(0.0)); // 3: res
        release_inputs.push(harness.create_audio(&[0.0], 1)); // 4: record_in
        release_inputs.push(harness.create_control(1.0)); // 5: volume
        release_inputs.push(harness.create_control(1.0)); // 6: speed

        {
            let batch = tonband::graph::DataBatch::new(release_inputs.into_inner());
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
            let out = tonband::graph::GraphNode::process_buffer(
                &mut sampler,
                batch,
                128,
                &mut harness.pool,
                &ctx,
            )
            .into_inner();
            harness.pool.return_data_value_vec(out);
        }; // Let it release

        // Process a bit more until silence
        for _ in 0..10 {
            let midi_buf = harness.pool.get_midi_buffer();
            let audio_in = harness.create_audio(&[0.0], 1);
            let ctrl0 = harness.create_control(0.0);
            let ctrl1 = harness.create_control(1.0);
            let ctrl2 = harness.create_control(0.0);
            let ctrl3 = harness.create_control(1.0);
            let ctrl4 = harness.create_control(1.0);

            {
                let batch = tonband::graph::DataBatch::new(vec![
                    DataValue::Midi(midi_buf),
                    ctrl0,
                    ctrl1,
                    ctrl2,
                    audio_in,
                    ctrl3,
                    ctrl4,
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
                let out = tonband::graph::GraphNode::process_buffer(
                    &mut sampler,
                    batch,
                    128,
                    &mut harness.pool,
                    &ctx,
                )
                .into_inner();
                harness.pool.return_data_value_vec(out);
            };
        }

        // Verify audio_out matches expected sine wave
        let expected_data = generate_sine(expected_freq, sample_rate, 1024.0 / sample_rate);
        let mse = compute_mse(&audio_out, &expected_data);

        assert!(
            mse < tolerance_mse,
            "MSE for note {note} (freq {expected_freq}) was {mse}, expected < {tolerance_mse}"
        );
    };

    // 2. Play base note (A4), MSE should be extremely low since no interpolation is needed
    test_note(69, 440.0, 1e-4);

    // 3. Play note up by 1 semitone (A#4)
    // 440 * 2^(1/12) = 466.163_76
    test_note(70, 440.0 * 2.0f32.powf(1.0 / 12.0), 1e-3);

    // 4. Play note down by 1 semitone (G#4)
    // 440 * 2^(-1/12) = 415.3047
    test_note(68, 440.0 * 2.0f32.powf(-1.0 / 12.0), 1e-3);

    // 5. Play note up by 1 octave (A5)
    test_note(81, 880.0, 1e-3);

    // 6. Play note down by 1 octave (A3)
    test_note(57, 220.0, 1e-3);
}
