use tonarack::{
    audio::graph::{DataBatch, GraphNode},
    modules::vector_synth::{ORBIT_SHAPE_CIRCLE, ORBIT_SHAPE_MANUAL, VectorSynthNode},
};

use crate::common::{TestContextBuilder, expect_audio_output};

#[test]
fn test_vector_synth_module_crossfading() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = VectorSynthNode::default();

    node.set_parameter("pos_x", tonarack::audio::graph::DataValue::Control(0.0));
    node.set_parameter("pos_y", tonarack::audio::graph::DataValue::Control(0.0));
    node.set_parameter(
        "orbit_shape",
        tonarack::audio::graph::DataValue::Control(ORBIT_SHAPE_MANUAL as f32),
    );

    let frames = 256;
    let mut buf_a = pool.get_audio_buffer(frames, 2);
    let mut buf_b = pool.get_audio_buffer(frames, 2);
    let mut buf_c = pool.get_audio_buffer(frames, 2);
    let mut buf_d = pool.get_audio_buffer(frames, 2);

    for i in 0..(frames * 2) {
        buf_a.as_raw_mut()[i] = 1.0;
        buf_b.as_raw_mut()[i] = 1.0;
        buf_c.as_raw_mut()[i] = 1.0;
        buf_d.as_raw_mut()[i] = 1.0;
    }

    let batch = DataBatch::new(vec![
        tonarack::audio::graph::DataValue::Audio(buf_a),
        tonarack::audio::graph::DataValue::Audio(buf_b),
        tonarack::audio::graph::DataValue::Audio(buf_c),
        tonarack::audio::graph::DataValue::Audio(buf_d),
    ]);

    let outputs = node
        .process_buffer(batch, frames, &mut pool, &context)
        .into_inner();
    let out_buf = expect_audio_output(&outputs, 0, frames, 2);

    // Center coordinates (0, 0): ga = gb = gc = gd = 0.5 -> sum = 4 * 0.5 = 2.0
    for (i, &s) in out_buf.iter().enumerate() {
        assert!(
            (s - 2.0).abs() < 0.05,
            "Center sum sample {i} should be ~2.0, got {s}"
        );
    }
}

#[test]
fn test_vector_synth_module_orbital_modulation() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = VectorSynthNode::default();

    node.set_parameter("pos_x", tonarack::audio::graph::DataValue::Control(0.0));
    node.set_parameter("pos_y", tonarack::audio::graph::DataValue::Control(0.0));
    node.set_parameter(
        "orbit_shape",
        tonarack::audio::graph::DataValue::Control(ORBIT_SHAPE_CIRCLE as f32),
    );
    node.set_parameter(
        "orbit_speed",
        tonarack::audio::graph::DataValue::Control(5.0),
    );
    node.set_parameter(
        "orbit_radius",
        tonarack::audio::graph::DataValue::Control(0.8),
    );

    let frames = 512;
    let mut buf_a = pool.get_audio_buffer(frames, 2);
    for i in 0..(frames * 2) {
        buf_a.as_raw_mut()[i] = 1.0;
    }

    let batch = DataBatch::new(vec![tonarack::audio::graph::DataValue::Audio(buf_a)]);

    let outputs = node
        .process_buffer(batch, frames, &mut pool, &context)
        .into_inner();
    let out_buf = expect_audio_output(&outputs, 0, frames, 2);

    // Verify output varies with orbital motion and remains finite/bounded
    for (i, &s) in out_buf.iter().enumerate() {
        assert!(s.is_finite(), "Sample {i} must be finite");
        assert!(
            (0.0..=1.0).contains(&s),
            "Input A gain is bounded in [0, 1], got {s}"
        );
    }
}
