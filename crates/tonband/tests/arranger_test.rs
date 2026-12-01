#![cfg(feature = "std")]

use std::time::Instant;

use tonband::{
    data_model::{
        ParameterId,
        arranger::{Clip, ClipData, WarpMode},
    },
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, NodeId, ProcessContext},
    modules::arranger::ArrangerNode,
};

#[test]
fn test_arranger_empty() {
    let mut node = ArrangerNode::default();
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::default();

    let mut pos_buf = pool.get_audio_buffer(128, 1);
    pos_buf.as_raw_mut().fill(0.0);

    let mut inputs = DataBatch::new(vec![]);
    inputs.push(DataValue::Audio(pos_buf));

    let outputs = node.process_buffer(inputs, 128, &mut pool, &context);
    assert_eq!(outputs.len(), 2); // default outputs: trigger_out, midi_out

    let trigger = outputs.get(0).unwrap().as_audio().unwrap();
    assert_eq!(trigger.as_raw()[0], 0.0);
}

#[test]
fn bench_arranger_process() {
    tonband::buffer_pool::set_allow_pool_expansion(true);
    let mut node = ArrangerNode::default();
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::default();

    // Add many clips
    for i in 0..100 {
        node.state.clips.push(Clip {
            start_beat: f64::from(i) * 4.0,
            length_beats: 4.0,
            start_bar: 0,
            length_bars: 0,
            track_target: 0,
            data: ClipData::String("test".into()),
            preset_override: None,
            detected_bpm: None,
            target_duration_beats: None,
            fade_in_beats: 0.0,
            fade_out_beats: 0.0,
            warp_mode: WarpMode::None,
            warp_markers: vec![],
            pitch_curve: None,
            length_override: None,
            dynamic_length_variations: vec![],
        });
    }

    // Add some automation curves
    for i in 0..10 {
        node.state
            .automation_curves
            .push(tonband::data_model::arranger::AutomationCurve {
                node_target: NodeId::new(),
                target_param: ParameterId::Custom(format!("param_{i}").into()),
                lane: tonband::data_model::AutomationLane {
                    points: vec![
                        tonband::data_model::automation::AutomationPoint {
                            position_beats: 0.0,
                            value: 0.0,
                            curve: tonband::data_model::automation::CurveType::Linear,
                        },
                        tonband::data_model::automation::AutomationPoint {
                            position_beats: 1000.0,
                            value: 1.0,
                            curve: tonband::data_model::automation::CurveType::Linear,
                        },
                    ],
                    loop_start_idx: None,
                    loop_end_idx: None,
                },
            });
    }

    // Process once to stabilize
    let mut inputs = DataBatch::new(vec![]);
    inputs.push(DataValue::Audio(pool.get_audio_buffer(128, 1)));
    node.process_buffer(inputs, 128, &mut pool, &context);

    let start = Instant::now();
    for i in 0..1000 {
        let mut in_batch = DataBatch::new(vec![]);
        let mut pos_buf = pool.get_audio_buffer(128, 1);
        pos_buf.as_raw_mut().fill(i as f32); // advancing pos
        in_batch.push(DataValue::Audio(pos_buf));
        node.process_buffer(in_batch, 128, &mut pool, &context);
    }
    let duration = start.elapsed();
    println!("Arranger 1000x128 frames (100 clips, 10 curves): {duration:?}");
}
