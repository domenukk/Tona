use alloc::{sync::Arc, vec::Vec};

use crate::{
    events::{MidiEvent, TimedMidiEvent},
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, LoopMode, ProcessContext},
    modules::sampler::{SampleData, SampleZone, SamplerNode},
};

const DRIFT_TEST_FRAMES: usize = 102_400;
const DRIFT_BLOCK_FRAMES: usize = 256;
const DRIFT_SAMPLE_LEN: usize = 300_000;
const MAX_ALLOWED_DRIFT_SAMPLES: f64 = 1.0;
const SRC_SAMPLE_RATE_44K1: f32 = 44_100.0;
const DST_SAMPLE_RATE_48K: f32 = 48_000.0;
const SEMITONES_PER_OCTAVE: f64 = 12.0;
const MIDI_NOTE_C4: u8 = 60;

fn run_sampler_drift_case(
    zone_sr: f32,
    engine_sr: f32,
    pitch_offset_st: f32,
    total_out_frames: usize,
) -> (f64, f64) {
    let mut node = SamplerNode::new(4);
    node.activate_impl(f64::from(engine_sr), DRIFT_BLOCK_FRAMES);
    node.pitch_offset = pitch_offset_st;
    node.attack = 0.0;
    node.decay = 0.0;
    node.sustain = 1.0;
    node.release = 0.5;

    let pcm: Vec<f32> = (0..DRIFT_SAMPLE_LEN)
        .map(|i| libm::sinf((i as f32) * 0.05) * 0.5)
        .collect();
    node.zones.push(SampleZone {
        data: SampleData::Ram(Arc::new(pcm)),
        channels: 1,
        sample_rate: zone_sr,
        root_note: MIDI_NOTE_C4,
        loop_mode: LoopMode::Off,
        ampeg_attack: Some(0.0),
        ampeg_decay: Some(0.0),
        ampeg_sustain: Some(1.0),
        ampeg_release: Some(0.5),
        ..SampleZone::default()
    });

    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(engine_sr, 2, 0);

    // Block 0 triggers note at frame 0.
    let mut midi = pool.get_midi_buffer();
    midi.push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: MIDI_NOTE_C4,
            velocity: 1.0,
        },
    });
    let mut first_inputs = DataBatch::default();
    first_inputs.push(DataValue::Midi(midi));
    let out0 = node.process_buffer(first_inputs, DRIFT_BLOCK_FRAMES, &mut pool, &ctx);
    out0.return_to_pool(&mut pool);

    let blocks = total_out_frames / DRIFT_BLOCK_FRAMES;
    for _ in 1..blocks {
        let out = node.process_buffer(DataBatch::default(), DRIFT_BLOCK_FRAMES, &mut pool, &ctx);
        out.return_to_pool(&mut pool);
    }

    let rendered_frames = blocks * DRIFT_BLOCK_FRAMES;
    let expected_rate = (f64::from(zone_sr) / f64::from(engine_sr))
        * 2.0_f64.powf(f64::from(pitch_offset_st) / SEMITONES_PER_OCTAVE);
    let expected_pos = (rendered_frames as f64) * expected_rate;
    let actual_pos = node.voices[0].pos;
    (actual_pos, expected_pos)
}

#[test]
fn test_sampler_q32_playhead_sub_sample_drift_over_100k_frames() {
    let cases: [(&str, f32, f32, f32); 4] = [
        (
            "+7st @ 48kHz",
            DST_SAMPLE_RATE_48K,
            DST_SAMPLE_RATE_48K,
            7.0,
        ),
        (
            "-5st @ 48kHz",
            DST_SAMPLE_RATE_48K,
            DST_SAMPLE_RATE_48K,
            -5.0,
        ),
        (
            "44.1kHz -> 48kHz @ 0st",
            SRC_SAMPLE_RATE_44K1,
            DST_SAMPLE_RATE_48K,
            0.0,
        ),
        (
            "44.1kHz -> 48kHz @ +7st",
            SRC_SAMPLE_RATE_44K1,
            DST_SAMPLE_RATE_48K,
            7.0,
        ),
    ];

    for (label, zone_sr, engine_sr, pitch_st) in cases {
        let (actual_pos, expected_pos) =
            run_sampler_drift_case(zone_sr, engine_sr, pitch_st, DRIFT_TEST_FRAMES);
        let drift = (actual_pos - expected_pos).abs();
        assert!(
            drift < MAX_ALLOWED_DRIFT_SAMPLES,
            "Sampler playhead drift for {label} over {DRIFT_TEST_FRAMES} frames must be < {MAX_ALLOWED_DRIFT_SAMPLES} samples, got drift={drift:.6} (actual={actual_pos:.6}, expected={expected_pos:.6})"
        );
    }
}

#[test]
fn test_sampler_q32_loop_ping_pong_reverse_and_extreme_inputs_stay_safe() {
    const LOOP_PCM_LEN: usize = 512;
    const BLOCK: usize = 128;

    let pcm: Vec<f32> = (0..LOOP_PCM_LEN)
        .map(|i| libm::sinf((i as f32) * 0.15) * 0.6)
        .collect();

    // 1. Forward loop, Reverse loop, and PingPong loop stay strictly within [loop_start, loop_end]
    for mode in [LoopMode::Forward, LoopMode::Reverse, LoopMode::PingPong] {
        let mut node = SamplerNode::new(4);
        node.activate_impl(f64::from(DST_SAMPLE_RATE_48K), BLOCK);
        node.zones.push(SampleZone {
            data: SampleData::Ram(Arc::new(pcm.clone())),
            channels: 1,
            sample_rate: DST_SAMPLE_RATE_48K,
            root_note: MIDI_NOTE_C4,
            loop_mode: mode,
            loop_start: 0.25,
            loop_end: 0.75,
            loop_crossfade_samples: 16,
            ..SampleZone::default()
        });
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext::new(DST_SAMPLE_RATE_48K, 2, 0);
        node.trigger_voice(MIDI_NOTE_C4, 1.0, 0);

        for _ in 0..32 {
            let out = node.process_buffer(DataBatch::default(), BLOCK, &mut pool, &ctx);
            let Some(DataValue::Audio(buf)) = out.get(0) else {
                panic!("Expected audio output for mode {mode:?}");
            };
            assert!(
                buf.as_raw().iter().all(|s| s.is_finite()),
                "Non-finite output in loop mode {mode:?}"
            );
            let v_pos = node.voices[0].pos;
            assert!(
                (128.0..=384.0).contains(&v_pos),
                "Playhead escaped loop bounds [128, 384] in mode {mode:?}: pos={v_pos}"
            );
            out.return_to_pool(&mut pool);
        }
    }

    // 2. Extreme inputs: zero-length loop, inverted loop, NaN/Inf/extreme speed, reverse past 0
    for (speed_val, pitch_val, loop_start, loop_end, mode) in [
        (0.0_f32, 0.0_f32, 0.5_f32, 0.5_f32, LoopMode::Forward),
        (1.0_f32, 0.0_f32, 0.5_f32, 0.5_f32, LoopMode::PingPong),
        (1.0_f32, 0.0_f32, 0.8_f32, 0.2_f32, LoopMode::Forward),
        (128.0_f32, 60.0_f32, 0.1_f32, 0.9_f32, LoopMode::PingPong),
        (f32::NAN, f32::NAN, 0.0_f32, 1.0_f32, LoopMode::Forward),
        (
            f32::INFINITY,
            f32::NEG_INFINITY,
            0.0_f32,
            1.0_f32,
            LoopMode::Reverse,
        ),
        (1.0_f32, 0.0_f32, 0.0_f32, 1.0_f32, LoopMode::Reverse),
    ] {
        let mut node = SamplerNode::new(4);
        node.activate_impl(f64::from(DST_SAMPLE_RATE_48K), BLOCK);
        node.speed = speed_val;
        node.pitch_offset = pitch_val;
        node.zones.push(SampleZone {
            data: SampleData::Ram(Arc::new(pcm.clone())),
            channels: 1,
            sample_rate: DST_SAMPLE_RATE_48K,
            root_note: MIDI_NOTE_C4,
            loop_mode: mode,
            loop_start,
            loop_end,
            ..SampleZone::default()
        });
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext::new(DST_SAMPLE_RATE_48K, 2, 0);
        node.trigger_voice(MIDI_NOTE_C4, 1.0, 0);
        if mode == LoopMode::Reverse {
            // Start right near sample 0 so reverse playback crosses below 0 immediately.
            node.voices[0].pos = 2.0;
        }
        for _ in 0..8 {
            let out = node.process_buffer(DataBatch::default(), BLOCK, &mut pool, &ctx);
            let Some(DataValue::Audio(buf)) = out.get(0) else {
                panic!("Expected audio output for extreme case");
            };
            assert!(
                buf.as_raw().iter().all(|s| s.is_finite()),
                "Non-finite output for speed={speed_val}, pitch={pitch_val}, mode={mode:?}"
            );
            assert!(
                node.voices[0].pos.is_finite(),
                "Voice position became non-finite for speed={speed_val}, pitch={pitch_val}"
            );
            out.return_to_pool(&mut pool);
        }
    }
}

#[test]
fn test_sampler_process_guards_non_positive_and_nan_context_sample_rate() {
    const PCM_LEN: usize = 512;
    const BLOCK: usize = 64;

    let pcm: Vec<f32> = (0..PCM_LEN)
        .map(|i| libm::sinf((i as f32) * 0.12) * 0.5)
        .collect();

    for bad_sr in [
        0.0_f64,
        -44_100.0,
        f64::NAN,
        f64::INFINITY,
        f64::NEG_INFINITY,
    ] {
        let mut node = SamplerNode::new(4);
        node.activate_impl(f64::from(DST_SAMPLE_RATE_48K), BLOCK);
        node.zones.push(SampleZone {
            data: SampleData::Ram(Arc::new(pcm.clone())),
            channels: 1,
            sample_rate: DST_SAMPLE_RATE_48K,
            root_note: MIDI_NOTE_C4,
            loop_mode: LoopMode::Forward,
            ..SampleZone::default()
        });

        let mut pool = AudioBufferPool::new();
        let mut ctx = ProcessContext::new(DST_SAMPLE_RATE_48K, 2, 0);
        ctx.sample_rate = bad_sr;
        node.trigger_voice(MIDI_NOTE_C4, 1.0, 0);

        for _ in 0..2 {
            let out = node.process_buffer(DataBatch::default(), BLOCK, &mut pool, &ctx);
            let Some(DataValue::Audio(buf)) = out.get(0) else {
                panic!("Expected audio buffer for context.sample_rate={bad_sr}");
            };
            assert!(
                node.engine_sample_rate.is_finite() && node.engine_sample_rate > 0.0,
                "context.sample_rate={bad_sr} poisoned engine_sample_rate to {}",
                node.engine_sample_rate
            );
            assert!(
                buf.as_raw().iter().all(|s| s.is_finite()),
                "Non-finite audio output when context.sample_rate={bad_sr}"
            );
            out.return_to_pool(&mut pool);
        }
    }
}
