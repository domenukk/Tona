use super::*;
use crate::graph::{AudioBufferPool, DataValue, GraphNode, ProcessContext};

#[test]
fn test_pitch_lock_process() {
    let mut node = PitchLockNode::default();
    node.activate_impl(48000.0, 128);
    node.activate(48000.0, 128);
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::<'_> {
        channels: 1,
        ..Default::default()
    };

    let mut batch = pool.get_data_batch(1);
    let mut audio_in = pool.get_audio_buffer(128, 1);
    for i in 0..128 {
        audio_in.as_raw_mut()[i] = (i as f32 * 0.1).sin();
    }
    batch.push(DataValue::Audio(audio_in));

    let outputs = node.process_buffer(batch, 128, &mut pool, &context);

    assert_eq!(outputs.len(), 1);
    let out_audio = outputs[0].as_audio().unwrap();
    assert_eq!(out_audio.frames(), 128);
    assert_eq!(out_audio.channels(), 1);
}

#[test]
fn test_pitch_lock_default_state() {
    let node = PitchLockNode::default();
    assert_eq!(node.speed, 0.5);
    assert_eq!(node.amount, 1.0);
    assert_eq!(node.mix, 1.0);
    assert_eq!(node.root, 0.0);
    assert_eq!(node.scale, 0.0);
    assert_eq!(node.mode, 0.0);
    assert_eq!(node.detected_pitch_hz, 0.0);
    assert_eq!(node.target_pitch_hz, 0.0);
}

#[test]
fn test_pitch_lock_nearest_note_freq() {
    // A4 = 440 Hz should snap to itself
    let result = PitchLockNode::nearest_note_freq(440.0);
    assert!(
        (result - 440.0).abs() < 1.0,
        "440 Hz should snap to ~440, got {result}"
    );

    // 0 Hz edge case
    let result = PitchLockNode::nearest_note_freq(0.0);
    assert_eq!(result, 0.0, "0 Hz should return 0");

    // Negative freq edge case
    let result = PitchLockNode::nearest_note_freq(-100.0);
    assert_eq!(result, 0.0, "Negative frequency should return 0");
}

#[test]
fn test_pitch_lock_detect_pitch_and_reference_anchor() {
    let sample_rate = 44100.0;
    let signal: Vec<f32> = (0..1024)
        .map(|i| (core::f32::consts::TAU * 220.0 * (i as f32) / sample_rate).sin())
        .collect();
    let mut yin_buf = Vec::new();
    let detected = PitchLockNode::detect_pitch(&signal, sample_rate, &mut yin_buf, None)
        .expect("should detect 220 Hz sine pitch");
    assert!(
        (detected - 220.0).abs() < 2.0,
        "Expected ~220 Hz, got {detected}"
    );
    let anchored =
        PitchLockNode::detect_pitch_with_reference(&signal, sample_rate, &mut yin_buf, None, 220.0)
            .expect("should detect 220 Hz with reference anchor");
    assert!(
        (anchored - 220.0).abs() < 2.0,
        "Expected ~220 Hz with reference anchor, got {anchored}"
    );
}

#[test]
fn test_pitch_lock_scale_quantization() {
    // C Major (root = 0, scale = 1): C#4 (MIDI 61.3 = ~282 Hz) must snap to D4 (MIDI 62 = 293.66 Hz)
    let snapped_major = PitchLockNode::quantize_freq_to_scale(282.0, 0, 1);
    assert!(
        (snapped_major - 293.66).abs() < 1.5,
        "282 Hz in C Major should snap to D4 (~293.66 Hz), got {snapped_major}"
    );

    // C Minor (root = 0, scale = 2): E4 (MIDI 64 = 329.63 Hz) is out-of-scale; 318 Hz snaps to Eb4 (MIDI 63 = 311.13 Hz)
    let snapped_minor = PitchLockNode::quantize_freq_to_scale(318.0, 0, 2);
    assert!(
        (snapped_minor - 311.13).abs() < 1.5,
        "318 Hz in C Minor should snap to Eb4 (~311.13 Hz), got {snapped_minor}"
    );
}

#[test]
fn test_pitch_lock_melody_mode_midi_lock_and_glide() {
    let mut node = PitchLockNode::default();
    node.set_parameter(
        "mode",
        DataValue::Control(f32::from(PITCH_LOCK_MODE_MELODY)),
    );
    node.set_parameter("speed", DataValue::Control(1.0));
    node.sync_state_from_fields();

    // Send MIDI NoteOn for A4 (MIDI 69 = 440 Hz) on MPE channel 1
    node.handle_midi_event(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 1,
            note: 69,
            velocity: 0.9,
        },
    });
    assert_eq!(node.active_note_count(), 1);
    let target_a4 = node.resolve_target_pitch_hz(220.0);
    assert!(
        (target_a4 - 440.0).abs() < 0.5,
        "Melody mode should lock 220 Hz input to MIDI 69 (440 Hz), got {target_a4}"
    );

    // Apply +12st MPE pitch-bend glide (+12 / 48 = +0.25 normalized bend on channel 1) -> A5 (880 Hz)
    node.handle_midi_event(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::PitchBend {
            channel: 1,
            value: 0.25,
        },
    });
    let target_a5 = node.resolve_target_pitch_hz(220.0);
    assert!(
        (target_a5 - 880.0).abs() < 1.0,
        "Melody mode with +12st MPE bend should lock to 880 Hz, got {target_a5}"
    );
}

#[test]
fn test_pitch_lock_chord_mode_polyphonic_harmonizer() {
    let mut node = PitchLockNode::default();
    node.activate(48000.0, 512);
    node.set_parameter("mode", DataValue::Control(f32::from(PITCH_LOCK_MODE_CHORD)));
    node.set_parameter("speed", DataValue::Control(1.0));
    node.set_parameter("spread", DataValue::Control(0.8));

    // Hold a C minor triad (C4 = 60, Eb4 = 63, G4 = 67)
    for note in [60u8, 63, 67] {
        node.handle_midi_event(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note,
                velocity: 0.85,
            },
        });
    }
    assert_eq!(node.active_note_count(), 3);

    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::<'_> {
        channels: 2,
        sample_rate: 48000.0,
        ..Default::default()
    };

    let mut rms = 0.0f32;
    let mut stereo_diff = 0.0f32;
    for block in 0..6 {
        let mut batch = pool.get_data_batch(1);
        let mut audio_in = pool.get_audio_buffer(512, 2);
        let raw = audio_in.as_raw_mut();
        for i in 0..512 {
            let t = (block * 512 + i) as f32 / 48000.0;
            let s = (core::f32::consts::TAU * 261.63 * t).sin() * 0.5;
            raw[i * 2] = s;
            raw[i * 2 + 1] = s;
        }
        batch.push(DataValue::Audio(audio_in));
        let outputs = node.process_buffer(batch, 512, &mut pool, &context);
        let out_raw = outputs[0].as_audio().unwrap().as_raw();
        if block >= 2 {
            for frame in out_raw.as_chunks::<2>().0 {
                rms += frame[0] * frame[0] + frame[1] * frame[1];
                stereo_diff += (frame[0] - frame[1]).abs();
            }
        }
    }
    assert!(
        rms > 1.0,
        "Chord mode must produce audible harmonized output"
    );
    assert!(
        stereo_diff > 0.1,
        "Chord mode with spread > 0 must pan harmony voices across L/R"
    );
}

#[test]
fn test_pitch_lock_state_parameter_roundtrip() {
    use crate::data_model::NodeState;
    let mut state = PitchLockState::default();

    state.set_parameter("speed", DataValue::Control(0.8));
    assert_eq!(state.get_parameter("speed"), Some(DataValue::Control(0.8)));

    state.set_parameter("amount", DataValue::Control(0.3));
    assert_eq!(state.get_parameter("amount"), Some(DataValue::Control(0.3)));

    state.set_parameter("mix", DataValue::Control(0.7));
    assert_eq!(state.get_parameter("mix"), Some(DataValue::Control(0.7)));

    state.set_parameter("root", DataValue::Control(9.0));
    assert_eq!(state.get_parameter("root"), Some(DataValue::Control(9.0)));

    state.set_parameter("scale", DataValue::Control(2.0));
    assert_eq!(state.get_parameter("scale"), Some(DataValue::Control(2.0)));

    state.set_parameter("mode", DataValue::Control(2.0));
    assert_eq!(state.get_parameter("mode"), Some(DataValue::Control(2.0)));

    assert!(state.get_parameter("nonexistent").is_none());
}

#[test]
fn test_pitch_lock_formant_preserve_toggle() {
    use crate::data_model::NodeState;
    let mut state = PitchLockState::default();
    assert!(state.formant_preserve);

    state.set_parameter("formant_preserve", DataValue::Control(0.0));
    assert!(!state.formant_preserve);

    state.set_parameter("formant_preserve", DataValue::Control(1.0));
    assert!(state.formant_preserve);
}

const RESET_TEST_SAMPLE_RATE: f64 = 48_000.0;
const RESET_TEST_BLOCK: usize = 512;
const RESET_TEST_WARMUP_BLOCKS: usize = 8;
/// Slightly off-pitch tone (A3 is 220 Hz) so the shifter actively corrects.
const RESET_TEST_TONE_HZ: f32 = 231.0;
const RESET_TEST_TOLERANCE: f32 = 1e-6;

fn pitch_lock_block(node: &mut PitchLockNode, pool: &mut AudioBufferPool) -> Vec<f32> {
    let context = ProcessContext::<'_> {
        channels: 1,
        sample_rate: RESET_TEST_SAMPLE_RATE,
        ..Default::default()
    };
    let mut batch = pool.get_data_batch(1);
    let mut audio_in = pool.get_audio_buffer(RESET_TEST_BLOCK, 1);
    for (i, sample) in audio_in.as_raw_mut().iter_mut().enumerate() {
        let t = i as f32 / RESET_TEST_SAMPLE_RATE as f32;
        *sample = (core::f32::consts::TAU * RESET_TEST_TONE_HZ * t).sin();
    }
    batch.push(DataValue::Audio(audio_in));
    let outputs = node.process_buffer(batch, RESET_TEST_BLOCK, pool, &context);
    outputs[0].as_audio().unwrap().as_raw().to_vec()
}

#[test]
fn test_pitch_lock_reset_matches_fresh_instance() {
    let mut pool = AudioBufferPool::new();
    let mut fresh = PitchLockNode::default();
    fresh.activate(RESET_TEST_SAMPLE_RATE, RESET_TEST_BLOCK);
    let expected = pitch_lock_block(&mut fresh, &mut pool);

    let mut node = PitchLockNode::default();
    node.activate(RESET_TEST_SAMPLE_RATE, RESET_TEST_BLOCK);
    for _ in 0..RESET_TEST_WARMUP_BLOCKS {
        pitch_lock_block(&mut node, &mut pool);
    }
    assert!(node.detected_pitch_hz > 0.0, "warm-up must detect a pitch");
    node.reset();
    let actual = pitch_lock_block(&mut node, &mut pool);

    for (i, (a, e)) in actual.iter().zip(&expected).enumerate() {
        assert!(
            (a - e).abs() <= RESET_TEST_TOLERANCE,
            "sample {i}: reset {a} vs fresh {e}"
        );
    }
}

#[test]
fn test_pitch_lock_melody_mode_live_yin_tracks_drifting_input_with_reference_pitch() {
    let sample_rate = 44_100.0f32;
    let block_size = 512usize;
    let total_blocks = 180usize;
    let total_samples = total_blocks * block_size;

    let mut node = PitchLockNode::default();
    node.activate(f64::from(sample_rate), block_size);
    node.set_parameter(
        "mode",
        DataValue::Control(f32::from(PITCH_LOCK_MODE_MELODY)),
    );
    node.set_parameter("reference_pitch", DataValue::Control(220.0));
    node.set_parameter("speed", DataValue::Control(1.0));
    node.set_parameter("amount", DataValue::Control(1.0));
    node.set_parameter("mix", DataValue::Control(1.0));
    node.set_parameter("formant_preserve", DataValue::Control(0.0));

    // Hold MIDI note 60 (C4 = 261.6256 Hz)
    node.handle_midi_event(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 0.9,
        },
    });

    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::<'_> {
        channels: 1,
        sample_rate: f64::from(sample_rate),
        ..Default::default()
    };

    let start_hz = 196.0f32; // G3
    let end_hz = 246.94f32; // B3
    let target_c4_hz = 261.6256f32;
    let mut phase = 0.0f32;
    let mut out_samples = Vec::with_capacity(total_samples);

    for block in 0..total_blocks {
        let mut batch = pool.get_data_batch(1);
        let mut audio_in = pool.get_audio_buffer(block_size, 1);
        let raw = audio_in.as_raw_mut();
        for (i, slot) in raw.iter_mut().enumerate() {
            let global_idx = block * block_size + i;
            let progress = global_idx as f32 / total_samples as f32;
            let inst_hz = start_hz + (end_hz - start_hz) * progress;
            *slot = libm::sinf(phase) * 0.7;
            phase = (phase + core::f32::consts::TAU * inst_hz / sample_rate)
                .rem_euclid(core::f32::consts::TAU);
        }
        batch.push(DataValue::Audio(audio_in));
        let outputs = node.process_buffer(batch, block_size, &mut pool, &context);
        let out_raw = outputs[0].as_audio().unwrap().as_raw();
        out_samples.extend_from_slice(out_raw);
    }

    // Measure pitch in early, middle, and late windows after initial detector settle
    let mut yin_buf = Vec::new();
    for &window_start in &[
        total_samples / 5,
        total_samples / 2,
        (total_samples * 4) / 5,
    ] {
        let seg = &out_samples[window_start..window_start + 4096];
        let detected = PitchLockNode::detect_pitch(seg, sample_rate, &mut yin_buf, None)
            .expect("should detect locked C4 pitch across drifting input");
        let cents_err = (1200.0 * libm::log2f(detected / target_c4_hz)).abs();
        assert!(
            cents_err < 15.0,
            "Expected locked C4 ({target_c4_hz:.2} Hz) within 15 cents at sample {window_start}, got {detected:.2} Hz ({cents_err:.2} cents)"
        );
    }
}

#[test]
fn test_pitch_lock_pre_pitched_negative_reference_sentinel_bypasses_grain_until_bend() {
    let mut node = PitchLockNode::default();
    node.set_parameter(
        "mode",
        DataValue::Control(f32::from(PITCH_LOCK_MODE_MELODY)),
    );
    node.set_parameter("reference_pitch", DataValue::Control(-1.0));
    node.sync_state_from_fields();
    node.handle_midi_event(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 1,
            note: 60,
            velocity: 0.9,
        },
    });
    assert!(
        (node.resolve_target_pitch_hz(207.65) - 207.65).abs() < 1e-3,
        "Pre-pitched sentinel (< 0) with 0 bend must preserve detected syllable pitch"
    );
}

#[cfg(feature = "std")]
#[test]
fn test_pitch_lock_192khz_rt_zero_alloc_low_bass_detection() {
    let mut node = PitchLockNode::default();
    let orig_yin_ptr = node.yin_buffer.as_ptr();
    let orig_contig_ptr = node.contiguous_buffer.as_ptr();
    let orig_delay_ptr = node.delay_buffer.as_ptr();

    let sample_rate = 192_000.0f32;
    let block_size = 512usize;
    let channels = 2usize;
    let mut pool = AudioBufferPool::new();
    pool.set_expansion_policy(true);
    let warm_bufs: alloc::vec::Vec<_> = (0..8)
        .map(|_| pool.get_audio_buffer(block_size, channels))
        .collect();
    for warm in warm_bufs {
        pool.return_audio_buffer(warm);
    }
    pool.set_expansion_policy(false);
    let context = ProcessContext::<'_> {
        channels,
        sample_rate: f64::from(sample_rate),
        ..Default::default()
    };

    let target_hz = 95.0f32;
    let mut phase = 0.0f32;
    let rt_guard = crate::safety::RealTimeGuard::new();
    for _ in 0..16 {
        let mut batch = pool.get_data_batch(1);
        let mut audio_in = pool.get_audio_buffer(block_size, channels);
        let raw = audio_in.as_raw_mut();
        for frame in 0..block_size {
            let s = libm::sinf(phase) * 0.65;
            raw[frame * channels] = s;
            raw[frame * channels + 1] = s;
            phase = (phase + core::f32::consts::TAU * target_hz / sample_rate)
                .rem_euclid(core::f32::consts::TAU);
        }
        batch.push(DataValue::Audio(audio_in));
        let mut outputs = node.process_buffer(batch, block_size, &mut pool, &context);
        if let Some(DataValue::Audio(out_buf)) = outputs.pop() {
            pool.return_audio_buffer(out_buf);
        }
    }
    drop(rt_guard);

    assert_eq!(node.yin_buffer.as_ptr(), orig_yin_ptr);
    assert_eq!(node.contiguous_buffer.as_ptr(), orig_contig_ptr);
    assert_eq!(node.delay_buffer.as_ptr(), orig_delay_ptr);
    assert!(
        core::mem::size_of::<PitchLockNode>() <= 1_024,
        "PitchLockNode exceeded 1,024 B inline cap: {} B",
        core::mem::size_of::<PitchLockNode>()
    );
    let cents_err = (1200.0 * libm::log2f(node.detected_pitch_hz / target_hz)).abs();
    assert!(
        cents_err < 15.0,
        "Expected 95 Hz detection at 192 kHz in RT context without reallocation, got {:.2} Hz ({cents_err:.2} cents)",
        node.detected_pitch_hz
    );
}

#[test]
fn test_pitch_lock_mpe_channel_unison_nonfinite_quantize_and_small_block_hop_parity() {
    // 1. Non-finite and non-positive frequency/MIDI quantization guards.
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 0.0, -440.0] {
        assert_eq!(PitchLockNode::quantize_freq_to_scale(bad, 0, 1), 0.0);
    }
    for bad_midi in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -1.0e9, 1.0e9] {
        assert!(PitchLockNode::quantize_midi_to_scale(bad_midi, 0, 2).is_finite());
    }

    // 2. MPE channel-isolated unison notes: NoteOff on channel 2 preserves channel 3 unison C4.
    let mut node = PitchLockNode::default();
    node.handle_midi_event(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 2,
            note: 60,
            velocity: 0.8,
        },
    });
    node.handle_midi_event(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 3,
            note: 60,
            velocity: 0.9,
        },
    });
    assert_eq!(node.active_note_count(), 2);
    node.handle_midi_event(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOff {
            channel: 2,
            note: 60,
            velocity: 0.0,
        },
    });
    assert_eq!(node.active_note_count(), 1);
    node.handle_midi_event(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOff {
            channel: 3,
            note: 60,
            velocity: 0.0,
        },
    });
    assert_eq!(node.active_note_count(), 0);

    // 3. Persistent `analysis_hop_counter`: 32 x 16-sample blocks match 1 x 512-sample block bit-for-bit.
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::<'_> {
        channels: 1,
        sample_rate: 48_000.0,
        ..Default::default()
    };
    let mut n_large = PitchLockNode::default();
    let mut n_small = PitchLockNode::default();
    n_large.activate(48_000.0, 512);
    n_small.activate(48_000.0, 16);
    let signal: Vec<f32> = (0..1_024)
        .map(|i| 0.5 * libm::sinf(core::f32::consts::TAU * 231.0 * (i as f32) / 48_000.0))
        .collect();
    let mut out_large = Vec::with_capacity(signal.len());
    for chunk in signal.chunks(512) {
        let mut batch = pool.get_data_batch(1);
        let mut buf = pool.get_audio_buffer(512, 1);
        buf.as_raw_mut().copy_from_slice(chunk);
        batch.push(DataValue::Audio(buf));
        let res = n_large.process_buffer(batch, 512, &mut pool, &ctx);
        out_large.extend_from_slice(res[0].as_audio().unwrap().as_raw());
    }
    let mut out_small = Vec::with_capacity(signal.len());
    for chunk in signal.chunks(16) {
        let mut batch = pool.get_data_batch(1);
        let mut buf = pool.get_audio_buffer(16, 1);
        buf.as_raw_mut().copy_from_slice(chunk);
        batch.push(DataValue::Audio(buf));
        let res = n_small.process_buffer(batch, 16, &mut pool, &ctx);
        out_small.extend_from_slice(res[0].as_audio().unwrap().as_raw());
    }
    assert_eq!(n_small.analysis_hop_counter, n_large.analysis_hop_counter);
    for (idx, (&a, &b)) in out_small.iter().zip(&out_large).enumerate() {
        assert!(
            (a - b).abs() <= 1.0e-6,
            "16-frame vs 512-frame hop drift at sample {idx}: {a} vs {b}"
        );
    }
}

fn drive_pitch_lock_frames(
    node: &mut PitchLockNode,
    pool: &mut AudioBufferPool,
    (sample_rate, channels, total_frames): (f32, usize, usize),
    (freq_hz, amp): (f32, f32),
    mut capture_ch0: Option<&mut Vec<f32>>,
) {
    const BLOCK: usize = 512;
    let ctx = ProcessContext::<'_> {
        channels,
        sample_rate: f64::from(sample_rate),
        ..Default::default()
    };
    let mut done = 0_usize;
    let mut phase = 0.0_f32;
    let dphi = core::f32::consts::TAU * freq_hz / sample_rate;
    while done < total_frames {
        let n = (total_frames - done).min(BLOCK);
        let mut batch = pool.get_data_batch(1);
        let mut buf = pool.get_audio_buffer(n, channels);
        let raw = buf.as_raw_mut();
        for f in 0..n {
            let s = if freq_hz > 0.0 {
                let v = libm::sinf(phase) * amp;
                phase += dphi;
                if phase >= core::f32::consts::TAU {
                    phase -= core::f32::consts::TAU;
                }
                v
            } else {
                amp
            };
            for c in 0..channels {
                raw[f * channels + c] = s;
            }
        }
        batch.push(DataValue::Audio(buf));
        let mut outputs = node.process_buffer(batch, n, pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = outputs.pop() else {
            panic!("PitchLockNode must emit one audio output buffer");
        };
        let out_raw = out_buf.as_raw();
        assert_eq!(out_raw.len(), n * channels);
        assert!(
            out_raw.iter().all(|v| v.is_finite()),
            "non-finite PitchLockNode output at sr={sample_rate}, ch={channels}, frame={done}"
        );
        if let Some(dst) = capture_ch0.as_deref_mut() {
            for f in 0..n {
                dst.push(out_raw[f * channels]);
            }
        }
        pool.return_audio_buffer(out_buf);
        done += n;
    }
}

#[test]
fn test_pitch_lock_ring_geometry_channel_switch_and_sample_rate_resize_safety() {
    assert!(
        core::mem::size_of::<PitchLockNode>() <= 1_024,
        "PitchLockNode exceeded 1,024 B inline cap: {} B",
        core::mem::size_of::<PitchLockNode>()
    );
    let mut pool = AudioBufferPool::new();
    let target_hz = 220.0_f32;

    // (a) Mono 80,000 frames -> live stereo switch without OOB panic, with finite locked output.
    let mut node_a = PitchLockNode::default();
    node_a.activate(44_100.0, 512);
    drive_pitch_lock_frames(
        &mut node_a,
        &mut pool,
        (44_100.0, 1, 76_000),
        (0.0, 0.0),
        None,
    );
    drive_pitch_lock_frames(
        &mut node_a,
        &mut pool,
        (44_100.0, 1, 4_000),
        (330.0, 0.55),
        None,
    );
    assert_eq!(node_a.total_written, 80_000);
    drive_pitch_lock_frames(
        &mut node_a,
        &mut pool,
        (44_100.0, 2, 4_096),
        (target_hz, 0.6),
        None,
    );
    assert_eq!(node_a.last_ring_channels, 2);
    assert_eq!(
        node_a.write_pos,
        (node_a.total_written % (node_a.last_frames_cap as u64)) as usize
    );
    assert!(
        (1_200.0 * libm::log2f(node_a.detected_pitch_hz / target_hz)).abs() < 12.0,
        "expected 220 Hz lock after 1->2 channel switch, got {} Hz",
        node_a.detected_pitch_hz
    );

    // (b) activate(192 kHz) -> 100,000 stereo frames -> activate(44.1 kHz) -> stereo block (no OOB).
    let mut node_b = PitchLockNode::default();
    node_b.activate(192_000.0, 512);
    drive_pitch_lock_frames(
        &mut node_b,
        &mut pool,
        (192_000.0, 2, 96_000),
        (0.0, 0.0),
        None,
    );
    drive_pitch_lock_frames(
        &mut node_b,
        &mut pool,
        (192_000.0, 2, 4_000),
        (330.0, 0.55),
        None,
    );
    assert_eq!(node_b.total_written, 100_000);
    node_b.activate(44_100.0, 512);
    assert_eq!(
        (
            node_b.write_pos,
            node_b.total_written,
            node_b.last_frames_cap
        ),
        (0, 0, 0)
    );
    drive_pitch_lock_frames(
        &mut node_b,
        &mut pool,
        (44_100.0, 2, 512),
        (target_hz, 0.6),
        None,
    );
    assert_eq!(node_b.write_pos, 512);

    // (c) activate(44.1 kHz) -> wrap 100,000 stereo frames -> activate(48 kHz) -> clean YIN lock.
    let mut node_c = PitchLockNode::default();
    node_c.activate(44_100.0, 512);
    node_c.set_parameter("speed", DataValue::Control(1.0));
    drive_pitch_lock_frames(
        &mut node_c,
        &mut pool,
        (44_100.0, 2, 92_000),
        (0.0, 0.35),
        None,
    );
    drive_pitch_lock_frames(
        &mut node_c,
        &mut pool,
        (44_100.0, 2, 8_000),
        (349.23, 0.6),
        None,
    );
    assert_eq!(node_c.total_written, 100_000);
    node_c.activate(48_000.0, 512);
    let mut out_48k = Vec::with_capacity(12_288);
    drive_pitch_lock_frames(
        &mut node_c,
        &mut pool,
        (48_000.0, 2, 12_288),
        (target_hz, 0.6),
        Some(&mut out_48k),
    );
    assert_eq!(
        node_c.write_pos,
        (node_c.total_written % (node_c.last_frames_cap as u64)) as usize
    );
    let det_cents = (1_200.0 * libm::log2f(node_c.detected_pitch_hz / target_hz)).abs();
    assert!(
        det_cents < 10.0,
        "expected YIN lock to 220 Hz after 44.1->48 kHz resize, got {} Hz ({det_cents:.2} cents)",
        node_c.detected_pitch_hz
    );
    let tail = &out_48k[6_144..10_240];
    let tail_rms = libm::sqrtf(tail.iter().map(|s| s * s).sum::<f32>() / (tail.len() as f32));
    let max_step = tail
        .windows(2)
        .map(|w| (w[1] - w[0]).abs())
        .fold(0.0_f32, f32::max);
    let mut yin_buf = Vec::new();
    let out_hz = PitchLockNode::detect_pitch(tail, 48_000.0, &mut yin_buf, None)
        .expect("48 kHz post-resize output must carry a clean periodic pitch");
    let out_cents = (1_200.0 * libm::log2f(out_hz / target_hz)).abs();
    assert!(
        tail_rms > 0.25 && max_step < 0.15 && out_cents < 15.0,
        "post-resize output corrupted: rms={tail_rms:.4}, max_step={max_step:.4}, out_hz={out_hz:.2} ({out_cents:.2}c)"
    );

    // Also verify in-place `process()` delay_buffer resize stays synchronized with `total_written`.
    let mut node_d = PitchLockNode::default();
    node_d.activate(44_100.0, 512);
    let max_ch = PITCH_LOCK_MAX_CHANNELS;
    drive_pitch_lock_frames(
        &mut node_d,
        &mut pool,
        (44_100.0, max_ch, 12_000),
        (0.0, 0.3),
        None,
    );
    drive_pitch_lock_frames(
        &mut node_d,
        &mut pool,
        (48_000.0, max_ch, 6_144),
        (target_hz, 0.6),
        None,
    );
    assert_eq!(
        node_d.write_pos,
        (node_d.total_written % (node_d.last_frames_cap as u64)) as usize
    );
    assert!(
        (1_200.0 * libm::log2f(node_d.detected_pitch_hz / target_hz)).abs() < 12.0,
        "expected 220 Hz lock after in-place ring resize, got {} Hz",
        node_d.detected_pitch_hz
    );
}

#[test]
fn test_pitch_lock_simd_yin_sweep_narrow_fallback_edge_and_192khz_accuracy() {
    // 1. Direct `compute_yin_difference_into` parity across odd/prime/large window & lag sizes.
    let synth_sig: Vec<f32> = (0..3_200)
        .map(|i| {
            let t = i as f32;
            0.58 * libm::sinf(0.0831 * t) + 0.29 * libm::cosf(0.2417 * t - 0.3)
        })
        .collect();
    for &(w, mt) in &[
        (0_usize, 0_usize),
        (0, 17),
        (1, 1),
        (3, 7),
        (7, 15),
        (15, 16),
        (16, 17),
        (17, 31),
        (31, 63),
        (63, 65),
        (65, 63),
        (513, 65),
        (768, 513),
        (1536, 768),
        (1536, 1536),
    ] {
        let mut simd_out = vec![-1.0_f32; mt + 1];
        crate::pitch_detection::compute_yin_difference_into(&synth_sig, w, mt, &mut simd_out);
        assert_eq!(simd_out[0], 0.0);
        for (tau, &got) in simd_out.iter().enumerate().skip(1) {
            let mut exp = 0.0_f32;
            for j in 0..w {
                let d = synth_sig[j] - synth_sig[j + tau];
                exp += d * d;
            }
            let rel_err = if exp == 0.0 {
                got.abs()
            } else {
                (got - exp).abs() / exp.max(1.0e-6)
            };
            assert!(
                rel_err < 1.0e-5,
                "PitchLock YIN diff mismatch at (w={w}, mt={mt}, tau={tau}): got={got}, exp={exp}, rel={rel_err:.3e}"
            );
        }
    }

    // 2. Zero-reallocation `PitchLockNode::detect_pitch` across 55..880 Hz (48 kHz & 192 kHz),
    //    narrow-search hits, and sudden low/high jump fallbacks, plus 55..1,760 Hz `detect_pitch_yin`.
    for &sr in &[48_000.0_f32, 192_000.0] {
        let win_len = scaled_analysis_window_size(sr);
        let prealloc = ((sr / 40.0) as usize).max(win_len) + 2;
        let mut yin_buf = vec![0.0_f32; prealloc];
        let base_ptr = yin_buf.as_ptr();

        for &freq in &[55.0_f32, 82.41, 110.0, 220.0, 329.63, 440.0, 659.25, 880.0] {
            let sig: Vec<f32> = (0..win_len)
                .map(|i| {
                    let ph = core::f32::consts::TAU * freq * (i as f32) / sr;
                    0.7 * libm::sinf(ph) + 0.2 * libm::sinf(2.0 * ph)
                })
                .collect();
            let det = PitchLockNode::detect_pitch(&sig, sr, &mut yin_buf, None)
                .expect("full-range SIMD YIN must detect voiced tone");
            assert_eq!(
                yin_buf.as_ptr(),
                base_ptr,
                "yin_buf reallocated at sr={sr}, f={freq}"
            );
            let cents = (1_200.0 * libm::log2f(det / freq)).abs();
            assert!(
                cents < 6.0,
                "sr={sr}, expected {freq} Hz, got {det:.2} Hz ({cents:.2} cents)"
            );

            // Narrow-search hit (+8% prior period) and narrow-miss anti-phase (`1.5 * T0` / `880 Hz`) fallback.
            let near_tau = NonZeroUsize::new(((sr / freq) * 1.08) as usize);
            let near_det = PitchLockNode::detect_pitch(&sig, sr, &mut yin_buf, near_tau)
                .expect("narrow SIMD YIN search must track nearby F0");
            assert!((1_200.0 * libm::log2f(near_det / freq)).abs() < 6.0);

            let miss_tau_raw = if freq <= 440.0 {
                (sr / 880.0) as usize
            } else {
                ((sr / freq) * 1.5) as usize
            };
            let fallback = PitchLockNode::detect_pitch(
                &sig,
                sr,
                &mut yin_buf,
                NonZeroUsize::new(miss_tau_raw),
            )
            .expect("narrow-miss incremental SIMD YIN fallback must recover true F0");
            assert_eq!(yin_buf.as_ptr(), base_ptr);
            assert!(
                (1_200.0 * libm::log2f(fallback / freq)).abs() < 6.0,
                "narrow fallback mismatch at sr={sr}, expected {freq} Hz, got {fallback:.2} Hz"
            );
        }

        let hi_sig: Vec<f32> = (0..win_len * 2)
            .map(|i| libm::sinf(core::f32::consts::TAU * 1_760.0 * (i as f32) / sr))
            .collect();
        let hi_det = crate::pitch_detection::detect_pitch_yin(
            &hi_sig,
            sr,
            55.0,
            2_200.0,
            crate::pitch_detection::DEFAULT_YIN_THRESHOLD,
        )
        .expect("detect_pitch_yin must detect 1,760 Hz (A6)");
        assert!((1_200.0 * libm::log2f(hi_det / 1_760.0)).abs() < 5.0);
    }

    // 3. Silent, DC, NaN, Inf, non-finite sample rate, and short-slice safety.
    let mut yin_buf = vec![0.0_f32; 2_048];
    assert!(PitchLockNode::detect_pitch(&[], 48_000.0, &mut yin_buf, None).is_none());
    assert!(PitchLockNode::detect_pitch(&[0.5; 3], 48_000.0, &mut yin_buf, None).is_none());
    assert!(PitchLockNode::detect_pitch(&[0.0; 1536], 48_000.0, &mut yin_buf, None).is_none());
    assert!(PitchLockNode::detect_pitch(&[0.42; 1536], 48_000.0, &mut yin_buf, None).is_none());
    assert!(PitchLockNode::detect_pitch(&[f32::NAN; 1536], 48_000.0, &mut yin_buf, None).is_none());
    assert!(
        PitchLockNode::detect_pitch(&[f32::INFINITY; 1536], 48_000.0, &mut yin_buf, None).is_none()
    );
    assert!(
        PitchLockNode::detect_pitch(&synth_sig[..1536], f32::NAN, &mut yin_buf, None).is_none()
    );
    assert!(PitchLockNode::detect_pitch(&synth_sig[..1536], 0.0, &mut yin_buf, None).is_none());
}
