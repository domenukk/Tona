#![cfg(feature = "all_modules")]

mod harness;
use harness::TestHarness;
use tonband::{
    graph::GraphNode,
    modules::{
        NitroNode, chorus::ChorusNode, eq::EqNode, groove::GrooveNode,
        ladder_filter::LadderFilterNode, limiter::LimiterNode, mod_effect::ModEffectNode,
        mult::MultNode, noise::NoiseNode, noise_gate::NoiseGateNode, phaser::PhaserNode,
        stereo_imager::StereoImagerNode,
    },
};

#[test]
fn test_eq_node() {
    let mut harness = TestHarness::new();
    let mut node = EqNode::default();

    // Set some gain on a band
    node.set_parameter("low_gain", harness.create_control(2.0)); // Boost lows

    let input_data = vec![0.1; 100];
    let input_buf = harness.create_audio(&input_data, 1);

    let inputs = vec![input_buf];
    let outputs = {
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
        tonband::graph::GraphNode::process_buffer(&mut node, batch, 100, &mut harness.pool, &ctx)
            .into_inner()
    };

    let output_data = TestHarness::get_audio_data(&outputs[0]);
    let max_out = output_data.iter().fold(0.0f32, |a, &b| a.max(b.abs()));

    // DC signal (0.1) is low frequency, so it should be boosted
    assert!(max_out > 0.1, "EQ should boost low frequency DC input");
}

#[test]
fn test_ladder_filter_node() {
    let mut harness = TestHarness::new();
    let mut node = LadderFilterNode::default();

    node.set_parameter("cutoff", harness.create_control(500.0));
    node.set_parameter("res", harness.create_control(0.0));

    let input_data = vec![1.0; 100];
    let input_buf = harness.create_audio(&input_data, 1);

    let inputs = vec![input_buf];
    let outputs = {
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
        tonband::graph::GraphNode::process_buffer(&mut node, batch, 100, &mut harness.pool, &ctx)
            .into_inner()
    };

    TestHarness::get_audio_data(&outputs[0]);
    // Ladder filter DC gain is usually 1.0 (if resonance is 0)
    // Check if it outputs something valid
    assert!(!TestHarness::is_silent(&outputs[0]));
}

#[test]
fn test_limiter_node() {
    let mut harness = TestHarness::new();
    let mut node = LimiterNode::default();

    let input_data = vec![5.0; 1000];
    let input_buf = harness.create_audio(&input_data, 1);

    let inputs = vec![input_buf];
    let outputs = {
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
        tonband::graph::GraphNode::process_buffer(&mut node, batch, 1000, &mut harness.pool, &ctx)
            .into_inner()
    };

    let output_data = TestHarness::get_audio_data(&outputs[0]);

    // Check the END of the buffer (after latency)
    let tail = &output_data[500..];
    let max_out = tail.iter().fold(0.0f32, |a, &b| a.max(b.abs()));

    // Should be limited to approx 1.0 (or ceiling)
    assert!(max_out < 4.0, "Limiter should attenuate 5.0 input");
    assert!(
        max_out > 0.5,
        "Limiter shouldn't silence (max_out={max_out})"
    );
}

#[test]
fn test_mod_effect_node() {
    let mut harness = TestHarness::new();
    let mut node = ModEffectNode::default();

    // Flanger/Chorus type
    node.set_parameter("depth", harness.create_control(1.0));
    node.set_parameter("rate", harness.create_control(1.0));

    let input_data = vec![0.5; 100];
    let input_buf = harness.create_audio(&input_data, 1);

    let inputs = vec![input_buf];
    let outputs = {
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
        tonband::graph::GraphNode::process_buffer(&mut node, batch, 100, &mut harness.pool, &ctx)
            .into_inner()
    };

    assert!(!TestHarness::is_silent(&outputs[0]));
}

#[test]
fn test_mult_node() {
    let mut harness = TestHarness::new();
    let mut node = MultNode::default();

    // MultNode is a "Multiple" (splitter), not a multiplier.
    // It copies Input 0 to all outputs.

    let in1 = harness.create_audio(&vec![2.0; 100], 1);
    let in2 = harness.create_audio(&vec![3.0; 100], 1); // Should be ignored

    let inputs = vec![in1, in2];
    let outputs = {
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
        tonband::graph::GraphNode::process_buffer(&mut node, batch, 100, &mut harness.pool, &ctx)
            .into_inner()
    };

    assert!(outputs.len() >= 2);

    let out1 = TestHarness::get_audio_data(&outputs[0]);
    let out2 = TestHarness::get_audio_data(&outputs[1]);

    if let Some(&val) = out1.first() {
        assert!(
            (val - 2.0).abs() < 0.001,
            "Mult should pass input 1 to out 1, got {val}"
        );
    }
    if let Some(&val) = out2.first() {
        assert!(
            (val - 2.0).abs() < 0.001,
            "Mult should pass input 1 to out 2, got {val}"
        );
    }
}

#[test]
fn test_noise_node() {
    let mut harness = TestHarness::new();
    let mut node = NoiseNode::default();

    let inputs = vec![];
    let outputs = {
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
        tonband::graph::GraphNode::process_buffer(&mut node, batch, 100, &mut harness.pool, &ctx)
            .into_inner()
    };

    assert!(!TestHarness::is_silent(&outputs[0]));

    let data = TestHarness::get_audio_data(&outputs[0]);
    let mut changes = 0;
    for i in 0..data.len() - 1 {
        if (data[i] - data[i + 1]).abs() > 0.0 {
            changes += 1;
        }
    }
    assert!(changes > 0, "Noise should vary");
}

#[test]
fn test_noise_gate_node() {
    let mut harness = TestHarness::new();
    let mut node = NoiseGateNode::default();

    node.set_parameter("thresh", harness.create_control(-20.0)); // -20dB = 0.1

    // Silence input (below threshold)
    let quiet = harness.create_audio(&[0.001; 50], 1);
    // Loud input (above threshold)
    let loud = harness.create_audio(&[0.5; 50], 1);

    // Process Quiet
    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![quiet]);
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
        tonband::graph::GraphNode::process_buffer(&mut node, batch, 50, &mut harness.pool, &ctx)
            .into_inner()
    };
    let out_quiet = TestHarness::get_audio_data(&outputs[0]);
    let max_quiet = out_quiet.iter().fold(0.0f32, |a, &b| a.max(b.abs()));

    assert!(max_quiet < 0.001, "Gate should attenuate below threshold");

    // Process Loud
    // Note: Gate might have attack/release, so state persists.
    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![loud]);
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
        tonband::graph::GraphNode::process_buffer(&mut node, batch, 50, &mut harness.pool, &ctx)
            .into_inner()
    };
    let out_loud = TestHarness::get_audio_data(&outputs[0]);
    let max_loud = out_loud.iter().fold(0.0f32, |a, &b| a.max(b.abs()));

    assert!(max_loud > 0.1, "Gate should open above threshold");
}

#[test]
fn test_phaser_node() {
    let mut harness = TestHarness::new();
    let mut node = PhaserNode::default();

    node.set_parameter("rate", harness.create_control(1.0));

    let input_data = vec![0.5; 100];
    let input_buf = harness.create_audio(&input_data, 1);

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![input_buf]);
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
        tonband::graph::GraphNode::process_buffer(&mut node, batch, 100, &mut harness.pool, &ctx)
            .into_inner()
    };
    assert!(!TestHarness::is_silent(&outputs[0]));
}

#[test]
fn test_stereo_imager_node() {
    let mut harness = TestHarness::new();
    let mut node = StereoImagerNode::default();

    node.set_parameter("width", harness.create_control(0.0)); // Mono

    // Input: Hard panned left
    let mut input_data = vec![0.0; 200]; // Stereo
    for i in 0..100 {
        input_data[i * 2] = 1.0; // L
        input_data[i * 2 + 1] = 0.0; // R
    }

    let input_buf = harness.create_audio(&input_data, 2);
    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![input_buf]);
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
        tonband::graph::GraphNode::process_buffer(&mut node, batch, 100, &mut harness.pool, &ctx)
            .into_inner()
    };

    let data = TestHarness::get_audio_data(&outputs[0]);

    // Should be mixed to center (L+R)/2 approx?
    let l = data[0];
    let r = data[1];
    assert!(
        (l - r).abs() < 0.1,
        "Width 0.0 should be mono, got L={l} R={r}"
    );
    assert!(l > 0.0, "Should have signal");
}

#[test]
fn test_nitro_node() {
    let mut harness = TestHarness::new();
    let mut node = NitroNode::default();
    node.activate_impl(harness.sample_rate, 100);

    let input_data = vec![1.0; 100];
    let input_buf = harness.create_audio(&input_data, 1);

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![input_buf]);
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
        tonband::graph::GraphNode::process_buffer(&mut node, batch, 100, &mut harness.pool, &ctx)
            .into_inner()
    };
    assert!(!TestHarness::is_silent(&outputs[0]));
}

#[test]
fn test_groove_node() {
    let mut harness = TestHarness::new();
    let mut node = GrooveNode::default();

    let mut midi_buf = harness.create_midi();
    midi_buf.as_vec_mut().push(tonband::events::TimedMidiEvent {
        timing: 0,
        event: tonband::events::MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 0.5,
        },
    });

    let inputs = vec![tonband::graph::DataValue::Midi(midi_buf)];
    let outputs = {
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
        tonband::graph::GraphNode::process_buffer(&mut node, batch, 100, &mut harness.pool, &ctx)
            .into_inner()
    };

    // Groove node should pass through or modify MIDI.
    // Default chance is 1.0, so it should output at least one NoteOn.
    assert_ne!(outputs.len(), 0);
}

#[test]
fn test_lufs_meter_node() {
    let mut harness = TestHarness::new();
    let mut node = tonband::modules::metering::LufsMeterNode::default();

    let input_data = vec![0.5; 1000];
    let input_buf = harness.create_audio(&input_data, 1);

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![input_buf]);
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
        tonband::graph::GraphNode::process_buffer(&mut node, batch, 1000, &mut harness.pool, &ctx)
            .into_inner()
    };

    // Meter should pass through audio
    assert!(!TestHarness::is_silent(&outputs[0]));

    // Poll status should return some LUFS info
    let status = node.poll_status();
    assert!(status.is_some());
}

#[cfg(all(feature = "std", feature = "time-stretch"))]
#[test]
fn test_additive_node() {
    let mut harness = TestHarness::new();
    let mut node = tonband::modules::additive::AdditiveNode::default();

    // Trigger a note so it produces sound
    let mut midi_buf = harness.create_midi();
    midi_buf.as_vec_mut().push(tonband::events::TimedMidiEvent {
        timing: 0,
        event: tonband::events::MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 0.5,
        },
    });

    let inputs = vec![tonband::graph::DataValue::Midi(midi_buf)];
    let outputs = {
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
        tonband::graph::GraphNode::process_buffer(&mut node, batch, 1000, &mut harness.pool, &ctx)
            .into_inner()
    };

    assert!(!TestHarness::is_silent(&outputs[0]));
}

#[test]
fn test_punch_node() {
    let mut harness = TestHarness::new();
    let mut node = tonband::modules::punch::PunchNode::default();

    let input_data = vec![0.5; 100];
    let input_buf = harness.create_audio(&input_data, 1);

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![input_buf]);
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
        tonband::graph::GraphNode::process_buffer(&mut node, batch, 100, &mut harness.pool, &ctx)
            .into_inner()
    };
    assert!(!TestHarness::is_silent(&outputs[0]));
}

#[test]
fn test_audio_in_node() {
    let mut harness = TestHarness::new();
    let mut node = tonband::modules::audio_in::AudioInNode {};

    // AudioIn needs hardware_input in context. TestHarness usually doesn't provide it by default unless we set it.
    let inputs = vec![];
    let outputs = {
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
        tonband::graph::GraphNode::process_buffer(&mut node, batch, 100, &mut harness.pool, &ctx)
            .into_inner()
    };

    // By default it might be silent (None), but it shouldn't crash.
    assert_ne!(outputs.len(), 0);
}

#[test]
fn test_note_to_frequency_node() {
    let mut harness = TestHarness::new();
    let mut node = tonband::modules::midi_utilities::NoteToFrequencyNode::default();

    let mut midi_buf = harness.create_midi();
    midi_buf.as_vec_mut().push(tonband::events::TimedMidiEvent {
        timing: 0,
        event: tonband::events::MidiEvent::NoteOn {
            channel: 0,
            note: 69, // A4
            velocity: 0.5,
        },
    });

    let inputs = vec![tonband::graph::DataValue::Midi(midi_buf)];
    let outputs = {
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
        tonband::graph::GraphNode::process_buffer(&mut node, batch, 100, &mut harness.pool, &ctx)
            .into_inner()
    };

    assert_ne!(outputs.len(), 0);
    if let tonband::graph::DataValue::Control(val) = &outputs[0] {
        assert!((val - 440.0).abs() < 0.1, "Expected 440.0 Hz, got {val}");
    } else {
        panic!("Output should be Control value");
    }
}

#[test]
fn test_chorus_node() {
    let mut harness = TestHarness::new();
    let mut node = ChorusNode::default();

    node.set_parameter("depth", harness.create_control(1.0));
    node.set_parameter("rate", harness.create_control(1.0));

    let input_data = vec![0.5; 100];
    let input_buf = harness.create_audio(&input_data, 1);

    let inputs = vec![input_buf];
    let outputs = {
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
        tonband::graph::GraphNode::process_buffer(&mut node, batch, 100, &mut harness.pool, &ctx)
            .into_inner()
    };

    assert!(!TestHarness::is_silent(&outputs[0]));
}
