use bevy::prelude::*;
use tonarack::{
    core::module::ModuleRegistry,
    modules::lfo::{LfoPlugin, LfoScope, LfoScopePoint},
};

#[test]
fn test_lfo_visual_clipping_bounds() {
    let mut app = App::new();
    app.init_resource::<tonarack::ui::interaction::InteractionState>();
    app.add_plugins(MinimalPlugins);
    app.add_plugins(AssetPlugin::default());
    app.init_asset::<Image>();
    app.init_asset::<TextureAtlasLayout>();
    app.init_asset::<Shader>();
    app.init_asset::<Mesh>();
    app.add_plugins(bevy::text::TextPlugin);

    // Satisfy Bevy 0.19 dependencies
    app.init_resource::<ButtonInput<MouseButton>>();
    app.init_resource::<ButtonInput<KeyCode>>();
    app.init_resource::<Touches>();
    app.add_plugins(bevy::ui::UiPlugin);
    app.insert_resource(bevy::picking::hover::HoverMap::default());
    app.insert_resource(bevy::picking::pointer::PointerMap::default());
    app.insert_resource(PointerState::default());
    app.add_message::<bevy::picking::pointer::PointerInput>();
    app.add_message::<bevy::picking::backend::PointerHits>();
    app.add_message::<bevy::window::CursorMoved>();
    app.add_message::<tonarack::core::events::AppEvent>();

    app.add_plugins(LfoPlugin);

    let mut registry = ModuleRegistry::default();
    registry.register::<tonarack::modules::lfo::LfoModule>();
    app.insert_resource(registry);
    app.init_resource::<tonarack::core::state::TonaRackState>();

    let parent = app.world_mut().spawn(Node::default()).id();

    let scope_container = app
        .world_mut()
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Px(60.0),
                overflow: Overflow::clip(),
                ..default()
            },
            BackgroundColor(Color::BLACK),
        ))
        .id();
    app.world_mut()
        .entity_mut(scope_container)
        .set_parent_in_place(parent);

    let point_id = app
        .world_mut()
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                bottom: Val::Percent(50.0),
                ..default()
            },
            LfoScopePoint { index: 0 },
        ))
        .id();
    app.world_mut()
        .entity_mut(point_id)
        .set_parent_in_place(scope_container);

    let (_producer, consumer) = rtrb::RingBuffer::new(1024);
    let stream = tonarack::modules::visualizer::visualization::AudioVisualizationStream {
        consumer: std::sync::Mutex::new(consumer),
    };

    let stream_entity = app
        .world_mut()
        .spawn((stream, LfoScope { buffer: vec![-2.0] }))
        .id();

    app.world_mut()
        .entity_mut(scope_container)
        .set_parent_in_place(stream_entity);

    app.update();
    app.update();

    let node = app.world().get::<Node>(point_id).unwrap();
    if let Val::Percent(pct) = node.bottom {
        println!("LFO Point percentage with sample -2.0: {pct}%");
        assert!(
            pct >= 0.0,
            "LFO point leaked! pct was {pct}% which is negative"
        );
    } else {
        panic!("Expected Val::Percent");
    }
}
