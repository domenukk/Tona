use super::*;
use crate::{
    GraphNode,
    events::{MidiEvent, TimedMidiEvent},
    graph::{AudioBufferPool, DataBatch, DataValue, ProcessContext},
};

fn note_on_batch(note: u8, velocity: f32) -> DataBatch {
    let midi = alloc::vec![TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note,
            velocity
        },
    }];
    let mut inputs = Vec::with_capacity(7);
    for _ in 0..6 {
        inputs.push(DataValue::None);
    }
    inputs.push(DataValue::Midi(crate::buffer_pool::PooledBuffer::new(midi)));
    DataBatch::new(inputs)
}

#[test]
fn test_resonator_produces_sound_on_midi() {
    let mut node = ResonatorNode::default();
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(44100.0, 2, 0);
    let outputs = node.process_buffer(note_on_batch(60, 1.0), 128, &mut pool, &context);
    let max_amp = outputs[0]
        .as_audio()
        .expect("audio output")
        .as_raw()
        .iter()
        .fold(0.0_f32, |acc, &s| acc.max(s.abs()));
    assert!(
        max_amp > 0.0,
        "Resonator should produce sound after NoteOn. Max amp: {max_amp}"
    );
}

/// Helper to create a resonator with a `NoteOn` and process one block.
fn process_resonator_with_params(stiffness: f32, coupling: f32) -> (f32, Vec<f32>) {
    let mut node = ResonatorNode {
        stiffness,
        coupling,
        ..ResonatorNode::default()
    };
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(44100.0, 2, 0);
    let outputs = node.process_buffer(note_on_batch(60, 1.0), 128, &mut pool, &context);
    let raw = outputs[0]
        .as_audio()
        .expect("audio output")
        .as_raw()
        .to_vec();
    let max_amp = raw.iter().fold(0.0_f32, |acc, &s| acc.max(s.abs()));
    (max_amp, raw)
}

#[test]
fn test_resonator_load_scl_and_kbm_tunes_note_on() {
    let mut node = ResonatorNode::default();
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
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(44_100.0, 2, 0);
    let out = node.process_buffer(note_on_batch(69, 1.0), 64, &mut pool, &ctx);
    out.return_to_pool(&mut pool);
    assert!(
        (node.freq - 432.0).abs() < 0.05,
        "ResonatorNode with A4=432 Hz KBM must tune MIDI 69 to 432.0 Hz, got {}",
        node.freq
    );
}

#[test]
fn test_resonator_set_parameter_impl_aliases() {
    let mut node = ResonatorNode::default();

    // "damp" alias should update damping
    node.set_parameter("damp", DataValue::Control(0.8));
    assert!(
        (node.damping - 0.8).abs() < 1e-5,
        "damp should map to damping"
    );

    // "bright" alias should update brightness
    node.set_parameter("bright", DataValue::Control(0.3));
    assert!(
        (node.brightness - 0.3).abs() < 1e-5,
        "bright should map to brightness"
    );

    // "material" alias should update structure
    node.set_parameter("material", DataValue::Control(0.7));
    assert!(
        (node.structure - 0.7).abs() < 1e-5,
        "material should map to structure"
    );

    // "stiffness" new parameter
    node.set_parameter("stiffness", DataValue::Control(0.5));
    assert!(
        (node.stiffness - 0.5).abs() < 1e-5,
        "stiffness should be accepted"
    );

    // "coupling" new parameter
    node.set_parameter("coupling", DataValue::Control(0.4));
    assert!(
        (node.coupling - 0.4).abs() < 1e-5,
        "coupling should be accepted"
    );

    // "position" alias should update excitation position
    node.set_parameter("position", DataValue::Control(0.25));
    assert!(
        (node.position - 0.25).abs() < 1e-5,
        "position should map to excitation position"
    );
}

#[test]
fn test_resonator_get_parameter_impl_roundtrip() {
    let mut node = ResonatorNode::default();

    let params: &[(&str, f32)] = &[
        ("pitch", 880.0),
        ("damp", 0.6),
        ("bright", 0.3),
        ("material", 0.7),
        ("stiffness", 0.5),
        ("coupling", 0.4),
        ("position", 0.25),
    ];

    for &(name, value) in params {
        node.set_parameter(name, DataValue::Control(value));
        let got = node
            .get_parameter(name)
            .expect("get_parameter should return a value");
        let got_f32 = got.as_control().expect("should be Control variant");
        assert!(
            (got_f32 - value).abs() < 1e-5,
            "get_parameter({name}) roundtrip: expected {value}, got {got_f32}"
        );
    }

    // Unknown parameter should return None
    assert!(
        node.get_parameter("nonexistent").is_none(),
        "unknown param should return None"
    );
}

#[test]
fn test_resonator_stiffness_changes_output() {
    let (_, raw_no_stiffness) = process_resonator_with_params(0.0, 0.0);
    let (_, raw_with_stiffness) = process_resonator_with_params(1.0, 0.0);

    // With stiffness, partial frequencies shift — output samples should differ
    let differs = raw_no_stiffness
        .iter()
        .zip(raw_with_stiffness.iter())
        .any(|(a, b)| (a - b).abs() > 1e-6);
    assert!(differs, "Stiffness should change the resonator output");
}

#[test]
fn test_resonator_coupling_changes_output() {
    let (_, raw_no_coupling) = process_resonator_with_params(0.0, 0.0);
    let (_, raw_with_coupling) = process_resonator_with_params(0.0, 1.0);

    let differs = raw_no_coupling
        .iter()
        .zip(raw_with_coupling.iter())
        .any(|(a, b)| (a - b).abs() > 1e-6);
    assert!(differs, "Coupling should change the resonator output");
}

#[test]
fn test_resonator_pitch_semitone_offset_and_independent_decay_damping() {
    let mut node = ResonatorNode::default();
    node.set_parameter("pitch", DataValue::Control(24.0));
    assert!((node.pitch_offset - 24.0).abs() < 1e-5);
    assert!((node.freq - 440.0).abs() < 1e-5);

    node.set_parameter("decay", DataValue::Control(0.25));
    node.set_parameter("damp", DataValue::Control(0.75));
    assert!((node.decay - 0.25).abs() < 1e-5);
    assert!((node.damping - 0.75).abs() < 1e-5);

    node.update_partials(44100.0, 2);
    let expected_w = 2.0 * core::f32::consts::PI * (440.0 * 4.0) / 44100.0;
    assert!(
        (node.partials[0][0].f - expected_w).abs() < 1e-3,
        "24 st offset must quadruple fundamental frequency"
    );
}

#[test]
fn test_resonator_normalized_freq_modulation_f0_clamp_and_zero_stickiness() {
    let mut node = ResonatorNode {
        freq: 2.0,
        stiffness: 0.7,
        coupling: 0.6,
        ..ResonatorNode::default()
    };
    node.update_partials(44_100.0, 1);
    let min_w = 2.0 * core::f32::consts::PI * 20.0 / 44_100.0;
    assert!(
        (node.partials[0][0].f - min_w).abs() < 1e-5,
        "f0 < 20 Hz must clamp to 20.0 Hz in update_partials"
    );

    node.freq = 440.0;
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(44_100.0, 1, 0);
    // Out-of-range control (< 20 Hz) must clamp to the listed 20 Hz floor, and 0.0 must not stick.
    let clamped_inputs = DataBatch::new(vec![
        DataValue::Audio(pool.get_audio_buffer_zeroed(32, 1)),
        DataValue::Control(0.75),
        DataValue::Control(0.0),
        DataValue::Control(0.5),
        DataValue::Control(0.5),
        DataValue::Control(0.5),
        DataValue::None,
        DataValue::Control(0.0),
        DataValue::Control(0.0),
    ]);
    let clamped_out = node.process_buffer(clamped_inputs, 32, &mut pool, &ctx);
    assert!(
        (node.freq - 20.0).abs() < 1e-4,
        "Control freq < 20 Hz must clamp to listed 20 Hz min, got {}",
        node.freq
    );
    assert_eq!(node.stiffness, 0.0, "stiffness=0.0 must not stick at 0.7");
    assert_eq!(node.coupling, 0.0, "coupling=0.0 must not stick at 0.6");
    clamped_out.return_to_pool(&mut pool);

    // Valid Hz control (+6 semitones above 440 Hz) updates fundamental frequency cleanly.
    let expected_freq = 440.0 * crate::fast_math::semitone_ratio(6.0);
    let hz_inputs = DataBatch::new(vec![
        DataValue::Audio(pool.get_audio_buffer_zeroed(32, 1)),
        DataValue::Control(expected_freq),
        DataValue::Control(0.0),
        DataValue::Control(0.5),
        DataValue::Control(0.5),
        DataValue::Control(0.5),
        DataValue::None,
        DataValue::Control(0.0),
        DataValue::Control(0.0),
    ]);
    let hz_out = node.process_buffer(hz_inputs, 32, &mut pool, &ctx);
    assert!(
        (node.freq - expected_freq).abs() < 1e-2,
        "Valid Hz control must set freq to {expected_freq}, got {}",
        node.freq
    );
    hz_out.return_to_pool(&mut pool);
}

#[test]
fn test_resonator_coupled_form_25hz_stability_and_idle_fast_path() {
    let mut node = ResonatorNode::default();
    let mut pool = AudioBufferPool::new();
    let sr = 48_000.0_f32;
    let ctx = ProcessContext::new(sr, 2, 0);
    let frames = 256;

    node.set_parameter("freq", DataValue::Control(25.0));
    node.set_parameter("decay", DataValue::Control(0.99));
    node.set_parameter("damp", DataValue::Control(0.02));

    // 1. Unexcited idle block must report 0 active voices and preserve silent buffer flag.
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
        "Unexcited idle ResonatorNode must emit a silent-flagged AudioBuffer via fast-path"
    );
    idle_out.return_to_pool(&mut pool);

    // 2. Excite at 25 Hz, decay = 0.99: must ring cleanly without blowup, report active_voices == 1,
    // and eventually decay to active_voices == 0.
    node.handle_midi_event_impl(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 20, // ~25.96 Hz
            velocity: 1.0,
        },
    });
    node.set_parameter("freq", DataValue::Control(25.0));

    let mut peak_ring = 0.0_f32;
    let mut saw_active = false;
    let mut decayed_to_idle = false;
    // Up to ~12 seconds at 48 kHz (2,250 blocks of 256 frames)
    for block in 0..2_400 {
        let in_buf = pool.get_audio_buffer_zeroed(frames, 2);
        let out = node.process_buffer(
            DataBatch::new(vec![
                DataValue::Audio(in_buf),
                DataValue::Control(25.0),
                DataValue::Control(0.0),
                DataValue::Control(0.5),
                DataValue::Control(0.02),
            ]),
            frames,
            &mut pool,
            &ctx,
        );
        let audio = out[0].as_audio().expect("audio output");
        for &s in audio.as_raw() {
            assert!(
                s.is_finite() && s.abs() < 4.0,
                "25 Hz Coupled-Form resonator blew up at block {block}: {s}"
            );
            peak_ring = peak_ring.max(s.abs());
        }
        out.return_to_pool(&mut pool);
        if node.active_voices_impl() > 0 {
            saw_active = true;
        } else if saw_active && block > 16 {
            decayed_to_idle = true;
            break;
        }
    }
    assert!(
        peak_ring > 1e-3,
        "25 Hz resonator must produce audible ring, peak={peak_ring}"
    );
    assert!(
        saw_active,
        "Resonator must report active_voices_impl() == 1 while ringing"
    );
    assert!(
        decayed_to_idle && node.active_voices_impl() == 0,
        "25 Hz resonator must decay back to active_voices_impl() == 0"
    );
}

#[test]
fn test_resonator_fundamental_pitch_anchored_across_structure() {
    let sr = 44_100.0_f32;
    let expected_w = core::f32::consts::TAU * 440.0 / sr;
    let mut overtone_half = 0.0_f32;
    for &structure in &[0.0_f32, 0.1, 0.33, 0.50, 0.501, 0.75, 1.0] {
        let mut node = ResonatorNode {
            freq: 440.0,
            structure,
            stiffness: 0.5,
            ..ResonatorNode::default()
        };
        node.update_partials(sr, 2);
        let actual_w = node.partials[0][0].f;
        let cents_err = 1200.0 * libm::log2f(actual_w / expected_w);
        assert!(
            cents_err.abs() < 0.25,
            "Resonator fundamental must stay anchored at 0.0 ct for structure={structure}, got {cents_err:+.2} ct"
        );
        if (structure - 0.50).abs() < 1e-6 {
            overtone_half = node.partials[0][1].f;
        } else if (structure - 0.501).abs() < 1e-6 {
            let jump_ct = (1200.0 * libm::log2f(node.partials[0][1].f / overtone_half)).abs();
            assert!(
                jump_ct < 5.0,
                "structure cliff at 0.50->0.501: {jump_ct:.2} ct"
            );
        }
    }
}

#[test]
fn test_resonator_strike_exciter_stereo_balance_and_consistency() {
    let sr = 44_100.0_f32;
    let frames = 256;
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(sr, 2, 0);
    let mut strike_rms_db = Vec::new();
    let mut max_lr_diff_db = 0.0_f32;
    let mut min_corr = 1.0_f32;

    let mut node = ResonatorNode {
        decay: 0.4,
        damping: 0.4,
        brightness: 0.5,
        ..ResonatorNode::default()
    };
    for strike in 0..16 {
        node.handle_message_impl(crate::graph::GraphMessage::HardStop);
        node.handle_midi_event_impl(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 69,
                velocity: 0.9,
            },
        });
        let (mut l_sq, mut r_sq, mut lr_dot) = (0.0_f64, 0.0_f64, 0.0_f64);
        for _ in 0..6 {
            let in_buf = pool.get_audio_buffer_zeroed(frames, 2);
            let out = node.process_buffer(
                DataBatch::new(vec![DataValue::Audio(in_buf)]),
                frames,
                &mut pool,
                &ctx,
            );
            let raw = out[0].as_audio().expect("audio").as_raw();
            for pair in raw.as_chunks::<2>().0 {
                let l = f64::from(pair[0]);
                let r = f64::from(pair[1]);
                l_sq += l * l;
                r_sq += r * r;
                lr_dot += l * r;
            }
            out.return_to_pool(&mut pool);
        }
        let l_rms = (l_sq / (6.0 * frames as f64)).sqrt().max(1e-12);
        let r_rms = (r_sq / (6.0 * frames as f64)).sqrt().max(1e-12);
        let diff_db = (20.0 * (l_rms / r_rms).log10()).abs() as f32;
        max_lr_diff_db = max_lr_diff_db.max(diff_db);
        let corr = (lr_dot / (l_sq * r_sq).sqrt().max(1e-18)) as f32;
        min_corr = min_corr.min(corr);
        let avg_db = (20.0 * f64::midpoint(l_rms, r_rms).log10()) as f32;
        strike_rms_db.push(avg_db);
        assert!(
            diff_db < 2.0,
            "strike {strike} stereo L/R diff too large: {diff_db:.2} dB (corr={corr:.3})"
        );
    }
    let min_db = strike_rms_db.iter().copied().fold(f32::INFINITY, f32::min);
    let max_db = strike_rms_db
        .iter()
        .copied()
        .fold(f32::NEG_INFINITY, f32::max);
    assert!(
        max_db - min_db < 2.5,
        "strike-to-strike RMS spread too wide: {:.2} dB (max_lr_diff={max_lr_diff_db:.2} dB)",
        max_db - min_db
    );
    assert!(
        min_corr > 0.70,
        "stereo L/R correlation must avoid antiphase cancellation, got min_corr={min_corr:.3}"
    );
}

#[test]
fn test_e1a_resonator_natural_stereo_modal_spread_width_and_mono_unity() {
    const SR: f32 = 44_100.0;
    const FRAMES: usize = 256;
    const BLOCKS: usize = 48; // ~278 ms decay window

    let mut pool = AudioBufferPool::new();
    let ctx_stereo = ProcessContext::new(SR, 2, 0);
    let ctx_mono = ProcessContext::new(SR, 1, 0);

    for &structure in &[0.0_f32, 0.45, 0.85] {
        let mut st_node = ResonatorNode {
            decay: 0.55,
            damping: 0.45,
            brightness: 0.6,
            structure,
            ..ResonatorNode::default()
        };
        st_node.handle_midi_event_impl(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 64,
                velocity: 0.9,
            },
        });

        let mut mono_node = ResonatorNode {
            decay: 0.55,
            damping: 0.45,
            brightness: 0.6,
            structure,
            ..ResonatorNode::default()
        };
        mono_node.handle_midi_event_impl(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 64,
                velocity: 0.9,
            },
        });

        let (mut mid_sq, mut side_sq, mut l_sq, mut r_sq, mut dot, mut mono_ref_sq) =
            (0.0_f64, 0.0_f64, 0.0_f64, 0.0_f64, 0.0_f64, 0.0_f64);

        for _ in 0..BLOCKS {
            let st_in = pool.get_audio_buffer_zeroed(FRAMES, 2);
            let st_out = st_node.process_buffer(
                DataBatch::new(vec![
                    DataValue::Audio(st_in),
                    DataValue::None,
                    DataValue::Control(structure),
                    DataValue::Control(0.6),
                    DataValue::Control(0.45),
                ]),
                FRAMES,
                &mut pool,
                &ctx_stereo,
            );
            for pair in st_out[0]
                .as_audio()
                .expect("audio")
                .as_raw()
                .as_chunks::<2>()
                .0
            {
                let l = f64::from(pair[0]);
                let r = f64::from(pair[1]);
                let mid = f64::midpoint(l, r);
                let side = 0.5 * (l - r);
                mid_sq += mid * mid;
                side_sq += side * side;
                l_sq += l * l;
                r_sq += r * r;
                dot += l * r;
            }
            st_out.return_to_pool(&mut pool);

            let m_in = pool.get_audio_buffer_zeroed(FRAMES, 1);
            let m_out = mono_node.process_buffer(
                DataBatch::new(vec![
                    DataValue::Audio(m_in),
                    DataValue::None,
                    DataValue::Control(structure),
                    DataValue::Control(0.6),
                    DataValue::Control(0.45),
                ]),
                FRAMES,
                &mut pool,
                &ctx_mono,
            );
            for &s in m_out[0].as_audio().expect("audio").as_raw() {
                let sf = f64::from(s);
                mono_ref_sq += sf * sf;
            }
            m_out.return_to_pool(&mut pool);
        }

        let n = (BLOCKS * FRAMES) as f64;
        let mid_rms = (mid_sq / n).sqrt().max(1e-12);
        let side_rms = (side_sq / n).sqrt();
        let mono_ref_rms = (mono_ref_sq / n).sqrt().max(1e-12);
        let width = (side_rms / mid_rms) as f32;
        let corr = (dot / (l_sq * r_sq).sqrt().max(1e-24)) as f32;
        let mono_sum_unity_db = (20.0 * (mid_rms / mono_ref_rms).log10()).abs() as f32;

        assert!(
            width >= 0.08,
            "Resonator stereo modal width at structure={structure} must be >= 0.08, got {width:.4}"
        );
        assert!(
            corr > 0.50,
            "Resonator stereo correlation at structure={structure} must stay > 0.50, got {corr:.4}"
        );
        assert!(
            mono_sum_unity_db < 0.6,
            "Resonator mono sum must preserve unity gain (0 phase cancellation) at structure={structure}, got {mono_sum_unity_db:.3} dB diff"
        );
    }
}
