#![cfg(any(feature = "all_modules", feature = "aot-exports"))]

mod harness;

use tonband::modules::amplifier::AmplifierNode;

#[test]
fn test_amplifier_fidelity() {
    let mut harness = harness::TestHarness::new().with_channels(1);

    let frames = 128;

    // Create an input signal with a known amplitude.
    let input_data: Vec<f32> = (0..frames)
        .map(|i| if i % 2 == 0 { 0.5 } else { -0.5 })
        .collect();

    // --- 1. Test Gain = 1.0 (Identity) ---
    {
        let mut amplifier = AmplifierNode::default();
        let in_signal = harness.create_audio(&input_data, 1);
        let gain_param = harness.create_control(1.0);
        let pan_param = harness.create_control(0.0);

        let outputs = {
            let batch = tonband::graph::DataBatch::new(vec![in_signal, gain_param, pan_param]);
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
                &mut amplifier,
                batch,
                frames,
                &mut harness.pool,
                &ctx,
            )
            .into_inner()
        };

        let audio = outputs[0].as_audio().unwrap();
        assert_eq!(
            audio.gain, 1.0,
            "Gain 1.0 should leave metadata gain at 1.0"
        );

        let out_data = harness::TestHarness::get_audio_data(&outputs[0]);
        for (i, &val) in out_data.iter().enumerate().take(frames) {
            assert_eq!(
                val, input_data[i],
                "Gain 1.0 should not alter the signal at frame {i}"
            );
        }
    }

    // --- 2. Test Gain = 2.0 (Linearity - Double amplitude) ---
    {
        let mut amplifier = AmplifierNode::default();
        let in_signal = harness.create_audio(&input_data, 1);
        let gain_param = harness.create_control(2.0);
        let pan_param = harness.create_control(0.0);

        let outputs = {
            let batch = tonband::graph::DataBatch::new(vec![in_signal, gain_param, pan_param]);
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
                &mut amplifier,
                batch,
                frames,
                &mut harness.pool,
                &ctx,
            )
            .into_inner()
        };

        let audio = outputs[0].as_audio().unwrap();
        assert_eq!(
            audio.gain, 1.0,
            "Gain should be baked into buffer (audio.gain == 1.0)"
        );

        // Expect samples to be multiplied by gain.
        let out_data = harness::TestHarness::get_audio_data(&outputs[0]);
        for (i, &val) in out_data.iter().enumerate().take(frames) {
            assert_eq!(val, input_data[i] * 2.0);
        }
    }

    // --- 3. Test Gain = 0.5 (Linearity - Half amplitude) ---
    {
        let mut amplifier = AmplifierNode::default();
        let in_signal = harness.create_audio(&input_data, 1);
        let gain_param = harness.create_control(0.5);
        let pan_param = harness.create_control(0.0);

        let outputs = {
            let batch = tonband::graph::DataBatch::new(vec![in_signal, gain_param, pan_param]);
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
                &mut amplifier,
                batch,
                frames,
                &mut harness.pool,
                &ctx,
            )
            .into_inner()
        };

        let audio = outputs[0].as_audio().unwrap();
        assert_eq!(
            audio.gain, 1.0,
            "Gain should be baked into buffer (audio.gain == 1.0)"
        );

        let out_data = harness::TestHarness::get_audio_data(&outputs[0]);
        for (i, &val) in out_data.iter().enumerate().take(frames) {
            assert_eq!(val, input_data[i] * 0.5);
        }
    }

    // --- 4. Test Gain = 0.0 (Silence) ---
    {
        let mut amplifier = AmplifierNode::default();
        let in_signal = harness.create_audio(&input_data, 1);
        let gain_param = harness.create_control(0.0);
        let pan_param = harness.create_control(0.0);

        let outputs = {
            let batch = tonband::graph::DataBatch::new(vec![in_signal, gain_param, pan_param]);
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
                &mut amplifier,
                batch,
                frames,
                &mut harness.pool,
                &ctx,
            )
            .into_inner()
        };

        let audio = outputs[0].as_audio().unwrap();
        println!(
            "Test: audio.silent={}, audio.gain={}",
            audio.silent, audio.gain
        );
        assert!(audio.silent || audio.gain == 0.0, "Output should be silent");
    }
}

#[test]
fn test_amplifier_audio_rate_gain() {
    let mut harness = harness::TestHarness::new().with_channels(1);
    let frames = 128;

    let input_data = vec![1.0; frames]; // DC signal
    let mut gain_mod = vec![0.0; frames];
    for (i, val) in gain_mod.iter_mut().enumerate().take(frames) {
        *val = i as f32 / frames as f32; // Ramp from 0.0 to ~1.0
    }

    let mut amplifier = AmplifierNode::default();
    let in_signal = harness.create_audio(&input_data, 1);
    let gain_param = harness.create_audio(&gain_mod, 1); // Audio-rate gain
    let pan_param = harness.create_control(0.0);

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![in_signal, gain_param, pan_param]);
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
            &mut amplifier,
            batch,
            frames,
            &mut harness.pool,
            &ctx,
        )
        .into_inner()
    };

    let out_data = harness::TestHarness::get_audio_data(&outputs[0]);
    for (i, &val) in out_data.iter().enumerate().take(frames) {
        assert_eq!(
            val,
            input_data[i] * gain_mod[i],
            "Audio-rate gain should scale precisely at frame {i}"
        );
    }
}

#[test]
fn test_amplifier_stereo_panning() {
    let mut harness = harness::TestHarness::new().with_channels(2);
    let frames = 128;

    // 1. Mono input -> Fast pan (sets metadata)
    {
        let input_data = vec![1.0; frames]; // Mono DC signal
        let mut amplifier = AmplifierNode::default();
        let in_signal = harness.create_audio(&input_data, 1);
        let gain_param = harness.create_control(1.0);
        let pan_vec = vec![-1.0; frames];
        let pan_param = harness.create_audio(&pan_vec, 1);

        let outputs = {
            let batch = tonband::graph::DataBatch::new(vec![in_signal, gain_param, pan_param]);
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
                &mut amplifier,
                batch,
                frames,
                &mut harness.pool,
                &ctx,
            )
            .into_inner()
        };

        let audio = outputs[0].as_audio().unwrap();
        assert_eq!(
            audio.channels, 2,
            "Mono input in stereo context becomes stereo"
        );
        let out_data = audio.as_raw();

        for i in 0..frames {
            assert!(
                (out_data[i * 2] - 1.0).abs() < 1e-5,
                "Left channel should be 1.0"
            );
            assert!(
                (out_data[i * 2 + 1]).abs() < 1e-5,
                "Right channel should be 0.0"
            );
        }
    }

    // 2. Stereo input -> Hard Left pan
    {
        let input_data = vec![1.0; frames * 2]; // Stereo DC signal
        let mut amplifier = AmplifierNode::default();
        let in_signal = harness.create_audio(&input_data, 2);
        let gain_param = harness.create_control(1.0);
        let pan_param = harness.create_control(-1.0);

        let outputs = {
            let batch = tonband::graph::DataBatch::new(vec![in_signal, gain_param, pan_param]);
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
                &mut amplifier,
                batch,
                frames,
                &mut harness.pool,
                &ctx,
            )
            .into_inner()
        };

        let audio = outputs[0].as_audio().unwrap();
        assert_eq!(audio.channels, 2, "Stereo input stays stereo");
        let out_data = audio.as_raw();

        for i in 0..frames {
            // angle = 0 -> left = 1.0, right = 0.0
            assert!(
                (out_data[i * 2] - 1.0).abs() < 1e-5,
                "Left channel should be 1.0 at frame {i}"
            );
            assert!(
                (out_data[i * 2 + 1]).abs() < 1e-5,
                "Right channel should be 0.0 at frame {i}"
            );
        }
    }

    // 3. Stereo input -> Hard Right pan
    {
        let input_data = vec![1.0; frames * 2]; // Stereo DC signal
        let mut amplifier = AmplifierNode::default();
        let in_signal = harness.create_audio(&input_data, 2);
        let gain_param = harness.create_control(1.0);
        let pan_param = harness.create_control(1.0);

        let outputs = {
            let batch = tonband::graph::DataBatch::new(vec![in_signal, gain_param, pan_param]);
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
                &mut amplifier,
                batch,
                frames,
                &mut harness.pool,
                &ctx,
            )
            .into_inner()
        };

        let audio = outputs[0].as_audio().unwrap();
        let out_data = audio.as_raw();

        for i in 0..frames {
            // angle = pi/2 -> left = 0.0, right = 1.0
            assert!(
                (out_data[i * 2]).abs() < 1e-5,
                "Left channel should be 0.0 at frame {i}"
            );
            assert!(
                (out_data[i * 2 + 1] - 1.0).abs() < 1e-5,
                "Right channel should be 1.0 at frame {i}"
            );
        }
    }

    // 4. Stereo input -> Center pan (0 dB unity balance)
    {
        let input_data = vec![1.0; frames * 2]; // Stereo DC signal
        let mut amplifier = AmplifierNode::default();
        let in_signal = harness.create_audio(&input_data, 2);
        let gain_param = harness.create_control(1.0);
        let pan_param = harness.create_control(0.0);

        let outputs = {
            let batch = tonband::graph::DataBatch::new(vec![in_signal, gain_param, pan_param]);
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
                &mut amplifier,
                batch,
                frames,
                &mut harness.pool,
                &ctx,
            )
            .into_inner()
        };

        let audio = outputs[0].as_audio().unwrap();
        let out_data = audio.as_raw();

        for i in 0..frames {
            assert!(
                (out_data[i * 2] - 1.0).abs() < 1e-5,
                "Stereo center pan left channel should be 1.0 (0 dB unity) at frame {i}"
            );
            assert!(
                (out_data[i * 2 + 1] - 1.0).abs() < 1e-5,
                "Stereo center pan right channel should be 1.0 (0 dB unity) at frame {i}"
            );
        }
    }

    // 5. Mono input -> Center pan in stereo context (-3 dB constant-power mono-to-stereo upmix)
    {
        let input_data = vec![1.0; frames]; // Mono DC signal
        let mut amplifier = AmplifierNode::default();
        let in_signal = harness.create_audio(&input_data, 1);
        let gain_param = harness.create_control(1.0);
        let pan_param = harness.create_control(0.0);

        let outputs = {
            let batch = tonband::graph::DataBatch::new(vec![in_signal, gain_param, pan_param]);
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
                &mut amplifier,
                batch,
                frames,
                &mut harness.pool,
                &ctx,
            )
            .into_inner()
        };

        let audio = outputs[0].as_audio().unwrap();
        let out_data = audio.as_raw();
        let expected = core::f32::consts::FRAC_1_SQRT_2;

        for i in 0..frames {
            assert!(
                (out_data[i * 2] - expected).abs() < 1e-2,
                "Mono upmix center pan left channel should be ~0.707 at frame {i}"
            );
            assert!(
                (out_data[i * 2 + 1] - expected).abs() < 1e-2,
                "Mono upmix center pan right channel should be ~0.707 at frame {i}"
            );
        }
    }
}
