#![cfg(any(feature = "all_modules", feature = "aot-exports"))]
//! Adversarial QA tests (`ML.74-D1`) for [`tonband::modules::de_esser::DeEsserNode`].
//!
//! Exercises exact decibel threshold boundaries (`-60.0..=0.0 dB`), out-of-range control inputs,
//! `ratio = 1.0` (`1:1` unity compression), and compression-ratio monotonicity.

use tonband::{
    buffer_pool::set_allow_pool_expansion,
    graph::{
        AudioBuffer, AudioBufferPool, DataBatch, DataValue, GraphNode, NodeId, ProcessContext,
        RenderSubsystemMask, Transport,
        context::{EMPTY_PARAM_SLICES, ProcessingPrecision, VisualizerConfig},
    },
    modules::de_esser::{
        DEFAULT_RATIO, DEFAULT_THRESHOLD_DB, DeEsserNode, MAX_THRESHOLD_DB, MIN_RATIO,
        MIN_THRESHOLD_DB,
    },
};

const SAMPLE_RATE_HZ: f64 = 44_100.0;
const BLOCK_FRAMES: usize = 512;
const WARMUP_BLOCKS: usize = 12;
const MONO_CHANNELS: usize = 1;
const SIBILANCE_HZ: f32 = 8_000.0;
const MODERATE_SIBILANCE_AMP: f32 = 0.5;
const LOUD_SIBILANCE_AMP: f32 = 0.8;
const HOT_OVER_ZERO_DB_AMP: f32 = 1.8;
const SUB_MINUS_60DB_WHISPER_AMP: f32 = 0.000_4;
const AGGRESSIVE_THRESHOLD_DB: f32 = -26.0;
const DEEP_THRESHOLD_DB: f32 = -40.0;
const OUT_OF_RANGE_HIGH_THRESHOLD_DB: f32 = 12.0;
const OUT_OF_RANGE_LOW_THRESHOLD_DB: f32 = -120.0;
const LOW_COMPRESSION_RATIO: f32 = 2.0;
const MAX_COMPRESSION_RATIO: f32 = 20.0;
const OUT_OF_RANGE_SUB_UNITY_RATIO: f32 = 0.1;
const OUT_OF_RANGE_HUGE_RATIO: f32 = 100.0;
const UNITY_PASSTHROUGH_TOLERANCE: f64 = 1e-4;
const RATIO_ONE_MAX_REL_DIFF: f64 = 0.01;
const DEFAULT_BPM: f32 = 120.0;

fn build_sine_block(
    pool: &mut AudioBufferPool,
    freq_hz: f32,
    amplitude: f32,
    block_idx: usize,
) -> (AudioBuffer, Vec<f32>) {
    let mut buf = pool.get_audio_buffer_zeroed(BLOCK_FRAMES, MONO_CHANNELS);
    let raw = buf.as_raw_mut();
    let mut dry = Vec::with_capacity(BLOCK_FRAMES);
    let base_sample = block_idx * BLOCK_FRAMES;
    for (offset, slot) in raw.iter_mut().enumerate().take(BLOCK_FRAMES) {
        let t = ((base_sample + offset) as f32) / (SAMPLE_RATE_HZ as f32);
        let sample = (core::f32::consts::TAU * freq_hz * t).sin() * amplitude;
        *slot = sample;
        dry.push(sample);
    }
    (buf, dry)
}

fn rms_of(samples: &[f32]) -> f64 {
    assert!(!samples.is_empty(), "cannot compute RMS of empty buffer");
    let mut energy = 0.0_f64;
    for &s in samples {
        assert!(s.is_finite(), "non-finite sample {s} in DeEsser output");
        energy += f64::from(s).powi(2);
    }
    (energy / (samples.len() as f64)).sqrt()
}

fn measure_steady_state_de_esser(
    threshold_db: f32,
    ratio: f32,
    freq_hz: f32,
    amplitude: f32,
) -> (DeEsserNode, f64, f64, f32) {
    set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let mut node = DeEsserNode::default();
    node.activate_impl(SAMPLE_RATE_HZ, BLOCK_FRAMES);
    let transport = Transport {
        bpm: DEFAULT_BPM,
        ..Transport::default()
    };
    let ctx = ProcessContext {
        active_take: None,
        budget_start_time: None,
        precision: ProcessingPrecision::F32,
        sample_rate: SAMPLE_RATE_HZ,
        transport: &transport,
        delta_time: 1.0 / (SAMPLE_RATE_HZ as f32),
        channels: MONO_CHANNELS,
        node_id: NodeId::default(),
        status_queue: None,
        ipc_status_queue: None,
        auto_bypass_active: false,
        budget_micros: u64::MAX,
        hardware_input: None,
        param_slices: &EMPTY_PARAM_SLICES,
        parameters: &[],
        parameter_registry: &[],
        visualizer_config: VisualizerConfig::default(),
        realtime_safety_checks: false,
        subsystem_mask: RenderSubsystemMask::LIVE_ALL,
    };

    let mut last_in_rms = 0.0_f64;
    let mut last_out_rms = 0.0_f64;
    let mut last_max_diff = 0.0_f32;
    for block_idx in 0..WARMUP_BLOCKS {
        let (in_buf, dry) = build_sine_block(&mut pool, freq_hz, amplitude, block_idx);
        let batch = DataBatch::new(vec![
            DataValue::Audio(in_buf),
            DataValue::Control(threshold_db),
            DataValue::Control(ratio),
        ]);
        let out_batch = node.process_buffer(batch, BLOCK_FRAMES, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out_batch.get(0) else {
            panic!("DeEsserNode must emit an audio output buffer");
        };
        let out_slice = &out_buf.as_raw()[..BLOCK_FRAMES];
        last_in_rms = rms_of(&dry);
        last_out_rms = rms_of(out_slice);
        last_max_diff = dry
            .iter()
            .zip(out_slice.iter())
            .fold(0.0_f32, |acc, (&d, &w)| acc.max((d - w).abs()));
    }
    (node, last_in_rms, last_out_rms, last_max_diff)
}

#[test]
fn de_esser_threshold_exact_boundaries_minus_60_and_zero_db() {
    let (_, whisper_in, whisper_out, whisper_diff) = measure_steady_state_de_esser(
        MIN_THRESHOLD_DB,
        MAX_COMPRESSION_RATIO,
        SIBILANCE_HZ,
        SUB_MINUS_60DB_WHISPER_AMP,
    );
    assert!(
        (whisper_out - whisper_in).abs() < 1e-7 && whisper_diff < 1e-6,
        "Signal below MIN_THRESHOLD_DB (-60 dB) must pass unattenuated: in={whisper_in}, out={whisper_out}, diff={whisper_diff}"
    );

    let (_, zero_in, zero_out, zero_diff) = measure_steady_state_de_esser(
        MAX_THRESHOLD_DB,
        MAX_COMPRESSION_RATIO,
        SIBILANCE_HZ,
        MODERATE_SIBILANCE_AMP,
    );
    assert!(
        (zero_out - zero_in).abs() < UNITY_PASSTHROUGH_TOLERANCE && zero_diff < 1e-5,
        "0.5 peak (-6 dBFS) sibilant below MAX_THRESHOLD_DB (0 dB) must not be attenuated: in={zero_in}, out={zero_out}, diff={zero_diff}"
    );

    let (_, _, default_out, _) = measure_steady_state_de_esser(
        DEFAULT_THRESHOLD_DB,
        DEFAULT_RATIO,
        SIBILANCE_HZ,
        MODERATE_SIBILANCE_AMP,
    );
    let (_, _, min_thresh_out, _) = measure_steady_state_de_esser(
        MIN_THRESHOLD_DB,
        DEFAULT_RATIO,
        SIBILANCE_HZ,
        MODERATE_SIBILANCE_AMP,
    );
    assert!(
        min_thresh_out < default_out && default_out < zero_out,
        "Expected stricter attenuation as threshold drops (-60 dB < -20 dB < 0 dB): rms(-60)={min_thresh_out:.5}, rms(-20)={default_out:.5}, rms(0)={zero_out:.5}"
    );
}

#[test]
fn de_esser_ratio_one_is_unity_passthrough() {
    let (_, in_rms, out_rms, max_diff) = measure_steady_state_de_esser(
        DEEP_THRESHOLD_DB,
        MIN_RATIO,
        SIBILANCE_HZ,
        MODERATE_SIBILANCE_AMP,
    );
    let rel_diff = (in_rms - out_rms).abs() / in_rms;
    assert!(
        rel_diff <= RATIO_ONE_MAX_REL_DIFF && max_diff <= 0.01,
        "Compression ratio 1.0 (1:1) must apply zero gain reduction above threshold, got in_rms={in_rms:.5}, out_rms={out_rms:.5} (rel_diff={rel_diff:.4}, max_diff={max_diff:.4})"
    );
}

#[test]
fn de_esser_higher_ratio_produces_stronger_sibilance_attenuation() {
    let (_, in_rms, out_low_ratio, _) = measure_steady_state_de_esser(
        AGGRESSIVE_THRESHOLD_DB,
        LOW_COMPRESSION_RATIO,
        SIBILANCE_HZ,
        LOUD_SIBILANCE_AMP,
    );
    let (_, _, out_mid_ratio, _) = measure_steady_state_de_esser(
        AGGRESSIVE_THRESHOLD_DB,
        DEFAULT_RATIO,
        SIBILANCE_HZ,
        LOUD_SIBILANCE_AMP,
    );
    let (_, _, out_high_ratio, _) = measure_steady_state_de_esser(
        AGGRESSIVE_THRESHOLD_DB,
        MAX_COMPRESSION_RATIO,
        SIBILANCE_HZ,
        LOUD_SIBILANCE_AMP,
    );
    assert!(
        out_high_ratio < out_mid_ratio && out_mid_ratio < out_low_ratio && out_low_ratio < in_rms,
        "Higher compression ratio must attenuate sibilance more strongly (rms(20:1) < rms(5:1) < rms(2:1) < in_rms): in={in_rms:.5}, 2:1={out_low_ratio:.5}, 5:1={out_mid_ratio:.5}, 20:1={out_high_ratio:.5}"
    );
}

#[test]
fn de_esser_out_of_range_threshold_and_ratio_clamp_and_stay_finite() {
    for &(thresh_db, ratio) in &[
        (OUT_OF_RANGE_LOW_THRESHOLD_DB, DEFAULT_RATIO),
        (OUT_OF_RANGE_HIGH_THRESHOLD_DB, DEFAULT_RATIO),
        (DEFAULT_THRESHOLD_DB, OUT_OF_RANGE_SUB_UNITY_RATIO),
        (DEFAULT_THRESHOLD_DB, OUT_OF_RANGE_HUGE_RATIO),
        (f32::NEG_INFINITY, DEFAULT_RATIO),
        (f32::INFINITY, DEFAULT_RATIO),
    ] {
        let (_, _, out_rms, _) =
            measure_steady_state_de_esser(thresh_db, ratio, SIBILANCE_HZ, LOUD_SIBILANCE_AMP);
        assert!(
            out_rms.is_finite() && out_rms > 0.0,
            "DeEsser output RMS must stay finite and non-zero for threshold={thresh_db}, ratio={ratio}, got {out_rms}"
        );
    }

    let (_, _, clamped_zero_out, _) = measure_steady_state_de_esser(
        MAX_THRESHOLD_DB,
        MAX_COMPRESSION_RATIO,
        SIBILANCE_HZ,
        HOT_OVER_ZERO_DB_AMP,
    );
    let (node_over_max, hot_in_rms, over_max_out, _) = measure_steady_state_de_esser(
        OUT_OF_RANGE_HIGH_THRESHOLD_DB,
        MAX_COMPRESSION_RATIO,
        SIBILANCE_HZ,
        HOT_OVER_ZERO_DB_AMP,
    );
    assert!(
        (MIN_THRESHOLD_DB..=MAX_THRESHOLD_DB).contains(&node_over_max.threshold),
        "DeEsserNode::threshold must clamp to [{MIN_THRESHOLD_DB}, {MAX_THRESHOLD_DB}] dB, got {}",
        node_over_max.threshold
    );
    assert!(
        (over_max_out - clamped_zero_out).abs() < 1e-4 && over_max_out < hot_in_rms,
        "Out-of-range +12 dB threshold must clamp to 0 dB ceiling: over_max_out={over_max_out:.5}, zero_db_out={clamped_zero_out:.5}, hot_in={hot_in_rms:.5}"
    );
}
