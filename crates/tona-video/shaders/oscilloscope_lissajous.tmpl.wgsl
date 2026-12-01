/*! ---
name: oscilloscope_lissajous
description: "Anti-aliased stereo waveform oscilloscope, polar harmonic ring scope, and X-Y Lissajous CRT vectorscope compute pass."
params:
  - WORKGROUP_SIZE_X = u32 := 16
  - WORKGROUP_SIZE_Y = u32 := 16
test-matrix:
  - { WORKGROUP_SIZE_X: 16, WORKGROUP_SIZE_Y: 16 }
--- */

//!include "include/visual_uniforms.tmpl.wgsl"

@group(0) @binding(0) var<uniform> u: GpuVisualUniforms;
@group(0) @binding(1) var<storage, read_write> hdr_canvas: array<vec4<f32>>;

const PI: f32 = 3.14159265;

fn read_scope_lr(sample_idx: u32) -> vec2<f32> {
    let clamped = min(sample_idx, 255u);
    let vec_idx = clamped >> 1u;
    let pair = u.scope_xy_packed[vec_idx];
    if (clamped & 1u) == 0u {
        return pair.xy;
    } else {
        return pair.zw;
    }
}

fn segment_distance(p: vec2<f32>, a: vec2<f32>, b: vec2<f32>) -> f32 {
    let pa = p - a;
    let ba = b - a;
    let h = clamp(dot(pa, ba) / max(dot(ba, ba), 1e-6), 0.0, 1.0);
    return length(pa - ba * h);
}

var<workgroup> wg_seg_a: array<vec2<f32>, 85>;
var<workgroup> wg_seg_b: array<vec2<f32>, 85>;
var<workgroup> wg_seg_t: array<f32, 85>;
var<workgroup> wg_seg_count: u32;

@compute @workgroup_size(WORKGROUP_SIZE_X, WORKGROUP_SIZE_Y, 1)
fn main(
    @builtin(global_invocation_id) gid: vec3<u32>,
    @builtin(local_invocation_id) lid: vec3<u32>,
    @builtin(workgroup_id) wgid: vec3<u32>,
) {
    let width = u.resolution.x;
    let height = u.resolution.y;
    let wf = f32(max(width, 1u));
    let hf = f32(max(height, 1u));
    let aspect = wf / hf;
    let lid_idx = lid.y * 16u + lid.x;

    let raw_scope = u32(round(clamp(u.shader_params[1].w, 0.0, 16.0)));
    var active_scope = raw_scope;
    if raw_scope == 0u {
        if u.palette_id == 0u {
            active_scope = 2u;
        } else if u.palette_id == 2u {
            active_scope = 3u;
        } else {
            active_scope = 1u;
        }
    }

    if active_scope == 1u {
        return;
    }

    // Cooperative 16x16 tile segment precomputation & culling for Lissajous modes (2=SplitHud, 3=FullLissajous)
    if active_scope == 3u || active_scope == 2u {
        let tile_cx = (f32(wgid.x * 16u + 8u) / wf * 2.0 - 1.0) * aspect;
        let tile_cy = 1.0 - f32(wgid.y * 16u + 8u) / hf * 2.0;
        let tile_center = vec2<f32>(tile_cx, tile_cy);
        let tile_half_diag = length(vec2<f32>(16.0 / wf * aspect, 16.0 / hf));
        let norm_gain = clamp(0.64 / max(max(u.master_peak.x, u.master_peak.y), 0.26), 0.75, 2.25);

        if active_scope == 3u {
            if lid_idx < 85u {
                let s0 = lid_idx * 3u;
                let s1 = min(s0 + 3u, 255u);
                let q0 = read_scope_lr((s0 + 29u) & 255u);
                let q1 = read_scope_lr((s1 + 29u) & 255u);
                let raw_a = read_scope_lr(s0);
                let raw_b = read_scope_lr(s1);
                wg_seg_a[lid_idx] = vec2<f32>(raw_a.x - raw_a.y * 0.38, mix(raw_a.y, q0.x, 0.68)) * norm_gain;
                wg_seg_b[lid_idx] = vec2<f32>(raw_b.x - raw_b.y * 0.38, mix(raw_b.y, q1.x, 0.68)) * norm_gain;
                wg_seg_t[lid_idx] = f32(lid_idx) / 85.0;
            }
        } else {
            if lid_idx < 63u {
                let s0 = lid_idx * 4u;
                let s1 = min(s0 + 4u, 255u);
                wg_seg_a[lid_idx] = read_scope_lr(s0) * 0.52;
                wg_seg_b[lid_idx] = read_scope_lr(s1) * 0.52;
                wg_seg_t[lid_idx] = f32(lid_idx) / 63.0;
            }
        }
        workgroupBarrier();

        if lid_idx == 0u {
            let total_segs = select(63u, 85u, active_scope == 3u);
            let max_r = select(0.75, 1.05, active_scope == 3u) + tile_half_diag;
            let cull_dist = select(0.065, 0.085, active_scope == 3u) + tile_half_diag;
            var out_cnt = 0u;
            if length(tile_center) <= max_r {
                for (var i: u32 = 0u; i < total_segs; i = i + 1u) {
                    let a = wg_seg_a[i];
                    let b = wg_seg_b[i];
                    if segment_distance(tile_center, a, b) <= cull_dist {
                        wg_seg_a[out_cnt] = a;
                        wg_seg_b[out_cnt] = b;
                        wg_seg_t[out_cnt] = wg_seg_t[i];
                        out_cnt += 1u;
                    }
                }
            }
            wg_seg_count = out_cnt;
        }
        workgroupBarrier();
    }

    if gid.x >= width || gid.y >= height {
        return;
    }

    let u_norm = (f32(gid.x) + 0.5) / wf;
    let y_centered = 1.0 - (f32(gid.y) + 0.5) / hf * 2.0;
    let p_vec = vec2<f32>((u_norm * 2.0 - 1.0) * aspect, y_centered);

    let sample_f = u_norm * 254.0;
    let idx0 = u32(floor(sample_f));
    let idx1 = min(idx0 + 1u, 255u);
    let frac = fract(sample_f);
    let lr0 = read_scope_lr(idx0);
    let lr1 = read_scope_lr(idx1);
    let wave_lr = mix(lr0, lr1, frac);

    var add_col = vec3<f32>(0.0);

    if active_scope == 3u {
        // Mode 3 (FullLissajous): Analog CRT Vector Lissajous + Dual Separated L/R Oscilloscope Traces
        let dist_l = abs(y_centered - (0.64 + wave_lr.x * 0.26));
        let dist_r = abs(y_centered - (-0.64 + wave_lr.y * 0.26));
        let glow_l = exp(-dist_l * 140.0) * 1.05 + smoothstep(0.011, 0.0, dist_l) * 0.88;
        let glow_r = exp(-dist_r * 140.0) * 1.05 + smoothstep(0.011, 0.0, dist_r) * 0.88;
        add_col += vec3<f32>(0.18, 1.32, 0.72) * glow_l + vec3<f32>(0.24, 1.05, 1.32) * glow_r;

        // Tile-culled X-Y + quadrature Lissajous phase ribbon in center CRT radar
        var min_lissajous_dist = 10.0;
        var closest_t = 0.0;
        let seg_cnt = wg_seg_count;
        if seg_cnt > 0u && length(p_vec) < 1.05 {
            for (var i: u32 = 0u; i < seg_cnt; i = i + 1u) {
                let d_seg = segment_distance(p_vec, wg_seg_a[i], wg_seg_b[i]);
                if d_seg < min_lissajous_dist {
                    min_lissajous_dist = d_seg;
                    closest_t = wg_seg_t[i];
                }
            }
            let decay = 0.45 + 0.55 * closest_t;
            let core_xy = smoothstep(0.013, 0.0, min_lissajous_dist) * 1.25 * decay;
            let halo_xy = exp(-min_lissajous_dist * 68.0) * 0.92 * decay;
            let liss_col = mix(vec3<f32>(0.22, 1.42, 0.78), vec3<f32>(0.28, 1.15, 1.45), closest_t);
            add_col += liss_col * (core_xy + halo_xy);
        }
    } else if active_scope == 4u {
        // Mode 4 (PortalOctagon): Octagonal stereo laser waveform scope locked to twisting tunnel rails
        let r = length(p_vec);
        if r < 0.28 || r > 0.54 {
            return;
        }
        let twist = 0.22 * sin(u.time_seconds * 0.45) + 0.14 / max(r + 0.18, 0.18);
        let c_t = cos(twist);
        let s_t = sin(twist);
        let p_twisted = vec2<f32>(c_t * p_vec.x - s_t * p_vec.y, s_t * p_vec.x + c_t * p_vec.y);
        let theta = atan2(p_twisted.y, p_twisted.x);
        let sector = (2.0 * PI) / 8.0;
        let folded_angle = abs(fract((theta + PI) / sector) - 0.5) * sector;
        let oct_r = r * cos(folded_angle) * 1.0823922;
        let norm_ang = abs(theta) / PI;
        let p_sample = norm_ang * 254.0;
        let p_i0 = u32(floor(p_sample));
        let p_i1 = min(p_i0 + 1u, 255u);
        let polar_lr = mix(read_scope_lr(p_i0), read_scope_lr(p_i1), fract(p_sample));

        let d_ring_l = abs(oct_r - (0.42 + polar_lr.x * 0.065));
        let d_ring_r = abs(oct_r - (0.42 + polar_lr.y * 0.065));
        if d_ring_l > 0.045 && d_ring_r > 0.045 {
            return;
        }
        let glow_l = exp(-d_ring_l * 175.0) * 0.78 + smoothstep(0.0075, 0.0, d_ring_l) * 0.65;
        let glow_r = exp(-d_ring_r * 175.0) * 0.78 + smoothstep(0.0075, 0.0, d_ring_r) * 0.65;
        add_col += vec3<f32>(0.20, 1.15, 1.35) * glow_l + vec3<f32>(1.25, 0.30, 0.95) * glow_r;
    } else if active_scope == 5u {
        // Mode 5 (CircularHalo): Polar circular stereo waveform halo / bezel ring
        var base_r = 0.68;
        var amp_scale = 0.13;
        if u.palette_id == 5u {
            base_r = 0.74;
            amp_scale = 0.10;
        } else if u.palette_id == 6u {
            base_r = 0.82;
            amp_scale = 0.14;
        } else if u.palette_id == 7u {
            base_r = 0.80;
            amp_scale = 0.065;
        }
        let r = length(p_vec);
        if abs(r - base_r) > amp_scale + 0.048 {
            return;
        }
        let theta = atan2(p_vec.y, p_vec.x);
        let norm_ang = abs(theta) / PI;
        let p_sample = norm_ang * 254.0;
        let p_i0 = u32(floor(p_sample));
        let p_i1 = min(p_i0 + 1u, 255u);
        let polar_lr = mix(read_scope_lr(p_i0), read_scope_lr(p_i1), fract(p_sample));

        let d_ring_l = abs(r - (base_r + polar_lr.x * amp_scale));
        let d_ring_r = abs(r - (base_r + polar_lr.y * amp_scale));
        if d_ring_l > 0.048 && d_ring_r > 0.048 {
            return;
        }
        let glow_l = exp(-d_ring_l * 145.0) * 0.82 + smoothstep(0.009, 0.0, d_ring_l) * 0.70;
        let glow_r = exp(-d_ring_r * 145.0) * 0.82 + smoothstep(0.009, 0.0, d_ring_r) * 0.70;
        add_col += vec3<f32>(0.20, 1.15, 1.35) * glow_l + vec3<f32>(1.25, 0.30, 0.95) * glow_r;
    } else if active_scope == 6u {
        // Mode 6 (Ribbon3d): 3D perspective stereo wave ribbon across the lower horizon
        if y_centered < -0.68 || y_centered > -0.10 {
            return;
        }
        let ribbon_center = -0.38;
        let d_l = abs(y_centered - (ribbon_center + wave_lr.x * 0.22));
        let d_r = abs(y_centered - (ribbon_center + wave_lr.y * 0.22));
        if d_l > 0.045 && d_r > 0.045 {
            return;
        }
        let glow_l = exp(-d_l * 155.0) * 0.85 + smoothstep(0.009, 0.0, d_l) * 0.72;
        let glow_r = exp(-d_r * 155.0) * 0.85 + smoothstep(0.009, 0.0, d_r) * 0.72;
        add_col += vec3<f32>(0.22, 1.25, 1.45) * glow_l + vec3<f32>(1.35, 0.32, 0.95) * glow_r;
    } else {
        // Mode 2 (SplitHud / Cyberpunk default): Subtle lower-horizon stereo ribbon + central phase halo
        let horizon_offset = -0.36;
        let scaled_lr = wave_lr * 0.22;
        let dist_l = abs((y_centered - horizon_offset) - scaled_lr.x);
        let dist_r = abs((y_centered - horizon_offset) - scaled_lr.y);

        var col_l = vec3<f32>(0.0);
        var col_r = vec3<f32>(0.0);
        if dist_l < 0.045 {
            let glow_l = exp(-dist_l * 135.0) * 0.65 + smoothstep(0.009, 0.0, dist_l) * 0.55;
            col_l = vec3<f32>(0.15, 1.15, 0.68) * glow_l;
        }
        if dist_r < 0.045 {
            let glow_r = exp(-dist_r * 135.0) * 0.65 + smoothstep(0.009, 0.0, dist_r) * 0.55;
            col_r = vec3<f32>(1.15, 0.30, 0.85) * glow_r;
        }

        var col_xy = vec3<f32>(0.0);
        let seg_cnt = wg_seg_count;
        if seg_cnt > 0u && length(p_vec) < 0.72 {
            var min_lissajous_dist = 10.0;
            for (var i: u32 = 0u; i < seg_cnt; i = i + 1u) {
                min_lissajous_dist = min(min_lissajous_dist, segment_distance(p_vec, wg_seg_a[i], wg_seg_b[i]));
            }
            if min_lissajous_dist < 0.055 {
                let lissajous_glow = exp(-min_lissajous_dist * 105.0) * 0.38;
                col_xy = vec3<f32>(0.32, 0.88, 1.28) * lissajous_glow;
            }
        }
        add_col = col_l + col_r + col_xy;
    }

    if (add_col.x + add_col.y + add_col.z) > 0.0005 {
        let pixel_idx = gid.y * width + gid.x;
        let prev = hdr_canvas[pixel_idx].xyz;
        hdr_canvas[pixel_idx] = vec4<f32>(prev + add_col, 1.0);
    }
}
