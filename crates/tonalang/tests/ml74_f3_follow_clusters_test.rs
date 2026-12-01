//! `ML.74-F3` Defect 1 (Gate R): chord-relative degree clusters `<...>` in `.follow(harmony, ...)`,
//! compound chord degrees `10`, `12`, `14`, `15`, per-note cluster modifiers (`@v`, `:n`), and
//! compile-time diagnostics on unsupported degree tokens (`[1 99]`).

use tonalang::{
    compile,
    theory::{HarmonyChordSpan, resolve_chord_degree},
    types::{CompiledGraph, ScheduledEvent, constants::SEVERITY_ERROR},
};

const BEAT_TOLERANCE: f64 = 1e-6;
const VELOCITY_TOLERANCE: f64 = 1e-4;
const DURATION_TOLERANCE: f64 = 1e-4;
const OCTAVE_THREE_BASE_MIDI: u8 = 48;

// F major in base octave 48 (C3): F3 = 53, C4 = 60, A4 (major 10th) = 69.
const F_MAJ_ROOT_F3: u8 = 53;
const F_MAJ_FIFTH_C4: u8 = 60;
const F_MAJ_TENTH_A4: u8 = 69;
const F_MAJ_TWELFTH_C5: u8 = 72;
const F_MAJ_FOURTEENTH_E5: u8 = 76;
const F_MAJ_FIFTEENTH_F5: u8 = 77;

// F minor in base octave 48 (C3): Ab4 (minor 10th) = 68, Eb5 (minor 14th) = 75.
const F_MIN_TENTH_AB4: u8 = 68;
const F_MIN_FOURTEENTH_EB5: u8 = 75;

// Bb major in base octave 48 (C3): Bb3 = 58, F4 = 65, D5 (major 10th) = 74.
const BB_MAJ_ROOT_BB3: u8 = 58;
const BB_MAJ_FIFTH_F4: u8 = 65;
const BB_MAJ_TENTH_D5: u8 = 74;

fn compile_clean(script: &str) -> CompiledGraph {
    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Expected zero diagnostics, got: {:?}\nScript:\n{script}",
        res.diagnostics
    );
    res.graph
        .expect("Clean compilation must yield a CompiledGraph")
}

fn notes_at_beat<'a>(
    graph: &'a CompiledGraph,
    target_id: &str,
    beat: f64,
) -> Vec<&'a ScheduledEvent> {
    let mut evs: Vec<&ScheduledEvent> = graph
        .events
        .iter()
        .filter(|e| {
            e.target_id == target_id
                && e.event_type == "note_on"
                && (e.time_in_beats - beat).abs() < BEAT_TOLERANCE
        })
        .collect();
    evs.sort_by(|a, b| {
        let na = a.params["note"].as_f64().unwrap_or(0.0);
        let nb = b.params["note"].as_f64().unwrap_or(0.0);
        na.total_cmp(&nb)
    });
    evs
}

#[test]
fn resolve_chord_degree_supports_tenth_twelfth_fourteenth_and_fifteenth() {
    let f_major = HarmonyChordSpan {
        start_beat: 0.0,
        end_beat: 4.0,
        root_pc: 5,
        midi_notes: vec![65, 69, 72],
        symbol: "F".to_string(),
    };
    let f_minor = HarmonyChordSpan {
        start_beat: 0.0,
        end_beat: 4.0,
        root_pc: 5,
        midi_notes: vec![65, 68, 72],
        symbol: "Fm".to_string(),
    };
    let b_dim = HarmonyChordSpan {
        start_beat: 0.0,
        end_beat: 4.0,
        root_pc: 11,
        midi_notes: vec![59, 62, 65],
        symbol: "Bdim".to_string(),
    };

    assert_eq!(
        resolve_chord_degree(&f_major, "10", None, OCTAVE_THREE_BASE_MIDI),
        Some(F_MAJ_TENTH_A4),
        "10 on F major must be major tenth A4 (69)"
    );
    assert_eq!(
        resolve_chord_degree(&f_minor, "10", None, OCTAVE_THREE_BASE_MIDI),
        Some(F_MIN_TENTH_AB4),
        "10 on F minor must be minor tenth Ab4 (68)"
    );
    assert_eq!(
        resolve_chord_degree(&f_major, "12", None, OCTAVE_THREE_BASE_MIDI),
        Some(F_MAJ_TWELFTH_C5),
        "12 on F major must be perfect twelfth C5 (72)"
    );
    assert_eq!(
        resolve_chord_degree(&b_dim, "12", None, OCTAVE_THREE_BASE_MIDI),
        Some(59 + 18),
        "12 on Bdim must reflect diminished 5th + octave (77)"
    );
    assert_eq!(
        resolve_chord_degree(&f_major, "14", None, OCTAVE_THREE_BASE_MIDI),
        Some(F_MAJ_FOURTEENTH_E5),
        "14 on F major must be major fourteenth E5 (76)"
    );
    assert_eq!(
        resolve_chord_degree(&f_minor, "14", None, OCTAVE_THREE_BASE_MIDI),
        Some(F_MIN_FOURTEENTH_EB5),
        "14 on F minor must be minor fourteenth Eb5 (75)"
    );
    assert_eq!(
        resolve_chord_degree(&f_major, "15", None, OCTAVE_THREE_BASE_MIDI),
        Some(F_MAJ_FIFTEENTH_F5),
        "15 on F major must be double octave F5 (77)"
    );
    assert_eq!(
        resolve_chord_degree(&f_major, "99", None, OCTAVE_THREE_BASE_MIDI),
        None,
        "Unsupported degree 99 must return None"
    );
}

#[test]
fn follow_harmony_cluster_step_emits_simultaneous_open_voicing_notes_for_f_and_bb() {
    let script = r#"
bpm: 120
root: F3
scale: #major
harmony [F:1bar  Bb:1bar]

comp = PolySynth(waveform: #saw)

#verse 2bars {
    comp.follow(harmony, [_ _ <1 5 10> _  _ _ _ _  _ _ _ _  _ _ _ _])
}
"#;
    let graph = compile_clean(script);

    // Bar 1 (F major): step index 2 -> beat 0.50 -> simultaneous <F3, C4, A4> = [53, 60, 69].
    let f_evs = notes_at_beat(&graph, "comp", 0.50);
    let f_midis: Vec<u8> = f_evs
        .iter()
        .map(|e| e.params["note"].as_f64().expect("note param").round() as u8)
        .collect();
    assert_eq!(
        f_midis,
        vec![F_MAJ_ROOT_F3, F_MAJ_FIFTH_C4, F_MAJ_TENTH_A4],
        "Expected 3 simultaneous notes [53, 60, 69] on F major at beat 0.50"
    );

    // Bar 2 (Bb major): step index 2 of bar 2 -> beat 4.50 -> simultaneous <Bb3, F4, D5> = [58, 65, 74].
    let bb_evs = notes_at_beat(&graph, "comp", 4.50);
    let bb_midis: Vec<u8> = bb_evs
        .iter()
        .map(|e| e.params["note"].as_f64().expect("note param").round() as u8)
        .collect();
    assert_eq!(
        bb_midis,
        vec![BB_MAJ_ROOT_BB3, BB_MAJ_FIFTH_F4, BB_MAJ_TENTH_D5],
        "Expected 3 simultaneous notes [58, 65, 74] on Bb major at beat 4.50"
    );
}

#[test]
fn follow_harmony_cluster_honours_per_note_velocity_and_length_modifiers_and_ties() {
    let script = r#"
bpm: 120
root: F3
scale: #major
harmony [F:1bar]

comp = PolySynth(waveform: #saw)

#verse 1bar {
    comp.follow(harmony, [<1@0.45 5:2 10@0.95> _  <1 5 12> ~  _ _ _ _  _ _ _ _])
}
"#;
    let graph = compile_clean(script);

    // Beat 0.0: <1@0.45 5:2 10@0.95>
    let beat0 = notes_at_beat(&graph, "comp", 0.0);
    assert_eq!(beat0.len(), 3, "Expected 3 cluster voices at beat 0.0");

    let vel_root = beat0[0].params["velocity"].as_f64().expect("velocity");
    let dur_root = beat0[0].params["duration_beats"]
        .as_f64()
        .expect("duration_beats");
    let dur_fifth = beat0[1].params["duration_beats"]
        .as_f64()
        .expect("duration_beats");
    let vel_tenth = beat0[2].params["velocity"].as_f64().expect("velocity");

    assert!(
        (vel_root - 0.45).abs() < VELOCITY_TOLERANCE,
        "Expected per-note @0.45 velocity on degree 1, got {vel_root}"
    );
    assert!(
        (vel_tenth - 0.95).abs() < VELOCITY_TOLERANCE,
        "Expected per-note @0.95 velocity on degree 10, got {vel_tenth}"
    );
    assert!(
        (dur_fifth - 2.0 * dur_root).abs() < DURATION_TOLERANCE,
        "Expected `:2` on degree 5 to double its duration relative to 1-step degree 1 (got {dur_fifth} vs {dur_root})"
    );

    // Beat 0.50: <1 5 12> ~ (tied across 2 sixteenth steps)
    let beat_half = notes_at_beat(&graph, "comp", 0.50);
    assert_eq!(beat_half.len(), 3, "Expected 3 cluster voices at beat 0.50");
    let midis_half: Vec<u8> = beat_half
        .iter()
        .map(|e| e.params["note"].as_f64().expect("note").round() as u8)
        .collect();
    assert_eq!(
        midis_half,
        vec![F_MAJ_ROOT_F3, F_MAJ_FIFTH_C4, F_MAJ_TWELFTH_C5]
    );
    for ev in &beat_half {
        let d = ev.params["duration_beats"]
            .as_f64()
            .expect("duration_beats");
        assert!(
            d > dur_root + 0.20,
            "Expected `~` after cluster `<1 5 12>` to extend all 3 cluster voices by 1 step (got {d}, single={dur_root})"
        );
    }
}

#[test]
fn follow_harmony_invalid_degree_reports_error_diagnostic_instead_of_silent_fallback() {
    let scalar_bad = r#"
bpm: 120
root: F3
scale: #major
harmony [F:1bar]

comp = PolySynth(waveform: #saw)

#verse 1bar {
    comp.follow(harmony, [1 99 _ _  _ _ _ _  _ _ _ _  _ _ _ _])
}
"#;
    let res_scalar = compile(scalar_bad);
    assert!(
        res_scalar.graph.is_none()
            && res_scalar
                .diagnostics
                .iter()
                .any(|d| d.severity == SEVERITY_ERROR && d.message.contains("99")),
        "Expected SEVERITY_ERROR diagnostic mentioning invalid degree '99', got: {:?}",
        res_scalar.diagnostics
    );

    let cluster_bad = r#"
bpm: 120
root: F3
scale: #major
harmony [F:1bar]

comp = PolySynth(waveform: #saw)

#verse 1bar {
    comp.follow(harmony, [<1 5 99> _ _ _  _ _ _ _  _ _ _ _  _ _ _ _])
}
"#;
    let res_cluster = compile(cluster_bad);
    assert!(
        res_cluster.graph.is_none()
            && res_cluster
                .diagnostics
                .iter()
                .any(|d| d.severity == SEVERITY_ERROR && d.message.contains("99")),
        "Expected SEVERITY_ERROR diagnostic mentioning invalid cluster degree '99', got: {:?}",
        res_cluster.diagnostics
    );
}
