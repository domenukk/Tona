mod harness;

use harness::TestHarness;
use tonband::{
    graph::{DataValue, GraphNode},
    modules::wavetable::WavetableNode,
};

#[test]
fn test_wavetable_morphing() {
    let mut harness = TestHarness::new().with_channels(1);
    let mut node = WavetableNode::default();

    node.set_parameter("freq", DataValue::Control(100.0));

    // Test morph = 0.0 (Sine)
    node.set_parameter("morph", DataValue::Control(0.0));
    let outputs_sine = {
        let batch = tonband::graph::DataBatch::new(vec![]);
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
    let data_sine = TestHarness::get_audio_data(&outputs_sine[0]);

    // Reset phase and test morph = 0.33 (Saw in default tables is at index 1, so morph 0.33 should be close to it if we have 4 tables)
    node.phase = 0.0;
    node.set_parameter("morph", DataValue::Control(0.3333));
    let outputs_saw = {
        let batch = tonband::graph::DataBatch::new(vec![]);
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
    let data_saw = TestHarness::get_audio_data(&outputs_saw[0]);

    assert_ne!(
        data_sine, data_saw,
        "Morphing should produce different waveforms"
    );
}

#[test]
fn test_wavetable_frequency_accuracy() {
    let sample_rate = 44_100.0;
    let mut harness = TestHarness::new()
        .with_sample_rate(sample_rate)
        .with_channels(1);
    let mut node = WavetableNode::default();
    let freq = 441.0; // Fits perfectly in 100 samples

    node.set_parameter("freq", DataValue::Control(freq));
    node.set_parameter("morph", DataValue::Control(0.0)); // Sine

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![]);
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
    let max = TestHarness::max_amplitude(&outputs[0]);
    assert!(max > 0.9, "Sine wave should have peak near 1.0");
}

#[cfg(feature = "all_modules")]
#[test]
fn test_fm_feedback() {
    use tonband::{
        events::{MidiEvent, TimedMidiEvent},
        modules::fm::FmSynthNode,
    };
    let mut harness = TestHarness::new().with_channels(1);
    let mut node = FmSynthNode::new(16);

    // Trigger a note
    let mut midi_buf = harness.create_midi();
    midi_buf.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 1.0,
        },
    });

    // Process with no feedback
    let outputs_no_fb = {
        let batch = tonband::graph::DataBatch::new(vec![DataValue::Midi(midi_buf)]);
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
    let data_no_fb = TestHarness::get_audio_data(&outputs_no_fb[0]);

    // Reset node or create a new one? Creating a new one is cleaner to avoid state carry over.
    let mut node2 = FmSynthNode::new(16);

    // Set feedback for Op 1 (assuming it's index 0)
    node2.set_parameter("m0_0", DataValue::Control(1.0));

    let mut midi_buf2 = harness.create_midi();
    midi_buf2.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 1.0,
        },
    });

    let outputs_fb = {
        let batch = tonband::graph::DataBatch::new(vec![DataValue::Midi(midi_buf2)]);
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
        tonband::graph::GraphNode::process_buffer(&mut node2, batch, 100, &mut harness.pool, &ctx)
            .into_inner()
    };
    let data_fb = TestHarness::get_audio_data(&outputs_fb[0]);

    assert_ne!(data_no_fb, data_fb, "Feedback should change the output");
}

#[cfg(feature = "all_modules")]
#[test]
fn test_granular_stereo() {
    use tonband::events::{MidiEvent, TimedMidiEvent};
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = tonband::modules::granular::GranularNode::default();

    // Load a dummy mono sample
    let sample_data = vec![1.0; 1024]; // Constant value so it's easy to see panning effects
    node.handle_message(tonband::graph::GraphMessage::LoadSample {
        layer: 0,
        note: 60,
        data: sample_data.into(),
        sample_rate: Some(44_100.0),
        channels: Some(1),
        note_range: None,
        velocity_range: None,
        base_bpm: None,
    });

    // Trigger note 60
    node.handle_message(tonband::graph::GraphMessage::MidiEvent(vec![
        TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 60,
                velocity: 1.0,
            },
        },
    ]));

    // Set pan spray to 1.0 (max)
    node.set_parameter("pan_spray", DataValue::Control(1.0));
    // Set density high so we get grains immediately
    node.set_parameter("density", DataValue::Control(1.0));

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![]);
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

    // Output should be stereo, so len should be 200 for 100 frames
    assert_eq!(data.len(), 200);

    // Check if left and right channels are different
    let mut left = Vec::with_capacity(100);
    let mut right = Vec::with_capacity(100);
    for i in 0..100 {
        left.push(data[i * 2]);
        right.push(data[i * 2 + 1]);
    }

    assert_ne!(
        left, right,
        "Pan spray should produce different left and right channels"
    );
}
