use alloc::{sync::Arc, vec::Vec};

use super::*;
use crate::{
    dsp::DEFAULT_PADS,
    events::{MidiEvent, TimedMidiEvent},
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext},
};

const TEST_SR_HZ: f32 = 48_000.0;
const TEST_BLOCK_FRAMES: usize = 256;
const DRUM_RATE_TEST_BLOCKS: usize = 40;
const MAX_PITCH_RATIO_REL_ERR: f64 = 1.0e-5;
const SEMITONES_PER_OCTAVE: f64 = 12.0;

#[test]
fn test_drum_machine_pitch_ratio_matches_f64_pow2_within_1e_5() {
    const SAMPLE_LEN: usize = 128_000;
    const KICK_PAD: usize = PAD_IDX_KICK;
    let default_pitch = DEFAULT_PADS[KICK_PAD].pitch;
    let pcm = Arc::new(alloc::vec![0.25_f32; SAMPLE_LEN]);

    // Test fractional and non-octave semitone shifts via pad pitch & master_tune.
    // pitch_semitones = (pad_pitch - default_pitch) * 24.0 + (master_tune - 0.5) * 24.0
    let semitone_cases: [f32; 9] = [-11.0, -7.0, -5.0, -1.5, 0.0, 1.5, 5.0, 7.0, 11.0];

    for st in semitone_cases {
        let mut dm = DrumMachineNode::new();
        dm.activate_impl(f64::from(TEST_SR_HZ), TEST_BLOCK_FRAMES);
        dm.handle_message_impl(crate::graph::GraphMessage::LoadSample {
            note: NOTE_KICK,
            data: Arc::clone(&pcm),
            sample_rate: Some(TEST_SR_HZ),
            channels: Some(1),
            note_range: None,
            velocity_range: None,
            base_bpm: None,
            layer: 0,
        });
        dm.pad_bank.pad_pitches[KICK_PAD] = default_pitch;
        dm.pad_bank.pad_fines[KICK_PAD] = 0.5;
        dm.master_tune = 0.5 + st / 24.0;

        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext::new(TEST_SR_HZ, 2, 0);

        let mut midi = pool.get_midi_buffer();
        midi.push(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: NOTE_KICK,
                velocity: 1.0,
            },
        });
        let mut inputs = DataBatch::default();
        inputs.push(DataValue::Midi(midi));
        let out0 = dm.process_buffer(inputs, TEST_BLOCK_FRAMES, &mut pool, &ctx);
        out0.return_to_pool(&mut pool);

        for _ in 1..DRUM_RATE_TEST_BLOCKS {
            let out = dm.process_buffer(DataBatch::default(), TEST_BLOCK_FRAMES, &mut pool, &ctx);
            out.return_to_pool(&mut pool);
        }

        let total_frames = (DRUM_RATE_TEST_BLOCKS * TEST_BLOCK_FRAMES) as f64;
        let expected_ratio = 2.0_f64.powf(f64::from(st) / SEMITONES_PER_OCTAVE);
        assert!(
            !dm.active_samples.is_empty(),
            "Active drum sample should still be playing at st={st}"
        );
        let active = &dm.active_samples[0];
        let actual_pos = (active.start_pos as f64) + active.frac_pos;
        let measured_ratio = actual_pos / total_frames;
        let rel_err = (measured_ratio - expected_ratio).abs() / expected_ratio;
        assert!(
            rel_err < MAX_PITCH_RATIO_REL_ERR,
            "DrumMachine pitch ratio at {st:+.1}st drifted: measured={measured_ratio:.9}, expected={expected_ratio:.9}, rel_err={rel_err:.3e} (limit {MAX_PITCH_RATIO_REL_ERR:.1e})"
        );
    }
}

#[test]
fn test_drum_machine_q32_extreme_inputs_zero_nan_zero_panic() {
    let pcm: Vec<f32> = (0..1024)
        .map(|i| libm::sinf((i as f32) * 0.2) * 0.5)
        .collect();
    let pcm_arc = Arc::new(pcm);

    for (master_tune, pad_pitch, pad_fine, slice_start, slice_len) in [
        (0.5_f32, 0.5_f32, 0.5_f32, 0.0_f32, 0.0_f32),
        (1.0_f32, 1.5_f32, 1.0_f32, 0.99_f32, 0.01_f32),
        (0.0_f32, 0.0_f32, 0.0_f32, 0.5_f32, 0.5_f32),
        (f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 0.0_f32, 1.0_f32),
    ] {
        let mut dm = DrumMachineNode::new();
        dm.activate_impl(f64::from(TEST_SR_HZ), TEST_BLOCK_FRAMES);
        dm.handle_message_impl(crate::graph::GraphMessage::LoadSample {
            note: NOTE_KICK,
            data: Arc::clone(&pcm_arc),
            sample_rate: Some(TEST_SR_HZ),
            channels: Some(1),
            note_range: None,
            velocity_range: None,
            base_bpm: None,
            layer: 0,
        });
        dm.master_tune = master_tune;
        dm.pad_bank.pad_pitches[PAD_IDX_KICK] = pad_pitch;
        dm.pad_bank.pad_fines[PAD_IDX_KICK] = pad_fine;
        dm.pad_bank.pad_slice_starts[PAD_IDX_KICK] = slice_start;
        dm.pad_bank.pad_slice_lens[PAD_IDX_KICK] = slice_len;

        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext::new(TEST_SR_HZ, 2, 0);
        let mut midi = pool.get_midi_buffer();
        midi.push(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: NOTE_KICK,
                velocity: 1.0,
            },
        });
        let mut inputs = DataBatch::default();
        inputs.push(DataValue::Midi(midi));
        let out = dm.process_buffer(inputs, TEST_BLOCK_FRAMES, &mut pool, &ctx);
        let Some(DataValue::Audio(buf)) = out.get(0) else {
            panic!("Expected audio buffer from DrumMachineNode");
        };
        assert!(
            buf.as_raw().iter().all(|s| s.is_finite()),
            "Non-finite DrumMachine sample output for tune={master_tune}, pitch={pad_pitch}"
        );
        out.return_to_pool(&mut pool);
    }
}

#[test]
fn test_active_drum_sample_frac_pos_q32_synced_saturates_without_wrap() {
    const NEAR_ONE_ROUND_UP: f64 = 0.999_999_999_9;
    const HALF_Q32: u32 = 1_u32 << 31;

    let mut sample = ActiveDrumSample {
        note: NOTE_KICK,
        pad_idx: PAD_IDX_KICK,
        layer_idx: None,
        slice_start_pos: 0,
        start_pos: 0,
        frac_pos: 0.0,
        frac_pos_q32: 0,
        synced_frac_bits: 0.0_f64.to_bits(),
        delay_frames: 0,
        velocity: 1.0,
        lp_cutoff_hz: 20_000.0,
        lp_state: 0.0,
        decay_mult: 1.0,
        fading: false,
        fade_gain: 1.0,
        fade_step: 0.0,
        comp_smooth: 0.0,
    };

    for high_frac in [NEAR_ONE_ROUND_UP, 1.0_f64, 2.5_f64, f64::INFINITY] {
        sample.frac_pos = high_frac;
        assert_eq!(
            sample.frac_pos_q32_synced(),
            u32::MAX,
            "frac_pos={high_frac} must saturate to u32::MAX without wrapping to 0"
        );
    }

    for zero_frac in [-0.5_f64, f64::NEG_INFINITY, f64::NAN] {
        sample.frac_pos = zero_frac;
        assert_eq!(
            sample.frac_pos_q32_synced(),
            0,
            "frac_pos={zero_frac} must map to 0"
        );
    }

    sample.frac_pos = 0.5_f64;
    assert_eq!(sample.frac_pos_q32_synced(), HALF_Q32);
}
