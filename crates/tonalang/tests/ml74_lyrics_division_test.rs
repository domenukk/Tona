//! `ML.74-B` Task 2: Lyric lines paired with `[...]/8`, `[...]/8t`, and `[...]/32` grid suffixes
//! (`SPEC.md` §5.3 & §14.4).

use tonalang::{
    compile,
    types::{
        CompiledGraph, DiagnosticCode,
        constants::{EVENT_NOTE_ON, PARAM_DURATION_BEATS, PARAM_NOTE},
    },
};

const BEAT_TOLERANCE: f64 = 1e-4;
const EIGHTH_NOTE_BEATS: f64 = 0.5;
const TRIPLET_EIGHTH_BEATS: f64 = 1.0 / 3.0;
const THIRTY_SECOND_BEATS: f64 = 0.125;

fn extract_note_events(graph: &CompiledGraph, target: &str) -> Vec<(f64, f64, f64)> {
    let mut notes: Vec<(f64, f64, f64)> = graph
        .events
        .iter()
        .filter(|e| e.target_id == target && e.event_type == EVENT_NOTE_ON)
        .map(|e| {
            let midi = e
                .params
                .get(PARAM_NOTE)
                .and_then(serde_json::Value::as_f64)
                .expect("note_on event must include midi note");
            let dur = e
                .params
                .get(PARAM_DURATION_BEATS)
                .and_then(serde_json::Value::as_f64)
                .expect("note_on event must include duration_beats");
            (e.time_in_beats, midi, dur)
        })
        .collect();
    notes.sort_by(|a, b| a.0.total_cmp(&b.0));
    notes
}

#[test]
fn eighth_grid_two_bar_lyric_pattern_matches_explicit_step_lengths() {
    let divided_two_four = r#"
bpm: 120
meter: 2/4
lead = Voice(voice: #nova, model: #formant)
#verse 2bars {
    lead [F4 F4 F4 C4 | D4 F4 F4 D4]/8
        """
        Don Don Don ki
        Don Ki-ho-te
        """
}
"#;
    let explicit_two_four = r#"
bpm: 120
meter: 2/4
lead = Voice(voice: #nova, model: #formant)
#verse 2bars {
    lead [F4:2 F4:2 F4:2 C4:2  D4:2 F4:2 F4:2 D4:2]
        """
        Don Don Don ki
        Don Ki-ho-te
        """
}
"#;
    let div_res = compile(divided_two_four);
    assert!(
        div_res.diagnostics.is_empty(),
        "Expected zero diagnostics for `lead [F4 F4 F4 C4 | D4 F4 F4 D4]/8`, got: {:?}",
        div_res.diagnostics
    );
    let exp_res = compile(explicit_two_four);
    assert!(
        exp_res.diagnostics.is_empty(),
        "Expected zero diagnostics for explicit `:2` pattern, got: {:?}",
        exp_res.diagnostics
    );

    let div_notes = extract_note_events(&div_res.graph.expect("divided graph"), "lead");
    let exp_notes = extract_note_events(&exp_res.graph.expect("explicit graph"), "lead");
    assert_eq!(div_notes.len(), 8, "Expected 8 scheduled vocal notes");
    assert_eq!(div_notes.len(), exp_notes.len());
    for (idx, (&(t_div, m_div, d_div), &(t_exp, m_exp, d_exp))) in
        div_notes.iter().zip(exp_notes.iter()).enumerate()
    {
        let expected_beat = (idx as f64) * EIGHTH_NOTE_BEATS;
        assert!(
            (t_div - expected_beat).abs() < BEAT_TOLERANCE
                && (t_div - t_exp).abs() < BEAT_TOLERANCE,
            "Note {idx} beat mismatch: div={t_div}, exp={t_exp}, expected={expected_beat}"
        );
        assert!(
            (m_div - m_exp).abs() < BEAT_TOLERANCE,
            "Note {idx} pitch mismatch: div={m_div}, exp={m_exp}"
        );
        assert!(
            (d_div - EIGHTH_NOTE_BEATS).abs() < BEAT_TOLERANCE
                && (d_div - d_exp).abs() < BEAT_TOLERANCE,
            "Note {idx} duration mismatch: div={d_div}, exp={d_exp}"
        );
    }

    let divided_four_four = r#"
bpm: 120
lead = Voice(voice: #nova, model: #formant)
#verse 2bars {
    lead [F4 F4 F4 C4 _ _ _ _ | D4 F4 F4 D4 _ _ _ _]/8
        """
        Don Don Don ki
        Don Ki-ho-te
        """
}
"#;
    let explicit_four_four = r#"
bpm: 120
lead = Voice(voice: #nova, model: #formant)
#verse 2bars {
    lead [F4:2 F4:2 F4:2 C4:2 _:8 | D4:2 F4:2 F4:2 D4:2 _:8]
        """
        Don Don Don ki
        Don Ki-ho-te
        """
}
"#;
    let div_44 = compile(divided_four_four);
    assert!(
        div_44.diagnostics.is_empty(),
        "Expected zero diagnostics for 4/4 `/8` lyric pattern, got: {:?}",
        div_44.diagnostics
    );
    let exp_44 = compile(explicit_four_four);
    assert!(
        exp_44.diagnostics.is_empty(),
        "Expected zero diagnostics for 4/4 explicit `:2` lyric pattern, got: {:?}",
        exp_44.diagnostics
    );
    let div_44_notes = extract_note_events(&div_44.graph.expect("4/4 divided graph"), "lead");
    let exp_44_notes = extract_note_events(&exp_44.graph.expect("4/4 explicit graph"), "lead");
    assert_eq!(div_44_notes, exp_44_notes);
}

#[test]
fn triplet_eighth_and_thirty_second_grids_schedule_lyric_notes_accurately() {
    let triplet_script = r#"
bpm: 120
lead = Voice(voice: #nova, model: #formant)
#verse 1bar {
    lead [C4 D4 E4 F4 G4 A4 _ _ _ _ _ _]/8t
        "tri-pl-et one two three"
}
"#;
    let triplet_res = compile(triplet_script);
    assert!(
        triplet_res.diagnostics.is_empty(),
        "Expected zero diagnostics for `/8t` lyric pattern, got: {:?}",
        triplet_res.diagnostics
    );
    let triplet_notes = extract_note_events(&triplet_res.graph.expect("triplet graph"), "lead");
    assert_eq!(triplet_notes.len(), 6);
    for (idx, &(beat, _, dur)) in triplet_notes.iter().enumerate() {
        let expected_beat = (idx as f64) * TRIPLET_EIGHTH_BEATS;
        assert!(
            (beat - expected_beat).abs() < BEAT_TOLERANCE,
            "Triplet note {idx} expected at {expected_beat}, got {beat}"
        );
        assert!(
            (dur - TRIPLET_EIGHTH_BEATS).abs() < BEAT_TOLERANCE,
            "Triplet note {idx} expected dur {TRIPLET_EIGHTH_BEATS}, got {dur}"
        );
    }

    let thirty_second_script = r#"
bpm: 120
lead = Voice(voice: #nova, model: #formant)
#verse 1bar {
    lead [C4 D4 E4 F4 _:28]/32
        "fast syl-la-bles"
}
"#;
    let ts_res = compile(thirty_second_script);
    assert!(
        ts_res.diagnostics.is_empty(),
        "Expected zero diagnostics for `/32` lyric pattern, got: {:?}",
        ts_res.diagnostics
    );
    let ts_notes = extract_note_events(&ts_res.graph.expect("32nd graph"), "lead");
    assert_eq!(ts_notes.len(), 4);
    for (idx, &(beat, _, dur)) in ts_notes.iter().enumerate() {
        let expected_beat = (idx as f64) * THIRTY_SECOND_BEATS;
        assert!(
            (beat - expected_beat).abs() < BEAT_TOLERANCE,
            "32nd note {idx} expected at {expected_beat}, got {beat}"
        );
        assert!(
            (dur - THIRTY_SECOND_BEATS).abs() < BEAT_TOLERANCE,
            "32nd note {idx} expected dur {THIRTY_SECOND_BEATS}, got {dur}"
        );
    }
}

#[test]
fn deliberate_lyric_count_mismatch_on_divided_grid_reports_diagnostic() {
    let mismatch_script = r#"
bpm: 120
meter: 2/4
lead = Voice(voice: #nova, model: #formant)
#verse 2bars {
    lead [F4 F4 F4 C4 | D4 F4 F4 D4]/8
        """
        Don Don Don Don ki
        Don Ki-ho
        """
}
"#;
    let bad_res = compile(mismatch_script);
    assert!(
        bad_res.graph.is_none(),
        "Mismatched `/8` lyric count must fail compilation"
    );
    assert!(
        bad_res.diagnostics.iter().any(|d| {
            d.code == Some(DiagnosticCode::LyricCountMismatch)
                && d.message.contains("5 syllables, 4 notes")
        }),
        "Expected bar 1 `5 syllables, 4 notes` LyricCountMismatch, got: {:?}",
        bad_res.diagnostics
    );
    assert!(
        bad_res.diagnostics.iter().any(|d| {
            d.code == Some(DiagnosticCode::LyricCountMismatch)
                && d.message.contains("3 syllables, 4 notes")
        }),
        "Expected bar 2 `3 syllables, 4 notes` LyricCountMismatch, got: {:?}",
        bad_res.diagnostics
    );
}
