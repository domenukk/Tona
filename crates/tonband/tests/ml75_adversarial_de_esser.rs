#![cfg(any(feature = "all_modules", feature = "aot-exports"))]
//! Round-2 adversarial QA tests (`ML.75-T`) for [`tonband::modules::de_esser::DeEsserNode`],
//! covering sample-rate invariance (`22_050` Hz and `96_000` Hz), split-band vowel preservation
//! under simultaneous sibilance, `MIN_GAIN` floor bounds, sample-accurate `Audio` modulation on
//! declared `threshold`/`ratio` ports, and `NaN` / `-Infinity` control clamping.

use tonband::{
    buffer_pool::set_allow_pool_expansion,
    graph::{
        AudioBuffer, AudioBufferPool, DataBatch, DataValue, GraphNode, NodeId, ProcessContext,
        RenderSubsystemMask, Transport,
        context::{EMPTY_PARAM_SLICES, ProcessingPrecision, VisualizerConfig},
    },
    modules::de_esser::{
        DEFAULT_RATIO, DEFAULT_THRESHOLD_DB, DeEsserNode, MAX_RATIO, MAX_THRESHOLD_DB,
        MIN_THRESHOLD_DB,
    },
};

const SAMPLE_RATE_22K_HZ: f64 = 22_050.0;
const SAMPLE_RATE_44K_HZ: f64 = 44_100.0;
const SAMPLE_RATE_96K_HZ: f64 = 96_000.0;
const BLOCK_FRAMES: usize = 512;
const WARMUP_BLOCKS: usize = 16;
const MONO_CHANNELS: usize = 1;
const DEFAULT_BPM: f32 = 120.0;

const VOWEL_FUNDAMENTAL_HZ: f32 = 220.0;
const SIBILANCE_HZ: f32 = 8_000.0;
const VOWEL_AMP: f32 = 0.45;
const SIBILANCE_AMP: f32 = 0.55;
const EXTREME_HOT_AMP: f32 = 2.0;

const AGGRESSIVE_THRESHOLD_DB: f32 = -28.0;
const DEEP_MOD_THRESHOLD_DB: f32 = -55.0;
const HIGH_COMPRESSION_RATIO: f32 = 12.0;

const MAX_VOWEL_DRIFT_DB: f64 = 0.60;
const MIN_SIBILANCE_REDUCTION_DB: f64 = 4.0;
const MAX_REDUCTION_DB_WITH_MARGIN: f64 = 21.0;
const MOD_TAIL_START_FRAME: usize = 64;
const MIN_AUDIO_MOD_REDUCTION_RATIO: f64 = 0.85;

#[must_use]
fn make_process_context(sample_rate_hz: f64, transport: &Transport) -> ProcessContext<'_> {
    ProcessContext {
        active_take: None,
        budget_start_time: None,
        precision: ProcessingPrecision::F32,
        sample_rate: sample_rate_hz,
        transport,
        delta_time: 1.0 / (sample_rate_hz as f32),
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
    }
}

#[must_use]
fn build_two_tone_block(
    pool: &mut AudioBufferPool,
    sample_rate_hz: f64,
    tones: &[(f32, f32)],
    block_idx: usize,
) -> (AudioBuffer, Vec<f32>) {
    let mut buf = pool.get_audio_buffer_zeroed(BLOCK_FRAMES, MONO_CHANNELS);
    let raw = buf.as_raw_mut();
    let mut dry = Vec::with_capacity(BLOCK_FRAMES);
    let base_sample = block_idx * BLOCK_FRAMES;
    let sr = sample_rate_hz as f32;
    for (offset, slot) in raw.iter_mut().enumerate().take(BLOCK_FRAMES) {
        let t = ((base_sample + offset) as f32) / sr;
        let sample: f32 = tones
            .iter()
            .map(|&(freq_hz, amp)| (core::f32::consts::TAU * freq_hz * t).sin() * amp)
            .sum();
        *slot = sample;
        dry.push(sample);
    }
    (buf, dry)
}

#[must_use]
fn rms_of(samples: &[f32]) -> f64 {
    assert!(!samples.is_empty(), "cannot compute RMS of empty slice");
    let mut sum_sq = 0.0_f64;
    for &s in samples {
        assert!(s.is_finite(), "non-finite sample {s} in DeEsser output");
        sum_sq += f64::from(s).powi(2);
    }
    (sum_sq / (samples.len() as f64)).sqrt()
}

#[must_use]
fn dft_magnitude_at_hz(samples: &[f32], freq_hz: f32, sample_rate_hz: f64) -> f64 {
    let n = samples.len().max(1) as f64;
    let omega = core::f64::consts::TAU * f64::from(freq_hz) / sample_rate_hz;
    let (mut re, mut im) = (0.0_f64, 0.0_f64);
    for (idx, &s) in samples.iter().enumerate() {
        let phase = omega * (idx as f64);
        re += f64::from(s) * phase.cos();
        im -= f64::from(s) * phase.sin();
    }
    2.0 * re.hypot(im) / n
}

#[test]
fn de_esser_sample_rate_invariance_22050_and_96000_hz() {
    set_allow_pool_expansion(true);
    let transport = Transport {
        bpm: DEFAULT_BPM,
        ..Transport::default()
    };

    for sr in [SAMPLE_RATE_22K_HZ, SAMPLE_RATE_96K_HZ] {
        let mut pool = AudioBufferPool::new();
        let ctx = make_process_context(sr, &transport);

        // 1. 220 Hz vowel tone passes cleanly with minimal attenuation at both 22.05k and 96k.
        let mut low_node = DeEsserNode::default();
        low_node.activate_impl(sr, BLOCK_FRAMES);
        let mut low_in_rms = 0.0_f64;
        let mut low_out_rms = 0.0_f64;
        for blk in 0..WARMUP_BLOCKS {
            let (in_buf, dry) =
                build_two_tone_block(&mut pool, sr, &[(VOWEL_FUNDAMENTAL_HZ, VOWEL_AMP)], blk);
            let out_batch = low_node.process_buffer(
                DataBatch::new(vec![
                    DataValue::Audio(in_buf),
                    DataValue::Control(AGGRESSIVE_THRESHOLD_DB),
                    DataValue::Control(HIGH_COMPRESSION_RATIO),
                ]),
                BLOCK_FRAMES,
                &mut pool,
                &ctx,
            );
            let Some(DataValue::Audio(out_buf)) = out_batch.get(0) else {
                panic!("DeEsserNode must return audio output");
            };
            low_in_rms = rms_of(&dry);
            low_out_rms = rms_of(&out_buf.as_raw()[..BLOCK_FRAMES]);
        }
        let low_delta_db = (20.0 * (low_out_rms / low_in_rms).log10()).abs();
        assert!(
            low_delta_db <= MAX_VOWEL_DRIFT_DB,
            "220 Hz vowel drifted by {low_delta_db:.3} dB at sr={sr} Hz"
        );

        // 2. 8 kHz sibilant is strongly attenuated at both 22.05k and 96k.
        let mut sib_node = DeEsserNode::default();
        sib_node.activate_impl(sr, BLOCK_FRAMES);
        let mut sib_in_rms = 0.0_f64;
        let mut sib_out_rms = 0.0_f64;
        for blk in 0..WARMUP_BLOCKS {
            let (in_buf, dry) =
                build_two_tone_block(&mut pool, sr, &[(SIBILANCE_HZ, SIBILANCE_AMP)], blk);
            let out_batch = sib_node.process_buffer(
                DataBatch::new(vec![
                    DataValue::Audio(in_buf),
                    DataValue::Control(AGGRESSIVE_THRESHOLD_DB),
                    DataValue::Control(HIGH_COMPRESSION_RATIO),
                ]),
                BLOCK_FRAMES,
                &mut pool,
                &ctx,
            );
            let Some(DataValue::Audio(out_buf)) = out_batch.get(0) else {
                panic!("DeEsserNode must return audio output");
            };
            sib_in_rms = rms_of(&dry);
            sib_out_rms = rms_of(&out_buf.as_raw()[..BLOCK_FRAMES]);
        }
        let reduction_db = 20.0 * (sib_in_rms / sib_out_rms).log10();
        assert!(
            reduction_db >= MIN_SIBILANCE_REDUCTION_DB,
            "8 kHz sibilant at sr={sr} Hz expected >= {MIN_SIBILANCE_REDUCTION_DB} dB reduction, got {reduction_db:.2} dB"
        );
    }
}

#[test]
fn de_esser_split_band_preserves_low_formant_while_attenuating_simultaneous_sibilant() {
    set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let transport = Transport {
        bpm: DEFAULT_BPM,
        ..Transport::default()
    };
    let ctx = make_process_context(SAMPLE_RATE_44K_HZ, &transport);
    let mut node = DeEsserNode::default();
    node.activate_impl(SAMPLE_RATE_44K_HZ, BLOCK_FRAMES);

    let tones = [
        (VOWEL_FUNDAMENTAL_HZ, VOWEL_AMP),
        (SIBILANCE_HZ, SIBILANCE_AMP),
    ];
    let mut last_dry = Vec::new();
    let mut last_wet = Vec::new();
    for blk in 0..WARMUP_BLOCKS {
        let (in_buf, dry) = build_two_tone_block(&mut pool, SAMPLE_RATE_44K_HZ, &tones, blk);
        let out_batch = node.process_buffer(
            DataBatch::new(vec![
                DataValue::Audio(in_buf),
                DataValue::Control(AGGRESSIVE_THRESHOLD_DB),
                DataValue::Control(MAX_RATIO),
            ]),
            BLOCK_FRAMES,
            &mut pool,
            &ctx,
        );
        let Some(DataValue::Audio(out_buf)) = out_batch.get(0) else {
            panic!("DeEsserNode must return audio output");
        };
        last_dry = dry;
        last_wet = out_buf.as_raw()[..BLOCK_FRAMES].to_vec();
    }

    let dry_220 = dft_magnitude_at_hz(&last_dry, VOWEL_FUNDAMENTAL_HZ, SAMPLE_RATE_44K_HZ);
    let wet_220 = dft_magnitude_at_hz(&last_wet, VOWEL_FUNDAMENTAL_HZ, SAMPLE_RATE_44K_HZ);
    let dry_8k = dft_magnitude_at_hz(&last_dry, SIBILANCE_HZ, SAMPLE_RATE_44K_HZ);
    let wet_8k = dft_magnitude_at_hz(&last_wet, SIBILANCE_HZ, SAMPLE_RATE_44K_HZ);

    let low_drift_db = (20.0 * (wet_220 / dry_220).log10()).abs();
    let sib_cut_db = 20.0 * (dry_8k / wet_8k).log10();
    assert!(
        low_drift_db <= MAX_VOWEL_DRIFT_DB,
        "Split-band DeEsser must preserve simultaneous 220 Hz fundamental within {MAX_VOWEL_DRIFT_DB} dB, got {low_drift_db:.3} dB"
    );
    assert!(
        sib_cut_db >= MIN_SIBILANCE_REDUCTION_DB,
        "Split-band DeEsser must attenuate simultaneous 8 kHz sibilant by >= {MIN_SIBILANCE_REDUCTION_DB} dB, got {sib_cut_db:.2} dB"
    );

    // Verify MIN_GAIN (0.1 = -20 dB) floor prevents complete high-band silence on hot inputs.
    let mut hot_node = DeEsserNode::default();
    hot_node.activate_impl(SAMPLE_RATE_44K_HZ, BLOCK_FRAMES);
    let mut hot_in_rms = 0.0_f64;
    let mut hot_out_rms = 0.0_f64;
    for blk in 0..WARMUP_BLOCKS {
        let (in_buf, dry) = build_two_tone_block(
            &mut pool,
            SAMPLE_RATE_44K_HZ,
            &[(SIBILANCE_HZ, EXTREME_HOT_AMP)],
            blk,
        );
        let out_batch = hot_node.process_buffer(
            DataBatch::new(vec![
                DataValue::Audio(in_buf),
                DataValue::Control(MIN_THRESHOLD_DB),
                DataValue::Control(MAX_RATIO),
            ]),
            BLOCK_FRAMES,
            &mut pool,
            &ctx,
        );
        let Some(DataValue::Audio(out_buf)) = out_batch.get(0) else {
            panic!("DeEsserNode must return audio output");
        };
        hot_in_rms = rms_of(&dry);
        hot_out_rms = rms_of(&out_buf.as_raw()[..BLOCK_FRAMES]);
    }
    let hot_reduction_db = 20.0 * (hot_in_rms / hot_out_rms).log10();
    assert!(
        hot_out_rms > 0.0 && hot_reduction_db <= MAX_REDUCTION_DB_WITH_MARGIN,
        "MIN_GAIN (0.1) must cap maximum sibilance attenuation near 20 dB, got {hot_reduction_db:.2} dB"
    );
}

#[test]
fn de_esser_audio_rate_modulation_on_declared_audio_ports_threshold_and_ratio() {
    set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let transport = Transport {
        bpm: DEFAULT_BPM,
        ..Transport::default()
    };
    let ctx = make_process_context(SAMPLE_RATE_44K_HZ, &transport);
    let mut node = DeEsserNode::default();
    node.activate_impl(SAMPLE_RATE_44K_HZ, BLOCK_FRAMES);

    // Warm up the sibilance envelope follower at 0 dB threshold (no gain reduction yet).
    for blk in 0..WARMUP_BLOCKS {
        let (in_buf, _) = build_two_tone_block(
            &mut pool,
            SAMPLE_RATE_44K_HZ,
            &[(SIBILANCE_HZ, SIBILANCE_AMP)],
            blk,
        );
        let warm_out = node.process_buffer(
            DataBatch::new(vec![
                DataValue::Audio(in_buf),
                DataValue::Control(MAX_THRESHOLD_DB),
                DataValue::Control(MAX_RATIO),
            ]),
            BLOCK_FRAMES,
            &mut pool,
            &ctx,
        );
        assert_ne!(warm_out.len(), 0);
    }

    // Feed an Audio-rate threshold buffer (`#[inputs(threshold(Control, Audio, ...))]`):
    // sample 0 is `0.0 dB` (no compression), samples `1..512` step to `-55.0 dB` (heavy compression).
    let (in_buf, dry) = build_two_tone_block(
        &mut pool,
        SAMPLE_RATE_44K_HZ,
        &[(SIBILANCE_HZ, SIBILANCE_AMP)],
        WARMUP_BLOCKS,
    );
    let mut thresh_audio = pool.get_audio_buffer_zeroed(BLOCK_FRAMES, MONO_CHANNELS);
    let thresh_raw = thresh_audio.as_raw_mut();
    thresh_raw[0] = MAX_THRESHOLD_DB;
    for slot in thresh_raw.iter_mut().take(BLOCK_FRAMES).skip(1) {
        *slot = DEEP_MOD_THRESHOLD_DB;
    }

    let out_batch = node.process_buffer(
        DataBatch::new(vec![
            DataValue::Audio(in_buf),
            DataValue::Audio(thresh_audio),
            DataValue::Control(MAX_RATIO),
        ]),
        BLOCK_FRAMES,
        &mut pool,
        &ctx,
    );
    let Some(DataValue::Audio(out_buf)) = out_batch.get(0) else {
        panic!("DeEsserNode must return audio output");
    };
    let dry_tail_rms = rms_of(&dry[MOD_TAIL_START_FRAME..BLOCK_FRAMES]);
    let wet_tail_rms = rms_of(&out_buf.as_raw()[MOD_TAIL_START_FRAME..BLOCK_FRAMES]);
    assert!(
        wet_tail_rms <= dry_tail_rms * MIN_AUDIO_MOD_REDUCTION_RATIO,
        "DeEsserNode declares `threshold(Control, Audio, ...)` but ignored per-sample Audio modulation after sample 0: dry_tail_rms={dry_tail_rms:.5}, wet_tail_rms={wet_tail_rms:.5}"
    );
}

#[test]
fn de_esser_non_finite_neg_infinity_and_nan_control_clamping() {
    set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let transport = Transport {
        bpm: DEFAULT_BPM,
        ..Transport::default()
    };
    let ctx = make_process_context(SAMPLE_RATE_44K_HZ, &transport);

    // 1. `f32::NAN` on `threshold` and `ratio` has explicit fallback arms `DEFAULT_THRESHOLD_DB` (-20 dB)
    //    and `DEFAULT_RATIO` (5.0) in `DeEsserNode::process` (`de_esser.rs:110-120`).
    let mut nan_node = DeEsserNode::default();
    nan_node.activate_impl(SAMPLE_RATE_44K_HZ, BLOCK_FRAMES);
    let (in_buf, _) = build_two_tone_block(
        &mut pool,
        SAMPLE_RATE_44K_HZ,
        &[(SIBILANCE_HZ, SIBILANCE_AMP)],
        0,
    );
    let nan_out = nan_node.process_buffer(
        DataBatch::new(vec![
            DataValue::Audio(in_buf),
            DataValue::Control(f32::NAN),
            DataValue::Control(f32::NAN),
        ]),
        BLOCK_FRAMES,
        &mut pool,
        &ctx,
    );
    assert_ne!(nan_out.len(), 0);
    assert!(
        (nan_node.threshold - DEFAULT_THRESHOLD_DB).abs() < f32::EPSILON
            && (nan_node.ratio - DEFAULT_RATIO).abs() < f32::EPSILON,
        "NaN Control inputs should fall back to DEFAULT_THRESHOLD_DB ({DEFAULT_THRESHOLD_DB}) and DEFAULT_RATIO ({DEFAULT_RATIO}), got threshold={}, ratio={}",
        nan_node.threshold,
        nan_node.ratio
    );

    // 2. `f32::NEG_INFINITY` dB threshold should clamp to `MIN_THRESHOLD_DB` (-60 dB) or `DEFAULT_THRESHOLD_DB` (-20 dB),
    //    never `MAX_THRESHOLD_DB` (0.0 dB, which disables sibilance reduction completely).
    let mut neg_inf_node = DeEsserNode::default();
    neg_inf_node.activate_impl(SAMPLE_RATE_44K_HZ, BLOCK_FRAMES);
    let (in_buf_inf, _) = build_two_tone_block(
        &mut pool,
        SAMPLE_RATE_44K_HZ,
        &[(SIBILANCE_HZ, SIBILANCE_AMP)],
        0,
    );
    let inf_out = neg_inf_node.process_buffer(
        DataBatch::new(vec![
            DataValue::Audio(in_buf_inf),
            DataValue::Control(f32::NEG_INFINITY),
            DataValue::Control(DEFAULT_RATIO),
        ]),
        BLOCK_FRAMES,
        &mut pool,
        &ctx,
    );
    assert_ne!(inf_out.len(), 0);
    assert!(
        neg_inf_node.threshold <= DEFAULT_THRESHOLD_DB,
        "f32::NEG_INFINITY threshold must not turn into 0.0 dB (MAX_THRESHOLD_DB), got threshold={}",
        neg_inf_node.threshold
    );
}
