use tonband::modules::sequencer::polyrhythm::{PolyrhythmState, PolyrhythmTrack, TimeSignature};

#[test]
fn test_polyrhythm_3_against_4_alignment() {
    let mut state = PolyrhythmState::new(2);
    state.set_track_time_signature(0, TimeSignature::new(3, 4));
    state.set_track_time_signature(1, TimeSignature::new(4, 4));

    // At beat 12, both should be at bar boundaries.
    // 3/4: 12/3 = 4 bars → bar 4, step 0.
    // 4/4: 12/4 = 3 bars → bar 3, step 0.
    let steps = state.all_track_steps(12.0);
    assert_eq!(steps[0].1, 0, "3/4 should be at step 0 at beat 12");
    assert_eq!(steps[1].1, 0, "4/4 should be at step 0 at beat 12");
}

#[test]
fn test_polyrhythm_5_4_time_signature() {
    let track = PolyrhythmTrack::new(TimeSignature::new(5, 4));
    // 5/4 has 20 steps per bar (at 4 steps per quarter).
    let (bar, step) = track.step_at_beat(5.0, 4);
    assert_eq!(bar, 1, "After 5 beats in 5/4, should be in bar 1");
    assert_eq!(step, 0, "Should be at step 0 of bar 1");
}

#[test]
fn test_polyrhythm_7_8_time_signature() {
    let track = PolyrhythmTrack::new(TimeSignature::new(7, 8));
    // 7/8: each 8th = 2 steps, 7 eighths = 14 steps per bar.
    let steps_per_bar = TimeSignature::new(7, 8).steps_per_bar(4);
    assert_eq!(steps_per_bar, 14);

    // At beat 3.5 (= 7 eighth notes = one bar in 7/8).
    let (bar, step) = track.step_at_beat(3.5, 4);
    assert_eq!(bar, 1, "After 3.5 beats in 7/8, should be in bar 1");
    assert_eq!(step, 0, "Should be at step 0");
}

#[test]
fn test_polyrhythm_cycle_length_3_vs_4() {
    let mut state = PolyrhythmState::new(2);
    state.set_track_time_signature(0, TimeSignature::new(3, 4));
    state.set_track_time_signature(1, TimeSignature::new(4, 4));
    // LCM(12, 16) = 48 steps.
    assert_eq!(state.cycle_length_steps(), 48);
}

#[test]
fn test_polyrhythm_cycle_length_complex() {
    let mut state = PolyrhythmState::new(3);
    state.set_track_time_signature(0, TimeSignature::new(3, 4)); // 12 steps
    state.set_track_time_signature(1, TimeSignature::new(5, 4)); // 20 steps
    state.set_track_time_signature(2, TimeSignature::new(7, 8)); // 14 steps
    // LCM(12, 20, 14) = LCM(LCM(12,20), 14) = LCM(60, 14) = 420.
    assert_eq!(state.cycle_length_steps(), 420);
}

#[test]
fn test_polyrhythm_phase_lock_restart() {
    let mut state = PolyrhythmState::new(2);
    state.phase_lock_enabled = true;
    state.phase_lock_interval_beats = 4.0;

    assert!(state.should_restart(0.0));
    assert!(state.should_restart(4.0));
    assert!(state.should_restart(8.0));
    assert!(!state.should_restart(2.5));
    assert!(!state.should_restart(3.0));
}

#[test]
fn test_polyrhythm_swing_per_track() {
    let mut state = PolyrhythmState::new(2);
    state.set_track_swing(0, 0.5);
    state.set_track_swing(1, 0.0);

    // Track 0 odd steps should be swung.
    let offset0 = state.tracks[0].swing_offset(1);
    assert!((offset0 - 0.25).abs() < 1e-10, "Track 0 should have swing");

    // Track 1 should have no swing.
    let offset1 = state.tracks[1].swing_offset(1);
    assert!((offset1).abs() < 1e-10, "Track 1 should have no swing");
}

#[test]
fn test_polyrhythm_beat_grid_generation() {
    let mut state = PolyrhythmState::new(2);
    state.set_track_time_signature(0, TimeSignature::new(3, 4));
    state.set_track_time_signature(1, TimeSignature::new(4, 4));

    let grids = state.beat_grid(0.0, 12.0);
    assert_eq!(grids.len(), 2);

    // Both tracks should have beats at 0, 1, 2, ... 11.
    assert_eq!(grids[0].len(), 12, "3/4 should have 12 beats in [0,12)");
    assert_eq!(grids[1].len(), 12, "4/4 should have 12 beats in [0,12)");

    // Verify first and last beats.
    assert!((grids[0][0] - 0.0).abs() < 1e-10);
    assert!((grids[0][11] - 11.0).abs() < 1e-10);
}
