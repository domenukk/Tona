use bevy::prelude::*;
use vut_audio::widgets::expression_map_editor::{ExpressionMapEditor, ExpressionMapEditorState};

#[test]
fn test_expression_map_editor_creation() {
    let mut harness = vut_audio::new_audio_test_harness();

    let editor = ExpressionMapEditor::new();
    harness.spawn(editor);

    let state_entities = harness.query_entities::<ExpressionMapEditorState>();
    assert_eq!(state_entities.len(), 1);

    let state_entity = state_entities[0];
    let state = harness.get::<ExpressionMapEditorState>(state_entity);

    assert_eq!(state.map.name, "New Map");
    assert_eq!(state.map.articulations.len(), 0);
}

#[test]
fn test_expression_map_editor_add_articulation() {
    let mut harness = vut_audio::new_audio_test_harness();

    let editor = ExpressionMapEditor::new();
    harness.spawn(editor);

    let state_entities = harness.query_entities::<ExpressionMapEditorState>();
    let state_entity = state_entities[0];

    // Find the Add Articulation button
    let mut btn_entity = Entity::PLACEHOLDER;
    let text_entities = harness.query_entities::<Text>();
    for entity in text_entities {
        let text = harness.get::<Text>(entity);
        if text.0 == "Add Articulation"
            && let Some(parent) = harness.app.world().get::<ChildOf>(entity)
        {
            btn_entity = parent.0;
            break;
        }
    }
    assert_ne!(btn_entity, Entity::PLACEHOLDER);

    // Simulate click on Add Articulation button
    harness.simulate_click(btn_entity);

    // Tick to let observers run
    harness.tick(1);

    // Verify articulation was added
    let state = harness.get::<ExpressionMapEditorState>(state_entity);
    assert_eq!(state.map.articulations.len(), 1);
    assert_eq!(state.map.articulations[0].name, "New Articulation");
}
