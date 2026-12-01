/*! ---
name: inset_shadow
description: Analytical rounded-rect SDF inset inner-shadow material for recessed UI controls
fallback: required
params:
  - MIN_BLUR_PX = f32(0.25..=16.0) := 1.0
test-matrix:
  - { MIN_BLUR_PX: 1.0 }
--- */
import bevy_ui_render::ui_vertex_output::UiVertexOutput;

//!include "sdf_primitives"

struct InsetShadowUniform {
    fill: vec4<f32>,
    shadow_color: vec4<f32>,
    highlight_color: vec4<f32>,
    // x = offset_x, y = offset_y, z = blur_px, w = opacity
    params: vec4<f32>,
}

@group(1) @binding(0)
var<uniform> mat: InsetShadowUniform;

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

    let blur = max(mat.params.z, MIN_BLUR_PX);
    var rgb = mat.fill.rgb;
    // Exact Euclidean 1-Lipschitz bound: |d(p +/- offset) - d(p)| <= length(offset),
    // guaranteeing both shifted SDFs stay <= -blur (zero smoothstep output) when skipped.
    let reach = blur + length(mat.params.xy) + 1.0;
    if dist > -reach {
        let shifted_d = sd_rounded_box_4(local_p - mat.params.xy, half_size, in.border_radius_x);
        let inner_shadow = smoothstep(-blur, 0.5, shifted_d);

        let hi_d = sd_rounded_box_4(local_p + mat.params.xy, half_size, in.border_radius_x);
        let inner_hi = smoothstep(-blur * 0.65, 0.5, hi_d) * (1.0 - inner_shadow);

        rgb = mix(rgb, mat.shadow_color.rgb, inner_shadow * mat.shadow_color.a);
        rgb = mix(rgb, mat.highlight_color.rgb, inner_hi * mat.highlight_color.a);
    }

    return vec4<f32>(rgb, mat.fill.a * mask * mat.params.w);
}
