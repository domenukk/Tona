//! Comprehensive Conformance & Integration Tests for `ML.57`:
//! - `SPEC.md` §2 & §18 `tona_fmt` / `tona_fmt_fix` canonical rules:
//!   - Group order (`Header` -> `Use` -> `Settings` including `harmony [...]` -> ... -> `Live`) with 1 blank line between distinct groups.
//!   - Dotless units (`120hz`, `-3db`, `4bars`), `>= 1000hz` -> `khz`, `>= 1000ms` -> `s`, trailing `.0` stripped, `.5` -> `0.5`, `1cents` -> `1cent`.
//!   - Multiline device chains (`>= 3` `.device(...)` calls or `> 100` chars) indented by 4 spaces.
//!   - `song { }` 4-group ordering & column alignment (`SPEC.md` §13.4) and lyric lines indented one level deeper under `Voice` patterns.
//!   - `tona_fmt_fix` Appendix B rewrites (`.chords([...], step:, vels:)`, `Voice("words")` -> lyric line, param aliases, `.ladder` / `.ping_pong_delay`).
//! - `SPEC.md` §19 Zero-legacy lens codegen (dotless units, `.effect()`, `Drum(#kick)`, `Osc(#saw)`, `Sample("kick.wav")`, bare `inst [...]` / `inst [x(k, n)]`, zero EOF comment directives).
//! - `SPEC.md` §17 & §19.1 `OwnedElement::SectionRow`, dotless `SongPosition` offsets, `DuplicateSectionLength` on equal explicit lengths, and Ironclad UI Codegen Validity Invariant.

use tonalang::{
    ast::{SongTimeOffset, SongTimePos},
    compile,
    formatter::{format_script, tona_fmt, tona_fmt_fix},
    lens::{
        ArgValue, DrumStepState, ParamValueUnit, TrackMixMutation,
        arrangement_and_fx::{
            duplicate_section, insert_effect_into_chain, resize_section_beats,
            spawn_instrument_in_script,
        },
        curves::{format_frequency_hz, format_gain_db_value, format_time_ms, update_track_filter},
        device_args::{format_arg_value, set_device_arg},
        drums::{set_drum_euclidean_with_rotation, set_drum_step_cell},
        mix::{format_gain_db, update_mix_row},
        modulators::add_modulator_declaration,
        presets::get_factory_device_presets,
        values::apply_value_scrub,
        workspace::{
            set_master_limiter_in_source, set_project_swing_in_source, slip_audio_clip_offset,
            upsert_marker_in_source,
        },
    },
    types::{DiagnosticCode, constants::SEVERITY_ERROR},
    workspace::{
        OwnedElement, SongPosition, TonaWorkspace, add_lane, build_ownership_map,
        explode_into_lane_files,
    },
};

#[test]
fn test_ml57_canonical_block_order_and_blank_lines_between_groups() {
    // Even when items are already in canonical order without blank lines, tona_fmt must
    // enforce a single blank line between distinct top-level groups, and order Use before Settings.
    let unspaced_canonical = "\
// Song Header
use \"tracks/kick.tona\"
bpm: 124
root: F3
scale: #minor
harmony [i:1bar  bVI:1bar  bIII:1bar  bVII:1bar]
riff = [C3 _ Eb3 G3]
bass = Saw(cutoff: 320hz)
kick.duck(bass, amount: 0.8)
mix {
    bass -4db
}
#intro 4bars {
    bass [C2 _ Eb2 G2]
}
song {
    #intro
}
live {
    #intro then stop
}
";
    let formatted = tona_fmt(unspaced_canonical);
    let expected = "\
// Song Header

use \"tracks/kick.tona\"

bpm: 124
root: F3
scale: #minor
harmony [i:1bar  bVI:1bar  bIII:1bar  bVII:1bar]

riff = [C3 _ Eb3 G3]

bass = Saw(cutoff: 320hz)

kick.duck(bass, amount: 0.8)

mix {
    bass    -4db
}

#intro 4bars {
    bass [C2 _ Eb2 G2]
}

song {
    #intro
}

live {
    #intro   then stop
}
";
    assert_eq!(formatted, expected);
    assert_eq!(
        tona_fmt(&formatted),
        formatted,
        "tona_fmt must be idempotent"
    );

    // Out-of-order input: Settings before Use must reorder Use (Order 2) before Settings (Order 3)
    let out_of_order = "\
// Header
bpm: 128
harmony [Cm:2bars  Ab:2bars]
use \"tracks/bass.tona\"
bass = Saw()
";
    let reordered = tona_fmt(out_of_order);
    let use_pos = reordered
        .find("use \"tracks/bass.tona\"")
        .expect("use line");
    let bpm_pos = reordered.find("bpm: 128").expect("bpm line");
    let harm_pos = reordered
        .find("harmony [Cm:2bars  Ab:2bars]")
        .expect("harmony line");
    let bass_pos = reordered.find("bass = Saw()").expect("bass line");
    assert!(
        use_pos < bpm_pos && bpm_pos < harm_pos && harm_pos < bass_pos,
        "Expected Header -> Use -> Settings (bpm, harmony) -> Tracks:\n{reordered}"
    );
    assert_eq!(tona_fmt(&reordered), reordered);
}

#[test]
fn test_ml57_lanes_explode_and_add_lane_place_use_before_settings() {
    let single = "\
// Lane Order Test
bpm: 120
root: C3
scale: #minor

kick = Drum(#kick)

#intro 4bars {
    kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
}
";
    let ws = explode_into_lane_files(single).expect("explode_into_lane_files");
    let use_pos = ws
        .main_source
        .find("use \"tracks/kick.tona\"")
        .expect("use kick");
    let bpm_pos = ws.main_source.find("bpm: 120").expect("bpm");
    assert!(
        use_pos < bpm_pos,
        "explode_into_lane_files must place `use` before song settings in main.tona:\n{}",
        ws.main_source
    );

    let ws2 = add_lane(&ws, "bass", "Saw(cutoff: 320hz)").expect("add_lane bass");
    let bass_use_pos = ws2
        .main_source
        .find("use \"tracks/bass.tona\"")
        .expect("use bass");
    let bpm_pos2 = ws2.main_source.find("bpm: 120").expect("bpm");
    assert!(
        bass_use_pos < bpm_pos2,
        "add_lane must place `use` before song settings in main.tona:\n{}",
        ws2.main_source
    );
    assert_eq!(format_script(&ws2.main_source), ws2.main_source);
}

#[test]
fn test_ml57_numbers_and_units_normalization_in_tona_fmt() {
    let src = "\
bpm: 120.0
swing: .5
lead = Saw(cutoff: 1250.hz, decay: 1500.ms, detune: 1cents, voices: 2.0).lpf(9000hz, res: .25)
#intro 4.bars {
    lead [C3:1.bars  Eb3@0.80:2.beats  G3(cutoff: 120.hz)]
}
mix {
    lead -3.0.db
}
";
    let formatted = tona_fmt(src);
    assert!(formatted.contains("bpm: 120\n"), "2.0 -> 2:\n{formatted}");
    assert!(
        formatted.contains("swing: 0.5\n"),
        ".5 -> 0.5:\n{formatted}"
    );
    assert!(
        formatted.contains(
            r#"lead = Saw(
    cutoff: 1.25khz,
    decay: 1.5s,
    detune: 1cent,
    voices: 2,
)
    .lpf(9khz, res: 0.25)"#
        ),
        "1250.hz -> 1.25khz, 1500.ms -> 1.5s, 1cents -> 1cent, 2.0 -> 2 (>3 args struct-style):\n{formatted}"
    );
    assert!(
        formatted.contains(".lpf(9khz, res: 0.25)"),
        "9000hz -> 9khz, .25 -> 0.25:\n{formatted}"
    );
    assert!(
        formatted.contains("#intro 4bars {"),
        "4.bars -> 4bars:\n{formatted}"
    );
    assert!(
        formatted.contains("lead [C3:1bar  Eb3@0.8:2beats  G3(cutoff: 120hz)]"),
        "Pattern step units and decimals normalized:\n{formatted}"
    );
    assert!(formatted.contains("-3db"), "-3.0.db -> -3db:\n{formatted}");
    assert_eq!(tona_fmt(&formatted), formatted);
}

#[test]
fn test_ml57_multiline_device_chains_and_continuation_attachment() {
    let src = "\
bpm: 120
lead = Saw(cutoff: 2khz).lpf(1.2khz, res: 0.4).chorus(mix: 0.3).delay(time: 3/16, feedback: 0.35, mix: 0.25).reverb(mix: 0.2)
bass = Saw(cutoff: 300hz)
";
    let formatted = tona_fmt(src);
    let expected_chain = "\
lead = Saw(cutoff: 2khz)
    .lpf(1.2khz, res: 0.4)
    .chorus(mix: 0.3)
    .delay(time: 3/16, feedback: 0.35, mix: 0.25)
    .reverb(mix: 0.2)
bass = Saw(cutoff: 300hz)";
    assert!(
        formatted.contains(expected_chain),
        "Expected multiline device chain with 4-space indent:\n{formatted}"
    );
    assert_eq!(tona_fmt(&formatted), formatted);
}

#[test]
fn test_ml57_song_block_4_group_ordering_alignment_and_voice_lyric_indentation() {
    let src = "\
bpm: 124
vox = Voice(voice: #nova)
bass = Saw()
lead = Saw()

#verse 2bars {
    vox [C4 D4 E4 F4]
    \"hel-lo world now\"
}

song {
    lead.cutoff 49: 400hz 57: 4khz #step
    bass 25 #verse dur: 8bars
    bpm 65: 132 #step
    marker 33 \"Vocals in\"
    bass 17 #verse from: 2beats
    #intro
    loop 49..57
    lead 49 _
    marker 9 \"Start\"
    #verse x2 morph: 2bars
}
";
    let formatted = tona_fmt(src);
    assert!(
        formatted.contains("    vox [C4 D4 E4 F4]\n        \"hel-lo world now\""),
        "Lyric line must be indented one level deeper under Voice pattern:\n{formatted}"
    );

    let expected_song = "\
song {
    #intro
    #verse x2  morph: 2bars
    marker 9  \"Start\"
    marker 33 \"Vocals in\"
    loop 49..57
    bass  17  #verse  from: 2beats
    bass  25  #verse  dur: 8bars
    lead  49  _
    bpm          65: 132 #step
    lead.cutoff  49: 400hz  57: 4khz #step
}";
    assert!(
        formatted.contains(expected_song),
        "song block must sort into 4 groups (sections, markers+loop, tracks by track+pos, lanes with bpm first) and align columns:\n{formatted}"
    );
    assert_eq!(tona_fmt(&formatted), formatted);
}

#[test]
fn test_ml57_tona_fmt_fix_chords_voice_lyrics_and_aliases() {
    let legacy = "\
bpm: 120
vox = Voice(\"hello world\", voice: #nova)
keys = Saw().eq(low_gain: -2.db, mid_gain: 1.db, high_gain: 2.db).ladder(1.4.khz, resonance: 0.25).ping_pong_delay(time: 3/16).reverb(room_size: 0.8, damping: 0.3).compress(threshold: -14.db)
pad = Saw()

#verse 2.bars {
    vox [C4 D4]
    keys.chords([Fm, Db], step: 1.bar)
    pad.chords([Fm, Db], step: 1.bar, vels: [0.8, 0.6])
    snare.roll(16, duration: 2.bars)
}
";
    let fixed = tona_fmt_fix(legacy);
    assert!(
        fixed.contains("vox = Voice(voice: #nova)"),
        "Inline words removed from Voice constructor:\n{fixed}"
    );
    assert!(
        fixed.contains("    vox  [C4 D4]\n        \"hello world\""),
        "Inline words from Voice(...) moved to indented lyric line under vox [C4 D4]:\n{fixed}"
    );
    assert!(
        fixed.contains(".eq(low: -2db, mid: 1db, high: 2db)"),
        "EQ gain aliases rewritten:\n{fixed}"
    );
    assert!(
        fixed.contains(".lpf(1.4khz, res: 0.25, type: #ladder)"),
        ".ladder and resonance: rewritten:\n{fixed}"
    );
    assert!(
        fixed.contains(".ping_pong(time: 3/16)"),
        ".ping_pong_delay rewritten:\n{fixed}"
    );
    assert!(
        fixed.contains(".reverb(room: 0.8, damp: 0.3)"),
        "room_size: and damping: rewritten:\n{fixed}"
    );
    assert!(
        fixed.contains(".compress(thresh: -14db)"),
        "threshold: rewritten:\n{fixed}"
    );
    assert!(
        fixed.contains("keys [Fm:1bar Db:1bar]"),
        ".chords([Fm, Db], step: 1bar) rewritten:\n{fixed}"
    );
    assert!(
        fixed.contains("pad  [Fm@0.8:1bar Db@0.6:1bar]"),
        ".chords([Fm, Db], step: 1bar, vels: [0.8, 0.6]) rewritten:\n{fixed}"
    );
    assert!(
        fixed.contains("snare.roll(16, dur: 2bars)"),
        "duration: rewritten to dur::\n{fixed}"
    );
    assert_eq!(tona_fmt(&fixed), fixed);
}

#[test]
fn test_ml57_zero_legacy_lens_codegen() {
    // 1. device_args
    assert_eq!(
        format_arg_value(&ArgValue::Number {
            value: 1250.0,
            unit: ParamValueUnit::Hertz
        })
        .expect("hz"),
        "1.25khz"
    );
    assert_eq!(
        format_arg_value(&ArgValue::Number {
            value: 1500.0,
            unit: ParamValueUnit::Milliseconds
        })
        .expect("ms"),
        "1.5s"
    );
    let src = r#"bpm: 120

kick = Drum(#kick, punch: 0.85)
"#;
    let edit = set_device_arg(
        src,
        "kick",
        0,
        "decay",
        &ArgValue::Number {
            value: 220.0,
            unit: ParamValueUnit::Milliseconds,
        },
    )
    .expect("set decay");
    assert_eq!(
        edit.new_source,
        r#"bpm: 120

kick = Drum(#kick, punch: 0.85, decay: 220ms)
"#
    );

    // 2. curves
    assert_eq!(format_frequency_hz(1250.0), "1.25khz");
    assert_eq!(format_frequency_hz(440.0), "440hz");
    assert_eq!(format_gain_db_value(-3.0), "-3db");
    assert_eq!(format_time_ms(1500.0), "1.5s");
    let flt = update_track_filter(
        r#"bpm: 120
lead = Saw()
"#,
        "lead",
        Some(1200.0),
        Some(0.5),
    )
    .expect("update_track_filter");
    assert!(
        flt.new_source.contains(".lpf(cutoff: 1.2khz, res: 0.5)"),
        "got: {}",
        flt.new_source
    );

    // 3. mix
    assert_eq!(format_gain_db(-3.0), "-3db");
    assert_eq!(format_gain_db(-4.5), "-4.5db");
    let mix_updated = update_mix_row(
        r#"bpm: 120
kick = Drum(#kick)
mix {
    kick -2db
}
"#,
        "kick",
        &TrackMixMutation::volume(-6.0),
    )
    .expect("update_mix_row");
    assert!(
        mix_updated.contains("kick    -6db") || mix_updated.contains("kick      -6db"),
        "got:\n{mix_updated}"
    );

    // 4. arrangement_and_fx
    let sec_src = r#"bpm: 120
kick = Drum(#kick)
#intro 4bars {
    kick [X _ _ _]
}
"#;
    let resized = resize_section_beats(sec_src, 0, 32.0).expect("resize");
    assert!(resized.new_source.contains("#intro 8bars {"));
    let dup = duplicate_section(sec_src, 0, "verse").expect("dup");
    assert!(dup.new_source.contains("#verse 4bars {"));
    let fx_added = insert_effect_into_chain(sec_src, "kick", "Reverb").expect("insert fx");
    assert!(fx_added.new_source.contains("kick = Drum(#kick).reverb()"));
    let spawned = spawn_instrument_in_script(sec_src, "snare", "Drum").expect("spawn drum");
    assert!(
        spawned.new_source.contains("snare = Drum(#snare"),
        "Expected snare = Drum(#snare...), got:\n{}",
        spawned.new_source
    );

    // 5. drums
    let legacy_drum = r#"bpm: 120
kick = Drum(#kick)
#intro 4bars {
    kick.step([x _ _ _])
}
"#;
    let cell_edited =
        set_drum_step_cell(legacy_drum, 0, 0, DrumStepState::Accent, 1.0).expect("drum cell");
    assert!(
        cell_edited.new_source.contains("kick [X _ _ _]"),
        "Expected bare pattern without .step: {}",
        cell_edited.new_source
    );
    let euclid_edited =
        set_drum_euclidean_with_rotation(legacy_drum, 0, 3, 8, 1).expect("drum euclid");
    assert!(
        euclid_edited.new_source.contains("kick [x(3, 8, 1)]"),
        "Expected bare [x(3, 8, 1)] without .euclid: {}",
        euclid_edited.new_source
    );

    // 6. modulators, presets, values, workspace
    let mod_added = add_modulator_declaration(
        r#"bpm: 120
bass = Saw()
"#,
        "env1",
        "EnvFollow",
        "",
    )
    .expect("env");
    assert!(
        mod_added
            .new_source
            .contains("env1 = EnvFollow(attack: 10ms, release: 100ms)")
    );
    for cat in ["tine_piano", "lpf", "delay", "saw", "chorus"] {
        for p in get_factory_device_presets(cat) {
            assert!(
                !p.args.contains(".hz")
                    && !p.args.contains(".khz")
                    && !p.args.contains(".ms")
                    && !p.args.contains(".cents")
                    && !p.args.contains("resonance:"),
                "Factory preset '{}' has legacy args: {}",
                p.name,
                p.args
            );
        }
    }
    let scrubbed = apply_value_scrub("cutoff: 400.hz", 8, 14, 800.0, Some("hz")).expect("scrub");
    assert_eq!(scrubbed.new_source, "cutoff: 800hz");

    let slipped = slip_audio_clip_offset(
        "vox.clip(at: 0beats, dur: 4beats, offset: 0beats)",
        "vox",
        2.0,
    )
    .expect("slip");
    assert!(slipped.contains("offset: 2beats"));

    let with_marker = upsert_marker_in_source(sec_src, 16.0, "Drop");
    assert!(
        with_marker.contains("marker 5 \"Drop\"") && !with_marker.contains("// marker"),
        "Expected marker row in song block, got:\n{with_marker}"
    );
    let with_swing = set_project_swing_in_source("bpm: 120\n", 22.0);
    assert!(with_swing.contains("swing: 0.22"));
    let with_lim = set_master_limiter_in_source("bpm: 120\n", -1.5);
    assert!(with_lim.contains("limiter_ceiling: -1.5db"));
}

#[test]
fn test_ml57_ownership_section_row_offset_and_duplicate_section_length() {
    let pos = SongTimePos::bar(17).with_offset(SongTimeOffset::new(2.0, String::from("beats")));
    let sp = SongPosition::from_time_pos(&pos);
    assert_eq!(sp.bar, 17);
    assert_eq!(sp.offset.as_deref(), Some("2beats"));

    let main_vs = "\
use \"tracks/kick.tona\"

bpm: 128

#intro 4bars { }

#drop 8bars { }

song {
    #intro
    17 #drop
}
";
    let kick_vs = "\
kick = Drum(#kick)

#intro {
    kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
}
";
    let map = build_ownership_map(&[("main.tona", main_vs), ("tracks/kick.tona", kick_vs)])
        .expect("build_ownership_map");
    assert!(
        map.span_of(&OwnedElement::SectionRow {
            section: String::from("intro"),
            pos: SongPosition::at_bar(1),
        })
        .is_some(),
        "Expected SectionRow for #intro at bar 1 in OwnershipMap"
    );
    assert!(
        map.span_of(&OwnedElement::SectionRow {
            section: String::from("drop"),
            pos: SongPosition::at_bar(17),
        })
        .is_some(),
        "Expected SectionRow for #drop at bar 17 in OwnershipMap"
    );

    // Two files specifying the SAME explicit length on `#intro` must still emit DuplicateSectionLength!
    let kick_dup_len = "\
kick = Drum(#kick)

#intro 4bars {
    kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
}
";
    let ws =
        TonaWorkspace::from_directory_sources(main_vs, &[("tracks/kick.tona", kick_dup_len)], None)
            .expect("load workspace");
    let compiled = ws.compile_full_workspace();
    assert!(
        compiled
            .diagnostics
            .iter()
            .any(|d| d.code == Some(DiagnosticCode::DuplicateSectionLength)),
        "Expected DuplicateSectionLength when two files specify explicit length 4bars on #intro, got: {:?}",
        compiled.diagnostics
    );

    let valid_ws =
        TonaWorkspace::from_directory_sources(main_vs, &[("tracks/kick.tona", kick_vs)], None)
            .expect("load valid workspace");
    let errors: Vec<_> = valid_ws
        .compile_full_workspace()
        .diagnostics
        .into_iter()
        .filter(|d| d.severity == SEVERITY_ERROR)
        .collect();
    assert!(
        errors.is_empty(),
        "valid_ws should compile cleanly: {errors:?}"
    );
    assert!(compile("bpm: 120\n").graph.is_some());

    for (src, expected) in [
        ("lead [[F4, 0.84] [Ab4, 0.68]]", "lead [F4@0.84 Ab4@0.68]"),
        ("chop [[0, 0.9] [3, 0.5]]", "chop [0@0.9 3@0.5]"),
        ("bass.play([C2 _ G2 _])", "bass [C2 _ G2 _]"),
        ("mastering: deep_house", "mastering: #deep_house"),
        ("pad [pat, hold: 4.bars]", "pad pat * 4"),
        ("lead [[C4, hold: 4] [E4, hold: 8]]", "lead [C4:4 E4:8]"),
    ] {
        assert_eq!(
            tonalang::formatter::fix::fix_deprecated_syntax(src),
            expected
        );
    }
}
