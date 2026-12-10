//! Dedicated conformance tests for canonical `tona-fmt` `SPEC.md` §18 upgrades:
//! - Rule A: calls stay on one line whenever the statement fits in 100 characters and format
//!   struct-style (4-space indentation, trailing commas, nested call indentation) only when
//!   they do not; `preset` chain splitting; `lens::device_args` knob transitions.
//! - Rule B: Multi-bar `[ ` / `| ` / ` ]` vertical step-column alignment with bit-exact
//!   identical compiled events and rendered stereo PCM audio.
//! - Rule C: over-wide top-level `a + b + ...` concatenations wrap one operand per line with
//!   `+` under `=`, inline `kit { }` blocks keep their place, and beat grouping counts sized
//!   steps (`_:12`, `~:7`) by their length.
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
fn rule_a_fit_based_inline_calls_struct_style_overflow_nesting_preset_chains_and_comments() {
    // 1. Every call that fits in 100 characters stays inline; the over-wide chain still splits
    //    one device per line.
    let raw_preset = "\
preset WarmPad = PolySynth(voices: 10, waveform: #pad, slop: 0.34, cutoff: 3.8khz, gain: 2.95).chorus(#ensemble, warmth: 0.44, mix: 0.28).reverb(#hall, decay: 2.6s, damp: 0.4, er_level: 0.22, mix: 0.28)
";
    let expected_preset = "\
preset WarmPad = PolySynth(voices: 10, waveform: #pad, slop: 0.34, cutoff: 3.8khz, gain: 2.95)
    .chorus(#ensemble, warmth: 0.44, mix: 0.28)
    .reverb(#hall, decay: 2.6s, damp: 0.4, er_level: 0.22, mix: 0.28)
";
    let fmt_preset = tona_fmt(raw_preset);
    assert_eq!(fmt_preset, expected_preset);
    assert_eq!(tona_fmt(&fmt_preset), fmt_preset);

    // 2. Chain-fragment preset starting with `.` (`preset dub = .tape(...).delay(...).reverb(...)`).
    let raw_frag = "\
preset dub = .tape(drive: 1.25, head_bump: 0.32, tone: 8.5khz, mix: 0.45).delay(time: 3/16, feedback: 0.62, mix: 0.48).reverb(#plate, decay: 2.4s, damp: 0.44, er_level: 0.22, mix: 0.34)
";
    let expected_frag = "\
preset dub = .tape(drive: 1.25, head_bump: 0.32, tone: 8.5khz, mix: 0.45)
    .delay(time: 3/16, feedback: 0.62, mix: 0.48)
    .reverb(#plate, decay: 2.4s, damp: 0.44, er_level: 0.22, mix: 0.34)
";
    let fmt_frag = tona_fmt(raw_frag);
    assert_eq!(fmt_frag, expected_frag);
    assert_eq!(tona_fmt(&fmt_frag), fmt_frag);

    // 3. A struct-style call that fits on one line collapses back to a compact one-liner,
    //    whatever its argument count.
    let multiline_fitting = r#"bpm: 120

kick = Drum(
    #kick,
    pitch: 0.16,
    decay: 300ms,
    punch: 0.44,
    gain: 0.64,
    analog_drift: 0.14,
)
"#;
    assert_eq!(
        tona_fmt(multiline_fitting),
        r#"bpm: 120

kick = Drum(#kick, pitch: 0.16, decay: 300ms, punch: 0.44, gain: 0.64, analog_drift: 0.14)
"#
    );

    // 4. A call wider than 100 characters formats struct-style, one argument per line.
    let raw_wide = "\
preset Wide = PolySynth(voices: 10, waveform: #pad, waveform_secondary: #saw, osc_mix: 0.4, slop: 0.34, cutoff: 3.8khz, gain: 2.95)
";
    let expected_wide = "\
preset Wide = PolySynth(
    voices: 10,
    waveform: #pad,
    waveform_secondary: #saw,
    osc_mix: 0.4,
    slop: 0.34,
    cutoff: 3.8khz,
    gain: 2.95,
)
";
    let fmt_wide = tona_fmt(raw_wide);
    assert_eq!(fmt_wide, expected_wide);
    assert_eq!(tona_fmt(&fmt_wide), fmt_wide);

    // 5. Nested calls indent 4 spaces per level; a nested call that fits stays inline.
    let nested = "\
preset Cloud = Granular(resample(PolySynth(voices: 4, waveform: #pad, cutoff: 2.8khz, gain: 3.6), dur: 1bar, notes: [C4:1bar]), size: 160ms, density: 44, position: 0.35, gain: 0.5)
";
    let expected_nested = "\
preset Cloud = Granular(
    resample(
        PolySynth(voices: 4, waveform: #pad, cutoff: 2.8khz, gain: 3.6),
        dur: 1bar,
        notes: [C4:1bar],
    ),
    size: 160ms,
    density: 44,
    position: 0.35,
    gain: 0.5,
)
";
    let fmt_nested = tona_fmt(nested);
    assert_eq!(fmt_nested, expected_nested);
    assert_eq!(tona_fmt(&fmt_nested), fmt_nested);

    // 6. Control-flow headers (`fn`), lambdas `(a, b, c, d) => ...`, and commented multi-line calls stay safe.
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
fn rule_a_device_arg_insert_and_reset_transitions_are_always_canonical() {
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
            r#"kick  = Drum(#kick, punch: 0.85, decay: 220ms, tone: 0.4)
snare = Drum(#snare)
"#
        ),
        "A 4-argument call that fits must stay inline:\n{}",
        added.new_source
    );

    let removed = reset_device_arg(&added.new_source, "kick", 0, "tone")
        .expect("resetting the 4th arg must restore the original line");
    assert_eq!(removed.new_source, base);
    assert_eq!(format_script(&removed.new_source), removed.new_source);
}

/// One compiled event as `(beat, type, sorted parameters)` for order-independent comparison.
type ComparableEvent = (f64, String, Vec<(String, String)>);

#[test]
fn rule_c_concat_wrapping_inline_kit_placement_and_sized_step_beat_grouping() {
    // 1. An over-wide top-level concatenation wraps one operand per line with `+` under `=`;
    //    one that fits stays on one line, and both spellings of a continuation are rejoined.
    let raw = "\
bpm: 134

hook = [D5@0.92 _ A4@0.8 D5@0.88  _ F5@0.92 E5@0.84 D5@0.86] + [A4@0.88 _ _ F4@0.8  A4@0.86 _ D5@0.9 _] + [D5@0.92 _ Bb4@0.8 D5@0.88  _ G5@0.94 F5@0.86 D5@0.86]
tail = [D5 _ A4 D5]
     + [A4 _ _ F4]
";
    let expected = "\
bpm: 134

hook = [D5@0.92 _ A4@0.8 D5@0.88  _ F5@0.92 E5@0.84 D5@0.86]
     + [A4@0.88 _ _ F4@0.8  A4@0.86 _ D5@0.9 _]
     + [D5@0.92 _ Bb4@0.8 D5@0.88  _ G5@0.94 F5@0.86 D5@0.86]
tail = [D5 _ A4 D5] + [A4 _ _ F4]
";
    let formatted = tona_fmt(raw);
    assert_eq!(formatted, expected);
    assert_eq!(tona_fmt(&formatted), formatted, "must be idempotent");

    let trailing_operator = "\
bpm: 134

tail = [D5 _ A4 D5] +
    [A4 _ _ F4]
";
    assert!(
        tona_fmt(trailing_operator).contains("tail = [D5 _ A4 D5] + [A4 _ _ F4]\n"),
        "a dangling `+` must rejoin its operand"
    );

    // Event parameters live in a hash map, so they are compared as a sorted list.
    let events_of = |src: &str| -> Vec<ComparableEvent> {
        let lead = "\nlead = Saw()\n#a 3bars {\n    lead hook\n}\nsong {\n    #a\n}\n";
        compile(&format!("{src}{lead}"))
            .graph
            .expect("compile")
            .events
            .iter()
            .map(|e| {
                let mut params: Vec<(String, String)> = e
                    .params
                    .iter()
                    .map(|(key, value)| (key.clone(), value.to_string()))
                    .collect();
                params.sort();
                (e.time_in_beats, e.event_type.clone(), params)
            })
            .collect()
    };
    assert_eq!(
        events_of(raw),
        events_of(&formatted),
        "wrapping a concatenation must not change the compiled events"
    );

    // 2. An inline `kit { }` block declares tracks and keeps its place before the sections.
    let with_kit = "\
bpm: 120

kit {
    kick  #kick  (punch: 0.62, decay: 165ms)
    snare #snare (snap: 0.52)
}

#main 1bar {
    kick  [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    snare [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]
}

song {
    #main
}
";
    let fmt_kit = tona_fmt(with_kit);
    let kit_at = fmt_kit.find("kit {").expect("kit block kept");
    let section_at = fmt_kit.find("#main").expect("section kept");
    assert!(
        kit_at < section_at,
        "inline kit must stay above the sections:\n{fmt_kit}"
    );
    assert_eq!(tona_fmt(&fmt_kit), fmt_kit);

    // 3. Sized steps advance the beat grid by their length, so the double space still marks
    //    a real beat boundary after `_:12` / `~:7`.
    let sized = "\
bpm: 120

lift = [_:12 _ _ X _]
held = [_ _ _ _ A4@0.62 ~:7 C5@0.66 ~ ~ ~]
";
    let fmt_sized = tona_fmt(sized);
    assert!(
        fmt_sized.contains("lift = [_:12  _ _ X _]\n"),
        "{fmt_sized}"
    );
    assert!(
        fmt_sized.contains("held = [_ _ _ _  A4@0.62 ~:7  C5@0.66 ~ ~ ~]\n"),
        "{fmt_sized}"
    );
    assert_eq!(tona_fmt(&fmt_sized), fmt_sized);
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

    // Missing spaces after `,` and `:` make the file non-canonical; the call itself fits on one
    // line and must stay there (`SPEC.md` §18.6).
    let unformatted = "bpm: 120\r\n\r\nkick = Drum(#kick,punch:0.85,decay:220ms,tone:0.4)\r\n";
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
        after.contains("kick = Drum(#kick, punch: 0.85, decay: 220ms, tone: 0.4)\r\n"),
        "Formatted nested file must normalize spacing on one line while preserving CRLF:\n{after:?}"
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
