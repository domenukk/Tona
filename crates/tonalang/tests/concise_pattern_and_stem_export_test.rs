//! Integration tests for `ML.21`:
//! 1. Multi-pattern variable splicing (`[a1  a1  a3  a4a]` and `[theme_a_lo  (theme_a_lo + 1octave)]`),
//! 2. Array-level `@vel` and `(gate:, cutoff:)` propagation across pattern arrays,
//! 3. `stem_export` generator classification, isolated track rendering (`--solo` / `--export-melody`),
//!    and bar-by-bar 16th-step symbolic melody transcription.

use tonalang::{
    compile,
    runtime::AudioRuntime,
    stem_export::{
        StemCategory, build_isolated_track_graph, classify_generator_tracks,
        extract_symbolic_melody_report, format_symbolic_melody_text,
    },
    types::constants::{EVENT_NOTE_ON, PARAM_DURATION_BEATS, PARAM_NOTE, PARAM_VELOCITY},
};

const SAMPLE_RATE: f32 = 44_100.0;

fn rms_dbfs(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return -120.0;
    }
    let sum_sq: f64 = samples.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
    let rms = (sum_sq / (samples.len() as f64)).sqrt();
    if rms <= 1e-9 {
        -120.0
    } else {
        (20.0 * rms.log10()) as f32
    }
}

#[test]
fn test_multi_pattern_variable_splicing_concatenates_bars_instead_of_subdividing() {
    let source = r#"
bpm: 132
root: B2
scale: #minor

lead = PolySynth(waveform: #saw, cutoff: 2.4khz, gain: 0.7)

a1  = [B4 _ A4 _  B4 _ F#4 _  D4 _ F#4 _  B3 _ _ _]
a3  = [B4 _ C#5 _  D5 _ C#5 _  D5 _ B4 _  C#5 _ A4 _]
a4a = [B4 _ A4 _  G4 _ F#4 _  _ _ _ _  _ _ _ _]

theme_a_lo = [a1  a1  a3  a4a]
theme_a_8bars = [theme_a_lo  (theme_a_lo + 1octave)]

#verse 8bars {
    lead [theme_a_8bars]
}
"#;

    let res = compile(source);
    let errors: Vec<_> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity == "error")
        .collect();
    assert!(
        errors.is_empty(),
        "Expected 0 compile errors, got: {errors:?}"
    );

    let graph = res.graph.expect("Expected compiled graph");
    let mut lead_events: Vec<_> = graph
        .events
        .iter()
        .filter(|e| e.target_id == "lead" && e.event_type == EVENT_NOTE_ON)
        .collect();
    lead_events.sort_by(|a, b| a.time_in_beats.partial_cmp(&b.time_in_beats).unwrap());

    // a1 has 7 notes, a1 has 7 notes, a3 has 8 notes, a4a has 4 notes = 26 notes per 4 bars (16.0 beats).
    // Across 8 bars (theme_a_lo followed by theme_a_lo + 1octave), total = 52 notes.
    assert_eq!(
        lead_events.len(),
        52,
        "Expected 52 note_on events across 8 bars (26 in low octave + 26 in high octave)"
    );

    // First 3 notes of bar 1 must be at beats 0.0, 0.5, 1.0 (NOT crammed into 0.0..0.25!).
    assert!(
        (lead_events[0].time_in_beats - 0.0).abs() < 1e-6,
        "First note should start at beat 0.0, got {}",
        lead_events[0].time_in_beats
    );
    assert!(
        (lead_events[1].time_in_beats - 0.5).abs() < 1e-6,
        "Second note should start at beat 0.5, got {}",
        lead_events[1].time_in_beats
    );
    assert!(
        (lead_events[2].time_in_beats - 1.0).abs() < 1e-6,
        "Third note should start at beat 1.0, got {}",
        lead_events[2].time_in_beats
    );

    // Second half (theme_a_lo + 1octave) starts at beat 16.0 (bar 5) and is transposed +12 semitones.
    let first_half_b4 = lead_events[0].params[PARAM_NOTE].as_f64().unwrap();
    let second_half_b5 = lead_events[26].params[PARAM_NOTE].as_f64().unwrap();
    assert!(
        (lead_events[26].time_in_beats - 16.0).abs() < 1e-6,
        "Second 4-bar phrase must start at beat 16.0, got {}",
        lead_events[26].time_in_beats
    );
    assert!(
        (first_half_b4 - 71.0).abs() < 1e-6,
        "Expected B4 (MIDI 71.0) at beat 0.0, got {first_half_b4}"
    );
    assert!(
        (second_half_b5 - 83.0).abs() < 1e-6,
        "Expected B5 (MIDI 83.0 = 71 + 12) at beat 16.0, got {second_half_b5}"
    );
}

#[test]
fn test_array_level_velocity_and_gate_locks_propagate_across_spliced_patterns() {
    let source = r#"
bpm: 120
root: B2
scale: #minor

lead = PolySynth(waveform: #saw, cutoff: 2.2khz, gain: 0.7)

a1 = [B4 _ A4 _  B4 _ F#4 _  D4 _ F#4 _  B3 _ _ _]

#main 2bars {
    lead [a1@0.70  (a1 + 1octave)@0.95]@0.80.gate(0.50)
}
"#;

    let res = compile(source);
    let errors: Vec<_> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity == "error")
        .collect();
    assert!(
        errors.is_empty(),
        "Expected 0 compile errors, got: {errors:?}"
    );

    let graph = res.graph.expect("Expected compiled graph");
    let mut lead_events: Vec<_> = graph
        .events
        .iter()
        .filter(|e| e.target_id == "lead" && e.event_type == EVENT_NOTE_ON)
        .collect();
    lead_events.sort_by(|a, b| a.time_in_beats.partial_cmp(&b.time_in_beats).unwrap());

    assert_eq!(
        lead_events.len(),
        14,
        "Expected 14 notes across 2 bars (7 + 7)"
    );

    let outer_vel = 0.80;
    for (idx, ev) in lead_events.iter().enumerate() {
        let vel = ev.params[PARAM_VELOCITY].as_f64().unwrap();
        let dur = ev.params[PARAM_DURATION_BEATS].as_f64().unwrap();
        assert!(
            (dur - 0.125).abs() < 1e-5,
            "Step {idx}: expected duration 0.25 * 0.50 = 0.125 beats, got {dur}"
        );
        if idx < 7 {
            let expected_vel = 0.70 * outer_vel;
            assert!(
                (vel - expected_vel).abs() < 1e-4,
                "Bar 1 note {idx}: expected velocity {expected_vel:.4}, got {vel:.4}"
            );
            assert!(
                ev.time_in_beats < 4.0,
                "Bar 1 note {idx} should be in 0.0..4.0, got {}",
                ev.time_in_beats
            );
        } else {
            let expected_vel = 0.95 * outer_vel;
            assert!(
                (vel - expected_vel).abs() < 1e-4,
                "Bar 2 note {idx}: expected velocity {expected_vel:.4}, got {vel:.4}"
            );
            assert!(
                ev.time_in_beats >= 4.0 && ev.time_in_beats < 8.0,
                "Bar 2 note {idx} should be in 4.0..8.0, got {}",
                ev.time_in_beats
            );
            let bar1_midi = lead_events[idx - 7].params[PARAM_NOTE].as_f64().unwrap();
            let bar2_midi = ev.params[PARAM_NOTE].as_f64().unwrap();
            assert!(
                (bar2_midi - (bar1_midi + 12.0)).abs() < 1e-5,
                "Bar 2 note {idx} should be +12 semitones above bar 1 ({bar1_midi} -> {bar2_midi})"
            );
        }
    }
}

#[test]
fn test_lens_pattern_vars_expands_concatenated_multi_variable_patterns() {
    let source = r#"
a1 = [B4 _ A4 _]
a2 = [D5 _ C#5 _]
phrase = [a1  (a2 + 12semitones)]
"#;
    let tokens = tonalang::lexer::Lexer::new(source)
        .tokenize()
        .expect("Tokenize succeeded");
    let vars = tonalang::lens::pattern_vars::collect_pattern_var_ranges(&tokens);
    let &(p_l, p_r) = vars.get("phrase").expect("phrase var range");
    let expanded = tonalang::lens::pattern_vars::expand_pattern_var_tokens(
        &tokens,
        &tokens[p_l + 1..p_r],
        &vars,
    );
    assert_eq!(expanded.len(), 8);
    assert_eq!(expanded[0].0.value.as_str(), "B4");
    assert_eq!(expanded[0].1, 0);
    assert_eq!(expanded[4].0.value.as_str(), "D5");
    assert_eq!(expanded[4].1, 12);

    let full_source = r#"
bpm: 132
root: B2
scale: #minor

kick = Drum(#kick, punch: 0.9, gain: 0.85)
lead = PolySynth(waveform: #saw, cutoff: 2.4khz, gain: 0.7)

k1 = [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
k2 = [X _ _ X  _ _ X _  X _ _ _  X _ X _]
a1 = [B4 _ A4 _  B4 _ F#4 _  D4 _ F#4 _  B3 _ _ _]

#main 2bars {
    kick [k1  k2]
    lead [a1  (a1 + 12semitones)]
}
"#;
    let lens = tonalang::lens::extract_document_lens(full_source);
    assert_eq!(
        lens.melodic_sequences.len(),
        1,
        "Expected 1 melodic sequence in lens for lead [a1  (a1 + 12semitones)]"
    );
    let mel_seq = &lens.melodic_sequences[0];
    assert_eq!(mel_seq.instrument_id, "lead");
    assert_eq!(
        mel_seq.steps.len(),
        32,
        "Expected 32 PianoRollSteps from [a1  (a1 + 12semitones)]"
    );
    assert_eq!(mel_seq.steps[0].pitches[0].midi, 71);
    assert_eq!(mel_seq.steps[16].pitches[0].midi, 83);

    assert_eq!(
        lens.drum_patterns.len(),
        1,
        "Expected 1 drum pattern in lens for kick [k1  k2]"
    );
    let drum_pat = &lens.drum_patterns[0];
    assert_eq!(drum_pat.instrument_id, "kick");
    assert_eq!(
        drum_pat.cells.len(),
        32,
        "Expected 32 DrumStepCells from kick [k1  k2]"
    );
}

#[test]
fn test_stem_classification_solo_isolation_and_symbolic_melody_transcription() {
    let source = r#"
bpm: 120
root: B2
scale: #minor

kick = Drum(#kick, punch: 0.9, gain: 0.85)
bass = PolySynth(waveform: #saw, cutoff: 320hz, gain: 0.75)
pad = PolySynth(waveform: #strings, attack: 80ms, release: 400ms, cutoff: 1.8khz, gain: 0.45)
vcs3_wind = Noise(#pink, gain: 0.25)
crystal_arp = PolySynth(waveform: #saw, attack: 2ms, decay: 120ms, sustain: 0.08, release: 50ms, cutoff: 3.2khz, gain: 0.55)
lead = PolySynth(waveform: #pulse, attack: 3ms, decay: 140ms, sustain: 0.10, release: 50ms, cutoff: 2.8khz, gain: 0.85)

a1 = [B4 _ A4 _  B4 _ F#4 _  D4 _ F#4 _  B3 _ _ _]

#bar1 1bar {
    kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    bass [B1 _ B2 _  F#2 _ B1 _  B1 _ B2 _  F#2 _ B1 _]
    pad [<B3 D4 F#4>:1bar]
    crystal_arp [B3 D4 F#4 B4  B3 D4 F#4 B4  B3 D4 F#4 B4  B3 D4 F#4 B4]
    lead [a1]
}

#bar2 1bar {
    kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    bass [B1 _ B2 _  F#2 _ B1 _  B1 _ B2 _  F#2 _ B1 _]
    pad [<B3 D4 F#4>:1bar]
    crystal_arp [B3 D4 F#4 B4  B3 D4 F#4 B4  B3 D4 F#4 B4  B3 D4 F#4 B4]
    lead [_:1bar]
}
"#;

    let res = compile(source);
    let errors: Vec<_> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity == "error")
        .collect();
    assert!(
        errors.is_empty(),
        "Expected 0 compile errors, got: {errors:?}"
    );
    let graph = res.graph.expect("Expected compiled graph");

    // 1. Verify generator track classification
    let descriptors = classify_generator_tracks(&graph);
    let find_cat = |name: &str| -> StemCategory {
        descriptors
            .iter()
            .find(|d| d.track_id == name)
            .unwrap_or_else(|| panic!("Missing descriptor for {name}"))
            .category
    };
    assert_eq!(find_cat("kick"), StemCategory::Drums);
    assert_eq!(find_cat("bass"), StemCategory::Bass);
    assert_eq!(find_cat("pad"), StemCategory::Pads);
    assert_eq!(find_cat("vcs3_wind"), StemCategory::Pads);
    assert_eq!(find_cat("crystal_arp"), StemCategory::Melody);
    assert_eq!(find_cat("lead"), StemCategory::Melody);

    // 2. Verify symbolic melody transcription isolates primary `lead` and excludes background `crystal_arp`
    let melody_report = extract_symbolic_melody_report(&graph, None);
    assert_eq!(melody_report.total_bars, 2);
    assert_eq!(melody_report.tracks.len(), 1);
    let lead_score = &melody_report.tracks[0];
    assert_eq!(lead_score.track_id, "lead");
    assert_eq!(lead_score.total_notes, 7);
    assert_eq!(lead_score.min_note, "B3");
    assert_eq!(lead_score.max_note, "B4");
    assert_eq!(
        lead_score.bars[0].formatted_grid,
        "B4 _ A4 _  B4 _ F#4 _  D4 _ F#4 _  B3 _ _ _"
    );
    assert_eq!(
        lead_score.bars[1].formatted_grid,
        "_ _ _ _  _ _ _ _  _ _ _ _  _ _ _ _"
    );
    let formatted_text = format_symbolic_melody_text(&melody_report);
    assert!(formatted_text.contains("B4 _ A4 _  B4 _ F#4 _  D4 _ F#4 _  B3 _ _ _"));

    // 3. Verify isolated melody graph renders audible melody in bar 1 and silence in bar 2
    //    even though kick, bass, pad, and continuous vcs3_wind Noise are active in bar 2!
    let solo_lead_graph = build_isolated_track_graph(&graph, &["lead".to_string()]);
    let mut runtime = AudioRuntime::new(SAMPLE_RATE);
    runtime.load_graph(solo_lead_graph, false);

    // At 120 BPM, 1 beat = 0.5s, 1 bar (4 beats) = 2.0s, 2 bars (8 beats) = 4.0s.
    let (left, right) = runtime.render_offline_window(0.0, 8.0, 0.0);
    let bar1_frames = (1.6 * SAMPLE_RATE) as usize;
    let bar2_start_frame = (2.2 * SAMPLE_RATE) as usize;
    let bar2_end_frame = (3.9 * SAMPLE_RATE) as usize;

    let bar1_mono: Vec<f32> = left[..bar1_frames]
        .iter()
        .zip(&right[..bar1_frames])
        .map(|(l, r)| 0.5 * (l + r))
        .collect();
    let bar2_mono: Vec<f32> = left[bar2_start_frame..bar2_end_frame]
        .iter()
        .zip(&right[bar2_start_frame..bar2_end_frame])
        .map(|(l, r)| 0.5 * (l + r))
        .collect();

    let bar1_rms = rms_dbfs(&bar1_mono);
    let bar2_rms = rms_dbfs(&bar2_mono);
    assert!(
        bar1_rms > -35.0,
        "Isolated lead in bar 1 must be clearly audible (> -35 dBFS), got {bar1_rms:.2} dBFS"
    );
    assert!(
        bar2_rms < -80.0,
        "Isolated lead in bar 2 (melody rest while drums/bass/pad/noise play in full mix) must be silent (< -80 dBFS), got {bar2_rms:.2} dBFS"
    );
}
