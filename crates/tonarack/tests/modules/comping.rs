use std::sync::Arc;

use audio_engine::{
    DataValue, ProcessContext,
    buffer_pool::AudioBufferPool,
    data_model::sequencer::{CompLane, CompZone, TakeRegion, TrackCompingState},
    dsp::mixing::FadeCurve,
    graph::{DataBatch, GraphNode, Transport},
    hashbrown::HashMap,
    modules::comping::CompingNode,
};

#[test]
fn test_comping_parameters() {
    let mut node = CompingNode::default();

    // Node has no dynamic parameters via audio_node right now
    // Expect None and no crash on set
    let val = node.get_parameter("does_not_exist");
    assert!(val.is_none());

    node.set_parameter("does_not_exist", DataValue::Control(42.0));
    let val_after = node.get_parameter("does_not_exist");
    assert!(val_after.is_none());
}

#[test]
fn test_comping_process_buffer() {
    let mut node = CompingNode {
        channels: 1,
        sample_rate: 44100.0,
        ..CompingNode::default()
    };

    let mut takes = HashMap::new();
    takes.insert("take1".to_string(), Arc::new(vec![1.0; 44100]));
    takes.insert("take2".to_string(), Arc::new(vec![2.0; 44100]));
    node.takes = takes;

    let mut comping_state = TrackCompingState::default();

    let mut lane1 = CompLane::default();
    lane1.regions.push(TakeRegion {
        id: "take1".into(),
        start_beat: 0.0,
        length_beats: 1.0,
        media_offset_beats: 0.0,
        notes: vec![],
    });
    comping_state.lanes.push(lane1);

    let mut lane2 = CompLane::default();
    lane2.regions.push(TakeRegion {
        id: "take2".into(),
        start_beat: 1.0,
        length_beats: 1.0,
        media_offset_beats: 0.0,
        notes: vec![],
    });
    comping_state.lanes.push(lane2);

    comping_state.active_zones.push(CompZone {
        take_id: "take1".into(),
        start_beat: 0.0,
        length_beats: 1.0,
        fade_in_beats: 0.0,
        fade_out_beats: 0.0,
        fade_curve: FadeCurve::default(),
    });
    comping_state.active_zones.push(CompZone {
        take_id: "take2".into(),
        start_beat: 1.0,
        length_beats: 1.0,
        fade_in_beats: 0.0,
        fade_out_beats: 0.0,
        fade_curve: FadeCurve::default(),
    });
    node.comping_state = Some(comping_state);

    let mut pool = AudioBufferPool::new();
    let transport = Transport {
        bpm: 60.0, // 1 beat per second
        ..Default::default()
    };
    let ctx = ProcessContext {
        sample_rate: 44100.0,
        transport: &transport,
        channels: 1,
        ..Default::default()
    };

    let frames = 64;
    let mut pos_buf = pool.get_audio_buffer(frames, 1);
    let pos_slice = pos_buf.as_raw_mut();
    for (i, item) in pos_slice.iter_mut().enumerate().take(frames) {
        *item = (i as f32) / 100.0; // 0.0 to 0.63 beats
    }

    let mut inputs = DataBatch::new(vec![]);
    inputs.push(DataValue::Audio(pos_buf));

    let outputs = node.process_buffer(inputs, frames, &mut pool, &ctx);

    assert_eq!(outputs.len(), 1);
    let out_val = outputs.get(0).unwrap().as_audio().unwrap();
    assert_eq!(out_val.channels(), 1);

    let out_slice = out_val.as_raw();
    for item in out_slice.iter().take(frames) {
        assert_eq!(*item, 1.0);
    }
}

#[test]
fn test_comping_mocks() {
    let mut node = CompingNode::default();

    assert_eq!(node.latency_samples(), 0);
    assert_eq!(node.active_voices(), 0);
    assert!(node.poll_status().is_none());
}
