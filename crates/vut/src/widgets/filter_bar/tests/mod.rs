use super::*;
use crate::testing::VutTestHarness;

#[test]
fn filter_bar_keeps_unselected_chips_pill_free_cycles_via_bumpers_and_updates_counts() {
    let mut h = VutTestHarness::new_full();
    h.app.insert_resource(ActiveFocusScope(Some(7)));
    let sig = h.create_signal(0_usize);
    let bar = h.spawn(
        FilterBar::new(vec![
            FilterItem::with_count("ALL", 42),
            FilterItem::with_count("SAFEHOUSES", 5),
            FilterItem::with_count("SHOPS", 9),
        ])
        .bind(sig),
    );
    h.app.world_mut().entity_mut(bar).insert(FocusScope(7));
    h.tick(2);

    // Unselected chips must be strictly borderless and transparent (Color::NONE).
    let mut chip_q = h
        .app
        .world_mut()
        .query::<(&FilterChipNode, &Node, &BackgroundColor)>();
    for (chip, node, bg) in chip_q.iter(h.app.world()) {
        assert_eq!(node.border, UiRect::ZERO);
        if chip.index != 0 {
            assert_eq!(bg.0, Color::NONE);
        }
    }

    // RB bumper advances from 0 ("ALL") -> 1 ("SAFEHOUSES") and updates bound Signal.
    assert!(
        h.app
            .world_mut()
            .write_message(FocusBumperStep { delta: 1 })
            .is_some()
    );
    h.tick(2);
    assert_eq!(h.get::<FilterBarState>(bar).active_index, 1);
    assert_eq!(h.signal_value::<usize>(sig), Some(1));

    // Dynamic count update synchronizes cleanly; idle frames produce zero ECS tick churn.
    assert!(
        h.app
            .world_mut()
            .get_mut::<FilterBarState>(bar)
            .unwrap()
            .set_count(1, Some(6))
    );
    h.tick(1);
    h.app.world_mut().clear_trackers();
    h.tick(1);
    assert!(
        !h.app
            .world()
            .entity(bar)
            .get_ref::<FilterBarState>()
            .unwrap()
            .is_changed()
    );
}
