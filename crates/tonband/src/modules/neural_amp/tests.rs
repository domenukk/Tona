//! Unit tests for pure-Rust `.nam` parsing, activations, architectures, signal chain,
//! and `NeuralAmpNode` RT-safe swapping.

use alloc::{string::String, vec};

use super::{
    NAM_UNKNOWN_EXPECTED_SAMPLE_RATE, NamDspModel, NamError, NamLoadedMessage, NamMetadata,
    NeuralAmpNode, NeuralAmpState, OversampleFactor,
    activations::{GatingMode, LayerActivationSpec, NamActivation, apply_layer_activation},
    layers::{PlanarSlice, PlanarSliceMut},
    oversampler::HiirChannelOversampler,
    signal_chain::{
        DC_BLOCKER_CUTOFF_HZ, FirstOrderDcBlocker, NamInputNoiseGate, NamToneStack,
        compute_input_calibration_gain, compute_loudness_normalization_gain, db_to_linear,
    },
    validate_nam_version,
};
use crate::{data_model::NodeState as _, graph::GraphNode as _};

#[test]
fn version_validation_accepts_0_5_to_0_7_and_rejects_out_of_range() {
    assert_eq!(validate_nam_version("0.5.0"), Ok((0, 5, 0)));
    assert_eq!(validate_nam_version("0.5.4"), Ok((0, 5, 4)));
    assert_eq!(validate_nam_version("0.6.0"), Ok((0, 6, 0)));
    assert_eq!(validate_nam_version("0.7.0"), Ok((0, 7, 0)));
    assert_eq!(validate_nam_version("0.7.2"), Ok((0, 7, 2)));
    assert!(matches!(
        validate_nam_version("0.4.9"),
        Err(NamError::UnsupportedVersion(_))
    ));
    assert!(matches!(
        validate_nam_version("0.8.0"),
        Err(NamError::UnsupportedVersion(_))
    ));
    assert!(matches!(
        validate_nam_version("1.0.0"),
        Err(NamError::UnsupportedVersion(_))
    ));
    assert!(matches!(
        validate_nam_version("0.5"),
        Err(NamError::UnsupportedVersion(_))
    ));
}

#[test]
fn linear_model_fir_impulse_and_bias_match_exact_math() {
    let json = r#"{
        "version": "0.5.4",
        "architecture": "Linear",
        "config": { "receptive_field": 3, "bias": true },
        "weights": [0.5, -0.25, 0.125, 0.1]
    }"#;
    let mut model = NamDspModel::from_json_str(json, 64).expect("valid linear .nam");
    assert_eq!(
        model.expected_sample_rate(),
        NAM_UNKNOWN_EXPECTED_SAMPLE_RATE
    );
    model.prepare_and_prewarm(48_000.0, 64);

    let input = [1.0_f32, 0.0, 0.0, 0.0];
    let mut output = [0.0_f32; 4];
    model.process_mono(&input, &mut output);
    assert!((output[0] - 0.6).abs() < 1.0e-6);
    assert!((output[1] - (-0.15)).abs() < 1.0e-6);
    assert!((output[2] - 0.225).abs() < 1.0e-6);
    assert!((output[3] - 0.1).abs() < 1.0e-6);
}

#[test]
fn convnet_with_folded_batchnorm_and_relu_produces_exact_values() {
    // 1 block, C=1, K=2, d=1, batchnorm=true -> conv weights [0.5, 1.0],
    // bn: mean=0.25, var=0.75, weight=2.0, bias=0.1, eps=0.25 => scale=2.0, loc=-0.4
    // head: weight=[1.5], bias=[0.05]
    let json = r#"{
        "version": "0.5.4",
        "sample_rate": 48000,
        "architecture": "ConvNet",
        "config": {
            "channels": 1,
            "dilations": [1],
            "batchnorm": true,
            "activation": "ReLU"
        },
        "weights": [0.5, 1.0, 0.25, 0.75, 2.0, 0.1, 0.25, 1.5, 0.05]
    }"#;
    let mut model = NamDspModel::from_json_str(json, 16).expect("valid convnet .nam");
    model.prepare_and_prewarm(48_000.0, 16);

    let input = [0.5_f32, 0.2, 0.0];
    let mut output = [0.0_f32; 3];
    model.process_mono(&input, &mut output);
    // t=0: conv=1.0*0.5=0.5, bn=2*0.5-0.4=0.6, relu=0.6, head=1.5*0.6+0.05=0.95
    // t=1: conv=0.5*0.5+1.0*0.2=0.45, bn=0.5, head=0.80
    // t=2: conv=0.5*0.2=0.1, bn=-0.2 -> relu=0.0, head=0.05
    assert!((output[0] - 0.95).abs() < 1.0e-6);
    assert!((output[1] - 0.80).abs() < 1.0e-6);
    assert!((output[2] - 0.05).abs() < 1.0e-6);
}

#[test]
fn sequential_model_chains_two_linear_stages() {
    let json = r#"{
        "version": "0.7.0",
        "sample_rate": 48000,
        "architecture": "Sequential",
        "weights": [],
        "config": {
            "models": [
                {
                    "version": "0.5.4",
                    "sample_rate": 48000,
                    "architecture": "Linear",
                    "config": { "receptive_field": 2, "bias": false },
                    "weights": [1.0, 1.0]
                },
                {
                    "version": "0.5.4",
                    "sample_rate": 48000,
                    "architecture": "Linear",
                    "config": { "receptive_field": 2, "bias": false },
                    "weights": [0.5, -0.5]
                }
            ]
        }
    }"#;
    let mut model = NamDspModel::from_json_str(json, 16).expect("valid sequential .nam");
    model.prepare_and_prewarm(48_000.0, 16);
    let input = [1.0_f32, 0.0, 0.0, 0.0];
    let mut output = [0.0_f32; 4];
    model.process_mono(&input, &mut output);
    // (1 + z^-1) * (0.5 - 0.5 z^-1) = 0.5 + 0 z^-1 - 0.5 z^-2
    assert!((output[0] - 0.5).abs() < 1.0e-6);
    assert!(output[1].abs() < 1.0e-6);
    assert!((output[2] - (-0.5)).abs() < 1.0e-6);
    assert!(output[3].abs() < 1.0e-6);
}

#[test]
fn weight_mismatch_fails_loudly() {
    let json = r#"{
        "version": "0.5.4",
        "architecture": "Linear",
        "config": { "receptive_field": 4, "bias": false },
        "weights": [1.0, 0.0]
    }"#;
    assert!(matches!(
        NamDspModel::from_json_str(json, 16),
        Err(NamError::WeightCountMismatch { .. })
    ));
}

#[test]
fn calibration_loudness_dc_blocker_tone_stack_and_oversampler_behave_cleanly() {
    let meta = NamMetadata {
        loudness_db: Some(-24.0),
        input_level_dbu: Some(15.0),
        ..NamMetadata::default()
    };
    assert!(
        (compute_loudness_normalization_gain(true, -18.0, &meta) - db_to_linear(6.0)).abs()
            < 1.0e-5
    );
    assert!((compute_loudness_normalization_gain(false, -18.0, &meta) - 1.0).abs() < 1.0e-6);
    assert!(
        (compute_input_calibration_gain(true, 12.0, &meta) - db_to_linear(-3.0)).abs() < 1.0e-5
    );
    assert!((compute_input_calibration_gain(false, 12.0, &meta) - 1.0).abs() < 1.0e-6);

    let mut dc = FirstOrderDcBlocker::new(48_000.0, DC_BLOCKER_CUTOFF_HZ);
    let mut last = 1.0_f32;
    for _ in 0..48_000 {
        last = dc.process_sample(1.0);
    }
    assert!(
        last.abs() < 1.0e-4,
        "5 Hz DC blocker should remove DC, got {last}"
    );

    let mut tone = NamToneStack::new(48_000.0);
    assert!(tone.is_flat());
    tone.update_gains(3.0, -2.0, 1.5);
    assert!(!tone.is_flat());
    assert!(tone.process_sample(0.5).is_finite());

    let mut gate = NamInputNoiseGate::new(48_000.0);
    assert!((gate.next_gain(0.0, -100.0) - 1.0).abs() < 1.0e-6);

    let mut os = HiirChannelOversampler::new(64);
    let base = vec![0.25_f32; 64];
    let mut up = vec![0.0_f32; 256];
    let mut down = vec![0.0_f32; 64];
    for _ in 0..8 {
        os.upsample(OversampleFactor::X4, &base, &mut up);
        os.decimate(OversampleFactor::X4, &up, &mut down);
    }
    assert!((down[63] - 0.25).abs() < 1.0e-3);
}

#[test]
fn gating_and_blending_activations_match_spec() {
    let z_in = [0.5_f32, -0.5, 0.0, 2.0];
    let mut z_out = [0.0_f32; 2];
    apply_layer_activation(
        LayerActivationSpec {
            mode: GatingMode::Gated,
            primary: &NamActivation::Relu,
            secondary: &NamActivation::Sigmoid,
        },
        PlanarSlice {
            data: &z_in,
            stride: 2,
        },
        PlanarSliceMut {
            data: &mut z_out,
            stride: 2,
        },
        1,
        2,
    );
    assert!((z_out[0] - 0.25).abs() < 1.0e-6);
    assert!(z_out[1].abs() < 1.0e-6);
}

#[test]
fn node_swaps_precompiled_message_and_roundtrips_state() {
    let json = r#"{
        "version": "0.5.4",
        "sample_rate": 48000,
        "architecture": "Linear",
        "metadata": { "name": "Unit Test Model" },
        "config": { "receptive_field": 1, "bias": false },
        "weights": [0.75]
    }"#;
    let mut node = NeuralAmpNode::default();
    node.activate(48_000.0, 64);
    let msg = NamLoadedMessage::compile_from_json(
        Some(String::from("models/test.nam")),
        json,
        48_000.0,
        64,
    )
    .expect("compile message");
    node.handle_message(crate::graph::GraphMessage::Custom(msg));
    assert_eq!(
        node.get_string_parameter("model_path").as_deref(),
        Some("models/test.nam")
    );
    assert_eq!(
        node.get_string_parameter("architecture").as_deref(),
        Some("Linear")
    );
    assert_eq!(
        node.get_string_parameter("model_name").as_deref(),
        Some("Unit Test Model")
    );

    let mut st = NeuralAmpState::default();
    st.set_string_parameter("model_path", "models/clean_combo.nam");
    assert_eq!(st.get_external_assets(), vec!["models/clean_combo.nam"]);
    st.set_external_asset("models/clean_combo.nam", "assets/clean_combo.nam");
    assert_eq!(
        st.get_string_parameter("model_path").as_deref(),
        Some("assets/clean_combo.nam")
    );
}
