use super::*;

#[test]
fn test_ml87_stdlib_catalog_calibrated_loudness_headroom_corr_and_zero_lints() {
    let all_entries = catalog();
    let instruments: Vec<_> = all_entries
        .iter()
        .filter(|e| e.kind == StdlibEntryKind::Instrument)
        .collect();
    assert!(instruments.len() >= MIN_STDLIB_INSTRUMENTS);

    let mut failures = Vec::new();
    let mut min_rms_dbfs = f32::INFINITY;
    let mut max_rms_dbfs = f32::NEG_INFINITY;
    for entry in &instruments {
        let rms_dbfs = audit_single_instrument_entry(entry, &mut failures);
        min_rms_dbfs = min_rms_dbfs.min(rms_dbfs);
        max_rms_dbfs = max_rms_dbfs.max(rms_dbfs);
    }
    println!(
        "ML87_SUMMARY | instruments={} | min_rms_dbfs={:+.2} | max_rms_dbfs={:+.2}",
        instruments.len(),
        min_rms_dbfs,
        max_rms_dbfs
    );
    assert!(
        failures.is_empty(),
        "Stdlib instrument calibration failures ({}):\n{}",
        failures.len(),
        failures.join("\n")
    );

    for entry in all_entries
        .iter()
        .filter(|e| e.kind == StdlibEntryKind::Kit && e.group == StdlibGroup::Drums)
    {
        let script = format!(
            r#"bpm: 120
kit: #{}
#audition 1bar {{
    {DRUM_PATTERN}
}}
"#,
            entry.name
        );
        assert_clean_kit_or_fx(entry, &script);
    }
    for entry in all_entries
        .iter()
        .filter(|e| e.kind == StdlibEntryKind::Kit && e.group == StdlibGroup::Kits)
    {
        let script = format!(
            r#"bpm: 120
kit: #{}
#audition 1bar {{
    kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
}}
"#,
            entry.name
        );
        assert_clean_kit_or_fx(entry, &script);
    }
    for entry in all_entries
        .iter()
        .filter(|e| e.kind == StdlibEntryKind::FxChain)
    {
        let script = format!(
            r#"bpm: 120
inst = GrandPiano
inst.{}()
#audition 2bars {{
    {INSTRUMENT_PHRASE}
}}
"#,
            entry.name
        );
        assert_clean_kit_or_fx(entry, &script);
    }
}

#[must_use]
fn goertzel_power(samples: &[f32], target_hz: f64) -> f64 {
    if samples.is_empty() {
        return 0.0;
    }
    let n = samples.len() as f64;
    let omega = core::f64::consts::TAU * target_hz / f64::from(SAMPLE_RATE);
    let coeff = GOERTZEL_COEFF_SCALE * omega.cos();
    let mut s_prev = 0.0_f64;
    let mut s_prev2 = 0.0_f64;
    for &x in samples {
        let s = f64::from(x) + coeff * s_prev - s_prev2;
        s_prev2 = s_prev;
        s_prev = s;
    }
    ((s_prev2 * s_prev2 + s_prev * s_prev - coeff * s_prev * s_prev2) / (n * n)).max(EPS_POW_F64)
}

#[must_use]
fn stereo_side_mid_and_corr(left: &[f32], right: &[f32]) -> (f64, f64) {
    let mut mid_sq = 0.0_f64;
    let mut side_sq = 0.0_f64;
    let mut l_sq = 0.0_f64;
    let mut r_sq = 0.0_f64;
    let mut dot = 0.0_f64;
    for (&l, &r) in left.iter().zip(right) {
        let lf = f64::from(l);
        let rf = f64::from(r);
        let mid = f64::midpoint(lf, rf);
        let side = SIDE_HALF_SCALE * (lf - rf);
        mid_sq += mid * mid;
        side_sq += side * side;
        l_sq += lf * lf;
        r_sq += rf * rf;
        dot += lf * rf;
    }
    let side_mid = (side_sq / mid_sq.max(EPS_POW_F64)).sqrt();
    let corr = dot / (l_sq * r_sq).sqrt().max(EPS_POW_F64);
    (side_mid, corr)
}

fn render_raw_snippet(script: &str, secs: f32) -> (Vec<f32>, Vec<f32>) {
    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Probe script emitted diagnostics:\n{script}\n{:?}",
        res.diagnostics
    );
    let graph = res
        .graph
        .unwrap_or_else(|| panic!("Probe produced no graph"));
    let mut rt = AudioRuntime::new(SAMPLE_RATE);
    rt.load_graph(graph, false);
    rt.set_subsystem_mask(audio_engine::RenderSubsystemMask::HEADLESS_AUDIO_ONLY);
    rt.render_offline(secs)
}

fn assert_flute_and_ensemble_realism() {
    let flute_src = r#"mastering: #raw
automix: false
bpm: 120
f = Flute
#s 1bar {
    f [C5:1bar]
}
"#;
    let (fl_l, fl_r) = render_raw_snippet(flute_src, TIMBRAL_RENDER_SECONDS);
    let steady = &fl_l[(FLUTE_STEADY_START_SEC * SAMPLE_RATE) as usize
        ..(FLUTE_STEADY_END_SEC * SAMPLE_RATE) as usize];
    let fund_power = goertzel_power(steady, FLUTE_C5_HZ) + goertzel_power(steady, FLUTE_H2_HZ);
    let upper_buzz_power: f64 = (FLUTE_BUZZ_MIN_HARMONIC..=FLUTE_BUZZ_MAX_HARMONIC)
        .map(|k| goertzel_power(steady, FLUTE_C5_HZ * f64::from(k)))
        .sum();
    let fund_over_buzz_db =
        POW_DB_SCALE_F64 * (fund_power / upper_buzz_power.max(EPS_POW_F64)).log10();
    let fl_rep = AudioAnalyzer::analyze_samples(&fl_l, &fl_r, SAMPLE_RATE, DEFAULT_BPM);
    assert!(
        fund_over_buzz_db >= MIN_FLUTE_FUND_OVER_BUZZ_DB,
        "Flute C5 fundamental+H2 should dominate upper buzz harmonics by >= {MIN_FLUTE_FUND_OVER_BUZZ_DB} dB, got {fund_over_buzz_db:.2} dB"
    );
    assert!(
        f64::from(fl_rep.spectral_centroid_hz) <= MAX_FLUTE_CENTROID_HZ,
        "Flute C5 spectral centroid should remain <= {MAX_FLUTE_CENTROID_HZ} Hz, got {:.1} Hz",
        fl_rep.spectral_centroid_hz
    );

    for preset in ["StringMachine", "PhaserStringEnsemble"] {
        let src = format!(
            r#"mastering: #raw
automix: false
bpm: 120
p = {preset}
#s 1bar {{
    p [<C4 G4 E5>:1bar]
}}
"#
        );
        let (l, r) = render_raw_snippet(&src, TIMBRAL_RENDER_SECONDS);
        let i0 = (ENSEMBLE_WINDOW_START_SEC * SAMPLE_RATE) as usize;
        let i1 = (ENSEMBLE_WINDOW_END_SEC * SAMPLE_RATE) as usize;
        let (side_mid, corr) = stereo_side_mid_and_corr(&l[i0..i1], &r[i0..i1]);
        assert!(
            side_mid >= MIN_ENSEMBLE_SIDE_MID_RATIO && corr >= MIN_ENSEMBLE_CORRELATION,
            "{preset} must exhibit wide 3-phase BBD stereo width (Side/Mid={side_mid:.3}) and mono safety (corr={corr:.3})"
        );
    }
}

fn assert_brass_bloom_and_drum_drift_realism() {
    for preset in ["SynthBrass", "ExpressiveBrassLead"] {
        let soft_src = format!(
            r#"mastering: #raw
automix: false
bpm: 120
b = {preset}
#s 1bar {{
    b [<C4 G4 E5>@0.28:1bar]
}}
"#
        );
        let loud_src = format!(
            r#"mastering: #raw
automix: false
bpm: 120
b = {preset}
#s 1bar {{
    b [<C4 G4 E5>@0.95:1bar]
}}
"#
        );
        let (sl, sr) = render_raw_snippet(&soft_src, TIMBRAL_RENDER_SECONDS);
        let (ll, lr) = render_raw_snippet(&loud_src, TIMBRAL_RENDER_SECONDS);
        let soft_rep = AudioAnalyzer::analyze_samples(&sl, &sr, SAMPLE_RATE, DEFAULT_BPM);
        let loud_rep = AudioAnalyzer::analyze_samples(&ll, &lr, SAMPLE_RATE, DEFAULT_BPM);
        let centroid_lift =
            f64::from(loud_rep.spectral_centroid_hz - soft_rep.spectral_centroid_hz);
        let (side_mid, corr) = stereo_side_mid_and_corr(&ll, &lr);
        assert!(
            centroid_lift >= MIN_BRASS_VEL_CENTROID_LIFT_HZ,
            "{preset} velocity bloom lift {centroid_lift:.1} Hz < {MIN_BRASS_VEL_CENTROID_LIFT_HZ} Hz"
        );
        assert!(
            side_mid >= MIN_BRASS_SIDE_MID_RATIO && corr >= MIN_BRASS_CORRELATION,
            "{preset} stereo width/mono safety failed: Side/Mid={side_mid:.3}, corr={corr:.3}"
        );
    }

    for kit_name in [
        "club_drum_kit",
        "dusty_kit",
        "vintage_rhythm_box",
        "studio_kit",
    ] {
        let src = format!(
            r#"mastering: #raw
automix: false
bpm: 120
kit: #{kit_name}
#s 1bar {{
    hat_c [X X X X  X X X X  _ _ _ _  _ _ _ _]
}}
"#
        );
        let (l, r) = render_raw_snippet(&src, DRUM_DRIFT_RENDER_SECONDS);
        let peak = l.iter().chain(&r).fold(0.0_f32, |a, s| a.max(s.abs()));
        assert!(
            peak < MAX_INSTRUMENT_PEAK,
            "Kit `{kit_name}` peaked at {peak:.3}"
        );

        let hit_frames = (SIXTEENTH_SECONDS_AT_120_BPM * SAMPLE_RATE) as usize;
        let window_frames = (hit_frames * HIT_WINDOW_NUM) / HIT_WINDOW_DEN;
        let mut hit_slices: Vec<&[f32]> = Vec::with_capacity(DRIFT_HIT_COUNT);
        let mut hit_rms_db: Vec<f64> = Vec::with_capacity(DRIFT_HIT_COUNT);
        for idx in 0..DRIFT_HIT_COUNT {
            let s0 = idx * hit_frames;
            let slice = &l[s0..s0 + window_frames];
            let rms = f64::from(channel_rms(slice));
            assert!(
                rms > f64::from(MIN_AUDIBLE_RMS),
                "Kit `{kit_name}` hit {idx} inaudible"
            );
            hit_slices.push(slice);
            hit_rms_db.push(AMP_DB_SCALE_F64 * rms.log10());
        }
        let non_identical_pairs = hit_slices
            .windows(2)
            .filter(|pair| {
                pair[0]
                    .iter()
                    .zip(pair[1])
                    .map(|(&a, &b)| (a - b).abs())
                    .fold(0.0_f32, f32::max)
                    > MIN_DRIFT_HIT_DIFF
            })
            .count();
        let min_hit_db = hit_rms_db.iter().copied().fold(f64::INFINITY, f64::min);
        let max_hit_db = hit_rms_db.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        assert!(non_identical_pairs >= DRIFT_HIT_COUNT - 1);
        assert!(max_hit_db - min_hit_db <= MAX_DRIFT_HIT_RMS_SPREAD_DB);
    }
}

#[test]
fn test_ml87_timbral_and_dsp_realism_probes() {
    assert_flute_and_ensemble_realism();
    assert_brass_bloom_and_drum_drift_realism();
}

const CLASSIC_SYNTH_EXAMPLES: [&str; 7] = [
    "examples/copper_kettle_pluck_parade.tona",
    "examples/quasar_fanfare_cosmic_synth.tona",
    "examples/baroque_nebula_space_synth.tona",
    "examples/solar_shuffle_space_synth.tona",
    "examples/tidal_sequence_space_synth.tona",
    "examples/first_light_processional.tona",
    "examples/marina_afterglow_synth_ballad.tona",
];
const MAX_EXAMPLE_LINES: usize = 1_198;
const LIMITER_PROBE_BEATS: f64 = 16.0;
const MAX_MASTER_LIMITER_LOAD_DB: f64 = 3.0;
const SOLAR_SHUFFLE_REL_PATH: &str = "examples/solar_shuffle_space_synth.tona";
const SOLAR_SHUFFLE_WIND_GUST: &str = "wnd_gust = [C4@0.48 ~ * 59";
const SOLAR_SHUFFLE_TRIPLET_GRID: &str = "/ 8t";

#[test]
fn test_ml87_classic_synth_corpus_zero_budget_lints_clean_limiter_and_wind_intro() {
    let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("workspace root")
        .to_path_buf();
    let analyzer = AudioAnalyzer::new(SAMPLE_RATE);

    for rel in CLASSIC_SYNTH_EXAMPLES {
        let path = repo_root.join(rel);
        let src = fs::read_to_string(&path).expect("read classic synth example");
        let line_count = src.lines().count();
        assert!(
            line_count <= MAX_EXAMPLE_LINES,
            "{rel} exceeds line cap: {line_count} > {MAX_EXAMPLE_LINES}"
        );
        let formatted = format_script(&src);
        assert_eq!(
            formatted, src,
            "{rel} is not canonical under `tona-fmt --check`"
        );
        if rel == SOLAR_SHUFFLE_REL_PATH {
            assert!(
                src.contains(SOLAR_SHUFFLE_WIND_GUST) && src.contains(SOLAR_SHUFFLE_TRIPLET_GRID),
                "{rel} must preserve sustained single-note sea-wind intro (`{SOLAR_SHUFFLE_WIND_GUST}`) and `{SOLAR_SHUFFLE_TRIPLET_GRID}` triplet groove"
            );
        }

        let compiled = compile_file(&path);
        assert!(
            compiled.diagnostics.is_empty(),
            "{rel} emitted compiler diagnostics: {:?}",
            compiled.diagnostics
        );
        let graph = compiled.graph.expect("compiled graph");
        let topo_warnings = analyzer.lint_graph(&graph);
        assert!(
            topo_warnings.is_empty(),
            "{rel} emitted graph lint warnings: {topo_warnings:?}"
        );
        let budget_warnings = AudioAnalyzer::lint_processing_budget(&graph);
        assert!(
            budget_warnings.is_empty(),
            "{rel} emitted W012-W015 processing-budget warnings: {budget_warnings:?}"
        );
        let limiter_load_db =
            AudioAnalyzer::measure_limiter_load_db(&graph, LIMITER_PROBE_BEATS, SAMPLE_RATE);
        assert!(
            limiter_load_db < MAX_MASTER_LIMITER_LOAD_DB,
            "{rel} hidden master limiter crunch {limiter_load_db:.2} dB >= {MAX_MASTER_LIMITER_LOAD_DB:.1} dB"
        );
    }
}

const MULTI_ENGINE_CHORD_PRESETS: &[(&str, &str)] = &[
    ("AcousticGuitar", "Waveguide"),
    ("Harp", "Waveguide"),
    ("NylonPluck", "Waveguide"),
    ("Pizzicato", "Waveguide"),
    ("ArchtopJazzGuitar", "Waveguide"),
    ("TonaMallet", "ModalSynth"),
    ("ConcertMarimba", "ModalSynth"),
    ("TubularBells", "ModalSynth"),
    ("KettleDrum", "ModalSynth"),
    ("GlassBowls", "ModalSynth"),
    ("Organ", "Additive"),
    ("CathedralOrgan", "Additive"),
    ("GlassPad", "Wavetable"),
    ("GranularCloudPad", "Granular"),
];
const CHORD_FUNDAMENTALS_HZ: [f64; 4] = [130.8128, 195.9977, 261.6256, 329.6276];
const CHORD_NOISE_REF_HZ: f64 = 174.6141; // F3, clear of C3/G3/C4/E4 and Bell's 1.189*C3 (D#3)
const MIN_CHORD_TONE_OVER_NOISE_DB: f64 = 6.0;

#[test]
fn test_ml97_multi_engine_stdlib_polyphonic_chord_fidelity() {
    for &(preset, engine) in MULTI_ENGINE_CHORD_PRESETS {
        let script = format!(
            r#"mastering: #raw
automix: false
bpm: 120
inst = {preset}
#ch 1bar {{
    inst [<C3 G3 C4 E4>@0.82:1bar]
}}
"#
        );
        let res = compile(&script);
        assert!(
            res.diagnostics.is_empty(),
            "{preset} ({engine}) emitted diagnostics: {:?}",
            res.diagnostics
        );
        let graph = res.graph.expect("compiled graph");
        assert!(
            graph.nodes.values().any(|n| n.module_type.contains(engine)),
            "{preset} expected `{engine}` node in compiled graph"
        );
        let mut rt = AudioRuntime::new(SAMPLE_RATE);
        rt.load_graph(graph, false);
        rt.set_subsystem_mask(audio_engine::RenderSubsystemMask::HEADLESS_AUDIO_ONLY);
        let (left, right) = rt.render_offline(TIMBRAL_RENDER_SECONDS);
        assert!(left.iter().chain(&right).all(|s| s.is_finite()));
        let peak = left
            .iter()
            .chain(&right)
            .fold(0.0_f32, |a, s| a.max(s.abs()));
        assert!(peak < MAX_KIT_FX_PEAK, "{preset} chord peaked at {peak:.3}");
        let (_, corr) = stereo_side_mid_and_corr(&left, &right);
        assert!(
            corr >= f64::from(MIN_NON_BASS_CORRELATION),
            "{preset} ({engine}) chord correlation {corr:.3} < {MIN_NON_BASS_CORRELATION}"
        );
        let win_s = (0.06 * SAMPLE_RATE) as usize;
        let win_e = (1.60 * SAMPLE_RATE) as usize;
        let seg = &left[win_s..win_e];
        let floor = goertzel_power(seg, CHORD_NOISE_REF_HZ);
        for &f_hz in &CHORD_FUNDAMENTALS_HZ {
            let snr_db = POW_DB_SCALE_F64 * (goertzel_power(seg, f_hz) / floor).log10();
            assert!(
                snr_db >= MIN_CHORD_TONE_OVER_NOISE_DB,
                "{preset} ({engine}) missing chord tone {f_hz:.1} Hz: SNR={snr_db:+.1} dB"
            );
        }
    }
}

const CALLER_OVERRIDE_MALLET_CASES: &[(&str, &str)] = &[
    ("TonaMallet(gain: 0.8)", "[<C4 E4 G4 B4>@0.85:1bar]"),
    (
        "ConcertMarimba(gain: 0.98)",
        "[C4@0.88 E4@0.82 G4@0.86 C5@0.9]",
    ),
    ("TubularBells(gain: 0.68)", "[D4@0.86:2 A4@0.82:2]"),
    ("Vibraphone(gain: 0.8)", "[<C4 E4 G4 B4>@0.85:1bar]"),
    ("Marimba(gain: 0.98)", "[C4@0.88 E4@0.82 G4@0.86 C5@0.9]"),
    ("Bell(gain: 0.68)", "[D4@0.86:2 A4@0.82:2]"),
    (
        "GlassPad(release: 850ms, gain: 1.22)",
        "[<C4 G4 B4 D5>@0.8:1bar]",
    ),
];
const MAX_OVERRIDE_LINEAR_PEAK: f32 = 0.88;
const MIN_MALLET_OVERRIDE_CREST_DB: f64 = 10.0;
const MIN_BELL_TIMPANI_DUET_CREST_DB: f64 = 12.0;

#[test]
fn test_ml97_mallet_caller_gain_overrides_and_bell_timpani_duet_headroom() {
    for &(inst_expr, pattern) in CALLER_OVERRIDE_MALLET_CASES {
        let script = format!(
            r#"mastering: #raw
automix: false
bpm: 120
inst = {inst_expr}
#p 1bar {{
    inst {pattern}
}}
"#
        );
        let res = compile(&script);
        assert!(
            res.diagnostics.is_empty(),
            "{inst_expr}: {:?}",
            res.diagnostics
        );
        let mut rt = AudioRuntime::new(SAMPLE_RATE);
        rt.load_graph(res.graph.expect("graph"), false);
        rt.set_subsystem_mask(audio_engine::RenderSubsystemMask::HEADLESS_AUDIO_ONLY);
        let (left, right) = rt.render_offline(TIMBRAL_RENDER_SECONDS);
        let peak = left
            .iter()
            .chain(&right)
            .fold(0.0_f32, |a, s| a.max(s.abs()));
        let rms = f64::from(channel_rms(&left)).max(1.0e-9);
        let crest_db = AMP_DB_SCALE_F64 * (f64::from(peak) / rms).log10();
        assert!(
            peak > 0.05 && peak < MAX_OVERRIDE_LINEAR_PEAK,
            "{inst_expr} peaked at {peak:.3} (expected (0.05, {MAX_OVERRIDE_LINEAR_PEAK}))"
        );
        if !inst_expr.starts_with("GlassPad") {
            assert!(
                crest_db >= MIN_MALLET_OVERRIDE_CREST_DB,
                "{inst_expr} transient crest {crest_db:.2} dB < {MIN_MALLET_OVERRIDE_CREST_DB} dB"
            );
        }
    }

    let duet = "\
mastering: #raw
automix: false
bpm: 108
bell = TubularBells
timp = KettleDrum
#duet 3bars {
    bell [D4@0.85:2 A4@0.8:2 F4@0.84:1bar ~:1bar]
    timp [D2@0.88:2 ~:2 A1@0.86:2 D2@0.82:2 ~:1bar]
}
";
    let res = compile(duet);
    assert!(
        res.diagnostics.is_empty(),
        "duet diagnostics: {:?}",
        res.diagnostics
    );
    let mut rt = AudioRuntime::new(SAMPLE_RATE);
    rt.load_graph(res.graph.expect("duet graph"), false);
    rt.set_subsystem_mask(audio_engine::RenderSubsystemMask::HEADLESS_AUDIO_ONLY);
    let (left, right) = rt.render_offline(6.0);
    let peak = left
        .iter()
        .chain(&right)
        .fold(0.0_f32, |a, s| a.max(s.abs()));
    let rms = f64::midpoint(
        f64::from(channel_rms(&left)).powi(2),
        f64::from(channel_rms(&right)).powi(2),
    )
    .sqrt()
    .max(1.0e-9);
    let crest_db = AMP_DB_SCALE_F64 * (f64::from(peak) / rms).log10();
    assert!(
        peak < MAX_OVERRIDE_LINEAR_PEAK && crest_db >= MIN_BELL_TIMPANI_DUET_CREST_DB,
        "Bell + OrchestralTimpani duet lost headroom: peak={peak:.3}, crest={crest_db:.2} dB"
    );
}
