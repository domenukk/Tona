//! Track ML.92 integration tests: strict `SPEC.md` §§5–20 & Appendix B diagnostics,
//! lane-workspace ownership lyric/backslash handling, copyleft feature isolation,
//! unused dependency pruning, and `THIRD_PARTY_NOTICES.md` / `SECURITY.md` / `OFL.txt`.

use std::{
    fs,
    path::{Path, PathBuf},
};

use tonalang::{
    compile,
    types::{Diagnostic, DiagnosticCode, constants::SEVERITY_ERROR},
    workspace::build_ownership_map,
};

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("workspace root above crates/tonalang")
        .to_path_buf()
}

fn error_diags(src: &str) -> Vec<Diagnostic> {
    compile(src)
        .diagnostics
        .into_iter()
        .filter(|d| d.severity == SEVERITY_ERROR)
        .collect()
}

fn assert_has_error(src: &str, label: &str) -> Vec<Diagnostic> {
    let errs = error_diags(src);
    assert!(
        !errs.is_empty(),
        "Expected compile error for {label}, got 0 errors.\nSource:\n{src}"
    );
    errs
}

fn assert_compiles_clean(src: &str, label: &str) {
    let res = compile(src);
    assert!(
        res.diagnostics.is_empty(),
        "Expected 0 diagnostics for {label}, got: {:?}\nSource:\n{src}",
        res.diagnostics
    );
}

#[test]
fn wildcard_param_prefixes_and_cross_module_buckets_rejected() {
    let bad_cases = [
        (
            r#"s = Saw().eq(low_banana: 999)
#a 1bar { s [C3 _ _ _] }
"#,
            "Eq low_banana",
        ),
        (
            r#"s = Saw().eq(peak_unicorn: 3db)
#a 1bar { s [C3 _ _ _] }
"#,
            "Eq peak_unicorn",
        ),
        (
            r#"s = Saw().eq(band_nonsense: 1)
#a 1bar { s [C3 _ _ _] }
"#,
            "Eq band_nonsense",
        ),
        (
            r#"s = Saw().eq(eq_potato: 2)
#a 1bar { s [C3 _ _ _] }
"#,
            "Eq eq_potato",
        ),
        (
            r#"s = Saw().compress(l_bogus: 42, crossover_unicorn: 100hz)
#a 1bar { s [C3 _ _ _] }
"#,
            "Compressor l_bogus + crossover_unicorn",
        ),
        (
            r#"s = Saw().compress(punch: 0.5)
#a 1bar { s [C3 _ _ _] }
"#,
            "Compressor cross-bucket punch",
        ),
        (
            r#"s = Saw().bitcrush(wow: 0.9, packet_loss: 0.9, folds: 6)
#a 1bar { s [C3 _ _ _] }
"#,
            "Bitcrusher cross-bucket wow/packet_loss/folds",
        ),
        (
            r#"s = Saw().chorus(haas_ms: 20ms, shift: 100hz)
#a 1bar { s [C3 _ _ _] }
"#,
            "Chorus cross-bucket haas_ms/shift",
        ),
        (
            r#"s = Sample("@drums/snare.wav", slice_banana: 1)
#a 1bar { s [C3 _ _ _] }
"#,
            "Sampler slice_banana",
        ),
        (
            r#"s = Sample("@drums/snare.wav", loop_unicorn: 1)
#a 1bar { s [C3 _ _ _] }
"#,
            "Sampler loop_unicorn",
        ),
        (
            r#"s = Sample("@drums/snare.wav", grain_potato: 1)
#a 1bar { s [C3 _ _ _] }
"#,
            "Sampler grain_potato",
        ),
        (
            r#"s = Sample("@drums/snare.wav", clip_bogus: 1)
#a 1bar { s [C3 _ _ _] }
"#,
            "Sampler clip_bogus",
        ),
        (
            r#"s = Sample("@drums/snare.wav", voice_nonsense: 1)
#a 1bar { s [C3 _ _ _] }
"#,
            "Sampler voice_nonsense",
        ),
        (
            r#"d = SpectralDemask(crossover_unicorn: 100hz)
s = Saw()
s -> d
#a 1bar { s [C3 _ _ _] }
"#,
            "SpectralDemask crossover_unicorn",
        ),
    ];
    for (src, label) in bad_cases {
        let errs = assert_has_error(src, label);
        assert!(
            errs.iter()
                .any(|d| d.message.to_ascii_lowercase().contains("parameter")),
            "Expected unrecognized-parameter diagnostic for {label}, got: {errs:?}"
        );
    }

    // Multi-kwarg bad cases must report every invalid kwarg.
    let bitcrush_errs = error_diags(
        r#"s = Saw().bitcrush(wow: 0.9, packet_loss: 0.9, folds: 6)
#a 1bar { s [C3 _ _ _] }
"#,
    );
    for kw in ["wow", "packet_loss", "folds"] {
        assert!(
            bitcrush_errs.iter().any(|d| d.message.contains(kw)),
            "Expected error mentioning '{kw}' on .bitcrush(), got: {bitcrush_errs:?}"
        );
    }
    let chorus_errs = error_diags(
        r#"s = Saw().chorus(haas_ms: 20ms, shift: 100hz)
#a 1bar { s [C3 _ _ _] }
"#,
    );
    for kw in ["haas_ms", "shift"] {
        assert!(
            chorus_errs.iter().any(|d| d.message.contains(kw)),
            "Expected error mentioning '{kw}' on .chorus(), got: {chorus_errs:?}"
        );
    }

    // Legitimate module parameters and bridge aliases compile cleanly.
    assert_compiles_clean(
        r#"s = Saw().eq(low: 2db, low_freq: 100hz, mid: -1db, mid_freq: 1khz, mid_q: 1.2, high: 1.5db, high_freq: 8khz)
mb = MultibandCompressor(crossover1: 120hz, crossover2: 2.5khz, l_thresh: -18db, l_ratio: 3, m_thresh: -16db, m_ratio: 2.5, h_thresh: -14db, h_ratio: 2)
eq2 = Eq(low_gain: 1db, peak1_gain: -2db, peak1_freq: 400hz, peak1_q: 2.0, peak2_gain: 1db, peak2_freq: 3khz, peak2_q: 1.5, high_gain: 1db)
smp = Sample("@drums/snare.wav", loop_start: 0.1, loop_end: 0.8, rr_mode: #no_repeat)
gr = Granular(grain_size_ms: 40ms, grain_density: 0.6, pos_jitter: 0.2, pitch_spread: 0.1)
s -> mb -> eq2
#a 1bar {
    s [C3 _ E3 _]
    smp [C3 _ _ _]
    gr [C4 _ _ _]
}
song { #a }
"#,
        "valid Eq / MultibandCompressor / Sampler / Granular params",
    );
}

#[test]
fn track_kind_step_domains_enforced() {
    // Drum track rejects notes, chords, roman numerals, scale degrees, and slice integers.
    for (pat, label) in [
        ("C3 _ _ _", "drum pitched note"),
        ("Fm9 _ _ _", "drum chord symbol"),
        ("i _ _ _", "drum roman numeral"),
        ("1 b3 _ _", "drum scale degrees"),
        ("0 2 _ _", "drum slice integers"),
    ] {
        let src = format!(
            r#"k = Drum(#kick)
#a 1bar {{ k [{pat}] }}
song {{ #a }}
"#
        );
        assert_has_error(&src, label);
    }
    assert_compiles_clean(
        r#"k = Drum(#kick)
#a 1bar { k [X _ x o@0.5] }
song { #a }
"#,
        "drum hit glyphs",
    );

    // Melodic and sung Voice tracks reject bare slice `0`.
    assert_has_error(
        r#"s = Saw()
#a 1bar { s [0 _ _ _] }
song { #a }
"#,
        "melodic bare slice 0",
    );
    assert_has_error(
        r#"vx = Voice()
#a 1bar { vx [0 _ _ _] }
song { #a }
"#,
        "sung Voice bare slice 0",
    );
    // Speech-sliced Voice accepts slice integers.
    assert_compiles_clean(
        r#"vx = Voice(phrase: "one two three four", bars: 1, slice: 4)
#a 1bar { vx [0 1 2 3] }
song { #a }
"#,
        "speech-sliced Voice slice pattern",
    );

    // Sliced Sample(...).slice(N) rejects drum glyphs, chords, roman numerals, pitched notes, and >= N.
    for (pat, label) in [
        ("X _ x _", "sliced sampler drum glyphs"),
        ("Fm9 _ _ _", "sliced sampler chord symbol"),
        ("i _ _ _", "sliced sampler roman numeral"),
        ("C3 _ _ _", "sliced sampler pitched note"),
        ("0 4 _ _", "sliced sampler index == N"),
        ("0 99 _ _", "sliced sampler index 99 >= N"),
        ("0 99.rev _ _", "sliced sampler reversed index 99 >= N"),
    ] {
        let src = format!(
            r#"b = Sample("amen.wav").slice(4)
#a 1bar {{ b [{pat}] }}
song {{ #a }}
"#
        );
        assert_has_error(&src, label);
    }
    assert_compiles_clean(
        r#"b = Sample("amen.wav").slice(4)
#a 1bar { b [0 1 2.rev 3(pitch: +2semitones)].vel([0.8 0.5 0.9 0.6]).mask([1 0 1 1]) }
song { #a }
"#,
        "valid sliced sampler steps with numeric .vel and .mask arrays",
    );
    assert_has_error(
        r#"b = Sample("amen.wav").slice(4)
#a 1bar { b [0 1].interleave([C3 E3]) }
song { #a }
"#,
        "sliced sampler .interleave rejects pitched note argument",
    );
    assert_compiles_clean(
        r#"vx = Voice(phrase: "stamina", voice: #robot, pitch: C3, bars: 2, slice: 4)
#a 1bar { vx [0 1 2 3] }
song { #a }
"#,
        "single-word Voice(phrase:, slice: 4) accepts slice indices 0..3",
    );
    assert_compiles_clean(
        r#"p = Sample("@drums/snare.wav")
#a 1bar { p [C3 Eb3 G3 _] }
song { #a }
"#,
        "un-sliced melodic sampler accepts pitched notes",
    );
}

#[test]
fn chord_bindings_call_arg_order_duplicate_kwargs_prob_vel_and_packs() {
    // Chord-symbol binding names rejected (SPEC.md §3), while lower_snake_case names pass.
    for chord_name in ["Am7", "Fm9", "Dbmaj7", "Gm", "G6"] {
        let src = format!(
            r#"{chord_name} = Saw()
#a 1bar {{ {chord_name} [C3 _ _ _] }}
"#
        );
        assert_has_error(&src, &format!("chord binding {chord_name}"));
    }
    assert_compiles_clean(
        r#"i_1 = 2
v_1 = 3
gm = 0.5
fm2 = Fm()
g6 = Saw(gain: gm)
#a 1bar {
    fm2 [C4 _ _ _]
    g6 [C3 _ _ _]
}
song { #a }
"#,
        "lower_snake_case and lowercase alphanumeric names accepted",
    );

    // Positional argument after named argument rejected (SPEC.md §8.2).
    assert_has_error(
        r#"s = Saw().lpf(res: 0.5, 1khz)
#a 1bar { s [C3 _ _ _] }
"#,
        "positional after named arg",
    );

    // Duplicate named arguments rejected (SPEC.md §8.2).
    assert_has_error(
        r#"s = Saw(cutoff: 400hz, cutoff: 2khz)
#a 1bar { s [C3 _ _ _] }
"#,
        "duplicate named arg",
    );

    // Out-of-range step probability ?p rejected (SPEC.md §5.2).
    assert_has_error(
        r#"s = Saw()
#a 1bar { s [C3?1.5 _ _ _] }
song { #a }
"#,
        "step probability > 1.0",
    );

    // Out-of-range fractional velocity C3@1.5 reports accurate range error (never '@0.15').
    let vel_errs = assert_has_error(
        r#"s = Saw()
#a 1bar { s [C3@1.5 _ _ _] }
song { #a }
"#,
        "step velocity 1.5 > 1.0",
    );
    assert!(
        vel_errs.iter().all(|d| !d.message.contains("@0.15")
            && d.suggestion.as_deref() != Some("@0.15")
            && d.help.as_deref().is_none_or(|h| !h.contains("@0.15"))),
        "C3@1.5 must report accurate out-of-range velocity, not '@0.15': {vel_errs:?}"
    );

    // @pack/... validation (SPEC.md §14.1).
    for bad_pack in ["@breaks/amen.wav", "@vocals/hook.wav", "@nonexistent/x.wav"] {
        let src = format!(
            r#"s = Sample("{bad_pack}")
#a 1bar {{ s [C3 _ _ _] }}
song {{ #a }}
"#
        );
        let errs = assert_has_error(&src, bad_pack);
        assert!(
            errs.iter()
                .any(|d| d.code == Some(DiagnosticCode::MissingSampleFile)),
            "Expected MissingSampleFile for {bad_pack}, got: {errs:?}"
        );
    }
    assert_compiles_clean(
        r#"s = Sample("@drums/snare.wav")
u = Sample("@user/my_take.wav")
#a 1bar {
    s [C3 _ _ _]
    u [C3 _ _ _]
}
song { #a }
"#,
        "valid @drums and @user packs",
    );
}

#[test]
fn mix_master_feedback_loops_song_morph_section_kwargs_pitch_lock_and_appendix_b() {
    // Non-fader props on `mix { master ... }` rejected (SPEC.md §10).
    assert_has_error(
        r#"s = Saw()
mix {
    s -3db
    master -2db pan: 0.5 mute
}
#a 1bar { s [C3 _ _ _] }
song { #a }
"#,
        "mix master pan + mute",
    );
    assert_compiles_clean(
        r#"s = Saw()
mix {
    s -3db pan: -0.2
    master -2db
}
#a 1bar { s [C3 _ _ _] }
song { #a }
"#,
        "mix master fader only",
    );

    // Self-loop `x -> x` & self-containing `b = Bus(a, b)` -> AudioFeedbackLoop.
    let self_pipe = assert_has_error(
        r#"x = Saw()
x -> x
#a 1bar { x [C3 _ _ _] }
song { #a }
"#,
        "self-loop x -> x",
    );
    assert!(
        self_pipe
            .iter()
            .any(|d| d.code == Some(DiagnosticCode::AudioFeedbackLoop)),
        "Expected AudioFeedbackLoop on `x -> x`, got: {self_pipe:?}"
    );
    let self_bus = assert_has_error(
        r#"a = Saw()
b = Bus(a, b)
#s 1bar { a [C3 _ _ _] }
song { #s }
"#,
        "self-containing b = Bus(a, b)",
    );
    assert!(
        self_bus
            .iter()
            .any(|d| d.code == Some(DiagnosticCode::AudioFeedbackLoop)),
        "Expected AudioFeedbackLoop on `b = Bus(a, b)`, got: {self_bus:?}"
    );

    // `morph:` on `song {}` track row rejected (SPEC.md §13.3).
    assert_has_error(
        r#"s = Saw()
#a 2bars { s [C3 _ E3 _] }
song {
    #a
    s 1 #a morph: 1bar
}
"#,
        "morph: on song track row",
    );

    // Unknown section header kwargs rejected.
    assert_has_error(
        r#"s = Saw()
#a 4bars, bogus: 123 { s [C3 _ _ _] }
song { #a }
"#,
        "unknown section header kwarg",
    );

    // Canonical #smooth and #lin accepted alongside #scurve and #linear on morph_curve:.
    for curve in ["#smooth", "#lin", "#scurve", "#linear"] {
        let src = format!(
            r#"s = Saw()
#a 4bars {{ s [C3 _ E3 _] * 4 }}
#b 4bars, morph: 2bars, morph_curve: {curve} {{ s [G3 _ B3 _] * 4 }}
song {{
    #a
    #b
}}
"#
        );
        assert_compiles_clean(&src, &format!("section morph_curve: {curve}"));
    }

    // Out-of-range .pitch_lock formant: (-12..=12) & transpose: (-24..=24) (SPEC.md §14.4).
    for (kw, label) in [
        ("formant: 15semitones", "pitch_lock formant +15"),
        ("formant: -13semitones", "pitch_lock formant -13"),
        ("transpose: 30semitones", "pitch_lock transpose +30"),
        ("transpose: -25semitones", "pitch_lock transpose -25"),
    ] {
        let src = format!(
            r#"vox = Audio().pitch_lock(#scale, {kw})
#a 1bar {{ vox "amen.wav" }}
song {{ #a }}
"#
        );
        let errs = assert_has_error(&src, label);
        assert!(
            errs.iter().any(|d| d.message.contains("out of range")),
            "Expected out-of-range diagnostic for {label}, got: {errs:?}"
        );
    }
    assert_compiles_clean(
        r#"vox = Audio().pitch_lock(#scale, formant: -12semitones, transpose: +24semitones)
#a 1bar { vox "amen.wav" }
song { #a }
"#,
        "in-range pitch_lock formant & transpose",
    );

    // Appendix B removed spellings: #a.fast(2), drums {}, drumkit {}, Soundfont/Sfz/Rompler/Multisample.
    for (src, label) in [
        (
            r#"k = Drum(#kick)
#a 1bar { k [x _ x _] }
#a.fast(2)
"#,
            "#a.fast(2)",
        ),
        ("drums { }\n", "empty drums { }"),
        ("drumkit { }\n", "empty drumkit { }"),
        (
            r#"drums {
    kick punch: 0.8
}
#a 1bar { kick [x _ x _] }
"#,
            "drums { kick }",
        ),
        (
            r#"drumkit {
    kick punch: 0.8
}
#a 1bar { kick [x _ x _] }
"#,
            "drumkit { kick }",
        ),
        (
            r#"p = Soundfont("@user/a.sf2")
#a 1bar { p [C3 _ _ _] }
"#,
            "Soundfont(...)",
        ),
        (
            r#"p = Sfz("@user/a.sfz")
#a 1bar { p [C3 _ _ _] }
"#,
            "Sfz(...)",
        ),
        (
            r#"p = Rompler("@user/a.wav")
#a 1bar { p [C3 _ _ _] }
"#,
            "Rompler(...)",
        ),
        (
            r#"p = Multisample("@user/a.wav")
#a 1bar { p [C3 _ _ _] }
"#,
            "Multisample(...)",
        ),
    ] {
        let errs = assert_has_error(src, label);
        assert!(
            errs.iter()
                .any(|d| d.code == Some(DiagnosticCode::RemovedSpelling)),
            "Expected RemovedSpelling for {label}, got: {errs:?}"
        );
    }
}

#[test]
fn deduplicated_diagnostics_accurate_harmony_span_clean_voice_methods_and_ownership() {
    // SoloInMixBlock emitted once, not twice.
    let solo_errs = error_diags(
        r#"k = Drum(#kick)
mix {
    k -2db solo
}
#a 1bar { k [x _ x _] }
song { #a }
"#,
    );
    assert_eq!(
        solo_errs.len(),
        1,
        "Expected exactly 1 SoloInMixBlock error, got: {solo_errs:?}"
    );
    assert_eq!(solo_errs[0].code, Some(DiagnosticCode::SoloInMixBlock));

    // LyricWithoutVoice emitted once, not twice.
    let lyric_errs = error_diags(
        r#"s = Saw()
#a 1bar {
    s [C4 D4 E4 F4]
    "one two three four"
}
song { #a }
"#,
    );
    let lwv_count = lyric_errs
        .iter()
        .filter(|d| d.code == Some(DiagnosticCode::LyricWithoutVoice))
        .count();
    assert_eq!(
        lwv_count, 1,
        "Expected exactly 1 LyricWithoutVoice diagnostic, got: {lyric_errs:?}"
    );
    assert_eq!(
        lyric_errs.len(),
        1,
        "Expected no duplicate error alongside LyricWithoutVoice, got: {lyric_errs:?}"
    );

    // HarmonyIsNotATrack on `mix { harmony 0db }` points at real line/col (line 4, col 5), not 1:1.
    let harm_errs = error_diags(
        r#"s = Saw()
harmony [Cm7]
mix {
    harmony 0db
}
#a 1bar { s [C3 _ _ _] }
song { #a }
"#,
    );
    let h_diag = harm_errs
        .iter()
        .find(|d| d.code == Some(DiagnosticCode::HarmonyIsNotATrack))
        .unwrap_or_else(|| panic!("Expected HarmonyIsNotATrack, got: {harm_errs:?}"));
    assert_eq!(
        (h_diag.line, h_diag.column),
        (4, 5),
        "Expected real span (4, 5) on `mix {{ harmony 0db }}`, got: {h_diag:?}"
    );

    // Removed voice lyric methods emit clean RemovedSpelling without leaking internal `_voice_gain_`.
    for method in ["lyrics", "say", "sing"] {
        let src = format!(
            r#"vx = Voice(gain: -2db)
#a 1bar {{
    vx.{method}("hello")
}}
song {{ #a }}
"#
        );
        let errs = assert_has_error(&src, &format!("vx.{method}(...)"));
        assert!(
            errs.iter()
                .any(|d| d.code == Some(DiagnosticCode::RemovedSpelling)),
            "Expected RemovedSpelling on vx.{method}, got: {errs:?}"
        );
        assert!(
            errs.iter()
                .all(|d| !d.message.contains("_voice_gain_") && !d.message.contains("voice_0")),
            "Internal voice node ID leaked on vx.{method}: {errs:?}"
        );
    }

    // Ownership: lyric lines attached to Voice patterns & escaped backslash `\"\\\"` does not break spans.
    let lane_src = r#"vx = Voice()

vx [C4 D4 E4 F4]
"one two three four"

#verse 2bars {
    vx [C4 D4 E4 F4 | G4 F4 E4 D4]
    """
    one two three four
    five six sev-en
    """
}

song {
    #verse
    marker 1 "trail\\"
}
"#;
    let map = build_ownership_map(&[("main.tona", lane_src)]).expect("ownership map builds");
    let part = map
        .span_of(&tonalang::workspace::OwnedElement::SectionPart {
            track: "vx".to_string(),
            section: "verse".to_string(),
        })
        .expect("SectionPart for vx in #verse");
    let part_text = &lane_src[part.start_byte..part.end_byte];
    assert!(
        part_text.contains("five six sev-en") && part_text.ends_with("\"\"\""),
        "SectionPart must include attached multiline lyric string, got: {part_text:?}"
    );
    let marker = map
        .span_of(&tonalang::workspace::OwnedElement::Marker {
            pos: tonalang::workspace::SongPosition::at_bar(1),
        })
        .expect("Marker with escaped backslash parses cleanly");
    assert!(lane_src[marker.start_byte..marker.end_byte].contains("trail\\\\"));

    // Top-level Voice pattern + lyric line (single-line and multi-line) moves together into lane file.
    for (top_src, expected_lyric) in [
        (
            r#"bpm: 120

vx = Voice()
k = Drum(#kick)

vx [C4 D4 E4 F4]
"one two three four"
k [x _ x _]
"#,
            "\"one two three four\"",
        ),
        (
            r#"bpm: 120

vx = Voice()

vx [C4 D4 E4 F4 | G4 F4 E4 D4]/4
"""
one two three four
five six sev-en
"""
"#,
            "five six sev-en",
        ),
    ] {
        let lane_ws = tonalang::workspace::explode_into_lane_files(top_src)
            .unwrap_or_else(|err| panic!("Lane split failed on top-level Voice lyric: {err}"));
        let vx_lane = lane_ws.lane("vx").expect("vx lane exists");
        assert!(
            vx_lane.source.contains(expected_lyric),
            "tracks/vx.tona must own top-level Voice lyric {expected_lyric}, got:\n{}",
            vx_lane.source
        );
        assert!(
            !lane_ws.main_source.contains(expected_lyric),
            "main.tona must not retain orphaned lyric {expected_lyric}, got:\n{}",
            lane_ws.main_source
        );
    }

    // Escaped backslash in track constructor string must not swallow `.lpf(...)` device slot.
    let bs_src = r#"s = Sample("dir\\")
    .lpf(800hz) // filter comment
"#;
    let bs_map =
        build_ownership_map(&[("main.tona", bs_src)]).expect("escaped backslash ownership");
    let dev = bs_map
        .span_of(&tonalang::workspace::OwnedElement::Device {
            track: "s".to_string(),
            slot: 0,
        })
        .expect("Device slot 0 after escaped-backslash string literal");
    assert_eq!(&bs_src[dev.start_byte..dev.end_byte], ".lpf(800hz)");
}

#[test]
fn copyleft_isolation_unused_deps_pruned_and_notices_present() {
    let root = workspace_root();
    let vs_toml = fs::read_to_string(root.join("crates/tonalang/Cargo.toml"))
        .expect("read tonalang Cargo.toml");
    assert!(
        !vs_toml.contains("audio_engine/vst3"),
        "tonalang/Cargo.toml must not enable optional audio_engine/vst3 by default"
    );

    let ae_toml = fs::read_to_string(root.join("crates/tonband/Cargo.toml"))
        .expect("read tonband Cargo.toml");
    for pruned in [
        "rayon",
        "clap-sys",
        "memmap2",
        "spectrum-analyzer",
        "puremp3",
        "libafl_targets",
        "vst3-sys",
        "rusty_link",
        "mp3lame-encoder",
        "mp3lame-sys",
        "rusb",
        "libusb1-sys",
        "nih_plug",
        "git =",
    ] {
        assert!(
            !ae_toml.contains(pruned),
            "audio_engine/Cargo.toml must not declare banned/unused dependency `{pruned}`"
        );
    }
    assert!(
        ae_toml.contains("vst3 = { version = \"0.3\", optional = true }"),
        "audio_engine/Cargo.toml must use permissive crates.io `vst3 = \"0.3\"` for VST3 hosting"
    );
    assert!(
        ae_toml.contains("rusty_mp3 = { version = \"1.2.5\", optional = true }"),
        "audio_engine/Cargo.toml must use permissive pure-Rust `rusty_mp3` for MP3 encoding"
    );
    assert!(
        ae_toml.contains("nusb = { version = \"0.2.9\", optional = true }"),
        "audio_engine/Cargo.toml must use permissive pure-Rust `nusb` for USB HID transport"
    );
    assert!(
        !root.join("third_party").exists() && !root.join("crates/clack-host-node").exists(),
        "Vendored third_party/ directory and legacy duplicate crates/clack-host-node must stay removed"
    );
    let lock = fs::read_to_string(root.join("Cargo.lock")).expect("read Cargo.lock");
    for banned_pkg in [
        "name = \"vst3-sys\"",
        "name = \"nih_plug\"",
        "name = \"rusty_link\"",
        "name = \"mp3lame-encoder\"",
        "name = \"mp3lame-sys\"",
        "name = \"rusb\"",
        "name = \"libusb1-sys\"",
        "name = \"clack-host\"",
        "name = \"clack-plugin\"",
        "name = \"clack-extensions\"",
        "name = \"clack-common\"",
        "source = \"git+",
    ] {
        assert!(
            !lock.contains(banned_pkg),
            "Cargo.lock must contain zero GPL/LGPL, clack, or git+ packages; found `{banned_pkg}`"
        );
    }
    assert!(
        ae_toml.contains("hw-alsa") && ae_toml.contains("hw-jack"),
        "audio_engine/Cargo.toml must preserve hw-alsa and hw-jack features"
    );

    let notices = fs::read_to_string(root.join("THIRD_PARTY_NOTICES.md"))
        .expect("THIRD_PARTY_NOTICES.md must exist");
    for removed_notice in [
        "third_party/tiny_http",
        "third_party/bevy_tasks",
        "rusty_link",
        "mp3lame",
        "vst3-sys",
        "nih_plug",
        "rusb",
        "libusb1-sys",
    ] {
        assert!(
            !notices.contains(removed_notice),
            "THIRD_PARTY_NOTICES.md must not reference removed dependency `{removed_notice}`"
        );
    }
    for required in [
        "rusty_mp3",
        "nusb",
        "lan_udp.rs",
        "vst3-export",
        "symphonia",
        "smartstring",
        "FiraSans-Bold",
        "NotoSansMono-Regular",
        "OFL-1.1",
    ] {
        assert!(
            notices.contains(required),
            "THIRD_PARTY_NOTICES.md must document `{required}`"
        );
    }

    let ofl = fs::read_to_string(root.join("assets/fonts/OFL.txt"))
        .expect("assets/fonts/OFL.txt must exist");
    assert!(
        ofl.contains("SIL OPEN FONT LICENSE") && ofl.contains("Version 1.1"),
        "assets/fonts/OFL.txt must contain SIL Open Font License 1.1 text"
    );

    let sec = fs::read_to_string(root.join("SECURITY.md")).expect("SECURITY.md must exist");
    for required in ["Security Advisories", "tona-server", "Supported Versions"] {
        assert!(
            sec.contains(required),
            "SECURITY.md must cover `{required}`"
        );
    }

    let vocal_mod = fs::read_to_string(root.join("crates/tonband/src/dsp/vocal_synth/mod.rs"))
        .expect("read vocal_synth/mod.rs");
    for token in vocal_mod
        .to_ascii_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '-')
        .filter(|s| !s.is_empty())
    {
        use sha2::{Digest, Sha256};
        let mut h = Sha256::new();
        h.update(b"tona-confidentiality-v1:");
        h.update(token.as_bytes());
        let digest = h.finalize();
        assert_ne!(
            &digest[..4],
            &[0xd6, 0x65, 0x04, 0xdc],
            "vocal_synth/mod.rs must not mention internal model codenames"
        );
    }
}
