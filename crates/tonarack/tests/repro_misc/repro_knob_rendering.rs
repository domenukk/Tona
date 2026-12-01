use bevy::prelude::*;
use tonarack::ui::{
    materials::MaterialsPlugin,
    widgets::knob::{Knob, KnobPlugin},
};

#[test]
fn test_knob_rendering() {
    let mut app = App::new();
    app.init_resource::<tonarack::ui::interaction::InteractionState>();
    app.add_plugins(MinimalPlugins);
    app.add_plugins(AssetPlugin::default());
    app.init_asset::<Shader>();
    app.init_asset::<Mesh>();
    app.init_resource::<tonarack::core::state::TonaRackState>();
    app.add_message::<tonarack::core::events::AppEvent>();
    app.add_plugins(MaterialsPlugin);
    app.add_plugins(KnobPlugin);

    // Spawn a knob
    let root = app.world_mut().spawn(Node::default()).id();

    app.world_mut().entity_mut(root).with_children(|p| {
        p.spawn((
            Node {
                width: Val::Px(32.0),
                height: Val::Px(32.0),
                ..default()
            },
            Knob {
                label: "Test".to_string(),
                param_name: "test".to_string(),
                min: 0.0,
                max: 1.0,
                value: 0.5,
                effective_value: 0.5,
                default_value: 0.5,
            },
        ));
    });

    app.update();

    // Check Visibility
    let mut vis_query = app
        .world_mut()
        .query::<(&Knob, &Visibility, &ViewVisibility, &InheritedVisibility)>();
    if let Some((_, vis, view_vis, inherited)) = vis_query.iter(app.world()).next() {
        println!("Knob Vis: {vis:?}, ViewVis: {view_vis:?}, Inherited: {inherited:?}");
        assert_eq!(vis, &Visibility::Inherited);
        // We can't easily check ViewVisibility without a Camera and extraction,
        // but we can ensure it's not Hidden.
    }
}
