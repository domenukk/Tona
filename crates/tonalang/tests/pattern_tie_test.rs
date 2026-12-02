//! SPEC §0.2 / §3 ties: a whitespace-separated `-` holds the previous step, even when the next
//! step is a note. `- F2` used to parse as unary minus on the note and swallow it, so
//! `[D2 ~ ~ ~ F2 ~ ~ ~ G1 ~ ~ ~ A1 ~ ~ ~]` scheduled only two notes.

use tonalang::types::{ScheduledEvent, constants::EVENT_NOTE_ON};

/// Default pattern step: a 16th note, i.e. a quarter beat.
const STEP_BEATS: f64 = 0.25;
/// Each note in the tied patterns is held for four steps.
const TIED_STEPS: f64 = 4.0;
/// Scheduled note lengths may be shortened by the step gate; they must still cover most of the
/// tied span rather than a single step.
const MIN_TIED_FRACTION: f64 = 0.75;
const TIME_EPSILON: f64 = 1e-9;

/// Compiles `section_body` for a mono bass and returns its note-on events sorted by time.
fn note_ons(section_header: &str, play_line: &str) -> Vec<ScheduledEvent> {
    let script = format!(
        r#"sub = Synth(waveform: #sine)
{section_header} {{
    {play_line}
}}
"#
    );
    let result = tonalang::compile(&script);
    assert!(
        result.diagnostics.is_empty(),
        "unexpected diagnostics: {:?}",
        result.diagnostics
    );
    let graph = result
        .graph
        .unwrap_or_else(|| panic!("script must compile: {:?}", result.diagnostics));
    let mut events: Vec<_> = graph
        .events
        .into_iter()
        .filter(|e| e.target_id == "sub" && e.event_type == EVENT_NOTE_ON)
        .collect();
    events.sort_by(|a, b| a.time_in_beats.total_cmp(&b.time_in_beats));
    events
}

fn note(event: &ScheduledEvent) -> f64 {
    event
        .params
        .get("note")
        .and_then(serde_json::Value::as_f64)
        .expect("note-on carries a note")
}

fn duration_beats(event: &ScheduledEvent) -> f64 {
    event
        .params
        .get("duration_beats")
        .and_then(serde_json::Value::as_f64)
        .expect("note-on carries a duration")
}

#[test]
fn ties_before_notes_keep_every_note_and_hold_it() {
    const EXPECTED_NOTES: [&str; 4] = ["D2", "F2", "G1", "A1"];
    let events = note_ons("#a 1bar", "sub [D2 ~ ~ ~  F2 ~ ~ ~  G1 ~ ~ ~  A1 ~ ~ ~]");
    assert_eq!(
        events.len(),
        EXPECTED_NOTES.len(),
        "every note must play: {events:?}"
    );
    for (index, (event, name)) in events.iter().zip(EXPECTED_NOTES).enumerate() {
        let expected_midi = tonalang::theory::parse_note(name)
            .expect("valid note name")
            .midi;
        assert!(
            (note(event) - expected_midi).abs() < TIME_EPSILON,
            "note {index} must be {name}: {event:?}"
        );
        let expected_start = index as f64 * TIED_STEPS * STEP_BEATS;
        assert!(
            (event.time_in_beats - expected_start).abs() < TIME_EPSILON,
            "note {index} must start at beat {expected_start}: {event:?}"
        );
        assert!(
            duration_beats(event) >= TIED_STEPS * STEP_BEATS * MIN_TIED_FRACTION,
            "{name} must be held across its ties: {event:?}"
        );
    }
}

#[test]
fn tie_before_a_note_then_rest_keeps_the_note() {
    let events = note_ons("#a 1beat", "sub [A2 ~ A1 _]");
    assert_eq!(events.len(), 2, "A2 and A1 must both play: {events:?}");
    assert!(
        duration_beats(&events[0]) > duration_beats(&events[1]),
        "tied A2 must outlast the single-step A1: {events:?}"
    );
}

#[test]
fn glued_signed_numbers_still_walk_relatively() {
    let events = note_ons("#a 1bar", "sub [C3 -1 +2 _  _ _ _ _  _ _ _ _  _ _ _ _]");
    assert_eq!(events.len(), 3, "three walk steps expected: {events:?}");
    let (start, down, up) = (note(&events[0]), note(&events[1]), note(&events[2]));
    assert!(
        down < start && start < up,
        "`-1` must step below C3 and `+2` back above it: {start} {down} {up}"
    );
}
