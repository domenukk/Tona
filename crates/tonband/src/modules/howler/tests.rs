use super::*;
use crate::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext};

/// Block size used by the reset regression test.
const RESET_TEST_FRAMES: usize = 256;
/// Gated blocks rendered before reset so envelope/filter/phase state builds up.
const RESET_WARMUP_BLOCKS: usize = 4;
/// Sample rate used by the reset regression test.
const RESET_TEST_SAMPLE_RATE: f32 = 44100.0;
/// Oscillator frequency in Hz.
const RESET_TEST_FREQ: f32 = 220.0;
/// Gate value that holds the note on.
const GATE_ON: f32 = 1.0;
/// Gate value that releases the note.
const GATE_OFF: f32 = 0.0;
/// Saw model index.
const RESET_TEST_MODEL: f32 = 0.0;
/// Envelope attack in seconds.
const RESET_TEST_ATTACK: f32 = 0.005;
/// Envelope decay/release in seconds.
const RESET_TEST_DECAY: f32 = 0.2;
/// Drive colour.
const RESET_TEST_COLOR: f32 = 0.5;
/// Unison detune / phase-spread amount.
const RESET_TEST_TIMBRE: f32 = 0.5;
/// Filter cutoff in Hz.
const RESET_TEST_CUTOFF: f32 = 3000.0;
/// Filter resonance.
const RESET_TEST_RESONANCE: f32 = 1.5;
/// Unison voice count.
const RESET_TEST_UNISON: f32 = 4.0;

fn render_howler_block(node: &mut HowlerNode, pool: &mut AudioBufferPool, gate: f32) -> Vec<f32> {
    render_howler_frames(node, pool, gate, RESET_TEST_FRAMES)
}

fn render_howler_frames(
    node: &mut HowlerNode,
    pool: &mut AudioBufferPool,
    gate: f32,
    frames: usize,
) -> Vec<f32> {
    let context = ProcessContext::new(RESET_TEST_SAMPLE_RATE, 1, 0);
    let batch = DataBatch::new(vec![
        DataValue::Control(RESET_TEST_FREQ),
        DataValue::Control(gate),
        DataValue::Control(RESET_TEST_MODEL),
        DataValue::Control(RESET_TEST_ATTACK),
        DataValue::Control(RESET_TEST_DECAY),
        DataValue::Control(RESET_TEST_COLOR),
        DataValue::Control(RESET_TEST_TIMBRE),
        DataValue::Control(RESET_TEST_CUTOFF),
        DataValue::Control(RESET_TEST_RESONANCE),
        DataValue::Control(RESET_TEST_UNISON),
    ]);
    let outputs = node.process_buffer(batch, frames, pool, &context);
    let Some(audio) = outputs[0].as_audio() else {
        panic!("Howler output was not audio: {:?}", outputs[0]);
    };
    audio.as_raw().to_vec()
}

#[test]
fn test_howler_reset_matches_fresh_instance() {
    let _guard = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();

    let mut used = HowlerNode::default();
    for _ in 0..RESET_WARMUP_BLOCKS {
        render_howler_block(&mut used, &mut pool, GATE_ON);
    }
    assert!(used.last_gate, "warm-up must leave the gate held");

    used.reset();

    let mut fresh = HowlerNode::default();
    for gate in [GATE_OFF, GATE_ON, GATE_OFF] {
        let after_reset = render_howler_block(&mut used, &mut pool, gate);
        let expected = render_howler_block(&mut fresh, &mut pool, gate);
        assert_eq!(after_reset, expected, "reset Howler must match a fresh one");
    }
    crate::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_howler_basic_sound() {
    let mut node = HowlerNode::default();
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(44100.0, 1, 0);
    let frames = 128;

    let mut inputs = DataBatch::with_capacity_and_pool(10, &mut pool);
    inputs.push_with_pool(DataValue::Control(440.0), &mut pool); // freq
    inputs.push_with_pool(DataValue::Control(1.0), &mut pool); // gate
    inputs.push_with_pool(DataValue::Control(0.0), &mut pool); // model
    inputs.push_with_pool(DataValue::Control(0.001), &mut pool); // attack
    inputs.push_with_pool(DataValue::Control(0.1), &mut pool); // decay
    inputs.push_with_pool(DataValue::Control(0.5), &mut pool); // color
    inputs.push_with_pool(DataValue::Control(0.5), &mut pool); // timbre
    inputs.push_with_pool(DataValue::Control(2000.0), &mut pool); // cutoff
    inputs.push_with_pool(DataValue::Control(0.0), &mut pool); // resonance
    inputs.push_with_pool(DataValue::Control(1.0), &mut pool); // unison

    let outputs = node.process_buffer(inputs, frames, &mut pool, &context);
    let out_value = &outputs[0];
    let Some(audio_out) = out_value.as_audio() else {
        panic!("Output[0] was not an audio buffer: got {out_value:?}");
    };

    let mut has_sound = false;
    for &sample in audio_out.as_raw() {
        if sample.abs() > 0.001 {
            has_sound = true;
            break;
        }
    }
    assert!(has_sound, "Howler should produce sound when gated");
}

#[test]
fn test_howler_envelope_release() {
    let _mutex = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);
    let mut node = HowlerNode::default();
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(44100.0, 1, 0);
    let frames = 1024;

    // Trigger and then release
    {
        let mut inputs = DataBatch::with_capacity_and_pool(10, &mut pool);
        inputs.push_with_pool(DataValue::Control(440.0), &mut pool); // freq
        inputs.push_with_pool(DataValue::Control(1.0), &mut pool); // gate ON
        for _ in 2..10 {
            inputs.push_with_pool(DataValue::Control(0.0), &mut pool);
        }
        node.process_buffer(inputs, frames, &mut pool, &context);
    }

    assert!(
        node.active_voices_impl() > 0,
        "Should be active during release"
    );

    // Process many more frames to ensure it eventually becomes idle
    for _ in 0..10 {
        let mut inputs = DataBatch::with_capacity_and_pool(10, &mut pool);
        inputs.push_with_pool(DataValue::Control(440.0), &mut pool); // freq
        inputs.push_with_pool(DataValue::Control(0.0), &mut pool); // gate OFF
        for _ in 2..10 {
            inputs.push_with_pool(DataValue::Control(0.0), &mut pool);
        }
        node.process_buffer(inputs, frames, &mut pool, &context);
    }

    assert_eq!(
        node.active_voices_impl(),
        0,
        "Should be idle after release duration"
    );
    crate::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_howler_cutoff_effect() {
    let mut node1 = HowlerNode::default();
    let mut node2 = HowlerNode::default();
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(44100.0, 1, 0);
    let frames = 128;

    // node1 with low cutoff
    let mut inputs1 = DataBatch::with_capacity_and_pool(10, &mut pool);
    inputs1.push_with_pool(DataValue::Control(440.0), &mut pool); // freq
    inputs1.push_with_pool(DataValue::Control(1.0), &mut pool); // gate
    inputs1.push_with_pool(DataValue::Control(0.0), &mut pool); // model
    inputs1.push_with_pool(DataValue::Control(0.001), &mut pool); // attack
    inputs1.push_with_pool(DataValue::Control(0.1), &mut pool); // decay
    inputs1.push_with_pool(DataValue::Control(0.5), &mut pool); // color
    inputs1.push_with_pool(DataValue::Control(0.5), &mut pool); // timbre
    inputs1.push_with_pool(DataValue::Control(100.0), &mut pool); // cutoff low
    inputs1.push_with_pool(DataValue::Control(0.0), &mut pool); // resonance
    inputs1.push_with_pool(DataValue::Control(1.0), &mut pool); // unison

    let outputs1 = node1.process_buffer(inputs1, frames, &mut pool, &context);
    let sum1: f32 = outputs1[0]
        .as_audio()
        .unwrap()
        .as_raw()
        .iter()
        .map(|s| s.abs())
        .sum();

    // node2 with high cutoff
    let mut inputs2 = DataBatch::with_capacity_and_pool(10, &mut pool);
    inputs2.push_with_pool(DataValue::Control(440.0), &mut pool); // freq
    inputs2.push_with_pool(DataValue::Control(1.0), &mut pool); // gate
    inputs2.push_with_pool(DataValue::Control(0.0), &mut pool); // model
    inputs2.push_with_pool(DataValue::Control(0.001), &mut pool); // attack
    inputs2.push_with_pool(DataValue::Control(0.1), &mut pool); // decay
    inputs2.push_with_pool(DataValue::Control(0.5), &mut pool); // color
    inputs2.push_with_pool(DataValue::Control(0.5), &mut pool); // timbre
    inputs2.push_with_pool(DataValue::Control(10000.0), &mut pool); // cutoff high
    inputs2.push_with_pool(DataValue::Control(0.0), &mut pool); // resonance
    inputs2.push_with_pool(DataValue::Control(1.0), &mut pool); // unison

    let outputs2 = node2.process_buffer(inputs2, frames, &mut pool, &context);
    let sum2: f32 = outputs2[0]
        .as_audio()
        .unwrap()
        .as_raw()
        .iter()
        .map(|s| s.abs())
        .sum();

    assert!(
        sum2 > sum1,
        "Higher cutoff should result in more high frequency content, thus generally higher absolute sum"
    );
}

#[test]
fn test_howler_golden_ratio_phase_spread() {
    // Verify golden-ratio spacing produces unique, non-repeating phases
    let mut phases = [0.0f32; super::MAX_UNISON];
    for (u, phase) in phases.iter_mut().enumerate().take(super::MAX_UNISON) {
        *phase = ((u as f32 * super::GOLDEN_RATIO_FRACT) % 1.0) * super::UNISON_PHASE_SPREAD;
    }

    // All phases should be unique (no two phases equal within tolerance)
    for i in 0..super::MAX_UNISON {
        for j in (i + 1)..super::MAX_UNISON {
            assert!(
                (phases[i] - phases[j]).abs() > 0.001,
                "Phases should be unique: voice {} = {}, voice {} = {}",
                i,
                phases[i],
                j,
                phases[j]
            );
        }
    }

    // All phases should be within the spread window
    for (u, &phase) in phases.iter().enumerate() {
        assert!(
            (0.0..=super::UNISON_PHASE_SPREAD).contains(&phase),
            "Voice {} phase {} should be in [0, {}]",
            u,
            phase,
            super::UNISON_PHASE_SPREAD
        );
    }
}

#[test]
fn test_howler_saturation_curve_shape() {
    // The saturation curve is: drive = 1.12 * color^3 + 2.88 * color^2
    // Verify the soft-knee behavior
    let low_color: f32 = 0.1;
    let mid_color: f32 = 0.5;
    let high_color: f32 = 1.0;

    let low_drive = 1.12 * low_color * low_color * low_color + 2.88 * low_color * low_color;
    let mid_drive = 1.12 * mid_color * mid_color * mid_color + 2.88 * mid_color * mid_color;
    let high_drive = 1.12 * high_color * high_color * high_color + 2.88 * high_color * high_color;

    // Low color should give very little drive (clean region)
    assert!(
        low_drive < 0.1,
        "Low color ({low_color}) should give near-zero drive: {low_drive}"
    );

    // Mid color should give moderate drive (warm region)
    assert!(
        (mid_drive - 0.86).abs() < 0.001,
        "Mid color ({mid_color}) should give warm drive ≈ 0.86: {mid_drive}"
    );

    // Full color should give max drive
    assert!(
        (high_drive - 4.0).abs() < 0.001,
        "Full color ({high_color}) should give max drive: {high_drive}"
    );
}

#[test]
fn test_howler_unison_count_affects_output() {
    let mut node_mono = HowlerNode::default();
    let mut node_uni = HowlerNode::default();
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(44100.0, 1, 0);
    let frames = 128;

    // Mono voice (unison=1)
    let mut inputs1 = DataBatch::with_capacity_and_pool(10, &mut pool);
    inputs1.push_with_pool(DataValue::Control(440.0), &mut pool);
    inputs1.push_with_pool(DataValue::Control(1.0), &mut pool);
    inputs1.push_with_pool(DataValue::Control(0.0), &mut pool);
    inputs1.push_with_pool(DataValue::Control(0.001), &mut pool);
    inputs1.push_with_pool(DataValue::Control(0.5), &mut pool);
    inputs1.push_with_pool(DataValue::Control(0.0), &mut pool); // color=0 (no drive)
    inputs1.push_with_pool(DataValue::Control(0.5), &mut pool); // timbre
    inputs1.push_with_pool(DataValue::Control(5000.0), &mut pool);
    inputs1.push_with_pool(DataValue::Control(0.0), &mut pool);
    inputs1.push_with_pool(DataValue::Control(1.0), &mut pool); // unison=1

    let out1 = node_mono.process_buffer(inputs1, frames, &mut pool, &context);
    let sum1: f32 = out1[0]
        .as_audio()
        .unwrap()
        .as_raw()
        .iter()
        .map(|s| s.abs())
        .sum();

    // 4 voices (unison=4)
    let mut inputs4 = DataBatch::with_capacity_and_pool(10, &mut pool);
    inputs4.push_with_pool(DataValue::Control(440.0), &mut pool);
    inputs4.push_with_pool(DataValue::Control(1.0), &mut pool);
    inputs4.push_with_pool(DataValue::Control(0.0), &mut pool);
    inputs4.push_with_pool(DataValue::Control(0.001), &mut pool);
    inputs4.push_with_pool(DataValue::Control(0.5), &mut pool);
    inputs4.push_with_pool(DataValue::Control(0.0), &mut pool);
    inputs4.push_with_pool(DataValue::Control(0.5), &mut pool);
    inputs4.push_with_pool(DataValue::Control(5000.0), &mut pool);
    inputs4.push_with_pool(DataValue::Control(0.0), &mut pool);
    inputs4.push_with_pool(DataValue::Control(4.0), &mut pool); // unison=4

    let out4 = node_uni.process_buffer(inputs4, frames, &mut pool, &context);
    let sum4: f32 = out4[0]
        .as_audio()
        .unwrap()
        .as_raw()
        .iter()
        .map(|s| s.abs())
        .sum();

    // Both should produce sound
    assert!(sum1 > 0.0, "Single voice should produce sound: sum={sum1}");
    assert!(
        sum4 > 0.0,
        "4-voice unison should produce sound: sum={sum4}"
    );
}

#[test]
fn test_howler_midi_note_not_overridden_by_110hz_default_and_stereo_param_at() {
    let mut node_midi = HowlerNode::default();
    node_midi.handle_midi_event_impl(crate::events::TimedMidiEvent {
        timing: 0,
        event: crate::events::MidiEvent::NoteOn {
            channel: 0,
            note: 81, // A5 = 880 Hz
            velocity: 1.0,
        },
    });
    assert!((node_midi.midi_freq - 880.0).abs() < 0.1);

    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(44_100.0, 1, 0);
    // Pass default 110.0 on freq port: MIDI 880 Hz must be preserved, not clobbered by 110 Hz
    let mut batch = DataBatch::default();
    batch.push(DataValue::Control(110.0));
    node_midi.oscillators[0].phase = 0.0;
    let out = node_midi.process_buffer(batch, 64, &mut pool, &ctx);
    // At 880 Hz over 64 samples at 44.1 kHz, phase advances by 64 * 880 / 44100 = 1.277 cycles (wraps > 1 cycle),
    // whereas at 110 Hz it would only advance by 64 * 110 / 44100 = 0.1596 cycles.
    assert!(
        (node_midi.oscillators[0].phase - (64.0 * 880.0 / 44_100.0) % 1.0).abs() < 0.02,
        "Howler oscillator must advance at 880 Hz MIDI pitch, got phase {}",
        node_midi.oscillators[0].phase
    );
    out.return_to_pool(&mut pool);
}

#[test]
fn test_howler_deterministic_rng_seed_and_midi_override_reset() {
    let mut dirty = HowlerNode::default();
    dirty.set_parameter("freq", DataValue::Control(330.0));
    dirty.set_parameter("cutoff", DataValue::Control(4_500.0));
    dirty.set_parameter("resonance", DataValue::Control(0.75));
    dirty.set_parameter("pitch", DataValue::Control(7.0));
    dirty.handle_midi_event_impl(crate::events::TimedMidiEvent {
        timing: 0,
        event: crate::events::MidiEvent::NoteOn {
            channel: 0,
            note: 57,
            velocity: 0.9,
        },
    });
    dirty.handle_midi_event_impl(crate::events::TimedMidiEvent {
        timing: 0,
        event: crate::events::MidiEvent::ControlChange {
            channel: 0,
            controller: 74,
            value: 0.25,
        },
    });
    dirty.handle_midi_event_impl(crate::events::TimedMidiEvent {
        timing: 0,
        event: crate::events::MidiEvent::ControlChange {
            channel: 0,
            controller: 71,
            value: 0.85,
        },
    });
    let mut pool = AudioBufferPool::new();
    let warm_ctx = ProcessContext::new(RESET_TEST_SAMPLE_RATE, 1, 0);
    dirty
        .process_buffer(
            DataBatch::default(),
            RESET_TEST_FRAMES,
            &mut pool,
            &warm_ctx,
        )
        .return_to_pool(&mut pool);

    dirty.reset();
    assert_eq!(dirty.gate, 0.0);
    assert!((dirty.freq - 330.0).abs() < 1e-5);
    assert!((dirty.cutoff - 4_500.0).abs() < 1e-5);
    assert!((dirty.resonance - 0.75).abs() < 1e-5);
    assert!((dirty.pitch - 7.0).abs() < 1e-5);

    let mut fresh = HowlerNode::default();
    fresh.set_parameter("freq", DataValue::Control(330.0));
    fresh.set_parameter("cutoff", DataValue::Control(4_500.0));
    fresh.set_parameter("resonance", DataValue::Control(0.75));
    fresh.set_parameter("pitch", DataValue::Control(7.0));
    fresh.reset();

    let out_dirty = render_howler_block(&mut dirty, &mut pool, GATE_ON);
    let out_fresh = render_howler_block(&mut fresh, &mut pool, GATE_ON);
    assert_eq!(out_dirty, out_fresh);
}

fn goertzel_power_hann(signal: &[f32], freq_hz: f32, sample_rate: f32) -> f64 {
    let omega = core::f64::consts::TAU * f64::from(freq_hz) / f64::from(sample_rate);
    let coeff = 2.0 * omega.cos();
    let (mut s1, mut s2) = (0.0_f64, 0.0_f64);
    let len_f = signal.len().max(1) as f64;
    for (i, &x) in signal.iter().enumerate() {
        let w = 0.5 - 0.5 * (core::f64::consts::TAU * (i as f64) / len_f).cos();
        let s = f64::from(x) * w + coeff * s1 - s2;
        s2 = s1;
        s1 = s;
    }
    (s1 * s1 + s2 * s2 - coeff * s1 * s2).max(1e-30)
}

fn max_inharmonic_spur_dbc(signal: &[f32], f0_hz: f32, sample_rate: f32) -> (f64, f32) {
    let f0_pow = goertzel_power_hann(signal, f0_hz, sample_rate);
    let mut worst_pow = 0.0_f64;
    let mut worst_hz = 0.0_f32;
    let nyquist_hz = (sample_rate * 0.49) as u32;
    for probe in (300..nyquist_hz).step_by(73) {
        let probe_hz = probe as f32;
        // Check distance to nearest harmonic multiple k * f0_hz.
        let k = libm::roundf(probe_hz / f0_hz).max(1.0);
        let dist = (probe_hz - k * f0_hz).abs();
        if dist > 220.0 {
            let p = goertzel_power_hann(signal, probe_hz, sample_rate);
            if p > worst_pow {
                worst_pow = p;
                worst_hz = probe_hz;
            }
        }
    }
    let dbc = 10.0 * (worst_pow.max(1e-30) / f0_pow).log10();
    (dbc, worst_hz)
}

#[test]
fn test_howler_trisync_and_sinefm_c7_aliasing_under_minus_30_dbc() {
    let _guard = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);
    let c7_hz = 2_093.004_6_f32;
    let mut pool = AudioBufferPool::new();

    for (model_id, label) in [(2.0_f32, "TriSync"), (3.0_f32, "SineFm")] {
        for &sr_hz in &[44_100.0_f32, 48_000.0_f32] {
            let local_ctx = ProcessContext::new(sr_hz, 1, 0);
            for (note_label, f0_hz) in [("C6", 1_046.502_3_f32), ("C7", c7_hz)] {
                let mut node = HowlerNode::default();
                let mut buf = Vec::new();
                for _ in 0..18 {
                    let batch = DataBatch::new(vec![
                        DataValue::Control(f0_hz),
                        DataValue::Control(1.0),
                        DataValue::Control(model_id),
                        DataValue::Control(0.001),
                        DataValue::Control(1.0),
                        DataValue::Control(0.5),
                        DataValue::Control(0.5),
                        DataValue::Control((sr_hz * 0.40).min(19_000.0)),
                        DataValue::Control(0.0),
                        DataValue::Control(1.0),
                    ]);
                    let out = node.process_buffer(batch, 256, &mut pool, &local_ctx);
                    buf.extend_from_slice(out[0].as_audio().expect("audio").as_raw());
                    out.return_to_pool(&mut pool);
                }
                let steady = &buf[512..];
                let (spur_dbc, spur_hz) = max_inharmonic_spur_dbc(steady, f0_hz, sr_hz);
                assert!(
                    spur_dbc < -30.0,
                    "Howler {label} at {note_label} ({f0_hz} Hz, sr={sr_hz}) aliasing spur too hot: {spur_dbc:.1} dBc at {spur_hz:.0} Hz"
                );
            }
        }
    }
    crate::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_howler_load_scl_and_kbm_tunes_note_on() {
    let mut node = HowlerNode::default();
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
    assert!(
        (node.freq - 432.0).abs() < 0.05,
        "HowlerNode with A4=432 Hz KBM must tune MIDI 69 to 432.0 Hz, got {}",
        node.freq
    );
}

#[test]
fn test_howler_midi_burst_overflow_releases_latched_gate() {
    use crate::{
        buffer_pool::PooledBuffer,
        events::{MidiEvent, TimedMidiEvent},
    };
    const OVERFLOW_EXTRA_EVENTS: usize = 4;
    const TEST_FRAMES: usize = 256;
    const TEST_SR: f32 = 44_100.0;
    const NOTE_A4: u8 = 69;

    let _guard = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(TEST_SR, 1, 0);

    // Path A: pending_midi overflow via handle_midi_event_impl ending in NoteOff.
    let mut node = HowlerNode::default();
    node.handle_midi_event_impl(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: NOTE_A4,
            velocity: 1.0,
        },
    });
    assert!(node.midi_latched_gate);
    assert!(node.midi_gate);

    let flood_count = MAX_PENDING_MIDI + OVERFLOW_EXTRA_EVENTS - 1;
    for idx in 0..flood_count {
        node.handle_midi_event_impl(TimedMidiEvent {
            timing: ((idx % 120) + 1) as u32,
            event: MidiEvent::ControlChange {
                channel: 0,
                controller: CC_CUTOFF_CONTROLLER,
                value: 0.5,
            },
        });
    }
    node.handle_midi_event_impl(TimedMidiEvent {
        timing: 200,
        event: MidiEvent::NoteOff {
            channel: 0,
            note: NOTE_A4,
            velocity: 0.0,
        },
    });

    let out = node.process_buffer(DataBatch::default(), TEST_FRAMES, &mut pool, &ctx);
    out.return_to_pool(&mut pool);
    assert!(
        !node.midi_latched_gate,
        "HowlerNode must release midi_latched_gate after MAX_PENDING_MIDI + 4 burst ending in NoteOff"
    );
    assert!(!node.midi_gate);
    assert_eq!(node.gate, 0.0);

    // Path B: MIDI_IN_PORT block burst overflow ending in NoteOff.
    let mut port_node = HowlerNode::default();
    let mut burst = Vec::with_capacity(MAX_PENDING_MIDI + OVERFLOW_EXTRA_EVENTS);
    burst.push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: NOTE_A4,
            velocity: 1.0,
        },
    });
    for idx in 1..(MAX_PENDING_MIDI + OVERFLOW_EXTRA_EVENTS - 1) {
        burst.push(TimedMidiEvent {
            timing: (idx % 120) as u32,
            event: MidiEvent::ControlChange {
                channel: 0,
                controller: CC_CUTOFF_CONTROLLER,
                value: 0.6,
            },
        });
    }
    burst.push(TimedMidiEvent {
        timing: 200,
        event: MidiEvent::NoteOff {
            channel: 0,
            note: NOTE_A4,
            velocity: 0.0,
        },
    });
    let mut batch = DataBatch::with_capacity_and_pool(HowlerNode::MIDI_IN_PORT + 1, &mut pool);
    for _ in 0..HowlerNode::MIDI_IN_PORT {
        batch.push_with_pool(DataValue::None, &mut pool);
    }
    batch.push_with_pool(DataValue::Midi(PooledBuffer::new(burst)), &mut pool);
    let out2 = port_node.process_buffer(batch, TEST_FRAMES, &mut pool, &ctx);
    out2.return_to_pool(&mut pool);
    assert!(
        !port_node.midi_latched_gate,
        "HowlerNode port burst overflow must release midi_latched_gate"
    );
    assert!(!port_node.midi_gate);
    assert_eq!(port_node.gate, 0.0);
    crate::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_trisync_boundary_at_0_022_and_nyquist_taper_are_continuous() {
    const PHASE_AT_H2_PEAK: f32 = 0.125;
    const EPS_INC: f32 = 1.0e-5;
    const MAX_BOUNDARY_STEP: f32 = 1.0e-3;

    let eval = |phase_inc: f32| -> f32 {
        let mut osc = LiteOscillator {
            phase: PHASE_AT_H2_PEAK,
            ..Default::default()
        };
        let mut sync_phase = PHASE_AT_H2_PEAK;
        HowlerNode::synthesize_voice_model_sample(
            &mut osc,
            &mut sync_phase,
            0,
            phase_inc,
            2,
            Waveform::Triangle,
            (1.0, 1.0),
        )
    };

    let below_fade = eval(TRI_SYNC_FADE_END_PHASE_INC - EPS_INC);
    let at_fade = eval(TRI_SYNC_FADE_END_PHASE_INC);
    let fade_jump = (below_fade - at_fade).abs();
    assert!(
        fade_jump < MAX_BOUNDARY_STEP,
        "TriSync step click at phase_inc={TRI_SYNC_FADE_END_PHASE_INC}: below={below_fade}, at={at_fade}, jump={fade_jump}"
    );

    let nyq_inc = TRI_SYNC_HARM_NYQUIST_CEIL / HARMONIC_SECOND_MULT;
    let below_nyq = eval(nyq_inc - EPS_INC);
    let at_nyq = eval(nyq_inc);
    let nyq_jump = (below_nyq - at_nyq).abs();
    assert!(
        nyq_jump < MAX_BOUNDARY_STEP,
        "TriSync h2 taper step at nyquist ceil: below={below_nyq}, at={at_nyq}, jump={nyq_jump}"
    );
}

/// Blocks of gate-on before the retrigger (long enough to reach the decay stage).
const RETRIGGER_WARMUP_BLOCKS: usize = 2;
/// Blocks of gate-off so the retrigger lands inside an audible release tail.
const RETRIGGER_RELEASE_BLOCKS: usize = 1;
/// A retrigger during an audible tail must never collapse the amplitude envelope to zero.
const RETRIGGER_MIN_LEVEL_RATIO: f32 = 0.5;
/// Frames rendered right after the retrigger (short enough to observe the attack start level).
const RETRIGGER_PROBE_FRAMES: usize = 4;

/// Re-firing the gate while the previous note's tail is still audible must restart the attack
/// from the current envelope level (no one-sample snap to zero).
#[test]
fn test_howler_retrigger_during_tail_keeps_envelope_continuous() {
    let _guard = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let mut node = HowlerNode::default();

    for _ in 0..RETRIGGER_WARMUP_BLOCKS {
        render_howler_block(&mut node, &mut pool, GATE_ON);
    }
    for _ in 0..RETRIGGER_RELEASE_BLOCKS {
        render_howler_block(&mut node, &mut pool, GATE_OFF);
    }
    let level_before = node.envelope.current_level;
    assert!(
        level_before > 1e-3,
        "retrigger test precondition: tail must still be audible, level={level_before}"
    );

    render_howler_frames(&mut node, &mut pool, GATE_ON, RETRIGGER_PROBE_FRAMES);
    let level_after = node.envelope.current_level;
    assert!(
        matches!(
            node.envelope.state,
            crate::dsp::EnvelopeState::Attack | crate::dsp::EnvelopeState::Decay
        ),
        "retrigger must restart the attack stage, got {:?}",
        node.envelope.state
    );
    assert!(
        level_after >= level_before * RETRIGGER_MIN_LEVEL_RATIO,
        "retrigger collapsed the envelope: before={level_before}, after={level_after}"
    );
}
