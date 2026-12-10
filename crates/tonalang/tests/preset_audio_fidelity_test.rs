//! M14.3 End-to-End Verification: Canonical `SPEC.md` Syntax, `tona_fmt` Idempotence,
//! Zero Diagnostics, Mix Linter Cleanliness, Studio-Grade Audio Fidelity, and 100/100
//! Multi-Device Translation Across All 13 Built-In Studio Presets.

use tonalang::{
    analysis::AudioAnalyzer, compile, format_script, presets::get_presets, runtime::AudioRuntime,
};

const SAMPLE_RATE: f32 = 44_100.0;
const RENDER_DURATION_SECS: f32 = 8.0;
const MIN_MACROS_PER_PRESET: usize = 2;
const DROP_WINDOW_BEATS: f64 = 16.0;
const DROP_WARM_TAIL_BEATS: f64 = 4.0;
const DEFAULT_DROP_START_BEAT: f64 = 32.0;
const EXTENDED_INTRO_DROP_START_BEAT: f64 = 64.0;
const MAX_MONO_SAMPLE_JUMP: f32 = 0.55;
const MAX_EUCLIDEAN_LR_PEAK_DIFF_DB: f32 = 0.8;
const AMBIENT_MIN_LUFS: f32 = -18.5;
const AMBIENT_MAX_LUFS: f32 = -15.5;
const AMBIENT_MIN_CREST_DB: f32 = 13.0;

fn max_mono_step_jump(left: &[f32], right: &[f32]) -> f32 {
    let n = left.len().min(right.len());
    let mut max_jump = 0.0_f32;
    for i in 1..n {
        let prev = f32::midpoint(left[i - 1], right[i - 1]);
        let cur = f32::midpoint(left[i], right[i]);
        max_jump = max_jump.max((cur - prev).abs());
    }
    max_jump
}

#[derive(Debug, Clone, Copy)]
struct BiquadFilter {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
}

impl BiquadFilter {
    fn highpass(freq_hz: f64, q: f64, sample_rate: f64) -> Self {
        let w0 = 2.0 * core::f64::consts::PI * (freq_hz / sample_rate);
        let cos_w0 = w0.cos();
        let alpha = w0.sin() / (2.0 * q);
        let a0 = 1.0 + alpha;
        Self {
            b0: f64::midpoint(1.0, cos_w0) / a0,
            b1: (-(1.0 + cos_w0)) / a0,
            b2: f64::midpoint(1.0, cos_w0) / a0,
            a1: (-2.0 * cos_w0) / a0,
            a2: (1.0 - alpha) / a0,
        }
    }

    fn lowpass(freq_hz: f64, q: f64, sample_rate: f64) -> Self {
        let w0 = 2.0 * core::f64::consts::PI * (freq_hz / sample_rate);
        let cos_w0 = w0.cos();
        let alpha = w0.sin() / (2.0 * q);
        let a0 = 1.0 + alpha;
        Self {
            b0: ((1.0 - cos_w0) * 0.5) / a0,
            b1: (1.0 - cos_w0) / a0,
            b2: ((1.0 - cos_w0) * 0.5) / a0,
            a1: (-2.0 * cos_w0) / a0,
            a2: (1.0 - alpha) / a0,
        }
    }

    fn peaking(freq_hz: f64, gain_db: f64, q: f64, sample_rate: f64) -> Self {
        let w0 = 2.0 * core::f64::consts::PI * (freq_hz / sample_rate);
        let cos_w0 = w0.cos();
        let amp = 10.0_f64.powf(gain_db / 40.0);
        let alpha = w0.sin() / (2.0 * q);
        let a0 = 1.0 + alpha / amp;
        Self {
            b0: (1.0 + alpha * amp) / a0,
            b1: (-2.0 * cos_w0) / a0,
            b2: (1.0 - alpha * amp) / a0,
            a1: (-2.0 * cos_w0) / a0,
            a2: (1.0 - alpha / amp) / a0,
        }
    }

    fn highshelf(freq_hz: f64, gain_db: f64, sample_rate: f64) -> Self {
        let w0 = 2.0 * core::f64::consts::PI * (freq_hz / sample_rate);
        let cos_w0 = w0.cos();
        let amp = 10.0_f64.powf(gain_db / 40.0);
        let alpha = (w0.sin() * 0.5) * core::f64::consts::SQRT_2;
        let two_sqrt_a_alpha = 2.0 * amp.sqrt() * alpha;
        let a0 = (amp + 1.0) - (amp - 1.0) * cos_w0 + two_sqrt_a_alpha;
        Self {
            b0: (amp * ((amp + 1.0) + (amp - 1.0) * cos_w0 + two_sqrt_a_alpha)) / a0,
            b1: (-2.0 * amp * ((amp - 1.0) + (amp + 1.0) * cos_w0)) / a0,
            b2: (amp * ((amp + 1.0) + (amp - 1.0) * cos_w0 - two_sqrt_a_alpha)) / a0,
            a1: (2.0 * ((amp - 1.0) - (amp + 1.0) * cos_w0)) / a0,
            a2: ((amp + 1.0) - (amp - 1.0) * cos_w0 - two_sqrt_a_alpha) / a0,
        }
    }
}

fn apply_biquad_cascade(samples: &[f64], biquads: &[BiquadFilter]) -> Vec<f64> {
    let mut current = samples.to_vec();
    for bq in biquads {
        let mut out = vec![0.0_f64; current.len()];
        let mut d1 = 0.0_f64;
        let mut d2 = 0.0_f64;
        for (idx, &x) in current.iter().enumerate() {
            let y = bq.b0 * x + d1;
            d1 = bq.b1 * x - bq.a1 * y + d2;
            d2 = bq.b2 * x - bq.a2 * y;
            out[idx] = y;
        }
        current = out;
    }
    current
}

fn rms_f64(samples: &[f64]) -> f64 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum_sq: f64 = samples.iter().map(|s| s * s).sum();
    (sum_sq / (samples.len() as f64)).sqrt()
}

fn to_dbfs(mag: f64) -> f64 {
    if mag <= 1e-12 {
        -120.0
    } else {
        20.0 * mag.log10()
    }
}

fn gated_programme_power(mono: &[f64], sample_rate: f64) -> f64 {
    let window = ((sample_rate * 0.4) as usize).max(1);
    let abs_gate = 10.0_f64.powf(-70.0 / 10.0);
    let mut above_abs = Vec::new();
    for chunk in mono.chunks(window) {
        let p = chunk.iter().map(|s| s * s).sum::<f64>() / (chunk.len() as f64);
        if p > abs_gate {
            above_abs.push(p);
        }
    }
    if above_abs.is_empty() {
        return 0.0;
    }
    let mean_abs = above_abs.iter().sum::<f64>() / (above_abs.len() as f64);
    let rel_gate = mean_abs * 10.0_f64.powf(-10.0 / 10.0);
    let gated: Vec<f64> = above_abs.into_iter().filter(|&p| p > rel_gate).collect();
    if gated.is_empty() {
        0.0
    } else {
        gated.iter().sum::<f64>() / (gated.len() as f64)
    }
}

fn power_to_lufs(mean_power: f64) -> f64 {
    if mean_power <= 1e-12 {
        -120.0
    } else {
        -0.691 + 10.0 * mean_power.log10()
    }
}

fn measure_band_energy(mono: &[f64], low_hz: f64, high_hz: f64, sample_rate: f64) -> f64 {
    if mono.len() < 64 || low_hz >= high_hz {
        return 0.0;
    }
    let q1 = 0.541_196_10;
    let q2 = 1.306_562_96;
    let biquads = [
        BiquadFilter::highpass(low_hz, q1, sample_rate),
        BiquadFilter::highpass(low_hz, q2, sample_rate),
        BiquadFilter::lowpass(high_hz, q1, sample_rate),
        BiquadFilter::lowpass(high_hz, q2, sample_rate),
    ];
    let filtered = apply_biquad_cascade(mono, &biquads);
    filtered.iter().map(|s| s * s).sum::<f64>() / (filtered.len() as f64)
}

#[derive(Debug, Clone)]
struct MultiDeviceTranslation {
    overall_score: u32,
    missing_fundamental_ratio: f64,
    laptop_harshness_index: f64,
    mono_loss_db: f64,
    findings: Vec<String>,
}

fn evaluate_multi_device_translation(
    left: &[f32],
    right: &[f32],
    sample_rate: f32,
    studio_lufs: f32,
) -> MultiDeviceTranslation {
    let sr = f64::from(sample_rate);
    let n = left.len().min(right.len());
    let l_f64: Vec<f64> = left[..n].iter().map(|&s| f64::from(s)).collect();
    let r_f64: Vec<f64> = right[..n].iter().map(|&s| f64::from(s)).collect();
    let mono: Vec<f64> = l_f64
        .iter()
        .zip(&r_f64)
        .map(|(&l, &r)| f64::midpoint(l, r))
        .collect();
    let studio_approx_lufs = power_to_lufs(gated_programme_power(&mono, sr));
    assert!(
        studio_lufs.is_finite(),
        "studio_lufs must be finite: {studio_lufs}"
    );

    let sub_energy = measure_band_energy(&mono, 20.0, 60.0, sr);
    let harm_energy = measure_band_energy(&mono, 100.0, 350.0, sr);
    let fundamental_ratio = if sub_energy <= 1e-9 {
        1.0
    } else {
        harm_energy / sub_energy
    };

    let stereo_rms = f64::midpoint(rms_f64(&l_f64).powi(2), rms_f64(&r_f64).powi(2)).sqrt();
    let mono_rms = rms_f64(&mono);
    let mono_loss_db = if stereo_rms > 0.0 && mono_rms > 0.0 {
        to_dbfs(stereo_rms) - to_dbfs(mono_rms)
    } else {
        0.0
    };

    let q1 = 0.541_196_10;
    let q2 = 1.306_562_96;
    let q_bw2 = core::f64::consts::FRAC_1_SQRT_2;

    let laptop_biquads = [
        BiquadFilter::highpass(180.0, q1, sr),
        BiquadFilter::highpass(180.0, q2, sr),
        BiquadFilter::peaking(3200.0, 3.5, 1.8, sr),
        BiquadFilter::lowpass(13500.0, q_bw2, sr),
    ];
    let phone_biquads = [
        BiquadFilter::highpass(250.0, q1, sr),
        BiquadFilter::highpass(250.0, q2, sr),
        BiquadFilter::peaking(2600.0, 4.5, 2.2, sr),
        BiquadFilter::lowpass(11500.0, q_bw2, sr),
    ];
    let earbud_biquads = [
        BiquadFilter::highpass(45.0, q_bw2, sr),
        BiquadFilter::peaking(350.0, -1.5, 1.0, sr),
        BiquadFilter::highshelf(8000.0, 2.2, sr),
    ];

    let mut penalty: u32 = 0;
    let mut findings = Vec::new();

    if fundamental_ratio < 0.22 {
        penalty += 25;
        findings.push(format!(
            "Critical missing fundamental ratio: {fundamental_ratio:.3} < 0.22"
        ));
    } else if fundamental_ratio < 0.30 {
        penalty += 10;
        findings.push(format!(
            "Weak missing fundamental ratio: {fundamental_ratio:.3} < 0.30"
        ));
    }

    if mono_loss_db > 1.50 {
        penalty += 15;
        findings.push(format!(
            "High mono compatibility loss: {mono_loss_db:.2} dB"
        ));
    }

    let mut laptop_harshness = 0.0;
    for (dev_name, is_small, biquads) in [
        ("Studio", false, &[][..]),
        ("Laptop", true, &laptop_biquads[..]),
        ("Phone", true, &phone_biquads[..]),
        ("Earbuds", false, &earbud_biquads[..]),
    ] {
        let sim_l = apply_biquad_cascade(&l_f64, biquads);
        let sim_r = apply_biquad_cascade(&r_f64, biquads);
        let sim_mono: Vec<f64> = sim_l
            .iter()
            .zip(&sim_r)
            .map(|(&l, &r)| f64::midpoint(l, r))
            .collect();
        let dev_lufs = power_to_lufs(gated_programme_power(&sim_mono, sr));
        let level_loss = if studio_approx_lufs > -100.0 && dev_lufs > -100.0 {
            studio_approx_lufs - dev_lufs
        } else {
            0.0
        };
        let peak = sim_l
            .iter()
            .chain(&sim_r)
            .map(|s| s.abs())
            .fold(0.0_f64, f64::max);
        let gated_rms = gated_programme_power(&sim_mono, sr).sqrt();
        let crest_db = if peak > 0.0 && gated_rms > 0.0 {
            to_dbfs(peak) - to_dbfs(gated_rms)
        } else {
            0.0
        };
        let harsh_e = measure_band_energy(&sim_mono, 2500.0, 5500.0, sr);
        let body_e = measure_band_energy(&sim_mono, 150.0, 800.0, sr);
        let harshness = if body_e > 1e-9 { harsh_e / body_e } else { 0.0 };
        if dev_name == "Laptop" {
            laptop_harshness = harshness;
            if harshness > 1.80 {
                penalty += 20;
                findings.push(format!("Laptop harshness index {harshness:.2} > 1.80"));
            }
        }
        if harshness > 1.80 {
            penalty += 20;
            findings.push(format!("{dev_name}: TINNY / HARSH ({harshness:.2})"));
        } else if level_loss > 6.50 {
            penalty += 15;
            findings.push(format!(
                "{dev_name}: SEVERE LEVEL DROP ({level_loss:.2} dB)"
            ));
        } else if crest_db < 4.0 {
            penalty += 10;
            findings.push(format!(
                "{dev_name}: SQUASHED DYNAMICS (crest {crest_db:.2} dB)"
            ));
        } else if is_small && crest_db > 18.0 {
            penalty += 10;
            findings.push(format!(
                "{dev_name}: PEAKY TRANSIENTS (crest {crest_db:.2} dB)"
            ));
        }
    }

    MultiDeviceTranslation {
        overall_score: 100_u32.saturating_sub(penalty),
        missing_fundamental_ratio: fundamental_ratio,
        laptop_harshness_index: laptop_harshness,
        mono_loss_db,
        findings,
    }
}

#[test]
fn test_all_13_presets_canonical_spec_syntax_and_studio_grade_audio_fidelity() {
    const LOFI_VAPORWAVE_PRESET_ID: &str = "neon_arcade_1994_vaporwave";
    let presets = get_presets();
    assert_eq!(presets.len(), 14, "Expected all 14 built-in studio presets");

    let analyzer = AudioAnalyzer::new(SAMPLE_RATE);
    let mut failures = Vec::new();

    for p in &presets {
        let code = &p.code;

        // 1. Zero legacy `{` config-block constructors or Appendix B declaration prefixes
        assert!(
            !code.contains("Drum {")
                && !code.contains("PolySynth {")
                && !code.contains("let ")
                && !code.contains("const ")
                && !code.contains("synth ")
                && !code.contains("effect ")
                && !code.contains("section \""),
            "Preset '{}' contains legacy Appendix B syntax (let/const/synth/effect/section/curly-constructor)",
            p.id
        );

        // 2. Canonical formatting idempotence: format_script(&p.code) == p.code
        let formatted = format_script(code);
        assert_eq!(
            formatted, *code,
            "Preset '{}' is not canonically formatted according to tona_fmt (format_script)",
            p.id
        );

        // 3. Zero compile diagnostics (including zero warnings) and zero mix topology lint findings
        let compiled = compile(code);
        assert!(
            compiled.diagnostics.is_empty(),
            "Preset '{}' produced compile diagnostics: {:?}",
            p.id,
            compiled.diagnostics
        );
        let Some(graph) = compiled.graph else {
            panic!("Preset '{}' failed to produce a CompiledGraph", p.id);
        };
        let lint_findings = analyzer.lint_graph(&graph);
        assert!(
            lint_findings.is_empty(),
            "Preset '{}' produced mix topology lint findings: {:?}",
            p.id,
            lint_findings
        );
        let budget_warnings = AudioAnalyzer::lint_processing_budget(&graph);
        assert!(
            budget_warnings.is_empty(),
            "Preset '{}' produced W012-W015 processing-budget warnings: {:?}",
            p.id,
            budget_warnings
        );
        let macro_bindings = graph.macro_bindings();
        assert!(
            macro_bindings.len() >= MIN_MACROS_PER_PRESET && code.contains("\nmacro "),
            "Preset '{}' must declare >= {MIN_MACROS_PER_PRESET} live performance macros, got {}",
            p.id,
            macro_bindings.len()
        );

        // 4. Offline render achieves PASSED (Studio Grade) and 100/100 multi-device translation
        let bpm = graph.bpm;
        let mut rt = AudioRuntime::new(SAMPLE_RATE);
        rt.load_graph(graph, false);
        let (left, right) = rt.render_offline(RENDER_DURATION_SECS);
        let report = analyzer.analyze(&left, &right, bpm);
        let intro_max_jump = max_mono_step_jump(&left, &right);

        let is_lofi_vaporwave = p.id == LOFI_VAPORWAVE_PRESET_ID;
        let intro_verdict_ok = if is_lofi_vaporwave {
            report.verdict().starts_with("PASSED")
                && report.diagnostics.iter().all(|d| {
                    d.starts_with("PASS:")
                        || d.starts_with("TONAL: dull")
                        || d.starts_with("TONAL: no_air")
                })
        } else {
            report.verdict() == "PASSED (Studio Grade)"
        };
        if !intro_verdict_ok {
            failures.push(format!(
                "Preset '{}' verdict '{}' failed quality gate: {:?}",
                p.id,
                report.verdict(),
                report.diagnostics
            ));
        }
        if report.clipping_samples_count != 0 {
            failures.push(format!(
                "Preset '{}' clipped ({})",
                p.id, report.clipping_samples_count
            ));
        }
        if report.nan_inf_count != 0 {
            failures.push(format!(
                "Preset '{}' had NaN/Inf ({})",
                p.id, report.nan_inf_count
            ));
        }
        if report.discontinuities_count != 0 || intro_max_jump > MAX_MONO_SAMPLE_JUMP {
            failures.push(format!(
                "Preset '{}' intro had discontinuities ({}, max_jump={intro_max_jump:.4})",
                p.id, report.discontinuities_count
            ));
        }
        if !(report.true_peak_db_l <= -1.0 && report.true_peak_db_r <= -1.0) {
            failures.push(format!(
                "Preset '{}' true peak (L={:.2}, R={:.2}) exceeded -1.0 dBTP",
                p.id, report.true_peak_db_l, report.true_peak_db_r
            ));
        }
        if report.stereo_width < 0.25 {
            failures.push(format!(
                "Preset '{}' stereo_width {:.2} < 0.25",
                p.id, report.stereo_width
            ));
        }

        let translation =
            evaluate_multi_device_translation(&left, &right, SAMPLE_RATE, report.integrated_lufs);
        if translation.overall_score != 100 {
            failures.push(format!(
                "Preset '{}' multi-device translation score {} != 100 (ratio={:.3}, harshness={:.2}, mono_loss={:.2}): {:?}",
                p.id,
                translation.overall_score,
                translation.missing_fundamental_ratio,
                translation.laptop_harshness_index,
                translation.mono_loss_db,
                translation.findings
            ));
        }

        // 5. Main-drop window (`render_offline_window`) also passes Studio Grade with zero discontinuities
        let drop_start = if p.id == "titan_protocol" {
            EXTENDED_INTRO_DROP_START_BEAT
        } else {
            DEFAULT_DROP_START_BEAT
        };
        let (drop_left, drop_right) = rt.render_offline_window(
            drop_start,
            drop_start + DROP_WINDOW_BEATS,
            DROP_WARM_TAIL_BEATS,
        );
        let drop_report = analyzer.analyze(&drop_left, &drop_right, bpm);
        let drop_max_jump = max_mono_step_jump(&drop_left, &drop_right);
        let drop_verdict_ok = if is_lofi_vaporwave {
            drop_report.verdict().starts_with("PASSED")
                && drop_report.diagnostics.iter().all(|d| {
                    d.starts_with("PASS:")
                        || d.starts_with("TONAL: dull")
                        || d.starts_with("TONAL: no_air")
                })
        } else {
            drop_report.verdict() == "PASSED (Studio Grade)"
        };
        if !drop_verdict_ok {
            failures.push(format!(
                "Preset '{}' drop verdict '{}' failed quality gate: {:?}",
                p.id,
                drop_report.verdict(),
                drop_report.diagnostics
            ));
        }
        if drop_report.discontinuities_count != 0
            || drop_report.clipping_samples_count != 0
            || drop_report.nan_inf_count != 0
            || drop_max_jump > MAX_MONO_SAMPLE_JUMP
        {
            failures.push(format!(
                "Preset '{}' drop had artifacts (disc={}, clip={}, nan={}, max_jump={drop_max_jump:.4})",
                p.id,
                drop_report.discontinuities_count,
                drop_report.clipping_samples_count,
                drop_report.nan_inf_count
            ));
        }
        if !(drop_report.true_peak_db_l <= -1.0 && drop_report.true_peak_db_r <= -1.0) {
            failures.push(format!(
                "Preset '{}' drop true peak (L={:.2}, R={:.2}) exceeded -1.0 dBTP",
                p.id, drop_report.true_peak_db_l, drop_report.true_peak_db_r
            ));
        }
        if p.id == "euclidean_techno_generator"
            && ((report.true_peak_db_l - report.true_peak_db_r).abs()
                >= MAX_EUCLIDEAN_LR_PEAK_DIFF_DB
                || (drop_report.true_peak_db_l - drop_report.true_peak_db_r).abs()
                    >= MAX_EUCLIDEAN_LR_PEAK_DIFF_DB)
        {
            failures.push(format!(
                "Preset 'euclidean_techno_generator' L/R true peak imbalance exceeded {MAX_EUCLIDEAN_LR_PEAK_DIFF_DB} dB (intro L={:.2}/R={:.2}, drop L={:.2}/R={:.2})",
                report.true_peak_db_l,
                report.true_peak_db_r,
                drop_report.true_peak_db_l,
                drop_report.true_peak_db_r
            ));
        }
        if p.id == "ambient_lydian_drift"
            && (!(AMBIENT_MIN_LUFS..=AMBIENT_MAX_LUFS).contains(&drop_report.integrated_lufs)
                || drop_report.crest_factor_db <= AMBIENT_MIN_CREST_DB)
        {
            failures.push(format!(
                "Preset 'ambient_lydian_drift' dynamics out of range: lufs={:.2} (expected [{AMBIENT_MIN_LUFS}, {AMBIENT_MAX_LUFS}]), crest={:.2} dB",
                drop_report.integrated_lufs, drop_report.crest_factor_db
            ));
        }
    }
    assert_eq!(
        failures,
        Vec::<String>::new(),
        "One or more presets failed Studio Grade / 100-score translation checks"
    );
}
