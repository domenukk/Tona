//! Comprehensive empirical stress and edge-case verification for `TimeStretchNode` and `WarpNode`.

use std::sync::Arc;

use tonband::{
    data_model::{
        AutomationLane, AutomationPoint, CurveType,
        arranger::{PitchCurve, WarpMarker},
    },
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext},
    modules::{
        time_stretch::TimeStretchNode,
        warp::{WarpNode, map_beat_to_sample},
    },
};

const SAMPLE_RATE: f64 = 44100.0;
const BLOCK_SIZE: usize = 256;

fn make_context(channels: usize, sample_rate: f64) -> ProcessContext<'static> {
    ProcessContext::new(sample_rate as f32, channels, 0)
}

// ---------------------------------------------------------------------------
// TimeStretchNode Stress & Edge-Case Tests
// ---------------------------------------------------------------------------

#[test]
fn test_time_stretch_extreme_pitch_and_ratios() {
    let mut node = TimeStretchNode::new();
    let mut pool = AudioBufferPool::new();
    let ctx = make_context(2, SAMPLE_RATE);

    let extreme_pitches = [-24.0, 24.0, -36.0, 36.0, 0.0, -0.0, 0.001];
    let extreme_ratios = [0.1, 10.0, 0.01, 100.0, 1.0];

    for &pitch in &extreme_pitches {
        for &ratio in &extreme_ratios {
            for mode in [0.0, 1.0, 2.0] {
                let in_buf = pool.get_audio_buffer_zeroed(BLOCK_SIZE, 2);
                let batch = DataBatch::new(vec![
                    DataValue::Audio(in_buf),
                    DataValue::Control(ratio),
                    DataValue::Control(pitch),
                    DataValue::Control(mode),
                    DataValue::Control(50.0), // grain size
                    DataValue::Control(1.0),  // formant preserve
                    DataValue::Control(0.5),  // transient sensitivity
                ]);

                let out = node.process_buffer(batch, BLOCK_SIZE, &mut pool, &ctx);
                let Some(DataValue::Audio(out_buf)) = out.get(0) else {
                    panic!("Expected audio output for pitch={pitch}, ratio={ratio}, mode={mode}");
                };

                assert_eq!(out_buf.frames(), BLOCK_SIZE);
                assert_eq!(out_buf.channels(), 2);
                for &sample in out_buf.as_raw() {
                    assert!(
                        sample.is_finite(),
                        "Non-finite sample ({sample}) for pitch={pitch}, ratio={ratio}, mode={mode}"
                    );
                }
            }
        }
    }
}

#[test]
fn test_time_stretch_nan_inf_resilience() {
    let mut node = TimeStretchNode::new();
    let mut pool = AudioBufferPool::new();
    let ctx = make_context(2, SAMPLE_RATE);

    let nan_ratios = [f32::NAN, f32::INFINITY, f32::NEG_INFINITY];
    let nan_pitches = [f32::NAN, f32::INFINITY, f32::NEG_INFINITY];

    for &ratio in &nan_ratios {
        for &pitch in &nan_pitches {
            let in_buf = pool.get_audio_buffer_zeroed(BLOCK_SIZE, 2);
            let batch = DataBatch::new(vec![
                DataValue::Audio(in_buf),
                DataValue::Control(ratio),
                DataValue::Control(pitch),
                DataValue::Control(0.0),
                DataValue::Control(50.0),
                DataValue::Control(0.0),
                DataValue::Control(0.5),
            ]);

            // Should handle NaNs / Infs without panicking
            let out = node.process_buffer(batch, BLOCK_SIZE, &mut pool, &ctx);
            let Some(DataValue::Audio(out_buf)) = out.get(0) else {
                panic!("Expected audio output buffer under NaN inputs");
            };
            assert_eq!(out_buf.frames(), BLOCK_SIZE);
        }
    }
}

#[test]
fn test_time_stretch_nan_audio_buffer() {
    let mut node = TimeStretchNode::new();
    let mut pool = AudioBufferPool::new();
    let ctx = make_context(2, SAMPLE_RATE);

    let mut in_buf = pool.get_audio_buffer_zeroed(BLOCK_SIZE, 2);
    let raw = in_buf.as_raw_mut();
    raw[0] = f32::NAN;
    raw[1] = f32::INFINITY;
    raw[2] = f32::NEG_INFINITY;
    raw[10] = 1.0;

    let batch = DataBatch::new(vec![
        DataValue::Audio(in_buf),
        DataValue::Control(1.0),
        DataValue::Control(0.0),
        DataValue::Control(1.0), // Complex mode
        DataValue::Control(50.0),
        DataValue::Control(0.0),
        DataValue::Control(0.5),
    ]);

    let out = node.process_buffer(batch, BLOCK_SIZE, &mut pool, &ctx);
    let Some(DataValue::Audio(out_buf)) = out.get(0) else {
        panic!("Expected audio output for NaN audio input");
    };

    assert_eq!(out_buf.frames(), BLOCK_SIZE);
}

#[test]
fn test_time_stretch_zero_frames() {
    let mut node = TimeStretchNode::new();
    let mut pool = AudioBufferPool::new();
    let ctx = make_context(2, SAMPLE_RATE);

    let in_buf = pool.get_audio_buffer_zeroed(0, 2);
    let batch = DataBatch::new(vec![
        DataValue::Audio(in_buf),
        DataValue::Control(1.0),
        DataValue::Control(0.0),
    ]);

    let out = node.process_buffer(batch, 0, &mut pool, &ctx);
    let Some(DataValue::Audio(out_buf)) = out.get(0) else {
        panic!("Expected audio output for 0 frames");
    };
    assert_eq!(out_buf.frames(), 0);
}

#[test]
fn test_time_stretch_rapid_parameter_modulation() {
    let mut node = TimeStretchNode::new();
    let mut pool = AudioBufferPool::new();
    let ctx = make_context(2, SAMPLE_RATE);

    for i in 0..100 {
        let pitch = -24.0 + (i as f32 * 0.48);
        let time_ratio = 0.1 + (i as f32 * 0.099);
        let mode = (i % 3) as f32;

        let mut in_buf = pool.get_audio_buffer_zeroed(BLOCK_SIZE, 2);
        for (idx, sample) in in_buf.as_raw_mut().iter_mut().enumerate() {
            *sample = ((idx + i * BLOCK_SIZE) as f32 * 0.05).sin();
        }

        let batch = DataBatch::new(vec![
            DataValue::Audio(in_buf),
            DataValue::Control(time_ratio),
            DataValue::Control(pitch),
            DataValue::Control(mode),
            DataValue::Control(10.0 + (i as f32)),
            DataValue::Control((i % 2) as f32),
            DataValue::Control(0.5),
        ]);

        let out = node.process_buffer(batch, BLOCK_SIZE, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Modulation failed at iteration {i}");
        };
        for &s in out_buf.as_raw() {
            assert!(s.is_finite(), "Non-finite output sample at iter {i}");
        }
    }
}

// ---------------------------------------------------------------------------
// WarpNode & MapBeatToSample Stress & Edge-Case Tests
// ---------------------------------------------------------------------------

#[test]
fn test_map_beat_to_sample_edge_cases() {
    // 1. Zero markers
    assert_eq!(map_beat_to_sample(&[], 0.0, 120.0, 44100.0), 0.0);
    assert_eq!(map_beat_to_sample(&[], -2.0, 120.0, 44100.0), -44100.0);
    assert_eq!(map_beat_to_sample(&[], 4.0, 120.0, 44100.0), 88200.0);

    // 2. Single marker
    let single = vec![WarpMarker {
        sample_offset: 44100,
        beat_offset: 2.0,
    }];
    let s_at_marker = map_beat_to_sample(&single, 2.0, 120.0, 44100.0);
    assert_eq!(s_at_marker, 44100.0);

    let s_before = map_beat_to_sample(&single, 0.0, 120.0, 44100.0);
    assert_eq!(s_before, 0.0);

    let s_after = map_beat_to_sample(&single, 4.0, 120.0, 44100.0);
    assert_eq!(s_after, 88200.0);

    // 3. Duplicate beat markers (zero beat span)
    let dup_markers = vec![
        WarpMarker {
            sample_offset: 1000,
            beat_offset: 1.0,
        },
        WarpMarker {
            sample_offset: 5000,
            beat_offset: 1.0,
        },
    ];
    let dup_res = map_beat_to_sample(&dup_markers, 1.0, 120.0, 44100.0);
    assert!(dup_res.is_finite());

    // 4. Negative BPM and sample rate fallbacks
    let fallback = map_beat_to_sample(&[], 1.0, 0.0, 0.0);
    assert_eq!(fallback, 22050.0);

    let fallback_neg = map_beat_to_sample(&[], 1.0, -120.0, -44100.0);
    assert_eq!(fallback_neg, 22050.0);

    // 5. Extreme beat offsets
    let extreme_pos = map_beat_to_sample(&[], 1e9, 120.0, 44100.0);
    assert!(extreme_pos.is_finite());

    let extreme_neg = map_beat_to_sample(&[], -1e9, 120.0, 44100.0);
    assert!(extreme_neg.is_finite());
}

#[test]
fn test_warp_node_process_empty_sample_data() {
    let mut node = WarpNode::new();
    let mut pool = AudioBufferPool::new();
    let ctx = make_context(2, SAMPLE_RATE);

    // None sample data
    node.sample_data = None;
    let out = node.process_buffer(DataBatch::default(), BLOCK_SIZE, &mut pool, &ctx);
    let Some(DataValue::Audio(out_buf)) = out.get(0) else {
        panic!("Expected audio output");
    };
    assert!(out_buf.as_raw().iter().all(|&s| s == 0.0));

    // Empty vec sample data
    node.sample_data = Some(Arc::new(vec![]));
    let out2 = node.process_buffer(DataBatch::default(), BLOCK_SIZE, &mut pool, &ctx);
    let Some(DataValue::Audio(out_buf2)) = out2.get(0) else {
        panic!("Expected audio output");
    };
    assert!(out_buf2.as_raw().iter().all(|&s| s == 0.0));
}

#[test]
fn test_warp_node_negative_transport_position() {
    let mut node = WarpNode::new();
    let sample_data = vec![0.8_f32; 44100 * 2];
    node.sample_data = Some(Arc::new(sample_data));

    let mut pool = AudioBufferPool::new();
    let ctx = make_context(2, SAMPLE_RATE);

    let mut pos_buf = pool.get_audio_buffer_zeroed(BLOCK_SIZE, 1);
    pos_buf.as_raw_mut().fill(-4.0); // -4 beats (pre-roll)

    let batch = DataBatch::new(vec![
        DataValue::Audio(pos_buf),
        DataValue::Control(0.0), // pitch
        DataValue::Control(0.0), // warp mode: Beats
    ]);

    let out = node.process_buffer(batch, BLOCK_SIZE, &mut pool, &ctx);
    let Some(DataValue::Audio(out_buf)) = out.get(0) else {
        panic!("Expected audio output buffer");
    };

    assert_eq!(out_buf.frames(), BLOCK_SIZE);
    for &sample in out_buf.as_raw() {
        assert!(sample.is_finite());
    }
}

#[test]
fn test_warp_node_extreme_pitch_and_modes() {
    let mut node = WarpNode::new();
    let sample_data = (0..44100 * 2)
        .map(|i| (i as f32 * 0.01).sin())
        .collect::<Vec<_>>();
    node.sample_data = Some(Arc::new(sample_data));

    let mut pool = AudioBufferPool::new();
    let ctx = make_context(2, SAMPLE_RATE);

    for mode in [0.0, 1.0, 2.0, 3.0] {
        for pitch in [-24.0, 24.0, -36.0, 36.0] {
            let pos_buf = pool.get_audio_buffer_zeroed(BLOCK_SIZE, 1);

            let batch = DataBatch::new(vec![
                DataValue::Audio(pos_buf),
                DataValue::Control(pitch),
                DataValue::Control(mode),
                DataValue::Control(50.0),
                DataValue::Control(0.0),
            ]);

            let out = node.process_buffer(batch, BLOCK_SIZE, &mut pool, &ctx);
            let Some(DataValue::Audio(out_buf)) = out.get(0) else {
                panic!("Expected audio output");
            };

            assert_eq!(out_buf.frames(), BLOCK_SIZE);
            for &s in out_buf.as_raw() {
                assert!(
                    s.is_finite(),
                    "Non-finite output sample for mode={mode}, pitch={pitch}"
                );
            }
        }
    }
}

#[test]
fn test_warp_node_pitch_curve_automation() {
    let mut node = WarpNode::new();
    let sample_data = vec![0.5_f32; 44100 * 2];
    node.sample_data = Some(Arc::new(sample_data));

    let mut lane = AutomationLane::default();
    lane.points.push(AutomationPoint {
        position_beats: 0.0,
        value: 0.0,
        curve: CurveType::Linear,
    });
    lane.points.push(AutomationPoint {
        position_beats: 2.0,
        value: 12.0, // +12 semitones ramp
        curve: CurveType::Linear,
    });
    node.pitch_curve = Some(PitchCurve { lane });

    let mut pool = AudioBufferPool::new();
    let ctx = make_context(2, SAMPLE_RATE);

    let mut pos_buf = pool.get_audio_buffer_zeroed(BLOCK_SIZE, 1);
    pos_buf.as_raw_mut().fill(1.0); // position at 1.0 beat

    let batch = DataBatch::new(vec![
        DataValue::Audio(pos_buf),
        DataValue::Control(0.0),
        DataValue::Control(3.0), // Complex mode
    ]);

    let out = node.process_buffer(batch, BLOCK_SIZE, &mut pool, &ctx);
    let Some(DataValue::Audio(out_buf)) = out.get(0) else {
        panic!("Expected audio output");
    };

    assert_eq!(out_buf.frames(), BLOCK_SIZE);
    for &s in out_buf.as_raw() {
        assert!(s.is_finite());
    }
}

#[test]
fn test_warp_node_transient_generation_and_markers() {
    let mut node = WarpNode::new();
    let sample_data = (0..44100 * 4)
        .map(|i| if i % 11025 == 0 { 1.0_f32 } else { 0.0_f32 })
        .collect::<Vec<_>>();
    node.sample_data = Some(Arc::new(sample_data));

    node.generate_and_apply_warp_markers(0.25);
    assert_ne!(node.warp_markers.len(), 0);

    let mapped = node.map_beat_to_sample(1.0);
    assert!(mapped.is_finite());
}
