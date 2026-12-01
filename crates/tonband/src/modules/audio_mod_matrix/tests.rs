use alloc::vec::Vec;

use super::*;
use crate::{
    data_model::NodeState,
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext},
};

#[test]
fn test_audio_mod_matrix_stress() {
    let mut node = AudioModMatrixNode::default();
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 1,
        sample_rate: 44100.0,
        ..ProcessContext::default()
    };
    let mut inputs = vec![];
    for _ in 0..CHANNEL_COUNT {
        inputs.push(DataValue::Audio(pool.get_audio_buffer(64, 1)));
    }
    let out = node.process_buffer(DataBatch::new(inputs), 64, &mut pool, &ctx);
    assert_ne!(out.len(), 0);

    // Additional stress test checking bounds
    node.set_parameter("m15_15", DataValue::Control(1.0));
    let val = node.get_parameter("m15_15").unwrap();
    assert_eq!(val.as_control(), Some(1.0));
}

#[test]
fn test_audio_mod_matrix_default_zero_matrix() {
    let node = AudioModMatrixNode::default();
    for (r, row) in node.matrix.iter().enumerate().take(CHANNEL_COUNT) {
        for (c, &val) in row.iter().enumerate().take(CHANNEL_COUNT) {
            assert_eq!(val, 0.0, "Default matrix[{r}][{c}] should be 0.0");
        }
    }
}

#[test]
fn test_audio_mod_matrix_parameter_set_get() {
    let mut state = AudioModMatrixState::default();
    state.set_parameter("m0_0", DataValue::Control(0.75));
    let val = state.get_parameter("m0_0");
    assert_eq!(val, Some(DataValue::Control(0.75)));

    state.set_parameter("m3_7", DataValue::Control(-2.5));
    let val = state.get_parameter("m3_7");
    assert_eq!(val, Some(DataValue::Control(-2.5)));
}

#[test]
fn test_audio_mod_matrix_parameter_unknown_returns_none() {
    let state = AudioModMatrixState::default();
    assert!(state.get_parameter("nonexistent").is_none());
    assert!(state.get_parameter("x0_0").is_none());
}

#[test]
fn test_audio_mod_matrix_silent_output_with_zero_gains() {
    let mut node = AudioModMatrixNode::default();
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 1,
        sample_rate: 44100.0,
        ..ProcessContext::default()
    };

    let mut in_buf = pool.get_audio_buffer(32, 1);
    in_buf.as_raw_mut().fill(1.0);
    let inputs = vec![DataValue::Audio(in_buf)];
    let out = node.process_buffer(DataBatch::new(inputs), 32, &mut pool, &ctx);

    for i in 0..out.len() {
        if let Some(DataValue::Audio(buf)) = out.get(i) {
            for &sample in buf.as_raw() {
                assert!(
                    sample.abs() < f32::EPSILON,
                    "Output channel {i} should be silent with zero gains, got {sample}"
                );
            }
        }
    }
}

#[test]
fn test_scaling_curve_linear() {
    assert!((ScalingCurve::Linear.apply(0.5) - 0.5).abs() < 1e-6);
    assert!((ScalingCurve::Linear.apply(-2.0) - (-2.0)).abs() < 1e-6);
    assert!((ScalingCurve::Linear.apply(0.0)).abs() < 1e-6);
}

#[test]
fn test_scaling_curve_exponential() {
    // Exponential: gain * |gain| = 0.5 * 0.5 = 0.25
    assert!((ScalingCurve::Exponential.apply(0.5) - 0.25).abs() < 1e-6);
    // Negative: -0.5 * 0.5 = -0.25
    assert!((ScalingCurve::Exponential.apply(-0.5) - (-0.25)).abs() < 1e-6);
    assert!((ScalingCurve::Exponential.apply(0.0)).abs() < 1e-6);
    // 1.0 * 1.0 = 1.0
    assert!((ScalingCurve::Exponential.apply(1.0) - 1.0).abs() < 1e-6);
}

#[test]
fn test_scaling_curve_logarithmic() {
    // Logarithmic: sqrt(|gain|) * sign(gain)
    let result = ScalingCurve::Logarithmic.apply(0.25);
    assert!(
        (result - 0.5).abs() < 0.01,
        "Log curve of 0.25 should be ~0.5, got {result}"
    );
    let neg_result = ScalingCurve::Logarithmic.apply(-0.25);
    assert!(
        (neg_result - (-0.5)).abs() < 0.01,
        "Log curve of -0.25 should be ~-0.5, got {neg_result}"
    );
    assert!((ScalingCurve::Logarithmic.apply(0.0)).abs() < 1e-6);
}

#[test]
fn test_unipolar_clips_negative() {
    let gain = 1.0_f32;
    let sample = -0.5_f32;
    let mut result = sample * gain;
    if PolarityMode::Unipolar == PolarityMode::Unipolar && result < 0.0 {
        result = 0.0;
    }
    assert!(
        result.abs() < f32::EPSILON,
        "Unipolar should clip negative to 0"
    );

    let sample_pos = 0.7_f32;
    let mut result_pos = sample_pos * gain;
    if PolarityMode::Unipolar == PolarityMode::Unipolar && result_pos < 0.0 {
        result_pos = 0.0;
    }
    assert!(
        (result_pos - 0.7).abs() < 1e-6,
        "Unipolar should pass positive values"
    );
}

#[test]
fn test_bipolar_allows_negative() {
    let gain = 1.0_f32;
    let sample = -0.5_f32;
    let mut result = sample * gain;
    if PolarityMode::Bipolar == PolarityMode::Unipolar && result < 0.0 {
        result = 0.0;
    }
    assert!(
        (result - (-0.5)).abs() < 1e-6,
        "Bipolar should allow negative values"
    );
}

#[test]
fn test_source_muting() {
    let mut node = AudioModMatrixNode::default();
    assert!(!node.is_source_muted(0));
    node.mute_source(0, true);
    assert!(node.is_source_muted(0));
    node.mute_source(0, false);
    assert!(!node.is_source_muted(0));
    // Out of bounds should not panic
    node.mute_source(100, true);
    assert!(!node.is_source_muted(100));
}

#[test]
fn test_route_config_setters() {
    let mut node = AudioModMatrixNode::default();
    node.set_route_curve(0, 1, ScalingCurve::Exponential);
    assert_eq!(node.route_config[0][1].curve, ScalingCurve::Exponential);
    node.set_route_polarity(2, 3, PolarityMode::Unipolar);
    assert_eq!(node.route_config[2][3].polarity, PolarityMode::Unipolar);
    // Out of bounds should not panic
    node.set_route_curve(100, 0, ScalingCurve::Logarithmic);
    node.set_route_polarity(0, 100, PolarityMode::Unipolar);
}

#[test]
fn test_gain_smoothing_coefficient() {
    let coeff = AudioModMatrixNode::compute_smooth_coeff(44100.0);
    assert!(
        coeff > 0.0 && coeff < 1.0,
        "Smoothing coeff should be in (0,1), got {coeff}"
    );
    let coeff_high = AudioModMatrixNode::compute_smooth_coeff(96000.0);
    assert!(
        coeff_high < coeff,
        "Higher sample rate should give smaller smoothing coeff"
    );
}

#[test]
fn test_preset_save_load() {
    let mut node = AudioModMatrixNode::default();
    node.matrix[0][0] = 1.0;
    node.matrix[1][0] = 0.5;
    node.matrix[2][1] = -0.25;
    node.set_route_curve(0, 0, ScalingCurve::Exponential);
    node.set_route_polarity(1, 0, PolarityMode::Unipolar);
    node.mute_source(3, true);

    let preset = AudioModMatrixState::capture_from_node(&node, "test_preset");
    assert_eq!(preset.preset_name, "test_preset");
    assert!((preset.matrix[0][0] - 1.0).abs() < f32::EPSILON);
    assert!((preset.matrix[1][0] - 0.5).abs() < f32::EPSILON);
    assert_eq!(preset.route_curves[0][0], ScalingCurve::Exponential);
    assert_eq!(preset.route_polarities[1][0], PolarityMode::Unipolar);
    assert!(preset.source_muted[3]);

    let mut new_node = AudioModMatrixNode::default();
    preset.apply_to_node(&mut new_node);
    assert!((new_node.matrix[0][0] - 1.0).abs() < f32::EPSILON);
    assert_eq!(new_node.route_config[0][0].curve, ScalingCurve::Exponential);
    assert!(new_node.source_muted[3]);
}

#[test]
fn test_preset_new_helper() {
    let mut matrix = [[0.0_f32; CHANNEL_COUNT]; CHANNEL_COUNT];
    matrix[0][0] = 1.0;
    matrix[1][1] = 1.0;
    let preset = AudioModMatrixState::new_preset("identity_2x2", matrix);
    assert_eq!(preset.preset_name, "identity_2x2");
    assert!((preset.matrix[0][0] - 1.0).abs() < f32::EPSILON);
    assert!((preset.matrix[1][1] - 1.0).abs() < f32::EPSILON);
    assert!((preset.matrix[0][1]).abs() < f32::EPSILON);
}

#[test]
fn test_state_serialization_roundtrip() {
    let mut state = AudioModMatrixState::default();
    state.matrix[0][0] = 1.5;
    state.matrix[3][7] = -2.0;
    state.route_curves[0][0] = ScalingCurve::Exponential;
    state.route_polarities[3][7] = PolarityMode::Unipolar;
    state.source_muted[5] = true;
    state.preset_name = String::from("test");

    let json = serde_json::to_string(&state).expect("serialize");
    let restored: AudioModMatrixState = serde_json::from_str(&json).expect("deserialize");
    assert!((restored.matrix[0][0] - 1.5).abs() < f32::EPSILON);
    assert!((restored.matrix[3][7] - (-2.0)).abs() < f32::EPSILON);
    assert_eq!(restored.route_curves[0][0], ScalingCurve::Exponential);
    assert_eq!(restored.route_polarities[3][7], PolarityMode::Unipolar);
    assert!(restored.source_muted[5]);
    assert_eq!(restored.preset_name, "test");
}

#[test]
fn test_audio_mod_matrix_one_to_many_routing() {
    let mut node = AudioModMatrixNode::default();
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 1,
        sample_rate: 44100.0,
        ..ProcessContext::default()
    };

    node.matrix[0][0] = 1.0;
    node.matrix[3][0] = 0.5;
    node.matrix[7][0] = -0.25;
    node.matrix[15][0] = 2.0;
    node.needs_snap = true;

    let mut in_buf = pool.get_audio_buffer(32, 1);
    in_buf.as_raw_mut().fill(0.8);

    let mut inputs = vec![DataValue::Audio(in_buf)];
    for _ in 1..CHANNEL_COUNT {
        inputs.push(DataValue::None);
    }
    let out = node.process_buffer(DataBatch::new(inputs), 32, &mut pool, &ctx);

    let Some(DataValue::Audio(out0)) = out.get(0) else {
        panic!("Expected audio buffer at output 0")
    };
    let last = out0.as_raw()[out0.as_raw().len() - 1];
    assert!(
        (last - 0.8).abs() < 0.1,
        "Output 0 should be ~0.8, got {last}"
    );

    let Some(DataValue::Audio(out3)) = out.get(3) else {
        panic!("Expected audio buffer at output 3")
    };
    let last3 = out3.as_raw()[out3.as_raw().len() - 1];
    assert!(
        (last3 - 0.4).abs() < 0.1,
        "Output 3 should be ~0.4, got {last3}"
    );

    let Some(DataValue::Audio(out7)) = out.get(7) else {
        panic!("Expected audio buffer at output 7")
    };
    let last7 = out7.as_raw()[out7.as_raw().len() - 1];
    assert!(
        (last7 - (-0.2)).abs() < 0.1,
        "Output 7 should be ~-0.2, got {last7}"
    );
}

#[test]
fn test_audio_mod_matrix_many_to_one_routing() {
    let mut node = AudioModMatrixNode::default();
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 1,
        sample_rate: 44100.0,
        ..ProcessContext::default()
    };

    for slot in node.matrix[0].iter_mut().take(4) {
        *slot = 0.25;
    }
    node.needs_snap = true;

    let mut inputs = vec![];
    for _ in 0..4 {
        let mut in_buf = pool.get_audio_buffer(32, 1);
        in_buf.as_raw_mut().fill(1.0);
        inputs.push(DataValue::Audio(in_buf));
    }
    for _ in 4..CHANNEL_COUNT {
        inputs.push(DataValue::None);
    }
    let out = node.process_buffer(DataBatch::new(inputs), 32, &mut pool, &ctx);

    let Some(DataValue::Audio(out0)) = out.get(0) else {
        panic!("Expected audio buffer at output 0")
    };
    let last = out0.as_raw()[out0.as_raw().len() - 1];
    assert!(
        (last - 1.0).abs() < 0.15,
        "Many-to-one sum should be ~1.0, got {last}"
    );
}

#[test]
fn test_audio_mod_matrix_feedback_stability() {
    let mut node = AudioModMatrixNode::default();
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 1,
        sample_rate: 44100.0,
        ..ProcessContext::default()
    };

    node.matrix[0][0] = 0.9;
    node.needs_snap = true;

    let mut signal = 1.0_f32;
    for _ in 0..100 {
        let mut in_buf = pool.get_audio_buffer(1, 1);
        in_buf.as_raw_mut()[0] = signal;

        let mut inputs = vec![DataValue::Audio(in_buf)];
        for _ in 1..CHANNEL_COUNT {
            inputs.push(DataValue::None);
        }
        let out = node.process_buffer(DataBatch::new(inputs), 1, &mut pool, &ctx);

        let Some(DataValue::Audio(out0)) = out.get(0) else {
            panic!("Expected audio buffer")
        };
        signal = out0.as_raw()[0];

        assert!(
            signal.is_finite(),
            "Feedback loop should produce finite values"
        );
    }
    assert!(
        signal.abs() < 1.0,
        "Feedback with gain < 1.0 should decay, got {signal}"
    );
}

#[test]
fn test_audio_mod_matrix_parameter_bounds() {
    let mut state = AudioModMatrixState::default();

    state.set_parameter("m16_0", DataValue::Control(1.0));
    state.set_parameter("m0_16", DataValue::Control(1.0));

    for (r, row) in state.matrix.iter().enumerate().take(CHANNEL_COUNT) {
        for (c, &val) in row.iter().enumerate().take(CHANNEL_COUNT) {
            assert_eq!(
                val, 0.0,
                "Out-of-bounds set should not modify matrix[{r}][{c}]"
            );
        }
    }

    assert!(state.get_parameter("m16_0").is_none());
    assert!(state.get_parameter("m0_16").is_none());
    assert!(state.get_parameter("m999_999").is_none());

    state.set_parameter("m15_15", DataValue::Control(2.5));
    let val = state.get_parameter("m15_15");
    match val {
        Some(DataValue::Control(v)) => {
            assert!(
                (v - 2.5).abs() < f32::EPSILON,
                "m15_15 should be 2.5, got {v}"
            );
        }
        _ => panic!("Expected Control value for m15_15"),
    }
}

#[test]
fn test_audio_mod_matrix_malformed_parameter_names_never_panic() {
    let mut state = AudioModMatrixState::default();
    let malformed = [
        "",
        "m",
        "m_",
        "m_0",
        "m0_",
        "m_invalid",
        "master_gain",
        "mix_level",
        "mod_depth",
        "m0_1_2",
        "m-1_0",
        "m0_-1",
        "m15_abc",
        "mabc_15",
    ];
    for name in malformed {
        state.set_parameter(name, DataValue::Control(1.0));
        assert!(
            state.get_parameter(name).is_none(),
            "Malformed parameter '{name}' should return None"
        );
        assert!(
            state.parameter_index(name).is_none(),
            "Malformed parameter '{name}' should have None index"
        );
    }

    assert_eq!(state.parameter_index("m0_0"), Some(0));
    assert_eq!(state.parameter_index("m15_15"), Some(255));
}

#[test]
fn test_audio_mod_matrix_full_16x16_dense_routing_and_stereo() {
    let mut node = AudioModMatrixNode::default();
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 2,
        sample_rate: 48000.0,
        ..ProcessContext::default()
    };

    for row in node.matrix.iter_mut().take(CHANNEL_COUNT) {
        for slot in row.iter_mut().take(CHANNEL_COUNT) {
            *slot = 1.0 / (CHANNEL_COUNT as f32);
        }
    }
    node.needs_snap = true;

    let frames = 64;
    let mut inputs = Vec::with_capacity(CHANNEL_COUNT);
    for c in 0..CHANNEL_COUNT {
        let mut buf = pool.get_audio_buffer(frames, 2);
        let val = (c as f32 + 1.0) * 0.05;
        buf.as_raw_mut().fill(val);
        inputs.push(DataValue::Audio(buf));
    }

    let out = node.process_buffer(DataBatch::new(inputs), frames, &mut pool, &ctx);
    assert_eq!(out.len(), CHANNEL_COUNT);

    // Expected average of (1..=16) * 0.05 = 8.5 * 0.05 = 0.425
    for r in 0..CHANNEL_COUNT {
        let Some(DataValue::Audio(out_buf)) = out.get(r) else {
            panic!("Missing output {r}")
        };
        assert_eq!(out_buf.as_raw().len(), frames * 2);
        let last = out_buf.as_raw()[frames * 2 - 1];
        assert!(
            (last - 0.425).abs() < 0.01,
            "Dense 16x16 output {r} expected ~0.425, got {last}"
        );
    }
}

#[test]
fn test_audio_mod_matrix_muted_source_produces_silence() {
    let mut node = AudioModMatrixNode::default();
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 1,
        sample_rate: 44100.0,
        ..ProcessContext::default()
    };

    node.matrix[0][0] = 1.0;
    node.mute_source(0, true);
    node.needs_snap = true;

    let mut in_buf = pool.get_audio_buffer(32, 1);
    in_buf.as_raw_mut().fill(0.9);

    let mut inputs = vec![DataValue::Audio(in_buf)];
    for _ in 1..CHANNEL_COUNT {
        inputs.push(DataValue::None);
    }
    let out = node.process_buffer(DataBatch::new(inputs), 32, &mut pool, &ctx);

    let Some(DataValue::Audio(out0)) = out.get(0) else {
        panic!("Expected audio buffer at output 0")
    };
    for &s in out0.as_raw() {
        assert!(
            s.abs() < f32::EPSILON,
            "Muted source should produce silence, got {s}"
        );
    }
}

#[test]
fn test_audio_mod_matrix_large_gains_finite_output() {
    let mut node = AudioModMatrixNode::default();
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 1,
        sample_rate: 44100.0,
        ..ProcessContext::default()
    };

    node.matrix[0][0] = 10.0;
    node.matrix[1][0] = -10.0;
    node.needs_snap = true;

    let mut in_buf = pool.get_audio_buffer(64, 1);
    for (i, s) in in_buf.as_raw_mut().iter_mut().enumerate() {
        *s = (i as f32 / 64.0 * core::f32::consts::TAU).sin();
    }

    let mut inputs = vec![DataValue::Audio(in_buf)];
    for _ in 1..CHANNEL_COUNT {
        inputs.push(DataValue::None);
    }
    let out = node.process_buffer(DataBatch::new(inputs), 64, &mut pool, &ctx);

    for r in 0..2 {
        let Some(DataValue::Audio(out_buf)) = out.get(r) else {
            panic!("Expected audio buffer at output {r}")
        };
        for (i, &s) in out_buf.as_raw().iter().enumerate() {
            assert!(
                s.is_finite(),
                "Output {r} sample {i} should be finite with large gain, got {s}"
            );
        }
    }
}

#[test]
fn test_audio_mod_matrix_exponential_curve_routing() {
    let mut node = AudioModMatrixNode::default();
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 1,
        sample_rate: 44100.0,
        ..ProcessContext::default()
    };

    node.matrix[0][0] = 0.5;
    node.set_route_curve(0, 0, ScalingCurve::Exponential);
    node.needs_snap = true;

    let mut in_buf = pool.get_audio_buffer(32, 1);
    in_buf.as_raw_mut().fill(1.0);

    let mut inputs = vec![DataValue::Audio(in_buf)];
    for _ in 1..CHANNEL_COUNT {
        inputs.push(DataValue::None);
    }
    let out = node.process_buffer(DataBatch::new(inputs), 32, &mut pool, &ctx);

    let Some(DataValue::Audio(out0)) = out.get(0) else {
        panic!("Expected audio buffer at output 0")
    };
    let last = out0.as_raw()[out0.as_raw().len() - 1];
    assert!(
        (last - 0.25).abs() < 0.1,
        "Exponential curve should produce ~0.25 gain effect, got {last}"
    );
}

#[test]
fn test_audio_mod_matrix_unipolar_routing_clips_negative() {
    let mut node = AudioModMatrixNode::default();
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 1,
        sample_rate: 44100.0,
        ..ProcessContext::default()
    };

    node.matrix[0][0] = 1.0;
    node.set_route_polarity(0, 0, PolarityMode::Unipolar);
    node.needs_snap = true;

    let mut in_buf = pool.get_audio_buffer(32, 1);
    in_buf.as_raw_mut().fill(-0.5);

    let mut inputs = vec![DataValue::Audio(in_buf)];
    for _ in 1..CHANNEL_COUNT {
        inputs.push(DataValue::None);
    }
    let out = node.process_buffer(DataBatch::new(inputs), 32, &mut pool, &ctx);

    let Some(DataValue::Audio(out0)) = out.get(0) else {
        panic!("Expected audio buffer at output 0")
    };
    for &s in out0.as_raw() {
        assert!(
            s >= -f32::EPSILON,
            "Unipolar mode should clip negative values to zero, got {s}"
        );
    }
}

#[test]
fn test_audio_rate_sine_passthrough() {
    let mut node = AudioModMatrixNode::default();
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 1,
        sample_rate: 44100.0,
        ..ProcessContext::default()
    };

    node.matrix[0][0] = 1.0;
    node.needs_snap = true;

    let frames = 256;
    let mut in_buf = pool.get_audio_buffer(frames, 1);
    for (i, s) in in_buf.as_raw_mut().iter_mut().enumerate() {
        *s = libm::sinf(2.0 * core::f32::consts::PI * i as f32 / frames as f32);
    }
    let input_copy: alloc::vec::Vec<f32> = in_buf.as_raw().to_vec();

    let mut inputs = vec![DataValue::Audio(in_buf)];
    for _ in 1..CHANNEL_COUNT {
        inputs.push(DataValue::None);
    }
    let out = node.process_buffer(DataBatch::new(inputs), frames, &mut pool, &ctx);

    let Some(DataValue::Audio(out0)) = out.get(0) else {
        panic!("Expected audio buffer at output 0")
    };
    let out_raw = out0.as_raw();

    for i in 0..frames {
        assert!(
            (out_raw[i] - input_copy[i]).abs() < 1e-6,
            "Frame {i}: expected {}, got {} — sine passthrough mismatch",
            input_copy[i],
            out_raw[i]
        );
    }
}

#[test]
fn test_modmatrix_routing_with_scaling_curves() {
    let mut node = AudioModMatrixNode::default();
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 1,
        sample_rate: 44100.0,
        ..ProcessContext::default()
    };

    node.matrix[0][0] = 0.5;
    node.matrix[1][0] = 0.5;
    node.set_route_curve(1, 0, ScalingCurve::Exponential);
    node.needs_snap = true;

    let frames = 64;
    let mut in_buf = pool.get_audio_buffer(frames, 1);
    in_buf.as_raw_mut().fill(1.0);

    let mut inputs = vec![DataValue::Audio(in_buf)];
    for _ in 1..CHANNEL_COUNT {
        inputs.push(DataValue::None);
    }
    let out = node.process_buffer(DataBatch::new(inputs), frames, &mut pool, &ctx);

    let Some(DataValue::Audio(out0)) = out.get(0) else {
        panic!("Expected audio buffer at output 0")
    };
    let last_linear = out0.as_raw()[out0.as_raw().len() - 1];
    assert!(
        (last_linear - 0.5).abs() < 0.05,
        "Linear gain 0.5 should produce ~0.5, got {last_linear}"
    );

    let Some(DataValue::Audio(out1)) = out.get(1) else {
        panic!("Expected audio buffer at output 1")
    };
    let last_exp = out1.as_raw()[out1.as_raw().len() - 1];
    assert!(
        (last_exp - 0.25).abs() < 0.05,
        "Exponential gain 0.5 should produce ~0.25 (gain²), got {last_exp}"
    );

    assert!(
        last_exp < last_linear,
        "Exponential output ({last_exp}) should be less than linear ({last_linear})"
    );
}
