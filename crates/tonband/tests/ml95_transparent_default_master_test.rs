//! `ML.95`: Integration verification for the transparent, dynamics-preserving zero-config
//! [`MasterBusNode`] default (`MasterBusPreset::Default`, `preset = 0.0`) and `-14.0 LUFS`
//! [`TARGET_LUFS_DEFAULT`] streaming reference.

#![cfg(all(test, feature = "super-nodes", feature = "all_modules"))]

use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
    sync::Mutex,
};

use tonband::{
    buffer_pool::set_allow_pool_expansion,
    data_model::NodeState,
    dsp::loudness_meter::LoudnessMeter,
    graph::{
        AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext, RenderSubsystemMask,
    },
    modules::{
        loudness_normalizer::{LoudnessNormalizerNode, TARGET_LUFS_DEFAULT},
        master_bus::{
            MasterBusNode, MasterBusPreset, MasterBusState, PRESET_TRANSPARENT_ID,
            TRANSPARENT_CEILING_DB, TRANSPARENT_COMP_ATTACK_MS, TRANSPARENT_COMP_KNEE_DB,
            TRANSPARENT_COMP_MAKEUP_DB, TRANSPARENT_COMP_RATIO, TRANSPARENT_COMP_RELEASE_MS,
            TRANSPARENT_COMP_SC_HPF_HZ, TRANSPARENT_COMP_THRESH_DB, TRANSPARENT_EQ_GAIN_DB,
            TRANSPARENT_MAXIMIZER_DRIVE_DB, TRANSPARENT_MONO_AMOUNT, TRANSPARENT_MONO_CROSSOVER_HZ,
            TRANSPARENT_MONO_WIDTH,
        },
    },
};

struct RtCountingAlloc;

thread_local! {
    static TRACK_ALLOCS: Cell<bool> = const { Cell::new(false) };
    static ALLOC_COUNT: Cell<usize> = const { Cell::new(0) };
}

// SAFETY: Delegates directly to `std::alloc::System` while incrementing a thread-local counter.
unsafe impl GlobalAlloc for RtCountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        TRACK_ALLOCS.with(|flag| {
            if flag.get() {
                ALLOC_COUNT.with(|c| c.set(c.get().saturating_add(1)));
            }
        });
        // SAFETY: Forwarded straight to `System::alloc` with unmodified `layout`.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: Forwarded straight to `System::dealloc` with unmodified arguments.
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static GLOBAL_ALLOC: RtCountingAlloc = RtCountingAlloc;

static SUITE_LOCK: Mutex<()> = Mutex::new(());

const SR_48K: f32 = 48_000.0;
const STEREO_CH: usize = 2;
const BLOCK_FRAMES: usize = 256;
const DB_SCALE: f64 = 20.0;
const EXPECTED_DEFAULT_LUFS: f32 = -14.0;
const FLAT_RESPONSE_MAX_DEV_DB: f64 = 0.15;
const MIN_DYNAMIC_RANGE_DELTA_DB: f64 = 11.0;
const MIN_SUB_MONO_CORRELATION: f64 = 0.98;
const MAX_DELIVERED_TRUE_PEAK_DBTP: f64 = -1.0;
const STAGE_ENABLED: f32 = 0.0;
const STAGE_BYPASSED: f32 = 1.0;
const EPS_RMS: f64 = 1.0e-12;

fn count_rt_allocs<R>(f: impl FnOnce() -> R) -> (usize, R) {
    ALLOC_COUNT.with(|c| c.set(0));
    TRACK_ALLOCS.with(|flag| flag.set(true));
    let out = f();
    TRACK_ALLOCS.with(|flag| flag.set(false));
    (ALLOC_COUNT.with(Cell::get), out)
}

fn warm_pool(frames: usize, channels: usize) -> AudioBufferPool {
    set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let mut held = Vec::with_capacity(24);
    for _ in 0..24 {
        held.push(pool.get_audio_buffer_zeroed(frames, channels));
    }
    for buf in held {
        pool.return_audio_buffer(buf);
    }
    let mut batches = Vec::with_capacity(16);
    for _ in 0..16 {
        batches.push(DataBatch::with_capacity_and_pool(4, &mut pool));
    }
    for mut batch in batches {
        batch.clear(&mut pool);
    }
    pool
}

fn dbfs_to_amp(dbfs: f64) -> f64 {
    10.0_f64.powf(dbfs / DB_SCALE)
}

fn rms_db(samples: &[f32]) -> f64 {
    let mean_sq = samples
        .iter()
        .map(|&s| {
            let x = f64::from(s);
            x * x
        })
        .sum::<f64>()
        / (samples.len().max(1) as f64);
    DB_SCALE * mean_sq.sqrt().max(EPS_RMS).log10()
}

/// Computes exact single-frequency DFT magnitude (linear peak amplitude) using an integer-cycle
/// analysis window so there is zero spectral leakage between multitone components.
fn goertzel_bin_mag(samples: &[f32], freq_hz: f64, sr_hz: f64) -> f64 {
    let n = samples.len();
    let omega = core::f64::consts::TAU * freq_hz / sr_hz;
    let mut re = 0.0_f64;
    let mut im = 0.0_f64;
    for (i, &s) in samples.iter().enumerate() {
        let ph = omega * (i as f64);
        let x = f64::from(s);
        re += x * ph.cos();
        im -= x * ph.sin();
    }
    2.0 * re.hypot(im) / (n.max(1) as f64)
}

/// Estimates 4x oversampled inter-sample true peak in dBTP using a 32-tap windowed-sinc polyphase
/// reconstructor (matching ITU-R BS.1770-4 true-peak oversampling fidelity).
fn measure_true_peak_4x_dbtp(samples: &[f32]) -> f64 {
    const TAPS: usize = 32;
    const HALF_TAPS: isize = (TAPS / 2) as isize;
    const PHASES: usize = 4;
    let mut max_lin = 0.0_f64;
    for (idx, &s) in samples.iter().enumerate() {
        max_lin = max_lin.max(f64::from(s).abs());
        if idx < TAPS || idx + TAPS >= samples.len() {
            continue;
        }
        for phase in 1..PHASES {
            let frac = (phase as f64) / (PHASES as f64);
            let mut acc = 0.0_f64;
            for k in -(HALF_TAPS - 1)..=HALF_TAPS {
                let x = (k as f64) - frac;
                let sinc = if x.abs() < 1.0e-9 {
                    1.0
                } else {
                    let pix = core::f64::consts::PI * x;
                    pix.sin() / pix
                };
                let win_pos = (x + (HALF_TAPS as f64)) / (TAPS as f64);
                let hann = 0.5 * (1.0 - (core::f64::consts::TAU * win_pos).cos());
                let sample_idx = ((idx as isize) + k) as usize;
                acc += f64::from(samples[sample_idx]) * sinc * hann;
            }
            max_lin = max_lin.max(acc.abs());
        }
    }
    DB_SCALE * max_lin.max(EPS_RMS).log10()
}

fn process_stereo_signal(
    bus: &mut MasterBusNode,
    sr: f32,
    total_frames: usize,
    mut generator: impl FnMut(usize) -> (f32, f32),
) -> (Vec<f32>, Vec<f32>) {
    let mut pool = warm_pool(BLOCK_FRAMES, STEREO_CH);
    let mut ctx = ProcessContext::new(sr, STEREO_CH, 0);
    ctx.subsystem_mask = RenderSubsystemMask::OFFLINE_AUDIO_VIDEO;
    let mut out_l = Vec::with_capacity(total_frames);
    let mut out_r = Vec::with_capacity(total_frames);
    let mut frame_idx = 0_usize;
    while frame_idx < total_frames {
        let n = BLOCK_FRAMES.min(total_frames - frame_idx);
        let mut buf = pool.get_audio_buffer_zeroed(n, STEREO_CH);
        {
            let raw = buf.as_raw_mut();
            for i in 0..n {
                let (l, r) = generator(frame_idx + i);
                raw[i * STEREO_CH] = l;
                raw[i * STEREO_CH + 1] = r;
            }
        }
        let inp = DataBatch::new(vec![DataValue::Audio(buf)]);
        let mut out = bus.process_buffer(inp, n, &mut pool, &ctx);
        let audio = out[0].as_audio().expect("MasterBus must emit audio output");
        let raw = audio.as_raw();
        for i in 0..n {
            let l = raw[i * STEREO_CH];
            let r = raw[i * STEREO_CH + 1];
            assert!(
                l.is_finite() && r.is_finite(),
                "non-finite sample at {}",
                frame_idx + i
            );
            out_l.push(l);
            out_r.push(r);
        }
        out.clear(&mut pool);
        frame_idx += n;
    }
    (out_l, out_r)
}

#[test]
fn test_ml95_default_master_bus_parameters_and_streaming_loudness_ssot() {
    let _guard = SUITE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    assert_eq!(TARGET_LUFS_DEFAULT, EXPECTED_DEFAULT_LUFS);
    let standalone_norm = LoudnessNormalizerNode::new(SR_48K);
    assert_eq!(standalone_norm.target_lufs, EXPECTED_DEFAULT_LUFS);

    let bus = MasterBusNode::new();
    let default_bus = MasterBusNode::default();
    assert_eq!(bus.preset, MasterBusPreset::Default as u8 as f32);
    assert_eq!(default_bus.preset, 0.0);

    let expected_params: &[(&str, f32)] = &[
        ("preset", 0.0),
        ("eq_low_gain", TRANSPARENT_EQ_GAIN_DB),
        ("eq_peak1_gain", TRANSPARENT_EQ_GAIN_DB),
        ("eq_peak2_gain", TRANSPARENT_EQ_GAIN_DB),
        ("eq_high_gain", TRANSPARENT_EQ_GAIN_DB),
        ("mono_crossover", TRANSPARENT_MONO_CROSSOVER_HZ),
        ("mono_amount", TRANSPARENT_MONO_AMOUNT),
        ("mono_width", TRANSPARENT_MONO_WIDTH),
        ("mono_off", STAGE_ENABLED),
        ("comp_thresh", TRANSPARENT_COMP_THRESH_DB),
        ("comp_ratio", TRANSPARENT_COMP_RATIO),
        ("comp_attack", TRANSPARENT_COMP_ATTACK_MS),
        ("comp_release", TRANSPARENT_COMP_RELEASE_MS),
        ("comp_makeup", TRANSPARENT_COMP_MAKEUP_DB),
        ("comp_knee", TRANSPARENT_COMP_KNEE_DB),
        ("comp_sc_hpf", TRANSPARENT_COMP_SC_HPF_HZ),
        ("limiter_ceiling", TRANSPARENT_CEILING_DB),
        ("maximizer_ceiling", TRANSPARENT_CEILING_DB),
        ("maximizer_drive", TRANSPARENT_MAXIMIZER_DRIVE_DB),
        ("exciter_off", STAGE_BYPASSED),
        ("balance_off", STAGE_BYPASSED),
        ("loudness_off", STAGE_BYPASSED),
        ("loudness_target", EXPECTED_DEFAULT_LUFS),
    ];

    let param_defs = bus.parameters();
    for &(name, expected) in expected_params {
        assert_eq!(
            bus.get_parameter(name),
            Some(DataValue::Control(expected)),
            "MasterBusNode::new() `{name}` mismatch"
        );
        let def = param_defs
            .iter()
            .find(|p| p.name == name)
            .unwrap_or_else(|| panic!("missing ParameterDefinition `{name}`"));
        assert_eq!(
            def.default, expected,
            "ParameterDefinition default for `{name}` must match MasterBusNode::new()"
        );
    }
}

#[test]
fn test_ml95_default_master_bus_flat_frequency_response_60hz_to_16khz() {
    // Pink-weighted multitone whose bins fall on exact integer cycles of a 48,000-sample (1.0 s)
    // analysis window, normalized to a nominal -18.0 dBFS RMS stereo programme level.
    const PROBE_FREQS_HZ: [f64; 10] = [
        60.0, 120.0, 250.0, 320.0, 640.0, 1_000.0, 2_500.0, 4_000.0, 6_800.0, 16_000.0,
    ];
    const CREST_PHASES_RAD: [f64; 10] =
        [0.13, 1.47, 2.81, 0.62, 3.94, 5.11, 1.98, 4.37, 0.89, 2.41];
    const TARGET_MULTITONE_RMS_DBFS: f64 = -18.0;
    const SETTLE_FRAMES: usize = 24_000;
    const MEASURE_FRAMES: usize = 48_000;
    let _guard = SUITE_LOCK.lock().unwrap_or_else(|e| e.into_inner());

    let raw_weights: Vec<f64> = PROBE_FREQS_HZ
        .iter()
        .map(|&f| (PROBE_FREQS_HZ[0] / f).sqrt())
        .collect();
    let unit_rms = (raw_weights.iter().map(|w| 0.5 * w * w).sum::<f64>()).sqrt();
    let scale = dbfs_to_amp(TARGET_MULTITONE_RMS_DBFS) / unit_rms;
    let amps: Vec<f64> = raw_weights.iter().map(|w| w * scale).collect();

    let mut bus = MasterBusNode::new();
    bus.activate(f64::from(SR_48K), BLOCK_FRAMES);
    let lat = bus.latency_samples() as usize;
    let total = SETTLE_FRAMES + MEASURE_FRAMES + lat + BLOCK_FRAMES;

    let mut in_l = Vec::with_capacity(total);
    let (out_l, out_r) = process_stereo_signal(&mut bus, SR_48K, total, |idx| {
        let t = (idx as f64) / f64::from(SR_48K);
        let mut s = 0.0_f64;
        for ((&freq, &amp), &phi) in PROBE_FREQS_HZ
            .iter()
            .zip(amps.iter())
            .zip(CREST_PHASES_RAD.iter())
        {
            s += amp * (core::f64::consts::TAU * freq * t + phi).sin();
        }
        let sample = s as f32;
        in_l.push(sample);
        (sample, sample)
    });

    let in_win = &in_l[SETTLE_FRAMES..SETTLE_FRAMES + MEASURE_FRAMES];
    let out_win_l = &out_l[SETTLE_FRAMES + lat..SETTLE_FRAMES + lat + MEASURE_FRAMES];
    let out_win_r = &out_r[SETTLE_FRAMES + lat..SETTLE_FRAMES + lat + MEASURE_FRAMES];
    assert!((rms_db(in_win) - TARGET_MULTITONE_RMS_DBFS).abs() < 0.05);

    for &freq in &PROBE_FREQS_HZ {
        let ref_mag = goertzel_bin_mag(in_win, freq, f64::from(SR_48K));
        let mag_l = goertzel_bin_mag(out_win_l, freq, f64::from(SR_48K));
        let mag_r = goertzel_bin_mag(out_win_r, freq, f64::from(SR_48K));
        let gain_l_db = DB_SCALE * (mag_l / ref_mag).log10();
        let gain_r_db = DB_SCALE * (mag_r / ref_mag).log10();
        assert!(
            gain_l_db.abs() <= FLAT_RESPONSE_MAX_DEV_DB,
            "default MasterBus L gain at {freq:.0} Hz deviated by {gain_l_db:+.4} dB (max +/-{FLAT_RESPONSE_MAX_DEV_DB} dB)"
        );
        assert!(
            gain_r_db.abs() <= FLAT_RESPONSE_MAX_DEV_DB,
            "default MasterBus R gain at {freq:.0} Hz deviated by {gain_r_db:+.4} dB (max +/-{FLAT_RESPONSE_MAX_DEV_DB} dB)"
        );
    }
}

#[test]
fn test_ml95_default_master_bus_preserves_section_dynamics_zero_breakdown_pumping() {
    // 24 s arrangement: 8 s quiet intro (-28 dBFS RMS) -> 8 s loud chorus (-14 dBFS RMS)
    // -> 8 s quiet breakdown/fadeout (-28 dBFS RMS). Contrast = 14 dB; must stay >= 11 dB!
    const SEC_FRAMES: usize = 8 * 48_000;
    const QUIET_RMS_DBFS: f64 = -28.0;
    const LOUD_RMS_DBFS: f64 = -14.0;
    const MEASURE_OFFSET: usize = 2 * 48_000;
    const MEASURE_LEN: usize = 5 * 48_000;
    let _guard = SUITE_LOCK.lock().unwrap_or_else(|e| e.into_inner());

    let quiet_peak = dbfs_to_amp(QUIET_RMS_DBFS) * core::f64::consts::SQRT_2;
    let loud_peak = dbfs_to_amp(LOUD_RMS_DBFS) * core::f64::consts::SQRT_2;

    let mut bus = MasterBusNode::new();
    bus.activate(f64::from(SR_48K), BLOCK_FRAMES);
    let total = 3 * SEC_FRAMES;
    let (out_l, _out_r) = process_stereo_signal(&mut bus, SR_48K, total, |idx| {
        let amp = if (SEC_FRAMES..2 * SEC_FRAMES).contains(&idx) {
            loud_peak
        } else {
            quiet_peak
        };
        let t = (idx as f64) / f64::from(SR_48K);
        let chord = 0.65 * (core::f64::consts::TAU * 220.0 * t).sin()
            + 0.55 * (core::f64::consts::TAU * 440.0 * t + 0.7).sin()
            + 0.52 * (core::f64::consts::TAU * 880.0 * t + 1.9).sin();
        let s = (amp * chord) as f32;
        (s, s)
    });

    let intro_db = rms_db(&out_l[MEASURE_OFFSET..MEASURE_OFFSET + MEASURE_LEN]);
    let chorus_db =
        rms_db(&out_l[SEC_FRAMES + MEASURE_OFFSET..SEC_FRAMES + MEASURE_OFFSET + MEASURE_LEN]);
    let breakdown_db = rms_db(
        &out_l[2 * SEC_FRAMES + MEASURE_OFFSET..2 * SEC_FRAMES + MEASURE_OFFSET + MEASURE_LEN],
    );

    let intro_delta = chorus_db - intro_db;
    let breakdown_delta = chorus_db - breakdown_db;
    let breakdown_drift = (breakdown_db - intro_db).abs();
    assert!(
        intro_delta >= MIN_DYNAMIC_RANGE_DELTA_DB,
        "quiet intro vs loud chorus contrast {intro_delta:.2} dB < {MIN_DYNAMIC_RANGE_DELTA_DB:.1} dB (intro={intro_db:.2}, chorus={chorus_db:.2})"
    );
    assert!(
        breakdown_delta >= MIN_DYNAMIC_RANGE_DELTA_DB,
        "quiet breakdown vs loud chorus contrast {breakdown_delta:.2} dB < {MIN_DYNAMIC_RANGE_DELTA_DB:.1} dB (breakdown={breakdown_db:.2}, chorus={chorus_db:.2})"
    );
    assert!(
        breakdown_drift < 0.15,
        "post-chorus quiet breakdown pumped by {breakdown_drift:.3} dB vs intro (intro={intro_db:.2}, breakdown={breakdown_db:.2})"
    );
}

#[test]
fn test_ml95_default_master_bus_sub_120hz_mono_correlation_and_stereo_preservation() {
    const SETTLE: usize = 12_000;
    const WINDOW: usize = 24_000;
    let _guard = SUITE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let total = SETTLE + WINDOW;

    // 1. Decorrelated (90-degree quadrature) 55 Hz sub-bass must collapse to mono (r >= 0.98).
    let mut sub_bus = MasterBusNode::new();
    sub_bus.activate(f64::from(SR_48K), BLOCK_FRAMES);
    let (sub_l, sub_r) = process_stereo_signal(&mut sub_bus, SR_48K, total, |idx| {
        let ph = core::f64::consts::TAU * 55.0 * (idx as f64) / f64::from(SR_48K);
        ((0.18 * ph.sin()) as f32, (0.18 * ph.cos()) as f32)
    });
    let mut dot = 0.0_f64;
    let mut e_l = 0.0_f64;
    let mut e_r = 0.0_f64;
    for (&l, &r) in sub_l[SETTLE..].iter().zip(sub_r[SETTLE..].iter()) {
        let fl = f64::from(l);
        let fr = f64::from(r);
        dot += fl * fr;
        e_l += fl * fl;
        e_r += fr * fr;
    }
    let sub_corr = dot / (e_l * e_r).sqrt().max(EPS_RMS);
    assert!(
        sub_corr >= MIN_SUB_MONO_CORRELATION,
        "sub-120 Hz quadrature stereo correlation {sub_corr:.5} < {MIN_SUB_MONO_CORRELATION}"
    );

    // 2. Above crossover (2 kHz quadrature stereo), natural stereo separation (r ~ 0.0) stays intact.
    let mut hi_bus = MasterBusNode::new();
    hi_bus.activate(f64::from(SR_48K), BLOCK_FRAMES);
    let (hi_l, hi_r) = process_stereo_signal(&mut hi_bus, SR_48K, total, |idx| {
        let ph = core::f64::consts::TAU * 2_000.0 * (idx as f64) / f64::from(SR_48K);
        ((0.12 * ph.sin()) as f32, (0.12 * ph.cos()) as f32)
    });
    let mut hi_dot = 0.0_f64;
    let mut hi_el = 0.0_f64;
    let mut hi_er = 0.0_f64;
    for (&l, &r) in hi_l[SETTLE..].iter().zip(hi_r[SETTLE..].iter()) {
        let fl = f64::from(l);
        let fr = f64::from(r);
        hi_dot += fl * fr;
        hi_el += fl * fl;
        hi_er += fr * fr;
    }
    let hi_corr = (hi_dot / (hi_el * hi_er).sqrt().max(EPS_RMS)).abs();
    assert!(
        hi_corr < 0.05,
        "2 kHz stereo quadrature image was unexpectedly collapsed (|r| = {hi_corr:.4})"
    );
}

#[test]
fn test_ml95_default_master_bus_true_peak_ceiling_and_zero_rt_allocs() {
    const AUDIT_BLOCKS: usize = 96;
    let _guard = SUITE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut bus = MasterBusNode::new();
    bus.activate(f64::from(SR_48K), BLOCK_FRAMES);
    let mut pool = warm_pool(BLOCK_FRAMES, STEREO_CH);
    let mut ctx = ProcessContext::new(SR_48K, STEREO_CH, 0);
    ctx.subsystem_mask = RenderSubsystemMask::OFFLINE_AUDIO_VIDEO;
    let mut spare = DataBatch::with_capacity_and_pool(1, &mut pool);

    // Hot 0 dBFS + inter-sample-over high-frequency two-tone stress signal.
    let fill_hot = |raw: &mut [f32], blk: usize| {
        for i in 0..BLOCK_FRAMES {
            let idx = blk * BLOCK_FRAMES + i;
            let t = (idx as f64) / f64::from(SR_48K);
            let s = 0.72 * (core::f64::consts::TAU * 997.0 * t).sin()
                + 0.58 * (core::f64::consts::TAU * 11_025.0 * t + 0.39).cos();
            let v = s as f32;
            raw[i * STEREO_CH] = v;
            raw[i * STEREO_CH + 1] = -0.85 * v;
        }
    };

    for blk in 0..24 {
        let mut b = pool.get_audio_buffer_zeroed(BLOCK_FRAMES, STEREO_CH);
        fill_hot(b.as_raw_mut(), blk);
        let inp = DataBatch::new(vec![DataValue::Audio(b)]);
        bus.process_buffer(inp, BLOCK_FRAMES, &mut pool, &ctx)
            .clear(&mut pool);
    }

    let mut captured_l = vec![0.0_f32; AUDIT_BLOCKS * BLOCK_FRAMES];
    let mut captured_r = vec![0.0_f32; AUDIT_BLOCKS * BLOCK_FRAMES];
    let (allocs, ()) = count_rt_allocs(|| {
        for step in 0..AUDIT_BLOCKS {
            let mut b = pool.get_audio_buffer_zeroed(BLOCK_FRAMES, STEREO_CH);
            fill_hot(b.as_raw_mut(), 24 + step);
            let mut inp = core::mem::replace(&mut spare, DataBatch::new(Vec::new()));
            inp.clear(&mut pool);
            inp.push(DataValue::Audio(b));
            let mut res = bus.process_buffer(inp, BLOCK_FRAMES, &mut pool, &ctx);
            if let Some(audio) = res[0].as_audio() {
                let raw = audio.as_raw();
                let base = step * BLOCK_FRAMES;
                for i in 0..BLOCK_FRAMES {
                    captured_l[base + i] = raw[i * STEREO_CH];
                    captured_r[base + i] = raw[i * STEREO_CH + 1];
                }
            }
            res.clear(&mut pool);
            spare = res;
        }
    });
    assert_eq!(
        allocs, 0,
        "default MasterBus steady-state RT process_buffer allocated {allocs} times"
    );

    let tp_l = measure_true_peak_4x_dbtp(&captured_l);
    let tp_r = measure_true_peak_4x_dbtp(&captured_r);
    let tp_max = tp_l.max(tp_r);
    assert!(
        tp_max <= MAX_DELIVERED_TRUE_PEAK_DBTP,
        "delivered 4x true peak {tp_max:.3} dBTP (L={tp_l:.3}, R={tp_r:.3}) exceeded {MAX_DELIVERED_TRUE_PEAK_DBTP:.1} dBTP"
    );
}

#[test]
fn test_ml95_explicit_named_presets_and_user_overrides_work_cleanly() {
    let _guard = SUITE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let measure_hf_tilt = |preset_name: &str| -> (f64, f32, f32, f32) {
        let mut bus = MasterBusNode::new();
        bus.activate(f64::from(SR_48K), BLOCK_FRAMES);
        bus.apply_named_preset(preset_name);
        bus.set_parameter("balance_off", DataValue::Control(STAGE_BYPASSED));
        bus.set_parameter("loudness_off", DataValue::Control(STAGE_BYPASSED));
        let lufs_target = bus.loudness_node.target_lufs;
        let width = bus.mono_maker.stereo_width;
        let exc_off = bus.exciter_node.bypass;
        let (out_l, _) = process_stereo_signal(&mut bus, SR_48K, 24_000, |idx| {
            let t = (idx as f64) / f64::from(SR_48K);
            let s = 0.05 * (core::f64::consts::TAU * 320.0 * t).sin()
                + 0.05 * (core::f64::consts::TAU * 10_000.0 * t).sin();
            (s as f32, s as f32)
        });
        let win = &out_l[12_000..24_000];
        let g_lo = goertzel_bin_mag(win, 320.0, f64::from(SR_48K));
        let g_hi = goertzel_bin_mag(win, 10_000.0, f64::from(SR_48K));
        (
            DB_SCALE * (g_hi / g_lo).log10(),
            lufs_target,
            width,
            exc_off,
        )
    };

    let (def_tilt, def_lufs, def_w, def_exc) = measure_hf_tilt("default");
    let (club_tilt, club_lufs, club_w, club_exc) = measure_hf_tilt("club");
    let (warm_tilt, warm_lufs, warm_w, warm_exc) = measure_hf_tilt("warm");
    let (dyn_tilt, dyn_lufs, dyn_w, dyn_exc) = measure_hf_tilt("dynamic");
    let (cin_tilt, cin_lufs, cin_w, cin_exc) = measure_hf_tilt("cinematic");
    let (tr_tilt, tr_lufs, tr_w, tr_exc) = measure_hf_tilt("transparent");

    assert!(def_tilt.abs() < 0.15 && tr_tilt.abs() < 0.15);
    assert_eq!((def_lufs, tr_lufs), (-14.0, -14.0));
    assert_eq!((def_w, tr_w), (1.0, 1.0));
    assert_eq!((def_exc, tr_exc), (1.0, 1.0));
    assert!(
        club_tilt > warm_tilt && warm_tilt > 1.5 && cin_tilt > dyn_tilt && dyn_tilt > 1.0,
        "named presets must retain distinct tonal contours: club={club_tilt:+.2}, warm={warm_tilt:+.2}, dyn={dyn_tilt:+.2}, cin={cin_tilt:+.2}"
    );
    assert!(
        club_lufs > warm_lufs && warm_lufs > cin_lufs && cin_lufs > dyn_lufs,
        "named presets must retain monotonic loudness targets: club={club_lufs}, warm={warm_lufs}, cin={cin_lufs}, dyn={dyn_lufs}"
    );
    assert!(cin_w > club_w && club_w > dyn_w && dyn_w > warm_w);
    assert_eq!((club_exc, warm_exc, cin_exc, dyn_exc), (0.0, 0.0, 0.0, 1.0));

    // Explicit parameter overrides survive redundant preset=0 hydration and function acoustically.
    let mut custom = MasterBusNode::new();
    custom.activate(f64::from(SR_48K), BLOCK_FRAMES);
    custom.set_parameter("eq_high_gain", DataValue::Control(2.0));
    custom.set_parameter("exciter_off", DataValue::Control(STAGE_ENABLED));
    custom.set_parameter("loudness_off", DataValue::Control(STAGE_ENABLED));
    custom.set_parameter("preset", DataValue::Control(0.0));
    assert_eq!(
        custom.get_parameter("eq_high_gain"),
        Some(DataValue::Control(2.0))
    );
    assert_eq!(
        custom.get_parameter("exciter_off"),
        Some(DataValue::Control(STAGE_ENABLED))
    );
    assert_eq!(
        custom.get_parameter("loudness_off"),
        Some(DataValue::Control(STAGE_ENABLED))
    );
    assert_eq!(
        custom.get_parameter("loudness_target"),
        Some(DataValue::Control(EXPECTED_DEFAULT_LUFS))
    );

    // Explicit `loudness_off: 0` lifts a quiet -26 dBFS stereo tone cleanly to `-14.0 LUFS`
    // (NOT the old harsh `-10.5 LUFS`), and `loudness_target: -12.0` overrides it cleanly.
    let mut norm_bus = MasterBusNode::new();
    norm_bus.activate(f64::from(SR_48K), BLOCK_FRAMES);
    norm_bus.set_parameter("loudness_off", DataValue::Control(STAGE_ENABLED));
    let (norm_l, norm_r) = process_stereo_signal(&mut norm_bus, SR_48K, 30 * 48_000, |idx| {
        let s = (0.05 * (core::f64::consts::TAU * 1_000.0 * (idx as f64) / 48_000.0).sin()) as f32;
        (s, s)
    });
    let mut meter = LoudnessMeter::new(SR_48K, STEREO_CH);
    for (&l, &r) in norm_l[25 * 48_000..]
        .iter()
        .zip(norm_r[25 * 48_000..].iter())
    {
        let _gated = meter.push_frame(&[l, r]);
    }
    let settled_lufs = meter.integrated_lufs().expect("audible settled output");
    assert!(
        (settled_lufs - f64::from(EXPECTED_DEFAULT_LUFS)).abs() <= 1.2,
        "loudness_off: 0 should settle near {EXPECTED_DEFAULT_LUFS} LUFS, got {settled_lufs:.2} LUFS"
    );

    norm_bus.set_parameter("loudness_target", DataValue::Control(-12.0));
    assert_eq!(
        norm_bus.get_parameter("loudness_target"),
        Some(DataValue::Control(-12.0))
    );
    norm_bus.set_parameter("preset", DataValue::Control(PRESET_TRANSPARENT_ID));
    assert_eq!(
        norm_bus.get_parameter("loudness_off"),
        Some(DataValue::Control(STAGE_BYPASSED))
    );
}

fn hydrate_and_verify_default_master_state(
    fresh: &MasterBusNode,
    hydrated: &mut MasterBusNode,
    hydrated_from_club: &mut MasterBusNode,
) {
    let default_state = MasterBusState::default();
    let json = serde_json::to_string(&default_state).expect("serialize MasterBusState");
    let roundtrip: MasterBusState = serde_json::from_str(&json).expect("deserialize state");
    let empty_obj: MasterBusState = serde_json::from_str("{}").expect("deserialize empty state");

    for def in fresh.parameters() {
        let val = default_state
            .get_parameter(&def.name)
            .unwrap_or_else(|| panic!("MasterBusState::default() missing `{}`", def.name));
        assert_eq!(
            val,
            DataValue::Control(def.default),
            "MasterBusState::default() `{}` must equal transparent ParameterDefinition default",
            def.name
        );
        assert_eq!(
            roundtrip.get_parameter(&def.name),
            Some(DataValue::Control(def.default))
        );
        assert_eq!(
            empty_obj.get_parameter(&def.name),
            Some(DataValue::Control(def.default))
        );
        hydrated.set_parameter(&def.name, DataValue::Control(def.default));
        hydrated_from_club.set_parameter(&def.name, val);
        assert_eq!(
            hydrated.get_parameter(&def.name),
            fresh.get_parameter(&def.name)
        );
        assert_eq!(
            hydrated_from_club.get_parameter(&def.name),
            fresh.get_parameter(&def.name)
        );
    }
    assert!(!hydrated.balancer_node.enabled && !hydrated_from_club.balancer_node.enabled);
    assert!(!hydrated.loudness_node.enabled && !hydrated_from_club.loudness_node.enabled);
    assert_eq!(hydrated.exciter_node.bypass, STAGE_BYPASSED);
    assert_eq!(hydrated.comp_node.ratio, TRANSPARENT_COMP_RATIO);
    assert_eq!(hydrated.limiter_node.ceiling, TRANSPARENT_CEILING_DB);
    assert_eq!(hydrated.maximizer_node.ceiling, TRANSPARENT_CEILING_DB);
}

#[test]
fn test_ml95_master_bus_state_default_hydration_matches_fresh_node_parity() {
    const PROBE_FREQS_HZ: [f64; 6] = [60.0, 320.0, 1_000.0, 4_000.0, 6_800.0, 16_000.0];
    const SETTLE_FRAMES: usize = 12_000;
    const MEASURE_FRAMES: usize = 48_000;
    const HOT_FRAMES: usize = 24_000;
    let _guard = SUITE_LOCK.lock().unwrap_or_else(|e| e.into_inner());

    let mut fresh = MasterBusNode::new();
    let mut hydrated = MasterBusNode::new();
    let mut hydrated_from_club = MasterBusNode::new();
    hydrated_from_club.apply_named_preset("club");
    hydrate_and_verify_default_master_state(&fresh, &mut hydrated, &mut hydrated_from_club);

    // 1. Flat 60 Hz..16 kHz response & bit-identical parity against fresh MasterBusNode::new().
    fresh.activate(f64::from(SR_48K), BLOCK_FRAMES);
    hydrated.activate(f64::from(SR_48K), BLOCK_FRAMES);
    hydrated_from_club.activate(f64::from(SR_48K), BLOCK_FRAMES);
    let lat = fresh.latency_samples() as usize;
    let total = SETTLE_FRAMES + MEASURE_FRAMES + lat + BLOCK_FRAMES;
    let tone = |idx: usize| -> (f32, f32) {
        let t = (idx as f64) / f64::from(SR_48K);
        let mut s = 0.0_f64;
        for (k, &f) in PROBE_FREQS_HZ.iter().enumerate() {
            s += 0.045 * (core::f64::consts::TAU * f * t + (k as f64) * 0.91).sin();
        }
        let v = s as f32;
        (v, v)
    };
    let mut in_l = Vec::with_capacity(total);
    let (fresh_l, fresh_r) = process_stereo_signal(&mut fresh, SR_48K, total, |i| {
        let pair = tone(i);
        in_l.push(pair.0);
        pair
    });
    let (hyd_l, hyd_r) = process_stereo_signal(&mut hydrated, SR_48K, total, tone);
    let (club_l, club_r) = process_stereo_signal(&mut hydrated_from_club, SR_48K, total, tone);
    assert_eq!((&hyd_l, &hyd_r), (&fresh_l, &fresh_r));
    assert_eq!((&club_l, &club_r), (&fresh_l, &fresh_r));

    let in_win = &in_l[SETTLE_FRAMES..SETTLE_FRAMES + MEASURE_FRAMES];
    let out_win = &hyd_l[SETTLE_FRAMES + lat..SETTLE_FRAMES + lat + MEASURE_FRAMES];
    for &freq in &PROBE_FREQS_HZ {
        let gain_db = DB_SCALE
            * (goertzel_bin_mag(out_win, freq, f64::from(SR_48K))
                / goertzel_bin_mag(in_win, freq, f64::from(SR_48K)))
            .log10();
        assert!(
            gain_db.abs() <= FLAT_RESPONSE_MAX_DEV_DB,
            "hydrated MasterBusState::default() gain at {freq:.0} Hz deviated by {gain_db:+.4} dB"
        );
    }

    // 2. Hot programme glue + -1.2 dBTP true-peak ceiling parity (not LimiterState -0.1 dB!).
    fresh.reset();
    hydrated.reset();
    let hot = |idx: usize| -> (f32, f32) {
        let t = (idx as f64) / f64::from(SR_48K);
        let v = (0.72 * (core::f64::consts::TAU * 997.0 * t).sin()
            + 0.55 * (core::f64::consts::TAU * 9_600.0 * t + 0.4).cos()) as f32;
        (v, -0.9 * v)
    };
    let (fresh_hot_l, fresh_hot_r) = process_stereo_signal(&mut fresh, SR_48K, HOT_FRAMES, hot);
    let (hyd_hot_l, hyd_hot_r) = process_stereo_signal(&mut hydrated, SR_48K, HOT_FRAMES, hot);
    assert_eq!((&hyd_hot_l, &hyd_hot_r), (&fresh_hot_l, &fresh_hot_r));
    let tp_max = measure_true_peak_4x_dbtp(&hyd_hot_l[4_096..])
        .max(measure_true_peak_4x_dbtp(&hyd_hot_r[4_096..]));
    assert!(
        tp_max <= MAX_DELIVERED_TRUE_PEAK_DBTP,
        "hydrated MasterBusState::default() true peak {tp_max:.3} dBTP exceeded {MAX_DELIVERED_TRUE_PEAK_DBTP:.1} dBTP"
    );
}
