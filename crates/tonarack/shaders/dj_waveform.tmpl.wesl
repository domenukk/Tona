/*! ---
name: dj_waveform
description: Three-band RGB frequency-colored DJ deck waveform with live playhead UI material shader
fallback: required
params:
  - AA_EDGE = f32(0.001..=0.25) := 0.02
  - PLAYHEAD_HALF_WIDTH = f32(0.0005..=0.05) := 0.005
test-matrix:
  - { AA_EDGE: 0.02, PLAYHEAD_HALF_WIDTH: 0.005 }
--- */
import bevy_ui_render::ui_vertex_output::UiVertexOutput;

@group(1) @binding(0)
var<uniform> playhead: f32;
@group(1) @binding(1)
var texture_lows: texture_2d<f32>;
@group(1) @binding(2)
var texture_mids: texture_2d<f32>;
@group(1) @binding(3)
var texture_highs: texture_2d<f32>;
@group(1) @binding(4)
var texture_sampler: sampler;

@fragment
fn fragment(in: UiVertexOutput) -> @location(0) vec4<f32> {
    let uv = in.uv;
    let dist = abs(uv.y - 0.5) * 2.0;

    let low_val = textureSampleLevel(texture_lows, texture_sampler, uv, 0.0).r;
    let mid_val = textureSampleLevel(texture_mids, texture_sampler, uv, 0.0).r;
    let high_val = textureSampleLevel(texture_highs, texture_sampler, uv, 0.0).r;

    let low_alpha = 1.0 - smoothstep(low_val - AA_EDGE, low_val + AA_EDGE, dist);
    let mid_alpha = 1.0 - smoothstep(mid_val - AA_EDGE, mid_val + AA_EDGE, dist);
    let high_alpha = 1.0 - smoothstep(high_val - AA_EDGE, high_val + AA_EDGE, dist);

    let color_low = vec3<f32>(1.0, 0.2, 0.2);
    let color_mid = vec3<f32>(0.2, 1.0, 0.2);
    let color_high = vec3<f32>(0.2, 0.2, 1.0);

    let final_color = clamp(
        color_low * low_alpha + color_mid * mid_alpha + color_high * high_alpha,
        vec3<f32>(0.0),
        vec3<f32>(1.0),
    );

    let is_playhead = step(abs(uv.x - playhead), PLAYHEAD_HALF_WIDTH);
    let final_rgb = mix(final_color, vec3<f32>(1.0, 1.0, 1.0), is_playhead);
    let alpha = max(max(max(low_alpha, mid_alpha), high_alpha), is_playhead);

    return vec4<f32>(final_rgb, alpha);
}
