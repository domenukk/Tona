use rtrb::RingBuffer;
use tonband::{
    graph::{DataBatch, DataValue, GraphNode, NodeSubsystemRole, ProcessContext},
    modules::video_out::{
        MAX_VISUAL_STEMS, VISUAL_SCOPE_SAMPLES, VISUAL_SHADER_PARAMS, VISUAL_SPECTRUM_BINS,
        VideoOutNode, VisualFrameUniforms,
    },
};

use crate::harness::TestHarness;

const TEST_SAMPLE_RATE: f32 = 48_000.0;
const TEST_FPS: f32 = 60.0;
const SAMPLES_PER_VIDEO_FRAME: usize = 800;
const RING_CAPACITY: usize = 16;
const AUDIO_TOLERANCE: f32 = 1e-6;

fn make_stereo_tone(frames: usize, freq_hz: f32, amp: f32) -> Vec<f32> {
    let mut data = Vec::with_capacity(frames * 2);
    for i in 0..frames {
        let phase = (i as f32) * core::f32::consts::TAU * freq_hz / TEST_SAMPLE_RATE;
        let sample = phase.sin() * amp;
        data.push(sample);
        data.push(sample * 0.8);
    }
    data
}

#[test]
fn test_video_out_frame_cadence_and_passthrough() {
    let (prod, mut cons) = RingBuffer::<VisualFrameUniforms>::new(RING_CAPACITY);
    let mut harness = TestHarness::new()
        .with_sample_rate(TEST_SAMPLE_RATE)
        .with_channels(2);
    harness.set_playing(true);

    let mut node = VideoOutNode::new(Some(prod));
    assert_eq!(node.definition().name, "VideoOut");
    assert_eq!(node.subsystem_role(), NodeSubsystemRole::VideoSink);
    assert_eq!(node.latency_samples(), 0);
    assert_eq!(node.active_voices(), 0);

    node.set_parameter("fps", DataValue::Control(TEST_FPS));
    let total_frames = SAMPLES_PER_VIDEO_FRAME * 2;
    let tone = make_stereo_tone(total_frames, 440.0, 0.7);
    let audio_in = harness.create_audio(&tone, 2);

    let outputs = harness.process(&mut node, vec![audio_in], total_frames);
    assert_eq!(outputs.len(), 1);
    let out_data = TestHarness::get_audio_data(&outputs[0]);
    assert_eq!(out_data.len(), tone.len());
    for (actual, expected) in out_data.iter().zip(tone.iter()) {
        assert!((actual - expected).abs() < AUDIO_TOLERANCE);
    }

    assert_eq!(node.emitted_frames(), 2);
    let frame0 = cons.pop().expect("Expected first video frame packet");
    let frame1 = cons.pop().expect("Expected second video frame packet");
    assert_eq!(frame0.frame_index, 0);
    assert_eq!(frame1.frame_index, 1);
    assert!(frame1.time_seconds > frame0.time_seconds);
    assert!(frame0.master_rms[0] > 0.1);
    assert!(frame0.master_peak[0] > 0.5);
    assert!(frame0.spectral_centroid_hz > 100.0);
    assert_eq!(frame0.spectrum_bins.len(), VISUAL_SPECTRUM_BINS);
    assert!(frame0.spectrum_bins.iter().any(|&b| b > 0.0));
    assert_eq!(frame0.scope_xy.len(), VISUAL_SCOPE_SAMPLES);
    assert!(frame0.scope_xy.iter().any(|xy| xy[0].abs() > 0.0));
}

#[test]
fn test_video_out_multi_stem_feature_extraction() {
    let mut node = VideoOutNode::default();
    let mut pool = tonband::buffer_pool::AudioBufferPool::new();
    let context = ProcessContext::new(TEST_SAMPLE_RATE, 2, 0);

    let master_data = make_stereo_tone(SAMPLES_PER_VIDEO_FRAME, 220.0, 0.5);
    let kick_data = make_stereo_tone(SAMPLES_PER_VIDEO_FRAME, 60.0, 0.9);
    let hat_data = make_stereo_tone(SAMPLES_PER_VIDEO_FRAME, 6_000.0, 0.6);

    let mut master_buf = pool.get_audio_buffer_zeroed(SAMPLES_PER_VIDEO_FRAME, 2);
    master_buf.as_raw_mut().copy_from_slice(&master_data);
    let mut kick_buf = pool.get_audio_buffer_zeroed(SAMPLES_PER_VIDEO_FRAME, 2);
    kick_buf.as_raw_mut().copy_from_slice(&kick_data);
    let mut hat_buf = pool.get_audio_buffer_zeroed(SAMPLES_PER_VIDEO_FRAME, 2);
    hat_buf.as_raw_mut().copy_from_slice(&hat_data);

    let mut inputs = DataBatch::default();
    inputs.push(DataValue::Audio(master_buf)); // 0: in
    inputs.push(DataValue::Audio(kick_buf)); // 1: stem_kick
    inputs.push(DataValue::None); // 2: stem_snare
    inputs.push(DataValue::Audio(hat_buf)); // 3: stem_hat

    let outputs = node.process_buffer(inputs, SAMPLES_PER_VIDEO_FRAME, &mut pool, &context);
    assert_eq!(outputs.len(), 1);
    assert_eq!(node.emitted_frames(), 1);

    let pkt = node.last_frame();
    assert_eq!(pkt.stems.len(), MAX_VISUAL_STEMS);
    let kick_features = pkt.stems[0];
    let snare_features = pkt.stems[1];
    let hat_features = pkt.stems[2];

    assert!(kick_features.rms > 0.2);
    assert!(kick_features.peak > 0.5);
    assert!(kick_features.sub_energy > kick_features.high_energy);
    assert!(snare_features.rms < AUDIO_TOLERANCE);
    assert!(hat_features.rms > 0.1);
    assert!(hat_features.high_energy > hat_features.sub_energy);
}

#[test]
fn test_video_out_shader_parameters_and_reset() {
    let (prod, mut cons) = RingBuffer::<VisualFrameUniforms>::new(RING_CAPACITY);
    let mut harness = TestHarness::new()
        .with_sample_rate(TEST_SAMPLE_RATE)
        .with_channels(2);
    let mut node = VideoOutNode::default();
    node.set_producer(Some(prod));

    node.set_bypass(true);
    assert!(node.is_bypassed());
    node.set_bypass(false);
    assert!(!node.is_bypassed());

    node.set_parameter("width", DataValue::Control(3840.0));
    node.set_parameter("height", DataValue::Control(2160.0));
    node.set_parameter("bloom", DataValue::Control(1.5));
    node.set_parameter("kaleidoscope", DataValue::Control(8.0));
    node.set_parameter("reactivity", DataValue::Control(2.5));
    node.set_parameter("palette", DataValue::Control(5.0));
    node.set_parameter("zoom", DataValue::Control(2.0));
    node.set_parameter("target_scene", DataValue::Control(7.0));
    node.set_parameter("scene_mix", DataValue::Control(0.5));
    node.set_parameter("transition_mode", DataValue::Control(3.0));

    // Process silent block through fast-forward silence path.
    let silent = vec![0.0f32; SAMPLES_PER_VIDEO_FRAME * 2];
    let audio_in = harness.create_audio(&silent, 2);
    let outputs = harness.process(&mut node, vec![audio_in], SAMPLES_PER_VIDEO_FRAME);
    assert!(TestHarness::is_silent(&outputs[0]));
    assert_eq!(node.emitted_frames(), 1);

    let pkt = cons.pop().expect("Expected video frame uniform packet");
    assert_eq!(pkt.resolution, [3840, 2160]);
    assert_eq!(pkt.palette_id, 5);
    assert_eq!(pkt.shader_params.len(), VISUAL_SHADER_PARAMS);
    assert!((pkt.shader_params[0] - 1.5).abs() < AUDIO_TOLERANCE);
    assert!((pkt.shader_params[1] - 8.0).abs() < AUDIO_TOLERANCE);
    assert!((pkt.shader_params[2] - 2.5).abs() < AUDIO_TOLERANCE);
    assert!((pkt.shader_params[4] - 2.0).abs() < AUDIO_TOLERANCE);
    assert!((pkt.shader_params[17] - 7.0).abs() < AUDIO_TOLERANCE);
    assert!((pkt.shader_params[18] - 0.5).abs() < AUDIO_TOLERANCE);
    assert!((pkt.shader_params[19] - 3.0).abs() < AUDIO_TOLERANCE);

    node.reset();
    assert_eq!(node.emitted_frames(), 0);
}
