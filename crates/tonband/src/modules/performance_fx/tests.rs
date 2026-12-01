use super::*;
use crate::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext};

const TEST_FRAMES: usize = 128;
const SAMPLE_RATE: f32 = 44100.0;

struct PerformanceFxTestParams {
    stutter: f32,
    tape_stop: f32,
    bitcrush: f32,
    filter_sweep: f32,
    avalanche: f32,
    reverse: f32,
    stutter_div: f32,
    gate: f32,
    pitch_rise: f32,
}

impl Default for PerformanceFxTestParams {
    fn default() -> Self {
        Self {
            stutter: 0.0,
            tape_stop: 0.0,
            bitcrush: 0.0,
            filter_sweep: 0.0,
            avalanche: 0.0,
            reverse: 0.0,
            stutter_div: 2.0,
            gate: 0.0,
            pitch_rise: 0.0,
        }
    }
}

/// Helper: create a `DataBatch` with an audio input buffer containing a test tone,
/// and the given control values for the 7 `PerformanceFx` inputs.
fn make_inputs(
    pool: &mut AudioBufferPool,
    frames: usize,
    params: &PerformanceFxTestParams,
) -> DataBatch {
    // Generate a 1kHz sine test tone
    let mut audio_buf = pool.get_audio_buffer(frames, 1);
    let raw = audio_buf.as_raw_mut();
    for (i, sample) in raw.iter_mut().enumerate().take(frames) {
        *sample = libm::sinf(2.0 * core::f32::consts::PI * 1000.0 * i as f32 / SAMPLE_RATE);
    }

    let mut inputs = DataBatch::with_capacity_and_pool(10, pool);
    inputs.push_with_pool(DataValue::Audio(audio_buf), pool); // in
    inputs.push_with_pool(DataValue::Control(params.stutter), pool);
    inputs.push_with_pool(DataValue::Control(params.tape_stop), pool);
    inputs.push_with_pool(DataValue::Control(params.bitcrush), pool);
    inputs.push_with_pool(DataValue::Control(params.filter_sweep), pool);
    inputs.push_with_pool(DataValue::Control(params.avalanche), pool);
    inputs.push_with_pool(DataValue::Control(params.reverse), pool);
    inputs.push_with_pool(DataValue::Control(params.stutter_div), pool);
    inputs.push_with_pool(DataValue::Control(params.gate), pool);
    inputs.push_with_pool(DataValue::Control(params.pitch_rise), pool);
    inputs
}

fn output_abs_sum(outputs: &[DataValue]) -> f32 {
    let Some(buf) = outputs[0].as_audio() else {
        panic!("Output[0] was not an audio buffer: got {:?}", outputs[0]);
    };
    buf.as_raw().iter().map(|s| s.abs()).sum()
}

fn output_samples(outputs: &[DataValue]) -> Vec<f32> {
    let Some(buf) = outputs[0].as_audio() else {
        panic!("Output[0] was not an audio buffer: got {:?}", outputs[0]);
    };
    buf.as_raw().to_vec()
}

#[test]
fn test_perf_fx_dry_passthrough() {
    let mut node = PerformanceFxNode::default();
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(SAMPLE_RATE, 1, 0);

    let inputs = make_inputs(&mut pool, TEST_FRAMES, &PerformanceFxTestParams::default());
    let outputs = node.process_buffer(inputs, TEST_FRAMES, &mut pool, &context);

    let sum = output_abs_sum(&outputs);
    assert!(
        sum > 0.1,
        "Dry passthrough should preserve the signal: sum={sum}"
    );
}

#[test]
fn test_perf_fx_stutter_modifies_output() {
    const PRIME_FRAMES: usize = 128;
    let _mutex = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);
    let mut node = PerformanceFxNode::default();
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(SAMPLE_RATE, 1, 0);

    // Prime the stutter buffer (at 120 BPM / 1/8 note, stutter_length ≈ 11025 samples). Process multiple small blocks to exceed that threshold.
    for _ in 0..100 {
        let prime = make_inputs(&mut pool, PRIME_FRAMES, &PerformanceFxTestParams::default());
        node.process_buffer(prime, PRIME_FRAMES, &mut pool, &context);
    }

    // Now activate stutter — the read pointer region is filled with audio
    let inputs = make_inputs(
        &mut pool,
        TEST_FRAMES,
        &PerformanceFxTestParams {
            stutter: 1.0,
            ..PerformanceFxTestParams::default()
        },
    );
    let outputs = node.process_buffer(inputs, TEST_FRAMES, &mut pool, &context);

    let sum = output_abs_sum(&outputs);
    assert!(
        sum > 0.0,
        "Stutter should produce output (repeating captured audio): sum={sum}"
    );
    assert!(
        node.stutter_active,
        "Stutter should be active when toggled on"
    );
    crate::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_perf_fx_tape_stop_decelerates() {
    let _mutex = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);
    let mut node = PerformanceFxNode::default();
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(SAMPLE_RATE, 1, 0);

    // Prime
    let prime = make_inputs(&mut pool, TEST_FRAMES, &PerformanceFxTestParams::default());
    node.process_buffer(prime, TEST_FRAMES, &mut pool, &context);

    // Activate tape stop
    let inputs = make_inputs(
        &mut pool,
        TEST_FRAMES,
        &PerformanceFxTestParams {
            tape_stop: 1.0,
            ..PerformanceFxTestParams::default()
        },
    );
    node.process_buffer(inputs, TEST_FRAMES, &mut pool, &context);

    assert!(
        node.tape_active,
        "Tape should be active when tape_stop is on"
    );
    assert!(
        node.tape_speed < 1.0,
        "Tape speed should be decelerating: speed={}",
        node.tape_speed
    );
    crate::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_perf_fx_bitcrush_quantizes() {
    let mut node = PerformanceFxNode::default();
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(SAMPLE_RATE, 1, 0);

    // Dry output
    let dry_inputs = make_inputs(&mut pool, TEST_FRAMES, &PerformanceFxTestParams::default());
    let dry_out = node.process_buffer(dry_inputs, TEST_FRAMES, &mut pool, &context);
    let dry_samples = output_samples(&dry_out);

    // Reset and apply bitcrush
    let mut node2 = PerformanceFxNode::default();
    let crush_inputs = make_inputs(
        &mut pool,
        TEST_FRAMES,
        &PerformanceFxTestParams {
            bitcrush: 1.0,
            ..PerformanceFxTestParams::default()
        },
    );
    let crush_out = node2.process_buffer(crush_inputs, TEST_FRAMES, &mut pool, &context);
    let crush_samples = output_samples(&crush_out);

    // Bitcrushed signal should differ from dry (quantization changes values)
    let mut diff_count = 0;
    for (d, c) in dry_samples.iter().zip(crush_samples.iter()) {
        if (d - c).abs() > 0.001 {
            diff_count += 1;
        }
    }
    assert!(
        diff_count > 0,
        "Bitcrush should modify the signal from dry passthrough"
    );
}

#[test]
fn test_perf_fx_filter_sweep_attenuates() {
    let _mutex = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);
    let mut node = PerformanceFxNode::default();
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(SAMPLE_RATE, 1, 0);

    // Activate filter sweep (starts at 20Hz cutoff, should attenuate 1kHz tone)
    let inputs = make_inputs(
        &mut pool,
        TEST_FRAMES,
        &PerformanceFxTestParams {
            filter_sweep: 1.0,
            ..PerformanceFxTestParams::default()
        },
    );
    let outputs = node.process_buffer(inputs, TEST_FRAMES, &mut pool, &context);

    let sweep_sum = output_abs_sum(&outputs);

    // Dry passthrough for comparison
    let mut dry_node = PerformanceFxNode::default();
    let dry_inputs = make_inputs(&mut pool, TEST_FRAMES, &PerformanceFxTestParams::default());
    let dry_out = dry_node.process_buffer(dry_inputs, TEST_FRAMES, &mut pool, &context);
    let dry_sum = output_abs_sum(&dry_out);

    assert!(
        sweep_sum < dry_sum,
        "Filter sweep starting at 20Hz should attenuate 1kHz: sweep={sweep_sum}, dry={dry_sum}"
    );
    crate::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_perf_fx_avalanche_reverb_wash_tail_without_synthetic_noise() {
    let mut node = PerformanceFxNode::default();
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(SAMPLE_RATE, 1, 0);

    // 1. Pure silence input on unprimed tank must NOT inject synthetic white noise.
    let mut silent_buf = pool.get_audio_buffer(TEST_FRAMES, 1);
    silent_buf.as_raw_mut().fill(0.0);
    let mut silent_inputs = DataBatch::with_capacity_and_pool(10, &mut pool);
    silent_inputs.push_with_pool(DataValue::Audio(silent_buf), &mut pool);
    for _ in 0..4 {
        silent_inputs.push_with_pool(DataValue::Control(0.0), &mut pool);
    }
    silent_inputs.push_with_pool(DataValue::Control(0.6), &mut pool); // avalanche
    let silent_out = node.process_buffer(silent_inputs, TEST_FRAMES, &mut pool, &context);
    assert!(
        output_abs_sum(&silent_out) < 1e-6,
        "Avalanche wash must not inject synthetic white noise into pure silence"
    );
    silent_out.return_to_pool(&mut pool);

    // 2. Excite wash diffuser with musical tone, then feed silence and verify decaying wash tail.
    for _ in 0..32 {
        let inputs = make_inputs(
            &mut pool,
            TEST_FRAMES,
            &PerformanceFxTestParams {
                avalanche: 0.65,
                ..PerformanceFxTestParams::default()
            },
        );
        let out = node.process_buffer(inputs, TEST_FRAMES, &mut pool, &context);
        out.return_to_pool(&mut pool);
    }

    let mut tail_in = pool.get_audio_buffer(TEST_FRAMES, 1);
    tail_in.as_raw_mut().fill(0.0);
    let mut tail_batch = DataBatch::with_capacity_and_pool(10, &mut pool);
    tail_batch.push_with_pool(DataValue::Audio(tail_in), &mut pool);
    for _ in 0..4 {
        tail_batch.push_with_pool(DataValue::Control(0.0), &mut pool);
    }
    tail_batch.push_with_pool(DataValue::Control(0.65), &mut pool);
    let tail_out = node.process_buffer(tail_batch, TEST_FRAMES, &mut pool, &context);
    let tail_sum = output_abs_sum(&tail_out);
    tail_out.return_to_pool(&mut pool);
    assert!(
        tail_sum > 0.05,
        "Avalanche reverb wash must sustain a diffused tail after input cuts to silence: sum={tail_sum}"
    );
}

#[test]
fn test_perf_fx_reverse_reads_backwards() {
    let _mutex = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);
    let mut node = PerformanceFxNode::default();
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(SAMPLE_RATE, 1, 0);

    // Prime tape buffer with a known ascending ramp [1.0, 2.0, ..., TEST_FRAMES as f32]
    let mut prime = make_inputs(&mut pool, TEST_FRAMES, &PerformanceFxTestParams::default());
    if let Some(crate::graph::DataValue::Audio(buf)) = prime.get_mut(0) {
        for (i, s) in buf.as_raw_mut().iter_mut().enumerate() {
            *s = (i + 1) as f32;
        }
    }
    node.process_buffer(prime, TEST_FRAMES, &mut pool, &context);

    // Activate reverse via input port and verify samples are read strictly in descending order
    let inputs = make_inputs(
        &mut pool,
        TEST_FRAMES,
        &PerformanceFxTestParams {
            reverse: 1.0,
            ..PerformanceFxTestParams::default()
        },
    );
    let outputs = node.process_buffer(inputs, TEST_FRAMES, &mut pool, &context);

    let sum = output_abs_sum(&outputs);
    assert!(
        sum > 0.0,
        "Reverse should produce audio from the tape buffer: sum={sum}"
    );
    if let Some(crate::graph::DataValue::Audio(out_buf)) = outputs.get(0) {
        let out_slice = out_buf.as_raw();
        assert!(
            (out_slice[0] - TEST_FRAMES as f32).abs() < 1e-4,
            "First reversed sample should be last recorded ramp sample {}, got {}",
            TEST_FRAMES,
            out_slice[0]
        );
        assert!(
            (out_slice[1] - (TEST_FRAMES - 1) as f32).abs() < 1e-4,
            "Second reversed sample should be {}, got {}",
            TEST_FRAMES - 1,
            out_slice[1]
        );
        assert!(
            out_slice[0] > out_slice[TEST_FRAMES - 1],
            "Reversed ramp should be descending: first={} last={}",
            out_slice[0],
            out_slice[TEST_FRAMES - 1]
        );
    }
    crate::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_perf_fx_gate_chops_signal() {
    let _mutex = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);
    let mut node = PerformanceFxNode::default();
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(SAMPLE_RATE, 1, 0);

    // Activate gate effect
    let inputs = make_inputs(
        &mut pool,
        TEST_FRAMES,
        &PerformanceFxTestParams {
            gate: 1.0,
            ..PerformanceFxTestParams::default()
        },
    );
    let outputs = node.process_buffer(inputs, TEST_FRAMES, &mut pool, &context);
    let samples = output_samples(&outputs);

    // Gate should create alternating silence and signal regions
    let mut has_silence = false;
    let mut has_signal = false;
    for &s in &samples {
        if s.abs() < 0.001 {
            has_silence = true;
        } else {
            has_signal = true;
        }
    }
    assert!(
        has_silence && has_signal,
        "Gate should chop the signal into audible and silent regions"
    );
    crate::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_perf_fx_pitch_rise_accelerates() {
    let _mutex = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);
    let mut node = PerformanceFxNode::default();
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(SAMPLE_RATE, 1, 0);

    // Prime tape buffer
    for _ in 0..100 {
        let prime = make_inputs(&mut pool, TEST_FRAMES, &PerformanceFxTestParams::default());
        node.process_buffer(prime, TEST_FRAMES, &mut pool, &context);
    }

    // Activate pitch rise
    let inputs = make_inputs(
        &mut pool,
        TEST_FRAMES,
        &PerformanceFxTestParams {
            pitch_rise: 1.0,
            ..PerformanceFxTestParams::default()
        },
    );
    node.process_buffer(inputs, TEST_FRAMES, &mut pool, &context);

    assert!(
        node.pitch_rise_active,
        "Pitch rise should be active when toggled on"
    );
    assert!(
        node.pitch_rise_speed > 1.0,
        "Pitch rise speed should accelerate above 1.0: speed={}",
        node.pitch_rise_speed
    );
    crate::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_perf_fx_mix_wet_dry_blend() {
    let mut node = PerformanceFxNode::default();
    node.set_parameter("mix", DataValue::Control(0.0));
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(SAMPLE_RATE, 1, 0);

    let dry_inputs = make_inputs(&mut pool, TEST_FRAMES, &PerformanceFxTestParams::default());
    let mut dry_node = PerformanceFxNode::default();
    let dry_out = dry_node.process_buffer(dry_inputs, TEST_FRAMES, &mut pool, &context);
    let dry_samples = output_samples(&dry_out);

    let crush_inputs = make_inputs(
        &mut pool,
        TEST_FRAMES,
        &PerformanceFxTestParams {
            bitcrush: 1.0,
            ..PerformanceFxTestParams::default()
        },
    );
    let zero_mix_out = node.process_buffer(crush_inputs, TEST_FRAMES, &mut pool, &context);
    let zero_mix_samples = output_samples(&zero_mix_out);

    for (d, z) in dry_samples.iter().zip(zero_mix_samples.iter()) {
        assert!(
            (d - z).abs() < 1e-6,
            "mix=0.0 must output 100% dry signal even when bitcrush is active"
        );
    }
}

#[test]
fn test_perf_fx_pitch_rise_cap_continuity_and_filter_sweep_peak_ceiling() {
    let _mutex = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(SAMPLE_RATE, 1, 0);

    // 1. Prime tape buffer with a smooth 440 Hz tone, then run pitch_rise past the 2.5x speed cap
    // (~22,907 frames at 1.00004/sample) and verify zero Doppler step/click discontinuity.
    let mut riser_node = PerformanceFxNode::default();
    let block_frames = 512usize;
    let mut phase = 0.0_f32;
    let phase_inc = 440.0 / SAMPLE_RATE;

    for _ in 0..16 {
        let mut buf = pool.get_audio_buffer(block_frames, 1);
        for s in buf.as_raw_mut().iter_mut() {
            *s = 0.6 * libm::sinf(core::f32::consts::TAU * phase);
            phase = (phase + phase_inc) % 1.0;
        }
        let mut batch = DataBatch::with_capacity_and_pool(10, &mut pool);
        batch.push_with_pool(DataValue::Audio(buf), &mut pool);
        let out = riser_node.process_buffer(batch, block_frames, &mut pool, &context);
        out.return_to_pool(&mut pool);
    }

    let mut max_delta = 0.0_f32;
    let mut prev_sample: Option<f32> = None;
    for _ in 0..60 {
        let mut buf = pool.get_audio_buffer(block_frames, 1);
        for s in buf.as_raw_mut().iter_mut() {
            *s = 0.6 * libm::sinf(core::f32::consts::TAU * phase);
            phase = (phase + phase_inc) % 1.0;
        }
        let mut batch = DataBatch::with_capacity_and_pool(10, &mut pool);
        batch.push_with_pool(DataValue::Audio(buf), &mut pool);
        for _ in 0..8 {
            batch.push_with_pool(DataValue::Control(0.0), &mut pool);
        }
        batch.push_with_pool(DataValue::Control(1.0), &mut pool); // pitch_rise = 1.0
        let out = riser_node.process_buffer(batch, block_frames, &mut pool, &context);
        for &s in out[0].as_audio().expect("audio output").as_raw() {
            if let Some(prev) = prev_sample {
                max_delta = max_delta.max((s - prev).abs());
            }
            prev_sample = Some(s);
        }
        out.return_to_pool(&mut pool);
    }
    assert!(
        (riser_node.pitch_rise_speed - MAX_PITCH_RISE_SPEED).abs() < 1e-5,
        "pitch_rise must reach MAX_PITCH_RISE_SPEED, got {}",
        riser_node.pitch_rise_speed
    );
    assert!(
        max_delta < 0.25,
        "pitch_rise across 2.5x cap must remain click-free, got max_delta={max_delta}"
    );

    // 2. Verify resonant DJ filter_sweep stays bounded strictly < 0.98 on full-scale 1.0 input.
    let mut sweep_node = PerformanceFxNode::default();
    let mut max_peak = 0.0_f32;
    for _ in 0..90 {
        let inputs = make_inputs(
            &mut pool,
            block_frames,
            &PerformanceFxTestParams {
                filter_sweep: 1.0,
                ..PerformanceFxTestParams::default()
            },
        );
        let out = sweep_node.process_buffer(inputs, block_frames, &mut pool, &context);
        for &s in out[0].as_audio().expect("audio output").as_raw() {
            max_peak = max_peak.max(s.abs());
        }
        out.return_to_pool(&mut pool);
    }
    assert!(
        max_peak < 0.98,
        "Resonant filter_sweep must soft-clip safely below 0.98, got max_peak={max_peak}"
    );
    crate::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_perf_fx_embedded_buffer_caps_bounds_and_full_wrap_stability() {
    const MAX_EMBEDDED_FRAMES: usize = 22_050;
    const EMBEDDED_BLOCK_FRAMES: usize = 256;
    const EMBEDDED_WRAP_BLOCKS: usize = 260; // 66,560 frames (> 3x 22,050-frame wrap-around)

    const {
        assert!(EMBEDDED_STUTTER_FRAMES <= MAX_EMBEDDED_FRAMES);
        assert!(EMBEDDED_TAPE_FRAMES <= MAX_EMBEDDED_FRAMES);
        assert!(EMBEDDED_TAPE_FRAMES as f32 >= PITCH_RISE_INIT_OFFSET * 2.0);
    }

    let _mutex = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(SAMPLE_RATE, STEREO_CHANNELS, 0);

    let mut node = PerformanceFxNode::default();
    node.activate_impl(f64::from(SAMPLE_RATE), EMBEDDED_BLOCK_FRAMES);
    let ptr_stutter_before = node.stutter_buffer.as_ptr();
    let ptr_tape_before = node.tape_buffer.as_ptr();
    node.activate_impl(f64::from(SAMPLE_RATE), EMBEDDED_BLOCK_FRAMES);
    assert_eq!(node.stutter_buffer.as_ptr(), ptr_stutter_before);
    assert_eq!(node.tape_buffer.as_ptr(), ptr_tape_before);

    node.apply_embedded_buffer_caps();
    assert_eq!(
        node.stutter_buffer.len(),
        EMBEDDED_STUTTER_FRAMES * STEREO_CHANNELS
    );
    assert_eq!(
        node.stutter_buffer.capacity(),
        EMBEDDED_STUTTER_FRAMES * STEREO_CHANNELS
    );
    assert_eq!(
        node.tape_buffer.len(),
        EMBEDDED_TAPE_FRAMES * STEREO_CHANNELS
    );
    assert_eq!(
        node.tape_buffer.capacity(),
        EMBEDDED_TAPE_FRAMES * STEREO_CHANNELS
    );

    let mut phase = 0.0_f32;
    let phase_inc = 330.0 / SAMPLE_RATE;
    let mut non_zero_samples = 0usize;

    for blk in 0..EMBEDDED_WRAP_BLOCKS {
        let mut audio_buf = pool.get_audio_buffer(EMBEDDED_BLOCK_FRAMES, STEREO_CHANNELS);
        for frame in audio_buf.frames_iter_mut() {
            let s = 0.65 * libm::sinf(core::f32::consts::TAU * phase);
            frame[0] = s;
            frame[1] = -s;
            phase = (phase + phase_inc) % 1.0;
        }
        let stutter = if (20..90).contains(&blk) { 1.0 } else { 0.0 };
        let tape_stop = if (90..150).contains(&blk) { 1.0 } else { 0.0 };
        let reverse = if (150..210).contains(&blk) { 1.0 } else { 0.0 };
        let pitch_rise = if blk >= 210 { 1.0 } else { 0.0 };
        let stutter_div = (blk % 4) as f32;

        let mut batch = DataBatch::with_capacity_and_pool(11, &mut pool);
        batch.push_with_pool(DataValue::Audio(audio_buf), &mut pool);
        batch.push_with_pool(DataValue::Control(stutter), &mut pool);
        batch.push_with_pool(DataValue::Control(tape_stop), &mut pool);
        batch.push_with_pool(DataValue::Control(1.0), &mut pool); // bitcrush
        batch.push_with_pool(DataValue::Control(1.0), &mut pool); // filter_sweep
        batch.push_with_pool(DataValue::Control(0.95), &mut pool); // avalanche
        batch.push_with_pool(DataValue::Control(reverse), &mut pool);
        batch.push_with_pool(DataValue::Control(stutter_div), &mut pool);
        batch.push_with_pool(DataValue::Control(0.0), &mut pool); // gate
        batch.push_with_pool(DataValue::Control(pitch_rise), &mut pool);
        batch.push_with_pool(DataValue::Control(1.0), &mut pool); // mix

        let out = node.process_buffer(batch, EMBEDDED_BLOCK_FRAMES, &mut pool, &context);
        let Some(out_audio) = out[0].as_audio() else {
            panic!("Expected audio output on block {blk}");
        };
        for &sample in out_audio.as_raw() {
            assert!(
                sample.is_finite(),
                "Non-finite output at block {blk}: {sample}"
            );
            if sample.abs() > 1e-4 {
                non_zero_samples += 1;
            }
        }
        out.return_to_pool(&mut pool);
    }

    assert!(
        non_zero_samples > 1_000,
        "Embedded-capped PerformanceFxNode must produce non-silent audio, got {non_zero_samples} samples"
    );
    assert_eq!(
        node.stutter_buffer.capacity(),
        EMBEDDED_STUTTER_FRAMES * STEREO_CHANNELS,
        "process_buffer must never reallocate stutter_buffer beyond embedded cap"
    );
    assert_eq!(
        node.tape_buffer.capacity(),
        EMBEDDED_TAPE_FRAMES * STEREO_CHANNELS,
        "process_buffer must never reallocate tape_buffer beyond embedded cap"
    );
    crate::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_perf_fx_idle_contiguous_ring_write_matches_wrap_and_keeps_warm_history() {
    let mut node = PerformanceFxNode::default();
    node.apply_embedded_buffer_caps();
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(SAMPLE_RATE, STEREO_CHANNELS, 0);
    let frames = 256usize;

    // Push enough idle blocks to wrap EMBEDDED_TAPE_FRAMES (22,050) and EMBEDDED_STUTTER_FRAMES
    for blk in 0..90 {
        let mut buf = pool.get_audio_buffer(frames, STEREO_CHANNELS);
        for (i, frame) in buf.frames_iter_mut().enumerate() {
            let v = (((blk * frames + i) % 1024) as f32) / 1024.0;
            frame[0] = v;
            frame[1] = -v;
        }
        let expected = buf.as_raw().to_vec();
        let mut batch = DataBatch::with_capacity_and_pool(1, &mut pool);
        batch.push_with_pool(DataValue::Audio(buf), &mut pool);
        let out = node.process_buffer(batch, frames, &mut pool, &context);
        assert_eq!(
            out[0].as_audio().expect("audio").as_raw(),
            expected.as_slice()
        );
        out.return_to_pool(&mut pool);
    }

    // Engage stutter immediately on block 90 — warm stutter_buffer must emit non-silent audio
    let silent = pool.get_audio_buffer_zeroed(frames, STEREO_CHANNELS);
    let mut batch = DataBatch::with_capacity_and_pool(2, &mut pool);
    batch.push_with_pool(DataValue::Audio(silent), &mut pool);
    batch.push_with_pool(DataValue::Control(1.0), &mut pool);
    let out = node.process_buffer(batch, frames, &mut pool, &context);
    let energy: f32 = out[0]
        .as_audio()
        .expect("audio")
        .as_raw()
        .iter()
        .map(|s| s * s)
        .sum();
    assert!(
        energy > 0.1,
        "Stutter engaged after idle contiguous ring writes must replay warm captured audio, got energy={energy}"
    );
    out.return_to_pool(&mut pool);
}

#[test]
fn test_e1a_perf_fx_musical_tape_stop_curve_and_reverb_wash_rms() {
    let _mutex = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(SAMPLE_RATE, STEREO_CHANNELS, 0);

    // 1. TapeStop vinyl brake curve: after 450 ms (19,845 frames @ 44.1 kHz, ~1 beat punch-in),
    // tape_speed must still be ~0.44 (> 0.35) with audible output, NOT collapsed to 0.0 dead silence!
    let mut tape_node = PerformanceFxNode::default();
    let block_frames = 256usize;
    let mut phase = 0.0_f32;
    let phase_inc = 220.0 / SAMPLE_RATE;
    for _ in 0..80 {
        let mut buf = pool.get_audio_buffer(block_frames, STEREO_CHANNELS);
        for frame in buf.frames_iter_mut() {
            let s = 0.7 * libm::sinf(core::f32::consts::TAU * phase);
            frame[0] = s;
            frame[1] = s;
            phase = (phase + phase_inc) % 1.0;
        }
        let mut batch = DataBatch::with_capacity_and_pool(3, &mut pool);
        batch.push_with_pool(DataValue::Audio(buf), &mut pool);
        let out = tape_node.process_buffer(batch, block_frames, &mut pool, &context);
        out.return_to_pool(&mut pool);
    }

    let punch_frames_450ms = 19_845usize;
    let mut rem = punch_frames_450ms;
    let mut last_block_energy = 0.0_f32;
    while rem > 0 {
        let n = rem.min(block_frames);
        let mut buf = pool.get_audio_buffer(n, STEREO_CHANNELS);
        for frame in buf.frames_iter_mut() {
            let s = 0.7 * libm::sinf(core::f32::consts::TAU * phase);
            frame[0] = s;
            frame[1] = s;
            phase = (phase + phase_inc) % 1.0;
        }
        let mut batch = DataBatch::with_capacity_and_pool(3, &mut pool);
        batch.push_with_pool(DataValue::Audio(buf), &mut pool);
        batch.push_with_pool(DataValue::Control(0.0), &mut pool); // stutter
        batch.push_with_pool(DataValue::Control(1.0), &mut pool); // tape_stop = 1.0
        let out = tape_node.process_buffer(batch, n, &mut pool, &context);
        let raw = out[0].as_audio().expect("audio").as_raw();
        last_block_energy = raw.iter().map(|s| s * s).sum::<f32>() / (raw.len().max(1) as f32);
        out.return_to_pool(&mut pool);
        rem -= n;
    }
    assert!(
        tape_node.tape_speed > 0.35 && tape_node.tape_speed < 0.60,
        "After 450 ms punch-in, tape_speed must follow smooth vinyl brake (~0.44), got {}",
        tape_node.tape_speed
    );
    assert!(
        last_block_energy > 0.01,
        "TapeStop at 450 ms must still emit warm pitched-down audio instead of dead silence, got energy={last_block_energy}"
    );

    // 2. ReverbWash (`avalanche`): ZERO synthetic white-noise wall on pure silence, AND preserves
    // musical groove RMS (within -6 dB of dry) across avalanche = 0.35..0.65 without -37 dB collapse!
    let mut silent_wash_node = PerformanceFxNode::default();
    let silent_in = pool.get_audio_buffer_zeroed(block_frames, STEREO_CHANNELS);
    let mut silent_batch = DataBatch::with_capacity_and_pool(6, &mut pool);
    silent_batch.push_with_pool(DataValue::Audio(silent_in), &mut pool);
    for _ in 0..4 {
        silent_batch.push_with_pool(DataValue::Control(0.0), &mut pool);
    }
    silent_batch.push_with_pool(DataValue::Control(0.5), &mut pool); // avalanche = 0.5
    let silent_out =
        silent_wash_node.process_buffer(silent_batch, block_frames, &mut pool, &context);
    let silent_peak = silent_out[0]
        .as_audio()
        .expect("audio")
        .as_raw()
        .iter()
        .fold(0.0_f32, |acc, &s| acc.max(s.abs()));
    silent_out.return_to_pool(&mut pool);
    assert!(
        silent_peak < 1e-6,
        "ReverbWash (avalanche) must NOT inject synthetic LFSR white noise into silence, got peak={silent_peak}"
    );

    for &avalanche_amt in &[0.35_f32, 0.65_f32] {
        let mut wash_node = PerformanceFxNode::default();
        let mut dry_sq_sum = 0.0_f64;
        let mut wet_sq_sum = 0.0_f64;
        let mut total_count = 0usize;
        for blk in 0..180 {
            let mut buf = pool.get_audio_buffer(block_frames, STEREO_CHANNELS);
            for (f_idx, frame) in buf.frames_iter_mut().enumerate() {
                let t = ((blk * block_frames + f_idx) as f32) / SAMPLE_RATE;
                let groove = 0.45 * libm::sinf(core::f32::consts::TAU * 95.0 * t)
                    + 0.25 * libm::sinf(core::f32::consts::TAU * 380.0 * t)
                    + 0.15 * libm::sinf(core::f32::consts::TAU * 1_520.0 * t);
                frame[0] = groove;
                frame[1] = groove;
                if blk >= 60 {
                    let g = f64::from(groove);
                    dry_sq_sum += 2.0 * g * g;
                }
            }
            let mut batch = DataBatch::with_capacity_and_pool(6, &mut pool);
            batch.push_with_pool(DataValue::Audio(buf), &mut pool);
            for _ in 0..4 {
                batch.push_with_pool(DataValue::Control(0.0), &mut pool);
            }
            batch.push_with_pool(DataValue::Control(avalanche_amt), &mut pool);
            let out = wash_node.process_buffer(batch, block_frames, &mut pool, &context);
            if blk >= 60 {
                let raw = out[0].as_audio().expect("audio").as_raw();
                for &s in raw {
                    let sf = f64::from(s);
                    wet_sq_sum += sf * sf;
                }
                total_count += raw.len();
            }
            out.return_to_pool(&mut pool);
        }
        let dry_rms = (dry_sq_sum / (total_count.max(1) as f64)).sqrt();
        let wet_rms = (wet_sq_sum / (total_count.max(1) as f64)).sqrt();
        let delta_db = 20.0 * (wet_rms / dry_rms.max(1e-12)).log10();
        assert!(
            delta_db > -6.0 && delta_db < 4.0,
            "ReverbWash at avalanche={avalanche_amt} must preserve groove RMS within -6 dB of dry, got {delta_db:+.2} dB"
        );
    }

    crate::buffer_pool::set_allow_pool_expansion(false);
}
