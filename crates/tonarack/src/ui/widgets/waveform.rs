use bevy::{
    prelude::*, reflect::TypePath, render::render_resource::AsBindGroup, shader::ShaderRef,
};

const _: () = assert!(crate::shaders::dj_waveform::binding_slots::PLAYHEAD.binding == 0);
const _: () = assert!(crate::shaders::dj_waveform::binding_slots::TEXTURE_LOWS.binding == 1);
const _: () = assert!(crate::shaders::dj_waveform::binding_slots::TEXTURE_MIDS.binding == 2);
const _: () = assert!(crate::shaders::dj_waveform::binding_slots::TEXTURE_HIGHS.binding == 3);
const _: () = assert!(crate::shaders::dj_waveform::binding_slots::TEXTURE_SAMPLER.binding == 4);

#[derive(AsBindGroup, Asset, TypePath, Debug, Clone)]
pub struct DjWaveformMaterial {
    #[uniform(0)]
    pub playhead: f32,
    #[texture(1)]
    #[sampler(4)]
    pub texture_lows: Handle<Image>,
    #[texture(2)]
    pub texture_mids: Handle<Image>,
    #[texture(3)]
    pub texture_highs: Handle<Image>,
}

impl UiMaterial for DjWaveformMaterial {
    fn fragment_shader() -> ShaderRef {
        crate::shaders::DJ_WAVEFORM_SHADER_URI.into()
    }
}

#[derive(Debug)]
pub struct DjWaveformPlugin;

impl Plugin for DjWaveformPlugin {
    fn build(&self, app: &mut App) {
        crate::shaders::register_embedded_shader(
            app,
            crate::shaders::DJ_WAVEFORM_ASSET_PATH,
            crate::shaders::dj_waveform::PRECOMPILED_POINTS,
        );
        app.add_plugins(UiMaterialPlugin::<DjWaveformMaterial>::default());
    }
}
