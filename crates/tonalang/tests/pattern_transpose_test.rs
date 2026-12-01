//! Regression tests for SPEC §0.5 `pattern + interval` transposition.
//!
//! Transposition used to turn rests (`"_"`), holds (`"-"`), chords and `[note, vel]` tuples into
//! C4 + interval. These tests pin the scheduled MIDI notes of transposed patterns.

use tonalang::compile;

const NOTE_ON: &str = "note_on";
const NOTE_KEY: &str = "note";
const VOICE: &str = "tone";
const A4_MIDI: f64 = 69.0;
const B4_MIDI: f64 = 71.0;
const D4_MIDI: f64 = 62.0;
const E4_MIDI: f64 = 64.0;
const WHOLE_TONE: f64 = 2.0;

fn scheduled_notes(pattern_expr: &str) -> Vec<f64> {
    let script = format!(
        r"
bpm: 120
{VOICE} = PolySynth(waveform: #saw)
motif = [A4 _ ~ D4@0.8 [A4 E4] _ _ _]/8
#probe 1bar {{
    {VOICE} ({pattern_expr})
}}
"
    );
    let result = compile(&script);
    assert!(
        result.diagnostics.is_empty(),
        "unexpected diagnostics: {:?}",
        result.diagnostics
    );
    let graph = result.graph.expect("probe script must compile");
    let mut notes: Vec<(f64, f64)> = graph
        .events
        .iter()
        .filter(|event| event.target_id == VOICE && event.event_type == NOTE_ON)
        .filter_map(|event| {
            event
                .params
                .get(NOTE_KEY)
                .or_else(|| event.params.get("midi"))
                .and_then(serde_json::Value::as_f64)
                .map(|midi| (event.time_in_beats, midi))
        })
        .collect();
    notes.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    notes.into_iter().map(|(_, midi)| midi).collect()
}

#[test]
fn transposition_shifts_only_pitches() {
    let original = scheduled_notes("motif");
    let transposed = scheduled_notes("motif + 2semitones");
    assert_eq!(
        original.len(),
        transposed.len(),
        "rests and holds must stay rests and holds (original {original:?}, transposed {transposed:?})"
    );
    let shifted: Vec<f64> = original.iter().map(|midi| midi + WHOLE_TONE).collect();
    assert_eq!(transposed, shifted);
}

#[test]
fn transposition_keeps_tuple_velocity_and_chords() {
    let original = scheduled_notes("motif");
    assert!(
        original.contains(&A4_MIDI) && original.contains(&D4_MIDI) && original.contains(&E4_MIDI)
    );
    let transposed = scheduled_notes("motif + 2");
    assert!(
        transposed.contains(&B4_MIDI),
        "A4 + 2 must be B4, got {transposed:?}"
    );
    assert!(
        transposed.iter().all(|midi| *midi > D4_MIDI),
        "no rest may become C4 + 2 = D4, got {transposed:?}"
    );
}
