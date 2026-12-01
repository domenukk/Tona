use tonarack::core::data_model::{DrumPattern, GlobalSettings, NoteEvent, SequencerState};

#[test]
fn test_global_settings_initialization() {
    let settings = GlobalSettings::default();

    // Global Settings
    assert_eq!(settings.bpm, 120.0);
    assert_eq!(settings.master_volume, 0.8);
}

#[test]
fn test_drum_data_logic() {
    let mut sequencer = SequencerState::default();
    let current_pattern = 0;

    // Test Randomize
    let mut rng = fast_rands::StdRand::with_seed(42);
    sequencer
        .sequencer_data
        .randomize(current_pattern, &mut rng);

    // Verify some notes were added (randomly, but likely > 0)
    let total_notes: usize = sequencer
        .sequencer_data
        .tracks
        .iter()
        .map(|track| track.patterns[current_pattern].notes.len())
        .sum();

    // We expect 8 notes per track * 11 tracks = 88 notes roughly
    assert!(total_notes > 0, "Randomize should populate notes");

    // Test Clear
    sequencer.sequencer_data.clear(current_pattern);
    let total_notes_after_clear: usize = sequencer
        .sequencer_data
        .tracks
        .iter()
        .map(|track| track.patterns[current_pattern].notes.len())
        .sum();
    assert_eq!(total_notes_after_clear, 0, "Clear should remove all notes");

    // Test Load Preset
    sequencer
        .sequencer_data
        .load_preset(current_pattern, DrumPattern::Techno, &mut rng);
    let total_notes_preset: usize = sequencer
        .sequencer_data
        .tracks
        .iter()
        .map(|track| track.patterns[current_pattern].notes.len())
        .sum();
    assert!(total_notes_preset > 0, "Preset should populate notes");
}

#[test]
fn test_sequencer_state_logic() {
    let mut sequencer = SequencerState::default();

    // Switch Pattern
    sequencer.switch_pattern(2);
    assert_eq!(sequencer.current_pattern_index, 2);

    // Add note to pattern 2
    sequencer.sequencer_data.tracks[0].patterns[2].add_note(NoteEvent::default());

    // Copy Pattern
    let copied = sequencer.copy_pattern(0).expect("track 0 should exist");
    assert_eq!(copied.notes.len(), 1);

    // Paste Pattern to another track
    assert!(sequencer.paste_pattern(1, copied));
    assert_eq!(
        sequencer.sequencer_data.tracks[1].patterns[2].notes.len(),
        1
    );
}

#[test]
fn test_serialization() {
    let settings = GlobalSettings::default();
    let serialized = serde_json::to_string(&settings).unwrap();
    let deserialized: GlobalSettings = serde_json::from_str(&serialized).unwrap();

    assert_eq!(deserialized.bpm, 120.0);
}
