/*! ---
name: tonarack_background
description: Period-locked audio-reactive drafting-grid and telemetry-wave 2D studio background shader
fallback: required
params:
  - MINOR_SPACING_PX = f32(4.0..=128.0) := 24.0
  - MAJOR_SPACING_PX = f32(16.0..=512.0) := 120.0
  - ENERGY_NORM_SCALE = f32(1.0..=256.0) := 25.0
test-matrix:
  - { MINOR_SPACING_PX: 24.0, MAJOR_SPACING_PX: 120.0, ENERGY_NORM_SCALE: 25.0 }
--- */
import bevy_sprite_render::mesh2d::vertex_output::VertexOutput;

//!include "ign_noise"

struct TonaRackBackgroundMaterial {
    color_a: vec4<f32>,
    color_b: vec4<f32>,
    color_c: vec4<f32>,
    energy_bass: f32,
    energy_mid: f32,
    energy_high: f32,
    time: f32,
    resolution: vec2<f32>,
    padding: vec2<f32>,
}

@group(2) @binding(0)
var<uniform> material: TonaRackBackgroundMaterial;

@fragment
fn fragment(mesh: VertexOutput) -> @location(0) vec4<f32> {
    let res = max(material.resolution, vec2<f32>(1.0, 1.0));
    let px = mesh.position.xy;
    let screen_uv = px / res;
    var uv = screen_uv * 2.0 - 1.0;
    uv.x *= res.x / res.y;

    // Wrapped time in [0, 40 * pi): every harmonic is an exact integer multiple of 0.05 rad/s.
    let t = material.time;
    let dark_mix = clamp(material.padding.x, 0.0, 1.0);
    let base_mat = mix(
        vec3<f32>(0.680, 0.687, 0.666),
        vec3<f32>(0.0066, 0.0076, 0.0098),
        dark_mix,
    );
    let dot_ink = mix(
        vec3<f32>(0.505, 0.518, 0.502),
        vec3<f32>(0.0195, 0.0230, 0.0305),
        dark_mix,
    );
    let cross_ink = mix(
        vec3<f32>(0.345, 0.358, 0.345),
        vec3<f32>(0.0410, 0.0480, 0.0640),
        dark_mix,
    );

    let bass_norm = clamp(material.energy_bass / ENERGY_NORM_SCALE, 0.0, 1.0);
    let mid_norm = clamp(material.energy_mid / ENERGY_NORM_SCALE, 0.0, 1.0);
    let high_norm = clamp(material.energy_high / ENERGY_NORM_SCALE, 0.0, 1.0);

    var mat_color = base_mat;
    if bass_norm > 0.0 || mid_norm > 0.0 || high_norm > 0.0 {
        let origin_bass = vec2<f32>(sin(t * 0.15) * 0.14, cos(t * 0.10) * 0.10);
        let r_bass = length(uv - origin_bass);
        let wave_bass = pow(0.5 + 0.5 * cos(r_bass * 16.0 - t * 0.80), 6.0) * exp(-r_bass * 1.25);

        let origin_mid = vec2<f32>(cos(t * 0.25) * 0.18, sin(t * 0.20) * 0.12);
        let r_mid = length(uv - origin_mid);
        let wave_mid = pow(0.5 + 0.5 * cos(r_mid * 22.0 - t * 1.20), 6.0) * exp(-r_mid * 1.35);

        let origin_high = vec2<f32>(sin(t * 0.35) * 0.22, cos(t * 0.30) * 0.15);
        let r_high = length(uv - origin_high);
        let wave_high = pow(0.5 + 0.5 * cos(r_high * 28.0 - t * 1.60), 6.0) * exp(-r_high * 1.45);

        let ice_accent = mix(material.color_a.rgb, material.color_b.rgb, 0.45)
            + vec3<f32>(0.10, 0.18, 0.24);
        let tint_cobalt = material.color_a.rgb - base_mat;
        let tint_ice = ice_accent - base_mat;
        let tint_orange = material.color_c.rgb - base_mat;

        let wave_scale = mix(1.0, 0.35, dark_mix);
        let raw_delta = (tint_cobalt * (wave_bass * bass_norm * 0.024)
            + tint_ice * (wave_mid * mid_norm * 0.020)
            + tint_orange * (wave_high * high_norm * 0.018))
            * wave_scale;
        let max_delta = mix(0.025, 0.008, dark_mix);
        let telemetry_delta = clamp(raw_delta, vec3<f32>(-max_delta), vec3<f32>(max_delta));
        mat_color = base_mat + telemetry_delta;
    }

    let cell_minor = (fract(px / MINOR_SPACING_PX + 0.5) - 0.5) * MINOR_SPACING_PX;
    let cell_major = (fract(px / MAJOR_SPACING_PX + 0.5) - 0.5) * MAJOR_SPACING_PX;

    let major_clearance = smoothstep(3.2, 4.8, length(cell_major));
    let dot_mask = (1.0 - smoothstep(0.75, 1.55, length(cell_minor))) * major_clearance;

    let ax = abs(cell_major.x);
    let ay = abs(cell_major.y);
    let arm_h = (1.0 - smoothstep(0.35, 0.95, ay)) * (1.0 - smoothstep(3.15, 3.85, ax));
    let arm_v = (1.0 - smoothstep(0.35, 0.95, ax)) * (1.0 - smoothstep(3.15, 3.85, ay));
    let cross_mask = max(arm_h, arm_v);

    var final_color = mix(mat_color, dot_ink, dot_mask);
    final_color = mix(final_color, cross_ink, cross_mask);

    let corner_dim = 1.0 - 0.026 * smoothstep(0.85, 1.65, length(screen_uv * 2.0 - 1.0));
    final_color *= corner_dim;

    let dither = (ign_noise(floor(px)) - 0.5) * 0.0006;
    final_color = clamp(final_color + vec3<f32>(dither), vec3<f32>(0.0), vec3<f32>(1.0));

    return vec4<f32>(final_color, 1.0);
}
