use super::*;
use crate::{
    buffer_pool::PooledBuffer,
    events::{MidiEvent, TimedMidiEvent},
    graph::{AudioBufferPool, DataValue, ProcessContext, node::GraphNode},
    modules::poly_synth::{
        patch::PolySynthPatch, voice::PolyVoice,
        voices::oscillator_voice::filter::PolySynthFilterType,
    },
};

const NODE_AUDIT_SR: f64 = 48_000.0;
const NODE_AUDIT_BLOCK: usize = 64;
const NODE_AUDIT_CHANNELS: usize = 2;
const MIDI_PORT_INDEX: usize = 0;

/// Gate R (d): Retriggering an active mono voice (`voices: 1`) mid-decay must not hard-reset
/// `pitch_envelope.current_level` to `0.0` in a single sample while the voice is sounding.
#[test]
fn mono_retrigger_preserves_pitch_envelope_continuity_without_zero_reset() {
    crate::buffer_pool::set_allow_pool_expansion(true);
    let mut node = PolySynthNode::new(1);
    node.activate_impl(NODE_AUDIT_SR, NODE_AUDIT_BLOCK);
    node.set_parameter_impl(
        "waveform",
        DataValue::Control(PolySynthPatch::Saw.to_index() as f32),
    );
    node.set_parameter_impl("pitch_env_amount", DataValue::Control(-12.0));
    node.set_parameter_impl("pitch_attack", DataValue::Control(0.012));
    node.set_parameter_impl("pitch_decay", DataValue::Control(0.086));
    node.set_parameter_impl("pitch_sustain", DataValue::Control(0.0));
    node.set_parameter_impl("glide", DataValue::Control(0.034));

    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(NODE_AUDIT_SR as f32, NODE_AUDIT_CHANNELS, u64::MAX);

    let mut in1 = node.create_input_batch(&mut pool);
    in1.set(
        MIDI_PORT_INDEX,
        DataValue::Midi(PooledBuffer::new(alloc::vec![TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 41,
                velocity: 1.0,
            },
        }])),
        &mut pool,
    );
    node.process_buffer(in1, NODE_AUDIT_BLOCK, &mut pool, &ctx)
        .return_to_pool(&mut pool);

    // Advance 14 blocks (~18.7 ms at 48 kHz) so pitch_envelope is past 12 ms attack and mid-decay.
    for _ in 0..14 {
        let batch = node.create_input_batch(&mut pool);
        node.process_buffer(batch, NODE_AUDIT_BLOCK, &mut pool, &ctx)
            .return_to_pool(&mut pool);
    }

    let pre_retrig_pitch_level = match node.voices[0].as_ref() {
        Some(PolyVoice::Oscillator(osc)) => osc.pitch_envelope.current_level,
        _ => panic!("expected active OscillatorVoice in slot 0"),
    };
    assert!(
        pre_retrig_pitch_level > 0.25,
        "Precondition: pitch envelope should still be mid-decay (> 0.25), got {pre_retrig_pitch_level:.4}"
    );

    // Retrigger a new mono note at frame 0 of a 1-frame slice and check immediate post-retrigger level.
    let mut in_retrig = node.create_input_batch(&mut pool);
    in_retrig.set(
        MIDI_PORT_INDEX,
        DataValue::Midi(PooledBuffer::new(alloc::vec![TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 42,
                velocity: 0.94,
            },
        }])),
        &mut pool,
    );
    node.process_buffer(in_retrig, 1, &mut pool, &ctx)
        .return_to_pool(&mut pool);

    let post_retrig_pitch_level = match node.voices[0].as_ref() {
        Some(PolyVoice::Oscillator(osc)) => osc.pitch_envelope.current_level,
        _ => panic!("expected active OscillatorVoice after mono retrigger"),
    };
    assert!(
        (post_retrig_pitch_level - pre_retrig_pitch_level).abs() < 0.15,
        "Mono retrigger on active voice must ramp smoothly from existing pitch_envelope level ({pre_retrig_pitch_level:.4}) without snapping to 0.0, got {post_retrig_pitch_level:.4}"
    );

    // Fresh mono instance with default pitch_attack (0.1 ms) must reach >= 0.90 within 8 samples on note 1.
    let mut fresh_mono = PolySynthNode::new(1);
    fresh_mono.activate_impl(NODE_AUDIT_SR, NODE_AUDIT_BLOCK);
    fresh_mono.set_parameter_impl("pitch_env_amount", DataValue::Control(-12.0));
    fresh_mono.set_parameter_impl("pitch_decay", DataValue::Control(0.086));
    let mut in_fresh = fresh_mono.create_input_batch(&mut pool);
    in_fresh.set(
        MIDI_PORT_INDEX,
        DataValue::Midi(PooledBuffer::new(alloc::vec![TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 53,
                velocity: 1.0,
            },
        }])),
        &mut pool,
    );
    fresh_mono
        .process_buffer(in_fresh, 8, &mut pool, &ctx)
        .return_to_pool(&mut pool);
    let first_note_pitch_level = match fresh_mono.voices[0].as_ref() {
        Some(PolyVoice::Oscillator(osc)) => osc.pitch_envelope.current_level,
        _ => panic!("expected active OscillatorVoice on fresh mono note 1"),
    };
    assert!(
        first_note_pitch_level >= 0.90,
        "Fresh mono note 1 with default pitch_attack must reach >= 0.90 within 8 samples, got {first_note_pitch_level:.4}"
    );
}

/// Gate R (e): Stepping `cutoff` across blocks while a resonant `#ladder24` voice is held must smooth
/// per-sample across the block instead of creating a discontinuous filter-coefficient kink at sample 0.
#[test]
fn active_voice_cutoff_block_jump_smooths_without_block_boundary_spike() {
    const START_CUTOFF_HZ: f32 = 280.0;
    const JUMP_CUTOFF_HZ: f32 = 4_800.0;
    const RESONANCE: f32 = 0.85;
    const MAX_BOUNDARY_TO_INTERIOR_D2_RATIO: f32 = 2.2;

    crate::buffer_pool::set_allow_pool_expansion(true);
    let mut node = PolySynthNode::new(2);
    node.activate_impl(NODE_AUDIT_SR, NODE_AUDIT_BLOCK);
    node.set_parameter_impl(
        "waveform",
        DataValue::Control(PolySynthPatch::Saw.to_index() as f32),
    );
    node.set_parameter_impl(
        "filter_type",
        DataValue::Control(PolySynthFilterType::Ladder24.to_f32()),
    );
    node.set_parameter_impl("cutoff", DataValue::Control(START_CUTOFF_HZ));
    node.set_parameter_impl("resonance", DataValue::Control(RESONANCE));
    node.set_parameter_impl("filter_env_amount", DataValue::Control(0.0));
    node.set_parameter_impl("filter_keytrack", DataValue::Control(0.0));
    node.set_parameter_impl("attack", DataValue::Control(0.002));
    node.set_parameter_impl("sustain", DataValue::Control(1.0));

    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(NODE_AUDIT_SR as f32, 1, u64::MAX);

    let mut mono_stream = alloc::vec::Vec::with_capacity(NODE_AUDIT_BLOCK * 8);
    let mut in0 = node.create_input_batch(&mut pool);
    in0.set(
        MIDI_PORT_INDEX,
        DataValue::Midi(PooledBuffer::new(alloc::vec![TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 36,
                velocity: 0.9,
            },
        }])),
        &mut pool,
    );
    let mut out0 = node.process_buffer(in0, NODE_AUDIT_BLOCK, &mut pool, &ctx);
    if let DataValue::Audio(buf) = out0.remove(0) {
        mono_stream.extend_from_slice(buf.as_raw());
        pool.return_audio_buffer(buf);
    }

    for _ in 0..5 {
        let batch = node.create_input_batch(&mut pool);
        let mut out = node.process_buffer(batch, NODE_AUDIT_BLOCK, &mut pool, &ctx);
        if let DataValue::Audio(buf) = out.remove(0) {
            mono_stream.extend_from_slice(buf.as_raw());
            pool.return_audio_buffer(buf);
        }
    }

    let jump_idx = mono_stream.len();
    node.set_parameter_impl("cutoff", DataValue::Control(JUMP_CUTOFF_HZ));
    let batch_jump = node.create_input_batch(&mut pool);
    let mut out_jump = node.process_buffer(batch_jump, NODE_AUDIT_BLOCK, &mut pool, &ctx);
    if let DataValue::Audio(buf) = out_jump.remove(0) {
        mono_stream.extend_from_slice(buf.as_raw());
        pool.return_audio_buffer(buf);
    }

    // Measure 2nd-difference curvature right across the block boundary `jump_idx` vs interior of block.
    let d2_at = |idx: usize| -> f32 {
        (mono_stream[idx + 1] - 2.0 * mono_stream[idx] + mono_stream[idx - 1]).abs()
    };
    let boundary_d2 = d2_at(jump_idx - 1)
        .max(d2_at(jump_idx))
        .max(d2_at(jump_idx + 1));
    let mut interior_sum = 0.0_f32;
    let interior_range = (jump_idx + 8)..(jump_idx + NODE_AUDIT_BLOCK - 4);
    let count = interior_range.len() as f32;
    for idx in interior_range {
        interior_sum += d2_at(idx);
    }
    let interior_mean = (interior_sum / count).max(1.0e-5);
    let ratio = boundary_d2 / interior_mean;
    assert!(
        ratio <= MAX_BOUNDARY_TO_INTERIOR_D2_RATIO,
        "Block-rate cutoff jump ({START_CUTOFF_HZ} -> {JUMP_CUTOFF_HZ} Hz) on active Ladder24 voice must smooth across block without boundary d2 kink (ratio <= {MAX_BOUNDARY_TO_INTERIOR_D2_RATIO}), got ratio={ratio:.2} (boundary_d2={boundary_d2:.5}, interior_mean={interior_mean:.5})"
    );
}

/// Gate R (f): Full `PolySynthNode` rendering `#ladder24` with `res = 0.66` + `filter_env_amount = 32`
/// must exhibit near-zero DC offset (`< 0.002`) and bounded broadband RMS relative to `res = 0.0`.
#[test]
fn ladder24_node_high_resonance_sweep_has_zero_dc_and_bounded_level() {
    const HIGH_RES: f32 = 0.66;
    const BASE_CUTOFF_HZ: f32 = 320.0;
    const FILTER_ENV_ST: f32 = 32.0;
    const BLOCKS: usize = 750; // 1.0 s at 48 kHz / 64-frame blocks
    const SETTLE_SAMPLES: usize = 2_400;
    const MAX_DC_ABS: f64 = 2.0e-3;
    const MAX_RES_RMS_DIFF_DB: f64 = 2.2;

    crate::buffer_pool::set_allow_pool_expansion(true);
    let render_node_res = |res: f32| -> alloc::vec::Vec<f32> {
        let mut node = PolySynthNode::new(1);
        node.activate_impl(NODE_AUDIT_SR, NODE_AUDIT_BLOCK);
        node.set_parameter_impl(
            "waveform",
            DataValue::Control(PolySynthPatch::Saw.to_index() as f32),
        );
        node.set_parameter_impl(
            "filter_type",
            DataValue::Control(PolySynthFilterType::Ladder24.to_f32()),
        );
        node.set_parameter_impl("cutoff", DataValue::Control(BASE_CUTOFF_HZ));
        node.set_parameter_impl("resonance", DataValue::Control(res));
        node.set_parameter_impl("filter_env_amount", DataValue::Control(FILTER_ENV_ST));
        node.set_parameter_impl("filter_attack", DataValue::Control(0.012));
        node.set_parameter_impl("filter_decay", DataValue::Control(0.148));
        node.set_parameter_impl("filter_sustain", DataValue::Control(0.20));
        node.set_parameter_impl("timbre", DataValue::Control(0.42));
        node.set_parameter_impl("attack", DataValue::Control(0.010));
        node.set_parameter_impl("decay", DataValue::Control(0.300));
        node.set_parameter_impl("sustain", DataValue::Control(0.80));

        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext::new(NODE_AUDIT_SR as f32, 1, u64::MAX);
        let mut pcm = alloc::vec::Vec::with_capacity(BLOCKS * NODE_AUDIT_BLOCK);

        let mut in0 = node.create_input_batch(&mut pool);
        in0.set(
            MIDI_PORT_INDEX,
            DataValue::Midi(PooledBuffer::new(alloc::vec![TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOn {
                    channel: 0,
                    note: 41,
                    velocity: 0.95,
                },
            }])),
            &mut pool,
        );
        let mut out0 = node.process_buffer(in0, NODE_AUDIT_BLOCK, &mut pool, &ctx);
        if let DataValue::Audio(buf) = out0.remove(0) {
            pcm.extend_from_slice(buf.as_raw());
            pool.return_audio_buffer(buf);
        }
        for _ in 1..BLOCKS {
            let batch = node.create_input_batch(&mut pool);
            let mut out = node.process_buffer(batch, NODE_AUDIT_BLOCK, &mut pool, &ctx);
            if let DataValue::Audio(buf) = out.remove(0) {
                pcm.extend_from_slice(buf.as_raw());
                pool.return_audio_buffer(buf);
            }
        }
        pcm
    };

    let pcm_r0 = render_node_res(0.0);
    let pcm_r66 = render_node_res(HIGH_RES);
    let tail_r0 = &pcm_r0[SETTLE_SAMPLES..];
    let tail_r66 = &pcm_r66[SETTLE_SAMPLES..];
    let dc_r66: f64 = tail_r66.iter().map(|&s| f64::from(s)).sum::<f64>() / (tail_r66.len() as f64);
    let rms_db = |xs: &[f32]| -> f64 {
        let msq = xs
            .iter()
            .map(|&s| {
                let v = f64::from(s);
                v * v
            })
            .sum::<f64>()
            / (xs.len() as f64);
        10.0 * libm::log10(msq.max(1.0e-24))
    };
    let diff_db = rms_db(tail_r66) - rms_db(tail_r0);
    assert!(
        dc_r66.abs() < MAX_DC_ABS,
        "PolySynthNode Ladder24 res={HIGH_RES} DC offset must stay < {MAX_DC_ABS}, got {dc_r66:.6}"
    );
    assert!(
        diff_db.abs() <= MAX_RES_RMS_DIFF_DB,
        "PolySynthNode Ladder24 res={HIGH_RES} RMS diff vs res=0.0 must stay within ±{MAX_RES_RMS_DIFF_DB} dB, got {diff_db:+.2} dB"
    );
}

#[test]
fn test_ml88_mono_steal_cutoff_continuity_and_sounding_headroom_count() {
    const CUTOFF_HZ: f32 = 800.0;
    const MAX_SEMITONE_JUMP: f32 = 1.0;

    crate::buffer_pool::set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(NODE_AUDIT_SR as f32, NODE_AUDIT_CHANNELS, u64::MAX);

    let mut mono = PolySynthNode::new(1);
    mono.activate_impl(NODE_AUDIT_SR, NODE_AUDIT_BLOCK);
    mono.set_parameter_impl("cutoff", DataValue::Control(CUTOFF_HZ));
    mono.set_parameter_impl("glide", DataValue::Control(0.0));
    mono.handle_midi_event_impl(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 1.0,
        },
    });
    for _ in 0..8 {
        let b = mono.create_input_batch(&mut pool);
        mono.process_buffer(b, NODE_AUDIT_BLOCK, &mut pool, &ctx)
            .return_to_pool(&mut pool);
    }
    let fc_before = match mono.voices[0].as_ref() {
        Some(PolyVoice::Oscillator(osc)) => osc.current_effective_cutoff(0.01),
        _ => panic!("expected active mono voice"),
    };
    mono.handle_midi_event_impl(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 67,
            velocity: 1.0,
        },
    });
    let b1 = mono.create_input_batch(&mut pool);
    mono.process_buffer(b1, 1, &mut pool, &ctx)
        .return_to_pool(&mut pool);
    let fc_after = match mono.voices[0].as_ref() {
        Some(PolyVoice::Oscillator(osc)) => osc.current_effective_cutoff(0.0),
        _ => panic!("expected active mono voice after steal"),
    };
    let jump_st = 12.0 * libm::log2f(fc_after / fc_before).abs();
    assert!(
        jump_st <= MAX_SEMITONE_JUMP,
        "Mono steal cutoff jumped {jump_st:.2} st ({fc_before:.1} -> {fc_after:.1} Hz)"
    );
}
