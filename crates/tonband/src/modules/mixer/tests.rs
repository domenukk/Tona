use super::*;
use crate::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext};

#[test]
fn test_mixer_dsp_comprehensive() {
    let mut node = MixerNode::default();
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 2,
        sample_rate: 44100.0,
        ..ProcessContext::default()
    };

    let mut in_buf = pool.get_audio_buffer(64, 2);
    for i in 0..128 {
        in_buf.as_raw_mut()[i] = 1.0;
    }

    let mut inputs = vec![];
    // Mixer has many inputs, we push the first as audio, rest zero/empty
    inputs.push(DataValue::Audio(in_buf));
    for _ in 1..200 {
        inputs.push(DataValue::Audio(pool.get_audio_buffer(64, 2))); // Other channels silent
    }

    // Let's modify the mixer's gain for channel 0
    node.gains[0] = 0.5;
    node.pans[0] = -1.0; // hard left
    node.master_gain = 0.8;
    node.initialized = true; // skip smoothing delay

    let out = node.process_buffer(DataBatch::new(inputs), 64, &mut pool, &ctx);
    let Some(DataValue::Audio(out_buf)) = out.get(0) else {
        panic!("Expected audio buffer")
    };

    let raw = out_buf.as_raw();
    assert_ne!(raw.len(), 0);
    assert_eq!(raw.len(), 128); // 64 frames * 2 channels
}

#[test]
fn test_mixer_muting_and_soloing() {
    let mut node = MixerNode::default();
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 2,
        sample_rate: 44100.0,
        ..ProcessContext::default()
    };

    let mut inputs: Vec<DataValue> = core::iter::repeat_with(|| DataValue::None)
        .take(200)
        .collect();
    let mut in_buf1 = pool.get_audio_buffer(64, 2);
    for i in 0..128 {
        in_buf1.as_raw_mut()[i] = 0.5;
    }
    // Index 0: master_gain, 1: aux1_in, 2: aux2_in, 3: channel 0 in
    inputs[3] = DataValue::Audio(in_buf1);

    node.initialized = true;
    node.gains[0] = 1.0;
    node.solos_f32[0] = 1.0; // Solo channel 0
    node.mutes_f32[0] = 0.0;
    node.master_gain = 1.0;

    let out = node.process_buffer(DataBatch::new(inputs), 64, &mut pool, &ctx);
    let Some(DataValue::Audio(out_buf)) = out.get(0) else {
        panic!("Expected audio buffer")
    };

    let raw = out_buf.as_raw();
    assert_ne!(raw.len(), 0);
    assert_eq!(raw.len(), 128);
    assert!(raw[0] > 0.0); // Should have signal
}

#[test]
fn test_mixer_resize_channels() {
    let mut node = MixerNode::default();
    assert_eq!(node.channels, 18);

    node.resize_channels(4);

    assert_eq!(node.channels, 4);
    assert_eq!(node.gains.len(), 4);
    assert_eq!(node.pans.len(), 4);
    assert_eq!(node.mutes_f32.len(), 4);
    assert_eq!(node.solos_f32.len(), 4);
    assert_eq!(node.aux1_sends.len(), 4);
    assert_eq!(node.aux2_sends.len(), 4);
    assert_eq!(node.delay_buffers.len(), 4);
    assert_eq!(node.delay_cursors.len(), 4);
    assert_eq!(node.peaks.len(), 4);
}

#[test]
fn test_mixer_set_get_parameter_roundtrip() {
    let mut node = MixerNode::default();

    // Set aux1_send for channel 0
    node.set_parameter("aux1_send0", DataValue::Control(0.75));
    let val = node.get_parameter_impl("aux1_send0");
    match val {
        Some(DataValue::Control(v)) => {
            assert!(
                (v - 0.75).abs() < f32::EPSILON,
                "aux1_send0 should be 0.75, got {v}"
            );
        }
        _ => panic!("Expected Control value for aux1_send0"),
    }

    // Set pan for channel 2
    node.set_parameter("pan2", DataValue::Control(-0.5));
    let val = node.get_parameter_impl("pan2");
    match val {
        Some(DataValue::Control(v)) => {
            assert!(
                (v - (-0.5)).abs() < f32::EPSILON,
                "pan2 should be -0.5, got {v}"
            );
        }
        _ => panic!("Expected Control value for pan2"),
    }

    // Set master_gain
    node.set_parameter("master_gain", DataValue::Control(0.6));
    assert!(
        (node.master_gain - 0.6).abs() < f32::EPSILON,
        "master_gain should be 0.6, got {}",
        node.master_gain
    );
}

#[test]
fn test_mixer_state_default_channel_count() {
    let state = MixerState::default();
    assert_eq!(state.channels, 18);
    assert_eq!(state.gains.len(), 18);
    assert!((state.master_gain - 1.0).abs() < f32::EPSILON);
    // All gains should default to 0.8
    for &g in &state.gains {
        assert!(
            (g - 0.8).abs() < f32::EPSILON,
            "Default gain should be 0.8, got {g}"
        );
    }
}

/// Verify that aux1 send routes audio to the aux1 output bus.
#[test]
fn test_mixer_aux_send_routing() {
    let mut node = MixerNode::default();
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 2,
        sample_rate: 44100.0,
        ..ProcessContext::default()
    };

    let mut inputs: Vec<DataValue> = core::iter::repeat_with(|| DataValue::None)
        .take(200)
        .collect();
    let mut in_buf = pool.get_audio_buffer(64, 2);
    for s in in_buf.as_raw_mut().iter_mut() {
        *s = 0.5;
    }
    // Index 3 = channel 0 input
    inputs[3] = DataValue::Audio(in_buf);

    node.initialized = true;
    node.gains[0] = 1.0;
    node.master_gain = 1.0;
    node.aux1_sends[0] = 0.8; // strong aux1 send
    node.aux1_pre_fader_f32[0] = 0.0; // post-fader

    let out = node.process_buffer(DataBatch::new(inputs), 64, &mut pool, &ctx);

    // out[0] = main, out[1] = aux1, out[2] = aux2, out[3] = cue
    let Some(DataValue::Audio(aux1_buf)) = out.get(1) else {
        panic!("Expected aux1 audio buffer")
    };

    let aux1_raw = aux1_buf.as_raw();
    let aux1_has_signal = aux1_raw.iter().any(|&s| s.abs() > 0.001);
    assert!(
        aux1_has_signal,
        "Aux1 output should have signal when aux1_send > 0"
    );
}

/// Verify that cued channels route to cue output instead of main.
#[test]
fn test_mixer_cue_output_routing() {
    let mut node = MixerNode::default();
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 2,
        sample_rate: 44100.0,
        ..ProcessContext::default()
    };

    let mut inputs: Vec<DataValue> = core::iter::repeat_with(|| DataValue::None)
        .take(200)
        .collect();
    let mut in_buf = pool.get_audio_buffer(64, 2);
    for s in in_buf.as_raw_mut().iter_mut() {
        *s = 0.7;
    }
    inputs[3] = DataValue::Audio(in_buf);

    node.initialized = true;
    node.gains[0] = 1.0;
    node.master_gain = 1.0;
    node.cued_f32[0] = 1.0; // channel 0 is cued

    let out = node.process_buffer(DataBatch::new(inputs), 64, &mut pool, &ctx);

    // Cue output is at index 3
    let Some(DataValue::Audio(cue_buf)) = out.get(3) else {
        panic!("Expected cue audio buffer")
    };

    let cue_has_signal = cue_buf.as_raw().iter().any(|&s| s.abs() > 0.001);
    assert!(
        cue_has_signal,
        "Cue output should have signal when channel is cued"
    );
}

/// Verify that muting a channel silences it when no channels are soloed.
#[test]
fn test_mixer_muted_channel_is_silent() {
    let mut node = MixerNode::default();
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 1,
        sample_rate: 44100.0,
        ..ProcessContext::default()
    };

    // Warm up the smoothers so they converge to 0 (muted target)
    for _ in 0..100 {
        let mut warmup_inputs: Vec<DataValue> = core::iter::repeat_with(|| DataValue::None)
            .take(200)
            .collect();
        let mut warmup_buf = pool.get_audio_buffer(64, 1);
        for s in warmup_buf.as_raw_mut().iter_mut() {
            *s = 0.5;
        }
        warmup_inputs[3] = DataValue::Audio(warmup_buf);
        node.initialized = true;
        node.mutes_f32[0] = 1.0; // mute channel 0
        node.gains[0] = 1.0;
        node.master_gain = 1.0;
        node.process_buffer(DataBatch::new(warmup_inputs), 64, &mut pool, &ctx);
    }

    let mut inputs: Vec<DataValue> = core::iter::repeat_with(|| DataValue::None)
        .take(200)
        .collect();
    let mut in_buf = pool.get_audio_buffer(64, 1);
    for s in in_buf.as_raw_mut().iter_mut() {
        *s = 0.5;
    }
    inputs[3] = DataValue::Audio(in_buf);

    let out = node.process_buffer(DataBatch::new(inputs), 64, &mut pool, &ctx);
    let Some(DataValue::Audio(main_buf)) = out.get(0) else {
        panic!("Expected main audio buffer")
    };

    let main_raw = main_buf.as_raw();
    let max_sample = main_raw.iter().map(|s| s.abs()).fold(0.0_f32, f32::max);
    assert!(
        max_sample < 0.01,
        "Muted channel should produce near-silence, max sample: {max_sample}"
    );
}

/// Verify VCA group assignment affects channel gain.
#[test]
fn test_mixer_vca_group_assignment() {
    let mut node = MixerNode::default();
    // Assign channel 0 to VCA group 0
    node.vca_assignments_f32[0] = 0.0;
    assert!(node.vca_assignments_f32[0] >= 0.0);

    // Set VCA group 0 gain to 0.5
    node.set_parameter("vca0", DataValue::Control(0.5));
    assert!(
        (node.vca_gains[0] - 0.5).abs() < f32::EPSILON,
        "VCA group 0 gain should be 0.5"
    );

    // Verify unassigned channels have -1.0 assignment
    assert!(
        node.vca_assignments_f32[1] < 0.0,
        "Unassigned channel should have negative VCA assignment"
    );
}

/// Verify resize to larger channel count preserves existing data.
#[test]
fn test_mixer_resize_channels_up() {
    let mut node = MixerNode::default();
    assert_eq!(node.channels, 18);

    // Modify a value before resize
    node.gains[0] = 0.42;
    node.pans[1] = -0.5;

    node.resize_channels(24);

    assert_eq!(node.channels, 24);
    assert_eq!(node.gains.len(), 24);
    // Existing values should be preserved
    assert!((node.gains[0] - 0.42).abs() < f32::EPSILON);
    assert!((node.pans[1] - (-0.5)).abs() < f32::EPSILON);
    // New channels should have defaults
    assert!((node.gains[18] - 0.8).abs() < f32::EPSILON);
    assert!((node.pans[18]).abs() < f32::EPSILON);
}

// Intentionally non-multiple of `MIXER_FIRMWARE_DELAY_FRAMES` (64) and > 22 delay frames (0.5 ms @ 44.1 kHz)
// so `delay_cursors[0]` lands mid-ring (`48 != 0`) under both `std` and `no_std` builds before `reset()`.
const RESET_TEST_FRAMES: usize = 48;
const RESET_TEST_CHANNELS: usize = 2;
const RESET_TEST_SAMPLE_RATE: f64 = 44100.0;
const RESET_TEST_INPUT_SLOTS: usize = 200;
const RESET_TEST_CHANNEL0_INPUT_SLOT: usize = 3;
const RESET_TEST_CHANNEL0_DELAY_S: f32 = 0.0005;
const RESET_TEST_RAMP_STEP: f32 = 0.01;
const RESET_TOLERANCE: f32 = 1e-6;

fn mixer_with_channel_delay() -> MixerNode {
    let mut node = MixerNode::default();
    node.delays[0] = RESET_TEST_CHANNEL0_DELAY_S;
    node
}

fn process_reset_block(node: &mut MixerNode, pool: &mut AudioBufferPool) -> Vec<f32> {
    let ctx = ProcessContext {
        channels: RESET_TEST_CHANNELS,
        sample_rate: RESET_TEST_SAMPLE_RATE,
        ..ProcessContext::default()
    };
    let mut inputs: Vec<DataValue> = core::iter::repeat_with(|| DataValue::None)
        .take(RESET_TEST_INPUT_SLOTS)
        .collect();
    let mut in_buf = pool.get_audio_buffer(RESET_TEST_FRAMES, RESET_TEST_CHANNELS);
    for (i, sample) in in_buf.as_raw_mut().iter_mut().enumerate() {
        *sample = (i + 1) as f32 * RESET_TEST_RAMP_STEP;
    }
    inputs[RESET_TEST_CHANNEL0_INPUT_SLOT] = DataValue::Audio(in_buf);
    let out = node.process_buffer(DataBatch::new(inputs), RESET_TEST_FRAMES, pool, &ctx);
    let Some(DataValue::Audio(main_buf)) = out.get(0) else {
        panic!("Expected main audio buffer")
    };
    let raw = main_buf.as_raw().to_vec();
    out.return_to_pool(pool);
    raw
}

#[test]
fn test_mixer_reset_clears_delay_lines_and_meters() {
    let mut pool = AudioBufferPool::new();

    let mut used = mixer_with_channel_delay();
    process_reset_block(&mut used, &mut pool);
    assert!(used.peaks[0] > 0.0, "Processing must register a peak");
    assert_ne!(used.delay_cursors[0], 0, "Delay cursor must advance");
    used.reset();
    assert_eq!(used.peaks[0], 0.0, "Reset must clear meters");
    let after_reset = process_reset_block(&mut used, &mut pool);

    let mut fresh = mixer_with_channel_delay();
    let expected = process_reset_block(&mut fresh, &mut pool);

    for (i, (got, want)) in after_reset.iter().zip(&expected).enumerate() {
        assert!(
            (got - want).abs() <= RESET_TOLERANCE,
            "Sample {i} after reset ({got}) must match a fresh mixer ({want})"
        );
    }
}

#[test]
fn test_mixer_channel_eq_low_and_high_shelving() {
    let mut node = MixerNode::default();
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 2,
        sample_rate: 44100.0,
        ..ProcessContext::default()
    };

    node.set_parameter("eq_low0", DataValue::Control(1.0));
    node.set_parameter("eq_high0", DataValue::Control(0.2));
    assert_eq!(node.get_parameter("eq_low0"), Some(DataValue::Control(1.0)));
    assert_eq!(
        node.get_parameter("eq_high0"),
        Some(DataValue::Control(0.2))
    );

    let mut in_buf = pool.get_audio_buffer(128, 2);
    for f in 0..128 {
        let s =
            crate::fast_math::fast_sin(core::f32::consts::TAU * 90.0 * (f as f32) / 44100.0) * 0.25;
        in_buf.as_raw_mut()[f * 2] = s;
        in_buf.as_raw_mut()[f * 2 + 1] = s;
    }
    let mut inputs = vec![
        DataValue::Control(1.0),
        DataValue::Audio(pool.get_audio_buffer_zeroed(128, 2)),
        DataValue::Audio(pool.get_audio_buffer_zeroed(128, 2)),
        DataValue::Audio(in_buf),
    ];
    for _ in 4..200 {
        inputs.push(DataValue::None);
    }
    let out = node.process_buffer(DataBatch::new(inputs), 128, &mut pool, &ctx);
    let DataValue::Audio(out_buf) = &out.into_inner()[0] else {
        panic!("expected Audio output");
    };
    let peak = out_buf.peak();
    assert!(
        peak > 0.25,
        "expected +12 dB low shelf boost on 90 Hz signal, got peak={peak}"
    );
}

#[test]
fn test_mixer_muted_channel_with_pre_fader_aux_still_routes_and_skips_muted_post_fader() {
    let mut node = MixerNode::default();
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 2,
        sample_rate: 48_000.0,
        ..ProcessContext::default()
    };
    node.initialized = true;
    node.mutes_f32[0] = 1.0;
    node.gain_smoothers[0].set_immediate(0.0);
    node.aux1_sends[0] = 0.75;
    node.aux1_pre_fader_f32[0] = 1.0;

    let mut ch0_buf = pool.get_audio_buffer(64, 2);
    ch0_buf.as_raw_mut().fill(0.5);
    let mut inputs: Vec<DataValue> = core::iter::repeat_with(|| DataValue::None)
        .take(200)
        .collect();
    inputs[3] = DataValue::Audio(ch0_buf);
    let out = node.process_buffer(DataBatch::new(inputs), 64, &mut pool, &ctx);
    let main_buf = out[0].as_audio().expect("main");
    let aux1_buf = out[1].as_audio().expect("aux1");
    assert!(
        main_buf.as_raw().iter().all(|s| s.abs() < 1e-6),
        "Muted channel must remain silent on main bus"
    );
    assert!(
        aux1_buf.as_raw().iter().any(|s| s.abs() > 0.1),
        "Pre-fader aux send on muted channel must still receive sanitized audio"
    );
    out.return_to_pool(&mut pool);
}

#[test]
fn test_mixer_state_channels_aux_pre_and_vca_assign_roundtrip() {
    use crate::data_model::NodeState;

    let mut state = MixerState::default();
    assert_eq!(
        state.get_parameter("channels"),
        Some(DataValue::Control(18.0))
    );
    state.set_parameter("channels", DataValue::Control(24.0));
    assert_eq!(state.channels, 24);
    assert_eq!(
        state.get_parameter("channels"),
        Some(DataValue::Control(24.0))
    );
    assert_eq!(state.gains.len(), 24);
    assert_eq!(state.vca_assignments.len(), 24);
    for (name, val) in [
        ("aux1_pre20", 1.0),
        ("aux2_pre20", 1.0),
        ("vca_assign20", 3.0),
    ] {
        state.set_parameter(name, DataValue::Control(val));
        assert_eq!(state.get_parameter(name), Some(DataValue::Control(val)));
    }
    let mut node = MixerNode::default();
    node.apply_state(&state);
    assert_eq!(node.channels, 24);
    assert!((node.aux1_pre_fader_f32[20] - 1.0).abs() < 1e-6);
    assert!((node.aux2_pre_fader_f32[20] - 1.0).abs() < 1e-6);
    assert!((node.vca_assignments_f32[20] - 3.0).abs() < 1e-6);
}
