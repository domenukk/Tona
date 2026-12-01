use tonarack::{
    audio::graph::{DataValue, GraphNode},
    modules::euclidean::EuclideanSequencerNode,
};

use crate::common::{TestContextBuilder, create_control_input};

#[test]
fn test_euclidean_sequencer_generation() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = EuclideanSequencerNode::new();
    let total_frames = 44100;
    let chunk_size = 1024;
    let mut processed_frames = 0;
    let mut max_val = 0.0f32;

    while processed_frames < total_frames {
        let frames = (total_frames - processed_frames).min(chunk_size);

        let inputs = vec![
            create_control_input(120.0), // clock bpm
            create_control_input(8.0),   // steps
            create_control_input(3.0),   // hits
            create_control_input(0.0),   // offset
            create_control_input(1.0),   // probability
        ];
        let batch = tonarack::audio::graph::DataBatch::new(inputs);

        let mut outputs = node
            .process_buffer(batch, frames, &mut pool, &context)
            .into_inner();

        assert_eq!(outputs.len(), 1, "Euclidean produced no outputs");

        if let DataValue::Audio(buf) = outputs.remove(0) {
            let chunk_max = buf.as_raw().iter().fold(0.0f32, |a, &b| a.max(b.abs()));
            max_val = max_val.max(chunk_max);
            pool.return_audio_buffer(buf);
        } else {
            panic!("Euclidean output was not Audio");
        }

        processed_frames += frames;
    }

    assert!(max_val > 0.0, "Euclidean sequencer produced empty triggers");
}
