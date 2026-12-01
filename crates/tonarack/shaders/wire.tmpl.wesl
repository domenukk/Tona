/*! ---
name: wire
description: Anti-aliased cubic Bezier patch-cable UI material with animated signal flow pulses
fallback: required
params:
  - BEZIER_STEPS = u32(4..=128) := 30
  - FLOW_SPEED = f32(0.0..=32.0) := 2.0
test-matrix:
  - { BEZIER_STEPS: 30, FLOW_SPEED: 2.0 }
--- */
import bevy_ui_render::ui_vertex_output::UiVertexOutput;

struct WireMaterial {
    color: vec4<f32>,
    start_point: vec2<f32>,
    control_point_1: vec2<f32>,
    control_point_2: vec2<f32>,
    end_point: vec2<f32>,
    time: f32,
    selected: f32,
    thickness: f32,
    shadow_strength: f32,
    resolution: vec2<f32>,
}

@group(1) @binding(0)
var<uniform> material: WireMaterial;

fn cubic_bezier_discretized(
    pos: vec2<f32>,
    p0: vec2<f32>,
    p1: vec2<f32>,
    p2: vec2<f32>,
    p3: vec2<f32>,
) -> vec2<f32> {
    var min_dist = 1e38;
    var best_t = 0.0;
    let inv_steps = 1.0 / f32(BEZIER_STEPS);

    var prev = p0;
    for (var i: u32 = 1u; i <= BEZIER_STEPS; i = i + 1u) {
        let t = f32(i) * inv_steps;
        let u = 1.0 - t;
        let p_curr = u * u * u * p0
            + 3.0 * u * u * t * p1
            + 3.0 * u * t * t * p2
            + t * t * t * p3;

        let pa = pos - prev;
        let ba = p_curr - prev;
        let denom = dot(ba, ba);
        let h = select(0.0, clamp(dot(pa, ba) / max(denom, 1e-12), 0.0, 1.0), denom > 1e-12);
        let dist = length(pa - ba * h);

        if dist < min_dist {
            min_dist = dist;
            best_t = (f32(i - 1u) + h) * inv_steps;
        }
        prev = p_curr;
    }
    return vec2<f32>(min_dist, best_t);
}

@fragment
fn fragment(mesh: UiVertexOutput) -> @location(0) vec4<f32> {
    let pos = mesh.uv * material.resolution;
    let res = cubic_bezier_discretized(
        pos,
        material.start_point,
        material.control_point_1,
        material.control_point_2,
        material.end_point,
    );
    let dist = res.x;
    let t = res.y;

    let thickness = max(material.thickness, 0.25);
    let aa = max(fwidth(dist), 0.5);

    let alpha = 1.0 - smoothstep(thickness - aa, thickness + aa, dist);
    let shadow_width = thickness * 2.0;
    let shadow_alpha =
        (1.0 - smoothstep(thickness, thickness + shadow_width, dist)) * material.shadow_strength;
    let final_alpha = clamp(alpha + shadow_alpha, 0.0, 1.0);
    if final_alpha < 0.01 {
        return vec4<f32>(0.0);
    }

    var color = material.color.rgb;
    let flow = sin(t * 30.0 - material.time * FLOW_SPEED);
    if flow > 0.9 {
        color = mix(color, vec3<f32>(1.0, 1.0, 1.0), 0.5);
    }
    if material.selected > 0.5 {
        color = mix(color, vec3<f32>(1.0, 0.8, 0.2), 0.5);
    }

    let d_norm = dist / thickness;
    if d_norm < 1.0 {
        color += vec3<f32>(pow(1.0 - d_norm, 3.0) * 0.3);
    }

    return vec4<f32>(color, final_alpha * material.color.a);
}
