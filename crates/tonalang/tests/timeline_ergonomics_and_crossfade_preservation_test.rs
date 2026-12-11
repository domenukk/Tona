//! Gate R regression tests for arrangement clip crossfade preservation, clean fade rounding,
//! independent empty-lane clip creation, undefined section clip filtering, and section deletion.

use tonalang::{
    DEFAULT_INITIAL_SCRIPT, compile,
    ffi_clip_derivation::extract_clips_from_source_for_track_with_song_block,
    formatter::format_script,
    lens::{
        delete_section_in_script, extract_document_lens,
        modulators::{AdjacentClipCrossfadeSpec, set_adjacent_clip_crossfade_ast},
        workspace::{
            SongClipMutation, apply_song_clip_mutation_to_source, create_empty_lane_clip_in_source,
        },
    },
    types::{Statement, constants::SEVERITY_ERROR},
};

fn assert_no_compile_errors(source: &str, label: &str) {
    let compiled = compile(source);
    let errors: Vec<String> = compiled
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR)
        .map(|d| format!("{}:{}: {}", d.line, d.column, d.message))
        .collect();
    assert!(
        errors.is_empty(),
        "{label}: expected zero compile errors, got {errors:?}\nsource:\n{source}"
    );
}

const TWO_SECTION_CROSSFADE_FIXTURE: &str = "\
bpm: 124
root: C3
scale: #minor

hat = Drum(#hat_closed)
sub = PolySynth(waveform: #sine, cutoff: 320hz)

#intro 4bars {
    hat [x _ x _  x _ x _  x _ x _  x _ x _]
    sub [C2:4 _ _ _]
}

#drop 4bars {
    hat [x x x x  x x x x  x x x x  x x x x]
    sub [C2:2 G1:2 C2:2 Eb2:2]
}

song {
    #intro
    #drop
}
";

#[test]
fn zero_beat_crossfade_on_unmaterialized_clips_is_noop() {
    let lens = extract_document_lens(TWO_SECTION_CROSSFADE_FIXTURE);
    let spec = AdjacentClipCrossfadeSpec {
        track_id: "hat",
        outgoing_clip_id: "hat_intro",
        outgoing_start_beat: Some(0.0),
        outgoing_fade_in_beats: 0.0,
        incoming_clip_id: "hat_drop",
        incoming_start_beat: Some(16.0),
        incoming_fade_out_beats: 0.0,
        crossfade_beats: 0.0,
        curve_tag: Some("#equal_power"),
    };
    let mutated = set_adjacent_clip_crossfade_ast(TWO_SECTION_CROSSFADE_FIXTURE, &lens, &spec)
        .expect("zero-beat crossfade must succeed");
    assert_eq!(
        mutated, TWO_SECTION_CROSSFADE_FIXTURE,
        "clearing crossfade on unmaterialized clips must not emit detached track rows"
    );
}

#[test]
fn crossfade_quantizes_precision_and_survives_clip_move_and_section_delete() {
    let lens0 = extract_document_lens(TWO_SECTION_CROSSFADE_FIXTURE);
    let spec = AdjacentClipCrossfadeSpec {
        track_id: "hat",
        outgoing_clip_id: "hat_intro",
        outgoing_start_beat: Some(0.0),
        outgoing_fade_in_beats: 0.0,
        incoming_clip_id: "hat_drop",
        incoming_start_beat: Some(16.0),
        incoming_fade_out_beats: 0.0,
        crossfade_beats: 0.057_896_234,
        curve_tag: Some("#equal_power"),
    };
    let with_xfade = format_script(
        &set_adjacent_clip_crossfade_ast(TWO_SECTION_CROSSFADE_FIXTURE, &lens0, &spec)
            .expect("apply crossfade"),
    );
    assert!(
        with_xfade.contains("0.0579beats") && !with_xfade.contains("0.057896"),
        "crossfade beat duration must round cleanly to 4 decimal places:\n{with_xfade}"
    );
    assert!(
        with_xfade.contains("crossfade: #equal_power"),
        "crossfade curve tag must be written:\n{with_xfade}"
    );
    assert_no_compile_errors(&with_xfade, "after crossfade");

    let lens1 = extract_document_lens(&with_xfade);
    let (after_move, _) = apply_song_clip_mutation_to_source(
        &with_xfade,
        "sub",
        "sub_intro",
        &SongClipMutation::Move {
            new_start_bar: 1.5,
            target_track_id: None,
        },
        &lens1,
    )
    .expect("move sibling track clip");
    assert!(
        after_move.contains("crossfade: #equal_power"),
        "moving a sibling clip must preserve crossfade: #equal_power on hat:\n{after_move}"
    );
    assert!(
        after_move.contains("#intro 4bars") && after_move.contains("#drop 4bars"),
        "section definitions must remain intact:\n{after_move}"
    );
    assert_no_compile_errors(&after_move, "after sibling clip move");

    let after_del = delete_section_in_script(&after_move, "intro")
        .expect("delete #intro section")
        .new_source;
    assert!(
        !after_del.contains("#intro"),
        "deleting #intro must remove both definition and song references:\n{after_del}"
    );
    assert!(
        after_del.contains("crossfade: #equal_power"),
        "remaining hat #drop row must retain crossfade: #equal_power:\n{after_del}"
    );
    assert_no_compile_errors(&after_del, "after deleting #intro with crossfade");
}

#[test]
fn custom_warp_markers_property_survives_song_block_reformat() {
    let source = r#"bpm: 120
vox = Audio()
sub = PolySynth(waveform: #sine)

#intro 4bars {
    sub [C2 _ Eb2 _]
}

song {
    #intro
    vox 1 "audio/take.wav" dur: 4bars name: "vox_1" warp_markers: "0->0, 2->2.5, 4->4"
}
"#;
    let lens = extract_document_lens(source);
    let (after_move, _) = apply_song_clip_mutation_to_source(
        source,
        "sub",
        "sub_intro",
        &SongClipMutation::Move {
            new_start_bar: 2.0,
            target_track_id: None,
        },
        &lens,
    )
    .expect("move sub clip");
    assert!(
        after_move.contains("warp_markers: \"0->0, 2->2.5, 4->4\""),
        "custom quoted warp_markers property must survive song block serialization:\n{after_move}"
    );
}

#[test]
fn create_empty_lane_clip_creates_independent_section_instead_of_aliasing_drop() {
    let lens = extract_document_lens(DEFAULT_INITIAL_SCRIPT);
    let (created, clip_name) =
        create_empty_lane_clip_in_source(DEFAULT_INITIAL_SCRIPT, "snare", 8.0, 4.0, &lens)
            .expect("create empty lane clip on snare");
    assert!(
        created.contains("#snare_clip") && created.contains(&clip_name),
        "double-clicking empty snare lane must create dedicated #snare_clip section:\n{created}"
    );
    assert!(
        !created.contains("snare  3  #drop") && !created.contains("snare 3 #drop"),
        "new empty-lane clip must not alias #drop:\n{created}"
    );
    assert_no_compile_errors(&created, "after empty snare clip creation");
}

#[test]
fn undefined_sections_in_song_do_not_fabricate_phantom_track_clips() {
    let broken_source = r#"bpm: 128
kick = Drum(#kick)
snare = Drum(#snare)

song {
    #intro
    #drop
}
"#;
    let lens = extract_document_lens(broken_source);
    let compiled = compile(broken_source);
    let song_block = compiled.ast.as_ref().and_then(|prog| {
        prog.body.iter().find_map(|stmt| match stmt {
            Statement::Song(sb) => Some(sb),
            _ => None,
        })
    });
    let snare_clips = extract_clips_from_source_for_track_with_song_block(
        "snare",
        broken_source,
        &lens,
        compiled.graph.as_ref(),
        song_block,
    );
    assert!(
        snare_clips.is_empty(),
        "undefined #intro/#drop references without global bed must not fabricate phantom clips: {snare_clips:?}"
    );
}

#[test]
fn splitting_crossfaded_clip_prunes_orphaned_crossfade_tag_and_clearing_fades_drops_tag() {
    let lens0 = extract_document_lens(TWO_SECTION_CROSSFADE_FIXTURE);
    let spec = AdjacentClipCrossfadeSpec {
        track_id: "hat",
        outgoing_clip_id: "hat_intro",
        outgoing_start_beat: Some(0.0),
        outgoing_fade_in_beats: 0.0,
        incoming_clip_id: "hat_drop",
        incoming_start_beat: Some(16.0),
        incoming_fade_out_beats: 0.0,
        crossfade_beats: 0.5,
        curve_tag: Some("#equal_power"),
    };
    let with_xfade = format_script(
        &set_adjacent_clip_crossfade_ast(TWO_SECTION_CROSSFADE_FIXTURE, &lens0, &spec)
            .expect("apply crossfade"),
    );
    let lens1 = extract_document_lens(&with_xfade);
    let (after_split, _) = apply_song_clip_mutation_to_source(
        &with_xfade,
        "hat",
        "hat_intro",
        &SongClipMutation::Split { split_bar: 3.0 },
        &lens1,
    )
    .expect("split hat_intro");
    let left_line = after_split
        .lines()
        .find(|line| line.contains("hat_intro_L"))
        .expect("hat_intro_L row");
    let right_line = after_split
        .lines()
        .find(|line| line.contains("hat_intro_R"))
        .expect("hat_intro_R row");
    assert!(
        !left_line.contains("crossfade:"),
        "left half without fades must not retain orphaned crossfade tag: {left_line}"
    );
    assert!(
        right_line.contains("fade_out:") && right_line.contains("crossfade: #equal_power"),
        "right half keeping fade_out must retain crossfade tag: {right_line}"
    );
    assert_no_compile_errors(&after_split, "after splitting crossfaded clip");

    let lens2 = extract_document_lens(&after_split);
    let (after_clear, _) = apply_song_clip_mutation_to_source(
        &after_split,
        "hat",
        "hat_intro_R",
        &SongClipMutation::Fade {
            fade_in_beats: 0.0,
            fade_out_beats: 0.0,
        },
        &lens2,
    )
    .expect("clear fades on hat_intro_R");
    let cleared_line = after_clear
        .lines()
        .find(|line| line.contains("hat_intro_R"))
        .expect("hat_intro_R row after fade clear");
    assert!(
        !cleared_line.contains("crossfade:"),
        "clearing all fades must also prune orphaned crossfade tag: {cleared_line}"
    );
    assert_no_compile_errors(&after_clear, "after clearing crossfade fades");
}

#[test]
fn canonical_custom_clip_properties_preserve_quoting_and_drop_non_spec_keys() {
    let source = r#"bpm: 120
vox = Audio()
sub = PolySynth(waveform: #sine)

#intro 4bars {
    sub [C2 _ Eb2 _]
}

song {
    #intro at: 1 transition: #riser
    vox 1 "audio/take.wav" dur: 4bars name: "vox_1" markers: "0->0, 4->4"
}
"#;
    let lens = extract_document_lens(source);
    let (after_move, _) = apply_song_clip_mutation_to_source(
        source,
        "sub",
        "sub_intro",
        &SongClipMutation::Move {
            new_start_bar: 2.0,
            target_track_id: None,
        },
        &lens,
    )
    .expect("move sub clip");
    assert!(
        after_move.contains("transition: #riser") && after_move.contains("markers: \"0->0, 4->4\""),
        "canonical custom properties must round-trip with proper quoting:\n{after_move}"
    );
    assert!(
        !after_move.contains("at:"),
        "non-SPEC custom properties like at: must not be re-emitted:\n{after_move}"
    );
}
