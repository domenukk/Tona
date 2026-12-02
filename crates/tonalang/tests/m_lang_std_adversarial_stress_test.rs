//! Adversarial Stress Testing Suite for Milestone `M_LANG_STD`
//!
//! Empirical Challenger verification suite testing:
//! 1. Polyrhythms with non-standard lengths and odd meters (`[[C3 D3 E3]:8]`, `[[C3 D3 E3 F3 G3]:12]`, `[[C3 D3 E3 F3 G3 A3 B3]:20]`).
//! 2. Euclidean patterns with rotations and edge cases (`[x(0, 8)]`, `[x(8, 8)]`, offset/rotation, boundary `k/n`).
//! 3. Conditional iterations (`?1st`, `?not_1st`, `?2of4`, `?fill`, `?odd`, `?even` in multi-repetition loops).
//! 4. Method chaining (`Saw().chorus().reverb().lpf(..., type: #ladder)`, node connections in `CompiledGraph`).
//! 5. LSP completions across edge cases (empty prefix, start of line, invalid receivers, bracket contexts).
//! 6. Full audio output rendering verification (non-silent, finite, objective RMS/dynamics).

use tonalang::{
    compile,
    completion::get_completions_at,
    evaluator::theory_melody::matches_step_condition,
    theory::generate_euclidean_rhythm,
    types::{AudioNodeConfig, CompiledGraph, constants::*},
};
use tonalang_test_support::render_with_default_chain;

fn assert_compiles(code: &str) -> CompiledGraph {
    let res = compile(code);
    let errors: Vec<_> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR)
        .collect();
    assert!(
        errors.is_empty(),
        "Compilation failed for code:\n{code}\nErrors: {errors:?}"
    );
    res.graph.expect("Expected compiled graph")
}

// =========================================================================
// 1. POLYRHYTHM ADVERSARIAL STRESS TESTS
// =========================================================================

#[test]
fn test_polyrhythm_3_in_2_beats() {
    // 3 notes over 8 sixteenth steps (2 beats) -> each step is 2.0 / 3.0 beats = 0.666667 beats
    let code = r"
        bpm: 120
        lead = Saw()
        #main 8bars {
            lead [[C3 D3 E3]:8]
        }
    ";
    let graph = assert_compiles(code);
    let note_events: Vec<_> = graph
        .events
        .iter()
        .filter(|e| e.event_type == EVENT_NOTE_ON)
        .collect();
    assert!(
        !note_events.is_empty(),
        "Should schedule note events for 3:2 polyrhythm"
    );

    let expected_step_dur = 2.0 / 3.0;
    assert!((note_events[0].time_in_beats - 0.0).abs() < 1e-4);
    assert!((note_events[1].time_in_beats - expected_step_dur).abs() < 1e-4);
    assert!((note_events[2].time_in_beats - 2.0 * expected_step_dur).abs() < 1e-4);

    let (left, right) = render_with_default_chain(code, 44100.0, 2.0);
    assert_audio_valid(&left, &right);
}

#[test]
fn test_polyrhythm_5_in_3_beats() {
    // 5 notes over 12 sixteenth steps (3 beats) -> each step is 3.0 / 5.0 = 0.6 beats
    let code = r"
        bpm: 120
        lead = Saw()
        #main 8bars {
            lead [[C3 D3 E3 F3 G3]:12]
        }
    ";
    let graph = assert_compiles(code);
    let note_events: Vec<_> = graph
        .events
        .iter()
        .filter(|e| e.event_type == EVENT_NOTE_ON)
        .collect();
    assert_ne!(note_events.len(), 0);

    let expected_step_dur = 3.0 / 5.0;
    assert!((note_events[0].time_in_beats - 0.0).abs() < 1e-4);
    assert!((note_events[1].time_in_beats - expected_step_dur).abs() < 1e-4);
    assert!((note_events[2].time_in_beats - 2.0 * expected_step_dur).abs() < 1e-4);
    assert!((note_events[3].time_in_beats - 3.0 * expected_step_dur).abs() < 1e-4);
    assert!((note_events[4].time_in_beats - 4.0 * expected_step_dur).abs() < 1e-4);

    let (left, right) = render_with_default_chain(code, 44100.0, 2.0);
    assert_audio_valid(&left, &right);
}

#[test]
fn test_polyrhythm_7_in_5_beats() {
    // 7 notes over 20 sixteenth steps (5 beats) -> each step is 5.0 / 7.0 = 0.7142857 beats
    let code = r"
        bpm: 120
        lead = Saw()
        #main 8bars {
            lead [[C3 D3 E3 F3 G3 A3 B3]:20]
        }
    ";
    let graph = assert_compiles(code);
    let note_events: Vec<_> = graph
        .events
        .iter()
        .filter(|e| e.event_type == EVENT_NOTE_ON)
        .collect();
    assert_ne!(note_events.len(), 0);

    let expected_step_dur = 5.0 / 7.0;
    for (i, ev) in note_events.iter().take(7).enumerate() {
        let expected_time = (i as f64) * expected_step_dur;
        assert!(
            (ev.time_in_beats - expected_time).abs() < 1e-4,
            "Step {i} expected time {expected_time}, got {}",
            ev.time_in_beats
        );
    }

    let (left, right) = render_with_default_chain(code, 44100.0, 2.0);
    assert_audio_valid(&left, &right);
}

#[test]
fn test_polyrhythms_in_odd_meters_and_drums() {
    let code_7_8 = r"
        bpm: 140
        meter: 7/8
        kick = Drum(#kick)
        lead = Saw()
        #odd 7beats {
            kick [[x x x]:14]
            lead [[C3 E3 G3 B3]:14]
        }
    ";
    let graph_7_8 = assert_compiles(code_7_8);
    assert_ne!(graph_7_8.events.len(), 0);
    let (left, right) = render_with_default_chain(code_7_8, 44100.0, 1.5);
    assert_audio_valid(&left, &right);

    let code_5_4 = r"
        bpm: 110
        meter: 5/4
        perc = Drum(#perc)
        #five 10beats {
            perc [[x x x x x x x]:20]
        }
    ";
    let graph_5_4 = assert_compiles(code_5_4);
    assert_ne!(graph_5_4.events.len(), 0);
    let (left, right) = render_with_default_chain(code_5_4, 44100.0, 1.5);
    assert_audio_valid(&left, &right);
}

#[test]
fn test_polyrhythm_edge_cases() {
    let code_single = r"
        bpm: 120
        lead = Saw()
        lead [C3:16]
    ";
    let graph_single = assert_compiles(code_single);
    assert_ne!(graph_single.events.len(), 0);

    let code_frac = r"
        bpm: 120
        lead = Saw()
        lead [[C3 D3]:2]
    ";
    let graph_frac = assert_compiles(code_frac);
    assert_ne!(graph_frac.events.len(), 0);
}

// =========================================================================
// 2. EUCLIDEAN PATTERNS & BJORKLUND ALGORITHM STRESS TESTS
// =========================================================================

#[test]
fn test_euclidean_oracle_differential_fuzz() {
    for steps in 1..=32 {
        for hits in 0..=steps {
            let rhythm = generate_euclidean_rhythm(hits, steps);
            assert_eq!(
                rhythm.len(),
                steps,
                "Length mismatch for euclid({hits}, {steps})"
            );
            let actual_hits = rhythm.iter().filter(|&&h| h).count();
            assert_eq!(
                actual_hits, hits,
                "Hit count mismatch for euclid({hits}, {steps})"
            );

            if hits == 0 {
                assert!(rhythm.iter().all(|&h| !h));
            } else if hits == steps {
                assert!(rhythm.iter().all(|&h| h));
            } else {
                assert!(
                    rhythm[0],
                    "Canonical Bjorklund should start with hit for euclid({hits}, {steps})"
                );
            }
        }
    }
}

#[test]
fn test_euclid_canonical_cases() {
    assert_eq!(generate_euclidean_rhythm(0, 8), vec![false; 8]);
    assert_eq!(generate_euclidean_rhythm(8, 8), vec![true; 8]);

    let e3_8 = generate_euclidean_rhythm(3, 8);
    assert_eq!(
        e3_8,
        vec![true, false, false, true, false, false, true, false]
    );

    let e5_8 = generate_euclidean_rhythm(5, 8);
    assert_eq!(
        e5_8,
        vec![true, false, true, false, true, true, false, true]
    );

    let e5_12 = generate_euclidean_rhythm(5, 12);
    assert_eq!(
        e5_12,
        vec![
            true, false, false, true, false, true, false, false, true, false, true, false
        ]
    );
}

#[test]
fn test_euclid_script_named_args_and_rotations() {
    let code_0_8 = r"
        bpm: 120
        kick = Drum(#kick)
        #a 2beats {
            kick [x(0, 8)]
        }
    ";
    let graph_0_8 = assert_compiles(code_0_8);
    assert!(
        !graph_0_8
            .events
            .iter()
            .any(|e| e.target_id.contains("kick")),
        "x(0, 8) should produce 0 hit events"
    );

    let code_8_8 = r"
        bpm: 120
        snare = Drum(#snare)
        #a 2beats {
            snare [x(8, 8)]
        }
    ";
    let graph_8_8 = assert_compiles(code_8_8);
    assert_eq!(
        graph_8_8
            .events
            .iter()
            .filter(|e| e.target_id.contains("snare"))
            .count(),
        8
    );

    let code_offset = r"
        bpm: 120
        hat = Drum(#hat_closed)
        #a 2beats {
            hat [x(3, 8, 4)]
        }
    ";
    let graph_offset = assert_compiles(code_offset);
    assert_eq!(
        graph_offset
            .events
            .iter()
            .filter(|e| e.target_id.contains("hat"))
            .count(),
        3
    );

    let code_rot = r"
        bpm: 130
        ride = Drum(#ride)
        #a 3beats {
            ride [x(5, 12, 2)]
        }
    ";
    let graph_rot = assert_compiles(code_rot);
    assert_eq!(
        graph_rot
            .events
            .iter()
            .filter(|e| e.target_id.contains("ride"))
            .count(),
        5
    );

    let (left, right) = render_with_default_chain(code_rot, 44100.0, 1.0);
    assert_audio_valid(&left, &right);
}

// =========================================================================
// 3. CONDITIONAL ITERATIONS STRESS TESTS
// =========================================================================

#[test]
fn test_matches_step_condition_oracle() {
    let total = 4;

    assert!(matches_step_condition("1st", 0, total));
    assert!(!matches_step_condition("1st", 1, total));
    assert!(!matches_step_condition("1st", 2, total));
    assert!(!matches_step_condition("1st", 3, total));

    assert!(!matches_step_condition("not_1st", 0, total));
    assert!(matches_step_condition("not_1st", 1, total));
    assert!(matches_step_condition("not_1st", 2, total));
    assert!(matches_step_condition("not_1st", 3, total));

    assert!(matches_step_condition("odd", 0, total));
    assert!(!matches_step_condition("odd", 1, total));
    assert!(matches_step_condition("odd", 2, total));
    assert!(!matches_step_condition("odd", 3, total));

    assert!(!matches_step_condition("even", 0, total));
    assert!(matches_step_condition("even", 1, total));
    assert!(!matches_step_condition("even", 2, total));
    assert!(matches_step_condition("even", 3, total));

    assert!(!matches_step_condition("2/4", 0, total));
    assert!(matches_step_condition("2/4", 1, total));
    assert!(!matches_step_condition("2/4", 2, total));
    assert!(!matches_step_condition("2/4", 3, total));

    assert!(!matches_step_condition("fill", 0, total));
    assert!(!matches_step_condition("fill", 1, total));
    assert!(!matches_step_condition("fill", 2, total));
    assert!(matches_step_condition("fill", 3, total));
}

#[test]
fn test_conditional_iterations_step_filtering_in_engine() {
    let code = r"
        bpm: 120
        lead = Saw()
        #test_sec 8bars {
            lead [C3?1st D3?not_1st E3?2of4 G3?fill]/2
        }
    ";
    let graph = assert_compiles(code);
    let events: Vec<_> = graph
        .events
        .iter()
        .filter(|e| e.event_type == EVENT_NOTE_ON)
        .collect();

    let rep0_count = events.iter().filter(|e| e.time_in_beats < 8.0).count();
    let rep1_count = events
        .iter()
        .filter(|e| e.time_in_beats >= 8.0 && e.time_in_beats < 16.0)
        .count();
    let rep2_count = events
        .iter()
        .filter(|e| e.time_in_beats >= 16.0 && e.time_in_beats < 24.0)
        .count();
    let rep3_count = events
        .iter()
        .filter(|e| e.time_in_beats >= 24.0 && e.time_in_beats < 32.0)
        .count();

    assert_eq!(rep0_count, 1, "Rep 0 should have 1 event (?1st)");
    assert_eq!(
        rep1_count, 2,
        "Rep 1 should have 2 events (?not_1st and ?2of4)"
    );
    assert_eq!(rep2_count, 1, "Rep 2 should have 1 event (?not_1st)");
    assert_eq!(
        rep3_count, 2,
        "Rep 3 should have 2 events (?not_1st and ?fill)"
    );

    let (left, right) = render_with_default_chain(code, 44100.0, 2.0);
    assert_audio_valid(&left, &right);
}

// =========================================================================
// 4. PIPELINE CHAINING & PRESET TOPOLOGY STRESS TESTS
// =========================================================================

#[test]
fn test_complex_dsp_pipeline_chaining_topology() {
    let code = r"
        bpm: 124
        preset RichRhodes = Saw(voices: 8, cutoff: 3.2khz).chorus(0.6hz).reverb(0.25).lpf(2khz, type: #ladder)
        keys = RichRhodes()
        keys [C4 E4 G4 B4]/2
    ";
    let graph = assert_compiles(code);

    let synth_node = graph
        .nodes
        .values()
        .find(|n| is_synth_node(n))
        .expect("PolySynth node must exist");
    let chorus_node = graph
        .nodes
        .values()
        .find(|n| n.module_type == "Chorus")
        .expect("Chorus node must exist");
    let reverb_node = graph
        .nodes
        .values()
        .find(|n| n.module_type == "Reverb")
        .expect("Reverb node must exist");
    let filter_node = graph
        .nodes
        .values()
        .find(|n| n.module_type == "LadderFilter")
        .expect("LadderFilter node must exist");

    let chorus_rate = chorus_node
        .params
        .get("rate")
        .and_then(|v| v.as_f64())
        .expect("Chorus rate param");
    assert!((chorus_rate - 0.6).abs() < 1e-4);

    let reverb_mix = reverb_node
        .params
        .get("mix")
        .and_then(|v| v.as_f64())
        .expect("Reverb mix param");
    assert!((reverb_mix - 0.25).abs() < 1e-4);

    let filter_cut = filter_node
        .params
        .get("cutoff")
        .and_then(|v| v.as_f64())
        .expect("Filter cutoff param");
    assert!((filter_cut - 2000.0).abs() < 1e-2);

    assert!(
        graph.connections.iter().any(|c| {
            c.source_id == synth_node.id && c.target_id == chorus_node.id && !c.is_modulation
        }),
        "Synth should connect to Chorus"
    );
    assert!(
        graph.connections.iter().any(|c| {
            c.source_id == chorus_node.id && c.target_id == reverb_node.id && !c.is_modulation
        }),
        "Chorus should connect to Reverb"
    );
    assert!(
        graph.connections.iter().any(|c| {
            c.source_id == reverb_node.id && c.target_id == filter_node.id && !c.is_modulation
        }),
        "Reverb should connect to Filter"
    );

    let (left, right) = render_with_default_chain(code, 44100.0, 1.5);
    assert_audio_valid(&left, &right);
}

// =========================================================================
// 5. LSP AUTOCOMPLETION CORNER CASE STRESS TESTS
// =========================================================================

#[test]
fn test_lsp_edge_cases_and_corner_inputs() {
    let empty_completions = get_completions_at("", 1, 0);
    assert_ne!(empty_completions.len(), 0);

    let col_overflow = get_completions_at("bpm: ", 1, 10);
    assert_ne!(col_overflow.len(), 0);

    let line_overflow = get_completions_at("bpm: 120", 999, 0);
    assert_ne!(line_overflow.len(), 0);

    let bracket_completions = get_completions_at("lead [[", 1, 7);
    assert!(
        bracket_completions
            .iter()
            .any(|c| c.label == "x" || c.label.contains('C'))
    );

    let unknown_receiver = get_completions_at("unknown_thing.", 1, 14);
    assert_ne!(unknown_receiver.len(), 0);

    let hash_at_start = get_completions_at("#", 1, 1);
    assert!(hash_at_start.iter().any(|c| c.label == "#techno"));
    assert!(hash_at_start.iter().any(|c| c.label == "#phrygian"));

    let at_at_start = get_completions_at("@", 1, 1);
    assert!(
        at_at_start
            .iter()
            .any(|c| c.label == "@1" || c.label == "@0.8")
    );

    let colon_at_start = get_completions_at(":", 1, 1);
    assert_ne!(colon_at_start.len(), 0);

    let poly_at_start = get_completions_at("%", 1, 1);
    assert_ne!(poly_at_start.len(), 0);

    let hira_source = r#"root: A2
scale: #hirajoshi
lead ["#;
    let hira_completions = get_completions_at(hira_source, 3, 6);
    assert!(
        hira_completions.iter().any(|c| c.label.contains('A')),
        "Should generate scale notes for #hirajoshi"
    );
}

// =========================================================================
// 6. REAL AUDIO OUTPUT INTEGRATION VERIFICATION
// =========================================================================

#[test]
fn test_complete_m_lang_std_audio_composition() {
    let composition = r"
        bpm: 135
        meter: 4/4
        root: F#1
        scale: #phrygian

        preset RhodesLead = Saw(voices: 8, cutoff: 2.8khz).chorus(0.5hz).reverb(0.20)
        keys = RhodesLead()
        kick = Drum(#kick).tape(0.2)
        hat = Drum(#hat_closed)
        sub = Sine(cutoff: 200hz)

        #drop 8bars {
            kick [x _ x _  x _ x _]/8
            hat [x(5, 8, 2)]/8
            keys [[F#2 A2 C#3 E3 G3]:12]
            sub [F#1?1st F#1?not_1st F#1?2of4 F#1?fill]/4
        }
    ";

    let graph = assert_compiles(composition);
    assert!(graph.nodes.len() >= 4);
    assert!(graph.events.len() >= 20);

    let (left, right) = render_with_default_chain(composition, 44100.0, 3.0);
    assert_audio_valid(&left, &right);

    let rms: f32 = (left.iter().map(|&s| s * s).sum::<f32>() / left.len() as f32).sqrt();
    let max_peak: f32 = left.iter().copied().fold(0.0f32, |m, s| m.max(s.abs()));

    assert!(
        rms > 0.005,
        "Audio RMS level should be strong and audible, got {rms}"
    );
    assert!(
        max_peak > 0.05 && max_peak <= 1.5,
        "Audio peak should be healthy without massive clipping blowup, got {max_peak}"
    );
}

fn is_synth_node(node: &AudioNodeConfig) -> bool {
    let m = node.module_type.to_ascii_lowercase();
    m.contains("synth")
        || m.contains("poly")
        || m.contains("saw")
        || m.contains("sine")
        || m.contains("triangle")
}

fn assert_audio_valid(left: &[f32], right: &[f32]) {
    assert!(!left.is_empty(), "Left audio buffer must not be empty");
    assert_eq!(
        left.len(),
        right.len(),
        "Stereo channel buffers must have equal length"
    );

    for (i, (&l, &r)) in left.iter().zip(right.iter()).enumerate() {
        assert!(!l.is_nan(), "Left channel NaN detected at sample {i}");
        assert!(!l.is_infinite(), "Left channel Inf detected at sample {i}");
        assert!(!r.is_nan(), "Right channel NaN detected at sample {i}");
        assert!(!r.is_infinite(), "Right channel Inf detected at sample {i}");
        assert!(l.abs() < 10.0, "Left sample {i} exceeded safe limits: {l}");
        assert!(r.abs() < 10.0, "Right sample {i} exceeded safe limits: {r}");
    }

    let max_amp = left
        .iter()
        .zip(right.iter())
        .fold(0.0f32, |acc, (&l, &r)| acc.max(l.abs()).max(r.abs()));
    assert!(
        max_amp > 0.0001,
        "Audio is completely silent (max amplitude = {max_amp})"
    );
}
