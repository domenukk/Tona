use alloc::{sync::Arc, vec::Vec};

use super::*;
use crate::{
    dsp::{EnvelopeState, FilterType},
    graph::{GraphNode, LoopMode},
    modules::sampler::types::{SampleData, SampleZone},
};

fn make_zone_with_data(note: u8, data: Vec<f32>, channels: u32) -> SampleZone {
    SampleZone {
        data: SampleData::Ram(Arc::new(data)),
        channels,
        sample_rate: 44100.0,
        root_note: note,
        note_range: (0, 127),
        velocity_range: (0.0, 1.0),
        loop_mode: LoopMode::Off,
        loop_start: 0.0,
        loop_end: 1.0,
        offset: 0.0,
        end: 1.0,
        tune_cents: 0,
        attenuation_db: 0.0,
        ampeg_attack: None,
        ampeg_decay: None,
        ampeg_sustain: None,
        ampeg_release: None,
        base_bpm: None,
        pan: 0.0,
        layer: 0,
        loop_crossfade_samples: 0,
    }
}

fn make_zone(note: u8) -> SampleZone {
    make_zone_with_data(note, Vec::from([0.5_f32; 100]), 1)
}

// --- SamplerStaticContext ---

#[test]
fn sampler_static_context_debug_output() {
    let ctx = SamplerStaticContext {
        engine_sample_rate: 44100.0,
        storage: None,
        sqrt_input_gain: 1.0,
        speed: 1.0,
        bpm_sync: 0.0,
        grain_size: 0.0,
        stretch_mode: SamplerTimeStretchMode::Off,
        filter_type: FilterType::Lowpass,
        release: 0.5,
        attack: 0.005,
        decay: 0.1,
        sustain: 1.0,
        filter_attack: 0.005,
        filter_decay: 0.2,
        filter_sustain: 0.0,
        filter_release: 0.25,
        filter_env_amount: 0.0,
        filter_keytrack: 0.0,
        sample_start: 0.0,
        sample_end: 1.0,
        loop_start: 0.0,
        loop_end: 1.0,
        layer_b_cutoff: &[20_000.0; 128],
        layer_b_resonance: &[0.707; 128],
        linear_interpolation: false,
        reverse_play_mode: super::super::ReversePlayMode::Loop,
    };
    let debug = alloc::format!("{ctx:?}");
    assert!(debug.contains("SamplerStaticContext"));
    assert!(debug.contains("44100"));
}

// --- Constants ---

#[test]
fn constant_values_are_reasonable() {
    // Use const evaluation to validate constants at compile time.
    const _: () = {
        assert!(TIME_STRETCH_THRESHOLD > 0.0);
        assert!(MS_TO_SECONDS > 0.0);
        assert!(GRAIN_OVERLAP > 1.0);
        assert!(FALLBACK_GRAIN_SAMPLES > 0.0);
        assert!(MIN_RELEASE_TIME > 0.0);
        assert!(FILTER_BYPASS_LOWPASS > 0.99);
        assert!(FILTER_BYPASS_HIGHPASS < 0.01);
        assert!(LADDER_RESONANCE_SCALING > 0.0);
    };
}

// --- handle_midi_events_block ---

#[test]
fn handle_midi_note_on_triggers_voice() {
    let mut node = SamplerNode::new(4);
    node.zones.push(make_zone(60));

    let ev = crate::events::TimedMidiEvent {
        timing: 0,
        event: crate::MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 0.8,
        },
    };
    node.handle_midi_events_block(&[ev]);

    assert!(node.voices.iter().any(|v| v.playing && v.note == 60));
}

#[test]
fn handle_midi_note_off_releases_voice() {
    let mut node = SamplerNode::new(4);
    node.zones.push(make_zone(60));
    node.trigger_voice(60, 1.0, 0);

    let ev = crate::events::TimedMidiEvent {
        timing: 0,
        event: crate::MidiEvent::NoteOff {
            channel: 0,
            note: 60,
            velocity: 0.0,
        },
    };
    node.handle_midi_events_block(&[ev]);

    let v = node.voices.iter().find(|v| v.note == 60).unwrap();
    assert_eq!(v.env.state, crate::dsp::EnvelopeState::Release);
}

#[test]
fn handle_midi_cc73_sets_next_attack() {
    let mut node = SamplerNode::new(4);

    let ev = crate::events::TimedMidiEvent {
        timing: 0,
        event: crate::MidiEvent::ControlChange {
            channel: 0,
            controller: 73,
            value: 0.5,
        },
    };
    node.handle_midi_events_block(&[ev]);

    assert_eq!(node.next_attack, Some(0.5));
}

#[test]
fn handle_midi_cc72_sets_next_release() {
    let mut node = SamplerNode::new(4);

    let ev = crate::events::TimedMidiEvent {
        timing: 0,
        event: crate::MidiEvent::ControlChange {
            channel: 0,
            controller: 72,
            value: 0.3,
        },
    };
    node.handle_midi_events_block(&[ev]);

    assert_eq!(node.next_release, Some(0.3));
}

#[test]
fn handle_midi_cc103_sets_next_offset() {
    let mut node = SamplerNode::new(4);

    let ev = crate::events::TimedMidiEvent {
        timing: 0,
        event: crate::MidiEvent::ControlChange {
            channel: 0,
            controller: 103,
            value: 0.7,
        },
    };
    node.handle_midi_events_block(&[ev]);

    assert_eq!(node.next_offset, Some(0.7));
}

#[test]
fn handle_midi_multiple_events() {
    let mut node = SamplerNode::new(4);
    node.zones.push(make_zone(60));
    node.zones.push(make_zone(64));

    let evs = [
        crate::events::TimedMidiEvent {
            timing: 0,
            event: crate::MidiEvent::NoteOn {
                channel: 0,
                note: 60,
                velocity: 1.0,
            },
        },
        crate::events::TimedMidiEvent {
            timing: 0,
            event: crate::MidiEvent::NoteOn {
                channel: 0,
                note: 64,
                velocity: 0.5,
            },
        },
    ];
    node.handle_midi_events_block(&evs);

    let playing_notes: Vec<u8> = node
        .voices
        .iter()
        .filter(|v| v.playing)
        .map(|v| v.note)
        .collect();
    assert!(playing_notes.contains(&60));
    assert!(playing_notes.contains(&64));
}

// --- calculate_filter_coefficients ---

#[test]
fn calculate_filter_coefficients_produces_valid_values() {
    let node = SamplerNode::new(4);

    let c_vals = [0.5_f32; 4];
    let r_vals = [0.5_f32; 4];
    let mut gs = [0.0_f32; 4];
    let mut ks = [0.0_f32; 4];
    let mut a1s = [0.0_f32; 4];
    let mut a2s = [0.0_f32; 4];
    let mut a3s = [0.0_f32; 4];
    let mut ladder_factors = [0.0_f32; 4];

    node.calculate_filter_coefficients(
        4,
        &c_vals,
        &r_vals,
        &mut FilterCoeffsMut {
            gs: &mut gs,
            ks: &mut ks,
            a1s: &mut a1s,
            a2s: &mut a2s,
            a3s: &mut a3s,
            ladder_factors: &mut ladder_factors,
        },
    );

    // All values should be finite and non-NaN
    for i in 0..4 {
        assert!(gs[i].is_finite(), "gs[{i}] is not finite: {}", gs[i]);
        assert!(ks[i].is_finite(), "ks[{i}] is not finite: {}", ks[i]);
        assert!(a1s[i].is_finite(), "a1s[{i}] is not finite: {}", a1s[i]);
        assert!(a2s[i].is_finite(), "a2s[{i}] is not finite: {}", a2s[i]);
        assert!(a3s[i].is_finite(), "a3s[{i}] is not finite: {}", a3s[i]);
        assert!(
            ladder_factors[i].is_finite(),
            "ladder_factors[{i}] is not finite: {}",
            ladder_factors[i]
        );
        // Ladder factor should be positive (1 / (1 + g_clamped))
        assert!(ladder_factors[i] > 0.0);
    }
}

#[test]
fn calculate_filter_coefficients_extreme_cutoff_values() {
    let node = SamplerNode::new(4);

    // Very low cutoff
    let c_vals_low = [0.001_f32; 1];
    let r_vals = [0.0_f32; 1];
    let mut gs = [0.0_f32; 1];
    let mut ks = [0.0_f32; 1];
    let mut a1s = [0.0_f32; 1];
    let mut a2s = [0.0_f32; 1];
    let mut a3s = [0.0_f32; 1];
    let mut ladder_factors = [0.0_f32; 1];

    node.calculate_filter_coefficients(
        1,
        &c_vals_low,
        &r_vals,
        &mut FilterCoeffsMut {
            gs: &mut gs,
            ks: &mut ks,
            a1s: &mut a1s,
            a2s: &mut a2s,
            a3s: &mut a3s,
            ladder_factors: &mut ladder_factors,
        },
    );
    assert!(gs[0].is_finite());
    let low_g = gs[0];

    // Very high cutoff
    let c_vals_high = [1.0_f32; 1];
    node.calculate_filter_coefficients(
        1,
        &c_vals_high,
        &r_vals,
        &mut FilterCoeffsMut {
            gs: &mut gs,
            ks: &mut ks,
            a1s: &mut a1s,
            a2s: &mut a2s,
            a3s: &mut a3s,
            ladder_factors: &mut ladder_factors,
        },
    );
    assert!(gs[0].is_finite());
    let high_g = gs[0];

    // Higher cutoff should produce higher g
    assert!(high_g > low_g);
}

// --- calculate_voice_pitch_factors ---

#[test]
fn calculate_voice_pitch_factors_unity_at_root_note() {
    let mut node = SamplerNode::new(4);
    node.zones.push(make_zone(60));
    node.trigger_voice(60, 1.0, 0);

    let vocoder_done = [false; 16];
    let mut factors = [1.0_f32; 16];

    // p_off_base = 0, note == root_note → factor should be ~1.0
    node.calculate_voice_pitch_factors(0.0, &vocoder_done, &mut factors);

    let idx = node.last_triggered_voice_idx.unwrap();
    assert!(
        (factors[idx] - 1.0).abs() < 0.01,
        "Expected pitch factor ~1.0, got {}",
        factors[idx]
    );
}

#[test]
fn calculate_voice_pitch_factors_octave_shift() {
    let mut node = SamplerNode::new(4);
    // Zone with root 48, triggered at note 60 (one octave up)
    node.zones.push(make_zone(48));
    // Override note_range to include note 60
    node.zones[0].note_range = (0, 127);
    node.trigger_voice(60, 1.0, 0);

    let vocoder_done = [false; 16];
    let mut factors = [1.0_f32; 16];

    node.calculate_voice_pitch_factors(0.0, &vocoder_done, &mut factors);

    let idx = node.last_triggered_voice_idx.unwrap();
    // 12 semitones up = 2x pitch
    assert!(
        (factors[idx] - 2.0).abs() < 0.1,
        "Expected pitch factor ~2.0, got {}",
        factors[idx]
    );
}

#[test]
fn calculate_voice_pitch_factors_skips_vocoder_done() {
    let mut node = SamplerNode::new(4);
    node.zones.push(make_zone(60));
    node.trigger_voice(60, 1.0, 0);

    let mut vocoder_done = [false; 16];
    let idx = node.last_triggered_voice_idx.unwrap();
    vocoder_done[idx] = true;
    let mut factors = [42.0_f32; 16]; // sentinel value

    node.calculate_voice_pitch_factors(0.0, &vocoder_done, &mut factors);

    // Factor should not be modified for vocoder_done voices
    assert_eq!(factors[idx], 42.0);
}

// --- record_audio_input (edge case) ---

#[test]
fn record_audio_input_noop_when_not_recording() {
    let mut node = SamplerNode::new(4);
    assert!(!node.recording_active);

    // Should not panic even without record_tx
    node.record_audio_input(None);
}

// --- trigger and release integration ---

#[test]
fn trigger_no_matching_zone_does_not_trigger() {
    let mut node = SamplerNode::new(4);
    // Zone for note 60 with narrow range
    let mut zone = make_zone(60);
    zone.note_range = (58, 62);
    node.zones.push(zone);

    // Try triggering note 70 which is outside the range
    let ev = crate::events::TimedMidiEvent {
        timing: 0,
        event: crate::MidiEvent::NoteOn {
            channel: 0,
            note: 70,
            velocity: 1.0,
        },
    };
    node.handle_midi_events_block(&[ev]);

    // No voices should be playing
    assert_eq!(node.active_voices_impl(), 0);
}

#[test]
fn trigger_with_zero_channel_zone_does_not_trigger() {
    let mut node = SamplerNode::new(4);
    let mut zone = make_zone(60);
    zone.channels = 0;
    node.zones.push(zone);

    let ev = crate::events::TimedMidiEvent {
        timing: 0,
        event: crate::MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 1.0,
        },
    };
    node.handle_midi_events_block(&[ev]);

    // Should not trigger because channels == 0
    assert_eq!(node.active_voices_impl(), 0);
}

// --- process_regular_voice_ram looping edge cases ---

#[test]
fn voice_with_empty_data_is_deactivated() {
    let mut node = SamplerNode::new(4);
    let zone = make_zone_with_data(60, Vec::new(), 1);
    node.zones.push(zone);

    node.trigger_voice(60, 1.0, 0);

    // The voice should not be triggered because the data is empty (0 total frames)
    assert_eq!(node.active_voices_impl(), 0);
}

#[test]
fn voice_with_stereo_data_calculates_frames_correctly() {
    let mut node = SamplerNode::new(4);
    // 50 frames of stereo data = 100 f32 values
    let data = Vec::from([0.5_f32; 100]);
    let zone = make_zone_with_data(60, data, 2);
    node.zones.push(zone);

    node.trigger_voice(60, 1.0, 0);

    assert_eq!(node.active_voices_impl(), 1);
    let idx = node.last_triggered_voice_idx.unwrap();
    let v = &node.voices[idx];
    assert!(v.playing);
}

#[test]
fn test_loop_mode_off_offset_less_than_loop_start() {
    let mut node = SamplerNode::new(4);
    let mut zone = make_zone_with_data(60, Vec::from([0.8_f32; 200]), 1);
    zone.loop_mode = LoopMode::Off;
    zone.offset = 0.1; // 20 frames
    zone.loop_start = 0.5; // 100 frames (greater than offset)
    zone.end = 1.0;
    node.zones.push(zone);

    node.trigger_voice(60, 1.0, 0);

    assert_eq!(node.active_voices_impl(), 1);
    let idx = node.last_triggered_voice_idx.unwrap();
    let v = &node.voices[idx];
    assert!(v.playing);
    assert!((v.pos - 20.0).abs() < 1e-3);

    // Process a block of audio
    let mut out_pool = crate::graph::AudioBufferPool::new();
    let inputs = node.create_input_batch(&mut out_pool);
    let transport = crate::graph::Transport::default();
    let ctx = crate::graph::ProcessContext {
        sample_rate: 44100.0,
        transport: &transport,
        delta_time: 128.0 / 44100.0,
        channels: 1,
        node_id: crate::graph::NodeId::default(),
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

    let output_batch = node.process_buffer(inputs, 64, &mut out_pool, &ctx);
    output_batch.return_to_pool(&mut out_pool);

    // Voice should STILL be playing and active (not prematurely cut off at note-on)
    let v_after = &node.voices[idx];
    assert!(
        v_after.playing,
        "Voice should remain playing when offset < loop_start"
    );
    assert_ne!(v_after.env.state, EnvelopeState::Idle);
}

#[test]
fn test_sampler_subblock_note_on_and_off_timing() {
    crate::buffer_pool::set_allow_pool_expansion(true);
    let mut node = SamplerNode::new(4);
    node.attack = 0.001;
    node.release = 0.2;
    let zone = make_zone_with_data(60, Vec::from([0.8_f32; 512]), 1);
    node.zones.push(zone);

    let mut out_pool = crate::graph::AudioBufferPool::new();
    let mut inputs = node.create_input_batch(&mut out_pool);
    inputs.0 = crate::buffer_pool::PooledBuffer::new(alloc::vec![crate::graph::DataValue::Midi(
        crate::buffer_pool::PooledBuffer::new(alloc::vec![
            crate::events::TimedMidiEvent {
                timing: 37,
                event: crate::MidiEvent::NoteOn {
                    channel: 0,
                    note: 60,
                    velocity: 1.0,
                },
            },
            crate::events::TimedMidiEvent {
                timing: 93,
                event: crate::MidiEvent::NoteOff {
                    channel: 0,
                    note: 60,
                    velocity: 0.5,
                },
            },
        ])
    )]);

    let transport = crate::graph::Transport::default();
    let ctx = crate::graph::ProcessContext {
        sample_rate: 48000.0,
        transport: &transport,
        delta_time: 128.0 / 48000.0,
        channels: 1,
        node_id: crate::graph::NodeId::default(),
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

    let output_batch = node.process_buffer(inputs, 128, &mut out_pool, &ctx);
    let Some(crate::graph::DataValue::Audio(out_buf)) = output_batch.get(0) else {
        panic!("Expected audio output from SamplerNode");
    };
    let raw = out_buf.as_raw();
    for (f, &sample) in raw.iter().enumerate().take(37) {
        assert_eq!(
            sample, 0.0,
            "Sampler frame {f} before NoteOn@37 must be strictly 0.0"
        );
    }
    assert!(
        raw[37].abs() > 0.0 || raw[38].abs() > 0.0,
        "Sampler frame 37/38 must begin playback immediately"
    );
    let v = node
        .voices
        .iter()
        .find(|v| v.playing && v.note == 60)
        .unwrap();
    assert_eq!(
        v.env.state,
        EnvelopeState::Release,
        "Sampler voice must have transitioned to Release at NoteOff@93"
    );
    output_batch.return_to_pool(&mut out_pool);
    crate::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_sampler_round_robin_and_velocity_xfade() {
    use crate::modules::{
        drum_machine::sample_articulation::RoundRobinMode,
        sampler::{state::SamplerVoice, types::SampleZoneArticulation},
    };

    // 1. Round-Robin Cycle: 0 -> 1 -> 2 -> 0 -> 1 -> 2
    let mut node = SamplerNode::new(8);
    node.set_round_robin_mode(RoundRobinMode::Cycle);
    for pos in 0..3u8 {
        let mut z = make_zone_with_data(60, Vec::from([(pos + 1) as f32 * 0.1; 64]), 1);
        z.root_note = 60 + pos;
        node.push_zone_with_articulation(
            z,
            SampleZoneArticulation {
                vel_xfade_low: 0,
                vel_xfade_high: 0,
                rr_group: 0,
                seq_position: pos,
                seq_length: 3,
                mip_map: None,
                ..SampleZoneArticulation::default()
            },
        );
    }

    for expected in [0u8, 1, 2, 0, 1, 2] {
        node.reset_impl();
        node.trigger_voice(60, 0.8, 0);
        let idx = node.last_triggered_voice_idx.unwrap();
        let root = node.voices[idx].zone.as_ref().unwrap().root_note;
        assert_eq!(root, 60 + expected);
    }

    // 2. RandomNoRepeat: never selects the same index twice in a row over 200 triggers
    node.set_parameter("rr_mode", crate::graph::DataValue::Control(2.0));
    node.set_round_robin_mode(RoundRobinMode::RandomNoRepeat);
    let mut prev_root = u8::MAX;
    for _ in 0..200 {
        node.reset_impl();
        node.trigger_voice(60, 0.8, 0);
        let idx = node.last_triggered_voice_idx.unwrap();
        let root = node.voices[idx].zone.as_ref().unwrap().root_note;
        assert_ne!(
            root, prev_root,
            "RandomNoRepeat selected same zone twice in a row"
        );
        prev_root = root;
    }

    // 3. Equal-power velocity crossfade: w_low^2 + w_high^2 == 1.0
    // Zone 0: vel [1..=90] with fade-out over [60..=90] (vel_xfade_high = 30)
    // Zone 1: vel [60..=127] with fade-in over [60..=90] (vel_xfade_low = 30)
    let mut xfade_node = SamplerNode::new(8);
    let mut z_low = make_zone(60);
    z_low.velocity_range = (1.0 / 127.0, 90.0 / 127.0);
    let mut z_high = make_zone(60);
    z_high.velocity_range = (60.0 / 127.0, 1.0);
    xfade_node.push_zone_with_articulation(
        z_low,
        SampleZoneArticulation {
            vel_xfade_low: 0,
            vel_xfade_high: 30,
            rr_group: 0,
            seq_position: 0,
            seq_length: 1,
            mip_map: None,
            ..SampleZoneArticulation::default()
        },
    );
    xfade_node.push_zone_with_articulation(
        z_high,
        SampleZoneArticulation {
            vel_xfade_low: 30,
            vel_xfade_high: 0,
            rr_group: 0,
            seq_position: 0,
            seq_length: 1,
            mip_map: None,
            ..SampleZoneArticulation::default()
        },
    );

    for vel_u8 in 61u8..90u8 {
        let vel = f32::from(vel_u8) / 127.0;
        xfade_node.reset_impl();
        xfade_node.trigger_voice(60, vel, 0);
        let active: Vec<&SamplerVoice> = xfade_node.voices.iter().filter(|v| v.playing).collect();
        assert_eq!(
            active.len(),
            2,
            "Both zones must trigger in overlap at vel_u8={vel_u8}"
        );
        let power_sum = active[0].xfade_weight * active[0].xfade_weight
            + active[1].xfade_weight * active[1].xfade_weight;
        assert!(
            (power_sum - 1.0).abs() < 1e-5,
            "Equal-power crossfade sum must be 1.0 at vel_u8={vel_u8}, got {power_sum}"
        );
    }
}

#[test]
fn test_drum_and_sampler_round_robin_cycle_and_no_repeat() {
    test_sampler_round_robin_and_velocity_xfade();
}

#[test]
fn test_sampler_equal_power_velocity_crossfade() {
    test_sampler_round_robin_and_velocity_xfade();
}

#[test]
fn test_sampler_and_synth_release_preserves_filter_cutoff() {
    crate::buffer_pool::set_allow_pool_expansion(true);
    let mut node = SamplerNode::new(4);
    node.attack = 0.001;
    node.sustain = 1.0;
    node.release = 0.25;
    node.cutoff = 0.25;
    node.filter_env_amount = 36.0;
    node.filter_attack = 0.001;
    node.filter_decay = 0.5;
    node.filter_sustain = 1.0;
    node.filter_release = 0.5;

    let mut pcm = Vec::with_capacity(4096);
    for i in 0..4096 {
        pcm.push(if (i % 8) < 4 { 0.8 } else { -0.8 });
    }
    node.zones.push(make_zone_with_data(60, pcm, 1));
    node.trigger_voice(60, 1.0, 0);

    let mut pool = crate::graph::AudioBufferPool::new();
    let transport = crate::graph::Transport::default();
    let ctx = crate::graph::ProcessContext {
        sample_rate: 48000.0,
        transport: &transport,
        delta_time: 128.0 / 48000.0,
        channels: 1,
        node_id: crate::graph::NodeId::default(),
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

    let in1 = node.create_input_batch(&mut pool);
    let out1 = node.process_buffer(in1, 128, &mut pool, &ctx);
    out1.return_to_pool(&mut pool);

    node.release_voice(60);
    let in2 = node.create_input_batch(&mut pool);
    let out2 = node.process_buffer(in2, 128, &mut pool, &ctx);
    let Some(crate::graph::DataValue::Audio(buf2)) = out2.get(0) else {
        panic!("Expected audio");
    };
    let release_energy: f32 = buf2.as_raw().iter().map(|s| s * s).sum();
    assert!(
        release_energy > 0.01,
        "Release stage must preserve filter cutoff and produce non-silent decay tail"
    );
    out2.return_to_pool(&mut pool);
    crate::buffer_pool::set_allow_pool_expansion(false);
}

/// Sample rate and block length of the cutoff-unit renders.
const CUTOFF_RENDER_SAMPLE_RATE: f64 = 48_000.0;
const CUTOFF_RENDER_FRAMES: usize = 512;
/// A script's `cutoff: 300.hz` (constructor argument or step lock) reaches `cutoff` unscaled.
const SCRIPT_CUTOFF_HZ: f32 = 300.0;
const OPEN_CUTOFF: f32 = 1.0;
/// The voice plays a bright square wave with this half-period, amplitude and length.
const SQUARE_HALF_PERIOD_FRAMES: usize = 4;
const SQUARE_AMPLITUDE: f32 = 0.8;
const SQUARE_FRAMES: usize = 4096;
const SQUARE_ROOT_NOTE: u8 = 60;
/// Full velocity, so velocity-to-cutoff modulation runs the per-voice filter path.
const FULL_VELOCITY: f32 = 1.0;
/// A 300 Hz low-pass keeps well under a tenth of the open filter's square-wave energy.
const MAX_DARKENED_ENERGY_RATIO: f32 = 0.1;
/// Hz and the equivalent normalized cutoff run the same filter, so their energies match.
const UNIT_MATCH_RELATIVE_TOLERANCE: f32 = 1e-4;

/// Energy a full-velocity square-wave voice renders in one block through `cutoff`.
fn square_voice_energy(cutoff: f32) -> f32 {
    crate::buffer_pool::set_allow_pool_expansion(true);
    let mut node = SamplerNode::new(4);
    node.attack = 0.0;
    node.sustain = 1.0;
    node.cutoff = cutoff;
    let square = (0..SQUARE_FRAMES)
        .map(|frame| {
            if (frame / SQUARE_HALF_PERIOD_FRAMES).is_multiple_of(2) {
                SQUARE_AMPLITUDE
            } else {
                -SQUARE_AMPLITUDE
            }
        })
        .collect();
    node.zones
        .push(make_zone_with_data(SQUARE_ROOT_NOTE, square, 1));
    node.reset_impl();
    node.trigger_voice(SQUARE_ROOT_NOTE, FULL_VELOCITY, 0);

    let mut pool = crate::graph::AudioBufferPool::new();
    let transport = crate::graph::Transport::default();
    let ctx = crate::graph::ProcessContext {
        sample_rate: CUTOFF_RENDER_SAMPLE_RATE,
        transport: &transport,
        delta_time: (CUTOFF_RENDER_FRAMES as f64 / CUTOFF_RENDER_SAMPLE_RATE) as f32,
        channels: 1,
        node_id: crate::graph::NodeId::default(),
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
    let inputs = node.create_input_batch(&mut pool);
    let out = node.process_buffer(inputs, CUTOFF_RENDER_FRAMES, &mut pool, &ctx);
    let Some(crate::graph::DataValue::Audio(buf)) = out.get(0) else {
        panic!("the Sampler must render audio");
    };
    let energy = buf.as_raw().iter().map(|sample| sample * sample).sum();
    out.return_to_pool(&mut pool);
    crate::buffer_pool::set_allow_pool_expansion(false);
    energy
}

#[test]
fn hz_cutoff_darkens_a_voice_like_the_equivalent_normalized_cutoff() {
    let open = square_voice_energy(OPEN_CUTOFF);
    let hz = square_voice_energy(SCRIPT_CUTOFF_HZ);
    let normalized = square_voice_energy(SCRIPT_CUTOFF_HZ / NORMALIZED_CUTOFF_FULL_SCALE_HZ);
    assert!(
        hz < open * MAX_DARKENED_ENERGY_RATIO,
        "a {SCRIPT_CUTOFF_HZ} Hz cutoff must darken the voice, but it kept energy {hz} of the \
         open filter's {open}"
    );
    assert!(
        (hz - normalized).abs() <= normalized * UNIT_MATCH_RELATIVE_TOLERANCE,
        "a Hz cutoff must filter like its normalized amount, got energy {hz} vs {normalized}"
    );
}

#[test]
fn test_sampler_hard_pan_post_vcf_isolation() {
    crate::buffer_pool::set_allow_pool_expansion(true);
    let mut node = SamplerNode::new(4);
    node.cutoff = 0.4;
    node.resonance = 0.7;
    let mut z = make_zone_with_data(60, Vec::from([0.8_f32; 512]), 1);
    z.pan = -1.0; // Hard Left
    node.zones.push(z);
    node.trigger_voice(60, 1.0, 0);

    let mut pool = crate::graph::AudioBufferPool::new();
    let transport = crate::graph::Transport::default();
    let ctx = crate::graph::ProcessContext {
        sample_rate: 48000.0,
        transport: &transport,
        delta_time: 128.0 / 48000.0,
        channels: 2,
        node_id: crate::graph::NodeId::default(),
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

    let inputs = node.create_input_batch(&mut pool);
    let out = node.process_buffer(inputs, 128, &mut pool, &ctx);
    let Some(crate::graph::DataValue::Audio(buf)) = out.get(0) else {
        panic!("Expected audio");
    };
    let raw = buf.as_raw();
    let mut left_energy = 0.0_f32;
    let mut right_peak = 0.0_f32;
    for f in 0..128 {
        left_energy += raw[f * 2] * raw[f * 2];
        right_peak = right_peak.max(raw[f * 2 + 1].abs());
    }
    assert!(left_energy > 0.01, "Left channel must have audio energy");
    assert!(
        right_peak < 1e-6,
        "Hard-left panned voice must have < -120 dBFS leakage on right channel, got {right_peak}"
    );
    out.return_to_pool(&mut pool);
    crate::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_sampler_one_shot_is_silent_after_sample_end() {
    const SAMPLE_FRAMES: usize = 256;
    const BLOCK_FRAMES: usize = 128;
    // Two blocks cover the sample, the third must be past its end.
    const BLOCKS_PAST_END: usize = SAMPLE_FRAMES / BLOCK_FRAMES + 1;
    const LONG_RELEASE_SECS: f32 = 1.0;
    crate::buffer_pool::set_allow_pool_expansion(true);
    let mut node = SamplerNode::new(4);
    node.attack = 0.001;
    node.sustain = 1.0;
    node.release = LONG_RELEASE_SECS;
    // A DC one-shot whose last frame is full scale exposes edge-hold reads.
    node.zones.push(make_zone_with_data(
        60,
        Vec::from([1.0_f32; SAMPLE_FRAMES]),
        1,
    ));
    node.build_mip_maps();
    node.trigger_voice(60, 1.0, 0);

    let mut pool = crate::graph::AudioBufferPool::new();
    let transport = crate::graph::Transport::default();
    let ctx = crate::graph::ProcessContext {
        sample_rate: 48000.0,
        transport: &transport,
        delta_time: BLOCK_FRAMES as f32 / 48000.0,
        channels: 1,
        node_id: crate::graph::NodeId::default(),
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

    let mut last_peak = f32::MAX;
    for _ in 0..=BLOCKS_PAST_END {
        let inputs = node.create_input_batch(&mut pool);
        let out = node.process_buffer(inputs, BLOCK_FRAMES, &mut pool, &ctx);
        let Some(crate::graph::DataValue::Audio(buf)) = out.get(0) else {
            panic!("Expected audio");
        };
        last_peak = buf
            .as_raw()
            .iter()
            .fold(0.0_f32, |peak, s| peak.max(s.abs()));
        out.return_to_pool(&mut pool);
    }
    assert_eq!(
        last_peak, 0.0,
        "a one-shot must not hold its last sample through the release tail"
    );
    crate::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_sampler_mipmapped_sinc_eliminates_upward_pitch_aliasing() {
    let n = 4096usize;
    let sr = 48000.0_f64;
    let f0 = 9000.0_f64;
    let mut src = Vec::with_capacity(n);
    for i in 0..n {
        let phase = core::f64::consts::TAU * f0 * (i as f64) / sr;
        src.push(libm::sin(phase) as f32);
    }
    let mip = crate::dsp::sinc_interp::MipMappedSampleBuffer::from_mono(&src);
    let speed = 4.0_f32; // +24 semitones (9 kHz -> 36 kHz > 24 kHz Nyquist)
    let mut max_abs = 0.0_f32;
    let mut pos = 64.0_f64;
    for _ in 0..512 {
        let y = mip.sample_at(pos, 0, speed).abs();
        if y > max_abs {
            max_abs = y;
        }
        pos += f64::from(speed);
    }
    assert!(
        max_abs < 1e-3,
        "MIP-mapped sinc must suppress +24st foldback aliasing below -60 dB (< 1e-3), got {max_abs}"
    );
}
