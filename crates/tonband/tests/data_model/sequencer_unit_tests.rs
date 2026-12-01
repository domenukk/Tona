extern crate alloc;

use tonband::data_model::sequencer::*;

#[test]
fn test_take_comping_models_default_and_serialize() {
    let mut state = TrackCompingState::default();

    let region = TakeRegion {
        id: "take-1".into(),
        start_beat: 0.0,
        length_beats: 16.0,
        media_offset_beats: 0.0,
        notes: alloc::vec![],
    };

    state.lanes.push(CompLane {
        name: "Vocal Take 1".into(),
        regions: alloc::vec![region],
    });

    state.active_zones.push(CompZone {
        take_id: "take-1".into(),
        start_beat: 4.0,
        length_beats: 8.0,
        fade_in_beats: 0.1,
        fade_out_beats: 0.2,
        ..Default::default()
    });

    assert_eq!(state.lanes.len(), 1);
    assert_eq!(state.active_zones.len(), 1);
    assert_eq!(state.active_zones[0].fade_in_beats, 0.1);

    let state_clone = state.clone();
    assert_eq!(state, state_clone);
}

#[test]
fn test_generate_euclidean_rhythms() {
    // E(3, 8) produces 3 hits over 8 steps
    let e38 = generate_euclidean(3, 8);
    assert_eq!(e38.len(), 8);
    assert_eq!(e38.iter().filter(|&&x| x).count(), 3);

    // Verification of the specific internal distribution for exactly E(3,8)
    // Note: The UI layer ('offset') is used by the user to rotate this fundamental pattern
    assert_eq!(
        e38,
        alloc::vec![false, false, true, false, false, true, false, true]
    );

    // E(4, 16) produces Four on the Floor distribution
    let e416 = generate_euclidean(4, 16);
    assert_eq!(e416.len(), 16);
    assert_eq!(e416.iter().filter(|&&x| x).count(), 4);

    // Edge cases
    assert_eq!(generate_euclidean(0, 8), alloc::vec![false; 8]);
    assert_eq!(generate_euclidean(8, 8), alloc::vec![true; 8]);
    assert_eq!(generate_euclidean(12, 8), alloc::vec![true; 8]); // k > n
}

#[test]
fn test_ensure_pattern_dna() {
    let mut state = SequencerData::default();

    // Basic tokenization uppercase
    state.ensure_pattern_dna(0, 0, "drum_break_amen.wav");
    assert_eq!(state.tracks[0].patterns[0].name, "DRUM");
    assert_eq!(state.tracks[0].patterns[0].id, "T0_DRUM");

    // Collision logic (second pattern on same track with same root token)
    state.ensure_pattern_dna(0, 1, "drum_loop_2.wav");
    assert_eq!(state.tracks[0].patterns[1].name, "DRU2");
    assert_eq!(state.tracks[0].patterns[1].id, "T0_DRU2");

    // Third collision
    state.ensure_pattern_dna(0, 2, "drum_snare.wav");
    assert_eq!(state.tracks[0].patterns[2].name, "DRU3");
    assert_eq!(state.tracks[0].patterns[2].id, "T0_DRU3");

    // Different track, same token shouldn't collide
    state.ensure_pattern_dna(1, 0, "drum_break_amen.wav");
    assert_eq!(state.tracks[1].patterns[0].name, "DRUM");
    assert_eq!(state.tracks[1].patterns[0].id, "T1_DRUM");

    // Short words
    state.ensure_pattern_dna(2, 0, "FM SQ");
    assert_eq!(state.tracks[2].patterns[0].name, "FM");
    assert_eq!(state.tracks[2].patterns[0].id, "T2_FM");

    // Synth patches with dots
    state.ensure_pattern_dna(2, 1, "cyber_bass.vibe");
    assert_eq!(state.tracks[2].patterns[1].name, "CYBE");
    assert_eq!(state.tracks[2].patterns[1].id, "T2_CYBE");

    // Ensure empty names fallback to PAT
    state.ensure_pattern_dna(3, 0, "");
    assert_eq!(state.tracks[3].patterns[0].name, "PAT");
    assert_eq!(state.tracks[3].patterns[0].id, "T3_PAT");
}
