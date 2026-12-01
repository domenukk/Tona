use tonarack::{
    audio::graph::{DataBatch, GraphNode},
    modules::codec_loss::CodecLossNode,
};

use crate::common::{TestContextBuilder, expect_audio_output};

#[test]
fn test_codec_loss_module_bitrate_and_masking() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = CodecLossNode::default();

    node.set_parameter("bitrate", tonarack::audio::graph::DataValue::Control(32.0));
    node.set_parameter("masking", tonarack::audio::graph::DataValue::Control(0.6));
    node.set_parameter("bandwidth", tonarack::audio::graph::DataValue::Control(0.8));

    let frames = 512;
    let mut in_buf = pool.get_audio_buffer(frames, 2);
    for i in 0..(frames * 2) {
        in_buf.as_raw_mut()[i] = 0.5;
    }

    let batch = DataBatch::new(vec![tonarack::audio::graph::DataValue::Audio(in_buf)]);

    let outputs = node
        .process_buffer(batch, frames, &mut pool, &context)
        .into_inner();
    let out_buf = expect_audio_output(&outputs, 0, frames, 2);

    for (i, &s) in out_buf.iter().enumerate() {
        assert!(s.is_finite(), "CodecLoss sample {i} must be finite");
        assert!(
            s.abs() <= 2.0,
            "CodecLoss sample {i} must be bounded, got {s}"
        );
    }
}
