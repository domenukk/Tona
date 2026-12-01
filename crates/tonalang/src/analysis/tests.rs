use alloc::{vec, vec::Vec};

use super::*;

/// Replicates the *previous* offline LUFS math: a single K-weighting biquad
/// with coefficients hard-coded for 48 kHz (no RLB stage-2 high-pass),
/// followed by the same 400 ms/100 ms block gating. Used only to quantify
/// the correction delta against the new 2-stage, sample-rate-derived path.
fn old_single_stage_48k_lufs(left: &[f32], right: &[f32], sample_rate: f32) -> f32 {
    let n = left.len().min(right.len());
    if n == 0 {
        return -120.0;
    }
    let b = [1.535_124_9_f32, -2.691_696_2, 1.198_392_9];
    let a = [1.0_f32, -1.690_659_3, 0.732_480_8];
    let mut filtered_l = vec![0.0_f32; n];
    let mut filtered_r = vec![0.0_f32; n];
    let (mut x1l, mut x2l, mut y1l, mut y2l) = (0.0, 0.0, 0.0, 0.0);
    let (mut x1r, mut x2r, mut y1r, mut y2r) = (0.0, 0.0, 0.0, 0.0);
    for i in 0..n {
        let il = left[i];
        let ol = b[0] * il + b[1] * x1l + b[2] * x2l - a[1] * y1l - a[2] * y2l;
        x2l = x1l;
        x1l = il;
        y2l = y1l;
        y1l = ol;
        filtered_l[i] = ol;
        let ir = right[i];
        let or_ = b[0] * ir + b[1] * x1r + b[2] * x2r - a[1] * y1r - a[2] * y2r;
        x2r = x1r;
        x1r = ir;
        y2r = y1r;
        y1r = or_;
        filtered_r[i] = or_;
    }
    let block_size = (0.4 * sample_rate) as usize;
    let hop_size = (0.1 * sample_rate) as usize;
    let mut blocks = Vec::new();
    let mut offset = 0;
    while offset + block_size <= n {
        let mut sum_l: f64 = 0.0;
        let mut sum_r: f64 = 0.0;
        for j in 0..block_size {
            let sl = filtered_l[offset + j] as f64;
            let sr = filtered_r[offset + j] as f64;
            sum_l += sl * sl;
            sum_r += sr * sr;
        }
        let z = sum_l / (block_size as f64) + sum_r / (block_size as f64);
        if z > 1e-9 {
            let lk = -0.691 + 10.0 * z.log10();
            if lk > -70.0 {
                blocks.push(z);
            }
        }
        offset += hop_size;
    }
    if blocks.is_empty() {
        return -120.0;
    }
    let avg_z = blocks.iter().sum::<f64>() / (blocks.len() as f64);
    (-0.691 + 10.0 * avg_z.log10()) as f32
}

/// Builds a representative stereo test signal: 60 Hz bass tone + 1 kHz tone.
fn two_tone(sample_rate: f32, seconds: f32) -> (Vec<f32>, Vec<f32>) {
    let n = (sample_rate * seconds) as usize;
    let mut l = vec![0.0_f32; n];
    let mut r = vec![0.0_f32; n];
    let w1 = core::f32::consts::TAU * 60.0 / sample_rate;
    let w2 = core::f32::consts::TAU * 1000.0 / sample_rate;
    for i in 0..n {
        let s = 0.5 * (w1 * i as f32).sin() + 0.5 * (w2 * i as f32).sin();
        l[i] = s;
        r[i] = s;
    }
    (l, r)
}

fn integrated_lufs(sample_rate: f32, left: &[f32], right: &[f32]) -> f32 {
    let mut meter = super::streaming::StreamingMasterMeter::new(sample_rate);
    meter.push(left, right);
    meter.report().integrated_lufs
}

#[test]
fn silence_reports_floor() {
    let silence = vec![0.0_f32; 44_100];
    assert_eq!(integrated_lufs(44_100.0, &silence, &silence), -120.0);
}

#[test]
fn two_stage_kweighting_differs_from_old_single_stage() {
    let sample_rate = 44_100.0;
    let (l, r) = two_tone(sample_rate, 1.0);
    let new_lufs = integrated_lufs(sample_rate, &l, &r);
    let old_lufs = old_single_stage_48k_lufs(&l, &r, sample_rate);

    assert!(new_lufs.is_finite() && old_lufs.is_finite());
    assert!(new_lufs > -70.0 && old_lufs > -70.0);
    let delta = new_lufs - old_lufs;
    assert!(
        delta.abs() > 0.1,
        "expected a measurable K-weighting correction, got delta={delta} \
         (new={new_lufs}, old={old_lufs})"
    );
    assert!(
        (-3.0..0.0).contains(&delta),
        "K-weighting correction delta {delta} outside expected band \
         (new={new_lufs}, old={old_lufs})"
    );
}

#[test]
fn spectral_rolloff_is_ascending_frequency_global() {
    let sample_rate = 44_100.0_f32;
    let n = (sample_rate * 2.0) as usize;
    let mut l = vec![0.0_f32; n];
    let mut r = vec![0.0_f32; n];
    let w_low = core::f32::consts::TAU * 200.0 / sample_rate;
    let w_high = core::f32::consts::TAU * 8000.0 / sample_rate;
    for i in 0..n {
        let s = 0.5 * (w_low * i as f32).sin() + 0.5 * (w_high * i as f32).sin();
        l[i] = s;
        r[i] = s;
    }
    let analyzer = AudioAnalyzer::new(sample_rate);
    let report = analyzer.analyze(&l, &r, 120.0);
    let rolloff = report.spectral_rolloff_hz;
    assert!(
        rolloff.is_finite() && rolloff > 0.0 && rolloff <= sample_rate / 2.0,
        "rolloff must be a finite in-range frequency, got {rolloff}"
    );
    assert!(
        rolloff >= 4000.0,
        "85% rolloff {rolloff} Hz is implausibly low for a signal with half its \
         power at 8 kHz (window-major scan regression?)"
    );
}

#[test]
fn spectral_rolloff_low_tone_stays_low() {
    let sample_rate = 44_100.0_f32;
    let n = (sample_rate * 2.0) as usize;
    let mut l = vec![0.0_f32; n];
    let mut r = vec![0.0_f32; n];
    let w_low = core::f32::consts::TAU * 100.0 / sample_rate;
    for i in 0..n {
        let s = 0.5 * (w_low * i as f32).sin();
        l[i] = s;
        r[i] = s;
    }
    let analyzer = AudioAnalyzer::new(sample_rate);
    let report = analyzer.analyze(&l, &r, 120.0);
    let rolloff = report.spectral_rolloff_hz;
    assert!(
        rolloff.is_finite() && rolloff > 0.0 && rolloff < 1000.0,
        "pure-100Hz signal must roll off low, got {rolloff}"
    );
}

#[test]
fn swung_16th_groove_achieves_high_grid_alignment() {
    let sample_rate = 44_100.0_f32;
    let bpm = 124.0_f64;
    let swing = 0.22_f64;
    let samples_per_16th = (sample_rate as f64) / ((bpm / 60.0) * 4.0);
    let num_steps = 32_usize;
    let n = ((num_steps as f64 + 2.0) * samples_per_16th) as usize;
    let mut l = vec![0.0_f32; n];
    let mut r = vec![0.0_f32; n];

    for step_idx in 0..num_steps {
        let swing_push = if step_idx % 2 == 1 {
            swing * SWING_TRIPLET_RATIO
        } else {
            0.0
        };
        let onset = ((step_idx as f64 + swing_push) * samples_per_16th).round() as usize;
        for k in 0..88 {
            if onset + k < n {
                let env = (-(k as f32) * 0.08).exp();
                let sig = 0.6 * env * if k % 2 == 0 { 1.0 } else { -1.0 };
                l[onset + k] += sig;
                r[onset + k] += sig;
            }
        }
    }

    let analyzer = AudioAnalyzer::new(sample_rate);
    let report = analyzer.analyze(&l, &r, bpm);
    assert!(
        report.rhythm_grid_accuracy >= 0.95,
        "swung 16th-note groove (swing={swing}) must align to swung grid (>= 0.95), got {}",
        report.rhythm_grid_accuracy
    );
}

#[test]
fn multi_bpm_section_groove_achieves_high_grid_alignment() {
    let sample_rate = 44_100.0_f32;
    let bpm_a = 96.0_f64;
    let bpm_b = 138.0_f64;
    let sp16_a = (sample_rate as f64) / ((bpm_a / 60.0) * 4.0);
    let sp16_b = (sample_rate as f64) / ((bpm_b / 60.0) * 4.0);
    let n = ((18.0 * sp16_a) + (18.0 * sp16_b)) as usize;
    let mut l = vec![0.0_f32; n];
    let mut r = vec![0.0_f32; n];

    let mut cursor = 0.0_f64;
    for _ in 0..16 {
        let onset = cursor.round() as usize;
        for k in 0..88 {
            if onset + k < n {
                let env = (-(k as f32) * 0.08).exp();
                let sig = 0.6 * env * if k % 2 == 0 { 1.0 } else { -1.0 };
                l[onset + k] += sig;
                r[onset + k] += sig;
            }
        }
        cursor += sp16_a;
    }
    for _ in 0..16 {
        let onset = cursor.round() as usize;
        for k in 0..88 {
            if onset + k < n {
                let env = (-(k as f32) * 0.08).exp();
                let sig = 0.6 * env * if k % 2 == 0 { 1.0 } else { -1.0 };
                l[onset + k] += sig;
                r[onset + k] += sig;
            }
        }
        cursor += sp16_b;
    }

    let analyzer = AudioAnalyzer::new(sample_rate);
    let report = analyzer.analyze(&l, &r, 120.0);
    assert!(
        report.rhythm_grid_accuracy >= 0.90,
        "multi-BPM section groove (96 -> 138 BPM with root 120 BPM) must achieve >= 0.90 alignment, got {}",
        report.rhythm_grid_accuracy
    );
}

const ARTIFACT_SAMPLE_RATE: f32 = 44_100.0;
const ARTIFACT_DURATION_SECONDS: f32 = 6.0;
const SAW_HZ: f64 = 110.0;
const SAW_PARTIALS: usize = 200;
const DARK_SAW_PARTIALS: usize = 40;
const SAW_AMPLITUDE: f64 = 0.25;
const ROLLOFF_HZ: f64 = 9_000.0;
const NOISE_TO_NYQUIST_AMPLITUDE: f64 = 0.02;
const NOISE_FLOOR_AMPLITUDE: f64 = 1e-4;
const CLICK_COUNT: usize = 12;
const CLICK_STEP: f32 = 0.4;
const ZIPPER_BLOCK: usize = 128;
const ZIPPER_GAIN_LOW: f32 = 0.55;
const ZIPPER_GAIN_HIGH: f32 = 1.0;
const SPUR_HZ: f64 = 15_873.0;
const SPUR_AMPLITUDE: f32 = 0.05;
const INTERSAMPLE_TONE_FRACTION: f64 = 0.25;
const INTERSAMPLE_PHASE: f64 = core::f64::consts::FRAC_PI_4;
const INTERSAMPLE_AMPLITUDE: f32 = 1.3;

fn apply_butterworth_lowpass_4th(samples: &mut [f64], cutoff_hz: f64, sample_rate: f64) {
    let wc = (core::f64::consts::PI * cutoff_hz / sample_rate).tan();
    let wc2 = wc * wc;
    for k in 0..2 {
        let theta = core::f64::consts::PI * ((2 * k + 1) as f64) / 8.0;
        let alpha = 2.0 * theta.sin();
        let a0 = 1.0 + alpha * wc + wc2;
        let b0 = wc2 / a0;
        let b1 = 2.0 * wc2 / a0;
        let b2 = wc2 / a0;
        let a1 = 2.0 * (wc2 - 1.0) / a0;
        let a2 = (1.0 - alpha * wc + wc2) / a0;
        let (mut z1, mut z2) = (0.0_f64, 0.0_f64);
        for s in samples.iter_mut() {
            let x = *s;
            let y = b0 * x + z1;
            z1 = b1 * x - a1 * y + z2;
            z2 = b2 * x - a2 * y;
            *s = y;
        }
    }
}

fn band_limited_saw(partials: usize) -> Vec<f32> {
    let n = (ARTIFACT_DURATION_SECONDS * ARTIFACT_SAMPLE_RATE) as usize;
    let sr = f64::from(ARTIFACT_SAMPLE_RATE);
    let mut raw = vec![0.0_f64; n];
    for (i, sample) in raw.iter_mut().enumerate() {
        let t = (i as f64) / sr;
        let mut sum = 0.0_f64;
        for k in 1..=partials {
            sum += (core::f64::consts::TAU * SAW_HZ * (k as f64) * t).sin() / (k as f64);
        }
        *sample = sum;
    }
    apply_butterworth_lowpass_4th(&mut raw, ROLLOFF_HZ, sr);
    raw.into_iter()
        .map(|s| (SAW_AMPLITUDE * s) as f32)
        .collect()
}

/// Stereo fixture built from a mono signal by adding a decorrelated stereo chorus/width component
/// so octave-band tonal balance (`stereo_width >= 0.25`) passes on clean signals while preserving
/// the exact mono fold-down `0.5 * (L + R) == mono`.
fn stereo_from_mono_folddown(mono: &[f32]) -> (Vec<f32>, Vec<f32>) {
    let sr = f64::from(ARTIFACT_SAMPLE_RATE);
    let mut left = Vec::with_capacity(mono.len());
    let mut right = Vec::with_capacity(mono.len());
    for (i, &m) in mono.iter().enumerate() {
        let t = (i as f64) / sr;
        // Pure side signal (cancels identically in mono fold-down `0.5 * (L + R) == m`).
        let side = (0.08 * (core::f64::consts::TAU * 1_500.0 * t).sin()
            + 0.055 * (core::f64::consts::TAU * 3_000.0 * t).sin()
            + 0.018 * (core::f64::consts::TAU * 14_000.0 * t).sin()) as f32;
        left.push(m + side);
        right.push(m - side);
    }
    (left, right)
}

fn deterministic_gaussian_noise(len: usize, seed: u64) -> Vec<f64> {
    let mut state = seed;
    let mut next_u64 = || {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        state
    };
    let mut out = Vec::with_capacity(len);
    for _ in 0..len {
        let u1 = ((next_u64() >> 11) as f64 + 0.5) / ((1_u64 << 53) as f64);
        let u2 = ((next_u64() >> 11) as f64 + 0.5) / ((1_u64 << 53) as f64);
        let z = (-2.0 * u1.ln()).sqrt() * (core::f64::consts::TAU * u2).cos();
        out.push(z);
    }
    out
}

#[test]
fn digital_artifact_detectors_match_fixtures_and_gate_studio_grade() {
    let analyzer = AudioAnalyzer::new(ARTIFACT_SAMPLE_RATE);

    // 1. Clean band-limited sawtooth fixture: passes all artifact checks and Studio Grade verdict.
    let clean_mono = band_limited_saw(SAW_PARTIALS);
    let (clean_l, clean_r) = stereo_from_mono_folddown(&clean_mono);
    let clean_report = analyzer.analyze(&clean_l, &clean_r, 120.0);
    assert!(
        clean_report.true_peak_dbtp <= MAX_TRUE_PEAK_DBTP,
        "clean true_peak_dbtp={}",
        clean_report.true_peak_dbtp
    );
    assert!(
        clean_report.top_octave_excess_db <= MAX_TOP_OCTAVE_EXCESS_DB,
        "clean top_octave_excess_db={}",
        clean_report.top_octave_excess_db
    );
    assert!(
        clean_report.isolated_clicks_per_minute <= MAX_ISOLATED_CLICKS_PER_MINUTE,
        "clean isolated_clicks_per_minute={}",
        clean_report.isolated_clicks_per_minute
    );
    assert!(
        clean_report.zipper_sharpness <= MAX_ZIPPER_SHARPNESS,
        "clean zipper_sharpness={}",
        clean_report.zipper_sharpness
    );
    assert_eq!(clean_report.hf_spur_count, 0);
    assert_eq!(
        clean_report.verdict(),
        VERDICT_STUDIO_GRADE,
        "clean saw fixture must pass Studio Grade: {:?}",
        clean_report.diagnostics
    );

    let md = clean_report.to_markdown();
    for required_key in [
        "true_peak_dbtp",
        "top_octave_excess_db",
        "isolated_clicks_per_minute",
        "zipper_sharpness",
        "hf_spur_count",
    ] {
        assert!(
            md.contains(required_key),
            "AudioAnalysisReport::to_markdown missing '{required_key}' in:\n{md}"
        );
    }

    // 2. Unfiltered white noise up to Nyquist flattens top octave (`top_octave_excess_db > 0.0`).
    let noise = deterministic_gaussian_noise(clean_mono.len(), 20_261_021);
    let noisy_mono: Vec<f32> = clean_mono
        .iter()
        .zip(&noise)
        .map(|(&s, &n)| s + (NOISE_TO_NYQUIST_AMPLITUDE * n) as f32)
        .collect();
    let (noisy_l, noisy_r) = stereo_from_mono_folddown(&noisy_mono);
    let noisy_report = analyzer.analyze(&noisy_l, &noisy_r, 120.0);
    assert!(
        noisy_report.top_octave_excess_db > MAX_TOP_OCTAVE_EXCESS_DB,
        "expected top_octave_excess_db > 0.0 on unfiltered noise, got {}",
        noisy_report.top_octave_excess_db
    );

    // 3. Isolated one-sample clicks (`isolated_clicks_per_minute > 1.0`) fail Studio Grade.
    let mut clicky_mono = clean_mono.clone();
    let margin = (0.5 * ARTIFACT_SAMPLE_RATE) as usize;
    let span = clicky_mono.len() - 2 * margin;
    for idx in 0..CLICK_COUNT {
        let pos = margin + idx * span / (CLICK_COUNT - 1);
        clicky_mono[pos] += CLICK_STEP;
    }
    let (clicky_l, clicky_r) = stereo_from_mono_folddown(&clicky_mono);
    let clicky_report = analyzer.analyze(&clicky_l, &clicky_r, 120.0);
    assert!(
        clicky_report.isolated_clicks_per_minute > MAX_ISOLATED_CLICKS_PER_MINUTE,
        "expected isolated_clicks_per_minute > 1.0, got {}",
        clicky_report.isolated_clicks_per_minute
    );
    assert!(!clicky_report.all_checks_passed);
    assert_eq!(clicky_report.verdict(), VERDICT_ATTENTION);

    // 4. Block-rate gain stepping (`zipper_sharpness > 0.05`) fails Studio Grade.
    let zipper_mono: Vec<f32> = clean_mono
        .iter()
        .enumerate()
        .map(|(i, &s)| {
            let g = if (i / ZIPPER_BLOCK).is_multiple_of(2) {
                ZIPPER_GAIN_LOW
            } else {
                ZIPPER_GAIN_HIGH
            };
            s * g
        })
        .collect();
    let (zipper_l, zipper_r) = stereo_from_mono_folddown(&zipper_mono);
    let zipper_report = analyzer.analyze(&zipper_l, &zipper_r, 120.0);
    assert!(
        zipper_report.zipper_sharpness > MAX_ZIPPER_SHARPNESS,
        "expected zipper_sharpness > 0.05, got {}",
        zipper_report.zipper_sharpness
    );
    assert!(!zipper_report.all_checks_passed);
    assert_eq!(zipper_report.verdict(), VERDICT_ATTENTION);

    // 5. Narrowband HF spur at 15,873 Hz is reported (`hf_spur_count >= 1`).
    let dark_saw = band_limited_saw(DARK_SAW_PARTIALS);
    let dark_pad: Vec<f32> = dark_saw
        .iter()
        .zip(&noise)
        .map(|(&s, &n)| s + (NOISE_FLOOR_AMPLITUDE * n) as f32)
        .collect();
    let (dark_l, dark_r) = stereo_from_mono_folddown(&dark_pad);
    assert_eq!(analyzer.analyze(&dark_l, &dark_r, 120.0).hf_spur_count, 0);
    let spur_mono: Vec<f32> = dark_pad
        .iter()
        .enumerate()
        .map(|(i, &s)| {
            let t = (i as f64) / f64::from(ARTIFACT_SAMPLE_RATE);
            s + SPUR_AMPLITUDE * (core::f64::consts::TAU * SPUR_HZ * t).sin() as f32
        })
        .collect();
    let (spur_l, spur_r) = stereo_from_mono_folddown(&spur_mono);
    let spur_report = analyzer.analyze(&spur_l, &spur_r, 120.0);
    assert!(
        spur_report.hf_spur_count >= 1,
        "expected narrowband 15.873 kHz spur to be counted, got {}",
        spur_report.hf_spur_count
    );

    // 6. Inter-sample peak > 0 dBTP (with sample peak < 1.0) fails Studio Grade.
    let intersample_mono: Vec<f32> = (0..clean_mono.len())
        .map(|n| {
            INTERSAMPLE_AMPLITUDE
                * (core::f64::consts::TAU * INTERSAMPLE_TONE_FRACTION * (n as f64)
                    + INTERSAMPLE_PHASE)
                    .sin() as f32
        })
        .collect();
    assert!(
        intersample_mono.iter().all(|s| s.abs() < 0.99),
        "sample peaks must remain below full scale"
    );
    let intersample_report = analyzer.analyze(&intersample_mono, &intersample_mono, 120.0);
    assert_eq!(intersample_report.clipping_samples_count, 0);
    assert!(
        intersample_report.true_peak_dbtp > MAX_TRUE_PEAK_DBTP,
        "expected true_peak_dbtp > 0.0 dBTP, got {}",
        intersample_report.true_peak_dbtp
    );
    assert!(!intersample_report.all_checks_passed);
    assert_eq!(intersample_report.verdict(), VERDICT_ATTENTION);
}

#[test]
fn spectral_tonal_balance_gates_out_quiet_intro_outro_masking() {
    const SR_HZ: f32 = 48_000.0;
    const DURATION_SECS: usize = 10;
    const QUIET_END_SAMPLE: usize = 3 * 48_000;
    const LOUD_END_SAMPLE: usize = 6 * 48_000;
    const QUIET_AMP: f32 = 0.11; // ~-19 dBFS (quiet intro/outro shimmer)
    const LOUD_AMP: f32 = 0.70; // ~-3 dBFS (loud muffled drop)
    const TONE_LOW_HZ: f64 = 520.0;
    const TONE_MID_HZ: f64 = 980.0;
    const TONE_AIR_HZ: f64 = 15_500.0;

    let n = DURATION_SECS * SR_HZ as usize;
    let mut left = Vec::with_capacity(n);
    let mut right = Vec::with_capacity(n);
    for i in 0..n {
        let t = (i as f64) / f64::from(SR_HZ);
        let (sl, sr) = if (QUIET_END_SAMPLE..LOUD_END_SAMPLE).contains(&i) {
            // Loud drop (-3 dB): 520 Hz + 980 Hz saw-like body with zero air (> 1 kHz absent).
            let lo = (core::f64::consts::TAU * TONE_LOW_HZ * t).sin();
            let mid = 0.7 * (core::f64::consts::TAU * TONE_MID_HZ * t).sin();
            (
                LOUD_AMP * (lo + 0.6 * mid) as f32,
                LOUD_AMP * (lo - 0.6 * mid) as f32,
            )
        } else {
            // Quiet airy ambient intro/outro (-19 dB): strong 16 kHz shimmer + soft 1 kHz body.
            let shimmer = (core::f64::consts::TAU * TONE_AIR_HZ * t).sin();
            let body = 0.25 * (core::f64::consts::TAU * TONE_MID_HZ * t).sin();
            (
                QUIET_AMP * (shimmer + body) as f32,
                QUIET_AMP * (-shimmer + body) as f32,
            )
        };
        left.push(sl);
        right.push(sr);
    }

    let report = AudioAnalyzer::new(SR_HZ).analyze(&left, &right, 128.0);
    assert!(
        report.tonal.issues.contains(&TonalIssue::Dull),
        "loud airless drop must be flagged Dull without quiet intro masking: {:?}",
        report.tonal
    );
    assert!(
        report.tonal.issues.contains(&TonalIssue::NoAir),
        "loud airless drop must be flagged NoAir without quiet intro masking: {:?}",
        report.tonal
    );
}
