#![cfg(feature = "super-nodes")]

extern crate alloc;
use alloc::sync::Arc;

use tonband::{graph::GraphMessage, modules::sampler::node::SamplerNode};

#[test]
fn test_sampler_voice_leak() {
    let mut node = SamplerNode::new(4);
    node.engine_sample_rate = 44_100.0;

    let sample_data = Arc::new(vec![0.0; 44_100]);
    let initial_strong_count = Arc::strong_count(&sample_data);

    // Load sample via message
    node.handle_message_impl(GraphMessage::LoadSample {
        note: 60,
        data: sample_data.clone(),
        sample_rate: Some(44_100.0),
        channels: Some(1),
        note_range: None,
        velocity_range: None,
        base_bpm: None,
        layer: 0,
    });

    assert_eq!(Arc::strong_count(&sample_data), initial_strong_count + 1);

    node.handle_message_impl(GraphMessage::TriggerPad(12));

    let count_after_trigger = Arc::strong_count(&sample_data);
    assert_eq!(count_after_trigger, initial_strong_count + 2); // 1 in zones, 1 in voice

    node.handle_message_impl(GraphMessage::HardStop);

    node.handle_message_impl(GraphMessage::ClearSample { note: 60 });

    while node.poll_status_impl().is_some() {}

    assert_eq!(
        Arc::strong_count(&sample_data),
        initial_strong_count,
        "Memory leak: voice retained the sample data after HardStop and ClearSample!"
    );
}
