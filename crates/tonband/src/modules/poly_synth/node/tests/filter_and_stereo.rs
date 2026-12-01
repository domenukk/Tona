use super::*;

#[test]
fn test_polysynth_filter_env_tracks_cutoff_per_block() {
    use crate::{
        buffer_pool::PooledBuffer,
        graph::{AudioBufferPool, DataValue, NodeId, ProcessContext, Transport, node::GraphNode},
    };

    crate::buffer_pool::set_allow_pool_expansion(true);
    let mut node = PolySynthNode::new(4);
    node.waveform = 0.0; // Saw
    node.cutoff = 200.0;
    node.state.cutoff = 200.0;
    node.resonance = 0.2;
    node.attack = 0.001;
    node.decay = 0.5;
    node.sustain = 1.0;
    node.release = 0.2;
    node.set_parameter_impl("filter_env_amount", DataValue::Control(48.0));
    node.set_parameter_impl("filter_attack", DataValue::Control(0.05));
    node.set_parameter_impl("filter_decay", DataValue::Control(0.08));
    node.set_parameter_impl("filter_sustain", DataValue::Control(0.0));
    node.set_parameter_impl("filter_release", DataValue::Control(0.1));
    node.activate_impl(48000.0, 256);

    let mut pool = AudioBufferPool::new();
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

    let mut hf_ratios = alloc::vec::Vec::with_capacity(36);
    let mut rms_values = alloc::vec::Vec::with_capacity(36);

    for block_idx in 0..36 {
        let mut inputs = node.create_input_batch(&mut pool);
        let midi_events = if block_idx == 0 {
            alloc::vec![TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOn {
                    channel: 0,
                    note: 48,
                    velocity: 1.0,
                },
            }]
        } else {
            alloc::vec![]
        };
        inputs.0 = PooledBuffer::new(alloc::vec![
            DataValue::Midi(PooledBuffer::new(midi_events)),
            DataValue::Control(1.0),
            DataValue::Control(200.0),
            DataValue::Control(0.2),
            DataValue::Control(0.001),
            DataValue::Control(0.5),
            DataValue::Control(1.0),
            DataValue::Control(0.2),
            DataValue::Control(0.0),
        ]);

        let out_batch = node.process_buffer(inputs, 256, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out_batch.get(0) else {
            panic!("Expected audio output");
        };
        let raw = out_buf.as_raw();
        let mut sum_sq = 0.0_f32;
        let mut diff_sq = 0.0_f32;
        for f in 1..256 {
            let s = raw[f * 2];
            let prev = raw[(f - 1) * 2];
            sum_sq += s * s;
            let d = s - prev;
            diff_sq += d * d;
        }
        rms_values.push(libm::sqrtf(sum_sq / 255.0));
        hf_ratios.push(libm::sqrtf(diff_sq / sum_sq.max(1e-12)));
        out_batch.return_to_pool(&mut pool);
    }

    crate::buffer_pool::set_allow_pool_expansion(false);

    let hf_start = hf_ratios[0];
    let hf_peak = hf_ratios[8..=10].iter().copied().fold(0.0_f32, f32::max);
    let hf_decayed = hf_ratios[32];

    assert!(
        hf_peak > hf_start * 1.4,
        "Filter cutoff must open across the 50 ms attack phase: hf_peak={hf_peak} vs hf_start={hf_start}"
    );
    assert!(
        hf_peak > hf_decayed * 1.6,
        "Filter cutoff must decay back toward 200 Hz during decay phase: hf_peak={hf_peak} vs hf_decayed={hf_decayed}"
    );
    assert!(
        rms_values[32] > 0.05,
        "Amplitude must remain sustained while filter pluck decays, got rms={}",
        rms_values[32]
    );
}

#[test]
fn test_polysynth_filter_keytracking_and_mpe_timbre() {
    use crate::{
        buffer_pool::PooledBuffer,
        graph::{AudioBufferPool, DataValue, NodeId, ProcessContext, Transport, node::GraphNode},
        modules::poly_synth::voice::PolyVoice,
    };

    crate::buffer_pool::set_allow_pool_expansion(true);
    let mut node = PolySynthNode::new(8);
    node.cutoff = 400.0;
    node.state.cutoff = 400.0;
    node.set_parameter_impl("filter_keytrack", DataValue::Control(1.0));
    node.set_parameter_impl("mpe_t_cut", DataValue::Control(24.0));
    node.set_parameter_impl("vel_to_cutoff_st", DataValue::Control(0.0));
    node.activate_impl(48000.0, 128);

    // 1. Verify keytracking: MIDI note 84 (C6) has 4x (+2 octaves) effective cutoff vs MIDI note 60 (C4)
    node.handle_midi_event_impl(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 1,
            note: 60,
            velocity: 1.0,
        },
    });
    node.handle_midi_event_impl(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 2,
            note: 84,
            velocity: 1.0,
        },
    });

    let mut pool = AudioBufferPool::new();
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

    let mut inputs = node.create_input_batch(&mut pool);
    inputs.0 = PooledBuffer::new(alloc::vec![
        DataValue::Midi(PooledBuffer::new(alloc::vec![])),
        DataValue::Control(1.0),
        DataValue::Control(400.0),
    ]);
    let out1 = node.process_buffer(inputs, 128, &mut pool, &ctx);
    out1.return_to_pool(&mut pool);

    let idx_c4 = node.find_voice_for_note(1, 60).expect("C4 voice active");
    let idx_c6 = node.find_voice_for_note(2, 84).expect("C6 voice active");

    let (eff_cutoff_c4, base_cutoff_c4) = match &node.voices[idx_c4] {
        Some(PolyVoice::Oscillator(osc)) => {
            let freq_hz = osc.base_phase_inc / osc.sample_rate_inv;
            let octaves = libm::log2f(freq_hz / 261.625_58);
            let mpe_mod = osc.compute_mpe_cutoff_mod(osc.pressure, osc.mpe_timbre);
            let eff =
                osc.cutoff * libm::exp2f(osc.filter_keytrack * octaves) * (1.0 + mpe_mod * 4.0);
            (eff, eff)
        }
        _ => panic!("Expected OscillatorVoice for C4"),
    };
    let eff_cutoff_c6 = match &node.voices[idx_c6] {
        Some(PolyVoice::Oscillator(osc)) => {
            let freq_hz = osc.base_phase_inc / osc.sample_rate_inv;
            let octaves = libm::log2f(freq_hz / 261.625_58);
            let mpe_mod = osc.compute_mpe_cutoff_mod(osc.pressure, osc.mpe_timbre);
            osc.cutoff * libm::exp2f(osc.filter_keytrack * octaves) * (1.0 + mpe_mod * 4.0)
        }
        _ => panic!("Expected OscillatorVoice for C6"),
    };

    let keytrack_ratio = eff_cutoff_c6 / eff_cutoff_c4;
    assert!(
        (keytrack_ratio - 4.0).abs() < 0.02,
        "With filter_keytrack = 1.0, C6 (note 84) effective cutoff must be 4x higher than C4 (note 60), got ratio {keytrack_ratio} ({eff_cutoff_c6} vs {eff_cutoff_c4})"
    );

    // 2. Verify MPE CC74 (timbre = 1.0) shifts channel 1 voice cutoff by mod_timbre_to_cutoff (+24 semitones = 4x)
    node.handle_midi_event_impl(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::ControlChange {
            channel: 1,
            controller: 74,
            value: 1.0,
        },
    });
    let mut inputs2 = node.create_input_batch(&mut pool);
    inputs2.0 = PooledBuffer::new(alloc::vec![
        DataValue::Midi(PooledBuffer::new(alloc::vec![])),
        DataValue::Control(1.0),
        DataValue::Control(400.0),
    ]);
    let out2 = node.process_buffer(inputs2, 128, &mut pool, &ctx);
    out2.return_to_pool(&mut pool);

    let after_cc74_cutoff_c4 = match &node.voices[idx_c4] {
        Some(PolyVoice::Oscillator(osc)) => {
            let freq_hz = osc.base_phase_inc / osc.sample_rate_inv;
            let octaves = libm::log2f(freq_hz / 261.625_58);
            let mpe_mod = osc.compute_mpe_cutoff_mod(osc.pressure, osc.mpe_timbre);
            osc.cutoff * libm::exp2f(osc.filter_keytrack * octaves) * (1.0 + mpe_mod * 4.0)
        }
        _ => panic!("Expected OscillatorVoice for C4"),
    };
    let cc74_ratio = after_cc74_cutoff_c4 / base_cutoff_c4;
    assert!(
        (cc74_ratio - 4.0).abs() < 0.05,
        "MPE CC74 (timbre=1.0) with mod_timbre_to_cutoff=24st must shift cutoff by 4x (+2 octaves), got ratio {cc74_ratio} ({after_cc74_cutoff_c4} vs {base_cutoff_c4})"
    );
    crate::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_polysynth_independent_filter_pluck_on_sustained_amp() {
    test_polysynth_filter_env_tracks_cutoff_per_block();
}

#[test]
fn test_polysynth_per_sample_simd_filter_sweep_smoothness() {
    use crate::{
        graph::{NodeId, ProcessContext, Transport},
        modules::poly_synth::{
            voice::Voice,
            voices::oscillator_voice::{OscillatorVoice, PolySynthFilterType},
        },
    };

    let sr = 48000.0;
    let mut voice = OscillatorVoice::new(PolySynthPatch::Saw, 220.0, 1.0, sr);
    voice.filter_type = PolySynthFilterType::SvfLp;
    voice.cutoff = 200.0;
    voice.resonance = 0.5;
    voice.filter_env_amount = 60.0;
    voice.has_custom_filter_adsr = true;
    voice.filter_attack = 0.01;
    voice.filter_decay = 0.05;
    voice.filter_sustain = 0.0;
    voice.filter_release = 0.05;
    voice.filter_envelope.set_params(0.01, 0.05, 0.0, 0.05, sr);
    voice.filter_envelope.trigger();

    let transport = Transport::default();
    let ctx = ProcessContext {
        sample_rate: 48000.0,
        transport: &transport,
        delta_time: 512.0 / 48000.0,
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

    let mut out = [0.0_f32; 512];
    voice.process(&mut out, 0, &ctx, 0);

    let mut max_second_diff = 0.0_f32;
    for i in 2..512 {
        assert!(out[i].is_finite(), "Sample {i} must be finite");
        let d2 = (out[i] - 2.0 * out[i - 1] + out[i - 2]).abs();
        if d2 > max_second_diff {
            max_second_diff = d2;
        }
    }
    assert!(
        max_second_diff < 1.5,
        "Per-sample interpolated SIMD SVF sweep must be free of 8-sample zipper spikes, max_second_diff={max_second_diff}"
    );
}

#[test]
fn voice_pan_is_balanced_and_independent_of_voice_order() {
    const C4_HZ: f32 = 261.63;
    const E4_HZ: f32 = 329.63;
    const G4_HZ: f32 = 392.0;
    const B4_HZ: f32 = 493.88;
    const BASS_HZ: f32 = 55.0;
    const C5_HZ: f32 = 523.25;
    const C3_HZ: f32 = 130.81;
    const SINGLE_NOTE: f32 = 0.0;
    const FULL_CHORD: f32 = 1.0;
    const MIN_CHORD_TONE_SPREAD: f32 = 0.3;
    const FULL_KEYBOARD_IMAGE: f32 = 1.0;
    let triad = [C4_HZ, E4_HZ, G4_HZ];
    let net: f32 = triad
        .iter()
        .map(|&hz| voice_pan(hz, SINGLE_NOTE, FULL_KEYBOARD_IMAGE))
        .sum();
    assert!(
        net.abs() < 0.1,
        "a close-voiced triad around E4 must stay centred, net pan {net}"
    );
    assert_eq!(
        voice_pan(BASS_HZ, FULL_CHORD, FULL_KEYBOARD_IMAGE),
        0.0,
        "bass notes stay mono"
    );
    assert!(
        voice_pan(C5_HZ, SINGLE_NOTE, FULL_KEYBOARD_IMAGE) > 0.0
            && voice_pan(C3_HZ, SINGLE_NOTE, FULL_KEYBOARD_IMAGE) < 0.0
    );
    assert!(voice_pan(C5_HZ, SINGLE_NOTE, FULL_KEYBOARD_IMAGE).abs() <= MAX_KEYBOARD_PAN);
    assert_eq!(voice_pan(f32::NAN, FULL_CHORD, FULL_KEYBOARD_IMAGE), 0.0);

    let seventh = [C4_HZ, E4_HZ, G4_HZ, B4_HZ];
    let chord_pans: Vec<f32> = seventh
        .iter()
        .enumerate()
        .map(|(rank, &hz)| {
            voice_pan(
                hz,
                chord_rank_scatter(rank, seventh.len()),
                FULL_KEYBOARD_IMAGE,
            )
        })
        .collect();
    let widest = chord_pans.iter().copied().fold(f32::MIN, f32::max);
    let narrowest = chord_pans.iter().copied().fold(f32::MAX, f32::min);
    assert!(
        widest - narrowest >= MIN_CHORD_TONE_SPREAD,
        "held chord tones must spread across the stereo field, pans {chord_pans:?}"
    );
    assert!(
        widest > 0.0 && narrowest < 0.0,
        "held chord tones must land on both sides, pans {chord_pans:?}"
    );
    for &pan in &chord_pans {
        assert!(pan.abs() <= MAX_KEYBOARD_PAN + MAX_CHORD_SCATTER_PAN);
    }
}

#[test]
fn chord_rank_scatter_balances_every_chord_and_centres_single_notes() {
    const CHORD_MIN_HELD_VOICES: usize = 2;
    const MAX_HELD: usize = 8;
    assert_eq!(
        chord_rank_scatter(0, 1),
        0.0,
        "a single held note stays centred"
    );
    for held_count in CHORD_MIN_HELD_VOICES..=MAX_HELD {
        let slots: Vec<f32> = (0..held_count)
            .map(|rank| chord_rank_scatter(rank, held_count))
            .collect();
        let net: f32 = slots.iter().sum();
        assert!(
            net.abs() < 1e-4,
            "{held_count} tones must balance, slots {slots:?}"
        );
        if held_count == 2 {
            assert_eq!(slots, vec![-1.0, 1.0]);
        } else {
            for r in 0..held_count {
                assert!(
                    (slots[r] - slots[held_count - 1 - r]).abs() < 1e-4,
                    "slots mirror around the middle rank: {slots:?}"
                );
            }
        }
    }
}

/// Renders `notes` held together on a saw `PolySynthNode` with the keyboard image off and returns
/// the right-minus-left level in dB once the attack and chord slots have settled.
fn held_notes_balance_db(notes: &[u8]) -> f64 {
    use crate::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext};
    const SAMPLE_RATE: f32 = 48000.0;
    const BLOCK_FRAMES: usize = 128;
    const SETTLE_BLOCKS: usize = 40;
    const MEASURED_BLOCKS: usize = 100;
    const VELOCITY: f32 = 0.8;
    let mut node = PolySynthNode::new(8);
    node.activate_impl(f64::from(SAMPLE_RATE), BLOCK_FRAMES);
    node.state.keyboard_pan = 0.0;
    for &note in notes {
        node.handle_midi_event_impl(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note,
                velocity: VELOCITY,
            },
        });
    }
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(SAMPLE_RATE, 2, 100_000);
    let (mut left_energy, mut right_energy) = (0.0_f64, 0.0_f64);
    for block in 0..SETTLE_BLOCKS + MEASURED_BLOCKS {
        let mut outputs = node.process_buffer(DataBatch::default(), BLOCK_FRAMES, &mut pool, &ctx);
        if block >= SETTLE_BLOCKS
            && let Some(DataValue::Audio(buffer)) = outputs.first()
        {
            for frame in buffer.as_raw().as_chunks::<2>().0 {
                left_energy += f64::from(frame[0]).powi(2);
                right_energy += f64::from(frame[1]).powi(2);
            }
        }
        outputs.clear(&mut pool);
    }
    assert!(
        left_energy > 0.0 && right_energy > 0.0,
        "held notes must sound"
    );
    10.0 * (right_energy / left_energy).log10()
}

#[test]
fn held_chords_render_balanced_whatever_their_pitches() {
    /// Bb major triad (D4, F4, Bb4): a pitch-hashed scatter put all three tones on the left (about -3.6 dB).
    const B_FLAT_TRIAD: [u8; 3] = [62, 65, 70];
    const D_MINOR_TRIAD: [u8; 3] = [62, 65, 69];
    /// A5 alone, far above the keyboard-image centre.
    const SOLO_NOTE: [u8; 1] = [81];
    const MAX_BALANCE_DB: f64 = 0.5;
    for notes in [&B_FLAT_TRIAD[..], &D_MINOR_TRIAD[..], &SOLO_NOTE[..]] {
        let balance = held_notes_balance_db(notes);
        assert!(
            balance.abs() <= MAX_BALANCE_DB,
            "held notes {notes:?} must render centred, R-L {balance:.2} dB"
        );
    }
}

#[test]
fn keyboard_pan_depth_centres_solo_voices_but_keeps_chord_scatter() {
    const C6_HZ: f32 = 1046.5;
    const C4_HZ: f32 = 261.63;
    const SINGLE_NOTE: f32 = 0.0;
    const HIGHEST_CHORD_TONE: f32 = 1.0;
    const SOLO_VOICE: f32 = 0.0;
    const HALF_IMAGE: f32 = 0.5;
    const FULL_KEYBOARD_IMAGE: f32 = 1.0;
    assert_eq!(
        voice_pan(C6_HZ, SINGLE_NOTE, SOLO_VOICE),
        0.0,
        "a solo voice stays centred however high it plays"
    );
    let full = voice_pan(C6_HZ, SINGLE_NOTE, FULL_KEYBOARD_IMAGE);
    let half = voice_pan(C6_HZ, SINGLE_NOTE, HALF_IMAGE);
    assert!(
        full > 0.0,
        "high notes sit right with the full keyboard image"
    );
    assert!(
        (half - full * HALF_IMAGE).abs() < 1e-6,
        "keyboard image scales linearly with depth (full {full}, half {half})"
    );
    assert_ne!(
        voice_pan(C4_HZ, HIGHEST_CHORD_TONE, SOLO_VOICE),
        0.0,
        "chord-tone scatter is independent of the keyboard image depth"
    );
}

#[test]
fn keyboard_pan_parameter_round_trips_and_clamps() {
    use crate::{data_model::NodeState, graph::DataValue};
    let mut state = PolySynthState::default();
    assert_eq!(state.keyboard_pan, 1.0, "default keeps the piano image");
    state.set_parameter("keyboard_pan", DataValue::Control(0.0));
    assert_eq!(
        state.get_parameter("keyboard_pan"),
        Some(DataValue::Control(0.0))
    );
    let index = state
        .parameter_index("keyboard_pan")
        .expect("keyboard_pan must have a fast-path index");
    state.set_parameter_fast(index, 3.0);
    assert_eq!(state.keyboard_pan, 1.0, "depth clamps to 1.0");
}

#[test]
fn test_cutoff_cable_keeps_static_base_cutoff() {
    use crate::{
        buffer_pool::PooledBuffer,
        graph::{AudioBufferPool, DataValue, ProcessContext, node::GraphNode},
    };
    const SAMPLE_RATE: f64 = 48000.0;
    const BLOCK_FRAMES: usize = 256;
    const BASE_CUTOFF_HZ: f32 = 1200.0;

    crate::buffer_pool::set_allow_pool_expansion(true);
    let mut node = PolySynthNode::new(4);
    node.cutoff = BASE_CUTOFF_HZ;
    node.state.cutoff = BASE_CUTOFF_HZ;
    node.activate_impl(SAMPLE_RATE, BLOCK_FRAMES);

    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(SAMPLE_RATE as f32, 2, 0);

    for block_idx in 0..8 {
        let mut inputs = node.create_input_batch(&mut pool);
        let midi_events = if block_idx == 0 {
            alloc::vec![TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOn {
                    channel: 0,
                    note: 48,
                    velocity: 1.0,
                },
            }]
        } else {
            alloc::vec![]
        };
        let mut values = alloc::vec![DataValue::Midi(PooledBuffer::new(midi_events))];
        values.resize_with(2, || DataValue::None);
        values.push(DataValue::Audio(
            pool.get_audio_buffer_zeroed(BLOCK_FRAMES, 1),
        ));
        inputs.0 = PooledBuffer::new(values);
        let out_batch = node.process_buffer(inputs, BLOCK_FRAMES, &mut pool, &ctx);
        out_batch.return_to_pool(&mut pool);
        assert!((node.state.cutoff - BASE_CUTOFF_HZ).abs() < 1.0);
    }
    crate::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_pluck_high_register_pitch_drift_stays_in_tune_and_zero_drift_is_exact() {
    let f5_hz = PolySynthNode::frequency_from_note(77.0, None);
    let c6_hz = PolySynthNode::frequency_from_note(84.0, None);
    let r_f5 =
        OscillatorVoice::acoustic_pitch_ratio_scaled(PolySynthPatch::Pluck, 0.030, f5_hz, 0.8, 1.0);
    let r_c6 =
        OscillatorVoice::acoustic_pitch_ratio_scaled(PolySynthPatch::Guitar, 0.0, c6_hz, 1.0, 1.0);
    assert!(1200.0 * libm::log2f(r_f5).abs() < 4.0 && 1200.0 * libm::log2f(r_c6).abs() <= 3.0);
    for &age in &[0.0_f32, 0.010, 0.030, 0.100, 0.500] {
        let (p, s) = (PolySynthPatch::Pluck, PolySynthPatch::Sine);
        let r0 = OscillatorVoice::acoustic_pitch_ratio_scaled(p, age, f5_hz, 0.8, 0.0);
        let rs = OscillatorVoice::acoustic_pitch_ratio_scaled(s, age, f5_hz, 0.8, 1.0);
        assert_eq!(r0.to_bits(), rs.to_bits());
    }
}

#[test]
fn test_polysynth_filter_type_labels_waveforms_22_to_25_and_pitch_drift_parity() {
    use crate::{
        data_model::NodeState,
        graph::{DataValue, GraphNode},
    };
    let (mut node, state) = (PolySynthNode::new(4), PolySynthState::default());
    for name in "gain cutoff resonance attack decay sustain release waveform timbre lfo_rate lfo_depth vibrato_rate vibrato_depth vibrato_delay decay_keytrack mpe_p_gain mpe_bend pitch pan pitch_drift".split_whitespace() {
        assert_eq!(state.parameter_index(name), PolySynthNode::parameter_index(name), "{name}");
    }
    let labels = node.extra_parameters_impl()[0]
        .enum_labels
        .as_ref()
        .expect("labels")
        .join(",");
    assert_eq!(
        labels,
        "svf_lp,svf_hp,svf_bp,svf_notch,ladder_2p,ladder_4p,sallen_key_lp,sallen_key_hp,diode_lp"
    );
    assert_eq!(
        PolySynthPatch::from_index(22),
        Some(PolySynthPatch::Supersaw)
    );
    assert_eq!(
        PolySynthPatch::from_index(23),
        Some(PolySynthPatch::TinePiano)
    );
    assert_eq!(
        PolySynthPatch::from_index(24),
        Some(PolySynthPatch::Accordion)
    );
    assert_eq!(PolySynthPatch::from_index(25), Some(PolySynthPatch::Horns));
    let pd_idx = PolySynthNode::parameter_index("pitch_drift").expect("pitch_drift");
    GraphNode::set_parameter_fast(&mut node, pd_idx, 0.25);
    node.set_parameter_impl("cutoff", DataValue::Control(1500.0));
    assert!((node.pitch_drift - 0.25).abs() < 1e-6 && (node.state.pitch_drift - 0.25).abs() < 1e-6);
}

#[test]
fn ml101_lockstep_simd_hiir_2x_matches_single_voice_renders() {
    use crate::{
        graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext},
        modules::poly_synth::voices::oscillator_voice::PolySynthFilterType,
    };
    const SR_HZ: f32 = 48_000.0;
    const BLOCK_FRAMES: usize = 64;
    const NUM_BLOCKS: usize = 4;
    const CHORD: [u8; 4] = [60, 64, 67, 72];
    const CUTOFF_HZ: f32 = 3_600.0;
    const RES: f32 = 0.35;
    const TIMBRE_2X: f32 = 0.70;
    const TEST_VEL: f32 = 0.12;
    const MAX_DIFF: f32 = 5.0e-4;

    let make_node = |ft: PolySynthFilterType, timbre: f32| -> PolySynthNode {
        let mut node = PolySynthNode::new(8);
        node.waveform = 0.0; // Saw
        node.cutoff = CUTOFF_HZ;
        node.state.cutoff = CUTOFF_HZ;
        node.resonance = RES;
        node.state.resonance = RES;
        node.timbre = timbre;
        node.state.timbre = timbre;
        node.state.filter_type = ft;
        node.state.filter_env_amount = 0.0;
        node.state.keyboard_pan = 0.0;
        node.state.slop = 0.0;
        node.attack = 0.001;
        node.state.attack = 0.001;
        node.sustain = 1.0;
        node.state.sustain = 1.0;
        node.activate_impl(f64::from(SR_HZ), BLOCK_FRAMES);
        node
    };

    for ft in [
        PolySynthFilterType::SvfLp,
        PolySynthFilterType::Diode,
        PolySynthFilterType::Korg35,
        PolySynthFilterType::Korg35Hp,
    ] {
        // Render 4 voices together inside one PolySynthNode (lockstep SIMD f32x8 path, 1-ch mono
        // so chord scatter is bypassed and identical voice panning applies to single-voice sum).
        let mut chord_node = make_node(ft, TIMBRE_2X);
        for (idx, &note) in CHORD.iter().enumerate() {
            chord_node.handle_midi_event_impl(TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOn {
                    channel: (idx + 1) as u8,
                    note,
                    velocity: TEST_VEL,
                },
            });
        }
        let mut solo_nodes: [PolySynthNode; 4] = core::array::from_fn(|idx| {
            let mut n = make_node(ft, TIMBRE_2X);
            n.handle_midi_event_impl(TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOn {
                    channel: (idx + 1) as u8,
                    note: CHORD[idx],
                    velocity: TEST_VEL,
                },
            });
            n
        });

        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext::new(SR_HZ, 1, 0);
        let mut max_diff = 0.0_f32;
        for _ in 0..NUM_BLOCKS {
            let mut chord_out =
                chord_node.process_buffer(DataBatch::default(), BLOCK_FRAMES, &mut pool, &ctx);
            let mut sum_buf = [0.0_f32; BLOCK_FRAMES];
            for sn in &mut solo_nodes {
                let mut so = sn.process_buffer(DataBatch::default(), BLOCK_FRAMES, &mut pool, &ctx);
                if let Some(DataValue::Audio(buf)) = so.first() {
                    for (acc, &s) in sum_buf.iter_mut().zip(buf.as_raw().iter()) {
                        *acc += s;
                    }
                }
                so.clear(&mut pool);
            }
            if let Some(DataValue::Audio(buf)) = chord_out.first() {
                for (&got, &exp) in buf.as_raw().iter().zip(sum_buf.iter()) {
                    assert!(got.is_finite(), "{ft:?} lockstep non-finite output");
                    max_diff = max_diff.max((got - exp).abs());
                }
            }
            chord_out.clear(&mut pool);
        }
        assert!(
            max_diff <= MAX_DIFF,
            "{ft:?} lockstep 8-voice 2x HIIR chord deviated from single-voice sum by {max_diff:.6} (max {MAX_DIFF})"
        );
    }

    // Verify mixed-rate MPE chord (2 voices at 1x, 2 voices at 2x via CC74) renders identically to
    // independent solo voices instead of forcing all 4 voices onto slot 0's oversampling flag.
    let mut mixed_node = make_node(PolySynthFilterType::Diode, 0.0);
    let mpe_timbres = [0.0_f32, 0.0_f32, 0.75_f32, 0.75_f32];
    for (idx, (&note, &cc74)) in CHORD.iter().zip(mpe_timbres.iter()).enumerate() {
        let ch = (idx + 1) as u8;
        mixed_node.handle_midi_event_impl(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: ch,
                note,
                velocity: TEST_VEL,
            },
        });
        mixed_node.handle_midi_event_impl(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::ControlChange {
                channel: ch,
                controller: 74,
                value: cc74,
            },
        });
    }
    let mut mixed_solos: [PolySynthNode; 4] = core::array::from_fn(|idx| {
        let mut n = make_node(PolySynthFilterType::Diode, 0.0);
        let ch = (idx + 1) as u8;
        n.handle_midi_event_impl(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: ch,
                note: CHORD[idx],
                velocity: TEST_VEL,
            },
        });
        n.handle_midi_event_impl(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::ControlChange {
                channel: ch,
                controller: 74,
                value: mpe_timbres[idx],
            },
        });
        n
    });
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(SR_HZ, 1, 0);
    let mut max_mixed_diff = 0.0_f32;
    for _ in 0..NUM_BLOCKS {
        let mut out =
            mixed_node.process_buffer(DataBatch::default(), BLOCK_FRAMES, &mut pool, &ctx);
        let mut sum_buf = [0.0_f32; BLOCK_FRAMES];
        for sn in &mut mixed_solos {
            let mut so = sn.process_buffer(DataBatch::default(), BLOCK_FRAMES, &mut pool, &ctx);
            if let Some(DataValue::Audio(buf)) = so.first() {
                for (acc, &s) in sum_buf.iter_mut().zip(buf.as_raw().iter()) {
                    *acc += s;
                }
            }
            so.clear(&mut pool);
        }
        if let Some(DataValue::Audio(buf)) = out.first() {
            for (&got, &exp) in buf.as_raw().iter().zip(sum_buf.iter()) {
                max_mixed_diff = max_mixed_diff.max((got - exp).abs());
            }
        }
        out.clear(&mut pool);
    }
    assert!(
        max_mixed_diff <= MAX_DIFF,
        "Mixed 1x/2x MPE Diode chord deviated from independent solo voices by {max_mixed_diff:.6}"
    );
}
