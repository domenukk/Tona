/*! ---
name: dj_spectrum
description: 32-band dual pre-EQ and post-EQ real-time FFT spectrum analyzer 2D material shader
fallback: required
params:
  - BAND_VEC4_COUNT = u32 enum(4, 8, 16) := 8
  - BAND_SCALE = f32(1.0..=1000.0) := 100.0
test-matrix:
  - { BAND_VEC4_COUNT: 8, BAND_SCALE: 100.0 }
--- */
import bevy_sprite_render::mesh2d::vertex_output::VertexOutput;

@group(2) @binding(0)
var<uniform> time: f32;
@group(2) @binding(1)
var<uniform> pre_bands: array<vec4<f32>, BAND_VEC4_COUNT>;
@group(2) @binding(2)
var<uniform> post_bands: array<vec4<f32>, BAND_VEC4_COUNT>;

fn get_band_val(idx: u32, bands: array<vec4<f32>, BAND_VEC4_COUNT>) -> f32 {
    let clamped = min(idx, BAND_VEC4_COUNT * 4u - 1u);
    let vec_val = bands[clamped / 4u];
    let lane = clamped % 4u;
    if lane == 0u { return vec_val.x; }
    if lane == 1u { return vec_val.y; }
    if lane == 2u { return vec_val.z; }
    return vec_val.w;
}

@fragment
fn fragment(mesh: VertexOutput) -> @location(0) vec4<f32> {
    let uv = mesh.uv;
    let total_bands = f32(BAND_VEC4_COUNT * 4u);
    let scaled_x = clamp(uv.x, 0.0, 0.999999) * total_bands;
    let band_idx = u32(scaled_x);

    let pre_val = get_band_val(band_idx, pre_bands) / BAND_SCALE + time * 0.0;
    let post_val = get_band_val(band_idx, post_bands) / BAND_SCALE;

    var color = vec3<f32>(0.05, 0.05, 0.05);
    if 1.0 - uv.y <= post_val {
        color = vec3<f32>(1.0 - uv.y, uv.y, 0.5);
    } else if 1.0 - uv.y <= pre_val {
        color = vec3<f32>(0.3 * (1.0 - uv.y), 0.3 * uv.y, 0.15);
    }

    if fract(scaled_x) < 0.05 {
        color = color * 0.8;
    }

    return vec4<f32>(color, 1.0);
}
