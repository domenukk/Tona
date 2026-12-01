/*! ---
name: contour
description: Analytical 2D SDF stylized contour UI material with OKLab gradients, scanlines, halftone, strokes, and drop shadows
fallback: required
# ContourKind::Rect and ContourKind::Ribbon discriminants shared with `contour_sdf`:
consts:
  - RECT_KIND_ID = i32 := 0
  - RIBBON_KIND_ID = i32 := 10
--- */
import bevy_ui_render::ui_vertex_output::UiVertexOutput;
import vut::surfaces::contour::contour_sdf::eval_contour_sdf;

//!include "math_consts"

struct StyledContourUniform {
    fill: vec4<f32>,
    // 3-stop gradient pre-converted to perceptual OKLab (L, a, b, alpha) on CPU.
    grad_start: vec4<f32>,
    grad_mid: vec4<f32>,
    grad_end: vec4<f32>,
    // x = gradient_mode (0=flat, 1=linear, 2=radial, 3=conic, 4=aurora, 5=caustic, 6=pulse),
    // y = mid_stop (0.05..0.95), zw = (cos(angle), sin(angle)) or (center_u, center_v)
    gradient_cfg: vec4<f32>,
    // x = contour_kind_id (0..=15), y = opacity (0..=1), z = scanline_opacity, w = scanline_pitch_px
    contour_info: vec4<f32>,
    // Contour SDF parameters [p0, p1, p2, p3]
    contour_params: vec4<f32>,
    pattern_tint: vec4<f32>,
    // x = halftone_opacity, y = halftone_pitch_px, z = outer_halo_px, w = neon_glow_px
    pattern_glow: vec4<f32>,
    shadow_color: vec4<f32>,
    // x = shadow_offset_x, y = shadow_offset_y, z = shadow_blur_px, w = shader_phase_secs
    shadow_params: vec4<f32>,
    stroke_color: vec4<f32>,
    pinstripe_color: vec4<f32>,
    neon_color: vec4<f32>,
    // x = stroke_width_px, y = pinstripe_width_px, z = pinstripe_inset_px, w = reserved
    rim_params: vec4<f32>,
    // Directional normalized edge alpha feathering: (left, right, top, bottom) in 0.0..=1.0
    edge_fade: vec4<f32>,
}

@group(1) @binding(0)
var<uniform> mat: StyledContourUniform;

fn oklab_to_linear(lab: vec3<f32>) -> vec3<f32> {
    let l_ = lab.x + 0.3963377774 * lab.y + 0.2158037573 * lab.z;
    let m_ = lab.x - 0.1055613458 * lab.y - 0.0638541728 * lab.z;
    let s_ = lab.x - 0.0894841775 * lab.y - 1.2914855480 * lab.z;
    let l = l_ * l_ * l_;
    let m = m_ * m_ * m_;
    let s = s_ * s_ * s_;
    return max(vec3<f32>(
        4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s,
        -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s,
        -0.0041960863 * l - 0.7034186147 * m + 1.7076147010 * s,
    ), vec3<f32>(0.0));
}

fn mix_oklab_rgba(a: vec4<f32>, b: vec4<f32>, t: f32) -> vec4<f32> {
    let lab = mix(a, b, t);
    return vec4<f32>(oklab_to_linear(lab.xyz), lab.w);
}

fn eval_three_stops(t_raw: f32) -> vec4<f32> {
    let t = clamp(t_raw, 0.0, 1.0);
    let mid = clamp(mat.gradient_cfg.y, 0.05, 0.95);
    if t <= mid {
        return mix_oklab_rgba(mat.grad_start, mat.grad_mid, t / mid);
    }
    return mix_oklab_rgba(mat.grad_mid, mat.grad_end, (t - mid) / max(1.0 - mid, 1e-4));
}

fn eval_fill_color(uv: vec2<f32>) -> vec4<f32> {
    let mode = i32(round(mat.gradient_cfg.x));
    if mode <= 0 {
        return mat.fill;
    }
    let phase = mat.shadow_params.w;

    // 1 = CSS linear-gradient(angle, stop0, stop1, stop2)
    if mode == 1 {
        let dir = vec2<f32>(mat.gradient_cfg.z, mat.gradient_cfg.w);
        let proj = dot(uv - vec2<f32>(0.5), dir) + 0.5;
        return eval_three_stops(proj);
    }

    // 2 = CSS radial-gradient(circle at center_uv, inner, mid, outer)
    if mode == 2 {
        let center = clamp(mat.gradient_cfg.zw, vec2<f32>(0.0), vec2<f32>(1.0));
        let d = length(uv - center) * 2.0;
        return eval_three_stops(d);
    }

    // 3 = CSS conic-gradient(from angle, stop0, stop1, stop2)
    if mode == 3 {
        let dir = vec2<f32>(mat.gradient_cfg.z, mat.gradient_cfg.w);
        let rel = uv - vec2<f32>(0.5);
        let rot = vec2<f32>(
            rel.x * dir.x + rel.y * dir.y,
            -rel.x * dir.y + rel.y * dir.x,
        );
        let ang = fract(atan2(rot.y, rot.x) / TAU + 0.5 - phase * 0.08);
        return eval_three_stops(ang);
    }

    // 4 = Animated Aurora / silk mesh-gradient shader in perceptual OKLab
    if mode == 4 {
        let center = clamp(mat.gradient_cfg.zw, vec2<f32>(0.0), vec2<f32>(1.0));
        let p = (uv - center) * 2.4;
        let w0 = sin(p.x * 1.9 + phase * 0.85 + cos(p.y * 1.7 - phase * 0.62));
        let w1 = cos(p.y * 2.1 - phase * 0.74 + sin((p.x + p.y) * 1.5 + phase * 0.53));
        let t = 0.5 + 0.28 * w0 + 0.22 * w1;
        return eval_three_stops(t);
    }

    // 5 = Animated liquid caustic & specular wave shader
    if mode == 5 {
        let dir = vec2<f32>(mat.gradient_cfg.z, mat.gradient_cfg.w);
        let base_t = clamp(dot(uv - vec2<f32>(0.5), dir) + 0.5, 0.0, 1.0);
        var q = (uv - vec2<f32>(0.5)) * 3.4;
        q += vec2<f32>(sin(q.y * 1.5 + phase * 0.9), cos(q.x * 1.4 - phase * 0.75)) * 0.45;
        let fold = abs(sin(q.x + cos(q.y - phase * 0.65)) * cos(q.y + sin(q.x + phase * 0.82)));
        let caustic = pow(clamp(1.0 - fold, 0.0, 1.0), 2.8) * 0.24;
        let wave = exp(-pow((fract(base_t - phase * 0.18) - 0.5) * 4.2, 2.0)) * 0.14;
        let col = eval_three_stops(clamp(base_t + caustic * 0.45, 0.0, 1.0));
        return vec4<f32>(min(col.rgb + vec3<f32>(caustic * 0.35 + wave), vec3<f32>(1.4)), col.a);
    }

    // 6 = Animated radial pulse-ring shader
    let center = clamp(mat.gradient_cfg.zw, vec2<f32>(0.0), vec2<f32>(1.0));
    let r = length(uv - center) * 2.0;
    let ring = 0.5 + 0.5 * sin(r * 7.5 - phase * 2.2);
    let pulse = pow(ring, 3.0) * 0.22 * (1.0 - smoothstep(0.75, 1.15, r));
    let col = eval_three_stops(clamp(r - pulse * 0.35, 0.0, 1.0));
    return vec4<f32>(min(col.rgb + mat.grad_mid.w * pulse * vec3<f32>(0.22), vec3<f32>(1.4)), col.a);
}

fn eval_edge_fade(uv: vec2<f32>) -> f32 {
    let ef = clamp(mat.edge_fade, vec4<f32>(0.0), vec4<f32>(1.0));
    if (ef.x + ef.y + ef.z + ef.w) <= 1e-4 {
        return 1.0;
    }
    let a_l = select(1.0, smoothstep(0.0, max(ef.x, 1e-4), uv.x), ef.x > 1e-4);
    let a_r = select(1.0, smoothstep(0.0, max(ef.y, 1e-4), 1.0 - uv.x), ef.y > 1e-4);
    let a_t = select(1.0, smoothstep(0.0, max(ef.z, 1e-4), uv.y), ef.z > 1e-4);
    let a_b = select(1.0, smoothstep(0.0, max(ef.w, 1e-4), 1.0 - uv.y), ef.w > 1e-4);
    return a_l * a_r * a_t * a_b;
}

@fragment
fn fragment(in: UiVertexOutput) -> @location(0) vec4<f32> {
    let kind_id = i32(round(mat.contour_info.x));
    let halo = max(mat.pattern_glow.z, 0.0);
    let active_shadow = mat.shadow_color.a > 0.001;

    // Coherent fast path for plain/gradient/edge-faded rectangular surfaces and HUD scrims:
    // skips shadow-inset projection, SDF dispatch, `fwidth`, pattern, stroke, and shadow passes.
    if kind_id == RECT_KIND_ID
        && !active_shadow
        && halo <= 0.1
        && mat.contour_info.z <= 0.001
        && mat.pattern_glow.x <= 0.001
        && mat.pattern_glow.w <= 0.1
        && mat.rim_params.x <= 0.05
        && mat.rim_params.y <= 0.05
    {
        let uv = clamp(in.uv, vec2<f32>(0.0), vec2<f32>(1.0));
        let fill = eval_fill_color(uv);
        let out_a = fill.a * mat.contour_info.y * eval_edge_fade(uv);
        // Branchless `select` avoids a non-uniform early `return` before `fwidth(dist)` below
        // (required by W3C WebGPU WGSL uniformity analysis in Chrome Dawn / Tint).
        return select(vec4<f32>(fill.rgb, out_a), vec4<f32>(0.0), out_a <= 0.001);
    }

    let node_size = max(in.size, vec2<f32>(2.0));
    let s_blur = select(0.0, max(mat.shadow_params.z, 0.0), active_shadow);
    let s_off = select(vec2<f32>(0.0), mat.shadow_params.xy, active_shadow);

    let raw_left = max(max(-s_off.x, 0.0) + s_blur, halo);
    let raw_right = max(max(s_off.x, 0.0) + s_blur, halo);
    let raw_top = max(max(-s_off.y, 0.0) + s_blur, halo);
    let raw_bottom = max(max(s_off.y, 0.0) + s_blur, halo);

    let max_x_sum = max(node_size.x - 2.0, 0.0);
    let max_y_sum = max(node_size.y - 2.0, 0.0);
    let x_sum = raw_left + raw_right;
    let y_sum = raw_top + raw_bottom;
    let x_scale = select(1.0, max_x_sum / max(x_sum, 1e-5), x_sum > max_x_sum && x_sum > 1e-5);
    let y_scale = select(1.0, max_y_sum / max(y_sum, 1e-5), y_sum > max_y_sum && y_sum > 1e-5);

    let inset_l = raw_left * x_scale;
    let inset_r = raw_right * x_scale;
    let inset_t = raw_top * y_scale;
    let inset_b = raw_bottom * y_scale;

    let contour_size = max(node_size - vec2<f32>(inset_l + inset_r, inset_t + inset_b), vec2<f32>(1.0));
    let half_size = contour_size * 0.5;
    let center_off = vec2<f32>(0.5 * (inset_l - inset_r), 0.5 * (inset_t - inset_b));
    let local_p = (in.uv - vec2<f32>(0.5)) * node_size - center_off;

    let dist = eval_contour_sdf(local_p, half_size, kind_id, mat.contour_params);
    let aa = max(fwidth(dist), 0.75);
    let shape_alpha = 1.0 - smoothstep(-aa, aa, dist);
    let fill_uv = clamp((local_p + half_size) / max(contour_size, vec2<f32>(1.0)), vec2<f32>(0.0), vec2<f32>(1.0));

    var fg = vec4<f32>(0.0);
    if shape_alpha > 0.001 {
        fg = eval_fill_color(fill_uv);

        let scan_op = mat.contour_info.z;
        if scan_op > 0.001 {
            let pitch = max(mat.contour_info.w, 2.0);
            let stripe = 0.5 + 0.5 * sin((local_p.y + half_size.y) * (TAU / pitch));
            let mask = smoothstep(0.35, 0.75, stripe) * scan_op * mat.pattern_tint.a;
            fg = vec4<f32>(mix(fg.rgb, mat.pattern_tint.rgb, mask * 0.45), fg.a);
        }

        let half_op = mat.pattern_glow.x;
        if half_op > 0.001 {
            let hp = max(mat.pattern_glow.y, 2.5);
            let rot = vec2<f32>(
                (local_p.x + local_p.y) * FRAC_1_SQRT_2,
                (local_p.y - local_p.x) * FRAC_1_SQRT_2,
            );
            let cell = fract(rot / hp) - vec2<f32>(0.5);
            let dot_r = 0.24;
            let dot_mask = (1.0 - smoothstep(dot_r - 0.08, dot_r + 0.08, length(cell))) * half_op * mat.pattern_tint.a;
            fg = vec4<f32>(mix(fg.rgb, mat.pattern_tint.rgb, dot_mask * 0.40), fg.a);
        }

        let inner_glow_px = mat.pattern_glow.w;
        if inner_glow_px > 0.1 && mat.neon_color.a > 0.001 {
            let glow_t = clamp(1.0 + dist / inner_glow_px, 0.0, 1.0);
            let glow = glow_t * glow_t * mat.neon_color.a * 0.65;
            fg = vec4<f32>(mix(fg.rgb, mat.neon_color.rgb, glow), max(fg.a, glow));
        }

        let pin_w = mat.rim_params.y;
        if pin_w > 0.05 && mat.pinstripe_color.a > 0.001 {
            let pin_center = -(mat.rim_params.x + max(mat.rim_params.z, 1.5));
            let pin_d = abs(dist - pin_center) - pin_w * 0.5;
            let pin_mask = (1.0 - smoothstep(-aa, aa, pin_d)) * mat.pinstripe_color.a;
            fg = vec4<f32>(mix(fg.rgb, mat.pinstripe_color.rgb, pin_mask), max(fg.a, pin_mask));
        }

        let stroke_w = mat.rim_params.x;
        if stroke_w > 0.05 && mat.stroke_color.a > 0.001 {
            let stroke_mask = smoothstep(-(stroke_w + aa), -(stroke_w - aa * 0.35), dist) * mat.stroke_color.a;
            fg = vec4<f32>(mix(fg.rgb, mat.stroke_color.rgb, stroke_mask), max(fg.a, stroke_mask));
        }
    }

    let fg_a = fg.a * shape_alpha;

    var under_rgb = vec3<f32>(0.0);
    var under_alpha = 0.0;
    if fg_a < 0.999 {
        if active_shadow {
            let s_aa = max(aa, s_blur);
            var shadow_mask = 0.0;
            if kind_id != RIBBON_KIND_ID {
                let s_reach = length(s_off) + s_aa + 1.0;
                if dist <= -s_reach {
                    shadow_mask = mat.shadow_color.a;
                } else if dist < s_reach {
                    let shadow_d = eval_contour_sdf(local_p - s_off, half_size, kind_id, mat.contour_params);
                    shadow_mask = (1.0 - smoothstep(-s_aa * 0.5, s_aa, shadow_d)) * mat.shadow_color.a;
                }
            } else {
                let shadow_d = eval_contour_sdf(local_p - s_off, half_size, kind_id, mat.contour_params);
                shadow_mask = (1.0 - smoothstep(-s_aa * 0.5, s_aa, shadow_d)) * mat.shadow_color.a;
            }
            under_rgb = mat.shadow_color.rgb;
            under_alpha = shadow_mask;
        }

        if halo > 0.1 && mat.neon_color.a > 0.001 && dist > -aa {
            let halo_t = exp(-max(dist, 0.0) / max(halo * 0.45, 0.5));
            let halo_a = halo_t * mat.neon_color.a * 0.55;
            let out_a = halo_a + under_alpha * (1.0 - halo_a);
            if out_a > 1e-4 {
                under_rgb = (mat.neon_color.rgb * halo_a + under_rgb * under_alpha * (1.0 - halo_a)) / out_a;
                under_alpha = out_a;
            }
        }
    }

    let edge_alpha = eval_edge_fade(fill_uv);

    let combined_a = fg_a + under_alpha * (1.0 - fg_a);
    let final_a = combined_a * mat.contour_info.y * edge_alpha;
    if final_a <= 0.001 {
        return vec4<f32>(0.0);
    }
    let final_rgb = (fg.rgb * fg_a + under_rgb * under_alpha * (1.0 - fg_a)) / max(combined_a, 1e-5);
    return vec4<f32>(final_rgb, final_a);
}
