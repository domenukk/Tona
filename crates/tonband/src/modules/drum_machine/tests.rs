use super::*;
use crate::graph::DataValue;

// --- 1. pad_for_note() mapping ---

#[test]
fn test_pad_for_note_all_known_notes() {
    let expected: &[(u8, usize)] = &[
        (NOTE_KICK, PAD_IDX_KICK),
        (NOTE_SNARE, PAD_IDX_SNARE),
        (NOTE_CLOSED_HAT_1, PAD_IDX_CLOSED_HAT),
        (NOTE_CLOSED_HAT_2, PAD_IDX_CLOSED_HAT),
        (NOTE_OPEN_HAT, PAD_IDX_OPEN_HAT),
        (NOTE_CLAP, PAD_IDX_CLAP),
        (NOTE_COWBELL, PAD_IDX_COWBELL),
        (NOTE_CRASH, PAD_IDX_CRASH),
        (NOTE_RIDE, PAD_IDX_RIDE),
        (NOTE_TOM_1, PAD_IDX_TOM_1),
        (NOTE_TOM_2, PAD_IDX_TOM_2),
        (NOTE_TOM_3, PAD_IDX_TOM_3),
        (NOTE_TOM_4, PAD_IDX_TOM_4),
        (NOTE_TOM_5, PAD_IDX_TOM_5),
        (NOTE_TOM_6, PAD_IDX_TOM_6),
        (NOTE_RIDE_BELL, PAD_IDX_TAMBOURINE),
        (NOTE_TAMBOURINE, PAD_IDX_TAMBOURINE),
        (NOTE_SPLASH, PAD_IDX_SPLASH),
    ];
    for &(note, pad) in expected {
        assert_eq!(
            DrumMachineNode::pad_for_note(note),
            Some(pad),
            "note {note} should map to pad index {pad}"
        );
    }
}

#[test]
fn test_pad_for_note_unmapped_notes_return_none() {
    // Notes outside the mapped set should return None.
    for note in [0u8, 1, 24, 34, 52, 57, 80, 100, 127] {
        assert_eq!(
            DrumMachineNode::pad_for_note(note),
            None,
            "unmapped note {note} should return None"
        );
    }
}

#[test]
fn regression_extended_gm_percussion_and_shaker_notes_map_to_distinct_pads() {
    // Regression: nested drum voices (.perc = 60, .tom = 45, .shaker = 70, .rim = 37)
    // must map to valid, distinct DrumMachine pads so high/mid/low conga & shaker hits
    // are never silently dropped or collapsed onto a single pad.
    assert_eq!(DrumMachineNode::pad_for_note(35), Some(PAD_IDX_KICK));
    assert_eq!(DrumMachineNode::pad_for_note(37), Some(PAD_IDX_SNARE));
    assert_eq!(DrumMachineNode::pad_for_note(40), Some(PAD_IDX_SNARE));
    assert_eq!(DrumMachineNode::pad_for_note(60), Some(PAD_IDX_TOM_1));
    assert_eq!(DrumMachineNode::pad_for_note(61), Some(PAD_IDX_TOM_2));
    assert_eq!(DrumMachineNode::pad_for_note(45), Some(PAD_IDX_TOM_3));
    assert_eq!(DrumMachineNode::pad_for_note(70), Some(PAD_IDX_CLOSED_HAT));
    assert_ne!(
        DrumMachineNode::pad_for_note(60),
        DrumMachineNode::pad_for_note(45),
        "High conga (.perc=60) and low conga (.tom=45) must route to distinct pads"
    );
}

// --- 2. PadParams::default() / DrumMachineState::default() ---

#[test]
fn test_pad_params_default_values() {
    let p = PadParams::default();
    assert_eq!(p.gain, 1.0);
    assert_eq!(p.pan, 0.0);
    assert_eq!(p.pitch, 0.5);
    assert_eq!(p.decay, 0.5);
    assert_eq!(p.tone, 0.5);
    assert_eq!(p.noise, 0.5);
    assert_eq!(p.comp, 0.0);
    assert_eq!(p.snap, 0.0);
    assert_eq!(p.fine, 0.5);
    assert_eq!(p.choke, 0.0);
    assert_eq!(p.model, 0.0);
    assert_eq!(p.slice_start, 0.0);
    assert_eq!(p.slice_len, 1.0);
}

#[test]
fn test_drum_machine_state_default_uses_default_pads() {
    let state = DrumMachineState::default();
    let node = DrumMachineNode::new();
    assert_eq!(state.master_tune, 0.5);
    assert_eq!(state.pads.len(), DRUM_PAD_COUNT);

    // Each pad's model, pitch, and decay should match DEFAULT_PADS across state and node.
    for (i, pad) in state.pads.iter().enumerate() {
        let expected = &crate::dsp::DEFAULT_PADS[i];
        assert_eq!(
            pad.model, expected.model as u8 as f32,
            "pad {i} model mismatch"
        );
        assert_eq!(pad.pitch, expected.pitch, "pad {i} pitch mismatch");
        assert_eq!(pad.decay, expected.decay, "pad {i} decay mismatch");
        assert_eq!(
            node.pad_decays[i], expected.decay,
            "node pad {i} decay mismatch"
        );
    }
}

// --- 3. Serde round-trip ---

#[test]
fn test_pad_params_serde_round_trip() {
    let original = PadParams {
        gain: 0.65,
        pan: -0.4,
        pitch: 0.7,
        decay: 0.3,
        tone: 0.9,
        noise: 0.1,
        comp: 0.5,
        snap: 0.2,
        fine: 0.8,
        choke: 1.0,
        model: 3.0,
        slice_start: 0.25,
        slice_len: 0.75,
    };
    let json = serde_json::to_string(&original).expect("serialize PadParams");
    let restored: PadParams = serde_json::from_str(&json).expect("deserialize PadParams");

    assert_eq!(restored.gain, original.gain);
    assert_eq!(restored.pan, original.pan);
    assert_eq!(restored.pitch, original.pitch);
    assert_eq!(restored.decay, original.decay);
    assert_eq!(restored.tone, original.tone);
    assert_eq!(restored.noise, original.noise);
    assert_eq!(restored.comp, original.comp);
    assert_eq!(restored.snap, original.snap);
    assert_eq!(restored.fine, original.fine);
    assert_eq!(restored.choke, original.choke);
    assert_eq!(restored.model, original.model);
    assert_eq!(restored.slice_start, original.slice_start);
    assert_eq!(restored.slice_len, original.slice_len);
}

#[test]
fn test_drum_machine_state_serde_round_trip() {
    let state = {
        let mut s = DrumMachineState {
            master_tune: 0.7,
            ..Default::default()
        };
        s.pads[0].pitch = 0.9;
        s.pads[1].decay = 0.1;
        s
    };

    let json = serde_json::to_string(&state).expect("serialize DrumMachineState");
    let restored: DrumMachineState =
        serde_json::from_str(&json).expect("deserialize DrumMachineState");

    assert_eq!(restored.master_tune, 0.7);
    assert_eq!(restored.pads[0].pitch, 0.9);
    assert_eq!(restored.pads[1].decay, 0.1);
}

// --- 4. set_parameter_impl / get_parameter_impl ---

#[test]
fn test_set_and_get_master_tune() {
    let mut node = DrumMachineNode::new();
    node.set_parameter_impl("master_tune", DataValue::Control(0.75));

    let val = node.get_parameter_impl("master_tune");
    assert_eq!(val.and_then(|v| v.as_control()), Some(0.75));
}

#[test]
fn test_set_and_get_pad_parameters() {
    let mut node = DrumMachineNode::new();
    let pad_idx = 3;
    let params: &[(&str, f32)] = &[
        ("pitch", 0.1),
        ("decay", 0.2),
        ("tone", 0.3),
        ("noise", 0.4),
        ("comp", 0.5),
        ("snap", 0.6),
        ("fine", 0.7),
        ("choke", 0.8),
        ("model", 2.0),
        ("slice_start", 0.15),
        ("slice_len", 0.85),
    ];
    for &(param, value) in params {
        let name = alloc::format!("pad{pad_idx}_{param}");
        node.set_parameter_impl(&name, DataValue::Control(value));
        let got = node
            .get_parameter_impl(&name)
            .and_then(|v| v.as_control())
            .expect("parameter should exist");
        assert!(
            (got - value).abs() < f32::EPSILON,
            "{name}: expected {value}, got {got}"
        );
    }
}

#[test]
fn test_get_parameter_unknown_returns_none() {
    let node = DrumMachineNode::new();
    assert!(node.get_parameter_impl("nonexistent").is_none());
    assert!(node.get_parameter_impl("pad0_bogus").is_none());
    // Out-of-range pad index
    assert!(node.get_parameter_impl("pad99_pitch").is_none());
}

#[test]
fn test_set_parameter_with_non_control_is_no_op() {
    let mut node = DrumMachineNode::new();
    let original = node
        .get_parameter_impl("master_tune")
        .and_then(|v| v.as_control())
        .unwrap();
    // DataValue::None has no as_control(), so set_parameter_impl should be a no-op.
    node.set_parameter_impl("master_tune", DataValue::None);
    let after = node
        .get_parameter_impl("master_tune")
        .and_then(|v| v.as_control())
        .unwrap();
    assert_eq!(original, after);
}

// --- 5. trigger_note() voice creation ---

#[test]
fn test_trigger_note_creates_synth_voice() {
    let mut node = DrumMachineNode::new();
    assert_eq!(node.active_voices_impl(), 0);

    node.trigger_note(NOTE_KICK, 1.0, 0);
    assert_eq!(node.active_voices_impl(), 1);

    node.trigger_note(NOTE_SNARE, 0.8, 0);
    assert_eq!(node.active_voices_impl(), 2);
}

#[test]
fn test_hard_stop_clears_all_voices() {
    let mut node = DrumMachineNode::new();
    node.trigger_note(NOTE_KICK, 1.0, 0);
    node.trigger_note(NOTE_SNARE, 0.8, 0);
    assert_eq!(node.active_voices_impl(), 2);

    node.handle_message_impl(crate::graph::GraphMessage::HardStop);

    assert_eq!(node.active_voices_impl(), 0);
    assert_eq!(node.pending_midi.len(), 0);
}

#[test]
fn test_trigger_note_unmapped_note_no_voice() {
    let mut node = DrumMachineNode::new();
    // Note 0 is unmapped, should not create a voice.
    node.trigger_note(0, 1.0, 0);
    assert_eq!(node.active_voices_impl(), 0);
}

#[test]
fn test_trigger_note_with_sample_creates_active_sample() {
    let mut node = DrumMachineNode::new();
    let sample_data = alloc::sync::Arc::new(alloc::vec![0.5f32; 1000]);
    node.samples.insert(NOTE_KICK, sample_data);

    node.trigger_note(NOTE_KICK, 1.0, 0);
    // Should appear in active_samples, not voices.
    assert_eq!(node.voices.len(), 0);
    assert_eq!(node.active_samples.len(), 1);
    assert_eq!(node.active_samples[0].note, NOTE_KICK);
    assert_eq!(node.active_samples[0].velocity, 1.0);
    assert_eq!(node.active_voices_impl(), 1);
}

// --- 6. Choke groups ---

#[test]
fn test_choke_group_fades_voices_in_same_group() {
    let mut node = DrumMachineNode::new();
    // Assign closed hat and open hat to choke group 1.
    node.pad_chokes[PAD_IDX_CLOSED_HAT] = 1.0;
    node.pad_chokes[PAD_IDX_OPEN_HAT] = 1.0;

    // Trigger open hat.
    node.trigger_note(NOTE_OPEN_HAT, 1.0, 0);
    assert_eq!(node.voices.len(), 1);

    // Trigger closed hat — the open hat must be choked with a fast fade, not cut mid-sample.
    node.trigger_note(NOTE_CLOSED_HAT_1, 1.0, 0);
    assert_eq!(
        node.voices.len(),
        2,
        "choked voice keeps sounding during its fade-out"
    );
    let (open_hat, _, open_note, _) = &mut node.voices[0];
    assert_eq!(*open_note, NOTE_OPEN_HAT);
    assert_eq!(
        open_hat.amp_env().state,
        crate::dsp::envelope::EnvelopeState::Release,
        "choke must put the open hat into its fast release"
    );
    assert_ne!(
        node.voices[1].0.amp_env().state,
        crate::dsp::envelope::EnvelopeState::Release,
        "the choking closed hat itself must not be released"
    );

    // The fade is FAST_RELEASE_TIME (10 ms); after 20 ms of processing the open hat is idle
    // and the second half of that window is silent.
    let sample_rate = crate::constants::DEFAULT_SAMPLE_RATE;
    let fade_frames = (sample_rate * 2.0 * crate::constants::FAST_RELEASE_TIME) as usize;
    let (open_hat, _, _, _) = &mut node.voices[0];
    let mut tail_peak = 0.0_f32;
    for frame in 0..fade_frames {
        let sample = open_hat.process(0.5, 0.5, 1.0, 1.0, 0.0, 0.5);
        if frame >= fade_frames / 2 {
            tail_peak = tail_peak.max(sample.abs());
        }
    }
    assert!(
        tail_peak < 1e-3,
        "choked open hat tail must fade to silence, got peak {tail_peak}"
    );
    assert!(
        open_hat.is_idle(),
        "choked open hat must finish within twice the fast release time"
    );
}

#[test]
fn test_choke_group_zero_does_not_choke() {
    let mut node = DrumMachineNode::new();
    // Default choke is 0, so multiple voices should coexist.
    node.trigger_note(NOTE_KICK, 1.0, 0);
    node.trigger_note(NOTE_SNARE, 1.0, 0);
    assert_eq!(node.voices.len(), 2);
}

// --- 7. Multi-note triggering ---

#[test]
fn test_trigger_multiple_notes_creates_multiple_voices() {
    let mut node = DrumMachineNode::new();
    node.trigger_note(NOTE_KICK, 1.0, 0);
    node.trigger_note(NOTE_SNARE, 0.8, 0);
    assert_eq!(node.voices.len(), 2);
    assert_eq!(node.active_voices_impl(), 2);
}

#[test]
fn test_trigger_note_with_delay_frames() {
    let mut node = DrumMachineNode::new();
    node.trigger_note(NOTE_KICK, 1.0, 64);
    assert_eq!(node.voices.len(), 1);
    assert_eq!(node.voices[0].1, 64);
}

// --- 8. DrumMachineNode::new / Default / set_sample_rate ---

#[test]
fn test_new_returns_default_state() {
    let node = DrumMachineNode::new();
    assert_eq!(node.sample_rate, 44100.0);
    assert_eq!(node.master_tune, 0.5);
    assert_eq!(node.voices.len(), 0);
    assert_eq!(node.active_samples.len(), 0);
}

#[test]
fn test_set_sample_rate_updates_rate() {
    let mut node = DrumMachineNode::new();
    node.set_sample_rate(96000.0);
    assert_eq!(node.sample_rate, 96000.0);
}

#[test]
fn test_activate_impl_sets_sample_rate() {
    let mut node = DrumMachineNode::new();
    node.activate_impl(48000.0, 512);
    assert_eq!(node.sample_rate, 48000.0);
}

// --- 9. latency / poll_status ---

#[test]
fn test_latency_is_zero() {
    let node = DrumMachineNode::new();
    assert_eq!(node.latency_samples_impl(), 0);
}

#[test]
fn test_poll_status_returns_none() {
    let mut node = DrumMachineNode::new();
    assert!(node.poll_status_impl().is_none());
}

#[test]
fn test_drum_machine_velocity_scaling() {
    let mut node_quiet = DrumMachineNode::new();
    let mut node_loud = DrumMachineNode::new();

    node_quiet.trigger_note(NOTE_KICK, 0.2, 0);
    node_loud.trigger_note(NOTE_KICK, 1.0, 0);

    assert_eq!(node_quiet.voices.len(), 1);
    assert_eq!(node_loud.voices.len(), 1);

    let expected_quiet = node_quiet.pad_articulations[PAD_IDX_KICK]
        .evaluate_velocity(0.2)
        .amp_gain;
    assert!((node_quiet.voices[0].3 - expected_quiet).abs() < 1e-6);
    assert_eq!(node_loud.voices[0].3, 1.0);
}

#[test]
fn test_drum_machine_subblock_timing_and_sample_articulation() {
    use crate::{
        buffer_pool::PooledBuffer,
        events::{MidiEvent, TimedMidiEvent},
        graph::{AudioBufferPool, DataValue, NodeId, ProcessContext, Transport, node::GraphNode},
        modules::drum_machine::sample_articulation::{DrumSampleLayer, RoundRobinMode},
    };

    crate::buffer_pool::set_allow_pool_expansion(true);
    let mut node = DrumMachineNode::new();
    let mut pool = AudioBufferPool::new();
    let mut inputs = node.create_input_batch(&mut pool);
    inputs.0 = PooledBuffer::new(alloc::vec![DataValue::Midi(PooledBuffer::new(
        alloc::vec![TimedMidiEvent {
            timing: 37,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: NOTE_KICK,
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

    let out_batch = node.process_buffer(inputs, 128, &mut pool, &ctx);
    let Some(DataValue::Audio(out_buf)) = out_batch.get(0) else {
        panic!("Expected audio output from DrumMachineNode");
    };
    let raw = out_buf.as_raw();
    for f in 0..37 {
        assert_eq!(
            raw[f * 2],
            0.0,
            "DrumMachine frame {f} before NoteOn@37 must be 0.0"
        );
    }
    let energy_after: f32 = (37..128).map(|f| raw[f * 2].abs()).sum();
    assert!(
        energy_after > 0.1,
        "DrumMachine must produce signal starting at frame 37, got {energy_after}"
    );
    out_batch.return_to_pool(&mut pool);
    crate::buffer_pool::set_allow_pool_expansion(false);

    // Verify DrumPadArticulation round-robin and velocity crossfade on DrumMachineNode
    let mut rr_node = DrumMachineNode::new();
    rr_node.pad_articulations[PAD_IDX_KICK].rr_mode = RoundRobinMode::Cycle;
    for rr_pos in 0..3u8 {
        rr_node.pad_articulations[PAD_IDX_KICK]
            .layers
            .push(DrumSampleLayer {
                samples: alloc::sync::Arc::new(alloc::vec![(rr_pos + 1) as f32 * 0.2; 64]),
                mip_map: None,
                vel_low: 1,
                vel_high: 127,
                vel_xfade_low: 0,
                vel_xfade_high: 0,
                rr_group: 0,
                seq_position: rr_pos,
                seq_length: 3,
                gain: 1.0,
                tune_semitones: 0.0,
            });
    }

    for expected in [0u8, 1, 2, 0, 1, 2] {
        rr_node.active_samples.clear();
        rr_node.trigger_note(NOTE_KICK, 0.8, 0);
        assert_eq!(rr_node.active_samples.len(), 1);
        let selected_layer_idx = rr_node.active_samples[0].layer_idx;
        assert_eq!(
            selected_layer_idx,
            Some(expected as usize),
            "Expected RR layer index {expected}, got {selected_layer_idx:?}"
        );
    }
}

/// Regression: `spread` used to be a second spelling of `pan`, so `#clap, spread: 0.85` hard-panned
/// the clap to 0.67 instead of narrowing the kit; and an explicit `pan:` stacked on the hidden
/// per-pad kit position (open hat `pan: 0.2` landed at 0.52, an 8 dB L/R imbalance).
#[test]
fn spread_scales_kit_pad_positions_independently_of_pan() {
    const OPEN_HAT_KIT_POSITION: f32 = 0.32;
    const EXPLICIT_PAN: f32 = 0.2;
    let mut node = DrumMachineNode::new();
    node.set_parameter_impl("pan", DataValue::Control(EXPLICIT_PAN));
    node.set_parameter_impl("spread", DataValue::Control(0.0));
    assert_eq!(
        node.get_parameter_impl("pan").and_then(|v| v.as_control()),
        Some(EXPLICIT_PAN),
        "setting spread must not overwrite pan"
    );
    assert_eq!(
        node.get_parameter_impl("spread")
            .and_then(|v| v.as_control()),
        Some(0.0)
    );
    let centred = pad_stereo_position(PAD_IDX_OPEN_HAT, node.pan, node.spread);
    assert!(
        (centred - EXPLICIT_PAN).abs() < f32::EPSILON,
        "spread 0 → exactly pan, got {centred}"
    );

    let default_kit = pad_stereo_position(PAD_IDX_OPEN_HAT, 0.0, DEFAULT_KIT_SPREAD);
    assert!((default_kit - OPEN_HAT_KIT_POSITION).abs() < f32::EPSILON);

    let narrowed = pad_stereo_position(PAD_IDX_CLAP, 0.0, 0.85);
    assert!(
        narrowed.abs() < 0.2,
        "clap with spread 0.85 must stay near centre, got {narrowed}"
    );
}

#[test]
fn test_pitched_sample_playback_continuity_across_blocks_and_future_midi() {
    use crate::{
        buffer_pool::PooledBuffer,
        events::{MidiEvent, TimedMidiEvent},
        graph::{AudioBufferPool, DataValue, ProcessContext, node::GraphNode},
    };

    let _guard = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(48000.0, 1, 0);

    // 1. Verify pitched sample playback continuity at rate = 2.0 (+12 st) and rate = 0.5 (-12 st)
    let ramp: Vec<f32> = (0..256).map(|i| (i as f32) / 256.0).collect();
    for (pad_pitch, expected_rate) in [(1.0f32, 2.0f32), (0.0f32, 0.5f32)] {
        let mut node = DrumMachineNode::new();
        node.samples
            .insert(NOTE_KICK, alloc::sync::Arc::new(ramp.clone()));
        node.pad_pitches[PAD_IDX_KICK] = pad_pitch;
        node.pad_articulations[PAD_IDX_KICK]
            .velocity_matrix
            .vel_to_amp = 0.0;
        node.pad_articulations[PAD_IDX_KICK]
            .velocity_matrix
            .vel_to_cutoff_st = 0.0;
        node.trigger_note(NOTE_KICK, 1.0, 0);

        let mut rendered = Vec::with_capacity(64);
        for _ in 0..2 {
            let inputs = node.create_input_batch(&mut pool);
            let out_batch = node.process_buffer(inputs, 32, &mut pool, &ctx);
            let Some(DataValue::Audio(out_buf)) = out_batch.get(0) else {
                panic!("Expected audio output");
            };
            rendered.extend_from_slice(out_buf.as_raw());
            out_batch.return_to_pool(&mut pool);
        }

        for (frame, &actual) in rendered.iter().enumerate().take(54).skip(8) {
            let expected = (frame as f32) * expected_rate / 256.0;
            assert!(
                (actual - expected).abs() < 2e-3,
                "rate={expected_rate} frame {frame}: expected {expected}, got {actual}"
            );
        }
        let step_before = rendered[31] - rendered[30];
        let step_across = rendered[32] - rendered[31];
        assert!(
            (step_across - step_before).abs() < 5e-4,
            "rate={expected_rate} block boundary step mismatch: before={step_before}, across={step_across}"
        );
    }

    // 2. Verify future TimedMidiEvent (timing = 64 in a 32-frame block) triggers on block 2
    let mut node = DrumMachineNode::new();
    let mut inputs = node.create_input_batch(&mut pool);
    inputs.0 = PooledBuffer::new(alloc::vec![DataValue::Midi(PooledBuffer::new(
        alloc::vec![TimedMidiEvent {
            timing: 64,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: NOTE_KICK,
                velocity: 1.0,
            },
        }]
    ))]);

    for block_idx in 0..3 {
        let batch_in = if block_idx == 0 {
            core::mem::replace(&mut inputs, node.create_input_batch(&mut pool))
        } else {
            node.create_input_batch(&mut pool)
        };
        let out_batch = node.process_buffer(batch_in, 32, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out_batch.get(0) else {
            panic!("Expected audio output");
        };
        let energy: f32 = out_buf.as_raw().iter().map(|s| s.abs()).sum();
        if block_idx < 2 {
            assert_eq!(
                energy, 0.0,
                "Block {block_idx} before timing=64 must be silent, got {energy}"
            );
        } else {
            assert!(
                energy > 0.1,
                "Block 2 (frames 64..96) must trigger the future NoteOn, got energy {energy}"
            );
        }
        out_batch.return_to_pool(&mut pool);
    }
    inputs.return_to_pool(&mut pool);

    // 3. Verify extra_parameters_impl "type" enum aligns with DrumModel::from_f32 (0..=13)
    let extra = node.extra_parameters_impl();
    let type_param = extra
        .iter()
        .find(|p| p.name == "type")
        .expect("type parameter must exist");
    assert_eq!(type_param.max, 13.0);
    assert_eq!(
        type_param.enum_labels.as_deref(),
        Some(
            [
                "kick",
                "snare",
                "hat_closed",
                "hat_open",
                "clap",
                "crash",
                "ride",
                "cowbell",
                "tom",
                "conga",
                "bongo",
                "shaker",
                "guiro",
                "tambourine"
            ]
            .map(alloc::string::String::from)
            .as_slice()
        )
    );

    crate::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_gm_drum_notes_53_and_55_trigger_pads_14_and_15() {
    let mut node = DrumMachineNode::new();
    node.trigger_note(NOTE_RIDE_BELL, 0.9, 0);
    assert_eq!(node.active_voices_impl(), 1);
    node.trigger_note(NOTE_SPLASH, 0.85, 0);
    assert_eq!(node.active_voices_impl(), 2);
}

#[test]
fn test_drum_machine_sample_choke_and_overload_voice_shedding_stay_click_free() {
    const CHOKE_CYCLES: usize = 64;
    use crate::graph::node::GraphNode;
    crate::buffer_pool::set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let transport = crate::graph::Transport::default();

    // 1. Sample-backed Open Hat -> Closed Hat choke across 64 consecutive cycles
    let mut sample_node = DrumMachineNode::new();
    sample_node.activate_impl(44_100.0, 256);
    sample_node.set_parameter_impl("spread", DataValue::Control(0.0));
    sample_node.set_parameter_impl("pad2_choke", DataValue::Control(1.0));
    sample_node.set_parameter_impl("pad3_choke", DataValue::Control(1.0));
    let open_hat_pcm: Vec<f32> = (0..4096)
        .map(|i| ((i as f32) / 64.0).min(1.0) * 0.8)
        .collect();
    sample_node.handle_message_impl(crate::graph::GraphMessage::LoadSample {
        note: NOTE_OPEN_HAT,
        data: alloc::sync::Arc::new(open_hat_pcm),
        sample_rate: Some(44_100.0),
        channels: Some(1),
        note_range: None,
        velocity_range: None,
        base_bpm: None,
        layer: 0,
    });
    sample_node.handle_message_impl(crate::graph::GraphMessage::LoadSample {
        note: NOTE_CLOSED_HAT_1,
        data: alloc::sync::Arc::new(vec![0.0f32; 4096]),
        sample_rate: Some(44_100.0),
        channels: Some(1),
        note_range: None,
        velocity_range: None,
        base_bpm: None,
        layer: 0,
    });

    let ctx_normal = ProcessContext {
        budget_start_time: None,
        sample_rate: 44_100.0,
        transport: &transport,
        delta_time: 256.0 / 44_100.0,
        channels: 2,
        node_id: crate::graph::NodeId::default(),
        precision: crate::graph::context::ProcessingPrecision::F32,
        status_queue: None,
        ipc_status_queue: None,
        auto_bypass_active: false,
        budget_micros: u64::MAX,
        hardware_input: None,
        realtime_safety_checks: true,
        param_slices: &crate::graph::context::EMPTY_PARAM_SLICES,
        parameters: &[],
        parameter_registry: &[],
        visualizer_config: crate::graph::context::VisualizerConfig::default(),
        subsystem_mask: crate::graph::RenderSubsystemMask::LIVE_ALL,
        active_take: None,
    };

    let mut max_sample_choke_delta = 0.0f32;
    let mut prev_sample_l = 0.0f32;
    for cycle in 0..CHOKE_CYCLES {
        sample_node.handle_midi_event_impl(crate::events::TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 9,
                note: NOTE_OPEN_HAT,
                velocity: 1.0,
            },
        });
        let out0 = sample_node.process_buffer(pool.get_data_batch(1), 256, &mut pool, &ctx_normal);
        let raw0 = out0
            .get(0)
            .and_then(DataValue::as_audio)
            .expect("audio")
            .as_raw();
        if cycle > 0 {
            for frame in 0..256 {
                let l = raw0[frame * 2];
                max_sample_choke_delta = max_sample_choke_delta.max((l - prev_sample_l).abs());
                prev_sample_l = l;
            }
        } else {
            prev_sample_l = raw0[255 * 2];
        }
        assert!(
            raw0[255 * 2] > 0.5,
            "Cycle {cycle}: Open hat sample should be sustaining > 0.5, got {}",
            raw0[255 * 2]
        );
        out0.return_to_pool(&mut pool);

        sample_node.handle_midi_event_impl(crate::events::TimedMidiEvent {
            timing: 16,
            event: MidiEvent::NoteOn {
                channel: 9,
                note: NOTE_CLOSED_HAT_1,
                velocity: 1.0,
            },
        });
        for _ in 0..2 {
            let out_choke =
                sample_node.process_buffer(pool.get_data_batch(1), 256, &mut pool, &ctx_normal);
            let raw_choke = out_choke
                .get(0)
                .and_then(DataValue::as_audio)
                .expect("audio")
                .as_raw();
            for frame in 0..256 {
                let l = raw_choke[frame * 2];
                max_sample_choke_delta = max_sample_choke_delta.max((l - prev_sample_l).abs());
                prev_sample_l = l;
            }
            out_choke.return_to_pool(&mut pool);
        }
    }
    assert!(
        max_sample_choke_delta < 0.05,
        "Sample-backed drum choke across {CHOKE_CYCLES} cycles must fade smoothly without hard-cut click: max_delta={max_sample_choke_delta:.4}"
    );

    // 2. Synthesized Open Hat -> Closed Hat choke across 64 consecutive cycles:
    //    verifies both exact choke-instant continuity (<0.02 step vs unchoked reference)
    //    and full-waveform groovebox-level max_delta (<0.30 at mix gain 0.55).
    let mut hat_choke_dm = DrumMachineNode::new();
    let mut hat_ref_dm = DrumMachineNode::new();
    for dm in [&mut hat_choke_dm, &mut hat_ref_dm] {
        dm.activate_impl(44_100.0, 256);
        dm.set_parameter_impl("gain", DataValue::Control(0.55));
        dm.set_parameter_impl("pad2_choke", DataValue::Control(1.0));
        dm.set_parameter_impl("pad3_choke", DataValue::Control(1.0));
    }
    let mut max_hat_choke_delta = 0.0f32;
    let mut max_choke_instant_step = 0.0f32;
    let mut prev_hat_lr = [0.0f32; 2];
    for cycle in 0..CHOKE_CYCLES {
        let choke_frame = cycle % 64;
        for sub_blk in 0..8usize {
            if sub_blk == 0 {
                for dm in [&mut hat_choke_dm, &mut hat_ref_dm] {
                    dm.handle_midi_event_impl(crate::events::TimedMidiEvent {
                        timing: 0,
                        event: MidiEvent::NoteOn {
                            channel: 9,
                            note: NOTE_OPEN_HAT,
                            velocity: 0.9,
                        },
                    });
                }
            } else if sub_blk == 3 {
                hat_choke_dm.handle_midi_event_impl(crate::events::TimedMidiEvent {
                    timing: choke_frame as u32,
                    event: MidiEvent::NoteOn {
                        channel: 9,
                        note: NOTE_CLOSED_HAT_1,
                        velocity: 0.9,
                    },
                });
                // Advance hat_ref_dm PRNG identically without choking Open Hat
                hat_ref_dm.advance_rng_for_skipped_note(NOTE_CLOSED_HAT_1, 0.9);
            }
            let out_hat =
                hat_choke_dm.process_buffer(pool.get_data_batch(1), 256, &mut pool, &ctx_normal);
            let out_ref =
                hat_ref_dm.process_buffer(pool.get_data_batch(1), 256, &mut pool, &ctx_normal);
            let raw_hat = out_hat
                .get(0)
                .and_then(DataValue::as_audio)
                .expect("audio")
                .as_raw();
            let raw_ref = out_ref
                .get(0)
                .and_then(DataValue::as_audio)
                .expect("audio")
                .as_raw();
            if sub_blk == 3 {
                for ch in 0..2 {
                    let step =
                        (raw_hat[choke_frame * 2 + ch] - raw_ref[choke_frame * 2 + ch]).abs();
                    max_choke_instant_step = max_choke_instant_step.max(step);
                }
            }
            for frame in 0..256 {
                for ch in 0..2 {
                    let s = raw_hat[frame * 2 + ch];
                    max_hat_choke_delta = max_hat_choke_delta.max((s - prev_hat_lr[ch]).abs());
                    prev_hat_lr[ch] = s;
                }
            }
            out_hat.return_to_pool(&mut pool);
            out_ref.return_to_pool(&mut pool);
        }
    }
    assert!(
        max_choke_instant_step < 0.02,
        "Exact choke-instant step vs unchoked Open-Hat must be <0.02 across {CHOKE_CYCLES} cycles: step={max_choke_instant_step:.5}"
    );
    assert!(
        max_hat_choke_delta < 0.30,
        "Synthesized Open-Hat -> Closed-Hat choke across {CHOKE_CYCLES} cycles must stay click-free (<0.30): max_delta={max_hat_choke_delta:.4}"
    );

    // 3. Synthesized 6-voice DrumMachine entering budget_exceeded() overload
    let make_six_voice_dm = |pool: &mut AudioBufferPool| {
        let mut dm = DrumMachineNode::new();
        dm.activate_impl(44_100.0, 256);
        dm.set_parameter_impl("spread", DataValue::Control(0.0));
        for &note in &[
            NOTE_KICK, NOTE_TOM_1, NOTE_TOM_2, NOTE_TOM_3, NOTE_TOM_4, NOTE_TOM_5,
        ] {
            dm.handle_midi_event_impl(crate::events::TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOn {
                    channel: 9,
                    note,
                    velocity: 1.0,
                },
            });
        }
        let pre = dm.process_buffer(pool.get_data_batch(1), 64, pool, &ctx_normal);
        pre.return_to_pool(pool);
        assert_eq!(dm.active_voices_impl(), 6);
        dm
    };
    let mut continuous_ref = make_six_voice_dm(&mut pool);
    let mut synth_dm = make_six_voice_dm(&mut pool);

    let ref_out =
        continuous_ref.process_buffer(pool.get_data_batch(1), 256, &mut pool, &ctx_normal);
    let ref_sample0 = ref_out
        .get(0)
        .and_then(DataValue::as_audio)
        .expect("audio")
        .as_raw()[0];
    ref_out.return_to_pool(&mut pool);

    let mut ctx_overload = ctx_normal;
    ctx_overload.auto_bypass_active = true;
    let post = synth_dm.process_buffer(pool.get_data_batch(1), 256, &mut pool, &ctx_overload);
    let post_sample0 = post
        .get(0)
        .and_then(DataValue::as_audio)
        .expect("audio")
        .as_raw()[0];
    post.return_to_pool(&mut pool);
    let step_discontinuity = (post_sample0 - ref_sample0).abs();
    assert!(
        step_discontinuity < 0.01,
        "Overload voice shedding in DrumMachineNode must fast-fade excess voices with zero step jump: step_discontinuity={step_discontinuity:.5}"
    );
    let post2 = synth_dm.process_buffer(pool.get_data_batch(1), 256, &mut pool, &ctx_overload);
    post2.return_to_pool(&mut pool);
    assert!(
        synth_dm.active_voices_impl() <= 4,
        "Excess voices must finish 10 ms fast choke within two 256-frame blocks, active={}",
        synth_dm.active_voices_impl()
    );
}

#[test]
fn test_per_pad_prng_isolation_and_reset_determinism() {
    const SR_HZ: f32 = 48_000.0;
    const BLOCK_FRAMES: usize = 256;
    const STEREO_CH: usize = 2;
    const HAT_PAD_OUT_IDX: usize = 1 + PAD_IDX_CLOSED_HAT;
    const HIT_VEL: f32 = 0.9;
    use crate::{
        events::{MidiEvent, TimedMidiEvent},
        graph::{AudioBufferPool, ProcessContext, node::GraphNode},
    };

    let _guard = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(SR_HZ, STEREO_CH, 0);

    let render_hat_pad = |dm: &mut DrumMachineNode, pool: &mut AudioBufferPool| -> Vec<f32> {
        dm.handle_midi_event_impl(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 9,
                note: NOTE_CLOSED_HAT_1,
                velocity: HIT_VEL,
            },
        });
        let out = dm.process_buffer(pool.get_data_batch(1), BLOCK_FRAMES, pool, &ctx);
        let Some(DataValue::Audio(pad_buf)) = out.get(HAT_PAD_OUT_IDX) else {
            panic!("Expected closed-hat pad output buffer");
        };
        let samples = pad_buf.as_raw().to_vec();
        out.return_to_pool(pool);
        samples
    };

    let mut solo_hat = DrumMachineNode::new();
    solo_hat.activate_impl(f64::from(SR_HZ), BLOCK_FRAMES);
    let hat_hit_1 = render_hat_pad(&mut solo_hat, &mut pool);
    let hat_hit_2 = render_hat_pad(&mut solo_hat, &mut pool);

    solo_hat.reset_impl();
    let hat_after_reset = render_hat_pad(&mut solo_hat, &mut pool);
    assert_eq!(
        hat_hit_1, hat_after_reset,
        "reset_impl must deterministically restore per-pad PRNG state"
    );

    let mut multi_pad = DrumMachineNode::new();
    multi_pad.activate_impl(f64::from(SR_HZ), BLOCK_FRAMES);
    for &sib_note in &[NOTE_COWBELL, NOTE_KICK, NOTE_TOM_1, NOTE_SNARE] {
        multi_pad.trigger_note(sib_note, HIT_VEL, 0);
    }
    let hat_with_siblings_1 = render_hat_pad(&mut multi_pad, &mut pool);
    multi_pad.advance_rng_for_skipped_note(NOTE_COWBELL, HIT_VEL);
    let hat_with_siblings_2 = render_hat_pad(&mut multi_pad, &mut pool);

    assert_eq!(
        hat_hit_1, hat_with_siblings_1,
        "Triggering sibling pads (cowbell/kick/tom_1/snare) must have 0-ULP bleed onto closed-hat PRNG"
    );
    assert_eq!(
        hat_hit_2, hat_with_siblings_2,
        "Skipping cowbell PRNG must not perturb subsequent closed-hat PRNG sequence"
    );
    crate::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_r17_f01_rapid_retrigger_preserves_fade_phase_and_caps_voice_capacity() {
    use crate::graph::node::GraphNode;

    const SR_HZ: f32 = 48_000.0;
    const SUB_10MS_FRAMES: usize = 64;
    const STORM_TRIGGERS: usize = 128;

    let _guard = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(SR_HZ, 2, 0);

    let mut dm = DrumMachineNode::new();
    dm.activate_impl(f64::from(SR_HZ), SUB_10MS_FRAMES);
    let init_voice_cap = dm.voices.capacity();
    assert_eq!(init_voice_cap, MAX_DRUM_VOICE_SLOTS);

    for i in 0..STORM_TRIGGERS {
        let note = if i % 2 == 0 {
            NOTE_CLOSED_HAT_1
        } else {
            NOTE_KICK
        };
        dm.trigger_note(note, 0.9, 0);
        assert!(
            dm.voices.len() <= MAX_DRUM_VOICE_SLOTS,
            "voices.len() {} exceeded MAX_DRUM_VOICE_SLOTS",
            dm.voices.len()
        );
        assert_eq!(
            dm.voices.capacity(),
            init_voice_cap,
            "DrumMachineNode::voices reallocated on RT path"
        );
        let out = dm.process_buffer(pool.get_data_batch(1), SUB_10MS_FRAMES, &mut pool, &ctx);
        out.return_to_pool(&mut pool);
    }
    crate::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_r17_f04_drum_machine_state_gain_pan_spread_and_nan_sanitization() {
    use crate::data_model::NodeState;

    let mut state = DrumMachineState::default();
    state.set_parameter("gain", DataValue::Control(0.45));
    state.set_parameter("pan", DataValue::Control(-0.25));
    state.set_parameter("spread", DataValue::Control(1.35));
    assert_eq!(
        state.get_parameter("vol").and_then(|v| v.as_control()),
        Some(0.45)
    );
    assert_eq!(
        state.get_parameter("pan").and_then(|v| v.as_control()),
        Some(-0.25)
    );
    assert_eq!(
        state.get_parameter("spread").and_then(|v| v.as_control()),
        Some(1.35)
    );

    let bad_state = DrumMachineState {
        master_tune: f32::NAN,
        gain: f32::NAN,
        pan: f32::INFINITY,
        spread: f32::NEG_INFINITY,
        analog_drift: f32::NAN,
        seed: f32::NAN,
        pads: core::array::from_fn(|_| PadParams {
            gain: f32::NAN,
            pan: f32::INFINITY,
            pitch: f32::NAN,
            decay: f32::INFINITY,
            tone: f32::NEG_INFINITY,
            noise: f32::NAN,
            comp: f32::INFINITY,
            snap: f32::NAN,
            fine: f32::NAN,
            choke: f32::NAN,
            model: f32::NAN,
            slice_start: f32::NAN,
            slice_len: f32::NAN,
        }),
    };
    let mut dm = DrumMachineNode::new();
    dm.apply_drum_machine_state(&bad_state);
    assert!(dm.master_tune.is_finite());
    assert!(dm.gain.is_finite());
    assert!(dm.pan.is_finite());
    assert!(dm.spread.is_finite());
    assert!(dm.analog_drift.is_finite());
    for i in 0..DRUM_PAD_COUNT {
        assert!(dm.pad_gains[i].is_finite() && dm.pad_pans[i].is_finite());
        assert!(dm.pad_pitches[i].is_finite() && dm.pad_decays[i].is_finite());
        assert!(dm.pad_tones[i].is_finite() && dm.pad_models[i].is_finite());
    }
}
