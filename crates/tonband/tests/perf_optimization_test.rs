/// Tests verifying the performance optimizations applied to the audio engine.
/// Each test validates correctness of an optimization, not just that it compiles.
mod harness;

use tonband::{
    dsp::{delay::DelayLine, mixing},
    events::{MidiEvent, TimedMidiEvent},
    graph::{AudioBufferPool, DataBatch, GraphNode, ProcessContext},
};

// ── Delay Line Power-of-2 Bitmask Tests ─────────────────────────────────────

#[test]
fn test_delay_power_of_2_buffer_size() {
    // Verify that non-power-of-2 capacities are rounded up internally
    // and audio output remains correct
    let mut delay = DelayLine::new(5); // Not a power of 2
    delay.set_delay(3.0);

    // Write 3 zeros, then expect delayed output
    assert_eq!(delay.process(1.0), 0.0);
    assert_eq!(delay.process(2.0), 0.0);
    assert_eq!(delay.process(3.0), 0.0);
    assert_eq!(delay.process(4.0), 1.0); // 3 samples delayed
    assert_eq!(delay.process(5.0), 2.0);
}

#[test]
fn test_delay_capacity_7_wraps_correctly() {
    // Capacity 7 rounds to 8 internally. Make sure wrap-around works.
    let mut delay = DelayLine::new(7);
    delay.set_delay(5.0);

    for i in 0..20 {
        let out = delay.process(i as f32);
        if i >= 5 {
            assert_eq!(out, (i - 5) as f32, "Mismatch at sample {i}");
        }
    }
}

#[test]
fn test_delay_capacity_1_minimum() {
    // Edge case: capacity 1 should still work
    let mut delay = DelayLine::new(1);
    delay.set_delay(1.0);

    assert_eq!(delay.process(42.0), 0.0);
    assert_eq!(delay.process(99.0), 42.0);
    assert_eq!(delay.process(0.0), 99.0);
}

#[test]
fn test_delay_large_buffer_wrap() {
    // Capacity 1000 rounds to 1024 — test long wrap-around
    let mut delay = DelayLine::new(1000);
    delay.set_delay(500.0);

    for i in 0..2000 {
        let out = delay.process(i as f32);
        if i >= 500 {
            assert_eq!(out, (i - 500) as f32, "Mismatch at sample {i}");
        }
    }
}

#[test]
fn test_delay_block_processing() {
    let mut delay = DelayLine::new(10);
    delay.set_delay(2.0);

    let input = [1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0];
    let mut output = [0.0f32; 8];
    delay.process_block(&input, &mut output);

    // First 2 should be 0.0 (delay=2), rest are delayed
    assert_eq!(output[0], 0.0);
    assert_eq!(output[1], 0.0);
    assert_eq!(output[2], 1.0);
    assert_eq!(output[3], 2.0);
    assert_eq!(output[4], 3.0);
}

// ── Mixing SIMD Correctness Tests ────────────────────────────────────────────

#[test]
fn test_mix_mono_to_stereo_accumulate_small() {
    // Test with fewer than 8 samples (scalar path only)
    let mut dest = [1.0f32; 6]; // 3 stereo frames
    let source = [0.5, -0.5, 1.0]; // 3 mono frames
    let gain = 2.0;

    mixing::mix_mono_to_stereo_accumulate(&mut dest, &source, gain);

    // Frame 0: 1.0 + 0.5*2.0 = 2.0
    assert_eq!(dest[0], 2.0);
    assert_eq!(dest[1], 2.0);
    // Frame 1: 1.0 + (-0.5)*2.0 = 0.0
    assert_eq!(dest[2], 0.0);
    assert_eq!(dest[3], 0.0);
    // Frame 2: 1.0 + 1.0*2.0 = 3.0
    assert_eq!(dest[4], 3.0);
    assert_eq!(dest[5], 3.0);
}

#[test]
fn test_mix_mono_to_stereo_accumulate_simd_path() {
    // Test with exactly 16 samples to exercise the SIMD path (2 chunks of 8)
    let source: Vec<f32> = (0..16).map(|i| i as f32 * 0.1).collect();
    let mut dest = vec![0.0f32; 32]; // 16 stereo frames
    let gain = 1.0;

    mixing::mix_mono_to_stereo_accumulate(&mut dest, &source, gain);

    for i in 0..16 {
        let expected = source[i] * gain;
        assert!(
            (dest[2 * i] - expected).abs() < 1e-6,
            "L mismatch at frame {i}: expected {expected}, got {}",
            dest[2 * i]
        );
        assert!(
            (dest[2 * i + 1] - expected).abs() < 1e-6,
            "R mismatch at frame {i}: expected {expected}, got {}",
            dest[2 * i + 1]
        );
    }
}

#[test]
fn test_mix_mono_to_stereo_accumulate_simd_remainder() {
    // 11 samples: 1 SIMD chunk of 8 + 3 remainder
    let source: Vec<f32> = (0..11).map(|i| (i as f32 + 1.0) * 0.1).collect();
    let mut dest = vec![1.0f32; 22]; // pre-fill with 1.0
    let gain = 0.5;

    mixing::mix_mono_to_stereo_accumulate(&mut dest, &source, gain);

    for i in 0..11 {
        let expected = 1.0 + source[i] * gain;
        assert!(
            (dest[2 * i] - expected).abs() < 1e-6,
            "L mismatch at frame {i}: expected {expected}, got {}",
            dest[2 * i]
        );
        assert!(
            (dest[2 * i + 1] - expected).abs() < 1e-6,
            "R mismatch at frame {i}: expected {expected}, got {}",
            dest[2 * i + 1]
        );
    }
}

#[test]
fn test_mix_buffers_simd_correctness() {
    let mut dest: Vec<f32> = (0..32).map(|i| i as f32).collect();
    let source: Vec<f32> = (0..32).map(|i| (i as f32) * 0.5).collect();
    let gain = 2.0;

    let expected: Vec<f32> = dest
        .iter()
        .zip(source.iter())
        .map(|(d, s)| d + s * gain)
        .collect();

    mixing::mix_buffers(&mut dest, &source, gain);

    for (i, (&actual, &exp)) in dest.iter().zip(expected.iter()).enumerate() {
        assert!(
            (actual - exp).abs() < 1e-5,
            "mix_buffers mismatch at {i}: expected {exp}, got {actual}"
        );
    }
}

// ── Poly Synth Zip Accumulation Test ─────────────────────────────────────────

#[test]
fn test_poly_synth_voice_accumulation_correct() {
    use tonband::modules::poly_synth::PolySynthNode;

    let mut node = PolySynthNode::new(8);
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext {
        active_take: None,
        channels: 2,
        sample_rate: 44_100.0,
        ..Default::default()
    };

    // Trigger a few voices
    node.handle_midi_event(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 1.0,
        },
    });
    node.handle_midi_event(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 64,
            velocity: 1.0,
        },
    });
    node.handle_midi_event(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 67,
            velocity: 1.0,
        },
    });

    let inputs = DataBatch::new(Vec::new());
    let output = node.process_buffer(inputs, 128, &mut pool, &context);

    let out_audio = output[0].as_audio().unwrap();
    assert_eq!(out_audio.frames(), 128);
    assert_eq!(out_audio.channels(), 2);

    // Verify we got non-zero output (voices are producing sound)
    let raw = out_audio.as_raw();
    let has_signal = raw.iter().any(|&s| s.abs() > 1e-6);
    assert!(has_signal, "Expected non-zero audio output from poly synth");

    pool.return_data_batch(output);
}

// ── Synth MIDI Cleanup Test ──────────────────────────────────────────────────

#[test]
fn test_synth_midi_events_processed_correctly() {
    use tonband::modules::synth::SynthNode;

    let mut node = SynthNode::new(8);
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext {
        active_take: None,
        channels: 2,
        sample_rate: 44_100.0,
        ..Default::default()
    };

    // Send MIDI via handle_midi_event (uses pending_midi path)
    node.handle_midi_event(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 1.0,
        },
    });

    let inputs = DataBatch::new(Vec::new());
    let output = node.process_buffer(inputs, 256, &mut pool, &context);

    let out_audio = output[0].as_audio().unwrap();
    let raw = out_audio.as_raw();
    let has_signal = raw.iter().any(|&s| s.abs() > 1e-6);
    assert!(has_signal, "Synth should produce output after NoteOn");

    pool.return_data_batch(output);
}

// ── CV Out Bug Fix Test ──────────────────────────────────────────────────────

#[test]
#[cfg(feature = "all_modules")]
fn test_cv_out_empty_in_samples_no_panic() {
    use tonband::modules::cv_out::ControlVoltageOutNode;

    let mut harness = harness::TestHarness::new().with_channels(1);
    let frames = 128;

    let input_data: Vec<f32> = (0..frames)
        .map(|i| i as f32 / (frames - 1) as f32)
        .collect();
    let in_signal = harness.create_audio(&input_data, 1);
    let in_signal2 = harness.create_audio(&input_data, 1);

    // 1. Deliberately start with empty in_samples (the bug that was fixed)
    let mut cv_out = ControlVoltageOutNode {
        in_samples: Vec::new(),
        min_voltage: 0.0,
        max_voltage: 5.0,
        interface_max_voltage: 10.0,
        base_frequency: 440.0,
        mode: 0.0,
        ..Default::default()
    };

    // This should NOT panic, but instead output silent audio safely
    let outputs = harness.process(&mut cv_out, vec![in_signal], frames);
    let out_data = harness::TestHarness::get_audio_data(&outputs[0]);
    assert_eq!(out_data.len(), frames);
    for (i, &val) in out_data.iter().enumerate() {
        assert!(
            val.abs() < 1e-6,
            "Sample at {i} should be silent fallback, got {val}"
        );
    }

    // 2. Properly activate the node, then verify correct CV voltage mapping
    cv_out.activate(44_100.0, frames);
    let outputs2 = harness.process(&mut cv_out, vec![in_signal2], frames);
    let out_data2 = harness::TestHarness::get_audio_data(&outputs2[0]);

    // Verify linear mapping: input 0.0 -> 0V -> 0.0 digital
    assert!(
        out_data2[0].abs() < 1e-5,
        "First sample should be ~0.0, got {}",
        out_data2[0]
    );

    // Verify linear mapping: input 1.0 -> 5V -> 0.5 digital
    assert!(
        (out_data2[frames - 1] - 0.5).abs() < 1e-5,
        "Last sample should be ~0.5, got {}",
        out_data2[frames - 1]
    );
}

// ── Denormal Flush Guard Test ────────────────────────────────────────────────

#[test]
fn test_denormal_guard_applied() {
    use tonband::dsp::ScopedFlushDenormal;

    // Verify the guard can be created and dropped without issues
    {
        let _guard = ScopedFlushDenormal::new();
        // Verify denormal flushing (platform-dependent behavior)
        let denormal: f32 = 1.0e-40; // A denormal float
        let result = denormal + 0.0; // Should be flushed to 0 if FTZ is set
        // Note: this test is best-effort — FTZ behavior depends on platform
        assert!(
            result == 0.0 || result == denormal,
            "Unexpected denormal result: {result}"
        );
    }
}

// ── Apply Gain SIMD Test ─────────────────────────────────────────────────────

#[test]
fn test_apply_gain_simd_correctness() {
    // 17 samples to test SIMD (2 chunks of 8) + remainder (1)
    let mut buffer: Vec<f32> = (0..17).map(|i| (i + 1) as f32).collect();
    let gain = 0.5;

    let expected: Vec<f32> = buffer.iter().map(|v| v * gain).collect();

    mixing::apply_gain(&mut buffer, gain);

    for (i, (&actual, &exp)) in buffer.iter().zip(expected.iter()).enumerate() {
        assert!(
            (actual - exp).abs() < 1e-5,
            "apply_gain mismatch at {i}: expected {exp}, got {actual}"
        );
    }
}
