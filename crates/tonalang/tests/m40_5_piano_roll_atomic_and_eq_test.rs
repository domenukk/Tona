//! Integration tests for `M40.5` atomic polyphonic Piano Roll mutations, off-grid micro-timing,
//! continuous CC / pitch-bend / sustain / expression lanes, Rust-SSOT `Humanize` / `Strum` / `Legato`,
//! and multi-band Parametric EQ curves (`EqBandId`, Q, frequency, gain).

use audio_engine::modules::eq::EqBandShape;
#[cfg(feature = "server")]
use tonalang::execute_studio_command_json;
use tonalang::{
    compile,
    lens::{
        curves::{
            EqBandId, extract_track_eq_lens, update_track_eq_band, update_track_eq_band_with_shape,
        },
        extract_document_lens,
        piano_roll::{
            ExpressionCurvePoint, ExpressionLaneKind, HumanizeOptions, LegatoOptions,
            PianoRollNoteEdit, PolyphonicNoteDelete, PolyphonicNoteInsert, PolyphonicNoteMove,
            PolyphonicNoteResize, StrumDirection, StrumOptions, apply_expression_curve_to_sequence,
            delete_polyphonic_notes, humanize_melodic_sequence, legato_melodic_sequence,
            move_polyphonic_notes, paste_polyphonic_notes, read_expression_curve_from_sequence,
            resize_polyphonic_notes, strum_melodic_sequence,
        },
    },
    runtime::AudioRuntime,
};

const BASE_MELODIC_SCRIPT: &str = r#"bpm: 124
root: C3
scale: #minor

lead = Saw()
    .eq(low_freq: 110hz, low_gain: 1.5, peak1_freq: 640hz, peak1_gain: -2.0, peak1_q: 1.4, peak2_freq: 2.8khz, peak2_gain: 3.0, peak2_q: 2.2, high_freq: 8khz, high_gain: 2.0)

#main 1bar {
    lead [C4@0.85 _ E4@0.75:2 _ G4 _ <C4@0.8 E4@0.7 G4@0.9> _] /8
}

mix {
    lead: -3db
}

song {
    #main 1bar
}
"#;

#[test]
fn m40_5_atomic_move_transpose_preserves_siblings_and_compiles_in_one_edit() {
    let before_lens = extract_document_lens(BASE_MELODIC_SCRIPT);
    assert_eq!(before_lens.melodic_sequences.len(), 1);
    let seq = &before_lens.melodic_sequences[0];
    assert_eq!(seq.steps[0].pitches[0].midi, 60); // C4
    assert_eq!(seq.steps[6].pitches.len(), 3); // C4 E4 G4 chord

    // Move C4 (step 0) to step 1 transposed +2 semitones with off-grid nudge +0.035 beats,
    // AND move E4 inside the chord at step 6 up +1 semitone while leaving C4 & G4 intact.
    let res = move_polyphonic_notes(
        BASE_MELODIC_SCRIPT,
        0,
        &[
            PolyphonicNoteMove {
                from_step: 0,
                from_midi: 60,
                to_step: 1,
                delta_semitones: 2,
                nudge_beats: Some(0.035),
            },
            PolyphonicNoteMove {
                from_step: 6,
                from_midi: 64,
                to_step: 6,
                delta_semitones: 1,
                nudge_beats: None,
            },
        ],
    )
    .expect("atomic multi-note move should succeed");

    let after_lens = extract_document_lens(&res.new_source);
    let moved_seq = &after_lens.melodic_sequences[0];
    assert!(
        moved_seq.steps[0].is_rest,
        "step 0 must now be a rest after moving C4 away: {}",
        res.new_source
    );
    assert_eq!(moved_seq.steps[1].pitches.len(), 1);
    assert_eq!(moved_seq.steps[1].pitches[0].midi, 62); // D4
    let moved_nudge = moved_seq.steps[1].pitches[0].effective_nudge(moved_seq.steps[1].nudge_beats);
    assert!(
        (moved_nudge - 0.035).abs() < 0.005,
        "expected off-grid nudge ~0.035, got {moved_nudge} in:\n{}",
        res.new_source
    );
    assert!(
        (moved_seq.steps[1].pitches[0].effective_velocity(moved_seq.steps[1].velocity) - 0.85)
            .abs()
            < 0.02,
        "velocity should be preserved across atomic move"
    );

    // Chord at step 6 should now contain C4 (60), F4 (65), G4 (67) with original velocities preserved.
    let mut chord_midis: Vec<u8> = moved_seq.steps[6].pitches.iter().map(|p| p.midi).collect();
    chord_midis.sort_unstable();
    assert_eq!(chord_midis, vec![60, 65, 67]);

    // Verify swapped source compiles cleanly with zero errors.
    let compiled = compile(&res.new_source);
    assert!(
        compiled
            .diagnostics
            .iter()
            .all(|d| d.severity.as_str() != "error"),
        "compiled moved script must have 0 errors: {:?}",
        compiled.diagnostics
    );
    assert!(compiled.graph.is_some(), "graph must compile");
}

#[test]
fn m40_5_atomic_move_adjacent_notes_avoids_step_collisions() {
    let src =
        "bpm: 120\nlead = Saw()\n#s 1bar {\n    lead [C4 D4 E4 _] /4\n}\nsong {\n    #s 1bar\n}\n";
    let moved = move_polyphonic_notes(
        src,
        0,
        &[
            PolyphonicNoteMove {
                from_step: 0,
                from_midi: 60,
                to_step: 1,
                delta_semitones: 0,
                nudge_beats: None,
            },
            PolyphonicNoteMove {
                from_step: 1,
                from_midi: 62,
                to_step: 2,
                delta_semitones: 0,
                nudge_beats: None,
            },
            PolyphonicNoteMove {
                from_step: 2,
                from_midi: 64,
                to_step: 3,
                delta_semitones: 0,
                nudge_beats: None,
            },
        ],
    )
    .expect("simultaneous right-shift must not collide");

    let lens = extract_document_lens(&moved.new_source);
    let steps = &lens.melodic_sequences[0].steps;
    assert!(steps[0].is_rest);
    assert_eq!(steps[1].pitches[0].midi, 60);
    assert_eq!(steps[2].pitches[0].midi, 62);
    assert_eq!(steps[3].pitches[0].midi, 64);
}

#[test]
fn m40_5_atomic_paste_resize_and_delete_batch_ops() {
    let pasted = paste_polyphonic_notes(
        BASE_MELODIC_SCRIPT,
        0,
        &[
            PolyphonicNoteInsert {
                step_index: 1,
                note: PianoRollNoteEdit {
                    note_name: String::from("D4"),
                    velocity: Some(0.65),
                    duration_steps: Some(1.5),
                    ratchet: Some(2),
                    nudge_beats: Some(-0.02),
                    param_locks: None,
                },
            },
            PolyphonicNoteInsert {
                step_index: 3,
                note: PianoRollNoteEdit {
                    note_name: String::from("F4"),
                    velocity: Some(0.9),
                    duration_steps: Some(1.0),
                    ratchet: None,
                    nudge_beats: None,
                    param_locks: None,
                },
            },
        ],
    )
    .expect("batch paste succeeds");

    let resized = resize_polyphonic_notes(
        &pasted.new_source,
        0,
        &[
            PolyphonicNoteResize {
                step_index: 0,
                pitch_midi: 60,
                duration_steps: 2.5,
            },
            PolyphonicNoteResize {
                step_index: 3,
                pitch_midi: 65,
                duration_steps: 3.0,
            },
        ],
    )
    .expect("batch resize succeeds");
    let lens_r = extract_document_lens(&resized.new_source);
    assert!(
        (lens_r.melodic_sequences[0].steps[0].pitches[0]
            .effective_duration(lens_r.melodic_sequences[0].steps[0].duration_steps)
            - 2.5)
            .abs()
            < 0.05
    );
    assert!(
        (lens_r.melodic_sequences[0].steps[3].pitches[0]
            .effective_duration(lens_r.melodic_sequences[0].steps[3].duration_steps)
            - 3.0)
            .abs()
            < 0.05
    );

    let deleted = delete_polyphonic_notes(
        &resized.new_source,
        0,
        &[
            PolyphonicNoteDelete {
                step_index: 1,
                pitch_midi: 62,
            },
            PolyphonicNoteDelete {
                step_index: 3,
                pitch_midi: 65,
            },
        ],
    )
    .expect("batch delete succeeds");
    let lens_d = extract_document_lens(&deleted.new_source);
    assert!(lens_d.melodic_sequences[0].steps[1].is_rest);
    assert!(lens_d.melodic_sequences[0].steps[3].is_rest);
    assert_eq!(lens_d.melodic_sequences[0].steps[0].pitches[0].midi, 60);
}

#[test]
fn m40_5_continuous_expression_and_cc_lanes_round_trip() {
    let lanes = [
        (
            ExpressionLaneKind::PitchBend,
            &[
                ExpressionCurvePoint {
                    step_index: 0,
                    normalized_value: 0.75,
                },
                ExpressionCurvePoint {
                    step_index: 2,
                    normalized_value: 0.25,
                },
            ][..],
        ),
        (
            ExpressionLaneKind::ModWheelCc1,
            &[
                ExpressionCurvePoint {
                    step_index: 0,
                    normalized_value: 0.35,
                },
                ExpressionCurvePoint {
                    step_index: 4,
                    normalized_value: 0.88,
                },
            ][..],
        ),
        (
            ExpressionLaneKind::SustainCc64,
            &[
                ExpressionCurvePoint {
                    step_index: 0,
                    normalized_value: 0.90,
                },
                ExpressionCurvePoint {
                    step_index: 4,
                    normalized_value: 0.10,
                },
            ][..],
        ),
        (
            ExpressionLaneKind::ExpressionCc11,
            &[
                ExpressionCurvePoint {
                    step_index: 0,
                    normalized_value: 0.62,
                },
                ExpressionCurvePoint {
                    step_index: 2,
                    normalized_value: 0.95,
                },
            ][..],
        ),
        (
            ExpressionLaneKind::Cutoff,
            &[
                ExpressionCurvePoint {
                    step_index: 0,
                    normalized_value: 0.40,
                },
                ExpressionCurvePoint {
                    step_index: 4,
                    normalized_value: 0.78,
                },
            ][..],
        ),
    ];

    let mut current = BASE_MELODIC_SCRIPT.to_string();
    for (lane, pts) in lanes {
        let edit = apply_expression_curve_to_sequence(&current, 0, lane, pts)
            .expect("apply expression curve succeeds");
        current = edit.new_source;
    }

    let bend_pts = read_expression_curve_from_sequence(&current, 0, ExpressionLaneKind::PitchBend)
        .expect("read pitch bend");
    assert!(
        bend_pts
            .iter()
            .any(|&(s, v)| s == 0 && (v - 0.75).abs() < 0.03)
    );
    assert!(
        bend_pts
            .iter()
            .any(|&(s, v)| s == 2 && (v - 0.25).abs() < 0.03)
    );

    let cc1_pts = read_expression_curve_from_sequence(&current, 0, ExpressionLaneKind::ModWheelCc1)
        .expect("read cc1");
    assert!(
        cc1_pts
            .iter()
            .any(|&(s, v)| s == 0 && (v - 0.35).abs() < 0.03)
    );
    assert!(
        cc1_pts
            .iter()
            .any(|&(s, v)| s == 4 && (v - 0.88).abs() < 0.03)
    );

    let cc64_pts =
        read_expression_curve_from_sequence(&current, 0, ExpressionLaneKind::SustainCc64)
            .expect("read cc64");
    assert!(cc64_pts.iter().any(|&(s, v)| s == 0 && v > 0.9));
    assert!(cc64_pts.iter().any(|&(s, v)| s == 4 && v < 0.1));

    let expr_pts =
        read_expression_curve_from_sequence(&current, 0, ExpressionLaneKind::ExpressionCc11)
            .expect("read cc11");
    assert!(
        expr_pts
            .iter()
            .any(|&(s, v)| s == 0 && (v - 0.62).abs() < 0.03)
    );
    assert!(
        expr_pts
            .iter()
            .any(|&(s, v)| s == 2 && (v - 0.95).abs() < 0.03)
    );

    let cutoff_pts = read_expression_curve_from_sequence(&current, 0, ExpressionLaneKind::Cutoff)
        .expect("read cutoff");
    assert!(
        cutoff_pts
            .iter()
            .any(|&(s, v)| s == 0 && (v - 0.40).abs() < 0.03)
    );
    assert!(
        cutoff_pts
            .iter()
            .any(|&(s, v)| s == 4 && (v - 0.78).abs() < 0.03)
    );
    assert!(
        current.contains("hz") && !current.contains("Hz") && !current.contains(".hz"),
        "expected canonical lowercase unit suffixes in cutoff locks:\n{current}"
    );
    let diags = compile(&current);
    assert!(
        diags
            .diagnostics
            .iter()
            .all(|d| d.severity.as_str() != "error"),
        "expected 0 strict compiler errors for canonical bend/timbre/sustain/pressure locks:\n{current}\nerrors={:?}",
        diags.diagnostics
    );
}

#[test]
fn m40_5_humanize_strum_and_legato_rust_ssot() {
    let opts = HumanizeOptions {
        timing_beats: 0.04,
        velocity_amount: 0.12,
        seed: 2026,
        selected_only: Vec::new(),
    };
    let h1 = humanize_melodic_sequence(BASE_MELODIC_SCRIPT, 0, &opts).expect("humanize run 1");
    let h2 = humanize_melodic_sequence(BASE_MELODIC_SCRIPT, 0, &opts).expect("humanize run 2");
    assert_eq!(
        h1.new_source, h2.new_source,
        "humanize must be deterministic"
    );
    assert_ne!(
        h1.new_source, BASE_MELODIC_SCRIPT,
        "humanize must produce non-trivial timing/velocity offsets"
    );
    let hlens = extract_document_lens(&h1.new_source);
    let hseq = &hlens.melodic_sequences[0];
    for step in &hseq.steps {
        if step.is_rest || step.is_tie {
            continue;
        }
        for p in &step.pitches {
            assert!(
                p.effective_nudge(step.nudge_beats).abs() <= 0.045,
                "nudge out of bounds"
            );
            let v = p.effective_velocity(step.velocity);
            assert!((0.05..=1.0).contains(&v), "velocity out of range: {v}");
        }
    }

    // Chord strum (up): lowest note starts at 0.0, highest note at +0.08 beats.
    let strummed = strum_melodic_sequence(
        BASE_MELODIC_SCRIPT,
        0,
        &StrumOptions {
            spread_beats: 0.08,
            direction: StrumDirection::Up,
            velocity_ramp: -0.10,
            target_steps: Vec::new(),
        },
    )
    .expect("strum chord succeeds");
    let slens = extract_document_lens(&strummed.new_source);
    let chord_step = &slens.melodic_sequences[0].steps[6];
    assert_eq!(chord_step.pitches.len(), 3);
    let c_nudge = chord_step
        .pitches
        .iter()
        .find(|p| p.midi == 60)
        .expect("C4")
        .effective_nudge(chord_step.nudge_beats);
    let e_nudge = chord_step
        .pitches
        .iter()
        .find(|p| p.midi == 64)
        .expect("E4")
        .effective_nudge(chord_step.nudge_beats);
    let g_nudge = chord_step
        .pitches
        .iter()
        .find(|p| p.midi == 67)
        .expect("G4")
        .effective_nudge(chord_step.nudge_beats);
    assert!(
        c_nudge < e_nudge && e_nudge < g_nudge,
        "expected ascending strum nudges C<E<G, got C={c_nudge} E={e_nudge} G={g_nudge}"
    );
    assert!((g_nudge - 0.08).abs() < 0.005);

    // Legato: step 0 -> next onset step 2 => duration 2.0 steps; step 2 -> step 4 => 2.0;
    // step 4 -> step 6 => 2.0; step 6 -> end (8) => 2.0.
    let leg = legato_melodic_sequence(
        BASE_MELODIC_SCRIPT,
        0,
        &LegatoOptions {
            gap_steps: 0.0,
            max_duration_steps: 16.0,
            target_steps: Vec::new(),
        },
    )
    .expect("legato succeeds");
    let llens = extract_document_lens(&leg.new_source);
    let lseq = &llens.melodic_sequences[0];
    for idx in [0usize, 2, 4, 6] {
        let dur = lseq.steps[idx].pitches[0].effective_duration(lseq.steps[idx].duration_steps);
        assert!(
            (dur - 2.0).abs() < 0.05,
            "step {idx} legato duration expected 2.0, got {dur} in:\n{}",
            leg.new_source
        );
    }
}

#[test]
fn m40_5_parametric_eq_four_band_lens_and_q_round_trip() {
    let before = extract_track_eq_lens(BASE_MELODIC_SCRIPT, "lead")
        .expect("lead track .eq(...) must be discovered");
    assert!(before.exists, "lead track .eq(...) must be discovered");
    assert_eq!(before.bands.len(), 4, "EQ lens exposes all 4 bands");
    assert!((before.bands[1].q - 1.4).abs() < 0.05);
    assert!((before.bands[2].q - 2.2).abs() < 0.05);

    let updated = update_track_eq_band(
        BASE_MELODIC_SCRIPT,
        "lead",
        EqBandId::Mid2,
        Some(3400.0),
        Some(-4.5),
        Some(4.8),
    )
    .expect("update Mid2 frequency/gain/Q succeeds");
    let after = extract_track_eq_lens(&updated.new_source, "lead")
        .expect("updated lead track .eq(...) must be discovered");
    assert!((after.bands[2].freq_hz - 3400.0).abs() < 25.0);
    assert!((after.bands[2].gain_db - (-4.5)).abs() < 0.1);
    assert!((after.bands[2].q - 4.8).abs() < 0.05);
}

fn render_rms(source: &str, duration_secs: f64) -> f64 {
    let compiled = compile(source);
    assert!(
        compiled
            .diagnostics
            .iter()
            .all(|d| d.severity.as_str() != "error"),
        "Compilation failed in render_rms:\n{source}\ndiagnostics={:?}",
        compiled.diagnostics
    );
    let graph = compiled.graph.expect("compiled graph");
    let sr = 44_100.0_f32;
    let mut rt = AudioRuntime::new(sr);
    rt.load_graph(graph, false);
    rt.play();
    let total_frames = (duration_secs * f64::from(sr)) as usize;
    let skip_frames = 2_048_usize;
    let mut left = vec![0.0_f32; 256];
    let mut right = vec![0.0_f32; 256];
    let mut rendered = 0_usize;
    let mut energy = 0.0_f64;
    let mut count = 0_usize;
    while rendered < total_frames {
        let chunk = (total_frames - rendered).min(256);
        rt.process(&mut left[..chunk], &mut right[..chunk]);
        for (i, &sample) in left.iter().enumerate().take(chunk) {
            if rendered + i >= skip_frames {
                let s = f64::from(sample);
                energy += s * s;
                count += 1;
            }
        }
        rendered += chunk;
    }
    (energy / (count.max(1) as f64)).sqrt()
}

#[test]
fn m40_5_eq_shapes_and_shelf_q_shape_rendered_pcm_and_round_trip_through_lens() {
    let flat_low = "bpm: 120\nsub = Sine().eq(low_freq: 400hz, low_gain: 0db)\n#s 1bar {\n    sub [C2:1bar]\n}\nsong {\n    #s 1bar\n}\n";
    let hpf_low = update_track_eq_band_with_shape(
        flat_low,
        "sub",
        EqBandId::Low,
        Some(400.0),
        Some(0.0),
        Some(0.9),
        Some(EqBandShape::HighPass),
    )
    .expect("low_shape: #hpf surgical update");
    assert!(hpf_low.new_source.contains("low_shape: #hpf"));
    assert!(hpf_low.new_source.contains("low_q: 0.9"));
    let rms_flat_low = render_rms(flat_low, 0.35);
    let rms_hpf_low = render_rms(&hpf_low.new_source, 0.35);
    assert!(
        rms_hpf_low < rms_flat_low * 0.25,
        "low_shape: #hpf at 400Hz must strongly attenuate C2 (~65Hz): flat={rms_flat_low:.4}, hpf={rms_hpf_low:.4}"
    );

    let flat_mid = "bpm: 120\ntone = Sine().eq(peak1_freq: 440hz, peak1_gain: 0db, peak1_q: 2.5)\n#s 1bar {\n    tone [A4:1bar]\n}\nsong {\n    #s 1bar\n}\n";
    let notch_mid = update_track_eq_band_with_shape(
        flat_mid,
        "tone",
        EqBandId::Mid1,
        Some(440.0),
        Some(0.0),
        Some(2.5),
        Some(EqBandShape::Notch),
    )
    .expect("peak1_shape: #notch surgical update");
    assert!(notch_mid.new_source.contains("peak1_shape: #notch"));
    let rms_flat_mid = render_rms(flat_mid, 0.35);
    let rms_notch_mid = render_rms(&notch_mid.new_source, 0.35);
    assert!(
        rms_notch_mid < rms_flat_mid * 0.20,
        "peak1_shape: #notch at 440Hz must notch out A4 (440Hz): flat={rms_flat_mid:.4}, notch={rms_notch_mid:.4}"
    );

    let flat_hi = "bpm: 120\nair = Sine().eq(high_freq: 1200hz, high_gain: 0db)\n#s 1bar {\n    air [C8:1bar]\n}\nsong {\n    #s 1bar\n}\n";
    let lpf_hi = update_track_eq_band_with_shape(
        flat_hi,
        "air",
        EqBandId::High,
        Some(1200.0),
        Some(0.0),
        Some(1.1),
        Some(EqBandShape::LowPass),
    )
    .expect("high_shape: #lpf surgical update");
    assert!(lpf_hi.new_source.contains("high_shape: #lpf"));
    assert!(lpf_hi.new_source.contains("high_q: 1.1"));
    let rms_flat_hi = render_rms(flat_hi, 0.35);
    let rms_lpf_hi = render_rms(&lpf_hi.new_source, 0.35);
    assert!(
        rms_lpf_hi < rms_flat_hi * 0.25,
        "high_shape: #lpf at 1.2kHz must attenuate C8 (~4.18kHz): flat={rms_flat_hi:.4}, lpf={rms_lpf_hi:.4}"
    );

    // Verify shelf Q (`low_q` & `high_q`) measurably alters rendered PCM near the shelf corner
    // AND round-trips all 4 band shapes + Qs cleanly through `extract_track_eq_lens`.
    let gentle_shelf = "bpm: 120\nlead = Saw().eq(low_freq: 320hz, low: 12db, low_q: 0.35, low_shape: #low_shelf, high_freq: 2500hz, high: 9db, high_q: 0.4, high_shape: #high_shelf)\n#s 1bar {\n    lead [E4:1bar]\n}\nsong {\n    #s 1bar\n}\n";
    let resonant_shelf = "bpm: 120\nlead = Saw().eq(low_freq: 320hz, low: 12db, low_q: 3.6, low_shape: #low_shelf, high_freq: 2500hz, high: 9db, high_q: 3.4, high_shape: #high_shelf)\n#s 1bar {\n    lead [E4:1bar]\n}\nsong {\n    #s 1bar\n}\n";
    let rms_gentle = render_rms(gentle_shelf, 0.35);
    let rms_resonant = render_rms(resonant_shelf, 0.35);
    assert!(
        (rms_gentle - rms_resonant).abs() > 0.01,
        "low_q / high_q shelf resonance must measurably shape rendered audio: gentle={rms_gentle:.4}, resonant={rms_resonant:.4}"
    );

    let full_eq = "bpm: 120\nlead = Saw().eq(low_freq: 95hz, low_q: 0.85, low_shape: #hpf, mid_freq: 620hz, mid: -3db, mid_q: 2.4, peak1_shape: #notch, peak2_freq: 2.6khz, peak2_gain: 2.5db, peak2_q: 1.6, peak2_shape: #bell, high_freq: 9khz, high_q: 1.2, high_shape: #lpf)\n#s 1bar {\n    lead [C4:1bar]\n}\n";
    let lens = extract_track_eq_lens(full_eq, "lead").expect("4-band EQ lens");
    assert_eq!(lens.bands.len(), 4);
    assert_eq!(lens.bands[0].shape, "hpf");
    assert!((lens.bands[0].q - 0.85).abs() < 0.01);
    assert_eq!(lens.bands[1].shape, "notch");
    assert!((lens.bands[1].q - 2.4).abs() < 0.01);
    assert_eq!(lens.bands[2].shape, "bell");
    assert!((lens.bands[2].q - 1.6).abs() < 0.01);
    assert_eq!(lens.bands[3].shape, "lpf");
    assert!((lens.bands[3].q - 1.2).abs() < 0.01);
}

#[cfg(feature = "server")]
#[test]
fn m40_5_native_ffi_cell_follow_actions_preserve_siblings_and_note_off_returns_ok() {
    let script = r#"bpm: 124
lead = Saw()
bass = Sine()

#intro 1bar {
    lead [C4 _ E4 _]
    bass [C2 _ G1 _]
}

#drop 1bar {
    lead [G4 _ B4 _]
    bass [F1 _ C2 _]
}

live {
    launch: 1bar
    #intro then next
}

song {
    #intro
    #drop
}
"#;
    let load_resp: serde_json::Value = serde_json::from_str(&execute_studio_command_json(
        &serde_json::json!({
            "cmd": "load_script",
            "code": script,
            "quantized": false
        })
        .to_string(),
    ))
    .expect("parse load_script response");
    assert_eq!(load_resp["status"], "document_updated");

    // Set cell follow action on (scene 0, lead) -> repeat, then (scene 0, bass) -> first.
    // Sibling track `lead` in scene 0 MUST remain `"repeat"` (zero clobbering!).
    let cell_lead: serde_json::Value = serde_json::from_str(&execute_studio_command_json(
        &serde_json::json!({
            "cmd": "set_cell_follow_action",
            "scene_index": 0,
            "track_id": "lead",
            "action": "repeat"
        })
        .to_string(),
    ))
    .expect("parse lead cell follow response");
    assert_eq!(cell_lead["status"], "document_updated");

    let cell_bass: serde_json::Value = serde_json::from_str(&execute_studio_command_json(
        &serde_json::json!({
            "cmd": "set_cell_follow_action",
            "scene_index": 0,
            "track_id": "bass",
            "action": "first"
        })
        .to_string(),
    ))
    .expect("parse bass cell follow response");
    assert_eq!(cell_bass["status"], "document_updated");
    let updated_code = cell_bass["code"].as_str().unwrap_or("");
    assert!(
        updated_code.contains("#intro.lead") && updated_code.contains("repeat"),
        "expected #intro.lead repeat in:\n{updated_code}"
    );
    assert!(
        updated_code.contains("#intro.bass") && updated_code.contains("first"),
        "expected #intro.bass first in:\n{updated_code}"
    );
    let follow_map = &cell_bass["studio_state"]["cell_follow_actions"];
    assert_eq!(follow_map["0:lead"], "repeat");
    assert_eq!(follow_map["0:bass"], "first");

    // Audition a live note and verify Native `{"cmd": "note_off"}` returns `"status": "ok"`.
    let aud_resp: serde_json::Value = serde_json::from_str(&execute_studio_command_json(
        &serde_json::json!({
            "cmd": "audition_note",
            "instrument_id": "lead",
            "note_name": "C4",
            "velocity": 0.85
        })
        .to_string(),
    ))
    .expect("parse audition_note response");
    assert_eq!(aud_resp["status"], "telemetry");

    let note_off_resp: serde_json::Value = serde_json::from_str(&execute_studio_command_json(
        &serde_json::json!({
            "cmd": "note_off",
            "instrument_id": "lead",
            "pitch": 60
        })
        .to_string(),
    ))
    .expect("parse note_off response");
    assert_eq!(
        note_off_resp["status"], "ok",
        "Native note_off command must succeed with status=ok, got: {note_off_resp}"
    );
}
