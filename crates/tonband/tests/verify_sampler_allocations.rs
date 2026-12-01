#![cfg(feature = "std")]
use std::time::Instant;

use tonband::{
    graph::{AudioBufferPool, DataValue, GraphNode, ProcessContext, Transport},
    modules::sampler::SamplerNode,
    safety::RealTimeGuard,
};

#[test]
fn test_sampler_no_hot_path_allocations() {
    let mut sampler = SamplerNode::new(8);
    let mut pool = AudioBufferPool::new();
    let transport = Transport::default();
    let ctx = ProcessContext {
        active_take: None,
        precision: tonband::graph::context::ProcessingPrecision::F32,
        sample_rate: 44_100.0,
        transport: &transport,
        delta_time: 0.0,
        channels: 2,
        auto_bypass_active: false,
        budget_start_time: Some(Instant::now()),
        visualizer_config: tonband::graph::context::VisualizerConfig::default(),
        realtime_safety_checks: true,
        budget_micros: 1_000_000,
        hardware_input: None,
        parameters: &[],
        param_slices: &tonband::graph::context::EMPTY_PARAM_SLICES,
        parameter_registry: &[],
        node_id: tonband::graph::NodeId::new(),
        status_queue: None,
        ipc_status_queue: None,
        subsystem_mask: tonband::graph::RenderSubsystemMask::LIVE_ALL,
    };

    sampler.activate(44_100.0, 1024);

    let mut midi_batch = pool.get_data_batch(1);
    let mut midi_events = Vec::new();
    for i in 0..8 {
        midi_events.push(tonband::events::TimedMidiEvent {
            timing: 0,
            event: tonband::events::MidiEvent::NoteOn {
                channel: 0,
                note: 60 + i,
                velocity: 0.8,
            },
        });
    }
    midi_batch.set(
        0,
        DataValue::Midi(tonband::buffer_pool::PooledBuffer::new(midi_events)),
        &mut pool,
    );

    // Setup a zone
    let sample_data = vec![0.0; 44_100];
    sampler.handle_message(tonband::graph::GraphMessage::LoadSample {
        layer: 0,
        note: 60,
        data: sample_data.into(),
        sample_rate: Some(44_100.0),
        channels: Some(1),
        note_range: Some((0, 127)),
        velocity_range: Some((0, 127)),
        base_bpm: None,
    });

    let rt_guard = RealTimeGuard::new();

    // Process block — if any heap allocation occurs here, the global
    // AuditAllocator will panic, failing the test.
    let out = sampler.process_buffer(midi_batch, 256, &mut pool, &ctx);
    let outputs = out.into_inner();

    // Verify the sampler produced output
    assert!(
        !outputs.is_empty(),
        "Sampler should produce at least one output"
    );

    // If we reach here, no allocations happened on the hot path!
    // The RealTimeGuard + AuditAllocator would have panicked otherwise.
    drop(rt_guard);
}
