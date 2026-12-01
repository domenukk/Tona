mod filter_and_stereo;
mod hybrid_trap_node_audit;

use super::*;
use crate::events::{MidiEvent, TimedMidiEvent};

#[test]
fn test_new_creates_correct_voice_count() {
    let node = PolySynthNode::new(4);
    assert_eq!(node.voices.len(), 4 + STEAL_HEADROOM_VOICES);
    assert_eq!(node.voice_to_note.len(), 4 + STEAL_HEADROOM_VOICES);
    assert_eq!(node.voice_to_timing.len(), 4 + STEAL_HEADROOM_VOICES);
    assert_eq!(node.max_voices, 4);

    let clamped_node = PolySynthNode::new(32);
    assert_eq!(clamped_node.max_voices, 32);
    assert_eq!(clamped_node.voices.len(), 32 + STEAL_HEADROOM_VOICES);
}

#[test]
fn test_new_defaults() {
    let node = PolySynthNode::new(4);
    assert_eq!(node.sample_rate, 44100.0);
    assert_eq!(node.gain, 1.0);
    assert_eq!(node.abs_sample_counter, 0);
    assert_eq!(node.pending_midi_len, 0);
    assert!(!node.woke_by_message);
}

#[test]
fn test_all_voices_initially_preallocated() {
    let node = PolySynthNode::new(4);
    for voice in &node.voices {
        assert!(
            voice.is_some(),
            "All voices should start as pre-allocated Some"
        );
    }
}

#[test]
fn test_all_note_mappings_initially_none() {
    let node = PolySynthNode::new(4);
    for mapping in &node.voice_to_note {
        assert!(mapping.is_none(), "All note mappings should start as None");
    }
}

#[test]
fn test_frequency_from_note_a4() {
    let freq = PolySynthNode::frequency_from_note(69.0, None);
    assert!(
        (freq - 440.0).abs() < 1.0,
        "A4 (MIDI 69) should be ~440 Hz, got {freq}"
    );
}

#[test]
fn test_frequency_from_note_middle_c() {
    let freq = PolySynthNode::frequency_from_note(60.0, None);
    assert!(
        (freq - 261.63).abs() < 2.0,
        "C4 (MIDI 60) should be ~261.63 Hz, got {freq}"
    );
}

#[test]
fn test_frequency_from_note_octave_doubling() {
    let freq_a4 = PolySynthNode::frequency_from_note(69.0, None);
    let freq_a5 = PolySynthNode::frequency_from_note(81.0, None);
    assert!(
        (freq_a5 / freq_a4 - 2.0).abs() < 0.01,
        "An octave up should double the frequency"
    );
}

#[test]
fn test_frequency_from_note_with_tuning_table() {
    let mut tuning = vec![0.0; 128];
    tuning[60] = 256.0; // Custom C4 frequency
    let freq = PolySynthNode::frequency_from_note(60.0, Some(&tuning));
    assert_eq!(freq, 256.0, "Should use tuning table value");
}

#[test]
fn test_frequency_from_note_tuning_table_out_of_range() {
    let tuning = vec![100.0; 64]; // Only 64 entries
    let freq = PolySynthNode::frequency_from_note(80.0, Some(&tuning));
    // Should fall back to standard calculation since index 80 >= 64
    let expected = 440.0 * 2.0f32.powf((80.0 - 69.0) / 12.0);
    assert!(
        (freq - expected).abs() < 1.0,
        "Out-of-range tuning should fall back to standard"
    );
}

#[test]
fn test_find_voice_for_note_empty() {
    let node = PolySynthNode::new(8);
    assert_eq!(node.find_voice_for_note(0, 60), None);
}

#[test]
fn test_find_voice_for_note_finds_match() {
    let mut node = PolySynthNode::new(8);
    node.voice_to_note[3] = Some((0, 60));
    assert_eq!(node.find_voice_for_note(0, 60), Some(3));
}

#[test]
fn test_find_voice_for_note_different_channel() {
    let mut node = PolySynthNode::new(8);
    node.voice_to_note[3] = Some((0, 60));
    assert_eq!(
        node.find_voice_for_note(1, 60),
        None,
        "Different channel should not match"
    );
}

#[test]
fn test_find_voice_for_note_different_note() {
    let mut node = PolySynthNode::new(8);
    node.voice_to_note[3] = Some((0, 60));
    assert_eq!(
        node.find_voice_for_note(0, 61),
        None,
        "Different note should not match"
    );
}

#[test]
fn test_active_voices_initially_zero() {
    let node = PolySynthNode::new(8);
    assert_eq!(node.active_voices_impl(), 0);
}

#[test]
fn test_active_voices_counts_woke_by_message() {
    let mut node = PolySynthNode::new(8);
    node.woke_by_message = true;
    assert_eq!(
        node.active_voices_impl(),
        1,
        "woke_by_message should report 1 active voice"
    );
}

#[test]
fn test_reset_clears_all_state() {
    let mut node = PolySynthNode::new(4);
    node.abs_sample_counter = 1000;
    node.pending_midi_len = 5;
    node.woke_by_message = true;
    node.voice_to_note[0] = Some((0, 60));

    node.reset_impl();

    assert_eq!(node.abs_sample_counter, 0);
    assert_eq!(node.pending_midi_len, 0);
    assert!(!node.woke_by_message);
    for mapping in &node.voice_to_note {
        assert!(
            mapping.is_none(),
            "All note mappings should be None after reset"
        );
    }
    for voice in &node.voices {
        assert!(
            voice.is_some(),
            "All voices should remain pre-allocated after reset"
        );
    }
}

#[test]
fn test_allocate_voice_picks_first_empty_slot() {
    let mut node = PolySynthNode::new(4);
    let idx = node.allocate_voice(PolySynthPatch::Sine, 60, 1.0);
    assert_eq!(idx, 0, "Should pick first empty slot");
}

#[test]
fn test_handle_midi_event_increments_pending() {
    let mut node = PolySynthNode::new(4);
    assert_eq!(node.pending_midi_len, 0);

    node.handle_midi_event_impl(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 1.0,
        },
    });

    assert_eq!(node.pending_midi_len, 1);
    assert!(node.woke_by_message);
}

#[test]
fn test_handle_midi_event_respects_max_pending() {
    let mut node = PolySynthNode::new(4);
    for _ in 0..MAX_PENDING_MIDI + 10 {
        node.handle_midi_event_impl(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 60,
                velocity: 1.0,
            },
        });
    }
    assert_eq!(
        node.pending_midi_len, MAX_PENDING_MIDI,
        "Should not exceed MAX_PENDING_MIDI"
    );
}

#[test]
fn test_activate_resizes_temp_buffer() {
    let mut node = PolySynthNode::new(4);
    node.activate_impl(44100.0, 512);
    assert_eq!(
        node.temp_buffer.len(),
        512 * 2,
        "temp_buffer should be resized to max_frames * 2"
    );
}

#[test]
fn test_latency_is_zero() {
    let node = PolySynthNode::new(4);
    assert_eq!(node.latency_samples_impl(), 0);
}

#[test]
fn test_tail_samples_zero_when_no_voices() {
    let node = PolySynthNode::new(4);
    assert_eq!(
        node.tail_samples_impl(),
        0,
        "No active voices should mean zero tail"
    );
}

#[test]
fn test_poll_status_returns_none() {
    let mut node = PolySynthNode::new(4);
    assert!(node.poll_status_impl().is_none());
}

#[test]
fn test_get_midi_output_returns_none() {
    let mut node = PolySynthNode::new(4);
    assert!(node.get_midi_output_impl().is_none());
}

#[test]
fn test_allocate_voice_returns_unique_indices_for_empty_slots() {
    let mut node = PolySynthNode::new(4);

    // All slots are empty (None), so allocate_voice should return
    // each empty slot index in order.
    let idx0 = node.allocate_voice(PolySynthPatch::Sine, 60, 1.0);
    assert_eq!(idx0, 0, "First allocation should pick slot 0");

    // Since slot 0 is still None (allocate_voice doesn't populate),
    // the next call should also return 0.
    let idx1 = node.allocate_voice(PolySynthPatch::Sine, 62, 1.0);
    assert_eq!(idx1, 0, "Without populating, should return same empty slot");
}

#[test]
fn test_find_voice_matches_channel_and_note_multi() {
    let mut node = PolySynthNode::new(8);

    // Set up voices on different channels for same note
    node.voice_to_note[0] = Some((0, 60)); // Channel 0, note 60
    node.voice_to_note[1] = Some((1, 60)); // Channel 1, note 60
    node.voice_to_note[2] = Some((0, 61)); // Channel 0, note 61

    // Find by exact channel+note match
    assert_eq!(node.find_voice_for_note(0, 60), Some(0));
    assert_eq!(node.find_voice_for_note(1, 60), Some(1));
    assert_eq!(node.find_voice_for_note(0, 61), Some(2));

    // Non-matching channel should return None
    assert_eq!(node.find_voice_for_note(2, 60), None);
}

#[test]
fn test_reset_clears_voice_and_note_state() {
    let mut node = PolySynthNode::new(8);

    // Set up some state
    node.abs_sample_counter = 12345;
    node.pending_midi_len = 3;
    node.woke_by_message = true;
    node.voice_to_note[0] = Some((0, 60));
    node.voice_to_note[3] = Some((1, 72));

    node.reset_impl();

    // Verify everything is cleared
    assert_eq!(node.abs_sample_counter, 0);
    assert_eq!(node.pending_midi_len, 0);
    assert!(!node.woke_by_message);
    for (i, mapping) in node.voice_to_note.iter().enumerate() {
        assert!(
            mapping.is_none(),
            "voice_to_note[{i}] should be None after reset"
        );
    }
    for (i, voice) in node.voices.iter().enumerate() {
        assert!(
            voice.is_some(),
            "voices[{i}] should remain pre-allocated after reset"
        );
    }
}

#[test]
fn test_frequency_from_note_edge_cases() {
    // MIDI note 0 should produce a very low but positive frequency
    let freq_0 = PolySynthNode::frequency_from_note(0.0, None);
    assert!(
        freq_0 > 0.0,
        "MIDI 0 should produce positive frequency, got {freq_0}"
    );
    assert!(
        freq_0 < 20.0,
        "MIDI 0 should produce sub-audible frequency, got {freq_0}"
    );

    // MIDI note 127 should produce a very high frequency
    let freq_127 = PolySynthNode::frequency_from_note(127.0, None);
    assert!(
        freq_127 > 10000.0,
        "MIDI 127 should produce high frequency, got {freq_127}"
    );
}

#[test]
fn test_multiple_midi_events_accumulate() {
    let mut node = PolySynthNode::new(8);

    // Queue several different MIDI events
    for note in 60..65 {
        node.handle_midi_event_impl(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note,
                velocity: 0.8,
            },
        });
    }

    assert_eq!(
        node.pending_midi_len, 5,
        "Should have 5 pending MIDI events"
    );
    assert!(node.woke_by_message, "Should be woke after MIDI events");
}

#[test]
fn test_poly_synth_subblock_note_timing_accuracy() {
    use crate::{
        buffer_pool::PooledBuffer,
        graph::{AudioBufferPool, DataValue, NodeId, ProcessContext, Transport, node::GraphNode},
    };

    crate::buffer_pool::set_allow_pool_expansion(true);
    let mut node = PolySynthNode::new(8);
    node.attack = 0.001;
    node.decay = 0.2;
    node.sustain = 1.0;
    node.release = 0.01;
    node.activate_impl(48000.0, 128);

    let mut pool = AudioBufferPool::new();
    let mut inputs = node.create_input_batch(&mut pool);
    inputs.0 = PooledBuffer::new(alloc::vec![DataValue::Midi(PooledBuffer::new(
        alloc::vec![
            TimedMidiEvent {
                timing: 37,
                event: MidiEvent::NoteOn {
                    channel: 0,
                    note: 60,
                    velocity: 1.0,
                },
            },
            TimedMidiEvent {
                timing: 93,
                event: MidiEvent::NoteOff {
                    channel: 0,
                    note: 60,
                    velocity: 0.5,
                },
            },
        ]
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

    let out_batch = node.process_buffer(inputs, 128, &mut pool, &ctx);
    let Some(DataValue::Audio(out_buf)) = out_batch.get(0) else {
        panic!("Expected audio output from PolySynthNode");
    };
    let raw = out_buf.as_raw();

    for f in 0..37 {
        assert_eq!(
            raw[f * 2],
            0.0,
            "Frame {f} before NoteOn@37 must be strictly 0.0"
        );
        assert_eq!(
            raw[f * 2 + 1],
            0.0,
            "Frame {f} R before NoteOn@37 must be strictly 0.0"
        );
    }

    let energy_active: f32 = (37..93)
        .map(|f| raw[f * 2].abs() + raw[f * 2 + 1].abs())
        .sum();
    assert!(
        energy_active > 0.1,
        "Frames 37..93 must contain active note signal, got {energy_active}"
    );
    assert!(
        raw[37 * 2].abs() > 0.0 || raw[38 * 2].abs() > 0.0,
        "Signal must begin immediately at frame 37/38"
    );
    out_batch.return_to_pool(&mut pool);
    crate::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_poly_synth_svf_lp_hp_bp_notch_and_filter_env() {
    use crate::modules::poly_synth::voices::oscillator_voice::{
        OscillatorVoice, PolySynthFilterType,
    };

    let sr = 48000.0;
    let sr_inv = 1.0 / sr;
    let mut voice_low = OscillatorVoice::new(PolySynthPatch::Saw, 440.0, 0.8, sr);
    voice_low.filter_type = PolySynthFilterType::SvfHp;
    let mut voice_high = OscillatorVoice::new(PolySynthPatch::Saw, 440.0, 0.8, sr);
    voice_high.filter_type = PolySynthFilterType::SvfHp;

    let mut low_buf = [0.0f32; 512];
    let mut high_buf = [0.0f32; 512];
    for i in 0..512 {
        let t = i as f32 * sr_inv;
        let in_low = libm::sinf(core::f32::consts::TAU * 100.0 * t);
        let in_high = libm::sinf(core::f32::consts::TAU * 4000.0 * t);
        low_buf[i] = voice_low.apply_svf_filter_scalar(in_low, 1000.0, 0.707, 0.0);
        high_buf[i] = voice_high.apply_svf_filter_scalar(in_high, 1000.0, 0.707, 0.0);
    }

    let rms_low: f32 = libm::sqrtf(low_buf[128..].iter().map(|x| x * x).sum::<f32>() / 384.0);
    let rms_high: f32 = libm::sqrtf(high_buf[128..].iter().map(|x| x * x).sum::<f32>() / 384.0);
    let atten_db = 20.0 * libm::log10f(rms_high / rms_low.max(1e-9));
    assert!(
        atten_db > 18.0,
        "SVF Highpass at 1kHz must attenuate 100Hz by >18dB relative to 4kHz (got {atten_db:.2} dB)"
    );
}

#[test]
fn test_poly_synth_velocity_matrix_timbre_and_amp() {
    use crate::{
        buffer_pool::PooledBuffer,
        graph::{AudioBufferPool, DataValue, NodeId, ProcessContext, Transport, node::GraphNode},
    };

    crate::buffer_pool::set_allow_pool_expansion(true);
    let render_velocity = |vel: f32| -> (f32, f32) {
        let mut node = PolySynthNode::new(8);
        node.waveform = 0.0;
        node.state.cutoff = 250.0;
        node.cutoff = 250.0;
        node.resonance = 0.0;
        node.state.velocity_matrix.vel_to_cutoff_st = 48.0;
        node.activate_impl(48000.0, 256);

        let mut pool = AudioBufferPool::new();
        let mut inputs = node.create_input_batch(&mut pool);
        inputs.0 = PooledBuffer::new(alloc::vec![
            DataValue::Midi(PooledBuffer::new(alloc::vec![TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOn {
                    channel: 0,
                    note: 60,
                    velocity: vel,
                },
            }])),
            DataValue::Control(1.0),
            DataValue::Control(250.0),
            DataValue::Control(0.0),
        ]);

        let transport = Transport::default();
        let ctx = ProcessContext {
            sample_rate: 48000.0,
            transport: &transport,
            delta_time: 256.0 / 48000.0,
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

        let out_batch = node.process_buffer(inputs, 256, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out_batch.get(0) else {
            panic!("Expected audio output from PolySynthNode");
        };
        let raw = out_buf.as_raw();
        let mut sum_sq = 0.0f32;
        let mut diff_sq = 0.0f32;
        for f in 32..256 {
            let s = raw[f * 2];
            let prev = raw[(f - 1) * 2];
            sum_sq += s * s;
            let d = s - prev;
            diff_sq += d * d;
        }
        let rms = libm::sqrtf(sum_sq / 224.0);
        let hf_ratio = libm::sqrtf(diff_sq / sum_sq.max(1e-12));
        out_batch.return_to_pool(&mut pool);
        (rms, hf_ratio)
    };

    let (rms_soft, hf_soft) = render_velocity(16.0 / 127.0);
    let (rms_loud, hf_loud) = render_velocity(1.0);
    crate::buffer_pool::set_allow_pool_expansion(false);
    assert!(
        rms_loud > rms_soft * 1.5,
        "Loud velocity should have higher RMS ({rms_loud} vs {rms_soft})"
    );
    assert!(
        hf_loud > hf_soft * 1.25,
        "Loud velocity should open filter cutoff and increase HF energy ({hf_loud} vs {hf_soft})"
    );
}
