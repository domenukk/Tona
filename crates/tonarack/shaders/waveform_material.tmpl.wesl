/*! ---
name: waveform_material
description: Symmetric anti-aliased audio sample waveform UI material shader
fallback: required
params:
  - AA_EDGE = f32(0.001..=0.25) := 0.01
test-matrix:
  - { AA_EDGE: 0.01 }
--- */
import bevy_ui_render::ui_vertex_output::UiVertexOutput;

@group(1) @binding(0)
var<uniform> color: vec4<f32>;
@group(1) @binding(1)
var waveform_texture: texture_2d<f32>;
@group(1) @binding(2)
var texture_sampler: sampler;

@fragment
fn fragment(in: UiVertexOutput) -> @location(0) vec4<f32> {
    let amp = textureSampleLevel(waveform_texture, texture_sampler, in.uv, 0.0).r;
    let dist = abs(in.uv.y - 0.5) * 2.0;
    let alpha = 1.0 - smoothstep(amp - AA_EDGE, amp + AA_EDGE, dist);
    let bg_color = vec4<f32>(color.rgb * 0.1, 0.2);
    return mix(bg_color, color, alpha);
}
