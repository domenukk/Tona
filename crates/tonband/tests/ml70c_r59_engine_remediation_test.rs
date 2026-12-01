#![cfg(all(feature = "all_modules", feature = "super-nodes", feature = "std"))]
//! `ML.70c` Round-59 & Round-60 Engine Remediation Gate R Regression Suite (`R59-F01`, `R60-F04`).
//!
//! Covers:
//! - `R59-2(b1)`: `ReverbNode` (`Fdn`, `Spring`, `Shimmer`) `44.1 / 48 / 96 kHz` `0.0`-ULP
//!   `reset()` determinism, mid-stream click-free parameter smoothing, and post-`reset()`
//!   `set_parameter` parity against a fresh `ReverbNode`, plus `size_of::<ReverbNode>() <= 1024`.
//! - `R59-2(b2)`: `Spring` and `Shimmer` honoring `pre_delay` (`0..=200 ms`, `50 ms` onset
//!   at frame `2,400` at `48 kHz` + `tail_samples` accounting) and Mid/Side stereo `width`
//!   (`0.0` wet mono collapse `max|L - R| <= 1e-5` .. `1.8` wide decorrelated spread).
//! - `R59-2(b3)`: Per-sample `ctx.param_slices` (`Param::modulated`) modulation across
//!   `mix`, `decay`, `damping`, `width`, `tension`, and `shimmer` without mutating stored
//!   base scalar parameters (`get_parameter`) and with full `NaN` slice sanitization.
//! - `R59-2(b4)`: Extreme finite `±1e30` + `NaN` + `±Inf` input & tank overflow guard
//!   (`|out| <= 8.0` on both immediate bad block and subsequent recovery blocks), silence-gate
//!   wake lifecycle, and `0` RT heap allocations across a 32-block hot loop.
//! - `R60-2(b1)` (`R60-F04`): `ReverbNode::handle_message` (`ReverbState`) `NaN`/`±Inf`/OOB
//!   sanitization across all 13 fields, FDN parameter hardening, and click-free hot-swap.
//! - `R60-2(b2)` (`R60-F04`): `1.0e40_f64` -> `f32::INFINITY` and non-finite sample-rate
//!   overflow guard across `ReverbNode`, `FdnReverb`, `SpringReverb`, and `ShimmerReverb`.

use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};

use tonband::{
    buffer_pool::{AudioBufferPool, set_allow_pool_expansion},
    graph::{DataBatch, DataValue, GraphMessage, GraphNode, ProcessContext},
    modules::reverb::{
        FdnReverb, PARAM_DAMPING, PARAM_DECAY, PARAM_ER_LEVEL, PARAM_HIGH_DAMPING_HZ,
        PARAM_LOW_RT60_MULT, PARAM_MIX, PARAM_MOD_DEPTH, PARAM_MOD_RATE, PARAM_MODE,
        PARAM_PRE_DELAY, PARAM_RT60, PARAM_SEND_LEVEL, PARAM_SHIMMER, PARAM_SIZE, PARAM_TENSION,
        PARAM_WIDTH, ReverbNode, ReverbState, ShimmerReverb, SpringReverb,
    },
};

const MAX_INLINE_NODE_BYTES: usize = 1_024;
const BLOCK_256: usize = 256;
const STEREO_CHANNELS: usize = 2;
const POOL_WARM_128: usize = 128;

const SR_8K: f32 = 8_000.0;
const SR_8K_F64: f64 = 8_000.0;
const SR_44K1: f32 = 44_100.0;
const SR_44K1_F64: f64 = 44_100.0;
const SR_48K: f32 = 48_000.0;
const SR_48K_F64: f64 = 48_000.0;
const SR_96K: f32 = 96_000.0;
const SR_96K_F64: f64 = 96_000.0;
const SR_192K: f32 = 192_000.0;
const SR_192K_F64: f64 = 192_000.0;
const SR_384K: f32 = 384_000.0;
const SR_384K_F64: f64 = 384_000.0;
const EXTREME_FINITE_F64_SR: f64 = 1.0e40;

const TONE_220_HZ: f32 = 220.0;
const TONE_440_HZ: f32 = 440.0;
const TONE_880_HZ: f32 = 880.0;
const AMP_L_440: f32 = 0.42;
const AMP_L_880: f32 = 0.18;
const AMP_R_220: f32 = 0.31;
const AMP_R_440: f32 = 0.15;

const CLEAN_BLOCKS_6: usize = 6;
const WARM_BLOCKS_2: usize = 2;
const WAKE_BLOCKS_4: usize = 4;
const PREDELAY_BLOCKS_14: usize = 14;
const HOT_BLOCKS_32: usize = 32;
const SILENT_GATE_BLOCKS_96: usize = 96;

const MODE_FDN: f32 = 0.0;
const MODE_SPRING: f32 = 1.0;
const MODE_SHIMMER: f32 = 2.0;

const MONO_COLLAPSE_TOL: f32 = 1.0e-5;
const MIN_STEREO_DIFF_RMS: f32 = 1.0e-3;
const MIN_MOD_DIFF_RMS: f32 = 1.0e-4;
const MIN_AUDIBLE_RMS: f32 = 1.0e-3;
const MAX_SMOOTH_STEP_DELTA: f32 = 0.25;
const PARAM_READBACK_TOL: f32 = 1.0e-6;

const PREDELAY_ZERO_MS: f32 = 0.0;
const PREDELAY_50_MS: f32 = 50.0;
const PREDELAY_150_MS: f32 = 150.0;
const PREDELAY_QUIET_FRAMES_48K: usize = 2_000;
const PREDELAY_ONSET_FRAMES_48K: usize = 2_450;
const PREDELAY_SILENCE_PEAK_TOL: f32 = 1.0e-5;

const WIDTH_MONO_0_0: f32 = 0.0;
const WIDTH_DEFAULT_1_0: f32 = 1.0;
const WIDTH_WIDE_1_8: f32 = 1.8;

const MIX_WET_1_0: f32 = 1.0;
const MIX_TEST_0_85: f32 = 0.85;
const MIX_TEST_0_90: f32 = 0.90;
const MIX_GATE_0_80: f32 = 0.80;
const MIX_SMOOTH_START_0_20: f32 = 0.20;
const MIX_SMOOTH_END_0_95: f32 = 0.95;
const MIX_POST_RESET_0_75: f32 = 0.75;
const MIX_MOD_BASE_0_55: f32 = 0.55;

const DECAY_TEST_0_82: f32 = 0.82;
const DECAY_WIDTH_0_78: f32 = 0.78;
const DECAY_PD_0_80: f32 = 0.80;
const DECAY_MOD_BASE_0_65: f32 = 0.65;
const DECAY_EXTREME_0_92: f32 = 0.92;
const DECAY_GATE_0_05: f32 = 0.05;

const DAMPING_TEST_0_28: f32 = 0.28;
const DAMPING_MOD_BASE_0_50: f32 = 0.50;
const SEND_TEST_0_72: f32 = 0.72;
const SEND_UNITY_1_0: f32 = 1.0;
const SEND_LOW_0_08: f32 = 0.08;
const SEND_POST_RESET_0_60: f32 = 0.60;
const SEND_WAKE_0_70: f32 = 0.70;
const TENSION_TEST_0_65: f32 = 0.65;
const TENSION_MOD_BASE_0_50: f32 = 0.50;
const TENSION_EXTREME_0_85: f32 = 0.85;
const SHIMMER_TEST_0_75: f32 = 0.75;
const SHIMMER_MOD_BASE_0_50: f32 = 0.50;
const SHIMMER_EXTREME_0_95: f32 = 0.95;
const LOW_RT60_EXTREME_3_2: f32 = 3.2;

const MOD_DELTA_NEG: f32 = -0.45;
const MOD_DELTA_POS: f32 = 0.45;
const EXTREME_FINITE_BURST: f32 = 1.0e30;
const MAX_SAFE_TANK_PEAK: f32 = 8.0;
const PARAM_SLICE_SLOTS: usize = 32;
const SINGLE_AUDIO_INPUT: usize = 1;

const IDX_MIX: usize = 0;
const IDX_DECAY: usize = 1;
const IDX_DAMPING: usize = 2;
const IDX_WIDTH: usize = 4;
const IDX_TENSION: usize = 6;
const IDX_SHIMMER: usize = 7;

const REVERB_MODES: &[(&str, f32)] = &[
    ("Fdn", MODE_FDN),
    ("Spring", MODE_SPRING),
    ("Shimmer", MODE_SHIMMER),
];

const MULTI_SRS: &[(f32, f64)] = &[
    (SR_44K1, SR_44K1_F64),
    (SR_48K, SR_48K_F64),
    (SR_96K, SR_96K_F64),
];

struct ThreadTrackingAllocator;

static ALLOC_COUNT: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    static TRACK_THIS_THREAD: Cell<bool> = const { Cell::new(false) };
}

// SAFETY: Delegates directly to `std::alloc::System`; only increments an atomic counter when
// the current thread explicitly enables RT allocation tracking.
unsafe impl GlobalAlloc for ThreadTrackingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        TRACK_THIS_THREAD.with(|flag| {
            if flag.get() {
                ALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
            }
        });
        // SAFETY: Forwarded verbatim to `System::alloc`.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: Forwarded verbatim to `System::dealloc`.
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static GLOBAL_ALLOC: ThreadTrackingAllocator = ThreadTrackingAllocator;

static SUITE_SERIAL_LOCK: Mutex<()> = Mutex::new(());

fn with_rt_alloc_tracking<F: FnOnce()>(f: F) -> usize {
    ALLOC_COUNT.store(0, Ordering::SeqCst);
    TRACK_THIS_THREAD.with(|flag| flag.set(true));
    f();
    TRACK_THIS_THREAD.with(|flag| flag.set(false));
    ALLOC_COUNT.load(Ordering::SeqCst)
}

fn fill_stereo_test_block(buf: &mut [f32], blk: usize, sr: f32) {
    for f in 0..BLOCK_256 {
        let t = ((blk * BLOCK_256 + f) as f32) / sr;
        buf[f * STEREO_CHANNELS] = AMP_L_440 * (core::f32::consts::TAU * TONE_440_HZ * t).sin()
            + AMP_L_880 * (core::f32::consts::TAU * TONE_880_HZ * t).cos();
        buf[f * STEREO_CHANNELS + 1] = AMP_R_220 * (core::f32::consts::TAU * TONE_220_HZ * t).cos()
            - AMP_R_440 * (core::f32::consts::TAU * TONE_440_HZ * t).sin();
    }
}

fn render_reverb_blocks(
    node: &mut ReverbNode,
    pool: &mut AudioBufferPool,
    ctx: &ProcessContext<'_>,
    blocks: usize,
) -> Vec<f32> {
    let sr = if ctx.sample_rate.is_finite() && ctx.sample_rate > 0.0 {
        (ctx.sample_rate as f32).clamp(SR_8K, SR_384K)
    } else {
        SR_48K
    };
    let mut out = Vec::with_capacity(blocks * BLOCK_256 * STEREO_CHANNELS);
    for blk in 0..blocks {
        let mut ib = pool.get_audio_buffer(BLOCK_256, STEREO_CHANNELS);
        fill_stereo_test_block(&mut ib.as_raw_mut()[..BLOCK_256 * STEREO_CHANNELS], blk, sr);
        let mut batch = DataBatch::default();
        batch.push(DataValue::Audio(ib));
        let rendered = node.process_buffer(batch, BLOCK_256, pool, ctx);
        let Some(ab) = rendered[0].as_audio() else {
            panic!("expected stereo Audio output from ReverbNode");
        };
        out.extend_from_slice(&ab.as_raw()[..BLOCK_256 * STEREO_CHANNELS]);
        rendered.return_to_pool(pool);
    }
    out
}

fn split_interleaved_stereo(interleaved: &[f32]) -> (Vec<f32>, Vec<f32>) {
    let frames = interleaved.len() / STEREO_CHANNELS;
    let mut l = Vec::with_capacity(frames);
    let mut r = Vec::with_capacity(frames);
    for pair in interleaved.as_chunks::<STEREO_CHANNELS>().0 {
        l.push(pair[0]);
        r.push(pair[1]);
    }
    (l, r)
}

#[must_use]
fn slice_rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let energy: f64 = samples.iter().map(|&x| f64::from(x) * f64::from(x)).sum();
    (energy / (samples.len() as f64)).sqrt() as f32
}

#[must_use]
fn diff_rms(a: &[f32], b: &[f32]) -> f32 {
    let n = a.len().min(b.len());
    if n == 0 {
        return 0.0;
    }
    let sum_sq: f64 = a[..n]
        .iter()
        .zip(&b[..n])
        .map(|(&x, &y)| {
            let d = f64::from(x) - f64::from(y);
            d * d
        })
        .sum();
    (sum_sq / (n as f64)).sqrt() as f32
}

#[must_use]
fn max_adjacent_delta(samples: &[f32]) -> f32 {
    samples
        .windows(2)
        .map(|w| (w[1] - w[0]).abs())
        .fold(0.0_f32, f32::max)
}

#[must_use]
fn zero_ulp_eq(a: &[f32], b: &[f32]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.to_bits() == y.to_bits())
}

#[test]
fn test_r59_f01_reverb_all_modes_stereo_width_mono_collapse_wide_spread_and_predelay_onset() {
    let _guard = SUITE_SERIAL_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    pool.ensure_warm(POOL_WARM_128);

    for &(mode_lbl, mode_val) in REVERB_MODES {
        for &(sr, sr_f64) in MULTI_SRS {
            let ctx = ProcessContext::new(sr, STEREO_CHANNELS, 0);
            let run_width = |w: f32, p: &mut AudioBufferPool| -> Vec<f32> {
                let mut rev = ReverbNode::default();
                rev.activate(sr_f64, BLOCK_256);
                rev.set_parameter(PARAM_MODE, DataValue::Control(mode_val));
                rev.set_parameter(PARAM_MIX, DataValue::Control(MIX_WET_1_0));
                rev.set_parameter(PARAM_DECAY, DataValue::Control(DECAY_WIDTH_0_78));
                rev.set_parameter(PARAM_PRE_DELAY, DataValue::Control(PREDELAY_ZERO_MS));
                rev.set_parameter(PARAM_WIDTH, DataValue::Control(w));
                render_reverb_blocks(&mut rev, p, &ctx, PREDELAY_BLOCKS_14)
            };
            let out_w0 = run_width(WIDTH_MONO_0_0, &mut pool);
            let out_w18 = run_width(WIDTH_WIDE_1_8, &mut pool);
            let (l0, r0) = split_interleaved_stereo(&out_w0);
            let (l18, r18) = split_interleaved_stereo(&out_w18);

            let max_lr_diff_w0 = l0
                .iter()
                .zip(&r0)
                .map(|(a, b)| (a - b).abs())
                .fold(0.0_f32, f32::max);
            assert!(
                max_lr_diff_w0 <= MONO_COLLAPSE_TOL,
                "ReverbNode({mode_lbl})@{sr}Hz width=0.0 failed wet mono collapse: max|L-R|={max_lr_diff_w0:.6e}"
            );
            assert!(
                diff_rms(&l18, &r18) > MIN_STEREO_DIFF_RMS
                    && diff_rms(&out_w0, &out_w18) > MIN_STEREO_DIFF_RMS,
                "ReverbNode({mode_lbl})@{sr}Hz width=1.8 is a silent no-op vs width=0.0 (lr_diff={:.6e}, w0_vs_w18={:.6e})",
                diff_rms(&l18, &r18),
                diff_rms(&out_w0, &out_w18)
            );
        }

        assert_predelay_onset_and_tail_accounting(mode_lbl, mode_val, &mut pool);
    }
}

fn assert_predelay_onset_and_tail_accounting(
    mode_lbl: &str,
    mode_val: f32,
    pool: &mut AudioBufferPool,
) {
    let ctx48 = ProcessContext::new(SR_48K, STEREO_CHANNELS, 0);
    let mut rev_pd = ReverbNode::default();
    rev_pd.activate(SR_48K_F64, BLOCK_256);
    rev_pd.set_parameter(PARAM_MODE, DataValue::Control(mode_val));
    rev_pd.set_parameter(PARAM_MIX, DataValue::Control(MIX_WET_1_0));
    rev_pd.set_parameter(PARAM_DECAY, DataValue::Control(DECAY_PD_0_80));
    rev_pd.set_parameter(PARAM_PRE_DELAY, DataValue::Control(PREDELAY_ZERO_MS));
    let tail_pd0 = rev_pd.tail_samples();
    rev_pd.set_parameter(PARAM_PRE_DELAY, DataValue::Control(PREDELAY_150_MS));
    let tail_pd150 = rev_pd.tail_samples();
    assert!(
        tail_pd150 > tail_pd0,
        "ReverbNode({mode_lbl}) tail_samples must account for pre_delay: pd0={tail_pd0}, pd150={tail_pd150}"
    );

    rev_pd.set_parameter(PARAM_PRE_DELAY, DataValue::Control(PREDELAY_50_MS));
    let mut pd_out = Vec::with_capacity(HOT_BLOCKS_32 * BLOCK_256 * STEREO_CHANNELS);
    for blk in 0..HOT_BLOCKS_32 {
        let mut ib = pool.get_audio_buffer_zeroed(BLOCK_256, STEREO_CHANNELS);
        if blk == 0 {
            fill_stereo_test_block(
                &mut ib.as_raw_mut()[..BLOCK_256 * STEREO_CHANNELS],
                0,
                SR_48K,
            );
        }
        let mut batch = DataBatch::default();
        batch.push(DataValue::Audio(ib));
        let rendered = rev_pd.process_buffer(batch, BLOCK_256, pool, &ctx48);
        let Some(ab) = rendered[0].as_audio() else {
            panic!("expected stereo Audio output for pre_delay onset probe");
        };
        pd_out.extend_from_slice(&ab.as_raw()[..BLOCK_256 * STEREO_CHANNELS]);
        rendered.return_to_pool(pool);
    }

    let early_peak = pd_out[..PREDELAY_QUIET_FRAMES_48K * STEREO_CHANNELS]
        .iter()
        .fold(0.0_f32, |acc, &x| acc.max(x.abs()));
    let late_rms = slice_rms(&pd_out[PREDELAY_ONSET_FRAMES_48K * STEREO_CHANNELS..]);
    assert!(
        early_peak <= PREDELAY_SILENCE_PEAK_TOL && late_rms > MIN_AUDIBLE_RMS,
        "ReverbNode({mode_lbl})@48kHz pre_delay=50ms violated onset physics (early_peak={early_peak:.6e}, late_rms={late_rms:.6e})"
    );
}

const SLICE_MOD_CASES: &[(&str, f32, usize, &str, f32)] = &[
    (
        "Fdn_mix_slice",
        MODE_FDN,
        IDX_MIX,
        PARAM_MIX,
        MIX_MOD_BASE_0_55,
    ),
    (
        "Fdn_decay_slice",
        MODE_FDN,
        IDX_DECAY,
        PARAM_DECAY,
        DECAY_MOD_BASE_0_65,
    ),
    (
        "Fdn_damping_slice",
        MODE_FDN,
        IDX_DAMPING,
        PARAM_DAMPING,
        DAMPING_MOD_BASE_0_50,
    ),
    (
        "Fdn_width_slice",
        MODE_FDN,
        IDX_WIDTH,
        PARAM_WIDTH,
        WIDTH_DEFAULT_1_0,
    ),
    (
        "Spring_width_slice",
        MODE_SPRING,
        IDX_WIDTH,
        PARAM_WIDTH,
        WIDTH_DEFAULT_1_0,
    ),
    (
        "Spring_tension_slice",
        MODE_SPRING,
        IDX_TENSION,
        PARAM_TENSION,
        TENSION_MOD_BASE_0_50,
    ),
    (
        "Shimmer_width_slice",
        MODE_SHIMMER,
        IDX_WIDTH,
        PARAM_WIDTH,
        WIDTH_DEFAULT_1_0,
    ),
    (
        "Shimmer_shimmer_slice",
        MODE_SHIMMER,
        IDX_SHIMMER,
        PARAM_SHIMMER,
        SHIMMER_MOD_BASE_0_50,
    ),
];

#[test]
fn test_r59_f01_reverb_param_slices_modulation_and_nan_slice_safety() {
    let _guard = SUITE_SERIAL_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    pool.ensure_warm(POOL_WARM_128);

    for &(lbl, mode_val, param_idx, base_name, expected_base) in SLICE_MOD_CASES {
        let (out_neg, rev_neg) =
            run_reverb_with_param_slice(mode_val, param_idx, MOD_DELTA_NEG, &mut pool);
        let (out_pos, rev_pos) =
            run_reverb_with_param_slice(mode_val, param_idx, MOD_DELTA_POS, &mut pool);
        assert!(
            diff_rms(&out_neg, &out_pos) > MIN_MOD_DIFF_RMS,
            "`{lbl}` ctx.param_slices[{param_idx}] modulation was a silent no-op (diff_rms={:.6e})",
            diff_rms(&out_neg, &out_pos)
        );

        let got_neg = rev_neg
            .get_parameter(base_name)
            .and_then(|v| v.as_control())
            .unwrap_or(-1.0);
        let got_pos = rev_pos
            .get_parameter(base_name)
            .and_then(|v| v.as_control())
            .unwrap_or(-1.0);
        assert!(
            (got_neg - expected_base).abs() <= PARAM_READBACK_TOL
                && (got_pos - expected_base).abs() <= PARAM_READBACK_TOL,
            "`{lbl}` Param::modulated mutated stored `{base_name}` ({got_neg}, {got_pos} vs {expected_base})"
        );

        let nan_slice = [f32::NAN; BLOCK_256];
        let mut nan_slices = [None; PARAM_SLICE_SLOTS];
        nan_slices[param_idx] = Some(&nan_slice[..]);
        let mut nan_ctx = ProcessContext::new(SR_48K, STEREO_CHANNELS, 0);
        nan_ctx.param_slices = &nan_slices;
        let mut rev_nan = rev_pos;
        let nan_out = render_reverb_blocks(&mut rev_nan, &mut pool, &nan_ctx, WARM_BLOCKS_2);
        assert!(
            nan_out.iter().all(|x| x.is_finite()),
            "`{lbl}` NaN in param_slices emitted non-finite PCM"
        );
    }
}

fn run_reverb_with_param_slice(
    mode_val: f32,
    param_idx: usize,
    mod_delta: f32,
    pool: &mut AudioBufferPool,
) -> (Vec<f32>, ReverbNode) {
    let mut rev = ReverbNode::default();
    rev.activate(SR_48K_F64, BLOCK_256);
    rev.set_parameter(PARAM_MODE, DataValue::Control(mode_val));
    rev.set_parameter(PARAM_MIX, DataValue::Control(MIX_MOD_BASE_0_55));
    rev.set_parameter(PARAM_DECAY, DataValue::Control(DECAY_MOD_BASE_0_65));
    rev.set_parameter(PARAM_DAMPING, DataValue::Control(DAMPING_MOD_BASE_0_50));
    rev.set_parameter(PARAM_PRE_DELAY, DataValue::Control(PREDELAY_ZERO_MS));
    rev.set_parameter(PARAM_WIDTH, DataValue::Control(WIDTH_DEFAULT_1_0));
    rev.set_parameter(PARAM_TENSION, DataValue::Control(TENSION_MOD_BASE_0_50));
    rev.set_parameter(PARAM_SHIMMER, DataValue::Control(SHIMMER_MOD_BASE_0_50));

    let mod_buf = [mod_delta; BLOCK_256];
    let mut slices = [None; PARAM_SLICE_SLOTS];
    slices[param_idx] = Some(&mod_buf[..]);
    let mut ctx = ProcessContext::new(SR_48K, STEREO_CHANNELS, 0);
    ctx.param_slices = &slices;
    let out = render_reverb_blocks(&mut rev, pool, &ctx, PREDELAY_BLOCKS_14);
    (out, rev)
}

#[test]
fn test_r59_f01_reverb_extreme_1e30_nan_inf_tank_guard_reset_zero_ulp_and_zero_rt_alloc() {
    let _guard = SUITE_SERIAL_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    assert!(
        core::mem::size_of::<ReverbNode>() <= MAX_INLINE_NODE_BYTES,
        "ReverbNode inline size {} B > {MAX_INLINE_NODE_BYTES} B",
        core::mem::size_of::<ReverbNode>()
    );

    set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    pool.ensure_warm(POOL_WARM_128);

    for &(mode_lbl, mode_val) in REVERB_MODES {
        for &(sr, sr_f64) in MULTI_SRS {
            assert_multi_sr_zero_ulp_and_midstream_smoothing(
                mode_lbl, mode_val, sr, sr_f64, &mut pool,
            );
        }
        assert_extreme_burst_recovery_gate_and_rt_alloc(mode_lbl, mode_val, &mut pool);
    }
}

fn assert_multi_sr_zero_ulp_and_midstream_smoothing(
    mode_lbl: &str,
    mode_val: f32,
    sr: f32,
    sr_f64: f64,
    pool: &mut AudioBufferPool,
) {
    let ctx = ProcessContext::new(sr, STEREO_CHANNELS, 0);
    let mut rev = ReverbNode::default();
    rev.activate(SR_96K_F64, BLOCK_256);
    rev.activate(sr_f64, BLOCK_256);
    rev.set_parameter(PARAM_MODE, DataValue::Control(mode_val));
    rev.set_parameter(PARAM_MIX, DataValue::Control(MIX_TEST_0_85));
    rev.set_parameter(PARAM_DECAY, DataValue::Control(DECAY_TEST_0_82));
    rev.set_parameter(PARAM_DAMPING, DataValue::Control(DAMPING_TEST_0_28));
    rev.set_parameter(PARAM_SEND_LEVEL, DataValue::Control(SEND_TEST_0_72));
    rev.set_parameter(PARAM_TENSION, DataValue::Control(TENSION_TEST_0_65));
    rev.set_parameter(PARAM_SHIMMER, DataValue::Control(SHIMMER_TEST_0_75));

    let r1 = render_reverb_blocks(&mut rev, pool, &ctx, CLEAN_BLOCKS_6);
    rev.reset();
    let r2 = render_reverb_blocks(&mut rev, pool, &ctx, CLEAN_BLOCKS_6);
    assert!(
        slice_rms(&r1) > MIN_AUDIBLE_RMS && zero_ulp_eq(&r1, &r2),
        "ReverbNode({mode_lbl})@{sr}Hz 0-ULP reset failed (rms={:.5e}, diff={:.5e})",
        slice_rms(&r1),
        diff_rms(&r1, &r2)
    );

    let mut rev_smooth = ReverbNode::default();
    rev_smooth.activate(sr_f64, BLOCK_256);
    rev_smooth.set_parameter(PARAM_MODE, DataValue::Control(mode_val));
    rev_smooth.set_parameter(PARAM_MIX, DataValue::Control(MIX_SMOOTH_START_0_20));
    rev_smooth.set_parameter(PARAM_SEND_LEVEL, DataValue::Control(SEND_UNITY_1_0));
    let pre = render_reverb_blocks(&mut rev_smooth, pool, &ctx, WARM_BLOCKS_2);
    assert!(rev_smooth.smoother_initialized);

    rev_smooth.set_parameter(PARAM_MIX, DataValue::Control(MIX_SMOOTH_END_0_95));
    rev_smooth.set_parameter(PARAM_SEND_LEVEL, DataValue::Control(SEND_LOW_0_08));
    let mut ib = pool.get_audio_buffer(BLOCK_256, STEREO_CHANNELS);
    fill_stereo_test_block(
        &mut ib.as_raw_mut()[..BLOCK_256 * STEREO_CHANNELS],
        WARM_BLOCKS_2,
        sr,
    );
    let mut step_batch = DataBatch::default();
    step_batch.push(DataValue::Audio(ib));
    let step_out = rev_smooth.process_buffer(step_batch, BLOCK_256, pool, &ctx);
    let Some(step_ab) = step_out[0].as_audio() else {
        panic!("expected step output");
    };
    let (pre_l, pre_r) = split_interleaved_stereo(&pre);
    let (st_l, st_r) = split_interleaved_stereo(&step_ab.as_raw()[..BLOCK_256 * STEREO_CHANNELS]);
    let seam = (st_l[0] - pre_l[pre_l.len() - 1])
        .abs()
        .max((st_r[0] - pre_r[pre_r.len() - 1]).abs());
    let adj = max_adjacent_delta(&st_l).max(max_adjacent_delta(&st_r));
    let send_cur = rev_smooth.send_level_smoother.current;
    step_out.return_to_pool(pool);
    assert!(
        seam <= MAX_SMOOTH_STEP_DELTA
            && adj <= MAX_SMOOTH_STEP_DELTA
            && (SEND_LOW_0_08..SEND_UNITY_1_0).contains(&send_cur),
        "ReverbNode({mode_lbl})@{sr}Hz mid-stream jump clicked (seam={seam:.4}, adj={adj:.4}, send_cur={send_cur:.4})"
    );

    rev_smooth.reset();
    rev_smooth.set_parameter(PARAM_MIX, DataValue::Control(MIX_POST_RESET_0_75));
    rev_smooth.set_parameter(PARAM_SEND_LEVEL, DataValue::Control(SEND_POST_RESET_0_60));
    let post_reset = render_reverb_blocks(&mut rev_smooth, pool, &ctx, WARM_BLOCKS_2);

    let mut fresh = ReverbNode::default();
    fresh.activate(sr_f64, BLOCK_256);
    fresh.set_parameter(PARAM_MODE, DataValue::Control(mode_val));
    fresh.set_parameter(PARAM_MIX, DataValue::Control(MIX_POST_RESET_0_75));
    fresh.set_parameter(PARAM_SEND_LEVEL, DataValue::Control(SEND_POST_RESET_0_60));
    let fresh_out = render_reverb_blocks(&mut fresh, pool, &ctx, WARM_BLOCKS_2);
    assert!(
        zero_ulp_eq(&post_reset, &fresh_out),
        "ReverbNode({mode_lbl})@{sr}Hz post-reset parity failed (diff_rms={:.6e})",
        diff_rms(&post_reset, &fresh_out)
    );
}

fn assert_extreme_burst_recovery_gate_and_rt_alloc(
    mode_lbl: &str,
    mode_val: f32,
    pool: &mut AudioBufferPool,
) {
    let ctx48 = ProcessContext::new(SR_48K, STEREO_CHANNELS, 0);
    let mut rev = ReverbNode::default();
    rev.activate(SR_48K_F64, BLOCK_256);
    rev.set_parameter(PARAM_MODE, DataValue::Control(mode_val));
    rev.set_parameter(PARAM_MIX, DataValue::Control(MIX_TEST_0_90));
    rev.set_parameter(PARAM_DECAY, DataValue::Control(DECAY_EXTREME_0_92));
    rev.set_parameter(
        PARAM_LOW_RT60_MULT,
        DataValue::Control(LOW_RT60_EXTREME_3_2),
    );
    rev.set_parameter(PARAM_TENSION, DataValue::Control(TENSION_EXTREME_0_85));
    rev.set_parameter(PARAM_SHIMMER, DataValue::Control(SHIMMER_EXTREME_0_95));

    let _warm = render_reverb_blocks(&mut rev, pool, &ctx48, WARM_BLOCKS_2);
    let mut bad_ib = pool.get_audio_buffer(BLOCK_256, STEREO_CHANNELS);
    bad_ib.as_raw_mut().fill(f32::NAN);
    bad_ib.as_raw_mut()[0] = f32::INFINITY;
    bad_ib.as_raw_mut()[1] = f32::NEG_INFINITY;
    bad_ib.as_raw_mut()[2] = EXTREME_FINITE_BURST;
    bad_ib.as_raw_mut()[3] = -EXTREME_FINITE_BURST;
    let mut bad_batch = DataBatch::default();
    bad_batch.push(DataValue::Audio(bad_ib));
    let bad_o = rev.process_buffer(bad_batch, BLOCK_256, pool, &ctx48);
    let imm_bad = bad_o[0].as_audio().is_none_or(|ab| {
        ab.as_raw()[..BLOCK_256 * STEREO_CHANNELS]
            .iter()
            .any(|x| !x.is_finite() || x.abs() > MAX_SAFE_TANK_PEAK)
    });
    bad_o.return_to_pool(pool);

    let rec = render_reverb_blocks(&mut rev, pool, &ctx48, CLEAN_BLOCKS_6);
    let rec_bad = rec
        .iter()
        .any(|x| !x.is_finite() || x.abs() > MAX_SAFE_TANK_PEAK)
        || slice_rms(&rec) <= MIN_AUDIBLE_RMS;
    assert!(
        !imm_bad && !rec_bad,
        "ReverbNode({mode_lbl}) extreme NaN/Inf/1e30 recovery failed (imm_bad={imm_bad}, rec_bad={rec_bad})"
    );

    let mut gated = ReverbNode::default();
    gated.activate(SR_48K_F64, BLOCK_256);
    gated.set_parameter(PARAM_MODE, DataValue::Control(mode_val));
    gated.set_parameter(PARAM_MIX, DataValue::Control(MIX_GATE_0_80));
    gated.set_parameter(PARAM_DECAY, DataValue::Control(DECAY_GATE_0_05));
    gated.set_parameter(PARAM_PRE_DELAY, DataValue::Control(PREDELAY_ZERO_MS));
    let _burst = render_reverb_blocks(&mut gated, pool, &ctx48, 1);
    for _ in 0..SILENT_GATE_BLOCKS_96 {
        let zb = pool.get_audio_buffer_zeroed(BLOCK_256, STEREO_CHANNELS);
        let mut z_batch = DataBatch::default();
        z_batch.push(DataValue::Audio(zb));
        gated
            .process_buffer(z_batch, BLOCK_256, pool, &ctx48)
            .return_to_pool(pool);
    }
    gated.set_parameter(PARAM_SEND_LEVEL, DataValue::Control(SEND_WAKE_0_70));
    let wake = render_reverb_blocks(&mut gated, pool, &ctx48, WAKE_BLOCKS_4);
    assert!(
        slice_rms(&wake) > MIN_AUDIBLE_RMS && wake.iter().all(|x| x.is_finite()),
        "ReverbNode({mode_lbl}) failed to wake cleanly after silence gate"
    );

    pool.ensure_warm(POOL_WARM_128);
    pool.set_expansion_policy(false);
    set_allow_pool_expansion(false);
    let rt_allocs = with_rt_alloc_tracking(|| {
        for blk in 0..HOT_BLOCKS_32 {
            let mut ib = pool.get_audio_buffer(BLOCK_256, STEREO_CHANNELS);
            fill_stereo_test_block(
                &mut ib.as_raw_mut()[..BLOCK_256 * STEREO_CHANNELS],
                blk,
                SR_48K,
            );
            let mut batch = pool.get_data_batch(SINGLE_AUDIO_INPUT);
            batch.truncate(0);
            batch.push(DataValue::Audio(ib));
            rev.process_buffer(batch, BLOCK_256, pool, &ctx48)
                .return_to_pool(pool);
        }
    });
    set_allow_pool_expansion(true);
    pool.set_expansion_policy(true);
    assert_eq!(
        rt_allocs, 0,
        "ReverbNode({mode_lbl}) 32-block hot loop allocated {rt_allocs} times"
    );
}

const MAX_HOTSWAP_STEP_DELTA: f32 = 0.45;
const HOTSWAP_MIX_0_72: f32 = 0.72;
const HOTSWAP_DECAY_0_84: f32 = 0.84;
const HOTSWAP_DAMPING_0_35: f32 = 0.35;
const HOTSWAP_PREDELAY_18_0: f32 = 18.0;
const HOTSWAP_WIDTH_1_55: f32 = 1.55;
const HOTSWAP_TENSION_0_62: f32 = 0.62;
const HOTSWAP_SHIMMER_0_45: f32 = 0.45;
const HOTSWAP_SEND_0_88: f32 = 0.88;
const HOTSWAP_MOD_RATE_0_65: f32 = 0.65;
const HOTSWAP_MOD_DEPTH_2_4: f32 = 2.4;
const HOTSWAP_LOW_MULT_1_6: f32 = 1.6;
const HOTSWAP_HIGH_HZ_8400: f32 = 8_400.0;

const OOB_NEG_DAMPING: f32 = -5.0;
const OOB_PREDELAY_MS: f32 = 9_999.0;
const OOB_TENSION: f32 = 99.0;
const OOB_NEG_SEND: f32 = -2.0;
const OOB_MOD_DEPTH: f32 = 500.0;
const FDN_PROBE_SAMPLES: usize = 4_096;
const FDN_BURST_SAMPLES: usize = 256;
const FDN_BURST_AMP: f32 = 0.5;
const FDN_MIN_PEAK: f32 = 1.0e-5;
const KERNEL_TEST_AMP: f32 = 0.4;
const KERNEL_TEST_HALF: f32 = 0.5;
const DECAY_ZERO: f32 = 0.0;
const DECAY_MID_0_65: f32 = 0.65;
const BOUND_TOL: f32 = 1.0e-5;

const ALL_REVERB_PARAM_BOUNDS: &[(&str, f32, f32)] = &[
    (PARAM_MIX, 0.0, 1.0),
    (PARAM_DECAY, 0.0, 0.999),
    (PARAM_DAMPING, 0.0, 0.999),
    (PARAM_PRE_DELAY, 0.0, 200.0),
    (PARAM_WIDTH, 0.0, 2.0),
    (PARAM_MODE, 0.0, 4.0),
    (PARAM_TENSION, 0.0, 1.0),
    (PARAM_SHIMMER, 0.0, 1.0),
    (PARAM_SEND_LEVEL, 0.0, 1.0),
    (PARAM_MOD_RATE, 0.0, 10.0),
    (PARAM_MOD_DEPTH, 0.0, 32.0),
    (PARAM_LOW_RT60_MULT, 0.2, 4.0),
    (PARAM_HIGH_DAMPING_HZ, 500.0, 20_000.0),
    (PARAM_RT60, 0.0, 30.0),
    (PARAM_SIZE, 0.25, 2.0),
    (PARAM_ER_LEVEL, 0.0, 1.0),
];

#[test]
fn test_r60_f04_b1_reverb_state_message_nan_inf_oob_sanitization_and_hotswap() {
    let _guard = SUITE_SERIAL_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    pool.ensure_warm(POOL_WARM_128);
    let ctx48 = ProcessContext::new(SR_48K, STEREO_CHANNELS, 0);

    let mut rev = ReverbNode::default();
    rev.activate(SR_48K_F64, BLOCK_256);
    let mut stream = render_reverb_blocks(&mut rev, &mut pool, &ctx48, WAKE_BLOCKS_4);
    let valid_state = ReverbState {
        mix: HOTSWAP_MIX_0_72,
        decay: HOTSWAP_DECAY_0_84,
        damping: HOTSWAP_DAMPING_0_35,
        pre_delay: HOTSWAP_PREDELAY_18_0,
        width: HOTSWAP_WIDTH_1_55,
        mode: MODE_FDN,
        tension: HOTSWAP_TENSION_0_62,
        shimmer: HOTSWAP_SHIMMER_0_45,
        send_level: HOTSWAP_SEND_0_88,
        mod_rate: HOTSWAP_MOD_RATE_0_65,
        mod_depth: HOTSWAP_MOD_DEPTH_2_4,
        low_rt60_mult: HOTSWAP_LOW_MULT_1_6,
        high_damping_hz: HOTSWAP_HIGH_HZ_8400,
        ..ReverbState::default()
    };
    rev.handle_message(GraphMessage::Custom(Arc::new(valid_state)));
    assert!(
        (rev.get_parameter(PARAM_MIX)
            .and_then(|v| v.as_control())
            .unwrap_or(-1.0)
            - HOTSWAP_MIX_0_72)
            .abs()
            <= PARAM_READBACK_TOL
            && (rev
                .get_parameter(PARAM_WIDTH)
                .and_then(|v| v.as_control())
                .unwrap_or(-1.0)
                - HOTSWAP_WIDTH_1_55)
                .abs()
                <= PARAM_READBACK_TOL,
        "valid ReverbState message must update get_parameter readback"
    );
    stream.extend_from_slice(&render_reverb_blocks(
        &mut rev,
        &mut pool,
        &ctx48,
        WAKE_BLOCKS_4,
    ));
    let (l_ch, _) = split_interleaved_stereo(&stream);
    assert!(
        max_adjacent_delta(&l_ch) <= MAX_HOTSWAP_STEP_DELTA,
        "mid-stream ReverbState hot-swap clicked: max_adj_delta={:.5}",
        max_adjacent_delta(&l_ch)
    );

    assert_poisoned_reverb_state_sanitized(&mut pool, &ctx48);
}

fn assert_poisoned_reverb_state_sanitized(pool: &mut AudioBufferPool, ctx48: &ProcessContext<'_>) {
    let mut adv = ReverbNode::default();
    adv.activate(SR_48K_F64, BLOCK_256);
    let _warm = render_reverb_blocks(&mut adv, pool, ctx48, WARM_BLOCKS_2);
    let poisoned = ReverbState {
        mix: f32::NAN,
        decay: f32::INFINITY,
        damping: OOB_NEG_DAMPING,
        pre_delay: OOB_PREDELAY_MS,
        width: f32::NAN,
        mode: f32::NEG_INFINITY,
        tension: OOB_TENSION,
        shimmer: f32::NAN,
        send_level: OOB_NEG_SEND,
        mod_rate: f32::NAN,
        mod_depth: OOB_MOD_DEPTH,
        low_rt60_mult: f32::NAN,
        high_damping_hz: f32::NAN,
        rt60: f32::INFINITY,
        size: f32::NAN,
        er_level: f32::NEG_INFINITY,
    };
    adv.handle_message(GraphMessage::Custom(Arc::new(poisoned)));

    for &(pname, lo, hi) in ALL_REVERB_PARAM_BOUNDS {
        let got = adv.get_parameter(pname).and_then(|v| v.as_control());
        assert!(
            matches!(got, Some(v) if v.is_finite() && v >= lo - BOUND_TOL && v <= hi + BOUND_TOL),
            "ReverbNode::handle_message(poisoned) left `{pname}` = {got:?} outside [{lo}, {hi}]"
        );
    }
    assert!(
        adv.fdn.feedback.is_finite()
            && adv.fdn.damping.is_finite()
            && adv.fdn.mod_rate.is_finite()
            && adv.fdn.mod_depth.is_finite()
            && adv.fdn.low_rt60_mult.is_finite()
            && adv.fdn.high_damping_hz.is_finite(),
        "poisoned ReverbState corrupted FdnReverb fields"
    );

    let mut fdn_peak = 0.0_f32;
    for i in 0..FDN_PROBE_SAMPLES {
        let x = if i < FDN_BURST_SAMPLES {
            FDN_BURST_AMP
        } else {
            0.0
        };
        let (yl, yr) = adv.fdn.process(x, -x);
        assert!(yl.is_finite() && yr.is_finite(), "FDN output non-finite");
        fdn_peak = fdn_peak.max(yl.abs()).max(yr.abs());
    }
    assert!(fdn_peak > FDN_MIN_PEAK, "FDN silent after poisoned state");

    let post = render_reverb_blocks(&mut adv, pool, ctx48, WAKE_BLOCKS_4);
    assert!(
        post.iter()
            .all(|x| x.is_finite() && x.abs() <= MAX_SAFE_TANK_PEAK)
            && slice_rms(&post) > MIN_AUDIBLE_RMS,
        "ReverbNode::process_buffer failed after poisoned ReverbState"
    );
}

#[test]
fn test_r60_f04_b2_reverb_extreme_f64_sr_overflow_and_kernel_inf_nan_sr_guard() {
    let _guard = SUITE_SERIAL_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    pool.ensure_warm(POOL_WARM_128);
    let ctx_extreme = ProcessContext::new(f32::INFINITY, STEREO_CHANNELS, 0);

    for &(mode_lbl, mode_val) in REVERB_MODES {
        for &dec_val in &[DECAY_ZERO, DECAY_MID_0_65] {
            let mut rev = ReverbNode::default();
            rev.activate(EXTREME_FINITE_F64_SR, BLOCK_256);
            rev.set_parameter(PARAM_MODE, DataValue::Control(mode_val));
            rev.set_parameter(PARAM_MIX, DataValue::Control(MIX_TEST_0_85));
            rev.set_parameter(PARAM_DECAY, DataValue::Control(dec_val));
            rev.set_parameter(PARAM_PRE_DELAY, DataValue::Control(PREDELAY_ZERO_MS));
            assert!(
                rev.sample_rate.is_finite()
                    && (SR_8K..=SR_384K).contains(&rev.sample_rate)
                    && rev.fdn.sample_rate.is_finite()
                    && (SR_8K..=SR_384K).contains(&rev.fdn.sample_rate),
                "ReverbNode({mode_lbl}, decay={dec_val}) activate(1e40) overflowed sample_rate: node_sr={}, fdn_sr={}",
                rev.sample_rate,
                rev.fdn.sample_rate
            );
            let out = render_reverb_blocks(&mut rev, &mut pool, &ctx_extreme, WAKE_BLOCKS_4);
            assert!(
                rev.sample_rate.is_finite()
                    && rev.fdn.sample_rate.is_finite()
                    && out
                        .iter()
                        .all(|x| x.is_finite() && x.abs() <= MAX_SAFE_TANK_PEAK),
                "ReverbNode({mode_lbl}, decay={dec_val}) process_buffer(sr=Inf) corrupted state"
            );
        }
    }

    assert_reverb_kernels_and_boundary_srs(&mut pool);
}

fn assert_reverb_kernels_and_boundary_srs(pool: &mut AudioBufferPool) {
    let mut fdn = FdnReverb::with_sample_rate(f32::INFINITY);
    assert!(
        fdn.sample_rate.is_finite() && (SR_8K..=SR_384K).contains(&fdn.sample_rate),
        "FdnReverb::with_sample_rate(Inf) failed: sr={}",
        fdn.sample_rate
    );
    fdn.set_sample_rate(f32::INFINITY);
    let (fl, fr) = fdn.process(KERNEL_TEST_AMP, -KERNEL_TEST_AMP);
    assert!(
        fdn.sample_rate.is_finite() && fl.is_finite() && fr.is_finite(),
        "FdnReverb::set_sample_rate(Inf) failed: sr={}, out=({fl}, {fr})",
        fdn.sample_rate
    );
    fdn.set_sample_rate(f32::NAN);
    assert!(fdn.sample_rate.is_finite(), "FdnReverb NaN sr guard failed");

    let mut shim = ShimmerReverb::new();
    let (sl, sr_o) = shim.process(
        KERNEL_TEST_AMP,
        -KERNEL_TEST_AMP,
        DECAY_ZERO,
        KERNEL_TEST_HALF,
        f32::INFINITY,
    );
    assert!(
        sl.is_finite() && sr_o.is_finite() && shim.diffusion.iter().all(|d| d.is_finite()),
        "ShimmerReverb::process(size=0, sr=Inf) produced non-finite state"
    );

    let mut spr = SpringReverb::new();
    let (pl, pr) = spr.process(
        KERNEL_TEST_AMP,
        -KERNEL_TEST_AMP,
        DECAY_ZERO,
        KERNEL_TEST_HALF,
        KERNEL_TEST_HALF,
        f32::INFINITY,
    );
    assert!(
        pl.is_finite() && pr.is_finite() && spr.lp_state.iter().all(|d| d.is_finite()),
        "SpringReverb::process(sr=Inf) produced non-finite state"
    );

    for &(sr, sr_f64) in &[
        (SR_8K, SR_8K_F64),
        (SR_96K, SR_96K_F64),
        (SR_192K, SR_192K_F64),
        (SR_384K, SR_384K_F64),
    ] {
        let ctx = ProcessContext::new(sr, STEREO_CHANNELS, 0);
        for &(mode_lbl, mode_val) in REVERB_MODES {
            let mut rev = ReverbNode::default();
            rev.activate(sr_f64, BLOCK_256);
            rev.set_parameter(PARAM_MODE, DataValue::Control(mode_val));
            rev.set_parameter(PARAM_MIX, DataValue::Control(MIX_GATE_0_80));
            rev.set_parameter(PARAM_DECAY, DataValue::Control(DECAY_WIDTH_0_78));
            let pcm = render_reverb_blocks(&mut rev, pool, &ctx, CLEAN_BLOCKS_6);
            assert!(
                slice_rms(&pcm) > MIN_AUDIBLE_RMS
                    && pcm
                        .iter()
                        .all(|x| x.is_finite() && x.abs() <= MAX_SAFE_TANK_PEAK),
                "ReverbNode({mode_lbl})@{sr}Hz failed boundary SR render"
            );
        }
    }
}
