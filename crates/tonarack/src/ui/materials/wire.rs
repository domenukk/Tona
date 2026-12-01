use bevy::{prelude::*, render::render_resource::AsBindGroup, shader::ShaderRef};

/// Custom material for rendering wire connections.
#[derive(Asset, TypePath, AsBindGroup, Debug, Clone)]
pub struct WireMaterial {
    /// Base color of the wire.
    #[uniform(0)]
    pub color: LinearRgba,
    /// Start point in UV coordinates (0.0 to 1.0).
    #[uniform(0)]
    pub start_point: Vec2,
    /// First Control Point in UV coordinates.
    #[uniform(0)]
    pub control_point_1: Vec2,
    /// Second Control Point in UV coordinates.
    #[uniform(0)]
    pub control_point_2: Vec2,
    /// End point in UV coordinates (0.0 to 1.0).
    #[uniform(0)]
    pub end_point: Vec2,
    /// Animation time.
    #[uniform(0)]
    pub time: f32,
    /// 1.0 if selected, 0.0 otherwise.
    #[uniform(0)]
    pub selected: f32,
    /// Thickness of the wire in UV units (approx).
    #[uniform(0)]
    pub thickness: f32,
    /// Strength of the shadow/ambient occlusion effect.
    #[uniform(0)]
    pub shadow_strength: f32,
    /// Resolution of the container in pixels.
    #[uniform(0)]
    pub resolution: Vec2,
}

impl Default for WireMaterial {
    fn default() -> Self {
        Self {
            color: LinearRgba::from(Color::srgb(0.5, 0.5, 0.5)),
            start_point: Vec2::new(0.0, 0.0),
            control_point_1: Vec2::new(0.3, 0.0),
            control_point_2: Vec2::new(0.7, 1.0),
            end_point: Vec2::new(1.0, 1.0),
            time: 0.0,
            selected: 0.0,
            thickness: 3.0, // Pixel thickness now
            shadow_strength: 0.3,
            resolution: Vec2::new(100.0, 100.0),
        }
    }
}

const _: () = crate::shaders::wire::WireMaterial::assert_host_size::<[u8; 80]>();
const _: () = assert!(crate::shaders::wire::binding_slots::MATERIAL.group == 1);
const _: () = assert!(crate::shaders::wire::binding_slots::MATERIAL.binding == 0);

impl UiMaterial for WireMaterial {
    fn fragment_shader() -> ShaderRef {
        crate::shaders::WIRE_SHADER_URI.into()
    }
}
