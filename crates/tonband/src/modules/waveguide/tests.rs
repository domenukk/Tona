use super::*;
use crate::{
    events::{MidiEvent, TimedMidiEvent},
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext},
};

#[test]
fn test_waveguide_produces_sound_on_midi() {
    let mut node = WaveguideNode::default();
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(44100.0, 2, 0);
    let frames = 128;

    node.activate_impl(44100.0, frames);

    let midi_events = vec![TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 1.0,
        },
    }];

    let audio_in = pool.get_audio_buffer_zeroed(frames, 2);
    let inputs_vec = vec![
        DataValue::Audio(audio_in),
        DataValue::Midi(crate::buffer_pool::PooledBuffer::new(midi_events)),
    ];
    let inputs = DataBatch::new(inputs_vec);

    let outputs = node.process_buffer(inputs, frames, &mut pool, &context);
    let out_value = &outputs[0];
    let audio = out_value.as_audio().unwrap();

    let raw = audio.as_raw();
    let mut max_amp = 0.0f32;
    for &s in raw {
        if s.abs() > max_amp {
            max_amp = s.abs();
        }
    }

    assert!(
        max_amp > 0.0,
        "Waveguide should produce sound after NoteOn. Max amp: {max_amp}"
    );
}

/// Helper: process one waveguide block with custom params and `NoteOn`.
fn process_waveguide_with_params(exciter: f32, body_size: f32, tone: f32) -> Vec<f32> {
    let mut node = WaveguideNode {
        exciter,
        body_size,
        tone,
        ..WaveguideNode::default()
    };
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(44100.0, 2, 0);
    let frames = 128;

    node.activate_impl(44100.0, frames);

    let midi_events = vec![TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 1.0,
        },
    }];

    let audio_in = pool.get_audio_buffer_zeroed(frames, 2);
    let inputs_vec = vec![
        DataValue::Audio(audio_in),
        DataValue::Midi(crate::buffer_pool::PooledBuffer::new(midi_events)),
    ];
    let inputs = DataBatch::new(inputs_vec);

    let outputs = node.process_buffer(inputs, frames, &mut pool, &context);
    outputs[0].as_audio().unwrap().as_raw().to_vec()
}

#[test]
fn test_waveguide_set_parameter_impl_aliases() {
    let mut node = WaveguideNode::default();

    // "exciter" should be accepted
    node.set_parameter("exciter", DataValue::Control(0.9));
    assert!(
        (node.exciter - 0.9).abs() < 1e-5,
        "exciter should be accepted"
    );

    // "body_size" should be accepted
    node.set_parameter("body_size", DataValue::Control(0.7));
    assert!(
        (node.body_size - 0.7).abs() < 1e-5,
        "body_size should be accepted"
    );

    // "material" alias → stiffness
    node.set_parameter("material", DataValue::Control(0.3));
    assert!(
        (node.stiffness - 0.3).abs() < 1e-5,
        "material should map to stiffness"
    );

    // "position" alias → pick_pos
    node.set_parameter("position", DataValue::Control(0.4));
    assert!(
        (node.pick_pos - 0.4).abs() < 1e-5,
        "position should map to pick_pos"
    );

    // "tone" should be accepted
    node.set_parameter("tone", DataValue::Control(0.6));
    assert!((node.tone - 0.6).abs() < 1e-5, "tone should be accepted");

    // "damp" alias → damping
    node.set_parameter("damp", DataValue::Control(0.2));
    assert!(
        (node.damping - 0.2).abs() < 1e-5,
        "damp should map to damping"
    );

    // "pitch" semitone offset
    node.set_parameter("pitch", DataValue::Control(24.0));
    assert!(
        (node.pitch_offset - 24.0).abs() < 1e-5,
        "pitch should map to pitch_offset semitones"
    );
    assert!(
        (node.freq - crate::constants::DEFAULT_REFERENCE_FREQUENCY).abs() < 1e-5,
        "pitch offset must not overwrite Hz freq"
    );
}

#[test]
fn test_waveguide_exciter_changes_output() {
    let raw_low = process_waveguide_with_params(0.1, 0.5, 1.0);
    let raw_high = process_waveguide_with_params(1.0, 0.5, 1.0);

    let differs = raw_low
        .iter()
        .zip(raw_high.iter())
        .any(|(a, b)| (a - b).abs() > 1e-6);
    assert!(differs, "Exciter gain should change the waveguide output");
}

#[test]
fn test_waveguide_body_size_changes_output() {
    let raw_small = process_waveguide_with_params(0.5, 0.0, 1.0);
    let raw_large = process_waveguide_with_params(0.5, 1.0, 1.0);

    let differs = raw_small
        .iter()
        .zip(raw_large.iter())
        .any(|(a, b)| (a - b).abs() > 1e-6);
    assert!(differs, "Body size should change the waveguide output");
}

#[test]
fn test_waveguide_tone_changes_output() {
    let raw_dark = process_waveguide_with_params(0.5, 0.5, 0.0);
    let raw_bright = process_waveguide_with_params(0.5, 0.5, 1.0);

    let differs = raw_dark
        .iter()
        .zip(raw_bright.iter())
        .any(|(a, b)| (a - b).abs() > 1e-6);
    assert!(differs, "Tone should change the waveguide output");
}

#[test]
fn test_waveguide_activate_preallocates_channels() {
    let mut node = WaveguideNode::default();
    assert_eq!(
        node.channels.len(),
        2,
        "Default should pre-allocate 2 stereo channels"
    );

    node.activate_impl(44100.0, 512);

    assert!(
        node.channels.len() >= 8,
        "activate_impl should pre-allocate at least 8 channels, got {}",
        node.channels.len()
    );
}

#[test]
fn test_waveguide_process_after_activate() {
    let mut node = WaveguideNode::default();
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(44100.0, 2, 0);
    let frames = 128;

    node.activate_impl(44100.0, frames);

    let midi_events = vec![TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 1.0,
        },
    }];

    let audio_in = pool.get_audio_buffer_zeroed(frames, 2);
    let inputs_vec = vec![
        DataValue::Audio(audio_in),
        DataValue::Midi(crate::buffer_pool::PooledBuffer::new(midi_events)),
    ];
    let inputs = DataBatch::new(inputs_vec);

    let outputs = node.process_buffer(inputs, frames, &mut pool, &context);
    let out_value = &outputs[0];
    let audio = out_value.as_audio().unwrap();

    let raw = audio.as_raw();
    let mut max_amp = 0.0f32;
    for &s in raw {
        assert!(s.is_finite(), "Output sample should be finite, got {s}");
        if s.abs() > max_amp {
            max_amp = s.abs();
        }
    }

    assert!(
        max_amp > 0.0,
        "Waveguide should produce sound after activate + NoteOn. Max amp: {max_amp}"
    );
}

#[test]
fn test_waveguide_reset_clears_state() {
    const TEST_SAMPLE_RATE: f32 = 44_100.0;
    const TEST_SAMPLE_RATE_F64: f64 = 44_100.0;
    const TEST_CHANNELS: usize = 2;
    const TEST_FRAMES: usize = 128;
    const PRIMARY_NOTE: u8 = 60;
    const FULL_VELOCITY: f32 = 1.0;
    const SECONDARY_NOTE: u8 = 64;
    const SECONDARY_VELOCITY: f32 = 0.8;
    const MIN_BUFFER_SIGNAL: f32 = 1e-6;

    let mut node = WaveguideNode::default();
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(TEST_SAMPLE_RATE, TEST_CHANNELS, 0);

    node.activate_impl(TEST_SAMPLE_RATE_F64, TEST_FRAMES);

    let midi_events = vec![TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: PRIMARY_NOTE,
            velocity: FULL_VELOCITY,
        },
    }];

    let audio_in = pool.get_audio_buffer_zeroed(TEST_FRAMES, TEST_CHANNELS);
    let inputs = DataBatch::new(vec![
        DataValue::Audio(audio_in),
        DataValue::Midi(crate::buffer_pool::PooledBuffer::new(midi_events)),
    ]);
    let outputs = node.process_buffer(inputs, TEST_FRAMES, &mut pool, &context);
    assert_eq!(outputs.len(), 1);

    assert!(
        node.channels[0]
            .buffer
            .iter()
            .any(|&s| s.abs() > MIN_BUFFER_SIGNAL),
        "Delay buffer should be populated after NoteOn"
    );

    node.handle_midi_event(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: SECONDARY_NOTE,
            velocity: SECONDARY_VELOCITY,
        },
    });
    assert!(!node.pending_midi.is_empty());

    node.reset();

    assert!(node.pending_midi.is_empty());
    assert_eq!(node.excitation_samples, 0);
    assert_eq!(node.excitation_total, 0);
    assert_eq!(node.onset_delay, 0);
    assert_eq!(node.rand_seed, DEFAULT_WAVEGUIDE_RAND_SEED);
    for channel in &node.channels {
        assert_eq!(channel.write_pos, 0);
        assert_eq!(channel.comb_pos, 0);
        assert!(channel.lp_state.abs() < f32::EPSILON);
        assert!(channel.ap_state_x.abs() < f32::EPSILON);
        assert!(channel.ap_state_y.abs() < f32::EPSILON);
        assert!(channel.tone_state.abs() < f32::EPSILON);
        assert!(channel.exciter_lp_state.abs() < f32::EPSILON);
        assert!(channel.buffer.iter().all(|&s| s == 0.0));
        assert!(channel.comb_state.iter().all(|&s| s == 0.0));
    }

    let silent_in = pool.get_audio_buffer_zeroed(TEST_FRAMES, TEST_CHANNELS);
    let silent_outputs = node.process_buffer(
        DataBatch::new(vec![DataValue::Audio(silent_in)]),
        TEST_FRAMES,
        &mut pool,
        &context,
    );
    let out_audio = silent_outputs[0].as_audio().unwrap();
    assert!(
        out_audio.as_raw().iter().all(|&s| s.abs() < f32::EPSILON),
        "Waveguide should output silence after reset with silent input"
    );
}

#[test]
fn test_waveguide_exact_12tet_pitch_within_two_cents_across_octaves_and_body_sizes() {
    let sr = 44_100.0_f32;
    for &body_size in &[0.0_f32, 0.5, 1.0] {
        for &note in &[60u8, 72, 76, 84, 88] {
            let mut node = WaveguideNode {
                body_size,
                feedback: 0.998,
                damping: 0.45,
                tone: 1.0,
                ..WaveguideNode::default()
            };
            node.activate_impl(f64::from(sr), 256);
            let mut pool = AudioBufferPool::new();
            let ctx = ProcessContext::new(sr, 1, 0);

            let total_frames = 16_384usize;
            let mut samples = Vec::with_capacity(total_frames);
            for block in 0..(total_frames / 256) {
                let mut inputs = vec![DataValue::Audio(pool.get_audio_buffer_zeroed(256, 1))];
                if block == 0 {
                    inputs.push(DataValue::Midi(crate::buffer_pool::PooledBuffer::new(
                        vec![TimedMidiEvent {
                            timing: 0,
                            event: MidiEvent::NoteOn {
                                channel: 0,
                                note,
                                velocity: 1.0,
                            },
                        }],
                    )));
                }
                let out = node.process_buffer(DataBatch::new(inputs), 256, &mut pool, &ctx);
                samples.extend_from_slice(out[0].as_audio().unwrap().as_raw());
                out.return_to_pool(&mut pool);
            }

            // Measure fundamental frequency in steady ring tail via parabolic-interpolated DFT peak
            let tail = &samples[2048..];
            let expected_hz = 440.0 * libm::exp2f((f32::from(note) - 69.0) / 12.0);
            let mut best_cents = 0.0_f32;
            let mut best_mag = -1.0_f64;
            for c_step in -200..=200 {
                let cents = c_step as f32 * 0.25;
                let probe_hz = expected_hz * libm::exp2f(cents / 1200.0);
                let w = core::f64::consts::TAU * f64::from(probe_hz) / f64::from(sr);
                let (mut re, mut im) = (0.0_f64, 0.0_f64);
                for (k, &s) in tail.iter().enumerate() {
                    let win = 0.5
                        - 0.5 * libm::cos(core::f64::consts::TAU * k as f64 / tail.len() as f64);
                    let sv = f64::from(s) * win;
                    re += sv * libm::cos(w * k as f64);
                    im -= sv * libm::sin(w * k as f64);
                }
                let mag = re * re + im * im;
                if mag > best_mag {
                    best_mag = mag;
                    best_cents = cents;
                }
            }
            assert!(
                best_cents.abs() < 2.0,
                "Waveguide MIDI note {note} ({expected_hz:.2} Hz) at body_size={body_size} detuned by {best_cents:.2} cents!"
            );
        }
    }
}

#[test]
fn test_waveguide_no_default_value_stickiness_and_16384_buffer() {
    let mut node = WaveguideNode {
        damping: 0.8,
        feedback: 0.85,
        stiffness: 0.4,
        pick_pos: 0.35,
        tension: 0.5,
        mix: 0.5,
        exciter: 0.9,
        body_size: 0.8,
        tone: 0.9,
        ..WaveguideNode::default()
    };
    assert_eq!(node.channels[0].buffer.len(), DELAY_BUFFER_LEN);
    assert_eq!(DELAY_BUFFER_LEN, 16_384);
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(96_000.0, 1, 0);
    let inputs = DataBatch::new(vec![
        DataValue::Audio(pool.get_audio_buffer_zeroed(64, 1)),
        DataValue::None,
        DataValue::Control(440.0),
        DataValue::Control(0.5),
        DataValue::Control(0.99),
        DataValue::Control(0.0),
        DataValue::Control(0.2),
        DataValue::Control(0.0),
        DataValue::Control(1.0),
        DataValue::Control(0.5),
        DataValue::Control(0.5),
        DataValue::Control(0.5),
    ]);
    let out = node.process_buffer(inputs, 64, &mut pool, &ctx);
    assert!((node.damping - 0.5).abs() < 1e-6);
    assert!((node.feedback - 0.99).abs() < 1e-6);
    assert!((node.stiffness - 0.0).abs() < 1e-6);
    assert!((node.pick_pos - 0.2).abs() < 1e-6);
    assert!((node.tension - 0.0).abs() < 1e-6);
    assert!((node.mix - 1.0).abs() < 1e-6);
    assert!((node.exciter - 0.5).abs() < 1e-6);
    assert!((node.body_size - 0.5).abs() < 1e-6);
    assert!((node.tone - 0.5).abs() < 1e-6);
    out.return_to_pool(&mut pool);
}

#[test]
fn test_waveguide_idle_fast_path_and_active_voices_ring_tracking() {
    let mut node = WaveguideNode {
        feedback: 0.70,
        ..WaveguideNode::default()
    };
    let mut pool = AudioBufferPool::new();
    let sr = 48_000.0_f32;
    let ctx = ProcessContext::new(sr, 2, 0);
    let frames = 256;
    node.activate_impl(f64::from(sr), frames);

    // 1. Unexcited idle block: active_voices == 0 and silent-flagged output fast-path.
    assert_eq!(node.active_voices_impl(), 0);
    let idle_in = pool.get_audio_buffer_zeroed(frames, 2);
    let idle_out = node.process_buffer(
        DataBatch::new(vec![DataValue::Audio(idle_in)]),
        frames,
        &mut pool,
        &ctx,
    );
    let idle_audio = idle_out[0].as_audio().expect("audio output");
    assert!(
        idle_audio.is_silent(),
        "Idle WaveguideNode must emit silent-flagged buffer via energy-gated fast-path"
    );
    idle_out.return_to_pool(&mut pool);

    // 2. NoteOn wakes immediately and reports active_voices_impl() == 1 while ringing.
    node.handle_midi_event_impl(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 1.0,
        },
    });
    assert_eq!(
        node.active_voices_impl(),
        1,
        "Pending NoteOn must report active_voices_impl() == 1"
    );

    let trig_in = pool.get_audio_buffer_zeroed(frames, 2);
    let trig_out = node.process_buffer(
        DataBatch::new(vec![
            DataValue::Audio(trig_in),
            DataValue::None,
            DataValue::Control(440.0),
            DataValue::Control(0.5),
            DataValue::Control(0.70),
        ]),
        frames,
        &mut pool,
        &ctx,
    );
    let trig_audio = trig_out[0].as_audio().expect("audio output");
    let peak = trig_audio
        .as_raw()
        .iter()
        .fold(0.0_f32, |m, &s| m.max(s.abs()));
    assert!(
        peak > 0.01,
        "Waveguide must produce sound on NoteOn, peak={peak}"
    );
    assert_eq!(
        node.active_voices_impl(),
        1,
        "Ringing WaveguideNode must report active_voices_impl() == 1"
    );
    trig_out.return_to_pool(&mut pool);

    // 3. Decay below 1e-6 returns active_voices_impl() to 0 and re-enters silent fast-path.
    for _ in 0..160 {
        let silent_in = pool.get_audio_buffer_zeroed(frames, 2);
        let out = node.process_buffer(
            DataBatch::new(vec![
                DataValue::Audio(silent_in),
                DataValue::None,
                DataValue::Control(440.0),
                DataValue::Control(0.5),
                DataValue::Control(0.70),
            ]),
            frames,
            &mut pool,
            &ctx,
        );
        out.return_to_pool(&mut pool);
        if node.active_voices_impl() == 0 {
            break;
        }
    }
    assert_eq!(
        node.active_voices_impl(),
        0,
        "Decayed WaveguideNode must return active_voices_impl() == 0"
    );
}

#[test]
fn test_waveguide_load_scl_and_kbm_tunes_note_on() {
    let mut node = WaveguideNode::default();
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(44_100.0, 2, 0);
    let kbm_a432 =
        "! A4=432\n12\n0\n127\n60\n69\n432.0\n12\n0\n1\n2\n3\n4\n5\n6\n7\n8\n9\n10\n11\n";
    node.handle_message_impl(crate::graph::GraphMessage::LoadScl {
        data: crate::modules::tuning_helpers::DEFAULT_12TET_SCL
            .as_bytes()
            .to_vec(),
    });
    node.handle_message_impl(crate::graph::GraphMessage::LoadKbm {
        data: kbm_a432.as_bytes().to_vec(),
    });
    assert!(node.tuning_table.is_some());

    node.handle_message_impl(crate::graph::GraphMessage::TriggerNote {
        note: 69,
        velocity: 1.0,
    });
    let silent_in = pool.get_audio_buffer_zeroed(128, 2);
    let out = node.process_buffer(
        DataBatch::new(vec![DataValue::Audio(silent_in)]),
        128,
        &mut pool,
        &ctx,
    );
    out.return_to_pool(&mut pool);
    assert!(
        (node.freq - 432.0).abs() < 0.05,
        "WaveguideNode with A4=432 Hz KBM must tune MIDI 69 to 432.0 Hz, got {}",
        node.freq
    );
}

#[test]
fn test_waveguide_pure_f32_atan2_and_dispersion_cache_match_f64_reference() {
    for iy in -25..=25_i32 {
        for ix in -25..=25_i32 {
            if ix == 0 && iy == 0 {
                assert_eq!(poly::atan2_exact_f32(0.0, 0.0), 0.0);
                continue;
            }
            let y = (iy as f32) * 0.137;
            let x = (ix as f32) * 0.137;
            let got = poly::atan2_exact_f32(y, x);
            let want = libm::atan2(f64::from(y), f64::from(x)) as f32;
            assert!(
                (got - want).abs() < 1.0e-6,
                "atan2_exact_f32({y}, {x}): got {got}, want {want}"
            );
        }
    }
    let sr = 48_000.0_f32;
    for &f0 in &[27.5_f32, 110.0, 440.0, 1_760.0, 4_186.0] {
        for &damp in &[0.0_f32, 0.45, 0.92] {
            for &stiff in &[-0.75_f32, 0.0, 0.75] {
                let got = poly::compute_dispersion_cache(f0, damp, stiff, sr);
                assert!(got.period_samples.is_finite() && got.period_samples > 0.0);
                assert!(got.phase_delay_samples.is_finite() && got.phase_delay_samples >= 0.0);
                let sr64 = f64::from(sr);
                let w64 = core::f64::consts::TAU * f64::from(f0) / sr64;
                let g64 = f64::from(stiff);
                let ap_lag = libm::atan2(
                    (1.0 - g64 * g64) * libm::sin(w64),
                    2.0 * g64 + (1.0 + g64 * g64) * libm::cos(w64),
                );
                let lp_p = if damp <= 1.0e-4 {
                    0.0
                } else {
                    libm::exp(
                        -core::f64::consts::TAU * 16_500.0 * libm::pow(0.12, f64::from(damp))
                            / sr64,
                    )
                    .clamp(0.0, 0.88)
                };
                let lp_lag = libm::atan2(lp_p * libm::sin(w64), 1.0 - lp_p * libm::cos(w64));
                let want_delay = ((ap_lag + lp_lag) / w64).max(0.0) as f32;
                assert!(
                    (got.phase_delay_samples - want_delay).abs() < 1.5e-4,
                    "dispersion delay mismatch at f0={f0}, damp={damp}, stiff={stiff}: got {}, want {want_delay}",
                    got.phase_delay_samples
                );
            }
        }
    }
}

#[test]
fn test_ml88_extreme_feedback_headroom_and_stereo_bridge_correlation() {
    use crate::{
        events::{MidiEvent, TimedMidiEvent},
        graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext},
    };

    const SR_HZ: f32 = 48_000.0;
    const FRAMES: usize = 256;
    const EXTREME_FB: f32 = 0.999;
    const MAX_HEADROOM_PEAK: f32 = 0.89;
    const MIN_STEREO_CORR: f64 = 0.50;

    let mut pool = AudioBufferPool::new();
    let mut wg = WaveguideNode::default();
    wg.feedback = EXTREME_FB;
    wg.damping = 0.25;
    wg.mix = 1.0;
    wg.activate_impl(f64::from(SR_HZ), FRAMES);

    let mut peak = 0.0_f32;
    let mut l_sq = 0.0_f64;
    let mut r_sq = 0.0_f64;
    let mut lr_dot = 0.0_f64;
    let mut rng = 0x1234_5678_u32;
    for b in 0..48_usize {
        let ctx = ProcessContext::new(SR_HZ, 2, (b * FRAMES) as u64);
        let mut in_buf = pool.get_audio_buffer_zeroed(FRAMES, 2);
        if b % 8 == 0 {
            for f in 0..48 {
                rng = rng.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let nl = ((rng >> 16) as f32 / 32_768.0 - 1.0) * 0.45;
                rng = rng.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let nr = ((rng >> 16) as f32 / 32_768.0 - 1.0) * 0.45;
                in_buf.as_raw_mut()[f * 2] = nl;
                in_buf.as_raw_mut()[f * 2 + 1] = nr;
            }
            wg.handle_midi_event_impl(TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOn {
                    channel: 0,
                    note: 55,
                    velocity: 0.98,
                },
            });
        }
        let inputs = DataBatch::new(alloc::vec![
            DataValue::Audio(in_buf),
            DataValue::None,
            DataValue::Control(196.0),
            DataValue::Control(0.25),
            DataValue::Control(EXTREME_FB),
            DataValue::Control(0.0),
            DataValue::Control(0.25),
            DataValue::Control(0.0),
            DataValue::Control(1.0),
            DataValue::Control(0.6),
            DataValue::Control(0.5),
            DataValue::Control(0.6),
        ]);
        let out = wg.process_buffer(inputs, FRAMES, &mut pool, &ctx);
        if let Some(DataValue::Audio(buf)) = out.get(0) {
            for &[l, r] in buf.as_raw().as_chunks::<2>().0 {
                peak = peak.max(l.abs()).max(r.abs());
                l_sq += f64::from(l) * f64::from(l);
                r_sq += f64::from(r) * f64::from(r);
                lr_dot += f64::from(l) * f64::from(r);
            }
        }
        out.return_to_pool(&mut pool);
    }
    let corr = lr_dot / (l_sq * r_sq).sqrt().max(1.0e-18);
    assert!(
        peak > 0.10 && peak <= MAX_HEADROOM_PEAK,
        "Extreme feedback=0.999 Waveguide peak must stay in (0.10, {MAX_HEADROOM_PEAK}], got {peak:.4}"
    );
    assert!(
        corr >= MIN_STEREO_CORR,
        "Uncorrelated stereo noise into Waveguide must excite correlated bridge modes (>={MIN_STEREO_CORR}), got {corr:.4}"
    );
}
