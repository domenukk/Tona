use bevy::prelude::*;
use vut::{
    Widget,
    widgets::virtual_list::{OnBindItem, VirtualList},
};

fn setup_test_app() -> App {
    let mut app = App::new();
    app.add_plugins(MinimalPlugins);
    app.add_systems(
        Update,
        vut::widgets::virtual_list::update_virtual_list_recycler,
    );
    app
}

fn spawn_widget(app: &mut App, widget: impl Widget) -> Entity {
    let root = app
        .world_mut()
        .spawn((Node::default(), Name::new("Root")))
        .id();

    let env = vut::environment::VutEnvironment::default();
    let mut widget_entity = Entity::PLACEHOLDER;

    app.world_mut().commands().entity(root).with_children(|p| {
        widget_entity = widget.spawn(p, &env);
    });

    app.world_mut().flush();
    widget_entity
}

#[derive(Component, Debug)]
struct BindStat {
    pub count: usize,
    pub last_index: usize,
}

#[test]
fn test_virtual_list_bind_on_scroll() {
    let mut app = setup_test_app();

    // Spawn list with items that track their binds
    let list = VirtualList::new(1000, |index, child, _env| {
        child
            .spawn((
                Node::default(),
                BindStat {
                    count: 0,
                    last_index: index,
                },
            ))
            .observe(|trigger: On<OnBindItem>, mut query: Query<&mut BindStat>| {
                if let Ok(mut stat) = query.get_mut(trigger.target) {
                    stat.count += 1;
                    stat.last_index = trigger.event().index;
                }
            })
            .id()
    })
    .item_size(100.0, 50.0); // Height 50px

    let list_entity = spawn_widget(&mut app, list);
    app.world_mut()
        .entity_mut(list_entity)
        .insert(GlobalTransform::default());

    // Run initial frame to stabilize layout
    app.update();

    // Verify children loaded in pool (default usually ~100 max)
    let children: Vec<Entity> = app.world().get::<Children>(list_entity).unwrap().to_vec();
    assert_ne!(children.len(), 0);

    // Scroll down by moving the list position UP.
    // item_height is 50px. Moving UP by 500px should scroll past 10 items.
    if let Some(mut transform) = app.world_mut().get_mut::<GlobalTransform>(list_entity) {
        *transform = GlobalTransform::from_xyz(0.0, -500.0, 0.0);
    }

    // Run systems to trigger recycler
    app.update();

    // Check if items were re-bound.
    // Items that were previously 0-10 should be recycled to 100+ index territory.
    let mut bound_stat_count = 0;
    for (i, child) in children.iter().enumerate() {
        if let Some(stat) = app.world().get::<BindStat>(*child) {
            println!("Item {}: count={}, last={}", i, stat.count, stat.last_index);
            if stat.count > 0 {
                bound_stat_count += 1;
            }
        }
    }

    // There should be items that reported high bind counts because they were shifts
    assert!(
        bound_stat_count > 0,
        "At least some items should have triggered bind"
    );
}
