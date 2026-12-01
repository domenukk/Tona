/*! ---
name: segment_display
description: Analytical 2D SDF 7-segment VFD and LED digital readout UI material shader
fallback: required
params:
  - MAX_DIGITS = i32(1..=4) := 4
  - MAX_SKEW_TAN = f32(0.0..=0.6) := 0.35
test-matrix:
  - { MAX_DIGITS: 4, MAX_SKEW_TAN: 0.35 }
--- */
import bevy_ui_render::ui_vertex_output::UiVertexOutput;

//!include "math_consts"

struct SegmentDisplayUniform {
    // Linear RGBA lit VFD / LED phosphor fill color.
    lit_color: vec4<f32>,
    // Linear RGBA dim unlit glass ghost segment color.
    unlit_color: vec4<f32>,
    // Linear RGBA outer phosphor bloom tint (w = glow_strength).
    glow_color: vec4<f32>,
    // Exact per-digit 7-segment bitmasks [d0, d1, d2, d3] in 0.0..=255.0.
    digits: vec4<f32>,
    // x = digit_count (1..=MAX_DIGITS), y = colon_alpha, z = skew_tan, w = opacity.
    params: vec4<f32>,
}

@group(1) @binding(0)
var<uniform> seg: SegmentDisplayUniform;

fn sd_h_seg(p: vec2<f32>, c: vec2<f32>, hl: f32, ht: f32) -> f32 {
    let q = abs(p - c);
    let diag = (q.x + q.y - (hl + ht * 0.15)) * FRAC_1_SQRT_2;
    return max(max(q.x - hl, q.y - ht), diag);
}

fn sd_v_seg(p: vec2<f32>, c: vec2<f32>, hl: f32, ht: f32) -> f32 {
    let q = abs(p - c);
    let diag = (q.x + q.y - (hl + ht * 0.15)) * FRAC_1_SQRT_2;
    return max(max(q.x - ht, q.y - hl), diag);
}

fn eval_digit_sdf(p: vec2<f32>, mask: u32) -> vec2<f32> {
    let w = 0.34;
    let h = 0.74;
    let ht = 0.088;
    let hl_h = 0.255;
    let hl_v = 0.275;

    let d_a = sd_h_seg(p, vec2<f32>(0.0, -h), hl_h, ht);
    let d_b = sd_v_seg(p, vec2<f32>(w, -0.5 * h), hl_v, ht);
    let d_c = sd_v_seg(p, vec2<f32>(w, 0.5 * h), hl_v, ht);
    let d_d = sd_h_seg(p, vec2<f32>(0.0, h), hl_h, ht);
    let d_e = sd_v_seg(p, vec2<f32>(-w, 0.5 * h), hl_v, ht);
    let d_f = sd_v_seg(p, vec2<f32>(-w, -0.5 * h), hl_v, ht);
    let d_g = sd_h_seg(p, vec2<f32>(0.0, 0.0), hl_h, ht);

    let ghost = min(min(min(d_a, d_d), d_g), min(min(d_b, d_c), min(d_e, d_f)));

    var lit = 10.0;
    if (mask & 1u) != 0u { lit = min(lit, d_a); }
    if (mask & 2u) != 0u { lit = min(lit, d_b); }
    if (mask & 4u) != 0u { lit = min(lit, d_c); }
    if (mask & 8u) != 0u { lit = min(lit, d_d); }
    if (mask & 16u) != 0u { lit = min(lit, d_e); }
    if (mask & 32u) != 0u { lit = min(lit, d_f); }
    if (mask & 64u) != 0u { lit = min(lit, d_g); }
    if (mask & 128u) != 0u {
        let d_dp = length(p - vec2<f32>(w + 0.145, h)) - 0.078;
        lit = min(lit, d_dp);
    }

    return vec2<f32>(lit, ghost);
}

fn digit_mask_at(idx: i32) -> u32 {
    if idx == 0 { return u32(round(clamp(seg.digits.x, 0.0, 255.0))); }
    if idx == 1 { return u32(round(clamp(seg.digits.y, 0.0, 255.0))); }
    if idx == 2 { return u32(round(clamp(seg.digits.z, 0.0, 255.0))); }
    return u32(round(clamp(seg.digits.w, 0.0, 255.0)));
}

@fragment
fn fragment(in: UiVertexOutput) -> @location(0) vec4<f32> {
    let size = max(in.size, vec2<f32>(4.0));
    let count = clamp(i32(round(seg.params.x)), 1, MAX_DIGITS);
    let show_colon = count == MAX_DIGITS && seg.params.y >= 0.0;
    let has_colon = show_colon && seg.params.y > 0.001;
    let colon_a = clamp(seg.params.y, 0.0, 1.0);
    let skew = clamp(seg.params.z, -MAX_SKEW_TAN, MAX_SKEW_TAN);
    let opacity = clamp(seg.params.w, 0.0, 1.0);

    let aspect = size.x / size.y;
    let raw_p = vec2<f32>((in.uv.x - 0.5) * 2.0 * aspect, (in.uv.y - 0.5) * 2.0);
    let p = vec2<f32>(raw_p.x + raw_p.y * skew, raw_p.y);

    let cell_w = 1.12;
    let colon_w = select(0.0, 0.38, show_colon);
    let total_w = f32(count) * cell_w + colon_w;
    let fit_scale = min(1.0, (2.0 * aspect * 0.94) / max(total_w, 0.5));
    let sp = p / max(fit_scale, 0.1);

    // Unconditional derivative before control flow for WebGL2 / mobile TBDR safety.
    let aa = max(fwidth(sp.y), 2.4 / max(size.y * fit_scale, 4.0));

    let x_start = -0.5 * total_w;
    var best_lit = 10.0;
    var best_ghost = 10.0;

    for (var i: i32 = 0; i < MAX_DIGITS; i = i + 1) {
        if i >= count {
            break;
        }
        let extra_x = select(0.0, colon_w, show_colon && i >= 2);
        let cx = x_start + (f32(i) + 0.5) * cell_w + extra_x;
        let local = vec2<f32>(sp.x - cx, sp.y);
        if abs(local.x) < 0.72 {
            let d = eval_digit_sdf(local, digit_mask_at(i));
            best_lit = min(best_lit, d.x);
            best_ghost = min(best_ghost, d.y);
        }
    }

    var colon_lit_cov = 0.0;
    var colon_glow = 0.0;
    if show_colon {
        let colon_cx = x_start + 2.0 * cell_w + 0.5 * colon_w;
        let cp = vec2<f32>(sp.x - colon_cx, sp.y);
        let d_dot_top = length(cp - vec2<f32>(0.0, -0.34)) - 0.105;
        let d_dot_bot = length(cp - vec2<f32>(0.0, 0.34)) - 0.105;
        let d_colon = min(d_dot_top, d_dot_bot);
        best_ghost = min(best_ghost, d_colon);
        if has_colon {
            let cov = 1.0 - smoothstep(-aa * 0.7, aa * 0.7, d_colon);
            colon_lit_cov = cov * colon_a;
            colon_glow = exp(-max(d_colon, 0.0) * 6.5) * colon_a;
        }
    }

    let lit_cov = 1.0 - smoothstep(-aa * 0.7, aa * 0.7, best_lit);
    let ghost_cov = 1.0 - smoothstep(-aa * 0.7, aa * 0.7, best_ghost);
    let active_cov = max(lit_cov, colon_lit_cov);

    let core_boost = (1.0 - smoothstep(-0.045, 0.0, best_lit)) * lit_cov * 0.28;
    let filament_rgb = mix(seg.lit_color.rgb, vec3<f32>(1.0, 0.99, 0.96), core_boost);

    let edge_fade = smoothstep(0.0, 0.08, min(min(in.uv.x, 1.0 - in.uv.x), min(in.uv.y, 1.0 - in.uv.y)));
    let glow_k = clamp(seg.glow_color.a, 0.0, 1.0);
    let digit_glow = exp(-max(best_lit, 0.0) * 6.2);
    let halo = max(digit_glow, colon_glow) * glow_k * 0.62 * edge_fade;

    let scan = 0.92 + 0.08 * sin(in.uv.y * size.y * 2.1);

    let ghost_a = ghost_cov * seg.unlit_color.a * (1.0 - active_cov);
    let lit_a = active_cov * seg.lit_color.a;
    let halo_a = halo * (1.0 - active_cov * 0.7);

    var rgb = seg.unlit_color.rgb * ghost_a + seg.glow_color.rgb * halo_a + filament_rgb * scan * lit_a;
    let total_a = clamp(max(max(lit_a, ghost_a), halo_a), 0.0, 1.0);
    if total_a * opacity <= 0.002 {
        return vec4<f32>(0.0);
    }
    let denom = max(ghost_a + halo_a + lit_a, 1.0e-5);
    rgb = rgb / denom;
    return vec4<f32>(rgb, total_a * opacity);
}
