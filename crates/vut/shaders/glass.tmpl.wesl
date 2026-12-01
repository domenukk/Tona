/*! ---
name: glass
description: Frosted and liquid glass UI material with trilinear mip blur, bevel refraction, dispersion, and aurora vibes
fallback: required
params:
  - AURORA_OCTAVES = i32(1..=6) := 3
  - MAX_BLUR_LOD = f32(0.0..=8.0) := 2.0
test-matrix:
  - { AURORA_OCTAVES: 3, MAX_BLUR_LOD: 2.0 }
--- */
import bevy_render::view::View;
import bevy_ui_render::ui_vertex_output::UiVertexOutput;
import vut::surfaces::contour::contour_sdf::eval_contour_sdf;

//!include "math_consts"
//!include "sdf_primitives"
//!include "ign_noise"

struct GlassUniform {
    tint: vec4<f32>,
    rim_start: vec4<f32>,
    rim_end: vec4<f32>,
    // x = vibrancy (1.0..1.8), y = frost_noise (0..0.08), z = refraction (0..0.5), w = bevel_px
    optics: vec4<f32>,
    // x = dispersion (0..0.02), y = rim_width_px, z = opacity (0..1), w = 0.0 | (1.0 + mip_lod)
    flags: vec4<f32>,
    // x = reflection_intensity, y = fractal_intensity, z = phase_secs, w = vibe_mode (0..=3)
    vibes: vec4<f32>,
    // x = tilt_x (-1..1), y = tilt_y (-1..1), z = lift_01 (0..1),
    // w = opacity_ramp_mode (0=none, -1=radial, 1+angle_rad=linear)
    tilt: vec4<f32>,
    // x = use_custom_contour (0/1), y = contour_kind_id (0..=15),
    // z = ramp_start_alpha (0..1), w = ramp_end_alpha (0..1)
    contour_meta: vec4<f32>,
    // Packed contour SDF parameters [p0, p1, p2, p3]
    contour_params: vec4<f32>,
}

@group(0) @binding(0)
var<uniform> view: View;

@group(1) @binding(0)
var<uniform> mat: GlassUniform;
@group(1) @binding(1)
var backdrop_tex: texture_2d<f32>;
@group(1) @binding(2)
var backdrop_sampler: sampler;

fn boost_vibrancy(rgb: vec3<f32>, amount: f32) -> vec3<f32> {
    let luma = dot(rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
    return max(mix(vec3<f32>(luma), rgb, amount), vec3<f32>(0.0));
}

fn caustic_lattice(p: vec2<f32>, t: f32) -> f32 {
    var q = p * 3.1;
    let w1 = vec2<f32>(sin(q.y * 1.4 + t * 0.85), cos(q.x * 1.3 - t * 0.72));
    q += w1 * 0.55;
    let w2 = vec2<f32>(cos(q.y * 2.1 - t * 0.61), sin(q.x * 1.9 + t * 0.93));
    let v = abs(sin(q.x + w2.x) * cos(q.y + w2.y));
    return pow(clamp(1.0 - v, 0.0, 1.0), 3.2);
}

fn fractal_crystalline_aurora(uv: vec2<f32>, tilt: vec2<f32>, t: f32) -> vec3<f32> {
    var p = (uv - vec2<f32>(0.5)) * 2.6 + tilt * 0.45;
    var acc = 0.0;
    var amp = 0.52;
    let rot = mat2x2<f32>(0.80, -0.60, 0.60, 0.80);
    for (var i: i32 = 0; i < AURORA_OCTAVES; i = i + 1) {
        let phase = t * (0.45 + f32(i) * 0.18);
        p = rot * p;
        let fold = abs(sin(p.x * 1.75 + cos(p.y * 1.45 + phase)) + cos(p.y * 1.65 - phase * 0.8));
        acc += amp * (1.0 - clamp(fold * 0.5, 0.0, 1.0));
        p = p * 1.68 + vec2<f32>(0.37, -0.29);
        amp *= 0.54;
    }
    let band = clamp(acc, 0.0, 1.0);
    let irid = vec3<f32>(
        0.5 + 0.5 * cos(TAU * (band * 0.85 + 0.08 + t * 0.04)),
        0.5 + 0.5 * cos(TAU * (band * 0.85 + 0.36 + t * 0.04)),
        0.5 + 0.5 * cos(TAU * (band * 0.85 + 0.68 + t * 0.04)),
    );
    return irid * pow(max(band, 1e-6), 1.55);
}

fn glass_sdf(p: vec2<f32>, half_size: vec2<f32>, radii: vec4<f32>) -> f32 {
    if mat.contour_meta.x >= 0.5 {
        return eval_contour_sdf(p, half_size, i32(round(mat.contour_meta.y)), mat.contour_params);
    }
    return sd_rounded_box_4(p, half_size, radii);
}

@fragment
fn fragment(in: UiVertexOutput) -> @location(0) vec4<f32> {
    let half_size = max(in.size * 0.5, vec2<f32>(1.0));
    let local_p = (in.uv - vec2<f32>(0.5)) * in.size;
    let dist = glass_sdf(local_p, half_size, in.border_radius_x);
    let grad_dist = vec2<f32>(dpdx(dist), dpdy(dist));
    let aa = max(abs(grad_dist.x) + abs(grad_dist.y), 0.75);
    let shape_alpha = 1.0 - smoothstep(-aa, aa, dist);
    if shape_alpha <= 0.001 {
        return vec4<f32>(0.0);
    }

    let vp_size = max(view.viewport.zw, vec2<f32>(1.0));
    let screen_uv = clamp((in.position.xy - view.viewport.xy) / vp_size, vec2<f32>(0.0), vec2<f32>(1.0));

    let refraction = mat.optics.z;
    let bevel_px = max(mat.optics.w, 1.0);
    let dispersion = mat.flags.x;
    let in_bevel = refraction > 0.001 && dist > -bevel_px;
    let in_catchlight = dist > -2.15;
    var normal_2d = vec2<f32>(0.0, -1.0);
    if mat.flags.w >= 0.5 && (in_bevel || in_catchlight) {
        let grad_len = length(grad_dist);
        normal_2d = select(vec2<f32>(0.0, -1.0), grad_dist / grad_len, grad_len > 1e-5);
    }
    var refracted_rgb: vec3<f32>;

    if mat.flags.w >= 0.5 {
        let lod = clamp(mat.flags.w - 1.0, 0.0, MAX_BLUR_LOD);
        var uv_offset = vec2<f32>(0.0);
        if in_bevel {
            let edge_t = clamp(1.0 + dist / bevel_px, 0.0, 1.0);
            let bend = edge_t * edge_t * (3.0 - 2.0 * edge_t) * refraction;
            uv_offset = -normal_2d * bend * (18.0 / vp_size);
        }
        let uv_min = vec2<f32>(0.002);
        let uv_max = vec2<f32>(0.998);
        let uv_c = clamp(screen_uv + uv_offset, uv_min, uv_max);
        if dispersion > 0.0005 && refraction > 0.001 {
            if in_bevel {
                let uv_r = clamp(uv_c + uv_offset * (dispersion * 40.0), uv_min, uv_max);
                let uv_b = clamp(uv_c - uv_offset * (dispersion * 40.0), uv_min, uv_max);
                let r = textureSampleLevel(backdrop_tex, backdrop_sampler, uv_r, lod).r;
                let g = textureSampleLevel(backdrop_tex, backdrop_sampler, uv_c, lod).g;
                let b = textureSampleLevel(backdrop_tex, backdrop_sampler, uv_b, lod).b;
                refracted_rgb = vec3<f32>(r, g, b);
            } else {
                refracted_rgb = textureSampleLevel(backdrop_tex, backdrop_sampler, uv_c, lod).rgb;
            }
        } else {
            let spread = 1.15 + lod * 1.1;
            let ts = spread / vp_size;
            var s = textureSampleLevel(backdrop_tex, backdrop_sampler, uv_c, lod).rgb * 0.4;
            s += textureSampleLevel(backdrop_tex, backdrop_sampler, clamp(uv_c + vec2<f32>(ts.x, ts.y), uv_min, uv_max), lod).rgb * 0.15;
            s += textureSampleLevel(backdrop_tex, backdrop_sampler, clamp(uv_c + vec2<f32>(-ts.x, ts.y), uv_min, uv_max), lod).rgb * 0.15;
            s += textureSampleLevel(backdrop_tex, backdrop_sampler, clamp(uv_c + vec2<f32>(ts.x, -ts.y), uv_min, uv_max), lod).rgb * 0.15;
            s += textureSampleLevel(backdrop_tex, backdrop_sampler, clamp(uv_c + vec2<f32>(-ts.x, -ts.y), uv_min, uv_max), lod).rgb * 0.15;
            refracted_rgb = s;
        }
        let tint_lum_pre = dot(mat.tint.rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
        let dark_glass = 1.0 - smoothstep(0.03, 0.18, tint_lum_pre);
        let refr_luma = dot(refracted_rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
        let compressed = refracted_rgb / (1.0 + refr_luma * 0.78 * dark_glass);
        let vib = max(mat.optics.x, mix(1.0, 1.56, dark_glass));
        refracted_rgb = boost_vibrancy(compressed, vib);
    } else {
        refracted_rgb = mat.tint.rgb;
    }

    let diag = clamp(in.uv.x * 0.35 + in.uv.y * 0.65, 0.0, 1.0);
    var tint_mix = mat.tint.a;
    if mat.tilt.w >= 0.5 {
        let ang = mat.tilt.w - 1.0;
        let dir = vec2<f32>(cos(ang), sin(ang));
        let t_ramp = clamp(dot(in.uv - vec2<f32>(0.5), dir) + 0.5, 0.0, 1.0);
        let smooth_t = t_ramp * t_ramp * (3.0 - 2.0 * t_ramp);
        tint_mix = mix(mat.contour_meta.z, mat.contour_meta.w, smooth_t);
    } else if mat.tilt.w <= -0.5 {
        let r_ramp = clamp(length(in.uv - vec2<f32>(0.5)) * 2.0, 0.0, 1.0);
        let smooth_r = r_ramp * r_ramp * (3.0 - 2.0 * r_ramp);
        tint_mix = mix(mat.contour_meta.z, mat.contour_meta.w, smooth_r);
    }
    var color = mix(refracted_rgb, mat.tint.rgb, tint_mix);
    if mat.flags.w >= 0.5 {
        let tint_lum = dot(mat.tint.rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
        let sheen_scale = mix(0.12, 0.88, clamp(tint_lum * 2.5, 0.0, 1.0));
        let top_sheen = exp(-in.uv.y * 4.6) * 0.032 * sheen_scale;
        let under_shade = smoothstep(0.62, 1.0, in.uv.y) * 0.016 * sheen_scale;
        color = max(color + vec3<f32>(top_sheen - under_shade), vec3<f32>(0.0));

        let tilt_xy = mat.tilt.xy;
        if in_catchlight {
            let light_dir = normalize(vec2<f32>(-0.22 + tilt_xy.x * 0.55, -0.975 + tilt_xy.y * 0.45));
            let inner_band = smoothstep(-2.1, -0.35, dist) * shape_alpha;
            let top_catch = pow(max(dot(normal_2d, light_dir), 1e-6), 1.8);
            let bot_lip = pow(max(dot(normal_2d, -light_dir), 1e-6), 1.8);
            let catch_boost = mix(0.08, 0.16, clamp(refraction * 4.0, 0.0, 1.0));
            color = mix(color, vec3<f32>(1.0), inner_band * top_catch * catch_boost);
            color = max(color - vec3<f32>(inner_band * bot_lip * 0.045), vec3<f32>(0.0));
        }

        let vibe_mode = mat.vibes.w;
        if vibe_mode >= 0.5 {
            let refl_amt = clamp(mat.vibes.x, 0.0, 1.0);
            let frac_amt = clamp(mat.vibes.y, 0.0, 1.0);
            let phase = mat.vibes.z;
            let edge_weight = clamp(1.0 + dist / max(bevel_px * 1.4, 14.0), 0.0, 1.0);
            let fresnel = pow(max(edge_weight, 1e-6), 1.8);

            let sweep_coord = in.uv.x * 0.85 + in.uv.y * 0.52 - tilt_xy.x * 0.35 - tilt_xy.y * 0.22 - sin(phase * 0.55) * 0.16;
            let g1 = (sweep_coord - 0.56) * 7.5;
            let g2 = (sweep_coord - 0.72) * 14.0;
            let glint_primary = exp(-(g1 * g1));
            let glint_secondary = exp(-(g2 * g2)) * 0.55;
            let reflection = (glint_primary + glint_secondary) * refl_amt * (0.14 + 0.16 * mat.tilt.z);
            color += vec3<f32>(reflection);

            let prism_rgb = vec3<f32>(
                0.5 + 0.5 * sin(in.uv.x * 6.0 + phase * 0.7),
                0.5 + 0.5 * sin(in.uv.x * 6.0 + phase * 0.7 + 2.094),
                0.5 + 0.5 * sin(in.uv.x * 6.0 + phase * 0.7 + 4.188),
            );
            color += prism_rgb * fresnel * refl_amt * 0.12;

            if vibe_mode >= 1.5 && vibe_mode < 2.5 && frac_amt > 0.001 {
                let c_val = caustic_lattice(in.uv + tilt_xy * 0.15, phase);
                let mask = mix(0.28, 0.95, fresnel);
                color += mix(vec3<f32>(0.72, 0.92, 1.0), prism_rgb, 0.35) * c_val * frac_amt * mask * 0.24;
            }

            if vibe_mode >= 2.5 && frac_amt > 0.001 {
                let aurora = fractal_crystalline_aurora(in.uv, tilt_xy, phase);
                let mask = mix(0.32, 1.0, fresnel);
                color += aurora * frac_amt * mask * 0.26;
            }
        }
    }

    if mat.optics.y > 0.0005 {
        let noise = (ign_noise(in.position.xy) - 0.5) * mat.optics.y * 0.12;
        color = max(color + vec3<f32>(noise), vec3<f32>(0.0));
    }

    let rim_w = mat.flags.y;
    if rim_w > 0.05 {
        let rim_mask = smoothstep(-(rim_w + aa), -rim_w * 0.4, dist) * shape_alpha;
        let rim_col = mix(mat.rim_start, mat.rim_end, diag);
        let dir_atten = mix(0.92, 0.34, diag);
        color = mix(color, rim_col.rgb, rim_mask * rim_col.a * dir_atten);
    }

    return vec4<f32>(color, shape_alpha * mat.flags.z);
}
