use vut::animations::AnimationTracks;
use vut_audio::widgets::modular_grid::ModularGrid;

#[test]
fn test_modular_grid_spawn_animation() {
    let mut harness = vut_audio::new_audio_test_harness();
    let grid = ModularGrid::new().with_nodes(vec![
        "Node 1".to_string(),
        "Node 2".to_string(),
        "Node 3".to_string(),
        "Node 4".to_string(),
    ]);
    harness.spawn(grid);

    harness.tick(2);

    // Dummy nodes have PopOnMount, so they should get AnimationTracks after tick(1).

    let anim_entities = harness.query_entities::<AnimationTracks>();
    // We spawned 4 dummy nodes with PopOnMount. So at least 4 entities should have AnimationTracks!
    assert!(anim_entities.len() >= 4);
}
