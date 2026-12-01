//! A section-local `harmony` must stay in force inside `at(...)` and `last(...)` sub-windows of
//! that section and for statements that follow such a block, read at the sub-window's position
//! within the section rather than falling back to the song-wide `harmony`.

use std::collections::BTreeSet;

use tonalang::compile;

const BEATS_PER_BAR: f64 = 4.0;
const SECOND_BAR_BEAT: f64 = BEATS_PER_BAR;
const BEAT_EPSILON: f64 = 1e-6;
const EVENT_PLAY_CHORD: &str = "play_chord";
const PARAM_NOTES: &str = "notes";
const SEMITONES_PER_OCTAVE: u8 = 12;
const PITCH_CLASSES_F_MAJOR: [u8; 3] = [5, 9, 0];
const PITCH_CLASSES_G_MAJOR: [u8; 3] = [7, 11, 2];

const SCRIPT: &str = r"
bpm: 120
root: C3
scale: #major
harmony [C:1bar]

inside_at = Saw(voices: 4)
after_at  = Saw(voices: 4)
in_last   = Saw(voices: 4)

#a 2bars {
    harmony [F:1bar G:1bar]
    at(1bar, dur: 1bar) {
        inside_at harmony
    }
    after_at harmony
    last(1bar) {
        in_last harmony
    }
}
";

fn pitch_classes(notes: &[u8]) -> BTreeSet<u8> {
    notes.iter().map(|n| n % SEMITONES_PER_OCTAVE).collect()
}

fn chords_of(graph: &tonalang::types::CompiledGraph, track: &str) -> Vec<(f64, BTreeSet<u8>)> {
    let mut chords: Vec<(f64, BTreeSet<u8>)> = graph
        .events
        .iter()
        .filter(|e| e.target_id == track && e.event_type == EVENT_PLAY_CHORD)
        .map(|e| {
            let notes: Vec<u8> = e.params[PARAM_NOTES]
                .as_array()
                .expect("play_chord carries a notes array")
                .iter()
                .filter_map(|v| v.as_f64().map(|n| n.round() as u8))
                .collect();
            (e.time_in_beats, pitch_classes(&notes))
        })
        .collect();
    chords.sort_by(|a, b| a.0.total_cmp(&b.0));
    chords
}

fn chord_at(chords: &[(f64, BTreeSet<u8>)], beat: f64) -> &BTreeSet<u8> {
    chords
        .iter()
        .find(|(t, _)| (t - beat).abs() <= BEAT_EPSILON)
        .map_or_else(
            || panic!("no chord at beat {beat}, got {chords:?}"),
            |(_, pcs)| pcs,
        )
}

#[test]
fn section_harmony_is_read_at_the_sub_window_position_and_survives_the_block() {
    let res = compile(SCRIPT);
    assert!(
        res.diagnostics.is_empty(),
        "expected 0 diagnostics, got: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("compiled graph");
    let f_major = pitch_classes(&PITCH_CLASSES_F_MAJOR);
    let g_major = pitch_classes(&PITCH_CLASSES_G_MAJOR);

    let inside_at = chords_of(&graph, "inside_at");
    assert_eq!(
        chord_at(&inside_at, SECOND_BAR_BEAT),
        &g_major,
        "`at(1bar)` must hear the section's second-bar chord"
    );

    let after_at = chords_of(&graph, "after_at");
    assert_eq!(
        chord_at(&after_at, 0.0),
        &f_major,
        "a track after the `at` block must still hear the section harmony"
    );
    assert_eq!(chord_at(&after_at, SECOND_BAR_BEAT), &g_major);

    let in_last = chords_of(&graph, "in_last");
    assert_eq!(
        chord_at(&in_last, SECOND_BAR_BEAT),
        &g_major,
        "`last(1bar)` must hear the section's last-bar chord"
    );
}
