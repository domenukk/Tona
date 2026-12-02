use super::*;

// ============================================================================
// 4. `Sample.slice(#transients)`, `Sample.slice([times])`, & `Looper.record(...)`
// ============================================================================

#[test]
fn gate_r_sample_slice_transients_and_explicit_timestamps() {
    let tmp = tempfile::tempdir().expect("tempdir for slice wavs");
    // Construct a 1.0s buffer with 4 crisp bursts at exact millisecond timestamps:
    // burst 0 @ 0ms (220Hz), burst 1 @ 200ms (440Hz), burst 2 @ 500ms (660Hz), burst 3 @ 750ms (880Hz)
    let transient_pcm = make_multi_burst_pcm(
        SR_48K,
        1.0,
        &[
            (0.00, 0.12, 220.0),
            (0.20, 0.12, 440.0),
            (0.50, 0.12, 660.0),
            (0.75, 0.12, 880.0),
        ],
        true,
    );
    let trans_wav = tmp.path().join("trans_buf.wav");
    write_mono_wav_16bit(&trans_wav, 48_000, &transient_pcm);

    // 4A. Transient slicing must detect real onsets from PCM and emit non-equal SetSlices.
    let src_trans = r#"bpm: 120
mastering: #raw
automix: off
s = Sample("trans_buf.wav").slice(#transients)
#a 1bar {
    s [1:1bar]
}
"#;
    let mut rt_trans = AudioRuntime::new(SR_48K);
    rt_trans.register_sample("trans_buf.wav", transient_pcm.clone(), SR_48K, 1);
    rt_trans.register_sample(
        trans_wav.to_string_lossy().as_ref(),
        transient_pcm,
        SR_48K,
        1,
    );
    rt_trans.load_graph(compile_ok_in_dir(src_trans, tmp.path()), false);
    rt_trans.play();
    let (lt, rt_r) = rt_trans.process_block(12_000);
    let rms_t = stereo_rms(&lt[512..6_000], &rt_r[512..6_000]);
    assert!(
        rms_t > MIN_AUDIBLE_RMS,
        "Sample.slice(#transients) slice 1 must be audible, got rms={rms_t}"
    );
    let f_trans_slice1 = dominant_freq_in_band(&lt[256..5_500], SR_48K_F64, 180.0, 950.0, 2.0);
    assert!(
        (f_trans_slice1 - 440.0).abs() <= 15.0,
        "Sample.slice(#transients) slice 1 should hit the 200ms (440Hz) transient, got {f_trans_slice1}Hz"
    );

    // 4B. Explicit millisecond timestamps [150ms 200ms 250ms 300ms] on a 2.0s sample:
    // Put distinct tones right at 150ms (330Hz), 200ms (550Hz), 250ms (770Hz), 300ms (990Hz).
    // (If bug treated [0.15, 0.20, ...] as ratios of 2.0s, slice 1 would land at 400ms silence!)
    let timed_pcm = make_multi_burst_pcm(
        SR_48K,
        2.0,
        &[
            (0.15, 0.048, 330.0),
            (0.20, 0.048, 550.0),
            (0.25, 0.048, 770.0),
            (0.30, 0.048, 990.0),
        ],
        false,
    );
    let timed_wav = tmp.path().join("timed_buf.wav");
    write_mono_wav_16bit(&timed_wav, 48_000, &timed_pcm);
    let src_times = r#"bpm: 120
mastering: #raw
automix: off
s = Sample("timed_buf.wav").slice([150ms 200ms 250ms 300ms])
#a 1bar {
    s [1:1bar]
}
"#;
    let mut rt_times = AudioRuntime::new(SR_48K);
    rt_times.register_sample("timed_buf.wav", timed_pcm.clone(), SR_48K, 1);
    rt_times.register_sample(timed_wav.to_string_lossy().as_ref(), timed_pcm, SR_48K, 1);
    rt_times.load_graph(compile_ok_in_dir(src_times, tmp.path()), false);
    rt_times.play();
    let (lm, rm) = rt_times.process_block(2_400);
    let rms_m = stereo_rms(&lm[100..2_000], &rm[100..2_000]);
    assert!(
        rms_m > MIN_AUDIBLE_RMS,
        "Sample.slice([150ms 200ms 250ms 300ms]) slice 1 must play the 200ms burst, got silence rms={rms_m}"
    );
    let f_timed = dominant_freq_in_band(&lm[100..2_000], SR_48K_F64, 250.0, 1_100.0, 5.0);
    assert!(
        (f_timed - 550.0).abs() <= 25.0,
        "Expected slice 1 at 200ms to play 550Hz burst, got {f_timed}Hz"
    );
}

#[test]
fn gate_r_looper_record_keeps_kick_audible_and_replays_bar_2() {
    let src = r#"bpm: 120
mastering: #raw
automix: off
kick = Drum(#kick)
drum_loop = Looper(bars: 1)

#rec 1bar {
    kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    drum_loop.record(kick)
}

#replay 1bar {
}
"#;
    let g = compile_ok(src);
    let one_bar_frames = 96_000; // 2.0s at 48kHz, 120 BPM
    let (l, r) = render_stereo(g, SR_48K, one_bar_frames * 2);
    let bar1_rms = stereo_rms(&l[..one_bar_frames], &r[..one_bar_frames]);
    let bar2_rms = stereo_rms(&l[one_bar_frames..], &r[one_bar_frames..]);
    assert!(
        bar1_rms > 0.01,
        "Looper bar 1 (recording) must keep kick audible, got bar1_rms={bar1_rms}"
    );
    assert!(
        bar2_rms > 0.01,
        "Looper bar 2 (replay with silent kick) must replay recorded loop audio, got bar2_rms={bar2_rms}"
    );
}

// ============================================================================
// 5. Multi-Port Routing, `#equal_power`, `fn let`, `assert_audio`, `use`, `tona-fmt`,
//    Autocomplete, `LyricCountMismatch`, & Shader Error Formatting
// ============================================================================

#[test]
fn gate_r_multi_port_routing_equal_power_fn_let_and_assert_audio() {
    for port in [
        "vocals",
        "drums",
        "bass",
        "melody",
        "gate_out",
        "midi_in",
        "midi_out",
        "param_mod_in",
    ] {
        assert!(
            is_audio_port(port),
            "is_audio_port must accept multi-port name '{port}'"
        );
    }

    // `#equal_power` curve in `song {}` must compile cleanly, and invalid curve error must mention
    // `#log`, `#sine`, and `#equal_power`.
    let ep_src = r#"bpm: 120
lead = Saw()
#a 2bars {
    lead [C4:1bar]
}
song {
    #a
    lead.gain 1: -6db  2: 0db #equal_power
}
"#;
    let _g_ep = compile_ok(ep_src);

    let bad_curve_src = r#"bpm: 120
lead = Saw()
#a 2bars {
    lead [C4:1bar]
}
song {
    #a
    lead.gain 1: -6db  2: 0db #totally_bogus
}
"#;
    let bad_errs = error_messages(bad_curve_src);
    assert!(
        bad_errs
            .iter()
            .any(|m| m.contains("#log") && m.contains("#sine") && m.contains("#equal_power")),
        "Unknown curve hint must list #log, #sine, #equal_power, got: {bad_errs:?}"
    );

    // `let x = e` inside user `fn` bodies must be allowed (no RemovedSpelling error).
    let fn_let_src = r#"bpm: 120
fn twice(x) {
    let doubled = x * 2
    return doubled
}
lead = Saw(cutoff: twice(400hz))
#a 1bar {
    lead [C4:1bar]
}
"#;
    let _g_fn = compile_ok(fn_let_src);

    // `assert_audio` with misspelled kwarg `rms_mn` must fail loudly.
    let assert_src = r#"bpm: 120
lead = Saw()
#a 1bar {
    lead [C4:1bar]
}
test "typo_kwarg" {
    assert_audio(master, rms_mn: 0.001)
}
"#;
    let runner = TestRunner::new(TestRunnerConfig::default());
    let report = runner.run_source("typo_kwarg.tona", assert_src);
    assert!(
        !report.tests.is_empty() && report.failed > 0,
        "assert_audio with unknown kwarg 'rms_mn' must fail, got: {:?}",
        report.tests
    );
}

#[test]
fn gate_r_modules_stdlib_strict_diags_selective_isolation_and_traversal() {
    // 1. Nonexistent stdlib path must emit an error.
    let bad_stdlib_errs = error_messages(
        r#"use "stdlib/instruments/DOES_NOT_EXIST.tona"
lead = Saw()
"#,
    );
    assert!(
        !bad_stdlib_errs.is_empty(),
        "Nonexistent stdlib path must emit SEVERITY_ERROR"
    );

    let tmp = tempfile::tempdir().expect("create tempdir");
    let root = tmp.path().join("proj");
    std::fs::create_dir_all(&root).expect("mkdir proj");
    std::fs::write(tmp.path().join("outside_secret.tona"), "SECRET = 999hz\n")
        .expect("write outside_secret");
    std::fs::write(
        root.join("bad_lib.tona"),
        "broken = TotallyFakeModule999()\n",
    )
    .expect("write bad_lib");
    std::fs::write(
        root.join("multi.tona"),
        r#"a_trk = Saw(cutoff: 1.2khz)
b_trk = Sine(cutoff: 800hz)
#unimported_sec 1bar {
    b_trk [C4:1bar]
}
"#,
    )
    .expect("write multi");

    // 2. Imported file strict diagnostics must surface errors.
    let bad_imp = compile_with_base_dir(
        r#"use "bad_lib.tona"
lead = Saw()
"#,
        &root,
    );
    assert!(
        bad_imp
            .diagnostics
            .iter()
            .any(|d| d.severity == SEVERITY_ERROR),
        "strict_diagnostics must run on imported files, got: {:?}",
        bad_imp.diagnostics
    );

    // 3. Selective import `use a_trk from "multi.tona"` must NOT leak `b_trk` or `#unimported_sec`.
    let sel = compile_with_base_dir(
        r#"bpm: 120
use a_trk from "multi.tona"
#main 1bar {
    a_trk [C4:1bar]
}
"#,
        &root,
    );
    let sel_graph = sel.graph.expect("selective import graph");
    assert!(
        sel_graph.nodes.contains_key("a_trk"),
        "Selected import a_trk must exist in graph"
    );
    assert!(
        !sel_graph.nodes.contains_key("b_trk"),
        "Unimported track b_trk must NOT leak into graph: {:?}",
        sel_graph.nodes.keys().collect::<Vec<_>>()
    );
    assert!(
        !sel_graph.sections.contains_key("unimported_sec"),
        "Unimported section #unimported_sec must NOT leak into graph: {:?}",
        sel_graph.sections.keys().collect::<Vec<_>>()
    );

    // 4. Path traversal above project root must be blocked with SEVERITY_ERROR.
    let trav = compile_with_base_dir(
        r#"use "../outside_secret.tona"
lead = Saw()
"#,
        &root,
    );
    assert!(
        trav.diagnostics
            .iter()
            .any(|d| d.severity == SEVERITY_ERROR),
        "Path traversal above project root must emit SEVERITY_ERROR, got: {:?}",
        trav.diagnostics
    );
}

#[test]
fn gate_r_formatter_fn_safety_completions_lyrics_and_shader_errors() {
    // 1. Formatter must NOT strip `> master` / `> out` inside `fn` bodies or corrupt `'...'` strings.
    let fn_src = r#"fn check(x, master, out) {
    if x > master {
        return x > out
    }
    let s = 'keep > out'
    return s
}
"#;
    let formatted = format_script(fn_src);
    assert!(
        formatted.contains("x > master"),
        "tona-fmt stripped `> master` inside fn body:\n{formatted}"
    );
    assert!(
        formatted.contains("x > out"),
        "tona-fmt stripped `> out` inside fn body:\n{formatted}"
    );
    assert!(
        formatted.contains("'keep > out'"),
        "tona-fmt mangled single-quoted string:\n{formatted}"
    );

    // 2. Autocomplete must contain ZERO removed Appendix B tokens.
    let comp_probes = [
        (
            r#"kick = Drum(#kick)
kick [x?"#,
            2,
            8,
        ),
        (
            r#"kick = Drum(#kick)
kick [x] %"#,
            2,
            11,
        ),
        (
            r#"kick = Drum(#kick)
kick [x "#,
            2,
            9,
        ),
        (
            r#"s = Sample("a.wav").slice(8)
s [0 "#,
            2,
            6,
        ),
        (
            r#"lead = Saw()
lead [C4 +"#,
            2,
            11,
        ),
    ];
    let all_labels: Vec<String> = comp_probes
        .into_iter()
        .flat_map(|(src, line, col)| get_completions_at(src, line, col))
        .map(|item| item.label)
        .collect();
    assert!(
        !all_labels.is_empty(),
        "Expected non-empty bracket/probability/polyrhythm completions"
    );
    for banned in [
        "?50%",
        "?75%",
        "?25%",
        "%2",
        "%4",
        ".",
        "-",
        "+1.octave",
        "-1.octave",
        "+7.semitones",
    ] {
        assert!(
            !all_labels.iter().any(|l| l == banned),
            "Removed Appendix B completion token '{banned}' must be purged from autocomplete: {all_labels:?}"
        );
    }

    // 3. LyricCountMismatch must not duplicate its message text.
    let lyric_src = r#"bpm: 120
vox = Voice(lyrics: "one two")
#a 1bar {
    vox [C4 E4 G4 B4]
    "one two"
}
"#;
    let lyric_diags = compile(lyric_src).diagnostics;
    let mismatch_msgs: Vec<&str> = lyric_diags
        .iter()
        .filter(|d| d.message.contains("syllables") && d.message.contains("notes"))
        .map(|d| d.message.as_str())
        .collect();
    assert!(
        !mismatch_msgs.is_empty(),
        "Expected LyricCountMismatch diagnostic, got: {lyric_diags:?}"
    );
    for msg in &mismatch_msgs {
        assert!(
            !msg.contains("(LyricCountMismatch:"),
            "LyricCountMismatch message must not duplicate itself: {msg}"
        );
    }

    // 4. Visual shader errors must not leak Rust Debug (`Identifier {` / `SourceLocation {`).
    let shader_src = r#"bpm: 120
fn bad_shader(p, t) {
    p
    return vec3(1.0, 0.0, 0.0)
}
v = VideoOut(shader: bad_shader)
"#;
    let shader_errs = error_messages(shader_src);
    assert!(
        !shader_errs.is_empty(),
        "Expected shader error for bare expression statement"
    );
    for err in &shader_errs {
        assert!(
            !err.contains("SourceLocation {") && !err.contains("Identifier {"),
            "Shader error leaked Rust Debug representation: {err}"
        );
    }
}

// ============================================================================
// 6. DAW Lens Hardening (Drums, Piano Roll, EQ, Mix)
// ============================================================================

#[test]
fn gate_r_daw_lens_hardening_drums_piano_roll_eq_and_mix() {
    // 6A. Drum Matrix single-cell edit preserves `|`, odd-meter steps/bar, `?fill`, param locks,
    //     and emits canonical `x@0.6*4?0.5` ordering.
    let drum_src = r#"bpm: 120
meter: 3/4
kick = Drum(#kick)
#a 2bars {
    kick [X _ _ _  x(cutoff: 800hz) _ _ _  x?fill _ _ _ | X _ _ _  _ _ _ _  _ _ _ _]
}
"#;
    let drum_edit = update_drum_step_cell(drum_src, 0, 1, DrumStepState::Hit, 0.6, 0.5, 4)
        .expect("update drum step cell");
    assert!(
        drum_edit.new_source.contains("x@0.6*4?0.5"),
        "Drum cell must use canonical x@0.6*4?0.5 ordering:\n{}",
        drum_edit.new_source
    );
    assert!(
        drum_edit.new_source.contains(" | "),
        "Drum edit must preserve `|` bar line in 3/4 meter:\n{}",
        drum_edit.new_source
    );
    assert!(
        drum_edit.new_source.contains("x?fill"),
        "Drum edit must preserve `?fill` conditional trig:\n{}",
        drum_edit.new_source
    );
    assert!(
        drum_edit.new_source.contains("x(cutoff: 800hz)"),
        "Drum edit must preserve step param locks:\n{}",
        drum_edit.new_source
    );

    // 6B. Piano Roll single-cell edit preserves `|`, odd-meter bars, `?fill`, and param locks.
    let pr_src = r#"bpm: 120
meter: 3/4
lead = Saw()
#a 2bars {
    lead [C4 _ _ _  E4(cutoff: 1.2khz) _ _ _  G4?fill _ _ _ | A4 _ _ _  _ _ _ _  _ _ _ _]
}
"#;
    let pr_edit = update_piano_roll_step(pr_src, 0, 1, vec!["D4".to_string()], 0.8, 1.0, 1.0)
        .expect("update piano roll step");
    assert!(
        pr_edit.new_source.contains("D4")
            && pr_edit.new_source.contains(" | ")
            && pr_edit.new_source.contains("E4(cutoff: 1.2khz)")
            && pr_edit.new_source.contains("G4?fill"),
        "Piano roll edit must preserve `|`, param locks, and `?fill`:\n{}",
        pr_edit.new_source
    );

    // 6C. EqBandId default frequencies and consistent 0..=3 index/slug mapping.
    assert!(
        (EqBandId::Mid2.default_freq_hz() - 2_000.0).abs() < 1.0e-6,
        "EqBandId::Mid2 default freq must be 2000 Hz, got {}",
        EqBandId::Mid2.default_freq_hz()
    );
    assert!(
        (EqBandId::High.default_freq_hz() - 5_000.0).abs() < 1.0e-6,
        "EqBandId::High default freq must be 5000 Hz, got {}",
        EqBandId::High.default_freq_hz()
    );
    for (idx, expected) in [
        (0usize, EqBandId::Low),
        (1, EqBandId::Mid1),
        (2, EqBandId::Mid2),
        (3, EqBandId::High),
    ] {
        assert_eq!(EqBandId::from_index(idx), Some(expected));
        assert_eq!(EqBandId::from_wire_slug(&idx.to_string()), Some(expected));
    }
    assert_eq!(EqBandId::from_index(4), None);
    let eq_lens = extract_track_eq_lens("lead = Saw()\n", "lead").expect("eq lens");
    assert!((eq_lens.bands[2].freq_hz - 2_000.0).abs() < 1.0e-6);
    assert!((eq_lens.bands[3].freq_hz - 5_000.0).abs() < 1.0e-6);

    // 6D. `materialize_default_mix_block` excludes shader locals, pattern vars, and OscOut/MidiOut/CvOut,
    //     and inserts `mix { }` BEFORE `#section` and `song { }`.
    let mix_src = r#"bpm: 120

fn viz(p, t) {
    let dist = length(p)
    return vec3(dist, 0.2, 0.5)
}

kick_pat = [X _ _ _  x _ _ _]
pat_rev = kick_pat.rev()

kick = Drum(#kick)
lead = Saw(cutoff: 1.5khz)
osc_tx = OscOut(target: "127.0.0.1:9000")
midi_tx = MidiOut()
cv_tx = CvOut()

#verse 2bars {
    kick kick_pat
    lead [C4 E4 G4 B4]
}

song {
    #verse
}
"#;
    let doc_lens = extract_document_lens(mix_src);
    let materialized = materialize_default_mix_block(mix_src, &doc_lens);
    let mix_pos = materialized.find("mix {").expect("mix block created");
    let sec_pos = materialized.find("#verse").expect("#verse present");
    let song_pos = materialized.find("song {").expect("song present");
    assert!(
        mix_pos < sec_pos && mix_pos < song_pos,
        "mix {{ }} must be inserted before #section and song {{ }}:\n{materialized}"
    );
    let mix_end = materialized[mix_pos..]
        .find('}')
        .map(|i| mix_pos + i + 1)
        .expect("closing brace of mix block");
    let mix_snippet = &materialized[mix_pos..mix_end];
    assert!(
        mix_snippet.contains("kick")
            && mix_snippet.contains("lead")
            && mix_snippet.contains("master"),
        "mix block must contain real tracks + master:\n{mix_snippet}"
    );
    for forbidden in ["dist", "pat_rev", "kick_pat", "osc_tx", "midi_tx", "cv_tx"] {
        assert!(
            !mix_snippet.contains(forbidden),
            "mix block must NOT include non-track '{forbidden}':\n{mix_snippet}"
        );
    }
}
