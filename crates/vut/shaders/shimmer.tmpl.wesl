/*! ---
name: shimmer
description: Analytical rounded-rect SDF GPU diagonal shimmer material for loading skeletons and highlights
fallback: required
params:
  - SHEEN_SLOPE_Y = f32(0.0..=1.0) := 0.22
test-matrix:
  - { SHEEN_SLOPE_Y: 0.22 }
--- */
import bevy_ui_render::ui_vertex_output::UiVertexOutput;

//!include "sdf_primitives"

struct ShimmerUniform {
    base_color: vec4<f32>,
    sheen_color: vec4<f32>,
    // x = phase [0..1], y = band_half_width, z = sheen_strength [0..1], w = opacity [0..1]
    params: vec4<f32>,
}

@group(1) @binding(0)
var<uniform> mat: ShimmerUniform;

@fragment
fn fragment(in: UiVertexOutput) -> @location(0) vec4<f32> {
    let half_size = max(in.size * 0.5, vec2<f32>(1.0));
    let local_p = (in.uv - vec2<f32>(0.5)) * in.size;
    let dist = sd_rounded_box_4(local_p, half_size, in.border_radius_x);
    let aa = max(fwidth(dist), 0.75);
    let mask = 1.0 - smoothstep(-aa, aa, dist);
    if mask <= 0.001 {
        return vec4<f32>(0.0);
    }

    let strength = clamp(mat.params.z, 0.0, 1.0);
    var rgb = mat.base_color.rgb;
    if strength > 0.001 {
        let half_w = max(mat.params.y, 0.06);
        let span = 1.0 + SHEEN_SLOPE_Y + half_w * 2.4;
        let center = -half_w * 1.2 + clamp(mat.params.x, 0.0, 1.0) * span;
        let proj = in.uv.x + in.uv.y * SHEEN_SLOPE_Y;
        let d = abs(proj - center) / half_w;
        // C2-smooth cubic Hermite bell (`smoothstep(1.0, 0.0, d)^2`) for restrained silk sheen.
        let bell = 1.0 - smoothstep(0.0, 1.0, d);
        let wave = bell * bell * strength;
        rgb = mix(rgb, mat.sheen_color.rgb, wave);
    }

    return vec4<f32>(rgb, mat.base_color.a * mask * clamp(mat.params.w, 0.0, 1.0));
}
