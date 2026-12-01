use bevy::prelude::*;
use tonarack::ui::materials::{MaterialsPlugin, WaveformMaterial};

#[test]
fn test_waveform_material_registration() {
    let mut app = App::new();
    app.init_resource::<tonarack::ui::interaction::InteractionState>();
    app.add_plugins(MinimalPlugins);
    app.add_plugins(AssetPlugin::default());
    app.init_asset::<Shader>();
    app.add_plugins(MaterialsPlugin);

    // Verify that the material asset was registered
    assert!(app.world().contains_resource::<Assets<WaveformMaterial>>());
}

#[test]
fn test_waveform_material_properties() {
    let mut app = App::new();
    app.init_resource::<tonarack::ui::interaction::InteractionState>();
    app.add_plugins(MinimalPlugins);
    app.add_plugins(AssetPlugin::default());
    app.init_asset::<Shader>();
    app.add_plugins(MaterialsPlugin);

    let image_handle = Handle::<Image>::default();

    let mut materials = app.world_mut().resource_mut::<Assets<WaveformMaterial>>();
    let handle = materials.add(WaveformMaterial {
        color: LinearRgba::new(1.0, 0.0, 0.0, 1.0),
        texture: image_handle.clone(),
    });

    let material = materials.get(&handle).unwrap();
    assert_eq!(material.color, LinearRgba::new(1.0, 0.0, 0.0, 1.0));
    assert_eq!(material.texture, image_handle);
}
