#![cfg(feature = "std")]
#![cfg(feature = "all_modules")]

mod harness;
use tonband::{
    graph::{AudioBufferPool, DataBatch, DataValue, GraphMessage, GraphNode, ProcessContext},
    modules::granular::GranularNode,
};

#[test]
fn test_granular_basic_playback() {
    let mut node = GranularNode::default();
    let sample_rate = 44_100.0;

    // 1. Create a simple 1-second sine wave sample (441 Hz)
    let mut sample_data = Vec::with_capacity(44_100);
    for i in 0..44100 {
        let t = f32::from(u16::try_from(i).unwrap()) / sample_rate;
        sample_data.push((t * 441.0 * 2.0 * std::f32::consts::PI).sin());
    }

    // 2. Load Sample
    node.handle_message(GraphMessage::LoadSample {
        layer: 0,
        data: sample_data.into(),
        sample_rate: Some(sample_rate),
        channels: Some(1),
        note: 60,
        note_range: None,
        velocity_range: None,
        base_bpm: None,
    });

    // 3. Configure Granular (via inputs later)

    let mut pool = AudioBufferPool::new();
    let context = ProcessContext {
        active_take: None,
        parameters: &[],
        param_slices: &tonband::graph::context::EMPTY_PARAM_SLICES,
        hardware_input: None,
        sample_rate: f64::from(sample_rate),
        ..Default::default()
    };

    // 4. Process a few buffers
    let frames = 1024;
    let mut total_output = 0.0;

    // pos, spray, size, density, pitch, pitch_spray, pan_spray, gate
    let mut inputs = DataBatch::new(Vec::default());
    inputs.push(DataValue::Control(0.5)); // pos
    inputs.push(DataValue::Control(0.0)); // spray
    inputs.push(DataValue::Control(100.0)); // size
    inputs.push(DataValue::Control(100.0)); // density
    inputs.push(DataValue::Control(0.0)); // pitch
    inputs.push(DataValue::Control(0.0)); // pitch_spray
    inputs.push(DataValue::Control(0.0)); // pan_spray
    inputs.push(DataValue::Control(1.0)); // gate

    // First buffer should trigger at least one grain
    let output = node.process_buffer(inputs, frames, &mut pool, &context);

    let audio = output.get(0).unwrap().as_audio().unwrap();
    let raw = audio.buffer.as_vec();

    for sample in raw {
        total_output += sample.abs();
    }

    println!("Total absolute output (1st buffer): {total_output}");
    assert!(total_output > 0.0, "Granular node produced silence!");

    // 5. Test Density = 0
    let make_silent_inputs = || {
        let mut inputs = DataBatch::new(Vec::default());
        inputs.push(DataValue::Control(0.5));
        inputs.push(DataValue::Control(0.0));
        inputs.push(DataValue::Control(100.0));
        inputs.push(DataValue::Control(0.0)); // density = 0.1 (clamped)
        inputs.push(DataValue::Control(0.0));
        inputs.push(DataValue::Control(0.0));
        inputs.push(DataValue::Control(0.0));
        inputs.push(DataValue::Control(0.0)); // gate = 0.0 -> no new grains
        inputs
    };

    // Drain existing grains (they last 100ms = 4410 frames)
    for _ in 0..10 {
        let silent_inputs = make_silent_inputs();
        node.process_buffer(silent_inputs, frames, &mut pool, &context);
    }

    let silent_inputs = make_silent_inputs();
    let output_silent = node.process_buffer(silent_inputs, frames, &mut pool, &context);
    let audio_silent = output_silent.get(0).unwrap().as_audio().unwrap();
    let raw_silent = audio_silent.buffer.as_vec();
    let total_silent: f32 = raw_silent.iter().map(|s: &f32| s.abs()).sum();

    println!("Total absolute output (after drain): {total_silent}");
    assert!(
        total_silent < 0.0001,
        "Granular node should be silent after density set to 0 and pool drained"
    );
}

#[test]
fn bench_granular() {
    use std::time::Instant;
    let mut node = GranularNode::default();
    let sample_rate = 44_100.0;

    let mut sample_data = Vec::with_capacity(44_100);
    for i in 0..44100 {
        let t = i as f32 / sample_rate;
        sample_data.push((t * 441.0 * 2.0 * std::f32::consts::PI).sin());
    }

    node.handle_message(GraphMessage::LoadSample {
        layer: 0,
        data: sample_data.into(),
        sample_rate: Some(sample_rate),
        channels: Some(1),
        note: 60,
        note_range: None,
        velocity_range: None,
        base_bpm: None,
    });

    let mut pool = AudioBufferPool::new();
    let context = ProcessContext {
        active_take: None,
        parameters: &[],
        param_slices: &tonband::graph::context::EMPTY_PARAM_SLICES,
        hardware_input: None,
        sample_rate: f64::from(sample_rate),
        ..Default::default()
    };

    let frames = 64;
    let iters = 1000;

    // Trigger many grains by processing with high density
    for _ in 0..10 {
        let mut inputs = DataBatch::new(Vec::default());
        inputs.push(DataValue::Control(0.5));
        inputs.push(DataValue::Control(0.1));
        inputs.push(DataValue::Control(50.0));
        inputs.push(DataValue::Control(100.0)); // high density
        inputs.push(DataValue::Control(0.0));
        inputs.push(DataValue::Control(0.0));
        inputs.push(DataValue::Control(0.0));
        inputs.push(DataValue::Control(1.0)); // gate
        let output = node.process_buffer(inputs, frames, &mut pool, &context);
        pool.return_data_batch(output);
    }

    let start = Instant::now();
    for _ in 0..iters {
        let mut inputs = DataBatch::new(Vec::default());
        inputs.push(DataValue::Control(0.5));
        inputs.push(DataValue::Control(0.1));
        inputs.push(DataValue::Control(50.0));
        inputs.push(DataValue::Control(100.0));
        inputs.push(DataValue::Control(0.0));
        inputs.push(DataValue::Control(0.0));
        inputs.push(DataValue::Control(0.0));
        inputs.push(DataValue::Control(1.0));
        let output = node.process_buffer(inputs, frames, &mut pool, &context);
        pool.return_data_batch(output);
    }
    let duration = start.elapsed();
    let avg_ns = duration.as_secs_f64() * 1e9 / f64::from(iters);
    println!("Benchmarking GranularNode (high density)...");
    println!("{iters} blocks processed in {duration:?}");
    println!("Average time per 64-frame block: {avg_ns:.2} ns");
    println!(
        "Average time per sample: {:.2} ns",
        avg_ns / (frames as f64)
    );
}

#[test]
fn test_granular_midi_gate() {
    let mut harness = harness::TestHarness::new().with_channels(2);
    let mut node = GranularNode::default();
    let sample_rate = 44_100.0;

    let mut sample_data = Vec::with_capacity(44_100);
    for i in 0..44100 {
        let t = i as f32 / sample_rate;
        sample_data.push((t * 441.0 * 2.0 * std::f32::consts::PI).sin());
    }

    node.handle_message(GraphMessage::LoadSample {
        layer: 0,
        data: sample_data.into(),
        sample_rate: Some(sample_rate),
        channels: Some(1),
        note: 60,
        note_range: None,
        velocity_range: None,
        base_bpm: None,
    });

    // Send NoteOn
    let mut midi_buf = harness.create_midi();
    midi_buf.as_vec_mut().push(tonband::events::TimedMidiEvent {
        timing: 0,
        event: tonband::events::MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 1.0,
        },
    });
    node.handle_message(GraphMessage::MidiEvent(midi_buf.as_vec().to_vec()));

    let make_inputs = || {
        let inputs = vec![
            DataValue::Control(0.5),
            DataValue::Control(0.0),
            DataValue::Control(100.0),
            DataValue::Control(100.0),
            DataValue::Control(0.0),
            DataValue::Control(0.0),
            DataValue::Control(0.0),
            DataValue::Control(0.0), // External gate is 0, rely on MIDI
        ];
        inputs
    };

    let output = {
        let batch = tonband::graph::DataBatch::new(make_inputs());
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
        tonband::graph::GraphNode::process_buffer(&mut node, batch, 1024, &mut harness.pool, &ctx)
            .into_inner()
    };

    // It should produce output
    let mut total = 0.0;
    if let DataValue::Audio(buf) = &output[0] {
        for sample in buf.as_raw() {
            total += sample.abs();
        }
    }
    assert!(total > 0.0, "Should produce audio when MIDI gated");

    // Note Off
    let mut midi_off = harness.create_midi();
    midi_off.as_vec_mut().push(tonband::events::TimedMidiEvent {
        timing: 0,
        event: tonband::events::MidiEvent::NoteOff {
            channel: 0,
            note: 60,
            velocity: 0.0,
        },
    });
    node.handle_message(GraphMessage::MidiEvent(midi_off.as_vec().to_vec()));

    // Drain grains
    for _ in 0..10 {
        {
            let batch = tonband::graph::DataBatch::new(make_inputs());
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
            let output = tonband::graph::GraphNode::process_buffer(
                &mut node,
                batch,
                4410,
                &mut harness.pool,
                &ctx,
            )
            .into_inner();
            harness.pool.return_data_value_vec(output);
        };
    }

    // Now it should be silent
    let silent_out = {
        let batch = tonband::graph::DataBatch::new(make_inputs());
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
        tonband::graph::GraphNode::process_buffer(&mut node, batch, 1024, &mut harness.pool, &ctx)
            .into_inner()
    };
    let mut total_silent = 0.0;
    if let DataValue::Audio(buf) = &silent_out[0] {
        for sample in buf.as_raw() {
            total_silent += sample.abs();
        }
    }
    assert!(total_silent < 0.0001, "Should be silent after NoteOff");
}

#[test]
fn test_granular_audio_rate_modulation() {
    let mut harness = harness::TestHarness::new().with_channels(2);
    let mut node = GranularNode::default();
    let sample_rate = 44_100.0;

    let mut sample_data = Vec::with_capacity(44_100);
    for i in 0..44100 {
        let t = i as f32 / sample_rate;
        sample_data.push((t * 441.0 * 2.0 * std::f32::consts::PI).sin());
    }

    node.handle_message(GraphMessage::LoadSample {
        layer: 0,
        data: sample_data.into(),
        sample_rate: Some(sample_rate),
        channels: Some(1),
        note: 60,
        note_range: None,
        velocity_range: None,
        base_bpm: None,
    });

    let frames = 1024;
    // Create a modulation buffer that ramps from 0.0 to 1.0
    let mut mod_data = Vec::with_capacity(frames);
    for i in 0..frames {
        mod_data.push(i as f32 / frames as f32);
    }
    let mod_buffer = harness.create_audio(&mod_data, 1);

    let inputs = vec![
        mod_buffer,                 // pos (Audio)
        DataValue::Control(0.0),    // spray
        DataValue::Control(10.0),   // size
        DataValue::Control(1000.0), // density
        DataValue::Control(0.0),    // pitch
        DataValue::Control(0.0),    // pitch_spray
        DataValue::Control(0.0),    // pan_spray
        DataValue::Control(1.0),    // gate
    ];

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
        tonband::graph::GraphNode::process_buffer(&mut node, batch, frames, &mut harness.pool, &ctx)
            .into_inner()
    };
    let total = harness::TestHarness::max_amplitude(&output[0]);
    assert!(
        total > 0.0,
        "Should produce audio with audio-rate modulation"
    );
}

#[test]
fn test_granular_size_pitch_modulation() {
    let mut harness = harness::TestHarness::new().with_channels(2);
    let mut node = GranularNode::default();
    let sample_rate = 44_100.0;

    let mut sample_data = Vec::with_capacity(44_100);
    for i in 0..44100 {
        let t = i as f32 / sample_rate;
        sample_data.push((t * 441.0 * 2.0 * std::f32::consts::PI).sin());
    }

    node.handle_message(GraphMessage::LoadSample {
        layer: 0,
        data: sample_data.into(),
        sample_rate: Some(sample_rate),
        channels: Some(1),
        note: 60,
        note_range: None,
        velocity_range: None,
        base_bpm: None,
    });

    let frames = 1024;

    // Create modulation buffers
    let mut size_mod_data = Vec::with_capacity(frames);
    let mut pitch_mod_data = Vec::with_capacity(frames);
    for i in 0..frames {
        size_mod_data.push(10.0 + (i as f32 / frames as f32) * 90.0); // 10 to 100 ms
        pitch_mod_data.push((i as f32 / frames as f32) * 12.0); // 0 to 12 semitones
    }
    let size_mod_buffer = harness.create_audio(&size_mod_data, 1);
    let pitch_mod_buffer = harness.create_audio(&pitch_mod_data, 1);

    let inputs = vec![
        DataValue::Control(0.5),    // pos
        DataValue::Control(0.0),    // spray
        size_mod_buffer,            // size (Audio)
        DataValue::Control(1000.0), // density
        pitch_mod_buffer,           // pitch (Audio)
        DataValue::Control(0.0),    // pitch_spray
        DataValue::Control(0.0),    // pan_spray
        DataValue::Control(1.0),    // gate
    ];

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
        tonband::graph::GraphNode::process_buffer(&mut node, batch, frames, &mut harness.pool, &ctx)
            .into_inner()
    };
    let total = harness::TestHarness::max_amplitude(&output[0]);
    assert!(
        total > 0.0,
        "Should produce audio with size and pitch audio-rate modulation"
    );
}

#[test]
fn test_granular_3d_positioning() {
    let mut harness = harness::TestHarness::new().with_channels(2);
    let mut node = GranularNode::default();
    let sample_rate = 44_100.0;

    let mut sample_data = Vec::with_capacity(44_100);
    for i in 0..44100 {
        let t = i as f32 / sample_rate;
        sample_data.push((t * 441.0 * 2.0 * std::f32::consts::PI).sin());
    }

    node.handle_message(tonband::graph::GraphMessage::LoadSample {
        layer: 0,
        data: sample_data.into(),
        sample_rate: Some(sample_rate),
        channels: Some(1),
        note: 60,
        note_range: None,
        velocity_range: None,
        base_bpm: None,
    });

    let frames = 1024;
    // pan_spray = 1.0 (maximum 3D spread)
    let inputs = vec![
        tonband::graph::DataValue::Control(0.5),   // pos
        tonband::graph::DataValue::Control(0.0),   // spray
        tonband::graph::DataValue::Control(10.0),  // size
        tonband::graph::DataValue::Control(100.0), // density
        tonband::graph::DataValue::Control(0.0),   // pitch
        tonband::graph::DataValue::Control(0.0),   // pitch_spray
        tonband::graph::DataValue::Control(1.0),   // pan_spray
        tonband::graph::DataValue::Control(1.0),   // gate
    ];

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
        tonband::graph::GraphNode::process_buffer(&mut node, batch, frames, &mut harness.pool, &ctx)
            .into_inner()
    };
    let out_buf = output[0].as_audio().unwrap();
    let raw = out_buf.as_raw();

    // With max pan_spray, the left and right channels should be quite different
    let mut diff_sum = 0.0;
    for i in 0..frames {
        let left = raw[i * 2];
        let right = raw[i * 2 + 1];
        diff_sum += (left - right).abs();
    }

    assert!(
        diff_sum > 0.01,
        "3D grain positioning should produce stereo spread. diff_sum: {diff_sum}"
    );
    harness.pool.return_data_value_vec(output);
}
