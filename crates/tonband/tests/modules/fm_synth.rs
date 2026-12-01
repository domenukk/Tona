use serde_json;
use tonband::{
    events::{MidiEvent, TimedMidiEvent},
    graph::{DataValue, GraphNode},
    modules::fm::{FmSynthNode, FmSynthState},
};

use crate::harness::TestHarness;

/// Basic FM synth: `NoteOn` should produce audio.
#[test]
fn test_fm_synth_note_on() {
    let mut harness = TestHarness::new();
    let mut fm = FmSynthNode::new(16);

    let mut midi_buf = harness.pool.get_midi_buffer();
    midi_buf.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 0.8,
        },
    });

    let outputs = harness.process(&mut fm, vec![DataValue::Midi(midi_buf)], 1000);
    assert_eq!(outputs.len(), 1);
    let data = TestHarness::get_audio_data(&outputs[0]);
    let max = data.iter().fold(0.0f32, |a, &b| a.max(b.abs()));
    assert!(
        max > 0.0,
        "FM synth should produce audio after NoteOn, got max={max}"
    );
}

/// Changing algorithm should change the harmonic content.
#[test]
fn test_fm_synth_algorithm_changes_harmonics() {
    let mut harness = TestHarness::new();

    let mut process_with_algo = |algo: f32| -> Vec<f32> {
        let mut fm = FmSynthNode::new(16);
        fm.set_parameter("algo", harness.create_control(algo));

        // Set all operator levels high to make difference audible
        for i in 1..=4 {
            fm.set_parameter(&format!("op{i}_level"), harness.create_control(0.8));
        }

        let mut midi_buf = harness.pool.get_midi_buffer();
        midi_buf.as_vec_mut().push(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 60,
                velocity: 0.8,
            },
        });

        let outputs = harness.process(&mut fm, vec![DataValue::Midi(midi_buf)], 4410);
        TestHarness::get_audio_data(&outputs[0])
    };

    let data_algo_0 = process_with_algo(0.0); // 4->3->2->1 chain
    let data_algo_6 = process_with_algo(6.0); // All parallel (4, 3, 2, 1)

    // Compare RMS of both - they should be different because different FM routing
    let rms = |data: &[f32]| -> f32 {
        let sum: f32 = data.iter().map(|x| x * x).sum();
        (sum / data.len() as f32).sqrt()
    };

    let rms_0 = rms(&data_algo_0);
    let rms_6 = rms(&data_algo_6);

    // Both should produce sound
    assert!(rms_0 > 0.001, "Algo 0 should produce sound, RMS={rms_0}");
    assert!(rms_6 > 0.001, "Algo 6 should produce sound, RMS={rms_6}");

    // They should be different (different routing = different sound)
    let ratio = if rms_0 > rms_6 {
        rms_0 / rms_6
    } else {
        rms_6 / rms_0
    };
    assert!(
        ratio > 1.1,
        "Different algorithms should produce different output: algo0 RMS={rms_0}, algo6 RMS={rms_6}, ratio={ratio}"
    );
}

/// Modulation matrix: setting mod matrix values should change the sound.
#[test]
fn test_fm_synth_mod_matrix() {
    const NO_MODULATION: f32 = 0.0;
    const HIGH_MODULATION: f32 = 10.0;

    let mut harness = TestHarness::new();

    let mut process_with_mod = |mod_amount: f32| -> f32 {
        let mut fm = FmSynthNode::new(16);

        // Set algorithm to algo 6 (all parallel) so matrix manually controls routing
        fm.set_parameter("algo", harness.create_control(6.0));

        // Now manually add modulation from op2 to op1
        fm.set_parameter("m0_1", harness.create_control(mod_amount));

        // Op2 needs level > 0 to generate modulation signal
        fm.set_parameter("op2_level", harness.create_control(0.8));
        fm.set_parameter("op2_ratio", harness.create_control(2.0));

        let mut midi_buf = harness.pool.get_midi_buffer();
        midi_buf.as_vec_mut().push(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 60,
                velocity: 0.8,
            },
        });

        let outputs = harness.process(&mut fm, vec![DataValue::Midi(midi_buf)], 4410);
        let data = TestHarness::get_audio_data(&outputs[0]);

        // Measure total energy
        let sum: f32 = data.iter().map(|x| x * x).sum();
        (sum / data.len() as f32).sqrt()
    };

    let rms_no_mod = process_with_mod(NO_MODULATION);
    let rms_with_mod = process_with_mod(HIGH_MODULATION);

    // Both should produce sound
    assert!(rms_no_mod > 0.0, "No mod should produce sound");
    assert!(rms_with_mod > 0.0, "With mod should produce sound");

    // Modulation should change the output
    let ratio = if rms_no_mod > rms_with_mod {
        rms_no_mod / rms_with_mod.max(0.0001)
    } else {
        rms_with_mod / rms_no_mod.max(0.0001)
    };
    assert!(
        ratio > 1.02,
        "Modulation should change sound: no_mod RMS={rms_no_mod}, with_mod RMS={rms_with_mod}"
    );
}

/// Multiple notes should voice-steal correctly.
#[test]
fn test_fm_synth_polyphony() {
    let mut harness = TestHarness::new();
    let mut fm = FmSynthNode::new(16);

    let mut midi_buf = harness.pool.get_midi_buffer();
    for note in 48..64 {
        midi_buf.as_vec_mut().push(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note,
                velocity: 0.8,
            },
        });
    }

    // Should not crash with 16 simultaneous notes
    let outputs = harness.process(&mut fm, vec![DataValue::Midi(midi_buf)], 1000);
    let data = TestHarness::get_audio_data(&outputs[0]);
    let max = data.iter().fold(0.0f32, |a, &b| a.max(b.abs()));
    assert!(max > 0.0, "Polyphonic FM should produce output");
}

/// `NoteOff` should eventually silence the voice.
#[test]
fn test_fm_synth_note_off() {
    let mut harness = TestHarness::new();
    let mut fm = FmSynthNode::new(16);

    // Short release
    for i in 1..=4 {
        fm.set_parameter(&format!("op{i}_release"), harness.create_control(0.05));
    }

    // Note on
    let mut midi_on = harness.pool.get_midi_buffer();
    midi_on.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 0.8,
        },
    });
    harness.process(&mut fm, vec![DataValue::Midi(midi_on)], 1000);

    // Note off
    let mut midi_off = harness.pool.get_midi_buffer();
    midi_off.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOff {
            channel: 0,
            note: 60,
            velocity: 0.0,
        },
    });
    harness.process(&mut fm, vec![DataValue::Midi(midi_off)], 1000);

    // After more time, should decay
    let outputs = harness.process(&mut fm, vec![], 44_100);
    let data = TestHarness::get_audio_data(&outputs[0]);

    // Check tail - should be near silence
    let channels = 2;
    let tail_start = 40_000 * channels;
    if tail_start < data.len() {
        let tail_max = data[tail_start..]
            .iter()
            .fold(0.0f32, |a, &b| a.max(b.abs()));
        assert!(
            tail_max < 0.01,
            "After NoteOff + decay, should be near silent, got {tail_max}"
        );
    }
}

/// LFO phase accumulation should be independent of active voice count.
#[test]
fn test_fm_synth_lfo_rate_independence() {
    let mut harness = TestHarness::new();

    let mut process_and_get_lfo_phase = |active_voices: usize| -> f32 {
        let mut fm = FmSynthNode::new(16);
        fm.lfo_rate = 5.0;

        let mut midi_buf = harness.pool.get_midi_buffer();
        for i in 0..active_voices {
            midi_buf.as_vec_mut().push(TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOn {
                    channel: 0,
                    note: 60 + i as u8,
                    velocity: 0.8,
                },
            });
        }

        harness.process(&mut fm, vec![DataValue::Midi(midi_buf)], 100);
        fm.lfo_phase
    };

    let phase_1_voice = process_and_get_lfo_phase(1);
    let phase_2_voices = process_and_get_lfo_phase(2);

    assert!(
        (phase_1_voice - phase_2_voices).abs() < 0.001,
        "LFO phase should be independent of voice count: 1 voice -> {phase_1_voice}, 2 voices -> {phase_2_voices}"
    );
}

/// Test that `FmSynthState` serializes and deserializes correctly, preserving all parameters.
#[test]
fn test_fm_synth_state_serialization() {
    let state = FmSynthState {
        cutoff: 5000.0,
        resonance: 0.5,
        lfo_rate: 10.0,
        lfo_depth: 0.5,
        fm_depth: 2.0,
        mod_env_amount: 1.0,
        carrier_1: 1.0,
        carrier_2: 1.0,
        carrier_3: 0.0,
        carrier_4: 0.0,
        ..Default::default()
    };

    let serialized = serde_json::to_string(&state).unwrap();
    let deserialized: FmSynthState = serde_json::from_str(&serialized).unwrap();

    assert_eq!(deserialized.cutoff, 5000.0);
    assert_eq!(deserialized.resonance, 0.5);
    assert_eq!(deserialized.lfo_rate, 10.0);
    assert_eq!(deserialized.lfo_depth, 0.5);
    assert_eq!(deserialized.fm_depth, 2.0);
    assert_eq!(deserialized.mod_env_amount, 1.0);
    assert_eq!(deserialized.carrier_1, 1.0);
    assert_eq!(deserialized.carrier_2, 1.0);
    assert_eq!(deserialized.carrier_3, 0.0);
    assert_eq!(deserialized.carrier_4, 0.0);
}

#[test]
fn bench_fm_synth() {
    use std::time::Instant;
    let mut harness = TestHarness::new();
    let mut fm = FmSynthNode::new(16);

    // Trigger max polyphony
    let mut midi_buf = harness.pool.get_midi_buffer();
    for i in 0..12 {
        midi_buf.as_vec_mut().push(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 60 + i as u8,
                velocity: 0.8,
            },
        });
    }
    // Process once to establish voices
    harness.process(&mut fm, vec![DataValue::Midi(midi_buf)], 64);

    let iters = 1000;
    let frames = 64;

    let start = Instant::now();
    for _ in 0..iters {
        harness.process(&mut fm, vec![], frames);
    }
    let duration = start.elapsed();

    let avg_ns = duration.as_secs_f64() * 1e9 / f64::from(iters);
    println!("Benchmarking FmSynthNode with 12 voices...");
    println!("{iters} blocks processed in {duration:?}");
    println!("Average time per 64-frame block: {avg_ns:.2} ns");
    println!(
        "Average time per sample: {:.2} ns",
        avg_ns / f64::from(frames as u32)
    );
}

/// Test that cross-modulation between voices changes the output.
#[test]
fn test_fm_synth_cross_modulation() {
    const NO_CROSS_MOD: f32 = 0.0;
    const HIGH_CROSS_MOD: f32 = 10.0;

    let mut harness = TestHarness::new();

    let mut process_with_cross_mod = |cross_mod_depth: f32| -> f32 {
        let mut fm = FmSynthNode::new(16);

        // Set cross mod depth
        fm.set_parameter("cross_mod_depth", harness.create_control(cross_mod_depth));

        // Set all operator levels high to make difference audible
        for i in 1..=4 {
            fm.set_parameter(&format!("op{i}_level"), harness.create_control(0.8));
        }

        let mut midi_buf = harness.pool.get_midi_buffer();
        // Trigger voice 1
        midi_buf.as_vec_mut().push(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 60,
                velocity: 0.8,
            },
        });
        // Trigger voice 2
        midi_buf.as_vec_mut().push(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 64,
                velocity: 0.8,
            },
        });

        let block_size = 64;
        let mut outputs = harness.process(&mut fm, vec![DataValue::Midi(midi_buf)], block_size);
        for _ in 1..100 {
            let empty_midi = harness.pool.get_midi_buffer();
            outputs = harness.process(&mut fm, vec![DataValue::Midi(empty_midi)], block_size);
        }
        let data = TestHarness::get_audio_data(&outputs[0]);

        // Measure total energy
        let sum: f32 = data.iter().map(|x| x * x).sum();
        (sum / data.len() as f32).sqrt()
    };

    let rms_no_cross_mod = process_with_cross_mod(NO_CROSS_MOD);
    let rms_with_cross_mod = process_with_cross_mod(HIGH_CROSS_MOD);

    // Both should produce sound
    assert!(rms_no_cross_mod > 0.0, "No cross mod should produce sound");
    assert!(
        rms_with_cross_mod > 0.0,
        "With cross mod should produce sound"
    );

    // Cross modulation should change the output
    let ratio = if rms_no_cross_mod > rms_with_cross_mod {
        rms_no_cross_mod / rms_with_cross_mod.max(0.0001)
    } else {
        rms_with_cross_mod / rms_no_cross_mod.max(0.0001)
    };
    assert!(
        ratio > 1.01,
        "Cross modulation should change sound: no_cross_mod RMS={rms_no_cross_mod}, with_cross_mod RMS={rms_with_cross_mod}, ratio={ratio}"
    );
}
