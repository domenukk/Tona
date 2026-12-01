use bevy::prelude::*;
use vut::{drag_drop::*, testing::VutTestHarness};

#[derive(Component, Debug, Clone, PartialEq, Reflect)]
struct TestPayload(String);

#[derive(Resource, Default)]
struct DropResult {
    dropped: bool,
    payload: Option<TestPayload>,
}

#[test]
fn test_drag_drop_aabb_intersection() {
    let mut harness = VutTestHarness::new_full();

    let source;
    let target;
    {
        let world = harness.app.world_mut();
        world.insert_resource(DropResult::default());

        // Spawn a draggable source
        source = world
            .spawn((
                Node {
                    width: Val::Px(50.0),
                    height: Val::Px(50.0),
                    ..default()
                },
                GlobalTransform::default(),
            ))
            .id();
        make_entity_draggable(
            &mut world.commands().entity(source),
            TestPayload("hello".into()),
        );

        // Spawn a drop target at a distant region
        target = world
            .spawn((
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(200.0),
                    top: Val::Px(200.0),
                    width: Val::Px(100.0),
                    height: Val::Px(100.0),
                    ..default()
                },
                GlobalTransform::from_translation(Vec3::new(250.0, 250.0, 0.0)),
            ))
            .id();
        make_entity_drop_target::<TestPayload>(&mut world.commands().entity(target));

        // Setup observer for OnDrop
        world.entity_mut(target).observe(
            |trigger: On<OnDrop<TestPayload>>, mut res: ResMut<DropResult>| {
                res.dropped = true;
                res.payload = Some(trigger.payload.clone());
            },
        );
    }

    harness.app.world_mut().flush();

    // Tick to run layout and populate ComputedNode
    harness.tick(2);

    let location = bevy::picking::pointer::Location {
        target: bevy_camera::RenderTarget::Window(bevy::window::WindowRef::Primary)
            .normalize(Some(Entity::PLACEHOLDER))
            .unwrap(),
        position: Vec2::ZERO,
    };

    // Trigger DragStart on source
    harness
        .app
        .world_mut()
        .entity_mut(source)
        .trigger(|entity| bevy::prelude::PointerDragStart {
            entity,
            pointer: bevy::picking::events::Pointer::new(
                bevy::picking::pointer::PointerId::Mouse,
                location.clone(),
            ),
            button: bevy::picking::pointer::PointerButton::Primary,
            hit: bevy::picking::backend::HitData {
                camera: Entity::PLACEHOLDER,
                depth: 0.0,
                position: None,
                normal: None,
                extra: None,
            },
        });

    harness.app.world_mut().flush();

    // Trigger DragEnd with pointer position inside the target (250, 250)
    let mut location_end = location;
    location_end.position = Vec2::new(250.0, 250.0);

    harness
        .app
        .world_mut()
        .entity_mut(source)
        .trigger(|entity| bevy::prelude::PointerDragEnd {
            entity,
            pointer: bevy::picking::events::Pointer::new(
                bevy::picking::pointer::PointerId::Mouse,
                location_end,
            ),
            button: bevy::picking::pointer::PointerButton::Primary,
            distance: Vec2::new(250.0, 250.0),
        });

    harness.app.world_mut().flush();

    // Verify results
    let res = harness.app.world().resource::<DropResult>();
    assert!(res.dropped, "Manual AABB Drop failed");
    assert_eq!(res.payload, Some(TestPayload("hello".into())));
}
