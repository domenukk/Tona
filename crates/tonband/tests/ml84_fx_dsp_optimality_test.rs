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

use std::{
    alloc::{GlobalAlloc, Layout, System},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
};

use tonband::{
    buffer_pool::{AudioBufferPool, set_allow_pool_expansion},
    graph::{DataBatch, DataValue, GraphMessage, GraphNode, ProcessContext},
    modules::{
        ChorusMode, ChorusNode, ModuleRegistry,
        master_bus::{
            MasterBusNode, MasterBusPreset, PRESET_TRANSPARENT_ID, TRANSPARENT_CEILING_DB,
        },
        names::{MODULE_CHORUS, MODULE_MASTER_BUS, MODULE_REVERB, MODULE_TAPE_EFFECT},
        reverb::{
            PARAM_DAMPING, PARAM_DECAY, PARAM_ER_LEVEL, PARAM_HIGH_DAMPING_HZ, PARAM_MIX,
            PARAM_MOD_DEPTH, PARAM_MODE, PARAM_PRE_DELAY, PARAM_RT60, PARAM_SIZE, PARAM_WIDTH,
            ReverbMode, ReverbNode, ReverbState,
        },
        tape_effect::{
            DEFAULT_FLUTTER_RATE_HZ, HEAD_BUMP_FREQ_HZ, HEAD_BUMP_MAX_DB, MAX_FLUTTER_RATE_HZ,
            MIN_FLUTTER_RATE_HZ, TapeEffectNode,
        },
    },
};

struct CountingAlloc;

static TRACK_ALLOCS: AtomicBool = AtomicBool::new(false);
static ALLOC_COUNT: AtomicUsize = AtomicUsize::new(0);
static SUITE_LOCK: Mutex<()> = Mutex::new(());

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

const SR_44K1: f32 = 44_100.0;
const SR_48K: f32 = 48_000.0;
const SR_96K: f32 = 96_000.0;
const STANDARD_SRS: [f32; 3] = [SR_44K1, SR_48K, SR_96K];
const BLOCK_FRAMES: usize = 256;
const MONO_CH: usize = 1;
const STEREO_CH: usize = 2;
const POOL_WARM_BUFFERS: usize = 64;
const RT_AUDIT_BLOCKS: usize = 32;
const MAX_INLINE_NODE_BYTES: usize = 1_024;
const DB_PER_AMP_DECADE: f64 = 20.0;
const DB_PER_POWER_DECADE: f64 = 10.0;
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
const SR_192K: f32 = 192_000.0;
const RT60_REL_TOL: f64 = 0.15;
const RT60_SR_SPREAD_REL_TOL: f64 = 0.06;
const EPS: f64 = 1.0e-12;

fn count_rt_allocs<F: FnOnce()>(f: F) -> usize {
    ALLOC_COUNT.store(0, Ordering::SeqCst);
    TRACK_ALLOCS.store(true, Ordering::SeqCst);
    f();
    TRACK_ALLOCS.store(false, Ordering::SeqCst);
    ALLOC_COUNT.load(Ordering::SeqCst)
}
fn warm_pool(frames: usize, channels: usize) -> AudioBufferPool {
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
fn rms_f64(s: &[f32]) -> f64 {
    if s.is_empty() {
        0.0
    } else {
        (s.iter().map(|&v| f64::from(v).powi(2)).sum::<f64>() / (s.len() as f64)).sqrt()
    }
}
fn spread_of(v: &[f64]) -> f64 {
    v.iter().copied().fold(f64::NEG_INFINITY, f64::max)
        - v.iter().copied().fold(f64::INFINITY, f64::min)
}

fn chorus_batch(buf: tonband::graph::AudioBuffer, ctl: [f32; 5]) -> DataBatch {
    let mut v = Vec::with_capacity(6);
    v.push(DataValue::Audio(buf));
    v.extend(ctl.into_iter().map(DataValue::Control));
    DataBatch::new(v)
}

fn set_params(node: &mut dyn GraphNode, pairs: &[(&str, f32)]) {
    for &(name, val) in pairs {
        node.set_parameter(name, DataValue::Control(val));
    }
}

fn fill_stereo_sine(raw: &mut [f32], blk: usize, sr: f32, freq: f32, amp: f32, r_sign: f32) {
    for (i, p) in raw.as_chunks_mut::<2>().0.iter_mut().enumerate() {
        let t = ((blk * BLOCK_FRAMES + i) as f32) / sr;
        let s = amp * (core::f32::consts::TAU * freq * t).sin();
        *p = [s, s * r_sign];
    }
}

fn run_stereo_sine_blocks(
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

/// Estimates `-60 dB` decay time from an impulse response via Schroeder backward integration.
fn estimate_schroeder_rt60(ir: &[f32], sr: f32, fit_lo_db: f64, fit_hi_db: f64) -> f64 {
    let mut edc = vec![0.0_f64; ir.len()];
    let mut acc = 0.0_f64;
    for (i, &s) in ir.iter().enumerate().rev() {
        let v = f64::from(s);
        acc += v * v;
        edc[i] = acc;
    }
    let e0 = edc.first().copied().unwrap_or(0.0).max(EPS);
    let (mut n, mut sx, mut sy, mut sxx, mut sxy) = (0.0_f64, 0.0, 0.0, 0.0, 0.0);
    for (i, &e) in edc.iter().enumerate() {
        if e <= EPS {
            break;
        }
        let db = DB_PER_POWER_DECADE * (e / e0).log10();
        if db <= fit_hi_db && db >= fit_lo_db {
            let t = (i as f64) / f64::from(sr);
            n += 1.0;
            sx += t;
            sy += db;
            sxx += t * t;
            sxy += t * db;
        }
    }
    let denom = n * sxx - sx * sx;
    assert!(
        n > 20.0 && denom.abs() > EPS,
        "Insufficient EDC samples for RT60 fit (n={n})"
    );
    let slope_db_per_sec = (n * sxy - sx * sy) / denom;
    -60.0 / slope_db_per_sec
}

fn render_reverb_ir(node: &mut ReverbNode, sr: f32, duration_secs: f32) -> (Vec<f32>, Vec<f32>) {
    let mut pool = warm_pool(BLOCK_FRAMES, STEREO_CH);
    let ctx = ProcessContext::new(sr, STEREO_CH, 0);
    let blocks = (((sr * duration_secs) as usize) / BLOCK_FRAMES).max(2);
    let mut left = Vec::with_capacity(blocks * BLOCK_FRAMES);
    let mut right = Vec::with_capacity(blocks * BLOCK_FRAMES);
    for blk in 0..blocks {
        let mut in_buf = pool.get_audio_buffer_zeroed(BLOCK_FRAMES, STEREO_CH);
        if blk == 0 {
            in_buf.as_raw_mut()[0] = 1.0;
            in_buf.as_raw_mut()[1] = 1.0;
        }
        let mut batch = DataBatch::with_capacity_and_pool(1, &mut pool);
        batch.push(DataValue::Audio(in_buf));
        let mut out = node.process_buffer(batch, BLOCK_FRAMES, &mut pool, &ctx);
        if let Some(ob) = out.take_audio(0, &mut pool) {
            for pair in ob.as_raw().as_chunks::<2>().0 {
                left.push(pair[0]);
                right.push(pair[1]);
            }
            pool.return_audio_buffer(ob);
        }
    }
    (left, right)
}

#[test]
fn test_ml84_reverb_rt60_physical_accuracy_and_legacy_decay_preservation() {
    let _lock = SUITE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    assert!(core::mem::size_of::<ReverbNode>() <= MAX_INLINE_NODE_BYTES);
    for &target_rt60 in &[0.5_f32, 1.5, 4.0] {
        let mut measured_srs = Vec::new();
        let render_secs = (target_rt60 * 1.15).max(0.8);
        for &sr in &STANDARD_SRS {
            let mut rev = ReverbNode::default();
            rev.activate(f64::from(sr), BLOCK_FRAMES);
            let p = [
                (PARAM_MIX, 1.0),
                (PARAM_PRE_DELAY, 0.0),
                (PARAM_DAMPING, 0.15),
                (PARAM_HIGH_DAMPING_HZ, 16_000.0),
                (PARAM_MOD_DEPTH, 0.0),
                (PARAM_RT60, target_rt60),
            ];
            set_params(&mut rev, &p);
            let (ir_l, _) = render_reverb_ir(&mut rev, sr, render_secs);
            let measured = estimate_schroeder_rt60(&ir_l[(sr * 0.04) as usize..], sr, -35.0, -5.0);
            let rel_err = ((measured - f64::from(target_rt60)) / f64::from(target_rt60)).abs();
            assert!(
                rel_err <= RT60_REL_TOL,
                "{target_rt60}s @{sr}: {measured:.3}s"
            );
            measured_srs.push(measured);
        }
        assert!(spread_of(&measured_srs) / f64::from(target_rt60) <= RT60_SR_SPREAD_REL_TOL);
    }
    let render_legacy = |rt60_val: f32| {
        let mut r = ReverbNode::default();
        r.activate(f64::from(SR_48K), BLOCK_FRAMES);
        set_params(&mut r, &[(PARAM_DECAY, 0.77), (PARAM_RT60, rt60_val)]);
        render_reverb_ir(&mut r, SR_48K, 0.3).0
    };
    assert_eq!(render_legacy(0.0), render_legacy(0.009));
}

#[test]
fn test_ml84_reverb_size_early_reflections_plate_gated_and_zero_rt_alloc() {
    let _lock = SUITE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    assert_eq!(ReverbMode::Plate as u8, 3);
    assert_eq!(ReverbMode::Gated as u8, 4);

    let mut rev_er = ReverbNode::default();
    rev_er.activate(f64::from(SR_48K), BLOCK_FRAMES);
    set_params(
        &mut rev_er,
        &[
            (PARAM_MIX, 1.0),
            (PARAM_PRE_DELAY, 0.0),
            (PARAM_ER_LEVEL, 0.85),
        ],
    );
    let (er_l, er_r) = render_reverb_ir(&mut rev_er, SR_48K, 0.12);
    let (w7, w22) = ((0.007 * SR_48K) as usize, (0.022 * SR_48K) as usize);
    let lr_asym: f64 = er_l[w7..w22]
        .iter()
        .zip(&er_r[w7..w22])
        .map(|(&l, &r)| f64::from((l - r).abs()))
        .sum();
    assert!(rms_f64(&er_l[w7..w22]) > 0.02 && lr_asym > 0.5);

    let make_mode_ir = |mode: ReverbMode| -> Vec<f32> {
        let mut r = ReverbNode::default();
        r.activate(f64::from(SR_48K), BLOCK_FRAMES);
        let p = [
            (PARAM_MODE, f32::from(mode as u8)),
            (PARAM_MIX, 1.0),
            (PARAM_PRE_DELAY, 0.0),
            (PARAM_DAMPING, 0.55),
            (PARAM_RT60, 1.4),
        ];
        set_params(&mut r, &p);
        render_reverb_ir(&mut r, SR_48K, 0.5).0
    };
    let (ir_fdn, ir_plate) = (
        make_mode_ir(ReverbMode::Fdn),
        make_mode_ir(ReverbMode::Plate),
    );
    let w_28ms = (0.028 * SR_48K) as usize;
    let dens = |ir: &[f32]| ir[..w_28ms].iter().filter(|&&s| s.abs() > 2e-3).count();
    assert!(
        dens(&ir_plate) > dens(&ir_fdn)
            && rms_f64(&ir_plate[..w_28ms]) > rms_f64(&ir_fdn[..w_28ms]) * 1.15
    );
    let hf_ratio = |ir: &[f32]| -> f64 {
        let seg = &ir[(0.05 * SR_48K) as usize..(0.30 * SR_48K) as usize];
        let diff_sq: f64 = seg.windows(2).map(|w| f64::from(w[1] - w[0]).powi(2)).sum();
        diff_sq
            / seg
                .iter()
                .map(|&s| f64::from(s).powi(2))
                .sum::<f64>()
                .max(EPS)
    };
    assert!(hf_ratio(&ir_plate) > hf_ratio(&ir_fdn) * 1.15);

    let run_gated = |rt60: f32, decay: f32| -> Vec<f32> {
        let mut g = ReverbNode::default();
        g.activate(f64::from(SR_48K), BLOCK_FRAMES);
        let p = [
            (PARAM_MODE, 4.0),
            (PARAM_MIX, 1.0),
            (PARAM_PRE_DELAY, 0.0),
            (PARAM_RT60, rt60),
            (PARAM_DECAY, decay),
        ];
        set_params(&mut g, &p);
        let mut pool = warm_pool(BLOCK_FRAMES, STEREO_CH);
        let ctx = ProcessContext::new(SR_48K, STEREO_CH, 0);
        let mut out_l = Vec::new();
        for blk in 0..140 {
            let mut b = pool.get_audio_buffer_zeroed(BLOCK_FRAMES, STEREO_CH);
            if blk == 0 {
                for (i, p) in b.as_raw_mut().as_chunks_mut::<2>().0.iter_mut().enumerate() {
                    let s = 0.75 * ((i as f32) * 0.37).sin();
                    *p = [s, -s * 0.9];
                }
            }
            let mut batch = DataBatch::with_capacity_and_pool(1, &mut pool);
            batch.push(DataValue::Audio(b));
            let mut res = g.process_buffer(batch, BLOCK_FRAMES, &mut pool, &ctx);
            if let Some(ob) = res.take_audio(0, &mut pool) {
                out_l.extend(ob.as_raw().iter().step_by(2).copied());
                pool.return_audio_buffer(ob);
            }
        }
        out_l
    };
    let g_rt60 = run_gated(0.18, 0.5);
    let hold_rms = rms_f64(&g_rt60[(0.04 * SR_48K) as usize..(0.16 * SR_48K) as usize]);
    let dead_peak = g_rt60[(0.24 * SR_48K) as usize..]
        .iter()
        .fold(0.0_f32, |a, &s| a.max(s.abs()));
    let close_seam = g_rt60[(0.17 * SR_48K) as usize..(0.24 * SR_48K) as usize]
        .windows(2)
        .fold(0.0_f32, |a, w| a.max((w[1] - w[0]).abs()));
    assert!(hold_rms > 0.02 && dead_peak < 1e-6 && close_seam < 0.25);

    let g_dec = run_gated(0.0, 0.5);
    assert!(rms_f64(&g_dec[(0.22 * SR_48K) as usize..(0.28 * SR_48K) as usize]) > 0.01);
    assert!(
        g_dec[(0.37 * SR_48K) as usize..]
            .iter()
            .all(|&s| s.abs() < 1e-6)
    );

    for (mode, sz) in [
        (ReverbMode::Fdn, 2.0_f32),
        (ReverbMode::Plate, 1.8),
        (ReverbMode::Gated, 1.5),
    ] {
        let mut pool = warm_pool(BLOCK_FRAMES, STEREO_CH);
        let ctx = ProcessContext::new(SR_96K, STEREO_CH, 0);
        let mut rev = ReverbNode::default();
        rev.activate(f64::from(SR_96K), BLOCK_FRAMES);
        let st = ReverbState {
            mode: f32::from(mode as u8),
            mix: 0.7,
            rt60: 1.2,
            size: sz,
            er_level: 0.6,
            ..ReverbState::default()
        };
        rev.handle_message(GraphMessage::Custom(Arc::new(st)));
        rev.set_parameter(PARAM_WIDTH, DataValue::Control(0.0));
        let mut spare = DataBatch::with_capacity_and_pool(1, &mut pool);
        let mut max_lr = 0.0_f32;
        let allocs = count_rt_allocs(|| {
            for blk in 0..RT_AUDIT_BLOCKS {
                let mut b = pool.get_audio_buffer_zeroed(BLOCK_FRAMES, STEREO_CH);
                if blk % 8 == 0 {
                    b.as_raw_mut()[..2].fill(0.5);
                }
                let mut inp = core::mem::replace(&mut spare, DataBatch::new(Vec::new()));
                inp.clear(&mut pool);
                inp.push(DataValue::Audio(b));
                let mut out = rev.process_buffer(inp, BLOCK_FRAMES, &mut pool, &ctx);
                if let Some(ab) = out[0].as_audio() {
                    for p in ab.as_raw().as_chunks::<2>().0 {
                        max_lr = max_lr.max((p[0] - p[1]).abs());
                    }
                }
                out.clear(&mut pool);
                spare = out;
            }
        });
        assert_eq!(allocs, 0, "Reverb({mode:?})@96k allocs={allocs}");
        assert!(max_lr <= 1e-6, "Reverb({mode:?}) max|L-R|={max_lr}");
    }
}

#[test]
fn test_ml84_master_bus_transparent_preset_audio_fidelity_and_registry_ssot() {
    let _lock = SUITE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    assert_eq!(MasterBusPreset::Transparent as u8, 5);
    let mut bus = MasterBusNode::default();
    assert_eq!(bus.preset, 0.0);
    for id in 1..=4 {
        bus.set_parameter("preset", DataValue::Control(id as f32));
        assert_eq!(
            bus.get_parameter("preset"),
            Some(DataValue::Control(id as f32))
        );
    }
    bus.set_parameter("preset", DataValue::Control(PRESET_TRANSPARENT_ID));
    let zero_p = [
        "eq_low_gain",
        "eq_peak1_gain",
        "eq_peak2_gain",
        "eq_high_gain",
        "mono_off",
        "comp_makeup",
        "maximizer_drive",
    ];
    let one_p = ["exciter_off", "balance_off", "loudness_off", "mono_width"];
    for n in zero_p {
        assert_eq!(bus.get_parameter(n), Some(DataValue::Control(0.0)), "{n}");
    }
    for n in one_p {
        assert_eq!(bus.get_parameter(n), Some(DataValue::Control(1.0)), "{n}");
    }
    for &(name, want) in &[
        ("preset", 5.0),
        ("mono_crossover", 120.0),
        ("comp_thresh", -14.0),
        ("comp_ratio", 1.5),
        ("comp_attack", 25.0),
        ("comp_release", 160.0),
        ("comp_knee", 6.0),
        ("comp_sc_hpf", 110.0),
        ("limiter_ceiling", TRANSPARENT_CEILING_DB),
        ("maximizer_ceiling", TRANSPARENT_CEILING_DB),
    ] {
        assert_eq!(
            bus.get_parameter(name),
            Some(DataValue::Control(want)),
            "{name}"
        );
    }
    let amp = 0.08_f32;
    for &freq in &[250.0_f32, 1_000.0, 4_000.0, 12_000.0] {
        let mut node = MasterBusNode::default();
        node.activate(f64::from(SR_48K), BLOCK_FRAMES);
        node.set_parameter("preset", DataValue::Control(PRESET_TRANSPARENT_ID));
        let (out_l, _) = run_stereo_sine_blocks(&mut node, (SR_48K, freq, amp, 1.0), (32, 12));
        let gain_db = DB_PER_AMP_DECADE
            * (rms_f64(&out_l) / (f64::from(amp) / core::f64::consts::SQRT_2)).log10();
        assert!(
            gain_db.abs() < 0.35,
            "Transparent {freq}Hz: {gain_db:+.3}dB"
        );
    }

    // Hot 0 dBFS stereo tone respects the single clean -1.2 dB ceiling with 0 RT allocations.
    let mut lim_bus = MasterBusNode::default();
    lim_bus.activate(f64::from(SR_48K), BLOCK_FRAMES);
    lim_bus.set_parameter("preset", DataValue::Control(PRESET_TRANSPARENT_ID));
    let mut pool = warm_pool(BLOCK_FRAMES, STEREO_CH);
    let mut ctx = ProcessContext::new(SR_48K, STEREO_CH, 0);
    ctx.subsystem_mask = tonband::graph::RenderSubsystemMask::OFFLINE_AUDIO_VIDEO;
    let mut spare = DataBatch::with_capacity_and_pool(1, &mut pool);
    let mut steady_peak = 0.0_f32;
    for blk in 0..16 {
        let mut b = pool.get_audio_buffer_zeroed(BLOCK_FRAMES, STEREO_CH);
        fill_stereo_sine(b.as_raw_mut(), blk, SR_48K, 440.0, 1.0, 1.0);
        let inp = DataBatch::new(vec![DataValue::Audio(b)]);
        lim_bus
            .process_buffer(inp, BLOCK_FRAMES, &mut pool, &ctx)
            .clear(&mut pool);
    }
    let allocs = count_rt_allocs(|| {
        for blk in 16..(16 + RT_AUDIT_BLOCKS) {
            let mut b = pool.get_audio_buffer_zeroed(BLOCK_FRAMES, STEREO_CH);
            fill_stereo_sine(b.as_raw_mut(), blk, SR_48K, 440.0, 1.0, 1.0);
            let mut inp = core::mem::replace(&mut spare, DataBatch::new(Vec::new()));
            inp.clear(&mut pool);
            inp.push(DataValue::Audio(b));
            let mut res = lim_bus.process_buffer(inp, BLOCK_FRAMES, &mut pool, &ctx);
            if let Some(ab) = res[0].as_audio() {
                for &s in ab.as_raw() {
                    steady_peak = steady_peak.max(s.abs());
                }
            }
            res.clear(&mut pool);
            spare = res;
        }
    });
    assert_eq!(allocs, 0, "MasterBus(Transparent) allocs={allocs}");
    assert!(
        DB_PER_AMP_DECADE * f64::from(steady_peak).log10()
            <= f64::from(TRANSPARENT_CEILING_DB) + 0.25
    );

    let reg = ModuleRegistry::default();
    let reg_pairs = [
        (MODULE_TAPE_EFFECT, "head_bump"),
        (MODULE_CHORUS, "mode"),
        (MODULE_CHORUS, "warmth"),
        (MODULE_REVERB, "rt60"),
        (MODULE_REVERB, "size"),
        (MODULE_REVERB, "er_level"),
    ];
    for (m, p) in reg_pairs {
        assert!(reg.get_parameter_definition(m, p).is_some(), "{m}.{p}");
    }
    assert_eq!(
        reg.resolve_parameter_name(MODULE_TAPE_EFFECT, "bump"),
        "head_bump"
    );
    assert_eq!(reg.resolve_parameter_name(MODULE_REVERB, "size"), "size");
    assert_eq!(reg.resolve_canonical_name("dimension"), Some(MODULE_CHORUS));

    let find_enum = |module: &str, param: &str, tag: &str| -> Option<f32> {
        reg.get_parameter_definition(module, param)
            .and_then(|p| p.resolve_enum_tag(tag))
    };
    for &(m, p, tag, idx) in &[
        (MODULE_CHORUS, "mode", "#ensemble", 1.0_f32),
        (MODULE_CHORUS, "mode", "#dimension", 2.0),
        (MODULE_REVERB, "mode", "#plate", 3.0),
        (MODULE_REVERB, "mode", "#gated", 4.0),
        (MODULE_MASTER_BUS, "preset", "#transparent", 5.0),
        (MODULE_MASTER_BUS, "style", "#transparent", 5.0),
    ] {
        assert_eq!(find_enum(m, p, tag), Some(idx), "{m}.{p}({tag})");
    }
    for tag in ["#bbd", "#string", "#tri_phase"] {
        assert_eq!(find_enum(MODULE_CHORUS, "mode", tag), Some(1.0));
    }
    for tag in ["#spatial", "#cross", "#wide"] {
        assert_eq!(find_enum(MODULE_CHORUS, "mode", tag), Some(2.0));
    }
    let alias_names: Vec<&str> = <ChorusMode as tonband::graph::ParamEnum>::ALIASES
        .iter()
        .map(|&(a, _)| a)
        .collect();
    assert_eq!(alias_names.len(), 8);
    assert_eq!(&alias_names[2..5], ["bbd", "string", "tri_phase"]);
    assert_eq!(&alias_names[5..8], ["spatial", "cross", "wide"]);
    // 4. Preserve user override + SR-invariant MasterBus makeup smoother + 192 kHz Reverb ER/Plate tail.
    bus.set_parameter("eq_high_gain", DataValue::Control(1.5));
    bus.set_parameter("preset", DataValue::Control(PRESET_TRANSPARENT_ID));
    assert_eq!(
        bus.get_parameter("eq_high_gain"),
        Some(DataValue::Control(1.5))
    );
    bus.set_parameter("preset", DataValue::Control(1.0));
    assert_eq!(
        bus.get_parameter("balance_off"),
        Some(DataValue::Control(0.0))
    );
    for sr in [SR_44K1, SR_48K, SR_96K, SR_192K] {
        let mut mb = MasterBusNode::default();
        if (sr - SR_44K1).abs() > 1.0 {
            mb.activate_impl(f64::from(sr), BLOCK_FRAMES);
        }
        mb.comp_node.makeup_smoother.set_immediate(0.0);
        mb.comp_node.makeup_smoother.set_target(1.0);
        for _ in 0..(0.005 * sr).round() as usize {
            let _v = mb.comp_node.makeup_smoother.process();
        }
        assert!((mb.comp_node.makeup_smoother.current - (1.0 - (-1.0_f32).exp())).abs() < 0.01);
    }

    let mut rev192 = ReverbNode::default();
    rev192.activate(f64::from(SR_192K), BLOCK_FRAMES);
    set_params(
        &mut rev192,
        &[
            (PARAM_MIX, 1.0),
            (PARAM_DECAY, 0.0),
            (PARAM_SIZE, 2.0),
            (PARAM_ER_LEVEL, 1.0),
            (PARAM_PRE_DELAY, 200.0),
        ],
    );
    let (ir192, _) = render_reverb_ir(&mut rev192, SR_192K, 0.27);
    assert!(
        ir192[..38_400].iter().all(|&s| s == 0.0),
        "192k pre-delay wrapped"
    );
    assert!(
        ir192[50_400..50_900].iter().any(|&s| s.abs() > 0.05),
        "192k ER missing"
    );
    let mut p_tail = ReverbNode::default();
    p_tail.activate(f64::from(SR_48K), BLOCK_FRAMES);
    set_params(
        &mut p_tail,
        &[
            (PARAM_MODE, 3.0),
            (PARAM_MIX, 1.0),
            (PARAM_DECAY, 0.0),
            (PARAM_SIZE, 0.25),
            (PARAM_ER_LEVEL, 0.0),
            (PARAM_PRE_DELAY, 200.0),
        ],
    );
    let (pir_l, pir_r) = render_reverb_ir(&mut p_tail, SR_48K, 0.30);
    let tail_48 = p_tail.tail_samples_impl() as usize;
    assert!(
        pir_l[tail_48..]
            .iter()
            .chain(&pir_r[tail_48..])
            .all(|&s| s.abs() < 1e-3)
    );
}

#[test]
fn test_ml84_dimension_low_wobble_reverb_size_sweep_and_master_submono() {
    let _lock = SUITE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let measure_fm_sideband = |mode: ChorusMode| -> f64 {
        let mut pool = warm_pool(BLOCK_FRAMES, STEREO_CH);
        let ctx = ProcessContext::new(SR_48K, STEREO_CH, 0);
        let mut ch = ChorusNode::new();
        ch.activate(f64::from(SR_48K), BLOCK_FRAMES);
        let mut out_l = Vec::new();
        for blk in 0..200 {
            let mut b = pool.get_audio_buffer_zeroed(BLOCK_FRAMES, STEREO_CH);
            fill_stereo_sine(b.as_raw_mut(), blk, SR_48K, 1_000.0, 0.4, 1.0);
            let inp = chorus_batch(b, [2.0, 0.8, 1.0, f32::from(mode as u8), 0.0]);
            let mut res = ch.process_buffer(inp, BLOCK_FRAMES, &mut pool, &ctx);
            if let Some(ob) = res.take_audio(0, &mut pool) {
                if blk >= 20 {
                    out_l.extend(ob.as_raw().iter().step_by(2).copied());
                }
                pool.return_audio_buffer(ob);
            }
        }
        // Measure peak instantaneous pitch deviation (cents) via fractional rising zero-crossings.
        let mut crossings = Vec::new();
        for i in 1..out_l.len() {
            if out_l[i - 1] <= 0.0 && out_l[i] > 0.0 {
                let frac = f64::from(-out_l[i - 1]) / f64::from(out_l[i] - out_l[i - 1]).max(EPS);
                crossings.push((i - 1) as f64 + frac);
            }
        }
        crossings
            .windows(2)
            .map(|w| {
                let inst_hz = f64::from(SR_48K) / (w[1] - w[0]).max(EPS);
                (1_200.0 * (inst_hz / 1_000.0).log2()).abs()
            })
            .fold(0.0_f64, f64::max)
    };
    let dim_wobble = measure_fm_sideband(ChorusMode::Dimension);
    let cls_wobble = measure_fm_sideband(ChorusMode::Classic);
    assert!(
        dim_wobble < 15.0 && dim_wobble < cls_wobble * 0.4,
        "Dimension must have minimal pitch wobble (<15c) vs Classic: dim={dim_wobble:.2}c, classic={cls_wobble:.2}c"
    );

    // 2. Reverb size scales FDN + input diffusers monotonically and sweeps click-free mid-stream.
    let mut rev = ReverbNode::default();
    rev.activate(f64::from(SR_48K), BLOCK_FRAMES);
    let mut s_m = [(0usize, 0usize); 3];
    for (slot, &sz) in s_m.iter_mut().zip(&[0.4_f32, 1.0, 2.0]) {
        rev.set_parameter(PARAM_SIZE, DataValue::Control(sz));
        *slot = (rev.fdn.max_delay_len(), rev.fdn.diffuser_len_sum());
    }
    assert!(
        s_m[0].0 < s_m[1].0 && s_m[1].0 < s_m[2].0 && s_m[0].1 < s_m[1].1 && s_m[1].1 < s_m[2].1
    );

    let mut pool = warm_pool(BLOCK_FRAMES, STEREO_CH);
    let ctx = ProcessContext::new(SR_48K, STEREO_CH, 0);
    rev.reset();
    set_params(&mut rev, &[(PARAM_MIX, 0.6), (PARAM_SIZE, 0.35)]);
    let (mut prev, mut max_step) = (0.0_f32, 0.0_f32);
    for blk in 0..24 {
        if blk == 12 {
            rev.set_parameter(PARAM_SIZE, DataValue::Control(1.9));
        }
        let mut b = pool.get_audio_buffer_zeroed(BLOCK_FRAMES, STEREO_CH);
        fill_stereo_sine(b.as_raw_mut(), blk, SR_48K, 330.0, 0.3, 1.0);
        let mut res = rev.process_buffer(
            DataBatch::new(vec![DataValue::Audio(b)]),
            BLOCK_FRAMES,
            &mut pool,
            &ctx,
        );
        if let Some(ob) = res.take_audio(0, &mut pool) {
            for p in ob.as_raw().as_chunks::<2>().0 {
                if blk >= 11 {
                    max_step = max_step.max((p[0] - prev).abs());
                }
                prev = p[0];
            }
            pool.return_audio_buffer(ob);
        }
    }
    assert!(max_step < 0.25, "size jump: {max_step}");

    // 3. MasterBus Transparent collapses <120 Hz side energy to mono while preserving 1 kHz side.
    let measure_side_ratio = |freq: f32| -> f64 {
        let mut bus = MasterBusNode::default();
        bus.activate(f64::from(SR_48K), BLOCK_FRAMES);
        bus.set_parameter("preset", DataValue::Control(PRESET_TRANSPARENT_ID));
        let (ol, or) = run_stereo_sine_blocks(&mut bus, (SR_48K, freq, 0.08, -1.0), (32, 12));
        let side: Vec<f32> = ol.iter().zip(&or).map(|(&l, &r)| 0.5 * (l - r)).collect();
        rms_f64(&side) / (0.08 / core::f64::consts::SQRT_2)
    };
    let sub_side = measure_side_ratio(50.0);
    let mid_side = measure_side_ratio(1_500.0);
    assert!(
        sub_side < 0.12 && (mid_side - 1.0).abs() < 0.05,
        "{sub_side}/{mid_side}"
    );
}
