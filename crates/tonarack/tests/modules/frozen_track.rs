use audio_engine::{
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext, Transport},
    modules::frozen_track::FrozenTrackNode,
};
use tonarack::{core::module::TonaRackModule, modules::frozen_track::FrozenTrackModule};

const SAMPLE_RATE_HZ: f32 = 44_100.0;
const STEREO_CHANNELS: usize = 2;
const FROZEN_FRAMES: usize = 128;
const PROCESS_FRAMES: usize = 64;
const SAMPLE_L: f32 = 0.5;
const SAMPLE_R: f32 = -0.5;
const PCM16_TOLERANCE: f32 = 1e-4;

#[test]
fn test_frozen_track_module_metadata() {
    let module = FrozenTrackModule;
    assert_eq!(module.name(), "Frozen Track");
    assert_eq!(module.category(), "Utility");
    assert_ne!(module.documentation(), "");
    let node = module.spawn_audio_node();
    assert_eq!(node.definition().name, "FrozenTrack");
    let state = module.default_state();
    assert_eq!(state.typetag_name(), "FrozenTrack");
}

#[test]
fn test_frozen_track_parameters() {
    let mut node = FrozenTrackNode::default();

    let get_res = node.get_parameter("dummy");
    assert!(get_res.is_none());

    node.set_parameter("dummy", DataValue::Control(1.0));

    let get_res_after = node.get_parameter("dummy");
    assert!(get_res_after.is_none());
}

#[test]
fn test_frozen_track_process() {
    let mut pool = AudioBufferPool::new();
    let mut transport = Transport::default();
    transport.playing = true;
    let mut context = ProcessContext::new(SAMPLE_RATE_HZ, STEREO_CHANNELS, 0);
    context.transport = &transport;

    let mut node = FrozenTrackNode::default();

    let mut frozen_buf = pool.get_audio_buffer(FROZEN_FRAMES, STEREO_CHANNELS);
    for f in 0..FROZEN_FRAMES {
        frozen_buf.as_raw_mut()[f * STEREO_CHANNELS] = SAMPLE_L;
        frozen_buf.as_raw_mut()[f * STEREO_CHANNELS + 1] = SAMPLE_R;
    }
    node.load_frozen_audio(&frozen_buf);

    let batch = DataBatch::new(vec![]);

    let mut outputs = node
        .process_buffer(batch, PROCESS_FRAMES, &mut pool, &context)
        .into_inner();

    assert_eq!(outputs.len(), 1, "Expected 1 output");
    if let Some(DataValue::Audio(out_buf)) = outputs.pop() {
        assert_eq!(
            out_buf.channels(),
            STEREO_CHANNELS,
            "Expected 2 output channels"
        );
        let raw = out_buf.as_raw();
        assert!(raw.len() >= PROCESS_FRAMES * STEREO_CHANNELS);

        assert!(
            (raw[0] - SAMPLE_L).abs() < PCM16_TOLERANCE,
            "Expected ~{SAMPLE_L} on L channel, got {}",
            raw[0]
        );
        assert!(
            (raw[1] - SAMPLE_R).abs() < PCM16_TOLERANCE,
            "Expected ~{SAMPLE_R} on R channel, got {}",
            raw[1]
        );
    } else {
        panic!("Output is not audio");
    }
}

#[test]
fn test_frozen_track_stubs() {
    let mut node = FrozenTrackNode::default();
    assert_eq!(node.latency_samples(), 0);
    assert_eq!(node.active_voices(), 0);
    assert!(node.poll_status().is_none());
}
