use bevy::prelude::*;
use tonarack::{
    audio::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext, Transport},
    modules::amplifier::AmplifierNode,
};

#[test]
fn test_audio_buffer_has_pan() {
    let mut pool = AudioBufferPool::new();
    let frames = 64;
    let mut buf = pool.get_audio_buffer(frames, 2);

    assert_eq!(buf.pan, 0.0);
    buf.set_pan(0.5);
    assert_eq!(buf.pan, 0.5);

    // Ensure set_pan clamps
    buf.set_pan(2.0);
    assert_eq!(buf.pan, 1.0);
    buf.set_pan(-2.0);
    assert_eq!(buf.pan, -1.0);
}

#[test]
fn test_pan_node_lazy_application() {
    let mut node = AmplifierNode::default();
    let mut pool = AudioBufferPool::new();
    let mono_context = ProcessContext {
        hardware_input: None,
        sample_rate: 44100.0,
        channels: 1,
        transport: &Transport::default(),
        delta_time: 1.0 / 44100.0,
        parameters: &[],
        ..Default::default()
    };

    // Case 1: Mono Input, Mono Context, Static Pan -> Returns Mono with lazy pan
    let frames = 64;
    let mut in_buf = pool.get_audio_buffer(frames, 1);
    in_buf.fill(1.0);

    node.pan = -0.5;
    let inputs = DataBatch::new(vec![DataValue::Audio(in_buf)]);
    let outputs = node
        .process_buffer(inputs, frames, &mut pool, &mono_context)
        .into_inner();

    match &outputs[0] {
        DataValue::Audio(out) => {
            assert_eq!(out.channels(), 1, "Should return Mono buffer with lazy pan");
            assert_eq!(out.pan, -0.5, "Should have pan applied");

            // Mix into stereo to verify the math
            let mut dest = pool.get_audio_buffer(frames, 2);
            dest.fill(0.0);
            dest.mix_from(out, 1.0).unwrap();

            let l = dest.get(0, 0).unwrap();
            let r = dest.get(0, 1).unwrap();
            assert!(
                (l - 0.923_879_5).abs() < 1e-4,
                "Left should be ~0.9238, got {l}"
            );
            assert!(
                (r - 0.382_695_7).abs() < 1e-4,
                "Right should be ~0.3826, got {r}"
            );
        }
        _ => panic!("Expected Audio"),
    }

    // Case 2: Mono Input, Stereo Context, Static Pan -> Upmixes directly to 2-channel stereo
    let stereo_context = ProcessContext {
        channels: 2,
        ..mono_context
    };
    let mut in_buf2 = pool.get_audio_buffer(frames, 1);
    in_buf2.fill(1.0);
    node.pan = -0.5;
    let outputs2 = node
        .process_buffer(
            DataBatch::new(vec![DataValue::Audio(in_buf2)]),
            frames,
            &mut pool,
            &stereo_context,
        )
        .into_inner();
    match &outputs2[0] {
        DataValue::Audio(out) => {
            assert_eq!(
                out.channels(),
                2,
                "Should return Stereo buffer in stereo context"
            );
            let l = out.get(0, 0).unwrap();
            let r = out.get(0, 1).unwrap();
            assert!(
                (l - 0.923_879_5).abs() < 1e-4,
                "Left should be ~0.9238, got {l}"
            );
            assert!(
                (r - 0.382_695_7).abs() < 1e-4,
                "Right should be ~0.3826, got {r}"
            );
        }
        _ => panic!("Expected Audio"),
    }
}

#[test]
fn test_mix_from_lazy_pan_mono_to_stereo() {
    // Verify that mixing a Panned Mono buffer into Stereo works
    let mut pool = AudioBufferPool::new();
    let frames = 64;

    // Dest: Stereo, Silent
    let mut dest = pool.get_audio_buffer(frames, 2);
    dest.fill(0.0);

    // Source: Mono, Value 1.0, Pan -1.0 (Left)
    let mut src = pool.get_audio_buffer(frames, 1);
    src.fill(1.0);
    src.set_pan(-1.0);

    // Mix
    dest.mix_from(&src, 1.0).unwrap();

    let l = dest.get(0, 0).unwrap();
    let r = dest.get(0, 1).unwrap();

    assert!((l - 1.0).abs() < 1e-4, "Left should be 1.0, got {l}");
    assert!((r - 0.0).abs() < 1e-4, "Right should be 0.0, got {r}");

    // Test Center Pan (0.0)
    dest.fill(0.0);
    src.set_pan(0.0);
    dest.mix_from(&src, 1.0).unwrap();

    let l = dest.get(0, 0).unwrap();
    let r = dest.get(0, 1).unwrap();
    // 0.707...
    assert!(
        (l - std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-4,
        "Left should be ~0.707, got {l}"
    );
    assert!(
        (r - std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-4,
        "Right should be ~0.707, got {r}"
    );
}
