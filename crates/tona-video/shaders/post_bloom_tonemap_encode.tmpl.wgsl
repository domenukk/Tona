/*! ---
name: post_bloom_tonemap_encode
description: "Multi-radius 9-tap HDR Kawase bloom, ACES filmic tone-mapping, sRGB transfer, and RGBA8 + BT.709 YUV420p output encode."
params:
  - WORKGROUP_SIZE_X = u32 := 16
  - WORKGROUP_SIZE_Y = u32 := 16
test-matrix:
  - { WORKGROUP_SIZE_X: 16, WORKGROUP_SIZE_Y: 16 }
--- */

//!include "include/visual_uniforms.tmpl.wgsl"

@group(0) @binding(0) var<uniform> u: GpuVisualUniforms;
@group(0) @binding(1) var<storage, read> hdr_canvas: array<vec4<f32>>;
@group(0) @binding(2) var<storage, read_write> rgba_out: array<u32>;
@group(0) @binding(3) var<storage, read_write> yuv_luma_out: array<u32>;
@group(0) @binding(4) var<storage, read_write> yuv_u_out: array<u32>;
@group(0) @binding(5) var<storage, read_write> yuv_v_out: array<u32>;

fn aces_tonemap(x: vec3<f32>) -> vec3<f32> {
    let a = 2.51;
    let b = 0.03;
    let c = 2.43;
    let d = 0.59;
    let e = 0.14;
    return clamp((x * (a * x + b)) / (x * (c * x + d) + e), vec3<f32>(0.0), vec3<f32>(1.0));
}

fn linear_to_srgb(c: vec3<f32>) -> vec3<f32> {
    let x = clamp(c, vec3<f32>(0.0), vec3<f32>(1.0));
    let s1 = sqrt(x);
    let s2 = sqrt(s1);
    let s3 = sqrt(s2);
    return clamp(
        0.66200269 * s1 + 0.68412206 * s2 - 0.32358360 * s3 - 0.02254115 * x,
        vec3<f32>(0.0),
        vec3<f32>(1.0),
    );
}

var<workgroup> wg_hdr: array<vec3<f32>, 576>;
var<workgroup> wg_srgb: array<vec3<f32>, 256>;

fn sample_hdr_clamped(x: i32, y: i32, width: u32, height: u32) -> vec3<f32> {
    let cx = u32(clamp(x, 0, i32(width) - 1));
    let cy = u32(clamp(y, 0, i32(height) - 1));
    return hdr_canvas[cy * width + cx].xyz;
}

fn rotate_hue_rgb(c: vec3<f32>, hue_shift: f32) -> vec3<f32> {
    if abs(hue_shift) < 0.001 {
        return c;
    }
    let angle = hue_shift * 6.2831853;
    let k = vec3<f32>(0.57735027, 0.57735027, 0.57735027);
    let cos_a = cos(angle);
    let sin_a = sin(angle);
    return max(
        c * cos_a + cross(k, c) * sin_a + k * dot(k, c) * (1.0 - cos_a),
        vec3<f32>(0.0),
    );
}

fn tonemapped_srgb_from_tile(c_idx: u32, x: u32, y: u32, wf: f32, hf: f32, bloom_gain: f32) -> vec3<f32> {
    var c0 = wg_hdr[c_idx];

    // Inner 4-tap cardinal neighborhood (±2px) from shared memory
    let c_l = wg_hdr[c_idx - 2u];
    let c_r = wg_hdr[c_idx + 2u];
    let c_u = wg_hdr[c_idx - 48u];
    let c_d = wg_hdr[c_idx + 48u];

    // Outer 4-tap diagonal Kawase neighborhood (±4px) from shared memory
    let c_ul = wg_hdr[c_idx - 100u];
    let c_ur = wg_hdr[c_idx - 92u];
    let c_dl = wg_hdr[c_idx + 92u];
    let c_dr = wg_hdr[c_idx + 100u];

    let uv = vec2<f32>((f32(x) + 0.5) / wf * 2.0 - 1.0, (f32(y) + 0.5) / hf * 2.0 - 1.0);
    let r2 = dot(uv, uv);

    // Radial lens chromatic aberration from tile neighbors (zero extra global memory reads)
    let aberration = clamp(u.shader_params[2].z, 0.0, 2.0);
    if aberration > 0.01 {
        let ca_mix = clamp(aberration * r2 * 0.55, 0.0, 0.85);
        c0.x = mix(c0.x, c_l.x, ca_mix);
        c0.z = mix(c0.z, c_r.z, ca_mix);
    }

    let inner_avg = 0.25 * (c_l + c_r + c_u + c_d);
    let outer_avg = 0.25 * (c_ul + c_ur + c_dl + c_dr);
    let bloom_inner = max(inner_avg - vec3<f32>(0.48), vec3<f32>(0.0));
    let bloom_outer = max(outer_avg - vec3<f32>(0.58), vec3<f32>(0.0));

    let vig_param = select(0.50, clamp(u.shader_params[2].w, 0.0, 2.0), u.shader_params[2].w > 0.01);
    let vignette = clamp(1.0 - 0.28 * vig_param * r2, 0.45, 1.0);

    var hdr = (c0 + (bloom_inner * 0.70 + bloom_outer * 0.45) * bloom_gain) * vignette;
    hdr = rotate_hue_rgb(hdr, clamp(u.shader_params[2].y, -1.0, 1.0));

    let strobe = clamp(u.shader_params[3].w, 0.0, 1.0);
    if strobe > 0.005 {
        hdr += vec3<f32>(strobe * u.transient_gate * 0.42);
    }

    var srgb = linear_to_srgb(aces_tonemap(hdr));
    let contrast = select(1.0, clamp(u.shader_params[3].z, 0.5, 2.5), u.shader_params[3].z > 0.05);
    if abs(contrast - 1.0) > 0.01 {
        srgb = clamp((srgb - vec3<f32>(0.5)) * contrast + vec3<f32>(0.5), vec3<f32>(0.0), vec3<f32>(1.0));
    }
    return srgb;
}

fn rgb_to_bt709_y(rgb: vec3<f32>) -> u32 {
    let y = 16.0 + 219.0 * (0.2126 * rgb.x + 0.7152 * rgb.y + 0.0722 * rgb.z);
    return u32(clamp(round(y), 16.0, 235.0));
}

fn rgb_to_bt709_u(rgb: vec3<f32>) -> u32 {
    let cb = 128.0 + 224.0 * (-0.1146 * rgb.x - 0.3854 * rgb.y + 0.5000 * rgb.z);
    return u32(clamp(round(cb), 16.0, 240.0));
}

fn rgb_to_bt709_v(rgb: vec3<f32>) -> u32 {
    let cr = 128.0 + 224.0 * (0.5000 * rgb.x - 0.4542 * rgb.y - 0.0458 * rgb.z);
    return u32(clamp(round(cr), 16.0, 240.0));
}

@compute @workgroup_size(WORKGROUP_SIZE_X, WORKGROUP_SIZE_Y, 1)
fn main(
    @builtin(global_invocation_id) gid: vec3<u32>,
    @builtin(local_invocation_id) lid: vec3<u32>,
    @builtin(workgroup_id) wgid: vec3<u32>,
) {
    let width = u.resolution.x;
    let height = u.resolution.y;
    let lid_idx = lid.y * 16u + lid.x;

    // Cooperatively load 24x24 HDR tile (16x16 core + 4px border apron) into workgroup shared memory
    let base_x = i32(wgid.x * 16u) - 4;
    let base_y = i32(wgid.y * 16u) - 4;
    for (var tile_idx: u32 = lid_idx; tile_idx < 576u; tile_idx += 256u) {
        let ty = i32(tile_idx / 24u);
        let tx = i32(tile_idx - u32(ty) * 24u);
        wg_hdr[tile_idx] = sample_hdr_clamped(base_x + tx, base_y + ty, width, height);
    }
    workgroupBarrier();

    let in_bounds = gid.x < width && gid.y < height;
    let wf = f32(max(width, 1u));
    let hf = f32(max(height, 1u));
    let bloom_gain = select(0.55, clamp(u.shader_params[0].x, 0.0, 2.0), u.shader_params[0].x > 0.001);

    var srgb = vec3<f32>(0.0);
    if in_bounds {
        let c_idx = (lid.y + 4u) * 24u + (lid.x + 4u);
        srgb = tonemapped_srgb_from_tile(c_idx, gid.x, gid.y, wf, hf, bloom_gain);
    }
    wg_srgb[lid_idx] = srgb;
    workgroupBarrier();

    if !in_bounds {
        return;
    }

    let r_u8 = u32(clamp(round(srgb.x * 255.0), 0.0, 255.0));
    let g_u8 = u32(clamp(round(srgb.y * 255.0), 0.0, 255.0));
    let b_u8 = u32(clamp(round(srgb.z * 255.0), 0.0, 255.0));
    let packed_rgba = r_u8 | (g_u8 << 8u) | (b_u8 << 16u) | (255u << 24u);

    let pixel_idx = gid.y * width + gid.x;
    rgba_out[pixel_idx] = packed_rgba;
    yuv_luma_out[pixel_idx] = rgb_to_bt709_y(srgb);

    if (lid.x & 1u) == 0u && (lid.y & 1u) == 0u {
        let c00 = srgb;
        let c10 = wg_srgb[lid_idx + 1u];
        let c01 = wg_srgb[lid_idx + 16u];
        let c11 = wg_srgb[lid_idx + 17u];
        let avg_rgb = 0.25 * (c00 + c10 + c01 + c11);

        let chroma_w = max(width >> 1u, 1u);
        let chroma_idx = (gid.y >> 1u) * chroma_w + (gid.x >> 1u);
        yuv_u_out[chroma_idx] = rgb_to_bt709_u(avg_rgb);
        yuv_v_out[chroma_idx] = rgb_to_bt709_v(avg_rgb);
    }
}
