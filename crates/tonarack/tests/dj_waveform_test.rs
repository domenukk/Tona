use bevy::prelude::*;
use tonarack::ui::widgets::waveform::{DjWaveformMaterial, DjWaveformPlugin};

#[test]
fn test_dj_waveform_material_registration() {
    let mut app = App::new();
    app.add_plugins(MinimalPlugins);
    app.add_plugins(AssetPlugin::default());
    app.init_asset::<Shader>();
    app.add_plugins(DjWaveformPlugin);

    // Verify that the material asset was registered
    assert!(
        app.world()
            .contains_resource::<Assets<DjWaveformMaterial>>()
    );
}

#[test]
fn test_dj_waveform_material_properties() {
    let mut app = App::new();
    app.add_plugins(MinimalPlugins);
    app.add_plugins(AssetPlugin::default());
    app.init_asset::<Shader>();
    app.add_plugins(DjWaveformPlugin);

    let image_handle = Handle::<Image>::default();

    let mut materials = app.world_mut().resource_mut::<Assets<DjWaveformMaterial>>();
    let handle = materials.add(DjWaveformMaterial {
        playhead: 0.75,
        texture_lows: image_handle.clone(),
        texture_mids: image_handle.clone(),
        texture_highs: image_handle.clone(),
    });

    let material = materials.get(&handle).unwrap();
    assert_eq!(material.playhead, 0.75);
    assert_eq!(material.texture_lows, image_handle);
    assert_eq!(material.texture_mids, image_handle);
    assert_eq!(material.texture_highs, image_handle);
}
