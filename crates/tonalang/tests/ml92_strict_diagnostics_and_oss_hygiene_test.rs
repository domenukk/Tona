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
            "s = Saw().eq(low_banana: 999)\n#a 1bar { s [C3 _ _ _] }\n",
            "Eq low_banana",
        ),
        (
            "s = Saw().eq(peak_unicorn: 3db)\n#a 1bar { s [C3 _ _ _] }\n",
            "Eq peak_unicorn",
        ),
        (
            "s = Saw().eq(band_nonsense: 1)\n#a 1bar { s [C3 _ _ _] }\n",
            "Eq band_nonsense",
        ),
        (
            "s = Saw().eq(eq_potato: 2)\n#a 1bar { s [C3 _ _ _] }\n",
            "Eq eq_potato",
        ),
        (
            "s = Saw().compress(l_bogus: 42, crossover_unicorn: 100hz)\n#a 1bar { s [C3 _ _ _] }\n",
            "Compressor l_bogus + crossover_unicorn",
        ),
        (
            "s = Saw().compress(punch: 0.5)\n#a 1bar { s [C3 _ _ _] }\n",
            "Compressor cross-bucket punch",
        ),
        (
            "s = Saw().bitcrush(wow: 0.9, packet_loss: 0.9, folds: 6)\n#a 1bar { s [C3 _ _ _] }\n",
            "Bitcrusher cross-bucket wow/packet_loss/folds",
        ),
        (
            "s = Saw().chorus(haas_ms: 20ms, shift: 100hz)\n#a 1bar { s [C3 _ _ _] }\n",
            "Chorus cross-bucket haas_ms/shift",
        ),
        (
            "s = Sample(\"@drums/snare.wav\", slice_banana: 1)\n#a 1bar { s [C3 _ _ _] }\n",
            "Sampler slice_banana",
        ),
        (
            "s = Sample(\"@drums/snare.wav\", loop_unicorn: 1)\n#a 1bar { s [C3 _ _ _] }\n",
            "Sampler loop_unicorn",
        ),
        (
            "s = Sample(\"@drums/snare.wav\", grain_potato: 1)\n#a 1bar { s [C3 _ _ _] }\n",
            "Sampler grain_potato",
        ),
        (
            "s = Sample(\"@drums/snare.wav\", clip_bogus: 1)\n#a 1bar { s [C3 _ _ _] }\n",
            "Sampler clip_bogus",
        ),
        (
            "s = Sample(\"@drums/snare.wav\", voice_nonsense: 1)\n#a 1bar { s [C3 _ _ _] }\n",
            "Sampler voice_nonsense",
        ),
        (
            "d = SpectralDemask(crossover_unicorn: 100hz)\ns = Saw()\ns -> d\n#a 1bar { s [C3 _ _ _] }\n",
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
        "s = Saw().bitcrush(wow: 0.9, packet_loss: 0.9, folds: 6)\n#a 1bar { s [C3 _ _ _] }\n",
    );
    for kw in ["wow", "packet_loss", "folds"] {
        assert!(
            bitcrush_errs.iter().any(|d| d.message.contains(kw)),
            "Expected error mentioning '{kw}' on .bitcrush(), got: {bitcrush_errs:?}"
        );
    }
    let chorus_errs =
        error_diags("s = Saw().chorus(haas_ms: 20ms, shift: 100hz)\n#a 1bar { s [C3 _ _ _] }\n");
    for kw in ["haas_ms", "shift"] {
        assert!(
            chorus_errs.iter().any(|d| d.message.contains(kw)),
            "Expected error mentioning '{kw}' on .chorus(), got: {chorus_errs:?}"
        );
    }

    // Legitimate module parameters and bridge aliases compile cleanly.
    assert_compiles_clean(
        "s = Saw().eq(low: 2db, low_freq: 100hz, mid: -1db, mid_freq: 1khz, mid_q: 1.2, high: 1.5db, high_freq: 8khz)\n\
         mb = MultibandCompressor(crossover1: 120hz, crossover2: 2.5khz, l_thresh: -18db, l_ratio: 3, m_thresh: -16db, m_ratio: 2.5, h_thresh: -14db, h_ratio: 2)\n\
         eq2 = Eq(low_gain: 1db, peak1_gain: -2db, peak1_freq: 400hz, peak1_q: 2.0, peak2_gain: 1db, peak2_freq: 3khz, peak2_q: 1.5, high_gain: 1db)\n\
         smp = Sample(\"@drums/snare.wav\", loop_start: 0.1, loop_end: 0.8, rr_mode: #no_repeat)\n\
         gr = Granular(grain_size_ms: 40ms, grain_density: 0.6, pos_jitter: 0.2, pitch_spread: 0.1)\n\
         s -> mb -> eq2\n\
         #a 1bar {\n    s [C3 _ E3 _]\n    smp [C3 _ _ _]\n    gr [C4 _ _ _]\n}\n\
         song { #a }\n",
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
        let src = format!("k = Drum(#kick)\n#a 1bar {{ k [{pat}] }}\nsong {{ #a }}\n");
        assert_has_error(&src, label);
    }
    assert_compiles_clean(
        "k = Drum(#kick)\n#a 1bar { k [X _ x o@0.5] }\nsong { #a }\n",
        "drum hit glyphs",
    );

    // Melodic and sung Voice tracks reject bare slice `0`.
    assert_has_error(
        "s = Saw()\n#a 1bar { s [0 _ _ _] }\nsong { #a }\n",
        "melodic bare slice 0",
    );
    assert_has_error(
        "vx = Voice()\n#a 1bar { vx [0 _ _ _] }\nsong { #a }\n",
        "sung Voice bare slice 0",
    );
    // Speech-sliced Voice accepts slice integers.
    assert_compiles_clean(
        "vx = Voice(phrase: \"one two three four\", bars: 1, slice: 4)\n#a 1bar { vx [0 1 2 3] }\nsong { #a }\n",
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
        let src =
            format!("b = Sample(\"amen.wav\").slice(4)\n#a 1bar {{ b [{pat}] }}\nsong {{ #a }}\n");
        assert_has_error(&src, label);
    }
    assert_compiles_clean(
        "b = Sample(\"amen.wav\").slice(4)\n#a 1bar { b [0 1 2.rev 3(pitch: +2semitones)].vel([0.8 0.5 0.9 0.6]).mask([1 0 1 1]) }\nsong { #a }\n",
        "valid sliced sampler steps with numeric .vel and .mask arrays",
    );
    assert_has_error(
        "b = Sample(\"amen.wav\").slice(4)\n#a 1bar { b [0 1].interleave([C3 E3]) }\nsong { #a }\n",
        "sliced sampler .interleave rejects pitched note argument",
    );
    assert_compiles_clean(
        "vx = Voice(phrase: \"stamina\", voice: #robot, pitch: C3, bars: 2, slice: 4)\n#a 1bar { vx [0 1 2 3] }\nsong { #a }\n",
        "single-word Voice(phrase:, slice: 4) accepts slice indices 0..3",
    );
    assert_compiles_clean(
        "p = Sample(\"@drums/snare.wav\")\n#a 1bar { p [C3 Eb3 G3 _] }\nsong { #a }\n",
        "un-sliced melodic sampler accepts pitched notes",
    );
}

#[test]
fn chord_bindings_call_arg_order_duplicate_kwargs_prob_vel_and_packs() {
    // Chord-symbol binding names rejected (SPEC.md §3), while lower_snake_case names pass.
    for chord_name in ["Am7", "Fm9", "Dbmaj7", "Gm", "G6"] {
        let src = format!("{chord_name} = Saw()\n#a 1bar {{ {chord_name} [C3 _ _ _] }}\n");
        assert_has_error(&src, &format!("chord binding {chord_name}"));
    }
    assert_compiles_clean(
        "i_1 = 2\nv_1 = 3\ngm = 0.5\nfm2 = Fm()\ng6 = Saw(gain: gm)\n#a 1bar {\n    fm2 [C4 _ _ _]\n    g6 [C3 _ _ _]\n}\nsong { #a }\n",
        "lower_snake_case and lowercase alphanumeric names accepted",
    );

    // Positional argument after named argument rejected (SPEC.md §8.2).
    assert_has_error(
        "s = Saw().lpf(res: 0.5, 1khz)\n#a 1bar { s [C3 _ _ _] }\n",
        "positional after named arg",
    );

    // Duplicate named arguments rejected (SPEC.md §8.2).
    assert_has_error(
        "s = Saw(cutoff: 400hz, cutoff: 2khz)\n#a 1bar { s [C3 _ _ _] }\n",
        "duplicate named arg",
    );

    // Out-of-range step probability ?p rejected (SPEC.md §5.2).
    assert_has_error(
        "s = Saw()\n#a 1bar { s [C3?1.5 _ _ _] }\nsong { #a }\n",
        "step probability > 1.0",
    );

    // Out-of-range fractional velocity C3@1.5 reports accurate range error (never '@0.15').
    let vel_errs = assert_has_error(
        "s = Saw()\n#a 1bar { s [C3@1.5 _ _ _] }\nsong { #a }\n",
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
        let src =
            format!("s = Sample(\"{bad_pack}\")\n#a 1bar {{ s [C3 _ _ _] }}\nsong {{ #a }}\n");
        let errs = assert_has_error(&src, bad_pack);
        assert!(
            errs.iter()
                .any(|d| d.code == Some(DiagnosticCode::MissingSampleFile)),
            "Expected MissingSampleFile for {bad_pack}, got: {errs:?}"
        );
    }
    assert_compiles_clean(
        "s = Sample(\"@drums/snare.wav\")\nu = Sample(\"@user/my_take.wav\")\n#a 1bar {\n    s [C3 _ _ _]\n    u [C3 _ _ _]\n}\nsong { #a }\n",
        "valid @drums and @user packs",
    );
}

#[test]
fn mix_master_feedback_loops_song_morph_section_kwargs_pitch_lock_and_appendix_b() {
    // Non-fader props on `mix { master ... }` rejected (SPEC.md §10).
    assert_has_error(
        "s = Saw()\nmix {\n    s -3db\n    master -2db pan: 0.5 mute\n}\n#a 1bar { s [C3 _ _ _] }\nsong { #a }\n",
        "mix master pan + mute",
    );
    assert_compiles_clean(
        "s = Saw()\nmix {\n    s -3db pan: -0.2\n    master -2db\n}\n#a 1bar { s [C3 _ _ _] }\nsong { #a }\n",
        "mix master fader only",
    );

    // Self-loop `x -> x` & self-containing `b = Bus(a, b)` -> AudioFeedbackLoop.
    let self_pipe = assert_has_error(
        "x = Saw()\nx -> x\n#a 1bar { x [C3 _ _ _] }\nsong { #a }\n",
        "self-loop x -> x",
    );
    assert!(
        self_pipe
            .iter()
            .any(|d| d.code == Some(DiagnosticCode::AudioFeedbackLoop)),
        "Expected AudioFeedbackLoop on `x -> x`, got: {self_pipe:?}"
    );
    let self_bus = assert_has_error(
        "a = Saw()\nb = Bus(a, b)\n#s 1bar { a [C3 _ _ _] }\nsong { #s }\n",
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
        "s = Saw()\n#a 2bars { s [C3 _ E3 _] }\nsong {\n    #a\n    s 1 #a morph: 1bar\n}\n",
        "morph: on song track row",
    );

    // Unknown section header kwargs rejected.
    assert_has_error(
        "s = Saw()\n#a 4bars, bogus: 123 { s [C3 _ _ _] }\nsong { #a }\n",
        "unknown section header kwarg",
    );

    // Canonical #smooth and #lin accepted alongside #scurve and #linear on morph_curve:.
    for curve in ["#smooth", "#lin", "#scurve", "#linear"] {
        let src = format!(
            "s = Saw()\n\
             #a 4bars {{ s [C3 _ E3 _] * 4 }}\n\
             #b 4bars, morph: 2bars, morph_curve: {curve} {{ s [G3 _ B3 _] * 4 }}\n\
             song {{\n    #a\n    #b\n}}\n"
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
            "vox = Audio().pitch_lock(#scale, {kw})\n#a 1bar {{ vox \"amen.wav\" }}\nsong {{ #a }}\n"
        );
        let errs = assert_has_error(&src, label);
        assert!(
            errs.iter().any(|d| d.message.contains("out of range")),
            "Expected out-of-range diagnostic for {label}, got: {errs:?}"
        );
    }
    assert_compiles_clean(
        "vox = Audio().pitch_lock(#scale, formant: -12semitones, transpose: +24semitones)\n#a 1bar { vox \"amen.wav\" }\nsong { #a }\n",
        "in-range pitch_lock formant & transpose",
    );

    // Appendix B removed spellings: #a.fast(2), drums {}, drumkit {}, Soundfont/Sfz/Rompler/Multisample.
    for (src, label) in [
        (
            "k = Drum(#kick)\n#a 1bar { k [x _ x _] }\n#a.fast(2)\n",
            "#a.fast(2)",
        ),
        ("drums { }\n", "empty drums { }"),
        ("drumkit { }\n", "empty drumkit { }"),
        (
            "drums {\n    kick punch: 0.8\n}\n#a 1bar { kick [x _ x _] }\n",
            "drums { kick }",
        ),
        (
            "drumkit {\n    kick punch: 0.8\n}\n#a 1bar { kick [x _ x _] }\n",
            "drumkit { kick }",
        ),
        (
            "p = Soundfont(\"@user/a.sf2\")\n#a 1bar { p [C3 _ _ _] }\n",
            "Soundfont(...)",
        ),
        (
            "p = Sfz(\"@user/a.sfz\")\n#a 1bar { p [C3 _ _ _] }\n",
            "Sfz(...)",
        ),
        (
            "p = Rompler(\"@user/a.wav\")\n#a 1bar { p [C3 _ _ _] }\n",
            "Rompler(...)",
        ),
        (
            "p = Multisample(\"@user/a.wav\")\n#a 1bar { p [C3 _ _ _] }\n",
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
        "k = Drum(#kick)\nmix {\n    k -2db solo\n}\n#a 1bar { k [x _ x _] }\nsong { #a }\n",
    );
    assert_eq!(
        solo_errs.len(),
        1,
        "Expected exactly 1 SoloInMixBlock error, got: {solo_errs:?}"
    );
    assert_eq!(solo_errs[0].code, Some(DiagnosticCode::SoloInMixBlock));

    // LyricWithoutVoice emitted once, not twice.
    let lyric_errs = error_diags(
        "s = Saw()\n#a 1bar {\n    s [C4 D4 E4 F4]\n    \"one two three four\"\n}\nsong { #a }\n",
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
        "s = Saw()\nharmony [Cm7]\nmix {\n    harmony 0db\n}\n#a 1bar { s [C3 _ _ _] }\nsong { #a }\n",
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
            "vx = Voice(gain: -2db)\n#a 1bar {{\n    vx.{method}(\"hello\")\n}}\nsong {{ #a }}\n"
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
    let lane_src = "vx = Voice()\n\n\
        vx [C4 D4 E4 F4]\n\
        \"one two three four\"\n\n\
        #verse 2bars {\n    \
            vx [C4 D4 E4 F4 | G4 F4 E4 D4]\n    \
            \"\"\"\n    \
            one two three four\n    \
            five six sev-en\n    \
            \"\"\"\n\
        }\n\n\
        song {\n    \
            #verse\n    \
            marker 1 \"trail\\\\\"\n\
        }\n";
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
            "bpm: 120\n\nvx = Voice()\nk = Drum(#kick)\n\nvx [C4 D4 E4 F4]\n\"one two three four\"\nk [x _ x _]\n",
            "\"one two three four\"",
        ),
        (
            "bpm: 120\n\nvx = Voice()\n\nvx [C4 D4 E4 F4 | G4 F4 E4 D4]/4\n\"\"\"\none two three four\nfive six sev-en\n\"\"\"\n",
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
    let bs_src = "s = Sample(\"dir\\\\\")\n    .lpf(800hz) // filter comment\n";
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
        ae_toml.contains("# License note:") && ae_toml.contains("GPL") && ae_toml.contains("LGPL"),
        "audio_engine/Cargo.toml must document # License note: on opt-in copyleft features"
    );
    assert!(
        ae_toml.contains("hw-alsa") && ae_toml.contains("hw-jack"),
        "audio_engine/Cargo.toml must preserve hw-alsa and hw-jack features"
    );

    let notices = fs::read_to_string(root.join("THIRD_PARTY_NOTICES.md"))
        .expect("THIRD_PARTY_NOTICES.md must exist");
    assert!(
        !notices.contains("third_party/tiny_http"),
        "THIRD_PARTY_NOTICES.md must not reference removed vendored HTTP fork"
    );
    for required in [
        "nih_plug",
        "vst3-sys",
        "mp3lame",
        "rusty_link",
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
