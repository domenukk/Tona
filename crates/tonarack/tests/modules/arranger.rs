use tonarack::{
    audio::graph::{DataBatch, GraphNode},
    modules::arranger::ArrangerNode,
};

use crate::common::{TestContextBuilder, expect_audio_output};

#[test]
fn test_arranger_empty_state() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = ArrangerNode::default();
    let frames = 64;

    // Provide position ramp (0.0 to 1.0)
    let mut pos_buf = pool.get_audio_buffer(frames, 1);
    let pos_slice = pos_buf.as_raw_mut();
    for (i, p) in pos_slice[..frames].iter_mut().enumerate() {
        *p = (i as f32) / (frames as f32);
    }

    let mut inputs = DataBatch::new(vec![]);
    inputs.push(tonarack::audio::graph::DataValue::Audio(pos_buf));

    let outputs = node
        .process_buffer(inputs, frames, &mut pool, &context)
        .into_inner();

    // Output 0 is trigger_out (Clip Triggers)
    let trigger_out = expect_audio_output(&outputs, 0, frames, 1);

    // Expect all zeros because there are no clips
    for val in trigger_out {
        assert_eq!(val, 0.0);
    }
}
