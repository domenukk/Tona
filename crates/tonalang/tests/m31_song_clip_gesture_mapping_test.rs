//! Timeline clip gestures (move / move-to-track / trim edges) must map 1:1 onto the `song { }`
//! block, the derived timeline clips, and what the compiled song actually plays (SPEC §13.2).

use tonalang::{
    compile,
    ffi_clip_derivation::extract_clips_from_source_for_track,
    lens::{
        extract_document_lens,
        workspace::{SongClipMutation, apply_song_clip_mutation_to_source},
    },
    studio_preferences::StudioArrangementClipState,
};

/// Wire contract of `StudioArrangementClipState::start_bar` / `length_bars`: quarter-note bars.
const METADATA_BEATS_PER_BAR: f64 = 4.0;
const BEAT_TOLERANCE: f64 = 1e-6;
const NOTE_ON: &str = "note_on";
const PARAM_NOTE: &str = "note";

/// The Tona default starter script (`tona/lib/src/core/constants/app_constants.dart`).
const STARTER: &str = r"bpm: 128
root: C3
scale: #minor

sub = PolySynth(waveform: #sine, cutoff: 140hz, res: 0.15)
lead = PolySynth(waveform: #saw, cutoff: 1.45khz, res: 0.45, detune: 0.18, drive: 0.35, sustain: 0.88, gain: 1.25)
    .chorus(rate: 0.8hz, depth: 0.82, mix: 0.72)
kick  = Drum(#kick, punch: 0.85)
snare = Drum(#snare, snap: 0.4)
hat   = Drum(#hat_closed)
clap  = Drum(#clap)

mix {
    sub     0db
    lead    0db
    kick    0db
    snare   0db
    hat     0db
    clap    0db
    master  0db
}

#intro 4bars {
    kick [x _ _ _  x _ _ _  x _ _ _  x _ _ _]
    hat  [_ _ x _  _ _ x _  _ _ x _  _ _ x*2 _]
    clap [x(3, 8)]
    sub  [C2 _ C2 _  Eb2 _ G2 _]@0.9
    lead [C4 Eb4 G4 Bb4  G4 Eb4 C4 G3]@0.82
}

#drop 4bars {
    kick  [X _ _ _  X _ _ _  X _ _ _  X _ x _]
    snare [_ _ _ _  X _ _ _  _ _ _ _  X _ x*2 x*4]
    hat   [x o x o  x o x*2 _  x o x o  x o x*2 _]
    sub   [C2 C2 Eb2 C2  F2 F2 G2 Bb1]@0.95
    lead  [C5 Bb4 G4 Eb4  F4 G4 Eb4 C4]@0.92
}

song {
    #intro
    #drop
}
";

/// MIDI notes of the `#intro` lead pattern (`C4 Eb4 G4 Bb4 G4 Eb4 C4 G3`).
const INTRO_LEAD_NOTES: [f64; 5] = [60.0, 63.0, 67.0, 70.0, 55.0];
/// MIDI notes that only the `#drop` lead pattern plays (`C5`, `F4`).
const DROP_ONLY_LEAD_NOTES: [f64; 2] = [72.0, 65.0];

fn with_song(song: &str) -> String {
    let head = STARTER
        .split("song {")
        .next()
        .expect("starter has a song block");
    format!("{head}{song}\n")
}

fn mutate(source: &str, track: &str, clip: &str, mutation: &SongClipMutation) -> String {
    let lens = extract_document_lens(source);
    match apply_song_clip_mutation_to_source(source, track, clip, mutation, &lens) {
        Ok((updated, _)) => updated,
        Err(err) => panic!("mutation {mutation:?} on {track}/{clip} failed: {err}\n{source}"),
    }
}

fn move_to(bar: f64, target_track: Option<&str>) -> SongClipMutation {
    SongClipMutation::Move {
        new_start_bar: bar,
        target_track_id: target_track.map(String::from),
    }
}

/// The `song { ... }` block with every line trimmed, for exact comparisons.
fn song_block(source: &str) -> String {
    let start = source.find("song {").expect("song block present");
    let end = start + source[start..].find("\n}").expect("song block closed") + 2;
    source[start..end]
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

fn assert_compiles_cleanly(source: &str) -> tonalang::types::CompiledGraph {
    assert_eq!(
        tonalang::formatter::format_script(source),
        source,
        "edited song must be tona_fmt-canonical:\n{source}"
    );
    let res = compile(source);
    assert!(
        res.diagnostics.is_empty(),
        "edited song must compile cleanly:\n{source}\n{:?}",
        res.diagnostics
    );
    res.graph.expect("compiled graph")
}

fn clips(source: &str, track: &str) -> Vec<StudioArrangementClipState> {
    let res = compile(source);
    let lens = tonalang::lens::extract_document_lens_with_compile_result(source, &res);
    extract_clips_from_source_for_track(track, source, &lens, res.graph.as_ref())
}

/// `(clip_id, start_beat, length_beats, slip_beats)` of each derived clip, ordered by start.
fn clip_spans(source: &str, track: &str) -> Vec<(String, f64, f64, f64)> {
    let mut spans: Vec<_> = clips(source, track)
        .into_iter()
        .map(|c| {
            (
                c.clip_id,
                (c.start_bar - 1.0) * METADATA_BEATS_PER_BAR,
                c.length_bars * METADATA_BEATS_PER_BAR,
                c.slip_offset_beats,
            )
        })
        .collect();
    spans.sort_by(|a, b| a.1.total_cmp(&b.1));
    spans
}

fn span(id: &str, start: f64, len: f64, slip: f64) -> (String, f64, f64, f64) {
    (String::from(id), start, len, slip)
}

fn assert_spans(actual: &[(String, f64, f64, f64)], expected: &[(String, f64, f64, f64)]) {
    let close = |a: f64, b: f64| (a - b).abs() < BEAT_TOLERANCE;
    let equal = actual.len() == expected.len()
        && actual
            .iter()
            .zip(expected)
            .all(|(a, e)| a.0 == e.0 && close(a.1, e.1) && close(a.2, e.2) && close(a.3, e.3));
    assert!(equal, "derived clips {actual:?} != expected {expected:?}");
}

/// Beats of every `note_on` that `track` plays inside `[from, to)`.
fn onsets(graph: &tonalang::types::CompiledGraph, track: &str, from: f64, to: f64) -> Vec<f64> {
    graph
        .events
        .iter()
        .filter(|e| e.target_id == track && e.event_type == NOTE_ON)
        .map(|e| e.time_in_beats)
        .filter(|&t| t >= from - BEAT_TOLERANCE && t < to - BEAT_TOLERANCE)
        .collect()
}

fn notes(graph: &tonalang::types::CompiledGraph, track: &str, from: f64, to: f64) -> Vec<f64> {
    graph
        .events
        .iter()
        .filter(|e| e.target_id == track && e.event_type == NOTE_ON)
        .filter(|e| e.time_in_beats >= from - BEAT_TOLERANCE && e.time_in_beats < to)
        .filter_map(|e| e.params.get(PARAM_NOTE).and_then(serde_json::Value::as_f64))
        .collect()
}

fn is_one_of(note: f64, candidates: &[f64]) -> bool {
    candidates.iter().any(|c| (c - note).abs() < BEAT_TOLERANCE)
}

#[test]
fn moving_a_section_clip_in_the_starter_song_writes_exact_rows_and_keeps_other_tracks() {
    let moved = mutate(STARTER, "lead", "lead_intro", &move_to(2.0, None));
    assert_eq!(
        song_block(&moved),
        r#"song {
#intro
#drop
lead  1  _       dur: 8bars
lead  2  #intro  dur: 4bars  name: "lead_intro"
lead  6  #drop   from: 4beats  dur: 12beats  name: "lead_drop"
}"#
    );
    let graph = assert_compiles_cleanly(&moved);
    assert_spans(
        &clip_spans(&moved, "lead"),
        &[
            span("lead_intro", 4.0, 16.0, 0.0),
            span("lead_drop", 20.0, 12.0, 4.0),
        ],
    );
    for track in ["kick", "hat", "sub"] {
        assert_spans(
            &clip_spans(&moved, track),
            &[
                span(&format!("{track}_intro"), 0.0, 16.0, 0.0),
                span(&format!("{track}_drop"), 16.0, 16.0, 0.0),
            ],
        );
        assert!(
            !onsets(&graph, track, 0.0, 16.0).is_empty(),
            "{track} intro"
        );
    }
    assert!(onsets(&graph, "lead", 0.0, 4.0).is_empty(), "vacated bar 1");
    assert!(!onsets(&graph, "lead", 4.0, 20.0).is_empty(), "moved clip");

    let moved_again = mutate(&moved, "lead", "lead_intro", &move_to(3.0, None));
    assert_eq!(moved_again.matches("name: \"lead_intro\"").count(), 1);
    assert!(song_block(&moved_again).contains("lead  3  #intro  dur: 4bars  name: \"lead_intro\""));
}

#[test]
fn moving_a_clip_to_another_track_plays_it_there_and_vacates_the_source() {
    let moved = mutate(STARTER, "hat", "hat_intro", &move_to(1.0, Some("snare")));
    assert_eq!(
        song_block(&moved),
        r#"song {
#intro
#drop
snare  1  _                  dur: 8bars
snare  1  #snare_intro_clip  dur: 4bars  name: "hat_intro"
snare  5  #drop              dur: 4bars  name: "snare_drop"
hat    1  _                  dur: 8bars
hat    5  #drop              dur: 4bars  name: "hat_drop"
}"#
    );
    let graph = assert_compiles_cleanly(&moved);
    assert_spans(
        &clip_spans(&moved, "snare"),
        &[
            span("hat_intro", 0.0, 16.0, 0.0),
            span("snare_drop", 16.0, 16.0, 0.0),
        ],
    );
    assert_spans(
        &clip_spans(&moved, "hat"),
        &[span("hat_drop", 16.0, 16.0, 0.0)],
    );
    assert_eq!(onsets(&graph, "hat", 0.0, 16.0), Vec::<f64>::new());
    assert_ne!(onsets(&graph, "snare", 0.0, 16.0), Vec::<f64>::new());
}

#[test]
fn right_edge_trim_shortens_dur_and_silences_the_cut_tail() {
    let trim = SongClipMutation::Trim {
        new_start_bar: 1.0,
        new_length_bars: 2.0,
    };
    let trimmed = mutate(STARTER, "lead", "lead_intro", &trim);
    assert_eq!(
        song_block(&trimmed),
        r#"song {
#intro
#drop
lead  1  _       dur: 8bars
lead  1  #intro  dur: 2bars  name: "lead_intro"
lead  5  #drop   dur: 4bars  name: "lead_drop"
}"#
    );
    let graph = assert_compiles_cleanly(&trimmed);
    assert_spans(
        &clip_spans(&trimmed, "lead"),
        &[
            span("lead_intro", 0.0, 8.0, 0.0),
            span("lead_drop", 16.0, 16.0, 0.0),
        ],
    );
    assert_ne!(onsets(&graph, "lead", 0.0, 8.0), Vec::<f64>::new());
    assert_eq!(onsets(&graph, "lead", 8.0, 16.0), Vec::<f64>::new());
}

#[test]
fn left_edge_trim_advances_from_and_start() {
    let trim = SongClipMutation::Trim {
        new_start_bar: 2.0,
        new_length_bars: 3.0,
    };
    let trimmed = mutate(STARTER, "lead", "lead_intro", &trim);
    assert_eq!(
        song_block(&trimmed),
        r#"song {
#intro
#drop
lead  1  _       dur: 8bars
lead  2  #intro  from: 4beats  dur: 3bars  name: "lead_intro"
lead  5  #drop   dur: 4bars  name: "lead_drop"
}"#
    );
    let graph = assert_compiles_cleanly(&trimmed);
    assert_spans(
        &clip_spans(&trimmed, "lead"),
        &[
            span("lead_intro", 4.0, 12.0, 4.0),
            span("lead_drop", 16.0, 16.0, 0.0),
        ],
    );
    assert_eq!(onsets(&graph, "lead", 0.0, 4.0), Vec::<f64>::new());
    assert_ne!(onsets(&graph, "lead", 4.0, 16.0), Vec::<f64>::new());
}

#[test]
fn moving_the_second_repeat_of_a_section_leaves_the_first_repeat_in_place() {
    let source = with_song(
        r#"song {
    #intro x2
    #drop
}"#,
    );
    assert_spans(
        &clip_spans(&source, "lead"),
        &[
            span("lead_intro", 0.0, 16.0, 0.0),
            span("lead_intro_1", 16.0, 16.0, 0.0),
            span("lead_drop", 32.0, 16.0, 0.0),
        ],
    );
    let moved = mutate(&source, "lead", "lead_intro_1", &move_to(13.0, None));
    assert_eq!(
        song_block(&moved),
        r#"song {
#intro x2
#drop
lead  1   _       dur: 12bars
lead  1   #intro  dur: 4bars  name: "lead_intro"
lead  9   #drop   dur: 4bars  name: "lead_drop"
lead  13  #intro  dur: 4bars  name: "lead_intro_1"
}"#
    );
    assert_compiles_cleanly(&moved);
    assert_spans(
        &clip_spans(&moved, "lead"),
        &[
            span("lead_intro", 0.0, 16.0, 0.0),
            span("lead_drop", 32.0, 16.0, 0.0),
            span("lead_intro_1", 48.0, 16.0, 0.0),
        ],
    );
}

#[test]
fn a_second_section_row_gets_its_own_clip_identity() {
    let source = with_song(
        r#"song {
    #intro
    #drop
    #intro
}"#,
    );
    let moved = mutate(&source, "lead", "lead_intro_1", &move_to(13.0, None));
    assert_eq!(
        song_block(&moved),
        r#"song {
#intro
#drop
#intro
lead  1   _       dur: 12bars
lead  1   #intro  dur: 4bars  name: "lead_intro"
lead  5   #drop   dur: 4bars  name: "lead_drop"
lead  13  #intro  dur: 4bars  name: "lead_intro_1"
}"#
    );
    assert_compiles_cleanly(&moved);
}

#[test]
fn clip_bars_follow_the_song_meter() {
    let source = with_song(
        r#"song {
    #intro
    #drop
}"#,
    )
    .replace(
        "bpm: 128",
        r#"bpm: 128
meter: 3/4"#,
    );
    let lens = extract_document_lens(&source);
    let intro_beats = lens
        .sections
        .iter()
        .find(|s| s.name == "intro")
        .map(|s| s.duration_beats)
        .expect("intro section");
    let moved = mutate(&source, "lead", "lead_intro", &move_to(2.0, None));
    assert!(
        song_block(&moved).contains("lead  2  #intro"),
        "{}",
        song_block(&moved)
    );
    let graph = assert_compiles_cleanly(&moved);
    let beats_per_bar = 3.0;
    let lead = clip_spans(&moved, "lead");
    let intro = lead
        .iter()
        .find(|c| c.0 == "lead_intro")
        .expect("lead_intro derived");
    assert!((intro.1 - beats_per_bar).abs() < BEAT_TOLERANCE, "{lead:?}");
    assert!((intro.2 - intro_beats).abs() < BEAT_TOLERANCE, "{lead:?}");
    assert_eq!(
        onsets(&graph, "lead", 0.0, beats_per_bar),
        Vec::<f64>::new()
    );
    assert_ne!(
        onsets(&graph, "lead", beats_per_bar, beats_per_bar + intro_beats),
        Vec::<f64>::new()
    );
}

#[test]
fn overlapping_clips_on_different_tracks_blend_and_the_same_track_is_last_wins() {
    let moved = mutate(STARTER, "lead", "lead_intro", &move_to(5.0, None));
    assert_eq!(
        song_block(&moved),
        r#"song {
#intro
#drop
lead  1  _       dur: 8bars
lead  5  #intro  dur: 4bars  name: "lead_intro"
}"#
    );
    let graph = assert_compiles_cleanly(&moved);
    assert!(!onsets(&graph, "kick", 16.0, 32.0).is_empty(), "kick drop");
    assert!(
        !onsets(&graph, "lead", 16.0, 32.0).is_empty(),
        "lead intro over the drop"
    );
    let lead_notes = notes(&graph, "lead", 16.0, 32.0);
    assert!(
        lead_notes.iter().all(|&n| is_one_of(n, &INTRO_LEAD_NOTES))
            && !lead_notes
                .iter()
                .any(|&n| is_one_of(n, &DROP_ONLY_LEAD_NOTES)),
        "same-track overlap must be last-wins (only the moved intro plays): {lead_notes:?}"
    );
    assert_spans(
        &clip_spans(&moved, "lead"),
        &[span("lead_intro", 16.0, 16.0, 0.0)],
    );
}

#[test]
fn unknown_clip_ids_are_rejected_instead_of_appending_rows() {
    let lens = extract_document_lens(STARTER);
    let res =
        apply_song_clip_mutation_to_source(STARTER, "lead", "clip_101", &move_to(3.0, None), &lens);
    assert!(
        res.is_err(),
        "unknown clip id must not invent a song row: {res:?}"
    );
}
