//! `ML.107` host requirement resolution & `MissingPolicy` (`SPEC.md` §21.2–21.3).
//!
//! Verifies, on a host without the neural model or external plugins:
//! - `MissingPolicy::Error` (default) rejects both missing neural models and missing plugins;
//! - a fresh frozen stem resolves missing models and missing instrument plugins ahead of
//!   `fallback:`, `Ignore`, `Replace`, and `Error`;
//! - any project source edit makes the stem stale, and a stale stem is never played;
//! - an inline missing plugin effect is NOT covered by a pre-insert instrument stem;
//! - `MissingPolicy::Ignore` emits exact silence (eating audio on inline effects, zero sine beep
//!   on missing instrument plugins, zero vocal output on missing neural voices with/without lyrics);
//! - `MissingPolicy::Replace` plays `#formant` for missing neural voices, built-in synth for
//!   missing instrument plugins, and dry bypass for missing inline effects;
//! - embedded `TonaRack` requires no external binary;
//! - tracks that do not render live cannot be frozen under any policy;
//! - `FrozenTrackScope` resets cleanly on panic unwind.
//!
//! This file holds exactly one test entry point because it modifies process environment variables.

#![cfg(all(feature = "flacenc", feature = "symphonia"))]

use std::collections::BTreeMap;

use audio_engine::dsp::vocal_synth::{ENV_FLM_SERVE_URL, ENV_FLM_VOICE_MODEL};
use tonalang::{
    capabilities::{
        MissingPolicy,
        frozen_tracks::{FrozenTrackScope, active_missing_policy},
    },
    compile, compile_with_missing_policy,
    runtime::AudioRuntime,
    types::{
        CompileResult, DiagnosticCode,
        constants::{SEVERITY_ERROR, SEVERITY_WARNING},
    },
    workspace::{
        ProjectTreeSnapshot, build_canonical_project_tree, compute_track_dependency_digest,
        freeze_tracks_into_tree, parse_tree_manifest, resolve_host_requirements,
    },
};

const ENV_FLM_MODEL_DIR: &str = "FLM_MODEL_DIR";
const ENV_FLM_VOICE_CACHE_DIR: &str = "FLM_VOICE_CACHE_DIR";
const SAMPLE_RATE: f32 = 24_000.0;
const DURATION_SECS: f32 = 1.5;
const AUDIBLE_RMS_FLOOR: f64 = 0.005;
const SILENCE_PEAK_CEILING: f32 = 1.0e-7;
const BYPASS_NULL_CEILING_DB: f64 = -90.0;
const TRACK: &str = "vox";
const SECOND_TRACK: &str = "backing";
const STEM_PATH: &str = "frozen/vox.flac";
const TEMPO_LINE: &str = "bpm: 120";
const EDITED_TEMPO_LINE: &str = "bpm: 90";

const PORTABLE_SRC: &str = r#"
bpm: 120
vox = Saw(cutoff: 1400hz)
#a 1bar {
    vox [C4:4 E4:4 G4:4 C5:4]
}
"#;

const NEURAL_SRC: &str = r#"
bpm: 120
vox = Voice(model: #pocket_tts)
#a 1bar {
    vox [C4:4 E4:4 G4:4 C5:4]
}
"#;

const NEURAL_LYRICS_SRC: &str = r#"
bpm: 120
vox = Voice(voice: #fable, model: #pocket_tts)
#a 1bar {
    vox [C3:4 E3:4 G3:4 C4:4] "one two three four"
}
"#;

const NEURAL_PHRASE_SRC: &str = r#"
bpm: 120
vox = Voice(voice: #fable, model: #pocket_tts, phrase: "static rain")
#a 1bar {
    vox [C3:2 _ _]
}
"#;

const NEURAL_CLONE_SRC: &str = r#"
bpm: 120
base = Voice(voice: #nova, model: #formant)
vox = base { model: #pocket_tts }
#a 1bar {
    vox [C3:4 E3:4 G3:4 C4:4] "one two three four"
}
"#;

const NEURAL_WITH_FALLBACK_SRC: &str = r#"
bpm: 120
vox = Voice(model: #pocket_tts, fallback: #formant)
#a 1bar {
    vox [C4:4 E4:4 G4:4 C5:4]
}
"#;

const TWO_NEURAL_TRACKS_SRC: &str = r#"
bpm: 120
vox = Voice(model: #pocket_tts)
backing = Voice(model: #pocket_tts)
#a 1bar {
    vox [C4:4 E4:4 G4:4 C5:4]
    backing [C3:4 C3:4 C3:4 C3:4]
}
"#;

const MISSING_PLUGIN_INST_SRC: &str = r#"
bpm: 120
vox = Vst3("/nonexistent/path/MissingSynth.vst3")
#a 1bar {
    vox [C4:4 E4:4 G4:4 C5:4]
}
"#;

const MISSING_CLAP_INST_SRC: &str = r#"
bpm: 120
vox = Clap("/nonexistent/path/MissingSynth.clap")
#a 1bar {
    vox [C4:4 E4:4 G4:4 C5:4]
}
"#;

const MISSING_INLINE_FX_SRC: &str = r#"
bpm: 120
vox = Saw(cutoff: 1400hz).vst3("/nonexistent/path/MissingFx.vst3")
#a 1bar {
    vox [C4:4 E4:4 G4:4 C5:4]
}
"#;

const EMBEDDED_TONARACK_SRC: &str = r#"
bpm: 120
rack = Clap("TonaRack.clap")
#a 1bar {
    rack [C4:4 _ _ _]
}
"#;

const EXTERNAL_IO_SRC: &str = r#"
bpm: 120
kick = Drum(#kick)
osc = OscOut(target: "127.0.0.1:9000", path: "/k")
kick -> osc
#a 1bar {
    kick [X _ X _]
}
"#;

fn project_tree(src: &str) -> ProjectTreeSnapshot {
    build_canonical_project_tree(src, &BTreeMap::new(), &BTreeMap::new(), Some("ml107"))
        .expect("build project tree")
}

fn project_tree_with_fresh_stem(src: &str) -> ProjectTreeSnapshot {
    let donor_compiled = compile(PORTABLE_SRC);
    let donor_caps = donor_compiled.required_capabilities();
    let donor_graph = donor_compiled.graph.expect("portable project compiles");
    let mut donor = project_tree(PORTABLE_SRC);
    freeze_tracks_into_tree(
        &mut donor,
        &donor_graph,
        &donor_caps,
        &[String::from(TRACK)],
        SAMPLE_RATE,
        DURATION_SECS,
    )
    .expect("freeze portable track");

    let mut tree = project_tree(src);
    let mut manifest = parse_tree_manifest(&tree).expect("parse target manifest");
    manifest.audio_lock = parse_tree_manifest(&donor)
        .expect("parse donor manifest")
        .audio_lock;
    manifest
        .audio_lock
        .frozen_stems
        .get_mut(TRACK)
        .expect("donor stem entry")
        .source_sha256_hex = compute_track_dependency_digest(&tree, TRACK);
    tree.manifest_json = serde_json::to_string_pretty(&manifest).expect("serialize manifest");
    let stem_bytes = donor.samples.get(STEM_PATH).expect("donor stem audio");
    tree.samples
        .insert(String::from(STEM_PATH), stem_bytes.clone());
    tree
}

fn with_edited_tempo(tree: &ProjectTreeSnapshot) -> ProjectTreeSnapshot {
    let mut edited = tree.clone();
    assert!(edited.main_source.contains(TEMPO_LINE));
    edited.main_source = edited.main_source.replace(TEMPO_LINE, EDITED_TEMPO_LINE);
    edited
}

fn count_errors(result: &CompileResult, code: DiagnosticCode) -> usize {
    result
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR && d.code == Some(code))
        .count()
}

fn has_errors(result: &CompileResult) -> bool {
    result
        .diagnostics
        .iter()
        .any(|d| d.severity == SEVERITY_ERROR)
}

fn has_w011_warning(result: &CompileResult, needle: &str) -> bool {
    result.diagnostics.iter().any(|d| {
        d.severity == SEVERITY_WARNING
            && d.code == Some(DiagnosticCode::HostCapabilityUnavailable)
            && d.message.starts_with("W011:")
            && d.message.contains(needle)
    })
}

fn render_stereo(result: CompileResult) -> (Vec<f32>, Vec<f32>) {
    let mut runtime = AudioRuntime::new(SAMPLE_RATE);
    runtime.load_graph(result.graph.expect("graph"), false);
    runtime.render_offline(DURATION_SECS)
}

fn rms_peak(left: &[f32], right: &[f32]) -> (f64, f32) {
    let rms = |xs: &[f32]| {
        (xs.iter().map(|s| f64::from(*s).powi(2)).sum::<f64>() / xs.len().max(1) as f64).sqrt()
    };
    let peak = left
        .iter()
        .chain(right)
        .copied()
        .fold(0.0_f32, |acc, s| acc.max(s.abs()));
    (rms(left).max(rms(right)), peak)
}

fn verify_policy_parsing_and_scope_unwind() {
    assert_eq!(MissingPolicy::default(), MissingPolicy::Error);
    assert_eq!(MissingPolicy::parse("error"), Ok(MissingPolicy::Error));
    assert_eq!(MissingPolicy::parse(" IGNORE "), Ok(MissingPolicy::Ignore));
    assert_eq!(MissingPolicy::parse("Replace"), Ok(MissingPolicy::Replace));
    assert!("bypass".parse::<MissingPolicy>().is_err());

    assert_eq!(active_missing_policy(), MissingPolicy::Error);
    let panicked = std::panic::catch_unwind(|| {
        let _scope = FrozenTrackScope::enter_policy(MissingPolicy::Ignore);
        assert_eq!(active_missing_policy(), MissingPolicy::Ignore);
        panic!("intentional unwind test");
    });
    assert!(panicked.is_err());
    assert_eq!(
        active_missing_policy(),
        MissingPolicy::Error,
        "scope Drop must reset active policy on unwind"
    );
}

fn verify_neural_voice_resolution() {
    // 1. Fresh stem resolves missing model without fallback under default Error policy.
    let tree = project_tree_with_fresh_stem(NEURAL_SRC);
    let mut res = compile(NEURAL_SRC);
    assert_eq!(count_errors(&res, DiagnosticCode::ModelNotInstalled), 1);
    let frozen = resolve_host_requirements(&mut res, &tree, MissingPolicy::Error, || {
        compile(NEURAL_SRC)
    })
    .expect("resolve");
    assert_eq!(frozen, vec![(String::from(TRACK), String::from(STEM_PATH))]);
    assert!(!has_errors(&res), "{:?}", res.diagnostics);
    assert!(
        has_w011_warning(&res, "frozen stem"),
        "{:?}",
        res.diagnostics
    );
    let (l, r) = render_stereo(res);
    assert!(rms_peak(&l, &r).0 > AUDIBLE_RMS_FLOOR);

    // 2. Any source edit (tempo in main.tona) marks stem stale -> rejected under Error.
    let edited = with_edited_tempo(&tree);
    let mut stale_res = compile(NEURAL_SRC);
    let stale = resolve_host_requirements(&mut stale_res, &edited, MissingPolicy::Error, || {
        compile(NEURAL_SRC)
    })
    .expect("resolve stale");
    assert_eq!(stale, Vec::new());
    assert_eq!(
        count_errors(&stale_res, DiagnosticCode::ModelNotInstalled),
        1
    );
    assert!(stale_res.graph.is_none());

    // 3. Ignore yields exact silence for vowel, lyric-sung, phrase, and cloned neural voices.
    for (label, src) in [
        ("vowel", NEURAL_SRC),
        ("lyrics", NEURAL_LYRICS_SRC),
        ("phrase", NEURAL_PHRASE_SRC),
        ("clone", NEURAL_CLONE_SRC),
    ] {
        let err_res = compile(src);
        assert!(err_res.graph.is_none(), "{label} must fail by default");
        let ign_res = compile_with_missing_policy(src, MissingPolicy::Ignore);
        assert!(!has_errors(&ign_res), "{label}: {:?}", ign_res.diagnostics);
        assert!(
            has_w011_warning(&ign_res, "--missing=ignore"),
            "{label}: {:?}",
            ign_res.diagnostics
        );
        let (il, ir) = render_stereo(ign_res);
        let (_, peak) = rms_peak(&il, &ir);
        assert!(
            peak <= SILENCE_PEAK_CEILING,
            "{label} under --missing=ignore must be silent, peak={peak}"
        );

        let rep_res = compile_with_missing_policy(src, MissingPolicy::Replace);
        assert!(!has_errors(&rep_res), "{label}: {:?}", rep_res.diagnostics);
        assert!(
            has_w011_warning(&rep_res, "--missing=replace"),
            "{label}: {:?}",
            rep_res.diagnostics
        );
        let (rl, rr) = render_stereo(rep_res);
        let (rms, _) = rms_peak(&rl, &rr);
        assert!(
            rms > AUDIBLE_RMS_FLOOR,
            "{label} under --missing=replace must render audible #formant, rms={rms}"
        );
    }

    // 4. Fresh frozen stem wins over Ignore and Replace alike.
    for policy in [MissingPolicy::Ignore, MissingPolicy::Replace] {
        let mut r = compile(NEURAL_SRC);
        let swapped = resolve_host_requirements(&mut r, &tree, policy, || compile(NEURAL_SRC))
            .expect("resolve");
        assert_eq!(
            swapped,
            vec![(String::from(TRACK), String::from(STEM_PATH))]
        );
        assert!(has_w011_warning(&r, "frozen stem"), "{:?}", r.diagnostics);
        let (l, rr) = render_stereo(r);
        assert!(rms_peak(&l, &rr).0 > AUDIBLE_RMS_FLOOR);
    }

    // 5. Explicit fallback compiles under Error, and fresh stem beats it.
    let fb_tree = project_tree_with_fresh_stem(NEURAL_WITH_FALLBACK_SRC);
    let mut fb_res = compile(NEURAL_WITH_FALLBACK_SRC);
    assert!(!has_errors(&fb_res));
    let swapped = resolve_host_requirements(&mut fb_res, &fb_tree, MissingPolicy::Error, || {
        compile(NEURAL_WITH_FALLBACK_SRC)
    })
    .expect("resolve");
    assert_eq!(
        swapped,
        vec![(String::from(TRACK), String::from(STEM_PATH))]
    );

    let mut fb_stale = compile(NEURAL_WITH_FALLBACK_SRC);
    let stale_swapped = resolve_host_requirements(
        &mut fb_stale,
        &with_edited_tempo(&fb_tree),
        MissingPolicy::Error,
        || compile(NEURAL_WITH_FALLBACK_SRC),
    )
    .expect("resolve stale");
    assert_eq!(stale_swapped, Vec::new());
    assert!(!has_errors(&fb_stale) && fb_stale.graph.is_some());

    // 6. Partly covered project fails under Error (only uncovered track errors), succeeds under Ignore/Replace.
    let two_tree = project_tree_with_fresh_stem(TWO_NEURAL_TRACKS_SRC);
    let mut two_err = compile(TWO_NEURAL_TRACKS_SRC);
    assert_eq!(count_errors(&two_err, DiagnosticCode::ModelNotInstalled), 2);
    let two_swapped =
        resolve_host_requirements(&mut two_err, &two_tree, MissingPolicy::Error, || {
            compile(TWO_NEURAL_TRACKS_SRC)
        })
        .expect("resolve");
    assert_eq!(two_swapped, Vec::new());
    assert!(two_err.graph.is_none());
    assert_eq!(count_errors(&two_err, DiagnosticCode::ModelNotInstalled), 1);
    let uncovered_line = TWO_NEURAL_TRACKS_SRC
        .lines()
        .position(|line| line.starts_with(SECOND_TRACK))
        .expect("second track")
        + 1;
    assert!(two_err.diagnostics.iter().any(|d| {
        d.severity == SEVERITY_ERROR
            && d.code == Some(DiagnosticCode::ModelNotInstalled)
            && d.line == uncovered_line
    }));

    for policy in [MissingPolicy::Ignore, MissingPolicy::Replace] {
        let mut r = compile(TWO_NEURAL_TRACKS_SRC);
        let sw =
            resolve_host_requirements(&mut r, &two_tree, policy, || compile(TWO_NEURAL_TRACKS_SRC))
                .expect("resolve partial");
        assert_eq!(sw, vec![(String::from(TRACK), String::from(STEM_PATH))]);
        assert!(!has_errors(&r), "{policy}: {:?}", r.diagnostics);
        assert!(has_w011_warning(&r, "frozen stem"));
        assert!(has_w011_warning(&r, &format!("--missing={policy}")));
    }
}

fn verify_plugin_resolution() {
    for (label, src) in [
        ("vst3", MISSING_PLUGIN_INST_SRC),
        ("clap", MISSING_CLAP_INST_SRC),
    ] {
        // Default Error rejects missing plugin AND still reports it in required_capabilities().
        let err_res = compile(src);
        assert!(err_res.graph.is_none(), "{label} must fail by default");
        assert_eq!(
            count_errors(&err_res, DiagnosticCode::HostCapabilityUnavailable),
            1,
            "{label}: {:?}",
            err_res.diagnostics
        );
        let caps = err_res.required_capabilities();
        assert_eq!(caps.unavailable_plugin_count, 1, "{label}: {caps:?}");

        // Fresh frozen stem rescues missing plugin instrument under default Error policy.
        let p_tree = project_tree_with_fresh_stem(src);
        let mut froz_res = compile(src);
        let swapped =
            resolve_host_requirements(&mut froz_res, &p_tree, MissingPolicy::Error, || {
                compile(src)
            })
            .expect("resolve plugin stem");
        assert_eq!(
            swapped,
            vec![(String::from(TRACK), String::from(STEM_PATH))]
        );
        assert!(
            !has_errors(&froz_res),
            "{label}: {:?}",
            froz_res.diagnostics
        );
        assert!(has_w011_warning(&froz_res, "frozen stem"));
        let (fl, fr) = render_stereo(froz_res);
        assert!(rms_peak(&fl, &fr).0 > AUDIBLE_RMS_FLOOR);

        // Ignore -> exact silence (no sine wave beep).
        let ign_res = compile_with_missing_policy(src, MissingPolicy::Ignore);
        assert!(!has_errors(&ign_res), "{label}: {:?}", ign_res.diagnostics);
        assert!(has_w011_warning(&ign_res, "--missing=ignore"));
        let (il, ir) = render_stereo(ign_res);
        let (_, peak) = rms_peak(&il, &ir);
        assert!(
            peak <= SILENCE_PEAK_CEILING,
            "{label} under --missing=ignore must be silent (no sine wave), peak={peak}"
        );

        // Replace -> audible best-effort stand-in.
        let rep_res = compile_with_missing_policy(src, MissingPolicy::Replace);
        assert!(!has_errors(&rep_res), "{label}: {:?}", rep_res.diagnostics);
        assert!(has_w011_warning(&rep_res, "--missing=replace"));
        let (rl, rr) = render_stereo(rep_res);
        assert!(
            rms_peak(&rl, &rr).0 > AUDIBLE_RMS_FLOOR,
            "{label} under --missing=replace should emit audible stand-in"
        );
    }

    // Inline effect: NOT rescued by a pre-insert instrument stem.
    let fx_tree = project_tree_with_fresh_stem(MISSING_INLINE_FX_SRC);
    let mut fx_err = compile(MISSING_INLINE_FX_SRC);
    assert!(fx_err.graph.is_none());
    let fx_swapped = resolve_host_requirements(&mut fx_err, &fx_tree, MissingPolicy::Error, || {
        compile(MISSING_INLINE_FX_SRC)
    })
    .expect("resolve inline fx");
    assert_eq!(fx_swapped, Vec::new());
    assert!(
        fx_err.graph.is_none(),
        "pre-insert instrument stem must not hide a missing inline effect"
    );

    // Inline effect under Ignore: eats incoming audio -> exact silence.
    let fx_ign = compile_with_missing_policy(MISSING_INLINE_FX_SRC, MissingPolicy::Ignore);
    assert!(!has_errors(&fx_ign), "{:?}", fx_ign.diagnostics);
    assert!(has_w011_warning(&fx_ign, "silencing track"));
    let (il, ir) = render_stereo(fx_ign);
    assert!(
        rms_peak(&il, &ir).1 <= SILENCE_PEAK_CEILING,
        "missing inline effect under --missing=ignore must silence its track, peak={}",
        rms_peak(&il, &ir).1
    );

    // Inline effect under Replace: dry bypass matches clean Saw render.
    let (dry_l, dry_r) = render_stereo(compile(PORTABLE_SRC));
    let fx_rep = compile_with_missing_policy(MISSING_INLINE_FX_SRC, MissingPolicy::Replace);
    assert!(!has_errors(&fx_rep), "{:?}", fx_rep.diagnostics);
    assert!(has_w011_warning(&fx_rep, "bypassing missing effect"));
    let (byp_l, byp_r) = render_stereo(fx_rep);
    let dry_rms = rms_peak(&dry_l, &dry_r).0;
    let diff_l: Vec<f32> = dry_l.iter().zip(&byp_l).map(|(a, b)| a - b).collect();
    let diff_r: Vec<f32> = dry_r.iter().zip(&byp_r).map(|(a, b)| a - b).collect();
    let diff_rms = rms_peak(&diff_l, &diff_r).0;
    let rel_db = 20.0 * (diff_rms / dry_rms).max(f64::MIN_POSITIVE).log10();
    assert!(
        rel_db < BYPASS_NULL_CEILING_DB,
        "missing inline effect under --missing=replace must bypass cleanly, residual={rel_db:.1} dB"
    );

    // Embedded TonaRack compiles cleanly under default Error policy.
    let rack_res = compile(EMBEDDED_TONARACK_SRC);
    assert!(!has_errors(&rack_res), "{:?}", rack_res.diagnostics);
    assert!(rack_res.graph.is_some());

    // External output stays non-fatal offline under default Error policy.
    let io_res = compile(EXTERNAL_IO_SRC);
    assert!(!has_errors(&io_res), "{:?}", io_res.diagnostics);
    assert!(io_res.graph.is_some());
}

fn verify_unavailable_tracks_cannot_be_frozen() {
    for (label, res, src) in [
        (
            "fallback_voice",
            compile(NEURAL_WITH_FALLBACK_SRC),
            NEURAL_WITH_FALLBACK_SRC,
        ),
        (
            "ignored_voice",
            compile_with_missing_policy(NEURAL_SRC, MissingPolicy::Ignore),
            NEURAL_SRC,
        ),
        (
            "replaced_voice",
            compile_with_missing_policy(NEURAL_SRC, MissingPolicy::Replace),
            NEURAL_SRC,
        ),
        (
            "ignored_plugin",
            compile_with_missing_policy(MISSING_PLUGIN_INST_SRC, MissingPolicy::Ignore),
            MISSING_PLUGIN_INST_SRC,
        ),
        (
            "replaced_plugin",
            compile_with_missing_policy(MISSING_PLUGIN_INST_SRC, MissingPolicy::Replace),
            MISSING_PLUGIN_INST_SRC,
        ),
    ] {
        let caps = res.required_capabilities();
        let graph = res.graph.expect("graph compiles under fallback/policy");
        let err = freeze_tracks_into_tree(
            &mut project_tree(src),
            &graph,
            &caps,
            &[String::from(TRACK)],
            SAMPLE_RATE,
            DURATION_SECS,
        )
        .expect_err("freezing unavailable track must fail");
        assert!(err.contains("unavailable on this host"), "{label}: {err}");
    }
}

fn verify_cli_standalone_script_missing_flag(empty_models_dir: &str) {
    let bin = env!("CARGO_BIN_EXE_tona-render");
    let dir = tempfile::tempdir().expect("cli tempdir");
    let plug_path = dir.path().join("plug.tona");
    let vox_path = dir.path().join("vox.tona");
    std::fs::write(&plug_path, MISSING_PLUGIN_INST_SRC).expect("write plug.tona");
    std::fs::write(&vox_path, NEURAL_LYRICS_SRC).expect("write vox.tona");

    let run = |args: &[&str]| {
        std::process::Command::new(bin)
            .args(args)
            .env(ENV_FLM_MODEL_DIR, empty_models_dir)
            .env(ENV_FLM_VOICE_CACHE_DIR, empty_models_dir)
            .env_remove(ENV_FLM_VOICE_MODEL)
            .env_remove(ENV_FLM_SERVE_URL)
            .output()
            .expect("spawn tona-render")
    };

    let plug_str = plug_path.to_str().expect("utf8 plug");
    let vox_str = vox_path.to_str().expect("utf8 vox");
    let p_ign = dir.path().join("p_ign.wav");
    let v_ign = dir.path().join("v_ign.wav");
    let v_rep = dir.path().join("v_rep.wav");

    assert!(
        !run(&[plug_str, "-o", p_ign.to_str().expect("utf8")])
            .status
            .success()
    );
    let out_pi = run(&[
        plug_str,
        "--missing=ignore",
        "-o",
        p_ign.to_str().expect("utf8"),
    ]);
    assert!(
        out_pi.status.success() && p_ign.exists(),
        "standalone plugin --missing=ignore failed: {}",
        String::from_utf8_lossy(&out_pi.stderr)
    );
    let out_vi = run(&[
        vox_str,
        "--offline",
        "--missing=ignore",
        "-o",
        v_ign.to_str().expect("utf8"),
    ]);
    assert!(
        out_vi.status.success() && v_ign.exists(),
        "standalone voice --missing=ignore failed: {}",
        String::from_utf8_lossy(&out_vi.stderr)
    );
    let out_vr = run(&[
        vox_str,
        "--offline",
        "--missing",
        "replace",
        "-o",
        v_rep.to_str().expect("utf8"),
    ]);
    assert!(
        out_vr.status.success() && v_rep.exists(),
        "standalone voice --missing replace failed: {}",
        String::from_utf8_lossy(&out_vr.stderr)
    );
    assert!(
        !run(&[
            plug_str,
            "--strict",
            "--missing=ignore",
            "-o",
            p_ign.to_str().expect("utf8")
        ])
        .status
        .success(),
        "--strict + --missing=ignore must fail"
    );
    assert!(
        !run(&[
            plug_str,
            "--missing=bogus",
            "-o",
            p_ign.to_str().expect("utf8")
        ])
        .status
        .success(),
        "invalid --missing policy must fail"
    );
}

fn verify_seekable_frozen_stem_playback() {
    // 2-bar stem at 120 BPM (4.0 s): bar 1 (beats 0..4) plays low C3 (130.8 Hz),
    // bar 2 (beats 4..8) plays high C6 (1046.5 Hz). Seeking to beat 4.0 must play C6, not silence or C3!
    let two_bar_donor_src = r#"
bpm: 120
automix: off
vox = Sine(attack: 2ms, release: 10ms)
#a 2bars {
    vox [C3@0.9:1bar | C6@0.9:1bar]
}
song {
    #a
}
"#;
    let two_bar_neural_src = r#"
bpm: 120
automix: off
vox = Voice(model: #pocket_tts)
#a 2bars {
    vox [C3@0.9:1bar | C6@0.9:1bar]
}
song {
    #a
}
"#;
    let donor_compiled = compile(two_bar_donor_src);
    let donor_caps = donor_compiled.required_capabilities();
    let donor_graph = donor_compiled.graph.expect("donor compiles");
    let mut donor = project_tree(two_bar_donor_src);
    freeze_tracks_into_tree(
        &mut donor,
        &donor_graph,
        &donor_caps,
        &[String::from(TRACK)],
        SAMPLE_RATE,
        4.0,
    )
    .expect("freeze 2-bar stem");

    let mut tree = project_tree(two_bar_neural_src);
    let mut manifest = parse_tree_manifest(&tree).expect("manifest");
    manifest.audio_lock = parse_tree_manifest(&donor).expect("donor").audio_lock;
    manifest
        .audio_lock
        .frozen_stems
        .get_mut(TRACK)
        .expect("stem")
        .source_sha256_hex = compute_track_dependency_digest(&tree, TRACK);
    tree.manifest_json = serde_json::to_string_pretty(&manifest).expect("json");
    tree.samples.insert(
        String::from(STEM_PATH),
        donor.samples.get(STEM_PATH).expect("bytes").clone(),
    );

    let mut res = compile(two_bar_neural_src);
    let swapped = resolve_host_requirements(&mut res, &tree, MissingPolicy::Error, || {
        compile(two_bar_neural_src)
    })
    .expect("resolve seekable stem");
    assert_eq!(
        swapped,
        vec![(String::from(TRACK), String::from(STEM_PATH))],
        "diags={:?} audit={:?}",
        res.diagnostics,
        tonalang::workspace::audit_tree_audio_lock(&tree)
    );
    let froz_graph = res.graph.expect("frozen graph");

    // Reference: render full 4.0 s from beat 0, inspect steady window in bar 2 (`[2.2s .. 3.7s]`).
    let mut rt_full = AudioRuntime::new(SAMPLE_RATE);
    rt_full.load_graph(froz_graph.clone(), false);
    let (full_l, _) = rt_full.render_offline(4.0);
    let win_off = (0.2 * SAMPLE_RATE) as usize;
    let win_len = (1.5 * SAMPLE_RATE) as usize;
    let bar1_ref = &full_l[win_off..win_off + win_len];
    let ref_slice = &full_l
        [(2.0 * SAMPLE_RATE) as usize + win_off..(2.0 * SAMPLE_RATE) as usize + win_off + win_len];

    // Check 1: Cold `seek_to_beat(4.0)` + live `process()`.
    let mut rt_cold = AudioRuntime::new(SAMPLE_RATE);
    rt_cold.load_graph(froz_graph.clone(), false);
    rt_cold.seek_to_beat(4.0);
    rt_cold.play();
    let frames_2s = (2.0 * SAMPLE_RATE) as usize;
    let mut cold_l = vec![0.0_f32; frames_2s];
    let mut cold_r = vec![0.0_f32; frames_2s];
    for pos in (0..frames_2s).step_by(256) {
        let end = (pos + 256).min(frames_2s);
        rt_cold.process(&mut cold_l[pos..end], &mut cold_r[pos..end]);
    }
    let cold_slice = &cold_l[win_off..win_off + win_len];

    // Check 2: Warm `seek_to_beat_warm(4.0, 1.0)` AND `seek_to_beat_warm(4.0, 0.0)` (zero double-trigger).
    let mut rt_warm = AudioRuntime::new(SAMPLE_RATE);
    rt_warm.load_graph(froz_graph.clone(), false);
    rt_warm.seek_to_beat_warm(4.0, 1.0);
    let (warm_l, _) = rt_warm.render_offline(2.0);
    let warm_slice = &warm_l[win_off..win_off + win_len];

    let mut rt_zero = AudioRuntime::new(SAMPLE_RATE);
    rt_zero.load_graph(froz_graph, false);
    rt_zero.seek_to_beat_warm(4.0, 0.0);
    let (zero_l, _) = rt_zero.render_offline(2.0);
    let zero_slice = &zero_l[win_off..win_off + win_len];

    let max_lag_corr = |a: &[f32], b: &[f32]| -> f64 {
        let aa: f64 = a.iter().map(|x| f64::from(*x).powi(2)).sum();
        let bb: f64 = b.iter().map(|x| f64::from(*x).powi(2)).sum();
        let denom = (aa * bb).sqrt().max(1.0e-12);
        let mut best = 0.0_f64;
        for lag in -64_isize..=64 {
            let mut sum = 0.0_f64;
            for (i, &av) in a.iter().enumerate() {
                let j = i as isize + lag;
                if j >= 0 && (j as usize) < b.len() {
                    sum += f64::from(av) * f64::from(b[j as usize]);
                }
            }
            best = best.max(sum / denom);
        }
        best
    };
    assert!(
        max_lag_corr(bar1_ref, ref_slice) < 0.25,
        "bar 1 (C3) and bar 2 (C6) references must be distinct, corr={:.3}",
        max_lag_corr(bar1_ref, ref_slice)
    );
    let ref_rms = rms_peak(ref_slice, ref_slice).0;
    assert!(
        ref_rms > AUDIBLE_RMS_FLOOR,
        "bar 2 reference must be audible"
    );
    for (mode, cand) in [
        ("cold_seek", cold_slice),
        ("warm_seek_1beat", warm_slice),
        ("warm_seek_0beat", zero_slice),
    ] {
        let cand_rms = rms_peak(cand, cand).0;
        let corr_bar2 = max_lag_corr(cand, ref_slice);
        let corr_bar1 = max_lag_corr(cand, bar1_ref);
        let gain_db = 20.0 * (cand_rms / ref_rms).log10();
        assert!(
            cand_rms > AUDIBLE_RMS_FLOOR && corr_bar2 > 0.95 && corr_bar1 < 0.25,
            "{mode}: mid-song seek at beat 4.0 must match bar 2 (corr2={corr_bar2:.4}, corr1={corr_bar1:.4}, rms={cand_rms:.4})"
        );
        assert!(
            gain_db.abs() < 0.5,
            "{mode}: mid-song seek level must match reference without double-trigger, delta={gain_db:+.2} dB"
        );
    }
}

fn verify_dependency_scoped_stem_invalidation() {
    let multi_src = r#"
bpm: 128
scale: #minor
lfo_vox = Lfo(rate: 0.3hz)
vox = Voice(model: #pocket_tts)
hats = Drum(#hat)
lfo_vox * 0.2 -> vox.formant
mix {
    vox -2.0 pan: 0.0
    hats -5.0 pan: 0.2
}
#a 1bar {
    vox [C4:4 E4:4 G4:4 C5:4]
    hats [_ x _ x]
}
song {
    #a
}
"#;
    let tree = project_tree_with_fresh_stem(multi_src);

    // Editing `hats` in `tracks/hats.tona` and `mix` in `main.tona` MUST keep `vox`'s stem Fresh!
    let mut hats_edited = tree.clone();
    if let Some(hats_file) = hats_edited.track_files.get_mut("tracks/hats.tona") {
        *hats_file = hats_file.replace("[_ x _ x]", "[x x x x]");
    } else {
        hats_edited.main_source = hats_edited.main_source.replace("[_ x _ x]", "[x x x x]");
    }
    hats_edited.main_source = hats_edited
        .main_source
        .replace("vox -2.0 pan: 0.0", "vox -6.0 pan: -0.25");

    let mut fresh_res = compile(multi_src);
    let swapped =
        resolve_host_requirements(&mut fresh_res, &hats_edited, MissingPolicy::Error, || {
            compile(multi_src)
        })
        .expect("resolve after unrelated track & mix edit");
    assert_eq!(
        swapped,
        vec![(String::from(TRACK), String::from(STEM_PATH))],
        "editing `hats` or `mix` must NOT invalidate `vox` frozen stem"
    );
    assert!(!has_errors(&fresh_res));

    // Editing `lfo_vox` (which modulates `vox.formant`) MUST invalidate `vox` stem!
    let mut lfo_edited = tree;
    for content in
        std::iter::once(&mut lfo_edited.main_source).chain(lfo_edited.track_files.values_mut())
    {
        *content = content.replace("Lfo(rate: 0.3hz)", "Lfo(rate: 2.5hz)");
    }
    let mut stale_res = compile(multi_src);
    let stale_swapped =
        resolve_host_requirements(&mut stale_res, &lfo_edited, MissingPolicy::Error, || {
            compile(multi_src)
        })
        .expect("resolve after upstream modulator edit");
    assert_eq!(
        stale_swapped,
        Vec::new(),
        "editing upstream modulator `lfo_vox` must invalidate `vox` frozen stem"
    );
    assert!(stale_res.graph.is_none());
    assert!(
        stale_res.diagnostics.iter().any(|d| {
            d.severity == SEVERITY_WARNING
                && d.code == Some(DiagnosticCode::HostCapabilityUnavailable)
                && d.message.contains("is stale")
        }),
        "skipped stale stem must emit a W011 warning: {:?}",
        stale_res.diagnostics
    );
}

#[cfg(feature = "server")]
fn verify_studio_ffi_missing_policy_and_bundle_import() {
    use tonalang::{
        ffi::{StudioBridgeRequest, StudioBridgeResponse, TonaNativeStudioInstance},
        workspace::package_project_tree_bundle_v3,
    };

    let studio_dir = tempfile::tempdir().expect("studio tempdir");
    let inst = TonaNativeStudioInstance::new(SAMPLE_RATE, studio_dir.path().to_path_buf())
        .expect("create studio instance");

    // 1. Default Error policy holds Last-Known-Good on missing plugin and surfaces error in lens.
    let err_resp = inst.execute_command(StudioBridgeRequest::LoadScript {
        code: String::from(MISSING_PLUGIN_INST_SRC),
        quantized: false,
    });
    match err_resp {
        StudioBridgeResponse::DocumentUpdated {
            holding_last_known_good,
            lens,
            ..
        } => {
            assert!(
                holding_last_known_good,
                "default Error policy must hold LKG on missing plugin"
            );
            assert!(
                lens.diagnostics
                    .iter()
                    .any(|d| d.severity == SEVERITY_ERROR)
            );
        }
        other => panic!("expected DocumentUpdated, got {other:?}"),
    }

    // 2. GetMissingCapabilities reports policy="error" and unavailable_plugin_count=1.
    match inst.execute_command(StudioBridgeRequest::GetMissingCapabilities { code: None }) {
        StudioBridgeResponse::CapabilitiesReport {
            missing_policy,
            capabilities,
            ..
        } => {
            assert_eq!(missing_policy, "error");
            assert_eq!(capabilities.unavailable_plugin_count, 1);
        }
        other => panic!("expected CapabilitiesReport, got {other:?}"),
    }

    // 3. SetMissingPolicy("ignore") clears LKG error and renders pure silence.
    match inst.execute_command(StudioBridgeRequest::SetMissingPolicy {
        policy: String::from("ignore"),
    }) {
        StudioBridgeResponse::DocumentUpdated {
            holding_last_known_good,
            lens,
            ..
        } => {
            assert!(!holding_last_known_good, "{:?}", lens.diagnostics);
            assert!(
                lens.diagnostics
                    .iter()
                    .all(|d| d.severity != SEVERITY_ERROR)
            );
        }
        other => panic!("expected DocumentUpdated, got {other:?}"),
    }
    let (_, ign_l, ign_r) = inst
        .render_source_with_session_samples(None, 0.5)
        .expect("render under ignore");
    assert!(rms_peak(&ign_l, &ign_r).1 <= SILENCE_PEAK_CEILING);
    match inst.execute_command(StudioBridgeRequest::RenderOfflineAudio {
        duration_seconds: Some(0.5),
        track_id: None,
        bit_depth: Some(16),
        sample_rate: Some(SAMPLE_RATE as u32),
        start_beat: None,
        end_beat: None,
        section_name: None,
    }) {
        StudioBridgeResponse::OfflineAudioRendered {
            wav_bytes,
            left,
            right,
            ..
        } => {
            assert!(wav_bytes.len() > 44);
            assert!(rms_peak(&left, &right).1 <= SILENCE_PEAK_CEILING);
        }
        other => panic!("expected OfflineAudioRendered under ignore, got {other:?}"),
    }

    // 4. SetMissingPolicy("replace") renders audible best-effort replacement (live + offline WAV).
    let _rep = inst.execute_command(StudioBridgeRequest::SetMissingPolicy {
        policy: String::from("replace"),
    });
    let (_, rep_l, rep_r) = inst
        .render_source_with_session_samples(None, 0.5)
        .expect("render under replace");
    assert!(rms_peak(&rep_l, &rep_r).0 > AUDIBLE_RMS_FLOOR);
    match inst.execute_command(StudioBridgeRequest::RenderOfflineAudio {
        duration_seconds: Some(0.5),
        track_id: None,
        bit_depth: Some(16),
        sample_rate: Some(SAMPLE_RATE as u32),
        start_beat: None,
        end_beat: None,
        section_name: None,
    }) {
        StudioBridgeResponse::OfflineAudioRendered { left, right, .. } => {
            assert!(rms_peak(&left, &right).0 > AUDIBLE_RMS_FLOOR);
        }
        other => panic!("expected OfflineAudioRendered under replace, got {other:?}"),
    }

    // 5. Return to strict Error policy, import a `.tona` v3 bundle carrying a fresh `LosslessFlac24`
    //    frozen stem for `vox = Voice(model: #pocket_tts)`, verify Studio plays, exports (master
    //    AND isolated `vox` stem), mirrors to `storage_dir`, and re-exports lossless `audio_lock`!
    let _back = inst.execute_command(StudioBridgeRequest::SetMissingPolicy {
        policy: String::from("error"),
    });
    let bundle_tree = project_tree_with_fresh_stem(NEURAL_SRC);
    let expected_flac = bundle_tree.samples.get(STEM_PATH).expect("flac").clone();
    let bundle_bytes = package_project_tree_bundle_v3(&bundle_tree).expect("package v3 bundle");
    match inst.execute_command(StudioBridgeRequest::ImportSeekableTonaBundleV3 { bundle_bytes }) {
        StudioBridgeResponse::DocumentUpdated {
            holding_last_known_good,
            lens,
            ..
        } => {
            assert!(
                !holding_last_known_good,
                "imported v3 bundle with fresh frozen stem must load cleanly: {:?}",
                lens.diagnostics
            );
            assert!(
                lens.diagnostics
                    .iter()
                    .all(|d| d.severity != SEVERITY_ERROR)
            );
        }
        other => panic!("expected DocumentUpdated on bundle import, got {other:?}"),
    }
    assert!(
        studio_dir.path().join("project.json").is_file(),
        "imported project.json must mirror to storage_dir for native push-port"
    );
    assert_eq!(
        std::fs::read(studio_dir.path().join(STEM_PATH)).expect("mirrored flac"),
        expected_flac
    );
    for tid in [None, Some(String::from(TRACK))] {
        match inst.execute_command(StudioBridgeRequest::RenderOfflineAudio {
            duration_seconds: Some(0.5),
            track_id: tid.clone(),
            bit_depth: Some(16),
            sample_rate: Some(SAMPLE_RATE as u32),
            start_beat: None,
            end_beat: None,
            section_name: None,
        }) {
            StudioBridgeResponse::OfflineAudioRendered { left, right, .. } => {
                assert!(
                    rms_peak(&left, &right).0 > AUDIBLE_RMS_FLOOR,
                    "offline export for track_id={tid:?} must render audible frozen stem"
                );
            }
            other => panic!("expected OfflineAudioRendered for {tid:?}, got {other:?}"),
        }
    }
    match inst.execute_command(StudioBridgeRequest::ExportSeekableTonaBundleV3 {
        session_hash: None,
        revision: None,
    }) {
        StudioBridgeResponse::TonaBundleV3Exported { bundle_bytes, .. } => {
            let reexported = tonalang::workspace::unpack_tona_bundle_v3_to_tree(&bundle_bytes)
                .expect("unpack re-exported v3 bundle");
            let re_manifest = parse_tree_manifest(&reexported).expect("re-exported manifest");
            assert!(re_manifest.audio_lock.frozen_stems.contains_key(TRACK));
            assert_eq!(reexported.samples.get(STEM_PATH), Some(&expected_flac));
        }
        other => panic!("expected TonaBundleV3Exported, got {other:?}"),
    }

    // 6. Cold restart on the same `storage_dir` hydrates persisted `frozen/*.flac` + `audio_lock`,
    //    and importing a clean bundle without frozen stems purges mirrored `storage_dir/frozen/`.
    drop(inst);
    let reopened = TonaNativeStudioInstance::new(SAMPLE_RATE, studio_dir.path().to_path_buf())
        .expect("reopen studio instance");
    let (_, re_l, re_r) = reopened
        .render_source_with_session_samples(None, 0.5)
        .expect("render reopened frozen session");
    assert!(rms_peak(&re_l, &re_r).0 > AUDIBLE_RMS_FLOOR);

    let clean_tree = project_tree(PORTABLE_SRC);
    let clean_bundle = package_project_tree_bundle_v3(&clean_tree).expect("package clean bundle");
    let _clean_resp = reopened.execute_command(StudioBridgeRequest::ImportSeekableTonaBundleV3 {
        bundle_bytes: clean_bundle,
    });
    assert!(
        !studio_dir.path().join(STEM_PATH).exists(),
        "importing a bundle without frozen stems must purge prior mirrored frozen/ files"
    );
}

#[test]
fn host_requirement_resolution_and_missing_policy_matrix() {
    let empty_models = tempfile::tempdir().expect("tempdir");
    let empty_path = empty_models.path().to_str().expect("utf8 tempdir");
    // SAFETY: single test entry point in this integration test binary.
    unsafe {
        std::env::set_var(ENV_FLM_MODEL_DIR, empty_path);
        std::env::set_var(ENV_FLM_VOICE_CACHE_DIR, empty_path);
        std::env::remove_var(ENV_FLM_VOICE_MODEL);
        std::env::remove_var(ENV_FLM_SERVE_URL);
    }

    verify_policy_parsing_and_scope_unwind();
    verify_neural_voice_resolution();
    verify_plugin_resolution();
    verify_unavailable_tracks_cannot_be_frozen();
    verify_seekable_frozen_stem_playback();
    verify_dependency_scoped_stem_invalidation();
    verify_cli_standalone_script_missing_flag(empty_path);
    #[cfg(feature = "server")]
    verify_studio_ffi_missing_policy_and_bundle_import();
}
