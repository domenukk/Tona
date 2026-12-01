use bevy::prelude::*;
use vut::{
    Widget,
    builder::Label,
    environment::VutEnvironment,
    portal::{Portal, PortalAnchor, PortalContent},
};

fn setup_portal_test_app() -> App {
    let mut app = App::new();
    app.add_plugins(MinimalPlugins);
    app.add_plugins(bevy::transform::TransformPlugin);
    app.add_plugins(bevy::input::InputPlugin);
    app.add_plugins(bevy::asset::AssetPlugin::default());
    app.add_plugins(bevy::window::WindowPlugin::default());

    app.init_asset::<Shader>();
    app.init_asset::<Image>();
    app.init_resource::<Assets<Mesh>>();
    app.init_resource::<Assets<TextureAtlasLayout>>();
    app.init_asset::<Font>();

    app.init_resource::<bevy::ui::UiScale>();

    app.add_plugins(bevy::text::TextPlugin);
    app.add_plugins(bevy::picking::DefaultPickingPlugins);
    app.add_plugins(bevy::ui::UiPlugin);
    app.add_plugins(vut::portal::VutPortalPlugin);

    app.add_systems(
        Update,
        |mut q: Query<&mut Node, With<vut::portal::OverlayRoot>>| {
            for mut node in &mut q {
                node.width = Val::Px(1000.0);
                node.height = Val::Px(1000.0);
            }
        },
    );

    app.world_mut().spawn((
        Window {
            resolution: bevy::window::WindowResolution::new(1000, 1000),
            ..default()
        },
        bevy::window::PrimaryWindow,
    ));

    app.world_mut()
        .spawn((Camera2d, Camera::default(), bevy::ui::IsDefaultUiCamera));

    app
}

#[test]
fn test_portal_nested_rotated() {
    let mut app = setup_portal_test_app();

    let env = VutEnvironment::default();

    let portal = Portal::new(PortalAnchor::FollowParent { offset: Vec2::ZERO })
        .children(Label::new("Portal Content"));

    // Spawn a nested structure: Root -> Parent (Rotated) -> Anchor
    let root = app
        .world_mut()
        .spawn((
            Node {
                width: Val::Px(1000.0),
                height: Val::Px(1000.0),
                ..default()
            },
            Transform::default(),
            GlobalTransform::default(),
            Name::new("Root"),
        ))
        .id();

    let parent = app
        .world_mut()
        .spawn((
            Node {
                width: Val::Px(500.0),
                height: Val::Px(500.0),
                ..default()
            },
            Transform::from_rotation(Quat::from_rotation_z(std::f32::consts::FRAC_PI_4)), // 45 degrees
            GlobalTransform::default(),
            Name::new("Parent"),
        ))
        .id();

    app.world_mut().entity_mut(root).add_child(parent);

    let anchor = app
        .world_mut()
        .spawn((
            Node {
                width: Val::Px(100.0),
                height: Val::Px(100.0),
                ..default()
            },
            Transform::default(),
            GlobalTransform::default(),
            Name::new("Anchor"),
        ))
        .id();

    app.world_mut().entity_mut(parent).add_child(anchor);

    // Spawn portal under anchor
    {
        let world = app.world_mut();
        let mut portal_entity = Entity::PLACEHOLDER;

        // We need to use commands to spawn children properly
        let mut system_state = bevy::ecs::system::SystemState::<Commands>::new(world);
        let mut commands = system_state.get_mut(world).unwrap();

        commands.entity(anchor).with_children(|p| {
            portal_entity = portal.spawn(p, &env);
        });

        system_state.apply(world);
        portal_entity
    };

    // Run updates to let layout and portal sync run
    for _ in 0..10 {
        app.update();
    }

    // Verify that the portal content entity has the correct style properties set by sync_portal_positions
    let mut portal_content_q = app
        .world_mut()
        .query_filtered::<(&PortalContent, &Node), With<PortalContent>>();
    let (_, portal_node) = portal_content_q.iter(app.world()).next().unwrap();

    assert_eq!(
        portal_node.left,
        Val::Px(-50.0),
        "Portal node left mismatch"
    );
    assert_eq!(portal_node.top, Val::Px(50.0), "Portal node top mismatch");
}
