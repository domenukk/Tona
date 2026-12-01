//! THROWAWAY empirical challenger harness (M4 DC/aliasing, r2).
//! NOT production code — created by `challenger_m4_r2_dc`, to be deleted after the run.
//! Independently stress-tests the DC-blocker + oversampling fixes in
//! saturation / overdrive / `tape_effect`. Does NOT rely on any worker-authored test.

use std::f64::consts::PI;

use tonband::{
    graph::DataValue,
    modules::{overdrive::OverdriveNode, saturation::SaturationNode, tape_effect::TapeEffectNode},
    resample::ChannelOversampler,
};

mod harness;
use harness::TestHarness;

const BLOCK: usize = 512;

/// Single-bin DFT amplitude estimate (peak amplitude of a sinusoid at `freq`).
fn amp_at(signal: &[f32], freq: f64, sr: f64) -> f64 {
    let w = 2.0 * PI * freq / sr;
    let (mut re, mut im) = (0.0f64, 0.0f64);
    for (i, &s) in signal.iter().enumerate() {
        let a = w * i as f64;
        re += f64::from(s) * a.cos();
        im -= f64::from(s) * a.sin();
    }
    re.hypot(im) * 2.0 / signal.len() as f64
}

/// Mean (DC) of a slice.
fn mean(s: &[f32]) -> f64 {
    s.iter().map(|&x| f64::from(x)).sum::<f64>() / s.len() as f64
}

/// Configuration for driving [`SaturationNode`] in [`run_saturation`].
#[derive(Debug, Clone, Copy)]
struct SaturationRunConfig {
    sample_rate_hz: f64,
    total_samples: usize,
    drive: f32,
    mix: f32,
    model: f32,
    tone: f32,
    oversample: f32,
    warmup_blocks: usize,
}

/// Configuration for driving [`OverdriveNode`] in [`run_overdrive`].
#[derive(Debug, Clone, Copy)]
struct OverdriveRunConfig {
    sample_rate_hz: f64,
    total_samples: usize,
    drive: f32,
    tone: f32,
    mix: f32,
    oversample: f32,
    warmup_blocks: usize,
}

/// Run a `SaturationNode` over `cfg.total_samples` samples of a continuous-phase signal built
/// by `sig(sample_index)`, returning the full mono output.
fn run_saturation(cfg: SaturationRunConfig, sig: impl Fn(usize) -> f32) -> Vec<f32> {
    let mut h = TestHarness::new().with_channels(1);
    h.sample_rate = cfg.sample_rate_hz;
    h.delta_time = 1.0 / cfg.sample_rate_hz as f32;
    let mut node = SaturationNode::default();

    for _ in 0..cfg.warmup_blocks {
        let inputs = vec![
            h.create_audio(&[0.0; BLOCK], 1),
            DataValue::Control(cfg.drive),
            DataValue::Control(cfg.mix),
            DataValue::Control(cfg.model),
            DataValue::Control(cfg.tone),
            DataValue::Control(cfg.oversample),
        ];
        h.process(&mut node, inputs, BLOCK);
    }

    let mut out = Vec::with_capacity(cfg.total_samples);
    let mut idx = 0usize;
    while idx < cfg.total_samples {
        let n = BLOCK.min(cfg.total_samples - idx);
        let buf: Vec<f32> = (0..n).map(|i| sig(idx + i)).collect();
        let inputs = vec![
            h.create_audio(&buf, 1),
            DataValue::Control(cfg.drive),
            DataValue::Control(cfg.mix),
            DataValue::Control(cfg.model),
            DataValue::Control(cfg.tone),
            DataValue::Control(cfg.oversample),
        ];
        let res = h.process(&mut node, inputs, n);
        out.extend_from_slice(&TestHarness::get_audio_data(&res[0]));
        idx += n;
    }
    out
}

fn run_overdrive(cfg: OverdriveRunConfig, sig: impl Fn(usize) -> f32) -> Vec<f32> {
    let mut h = TestHarness::new().with_channels(1);
    h.sample_rate = cfg.sample_rate_hz;
    h.delta_time = 1.0 / cfg.sample_rate_hz as f32;
    let mut node = OverdriveNode::default();

    for _ in 0..cfg.warmup_blocks {
        let inputs = vec![
            h.create_audio(&[0.0; BLOCK], 1),
            DataValue::Control(cfg.drive),
            DataValue::Control(cfg.tone),
            DataValue::Control(cfg.mix),
            DataValue::Control(cfg.oversample),
        ];
        h.process(&mut node, inputs, BLOCK);
    }

    let mut out = Vec::with_capacity(cfg.total_samples);
    let mut idx = 0usize;
    while idx < cfg.total_samples {
        let n = BLOCK.min(cfg.total_samples - idx);
        let buf: Vec<f32> = (0..n).map(|i| sig(idx + i)).collect();
        let inputs = vec![
            h.create_audio(&buf, 1),
            DataValue::Control(cfg.drive),
            DataValue::Control(cfg.tone),
            DataValue::Control(cfg.mix),
            DataValue::Control(cfg.oversample),
        ];
        let res = h.process(&mut node, inputs, n);
        out.extend_from_slice(&TestHarness::get_audio_data(&res[0]));
        idx += n;
    }
    out
}

/// Run a `TapeEffectNode`; params are set as node fields (`ctx.param` falls back to them).
fn run_tape(
    sr: f64,
    total: usize,
    drive: f32,
    mix: f32,
    oversample: f32,
    sig: impl Fn(usize) -> f32,
) -> Vec<f32> {
    let mut h = TestHarness::new().with_channels(1);
    h.sample_rate = sr;
    h.delta_time = 1.0 / sr as f32;
    let mut node = TapeEffectNode {
        drive,
        mix,
        oversample,
        wow_depth: 0.0, // freeze transport so only saturation aliasing shows
        flutter_depth: 0.0,
        ..TapeEffectNode::default()
    };

    let mut out = Vec::with_capacity(total);
    let mut idx = 0usize;
    while idx < total {
        let n = BLOCK.min(total - idx);
        let buf: Vec<f32> = (0..n).map(|i| sig(idx + i)).collect();
        let inputs = vec![h.create_audio(&buf, 1)];
        let res = h.process(&mut node, inputs, n);
        out.extend_from_slice(&TestHarness::get_audio_data(&res[0]));
        idx += n;
    }
    out
}

// ─────────────────────────────── SATURATION ───────────────────────────────

/// mix=1: DC-biased sub-bass in → steady-state mean (DC) ≈ 0.
#[test]
fn sat_mix1_dc_removed() {
    let sr = 44_100.0;
    let total = 44_100; // 1 s
    let sig = |i: usize| {
        let t = i as f64 / sr;
        (0.4 + 0.3 * (2.0 * PI * 10.0 * t).sin()) as f32
    };
    for os in [0.0_f32, 1.0] {
        let out = run_saturation(
            SaturationRunConfig {
                sample_rate_hz: sr,
                total_samples: total,
                drive: 1.0,
                mix: 1.0,
                model: 0.0,
                tone: 0.5,
                oversample: os,
                warmup_blocks: 8,
            },
            sig,
        );
        let tail = &out[total - 44_100..]; // 10 whole periods of 10 Hz -> AC cancels
        let m = mean(tail);
        println!("[sat_mix1_dc] oversample={os} tail_mean={m:.6}");
        assert!(
            m.abs() < 0.01,
            "mix=1 DC blocker must drive mean ~0 (oversample={os}), got {m}"
        );
    }
}

/// Reference output of `M21.7`'s phase-matched dry oversampler (`ChannelOversampler` identity)
/// driven with the exact same zero-warmup blocks followed by `sig`.
fn run_dry_oversampler_ref(
    total_samples: usize,
    warmup_blocks: usize,
    sig: impl Fn(usize) -> f32,
) -> Vec<f32> {
    let mut dry_os = ChannelOversampler::new(1, BLOCK);
    dry_os.ensure(1, BLOCK);
    let mut zero_buf = [0.0_f32; BLOCK];
    for _ in 0..warmup_blocks {
        zero_buf.fill(0.0);
        dry_os.process_channel(0, &mut zero_buf, |s| s);
    }
    let mut out = Vec::with_capacity(total_samples);
    let mut idx = 0usize;
    while idx < total_samples {
        let n = BLOCK.min(total_samples - idx);
        let mut buf: Vec<f32> = (0..n).map(|i| sig(idx + i)).collect();
        dry_os.process_channel(0, &mut buf, |s| s);
        out.extend_from_slice(&buf);
        idx += n;
    }
    out
}

/// mix=0: bit-faithful dry passthrough — BOTH OS off AND on
/// (`os=0` is bit-identical to `sig(i)`; `os=1` is bit-identical to `M21.7`'s phase-matched
/// `dry_oversampler` and preserves 100% of DC and 30 Hz sub-bass without wet DC-blocking).
#[test]
fn sat_mix0_bitfaithful_passthrough_both_paths() {
    let sr = 44_100.0;
    let period_30hz = 1_470usize; // 44_100 / 30 = 1,470 samples exact period
    let settle = 256usize;
    let total = settle + period_30hz * 2;
    let sig = |i: usize| {
        let t = i as f64 / sr;
        (0.4 + 0.3 * (2.0 * PI * 30.0 * t).sin()) as f32
    };
    for os in [0.0_f32, 1.0] {
        let warmup = 120;
        let out = run_saturation(
            SaturationRunConfig {
                sample_rate_hz: sr,
                total_samples: total,
                drive: 1.0,
                mix: 0.0,
                model: 0.0,
                tone: 0.5,
                oversample: os,
                warmup_blocks: warmup,
            },
            sig,
        );
        let expected: Vec<f32> = if os > 0.5 {
            run_dry_oversampler_ref(total, warmup, sig)
        } else {
            (0..total).map(sig).collect()
        };
        let mut max_err = 0.0f64;
        for (&o, &e) in out.iter().zip(&expected) {
            max_err = max_err.max(f64::from((o - e).abs()));
        }
        let steady = &out[settle..];
        let dc = mean(steady);
        let a30 = amp_at(steady, 30.0, sr);
        println!("[sat_mix0] oversample={os} max_abs_err={max_err:.3e} dc={dc:.6} amp30={a30:.6}");
        assert!(
            max_err < 1e-6,
            "mix=0 must match dry reference bit-faithfully (oversample={os}), max_err={max_err}"
        );
        assert!(
            (dc - 0.4).abs() < 1e-4 && (a30 - 0.3).abs() < 1e-4,
            "mix=0 must preserve dry DC (0.4) and 30 Hz sub-bass (0.3) unattenuated (os={os}): dc={dc}, a30={a30}"
        );
    }
}

/// mix=0.5: parallel saturation must PRESERVE dry sub-bass (not thin it).
#[test]
fn sat_mix05_subbass_not_thinned() {
    let sr = 44_100.0;
    let total = 44_100;
    let sub_amp = 0.5f64;
    let sub_freq = 10.0f64; // strongly attenuated by the ~35 Hz DC-block corner
    let sig = |i: usize| {
        let t = i as f64 / sr;
        (sub_amp * (2.0 * PI * sub_freq * t).sin()) as f32
    };
    let base_cfg = SaturationRunConfig {
        sample_rate_hz: sr,
        total_samples: total,
        drive: 0.3,
        mix: 0.0,
        model: 0.0,
        tone: 0.5,
        oversample: 0.0,
        warmup_blocks: 60,
    };
    let out_dry = run_saturation(base_cfg, sig);
    let out_half = run_saturation(
        SaturationRunConfig {
            mix: 0.5,
            ..base_cfg
        },
        sig,
    );
    let out_wet = run_saturation(
        SaturationRunConfig {
            mix: 1.0,
            ..base_cfg
        },
        sig,
    );

    let a_dry = amp_at(&out_dry[total - 44_100..], sub_freq, sr);
    let a_half = amp_at(&out_half[total - 44_100..], sub_freq, sr);
    let a_wet = amp_at(&out_wet[total - 44_100..], sub_freq, sr);
    println!(
        "[sat_mix05] sub-bass amp: dry={a_dry:.4} half={a_half:.4} wet={a_wet:.4} (input={sub_amp})"
    );

    assert!(a_dry > 0.45, "mix=0 should preserve sub-bass, got {a_dry}");
    assert!(
        a_half > a_wet * 1.3,
        "parallel mix=0.5 should preserve more sub-bass than fully-wet mix=1: half={a_half}, wet={a_wet}"
    );
    assert!(
        a_half > 0.4 * a_dry,
        "mix=0.5 sub-bass should be near the dry-half floor, got half={a_half}, dry={a_dry}"
    );
}

/// Adversarial: silence, full-scale DC, denormal-range — no NaN/Inf.
#[test]
fn sat_adversarial_edges() {
    let sr = 44_100.0;
    let base_cfg = SaturationRunConfig {
        sample_rate_hz: sr,
        total_samples: BLOCK * 2,
        drive: 1.0,
        mix: 1.0,
        model: 0.0,
        tone: 0.5,
        oversample: 0.0,
        warmup_blocks: 4,
    };
    let out = run_saturation(base_cfg, |_| 0.0);
    assert!(
        out.iter().all(|&s| s.abs() < 1e-6),
        "silence must stay silent"
    );
    for model in [0.0_f32, 1.0] {
        for os in [0.0_f32, 1.0] {
            let out = run_saturation(
                SaturationRunConfig {
                    total_samples: BLOCK * 4,
                    model,
                    oversample: os,
                    ..base_cfg
                },
                |_| 1.0,
            );
            assert!(
                out.iter().all(|&s| s.is_finite() && s.abs() <= 2.0),
                "full-scale DC must stay finite/bounded (model={model}, os={os})"
            );
        }
    }
    let out = run_saturation(
        SaturationRunConfig {
            oversample: 1.0,
            ..base_cfg
        },
        |_| 1e-30,
    );
    assert!(
        out.iter().all(|&s| s.is_finite()),
        "denormal input must stay finite"
    );
}

// ─────────────────────────────── OVERDRIVE ───────────────────────────────

#[test]
fn od_mix1_dc_removed() {
    let sr = 44_100.0;
    let total = 44_100;
    let sig = |i: usize| {
        let t = i as f64 / sr;
        (0.5 + 0.5 * (2.0 * PI * 10.0 * t).sin()) as f32
    };
    for os in [0.0_f32, 1.0] {
        let out = run_overdrive(
            OverdriveRunConfig {
                sample_rate_hz: sr,
                total_samples: total,
                drive: 8.0,
                tone: 1.0,
                mix: 1.0,
                oversample: os,
                warmup_blocks: 8,
            },
            sig,
        );
        let m = mean(&out[total - 44_100..]);
        println!("[od_mix1_dc] oversample={os} tail_mean={m:.6}");
        assert!(
            m.abs() < 0.01,
            "overdrive mix=1 DC must be ~0 (os={os}), got {m}"
        );
    }
}

#[test]
fn od_mix0_bitfaithful_passthrough_both_paths() {
    let sr = 44_100.0;
    let period_30hz = 1_470usize;
    let settle = 256usize;
    let total = settle + period_30hz * 2;
    let sig = |i: usize| {
        let t = i as f64 / sr;
        (0.4 + 0.3 * (2.0 * PI * 30.0 * t).sin()) as f32
    };
    for os in [0.0_f32, 1.0] {
        let warmup = 120;
        let out = run_overdrive(
            OverdriveRunConfig {
                sample_rate_hz: sr,
                total_samples: total,
                drive: 10.0,
                tone: 0.5,
                mix: 0.0,
                oversample: os,
                warmup_blocks: warmup,
            },
            sig,
        );
        let expected: Vec<f32> = if os > 0.5 {
            run_dry_oversampler_ref(total, warmup, sig)
        } else {
            (0..total).map(sig).collect()
        };
        let mut max_err = 0.0f64;
        for (&o, &e) in out.iter().zip(&expected) {
            max_err = max_err.max(f64::from((o - e).abs()));
        }
        let steady = &out[settle..];
        let dc = mean(steady);
        let a30 = amp_at(steady, 30.0, sr);
        println!("[od_mix0] oversample={os} max_abs_err={max_err:.3e} dc={dc:.6} amp30={a30:.6}");
        assert!(
            max_err < 1e-6,
            "overdrive mix=0 must match dry reference bit-faithfully (os={os}), max_err={max_err}"
        );
        assert!(
            (dc - 0.4).abs() < 1e-4 && (a30 - 0.3).abs() < 1e-4,
            "overdrive mix=0 must preserve dry DC (0.4) and 30 Hz sub-bass (0.3) (os={os}): dc={dc}, a30={a30}"
        );
    }
}

#[test]
fn od_adversarial_edges() {
    let sr = 44_100.0;
    let base_cfg = OverdriveRunConfig {
        sample_rate_hz: sr,
        total_samples: BLOCK * 2,
        drive: 8.0,
        tone: 0.5,
        mix: 1.0,
        oversample: 0.0,
        warmup_blocks: 4,
    };
    let out = run_overdrive(base_cfg, |_| 0.0);
    assert!(
        out.iter().all(|&s| s.abs() < 1e-6),
        "overdrive silence must stay silent"
    );
    for os in [0.0_f32, 1.0] {
        let out = run_overdrive(
            OverdriveRunConfig {
                total_samples: BLOCK * 4,
                drive: 20.0,
                tone: 1.0,
                oversample: os,
                ..base_cfg
            },
            |_| 1.0,
        );
        assert!(
            out.iter().all(|&s| s.is_finite() && s.abs() <= 2.0),
            "overdrive full-scale DC must stay finite/bounded (os={os})"
        );
    }
    let out = run_overdrive(
        OverdriveRunConfig {
            oversample: 1.0,
            ..base_cfg
        },
        |_| 1e-30,
    );
    assert!(
        out.iter().all(|&s| s.is_finite()),
        "overdrive denormal must stay finite"
    );
}

// ─────────────────────────────── TAPE ───────────────────────────────

/// Energy folded BELOW the fundamental (alias images) — excludes DC and the
/// fundamental itself. For a near-Nyquist tone, harmonics fold down here.
fn alias_energy_below(signal: &[f32], sr: f64, fundamental: f64) -> f64 {
    let n = signal.len();
    let lo_hz = 200.0;
    let hi_hz = fundamental - 500.0;
    let k_lo = (lo_hz * n as f64 / sr).ceil() as usize;
    let k_hi = (hi_hz * n as f64 / sr).floor() as usize;
    let mut total = 0.0f64;
    for k in k_lo..=k_hi {
        let w = 2.0 * PI * k as f64 / n as f64;
        let (mut re, mut im) = (0.0f64, 0.0f64);
        for (i, &s) in signal.iter().enumerate() {
            let a = w * i as f64;
            re += f64::from(s) * a.cos();
            im -= f64::from(s) * a.sin();
        }
        total += re * re + im * im;
    }
    total
}

/// TAPE: near-Nyquist sine at high drive — oversampling must suppress aliasing.
#[test]
fn tape_oversampling_suppresses_aliasing() {
    let sr = 48_000.0;
    let total = BLOCK * 8;
    // Bin-centered 13.5 kHz (bin 144 of 512 at 48 kHz): 3rd (40.5 kHz -> 7.5 kHz) and
    // 4th (54 kHz -> 6.0 kHz) harmonics fold into distinct passband bins at 1x while
    // 2f..5f all fall in the 24..48 kHz stopband at 2x (avoiding the degenerate 18/48 = 3/8
    // ratio where +1/3 and -1/5 destructively cancel on 6 kHz at 1x).
    let freq = 13_500.0;
    let sig = |i: usize| {
        let t = i as f64 / sr;
        (0.8 * (2.0 * PI * freq * t).sin()) as f32
    };
    let out_no_os = run_tape(sr, total, 10.0, 1.0, 0.0, sig);
    let out_os = run_tape(sr, total, 10.0, 1.0, 1.0, sig);

    let last_no = &out_no_os[total - BLOCK..];
    let last_os = &out_os[total - BLOCK..];
    let e_no = alias_energy_below(last_no, sr, freq);
    let e_os = alias_energy_below(last_os, sr, freq);
    println!(
        "[tape_alias] freq={freq} no_os={e_no:.4} os={e_os:.4} ratio={:.3}",
        e_os / e_no.max(1e-30)
    );
    assert!(
        e_os < e_no,
        "tape oversampling must reduce aliased image energy: os={e_os}, no_os={e_no}"
    );
}

/// TAPE adversarial: silence / full-scale / denormal stay finite & bounded.
#[test]
fn tape_adversarial_edges() {
    let sr = 48_000.0;
    for os in [0.0_f32, 1.0] {
        let out = run_tape(sr, BLOCK * 4, 10.0, 1.0, os, |_| 0.0);
        assert!(
            out.iter().all(|&s| s.is_finite() && s.abs() < 1e-3),
            "tape silence ~silent (os={os})"
        );
        let out = run_tape(sr, BLOCK * 4, 10.0, 1.0, os, |_| 1.0);
        assert!(
            out.iter().all(|&s| s.is_finite() && s.abs() <= 1.1),
            "tape full-scale DC must stay finite/bounded (os={os})"
        );
        let out = run_tape(sr, BLOCK * 4, 10.0, 1.0, os, |_| 1e-30);
        assert!(
            out.iter().all(|&s| s.is_finite()),
            "tape denormal must stay finite (os={os})"
        );
    }
}

/// SECONDARY (diagnostic, non-blocking observation): the oversampled path
/// advances the parameter smoother ONCE PER BLOCK, so at mix=0 it takes vastly
/// more blocks to converge than the per-sample non-oversampled path. This is a
/// behavioral asymmetry (sluggish parameter automation when oversampling is on),
/// NOT a steady-state correctness failure. This test documents the residual mix
/// error after a FIXED, realistic warmup (120 blocks) for both paths.
#[test]
fn sat_mix0_smoother_convergence_asymmetry() {
    let sr = 44_100.0;
    let total = BLOCK * 2;
    let sig = |i: usize| {
        let t = i as f64 / sr;
        (0.4 + 0.3 * (2.0 * PI * 30.0 * t).sin()) as f32
    };
    for os in [0.0_f32, 1.0] {
        let out = run_saturation(
            SaturationRunConfig {
                sample_rate_hz: sr,
                total_samples: total,
                drive: 1.0,
                mix: 0.0,
                model: 0.0,
                tone: 0.5,
                oversample: os,
                warmup_blocks: 120,
            },
            sig,
        );
        let mut max_err = 0.0f64;
        for (i, &o) in out.iter().enumerate() {
            max_err = max_err.max(f64::from((o - sig(i)).abs()));
        }
        println!("[sat_convergence] oversample={os} warmup=120 residual_max_err={max_err:.4}");
    }
    // Non-blocking: no assertion on the asymmetry itself; recorded for the report.
}
