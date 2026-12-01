//! `ML.98`: Brand-free canonical DSL tags, `tona-fmt --fix` migration rules, and
//! bundled `assets/audio/` integrity & provenance verification.

use std::{
    fs,
    path::{Path, PathBuf},
};

use audio_engine::{
    graph::GraphNode,
    io::WavReader,
    modules::{
        ModuleRegistry,
        poly_synth::PolySynthNode,
        zdf_filter::{ZdfFilterNode, ZdfFilterType},
    },
};
use tonalang::{
    compile, format_script,
    formatter::tona_fmt_fix,
    render_script,
    types::{DiagnosticCode, constants::SEVERITY_ERROR},
};

const RENDER_SR_HZ: f32 = 48_000.0;
const SHORT_RENDER_SECS: f64 = 0.8;
const MIN_PEAK_AMPLITUDE: f32 = 1.0e-3;
const MIN_RMS_AMPLITUDE: f64 = 1.0e-4;
const SWING_TRIPLET_RATIO: f64 = 2.0 / 3.0;
const SIXTEENTH_BEATS: f64 = 0.25;
const TIMING_TOL_BEATS: f64 = 1.0e-9;
const BANNED_AUDIO_FILENAME_SUBSTRINGS: &[&str] = &[
    "808",
    "909",
    "303",
    "425556",
    "skynet",
    "rhodes",
    "wurlitzer",
    "wurli",
    "mpc",
    "sp1200",
    "sp404",
    "korg",
    "ms20",
    "moog",
    "dx7",
];

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("workspace root above crates/tonalang")
        .to_path_buf()
}

fn assert_zero_diagnostics_and_audible(label: &str, src: &str) {
    let res = compile(src);
    assert!(
        res.diagnostics.is_empty(),
        "{label}: expected 0 diagnostics, got {:?}\nScript:\n{src}",
        res.diagnostics
    );
    let audio = render_script(src, RENDER_SR_HZ, Some(SHORT_RENDER_SECS))
        .unwrap_or_else(|err| panic!("{label}: render failed: {err}"));
    assert!(audio.frames() > 0, "{label}: empty render");
    let mut peak = 0.0_f32;
    let mut sum_sq = 0.0_f64;
    let total_samples = audio.samples.len();
    for &s in &audio.samples {
        assert!(s.is_finite(), "{label}: non-finite sample {s}");
        peak = peak.max(s.abs());
        sum_sq += f64::from(s) * f64::from(s);
    }
    let rms = (sum_sq / (total_samples as f64)).sqrt();
    assert!(
        peak > MIN_PEAK_AMPLITUDE && rms > MIN_RMS_AMPLITUDE,
        "{label}: expected audible output (peak={peak}, rms={rms})"
    );
}

#[test]
fn canonical_brand_free_tags_compile_cleanly_and_render_audible_audio() {
    let cases: &[(&str, &str)] = &[
        (
            "tine_and_reed_piano",
            "bpm: 108\n\
             tine = PolySynth(waveform: #tine_piano, voices: 6, decay: 900ms)\n\
             reed = PolySynth(waveform: #reed_piano, voices: 6, decay: 700ms)\n\
             #v 1bar {\n    tine [Cmaj7:1bar]\n    reed [G4 _ E4 _]\n}\n\
             song {\n    #v\n}\n",
        ),
        (
            "vintage_swing_groove",
            "bpm: 94\n\
             groove: #vintage_swing\n\
             hat = Drum(#hat_closed)\n\
             #v 1bar {\n    hat [x x x x  x x x x  x x x x  x x x x]\n}\n\
             song {\n    #v\n}\n",
        ),
        (
            "gritty_12bit_bitcrush_and_distortion",
            "bpm: 92\n\
             keys = PolySynth(waveform: #tine_piano, voices: 4).bitcrush(#gritty_12bit)\n\
             bass = Saw(cutoff: 900hz).distortion(#gritty_12bit, mix: 0.5)\n\
             #v 1bar {\n    keys [Fm7:1bar]\n    bass [F2 _ C2 _]\n}\n\
             song {\n    #v\n}\n",
        ),
        (
            "sub_boom_kit",
            "bpm: 130\n\
             kit: #sub_boom\n\
             kick  [X _ _ _  _ _ X _  _ _ _ _  X _ _ _]\n\
             snare [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]\n\
             hat_c [x x x x  x x x x  x x x x  x x x x]\n",
        ),
        (
            "punchy_dance_kit_all_10_voices",
            "bpm: 128\n\
             kit: #punchy_dance\n\
             kick   [X _ _ _  X _ _ _  X _ _ _  X _ _ _]\n\
             snare  [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]\n\
             clap   [_ _ _ _  x _ _ _  _ _ _ _  x _ _ _]\n\
             hat_c  [x x x x  x x x x  x x x x  x x x x]\n\
             hat_o  [_ _ o _  _ _ o _  _ _ o _  _ _ o _]\n\
             ride   [x _ _ _  x _ _ _  x _ _ _  x _ _ _]\n\
             crash  [X _ _ _  _ _ _ _  _ _ _ _  _ _ _ _]\n\
             tom_lo [_ _ _ x  _ _ _ _  _ _ _ x  _ _ _ _]\n\
             tom_hi [_ _ _ _  _ _ _ x  _ _ _ _  _ _ _ x]\n\
             perc   [_ x _ _  _ x _ _  _ x _ _  _ x _ _]\n",
        ),
        (
            "sallen_key_and_ladder24_filters",
            "bpm: 124\n\
             lead = PolySynth(waveform: #saw, filter_type: #sallen_key_lp, cutoff: 1.6khz, res: 0.45)\n\
                 .lpf(2.2khz, res: 0.3, type: #sallen_key)\n\
                 .hpf(90hz, res: 0.2, type: #sallen_key_hp)\n\
             bass = Saw(cutoff: 1.2khz).lpf(650hz, res: 0.35, type: #ladder24)\n\
             #v 1bar {\n    lead [C4 Eb4 G4 Bb4]\n    bass [C2 _ G1 _]\n}\n\
             song {\n    #v\n}\n",
        ),
    ];

    for &(label, script) in cases {
        assert_zero_diagnostics_and_audible(label, script);
    }

    // Verify exact groove off-16th swing timing for `#vintage_swing` (0.16), `#swing62` (0.24), `#shuffle` (0.50).
    for (tag, swing_amount) in [
        ("#vintage_swing", 0.16),
        ("#swing62", 0.24),
        ("#shuffle", 0.50),
    ] {
        let src = format!("bpm: 120\ngroove: {tag}\nhat = Drum(#hat_closed)\nhat [x x x x]\n");
        let graph = compile(&src).graph.expect("compiled groove graph");
        let mut times: Vec<f64> = graph
            .events
            .iter()
            .filter(|e| e.target_id == "hat" && e.event_type == "note_on")
            .map(|e| e.time_in_beats)
            .collect();
        times.sort_by(f64::total_cmp);
        let expected_off_16th =
            SIXTEENTH_BEATS + swing_amount * SWING_TRIPLET_RATIO * SIXTEENTH_BEATS;
        assert!(
            (times[1] - expected_off_16th).abs() < TIMING_TOL_BEATS,
            "{tag}: expected off-16th at {expected_off_16th:.6}, got {:.6}",
            times[1]
        );
    }

    // Verify `.bitcrush(#gritty_12bit)` audibly transforms signal vs dry.
    let dry_src = "bpm: 120\nmastering: #raw\ns = Sine(decay: 600ms)\ns [A3:1bar]\n";
    let crushed_src =
        "bpm: 120\nmastering: #raw\ns = Sine(decay: 600ms).bitcrush(#gritty_12bit)\ns [A3:1bar]\n";
    let dry = render_script(dry_src, RENDER_SR_HZ, Some(0.5)).expect("dry");
    let crushed = render_script(crushed_src, RENDER_SR_HZ, Some(0.5)).expect("crushed");
    let max_diff = dry
        .samples
        .iter()
        .zip(crushed.samples.iter())
        .map(|(a, b)| (a - b).abs())
        .fold(0.0_f32, f32::max);
    assert!(
        max_diff > 1.0e-3,
        "`.bitcrush(#gritty_12bit)` must audibly quantize/downsample relative to dry (max_diff={max_diff})"
    );
}

#[test]
fn legacy_brand_tags_emit_removed_spelling_and_tona_fmt_fix_rewrites_cleanly() {
    let migration_cases: &[(&str, &str, &str)] = &[
        (
            "#rhodes",
            "#tine_piano",
            "bpm: 100\nk = PolySynth(waveform: #rhodes, voices: 6)\nk [C4 E4 G4 B4]\n",
        ),
        (
            "#wurlitzer",
            "#reed_piano",
            "bpm: 100\nk = PolySynth(waveform: #wurlitzer, voices: 6)\nk [C4 E4 G4 B4]\n",
        ),
        (
            "#wurli",
            "#reed_piano",
            "bpm: 100\nk = PolySynth(waveform: #wurli, voices: 6)\nk [C4 E4 G4 B4]\n",
        ),
        (
            "#mpc60",
            "#vintage_swing",
            "bpm: 94\ngroove: #mpc60\nh = Drum(#hat_closed)\nh [x x x x]\n",
        ),
        (
            "#mpc62",
            "#swing62",
            "bpm: 94\ngroove: #mpc62\nh = Drum(#hat_closed)\nh [x x x x]\n",
        ),
        (
            "#mpc66",
            "#shuffle",
            "bpm: 94\ngroove: #mpc66\nh = Drum(#hat_closed)\nh [x x x x]\n",
        ),
        (
            "#sp1200",
            "#gritty_12bit",
            "bpm: 92\nk = Saw(cutoff: 1.2khz).bitcrush(#sp1200)\nk [C3 E3 G3 B3]\n",
        ),
        (
            "#sp404",
            "#gritty_12bit",
            "bpm: 92\nk = Saw(cutoff: 1.2khz).distortion(#sp404)\nk [C3 E3 G3 B3]\n",
        ),
        (
            "#tr808",
            "#sub_boom",
            "bpm: 128\nkit: #tr808\nkick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]\n",
        ),
        (
            "#tr909",
            "#punchy_dance",
            "bpm: 128\nkit: #tr909\nkick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]\n",
        ),
        (
            "#korg35",
            "#sallen_key",
            "bpm: 124\nl = Saw(cutoff: 2khz).lpf(1.2khz, res: 0.4, type: #korg35)\nl [C3 E3 G3 B3]\n",
        ),
        (
            "#korg35_lp",
            "#sallen_key_lp",
            "bpm: 124\nl = PolySynth(waveform: #saw, filter_type: #korg35_lp, cutoff: 1.2khz)\nl [C3 E3 G3 B3]\n",
        ),
        (
            "#korg35_hp",
            "#sallen_key_hp",
            "bpm: 124\nl = PolySynth(waveform: #saw, filter_type: #korg35_hp, cutoff: 220hz)\nl [C3 E3 G3 B3]\n",
        ),
        (
            "#ms20",
            "#sallen_key",
            "bpm: 124\nl = Saw(cutoff: 2khz).lpf(1.2khz, res: 0.4, type: #ms20)\nl [C3 E3 G3 B3]\n",
        ),
        (
            "#moog",
            "#ladder24",
            "bpm: 124\nl = Saw(cutoff: 2khz).lpf(900hz, res: 0.4, type: #moog)\nl [C3 E3 G3 B3]\n",
        ),
        (
            "#tb303",
            "#diode",
            "bpm: 132\nl = Saw(cutoff: 1.8khz).lpf(700hz, res: 0.6, type: #tb303)\nl [C2 C2 C3 C2]\n",
        ),
    ];

    for &(legacy, canonical, raw_script) in migration_cases {
        let raw_res = compile(raw_script);
        let removed_diags: Vec<_> = raw_res
            .diagnostics
            .iter()
            .filter(|d| {
                d.severity == SEVERITY_ERROR && d.code == Some(DiagnosticCode::RemovedSpelling)
            })
            .collect();
        assert_eq!(
            removed_diags.len(),
            1,
            "{legacy}: expected exactly 1 RemovedSpelling error, got all diags: {:?}",
            raw_res.diagnostics
        );
        assert_eq!(
            raw_res.diagnostics.len(),
            1,
            "{legacy}: must not emit duplicate secondary Unknown diagnostics: {:?}",
            raw_res.diagnostics
        );
        assert_eq!(
            removed_diags[0].suggestion.as_deref(),
            Some(canonical),
            "{legacy}: suggestion must point to exact canonical `{canonical}`"
        );

        let fixed = tona_fmt_fix(raw_script);
        assert!(
            fixed.contains(canonical),
            "`tona_fmt_fix` must rewrite `{legacy}` -> `{canonical}`, got:\n{fixed}"
        );
        let fixed_res = compile(&fixed);
        assert!(
            fixed_res.diagnostics.is_empty(),
            "`tona_fmt_fix` output for `{legacy}` -> `{canonical}` must compile with 0 diagnostics, got {:?}\nFixed:\n{fixed}",
            fixed_res.diagnostics
        );
        assert_eq!(
            fixed,
            format_script(&fixed),
            "`tona_fmt_fix` output for `{legacy}` must be canonical `tona-fmt`-clean"
        );
    }

    // String literals inside `song { marker ... }` must never be mangled by tag rewriting.
    let marker_script = "bpm: 120\nk = Drum(#kick)\n#a 1bar {\n    k [X _ _ _]\n}\nsong {\n    marker 1 \"#rhodes #mpc60\"\n    #a\n}\n";
    let fixed_marker = tona_fmt_fix(marker_script);
    assert!(
        fixed_marker.contains("\"#rhodes #mpc60\""),
        "String literals must remain untouched by brand-tag rewrite:\n{fixed_marker}"
    );
}

#[test]
fn engine_registry_and_parameter_labels_are_brand_free() {
    let reg = ModuleRegistry::default();
    for removed_alias in ["dx7", "moog", "moog_filter", "rhodes", "tb303", "ms20"] {
        assert_eq!(
            reg.resolve_canonical_name(removed_alias),
            None,
            "ModuleRegistry must not expose commercial brand alias `{removed_alias}`"
        );
    }
    assert_eq!(reg.resolve_canonical_name("ladder24"), Some("LadderFilter"));
    assert_eq!(reg.resolve_canonical_name("fm_synth"), Some("Fm"));

    let poly = PolySynthNode::new(4);
    let poly_params = poly.parameters();
    let wave_labels = poly_params
        .iter()
        .find(|p| p.name == "waveform")
        .and_then(|p| p.enum_labels.as_ref())
        .expect("PolySynth waveform enum labels");
    assert!(wave_labels.iter().any(|l| l == "tine_piano"));
    assert!(!wave_labels.iter().any(|l| l == "rhodes"));

    let poly_ft_labels = poly_params
        .iter()
        .find(|p| p.name == "filter_type")
        .and_then(|p| p.enum_labels.as_ref())
        .expect("PolySynth filter_type enum labels");
    assert!(poly_ft_labels.iter().any(|l| l == "sallen_key_lp"));
    assert!(poly_ft_labels.iter().any(|l| l == "sallen_key_hp"));
    assert!(!poly_ft_labels.iter().any(|l| l.contains("korg35")));

    let zdf = ZdfFilterNode::new(ZdfFilterType::SvfLowpass);
    let zdf_params = zdf.parameters();
    let zdf_ft_labels = zdf_params
        .iter()
        .find(|p| p.name == "filter_type")
        .and_then(|p| p.enum_labels.as_ref())
        .expect("ZdfFilter filter_type enum labels");
    assert!(zdf_ft_labels.iter().any(|l| l == "sallen_key_lp"));
    assert!(zdf_ft_labels.iter().any(|l| l == "sallen_key_hp"));
    assert!(!zdf_ft_labels.iter().any(|l| l.contains("korg35")));
}

fn assert_decoded_audio_valid(path: &Path, min_channels: u16, min_frames: usize) {
    let bytes =
        fs::read(path).unwrap_or_else(|err| panic!("failed to read {}: {err}", path.display()));
    assert!(
        bytes.len() > 44,
        "{}: suspiciously tiny file ({} bytes)",
        path.display(),
        bytes.len()
    );
    let reader = WavReader::from_bytes(&bytes)
        .unwrap_or_else(|err| panic!("failed to decode {}: {err:?}", path.display()));
    assert!(
        reader.channels >= min_channels,
        "{}: expected >= {min_channels} channels, got {}",
        path.display(),
        reader.channels
    );
    assert!(
        reader.sample_rate >= 8_000,
        "{}: invalid sample_rate {}",
        path.display(),
        reader.sample_rate
    );
    let samples = reader.read_samples();
    let frames = samples.len() / usize::from(reader.channels);
    assert!(
        frames >= min_frames,
        "{}: expected >= {min_frames} frames, got {frames}",
        path.display()
    );
    let mut peak = 0.0_f32;
    let mut sum_sq = 0.0_f64;
    for &s in &samples {
        assert!(s.is_finite(), "{}: non-finite sample {s}", path.display());
        peak = peak.max(s.abs());
        sum_sq += f64::from(s) * f64::from(s);
    }
    let rms = (sum_sq / (samples.len() as f64)).sqrt();
    assert!(
        peak > MIN_PEAK_AMPLITUDE && rms > MIN_RMS_AMPLITUDE,
        "{}: silent audio asset (peak={peak}, rms={rms})",
        path.display()
    );
}

#[test]
fn bundled_audio_assets_are_brand_free_non_stub_and_decode_cleanly() {
    let root = workspace_root();
    let audio_dir = root.join("assets/audio");
    assert!(
        !root.join("assets/samples/skynet_tokens_vocal.wav").exists(),
        "unused assets/samples/skynet_tokens_vocal.wav must stay deleted"
    );

    for (required, min_channels, min_frames) in [
        ("synth_arp_120bpm.wav", 2_u16, 48_000_usize),
        ("rock_sub_beat_120bpm.mp3", 1_u16, 44_100_usize),
        ("sub_boom.wav", 1_u16, 10_000_usize),
    ] {
        let p = audio_dir.join(required);
        assert!(p.is_file(), "required asset missing: {}", p.display());
        assert_decoded_audio_valid(&p, min_channels, min_frames);
    }

    let mut entries: Vec<PathBuf> = fs::read_dir(&audio_dir)
        .expect("read assets/audio")
        .map(|e| e.expect("dir entry").path())
        .collect();
    entries.sort();
    assert!(!entries.is_empty(), "assets/audio must not be empty");

    let mut decoded_count = 0_usize;
    let mut sfz_count = 0_usize;
    for path in &entries {
        let file_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .expect("utf-8 filename");
        let lower = file_name.to_ascii_lowercase();
        for banned in BANNED_AUDIO_FILENAME_SUBSTRINGS {
            assert!(
                !lower.contains(banned),
                "assets/audio/{file_name} contains banned token `{banned}`"
            );
        }
        match path.extension().and_then(|e| e.to_str()) {
            Some("wav" | "mp3" | "flac" | "ogg") => {
                assert_decoded_audio_valid(path, 1, 64);
                decoded_count += 1;
            }
            Some("sfz") => {
                let sfz = fs::read_to_string(path)
                    .unwrap_or_else(|err| panic!("failed to read {}: {err}", path.display()));
                let mut region_samples = 0_usize;
                for token in sfz.split_whitespace() {
                    if let Some(sample_rel) = token.strip_prefix("sample=") {
                        let sample_path = audio_dir.join(sample_rel);
                        assert!(
                            sample_path.is_file(),
                            "{} references missing sample `{sample_rel}`",
                            path.display()
                        );
                        assert_decoded_audio_valid(&sample_path, 1, 64);
                        region_samples += 1;
                    }
                }
                assert!(
                    region_samples > 0,
                    "{} must declare at least one `sample=` region",
                    path.display()
                );
                sfz_count += 1;
            }
            other => panic!("unexpected extension {other:?} in {}", path.display()),
        }
    }
    assert!(
        decoded_count >= 20,
        "expected >= 20 audio assets, got {decoded_count}"
    );
    assert!(
        sfz_count >= 1,
        "expected >= 1 .sfz instrument in assets/audio"
    );

    let public_samples_dir = root.join("public/samples");
    for removed in [
        "skynet_awakens_chop.wav",
        "skynet_tokens_vocal.wav",
        "808_boom.wav",
    ] {
        assert!(
            !public_samples_dir.join(removed).exists(),
            "public/samples/{removed} must stay deleted"
        );
    }
    let mut public_entries: Vec<PathBuf> = fs::read_dir(&public_samples_dir)
        .expect("read public/samples")
        .map(|e| e.expect("dir entry").path())
        .collect();
    public_entries.sort();
    assert!(
        !public_entries.is_empty(),
        "public/samples must not be empty"
    );
    let mut public_decoded = 0_usize;
    for path in &public_entries {
        let file_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .expect("utf-8 filename");
        let lower = file_name.to_ascii_lowercase();
        for banned in BANNED_AUDIO_FILENAME_SUBSTRINGS {
            assert!(
                !lower.contains(banned),
                "public/samples/{file_name} contains banned token `{banned}`"
            );
        }
        match path.extension().and_then(|e| e.to_str()) {
            Some("wav" | "mp3" | "flac" | "ogg") => {
                assert_decoded_audio_valid(path, 1, 64);
                public_decoded += 1;
            }
            other => panic!("unexpected extension {other:?} in {}", path.display()),
        }
    }
    assert!(
        public_decoded >= 20,
        "expected >= 20 clean audio files in public/samples, got {public_decoded}"
    );
}

#[test]
fn spec_outside_appendix_b_and_grammar_have_zero_legacy_brand_tags() {
    let root = workspace_root();
    let spec = fs::read_to_string(root.join("crates/tonalang/SPEC.md")).expect("read SPEC.md");
    assert!(
        spec.lines().count() <= 1_155,
        "SPEC.md must stay <= 1,155 lines, got {}",
        spec.lines().count()
    );
    let spec_body = spec
        .split("# Appendix B")
        .next()
        .expect("SPEC.md body before Appendix B");
    let grammar =
        fs::read_to_string(root.join("crates/tonalang/GRAMMAR.md")).expect("read GRAMMAR.md");

    for (doc_name, text) in [("SPEC.md", spec_body), ("GRAMMAR.md", grammar.as_str())] {
        for &(legacy, canonical) in tonalang::evaluator::constants::REMOVED_BRAND_TAG_SPELLINGS {
            let needle = format!("#{legacy}");
            for (idx, line) in text.lines().enumerate() {
                if let Some(pos) = line.find(&needle) {
                    let after = pos + needle.len();
                    let next_is_word = line
                        .as_bytes()
                        .get(after)
                        .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_');
                    assert!(
                        next_is_word,
                        "{doc_name}:{} still contains removed brand tag `{needle}` (use `{canonical}`): {line}",
                        idx + 1
                    );
                }
            }
        }
    }
}

fn assert_single_removed_spelling(label: &str, canonical: &str, src: &str) {
    let res = compile(src);
    let removed: Vec<_> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR && d.code == Some(DiagnosticCode::RemovedSpelling))
        .collect();
    assert_eq!(
        (removed.len(), res.diagnostics.len()),
        (1, 1),
        "{label}: expected exactly 1 RemovedSpelling and 0 duplicate diagnostics, got: {:?}",
        res.diagnostics
    );
    assert_eq!(removed[0].suggestion.as_deref(), Some(canonical), "{label}");
}

#[test]
fn quoted_string_and_identifier_brand_names_emit_single_removed_spelling() {
    let cases: &[(&str, &str, &str)] = &[
        (
            "groove string mpc60",
            "#vintage_swing",
            "bpm: 94\ngroove: \"mpc60\"\nh = Drum(#hat_closed)\nh [x x x x]\n",
        ),
        (
            "groove ident mpc60",
            "#vintage_swing",
            "bpm: 94\ngroove: mpc60\nh = Drum(#hat_closed)\nh [x x x x]\n",
        ),
        (
            "kit string tr808",
            "#sub_boom",
            "bpm: 128\nkit: \"tr808\"\nkick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]\n",
        ),
        (
            "kit ident tr909",
            "#punchy_dance",
            "bpm: 128\nkit: tr909\nkick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]\n",
        ),
        (
            "Drum kit string tr808",
            "#sub_boom",
            "bpm: 128\nk = Drum(#kick, kit: \"tr808\")\nk [X _ _ _]\n",
        ),
        (
            "lpf type string korg35",
            "#sallen_key",
            "bpm: 124\nl = Saw(cutoff: 2khz).lpf(1khz, type: \"korg35\")\nl [C3 E3 G3 B3]\n",
        ),
        (
            "lpf type string moog",
            "#ladder24",
            "bpm: 124\nl = Saw(cutoff: 2khz).lpf(1khz, type: \"moog\")\nl [C3 E3 G3 B3]\n",
        ),
        (
            "lpf type string tb303",
            "#diode",
            "bpm: 132\nl = Saw(cutoff: 2khz).lpf(700hz, type: \"tb303\")\nl [C2 C2 C3 C2]\n",
        ),
        (
            "PolySynth waveform string rhodes",
            "#tine_piano",
            "bpm: 100\nk = PolySynth(waveform: \"rhodes\", voices: 4)\nk [C4 E4 G4 B4]\n",
        ),
        (
            "PolySynth filter_type string korg35_lp",
            "#sallen_key_lp",
            "bpm: 124\nl = PolySynth(waveform: #saw, filter_type: \"korg35_lp\")\nl [C3 E3 G3 B3]\n",
        ),
        (
            "bitcrush positional string sp1200",
            "#gritty_12bit",
            "bpm: 92\nk = Saw(cutoff: 1.2khz).bitcrush(\"sp1200\")\nk [C3 E3 G3 B3]\n",
        ),
        (
            "distortion mode string sp404",
            "#gritty_12bit",
            "bpm: 92\nk = Saw(cutoff: 1.2khz).distortion(mode: \"sp404\")\nk [C3 E3 G3 B3]\n",
        ),
    ];
    for &(label, canonical, src) in cases {
        assert_single_removed_spelling(label, canonical, src);
    }

    // Non-tag free-text strings (e.g. arrangement markers) must never emit false RemovedSpelling.
    let marker_res = compile(
        "bpm: 120\nk = Drum(#kick)\n#a 1bar {\n    k [X _ _ _]\n}\nsong {\n    marker 1 \"mpc60 korg35 tr808\"\n    #a\n}\n",
    );
    assert!(
        marker_res.diagnostics.is_empty(),
        "marker string literal must emit 0 diagnostics, got: {:?}",
        marker_res.diagnostics
    );
}

#[test]
fn file_browser_bundled_audio_refs_and_duplicate_drum_track_are_brand_free() {
    let root = workspace_root();
    let populate_path = root.join("crates/tonarack/src/ui/file_browser/populate.rs");
    let populate_src = fs::read_to_string(&populate_path).expect("read file_browser/populate.rs");

    let mut sample_refs = Vec::new();
    let mut rest = populate_src.as_str();
    let prefix = "\"assets/audio/";
    while let Some(start) = rest.find(prefix) {
        let after_quote = &rest[start + 1..];
        let end = after_quote
            .find('"')
            .expect("terminated assets/audio string literal");
        let rel_path = &after_quote[..end];
        if !rel_path.ends_with("*.wav") {
            sample_refs.push(rel_path.to_string());
        }
        rest = &after_quote[end + 1..];
    }
    assert!(
        sample_refs.len() >= 21,
        "expected >= 21 bundled sample paths in populate.rs, found {}: {sample_refs:?}",
        sample_refs.len()
    );
    for rel in &sample_refs {
        let lower = rel.to_ascii_lowercase();
        for banned in BANNED_AUDIO_FILENAME_SUBSTRINGS {
            assert!(
                !lower.contains(banned),
                "populate.rs references brand/banned asset `{rel}` (matched `{banned}`)"
            );
        }
        let full = root.join(rel);
        assert!(
            full.is_file(),
            "populate.rs references non-existent bundled asset `{rel}` ({})",
            full.display()
        );
        assert_decoded_audio_valid(&full, 1, 64);
    }

    // Verify lens track duplication emits canonical brand-free `Drum(#kick)` with 0 diagnostics.
    let base_drum_src = "bpm: 128\nkick = Drum(#kick)\n\n#main 1bar {\n    kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]\n}\n\nsong {\n    #main\n}\n";
    let base_lens = tonalang::lens::extract_document_lens(base_drum_src);
    let duplicated =
        tonalang::lens::workspace::duplicate_track_in_source(base_drum_src, "kick", &base_lens)
            .expect("duplicate Drum track");
    assert!(
        !duplicated.contains("#tr909") && duplicated.contains("kick_copy"),
        "duplicate_track_in_source must emit brand-free Drum constructor, got:\n{duplicated}"
    );
    let dup_res = compile(&duplicated);
    assert!(
        dup_res.diagnostics.is_empty(),
        "duplicated Drum track script must compile with 0 diagnostics, got {:?}\nScript:\n{duplicated}",
        dup_res.diagnostics
    );
}
