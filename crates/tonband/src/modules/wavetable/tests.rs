use super::*;
use crate::dsp::microfft_wrapper::{Fft2048, FftImpl};

/// Creates a single-cycle sine wave of the given size.
fn make_sine_frame(size: usize) -> Vec<f32> {
    (0..size)
        .map(|i| {
            let p = i as f32 / size as f32 * 2.0 * PI;
            p.sin()
        })
        .collect()
}

/// Creates a single-cycle sawtooth approximation (band-limited to `num_harmonics`).
fn make_saw_frame(size: usize, num_harmonics: usize) -> Vec<f32> {
    (0..size)
        .map(|i| {
            let p = i as f32 / size as f32 * 2.0 * PI;
            let mut s = 0.0f32;
            for h in 1..=num_harmonics {
                s += (p * h as f32).sin() / h as f32;
            }
            s * 0.6
        })
        .collect()
}

#[test]
fn test_multi_frame_creation() {
    let frame_size = 2048;
    let num_frames = 4;
    let raw: Vec<f32> = (0..frame_size * num_frames)
        .map(|i| (i as f32 / frame_size as f32).sin())
        .collect();

    let mf = MultiFrameWavetable::from_raw_samples(&raw, frame_size);

    assert_eq!(mf.frame_size, frame_size);
    assert_eq!(mf.num_frames, num_frames);
    assert_eq!(mf.frames.len(), num_frames);
    for frame in &mf.frames {
        assert_eq!(frame.len(), frame_size);
    }
}

#[test]
fn test_multi_frame_partial_last_frame() {
    let frame_size = 2048;
    // 2.5 frames worth of data.
    let raw: Vec<f32> = vec![0.5; frame_size * 2 + frame_size / 2];
    let mf = MultiFrameWavetable::from_raw_samples(&raw, frame_size);

    assert_eq!(mf.num_frames, 2);
    assert_eq!(mf.frames.len(), 2);
}

#[test]
fn test_single_frame_playback() {
    let sine = make_sine_frame(TABLE_SIZE);
    let mf = MultiFrameWavetable::from_raw_samples(&sine, TABLE_SIZE);

    assert_eq!(mf.num_frames, 1);
    assert_eq!(mf.frames[0].len(), TABLE_SIZE);

    // Verify the frame data roughly matches a sine.
    let quarter = TABLE_SIZE / 4;
    assert!((mf.frames[0][0]).abs() < 0.01, "sine at 0 should be ~0");
    assert!(
        (mf.frames[0][quarter] - 1.0).abs() < 0.01,
        "sine at π/2 should be ~1"
    );
}

#[test]
fn test_builtin_tables_preserved() {
    let node = WavetableNode::default();

    // Table 0 should be a sine wave.
    let quarter = TABLE_SIZE / 4;
    assert!(
        (node.tables.data[0][0]).abs() < 0.05,
        "builtin sine at 0 should be ~0"
    );
    assert!(
        (node.tables.data[0][quarter] - 1.0).abs() < 0.1,
        "builtin sine at π/2 should be ~1, got {}",
        node.tables.data[0][quarter]
    );

    // Table 1 should be a saw-like waveform (non-zero at quarter).
    assert!(
        node.tables.data[1][quarter].abs() > 0.1,
        "builtin saw should have non-trivial amplitude"
    );
}

#[test]
fn test_morphing_continuity() {
    // Test that sample_linear produces continuous output when morph changes smoothly.
    let _node = WavetableNode::default();
    let steps = 100;
    let mut prev = None;
    let max_jump = 0.5; // Maximum allowed jump between adjacent morph values.

    for step in 0..=steps {
        let morph = step as f32 / steps as f32 * 0.999;
        // Use a fixed phase to isolate morph effect.
        let test_node = WavetableNode {
            phase: 0.25, // Quarter cycle.
            ..WavetableNode::default()
        };
        let val = test_node.sample_linear(morph, None, TABLE_SIZE, NUM_TABLES);

        if let Some(prev_val) = prev {
            let diff: f32 = libm::fabsf(val - prev_val);
            assert!(
                diff < max_jump,
                "Discontinuity at morph={morph}: diff={diff} (prev={prev_val}, cur={val})"
            );
        }
        prev = Some(val);
    }
}

#[test]
fn test_anti_aliasing_attenuates_harmonics() {
    // At a high fundamental frequency, fewer harmonics should be summed.
    let size = TABLE_SIZE;
    let saw = make_saw_frame(size, 64);
    let mf = MultiFrameWavetable::from_raw_samples(&saw, size);

    // Compute magnitudes via FFT.
    let mut buf: Vec<Complex<f32>> = mf.frames[0].iter().map(|&v| Complex::new(v, 0.0)).collect();
    buf.resize(Fft2048::SIZE, Complex::new(0.0, 0.0));
    Fft2048::forward(&mut buf);

    let magnitudes: Vec<f32> = buf.iter().map(|c| c.norm()).collect();
    let phases: Vec<f32> = buf.iter().map(|c| c.im.atan2(c.re)).collect();

    // Low frequency → many harmonics included.
    let low_freq_val = render_spectral_sample(&magnitudes, &phases, 0.1, 512);
    // High frequency → few harmonics included (anti-aliased).
    let high_freq_val = render_spectral_sample(&magnitudes, &phases, 0.1, 4);

    // The low-frequency render should use more harmonics and thus differ from
    // the high-frequency (anti-aliased) render.
    let diff = (low_freq_val - high_freq_val).abs();
    assert!(
        diff > 0.01,
        "Anti-aliasing should produce different results: low={low_freq_val}, high={high_freq_val}"
    );
}

#[test]
fn test_morph_sweep_produces_smooth_transitions() {
    // Create a 2-frame wavetable (sine → saw) and sweep the morph parameter.
    // Adjacent morph positions should produce similar but not identical output.
    let frame_size = 128;
    let sine = make_sine_frame(frame_size);
    let saw = make_saw_frame(frame_size, 8);
    let mut raw = sine;
    raw.extend(saw.iter());

    let num_tables = 2;
    let steps = 10;
    let mut prev_output: Option<Vec<f32>> = None;

    for step in 0..=steps {
        let morph = step as f32 / steps as f32 * 0.999;
        let mut output = Vec::with_capacity(frame_size);
        let phase_inc = 1.0 / frame_size as f32;
        let mut node = WavetableNode::default();

        for _ in 0..frame_size {
            output.push(node.sample_linear(morph, Some(&raw), frame_size, num_tables));
            node.phase = (node.phase + phase_inc) % 1.0;
        }

        if let Some(ref prev) = prev_output {
            // Adjacent morph steps should produce different output
            let diff_energy: f64 = output
                .iter()
                .zip(prev.iter())
                .map(|(&a, &b)| ((a - b) as f64).powi(2))
                .sum();
            // The difference should be bounded (not a discontinuous jump)
            let max_step_diff = output
                .iter()
                .zip(prev.iter())
                .map(|(a, b)| (a - b).abs())
                .fold(0.0f32, |a, b| a.max(b));
            assert!(
                max_step_diff < 2.0,
                "Morph step {step}: max sample difference {max_step_diff} should be bounded"
            );
            // But they should differ
            if step > 0 && step < steps {
                assert!(
                    diff_energy > 0.0,
                    "Adjacent morph positions {}/{} should produce different output",
                    step - 1,
                    step
                );
            }
        }
        prev_output = Some(output);
    }
}

#[test]
fn test_morph_endpoints_differ_from_midpoint() {
    // morph=0 should be close to the first frame, morph=1 to the last
    let frame_size = 128;
    let sine = make_sine_frame(frame_size);
    let saw = make_saw_frame(frame_size, 8);
    let mut raw = sine;
    raw.extend(saw.iter());

    let num_tables = 2;
    let phase_inc = 1.0 / frame_size as f32;

    let sample_at_morph = |morph: f32| -> Vec<f32> {
        let mut node = WavetableNode::default();
        let mut output = Vec::with_capacity(frame_size);
        for _ in 0..frame_size {
            output.push(node.sample_linear(morph, Some(&raw), frame_size, num_tables));
            node.phase = (node.phase + phase_inc) % 1.0;
        }
        output
    };

    let out_0 = sample_at_morph(0.0);
    let out_half = sample_at_morph(0.5);
    let out_1 = sample_at_morph(0.999);

    // Endpoints should differ from midpoint
    let diff_0_half: f64 = out_0
        .iter()
        .zip(out_half.iter())
        .map(|(&a, &b)| ((a - b) as f64).powi(2))
        .sum();
    let diff_1_half: f64 = out_1
        .iter()
        .zip(out_half.iter())
        .map(|(&a, &b)| ((a - b) as f64).powi(2))
        .sum();

    assert!(
        diff_0_half > 0.01,
        "morph=0 and morph=0.5 should produce different output, diff={diff_0_half:.6}"
    );
    assert!(
        diff_1_half > 0.01,
        "morph=1 and morph=0.5 should produce different output, diff={diff_1_half:.6}"
    );
}

#[test]
fn test_wavetable_output_is_always_finite() {
    // Verify no NaN/Inf in output across various morph values and frequencies
    let frame_size = 128;
    let sine = make_sine_frame(frame_size);
    let saw = make_saw_frame(frame_size, 8);
    let mut raw = sine;
    raw.extend(saw.iter());

    let num_tables = 2;

    for &morph in &[0.0, 0.25, 0.5, 0.75, 0.999] {
        for &phase_inc in &[0.001, 0.01, 0.1, 0.4] {
            let mut node = WavetableNode::default();
            for i in 0..256 {
                let s = node.sample_linear(morph, Some(&raw), frame_size, num_tables);
                assert!(
                    s.is_finite(),
                    "Sample at morph={morph}, phase_inc={phase_inc}, frame {i} is not finite: {s}"
                );
                node.phase = (node.phase + phase_inc) % 1.0;
            }
        }
    }
}

#[test]
fn test_lerp_phase_wraps_correctly() {
    // Two phases close together should interpolate directly.
    let result = lerp_phase(0.0, 0.5, 0.5);
    assert!((result - 0.25).abs() < 0.01, "Simple lerp failed: {result}");

    // Phases that wrap around ±π should take the short path.
    let a = PI - 0.1;
    let b = -PI + 0.1;
    let mid = lerp_phase(a, b, 0.5);
    // The short arc crosses π, so the midpoint should be near ±π.
    assert!(mid.abs() > PI - 0.2, "Wrapping lerp should cross π: {mid}");
}

#[test]
fn test_spectral_cache_invalidation() {
    let mut node = WavetableNode::default();

    // First call should populate cache.
    let frame = make_sine_frame(TABLE_SIZE);
    node.update_spectral_cache(0.5, &frame, &frame, 0.0);
    assert!((node.cached_morph_pos - 0.5).abs() < MORPH_CACHE_THRESHOLD);

    // Same morph should not re-compute (cache hit).
    let old_mag_0 = node.cached_magnitudes[1];
    node.update_spectral_cache(0.5, &frame, &frame, 0.0);
    assert_eq!(node.cached_magnitudes[1], old_mag_0);

    // Different morph should recompute.
    node.update_spectral_cache(0.9, &frame, &frame, 0.0);
    assert!((node.cached_morph_pos - 0.9).abs() < MORPH_CACHE_THRESHOLD);
}

#[test]
fn test_wavetable_state_spectral_morph_parameter() {
    use crate::data_model::NodeState;
    let mut state = WavetableState::default();
    assert_eq!(state.spectral_morph, 0.0);

    for name in [
        "freq",
        "morph",
        "oversample",
        "custom_table_size",
        "spectral_morph",
        "unison",
        "spread",
        "detune",
        "midi_controlled",
        "window",
    ] {
        assert_eq!(
            state.parameter_index(name),
            WavetableNode::parameter_index(name),
            "WavetableState and WavetableNode index mismatch for {name}"
        );
    }

    assert_eq!(state.parameter_index("spectral_morph"), Some(4));
    state.set_parameter_fast(4, 0.65);
    assert!((state.spectral_morph - 0.65).abs() < 1e-6);
    assert_eq!(state.get_parameter_fast(4), Some(0.65));

    state.set_parameter_fast(4, 0.0);
    assert_eq!(state.spectral_morph, 0.0);
    assert_eq!(state.get_parameter_fast(4), Some(0.0));

    let from_bool: WavetableState =
        serde_json::from_str(r#"{"spectral_morph": true, "pitch": 7.0}"#)
            .expect("bool spectral_morph must deserialize");
    assert_eq!(from_bool.spectral_morph, 1.0);
    assert_eq!(from_bool.pitch, 7.0);
    let from_float: WavetableState =
        serde_json::from_str(r#"{"spectral_morph": 0.42}"#).expect("f32 spectral_morph");
    assert!((from_float.spectral_morph - 0.42).abs() < 1e-6);
}

#[test]
fn test_wavetable_dynamic_morph_refreshes_spectral_cache() {
    use crate::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext};
    let mut node = WavetableNode::default();
    node.set_parameter("spectral_morph", DataValue::Control(1.0));
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(44_100.0, 1, 0);
    let mut morph_buf = pool.get_audio_buffer(64, 1);
    for (i, s) in morph_buf.as_raw_mut().iter_mut().enumerate() {
        *s = 0.25 + 0.5 * (i as f32 / 63.0);
    }
    let batch = DataBatch::new(vec![
        DataValue::Control(220.0),
        DataValue::Audio(morph_buf),
        DataValue::Control(0.0),
        DataValue::None,
        DataValue::Control(2048.0),
        DataValue::Control(1.0),
    ]);
    let out = node.process_buffer(batch, 64, &mut pool, &ctx);
    assert!((node.cached_morph_pos - 0.75).abs() < 1e-4);
    assert!((node.morph - 0.75).abs() < 1e-4);
    out.return_to_pool(&mut pool);
}

#[test]
fn test_morph_sweep_at_different_phases_is_smooth() {
    // Sweep morph from 0..1 at several fixed phases and verify no discontinuities.
    let phases = [0.0, 0.1, 0.25, 0.5, 0.75, 0.99];

    for &phase in &phases {
        let mut prev: Option<f32> = None;
        let steps = 50;
        for step in 0..=steps {
            let morph = step as f32 / steps as f32 * 0.999;
            let node = WavetableNode {
                phase,
                ..WavetableNode::default()
            };
            let val = node.sample_linear(morph, None, TABLE_SIZE, NUM_TABLES);

            assert!(
                val.is_finite(),
                "sample_linear at phase={phase}, morph={morph} should be finite, got {val}"
            );

            if let Some(prev_val) = prev {
                let diff = libm::fabsf(val - prev_val);
                assert!(
                    diff < 1.0,
                    "Large discontinuity at phase={phase}, morph={morph}: \
                         diff={diff} (prev={prev_val}, cur={val})"
                );
            }
            prev = Some(val);
        }
    }
}

#[test]
fn test_morph_endpoints_differ() {
    // morph=0.0 vs morph≈1.0 should produce different output at the same phase.
    let phase = 0.25; // Quarter cycle where differences are most pronounced

    let node = WavetableNode {
        phase,
        ..WavetableNode::default()
    };

    let val_morph_0 = node.sample_linear(0.0, None, TABLE_SIZE, NUM_TABLES);
    let val_morph_half = node.sample_linear(0.5, None, TABLE_SIZE, NUM_TABLES);
    let val_morph_near_1 = node.sample_linear(0.999, None, TABLE_SIZE, NUM_TABLES);

    // At least one pair should differ
    let any_differ = (val_morph_0 - val_morph_half).abs() > 0.01
        || (val_morph_half - val_morph_near_1).abs() > 0.01;

    assert!(
        any_differ,
        "Different morph positions should produce different output: \
             morph0={val_morph_0}, morph0.5={val_morph_half}, morph1={val_morph_near_1}"
    );
}

#[test]
fn test_wavetable_output_bounded_across_morph_range() {
    // Verify all morph positions produce bounded output across the full phase range
    let steps = 20;
    for morph_step in 0..=steps {
        let morph = morph_step as f32 / steps as f32 * 0.999;
        for phase_step in 0..steps {
            // Phase range is [0, 1) — 1.0 wraps to 0.0
            let phase = phase_step as f32 / steps as f32;
            let node = WavetableNode {
                phase,
                ..WavetableNode::default()
            };
            let val = node.sample_linear(morph, None, TABLE_SIZE, NUM_TABLES);
            assert!(
                val.is_finite() && val.abs() < 10.0,
                "sample_linear(morph={morph}, phase={phase}) should be finite and bounded, got {val}"
            );
        }
    }
}

#[test]
fn test_wavetable_unison_spread_detune_state() {
    use crate::data_model::NodeState;

    let mut state = WavetableState::default();
    assert_eq!(state.unison, 1);
    assert_eq!(state.spread, 0.0);
    assert_eq!(state.detune, 0.0);

    let idx_unison = state.parameter_index("unison").expect("unison index");
    let idx_spread = state.parameter_index("spread").expect("spread index");
    let idx_detune = state.parameter_index("detune").expect("detune index");

    state.set_parameter_fast(idx_unison, 4.0);
    state.set_parameter_fast(idx_spread, 0.75);
    state.set_parameter_fast(idx_detune, 0.25);

    assert_eq!(state.unison, 4);
    assert_eq!(state.spread, 0.75);
    assert_eq!(state.detune, 0.25);

    assert_eq!(state.get_parameter_fast(idx_unison), Some(4.0));
    assert_eq!(state.get_parameter_fast(idx_spread), Some(0.75));
    assert_eq!(state.get_parameter_fast(idx_detune), Some(0.25));

    let mut node = WavetableNode::default();
    node.handle_message_impl(crate::graph::GraphMessage::Custom(alloc::sync::Arc::new(
        state,
    )));
    assert_eq!(node.unison, 4.0);
    assert_eq!(node.spread, 0.75);
    assert_eq!(node.detune, 0.25);
}

#[test]
fn test_multi_frame_from_sample_windowed_and_phase_normalized() {
    let frame_size = 2048;
    let sample_rate = 48000.0f32;
    let f0 = 440.0f32;
    let total_samples = (sample_rate * 1.0) as usize; // 1 second sample
    let data: Vec<f32> = (0..total_samples)
        .map(|i| {
            let t = i as f32 / sample_rate;
            let p = 2.0 * PI * f0 * t;
            // Vocal formant approximation: fundamental + 2nd & 3rd harmonics + vibrato
            (p.sin() + 0.6 * (2.0 * p + 0.5).sin() + 0.3 * (3.0 * p + 1.2).sin()) * 0.5
        })
        .collect();

    let mf = MultiFrameWavetable::from_sample(&data, frame_size, WavetableWindow::Hann, true);

    let num_frames = mf.num_frames;
    assert!(num_frames >= 20, "Expected >= 20 frames, got {num_frames}");
    assert_eq!(mf.frame_size, frame_size);
    for frame in &mf.frames {
        assert_eq!(frame.len(), frame_size);
        let max_val = frame.iter().copied().fold(0.0f32, |m, v| m.max(v.abs()));
        assert!(
            (max_val - 1.0).abs() < 1e-3,
            "Frame should be normalized to 1.0 peak, got {max_val}"
        );
    }
}

#[test]
fn test_wavetable_hard_stop_kills_sustain_permanently() {
    use crate::{
        events::{MidiEvent, TimedMidiEvent},
        graph::{AudioBufferPool, DataBatch, DataValue, GraphMessage, GraphNode, ProcessContext},
    };

    let mut node = WavetableNode::default();
    node.set_parameter("midi_controlled", DataValue::Control(1.0));
    node.handle_midi_event_impl(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 1.0,
        },
    });

    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(44_100.0, 2, 0);
    for _ in 0..4 {
        let out = node.process_buffer(DataBatch::default(), 256, &mut pool, &ctx);
        out.return_to_pool(&mut pool);
    }
    assert_eq!(node.active_voices_impl(), 1);

    node.handle_message_impl(GraphMessage::HardStop);
    assert_eq!(node.active_voices_impl(), 0);

    let out_after = node.process_buffer(DataBatch::default(), 256, &mut pool, &ctx);
    let Some(DataValue::Audio(buf)) = out_after.get(0) else {
        panic!("Expected audio output");
    };
    let max_after = buf.as_raw().iter().fold(0.0_f32, |m, &s| m.max(s.abs()));
    assert_eq!(
        max_after, 0.0,
        "Wavetable must stay 0.0 after HardStop (no Sustain resurrection)"
    );
    out_after.return_to_pool(&mut pool);
}

/// Unison voices for the retrigger / normalization regression test.
const RETRIGGER_TEST_UNISON_VOICES: f32 = 4.0;
/// Stereo spread for the retrigger / normalization regression test.
const RETRIGGER_TEST_SPREAD: f32 = 0.8;
/// Processing blocks measured as the steady-state window (after the 20 ms / 882-sample attack settles).
const STEADY_BLOCKS: core::ops::Range<usize> = 4..8;
/// Block at which the same note is retriggered while still sustaining.
const RETRIGGER_BLOCK: usize = 8;
/// Total blocks rendered per probe.
const PROBE_BLOCKS: usize = 10;
/// Frames per processing block.
const PROBE_BLOCK_FRAMES: usize = 256;
/// Allowed retrigger overshoot over the steady-state slope.
const RETRIGGER_SLOPE_TOLERANCE: f32 = 1.08;
/// Minimum steady-state slope proving the voice is actually sounding.
const MIN_AUDIBLE_SLOPE: f32 = 0.05;

/// Largest per-sample left-channel step in the steady window and after a same-note retrigger.
struct SlopeProbe {
    steady_max_delta: f32,
    retrigger_max_delta: f32,
}

/// Plays A4 (+12 st pitch, so 880 Hz) through a MIDI-controlled spectral wavetable and measures slopes.
fn probe_midi_retrigger_slopes(unison: f32, spread: f32) -> SlopeProbe {
    use crate::{
        events::{MidiEvent, TimedMidiEvent},
        graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext},
    };
    const NOTE_A4: u8 = 69;
    const A5_HZ: f32 = 880.0;
    const CONFLICTING_PORT_HZ: f32 = 220.0;

    let mut node = WavetableNode::default();
    node.set_parameter("midi_controlled", DataValue::Control(1.0));
    node.set_parameter("pitch", DataValue::Control(12.0));
    node.set_parameter("unison", DataValue::Control(unison));
    node.set_parameter("spread", DataValue::Control(spread));
    node.set_parameter("spectral_morph", DataValue::Control(1.0));
    node.set_parameter("morph", DataValue::Control(0.35));
    node.set_parameter("attack", DataValue::Control(0.02));
    node.set_parameter("sustain", DataValue::Control(1.0));

    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(44_100.0, 2, 0);
    let note_on = TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: NOTE_A4,
            velocity: 1.0,
        },
    };
    node.handle_midi_event_impl(note_on);

    let mut prev_l = 0.0_f32;
    let mut probe = SlopeProbe {
        steady_max_delta: 0.0,
        retrigger_max_delta: 0.0,
    };
    for block in 0..PROBE_BLOCKS {
        if block == RETRIGGER_BLOCK {
            // Retrigger while sustaining: must not snap the envelope to 0.0.
            node.handle_midi_event_impl(note_on);
        }
        let mut batch = DataBatch::default();
        // The freq port must NOT clobber the MIDI note when midi_controlled=1.
        batch.push(DataValue::Control(CONFLICTING_PORT_HZ));
        let out = node.process_buffer(batch, PROBE_BLOCK_FRAMES, &mut pool, &ctx);
        let Some(DataValue::Audio(buf)) = out.get(0) else {
            panic!("Expected audio output");
        };
        assert!(
            (node.freq * crate::fast_math::semitone_ratio(node.pitch) - A5_HZ).abs() < 0.5,
            "MIDI note frequency must never be overwritten across blocks, got {} Hz",
            node.freq
        );
        for frame in buf.as_raw().as_chunks::<2>().0 {
            let delta = (frame[0] - prev_l).abs();
            if STEADY_BLOCKS.contains(&block) {
                probe.steady_max_delta = probe.steady_max_delta.max(delta);
            }
            if block >= RETRIGGER_BLOCK {
                probe.retrigger_max_delta = probe.retrigger_max_delta.max(delta);
            }
            prev_l = frame[0];
        }
        out.return_to_pool(&mut pool);
    }
    probe
}

#[test]
fn test_wavetable_midi_controlled_retains_note_and_zero_click_retrigger_and_unison_spectral() {
    let single_voice = probe_midi_retrigger_slopes(1.0, 0.0);
    let unison = probe_midi_retrigger_slopes(RETRIGGER_TEST_UNISON_VOICES, RETRIGGER_TEST_SPREAD);
    assert!(
        unison.steady_max_delta > MIN_AUDIBLE_SLOPE,
        "Unison voice must be audible, got steady_max_delta={}",
        unison.steady_max_delta
    );
    assert!(
        unison.steady_max_delta <= single_voice.steady_max_delta,
        "Normalized spread unison must not be steeper than one voice: unison={} single={}",
        unison.steady_max_delta,
        single_voice.steady_max_delta
    );
    for (label, probe) in [("single", &single_voice), ("unison", &unison)] {
        assert!(
            probe.retrigger_max_delta <= probe.steady_max_delta * RETRIGGER_SLOPE_TOLERANCE,
            "{label}: retrigger caused discontinuity: retrigger_max_delta={} > steady_max_delta={}",
            probe.retrigger_max_delta,
            probe.steady_max_delta
        );
    }
}

#[test]
fn test_wavetable_continuous_zero_freq_and_cold_start_ramp() {
    use crate::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext};

    const SR: f32 = 44_100.0;
    const BLOCK_FRAMES: usize = 256;
    const ONSET_CHECK_FRAMES: usize = 16;
    const ACTIVE_FREQ_HZ: f32 = 523.25;
    const MORPH_SINE: f32 = 0.0;
    const MORPH_HALF: f32 = 0.5;
    const MAX_ALLOWED_STEP: f32 = 0.05;

    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(SR, 1, 0);

    // 1. Cold-start at morph=0.5, freq=523.25 Hz (matching Synthesis Showcase PDC boundary) must ramp smoothly from 0.0.
    let mut node = WavetableNode::default();
    let mut active_batch = DataBatch::default();
    active_batch.push(DataValue::Control(ACTIVE_FREQ_HZ));
    active_batch.push(DataValue::Control(MORPH_HALF));
    let active_out = node.process_buffer(active_batch, BLOCK_FRAMES, &mut pool, &ctx);
    let Some(DataValue::Audio(active_buf)) = active_out.get(0) else {
        panic!("Expected audio output");
    };
    let mut prev = 0.0_f32;
    let mut onset_max_step = 0.0_f32;
    for &s in active_buf.as_raw().iter().take(ONSET_CHECK_FRAMES) {
        onset_max_step = onset_max_step.max((s - prev).abs());
        prev = s;
    }
    let peak = active_buf
        .as_raw()
        .iter()
        .fold(0.0_f32, |m, &s| m.max(s.abs()));
    assert!(
        onset_max_step < MAX_ALLOWED_STEP,
        "Cold-start continuous Wavetable onset jumped from 0.0 with step {onset_max_step:.5} >= {MAX_ALLOWED_STEP}"
    );
    assert!(
        peak > 0.3,
        "Continuous Wavetable must reach audible sustain, got {peak}"
    );
    active_out.return_to_pool(&mut pool);

    // 2. Dropping frequency from 523.25 Hz to 0.0 Hz at arbitrary non-zero phase must fade cleanly to 0.0 DC.
    for block in 0..2 {
        let mut idle_batch = DataBatch::default();
        idle_batch.push(DataValue::Control(0.0));
        idle_batch.push(DataValue::Control(MORPH_HALF));
        let idle_out = node.process_buffer(idle_batch, BLOCK_FRAMES, &mut pool, &ctx);
        if block == 1 {
            let Some(DataValue::Audio(idle_buf)) = idle_out.get(0) else {
                panic!("Expected audio output");
            };
            let max_dc = idle_buf
                .as_raw()
                .iter()
                .fold(0.0_f32, |m, &s| m.max(s.abs()));
            assert_eq!(
                max_dc, 0.0,
                "Continuous Wavetable settled at 0.0 Hz must emit 0.0 DC, got {max_dc}"
            );
        }
        idle_out.return_to_pool(&mut pool);
    }

    // 3. Re-activating 0.0 Hz -> 523.25 Hz on Sine (morph=0.0) must remain continuous across the entire block.
    let mut sine_batch = DataBatch::default();
    sine_batch.push(DataValue::Control(ACTIVE_FREQ_HZ));
    sine_batch.push(DataValue::Control(MORPH_SINE));
    let sine_out = node.process_buffer(sine_batch, BLOCK_FRAMES, &mut pool, &ctx);
    let Some(DataValue::Audio(sine_buf)) = sine_out.get(0) else {
        panic!("Expected audio output");
    };
    let mut sine_prev = 0.0_f32;
    let mut sine_max_step = 0.0_f32;
    for &s in sine_buf.as_raw() {
        sine_max_step = sine_max_step.max((s - sine_prev).abs());
        sine_prev = s;
    }
    assert!(
        sine_max_step < 0.09,
        "0.0 Hz -> 523.25 Hz Sine Wavetable activation step too high: {sine_max_step:.5}"
    );
    sine_out.return_to_pool(&mut pool);
}

#[test]
fn test_wavetable_idle_zero_voice_fast_path_and_immediate_note_on_wake() {
    use crate::{
        events::{MidiEvent, TimedMidiEvent},
        graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext},
    };

    let mut node = WavetableNode::default();
    node.set_parameter("midi_controlled", DataValue::Control(1.0));
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(48_000.0, 2, 0);

    let make_midi_gated_batch = || -> DataBatch {
        let mut b = DataBatch::default();
        for _ in 0..10 {
            b.push(DataValue::None);
        }
        b.push(DataValue::Control(1.0));
        b
    };

    assert_eq!(node.active_voices_impl(), 0);
    let idle_out = node.process_buffer(make_midi_gated_batch(), 256, &mut pool, &ctx);
    let idle_buf = idle_out[0].as_audio().expect("audio output");
    assert!(
        idle_buf.is_silent(),
        "Idle MIDI-gated WavetableNode must return silent-flagged buffer via zero-voice fast-path"
    );
    idle_out.return_to_pool(&mut pool);

    // Unchanged idle status polling must be throttled after initial report
    let _first_poll = node.poll_status_impl();
    assert!(
        node.poll_status_impl().is_none(),
        "Idle WavetableNode with unchanged morph must throttle redundant WavetablePosition status updates"
    );

    // Immediate wake on NoteOn
    node.handle_midi_event_impl(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 1.0,
        },
    });
    let wake_out = node.process_buffer(make_midi_gated_batch(), 256, &mut pool, &ctx);
    let wake_buf = wake_out[0].as_audio().expect("audio output");
    let wake_peak = wake_buf
        .as_raw()
        .iter()
        .fold(0.0_f32, |m, &s| m.max(s.abs()));
    assert_eq!(node.active_voices_impl(), 1);
    assert!(
        !wake_buf.is_silent() && wake_peak > 0.05,
        "WavetableNode must wake immediately on NoteOn, got peak={wake_peak}"
    );
    wake_out.return_to_pool(&mut pool);
}

#[test]
fn test_ml88_builtin_phase_dispersion_step_ceiling_and_mpe_stale_note_off() {
    use crate::{
        events::{MidiEvent, TimedMidiEvent},
        graph::{AudioBufferPool, DataValue, GraphNode, ProcessContext},
    };

    const SR_HZ: f32 = 48_000.0;
    const BLOCK_FRAMES: usize = 256;
    const MAX_STEADY_STEP: f32 = 0.50;
    const MIN_SUSTAIN_RMS: f32 = 0.05;

    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(SR_HZ, 2, 0);
    let mut wt = WavetableNode::default();
    wt.activate_impl(f64::from(SR_HZ), BLOCK_FRAMES);
    wt.release = 0.005;
    wt.handle_midi_event_impl(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 1,
            note: 60,
            velocity: 0.85,
        },
    });
    wt.handle_midi_event_impl(TimedMidiEvent {
        timing: 10,
        event: MidiEvent::NoteOn {
            channel: 2,
            note: 60,
            velocity: 0.85,
        },
    });
    wt.handle_midi_event_impl(TimedMidiEvent {
        timing: 20,
        event: MidiEvent::NoteOff {
            channel: 1,
            note: 60,
            velocity: 0.0,
        },
    });
    let out0 = wt.process_buffer(
        wt.create_input_batch(&mut pool),
        BLOCK_FRAMES,
        &mut pool,
        &ctx,
    );
    out0.return_to_pool(&mut pool);
    assert_eq!(wt.active_note, Some(60));
    assert_eq!(wt.active_channel, Some(2));

    let mut steady_l = Vec::with_capacity(BLOCK_FRAMES * 4);
    for _ in 0..6 {
        let out = wt.process_buffer(
            wt.create_input_batch(&mut pool),
            BLOCK_FRAMES,
            &mut pool,
            &ctx,
        );
        if let Some(DataValue::Audio(b)) = out.get(0) {
            for pair in b.as_raw().as_chunks::<2>().0 {
                steady_l.push(pair[0]);
            }
        }
        out.return_to_pool(&mut pool);
    }
    let tail = &steady_l[BLOCK_FRAMES * 2..];
    let rms = libm::sqrtf(tail.iter().map(|s| s * s).sum::<f32>() / (tail.len() as f32));
    let max_step = tail
        .windows(2)
        .fold(0.0_f32, |m, w| m.max((w[1] - w[0]).abs()));
    assert!(
        rms > MIN_SUSTAIN_RMS,
        "expected sustaining ch=2 voice, rms={rms}"
    );
    assert!(
        max_step < MAX_STEADY_STEP,
        "Schroeder phase-dispersed built-in C4 step {max_step:.4} exceeded {MAX_STEADY_STEP}"
    );
}
