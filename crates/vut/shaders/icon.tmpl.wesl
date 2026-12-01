/*! ---
name: icon
description: Resolution-independent analytical 2D SDF vector icon UI material shader
fallback: required
params:
  - MIN_STROKE_WIDTH = f32(0.01..=0.5) := 0.05
  - MAX_STROKE_WIDTH = f32(0.05..=1.0) := 0.24
test-matrix:
  - { MIN_STROKE_WIDTH: 0.05, MAX_STROKE_WIDTH: 0.24 }
--- */
import bevy_ui_render::ui_vertex_output::UiVertexOutput;

//!include "sdf_primitives"

struct IconUniform {
    // Linear RGBA ink color
    color: vec4<f32>,
    // x = glyph_id, y = stroke_width (in [-1, 1] icon space), z = opacity, w = reserved
    params: vec4<f32>,
}

@group(1) @binding(0)
var<uniform> icon: IconUniform;

fn sd_round_box(p: vec2<f32>, half_ext: vec2<f32>, r: f32) -> f32 {
    let q = abs(p) - half_ext + vec2<f32>(r);
    return min(max(q.x, q.y), 0.0) + length(max(q, vec2<f32>(0.0))) - r;
}

fn sd_ring(p: vec2<f32>, center: vec2<f32>, radius: f32, half_stroke: f32) -> f32 {
    return abs(length(p - center) - radius) - half_stroke;
}

fn eval_icon_sdf(p: vec2<f32>, id: i32, sw: f32) -> f32 {
    switch id {
        case 0: {
            let s1 = sd_segment_2d(p, vec2<f32>(-0.56, 0.04), vec2<f32>(-0.14, 0.46));
            let s2 = sd_segment_2d(p, vec2<f32>(-0.14, 0.46), vec2<f32>(0.58, -0.38));
            return min(s1, s2) - sw * 1.15;
        }
        case 1: {
            return sd_segment_2d(p, vec2<f32>(-0.52, 0.0), vec2<f32>(0.52, 0.0)) - sw * 1.15;
        }
        case 2: {
            let h = sd_segment_2d(p, vec2<f32>(-0.54, 0.0), vec2<f32>(0.54, 0.0));
            let v = sd_segment_2d(p, vec2<f32>(0.0, -0.54), vec2<f32>(0.0, 0.54));
            return min(h, v) - sw;
        }
        case 3: {
            let d1 = sd_segment_2d(p, vec2<f32>(-0.46, -0.46), vec2<f32>(0.46, 0.46));
            let d2 = sd_segment_2d(p, vec2<f32>(0.46, -0.46), vec2<f32>(-0.46, 0.46));
            return min(d1, d2) - sw;
        }
        case 4: {
            let l = sd_segment_2d(p, vec2<f32>(-0.48, -0.18), vec2<f32>(0.0, 0.28));
            let r = sd_segment_2d(p, vec2<f32>(0.0, 0.28), vec2<f32>(0.48, -0.18));
            return min(l, r) - sw;
        }
        case 5: {
            let t = sd_segment_2d(p, vec2<f32>(-0.18, -0.48), vec2<f32>(0.28, 0.0));
            let b = sd_segment_2d(p, vec2<f32>(0.28, 0.0), vec2<f32>(-0.18, 0.48));
            return min(t, b) - sw;
        }
        case 6: {
            let t = sd_segment_2d(p, vec2<f32>(0.18, -0.48), vec2<f32>(-0.28, 0.0));
            let b = sd_segment_2d(p, vec2<f32>(-0.28, 0.0), vec2<f32>(0.18, 0.48));
            return min(t, b) - sw;
        }
        case 7: {
            let l = sd_segment_2d(p, vec2<f32>(-0.48, 0.18), vec2<f32>(0.0, -0.28));
            let r = sd_segment_2d(p, vec2<f32>(0.0, -0.28), vec2<f32>(0.48, 0.18));
            return min(l, r) - sw;
        }
        case 8: {
            let ring = sd_ring(p, vec2<f32>(-0.10, -0.10), 0.40, sw * 0.9);
            let handle = sd_segment_2d(p, vec2<f32>(0.20, 0.20), vec2<f32>(0.58, 0.58)) - sw;
            return min(ring, handle);
        }
        case 9: {
            let roof_l = sd_segment_2d(p, vec2<f32>(-0.62, -0.02), vec2<f32>(0.0, -0.58));
            let roof_r = sd_segment_2d(p, vec2<f32>(0.0, -0.58), vec2<f32>(0.62, -0.02));
            let wall_l = sd_segment_2d(p, vec2<f32>(-0.44, -0.06), vec2<f32>(-0.44, 0.56));
            let wall_r = sd_segment_2d(p, vec2<f32>(0.44, -0.06), vec2<f32>(0.44, 0.56));
            let floor_s = sd_segment_2d(p, vec2<f32>(-0.44, 0.56), vec2<f32>(0.44, 0.56));
            let d = min(min(min(roof_l, roof_r), min(wall_l, wall_r)), floor_s);
            return d - sw * 0.92;
        }
        case 10: {
            let q = abs(p) - vec2<f32>(0.33, 0.33);
            return abs(sd_round_box(q, vec2<f32>(0.22, 0.22), 0.07)) - sw * 0.72;
        }
        case 11: {
            let t1 = sd_segment_2d(p, vec2<f32>(-0.58, -0.42), vec2<f32>(0.58, -0.42)) - sw * 0.72;
            let t2 = sd_segment_2d(p, vec2<f32>(-0.58, 0.0), vec2<f32>(0.58, 0.0)) - sw * 0.72;
            let t3 = sd_segment_2d(p, vec2<f32>(-0.58, 0.42), vec2<f32>(0.58, 0.42)) - sw * 0.72;
            let k1 = length(p - vec2<f32>(-0.18, -0.42)) - 0.16;
            let k2 = length(p - vec2<f32>(0.24, 0.0)) - 0.16;
            let k3 = length(p - vec2<f32>(-0.08, 0.42)) - 0.16;
            return min(min(min(t1, t2), t3), min(min(k1, k2), k3));
        }
        case 12: {
            let core = sd_ring(p, vec2<f32>(0.0), 0.26, sw * 0.85);
            let ap = abs(p);
            let r_hv = min(
                sd_segment_2d(ap, vec2<f32>(0.46, 0.0), vec2<f32>(0.64, 0.0)),
                sd_segment_2d(ap, vec2<f32>(0.0, 0.46), vec2<f32>(0.0, 0.64)),
            ) - sw * 0.78;
            let r_dg = sd_segment_2d(ap, vec2<f32>(0.33, 0.33), vec2<f32>(0.46, 0.46)) - sw * 0.78;
            return min(core, min(r_hv, r_dg));
        }
        case 13: {
            let outer = length(p - vec2<f32>(-0.04, 0.04)) - 0.52;
            let cut = length(p - vec2<f32>(0.22, -0.20)) - 0.44;
            return max(outer, -cut);
        }
        case 14: {
            let top_a = sd_segment_2d(p, vec2<f32>(0.0, -0.54), vec2<f32>(0.60, -0.18));
            let top_b = sd_segment_2d(p, vec2<f32>(0.60, -0.18), vec2<f32>(0.0, 0.16));
            let top_c = sd_segment_2d(p, vec2<f32>(0.0, 0.16), vec2<f32>(-0.60, -0.18));
            let top_d = sd_segment_2d(p, vec2<f32>(-0.60, -0.18), vec2<f32>(0.0, -0.54));
            let bot_l = sd_segment_2d(p, vec2<f32>(-0.58, 0.14), vec2<f32>(0.0, 0.48));
            let bot_r = sd_segment_2d(p, vec2<f32>(0.0, 0.48), vec2<f32>(0.58, 0.14));
            let d = min(min(min(top_a, top_b), min(top_c, top_d)), min(bot_l, bot_r));
            return d - sw * 0.82;
        }
        default: {
            return length(p) - 0.28;
        }
    }
}

@fragment
fn fragment(in: UiVertexOutput) -> @location(0) vec4<f32> {
    let p = (in.uv - vec2<f32>(0.5)) * 2.0;
    let id = i32(round(icon.params.x));
    let sw = clamp(icon.params.y, MIN_STROKE_WIDTH, MAX_STROKE_WIDTH);
    let dist = eval_icon_sdf(p, id, sw);
    let min_px = max(min(in.size.x, in.size.y), 4.0);
    let aa = max(fwidth(dist), 2.2 / min_px);
    let alpha = (1.0 - smoothstep(-aa * 0.65, aa * 0.65, dist)) * icon.color.a * icon.params.z;
    if alpha <= 0.002 {
        return vec4<f32>(0.0);
    }
    return vec4<f32>(icon.color.rgb, alpha);
}
