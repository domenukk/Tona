use tonband::data_model::expression_map::{
    Articulation, ArticulationTrigger, ExpressionMap, KeyswitchMode,
};

#[test]
fn test_expression_map_creation() {
    let map = ExpressionMap::new("Test Map");
    assert_eq!(map.name, "Test Map");
    assert_eq!(map.articulations.len(), 0);
    assert_eq!(map.active_articulation, None);
}

#[test]
fn test_expression_map_keyswitch() {
    let mut map = ExpressionMap::new("Strings");
    map.add_articulation(Articulation {
        name: "Pizzicato".to_string(),
        trigger: ArticulationTrigger::KeySwitch { note: 24 }, // C0
        color_index: 1,
        note_offset: 0,
        velocity_offset: 0,
        mode: KeyswitchMode::Latch,
    });
    map.add_articulation(Articulation {
        name: "Legato".to_string(),
        trigger: ArticulationTrigger::KeySwitch { note: 25 }, // C#0
        color_index: 2,
        note_offset: 0,
        velocity_offset: 0,
        mode: KeyswitchMode::Latch,
    });

    // Send note on for C0
    let switched = map.evaluate_trigger(true, 24, 100);
    assert!(switched);
    assert_eq!(map.active_articulation, Some(0));

    // Send note on for D0 (no switch)
    let switched = map.evaluate_trigger(true, 26, 100);
    assert!(!switched);
    assert_eq!(map.active_articulation, Some(0)); // remains Pizzicato

    // Send note on for C#0
    let switched = map.evaluate_trigger(true, 25, 100);
    assert!(switched);
    assert_eq!(map.active_articulation, Some(1));
}

#[test]
fn test_expression_map_cc() {
    let mut map = ExpressionMap::new("Brass");
    map.add_articulation(Articulation {
        name: "Mute".to_string(),
        trigger: ArticulationTrigger::ControlChange {
            cc: 1,
            min_value: 64,
            max_value: 127,
        },
        color_index: 1,
        note_offset: 0,
        velocity_offset: 0,
        mode: KeyswitchMode::Latch,
    });

    // Send CC below range
    let switched = map.evaluate_trigger(false, 1, 63);
    assert!(!switched);
    assert_eq!(map.active_articulation, None);

    // Send CC in range
    let switched = map.evaluate_trigger(false, 1, 65);
    assert!(switched);
    assert_eq!(map.active_articulation, Some(0));
}

#[test]
fn test_expression_map_program_change() {
    let mut map = ExpressionMap::new("Winds");
    map.add_articulation(Articulation {
        name: "Flutter Tonguing".to_string(),
        trigger: ArticulationTrigger::ProgramChange { program: 5 },
        color_index: 1,
        note_offset: 0,
        velocity_offset: 0,
        mode: KeyswitchMode::Latch,
    });

    // Send wrong PC
    let switched = map.evaluate_trigger(false, 4, 0);
    assert!(!switched);
    assert_eq!(map.active_articulation, None);

    // Send correct PC
    let switched = map.evaluate_trigger(false, 5, 0);
    assert!(switched);
    assert_eq!(map.active_articulation, Some(0));
}

#[test]
fn test_expression_map_apply_articulation() {
    let mut map = ExpressionMap::new("Test Map");
    map.add_articulation(Articulation {
        name: "Octave Up".to_string(),
        trigger: ArticulationTrigger::KeySwitch { note: 24 },
        color_index: 1,
        note_offset: 12,
        velocity_offset: 10,
        mode: KeyswitchMode::Latch,
    });

    map.evaluate_trigger(true, 24, 100); // Activate Octave Up

    let event = tonband::events::MidiEvent::NoteOn {
        channel: 0,
        note: 60,
        velocity: 0.5,
    };

    let modified = map.apply_articulation(event);

    match modified {
        tonband::events::MidiEvent::NoteOn { note, velocity, .. } => {
            assert_eq!(note, 72); // 60 + 12
            let expected_velocity = 0.5 + 10.0 / 127.0;
            assert!((velocity - expected_velocity).abs() < 0.001);
        }
        _ => panic!("Expected NoteOn event"),
    }
}
