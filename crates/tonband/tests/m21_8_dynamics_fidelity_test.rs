//! Dynamics processor audio fidelity regression tests.
//!
//! Every test measures rendered audio: limiter flat tops / THD on +12 dB transients (F3.1),
//! multiband transparency and THD at neutral settings (F3.2), reported vs measured impulse
//! latency with lookahead (F3.3) and across bypass toggles (F3.4), low crossover band edges
//! (F3.6), the `SpectralDemask` fade on `amount -> 0` (F3.7) and de-esser sample-rate
//! independence (F3.8).

use tonband::{
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext},
    modules::{
        de_esser::DeEsserNode, limiter::LimiterNode, multiband_compressor::MultibandCompressorNode,
        spectral_demask::SpectralDemaskNode,
    },
};

const SR_44K: f32 = 44_100.0;
const SR_48K: f32 = 48_000.0;
const SR_96K: f32 = 96_000.0;
const BLOCK: usize = 512;
const STEREO: usize = 2;
const MONO: usize = 1;
const UNLIMITED_BUDGET_MICROS: u64 = u64::MAX;
const TAU: f64 = core::f64::consts::TAU;
const MS_PER_SECOND: f32 = 1_000.0;

/// Converts decibels to a linear gain.
fn db_to_linear(db: f32) -> f32 {
    10.0_f32.powf(db / 20.0)
}

/// Converts a linear magnitude ratio to decibels.
fn linear_to_db(ratio: f64) -> f64 {
    20.0 * ratio.max(1e-12).log10()
}

/// Number of frames in `ms` milliseconds at `sr`.
fn ms_to_frames(ms: f32, sr: f32) -> usize {
    (ms * sr / MS_PER_SECOND).round() as usize
}

/// Interleaved sine of `frames` frames, identical on every channel.
fn sine(freq: f32, amp: f32, sr: f32, frames: usize, channels: usize) -> Vec<f32> {
    (0..frames)
        .flat_map(|n| {
            let s = amp * (TAU * f64::from(freq) * n as f64 / f64::from(sr)).sin() as f32;
            core::iter::repeat_n(s, channels)
        })
        .collect()
}

/// Extracts channel `ch` of an interleaved buffer.
fn channel(interleaved: &[f32], channels: usize, ch: usize) -> Vec<f32> {
    interleaved
        .iter()
        .skip(ch)
        .step_by(channels)
        .copied()
        .collect()
}

/// Renders `input` through `node` block by block, calling `before_block(node, block_index)`
/// before each block, and returns output port `port` (interleaved).
fn render<N: GraphNode>(
    node: &mut N,
    input: &[f32],
    channels: usize,
    sr: f32,
    port: usize,
    mut before_block: impl FnMut(&mut N, usize),
) -> Vec<f32> {
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(sr, channels, UNLIMITED_BUDGET_MICROS);
    let total_frames = input.len() / channels;
    let mut output = Vec::with_capacity(input.len());
    for (block_index, start) in (0..total_frames).step_by(BLOCK).enumerate() {
        let frames = BLOCK.min(total_frames - start);
        before_block(node, block_index);
        let mut buf = pool.get_audio_buffer(frames, channels);
        buf.as_raw_mut()[..frames * channels]
            .copy_from_slice(&input[start * channels..(start + frames) * channels]);
        let out = node.process_buffer(
            DataBatch::new(vec![DataValue::Audio(buf)]),
            frames,
            &mut pool,
            &ctx,
        );
        let Some(audio) = out.get(port).and_then(DataValue::as_audio) else {
            panic!("output port {port} must carry audio");
        };
        output.extend_from_slice(&audio.as_raw()[..frames * channels]);
        out.return_to_pool(&mut pool);
    }
    output
}

/// Amplitude of the `freq` component of `signal` (single-bin DFT).
fn tone_amplitude(signal: &[f32], freq: f64, sr: f32) -> f64 {
    let w = TAU * freq / f64::from(sr);
    let (re, im) = signal
        .iter()
        .enumerate()
        .fold((0.0, 0.0), |(re, im), (n, &s)| {
            let phase = w * n as f64;
            (
                re + f64::from(s) * phase.cos(),
                im - f64::from(s) * phase.sin(),
            )
        });
    2.0 * re.hypot(im) / signal.len() as f64
}

/// Total harmonic distortion (harmonics 2..=10 below Nyquist) relative to the fundamental.
fn thd(signal: &[f32], fundamental: f64, sr: f32) -> f64 {
    const MAX_HARMONIC: u32 = 10;
    let nyquist = f64::from(sr) / 2.0;
    let fundamental_amp = tone_amplitude(signal, fundamental, sr);
    let harmonic_power: f64 = (2..=MAX_HARMONIC)
        .map(|h| fundamental * f64::from(h))
        .filter(|&f| f < nyquist)
        .map(|f| tone_amplitude(signal, f, sr).powi(2))
        .sum();
    harmonic_power.sqrt() / fundamental_amp.max(1e-12)
}

fn rms(signal: &[f32]) -> f64 {
    (signal.iter().map(|&s| f64::from(s).powi(2)).sum::<f64>() / signal.len().max(1) as f64).sqrt()
}

/// Largest |second difference| of a mono signal.
fn max_second_difference(signal: &[f32]) -> f32 {
    signal
        .windows(3)
        .map(|w| (w[2] - 2.0 * w[1] + w[0]).abs())
        .fold(0.0, f32::max)
}

/// Index of the largest |sample| of `signal[range]`, relative to the slice start.
fn argmax_abs(signal: &[f32]) -> usize {
    signal
        .iter()
        .enumerate()
        .fold((0, 0.0_f32), |(best, peak), (i, &s)| {
            if s.abs() > peak {
                (i, s.abs())
            } else {
                (best, peak)
            }
        })
        .0
}

// ---------------------------------------------------------------------------------------
// F3.1 — Limiter ballistics converge within the lookahead.
// ---------------------------------------------------------------------------------------

const LIMITER_CEILING_DB: f32 = -1.0;
const LIMITER_DRIVE_OVER_CEILING_DB: f32 = 12.0;
const LIMITER_LOOKAHEAD_MS: f32 = 5.0;
const LIMITER_TEST_TONE_HZ: f32 = 1_000.0;
const LIMITER_SILENCE_MS: f32 = 100.0;
const LIMITER_TONE_MS: f32 = 200.0;
const LIMITER_ONSET_WINDOW_MS: f32 = 30.0;
const LIMITER_THD_WINDOW_START_MS: f32 = 10.0;
const LIMITER_MAX_THD: f64 = 0.01;
/// A sample within this fraction of the ceiling counts as pinned by the clamp.
const PINNED_FRACTION: f32 = 0.9999;

struct LimiterTransientReport {
    flat_top_samples: usize,
    peak: f32,
    thd: f64,
}

fn limiter_transient_report(oversample: f32) -> LimiterTransientReport {
    let mut limiter = LimiterNode {
        ceiling: LIMITER_CEILING_DB,
        lookahead_ms: LIMITER_LOOKAHEAD_MS,
        oversample,
        ..LimiterNode::default()
    };
    limiter.activate_impl(f64::from(SR_48K), BLOCK);
    let silence_frames = ms_to_frames(LIMITER_SILENCE_MS, SR_48K);
    let amp = db_to_linear(LIMITER_CEILING_DB + LIMITER_DRIVE_OVER_CEILING_DB);
    let mut input = vec![0.0; silence_frames * STEREO];
    input.extend(sine(
        LIMITER_TEST_TONE_HZ,
        amp,
        SR_48K,
        ms_to_frames(LIMITER_TONE_MS, SR_48K),
        STEREO,
    ));
    let out = channel(
        &render(&mut limiter, &input, STEREO, SR_48K, 0, |_, _| {}),
        STEREO,
        0,
    );
    let onset = silence_frames + limiter.latency_samples_impl() as usize;
    let window = &out[onset..onset + ms_to_frames(LIMITER_ONSET_WINDOW_MS, SR_48K)];
    let pinned = PINNED_FRACTION * db_to_linear(LIMITER_CEILING_DB);
    let flat_top_samples = window
        .windows(2)
        .filter(|pair| pair[0].abs() >= pinned && pair[1].abs() >= pinned)
        .count();
    let thd_window = &window[ms_to_frames(LIMITER_THD_WINDOW_START_MS, SR_48K)..];
    LimiterTransientReport {
        flat_top_samples,
        peak: out.iter().fold(0.0, |m, &s| m.max(s.abs())),
        thd: thd(thd_window, f64::from(LIMITER_TEST_TONE_HZ), SR_48K),
    }
}

fn assert_clean_limiting(report: &LimiterTransientReport, label: &str) {
    let ceiling = db_to_linear(LIMITER_CEILING_DB);
    assert_eq!(
        report.flat_top_samples, 0,
        "{label}: {} consecutive samples pinned at the ceiling (hard clamp engaged)",
        report.flat_top_samples
    );
    assert!(
        report.peak <= ceiling * (1.0 + 1e-4),
        "{label}: peak {} exceeds ceiling {ceiling}",
        report.peak
    );
    assert!(
        report.thd < LIMITER_MAX_THD,
        "{label}: THD {:.4}% >= {:.2}%",
        report.thd * 100.0,
        LIMITER_MAX_THD * 100.0
    );
}

#[test]
fn f3_1_limiter_plus_12db_transient_reaches_gain_within_lookahead() {
    assert_clean_limiting(&limiter_transient_report(0.0), "base rate");
}

#[test]
fn f3_1_limiter_plus_12db_transient_reaches_gain_within_lookahead_oversampled() {
    assert_clean_limiting(&limiter_transient_report(1.0), "2x oversampled");
}

// ---------------------------------------------------------------------------------------
// F3.4 — Limiter latency is reported exactly and survives bypass toggles.
// ---------------------------------------------------------------------------------------

const IMPULSE_SPACING: usize = 1_000;
const IMPULSE_OFFSET: usize = 100;
const IMPULSE_AMP: f32 = 0.5;
const TOGGLE_BLOCKS: usize = 4;
const TOGGLE_TONE_HZ: f32 = 200.0;
const TOGGLE_TONE_AMP: f32 = 0.5;
const MAX_TOGGLE_SECOND_DIFFERENCE: f32 = 0.01;

fn impulse_train(frames: usize, channels: usize) -> Vec<f32> {
    let mut input = vec![0.0; frames * channels];
    for start in (IMPULSE_OFFSET..frames).step_by(IMPULSE_SPACING) {
        input[start * channels..(start + 1) * channels].fill(IMPULSE_AMP);
    }
    input
}

/// Asserts each input impulse appears in the mono `output` exactly `latency` samples later.
fn assert_impulses_at_latency(output: &[f32], latency: usize, label: &str) {
    let mut checked = 0;
    for start in (IMPULSE_OFFSET..output.len()).step_by(IMPULSE_SPACING) {
        let search_end = (start + IMPULSE_SPACING).min(output.len());
        if start + latency >= search_end {
            continue;
        }
        let found = start + argmax_abs(&output[start..search_end]);
        assert_eq!(
            found,
            start + latency,
            "{label}: impulse at input {start} appears at {found}, expected {}",
            start + latency
        );
        checked += 1;
    }
    assert!(checked >= 3, "{label}: only {checked} impulses checked");
}

/// Renders an impulse train and a sine through `node`, bypassing it from block
/// [`TOGGLE_BLOCKS`] on, and checks latency and click-freedom across the toggle.
fn assert_bypass_keeps_latency<N: GraphNode>(
    make_node: impl Fn() -> N,
    set_bypass: impl Fn(&mut N, f32) + Copy,
    sr: f32,
    label: &str,
) {
    let frames = 2 * TOGGLE_BLOCKS * BLOCK;
    let toggle = move |node: &mut N, block: usize| {
        set_bypass(node, if block >= TOGGLE_BLOCKS { 1.0 } else { 0.0 });
    };

    let mut node = make_node();
    let latency = node.latency_samples() as usize;
    let impulses = render(
        &mut node,
        &impulse_train(frames, STEREO),
        STEREO,
        sr,
        0,
        toggle,
    );
    assert_eq!(
        node.latency_samples() as usize,
        latency,
        "{label}: reported latency must not change with bypass"
    );
    assert_impulses_at_latency(&channel(&impulses, STEREO, 0), latency, label);

    let mut node = make_node();
    let tone = sine(TOGGLE_TONE_HZ, TOGGLE_TONE_AMP, sr, frames, STEREO);
    let out = channel(&render(&mut node, &tone, STEREO, sr, 0, toggle), STEREO, 0);
    let steady_start = latency + BLOCK / 4;
    let jump = max_second_difference(&out[steady_start..]);
    assert!(
        jump < MAX_TOGGLE_SECOND_DIFFERENCE,
        "{label}: max |second difference| {jump} across the bypass toggle"
    );
}

fn limiter_for_bypass_test(oversample: f32) -> LimiterNode {
    let mut limiter = LimiterNode {
        oversample,
        ..LimiterNode::default()
    };
    limiter.activate_impl(f64::from(SR_48K), BLOCK);
    limiter
}

#[test]
fn f3_4_limiter_bypass_keeps_reported_latency() {
    assert_bypass_keeps_latency(
        || limiter_for_bypass_test(0.0),
        |node, bypass| node.bypass = bypass,
        SR_48K,
        "limiter base rate",
    );
}

#[test]
fn f3_4_limiter_oversampled_latency_matches_impulse_response() {
    assert_bypass_keeps_latency(
        || limiter_for_bypass_test(1.0),
        |node, bypass| node.bypass = bypass,
        SR_48K,
        "limiter 2x oversampled",
    );
}

// ---------------------------------------------------------------------------------------
// F3.2 / F3.3 / F3.4 / F3.6 — Multiband compressor.
// ---------------------------------------------------------------------------------------

const MBC_OUT_PORT: usize = 0;
const MBC_LOW_PORT: usize = 1;
const MBC_TONE_HZ: f32 = 60.0;
const MBC_TONE_AMP: f32 = 0.95;
const MBC_MAX_THD: f64 = 0.001;
const MBC_MAX_RMS_DEVIATION_DB: f64 = 0.05;
const MBC_MAX_SAMPLE_DEVIATION: f32 = 1e-4;

fn multiband_at(sr: f32) -> MultibandCompressorNode {
    let mut node = MultibandCompressorNode::default();
    node.activate_impl(f64::from(sr), BLOCK);
    node
}

#[test]
fn f3_2_multiband_neutral_defaults_are_transparent() {
    let mut node = multiband_at(SR_48K);
    let input = sine(MBC_TONE_HZ, MBC_TONE_AMP, SR_48K, SR_48K as usize, STEREO);
    let out = channel(
        &render(&mut node, &input, STEREO, SR_48K, MBC_OUT_PORT, |_, _| {}),
        STEREO,
        0,
    );
    let dry = channel(&input, STEREO, 0);
    let latency = node.latency_samples() as usize;
    let periods = 30;
    let period_frames = (SR_48K / MBC_TONE_HZ) as usize;
    let start = latency + period_frames * 2;
    let window = &out[start..start + periods * period_frames];
    let dry_window = &dry[start - latency..start - latency + periods * period_frames];

    let max_deviation = window
        .iter()
        .zip(dry_window)
        .map(|(o, d)| (o - d).abs())
        .fold(0.0, f32::max);
    let rms_deviation_db = linear_to_db(rms(window) / rms(dry_window)).abs();
    let distortion = thd(window, f64::from(MBC_TONE_HZ), SR_48K);
    assert!(
        distortion < MBC_MAX_THD,
        "neutral MBC THD {:.4}% >= {:.2}%",
        distortion * 100.0,
        MBC_MAX_THD * 100.0
    );
    assert!(
        rms_deviation_db < MBC_MAX_RMS_DEVIATION_DB,
        "neutral MBC RMS deviates {rms_deviation_db:.4} dB from the delayed input"
    );
    assert!(
        max_deviation < MBC_MAX_SAMPLE_DEVIATION,
        "neutral MBC deviates {max_deviation} from the latency-delayed input"
    );
}

#[test]
fn f3_3_multiband_lookahead_latency_matches_impulse_response() {
    const LOOKAHEADS_MS: [f32; 3] = [0.99, 2.5, 5.0];
    const RENDER_FRAMES: usize = 8 * BLOCK;
    for sr in [SR_44K, SR_48K, SR_96K] {
        for lookahead in LOOKAHEADS_MS {
            let mut node = multiband_at(sr);
            node.lookahead = lookahead;
            let mut input = vec![0.0; RENDER_FRAMES * MONO];
            input[0] = 1.0;
            let out = render(&mut node, &input, MONO, sr, MBC_OUT_PORT, |_, _| {});
            let measured = argmax_abs(&out);
            assert_eq!(
                measured,
                node.latency_samples() as usize,
                "sr {sr} lookahead {lookahead} ms: impulse at {measured}, reported {}",
                node.latency_samples()
            );
        }
    }
}

#[test]
fn f3_4_multiband_bypass_keeps_reported_latency() {
    assert_bypass_keeps_latency(
        || multiband_at(SR_48K),
        |node, bypass| node.bypass = bypass,
        SR_48K,
        "multiband",
    );
}

/// Steady-state gain (dB) of the MBC `low` port for a mono sine at `freq`.
fn low_band_gain_db(sr: f32, crossover1: f32, freq: f32) -> f64 {
    const SETTLE_FRAMES: usize = 8 * BLOCK;
    const MEASURE_FRAMES: usize = 16 * BLOCK;
    let mut node = multiband_at(sr);
    node.crossover1 = crossover1;
    let input = sine(freq, 0.5, sr, SETTLE_FRAMES + MEASURE_FRAMES, MONO);
    let low = render(&mut node, &input, MONO, sr, MBC_LOW_PORT, |_, _| {});
    let latency = node.latency_samples() as usize;
    let measured = &low[SETTLE_FRAMES..];
    let reference = &input[SETTLE_FRAMES - latency..SETTLE_FRAMES - latency + MEASURE_FRAMES];
    linear_to_db(rms(measured) / rms(reference))
}

/// Finds the frequency where the low band crosses -6 dB (1/24-octave resolution).
fn low_band_minus_6db_point(sr: f32, crossover1: f32) -> f32 {
    const MINUS_6_DB: f64 = -6.0206;
    const STEP_RATIO: f32 = 1.029_302_2; // 2^(1/24)
    const MAX_STEPS: usize = 96; // 4 octaves = 16x
    let mut freq = crossover1 / 4.0;
    for _ in 0..MAX_STEPS {
        if low_band_gain_db(sr, crossover1, freq) <= MINUS_6_DB {
            return freq;
        }
        freq *= STEP_RATIO;
    }
    panic!("low band never fell below -6 dB");
}

fn assert_low_crossover_realised(sr: f32, crossover1: f32) {
    const EDGE_TOLERANCE: f32 = 0.2;
    const STOPBAND_FACTOR: f32 = 5.0;
    const MAX_STOPBAND_GAIN_DB: f64 = -24.0;
    let edge = low_band_minus_6db_point(sr, crossover1);
    assert!(
        (edge - crossover1).abs() <= crossover1 * EDGE_TOLERANCE,
        "sr {sr}: crossover1 {crossover1} Hz realised -6 dB point at {edge:.1} Hz"
    );
    let stopband = low_band_gain_db(sr, crossover1, crossover1 * STOPBAND_FACTOR);
    assert!(
        stopband < MAX_STOPBAND_GAIN_DB,
        "sr {sr}: low band at {} Hz is {stopband:.1} dB",
        crossover1 * STOPBAND_FACTOR
    );
}

#[test]
fn f3_6_multiband_low_crossover_realises_60hz_at_48k() {
    assert_low_crossover_realised(SR_48K, 60.0);
}

#[test]
fn f3_6_multiband_low_crossover_realises_80hz_at_96k() {
    assert_low_crossover_realised(SR_96K, 80.0);
}

// ---------------------------------------------------------------------------------------
// F3.7 — SpectralDemask fades out on amount -> 0 and on bypass.
// ---------------------------------------------------------------------------------------

const DEMASK_SIDECHAIN_HZ: f32 = 60.0;
const DEMASK_SIDECHAIN_AMP: f32 = 0.8;
/// Main tone placed at the low cut band so the dynamic cut is clearly audible.
const DEMASK_MAIN_HZ: f32 = 150.0;
const DEMASK_MAIN_AMP: f32 = 0.3;
const DEMASK_ACTIVE_BLOCKS: usize = 20;
const DEMASK_TOTAL_BLOCKS: usize = 40;
const DEMASK_MAX_STEP_RATIO: f32 = 1.5;

fn render_demask(set_off: impl Fn(&mut SpectralDemaskNode)) -> Vec<f32> {
    let mut node = SpectralDemaskNode::default();
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(SR_48K, MONO, UNLIMITED_BUDGET_MICROS);
    let frames_total = DEMASK_TOTAL_BLOCKS * BLOCK;
    let main = sine(DEMASK_MAIN_HZ, DEMASK_MAIN_AMP, SR_48K, frames_total, MONO);
    let side = sine(
        DEMASK_SIDECHAIN_HZ,
        DEMASK_SIDECHAIN_AMP,
        SR_48K,
        frames_total,
        MONO,
    );
    let mut output = Vec::with_capacity(frames_total);
    for block in 0..DEMASK_TOTAL_BLOCKS {
        if block == DEMASK_ACTIVE_BLOCKS {
            set_off(&mut node);
        }
        let range = block * BLOCK..(block + 1) * BLOCK;
        let mut main_buf = pool.get_audio_buffer(BLOCK, MONO);
        main_buf.as_raw_mut().copy_from_slice(&main[range.clone()]);
        let mut side_buf = pool.get_audio_buffer(BLOCK, MONO);
        side_buf.as_raw_mut().copy_from_slice(&side[range]);
        let out = node.process_buffer(
            DataBatch::new(vec![DataValue::Audio(main_buf), DataValue::Audio(side_buf)]),
            BLOCK,
            &mut pool,
            &ctx,
        );
        let Some(audio) = out.get(0).and_then(DataValue::as_audio) else {
            panic!("SpectralDemask must output audio");
        };
        output.extend_from_slice(&audio.as_raw()[..BLOCK]);
        out.return_to_pool(&mut pool);
    }
    output
}

fn assert_demask_fades(set_off: impl Fn(&mut SpectralDemaskNode), label: &str) {
    let out = render_demask(set_off);
    let switch = DEMASK_ACTIVE_BLOCKS * BLOCK;
    let reference = max_second_difference(&out[(DEMASK_TOTAL_BLOCKS - 1) * BLOCK..]);
    let transition = max_second_difference(&out[switch - BLOCK..switch + 4 * BLOCK]);
    assert!(
        transition <= reference * DEMASK_MAX_STEP_RATIO,
        "{label}: max |second difference| {transition} across the switch vs steady {reference}"
    );
}

#[test]
fn f3_7_spectral_demask_amount_to_zero_fades_out() {
    assert_demask_fades(|node| node.amount = 0.0, "amount -> 0");
}

#[test]
fn f3_7_spectral_demask_bypass_fades_out() {
    assert_demask_fades(|node| node.bypass = 1.0, "bypass -> 1");
}

// ---------------------------------------------------------------------------------------
// F3.8 — De-esser detector ballistics are sample-rate independent.
// ---------------------------------------------------------------------------------------

/// Sibilant tone; its gain-modulation product at 3x lies below Nyquist at 48 kHz.
const DE_ESS_TONE_HZ: f32 = 7_000.0;
const DE_ESS_TONE_AMP: f32 = 0.5;
const DE_ESS_THRESHOLD_DB: f32 = -26.0;
const DE_ESS_RATIO: f32 = 10.0;
const DE_ESS_MAX_RMS_DIFF_DB: f64 = 0.2;
const DE_ESS_MAX_PRODUCT_DIFF_DB: f64 = 1.0;
const DE_ESS_MODULATION_HARMONIC: f64 = 3.0;

struct DeEsserReport {
    rms: f64,
    modulation_product_dbc: f64,
}

fn de_esser_report(sr: f32) -> DeEsserReport {
    let mut node = DeEsserNode {
        threshold: DE_ESS_THRESHOLD_DB,
        ratio: DE_ESS_RATIO,
        ..DeEsserNode::default()
    };
    let frames = sr as usize;
    let out = render(
        &mut node,
        &sine(DE_ESS_TONE_HZ, DE_ESS_TONE_AMP, sr, frames, MONO),
        MONO,
        sr,
        0,
        |_, _| {},
    );
    // Second half of the second, an integer number of tone periods (7 kHz divides both rates' 0.5 s).
    let steady = &out[frames / 2..];
    let fundamental = tone_amplitude(steady, f64::from(DE_ESS_TONE_HZ), sr);
    let product = tone_amplitude(
        steady,
        f64::from(DE_ESS_TONE_HZ) * DE_ESS_MODULATION_HARMONIC,
        sr,
    );
    DeEsserReport {
        rms: rms(steady),
        modulation_product_dbc: linear_to_db(product / fundamental),
    }
}

#[test]
fn f3_8_de_esser_time_constant_is_sample_rate_independent() {
    let at_48k = de_esser_report(SR_48K);
    let at_96k = de_esser_report(SR_96K);
    let rms_diff_db = linear_to_db(at_96k.rms / at_48k.rms).abs();
    assert!(
        rms_diff_db < DE_ESS_MAX_RMS_DIFF_DB,
        "de-essed RMS differs by {rms_diff_db:.3} dB between 48 and 96 kHz"
    );
    let product_rise_db = at_96k.modulation_product_dbc - at_48k.modulation_product_dbc;
    assert!(
        product_rise_db <= DE_ESS_MAX_PRODUCT_DIFF_DB,
        "gain-modulation product rises {product_rise_db:.2} dB at 96 kHz ({:.1} dBc vs {:.1} dBc)",
        at_96k.modulation_product_dbc,
        at_48k.modulation_product_dbc
    );
}
