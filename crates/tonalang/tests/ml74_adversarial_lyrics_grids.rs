//! Adversarial QA tests (`ML.74-D1`) for `Voice` lyric lines paired with `/8`, `/8t`, and `/32`
//! pattern grid suffixes (`SPEC.md` §5.1–§5.3, §6, §12, §14.4).

use audio_engine::pitch_detection::{DEFAULT_YIN_THRESHOLD, detect_pitch_yin};
use tonalang::{
    compile,
    runtime::AudioRuntime,
    types::{
        CompiledGraph, DiagnosticCode,
        constants::{EVENT_NOTE_ON, PARAM_DURATION_BEATS, PARAM_NOTE},
    },
};

const BEAT_TOLERANCE: f64 = 1e-4;
const TRIPLET_EIGHTH_BEATS: f64 = 1.0 / 3.0;
const SAMPLE_RATE_HZ: f32 = 44_100.0;
const C5_TARGET_HZ: f32 = 523.251_1;
const CENTS_PER_OCTAVE: f32 = 1_200.0;
const MAX_GLIDE_PITCH_ERR_CENTS: f32 = 35.0;

fn extract_note_events(graph: &CompiledGraph, target: &str) -> Vec<(f64, f64, f64)> {
    let mut events: Vec<(f64, f64, f64)> = graph
        .events
        .iter()
        .filter(|e| e.target_id == target && e.event_type == EVENT_NOTE_ON)
        .map(|e| {
            let midi = e
                .params
                .get(PARAM_NOTE)
                .and_then(serde_json::Value::as_f64)
                .expect("note_on must carry midi note");
            let dur = e
                .params
                .get(PARAM_DURATION_BEATS)
                .and_then(serde_json::Value::as_f64)
                .expect("note_on must carry duration_beats");
            (e.time_in_beats, midi, dur)
        })
        .collect();
    events.sort_by(|a, b| a.0.total_cmp(&b.0));
    events
}

fn assert_note_lists_match(actual: &[(f64, f64, f64)], expected: &[(f64, f64, f64)]) {
    assert_eq!(
        actual.len(),
        expected.len(),
        "Note event count mismatch: actual={actual:?} vs expected={expected:?}"
    );
    for (idx, (&(ta, ma, da), &(te, me, de))) in actual.iter().zip(expected.iter()).enumerate() {
        assert!(
            (ta - te).abs() < BEAT_TOLERANCE
                && (ma - me).abs() < BEAT_TOLERANCE
                && (da - de).abs() < BEAT_TOLERANCE,
            "Note {idx} mismatch: actual=({ta:.4}, {ma:.1}, {da:.4}) vs expected=({te:.4}, {me:.1}, {de:.4})"
        );
    }
}

#[test]
fn lyrics_on_grids_with_ties_rests_melisma_and_star_repeats_match_explicit() {
    let divided_eighth = "\
bpm: 120
lead = Voice(voice: #nova, model: #formant)
#verse 2bars {
    lead [C4 ~ E4 G4 ~ ~ A4 _]/8 * 2
        \"\"\"
        hold _ the line
        sing _ once more
        \"\"\"
}
";
    let explicit_sixteenth = "\
bpm: 120
lead = Voice(voice: #nova, model: #formant)
#verse 2bars {
    lead [C4:4 E4:2 G4:6 A4:2 _:2
        | C4:4 E4:2 G4:6 A4:2 _:2]
        \"\"\"
        hold _ the line
        sing _ once more
        \"\"\"
}
";
    let res_div = compile(divided_eighth);
    assert!(
        res_div.diagnostics.is_empty(),
        "Expected 0 diagnostics on `/8 * 2` with ties, rests, and melisma, got: {:?}",
        res_div.diagnostics
    );
    let res_exp = compile(explicit_sixteenth);
    assert!(
        res_exp.diagnostics.is_empty(),
        "Expected 0 diagnostics on explicit `:n` baseline, got: {:?}",
        res_exp.diagnostics
    );
    let notes_div = extract_note_events(&res_div.graph.expect("divided graph"), "lead");
    let notes_exp = extract_note_events(&res_exp.graph.expect("explicit graph"), "lead");
    assert_eq!(notes_div.len(), 8);
    assert_note_lists_match(&notes_div, &notes_exp);

    let divided_32nd = "\
bpm: 120
lead = Voice(voice: #nova, model: #formant)
#verse 1bar {
    lead [C4 ~ E4:2 G4:2 _:26]/32
        \"hold _ fast\"
}
";
    let explicit_from_32nd = "\
bpm: 120
lead = Voice(voice: #nova, model: #formant)
#verse 1bar {
    lead [C4:1 E4:1 G4:1 _:13]
        \"hold _ fast\"
}
";
    let res_32 = compile(divided_32nd);
    assert!(
        res_32.diagnostics.is_empty(),
        "Expected 0 diagnostics on `/32` with ties and melisma, got: {:?}",
        res_32.diagnostics
    );
    let res_16 = compile(explicit_from_32nd);
    assert!(
        res_16.diagnostics.is_empty(),
        "Expected 0 diagnostics on 16th baseline, got: {:?}",
        res_16.diagnostics
    );
    assert_note_lists_match(
        &extract_note_events(&res_32.graph.expect("32nd graph"), "lead"),
        &extract_note_events(&res_16.graph.expect("16th graph"), "lead"),
    );
}

#[test]
fn lyrics_on_triplet_eighth_across_bar_lines_and_odd_meters_3_4_and_7_8() {
    let triplet_3_4 = "\
bpm: 120
meter: 3/4
lead = Voice(voice: #nova, model: #formant)
#waltz 2bars {
    lead [C4 D4 E4 F4 _ _ G4 _ _ | A4 G4 F4 E4 D4 C4 _ _ _]/8t
        \"\"\"
        one two three four five
        six sev-en eight nine ten more
        \"\"\"
}
";
    let bad_triplet = compile(triplet_3_4);
    assert!(bad_triplet.graph.is_none());
    assert!(
        bad_triplet.diagnostics.iter().any(|d| {
            d.code == Some(DiagnosticCode::LyricCountMismatch)
                && d.message.contains("bar 2: 7 syllables, 6 notes")
        }),
        "Expected `bar 2: 7 syllables, 6 notes` in 3/4 `/8t`, got: {:?}",
        bad_triplet.diagnostics
    );

    let valid_triplet_3_4 = "\
bpm: 120
meter: 3/4
lead = Voice(voice: #nova, model: #formant)
#waltz 2bars {
    lead [C4 D4 E4 F4 _ _ G4 _ _ | A4 G4 F4 E4 D4 C4 _ _ _]/8t
        \"\"\"
        one two three four five
        six sev-en eight nine ten
        \"\"\"
}
";
    let ok_triplet = compile(valid_triplet_3_4);
    assert!(
        ok_triplet.diagnostics.is_empty(),
        "Valid 2-bar 3/4 `/8t` must compile cleanly, got: {:?}",
        ok_triplet.diagnostics
    );
    let t_notes = extract_note_events(&ok_triplet.graph.expect("3/4 triplet graph"), "lead");
    assert_eq!(t_notes.len(), 11);
    assert!((t_notes[5].0 - 9.0 * TRIPLET_EIGHTH_BEATS).abs() < BEAT_TOLERANCE);

    let odd_7_8 = "\
bpm: 120
meter: 7/8
lead = Voice(voice: #nova, model: #formant)
#odd 2bars {
    lead [C4 D4 E4 F4 G4 A4 B4 | C5 B4 A4 G4 _ _ _]/8
        \"\"\"
        one two three four five six sev
        eight nine ten more
        \"\"\"
}
";
    let res_7_8 = compile(odd_7_8);
    assert!(
        res_7_8.diagnostics.is_empty(),
        "Valid 7/8 `/8` multi-bar lyric pattern must compile cleanly, got: {:?}",
        res_7_8.diagnostics
    );
    let notes_7_8 = extract_note_events(&res_7_8.graph.expect("7/8 graph"), "lead");
    assert_eq!(notes_7_8.len(), 11);
    assert!(
        (notes_7_8[7].0 - 3.5).abs() < BEAT_TOLERANCE,
        "Bar 2 downbeat in 7/8 must start at beat 3.5, got {}",
        notes_7_8[7].0
    );

    let mismatch_7_8 = "\
bpm: 120
meter: 7/8
lead = Voice(voice: #nova, model: #formant)
#odd 2bars {
    lead [C4 D4 E4 F4 G4 A4 B4 | C5 B4 A4 G4 _ _ _]/8
        \"\"\"
        one two three four five six
        eight nine ten more twelve
        \"\"\"
}
";
    let bad_7_8 = compile(mismatch_7_8);
    assert!(bad_7_8.graph.is_none());
    assert!(
        bad_7_8.diagnostics.iter().any(|d| {
            d.code == Some(DiagnosticCode::LyricCountMismatch)
                && d.message.contains("bar 1: 6 syllables, 7 notes")
        }),
        "Expected `bar 1: 6 syllables, 7 notes` in 7/8, got: {:?}",
        bad_7_8.diagnostics
    );
    assert!(
        bad_7_8.diagnostics.iter().any(|d| {
            d.code == Some(DiagnosticCode::LyricCountMismatch)
                && d.message.contains("bar 2: 5 syllables, 4 notes")
        }),
        "Expected `bar 2: 5 syllables, 4 notes` in 7/8, got: {:?}",
        bad_7_8.diagnostics
    );
}

#[test]
fn lyrics_on_eighth_grid_with_bracket_group_counts_and_schedules_group_notes() {
    let grouped_eighth = "\
bpm: 120
meter: 2/4
lead = Voice(voice: #nova, model: #formant)
#verse 1bar {
    lead [[C4 D4] E4 F4 G4]/8
        \"one two three four five\"
}
";
    let explicit_equivalent = "\
bpm: 120
meter: 2/4
lead = Voice(voice: #nova, model: #formant)
#verse 1bar {
    lead [C4:1 D4:1 E4:2 F4:2 G4:2]
        \"one two three four five\"
}
";
    let res_group = compile(grouped_eighth);
    assert!(
        res_group.diagnostics.is_empty(),
        "Sub-step group `[C4 D4]` on `/8` has 5 note onsets matching 5 syllables, got: {:?}",
        res_group.diagnostics
    );
    let res_exp = compile(explicit_equivalent);
    assert!(
        res_exp.diagnostics.is_empty(),
        "Expected 0 diagnostics on explicit equivalent, got: {:?}",
        res_exp.diagnostics
    );
    assert_note_lists_match(
        &extract_note_events(&res_group.graph.expect("grouped graph"), "lead"),
        &extract_note_events(&res_exp.graph.expect("explicit graph"), "lead"),
    );
}

#[test]
fn lyrics_on_eighth_grid_with_glide_across_bars_counts_four_steps_per_bar() {
    let glide_eighth = "\
bpm: 120
meter: 2/4
lead = Voice(voice: #nova, model: #formant)
#verse 2bars {
    lead [C4->Eb4 D4 E4 F4 | G4 A4 B4 C5]/8
        \"\"\"
        glide two three four
        five six sev eight
        \"\"\"
}
";
    let res = compile(glide_eighth);
    assert!(
        res.diagnostics.is_empty(),
        "`[C4->Eb4 D4 E4 F4 | G4 A4 B4 C5]/8` in 2/4 has 4 eighth-note onsets per bar, got: {:?}",
        res.diagnostics
    );
    let notes = extract_note_events(&res.graph.expect("glide /8 graph"), "lead");
    assert_eq!(notes.len(), 8);
    assert!(
        (notes[1].0 - 0.5).abs() < BEAT_TOLERANCE,
        "Second `/8` note after `C4->Eb4` must start at beat 0.5, got {}",
        notes[1].0
    );
}

#[test]
fn lyric_glide_step_renders_upward_pitch_glide_to_target_note() {
    let script = "\
bpm: 120
mastering: #raw
automix: false
lead = Voice(voice: #nova, model: #formant, vibrato: 0.0)
#verse 1bar {
    lead [C3:8->C5 _:8]
        \"glide\"
}
";
    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Expected 0 diagnostics for `C3:8->C5` lyric glide, got: {:?}",
        res.diagnostics
    );
    let mut rt = AudioRuntime::new(SAMPLE_RATE_HZ);
    rt.load_graph(res.graph.expect("glide graph"), false);
    let (mono, _) = rt.render_offline(2.0);
    let tail_seg = &mono[(0.55 * SAMPLE_RATE_HZ) as usize..(0.90 * SAMPLE_RATE_HZ) as usize];
    let detected = detect_pitch_yin(tail_seg, SAMPLE_RATE_HZ, 80.0, 800.0, DEFAULT_YIN_THRESHOLD)
        .expect("glided vowel tail must be pitched");
    let cents_from_c5 = (CENTS_PER_OCTAVE * (detected / C5_TARGET_HZ).log2()).abs();
    assert!(
        cents_from_c5 <= MAX_GLIDE_PITCH_ERR_CENTS,
        "`C3:8->C5` sung syllable must glide to C5 ({C5_TARGET_HZ:.1} Hz), but tail stayed at {detected:.1} Hz ({cents_from_c5:.1} cents off)"
    );
}

#[test]
fn lyrics_with_named_pattern_variable_on_eighth_grid_compiles_and_schedules() {
    let script = "\
bpm: 120
meter: 2/4
riff = [F4 F4 F4 C4]/8
lead = Voice(voice: #nova, model: #formant)
#verse 1bar {
    lead riff
        \"Don Don Don ki\"
}
";
    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Named pattern value `riff = [F4 F4 F4 C4]/8` paired with 4 syllables must compile (SPEC §6 & §14.4), got: {:?}",
        res.diagnostics
    );
    let notes = extract_note_events(&res.graph.expect("named pattern lyric graph"), "lead");
    assert_eq!(notes.len(), 4);
}

#[test]
fn lyrics_with_explicit_beat_modifier_in_3_4_meter_matches_step_spelling() {
    let beat_mod = "\
bpm: 120
meter: 3/4
lead = Voice(voice: #nova, model: #formant)
#waltz 1bar {
    lead [C4:1beat D4:1beat E4:1beat]
        \"one two three\"
}
";
    let step_mod = "\
bpm: 120
meter: 3/4
lead = Voice(voice: #nova, model: #formant)
#waltz 1bar {
    lead [C4:4 D4:4 E4:4]
        \"one two three\"
}
";
    let res_beat = compile(beat_mod);
    let res_step = compile(step_mod);
    assert!(
        res_beat.diagnostics.is_empty() && res_step.diagnostics.is_empty(),
        "diagnostics: beat={:?}, step={:?}",
        res_beat.diagnostics,
        res_step.diagnostics
    );
    assert_note_lists_match(
        &extract_note_events(&res_beat.graph.expect("beat mod graph"), "lead"),
        &extract_note_events(&res_step.graph.expect("step mod graph"), "lead"),
    );
}

#[test]
fn lyrics_after_section_scoped_3_4_meter_restores_top_level_4_4_in_parser() {
    let script = "\
bpm: 120
meter: 4/4
lead = Voice(voice: #nova, model: #formant)
#waltz 1bar {
    meter: 3/4
    lead [C4 D4 E4 F4 G4 A4]/8
        \"one two three four five six\"
}
#common 1bar {
    lead [C4 D4 E4 F4 G4 A4 B4 C5]/8
        \"one two three four five six sev eight\"
}
";
    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "`#common` returns to top-level `meter: 4/4` (8 eighth-notes per bar), got bogus diagnostics: {:?}",
        res.diagnostics
    );
}

#[test]
fn divided_grid_misplaced_bar_line_emits_bar_line_misplaced() {
    let script = "\
bpm: 120
lead = Voice(voice: #nova, model: #formant)
#verse 1bar {
    lead [C4 D4 E4 | F4 G4 A4 B4 C5]/8
        \"one two three four five six sev eight\"
}
";
    let res = compile(script);
    assert!(
        res.diagnostics
            .iter()
            .any(|d| d.code == Some(DiagnosticCode::BarLineMisplaced)),
        "3 eighth-notes (1.5 beats) before `|` in 4/4 `/8` pattern must emit BarLineMisplaced (SPEC §5.3), got: {:?}",
        res.diagnostics
    );
}
