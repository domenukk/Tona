use bevy::prelude::*;
use tonarack::{
    core::{
        data_model::SequencerState,
        state::{NodeMetadata, TonaRackState},
    },
    modules::universal_sequencer::*,
};
use vut::Interaction;

#[test]
fn test_sequencer_view_mode_interactions() {
    let mut app = App::new();
    app.add_plugins(MinimalPlugins)
        .init_resource::<TonaRackState>()
        .init_resource::<ButtonInput<MouseButton>>()
        .init_resource::<ButtonInput<KeyCode>>()
        .add_message::<bevy::input::mouse::MouseMotion>()
        // Add our plugin components
        .add_plugins(tonarack::modules::universal_sequencer::UniversalSequencerPlugin);

    // Setup AudioBackend Mock
    let tx = audio_engine::queues::CommandQueue::new();
    app.insert_resource(tonarack::audio::backend::AudioBackend {
        command_sender: tx,
        ..Default::default()
    });

    app.init_resource::<tonarack::audio::graph::AudioGraph>();

    // Setup Test Entity
    let node_id = uuid::Uuid::new_v4();
    let mut sequencer_state = SequencerState::default();
    sequencer_state.sequencer_data.tracks[0].patterns[0].add_note(
        tonarack::core::data_model::NoteEvent {
            step: 0.0,
            trigger: true,
            note_index: 0,
            velocity: 0.8,
            duration: 1.0,
            note: 60,
            ..Default::default()
        },
    );
    app.world_mut()
        .resource_mut::<TonaRackState>()
        .nodes
        .insert(
            node_id,
            tonarack::core::state::NodeData {
                name: None,
                group_id: None,
                state: Box::new(sequencer_state),
                position: Vec2::ZERO,
                metadata: NodeMetadata::default(),
            },
        );

    // Spawn UI hierarchy
    let root = app
        .world_mut()
        .spawn((
            SequencerUIState::default(),
            Node::default(),
            tonarack::audio::graph::NodeId(node_id),
        ))
        .id();

    // Spawn View Mode Buttons
    _ = app
        .world_mut()
        .spawn((
            SequencerViewModeButton {
                mode: SequencerViewMode::Velocity,
            },
            Interaction::Pressed, // Simulate click
            ChildOf(root),
        ))
        .id();

    // Spawn Step Button
    _ = app
        .world_mut()
        .spawn((
            SequencerStepButton { track: 0, step: 0 },
            Interaction::Pressed,
            ChildOf(root),
        ))
        .id();

    // Run Systems
    app.update();

    let ui_state = app.world().get::<SequencerUIState>(root).unwrap();
    assert_eq!(
        ui_state.view_mode,
        SequencerViewMode::Velocity,
        "Should have switched to Velocity mode"
    );

    // Check SequencerState in TonaRackState
    let state = app.world().resource::<TonaRackState>();
    let seq_state = state
        .nodes
        .get(&node_id)
        .unwrap()
        .state
        .as_any()
        .downcast_ref::<SequencerState>()
        .unwrap();

    let pattern = &seq_state.sequencer_data.tracks[0].patterns[0]; // Track 0, Pattern 0
    let note = pattern.notes.iter().find(|n| n.step == 0.0);

    assert!(note.is_some(), "Note should exist for Velocity interaction");

    // 3. Verify Drag State
    let drag_state = app.world().resource::<StepInteractionState>();
    assert!(drag_state.dragging_step.is_some(), "Should be dragging");
    assert_eq!(
        drag_state.dragging_step.unwrap().2,
        0,
        "Should be dragging step 0"
    );

    // 4. Simulate Drag Motion
    app.world_mut()
        .write_message(bevy::input::mouse::MouseMotion {
            delta: Vec2::new(0.0, -10.0),
        });

    app.update(); // Process motion

    // Verify Velocity Change
    let state = app.world().resource::<TonaRackState>();
    let seq_state = state
        .nodes
        .get(&node_id)
        .unwrap()
        .state
        .as_any()
        .downcast_ref::<SequencerState>()
        .unwrap();
    let note = seq_state.sequencer_data.tracks[0].patterns[0]
        .notes
        .iter()
        .find(|n| n.step == 0.0)
        .unwrap();

    assert!(note.velocity > 0.8, "Velocity should have increased");
}
