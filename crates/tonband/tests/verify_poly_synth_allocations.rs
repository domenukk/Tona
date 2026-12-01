#![cfg(feature = "std")]
use std::time::Instant;

use tonband::{
    events::{MidiEvent, TimedMidiEvent},
    graph::{AudioBufferPool, DataValue, GraphNode, ProcessContext, Transport},
    modules::PolySynthNode,
    safety::RealTimeGuard,
};

#[test]
fn test_poly_synth_no_hot_path_allocations() {
    let mut synth = PolySynthNode::new(8);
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

    synth.activate(44_100.0, 1024);

    let mut midi_batch = pool.get_data_batch(1);
    let mut midi_events = Vec::new();
    for i in 0..8 {
        midi_events.push(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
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

    // Enter real-time context. The global allocator (AuditAllocator) will panic
    // if any heap allocations (like Box::new) occur during process_buffer.
    let rt_guard = RealTimeGuard::new();

    // Process block
    let out = synth.process_buffer(midi_batch, 256, &mut pool, &ctx);
    let outputs = out.into_inner();

    // Verify the synth produced output
    assert!(
        !outputs.is_empty(),
        "PolySynth should produce at least one output"
    );

    // If we reach here, no allocations happened on the hot path!
    drop(rt_guard);
}
