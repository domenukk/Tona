/*! ---
name: waterfall_spectrogram
description: "64-bin logarithmic spectrum analyzer, studio dBFS/correlation meters, and scrolling 2D waterfall spectrogram overlay."
params:
  - WORKGROUP_SIZE_X = u32 := 16
  - WORKGROUP_SIZE_Y = u32 := 16
test-matrix:
  - { WORKGROUP_SIZE_X: 16, WORKGROUP_SIZE_Y: 16 }
--- */

//!include "include/visual_uniforms.tmpl.wgsl"

@group(0) @binding(0) var<uniform> u: GpuVisualUniforms;
@group(0) @binding(1) var<storage, read_write> hdr_canvas: array<vec4<f32>>;
@group(0) @binding(2) var<storage, read_write> waterfall_history: array<f32>;

fn read_spectrum_bin(bin_idx: u32) -> f32 {
    let clamped = min(bin_idx, 63u);
    let vec_idx = clamped >> 2u;
    let lane = clamped & 3u;
    return u.spectrum_bins[vec_idx][lane];
}

fn heatmap_color(val: f32) -> vec3<f32> {
    let v = clamp(val, 0.0, 1.0);
    let c0 = vec3<f32>(0.02, 0.05, 0.14);
    let c1 = vec3<f32>(0.06, 0.48, 0.78);
    let c2 = vec3<f32>(0.12, 0.92, 0.65);
    let c3 = vec3<f32>(1.25, 0.88, 0.22);
    let c4 = vec3<f32>(1.38, 0.25, 0.58);
    let m1 = mix(c0, c1, smoothstep(0.0, 0.28, v));
    let m2 = mix(m1, c2, smoothstep(0.28, 0.56, v));
    let m3 = mix(m2, c3, smoothstep(0.56, 0.82, v));
    return mix(m3, c4, smoothstep(0.82, 1.0, v));
}

fn studio_dbfs_color(fill_y: f32) -> vec3<f32> {
    let low = vec3<f32>(0.10, 0.95, 0.58);
    let mid = vec3<f32>(0.15, 0.85, 1.30);
    let high = vec3<f32>(1.35, 0.95, 0.20);
    let clip = vec3<f32>(1.45, 0.22, 0.38);
    let c1 = mix(low, mid, smoothstep(0.0, 0.45, fill_y));
    let c2 = mix(c1, high, smoothstep(0.45, 0.78, fill_y));
    return mix(c2, clip, smoothstep(0.78, 0.96, fill_y));
}

@compute @workgroup_size(WORKGROUP_SIZE_X, WORKGROUP_SIZE_Y, 1)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let width = u.resolution.x;
    let height = u.resolution.y;
    let waterfall_row = u.frame_index & 255u;

    // Update the current ring-buffer row of the 64x256 waterfall history buffer for future frames
    if gid.y == 0u && gid.x < 64u {
        let bin_val = read_spectrum_bin(gid.x);
        waterfall_history[waterfall_row * 64u + gid.x] = bin_val;
    }

    if gid.x >= width || gid.y >= height {
        return;
    }

    let wf = f32(max(width, 1u));
    let hf = f32(max(height, 1u));
    let v_norm = 1.0 - (f32(gid.y) + 0.5) / hf;

    let raw_mode = u32(round(clamp(u.shader_params[1].z, 0.0, 16.0)));
    var active_mode = raw_mode;
    if raw_mode == 0u {
        if u.palette_id == 0u {
            active_mode = 2u;
        } else if u.palette_id == 1u {
            active_mode = 3u;
        } else {
            active_mode = 1u;
        }
    }

    // Early spatial band culling before reading hdr_canvas or evaluating spectrum interpolation
    if active_mode == 1u {
        return;
    }
    if active_mode == 6u && v_norm > 0.175 {
        return;
    }
    if active_mode == 2u && v_norm > 0.36 {
        return;
    }
    if active_mode == 4u && v_norm < 0.82 {
        return;
    }
    if active_mode == 5u && abs(v_norm - 0.5) > 0.28 {
        return;
    }

    let u_norm = (f32(gid.x) + 0.5) / wf;

    // Continuous & discrete 64-bin lookup across horizontal axis
    let bin_f = u_norm * 63.0;
    let bin_i0 = u32(floor(bin_f));
    let bin_i1 = min(bin_i0 + 1u, 63u);
    let bin_frac = fract(bin_f);
    let mag_smooth = mix(read_spectrum_bin(bin_i0), read_spectrum_bin(bin_i1), bin_frac);
    let bin_discrete = u32(clamp(floor(u_norm * 64.0), 0.0, 63.0));
    let mag_discrete = read_spectrum_bin(bin_discrete);
    let cell_x = abs(fract(u_norm * 64.0) - 0.5);
    let bar_col_mask = smoothstep(0.44, 0.26, cell_x);

    let idx = gid.y * width + gid.x;
    var canvas = hdr_canvas[idx].xyz;

    if active_mode == 3u {
        // Mode 3: Mastering Studio Analyzer & Waterfall
        // 1. Segmented LED Spectrum Analyzer in lower deck (v_norm in 0.03..0.51)
        let bar_top = 0.03 + mag_discrete * 0.46;
        if v_norm >= 0.03 && v_norm <= bar_top {
            let norm_h = (v_norm - 0.03) / 0.46;
            let led_row = smoothstep(0.42, 0.16, abs(fract(norm_h * 32.0) - 0.5));
            let bar_col = studio_dbfs_color(norm_h) * bar_col_mask * (0.65 + 0.35 * led_row);
            canvas = mix(canvas, bar_col * 1.15, 0.82);
        }
        let crest_dist = abs(v_norm - bar_top);
        let crest_glow = exp(-crest_dist * 210.0) * bar_col_mask * (0.42 + 1.15 * mag_discrete);
        canvas += vec3<f32>(0.55, 1.18, 1.38) * crest_glow;

        // 2. 2D Scrolling Waterfall Spectrogram in upper deck (v_norm in 0.55..0.93)
        if v_norm >= 0.55 && v_norm <= 0.93 {
            let wf_t = (v_norm - 0.55) / 0.38;
            let max_age = f32(clamp(u.frame_index, 1u, 95u));
            let age_f = wf_t * max_age;
            let age0 = u32(floor(age_f));
            let age1 = min(age0 + 1u, 95u);
            let age_frac = fract(age_f);

            let row0 = (waterfall_row + 256u - age0) & 255u;
            let row1 = (waterfall_row + 256u - age1) & 255u;
            var m00: f32;
            var m01: f32;
            if age0 == 0u {
                m00 = read_spectrum_bin(bin_i0);
                m01 = read_spectrum_bin(bin_i1);
            } else {
                m00 = waterfall_history[row0 * 64u + bin_i0];
                m01 = waterfall_history[row0 * 64u + bin_i1];
            }
            var m10: f32;
            var m11: f32;
            if age1 == 0u {
                m10 = read_spectrum_bin(bin_i0);
                m11 = read_spectrum_bin(bin_i1);
            } else {
                m10 = waterfall_history[row1 * 64u + bin_i0];
                m11 = waterfall_history[row1 * 64u + bin_i1];
            }
            let hist_mag = mix(mix(m00, m01, bin_frac), mix(m10, m11, bin_frac), age_frac);
            let comp_mag = pow(clamp(hist_mag, 0.0, 1.0), 1.45) * (0.86 - 0.18 * wf_t);

            let wf_col = heatmap_color(comp_mag);
            canvas = mix(canvas, wf_col * (0.32 + 0.78 * comp_mag), 0.85);
        }

        // 3. Top HUD Stereo RMS/Peak & Phase Correlation Bar (v_norm in 0.945..0.985)
        if v_norm >= 0.945 && v_norm <= 0.985 {
            let peak_l = clamp(u.master_peak.x, 0.0, 1.0);
            let peak_r = clamp(u.master_peak.y, 0.0, 1.0);
            if u_norm >= 0.03 && u_norm <= 0.46 {
                let meter_u = (u_norm - 0.03) / 0.43;
                let is_top_half = v_norm >= 0.965;
                let ch_val = select(peak_r, peak_l, is_top_half);
                if meter_u <= ch_val {
                    canvas = studio_dbfs_color(meter_u) * 1.12;
                } else {
                    canvas = vec3<f32>(0.04, 0.07, 0.12);
                }
            } else if u_norm >= 0.54 && u_norm <= 0.97 {
                let corr_u = (u_norm - 0.54) / 0.43 * 2.0 - 1.0;
                let corr = clamp(u.stereo_correlation, -1.0, 1.0);
                let dist_corr = abs(corr_u - corr);
                let marker = exp(-dist_corr * 35.0);
                let zero_tick = exp(-abs(corr_u) * 60.0) * 0.4;
                canvas = vec3<f32>(0.04, 0.07, 0.12)
                    + vec3<f32>(0.2, 0.5, 0.7) * zero_tick
                    + vec3<f32>(0.25, 1.30, 0.85) * marker;
            }
        }
    } else if active_mode == 2u {
        // Mode 2: Sleek Translucent Lower-Horizon Equalizer Bars (leaves upper 3D core & sun clean)
        let bar_height = mag_smooth * 0.30;
        if v_norm <= bar_height {
            let fill_ratio = v_norm / max(bar_height, 0.001);
            let bar_col = heatmap_color(mag_smooth * (0.60 + 0.40 * fill_ratio));
            canvas = mix(canvas, bar_col * (0.72 + 0.28 * bar_col_mask), 0.52);
        }
        let crest_dist = abs(v_norm - bar_height);
        let crest_glow = exp(-crest_dist * 175.0) * bar_col_mask * (0.32 + 1.05 * mag_smooth);
        canvas += heatmap_color(min(mag_smooth + 0.22, 1.0)) * crest_glow;
    } else if active_mode == 4u {
        // Mode 4: Top HUD Strip — compact top-docked 64-bin telemetry analyzer
        let hud_depth = (0.985 - v_norm) / 0.15;
        let bar_len = mag_discrete * 0.92;
        if hud_depth >= 0.0 && hud_depth <= bar_len {
            let col = studio_dbfs_color(hud_depth / max(bar_len, 0.01)) * bar_col_mask;
            canvas = mix(canvas, col * 1.15, 0.78);
        }
        let tip = exp(-abs(hud_depth - bar_len) * 95.0) * bar_col_mask;
        canvas += vec3<f32>(0.45, 1.25, 1.45) * tip * (0.4 + mag_discrete);
    } else if active_mode == 5u {
        // Mode 5: Mirror EQ — vertically symmetric center-line equalizer reflection
        let dist_mid = abs(v_norm - 0.5);
        let half_h = mag_smooth * 0.25;
        if dist_mid <= half_h {
            let ratio = dist_mid / max(half_h, 0.001);
            let bar_col = heatmap_color(mag_smooth * (0.7 + 0.3 * ratio));
            canvas += bar_col * bar_col_mask * (0.65 - 0.25 * ratio);
        }
        let edge_glow = exp(-abs(dist_mid - half_h) * 180.0) * (0.35 + 1.1 * mag_smooth);
        canvas += heatmap_color(min(mag_smooth + 0.25, 1.0)) * edge_glow * 0.85;
    } else {
        // Mode 6: Bottom Flame — sleek bottom-edge 64-bin harmonic ribbon aura
        let ribbon_h = mag_smooth * 0.14;
        if v_norm <= ribbon_h {
            let fill_ratio = v_norm / max(ribbon_h, 0.001);
            let bar_col = heatmap_color(mag_smooth * (0.6 + 0.4 * fill_ratio));
            canvas += bar_col * bar_col_mask * 0.42;
        }
        let crest_dist = abs(v_norm - ribbon_h);
        if crest_dist < 0.035 {
            let crest_glow = exp(-crest_dist * 190.0) * (0.25 + 0.95 * mag_smooth);
            canvas += heatmap_color(min(mag_smooth + 0.3, 1.0)) * crest_glow * 0.75;
        }
    }

    hdr_canvas[idx] = vec4<f32>(canvas, 1.0);
}
