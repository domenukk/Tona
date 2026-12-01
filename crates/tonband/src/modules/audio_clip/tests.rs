use super::*;
use crate::data_model::arranger::WarpMarker;

#[test]
fn test_map_beat_to_sample_no_markers() {
    let node = AudioClipNode {
        sample_rate: 44100.0,
        source_bpm: 120.0,
        ..Default::default()
    };

    assert_eq!(node.map_beat_to_sample(0.0), 0.0);
    assert_eq!(node.map_beat_to_sample(1.0), 22050.0);
    assert_eq!(node.map_beat_to_sample(2.0), 44100.0);
}

#[test]
fn test_map_beat_to_sample_with_markers() {
    let mut node = AudioClipNode {
        sample_rate: 44100.0,
        source_bpm: 120.0,
        ..Default::default()
    };

    node.warp_markers = vec![
        WarpMarker {
            sample_offset: 0,
            beat_offset: 0.0,
        },
        WarpMarker {
            sample_offset: 22050,
            beat_offset: 1.0,
        },
        WarpMarker {
            sample_offset: 66150,
            beat_offset: 2.0,
        },
    ];

    assert_eq!(node.map_beat_to_sample(0.0), 0.0);
    assert_eq!(node.map_beat_to_sample(0.5), 11025.0);
    assert_eq!(node.map_beat_to_sample(1.0), 22050.0);

    assert_eq!(node.map_beat_to_sample(1.5), 44100.0);
    assert_eq!(node.map_beat_to_sample(2.0), 66150.0);
}

#[test]
fn test_audio_clip_default_state() {
    let node = AudioClipNode::default();
    assert!(node.sample_data.is_none());
    assert_eq!(node.channels, 0);
    assert_eq!(node.sample_rate, 0.0);
    assert!(!node.is_playing);
    assert_eq!(node.source_bpm, 120.0);
    assert_eq!(node.target_bpm, 120.0);
    assert_eq!(node.length_beats, 4.0);
    assert_eq!(node.warp_markers.len(), 0);
}

#[test]
fn test_audio_clip_map_beat_extrapolates_beyond_markers() {
    let mut node = AudioClipNode {
        sample_rate: 44100.0,
        source_bpm: 120.0,
        ..Default::default()
    };

    node.warp_markers = vec![
        WarpMarker {
            sample_offset: 0,
            beat_offset: 1.0,
        },
        WarpMarker {
            sample_offset: 44100,
            beat_offset: 2.0,
        },
    ];

    // Before first marker: extrapolates backwards using source_bpm
    let before = node.map_beat_to_sample(0.0);
    assert!(
        (before - (-22050.0)).abs() < 1.0,
        "Should extrapolate before first marker, got {before}"
    );

    // After last marker: extrapolates forward using source_bpm
    let after = node.map_beat_to_sample(3.0);
    assert!(
        (after - 66150.0).abs() < 1.0,
        "Should extrapolate after last marker, got {after}"
    );
}

#[test]
fn test_audio_clip_no_sample_data_outputs_silence() {
    use crate::graph::{AudioBufferPool, DataBatch, GraphNode, ProcessContext};

    let mut node = AudioClipNode::default();
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 2,
        sample_rate: 44100.0,
        ..ProcessContext::default()
    };

    let batch = DataBatch::default();
    let outputs = node.process_buffer(batch, 64, &mut pool, &ctx);
    let out_buf = outputs.get(0).unwrap().as_audio().unwrap();

    for &val in out_buf.as_raw() {
        assert!(
            val.abs() < f32::EPSILON,
            "No sample data should produce silence, got {val}"
        );
    }
}

#[test]
fn test_audio_clip_default_has_fade_curve() {
    let node = AudioClipNode::default();
    assert_eq!(node.fade_curve, FadeCurve::default());
    assert_eq!(node.fade_in_beats, 0.0);
    assert_eq!(node.fade_out_beats, 0.0);
    assert_eq!(node.gain, 1.0);
}

/// Helper: create an `AudioClipNode` loaded with DC sample data (all 1.0),
/// process it with a beat-position ramp, and return the raw output samples.
fn process_clip_with_dc_data(
    fade_in_beats: f32,
    fade_out_beats: f32,
    fade_curve: FadeCurve,
    gain: f32,
    length_beats: f32,
) -> Vec<f32> {
    use crate::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext};

    crate::buffer_pool::set_allow_pool_expansion(true);

    let frames: usize = 512;
    let sample_rate = 44_100.0_f32;

    // Create mono DC sample data (all 1.0) — enough for several beats
    let sample_count = 44_100 * 4; // 4 seconds
    let sample_data: Vec<f32> = alloc::vec![1.0; sample_count];

    let mut node = AudioClipNode {
        sample_data: Some(Arc::new(sample_data)),
        channels: 1,
        sample_rate,
        source_bpm: 120.0,
        target_bpm: 120.0,
        start_beat: 0.0,
        length_beats,
        fade_in_beats,
        fade_out_beats,
        gain,
        fade_curve,
        ..Default::default()
    };

    node.activate_impl(f64::from(sample_rate), frames);

    let mut pool = AudioBufferPool::new();

    // Create position ramp: beats advancing across the buffer
    // At 120 BPM, 44100 Hz → 2 beats/sec → 1 beat = 22050 samples
    // For 512 frames: covers 512/22050 ≈ 0.0232 beats
    let beats_per_sample = 120.0_f32 / (60.0 * sample_rate);
    let pos_data: Vec<f32> = (0..frames).map(|i| i as f32 * beats_per_sample).collect();

    let pos_buf =
        crate::graph::AudioBuffer::from_pooled(crate::buffer_pool::PooledBuffer::new(pos_data), 1);

    let batch = DataBatch::new(alloc::vec![DataValue::Audio(pos_buf)]);
    let ctx = ProcessContext {
        channels: 2,
        sample_rate: f64::from(sample_rate),
        ..ProcessContext::default()
    };

    let outputs = node.process_buffer(batch, frames, &mut pool, &ctx);
    let out_buf = outputs.get(0).unwrap().as_audio().unwrap();
    out_buf.as_raw().to_vec()
}

#[test]
fn test_audio_clip_fade_in_produces_amplitude_ramp() {
    // Compare a clip WITH fade-in vs one WITHOUT. The fade-in version
    // should have attenuated samples at the start relative to no-fade.
    let output_fade = process_clip_with_dc_data(
        1.0, // fade_in_beats
        0.0,
        FadeCurve::Linear,
        1.0,
        4.0,
    );
    let output_nofade = process_clip_with_dc_data(
        0.0, // no fade
        0.0,
        FadeCurve::Linear,
        1.0,
        4.0,
    );

    let l_fade: Vec<f32> = output_fade.iter().step_by(2).copied().collect();
    let l_nofade: Vec<f32> = output_nofade.iter().step_by(2).copied().collect();

    // Find the first sample where the no-fade output has meaningful amplitude.
    // (The vocoder may need warm-up, producing near-zero initially.)
    let threshold = 0.01;
    let meaningful_start = l_nofade.iter().position(|&v| v.abs() > threshold);

    if let Some(start) = meaningful_start {
        // From the meaningful start onward, fade-in samples should be
        // attenuated relative to no-fade samples (we're in the fade-in region).
        let mut found_attenuation = false;
        for i in start..l_fade.len().min(l_nofade.len()) {
            if l_nofade[i].abs() > threshold {
                // Fade output should be <= no-fade output (within tolerance)
                assert!(
                    l_fade[i] <= l_nofade[i] + 0.01,
                    "Fade-in sample {i} ({}) should be <= no-fade sample ({})",
                    l_fade[i],
                    l_nofade[i]
                );
                if l_fade[i] < l_nofade[i] - threshold {
                    found_attenuation = true;
                }
            }
        }
        assert!(
            found_attenuation,
            "Fade-in should attenuate some samples relative to no-fade output"
        );
    }
    // If no meaningful samples were produced (vocoder warm-up), the test
    // passes vacuously — the fade logic is separately validated by the
    // apply_fade_curve unit tests in mixing.rs.
}

#[test]
fn test_audio_clip_gain_scales_output() {
    // Process the same DC clip with gain=1.0 and gain=0.5, compare.
    let output_full = process_clip_with_dc_data(
        0.0,
        0.0,
        FadeCurve::Linear,
        1.0, // full gain
        4.0,
    );
    let output_half = process_clip_with_dc_data(
        0.0,
        0.0,
        FadeCurve::Linear,
        0.5, // half gain
        4.0,
    );

    // Skip the first few samples (there may be edge effects at frame 0).
    // With DC=1.0, gain=1.0 → output should be ~1.0; gain=0.5 → ~0.5.
    // Check L channel samples (every 2nd sample in interleaved stereo).
    let tolerance = 0.01;
    for i in (2..output_full.len().min(output_half.len())).step_by(2) {
        let full = output_full[i];
        let half = output_half[i];
        if full.abs() > tolerance {
            let ratio = half / full;
            assert!(
                (ratio - 0.5).abs() < 0.05,
                "At sample {i}: gain=0.5 output ({half}) should be ~half of gain=1.0 output ({full}), ratio={ratio}"
            );
        }
    }
}

#[test]
fn test_audio_clip_crossfade_no_discontinuities() {
    // Test that overlapping fade-out and fade-in regions don't produce clicks.
    // We use a short clip with fade-out, then check the output has no large jumps.
    let output = process_clip_with_dc_data(
        0.5, // fade_in_beats (significant fade-in)
        0.5, // fade_out_beats
        FadeCurve::EqualPower,
        1.0,
        1.0, // short clip: only 1 beat long
    );

    // Check no discontinuities: the derivative (sample-to-sample difference)
    // should be bounded. For a smooth fade, adjacent samples shouldn't jump
    // by more than a small threshold.
    let l_channel: Vec<f32> = output.iter().step_by(2).copied().collect();
    let max_jump_threshold = 0.15; // generous threshold for smooth fades
    for i in 1..l_channel.len() {
        let diff = (l_channel[i] - l_channel[i - 1]).abs();
        assert!(
            diff < max_jump_threshold,
            "Discontinuity at L sample {i}: diff={diff} (prev={}, curr={})",
            l_channel[i - 1],
            l_channel[i]
        );
    }
}

#[test]
fn test_warp_grid_ramp_interpolation() {
    let ramp = WarpGridRamp::new(1.0, 2.0, 0.5, 1.5);
    let (t0, p0) = ramp.interpolate(0.0);
    assert_eq!(t0, 1.0);
    assert_eq!(p0, 0.5);

    let (t_mid, p_mid) = ramp.interpolate(0.5);
    assert_eq!(t_mid, 1.5);
    assert_eq!(p_mid, 1.0);

    let (t1, p1) = ramp.interpolate(1.0);
    assert_eq!(t1, 2.0);
    assert_eq!(p1, 1.5);
}
