use alloc::sync::Arc;

use super::*;
use crate::{
    data_model::NodeState,
    graph::{DataValue, GraphNode},
};

#[test]
fn test_additive_partials_count_one_yields_single_partial() {
    let mut state = AdditiveState::default();
    state.set_parameter("partials_count", DataValue::Control(1.0));
    assert_eq!(state.partials_count, 1.0);
    assert!(state.magnitudes[1] > 0.0);
    assert!(
        state.magnitudes[2..]
            .iter()
            .all(|&m| m.abs() < f32::EPSILON)
    );
    let mut node = AdditiveNode::default();
    node.set_parameter("partials_count", DataValue::Control(1.0));
    assert_eq!(
        node.get_parameter("partials_count"),
        Some(DataValue::Control(1.0))
    );
}

#[test]
fn test_additive_state_default() {
    let state = AdditiveState::default();
    assert_eq!(state.magnitudes.len(), BINS);
    assert!(
        state.magnitudes[0].abs() < f32::EPSILON,
        "DC bin should be 0"
    );
    assert!(
        (state.magnitudes[1] - 1.0).abs() < f32::EPSILON,
        "First harmonic should be 1.0"
    );
    assert!((state.mix - 1.0).abs() < f32::EPSILON);
    assert!(state.blur.abs() < f32::EPSILON);
}

#[test]
fn test_additive_state_recompute_magnitudes_dc_is_zero() {
    let mut state = AdditiveState {
        fund: 1.0,
        tilt: 0.0,
        even_odd: 0.5,
        partials_count: 512.0,
        ..Default::default()
    };
    state.recompute_magnitudes();
    assert!(
        state.magnitudes[0].abs() < f32::EPSILON,
        "DC bin must always be 0"
    );
}

#[test]
fn test_additive_state_recompute_magnitudes_tilt_reduces_higher() {
    let mut state = AdditiveState {
        fund: 1.0,
        tilt: 1.0,
        even_odd: 0.5,
        partials_count: 100.0,
        ..Default::default()
    };
    state.recompute_magnitudes();
    if state.magnitudes.len() > 10 {
        assert!(
            state.magnitudes[2] > state.magnitudes[10],
            "With tilt=1.0, harmonic 2 ({}) should be louder than harmonic 10 ({})",
            state.magnitudes[2],
            state.magnitudes[10]
        );
    }
}

#[test]
fn test_additive_state_recompute_partials_count_clips() {
    let mut state = AdditiveState {
        fund: 1.0,
        tilt: 0.0,
        even_odd: 0.5,
        partials_count: 5.0,
        ..Default::default()
    };
    state.recompute_magnitudes();
    assert!(
        state.magnitudes[6].abs() < f32::EPSILON,
        "Bin 6 should be zero with partials_count=5, got {}",
        state.magnitudes[6]
    );
}

#[test]
fn test_additive_state_even_odd_all_even() {
    let mut state = AdditiveState {
        fund: 1.0,
        tilt: 0.0,
        even_odd: 1.0,
        partials_count: 20.0,
        ..Default::default()
    };
    state.recompute_magnitudes();
    assert!(
        state.magnitudes[1].abs() < f32::EPSILON,
        "Odd harmonic 1 should be zero with even_odd=1.0, got {}",
        state.magnitudes[1]
    );
    assert!(
        state.magnitudes[2] > 0.0,
        "Even harmonic 2 should be nonzero with even_odd=1.0"
    );
}

#[test]
fn test_additive_state_set_parameter() {
    let mut state = AdditiveState::default();
    state.set_parameter("mix", DataValue::Control(0.5));
    assert!((state.mix - 0.5).abs() < f32::EPSILON);

    state.set_parameter("blur", DataValue::Control(0.3));
    assert!((state.blur - 0.3).abs() < f32::EPSILON);
}

#[test]
fn test_additive_state_get_parameter() {
    let state = AdditiveState::default();
    let val = state.get_parameter("mix");
    assert!(val.is_some());
    assert_eq!(val.unwrap().as_control(), Some(1.0));

    assert!(state.get_parameter("nonexistent").is_none());
}

#[test]
fn test_additive_node_default() {
    let node = AdditiveNode::default();
    assert!((node.mix - 1.0).abs() < f32::EPSILON);
    assert!(node.blur.abs() < f32::EPSILON);
    assert!((node.freq - 440.0).abs() < f32::EPSILON);
    assert_eq!(node.magnitudes.len(), BINS);
}

#[test]
fn test_additive_node_active_voices_idle() {
    let node = AdditiveNode::default();
    assert_eq!(node.active_voices_impl(), 0);
}

#[test]
fn test_additive_node_poll_status_none() {
    let mut node = AdditiveNode::default();
    assert!(node.poll_status_impl().is_none());
}

#[test]
fn test_additive_command_set_magnitudes() {
    let mut node = AdditiveNode::default();
    let new_mags = vec![0.0; BINS];
    let cmd = AdditiveCommand::SetMagnitudes(new_mags);
    let msg = crate::graph::GraphMessage::Custom(Arc::new(cmd));
    node.handle_message_impl(msg);

    // All magnitudes should now be zero
    assert!(
        node.magnitudes.iter().all(|m| m.abs() < f32::EPSILON),
        "All magnitudes should be zero after SetMagnitudes(zeros)"
    );
}

#[test]
fn test_additive_hard_stop_resets_envelope() {
    let mut node = AdditiveNode::default();
    // Trigger the envelope
    node.env.trigger();
    assert_ne!(node.active_voices_impl(), 0);

    // Send HardStop
    node.handle_message_impl(crate::graph::GraphMessage::HardStop);
    assert_eq!(
        node.active_voices_impl(),
        0,
        "HardStop should reset envelope to idle"
    );
}

#[test]
fn test_tilt_produces_monotonically_decreasing_magnitudes() {
    let mut state = AdditiveState {
        tilt: 1.0,     // Strong tilt: higher harmonics should be quieter
        even_odd: 0.5, // Equal even and odd
        partials_count: 100.0,
        fund: 1.0,
        ..Default::default()
    };
    state.recompute_magnitudes();

    // After tilt, each successive harmonic should have <= magnitude
    // (when same parity, since even_odd=0.5 treats both equally)
    let mut prev_odd_mag = f32::MAX;
    for i in (1..50).step_by(2) {
        let mag = state.magnitudes[i];
        assert!(
            mag <= prev_odd_mag + f32::EPSILON,
            "Tilt=1.0: odd harmonic {i} magnitude ({mag}) should be <= previous ({prev_odd_mag})"
        );
        prev_odd_mag = mag;
    }
}

#[test]
fn test_even_odd_zero_kills_even_harmonics() {
    let mut state = AdditiveState {
        tilt: 0.0,
        even_odd: 0.0, // All odd, no even
        partials_count: 100.0,
        fund: 1.0,
        ..Default::default()
    };
    state.recompute_magnitudes();

    // Even harmonics (indices 2,4,6,...) should be zero
    for i in (2..50).step_by(2) {
        assert!(
            state.magnitudes[i].abs() < f32::EPSILON,
            "even_odd=0: even harmonic {i} should be 0, got {}",
            state.magnitudes[i]
        );
    }

    // Odd harmonics (indices 1,3,5,...) should be nonzero
    for i in (1..50).step_by(2) {
        assert!(
            state.magnitudes[i] > 0.0,
            "even_odd=0: odd harmonic {i} should be nonzero, got {}",
            state.magnitudes[i]
        );
    }
}

#[test]
fn test_partials_count_zero_zeroes_all_bins() {
    let mut state = AdditiveState {
        partials_count: 0.0,
        ..Default::default()
    };
    state.recompute_magnitudes();

    // All bins should be zero (partials_count=0 means no partials)
    for (i, &m) in state.magnitudes.iter().enumerate() {
        assert!(
            m.abs() < f32::EPSILON,
            "partials_count=0: bin {i} should be 0, got {m}"
        );
    }
}

#[test]
fn test_magnitude_clamping_within_bounds() {
    let mut state = AdditiveState {
        tilt: -2.0,    // Negative tilt = amplify higher harmonics
        even_odd: 1.0, // All even
        partials_count: 200.0,
        fund: 5.0, // High fundamental amplitude
        ..Default::default()
    };
    state.recompute_magnitudes();

    for (i, &m) in state.magnitudes.iter().enumerate() {
        assert!(
            (0.0..=1.0).contains(&m),
            "Magnitude at bin {i} should be in [0,1], got {m}"
        );
    }
}

#[test]
fn test_dc_bin_is_always_zero() {
    for tilt in [0.0_f32, 0.5, 1.0, -1.0] {
        let mut state = AdditiveState {
            tilt,
            fund: 2.0,
            ..Default::default()
        };
        state.recompute_magnitudes();

        assert!(
            state.magnitudes[0].abs() < f32::EPSILON,
            "DC bin (index 0) should always be zero, got {} (tilt={tilt})",
            state.magnitudes[0]
        );
    }
}

#[test]
fn test_additive_phase_accumulator_continuity() {
    let mut node = AdditiveNode::default();
    assert_eq!(node.phases.len(), BINS);
    for &p in &node.phases {
        assert_eq!(p, 0.0);
    }

    // Test non-FFT direct synthesis phase accumulation
    let mut pool = crate::graph::AudioBufferPool::new();
    let ctx = crate::graph::ProcessContext {
        channels: 1,
        sample_rate: 44100.0,
        ..crate::graph::ProcessContext::default()
    };

    let input_batch = crate::graph::DataBatch::new(vec![
        crate::graph::DataValue::Control(1.0),
        crate::graph::DataValue::Control(0.0),
        crate::graph::DataValue::Control(440.0),
        crate::graph::DataValue::Control(1.0),
    ]);
    let out = node.process_buffer(input_batch, 64, &mut pool, &ctx);
    assert_ne!(out.len(), 0);
    // All phases should remain finite and bounded
    for &p in &node.phases {
        assert!(
            (0.0..core::f32::consts::TAU).contains(&p),
            "Phase should be in [0, 2π), got {p}"
        );
    }
}

#[test]
fn test_additive_velocity_scaling() {
    let mut pool = crate::graph::AudioBufferPool::new();
    let ctx = crate::graph::ProcessContext {
        channels: 1,
        sample_rate: 44100.0,
        ..crate::graph::ProcessContext::default()
    };

    let render_peak = |vel: f32, pool: &mut crate::graph::AudioBufferPool| -> f32 {
        let mut node = AdditiveNode::default();
        node.handle_midi_event_impl(crate::events::TimedMidiEvent {
            timing: 0,
            event: crate::events::MidiEvent::NoteOn {
                channel: 0,
                note: 60,
                velocity: vel,
            },
        });
        let mut peak = 0.0_f32;
        for _ in 0..8 {
            let mut out = node.process_buffer(crate::graph::DataBatch::default(), 256, pool, &ctx);
            if let Some(crate::graph::DataValue::Audio(buf)) = out.first() {
                for &s in buf.as_raw() {
                    peak = peak.max(s.abs());
                }
            }
            out.clear(pool);
        }
        peak
    };

    let low_peak = render_peak(0.25, &mut pool);
    let high_peak = render_peak(1.0, &mut pool);
    assert!(
        high_peak > low_peak * 3.5,
        "High velocity peak ({high_peak}) should scale ~4x over low velocity peak ({low_peak})"
    );
}

#[test]
fn test_additive_blur_shimmer_phase_continuity_and_custom_state_downcast() {
    let mut state = AdditiveState {
        mix: 0.85,
        blur: 1.0,
        shimmer: 1.0,
        ..Default::default()
    };
    state.magnitudes.fill(0.0);
    state.magnitudes[2] = 1.0;

    let mut node = AdditiveNode::default();
    node.handle_message_impl(crate::graph::GraphMessage::Custom(Arc::new(state)));
    assert!((node.mix - 0.85).abs() < 1e-6);
    assert!((node.blur - 1.0).abs() < 1e-6);
    assert!((node.shimmer - 1.0).abs() < 1e-6);
    assert!((node.magnitudes[2] - 1.0).abs() < 1e-6);

    node.attack = 0.001;
    node.sustain = 1.0;
    node.handle_midi_event_impl(crate::events::TimedMidiEvent {
        timing: 0,
        event: crate::events::MidiEvent::NoteOn {
            channel: 0,
            note: 57, // 220 Hz -> bin 2 at 440 Hz
            velocity: 1.0,
        },
    });
    let mut pool = crate::graph::AudioBufferPool::new();
    let ctx = crate::graph::ProcessContext::new(44_100.0, 1, 0);
    let mut samples = Vec::new();
    for _ in 0..4 {
        let mut out = node.process_buffer(crate::graph::DataBatch::default(), 256, &mut pool, &ctx);
        if let Some(crate::graph::DataValue::Audio(buf)) = out.first() {
            samples.extend_from_slice(buf.as_raw());
        }
        out.clear(&mut pool);
    }
    assert!(node.mod_phase > 0.0);
    // Steady-state second derivative of 440 Hz bin 2 must have zero wrap spikes (< 0.015)
    let max_d2 = samples[128..]
        .windows(3)
        .map(|w| (w[2] - 2.0 * w[1] + w[0]).abs())
        .fold(0.0_f32, f32::max);
    assert!(
        max_d2 < 0.015,
        "blur/shimmer must not click at partial phase wraps, max_d2={max_d2}"
    );
    node.reset_impl();
    assert_eq!(node.mod_phase, 0.0);
}

#[test]
fn test_additive_four_voice_polyphony_and_per_note_release() {
    let mut node = AdditiveNode {
        attack: 0.002,
        sustain: 0.9,
        release: 0.05,
        ..Default::default()
    };
    let mut pool = crate::graph::AudioBufferPool::new();
    let ctx = crate::graph::ProcessContext::new(44_100.0, 2, 0);

    let chord_notes = [57u8, 64, 71, 76];
    for &note in &chord_notes {
        node.handle_midi_event_impl(crate::events::TimedMidiEvent {
            timing: 0,
            event: crate::events::MidiEvent::NoteOn {
                channel: 0,
                note,
                velocity: 0.9,
            },
        });
    }

    let mut out = node.process_buffer(crate::graph::DataBatch::default(), 256, &mut pool, &ctx);
    assert_eq!(
        node.active_voices_impl(),
        4,
        "4-note chord must allocate all 4 polyphonic voices"
    );
    let mut active_notes: Vec<u8> = node
        .voices
        .iter()
        .filter(|v| v.active)
        .map(|v| v.note)
        .collect();
    active_notes.sort_unstable();
    assert_eq!(active_notes, vec![57, 64, 71, 76]);

    if let Some(crate::graph::DataValue::Audio(buf)) = out.first() {
        let peak = buf.as_raw().iter().fold(0.0_f32, |m, &s| m.max(s.abs()));
        assert!(peak > 0.01 && peak <= 1.0, "4-voice chord peak={peak}");
    }
    out.clear(&mut pool);

    // Release 2 of the 4 notes and render past release time
    for &note in &[57u8, 64] {
        node.handle_midi_event_impl(crate::events::TimedMidiEvent {
            timing: 0,
            event: crate::events::MidiEvent::NoteOff {
                channel: 0,
                note,
                velocity: 0.0,
            },
        });
    }
    for _ in 0..24 {
        let mut block =
            node.process_buffer(crate::graph::DataBatch::default(), 256, &mut pool, &ctx);
        block.clear(&mut pool);
    }
    assert_eq!(
        node.active_voices_impl(),
        2,
        "2 voices should remain active after releasing 2 of 4 chord notes"
    );
}
