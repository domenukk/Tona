//! Dedicated conformance tests for canonical `tona-fmt` `SPEC.md` §18 upgrades:
//! - Rule A: Struct-style `> 3`-argument calls with 4-space indentation, trailing commas,
//!   nested call indentation, `<= 3`-argument collapse, `preset` chain splitting, and
//!   `lens::device_args` `3 <-> 4` knob transitions.
//! - Rule B: Multi-bar `[ ` / `| ` / ` ]` vertical step-column alignment with bit-exact
//!   identical compiled events and rendered stereo PCM audio.
//! - CLI: `tona-fmt` recursive directory formatting, `--check` gating, and CRLF preservation.

use std::{fs, process::Command};

use tonalang::{
    compile, format_script,
    formatter::tona_fmt,
    lens::{
        ArgValue, ParamValueUnit,
        device_args::{reset_device_arg, set_device_arg},
    },
    runtime::AudioRuntime,
};

const SAMPLE_RATE_48K: f32 = 48_000.0;
const RENDER_DURATION_SECS: f32 = 1.5;

#[test]
fn rule_a_struct_style_expansion_collapse_nesting_preset_chains_and_comments() {
    // 1. > 3-arg constructor + <= 3-arg chained method + > 3-arg chained method on `preset`.
    let raw_preset = "\
preset WarmPad = PolySynth(voices: 10, waveform: #pad, slop: 0.34, cutoff: 3.8khz, gain: 2.95).chorus(#ensemble, warmth: 0.44, mix: 0.28).reverb(#hall, decay: 2.6s, damp: 0.4, er_level: 0.22, mix: 0.28)
";
    let expected_preset = "\
preset WarmPad = PolySynth(
    voices: 10,
    waveform: #pad,
    slop: 0.34,
    cutoff: 3.8khz,
    gain: 2.95,
)
    .chorus(#ensemble, warmth: 0.44, mix: 0.28)
    .reverb(
        #hall,
        decay: 2.6s,
        damp: 0.4,
        er_level: 0.22,
        mix: 0.28,
    )
";
    let fmt_preset = tona_fmt(raw_preset);
    assert_eq!(fmt_preset, expected_preset);
    assert_eq!(tona_fmt(&fmt_preset), fmt_preset);

    // 2. Chain-fragment preset starting with `.` (`preset dub = .tape(...).delay(...).reverb(...)`).
    let raw_frag = "\
preset dub = .tape(drive: 1.25, head_bump: 0.32, tone: 8.5khz, mix: 0.45).delay(time: 3/16, feedback: 0.62, mix: 0.48).reverb(#plate, decay: 2.4s, damp: 0.44, er_level: 0.22, mix: 0.34)
";
    let fmt_frag = tona_fmt(raw_frag);
    assert!(
        fmt_frag.contains("preset dub = .tape(\n    drive: 1.25,\n"),
        "Chain-fragment preset >3-arg leading call must format struct-style:\n{fmt_frag}"
    );
    assert!(
        fmt_frag.contains("\n    .delay(time: 3/16, feedback: 0.62, mix: 0.48)\n"),
        "<=3-arg chained call must stay compact on continuation line:\n{fmt_frag}"
    );
    assert!(
        fmt_frag.contains("\n    .reverb(\n        #plate,\n"),
        ">3-arg chained call must indent args 8 spaces:\n{fmt_frag}"
    );
    assert_eq!(tona_fmt(&fmt_frag), fmt_frag);

    // 3. <= 3-arg multi-line call collapses back to compact one-liner.
    let multiline_small = r#"bpm: 120

kick = Drum(
    #kick,
    punch: 0.85,
    decay: 220ms,
)
"#;
    assert_eq!(
        tona_fmt(multiline_small),
        r#"bpm: 120

kick = Drum(#kick, punch: 0.85, decay: 220ms)
"#
    );

    // 4. Nested calls indent cleanly 4 spaces per level.
    let nested = "\
preset Cloud = Granular(resample(PolySynth(voices: 4, waveform: #pad, cutoff: 2.8khz, gain: 3.6), dur: 1bar, notes: [C4:1bar]), size: 160ms, density: 44, position: 0.35, gain: 0.5)
";
    let fmt_nested = tona_fmt(nested);
    assert!(
        fmt_nested.contains(
            r#"    resample(
        PolySynth(
            voices: 4,
"#
        ),
        "Nested struct calls must indent 4 spaces per level:\n{fmt_nested}"
    );
    assert_eq!(tona_fmt(&fmt_nested), fmt_nested);

    // 5. Control-flow headers (`fn`), lambdas `(a, b, c, d) => ...`, and commented multi-line calls stay safe.
    let control_and_comment = "\
fn mix4(a, b, c, d) {
    return a + b + c + d
}

combine = (a, b, c, d) => a + b + c + d

kick = Drum(
    #kick,  // punchy body
    punch: 0.85,
    decay: 220ms,
)
";
    let fmt_cc = tona_fmt(control_and_comment);
    assert!(fmt_cc.contains("fn mix4(a, b, c, d) {"), "{fmt_cc}");
    assert!(fmt_cc.contains("(a, b, c, d) => a + b + c + d"), "{fmt_cc}");
    assert!(fmt_cc.contains("    #kick,  // punchy body\n"), "{fmt_cc}");
    assert_eq!(tona_fmt(&fmt_cc), fmt_cc);
}

#[test]
fn rule_a_device_args_three_to_four_and_back_transitions_are_always_canonical() {
    let base = r#"bpm: 120

kick  = Drum(#kick, punch: 0.85, decay: 220ms)
snare = Drum(#snare)
"#;
    assert_eq!(format_script(base), base);

    let added = set_device_arg(
        base,
        "kick",
        0,
        "tone",
        &ArgValue::Number {
            value: 0.4,
            unit: ParamValueUnit::Plain,
        },
    )
    .expect("inserting 4th arg must not return NotCanonical");
    assert_eq!(format_script(&added.new_source), added.new_source);
    assert!(
        added.new_source.contains(
            r#"kick = Drum(
    #kick,
    punch: 0.85,
    decay: 220ms,
    tone: 0.4,
)
snare = Drum(#snare)
"#
        ),
        "Unexpected 3->4 output:\n{}",
        added.new_source
    );

    let removed = reset_device_arg(&added.new_source, "kick", 0, "tone")
        .expect("resetting 4th arg back to 3 must collapse cleanly");
    assert_eq!(removed.new_source, base);
    assert_eq!(format_script(&removed.new_source), removed.new_source);
}

#[test]
fn rule_b_multibar_column_alignment_idempotence_and_bit_exact_audio_equivalence() {
    let raw_single_line = "\
bpm: 124
root: F3
scale: #minor
seed: 7

bass = Saw(cutoff: 320hz, decay: 200ms)
kick = Drum(#kick, decay: 220ms)

#verse 4bars {
    kick [X _ _ _  _ _ x _  X _ _ _  _ _ _ _]
    bass [F1 ~ _ F1  _ _ C2 _  F1 ~ _ F1  _ _ Eb2 _ | Db1 ~ _ Db1  _ _ Ab1 _  Db1 ~ _ Db1  _ _ F1 _ | Ab1 ~ _ Ab1  _ _ Eb2 _  Ab1 ~ _ Ab1  _ _ C2 _ | Eb1 ~ _ Eb1  _ _ Bb1 _  Eb1 ~ _ Eb1  _ _ G1 _]
}
";
    let expected_bass = "\
    bass [ F1  ~ _ F1   _ _ C2  _  F1  ~ _ F1   _ _ Eb2 _
         | Db1 ~ _ Db1  _ _ Ab1 _  Db1 ~ _ Db1  _ _ F1  _
         | Ab1 ~ _ Ab1  _ _ Eb2 _  Ab1 ~ _ Ab1  _ _ C2  _
         | Eb1 ~ _ Eb1  _ _ Bb1 _  Eb1 ~ _ Eb1  _ _ G1  _ ]";

    let formatted = tona_fmt(raw_single_line);
    assert!(
        formatted.contains("    kick [X _ _ _  _ _ x _  X _ _ _  _ _ _ _]\n"),
        "1-bar pattern must stay compact:\n{formatted}"
    );
    assert!(
        formatted.contains(expected_bass),
        "4-bar pattern must align [ / | / ] and pad step columns:\n{formatted}"
    );
    assert_eq!(tona_fmt(&formatted), formatted, "must be idempotent");

    let g_raw = compile(raw_single_line).graph.expect("compile raw");
    let g_fmt = compile(&formatted).graph.expect("compile formatted");
    let raw_events: Vec<_> = g_raw
        .events
        .iter()
        .map(|e| (e.time_in_beats, &e.target_id, &e.event_type, &e.params))
        .collect();
    let fmt_events: Vec<_> = g_fmt
        .events
        .iter()
        .map(|e| (e.time_in_beats, &e.target_id, &e.event_type, &e.params))
        .collect();
    assert_eq!(raw_events, fmt_events);

    let mut rt_raw = AudioRuntime::new(SAMPLE_RATE_48K);
    rt_raw.load_graph(g_raw, false);
    let pcm_raw = rt_raw.render_offline(RENDER_DURATION_SECS);

    let mut rt_fmt = AudioRuntime::new(SAMPLE_RATE_48K);
    rt_fmt.load_graph(g_fmt, false);
    let pcm_fmt = rt_fmt.render_offline(RENDER_DURATION_SECS);

    assert_eq!(
        pcm_raw, pcm_fmt,
        "Multi-bar formatting must yield bit-exact identical stereo PCM audio"
    );
}

#[test]
fn tona_fmt_cli_walks_directories_recursively_skips_target_and_preserves_crlf() {
    let dir = tempfile::tempdir().expect("tempdir");
    let nested = dir.path().join("sub");
    let skipped = dir.path().join("target");
    fs::create_dir_all(&nested).expect("mkdir sub");
    fs::create_dir_all(&skipped).expect("mkdir target");

    let unformatted =
        "bpm: 120\r\n\r\nkick = Drum(#kick, punch: 0.85, decay: 220ms, tone: 0.4)\r\n";
    let target_file = nested.join("song.tona");
    let ignored_file = skipped.join("ignored.tona");
    fs::write(&target_file, unformatted).expect("write song.tona");
    fs::write(&ignored_file, unformatted).expect("write ignored.tona");

    let bin = env!("CARGO_BIN_EXE_tona-fmt");
    let check_before = Command::new(bin)
        .arg("--check")
        .arg(dir.path())
        .output()
        .expect("run tona-fmt --check before");
    assert!(
        !check_before.status.success(),
        "Expected --check to fail on unformatted nested file"
    );

    let fmt_run = Command::new(bin)
        .arg(dir.path())
        .output()
        .expect("run tona-fmt on directory");
    assert!(
        fmt_run.status.success(),
        "tona-fmt directory run failed: {}",
        String::from_utf8_lossy(&fmt_run.stderr)
    );

    let after = fs::read_to_string(&target_file).expect("read formatted song.tona");
    assert!(
        after.contains("kick = Drum(\r\n    #kick,\r\n"),
        "Formatted nested file must expand struct-style while preserving CRLF:\n{after:?}"
    );
    assert_eq!(
        fs::read_to_string(&ignored_file).expect("read ignored"),
        unformatted,
        "Files inside skipped `target/` directory must not be rewritten"
    );

    let check_after = Command::new(bin)
        .arg("--check")
        .arg(dir.path())
        .output()
        .expect("run tona-fmt --check after");
    assert!(
        check_after.status.success(),
        "Expected --check to succeed after formatting:\n{}",
        String::from_utf8_lossy(&check_after.stderr)
    );
}
