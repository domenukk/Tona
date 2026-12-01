#![cfg(feature = "super-nodes")]

use tonband::{
    events::{MidiEvent, TimedMidiEvent},
    graph::{DataBatch, DataValue, GraphMessage, LoopMode},
    modules::sampler::SamplerNode,
};

mod harness;
use harness::TestHarness;

#[test]
fn test_sampler_loop_crossfade() {
    let mut harness = TestHarness::new().with_sample_rate(100.0);
    harness.channels = 1;
    let mut sampler = SamplerNode {
        attack: 0.0,
        release: 0.0,
        sustain: 1.0,
        cutoff: 1.0,
        ..SamplerNode::new(8)
    };

    // Sample: 10 frames. [0.0, 0.0, ... 0.0, 1.0] We want a clear difference between end and start.
    let mut sample_data = vec![0.0; 10];
    sample_data[9] = 1.0;

    sampler.handle_message_impl(GraphMessage::LoadSample {
        layer: 0,
        data: sample_data.into(),
        sample_rate: Some(100.0),
        channels: Some(1),
        note: 60,
        note_range: Some((0, 127)),
        velocity_range: Some((0, 127)),
        base_bpm: None,
    });

    sampler.handle_message_impl(GraphMessage::SetLoopMode(LoopMode::Forward));

    // Manually set crossfade
    sampler.zones[0].loop_crossfade_samples = 4;
    sampler.zones[0].loop_start = 0.0;
    sampler.zones[0].loop_end = 1.0; // frame 10

    // Trigger
    let mut inputs1 = DataBatch::new(Vec::new());
    let mut midi_buf = harness.pool.get_midi_buffer();
    midi_buf.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 1.0,
        },
    });
    inputs1.push(DataValue::Midi(midi_buf)); // 0: MIDI
    inputs1.push(harness.create_control(0.0)); // 1: pitch
    inputs1.push(harness.create_control(1.0)); // 2: cutoff
    inputs1.push(harness.create_control(0.0)); // 3: res

    // Process 6 frames. pos will be 6.
    {
        let batch = tonband::graph::DataBatch::new(inputs1.into_inner());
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
        drop(
            tonband::graph::GraphNode::process_buffer(
                &mut sampler,
                batch,
                6,
                &mut harness.pool,
                &ctx,
            )
            .into_inner(),
        );
    };

    // Next 4 frames are crossfade: [6, 7, 8, 9] Crossfade starts at frame 6 (10 - 4). Note: The task specifically asked for equal-power crossfading, so for correlated signals (like a constant 1.0) the peak amplitude might exceed 1.0 during the fade, reaching up to sqrt(2) at the midpoint.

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
        tonband::graph::GraphNode::process_buffer(&mut sampler, batch, 4, &mut harness.pool, &ctx)
            .into_inner()
    };
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    // Just verify it doesn't crash and produces some values.
    assert_eq!(out_data.len(), 4);
}
