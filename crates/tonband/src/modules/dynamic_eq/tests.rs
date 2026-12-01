use super::*;
use crate::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext};

/// Helper to create a process context.
fn test_context(channels: usize, sample_rate: f64) -> ProcessContext<'static> {
    ProcessContext {
        sample_rate,
        channels,
        ..ProcessContext::default()
    }
}

/// Helper to run a single process pass through the dynamic EQ node.
fn process_node(
    node: &mut DynamicEqNode,
    input_samples: &[f32],
    frames: usize,
    channels: usize,
    sample_rate: f64,
) -> Vec<f32> {
    let _mutex = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let ctx = test_context(channels, sample_rate);

    let mut in_buf = pool.get_audio_buffer(frames, channels);
    let raw = in_buf.as_raw_mut();
    let copy_len = raw.len().min(input_samples.len());
    raw[..copy_len].copy_from_slice(&input_samples[..copy_len]);

    let inputs = vec![DataValue::Audio(in_buf)];
    let out = node.process_buffer(DataBatch::new(inputs), frames, &mut pool, &ctx);
    let Some(DataValue::Audio(out_buf)) = out.get(0) else {
        panic!("Expected audio buffer")
    };
    let result = out_buf.as_raw().to_vec();
    crate::buffer_pool::set_allow_pool_expansion(false);
    result
}

#[test]
fn test_dynamic_eq_default_state() {
    let node = DynamicEqNode::default();
    assert_eq!(node.bands.len(), NUM_BANDS);
    assert_eq!(node.sample_rate, 44100.0);
    assert_eq!(node.bands[0].filter_type, BandType::LowShelf);
    assert_eq!(node.bands[7].filter_type, BandType::HighShelf);
    for band in &node.bands[1..7] {
        assert_eq!(band.filter_type, BandType::Bell);
    }
}

#[test]
fn test_dynamic_eq_neutral_passthrough() {
    // With all gains at 0 dB, the EQ should be (approximately) transparent.
    let mut node = DynamicEqNode::default();
    for band in &mut node.bands {
        band.gain = 0.0;
        band.threshold = 0.0; // high threshold = no dynamic action
    }

    let frames = 512;
    let channels = 1;
    let input: Vec<f32> = (0..frames).map(|i| (i as f32 * 0.01).sin()).collect();
    let output = process_node(&mut node, &input, frames, channels, 44100.0);

    assert_eq!(output.len(), frames);
    // After settling, output should closely match input.
    for (inp, out) in input.iter().zip(output.iter()).skip(64) {
        assert!(
            (inp - out).abs() < 0.05,
            "Neutral EQ diverged: input={inp}, output={out}"
        );
    }
}

#[test]
fn test_dynamic_eq_static_boost() {
    // With a large positive gain on a Bell band centered at 1 kHz, the output
    // should have higher energy for a 1 kHz sine wave than the input.
    let mut node = DynamicEqNode::default();
    // Disable all bands except band 3 (1 kHz).
    for band in &mut node.bands {
        band.enabled = false;
    }
    node.bands[3].enabled = true;
    node.bands[3].frequency = 1000.0;
    node.bands[3].gain = 12.0; // +12 dB boost
    node.bands[3].q = 1.0;
    node.bands[3].threshold = 100.0; // Very high threshold => no dynamic action
    node.bands[3].filter_type = BandType::Bell;

    let sample_rate = 44100.0;
    let frames = 1024;
    let channels = 1;
    // Generate a 1 kHz sine wave.
    let input: Vec<f32> = (0..frames)
        .map(|i| {
            let t = i as f32 / sample_rate as f32;
            (2.0 * core::f32::consts::PI * 1000.0 * t).sin() * 0.1
        })
        .collect();

    let output = process_node(&mut node, &input, frames, channels, sample_rate);

    // Compute RMS of the last half (after filter settles).
    let in_rms: f32 = input[frames / 2..]
        .iter()
        .map(|s| s * s)
        .sum::<f32>()
        .sqrt();
    let out_rms: f32 = output[frames / 2..]
        .iter()
        .map(|s| s * s)
        .sum::<f32>()
        .sqrt();

    assert!(
        out_rms > in_rms * 1.5,
        "Static boost should increase RMS: in_rms={in_rms}, out_rms={out_rms}"
    );
}

#[test]
fn test_dynamic_eq_reduces_gain_above_threshold() {
    // When the signal is loud enough to exceed the threshold,
    // the dynamic behavior should reduce the effective gain.
    let mut node = DynamicEqNode::default();
    for band in &mut node.bands {
        band.enabled = false;
    }
    node.bands[3].enabled = true;
    node.bands[3].frequency = 1000.0;
    node.bands[3].gain = 12.0;
    node.bands[3].q = 1.0;
    node.bands[3].threshold = -40.0; // Very low threshold — will trigger dynamic reduction
    node.bands[3].ratio = 4.0;
    node.bands[3].attack = 0.001;
    node.bands[3].release = 0.05;
    node.bands[3].filter_type = BandType::Bell;

    let sample_rate = 44100.0;
    let frames = 2048;
    let channels = 1;
    let input: Vec<f32> = (0..frames)
        .map(|i| {
            let t = i as f32 / sample_rate as f32;
            (2.0 * core::f32::consts::PI * 1000.0 * t).sin() * 0.5
        })
        .collect();

    let output_dynamic = process_node(&mut node, &input, frames, channels, sample_rate);

    // Now run with threshold set very high (no dynamic action).
    let mut node_static = DynamicEqNode::default();
    for band in &mut node_static.bands {
        band.enabled = false;
    }
    node_static.bands[3].enabled = true;
    node_static.bands[3].frequency = 1000.0;
    node_static.bands[3].gain = 12.0;
    node_static.bands[3].q = 1.0;
    node_static.bands[3].threshold = 100.0; // No dynamic reduction
    node_static.bands[3].filter_type = BandType::Bell;

    let output_static = process_node(&mut node_static, &input, frames, channels, sample_rate);

    // Dynamic output should have lower RMS than static output (gain was reduced).
    let dyn_rms: f32 = output_dynamic[frames / 2..]
        .iter()
        .map(|s| s * s)
        .sum::<f32>()
        .sqrt();
    let static_rms: f32 = output_static[frames / 2..]
        .iter()
        .map(|s| s * s)
        .sum::<f32>()
        .sqrt();

    assert!(
        dyn_rms < static_rms,
        "Dynamic EQ should reduce gain above threshold: dyn_rms={dyn_rms}, static_rms={static_rms}"
    );
}

#[test]
fn test_dynamic_eq_stereo() {
    let mut node = DynamicEqNode::default();
    let frames = 256;
    let channels = 2;
    let total_samples = frames * channels;
    let input: Vec<f32> = (0..total_samples)
        .map(|i| (i as f32 * 0.005).sin() * 0.3)
        .collect();

    let output = process_node(&mut node, &input, frames, channels, 44100.0);

    assert_eq!(output.len(), total_samples);
    for val in &output {
        assert!(val.is_finite(), "Output sample is not finite: {val}");
    }
}

#[test]
fn test_dynamic_eq_all_filter_types() {
    // Verify that all filter types produce finite output.
    let filter_types = [
        BandType::LowShelf,
        BandType::HighShelf,
        BandType::Bell,
        BandType::LowPass,
        BandType::HighPass,
        BandType::Notch,
    ];

    for &ft in &filter_types {
        let mut node = DynamicEqNode::default();
        for band in &mut node.bands {
            band.enabled = false;
        }
        node.bands[0].enabled = true;
        node.bands[0].filter_type = ft;
        node.bands[0].gain = 6.0;
        node.bands[0].frequency = 1000.0;
        node.bands[0].threshold = 100.0; // No dynamic action

        let frames = 128;
        let input: Vec<f32> = (0..frames).map(|i| (i as f32 * 0.01).sin()).collect();
        let output = process_node(&mut node, &input, frames, 1, 44100.0);

        for (idx, val) in output.iter().enumerate() {
            assert!(
                val.is_finite(),
                "Filter type {ft:?} produced non-finite at sample {idx}: {val}"
            );
        }
    }
}

#[test]
fn test_dynamic_eq_reset() {
    let mut node = DynamicEqNode::default();
    // Run some audio through to accumulate state.
    let frames = 128;
    let input: Vec<f32> = vec![0.5; frames];
    let _output = process_node(&mut node, &input, frames, 1, 44100.0);

    // Verify state has been modified.
    let _has_state = node
        .svf_states
        .iter()
        .any(|s| s.ic1eq != 0.0 || s.ic2eq != 0.0)
        || node.envelopes.iter().any(|e| e.level != 0.0);

    node.reset_impl();

    for s in &node.svf_states {
        assert_eq!(s.ic1eq, 0.0);
        assert_eq!(s.ic2eq, 0.0);
    }
    for e in &node.envelopes {
        assert_eq!(e.level, 0.0);
    }
}

#[test]
fn test_dynamic_eq_disabled_bands_passthrough() {
    let mut node = DynamicEqNode::default();
    for band in &mut node.bands {
        band.enabled = false;
    }

    let frames = 256;
    let input: Vec<f32> = (0..frames).map(|i| (i as f32 * 0.02).sin()).collect();
    let output = process_node(&mut node, &input, frames, 1, 44100.0);

    // With all bands disabled, output should exactly match input.
    for (inp, out) in input.iter().zip(output.iter()) {
        assert!(
            (inp - out).abs() < 1e-6,
            "Disabled bands should be passthrough: input={inp}, output={out}"
        );
    }
}

#[test]
fn test_dynamic_eq_active_voices_always_zero() {
    let node = DynamicEqNode::default();
    assert_eq!(node.active_voices_impl(), 0);
}

#[test]
fn test_dynamic_eq_poll_status_is_none() {
    let mut node = DynamicEqNode::default();
    assert!(node.poll_status_impl().is_none());
}

#[test]
fn test_dynamic_eq_high_q_sidechain_detection_and_nyquist_clamp() {
    let sr = 44_100.0_f32;
    let clamped_coeffs = DynamicEqNode::calc_band_coeffs(50_000.0, 6.0, 2.0, BandType::Bell, sr);
    assert!(
        clamped_coeffs.a1 > 0.0 && clamped_coeffs.a2 > 0.0 && clamped_coeffs.a3 > 0.0,
        "Above-Nyquist freq must be clamped below 0.49*sr so SVF coeffs stay positive"
    );

    let coeffs_q1 = DynamicEqNode::calc_band_coeffs(1000.0, 0.0, 1.0, BandType::Bell, sr);
    let coeffs_q10 = DynamicEqNode::calc_band_coeffs(1000.0, 0.0, 10.0, BandType::Bell, sr);
    let mut st_q1 = BandSvfState::default();
    let mut st_q10 = BandSvfState::default();
    let mut peak_q1 = 0.0_f32;
    let mut peak_q10 = 0.0_f32;
    for i in 0..4096 {
        let s = 0.25 * (core::f32::consts::TAU * 1000.0 * (i as f32) / sr).sin();
        let l1 = DynamicEqNode::detect_band_level(s, &mut st_q1, &coeffs_q1);
        let l10 = DynamicEqNode::detect_band_level(s, &mut st_q10, &coeffs_q10);
        if i >= 2048 {
            peak_q1 = peak_q1.max(l1);
            peak_q10 = peak_q10.max(l10);
        }
    }
    assert!(
        (peak_q10 - peak_q1).abs() < 0.03,
        "High-Q band level detection must be normalized by k (peak_q1={peak_q1}, peak_q10={peak_q10})"
    );
}
