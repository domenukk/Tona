//! `ML.87` Wave 87A integration suite verifying stdlib preset palette LUFS/RMS calibration,
//! removal of inline brickwall limiter and extreme EQ/enclosure-notch hacks, zero commercial
//! brand tokens, `ML.84`–`ML.85` DSP adoption (`Reverb` `#plate`/`#hall` + `decay: Xs` +
//! `er_level`, `Chorus` `#ensemble`/`#dimension` + `warmth`, `TapeEffect` `head_bump`,
//! `PolySynth` `slop` + 2x nonlinear `#ladder24` `drive`, `Drum` `analog_drift`), zero
//! `W012`–`W015` processing-budget warnings, and timbral/spatial realism probes.

use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};

use tonalang::{
    analysis::{AudioAnalyzer, streaming::StreamingMasterMeter},
    compile, compile_file, format_script,
    runtime::AudioRuntime,
    stdlib::{StdlibEntry, StdlibEntryKind, StdlibGroup, catalog},
};

const SAMPLE_RATE: f32 = 44_100.0;
const RENDER_SECONDS: f32 = 4.5;
const PROBE_SECONDS: f32 = 0.45;
const TIMBRAL_RENDER_SECONDS: f32 = 2.0;
const DRUM_DRIFT_RENDER_SECONDS: f32 = 2.0;

const MIN_CALIBRATED_RMS_DBFS: f32 = -21.0;
const MAX_CALIBRATED_RMS_DBFS: f32 = -14.0;
const MAX_INSTRUMENT_PEAK: f32 = 0.88;
const MAX_KIT_FX_PEAK: f32 = 0.98;
const MAX_DC_OFFSET: f32 = 0.015;
const MAX_INSTRUMENT_LR_IMBALANCE_DB: f32 = 1.6;
const MAX_KIT_FX_LR_IMBALANCE_DB: f32 = 2.5;
const MIN_BASS_CORRELATION: f32 = 0.85;
const MIN_NON_BASS_CORRELATION: f32 = 0.35;
const MAX_SINGLE_NOTE_STEP: f32 = 0.40;
const MIN_VELOCITY_DYNAMIC_RATIO: f32 = 1.40;
const MIN_AUDIBLE_RMS: f32 = 0.003;

const MAX_ABS_EQ_GAIN_DB: f64 = 6.0;
const ENCLOSURE_BAND_MIN_HZ: f64 = 2_500.0;
const ENCLOSURE_BAND_MAX_HZ: f64 = 3_300.0;
const ENCLOSURE_NOTCH_LIMIT_DB: f64 = -2.5;
const DEFAULT_PEAK1_FREQ_HZ: f64 = 500.0;
const DEFAULT_PEAK2_FREQ_HZ: f64 = 2_000.0;
const KHZ_TO_HZ: f64 = 1_000.0;

const MIN_STDLIB_VS_FILES: usize = 13;
const MIN_STDLIB_INSTRUMENTS: usize = 76;
const MIN_POLY_SLOP_COUNT: usize = 50;
const MIN_FM_COUNT: usize = 5;
const MIN_WAVEGUIDE_COUNT: usize = 4;
const MIN_MODAL_SYNTH_COUNT: usize = 5;
const MIN_ADDITIVE_COUNT: usize = 2;
const MIN_WAVETABLE_COUNT: usize = 2;
const MIN_GRANULAR_COUNT: usize = 1;
const MIN_FORMANT_FX_COUNT: usize = 3;
const MIN_INSTRUMENT_REVERB_COUNT: usize = 45;
const MIN_INSTRUMENT_CHORUS_COUNT: usize = 25;
const MIN_DRUM_DRIFT_VOICES: usize = 70;
const MIN_ANALOG_DRIFT: f64 = 0.22;
const MAX_ANALOG_DRIFT: f64 = 0.48;
const MIN_STRIP_COMP_RATIO: f64 = 2.2;
const MAX_STRIP_COMP_RATIO: f64 = 2.5;

const FLUTE_C5_HZ: f64 = 523.25;
const FLUTE_H2_HZ: f64 = 1_046.50;
const FLUTE_BUZZ_MIN_HARMONIC: u32 = 4;
const FLUTE_BUZZ_MAX_HARMONIC: u32 = 10;
const FLUTE_STEADY_START_SEC: f32 = 0.25;
const FLUTE_STEADY_END_SEC: f32 = 1.75;
const MIN_FLUTE_FUND_OVER_BUZZ_DB: f64 = 18.0;
const MAX_FLUTE_CENTROID_HZ: f64 = 1_650.0;

const ENSEMBLE_WINDOW_START_SEC: f32 = 0.35;
const ENSEMBLE_WINDOW_END_SEC: f32 = 1.85;
const MIN_ENSEMBLE_SIDE_MID_RATIO: f64 = 0.20;
const MIN_ENSEMBLE_CORRELATION: f64 = 0.35;
const MIN_BRASS_SIDE_MID_RATIO: f64 = 0.25;
const MIN_BRASS_CORRELATION: f64 = 0.28;
const MIN_BRASS_VEL_CENTROID_LIFT_HZ: f64 = 250.0;

const SIXTEENTH_SECONDS_AT_120_BPM: f32 = 0.125;
const DRIFT_HIT_COUNT: usize = 8;
const HIT_WINDOW_NUM: usize = 4;
const HIT_WINDOW_DEN: usize = 5;
const MIN_DRIFT_HIT_DIFF: f32 = 1.0e-4;
const MAX_DRIFT_HIT_RMS_SPREAD_DB: f64 = 3.0;

const AMP_DB_SCALE_F32: f32 = 20.0;
const AMP_DB_SCALE_F64: f64 = 20.0;
const POW_DB_SCALE_F64: f64 = 10.0;
const EPS_F32: f32 = 1.0e-9;
const EPS_POW_F64: f64 = 1.0e-18;
const GOERTZEL_COEFF_SCALE: f64 = 2.0;
const SIDE_HALF_SCALE: f64 = 0.5;
const DEFAULT_BPM: f64 = 120.0;
const EQ_GAIN_KEYS: &str =
    "low mid high low_gain mid_gain high_gain peak1_gain peak2_gain low_mid_gain high_mid_gain";
const TAPE_BUMP_REQUIRED: &str =
    "dub warm vinyl cassette vintage_phaser tape_echo_space vintage_analog_glue analog_bass_strip";

const INSTRUMENT_PHRASE: &str =
    "inst ([C3:4 E3:4 [F3 A3 C4]:4 G3:4 | C4:4 [C4 E4 G4]:4 E4:4 C4:4].gate(0.9))";
const DRUM_PATTERN: &str = r#"kick  [X _ _ _  _ _ x _  X _ _ _  _ _ _ _]
  snare [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]
  hat_c [x _ x _  x _ x _  x _ x _  x _ x _]"#;

const BANNED_BRAND_LIST: &str = "\
moog minimoog solina eminent roland yamaha dx7 cs-80 cs80 tr-808 tr808 tr-909 tr909 \
tb-303 tb303 linndrum juno jupiter oberheim ob-xa obxa prophet rhodes wurlitzer \
hammond leslie fender gibson marshall korg vcs3 lexicon studer ampex";

const EXPECTED_KIT_SPECS: &[&str] = &[
    "sub_boom_kit:kick snare clap rim hat_c hat_o tom_lo tom_hi perc",
    "club_drum_kit:kick snare clap rim hat_c hat_o ride crash tom_lo tom_hi",
    "gated_drum_kit:kick snare clap hat_c hat_o tom_lo tom_hi perc",
    "studio_kit:kick snare rim hat_c hat_o ride crash tom_lo tom_hi",
    "jazz_kit:kick snare rim hat_c hat_o ride tom_lo tom_hi",
    "dusty_kit:kick snare rim hat_c hat_o perc",
    "vintage_rhythm_box:kick snare rim hat_c hat_o tom_lo tom_hi perc",
    "modular_pop_kit:kick snare rim hat_c hat_o tom_lo tom_hi perc",
    "cinematic_hybrid_kit:kick snare rim hat_c hat_o ride crash tom_lo tom_hi perc",
];

#[must_use]
fn stdlib_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("stdlib")
}

fn collect_vs_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let mut entries: Vec<PathBuf> = fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("read_dir {}: {e}", dir.display()))
        .map(|res| res.unwrap_or_else(|e| panic!("dir entry: {e}")).path())
        .collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            collect_vs_files(&path, out);
        } else if path.extension().and_then(|s| s.to_str()) == Some("tona") {
            out.push(path);
        }
    }
}

#[must_use]
fn contains_word_token(haystack_lower: &str, needle_lower: &str) -> bool {
    for (idx, _) in haystack_lower.match_indices(needle_lower) {
        let before_ok = haystack_lower[..idx]
            .chars()
            .next_back()
            .is_none_or(|c| !c.is_ascii_alphanumeric() && c != '_');
        let after_idx = idx + needle_lower.len();
        let after_ok = haystack_lower[after_idx..]
            .chars()
            .next()
            .is_none_or(|c| !c.is_ascii_alphanumeric() && c != '_');
        if before_ok && after_ok {
            return true;
        }
    }
    false
}

#[must_use]
fn extract_method_calls<'a>(code: &'a str, prefix: &str) -> Vec<&'a str> {
    let mut spans = Vec::new();
    let mut search_from = 0usize;
    while let Some(rel) = code[search_from..].find(prefix) {
        let start = search_from + rel + prefix.len();
        let mut depth = 1usize;
        let mut end = start;
        for (off, ch) in code[start..].char_indices() {
            if ch == '(' {
                depth += 1;
            } else if ch == ')' {
                depth -= 1;
                if depth == 0 {
                    end = start + off;
                    break;
                }
            }
        }
        spans.push(&code[start..end]);
        search_from = end.saturating_add(1).min(code.len());
    }
    spans
}

#[must_use]
fn parse_f64_opt(s: &str) -> Option<f64> {
    let Ok(val) = s.trim().parse::<f64>() else {
        return None;
    };
    Some(val)
}

#[must_use]
fn parse_unit_scalar(raw: &str, unit_type: &str) -> Option<f64> {
    let t = raw.trim();
    if unit_type == "hz" {
        if let Some(khz) = t.strip_suffix("khz") {
            return parse_f64_opt(khz).map(|v| v * KHZ_TO_HZ);
        }
        if let Some(hz) = t.strip_suffix("hz") {
            return parse_f64_opt(hz);
        }
    }
    let stripped = t.strip_suffix("db").unwrap_or(t);
    parse_f64_opt(stripped)
}

#[must_use]
fn parse_kv_pairs(arg_span: &str) -> Vec<(&str, &str)> {
    arg_span
        .split(',')
        .filter_map(|part| {
            let (k, v) = part.split_once(':')?;
            Some((k.trim(), v.trim()))
        })
        .collect()
}

fn audit_eq_call_span(rel_path: &str, line_no: usize, eq_span: &str) {
    let pairs = parse_kv_pairs(eq_span);
    let find_hz = |keys: &[&str], default_hz: f64| -> f64 {
        pairs
            .iter()
            .find(|(k, _)| keys.contains(k))
            .and_then(|(_, v)| parse_unit_scalar(v, "hz"))
            .unwrap_or(default_hz)
    };
    for (key, val) in &pairs {
        let is_gain_key = EQ_GAIN_KEYS.split_whitespace().any(|k| k == *key)
            || (key.starts_with("band") && key.ends_with("_gain"));
        if !is_gain_key {
            continue;
        }
        let gain_db = parse_unit_scalar(val, "db")
            .unwrap_or_else(|| panic!("{rel_path}:{line_no}: bad EQ `{key}: {val}`"));
        assert!(
            (-MAX_ABS_EQ_GAIN_DB..=MAX_ABS_EQ_GAIN_DB).contains(&gain_db),
            "{rel_path}:{line_no}: EQ `{key}: {val}` ({gain_db:+.2} dB) exceeds +-6 dB"
        );
        let freq_hz = match *key {
            "peak1_gain" | "mid" | "mid_gain" | "low_mid_gain" => Some(find_hz(
                &["peak1_freq", "mid_freq", "low_mid_freq"],
                DEFAULT_PEAK1_FREQ_HZ,
            )),
            "peak2_gain" | "high_mid_gain" => Some(find_hz(
                &["peak2_freq", "high_mid_freq"],
                DEFAULT_PEAK2_FREQ_HZ,
            )),
            _ => None,
        };
        if let Some(f_hz) = freq_hz
            && (ENCLOSURE_BAND_MIN_HZ..=ENCLOSURE_BAND_MAX_HZ).contains(&f_hz)
        {
            assert!(
                gain_db > ENCLOSURE_NOTCH_LIMIT_DB,
                "{rel_path}:{line_no}: notch @ {f_hz} Hz"
            );
        }
    }
}

fn audit_reverb_and_chorus_spans(rel_path: &str, line_no: usize, code: &str) {
    for rev_span in extract_method_calls(code, ".reverb(") {
        assert!(
            rev_span.contains("#hall") || rev_span.contains("#plate"),
            "{rel_path}:{line_no}: `.reverb({rev_span})` must select physical `#hall` or `#plate`"
        );
        assert!(
            rev_span.contains("er_level:"),
            "{rel_path}:{line_no}: `.reverb({rev_span})` must set `er_level:`"
        );
        let decay_val = parse_kv_pairs(rev_span)
            .iter()
            .find(|(k, _)| *k == "decay")
            .map_or_else(
                || panic!("{rel_path}:{line_no}: `.reverb({rev_span})` must set physical `decay:`"),
                |(_, v)| *v,
            );
        assert!(
            decay_val.ends_with('s'),
            "{rel_path}:{line_no}: `.reverb({rev_span})` `decay: {decay_val}` must carry SI `s`/`ms` unit"
        );
    }
    for ch_span in extract_method_calls(code, ".chorus(") {
        assert!(
            ch_span.contains("#ensemble") || ch_span.contains("#dimension"),
            "{rel_path}:{line_no}: `.chorus({ch_span})` must use `#ensemble` or `#dimension`"
        );
        if ch_span.contains("#ensemble") {
            assert!(
                ch_span.contains("warmth:"),
                "{rel_path}:{line_no}: `#ensemble` chorus `.chorus({ch_span})` must set BBD `warmth:`"
            );
        }
    }
}

fn audit_drum_kits_source(src: &str) {
    let mut active_kit = false;
    let mut kit_voices: Vec<(String, Vec<String>)> = Vec::new();
    let mut drift_count = 0usize;

    for (idx, line) in src.lines().enumerate() {
        let code = line.split("//").next().unwrap_or("").trim();
        if let Some(rest) = code.strip_prefix("kit ")
            && let Some((name, _)) = rest.split_once('=')
        {
            active_kit = true;
            kit_voices.push((name.trim().to_string(), Vec::new()));
            continue;
        }
        if active_kit && code.contains('(') && !code.starts_with("kit") {
            let voice_name = code.split_whitespace().next().unwrap_or("");
            if let Some((_, voices)) = kit_voices.last_mut() {
                voices.push(voice_name.to_string());
            }
            let paren_span = code
                .split_once('(')
                .and_then(|(_, r)| r.rsplit_once(')'))
                .map_or("", |(inner, _)| inner);
            let drift_raw = parse_kv_pairs(paren_span)
                .iter()
                .find(|(k, _)| *k == "analog_drift")
                .map_or_else(
                    || {
                        panic!(
                            "drums/kits.tona:{}: `{voice_name}` missing `analog_drift:`",
                            idx + 1
                        )
                    },
                    |(_, v)| *v,
                );
            let drift_val: f64 = drift_raw.parse().unwrap_or_else(|err| {
                panic!("drums/kits.tona:{}: invalid `analog_drift`: {err}", idx + 1)
            });
            assert!(
                (MIN_ANALOG_DRIFT..=MAX_ANALOG_DRIFT).contains(&drift_val),
                "drums/kits.tona:{}: `analog_drift: {drift_val}` outside [{MIN_ANALOG_DRIFT}, {MAX_ANALOG_DRIFT}]",
                idx + 1
            );
            drift_count += 1;
        }
    }
    assert!(
        drift_count >= MIN_DRUM_DRIFT_VOICES,
        "Expected >= {MIN_DRUM_DRIFT_VOICES} drum kit voices with `analog_drift:`, found {drift_count}"
    );
    assert_eq!(kit_voices.len(), EXPECTED_KIT_SPECS.len());
    for ((kit_name, actual_voices), spec) in kit_voices.iter().zip(EXPECTED_KIT_SPECS) {
        let (expected_name, expected_spec) = spec.split_once(':').unwrap_or(("", ""));
        assert_eq!(kit_name, expected_name);
        let expected_vec: Vec<String> = expected_spec
            .split_whitespace()
            .map(ToString::to_string)
            .collect();
        assert_eq!(
            actual_voices, &expected_vec,
            "Kit `{kit_name}` voice list changed"
        );
    }
}

fn audit_tone_shapers_source(src: &str) {
    let mut tape_head_bump_presets = BTreeSet::new();
    let lines: Vec<&str> = src.lines().collect();
    let mut idx = 0usize;
    while idx < lines.len() {
        let code = lines[idx].split("//").next().unwrap_or("").trim();
        let Some((sig, first_rhs)) = code
            .strip_prefix("preset ")
            .and_then(|rest| rest.split_once('='))
        else {
            idx += 1;
            continue;
        };
        let start_line = idx + 1;
        let mut rhs_buf = String::from(first_rhs);
        idx += 1;
        while idx < lines.len() {
            let raw_next = lines[idx];
            let next_code = raw_next.split("//").next().unwrap_or("");
            if !next_code.trim().is_empty()
                && !raw_next.starts_with(' ')
                && !raw_next.starts_with('\t')
                && !next_code.trim_start().starts_with(')')
            {
                break;
            }
            rhs_buf.push('\n');
            rhs_buf.push_str(next_code);
            idx += 1;
        }
        let rhs = rhs_buf.as_str();
        let preset_name = sig.split('(').next().unwrap_or("").trim();
        for tape_span in extract_method_calls(rhs, ".tape(") {
            assert!(
                tape_span.contains("drive:") && tape_span.contains("head_bump:"),
                "fx/tone_shapers.tona:{start_line}: `.tape({tape_span})` must set `drive:` and `head_bump:`",
            );
            tape_head_bump_presets.insert(preset_name.to_string());
        }
        if matches!(preset_name, "lead_space_strip" | "ensemble_pad_strip") {
            for comp_span in extract_method_calls(rhs, ".compress(") {
                let ratio = parse_kv_pairs(comp_span)
                    .iter()
                    .find(|(k, _)| *k == "ratio")
                    .and_then(|(_, v)| parse_f64_opt(v))
                    .unwrap_or_else(|| {
                        panic!("fx/tone_shapers.tona:{start_line}: missing `ratio:`")
                    });
                assert!(
                    (MIN_STRIP_COMP_RATIO..=MAX_STRIP_COMP_RATIO).contains(&ratio),
                    "fx/tone_shapers.tona:{start_line}: `{preset_name}` ratio {ratio} outside [{MIN_STRIP_COMP_RATIO}, {MAX_STRIP_COMP_RATIO}]",
                );
            }
        }
    }
    for required in TAPE_BUMP_REQUIRED.split_whitespace() {
        assert!(
            tape_head_bump_presets.contains(required),
            "fx/tone_shapers.tona preset `{required}` must use `.tape(... head_bump: ...)`"
        );
    }
    assert!(src.contains("preset vintage_phaser(rate = 0.48, depth = 0.52, mix = 0.35)"));
    assert!(src.contains(
        "preset tape_echo_space(time = 375ms, feedback = 0.38, damping = 0.45, mix = 0.28)"
    ));
    for caller_kw in ["damp: 0.45", "damping: 0.45"] {
        let probe = format!(
            r#"bpm: 120
w = Noise(color: #pink, gain: 0.3).tape_echo_space(time: 375ms, feedback: 0.42, {caller_kw}, mix: 0.3)
#s 1bar {{
    w [x _ _ _]
}}
"#
        );
        let res = compile(&probe);
        assert!(
            res.diagnostics.is_empty(),
            "`tape_echo_space` with `{caller_kw}` emitted diagnostics: {:?}",
            res.diagnostics
        );
    }
}

#[test]
fn test_ml87_stdlib_source_audit_no_hacks_no_brands_and_ml84_85_coverage() {
    let base = stdlib_dir();
    let mut all_vs = Vec::new();
    collect_vs_files(&base, &mut all_vs);
    assert!(all_vs.len() >= MIN_STDLIB_VS_FILES);

    let mut poly_slop_count = 0usize;
    let mut fm_count = 0usize;
    let mut waveguide_count = 0usize;
    let mut modal_count = 0usize;
    let mut additive_count = 0usize;
    let mut wavetable_count = 0usize;
    let mut granular_count = 0usize;
    let mut formant_fx_count = 0usize;
    let mut instrument_reverb_count = 0usize;
    let mut instrument_chorus_count = 0usize;

    for path in &all_vs {
        let rel = path
            .strip_prefix(&base)
            .unwrap_or(path)
            .to_string_lossy()
            .replace('\\', "/");
        let src =
            fs::read_to_string(path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
        assert_eq!(
            format_script(&src),
            src,
            "stdlib/{rel} failed canonical `tona-fmt` check"
        );

        let lower_full = src.to_ascii_lowercase();
        for brand in BANNED_BRAND_LIST.split_whitespace() {
            assert!(
                !contains_word_token(&lower_full, brand),
                "stdlib/{rel} contains banned commercial brand token `{brand}`"
            );
        }
        if !(rel.starts_with("instruments/") || rel.starts_with("drums/") || rel.starts_with("fx/"))
        {
            continue;
        }
        let mut stripped_lines = Vec::new();
        for (idx, line) in src.lines().enumerate() {
            let line_no = idx + 1;
            let code = line.split("//").next().unwrap_or("");
            assert!(
                !code.contains(".limiter(") && !code.contains(".limit("),
                "stdlib/{rel}:{line_no} contains banned inline brickwall limiter: {code}"
            );
            stripped_lines.push(code);
        }
        let stripped_src = stripped_lines.join("\n");
        for eq_span in extract_method_calls(&stripped_src, ".eq(") {
            audit_eq_call_span(&rel, 1, eq_span);
        }
        audit_reverb_and_chorus_spans(&rel, 1, &stripped_src);
        if rel.starts_with("instruments/") {
            instrument_reverb_count += extract_method_calls(&stripped_src, ".reverb(").len();
            instrument_chorus_count += extract_method_calls(&stripped_src, ".chorus(").len();
            fm_count += extract_method_calls(&stripped_src, "Fm(").len();
            waveguide_count += extract_method_calls(&stripped_src, "Waveguide(").len();
            modal_count += extract_method_calls(&stripped_src, "ModalSynth(").len();
            additive_count += extract_method_calls(&stripped_src, "Additive(").len();
            wavetable_count += extract_method_calls(&stripped_src, "Wavetable(").len();
            granular_count += extract_method_calls(&stripped_src, "Granular(").len();
            formant_fx_count += extract_method_calls(&stripped_src, ".formant(").len();
            for poly_span in extract_method_calls(&stripped_src, "PolySynth(") {
                assert!(
                    poly_span.contains("slop:"),
                    "stdlib/{rel}: PolySynth preset must set `slop:`"
                );
                poly_slop_count += 1;
            }
        }
        if rel == "drums/kits.tona" {
            audit_drum_kits_source(&src);
        } else if rel == "fx/tone_shapers.tona" {
            audit_tone_shapers_source(&src);
        }
    }

    assert!(poly_slop_count >= MIN_POLY_SLOP_COUNT);
    assert!(
        fm_count >= MIN_FM_COUNT,
        "Expected >= {MIN_FM_COUNT} Fm presets, found {fm_count}"
    );
    assert!(
        waveguide_count >= MIN_WAVEGUIDE_COUNT,
        "Expected >= {MIN_WAVEGUIDE_COUNT} Waveguide presets, found {waveguide_count}"
    );
    assert!(
        modal_count >= MIN_MODAL_SYNTH_COUNT,
        "Expected >= {MIN_MODAL_SYNTH_COUNT} ModalSynth presets, found {modal_count}"
    );
    assert!(
        additive_count >= MIN_ADDITIVE_COUNT,
        "Expected >= {MIN_ADDITIVE_COUNT} Additive presets, found {additive_count}"
    );
    assert!(
        wavetable_count >= MIN_WAVETABLE_COUNT,
        "Expected >= {MIN_WAVETABLE_COUNT} Wavetable presets, found {wavetable_count}"
    );
    assert!(
        granular_count >= MIN_GRANULAR_COUNT,
        "Expected >= {MIN_GRANULAR_COUNT} Granular presets, found {granular_count}"
    );
    assert!(
        formant_fx_count >= MIN_FORMANT_FX_COUNT,
        "Expected >= {MIN_FORMANT_FX_COUNT} .formant() presets, found {formant_fx_count}"
    );
    assert!(instrument_reverb_count >= MIN_INSTRUMENT_REVERB_COUNT);
    assert!(instrument_chorus_count >= MIN_INSTRUMENT_CHORUS_COUNT);
}

#[must_use]
fn channel_rms(buf: &[f32]) -> f32 {
    (buf.iter().map(|s| s * s).sum::<f32>() / (buf.len().max(1) as f32)).sqrt()
}

fn compile_and_render_audited(
    entry: &StdlibEntry,
    script: &str,
    secs: f32,
) -> (Vec<f32>, Vec<f32>) {
    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "stdlib `{}` emitted diagnostics:\n{script}\n{:?}",
        entry.name,
        res.diagnostics
    );
    let graph = res
        .graph
        .unwrap_or_else(|| panic!("stdlib `{}` produced no graph", entry.name));
    let analyzer = AudioAnalyzer::new(SAMPLE_RATE);
    let graph_lints = analyzer.lint_graph(&graph);
    assert!(
        graph_lints.is_empty(),
        "stdlib `{}` emitted lint_graph warnings:\n{script}\n{graph_lints:?}",
        entry.name
    );
    let budget_lints = AudioAnalyzer::lint_processing_budget(&graph);
    assert!(
        budget_lints.is_empty(),
        "stdlib `{}` emitted W012-W015 processing-budget warnings:\n{script}\n{budget_lints:?}",
        entry.name
    );
    let mut runtime = AudioRuntime::new(SAMPLE_RATE);
    runtime.load_graph(graph, false);
    runtime.set_subsystem_mask(audio_engine::RenderSubsystemMask::HEADLESS_AUDIO_ONLY);
    runtime.render_offline(secs)
}

fn assert_clean_kit_or_fx(entry: &StdlibEntry, script: &str) {
    let (left, right) = compile_and_render_audited(entry, script, RENDER_SECONDS);
    assert!(
        left.iter().chain(&right).all(|s| s.is_finite()),
        "stdlib `{}` rendered non-finite samples",
        entry.name
    );
    let rms_l = channel_rms(&left);
    let rms_r = channel_rms(&right);
    assert!(
        rms_l.max(rms_r) > MIN_AUDIBLE_RMS,
        "stdlib `{}` is inaudible",
        entry.name
    );
    let lr_db = AMP_DB_SCALE_F32 * (rms_r.max(EPS_F32) / rms_l.max(EPS_F32)).log10();
    assert!(
        lr_db.abs() <= MAX_KIT_FX_LR_IMBALANCE_DB,
        "stdlib `{}` L/R imbalance {lr_db:+.2} dB > {MAX_KIT_FX_LR_IMBALANCE_DB} dB",
        entry.name
    );
    let peak = left
        .iter()
        .chain(&right)
        .fold(0.0_f32, |a, s| a.max(s.abs()));
    assert!(
        peak < MAX_KIT_FX_PEAK,
        "stdlib `{}` peak {peak:.3} >= {MAX_KIT_FX_PEAK}",
        entry.name
    );
}

fn audit_single_instrument_entry(entry: &StdlibEntry, failures: &mut Vec<String>) -> f32 {
    let phrase_script = format!(
        r#"bpm: 120
inst = {}
#audition 2bars {{
    {INSTRUMENT_PHRASE}
}}
"#,
        entry.name
    );
    let (left, right) = compile_and_render_audited(entry, &phrase_script, RENDER_SECONDS);
    let rms_l = channel_rms(&left);
    let rms_r = channel_rms(&right);
    let lr_db = AMP_DB_SCALE_F32 * (rms_r.max(EPS_F32) / rms_l.max(EPS_F32)).log10();
    let peak = left
        .iter()
        .chain(&right)
        .fold(0.0_f32, |a, s| a.max(s.abs()));
    let dc_l = left.iter().sum::<f32>() / (left.len() as f32);
    let dc_r = right.iter().sum::<f32>() / (right.len() as f32);

    let mut meter = StreamingMasterMeter::new(SAMPLE_RATE);
    meter.push(&left, &right);
    let rep = meter.report();
    println!(
        "ML87_CALIB | {:<24} | topic={:<12} | rms={:+6.2} dBFS | peak={:.3} | corr={:+.3} | lr={:+.2} dB",
        entry.name, entry.topic, rep.rms_dbfs, peak, rep.stereo_correlation, lr_db
    );

    if !(MIN_CALIBRATED_RMS_DBFS..=MAX_CALIBRATED_RMS_DBFS).contains(&rep.rms_dbfs) {
        failures.push(format!(
            "`{}` RMS {:.2} dBFS outside [{MIN_CALIBRATED_RMS_DBFS}, {MAX_CALIBRATED_RMS_DBFS}]",
            entry.name, rep.rms_dbfs
        ));
    }
    if peak >= MAX_INSTRUMENT_PEAK || rep.clipped_samples != 0 {
        failures.push(format!(
            "`{}` peak {peak:.3} >= {MAX_INSTRUMENT_PEAK} or clipped_samples={}",
            entry.name, rep.clipped_samples
        ));
    }
    if dc_l.abs() >= MAX_DC_OFFSET || dc_r.abs() >= MAX_DC_OFFSET {
        failures.push(format!(
            "`{}` DC offset L={dc_l:.5}, R={dc_r:.5}",
            entry.name
        ));
    }
    if lr_db.abs() > MAX_INSTRUMENT_LR_IMBALANCE_DB {
        failures.push(format!(
            "`{}` L/R imbalance {lr_db:+.2} dB > {MAX_INSTRUMENT_LR_IMBALANCE_DB} dB",
            entry.name
        ));
    }
    let min_corr = if entry.topic == "bass" {
        MIN_BASS_CORRELATION
    } else {
        MIN_NON_BASS_CORRELATION
    };
    if rep.stereo_correlation < min_corr {
        failures.push(format!(
            "`{}` (topic `{}`) corr {:.3} < {min_corr}",
            entry.name, entry.topic, rep.stereo_correlation
        ));
    }

    let probe_note = if entry.topic == "bass" { "C2" } else { "C4" };
    let soft_script = format!(
        r#"mastering: #raw
bpm: 120
inst = {}
#probe 1bar {{
    inst ([{probe_note}:8 _:8].gate(0.85).vel(0.25))
}}
"#,
        entry.name
    );
    let loud_script = format!(
        r#"mastering: #raw
bpm: 120
inst = {}
#probe 1bar {{
    inst ([{probe_note}:8 _:8].gate(0.85).vel(0.95))
}}
"#,
        entry.name
    );
    let (soft_l, soft_r) = compile_and_render_audited(entry, &soft_script, PROBE_SECONDS);
    let (loud_l, loud_r) = compile_and_render_audited(entry, &loud_script, PROBE_SECONDS);
    let mut probe_meter = StreamingMasterMeter::new(SAMPLE_RATE);
    probe_meter.push(&loud_l, &loud_r);
    let probe_rep = probe_meter.report();
    if probe_rep.max_sample_step > MAX_SINGLE_NOTE_STEP {
        failures.push(format!(
            "`{}` single-note step {:.3} > {MAX_SINGLE_NOTE_STEP}",
            entry.name, probe_rep.max_sample_step
        ));
    }
    let rms_soft = channel_rms(&soft_l).max(channel_rms(&soft_r));
    let rms_loud = channel_rms(&loud_l).max(channel_rms(&loud_r));
    if rms_loud <= rms_soft * MIN_VELOCITY_DYNAMIC_RATIO {
        failures.push(format!(
            "`{}` velocity ratio {:.3} <= {MIN_VELOCITY_DYNAMIC_RATIO}",
            entry.name,
            rms_loud / rms_soft.max(EPS_F32)
        ));
    }
    rep.rms_dbfs
}

mod part2;
