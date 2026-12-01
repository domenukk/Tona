use audio_engine::modules::effects_processor::EffectsNode;
use tonarack::{
    audio::graph::{DataBatch, DataValue, GraphNode},
    core::module::TonaRackModule,
    modules::effects::EffectsModule,
};

use crate::common::{TestContextBuilder, create_control_input, expect_audio_output};

const TEST_FRAMES: usize = 64;
const STEREO_CHANNELS: usize = 2;
const DRIVE_VAL: f32 = 0.5;
const CRUSH_VAL: f32 = 0.6;
const LOFI_VAL: f32 = 0.7;
const TREM_VAL: f32 = 0.8;
const CHORUS_VAL: f32 = 0.9;
const RATE_HZ: f32 = 5.0;

#[test]
fn test_effects_processor_module_metadata() {
    let module = EffectsModule;
    assert_eq!(module.name(), "EffectsProcessor");
    assert_eq!(module.category(), "Effect");
    assert_ne!(module.documentation(), "");
    let node = module.spawn_audio_node();
    assert_eq!(node.definition().name, "EffectsProcessor");
    let state = module.default_state();
    assert_eq!(state.typetag_name(), "EffectsProcessor");
}

#[test]
fn test_effects_processor_parameters() {
    let mut node = EffectsNode::default();

    node.set_parameter("drive", DataValue::Control(DRIVE_VAL));
    assert_eq!(
        node.get_parameter("drive"),
        Some(DataValue::Control(DRIVE_VAL))
    );

    node.set_parameter("crush", DataValue::Control(CRUSH_VAL));
    assert_eq!(
        node.get_parameter("crush"),
        Some(DataValue::Control(CRUSH_VAL))
    );

    node.set_parameter("lofi", DataValue::Control(LOFI_VAL));
    assert_eq!(
        node.get_parameter("lofi"),
        Some(DataValue::Control(LOFI_VAL))
    );

    node.set_parameter("trem", DataValue::Control(TREM_VAL));
    assert_eq!(
        node.get_parameter("trem"),
        Some(DataValue::Control(TREM_VAL))
    );

    node.set_parameter("chorus", DataValue::Control(CHORUS_VAL));
    assert_eq!(
        node.get_parameter("chorus"),
        Some(DataValue::Control(CHORUS_VAL))
    );

    node.set_parameter("rate", DataValue::Control(RATE_HZ));
    assert_eq!(
        node.get_parameter("rate"),
        Some(DataValue::Control(RATE_HZ))
    );
}

#[test]
fn test_effects_processor_process() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = EffectsNode::default();

    let mut audio_in = pool.get_audio_buffer(TEST_FRAMES, STEREO_CHANNELS);
    for frame in 0..TEST_FRAMES {
        let ramp = (frame as f32 + 1.0) / TEST_FRAMES as f32;
        for ch in 0..STEREO_CHANNELS {
            audio_in.as_raw_mut()[frame * STEREO_CHANNELS + ch] = ramp;
        }
    }

    let inputs = vec![
        DataValue::Audio(audio_in),
        create_control_input(DRIVE_VAL),
        create_control_input(CRUSH_VAL),
        create_control_input(LOFI_VAL),
        create_control_input(TREM_VAL),
        create_control_input(CHORUS_VAL),
        create_control_input(RATE_HZ),
    ];

    let outputs = node
        .process_buffer(DataBatch::new(inputs), TEST_FRAMES, &mut pool, &context)
        .into_inner();

    let out_buf = expect_audio_output(&outputs, 0, TEST_FRAMES, STEREO_CHANNELS);
    assert_eq!(out_buf.len(), TEST_FRAMES * STEREO_CHANNELS);
    assert!(
        out_buf.iter().all(|s| s.is_finite()),
        "EffectsProcessor output samples must be finite"
    );
    assert!(
        out_buf.iter().any(|&s| s.abs() > 0.0),
        "EffectsProcessor output must be non-silent"
    );
}

#[test]
fn test_effects_processor_status_and_reset() {
    let mut node = EffectsNode::default();
    node.set_parameter("drive", DataValue::Control(DRIVE_VAL));

    assert_eq!(node.latency_samples(), 0);
    assert_eq!(node.active_voices(), 0);
    assert!(node.poll_status().is_none());
    assert!(node.get_midi_output().is_none());

    node.reset();
    assert_eq!(
        node.get_parameter("drive"),
        Some(DataValue::Control(DRIVE_VAL))
    );
}
