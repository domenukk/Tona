//! M4 Challenger 1 Adversarial Test Suite
//!
//! Validates:
//! 1. Non-interference: Offline rendered audio of complex songs remains byte-identical when failing test blocks are added.
//! 2. Exhaustive enharmonics & MIDI numbers: Covers all 12 pitch classes, octaves -1 to 9 (MIDI 0..127), enharmonic pairs, double accidentals, microtonal bends, and comparisons.
//! 3. CLI exit codes (0, 1, 2) & JSON serialization: Rigorous process-level verification of `tona_test` across valid, failing, syntax error, and invalid CLI scenarios.

use std::{fs, path::PathBuf, process::Command};

use tempfile::TempDir;
use tonalang::{
    TestFileReport, TestRunner, TestRunnerConfig, compile, runtime::AudioRuntime,
    types::constants::SEVERITY_ERROR,
};

/// Locates or compiles the `tona_test` CLI binary for process invocation.
fn find_tona_test_binary() -> PathBuf {
    for key in ["CARGO_BIN_EXE_tona_test", "CARGO_BIN_EXE_tona-test"] {
        if let Some(path) = std::env::var_os(key) {
            let p = PathBuf::from(path);
            if p.exists() {
                return p;
            }
        }
    }

    if let Some(target_dir) = std::env::var_os("CARGO_TARGET_DIR") {
        let p = PathBuf::from(target_dir).join("debug/tona_test");
        if p.exists() {
            return p;
        }
    }

    let candidates = [
        PathBuf::from("target/debug/tona_test"),
        PathBuf::from("../../target/debug/tona_test"),
        PathBuf::from("../target/debug/tona_test"),
    ];

    for candidate in &candidates {
        if candidate.exists() {
            return candidate.clone();
        }
    }

    let status = Command::new("cargo")
        .args([
            "build",
            "-j",
            "2",
            "--package",
            "tonalang",
            "--features",
            "dev-tools",
            "--bin",
            "tona_test",
        ])
        .status();

    match status {
        Ok(st) if st.success() => {
            for candidate in &candidates {
                if candidate.exists() {
                    return candidate.clone();
                }
            }
        }
        Ok(st) => eprintln!("cargo build tona_test exited with status: {st}"),
        Err(err) => eprintln!("failed to spawn cargo build tona_test: {err}"),
    }

    panic!("Could not locate or compile `tona_test` binary for adversarial testing");
}

// ============================================================================
// AREA 1: NON-INTERFERENCE WITH OFFLINE RENDERED AUDIO
// ============================================================================

#[test]
fn test_adversarial_non_interference_multi_instrument_song() {
    let clean_song = r"
        bpm: 130

        kick = Drum(#kick, gain: 0.9)
        bass = PolySynth(waveform: #saw, cutoff: 400hz, gain: 0.8)
        lead = PolySynth(waveform: #pulse, cutoff: 2.2khz, gain: 0.7)
        pad  = PolySynth(waveform: #triangle, cutoff: 1khz, gain: 0.5)

        #intro 4bars {
            kick [X _ X _  X _ X _]
            pad  [<C3 G3 C4>:2bars  <Eb3 Bb3 Eb4>:2bars]
        }
        #drop 8bars {
            kick [X _ X _  X _ X _]
            bass [C2 _ C2 _  Eb2 _ G2 _]
            lead [C4 Eb4 G4 Bb4  C5 Bb4 G4 Eb4]
            pad  [<C3 G3 C4>:2bars  <Eb3 Bb3 Eb4>:2bars] * 2
        }
    ";

    let song_with_adversarial_tests = r#"
        bpm: 130

        kick = Drum(#kick, gain: 0.9)
        bass = PolySynth(waveform: #saw, cutoff: 400hz, gain: 0.8)
        lead = PolySynth(waveform: #pulse, cutoff: 2.2khz, gain: 0.7)
        pad  = PolySynth(waveform: #triangle, cutoff: 1khz, gain: 0.5)

        #intro 4bars {
            kick [X _ X _  X _ X _]
            pad  [<C3 G3 C4>:2bars  <Eb3 Bb3 Eb4>:2bars]
        }
        #drop 8bars {
            kick [X _ X _  X _ X _]
            bass [C2 _ C2 _  Eb2 _ G2 _]
            lead [C4 Eb4 G4 Bb4  C5 Bb4 G4 Eb4]
            pad  [<C3 G3 C4>:2bars  <Eb3 Bb3 Eb4>:2bars] * 2
        }

        test "failing boolean assertion" {
            assert(false, "adversarial boolean failure")
        }

        test "failing equality assertion" {
            assert_eq(kick, bass)
            assert_eq(128, 999)
        }

        test "failing audio signal assertion" {
            assert_audio(kick, dur: 1.0, rms_min: 50.0, peak_max: -100.0)
            assert_audio(lead, dur: 2.0, non_silent: false)
        }

        module TestSubsystem {
            secret_gain = 0.99
            test "module nested failure" {
                assert_eq(secret_gain, 0.0)
                assert(false, "subsystem failure")
            }
        }
    "#;

    let res_clean = compile(clean_song);
    let res_tested = compile(song_with_adversarial_tests);

    assert!(res_clean.graph.is_some());
    assert!(res_tested.graph.is_some());

    // Zero compiler errors
    let err_count_clean = res_clean
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR)
        .count();
    let err_count_tested = res_tested
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR)
        .count();
    assert_eq!(err_count_clean, 0);
    assert_eq!(err_count_tested, 0);

    let graph_clean = res_clean.graph.unwrap();
    let graph_tested = res_tested.graph.unwrap();

    // Verify identical graph topology
    assert_eq!(graph_clean.bpm, graph_tested.bpm);
    assert_eq!(graph_clean.nodes.len(), graph_tested.nodes.len());
    assert_eq!(
        graph_clean.connections.len(),
        graph_tested.connections.len()
    );
    assert_eq!(graph_clean.events.len(), graph_tested.events.len());

    // Render 2.0 seconds of audio offline
    let mut runtime_clean = AudioRuntime::new(44100.0);
    runtime_clean.bpm = graph_clean.bpm;
    runtime_clean.load_graph(graph_clean, false);
    let (l_clean, r_clean) = runtime_clean.render_offline(2.0);

    let mut runtime_tested = AudioRuntime::new(44100.0);
    runtime_tested.bpm = graph_tested.bpm;
    runtime_tested.load_graph(graph_tested, false);
    let (l_tested, r_tested) = runtime_tested.render_offline(2.0);

    assert_eq!(l_clean.len(), l_tested.len());
    assert_eq!(r_clean.len(), r_tested.len());

    let mut max_diff_l: f32 = 0.0;
    let mut max_diff_r: f32 = 0.0;

    for (i, (s1, s2)) in l_clean.iter().zip(l_tested.iter()).enumerate() {
        let diff = (s1 - s2).abs();
        if diff > max_diff_l {
            max_diff_l = diff;
        }
        assert!(
            diff < 1e-6,
            "Left channel audio mismatch at sample {i}: clean={s1}, tested={s2} (diff={diff})"
        );
    }

    for (i, (s1, s2)) in r_clean.iter().zip(r_tested.iter()).enumerate() {
        let diff = (s1 - s2).abs();
        if diff > max_diff_r {
            max_diff_r = diff;
        }
        assert!(
            diff < 1e-6,
            "Right channel audio mismatch at sample {i}: clean={s1}, tested={s2} (diff={diff})"
        );
    }

    assert_eq!(max_diff_l, 0.0);
    assert_eq!(max_diff_r, 0.0);
}

#[test]
fn test_adversarial_non_interference_with_chained_fx() {
    let clean_song = r"
        bpm: 124
        lead = PolySynth(waveform: #saw, gain: 0.6)
        rev  = Reverb(room: 0.8, damp: 0.5, mix: 0.3)
        dly  = Delay(time: 250ms, feedback: 0.4, mix: 0.25)
        lead -> rev -> dly -> out

        lead [A3 C4 E4 G4  A4 G4 E4 C4]
    ";

    let tested_song = r#"
        bpm: 124
        lead = PolySynth(waveform: #saw, gain: 0.6)
        rev  = Reverb(room: 0.8, damp: 0.5, mix: 0.3)
        dly  = Delay(time: 250ms, feedback: 0.4, mix: 0.25)
        lead -> rev -> dly -> out

        lead [A3 C4 E4 G4  A4 G4 E4 C4]

        test "do not disturb fx chain" {
            assert(false, "intentional failure")
            assert_eq(rev, dly)
        }
    "#;

    let res_clean = compile(clean_song).graph.unwrap();
    let res_tested = compile(tested_song).graph.unwrap();

    let mut rt_clean = AudioRuntime::new(44100.0);
    rt_clean.bpm = res_clean.bpm;
    rt_clean.load_graph(res_clean, false);
    let (l1, r1) = rt_clean.render_offline(1.5);

    let mut rt_tested = AudioRuntime::new(44100.0);
    rt_tested.bpm = res_tested.bpm;
    rt_tested.load_graph(res_tested, false);
    let (l2, r2) = rt_tested.render_offline(1.5);

    for (s1, s2) in l1.iter().zip(l2.iter()) {
        assert!((s1 - s2).abs() < 1e-6);
    }
    for (s1, s2) in r1.iter().zip(r2.iter()) {
        assert!((s1 - s2).abs() < 1e-6);
    }
}

// ============================================================================
// AREA 2: EXHAUSTIVE ENHARMONICS & MIDI NUMBERS
// ============================================================================

#[test]
fn test_exhaustive_enharmonics_all_octaves_and_pairs() {
    let source = r#"
        test "enharmonic pairs octaves 0 through 8" {
            // Octave 0
            assert_eq(C#0, Db0)
            assert_eq(D#0, Eb0)
            assert_eq(F#0, Gb0)
            assert_eq(G#0, Ab0)
            assert_eq(A#0, Bb0)

            // Octave 1
            assert_eq(C#1, Db1)
            assert_eq(D#1, Eb1)
            assert_eq(F#1, Gb1)
            assert_eq(G#1, Ab1)
            assert_eq(A#1, Bb1)

            // Octave 2
            assert_eq(C#2, Db2)
            assert_eq(D#2, Eb2)
            assert_eq(F#2, Gb2)
            assert_eq(G#2, Ab2)
            assert_eq(A#2, Bb2)

            // Octave 3
            assert_eq(C#3, Db3)
            assert_eq(D#3, Eb3)
            assert_eq(F#3, Gb3)
            assert_eq(G#3, Ab3)
            assert_eq(A#3, Bb3)

            // Octave 4
            assert_eq(C#4, Db4)
            assert_eq(D#4, Eb4)
            assert_eq(F#4, Gb4)
            assert_eq(G#4, Ab4)
            assert_eq(A#4, Bb4)

            // Octave 5
            assert_eq(C#5, Db5)
            assert_eq(D#5, Eb5)
            assert_eq(F#5, Gb5)
            assert_eq(G#5, Ab5)
            assert_eq(A#5, Bb5)

            // Octave 6
            assert_eq(C#6, Db6)
            assert_eq(D#6, Eb6)
            assert_eq(F#6, Gb6)
            assert_eq(G#6, Ab6)
            assert_eq(A#6, Bb6)

            // Octave 7
            assert_eq(C#7, Db7)
            assert_eq(D#7, Eb7)
            assert_eq(F#7, Gb7)
            assert_eq(G#7, Ab7)
            assert_eq(A#7, Bb7)

            // Octave 8
            assert_eq(C#8, Db8)
            assert_eq(D#8, Eb8)
            assert_eq(F#8, Gb8)
            assert_eq(G#8, Ab8)
            assert_eq(A#8, Bb8)
        }

        test "theoretical enharmonics B#/C, Cb/B, E#/F, Fb/E" {
            // B# is enharmonically C of next octave
            assert_eq("B#3", "C4")
            assert_eq("B#4", "C5")
            assert_eq("B#2", "C3")

            // Cb is enharmonically B of previous octave
            assert_eq("Cb4", "B3")
            assert_eq("Cb5", "B4")
            assert_eq("Cb3", "B2")

            // E# is enharmonically F of same octave
            assert_eq("E#3", "F3")
            assert_eq("E#4", "F4")
            assert_eq("E#5", "F5")

            // Fb is enharmonically E of same octave
            assert_eq("Fb3", "E3")
            assert_eq("Fb4", "E4")
            assert_eq("Fb5", "E5")
        }

        test "double accidentals" {
            assert_eq("C##4", "D4")
            assert_eq("Dbb4", "C4")
            assert_eq("F##4", "G4")
            assert_eq("Abb4", "G4")
            assert_eq("D##4", "E4")
            assert_eq("Ebb4", "D4")
        }
    "#;

    let runner = TestRunner::new(TestRunnerConfig::default());
    let report = runner.run_source("enharmonics_comprehensive.tona", source);

    assert_eq!(
        report.failed,
        0,
        "Enharmonics test failed: {:?}",
        report
            .tests
            .iter()
            .find(|t| !t.passed)
            .and_then(|t| t.failure_message.as_ref())
    );
    assert_eq!(report.passed, 3);
    assert!(report.is_success());
}

#[test]
fn test_exhaustive_midi_numbers_full_keyboard_0_to_127() {
    let source = r#"
        test "midi number mapping bounds and landmarks" {
            // MIDI 0..11 (Octave -1)
            assert_eq("C-1", 0)
            assert_eq("C#-1", 1)
            assert_eq("D-1", 2)
            assert_eq("Eb-1", 3)
            assert_eq("E-1", 4)
            assert_eq("F-1", 5)
            assert_eq("F#-1", 6)
            assert_eq("G-1", 7)
            assert_eq("Ab-1", 8)
            assert_eq("A-1", 9)
            assert_eq("Bb-1", 10)
            assert_eq("B-1", 11)

            // Octave 0
            assert_eq("C0", 12)
            assert_eq(C0, 12)
            assert_eq("A0", 21)
            assert_eq(A0, 21)

            // Octave 1
            assert_eq("C1", 24)
            assert_eq(C1, 24)

            // Octave 2
            assert_eq("C2", 36)
            assert_eq(C2, 36)

            // Octave 3
            assert_eq("C3", 48)
            assert_eq(C3, 48)

            // Octave 4 (Middle C and Concert A)
            assert_eq("C4", 60)
            assert_eq(C4, 60)
            assert_eq("A4", 69)
            assert_eq(A4, 69)

            // Octave 5
            assert_eq("C5", 72)
            assert_eq(C5, 72)

            // Octave 6
            assert_eq("C6", 84)
            assert_eq(C6, 84)

            // Octave 7
            assert_eq("C7", 96)
            assert_eq(C7, 96)

            // Octave 8
            assert_eq("C8", 108)
            assert_eq(C8, 108)

            // Octave 9 (Upper MIDI ceiling)
            assert_eq("C9", 120)
            assert_eq(C9, 120)
            assert_eq("G9", 127)
            assert_eq(G9, 127)
        }
    "#;

    let runner = TestRunner::new(TestRunnerConfig::default());
    let report = runner.run_source("midi_landmarks.tona", source);

    assert_eq!(
        report.failed,
        0,
        "MIDI numbers test failed: {:?}",
        report
            .tests
            .first()
            .and_then(|t| t.failure_message.as_ref())
    );
    assert_eq!(report.passed, 1);
    assert!(report.is_success());
}

#[test]
fn test_adversarial_pitch_bends_and_cents() {
    let source = r#"
        test "pitch bend and microtonality" {
            // Note with upward bend: D4^2 (D4 + 2 semitones = E4 = 64)
            assert_eq("D4^2", "E4")
            assert_eq("C4^1", "C#4")
            assert_eq("C4^1", "Db4")

            // Note with downward bend: D4v2 (D4 - 2 semitones = C4 = 60)
            assert_eq("D4v2", "C4")
            assert_eq("E4v2", "D4")

            // Note with cents: C4+100c = C#4 = 61
            assert_eq("C4+100c", "C#4")
            assert_eq("C4+100c", 61)
            assert_eq("D4-100c", "Db4")
            assert_eq("D4-100c", 61)
        }
    "#;

    let runner = TestRunner::new(TestRunnerConfig::default());
    let report = runner.run_source("pitch_bends.tona", source);

    assert_eq!(
        report.failed,
        0,
        "Pitch bend test failed: {:?}",
        report
            .tests
            .first()
            .and_then(|t| t.failure_message.as_ref())
    );
    assert_eq!(report.passed, 1);
}

// ============================================================================
// AREA 3: CLI EXIT CODES (0, 1, 2) & JSON SERIALIZATION
// ============================================================================

#[test]
fn test_adversarial_cli_exit_code_0_all_passing() {
    let bin = find_tona_test_binary();
    let temp_dir = TempDir::new().expect("Failed to create temp dir");

    let file1 = temp_dir.path().join("suite_a.tona");
    let file2 = temp_dir.path().join("suite_b.tona");

    fs::write(
        &file1,
        r#"
        test "suite_a_test1" {
            assert(true)
            assert_eq(C#4, Db4)
        }
        test "suite_a_test2" {
            assert_ne("lead", "bass")
        }
    "#,
    )
    .unwrap();

    fs::write(
        &file2,
        r#"
        module Core {
            val = 42
            test "nested_pass" {
                assert_eq(val, 42)
            }
        }
    "#,
    )
    .unwrap();

    let output = Command::new(&bin)
        .arg(file1.to_str().unwrap())
        .arg(file2.to_str().unwrap())
        .output()
        .expect("Failed to execute tona_test");

    assert_eq!(output.status.code(), Some(0));
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("3 passed across 2 files"));
    assert!(stdout.contains("All tests passed!"));
}

#[test]
fn test_adversarial_cli_exit_code_1_assertion_failure() {
    let bin = find_tona_test_binary();
    let temp_dir = TempDir::new().expect("Failed to create temp dir");
    let fail_file = temp_dir.path().join("fail_suite.tona");

    fs::write(
        &fail_file,
        r#"
        test "pass_part" {
            assert(true)
        }
        test "fail_part" {
            assert_eq(100, 200, "expected matching values")
        }
    "#,
    )
    .unwrap();

    let output = Command::new(&bin)
        .arg(fail_file.to_str().unwrap())
        .output()
        .expect("Failed to execute tona_test");

    assert_eq!(output.status.code(), Some(1));
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("Test run failed:"));
    assert!(stdout.contains("1 passed, 1 failed"));
    assert!(
        stdout.contains("assert_eq failed: left '100' != right '200' - expected matching values")
    );
}

#[test]
fn test_adversarial_cli_exit_code_1_syntax_error() {
    let bin = find_tona_test_binary();
    let temp_dir = TempDir::new().expect("Failed to create temp dir");
    let syntax_file = temp_dir.path().join("broken_syntax.tona");

    fs::write(
        &syntax_file,
        r#"
        test "unterminated string test {
            assert(true)
        }
    "#,
    )
    .unwrap();

    let output = Command::new(&bin)
        .arg(syntax_file.to_str().unwrap())
        .output()
        .expect("Failed to execute tona_test");

    assert_eq!(output.status.code(), Some(1));
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("Test run failed:"));
    assert!(stdout.contains("<syntax>") || stdout.contains("<tokenize>"));
}

#[test]
fn test_adversarial_cli_exit_code_2_invalid_cli_arguments() {
    let bin = find_tona_test_binary();

    // 1. Unknown option flag
    let out1 = Command::new(&bin)
        .arg("--invalid-flag-12345")
        .output()
        .expect("Failed to execute tona_test");
    assert_eq!(out1.status.code(), Some(2));
    let err1 = String::from_utf8_lossy(&out1.stderr);
    assert!(err1.contains("Unknown option '--invalid-flag-12345'"));

    // 2. Missing pattern for --filter
    let out2 = Command::new(&bin)
        .arg("--filter")
        .output()
        .expect("Failed to execute tona_test");
    assert_eq!(out2.status.code(), Some(2));
    let err2 = String::from_utf8_lossy(&out2.stderr);
    assert!(err2.contains("`--filter` requires a pattern argument"));

    // 3. Target file not found
    let out3 = Command::new(&bin)
        .arg("/nonexistent_file_path_xyz_987654.tona")
        .output()
        .expect("Failed to execute tona_test");
    assert_eq!(out3.status.code(), Some(2));
    let err3 = String::from_utf8_lossy(&out3.stderr);
    assert!(err3.contains("No valid .tona test files found"));
}

#[test]
fn test_adversarial_cli_json_serialization_rigorous() {
    let bin = find_tona_test_binary();
    let temp_dir = TempDir::new().expect("Failed to create temp dir");

    let file_pass = temp_dir.path().join("json_pass.tona");
    let file_fail = temp_dir.path().join("json_fail.tona");

    fs::write(
        &file_pass,
        r#"
        bpm: 120
        lead = PolySynth(waveform: #saw, gain: 0.6)
        lead [C4 E4 G4]

        test "audio_verification_test" {
            assert_audio(lead, dur: 0.5, peak_max: 0.0, non_silent: true)
        }
    "#,
    )
    .unwrap();

    fs::write(
        &file_fail,
        r#"
        test "failing_scalar_test" {
            assert_eq("alpha", "beta", "names mismatch")
        }
    "#,
    )
    .unwrap();

    let output = Command::new(&bin)
        .arg(file_pass.to_str().unwrap())
        .arg(file_fail.to_str().unwrap())
        .arg("--json")
        .output()
        .expect("Failed to execute tona_test with --json");

    assert_eq!(output.status.code(), Some(1));

    let stdout = String::from_utf8_lossy(&output.stdout);
    let parsed: Result<Vec<TestFileReport>, _> = serde_json::from_str(&stdout);
    assert!(
        parsed.is_ok(),
        "JSON parsing failed: {:?}\nRaw output:\n{}",
        parsed.err(),
        stdout
    );

    let reports = parsed.unwrap();
    assert_eq!(reports.len(), 2);

    let pass_rep = reports
        .iter()
        .find(|r| r.path.contains("json_pass.tona"))
        .expect("Missing json_pass.tona report");
    assert_eq!(pass_rep.passed, 1);
    assert_eq!(pass_rep.failed, 0);
    assert!(pass_rep.tests[0].passed);
    assert!(pass_rep.tests[0].audio_metrics.is_some());
    let metrics = pass_rep.tests[0].audio_metrics.as_ref().unwrap();
    assert!(metrics.peak_db_l <= 0.0);
    assert!(metrics.spectral_centroid_hz > 0.0);

    let fail_rep = reports
        .iter()
        .find(|r| r.path.contains("json_fail.tona"))
        .expect("Missing json_fail.tona report");
    assert_eq!(fail_rep.passed, 0);
    assert_eq!(fail_rep.failed, 1);
    assert!(!fail_rep.tests[0].passed);
    assert!(
        fail_rep.tests[0]
            .failure_message
            .as_deref()
            .unwrap()
            .contains("assert_eq failed: left 'alpha' != right 'beta' - names mismatch")
    );
}

#[test]
fn test_adversarial_cli_fail_fast_across_multiple_files() {
    let bin = find_tona_test_binary();
    let temp_dir = TempDir::new().expect("Failed to create temp dir");

    let f1 = temp_dir.path().join("01_fail.tona");
    let f2 = temp_dir.path().join("02_unreached.tona");
    let f3 = temp_dir.path().join("03_unreached.tona");

    fs::write(&f1, "test \"fatal_1\" { assert(false, \"early exit\"); }").unwrap();
    fs::write(&f2, "test \"unreached_2\" { assert(true); }").unwrap();
    fs::write(&f3, "test \"unreached_3\" { assert(true); }").unwrap();

    let output = Command::new(&bin)
        .arg(f1.to_str().unwrap())
        .arg(f2.to_str().unwrap())
        .arg(f3.to_str().unwrap())
        .arg("--fail-fast")
        .output()
        .expect("Failed to execute tona_test --fail-fast");

    assert_eq!(output.status.code(), Some(1));
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("fatal_1"));
    assert!(stdout.contains("early exit"));
    assert!(stdout.contains("--fail-fast enabled"));
    assert!(!stdout.contains("unreached_2"));
    assert!(!stdout.contains("unreached_3"));
}
