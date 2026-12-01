#![cfg(feature = "fundsp-drums")]

use harness::TestHarness;
use tonband::{
    events::{MidiEvent, TimedMidiEvent},
    graph::DataValue,
    modules::drum_machine::DrumMachineNode,
};

mod harness;

#[test]
fn test_drum_machine_produces_sound() {
    let mut harness = TestHarness::new().with_sample_rate(44_100.0);
    harness.set_playing(true);
    let mut node = DrumMachineNode::new();

    // 1. Initially silent
    let inputs = vec![DataValue::Midi(harness.create_midi())];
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
        tonband::graph::GraphNode::process_buffer(&mut node, batch, 512, &mut harness.pool, &ctx)
            .into_inner()
    };
    assert!(
        TestHarness::is_silent(&output[0]),
        "Should be silent initially"
    );

    // 2. Send Note On for Kick (36)
    let mut midi = harness.create_midi();
    midi.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 36, // Kick
            velocity: 1.0,
        },
    });

    let inputs = vec![DataValue::Midi(midi)];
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
        tonband::graph::GraphNode::process_buffer(&mut node, batch, 512, &mut harness.pool, &ctx)
            .into_inner()
    };

    assert!(
        !TestHarness::is_silent(&output[0]),
        "Kick should produce sound"
    );
    let peak = TestHarness::max_amplitude(&output[0]);
    assert!(peak > 0.1, "Kick sound should have significant amplitude");
}

#[test]
fn test_drum_machine_timing() {
    let mut harness = TestHarness::new().with_sample_rate(44_100.0);
    harness.set_playing(true);
    let mut node = DrumMachineNode::new();

    // Send Note On for Snare (38) at frame 256
    let mut midi = harness.create_midi();
    midi.as_vec_mut().push(TimedMidiEvent {
        timing: 256,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 38, // Snare
            velocity: 1.0,
        },
    });

    let inputs = vec![DataValue::Midi(midi)];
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
        tonband::graph::GraphNode::process_buffer(&mut node, batch, 512, &mut harness.pool, &ctx)
            .into_inner()
    };

    // The first 256 frames should be silent, the remaining frames should have sound
    let audio_data = TestHarness::get_audio_data(&output[0]);
    let channels = 2; // TestHarness uses 2 channels by default

    // Verify silence before note
    for frame in 0..255 {
        assert!(
            audio_data[frame * channels].abs() < 1e-6,
            "Should be silent before timing at frame {frame}"
        );
        assert!(
            audio_data[frame * channels + 1].abs() < 1e-6,
            "Should be silent before timing at frame {frame}"
        );
    }

    // Verify sound after note
    let mut has_sound = false;
    for frame in 256..512 {
        if audio_data[frame * channels].abs() > 1e-4
            || audio_data[frame * channels + 1].abs() > 1e-4
        {
            has_sound = true;
            break;
        }
    }
    assert!(has_sound, "Should have sound after frame 256");
}

#[test]
fn test_drum_machine_euclidean_rhythm() {
    // Test E(3, 8) rhythm: 3 pulses over 8 steps.
    // Pattern: [1, 0, 0, 1, 0, 0, 1, 0]
    let mut harness = TestHarness::new().with_sample_rate(44_100.0);
    harness.set_playing(true);
    let mut node = DrumMachineNode::new();

    let block_size = 512;
    let total_frames = 44_100; // 1 second total

    // 8 steps in 1 second -> step duration = 44_100 / 8 = 5512.5 frames
    let step_frames = 5512;
    let pulses = [0, 3, 6];

    let mut full_audio = Vec::new();

    for frame_offset in (0..total_frames).step_by(block_size) {
        let mut midi = harness.create_midi();
        let frames_to_process = std::cmp::min(block_size, total_frames - frame_offset);

        // Add any MIDI events that fall within this block
        for &pulse_step in &pulses {
            let pulse_frame = pulse_step * step_frames;
            if pulse_frame >= frame_offset && pulse_frame < frame_offset + frames_to_process {
                midi.as_vec_mut().push(TimedMidiEvent {
                    timing: (pulse_frame - frame_offset) as u32,
                    event: MidiEvent::NoteOn {
                        channel: 0,
                        note: 42, // Closed Hat
                        velocity: 1.0,
                    },
                });
            }
        }

        let inputs = vec![DataValue::Midi(midi)];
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
            tonband::graph::GraphNode::process_buffer(
                &mut node,
                batch,
                frames_to_process,
                &mut harness.pool,
                &ctx,
            )
            .into_inner()
        };
        let audio_data = TestHarness::get_audio_data(&output[0]);
        full_audio.extend_from_slice(&audio_data);
    }

    let channels = 2;

    for step in 0..8 {
        let frame_start = step * step_frames;

        let mut peak = 0.0_f32;
        if pulses.contains(&step) {
            // Check for a peak in a small window after the start
            for offset in 0..500 {
                // Check first 500 samples (~11ms) for a peak
                let frame = frame_start + offset;
                if frame < total_frames {
                    let amp =
                        full_audio[frame * channels].abs() + full_audio[frame * channels + 1].abs();
                    peak = peak.max(amp);
                }
            }
            assert!(
                peak > 1e-3,
                "Expected pulse at step {step} (around frame {frame_start}), but got silence. Peak: {peak}"
            );
        } else {
            // For non-pulse steps, the sound should have decayed significantly from its peak
            // The closed hat decays quickly, so we expect low amplitude at the start of the next step
            for offset in 0..100 {
                let frame = frame_start + offset;
                if frame < total_frames {
                    let amp =
                        full_audio[frame * channels].abs() + full_audio[frame * channels + 1].abs();
                    peak = peak.max(amp);
                }
            }
            assert!(
                peak < 0.5, // Relaxed check: should be quiet but not necessarily silent (125ms decay)
                "Expected relative silence at step {step} (around frame {frame_start}), but got loud audio. Peak: {peak}"
            );
        }
    }
}

#[test]
fn test_drum_machine_multi_output() {
    let mut harness = TestHarness::new().with_sample_rate(44_100.0);
    harness.set_playing(true);
    let mut node = DrumMachineNode::new();

    // Send Note On for Kick (36) which maps to pad 0
    let mut midi = harness.create_midi();
    midi.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 36, // Kick
            velocity: 1.0,
        },
    });

    let inputs = vec![DataValue::Midi(midi)];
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
        tonband::graph::GraphNode::process_buffer(&mut node, batch, 512, &mut harness.pool, &ctx)
            .into_inner()
    };

    // Should have 17 outputs: 1 master + 16 pad outputs
    assert_eq!(
        outputs.len(),
        17,
        "Should have 17 outputs (1 master + 16 pads)"
    );

    // Output 0 is master mix
    assert!(
        !TestHarness::is_silent(&outputs[0]),
        "Master output should have sound"
    );

    // Output 1 is pad 0 (Kick)
    assert!(
        !TestHarness::is_silent(&outputs[1]),
        "Pad 0 (Kick) should have sound"
    );

    // Outputs 2..17 are pads 1..15, should be silent
    for (i, item) in outputs.iter().enumerate().take(17).skip(2) {
        assert!(
            TestHarness::is_silent(item),
            "Pad {} should be silent",
            i - 1
        );
    }
}
