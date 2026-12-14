use bevy::{prelude::*, render::render_resource::AsBindGroup, shader::ShaderRef};

#[derive(Asset, TypePath, AsBindGroup, Debug, Clone)]
#[repr(C)]
pub struct WaveformMaterial {
    #[uniform(0)]
    pub color: LinearRgba,
    #[texture(1)]
    #[sampler(2)]
    pub texture: Handle<Image>,
}

const _: () = assert!(crate::shaders::waveform_material::binding_slots::COLOR.binding == 0);
const _: () =
    assert!(crate::shaders::waveform_material::binding_slots::WAVEFORM_TEXTURE.binding == 1);
const _: () =
    assert!(crate::shaders::waveform_material::binding_slots::TEXTURE_SAMPLER.binding == 2);

impl UiMaterial for WaveformMaterial {
    fn fragment_shader() -> ShaderRef {
        crate::shaders::WAVEFORM_SHADER_URI.into()
    }
}

/// Plugin for registering UI materials.
#[derive(Debug)]
pub struct MaterialsPlugin;

impl Plugin for MaterialsPlugin {
    fn build(&self, app: &mut App) {
        crate::shaders::register_embedded_shader(
            app,
            crate::shaders::WAVEFORM_ASSET_PATH,
            crate::shaders::waveform_material::PRECOMPILED_POINTS,
        );
        crate::shaders::register_embedded_shader(
            app,
            crate::shaders::WIRE_ASSET_PATH,
            crate::shaders::wire::PRECOMPILED_POINTS,
        );
        app.add_plugins(UiMaterialPlugin::<WaveformMaterial>::default());
        app.add_plugins(UiMaterialPlugin::<wire::WireMaterial>::default());
    }
}

/// Wire material module.
pub mod wire;
