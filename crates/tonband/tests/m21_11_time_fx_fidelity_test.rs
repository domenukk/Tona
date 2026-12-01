//! M21.11 — audio-measured fidelity tests for the time-based and modulation FX
//! (findings F4.1, F4.2, F4.3, F4.4, F4.7, F4.8, F4.9 and F4.11 of
//! `docs/design/m21_audio_fidelity_timing_wiring_language.md`).
//!
//! Every test renders audio through the real node and measures the defect
//! (loop gain, stale-audio bleed, onset sample, block RMS, `max |Δ²y|`, measured
//! delay inside a block) rather than inspecting source code.

mod harness;

use harness::TestHarness;
use tonband::{
    buffer_pool::PooledBuffer,
    graph::{AudioBuffer, DataValue, GraphNode},
    modules::{
        delay::DelayNode,
        flanger::FlangerNode,
        grain_delay::GrainDelayNode,
        multitap_delay::MultiTapDelayNode,
        ping_pong_delay::PingPongDelayNode,
        reverb::{ReverbNode, ShimmerReverb},
        shimmer::ShimmerNode,
    },
};

/// Sample rate used by every test unless stated otherwise.
const SAMPLE_RATE: f32 = 48_000.0;
/// Small render block, matching a typical low-latency host.
const SMALL_BLOCK: usize = 128;
/// Large render block used for long renders.
const LARGE_BLOCK: usize = 512;
/// Mono channel count.
const MONO: usize = 1;
/// Stereo channel count.
const STEREO: usize = 2;
/// Slope of the linear-ramp probe signal `x[n] = n * RAMP_SLOPE`; reading the
/// output of a pure delay line as `n - y / RAMP_SLOPE` yields the instantaneous delay.
const RAMP_SLOPE: f32 = 1.0e-4;
/// Power ratio corresponding to -40 dB.
const MINUS_40_DB_POWER: f64 = 1.0e-4;
/// Amplitude ratio corresponding to -60 dB.
const MINUS_60_DB_AMPLITUDE: f32 = 1.0e-3;
/// Allowed growth of `max |Δ²y|` across a parameter change versus steady state.
const MAX_SECOND_DIFF_GROWTH: f32 = 2.0;

// ── Signal helpers ──────────────────────────────────────────────────────────

/// Seconds to whole frames at [`SAMPLE_RATE`].
fn frames_for(seconds: f32) -> usize {
    (seconds * SAMPLE_RATE) as usize
}

/// A sine of `freq_hz` and `amplitude` sampled at [`SAMPLE_RATE`] for frames `range`.
fn sine(freq_hz: f32, amplitude: f32, range: core::ops::Range<usize>) -> Vec<f32> {
    range
        .map(|n| amplitude * (core::f32::consts::TAU * freq_hz * n as f32 / SAMPLE_RATE).sin())
        .collect()
}

/// Deterministic uniform noise in `[-amplitude, amplitude]` (64-bit LCG).
fn noise(frames: usize, amplitude: f32) -> Vec<f32> {
    const LCG_MULTIPLIER: u64 = 6_364_136_223_846_793_005;
    const LCG_INCREMENT: u64 = 1_442_695_040_888_963_407;
    const MANTISSA_SHIFT: u32 = 40;
    const MANTISSA_SCALE: f32 = (1_u64 << 24) as f32;
    let mut state = 0x9E37_79B9_7F4A_7C15_u64;
    (0..frames)
        .map(|_| {
            state = state
                .wrapping_mul(LCG_MULTIPLIER)
                .wrapping_add(LCG_INCREMENT);
            let unit = (state >> MANTISSA_SHIFT) as f32 / MANTISSA_SCALE;
            (unit * 2.0 - 1.0) * amplitude
        })
        .collect()
}

/// Goertzel power of `freq_hz` in `samples`, normalised by the sample count.
fn goertzel_power(samples: &[f32], freq_hz: f32) -> f64 {
    let omega = core::f64::consts::TAU * f64::from(freq_hz) / f64::from(SAMPLE_RATE);
    let coeff = 2.0 * omega.cos();
    let (mut s_prev, mut s_prev2) = (0.0_f64, 0.0_f64);
    for &x in samples {
        let s = f64::from(x) + coeff * s_prev - s_prev2;
        s_prev2 = s_prev;
        s_prev = s;
    }
    let power = s_prev2.mul_add(s_prev2, s_prev * s_prev) - coeff * s_prev * s_prev2;
    power / (samples.len() as f64).powi(2)
}

/// `max |x[n+1] - 2x[n] + x[n-1]|` over `samples`.
fn max_abs_second_diff(samples: &[f32]) -> f32 {
    samples
        .windows(3)
        .map(|w| (w[2] - 2.0 * w[1] + w[0]).abs())
        .fold(0.0, f32::max)
}

/// `max |x[n+1] - x[n]|` over `samples`.
fn max_abs_first_diff(samples: &[f32]) -> f32 {
    samples
        .windows(2)
        .map(|w| (w[1] - w[0]).abs())
        .fold(0.0, f32::max)
}

/// Root mean square of `samples` (0 for an empty slice).
fn rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    (samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32).sqrt()
}

/// Peak absolute value of `samples`.
fn peak(samples: &[f32]) -> f32 {
    samples.iter().fold(0.0, |acc, s| acc.max(s.abs()))
}

/// Extracts channel `channel` from interleaved `samples`.
fn channel_of(samples: &[f32], channels: usize, channel: usize) -> Vec<f32> {
    samples
        .iter()
        .skip(channel)
        .step_by(channels)
        .copied()
        .collect()
}

/// A pooled audio buffer holding `data` with `channels` interleaved channels.
fn audio(data: Vec<f32>, channels: usize) -> DataValue {
    DataValue::Audio(AudioBuffer::from_pooled(PooledBuffer::new(data), channels))
}

/// Renders `mono_input` (duplicated to `channels`) through `node` in `block`-sized
/// blocks. `params(block_index)` returns every input after the audio input.
fn render(
    harness: &mut TestHarness,
    node: &mut dyn GraphNode,
    mono_input: &[f32],
    block: usize,
    mut params: impl FnMut(usize) -> Vec<DataValue>,
) -> Vec<f32> {
    let channels = harness.channels;
    let mut out = Vec::with_capacity(mono_input.len() * channels);
    for (block_index, chunk) in mono_input.chunks(block).enumerate() {
        let interleaved: Vec<f32> = chunk
            .iter()
            .flat_map(|&s| core::iter::repeat_n(s, channels))
            .collect();
        let mut inputs = vec![audio(interleaved, channels)];
        inputs.extend(params(block_index));
        let outputs = harness.process(node, inputs, chunk.len());
        let data = TestHarness::get_audio_data(&outputs[0]);
        assert_eq!(data.len(), chunk.len() * channels, "output block size");
        out.extend(data);
    }
    out
}

/// A harness at [`SAMPLE_RATE`] with `channels` channels.
fn harness(channels: usize) -> TestHarness {
    TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(channels)
}

/// Instantaneous delay (in samples) of a pure delay line fed the linear-ramp probe:
/// `delay[n] = n - y[n] / RAMP_SLOPE`.
fn ramp_probe_delay(absolute_frame: usize, output: f32) -> f32 {
    absolute_frame as f32 - output / RAMP_SLOPE
}

/// The linear-ramp probe signal over `frames` frames.
fn ramp_probe(frames: usize) -> Vec<f32> {
    (0..frames).map(|n| n as f32 * RAMP_SLOPE).collect()
}

// ── F4.1 MultiTapDelay feedback loop gain ──────────────────────────────────

/// F4.1: an impulse through every built-in tap pattern at feedback 0.95 must stay
/// finite and decay (peak in the last second below the peak in the first second).
#[test]
fn f4_1_multitap_feedback_loop_is_stable_for_every_pattern() {
    const BUILT_IN_PATTERNS: core::ops::RangeInclusive<u8> = 0..=6;
    const RENDER_SECONDS: f32 = 10.0;
    const TIME_MS: f32 = 100.0;
    const FEEDBACK: f32 = 0.95;
    const SPREAD: f32 = 0.5;
    const DAMPING: f32 = 0.0;
    let total = frames_for(RENDER_SECONDS);
    let one_second = frames_for(1.0);
    for pattern in BUILT_IN_PATTERNS {
        let mut h = harness(STEREO);
        let mut node = MultiTapDelayNode::default();
        let mut input = vec![0.0_f32; total];
        input[0] = 1.0;
        let out = render(&mut h, &mut node, &input, LARGE_BLOCK, |_| {
            vec![
                DataValue::Control(TIME_MS),
                DataValue::Control(FEEDBACK),
                DataValue::Control(1.0),
                DataValue::Control(DAMPING),
                DataValue::Control(SPREAD),
                DataValue::Control(f32::from(pattern)),
            ]
        });
        assert!(
            out.iter().all(|s| s.is_finite()),
            "pattern {pattern}: output must stay finite"
        );
        let first = peak(&out[..one_second * STEREO]);
        let last = peak(&out[(total - one_second) * STEREO..]);
        assert!(
            last < first,
            "pattern {pattern}: feedback loop must decay (first-second peak {first}, last-second peak {last})"
        );
    }
}

// ── F4.2 ReverbNode shimmer read head ──────────────────────────────────────

/// Renders `input` through a fresh [`ShimmerReverb`] (size 0.5, shimmer 1.0), left channel.
fn render_shimmer_reverb(input: &[f32]) -> Vec<f32> {
    const SIZE: f32 = 0.5;
    const SHIMMER: f32 = 1.0;
    let mut shimmer = ShimmerReverb::new();
    input
        .iter()
        .map(|&x| shimmer.process(x, x, SIZE, SHIMMER, SAMPLE_RATE).0)
        .collect()
}

/// F4.2: after switching from a 1 kHz to a 1.5 kHz sine, the octave layer must not
/// splice in the old note (2 kHz) once the reverb has decayed.
#[test]
fn f4_2_reverb_shimmer_octave_layer_reads_no_stale_audio() {
    const NOTE_A_HZ: f32 = 1_000.0;
    const NOTE_B_HZ: f32 = 1_500.0;
    const AMPLITUDE: f32 = 0.5;
    const NOTE_A_SECONDS: f32 = 2.0;
    const NOTE_B_SECONDS: f32 = 3.3;
    const WINDOW_START_SECONDS: f32 = 2.0;
    const WINDOW_END_SECONDS: f32 = 3.2;
    let switch = frames_for(NOTE_A_SECONDS);
    let end = switch + frames_for(NOTE_B_SECONDS);
    let mut input = sine(NOTE_A_HZ, AMPLITUDE, 0..switch);
    input.extend(sine(NOTE_B_HZ, AMPLITUDE, switch..end));
    let out = render_shimmer_reverb(&input);
    let window =
        &out[switch + frames_for(WINDOW_START_SECONDS)..switch + frames_for(WINDOW_END_SECONDS)];
    let stale_octave = goertzel_power(window, 2.0 * NOTE_A_HZ);
    let fresh_octave = goertzel_power(window, 2.0 * NOTE_B_HZ);
    assert!(
        stale_octave < fresh_octave * MINUS_40_DB_POWER,
        "old-note octave must be >40 dB below the new-note octave: stale {stale_octave:e}, fresh {fresh_octave:e}"
    );
}

/// F4.2: a steady sine through the shimmer layer must not click at grain boundaries.
#[test]
fn f4_2_reverb_shimmer_is_click_free_on_steady_sine() {
    const FREQ_HZ: f32 = 440.0;
    const AMPLITUDE: f32 = 0.5;
    const WARMUP_SECONDS: f32 = 3.0;
    const MEASURE_SECONDS: f32 = 2.0;
    const MAX_SECOND_DIFF: f32 = 0.05;
    let warmup = frames_for(WARMUP_SECONDS);
    let total = warmup + frames_for(MEASURE_SECONDS);
    let out = render_shimmer_reverb(&sine(FREQ_HZ, AMPLITUDE, 0..total));
    let worst = max_abs_second_diff(&out[warmup..]);
    assert!(
        worst < MAX_SECOND_DIFF,
        "shimmer octave layer clicks: max |Δ²y| = {worst}"
    );
}

// ── F4.3 GrainDelayNode ────────────────────────────────────────────────────

/// `GrainDelay` inputs after the audio input: time, pitch, size, mix.
fn grain_delay_params(time: f32, pitch: f32, size: f32) -> Vec<DataValue> {
    vec![
        DataValue::Control(time),
        DataValue::Control(pitch),
        DataValue::Control(size),
        DataValue::Control(1.0),
    ]
}

/// F4.3: at pitch 0 the wet signal must not be amplitude-modulated by the grain window.
#[test]
fn f4_3_grain_delay_pitch_zero_has_constant_envelope() {
    const FREQ_HZ: f32 = 1_000.0;
    const AMPLITUDE: f32 = 0.5;
    const ENVELOPE_WINDOW_SECONDS: f32 = 0.002;
    const MIN_ENVELOPE_RATIO: f32 = 0.7;
    let total = frames_for(1.5);
    let mut h = harness(MONO);
    let mut node = GrainDelayNode::default();
    let out = render(
        &mut h,
        &mut node,
        &sine(FREQ_HZ, AMPLITUDE, 0..total),
        SMALL_BLOCK,
        |_| grain_delay_params(0.3, 0.0, 0.05),
    );
    let envelope: Vec<f32> = out[frames_for(0.5)..]
        .chunks_exact(frames_for(ENVELOPE_WINDOW_SECONDS))
        .map(rms)
        .collect();
    let (min, max) = envelope
        .iter()
        .fold((f32::MAX, 0.0_f32), |(lo, hi), &e| (lo.min(e), hi.max(e)));
    assert!(
        min / max > MIN_ENVELOPE_RATIO,
        "grain window modulates the wet signal: envelope min {min}, max {max}"
    );
}

/// F4.3: a short time with +12 st must never splice in audio older than time + grain.
#[test]
fn f4_3_grain_delay_pitch_up_never_reads_stale_audio() {
    const NOTE_A_HZ: f32 = 500.0;
    const NOTE_B_HZ: f32 = 1_100.0;
    const AMPLITUDE: f32 = 0.5;
    let switch = frames_for(3.0);
    let end = switch + frames_for(1.0);
    let mut input = sine(NOTE_A_HZ, AMPLITUDE, 0..switch);
    input.extend(sine(NOTE_B_HZ, AMPLITUDE, switch..end));
    let mut h = harness(MONO);
    let mut node = GrainDelayNode::default();
    let out = render(&mut h, &mut node, &input, SMALL_BLOCK, |_| {
        grain_delay_params(0.02, 12.0, 0.1)
    });
    let window = &out[switch + frames_for(0.3)..end];
    let stale = goertzel_power(window, 2.0 * NOTE_A_HZ).max(goertzel_power(window, NOTE_A_HZ));
    let fresh = goertzel_power(window, 2.0 * NOTE_B_HZ);
    assert!(
        stale < fresh * MINUS_40_DB_POWER,
        "grain head passed the write head: stale {stale:e}, fresh {fresh:e}"
    );
}

/// F4.3: a 1.5 s delay at 96 kHz must not be clamped by a 48 kHz-sized buffer.
#[test]
fn f4_3_grain_delay_long_time_is_honoured_at_96k() {
    const HIGH_SAMPLE_RATE: f32 = 96_000.0;
    const TIME_SECONDS: f32 = 1.5;
    const ONSET_THRESHOLD: f32 = 0.5;
    const ONSET_TOLERANCE: usize = 2;
    let expected_onset = (TIME_SECONDS * HIGH_SAMPLE_RATE) as usize;
    let total = expected_onset + LARGE_BLOCK * 8;
    let mut h = TestHarness::new()
        .with_sample_rate(HIGH_SAMPLE_RATE)
        .with_channels(MONO);
    let mut node = GrainDelayNode::default();
    GraphNode::activate(&mut node, f64::from(HIGH_SAMPLE_RATE), LARGE_BLOCK);
    let mut input = vec![0.0_f32; total];
    input[0] = 1.0;
    let out = render(&mut h, &mut node, &input, LARGE_BLOCK, |_| {
        grain_delay_params(TIME_SECONDS, 0.0, 0.01)
    });
    let onset = out.iter().position(|s| s.abs() > ONSET_THRESHOLD);
    assert!(
        onset.is_some_and(|o| o.abs_diff(expected_onset) <= ONSET_TOLERANCE),
        "echo onset {onset:?} must be at {expected_onset} (time {TIME_SECONDS} s at 96 kHz)"
    );
}

// ── F4.4 Reverb silence gate ───────────────────────────────────────────────

/// Reverb inputs after the audio input, with `decay`, `pre_delay` and `low_rt60_mult`
/// set and everything else at its default.
fn reverb_params(decay: f32, pre_delay_ms: f32, low_rt60_mult: f32) -> Vec<DataValue> {
    vec![
        DataValue::Control(1.0),           // mix
        DataValue::Control(decay),         // decay
        DataValue::Control(0.5),           // damping
        DataValue::Control(pre_delay_ms),  // pre_delay
        DataValue::Control(1.0),           // width
        DataValue::Control(0.0),           // mode: FDN
        DataValue::Control(0.5),           // tension
        DataValue::Control(0.5),           // shimmer
        DataValue::Control(1.0),           // send_level
        DataValue::Control(0.35),          // mod_rate
        DataValue::Control(1.8),           // mod_depth
        DataValue::Control(low_rt60_mult), // low_rt60_mult
        DataValue::Control(6_800.0),       // high_damping_hz
    ]
}

/// Renders `burst` through a reverb and checks the silence gate only engages once the
/// tail is below -60 dB of its loudest block, with no step at the gate.
fn assert_reverb_tail_not_cut(burst: &[f32], decay: f32, pre_delay_ms: f32, low_rt60_mult: f32) {
    const RENDER_SECONDS: f32 = 60.0;
    let total = frames_for(RENDER_SECONDS);
    let mut input = burst.to_vec();
    input.resize(total, 0.0);
    let mut h = harness(STEREO);
    let mut node = ReverbNode::default();
    let out = render(&mut h, &mut node, &input, SMALL_BLOCK, |_| {
        reverb_params(decay, pre_delay_ms, low_rt60_mult)
    });
    let (blocks, _) = out.as_chunks::<{ SMALL_BLOCK * STEREO }>();
    let block_rms: Vec<f32> = blocks.iter().map(|b| rms(b)).collect();
    let peak_rms = block_rms.iter().copied().fold(0.0, f32::max);
    let Some(last_audible) = blocks.iter().rposition(|b| b.iter().any(|&s| s != 0.0)) else {
        panic!("reverb produced no output at all");
    };
    if last_audible + 1 == blocks.len() {
        return; // still ringing at the end of the render: nothing was cut.
    }
    let gate_block = last_audible + 1;
    let tail_ratio = block_rms[last_audible] / peak_rms;
    assert!(
        tail_ratio < MINUS_60_DB_AMPLITUDE,
        "decay {decay}, pre_delay {pre_delay_ms} ms, low_rt60_mult {low_rt60_mult}: gate at block {gate_block} cut a tail at {:.1} dB of peak",
        20.0 * tail_ratio.log10()
    );
    let step = blocks[last_audible]
        .iter()
        .rev()
        .take(STEREO)
        .fold(0.0_f32, |acc, s| acc.max(s.abs()));
    assert!(
        step < MINUS_60_DB_AMPLITUDE,
        "gate step of {step} at block {gate_block}"
    );
}

/// Burst length shared by the reverb gate tests.
const REVERB_BURST_SECONDS: f32 = 0.1;

/// F4.4: a long low-band RT60 (`low_rt60_mult` 4) must not be gated at about -15 dB.
/// The 200 Hz burst puts the energy in the band below the 250 Hz crossover.
#[test]
fn f4_4_reverb_gate_keeps_long_low_band_tail() {
    const LOW_BURST_HZ: f32 = 200.0;
    let burst = sine(LOW_BURST_HZ, 0.5, 0..frames_for(REVERB_BURST_SECONDS));
    assert_reverb_tail_not_cut(&burst, 0.9, 0.0, 4.0);
}

/// F4.4: a 200 ms pre-delay with a short decay must not be gated before it decays.
#[test]
fn f4_4_reverb_gate_accounts_for_pre_delay() {
    let burst = noise(frames_for(REVERB_BURST_SECONDS), 0.5);
    assert_reverb_tail_not_cut(&burst, 0.3, 200.0, 1.0);
}

// ── F4.7 Flanger depth smoothing and audio-rate inputs ─────────────────────

/// Flanger inputs after the audio input: rate, depth, feedback, mix.
fn flanger_params(depth: DataValue, feedback: f32, mix: f32) -> Vec<DataValue> {
    const RATE_HZ: f32 = 0.1;
    vec![
        DataValue::Control(RATE_HZ),
        depth,
        DataValue::Control(feedback),
        DataValue::Control(mix),
    ]
}

/// F4.7: stepping depth 0.2 -> 0.8 must not click (`max |Δ²y|` within 2x steady state).
#[test]
fn f4_7_flanger_depth_step_is_click_free() {
    const STEP_BLOCK: usize = 50;
    const STEADY_FIRST_BLOCK: usize = 30;
    const BOUNDARY_HALF_WINDOW: usize = 32;
    let total = SMALL_BLOCK * (STEP_BLOCK + 20);
    let mut h = harness(MONO);
    let mut node = FlangerNode::new();
    let out = render(
        &mut h,
        &mut node,
        &sine(440.0, 0.5, 0..total),
        SMALL_BLOCK,
        |block| {
            let depth = if block < STEP_BLOCK { 0.2 } else { 0.8 };
            flanger_params(DataValue::Control(depth), 0.9, 0.5)
        },
    );
    let boundary = STEP_BLOCK * SMALL_BLOCK;
    let steady = max_abs_second_diff(&out[STEADY_FIRST_BLOCK * SMALL_BLOCK..boundary]);
    let across =
        max_abs_second_diff(&out[boundary - BOUNDARY_HALF_WINDOW..boundary + BOUNDARY_HALF_WINDOW]);
    assert!(
        across < MAX_SECOND_DIFF_GROWTH * steady,
        "depth step clicks: max |Δ²y| across {across}, steady {steady}"
    );
}

/// F4.7: an audio-rate depth ramp must move the flanger delay inside one block.
#[test]
fn f4_7_flanger_audio_rate_depth_moves_delay_within_block() {
    const BLOCK: usize = 2_048;
    const MIN_DELAY_CHANGE_SAMPLES: f32 = 8.0;
    let mut h = harness(MONO);
    let mut node = FlangerNode::new();
    let input = ramp_probe(BLOCK * 2);
    let depth_ramp: Vec<f32> = (0..BLOCK).map(|n| n as f32 / (BLOCK - 1) as f32).collect();
    let out = render(&mut h, &mut node, &input, BLOCK, |block| {
        let depth = if block == 0 {
            DataValue::Control(0.0)
        } else {
            audio(depth_ramp.clone(), MONO)
        };
        flanger_params(depth, 0.0, 1.0)
    });
    let first = ramp_probe_delay(BLOCK, out[BLOCK]);
    let last = ramp_probe_delay(2 * BLOCK - 1, out[2 * BLOCK - 1]);
    assert!(
        last - first > MIN_DELAY_CHANGE_SAMPLES,
        "audio-rate depth ignored inside the block: delay {first} -> {last} samples"
    );
}

// ── F4.8 DelayNode granular mode ───────────────────────────────────────────

/// `DelayNode` inputs after the audio input.
fn delay_params(
    time: DataValue,
    feedback: f32,
    mix: f32,
    mode: f32,
    pitch: f32,
    size: f32,
    send_level: f32,
) -> Vec<DataValue> {
    vec![
        time,
        DataValue::Control(feedback),
        DataValue::Control(mix),
        DataValue::Control(mode),
        DataValue::Control(1.0), // spread
        DataValue::Control(pitch),
        DataValue::Control(size),
        DataValue::Control(send_level),
        DataValue::Control(0.5), // damping
    ]
}

/// Mode index of the normal delay.
const DELAY_MODE_NORMAL: f32 = 0.0;
/// Mode index of the ping-pong delay.
const DELAY_MODE_PING_PONG: f32 = 1.0;
/// Mode index of the granular delay.
const DELAY_MODE_GRANULAR: f32 = 2.0;

/// F4.8: a granular time change 0.30 -> 0.25 s must not click.
#[test]
fn f4_8_delay_granular_time_change_is_click_free() {
    // 0.05 s x 450 Hz = 22.5 cycles: the jump lands in anti-phase (worst case).
    const FREQ_HZ: f32 = 450.0;
    let switch_block = frames_for(1.0) / SMALL_BLOCK;
    let switch = switch_block * SMALL_BLOCK;
    let total = switch + frames_for(0.5);
    let mut h = harness(MONO);
    let mut node = DelayNode::new();
    let out = render(
        &mut h,
        &mut node,
        &sine(FREQ_HZ, 0.5, 0..total),
        SMALL_BLOCK,
        |block| {
            let time = if block < switch_block { 0.30 } else { 0.25 };
            delay_params(
                DataValue::Control(time),
                0.0,
                1.0,
                DELAY_MODE_GRANULAR,
                0.0,
                0.05,
                1.0,
            )
        },
    );
    let steady = max_abs_second_diff(&out[frames_for(0.5)..switch]);
    let across = max_abs_second_diff(&out[switch - SMALL_BLOCK..switch + frames_for(0.2)]);
    assert!(
        across < MAX_SECOND_DIFF_GROWTH * steady,
        "granular time change clicks: max |Δ²y| across {across}, steady {steady}"
    );
}

/// F4.8: time 0.05 s with +12 st must never splice in audio older than time + grain.
#[test]
fn f4_8_delay_granular_pitch_up_never_reads_stale_audio() {
    const NOTE_A_HZ: f32 = 500.0;
    const NOTE_B_HZ: f32 = 1_100.0;
    let switch = frames_for(4.5);
    let end = switch + frames_for(1.0);
    let mut input = sine(NOTE_A_HZ, 0.5, 0..switch);
    input.extend(sine(NOTE_B_HZ, 0.5, switch..end));
    let mut h = harness(MONO);
    let mut node = DelayNode::new();
    let out = render(&mut h, &mut node, &input, SMALL_BLOCK, |_| {
        delay_params(
            DataValue::Control(0.05),
            0.0,
            1.0,
            DELAY_MODE_GRANULAR,
            12.0,
            0.1,
            1.0,
        )
    });
    let window = &out[switch + frames_for(0.3)..end];
    let stale = goertzel_power(window, 2.0 * NOTE_A_HZ).max(goertzel_power(window, NOTE_A_HZ));
    let fresh = goertzel_power(window, 2.0 * NOTE_B_HZ);
    assert!(
        stale < fresh * MINUS_40_DB_POWER,
        "granular head passed the write head: stale {stale:e}, fresh {fresh:e}"
    );
}

// ── F4.9 Audio-rate ports on time-based FX ─────────────────────────────────

/// Number of warm-up frames (constant 0.2 s time) before the modulated block.
const WARMUP_FRAMES: usize = LARGE_BLOCK * 40;
/// Minimum echo-position change inside the modulated block.
const MIN_ECHO_SHIFT_SAMPLES: f32 = 20.0;

/// A 0.20 -> 0.21 s time ramp across one block.
fn time_ramp_block() -> Vec<f32> {
    const START_SECONDS: f32 = 0.20;
    const END_SECONDS: f32 = 0.21;
    (0..LARGE_BLOCK)
        .map(|n| {
            START_SECONDS + (END_SECONDS - START_SECONDS) * n as f32 / (LARGE_BLOCK - 1) as f32
        })
        .collect()
}

/// Measured delay of the left channel at the first and last frame of the final block.
fn first_last_block_delay(out: &[f32]) -> (f32, f32) {
    let left = channel_of(out, STEREO, 0);
    let first = WARMUP_FRAMES;
    let last = WARMUP_FRAMES + LARGE_BLOCK - 1;
    (
        ramp_probe_delay(first, left[first]),
        ramp_probe_delay(last, left[last]),
    )
}

/// F4.9: `PingPongDelay` time driven by an audio-rate ramp must move the echo inside the block.
#[test]
fn f4_9_ping_pong_audio_rate_time_moves_echo_within_block() {
    let warmup_blocks = WARMUP_FRAMES / LARGE_BLOCK;
    let mut h = harness(STEREO);
    let mut node = PingPongDelayNode::default();
    let input = ramp_probe(WARMUP_FRAMES + LARGE_BLOCK);
    let out = render(&mut h, &mut node, &input, LARGE_BLOCK, |block| {
        let time = if block < warmup_blocks {
            DataValue::Control(0.20)
        } else {
            audio(time_ramp_block(), MONO)
        };
        vec![
            time,
            DataValue::Control(0.0),
            DataValue::Control(1.0),
            DataValue::Control(0.4),
        ]
    });
    let (first, last) = first_last_block_delay(&out);
    assert!(
        last - first > MIN_ECHO_SHIFT_SAMPLES,
        "audio-rate time reduced to block start: delay {first} -> {last} samples"
    );
}

/// F4.9: `DelayNode` ping-pong mode time driven by an audio-rate ramp must move the echo.
#[test]
fn f4_9_delay_ping_pong_mode_audio_rate_time_moves_echo_within_block() {
    let warmup_blocks = WARMUP_FRAMES / LARGE_BLOCK;
    let mut h = harness(STEREO);
    let mut node = DelayNode::new();
    let input = ramp_probe(WARMUP_FRAMES + LARGE_BLOCK);
    let out = render(&mut h, &mut node, &input, LARGE_BLOCK, |block| {
        let time = if block < warmup_blocks {
            DataValue::Control(0.20)
        } else {
            audio(time_ramp_block(), MONO)
        };
        delay_params(time, 0.0, 1.0, DELAY_MODE_PING_PONG, 0.0, 0.05, 1.0)
    });
    let (first, last) = first_last_block_delay(&out);
    assert!(
        last - first > MIN_ECHO_SHIFT_SAMPLES,
        "audio-rate time reduced to block start: delay {first} -> {last} samples"
    );
}

/// Renders a steady sine for `warmup_blocks` with mix 0, then one block whose mix is an
/// audio-rate 0 -> 1 ramp, and returns `|wet - dry|` at the last frame of that block.
fn mix_ramp_effect(
    node: &mut dyn GraphNode,
    mut params: impl FnMut(DataValue) -> Vec<DataValue>,
) -> f32 {
    const WARMUP_BLOCKS: usize = 40;
    let total = LARGE_BLOCK * (WARMUP_BLOCKS + 1);
    let input = sine(440.0, 0.5, 0..total);
    let mix_ramp: Vec<f32> = (0..LARGE_BLOCK)
        .map(|n| n as f32 / (LARGE_BLOCK - 1) as f32)
        .collect();
    let mut h = harness(MONO);
    let out = render(&mut h, node, &input, LARGE_BLOCK, |block| {
        let mix = if block < WARMUP_BLOCKS {
            DataValue::Control(0.0)
        } else {
            audio(mix_ramp.clone(), MONO)
        };
        params(mix)
    });
    (out[total - 1] - input[total - 1]).abs()
}

/// Minimum wet/dry difference at the end of a block whose mix ramps to 1.
const MIN_MIX_RAMP_EFFECT: f32 = 0.05;

/// F4.9: `ShimmerNode` mix driven at audio rate must take effect inside the block.
#[test]
fn f4_9_shimmer_audio_rate_mix_applies_within_block() {
    let mut node = ShimmerNode::default();
    let effect = mix_ramp_effect(&mut node, |mix| {
        vec![DataValue::Control(0.5), DataValue::Control(0.5), mix]
    });
    assert!(
        effect > MIN_MIX_RAMP_EFFECT,
        "audio-rate mix reduced to block start: |wet - dry| = {effect}"
    );
}

/// F4.9: `GrainDelayNode` mix driven at audio rate must take effect inside the block.
#[test]
fn f4_9_grain_delay_audio_rate_mix_applies_within_block() {
    let mut node = GrainDelayNode::default();
    let effect = mix_ramp_effect(&mut node, |mix| {
        vec![
            DataValue::Control(0.0123),
            DataValue::Control(0.0),
            DataValue::Control(0.05),
            mix,
        ]
    });
    assert!(
        effect > MIN_MIX_RAMP_EFFECT,
        "audio-rate mix reduced to block start: |wet - dry| = {effect}"
    );
}

// ── F4.11 Unsmoothed block-rate steps ──────────────────────────────────────

/// Maximum per-sample change allowed when a send level steps 1.0 -> 0.5 on DC 0.5.
const MAX_SEND_STEP: f32 = 0.01;
/// Block at which the send level steps.
const SEND_STEP_BLOCK: usize = 10;

/// F4.11: `DelayNode` `send_level` 1.0 -> 0.5 must be ramped, not stepped.
#[test]
fn f4_11_delay_send_level_step_is_ramped() {
    let total = SMALL_BLOCK * (SEND_STEP_BLOCK * 3);
    let mut h = harness(STEREO);
    let mut node = DelayNode::new();
    let out = render(&mut h, &mut node, &vec![0.5; total], SMALL_BLOCK, |block| {
        let send = if block < SEND_STEP_BLOCK { 1.0 } else { 0.5 };
        delay_params(
            DataValue::Control(0.3),
            0.0,
            0.0,
            DELAY_MODE_NORMAL,
            0.0,
            0.05,
            send,
        )
    });
    let worst = max_abs_first_diff(&channel_of(&out, STEREO, 0));
    assert!(
        worst < MAX_SEND_STEP,
        "send_level steps: max |Δy| = {worst}"
    );
}

/// F4.11: `ReverbNode` `send_level` 1.0 -> 0.5 must be ramped, not stepped.
#[test]
fn f4_11_reverb_send_level_step_is_ramped() {
    let total = SMALL_BLOCK * (SEND_STEP_BLOCK * 3);
    let mut h = harness(STEREO);
    let mut node = ReverbNode::default();
    let out = render(&mut h, &mut node, &vec![0.5; total], SMALL_BLOCK, |block| {
        let mut params = reverb_params(0.5, 0.0, 1.0);
        params[0] = DataValue::Control(0.0); // mix 0: dry only
        params[8] = DataValue::Control(if block < SEND_STEP_BLOCK { 1.0 } else { 0.5 });
        params
    });
    let worst = max_abs_first_diff(&channel_of(&out, STEREO, 0));
    assert!(
        worst < MAX_SEND_STEP,
        "send_level steps: max |Δy| = {worst}"
    );
}

/// F4.11: a `ShimmerNode` size step 0.5 -> 0.6 must not click.
#[test]
fn f4_11_shimmer_size_step_is_click_free() {
    let switch_block = frames_for(2.0) / SMALL_BLOCK;
    let switch = switch_block * SMALL_BLOCK;
    let total = switch + frames_for(0.5);
    let mut h = harness(MONO);
    let mut node = ShimmerNode::default();
    let out = render(
        &mut h,
        &mut node,
        &sine(440.0, 0.5, 0..total),
        SMALL_BLOCK,
        |block| {
            let size = if block < switch_block { 0.5 } else { 0.6 };
            vec![
                DataValue::Control(size),
                DataValue::Control(0.5),
                DataValue::Control(1.0),
            ]
        },
    );
    let steady = max_abs_second_diff(&out[frames_for(1.5)..switch]);
    let across = max_abs_second_diff(&out[switch - SMALL_BLOCK..switch + frames_for(0.25)]);
    assert!(
        across < MAX_SECOND_DIFF_GROWTH * steady,
        "size step clicks: max |Δ²y| across {across}, steady {steady}"
    );
}

/// F4.11: a `ReverbNode` shimmer-mode decay step 0.5 -> 0.6 must not click.
#[test]
fn f4_11_reverb_shimmer_decay_step_is_click_free() {
    const SHIMMER_MODE: f32 = 2.0;
    let switch_block = frames_for(2.0) / SMALL_BLOCK;
    let switch = switch_block * SMALL_BLOCK;
    let total = switch + frames_for(0.5);
    let mut h = harness(STEREO);
    let mut node = ReverbNode::default();
    let out = render(
        &mut h,
        &mut node,
        &sine(440.0, 0.5, 0..total),
        SMALL_BLOCK,
        |block| {
            let decay = if block < switch_block { 0.5 } else { 0.6 };
            let mut params = reverb_params(decay, 0.0, 1.0);
            params[5] = DataValue::Control(SHIMMER_MODE);
            params
        },
    );
    let left = channel_of(&out, STEREO, 0);
    let steady = max_abs_second_diff(&left[frames_for(1.5)..switch]);
    let across = max_abs_second_diff(&left[switch - SMALL_BLOCK..switch + frames_for(0.25)]);
    assert!(
        across < MAX_SECOND_DIFF_GROWTH * steady,
        "shimmer decay step clicks: max |Δ²y| across {across}, steady {steady}"
    );
}
