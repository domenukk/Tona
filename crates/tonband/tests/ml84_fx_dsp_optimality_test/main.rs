//! `ML.84` — Core FX & Mastering DSP optimality, physical accuracy, sample-rate invariance,
//! and real-time zero-allocation integration suite covering:
//! - [`TapeEffectNode`]: $C^1$ monotonic drive law, `-18 dBFS` auto-gain, `8.5 Hz` capstan flutter,
//!   `72 Hz` playback `head_bump`, and magnetic hysteresis + dynamic HF self-erasure.
//! - [`ChorusNode`]: `Classic`, 3-phase dual-LFO BBD string `Ensemble`, cross-coupled dual-BBD
//!   spatial `Dimension`, and sample-rate-invariant `20 kHz -> 7.5 kHz` BBD `warmth`.
//! - [`ReverbNode`]: physical `rt60` across `44.1 / 48 / 96 kHz`, zero-alloc room `size`,
//!   8-tap stereo `er_level`, studio `Plate`, and 1980s nonlinear `Gated` drum reverb.
//! - [`MasterBusNode`]: `preset = 5.0` (`#transparent`) flat reference mastering profile and
//!   `ModuleRegistry` SSOT enum/parameter registration across all four modules.

mod reverb_and_master;

use std::{
    alloc::{GlobalAlloc, Layout, System},
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
};

use tonband::{
    buffer_pool::{AudioBufferPool, set_allow_pool_expansion},
    graph::{DataBatch, DataValue, GraphNode, ProcessContext},
    modules::{
        ChorusMode, ChorusNode,
        tape_effect::{
            DEFAULT_FLUTTER_RATE_HZ, HEAD_BUMP_FREQ_HZ, HEAD_BUMP_MAX_DB, MAX_FLUTTER_RATE_HZ,
            MIN_FLUTTER_RATE_HZ, TapeEffectNode,
        },
    },
};

struct CountingAlloc;

static TRACK_ALLOCS: AtomicBool = AtomicBool::new(false);
static ALLOC_COUNT: AtomicUsize = AtomicUsize::new(0);
pub(crate) static SUITE_LOCK: Mutex<()> = Mutex::new(());

// SAFETY: Delegates directly to `std::alloc::System` while counting allocations when armed.
unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if TRACK_ALLOCS.load(Ordering::Relaxed) {
            ALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
        }
        // SAFETY: Delegates directly to `std::alloc::System`.
        unsafe { System.alloc(layout) }
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        if TRACK_ALLOCS.load(Ordering::Relaxed) {
            ALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
        }
        // SAFETY: Delegates directly to `std::alloc::System`.
        unsafe { System.alloc_zeroed(layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        if TRACK_ALLOCS.load(Ordering::Relaxed) {
            ALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
        }
        // SAFETY: Delegates directly to `std::alloc::System`.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: Delegates directly to `std::alloc::System`.
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static GLOBAL_ALLOC: CountingAlloc = CountingAlloc;

pub(crate) const SR_44K1: f32 = 44_100.0;
pub(crate) const SR_48K: f32 = 48_000.0;
pub(crate) const SR_96K: f32 = 96_000.0;
pub(crate) const STANDARD_SRS: [f32; 3] = [SR_44K1, SR_48K, SR_96K];
pub(crate) const BLOCK_FRAMES: usize = 256;
const MONO_CH: usize = 1;
pub(crate) const STEREO_CH: usize = 2;
const POOL_WARM_BUFFERS: usize = 64;
pub(crate) const RT_AUDIT_BLOCKS: usize = 32;
pub(crate) const MAX_INLINE_NODE_BYTES: usize = 1_024;
pub(crate) const DB_PER_AMP_DECADE: f64 = 20.0;
pub(crate) const DB_PER_POWER_DECADE: f64 = 10.0;
const NOMINAL_RMS_M18DB: f64 = 0.125;
const TAPE_MAX_DRIVE_STEP_DELTA: f32 = 0.04;
const TAPE_MAX_M18_GAIN_ERR_DB: f64 = 2.5;
const TAPE_SEAM_MAX_DB: f64 = 0.15;
const CHORUS_ENS_MIN_WIDTH: f64 = 0.35;
const CHORUS_ENS_MIN_CORR: f64 = 0.25;
const CHORUS_ENS_MAX_MONO_LOSS_DB: f64 = 2.0;
const CHORUS_DIM_MIN_WIDTH: f64 = 0.24;
const CHORUS_DIM_MIN_CORR: f64 = 0.50;
const CHORUS_DIM_MAX_MONO_LOSS_DB: f64 = 1.5;
const CHORUS_MODE_SWITCH_MAX_JUMP: f32 = 0.04;
pub(crate) const SR_192K: f32 = 192_000.0;
pub(crate) const RT60_REL_TOL: f64 = 0.15;
pub(crate) const RT60_SR_SPREAD_REL_TOL: f64 = 0.06;
pub(crate) const EPS: f64 = 1.0e-12;

pub(crate) fn count_rt_allocs<F: FnOnce()>(f: F) -> usize {
    ALLOC_COUNT.store(0, Ordering::SeqCst);
    TRACK_ALLOCS.store(true, Ordering::SeqCst);
    f();
    TRACK_ALLOCS.store(false, Ordering::SeqCst);
    ALLOC_COUNT.load(Ordering::SeqCst)
}

pub(crate) fn warm_pool(frames: usize, channels: usize) -> AudioBufferPool {
    set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let held: Vec<_> = (0..POOL_WARM_BUFFERS)
        .map(|_| pool.get_audio_buffer_zeroed(frames, channels))
        .collect();
    for buf in held {
        pool.return_audio_buffer(buf);
    }
    pool
}

pub(crate) fn rms_f64(s: &[f32]) -> f64 {
    if s.is_empty() {
        0.0
    } else {
        (s.iter().map(|&v| f64::from(v).powi(2)).sum::<f64>() / (s.len() as f64)).sqrt()
    }
}

pub(crate) fn spread_of(v: &[f64]) -> f64 {
    v.iter().copied().fold(f64::NEG_INFINITY, f64::max)
        - v.iter().copied().fold(f64::INFINITY, f64::min)
}

pub(crate) fn chorus_batch(buf: tonband::graph::AudioBuffer, ctl: [f32; 5]) -> DataBatch {
    let mut v = Vec::with_capacity(6);
    v.push(DataValue::Audio(buf));
    v.extend(ctl.into_iter().map(DataValue::Control));
    DataBatch::new(v)
}

pub(crate) fn set_params(node: &mut dyn GraphNode, pairs: &[(&str, f32)]) {
    for &(name, val) in pairs {
        node.set_parameter(name, DataValue::Control(val));
    }
}

pub(crate) fn fill_stereo_sine(
    raw: &mut [f32],
    blk: usize,
    sr: f32,
    freq: f32,
    amp: f32,
    r_sign: f32,
) {
    for (i, p) in raw.as_chunks_mut::<2>().0.iter_mut().enumerate() {
        let t = ((blk * BLOCK_FRAMES + i) as f32) / sr;
        let s = amp * (core::f32::consts::TAU * freq * t).sin();
        *p = [s, s * r_sign];
    }
}

pub(crate) fn run_stereo_sine_blocks(
    node: &mut dyn GraphNode,
    (sr, freq, amp, r_sign): (f32, f32, f32, f32),
    (blocks, skip_blk): (usize, usize),
) -> (Vec<f32>, Vec<f32>) {
    let mut pool = warm_pool(BLOCK_FRAMES, STEREO_CH);
    let ctx = ProcessContext::new(sr, STEREO_CH, 0);
    let (mut left, mut right) = (Vec::new(), Vec::new());
    for blk in 0..blocks {
        let mut b = pool.get_audio_buffer_zeroed(BLOCK_FRAMES, STEREO_CH);
        fill_stereo_sine(b.as_raw_mut(), blk, sr, freq, amp, r_sign);
        let inp = DataBatch::new(vec![DataValue::Audio(b)]);
        let mut res = node.process_buffer(inp, BLOCK_FRAMES, &mut pool, &ctx);
        if let Some(ob) = res.take_audio(0, &mut pool) {
            if blk >= skip_blk {
                for p in ob.as_raw().as_chunks::<2>().0 {
                    left.push(p[0]);
                    right.push(p[1]);
                }
            }
            pool.return_audio_buffer(ob);
        }
    }
    (left, right)
}

fn goertzel_rms(samples: &[f32], freq_hz: f64, sr: f64) -> f64 {
    let n = samples.len();
    if n == 0 {
        return 0.0;
    }
    let omega = core::f64::consts::TAU * freq_hz / sr;
    let mut re = 0.0_f64;
    let mut im = 0.0_f64;
    for (i, &s) in samples.iter().enumerate() {
        let w = 0.5 * (1.0 - (core::f64::consts::TAU * (i as f64) / (n as f64)).cos());
        let x = f64::from(s) * w;
        let ang = omega * (i as f64);
        re += x * ang.cos();
        im -= x * ang.sin();
    }
    let coherent_amp = 4.0 * re.hypot(im) / (n as f64);
    coherent_amp / core::f64::consts::SQRT_2
}

fn measure_sine_thd(samples: &[f32], f0: f64, sr: f64) -> f64 {
    let fund = goertzel_rms(samples, f0, sr).max(EPS);
    let mut harm_sq = 0.0_f64;
    let mut k = 2usize;
    while (k as f64) * f0 < sr * 0.45 && k <= 12 {
        let hk = goertzel_rms(samples, (k as f64) * f0, sr);
        harm_sq += hk * hk;
        k += 1;
    }
    harm_sq.sqrt() / fund
}

fn render_tape_sine(
    sr: f32,
    freq_hz: f32,
    amp: f32,
    drive: f32,
    head_bump: f32,
    oversample: f32,
) -> Vec<f32> {
    let mut pool = warm_pool(BLOCK_FRAMES, MONO_CH);
    let ctx = ProcessContext::new(sr, MONO_CH, 0);
    let mut node = TapeEffectNode {
        drive,
        wow_depth: 0.0,
        flutter_depth: 0.0,
        tone: 20_000.0,
        mix: 1.0,
        oversample,
        head_bump,
        ..TapeEffectNode::new()
    };
    node.activate(f64::from(sr), BLOCK_FRAMES);
    let blocks = ((sr * 0.35) as usize) / BLOCK_FRAMES;
    let mut out_all = Vec::with_capacity(blocks * BLOCK_FRAMES);
    for blk in 0..blocks {
        let mut in_buf = pool.get_audio_buffer_zeroed(BLOCK_FRAMES, MONO_CH);
        for (i, slot) in in_buf.as_raw_mut().iter_mut().enumerate() {
            let t = ((blk * BLOCK_FRAMES + i) as f32) / sr;
            *slot = amp * (core::f32::consts::TAU * freq_hz * t).sin();
        }
        let mut batch = DataBatch::with_capacity_and_pool(1, &mut pool);
        batch.push(DataValue::Audio(in_buf));
        let mut res = node.process_buffer(batch, BLOCK_FRAMES, &mut pool, &ctx);
        if let Some(buf) = res.take_audio(0, &mut pool) {
            out_all.extend_from_slice(buf.as_raw());
            pool.return_audio_buffer(buf);
        }
    }
    out_all
}

#[test]
fn test_ml84_tape_drive_continuity_autogain_thd_and_peak_ceiling() {
    let _lock = SUITE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    assert!((TapeEffectNode::map_drive_gain(0.0) - 1.0).abs() <= f32::EPSILON);
    for step in 0..1000usize {
        let d0 = (step as f32) * 0.01;
        let d1 = ((step + 1) as f32) * 0.01;
        let g0 = TapeEffectNode::map_drive_gain(d0);
        let g1 = TapeEffectNode::map_drive_gain(d1);
        assert!(g1 > g0, "Drive non-monotonic @{d0}: {g0}->{g1}");
        assert!((g1 - g0).abs() < TAPE_MAX_DRIVE_STEP_DELTA, "step @{d0}");
    }

    let amp_m18 = (NOMINAL_RMS_M18DB * core::f64::consts::SQRT_2) as f32;
    let skip = (SR_48K * 0.10) as usize;
    let mut prev_thd = 0.0_f64;
    for &drive in &[0.0_f32, 0.5, 1.0, 1.5, 2.0, 2.4, 3.0, 4.0] {
        let pcm = render_tape_sine(SR_48K, 440.0, amp_m18, drive, 0.0, 1.0);
        let tail = &pcm[skip..];
        let err_db = DB_PER_AMP_DECADE * (rms_f64(tail) / NOMINAL_RMS_M18DB).log10();
        assert!(
            err_db.abs() <= TAPE_MAX_M18_GAIN_ERR_DB,
            "d={drive}: {err_db:+.2}dB"
        );
        let thd = measure_sine_thd(tail, 440.0, f64::from(SR_48K));
        assert!(thd > prev_thd, "THD @{drive}: {thd:.5} <= {prev_thd:.5}");
        prev_thd = thd;
    }

    let rms_099 = rms_f64(&render_tape_sine(SR_48K, 440.0, amp_m18, 0.99, 0.0, 1.0)[skip..]);
    let rms_100 = rms_f64(&render_tape_sine(SR_48K, 440.0, amp_m18, 1.00, 0.0, 1.0)[skip..]);
    let seam_db = (DB_PER_AMP_DECADE * (rms_100 / rms_099).log10()).abs();
    assert!(seam_db < TAPE_SEAM_MAX_DB, "seam {seam_db:.3}dB");

    for &drive in &[0.0_f32, 0.99, 1.0, 2.4, 4.0, 7.0, 10.0] {
        let full = render_tape_sine(SR_48K, 440.0, 1.0, drive, 0.0, 1.0);
        let peak = full[skip..].iter().fold(0.0_f32, |a, &s| a.max(s.abs()));
        assert!(peak.is_finite() && peak < 1.0, "d={drive} peak={peak:.4}");
    }
}

#[test]
fn test_ml84_tape_flutter_headbump_erasure_safety_and_zero_rt_alloc() {
    let _lock = SUITE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let proto = TapeEffectNode::new();
    let params = proto.parameters();
    let find_p = |n: &str| {
        params
            .iter()
            .find(|p| p.name == n)
            .unwrap_or_else(|| panic!("{n}"))
    };
    let fl = find_p("flutter_rate");
    assert_eq!(
        (fl.default, fl.min, fl.max),
        (
            DEFAULT_FLUTTER_RATE_HZ,
            MIN_FLUTTER_RATE_HZ,
            MAX_FLUTTER_RATE_HZ
        )
    );
    let hb = find_p("head_bump");
    assert_eq!((hb.default, hb.min, hb.max), (0.0, 0.0, 1.0));

    let mut boosts_72 = Vec::new();
    for &sr in &STANDARD_SRS {
        let skip = (sr * 0.10) as usize;
        let flat = rms_f64(&render_tape_sine(sr, HEAD_BUMP_FREQ_HZ, 0.15, 0.0, 0.0, 1.0)[skip..]);
        let bump = rms_f64(&render_tape_sine(sr, HEAD_BUMP_FREQ_HZ, 0.15, 0.0, 1.0, 1.0)[skip..]);
        let boost_db = DB_PER_AMP_DECADE * (bump / flat).log10();
        assert!(
            (boost_db - f64::from(HEAD_BUMP_MAX_DB)).abs() < 0.45,
            "{boost_db:+.2}dB"
        );
        boosts_72.push(boost_db);
    }
    assert!(spread_of(&boosts_72) < 0.25, "{boosts_72:?}");

    let skip48 = (SR_48K * 0.10) as usize;
    let tape_rms = |f, a, d| rms_f64(&render_tape_sine(SR_48K, f, a, d, 0.0, 1.0)[skip48..]);
    let quiet_db =
        DB_PER_AMP_DECADE * (tape_rms(8_000.0, 0.06, 0.5) / tape_rms(440.0, 0.06, 0.5)).log10();
    let hot_db =
        DB_PER_AMP_DECADE * (tape_rms(8_000.0, 0.75, 5.0) / tape_rms(440.0, 0.75, 5.0)).log10();
    assert!(
        hot_db < quiet_db - 1.2,
        "erasure: q={quiet_db:+.2} h={hot_db:+.2}"
    );

    // Zero RT heap allocations + extreme NaN/Inf recovery + 0-ULP reset parity.
    let mut pool = warm_pool(BLOCK_FRAMES, STEREO_CH);
    let ctx = ProcessContext::new(SR_48K, STEREO_CH, 0);
    let mut tape = TapeEffectNode {
        drive: 2.8,
        flutter_rate: MIN_FLUTTER_RATE_HZ,
        flutter_depth: 0.04,
        head_bump: 0.75,
        ..TapeEffectNode::new()
    };
    tape.activate(f64::from(SR_48K), BLOCK_FRAMES);
    let run_const_block = |node: &mut TapeEffectNode, val: f32, p: &mut AudioBufferPool| {
        let mut buf = p.get_audio_buffer_zeroed(BLOCK_FRAMES, STEREO_CH);
        buf.as_raw_mut().fill(val);
        let mut out = node.process_buffer(
            DataBatch::new(vec![DataValue::Audio(buf)]),
            BLOCK_FRAMES,
            p,
            &ctx,
        );
        let pcm = out[0]
            .as_audio()
            .map_or_else(Vec::new, |b| b.as_raw().to_vec());
        out.clear(p);
        pcm
    };
    let expected_first = run_const_block(&mut tape, 0.2, &mut pool);

    let mut spare = DataBatch::with_capacity_and_pool(1, &mut pool);
    let allocs = count_rt_allocs(|| {
        for blk in 0..RT_AUDIT_BLOCKS {
            let mut b = pool.get_audio_buffer_zeroed(BLOCK_FRAMES, STEREO_CH);
            b.as_raw_mut().fill(if blk % 2 == 0 { 0.25 } else { -0.20 });
            let mut inp = core::mem::replace(&mut spare, DataBatch::new(Vec::new()));
            inp.clear(&mut pool);
            inp.push(DataValue::Audio(b));
            let mut out = tape.process_buffer(inp, BLOCK_FRAMES, &mut pool, &ctx);
            out.clear(&mut pool);
            spare = out;
        }
    });
    assert_eq!(allocs, 0, "TapeEffect allocs={allocs}");
    assert!(
        run_const_block(&mut tape, f32::NAN, &mut pool)
            .iter()
            .all(|s| s.is_finite())
    );
    assert!(
        run_const_block(&mut tape, 1.0e30, &mut pool)
            .iter()
            .all(|s| s.is_finite() && s.abs() < 1.0)
    );
    tape.set_sample_rate(SR_96K);
    tape.set_sample_rate(SR_48K);
    tape.reset();
    assert_eq!(run_const_block(&mut tape, 0.2, &mut pool), expected_first);
}

fn render_chorus_saw(
    sr: f32,
    f0: f32,
    mode: ChorusMode,
    (rate, depth, mix, warmth): (f32, f32, f32, f32),
) -> (f64, f64, f64) {
    let mut pool = warm_pool(BLOCK_FRAMES, STEREO_CH);
    let ctx = ProcessContext::new(sr, STEREO_CH, 0);
    let mut node = ChorusNode::new();
    node.activate(f64::from(sr), BLOCK_FRAMES);
    let blocks = ((sr * 1.4) as usize) / BLOCK_FRAMES;
    let skip_blk = ((sr * 0.2) as usize) / BLOCK_FRAMES;
    let max_h = ((sr * 0.42 / f0) as usize).min(32);
    let (mut el, mut er, mut dot, mut em, mut es) = (0.0_f64, 0.0_f64, 0.0_f64, 0.0_f64, 0.0_f64);

    for blk in 0..blocks {
        let mut in_buf = pool.get_audio_buffer_zeroed(BLOCK_FRAMES, STEREO_CH);
        for (i, pair) in in_buf
            .as_raw_mut()
            .as_chunks_mut::<2>()
            .0
            .iter_mut()
            .enumerate()
        {
            let t = ((blk * BLOCK_FRAMES + i) as f32) / sr;
            let mut s = 0.0_f32;
            for k in 1..=max_h {
                let sign = if (k & 1) == 1 { 1.0 } else { -1.0 };
                s += sign * (core::f32::consts::TAU * f0 * (k as f32) * t).sin() / (k as f32);
            }
            *pair = [s * 0.32, s * 0.32];
        }
        let batch = chorus_batch(in_buf, [rate, depth, mix, f32::from(mode as u8), warmth]);
        let mut out = node.process_buffer(batch, BLOCK_FRAMES, &mut pool, &ctx);
        if let Some(buf) = out.take_audio(0, &mut pool) {
            if blk >= skip_blk {
                for pair in buf.as_raw().as_chunks::<2>().0 {
                    let (l, r) = (f64::from(pair[0]), f64::from(pair[1]));
                    let (m, sd) = (f64::midpoint(l, r), 0.5 * (l - r));
                    el += l * l;
                    er += r * r;
                    dot += l * r;
                    em += m * m;
                    es += sd * sd;
                }
            }
            pool.return_audio_buffer(buf);
        }
    }
    let width = (es / em.max(EPS)).sqrt();
    let corr = dot / (el * er).sqrt().max(EPS);
    let mono_loss_db = -DB_PER_POWER_DECADE * (em / f64::midpoint(el, er).max(EPS)).log10();
    (width, corr, mono_loss_db)
}

fn measure_chorus_mode_switch_jump(
    channels: usize,
    from: ChorusMode,
    to: ChorusMode,
    mix: f32,
) -> f32 {
    let mut pool = warm_pool(BLOCK_FRAMES, channels);
    let ctx = ProcessContext::new(SR_48K, channels, 0);
    let mut ch = ChorusNode::new();
    ch.activate(f64::from(SR_48K), BLOCK_FRAMES);
    let mut prev = [0.0_f32; STEREO_CH];
    let mut max_jump = 0.0_f32;
    for blk in 0..18usize {
        let mode = if blk < 10 { from } else { to };
        let mut b = pool.get_audio_buffer_zeroed(BLOCK_FRAMES, channels);
        for (i, frame) in b.as_raw_mut().chunks_exact_mut(channels).enumerate() {
            let t = ((blk * BLOCK_FRAMES + i) as f32) / SR_48K;
            frame.fill(0.45 * (core::f32::consts::TAU * 220.0 * t).sin());
        }
        let inp = chorus_batch(b, [1.1, 0.75, mix, f32::from(mode as u8), 0.35]);
        let mut out = ch.process_buffer(inp, BLOCK_FRAMES, &mut pool, &ctx);
        if let Some(ob) = out.take_audio(0, &mut pool) {
            for frame in ob.as_raw().chunks_exact(channels) {
                for (c, &s) in frame.iter().enumerate() {
                    if blk >= 9 {
                        max_jump = max_jump.max((s - prev[c]).abs());
                    }
                    prev[c] = s;
                }
            }
            pool.return_audio_buffer(ob);
        }
    }
    max_jump
}

#[test]
fn test_ml84_chorus_ensemble_dimension_warmth_and_zero_rt_alloc() {
    let _lock = SUITE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let modes = [
        ChorusMode::Classic,
        ChorusMode::Ensemble,
        ChorusMode::Dimension,
    ];
    assert_eq!((modes[0] as u8, modes[1] as u8, modes[2] as u8), (0, 1, 2));

    // 1. Ensemble 3-phase dual-LFO stereo width, correlation, and mono fold across pitches/mixes.
    for &f0 in &[130.81_f32, 220.0, 329.63] {
        for &mix in &[0.75_f32, 1.0] {
            let (w, c, l) =
                render_chorus_saw(SR_48K, f0, ChorusMode::Ensemble, (0.85, 0.75, mix, 0.2));
            assert!(w >= CHORUS_ENS_MIN_WIDTH, "Ens {f0}/{mix}: w={w:.3}");
            assert!(c >= CHORUS_ENS_MIN_CORR, "Ens {f0}/{mix}: c={c:+.3}");
            assert!(l < CHORUS_ENS_MAX_MONO_LOSS_DB, "Ens {f0}/{mix}: l={l:.2}");
        }
    }

    // 2. Dimension cross-coupled dual-BBD spatial chorus across 130.81..440 Hz & mix 0.80/1.00.
    for &f0 in &[130.81_f32, 220.0, 329.63, 440.0] {
        for &mix in &[0.80_f32, 1.0] {
            let (w, c, l) =
                render_chorus_saw(SR_48K, f0, ChorusMode::Dimension, (1.0, 0.75, mix, 0.15));
            let min_w = if mix >= 0.99 {
                0.30
            } else {
                CHORUS_DIM_MIN_WIDTH
            };
            assert!(w >= min_w, "Dim {f0}/{mix}: w={w:.3} < {min_w}");
            assert!(c >= CHORUS_DIM_MIN_CORR, "Dim {f0}/{mix}: c={c:+.3}");
            assert!(l < CHORUS_DIM_MAX_MONO_LOSS_DB, "Dim {f0}/{mix}: l={l:.2}");
        }
    }

    // 3. BBD warmth 20 kHz -> 7.5 kHz SR-invariant rolloff (stereo + mono).
    let measure_10k = |sr: f32, ch_cnt: usize, warmth: f32| -> f64 {
        let mut pool = warm_pool(BLOCK_FRAMES, ch_cnt);
        let ctx = ProcessContext::new(sr, ch_cnt, 0);
        let mut node = ChorusNode::new();
        node.activate(f64::from(sr), BLOCK_FRAMES);
        let mut acc = Vec::new();
        for blk in 0..24 {
            let mut b = pool.get_audio_buffer_zeroed(BLOCK_FRAMES, ch_cnt);
            for (i, fr) in b.as_raw_mut().chunks_exact_mut(ch_cnt).enumerate() {
                let ph = core::f32::consts::TAU * 10_000.0 * ((blk * BLOCK_FRAMES + i) as f32) / sr;
                fr.fill(0.4 * ph.sin());
            }
            let inp = chorus_batch(b, [0.5, 0.0, 1.0, 1.0, warmth]);
            let mut out = node.process_buffer(inp, BLOCK_FRAMES, &mut pool, &ctx);
            if let Some(ob) = out.take_audio(0, &mut pool) {
                if blk >= 8 {
                    acc.extend(ob.as_raw().iter().step_by(ch_cnt).copied());
                }
                pool.return_audio_buffer(ob);
            }
        }
        rms_f64(&acc)
    };
    let warmth_db = |sr: f32, ch: usize| {
        DB_PER_AMP_DECADE * (measure_10k(sr, ch, 1.0) / measure_10k(sr, ch, 0.0)).log10()
    };
    let warmth_attens: Vec<f64> = STANDARD_SRS
        .iter()
        .map(|&sr| warmth_db(sr, STEREO_CH))
        .collect();
    assert!(
        warmth_attens.iter().all(|d| (-6.5..-3.0).contains(d)),
        "{warmth_attens:?}"
    );
    assert!(spread_of(&warmth_attens) < 0.8, "{warmth_attens:?}");
    assert!((-6.5..-3.0).contains(&warmth_db(SR_48K, MONO_CH)));

    // 4. All 6 directed live mode transitions click-free (< 0.04) across stereo & mono, mix 0.5 & 1.0.
    for &ch_cnt in &[MONO_CH, STEREO_CH] {
        for &mix in &[0.5_f32, 1.0] {
            for &from in &modes {
                for &to in &modes {
                    if from != to {
                        let j = measure_chorus_mode_switch_jump(ch_cnt, from, to, mix);
                        assert!(
                            j < CHORUS_MODE_SWITCH_MAX_JUMP,
                            "{from:?}->{to:?} ch={ch_cnt} m={mix}: {j}"
                        );
                    }
                }
            }
        }
    }

    // 5. Zero RT heap allocations + 0-ULP reset parity across all 3 modes (stereo + mono).
    for &ch_cnt in &[MONO_CH, STEREO_CH] {
        for mode in modes {
            let mut pool = warm_pool(BLOCK_FRAMES, ch_cnt);
            let ctx = ProcessContext::new(SR_48K, ch_cnt, 0);
            let mut ch = ChorusNode::new();
            ch.activate(f64::from(SR_48K), BLOCK_FRAMES);
            let mut spare = DataBatch::with_capacity_and_pool(8, &mut pool);
            let ctl = [0.9, 0.65, 0.8, f32::from(mode as u8), 0.4];
            let run_one = |node: &mut ChorusNode, p: &mut AudioBufferPool| -> Vec<f32> {
                let mut b = p.get_audio_buffer_zeroed(BLOCK_FRAMES, ch_cnt);
                b.as_raw_mut().fill(0.3);
                let mut out = node.process_buffer(chorus_batch(b, ctl), BLOCK_FRAMES, p, &ctx);
                let v = out[0]
                    .as_audio()
                    .map_or_else(Vec::new, |ab| ab.as_raw().to_vec());
                out.clear(p);
                v
            };
            let first = run_one(&mut ch, &mut pool);
            let allocs = count_rt_allocs(|| {
                for _ in 0..RT_AUDIT_BLOCKS {
                    let b = pool.get_audio_buffer_zeroed(BLOCK_FRAMES, ch_cnt);
                    let mut inp = core::mem::replace(&mut spare, DataBatch::new(Vec::new()));
                    inp.clear(&mut pool);
                    inp.push(DataValue::Audio(b));
                    for v in ctl {
                        inp.push(DataValue::Control(v));
                    }
                    let mut out = ch.process_buffer(inp, BLOCK_FRAMES, &mut pool, &ctx);
                    out.clear(&mut pool);
                    spare = out;
                }
            });
            assert_eq!(allocs, 0, "Chorus({mode:?}, ch={ch_cnt}) allocs={allocs}");
            ch.reset();
            assert_eq!(run_one(&mut ch, &mut pool), first, "reset {mode:?}");
        }
    }
}
