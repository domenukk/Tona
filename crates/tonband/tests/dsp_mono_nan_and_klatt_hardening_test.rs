#![cfg(feature = "all_modules")]

//! Gate R regression tests for mono-in-stereo DSP buffer sizing, RT pool clamping bounds,
//! non-finite (`NaN`/`±Inf`) state recovery, `ResonatorNode` lazy-gain & quad RT zero-alloc,
//! `PerformanceFxNode` disengage de-clicking, and `synthesize_klatt_formant_phrase` config safety.

use std::alloc::System;

use tonband::{
    buffer_pool::{AudioBufferPool, PooledBuffer, TEST_MUTEX},
    dsp::vocal_synth::{VocalSynthConfig, VoicePreset, synthesize_klatt_formant_phrase},
    events::{MidiEvent, TimedMidiEvent},
    graph::{AudioBuffer, DataBatch, DataValue, GraphNode, ProcessContext},
    modules::{
        live_looper::LiveLooperNode, performance_fx::PerformanceFxNode, resonator::ResonatorNode,
    },
    safety::{AuditAllocator, RealTimeGuard},
};

#[global_allocator]
static AUDIT_ALLOC: AuditAllocator<System> = AuditAllocator(System);

const SAMPLE_RATE: f32 = 44_100.0;
const MONO_CHANNELS: usize = 1;
const STEREO_CHANNELS: usize = 2;
const QUAD_CHANNELS: usize = 4;
const BLOCK_FRAMES: usize = 256;
const DISENGAGE_FADE_FRAMES: usize = 64;
const SINE_FREQ_HZ: f32 = 440.0;
const SWEEP_TEST_FREQ_HZ: f32 = 220.0;
const MAX_SMOOTH_BOUNDARY_STEP: f32 = 0.12;

fn make_pooled_mono_sine(
    pool: &mut AudioBufferPool,
    frames: usize,
    freq_hz: f32,
    start_frame: usize,
    amp: f32,
) -> AudioBuffer {
    let mut buf = pool.get_audio_buffer(frames, MONO_CHANNELS);
    let raw = buf.as_raw_mut();
    for (i, sample) in raw.iter_mut().enumerate().take(frames) {
        let t = (start_frame + i) as f32 / SAMPLE_RATE;
        *sample = amp * (core::f32::consts::TAU * freq_hz * t).sin();
    }
    buf
}

fn rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum_sq: f32 = samples.iter().map(|&s| s * s).sum();
    (sum_sq / (samples.len() as f32)).sqrt()
}

#[test]
fn test_perf_fx_mono_input_in_stereo_graph_preserves_pitch_and_full_block() {
    let _lock = TEST_MUTEX.lock();
    tonband::buffer_pool::set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(SAMPLE_RATE, STEREO_CHANNELS, 0);
    let mut node = PerformanceFxNode::default();

    // Active FX path with mix = 0.0 (`bitcrush = 1.0` forces active path while outputting dry_frame).
    let mono_in = make_pooled_mono_sine(&mut pool, BLOCK_FRAMES, SINE_FREQ_HZ, 0, 0.8);
    let expected_mono: Vec<f32> = mono_in.as_raw().to_vec();
    let mut batch = DataBatch::with_capacity_and_pool(11, &mut pool);
    batch.push_with_pool(DataValue::Audio(mono_in), &mut pool);
    batch.push_with_pool(DataValue::Control(0.0), &mut pool); // stutter
    batch.push_with_pool(DataValue::Control(0.0), &mut pool); // tape_stop
    batch.push_with_pool(DataValue::Control(1.0), &mut pool); // bitcrush (forces active path)
    for _ in 0..6 {
        batch.push_with_pool(DataValue::Control(0.0), &mut pool);
    }
    batch.push_with_pool(DataValue::Control(0.0), &mut pool); // mix = 0.0

    let out = node.process_buffer(batch, BLOCK_FRAMES, &mut pool, &ctx);
    let out_audio = out[0].as_audio().expect("stereo audio output");
    assert_eq!(out_audio.channels(), STEREO_CHANNELS);
    assert_eq!(out_audio.frames(), BLOCK_FRAMES);
    let raw = out_audio.as_raw();
    for (f, &expected) in expected_mono.iter().enumerate() {
        let l = raw[f * STEREO_CHANNELS];
        let r = raw[f * STEREO_CHANNELS + 1];
        assert!(
            (l - expected).abs() < 1.0e-5 && (r - expected).abs() < 1.0e-5,
            "Frame {f}: mono-in-stereo active path corrupted sample (expected={expected}, L={l}, R={r})"
        );
    }
    out.return_to_pool(&mut pool);

    // Also verify zero-RT-allocation mono-in-stereo processing under `AuditAllocator`.
    pool.ensure_warm(16);
    pool.set_expansion_policy(false);
    let rt_in = make_pooled_mono_sine(&mut pool, BLOCK_FRAMES, SINE_FREQ_HZ, 0, 0.5);
    let mut rt_batch = DataBatch::with_capacity_and_pool(4, &mut pool);
    rt_batch.push_with_pool(DataValue::Audio(rt_in), &mut pool);
    rt_batch.push_with_pool(DataValue::Control(0.0), &mut pool);
    rt_batch.push_with_pool(DataValue::Control(0.0), &mut pool);
    rt_batch.push_with_pool(DataValue::Control(1.0), &mut pool); // bitcrush active
    let rt_out = {
        let _rt = RealTimeGuard::new();
        node.process_buffer(rt_batch, BLOCK_FRAMES, &mut pool, &ctx)
    };
    assert_eq!(rt_out[0].as_audio().expect("audio").frames(), BLOCK_FRAMES);
    assert_eq!(
        rt_out[0].as_audio().expect("audio").channels(),
        STEREO_CHANNELS
    );
    rt_out.return_to_pool(&mut pool);
}

#[test]
fn test_live_looper_mono_input_in_stereo_graph_records_full_block_and_advances_cursor() {
    let _lock = TEST_MUTEX.lock();
    tonband::buffer_pool::set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(SAMPLE_RATE, STEREO_CHANNELS, 0);
    let mut looper = LiveLooperNode::new();
    looper.activate(f64::from(SAMPLE_RATE), BLOCK_FRAMES);

    // Record 1 block of 1-channel mono audio in a 2-channel stereo graph (`mix = 0.0` monitors dry).
    let mono_in = make_pooled_mono_sine(&mut pool, BLOCK_FRAMES, SINE_FREQ_HZ, 0, 0.75);
    let expected_mono: Vec<f32> = mono_in.as_raw().to_vec();
    let mut rec_batch = DataBatch::with_capacity_and_pool(6, &mut pool);
    rec_batch.push_with_pool(DataValue::Audio(mono_in), &mut pool);
    rec_batch.push_with_pool(DataValue::Control(1.0), &mut pool); // record = 1.0
    rec_batch.push_with_pool(DataValue::Control(0.0), &mut pool); // play = 0.0
    rec_batch.push_with_pool(DataValue::Control(1.0), &mut pool); // overdub = 1.0
    rec_batch.push_with_pool(DataValue::Control(0.0), &mut pool); // reverse = 0.0
    rec_batch.push_with_pool(DataValue::Control(0.0), &mut pool); // mix = 0.0 (100% dry monitor)
    let rec_out = looper.process_buffer(rec_batch, BLOCK_FRAMES, &mut pool, &ctx);
    let rec_raw = rec_out[0].as_audio().expect("audio").as_raw();
    let second_half_rms = rms(&rec_raw[BLOCK_FRAMES..]);
    assert!(
        second_half_rms > 0.4,
        "Mono-in-stereo LiveLooper dropped second half of block: rms={second_half_rms}"
    );
    for (f, &expected) in expected_mono.iter().enumerate() {
        let l = rec_raw[f * STEREO_CHANNELS];
        let r = rec_raw[f * STEREO_CHANNELS + 1];
        assert!(
            (l - expected).abs() < 1.0e-5 && (r - expected).abs() < 1.0e-5,
            "Looper monitor frame {f} mismatch: expected={expected}, L={l}, R={r}"
        );
    }
    rec_out.return_to_pool(&mut pool);

    // Stop recording -> transitions to playback (`mix = 1.0`) with silent mono input.
    let silent_mono = pool.get_audio_buffer_zeroed(BLOCK_FRAMES, MONO_CHANNELS);
    let mut play_batch = DataBatch::with_capacity_and_pool(6, &mut pool);
    play_batch.push_with_pool(DataValue::Audio(silent_mono), &mut pool);
    play_batch.push_with_pool(DataValue::Control(0.0), &mut pool); // record = 0.0
    play_batch.push_with_pool(DataValue::Control(1.0), &mut pool); // play = 1.0
    play_batch.push_with_pool(DataValue::Control(1.0), &mut pool); // overdub
    play_batch.push_with_pool(DataValue::Control(0.0), &mut pool); // reverse
    play_batch.push_with_pool(DataValue::Control(1.0), &mut pool); // mix = 1.0
    let play_out = looper.process_buffer(play_batch, BLOCK_FRAMES, &mut pool, &ctx);
    assert_eq!(
        looper.loop_length, BLOCK_FRAMES,
        "Full mono block in stereo graph must record {BLOCK_FRAMES} stereo frames, got {}",
        looper.loop_length
    );
    let play_raw = play_out[0].as_audio().expect("audio").as_raw();
    assert!(
        rms(&play_raw[BLOCK_FRAMES..]) > 0.35,
        "Playback with mono input in stereo graph must sustain across entire block"
    );
    assert!(
        looper.read_cursor.abs() < 1.0e-4,
        "Full-loop playback over {BLOCK_FRAMES} frames must wrap read_cursor back to 0.0, got {}",
        looper.read_cursor
    );
    play_out.return_to_pool(&mut pool);

    // Zero-RT-allocation mono-in-stereo playback under `AuditAllocator`.
    pool.ensure_warm(16);
    pool.set_expansion_policy(false);
    let rt_in = make_pooled_mono_sine(&mut pool, BLOCK_FRAMES, SINE_FREQ_HZ, 0, 0.5);
    let mut rt_batch = DataBatch::with_capacity_and_pool(3, &mut pool);
    rt_batch.push_with_pool(DataValue::Audio(rt_in), &mut pool);
    rt_batch.push_with_pool(DataValue::Control(0.0), &mut pool);
    rt_batch.push_with_pool(DataValue::Control(1.0), &mut pool);
    let rt_out = {
        let _rt = RealTimeGuard::new();
        looper.process_buffer(rt_batch, BLOCK_FRAMES, &mut pool, &ctx)
    };
    assert_eq!(rt_out[0].as_audio().expect("audio").frames(), BLOCK_FRAMES);
    rt_out.return_to_pool(&mut pool);
}

#[test]
fn test_resonator_respects_lazy_zero_gain_recovers_from_nan_and_quad_zero_rt_alloc() {
    let _lock = TEST_MUTEX.lock();
    tonband::buffer_pool::set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let ctx_stereo = ProcessContext::new(SAMPLE_RATE, STEREO_CHANNELS, 0);
    let mut node = ResonatorNode::default();
    node.activate(f64::from(SAMPLE_RATE), BLOCK_FRAMES);

    // 1. Upstream lazy `gain = 0.0` (e.g. `AmplifierNode(gain: 0.0)`) on non-silent raw samples.
    let mut muted_in = pool.get_audio_buffer(BLOCK_FRAMES, STEREO_CHANNELS);
    muted_in.as_raw_mut().fill(0.85);
    muted_in.set_gain(0.0);
    let mut muted_batch = DataBatch::with_capacity_and_pool(1, &mut pool);
    muted_batch.push_with_pool(DataValue::Audio(muted_in), &mut pool);
    let muted_out = node.process_buffer(muted_batch, BLOCK_FRAMES, &mut pool, &ctx_stereo);
    let muted_peak = muted_out[0]
        .as_audio()
        .expect("audio")
        .as_raw()
        .iter()
        .fold(0.0_f32, |acc, &s| acc.max(s.abs()));
    muted_out.return_to_pool(&mut pool);
    assert!(
        muted_peak < 1.0e-7 && node.active_voices_impl() == 0,
        "ResonatorNode must respect upstream lazy gain=0.0, got peak={muted_peak}"
    );

    // 2. Non-finite (`NaN` / `±Inf`) parameters, audio input, and audio-rate `freq` modulation.
    node.set_parameter("freq", DataValue::Control(f32::NAN));
    node.set_parameter("pitch", DataValue::Control(f32::INFINITY));
    node.set_parameter("decay", DataValue::Control(f32::NAN));
    node.set_parameter("damp", DataValue::Control(f32::NAN));
    node.set_parameter("bright", DataValue::Control(f32::NAN));
    node.set_parameter("material", DataValue::Control(f32::NAN));
    node.set_parameter("stiffness", DataValue::Control(f32::NAN));
    node.set_parameter("coupling", DataValue::Control(f32::NAN));

    let mut nan_audio = pool.get_audio_buffer(BLOCK_FRAMES, STEREO_CHANNELS);
    nan_audio.as_raw_mut()[0] = f32::NAN;
    nan_audio.as_raw_mut()[1] = f32::INFINITY;
    nan_audio.as_raw_mut()[2] = f32::NEG_INFINITY;
    let mut nan_freq_mod = pool.get_audio_buffer(BLOCK_FRAMES, MONO_CHANNELS);
    nan_freq_mod.as_raw_mut().fill(f32::NAN);
    nan_freq_mod.as_raw_mut()[1] = f32::INFINITY;

    let mut nan_batch = DataBatch::with_capacity_and_pool(9, &mut pool);
    nan_batch.push_with_pool(DataValue::Audio(nan_audio), &mut pool);
    nan_batch.push_with_pool(DataValue::Audio(nan_freq_mod), &mut pool);
    nan_batch.push_with_pool(DataValue::Control(f32::NAN), &mut pool); // structure
    nan_batch.push_with_pool(DataValue::Control(f32::INFINITY), &mut pool); // brightness
    nan_batch.push_with_pool(DataValue::Control(f32::NAN), &mut pool); // damping
    nan_batch.push_with_pool(DataValue::Control(f32::NAN), &mut pool); // position
    nan_batch.push_with_pool(DataValue::None, &mut pool); // midi
    nan_batch.push_with_pool(DataValue::Control(f32::NAN), &mut pool); // stiffness
    nan_batch.push_with_pool(DataValue::Control(f32::NAN), &mut pool); // coupling
    let nan_out = node.process_buffer(nan_batch, BLOCK_FRAMES, &mut pool, &ctx_stereo);
    for (idx, &s) in nan_out[0]
        .as_audio()
        .expect("audio")
        .as_raw()
        .iter()
        .enumerate()
    {
        assert!(
            s.is_finite(),
            "Resonator emitted non-finite sample at {idx}: {s}"
        );
    }
    nan_out.return_to_pool(&mut pool);

    // Subsequent clean NoteOn must still ring audibly and finitely.
    node.handle_midi_event_impl(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 69,
            velocity: 0.9,
        },
    });
    let clean_in = pool.get_audio_buffer_zeroed(BLOCK_FRAMES, STEREO_CHANNELS);
    let mut clean_batch = DataBatch::with_capacity_and_pool(1, &mut pool);
    clean_batch.push_with_pool(DataValue::Audio(clean_in), &mut pool);
    let clean_out = node.process_buffer(clean_batch, BLOCK_FRAMES, &mut pool, &ctx_stereo);
    let clean_raw = clean_out[0].as_audio().expect("audio").as_raw();
    assert!(clean_raw.iter().all(|s| s.is_finite()));
    assert!(
        rms(clean_raw) > 1.0e-4,
        "Resonator must recover cleanly after NaN spike"
    );
    clean_out.return_to_pool(&mut pool);

    // 3. Quad (`channels = 4`) zero-RT-alloc under `AuditAllocator` + zero DC-blocker ch2->ch0 aliasing.
    let mut quad_node = ResonatorNode::default();
    quad_node.activate(f64::from(SAMPLE_RATE), BLOCK_FRAMES);
    let ctx_quad = ProcessContext::new(SAMPLE_RATE, QUAD_CHANNELS, 0);
    pool.ensure_warm(16);
    pool.set_expansion_policy(false);

    let mut quad_in = pool.get_audio_buffer_zeroed(BLOCK_FRAMES, QUAD_CHANNELS);
    {
        let raw = quad_in.as_raw_mut();
        for f in 0..BLOCK_FRAMES {
            // Excite ONLY channel 2; channel 0 stays strictly 0.0!
            raw[f * QUAD_CHANNELS + 2] = if f < 8 { 0.8 } else { 0.0 };
        }
    }
    let mut quad_batch = DataBatch::with_capacity_and_pool(1, &mut pool);
    quad_batch.push_with_pool(DataValue::Audio(quad_in), &mut pool);
    let quad_out = {
        let _rt = RealTimeGuard::new();
        quad_node.process_buffer(quad_batch, BLOCK_FRAMES, &mut pool, &ctx_quad)
    };
    let quad_raw = quad_out[0].as_audio().expect("quad audio").as_raw();
    let mut ch0_peak = 0.0_f32;
    let mut ch2_peak = 0.0_f32;
    for f in 0..BLOCK_FRAMES {
        ch0_peak = ch0_peak.max(quad_raw[f * QUAD_CHANNELS].abs());
        ch2_peak = ch2_peak.max(quad_raw[f * QUAD_CHANNELS + 2].abs());
    }
    quad_out.return_to_pool(&mut pool);
    assert!(
        ch2_peak > 1.0e-4,
        "Excited channel 2 must ring, got {ch2_peak}"
    );
    assert!(
        ch0_peak < 1.0e-7,
        "Channel 2 DC-blocker state must NOT alias onto unexcited channel 0, got ch0_peak={ch0_peak}"
    );
}

#[test]
fn test_perf_fx_nan_recovery_and_disengage_declick() {
    let _lock = TEST_MUTEX.lock();
    tonband::buffer_pool::set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(SAMPLE_RATE, STEREO_CHANNELS, 0);
    let mut node = PerformanceFxNode::default();

    // 1. Poison attempt across SVF (`filter_sweep`, `lpf_sweep`) and `ReverbWashTank` (`avalanche`).
    node.set_parameter("lpf_sweep", DataValue::Control(1.0));
    let mut nan_in = pool.get_audio_buffer(BLOCK_FRAMES, STEREO_CHANNELS);
    nan_in.as_raw_mut().fill(f32::NAN);
    nan_in.as_raw_mut()[2] = f32::INFINITY;
    nan_in.as_raw_mut()[3] = f32::NEG_INFINITY;
    let mut nan_batch = DataBatch::with_capacity_and_pool(11, &mut pool);
    nan_batch.push_with_pool(DataValue::Audio(nan_in), &mut pool);
    nan_batch.push_with_pool(DataValue::Control(f32::NAN), &mut pool); // stutter
    nan_batch.push_with_pool(DataValue::Control(f32::INFINITY), &mut pool); // tape_stop
    nan_batch.push_with_pool(DataValue::Control(1.0), &mut pool); // bitcrush
    nan_batch.push_with_pool(DataValue::Control(1.0), &mut pool); // filter_sweep
    nan_batch.push_with_pool(DataValue::Control(0.75), &mut pool); // avalanche
    nan_batch.push_with_pool(DataValue::Control(f32::NAN), &mut pool); // reverse
    nan_batch.push_with_pool(DataValue::Control(f32::NAN), &mut pool); // stutter_div
    nan_batch.push_with_pool(DataValue::Control(f32::NAN), &mut pool); // gate
    nan_batch.push_with_pool(DataValue::Control(f32::NAN), &mut pool); // pitch_rise
    nan_batch.push_with_pool(DataValue::Control(f32::NAN), &mut pool); // mix
    let nan_out = node.process_buffer(nan_batch, BLOCK_FRAMES, &mut pool, &ctx);
    assert!(
        nan_out[0]
            .as_audio()
            .expect("audio")
            .as_raw()
            .iter()
            .all(|s| s.is_finite()),
        "PerformanceFxNode must never emit NaN/Inf on non-finite inputs"
    );
    nan_out.return_to_pool(&mut pool);

    node.set_parameter("lpf_sweep", DataValue::Control(0.0));
    for blk in 0..4 {
        let clean = make_pooled_mono_sine(
            &mut pool,
            BLOCK_FRAMES,
            SINE_FREQ_HZ,
            blk * BLOCK_FRAMES,
            0.7,
        );
        let mut batch = DataBatch::with_capacity_and_pool(6, &mut pool);
        batch.push_with_pool(DataValue::Audio(clean), &mut pool);
        batch.push_with_pool(DataValue::Control(0.0), &mut pool);
        batch.push_with_pool(DataValue::Control(0.0), &mut pool);
        batch.push_with_pool(DataValue::Control(0.0), &mut pool);
        batch.push_with_pool(DataValue::Control(1.0), &mut pool); // filter_sweep still on
        batch.push_with_pool(DataValue::Control(0.65), &mut pool); // avalanche still on
        let out = node.process_buffer(batch, BLOCK_FRAMES, &mut pool, &ctx);
        let raw = out[0].as_audio().expect("audio").as_raw();
        assert!(raw.iter().all(|s| s.is_finite()));
        if blk == 3 {
            assert!(
                rms(raw) > 0.05,
                "PerformanceFxNode must recover audible output after NaN"
            );
        }
        out.return_to_pool(&mut pool);
    }

    // 2. `filter_sweep` 1.0 -> 0.0 disengage de-click on continuous 220 Hz wave stopped near peak.
    let mut sweep_node = PerformanceFxNode::default();
    let ctx_mono = ProcessContext::new(SAMPLE_RATE, MONO_CHANNELS, 0);
    let mut frame_cursor = 0usize;
    for _ in 0..180 {
        let buf = make_pooled_mono_sine(
            &mut pool,
            BLOCK_FRAMES,
            SWEEP_TEST_FREQ_HZ,
            frame_cursor,
            0.85,
        );
        frame_cursor += BLOCK_FRAMES;
        let mut batch = DataBatch::with_capacity_and_pool(5, &mut pool);
        batch.push_with_pool(DataValue::Audio(buf), &mut pool);
        batch.push_with_pool(DataValue::Control(0.0), &mut pool);
        batch.push_with_pool(DataValue::Control(0.0), &mut pool);
        batch.push_with_pool(DataValue::Control(0.0), &mut pool);
        batch.push_with_pool(DataValue::Control(1.0), &mut pool); // filter_sweep = 1.0
        let out = sweep_node.process_buffer(batch, BLOCK_FRAMES, &mut pool, &ctx_mono);
        out.return_to_pool(&mut pool);
    }
    // Advance until dry input is near +0.85 peak so an unsmoothed 1.0 -> 0.0 toggle jumps > 0.5.
    let quarter_period = ((SAMPLE_RATE / SWEEP_TEST_FREQ_HZ) * 0.25) as usize;
    let align_len = quarter_period.max(16);
    let align_in =
        make_pooled_mono_sine(&mut pool, align_len, SWEEP_TEST_FREQ_HZ, frame_cursor, 0.85);
    frame_cursor += align_len;
    let mut align_batch = DataBatch::with_capacity_and_pool(5, &mut pool);
    align_batch.push_with_pool(DataValue::Audio(align_in), &mut pool);
    for _ in 0..3 {
        align_batch.push_with_pool(DataValue::Control(0.0), &mut pool);
    }
    align_batch.push_with_pool(DataValue::Control(1.0), &mut pool);
    let align_out = sweep_node.process_buffer(align_batch, align_len, &mut pool, &ctx_mono);
    let last_sweep_sample = *align_out[0]
        .as_audio()
        .expect("audio")
        .as_raw()
        .last()
        .expect("non-empty");
    align_out.return_to_pool(&mut pool);

    let off_in = make_pooled_mono_sine(
        &mut pool,
        BLOCK_FRAMES,
        SWEEP_TEST_FREQ_HZ,
        frame_cursor,
        0.85,
    );
    let expected_off: Vec<f32> = off_in.as_raw().to_vec();
    let mut off_batch = DataBatch::with_capacity_and_pool(5, &mut pool);
    off_batch.push_with_pool(DataValue::Audio(off_in), &mut pool);
    for _ in 0..4 {
        off_batch.push_with_pool(DataValue::Control(0.0), &mut pool); // filter_sweep = 0.0
    }
    let off_out = sweep_node.process_buffer(off_batch, BLOCK_FRAMES, &mut pool, &ctx_mono);
    let off_raw = off_out[0].as_audio().expect("audio").as_raw();
    let sweep_boundary_step = (off_raw[0] - last_sweep_sample).abs();
    assert!(
        sweep_boundary_step < MAX_SMOOTH_BOUNDARY_STEP,
        "filter_sweep 1.0->0.0 hard-stepped at boundary: step={sweep_boundary_step} (last={last_sweep_sample}, first={})",
        off_raw[0]
    );
    for i in DISENGAGE_FADE_FRAMES..BLOCK_FRAMES {
        assert!(
            (off_raw[i] - expected_off[i]).abs() < 1.0e-5,
            "filter_sweep must settle to exact passthrough after {DISENGAGE_FADE_FRAMES} samples at {i}"
        );
    }
    assert_eq!(
        sweep_node.ic1eq, [0.0; 2],
        "ic1eq must reset once sweep fade completes"
    );
    assert_eq!(
        sweep_node.ic2eq, [0.0; 2],
        "ic2eq must reset once sweep fade completes"
    );
    off_out.return_to_pool(&mut pool);

    // 3. `pitch_rise` 1.0 -> 0.0 disengage de-click.
    let mut riser_node = PerformanceFxNode::default();
    let mut r_cursor = 0usize;
    for _ in 0..32 {
        let buf =
            make_pooled_mono_sine(&mut pool, BLOCK_FRAMES, SWEEP_TEST_FREQ_HZ, r_cursor, 0.85);
        r_cursor += BLOCK_FRAMES;
        let mut batch = DataBatch::with_capacity_and_pool(1, &mut pool);
        batch.push_with_pool(DataValue::Audio(buf), &mut pool);
        let out = riser_node.process_buffer(batch, BLOCK_FRAMES, &mut pool, &ctx_mono);
        out.return_to_pool(&mut pool);
    }
    let mut last_riser_sample = 0.0_f32;
    let mut found_divergent_boundary = false;
    for _ in 0..80 {
        let buf =
            make_pooled_mono_sine(&mut pool, BLOCK_FRAMES, SWEEP_TEST_FREQ_HZ, r_cursor, 0.85);
        let next_dry = 0.85
            * (core::f32::consts::TAU
                * SWEEP_TEST_FREQ_HZ
                * ((r_cursor + BLOCK_FRAMES) as f32 / SAMPLE_RATE))
                .sin();
        r_cursor += BLOCK_FRAMES;
        let mut batch = DataBatch::with_capacity_and_pool(10, &mut pool);
        batch.push_with_pool(DataValue::Audio(buf), &mut pool);
        for _ in 0..8 {
            batch.push_with_pool(DataValue::Control(0.0), &mut pool);
        }
        batch.push_with_pool(DataValue::Control(1.0), &mut pool); // pitch_rise = 1.0
        let out = riser_node.process_buffer(batch, BLOCK_FRAMES, &mut pool, &ctx_mono);
        last_riser_sample = *out[0]
            .as_audio()
            .expect("audio")
            .as_raw()
            .last()
            .expect("non-empty");
        out.return_to_pool(&mut pool);
        if riser_node.pitch_rise_speed > 1.35 && (last_riser_sample - next_dry).abs() > 0.45 {
            found_divergent_boundary = true;
            break;
        }
    }
    assert!(
        found_divergent_boundary,
        "Must find divergent grain vs dry boundary"
    );

    let r_off_in =
        make_pooled_mono_sine(&mut pool, BLOCK_FRAMES, SWEEP_TEST_FREQ_HZ, r_cursor, 0.85);
    let expected_r_off: Vec<f32> = r_off_in.as_raw().to_vec();
    let mut r_off_batch = DataBatch::with_capacity_and_pool(10, &mut pool);
    r_off_batch.push_with_pool(DataValue::Audio(r_off_in), &mut pool);
    for _ in 0..9 {
        r_off_batch.push_with_pool(DataValue::Control(0.0), &mut pool); // pitch_rise = 0.0
    }
    let r_off_out = riser_node.process_buffer(r_off_batch, BLOCK_FRAMES, &mut pool, &ctx_mono);
    let r_off_raw = r_off_out[0].as_audio().expect("audio").as_raw();
    let riser_boundary_step = (r_off_raw[0] - last_riser_sample).abs();
    assert!(
        riser_boundary_step < MAX_SMOOTH_BOUNDARY_STEP,
        "pitch_rise 1.0->0.0 hard-stepped at boundary: step={riser_boundary_step} (last={last_riser_sample}, first={})",
        r_off_raw[0]
    );
    for i in DISENGAGE_FADE_FRAMES..BLOCK_FRAMES {
        assert!(
            (r_off_raw[i] - expected_r_off[i]).abs() < 1.0e-5,
            "pitch_rise must settle to exact passthrough after {DISENGAGE_FADE_FRAMES} samples at {i}"
        );
    }
    r_off_out.return_to_pool(&mut pool);
}

#[test]
fn test_klatt_formant_phrase_inf_and_nan_config_safety() {
    let syllables = vec![String::from("cy"), String::from("ber")];

    let inf_cfg = VocalSynthConfig {
        sample_rate: f32::INFINITY,
        syllable_duration_secs: f32::INFINITY,
        formant_shift_semitones: f32::INFINITY,
        breathiness_override: Some(f32::INFINITY),
        voice: VoicePreset::Choir,
        ..VocalSynthConfig::default()
    };
    let inf_vocal = synthesize_klatt_formant_phrase(&inf_cfg, syllables.clone());
    assert!(inf_vocal.sample_rate.is_finite() && inf_vocal.sample_rate >= 8_000.0);
    assert_ne!(inf_vocal.pcm.len(), 0);
    assert!(inf_vocal.pcm.iter().all(|s| s.is_finite()));
    assert!(rms(&inf_vocal.pcm) > 1.0e-3);
    assert!(
        inf_vocal
            .slices
            .iter()
            .all(|(a, b)| a.is_finite() && b.is_finite())
    );

    let nan_cfg = VocalSynthConfig {
        sample_rate: f32::NAN,
        syllable_duration_secs: f32::NAN,
        formant_shift_semitones: f32::NAN,
        breathiness_override: Some(f32::NAN),
        voice: VoicePreset::Nova,
        ..VocalSynthConfig::default()
    };
    let nan_vocal = synthesize_klatt_formant_phrase(&nan_cfg, syllables);
    assert!(nan_vocal.sample_rate.is_finite() && nan_vocal.sample_rate >= 8_000.0);
    assert_ne!(nan_vocal.pcm.len(), 0);
    assert!(
        nan_vocal.pcm.iter().all(|s| s.is_finite()),
        "NaN VocalSynthConfig must never produce NaN PCM samples"
    );
    assert!(rms(&nan_vocal.pcm) > 1.0e-3);

    // Multi-syllable phrase exceeding MAX_KLATT_TOTAL_FRAMES (16 * 768_000 = 12_288_000 > 11_520_000)
    // must scale/bound per-syllable frame counts without panicking OOB and keep slices in 0.0..=1.0!
    let long_syllables = vec![String::from("la"); 16];
    let long_cfg = VocalSynthConfig {
        sample_rate: 192_000.0,
        syllable_duration_secs: 4.0,
        ..VocalSynthConfig::default()
    };
    let long_vocal = synthesize_klatt_formant_phrase(&long_cfg, long_syllables);
    assert_ne!(long_vocal.pcm.len(), 0);
    assert!(long_vocal.pcm.iter().all(|s| s.is_finite()));
    assert_eq!(long_vocal.slices.len(), 16);
    assert!(
        long_vocal
            .slices
            .iter()
            .all(|&(a, b)| (0.0..=1.0).contains(&a) && (0.0..=1.0).contains(&b) && a <= b),
        "Klatt slices must remain monotonic within 0.0..=1.0: {:?}",
        long_vocal.slices
    );

    // Also verify PooledBuffer unused-import cleanliness in test module.
    let unit_buf = AudioBuffer::from_pooled(PooledBuffer::new(vec![0.0_f32; 2]), STEREO_CHANNELS);
    assert_eq!(unit_buf.frames(), 1);
}
