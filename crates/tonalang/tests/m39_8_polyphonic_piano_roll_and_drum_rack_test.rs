//! M39.8 Gate R Integration Tests:
//! True Polyphonic Piano Roll, Triplet Grids, Off-Grid Nudge, Melodic Ratchets,
//! Overdub/Replace/Unquantized MIDI Recording, >2-Bar Drum Patterns (4/8 Bars),
//! Multi-Pad `DrumRack` Per-Pad Sample Binding & Choke Groups, Drum Flams,
//! and Per-Pattern `.swing(...)` / `groove: #tag`.

use tonalang::{
    compile,
    formatter::format_script,
    lens::{
        drums::{
            DrumStepState, bind_drum_rack_pad_sample, extract_drum_patterns, extract_drum_racks,
            set_drum_groove_template, set_drum_pattern_bars, set_drum_pattern_swing,
            set_drum_rack_pad_param, set_drum_step_cell, set_drum_step_flam,
        },
        extract_document_lens,
        piano_roll::{
            MidiRecordMode, PianoRollNoteEdit, PolyphonicNoteFieldUpdate, RecordedMidiNote,
            extract_melodic_sequences, extract_script_root_and_scale, record_polyphonic_midi_notes,
            remove_polyphonic_note, set_melodic_grid_division, set_step_melodic_ratchet,
            set_step_micro_timing_nudge, update_polyphonic_note_fields, upsert_polyphonic_note,
        },
    },
    lexer::Lexer,
    runtime::AudioRuntime,
    types::{
        CompiledGraph,
        constants::{EVENT_NOTE_OFF, EVENT_NOTE_ON, PARAM_DURATION_BEATS, PARAM_VELOCITY},
    },
};

const TEST_SR: f32 = 48_000.0;

fn compile_and_assert_clean(source: &str, context: &str) -> CompiledGraph {
    let res = compile(source);
    let errors: Vec<String> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity == "error")
        .map(|d| format!("L{}:C{} {}", d.line, d.column, d.message))
        .collect();
    assert!(
        errors.is_empty(),
        "{context}: expected 0 compiler errors, got {errors:?}\n--- SOURCE ---\n{source}"
    );
    res.graph
        .unwrap_or_else(|| panic!("{context}: expected compiled graph"))
}

fn render_graph_stereo(graph: CompiledGraph, duration_secs: f32) -> (Vec<f32>, Vec<f32>) {
    let frames = ((duration_secs * TEST_SR).round() as usize).max(256);
    let mut rt = AudioRuntime::new(TEST_SR);
    rt.load_graph(graph, false);
    rt.play();
    let mut left = vec![0.0_f32; frames];
    let mut right = vec![0.0_f32; frames];
    let mut offset = 0usize;
    while offset < frames {
        let chunk = (frames - offset).min(128);
        rt.process(
            &mut left[offset..offset + chunk],
            &mut right[offset..offset + chunk],
        );
        offset += chunk;
    }
    (left, right)
}

fn rms(buf: &[f32]) -> f32 {
    if buf.is_empty() {
        return 0.0;
    }
    (buf.iter().map(|s| s * s).sum::<f32>() / buf.len() as f32).sqrt()
}

fn goertzel_power(buf: &[f32], sr: f32, freq_hz: f64) -> f64 {
    let coeff = 2.0 * (core::f64::consts::TAU * freq_hz / f64::from(sr)).cos();
    let (mut s1, mut s2) = (0.0_f64, 0.0_f64);
    for &x in buf {
        let s0 = f64::from(x) + coeff * s1 - s2;
        s2 = s1;
        s1 = s0;
    }
    let power = s1 * s1 + s2 * s2 - coeff * s1 * s2;
    power / (buf.len().max(1) as f64).powi(2)
}

fn event_midi(ev: &tonalang::types::ScheduledEvent) -> Option<u8> {
    if let Some(m) = ev.params.get("midi").and_then(serde_json::Value::as_f64) {
        return Some(m.round().clamp(0.0, 127.0) as u8);
    }
    if let Some(note_str) = ev.params.get("note").and_then(serde_json::Value::as_str) {
        return tonalang::theory::parse_note(note_str)
            .map(|n| n.midi.round().clamp(0.0, 127.0) as u8);
    }
    ev.params
        .get("note")
        .and_then(serde_json::Value::as_f64)
        .map(|m| m.round().clamp(0.0, 127.0) as u8)
}

fn assert_compiles_cleanly(source: &str, context: &str) {
    let _graph = compile_and_assert_clean(source, context);
}

#[test]
fn polyphonic_overlapping_notes_hold_independent_lengths_and_velocities_without_clobber() {
    let base = "bpm: 120\nroot: C3\nscale: #minor\n\nlead = PolySynth(waveform: #saw)\n\n#main 2bars {\n    lead [C4:4@0.9 _ _ _  _ _ _ _]\n}\n";
    assert_compiles_cleanly(base, "base");

    // Upsert sibling E4 on step 0 with independent duration (2 steps) and velocity (0.52)
    let after_add = upsert_polyphonic_note(
        base,
        0,
        0,
        PianoRollNoteEdit {
            note_name: "E4".to_string(),
            velocity: Some(0.52),
            duration_steps: Some(2.0),
            ratchet: None,
            nudge_beats: None,
            param_locks: None,
        },
    )
    .expect("upsert_polyphonic_note E4");
    assert_compiles_cleanly(&after_add.new_source, "after adding polyphonic E4");
    assert!(
        after_add.new_source.contains("<C4:4@0.9 E4:2@0.52>"),
        "expected independent cluster modifiers, got:\n{}",
        after_add.new_source
    );

    // Edit ONLY E4's duration -> 3 steps and velocity -> 0.65; C4 MUST keep :4@0.9!
    let after_edit = update_polyphonic_note_fields(
        &after_add.new_source,
        0,
        0,
        64, // E4
        PolyphonicNoteFieldUpdate {
            velocity: Some(0.65),
            duration_steps: Some(3.0),
            ratchet: None,
            nudge_beats: None,
        },
    )
    .expect("update_polyphonic_note_fields E4");
    let edit_graph = compile_and_assert_clean(&after_edit.new_source, "after editing E4 only");

    // Gate S: verify compiled AudioGraph::events carry DISTINCT velocities and durations for C4 & E4!
    let lead_ons: Vec<_> = edit_graph
        .events
        .iter()
        .filter(|e| {
            e.target_id == "lead" && e.event_type == EVENT_NOTE_ON && e.time_in_beats < 0.05
        })
        .collect();
    let c4_on = lead_ons
        .iter()
        .find(|e| event_midi(e) == Some(60))
        .expect("compiled C4 note_on event");
    let e4_on = lead_ons
        .iter()
        .find(|e| event_midi(e) == Some(64))
        .expect("compiled E4 note_on event");
    let c4_vel = c4_on
        .params
        .get(PARAM_VELOCITY)
        .and_then(serde_json::Value::as_f64)
        .expect("C4 velocity");
    let e4_vel = e4_on
        .params
        .get(PARAM_VELOCITY)
        .and_then(serde_json::Value::as_f64)
        .expect("E4 velocity");
    assert!(
        (c4_vel - 0.9).abs() < 0.05 && (e4_vel - 0.65).abs() < 0.05,
        "Expected distinct compiled velocities (C4=0.9, E4=0.65), got C4={c4_vel}, E4={e4_vel}"
    );
    let c4_dur = c4_on
        .params
        .get(PARAM_DURATION_BEATS)
        .and_then(serde_json::Value::as_f64)
        .unwrap_or_else(|| {
            edit_graph
                .events
                .iter()
                .find(|e| {
                    e.target_id == "lead"
                        && e.event_type == EVENT_NOTE_OFF
                        && event_midi(e) == Some(60)
                })
                .map_or(0.0, |e| e.time_in_beats)
        });
    let e4_dur = e4_on
        .params
        .get(PARAM_DURATION_BEATS)
        .and_then(serde_json::Value::as_f64)
        .unwrap_or_else(|| {
            edit_graph
                .events
                .iter()
                .find(|e| {
                    e.target_id == "lead"
                        && e.event_type == EVENT_NOTE_OFF
                        && event_midi(e) == Some(64)
                })
                .map_or(0.0, |e| e.time_in_beats)
        });
    assert!(
        c4_dur > e4_dur + 0.15,
        "Compiled C4 (:4 = 1.0 beat) must be longer than overlapping sibling E4 (:3 = 0.75 beat), got c4={c4_dur}, e4={e4_dur}"
    );

    // Gate S: Render actual stereo PCM for overlapping <C4:4@0.9 E4:2@0.52> and verify BOTH pitches sound
    // during overlap AND E4 decays earlier while C4 sustains!
    let pcm_script = "bpm: 120\nautomix: off\nlead = PolySynth(waveform: #sine, attack: 0.005, release: 0.015, sustain: 1.0)\n#main 1bar {\n    lead [<C4:4@0.9 E4:2@0.65> _ _ _  _ _ _ _  _ _ _ _  _ _ _ _]\n}\n";
    let pcm_graph = compile_and_assert_clean(pcm_script, "polyphonic PCM overlap");
    let (pcm_l, _pcm_r) = render_graph_stereo(pcm_graph, 0.7);
    assert!(
        rms(&pcm_l[1000..10_000]) > 0.02,
        "Polyphonic chord must render audible stereo PCM"
    );
    // Overlap window: 0.05s..0.20s (beats 0.10..0.40) -> BOTH C4 (261.63 Hz) and E4 (329.63 Hz) audible
    let overlap_win = &pcm_l[2_400..9_600];
    let p_c4_early = goertzel_power(overlap_win, TEST_SR, 261.63);
    let p_e4_early = goertzel_power(overlap_win, TEST_SR, 329.63);
    assert!(
        p_c4_early > 1.0e-4 && p_e4_early > 1.0e-4,
        "Both overlapping polyphonic notes must sound together: C4={p_c4_early}, E4={p_e4_early}"
    );
    // Sustain-only window: 0.32s..0.46s (beats 0.64..0.92, AFTER E4:2 ended at 0.50 beats!) -> C4 sustains, E4 decayed!
    let sustain_win = &pcm_l[15_360..22_080];
    let p_c4_late = goertzel_power(sustain_win, TEST_SR, 261.63);
    let p_e4_late = goertzel_power(sustain_win, TEST_SR, 329.63);
    assert!(
        p_c4_late > 1.0e-4 && p_e4_late < p_e4_early * 0.15,
        "Shorter E4 (:2) must decay while longer sibling C4 (:4) sustains: C4_late={p_c4_late}, E4_late={p_e4_late}, E4_early={p_e4_early}"
    );

    let tokens = Lexer::new(&after_edit.new_source).tokenize().expect("lex");
    let (root, scale) = extract_script_root_and_scale(&tokens);
    let seqs = extract_melodic_sequences(&after_edit.new_source, &tokens, &root, &scale);
    let step0 = &seqs[0].steps[0];
    assert_eq!(step0.pitches.len(), 2);
    let c4 = step0.pitches.iter().find(|p| p.midi == 60).expect("C4");
    let e4 = step0.pitches.iter().find(|p| p.midi == 64).expect("E4");
    assert!((c4.effective_duration(step0.duration_steps) - 4.0).abs() < 0.01);
    assert!((c4.effective_velocity(step0.velocity) - 0.9).abs() < 0.02);
    assert!((e4.effective_duration(step0.duration_steps) - 3.0).abs() < 0.01);
    assert!((e4.effective_velocity(step0.velocity) - 0.65).abs() < 0.02);

    // Removing E4 leaves C4 completely intact with its original :4@0.9
    let after_rm = remove_polyphonic_note(&after_edit.new_source, 0, 0, 64).expect("remove E4");
    assert_compiles_cleanly(&after_rm.new_source, "after removing E4");
    assert!(after_rm.new_source.contains("C4:4@0.9"));
    assert!(!after_rm.new_source.contains("E4"));

    // Parallel voice expression `([...] | [...])` also extracts cleanly into unified polyphonic lens
    let parallel_src = "bpm: 120\nlead = PolySynth()\n#main 1bar {\n    lead ([C4:4@0.9 _ _ _] | [E4:2@0.5 _ G4:2@0.75 _])\n}\n";
    assert_compiles_cleanly(parallel_src, "parallel voices");
    let p_toks = Lexer::new(parallel_src).tokenize().expect("lex parallel");
    let p_seqs = extract_melodic_sequences(parallel_src, &p_toks, "C3", "minor");
    assert_eq!(p_seqs.len(), 1);
    assert_eq!(p_seqs[0].steps[0].pitches.len(), 2);
    assert_eq!(p_seqs[0].steps[2].pitches.len(), 1);
    assert_eq!(p_seqs[0].steps[2].pitches[0].midi, 67);
}

#[test]
fn triplet_grids_micro_timing_nudge_and_melodic_ratchets_compile_and_roundtrip() {
    let base = "bpm: 120\nroot: C3\nscale: #minor\n\nlead = PolySynth(waveform: #saw)\n\n#main 1bar {\n    lead [C4 _ E4 _  G4 _ B4 _  C5 _ B4 _  G4 _ E4 _]\n}\n";

    // 1. Switch to 1/8T triplet grid (/8t -> step_duration_beats = 1/3)
    let trip8 = set_melodic_grid_division(base, 0, "1/8T").expect("set 1/8T");
    assert!(
        trip8.new_source.contains("]/8t"),
        "expected /8t suffix:\n{}",
        trip8.new_source
    );
    let trip8_graph = compile_and_assert_clean(&trip8.new_source, "1/8T grid");
    let trip8_onsets: Vec<f64> = trip8_graph
        .events
        .iter()
        .filter(|e| e.target_id == "lead" && e.event_type == EVENT_NOTE_ON)
        .map(|e| e.time_in_beats)
        .collect();
    assert!(
        trip8_onsets.len() >= 2 && (trip8_onsets[1] - (2.0 / 3.0)).abs() < 0.02,
        "1/8T triplet grid must schedule step 2 (E4) at exact triplet beat 2/3, got onsets={trip8_onsets:?}"
    );
    let t_toks = Lexer::new(&trip8.new_source).tokenize().expect("lex /8t");
    let t_seqs = extract_melodic_sequences(&trip8.new_source, &t_toks, "C3", "minor");
    assert!((t_seqs[0].step_duration_beats - (1.0 / 3.0)).abs() < 1e-6);
    assert_eq!(t_seqs[0].grid_suffix.as_deref(), Some("/8t"));

    // 2. Switch to 1/16T triplet grid (/16t -> 24 steps/bar, step_duration_beats = 1/6)
    let trip16 = set_melodic_grid_division(&trip8.new_source, 0, "1/16T").expect("set 1/16T");
    assert!(trip16.new_source.contains("]/16t"));
    let trip16_graph = compile_and_assert_clean(&trip16.new_source, "1/16T grid");
    let trip16_onsets: Vec<f64> = trip16_graph
        .events
        .iter()
        .filter(|e| e.target_id == "lead" && e.event_type == EVENT_NOTE_ON)
        .map(|e| e.time_in_beats)
        .collect();
    assert!(
        trip16_onsets.len() >= 2 && (trip16_onsets[1] - (1.0 / 3.0)).abs() < 0.02,
        "1/16T triplet grid must schedule step 2 (E4) at exact beat 2/6=1/3, got onsets={trip16_onsets:?}"
    );
    let t16_toks = Lexer::new(&trip16.new_source).tokenize().expect("lex /16t");
    let t16_seqs = extract_melodic_sequences(&trip16.new_source, &t16_toks, "C3", "minor");
    assert!((t16_seqs[0].step_duration_beats - (1.0 / 6.0)).abs() < 1e-6);
    assert_eq!(t16_seqs[0].steps.len(), 24);

    // 3. Apply off-grid micro-timing nudge (+0.045 beats) to step 0
    let nudged = set_step_micro_timing_nudge(base, 0, 0, None, 0.045).expect("nudge step 0");
    assert!(
        nudged.new_source.contains("C4(nudge: 0.045)"),
        "expected canonical nudge lock:\n{}",
        nudged.new_source
    );
    let nudged_graph = compile_and_assert_clean(&nudged.new_source, "nudged step");
    let first_nudge_onset = nudged_graph
        .events
        .iter()
        .filter(|e| e.target_id == "lead" && e.event_type == EVENT_NOTE_ON)
        .map(|e| e.time_in_beats)
        .fold(f64::INFINITY, f64::min);
    assert!(
        (first_nudge_onset - 0.045).abs() < 0.005,
        "Micro-timing nudge (+0.045) must shift compiled note_on timestamp to ~0.045 beats, got {first_nudge_onset}"
    );
    let n_toks = Lexer::new(&nudged.new_source)
        .tokenize()
        .expect("lex nudge");
    let n_seqs = extract_melodic_sequences(&nudged.new_source, &n_toks, "C3", "minor");
    assert!((n_seqs[0].steps[0].nudge_beats - 0.045).abs() < 0.002);

    // 4. Apply melodic ratchet *3 on step 2 (E4*3) and verify compiled sub-triggers + rendered PCM!
    let ratcheted =
        set_step_melodic_ratchet(&nudged.new_source, 0, 2, None, 3).expect("ratchet *3");
    assert!(
        ratcheted.new_source.contains("E4*3"),
        "expected E4*3 ratchet:\n{}",
        ratcheted.new_source
    );
    let ratchet_graph = compile_and_assert_clean(&ratcheted.new_source, "ratchet E4*3");
    let e4_ratchet_ons: Vec<f64> = ratchet_graph
        .events
        .iter()
        .filter(|e| {
            e.target_id == "lead"
                && e.event_type == EVENT_NOTE_ON
                && event_midi(e) == Some(64)
                && e.time_in_beats >= 0.45
                && e.time_in_beats < 0.76
        })
        .map(|e| e.time_in_beats)
        .collect();
    assert_eq!(
        e4_ratchet_ons.len(),
        3,
        "Melodic ratchet E4*3 on step 2 (beat 0.5..0.75) must schedule 3 distinct note_on events, got {e4_ratchet_ons:?}"
    );
    let (rat_l, _rat_r) = render_graph_stereo(ratchet_graph, 0.5);
    assert!(
        rms(&rat_l) > 0.01,
        "Nudged & ratcheted melodic sequence must render audible PCM"
    );
    let r_toks = Lexer::new(&ratcheted.new_source)
        .tokenize()
        .expect("lex ratchet");
    let r_seqs = extract_melodic_sequences(&ratcheted.new_source, &r_toks, "C3", "minor");
    assert_eq!(r_seqs[0].steps[2].ratchet, 3);
    assert!((r_seqs[0].steps[0].nudge_beats - 0.045).abs() < 0.002);
}

#[test]
fn unquantized_overdub_and_replace_midi_recording_preserves_durations_and_micro_timing() {
    let base = "bpm: 120\nroot: C3\nscale: #minor\n\nlead = PolySynth(waveform: #saw)\n\n#main 1bar {\n    lead [C4:2@0.85 _ _ _  _ _ _ _  _ _ _ _  _ _ _ _]\n}\n";

    // Overdub unquantized note at beat 0.04 (nudge = +0.04 beats), held for 0.75 beats (3 steps)
    let overdub = record_polyphonic_midi_notes(
        base,
        0,
        &[RecordedMidiNote {
            midi: 64, // E4
            start_beat: 0.04,
            duration_beats: 0.75,
            velocity: 0.62,
        }],
        MidiRecordMode::Overdub,
        false, // Unquantized!
    )
    .expect("overdub unquantized");
    assert_compiles_cleanly(&overdub.new_source, "overdub unquantized");
    let toks = Lexer::new(&overdub.new_source).tokenize().expect("lex");
    let seqs = extract_melodic_sequences(&overdub.new_source, &toks, "C3", "minor");
    let s0 = &seqs[0].steps[0];
    // Original C4 MUST still exist alongside newly overdubbed E4!
    assert_eq!(s0.pitches.len(), 2);
    let e4 = s0.pitches.iter().find(|p| p.midi == 64).expect("E4");
    assert!((e4.effective_duration(s0.duration_steps) - 3.0).abs() < 0.05);
    assert!((e4.effective_nudge(s0.nudge_beats) - 0.04).abs() < 0.005);

    // Replace mode clears the bar and writes only the new note
    let replaced = record_polyphonic_midi_notes(
        &overdub.new_source,
        0,
        &[RecordedMidiNote {
            midi: 67, // G4
            start_beat: 0.5,
            duration_beats: 0.5,
            velocity: 0.9,
        }],
        MidiRecordMode::Replace,
        true,
    )
    .expect("replace quantized");
    assert_compiles_cleanly(&replaced.new_source, "replace quantized");
    let r_toks = Lexer::new(&replaced.new_source).tokenize().expect("lex");
    let r_seqs = extract_melodic_sequences(&replaced.new_source, &r_toks, "C3", "minor");
    assert!(r_seqs[0].steps[0].is_rest);
    assert_eq!(r_seqs[0].steps[2].pitches[0].midi, 67);
    assert!((r_seqs[0].steps[2].duration_steps - 2.0).abs() < 0.05);
}

#[test]
fn multi_bar_4_and_8_bar_drum_patterns_flams_swing_and_groove_compile_cleanly() {
    let base = "bpm: 128\n\nkick  = Drum(#kick)\nsnare = Drum(#snare)\n\n#main 8bars {\n    kick  [X _ _ _  x _ _ _  X _ _ _  x _ _ _]\n    snare [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]\n}\n";

    // 1. Expand kick to 4 bars (64 steps) and toggle step 48 (bar 4 beat 1)
    let four_bar = set_drum_pattern_bars(base, 0, 4).expect("set 4 bars");
    let with_bar4_hit = set_drum_step_cell(&four_bar.new_source, 0, 48, DrumStepState::Accent, 1.0)
        .expect("set step 48");
    assert_compiles_cleanly(&with_bar4_hit.new_source, "4-bar drum pattern");
    let toks4 = Lexer::new(&with_bar4_hit.new_source)
        .tokenize()
        .expect("lex");
    let pats4 = extract_drum_patterns(&with_bar4_hit.new_source, &toks4);
    assert_eq!(pats4[0].cells.len(), 64);
    assert_eq!(pats4[0].cells[48].state, DrumStepState::Accent);

    // 2. Expand kick to 8 bars (128 steps) and toggle step 112 (bar 8 beat 1)
    let eight_bar = set_drum_pattern_bars(&with_bar4_hit.new_source, 0, 8).expect("set 8 bars");
    let with_bar8_hit = set_drum_step_cell(&eight_bar.new_source, 0, 112, DrumStepState::Hit, 0.85)
        .expect("set step 112");
    assert_compiles_cleanly(&with_bar8_hit.new_source, "8-bar drum pattern");
    let toks8 = Lexer::new(&with_bar8_hit.new_source)
        .tokenize()
        .expect("lex");
    let pats8 = extract_drum_patterns(&with_bar8_hit.new_source, &toks8);
    assert_eq!(pats8[0].cells.len(), 128);
    assert_eq!(pats8[0].cells[112].state, DrumStepState::Hit);

    // 3. Toggle flam on snare step 4 -> `[o@0.4 X]`
    let flammed = set_drum_step_flam(&with_bar8_hit.new_source, 1, 4, true).expect("set flam");
    assert!(
        flammed.new_source.contains("[o@0.4 X]"),
        "expected canonical flam group:\n{}",
        flammed.new_source
    );
    let flam_graph = compile_and_assert_clean(&flammed.new_source, "drum flam");
    let snare_step4_ons: Vec<(f64, f64)> = flam_graph
        .events
        .iter()
        .filter(|e| {
            e.target_id == "snare"
                && e.event_type == EVENT_NOTE_ON
                && e.time_in_beats >= 0.95
                && e.time_in_beats < 1.25
        })
        .map(|e| {
            let vel = e
                .params
                .get(PARAM_VELOCITY)
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(0.0);
            (e.time_in_beats, vel)
        })
        .collect();
    assert!(
        snare_step4_ons.len() >= 2,
        "Drum flam [o@0.4 X] on step 4 must compile into >=2 distinct triggers (grace + main), got {snare_step4_ons:?}"
    );
    assert!(
        snare_step4_ons[0].1 < snare_step4_ons[1].1,
        "Drum flam grace note must have lower velocity than main accent: {snare_step4_ons:?}"
    );
    // Also verify bar-4 (beat 12.0) and bar-8 (beat 28.0) kick hits exist in compiled graph!
    let kick_beats: Vec<f64> = flam_graph
        .events
        .iter()
        .filter(|e| e.target_id == "kick" && e.event_type == EVENT_NOTE_ON)
        .map(|e| e.time_in_beats)
        .collect();
    assert!(
        kick_beats.iter().any(|&b| (b - 12.0).abs() < 0.02)
            && kick_beats.iter().any(|&b| (b - 28.0).abs() < 0.02),
        "8-bar drum pattern must compile hits at bar 4 (beat 12.0) and bar 8 (beat 28.0), got {kick_beats:?}"
    );
    let (drum_l, _drum_r) = render_graph_stereo(flam_graph, 0.75);
    assert!(
        rms(&drum_l) > 0.01,
        "Multi-bar flammed drum pattern must render audible PCM"
    );
    let fl_toks = Lexer::new(&flammed.new_source)
        .tokenize()
        .expect("lex flam");
    let fl_pats = extract_drum_patterns(&flammed.new_source, &fl_toks);
    assert!(fl_pats[1].cells[4].is_flam);
    assert_eq!(fl_pats[1].cells[4].state, DrumStepState::Accent);

    // 4. Per-pattern `.swing(0.24)` and song `groove: #mpc60`
    let swung = set_drum_pattern_swing(&flammed.new_source, 1, 0.24).expect("set swing");
    assert!(swung.new_source.contains(".swing(0.24)"));
    assert_compiles_cleanly(&swung.new_source, "per-pattern swing");
    let grooved =
        set_drum_groove_template(&swung.new_source, "#vintage_swing").expect("set groove");
    assert!(grooved.new_source.contains("groove: #vintage_swing"));
    assert_compiles_cleanly(&grooved.new_source, "groove #mpc60");

    let gr_toks = Lexer::new(&grooved.new_source)
        .tokenize()
        .expect("lex groove");
    let gr_pats = extract_drum_patterns(&grooved.new_source, &gr_toks);
    assert!((gr_pats[1].swing.expect("swing parsed") - 0.24).abs() < 0.01);
    assert_eq!(gr_pats[1].groove.as_deref(), Some("#vintage_swing"));

    // Formatter idempotency check
    let formatted_once = format_script(&grooved.new_source);
    let formatted_twice = format_script(&formatted_once);
    assert_eq!(formatted_once, formatted_twice);
}

#[test]
fn multi_pad_drum_rack_sample_binding_and_choke_groups_roundtrip_and_compile() {
    let base = "bpm: 124\n\nrack = DrumRack(sample: \"analog_kick_909\")\n\n#main 2bars {\n    rack [X _ _ _  x _ _ _  X _ _ _  x _ _ _]\n}\n";
    assert_compiles_cleanly(base, "base drum rack");

    // 1. Set choke group 1 on closed hat (pad 6) & open hat (pad 10) + gain/pan/tune on snare (pad 2)
    let choked1 =
        set_drum_rack_pad_param(base, "rack", 6, None, None, None, Some(1)).expect("choke hat_c");
    let choked2 =
        set_drum_rack_pad_param(&choked1.new_source, "rack", 10, None, None, None, Some(1))
            .expect("choke hat_o");
    let tuned = set_drum_rack_pad_param(
        &choked2.new_source,
        "rack",
        2,
        Some(0.88),
        Some(-0.2),
        Some(0.62),
        None,
    )
    .expect("tune snare");
    assert_compiles_cleanly(&tuned.new_source, "choked + tuned drum rack");

    // 2. Bind real on-disk samples to pad 0 (kick) and pad 2 (snare) with choke group
    let bound0 = bind_drum_rack_pad_sample(&tuned.new_source, "rack", 0, "acoustic_kick.wav", None)
        .expect("bind pad 0");
    let bound2 =
        bind_drum_rack_pad_sample(&bound0.new_source, "rack", 2, "acoustic_snare.wav", Some(2))
            .expect("bind pad 2");
    assert_compiles_cleanly(&bound2.new_source, "bound pad samples");

    let toks = Lexer::new(&bound2.new_source).tokenize().expect("lex rack");
    let racks = extract_drum_racks(&bound2.new_source, &toks);
    assert_eq!(racks.len(), 1);
    assert_eq!(racks[0].pads.len(), 16);
    assert_eq!(
        racks[0].pads[0].sample_path.as_deref(),
        Some("acoustic_kick.wav")
    );
    assert_eq!(racks[0].pads[6].choke_group, 1);
    assert_eq!(racks[0].pads[10].choke_group, 1);
    assert_eq!(racks[0].pads[2].choke_group, 2);
    assert_eq!(
        racks[0].pads[2].sample_path.as_deref(),
        Some("acoustic_snare.wav")
    );
    assert!((racks[0].pads[2].gain - 0.88).abs() < 0.02);
    assert!((racks[0].pads[2].pan - (-0.2)).abs() < 0.02);
    assert!((racks[0].pads[2].tune - 0.62).abs() < 0.02);

    // Gate P / SSOT: verify extract_document_lens projects DrumRack pads directly into TonaDocumentLens!
    let doc_lens = extract_document_lens(&bound2.new_source);
    assert_eq!(doc_lens.drum_racks.len(), 1);
    assert_eq!(
        doc_lens.drum_racks[0].pads[2].sample_path.as_deref(),
        Some("acoustic_snare.wav")
    );
    assert_eq!(doc_lens.drum_racks[0].pads[2].choke_group, 2);
}
