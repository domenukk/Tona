//! `ML.69a` Gate R integration tests covering all 8 remediated `ml69_spec_audit_report.md` findings:
//! - `F-05`: `over`-less 2-value and multi-segment section ramps (`lead.cutoff 200hz -> 8khz`)
//! - `F-06`: Section macro `=`, 1-value `->`, 2-value `0.0 -> 1.0` ramps, and Order-4 above-track binding equivalence
//! - `F-07`: `C3(gain: -12db)` & `C3(gain: 0.25)` step parameter locks + next-step baseline restoration
//! - `F-08`: `tona-render --stems <DIR>` per-mixer-channel `.wav` export + `--help` + `--export-stems` backwards compatibility
//! - `F-09`: Non-duplicated `'lead.cutoff'` lane-vs-section warning + zero-duration section `=` snap override
//! - `F-02`: `tona_fmt_fix` on `|>`, `arrange [#a, #b]`, `[k s] > Bus()`, `PARAM_ALIASES` (word-boundary safe), `x -> body` lambdas, `.legato()`/`.staccato()`/`.slices()`/`.zdf()`/`.svf()`/`.pitchlock()`/`#neural`/`#ferrislm`/`macro p = [...]`, preserving `kick > bass.compress.sidechain`
//! - `F-12.5`: `--export-melody` / `extract_symbolic_melody_report` emitting canonical `~` ties instead of `-`
//! - `F-11` & `F-12`: `SPEC.md` (< 1,180 lines), `GRAMMAR.md`, and `docs/reference/{modules,diagnostics,shader_builtins,undocumented_names}.md` SSOT parity

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

use tonalang::{
    compile,
    formatter::tona_fmt_fix,
    runtime::AudioRuntime,
    stem_export::extract_symbolic_melody_report,
    types::constants::{SEVERITY_ERROR, SEVERITY_WARNING},
};

const TEST_SAMPLE_RATE: f32 = 48_000.0;

fn render_pcm(script: &str, duration_secs: f32) -> (Vec<f32>, Vec<f32>) {
    let res = compile(script);
    let errors: Vec<_> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR)
        .collect();
    assert!(
        errors.is_empty(),
        "Expected 0 compile errors, got: {errors:?}\nScript:\n{script}"
    );
    let graph = res.graph.expect("compiled graph");
    let mut runtime = AudioRuntime::new(TEST_SAMPLE_RATE);
    runtime.load_graph(graph, false);
    runtime.render_offline(duration_secs)
}

fn slice_rms(samples: &[f32], start_sec: f32, end_sec: f32) -> f32 {
    let s = ((start_sec * TEST_SAMPLE_RATE) as usize).min(samples.len());
    let e = ((end_sec * TEST_SAMPLE_RATE) as usize).min(samples.len());
    if e <= s {
        return 0.0;
    }
    let energy: f64 = samples[s..e]
        .iter()
        .map(|&x| {
            let v = f64::from(x);
            v * v
        })
        .sum();
    (energy / ((e - s) as f64)).sqrt() as f32
}

/// First-difference RMS over signal RMS: monotonically increases with LPF cutoff frequency.
fn hf_brightness_ratio(samples: &[f32], start_sec: f32, end_sec: f32) -> f32 {
    let s = ((start_sec * TEST_SAMPLE_RATE) as usize).min(samples.len());
    let e = ((end_sec * TEST_SAMPLE_RATE) as usize).min(samples.len());
    if e <= s + 2 {
        return 0.0;
    }
    let sig_rms = slice_rms(samples, start_sec, end_sec);
    if sig_rms <= 1e-6 {
        return 0.0;
    }
    let diff_energy: f64 = samples[s..e]
        .windows(2)
        .map(|w| {
            let d = f64::from(w[1] - w[0]);
            d * d
        })
        .sum();
    let diff_rms = (diff_energy / ((e - s - 1) as f64)).sqrt() as f32;
    diff_rms / sig_rms
}

fn temp_test_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("tona_ml69a_{tag}_{}", std::process::id()));
    if dir.exists() {
        fs::remove_dir_all(&dir).expect("clean stale temp_test_dir");
    }
    fs::create_dir_all(&dir).expect("create temp_test_dir");
    dir
}

#[test]
fn f05_overless_two_value_and_multisegment_section_ramp_sweeps_pcm_spectrum() {
    let two_val_src = r"
bpm: 120
mastering: #raw
automix: false
lead = Saw(cutoff: 200hz, res: 0.2)

#intro 4bars {
    lead [C2:4bars]
    lead.cutoff 200hz -> 8khz
}
";
    let res = compile(two_val_src);
    assert!(
        res.diagnostics.is_empty(),
        "F-05: over-less 2-value section ramp must compile with 0 diagnostics, got: {:?}",
        res.diagnostics
    );
    let (left, _) = render_pcm(two_val_src, 8.0);
    let hf_b1 = hf_brightness_ratio(&left, 0.2, 1.8);
    let hf_b4 = hf_brightness_ratio(&left, 6.2, 7.8);
    assert!(
        hf_b4 > hf_b1 * 2.5,
        "F-05: over-less `lead.cutoff 200hz -> 8khz` across 4 bars must sweep spectrum upward (bar1={hf_b1:.4}, bar4={hf_b4:.4})"
    );

    let multiseg_src = r"
bpm: 120
mastering: #raw
automix: false
lead = Saw(cutoff: 300hz, res: 0.2)

#build 4bars {
    lead [C2:4bars]
    lead.cutoff 300hz -> 8khz over 2bars -> 400hz
}
";
    let ms_res = compile(multiseg_src);
    assert!(
        ms_res.diagnostics.is_empty(),
        "F-05: multi-segment ramp with trailing over-less segment must compile cleanly, got: {:?}",
        ms_res.diagnostics
    );
    let (ms_left, _) = render_pcm(multiseg_src, 8.0);
    let ms_b1 = hf_brightness_ratio(&ms_left, 0.1, 0.9);
    let ms_peak = hf_brightness_ratio(&ms_left, 3.5, 4.3);
    let ms_end = hf_brightness_ratio(&ms_left, 7.1, 7.9);
    assert!(
        ms_peak > ms_b1 * 2.0 && ms_peak > ms_end * 1.5,
        "F-05: `300hz -> 8khz over 2bars -> 400hz` must peak near bar 2 and sweep back down in bars 3..4 (start={ms_b1:.4}, mid={ms_peak:.4}, end={ms_end:.4})"
    );
}

#[test]
fn f06_section_macro_set_and_ramps_and_order4_above_track_equivalence() {
    let order4_above = r"
bpm: 120
mastering: #raw
automix: false
macro energy = 0.5 { lead.cutoff: 400hz..6khz }
lead = Saw(cutoff: 200hz, res: 0.2)
#a 1bar { lead [C2:1bar] }
";
    let below_track = r"
bpm: 120
mastering: #raw
automix: false
lead = Saw(cutoff: 200hz, res: 0.2)
macro energy = 0.5 { lead.cutoff: 400hz..6khz }
#a 1bar { lead [C2:1bar] }
";
    let g_above = compile(order4_above).graph.expect("g_above");
    let g_below = compile(below_track).graph.expect("g_below");
    let cut_above = g_above.nodes["lead"].params["cutoff"]
        .as_f64()
        .unwrap_or(0.0);
    let cut_below = g_below.nodes["lead"].params["cutoff"]
        .as_f64()
        .unwrap_or(0.0);
    let expected_mid = 400.0 * (6000.0_f64 / 400.0).powf(0.5);
    assert!(
        (cut_above - expected_mid).abs() < 1.0 && (cut_above - cut_below).abs() < 1e-4,
        "F-06: Order-4 macro above track must set initial cutoff to {expected_mid:.2} Hz matching below-track macro (above={cut_above:.2}, below={cut_below:.2})"
    );

    // 2-value section macro ramp (`energy 0.0 -> 1.0 over 4bars`), 1-value (`energy -> 1.0 over 4bars`), and over-less (`energy 0.0 -> 1.0`)
    for (label, ramp_stmt) in [
        ("2-value with over", "energy 0.0 -> 1.0 over 4bars"),
        ("1-value with over", "energy -> 1.0 over 4bars"),
        ("2-value over-less", "energy 0.0 -> 1.0"),
    ] {
        let src = format!(
            r#"bpm: 120
mastering: #raw
automix: false
macro energy = 0.0 {{ lead.cutoff: 250hz..8khz, lead.tape.drive: 0.1..0.7 }}
lead = Saw(cutoff: 250hz).tape(0.1)
#intro 4bars {{
    lead [C2:4bars]
    {ramp_stmt}
}}
"#
        );
        let res = compile(&src);
        assert!(
            res.diagnostics.is_empty(),
            "F-06 ({label}): expected 0 diagnostics, got: {:?}",
            res.diagnostics
        );
        let (left, _) = render_pcm(&src, 8.0);
        let b1 = hf_brightness_ratio(&left, 0.2, 1.8);
        let b4 = hf_brightness_ratio(&left, 6.2, 7.8);
        assert!(
            b4 > b1 * 2.2,
            "F-06 ({label}): macro section ramp `{ramp_stmt}` must sweep spectrum upward (bar1={b1:.4}, bar4={b4:.4})"
        );
    }

    // Section `=` macro set (`energy = 1.0` in `#drop`)
    let set_src = r"
bpm: 120
mastering: #raw
automix: false
macro energy = 0.0 { lead.cutoff: 250hz..8khz }
lead = Saw(cutoff: 250hz)
#intro 2bars {
    energy = 0.0
    lead [C2:2bars]
}
#drop 2bars {
    energy = 1.0
    lead [C2:2bars]
}
";
    let (set_l, _) = render_pcm(set_src, 8.0);
    let hf_intro = hf_brightness_ratio(&set_l, 0.5, 3.5);
    let hf_drop = hf_brightness_ratio(&set_l, 4.5, 7.5);
    assert!(
        hf_drop > hf_intro * 2.5,
        "F-06: `energy = 1.0` inside #drop must jump bound lead.cutoff to 8khz (intro={hf_intro:.4}, drop={hf_drop:.4})"
    );
}

#[test]
fn f07_step_lock_gain_db_and_linear_reduces_single_step_and_restores_next_step() {
    let unlocked_src = r"
bpm: 120
mastering: #raw
automix: false
lead = Saw(cutoff: 3khz, attack: 2ms, decay: 80ms, sustain: 0.8, release: 15ms)
#a 1bar {
    lead [C3 _ _ _  C3 _ _ _  C3 _ _ _  C3 _ _ _]
}
";
    let locked_src = r"
bpm: 120
mastering: #raw
automix: false
lead = Saw(cutoff: 3khz, attack: 2ms, decay: 80ms, sustain: 0.8, release: 15ms)
#a 1bar {
    lead [C3(gain: -12db) _ _ _  C3 _ _ _  C3(gain: 0.25) _ _ _  C3 _ _ _]
}
";
    let (ref_l, _) = render_pcm(unlocked_src, 2.0);
    let (loc_l, _) = render_pcm(locked_src, 2.0);

    let ref_b0 = slice_rms(&ref_l, 0.0, 0.40);
    let ref_b1 = slice_rms(&ref_l, 0.5, 0.90);
    let ref_b2 = slice_rms(&ref_l, 1.0, 1.40);
    let ref_b3 = slice_rms(&ref_l, 1.5, 1.90);

    let loc_b0 = slice_rms(&loc_l, 0.0, 0.40);
    let loc_b1 = slice_rms(&loc_l, 0.5, 0.90);
    let loc_b2 = slice_rms(&loc_l, 1.0, 1.40);
    let loc_b3 = slice_rms(&loc_l, 1.5, 1.90);

    let ratio_db = loc_b0 / ref_b0.max(1e-6);
    let ratio_restore_1 = loc_b1 / ref_b1.max(1e-6);
    let ratio_lin = loc_b2 / ref_b2.max(1e-6);
    let ratio_restore_3 = loc_b3 / ref_b3.max(1e-6);

    assert!(
        (0.20..=0.30).contains(&ratio_db),
        "F-07: `C3(gain: -12db)` must attenuate step amplitude to ~0.251x (got ratio={ratio_db:.4}, loc={loc_b0:.5}, ref={ref_b0:.5})"
    );
    assert!(
        (0.97..=1.03).contains(&ratio_restore_1),
        "F-07: unlocked step after `gain: -12db` must restore baseline gain (got ratio={ratio_restore_1:.4})"
    );
    assert!(
        (0.20..=0.30).contains(&ratio_lin),
        "F-07: `C3(gain: 0.25)` must attenuate step amplitude to ~0.25x (got ratio={ratio_lin:.4})"
    );
    assert!(
        (0.97..=1.03).contains(&ratio_restore_3),
        "F-07: unlocked step after `gain: 0.25` must restore baseline gain (got ratio={ratio_restore_3:.4})"
    );
}

#[test]
fn f08_tona_render_stems_exports_one_wav_per_mixer_channel_and_preserves_legacy_flags() {
    let bin = env!("CARGO_BIN_EXE_tona-render");
    let help_out = Command::new(bin)
        .arg("--help")
        .output()
        .expect("run tona-render --help");
    assert!(help_out.status.success());
    let help_stdout = String::from_utf8_lossy(&help_out.stdout);
    assert!(
        help_stdout.contains("--stems"),
        "F-08: `tona-render --help` must document `--stems <DIR>`, got:\n{help_stdout}"
    );

    let work_dir = temp_test_dir("stems");
    let song_path = work_dir.join("song.tona");
    let stems_dir = work_dir.join("mixer_stems");
    let legacy_dir = work_dir.join("legacy_stems");
    let song_src = r"
bpm: 120
kick  = Drum(#kick)
snare = Drum(#snare)
drums = Bus(kick, snare).compress(ratio: 3, thresh: -14db)
bass  = Saw(cutoff: 400hz)
lead  = Pulse(cutoff: 2khz)
space = Bus().reverb(room: 0.85)

mix {
    drums -1db
    bass  -4db
    lead  -6db  space: -8db
    space -8db
}

#main 1bar {
    kick  [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    snare [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]
    bass  [C2 _ C2 _  G1 _ Bb1 _]
    lead  [C4 Eb4 G4 Bb4  C5 Bb4 G4 Eb4]
}
";
    fs::write(&song_path, song_src).expect("write song.tona");

    let stems_out = Command::new(bin)
        .arg(&song_path)
        .arg("--stems")
        .arg(&stems_dir)
        .arg("-d")
        .arg("1.0")
        .output()
        .expect("run tona-render --stems");
    assert!(
        stems_out.status.success(),
        "F-08: `tona-render --stems` failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&stems_out.stdout),
        String::from_utf8_lossy(&stems_out.stderr)
    );

    for ch in ["drums", "bass", "lead", "space"] {
        let wav_path = stems_dir.join(format!("{ch}.wav"));
        assert!(
            wav_path.is_file(),
            "F-08: expected mixer channel stem `{}` to be written in {:?}",
            wav_path.display(),
            fs::read_dir(&stems_dir)
                .expect("read stems_dir")
                .filter_map(Result::ok)
                .map(|e| e.file_name())
                .collect::<Vec<_>>()
        );
        let meta = fs::metadata(&wav_path).expect("stem wav metadata");
        assert!(
            meta.len() > 1000,
            "F-08: `{ch}.wav` must contain rendered audio frames"
        );
    }
    for sub_member in ["kick", "snare"] {
        assert!(
            !stems_dir.join(format!("{sub_member}.wav")).exists(),
            "F-08: sub-bus member `{sub_member}` is routed into `drums` bus, not a standalone mixer channel"
        );
    }

    // Backwards compatibility: `--export-stems` still writes `instruments_report.json`
    let legacy_out = Command::new(bin)
        .arg(&song_path)
        .arg("--export-stems")
        .arg(&legacy_dir)
        .arg("-d")
        .arg("0.5")
        .output()
        .expect("run tona-render --export-stems");
    assert!(legacy_out.status.success());
    assert!(
        legacy_dir.join("instruments_report.json").is_file(),
        "F-08: `--export-stems` must remain 100% backwards compatible"
    );

    fs::remove_dir_all(&work_dir).expect("clean work_dir");
}

#[test]
fn f09_lane_vs_section_overlap_warning_target_name_and_zero_duration_snap_override() {
    let ramp_conflict = r"
bpm: 120
lead = Saw(cutoff: 400hz)
#a 4bars {
    lead [C3:4bars]
    lead.cutoff 400hz -> 4khz over 4bars
}
song {
    #a
    lead.cutoff 1: 800hz  5: 2khz
}
";
    let ramp_res = compile(ramp_conflict);
    let warn_msgs: Vec<&str> = ramp_res
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_WARNING)
        .map(|d| d.message.as_str())
        .collect();
    assert!(
        warn_msgs
            .iter()
            .any(|m| m.contains("Overlapping automation for 'lead.cutoff'"))
            && !warn_msgs.iter().any(|m| m.contains("lead.cutoff.cutoff")),
        "F-09: warning must name `'lead.cutoff'` without duplicated `.cutoff`, got: {warn_msgs:?}"
    );

    let snap_conflict = r"
bpm: 120
lead = Saw(cutoff: 400hz)
#a 4bars {
    lead [C3:4bars]
}
#b 4bars {
    lead.cutoff = 6khz
    lead [C3:4bars]
}
song {
    #a
    #b
    lead.cutoff 5: 200hz  9: 200hz
}
";
    let snap_res = compile(snap_conflict);
    assert!(
        snap_res.diagnostics.iter().any(|d| {
            d.severity == SEVERITY_WARNING
                && d.message
                    .contains("Overlapping automation for 'lead.cutoff'")
        }),
        "F-09: section `lead.cutoff = 6khz` inside lane span [16.0, 32.0] must emit overlap warning, got: {:?}",
        snap_res.diagnostics
    );
    let snap_graph = snap_res.graph.expect("snap_graph");
    assert_eq!(
        snap_graph.param_at_beat("lead", "cutoff", 16.0),
        Some(200.0),
        "F-09: `song` lane must override and remove conflicting zero-duration section `=` snap at beat 16.0"
    );
}

#[test]
fn f02_tona_fmt_fix_pipe_forward_arrange_bus_aliases_lambdas_methods_and_sidechain_safety() {
    let legacy = r#"
bpm: 124
root: C3
scale: #minor
macro p = [C3 _ E3 G3]
k = Drum(#kick, dec: 200ms, vol: -2db)
s = Drum(#snare, level: -3db, amp: -1db)
drums = [k s] > Bus()
lead = Saw(cut: 1.2khz, att: 10ms, sus: 0.7, rel: 250ms, volume: -4db) |> Reverb(0.3)
pad = PolySynth().zdf(900hz, res: 0.3).svf(1.8khz)
singer = Voice(backend: #neural).pitchlock(#scale, retune: 0.8)
choir = Voice(model: #ferrislm)
brk = Sample("breaks/think.wav").slices(8)
visuals = VideoOut(palette: #cyberpunk)
kick > bass.compress.sidechain

#verse 4bars {
    lead p.filter(x -> x >= E3).legato()
    pad [Cm9:4bars].staccato()
}
arrange [#verse]
"#;

    let fixed = tona_fmt_fix(legacy);
    assert!(
        !fixed.contains("|."),
        "F-02: `|>` must never corrupt into `|.`: {fixed}"
    );
    assert!(
        fixed.contains(".reverb(0.3)"),
        "F-02: `Saw(...) |> Reverb(0.3)` must rewrite to `.reverb(0.3)`: {fixed}"
    );
    assert!(
        fixed.contains("drums") && fixed.contains("Bus(k, s)"),
        "F-02: `[k s] > Bus()` must rewrite to `Bus(k, s)`: {fixed}"
    );
    assert!(
        fixed.contains("cutoff: 1.2khz")
            && fixed.contains("attack: 10ms")
            && fixed.contains("sustain: 0.7")
            && fixed.contains("release: 250ms")
            && fixed.contains("decay: 200ms")
            && !fixed.contains("cut:")
            && !fixed.contains("att:")
            && !fixed.contains("sus:")
            && !fixed.contains("rel:")
            && !fixed.contains("vol:")
            && !fixed.contains("volume:")
            && !fixed.contains("level:")
            && !fixed.contains("amp:"),
        "F-02: all parameter aliases must rewrite cleanly:\n{fixed}"
    );
    assert!(
        fixed.contains("Voice(model: #flm)")
            && !fixed.contains("#neural")
            && !fixed.contains("#ferrislm")
            && !fixed.contains("backend:"),
        "F-02: `Voice(backend: #neural)` and `model: #ferrislm` must rewrite to `Voice(model: #flm)`:\n{fixed}"
    );
    assert!(
        fixed.contains(".pitch_lock(#scale, speed: 0.8)") && !fixed.contains(".pitchlock("),
        "F-02: `.pitchlock(..., retune: 0.8)` must rewrite to `.pitch_lock(..., speed: 0.8)`:\n{fixed}"
    );
    assert!(
        fixed.contains("theme: #cyberpunk") && !fixed.contains("palette:"),
        "F-02: `VideoOut(palette:)` must rewrite to `theme:`:\n{fixed}"
    );
    assert!(
        fixed.contains(".slice(8)") && !fixed.contains(".slices("),
        "F-02: `.slices(8)` must rewrite to `.slice(8)`:\n{fixed}"
    );
    assert!(
        fixed.contains(".lpf(900hz, res: 0.3, type: #svf)")
            || fixed.contains(".lpf(900hz, res: 0.3)"),
        "F-02: `.zdf(...)` / `.svf(...)` must rewrite to `.lpf(...)`:\n{fixed}"
    );
    assert!(
        fixed.contains("x => x >= E3") && !fixed.contains("x -> x >= E3"),
        "F-02: `x -> x >= E3` inside `.filter(...)` must rewrite to `x => x >= E3`:\n{fixed}"
    );
    assert!(
        fixed.contains(".gate(0.95)") && fixed.contains(".gate(0.4)"),
        "F-02: `.legato()` and `.staccato()` must rewrite to `.gate(0.95)` and `.gate(0.4)`:\n{fixed}"
    );
    assert!(
        fixed.contains("p = [C3 _ E3 G3]") && !fixed.contains("macro p ="),
        "F-02: `macro p = [...]` must rewrite to `p = [...]`:\n{fixed}"
    );
    assert!(
        fixed.contains(
            r#"song {
    #verse
}"#
        ),
        "F-02: `arrange [#verse]` must rewrite to `song {{\\n    #verse\\n}}`:\n{fixed}"
    );
    assert!(
        fixed.contains("bass.compress.sidechain"),
        "F-02: explicit `.sidechain` routing must be preserved:\n{fixed}"
    );

    // Word-boundary safety check: `shortcut:` and `decel:` must NOT be mangled!
    let boundary_check = tona_fmt_fix("diva = Clap(\"Diva.clap\", shortcut: 1, decel: 0.5)\n");
    assert!(
        boundary_check.contains("shortcut: 1") && boundary_check.contains("decel: 0.5"),
        "F-02: word-boundary check failed (`shortcut:` / `decel:` mangled): {boundary_check}"
    );

    // Named-node `>` routing pipes must NOT be rewritten into dead `.` member-access chains!
    let named_pipe = tona_fmt_fix(
        r#"kick > kick_filter > master_mono
kick > bass_demask.sc
"#,
    );
    assert!(
        named_pipe.contains("kick > kick_filter > master_mono")
            && named_pipe.contains("kick > bass_demask.sc"),
        "F-02: named-node `>` routing pipes must be preserved verbatim, got:\n{named_pipe}"
    );
}

#[test]
fn f12_5_export_melody_emits_canonical_tilde_ties_not_removed_hyphens() {
    let src = r"
bpm: 120
lead = Saw()
#a 1bar {
    lead [C4 ~ ~ ~  Eb4 ~ G4 ~  _ _ _ _  _ _ _ _]
}
";
    let graph = compile(src).graph.expect("compiled melody graph");
    let report = extract_symbolic_melody_report(&graph, None);
    assert_eq!(report.tracks.len(), 1);
    let bar1 = &report.tracks[0].bars[0];
    assert_eq!(
        bar1.formatted_grid, "C4 ~ ~ ~  D#4 ~ G4 ~  _ _ _ _  _ _ _ _",
        "F-12.5: symbolic melody grid must emit canonical `~` ties rather than `-`"
    );
    assert!(
        !bar1.steps_16th.iter().any(|s| s == "-"),
        "F-12.5: steps_16th must contain zero `-` tie tokens: {:?}",
        bar1.steps_16th
    );
}

#[test]
fn f11_and_f12_spec_grammar_and_reference_docs_ssot_and_zero_removed_syntax() {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let repo_root = manifest_dir
        .parent()
        .and_then(Path::parent)
        .expect("workspace root");

    let spec_md = fs::read_to_string(manifest_dir.join("SPEC.md")).expect("read SPEC.md");
    let spec_lines = spec_md.lines().count();
    assert!(
        spec_lines < 1180,
        "F-12: SPEC.md must stay strictly < 1,180 lines (got {spec_lines})"
    );
    for filter_tag in [
        "#ladder12",
        "#ladder18",
        "#ladder24",
        "#sallen_key_hp",
        "#morph",
    ] {
        assert!(
            spec_md.contains(filter_tag),
            "F-12: SPEC.md §9 must document filter topology `{filter_tag}`"
        );
    }
    assert!(
        spec_md.contains("filter_type"),
        "F-12: SPEC.md §8.1 must document `filter_type` in common voice parameters"
    );
    for clip_prop in ["`warp:", "`bpm:", "`pitch:", "`reverse`", "`transition:"] {
        assert!(
            spec_md.contains(clip_prop),
            "F-12: SPEC.md §13.3 clip properties table must document {clip_prop}"
        );
    }

    // Both `->` and `>` must work cleanly on explicit `.sidechain` routing
    for op in ["->", ">"] {
        let sc_src = format!(
            r#"bpm: 120
kick = Drum(#kick)
bass = Saw().compress(ratio: 4, thresh: -18db)
kick {op} bass.compress.sidechain
#a 1bar {{
    kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    bass [C2:1bar]
}}
"#
        );
        let sc_res = compile(&sc_src);
        let sc_errs: Vec<_> = sc_res
            .diagnostics
            .iter()
            .filter(|d| d.severity == SEVERITY_ERROR)
            .collect();
        assert!(
            sc_errs.is_empty(),
            "F-12: `kick {op} bass.compress.sidechain` must compile without errors: {sc_errs:?}"
        );
    }

    let grammar_md = fs::read_to_string(manifest_dir.join("GRAMMAR.md")).expect("read GRAMMAR.md");
    assert!(
        !grammar_md.contains("KitDef"),
        "F-12: GRAMMAR.md must not retain removed `KitDef` EBNF production"
    );
    assert!(
        !grammar_md.contains("low_gain:") && !grammar_md.contains("high_gain:"),
        "F-12: GRAMMAR.md must use canonical `low:`/`high:` instead of `low_gain:`/`high_gain:`"
    );

    let modules_md =
        fs::read_to_string(repo_root.join("docs/reference/modules.md")).expect("read modules.md");
    let diagnostics_md = fs::read_to_string(repo_root.join("docs/reference/diagnostics.md"))
        .expect("read diagnostics.md");
    for dot_unit in [
        "90.ms", "-1.8.khz", "-3.db", "4.bars", "8.bars", "80.hz", "320.hz", "0.db", "-4.db",
        "-6.db",
    ] {
        assert!(
            !modules_md.contains(dot_unit) && !diagnostics_md.contains(dot_unit),
            "F-11: reference docs must contain zero dot-unit `{dot_unit}`"
        );
    }

    let shader_md = fs::read_to_string(repo_root.join("docs/reference/shader_builtins.md"))
        .expect("read shader_builtins.md");
    for stem_n in 1..=8 {
        let banned = format!("stem{stem_n}");
        assert!(
            !shader_md.contains(&banned),
            "F-11: shader_builtins.md must contain zero removed `{banned}` references"
        );
    }
    for required_shader_sym in [
        "sinh",
        "cosh",
        "tanh",
        "exp2",
        "log2",
        "saturate",
        "iq_palette",
        "rot_x",
        "rot_y",
        "rot_z",
        "fold_radial3",
        "repeat3",
        "twist3",
        "bend3",
        "sd_hex",
        "sd_polygon",
        "sd_segment",
        "sd_cube",
        "sd_octahedron",
        "sd_hex_prism",
        "sd_cylinder",
        "sd_capsule",
        "chladni",
        "starfield",
        "neon_grid",
        "wave_l",
        "wave_r",
        "gate",
        "kaleidoscope",
    ] {
        assert!(
            shader_md.contains(&format!("`{required_shader_sym}`")),
            "F-11: shader_builtins.md must document `{required_shader_sym}` from visual_shader SSOT"
        );
    }

    let undoc_md = fs::read_to_string(repo_root.join("docs/reference/undocumented_names.md"))
        .expect("read undocumented_names.md");
    for removed_sym in [
        "clip_fade",
        "clip_gain",
        "clip_mute",
        "clip_slip",
        "gain_db",
        "tempo_ramp",
        "play_chords",
    ] {
        assert!(
            !undoc_md.contains(removed_sym),
            "F-11: undocumented_names.md must exclude removed Appendix B spelling `{removed_sym}`"
        );
    }
}
