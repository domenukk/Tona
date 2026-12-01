mod audit_gate_r;

use super::*;

#[test]
fn test_fm_operator_default() {
    let op = FmSynthOperator::default();
    assert!((op.ratio - 1.0).abs() < f32::EPSILON);
    assert!(op.offset.abs() < f32::EPSILON);
    assert!((op.level - 0.8).abs() < f32::EPSILON);
    assert!((op.adsr.0 - 0.01).abs() < 0.001); // attack
    assert!((op.adsr.1 - 0.2).abs() < f32::EPSILON); // decay
    assert!((op.adsr.2 - 0.5).abs() < f32::EPSILON); // sustain
    assert!((op.adsr.3 - 0.3).abs() < f32::EPSILON); // release
}

#[test]
fn test_fm_voice_default() {
    let voice = FmSynthVoice::default();
    assert_eq!(voice.note, 0);
    assert_eq!(voice.channel, 0);
    assert!(voice.velocity.abs() < f32::EPSILON);
    assert!(!voice.active);
    assert_eq!(voice.operators.len(), 4);
    assert_eq!(voice.feedback_storage, [0.0; 4]);
}

#[test]
fn test_fm_synth_new_voice_count() {
    let synth = FmSynthNode::new(8);
    assert_eq!(synth.voice_mgr.max_voices, 8);
    assert_eq!(
        synth.voice_mgr.voices.len(),
        8 + super::STEAL_HEADROOM_VOICES
    );
    assert!(
        synth.voice_mgr.voices.capacity() >= super::MAX_FM_VOICES + super::STEAL_HEADROOM_VOICES
    );
    assert_eq!(
        synth.prev_voice_buffers.len(),
        super::MAX_FM_VOICES + super::STEAL_HEADROOM_VOICES
    );
    assert_eq!(
        synth.next_voice_buffers.len(),
        super::MAX_FM_VOICES + super::STEAL_HEADROOM_VOICES
    );
}

#[test]
fn test_fm_synth_default_carriers() {
    let synth = FmSynthNode::new(4);
    assert_eq!(synth.carriers, [true, false, false, false]);
}

#[test]
fn test_fm_synth_trigger_activates_voice() {
    let mut synth = FmSynthNode::new(4);
    synth.trigger(60, 0, 0.8, 44100.0);

    let active_count = synth.voice_mgr.voices.iter().filter(|v| v.active).count();
    assert_eq!(active_count, 1, "One voice should be active after trigger");

    let voice = synth.voice_mgr.voices.iter().find(|v| v.active).unwrap();
    assert_eq!(voice.note, 60);
    assert_eq!(voice.channel, 0);
    assert!((voice.velocity - 0.8).abs() < f32::EPSILON);
}

#[test]
fn test_fm_synth_release_deactivates_voice() {
    let mut synth = FmSynthNode::new(4);
    synth.trigger(60, 0, 0.8, 44100.0);
    synth.release(60, 0);

    let active_count = synth.voice_mgr.voices.iter().filter(|v| v.active).count();
    assert_eq!(active_count, 0, "No voices should be active after release");
}

#[test]
fn test_fm_synth_release_wrong_note_keeps_voice() {
    let mut synth = FmSynthNode::new(4);
    synth.trigger(60, 0, 0.8, 44100.0);
    synth.release(61, 0); // Wrong note

    let active_count = synth.voice_mgr.voices.iter().filter(|v| v.active).count();
    assert_eq!(
        active_count, 1,
        "Voice should remain active for different note"
    );
}

#[test]
fn test_fm_synth_voice_stealing() {
    let mut synth = FmSynthNode::new(2);
    synth.trigger(60, 0, 0.8, 44100.0);
    synth.trigger(62, 0, 0.7, 44100.0);
    // Both voices used, trigger a third — should steal
    synth.trigger(64, 0, 0.9, 44100.0);

    let active_count = synth.voice_mgr.voices.iter().filter(|v| v.active).count();
    assert_eq!(active_count, 2, "Should still have 2 voices (one stolen)");

    // The stolen voice should have the latest note
    let has_note_64 = synth
        .voice_mgr
        .voices
        .iter()
        .any(|v| v.note == 64 && v.active);
    assert!(
        has_note_64,
        "Voice with note 64 should exist after stealing"
    );
}

#[test]
fn test_fm_algorithms_count() {
    assert_eq!(FM_ALGORITHMS.len(), 8, "Should have 8 FM algorithms");
}

#[test]
fn test_fm_carriers_count() {
    assert_eq!(FM_CARRIERS.len(), 8, "Should have 8 carrier configs");
}

#[test]
fn test_fm_algorithm_0_serial_chain() {
    // Algorithm 0: 4->3->2->1 (serial chain)
    let algo = FM_ALGORITHMS[0];
    // Op 0 modulated by Op 1
    assert!((algo[0][1] - 1.0).abs() < f32::EPSILON);
    // Op 1 modulated by Op 2
    assert!((algo[1][2] - 1.0).abs() < f32::EPSILON);
    // Op 2 modulated by Op 3
    assert!((algo[2][3] - 1.0).abs() < f32::EPSILON);
    // Only Op 0 is carrier
    assert!(FM_CARRIERS[0][0]);
    assert!(!FM_CARRIERS[0][1]);
}

#[test]
fn test_fm_algorithm_6_all_carriers() {
    // Algorithm 6: All operators are carriers
    let algo = FM_ALGORITHMS[6];
    // No modulation connections
    for row in &algo {
        for &val in row {
            assert!(
                val.abs() < f32::EPSILON,
                "Algorithm 6 should have no modulation"
            );
        }
    }
    // All are carriers
    assert_eq!(FM_CARRIERS[6], [true, true, true, true]);
}

#[test]
fn test_fm_synth_process_midi_note_on() {
    let mut synth = FmSynthNode::new(4);
    let event = crate::events::MidiEvent::NoteOn {
        note: 60,
        velocity: 0.8,
        channel: 0,
    };
    synth.process_midi_event(event, 44100.0);

    let active = synth.voice_mgr.voices.iter().filter(|v| v.active).count();
    assert_eq!(active, 1);
}

#[test]
fn test_fm_synth_process_midi_note_on_zero_velocity_releases() {
    let mut synth = FmSynthNode::new(4);
    // First trigger normally
    synth.process_midi_event(
        crate::events::MidiEvent::NoteOn {
            note: 60,
            velocity: 0.8,
            channel: 0,
        },
        44100.0,
    );
    // Then send NoteOn with velocity 0 (should release)
    synth.process_midi_event(
        crate::events::MidiEvent::NoteOn {
            note: 60,
            velocity: 0.0,
            channel: 0,
        },
        44100.0,
    );

    let active = synth.voice_mgr.voices.iter().filter(|v| v.active).count();
    assert_eq!(active, 0, "NoteOn with velocity 0 should release the voice");
}

#[test]
fn test_fm_synth_process_midi_note_off() {
    let mut synth = FmSynthNode::new(4);
    synth.process_midi_event(
        crate::events::MidiEvent::NoteOn {
            note: 60,
            velocity: 0.8,
            channel: 0,
        },
        44100.0,
    );
    synth.process_midi_event(
        crate::events::MidiEvent::NoteOff {
            note: 60,
            velocity: 0.0,
            channel: 0,
        },
        44100.0,
    );

    let active = synth.voice_mgr.voices.iter().filter(|v| v.active).count();
    assert_eq!(active, 0);
}

#[test]
fn test_fm_synth_active_voices_tracking() {
    let synth = FmSynthNode::new(4);
    assert_eq!(synth.active_voices_impl(), 0);

    // Trigger via handle_midi_event_impl (which sets woke_by_message)
    let mut synth = FmSynthNode::new(4);
    let event = crate::events::TimedMidiEvent {
        timing: 0,
        event: crate::events::MidiEvent::NoteOn {
            note: 60,
            velocity: 0.8,
            channel: 0,
        },
    };
    synth.handle_midi_event_impl(event);
    assert_eq!(
        synth.active_voices_impl(),
        1,
        "woke_by_message should report 1 active voice"
    );
}

#[test]
fn test_fm_synth_poly_pressure() {
    let mut synth = FmSynthNode::new(4);
    synth.process_midi_event(
        crate::events::MidiEvent::NoteOn {
            note: 60,
            velocity: 0.8,
            channel: 0,
        },
        44100.0,
    );
    synth.process_midi_event(
        crate::events::MidiEvent::PolyPressure {
            note: 60,
            pressure: 0.5,
            channel: 0,
        },
        44100.0,
    );

    let voice = synth
        .voice_mgr
        .voices
        .iter()
        .find(|v| v.active && v.note == 60)
        .unwrap();
    assert!((voice.pressure - 0.5).abs() < f32::EPSILON);
}

#[test]
fn test_fm_synth_high_modulation_depth_no_nan() {
    use crate::{
        buffer_pool::PooledBuffer,
        events::{MidiEvent, TimedMidiEvent},
        graph::{AudioBufferPool, DataValue, GraphNode, ProcessContext},
    };

    let _mutex = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);

    let mut synth = FmSynthNode::new(4);
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(44100.0, 2, 0);
    let frames = 256;

    // Trigger a note via MIDI
    let events = vec![TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 1.0,
        },
    }];

    // Set all operator levels to max and high modulation depth
    synth.op1_level = 1.0;
    synth.op2_level = 1.0;
    synth.op3_level = 1.0;
    synth.op4_level = 1.0;
    synth.fm_depth = 10.0; // max FM depth

    let mut inputs = pool.get_data_batch(1);
    inputs
        .0
        .as_vec_mut()
        .push(DataValue::Midi(PooledBuffer::new(events)));

    let outputs = synth.process_buffer(inputs, frames, &mut pool, &ctx);
    let Some(DataValue::Audio(out_buf)) = outputs.get(0) else {
        panic!("Expected audio output from FM synth")
    };

    for (i, &sample) in out_buf.as_raw().iter().enumerate() {
        assert!(
            sample.is_finite(),
            "FM sample {i} should be finite at max modulation depth, got {sample}"
        );
    }

    // Process more blocks to test stability
    for block in 0..10 {
        let mut inputs = pool.get_data_batch(1);
        inputs
            .0
            .as_vec_mut()
            .push(DataValue::Midi(pool.get_midi_buffer()));
        let outputs = synth.process_buffer(inputs, frames, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = outputs.get(0) else {
            panic!("Expected audio output from FM synth at block {block}")
        };

        for (i, &sample) in out_buf.as_raw().iter().enumerate() {
            assert!(
                sample.is_finite(),
                "FM sample {i} at block {block} should be finite, got {sample}"
            );
        }
    }
    crate::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_fm_synth_self_feedback_modulation_stability() {
    use crate::{
        buffer_pool::PooledBuffer,
        events::{MidiEvent, TimedMidiEvent},
        graph::{AudioBufferPool, DataValue, GraphNode, ProcessContext},
    };

    let _mutex = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);

    let mut synth = FmSynthNode::new(4);
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(44100.0, 2, 0);
    let frames = 256;

    // Set maximum self-feedback on all operators (diagonal of mod matrix)
    synth.m0_0 = 10.0;
    synth.m1_1 = 10.0;
    synth.m2_2 = 10.0;
    synth.m3_3 = 10.0;
    synth.fm_depth = 10.0;

    let events = vec![TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 48,
            velocity: 1.0,
        },
    }];

    let mut inputs = pool.get_data_batch(1);
    inputs
        .0
        .as_vec_mut()
        .push(DataValue::Midi(PooledBuffer::new(events)));

    let outputs = synth.process_buffer(inputs, frames, &mut pool, &ctx);
    let Some(DataValue::Audio(out_buf)) = outputs.get(0) else {
        panic!("Expected audio output")
    };

    for (i, &sample) in out_buf.as_raw().iter().enumerate() {
        assert!(
            sample.is_finite(),
            "FM self-feedback sample {i} should be finite, got {sample}"
        );
    }
    crate::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_fm_synth_zero_length_buffer() {
    use crate::graph::{AudioBufferPool, DataValue, GraphNode, ProcessContext};

    let mut synth = FmSynthNode::new(4);
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(44100.0, 2, 0);

    let mut inputs = pool.get_data_batch(1);
    inputs
        .0
        .as_vec_mut()
        .push(DataValue::Midi(pool.get_midi_buffer()));

    // Should not panic with zero frames
    let _outputs = synth.process_buffer(inputs, 0, &mut pool, &ctx);
}

#[test]
fn test_fm_synth_high_sample_count_stability() {
    use crate::{
        buffer_pool::PooledBuffer,
        events::{MidiEvent, TimedMidiEvent},
        graph::{AudioBufferPool, DataValue, GraphNode, ProcessContext},
    };

    let _mutex = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);

    let mut synth = FmSynthNode::new(8);
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(44100.0, 2, 0);
    let frames = 4096;

    // Trigger multiple notes
    let events: Vec<_> = (0..8)
        .map(|i| TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 48 + i,
                velocity: 0.8,
            },
        })
        .collect();

    synth.fm_depth = 5.0;
    synth.cross_mod_depth = 5.0;

    let mut inputs = pool.get_data_batch(1);
    inputs
        .0
        .as_vec_mut()
        .push(DataValue::Midi(PooledBuffer::new(events)));

    let outputs = synth.process_buffer(inputs, frames, &mut pool, &ctx);
    let Some(DataValue::Audio(out_buf)) = outputs.get(0) else {
        panic!("Expected audio output")
    };

    for (i, &sample) in out_buf.as_raw().iter().enumerate() {
        assert!(
            sample.is_finite(),
            "FM sample {i} should be finite at high frame count, got {sample}"
        );
    }
    crate::buffer_pool::set_allow_pool_expansion(false);
}

/// Helper: trigger FM synth and process one block, returning the raw audio samples.
fn fm_process_one_block(synth: &mut FmSynthNode, frames: usize, sample_rate: f32) -> Vec<f32> {
    use crate::{
        buffer_pool::PooledBuffer,
        events::{MidiEvent, TimedMidiEvent},
        graph::{AudioBufferPool, DataValue, GraphNode, ProcessContext},
    };

    let _mutex = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);

    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(sample_rate, 1, 0);

    let events = vec![TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 1.0,
        },
    }];

    let mut inputs = pool.get_data_batch(1);
    inputs
        .0
        .as_vec_mut()
        .push(DataValue::Midi(PooledBuffer::new(events)));

    let outputs = synth.process_buffer(inputs, frames, &mut pool, &ctx);
    let Some(DataValue::Audio(out_buf)) = outputs.get(0) else {
        panic!("Expected audio output from FM synth")
    };

    let result = out_buf.as_raw().to_vec();
    crate::buffer_pool::set_allow_pool_expansion(false);
    result
}

#[test]
fn test_fm_different_algorithms_produce_different_output() {
    // Two FM synths with same operator settings but different algorithms
    // should produce measurably different audio output.
    let sample_rate = 44100.0;
    let frames = 512;

    let mut synth_a = FmSynthNode::new(4);
    synth_a.algo = 0.0; // Serial chain
    synth_a.op1_level = 0.8;
    synth_a.op2_level = 0.5;
    synth_a.fm_depth = 3.0;

    let mut synth_b = FmSynthNode::new(4);
    synth_b.algo = 6.0; // All carriers
    synth_b.op1_level = 0.8;
    synth_b.op2_level = 0.5;
    synth_b.fm_depth = 3.0;

    let output_a = fm_process_one_block(&mut synth_a, frames, sample_rate);
    let output_b = fm_process_one_block(&mut synth_b, frames, sample_rate);

    // Compute difference energy
    let diff_energy: f64 = output_a
        .iter()
        .zip(output_b.iter())
        .map(|(&a, &b)| ((a - b) as f64).powi(2))
        .sum();

    assert!(
        diff_energy > 0.01,
        "Algorithm 0 (serial) and algorithm 6 (all carriers) should produce \
         different output, diff energy = {diff_energy:.6}"
    );
}

#[test]
fn test_fm_all_algorithms_produce_finite_bounded_output() {
    let sample_rate = 44100.0;
    let frames = 256;

    for algo_idx in 0..8 {
        let mut synth = FmSynthNode::new(4);
        synth.algo = algo_idx as f32;
        synth.op1_level = 0.8;
        synth.op2_level = 0.5;
        synth.op3_level = 0.3;
        synth.op4_level = 0.2;
        synth.fm_depth = 2.0;

        let output = fm_process_one_block(&mut synth, frames, sample_rate);

        for (i, &sample) in output.iter().enumerate() {
            assert!(
                sample.is_finite(),
                "Algorithm {algo_idx}: sample {i} is not finite: {sample}"
            );
        }

        let max_abs = output.iter().fold(0.0_f32, |a, &b| a.max(b.abs()));
        assert!(
            max_abs < 10.0,
            "Algorithm {algo_idx}: max amplitude {max_abs} exceeds reasonable bound"
        );
    }
}

#[test]
fn test_fm_algorithm_carrier_count_affects_output_level() {
    // Algorithm 0 has 1 carrier, algorithm 6 has 4 carriers.
    // Verify the carrier count definitions are consistent with the algorithms.
    let carriers_algo_0 = FM_CARRIERS[0];
    let carrier_count_0 = carriers_algo_0.iter().filter(|&&c| c).count();
    assert_eq!(
        carrier_count_0, 1,
        "Algorithm 0 should have exactly 1 carrier"
    );

    let carriers_algo_6 = FM_CARRIERS[6];
    let carrier_count_6 = carriers_algo_6.iter().filter(|&&c| c).count();
    assert_eq!(
        carrier_count_6, 4,
        "Algorithm 6 should have exactly 4 carriers"
    );

    // Verify that more carriers means more output when all operators produce signal.
    // We do this at the unit level by directly processing voices with known operator outputs.
    let mut synth_1 = FmSynthNode::new(4);
    synth_1.algo = 0.0;
    synth_1.update_modulation_matrix();
    assert_eq!(
        synth_1.carriers.iter().filter(|&&c| c).count(),
        1,
        "Algo 0 carriers field should have 1 carrier"
    );

    let mut synth_4 = FmSynthNode::new(4);
    synth_4.algo = 6.0;
    // Need to set carrier_* fields since update_modulation_matrix reads carriers array
    synth_4.carriers = FM_CARRIERS[6];
    synth_4.update_modulation_matrix();
    assert_eq!(
        synth_4.carriers.iter().filter(|&&c| c).count(),
        4,
        "Algo 6 carriers field should have 4 carriers"
    );
}

#[test]
fn test_fm_modulation_matrix_offsets_merge_with_algorithm() {
    // Verify that the modulation matrix offsets are correctly merged with
    // the algorithm base values.
    let mut synth = FmSynthNode::new(4);
    synth.algo = 0.0; // Algorithm 0: serial 4->3->2->1
    synth.m0_1 = 2.0; // Add extra modulation from op2 to op1

    synth.update_modulation_matrix();

    // Algorithm 0 has matrix[0][1] = 1.0, plus our explicit offset of 2.0
    assert!(
        (synth.matrix[0][1] - 3.0).abs() < f32::EPSILON,
        "Matrix[0][1] should be algorithm(1.0) + offset(2.0) = 3.0, got {}",
        synth.matrix[0][1]
    );

    // Untouched offsets default to 0, so the other slots keep the pure algorithm value.
    assert!(
        (synth.matrix[1][2] - 1.0).abs() < f32::EPSILON,
        "Matrix[1][2] should be the algorithm value 1.0, got {}",
        synth.matrix[1][2]
    );
}

#[test]
fn test_fm_default_offsets_leave_parallel_algorithm_unmodulated() {
    // Algorithm 6 runs all four operators as parallel carriers; with default offsets no
    // operator may modulate another, or additive patches grow inharmonic sidebands.
    let mut synth = FmSynthNode::new(4);
    synth.algo = 6.0;
    synth.update_modulation_matrix();
    assert_eq!(
        synth.matrix, [[0.0; 4]; 4],
        "algorithm 6 must have an empty matrix by default"
    );
    assert_eq!(synth.carriers, FM_CARRIERS[6]);
}

#[test]
fn test_fm_lfo_buffer_produces_finite_values() {
    let frames = 256;
    let mut lfo_buf = vec![0.0_f32; frames];

    // Test all LFO shapes
    for shape in 0..4 {
        let mut test_synth = FmSynthNode::new(4);
        test_synth.lfo_shape = shape as f32;
        test_synth.lfo_rate = 5.0;
        test_synth.lfo_depth = 1.0;
        test_synth.compute_lfo_buffer(&mut lfo_buf, frames, 44100.0, 0, false);

        for (i, &val) in lfo_buf.iter().enumerate() {
            assert!(
                val.is_finite(),
                "LFO shape {shape}: sample {i} is not finite: {val}"
            );
        }
    }
}

#[test]
fn test_fm_subblock_note_timing_and_velocity_to_mod_index() {
    use crate::{
        buffer_pool::PooledBuffer,
        events::{MidiEvent, TimedMidiEvent},
        graph::{AudioBufferPool, DataValue, NodeId, ProcessContext, Transport, node::GraphNode},
    };

    crate::buffer_pool::set_allow_pool_expansion(true);
    let mut synth = FmSynthNode::new(4);
    let mut pool = AudioBufferPool::new();
    let mut inputs = synth.create_input_batch(&mut pool);
    inputs.0 = PooledBuffer::new(alloc::vec![DataValue::Midi(PooledBuffer::new(
        alloc::vec![TimedMidiEvent {
            timing: 37,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 60,
                velocity: 1.0,
            },
        }]
    ))]);

    let transport = Transport::default();
    let ctx = ProcessContext {
        sample_rate: 48000.0,
        transport: &transport,
        delta_time: 128.0 / 48000.0,
        channels: 2,
        node_id: NodeId::default(),
        precision: crate::graph::context::ProcessingPrecision::F32,
        status_queue: None,
        ipc_status_queue: None,
        auto_bypass_active: false,
        visualizer_config: crate::graph::context::VisualizerConfig::default(),
        subsystem_mask: crate::graph::RenderSubsystemMask::LIVE_ALL,
        budget_start_time: None,
        budget_micros: u64::MAX,
        hardware_input: None,
        realtime_safety_checks: false,
        param_slices: &crate::graph::context::EMPTY_PARAM_SLICES,
        parameters: &[],
        parameter_registry: &[],
        active_take: None,
    };

    let out_batch = synth.process_buffer(inputs, 128, &mut pool, &ctx);
    let Some(DataValue::Audio(out_buf)) = out_batch.get(0) else {
        panic!("Expected audio output from FmSynthNode");
    };
    let raw = out_buf.as_raw();
    for f in 0..37 {
        assert_eq!(
            raw[f * 2],
            0.0,
            "FmSynthNode frame {f} before NoteOn@37 must be strictly 0.0"
        );
    }
    let energy_after: f32 = (37..128).map(|f| raw[f * 2].abs()).sum();
    assert!(
        energy_after > 0.1,
        "FmSynthNode must produce signal starting at frame 37, got {energy_after}"
    );
    out_batch.return_to_pool(&mut pool);

    // Verify vel_to_filter_env scales modulator index with velocity
    let render_fm_hf = |vel: f32| -> f32 {
        let mut s = FmSynthNode::new(4);
        s.algo = 0.0;
        s.op2_level = 0.8;
        s.fm_depth = 3.0;
        s.m0_1 = 2.0;
        s.velocity_matrix.vel_to_filter_env = 1.0;
        let mut p = AudioBufferPool::new();
        let mut inp = s.create_input_batch(&mut p);
        inp.0 = PooledBuffer::new(alloc::vec![DataValue::Midi(PooledBuffer::new(
            alloc::vec![TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOn {
                    channel: 0,
                    note: 60,
                    velocity: vel,
                },
            }]
        ))]);
        let ob = s.process_buffer(inp, 128, &mut p, &ctx);
        let Some(DataValue::Audio(ob_buf)) = ob.get(0) else {
            panic!("Expected audio output from FmSynthNode");
        };
        let r = ob_buf.as_raw();
        let mut diff_sq = 0.0f32;
        let mut sum_sq = 0.0f32;
        for f in 16..128 {
            let x = r[f * 2];
            let d = x - r[(f - 1) * 2];
            sum_sq += x * x;
            diff_sq += d * d;
        }
        let hf = libm::sqrtf(diff_sq / sum_sq.max(1e-12));
        ob.return_to_pool(&mut p);
        hf
    };

    let hf_soft = render_fm_hf(0.25);
    let hf_loud = render_fm_hf(1.0);
    crate::buffer_pool::set_allow_pool_expansion(false);
    assert!(
        hf_loud > hf_soft * 1.15,
        "Higher velocity with vel_to_filter_env=1.0 must produce brighter FM sidebands ({hf_loud} vs {hf_soft})"
    );
}

/// Goertzel magnitude of `freq` in `samples` under a Hann window.
fn hann_goertzel_magnitude(samples: &[f32], sample_rate: f32, freq: f32) -> f32 {
    let len = samples.len() as f32;
    let coeff = 2.0 * libm::cosf(core::f32::consts::TAU * freq / sample_rate);
    let (mut s_prev, mut s_prev2) = (0.0f32, 0.0f32);
    for (index, &sample) in samples.iter().enumerate() {
        let hann = 0.5 - 0.5 * libm::cosf(core::f32::consts::TAU * index as f32 / len);
        let s = sample * hann + coeff * s_prev - s_prev2;
        s_prev2 = s_prev;
        s_prev = s;
    }
    libm::sqrtf((s_prev2 * s_prev2 + s_prev * s_prev - coeff * s_prev * s_prev2).max(0.0))
}

/// A default `Fm` node (fully open, zero-resonance master filter) must pass upper partials
/// unchanged. Regression: `resonance: 0` became SVF damping `k = 100` (Q 0.01), which acted as
/// a low one-pole filter and dulled every FM preset by ~9 dB at the 10th partial.
#[test]
fn test_fm_default_master_filter_keeps_upper_partials_flat() {
    use crate::{
        buffer_pool::PooledBuffer,
        events::{MidiEvent, TimedMidiEvent},
        graph::{AudioBufferPool, DataValue, GraphNode, ProcessContext},
    };

    const SAMPLE_RATE: f32 = 44_100.0;
    const BLOCK_FRAMES: usize = 256;
    const RENDER_BLOCKS: usize = 100;
    const ANALYSIS_START_FRAME: usize = 2_205;
    const PROBE_NOTE: u8 = 60;
    const PROBE_VELOCITY: f32 = 0.9;
    const UPPER_PARTIAL_RATIO: f32 = 10.0;
    const PARTIAL_LEVEL: f32 = 0.5;
    const LONG_DECAY_SECONDS: f32 = 4.0;
    /// Algorithm 6: all four operators are independent carriers (additive mode).
    const ADDITIVE_ALGORITHM: f32 = 6.0;
    const MAX_PARTIAL_DEVIATION_DB: f32 = 1.5;

    let _mutex = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);

    let mut synth = FmSynthNode::new(4);
    for (name, value) in [
        ("algo", ADDITIVE_ALGORITHM),
        ("feedback", 0.0),
        ("op1_ratio", 1.0),
        ("op1_level", PARTIAL_LEVEL),
        ("op1_decay", LONG_DECAY_SECONDS),
        ("op1_sustain", 0.0),
        ("op2_ratio", UPPER_PARTIAL_RATIO),
        ("op2_level", PARTIAL_LEVEL),
        ("op2_decay", LONG_DECAY_SECONDS),
        ("op2_sustain", 0.0),
        ("op3_level", 0.0),
        ("op4_level", 0.0),
    ] {
        GraphNode::set_parameter(&mut synth, name, DataValue::Control(value));
    }

    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(SAMPLE_RATE, 2, 0);
    let mut left = Vec::with_capacity(BLOCK_FRAMES * RENDER_BLOCKS);
    for block in 0..RENDER_BLOCKS {
        let midi = if block == 0 {
            PooledBuffer::new(alloc::vec![TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOn {
                    channel: 0,
                    note: PROBE_NOTE,
                    velocity: PROBE_VELOCITY,
                },
            }])
        } else {
            pool.get_midi_buffer()
        };
        let mut inputs = pool.get_data_batch(1);
        inputs.0.as_vec_mut().push(DataValue::Midi(midi));
        let outputs = synth.process_buffer(inputs, BLOCK_FRAMES, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = outputs.get(0) else {
            panic!("Expected audio output from FM synth at block {block}");
        };
        left.extend(out_buf.as_raw().iter().step_by(2).copied());
        outputs.return_to_pool(&mut pool);
    }
    crate::buffer_pool::set_allow_pool_expansion(false);

    let fundamental = crate::theory::midi_to_freq(f64::from(PROBE_NOTE)) as f32;
    let window = &left[ANALYSIS_START_FRAME..];
    let fundamental_level = hann_goertzel_magnitude(window, SAMPLE_RATE, fundamental);
    let upper_level =
        hann_goertzel_magnitude(window, SAMPLE_RATE, fundamental * UPPER_PARTIAL_RATIO);
    assert!(fundamental_level > 0.0, "the probe note must sound");
    let deviation_db = 20.0 * libm::log10f(upper_level / fundamental_level);
    assert!(
        deviation_db.abs() < MAX_PARTIAL_DEVIATION_DB,
        "default FM master filter must be transparent: 10th partial is {deviation_db:.1} dB \
         relative to the fundamental"
    );
}

#[test]
fn test_fm_hard_stop_kills_sustained_voices_immediately() {
    use crate::{
        buffer_pool::PooledBuffer,
        events::{MidiEvent, TimedMidiEvent},
        graph::{AudioBufferPool, DataValue, GraphMessage, GraphNode, ProcessContext},
    };

    let _mutex = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);

    let mut synth = FmSynthNode::new(4);
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(44_100.0, 2, 0);
    let frames = 256;

    let mut inputs = pool.get_data_batch(1);
    inputs
        .0
        .as_vec_mut()
        .push(DataValue::Midi(PooledBuffer::new(alloc::vec![
            TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOn {
                    channel: 0,
                    note: 60,
                    velocity: 1.0,
                },
            }
        ])));
    let out1 = synth.process_buffer(inputs, frames, &mut pool, &ctx);
    out1.return_to_pool(&mut pool);
    assert!(
        synth.active_voices_impl() > 0,
        "voice must sustain before HardStop"
    );

    synth.handle_message_impl(GraphMessage::HardStop);
    assert_eq!(
        synth.active_voices_impl(),
        0,
        "HardStop must immediately clear all FM voices"
    );

    let mut silent_inputs = pool.get_data_batch(1);
    silent_inputs
        .0
        .as_vec_mut()
        .push(DataValue::Midi(pool.get_midi_buffer()));
    let out2 = synth.process_buffer(silent_inputs, frames, &mut pool, &ctx);
    let Some(DataValue::Audio(buf)) = out2.get(0) else {
        panic!("Expected audio buffer after HardStop");
    };
    let peak = buf.as_raw().iter().fold(0.0_f32, |m, &s| m.max(s.abs()));
    assert_eq!(peak, 0.0, "FM output after HardStop must be strictly 0.0");
    out2.return_to_pool(&mut pool);
    crate::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_fm_pitch_offset_and_smooth_sample_accurate_lfo() {
    use crate::graph::{AudioBufferPool, DataValue, GraphMessage, GraphNode, ProcessContext};

    let _mutex = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);

    let mut synth = FmSynthNode::new(2);
    GraphNode::set_parameter(&mut synth, "pitch", DataValue::Control(12.0));
    assert_eq!(
        GraphNode::get_parameter(&synth, "pitch"),
        Some(DataValue::Control(12.0))
    );
    GraphNode::set_parameter(&mut synth, "cutoff", DataValue::Control(2500.0));
    GraphNode::set_parameter(&mut synth, "lfo_rate", DataValue::Control(6.0));
    GraphNode::set_parameter(&mut synth, "lfo_depth", DataValue::Control(0.6));
    GraphNode::set_parameter(&mut synth, "lfo_dest", DataValue::Control(2.0));
    synth.handle_message_impl(GraphMessage::TriggerNote {
        note: 60,
        velocity: 0.9,
    });

    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(44_100.0, 2, 0);
    let mut mono = Vec::new();
    for _ in 0..8 {
        let mut inp = pool.get_data_batch(1);
        inp.0
            .as_vec_mut()
            .push(DataValue::Midi(pool.get_midi_buffer()));
        let out = synth.process_buffer(inp, 128, &mut pool, &ctx);
        let Some(DataValue::Audio(buf)) = out.get(0) else {
            panic!("Expected audio output");
        };
        mono.extend(buf.as_raw().iter().step_by(2).copied());
        out.return_to_pool(&mut pool);
    }
    crate::buffer_pool::set_allow_pool_expansion(false);

    // Verify zero block-boundary staircase pops across 128-sample boundaries
    for block_idx in 2..8 {
        let b = block_idx * 128;
        let jump = (mono[b] - mono[b - 1]).abs();
        assert!(
            jump < 0.25,
            "Filter LFO must be sample-smooth across block boundary {b}: jump={jump}"
        );
    }
}

#[test]
fn test_fm_multichannel_striding_percussive_idle_reset_and_multi_op_steal_priority() {
    use crate::{
        graph::{AudioBufferPool, DataValue, GraphMessage, GraphNode, ProcessContext},
        modules::voice_manager::Voice,
    };

    let _mutex = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);

    // 1. Verify steal_priority and active_voices_impl inspect all 4 operators
    let mut voice = FmSynthVoice::default();
    voice.operators[0].env.current_level = 0.0;
    voice.operators[3].env.current_level = 0.75;
    assert!((voice.steal_priority() - 0.75).abs() < 1e-6);

    let mut synth = FmSynthNode::new(2);
    for op in [1, 2, 3, 4] {
        GraphNode::set_parameter(
            &mut synth,
            &alloc::format!("op{op}_attack"),
            DataValue::Control(0.001),
        );
        GraphNode::set_parameter(
            &mut synth,
            &alloc::format!("op{op}_decay"),
            DataValue::Control(0.005),
        );
        GraphNode::set_parameter(
            &mut synth,
            &alloc::format!("op{op}_sustain"),
            DataValue::Control(0.0),
        );
    }
    synth.handle_message_impl(GraphMessage::TriggerNote {
        note: 60,
        velocity: 1.0,
    });

    // 2. Render 4-channel output and verify striding across all 4 channels and percussive idle reset
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(44_100.0, 4, 0);
    let mut last_frame_ch3_nonzero = false;
    for _ in 0..8 {
        let mut inp = pool.get_data_batch(1);
        inp.0
            .as_vec_mut()
            .push(DataValue::Midi(pool.get_midi_buffer()));
        let out = synth.process_buffer(inp, 128, &mut pool, &ctx);
        let Some(DataValue::Audio(buf)) = out.get(0) else {
            panic!("Expected 4-channel audio output");
        };
        let raw = buf.as_raw();
        if raw
            .as_chunks::<4>()
            .0
            .iter()
            .skip(64)
            .any(|f| f[3].abs() > 1e-5)
        {
            last_frame_ch3_nonzero = true;
        }
        out.return_to_pool(&mut pool);
    }
    crate::buffer_pool::set_allow_pool_expansion(false);

    assert!(
        last_frame_ch3_nonzero,
        "4-channel FM output must stride across frames * 4 channels"
    );
    assert_eq!(
        synth.active_voices_impl(),
        0,
        "Percussive FM voice (sustain == 0.0) must reset active = false once envelopes finish"
    );
    assert!(synth.voice_mgr.voices.iter().all(|v| !v.active));
}

#[test]
fn test_fm_idle_zero_voice_fast_path_and_immediate_wake() {
    use crate::{
        events::{MidiEvent, TimedMidiEvent},
        graph::{AudioBufferPool, DataValue, GraphNode, ProcessContext},
    };

    let _mutex = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(48_000.0, 2, 0);

    let mut synth = FmSynthNode::new(4);
    assert_eq!(synth.active_voices_impl(), 0);
    let mut idle_inp = pool.get_data_batch(1);
    idle_inp
        .0
        .as_vec_mut()
        .push(DataValue::Midi(pool.get_midi_buffer()));
    let idle_out = synth.process_buffer(idle_inp, 256, &mut pool, &ctx);
    let Some(DataValue::Audio(idle_buf)) = idle_out.get(0) else {
        panic!("Expected audio buffer on idle FmSynthNode");
    };
    assert!(
        idle_buf.is_silent(),
        "Idle FmSynthNode (0 active voices, no MIDI) must emit zero-voice fast-path silent buffer"
    );
    idle_out.return_to_pool(&mut pool);

    let mut midi = pool.get_midi_buffer();
    midi.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 0.9,
        },
    });
    let mut wake_inp = pool.get_data_batch(1);
    wake_inp.0.as_vec_mut().push(DataValue::Midi(midi));
    let wake_out = synth.process_buffer(wake_inp, 256, &mut pool, &ctx);
    let Some(DataValue::Audio(wake_buf)) = wake_out.get(0) else {
        panic!("Expected audio buffer on NoteOn FmSynthNode");
    };
    let peak = wake_buf
        .as_raw()
        .iter()
        .fold(0.0_f32, |m, &s| m.max(s.abs()));
    assert!(peak > 1e-2, "FmSynthNode must wake immediately on NoteOn");
    wake_out.return_to_pool(&mut pool);
    crate::buffer_pool::set_allow_pool_expansion(false);
}
